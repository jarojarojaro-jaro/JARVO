use super::*;

#[cfg(test)]
mod testy_natywne;

use super::czekanie::warunek;
use super::dowod::{dowod_strony, opis_elementu_celu, z_werdyktem};
use super::paragon::{KluczParagonu, klucz, ma_stan_elementu, stan_klucze};
use indexmap::IndexMap;
use jarvo_fundament::system::py_strip;
use jarvo_logika_instalacji::zmiany_hosta::casefold;

/// Co zatrzymuje paczkę (`stop_on`), od najluźniejszego; odmowa twardych zasad zatrzymuje ją zawsze.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum StopPaczki {
    Odmowa,
    Blad,
    BezDowodu,
}

pub(crate) struct KrokPlan {
    pub(crate) tool: Option<String>,
    pub(crate) args: Map<String, Value>,
    pub(crate) czekaj: Option<(String, bool, String, f64)>,
    pub(crate) szukaj: Option<(String, String, f64)>,
}

struct UrlCzesci {
    scheme: String,
    netloc: String,
    hostname: Option<String>,
}

pub(crate) fn nr_indeksu(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Some(f as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

fn indeks_zerowy_lub_brak(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) => true,
        Some(Value::Bool(false)) => true,
        Some(Value::Number(n)) => n.as_f64().map(|f| f == 0.0).unwrap_or(false),
        _ => false,
    }
}

fn int_lub_zero(v: Option<&Value>) -> i64 {
    match v {
        None | Some(Value::Null) => 0,
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() { f.trunc() as i64 } else { 0 }
            } else {
                0
            }
        }
        Some(Value::String(s)) => {
            let t = s.trim();
            if t.is_empty() { 0 } else { t.parse::<i64>().unwrap_or(0) }
        }
        _ => 0,
    }
}

fn napis_z(v: Option<&Value>) -> String {
    napis(&tekst_lub_pusty(v))
}

fn tekst_odpowiedzi(wynik: &Value, sc: &Map<String, Value>) -> String {
    if let Some(v) = sc.get("message").filter(|v| prawda(v)) {
        return tekst_py(Some(v));
    }
    let mut wart: Option<&Value> = None;
    if let Some(content) = wynik.get("content").and_then(Value::as_array) {
        for c in content {
            if let Some(obj) = c.as_object()
                && obj.get("type").and_then(Value::as_str) == Some("text")
            {
                wart = obj.get("text").filter(|v| prawda(v));
                break;
            }
        }
    }
    match wart {
        Some(v) => tekst_py(Some(v)),
        None => String::new(),
    }
}

fn rowne_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => match (x.as_f64(), y.as_f64()) {
            (Some(u), Some(v)) => u == v,
            _ => false,
        },
        (Value::Bool(x), Value::Number(n)) | (Value::Number(n), Value::Bool(x)) => {
            n.as_f64().map(|z| z == if *x { 1.0 } else { 0.0 }).unwrap_or(false)
        }
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(u, v)| rowne_py(u, v)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).map(|w| rowne_py(v, w)).unwrap_or(false))
        }
        _ => false,
    }
}

fn podziel_url(url: &str) -> UrlCzesci {
    let mut oczyszczony = String::with_capacity(url.len());
    for c in url.chars() {
        if !matches!(c, '\t' | '\r' | '\n') {
            oczyszczony.push(c);
        }
    }
    let url = oczyszczony.trim_start_matches(|c: char| (c as u32) <= 0x20);
    let mut scheme = String::new();
    let mut reszta = url;
    let mut znaki = url.char_indices();
    if let Some((_, pierwszy)) = znaki.next()
        && pierwszy.is_ascii_alphabetic()
    {
        for (i, z) in url.char_indices().skip(1) {
            if z == ':' {
                scheme = url[..i].to_ascii_lowercase();
                reszta = &url[i + 1..];
                break;
            }
            if !(z.is_ascii_alphanumeric() || matches!(z, '+' | '.' | '-')) {
                break;
            }
        }
    }
    let mut netloc = String::new();
    if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        netloc = po[..koniec].to_owned();
    }
    let hostinfo = netloc.rsplit_once('@').map(|(_, h)| h).unwrap_or(netloc.as_str());
    let host = if let Some((_, po_naw)) = hostinfo.split_once('[') {
        po_naw.split_once(']').map(|(h, _)| h).unwrap_or(po_naw)
    } else {
        hostinfo.split_once(':').map(|(h, _)| h).unwrap_or(hostinfo)
    };
    let hostname = if host.is_empty() {
        None
    } else {
        Some(host.to_lowercase())
    };
    UrlCzesci {
        scheme,
        netloc,
        hostname,
    }
}

fn blad_raport(
    raport: &mut Map<String, Value>,
    i: usize,
    etykieta: &str,
    faza: &str,
    kod: &str,
    tekst: &str,
    dane: Map<String, Value>,
) -> (Value, String) {
    raport.insert("ok".to_owned(), Value::Bool(false));
    raport.insert("phase".to_owned(), Value::String(faza.to_owned()));
    raport.insert("code".to_owned(), Value::String(kod.to_owned()));
    raport.insert("message".to_owned(), Value::String(tekst.to_owned()));
    for (k, v) in dane {
        raport.insert(k, v);
    }
    let linia = format!("{}. {}: BŁĄD {}: {}", i + 1, etykieta, kod, tekst);
    (Value::Object(std::mem::take(raport)), linia)
}

/// Krok, którego skutek widać; brak możliwości sprawdzenia (`confirmed: null`) też nim nie jest.
fn skutek_kroku(raport: &Value) -> bool {
    raport
        .get("proof")
        .and_then(|d| d.get("confirmed"))
        .and_then(Value::as_bool)
        .unwrap_or(false)
}

/// Czy po tym kroku paczka staje. Pole, które po wpisie ma inną treść niż wpisana, zatrzymuje ją przy każdym
/// `stop_on`: następny krok („Zapłać”, „Wyślij”) działałby na wartości, której nikt nie chciał.
fn zatrzymuje(raport: &Value, stop: StopPaczki) -> bool {
    let ok_kroku = raport.get("ok").map(prawda).unwrap_or(false);
    let decision = raport.get("decision").map(prawda).unwrap_or(false);
    let time_budget = raport.get("phase").and_then(Value::as_str) == Some("time_budget");
    let bez_skutku = ok_kroku && !skutek_kroku(raport);
    // dowód wpisu ma pole `exact`; `confirmed: false` znaczy, że pole odczytano i ma co innego
    let zly_wpis = bez_skutku
        && raport
            .get("proof")
            .is_some_and(|d| d.get("exact").is_some() && d.get("confirmed") == Some(&Value::Bool(false)));
    !ok_kroku && (decision || stop >= StopPaczki::Blad || time_budget)
        || bez_skutku && stop == StopPaczki::BezDowodu
        || zly_wpis
}

