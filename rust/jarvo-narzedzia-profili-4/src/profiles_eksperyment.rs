//! Werdykt testu reklam (A/B/C/...): P(najlepszy), oczekiwana strata, przedział, decyzja.
//!
//! Logika `profiles/jarvo-ads/scripts/eksperyment.py` bez Pythona: walidacja danych, Monte Carlo ze stałym ziarnem
//! (MT19937 i rozkłady Beta oraz Gamma jak w `random.Random`), reguły werdyktu i czytelny raport.
//! Wiązanie z Pythonem: `rust/jarvo-py/src/profiles_eksperyment.rs`.

use std::cmp::Ordering;
use std::ffi::OsStr;
use std::io::{self, Read};
use std::path::Path;

use serde_json::{Map, Number, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::przenosne;
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Metryki w kolejności `METRYKI`: nazwa, pole liczby, pole mianownika, etykieta.
pub const METRYKI: [(&str, (&str, &str, &str)); 4] = [
    ("hook", ("obejrzenia3s", "wyswietlenia", "hook rate")),
    ("ctr", ("klikniecia", "wyswietlenia", "CTR")),
    ("cvr", ("konwersje", "klikniecia", "CVR")),
    ("cpa", ("konwersje", "wydatek", "koszt wyniku")),
];

/// Minimalny mianownik w wariancie w kolejności `METRYKI`.
pub const MIN_MIANOWNIK: [(&str, i64); 4] = [("hook", 1000), ("ctr", 1000), ("cvr", 100), ("cpa", 0)];

/// Opis CLI: dokładnie docstring `eksperyment.py`, używany w `--help`.
pub const OPIS_CLI: &str = r#"Werdykt testu reklam (A/B/C/...): P(najlepszy), oczekiwana strata, przedział, decyzja.

Wejście: JSON (plik albo stdin), np. wynik `eksport.py --json`:
  {"metryka": "ctr", "dni": 5, "min_dni": 4,
   "warianty": [{"nazwa": "A", "wyswietlenia": 3100, "klikniecia": 40, "obejrzenia3s": 900,
                 "konwersje": 3, "wydatek": 62.0}, ...]}

Metryki (im wyżej, tym lepiej; CPA liczymy jako wyniki na złotówkę i odwracamy przy wypisie):
  hook = obejrzenia3s / wyswietlenia     ctr = klikniecia / wyswietlenia
  cvr  = konwersje / klikniecia          cpa = konwersje / wydatek (Gamma-Poisson)

Model: Beta(1,1)-dwumianowy dla wskaźników, Gamma(1, 0)-Poisson dla wyników na złotówkę. Monte Carlo ze stałym
ziarnem (powtarzalny raport). Reguły: zwycięzca przy P(najlepszy) >= 0.95 i stracie < 2% po minimum dni i wolumenu;
przegrany (do wyłączenia) przy P < 0.05 po minimum albo wydatku 2x cel CPA bez konwersji; inaczej „remis” / „za wcześnie”.

  eksperyment.py dane.json            # raport czytelny
  eksperyment.py dane.json --json     # JSON (dla raportów i optymalizacji)
Kod wyjścia: 0 = policzone, 2 = złe dane.
"#;

/// Generator liczb losowych dla jednego losowania wariantu.
pub trait Rozklad {
    type Blad;

    fn gammavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, Self::Blad>;
    fn betavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, Self::Blad>;
}

/// Generator MT19937 jak `random.Random` w Pythonie: `random()` zwraca 53 bity z dwóch wywołań.
#[derive(Debug, Clone)]
pub struct Mt19937 {
    stan: [u32; 624],
    indeks: usize,
}

impl Mt19937 {
    /// `random.Random(seed)` dla liczby całkowitej: znak ignorowany, jak w CPythonie.
    pub fn new(seed: i64) -> Self {
        let klucz: Vec<u32> = if seed == 0 {
            vec![0]
        } else {
            let mut x = seed.unsigned_abs();
            let mut slowa = Vec::new();
            while x != 0 {
                slowa.push(x as u32);
                x >>= 32;
            }
            slowa
        };
        let mut rng = Mt19937 {
            stan: [0; 624],
            indeks: 624,
        };
        rng.init_by_array(&klucz);
        rng
    }

    fn init_genrand(&mut self, s: u32) {
        self.stan[0] = s;
        for i in 1..624 {
            let poprzedni = self.stan[i - 1];
            self.stan[i] = 1812433253u32
                .wrapping_mul(poprzedni ^ (poprzedni >> 30))
                .wrapping_add(i as u32);
        }
    }

    fn init_by_array(&mut self, klucz: &[u32]) {
        self.init_genrand(19650218);
        let mut i = 1usize;
        let mut j = 0usize;
        let kroki = 624.max(klucz.len());
        for _ in 0..kroki {
            let poprzedni = self.stan[i - 1];
            let mieszanka = 1664525u32.wrapping_mul(poprzedni ^ (poprzedni >> 30));
            self.stan[i] = (self.stan[i] ^ mieszanka).wrapping_add(klucz[j]).wrapping_add(j as u32);
            i += 1;
            j += 1;
            if i >= 624 {
                self.stan[0] = self.stan[623];
                i = 1;
            }
            if j >= klucz.len() {
                j = 0;
            }
        }
        for _ in 0..623 {
            let poprzedni = self.stan[i - 1];
            let mieszanka = 1566083941u32.wrapping_mul(poprzedni ^ (poprzedni >> 30));
            self.stan[i] = (self.stan[i] ^ mieszanka).wrapping_sub(i as u32);
            i += 1;
            if i >= 624 {
                self.stan[0] = self.stan[623];
                i = 1;
            }
        }
        self.stan[0] = 0x8000_0000;
    }

    fn genrand_uint32(&mut self) -> u32 {
        if self.indeks >= 624 {
            for kk in 0..624 {
                let y = (self.stan[kk] & 0x8000_0000) | (self.stan[(kk + 1) % 624] & 0x7fff_ffff);
                let mut nastepny = self.stan[(kk + 397) % 624] ^ (y >> 1);
                if y & 1 != 0 {
                    nastepny ^= 0x9908_b0df;
                }
                self.stan[kk] = nastepny;
            }
            self.indeks = 0;
        }
        let mut y = self.stan[self.indeks];
        self.indeks += 1;
        y ^= y >> 11;
        y ^= (y << 7) & 0x9d2c_5680;
        y ^= (y << 15) & 0xefc6_0000;
        y ^= y >> 18;
        y
    }

    /// `random.Random.random()`: 53 bity, wynik w [0, 1).
    pub fn random(&mut self) -> f64 {
        let a = (self.genrand_uint32() >> 5) as f64;
        let b = (self.genrand_uint32() >> 6) as f64;
        (a * 67_108_864.0 + b) * (1.0 / 9_007_199_254_740_992.0)
    }

    fn gamma(&mut self, alpha: f64, beta: f64) -> f64 {
        if alpha > 1.0 {
            let ainv = (2.0 * alpha - 1.0).sqrt();
            let bbb = alpha - 1.386_294_361_119_890_6;
            let ccc = alpha + ainv;
            loop {
                let u1 = self.random();
                if !(1e-7 < u1 && u1 < 0.999_999_9) {
                    continue;
                }
                let u2 = 1.0 - self.random();
                let v = (u1 / (1.0 - u1)).ln() / ainv;
                let x = alpha * v.exp();
                let z = u1 * u1 * u2;
                let r = bbb + ccc * v - x;
                if r + 2.504_077_396_776_274 - 4.5 * z >= 0.0 || r >= z.ln() {
                    return x * beta;
                }
            }
        } else if alpha == 1.0 {
            -((1.0 - self.random()).ln()) * beta
        } else {
            loop {
                let u = self.random();
                let b = (std::f64::consts::E + alpha) / std::f64::consts::E;
                let p = b * u;
                let x = if p <= 1.0 {
                    p.powf(1.0 / alpha)
                } else {
                    -((b - p) / alpha).ln()
                };
                let u1 = self.random();
                let przyjete = if p > 1.0 {
                    u1 <= x.powf(alpha - 1.0)
                } else {
                    u1 <= (-x).exp()
                };
                if przyjete {
                    return x * beta;
                }
            }
        }
    }
}

impl Rozklad for Mt19937 {
    type Blad = Blad;

    fn gammavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, Blad> {
        sprawdz_parametry(alpha, beta)?;
        Ok(self.gamma(alpha, beta))
    }

    fn betavariate(&mut self, alpha: f64, beta: f64) -> Result<f64, Blad> {
        let y = self.gammavariate(alpha, 1.0)?;
        if y != 0.0 {
            let z = self.gammavariate(beta, 1.0)?;
            Ok(y / (y + z))
        } else {
            Ok(0.0)
        }
    }
}

fn max_python(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn sprawdz_parametry(alpha: f64, beta: f64) -> Result<(), Blad> {
    if alpha <= 0.0 || beta <= 0.0 {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "gammavariate: alpha and beta must be > 0.0",
        ));
    }
    Ok(())
}

