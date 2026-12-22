use super::*;

use std::cell::Cell;

use jarvo_rdzen::fundament::json::{tekst_pythona, zaokraglij};
use jarvo_rdzen::system::py_strip;

thread_local! {
    static LOS_STAN: Cell<u64> = Cell::new(0);
}

fn los_u64() -> u64 {
    LOS_STAN.with(|komorka| {
        let mut x = komorka.get();
        if x == 0 {
            let mut bajty = [0u8; 8];
            x = if getrandom::getrandom(&mut bajty).is_ok() {
                u64::from_le_bytes(bajty)
            } else {
                czas().to_bits() ^ (std::process::id() as u64).wrapping_mul(0x9e37_79b9_7f4a_7c15)
            };
            if x == 0 {
                x = 0x9e37_79b9_7f4a_7c15;
            }
        }
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        komorka.set(x);
        x.wrapping_mul(0x2545_f491_4f6c_dd1d)
    })
}

pub(crate) fn los_uniform(a: f64, b: f64) -> f64 {
    let u = (los_u64() >> 11) as f64 / ((1u64 << 53) as f64);
    a + (b - a) * u
}

pub(crate) fn sen(sekundy: f64) {
    if sekundy.is_finite() && sekundy > 0.0 {
        std::thread::sleep(std::time::Duration::from_secs_f64(sekundy));
    }
}

fn py_max(a: f64, b: f64) -> f64 {
    if b > a {
        b
    } else {
        a
    }
}

fn py_min(a: f64, b: f64) -> f64 {
    if b < a {
        b
    } else {
        a
    }
}

pub(crate) fn ma_dialog(okno: &Okno) -> bool {
    let d = okno.stan();
    d.dialog.as_ref().map(prawda).unwrap_or(false)
}

fn ma_dialog_lub_plik(okno: &Okno) -> bool {
    let d = okno.stan();
    d.dialog.as_ref().map(prawda).unwrap_or(false)
        || d.wybor_pliku.as_ref().map(prawda).unwrap_or(false)
}

fn dodaj_mody(maska: &mut i64, m: &str) {
    let k = py_strip(m).to_lowercase();
    for (nazwa, info) in MODYFIKATORY {
        if *nazwa == k.as_str() {
            *maska |= info.0;
            break;
        }
    }
}

fn params_ruchu(x: f64, y: f64, mody: i64, wcisniety: bool) -> Value {
    let mut mapa = Map::new();
    mapa.insert("type".to_owned(), Value::String("mouseMoved".to_owned()));
    mapa.insert("x".to_owned(), json!(x));
    mapa.insert("y".to_owned(), json!(y));
    mapa.insert("modifiers".to_owned(), json!(mody));
    if wcisniety {
        mapa.insert("button".to_owned(), Value::String("left".to_owned()));
        mapa.insert("buttons".to_owned(), json!(1));
    }
    Value::Object(mapa)
}

pub(crate) fn droga_myszy(a: (f64, f64), b: (f64, f64)) -> Vec<(f64, f64, f64)> {
    let mut los = los_uniform;
    droga_myszy_z(a, b, &mut los)
}

pub(crate) fn droga_myszy_z(
    a: (f64, f64),
    b: (f64, f64),
    los: &mut dyn FnMut(f64, f64) -> f64,
) -> Vec<(f64, f64, f64)> {
    let (x0, y0) = a;
    let (x1, y1) = b;
    let d = (x1 - x0).hypot(y1 - y0);
    if d < 2.0 {
        return vec![(x1, y1, 0.0)];
    }
    let n = ((d / 60.0).trunc() as i64)
        .saturating_add(6)
        .clamp(6, 18);
    let bok = los(-0.25, 0.25) * d.min(400.0);
    let kx = (x0 + x1) / 2.0 - (y1 - y0) / d * bok;
    let ky = (y0 + y1) / 2.0 + (x1 - x0) / d * bok;
    let czas_lotu = 0.12 + d.min(1200.0) / 1200.0 * 0.25;
    let mut droga = Vec::with_capacity(n as usize);
    for i in 1..=n {
        let t = i as f64 / n as f64;
        let s = t * t * (3.0 - 2.0 * t);
        let mut x = (1.0 - s) * (1.0 - s) * x0
            + 2.0 * (1.0 - s) * s * kx
            + s * s * x1;
        let mut y = (1.0 - s) * (1.0 - s) * y0
            + 2.0 * (1.0 - s) * s * ky
            + s * s * y1;
        if i < n {
            x += los(-0.8, 0.8);
            y += los(-0.8, 0.8);
        }
        droga.push((
            zaokraglij(x, 1),
            zaokraglij(y, 1),
            czas_lotu / n as f64 * los(0.8, 1.2),
        ));
    }
    if let Some(ostatni) = droga.last_mut() {
        ostatni.0 = x1;
        ostatni.1 = y1;
    }
    droga
}

