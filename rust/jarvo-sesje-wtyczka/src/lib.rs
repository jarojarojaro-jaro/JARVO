//! Logika wtyczki `jarvo-sesje` przeniesiona do Rusta bez PyO3.
//!
//! Eksportuje:
//! - moduł [`argumenty`]: przyrostowy parser `ArgumentyNaZywo` (WTF-8, 1:1 z Pythonem),
//! - moduł [`strumien`]: stan przebiegu (`StanPrzebiegu`), strażnik pętli (`petla_powtorzen`), tempo i serializacja,
//! - moduł [`kanaban`]: decyzja `sesja_panelu_kanbana` (zapytanie SQLite idzie przez Pythona, zasada 15),
//! - moduł [`delegacja`]: treść i zapis atomowy `jarvo-cele.json`,
//! - globalne tabele uchwytów dla cienkiego styku C ABI w `jarvo-py/src/wtyczki.rs` (bez `unsafe` tutaj).

pub mod argumenty;
pub mod delegacja;
pub mod kanaban;
pub mod strumien;

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex};

use jarvo_fundament::blad::{Blad, Rodzaj};
use serde_json::Value;

pub use argumenty::ArgumentyNaZywo;
pub use strumien::{KonfigStrumienia, StanPrzebiegu, Wejscie, WynikKarmienia};

static KOLEJNY_ARG: AtomicU64 = AtomicU64::new(1);
static PARSERY: LazyLock<Mutex<HashMap<u64, ArgumentyNaZywo>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

static KOLEJNY_PRZEBIEG: AtomicU64 = AtomicU64::new(1);
static PRZEBIEGI: LazyLock<Mutex<HashMap<u64, StanPrzebiegu>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub fn arg_utworz() -> u64 {
    let id = KOLEJNY_ARG.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut mapa) = PARSERY.lock() {
        mapa.insert(id, ArgumentyNaZywo::new());
    }
    id
}

pub fn arg_karm(uchwyt: u64, kawalek_wtf8: &[u8]) -> Option<(Vec<u8>, bool)> {
    let mut mapa = PARSERY.lock().ok()?;
    let parser = mapa.get_mut(&uchwyt)?;
    let mut out = Vec::new();
    let ma_surogat = parser.karm(kawalek_wtf8, &mut out);
    Some((out, ma_surogat))
}

/// Karmi `ArgumentyNaZywo` z zapisem bezpośrednio do bufora wyjściowego wywołującego.
/// Zwraca `Some((dlugosc, flags))` gdzie bit 0 = surogat, bit 2 = wynik przekroczył `out_buf` (nie zapisano).
pub fn arg_karm_do(uchwyt: u64, kawalek_wtf8: &[u8], out_buf: &mut [u8]) -> Option<(usize, u8)> {
    let mut mapa = PARSERY.lock().ok()?;
    let parser = mapa.get_mut(&uchwyt)?;
    let mut out = Vec::with_capacity(kawalek_wtf8.len());
    let ma_surogat = parser.karm(kawalek_wtf8, &mut out);
    if out.len() > out_buf.len() {
        return Some((out.len(), 4 | u8::from(ma_surogat)));
    }
    out_buf[..out.len()].copy_from_slice(&out);
    Some((out.len(), u8::from(ma_surogat)))
}

pub fn arg_sciezka(uchwyt: u64) -> Option<(Vec<u8>, bool)> {
    let mapa = PARSERY.lock().ok()?;
    let parser = mapa.get(&uchwyt)?;
    parser.sciezka().map(|(b, s)| (b.to_vec(), s))
}

pub fn arg_zwolnij(uchwyt: u64) {
    if let Ok(mut mapa) = PARSERY.lock() {
        mapa.remove(&uchwyt);
    }
}

pub fn przebieg_utworz(baza_tokenow: i64, cfg: KonfigStrumienia) -> u64 {
    let id = KOLEJNY_PRZEBIEG.fetch_add(1, Ordering::Relaxed);
    if let Ok(mut mapa) = PRZEBIEGI.lock() {
        mapa.insert(id, StanPrzebiegu::new(baza_tokenow, cfg));
    }
    id
}

pub fn przebieg_karm(uchwyt: u64, paczka_bin: &[u8]) -> Option<Vec<u8>> {
    let wejscia = strumien::dekoduj_paczke(paczka_bin)?;
    let mut mapa = PRZEBIEGI.lock().ok()?;
    let stan = mapa.get_mut(&uchwyt)?;
    let wynik = stan.karm_paczke(&wejscia);
    Some(strumien::serializuj_wynik(&wynik))
}

