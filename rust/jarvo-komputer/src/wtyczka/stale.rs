//! Stałe, schemat narzędzia, teksty i drobne pomocniki wtyczki `jarvo-komputer`.
//! Przekład 1:1 z `komputer/plugin/__init__.py` (wyrocznia c69cbc2b).

pub(crate) use jarvo_fundament::wspolne::prawda;
use std::fmt;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use jarvo_fundament::json::{parsuj, tekst_pythona};
use jarvo_logika_komputera::komputer_sciezki::BladSciezki;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

pub(crate) const NAZWA: &str = "jarvo-komputer";
pub(crate) const GRUPA_ENV: &str = "JARVO_KOMPUTER_GRUPA";
pub(crate) const KARTA_EKRANU_ENV: &str = "JARVO_KOMPUTER_KARTA";
pub(crate) const ROZMOWA_ENV: &str = "JARVO_KOMPUTER_ROZMOWA";
pub(crate) const BEZCZYNNOSC: f64 = 300.0;

pub(crate) const CZAS_PATRZ: f64 = 60.0;
pub(crate) const CZAS_IDZ: f64 = 60.0;
pub(crate) const CZAS_CZEKAJ: f64 = 45.0;
pub(crate) const CZAS_KROKI: f64 = 150.0;
pub(crate) const CZAS_ODTWORZ: f64 = 150.0;
pub(crate) const CZAS_AUTORYZACJA: f64 = 45.0;
/// Po tylu sekundach `zadanie` nie zaczyna nowego planu.
pub(crate) const CZAS_ZADANIE: f64 = 90.0;

pub(crate) const MAKS_POKAZ_NAGRANIA: usize = 20;
pub(crate) const DOMYSLNIE_ELEMENTOW: i64 = 150;
pub(crate) const MAKS_ELEMENTOW: i64 = 400;
pub(crate) const MAKS_PROSBA: usize = 300;
pub(crate) const MAKS_WPISOW: i64 = 50;
pub(crate) const GMAIL: &str = "https://mail.google.com/mail/";

pub(crate) const STANY: [&str; 8] = [
    "offscreen",
    "checked",
    "pressed",
    "expanded",
    "selected",
    "disabled",
    "focused",
    "required",
];

pub(crate) const WYLACZONY: &str = "Komputer Jarva jest wyłączony albo jeszcze startuje. Właściciel włącza go na \
komputerze z Jarvem: jarvo komputer on (docs/KOMPUTER.md).";

pub(crate) const DALEJ: [(&str, &str); 5] = [
    (
        "ask_owner",
        "Dalej: to krok właściciela. `komputer` akcja=oddaj z dokładną prośbą (gdzie i co kliknąć), potem kanban_block \
z tym samym zdaniem (skill oddaj-ekran). Nie obchodź tego innym krokiem.",
    ),
    (
        "wait_for_owner",
        "Dalej: Komputer jest wstrzymany; nic nie klikaj, czekaj na właściciela.",
    ),
    (
        "wait_and_retry",
        "Dalej: odczekaj (przy zajętym ekranie podany czas, wait albo sleep) i spróbuj raz jeszcze; ekran dalej \
zajęty → stan w karcie i kanban_block z tym powodem, bez pracy obok.",
    ),
    (
        "fresh_state",
        "Dalej: najpierw akcja=patrz (albo idz), potem kroki z numerami z nowego patrz.",
    ),
    (
        "choose_another_way",
        "Dalej: zasady tego nie przepuszczą; inna droga bez tego działania.",
    ),
];

