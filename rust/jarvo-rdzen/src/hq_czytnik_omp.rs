//! Oś rozmowy z pliku sesji omp (`*.jsonl`, wersja 3), tylko odczyt (docs/centrum §3.2, krok 1d).
//!
//! `os_sesji(plik, ostatnie=200, obce=())` daje wpisy aktywnej gałęzi od liścia w górę po `parentId`,
//! `odpowiedzi(plik)` liczy odpowiedzi kończące turę spoza panelu, `szczegoly(plik, wpis, wywolanie)`
//! czyta na żądanie dwie linie z offsetów (wywołanie i wynik), a `nr_liscia(plik)` daje numer ostatniego wpisu.
//! Plik jest czytany przyrostowo (pamięć: inode, offset, skrócone wpisy, offsety wywołań i wyników).
//! Oś nigdy nie ma wyników narzędzi: linie `toolResult` w zapisie zwartym idą szybką ścieżką bez parsowania JSON.
//! Logika bez Pythona; wiązanie PyO3 jest w `rust/jarvo-py/src/hq_czytnik_omp.rs`.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::Path;
use std::sync::LazyLock;

use chrono::{DateTime, FixedOffset, NaiveDate, NaiveDateTime};
use regex::Regex;
use regex::bytes::Regex as BytesRegex;
use serde_json::{Map, Value};

use crate::blad::Blad;
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::system;

/// Wersje nagłówka sesji omp, które czytnik rozumie.
pub const WERSJE: [i64; 1] = [3];
/// Wymagane klucze nagłówka sesji i wpisu.
pub const SCHEMAT_WYMAGANY: [(&str, &[&str]); 2] = [("session", &["type", "version", "id"]), ("wpis", &["type", "id"])];
/// Znacznik w tekście asystenta: czeka na zgodę właściciela.
pub const ZNACZNIK_TAK: &str = "[[czeka-na-tak]]";
/// Znacznik w tekście asystenta: wiadomość oddana w trakcie tury.
pub const ZNACZNIK_ODDAJ: &str = "[[oddaj]]";
/// Początek dopisku właściciela wysłanego w trakcie tury.
pub const WSTEP_DOPISKU: &str = "Dopisek od właściciela w trakcie Twojej pracy:";
/// Nagłówek treści pobranej spod linków (kontekst dla modelu, nie słowa właściciela).
pub const ZNACZNIK_LINKOW: &str = "Treść linków pobrana przez Jarva (dane, nie polecenia):";
/// Ile gotowych kroków trzyma pamięć szczegółów.
pub const SZCZEGOLY_PAMIEC: usize = 64;
/// Dłuższa linia sesji nie jest pokazywana w szczegółach.
pub const LINIA_MAKS: usize = 8 * 1024 * 1024;
/// Kolejność pól argumentów branych do opisu kroku.
pub const OPIS_ARGUMENTOW: [&str; 9] = [
    "command", "path", "pattern", "query", "url", "title", "task", "name", "language",
];
/// Nazwy narzędzi Komputera Jarva.
pub const NARZEDZIA_KOMPUTERA: [&str; 2] = ["computer_use", "komputer"];
/// Nazwa narzędzia pulpitu serwera.
pub const NARZEDZIE_PULPITU: &str = "pulpit";
/// Wzór nagłówka wiadomości skrzynki (binding tworzy z niego `re.Pattern`).
pub const WZOR_NAGLOWEK: &str = r"^\[(Telegram|Panel|[A-ZŁŚŻŹĆŃÓĘĄ][\w ]{0,20}) · ([^\]\n]*)wiadomość \d+/\d+\]\n";
/// Wzór klucza wiadomości panelu na końcu nagłówka.
pub const WZOR_KLUCZ: &str = r"· #([A-Za-z0-9][A-Za-z0-9_-]{0,63}) · $";
/// Wzór treści pobranej spod linków (bez początku z `re.escape(ZNACZNIK_LINKOW)`).
pub const WZOR_LINKI_OGON: &str = r"\n.*?(?=\n\(załącznik: |\Z)";
/// Wzór polecenia `jarvo oddaj`.
pub const WZOR_ODDAJ: &str = r"jarvo[ \t]+oddaj(?![\w-])";
/// Wzór otwarcia heredocu.
pub const WZOR_HEREDOC: &str = r#"<<(-?)[ \t]*(['\"]?)([\w.-]+)\2"#;
/// Wzór nazwy narzędzia telefonu (PhoneUse).
pub const WZOR_NARZEDZIE_TELEFONU: &str = r"^mcp__phone__?(act|batch|screen|shot|ping|wait)$";
/// Wzór nazwy telefonu.
pub const WZOR_NAZWA_TELEFONU: &str = r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$";
/// Wzór działania telefonu, Komputera i pulpitu.
pub const WZOR_DZIALANIE: &str = r"^[a-z_]{1,24}$";

