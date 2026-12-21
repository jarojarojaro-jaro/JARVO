//! `jarvo flota os`: oś zadań floty z `<dane>/jarvo/state/os-floty.db` (docs/HQ.md „Oś floty”), tylko do odczytu,
//! i `jarvo flota stop`: odwołanie zadania przez właściciela.
//!
//! Agent widzi jednym poleceniem, co dziś (albo w podanym dniu) zlecono flocie, kto pracuje teraz i które urządzenia są
//! zajęte; `--pelne <id>` daje pełny prompt i wynik jednego wpisu, `--szukaj <tekst>` wpisy ze wszystkich dni z tym
//! tekstem w treści zlecenia, tytule albo wyniku (bez wielkości liter i polskich znaków). Bazę zbiera panel (silnik
//! HQ), CLI jej nie zmienia. Odczyt i kolejność z hq/plugin/os_floty.py (jedna definicja dla panelu i CLI).
//!
//! Rdzeń nie zna Pythona: zależności spoza tej skrzyni (`hq/plugin/os_floty.py`, `jarvo.sprzatanie_kart`,
//! `jarvo.hermes`, `jarvo.srodowisko`), zegar (`time`) i wyjście (`print`) wchodzą przez interfejsy zwrotne;
//! wiązanie `jarvo-py` podłącza do nich prawdziwe moduły Pythona.

use std::path::{Path, PathBuf};

use serde_json::{Map, Number, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::system;

/// Etykiety stanów zlecenia w ośrodku (kolejność jak w słowniku Pythona).
pub const STANY: [(&str, &str); 5] = [
    ("w_toku", "w toku"),
    ("pytanie", "pytanie"),
    ("gotowe", "gotowe"),
    ("przerwane", "przerwane"),
    ("blad", "błąd"),
];

/// Elementy ścieżki wtyczki HQ względem korzenia repo (`hq/plugin/os_floty.py`).
pub const WTYK: [&str; 3] = ["hq", "plugin", "os_floty.py"];

/// Zdanie pomocy dla nieznanego albo brakującego podpolecenia `flota`.
pub const UZYCIE_FLOTA: &str = "Użycie: jarvo flota os [--dzien RRRR-MM-DD] [--agent a] [--szukaj tekst] [--pelne <id>] \
                                [--json]\n        jarvo flota stop <numer zadania> <powód>";

/// Zegar i czas lokalny (`time.strftime`, `time.localtime`, `time.monotonic`).
pub trait Zegar<E> {
    /// `time.strftime(format, time.localtime(float(ts)))`; `None` = bieżący czas lokalny.
    fn strftime(&mut self, format: &str, ts: Option<&Value>) -> Result<String, E>;
    /// `time.monotonic()`.
    fn monotonic(&mut self) -> Result<f64, E>;
}

/// Wyjście poleceń (`print` na `sys.stdout` i `sys.stderr`).
pub trait Wyjscie<E> {
    fn stdout(&mut self, tekst: &str) -> Result<(), E>;
    fn stderr(&mut self, tekst: &str) -> Result<(), E>;
}

/// Wartość słownika `STANY` z Pythona (może być podmieniona w module).
pub fn stany_domyslne() -> Value {
    let mut mapa = Map::new();
    for (klucz, wartosc) in STANY {
        mapa.insert(klucz.to_string(), Value::String(wartosc.to_string()));
    }
    Value::Object(mapa)
}

/// `u.jarvo_dane / "state" / "os-floty.db"`.
pub fn plik_bazy(jarvo_dane: &Path) -> PathBuf {
    let state = system::pathlib(jarvo_dane.join("state").as_os_str());
    system::pathlib(state.join("os-floty.db").as_os_str())
}

/// `_REPO / "hq" / "plugin" / "os_floty.py"`.
pub fn sciezka_wtyczki(repo: &Path) -> PathBuf {
    let mut wynik = system::pathlib(repo.as_os_str());
    for element in WTYK {
        wynik = system::pathlib(wynik.join(element).as_os_str());
    }
    wynik
}

fn element<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn get_metoda<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn etykieta_stanu(stan: &Value, stany: &Value) -> String {
    if let Value::String(klucz) = stan
        && let Value::Object(mapa) = stany
        && let Some(wartosc) = mapa.get(klucz)
    {
        return tekst_pythona(wartosc);
    }
    tekst_pythona(stan)
}

fn pad_prawo(tekst: &str, szerokosc: usize) -> String {
    let znaki = tekst.chars().count();
    if znaki >= szerokosc {
        return tekst.to_string();
    }
    format!("{tekst}{}", " ".repeat(szerokosc - znaki))
}

fn liczba_i64(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "integer required")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as an integer", typ_pythona(inne)),
        )),
    }
}

fn dlugosc(v: &Value) -> Result<usize, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.len()),
        Value::String(s) => Ok(s.chars().count()),
        Value::Object(mapa) => Ok(mapa.len()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("object of type '{}' has no len()", typ_pythona(inne)),
        )),
    }
}

fn join_py(v: &Value, separator: &str) -> Result<String, Blad> {
    match v {
        Value::Array(lista) => {
            let mut czesci = Vec::with_capacity(lista.len());
            for (i, x) in lista.iter().enumerate() {
                match x {
                    Value::String(s) => czesci.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("sequence item {i}: expected str instance, {} found", typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(czesci.join(separator))
        }
        Value::String(s) => Ok(s.chars().map(String::from).collect::<Vec<_>>().join(separator)),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "can only join an iterable")),
    }
}

fn pierwsza_prawdziwa(wartosci: &[Option<&Value>], domyslna: &str) -> String {
    for wartosc in wartosci {
        if let Some(v) = wartosc
            && prawdziwa(v)
        {
            return tekst_pythona(v);
        }
    }
    domyslna.to_string()
}

fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn pisz_json(v: &Value, indent: Option<usize>, poziom: usize, out: &mut String) {
    match v {
        Value::Null => out.push_str("null"),
        Value::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => out.push_str(&i.to_string()),
            (_, Some(u), _) => out.push_str(&u.to_string()),
            (_, _, Some(f)) => {
                if f.is_nan() {
                    out.push_str("NaN");
                } else if f.is_infinite() {
                    out.push_str(if f > 0.0 { "Infinity" } else { "-Infinity" });
                } else {
                    out.push_str(&tekst_pythona(v));
                }
            }
            _ => out.push_str(&n.to_string()),
        },
        Value::String(s) => out.push_str(&napis_json(s)),
        Value::Array(lista) => {
            if lista.is_empty() {
                out.push_str("[]");
                return;
            }
            out.push('[');
            if let Some(w) = indent {
                let wewn = " ".repeat(w * (poziom + 1));
                out.push('\n');
                for (i, x) in lista.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&wewn);
                    pisz_json(x, indent, poziom + 1, out);
                }
                out.push('\n');
                out.push_str(&" ".repeat(w * poziom));
            } else {
                for (i, x) in lista.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    pisz_json(x, indent, poziom + 1, out);
                }
            }
            out.push(']');
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                out.push_str("{}");
                return;
            }
            out.push('{');
            if let Some(w) = indent {
                let wewn = " ".repeat(w * (poziom + 1));
                out.push('\n');
                for (i, (k, x)) in mapa.iter().enumerate() {
                    if i > 0 {
                        out.push_str(",\n");
                    }
                    out.push_str(&wewn);
                    out.push_str(&napis_json(k));
                    out.push_str(": ");
                    pisz_json(x, indent, poziom + 1, out);
                }
                out.push('\n');
                out.push_str(&" ".repeat(w * poziom));
            } else {
                for (i, (k, x)) in mapa.iter().enumerate() {
                    if i > 0 {
                        out.push_str(", ");
                    }
                    out.push_str(&napis_json(k));
                    out.push_str(": ");
                    pisz_json(x, indent, poziom + 1, out);
                }
            }
            out.push('}');
        }
    }
}