/// Zmienne otoczenia przekazywane przez cienki styk Pythona do programu wtyczki.
pub(crate) const KLUCZE_ENV: [&str; 18] = [
    "JARVO_ROOT",
    "HERMES_HOME",
    "HERMES_CUA_DRIVER_CMD",
    "JARVO_REPO",
    "JARVO_KOMPUTER_GRUPA",
    "JARVO_KOMPUTER_KARTA",
    "JARVO_KOMPUTER_ROZMOWA",
    "HERMES_KANBAN_TASK",
    "HERMES_KANBAN_BOARD",
    "HOME",
    "USERPROFILE",
    "PATH",
    "PATHEXT",
    "TMPDIR",
    "TEMP",
    "TMP",
    "SystemRoot",
    "ComSpec",
];

#[derive(Debug, Clone)]
pub(crate) enum BladKlienta {
    Polaczenie(String),
    Timeout(String),
}

impl fmt::Display for BladKlienta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladKlienta::Polaczenie(tekst) | BladKlienta::Timeout(tekst) => f.write_str(tekst),
        }
    }
}

#[derive(Debug)]
pub(crate) enum BladW {
    Sciezki(BladSciezki),
    Klient(BladKlienta),
    BrakBramki(String),
    Os(String),
    Wiadomosc(String),
}

impl fmt::Display for BladW {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladW::Sciezki(e) => e.fmt(f),
            BladW::Klient(e) => e.fmt(f),
            BladW::BrakBramki(tekst) | BladW::Os(tekst) | BladW::Wiadomosc(tekst) => f.write_str(tekst),
        }
    }
}

impl From<BladSciezki> for BladW {
    fn from(blad: BladSciezki) -> Self {
        BladW::Sciezki(blad)
    }
}

impl From<BladKlienta> for BladW {
    fn from(blad: BladKlienta) -> Self {
        BladW::Klient(blad)
    }
}

#[derive(Debug, Default)]
pub(crate) struct EnvZmiany {
    pub(crate) ustaw: Map<String, Value>,
    pub(crate) usun: Vec<Value>,
}

impl EnvZmiany {
    pub(crate) fn scal(&mut self, inne: EnvZmiany) {
        for (k, v) in inne.ustaw {
            self.ustaw.insert(k, v);
        }
        for k in inne.usun {
            if !self.usun.iter().any(|x| rowne_py(x, &k)) {
                self.usun.push(k);
            }
        }
    }

    pub(crate) fn pusta(&self) -> bool {
        self.ustaw.is_empty() && self.usun.is_empty()
    }

    pub(crate) fn do_json(&self) -> Option<Value> {
        if self.pusta() {
            return None;
        }
        let mut mapa = Map::new();
        mapa.insert("ustaw".to_owned(), Value::Object(self.ustaw.clone()));
        mapa.insert("usun".to_owned(), Value::Array(self.usun.clone()));
        Some(Value::Object(mapa))
    }
}

pub(crate) fn tekst_py(v: Option<&Value>) -> String {
    tekst_pythona(v.unwrap_or(&Value::Null))
}

pub(crate) fn tekst_or_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawda(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

pub(crate) fn split_join(s: &str) -> String {
    jarvo_fundament::system::py_split(s).collect::<Vec<_>>().join(" ")
}

pub(crate) fn skroc_znaki(s: &str, maks: usize) -> String {
    s.chars().take(maks).collect()
}

pub(crate) fn int_not_bool(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                None
            }
        }
        _ => None,
    }
}

pub(crate) fn int_any(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => int_not_bool(v),
    }
}

pub(crate) fn int_python(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() { Some(f.trunc() as i64) } else { None }
            } else {
                None
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::String(s) => parsuj::<i64>(s),
        _ => None,
    }
}

pub(crate) fn int_or_zero(v: Option<&Value>) -> i64 {
    match v {
        Some(x) if prawda(x) => int_python(x).unwrap_or(0),
        _ => 0,
    }
}

fn liczba_py(v: &Value) -> Option<f64> {
    match v {
        Value::Number(n) => n.as_f64(),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

pub(crate) fn rowne_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y.iter()).all(|(p, q)| rowne_py(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| rowne_py(v, w)))
        }
        _ => match (liczba_py(a), liczba_py(b)) {
            (Some(x), Some(y)) => x == y,
            _ => false,
        },
    }
}