impl Sterownik {
    /// Migawka tekstem jak w cua-driver (`- [numer] rola "napis"`); `nowe`: numery oznaczone `*` (obserwacja
    /// paczki: elementy, których nie było w stanie okna sprzed paczki).
    pub(crate) fn linie_migawki(&self, tytul: &str, elementy: &[Value], nowe: &HashSet<i64>) -> Vec<String> {
        let mut linie = vec![
            format!("{} elements", elementy.len()),
            format!("- AXWindow \"{}\"", tytul),
        ];
        for el in elementy.iter().take(400) {
            let depth = int_lub_zero(el.get("depth"));
            let wciecie = if depth + 1 > 0 {
                "  ".repeat((depth + 1) as usize)
            } else {
                String::new()
            };
            let idx_val = el.get("element_index");
            let gwiazdka = match idx_val.and_then(nr_indeksu) {
                Some(nr) if nowe.contains(&nr) => "*",
                _ => "",
            };
            let idx_s = tekst_py(idx_val);
            let rola_s = tekst_py(el.get("role"));
            let label_s = przyciety(&tekst_lub_pusty(el.get("label")), 80);
            let near = tekst_lub_pusty(el.get("near"));
            let near = if near.is_empty() { near } else { format!(" ({near})") };
            let offscreen = if ma_stan_elementu(el, "offscreen") {
                " (offscreen)"
            } else {
                ""
            };
            linie.push(format!(
                "{}- {}[{}] {} \"{}\"{}{}",
                wciecie, gwiazdka, idx_s, rola_s, label_s, near, offscreen
            ));
        }
        linie
    }

    /// Kroki paczki sprawdzone przed pierwszym (zły krok 4 nic nie zmienia): [{"tool" (None: sam wait_for),
    /// "args", "czekaj" (warunek wait_for przed działaniem), "szukaj" (napis, rola, limit s: cel napisem)}],
    /// obserwacja na końcu (argumenty get_window_state albo None) i co poza odmową zasad zatrzymuje paczkę
    /// (`stop_on`: `error` krok nieudany, `unconfirmed` także krok bez potwierdzonego skutku). Domyślne `pid`, `window_id` i `session` paczki dostaje każdy krok, `delivery_mode` i `snapshot_id`
    /// (do `element_index`) kroki z celem. Cel napisem: `name` (cua-driver) albo `text` (poza type_text, gdzie
    /// `text` to wpisywany tekst), opcjonalnie `role`; nie razem z numerem ani punktem.
    pub(crate) fn plan_paczki(&self, args: &Value) -> Wynik<(Vec<KrokPlan>, Option<Map<String, Value>>, StopPaczki)> {
        let kroki = match args.get("steps") {
            Some(Value::Array(a)) if !a.is_empty() && a.len() <= MAKS_KROKOW => a,
            _ => {
                return Err(Blad::nowy(
                    "invalid_batch",
                    format!("`steps`: lista od 1 do {} kroków", MAKS_KROKOW),
                ));
            }
        };
        let stop = match args.get("stop_on") {
            None => StopPaczki::Blad,
            Some(Value::String(s)) if s == "error" => StopPaczki::Blad,
            Some(Value::String(s)) if s == "refusal" => StopPaczki::Odmowa,
            Some(Value::String(s)) if s == "unconfirmed" => StopPaczki::BezDowodu,
            Some(_) => {
                return Err(Blad::nowy(
                    "invalid_batch",
                    "`stop_on`: error (domyślnie: każdy nieudany krok zatrzymuje paczkę), unconfirmed (także krok bez skutku) albo refusal (tylko odmowa twardych zasad)",
                ));
            }
        };
        let obserwacja: Option<Map<String, Value>> = match args.get("observe") {
            None | Some(Value::Null) => None,
            Some(Value::Bool(false)) => None,
            Some(Value::Bool(true)) => Some(Map::new()),
            Some(Value::Object(m)) => {
                if m.keys()
                    .any(|k| !matches!(k.as_str(), "include_screenshot" | "max_elements" | "window_id"))
                {
                    return Err(Blad::nowy(
                        "invalid_batch",
                        "`observe`: include_screenshot, max_elements, window_id",
                    ));
                }
                Some(m.clone())
            }
            Some(_) => {
                return Err(Blad::nowy(
                    "invalid_batch",
                    "`observe`: true albo obiekt z argumentami get_window_state",
                ));
            }
        };
        let mut domyslne = Map::new();
        for k in ["pid", "window_id", "session"] {
            if let Some(v) = args.get(k)
                && !v.is_null()
            {
                domyslne.insert(k.to_owned(), v.clone());
            }
        }
        let mut plan: Vec<KrokPlan> = Vec::new();
        for (i, krok) in kroki.iter().enumerate() {
            let zly = |tekst: String| -> Blad {
                Blad::nowy("invalid_batch", format!("krok {}: {}", i + 1, tekst)).z(json!({"krok": i as i64}))
            };
            let Some(krok_obj) = krok.as_object() else {
                return Err(zly("krok to obiekt {tool, args} albo {<narzędzie>: args}".to_owned()));
            };
            let akcje: Vec<&str> = krok_obj
                .keys()
                .map(|k| k.as_str())
                .filter(|k| !POLA_KROKU.contains(k))
                .collect();
            let nazwa_val: Option<Value>;
            let mut a_val: Value;
            if krok_obj.contains_key("tool") && akcje.is_empty() {
                nazwa_val = krok_obj.get("tool").cloned();
                a_val = krok_obj
                    .get("args")
                    .cloned()
                    .unwrap_or_else(|| Value::Object(Map::new()));
            } else if !krok_obj.contains_key("tool") && !krok_obj.contains_key("args") && akcje.len() == 1 {
                let k = akcje[0];
                nazwa_val = Some(Value::String(k.to_owned()));
                a_val = krok_obj.get(k).cloned().unwrap_or(Value::Null);
            } else if akcje.is_empty()
                && krok_obj
                    .keys()
                    .all(|k| k.as_str() == "wait_for" || k.as_str() == "timeout_ms")
                && krok_obj.contains_key("wait_for")
            {
                nazwa_val = None;
                a_val = Value::Object(Map::new());
            } else {
                return Err(zly(
                    "jeden krok to jedno działanie: {tool, args} albo {<narzędzie>: args}, opcjonalnie z wait_for i timeout_ms"
                        .to_owned(),
                ));
            }
            let mut nazwa: Option<String> = match nazwa_val {
                None | Some(Value::Null) => None,
                Some(Value::String(s)) => Some(s),
                Some(other) => Some(tekst_py(Some(&other))),
            };
            if let Some(n) = nazwa.clone() {
                for (k, cel) in ALIASY_KROKOW.iter() {
                    if *k == n.as_str() {
                        nazwa = Some((*cel).to_owned());
                        break;
                    }
                }
            }
            let mut czekaj: Option<Value> = krok_obj.get("wait_for").filter(|v| !v.is_null()).cloned();
            if nazwa.as_deref() == Some("wait_for") {
                if czekaj.is_some() {
                    return Err(zly("wait_for podany dwa razy".to_owned()));
                }
                nazwa = None;
                czekaj = Some(a_val).filter(|v| !v.is_null());
                a_val = Value::Object(Map::new());
            }
            if let Some(n) = nazwa.as_deref()
                && !KROKI_PACZKI.contains(&n)
            {
                let mut posortowane: Vec<&str> = KROKI_PACZKI.to_vec();
                posortowane.sort();
                let lista = posortowane.join(", ");
                return Err(zly(format!(
                    "{} nie może być krokiem paczki (działania: {} i wait_for; odczyt strony to `observe` na końcu paczki)",
                    n, lista
                )));
            }
            let a_obj = match a_val {
                Value::Object(m) => m,
                _ => return Err(zly("argumenty kroku to obiekt".to_owned())),
            };
            let mut czekaj_pars: Option<(String, bool, String, f64)> = None;
            if let Some(cv) = czekaj {
                if !cv.is_object() {
                    return Err(zly("wait_for to obiekt {text, gone, url, timeout_ms}".to_owned()));
                }
                match warunek(&cv) {
                    Ok(c) => czekaj_pars = Some(c),
                    Err(e) => return Err(zly(e.tekst)),
                }
            }
            let mut a = Map::new();
            for (k, v) in domyslne.iter() {
                a.insert(k.clone(), v.clone());
            }
            for (k, v) in a_obj {
                a.insert(k, v);
            }
            let n_str = nazwa.as_deref();
            if n_str != Some("navigate") && n_str.is_some() {
                if let Some(dm) = args.get("delivery_mode").filter(|v| !v.is_null())
                    && !a.contains_key("delivery_mode")
                {
                    a.insert("delivery_mode".to_owned(), dm.clone());
                }
                let ma_snapshot = args.get("snapshot_id").map(prawda).unwrap_or(false);
                if ma_snapshot
                    && !a.get("element_token").map(prawda).unwrap_or(false)
                    && (a.get("element_index").is_some_and(|v| !v.is_null())
                        || a.get("from_element").is_some_and(|v| !v.is_null()))
                    && !a.contains_key("snapshot_id")
                    && let Some(sv) = args.get("snapshot_id")
                {
                    a.insert("snapshot_id".to_owned(), sv.clone());
                }
            }
            let mut wzor: Option<Value> = a.remove("name").filter(|v| !v.is_null());
            if nazwa.as_deref() != Some("type_text") && a.contains_key("text") {
                if wzor.is_some() {
                    return Err(zly("cel napisem: `name` albo `text`, nie oba".to_owned()));
                }
                wzor = a.remove("text").filter(|v| !v.is_null());
            }
            let rola: Option<Value> = a.remove("role").filter(|v| !v.is_null());
            let mut szukaj: Option<(String, String, f64)> = None;
            if wzor.is_some() || rola.is_some() {
                let wzor_str = match wzor.as_ref() {
                    Some(Value::String(s)) => s.clone(),
                    _ => {
                        return Err(zly(
                            "cel napisem: `name` (albo `text`) z napisem elementu, opcjonalnie `role`".to_owned(),
                        ));
                    }
                };
                let wzor_norm = napis(&wzor_str);
                if wzor_norm.is_empty() {
                    return Err(zly(
                        "cel napisem: `name` (albo `text`) z napisem elementu, opcjonalnie `role`".to_owned(),
                    ));
                }
                if let Some(rv) = rola.as_ref() {
                    match rv {
                        Value::String(s) if !py_strip(s.as_str()).is_empty() => {}
                        _ => {
                            return Err(zly(
                                "`role` to nazwa roli (button, link, textfield, checkbox…)".to_owned()
                            ));
                        }
                    }
                }
                if nazwa.is_none() || matches!(nazwa.as_deref(), Some("navigate") | Some("drag")) {
                    let kto = nazwa.as_deref().filter(|s| !s.is_empty()).unwrap_or("wait_for");
                    return Err(zly(format!("{} nie ma celu napisem", kto)));
                }
                if a.get("element_token").map(prawda).unwrap_or(false)
                    || a.get("element_index").is_some_and(|v| !v.is_null())
                    || a.get("x").is_some_and(|v| !v.is_null())
                    || a.get("y").is_some_and(|v| !v.is_null())
                {
                    return Err(zly("cel numerem albo napisem, nie oba".to_owned()));
                }
                let _ = a.remove("snapshot_id");
                let limit = match krok_obj.get("timeout_ms") {
                    None | Some(Value::Null) => CZAS_SZUKANIA,
                    Some(Value::Bool(_)) => {
                        return Err(zly(format!(
                            "`timeout_ms` to liczba milisekund (najwyżej {})",
                            (CZAS_SZUKANIA_MAKS * 1000.0) as i64
                        )));
                    }
                    Some(Value::Number(n)) => {
                        let f = n.as_f64().unwrap_or(0.0);
                        if f < 0.0 {
                            return Err(zly(format!(
                                "`timeout_ms` to liczba milisekund (najwyżej {})",
                                (CZAS_SZUKANIA_MAKS * 1000.0) as i64
                            )));
                        }
                        (f / 1000.0).min(CZAS_SZUKANIA_MAKS)
                    }
                    Some(_) => {
                        return Err(zly(format!(
                            "`timeout_ms` to liczba milisekund (najwyżej {})",
                            (CZAS_SZUKANIA_MAKS * 1000.0) as i64
                        )));
                    }
                };
                let rola_str = match rola.as_ref() {
                    Some(Value::String(s)) => py_strip(s.as_str()).to_lowercase(),
                    _ => String::new(),
                };
                szukaj = Some((przyciety(&wzor_norm, MAKS_NAPIS), rola_str, limit));
            }
            plan.push(KrokPlan {
                tool: nazwa,
                args: a,
                czekaj: czekaj_pars,
                szukaj,
            });
        }
        Ok((plan, obserwacja, stop))
    }