/// Jedno losowanie wariantu: Gamma(1 + sukcesy, wydatek) dla `cpa`, Beta(1 + sukcesy, 1 + max(proby - sukcesy, 0))
/// dla pozostałych metryk.
pub fn losuj<G: Rozklad>(m: &str, sukcesy: f64, proby: f64, rng: &mut G) -> Result<f64, G::Blad>
where
    G::Blad: From<Blad>,
{
    if m == "cpa" {
        let beta = 1.0 / max_python(proby, 1e-9);
        let alpha = 1.0 + sukcesy;
        sprawdz_parametry(alpha, beta)?;
        rng.gammavariate(alpha, beta)
    } else {
        let alpha = 1.0 + sukcesy;
        let beta = 1.0 + max_python(proby - sukcesy, 0.0);
        sprawdz_parametry(alpha, beta)?;
        rng.betavariate(alpha, beta)
    }
}

fn metryka(nazwa: &str) -> Option<(&'static str, &'static str, &'static str)> {
    METRYKI.iter().copied().find(|(k, _)| *k == nazwa).map(|(_, v)| v)
}

fn min_mianownik(nazwa: &str) -> i64 {
    MIN_MIANOWNIK
        .iter()
        .copied()
        .find(|(k, _)| *k == nazwa)
        .map(|(_, v)| v)
        .unwrap_or(0)
}

