//! Rysowanie i obrazy zgodne z Pillow (L, RGB, RGBA): prostokąty, elipsy, wycinki/łuki, zaokrąglone
//! prostokąty, tekst (FreeType przez `pil`), skalowanie NEAREST, rozmycie Gaussa (rozszerzone filtry pudełkowe)
//! i sklejanie z maską — bez Pythona i bez Pillow.

use std::path::Path;

use crate::bledy::{BladSkryptu, traceback};
use crate::edytor::zaokraglij_do_int;
use crate::pil;
use crate::png;

type Czesc = ((f64, f64, f64, f64), f64, f64);

#[derive(Clone, Debug)]
pub(crate) struct Obraz {
    pub w: usize,
    pub h: usize,
    pub kanaly: usize,
    pub dane: Vec<u8>,
}

fn f32v(x: f64) -> f64 {
    f64::from(x as f32)
}

pub(crate) fn kolor_pil(s: &str) -> Result<Vec<u8>, BladSkryptu> {
    let t = s.trim();
    let hex = t.strip_prefix('#').unwrap_or(t);
    if matches!(hex.len(), 3 | 6) && hex.chars().all(|c| c.is_ascii_hexdigit()) {
        let rozwin = |c: char| -> u8 {
            let v = c.to_digit(16).unwrap_or(0) as u8;
            if hex.len() == 3 { v * 17 } else { v }
        };
        if hex.len() == 3 {
            let cs: Vec<char> = hex.chars().collect();
            return Ok(vec![rozwin(cs[0]), rozwin(cs[1]), rozwin(cs[2]), 255]);
        }
        let b = hex.as_bytes();
        let par = |i: usize| u8::from_str_radix(&hex[i..i + 2], 16).unwrap_or(0);
        let _ = b;
        return Ok(vec![par(0), par(2), par(4), 255]);
    }
    let nazwa = t.to_lowercase();
    let rgb = match nazwa.as_str() {
        "white" => [255, 255, 255],
        "black" => [0, 0, 0],
        "red" => [255, 0, 0],
        "green" => [0, 128, 0],
        "blue" => [0, 0, 255],
        "yellow" => [255, 255, 0],
        "gray" | "grey" => [128, 128, 128],
        _ => {
            return Err(traceback(
                "ValueError",
                format!("unknown color specifier: {}", jarvo_fundament::system::repr_napisu(s)),
            ));
        }
    };
    Ok(vec![rgb[0], rgb[1], rgb[2], 255])
}

impl Obraz {
    pub(crate) fn nowy(w: usize, h: usize, kanaly: usize, kolor: &[u8]) -> Self {
        let mut dane = vec![0u8; w * h * kanaly];
        if kanaly == 1 {
            let v = kolor[0];
            dane.fill(v);
        } else if kolor.len() >= kanaly && w > 0 {
            let wzor: Vec<u8> = kolor[..kanaly].iter().copied().cycle().take(w * kanaly).collect();
            for y in 0..h {
                let s = y * w * kanaly;
                dane[s..s + w * kanaly].copy_from_slice(&wzor);
            }
        } else {
            for px in dane.chunks_exact_mut(kanaly) {
                for (c, slot) in px.iter_mut().enumerate() {
                    *slot = kolor.get(c).copied().unwrap_or(255);
                }
            }
        }
        Obraz { w, h, kanaly, dane }
    }

    pub(crate) fn z_png(path: &Path) -> Result<Self, BladSkryptu> {
        let (w, h, kanaly, dane) = png::czytaj_png(path)?;
        Ok(Obraz { w, h, kanaly, dane })
    }

    pub(crate) fn zapisz_png(&self, path: &Path) -> Result<(), BladSkryptu> {
        png::zapisz_pil(path, self.w, self.h, self.kanaly, &self.dane)
    }

    pub(crate) fn na_rgba(&self) -> Obraz {
        if self.kanaly == 4 {
            return self.clone();
        }
        let mut out = vec![255u8; self.w * self.h * 4];
        for i in 0..self.w * self.h {
            let d = &self.dane[i * self.kanaly..(i + 1) * self.kanaly];
            let o = &mut out[i * 4..i * 4 + 4];
            match self.kanaly {
                1 => {
                    o[0] = d[0];
                    o[1] = d[0];
                    o[2] = d[0];
                    o[3] = 255;
                }
                2 => {
                    o[0] = d[0];
                    o[1] = d[0];
                    o[2] = d[0];
                    o[3] = d[1];
                }
                3 => {
                    o[0] = d[0];
                    o[1] = d[1];
                    o[2] = d[2];
                    o[3] = 255;
                }
                _ => {}
            }
        }
        Obraz {
            w: self.w,
            h: self.h,
            kanaly: 4,
            dane: out,
        }
    }