/// `json.dumps(v, ensure_ascii=False[, indent=indent])` dla wartości JSON; `None` = bez wcięć.
pub fn json_dumps(v: &Value, indent: Option<usize>) -> String {
    let mut wynik = String::new();
    pisz_json(v, indent, 0, &mut wynik);
    wynik
}

fn zaokraglij_jedna(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.1}").parse::<f64>().unwrap_or(x)
}

fn format_f1(v: &Value) -> Result<String, Blad> {
    let f = match v {
        Value::Bool(b) => f64::from(*b),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "must be real number"))?,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("must be real number, not {}", typ_pythona(inne)),
            ));
        }
    };
    if f.is_nan() {
        return Ok("nan".to_string());
    }
    if f.is_infinite() {
        return Ok(if f > 0.0 { "inf" } else { "-inf" }.to_string());
    }
    Ok(format!("{f:.1}"))
}

fn godz_opcja<E: From<Blad>>(ts: Option<&Value>, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    match ts {
        Some(v) if prawdziwa(v) => Ok(zegar.strftime("%H:%M", Some(v))?),
        _ => Ok(String::new()),
    }
}

fn data_opcja<E: From<Blad>>(ts: Option<&Value>, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    match ts {
        Some(v) if prawdziwa(v) => Ok(zegar.strftime("%Y-%m-%d %H:%M:%S", Some(v))?),
        _ => Ok("-".to_string()),
    }
}

/// `_godz(ts)`: `%H:%M` czasu lokalnego albo pusty napis dla wartości fałszywej.
pub fn godz<E: From<Blad>>(ts: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    godz_opcja(Some(ts), zegar)
}

/// `_data(ts)`: `%Y-%m-%d %H:%M:%S` czasu lokalnego albo `-` dla wartości fałszywej.
pub fn data<E: From<Blad>>(ts: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    data_opcja(Some(ts), zegar)
}

/// `_trafien(n)`: `1 trafienie`, `2 trafienia` (bez 12–14), reszta `trafień`.
pub fn trafien(n: i64) -> String {
    if n == 1 {
        return "1 trafienie".to_string();
    }
    let m10 = n.rem_euclid(10);
    let m100 = n.rem_euclid(100);
    if matches!(m10, 2..=4) && !matches!(m100, 12..=14) {
        format!("{n} trafienia")
    } else {
        format!("{n} trafień")
    }
}

/// Jedna linia skrótu: czas, stan, agent ← zlecił (kanał), tytuł, zasoby, id do --pelne.
pub fn linia<E: From<Blad>>(z: &Value, stany: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let start = get_metoda(z, "start_at")?;
    let koniec = get_metoda(z, "koniec_at")?;
    let czas = format!("{}-{}", godz_opcja(start, zegar)?, godz_opcja(koniec, zegar)?);
    let zasoby = match get_metoda(z, "zasoby")? {
        Some(v) if prawdziwa(v) => format!(" [{}]", join_py(element(z, "zasoby")?, ", ")?),
        _ => String::new(),
    };
    let stan = element(z, "stan")?;
    let etykieta = etykieta_stanu(stan, stany);
    let agent = element(z, "agent")?;
    let zlecil = element(z, "zlecil")?;
    let kanal = element(z, "kanal")?;
    let tytul = element(z, "tytul")?;
    let id = element(z, "id")?;
    Ok(format!(
        "{} {} {} ← {} ({})  {}{}  #{}",
        pad_prawo(&czas, 11),
        pad_prawo(&etykieta, 9),
        tekst_pythona(agent),
        tekst_pythona(zlecil),
        tekst_pythona(kanal),
        tekst_pythona(tytul),
        zasoby,
        tekst_pythona(id)
    ))
}

/// Skrót dnia: nagłówek z liczbą zadań i dniami, potem otwarte i skończone.
pub fn tekst_dnia<E: From<Blad>>(d: &Value, stany: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let zadania = element(d, "zadania")?;
    let lista = zadania.as_array().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(zadania)),
        )
    })?;
    let mut otwarte: Vec<&Value> = Vec::new();
    let mut reszta: Vec<&Value> = Vec::new();
    for z in lista {
        let stan = element(z, "stan")?;
        if matches!(stan.as_str(), Some("w_toku" | "pytanie")) {
            otwarte.push(z);
        } else {
            reszta.push(z);
        }
    }
    let dzien = element(d, "dzien")?;
    let dni = element(d, "dni")?;
    let mut naglowek = format!("Oś floty {}: {} zadań", tekst_pythona(dzien), lista.len());
    if prawdziwa(dni) {
        let dni_lista = dni
            .as_array()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("'{}' object is not iterable", typ_pythona(dni))))?;
        let pierwsze: Vec<String> = dni_lista.iter().take(7).map(tekst_pythona).collect();
        naglowek.push_str(&format!(" (dni z wpisami: {}", pierwsze.join(", ")));
        if dni_lista.len() > 7 {
            naglowek.push_str(", …");
        }
        naglowek.push(')');
    }
    let mut w = vec![naglowek];
    if !otwarte.is_empty() {
        w.push(String::new());
        w.push("Teraz (w toku i pytania):".to_string());
        for z in &otwarte {
            w.push(linia(z, stany, zegar)?);
        }
    }
    if !reszta.is_empty() {
        w.push(String::new());
        w.push("Skończone tego dnia (od najnowszego):".to_string());
        for z in &reszta {
            w.push(linia(z, stany, zegar)?);
        }
    }
    if lista.is_empty() {
        w.push("(brak wpisów; oś zbiera panel, gdy działa: jarvo up)".to_string());
    }
    w.push(String::new());
    w.push("Pełny wpis: jarvo flota os --pelne <id>".to_string());
    Ok(w.join("\n"))
}

/// Trafienia szukania od najnowszego: dzień przed linią, pod nią fragment promptu albo wyniku.
pub fn tekst_szukania<E: From<Blad>>(d: &Value, stany: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let q = element(d, "q")?;
    let trafien_v = element(d, "trafien")?;
    let zadania = element(d, "zadania")?;
    let lista = zadania.as_array().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(zadania)),
        )
    })?;
    let liczba_trafien = liczba_i64(trafien_v)?;
    let mut naglowek = format!("Oś floty, szukanie „{}”: {}", tekst_pythona(q), trafien(liczba_trafien));
    if liczba_trafien > lista.len() as i64 {
        naglowek.push_str(&format!(" (pokazane {} najnowszych)", lista.len()));
    }
    let mut w = vec![naglowek];
    for z in lista {
        let start_at = get_metoda(z, "start_at")?;
        let start = match start_at {
            Some(v) if prawdziwa(v) => Some(v),
            _ => get_metoda(z, "koniec_at")?,
        };
        let dzien = match start {
            Some(v) if prawdziwa(v) => zegar.strftime("%Y-%m-%d", Some(v))?,
            _ => "?".to_string(),
        };
        w.push(format!("{} {}", pad_prawo(&dzien, 10), linia(z, stany, zegar)?));
        if let Some(trafienie) = get_metoda(z, "trafienie")?
            && prawdziwa(trafienie)
        {
            let pole = element(trafienie, "pole")?;
            let tekst = element(trafienie, "tekst")?;
            w.push(format!(
                "{}{}: {}",
                " ".repeat(11),
                tekst_pythona(pole),
                tekst_pythona(tekst)
            ));
        }
    }
    if !lista.is_empty() {
        w.push(String::new());
        w.push("Pełny wpis: jarvo flota os --pelne <id>".to_string());
    }
    Ok(w.join("\n"))
}