fn json_liczba(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn liczba_arytmetyczna(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba poza zakresem float")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as a number", typ_pythona(inne)),
        )),
    }
}

fn element_listy(s: &[f64], indeks: i64) -> Result<f64, Blad> {
    let dlugosc = s.len() as i64;
    let i = if indeks < 0 { dlugosc + indeks } else { indeks };
    if i < 0 || i >= dlugosc {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range"));
    }
    Ok(s[i as usize])
}

/// Ocena testu: waliduje dane, liczy Monte Carlo i stosuje reguły werdyktu.
pub fn policz(dane: &Value, n: usize, seed: i64) -> Result<Value, Blad> {
    policz_z_przerwaniem(dane, n, seed, &mut || Ok(()))
}

/// Jak `policz`, z przerwaniem sprawdzanym co 128 losowań (Ctrl+C w Pythonie).
pub fn policz_z_przerwaniem(
    dane: &Value,
    n: usize,
    seed: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let mapa = dane.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(dane)),
        )
    })?;
    let m_val = mapa
        .get("metryka")
        .cloned()
        .unwrap_or_else(|| Value::String("ctr".to_owned()));
    let m = m_val.as_str().and_then(|s| metryka(s).map(|v| (s, v))).ok_or_else(|| {
        let lista = METRYKI.iter().map(|(k, _)| *k).collect::<Vec<_>>().join(", ");
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana metryka {}: {lista}", repr_wartosci(&m_val)),
        )
    })?;
    let (m_nazwa, (licz, mian, etykieta)) = m;
    let war: Vec<&Value> = match mapa.get("warianty") {
        None => Vec::new(),
        Some(v) if !prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => a.iter().collect(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    if war.is_empty() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak wariantów"));
    }
    let mut slowniki = Vec::with_capacity(war.len());
    let mut parametry = Vec::with_capacity(war.len());
    for w in &war {
        let wm = w.as_object().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(w)),
            )
        })?;
        if !wm.contains_key(licz) || !wm.contains_key(mian) {
            let nazwa = wm.get("nazwa").map(repr_wartosci).unwrap_or_else(|| "None".to_owned());
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "wariant {nazwa}: brak pól {}/{}",
                    system::repr_napisu(licz),
                    system::repr_napisu(mian)
                ),
            ));
        }
        let sukcesy = float_json(wm.get(licz).unwrap_or(&Value::Null))?;
        let proby = float_json(wm.get(mian).unwrap_or(&Value::Null))?;
        slowniki.push(wm);
        parametry.push((sukcesy, proby));
    }
    let mut rng = Mt19937::new(seed);
    let k = slowniki.len();
    let mut wins = vec![0usize; k];
    let mut strata = vec![0.0f64; k];
    let mut probki: Vec<Vec<f64>> = (0..k).map(|_| Vec::with_capacity(n)).collect();
    for iter in 0..n {
        if iter > 0 && iter % 128 == 0 {
            sprawdz_przerwanie(przerwanie)?;
        }
        let mut x = Vec::with_capacity(k);
        for (sukcesy, proby) in &parametry {
            x.push(losuj(m_nazwa, *sukcesy, *proby, &mut rng)?);
        }
        let mut best = x[0];
        let mut indeks = 0;
        for (i, &v) in x.iter().enumerate().skip(1) {
            if v > best {
                best = v;
                indeks = i;
            }
        }
        wins[indeks] += 1;
        for ((strata_j, probki_j), &x_j) in strata.iter_mut().zip(probki.iter_mut()).zip(x.iter()) {
            if best > 0.0 {
                *strata_j += (best - x_j) / best;
            }
            probki_j.push(x_j);
        }
    }
    sprawdz_przerwanie(przerwanie)?;
    let mut wyniki = Vec::with_capacity(k);
    for (j, wm) in slowniki.iter().enumerate() {
        let mut s = std::mem::take(&mut probki[j]);
        s.sort_by(|a, b| a.partial_cmp(b).unwrap_or(Ordering::Equal));
        let lo = element_listy(&s, (0.025 * n as f64) as i64)?;
        let hi = element_listy(&s, (0.975 * n as f64) as i64 - 1)?;
        let (sukcesy, proby) = parametry[j];
        let obs = if proby > 0.0 { sukcesy / proby } else { 0.0 };
        let nazwa = wm
            .get("nazwa")
            .cloned()
            .unwrap_or_else(|| Value::String(format!("#{}", j + 1)));
        let mut r = Map::new();
        r.insert("nazwa".to_owned(), nazwa);
        r.insert(
            "p_najlepszy".to_owned(),
            json_liczba(zaokraglij(wins[j] as f64 / n as f64, 4)),
        );
        r.insert("strata".to_owned(), json_liczba(zaokraglij(strata[j] / n as f64, 4)));
        r.insert(licz.to_owned(), wm.get(licz).cloned().unwrap_or(Value::Null));
        r.insert(mian.to_owned(), wm.get(mian).cloned().unwrap_or(Value::Null));
        r.insert("obserwowane".to_owned(), json_liczba(obs));
        r.insert(
            "przedzial".to_owned(),
            Value::Array(vec![json_liczba(lo), json_liczba(hi)]),
        );
        if m_nazwa == "cpa" {
            r.insert(
                "cpa".to_owned(),
                if obs > 0.0 {
                    json_liczba(zaokraglij(1.0 / obs, 2))
                } else {
                    Value::Null
                },
            );
            r.insert(
                "przedzial_cpa".to_owned(),
                Value::Array(vec![
                    if hi > 0.0 {
                        json_liczba(zaokraglij(1.0 / hi, 2))
                    } else {
                        Value::Null
                    },
                    if lo > 0.0 {
                        json_liczba(zaokraglij(1.0 / lo, 2))
                    } else {
                        Value::Null
                    },
                ]),
            );
        }
        wyniki.push(Value::Object(r));
    }
    let dni = mapa.get("dni").cloned().unwrap_or(Value::Null);
    let min_dni = mapa.get("min_dni").cloned().unwrap_or_else(|| Value::from(4i64));
    let cel_cpa = mapa.get("cel_cpa").cloned().unwrap_or(Value::Null);
    let min_mian = mapa
        .get("min_mianownik")
        .cloned()
        .unwrap_or_else(|| Value::from(min_mianownik(m_nazwa)));
    let dni_ok = match &dni {
        Value::Null => true,
        _ => liczba_arytmetyczna(&dni)? >= liczba_arytmetyczna(&min_dni)?,
    };
    let min_mian_f = liczba_arytmetyczna(&min_mian)?;
    let po_minimum = dni_ok && parametry.iter().all(|(_, proby)| *proby >= min_mian_f);
    let cel_cpa_aktywny = prawdziwa(&cel_cpa);
    let mut przegrani = Vec::new();
    for (j, r) in wyniki.iter().enumerate() {
        let wm = slowniki[j];
        let spalony = if cel_cpa_aktywny {
            let konwersje = match wm.get("konwersje") {
                Some(v) => float_json(v)?,
                None => 0.0,
            };
            if konwersje == 0.0 {
                let wydatek = match wm.get("wydatek") {
                    Some(v) => float_json(v)?,
                    None => 0.0,
                };
                let cel = liczba_arytmetyczna(&cel_cpa)?;
                wydatek >= 2.0 * cel
            } else {
                false
            }
        } else {
            false
        };
        let p = r.get("p_najlepszy").and_then(Value::as_f64).unwrap_or(0.0);
        if (po_minimum && p < 0.05 && k > 1) || spalony {
            przegrani.push(r.get("nazwa").cloned().unwrap_or(Value::Null));
        }
    }
    let mut lider_idx = 0;
    let mut lider_p = wyniki[0].get("p_najlepszy").and_then(Value::as_f64).unwrap_or(0.0);
    for (i, r) in wyniki.iter().enumerate().skip(1) {
        let p = r.get("p_najlepszy").and_then(Value::as_f64).unwrap_or(0.0);
        if p > lider_p {
            lider_p = p;
            lider_idx = i;
        }
    }
    let lider = &wyniki[lider_idx];
    let lider_nazwa = lider.get("nazwa").cloned().unwrap_or(Value::Null);
    let lider_strata = lider.get("strata").and_then(Value::as_f64).unwrap_or(0.0);
    let (stan, werdykt) = if k == 1 {
        (
            "pojedyncza".to_owned(),
            "pojedyncza reklama: brak porównania, oceniam względem celu".to_owned(),
        )
    } else if !po_minimum {
        (
            "za_wczesnie".to_owned(),
            format!(
                "za wcześnie: minimum {} dni i {} ({}) na wariant",
                tekst_pythona(&min_dni),
                tekst_pythona(&min_mian),
                mian
            ),
        )
    } else if lider_p >= 0.95 && lider_strata < 0.02 {
        (
            "zwyciezca".to_owned(),
            format!("zwycięzca: {} (P={})", tekst_pythona(&lider_nazwa), procent(lider_p, 0)),
        )
    } else {
        (
            "remis".to_owned(),
            format!(
                "remis: prowadzi {} (P={}), za mało danych na rozstrzygnięcie",
                tekst_pythona(&lider_nazwa),
                procent(lider_p, 0)
            ),
        )
    };
    let mut wynik = Map::new();
    wynik.insert("metryka".to_owned(), Value::String(m_nazwa.to_owned()));
    wynik.insert("etykieta".to_owned(), Value::String(etykieta.to_owned()));
    wynik.insert("stan".to_owned(), Value::String(stan));
    wynik.insert("werdykt".to_owned(), Value::String(werdykt));
    wynik.insert("lider".to_owned(), lider_nazwa);
    wynik.insert("do_wylaczenia".to_owned(), Value::Array(przegrani));
    wynik.insert("warianty".to_owned(), Value::Array(wyniki));
    wynik.insert("losowania".to_owned(), Value::from(n as u64));
    wynik.insert("ziarno".to_owned(), Value::from(seed));
    let uwaga = if mapa.get("wiele_zmiennych").is_some_and(prawdziwa) {
        Value::String(
            "Warianty różnią się wieloma rzeczami naraz: wynik mówi, który PAKIET działa lepiej, nie dlaczego."
                .to_owned(),
        )
    } else {
        Value::Null
    };
    wynik.insert("uwaga".to_owned(), uwaga);
    Ok(Value::Object(wynik))
}