    /// Element kroku po napisie w świeżej migawce okna, zrobionej przez `wykonaj` (wejście ją zapamiętuje, więc
    /// krok oceni tak jak klik numerem). Kandydaci: elementy migawki (widoczne, nieprzykryte; bez paska adresu)
    /// z napisem równym wzorowi, a gdy takich nie ma, z napisem, który go zawiera; z nich te w widoku, a gdy w widoku
    /// nie ma żadnego, te poza nim (sterownik je przewinie). Jeden: ({"element_token"}, opis celu). Kilka: odmowa
    /// `cel_niejednoznaczny` z kandydatami (numery z tej migawki); żaden po `limit` s: `brak_celu`.
    pub(crate) fn cel_napisem(
        &self,
        okno: &Okno,
        wzor: &str,
        rola: &str,
        limit: f64,
        wykonaj: &mut dyn FnMut(&str, Value) -> Value,
    ) -> (Option<Map<String, Value>>, Map<String, Value>) {
        let role_filter: Option<Vec<String>> = if rola.is_empty() {
            None
        } else {
            let mut znalezione: Option<Vec<String>> = None;
            for (k, v) in ROLE_CELU.iter() {
                if *k == rola {
                    znalezione = Some(v.iter().map(|s| (*s).to_owned()).collect());
                    break;
                }
            }
            Some(znalezione.unwrap_or_else(|| vec![rola.to_owned()]))
        };
        let szukany = casefold(wzor);
        let koniec = czas() + limit;
        loop {
            let mut w_args = Map::new();
            w_args.insert(
                "pid".to_owned(),
                match self.pid() {
                    Some(p) => json!(p),
                    None => Value::Null,
                },
            );
            w_args.insert("window_id".to_owned(), json!(okno.nr));
            w_args.insert("include_screenshot".to_owned(), Value::Bool(false));
            let w = wykonaj("get_window_state", Value::Object(w_args));
            let puste = Map::new();
            let sc = w.get("structuredContent").and_then(Value::as_object).unwrap_or(&puste);
            let sid_val = sc.get("snapshot_id");
            let sid_ok = matches!(sid_val, Some(Value::String(_)));
            let elements_ok = matches!(sc.get("elements"), Some(Value::Array(_)));
            if w.get("isError").map(prawda).unwrap_or(false) || !sid_ok || !elements_ok {
                let kod = tekst_lub(sc.get("code"), "migawka");
                let msg_src = tekst_lub_pusty(sc.get("message"));
                let msg = przyciety(&format!("nie udało się odczytać okna: {}", msg_src), 300);
                let mut err = Map::new();
                err.insert("code".to_owned(), Value::String(kod));
                err.insert("message".to_owned(), Value::String(msg));
                return (None, err);
            }
            let sid = sid_val.and_then(Value::as_str).unwrap_or("").to_owned();
            let elements = sc.get("elements").and_then(Value::as_array).unwrap();
            let mut elementy: Vec<&Value> = Vec::new();
            for e in elements {
                let Some(obj) = e.as_object() else {
                    continue;
                };
                if indeks_zerowy_lub_brak(obj.get("element_index")) {
                    continue;
                }
                if let Some(filtr) = role_filter.as_ref() {
                    let rola_el = obj.get("role").and_then(Value::as_str);
                    if !rola_el.is_some_and(|r| filtr.iter().any(|x| x.as_str() == r)) {
                        continue;
                    }
                }
                elementy.push(e);
            }
            let mut pasujace: Vec<&Value> = Vec::new();
            for rowny in [true, false] {
                let mut pas: Vec<&Value> = Vec::new();
                for e in elementy.iter() {
                    let cf = casefold(&napis_z(e.get("label")));
                    let ok = if rowny {
                        cf == szukany
                    } else {
                        cf.contains(szukany.as_str())
                    };
                    if ok {
                        pas.push(*e);
                    }
                }
                let widoczne: Vec<&Value> = pas
                    .iter()
                    .copied()
                    .filter(|e| !ma_stan_elementu(e, "offscreen"))
                    .collect();
                pasujace = if widoczne.is_empty() { pas } else { widoczne };
                if !pasujace.is_empty() {
                    break;
                }
            }
            if pasujace.len() == 1 {
                let e = pasujace[0];
                let Some(obj) = e.as_object() else {
                    continue;
                };
                let token = match obj.get("element_token") {
                    Some(Value::String(s)) if !s.is_empty() => s.clone(),
                    _ => format!("{}:{}", sid, tekst_py(obj.get("element_index"))),
                };
                let mut znaleziony = Map::new();
                znaleziony.insert("element_token".to_owned(), Value::String(token));
                let mut opis = Map::new();
                opis.insert(
                    "element_index".to_owned(),
                    obj.get("element_index").cloned().unwrap_or(Value::Null),
                );
                opis.insert("role".to_owned(), obj.get("role").cloned().unwrap_or(Value::Null));
                let label = przyciety(&tekst_lub_pusty(obj.get("label")), 120);
                opis.insert("label".to_owned(), Value::String(label));
                if let Some(near) = obj.get("near") {
                    opis.insert("near".to_owned(), near.clone());
                }
                opis.insert("snapshot_id".to_owned(), Value::String(sid));
                return (Some(znaleziony), opis);
            }
            if !pasujace.is_empty() {
                let mut kandydaci: Vec<Value> = Vec::new();
                for e in pasujace.iter().take(KANDYDACI) {
                    let Some(obj) = e.as_object() else {
                        continue;
                    };
                    let mut k = Map::new();
                    k.insert(
                        "element_index".to_owned(),
                        obj.get("element_index").cloned().unwrap_or(Value::Null),
                    );
                    k.insert("role".to_owned(), obj.get("role").cloned().unwrap_or(Value::Null));
                    k.insert(
                        "label".to_owned(),
                        Value::String(przyciety(&tekst_lub_pusty(obj.get("label")), 80)),
                    );
                    kandydaci.push(Value::Object(k));
                }
                let mut czesci_listy: Vec<String> = Vec::new();
                for k in kandydaci.iter() {
                    if let Some(obj) = k.as_object() {
                        let idx_s = tekst_py(obj.get("element_index"));
                        let rola_s = tekst_py(obj.get("role"));
                        let label_s = obj.get("label").and_then(Value::as_str).unwrap_or("");
                        czesci_listy.push(format!("[{}] {} „{}”", idx_s, rola_s, przyciety(label_s, 40)));
                    }
                }
                let lista = czesci_listy.join(", ");
                let wiecej = if pasujace.len() > KANDYDACI { ", …" } else { "" };
                let msg = format!(
                    "„{}” pasuje do {} elementów ({}{}); nic nie zrobione: wskaż jeden numerem (element_index z migawki {}) albo dokładniejszym napisem lub rolą",
                    przyciety(wzor, 60),
                    pasujace.len(),
                    lista,
                    wiecej,
                    sid
                );
                let mut err = Map::new();
                err.insert("code".to_owned(), Value::String("cel_niejednoznaczny".to_owned()));
                err.insert("snapshot_id".to_owned(), Value::String(sid));
                err.insert("kandydaci".to_owned(), Value::Array(kandydaci));
                err.insert("message".to_owned(), Value::String(msg));
                return (None, err);
            }
            if czas() >= koniec {
                let rola_czesc = if rola.is_empty() {
                    String::new()
                } else {
                    format!(" z rolą {}", rola)
                };
                let msg = format!(
                    "żaden element{} nie ma napisu „{}” (szukane {:.1} s); nic nie zrobione",
                    rola_czesc,
                    przyciety(wzor, 60),
                    limit
                );
                let mut err = Map::new();
                err.insert("code".to_owned(), Value::String("brak_celu".to_owned()));
                err.insert("snapshot_id".to_owned(), Value::String(sid));
                err.insert("message".to_owned(), Value::String(msg));
                return (None, err);
            }
            std::thread::sleep(Duration::from_secs_f64(0.3));
        }
    }