/// Pełny wpis: tytuł, metadane, zasoby, powiązania, prompt i wynik.
pub fn tekst_wpisu<E: From<Blad>>(z: &Value, stany: &Value, zegar: &mut dyn Zegar<E>) -> Result<String, E> {
    let id = element(z, "id")?;
    let tytul = element(z, "tytul")?;
    let mut w = vec![format!("{}  {}", tekst_pythona(id), tekst_pythona(tytul))];
    let rodzaj = element(z, "rodzaj")?;
    let agent = element(z, "agent")?;
    let zlecil = element(z, "zlecil")?;
    let kanal = element(z, "kanal")?;
    let stan = element(z, "stan")?;
    w.push(format!(
        "rodzaj {} · agent {} · zlecił {} · kanał {} · stan {}",
        tekst_pythona(rodzaj),
        tekst_pythona(agent),
        tekst_pythona(zlecil),
        tekst_pythona(kanal),
        etykieta_stanu(stan, stany)
    ));
    let start = data_opcja(get_metoda(z, "start_at")?, zegar)?;
    let koniec = data_opcja(get_metoda(z, "koniec_at")?, zegar)?;
    let mut trzecia = format!("start {start} · koniec {koniec}");
    if let Some(wywolania) = get_metoda(z, "wywolania")?
        && !wywolania.is_null()
    {
        trzecia.push_str(&format!(" · wywołania {}", tekst_pythona(wywolania)));
    }
    w.push(trzecia);
    if let Some(zasoby) = get_metoda(z, "zasoby")?
        && prawdziwa(zasoby)
    {
        w.push(format!("zasoby: {}", join_py(element(z, "zasoby")?, ", ")?));
    }
    let rodzic = get_metoda(z, "rodzic")?;
    let watek = get_metoda(z, "watek_id")?;
    let rodzic_prawda = rodzic.is_some_and(prawdziwa);
    let watek_prawda = watek.is_some_and(prawdziwa);
    if rodzic_prawda || watek_prawda {
        let mut czesci: Vec<String> = Vec::new();
        if rodzic_prawda {
            czesci.push(format!("rodzic {}", tekst_pythona(element(z, "rodzic")?)));
        }
        if watek_prawda {
            czesci.push(format!("wątek {}", tekst_pythona(element(z, "watek_id")?)));
        }
        w.push(czesci.join(" · "));
    }
    w.push(String::new());
    w.push("Prompt:".to_string());
    w.push(pierwsza_prawdziwa(&[get_metoda(z, "prompt")?], "(brak)"));
    w.push(String::new());
    w.push("Wynik:".to_string());
    w.push(pierwsza_prawdziwa(
        &[get_metoda(z, "wynik_pelny")?, get_metoda(z, "wynik")?],
        "(brak)",
    ));
    Ok(w.join("\n"))
}

/// Argumenty `polecenie_stop`: pola obiektu `a` czytane w kolejności Pythona.
pub trait ArgumentyStop<E> {
    fn zadanie(&mut self) -> Result<String, E>;
    fn powod(&mut self) -> Result<Vec<String>, E>;
    fn json(&mut self) -> Result<bool, E>;
}

/// Zależności `polecenie_stop`: walidacja numeru karty i wywołanie `odwolaj` (możliwe do podmiany).
pub trait ZaleznosciStop<E> {
    fn karta_ok(&mut self, karta: &str) -> Result<bool, E>;
    fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, E>;
}

/// `jarvo flota stop [--json] <zadanie> <powód>`: sprawdza argumenty, woła `odwolaj` i wypisuje wynik.
pub fn polecenie_stop<E, A, Z>(argumenty: &mut A, zaleznosci: &mut Z, wyjscie: &mut dyn Wyjscie<E>) -> Result<i64, E>
where
    E: From<Blad>,
    A: ArgumentyStop<E>,
    Z: ZaleznosciStop<E>,
{
    let zadanie = argumenty.zadanie()?;
    let powod_czesci = argumenty.powod()?;
    let karta = system::py_strip(&zadanie).to_string();
    let powod = system::py_strip(&powod_czesci.join(" ")).to_string();
    if !zaleznosci.karta_ok(&karta)? || powod.is_empty() {
        wyjscie.stderr("Użycie: jarvo flota stop <numer zadania t_…> <powód słowami właściciela>")?;
        return Ok(2);
    }
    let w = zaleznosci.odwolaj(&karta, &powod)?;
    if argumenty.json()? {
        wyjscie.stdout(&json_dumps(&w, None))?;
        return Ok(liczba_i64(element(&w, "kod")?)?);
    }
    let lista = element(&w, "lista")?;
    let zatrzymane = element(&w, "zatrzymane")?;
    let zywe = element(&w, "zywe")?;
    let czas_s = element(&w, "czas_s")?;
    let zywe_tekst = if prawdziwa(zywe) {
        join_py(zywe, ", ")?
    } else {
        "brak".to_string()
    };
    let tekst = format!(
        "Zadanie {} odwołane przez właściciela: {}; zatrzymane przebiegi: {}, żywe procesy zadania: {} ({} s).",
        karta,
        tekst_pythona(lista),
        dlugosc(zatrzymane)?,
        zywe_tekst,
        format_f1(czas_s)?
    );
    wyjscie.stdout(&tekst)?;
    Ok(liczba_i64(element(&w, "kod")?)?)
}

/// Kod wyjścia `uruchom` (`r.returncode`); `Tekst` obejmuje `None` i wartości spoza liczb całkowitych.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Kod {
    Liczba(i64),
    Tekst(String),
}

impl Kod {
    fn zero(&self) -> bool {
        matches!(self, Kod::Liczba(0))
    }

    fn opis(&self) -> String {
        match self {
            Kod::Liczba(n) => n.to_string(),
            Kod::Tekst(s) => s.clone(),
        }
    }
}

/// Zależności `odwolaj`: zapis odwołania, bieżąca wersja, środowisko, Hermes i zatrzymanie procesów.
pub trait ZaleznosciOdwolania<E> {
    type Env;
    fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), E>;
    fn biezace(&mut self) -> Result<Value, E>;
    fn srodowisko(&mut self) -> Result<Self::Env, E>;
    fn uruchom_hermes(&mut self, checkout: &Value, argumenty: &[String], env: &Self::Env) -> Result<Kod, E>;
    fn zatrzymaj_karte(&mut self, karta: &str) -> Result<(Vec<String>, Vec<String>), E>;
}

