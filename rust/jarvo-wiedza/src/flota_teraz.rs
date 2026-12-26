//! Blok „Teraz we flocie” przed turą agenta (hak `pre_llm_call` wtyczki jarvo-wiedza, docs/HQ.md „Oś floty”).
//!
//! Agent przed każdą turą widzi inne zadania w toku (innych agentów i swoje z innej rozmowy albo karty, rozróżnione
//! kluczem zadania) i zajęte urządzenia, z osi floty `<stan>/os-floty.db` i `<korzeń>/../stan/telefon-zadania.json`.
//! Bez promptów i wyników, najwyżej `MAKS_LINII` linii; nic innego w toku i wolne urządzenia to pusty blok.
//!
//! Bazy `os-floty.db` nie otwiera `rusqlite`: zapytanie wykonuje cienki styk Pythona (Python `sqlite3`) przez
//! `hermes("flota_teraz_w_toku", [baza, prog])`, a stała treść zapytania zostaje po stronie Pythona. Rust waliduje
//! wiersze, filtruje klucze własne, interpretuje `zasoby` i składa tekst. Plik `telefon-zadania.json` czyta Rust.

use crate::metody_pm::{obiekt, zly_typ};
use jarvo_fundament::wspolne::{czas_epoch, pole_t, tekst_json, twoje};
use std::collections::HashSet;
use std::path::{Path, PathBuf};

use chrono::{Local, LocalResult, TimeZone};
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system;

/// Maksymalna liczba linii bloku razem z nagłówkiem.
pub(crate) const MAKS_LINII: usize = 12;
/// Maksymalna długość tytułu zadania w znakach.
pub(crate) const TYTUL_MAKS: usize = 80;
/// Okno wpisów „w toku” w sekundach.
pub(crate) const OKNO_S: i64 = 24 * 3600;
/// Okno zajętości urządzenia w sekundach.
pub(crate) const ZAJETY_S: f64 = 600.0;
/// Nagłówek bloku.
pub(crate) const NAGLOWEK: &str = "Teraz we flocie (inne zadania; zajętego urządzenia nie dotykaj):";
/// Dopiski do zadań tego samego profilu z innego klucza.
pub(crate) const TWOJE: [(&str, &str); 2] = [("sesja", "twoja inna rozmowa"), ("karta", "twoja karta")];

/// Nazwa operacji styku Pythona, który zwraca wiersze `zadania` z `os-floty.db`.
pub(crate) const STYK_W_TOKU: &str = "flota_teraz_w_toku";

/// Wartość kolumny SQLite przeniesiona przez styk Pythona.
#[derive(Debug, Clone, PartialEq, Default)]
pub(crate) enum WartoscSql {
    #[default]
    Null,
    Integer(i64),
    Real(f64),
    Text(String),
    Blob(Vec<u8>),
}

/// Wiersz tabeli `zadania` w kolejności kolumn zapytania.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Wiersz {
    pub id: WartoscSql,
    pub agent: WartoscSql,
    pub tytul: WartoscSql,
    pub stan: WartoscSql,
    pub start_at: WartoscSql,
    pub zasoby: WartoscSql,
    pub klucz: WartoscSql,
}

/// Urządzenie z `telefon-zadania.json`: nazwa urządzenia, klucz zadania i czas ostatniego kroku.
pub(crate) type Zajete = Vec<(String, (String, f64))>;

fn przepelnienie_czasu() -> Blad {
    // W tym worktree `jarvo_fundament::blad::Rodzaj` nie ma jeszcze `Przepelnienie` (OverflowError)
    // z `jarvo_fundament`; po scaleniu wariantu zamienić na `Blad::komunikat(Rodzaj::Przepelnienie, ...)`.
    Blad::bez_sciezki(std::io::Error::new(
        std::io::ErrorKind::InvalidData,
        "timestamp out of range for platform time_t",
    ))
}

fn czas_poza_zakresem_platformy() -> Blad {
    #[cfg(unix)]
    {
        let kod = if cfg!(target_os = "macos") { 84 } else { 75 };
        Blad::bez_sciezki(std::io::Error::from_raw_os_error(kod))
    }
    #[cfg(not(unix))]
    {
        przepelnienie_czasu()
    }
}

/// `_godz(ts)` z Pythona: `time.strftime("%H:%M", time.localtime(float(ts)))`.
pub(crate) fn godz(ts: f64) -> Result<String, Blad> {
    if ts.is_nan() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Invalid value NaN (not a number)"));
    }
    if !ts.is_finite() {
        return Err(przepelnienie_czasu());
    }
    let sekundy_f = ts.floor();
    if !(-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&sekundy_f) {
        return Err(przepelnienie_czasu());
    }
    let sekundy = sekundy_f as i64;
    match Local.timestamp_opt(sekundy, 0) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => Ok(dt.format("%H:%M").to_string()),
        LocalResult::None => Err(czas_poza_zakresem_platformy()),
    }
}

/// `_tytul(t)` z Pythona: zwija białe znaki, skraca do `TYTUL_MAKS` i dokleja wielokropek.
pub(crate) fn tytul(t: &str) -> String {
    let zlozony = system::py_split(t).collect::<Vec<_>>().join(" ");
    if zlozony.chars().count() <= TYTUL_MAKS {
        return zlozony;
    }
    let skrocony: String = zlozony.chars().take(TYTUL_MAKS - 1).collect();
    let przyciety = skrocony.trim_end_matches(system::py_isspace);
    format!("{przyciety}…")
}

fn prawdziwa_sql(v: &WartoscSql) -> bool {
    match v {
        WartoscSql::Null => false,
        WartoscSql::Integer(i) => *i != 0,
        WartoscSql::Real(f) => *f != 0.0,
        WartoscSql::Text(s) => !s.is_empty(),
        WartoscSql::Blob(b) => !b.is_empty(),
    }
}

fn typ_sqlita(v: &WartoscSql) -> &'static str {
    match v {
        WartoscSql::Null => "NoneType",
        WartoscSql::Integer(_) => "int",
        WartoscSql::Real(_) => "float",
        WartoscSql::Text(_) => "str",
        WartoscSql::Blob(_) => "bytes",
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let cudzyslow = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut out = String::with_capacity(b.len() + 3);
    out.push('b');
    out.push(cudzyslow);
    for &x in b {
        match x {
            b'\\' => out.push_str("\\\\"),
            b'\t' => out.push_str("\\t"),
            b'\n' => out.push_str("\\n"),
            b'\r' => out.push_str("\\r"),
            c if c == cudzyslow as u8 => {
                out.push('\\');
                out.push(c as char);
            }
            0x20..=0x7e => out.push(x as char),
            _ => {
                out.push_str("\\x");
                out.push(ZNAKI[(x >> 4) as usize] as char);
                out.push(ZNAKI[(x & 0xf) as usize] as char);
            }
        }
    }
    out.push(cudzyslow);
    out
}