    fn ustaw(&mut self, x: i64, y: i64, kolor: &[u8]) {
        if x < 0 || y < 0 || x >= self.w as i64 || y >= self.h as i64 {
            return;
        }
        let i = (y as usize * self.w + x as usize) * self.kanaly;
        for c in 0..self.kanaly {
            self.dane[i + c] = kolor.get(c).copied().unwrap_or(255);
        }
    }

    fn poziomo(&mut self, y: i64, x0: i64, x1: i64, kolor: &[u8]) {
        if y < 0 || y >= self.h as i64 {
            return;
        }
        let xa = x0.min(x1).max(0);
        let xb = x0.max(x1).min(self.w as i64 - 1);
        if xa > xb {
            return;
        }
        let start = (y as usize * self.w + xa as usize) * self.kanaly;
        let len = (xb - xa + 1) as usize;
        if self.kanaly == 1 {
            let v = kolor.first().copied().unwrap_or(255);
            self.dane[start..start + len].fill(v);
        } else {
            let seg = &mut self.dane[start..start + len * self.kanaly];
            for px in seg.chunks_exact_mut(self.kanaly) {
                for (c, slot) in px.iter_mut().enumerate() {
                    *slot = kolor.get(c).copied().unwrap_or(255);
                }
            }
        }
    }