pub fn przebieg_potwierdz_petle(
    uchwyt: u64,
    gdzie: u8,
    mono: f64,
    wall: f64,
    ogon_wtf8: &[u8],
    wykryto: bool,
) -> Option<Vec<u8>> {
    let mut mapa = PRZEBIEGI.lock().ok()?;
    let stan = mapa.get_mut(&uchwyt)?;
    let wynik = stan.potwierdz_petle(gdzie, mono, wall, ogon_wtf8, wykryto);
    Some(strumien::serializuj_wynik(&wynik))
}

pub fn przebieg_zakoncz(uchwyt: u64, mono: f64, wall: f64) -> Option<Vec<u8>> {
    let mut stan = PRZEBIEGI.lock().ok()?.remove(&uchwyt)?;
    let wynik = stan.karm_paczke(&[Wejscie::FluszujWszystko { mono, wall }]);
    Some(strumien::serializuj_wynik(&wynik))
}

pub fn przebieg_zwolnij(uchwyt: u64) {
    if let Ok(mut mapa) = PRZEBIEGI.lock() {
        mapa.remove(&uchwyt);
    }
}

pub fn aktywne_uchwyty() -> (usize, usize) {
    let a = PARSERY.lock().map(|m| m.len()).unwrap_or(0);
    let p = PRZEBIEGI.lock().map(|m| m.len()).unwrap_or(0);
    (a, p)
}

/// Dyspozytor operacji JSON `sesje.*` wywoływany przez `jarvo_hak` (niedelowe / rzadkie ścieżki).
pub fn dyspozytor(
    nazwa: &str,
    dane: &Value,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Value, Blad> {
    match nazwa {
        "sesje.sesja_panelu_kanbana" => {
            let platform = dane.get("platform").and_then(Value::as_str).unwrap_or("");
            let chat_id = dane.get("chat_id").and_then(Value::as_str);
            let dane_path = dane
                .get("dane")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let env_budzenia = dane.get("env_budzenia").and_then(Value::as_str).unwrap_or("");
            let env_hermes_home = dane.get("env_hermes_home").and_then(Value::as_str);
            let mut blad_cb = None;
            let wynik = kanaban::sesja_panelu_kanbana(
                platform,
                chat_id,
                dane_path.as_deref(),
                env_budzenia,
                env_hermes_home,
                |db: &Path, cid: &str| {
                    let arg = serde_json::json!([db.to_string_lossy(), cid]);
                    match hermes("sprawdz_db", arg) {
                        Ok(v) => v.as_bool().unwrap_or(false),
                        Err(e) => {
                            blad_cb = Some(e);
                            false
                        }
                    }
                },
            );
            if let Some(e) = blad_cb {
                return Err(e);
            }
            Ok(Value::Bool(wynik))
        }
        "sesje.zapisz_cele_delegacji" => {
            let args = dane.get("args").unwrap_or(&Value::Null);
            let result = dane.get("result").unwrap_or(&Value::Null);
            let mut blad_cb = None;
            let wynik =
                delegacja::zapisz_cele_delegacji(args, result, || match hermes("live_root", Value::Array(vec![])) {
                    Ok(Value::String(s)) if !s.is_empty() => Some(PathBuf::from(s)),
                    Ok(_) => None,
                    Err(e) => {
                        blad_cb = Some(e);
                        None
                    }
                });
            if let Some(e) = blad_cb {
                return Err(e);
            }
            Ok(wynik.map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())))
        }
        "sesje.petla_powtorzen" => {
            let tekst = dane.get("tekst").and_then(Value::as_str).unwrap_or("");
            let okno = dane
                .get("okno")
                .and_then(Value::as_u64)
                .map_or(strumien::PETLA_OKNO, |v| v as usize);
            let prog = dane
                .get("prog_roznych")
                .and_then(Value::as_f64)
                .unwrap_or(strumien::PETLA_ROZNE_LINIE);
            let mut blad_cb = None;
            let wynik = strumien::petla_powtorzen_str(tekst, okno, prog, |t| {
                match hermes("miara_petli", Value::Array(vec![Value::String(t.to_owned())])) {
                    Ok(v) => v.as_bool().unwrap_or(false),
                    Err(e) => {
                        blad_cb = Some(e);
                        false
                    }
                }
            });
            if let Some(e) = blad_cb {
                return Err(e);
            }
            Ok(Value::Bool(wynik))
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: {nazwa}"),
        )),
    }
}
