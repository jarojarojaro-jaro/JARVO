//! Treść i nagłówki żądań HTTP wspólne dla tras panelu: typ JSON, limit długości, liczby niefinitne w JSON jak
//! w `json.loads` Pythona i kodowania JSON (UTF-8, UTF-16, UTF-32).

use std::num::IntErrorKind;

use axum::body::{Body, Bytes, to_bytes};
use axum::http::HeaderMap;
use axum::response::Response;
use serde::de::DeserializeOwned;
use serde_json::{Map, Value};

/// Klucz obiektu, w który `parsuj_json` zamienia `NaN`, `Infinity` i `-Infinity`; walidatory odrzucają go jak złą
/// wartość pola.
pub(crate) const NIEFINIT: &str = "\u{0}jarvo_niefinit";

/// Nagłówek jako tekst; bajty spoza ASCII jak w latin-1.
pub(crate) fn naglowek(naglowki: &HeaderMap, nazwa: &str) -> Option<String> {
    naglowki
        .get(nazwa)
        .map(|v| v.as_bytes().iter().map(|&b| b as char).collect())
}

/// Bajty treści `application/json` do `maks`; inny typ to 415, za długa treść 413.
pub(crate) async fn bajty_json(naglowki: &HeaderMap, cialo: Body, maks: usize) -> Result<Bytes, Response> {
    let typ = naglowek(naglowki, "content-type").unwrap_or_default();
    let typ = typ.split(';').next().unwrap_or("");
    if jarvo_fundament::system::py_strip(typ).to_lowercase() != "application/json" {
        return Err(crate::blad(
            415,
            "zly_typ",
            "Treść musi być w JSON.",
            "The body must be JSON.",
        ));
    }
    let za_duze = || {
        crate::blad(
            413,
            "za_duze",
            "Za duża wiadomość: wyślij mniejsze albo mniej obrazów.",
            "The message is too large: send smaller or fewer images.",
        )
    };
    // hyper wpuszcza tylko długość z samych cyfr, więc zapisy liczb Pythona nie mają tu wejścia
    let za_dluga = |s: String| match s.parse::<u64>() {
        Ok(n) => n > maks as u64,
        Err(e) => *e.kind() == IntErrorKind::PosOverflow,
    };
    if naglowek(naglowki, "content-length").is_some_and(za_dluga) {
        return Err(za_duze());
    }
    to_bytes(cialo, maks).await.map_err(|_| za_duze())
}

/// Bajty treści do `maks` niezależnie od typu; dłuższa to 413, zanim cała trafi do pamięci.
pub(crate) async fn bajty_do(cialo: Body, maks: usize) -> Result<Bytes, Response> {
    to_bytes(cialo, maks).await.map_err(|_| {
        crate::blad(
            413,
            "za_duze",
            "Za długa treść żądania.",
            "The request body is too large.",
        )
    })
}

/// Treść `application/json` do `maks`: pusta to `{}`, `None` to niepoprawny JSON.
pub(crate) async fn json(naglowki: &HeaderMap, cialo: Body, maks: usize) -> Result<Option<Value>, Response> {
    let bajty = bajty_json(naglowki, cialo, maks).await?;
    Ok(if bajty.is_empty() {
        Some(Value::Object(Map::new()))
    } else {
        parsuj_json(&bajty)
    })
}

/// JSON jak parser Pydantic: `NaN`, `Infinity` i `-Infinity` poza napisami to wartości, które rozpoznaje
/// `czy_niefinit`.
pub(crate) fn parsuj_json(bajty: &[u8]) -> Option<Value> {
    json_z_niefinitami(bajty, |_| "{\"\\u0000jarvo_niefinit\":true}")
}

pub(crate) fn czy_niefinit(v: &Value) -> bool {
    v.as_object()
        .is_some_and(|m| m.len() == 1 && m.get(NIEFINIT).is_some_and(|x| x.as_bool() == Some(true)))
}

/// JSON jak `json.loads`: UTF-8 z BOM, a `NaN`, `Infinity` i `-Infinity` jako napisy `nan`, `inf` i `-inf`.
pub(crate) fn parsuj_json_napisy(bajty: &[u8]) -> Option<Value> {
    json_napisy_bez_bom(bajty.strip_prefix(&[0xEF, 0xBB, 0xBF]).unwrap_or(bajty))
}

/// To samo dla treści, z której znacznik BOM już zdjęto.
pub(crate) fn json_napisy_bez_bom(bajty: &[u8]) -> Option<Value> {
    json_z_niefinitami(bajty, |token| match token {
        "NaN" => "\"nan\"",
        "Infinity" => "\"inf\"",
        _ => "\"-inf\"",
    })
}