/// Wspólne dla terminala i panelu: zapis odwołania, komentarz i archiwum w Hermesie, zatrzymanie procesów zadania.
pub fn odwolaj<E, Z>(karta: &str, powod: &str, zaleznosci: &mut Z, zegar: &mut dyn Zegar<E>) -> Result<Value, E>
where
    E: From<Blad>,
    Z: ZaleznosciOdwolania<E>,
{
    let t0 = zegar.monotonic()?;
    zaleznosci.zapisz_odwolanie(karta, powod)?;
    let biezace = zaleznosci.biezace()?;
    let checkout = get_metoda(&biezace, "hermes")?;
    let ma_checkout = checkout.is_some_and(prawdziwa);
    let mut lista = "brak Hermesa".to_string();
    let mut kody: Vec<Kod> = Vec::new();
    if let Some(checkout) = checkout
        && prawdziwa(checkout)
    {
        let env = zaleznosci.srodowisko()?;
        let teraz = zegar.strftime("%d.%m %H:%M", None)?;
        let komentarz = format!(
            "Odwołane przez właściciela ({teraz}): {powod}. Zadania nie wznawiamy ani nie zakładamy od nowa bez jego \
             nowego polecenia."
        );
        let argumenty = [
            vec![
                "kanban".to_string(),
                "comment".to_string(),
                "--author".to_string(),
                "wlasciciel".to_string(),
                karta.to_string(),
                komentarz,
            ],
            vec!["kanban".to_string(), "archive".to_string(), karta.to_string()],
        ];
        for argumenty in &argumenty {
            kody.push(zaleznosci.uruchom_hermes(checkout, argumenty, &env)?);
        }
        let ostatni = kody.last().expect("dwa wywołania Hermesa");
        lista = if ostatni.zero() {
            "zarchiwizowane na liście zadań".to_string()
        } else {
            format!("lista zadań: kod {} (sprawdź numer zadania)", ostatni.opis())
        };
    }
    let (zatrzymane, zywe) = zaleznosci.zatrzymaj_karte(karta)?;
    let lista_ok = if ma_checkout {
        Some(kody.last().is_some_and(Kod::zero))
    } else {
        None
    };
    let t1 = zegar.monotonic()?;
    let czas_s = zaokraglij_jedna(t1 - t0);
    let kod = i64::from(!zywe.is_empty() || lista_ok == Some(false));
    let mut wynik = Map::new();
    wynik.insert("zadanie".to_string(), Value::String(karta.to_string()));
    wynik.insert("lista".to_string(), Value::String(lista));
    wynik.insert(
        "lista_ok".to_string(),
        match lista_ok {
            Some(b) => Value::Bool(b),
            None => Value::Null,
        },
    );
    wynik.insert(
        "zatrzymane".to_string(),
        Value::Array(zatrzymane.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "zywe".to_string(),
        Value::Array(zywe.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "czas_s".to_string(),
        Number::from_f64(czas_s).map_or(Value::Null, Value::Number),
    );
    wynik.insert("kod".to_string(), Value::Number(kod.into()));
    Ok(Value::Object(wynik))
}

/// Podpolecenie `jarvo flota`: `os`, `stop` albo nic (zdanie użycia).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrybFloty {
    Stop,
    Os,
    Inny,
}

/// Argumenty `polecenie_flota`: pola obiektu `a` czytane w kolejności Pythona.
pub trait ArgumentyFlota<E> {
    fn tryb(&mut self) -> Result<TrybFloty, E>;
    fn pelne(&mut self) -> Result<Value, E>;
    fn szukaj(&mut self) -> Result<Value, E>;
    fn dzien(&mut self) -> Result<Value, E>;
    fn agent(&mut self) -> Result<Value, E>;
    fn json(&mut self) -> Result<bool, E>;
}

/// Zależności `polecenie_flota`: `polecenie_stop`, wtyczka `hq/plugin/os_floty.py` i ścieżka bazy.
pub trait ZaleznosciFlota<E> {
    fn polecenie_stop(&mut self) -> Result<i64, E>;
    fn os_floty(&mut self) -> Result<(), E>;
    fn plik_bazy(&mut self) -> Result<PathBuf, E>;
    fn wpis(&mut self, plik: &Path, id: &Value) -> Result<Option<Value>, E>;
    fn slowa_frazy(&mut self, fraza: &Value) -> Result<bool, E>;
    fn szukaj(&mut self, plik: &Path, q: &Value, agent: Option<&Value>) -> Result<Value, E>;
    fn dzien_ok(&mut self, dzien: &Value) -> Result<bool, E>;
    fn lista(&mut self, plik: &Path, dzien: Option<&Value>, agent: Option<&Value>) -> Result<Value, E>;
}

/// `jarvo flota os` i `jarvo flota stop` (pierwszy stopień polecenia `flota`).
pub fn polecenie_flota<E, A, Z>(
    argumenty: &mut A,
    zaleznosci: &mut Z,
    wyjscie: &mut dyn Wyjscie<E>,
    zegar: &mut dyn Zegar<E>,
    stany: &Value,
) -> Result<i64, E>
where
    E: From<Blad>,
    A: ArgumentyFlota<E>,
    Z: ZaleznosciFlota<E>,
{
    match argumenty.tryb()? {
        TrybFloty::Stop => return zaleznosci.polecenie_stop(),
        TrybFloty::Inny => {
            wyjscie.stdout(UZYCIE_FLOTA)?;
            return Ok(2);
        }
        TrybFloty::Os => {}
    }
    zaleznosci.os_floty()?;
    let plik = zaleznosci.plik_bazy()?;
    let pelne = argumenty.pelne()?;
    if prawdziwa(&pelne) {
        let z = zaleznosci.wpis(&plik, &pelne)?;
        let Some(z) = z else {
            wyjscie.stderr(&format!("Nie ma zadania {} na osi floty.", tekst_pythona(&pelne)))?;
            return Ok(1);
        };
        if argumenty.json()? {
            let mut obj = Map::new();
            obj.insert("zadanie".to_string(), z);
            wyjscie.stdout(&json_dumps(&Value::Object(obj), Some(1)))?;
        } else {
            wyjscie.stdout(&tekst_wpisu(&z, stany, zegar)?)?;
        }
        return Ok(0);
    }
    let szukaj = argumenty.szukaj()?;
    if !szukaj.is_null() {
        if !zaleznosci.slowa_frazy(&szukaj)? {
            wyjscie.stderr("Podaj tekst do szukania.")?;
            return Ok(2);
        }
        let agent = argumenty.agent()?;
        let agent_opt = if prawdziwa(&agent) { Some(&agent) } else { None };
        let d = zaleznosci.szukaj(&plik, &szukaj, agent_opt)?;
        if argumenty.json()? {
            wyjscie.stdout(&json_dumps(&d, Some(1)))?;
        } else {
            wyjscie.stdout(&tekst_szukania(&d, stany, zegar)?)?;
        }
        return Ok(0);
    }
    let dzien = argumenty.dzien()?;
    if prawdziwa(&dzien) && !zaleznosci.dzien_ok(&dzien)? {
        wyjscie.stderr("Dzień podaj jako RRRR-MM-DD.")?;
        return Ok(2);
    }
    let dzien_opt = if prawdziwa(&dzien) { Some(&dzien) } else { None };
    let agent = argumenty.agent()?;
    let agent_opt = if prawdziwa(&agent) { Some(&agent) } else { None };
    let d = zaleznosci.lista(&plik, dzien_opt, agent_opt)?;
    if argumenty.json()? {
        wyjscie.stdout(&json_dumps(&d, Some(1)))?;
    } else {
        wyjscie.stdout(&tekst_dnia(&d, stany, zegar)?)?;
    }
    Ok(0)
}

/// Opis jednego argumentu argparse (`add_argument`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecArgumentu {
    pub nazwa: &'static str,
    pub metavar: Option<&'static str>,
    pub help: &'static str,
    pub action: Option<&'static str>,
    pub nargs: Option<&'static str>,
}

/// Opis podpolecenia argparse (`add_parser`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecPolecenia {
    pub nazwa: &'static str,
    pub help: &'static str,
    pub description: &'static str,
    pub argumenty: &'static [SpecArgumentu],
}

/// Opis całego polecenia `jarvo flota` (help, opis, podpolecenia i domyślna funkcja).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SpecFloty {
    pub nazwa: &'static str,
    pub help: &'static str,
    pub description: &'static str,
    pub subparsers_dest: &'static str,
    pub subparsers_metavar: &'static str,
    pub os: SpecPolecenia,
    pub stop: SpecPolecenia,
    pub funkcja: &'static str,
}

pub const OS_ARGUMENTY: [SpecArgumentu; 5] = [
    SpecArgumentu {
        nazwa: "--dzien",
        metavar: Some("RRRR-MM-DD"),
        help: "dzień (domyślnie dziś, strefa tego komputera)",
        action: None,
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "--agent",
        metavar: Some("AGENT"),
        help: "tylko zadania jednego agenta (profil albo klucz sesji omp)",
        action: None,
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "--szukaj",
        metavar: Some("TEKST"),
        help: "szukaj we wszystkich dniach (bez wielkości liter i polskich znaków, każde słowo musi wystąpić, ≤ 100 \
               najnowszych)",
        action: None,
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "--pelne",
        metavar: Some("ID"),
        help: "pełny wpis: prompt i wynik",
        action: None,
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "--json",
        metavar: None,
        help: "wynik w JSON",
        action: Some("store_true"),
        nargs: None,
    },
];

pub const STOP_ARGUMENTY: [SpecArgumentu; 3] = [
    SpecArgumentu {
        nazwa: "--json",
        metavar: None,
        help: "wynik w JSON (tak woła to polecenie panel)",
        action: Some("store_true"),
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "zadanie",
        metavar: Some("ZADANIE"),
        help: "numer zadania, np. t_5b554892",
        action: None,
        nargs: None,
    },
    SpecArgumentu {
        nazwa: "powod",
        metavar: Some("POWÓD"),
        help: "powód słowami właściciela",
        action: None,
        nargs: Some("+"),
    },
];

