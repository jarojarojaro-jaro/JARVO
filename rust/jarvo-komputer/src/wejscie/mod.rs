//! Wejście Komputera natywnie (docs/NATYWNIE.md J04, J09): jedyna droga floty do przeglądarki Jarva.
//!
//! Przekład 1:1 `komputer/wejscie_natywne.py` z całą używaną logiką `infra/komputer/wejscie.py`
//! (wyrocznia c69cbc2b + 28ae79c3). Kanały `cua` (sesje MCP) i `ster` (stan, pauza, wznowienie,
//! dziennik, polecenia usługi), zasady natywne i rdzenia, świeży element, kolejka z oceną po poprzednim
//! działaniu, ochrona przed powtórzonym id, zgody płatności, limity, pauzy i dziennik bez danych.
//! Bez PyO3 i bez Pythona w produkcie.

use crate::zgoda;
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, OnceLock, Weak};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Value, json};

pub(crate) use crate::sterownik::{
    Blad, CUDZE_OKNO, NAZWA_KARTY, OKNOWE, Okno, Sterownik, Wynik, czas, czas_epoch, jako_i64_val, jako_nr, pid_rowny,
    prawda, przyciety, tekst_py, zamek,
};
pub(crate) use jarvo_logika_komputera::infra_zasady::Werdykt;

/// Sterownik CDP widziany przez wejście Komputera: prawdziwy `crate::sterownik::Sterownik` w produkcji,
/// atrapa testowa w `proby/natywny`. Prawdziwa implementacja nie ukrywa niepewności: błąd CDP albo brak
/// odpowiedzi wraca jako `false`, `None` albo `Err`, nigdy jako fałszywy sukces.
pub(crate) trait SterownikWejscia: Send + Sync {
    fn obsluz_mcp(
        &self,
        msg: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Option<Value>;

    fn wywolaj(
        &self,
        nazwa: &str,
        args: &Value,
        konfig: &mut Value,
        wykonaj: Option<&mut dyn FnMut(&str, Value) -> Value>,
        wl: Option<&str>,
    ) -> Value;

    fn bez_hasla(&self, tekst: &str) -> String;
    fn bez_hasla_w_strukturze(&self, wartosc: Value) -> Value;
    fn bez_hasla_w_odpowiedzi(&self, odp: Value) -> Value;
    fn okno(&self, nr: u64) -> Option<Okno>;
    fn okno_dla(&self, wl: &str) -> Wynik<u64>;
    fn nalezy(&self, nr: u64, wl: &str) -> bool;
    fn aktywne_okno(&self, wl: Option<&str>) -> Option<u64>;
    /// `wolno`: czy zadania `wl` nie wznowiła w tej chwili nowa sesja.
    fn zwolnij_okna(&self, wl: &str, wolno: &dyn Fn() -> bool);
    fn karta_w_sejfie(&self, nazwa: &str) -> bool;
    fn karta_floty(&self, nazwa: &str) -> bool;
    fn pid(&self) -> Option<i32>;
    fn podglad(
        &self,
        po: Option<u64>,
        czekaj: f64,
        jakosc: Option<i64>,
        maks: Option<i64>,
        klatki: Option<i64>,
    ) -> Wynik<Value>;
    fn wejscie_wlasciciela(&self, z: &Value) -> Wynik<Value>;
    fn opis_elementu(&self, sid: &str, indeks: i64) -> Option<Value>;
    fn opis_w_punkcie(&self, nr: u64, x: f64, y: f64) -> Option<Value>;
    fn fokus(&self, nr: u64) -> Value;
    fn jest_wzorzec(&self, nr: u64, wzorzec: &str) -> bool;
    fn dziala(&self) -> bool;
}

mod dziennik;
mod ekran;
mod kontekst;
#[cfg(test)]
mod pomoc_testow;
mod powtorki;
mod sesja;
mod sterownik;
#[cfg(test)]
mod testy_natywne;
#[allow(clippy::module_inception)] // moduł odwzorowuje komputer/wejscie.py
mod wejscie;

pub(crate) use ekran::EkranNatywny;
pub(crate) use kontekst::{KontekstCDP, Ocena};
pub(crate) use sesja::SesjaNatywna;
#[cfg(feature = "proby")]
pub(crate) use sesja::{ocen_zasad, zapisz_bazowy};
pub(crate) use wejscie::Wejscie;

#[cfg(test)]
mod testy_wejscia;

pub(crate) const MAKS_DZIENNIK: usize = 2 << 20;
pub(crate) const MAKS_SESJE: usize = 8;
pub(crate) const CZAS_KOLEJKI: f64 = 60.0;
pub(crate) const TYLKO_WLASCICIEL: &[&str] = &[
    "wznow", "stop", "okno", "wyczysc", "restart", "klatka", "przejmij", "wejscie",
];
pub(crate) const KARTA: &str = "notifications/jarvo/karta";
pub(crate) const POWOD_PRZEJECIA: &str = "przejął ekran w HQ";
pub(crate) const BEZ_WPISU: &[&str] = &["mysz", "kolko"];
pub(crate) const PETLA_OSTRZEZENIE: usize = 3;
pub(crate) const PETLA_ODMOWA: usize = 5;
pub(crate) const MAKS_CYKL: usize = 6;
pub(crate) const PLATNOSC_ODSTEP: f64 = 24.0 * 3600.0;
pub(crate) const OKNO_PLATNOSCI: f64 = 3600.0;
pub(crate) const WYPELNIJ_KARTE: &str = "fill_card";
pub(crate) const WPISZ_HASLO: &str = "fill_password";
pub(crate) const WLASNE: &[&str] = &[WYPELNIJ_KARTE, WPISZ_HASLO];

pub(crate) const METODY: &[&str] = &[
    "initialize",
    "notifications/initialized",
    "notifications/cancelled",
    "ping",
    "tools/list",
    "tools/call",
];
pub(crate) const MAKS_ZADANIE: usize = 1 << 20;
pub(crate) const LIMIT_DZIALAN: usize = 120;
pub(crate) const WEWNETRZNE: &str = "jarvo-wejscie:";
pub(crate) const CZAS_MIGAWKI: f64 = 30.0;
pub(crate) const GRUPA: &str = "notifications/jarvo/grupa";
pub(crate) const MAKS_PRZODKOWIE: usize = 200;
#[cfg(feature = "proby")]
pub(crate) const ZAJETE_S: f64 = 120.0;
pub(crate) const KOLEJKA_S: f64 = 30.0;
#[cfg(feature = "proby")]
pub(crate) const MAKS_KOLEJKA: usize = 16;
#[cfg(feature = "proby")]
pub(crate) const MAKS_STRACONYCH: usize = 64;
pub(crate) const MAKS_POWOD: usize = 300;

pub(crate) static WZOR_GRUPY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{16,64}\n?\z").expect("wzór grupy"));
pub(crate) static WZOR_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[A-Za-z0-9_-]{1,64}\n?\z").expect("wzór karty"));

/// `_WYBOR`: etykieta przejścia do kasy/płatności (cała etykieta, pełne dopasowanie).
pub(crate) static WYBOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\A(?:(?:wybierz|zmień|edytuj) (?:dostawę (?:i|oraz) )?(?:(?:metodę|sposób|formę) )?płatnoś(?:ć|ci)|przejdź do (?:kasy|płatności|dostawy i płatności)|dokończ (?:płatność|zakup|zamówienie)|opłać zamówienie|(?:complete|continue to) (?:payment|checkout)|(?:select|choose|change|edit) (?:shipping and )?payment(?: method)?|proceed to (?:checkout|payment))[ ›»→]*\z",
    )
    .expect("wzór wyboru płatności")
});