/// JSON, w którym tokeny `NaN`, `Infinity` i `-Infinity` poza napisami podmienia `zamiana`.
pub(crate) fn json_z_niefinitami<T: DeserializeOwned>(bajty: &[u8], zamiana: fn(&str) -> &'static str) -> Option<T> {
    if let Ok(v) = serde_json::from_slice(bajty) {
        return Some(v);
    }
    serde_json::from_str(&zamien_niefinity(std::str::from_utf8(bajty).ok()?, zamiana)).ok()
}

/// Tekst JSON, w którym `NaN`, `Infinity` i `-Infinity` poza napisami zastępuje `zamiana`.
pub(crate) fn zamien_niefinity(tekst: &str, zamiana: fn(&str) -> &'static str) -> String {
    let b = tekst.as_bytes();
    let mut out = String::with_capacity(tekst.len());
    let mut i = 0usize;
    let mut w_napisie = false;
    let mut po_ukosniku = false;
    while let Some(c) = tekst[i..].chars().next() {
        if w_napisie {
            if po_ukosniku {
                po_ukosniku = false;
            } else if c == '\\' {
                po_ukosniku = true;
            } else if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
        } else if let Some(token) = ["-Infinity", "Infinity", "NaN"]
            .into_iter()
            .find(|t| tekst[i..].starts_with(t))
        {
            let przed_ok = i == 0 || matches!(b[i - 1], b' ' | b'\t' | b'\n' | b'\r' | b'[' | b'{' | b',' | b':');
            let koniec = i + token.len();
            let po_ok =
                koniec >= b.len() || matches!(b[koniec], b' ' | b'\t' | b'\n' | b'\r' | b']' | b'}' | b',' | b':');
            if przed_ok && po_ok {
                out.push_str(zamiana(token));
                i = koniec;
                continue;
            }
        }
        out.push(c);
        i += c.len_utf8();
    }
    out
}