impl Sterownik {
    pub(crate) fn wejscie(
        &self,
        okno: &Okno,
        metoda: &str,
        params: Value,
        limit: Option<f64>,
    ) -> Wynik<Value> {
        let o = self
            .b
            .nadaj(
                metoda,
                params,
                Some(Value::String(okno.sesja.clone())),
                &mut || Ok(()),
            )
            .map_err(|e| self.blad_z_cdp(e))?;
        let koniec = czas()
            + match limit {
                None => CZAS_WEJSCIA,
                Some(l) => l,
            };
        while czas() < koniec {
            let czekaj = match limit {
                None => 0.05,
                Some(l) => 0.05_f64.min(l),
            };
            let gotowe = o
                .gotowe(czekaj, &mut || Ok(()))
                .map_err(|e| self.blad_z_cdp(e))?;
            if gotowe {
                match o.wynik(1.0, &mut || Ok(())) {
                    Ok(_) => return Ok(Value::Bool(true)),
                    Err(e) => {
                        return match e {
                            BladCdp::Blad { tekst, .. }
                            | BladCdp::KoniecPrzegladarki { tekst, .. }
                            | BladCdp::KoniecCelu { tekst, .. } => Err(Blad::nowy(
                                "wejscie",
                                format!(
                                    "przeglądarka odrzuciła zdarzenie: {}",
                                    przyciety(&tekst, 100)
                                ),
                            )),
                            inne => Err(self.blad_z_cdp(inne)),
                        };
                    }
                }
            }
            if ma_dialog_lub_plik(okno) {
                return Ok(Value::Bool(true));
            }
        }
        if limit.is_some() {
            Ok(Value::Bool(false))
        } else {
            Err(Blad::nowy(
                "wejscie",
                "przeglądarka nie potwierdziła zdarzenia wejścia",
            ))
        }
    }

    pub(crate) fn mody(&self, lista: Option<&Value>) -> i64 {
        let mut maska = 0i64;
        let Some(v) = lista else {
            return 0;
        };
        if !prawda(v) {
            return 0;
        }
        match v {
            Value::Array(a) => {
                for m in a {
                    dodaj_mody(&mut maska, &tekst_pythona(m));
                }
            }
            Value::String(s) => {
                for c in s.chars() {
                    dodaj_mody(&mut maska, &c.to_string());
                }
            }
            Value::Object(o) => {
                for k in o.keys() {
                    dodaj_mody(&mut maska, k);
                }
            }
            _ => {}
        }
        maska
    }

    pub(crate) fn najedz(
        &self,
        okno: &Okno,
        x: f64,
        y: f64,
        mody: i64,
        wcisniety: bool,
    ) -> Wynik<()> {
        let (sz, wy, mysz) = {
            let d = okno.stan();
            (d.rozmiar.0, d.rozmiar.1, d.mysz)
        };
        let start = match mysz {
            Some(p) => p,
            None => (sz * los_uniform(0.3, 0.7), wy * los_uniform(0.3, 0.7)),
        };
        let droga = droga_myszy(start, (x, y));
        let dlugosc = droga.len();
        for (i, (px0, py0, przerwa)) in droga.into_iter().enumerate() {
            let (mut px, mut py) = (px0, py0);
            if i + 1 < dlugosc {
                px = py_min(py_max(px, 0.0), sz - 1.0);
                py = py_min(py_max(py, 0.0), wy - 1.0);
            }
            sen(przerwa);
            let params = params_ruchu(px, py, mody, wcisniety);
            let potwierdzony =
                self.wejscie(okno, "Input.dispatchMouseEvent", params, Some(CZAS_RUCHU))?;
            {
                let mut d = okno.stan();
                d.mysz = Some((px, py));
            }
            if ma_dialog(okno) {
                return Ok(());
            }
            if !prawda(&potwierdzony) {
                if (px, py) != (x, y) {
                    let params2 = params_ruchu(x, y, mody, wcisniety);
                    self.b
                        .nadaj(
                            "Input.dispatchMouseEvent",
                            params2,
                            Some(Value::String(okno.sesja.clone())),
                            &mut || Ok(()),
                        )
                        .map_err(|e| self.blad_z_cdp(e))?;
                    {
                        let mut d = okno.stan();
                        d.mysz = Some((x, y));
                    }
                }
                return Ok(());
            }
        }
        Ok(())
    }