fn procent(x: f64, miejsca: usize) -> String {
    format!("{:.miejsca$}%", x * 100.0)
}

fn pobierz<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    mapa.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

/// Czytelny raport z wyniku `policz`.
pub fn czytelnie(r: &Value) -> Result<String, Blad> {
    let mapa = r.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(r)),
        )
    })?;
    let m_val = pobierz(mapa, "metryka")?;
    let jest_cpa = m_val.as_str() == Some("cpa");
    let etykieta = tekst_pythona(pobierz(mapa, "etykieta")?);
    let werdykt = tekst_pythona(pobierz(mapa, "werdykt")?);
    let warianty = pobierz(mapa, "warianty")?;
    let lista = warianty.as_array().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(warianty)),
        )
    })?;
    let mut posortowane = Vec::with_capacity(lista.len());
    for w in lista {
        let wm = w.as_object().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona(w)),
            )
        })?;
        let p = liczba_arytmetyczna(pobierz(wm, "p_najlepszy")?)?;
        posortowane.push((-p, wm));
    }
    posortowane.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(Ordering::Equal));
    let mut out = vec![format!("Metryka: {etykieta}  ·  {werdykt}")];
    for (_, wm) in posortowane {
        let nazwa = tekst_pythona(pobierz(wm, "nazwa")?);
        let val = if jest_cpa {
            let cpa = pobierz(wm, "cpa")?;
            if prawdziwa(cpa) {
                let przedzial = pobierz(wm, "przedzial_cpa")?;
                let arr = przedzial
                    .as_array()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "przedział_cpa musi być listą"))?;
                let lo = arr.first().map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                let hi = arr.get(1).map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
                format!("CPA {} zł (95%: {}–{})", tekst_pythona(cpa), lo, hi)
            } else {
                "0 wyników".to_owned()
            }
        } else {
            let obs = liczba_arytmetyczna(pobierz(wm, "obserwowane")?)?;
            let przedzial = pobierz(wm, "przedzial")?;
            let arr = przedzial
                .as_array()
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "przedział musi być listą"))?;
            let lo = arr.first().map(liczba_arytmetyczna).transpose()?.unwrap_or(0.0);
            let hi = arr.get(1).map(liczba_arytmetyczna).transpose()?.unwrap_or(0.0);
            format!("{} (95%: {}–{})", procent(obs, 2), procent(lo, 2), procent(hi, 2))
        };
        let p = liczba_arytmetyczna(pobierz(wm, "p_najlepszy")?)?;
        let strata = liczba_arytmetyczna(pobierz(wm, "strata")?)?;
        out.push(format!(
            "  {nazwa:<14} {val:<40} P(najlepszy) {}  strata {}",
            procent(p, 0),
            procent(strata, 1)
        ));
    }
    let wylaczenie = pobierz(mapa, "do_wylaczenia")?;
    if prawdziwa(wylaczenie) {
        let arr = wylaczenie.as_array().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(wylaczenie)),
            )
        })?;
        let nazwy: Vec<String> = arr.iter().map(tekst_pythona).collect();
        out.push(format!("Do wyłączenia: {}", nazwy.join(", ")));
    }
    if let Some(uwaga) = mapa.get("uwaga").filter(|v| prawdziwa(v)) {
        out.push(tekst_pythona(uwaga));
    }
    Ok(out.join("\n"))
}