    fn pionowo(&mut self, x: i64, y0: i64, y1: i64, kolor: &[u8]) {
        if x < 0 || x >= self.w as i64 {
            return;
        }
        let ya = y0.min(y1).max(0);
        let yb = y0.max(y1).min(self.h as i64 - 1);
        for y in ya..=yb {
            self.ustaw(x, y, kolor);
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn prostokat(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        kolor: &[u8],
        fill: bool,
        width: i64,
    ) -> Result<(), BladSkryptu> {
        if x1 < x0 {
            return Err(traceback("ValueError", "x1 must be greater than or equal to x0"));
        }
        if y1 < y0 {
            return Err(traceback("ValueError", "y1 must be greater than or equal to y0"));
        }
        let (mut ax, mut ay, mut bx, mut by) = (x0 as i64, y0 as i64, x1 as i64, y1 as i64);
        if ax > bx {
            std::mem::swap(&mut ax, &mut bx);
        }
        if ay > by {
            std::mem::swap(&mut ay, &mut by);
        }
        if fill {
            let ya = ay.max(0);
            let yb = by.min(self.h as i64 - 1);
            for y in ya..=yb {
                self.poziomo(y, ax, bx, kolor);
            }
        } else if width > 0 {
            for i in 0..width {
                self.poziomo(ay + i, ax, bx, kolor);
                self.poziomo(by - i, ax, bx, kolor);
                self.pionowo(ax + i, ay, by, kolor);
                self.pionowo(bx - i, ay, by, kolor);
            }
        }
        Ok(())
    }

    fn wypelnij_elipse(&mut self, x0: i64, y0: i64, w: i64, h: i64, third: i64, kolor: &[u8]) {
        let mut skan = SkanElipsy::nowy(w, h, third);
        for (a, b, c) in skan.spany() {
            let xl = x0 + (w + a) / 2;
            let y = y0 + (h + b) / 2;
            let xr = x0 + (w + c) / 2;
            if y < 0 || y >= self.h as i64 {
                continue;
            }
            let xa = xl.max(0);
            let xb = xr.min(self.w as i64 - 1);
            if xa <= xb {
                self.poziomo(y, xa, xb, kolor);
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn skanuj_elipse<F: Fn(i64, i64) -> bool>(
        &mut self,
        x0: i64,
        y0: i64,
        w: i64,
        h: i64,
        third: i64,
        kolor: &[u8],
        warunek: F,
    ) {
        let mut skan = SkanElipsy::nowy(w, h, third);
        for (a, b, c) in skan.spany() {
            let xl = x0 + (w + a) / 2;
            let y = y0 + (h + b) / 2;
            let xr = x0 + (w + c) / 2;
            if y < 0 || y >= self.h as i64 {
                continue;
            }
            let xa = xl.max(0);
            let xb = xr.min(self.w as i64 - 1);
            if xa > xb {
                continue;
            }
            for x in xa..=xb {
                if warunek(x, y) {
                    self.ustaw(x, y, kolor);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn elipsa(&mut self, x0: f64, y0: f64, x1: f64, y1: f64, kolor: &[u8], fill: bool, width: i64) {
        let (x0i, y0i, x1i, y1i) = (x0 as i64, y0 as i64, x1 as i64, y1 as i64);
        let w = x1i - x0i;
        let h = y1i - y0i;
        if w < 0 || h < 0 {
            return;
        }
        let third = if fill { w + h } else { width };
        if third <= 0 {
            return;
        }
        self.wypelnij_elipse(x0i, y0i, w, h, third, kolor);
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn wycinek(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        start: f64,
        end: f64,
        kolor: &[u8],
        fill: bool,
        width: i64,
    ) {
        let (x0i, y0i, x1i, y1i) = (x0 as i64, y0 as i64, x1 as i64, y1 as i64);
        let w = x1i - x0i;
        let h = y1i - y0i;
        if w < 0 || h < 0 {
            return;
        }
        let third = if fill { w + h } else { width };
        if third <= 0 {
            return;
        }
        let roznica = end - start;
        if roznica.abs() >= 360.0 - 1e-9 {
            if fill {
                self.wypelnij_elipse(x0i, y0i, w, h, third, kolor);
            } else {
                self.skanuj_elipse(x0i, y0i, w, h, third, kolor, |_, _| true);
            }
            return;
        }
        let norm = |a: f64| -> f64 {
            let mut v = a % 360.0;
            if v < 0.0 {
                v += 360.0;
            }
            v
        };
        let s = norm(start);
        let mut d = end - start;
        if d < 0.0 {
            d += 360.0 * (-d / 360.0).ceil();
        }
        if d <= 0.0 {
            return;
        }
        if d >= 360.0 - 1e-9 {
            if fill {
                self.wypelnij_elipse(x0i, y0i, w, h, third, kolor);
            } else {
                self.skanuj_elipse(x0i, y0i, w, h, third, kolor, |_, _| true);
            }
            return;
        }
        let c2x = x0i + x1i;
        let c2y = y0i + y1i;
        let lewa = |x: i64| 2 * x <= c2x;
        let prawa = |x: i64| 2 * x >= c2x;
        let gora = |y: i64| 2 * y <= c2y;
        let dol = |y: i64| 2 * y >= c2y;
        // Kolejność ćwiartek jak kąty Pillow: 0 = BR (0–90), 1 = BL (90–180), 2 = TL (180–270), 3 = TR (270–360).
        let mut czesci = [false; 4];
        for (k, cz) in czesci.iter_mut().enumerate() {
            let a = 90.0 * k as f64;
            // przedział [s, s+d] (mod 360) obejmuje ćwiartkę, gdy jej środek leży w łuku
            let srodek = (a + 45.0 - s).rem_euclid(360.0);
            *cz = srodek <= d || d >= 360.0;
        }
        self.skanuj_elipse(x0i, y0i, w, h, third, kolor, |x, y| {
            (czesci[0] && prawa(x) && dol(y))
                || (czesci[1] && lewa(x) && dol(y))
                || (czesci[2] && lewa(x) && gora(y))
                || (czesci[3] && prawa(x) && gora(y))
        });
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn zaokraglony_prostokat(
        &mut self,
        x0: f64,
        y0: f64,
        x1: f64,
        y1: f64,
        radius: f64,
        fill: Option<&[u8]>,
        outline: Option<&[u8]>,
        width: i64,
    ) -> Result<(), BladSkryptu> {
        if x1 < x0 {
            return Err(traceback("ValueError", "x1 must be greater than or equal to x0"));
        }
        if y1 < y0 {
            return Err(traceback("ValueError", "y1 must be greater than or equal to y0"));
        }
        let mut d = radius * 2.0;
        let rx0 = zaokraglij_do_int(x0) as f64;
        let ry0 = zaokraglij_do_int(y0) as f64;
        let rx1 = zaokraglij_do_int(x1) as f64;
        let ry1 = zaokraglij_do_int(y1) as f64;
        let full_x = d >= rx1 - rx0 - 1.0;
        if full_x {
            d = rx1 - rx0;
        }
        let full_y = d >= ry1 - ry0 - 1.0;
        if full_y {
            d = ry1 - ry0;
        }
        if full_x && full_y {
            if let Some(k) = fill {
                self.elipsa(x0, y0, x1, y1, k, true, 0);
            }
            if let Some(k) = outline
                && fill != Some(k)
                && width != 0
            {
                self.elipsa(x0, y0, x1, y1, k, false, width);
            }
            return Ok(());
        }
        if d == 0.0 {
            if let Some(k) = fill {
                self.prostokat(x0, y0, x1, y1, k, true, 0)?;
            }
            if let Some(k) = outline
                && fill != Some(k)
                && width != 0
            {
                self.prostokat(x0, y0, x1, y1, k, false, width)?;
            }
            return Ok(());
        }
        let r = (d / 2.0).floor() as i64;
        let rysuj_rogi = |this: &mut Obraz, pieslice: bool, kolor: &[u8]| {
            let mut czesci: Vec<Czesc> = Vec::new();
            if full_x {
                czesci.push(((rx0, ry0, rx0 + d, ry0 + d), 180.0, 360.0));
                czesci.push(((rx0, ry1 - d, rx0 + d, ry1), 0.0, 180.0));
            } else if full_y {
                czesci.push(((rx0, ry0, rx0 + d, ry0 + d), 90.0, 270.0));
                czesci.push(((rx1 - d, ry0, rx1, ry0 + d), 270.0, 90.0));
            } else {
                czesci.push(((rx0, ry0, rx0 + d, ry0 + d), 180.0, 270.0));
                czesci.push(((rx1 - d, ry0, rx1, ry0 + d), 270.0, 360.0));
                czesci.push(((rx1 - d, ry1 - d, rx1, ry1), 0.0, 90.0));
                czesci.push(((rx0, ry1 - d, rx0 + d, ry1), 90.0, 180.0));
            }
            for ((a, b, c, e), s, k) in czesci {
                if pieslice {
                    this.wycinek(a, b, c, e, s, k, kolor, true, 0);
                } else {
                    this.wycinek(a, b, c, e, s, k, kolor, false, width);
                }
            }
        };
        if let Some(k) = fill {
            rysuj_rogi(self, true, k);
            if full_x {
                self.prostokat(rx0, ry0 + r as f64 + 1.0, rx1, ry1 - r as f64 - 1.0, k, true, 0)?;
            } else if rx1 - r as f64 - 1.0 > rx0 + r as f64 + 1.0 {
                self.prostokat(rx0 + r as f64 + 1.0, ry0, rx1 - r as f64 - 1.0, ry1, k, true, 0)?;
            }
            if !full_x && !full_y {
                let (lx0, mut ly0, lx1, mut ly1) = (rx0, ry0, rx0 + r as f64, ry1);
                ly0 += r as f64 + 1.0;
                ly1 -= r as f64 + 1.0;
                self.prostokat(lx0, ly0, lx1, ly1, k, true, 0)?;
                let (rx0b, mut ry0b, rx1b, mut ry1b) = (rx1 - r as f64, ry0, rx1, ry1);
                ry0b += r as f64 + 1.0;
                ry1b -= r as f64 + 1.0;
                self.prostokat(rx0b, ry0b, rx1b, ry1b, k, true, 0)?;
            }
        }
        if let Some(k) = outline
            && fill != Some(k)
            && width != 0
        {
            rysuj_rogi(self, false, k);
            if !full_x {
                self.prostokat(
                    rx0 + r as f64 + 1.0,
                    ry0,
                    rx1 - r as f64 - 1.0,
                    ry0 + width as f64 - 1.0,
                    k,
                    true,
                    0,
                )?;
                self.prostokat(
                    rx0 + r as f64 + 1.0,
                    ry1 - width as f64 + 1.0,
                    rx1 - r as f64 - 1.0,
                    ry1,
                    k,
                    true,
                    0,
                )?;
            }
            if !full_y {
                self.prostokat(
                    rx0,
                    ry0 + r as f64 + 1.0,
                    rx0 + width as f64 - 1.0,
                    ry1 - r as f64 - 1.0,
                    k,
                    true,
                    0,
                )?;
                self.prostokat(
                    rx1 - width as f64 + 1.0,
                    ry0 + r as f64 + 1.0,
                    rx1,
                    ry1 - r as f64 - 1.0,
                    k,
                    true,
                    0,
                )?;
            }
        }
        Ok(())
    }

    pub(crate) fn tekst(&mut self, x: f64, y: f64, tekst: &str, rozmiar: i64, gruby: bool, kolor: &[u8]) -> bool {
        if tekst.is_empty() {
            return true;
        }
        let Some((maska, w, h, x0, y0)) = pil::maska_tekstu(tekst, rozmiar, gruby, x, y) else {
            return false;
        };
        if w <= 0 || h <= 0 || maska.is_empty() {
            return true;
        }
        for row in 0..h {
            let dy = y0 + row;
            if dy < 0 || dy >= self.h as i64 {
                continue;
            }
            for col in 0..w {
                let dx = x0 + col;
                if dx < 0 || dx >= self.w as i64 {
                    continue;
                }
                let v = u32::from(maska[(row * w + col) as usize]);
                if v == 0 {
                    continue;
                }
                let di = (dy as usize * self.w + dx as usize) * self.kanaly;
                for c in 0..self.kanaly {
                    let ink = u32::from(kolor.get(c).copied().unwrap_or(255));
                    let old = u32::from(self.dane[di + c]);
                    self.dane[di + c] = ((v * ink + (255 - v) * old + 127) / 255) as u8;
                }
            }
        }
        true
    }

    pub(crate) fn bbox_tekstu(tekst: &str, rozmiar: i64, gruby: bool) -> Option<(i64, i64, i64, i64)> {
        pil::bbox_tekstu(tekst, rozmiar, gruby)
    }

    pub(crate) fn getbbox(&self) -> Option<(i64, i64, i64, i64)> {
        let mut minx = i64::MAX;
        let mut miny = i64::MAX;
        let mut maxx = -1i64;
        let mut maxy = -1i64;
        for y in 0..self.h {
            for x in 0..self.w {
                let i = (y * self.w + x) * self.kanaly;
                if self.dane[i..i + self.kanaly].iter().any(|&v| v != 0) {
                    minx = minx.min(x as i64);
                    maxx = maxx.max(x as i64);
                    miny = miny.min(y as i64);
                    maxy = maxy.max(y as i64);
                }
            }
        }
        if maxx < 0 {
            None
        } else {
            Some((minx, miny, maxx + 1, maxy + 1))
        }
    }

    pub(crate) fn przeskaluj_nearest(&self, out_w: usize, out_h: usize) -> Obraz {
        let mut out = vec![0u8; out_w * out_h * self.kanaly];
        for y in 0..out_h {
            let sy =
                (((y as f64 + 0.5) * self.h as f64 / out_h as f64).floor() as i64).clamp(0, self.h as i64 - 1) as usize;
            for x in 0..out_w {
                let sx = (((x as f64 + 0.5) * self.w as f64 / out_w as f64).floor() as i64).clamp(0, self.w as i64 - 1)
                    as usize;
                let src = (sy * self.w + sx) * self.kanaly;
                let dst = (y * out_w + x) * self.kanaly;
                out[dst..dst + self.kanaly].copy_from_slice(&self.dane[src..src + self.kanaly]);
            }
        }
        Obraz {
            w: out_w,
            h: out_h,
            kanaly: self.kanaly,
            dane: out,
        }
    }

    pub(crate) fn gauss_blur_l(&self, radius: f64) -> Obraz {
        debug_assert_eq!(self.kanaly, 1);
        let rad = gauss_promien(radius, 3);
        let w = self.w;
        let h = self.h;
        let mut out = vec![0u8; w * h];
        let mut minx = w as i64;
        let mut miny = h as i64;
        let mut maxx = -1i64;
        let mut maxy = -1i64;
        for y in 0..h {
            let row = &self.dane[y * w..(y + 1) * w];
            if let Some(first) = row.iter().position(|&v| v != 0) {
                let last = row.iter().rposition(|&v| v != 0).unwrap_or(first);
                minx = minx.min(first as i64);
                maxx = maxx.max(last as i64);
                miny = miny.min(y as i64);
                maxy = maxy.max(y as i64);
            }
        }
        if maxx < 0 {
            return Obraz {
                w,
                h,
                kanaly: 1,
                dane: out,
            };
        }
        // Trzy przebiegi filtra pudełkowego o promieniu r+1 szerzą niezerowe piksele najwyżej o 3(r+1);
        // poza tym prostokątem wynik jest zerem, więc liczymy tylko fragment (brzeg obrazu i tak clampuje zera).
        let margines = 3 * (rad.trunc() as i64 + 1) + 2;
        let x0 = (minx - margines).max(0) as usize;
        let y0 = (miny - margines).max(0) as usize;
        let x1 = (maxx + margines + 1).min(w as i64) as usize;
        let y1 = (maxy + margines + 1).min(h as i64) as usize;
        let cw = x1 - x0;
        let ch = y1 - y0;
        let mut a = vec![0u8; cw * ch];
        for y in 0..ch {
            let src = (y0 + y) * w + x0;
            a[y * cw..(y + 1) * cw].copy_from_slice(&self.dane[src..src + cw]);
        }
        let mut b = vec![0u8; cw * ch];
        for _ in 0..3 {
            box_blur_poziomo_do(&a, &mut b, cw, ch, rad);
            std::mem::swap(&mut a, &mut b);
        }
        let mut t = vec![0u8; cw * ch];
        for y in 0..ch {
            let row = &a[y * cw..(y + 1) * cw];
            for (x, &v) in row.iter().enumerate() {
                t[x * ch + y] = v;
            }
        }
        for _ in 0..3 {
            box_blur_poziomo_do(&t, &mut a, ch, cw, rad);
            std::mem::swap(&mut t, &mut a);
        }
        for y in 0..ch {
            let dst = (y0 + y) * w + x0;
            for (slot, kolumna) in out[dst..dst + cw].iter_mut().zip(t.chunks_exact(ch)) {
                *slot = kolumna[y];
            }
        }
        Obraz {
            w,
            h,
            kanaly: 1,
            dane: out,
        }
    }

    pub(crate) fn paste_kolor(&mut self, kolor: &[u8], maska: &Obraz) {
        let w = self.w.min(maska.w);
        let h = self.h.min(maska.h);
        if self.kanaly == 3 && maska.kanaly == 1 && w == self.w && h == self.h {
            let k0 = u32::from(kolor.first().copied().unwrap_or(255));
            let k1 = u32::from(kolor.get(1).copied().unwrap_or(255));
            let k2 = u32::from(kolor.get(2).copied().unwrap_or(255));
            for (px, &m) in self.dane.as_chunks_mut::<3>().0.iter_mut().zip(maska.dane.iter()) {
                if m == 0 {
                    continue;
                }
                let m = u32::from(m);
                let nm = 255 - m;
                px[0] = ((m * k0 + nm * u32::from(px[0]) + 127) / 255) as u8;
                px[1] = ((m * k1 + nm * u32::from(px[1]) + 127) / 255) as u8;
                px[2] = ((m * k2 + nm * u32::from(px[2]) + 127) / 255) as u8;
            }
            return;
        }
        for y in 0..h {
            for x in 0..w {
                let m = u32::from(maska.dane[y * maska.w + x]);
                if m == 0 {
                    continue;
                }
                let di = (y * self.w + x) * self.kanaly;
                for c in 0..self.kanaly {
                    let ink = u32::from(kolor.get(c).copied().unwrap_or(255));
                    let old = u32::from(self.dane[di + c]);
                    self.dane[di + c] = ((m * ink + (255 - m) * old + 127) / 255) as u8;
                }
            }
        }
    }

    /// `img.paste(src, (x, y), maska)`; maska = kanał alfa `src` (RGBA) albo jawna maska L.
    pub(crate) fn paste_obraz(&mut self, src: &Obraz, x: i64, y: i64, maska_l: Option<&Obraz>) {
        for sy in 0..src.h {
            let dy = y + sy as i64;
            if dy < 0 || dy >= self.h as i64 {
                continue;
            }
            for sx in 0..src.w {
                let dx = x + sx as i64;
                if dx < 0 || dx >= self.w as i64 {
                    continue;
                }
                let m = if let Some(ml) = maska_l {
                    if sx >= ml.w || sy >= ml.h {
                        continue;
                    }
                    u32::from(ml.dane[sy * ml.w + sx])
                } else if src.kanaly == 4 {
                    u32::from(src.dane[(sy * src.w + sx) * 4 + 3])
                } else {
                    255
                };
                if m == 0 {
                    continue;
                }
                let si = (sy * src.w + sx) * src.kanaly;
                let di = (dy as usize * self.w + dx as usize) * self.kanaly;
                for c in 0..self.kanaly {
                    let sv = u32::from(src.dane[si + c.min(src.kanaly - 1)]);
                    let old = u32::from(self.dane[di + c]);
                    self.dane[di + c] = ((m * sv + (255 - m) * old + 127) / 255) as u8;
                }
            }
        }
    }
}

// ---------------------------------------------------------------- rozmycie Gaussa (Pillow)

fn gauss_promien(radius: f64, passes: i32) -> f64 {
    let r = f32v(radius);
    let sigma2n = f32v(f32v(r * r) / f32v(passes as f64));
    let d = f32v((sigma2n * 12.0 + 1.0).sqrt());
    let x3 = f32v(((d - 1.0) * 0.5).floor());
    let x4 = f32v(x3 + 1.0);
    let x1 = f32v(f32v(x4 * x3) - f32v(3.0 * sigma2n));
    let x4sq = f32v(x4 * x4);
    let x2 = f32v(f32v(sigma2n - x4sq) * 6.0);
    let x0 = f32v(f32v(x3 + x3) + 1.0);
    f32v(f32v(f32v(x0 * x1) / x2) + x3)
}

fn box_blur_poziomo_do(dane: &[u8], out: &mut [u8], w: usize, h: usize, rad: f64) {
    let r = rad.trunc() as i64;
    let wsum = f32v(f32v(2.0 * rad) + 1.0);
    let unit = (16777216.0 / wsum) as i64;
    let edge = (16777216 - (2 * r + 1) * unit) >> 1;
    if w == 0 || h == 0 {
        return;
    }
    let n = w as i64;
    let idx = |x: i64| -> usize { x.clamp(0, n - 1) as usize };
    let start_int = (r + 1).min(n) as usize;
    let end_int = (n - r - 1).max(0) as usize;
    let wzorzec = |okno: i64, l: u8, p: u8| -> u8 {
        let s = okno * unit + i64::from(l) * edge + i64::from(p) * edge;
        ((s + (1 << 23)) >> 24).clamp(0, 255) as u8
    };
    for y in 0..h {
        let row = &dane[y * w..(y + 1) * w];
        let out_row = &mut out[y * w..(y + 1) * w];
        let mut okno: i64 = 0;
        for k in -r..=r {
            okno += i64::from(row[idx(k)]);
        }
        if start_int < end_int {
            for (x, slot) in out_row[..start_int].iter_mut().enumerate() {
                let xi = x as i64;
                *slot = wzorzec(okno, row[idx(xi - r - 1)], row[idx(xi + r + 1)]);
                okno += i64::from(row[idx(xi + 1 + r)]) - i64::from(row[idx(xi - r)]);
            }
            for (off, slot) in out_row[start_int..end_int].iter_mut().enumerate() {
                let xi = (start_int + off) as i64;
                *slot = wzorzec(okno, row[(xi - r - 1) as usize], row[(xi + r + 1) as usize]);
                okno += i64::from(row[(xi + 1 + r) as usize]) - i64::from(row[(xi - r) as usize]);
            }
            for (off, slot) in out_row[end_int..w].iter_mut().enumerate() {
                let xi = (end_int + off) as i64;
                *slot = wzorzec(okno, row[idx(xi - r - 1)], row[idx(xi + r + 1)]);
                okno += i64::from(row[idx(xi + 1 + r)]) - i64::from(row[idx(xi - r)]);
            }
        } else {
            for (x, slot) in out_row.iter_mut().enumerate() {
                let xi = x as i64;
                *slot = wzorzec(okno, row[idx(xi - r - 1)], row[idx(xi + r + 1)]);
                okno += i64::from(row[idx(xi + 1 + r)]) - i64::from(row[idx(xi - r)]);
            }
        }
    }
}

// ---------------------------------------------------------------- elipsy (algorytm Pillow)

#[derive(Clone, Default)]
struct Cwiartka {
    x: i64,
    y: i64,
    tx: i64,
    ty: i64,
    a2: i64,
    b2: i64,
    a2b2: i64,
    done: bool,
}

fn i32_znak(v: i64) -> i64 {
    (v as i32) as i64
}

impl Cwiartka {
    fn nowa(a: i64, b: i64) -> Self {
        if (a | b) < 0 {
            return Cwiartka {
                done: true,
                ..Default::default()
            };
        }
        let a2 = i32_znak(a * a);
        let b2 = i32_znak(b * b);
        Cwiartka {
            x: a,
            y: b & 1,
            tx: a & 1,
            ty: b,
            a2,
            b2,
            a2b2: a2 * b2,
            done: false,
        }
    }

    fn delta(&self, x: i64, y: i64) -> i64 {
        let v = self.a2 * y * y + self.b2 * x * x - self.a2b2;
        v.abs()
    }

    fn nastepny(&mut self) -> Option<(i64, i64)> {
        if self.done {
            return None;
        }
        let ox = self.x;
        let oy = self.y;
        if self.x == self.tx && self.y == self.ty {
            self.done = true;
            return Some((ox, oy));
        }
        let y2 = self.y + 2;
        let mut best = self.delta(self.x, y2);
        let mut bx = self.x;
        let mut by = y2;
        if self.x > 1 {
            let d = self.delta(self.x - 2, y2);
            if best > d {
                bx = self.x - 2;
                by = y2;
                best = d;
            }
            let d = self.delta(self.x - 2, self.y);
            if best > d {
                bx = self.x - 2;
                by = self.y;
            }
        }
        self.x = bx;
        self.y = by;
        Some((ox, oy))
    }
}

struct SkanElipsy {
    q0: Cwiartka,
    q1: Cwiartka,
    count: i64,
    parity_w: i64,
    done: bool,
    x_prev: i64,
    y_prev: i64,
    prev2: i64,
    a: [i64; 16],
    b: [i64; 16],
    c: [i64; 16],
}

impl SkanElipsy {
    fn nowy(w: i64, h: i64, third: i64) -> Self {
        let sign = if w < 0 { -1 } else { 0 };
        let parity_w = ((w + sign) & 1) - sign;
        let mut s = SkanElipsy {
            q0: Cwiartka::nowa(w, h),
            q1: Cwiartka::default(),
            count: 0,
            parity_w,
            done: false,
            x_prev: 0,
            y_prev: 0,
            prev2: 0,
            a: [0; 16],
            b: [0; 16],
            c: [0; 16],
        };
        if third > 0 {
            if let Some((x, y)) = s.q0.nastepny() {
                s.x_prev = x;
                s.y_prev = y;
                let e = 2 * third - 2;
                s.done = false;
                s.q1 = Cwiartka::nowa(w - e, h - e);
                s.prev2 = s.parity_w;
            } else {
                s.done = true;
            }
        } else {
            s.done = true;
        }
        s
    }

    fn nastepny(&mut self) -> Option<(i64, i64, i64)> {
        if self.count != 0 {
            self.count -= 1;
            let idx = self.count as usize;
            return Some((self.b[idx], self.a[idx], self.c[idx]));
        }
        if self.done {
            return None;
        }
        let r12 = self.y_prev;
        let x_last = self.x_prev;
        let mut r15 = self.prev2;
        let mut x = 0i64;
        let mut y = 0i64;
        let mut wyczerpane = false;
        loop {
            match self.q0.nastepny() {
                None => {
                    self.done = true;
                    wyczerpane = true;
                    break;
                }
                Some((qx, qy)) => {
                    x = qx;
                    y = qy;
                    if y > r12 {
                        break;
                    }
                }
            }
        }
        if !wyczerpane {
            self.y_prev = y;
            self.x_prev = x;
        }
        let eax: i64;
        loop {
            match self.q1.nastepny() {
                None => {
                    eax = self.parity_w;
                    break;
                }
                Some((qx, qy)) => {
                    if qy > r12 {
                        eax = qx;
                        break;
                    }
                    r15 = qx;
                }
            }
        }
        self.prev2 = eax;
        let esi = -r12;
        let edi = -r15;
        let r8d = -x_last;
        let count = self.count;
        let edx = count;
        let ecx = count + 1;
        let nowy_count: i64;
        if r15 > 0 || r15 < x_last {
            let mut edx2 = edx;
            if r12 > 0 {
                let r9 = if r15 != 0 { r15 } else { 2 };
                let c = count as usize;
                self.a[c] = r12;
                self.c[c] = x_last;
                self.b[c] = r9;
                edx2 = count + 2;
                let c1 = ecx as usize;
                self.b[c1] = r8d;
                self.a[c1] = r12;
                self.c[c1] = edi;
                let c2 = edx2 as usize;
                self.a[c2] = esi;
                let r15b = if r15 == 0 { 2 } else { r15 };
                self.b[c2] = r15b;
                self.c[c2] = x_last;
                nowy_count = edx2 + 1;
            } else {
                let c2 = count as usize;
                self.a[c2] = esi;
                let r15b = if r15 == 0 { 2 } else { r15 };
                self.b[c2] = r15b;
                self.c[c2] = x_last;
                nowy_count = edx2 + 1;
            }
        } else if r12 > 0 {
            let c = count as usize;
            self.b[c] = r8d;
            self.a[c] = r12;
            self.c[c] = edi;
            nowy_count = ecx;
        } else {
            nowy_count = count;
        }
        let idx = nowy_count as usize;
        self.b[idx] = r8d;
        self.a[idx] = esi;
        self.c[idx] = edi;
        self.count = nowy_count;
        Some((self.b[idx], self.a[idx], self.c[idx]))
    }

    fn spany(&mut self) -> Vec<(i64, i64, i64)> {
        let mut out = Vec::new();
        while let Some(s) = self.nastepny() {
            out.push(s);
            if out.len() > 100_000 {
                break;
            }
        }
        out
    }
}