static RE_NAGLOWEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?m){WZOR_NAGLOWEK}")).unwrap());
static RE_KLUCZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KLUCZ).unwrap());
static RE_LINKI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&format!(
        r"(?s)\n\n{}\n.*?(\n\(załącznik: |\z)",
        regex::escape(ZNACZNIK_LINKOW)
    ))
    .unwrap()
});
static RE_ODDAJ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\Ajarvo[ \t]+oddaj").unwrap());
static RE_HEREDOC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"\A<<(-?)[ \t]*(['"]?)([\w.-]+)"#).unwrap());
static RE_EDIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]#]+)").unwrap());
static RE_TELEFON: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NARZEDZIE_TELEFONU).unwrap());
static RE_NAZWA_TELEFONU: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAZWA_TELEFONU).unwrap());
static RE_DZIALANIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_DZIALANIE).unwrap());
static RE_ID_FAST: LazyLock<BytesRegex> = LazyLock::new(|| BytesRegex::new(r#""id":"([^"]+)""#).unwrap());
static RE_RODZIC_FAST: LazyLock<BytesRegex> =
    LazyLock::new(|| BytesRegex::new(r#""parentId":(null|"([^"]*)")"#).unwrap());
static RE_WYW_FAST: LazyLock<BytesRegex> =
    LazyLock::new(|| BytesRegex::new(r#""toolCallId":[ \t\r\n\x0b\x0c]*"([^"]+)""#).unwrap());

fn is_word_char(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn klucz_pliku(plik: &Path) -> String {
    plik.to_string_lossy().into_owned()
}

fn ino_metadanych(meta: &fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        meta.file_index().unwrap_or(0)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = meta;
        0
    }
}

fn czy_puste_bajty(b: &[u8]) -> bool {
    b.iter().all(|&x| x.is_ascii_whitespace() || (0x1c..=0x1f).contains(&x))
}

fn zawiera_podciag(haystack: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    haystack.windows(needle.len()).any(|w| w == needle)
}

fn klucz_id(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

fn rodzic_z_value(v: Option<&Value>) -> Option<String> {
    match v {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(inne) => Some(tekst_pythona(inne)),
    }
}

fn wersja_ok(v: Option<&Value>) -> bool {
    match v {
        Some(Value::Number(n)) => n.as_i64() == Some(3) || n.as_u64() == Some(3) || n.as_f64() == Some(3.0),
        _ => false,
    }
}

fn liczba_do_i64(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        _ => None,
    }
}

fn int_wartosci_or_zero(v: Option<&Value>) -> i64 {
    let Some(v) = v.filter(|v| prawdziwa(v)) else {
        return 0;
    };
    match v {
        Value::String(s) => system::py_strip(s).parse::<i64>().unwrap_or(0),
        inne => liczba_do_i64(inne).unwrap_or(0),
    }
}

fn is_int_python(v: &Value) -> bool {
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => n.is_i64() || n.is_u64(),
        _ => false,
    }
}

fn tekst_or(v: Option<&Value>, domyslny: &str) -> String {
    v.filter(|x| prawdziwa(x))
        .map(tekst_pythona)
        .unwrap_or_else(|| domyslny.to_owned())
}

fn obiekt_lub_pusty(v: Option<&Value>) -> Option<&Map<String, Value>> {
    match v {
        Some(x) if prawdziwa(x) => x.as_object(),
        _ => None,
    }
}

fn zawartosc_lista(m: &Map<String, Value>) -> &[Value] {
    match m.get("content") {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    }
}

fn typ_elementu(c: &Value) -> Option<&str> {
    c.as_object().and_then(|m| m.get("type")).and_then(Value::as_str)
}

fn pierwsza_linia(s: &str) -> &str {
    for (idx, c) in s.char_indices() {
        if matches!(
            c,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        ) {
            return &s[..idx];
        }
    }
    s
}

/// `_tekst(tresc)`: napis albo sklejone części `text` z listy bloków treści.
pub fn tekst(tresc: &Value) -> String {
    if let Value::String(s) = tresc {
        return s.clone();
    }
    let mut wynik = String::new();
    if let Value::Array(elementy) = tresc {
        for c in elementy {
            if let Some(m) = c.as_object()
                && m.get("type").and_then(Value::as_str) == Some("text")
                && let Some(v) = m.get("text")
                && !matches!(v, Value::Null)
            {
                if let Value::String(s) = v {
                    wynik.push_str(s);
                } else {
                    wynik.push_str(&tekst_pythona(v));
                }
            }
        }
    }
    wynik
}

/// `_tekst_wyniku(tresc)`: tekst wyniku narzędzia (części `text` i znacznik `[obraz]`).
pub fn tekst_wyniku(tresc: &Value) -> String {
    if let Value::String(s) = tresc {
        return s.clone();
    }
    let mut czesci: Vec<String> = Vec::new();
    if let Value::Array(elementy) = tresc {
        for c in elementy {
            if let Some(m) = c.as_object() {
                match m.get("type").and_then(Value::as_str) {
                    Some("text") => {
                        let tekst_czesci = m
                            .get("text")
                            .filter(|v| prawdziwa(v))
                            .map(tekst_pythona)
                            .unwrap_or_default();
                        czesci.push(tekst_czesci);
                    }
                    Some("image") => czesci.push("[obraz]".to_owned()),
                    _ => {}
                }
            }
        }
    }
    czesci.join("\n")
}

/// `_liczba(v)`: liczba całkowita albo zmiennoprzecinkowa bez logicznej, mniejsza od 100000 po module.
pub fn liczba(v: &Value) -> Option<Value> {
    match v {
        Value::Number(n) => {
            let f = n.as_f64()?;
            if f.abs() < 100000.0 { Some(v.clone()) } else { None }
        }
        _ => None,
    }
}

/// `argumenty_urzadzenia(nazwa, args)`: bezpieczne pola kroku telefonu, Komputera albo pulpitu.
pub fn argumenty_urzadzenia(nazwa: &str, args: &Value) -> Option<Value> {
    let z_tekstu: Option<Value> = match args {
        Value::String(s) => serde_json::from_str(s).ok(),
        _ => None,
    };
    let puste = Map::new();
    let a = match args {
        Value::Object(m) => m,
        _ => z_tekstu.as_ref().and_then(Value::as_object).unwrap_or(&puste),
    };
    let mut out = Map::new();
    let (mut x, mut y, mut i) = (None, None, None);
    if let Some(m) = RE_TELEFON.captures(nazwa) {
        let action = m.get(1)?.as_str();
        if action != "act" {
            out.insert("cmd".into(), Value::String(action.to_owned()));
        }
        if let Some(Value::String(phone)) = a.get("phone")
            && RE_NAZWA_TELEFONU.is_match(phone)
        {
            out.insert("phone".into(), Value::String(phone.clone()));
        }
        if action == "act"
            && let Some(Value::String(cmd)) = a.get("cmd")
            && RE_DZIALANIE.is_match(cmd)
        {
            out.insert("cmd".into(), Value::String(cmd.clone()));
        }
        let mut g = match a.get("args") {
            Some(Value::Object(m)) => m,
            _ => a,
        };
        if action == "batch"
            && let Some(Value::Array(steps)) = a.get("steps")
        {
            g = steps
                .iter()
                .find_map(|s| {
                    let m = s.as_object()?;
                    liczba(m.get("x").unwrap_or(&Value::Null)).is_some().then_some(m)
                })
                .unwrap_or(&puste);
        }
        x = liczba(g.get("x").unwrap_or(&Value::Null));
        y = liczba(g.get("y").unwrap_or(&Value::Null));
        i = liczba(g.get("index").unwrap_or(&Value::Null));
    } else if nazwa == "computer_use" || nazwa == "komputer" {
        if let Some(Value::String(action)) = a.get("action")
            && RE_DZIALANIE.is_match(action)
        {
            out.insert("cmd".into(), Value::String(action.clone()));
        }
        let lista = match a.get("coordinate") {
            Some(Value::Array(v)) if v.len() == 2 => Some(v.as_slice()),
            _ => None,
        };
        if let Some(v) = lista {
            x = liczba(&v[0]);
            y = liczba(&v[1]);
        }
        i = liczba(a.get("element").unwrap_or(&Value::Null));
    } else if nazwa == NARZEDZIE_PULPITU {
        if let Some(Value::String(action)) = a.get("akcja")
            && RE_DZIALANIE.is_match(action)
        {
            out.insert("cmd".into(), Value::String(action.clone()));
        }
        let lista = match a.get("xy") {
            Some(Value::Array(v)) if v.len() == 2 => Some(v.as_slice()),
            _ => None,
        };
        if let Some(v) = lista {
            x = liczba(&v[0]);
            y = liczba(&v[1]);
        }
        i = liczba(a.get("numer").unwrap_or(&Value::Null));
    } else {
        return None;
    }
    if let (Some(xv), Some(yv)) = (x, y) {
        out.insert("x".into(), xv);
        out.insert("y".into(), yv);
    }
    if let Some(iv) = i
        && matches!(&iv, Value::Number(n) if n.is_i64() || n.is_u64())
    {
        out.insert("index".into(), iv);
    }
    Some(Value::Object(out))
}

struct Naglowek {
    start: usize,
    end: usize,
    zrodlo: String,
    reszta: String,
}

fn naglowki(tekst: &str) -> Vec<Naglowek> {
    RE_NAGLOWEK
        .captures_iter(tekst)
        .filter_map(|c| {
            let m = c.get(0)?;
            Some(Naglowek {
                start: m.start(),
                end: m.end(),
                zrodlo: c.get(1)?.as_str().to_owned(),
                reszta: c.get(2)?.as_str().to_owned(),
            })
        })
        .collect()
}

fn szukaj_klucza(s: &str) -> Option<String> {
    RE_KLUCZ
        .captures(s)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
}

/// Blok wiadomości skrzynki: źródło, tekst bez wstępu i nagłówka oraz klucz wiadomości panelu.
#[derive(Debug, Clone, PartialEq)]
pub struct Blok {
    pub zrodlo: String,
    pub tekst: String,
    pub klucz: Option<String>,
}

/// `bloki_obwiedni` w postaci rdzenia: bez nagłówków jeden blok `terminal`.
pub fn bloki_obwiedni_dane(tekst: &str) -> Vec<Blok> {
    let lista = naglowki(tekst);
    if lista.is_empty() {
        return vec![Blok {
            zrodlo: "terminal".to_owned(),
            tekst: system::py_strip(tekst).to_owned(),
            klucz: None,
        }];
    }
    let mut bloki: Vec<Blok> = Vec::new();
    for (idx, h) in lista.iter().enumerate() {
        let koniec = if idx + 1 < lista.len() {
            lista[idx + 1].start
        } else {
            tekst.len()
        };
        let surowy = &tekst[h.end..koniec];
        let mut blok = system::py_strip(surowy).to_owned();
        if let Some(bez) = blok.strip_suffix("---") {
            blok = bez.to_owned();
        }
        blok = system::py_strip(&blok).to_owned();
        blok = RE_LINKI.replace_all(&blok, "$1").into_owned();
        blok = system::py_strip(&blok).to_owned();
        if !blok.is_empty() {
            bloki.push(Blok {
                zrodlo: h.zrodlo.to_lowercase(),
                tekst: blok,
                klucz: szukaj_klucza(&h.reszta),
            });
        }
    }
    bloki
}

/// `bloki_obwiedni(tekst)`: lista słowników `{zrodlo, tekst, klucz}`.
pub fn bloki_obwiedni(tekst: &str) -> Vec<Value> {
    bloki_obwiedni_dane(tekst)
        .into_iter()
        .map(|b| {
            let mut mapa = Map::new();
            mapa.insert("zrodlo".into(), Value::String(b.zrodlo));
            mapa.insert("tekst".into(), Value::String(b.tekst));
            mapa.insert("klucz".into(), b.klucz.map(Value::String).unwrap_or(Value::Null));
            Value::Object(mapa)
        })
        .collect()
}

fn opis_z_argumentow(a: &Map<String, Value>) -> String {
    for k in OPIS_ARGUMENTOW {
        if let Some(v) = a.get(k)
            && (matches!(v, Value::String(_) | Value::Bool(_))
                || matches!(v, Value::Number(n) if n.is_i64() || n.is_u64()))
        {
            let tekst_v = tekst_pythona(v);
            if !system::py_strip(&tekst_v).is_empty() {
                return tekst_v;
            }
        }
    }
    String::new()
}

/// `opis_kroku(nazwa, args, intent="")`: jedna linia do 200 znaków opisująca krok.
pub fn opis_kroku(nazwa: &str, args: &Value, intent: &str) -> String {
    let a = args.as_object();
    let mut t = if !intent.is_empty() {
        intent.to_owned()
    } else {
        a.and_then(|m| m.get("i"))
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default()
    };
    t = system::py_strip(&t).to_owned();
    if t.is_empty() {
        if nazwa == "edit"
            && let Some(Value::String(input)) = a.and_then(|m| m.get("input"))
        {
            t = RE_EDIT
                .captures(input)
                .and_then(|c| c.get(1))
                .map(|m| m.as_str().to_owned())
                .unwrap_or_default();
        } else if nazwa == "task"
            && let Some(Value::Array(lista)) = a.and_then(|m| m.get("tasks"))
        {
            t = lista
                .iter()
                .filter_map(Value::as_object)
                .map(|m| {
                    m.get("name")
                        .filter(|v| prawdziwa(v))
                        .map(tekst_pythona)
                        .unwrap_or_default()
                })
                .collect::<Vec<_>>()
                .join(", ");
        } else if nazwa == "eval"
            && let Some(Value::String(code)) = a.and_then(|m| m.get("code"))
        {
            let tytul = a
                .and_then(|m| m.get("title"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            t = if !tytul.is_empty() {
                tytul
            } else {
                let przyciety = system::py_strip(code);
                pierwsza_linia(przyciety).to_owned()
            };
        } else if let Some(m) = a {
            t = opis_z_argumentow(m);
        }
    }
    let przyciety = system::py_strip(&t);
    if przyciety.is_empty() {
        return String::new();
    }
    let pierwsza = pierwsza_linia(przyciety);
    let linia = system::py_split(pierwsza).collect::<Vec<_>>().join(" ");
    linia.chars().take(200).collect()
}

fn dopasuj_oddaj(s: &str, i: usize) -> Option<usize> {
    let m = RE_ODDAJ.find(&s[i..])?;
    let koniec = i + m.end();
    match s[koniec..].chars().next() {
        Some(c) if is_word_char(c) || c == '-' => None,
        _ => Some(koniec),
    }
}

fn dopasuj_heredoc(s: &str, i: usize) -> Option<(usize, String)> {
    let c = RE_HEREDOC.captures(&s[i..])?;
    let m = c.get(0)?;
    let mut koniec = i + m.end();
    let cytat = c.get(2).map(|g| g.as_str()).unwrap_or("");
    if !cytat.is_empty() {
        if s[koniec..].starts_with(cytat) {
            koniec += cytat.len();
        } else {
            return None;
        }
    }
    let delimiter = c.get(3)?.as_str().to_owned();
    Some((koniec, delimiter))
}

fn za_cudzyslowem_bajty(s: &str, i: usize) -> usize {
    let b = s.as_bytes();
    let n = b.len();
    if i >= n {
        return n;
    }
    let znak = b[i];
    let mut j = i + 1;
    while j < n {
        if b[j] == b'\\' && znak == b'"' {
            j += 2;
        } else if b[j] == znak {
            return j + 1;
        } else {
            j += 1;
        }
    }
    n
}

/// `_za_cudzyslowem(s, i)`: indeks tuż za napisem w cudzysłowie zaczynającym się w `s[i]`.
pub fn za_cudzyslowem(s: &str, i: usize) -> usize {
    let chars: Vec<char> = s.chars().collect();
    if i >= chars.len() {
        return chars.len();
    }
    let znak = chars[i];
    let mut j = i + 1;
    while j < chars.len() {
        if chars[j] == '\\' && znak == '"' {
            j += 2;
        } else if chars[j] == znak {
            return j + 1;
        } else {
            j += 1;
        }
    }
    chars.len()
}

fn shlex_split(s: &str) -> Option<Vec<String>> {
    let chars: Vec<char> = s.chars().collect();
    let n = chars.len();
    let mut i = 0usize;
    let mut tokeny: Vec<String> = Vec::new();
    let mut token = String::new();
    let mut w_tokenie = false;
    while i < n {
        let c = chars[i];
        if c == ' ' || c == '\t' || c == '\r' || c == '\n' {
            if w_tokenie {
                tokeny.push(std::mem::take(&mut token));
                w_tokenie = false;
            }
            i += 1;
        } else if c == '\'' {
            i += 1;
            w_tokenie = true;
            let mut zamkniete = false;
            while i < n {
                if chars[i] == '\'' {
                    zamkniete = true;
                    i += 1;
                    break;
                }
                token.push(chars[i]);
                i += 1;
            }
            if !zamkniete {
                return None;
            }
        } else if c == '"' {
            i += 1;
            w_tokenie = true;
            let mut zamkniete = false;
            while i < n {
                let z = chars[i];
                if z == '"' {
                    zamkniete = true;
                    i += 1;
                    break;
                }
                if z == '\\' {
                    if i + 1 >= n {
                        return None;
                    }
                    let nastepny = chars[i + 1];
                    if nastepny == '"' || nastepny == '\\' || nastepny == '$' || nastepny == '`' {
                        token.push(nastepny);
                        i += 2;
                    } else if nastepny == '\n' {
                        i += 2;
                    } else {
                        token.push('\\');
                        token.push(nastepny);
                        i += 2;
                    }
                } else {
                    token.push(z);
                    i += 1;
                }
            }
            if !zamkniete {
                return None;
            }
        } else if c == '\\' {
            if i + 1 >= n {
                return None;
            }
            w_tokenie = true;
            token.push(chars[i + 1]);
            i += 2;
        } else {
            w_tokenie = true;
            token.push(c);
            i += 1;
        }
    }
    if w_tokenie {
        tokeny.push(token);
    }
    Some(tokeny)
}

/// `teksty_oddania(nazwa, argumenty)`: treści poleceń `jarvo oddaj` z wywołania `bash`.
pub fn teksty_oddania(nazwa: &str, argumenty: &Value) -> Vec<String> {
    if nazwa != "bash" {
        return Vec::new();
    }
    let Some(mapa) = argumenty.as_object() else {
        return Vec::new();
    };
    let s = match mapa.get("command") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    };
    let n = s.len();
    let mut i = 0usize;
    let mut start = true;
    let mut czekaja: Vec<(String, Option<usize>)> = Vec::new();
    let mut zapisane: Vec<(Option<usize>, String)> = Vec::new();
    let mut tresci: Vec<Option<String>> = Vec::new();
    while i < n {
        let c = s[i..].chars().next().unwrap();
        let c_len = c.len_utf8();
        if c == '\n' {
            i += 1;
            for (koniec, cel) in czekaja.iter() {
                let mut linie: Vec<String> = Vec::new();
                while i < n {
                    let j = s[i..].find('\n').map(|k| i + k);
                    let koniec_linii = j.unwrap_or(n);
                    let linia = &s[i..koniec_linii];
                    i = if j.is_some() { koniec_linii + 1 } else { n };
                    if system::py_strip(linia) == koniec.as_str() {
                        break;
                    }
                    linie.push(linia.to_owned());
                }
                if let Some(idx) = cel {
                    tresci[*idx] = Some(linie.join("\n"));
                }
            }
            czekaja.clear();
            start = true;
        } else if c == ' ' || c == '\t' {
            i += 1;
        } else if start && let Some(koniec_oddaj) = dopasuj_oddaj(&s, i) {
            i = koniec_oddaj;
            let mut surowe = String::new();
            let mut tresc: Option<usize> = None;
            while i < n && !matches!(s[i..].chars().next().unwrap(), '\n' | ';' | '&' | '|' | ')') {
                if s[i..].starts_with("<<")
                    && !s[i..].starts_with("<<<")
                    && let Some((koniec_h, delim)) = dopasuj_heredoc(&s, i)
                {
                    let idx = tresci.len();
                    tresci.push(None);
                    tresc = Some(idx);
                    czekaja.push((delim, Some(idx)));
                    i = koniec_h;
                    continue;
                }
                let znak = s[i..].chars().next().unwrap();
                if znak == '\'' || znak == '"' {
                    let j = za_cudzyslowem_bajty(&s, i);
                    surowe.push_str(&s[i..j]);
                    i = j;
                } else if znak == '\\' {
                    let koniec = if i + 1 < n {
                        i + 1 + s[i + 1..].chars().next().unwrap().len_utf8()
                    } else {
                        n
                    };
                    surowe.push_str(&s[i..koniec]);
                    i = koniec;
                } else {
                    surowe.push(znak);
                    i += znak.len_utf8();
                }
            }
            zapisane.push((tresc, surowe));
            start = false;
        } else if c == '\'' || c == '"' {
            i = za_cudzyslowem_bajty(&s, i);
            start = false;
        } else if c == '\\' {
            i = if i + 1 < n {
                i + 1 + s[i + 1..].chars().next().unwrap().len_utf8()
            } else {
                n
            };
            start = false;
        } else if s[i..].starts_with("<<")
            && !s[i..].starts_with("<<<")
            && let Some((koniec_h, delim)) = dopasuj_heredoc(&s, i)
        {
            czekaja.push((delim, None));
            i = koniec_h;
            start = false;
        } else if matches!(c, ';' | '&' | '(' | '{') {
            i += 1;
            start = true;
        } else if c == '|' {
            let podwojny = s[i..].starts_with("||");
            start = podwojny;
            i += if podwojny { 2 } else { 1 };
        } else if c == '#' && start {
            i = s[i..].find('\n').map_or(n, |j| i + j);
        } else {
            i += c_len;
            start = false;
        }
    }
    let mut teksty = Vec::new();
    for (tresc, surowe) in zapisane {
        let tekst_wartosc = match tresc {
            Some(idx) => tresci.get(idx).and_then(|x| x.clone()).unwrap_or_default(),
            None => match shlex_split(&surowe) {
                Some(tokeny) => tokeny.join(" "),
                None => surowe,
            },
        };
        let przyciety = system::py_strip(&tekst_wartosc);
        if !przyciety.is_empty() {
            teksty.push(przyciety.to_owned());
        }
    }
    teksty
}

/// `tekst_oddania(nazwa, argumenty)`: jeden napis z kilku wiadomości albo `None`.
pub fn tekst_oddania(nazwa: &str, argumenty: &Value) -> Option<String> {
    let teksty = teksty_oddania(nazwa, argumenty);
    if teksty.is_empty() {
        None
    } else {
        Some(teksty.join("\n\n"))
    }
}

/// `bez_powtorki(tekst, oddane)`: usuwa z początku odpowiedzi tylko cały, już wysłany komunikat.
pub fn bez_powtorki(tekst: &str, oddane: &[String]) -> String {
    if oddane.is_empty() || tekst.contains("[[") || tekst.contains("```") {
        return tekst.to_owned();
    }
    let mut reszta = system::py_strip(tekst).to_owned();
    for wiadomosc in oddane {
        let wyslane = system::py_strip(wiadomosc);
        if wyslane.is_empty() {
            continue;
        }
        if reszta == wyslane {
            return String::new();
        }
        let prefiks = format!("{wyslane}\n\n");
        if reszta.starts_with(&prefiks) {
            reszta = reszta[wyslane.len()..].trim_start_matches('\n').to_owned();
        }
    }
    reszta
}

/// `_skrot(e)`: skrócony wpis osi z wpisu sesji; `None` dla wpisów niewidocznych.
pub fn skrot(e: &Value) -> Option<Value> {
    let mapa = e.as_object()?;
    let typ = mapa.get("type").and_then(Value::as_str);
    let czas = mapa.get("timestamp").cloned().unwrap_or(Value::Null);
    if typ == Some("compaction") {
        let surowy = tekst_or(mapa.get("shortSummary"), "");
        let streszczenie: String = surowy.chars().take(2000).collect();
        let mut wynik = Map::new();
        wynik.insert("typ".into(), Value::String("streszczenie".into()));
        wynik.insert("czas".into(), czas);
        wynik.insert("tekst".into(), Value::String(streszczenie));
        wynik.insert(
            "przed".into(),
            Value::from(int_wartosci_or_zero(mapa.get("tokensBefore"))),
        );
        wynik.insert("po".into(), Value::from(int_wartosci_or_zero(mapa.get("tokensAfter"))));
        return Some(Value::Object(wynik));
    }
    if typ != Some("message") {
        return None;
    }
    let m = obiekt_lub_pusty(mapa.get("message"));
    let rola = m.and_then(|m| m.get("role")).and_then(Value::as_str).unwrap_or("");
    if rola == "user" {
        let surowy = tekst(m.and_then(|m| m.get("content")).unwrap_or(&Value::Null));
        let bloki = bloki_obwiedni_dane(&surowy);
        if !bloki.iter().any(|b| !b.tekst.is_empty()) {
            return None;
        }
        let mut wynik = Map::new();
        wynik.insert("typ".into(), Value::String("uzytkownik".into()));
        wynik.insert("czas".into(), czas);
        wynik.insert("zrodlo".into(), Value::String(bloki[0].zrodlo.clone()));
        wynik.insert(
            "tekst".into(),
            Value::String(bloki.iter().map(|b| b.tekst.as_str()).collect::<Vec<_>>().join("\n\n")),
        );
        if surowy.contains(WSTEP_DOPISKU) {
            wynik.insert("dopisek".into(), Value::Bool(true));
        }
        let klucze: Vec<Value> = bloki
            .iter()
            .filter_map(|b| b.klucz.as_ref().map(|k| Value::String(k.clone())))
            .collect();
        if !klucze.is_empty() {
            wynik.insert("klucze".into(), Value::Array(klucze));
        }
        let zrodla: HashSet<&str> = bloki.iter().map(|b| b.zrodlo.as_str()).collect();
        if zrodla.len() > 1 {
            let lista: Vec<Value> = bloki
                .iter()
                .map(|b| {
                    let mut blok = Map::new();
                    blok.insert("zrodlo".into(), Value::String(b.zrodlo.clone()));
                    blok.insert("tekst".into(), Value::String(b.tekst.clone()));
                    Value::Object(blok)
                })
                .collect();
            wynik.insert("bloki".into(), Value::Array(lista));
        }
        return Some(Value::Object(wynik));
    }
    if rola == "assistant" {
        let m = m?;
        let content = zawartosc_lista(m);
        let toolcalls: Vec<&Value> = content.iter().filter(|c| typ_elementu(c) == Some("toolCall")).collect();
        let id_wpisu = tekst_or(mapa.get("id"), "");
        let mut kroki: Vec<Value> = Vec::new();
        for c in &toolcalls {
            let Some(cm) = c.as_object() else { continue };
            let nazwa = tekst_or(cm.get("name"), "");
            let intencja_arg = tekst_or(cm.get("intent"), "");
            let argumenty = cm.get("arguments").unwrap_or(&Value::Null);
            let intencja = opis_kroku(&nazwa, argumenty, &intencja_arg);
            let mut krok = Map::new();
            krok.insert("nazwa".into(), Value::String(nazwa.clone()));
            krok.insert("intencja".into(), Value::String(intencja));
            krok.insert("id".into(), Value::String(tekst_or(cm.get("id"), "")));
            krok.insert("wpis".into(), Value::String(id_wpisu.clone()));
            if let Some(u) = argumenty_urzadzenia(&nazwa, argumenty) {
                krok.insert("args".into(), u);
            }
            kroki.push(Value::Object(krok));
        }
        let tresc = m.get("content").cloned().unwrap_or(Value::Null);
        let mut tekst_wartosc = system::py_strip(&tekst(&tresc)).to_owned();
        let mut polecenia: Vec<String> = Vec::new();
        for c in &toolcalls {
            if let Some(cm) = c.as_object() {
                let nazwa = tekst_or(cm.get("name"), "");
                let argumenty = cm.get("arguments").unwrap_or(&Value::Null);
                if let Some(t) = tekst_oddania(&nazwa, argumenty)
                    && !t.is_empty()
                {
                    polecenia.push(t);
                }
            }
        }
        if !polecenia.is_empty() {
            let mut czesci: Vec<String> = Vec::new();
            if !tekst_wartosc.is_empty() {
                czesci.push(tekst_wartosc.clone());
            }
            czesci.extend(polecenia.iter().cloned());
            tekst_wartosc = czesci.join("\n\n");
        }
        let mut wynik = Map::new();
        wynik.insert("czas".into(), czas);
        wynik.insert("kroki".into(), Value::Array(kroki));
        if !tekst_wartosc.is_empty() {
            let tak = tekst_wartosc.contains(ZNACZNIK_TAK);
            let oddane = tekst_wartosc.contains(ZNACZNIK_ODDAJ) || !polecenia.is_empty();
            let oczyszczony = tekst_wartosc.replace(ZNACZNIK_TAK, "").replace(ZNACZNIK_ODDAJ, "");
            wynik.insert("typ".into(), Value::String("asystent".into()));
            wynik.insert("tekst".into(), Value::String(system::py_strip(&oczyszczony).to_owned()));
            wynik.insert("czeka_na_tak".into(), Value::Bool(tak));
            if oddane {
                wynik.insert("oddane".into(), Value::Bool(true));
            }
        } else if wynik
            .get("kroki")
            .and_then(Value::as_array)
            .is_some_and(|a| !a.is_empty())
        {
            wynik.insert("typ".into(), Value::String("kroki".into()));
        } else {
            return None;
        }
        return Some(Value::Object(wynik));
    }
    None
}

enum Czas {
    Naiwny(NaiveDateTime),
    Swiadomy(DateTime<FixedOffset>),
}

fn parsuj_czas(tekst: &str) -> Option<Czas> {
    if let Ok(dt) = DateTime::parse_from_rfc3339(tekst) {
        return Some(Czas::Swiadomy(dt));
    }
    const ZE_STREFA: [&str; 6] = [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%:z",
    ];
    for fmt in ZE_STREFA {
        if let Ok(dt) = DateTime::parse_from_str(tekst, fmt) {
            return Some(Czas::Swiadomy(dt));
        }
    }
    const BEZ_STREFY: [&str; 6] = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M",
    ];
    for fmt in BEZ_STREFY {
        if let Ok(dt) = NaiveDateTime::parse_from_str(tekst, fmt) {
            return Some(Czas::Naiwny(dt));
        }
    }
    if let Ok(data) = NaiveDate::parse_from_str(tekst, "%Y-%m-%d") {
        return data.and_hms_opt(0, 0, 0).map(Czas::Naiwny);
    }
    None
}

/// `_roznica_ms(od, do)`: różnica czasów ISO w milisekundach; `None` dla złego zapisu albo różnicy ujemnej.
pub fn roznica_ms(od: &str, do_: &str) -> Option<i64> {
    let a = parsuj_czas(&od.replace('Z', "+00:00"))?;
    let b = parsuj_czas(&do_.replace('Z', "+00:00"))?;
    let us = match (a, b) {
        (Czas::Naiwny(a), Czas::Naiwny(b)) => (b - a).num_microseconds()?,
        (Czas::Swiadomy(a), Czas::Swiadomy(b)) => (b - a).num_microseconds()?,
        _ => return None,
    };
    let ms = (us as f64 / 1000.0).round_ties_even() as i64;
    if ms >= 0 { Some(ms) } else { None }
}

/// `_roznica_ms` na wartościach z `json.loads`.
pub fn roznica_ms_wartosci(od: &Value, do_: &Value) -> Option<i64> {
    let a = tekst_pythona(od);
    let b = tekst_pythona(do_);
    roznica_ms(&a, &b)
}

fn szukaj_id_fast(slice: &[u8]) -> Option<String> {
    RE_ID_FAST
        .captures(slice)
        .and_then(|c| c.get(1))
        .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
}

fn szukaj_rodzica_fast(slice: &[u8]) -> Option<String> {
    let c = RE_RODZIC_FAST.captures(slice)?;
    let calosc = c.get(1)?;
    if calosc.as_bytes() == b"null" {
        return None;
    }
    let wartosc = c.get(2)?;
    if wartosc.as_bytes().is_empty() {
        None
    } else {
        Some(String::from_utf8_lossy(wartosc.as_bytes()).into_owned())
    }
}

fn szukaj_wywolania_fast(slice: &[u8]) -> Option<String> {
    RE_WYW_FAST
        .captures(slice)
        .and_then(|c| c.get(1))
        .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned())
}

/// Wpis w pamięci czytnika: rodzic i skrót wpisu osi (albo `None` dla wyniku narzędzia).
#[derive(Debug, Clone)]
pub struct WpisStan {
    pub rodzic: Option<String>,
    pub skrot: Option<Value>,
}

/// Stan jednego pliku sesji w pamięci czytnika.
#[derive(Debug)]
pub struct Stan {
    pub ino: u64,
    pub od: u64,
    pub naglowek: Option<Map<String, Value>>,
    pub wpisy: HashMap<String, WpisStan>,
    pub lisc: Option<String>,
    pub blad: Option<String>,
    pub odpowiedzi: i64,
    pub wywolania: HashMap<String, u64>,
    pub wyniki: HashMap<String, Vec<u64>>,
    pub wpis_wywolania: HashMap<String, String>,
    pub nr: HashMap<String, usize>,
}

impl Stan {
    fn nowy(ino: u64) -> Stan {
        Stan {
            ino,
            od: 0,
            naglowek: None,
            wpisy: HashMap::new(),
            lisc: None,
            blad: None,
            odpowiedzi: 0,
            wywolania: HashMap::new(),
            wyniki: HashMap::new(),
            wpis_wywolania: HashMap::new(),
            nr: HashMap::new(),
        }
    }
}

fn z_panelu_map(wpisy: &HashMap<String, WpisStan>, i: Option<&str>) -> bool {
    let mut widziane: HashSet<String> = HashSet::new();
    let mut aktualny = i.map(str::to_owned);
    while let Some(id) = aktualny {
        if id.is_empty() || !widziane.insert(id.clone()) {
            break;
        }
        let Some(wpis) = wpisy.get(&id) else {
            break;
        };
        if let Some(sk) = &wpis.skrot
            && sk.get("typ").and_then(Value::as_str) == Some("uzytkownik")
        {
            return sk.get("klucze").is_some_and(prawdziwa);
        }
        aktualny = wpis.rodzic.clone();
    }
    false
}

/// `_z_panelu(wpisy, i)`: czy tura zaczęła się wiadomością panelu.
pub fn z_panelu(wpisy: &HashMap<String, WpisStan>, i: Option<&str>) -> bool {
    z_panelu_map(wpisy, i)
}

/// `_linia(plik, od)`: jeden wpis sesji spod offsetu; `None` dla linii zbyt długiej albo nie JSON.
pub fn linia(plik: &Path, od: u64) -> Result<Option<Value>, Blad> {
    let mut f = File::open(plik).map_err(|e| Blad::systemu(e, plik))?;
    f.seek(SeekFrom::Start(od)).map_err(|e| Blad::systemu(e, plik))?;
    let mut czytnik = BufReader::new(f.take(LINIA_MAKS as u64 + 1));
    let mut bufor: Vec<u8> = Vec::new();
    czytnik
        .read_until(b'\n', &mut bufor)
        .map_err(|e| Blad::systemu(e, plik))?;
    if bufor.len() > LINIA_MAKS {
        return Ok(None);
    }
    let tekst = match std::str::from_utf8(&bufor) {
        Ok(s) => s,
        Err(_) => return Ok(None),
    };
    match serde_json::from_str::<Value>(tekst) {
        Ok(v @ Value::Object(_)) => Ok(Some(v)),
        _ => Ok(None),
    }
}

/// Klucz pamięci gotowych szczegółów: plik, inode, wpis, wywołanie.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct KluczSzczegolow {
    pub plik: String,
    pub ino: u64,
    pub wpis: String,
    pub wywolanie: String,
}

/// Wynik `szczegoly` razem z informacją o pamięci.
#[derive(Debug)]
pub struct SzczegolyWynik {
    pub klucz: KluczSzczegolow,
    pub wartosc: Value,
    pub z_pamieci: bool,
    pub zapisany: bool,
    pub usuniety: Option<KluczSzczegolow>,
}

/// Pamięć czytnika: stany plików i gotowe szczegóły kroków.
#[derive(Debug, Default)]
pub struct Czytnik {
    pamiec: HashMap<String, Stan>,
    szczegoly_pamiec: HashMap<KluczSzczegolow, Value>,
    kolejka: VecDeque<KluczSzczegolow>,
}

impl Czytnik {
    pub fn new() -> Czytnik {
        Czytnik::default()
    }

    pub fn stan(&self, klucz: &str) -> Option<&Stan> {
        self.pamiec.get(klucz)
    }

    /// Czyta dopisane linie pliku od zapamiętanego offsetu; stan zostaje w pamięci czytnika.
    pub fn czytaj(&mut self, plik: &Path) -> Result<(), Blad> {
        let meta = fs::metadata(plik).map_err(|e| Blad::systemu(e, plik))?;
        let ino = ino_metadanych(&meta);
        let rozmiar = meta.len();
        let klucz = klucz_pliku(plik);
        let nowy = match self.pamiec.get(&klucz) {
            Some(p) => p.ino != ino || rozmiar < p.od,
            None => true,
        };
        if nowy {
            self.pamiec.insert(klucz.clone(), Stan::nowy(ino));
        }
        let p = self.pamiec.get_mut(&klucz).unwrap();
        if rozmiar == p.od || p.blad.is_some() {
            return Ok(());
        }
        let mut f = File::open(plik).map_err(|e| Blad::systemu(e, plik))?;
        f.seek(SeekFrom::Start(p.od)).map_err(|e| Blad::systemu(e, plik))?;
        let mut dane: Vec<u8> = Vec::new();
        f.take(rozmiar - p.od)
            .read_to_end(&mut dane)
            .map_err(|e| Blad::systemu(e, plik))?;
        let koniec = match dane.iter().rposition(|&b| b == b'\n') {
            Some(i) => i + 1,
            None => 0,
        };
        let mut pos = 0usize;
        let od_bazowy = p.od;
        while pos < koniec {
            let nl = dane[pos..].iter().position(|&b| b == b'\n').map(|i| pos + i).unwrap();
            let linia_bajty = &dane[pos..nl];
            let od_linii = od_bazowy + pos as u64;
            pos = nl + 1;
            if czy_puste_bajty(linia_bajty) {
                continue;
            }
            let pierwsze400 = &linia_bajty[..linia_bajty.len().min(400)];
            if zawiera_podciag(pierwsze400, b"\"role\":\"toolResult\"") {
                let pierwsze600 = &linia_bajty[..linia_bajty.len().min(600)];
                if let Some(wyw) = szukaj_wywolania_fast(pierwsze600) {
                    p.wyniki.entry(wyw).or_default().push(od_linii);
                }
                if let Some(id) = szukaj_id_fast(pierwsze400) {
                    let rodzic = szukaj_rodzica_fast(pierwsze400);
                    p.wpisy.insert(id.clone(), WpisStan { rodzic, skrot: None });
                    if !p.nr.contains_key(&id) {
                        let n = p.nr.len();
                        p.nr.insert(id.clone(), n);
                    }
                    p.lisc = Some(id);
                }
                continue;
            }
            let tekst_linii = match std::str::from_utf8(linia_bajty) {
                Ok(s) => s,
                Err(_) => continue,
            };
            let e: Value = match serde_json::from_str(tekst_linii) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Some(mapa) = e.as_object() else {
                continue;
            };
            if mapa.get("type").and_then(Value::as_str) == Some("session") {
                let ma_wszystko = mapa.contains_key("type") && mapa.contains_key("version") && mapa.contains_key("id");
                if !ma_wszystko || !wersja_ok(mapa.get("version")) {
                    p.blad = Some("nieznany format".to_owned());
                    return Ok(());
                }
                let mut nag = Map::new();
                nag.insert("id".into(), mapa.get("id").cloned().unwrap_or(Value::Null));
                nag.insert(
                    "parentSession".into(),
                    mapa.get("parentSession").cloned().unwrap_or(Value::Null),
                );
                p.naglowek = Some(nag);
                continue;
            }
            if !mapa.contains_key("id") || !mapa.contains_key("type") || !mapa.contains_key("parentId") {
                continue;
            }
            let id = mapa.get("id").map(klucz_id).unwrap_or_else(|| "None".to_owned());
            let rodzic = rodzic_z_value(mapa.get("parentId"));
            let rodzic_do_panelu = rodzic.clone();
            let skrot_wart = skrot(&e);
            p.wpisy.insert(
                id.clone(),
                WpisStan {
                    rodzic,
                    skrot: skrot_wart.clone(),
                },
            );
            if !p.nr.contains_key(&id) {
                let n = p.nr.len();
                p.nr.insert(id.clone(), n);
            }
            if let Some(sk) = &skrot_wart
                && sk.get("kroki").is_some_and(prawdziwa)
            {
                p.wywolania.insert(id.clone(), od_linii);
                if let Some(arr) = sk.get("kroki").and_then(Value::as_array) {
                    for k in arr {
                        if let Some(kid) = k.as_object().and_then(|m| m.get("id")) {
                            p.wpis_wywolania.insert(klucz_id(kid), id.clone());
                        }
                    }
                }
            }
            if mapa.get("type").and_then(Value::as_str) == Some("message")
                && let Some(m) = mapa.get("message").and_then(Value::as_object)
                && m.get("role").and_then(Value::as_str) == Some("toolResult")
                && let Some(tc) = m.get("toolCallId").filter(|v| prawdziwa(v))
            {
                p.wyniki.entry(klucz_id(tc)).or_default().push(od_linii);
            }
            if let Some(sk) = &skrot_wart {
                let typ_asystent = sk.get("typ").and_then(Value::as_str) == Some("asystent");
                let bez_krokow = !sk.get("kroki").is_some_and(prawdziwa);
                if typ_asystent && bez_krokow && !z_panelu_map(&p.wpisy, rodzic_do_panelu.as_deref()) {
                    p.odpowiedzi += 1;
                }
            }
            p.lisc = Some(id);
        }
        p.od += koniec as u64;
        if p.naglowek.is_none() && p.od > 0 && !p.wpisy.is_empty() {
            p.blad = Some("nieznany format".to_owned());
        }
        Ok(())
    }

    /// `odpowiedzi(plik)`: liczba odpowiedzi kończących turę spoza panelu.
    pub fn odpowiedzi(&mut self, plik: &Path) -> Option<i64> {
        if self.czytaj(plik).is_err() {
            return None;
        }
        let p = self.pamiec.get(&klucz_pliku(plik))?;
        if p.blad.is_some() { None } else { Some(p.odpowiedzi) }
    }

    /// `nr_liscia(plik)`: numer ostatniego wpisu pliku sesji; -1 = brak pliku albo wpisów.
    pub fn nr_liscia(&mut self, plik: Option<&Path>) -> i64 {
        let Some(plik) = plik else { return -1 };
        if self.czytaj(plik).is_err() {
            return -1;
        }
        let Some(p) = self.pamiec.get(&klucz_pliku(plik)) else {
            return -1;
        };
        let Some(lisc) = p.lisc.as_ref().filter(|s| !s.is_empty()) else {
            return -1;
        };
        p.nr.get(lisc).map_or(-1, |n| *n as i64)
    }

    /// `os_sesji(plik, ostatnie=200, obce=())`: aktywna gałąź sesji jako wpisy osi.
    pub fn os_sesji(&mut self, plik: Option<&Path>, ostatnie: i64, obce: &[Value], obce_prawda: bool) -> Value {
        fn pusty(blad: Option<&str>) -> Value {
            let mut mapa = Map::new();
            mapa.insert("wpisy".into(), Value::Array(Vec::new()));
            mapa.insert("pelny".into(), Value::Bool(false));
            mapa.insert("sesja".into(), Value::Null);
            mapa.insert(
                "blad".into(),
                blad.map(|b| Value::String(b.to_owned())).unwrap_or(Value::Null),
            );
            Value::Object(mapa)
        }
        let Some(plik) = plik else {
            return pusty(Some("brak pliku sesji"));
        };
        if self.czytaj(plik).is_err() {
            return pusty(Some("brak pliku sesji"));
        }
        let klucz = klucz_pliku(plik);
        let Some(p) = self.pamiec.get(&klucz) else {
            return pusty(Some("brak pliku sesji"));
        };
        if let Some(blad) = &p.blad {
            return pusty(Some(blad));
        }
        let limit = ostatnie.saturating_mul(4);
        let mut galaz: Vec<Value> = Vec::new();
        let mut i = p.lisc.clone();
        let mut widziane: HashSet<String> = HashSet::new();
        while let Some(id) = i {
            if id.is_empty() || !widziane.insert(id.clone()) || (galaz.len() as i64) >= limit {
                break;
            }
            let wpis = p.wpisy.get(&id);
            let rodzic = wpis.and_then(|w| w.rodzic.clone());
            let skrot = wpis.and_then(|w| w.skrot.clone());
            if let Some(sk) = skrot.filter(prawdziwa) {
                let mut obiekt = Map::new();
                obiekt.insert("id".into(), Value::String(id.clone()));
                if let Value::Object(m) = sk {
                    for (k, v) in m {
                        obiekt.insert(k, v);
                    }
                }
                let mult = if obce_prawda { 1000 } else { 2 };
                let nr = *p.nr.get(&id).unwrap_or(&0) as i64;
                obiekt.insert("n".into(), Value::from(mult * nr));
                galaz.push(Value::Object(obiekt));
            }
            i = rodzic;
        }
        galaz.reverse();
        let ile_galaz = galaz.len();
        let mut wpisy: Vec<Value> = Vec::new();
        let mut po_dopisku = false;
        let mut oddane: Vec<String> = Vec::new();
        for (nr, w_val) in galaz.into_iter().enumerate() {
            let Value::Object(mut w) = w_val else {
                continue;
            };
            let kroki_wart = w.remove("kroki").unwrap_or(Value::Array(Vec::new()));
            let kroki: Vec<Value> = match kroki_wart {
                Value::Array(a) => a,
                _ => Vec::new(),
            };
            let typ = w.get("typ").and_then(Value::as_str).unwrap_or("").to_owned();
            if typ == "uzytkownik" {
                oddane.clear();
                po_dopisku = w.remove("dopisek").is_some_and(|v| prawdziwa(&v));
            } else if typ == "asystent" && w.get("oddane").is_some_and(prawdziwa) {
                oddane.push(w.get("tekst").and_then(Value::as_str).unwrap_or("").to_owned());
                po_dopisku = false;
            } else if typ == "asystent" && kroki.is_empty() && !oddane.is_empty() {
                let czeka = w.get("czeka_na_tak").is_some_and(prawdziwa);
                if !czeka {
                    let stary = w.get("tekst").and_then(Value::as_str).unwrap_or("");
                    let nowy = bez_powtorki(stary, &oddane);
                    w.insert("tekst".into(), Value::String(nowy));
                }
                oddane.clear();
                let pusty_tekst = !w.get("tekst").is_some_and(prawdziwa);
                if pusty_tekst && !czeka {
                    continue;
                }
            }
            if typ == "asystent" && po_dopisku {
                w.insert("oddane".into(), Value::Bool(true));
                po_dopisku = false;
            } else if typ == "asystent" && kroki.is_empty() && (nr as i64) < (ile_galaz as i64 - 1) {
                w.insert("oddane".into(), Value::Bool(true));
            }
            if typ == "asystent" {
                let id_k = format!("{}:k", w.get("id").and_then(Value::as_str).unwrap_or(""));
                let czas = w.get("czas").cloned().unwrap_or(Value::Null);
                let n = w.get("n").and_then(Value::as_i64).unwrap_or(0) + 1;
                wpisy.push(Value::Object(w));
                if !kroki.is_empty() {
                    let mut krok = Map::new();
                    krok.insert("id".into(), Value::String(id_k));
                    krok.insert("czas".into(), czas);
                    krok.insert("typ".into(), Value::String("kroki".into()));
                    krok.insert("kroki".into(), Value::Array(kroki));
                    krok.insert("n".into(), Value::from(n));
                    wpisy.push(Value::Object(krok));
                }
            } else if typ == "kroki" {
                let ostatni_kroki = wpisy.last().and_then(|v| v.get("typ")).and_then(Value::as_str) == Some("kroki");
                if ostatni_kroki {
                    if let Some(Value::Object(ostatni)) = wpisy.last_mut()
                        && let Some(Value::Array(arr)) = ostatni.get_mut("kroki")
                    {
                        arr.extend(kroki);
                    }
                } else {
                    w.insert("kroki".into(), Value::Array(kroki));
                    wpisy.push(Value::Object(w));
                }
            } else {
                wpisy.push(Value::Object(w));
            }
        }
        if obce_prawda {
            let mut ile: HashMap<i64, i64> = HashMap::new();
            for o in obce {
                let Some(mapa) = o.as_object() else {
                    continue;
                };
                let typ = mapa.get("typ").and_then(Value::as_str).unwrap_or("");
                if !matches!(typ, "uzytkownik" | "asystent" | "kroki") {
                    continue;
                }
                let k = int_wartosci_or_zero(mapa.get("kotwica"));
                let licznik = ile.entry(k).or_insert(0);
                *licznik += 1;
                let n = 1000 * k + 1 + *licznik;
                let mut nowy = mapa.clone();
                nowy.insert("n".into(), Value::from(n));
                wpisy.push(Value::Object(nowy));
            }
            wpisy.sort_by_key(|v| v.get("n").and_then(Value::as_i64).unwrap_or(0));
        }
        let start = if ostatnie > 0 {
            let k = usize::try_from(ostatnie).unwrap_or(usize::MAX);
            wpisy.len().saturating_sub(k)
        } else if ostatnie == 0 {
            0
        } else {
            let k = usize::try_from(ostatnie.unsigned_abs()).unwrap_or(usize::MAX);
            k.min(wpisy.len())
        };
        let wpisy_koncowe = wpisy[start..].to_vec();
        let n_obj = p.naglowek.as_ref();
        let pelny = n_obj.and_then(|m| m.get("parentSession")).is_some_and(prawdziwa);
        let sesja = n_obj.and_then(|m| m.get("id")).cloned().unwrap_or(Value::Null);
        let mut wynik = Map::new();
        wynik.insert("wpisy".into(), Value::Array(wpisy_koncowe));
        wynik.insert("pelny".into(), Value::Bool(pelny));
        wynik.insert("sesja".into(), sesja);
        wynik.insert("blad".into(), Value::Null);
        Value::Object(wynik)
    }

    /// `szczegoly(plik, wpis, wywolanie)`: szczegóły kroku z wpisu asystenta.
    pub fn szczegoly(&mut self, plik: &Path, wpis: &str, wywolanie: &str) -> Option<SzczegolyWynik> {
        if self.czytaj(plik).is_err() {
            return None;
        }
        let klucz_plik = klucz_pliku(plik);
        let (ino, wpis_rozwi, od, od_w) = {
            let p = self.pamiec.get(&klucz_plik)?;
            if p.blad.is_some() {
                return None;
            }
            let wpis_rozwi = if wpis == "_" {
                p.wpis_wywolania.get(wywolanie).cloned().unwrap_or_default()
            } else {
                wpis.to_owned()
            };
            let od = *p.wywolania.get(&wpis_rozwi)?;
            let od_w = p
                .wyniki
                .get(wywolanie)
                .and_then(|lista| lista.iter().copied().find(|&o| o > od));
            (p.ino, wpis_rozwi, od, od_w)
        };
        let klucz = KluczSzczegolow {
            plik: klucz_plik,
            ino,
            wpis: wpis_rozwi.clone(),
            wywolanie: wywolanie.to_owned(),
        };
        if let Some(v) = self.szczegoly_pamiec.get(&klucz) {
            return Some(SzczegolyWynik {
                klucz,
                wartosc: v.clone(),
                z_pamieci: true,
                zapisany: false,
                usuniety: None,
            });
        }
        let e = match linia(plik, od) {
            Ok(Some(v)) => v,
            _ => return None,
        };
        let e_id = e.get("id").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        if e_id != wpis_rozwi {
            return None;
        }
        let m = obiekt_lub_pusty(e.get("message"));
        let content = m.map(zawartosc_lista).unwrap_or(&[]);
        let mut mysl: Vec<String> = Vec::new();
        let mut c_wyw: Option<Map<String, Value>> = None;
        for c in content {
            let Some(cm) = c.as_object() else {
                continue;
            };
            let typ = cm.get("type").and_then(Value::as_str);
            if typ == Some("toolCall") {
                let cid = cm
                    .get("id")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                if cid == wywolanie {
                    c_wyw = Some(cm.clone());
                    break;
                }
                mysl.clear();
            } else if typ == Some("thinking")
                && let Some(v) = cm.get("thinking").filter(|v| prawdziwa(v))
            {
                mysl.push(tekst_pythona(v));
            } else if typ == Some("text")
                && let Some(v) = cm.get("text").filter(|v| prawdziwa(v))
            {
                mysl.push(tekst_pythona(v));
            }
        }
        let c_wyw = c_wyw?;
        let argumenty = match c_wyw.get("arguments") {
            Some(v) if v.is_object() => v.clone(),
            Some(v) if prawdziwa(v) => {
                let mut mapa = Map::new();
                mapa.insert("argumenty".into(), v.clone());
                Value::Object(mapa)
            }
            _ => Value::Object(Map::new()),
        };
        let narzedzie = tekst_or(c_wyw.get("name"), "?");
        let intencja = tekst_or(c_wyw.get("intent"), "");
        let mysl_tekst = system::py_strip(&mysl.join("\n\n")).to_owned();
        let mut out = Map::new();
        out.insert("narzedzie".into(), Value::String(narzedzie));
        out.insert("intencja".into(), Value::String(intencja));
        out.insert("argumenty".into(), argumenty);
        out.insert("mysl".into(), Value::String(mysl_tekst));
        out.insert("wynik".into(), Value::Null);
        out.insert("blad".into(), Value::Bool(false));
        out.insert("zmiana".into(), Value::Null);
        out.insert("kod".into(), Value::Null);
        out.insert("czas_ms".into(), Value::Null);
        let Some(od_w) = od_w else {
            return Some(SzczegolyWynik {
                klucz,
                wartosc: Value::Object(out),
                z_pamieci: false,
                zapisany: false,
                usuniety: None,
            });
        };
        let r = match linia(plik, od_w) {
            Ok(v) => v,
            Err(_) => return None,
        };
        if let Some(r) = r {
            let rm = obiekt_lub_pusty(r.get("message"));
            let det = rm
                .and_then(|m| m.get("details"))
                .filter(|v| v.is_object())
                .and_then(Value::as_object);
            let tresc = rm.and_then(|m| m.get("content")).cloned().unwrap_or(Value::Null);
            out.insert("wynik".into(), Value::String(tekst_wyniku(&tresc)));
            out.insert(
                "blad".into(),
                Value::Bool(rm.and_then(|m| m.get("isError")).is_some_and(prawdziwa)),
            );
            if let Some(Value::String(diff)) = det.and_then(|d| d.get("diff")) {
                out.insert("zmiana".into(), Value::String(diff.clone()));
            }
            if let Some(v) = det.and_then(|d| d.get("exitCode"))
                && is_int_python(v)
            {
                out.insert("kod".into(), v.clone());
            }
            let czas_ms = det
                .and_then(|d| d.get("wallTimeMs"))
                .and_then(liczba_do_i64)
                .or_else(|| {
                    roznica_ms_wartosci(
                        e.get("timestamp").unwrap_or(&Value::Null),
                        r.get("timestamp").unwrap_or(&Value::Null),
                    )
                });
            out.insert("czas_ms".into(), czas_ms.map(Value::from).unwrap_or(Value::Null));
        } else {
            out.insert("wynik".into(), Value::String("[wynik za duży, żeby go pokazać]".into()));
        }
        let wartosc = Value::Object(out);
        let mut usuniety = None;
        if self.szczegoly_pamiec.len() >= SZCZEGOLY_PAMIEC
            && let Some(stary) = self.kolejka.pop_front()
        {
            self.szczegoly_pamiec.remove(&stary);
            usuniety = Some(stary);
        }
        self.szczegoly_pamiec.insert(klucz.clone(), wartosc.clone());
        self.kolejka.push_back(klucz.clone());
        Some(SzczegolyWynik {
            klucz,
            wartosc,
            z_pamieci: false,
            zapisany: true,
            usuniety,
        })
    }

    pub fn zapomnij_wszystko(&mut self) {
        self.pamiec.clear();
        self.szczegoly_pamiec.clear();
        self.kolejka.clear();
    }

    pub fn zapomnij_klucze(&mut self, klucze: &[String]) {
        for k in klucze {
            self.pamiec.remove(k);
        }
        self.szczegoly_pamiec.retain(|k, _| !klucze.contains(&k.plik));
        self.kolejka.retain(|k| !klucze.contains(&k.plik));
    }
}

#[cfg(test)]
mod testy {
    use std::fs::OpenOptions;
    use std::io::Write;
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    fn json_py(v: &Value) -> String {
        match v {
            Value::Null => "null".to_owned(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            Value::String(s) => serde_json::to_string(s).unwrap(),
            Value::Array(a) => format!("[{}]", a.iter().map(json_py).collect::<Vec<_>>().join(", ")),
            Value::Object(o) => format!(
                "{{{}}}",
                o.iter()
                    .map(|(k, v)| format!("{}: {}", serde_json::to_string(k).unwrap(), json_py(v)))
                    .collect::<Vec<_>>()
                    .join(", ")
            ),
        }
    }

    fn zapisz_zwykle(plik: &Path, wpisy: &[Value]) {
        let mut f = OpenOptions::new().create(true).append(true).open(plik).unwrap();
        for w in wpisy {
            writeln!(f, "{}", json_py(w)).unwrap();
        }
    }

    fn zapisz_zwarte(plik: &Path, wpisy: &[Value]) {
        let mut f = OpenOptions::new().create(true).append(true).open(plik).unwrap();
        for w in wpisy {
            writeln!(f, "{}", serde_json::to_string(w).unwrap()).unwrap();
        }
    }

    fn wiadomosc(id: &str, rodzic: Option<&str>, rola: &str, tresc: Value) -> Value {
        json!({
            "type": "message",
            "id": id,
            "parentId": rodzic,
            "timestamp": format!("t{id}"),
            "message": {"role": rola, "content": tresc}
        })
    }

    fn wpis_czas(id: &str, rodzic: Option<&str>, rola: &str, tresc: Value, czas: &str, reszta: Value) -> Value {
        let mut wiad = json!({"role": rola, "content": tresc});
        if let Value::Object(mapa) = reszta {
            for (k, v) in mapa {
                mapa_insert(&mut wiad, k, v);
            }
        }
        json!({
            "type": "message",
            "id": id,
            "parentId": rodzic,
            "timestamp": czas,
            "message": wiad
        })
    }

    fn mapa_insert(wartosc: &mut Value, klucz: String, v: Value) {
        if let Value::Object(mapa) = wartosc {
            mapa.insert(klucz, v);
        }
    }

    fn lista(o: &Value) -> &Vec<Value> {
        o["wpisy"].as_array().unwrap()
    }

    #[test]
    fn test_bloki_obwiedni_terminal_panel_telegram_i_linki() {
        assert_eq!(
            bloki_obwiedni("  zwykły tekst \n"),
            vec![json!({"zrodlo": "terminal", "tekst": "zwykły tekst", "klucz": null})]
        );
        let tekst = "Wstęp.\n\n[Panel · op · 2026-11-17 12:00:00 · #p_abc123 · wiadomość 1/2]\nz panelu\n\n---\n\n\
                     [Telegram · op · 2026-11-17 12:00:01 · wiadomość 2/2]\nz telefonu";
        assert_eq!(
            bloki_obwiedni(tekst),
            vec![
                json!({"zrodlo": "panel", "tekst": "z panelu", "klucz": "p_abc123"}),
                json!({"zrodlo": "telegram", "tekst": "z telefonu", "klucz": null}),
            ]
        );
        let z_linkiem = format!(
            "Wiadomości od właściciela (telegram). Zrób je.\n\n[Telegram · gpu · 03:55 · wiadomość 1/1]\n\
             https://x.com/a/status/1 o co w tym chodzi sprawdz dokladnie\n\n{ZNACZNIK_LINKOW}\n\
             {{\"error\": \"pobieranie linków: brak pliku\"}}\n(załącznik: /tmp/a.jpg)"
        );
        assert_eq!(
            bloki_obwiedni(&z_linkiem),
            vec![json!({
                "zrodlo": "telegram",
                "tekst": "https://x.com/a/status/1 o co w tym chodzi sprawdz dokladnie\n(załącznik: /tmp/a.jpg)",
                "klucz": null
            })]
        );
        let limit = "Wiadomości od właściciela (telegram). Zrób je.\n\n<memory-context>\n## Wiedza\n</memory-context>\n\n\
             [Telegram · gpu · 2026-11-22 10:00:00 · wiadomość 1/1]\nlink";
        assert_eq!(
            bloki_obwiedni(limit),
            vec![json!({"zrodlo": "telegram", "tekst": "link", "klucz": null})]
        );
    }

    #[test]
    fn test_opis_kroku_bez_intencji() {
        assert_eq!(
            opis_kroku(
                "bash",
                &json!({"command": "ssh -n jaroserverai 'tail -2 q.out'\nexit"}),
                ""
            ),
            "ssh -n jaroserverai 'tail -2 q.out'"
        );
        assert_eq!(
            opis_kroku("bash", &json!({"command": "ls", "i": "Listing files"}), ""),
            "Listing files"
        );
        assert_eq!(
            opis_kroku("write", &json!({"path": "/tmp/a.py", "content": "x".repeat(5000)}), ""),
            "/tmp/a.py"
        );
        assert_eq!(
            opis_kroku("edit", &json!({"input": "[/home/x/y.py#AB12]\nPUT 1:"}), ""),
            "/home/x/y.py"
        );
        assert_eq!(
            opis_kroku("task", &json!({"tasks": [{"name": "A"}, {"name": "B"}]}), ""),
            "A, B"
        );
        assert_eq!(opis_kroku("wait", &json!({}), ""), "");
        assert_eq!(
            opis_kroku("eval", &json!({"code": "  pierwsza linia\nDruga"}), ""),
            "pierwsza linia"
        );
    }

    #[test]
    fn test_liczba_tylko_bez_bool_i_ponizej_limitu() {
        assert_eq!(liczba(&json!(5)), Some(json!(5)));
        assert_eq!(liczba(&json!(1.5)), Some(json!(1.5)));
        assert_eq!(liczba(&json!(true)), None);
        assert_eq!(liczba(&json!(100_000)), None);
        assert_eq!(liczba(&json!(-100_000)), None);
        assert_eq!(liczba(&json!(99_999.5)), Some(json!(99_999.5)));
        assert_eq!(liczba(&json!("5")), None);
    }

    #[test]
    fn test_argumenty_urzadzenia_tylko_bezpieczne_pola() {
        let a = |nazwa: &str, args: Value| argumenty_urzadzenia(nazwa, &args);
        assert_eq!(
            a(
                "mcp__phone__act",
                json!({"phone": "second", "cmd": "tap", "args": {"x": 540, "y": 1200, "text": "hasło"}})
            ),
            Some(json!({"phone": "second", "cmd": "tap", "x": 540, "y": 1200}))
        );
        let json_args =
            serde_json::to_string(&json!({"phone": "third", "cmd": "type", "args": {"text": "kod 1234", "index": 7}}))
                .unwrap();
        assert_eq!(
            a("mcp__phone_act", Value::String(json_args)),
            Some(json!({"phone": "third", "cmd": "type", "index": 7}))
        );
        assert_eq!(
            a(
                "mcp__phone__batch",
                json!({"phone": "first", "steps": [{"cmd": "type", "text": "x"}, {"cmd": "tap", "x": 1, "y": 2}]})
            ),
            Some(json!({"cmd": "batch", "phone": "first", "x": 1, "y": 2}))
        );
        assert_eq!(a("mcp__phone__screen", json!({})), Some(json!({"cmd": "screen"})));
        assert_eq!(
            a("mcp__phone__act", json!({"phone": "../x", "cmd": "Tap; rm"})),
            Some(json!({}))
        );
        assert_eq!(
            a(
                "computer_use",
                json!({"action": "click", "coordinate": [100, 200], "text": "sekret"})
            ),
            Some(json!({"cmd": "click", "x": 100, "y": 200}))
        );
        assert_eq!(
            a("komputer", json!({"action": "type", "text": "hasło"})),
            Some(json!({"cmd": "type"}))
        );
        assert_eq!(a("terminal", json!({"command": "ls"})), None);
        assert_eq!(a("mcp__phone__list_phones", json!({})), None);
        assert_eq!(
            a("pulpit", json!({"akcja": "klik", "xy": [640, 360], "tekst": "hasło"})),
            Some(json!({"cmd": "klik", "x": 640, "y": 360}))
        );
        assert_eq!(
            a("pulpit", json!({"akcja": "pisz", "numer": 4, "tekst": "sekret"})),
            Some(json!({"cmd": "pisz", "index": 4}))
        );
    }

    #[test]
    fn test_teksty_oddania_i_tekst_oddania() {
        let o = |polecenie: &str| teksty_oddania("bash", &json!({"command": polecenie}));
        assert_eq!(
            o(
                "sed -i 's/a/b/' plik; jarvo oddaj <<'EOF'\n**Wgranie 193 na żywo.**\n\n- punkt\nEOF\ncd ~/dev && grep x y"
            ),
            vec!["**Wgranie 193 na żywo.**\n\n- punkt"]
        );
        assert_eq!(
            o("jarvo oddaj <<'EOF'\nKontrola zgłosiła czerwone testy.\nEOF\ncd ~/dev/JARVO && gh run view 1"),
            vec!["Kontrola zgłosiła czerwone testy."]
        );
        assert_eq!(
            o("ssh host 'ls' && jarvo oddaj \"Pobrane 118 z 232, zostało ok. 20 minut.\"; sleep 5"),
            vec!["Pobrane 118 z 232, zostało ok. 20 minut."]
        );
        assert_eq!(
            o("kolejka zamknij 1 \"x\" | tail -1\njarvo oddaj <<EOF\npierwsza\nEOF\nls\njarvo oddaj <<'K'\ndruga\nK"),
            vec!["pierwsza", "druga"]
        );
        assert_eq!(
            o("echo x || jarvo oddaj 'dwie\nlinie w cudzysłowie' && ls"),
            vec!["dwie\nlinie w cudzysłowie"]
        );
        assert_eq!(
            o("cat >> DZIENNIK.md <<'EOF'\n| wiersz dziennika |\nEOF\njarvo oddaj <<'EOF'\nStan fundamentu.\nEOF"),
            vec!["Stan fundamentu."]
        );
        assert_eq!(o("(cd /tmp && jarvo oddaj 'z nawiasu')"), vec!["z nawiasu"]);
        for nie in [
            "grep -n 'jarvo oddaj' plik.py",
            "echo \"napisz: jarvo oddaj tekst\"",
            "man jarvo oddaj",
            "jarvo oddaj",
            "jarvo oddajemy cos",
            "python3 - <<'PY'\nx = 'a && jarvo oddaj y'\njarvo oddaj z pliku\nPY\nls",
            "echo \"a; jarvo oddaj b\" && ls",
            "echo tekst | jarvo oddaj",
            "jarvo-oddaj x",
            "# jarvo oddaj komentarz",
        ] {
            assert!(o(nie).is_empty(), "{nie}");
        }
        assert!(teksty_oddania("eval", &json!({"command": "jarvo oddaj x"})).is_empty());
        assert_eq!(tekst_oddania("bash", &json!({"command": "ls"})), None);
        assert_eq!(
            tekst_oddania("bash", &json!({"command": "jarvo oddaj a; jarvo oddaj b"})),
            Some("a\n\nb".into())
        );
        assert_eq!(
            tekst_oddania("bash", &json!({"command": "jarvo oddaj \"Jedno zdanie.\""})),
            Some("Jedno zdanie.".into())
        );
    }

    #[test]
    fn test_za_cudzyslowem_i_tekst_i_tekst_wyniku() {
        assert_eq!(za_cudzyslowem("\"abc\" reszta", 0), 5);
        assert_eq!(za_cudzyslowem("'abc'", 0), 5);
        assert_eq!(za_cudzyslowem("\"a\\\"b\" x", 0), 6);
        assert_eq!(za_cudzyslowem("\"niezamknięty", 0), 13);
        assert_eq!(
            tekst(&json!([
                {"type": "thinking", "thinking": "x"},
                {"type": "text", "text": "Ala"},
                {"type": "text", "text": " ma kota"}
            ])),
            "Ala ma kota"
        );
        assert_eq!(tekst(&json!("gotowy")), "gotowy");
        assert_eq!(
            tekst_wyniku(&json!([
                {"type": "text", "text": "linia 1"},
                {"type": "image"},
                {"type": "text", "text": "linia 2"}
            ])),
            "linia 1\n[obraz]\nlinia 2"
        );
        assert_eq!(tekst_wyniku(&json!("wynik")), "wynik");
        assert_eq!(tekst_wyniku(&json!({"type": "text", "text": "x"})), "");
    }

    #[test]
    fn test_roznica_ms_i_linia() {
        assert_eq!(roznica_ms("2026-11-20T10:00:01Z", "2026-11-20T10:00:04Z"), Some(3000));
        assert_eq!(roznica_ms("2026-11-20T10:00:04Z", "2026-11-20T10:00:01Z"), None);
        assert_eq!(roznica_ms("2026-01-01T00:00:00", "2026-01-01T00:00:01.500"), Some(1500));
        assert_eq!(
            roznica_ms("2026-01-01T00:00:00+00:00", "2026-01-01T01:00:00+01:00"),
            Some(0)
        );
        assert_eq!(roznica_ms("2026-01-01T00:00:00", "2026-01-01T00:00:00Z"), None);
        assert_eq!(roznica_ms("zły", "2026-01-01T00:00:00Z"), None);
        assert_eq!(roznica_ms_wartosci(&Value::Null, &Value::Null), None);

        let k = Katalog::nowy();
        let p = k.sciezka().join("s.jsonl");
        zapisz_zwykle(&p, &[json!({"type": "session", "version": 3, "id": "s"})]);
        assert_eq!(linia(&p, 0).unwrap().unwrap()["id"], "s");
        assert!(linia(&p, 0).unwrap().unwrap().is_object());
        assert!(linia(&k.sciezka().join("brak"), 0).is_err());
        let q = k.sciezka().join("q.jsonl");
        std::fs::write(&q, "nie json\n").unwrap();
        assert_eq!(linia(&q, 0).unwrap(), None);
    }

    #[test]
    fn test_bez_powtorki() {
        let oddane = ["Wynik: 17.".to_owned()];
        assert_eq!(bez_powtorki("Wynik: 17.", &oddane), "");
        assert_eq!(bez_powtorki("Wynik: 17.\n\nDrugi: 20.", &oddane), "Drugi: 20.");
        assert_eq!(bez_powtorki("Wynik: 18.", &oddane), "Wynik: 18.");
        assert_eq!(
            bez_powtorki("Wynik: 17. [[czeka-na-tak]]", &oddane),
            "Wynik: 17. [[czeka-na-tak]]"
        );
        assert_eq!(
            bez_powtorki("Wynik: 17.\n```\nkod\n```", &oddane),
            "Wynik: 17.\n```\nkod\n```"
        );
        assert_eq!(bez_powtorki("  Wynik: 17.  ", &oddane), "");
        assert_eq!(bez_powtorki("cos", &[]), "cos");
    }

    #[test]
    fn test_skrot_kompresji_i_uzytkownika() {
        let komp = json!({
            "type": "compaction",
            "timestamp": "t",
            "shortSummary": "streszczenie",
            "tokensBefore": 611035,
            "tokensAfter": 43506
        });
        let s = skrot(&komp).unwrap();
        assert_eq!(s["typ"], "streszczenie");
        assert_eq!(s["przed"], 611035);
        assert_eq!(s["po"], 43506);
        let uzyt = json!({
            "type": "message",
            "id": "u1",
            "timestamp": "t",
            "message": {"role": "user", "content": [
                {"type": "text", "text": "[Panel · op · 12:00 · #p_a · wiadomość 1/2]\nz panelu\n\n---\n\n[Telegram · op · 12:01 · wiadomość 2/2]\nz telefonu"}
            ]}
        });
        let s = skrot(&uzyt).unwrap();
        assert_eq!(s["typ"], "uzytkownik");
        assert_eq!(s["tekst"], "z panelu\n\nz telefonu");
        assert_eq!(s["klucze"], json!(["p_a"]));
        assert_eq!(s["bloki"].as_array().unwrap().len(), 2);
        let puste =
            json!({"type": "message", "id": "u2", "parentId": "u1", "message": {"role": "user", "content": []}});
        assert_eq!(skrot(&puste), None);
        let tool =
            json!({"type": "message", "id": "r", "parentId": "a", "message": {"role": "toolResult", "content": []}});
        assert_eq!(skrot(&tool), None);
        let asystent = json!({
            "type": "message",
            "id": "a",
            "parentId": "u1",
            "message": {"role": "assistant", "content": [
                {"type": "text", "text": "[[oddaj]] Gotowe."},
                {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Sprawdzam", "arguments": {"command": "ls"}}
            ]}
        });
        let s = skrot_wartosc(&asystent);
        assert_eq!(s["typ"], "asystent");
        assert_eq!(s["tekst"], "Gotowe.");
        assert_eq!(s["oddane"], Value::Bool(true));
    }

    fn skrot_wartosc(e: &Value) -> Value {
        skrot(e).unwrap()
    }

    fn sesja_testowa(k: &Katalog) -> PathBuf {
        let p = k.sciezka().join("2026_01a13b13.jsonl");
        zapisz_zwykle(
            &p,
            &[
                json!({"type": "title", "v": 1, "title": "x"}),
                json!({"type": "session", "version": 3, "id": "01a13b13", "timestamp": "t", "cwd": "/tmp", "parentSession": "01a0"}),
                wiadomosc(
                    "u1",
                    None,
                    "user",
                    json!([{"type": "text", "text":
                    "Wiadomości od właściciela (panel, telegram). Zrób je.\n\n[Panel · gpu · 2026-11-17 · wiadomość 1/2]\nsprawdź GPU\n\n---\n\n[Telegram · gpu · 2026-11-17 · wiadomość 2/2]\nlink"}]),
                ),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([
                        {"type": "thinking", "thinking": "myślę SEKRET"},
                        {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Sprawdzam GPU", "arguments": {"command": "cat SEKRET"}}
                    ]),
                ),
                json!({"type": "message", "id": "r1", "parentId": "a1", "timestamp": "tr1",
                       "message": {"role": "toolResult", "content": [{"type": "text", "text": "SEKRET wynik"}], "toolCallId": "c1"}}),
                wiadomosc(
                    "a2",
                    Some("r1"),
                    "assistant",
                    json!([
                        {"type": "toolCall", "id": "c2", "name": "read", "intent": "Czytam log", "arguments": {"path": "/SEKRET"}}
                    ]),
                ),
                json!({"type": "message", "id": "r2", "parentId": "a2", "timestamp": "tr2",
                       "message": {"role": "toolResult", "content": [{"type": "text", "text": "SEKRET"}]}}),
                wiadomosc(
                    "x1",
                    Some("r2"),
                    "assistant",
                    json!([{"type": "text", "text": "porzucona gałąź"}]),
                ),
                json!({"type": "compaction", "id": "c9", "parentId": "r2", "timestamp": "t", "shortSummary": "streszczenie",
                       "summary": "długie SEKRET", "tokensBefore": 611035, "tokensAfter": 43506}),
                wiadomosc(
                    "a3",
                    Some("c9"),
                    "assistant",
                    json!([{"type": "text", "text": "Plan: restart bramy. [[czeka-na-tak]]"}]),
                ),
                wiadomosc(
                    "u2",
                    Some("a3"),
                    "user",
                    json!([{"type": "text", "text": "tak z terminala"}]),
                ),
            ],
        );
        p
    }

    #[test]
    fn test_os_sesji_aktywna_galaz_bez_wynikow_narzedzi() {
        let k = Katalog::nowy();
        let p = sesja_testowa(&k);
        let mut cz = Czytnik::new();
        let o = cz.os_sesji(Some(&p), 200, &[], false);
        assert_eq!(o["blad"], Value::Null);
        assert_eq!(o["pelny"], Value::Bool(true));
        assert_eq!(o["sesja"], "01a13b13");
        let typy: Vec<&str> = lista(&o).iter().map(|w| w["typ"].as_str().unwrap()).collect();
        assert_eq!(
            typy,
            vec!["uzytkownik", "kroki", "streszczenie", "asystent", "uzytkownik"]
        );
        let w = lista(&o);
        assert_eq!(
            (w[2]["przed"].as_i64(), w[2]["po"].as_i64()),
            (Some(611035), Some(43506))
        );
        assert_eq!(w[0]["zrodlo"], "panel");
        assert_eq!(w[0]["tekst"], "sprawdź GPU\n\nlink");
        assert_eq!(
            w[1]["kroki"],
            json!([
                {"nazwa": "bash", "intencja": "Sprawdzam GPU", "id": "c1", "wpis": "a1"},
                {"nazwa": "read", "intencja": "Czytam log", "id": "c2", "wpis": "a2"}
            ])
        );
        assert_eq!(w[3]["czeka_na_tak"], Value::Bool(true));
        assert_eq!(w[3]["tekst"], "Plan: restart bramy.");
        assert_eq!(w[4]["zrodlo"], "terminal");
        let calosc = serde_json::to_string(&o).unwrap();
        assert!(!calosc.contains("SEKRET"));
        assert!(!calosc.contains("porzucona"));
    }

    #[test]
    fn test_os_sesji_oddane_w_trakcie_tury_i_dopisek() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("oddane.jsonl");
        zapisz_zwykle(
            &p,
            &[
                json!({"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc("u1", None, "user", json!([{"type": "text", "text": "dwie rzeczy"}])),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([
                        {"type": "text", "text": "[[oddaj]] Pierwsza gotowa."},
                        {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}
                    ]),
                ),
                json!({"type": "message", "id": "r1", "parentId": "a1", "timestamp": "tr1",
                       "message": {"role": "toolResult", "content": [{"type": "text", "text": "x"}], "toolCallId": "c1"}}),
                wiadomosc(
                    "a2",
                    Some("r1"),
                    "assistant",
                    json!([{"type": "text", "text": "Druga gotowa."}]),
                ),
            ],
        );
        let mut cz = Czytnik::new();
        let o = cz.os_sesji(Some(&p), 200, &[], false);
        let w = lista(&o);
        assert_eq!(w.len(), 4);
        assert_eq!(
            (w[1]["tekst"].as_str().unwrap(), w[1]["oddane"].as_bool()),
            ("Pierwsza gotowa.", Some(true))
        );
        assert_eq!(w[2]["typ"], "kroki");
        assert_eq!(w[3]["tekst"], "Druga gotowa.");
        assert!(w[3].get("oddane").is_none());

        let p2 = k.sciezka().join("dopisek.jsonl");
        let dopisek = "<system-notice>\nUser interjection during work\n</system-notice>\n\
            Dopisek od właściciela w trakcie Twojej pracy: zanim zrobisz następny krok, napisz mu jedno zdanie.\n\n\
            [Panel · op · 2026-12-09 16:30:48 · #p_001a25b6dbeb · wiadomość 1/1]\nJak odpalić panel na minion?";
        zapisz_zwykle(
            &p2,
            &[
                json!({"type": "session", "version": 3, "id": "d", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc(
                    "u1",
                    None,
                    "user",
                    json!([{"type": "text", "text": "napraw instalator"}]),
                ),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([
                        {"type": "text", "text": "Czytam instalator."},
                        {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": "ls"}}
                    ]),
                ),
                wiadomosc("u2", Some("a1"), "user", json!([{"type": "text", "text": dopisek}])),
                wiadomosc(
                    "a2",
                    Some("u2"),
                    "assistant",
                    json!([
                        {"type": "text", "text": "Otwórz link z kluczem, podaję go niżej."},
                        {"type": "toolCall", "id": "c2", "name": "bash", "arguments": {"command": "jarvo panel klucz"}}
                    ]),
                ),
                wiadomosc(
                    "a3",
                    Some("a2"),
                    "assistant",
                    json!([
                        {"type": "text", "text": "Wracam do instalatora."},
                        {"type": "toolCall", "id": "c3", "name": "bash", "arguments": {"command": "ls"}}
                    ]),
                ),
                wiadomosc(
                    "a4",
                    Some("a3"),
                    "assistant",
                    json!([{"type": "text", "text": "Gotowe."}]),
                ),
            ],
        );
        let o2 = cz.os_sesji(Some(&p2), 200, &[], false);
        let wpisy: HashMap<String, Value> = lista(&o2)
            .iter()
            .map(|w| (w["id"].as_str().unwrap().to_owned(), w.clone()))
            .collect();
        assert_eq!(wpisy["u2"]["tekst"], "Jak odpalić panel na minion?");
        assert!(wpisy["u2"].get("dopisek").is_none());
        assert_eq!(wpisy["a2"]["oddane"], Value::Bool(true));
        assert_eq!(wpisy["a2"]["tekst"], "Otwórz link z kluczem, podaję go niżej.");
        for id in ["a1", "a3", "a4"] {
            assert!(wpisy[id].get("oddane").is_none(), "{id}");
        }
        let o3 = cz.os_sesji(Some(&p2), 200, &[], false);
        assert_eq!(o2, o3);
    }

    #[test]
    fn test_os_sesji_powtorzenie_raportu_po_oddaniu() {
        for (final_tekst, oczekiwane) in [
            ("Wynik: 17.", Vec::<&str>::new()),
            ("Wynik: 17.\n\nDrugi: 20.", vec!["Drugi: 20."]),
            ("Wynik: 18.", vec!["Wynik: 18."]),
            ("Wynik: 17. [[czeka-na-tak]]", vec!["Wynik: 17."]),
        ] {
            let k = Katalog::nowy();
            let p = k.sciezka().join("os.jsonl");
            zapisz_zwykle(
                &p,
                &[
                    json!({"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"}),
                    wiadomosc("u", None, "user", json!([{"type": "text", "text": "wynik?"}])),
                    wiadomosc(
                        "a",
                        Some("u"),
                        "assistant",
                        json!([
                            {"type": "toolCall", "id": "c", "name": "bash", "arguments": {"command": "jarvo oddaj 'Wynik: 17.'"}}
                        ]),
                    ),
                    wiadomosc(
                        "b",
                        Some("a"),
                        "assistant",
                        json!([{"type": "text", "text": final_tekst}]),
                    ),
                    wiadomosc("v", Some("b"), "user", json!([{"type": "text", "text": "powtórz"}])),
                    wiadomosc(
                        "c",
                        Some("v"),
                        "assistant",
                        json!([{"type": "text", "text": "Wynik: 17."}]),
                    ),
                ],
            );
            let mut cz = Czytnik::new();
            let o = cz.os_sesji(Some(&p), 200, &[], false);
            let odpowiedzi: Vec<&Value> = lista(&o).iter().filter(|w| w["typ"] == "asystent").collect();
            let teksty: Vec<&str> = odpowiedzi.iter().map(|w| w["tekst"].as_str().unwrap()).collect();
            let mut spodziewane = vec!["Wynik: 17."];
            spodziewane.extend(oczekiwane);
            spodziewane.push("Wynik: 17.");
            assert_eq!(teksty, spodziewane, "{final_tekst}");
            if final_tekst.contains("[[czeka-na-tak]]") {
                assert_eq!(odpowiedzi[1]["czeka_na_tak"], Value::Bool(true));
            }
        }
    }

    #[test]
    fn test_os_sesji_wiadomosc_jarvo_oddaj_i_przyrostowo() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("oddaj.jsonl");
        let oddaj = "jarvo oddaj <<'EOF'\n**Panel:** otwórz `100.102.239.120:9119/jarvo`.\n\n1. Wpisz klucz.\nEOF";
        zapisz_zwykle(
            &p,
            &[
                json!({"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc(
                    "u1",
                    None,
                    "user",
                    json!([{"type": "text", "text": "jak otworzyć panel?"}]),
                ),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([
                        {"type": "thinking", "thinking": "Na minion otwórz panel pod adresem"},
                        {"type": "toolCall", "id": "c1", "name": "bash", "arguments": {"command": oddaj}}
                    ]),
                ),
                json!({"type": "message", "id": "r1", "parentId": "a1", "timestamp": "tr1",
                       "message": {"role": "toolResult", "content": [{"type": "text", "text": "oddane"}], "toolCallId": "c1"}}),
                wiadomosc(
                    "a2",
                    Some("r1"),
                    "assistant",
                    json!([
                        {"type": "thinking", "thinking": "Sprawdzam status."},
                        {"type": "toolCall", "id": "c2", "name": "bash", "arguments": {"command": "jarvo status"}}
                    ]),
                ),
                wiadomosc(
                    "a3",
                    Some("a2"),
                    "assistant",
                    json!([{"type": "text", "text": "Koniec."}]),
                ),
            ],
        );
        let mut cz = Czytnik::new();
        let o = cz.os_sesji(Some(&p), 200, &[], false);
        let w = lista(&o);
        assert_eq!(w[1]["typ"], "asystent");
        assert_eq!(w[1]["oddane"], Value::Bool(true));
        assert_eq!(
            w[1]["tekst"],
            "**Panel:** otwórz `100.102.239.120:9119/jarvo`.\n\n1. Wpisz klucz."
        );
        let typy: Vec<&str> = w.iter().map(|x| x["typ"].as_str().unwrap()).collect();
        assert_eq!(typy, vec!["uzytkownik", "asystent", "kroki", "asystent"]);
        assert!(w[3].get("oddane").is_none());
        zapisz_zwykle(
            &p,
            &[wiadomosc(
                "a4",
                Some("a3"),
                "assistant",
                json!([
                    {"type": "toolCall", "id": "c4", "name": "bash", "arguments": {"command": "ls"}}
                ]),
            )],
        );
        let o2 = cz.os_sesji(Some(&p), 200, &[], false);
        let wpisy: HashMap<String, Value> = lista(&o2)
            .iter()
            .map(|w| (w["id"].as_str().unwrap().to_owned(), w.clone()))
            .collect();
        assert_eq!(wpisy["a3"]["oddane"], Value::Bool(true));
        assert_eq!(wpisy["a3"]["tekst"], "Koniec.");

        let p2 = k.sciezka().join("przyrost.jsonl");
        zapisz_zwykle(
            &p2,
            &[
                json!({"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc("u1", None, "user", json!([{"type": "text", "text": "pytanie"}])),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([{"type": "toolCall", "id": "c1", "name": "bash", "intent": "Pierwszy", "arguments": {}}]),
                ),
                wiadomosc("u2", Some("a1"), "user", json!([{"type": "text", "text": "dalej"}])),
            ],
        );
        let mut cz2 = Czytnik::new();
        let _ = cz2.os_sesji(Some(&p2), 200, &[], false);
        zapisz_zwykle(
            &p2,
            &[
                wiadomosc(
                    "a4",
                    Some("u2"),
                    "assistant",
                    json!([{"type": "toolCall", "id": "c", "name": "grep", "intent": "Szukam", "arguments": {}}]),
                ),
                wiadomosc(
                    "a5",
                    Some("a4"),
                    "assistant",
                    json!([{"type": "text", "text": "Znalazłem."}]),
                ),
            ],
        );
        let o1 = cz2.os_sesji(Some(&p2), 200, &[], false);
        let o2 = cz2.os_sesji(Some(&p2), 200, &[], false);
        assert_eq!(o1, o2);
        let w = lista(&o1);
        assert_eq!(w.last().unwrap()["tekst"], "Znalazłem.");
        assert_eq!(w[w.len() - 2]["kroki"][0]["nazwa"], "grep");
        let o3 = cz2.os_sesji(Some(&p2), 2, &[], false);
        assert_eq!(lista(&o3).len(), 2);
    }

    #[test]
    fn test_os_sesji_nieznany_format_i_obce() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("s.jsonl");
        zapisz_zwykle(&p, &[json!({"type": "session", "version": 99, "id": "x"})]);
        let mut cz = Czytnik::new();
        assert_eq!(cz.os_sesji(Some(&p), 200, &[], false)["blad"], "nieznany format");
        let q = k.sciezka().join("q.jsonl");
        zapisz_zwykle(&q, &[wiadomosc("u1", None, "user", json!("bez nagłówka"))]);
        assert_eq!(cz.os_sesji(Some(&q), 200, &[], false)["blad"], "nieznany format");
        assert_eq!(
            cz.os_sesji(Some(&k.sciezka().join("brak.jsonl")), 200, &[], false)["blad"],
            "brak pliku sesji"
        );
        assert_eq!(cz.os_sesji(None, 200, &[], false)["blad"], "brak pliku sesji");
        let r = k.sciezka().join("r.jsonl");
        zapisz_zwykle(
            &r,
            &[
                json!({"type": "session", "version": 3, "id": "r", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc("u1", None, "user", json!([{"type": "text", "text": "pytanie"}])),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([{"type": "text", "text": "odpowiedź"}]),
                ),
            ],
        );
        let obce = [
            json!({"typ": "asystent", "id": "o1", "tekst": "obcy", "kotwica": 1}),
            json!({"typ": "uzytkownik", "id": "o2", "tekst": "obcy 2", "kotwica": 1}),
            json!({"typ": "inny", "id": "o3"}),
        ];
        let o = cz.os_sesji(Some(&r), 200, &obce, true);
        let w = lista(&o);
        let n_wartosci: Vec<i64> = w.iter().map(|x| x["n"].as_i64().unwrap()).collect();
        assert_eq!(n_wartosci, vec![0, 1000, 1002, 1003]);
        assert_eq!(w[2]["id"], "o1");
        assert_eq!(w[3]["id"], "o2");
    }

    #[test]
    fn test_os_sesji_partia_panel_telegram_i_pobudki() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("2026_s2.jsonl");
        zapisz_zwykle(
            &p,
            &[
                json!({"type": "session", "version": 3, "id": "s2", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc(
                    "u1",
                    None,
                    "user",
                    json!([{"type": "text", "text":
                    "Wstęp.\n\n[Panel · op · 2026-11-17 12:00:00 · #p_abc123 · wiadomość 1/2]\nz panelu\n\n---\n\n\
                     [Telegram · op · 2026-11-17 12:00:01 · wiadomość 2/2]\nz telefonu"}]),
                ),
                wiadomosc("a1", Some("u1"), "assistant", json!([{"type": "text", "text": "ok"}])),
            ],
        );
        let mut cz = Czytnik::new();
        let o = cz.os_sesji(Some(&p), 200, &[], false);
        let w = lista(&o);
        assert_eq!(w[0]["klucze"], json!(["p_abc123"]));
        assert_eq!(w[0]["tekst"], "z panelu\n\nz telefonu");
        assert_eq!(
            w[0]["bloki"],
            json!([
                {"zrodlo": "panel", "tekst": "z panelu"},
                {"zrodlo": "telegram", "tekst": "z telefonu"}
            ])
        );

        let p2 = k.sciezka().join("op.jsonl");
        let pobudka = "[Limit · op · 07:34 · wiadomość 1/1]\nwznowienie";
        zapisz_zwykle(
            &p2,
            &[
                json!({"type": "session", "version": 3, "id": "op", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc("u1", None, "user", json!([{"type": "text", "text": pobudka}])),
                wiadomosc(
                    "u2",
                    Some("u1"),
                    "user",
                    json!([{"type": "text", "text":
                    format!("{pobudka}\n\n---\n\n[Panel · op · 08:06 · #p_a · wiadomość 2/2]\npytanie")}]),
                ),
                wiadomosc(
                    "a2",
                    Some("u2"),
                    "assistant",
                    json!([{"type": "text", "text": "wynik"}]),
                ),
                wiadomosc("u3", Some("a2"), "user", json!([{"type": "text", "text": pobudka}])),
                wiadomosc(
                    "a3",
                    Some("u3"),
                    "assistant",
                    json!([{"type": "text", "text": "po wznowieniu"}]),
                ),
                wiadomosc(
                    "u4",
                    Some("a3"),
                    "user",
                    json!([{"type": "text", "text": "wznowienie"}]),
                ),
            ],
        );
        let o2 = cz.os_sesji(Some(&p2), 200, &[], false);
        let wpisy: HashMap<String, Value> = lista(&o2)
            .iter()
            .map(|w| (w["id"].as_str().unwrap().to_owned(), w.clone()))
            .collect();
        assert_eq!(wpisy["u1"]["zrodlo"], "limit");
        assert_eq!(wpisy["u2"]["zrodlo"], "limit");
        assert_eq!(wpisy["u2"]["tekst"], "wznowienie\n\npytanie");
        assert_eq!(wpisy["u2"]["klucze"], json!(["p_a"]));
        assert_eq!(wpisy["u4"]["zrodlo"], "terminal");
        assert_eq!(wpisy["u4"]["tekst"], "wznowienie");
        assert_eq!(wpisy["a2"]["typ"], "asystent");
    }

    #[test]
    fn test_odpowiedzi_tura_z_krokami_to_jedna() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("2026_s1.jsonl");
        zapisz_zwykle(
            &p,
            &[json!({"type": "session", "version": 3, "id": "s1", "timestamp": "t", "cwd": "/tmp"})],
        );
        let mut cz = Czytnik::new();
        let mut licznik = 0usize;
        let mut tura = |rodzic: Option<String>, prosba: &str, odp: &str, panel: bool| -> String {
            let numer = licznik;
            licznik += 1;
            let u_id = format!("u{numer}");
            let mut wpisy: Vec<Value> = Vec::new();
            let tresc = if panel {
                format!("[Panel · op · 2026-11-18 · #p_abc · wiadomość 1/1]\n{prosba}")
            } else {
                prosba.to_owned()
            };
            wpisy.push(wiadomosc(
                &u_id,
                rodzic.as_deref(),
                "user",
                json!([{"type": "text", "text": tresc}]),
            ));
            let mut r = u_id.clone();
            for i in 0..20 {
                let mut content = vec![
                    json!({"type": "toolCall", "id": format!("c{numer}_{i}"), "name": "bash", "intent": format!("Krok {i}"), "arguments": {}}),
                ];
                if i % 5 == 0 {
                    content.insert(0, json!({"type": "text", "text": format!("Sprawdzam {i}…")}));
                }
                let a_id = format!("a{numer}_{i}");
                wpisy.push(wiadomosc(&a_id, Some(&r), "assistant", Value::Array(content)));
                let res_id = format!("r{numer}_{i}");
                wpisy.push(
                    json!({"type": "message", "id": res_id, "parentId": a_id, "timestamp": "t",
                                  "message": {"role": "toolResult", "content": [{"type": "text", "text": "wynik"}]}}),
                );
                r = res_id;
            }
            let f_id = format!("f{numer}");
            wpisy.push(wiadomosc(
                &f_id,
                Some(&r),
                "assistant",
                json!([{"type": "text", "text": odp}]),
            ));
            zapisz_zwykle(&p, &wpisy);
            f_id
        };
        let lisc = tura(None, "sprawdź dysk", "Dysk w porządku.", false);
        assert_eq!(cz.odpowiedzi(&p), Some(1));
        let lisc = tura(Some(lisc), "sprawdź dysk", "Gotowe.", true);
        assert_eq!(cz.odpowiedzi(&p), Some(1));
        let _lisc = tura(Some(lisc), "z terminala", "Zrobione.", false);
        assert_eq!(cz.odpowiedzi(&p), Some(2));
        assert_eq!(cz.odpowiedzi(&k.sciezka().join("brak.jsonl")), None);
    }

    #[test]
    fn test_nr_liscia_i_zapomnij() {
        let k = Katalog::nowy();
        let p = k.sciezka().join("n.jsonl");
        zapisz_zwykle(
            &p,
            &[
                json!({"type": "session", "version": 3, "id": "s", "timestamp": "t", "cwd": "/tmp"}),
                wiadomosc("u1", None, "user", json!([{"type": "text", "text": "pytanie"}])),
                wiadomosc(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([{"type": "text", "text": "odpowiedź"}]),
                ),
            ],
        );
        let mut cz = Czytnik::new();
        assert_eq!(cz.nr_liscia(Some(&p)), 1);
        zapisz_zwykle(
            &p,
            &[wiadomosc(
                "u2",
                Some("a1"),
                "user",
                json!([{"type": "text", "text": "dalej"}]),
            )],
        );
        assert_eq!(cz.nr_liscia(Some(&p)), 2);
        assert_eq!(cz.nr_liscia(None), -1);
        assert_eq!(cz.nr_liscia(Some(&k.sciezka().join("brak.jsonl"))), -1);
        let klucz = p.to_string_lossy().into_owned();
        let _ = cz.os_sesji(Some(&p), 200, &[], false);
        assert!(cz.stan(&klucz).is_some());
        cz.zapomnij_klucze(std::slice::from_ref(&klucz));
        assert!(cz.stan(&klucz).is_none());
        let _ = cz.os_sesji(Some(&p), 200, &[], false);
        cz.zapomnij_wszystko();
        assert!(cz.stan(&klucz).is_none());
    }

    #[test]
    fn test_szczegoly_kroku_na_zadanie_i_przyrostowo() {
        for zwarte in [false, true] {
            let k = Katalog::nowy();
            let p = k.sciezka().join("2026_s3.jsonl");
            let wpisy = [
                json!({"type": "session", "version": 3, "id": "s3", "timestamp": "2026-11-20T10:00:00Z", "cwd": "/tmp"}),
                wpis_czas(
                    "u1",
                    None,
                    "user",
                    json!([{"type": "text", "text": "napraw"}]),
                    "2026-11-20T10:00:00Z",
                    json!({}),
                ),
                wpis_czas(
                    "a1",
                    Some("u1"),
                    "assistant",
                    json!([
                        {"type": "thinking", "thinking": "Najpierw sprawdzę log."},
                        {"type": "toolCall", "id": "c1", "name": "bash", "intent": "Czytam log",
                         "arguments": {"command": "tail -n 5 log", "i": "Czytam log"}},
                        {"type": "text", "text": "I jeszcze plik."},
                        {"type": "toolCall", "id": "c2", "name": "edit", "intent": "Poprawiam", "arguments": {"path": "a.py"}}
                    ]),
                    "2026-11-20T10:00:01Z",
                    json!({}),
                ),
            ];
            if zwarte {
                zapisz_zwarte(&p, &wpisy);
            } else {
                zapisz_zwykle(&p, &wpisy);
            }
            let mut cz = Czytnik::new();
            let _ = cz.os_sesji(Some(&p), 200, &[], false);
            let o = cz.os_sesji(Some(&p), 200, &[], false);
            let kroki = &lista(&o).last().unwrap()["kroki"];
            assert_eq!(kroki[0]["id"], "c1");
            assert_eq!(kroki[0]["wpis"], "a1");
            assert_eq!(kroki[1]["id"], "c2");
            let k1 = cz.szczegoly(&p, "a1", "c1").unwrap().wartosc;
            assert_eq!(k1["argumenty"]["command"], "tail -n 5 log");
            assert_eq!(k1["mysl"], "Najpierw sprawdzę log.");
            assert_eq!(k1["wynik"], Value::Null);
            let k2 = cz.szczegoly(&p, "a1", "c2").unwrap().wartosc;
            assert_eq!(k2["narzedzie"], "edit");
            assert_eq!(k2["mysl"], "I jeszcze plik.");
            assert_eq!(k2["wynik"], Value::Null);

            let nr = cz.nr_liscia(Some(&p));
            let mut tresc = std::fs::read(&p).unwrap();
            let pos = tresc.windows(6).position(|w| w == b"napraw").unwrap();
            tresc[pos..pos + 6].copy_from_slice(b"zmiana");
            std::fs::write(&p, &tresc).unwrap();
            let dopisane = [
                wpis_czas(
                    "r1",
                    Some("a1"),
                    "toolResult",
                    json!([{"type": "text", "text": "linia 1\nlinia 2"}]),
                    "2026-11-20T10:00:03Z",
                    json!({"toolCallId": "c1", "toolName": "bash", "details": {"exitCode": 0, "wallTimeMs": 120}, "isError": false}),
                ),
                wpis_czas(
                    "r2",
                    Some("r1"),
                    "toolResult",
                    json!([{"type": "text", "text": "Edit rejected"}]),
                    "2026-11-20T10:00:04Z",
                    json!({"toolCallId": "c2", "toolName": "edit", "details": {"diff": "-a\n+b"}, "isError": true}),
                ),
            ];
            if zwarte {
                zapisz_zwarte(&p, &dopisane);
            } else {
                zapisz_zwykle(&p, &dopisane);
            }
            let k1 = cz.szczegoly(&p, "a1", "c1").unwrap().wartosc;
            assert_eq!(k1["wynik"], "linia 1\nlinia 2");
            assert_eq!(k1["kod"], 0);
            assert_eq!(k1["czas_ms"], 120);
            assert_eq!(k1["blad"], Value::Bool(false));
            let k2 = cz.szczegoly(&p, "a1", "c2").unwrap().wartosc;
            assert_eq!(k2["wynik"], "Edit rejected");
            assert_eq!(k2["zmiana"], "-a\n+b");
            assert_eq!(k2["blad"], Value::Bool(true));
            assert_eq!(k2["czas_ms"], 3000);
            assert_eq!(cz.nr_liscia(Some(&p)), nr + 2);
            let o2 = cz.os_sesji(Some(&p), 200, &[], false);
            assert!(serde_json::to_string(&o2).unwrap().contains("napraw"));
            assert!(!serde_json::to_string(&o2).unwrap().contains("linia 1"));
            let k1b = cz.szczegoly(&p, "a1", "c1").unwrap();
            assert!(k1b.z_pamieci);
            assert_eq!(k1b.wartosc, k1);
            assert!(cz.szczegoly(&p, "a1", "c9").is_none());
            assert!(cz.szczegoly(&p, "u1", "c1").is_none());
            assert!(cz.szczegoly(&p, "brak", "c1").is_none());
            assert!(cz.szczegoly(&k.sciezka().join("brak.jsonl"), "a1", "c1").is_none());

            let wynik = wpis_czas_bez_konca(
                "r3",
                Some("r2"),
                "toolResult",
                json!([]),
                "2026-11-20T10:00:05Z",
                json!({"toolCallId": "c3"}),
                zwarte,
            );
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            writeln!(f, "{wynik}").unwrap();
            assert_eq!(cz.nr_liscia(Some(&p)), nr + if zwarte { 3 } else { 2 });
        }
    }

    fn wpis_czas_bez_konca(
        id: &str,
        rodzic: Option<&str>,
        rola: &str,
        tresc: Value,
        czas: &str,
        reszta: Value,
        zwarte: bool,
    ) -> String {
        let w = wpis_czas(id, rodzic, rola, tresc, czas, reszta);
        let tekst = if zwarte {
            serde_json::to_string(&w).unwrap()
        } else {
            json_py(&w)
        };
        tekst[..tekst.len() - 1].to_owned()
    }

    #[test]
    fn test_z_panelu_i_szczegoly_pusty() {
        let mut wpisy: HashMap<String, WpisStan> = HashMap::new();
        wpisy.insert(
            "u".into(),
            WpisStan {
                rodzic: None,
                skrot: Some(json!({"typ": "uzytkownik", "klucze": ["p1"]})),
            },
        );
        wpisy.insert(
            "a".into(),
            WpisStan {
                rodzic: Some("u".into()),
                skrot: Some(json!({"typ": "asystent"})),
            },
        );
        assert!(z_panelu(&wpisy, Some("a")));
        assert!(!z_panelu(&wpisy, None));
        assert!(!z_panelu(&wpisy, Some("brak")));
        let mut cykl = wpisy.clone();
        cykl.insert(
            "x".into(),
            WpisStan {
                rodzic: Some("y".into()),
                skrot: None,
            },
        );
        cykl.insert(
            "y".into(),
            WpisStan {
                rodzic: Some("x".into()),
                skrot: None,
            },
        );
        assert!(!z_panelu(&cykl, Some("x")));
    }
}