/// Ustawia metrykę z CLI (jeśli podana) i liczy Monte Carlo z domyślnymi parametrami.
pub fn wynik_cli(
    dane: &mut Value,
    metryka: Option<&str>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Blad> {
    if let Some(nazwa) = metryka {
        match dane.as_object_mut() {
            Some(mapa) => {
                mapa.insert("metryka".to_owned(), Value::String(nazwa.to_owned()));
            }
            None => {
                let typ = typ_pythona(dane);
                let komunikat = match dane {
                    Value::Array(_) => "list indices must be integers or slices, not str".to_owned(),
                    _ => format!("'{typ}' object does not support item assignment"),
                };
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, komunikat));
            }
        }
    }
    policz_z_przerwaniem(dane, 20000, 7, przerwanie)
}

/// Tekst wyniku CLI: JSON z wcięciem 2 (jak `json.dumps(..., ensure_ascii=False, indent=2)`) albo raport czytelny.
pub fn formatuj_wynik(r: &Value, json: bool) -> Result<String, Blad> {
    if json {
        Ok(dumps(r, false, false, Some(2)))
    } else {
        czytelnie(r)
    }
}

/// Nazwa programu dla argparse: `os.path.basename(sys.argv[0])`.
pub fn nazwa_programu(argv0: &str) -> String {
    system::basename(OsStr::new(argv0)).to_string_lossy().into_owned()
}

