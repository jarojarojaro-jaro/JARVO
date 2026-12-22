//! Przegląd tygodnia jako strona HTML (profiles/jarvo/scripts/raport_strona.py).
//!
//! Logika bez Pythona: z danych `fleet_report.py --mode weekly` (jakość, liczby floty, prosty polski) składa jedną
//! stronę HTML z kaflami, paskami jakości i tokenów na agenta oraz listami kart. Zapis do
//! `<dane>/jarvo/workspaces/jarvo/raporty/tydzien-RRRR-MM-DD.html` i link z `scripts/jarvo_link.py`.
//! Domyślne katalogi pochodzą z sąsiada `_sciezki` (`crate::profiles__sciezki`), a ścieżkę modułu skryptu
//! przekazuje jawnie wiązanie PyO3 (`__file__` re-eksportu).

use std::cmp::Ordering;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::profiles__sciezki;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::{limit_czasu, proces};

/// Nagłówek CSP strony (bez skryptów i sieci).
pub const CSP: &str = "default-src 'none'; style-src 'unsafe-inline'; img-src data:";

/// Opis modułu z `profiles/jarvo/scripts/raport_strona.py` (treść pomocy CLI).
pub const OPIS_CLI: &str = r#"Przegląd tygodnia jako strona (pomysł Karpathy'ego: liczby łatwiej zrozumieć z obrazu niż ze ściany tekstu).

Bez modelu (0 tokenów): z danych `fleet_report.py --mode weekly` (jakość, liczby floty, prosty polski) składa jedną
stronę HTML z kaflami, paskami jakości i tokenów na agenta oraz listami kart. Zapis do
`<dane>/jarvo/workspaces/jarvo/raporty/tydzien-RRRR-MM-DD.html` (podgląd w Jarvo HQ) i link na 7 dni z `jarvo_link.py`
(np. na telefonie). Strona statyczna: CSP bez skryptów i sieci, tytuły kart escapowane (to dane od agentów).

    python3 raport_strona.py --fixture dane.json [--out strona.html]   # podgląd z zapisanych danych"#;

/// Błąd operacji modułu: błąd rdzenia albo przerwanie sygnałem Pythona.
#[derive(Debug)]
pub enum BladStrony {
    Rdzen(Blad),
    Przerwanie(io::Error),
}

impl From<Blad> for BladStrony {
    fn from(blad: Blad) -> Self {
        BladStrony::Rdzen(blad)
    }
}

/// Wynik `main`: treść na stdout/stderr i kod wyjścia albo wyjście argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    /// Zakończone: tekst na stdout i stderr oraz kod wyjścia.
    Wynik { kod: i32, stdout: String, stderr: String },
    /// Pomoc argparse na stdout i `SystemExit(0)`.
    Pomoc(String),
    /// Błąd argumentów argparse na stderr i `SystemExit(2)`.
    BladArgumentow(String),
}

static PUSTY_OBIEKT: LazyLock<Value> = LazyLock::new(|| Value::Object(Map::new()));

fn pusty() -> &'static Value {
    &PUSTY_OBIEKT
}

fn jako_slownik<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn get<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    Ok(jako_slownik(v, "get")?.get(klucz))
}

fn get_or<'a>(v: &'a Value, klucz: &str, domyslna: &'a Value) -> Result<&'a Value, Blad> {
    Ok(get(v, klucz)?.unwrap_or(domyslna))
}

fn element<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    get(v, klucz)?.ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))
}

fn prawdziwa_get<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    Ok(get(v, klucz)?.filter(|x| prawdziwa(x)))
}

fn lub_pusty<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    Ok(match prawdziwa_get(v, klucz)? {
        Some(x) => x,
        None => pusty(),
    })
}

fn liczba(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba poza zakresem float")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object cannot be interpreted as a number", typ_pythona(inne)),
        )),
    }
}

fn liczba_opcjonalna(v: Option<&Value>) -> Result<Option<f64>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(x) => Ok(Some(liczba(x)?)),
    }
}

fn dlugosc(v: &Value) -> Result<usize, Blad> {
    match v {
        Value::String(s) => Ok(s.chars().count()),
        Value::Array(a) => Ok(a.len()),
        Value::Object(o) => Ok(o.len()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("object of type '{}' has no len()", typ_pythona(inne)),
        )),
    }
}

fn dlugosc_prawdziwa(v: Option<&Value>) -> Result<usize, Blad> {
    match v {
        Some(x) if prawdziwa(x) => dlugosc(x),
        _ => Ok(0),
    }
}

fn e_str(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            '&' => wynik.push_str("&amp;"),
            '<' => wynik.push_str("&lt;"),
            '>' => wynik.push_str("&gt;"),
            '"' => wynik.push_str("&quot;"),
            '\'' => wynik.push_str("&#x27;"),
            _ => wynik.push(z),
        }
    }
    wynik
}

fn e_wartosc(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) => e_str(&tekst_pythona(x)),
    }
}

fn tys(n: f64) -> String {
    let n = if n == 0.0 { 0.0 } else { n };
    if n >= 1_000_000.0 {
        format!("{:.1} mln", n / 1_000_000.0).replace('.', ",")
    } else if n >= 1_000.0 {
        format!("{:.0} tys.", n / 1_000.0)
    } else {
        (n.trunc() as i64).to_string()
    }
}

fn kolor(p: Option<f64>) -> &'static str {
    match p {
        None => "var(--szary)",
        Some(p) if p >= 80.0 => "var(--dobry)",
        Some(p) if p >= 60.0 => "var(--uwaga)",
        Some(_) => "var(--zly)",
    }
}

fn kafel(etykieta: &str, wartosc: &str, opis: &str, kolor: &str) -> String {
    let styl = if kolor.is_empty() {
        String::new()
    } else {
        format!(" style=\"color:{kolor}\"")
    };
    format!(
        "<div class=\"kafel\"><span>{}</span><b{styl}>{}</b><small>{}</small></div>",
        e_str(etykieta),
        e_str(wartosc),
        e_str(opis)
    )
}

fn pasek(etykieta: &str, ulamek: f64, tekst: &str, kolor: &str) -> String {
    let szer = ulamek.clamp(0.0, 1.0) * 100.0;
    format!(
        "<div class=\"pasek\"><span class=\"et\">{}</span><span class=\"tor\"><i style=\"width:{szer:.1}%;background:{kolor}\"></i></span><span class=\"wart\">{}</span></div>",
        e_str(etykieta),
        e_str(tekst)
    )
}

fn lista(karty: &[Value], pusto: &str, z_powodem: bool, limit: usize) -> Result<String, Blad> {
    if karty.is_empty() {
        return Ok(format!("<p class=\"pusto\">{}</p>", e_str(pusto)));
    }
    let mut li = String::new();
    for k in karty.iter().take(limit) {
        let tytul = match get(k, "title")? {
            Some(v) if prawdziwa(v) => e_wartosc(Some(v)),
            _ => e_wartosc(get(k, "id")?),
        };
        let assignee = match get(k, "assignee")? {
            Some(v) if prawdziwa(v) => e_wartosc(Some(v)),
            _ => String::new(),
        };
        li.push_str(&format!("<li><b>{tytul}</b> <span>{assignee}"));
        if z_powodem {
            let reason = match get(k, "reason")? {
                Some(v) if prawdziwa(v) => e_wartosc(Some(v)),
                _ => e_str("bez powodu"),
            };
            li.push_str(&format!(" · {reason}"));
        }
        li.push_str("</span></li>");
    }
    let reszta = if karty.len() > limit {
        format!("<p class=\"pusto\">… i {} więcej</p>", karty.len() - limit)
    } else {
        String::new()
    };
    Ok(format!("<ul>{li}</ul>{reszta}"))
}