fn tekst_sql(v: &WartoscSql) -> String {
    match v {
        WartoscSql::Null => "None".to_string(),
        WartoscSql::Integer(i) => i.to_string(),
        WartoscSql::Real(f) if f.is_nan() => "nan".to_string(),
        WartoscSql::Real(f) if f.is_infinite() => {
            if *f > 0.0 {
                "inf".to_string()
            } else {
                "-inf".to_string()
            }
        }
        WartoscSql::Real(f) => repr_float(*f),
        WartoscSql::Text(s) => s.clone(),
        WartoscSql::Blob(b) => repr_bajtow(b),
    }
}

fn float_sql(v: &WartoscSql) -> Result<f64, Blad> {
    match v {
        WartoscSql::Integer(i) => Ok(*i as f64),
        WartoscSql::Real(f) => Ok(*f),
        WartoscSql::Text(s) => parsuj::<f64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        WartoscSql::Blob(b) => match std::str::from_utf8(b).ok().and_then(parsuj::<f64>) {
            Some(f) => Ok(f),
            None => Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", repr_bajtow(b)),
            )),
        },
        WartoscSql::Null => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "float() argument must be a string or a real number, not 'NoneType'",
        )),
    }
}

/// `zajete(telefony, wlasne, teraz)` z Pythona: urządzenia z krokiem innego zadania w ostatnich `ZAJETY_S` sekundach.
pub(crate) fn zajete(telefony: &Path, wlasne: &HashSet<String>, teraz: f64) -> Result<Zajete, Blad> {
    let Ok(tekst) = przenosne::czytaj_tekst(telefony, Kodowanie::Utf8, 10) else {
        return Ok(Vec::new());
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(&tekst) else {
        return Ok(Vec::new());
    };
    let mut wynik = Vec::new();
    for (nazwa, z) in mapa {
        let Value::Object(pola) = z else {
            continue;
        };
        let klucz = tekst_json(pola.get("klucz"));
        if wlasne.contains(&klucz) {
            continue;
        }
        let t = match pole_t(pola.get("t")) {
            Ok(t) => t,
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp | Rodzaj::ZlaWartosc,
                ..
            }) => continue,
            Err(blad) => return Err(blad),
        };
        let roznica = teraz - t;
        if !(0.0..ZAJETY_S).contains(&roznica) {
            continue;
        }
        let urzadzenie = if nazwa == "pulpit" {
            "pulpit".to_string()
        } else {
            format!("telefon:{nazwa}")
        };
        wynik.push((urzadzenie, (klucz, t)));
    }
    Ok(wynik)
}

fn hex_cyfra(b: u8) -> Option<u8> {
    match b {
        b'0'..=b'9' => Some(b - b'0'),
        b'a'..=b'f' => Some(b - b'a' + 10),
        b'A'..=b'F' => Some(b - b'A' + 10),
        _ => None,
    }
}

fn dekoduj_hex(tekst: &str) -> Result<Vec<u8>, Blad> {
    let bajty = tekst.as_bytes();
    if !bajty.len().is_multiple_of(2) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "nieprawidłowa długość hex wartości SQL",
        ));
    }
    let mut out = Vec::with_capacity(bajty.len() / 2);
    for para in bajty.chunks(2) {
        let hi =
            hex_cyfra(para[0]).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nieprawidłowy hex wartości SQL"))?;
        let lo =
            hex_cyfra(para[1]).ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "nieprawidłowy hex wartości SQL"))?;
        out.push((hi << 4) | lo);
    }
    Ok(out)
}

fn hex_z_bajtow(bajty: &[u8]) -> String {
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut out = String::with_capacity(bajty.len() * 2);
    for &x in bajty {
        out.push(ZNAKI[(x >> 4) as usize] as char);
        out.push(ZNAKI[(x & 0xf) as usize] as char);
    }
    out
}

fn float_do_json(f: f64) -> Value {
    if f.is_nan() {
        let mut mapa = Map::new();
        mapa.insert("float".to_owned(), Value::String("nan".to_owned()));
        return Value::Object(mapa);
    }
    if f.is_infinite() {
        let mut mapa = Map::new();
        let tekst = if f > 0.0 { "inf" } else { "-inf" };
        mapa.insert("float".to_owned(), Value::String(tekst.to_owned()));
        return Value::Object(mapa);
    }
    serde_json::Number::from_f64(f)
        .map(Value::Number)
        .unwrap_or(Value::Null)
}

fn wartosc_do_json(v: &WartoscSql) -> Value {
    match v {
        WartoscSql::Null => Value::Null,
        WartoscSql::Integer(i) => Value::from(*i),
        WartoscSql::Real(f) => float_do_json(*f),
        WartoscSql::Text(s) => Value::String(s.clone()),
        WartoscSql::Blob(b) => {
            let mut mapa = Map::new();
            mapa.insert("hex".to_owned(), Value::String(hex_z_bajtow(b)));
            Value::Object(mapa)
        }
    }
}

fn wartosc_z_json(v: &Value) -> Result<WartoscSql, Blad> {
    match v {
        Value::Null => Ok(WartoscSql::Null),
        Value::Bool(b) => Ok(WartoscSql::Integer(if *b { 1 } else { 0 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(WartoscSql::Integer(i))
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map(WartoscSql::Integer)
                    .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, format!("liczba SQL poza zakresem: {u}")))
            } else if let Some(f) = n.as_f64() {
                Ok(WartoscSql::Real(f))
            } else {
                Err(Blad::komunikat(Rodzaj::ZlyTyp, "nieprawidłowa liczba SQL w JSON"))
            }
        }
        Value::String(s) => Ok(WartoscSql::Text(s.clone())),
        Value::Object(mapa) => {
            if mapa.len() == 1 {
                if let Some(Value::String(hex)) = mapa.get("hex") {
                    return Ok(WartoscSql::Blob(dekoduj_hex(hex)?));
                }
                if let Some(Value::String(f)) = mapa.get("float") {
                    return match f.as_str() {
                        "nan" => Ok(WartoscSql::Real(f64::NAN)),
                        "inf" => Ok(WartoscSql::Real(f64::INFINITY)),
                        "-inf" => Ok(WartoscSql::Real(f64::NEG_INFINITY)),
                        _ => Err(Blad::komunikat(
                            Rodzaj::ZlaWartosc,
                            format!("nieprawidłowa wartość float w JSON: {f}"),
                        )),
                    };
                }
            }
            Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "wartość SQL w JSON musi być skalarem, hex albo float",
            ))
        }
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "wartość SQL w JSON musi być skalarem, hex albo float",
        )),
    }
}