/// Deklaratywny schemat argparse dla `jarvo_argumenty::parsuj_skrypt` (jak `parser.json`).
pub fn schemat_argumentow(prog: &str) -> Value {
    let wybory: Vec<&str> = METRYKI.iter().map(|(nazwa, _)| *nazwa).collect();
    serde_json::json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": prog,
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    {
                        "flagi": [],
                        "dest": "plik",
                        "nargs": "?",
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "JSON z wariantami (domyślnie stdin)",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    }
                ]
            },
            {
                "tytul": "options",
                "akcje": [
                    {
                        "flagi": ["-h", "--help"],
                        "dest": "help",
                        "nargs": "0",
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "show this help message and exit",
                        "dzieci": [],
                        "akcja": "_HelpAction",
                        "typ": "str",
                        "domyslna": "==SUPPRESS=="
                    },
                    {
                        "flagi": ["--metryka"],
                        "dest": "metryka",
                        "nargs": null,
                        "metavar": null,
                        "wybory": wybory,
                        "wymagane": false,
                        "pomoc": "nadpisuje metrykę z pliku",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    },
                    {
                        "flagi": ["--json"],
                        "dest": "json",
                        "nargs": "0",
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreTrueAction",
                        "typ": "str",
                        "domyslna": false
                    }
                ]
            }
        ]
    })
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn poczatek_niedomknietego_napisu(tekst: &str) -> usize {
    let mut w_napisie = false;
    let mut start = 0;
    let mut ucieczka = false;
    for (i, c) in tekst.chars().enumerate() {
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if c == '\\' {
                ucieczka = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
            start = i;
        }
    }
    if w_napisie {
        start
    } else {
        tekst.chars().count().saturating_sub(1)
    }
}

fn otwarty_kontener(tekst: &str) -> Option<char> {
    let mut stos = Vec::new();
    let mut w_napisie = false;
    let mut ucieczka = false;
    for c in tekst.chars() {
        if w_napisie {
            if ucieczka {
                ucieczka = false;
            } else if c == '\\' {
                ucieczka = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else {
            match c {
                '"' => w_napisie = true,
                '{' | '[' => stos.push(c),
                '}' | ']' => {
                    stos.pop();
                }
                _ => {}
            }
        }
    }
    stos.last().copied()
}

fn blad_json_pythona(e: serde_json::Error, tekst: &str) -> Blad {
    let pelny = e.to_string();
    let ogon = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&ogon).unwrap_or(&pelny);
    let koniec = tekst.chars().count();
    let pozycja = pozycja_bledu(tekst, e.line(), e.column());
    let ostatni = tekst.trim_end().chars().last();
    let (komunikat, pozycja): (String, usize) = match kod {
        "expected value" | "expected ident" | "invalid number" | "number out of range" => {
            ("Expecting value".to_owned(), pozycja)
        }
        "key must be a string" | "expected `\"`" => {
            ("Expecting property name enclosed in double quotes".to_owned(), pozycja)
        }
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), pozycja),
        "expected `,` or `}`" | "expected `,` or `]`" => ("Expecting ',' delimiter".to_owned(), pozycja),
        "trailing characters" => ("Extra data".to_owned(), pozycja),
        "trailing comma" => {
            let znak = tekst.chars().nth(pozycja);
            let komunikat = match znak {
                Some(']') => "Illegal trailing comma before end of array",
                _ => "Illegal trailing comma before end of object",
            };
            let mut indeks = pozycja;
            while indeks > 0 && tekst.chars().nth(indeks - 1).is_some_and(char::is_whitespace) {
                indeks -= 1;
            }
            if indeks > 0 && tekst.chars().nth(indeks - 1) == Some(',') {
                indeks -= 1;
            }
            (komunikat.to_owned(), indeks)
        }
        "invalid escape" => ("Invalid \\escape".to_owned(), pozycja),
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), pozycja)
        }
        "EOF while parsing a string" => (
            "Unterminated string starting at".to_owned(),
            poczatek_niedomknietego_napisu(tekst),
        ),
        "EOF while parsing a value" => {
            let komunikat = if ostatni == Some(',') && otwarty_kontener(tekst) == Some('{') {
                "Expecting property name enclosed in double quotes"
            } else {
                "Expecting value"
            };
            (komunikat.to_owned(), koniec)
        }
        "EOF while parsing a list" => {
            let komunikat = match ostatni {
                Some('[' | ',') => "Expecting value",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        "EOF while parsing an object" => {
            let komunikat = match ostatni {
                Some('{') | Some(',') => "Expecting property name enclosed in double quotes",
                Some(':') => "Expecting value",
                Some('"') => "Expecting ':' delimiter",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        _ => (kod.to_owned(), pozycja),
    };
    Blad::Json {
        komunikat,
        dokument: tekst.to_owned(),
        pozycja,
    }
}

/// JSON z tekstu jak `json.loads`: błąd z komunikatem i pozycją jak `json.JSONDecodeError`.
pub fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| blad_json_pythona(e, tekst))
}

/// JSON z bajtów jak `json.load(open(..., encoding="utf-8"))`: UTF-8 ścisłe i uniwersalne końce linii.
pub fn parsuj_json_bajtow(bajty: &[u8]) -> Result<Value, Blad> {
    let tekst = std::str::from_utf8(bajty).map_err(|e| Blad::utf8(bajty, e))?;
    let tekst = przenosne::nowe_linie(tekst);
    parsuj_json(&tekst)
}