fn lista_prawdziwa<'a>(dane: &'a Value, klucz: &str) -> Result<&'a [Value], Blad> {
    match get(dane, klucz)? {
        Some(Value::Array(a)) => Ok(a),
        Some(v) if prawdziwa(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(v)),
        )),
        _ => Ok(&[]),
    }
}

enum LiczbaSumy {
    Calkowita(i128),
    Zmiennoprzecinkowa(f64),
}

impl LiczbaSumy {
    fn dodaj(&mut self, v: &Value) -> Result<(), Blad> {
        match v {
            Value::Bool(b) => {
                self.dodaj_calkowita(if *b { 1 } else { 0 });
                Ok(())
            }
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    self.dodaj_calkowita(i128::from(i));
                } else if let Some(u) = n.as_u64() {
                    self.dodaj_calkowita(i128::from(u));
                } else if let Some(f) = n.as_f64() {
                    self.dodaj_zmiennoprzecinkowa(f);
                }
                Ok(())
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("unsupported operand type(s) for +: 'int' and '{}'", typ_pythona(inne)),
            )),
        }
    }

    fn dodaj_calkowita(&mut self, i: i128) {
        match self {
            LiczbaSumy::Calkowita(suma) => *suma += i,
            LiczbaSumy::Zmiennoprzecinkowa(suma) => *suma += i as f64,
        }
    }

    fn dodaj_zmiennoprzecinkowa(&mut self, x: f64) {
        match self {
            LiczbaSumy::Calkowita(suma) => {
                let wartosc = *suma as f64 + x;
                *self = LiczbaSumy::Zmiennoprzecinkowa(wartosc);
            }
            LiczbaSumy::Zmiennoprzecinkowa(suma) => *suma += x,
        }
    }

    fn tekst(&self) -> String {
        match self {
            LiczbaSumy::Calkowita(i) => i.to_string(),
            LiczbaSumy::Zmiennoprzecinkowa(f) => repr_float(*f),
        }
    }

    fn prawda(&self) -> bool {
        match self {
            LiczbaSumy::Calkowita(i) => *i != 0,
            LiczbaSumy::Zmiennoprzecinkowa(f) => *f != 0.0,
        }
    }
}

fn suma_eskalacji(esk: &Value) -> Result<String, Blad> {
    let mapa = jako_slownik(esk, "values")?;
    let mut suma: i128 = 0;
    for v in mapa.values() {
        match v {
            Value::Bool(b) => suma += if *b { 1 } else { 0 },
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    suma += i128::from(i);
                } else if let Some(u) = n.as_u64() {
                    suma += i128::from(u);
                }
            }
            _ => {}
        }
    }
    Ok(suma.to_string())
}

fn tokeny_suma(tok: &Value) -> Result<Vec<(String, f64)>, Blad> {
    let mapa = jako_slownik(tok, "items")?;
    let mut wynik = Vec::with_capacity(mapa.len());
    for (agent, t) in mapa {
        let pola = jako_slownik(t, "items")?;
        let mut suma = 0.0f64;
        for (klucz, v) in pola {
            if klucz == "sesje" {
                continue;
            }
            match v {
                Value::Bool(b) => suma += if *b { 1.0 } else { 0.0 },
                Value::Number(n) => {
                    if let Some(f) = n.as_f64() {
                        suma += f;
                    }
                }
                _ => {}
            }
        }
        wynik.push((agent.clone(), suma));
    }
    Ok(wynik)
}

fn paski_jakosci(jak: &Value) -> Result<String, Blad> {
    let mapa = jako_slownik(jak, "items")?;
    let mut wpisy: Vec<(&String, &Value, f64)> = Vec::with_capacity(mapa.len());
    for (agent, s) in mapa {
        let pola = jako_slownik(s, "get")?;
        let done_sort = match pola.get("done") {
            Some(v) => liczba(v)?,
            None => 0.0,
        };
        wpisy.push((agent, s, done_sort));
    }
    wpisy.sort_by(|x, y| y.2.partial_cmp(&x.2).unwrap_or(Ordering::Equal));
    let mut wynik = String::new();
    for (agent, s, _) in wpisy {
        let pola = jako_slownik(s, "get")?;
        let (ulamek, procent) = match pola.get("done") {
            Some(done) if prawdziwa(done) => {
                let first_pass = liczba(element(s, "first_pass")?)?;
                let done_liczba = liczba(done)?;
                let ulamek = first_pass / done_liczba;
                (ulamek, Some((100.0 * first_pass / done_liczba).round_ties_even()))
            }
            _ => (0.0, None),
        };
        let first_pass_tekst = match pola.get("first_pass") {
            Some(v) => tekst_pythona(v),
            None => "0".to_owned(),
        };
        let done_tekst = match pola.get("done") {
            Some(v) => tekst_pythona(v),
            None => "0".to_owned(),
        };
        let mut opis = format!("{first_pass_tekst}/{done_tekst}");
        if let Some(changes) = pola.get("changes_requested")
            && prawdziwa(changes)
        {
            opis.push_str(&format!(" · poprawek {}", tekst_pythona(changes)));
        }
        let nazwa = agent.strip_prefix("jarvo-").unwrap_or(agent.as_str());
        wynik.push_str(&pasek(nazwa, ulamek, &opis, kolor(procent)));
    }
    Ok(wynik)
}

fn paski_tokenow(tok_suma: &[(String, f64)]) -> String {
    if tok_suma.is_empty() {
        return "<p class=\"pusto\">Brak danych o tokenach.</p>".to_owned();
    }
    let mut top = tok_suma[0].1;
    for (_, v) in &tok_suma[1..] {
        if *v > top {
            top = *v;
        }
    }
    if top == 0.0 {
        top = 1.0;
    }
    let mut posortowane: Vec<&(String, f64)> = tok_suma.iter().collect();
    posortowane.sort_by(|a, b| b.1.partial_cmp(&a.1).unwrap_or(Ordering::Equal));
    let mut wynik = String::new();
    for (agent, v) in posortowane {
        let nazwa = agent.strip_prefix("jarvo-").unwrap_or(agent.as_str());
        wynik.push_str(&pasek(nazwa, *v / top, &tys(*v), "var(--akcent)"));
    }
    wynik
}