fn wiersz_z_json(v: &Value) -> Result<Wiersz, Blad> {
    let Value::Object(mapa) = v else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "wiersz os-floty musi być obiektem"));
    };
    let pole = |klucz: &str| -> Result<WartoscSql, Blad> {
        match mapa.get(klucz) {
            Some(w) => wartosc_z_json(w),
            None => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("wiersz os-floty bez kolumny {klucz}"),
            )),
        }
    };
    Ok(Wiersz {
        id: pole("id")?,
        agent: pole("agent")?,
        tytul: pole("tytul")?,
        stan: pole("stan")?,
        start_at: pole("start_at")?,
        zasoby: pole("zasoby")?,
        klucz: pole("klucz")?,
    })
}

fn wiersz_do_json(w: &Wiersz) -> Value {
    let mut mapa = Map::new();
    mapa.insert("id".to_owned(), wartosc_do_json(&w.id));
    mapa.insert("agent".to_owned(), wartosc_do_json(&w.agent));
    mapa.insert("tytul".to_owned(), wartosc_do_json(&w.tytul));
    mapa.insert("stan".to_owned(), wartosc_do_json(&w.stan));
    mapa.insert("start_at".to_owned(), wartosc_do_json(&w.start_at));
    mapa.insert("zasoby".to_owned(), wartosc_do_json(&w.zasoby));
    mapa.insert("klucz".to_owned(), wartosc_do_json(&w.klucz));
    Value::Object(mapa)
}

fn w_zbiorze(v: &WartoscSql, zbior: &HashSet<String>) -> bool {
    matches!(v, WartoscSql::Text(s) if zbior.contains(s))
}

/// `w_toku(baza, wlasne, teraz)` z Pythona: wpisy w toku i z pytaniem poza zadaniami o kluczach `wlasne`,
/// od najstarszego startu. Wiersze czyta Python `sqlite3` przez styk `hermes("flota_teraz_w_toku", [baza, prog])`;
/// Rust filtruje klucze własne i nakłada limit `MAKS_LINII`.
pub(crate) fn w_toku(
    baza: &Path,
    wlasne: &HashSet<String>,
    teraz: f64,
    hermes: &crate::Hermes<'_>,
) -> Result<Vec<Wiersz>, Blad> {
    if !baza.is_file() {
        return Ok(Vec::new());
    }
    let prog = teraz - OKNO_S as f64;
    let wynik = hermes(STYK_W_TOKU, json!([tekst_sciezki(baza), float_do_json(prog)]))?;
    let Value::Array(lista) = wynik else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "styk flota_teraz_w_toku musi zwrócić listę wierszy",
        ));
    };
    let mut wiersze = Vec::with_capacity(lista.len());
    for w in &lista {
        wiersze.push(wiersz_z_json(w)?);
    }
    Ok(wiersze
        .into_iter()
        .filter(|w| !prawdziwa_sql(&w.klucz) || !w_zbiorze(&w.klucz, wlasne))
        .take(MAKS_LINII)
        .collect())
}

fn parsuj_json_bajtow(b: &[u8]) -> Option<Value> {
    let b = b.strip_prefix(b"\xef\xbb\xbf").unwrap_or(b);
    let tekst = std::str::from_utf8(b).ok()?;
    serde_json::from_str(tekst).ok()
}

fn parsuj_zasoby(v: &WartoscSql) -> Result<Vec<String>, Blad> {
    if !prawdziwa_sql(v) {
        return Ok(Vec::new());
    }
    let wartosc = match v {
        WartoscSql::Text(s) => match serde_json::from_str::<Value>(s) {
            Ok(w) => w,
            Err(_) => return Ok(Vec::new()),
        },
        WartoscSql::Blob(b) => match parsuj_json_bajtow(b) {
            Some(w) => w,
            None => return Ok(Vec::new()),
        },
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "the JSON object must be str, bytes or bytearray, not {}",
                    typ_sqlita(inne)
                ),
            ));
        }
    };
    match wartosc {
        Value::Array(lista) => Ok(lista
            .into_iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s),
                _ => None,
            })
            .collect()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect()),
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

fn tytul_z_wartosci(v: &WartoscSql) -> String {
    let tekst = if prawdziwa_sql(v) { tekst_sql(v) } else { String::new() };
    tytul(&tekst)
}

fn prefiks_klucza(v: &WartoscSql) -> String {
    let tekst = if prawdziwa_sql(v) { tekst_sql(v) } else { String::new() };
    tekst.split(':').next().unwrap_or("").to_string()
}

/// `blok(baza, telefony, profil, wlasne, teraz)` z Pythona: tekst bloku albo pusty napis.
pub(crate) fn blok(
    baza: &Path,
    telefony: &Path,
    profil: &str,
    wlasne: &HashSet<String>,
    teraz: f64,
    hermes: &crate::Hermes<'_>,
) -> Result<String, Blad> {
    let zadania = w_toku(baza, wlasne, teraz, hermes)?;
    let mut urzadzenia = zajete(telefony, wlasne, teraz)?;
    let mut linie = Vec::new();
    for zadanie in zadania {
        let mut zasoby = parsuj_zasoby(&zadanie.zasoby)?;
        let mut i = 0;
        while i < urzadzenia.len() {
            let (x, klucz) = {
                let (x, (klucz, _)) = &urzadzenia[i];
                (x.clone(), klucz.clone())
            };
            let pasuje_zasob = zasoby.iter().any(|z| z == &x);
            let pasuje_klucz = matches!(&zadanie.klucz, WartoscSql::Text(s) if !s.is_empty() && s == &klucz);
            if pasuje_zasob || pasuje_klucz {
                urzadzenia.remove(i);
                if !zasoby.iter().any(|z| z == &x) {
                    zasoby.push(x);
                }
            } else {
                i += 1;
            }
        }
        let kto = match &zadanie.agent {
            WartoscSql::Text(agent) => {
                let mut kto = agent.clone();
                if kto == profil {
                    kto.push_str(&format!(" ({})", twoje(&prefiks_klucza(&zadanie.klucz))));
                }
                if kto.is_empty() { None } else { Some(kto) }
            }
            WartoscSql::Null => None,
            WartoscSql::Integer(0) => None,
            WartoscSql::Real(f) if *f == 0.0 => None,
            WartoscSql::Blob(b) if b.is_empty() => None,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("sequence item 0: expected str instance, {} found", typ_sqlita(inne)),
                ));
            }
        };
        let tytul_bazowy = tytul_z_wartosci(&zadanie.tytul);
        let stan_pytanie = matches!(&zadanie.stan, WartoscSql::Text(s) if s == "pytanie");
        let tytul_czesc = if stan_pytanie {
            format!("{tytul_bazowy} (czeka na odpowiedź)")
        } else {
            tytul_bazowy
        };
        let mut czesci = Vec::new();
        if let Some(kto) = kto {
            czesci.push(kto);
        }
        if !tytul_czesc.is_empty() {
            czesci.push(tytul_czesc);
        }
        if prawdziwa_sql(&zadanie.start_at) {
            let t = float_sql(&zadanie.start_at)?;
            czesci.push(format!("od {}", godz(t)?));
        }
        let zasoby_tekst = zasoby.join(", ");
        if !zasoby_tekst.is_empty() {
            czesci.push(zasoby_tekst);
        }
        linie.push(czesci.join(" · "));
    }
    urzadzenia.sort_by(|a, b| a.0.cmp(&b.0));
    for (zasob, (klucz, t)) in urzadzenia {
        let klucz_tekst = if klucz.is_empty() { "?" } else { klucz.as_str() };
        let ostatni = godz(t)?;
        linie.push(format!(
            "{zasob} · zajęty przez inne zadanie ({klucz_tekst}) · ostatni krok {ostatni}"
        ));
    }
    if linie.is_empty() {
        return Ok(String::new());
    }
    let mut wynik = String::from(NAGLOWEK);
    for linia in linie.iter().take(MAKS_LINII - 1) {
        wynik.push('\n');
        wynik.push_str(linia);
    }
    Ok(wynik)
}