    /// Jeden krok paczki: limit czasu paczki, okno, wait_for przed działaniem, cel napisem i działanie przez
    /// `wykonaj`. (raport kroku, wiersz wyniku).
    pub(crate) fn krok_paczki(
        &self,
        i: usize,
        krok: &KrokPlan,
        start: f64,
        wykonaj: &mut dyn FnMut(&str, Value) -> Value,
        wl: Option<&str>,
    ) -> (Value, String) {
        let etykieta = krok
            .tool
            .as_deref()
            .filter(|s| !s.is_empty())
            .unwrap_or("wait_for")
            .to_owned();
        let mut raport = Map::new();
        raport.insert("index".to_owned(), json!(i as i64));
        raport.insert("tool".to_owned(), Value::String(etykieta.clone()));
        if czas() - start >= CZAS_PACZKI {
            let tekst = format!("paczka zużyła {:.0} s przed tym krokiem", CZAS_PACZKI);
            return blad_raport(
                &mut raport,
                i,
                &etykieta,
                "time_budget",
                "czas_paczki",
                &tekst,
                Map::new(),
            );
        }
        let mut a = krok.args.clone();
        if !a.contains_key("pid") {
            a.insert(
                "pid".to_owned(),
                match self.pid() {
                    Some(p) => json!(p),
                    None => Value::Null,
                },
            );
        }
        let brak_okna = matches!(a.get("window_id"), None | Some(Value::Null));
        if brak_okna {
            let nr = self.aktywne_okno(wl);
            a.insert("window_id".to_owned(), nr.map(|n| json!(n)).unwrap_or(Value::Null));
        }
        let okno = match a.get("window_id").and_then(jako_nr).and_then(|nr| self.okno(nr)) {
            Some(o) => o,
            None => {
                return blad_raport(
                    &mut raport,
                    i,
                    &etykieta,
                    "find",
                    "okno",
                    "nie ma takiego okna przeglądarki; zrób list_windows",
                    Map::new(),
                );
            }
        };
        raport.insert("window_id".to_owned(), json!(okno.nr));
        let mut cel = String::new();
        if let Some((tekst, znika, adres, limit)) = krok.czekaj.as_ref() {
            // działanie kroku ocenia `wykonaj`, ale samo czekanie czyta adres i treść strony już tutaj
            if let Some(wl) = wl
                && !self.nalezy(okno.nr, wl)
            {
                let dane = Map::from_iter([("next_step".to_owned(), json!("fresh_state"))]);
                return blad_raport(&mut raport, i, &etykieta, "find", "cudze_okno", CUDZE_OKNO, dane);
            }
            let (ok, ile, opis) = self.czekaj(&okno, tekst.as_str(), *znika, adres.as_str(), *limit);
            let mut wf = Map::new();
            wf.insert("met".to_owned(), Value::Bool(ok));
            wf.insert("waited_ms".to_owned(), json!(round_py(ile * 1000.0)));
            raport.insert("wait_for".to_owned(), Value::Object(wf));
            if !ok {
                let tekst_b = format!("po {:.1} s {}", ile, opis);
                return blad_raport(
                    &mut raport,
                    i,
                    &etykieta,
                    "wait_for",
                    "czas_minal",
                    &tekst_b,
                    Map::new(),
                );
            }
            if krok.tool.is_none() {
                let wiadomosc = format!("{} (po {:.1} s)", opis, ile);
                raport.insert("ok".to_owned(), Value::Bool(true));
                raport.insert("message".to_owned(), Value::String(wiadomosc.clone()));
                let dowod = json!({"confirmed": true, "text": "warunek spełniony"});
                let linia = format!("{}. wait_for: {}", i + 1, z_werdyktem(&wiadomosc, &dowod));
                raport.insert("proof".to_owned(), dowod);
                return (Value::Object(raport), linia);
            }
        }
        if let Some((wzor, rola, limit)) = krok.szukaj.as_ref() {
            let (znaleziony, opis_celu) = self.cel_napisem(&okno, wzor.as_str(), rola.as_str(), *limit, &mut *wykonaj);
            if znaleziony.is_none() {
                let mut dane = Map::new();
                let mut kod = String::from("blad");
                let mut tekst_b = String::new();
                for (k, v) in opis_celu.iter() {
                    if k.as_str() == "code" {
                        kod = tekst_py(Some(v));
                    } else if k.as_str() == "message" {
                        tekst_b = tekst_py(Some(v));
                    } else {
                        dane.insert(k.clone(), v.clone());
                    }
                }
                return blad_raport(&mut raport, i, &etykieta, "find", &kod, &tekst_b, dane);
            }
            if let Some(z) = znaleziony {
                for (k, v) in z {
                    a.insert(k, v);
                }
            }
            raport.insert("target".to_owned(), Value::Object(opis_celu));
        } else if let Some(opis) = self.cel_numerem(&a) {
            raport.insert("target".to_owned(), opis);
        }
        if let Some(opis) = raport.get("target") {
            let tekst = format!(
                " [{}] {}",
                tekst_py(opis.get("element_index")),
                opis_elementu_celu(opis)
            );
            cel = self.bez_hasla(&tekst);
        }
        let nazwa_wyk = krok.tool.as_deref().unwrap_or("");
        let wynik = wykonaj(nazwa_wyk, Value::Object(a));
        let sc: Map<String, Value> = wynik
            .get("structuredContent")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let tekst_oryg = tekst_odpowiedzi(&wynik, &sc);
        let ok = !wynik.get("isError").map(prawda).unwrap_or(false);
        let tekst_maska = self.bez_hasla(&tekst_oryg);
        raport.insert("ok".to_owned(), Value::Bool(ok));
        raport.insert("message".to_owned(), Value::String(przyciety(&tekst_maska, 600)));
        for k in [
            "effect",
            "code",
            "rule",
            "decision",
            "next_step",
            "zasloniety_przez",
            "dialog",
            "bank_po_kliku",
        ] {
            if let Some(v) = sc.get(k) {
                let vm = if matches!(k, "zasloniety_przez" | "dialog" | "bank_po_kliku") {
                    self.maskuj_wartosc(v)
                } else {
                    v.clone()
                };
                raport.insert(k.to_owned(), vm);
            }
        }
        let mut komunikat = tekst_maska;
        if ok {
            let dowod = sc
                .get("proof")
                .cloned()
                .unwrap_or_else(|| dowod_strony(sc.get("effect")));
            komunikat = z_werdyktem(&komunikat, &dowod);
            raport.insert("proof".to_owned(), dowod);
        } else {
            raport.insert("phase".to_owned(), Value::String("action".to_owned()));
        }
        let nazwa_linia = krok.tool.clone().unwrap_or_else(|| "None".to_owned());
        let blad_czesc = if ok {
            String::new()
        } else {
            format!("BŁĄD {}: ", tekst_lub(sc.get("code"), "blad"))
        };
        let linia = format!("{}. {}{}: {}{}", i + 1, nazwa_linia, cel, blad_czesc, komunikat);
        (Value::Object(raport), linia)
    }