pub(crate) fn zawiera_wartosc(v: &Value, szukane: &str) -> bool {
    match v {
        Value::Array(a) => a.iter().any(|x| rowne_py(x, &Value::String(szukane.to_owned()))),
        Value::String(s) => s.contains(szukane),
        Value::Object(m) => m.contains_key(szukane),
        _ => false,
    }
}

pub(crate) fn indeks_py(len: usize, idx: i64) -> Option<usize> {
    let n = len as i128;
    let i = idx as i128;
    let j = if i < 0 { n + i } else { i };
    if j >= 0 && j < n { Some(j as usize) } else { None }
}

pub(crate) fn zakres_py(len: usize, start: i64, stop: Option<i64>) -> (usize, usize) {
    let n = len as i128;
    let s = if start < 0 {
        (n + i128::from(start)).max(0)
    } else {
        i128::from(start).min(n)
    };
    let e = match stop {
        None => n,
        Some(k) => {
            if k < 0 {
                (n + i128::from(k)).max(0)
            } else {
                i128::from(k).min(n)
            }
        }
    };
    let e = e.max(s);
    (s as usize, e as usize)
}

pub(crate) fn slice_od(lista: &[Value], start: i64) -> Vec<Value> {
    let (s, e) = zakres_py(lista.len(), start, None);
    lista[s..e].to_vec()
}

pub(crate) fn po_ostatnim(s: &str) -> &str {
    s.split_once("://").map_or(s, |(_, b)| b)
}

pub(crate) fn nazwa_bledu_io(e: &io::Error) -> &'static str {
    use io::ErrorKind::{
        AlreadyExists, BrokenPipe, ConnectionRefused, ConnectionReset, NotFound, PermissionDenied, TimedOut, WouldBlock,
    };
    match e.kind() {
        NotFound => return "FileNotFoundError",
        PermissionDenied => return "PermissionError",
        TimedOut => return "TimeoutError",
        ConnectionRefused => return "ConnectionRefusedError",
        ConnectionReset => return "ConnectionResetError",
        BrokenPipe => return "BrokenPipeError",
        AlreadyExists => return "FileExistsError",
        WouldBlock => return "BlockingIOError",
        _ => {}
    }
    #[cfg(unix)]
    if let Some(kod) = e.raw_os_error() {
        if kod == libc::ENOENT || kod == libc::ENOTDIR {
            return "FileNotFoundError";
        }
        if kod == libc::EACCES || kod == libc::EPERM {
            return "PermissionError";
        }
        if kod == libc::ECONNREFUSED {
            return "ConnectionRefusedError";
        }
        if kod == libc::ETIMEDOUT {
            return "TimeoutError";
        }
        if kod == libc::EPIPE {
            return "BrokenPipeError";
        }
        if kod == libc::ECONNRESET {
            return "ConnectionResetError";
        }
        if kod == libc::EEXIST {
            return "FileExistsError";
        }
    }
    "OSError"
}

#[cfg(unix)]
pub(crate) fn nazwa_bledu_socket(e: &io::Error) -> &'static str {
    if e.kind() == io::ErrorKind::WouldBlock || e.kind() == io::ErrorKind::TimedOut {
        return "TimeoutError";
    }
    nazwa_bledu_io(e)
}

pub(crate) fn tekst_bledu_os(e: io::Error, program: &Path) -> String {
    jarvo_fundament::Blad::systemu(e, program).to_string()
}

pub(crate) fn tekst_bledu_bez_sciezki(e: io::Error) -> String {
    jarvo_fundament::Blad::bez_sciezki(e).to_string()
}