/// Dwie linie o serwerze z obrazu panelu (`flota-teraz.json`), tylko gdy jest zajęty: kto go zajmuje, gdzie jest
/// miejsce i że ciężka praca najpierw pyta. Wolny serwer, brak obrazu albo obraz starszy niż minuta nic nie dodaje.
pub(crate) fn maszyna(obraz: &Path, wlasne: &HashSet<String>, teraz: f64) -> String {
    let Some(d) = std::fs::read(obraz)
        .ok()
        .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
        .filter(|d| teraz - d["at"].as_f64().unwrap_or(0.0) < 60.0)
    else {
        return String::new();
    };
    let lista = |k: &str| d[k].as_array().map_or(&[] as &[Value], Vec::as_slice);
    let Some(s) = lista("maszyny")
        .iter()
        .find(|m| m["id"] == "serwer" && m["stan"] != "wolna")
    else {
        return String::new();
    };
    let cpu = |p: &Value| p["cpu"].as_f64().unwrap_or(0.0);
    let rdzenie = s["rdzenie"].as_f64().unwrap_or(1.0).max(1.0);
    let mut prace: Vec<&Value> = lista("prace")
        .iter()
        .filter(|p| !matches!(p["rodzaj"].as_str(), Some("tlo" | "system")) && cpu(p) >= 0.2)
        .filter(|p| !wlasne.iter().any(|w| p["id"] == w.as_str()))
        .collect();
    prace.sort_by(|a, b| cpu(b).total_cmp(&cpu(a)));
    let kto: Vec<String> = prace
        .iter()
        .take(3)
        .map(|p| {
            format!(
                "{} {:.0}%",
                p["nazwa"].as_str().unwrap_or("?"),
                cpu(p) / rdzenie * 100.0
            )
        })
        .collect();
    let wolne: Vec<&str> = lista("maszyny")
        .iter()
        .filter(|m| m["ciezka"] == true && m["kto"].as_array().is_some_and(Vec::is_empty))
        .filter(|m| matches!(m["stan"].as_str(), None | Some("spi" | "wolna")))
        .filter_map(|m| m["nazwa"].as_str())
        .collect();
    let mut t = format!(
        "Serwer zajęty w {:.0}%",
        s["zajete"].as_f64().unwrap_or(0.0) / rdzenie * 100.0
    );
    if !kto.is_empty() {
        t.push_str(&format!(": {}", kto.join(", ")));
    }
    if !wolne.is_empty() {
        t.push_str(&format!(". Wolne maszyny: {}", wolne.join(", ")));
    }
    t + ".\nBudowę, testy i render zaczynaj przez `jarvo flota miejsce --opis \"co\" -- polecenie`: ruszy, gdy jest miejsce, \
         a gdy nie ma, powie, kto pracuje i dokąd iść."
}

fn brak_argumentu(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, format!("brak argumentu: {klucz}"))
}

fn tekst_wymagany<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match mapa.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(zly_typ(klucz, "tekstem", v)),
        None => Err(brak_argumentu(klucz)),
    }
}

fn sciezka_wymagana(mapa: &Map<String, Value>, klucz: &str) -> Result<PathBuf, Blad> {
    Ok(PathBuf::from(tekst_wymagany(mapa, klucz)?))
}

fn liczba_wymagana(mapa: &Map<String, Value>, klucz: &str) -> Result<f64, Blad> {
    let v = mapa.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| zly_typ(klucz, "liczbą", v)),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => Err(zly_typ(klucz, "liczbą", v)),
    }
}

fn teraz_opcjonalne(mapa: &Map<String, Value>) -> Result<f64, Blad> {
    match mapa.get("teraz") {
        None | Some(Value::Null) => Ok(czas_epoch()),
        Some(_) => liczba_wymagana(mapa, "teraz"),
    }
}

fn zbior_kluczy(v: &Value, klucz: &str) -> Result<HashSet<String>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        _ => Err(zly_typ(klucz, "listą kluczy", v)),
    }
}

fn wlasne_wymagane(mapa: &Map<String, Value>) -> Result<HashSet<String>, Blad> {
    let v = mapa.get("wlasne").ok_or_else(|| brak_argumentu("wlasne"))?;
    zbior_kluczy(v, "wlasne")
}

fn stale_json() -> Value {
    let mut twoje_map = Map::new();
    for (klucz, wartosc) in TWOJE {
        twoje_map.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
    }
    let mut mapa = Map::new();
    mapa.insert("MAKS_LINII".to_owned(), Value::from(MAKS_LINII as u64));
    mapa.insert("TYTUL_MAKS".to_owned(), Value::from(TYTUL_MAKS as u64));
    mapa.insert("OKNO_S".to_owned(), Value::from(OKNO_S));
    mapa.insert("ZAJETY_S".to_owned(), Value::from(ZAJETY_S));
    mapa.insert("NAGLOWEK".to_owned(), Value::String(NAGLOWEK.to_owned()));
    mapa.insert("TWOJE".to_owned(), Value::Object(twoje_map));
    Value::Object(mapa)
}