pub const SPEC_FLOTY: SpecFloty = SpecFloty {
    nazwa: "flota",
    help: "flota: oś zadań (flota os) i odwołanie zadania (flota stop)",
    description: "`jarvo flota os`: co zlecono flocie danego dnia, kto pracuje teraz i które urządzenia są zajęte \
                  (baza zbierana przez panel).",
    subparsers_dest: "flota_polecenie",
    subparsers_metavar: "os",
    os: SpecPolecenia {
        nazwa: "os",
        help: "oś zadań floty: dzień (domyślnie dziś), szukanie albo pełny wpis",
        description: "Skrót dnia: w toku i pytania na górze, potem skończone od najnowszego. --szukaj: wpisy \
                      wszystkich dni z tekstem w zleceniu, tytule albo wyniku, od najnowszego. Każda linia kończy się \
                      id do --pelne.",
        argumenty: &OS_ARGUMENTY,
    },
    stop: SpecPolecenia {
        nazwa: "stop",
        help: "odwołanie zadania przez właściciela: archiwum i koniec wszystkich jego procesów",
        description: "Zadanie odwołane przez właściciela: zapis odwołania, komentarz i archiwum na liście zadań, \
                      potem zatrzymanie wszystkich procesów zadania (także trwającego przebiegu).",
        argumenty: &STOP_ARGUMENTY,
    },
    funkcja: "polecenie_flota",
};