    /// Element wskazany numerem albo tokenem, z migawki, z której jest ten numer: co klikamy, widać też w raporcie.
    fn cel_numerem(&self, a: &Map<String, Value>) -> Option<Value> {
        let (sid, nr) = match a.get("element_token").filter(|v| prawda(v)) {
            Some(t) => {
                let (sid, nr) = t.as_str()?.rsplit_once(':')?;
                (sid.to_owned(), nr.parse().ok()?)
            }
            None => (
                a.get("snapshot_id")?.as_str()?.to_owned(),
                nr_indeksu(a.get("element_index")?)?,
            ),
        };
        let m = self.migawka(&sid)?;
        let el = m
            .elementy
            .iter()
            .find(|e| e.get("element_index").and_then(nr_indeksu) == Some(nr))?;
        let mut opis = Map::new();
        for k in ["element_index", "role", "label", "near"] {
            if let Some(v) = el.get(k) {
                opis.insert(k.to_owned(), v.clone());
            }
        }
        opis.insert("snapshot_id".to_owned(), Value::String(sid));
        Some(Value::Object(opis))
    }

    fn maskuj_wartosc(&self, v: &Value) -> Value {
        match v {
            Value::String(s) => Value::String(self.bez_hasla(s)),
            Value::Array(a) => Value::Array(a.iter().map(|x| self.maskuj_wartosc(x)).collect()),
            Value::Object(o) => {
                let mut m = Map::new();
                for (k, x) in o.iter() {
                    m.insert(k.clone(), self.maskuj_wartosc(x));
                }
                Value::Object(m)
            }
            other => other.clone(),
        }
    }