/// JSON z pliku jak `json.load(open(plik, encoding="utf-8"))`.
pub fn wczytaj_plik(plik: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    sprawdz_przerwanie(przerwanie)?;
    let sciezka = Path::new(plik);
    let bajty = przenosne::czytaj(sciezka, 10)?;
    sprawdz_przerwanie(przerwanie)?;
    parsuj_json_bajtow(&bajty)
}

/// Dekoduje wejście tekstowe jak `sys.stdin` w Pythonie (`surrogateescape`): każdy zły bajt to jeden znak
/// zastępczy, więc pozycje znaków w błędzie JSON się zgadzają. W Rust nie ma surogatów w `String`.
fn dekoduj_strumien(bajty: &[u8]) -> String {
    let mut wynik = String::new();
    let mut i = 0usize;
    while i < bajty.len() {
        match std::str::from_utf8(&bajty[i..]) {
            Ok(tekst) => {
                wynik.push_str(tekst);
                break;
            }
            Err(blad) => {
                let dobre = blad.valid_up_to();
                if dobre > 0 {
                    wynik.push_str(std::str::from_utf8(&bajty[i..i + dobre]).expect("poprawny prefiks UTF-8"));
                    i += dobre;
                }
                let ile = blad.error_len().unwrap_or(bajty.len() - i);
                for _ in 0..ile {
                    wynik.push('\u{FFFD}');
                }
                i += ile;
            }
        }
    }
    wynik
}