/// Opis polecenia `jarvo flota` do zbudowania parsera argparse w wiązaniu.
pub fn specyfikacja_floty() -> &'static SpecFloty {
    &SPEC_FLOTY
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;

    struct ZegarStaly {
        teraz: String,
        dzien: String,
        data: String,
        godziny: Vec<(f64, String)>,
    }

    impl ZegarStaly {
        fn nowy(teraz: &str, dzien: &str, data: &str, godziny: &[(f64, &str)]) -> Self {
            ZegarStaly {
                teraz: teraz.to_string(),
                dzien: dzien.to_string(),
                data: data.to_string(),
                godziny: godziny.iter().map(|(ts, tekst)| (*ts, tekst.to_string())).collect(),
            }
        }
    }

    impl Zegar<Blad> for ZegarStaly {
        fn strftime(&mut self, format: &str, ts: Option<&Value>) -> Result<String, Blad> {
            match format {
                "%H:%M" => {
                    let wartosc = ts.and_then(Value::as_f64).unwrap_or(0.0);
                    let tekst = self
                        .godziny
                        .iter()
                        .find(|(t, _)| *t == wartosc)
                        .map(|(_, s)| s.clone())
                        .unwrap_or_else(|| panic!("brak godziny dla {wartosc}"));
                    Ok(tekst)
                }
                "%Y-%m-%d %H:%M:%S" => Ok(self.data.clone()),
                "%Y-%m-%d" => Ok(self.dzien.clone()),
                "%d.%m %H:%M" => Ok(self.teraz.clone()),
                inny => panic!("nieoczekiwany format {inny}"),
            }
        }

        fn monotonic(&mut self) -> Result<f64, Blad> {
            Ok(0.0)
        }
    }

    struct ZegarOdwolania {
        teraz: String,
        monotonic: std::vec::IntoIter<f64>,
    }

    impl ZegarOdwolania {
        fn nowy(teraz: &str, monotonic: Vec<f64>) -> Self {
            ZegarOdwolania {
                teraz: teraz.to_string(),
                monotonic: monotonic.into_iter(),
            }
        }
    }

    impl Zegar<Blad> for ZegarOdwolania {
        fn strftime(&mut self, format: &str, ts: Option<&Value>) -> Result<String, Blad> {
            match format {
                "%d.%m %H:%M" => Ok(self.teraz.clone()),
                inny => panic!("nieoczekiwany format {inny} dla {ts:?}"),
            }
        }

        fn monotonic(&mut self) -> Result<f64, Blad> {
            Ok(self.monotonic.next().unwrap_or(0.0))
        }
    }

    #[derive(Default)]
    struct WyjscieTest {
        out: Vec<String>,
        err: Vec<String>,
    }

    impl Wyjscie<Blad> for WyjscieTest {
        fn stdout(&mut self, tekst: &str) -> Result<(), Blad> {
            self.out.push(tekst.to_string());
            Ok(())
        }

        fn stderr(&mut self, tekst: &str) -> Result<(), Blad> {
            self.err.push(tekst.to_string());
            Ok(())
        }
    }

    struct ArgumentyStopTest {
        zadanie: String,
        powod: Vec<String>,
        json: bool,
    }

    impl ArgumentyStop<Blad> for ArgumentyStopTest {
        fn zadanie(&mut self) -> Result<String, Blad> {
            Ok(self.zadanie.clone())
        }

        fn powod(&mut self) -> Result<Vec<String>, Blad> {
            Ok(self.powod.clone())
        }

        fn json(&mut self) -> Result<bool, Blad> {
            Ok(self.json)
        }
    }

    struct ZaleznosciStopTest {
        karta_ok: bool,
        wynik: Value,
        wywolania: Vec<(String, String)>,
    }

    impl ZaleznosciStop<Blad> for ZaleznosciStopTest {
        fn karta_ok(&mut self, karta: &str) -> Result<bool, Blad> {
            Ok(self.karta_ok && karta.starts_with("t_"))
        }

        fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, Blad> {
            self.wywolania.push((karta.to_string(), powod.to_string()));
            Ok(self.wynik.clone())
        }
    }

    struct ZaleznosciOdwolaniaTest {
        biezace: Value,
        zapisane: Vec<(String, String)>,
        uruchomienia: Vec<(Value, Vec<String>)>,
        kody: std::vec::IntoIter<Kod>,
        zatrzymane: (Vec<String>, Vec<String>),
        srodowisko_wolane: usize,
    }

    impl ZaleznosciOdwolania<Blad> for ZaleznosciOdwolaniaTest {
        type Env = String;

        fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), Blad> {
            self.zapisane.push((karta.to_string(), powod.to_string()));
            Ok(())
        }

        fn biezace(&mut self) -> Result<Value, Blad> {
            Ok(self.biezace.clone())
        }

        fn srodowisko(&mut self) -> Result<Self::Env, Blad> {
            self.srodowisko_wolane += 1;
            Ok("env".to_string())
        }

        fn uruchom_hermes(&mut self, checkout: &Value, argumenty: &[String], _env: &Self::Env) -> Result<Kod, Blad> {
            self.uruchomienia.push((checkout.clone(), argumenty.to_vec()));
            Ok(self.kody.next().unwrap_or(Kod::Liczba(-1)))
        }

        fn zatrzymaj_karte(&mut self, _karta: &str) -> Result<(Vec<String>, Vec<String>), Blad> {
            Ok(self.zatrzymane.clone())
        }
    }

    struct ArgumentyFlotaTest {
        tryb: TrybFloty,
        pelne: Value,
        szukaj: Value,
        dzien: Value,
        agent: Value,
        json: bool,
    }

    impl ArgumentyFlota<Blad> for ArgumentyFlotaTest {
        fn tryb(&mut self) -> Result<TrybFloty, Blad> {
            Ok(self.tryb)
        }

        fn pelne(&mut self) -> Result<Value, Blad> {
            Ok(self.pelne.clone())
        }

        fn szukaj(&mut self) -> Result<Value, Blad> {
            Ok(self.szukaj.clone())
        }

        fn dzien(&mut self) -> Result<Value, Blad> {
            Ok(self.dzien.clone())
        }

        fn agent(&mut self) -> Result<Value, Blad> {
            Ok(self.agent.clone())
        }

        fn json(&mut self) -> Result<bool, Blad> {
            Ok(self.json)
        }
    }

    struct ZaleznosciFlotaTest {
        stop_kod: i64,
        wpis: Option<Value>,
        slowa: bool,
        szukaj: Value,
        dzien_ok: bool,
        lista: Value,
        kroki: Vec<String>,
        argumenty_wpisu: Vec<String>,
        argumenty_szukaj: Vec<(Value, Option<Value>)>,
        argumenty_listy: Vec<(Option<Value>, Option<Value>)>,
    }

    impl ZaleznosciFlota<Blad> for ZaleznosciFlotaTest {
        fn polecenie_stop(&mut self) -> Result<i64, Blad> {
            self.kroki.push("stop".to_string());
            Ok(self.stop_kod)
        }

        fn os_floty(&mut self) -> Result<(), Blad> {
            self.kroki.push("os_floty".to_string());
            Ok(())
        }

        fn plik_bazy(&mut self) -> Result<PathBuf, Blad> {
            self.kroki.push("plik_bazy".to_string());
            Ok(PathBuf::from("/dane/jarvo/state/os-floty.db"))
        }

        fn wpis(&mut self, _plik: &Path, id: &Value) -> Result<Option<Value>, Blad> {
            self.kroki.push("wpis".to_string());
            self.argumenty_wpisu.push(tekst_pythona(id));
            Ok(self.wpis.clone())
        }

        fn slowa_frazy(&mut self, fraza: &Value) -> Result<bool, Blad> {
            self.kroki.push("slowa_frazy".to_string());
            self.argumenty_szukaj.push((fraza.clone(), None));
            Ok(self.slowa)
        }

        fn szukaj(&mut self, _plik: &Path, _q: &Value, agent: Option<&Value>) -> Result<Value, Blad> {
            self.kroki.push("szukaj".to_string());
            if let Some((_, ostatni)) = self.argumenty_szukaj.last_mut() {
                *ostatni = agent.cloned();
            }
            Ok(self.szukaj.clone())
        }

        fn dzien_ok(&mut self, dzien: &Value) -> Result<bool, Blad> {
            self.kroki.push(format!("dzien_ok:{}", tekst_pythona(dzien)));
            Ok(self.dzien_ok)
        }

        fn lista(&mut self, _plik: &Path, dzien: Option<&Value>, agent: Option<&Value>) -> Result<Value, Blad> {
            self.kroki.push("lista".to_string());
            self.argumenty_listy.push((dzien.cloned(), agent.cloned()));
            Ok(self.lista.clone())
        }
    }

    fn zaleznosci_odwolania() -> ZaleznosciOdwolaniaTest {
        ZaleznosciOdwolaniaTest {
            biezace: json!({"hermes": "/hermes"}),
            zapisane: Vec::new(),
            uruchomienia: Vec::new(),
            kody: vec![Kod::Liczba(0), Kod::Liczba(0)].into_iter(),
            zatrzymane: (vec!["a.scope".to_string(), "b.scope".to_string()], Vec::new()),
            srodowisko_wolane: 0,
        }
    }

    #[test]
    fn plik_bazy_i_wtyczka() {
        assert_eq!(
            plik_bazy(Path::new("/dane/jarvo")),
            PathBuf::from("/dane/jarvo/state/os-floty.db")
        );
        assert_eq!(
            sciezka_wtyczki(Path::new("/repo")),
            PathBuf::from("/repo/hq/plugin/os_floty.py")
        );
    }

    #[test]
    fn trafien_odmiana_jak_w_pytest() {
        let wyniki: Vec<String> = [0, 1, 2, 5, 12, 22, 28].into_iter().map(trafien).collect();
        assert_eq!(
            wyniki,
            [
                "0 trafień",
                "1 trafienie",
                "2 trafienia",
                "5 trafień",
                "12 trafień",
                "22 trafienia",
                "28 trafień"
            ]
        );
    }

    #[test]
    fn linia_jak_w_pytest() {
        let mut zegar = ZegarStaly::nowy(
            "28.11 10:00",
            "2026-11-28",
            "2026-11-28 10:00:00",
            &[(1000.0, "10:00"), (1060.0, "10:01")],
        );
        let z = json!({
            "id": "p:p1",
            "stan": "w_toku",
            "agent": "jarvo",
            "zlecil": "JARO",
            "kanal": "panel",
            "tytul": "Znajdź 5 ofert OLX na telefonie",
            "start_at": 1000.0,
            "koniec_at": null,
            "zasoby": ["telefon:first"]
        });
        let wynik = linia(&z, &stany_domyslne(), &mut zegar).unwrap();
        assert_eq!(
            wynik,
            "10:00-      w toku    jarvo ← JARO (panel)  Znajdź 5 ofert OLX na telefonie [telefon:first]  #p:p1"
        );
        let z = json!({
            "id": "k:t2",
            "stan": "inny",
            "agent": "op",
            "zlecil": "Operator",
            "kanal": "lista",
            "tytul": "Plan",
            "zasoby": []
        });
        let wynik = linia(&z, &stany_domyslne(), &mut zegar).unwrap();
        assert_eq!(wynik, "-           inny      op ← Operator (lista)  Plan  #k:t2");
    }

    #[test]
    fn tekst_dnia_jak_w_pytest() {
        let mut zegar = ZegarStaly::nowy(
            "28.11 10:00",
            "2026-11-28",
            "2026-11-28 10:00:00",
            &[(1000.0, "10:00"), (1100.0, "10:01"), (1120.0, "10:01")],
        );
        let d = json!({
            "dzien": "2026-11-28",
            "dni": [
                "2026-11-28",
                "2026-11-27",
                "2026-11-26",
                "2026-11-25",
                "2026-11-24",
                "2026-11-23",
                "2026-11-22",
                "2026-11-21"
            ],
            "zadania": [
                {
                    "id": "p:p1",
                    "stan": "w_toku",
                    "agent": "jarvo",
                    "zlecil": "JARO",
                    "kanal": "panel",
                    "tytul": "Pierwsze",
                    "start_at": 1000.0,
                    "koniec_at": null,
                    "zasoby": []
                },
                {
                    "id": "p:p2",
                    "stan": "gotowe",
                    "agent": "op",
                    "zlecil": "JARO",
                    "kanal": "panel",
                    "tytul": "Drugie",
                    "start_at": 1100.0,
                    "koniec_at": 1120.0,
                    "zasoby": []
                }
            ]
        });
        let wynik = tekst_dnia(&d, &stany_domyslne(), &mut zegar).unwrap();
        let linie: Vec<&str> = wynik.split('\n').collect();
        assert_eq!(
            linie[0],
            "Oś floty 2026-11-28: 2 zadań (dni z wpisami: 2026-11-28, 2026-11-27, 2026-11-26, 2026-11-25, 2026-11-24, 2026-11-23, 2026-11-22, …)"
        );
        assert_eq!(linie[1], "");
        assert_eq!(linie[2], "Teraz (w toku i pytania):");
        assert!(linie[3].ends_with("Pierwsze  #p:p1"));
        assert_eq!(linie[4], "");
        assert_eq!(linie[5], "Skończone tego dnia (od najnowszego):");
        assert!(linie[6].ends_with("Drugie  #p:p2"));
        assert_eq!(linie[7], "");
        assert_eq!(linie[8], "Pełny wpis: jarvo flota os --pelne <id>");

        let puste = json!({"dzien": "2026-11-28", "dni": [], "zadania": []});
        let wynik = tekst_dnia(&puste, &stany_domyslne(), &mut zegar).unwrap();
        assert_eq!(
            wynik,
            "Oś floty 2026-11-28: 0 zadań\n(brak wpisów; oś zbiera panel, gdy działa: jarvo up)\n\nPełny wpis: jarvo flota os --pelne <id>"
        );
    }

    #[test]
    fn tekst_szukania_jak_w_pytest() {
        let mut zegar = ZegarStaly::nowy(
            "28.11 10:00",
            "2026-11-26",
            "2026-11-26 09:00:00",
            &[(1000.0, "10:00"), (1060.0, "10:01")],
        );
        let d = json!({
            "q": "ZOLW",
            "trafien": 3,
            "zadania": [
                {
                    "id": "t:z1",
                    "stan": "gotowe",
                    "agent": "jarvo",
                    "zlecil": "JARO",
                    "kanal": "telegram",
                    "tytul": "Zadanie na rano",
                    "start_at": 1000.0,
                    "koniec_at": null,
                    "zasoby": [],
                    "trafienie": {"pole": "prompt", "tekst": "…kup żółwia w sklepie…"}
                },
                {
                    "id": "t:z2",
                    "stan": "gotowe",
                    "agent": "op",
                    "zlecil": "JARO",
                    "kanal": "telegram",
                    "tytul": "ŻÓŁW w ogrodzie",
                    "start_at": null,
                    "koniec_at": 1060.0,
                    "zasoby": [],
                    "trafienie": null
                }
            ]
        });
        let wynik = tekst_szukania(&d, &stany_domyslne(), &mut zegar).unwrap();
        let linie: Vec<&str> = wynik.split('\n').collect();
        assert_eq!(
            linie[0],
            "Oś floty, szukanie „ZOLW”: 3 trafienia (pokazane 2 najnowszych)"
        );
        assert!(linie[1].starts_with("2026-11-26 ") && linie[1].ends_with("#t:z1"));
        assert_eq!(linie[2], "           prompt: …kup żółwia w sklepie…");
        assert!(linie[3].starts_with("2026-11-26 ") && linie[3].ends_with("#t:z2"));
        assert_eq!(linie[4], "");
        assert_eq!(linie[5], "Pełny wpis: jarvo flota os --pelne <id>");

        let puste = json!({"q": "x", "trafien": 0, "zadania": []});
        assert_eq!(
            tekst_szukania(&puste, &stany_domyslne(), &mut zegar).unwrap(),
            "Oś floty, szukanie „x”: 0 trafień"
        );
    }

    #[test]
    fn tekst_wpisu_jak_w_pytest() {
        let mut zegar = ZegarStaly::nowy("28.11 10:00", "2026-11-28", "2026-11-28 10:00:00", &[]);
        let z = json!({
            "id": "p:p1",
            "tytul": "Znajdź 5 ofert OLX na telefonie",
            "rodzaj": "panel",
            "agent": "jarvo",
            "zlecil": "JARO",
            "kanal": "panel",
            "stan": "w_toku",
            "start_at": 1000.0,
            "koniec_at": null,
            "wywolania": 0,
            "zasoby": ["telefon:first"],
            "rodzic": "p:p0",
            "watek_id": "w1",
            "prompt": "Znajdź 5 ofert OLX na telefonie\nszczegóły niżej",
            "wynik_pelny": "",
            "wynik": "Oferty w tabeli"
        });
        let wynik = tekst_wpisu(&z, &stany_domyslne(), &mut zegar).unwrap();
        let oczekiwane = [
            "p:p1  Znajdź 5 ofert OLX na telefonie",
            "rodzaj panel · agent jarvo · zlecił JARO · kanał panel · stan w toku",
            "start 2026-11-28 10:00:00 · koniec - · wywołania 0",
            "zasoby: telefon:first",
            "rodzic p:p0 · wątek w1",
            "",
            "Prompt:",
            "Znajdź 5 ofert OLX na telefonie\nszczegóły niżej",
            "",
            "Wynik:",
            "Oferty w tabeli",
        ]
        .join("\n");
        assert_eq!(wynik, oczekiwane);

        let pusty = json!({
            "id": "x:1",
            "tytul": "Pusty",
            "rodzaj": "panel",
            "agent": "a",
            "zlecil": "b",
            "kanal": "panel",
            "stan": "nieznany",
            "prompt": "",
            "wynik": ""
        });
        let wynik = tekst_wpisu(&pusty, &stany_domyslne(), &mut zegar).unwrap();
        assert!(wynik.contains("stan nieznany"));
        assert!(wynik.contains("start - · koniec -"));
        assert!(!wynik.contains("wywołania"));
        assert!(wynik.ends_with("Prompt:\n(brak)\n\nWynik:\n(brak)"));
    }

    #[test]
    fn polecenie_stop_jak_w_pytest() {
        let wynik = json!({
            "zadanie": "t_5b554892",
            "lista": "zarchiwizowane na liście zadań",
            "lista_ok": true,
            "zatrzymane": ["a.scope", "b.scope"],
            "zywe": ["a.scope"],
            "czas_s": 1.2,
            "kod": 1
        });
        let mut argumenty = ArgumentyStopTest {
            zadanie: " t_5b554892 ".to_string(),
            powod: vec!["bo".to_string(), "tak".to_string()],
            json: true,
        };
        let mut zaleznosci = ZaleznosciStopTest {
            karta_ok: true,
            wynik: wynik.clone(),
            wywolania: Vec::new(),
        };
        let mut wyjscie = WyjscieTest::default();
        let kod = polecenie_stop(&mut argumenty, &mut zaleznosci, &mut wyjscie).unwrap();
        assert_eq!(kod, 1);
        assert_eq!(
            zaleznosci.wywolania,
            vec![("t_5b554892".to_string(), "bo tak".to_string())]
        );
        assert_eq!(wyjscie.out, vec![json_dumps(&wynik, None)]);
        assert!(wyjscie.err.is_empty());

        argumenty.json = false;
        let mut wyjscie = WyjscieTest::default();
        let kod = polecenie_stop(&mut argumenty, &mut zaleznosci, &mut wyjscie).unwrap();
        assert_eq!(kod, 1);
        assert_eq!(
            wyjscie.out,
            vec![
                "Zadanie t_5b554892 odwołane przez właściciela: zarchiwizowane na liście zadań; zatrzymane \
                 przebiegi: 2, żywe procesy zadania: a.scope (1.2 s)."
                    .to_string()
            ]
        );

        let mut argumenty = ArgumentyStopTest {
            zadanie: "zadanie".to_string(),
            powod: vec!["powód".to_string()],
            json: true,
        };
        let mut zaleznosci = ZaleznosciStopTest {
            karta_ok: true,
            wynik: wynik.clone(),
            wywolania: Vec::new(),
        };
        let mut wyjscie = WyjscieTest::default();
        let kod = polecenie_stop(&mut argumenty, &mut zaleznosci, &mut wyjscie).unwrap();
        assert_eq!(kod, 2);
        assert!(zaleznosci.wywolania.is_empty());
        assert_eq!(
            wyjscie.err,
            vec!["Użycie: jarvo flota stop <numer zadania t_…> <powód słowami właściciela>".to_string()]
        );
    }

    #[test]
    fn odwolaj_jak_w_pytest() {
        let mut zaleznosci = zaleznosci_odwolania();
        let mut zegar = ZegarOdwolania::nowy("28.11 10:00", vec![100.0, 101.2]);
        let wynik = odwolaj("t_5b554892", "Nie ponawiaj zakupu", &mut zaleznosci, &mut zegar).unwrap();
        assert_eq!(
            wynik,
            json!({
                "zadanie": "t_5b554892",
                "lista": "zarchiwizowane na liście zadań",
                "lista_ok": true,
                "zatrzymane": ["a.scope", "b.scope"],
                "zywe": [],
                "czas_s": 1.2,
                "kod": 0
            })
        );
        assert_eq!(
            zaleznosci.zapisane,
            vec![("t_5b554892".to_string(), "Nie ponawiaj zakupu".to_string())]
        );
        assert_eq!(zaleznosci.uruchomienia.len(), 2);
        assert_eq!(zaleznosci.uruchomienia[0].0, json!("/hermes"));
        assert_eq!(
            zaleznosci.uruchomienia[0].1,
            vec![
                "kanban".to_string(),
                "comment".to_string(),
                "--author".to_string(),
                "wlasciciel".to_string(),
                "t_5b554892".to_string(),
                "Odwołane przez właściciela (28.11 10:00): Nie ponawiaj zakupu. Zadania nie wznawiamy ani nie \
                 zakładamy od nowa bez jego nowego polecenia."
                    .to_string()
            ]
        );
        assert_eq!(
            zaleznosci.uruchomienia[1].1,
            vec!["kanban".to_string(), "archive".to_string(), "t_5b554892".to_string()]
        );
        assert_eq!(zaleznosci.srodowisko_wolane, 1);

        let mut zaleznosci = zaleznosci_odwolania();
        zaleznosci.kody = vec![Kod::Liczba(2), Kod::Liczba(2)].into_iter();
        zaleznosci.zatrzymane = (vec!["a.scope".to_string()], vec!["a.scope".to_string()]);
        let mut zegar = ZegarOdwolania::nowy("28.11 10:00", vec![10.0, 10.04]);
        let wynik = odwolaj("t_5b554892", "powód", &mut zaleznosci, &mut zegar).unwrap();
        assert_eq!(wynik["lista"], "lista zadań: kod 2 (sprawdź numer zadania)");
        assert_eq!(wynik["lista_ok"], json!(false));
        assert_eq!(wynik["kod"], json!(1));
        assert_eq!(wynik["czas_s"], json!(0.0));

        let mut zaleznosci = ZaleznosciOdwolaniaTest {
            biezace: json!({}),
            zapisane: Vec::new(),
            uruchomienia: Vec::new(),
            kody: Vec::new().into_iter(),
            zatrzymane: (Vec::new(), Vec::new()),
            srodowisko_wolane: 0,
        };
        let mut zegar = ZegarOdwolania::nowy("28.11 10:00", vec![5.0, 5.0]);
        let wynik = odwolaj("t_5b554892", "powód", &mut zaleznosci, &mut zegar).unwrap();
        assert_eq!(
            wynik,
            json!({
                "zadanie": "t_5b554892",
                "lista": "brak Hermesa",
                "lista_ok": null,
                "zatrzymane": [],
                "zywe": [],
                "czas_s": 0.0,
                "kod": 0
            })
        );
        assert!(zaleznosci.uruchomienia.is_empty());
        assert_eq!(zaleznosci.srodowisko_wolane, 0);
    }

    #[test]
    fn polecenie_flota_jak_w_pytest() {
        let zaleznosci = || ZaleznosciFlotaTest {
            stop_kod: 7,
            wpis: Some(json!({
                "id": "p:p1",
                "tytul": "Tytuł",
                "rodzaj": "panel",
                "agent": "jarvo",
                "zlecil": "JARO",
                "kanal": "panel",
                "stan": "w_toku"
            })),
            slowa: true,
            szukaj: json!({"q": "zolw", "trafien": 1, "zadania": []}),
            dzien_ok: true,
            lista: json!({"dzien": "2026-11-28", "dni": [], "zadania": []}),
            kroki: Vec::new(),
            argumenty_wpisu: Vec::new(),
            argumenty_szukaj: Vec::new(),
            argumenty_listy: Vec::new(),
        };
        let argumenty = |tryb, pelne, szukaj, dzien, agent, json| ArgumentyFlotaTest {
            tryb,
            pelne,
            szukaj,
            dzien,
            agent,
            json,
        };
        let mut zegar = ZegarStaly::nowy("28.11 10:00", "2026-11-28", "2026-11-28 10:00:00", &[]);

        let mut a = argumenty(
            TrybFloty::Inny,
            json!(null),
            json!(null),
            json!(null),
            json!(null),
            false,
        );
        let mut z = zaleznosci();
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            2
        );
        assert_eq!(w.out, vec![UZYCIE_FLOTA.to_string()]);
        assert!(z.kroki.is_empty());

        let mut a = argumenty(
            TrybFloty::Stop,
            json!(null),
            json!(null),
            json!(null),
            json!(null),
            false,
        );
        let mut z = zaleznosci();
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            7
        );
        assert_eq!(z.kroki, vec!["stop".to_string()]);

        let mut a = argumenty(
            TrybFloty::Os,
            json!("p:p1"),
            json!(null),
            json!(null),
            json!(null),
            false,
        );
        let mut z = zaleznosci();
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            0
        );
        assert_eq!(z.kroki.first().map(String::as_str), Some("os_floty"));
        assert_eq!(z.kroki.get(1).map(String::as_str), Some("plik_bazy"));
        assert_eq!(z.kroki[2], "wpis".to_string());
        assert_eq!(z.argumenty_wpisu, vec!["p:p1".to_string()]);
        assert!(w.out[0].starts_with("p:p1  Tytuł\nrodzaj "));

        let mut a = argumenty(
            TrybFloty::Os,
            json!("p:nie-ma"),
            json!(null),
            json!(null),
            json!(null),
            false,
        );
        let mut z = zaleznosci();
        z.wpis = None;
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            1
        );
        assert_eq!(w.err, vec!["Nie ma zadania p:nie-ma na osi floty.".to_string()]);

        let mut a = argumenty(TrybFloty::Os, json!(null), json!("  "), json!(null), json!(null), false);
        let mut z = zaleznosci();
        z.slowa = false;
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            2
        );
        assert_eq!(w.err, vec!["Podaj tekst do szukania.".to_string()]);

        let mut a = argumenty(
            TrybFloty::Os,
            json!(null),
            json!("zolw"),
            json!(null),
            json!("op"),
            true,
        );
        let mut z = zaleznosci();
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            0
        );
        assert_eq!(z.argumenty_szukaj, vec![(json!("zolw"), Some(json!("op")))]);
        assert_eq!(
            w.out,
            vec![json_dumps(&json!({"q": "zolw", "trafien": 1, "zadania": []}), Some(1))]
        );

        let mut a = argumenty(
            TrybFloty::Os,
            json!(null),
            json!(null),
            json!("28.11.2026"),
            json!(null),
            false,
        );
        let mut z = zaleznosci();
        z.dzien_ok = false;
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            2
        );
        assert_eq!(w.err, vec!["Dzień podaj jako RRRR-MM-DD.".to_string()]);

        let mut a = argumenty(
            TrybFloty::Os,
            json!(null),
            json!(null),
            json!("2026-11-28"),
            json!(""),
            false,
        );
        let mut z = zaleznosci();
        let mut w = WyjscieTest::default();
        assert_eq!(
            polecenie_flota(&mut a, &mut z, &mut w, &mut zegar, &stany_domyslne()).unwrap(),
            0
        );
        assert_eq!(z.argumenty_listy, vec![(Some(json!("2026-11-28")), None)]);
        assert!(w.out[0].starts_with("Oś floty 2026-11-28: 0 zadań"));
    }

    #[test]
    fn dodaj_polecenia_specyfikacja_jak_w_pytest() {
        let spec = specyfikacja_floty();
        assert_eq!(spec.nazwa, "flota");
        assert_eq!(spec.help, "flota: oś zadań (flota os) i odwołanie zadania (flota stop)");
        assert_eq!(
            spec.description,
            "`jarvo flota os`: co zlecono flocie danego dnia, kto pracuje teraz i które urządzenia są zajęte (baza zbierana przez panel)."
        );
        assert_eq!(spec.subparsers_dest, "flota_polecenie");
        assert_eq!(spec.subparsers_metavar, "os");
        assert_eq!(spec.os.nazwa, "os");
        assert_eq!(spec.os.argumenty.len(), 5);
        assert_eq!(spec.os.argumenty[0].nazwa, "--dzien");
        assert_eq!(spec.os.argumenty[2].nazwa, "--szukaj");
        assert_eq!(spec.os.argumenty[4].action, Some("store_true"));
        assert_eq!(spec.stop.nazwa, "stop");
        assert_eq!(spec.stop.argumenty.len(), 3);
        assert_eq!(spec.stop.argumenty[2].nargs, Some("+"));
        assert_eq!(spec.funkcja, "polecenie_flota");
    }
}