    pub(crate) fn dojedz(
        &self,
        okno: &Okno,
        cel: Option<&Cel>,
        x: f64,
        y: f64,
    ) -> Wynik<(f64, f64)> {
        let Some(c) = cel else {
            return Ok((x, y));
        };
        if c.0.as_str() == "dialog" || c.0.as_str() == "pasek" || c.1 == 0 {
            return Ok((x, y));
        }
        let mut x = x;
        let mut y = y;
        for _ in 0..3 {
            self.najedz(okno, x, y, 0, false)?;
            if ma_dialog(okno) {
                return Ok((x, y));
            }
            let (nx, ny) = self.srodek(okno, &c.0, c.1, c.2.as_deref())?;
            if (nx - x).abs() < 2.0 && (ny - y).abs() < 2.0 {
                return Ok((x, y));
            }
            x = nx;
            y = ny;
        }
        Err(Blad::nowy(
            "element_ruchomy",
            "element przesuwa się na stronie (animacja); poczekaj chwilę (wait_for) i spróbuj znowu",
        ))
    }

    pub(crate) fn mysz(
        &self,
        okno: &Okno,
        x: f64,
        y: f64,
        przycisk: &str,
        klikniecia: i64,
        mody: i64,
        cel: Option<&Cel>,
    ) -> Wynik<()> {
        let przyciski: i64 = match przycisk {
            "left" => 1,
            "right" => 2,
            "middle" => 4,
            _ => 1,
        };
        self.najedz(okno, x, y, mody, false)?;
        if ma_dialog(okno) {
            return Ok(());
        }
        let mut x = x;
        let mut y = y;
        for n in 1..=klikniecia {
            let przerwa = if n == 1 {
                los_uniform(0.04, 0.09)
            } else {
                los_uniform(0.05, 0.1)
            };
            sen(przerwa);
            if n == 1 {
                if let Some(c) = cel {
                    if c.0.as_str() != "dialog"
                        && c.0.as_str() != "pasek"
                        && c.1 != 0
                    {
                        let (nx, ny) = self.srodek(okno, &c.0, c.1, c.2.as_deref())?;
                        if (nx - x).abs() >= 2.0 || (ny - y).abs() >= 2.0 {
                            let (nowy_x, nowy_y) = self.dojedz(okno, Some(c), nx, ny)?;
                            x = nowy_x;
                            y = nowy_y;
                            if ma_dialog(okno) {
                                return Ok(());
                            }
                        }
                    }
                }
            }
            for typ in ["mousePressed", "mouseReleased"] {
                if typ == "mouseReleased" {
                    sen(los_uniform(0.05, 0.11));
                }
                let buttons = if typ == "mousePressed" {
                    przyciski
                } else {
                    0
                };
                let mut mapa = Map::new();
                mapa.insert("type".to_owned(), Value::String(typ.to_owned()));
                mapa.insert("x".to_owned(), json!(x));
                mapa.insert("y".to_owned(), json!(y));
                mapa.insert("button".to_owned(), Value::String(przycisk.to_owned()));
                mapa.insert("clickCount".to_owned(), json!(n));
                mapa.insert("modifiers".to_owned(), json!(mody));
                mapa.insert("buttons".to_owned(), json!(buttons));
                self.wejscie(
                    okno,
                    "Input.dispatchMouseEvent",
                    Value::Object(mapa),
                    None,
                )?;
                if ma_dialog(okno) {
                    return Ok(());
                }
            }
        }
        Ok(())
    }
}