/// `_POTWIERDZENIE`: potwierdzenie płatności (pełne dopasowanie).
pub(crate) static POTWIERDZENIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\A(?:(?:potwierdź|potwierdzam) (?:płatność|zapłatę)|confirm (?:the )?payment)\z")
        .expect("wzór potwierdzenia płatności")
});

/// Zestaw narzędzi widocznych w `tools/list` i przyjmowanych w krokach paczki.
static DOSTEPNE: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    let mut zbior: HashSet<&'static str> = jarvo_logika_komputera::infra_zasady::dostepne().into_iter().collect();
    zbior.insert("run_steps");
    zbior.insert(WYPELNIJ_KARTE);
    zbior.insert(WPISZ_HASLO);
    zbior
});

pub(crate) fn dostepne() -> &'static HashSet<&'static str> {
    &DOSTEPNE
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum KluczEkranu {
    Grupa {
        grupa: String,
        karta: Option<String>,
        rozmowa: Option<String>,
    },
    Sesja(u64),
}

impl KluczEkranu {
    /// `str(self.klucz_ekranu)` z Pythona (krotka albo numer sesji).
    pub(crate) fn to_python_string(&self) -> String {
        match self {
            KluczEkranu::Sesja(nr) => nr.to_string(),
            KluczEkranu::Grupa { grupa, karta, rozmowa } => {
                let pokaz = |v: &Option<String>| match v {
                    Some(s) => jarvo_fundament::system::repr_napisu(s),
                    None => "None".to_owned(),
                };
                format!(
                    "('grupa', {}, {}, {})",
                    jarvo_fundament::system::repr_napisu(grupa),
                    pokaz(karta),
                    pokaz(rozmowa)
                )
            }
        }
    }

    /// Klucz zadania dla sterownika (`wl: Option<&str>`).
    pub(crate) fn to_wl(&self) -> String {
        self.to_python_string()
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum KluczWeryfikacji {
    Karta(String, String),
    Sesja(u64),
}

pub(crate) fn log(tekst: &str) {
    use std::io::Write;
    let godzina = chrono::Local::now().format("%H:%M:%S");
    let mut blad = std::io::stderr().lock();
    let _ = writeln!(blad, "[{godzina}] [wejście] {tekst}");
}

fn is_printable_py(c: char) -> bool {
    if c == ' ' {
        return true;
    }
    if c.is_control() || c.is_whitespace() {
        return false;
    }
    let u = u32::from(c);
    !matches!(
        u,
        0x00AD
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x08E2
            | 0x180E
            | 0xFEFF
            | 0x110BD
            | 0x110CD
            | 0xE0001
            | 0x0600..=0x0605
            | 0x0890..=0x0891
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFFF9..=0xFFFB
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0020..=0xE007F
            | 0xE000..=0xF8FF
            | 0xF0000..=0xFFFFD
            | 0x100000..=0x10FFFD
    )
}

/// Powód pauzy od agenta: jedna linia bez znaków sterujących, najwyżej `MAKS_POWOD` znaków, bez sekretów.
pub(crate) fn czysty_powod(tekst: Option<&Value>) -> String {
    let Some(Value::String(tekst)) = tekst else {
        return String::new();
    };
    let mut oczyszczony = String::with_capacity(tekst.len());
    for c in tekst.chars() {
        if is_printable_py(c) {
            oczyszczony.push(c);
        } else {
            oczyszczony.push(' ');
        }
    }
    let zebrane: Vec<&str> = oczyszczony.split_whitespace().collect();
    let tekst = zebrane.join(" ");
    let (ukryty, _) = jarvo_logika_komputera::infra_zasady::ukryj_sekrety(&tekst);
    przyciety(&ukryty, MAKS_POWOD)
}

pub(crate) fn format_iso_utc_now() -> String {
    let teraz = chrono::Utc::now();
    let mikro = teraz.timestamp_subsec_micros();
    if mikro == 0 {
        teraz.format("%Y-%m-%dT%H:%M:%S+00:00").to_string()
    } else {
        format!("{}.{:06}+00:00", teraz.format("%Y-%m-%dT%H:%M:%S"), mikro)
    }
}

pub(crate) fn parse_iso_timestamp(tekst: &str) -> Option<f64> {
    if let Ok(dt) = chrono::DateTime::parse_from_rfc3339(tekst) {
        return Some(dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 / 1_000_000_000.0);
    }
    let zamieniony = tekst.replace(' ', "T");
    if let Ok(ndt) = chrono::NaiveDateTime::parse_from_str(&zamieniony, "%Y-%m-%dT%H:%M:%S%.f") {
        use chrono::TimeZone;
        if let Some(dt) = chrono::Local.from_local_datetime(&ndt).single() {
            return Some(dt.timestamp() as f64 + dt.timestamp_subsec_nanos() as f64 / 1_000_000_000.0);
        }
    }
    None
}

pub(crate) fn opt_pid_str(pid: Option<i32>) -> String {
    match pid {
        Some(p) => p.to_string(),
        None => "None".to_owned(),
    }
}

pub(crate) fn rpartition(tekst: &str, separator: char) -> (String, String) {
    match tekst.rfind(separator) {
        Some(i) => (tekst[..i].to_owned(), tekst[i + separator.len_utf8()..].to_owned()),
        None => (String::new(), tekst.to_owned()),
    }
}

/// `d.get(klucz, domyslna)` z Pythona: klucz obecny (także z `null`) wygrywa z domyślną.
pub(crate) fn pole_z_domyslna<'a>(obj: &'a Value, klucz: &str, domyslna: Option<&'a Value>) -> Option<&'a Value> {
    if let Some(mapa) = obj.as_object()
        && let Some(v) = mapa.get(klucz)
    {
        return Some(v);
    }
    domyslna
}

/// `v or []` z Pythona dla listy wartości (lista, napis, klucze obiektu).
pub(crate) fn lista_wartosci(v: Option<&Value>) -> Vec<Value> {
    let Some(v) = v.filter(|v| prawda(v)) else {
        return Vec::new();
    };
    match v {
        Value::Array(lista) => lista.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Object(mapa) => mapa.keys().map(|k| Value::String(k.clone())).collect(),
        _ => Vec::new(),
    }
}

/// `isinstance(v, (int, float)) and not isinstance(v, bool)` -> f64 albo domyślna.
pub(crate) fn liczba_py(v: Option<&Value>, domyslna: f64) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(domyslna),
        _ => domyslna,
    }
}

/// `isinstance(v, int) and not isinstance(v, bool)` dla wartości JSON.
pub(crate) fn int_jezyka(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64().or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        _ => None,
    }
}

/// `float(v)` z Pythona dla wartości JSON.
pub(crate) fn float_py(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = jarvo_fundament::system::py_strip(s);
            t.replace('_', "").parse::<f64>().ok()
        }
        _ => None,
    }
}

pub(crate) fn zawiera_bajty(hay: &[u8], needle: &[u8]) -> bool {
    if needle.is_empty() {
        return true;
    }
    hay.windows(needle.len()).any(|w| w == needle)
}

pub(crate) fn porownaj_stale(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut roznica = 0u8;
    for (x, y) in a.iter().zip(b.iter()) {
        roznica |= x ^ y;
    }
    roznica == 0
}

pub(crate) fn linia_niepusta(linia: &[u8]) -> bool {
    linia
        .iter()
        .any(|b| !matches!(b, b' ' | b'\t' | b'\n' | b'\r' | 0x0b | 0x0c))
}