/// JSON z tekstu wejścia (stdin) jak `json.load(sys.stdin)`: czyta porcjami, przerwanie między nimi.
pub fn wczytaj_strumien(czytnik: &mut dyn Read, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, Blad> {
    let mut bajty = Vec::new();
    let mut bufor = [0u8; 8192];
    loop {
        sprawdz_przerwanie(przerwanie)?;
        match czytnik.read(&mut bufor) {
            Ok(0) => break,
            Ok(n) => bajty.extend_from_slice(&bufor[..n]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                sprawdz_przerwanie(przerwanie)?;
            }
            Err(e) => return Err(Blad::bez_sciezki(e)),
        }
    }
    let dekodowane = dekoduj_strumien(&bajty);
    let tekst = przenosne::nowe_linie(&dekodowane);
    parsuj_json(&tekst)
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::cell::Cell;

    fn json(s: &str) -> Value {
        jarvo_fundament::json::loads(s).unwrap()
    }

    fn blisko(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-12
    }

    #[test]
    fn generator_i_rozklady_jak_random_python() {
        let mut rng = Mt19937::new(7);
        assert!(blisko(rng.random(), 0.32383276483316237));
        let mut rng = Mt19937::new(7);
        assert!(blisko(rng.betavariate(2.0, 2.0).unwrap(), 0.31328020604474016));
        let mut rng = Mt19937::new(7);
        assert!(blisko(rng.gammavariate(2.0, 1.0).unwrap(), 1.3074704097164886));
        let mut rng = Mt19937::new(7);
        assert!(blisko(rng.gammavariate(1.0, 1.0).unwrap(), 0.3913148442348043));
        let mut rng = Mt19937::new(7);
        assert!(blisko(rng.gammavariate(0.5, 1.0).unwrap(), 0.1469943891854379));
        assert_eq!(Mt19937::new(-7).random(), Mt19937::new(7).random());
    }

    #[test]
    fn losuj_waliduje_parametry() {
        let mut rng = Mt19937::new(7);
        assert_eq!(
            losuj("ctr", -1.0, 10.0, &mut rng).unwrap_err().to_string(),
            "gammavariate: alpha and beta must be > 0.0"
        );
        let mut rng = Mt19937::new(7);
        assert_eq!(
            losuj("cpa", -1.0, 10.0, &mut rng).unwrap_err().to_string(),
            "gammavariate: alpha and beta must be > 0.0"
        );
    }

    #[test]
    fn bledy_walidacji_maja_polskie_komunikaty() {
        let mut p = || -> io::Result<()> { Ok(()) };
        let e = policz_z_przerwaniem(&json(r#"{"metryka":"x"}"#), 10, 7, &mut p).unwrap_err();
        assert_eq!(e.to_string(), "nieznana metryka 'x': hook, ctr, cvr, cpa");
        let e = policz_z_przerwaniem(&json(r#"{}"#), 10, 7, &mut p).unwrap_err();
        assert_eq!(e.to_string(), "brak wariantów");
        let e =
            policz_z_przerwaniem(&json(r#"{"warianty":[{"nazwa":"A","wyswietlenia":1}]}"#), 10, 7, &mut p).unwrap_err();
        assert_eq!(e.to_string(), "wariant 'A': brak pól 'klikniecia'/'wyswietlenia'");
    }

    #[test]
    fn pojedyncza_reklama_i_uwaga() {
        let dane = json(
            r#"{"warianty":[{"nazwa":"A","klikniecia":10,"wyswietlenia":100}],"min_mianownik":0,"dni":null,"wiele_zmiennych":true}"#,
        );
        let r = policz(&dane, 200, 7).unwrap();
        assert_eq!(r["stan"].as_str(), Some("pojedyncza"));
        assert_eq!(r["lider"].as_str(), Some("A"));
        assert_eq!(r["do_wylaczenia"].as_array().unwrap().len(), 0);
        assert!(r["uwaga"].is_string());
        assert_eq!(r["losowania"].as_u64(), Some(200));
        assert_eq!(r["ziarno"].as_i64(), Some(7));
    }

    #[test]
    fn czytelnie_formatuje_cpa_i_kolejnosc() {
        let r = json(
            r#"{"metryka":"cpa","etykieta":"koszt wyniku","werdykt":"remis","warianty":[
                {"nazwa":"A","p_najlepszy":0.2,"strata":0.1,"cpa":null,"przedzial_cpa":[null,null]},
                {"nazwa":"B","p_najlepszy":0.8,"strata":0.0,"cpa":12.5,"przedzial_cpa":[10.0,null]}
            ],"do_wylaczenia":["A"],"uwaga":"x"}"#,
        );
        let tekst = czytelnie(&r).unwrap();
        let linie: Vec<_> = tekst.lines().collect();
        assert_eq!(linie[0], "Metryka: koszt wyniku  ·  remis");
        assert!(linie[1].starts_with("  B ") && linie[1].contains("CPA 12.5 zł (95%: 10.0–None)"));
        assert!(linie[2].starts_with("  A ") && linie[2].contains("0 wyników"));
        assert_eq!(linie[3], "Do wyłączenia: A");
        assert_eq!(linie[4], "x");
    }

    #[test]
    fn wynik_cli_ustawia_metryke_i_formatuje() {
        let mut dane = json(r#"{"warianty":[{"nazwa":"A","klikniecia":10,"wyswietlenia":100}],"min_mianownik":0}"#);
        let mut p = || -> io::Result<()> { Ok(()) };
        let r = wynik_cli(&mut dane, Some("ctr"), &mut p).unwrap();
        assert_eq!(r["metryka"].as_str(), Some("ctr"));
        assert_eq!(r["losowania"].as_u64(), Some(20000));
        let t = formatuj_wynik(&r, true).unwrap();
        let ponownie: Value = jarvo_fundament::json::loads(&t).unwrap();
        assert_eq!(ponownie["stan"].as_str(), Some("pojedyncza"));
        let t = formatuj_wynik(&r, false).unwrap();
        assert!(t.starts_with("Metryka: CTR  ·  pojedyncza"));
    }

    #[test]
    fn bledy_json_jak_w_pythonie() {
        assert_eq!(
            parsuj_json(r#"{"a": 1,}"#).unwrap_err().to_string(),
            "Illegal trailing comma before end of object: line 1 column 8 (char 7)"
        );
        assert_eq!(
            parsuj_json("{\"a\": 1,\n}").unwrap_err().to_string(),
            "Illegal trailing comma before end of object: line 1 column 8 (char 7)"
        );
        assert_eq!(
            parsuj_json("[1,2,]").unwrap_err().to_string(),
            "Illegal trailing comma before end of array: line 1 column 5 (char 4)"
        );
        assert_eq!(
            parsuj_json(r#"{"a":}"#).unwrap_err().to_string(),
            "Expecting value: line 1 column 6 (char 5)"
        );
        assert_eq!(
            parsuj_json(r#"{"a": 1,"#).unwrap_err().to_string(),
            "Expecting property name enclosed in double quotes: line 1 column 9 (char 8)"
        );
        assert_eq!(
            parsuj_json(r#"{"a": "#).unwrap_err().to_string(),
            "Expecting value: line 1 column 7 (char 6)"
        );
    }

    #[test]
    fn schemat_skryptu_jest_deklaratywny() {
        let schemat = schemat_argumentow("eksperyment.py");
        assert_eq!(schemat["skrypt"].as_bool(), Some(true));
        assert_eq!(schemat["surowy_opis"].as_bool(), Some(true));
        assert_eq!(schemat["prog"].as_str(), Some("eksperyment.py"));
        assert_eq!(schemat["opis"].as_str(), Some(OPIS_CLI));
        assert_eq!(schemat["grupy"][0]["akcje"][0]["dest"].as_str(), Some("plik"));
        assert_eq!(schemat["grupy"][1]["akcje"][1]["wybory"][0].as_str(), Some("hook"));
    }

    #[test]
    fn przerwanie_zatrzymuje_monte_carlo() {
        let dane = json(
            r#"{"warianty":[{"nazwa":"A","klikniecia":10,"wyswietlenia":100},{"nazwa":"B","klikniecia":20,"wyswietlenia":100}],"min_mianownik":0}"#,
        );
        let wywolania = Cell::new(0usize);
        let mut przerwanie = || {
            let n = wywolania.get() + 1;
            wywolania.set(n);
            if n >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            } else {
                Ok(())
            }
        };
        let blad = policz_z_przerwaniem(&dane, 1000, 7, &mut przerwanie).unwrap_err();
        assert_eq!(wywolania.get(), 2);
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
    }
}