pub(crate) fn losowy_hex(ile: usize) -> Result<String, BladW> {
    let mut bajty = vec![0u8; ile];
    getrandom::getrandom(&mut bajty).map_err(|e| BladW::Os(format!("brak losowych bajtów: {e}")))?;
    const ZNAKI: &[u8; 16] = b"0123456789abcdef";
    let mut wynik = String::with_capacity(ile * 2);
    for b in bajty {
        wynik.push(char::from(ZNAKI[(b >> 4) as usize]));
        wynik.push(char::from(ZNAKI[(b & 0x0f) as usize]));
    }
    Ok(wynik)
}

pub(crate) fn czas_akcji(akcja: &str) -> Option<f64> {
    match akcja {
        "patrz" => Some(CZAS_PATRZ),
        "idz" => Some(CZAS_IDZ),
        "czekaj" => Some(CZAS_CZEKAJ),
        "kroki" => Some(CZAS_KROKI),
        "odtworz" => Some(CZAS_ODTWORZ),
        "autoryzacja" => Some(CZAS_AUTORYZACJA),
        "zadanie" => Some(CZAS_ZADANIE),
        _ => None,
    }
}

pub(crate) fn dalej_tekst(v: Option<&Value>) -> Option<&'static str> {
    let Value::String(klucz) = v? else {
        return None;
    };
    DALEJ.iter().find(|p| p.0 == klucz.as_str()).map(|p| p.1)
}

pub(crate) fn tekst_wyniku(wynik: &Value) -> String {
    let mut czesci: Vec<String> = Vec::new();
    if let Some(Value::Array(content)) = wynik.get("content") {
        for c in content {
            let Some(m) = c.as_object() else {
                continue;
            };
            if m.get("type").and_then(Value::as_str) != Some("text") {
                continue;
            }
            if let Some(Value::String(tekst)) = m.get("text") {
                czesci.push(tekst.clone());
            }
        }
    }
    czesci.join("\n")
}

pub(crate) fn blad_wynik(wynik: &Value) -> String {
    let puste = Map::new();
    let sc = wynik
        .get("structuredContent")
        .and_then(Value::as_object)
        .unwrap_or(&puste);
    let kod = match sc.get("code") {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => "blad".to_owned(),
    };
    let wiadomosc = match sc.get("message") {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => tekst_wyniku(wynik),
    };
    let mut linie = vec![format!("BŁĄD {kod}: {wiadomosc}")];
    if let Some(dalej) = dalej_tekst(sc.get("next_step")) {
        linie.push(dalej.to_owned());
    }
    linie.join("\n")
}

static POLE_KARTY_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(
        r"card.?number|cardnumber|card ?#|numer.?karty|expir|exp.?date|wa[żz]no|mm ?/ ?(?:yy|rr)|\bcvc|\bcvv|\bcvn\b|\bcid\b|\bcsc\b|security.?code|verification.?(?:code|value)|kod.?(?:bezpiecze|weryfik|cvc|cvv)|\bcc-(?:number|csc|exp)",
    )
    .case_insensitive(true)
    .build()
    .expect("wzór pola karty")
});

static ADRES_PARAGONU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|; )adres: ([^;\s]+)").expect("wzór adresu z paragonu"));

static NAZWA_PARAMU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z_][a-z0-9_]{0,30}\n?$").expect("wzór nazwy parametru"));

static EMAIL_3DS_RE: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(r"one.time passcode sent to my email")
        .case_insensitive(true)
        .build()
        .expect("wzór wyboru e-mail 3DS")
});

pub(crate) fn pole_karty(s: &str) -> bool {
    POLE_KARTY_RE.is_match(s)
}

pub(crate) fn adres_paragonu(s: &str) -> Option<String> {
    ADRES_PARAGONU_RE
        .captures(s)
        .and_then(|c| c.get(1))
        .map(|m| format!("https://{}", m.as_str()))
}

pub(crate) fn poprawna_nazwa_parametru(s: &str) -> bool {
    NAZWA_PARAMU_RE.is_match(s)
}