    /// Paczka kroków w jednym wywołaniu (kontrakt run_steps cua-driver 0.38, najwyżej MAKS_KROKOW kroków
    /// i CZAS_PACZKI s). Każdy krok, także migawka do celu napisem i obserwacja na końcu, idzie przez `wykonaj`:
    /// w usłudze to wejście, czyli ta sama droga co pojedyncze wywołanie (twarde zasady na stronie po poprzednim
    /// kroku, świeży element, dziennik, ukrywanie sekretów). Odmowa zasad (`decision` w wyniku kroku: czlowiek,
    /// odmowa, wstrzymane) zatrzymuje paczkę zawsze, zwykły błąd kroku przy `stop_on: error` (domyślnie), a krok bez
    /// potwierdzonego skutku przy `unconfirmed`; kroki po zatrzymaniu nie idą. Każdy krok ma `proof`: co odczyt pola
    /// albo strony potwierdził, a czego nie; `unconfirmed` w wyniku to numery kroków bez potwierdzenia. Wynik: wiersz z paragonem na krok, structuredContent {ok, total, executed,
    /// failed_step, steps, observation}; przy zatrzymaniu `code`, `rule`, `decision` i `next_step` kroku na
    /// wierzchu (np. wymaga_czlowieka). `observe`: migawka okna po ostatnim kroku z `*` przy elementach, których
    /// nie było w stanie okna sprzed paczki (różnica od ostatniego odczytu albo działania).
    pub(crate) fn run_steps(
        &self,
        args: &Value,
        _konfig: &Value,
        wykonaj: &mut dyn FnMut(&str, Value) -> Value,
        wl: Option<&str>,
    ) -> Wynik<Value> {
        let (plan, obserwacja, stop) = match self.plan_paczki(args) {
            Ok(v) => v,
            Err(e) => {
                let failed = e.dane.get("krok").cloned().unwrap_or(Value::Null);
                let mut dane = Map::new();
                dane.insert("executed".to_owned(), json!(0));
                dane.insert("failed_step".to_owned(), failed);
                return Ok(blad(
                    "invalid_batch",
                    format!("run_steps odrzucone przed pierwszym krokiem: {}", e.tekst),
                    Value::Object(dane),
                ));
            }
        };
        let start = czas();
        let nr_paczki: Value = match args.get("window_id") {
            None | Some(Value::Null) => self.aktywne_okno(None).map(|n| json!(n)).unwrap_or(Value::Null),
            Some(v) => v.clone(),
        };
        let okno_paczki = jako_nr(&nr_paczki).and_then(|nr| self.okno(nr));
        let baza: Option<IndexMap<KluczParagonu, usize>> = okno_paczki.as_ref().and_then(|o| {
            let st = {
                let d = o.stan();
                d.stan.clone()
            };
            match st {
                Some(v) if prawda(&v) => Some(stan_klucze(&v)),
                _ => None,
            }
        });
        let mut raporty: Vec<Value> = Vec::new();
        let mut linie: Vec<String> = Vec::new();
        let mut zatrzymany: Option<usize> = None;
        let mut ostatnie_okno = nr_paczki.clone();
        for (i, krok) in plan.iter().enumerate() {
            let (raport, linia) = self.krok_paczki(i, krok, start, &mut *wykonaj, wl);
            raporty.push(raport.clone());
            linie.push(linia);
            if let Some(w) = raport.get("window_id") {
                ostatnie_okno = w.clone();
            }
            if zatrzymuje(&raport, stop) {
                zatrzymany = Some(i);
                break;
            }
        }
        let bez_dowodu: Vec<usize> = raporty
            .iter()
            .enumerate()
            .filter(|(_, r)| r.get("ok").is_some_and(prawda) && !skutek_kroku(r))
            .map(|(i, _)| i)
            .collect();
        let n = plan.len();
        let bledy = raporty
            .iter()
            .filter(|r| !r.get("ok").map(prawda).unwrap_or(false))
            .count();
        let naglowek = if let Some(z) = zatrzymany.filter(|z| bez_dowodu.contains(z)) {
            format!(
                "run_steps: krok {} z {} nie ma potwierdzonego skutku, więc paczka stanęła po nim; niewykonane: {}",
                z + 1,
                n,
                n - z - 1
            )
        } else if let Some(z) = zatrzymany {
            format!(
                "run_steps: krok {} z {} zatrzymał paczkę; wykonane przed nim: {}, niewykonane: {}",
                z + 1,
                n,
                z,
                n - z - 1
            )
        } else if bledy > 0 {
            format!(
                "run_steps: {} kroków, {} z błędem (stop_on: refusal, więc paczka szła dalej)",
                n, bledy
            )
        } else {
            format!("run_steps: {n}/{n} kroków wykonanych")
        };
        let naglowek = if bez_dowodu.is_empty() || zatrzymany.is_some_and(|z| bez_dowodu == [z]) {
            naglowek
        } else {
            let numery: Vec<String> = bez_dowodu.iter().map(|i| (i + 1).to_string()).collect();
            format!("{naglowek}; bez potwierdzonego skutku: {}", numery.join(", "))
        };
        let mut sc = Map::new();
        sc.insert("ok".to_owned(), Value::Bool(bledy == 0 && zatrzymany.is_none()));
        sc.insert("message".to_owned(), Value::String(naglowek.clone()));
        sc.insert("total".to_owned(), json!(n));
        sc.insert("executed".to_owned(), json!(raporty.len()));
        sc.insert(
            "failed_step".to_owned(),
            match zatrzymany {
                Some(z) => json!(z),
                None => Value::Null,
            },
        );
        sc.insert("unconfirmed".to_owned(), json!(bez_dowodu));
        sc.insert("steps".to_owned(), Value::Array(raporty.clone()));
        sc.insert("elapsed_ms".to_owned(), json!(round_py((czas() - start) * 1000.0)));
        if let Some(z) = zatrzymany {
            for k in ["code", "rule", "decision", "next_step"] {
                if let Some(v) = raporty[z].get(k) {
                    sc.insert(k.to_owned(), v.clone());
                }
            }
        }
        let mut obrazy: Vec<Value> = Vec::new();
        if let Some(obs) = obserwacja.as_ref() {
            let nr: Value = match obs.get("window_id") {
                Some(v) if !v.is_null() => v.clone(),
                _ => ostatnie_okno.clone(),
            };
            let maks_val: Value = match obs.get("max_elements") {
                Some(Value::Number(n)) if !n.is_f64() => {
                    if let Some(i) = n.as_i64() {
                        if i > 0 { json!(i) } else { json!(OBSERWACJA_MAKS) }
                    } else if let Some(u) = n.as_u64() {
                        if u > 0 { json!(u) } else { json!(OBSERWACJA_MAKS) }
                    } else {
                        json!(OBSERWACJA_MAKS)
                    }
                }
                _ => json!(OBSERWACJA_MAKS),
            };
            let include_screenshot = matches!(obs.get("include_screenshot"), Some(Value::Bool(true)));
            let mut w_args = Map::new();
            w_args.insert(
                "pid".to_owned(),
                match self.pid() {
                    Some(p) => json!(p),
                    None => Value::Null,
                },
            );
            w_args.insert("window_id".to_owned(), nr.clone());
            w_args.insert("include_screenshot".to_owned(), Value::Bool(include_screenshot));
            w_args.insert("max_elements".to_owned(), maks_val);
            let w = wykonaj("get_window_state", Value::Object(w_args));
            let osc_val: Value = match w.get("structuredContent") {
                Some(v) if v.is_object() => v.clone(),
                _ => json!({}),
            };
            let osc: Map<String, Value> = osc_val.as_object().cloned().unwrap_or_default();
            if w.get("isError").map(prawda).unwrap_or(false) || !matches!(osc.get("elements"), Some(Value::Array(_))) {
                let zrodlo = tekst_lub(osc.get("message"), "brak odczytu okna");
                let wiad = przyciety(&self.bez_hasla(&zrodlo), 300);
                let mut obs_out = Map::new();
                obs_out.insert("ok".to_owned(), Value::Bool(false));
                obs_out.insert("message".to_owned(), Value::String(wiad.clone()));
                sc.insert("observation".to_owned(), Value::Object(obs_out));
                linie.push(format!("obserwacja: BŁĄD {}", wiad));
            } else {
                let mut elementy: Vec<Value> = match osc.get("elements") {
                    Some(Value::Array(a)) => a.clone(),
                    _ => Vec::new(),
                };
                let warunek_bazy = baza.is_some() && rowne_py(&nr, &nr_paczki);
                let nowe: HashSet<i64> = if warunek_bazy {
                    self.nowe_od(baza.as_ref().unwrap(), &osc_val)
                } else {
                    HashSet::new()
                };
                for el in elementy.iter_mut() {
                    if let Some(obj) = el.as_object_mut() {
                        let idx = obj.get("element_index").and_then(nr_indeksu);
                        if let Some(idx) = idx
                            && nowe.contains(&idx)
                        {
                            obj.insert("new".to_owned(), Value::Bool(true));
                        }
                    }
                }
                let mut obs_out = Map::new();
                obs_out.insert("ok".to_owned(), Value::Bool(true));
                obs_out.insert("elements".to_owned(), Value::Array(elementy.clone()));
                for k in [
                    "snapshot_id",
                    "window_id",
                    "title",
                    "url",
                    "element_count",
                    "offscreen_count",
                    "covered_count",
                    "dialog",
                    "file_chooser",
                    "screenshot_error",
                    "warning",
                    "gmail_3ds",
                ] {
                    if let Some(v) = osc.get(k) {
                        obs_out.insert(k.to_owned(), v.clone());
                    }
                }
                if warunek_bazy {
                    obs_out.insert("new_count".to_owned(), json!(nowe.len()));
                }
                let ma_new_count = obs_out.contains_key("new_count");
                let tytul_obs = self.bez_hasla(&tekst_lub_pusty(osc.get("title")));
                let url_obs = self.bez_hasla(&tekst_lub_pusty(osc.get("url")));
                let nr_tekst = tekst_py(Some(&nr));
                let sid_tekst = tekst_py(osc.get("snapshot_id"));
                let mut linia = format!(
                    "obserwacja: okno {} „{}” {}; migawka {}",
                    nr_tekst, tytul_obs, url_obs, sid_tekst
                );
                if ma_new_count {
                    linia.push_str(&format!("; nowe od stanu sprzed paczki (*): {}", nowe.len()));
                }
                linie.push(linia);
                linie.extend(self.linie_migawki(&tytul_obs, &elementy, &nowe));
                if let Some(warn) = osc.get("warning").filter(|v| prawda(v)) {
                    linie.push(tekst_py(Some(warn)));
                }
                obrazy = w
                    .get("content")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|c| {
                                c.as_object().and_then(|o| o.get("type")).and_then(Value::as_str) == Some("image")
                            })
                            .cloned()
                            .collect()
                    })
                    .unwrap_or_default();
                sc.insert("observation".to_owned(), Value::Object(obs_out));
            }
        }
        let mut tekst_glowny = naglowek;
        if !linie.is_empty() {
            tekst_glowny.push('\n');
            tekst_glowny.push_str(&linie.join("\n"));
        }
        let mut content = vec![json!({"type": "text", "text": tekst_glowny})];
        content.extend(obrazy);
        let mut root = Map::new();
        root.insert("content".to_owned(), Value::Array(content));
        root.insert("structuredContent".to_owned(), Value::Object(sc));
        root.insert("isError".to_owned(), Value::Bool(zatrzymany.is_some()));
        Ok(Value::Object(root))
    }

    /// Numery elementów obserwacji, których nie było w stanie okna sprzed paczki: ten sam klucz co paragon
    /// (`klucz`: rola, napis, wartość, stany, trzech przodków) na napisach sprzed ukrycia sekretów (migawka
    /// w sterowniku), więc ukryty klucz w napisie nie robi z elementu nowego. Elementów bez napisu (kontenery)
    /// nie oznaczamy: przy kilku takich samych nie wiadomo, który doszedł.
    pub(crate) fn nowe_od(&self, baza: &IndexMap<KluczParagonu, usize>, osc: &Value) -> HashSet<i64> {
        let sid = tekst_lub_pusty(osc.get("snapshot_id"));
        let m = self.migawka(&sid);
        let mut surowe: HashMap<i64, (Value, Value)> = HashMap::new();
        if let Some(mig) = m.as_ref() {
            for el in mig.elementy.iter() {
                if let Some(obj) = el.as_object()
                    && let Some(idx) = obj.get("element_index").and_then(nr_indeksu)
                {
                    surowe.insert(
                        idx,
                        (
                            obj.get("role").cloned().unwrap_or(Value::Null),
                            obj.get("label").cloned().unwrap_or(Value::Null),
                        ),
                    );
                }
            }
        }
        let mut po_nr: IndexMap<i64, Value> = IndexMap::new();
        let elements = osc
            .get("elements")
            .and_then(Value::as_array)
            .map(|v| v.as_slice())
            .unwrap_or(&[]);
        for el in elements {
            let Some(obj) = el.as_object() else {
                continue;
            };
            let Some(idx_val) = obj.get("element_index").filter(|v| !v.is_null()) else {
                continue;
            };
            let Some(idx) = nr_indeksu(idx_val) else {
                continue;
            };
            let (rola_val, napis_val) = match surowe.get(&idx) {
                Some((r, l)) => ((*r).clone(), (*l).clone()),
                None => (
                    obj.get("role").cloned().unwrap_or(Value::Null),
                    obj.get("label").cloned().unwrap_or(Value::Null),
                ),
            };
            let rola_str = match &rola_val {
                Value::String(s) => s.clone(),
                other => tekst_py(Some(other)),
            };
            let label_str = tekst_lub_pusty(Some(&napis_val));
            let mut nowy = obj.clone();
            nowy.insert("role".to_owned(), Value::String(rola_str));
            nowy.insert("label".to_owned(), Value::String(label_str));
            po_nr.insert(idx, Value::Object(nowy));
        }
        let mut widok: HashMap<i64, &Value> = HashMap::new();
        for (k, v) in po_nr.iter() {
            widok.insert(*k, v);
        }
        let mut zostalo = baza.clone();
        let mut nowe: HashSet<i64> = HashSet::new();
        for (nr, el) in po_nr.iter() {
            if *nr == 0 {
                continue;
            }
            let k = klucz(el, &widok);
            let ile = zostalo.get(&k).copied().unwrap_or(0);
            if ile > 0 {
                if let Some(c) = zostalo.get_mut(&k) {
                    *c = ile - 1;
                }
            } else if el
                .get("label")
                .and_then(Value::as_str)
                .map(|s| !s.is_empty())
                .unwrap_or(false)
            {
                nowe.insert(*nr);
            }
        }
        nowe
    }

    /// Karta pod adres http(s), przez proxy filtrujące przeglądarki jak adres z paska, i paragon po wczytaniu
    /// strony (najwyżej CZAS_NAWIGACJI s ładowania, potem uspokojenie jak po każdym działaniu). Adres zasady oceniają
    /// tak jak tekst wpisany w pasek (zasady.py: navigate).
    pub(crate) fn navigate(&self, args: &Value) -> Wynik<Value> {
        let okno = self.okno_z(args)?;
        let url_raw = tekst_lub_pusty(args.get("url"));
        let url = py_strip(&url_raw).to_owned();
        let czesci = podziel_url(&url);
        if !(czesci.scheme.as_str() == "http" || czesci.scheme.as_str() == "https") || czesci.netloc.is_empty() {
            return Ok(blad(
                "adres",
                "navigate: tylko pełne adresy http:// i https://",
                json!({}),
            ));
        }
        let ma_dialog = { okno.stan().dialog.as_ref().map(prawda).unwrap_or(false) };
        if ma_dialog {
            return Ok(blad(
                "cel",
                "strona czeka na okno JavaScript: najpierw OK albo Anuluj (zrób get_window_state)",
                json!({}),
            ));
        }
        {
            let mut d = okno.stan();
            d.pasek = None;
        }
        self.przed(&okno);
        let wynik = self.cdp_czas(&okno.sesja, "Page.navigate", json!({"url": &url}), CZAS_NAWIGACJI)?;
        if let Some(err_val) = wynik.get("errorText").filter(|v| prawda(v)) {
            let err_s = tekst_py(Some(err_val));
            let host = czesci.hostname.clone().unwrap_or_default();
            let url_teraz = { okno.stan().url.clone() };
            let tekst_b = format!(
                "strona {} się nie otworzyła ({}): adres nie odpowiada albo filtr ruchu Komputera go nie przepuszcza (sieć lokalna, ten komputer)",
                host, err_s
            );
            let tekst_m = self.bez_hasla(&tekst_b);
            let mut dane = Map::new();
            dane.insert("url".to_owned(), Value::String(self.bez_hasla(&url_teraz)));
            return Ok(blad("nawigacja", tekst_m, Value::Object(dane)));
        }
        let koniec = czas() + CZAS_NAWIGACJI;
        loop {
            let (laduje, dialog) = {
                let d = okno.stan();
                (d.laduje, d.dialog.as_ref().map(prawda).unwrap_or(false))
            };
            if !(laduje != 0.0 && czas() < koniec && !dialog) {
                break;
            }
            std::thread::sleep(Duration::from_secs_f64(0.05));
        }
        self.odswiez_tytul(&okno);
        let tekst = format!("przejście pod {}", czesci.netloc);
        let delivery = tekst_lub(args.get("delivery_mode"), "background");
        let (tytul, url_teraz) = {
            let d = okno.stan();
            (d.tytul.clone(), d.url.clone())
        };
        let mut sc = Map::new();
        sc.insert("window_id".to_owned(), json!(okno.nr));
        sc.insert("title".to_owned(), Value::String(self.bez_hasla(&tytul)));
        sc.insert("url".to_owned(), Value::String(self.bez_hasla(&url_teraz)));
        let mut wynik_dzialania = self.po_dzialaniu(&okno, &tekst, &delivery, Value::Object(sc))?;
        let podejrzany = wynik_dzialania
            .get("structuredContent")
            .and_then(|v| v.get("effect"))
            .and_then(Value::as_str)
            == Some("suspected_noop");
        if podejrzany && wynik.get("loaderId").map(prawda).unwrap_or(false) {
            let nowy_tekst = self.bez_hasla(&format!("{}; strona wczytana od nowa, bez zmian", tekst));
            if let Some(root) = wynik_dzialania.as_object_mut() {
                if let Some(Value::Object(sc_map)) = root.get_mut("structuredContent") {
                    sc_map.insert("effect".to_owned(), Value::String("confirmed".to_owned()));
                    sc_map.insert("message".to_owned(), Value::String(nowy_tekst.clone()));
                }
                if let Some(Value::Array(content)) = root.get_mut("content")
                    && let Some(Value::Object(first)) = content.first_mut()
                {
                    first.insert("text".to_owned(), Value::String(nowy_tekst));
                }
            }
        }
        Ok(wynik_dzialania)
    }
}