/// Liczba w zapytaniu jak w Pydantic: `inf`, `infinity` i `nan` bez względu na wielkość liter, `.5` i `5.`.
pub(crate) fn parsuj_float_pydantic(tekst: &str) -> Option<f64> {
    let t = tekst.trim();
    if t.is_empty() {
        return None;
    }
    let b = t.as_bytes();
    let znak_ujemny = b.first() == Some(&b'-');
    let i = if matches!(b.first().copied(), Some(b'+' | b'-')) {
        1
    } else {
        0
    };
    let reszta = &t[i..];
    if reszta.eq_ignore_ascii_case("inf") || reszta.eq_ignore_ascii_case("infinity") {
        return Some(if znak_ujemny { f64::NEG_INFINITY } else { f64::INFINITY });
    }
    if reszta.eq_ignore_ascii_case("nan") {
        return Some(f64::NAN);
    }
    let mut cyfry = 0usize;
    let mut kropka = false;
    let mut wykladnik = false;
    let mut j = i;
    while j < b.len() {
        match b[j] {
            b'0'..=b'9' => {
                cyfry += 1;
                j += 1;
            }
            b'.' if !kropka && !wykladnik => {
                kropka = true;
                j += 1;
            }
            b'e' | b'E' if !wykladnik && cyfry > 0 => {
                wykladnik = true;
                j += 1;
                if j < b.len() && matches!(b[j], b'+' | b'-') {
                    j += 1;
                }
                if j >= b.len() || !b[j].is_ascii_digit() {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if cyfry == 0 {
        return None;
    }
    let znak = if i == 1 { &t[..1] } else { "" };
    let (mantysa, wykl) = match reszta.find(['e', 'E']) {
        Some(pos) => (&reszta[..pos], Some(&reszta[pos..])),
        None => (reszta, None),
    };
    let mut normal = String::with_capacity(t.len() + 2);
    normal.push_str(znak);
    if let Some(bez) = mantysa.strip_prefix('.') {
        normal.push_str("0.");
        normal.push_str(bez);
    } else if let Some(bez) = mantysa.strip_suffix('.') {
        normal.push_str(bez);
        normal.push_str(".0");
    } else {
        normal.push_str(mantysa);
    }
    if let Some(w) = wykl {
        normal.push_str(w);
    }
    normal.parse::<f64>().ok()
}

fn dekoduj_utf16(b: &[u8], little: bool) -> Option<String> {
    if !b.len().is_multiple_of(2) {
        return None;
    }
    let iter = b.as_chunks::<2>().0.iter().map(|p| {
        if little {
            u16::from_le_bytes([p[0], p[1]])
        } else {
            u16::from_be_bytes([p[0], p[1]])
        }
    });
    let mut out = String::new();
    for r in char::decode_utf16(iter) {
        out.push(r.ok()?);
    }
    Some(out)
}

fn dekoduj_utf32(b: &[u8], little: bool) -> Option<String> {
    if !b.len().is_multiple_of(4) {
        return None;
    }
    let mut out = String::new();
    for p in b.as_chunks::<4>().0 {
        let kod = if little {
            u32::from_le_bytes([p[0], p[1], p[2], p[3]])
        } else {
            u32::from_be_bytes([p[0], p[1], p[2], p[3]])
        };
        out.push(char::from_u32(kod)?);
    }
    Some(out)
}

/// Kodowanie jak `json.detect_encoding`; `None`: pusta treść albo złe kodowanie.
pub(crate) fn dekoduj_json(b: &[u8]) -> Option<String> {
    if b.is_empty() {
        return None;
    }
    if b.starts_with(&[0xFF, 0xFE, 0x00, 0x00]) {
        return dekoduj_utf32(&b[4..], true);
    }
    if b.starts_with(&[0x00, 0x00, 0xFE, 0xFF]) {
        return dekoduj_utf32(&b[4..], false);
    }
    if b.starts_with(&[0xFF, 0xFE]) {
        return dekoduj_utf16(&b[2..], true);
    }
    if b.starts_with(&[0xFE, 0xFF]) {
        return dekoduj_utf16(&b[2..], false);
    }
    if b.starts_with(&[0xEF, 0xBB, 0xBF]) {
        return std::str::from_utf8(&b[3..]).ok().map(str::to_owned);
    }
    if b.len() >= 4 {
        if b[0] == 0 {
            return if b[1] == 0 {
                dekoduj_utf32(b, false)
            } else {
                dekoduj_utf16(b, false)
            };
        }
        if b[1] == 0 {
            return if b[2] == 0 && b[3] == 0 {
                dekoduj_utf32(b, true)
            } else {
                dekoduj_utf16(b, true)
            };
        }
    } else if b.len() == 2 {
        if b[0] == 0 {
            return dekoduj_utf16(b, false);
        }
        if b[1] == 0 {
            return dekoduj_utf16(b, true);
        }
    }
    std::str::from_utf8(b).ok().map(str::to_owned)
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn niefinity_zamieniaja_sie_tylko_poza_napisami() {
        let v = parsuj_json(br#"{"a": NaN, "b": "NaN \" Infinity", "c": [-Infinity]}"#).unwrap();
        assert!(czy_niefinit(&v["a"]) && czy_niefinit(&v["c"][0]));
        assert_eq!(v["b"], "NaN \" Infinity");
        assert_eq!(
            parsuj_json_napisy("\u{feff}[NaN, Infinity, -Infinity]".as_bytes()),
            Some(json!(["nan", "inf", "-inf"]))
        );
        assert_eq!(json_napisy_bez_bom("\u{feff}{}".as_bytes()), None);
        assert_eq!(json_z_niefinitami(b"[NaN]", |_| "null"), Some(json!([null])));
        assert_eq!(parsuj_json(b"{\"a\": NaNa}"), None);
    }

    #[tokio::test]
    async fn tresc_json_ma_typ_i_limit() {
        let naglowki = |typ: &'static str, dlugosc: &'static str| {
            let mut h = HeaderMap::new();
            h.insert("content-type", typ.parse().unwrap());
            h.insert("content-length", dlugosc.parse().unwrap());
            h
        };
        let kod = |r: Result<Option<Value>, Response>| r.unwrap_err().status().as_u16();
        let ok = naglowki("Application/JSON; charset=utf-8", "2");
        assert_eq!(json(&ok, Body::empty(), 4).await.unwrap(), Some(json!({})));
        assert_eq!(json(&ok, Body::from("[1]"), 4).await.unwrap(), Some(json!([1])));
        assert_eq!(json(&ok, Body::from("[1"), 4).await.unwrap(), None);
        assert_eq!(kod(json(&ok, Body::from("[1,2]"), 4).await), 413);
        assert_eq!(
            kod(json(&naglowki("application/json", "5"), Body::empty(), 4).await),
            413
        );
        let ponad_u64 = naglowki("application/json", "99999999999999999999");
        assert_eq!(kod(json(&ponad_u64, Body::empty(), 4).await), 413);
        assert_eq!(kod(json(&naglowki("text/plain", "2"), Body::empty(), 4).await), 415);
    }
}