pub(crate) fn email_3ds(s: &str) -> bool {
    EMAIL_3DS_RE.is_match(s)
}

fn obj(pary: Vec<(&str, Value)>) -> Value {
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k.to_owned(), v);
    }
    Value::Object(mapa)
}

fn napis(s: &str) -> Value {
    Value::String(s.to_owned())
}

pub(crate) fn krok_schemat() -> Value {
    let mut properties = Map::new();
    let wpisy: [(&str, &str); 13] = [
        (
            "click",
            r#"{"element_index": 12} albo {"text": "Akceptuj", "role": "button"}"#,
        ),
        ("double_click", "jak click"),
        ("right_click", "jak click"),
        (
            "type_text",
            r#"{"name": "Szukaj", "text": "ekspres\n"} albo {"element_index": 3, "text": "…"}"#,
        ),
        ("press_key", r#"{"key": "Return"}, opcjonalnie "modifiers": ["ctrl"]"#),
        ("hotkey", r#"{"keys": ["ctrl", "a"]}"#),
        ("set_value", r#"{"element_index": 7, "value": "PL"}"#),
        ("scroll", r#"{"direction": "down", "amount": 5}"#),
        (
            "drag",
            r#"{"from_element": 3, "to_element": 9} albo {"from_x", "from_y", "to_x", "to_y"}"#,
        ),
        ("navigate", r#"{"url": "https://…"}"#),
        (
            "wait_for",
            r#"{"text": "Wyniki", "timeout_ms": 10000} (także "gone": true albo "url")"#,
        ),
        ("fill_card", r#"{"card": "solcard"}: karta z sejfu w polach karty"#),
        ("fill_password", r#"{"login": "jan@x.pl"}: hasło konta z sejfu"#),
    ];
    for (nazwa, opis) in wpisy {
        let mut pole = Map::new();
        pole.insert("type".to_owned(), napis("object"));
        pole.insert("additionalProperties".to_owned(), Value::Bool(true));
        pole.insert("description".to_owned(), napis(opis));
        properties.insert(nazwa.to_owned(), Value::Object(pole));
    }
    obj(vec![
        ("type", napis("object")),
        ("minProperties", Value::from(1)),
        ("maxProperties", Value::from(1)),
        ("additionalProperties", Value::Bool(true)),
        ("properties", Value::Object(properties)),
    ])
}

fn pole_typ(typ: &str, opis: &str) -> Value {
    obj(vec![("type", napis(typ)), ("description", napis(opis))])
}

fn pole_typ_enum(typ: &str, wartosci: &[&str], opis: Option<&str>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("type".to_owned(), napis(typ));
    mapa.insert(
        "enum".to_owned(),
        Value::Array(wartosci.iter().map(|s| napis(s)).collect()),
    );
    if let Some(opis) = opis {
        mapa.insert("description".to_owned(), napis(opis));
    }
    Value::Object(mapa)
}

pub(crate) fn schemat() -> Value {
    let mut properties = Map::new();
    properties.insert(
        "akcja".to_owned(),
        pole_typ_enum(
            "string",
            &[
                "stan",
                "dziennik",
                "oddaj",
                "idz",
                "patrz",
                "kroki",
                "czekaj",
                "sciezki",
                "zapisz_sciezke",
                "odtworz",
                "autoryzacja",
                "zadanie",
            ],
            None,
        ),
    );
    properties.insert(
        "prosba".to_owned(),
        pole_typ(
            "string",
            "Dla akcja=oddaj: co właściciel ma zrobić w oknie Komputera (VNC do pulpitu serwera, Tailscale), jednym \
zdaniem (gdzie i co kliknąć). Bez haseł, kodów i danych osobowych.",
        ),
    );
    properties.insert(
        "n".to_owned(),
        pole_typ(
            "integer",
            &format!("Dla akcja=dziennik: ile ostatnich wpisów (1–{MAKS_WPISOW}, domyślnie 20)."),
        ),
    );
    properties.insert(
        "adres".to_owned(),
        pole_typ(
            "string",
            "Dla akcja=idz: pełny adres http(s). Dla akcja=zadanie: strona, od której zacząć (bez niej: otwarta). Dla akcja=czekaj: fragment adresu karty albo wzór z *, na który \
czekasz.",
        ),
    );
    properties.insert(
        "cel".to_owned(),
        pole_typ(
            "string",
            "Dla akcja=zadanie: co zrobić na stronie, ze wszystkimi wartościami i z tym, czego nie ruszać; o co prosi \
właściciel, przepisz bez skracania, także postać odpowiedzi. Bez haseł, kodów i danych karty.",
        ),
    );
    properties.insert(
        "koniec".to_owned(),
        pole_typ(
            "string",
            "Dla akcja=zadanie: co strona pokazuje, gdy zadanie jest zrobione; napis w „cudzysłowie” musi wtedy stać na \
stronie słowo w słowo, więc cytuj tylko to, co widziałeś albo podał właściciel.",
        ),
    );
    properties.insert(
        "okno".to_owned(),
        pole_typ(
            "integer",
            "Numer karty (window_id) z Twoich okien; bez niego Twoja aktywna karta (każda rozmowa i karta kanbana ma \
własne okno).",
        ),
    );
    properties.insert(
        "maks".to_owned(),
        pole_typ(
            "integer",
            &format!(
                "Dla patrz i obserwuj: ile elementów (domyślnie {DOMYSLNIE_ELEMENTOW}, najwyżej {MAKS_ELEMENTOW})."
            ),
        ),
    );
    let mut kroki = Map::new();
    kroki.insert("type".to_owned(), napis("array"));
    kroki.insert("maxItems".to_owned(), Value::from(20));
    kroki.insert("items".to_owned(), krok_schemat());
    kroki.insert(
        "description".to_owned(),
        napis(
            r#"Dla akcja=kroki, po kolei: {"click": {"element_index": 12}}, {"click": {"text": "Odrzuć wszystkie"}} (cel napisem: napis elementu z patrz; dokładny wygrywa z fragmentem, kilka pasujących albo żaden = odmowa z numerami, nic nie kliknięte; opcjonalnie "role": button, link, textfield), {"type_text": {"name": "Szukaj", "text": "ekspres\n"}} (tu cel to name, a text to wpisywany tekst), {"press_key": {"key": "Return"}}, {"scroll": {"direction": "down", "amount": 5}}, {"set_value": {"element_index": 7, "value": "PL"}}, {"navigate": {"url": "https://…"}}, {"wait_for": {"text": "Wyniki", "timeout_ms": 10000}} (także "gone": true albo "url"), {"fill_card": {"card": "solcard"}} (karta płatnicza z sejfu po nazwie wpisu wpisana w pola karty, także w ramce Stripe; numeru nie widzisz i nie wpisujesz sam; na polecenie właściciela od razu, bez prośby o kliknięcie), {"fill_password": {"login": "jan@x.pl"}} (hasło konta w polach hasła strony: przy rejestracji nowe, losowe i zapisane w sejfie, przy logowaniu z sejfu tej domeny; hasła nie widzisz, o hasło nie pytasz właściciela). Numery: z ostatniego patrz albo obserwacji."#,
        ),
    );
    properties.insert("kroki".to_owned(), Value::Object(kroki));
    properties.insert(
        "obserwuj".to_owned(),
        pole_typ(
            "boolean",
            "Dla akcja=kroki: po ostatnim kroku migawka strony (jak patrz, z * przy nowych elementach). Ustaw, gdy po \
krokach chcesz czytać stronę albo działać dalej numerami.",
        ),
    );
    properties.insert(
        "stop_on".to_owned(),
        pole_typ_enum(
            "string",
            &["error", "unconfirmed", "refusal"],
            Some(
                "Dla akcja=kroki: error (domyślnie) – każdy nieudany krok kończy paczkę; unconfirmed – także krok bez \
potwierdzonego skutku; refusal – tylko odmowa zasad \
(np. krok „zamknij baner, jeśli jest”). Krok właściciela kończy paczkę zawsze.",
            ),
        ),
    );
    properties.insert(
        "tekst".to_owned(),
        pole_typ("string", "Dla akcja=czekaj: tekst, na który czekasz na stronie."),
    );
    properties.insert(
        "zniknie".to_owned(),
        pole_typ("boolean", "Dla akcja=czekaj z tekstem: czekaj, aż tekst zniknie."),
    );
    properties.insert(
        "sekundy".to_owned(),
        pole_typ(
            "number",
            "Dla akcja=czekaj: najdłużej ile sekund (domyślnie 10, najwyżej 30).",
        ),
    );
    properties.insert(
        "nazwa".to_owned(),
        pole_typ(
            "string",
            "Dla zapisz_sciezke i odtworz: nazwa ścieżki, cel jak dla człowieka, np. „olx szukaj z ceną”, „vinted \
logowanie”. Dla sciezki: pokaż kroki tej ścieżki.",
        ),
    );
    let mut parametry = Map::new();
    parametry.insert("type".to_owned(), napis("object"));
    parametry.insert("additionalProperties".to_owned(), obj(vec![("type", napis("string"))]));
    parametry.insert(
        "description".to_owned(),
        napis(
            r#"Dla zapisz_sciezke: wartości, których użyłeś i które zmieniają się między razami, np. {"fraza": "telefon", "cena_od": "60", "cena_do": "80"} (w ścieżce stają się znacznikami {fraza}). Dla odtworz: nowe wartości (bez podanej: przykład z zapisu); hasło tylko, gdy ścieżka go chce (parametr tajny), i nigdy nie trafia do pliku."#,
        ),
    );
    properties.insert("parametry".to_owned(), Value::Object(parametry));
    properties.insert(
        "opis".to_owned(),
        pole_typ("string", "Dla zapisz_sciezke: co ścieżka robi, jednym zdaniem."),
    );
    properties.insert(
        "sprawdz".to_owned(),
        pole_typ(
            "string",
            "Dla zapisz_sciezke: tekst, który jest na stronie na końcu udanej ścieżki (np. „Wyniki”, „Moje konto”); \
odtworz na niego czeka, a gdy wyniki mają własny adres z parametrami, odtworz idzie tam od razu (skrót). Może mieć \
znaczniki parametrów.",
        ),
    );
    properties.insert(
        "od".to_owned(),
        pole_typ(
            "integer",
            "Dla odtworz: od którego kroku ścieżki (1…), po samonaprawie albo kroku właściciela; z `od` cała ścieżka \
krok po kroku, bez skrótu. Dla zapisz_sciezke: od którego wpisu nagrania (numery w akcja=sciezki); bez niego ciągła \
praca na domenie ostatniego kroku.",
        ),
    );
    properties.insert(
        "domena".to_owned(),
        pole_typ("string", "Dla sciezki: tylko ścieżki tej domeny (np. olx.pl)."),
    );
    let mut parameters = Map::new();
    parameters.insert("type".to_owned(), napis("object"));
    parameters.insert("properties".to_owned(), Value::Object(properties));
    parameters.insert("required".to_owned(), Value::Array(vec![napis("akcja")]));
    obj(vec![
        ("name", napis("komputer")),
        (
            "description",
            napis(
                "Komputer Jarva (przeglądarka Jarva z twardymi zasadami). Polecenie dla jednej strony ze znanym końcem \
(formularz, wyszukanie z filtrem, zmiana wpisu, baner i odczyt wartości) zaczynasz od akcja=zadanie (adres, cel, koniec), bez idz \
i patrz przed nim: „ZROBIONE” ma dowód ze strony, „NIE ZROBIONE” oddaje powód, stan strony i co dalej. Resztę robisz krok po \
kroku: akcja=idz (adres) → akcja=patrz (drzewo z numerami: najpierw okna i banery, potem to, co widać) → akcja=kroki (do 20 działań w \
jednym wywołaniu: klik, pisanie, klawisz, przewijanie, przejście, czekanie; cel numerem z ostatniego patrz albo \
napisem; zasady sprawdzają każdy krok, paczka staje na pierwszym, który robi właściciel) → odczyt z `obserwuj: true` \
albo patrz. akcja=czekaj: tekst, jego zniknięcie albo adres (do 30 s). 3D Secure SolCard: akcja=autoryzacja (okno \
banku) wybiera e-mail, czeka na nową wiadomość i zwraca numery pól banku bez zrzutów. Użyj raz przy wyborze metody, \
nie klikaj ponownie Zapłać. computer_use tylko do zrzutu (canvas, wygląd, dowód kroku). akcja=stan: czy działa, czy \
jest pauza i dlaczego. akcja=dziennik: ostatnie decyzje twardych zasad. akcja=oddaj: oddajesz ekran właścicielowi z \
prośbą (np. „zaloguj się do panelu sklepu”, „kliknij Zapłać”): Ta rozmowa czeka na wznowienie przez właściciela; inne \
zadanie prowadź w osobnej sesji po sprawdzeniu stan. Ścieżki (powtarzalne przejścia, np. logowanie, wyszukanie z \
filtrem): akcja=sciezki (lista z parametrami i nagranie tej rozmowy) → akcja=odtworz (nazwa, parametry: cała ścieżka \
jednym wywołaniem, zasady na każdym kroku; krok, który nie pasuje, wraca z widokiem strony: zrób go sam przez kroki, \
potem odtworz z `od`, a poprawiona ścieżka zapisze się sama). Po udanej nowej ścieżce akcja=zapisz_sciezke (nazwa, \
parametry z wartościami, których użyłeś); hasła i kody nie trafiają do pliku.",
            ),
        ),
        ("parameters", Value::Object(parameters)),
    ])
}

pub(crate) fn rejestracja() -> Value {
    obj(vec![
        ("name", napis("komputer")),
        ("toolset", napis("komputer")),
        ("schema", schemat()),
        ("emoji", napis("🖥️")),
        (
            "description",
            napis(
                "Komputer Jarva: strony (idz, patrz, kroki, zadanie, czekaj), ścieżki (sciezki, zapisz_sciezke, odtworz), stan, \
dziennik twardych zasad, oddanie ekranu właścicielowi",
            ),
        ),
    ])
}

pub(crate) fn czasy() -> Value {
    let mut mapa = Map::new();
    mapa.insert("patrz".to_owned(), Value::from(CZAS_PATRZ));
    mapa.insert("idz".to_owned(), Value::from(CZAS_IDZ));
    mapa.insert("czekaj".to_owned(), Value::from(CZAS_CZEKAJ));
    mapa.insert("kroki".to_owned(), Value::from(CZAS_KROKI));
    mapa.insert("odtworz".to_owned(), Value::from(CZAS_ODTWORZ));
    mapa.insert("autoryzacja".to_owned(), Value::from(CZAS_AUTORYZACJA));
    mapa.insert("zadanie".to_owned(), Value::from(CZAS_ZADANIE));
    Value::Object(mapa)
}

pub(crate) fn teksty() -> Value {
    let mut dalej = Map::new();
    for (k, v) in DALEJ {
        dalej.insert(k.to_owned(), napis(v));
    }
    obj(vec![
        ("nazwa", napis(NAZWA)),
        ("wylaczony", napis(WYLACZONY)),
        ("dalej", Value::Object(dalej)),
    ])
}