#[cfg(test)]
mod testy_paczki {
    use super::*;

    #[test]
    fn pole_z_inna_trescia_niz_wpisana_zatrzymuje_paczke_zawsze() {
        let zly_wpis = json!({"ok": true, "tool": "type_text",
            "proof": {"confirmed": false, "text": "pole ma „125000”, a nie to, co miało być wpisane", "exact": false}});
        let dobry_wpis =
            json!({"ok": true, "proof": {"confirmed": true, "text": "pole ma wpisaną treść", "exact": true}});
        let klik_bez_zmiany = json!({"ok": true, "proof": {"confirmed": false, "text": "nic się nie zmieniło"}});
        let nieczytelne = json!({"ok": true, "proof": {"confirmed": null, "text": "skutku nie da się sprawdzić"}});
        for stop in [StopPaczki::Odmowa, StopPaczki::Blad, StopPaczki::BezDowodu] {
            assert!(zatrzymuje(&zly_wpis, stop), "{stop:?}");
            assert!(!zatrzymuje(&dobry_wpis, stop), "{stop:?}");
        }
        // klik bez widocznej zmiany i krok bez odczytu stają tylko przy `stop_on: unconfirmed`, jak dotąd
        for raport in [&klik_bez_zmiany, &nieczytelne] {
            assert!(!zatrzymuje(raport, StopPaczki::Blad));
            assert!(zatrzymuje(raport, StopPaczki::BezDowodu));
        }
        assert!(zatrzymuje(&json!({"ok": false}), StopPaczki::Blad));
        assert!(!zatrzymuje(&json!({"ok": false}), StopPaczki::Odmowa));
        assert!(zatrzymuje(&json!({"ok": false, "decision": true}), StopPaczki::Odmowa));
    }
}