/// Dyspozytor funkcji `wiedza/plugin/flota_teraz.py` po nazwie (`op` bez prefiksu, dopuszczalne `wiedza.`
/// i `flota_teraz.`) i obiekcie nazwanych argumentów. Obsługuje `w_toku`, `zajete`, `blok`, `_godz`/`godz`,
/// `_tytul`/`tytul` i `stale`.
pub(crate) fn wywolaj(op: &str, args: &Value, hermes: &crate::Hermes<'_>) -> Result<Value, Blad> {
    let bez_wiedzy = op.strip_prefix("wiedza.").unwrap_or(op);
    let operacja = bez_wiedzy.strip_prefix("flota_teraz.").unwrap_or(bez_wiedzy);
    let mapa = obiekt(args)?;
    match operacja {
        "w_toku" => {
            let baza = sciezka_wymagana(mapa, "baza")?;
            let wlasne = wlasne_wymagane(mapa)?;
            let teraz = liczba_wymagana(mapa, "teraz")?;
            let wiersze = w_toku(&baza, &wlasne, teraz, hermes)?;
            Ok(Value::Array(wiersze.iter().map(wiersz_do_json).collect()))
        }
        "zajete" => {
            let telefony = sciezka_wymagana(mapa, "telefony")?;
            let wlasne = wlasne_wymagane(mapa)?;
            let teraz = liczba_wymagana(mapa, "teraz")?;
            let wynik = zajete(&telefony, &wlasne, teraz)?;
            let mut wynik_obj = Map::new();
            for (urzadzenie, (klucz, t)) in wynik {
                wynik_obj.insert(urzadzenie, Value::Array(vec![Value::String(klucz), float_do_json(t)]));
            }
            Ok(Value::Object(wynik_obj))
        }
        "blok" => {
            let baza = sciezka_wymagana(mapa, "baza")?;
            let telefony = sciezka_wymagana(mapa, "telefony")?;
            let profil = tekst_wymagany(mapa, "profil")?;
            let wlasne = wlasne_wymagane(mapa)?;
            let teraz = teraz_opcjonalne(mapa)?;
            Ok(Value::String(blok(&baza, &telefony, profil, &wlasne, teraz, hermes)?))
        }
        "_godz" | "godz" => {
            let v = mapa.get("ts").ok_or_else(|| brak_argumentu("ts"))?;
            Ok(Value::String(godz(float_json(v)?)?))
        }
        "_tytul" | "tytul" => {
            let v = mapa.get("t").ok_or_else(|| brak_argumentu("t"))?;
            let tekst = if prawdziwa(v) { tekst_pythona(v) } else { String::new() };
            Ok(Value::String(tytul(&tekst)))
        }
        "stale" => Ok(stale_json()),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja flota_teraz: {op}"),
        )),
    }
}

#[cfg(test)]
mod testy {
    use std::cell::{Cell, RefCell};
    use std::fs;
    use std::sync::atomic::{AtomicU32, Ordering};

    use serde_json::json;

    use super::*;

    static LICZNIK: AtomicU32 = AtomicU32::new(0);

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let sciezka = std::env::temp_dir().join(format!("jarvo-wiedza-flota-teraz-{}-{numer}", std::process::id()));
            fs::create_dir_all(&sciezka).expect("katalog testu");
            Katalog(sciezka)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn zbior(klucze: &[&str]) -> HashSet<String> {
        klucze.iter().map(|k| (*k).to_string()).collect()
    }

    fn wiersz(
        id: &str,
        agent: &str,
        tytul: &str,
        stan: &str,
        start_at: Option<f64>,
        zasoby: &str,
        klucz: Option<&str>,
    ) -> Value {
        wiersz_z(
            id,
            json!(agent),
            json!(tytul),
            stan,
            start_at.map(Value::from).unwrap_or(Value::Null),
            json!(zasoby),
            klucz.map(Value::from).unwrap_or(Value::Null),
        )
    }

    fn wiersz_z(
        id: &str,
        agent: Value,
        tytul: Value,
        stan: &str,
        start_at: Value,
        zasoby: Value,
        klucz: Value,
    ) -> Value {
        json!({
            "id": id,
            "agent": agent,
            "tytul": tytul,
            "stan": stan,
            "start_at": start_at,
            "zasoby": zasoby,
            "klucz": klucz,
        })
    }

    fn bez_hermesa() -> impl Fn(&str, Value) -> Result<Value, Blad> {
        |_, _| Err(Blad::komunikat(Rodzaj::Runtime, "nieoczekiwane wywołanie hermesa"))
    }

    #[test]
    fn tytul_zwija_biale_znaki_i_skraca_na_granicy() {
        assert_eq!(tytul("  Strona   OLX \n"), "Strona OLX");
        assert_eq!(tytul(""), "");
        assert_eq!(tytul("\t\n  "), "");
        let osiemdziesiat = "a".repeat(TYTUL_MAKS);
        assert_eq!(tytul(&osiemdziesiat), osiemdziesiat);
        let dlugi = format!("{} bc", "a".repeat(78));
        let skrocony = tytul(&dlugi);
        assert_eq!(skrocony, format!("{}…", "a".repeat(78)));
        assert_eq!(skrocony.chars().count(), TYTUL_MAKS - 1);
        let polski = format!("{} żółć", "x".repeat(80));
        let skrocony_polski = tytul(&polski);
        assert!(skrocony_polski.ends_with('…'));
        assert_eq!(skrocony_polski.chars().count(), TYTUL_MAKS);
    }