fn iteruj_str(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Array(a) => Ok(a.iter().map(tekst_pythona).collect()),
        Value::Object(o) => Ok(o.keys().cloned().collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn iteruj_stringi(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Array(a) => {
            let mut wynik = Vec::with_capacity(a.len());
            for (i, x) in a.iter().enumerate() {
                match x {
                    Value::String(s) => wynik.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("sequence item {i}: expected str instance, {} found", typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(wynik)
        }
        Value::Object(o) => Ok(o.keys().cloned().collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn uwagi_html(aw: &Value, cis: &Value, pp: &Value) -> Result<String, Blad> {
    let mut uwagi: Vec<String> = Vec::new();
    if prawdziwa(aw) {
        let mapa = jako_slownik(aw, "items")?;
        let czesci: Vec<String> = mapa.iter().map(|(k, v)| format!("{k} {}", tekst_pythona(v))).collect();
        uwagi.push(format!("Awarie pracownika: {}", czesci.join(", ")));
    }
    if let Some(v) = prawdziwa_get(cis, "bez_sygnalu")? {
        uwagi.push(format!("Bez sygnału życia: {}", iteruj_str(v)?.join(", ")));
    }
    if let Some(v) = prawdziwa_get(cis, "blokady_bez_powodu")? {
        uwagi.push(format!("Blokady bez powodu: {}", iteruj_str(v)?.join(", ")));
    }
    if let Some(v) = prawdziwa_get(pp, "najczestsze")? {
        uwagi.push(format!("Styl, najczęściej: {}", iteruj_stringi(v)?.join(", ")));
    }
    let mut wynik = String::new();
    for u in uwagi {
        wynik.push_str(&format!("<li>{}</li>", e_str(&u)));
    }
    Ok(wynik)
}

/// HTML przeglądu tygodnia z danych fleet_report (klucze: finished, blocked, in_flight, quality, liczby, prosty_polski).
pub fn strona(dane: &Value, od: &str, do_: &str) -> Result<String, Blad> {
    let lz = lub_pusty(dane, "liczby")?;
    let jak = match prawdziwa_get(lz, "jakosc")? {
        Some(v) => v,
        None => match prawdziwa_get(dane, "quality")? {
            Some(v) => v,
            None => pusty(),
        },
    };
    let z1 = lub_pusty(lz, "za_1_razem")?;
    let esk = lub_pusty(lz, "eskalacje")?;
    let aw = lub_pusty(lz, "awarie")?;
    let cis = lub_pusty(lz, "cisza")?;
    let tok = lub_pusty(lz, "tokeny")?;
    let pp = lub_pusty(dane, "prosty_polski")?;
    let tok_suma = tokeny_suma(tok)?;
    let cisza_n = dlugosc_prawdziwa(get(cis, "bez_sygnalu")?)? + dlugosc_prawdziwa(get(cis, "blokady_bez_powodu")?)?;
    let zero = Value::from(0);
    let finished_len = dlugosc_prawdziwa(get(dane, "finished")?)?;
    let blocked = get(dane, "blocked")?;
    let blocked_prawda = blocked.is_some_and(prawdziwa);
    let blocked_len = dlugosc_prawdziwa(blocked)?;
    let z1_procent = get(z1, "procent")?;
    let z1_procent_wartosc = match z1_procent {
        Some(v) if !v.is_null() => format!("{}%", tekst_pythona(v)),
        _ => "–".to_owned(),
    };
    let z1_procent_liczba = liczba_opcjonalna(z1_procent)?;
    let przyjete = get_or(z1, "przyjete", &zero)?;
    let zrobione = get_or(z1, "zrobione", &zero)?;
    let za1_opis = format!("{}/{} bez poprawek", tekst_pythona(przyjete), tekst_pythona(zrobione));
    let eskalacje = suma_eskalacji(esk)?;
    let mut awarie = LiczbaSumy::Calkowita(0);
    for v in jako_slownik(aw, "values")?.values() {
        awarie.dodaj(v)?;
    }
    awarie.dodaj_calkowita(cisza_n as i128);
    let awarie_tekst = awarie.tekst();
    let awarie_prawda = awarie.prawda();
    let tokeny_razem: f64 = tok_suma.iter().map(|(_, v)| *v).sum();
    let tokeny_kafel = tys(tokeny_razem);
    let pp_wartosc = match get(pp, "wiadomosci")? {
        Some(wiadomosci) if prawdziwa(wiadomosci) => {
            let w_normie = get_or(pp, "w_normie", &zero)?;
            format!("{}/{}", tekst_pythona(w_normie), tekst_pythona(wiadomosci))
        }
        _ => "–".to_owned(),
    };
    let kafle = [
        kafel("Zrobione", &finished_len.to_string(), "kart w 7 dni", ""),
        kafel("Za 1. razem", &z1_procent_wartosc, &za1_opis, kolor(z1_procent_liczba)),
        kafel(
            "Stoi",
            &blocked_len.to_string(),
            "czeka na decyzję albo dane",
            if blocked_prawda { "var(--zly)" } else { "" },
        ),
        kafel("Eskalacje", &eskalacje, "pytania, poza zakresem, porzucone", ""),
        kafel(
            "Awarie i cisza",
            &awarie_tekst,
            "praca, która mogła przepaść",
            if awarie_prawda { "var(--zly)" } else { "" },
        ),
        kafel("Tokeny", &tokeny_kafel, "wszyscy agenci", ""),
        kafel("Prosty polski", &pp_wartosc, "wiadomości do Ciebie w normie", ""),
    ]
    .concat();
    let jakosc = {
        let paski = paski_jakosci(jak)?;
        if paski.is_empty() {
            "<p class=\"pusto\">Brak zakończonych kart.</p>".to_owned()
        } else {
            paski
        }
    };
    let tokeny = paski_tokenow(&tok_suma);
    let uwagi = uwagi_html(aw, cis, pp)?;
    let finished = lista_prawdziwa(dane, "finished")?;
    let blocked_karty = lista_prawdziwa(dane, "blocked")?;
    let in_flight = lista_prawdziwa(dane, "in_flight")?;
    let finished_html = lista(finished, "Nic w tym tygodniu.", false, 12)?;
    let blocked_html = lista(blocked_karty, "Nic nie stoi.", true, 12)?;
    let in_flight_html = lista(in_flight, "Nic w toku.", false, 12)?;
    let teraz = format_data_godzina(&czas_lokalny(teraz_epoch()));

    let mut html = String::with_capacity(8192);
    html.push_str("<!doctype html><html lang=\"pl\"><head><meta charset=\"utf-8\">\n");
    html.push_str(&format!(
        "<meta http-equiv=\"Content-Security-Policy\" content=\"{CSP}\">\n"
    ));
    html.push_str(&format!(
        "<meta name=\"viewport\" content=\"width=device-width,initial-scale=1\"><title>Tydzień floty {}</title>\n",
        e_str(do_)
    ));
    html.push_str("<style>\n");
    html.push_str(":root{--tlo:#F6F5F0;--karta:#fff;--tusz:#1B1D22;--szary:#6B7280;--linia:#E5E4DD;--akcent:#D4213D;--dobry:#1F8A4C;--uwaga:#B7791F;--zly:#C0271C}\n");
    html.push_str("@media (prefers-color-scheme:dark){:root{--tlo:#15171C;--karta:#1E2128;--tusz:#F2F1E8;--szary:#9AA0AA;--linia:#2C3039;--dobry:#3DD68C;--uwaga:#F5B83D;--zly:#FF6B5E}}\n");
    html.push_str("*{box-sizing:border-box}body{margin:0;background:var(--tlo);color:var(--tusz);font:16px/1.5 Inter,\"Segoe UI\",system-ui,sans-serif}\n");
    html.push_str("main{max-width:960px;margin:0 auto;padding:24px 16px 48px}h1{margin:0;font-size:28px}h2{font-size:18px;margin:0 0 12px}\n");
    html.push_str(".pod{color:var(--szary);margin:4px 0 20px}section{background:var(--karta);border:1px solid var(--linia);border-radius:14px;padding:18px;margin-top:16px}\n");
    html.push_str(".kafle{display:grid;grid-template-columns:repeat(auto-fit,minmax(150px,1fr));gap:12px}\n");
    html.push_str(".kafel{background:var(--karta);border:1px solid var(--linia);border-radius:14px;padding:14px;display:flex;flex-direction:column;gap:2px}\n");
    html.push_str(".kafel span{color:var(--szary);font-size:13px}.kafel b{font-size:30px;line-height:1.1}.kafel small{color:var(--szary);font-size:12px}\n");
    html.push_str(
        ".pasek{display:grid;grid-template-columns:110px 1fr 150px;gap:10px;align-items:center;margin:8px 0}\n",
    );
    html.push_str(".tor{height:12px;background:var(--linia);border-radius:6px;overflow:hidden}.tor i{display:block;height:100%;border-radius:6px}\n");
    html.push_str(".et{font-weight:600}.wart{color:var(--szary);font-size:14px;text-align:right}\n");
    html.push_str(".dwie{display:grid;grid-template-columns:repeat(auto-fit,minmax(280px,1fr));gap:16px}\n");
    html.push_str("ul{margin:0;padding-left:18px}li{margin:4px 0}li span{color:var(--szary);font-size:14px}.pusto{color:var(--szary);margin:0}\n");
    html.push_str("footer{color:var(--szary);font-size:13px;margin-top:20px}\n");
    html.push_str(
        "@media (max-width:560px){.pasek{grid-template-columns:80px 1fr;}.wart{grid-column:2;text-align:left}}\n",
    );
    html.push_str("</style></head><body><main>\n");
    html.push_str(&format!(
        "<h1>Tydzień floty</h1><p class=\"pod\">{} – {} · strona bez modelu, z tablicy i sesji</p>\n",
        e_str(od),
        e_str(do_)
    ));
    html.push_str(&format!("<div class=\"kafle\">{kafle}</div>\n"));
    html.push_str(&format!(
        "<section><h2>Jakość: przyjęte za 1. razem</h2>{jakosc}</section>\n"
    ));
    html.push_str(&format!(
        "<section class=\"dwie\"><div><h2>Zrobione</h2>{finished_html}</div>\n<div><h2>Stoi</h2>{blocked_html}</div></section>\n"
    ));
    html.push_str(&format!("<section><h2>W toku</h2>{in_flight_html}</section>\n"));
    html.push_str(&format!("<section><h2>Tokeny na agenta</h2>{tokeny}</section>\n"));
    if uwagi.is_empty() {
        html.push('\n');
    } else {
        html.push_str(&format!("<section><h2>Do uwagi</h2><ul>{uwagi}</ul></section>\n"));
    }
    html.push_str(&format!(
        "<footer>Wygenerowane {} przez raport_strona.py (fleet_report.py, liczby.py, prosty.py). Wnioski i propozycje: wiadomość Jarva.</footer>\n",
        e_str(&teraz)
    ));
    html.push_str("</main></body></html>");
    Ok(html)
}

/// `<dane>/jarvo/workspaces/jarvo/raporty` (katalogi z HERMES_HOME, `_sciezki.py`) albo JARVO_RAPORTY_DIR.
pub fn katalog_raportow(env: &impl Otoczenie) -> Result<PathBuf, Blad> {
    if let Some(dir) = env.zmienna("JARVO_RAPORTY_DIR") {
        return Ok(system::pathlib(dir.as_os_str()));
    }
    let jarvo = profiles__sciezki::jarvo(env)?;
    Ok(zlacz_wiele(
        &system::pathlib(jarvo.as_os_str()),
        &["workspaces", "jarvo", "raporty"],
    ))
}

fn znajdz_jarvo_link(env: &impl Otoczenie, plik_skryptu: &Path) -> Result<Option<PathBuf>, Blad> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(repo) = env.zmienna("JARVO_REPO") {
        kandydaci.push(system::pathlib(repo.as_os_str()));
    }
    let plik = system::realpath(plik_skryptu.as_os_str()).map_err(Blad::bez_sciezki)?;
    let mut katalog = plik.as_path();
    for _ in 0..4 {
        katalog = katalog.parent().unwrap_or(Path::new(""));
    }
    kandydaci.push(system::pathlib(katalog.as_os_str()));
    for kandydat in kandydaci {
        let p = zlacz_wiele(&kandydat, &["scripts", "jarvo_link.py"]);
        if p.is_file() {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

/// Zapis tekstu jak `Path.write_text(..., encoding="utf-8")`: nie tworzy katalogów, zachowuje prawa
/// istniejącego pliku, podąża za dowiązaniem i na Windows tłumaczy `\n` na `\r\n`.
fn zapisz_jak_write_text(cel: &Path, tekst: &str) -> Result<(), Blad> {
    let cel = system::pathlib(cel.as_os_str());
    #[cfg(windows)]
    let tekst = std::borrow::Cow::<str>::Owned(tekst.replace('\n', "\r\n"));
    #[cfg(not(windows))]
    let tekst = std::borrow::Cow::<str>::Borrowed(tekst);
    let mut plik = fs::OpenOptions::new()
        .write(true)
        .create(true)
        .truncate(true)
        .open(&cel)
        .map_err(|e| Blad::systemu(e, &cel))?;
    plik.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
    Ok(())
}

/// Zapisuje stronę tygodnia i zwraca {"plik", "link"} (link None, gdy podgląd HQ niedostępny).
pub fn zapisz_z_przerwaniem(
    dane: &Value,
    now: f64,
    katalog: Option<&Path>,
    python: Option<&Path>,
    env: &impl Otoczenie,
    plik_skryptu: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladStrony> {
    zapisz_z_linkiem(dane, now, katalog, env, |plik| {
        link_z_procesu(plik, python, env, plik_skryptu, przerwanie)
    })
}

/// Wspólny zapis raportu, z podglądem dostarczonym przez program wywołujący.
pub fn zapisz_z_linkiem(
    dane: &Value,
    now: f64,
    katalog: Option<&Path>,
    env: &impl Otoczenie,
    podglad: impl FnOnce(&Path) -> Result<Option<String>, BladStrony>,
) -> Result<Value, BladStrony> {
    let katalog = match katalog {
        Some(k) => system::pathlib(k.as_os_str()),
        None => katalog_raportow(env)?,
    };
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let od = format_data(&czas_lokalny(now - 7.0 * 86400.0));
    let do_ = format_data(&czas_lokalny(now));
    let plik = zlacz(&katalog, &format!("tydzien-{do_}.html"));
    let html = strona(dane, &od, &do_)?;
    zapisz_jak_write_text(&plik, &html)?;
    let link = podglad(&plik)?;
    Ok(serde_json::json!({"plik": as_posix(&plik), "link": link}))
}

fn link_z_procesu(
    plik: &Path,
    python: Option<&Path>,
    env: &impl Otoczenie,
    plik_skryptu: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, BladStrony> {
    let mut link: Option<String> = None;
    if let Some(skrypt) = znajdz_jarvo_link(env, plik_skryptu)? {
        przerwanie().map_err(BladStrony::Przerwanie)?;
        let python = python.ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "expected str, bytes or os.PathLike object, not NoneType",
            )
        })?;
        let mut cmd = Command::new(python);
        cmd.arg(&skrypt).arg(plik);
        let mut przerwanie_wyniku = || przerwanie().map_err(BladStrony::Przerwanie);
        let mut sen = proces::spij::<BladStrony>;
        let wynik = proces::wynik::<BladStrony>(
            &mut cmd,
            limit_czasu(30.0),
            false,
            None,
            &mut przerwanie_wyniku,
            &mut sen,
        )?;
        if let Ok(Some(output)) = wynik
            && proces::kod(output.status) == 0
        {
            let stdout = proces::tekst(&output.stdout);
            let oczyszczony = system::py_strip(&stdout);
            link = linie(oczyszczony).last().map(|linia| (*linia).to_owned());
        }
    }
    Ok(link)
}

fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CzasLokalny {
    rok: i32,
    miesiac: u32,
    dzien: u32,
    godzina: u32,
    minuta: u32,
    sekunda: u32,
}

fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }).div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = y + i64::from(m <= 2);
    (y as i32, m as u32, d as u32)
}

fn czas_lokalny_utc(sek: i64) -> CzasLokalny {
    let dni = sek.div_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let reszta = sek.rem_euclid(86_400);
    CzasLokalny {
        rok,
        miesiac,
        dzien,
        godzina: (reszta / 3600) as u32,
        minuta: ((reszta % 3600) / 60) as u32,
        sekunda: (reszta % 60) as u32,
    }
}

#[cfg(unix)]
fn czas_lokalny(sek: f64) -> CzasLokalny {
    let t = sek.floor() as libc::time_t;
    // SAFETY: zerowa struktura tm jest poprawna przed wypełnieniem przez localtime_r.
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    // SAFETY: localtime_r wypełnia strukturę dla wskaźnika na lokalny czas.
    if unsafe { !libc::localtime_r(&t, &mut tm).is_null() } {
        return CzasLokalny {
            rok: tm.tm_year + 1900,
            miesiac: (tm.tm_mon + 1) as u32,
            dzien: tm.tm_mday as u32,
            godzina: tm.tm_hour as u32,
            minuta: tm.tm_min as u32,
            sekunda: tm.tm_sec as u32,
        };
    }
    czas_lokalny_utc(t as i64)
}

#[cfg(windows)]
fn czas_lokalny(sek: f64) -> CzasLokalny {
    use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
    use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

    const ROZNICA_EPOK: i64 = 11_644_473_600;
    let utc_sek = sek.floor() as i64;
    let od_1601 = utc_sek.saturating_add(ROZNICA_EPOK);
    if od_1601 < 0 {
        return czas_lokalny_utc(utc_sek);
    }
    let setki = (od_1601 as u64).saturating_mul(10_000_000);
    let utc_ft = FILETIME {
        dwLowDateTime: (setki & 0xFFFF_FFFF) as u32,
        dwHighDateTime: (setki >> 32) as u32,
    };
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut utc_st: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźniki na poprawne struktury, FileTimeToSystemTime wypełnia utc_st.
    if unsafe { FileTimeToSystemTime(&utc_ft, &mut utc_st) } == 0 {
        return czas_lokalny_utc(utc_sek);
    }
    // SAFETY: zerowa struktura SYSTEMTIME jest poprawna przed wypełnieniem.
    let mut lokalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: null oznacza bieżącą strefę czasową, wskaźniki wejścia i wyniku są poprawne.
    if unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc_st, &mut lokalny) } == 0 {
        return czas_lokalny_utc(utc_sek);
    }
    CzasLokalny {
        rok: i32::from(lokalny.wYear),
        miesiac: u32::from(lokalny.wMonth),
        dzien: u32::from(lokalny.wDay),
        godzina: u32::from(lokalny.wHour),
        minuta: u32::from(lokalny.wMinute),
        sekunda: u32::from(lokalny.wSecond),
    }
}

#[cfg(not(any(unix, windows)))]
fn czas_lokalny(sek: f64) -> CzasLokalny {
    czas_lokalny_utc(sek.floor() as i64)
}

fn format_data(c: &CzasLokalny) -> String {
    format!("{:04}-{:02}-{:02}", c.rok, c.miesiac, c.dzien)
}

fn format_data_godzina(c: &CzasLokalny) -> String {
    format!(
        "{:04}-{:02}-{:02} {:02}:{:02}",
        c.rok, c.miesiac, c.dzien, c.godzina, c.minuta
    )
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

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let sufiks = format!(" at line {} column {}", e.line(), e.column());
        let surowy = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
        let komunikat = match surowy {
            "expected value" | "expected ident" | "EOF while parsing a value" => "Expecting value",
            "trailing characters" => "Extra data",
            "key must be a string" | "EOF while parsing an object" => {
                "Expecting property name enclosed in double quotes"
            }
            "expected `:`" => "Expecting ':' delimiter",
            "expected `,` or `}`" | "expected `,` or `]`" => "Expecting ',' delimiter",
            "invalid escape" => "Invalid \\escape",
            "EOF while parsing a string" => "Unterminated string starting at",
            "control character (\\u0000-\\u001F) found while parsing a string" => "Invalid control character at",
            inne => inne,
        };
        Blad::Json {
            komunikat: komunikat.to_owned(),
            dokument: tekst.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
        }
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Opcja {
    Pomoc,
    Fixture,
    Out,
}

const OPCJE_DLUGIE: [(&str, Opcja); 3] = [
    ("--help", Opcja::Pomoc),
    ("--fixture", Opcja::Fixture),
    ("--out", Opcja::Out),
];

fn dopasuj_dluga(nazwa: &str) -> Option<Opcja> {
    if let Some((_, opcja)) = OPCJE_DLUGIE.iter().find(|(pelna, _)| *pelna == nazwa) {
        return Some(*opcja);
    }
    let pasujace: Vec<Opcja> = OPCJE_DLUGIE
        .iter()
        .filter(|(pelna, _)| pelna.starts_with(nazwa))
        .map(|(_, opcja)| *opcja)
        .collect();
    if pasujace.len() == 1 { Some(pasujace[0]) } else { None }
}

fn wyglada_na_liczbe_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if let Some((przed, po)) = reszta.split_once('.') {
        przed.chars().all(|c| c.is_ascii_digit()) && !po.is_empty() && po.chars().all(|c| c.is_ascii_digit())
    } else {
        reszta.chars().all(|c| c.is_ascii_digit())
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1 && !wyglada_na_liczbe_ujemna(s)
}

fn dlugosc_znakow(s: &str) -> usize {
    s.chars().count()
}

fn linie_uzycia(partie: &[&str], wciecie: usize, prefiks: Option<&str>, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut biezaca: Vec<&str> = Vec::new();
    let mut dl = match prefiks {
        Some(p) => dlugosc_znakow(p).saturating_sub(1),
        None => wciecie.saturating_sub(1),
    };
    for czesc in partie {
        let d = dlugosc_znakow(czesc);
        if dl + 1 + d > szerokosc && !biezaca.is_empty() {
            linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
            biezaca.clear();
            dl = wciecie.saturating_sub(1);
        }
        biezaca.push(czesc);
        dl += d + 1;
    }
    if !biezaca.is_empty() {
        linie.push(format!("{}{}", " ".repeat(wciecie), biezaca.join(" ")));
    }
    if prefiks.is_some() && !linie.is_empty() {
        let pierwsza = &mut linie[0];
        if pierwsza.len() >= wciecie {
            *pierwsza = pierwsza[wciecie..].to_owned();
        }
    }
    linie
}

const PREFIX_UZYCIE: &str = "usage: ";
const OPT_PARTY: [&str; 3] = ["[-h]", "--fixture FIXTURE", "[--out OUT]"];

fn formatuj_usage(prog: &str, szerokosc: usize) -> String {
    let pelne = format!("{prog} {}", OPT_PARTY.join(" "));
    if dlugosc_znakow(PREFIX_UZYCIE) + dlugosc_znakow(&pelne) <= szerokosc {
        return format!("{PREFIX_UZYCIE}{pelne}");
    }
    let prog_len = dlugosc_znakow(prog);
    if 4 * (dlugosc_znakow(PREFIX_UZYCIE) + prog_len) <= 3 * szerokosc {
        let wciecie = dlugosc_znakow(PREFIX_UZYCIE) + prog_len + 1;
        let mut partie: Vec<&str> = Vec::with_capacity(4);
        partie.push(prog);
        partie.extend(OPT_PARTY);
        let linie = linie_uzycia(&partie, wciecie, Some(PREFIX_UZYCIE), szerokosc);
        let mut wynik = format!("{PREFIX_UZYCIE}{}", linie[0]);
        for linia in &linie[1..] {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    } else {
        let wciecie = dlugosc_znakow(PREFIX_UZYCIE);
        let linie = linie_uzycia(&OPT_PARTY, wciecie, None, szerokosc);
        let mut wynik = format!("{PREFIX_UZYCIE}{prog}");
        for linia in &linie {
            wynik.push('\n');
            wynik.push_str(linia);
        }
        wynik
    }
}

fn szerokosc() -> usize {
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|s| system::py_strip(&s).parse::<usize>().ok())
        .filter(|&n| n > 0)
        .unwrap_or(80);
    kolumny.saturating_sub(2)
}

fn pomoc(prog: &str) -> String {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    let mut wynik = format!("{usage}\n\n{OPIS_CLI}\n\noptions:\n");
    wynik.push_str("  -h, --help         show this help message and exit\n");
    wynik.push_str("  --fixture FIXTURE\n");
    wynik.push_str("  --out OUT\n");
    wynik
}

fn blad_argumentow(prog: &str, komunikat: &str) -> WynikMain {
    let szerokosc = szerokosc();
    let usage = formatuj_usage(prog, szerokosc);
    WynikMain::BladArgumentow(format!("{usage}\n{prog}: error: {komunikat}\n"))
}

struct Argumenty {
    fixture: String,
    out: Option<String>,
}

fn wartosc_opcji(argv: &[String], i: &mut usize) -> Result<String, String> {
    let Some(nastepny) = argv.get(*i) else {
        return Err("expected one argument".to_owned());
    };
    if wyglada_na_opcje(nastepny) {
        return Err("expected one argument".to_owned());
    }
    *i += 1;
    Ok(nastepny.clone())
}

fn parsuj_argumenty(argv: &[String], prog: &str) -> Result<Argumenty, WynikMain> {
    let mut fixture: Option<String> = None;
    let mut out: Option<String> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = &argv[i];
        i += 1;
        if po_kreskach {
            extras.push(arg.clone());
            continue;
        }
        if arg == "--" {
            po_kreskach = true;
            extras.push(arg.clone());
            continue;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wbudowana) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (arg.as_str(), None),
            };
            match dopasuj_dluga(nazwa) {
                Some(Opcja::Pomoc) => {
                    if let Some(w) = wbudowana {
                        return Err(blad_argumentow(
                            prog,
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(w)
                            ),
                        ));
                    }
                    return Err(WynikMain::Pomoc(pomoc(prog)));
                }
                Some(Opcja::Fixture) => {
                    let wartosc = match wbudowana {
                        Some(w) => w.to_owned(),
                        None => match wartosc_opcji(argv, &mut i) {
                            Ok(w) => w,
                            Err(komunikat) => {
                                return Err(blad_argumentow(prog, &format!("argument --fixture: {komunikat}")));
                            }
                        },
                    };
                    fixture = Some(wartosc);
                }
                Some(Opcja::Out) => {
                    let wartosc = match wbudowana {
                        Some(w) => w.to_owned(),
                        None => match wartosc_opcji(argv, &mut i) {
                            Ok(w) => w,
                            Err(komunikat) => {
                                return Err(blad_argumentow(prog, &format!("argument --out: {komunikat}")));
                            }
                        },
                    };
                    out = Some(wartosc);
                }
                None => extras.push(arg.clone()),
            }
        } else if arg.starts_with('-') && arg.len() > 1 {
            if let Some(w) = arg.strip_prefix("-h=") {
                return Err(blad_argumentow(
                    prog,
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(w)
                    ),
                ));
            }
            if arg.starts_with("-h") {
                return Err(WynikMain::Pomoc(pomoc(prog)));
            }
            extras.push(arg.clone());
        } else {
            extras.push(arg.clone());
        }
    }
    let Some(fixture) = fixture else {
        return Err(blad_argumentow(prog, "the following arguments are required: --fixture"));
    };
    if !extras.is_empty() {
        return Err(blad_argumentow(
            prog,
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Ok(Argumenty { fixture, out })
}

/// Polecenie CLI modułu: strona z fixture na stdout (albo do --out) i JSON z zapisem.
pub fn main_z_przerwaniem(
    argv: &[String],
    prog: &str,
    env: &impl Otoczenie,
    plik_skryptu: &Path,
    python: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladStrony> {
    main_z_zapisem(argv, prog, |dane, now| {
        zapisz_z_przerwaniem(dane, now, None, python, env, plik_skryptu, przerwanie)
    })
}

pub fn main_z_zapisem(
    argv: &[String],
    prog: &str,
    zapisz: impl FnOnce(&Value, f64) -> Result<Value, BladStrony>,
) -> Result<WynikMain, BladStrony> {
    let argumenty = match parsuj_argumenty(argv, prog) {
        Ok(a) => a,
        Err(wynik) => return Ok(wynik),
    };
    let fixture = system::pathlib(Path::new(&argumenty.fixture).as_os_str());
    let tekst = przenosne::czytaj_tekst(&fixture, Kodowanie::Utf8, 10)?;
    let dane = parsuj_json(&tekst)?;
    let now = teraz_epoch();
    if let Some(out) = argumenty.out.as_deref().filter(|s| !s.is_empty()) {
        let od = format_data(&czas_lokalny(now - 7.0 * 86400.0));
        let do_ = format_data(&czas_lokalny(now));
        let html = strona(&dane, &od, &do_)?;
        let sciezka_out = system::pathlib(Path::new(out).as_os_str());
        zapisz_jak_write_text(&sciezka_out, &html)?;
        Ok(WynikMain::Wynik {
            kod: 0,
            stdout: format!("{out}\n"),
            stderr: String::new(),
        })
    } else {
        let zapis = zapisz(&dane, now)?;
        let tekst = dumps(&zapis, false, false, None);
        Ok(WynikMain::Wynik {
            kod: 0,
            stdout: format!("{tekst}\n"),
            stderr: String::new(),
        })
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::ffi::OsString;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn env(pary: &[(&str, &str)]) -> HashMap<String, OsString> {
        pary.iter()
            .map(|(k, v)| ((*k).to_owned(), OsString::from(*v)))
            .collect()
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn strona_escapuje_granice_i_kolejnosc() {
        let finished: Vec<Value> = (0..13)
            .map(|i| {
                let tytul = if i == 0 { "<b>&\"'</b>" } else { "" };
                let assignee = if i == 0 { Value::Null } else { json!("jarvo-web") };
                json!({
                    "id": format!("t_{i}"),
                    "title": tytul,
                    "assignee": assignee,
                })
            })
            .collect();
        let dane = json!({
            "finished": finished,
            "blocked": [{"id": "t_b", "title": "Kampania", "assignee": "jarvo-studio", "reason": null}],
            "in_flight": [{"id": "t_c"}],
            "quality": {
                "jarvo-web": {"done": 4, "first_pass": 3, "changes_requested": 1},
                "jarvo-studio": {"done": 1, "first_pass": 2},
                "jarvo-pusty": {}
            },
            "liczby": {
                "za_1_razem": {"przyjete": 3, "zrobione": 4, "procent": 75},
                "eskalacje": {"needs_input": 1, "capability": 0, "puste": 1.5},
                "awarie": {"crashed": 1},
                "cisza": {"bez_sygnalu": ["t_9"], "blokady_bez_powodu": []},
                "tokeny": {
                    "jarvo-web": {"sesje": 3, "wejscie": 1_200_000, "wyjscie": 30_000},
                    "jarvo": {"sesje": 9, "wejscie": 400_000, "wyjscie": 8_000}
                }
            },
            "prosty_polski": {"wiadomosci": 20, "w_normie": 18, "najczestsze": ["za długie zdanie ×2"]}
        });
        let html = strona(&dane, "2026-09-25", "2026-10-02").unwrap();
        assert!(html.contains("default-src 'none'") && !html.contains("<script"));
        assert!(html.contains("&lt;b&gt;&amp;&quot;&#x27;&lt;/b&gt;"));
        assert!(html.contains("… i 1 więcej"));
        assert!(html.contains("bez powodu"));
        assert!(html.contains("75%"));
        assert!(html.contains("3/4 bez poprawek"));
        assert!(html.contains("1,2 mln"));
        assert!(html.contains("Awarie pracownika: crashed 1"));
        assert!(html.contains("Bez sygnału życia: t_9"));
        assert!(html.contains("width:100.0%"));
        assert!(html.contains("width:0.0%"));
        let tokeny = &html[html.find("Tokeny na agenta").unwrap()..];
        assert!(tokeny.find(">web<").unwrap() < tokeny.find(">jarvo<").unwrap());
        assert!(html.contains(">1,2 mln<"));
        assert!(html.contains(">408 tys.<"));
    }

    #[test]
    fn strona_puste_dane_i_bledy() {
        let html = strona(&json!({}), "2026-09-25", "2026-10-02").unwrap();
        assert!(html.contains("Nic w tym tygodniu."));
        assert!(html.contains("Nic nie stoi."));
        assert!(html.contains("Nic w toku."));
        assert!(html.contains("Brak zakończonych kart."));
        assert!(html.contains("Brak danych o tokenach."));
        assert!(!html.contains("Do uwagi"));
        assert!(html.contains("<footer>Wygenerowane "));
        assert!(html.contains(" przez raport_strona.py"));
        let blad = strona(&json!([]), "a", "b").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
        let blad = strona(&json!({"liczby": {"jakosc": {"jarvo-web": {"done": 1}}}}), "a", "b").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
    }

    #[test]
    fn json_fixture_kolejnosc_i_bom() {
        let wartosc = parsuj_json(r#"{"a": 1, "b": {"c": 2}, "a": 3}"#).unwrap();
        assert_eq!(dumps(&wartosc, false, false, None), r#"{"a": 3, "b": {"c": 2}}"#);
        let blad = parsuj_json("\u{feff}{}").unwrap_err();
        assert!(matches!(blad, Blad::Json { pozycja: 0, .. }));
        assert!(matches!(parsuj_json("").unwrap_err(), Blad::Json { .. }));
    }

    #[test]
    fn katalog_z_env_i_sciezek() {
        let k = Katalog::nowy();
        let jarvo = k.sciezka().join("dane").join("jarvo");
        let jarvo_tekst = jarvo.to_string_lossy().into_owned();
        let z_jarvo = env(&[("JARVO_DATA_DIR", jarvo_tekst.as_str())]);
        assert_eq!(
            katalog_raportow(&z_jarvo).unwrap(),
            jarvo.join("workspaces").join("jarvo").join("raporty")
        );
        let hermes = k.sciezka().join("dane").join("profiles").join("jarvo");
        let hermes_tekst = hermes.to_string_lossy().into_owned();
        let z_hermes = env(&[("HERMES_HOME", hermes_tekst.as_str())]);
        assert_eq!(
            katalog_raportow(&z_hermes).unwrap(),
            jarvo.join("workspaces").join("jarvo").join("raporty")
        );
        let raporty = k.sciezka().join("raporty");
        let z_env_tekst = format!("{}/", raporty.to_string_lossy());
        let z_env = env(&[("JARVO_RAPORTY_DIR", z_env_tekst.as_str())]);
        assert_eq!(katalog_raportow(&z_env).unwrap(), raporty);
        let pusta = env(&[("JARVO_DATA_DIR", jarvo_tekst.as_str()), ("JARVO_RAPORTY_DIR", "")]);
        assert_eq!(
            katalog_raportow(&pusta).unwrap(),
            jarvo.join("workspaces").join("jarvo").join("raporty")
        );
    }

    #[test]
    fn zapisz_bez_linku_i_z_linkiem() {
        let k = Katalog::nowy();
        let root = k.sciezka().join("Michał Żółć");
        let katalog = root.join("raporty");
        let plik_modulu = root
            .join("profiles")
            .join("jarvo")
            .join("scripts")
            .join("raport_strona.py");
        let puste = env(&[]);
        let wynik = zapisz_z_przerwaniem(
            &json!({}),
            1_800_000_000.0,
            Some(&katalog),
            None,
            &puste,
            &plik_modulu,
            &mut bez_przerwania(),
        )
        .unwrap();
        let plik = PathBuf::from(wynik["plik"].as_str().unwrap());
        assert!(plik.starts_with(&katalog));
        assert!(plik.to_string_lossy().ends_with(".html"));
        assert!(wynik["link"].is_null());
        let tresc = fs::read_to_string(&plik).unwrap();
        assert!(tresc.contains("Tydzień floty"));
        assert!(tresc.contains("Nic w tym tygodniu."));

        #[cfg(unix)]
        {
            let skrypt = root.join("scripts").join("jarvo_link.py");
            fs::create_dir_all(skrypt.parent().unwrap()).unwrap();
            fs::write(&skrypt, "printf 'pierwsza\\nlink-z-testu\\n'\n").unwrap();
            let wynik = zapisz_z_przerwaniem(
                &json!({}),
                1_800_000_000.0,
                Some(&katalog),
                Some(Path::new("/bin/sh")),
                &puste,
                &plik_modulu,
                &mut bez_przerwania(),
            )
            .unwrap();
            assert_eq!(wynik["link"], json!("link-z-testu"));

            let mut wolania = 0usize;
            fs::write(&skrypt, "sleep 5\n").unwrap();
            let mut przerwanie = || {
                wolania += 1;
                if wolania >= 2 {
                    Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
                } else {
                    Ok(())
                }
            };
            let wynik = zapisz_z_przerwaniem(
                &json!({}),
                1_800_000_000.0,
                Some(&katalog),
                Some(Path::new("/bin/sh")),
                &puste,
                &plik_modulu,
                &mut przerwanie,
            );
            assert!(matches!(wynik, Err(BladStrony::Przerwanie(_))));
        }
    }

    #[test]
    fn main_pomoc_bledy_i_zapis() {
        let k = Katalog::nowy();
        let root = k.sciezka();
        let plik_skryptu = root
            .join("profiles")
            .join("jarvo")
            .join("scripts")
            .join("raport_strona.py");
        let jarvo = root.join("dane").join("jarvo");
        let jarvo_tekst = jarvo.to_string_lossy().into_owned();
        let puste = env(&[("JARVO_DATA_DIR", jarvo_tekst.as_str())]);
        let pomoc = main_z_przerwaniem(
            &["--help".to_owned()],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::Pomoc(tekst) = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: raport_strona.py [-h] --fixture FIXTURE [--out OUT]\n\n"));
        assert!(tekst.contains("Przegląd tygodnia jako strona"));
        assert!(tekst.ends_with("  --out OUT\n"));

        let blad = main_z_przerwaniem(
            &[],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::BladArgumentow(tekst) = blad else {
            panic!("oczekiwano błędu argumentów");
        };
        assert_eq!(
            tekst,
            "usage: raport_strona.py [-h] --fixture FIXTURE [--out OUT]\nraport_strona.py: error: the following arguments are required: --fixture\n"
        );

        let fixture = root.join("dane.json");
        fs::write(&fixture, r#"{"finished": [{"id": "t_1", "title": "Audyt"}]}"#).unwrap();
        let out = root.join("strona.html");
        let wynik = main_z_przerwaniem(
            &[
                "--fixture".to_owned(),
                fixture.to_string_lossy().into_owned(),
                "--out".to_owned(),
                out.to_string_lossy().into_owned(),
            ],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::Wynik { kod, stdout, stderr } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        assert_eq!(stderr, "");
        assert_eq!(stdout, format!("{}\n", out.to_string_lossy()));
        assert!(fs::read_to_string(&out).unwrap().contains("Audyt"));

        let raporty = root.join("raporty");
        let raporty_tekst = raporty.to_string_lossy().into_owned();
        let env_raporty = env(&[
            ("JARVO_RAPORTY_DIR", raporty_tekst.as_str()),
            ("JARVO_DATA_DIR", jarvo_tekst.as_str()),
        ]);
        let wynik = main_z_przerwaniem(
            &["--fixture".to_owned(), fixture.to_string_lossy().into_owned()],
            "raport_strona.py",
            &env_raporty,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::Wynik { kod, stdout, .. } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        assert!(stdout.contains("\"plik\":"));
        assert!(stdout.contains("\"link\": null"));
        assert!(stdout.ends_with("\n"));

        let blad = main_z_przerwaniem(
            &[
                "--fixture".to_owned(),
                root.join("brak.json").to_string_lossy().into_owned(),
            ],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert!(matches!(blad, BladStrony::Rdzen(Blad::System { .. })));

        let zly = root.join("zly.json");
        fs::write(&zly, "{").unwrap();
        let blad = main_z_przerwaniem(
            &["--fixture".to_owned(), zly.to_string_lossy().into_owned()],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert!(matches!(blad, BladStrony::Rdzen(Blad::Json { .. })));

        let blad = main_z_przerwaniem(
            &["--fixture=x".to_owned(), "--zle".to_owned()],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::BladArgumentow(tekst) = blad else {
            panic!("oczekiwano błędu argumentów");
        };
        assert!(tekst.contains("unrecognized arguments: --zle"));
    }

    #[test]
    fn main_out_jak_write_text() {
        let k = Katalog::nowy();
        let root = k.sciezka();
        let plik_skryptu = root.join("profiles/jarvo/scripts/raport_strona.py");
        let puste = env(&[]);
        let fixture = root.join("dane.json");
        fs::write(&fixture, "{}").unwrap();
        let fixture_tekst = fixture.to_string_lossy().into_owned();

        let brak = root.join("brak").join("strona.html");
        let brak_tekst = brak.to_string_lossy().into_owned();
        let blad = main_z_przerwaniem(
            &[
                "--fixture".to_owned(),
                fixture_tekst.clone(),
                "--out".to_owned(),
                brak_tekst,
            ],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert!(matches!(blad, BladStrony::Rdzen(Blad::System { .. })));
        assert!(!brak.parent().unwrap().exists());

        let out = root.join("strona.html");
        fs::write(&out, "stara treść").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&out, fs::Permissions::from_mode(0o640)).unwrap();
        }
        let out_tekst = out.to_string_lossy().into_owned();
        let wynik = main_z_przerwaniem(
            &[
                "--fixture".to_owned(),
                fixture_tekst.clone(),
                "--out".to_owned(),
                out_tekst,
            ],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap();
        let WynikMain::Wynik { kod, .. } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        let tresc = fs::read_to_string(&out).unwrap();
        assert!(tresc.contains("Tydzień floty") && !tresc.contains("stara treść"));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&out).unwrap().permissions().mode() & 0o777, 0o640);
        }

        let katalog_cel = root.join("katalog.html");
        fs::create_dir(&katalog_cel).unwrap();
        let katalog_tekst = katalog_cel.to_string_lossy().into_owned();
        let blad = main_z_przerwaniem(
            &[
                "--fixture".to_owned(),
                fixture_tekst.clone(),
                "--out".to_owned(),
                katalog_tekst,
            ],
            "raport_strona.py",
            &puste,
            &plik_skryptu,
            None,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        assert!(matches!(blad, BladStrony::Rdzen(Blad::System { .. })));
        assert!(katalog_cel.is_dir());

        #[cfg(unix)]
        {
            use std::os::unix::fs::symlink;
            let cel = root.join("cel.html");
            fs::write(&cel, "stara treść").unwrap();
            let link = root.join("link.html");
            symlink(&cel, &link).unwrap();
            let link_tekst = link.to_string_lossy().into_owned();
            main_z_przerwaniem(
                &["--fixture".to_owned(), fixture_tekst, "--out".to_owned(), link_tekst],
                "raport_strona.py",
                &puste,
                &plik_skryptu,
                None,
                &mut bez_przerwania(),
            )
            .unwrap();
            assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
            assert!(fs::read_to_string(&cel).unwrap().contains("Tydzień floty"));
        }
    }
}