    #[test]
    fn godz_formatuje_czas_lokalny_i_odrzuca_wartosci_poza_zakresem() {
        let tekst = godz(0.0).unwrap();
        assert_eq!(tekst.len(), 5);
        assert_eq!(tekst.as_bytes()[2], b':');
        assert!(tekst.bytes().enumerate().all(|(i, z)| i == 2 || z.is_ascii_digit()));
        let nan = godz(f64::NAN).unwrap_err();
        assert!(matches!(
            nan,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let inf = godz(f64::INFINITY).unwrap_err();
        assert_eq!(inf.to_string(), "timestamp out of range for platform time_t");
        assert!(matches!(inf, Blad::System { .. }));
        let duzy = godz(1e20).unwrap_err();
        assert_eq!(duzy.to_string(), "timestamp out of range for platform time_t");
        #[cfg(unix)]
        {
            use chrono::{Local, LocalResult, TimeZone};
            let t0 = match Local.with_ymd_and_hms(2026, 11, 28, 10, 0, 0) {
                LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => dt.timestamp() as f64,
                LocalResult::None => panic!("brak lokalnego czasu testu"),
            };
            assert_eq!(godz(t0 + 60.0).unwrap(), "10:01");
            assert_eq!(godz(t0 + 300.0).unwrap(), "10:05");
        }
    }

    #[test]
    fn w_toku_filtruje_wlasne_i_limit_oraz_wola_styk_z_parametrem() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        fs::write(&baza, b"").unwrap();
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let wiersze = vec![
            wiersz("p:bez_startu", "jarvo", "Bez startu", "w_toku", None, "[]", Some("")),
            wiersz(
                "k:open",
                "jarvo-web",
                "Otwarta karta",
                "w_toku",
                Some(t0 + 100.0),
                "[]",
                Some("karta:t1"),
            ),
            wiersz(
                "k:pytanie",
                "jarvo-ads",
                "Pytanie do właściciela",
                "pytanie",
                Some(t0 + 120.0),
                "[]",
                Some("karta:t3"),
            ),
            wiersz(
                "p:own",
                "jarvo",
                "Własne zadanie",
                "w_toku",
                Some(t0 + 60.0),
                "[\"telefon:first\"]",
                Some("sesja:S1"),
            ),
            wiersz(
                "p:inny",
                "jarvo",
                "Inne zadanie",
                "w_toku",
                Some(t0 + 300.0),
                "[]",
                Some("sesja:S2"),
            ),
        ];
        let wywolania = Cell::new(0usize);
        let argumenty = RefCell::new(Vec::new());
        let hermes = |nazwa: &str, arg: Value| -> Result<Value, Blad> {
            wywolania.set(wywolania.get() + 1);
            argumenty.borrow_mut().push((nazwa.to_owned(), arg));
            Ok(Value::Array(wiersze.clone()))
        };
        let wynik = w_toku(&baza, &zbior(&["sesja:S1"]), teraz, &hermes).unwrap();
        let id: Vec<String> = wynik.iter().map(|w| tekst_sql(&w.id)).collect();
        assert_eq!(id, ["p:bez_startu", "k:open", "k:pytanie", "p:inny"]);
        assert_eq!(wynik[0].start_at, WartoscSql::Null);
        assert_eq!(wynik[0].klucz, WartoscSql::Text(String::new()));
        assert_eq!(wynik[1].agent, WartoscSql::Text("jarvo-web".to_string()));
        assert_eq!(wynik[1].start_at, WartoscSql::Real(t0 + 100.0));
        assert_eq!(wynik[2].stan, WartoscSql::Text("pytanie".to_string()));
        assert_eq!(wynik[3].zasoby, WartoscSql::Text("[]".to_string()));
        assert_eq!(wywolania.get(), 1);
        let zapisane = argumenty.borrow();
        assert_eq!(zapisane[0].0, STYK_W_TOKU);
        assert_eq!(zapisane[0].1, json!([tekst_sciezki(&baza), teraz - OKNO_S as f64]));

        let brak = t.sciezka().join("brak.db");
        let wynik = w_toku(&brak, &HashSet::new(), teraz, &hermes).unwrap();
        assert!(wynik.is_empty());
        assert_eq!(wywolania.get(), 1);

        let limit = (0..15)
            .map(|i| {
                wiersz(
                    &format!("p:{i:02}"),
                    "jarvo",
                    &format!("Zadanie {i}"),
                    "w_toku",
                    Some(t0 + i as f64),
                    "[]",
                    None,
                )
            })
            .collect::<Vec<_>>();
        let hermes_limit = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(limit.clone())) };
        let wiersze = w_toku(&baza, &HashSet::new(), t0 + 100.0, &hermes_limit).unwrap();
        assert_eq!(wiersze.len(), MAKS_LINII);
        let id: Vec<String> = wiersze.iter().map(|w| tekst_sql(&w.id)).collect();
        let oczekiwane: Vec<String> = (0..MAKS_LINII).map(|i| format!("p:{i:02}")).collect();
        assert_eq!(id, oczekiwane);
    }

    #[test]
    fn w_toku_propaguje_blad_callbacku_i_waliduje_wiersze() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        fs::write(&baza, b"").unwrap();
        let hermes_blad = |_: &str, _: Value| -> Result<Value, Blad> {
            Err(Blad::komunikat(Rodzaj::SqliteZajety, "database is locked"))
        };
        let blad = w_toku(&baza, &HashSet::new(), 0.0, &hermes_blad).unwrap_err();
        assert!(blad.to_string().contains("locked"));
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::SqliteZajety,
                ..
            }
        ));

        let hermes_zly_typ = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Object(Map::new())) };
        let blad = w_toku(&baza, &HashSet::new(), 0.0, &hermes_zly_typ).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));

        let hermes_bez_kolumny =
            |_: &str, _: Value| -> Result<Value, Blad> { Ok(json!([{"id": "p:1", "agent": "jarvo"}])) };
        let blad = w_toku(&baza, &HashSet::new(), 0.0, &hermes_bez_kolumny).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));

        let hermes_zly_hex = |_: &str, _: Value| -> Result<Value, Blad> {
            Ok(json!([wiersz_z(
                "p:1",
                json!("jarvo"),
                json!("T"),
                "w_toku",
                Value::Null,
                json!("[]"),
                json!({"hex": "zz"})
            )]))
        };
        let blad = w_toku(&baza, &HashSet::new(), 0.0, &hermes_zly_hex).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn zajete_zbiera_urzadzenia_w_oknie_i_pomija_wlasne() {
        let t = Katalog::nowy();
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        fs::create_dir_all(telefony.parent().unwrap()).unwrap();
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let json = format!(
            "{{\"first\":{{\"klucz\":\"sesja:S1\",\"t\":{}}},\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
             \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\"third\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}},\
             \"zly\":{{\"klucz\":\"sesja:X\",\"t\":\"nie\"}},\"przyszlosc\":{{\"klucz\":\"sesja:F\",\"t\":{}}},\
             \"nie_slownik\":5,\"tekstowy\":{{\"klucz\":\"\",\"t\":\"{}\"}},\
             \"granica\":{{\"klucz\":\"sesja:G\",\"t\":{}}}}}",
            t0 + 3650.0,
            t0 + 3600.0,
            t0 + 3690.0,
            t0 - 5000.0,
            t0 + 3800.0,
            t0 + 3695.0,
            t0 + 3100.0
        );
        fs::write(&telefony, json).unwrap();
        let wynik = zajete(&telefony, &zbior(&["sesja:S1"]), teraz).unwrap();
        let nazwy: Vec<&str> = wynik.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(nazwy, ["pulpit", "telefon:second", "telefon:tekstowy"]);
        assert_eq!(wynik[0].1, ("karta:t1".to_string(), t0 + 3600.0));
        assert_eq!(wynik[1].1, ("sesja:TG1".to_string(), t0 + 3690.0));
        assert_eq!(wynik[2].1, (String::new(), t0 + 3695.0));
        assert!(
            zajete(&t.sciezka().join("brak.json"), &HashSet::new(), teraz)
                .unwrap()
                .is_empty()
        );
        fs::write(&telefony, "{nie-json").unwrap();
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        fs::write(&telefony, "[]").unwrap();
        assert!(zajete(&telefony, &HashSet::new(), teraz).unwrap().is_empty());
        fs::write(&telefony, "{\"a\":{\"t\":0}}").unwrap();
        let wynik = zajete(&telefony, &HashSet::new(), 10.0).unwrap();
        assert_eq!(wynik, vec![("telefon:a".to_string(), (String::new(), 0.0))]);
    }

    #[test]
    fn blok_sklada_linie_dopasowuje_zasoby_i_ogranicza_do_limitu() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        fs::write(&baza, b"").unwrap();
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let wiersze = vec![
            wiersz(
                "p:inny",
                "jarvo",
                "Inna rozmowa",
                "w_toku",
                Some(t0 + 300.0),
                "[]",
                Some("sesja:S2"),
            ),
            wiersz(
                "k:open",
                "jarvo-web",
                "Otwarta karta",
                "w_toku",
                Some(t0 + 100.0),
                "[]",
                Some("karta:t1"),
            ),
            wiersz(
                "k:pytanie",
                "jarvo-ads",
                "Pytanie",
                "pytanie",
                Some(t0 + 120.0),
                "[]",
                Some("karta:t3"),
            ),
        ];
        let hermes = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(wiersze.clone())) };
        let telefony = t.sciezka().join("stan").join("telefon-zadania.json");
        fs::create_dir_all(telefony.parent().unwrap()).unwrap();
        fs::write(
            &telefony,
            format!(
                "{{\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
                 \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}},\
                 \"trzeci\":{{\"klucz\":\"sesja:STARA\",\"t\":{}}}}}",
                t0 + 3600.0,
                t0 + 3690.0,
                t0 - 5000.0
            ),
        )
        .unwrap();
        let wynik = blok(&baza, &telefony, "jarvo", &zbior(&["sesja:S2"]), teraz, &hermes).unwrap();
        let linie: Vec<&str> = wynik.lines().collect();
        assert_eq!(linie[0], NAGLOWEK);
        assert!(linie.len() <= MAKS_LINII);
        let g100 = godz(t0 + 100.0).unwrap();
        let g120 = godz(t0 + 120.0).unwrap();
        let g3690 = godz(t0 + 3690.0).unwrap();
        let linia_open = format!("jarvo-web · Otwarta karta · od {g100} · pulpit");
        let linia_pytanie = format!("jarvo-ads · Pytanie (czeka na odpowiedź) · od {g120}");
        let linia_second = format!("telefon:second · zajęty przez inne zadanie (sesja:TG1) · ostatni krok {g3690}");
        assert!(linie.contains(&linia_open.as_str()));
        assert!(linie.contains(&linia_pytanie.as_str()));
        assert!(linie.contains(&linia_second.as_str()));
        assert!(
            linie
                .iter()
                .all(|l| !l.contains("Inna rozmowa") && !l.contains("trzeci"))
        );

        let wynik = blok(&baza, &telefony, "jarvo", &HashSet::new(), teraz, &hermes).unwrap();
        let g300 = godz(t0 + 300.0).unwrap();
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo (twoja inna rozmowa) · Inna rozmowa · od {g300}"))
        );
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo-web · Otwarta karta · od {g100} · pulpit"))
        );
        assert!(
            wynik
                .lines()
                .any(|l| l == format!("jarvo-ads · Pytanie (czeka na odpowiedź) · od {g120}"))
        );

        let wynik = blok(&baza, &telefony, "jarvo-web", &zbior(&["karta:t1"]), teraz, &hermes).unwrap();
        assert!(!wynik.contains("Otwarta karta"));
        assert!(!wynik.contains("pulpit"));

        assert_eq!(
            blok(
                &baza.with_file_name("brak.db"),
                &telefony.with_file_name("brak.json"),
                "jarvo",
                &HashSet::new(),
                teraz,
                &bez_hermesa(),
            )
            .unwrap(),
            ""
        );

        let limit = (0..15)
            .map(|i| {
                let id = format!("k:{i:02}");
                wiersz(
                    &id,
                    "jarvo-web",
                    &format!("Zadanie {i}"),
                    "w_toku",
                    Some(t0 + i as f64),
                    "[]",
                    Some(id.as_str()),
                )
            })
            .collect::<Vec<_>>();
        let hermes_limit = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(limit.clone())) };
        let tekst = blok(
            &baza,
            &telefony.with_file_name("brak.json"),
            "jarvo",
            &HashSet::new(),
            t0 + 100.0,
            &hermes_limit,
        )
        .unwrap();
        let linie: Vec<&str> = tekst.lines().collect();
        assert_eq!(linie.len(), MAKS_LINII);
        assert_eq!(linie[0], NAGLOWEK);
        assert!(!tekst.contains("Zadanie 14"));
    }

    #[test]
    fn blok_zasoby_i_bledy_wartosci() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        fs::write(&baza, b"").unwrap();
        let t0 = 1_800_000_000.0;
        let wiersze = vec![
            wiersz("p:tekst", "jarvo", "Tytuł", "w_toku", Some(t0 + 60.0), "\"abc\"", None),
            wiersz("p:zle", "jarvo", "Tytuł", "w_toku", Some(t0 + 120.0), "nie-json", None),
        ];
        let hermes = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(wiersze.clone())) };
        let telefony = t.sciezka().join("brak.json");
        let tekst = blok(&baza, &telefony, "jarvo", &HashSet::new(), t0 + 100.0, &hermes).unwrap();
        assert!(tekst.contains("a, b, c"));
        assert_eq!(tekst.lines().filter(|l| l.contains("Tytuł")).count(), 2);

        let wiersze_5 = vec![wiersz(
            "p:tekst",
            "jarvo",
            "Tytuł",
            "w_toku",
            Some(t0 + 60.0),
            "5",
            None,
        )];
        let hermes_5 = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(wiersze_5.clone())) };
        let blad = blok(&baza, &telefony, "jarvo", &HashSet::new(), t0 + 100.0, &hermes_5).unwrap_err();
        assert_eq!(blad.to_string(), "'int' object is not iterable");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));

        let wiersze_start = vec![wiersz_z(
            "p:tekst",
            json!("jarvo"),
            json!("Tytuł"),
            "w_toku",
            json!("nie"),
            json!("[]"),
            Value::Null,
        )];
        let hermes_start = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(wiersze_start.clone())) };
        let blad = blok(&baza, &telefony, "jarvo", &HashSet::new(), t0 + 100.0, &hermes_start).unwrap_err();
        assert_eq!(blad.to_string(), "could not convert string to float: 'nie'");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn maszyna_mowi_kto_zajmuje_serwer_i_gdzie_isc() {
        let kat = Katalog::nowy();
        let plik = kat.sciezka().join("obraz.json");
        let obraz = |stan: &str| {
            json!({"at": 100.0, "maszyny": [
                {"id": "serwer", "rdzenie": 4, "zajete": 3.2, "stan": stan},
                {"id": "f1", "nazwa": "flota-01", "ciezka": true, "stan": "zajeta", "kto": []},
                {"id": "f3", "nazwa": "flota-03", "ciezka": true, "stan": "spi", "kto": []}
            ], "prace": [
                {"id": "s:op/Testy", "nazwa": "Testy", "rodzaj": "podagent", "cpu": 1.6},
                {"id": "sesja:moja", "nazwa": "Jarvo", "rodzaj": "rozmowa", "cpu": 0.8},
                {"id": "silnik", "nazwa": "silnik", "rodzaj": "tlo", "cpu": 0.4}
            ]})
        };
        std::fs::write(&plik, obraz("przeciazona").to_string()).unwrap();
        let moje = zbior(&["sesja:moja"]);
        let t = maszyna(&plik, &moje, 110.0);
        assert!(
            t.starts_with("Serwer zajęty w 80%: Testy 40%. Wolne maszyny: flota-03.\nBudowę"),
            "{t}"
        );
        assert_eq!(maszyna(&plik, &moje, 200.0), "", "stary obraz");
        std::fs::write(&plik, obraz("wolna").to_string()).unwrap();
        assert_eq!(maszyna(&plik, &moje, 110.0), "");
    }

    #[test]
    fn wywolaj_operacje_i_stale() {
        let t = Katalog::nowy();
        let baza = t.sciezka().join("os-floty.db");
        fs::write(&baza, b"").unwrap();
        let t0 = 1_800_000_000.0;
        let teraz = t0 + 3700.0;
        let wiersze = vec![wiersz(
            "p:1",
            "jarvo-web",
            "Strona",
            "w_toku",
            Some(t0 + 60.0),
            "[]",
            Some("karta:t1"),
        )];
        let hermes = |_: &str, _: Value| -> Result<Value, Blad> { Ok(Value::Array(wiersze.clone())) };

        let stale = wywolaj("stale", &json!({}), &hermes).unwrap();
        assert_eq!(stale["MAKS_LINII"], json!(MAKS_LINII));
        assert_eq!(stale["TYTUL_MAKS"], json!(TYTUL_MAKS));
        assert_eq!(stale["OKNO_S"], json!(OKNO_S));
        assert_eq!(stale["ZAJETY_S"], json!(ZAJETY_S));
        assert_eq!(stale["NAGLOWEK"], json!(NAGLOWEK));
        assert_eq!(
            stale["TWOJE"],
            json!({"sesja": "twoja inna rozmowa", "karta": "twoja karta"})
        );

        let zadania = |klucz| {
            wywolaj(
                "w_toku",
                &json!({
                    "baza": tekst_sciezki(&baza),
                    "wlasne": [klucz],
                    "teraz": teraz,
                }),
                &hermes,
            )
            .unwrap()
        };
        assert_eq!(zadania("karta:t1"), json!([]));
        let wynik = zadania("karta:t2");
        assert_eq!(wynik.as_array().unwrap().len(), 1);
        assert_eq!(wynik[0]["id"], json!("p:1"));
        assert_eq!(wynik[0]["klucz"], json!("karta:t1"));

        let telefony = t.sciezka().join("telefon-zadania.json");
        fs::write(
            &telefony,
            format!(
                "{{\"pulpit\":{{\"klucz\":\"karta:t1\",\"t\":{}}},\
                 \"second\":{{\"klucz\":\"sesja:TG1\",\"t\":{}}}}}",
                t0 + 3600.0,
                t0 + 3690.0
            ),
        )
        .unwrap();
        let zajete_val = wywolaj(
            "flota_teraz.zajete",
            &json!({
                "telefony": tekst_sciezki(&telefony),
                "wlasne": [],
                "teraz": teraz,
            }),
            &hermes,
        )
        .unwrap();
        assert_eq!(
            zajete_val,
            json!({
                "pulpit": ["karta:t1", t0 + 3600.0],
                "telefon:second": ["sesja:TG1", t0 + 3690.0],
            })
        );

        let blok_val = wywolaj(
            "wiedza.flota_teraz.blok",
            &json!({
                "baza": tekst_sciezki(&baza),
                "telefony": tekst_sciezki(&telefony),
                "profil": "jarvo",
                "wlasne": [],
                "teraz": teraz,
            }),
            &hermes,
        )
        .unwrap();
        assert!(blok_val.as_str().unwrap().starts_with(NAGLOWEK));

        let pusty = wywolaj(
            "blok",
            &json!({
                "baza": tekst_sciezki(&baza.with_file_name("brak.db")),
                "telefony": tekst_sciezki(&telefony.with_file_name("brak.json")),
                "profil": "jarvo",
                "wlasne": [],
            }),
            &bez_hermesa(),
        )
        .unwrap();
        assert_eq!(pusty, json!(""));

        let blad = wywolaj("nieznana", &json!({}), &hermes).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let blad = wywolaj("w_toku", &json!([]), &hermes).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
    }

    #[test]
    fn wartosci_blob_float_i_hex_w_wartosc_json() {
        assert_eq!(
            wartosc_z_json(&json!({"hex": "c5bc"})).unwrap(),
            WartoscSql::Blob(vec![0xc5, 0xbc])
        );
        assert_eq!(
            wartosc_z_json(&json!({"float": "inf"})).unwrap(),
            WartoscSql::Real(f64::INFINITY)
        );
        assert!(wartosc_z_json(&json!({"hex": "c"})).is_err());
        assert_eq!(repr_bajtow(b"a'b"), "b\"a'b\"");
        assert_eq!(tekst_sql(&WartoscSql::Blob(vec![0xc5, 0xbc])), "b'\\xc5\\xbc'");
        assert_eq!(
            wartosc_do_json(&WartoscSql::Blob(vec![0xc5, 0xbc])),
            json!({"hex": "c5bc"})
        );
        assert_eq!(float_do_json(f64::NAN), json!({"float": "nan"}));
    }
}
