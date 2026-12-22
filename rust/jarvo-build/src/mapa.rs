//! `wiedza/mapa.py` z commita c69cbc2b: mapa Jarva („Jarvo od A do Z”), rdzeń promptu, notatka i bloki GEN.

use std::cmp::Ordering;
use std::collections::{BTreeMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

pub const SEKCJE: [&str; 12] = [
    "Kim jestem",
    "Dla kogo pracuję i po co",
    "Biznesy",
    "Co robię na co dzień",
    "Co mogę",
    "Czego nie robię bez zgody",
    "Zespół",
    "Gdzie co jest",
    "Kiedy",
    "Jak działa mój mózg",
    "Jak się poprawiam",
    "Słownik",
];
pub const TYTUL: &str = "Jarvo od A do Z";
pub const ZNAKOW_NA_TOKEN: f64 = 3.5;
const SEKCJA_GEN: [(&str, &str); 5] = [
    ("agenci", "Zespół"),
    ("skille", "Zespół"),
    ("arsenal", "Co mogę"),
    ("sciezki", "Gdzie co jest"),
    ("harmonogram", "Kiedy"),
];
const DNI: [&str; 8] = [
    "niedziela",
    "poniedziałek",
    "wtorek",
    "środa",
    "czwartek",
    "piątek",
    "sobota",
    "niedziela",
];

const RDZEN_OPEN: &str = "<!-- Jarvo:RDZEN -->";
const RDZEN_CLOSE: &str = "<!-- /Jarvo:RDZEN -->";

static RE_SEKCJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?ms)^## (.+?)[ \t]*\n").expect("RE_SEKCJA"));
static RE_NAGLOWEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^## ").expect("RE_NAGLOWEK"));
static GEN_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<!-- Jarvo:GEN (\w+) -->").expect("GEN_OPEN_RE"));
static RE_ARSENAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?ms)^## Zasoby\s*\n").expect("RE_ARSENAL"));
static RE_INTERVAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\A(?:every )?(\d+)\s*(m|min|minutes?|h|hours?|d|days?)\z").expect("RE_INTERVAL"));
static RE_DNI_ONE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(\d)\z").expect("RE_DNI_ONE"));
static RE_DNI_RANGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(\d)-(\d)\z").expect("RE_DNI_RANGE"));
static RE_DNI_LISTA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\d(,\d)+\z").expect("RE_DNI_LISTA"));
static RE_ON_CALENDAR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"OnCalendar=([^;]+)").expect("RE_ON_CALENDAR"));
static RE_ON_ACTIVE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"OnUnitActiveUSec=([^;]+)").expect("RE_ON_ACTIVE"));
static RE_MONOTONIC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d+)\s*(min|h|s|d)\b").expect("RE_MONOTONIC"));
static RE_KAL_DZIENNIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\*-\*-\* (\d\d):(\d\d):00\z").expect("RE_KAL_DZIENNIE"));
static RE_KAL_GODZINA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\*-\*-\* \*:(\d\d):00\z").expect("RE_KAL_GODZINA"));
static RE_KAL_MIN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\*-\*-\* \*:(?:00|0)/(\d+):00\z").expect("RE_KAL_MIN"));

fn cyfry_ascii(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        let d = wartosc_cyfry(c)?;
        out.push(char::from_digit(d, 10)?);
    }
    Some(out)
}

fn liczba_normalna(s: &str) -> Option<String> {
    let cyfry = cyfry_ascii(s)?;
    let bez = cyfry.trim_start_matches('0');
    Some(if bez.is_empty() { "0".to_owned() } else { bez.to_owned() })
}

fn czy_cyfry(s: &str) -> bool {
    !s.is_empty() && s.chars().all(|c| wartosc_cyfry(c).is_some())
}

fn pomnoz_cyfry(cyfry: &str, mnoznik: u32) -> String {
    if mnoznik == 0 || cyfry == "0" {
        return "0".to_owned();
    }
    let mut wynik: Vec<u8> = Vec::new();
    let mut przeniesienie: u32 = 0;
    for c in cyfry.chars().rev() {
        let d = c.to_digit(10).unwrap_or(0);
        let v = d * mnoznik + przeniesienie;
        wynik.push((v % 10) as u8);
        przeniesienie = v / 10;
    }
    while przeniesienie > 0 {
        wynik.push((przeniesienie % 10) as u8);
        przeniesienie /= 10;
    }
    wynik
        .iter()
        .rev()
        .map(|d| char::from_digit(u32::from(*d), 10).unwrap_or('0'))
        .collect()
}

fn dodaj_cyfry(a: &str, b: &str) -> String {
    let mut wynik: Vec<u8> = Vec::new();
    let mut ia = a.chars().rev();
    let mut ib = b.chars().rev();
    let mut przeniesienie: u32 = 0;
    loop {
        let da = ia.next().and_then(|c| c.to_digit(10));
        let db = ib.next().and_then(|c| c.to_digit(10));
        if da.is_none() && db.is_none() && przeniesienie == 0 {
            break;
        }
        let suma = da.unwrap_or(0) + db.unwrap_or(0) + przeniesienie;
        wynik.push((suma % 10) as u8);
        przeniesienie = suma / 10;
    }
    if wynik.is_empty() {
        return "0".to_owned();
    }
    wynik
        .iter()
        .rev()
        .map(|d| char::from_digit(u32::from(*d), 10).unwrap_or('0'))
        .collect()
}

fn porownaj_dec(a: &str, b: &str) -> Ordering {
    a.len().cmp(&b.len()).then_with(|| a.cmp(b))
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn pole_tekst(m: &Map<String, Value>, klucz: &str) -> String {
    str_or_empty(m.get(klucz))
}

fn wartosc_prawdziwa(m: &Map<String, Value>, klucz: &str) -> Option<String> {
    m.get(klucz).filter(|v| prawdziwa(*v)).map(tekst_pythona)
}

#[allow(dead_code)]
pub fn tokeny(tekst: &str) -> i64 {
    (tekst.chars().count() as f64 / ZNAKOW_NA_TOKEN) as i64
}

/// `mapa.sekcje(tekst)`: sekcje `## ` w kolejności pliku: nazwa → treść (bez nagłówka).
pub fn sekcje(tekst: Option<&str>) -> Vec<(String, String)> {
    let tekst = tekst.unwrap_or("");
    let mut out: Vec<(String, String)> = Vec::new();
    for caps in RE_SEKCJA.captures_iter(tekst) {
        let Some(cale) = caps.get(0) else {
            continue;
        };
        let nazwa = system::py_strip(caps.get(1).map_or("", |m| m.as_str())).to_owned();
        let start = cale.end();
        let end = RE_NAGLOWEK
            .find(&tekst[start..])
            .map_or(tekst.len(), |m| start + m.start());
        let tresc = tekst[start..end].trim_matches('\n');
        if let Some((_, stara)) = out.iter_mut().find(|(k, _)| k.as_str() == nazwa.as_str()) {
            stara.push_str("\n\n");
            stara.push_str(tresc);
        } else {
            out.push((nazwa, tresc.to_owned()));
        }
    }
    out
}

/// `mapa.zloz(mapa_repo, mapa_nakladka)`: SEKCJE w stałej kolejności (repo, pod nim nakładka), potem pozostałe.
pub fn zloz(mapa_repo: &str, mapa_nakladka: Option<&str>) -> Vec<(String, String)> {
    let repo = sekcje(Some(mapa_repo));
    let nakl = sekcje(mapa_nakladka);
    let mut kolejnosc: Vec<String> = SEKCJE.iter().map(|s| (*s).to_owned()).collect();
    for (n, _) in repo.iter().chain(nakl.iter()) {
        if !kolejnosc.iter().any(|x| x == n) {
            kolejnosc.push(n.clone());
        }
    }
    let mut out = Vec::new();
    for nazwa in kolejnosc {
        let mut czesci = Vec::new();
        for mapa in [&repo, &nakl] {
            if let Some((_, tekst)) = mapa.iter().find(|(k, _)| *k == nazwa) {
                let t = system::py_strip(tekst);
                if !t.is_empty() {
                    czesci.push(t.to_owned());
                }
            }
        }
        if !czesci.is_empty() {
            out.push((nazwa, czesci.join("\n\n")));
        }
    }
    out
}

fn dopelniacz(dzien: &str) -> &str {
    match dzien {
        "poniedziałek" => "poniedziałku",
        "wtorek" => "wtorku",
        "środa" => "środy",
        "czwartek" => "czwartku",
        "piątek" => "piątku",
        "sobota" => "soboty",
        "niedziela" => "niedzieli",
        inne => inne,
    }
}

fn dni_tygodnia(pole: &str) -> String {
    if let Some(m) = RE_DNI_ONE.captures(pole) {
        let n = m
            .get(1)
            .and_then(|x| liczba_normalna(x.as_str()))
            .and_then(|x| x.parse::<usize>().ok());
        return n.and_then(|i| DNI.get(i).copied()).unwrap_or("").to_owned();
    }
    if let Some(m) = RE_DNI_RANGE.captures(pole) {
        let a = m
            .get(1)
            .and_then(|x| liczba_normalna(x.as_str()))
            .and_then(|x| x.parse::<usize>().ok());
        let b = m
            .get(2)
            .and_then(|x| liczba_normalna(x.as_str()))
            .and_then(|x| x.parse::<usize>().ok());
        let da = a.and_then(|i| DNI.get(i).copied()).unwrap_or("");
        let db = b.and_then(|i| DNI.get(i).copied()).unwrap_or("");
        return format!("od {} do {}", dopelniacz(da), dopelniacz(db));
    }
    if RE_DNI_LISTA.is_match(pole) {
        let dni: Vec<&str> = pole
            .split(',')
            .filter_map(|x| liczba_normalna(x).and_then(|n| n.parse::<usize>().ok()))
            .filter_map(|i| DNI.get(i).copied())
            .collect();
        if dni.len() >= 2 {
            return format!("{} i {}", dni[..dni.len() - 1].join(", "), dni[dni.len() - 1]);
        }
    }
    String::new()
}

fn godzina(minuta: &str, godzina: &str) -> String {
    let g = liczba_normalna(godzina).unwrap_or_else(|| "0".to_owned());
    let m = liczba_normalna(minuta).unwrap_or_else(|| "0".to_owned());
    let pad = |s: &str| {
        if s.len() >= 2 { s.to_owned() } else { format!("0{s}") }
    };
    format!("{}:{}", pad(&g), pad(&m))
}

/// `mapa.czas_po_polsku`: harmonogram zadania Hermesa po polsku.
pub fn czas_po_polsku(kiedy: &str) -> String {
    let k = system::py_split(kiedy).collect::<Vec<_>>().join(" ");
    if let Some(m) = RE_INTERVAL.captures(&k) {
        let n = m
            .get(1)
            .and_then(|x| liczba_normalna(x.as_str()))
            .unwrap_or_else(|| "0".to_owned());
        let j = m
            .get(2)
            .and_then(|x| x.as_str().chars().next())
            .unwrap_or('m')
            .to_lowercase()
            .next()
            .unwrap_or('m');
        if j == 'd' {
            return if n == "1" {
                "codziennie".to_owned()
            } else {
                format!("co {n} dni")
            };
        }
        return format!("co {n} {}", if j == 'm' { "min" } else { "h" });
    }
    let pola: Vec<&str> = k.split(' ').collect();
    if pola.len() == 5 && czy_cyfry(pola[0]) && czy_cyfry(pola[1]) {
        let godz = godzina(pola[0], pola[1]);
        let (dzien_m, miesiac, dzien_t) = (pola[2], pola[3], pola[4]);
        if dzien_m == "*" && miesiac == "*" {
            if dzien_t == "*" {
                return format!("codziennie {godz}");
            }
            let dni = dni_tygodnia(dzien_t);
            if !dni.is_empty() {
                return format!("{dni} {godz}");
            }
        }
        if czy_cyfry(dzien_m) && miesiac == "*" && dzien_t == "*" {
            let d = liczba_normalna(dzien_m).unwrap_or_else(|| "0".to_owned());
            return format!("{d}. dnia miesiąca {godz}");
        }
    }
    format!("`{k}`")
}

fn klucz_czasu(kiedy: &str) -> (u8, String) {
    let pola: Vec<&str> = system::py_split(kiedy).collect();
    if pola.len() == 5 && czy_cyfry(pola[0]) && czy_cyfry(pola[1]) {
        let min = liczba_normalna(pola[0]).unwrap_or_else(|| "0".to_owned());
        let godz = liczba_normalna(pola[1]).unwrap_or_else(|| "0".to_owned());
        return (1, dodaj_cyfry(&pomnoz_cyfry(&godz, 60), &min));
    }
    (0, "0".to_owned())
}

fn dostarczanie(deliver: &str) -> String {
    let mut cele: Vec<String> = Vec::new();
    for c in deliver.split(',').map(system::py_strip).filter(|c| !c.is_empty()) {
        let nazwa = if c == "local" {
            "panel".to_owned()
        } else {
            c.split(':').next().unwrap_or("").to_owned()
        };
        if !nazwa.is_empty() && !cele.contains(&nazwa) {
            cele.push(nazwa);
        }
    }
    cele.join(", ")
}

/// `mapa.render_sciezki`: ścieżki jako lista (zwarta: baza raz, podkatalogi względnie).
pub fn render_sciezki(sciezki: &[(String, String)], zwarty: bool) -> String {
    if !zwarty {
        return sciezki
            .iter()
            .map(|(etykieta, p)| format!("- {etykieta}: `{p}`"))
            .collect::<Vec<_>>()
            .join("\n");
    }
    let mut grupy: Vec<(String, String, Vec<String>)> = Vec::new();
    for (etykieta, p) in sciezki {
        let p = p.trim_end_matches('/');
        if let Some(g) = grupy.iter_mut().find(|g| p.starts_with(&format!("{}/", g.1))) {
            let reszta = &p[g.1.len() + 1..];
            g.2.push(format!("{etykieta} `{reszta}/`"));
        } else {
            grupy.push((etykieta.clone(), p.to_owned(), Vec::new()));
        }
    }
    grupy
        .iter()
        .map(|(e, p, pod)| {
            let dopisek = if pod.is_empty() {
                String::new()
            } else {
                format!(": {}", pod.join(", "))
            };
            format!("- {e} `{p}`{dopisek}")
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// `mapa.render_harmonogram`: zadania cron i timery systemd usera.
pub fn render_harmonogram(cron: &[Map<String, Value>], timery: Option<&[Map<String, Value>]>, zwarty: bool) -> String {
    let mut klucze: Vec<(u8, String, String, &Map<String, Value>)> = cron
        .iter()
        .map(|z| {
            let (rodzaj, czas) = klucz_czasu(&pole_tekst(z, "kiedy"));
            (rodzaj, czas, pole_tekst(z, "nazwa"), z)
        })
        .collect();
    klucze.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then_with(|| porownaj_dec(&a.1, &b.1))
            .then_with(|| a.2.cmp(&b.2))
    });
    let mut linie: Vec<String> = Vec::new();
    for (_, _, _, z) in klucze {
        let wlaczona = z.get("wlaczona").is_none_or(|v| prawdziwa(v));
        if zwarty && !wlaczona {
            continue;
        }
        let kiedy = pole_tekst(z, "kiedy");
        let nazwa = {
            let n = pole_tekst(z, "nazwa");
            if n.is_empty() {
                let id = pole_tekst(z, "id");
                if id.is_empty() { "?".to_owned() } else { id }
            } else {
                n
            }
        };
        let mut linia = format!("- {}: {nazwa}", czas_po_polsku(&kiedy));
        let agent = pole_tekst(z, "agent");
        if zwarty {
            if !agent.is_empty() && agent != "jarvo" {
                linia.push_str(&format!(" ({agent})"));
            }
            linie.push(linia);
            continue;
        }
        let mut dodatki: Vec<String> = Vec::new();
        if !agent.is_empty() {
            dodatki.push(format!("`{agent}`"));
        }
        if !wlaczona {
            dodatki.push("wstrzymana".to_owned());
        }
        let gdzie = dostarczanie(&pole_tekst(z, "dostarczanie"));
        if !gdzie.is_empty() {
            dodatki.push(gdzie);
        }
        if !dodatki.is_empty() {
            linia.push_str(&format!(" ({})", dodatki.join(", ")));
        }
        linie.push(linia);
    }
    if let Some(t) = timery
        && !t.is_empty()
        && !zwarty
    {
        linie.push("- timery systemd usera (poza Hermesem):".to_owned());
        for timer in t {
            let opis = ["opis", "usluga_opis"]
                .iter()
                .filter_map(|k| timer.get(*k).filter(|v| prawdziwa(*v)).map(tekst_pythona))
                .collect::<Vec<_>>()
                .join(" · ");
            let nazwa = match timer.get("nazwa") {
                Some(v) => tekst_pythona(v),
                None => "None".to_owned(),
            };
            let kiedy = pole_tekst(timer, "kiedy");
            let mut linia = format!("  - `{nazwa}` {kiedy}");
            if !opis.is_empty() {
                linia.push_str(&format!(": {opis}"));
            }
            linie.push(linia);
        }
    }
    linie.join("\n")
}

/// `mapa.render_agenci`: agenci z fleet.json (emoji, nazwa, profil, uchwyt, rola).
pub fn render_agenci(agenci: &[Map<String, Value>]) -> String {
    let mut linie = Vec::new();
    for a in agenci {
        let name = a.get("name").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        let nazwa = wartosc_prawdziwa(a, "short")
            .or_else(|| wartosc_prawdziwa(a, "title"))
            .unwrap_or_else(|| name.clone());
        let uchwyt = match a.get("handle").filter(|v| prawdziwa(*v)) {
            Some(h) => format!(", `@{}`", tekst_pythona(h)),
            None => String::new(),
        };
        let etykieta = match a.get("hub").filter(|v| prawdziwa(*v)) {
            Some(h) => format!("[[{}|{nazwa}]]", tekst_pythona(h)),
            None => nazwa,
        };
        let opis_raw = a
            .get("description")
            .filter(|v| prawdziwa(*v))
            .map(tekst_pythona)
            .unwrap_or_default();
        let opis = system::py_split(&opis_raw).collect::<Vec<_>>().join(" ");
        let emoji = match a.get("emoji") {
            Some(v) => tekst_pythona(v),
            None => String::new(),
        };
        linie.push(format!("- {emoji} {etykieta} (`{name}`{uchwyt}): {opis}").replace("-  ", "- "));
    }
    linie.join("\n")
}

fn nazwy_skillow(a: &Map<String, Value>, klucz: &str) -> Vec<String> {
    match a.get(klucz) {
        Some(Value::Array(lista)) => lista
            .iter()
            .filter_map(|s| s.as_object().and_then(|o| o.get("name")).map(tekst_pythona))
            .collect(),
        _ => Vec::new(),
    }
}

/// `mapa.render_skille`: liczby i nazwy skilli agenta: własne, wspólne floty, zewnętrzne.
pub fn render_skille(agenci: &[Map<String, Value>]) -> String {
    let mut linie = Vec::new();
    for a in agenci {
        let wlasne = nazwy_skillow(a, "skills");
        let wsp = nazwy_skillow(a, "shared_skills");
        let zewn: Vec<String> = match a.get("external_skills") {
            Some(Value::Array(lista)) if !lista.is_empty() => lista.iter().map(tekst_pythona).collect(),
            _ => Vec::new(),
        };
        let razem = wlasne.len() + wsp.len() + zewn.len();
        let czesci = [
            if wlasne.is_empty() {
                String::new()
            } else {
                format!(
                    "własne: {}",
                    wlasne.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                )
            },
            if wsp.is_empty() {
                String::new()
            } else {
                format!(
                    "wspólne: {}",
                    wsp.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                )
            },
            if zewn.is_empty() {
                String::new()
            } else {
                format!(
                    "zewnętrzne: {}",
                    zewn.iter().map(|n| format!("`{n}`")).collect::<Vec<_>>().join(", ")
                )
            },
        ];
        let nazwa =
            wartosc_prawdziwa(a, "short").unwrap_or_else(|| a.get("name").map(tekst_pythona).unwrap_or_default());
        let joined = czesci
            .iter()
            .filter(|c| !c.is_empty())
            .cloned()
            .collect::<Vec<_>>()
            .join("; ");
        linie.push(format!("- {nazwa} ({razem}): {joined}"));
    }
    linie.join("\n")
}

/// `mapa.render_arsenal`: zasoby z `fleet/arsenal.md` (sekcja „## Zasoby”), dosłownie po jednym wpisie w linii.
pub fn render_arsenal(arsenal: &str) -> String {
    let Some(head) = RE_ARSENAL.find(arsenal) else {
        return String::new();
    };
    let reszta = &arsenal[head.end()..];
    let end = RE_NAGLOWEK.find(reszta).map_or(reszta.len(), |m| m.start());
    let tresc = &reszta[..end];
    linie(tresc)
        .into_iter()
        .filter(|l| l.starts_with("- "))
        .map(|l| l.trim_end_matches(system::py_isspace).to_owned())
        .collect::<Vec<_>>()
        .join("\n")
}

fn blok_gen(nazwa: &str, tresc: &str, zrodlo: &str) -> String {
    let naglowek = if zrodlo.is_empty() {
        String::new()
    } else {
        format!("_Stan z {zrodlo}._\n")
    };
    let tresc = system::py_strip(tresc);
    let tresc = if tresc.is_empty() { "_brak danych_" } else { tresc };
    format!("<!-- Jarvo:GEN {nazwa} -->\n{naglowek}{tresc}\n<!-- /Jarvo:GEN {nazwa} -->")
}

fn wstaw_gen(
    nazwa_sekcji: &str,
    tekst: &str,
    generowane: &BTreeMap<String, String>,
    zrodla: Option<&BTreeMap<String, String>>,
) -> String {
    let mut uzyte: HashSet<String> = HashSet::new();
    let mut out = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    let mut pos = 0usize;
    while let Some(open) = GEN_OPEN_RE.captures(&tekst[pos..]) {
        let Some(cale) = open.get(0) else {
            break;
        };
        let open_start = pos + cale.start();
        let open_end = pos + cale.end();
        let nazwa = open.get(1).map_or("", |m| m.as_str()).to_owned();
        let close = format!("<!-- /Jarvo:GEN {nazwa} -->");
        if let Some(rel) = tekst[open_end..].find(&close) {
            let close_end = open_end + rel + close.len();
            out.push_str(&tekst[ostatni..open_start]);
            uzyte.insert(nazwa.clone());
            let tresc = generowane.get(&nazwa).map(String::as_str).unwrap_or("");
            let zrodlo = zrodla.and_then(|z| z.get(&nazwa)).map(String::as_str).unwrap_or("");
            out.push_str(&blok_gen(&nazwa, tresc, zrodlo));
            ostatni = close_end;
            pos = close_end;
        } else {
            pos = open_start + 1;
        }
    }
    out.push_str(&tekst[ostatni..]);
    let mut wynik = out;
    for (nazwa, sekcja) in SEKCJA_GEN {
        if sekcja == nazwa_sekcji
            && !uzyte.contains(nazwa)
            && let Some(tresc) = generowane.get(nazwa).filter(|t| !t.is_empty())
        {
            let zrodlo = zrodla.and_then(|z| z.get(nazwa)).map(String::as_str).unwrap_or("");
            wynik = format!("{}\n\n{}", wynik.trim_end_matches('\n'), blok_gen(nazwa, tresc, zrodlo));
        }
    }
    wynik
}

fn usun_rdzen_newlines(tekst: &str) -> String {
    let mut out = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    let mut pos = 0usize;
    while let Some(rel) = tekst[pos..].find(RDZEN_OPEN) {
        let open_start = pos + rel;
        let open_end = open_start + RDZEN_OPEN.len();
        let Some(rel_close) = tekst[open_end..].find(RDZEN_CLOSE) else {
            pos = open_start + 1;
            continue;
        };
        let close_start = open_end + rel_close;
        let close_end = close_start + RDZEN_CLOSE.len();
        out.push_str(&tekst[ostatni..open_start]);
        out.push_str(tekst[open_end..close_start].trim_matches('\n'));
        ostatni = close_end;
        pos = close_end;
    }
    out.push_str(&tekst[ostatni..]);
    out
}

fn bloki_rdzen(tekst: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut pos = 0usize;
    while let Some(rel) = tekst[pos..].find(RDZEN_OPEN) {
        let open_start = pos + rel;
        let open_end = open_start + RDZEN_OPEN.len();
        let Some(rel_close) = tekst[open_end..].find(RDZEN_CLOSE) else {
            pos = open_start + 1;
            continue;
        };
        let close_start = open_end + rel_close;
        let close_end = close_start + RDZEN_CLOSE.len();
        let wewnatrz = system::py_strip(&tekst[open_end..close_start]);
        if !wewnatrz.is_empty() {
            out.push(wewnatrz.to_owned());
        }
        pos = close_end;
    }
    out
}

/// `mapa.notatka`: treść notatki „od A do Z” agenta (bez frontmatteru).
pub fn notatka(
    mapa_repo: &str,
    mapa_nakladka: Option<&str>,
    generowane: &BTreeMap<String, String>,
    zrodla: Option<&BTreeMap<String, String>>,
    tytul: &str,
) -> String {
    let mut czesci: Vec<String> = vec![
        format!("# {tytul}\n"),
        "**Jedno źródło prawdy o mnie: kim jestem, dla kogo i po co pracuję, co robię, co mogę, czego nie robię bez zgody, zespół, gdzie co jest, kiedy, jak działa mój mózg i jak się poprawiam. Skrót (rdzeń) mam w prompcie; tu szczegóły, sekcja po sekcji.**\n"
            .to_owned(),
    ];
    for (nazwa, tekst) in zloz(mapa_repo, mapa_nakladka) {
        let tekst = usun_rdzen_newlines(&tekst);
        let wstawiony = wstaw_gen(&nazwa, &tekst, generowane, zrodla);
        czesci.push(format!("## {nazwa}\n{}\n", system::py_strip(&wstawiony)));
    }
    czesci.join("\n")
}

/// `mapa.rdzen`: rdzeń mapy do promptu Jarva.
pub fn rdzen(
    mapa_repo: &str,
    mapa_nakladka: Option<&str>,
    cron: &[Map<String, Value>],
    sciezki: &[(String, String)],
) -> String {
    let gen_sciezki = if sciezki.is_empty() {
        String::new()
    } else {
        render_sciezki(sciezki, true)
    };
    let gen_harmonogram = if cron.is_empty() {
        String::new()
    } else {
        render_harmonogram(cron, None, true)
    };
    let generowane = [
        ("sciezki", gen_sciezki.as_str()),
        ("harmonogram", gen_harmonogram.as_str()),
    ];
    let mut out = Vec::new();
    for (nazwa, tekst) in zloz(mapa_repo, mapa_nakladka) {
        let mut linie = bloki_rdzen(&tekst);
        for (n, g) in generowane {
            if SEKCJA_GEN.iter().any(|(k, s)| *k == n && *s == nazwa.as_str()) && !g.is_empty() {
                linie.push(g.to_owned());
            }
        }
        if !linie.is_empty() {
            out.push(format!("### {nazwa}\n{}", linie.join("\n")));
        }
    }
    out.join("\n\n")
}

/// `mapa.zadania_cron_profili`: zadania cron Hermesa wszystkich profili (`<profile>/<agent>/cron/jobs.json`).
pub fn zadania_cron_profili(profile: &Path) -> Vec<Map<String, Value>> {
    let Ok(wpisy) = fs::read_dir(profile) else {
        return Vec::new();
    };
    let mut pliki: Vec<PathBuf> = Vec::new();
    for w in wpisy.flatten() {
        let jobs = w.path().join("cron").join("jobs.json");
        if jobs.exists() {
            pliki.push(jobs);
        }
    }
    pliki.sort_by_key(|p| jarvo_rdzen::fundament::sciezka::tekst_sciezki(p));
    let mut out = Vec::new();
    for plik in pliki {
        let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) else {
            continue;
        };
        let Ok(dane) = serde_json::from_str::<Value>(&tekst) else {
            continue;
        };
        let Some(lista) = dane.get("jobs").unwrap_or(&dane).as_array() else {
            continue;
        };
        for z in lista {
            let Some(z) = z.as_object() else {
                continue;
            };
            let h = z.get("schedule");
            let mut kiedy = match h {
                Some(Value::Object(hm)) => wartosc_prawdziwa(hm, "expr")
                    .or_else(|| wartosc_prawdziwa(hm, "display"))
                    .unwrap_or_default(),
                Some(v) => str_or_empty(Some(v)),
                None => String::new(),
            };
            if let Some(Value::Object(hm)) = h {
                let interwal = hm
                    .get("kind")
                    .is_some_and(|k| matches!(k, Value::String(s) if s.as_str() == "interval"));
                if interwal && let Some(minuty) = hm.get("minutes").filter(|v| prawdziwa(*v)) {
                    kiedy = format!("every {}m", tekst_pythona(minuty));
                }
            }
            let nazwa = wartosc_prawdziwa(z, "name")
                .or_else(|| wartosc_prawdziwa(z, "id"))
                .unwrap_or_default();
            let agent = plik
                .parent()
                .and_then(|p| p.parent())
                .and_then(|p| p.file_name())
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let wlaczona = z.get("enabled").is_none_or(|v| prawdziwa(v))
                && !matches!(z.get("state"), Some(Value::String(s)) if s.as_str() == "paused");
            let dostarczanie = str_or_empty(z.get("deliver"));
            let mut obj = Map::new();
            obj.insert("nazwa".to_owned(), Value::String(nazwa));
            obj.insert("kiedy".to_owned(), Value::String(kiedy));
            obj.insert("agent".to_owned(), Value::String(agent));
            obj.insert("wlaczona".to_owned(), Value::Bool(wlaczona));
            obj.insert("dostarczanie".to_owned(), Value::String(dostarczanie));
            out.push(obj);
        }
    }
    out
}

fn systemctl_show(program: &OsStr, cel: &OsStr, pola: &[&str]) -> Option<String> {
    let mut cmd = Command::new(program);
    cmd.arg("--user").arg("show").arg(cel);
    for p in pola {
        cmd.arg("-p").arg(p);
    }
    let out = proces::proba(&mut cmd, Duration::from_secs(5)).ok()??;
    Some(proces::tekst(&out.stdout))
}

fn kalendarz_po_polsku(spec: &str) -> String {
    if let Some(m) = RE_KAL_DZIENNIE.captures(spec) {
        return format!(
            "codziennie {}:{}",
            m.get(1).map_or("", |x| x.as_str()),
            m.get(2).map_or("", |x| x.as_str())
        );
    }
    if let Some(m) = RE_KAL_GODZINA.captures(spec) {
        return format!("co godzinę o :{}", m.get(1).map_or("", |x| x.as_str()));
    }
    if let Some(m) = RE_KAL_MIN.captures(spec) {
        let n = m
            .get(1)
            .and_then(|x| liczba_normalna(x.as_str()))
            .unwrap_or_else(|| "0".to_owned());
        return format!("co {n} min");
    }
    format!("`{spec}`")
}

/// `mapa.timery_systemd`: timery usera z plikiem w ~/.config/systemd/user (bez systemowych z /usr/lib).
pub fn timery_systemd(katalog_user: Option<&Path>) -> Vec<Map<String, Value>> {
    let Some(systemctl) = system::ktory(OsStr::new("systemctl"), None) else {
        return Vec::new();
    };
    let katalog = match katalog_user {
        Some(k) => k.to_path_buf(),
        None => match system::dom() {
            Ok(d) => d.join(".config").join("systemd").join("user"),
            Err(_) => return Vec::new(),
        },
    };
    if !katalog.is_dir() {
        return Vec::new();
    }
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&katalog) {
        for w in wpisy.flatten() {
            if w.file_name().to_string_lossy().ends_with(".timer") {
                pliki.push(w.path());
            }
        }
    }
    pliki.sort_by_key(|p| jarvo_rdzen::fundament::sciezka::tekst_sciezki(p));
    let katalog_str = jarvo_rdzen::fundament::sciezka::tekst_sciezki(&katalog);
    let mut out = Vec::new();
    for plik in pliki {
        let Some(nazwa_pliku) = plik.file_name() else {
            continue;
        };
        let Some(stdout) = systemctl_show(
            &systemctl,
            nazwa_pliku,
            &[
                "Description",
                "FragmentPath",
                "TimersCalendar",
                "TimersMonotonic",
                "Unit",
            ],
        ) else {
            continue;
        };
        let mut pola: Map<String, Value> = Map::new();
        for linia in linie(&stdout) {
            let (k, v) = match linia.split_once('=') {
                Some((k, v)) => (k, v),
                None => (linia, ""),
            };
            let nowa = match pola.get(k).and_then(Value::as_str) {
                Some(stara) => format!("{stara} ; {v}"),
                None => v.to_owned(),
            };
            pola.insert(k.to_owned(), Value::String(nowa));
        }
        let fragment = pola.get("FragmentPath").and_then(Value::as_str).unwrap_or("");
        if !fragment.starts_with(&katalog_str) {
            continue;
        }
        let cal = pola.get("TimersCalendar").and_then(Value::as_str).unwrap_or("");
        let mono = pola.get("TimersMonotonic").and_then(Value::as_str).unwrap_or("");
        let mut kiedy = String::new();
        if let Some(m) = RE_ON_CALENDAR.captures(cal) {
            kiedy = kalendarz_po_polsku(system::py_strip(m.get(1).map_or("", |x| x.as_str())));
        } else if let Some(m) = RE_ON_ACTIVE.captures(mono) {
            let surowy = system::py_strip(m.get(1).map_or("", |x| x.as_str()));
            kiedy = format!("co {}", RE_MONOTONIC.replace_all(surowy, "${1} ${2}"));
        }
        let mut usluga_opis = String::new();
        if let Some(unit) = pola.get("Unit").filter(|v| prawdziwa(*v)) {
            let unit_s = tekst_pythona(unit);
            if let Some(stdout_u) = systemctl_show(&systemctl, OsStr::new(&unit_s), &["Description"]) {
                let stripped = system::py_strip(&stdout_u);
                usluga_opis = stripped.split_once('=').map_or("", |(_, v)| v).to_owned();
            }
        }
        let opis = pola.get("Description").map(tekst_pythona).unwrap_or_default();
        let usluga_opis = if !usluga_opis.is_empty() && usluga_opis != opis {
            usluga_opis
        } else {
            String::new()
        };
        let nazwa = plik
            .file_stem()
            .map(|s| s.to_string_lossy().into_owned())
            .unwrap_or_default();
        let mut obj = Map::new();
        obj.insert("nazwa".to_owned(), Value::String(nazwa));
        obj.insert("kiedy".to_owned(), Value::String(kiedy));
        obj.insert("opis".to_owned(), Value::String(opis));
        obj.insert("usluga_opis".to_owned(), Value::String(usluga_opis));
        out.push(obj);
    }
    out
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;
    use std::sync::atomic::{AtomicUsize, Ordering as AtOrdering};

    static LICZNIK: AtomicUsize = AtomicUsize::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn nowy(nazwa: &str) -> Self {
            let n = LICZNIK.fetch_add(1, AtOrdering::SeqCst);
            let p = std::env::temp_dir().join(format!(
                "jarvo-mapa-{}-{}-{}-{}",
                nazwa,
                std::process::id(),
                n,
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos())
                    .unwrap_or(0)
            ));
            fs::create_dir_all(&p).expect("katalog testowy");
            Self(p)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn obiekt(pary: &[(&str, Value)]) -> Map<String, Value> {
        let mut m = Map::new();
        for (k, v) in pary {
            m.insert((*k).to_owned(), v.clone());
        }
        m
    }

    #[test]
    fn sekcje_duplikaty_i_brzegi() {
        let tekst = "wstęp\n## Kim jestem\nPierwsza.\n## Kim jestem\nDruga.\n## Własna\nTreść\n";
        assert_eq!(
            sekcje(Some(tekst)),
            vec![
                ("Kim jestem".to_owned(), "Pierwsza.\n\nDruga.".to_owned()),
                ("Własna".to_owned(), "Treść".to_owned()),
            ]
        );
        assert_eq!(sekcje(Some("## Bez nowej linii")), Vec::<(String, String)>::new());
        assert_eq!(
            sekcje(Some("## A\n\n## A\nx\n")),
            vec![("A".to_owned(), "\n\nx".to_owned())]
        );
        assert_eq!(sekcje(Some("## A\r\nx\r\n")), vec![("A".to_owned(), "x\r".to_owned())]);
        assert_eq!(sekcje(None), Vec::<(String, String)>::new());
    }

    #[test]
    fn zloz_kolejnosc_i_nakladka() {
        let repo = "## Kiedy\nrepo\n## Własna\nr\n## Kim jestem\n\n";
        let nakl = "## Kiedy\nnakładka\n## Druga\nd\n";
        assert_eq!(
            zloz(repo, Some(nakl)),
            vec![
                ("Kiedy".to_owned(), "repo\n\nnakładka".to_owned()),
                ("Własna".to_owned(), "r".to_owned()),
                ("Druga".to_owned(), "d".to_owned()),
            ]
        );
        assert_eq!(
            zloz(repo, None),
            vec![
                ("Kiedy".to_owned(), "repo".to_owned()),
                ("Własna".to_owned(), "r".to_owned()),
            ]
        );
    }

    #[test]
    fn czas_po_polsku_wszystkie_przypadki() {
        assert_eq!(czas_po_polsku("every 30m"), "co 30 min");
        assert_eq!(czas_po_polsku("15 minutes"), "co 15 min");
        assert_eq!(czas_po_polsku("5h"), "co 5 h");
        assert_eq!(czas_po_polsku("every 1d"), "codziennie");
        assert_eq!(czas_po_polsku("2 days"), "co 2 dni");
        assert_eq!(czas_po_polsku("50 7 * * *"), "codziennie 07:50");
        assert_eq!(czas_po_polsku("05 07 * * *"), "codziennie 07:05");
        assert_eq!(czas_po_polsku("50 18 * * 0"), "niedziela 18:50");
        assert_eq!(czas_po_polsku("40 8 * * 1-6"), "od poniedziałku do soboty 08:40");
        assert_eq!(czas_po_polsku("30 6 * * 1,3"), "poniedziałek i środa 06:30");
        assert_eq!(czas_po_polsku("20 9 1 * *"), "1. dnia miesiąca 09:20");
        assert_eq!(czas_po_polsku("20 9 01 * *"), "1. dnia miesiąca 09:20");
        assert_eq!(czas_po_polsku("5 4 1-5 * *"), "`5 4 1-5 * *`");
        assert_eq!(czas_po_polsku("abc   def"), "`abc def`");
        assert_eq!(czas_po_polsku(""), "``");
    }

    #[test]
    fn harmonogram_sortowanie_wstrzymane_i_timery() {
        let cron = vec![
            obiekt(&[
                ("nazwa", json!("stary")),
                ("kiedy", json!("0 8 * * *")),
                ("agent", json!("web")),
                ("wlaczona", json!(false)),
                ("dostarczanie", json!("")),
            ]),
            obiekt(&[
                ("nazwa", json!("co15")),
                ("kiedy", json!("every 15m")),
                ("agent", json!("web")),
                ("wlaczona", json!(true)),
                ("dostarczanie", json!("local, telegram:123")),
            ]),
            obiekt(&[
                ("nazwa", json!("poranny")),
                ("kiedy", json!("50 7 * * *")),
                ("agent", json!("jarvo")),
                ("wlaczona", json!(true)),
                ("dostarczanie", json!("local")),
            ]),
            obiekt(&[
                ("nazwa", json!("b")),
                ("kiedy", json!("0 8 * * *")),
                ("agent", json!("web")),
                ("wlaczona", json!(true)),
                ("dostarczanie", json!("")),
            ]),
            obiekt(&[
                ("nazwa", json!("a")),
                ("kiedy", json!("0 8 * * *")),
                ("agent", json!("web")),
                ("wlaczona", json!(true)),
                ("dostarczanie", json!("")),
            ]),
        ];
        let zwarty = render_harmonogram(&cron, None, true);
        assert_eq!(
            zwarty,
            "- co 15 min: co15 (web)\n- codziennie 07:50: poranny\n- codziennie 08:00: a (web)\n- codziennie 08:00: b (web)"
        );
        let pelny = render_harmonogram(&cron, None, false);
        assert_eq!(
            pelny,
            "- co 15 min: co15 (`web`, panel, telegram)\n- codziennie 07:50: poranny (`jarvo`, panel)\n- codziennie 08:00: a (`web`)\n- codziennie 08:00: b (`web`)\n- codziennie 08:00: stary (`web`, wstrzymana)"
        );
        let timery = vec![
            obiekt(&[
                ("nazwa", json!("t1")),
                ("kiedy", json!("codziennie 06:00")),
                ("opis", json!("Opis timera")),
                ("usluga_opis", json!("Opis usługi")),
            ]),
            obiekt(&[
                ("nazwa", json!("t2")),
                ("kiedy", json!("")),
                ("opis", json!("")),
                ("usluga_opis", json!("")),
            ]),
        ];
        let z_timerami = render_harmonogram(&cron, Some(timery.as_slice()), false);
        assert!(z_timerami.ends_with(
            "- timery systemd usera (poza Hermesem):\n  - `t1` codziennie 06:00: Opis timera · Opis usługi\n  - `t2` "
        ));
        assert!(!render_harmonogram(&cron, Some(timery.as_slice()), true).contains("timery systemd"));
    }

    #[test]
    fn sciezki_zwykle_i_zwarte() {
        let sciezki = vec![
            ("dane Jarva".to_owned(), "/x/jarvo".to_owned()),
            ("skarbiec".to_owned(), "/x/jarvo/knowledge/".to_owned()),
            ("misje".to_owned(), "/x/jarvo/missions".to_owned()),
            ("obce".to_owned(), "/x/jarvo2".to_owned()),
            ("stan".to_owned(), "/x/jarvo/state".to_owned()),
        ];
        assert_eq!(
            render_sciezki(&sciezki, true),
            "- dane Jarva `/x/jarvo`: skarbiec `knowledge/`, misje `missions/`, stan `state/`\n- obce `/x/jarvo2`"
        );
        assert_eq!(
            render_sciezki(&sciezki, false),
            "- dane Jarva: `/x/jarvo`\n- skarbiec: `/x/jarvo/knowledge/`\n- misje: `/x/jarvo/missions`\n- obce: `/x/jarvo2`\n- stan: `/x/jarvo/state`"
        );
    }

    #[test]
    fn agenci_skille_i_arsenal() {
        let agenci = vec![
            obiekt(&[
                ("name", json!("jarvo-web")),
                ("short", json!("Web")),
                ("handle", json!("web")),
                ("hub", json!("agenci/jarvo-web/_hub-web")),
                ("description", json!("  Agent   web \n zadań ")),
                ("emoji", json!("🌐")),
            ]),
            obiekt(&[
                ("name", json!("jarvo-bez")),
                ("title", json!("Bez")),
                ("description", json!("Rola")),
            ]),
            obiekt(&[
                ("name", json!("jarvo-brak")),
                ("short", json!("Brak")),
                ("hub", json!("")),
            ]),
        ];
        assert_eq!(
            render_agenci(&agenci),
            "- 🌐 [[agenci/jarvo-web/_hub-web|Web]] (`jarvo-web`, `@web`): Agent web zadań\n- Bez (`jarvo-bez`): Rola\n- Brak (`jarvo-brak`): "
        );
        let do_skilli = vec![
            obiekt(&[
                ("name", json!("jarvo-web")),
                ("short", json!("Web")),
                ("skills", json!([{"name": "intake"}, {"name": "schemat"}])),
                ("shared_skills", json!([{"name": "graf"}])),
                ("external_skills", json!(["ext1", "ext2"])),
            ]),
            obiekt(&[("name", json!("jarvo-bez")), ("short", json!("Bez"))]),
        ];
        assert_eq!(
            render_skille(&do_skilli),
            "- Web (5): własne: `intake`, `schemat`; wspólne: `graf`; zewnętrzne: `ext1`, `ext2`\n- Bez (0): "
        );
        let arsenal = "## Zasoby\n- GPU\n- Konto  \n\n## Inne\n- Nie\n";
        assert_eq!(render_arsenal(arsenal), "- GPU\n- Konto");
        assert_eq!(render_arsenal("## Inne\n- Nie\n"), "");
        assert_eq!(render_arsenal("## Zasoby\n  - Nie\n- Tak\n"), "- Tak");
    }

    #[test]
    fn notatka_bloki_gen_i_rdzen() {
        let mapa = "## Kim jestem\n<!-- Jarvo:RDZEN -->\n- rdzeń\n<!-- /Jarvo:RDZEN -->\nzwykły tekst\n\
## Gdzie co jest\nbez znacznika\n\
## Kiedy\nbez znacznika\n\
## Zespół\n<!-- Jarvo:GEN agenci -->\nstare\n<!-- /Jarvo:GEN agenci -->\n<!-- Jarvo:GEN skille -->\n<!-- /Jarvo:GEN skille -->\n";
        let nakl = "## Kim jestem\nnakładka\n";
        let mut generowane = BTreeMap::new();
        generowane.insert("agenci".to_owned(), "A".to_owned());
        generowane.insert("skille".to_owned(), "S".to_owned());
        generowane.insert("sciezki".to_owned(), "Ś".to_owned());
        generowane.insert("harmonogram".to_owned(), "H".to_owned());
        let mut zrodla = BTreeMap::new();
        zrodla.insert("agenci".to_owned(), "źródło A".to_owned());
        zrodla.insert("sciezki".to_owned(), "tej instalacji, 2026-01-01".to_owned());
        let n = notatka(mapa, Some(nakl), &generowane, Some(&zrodla), "Tytuł");
        assert!(n.starts_with("# Tytuł\n\n**Jedno źródło prawdy o mnie:"));
        assert!(n.contains("## Kim jestem\n- rdzeń\nzwykły tekst\n\nnakładka\n"));
        assert!(n.contains("## Gdzie co jest\nbez znacznika\n\n<!-- Jarvo:GEN sciezki -->\n_Stan z tej instalacji, 2026-01-01._\nŚ\n<!-- /Jarvo:GEN sciezki -->\n"));
        assert!(n.contains(
            "## Kiedy\nbez znacznika\n\n<!-- Jarvo:GEN harmonogram -->\nH\n<!-- /Jarvo:GEN harmonogram -->\n"
        ));
        assert!(n.contains("## Zespół\n<!-- Jarvo:GEN agenci -->\n_Stan z źródło A._\nA\n<!-- /Jarvo:GEN agenci -->\n<!-- Jarvo:GEN skille -->\nS\n<!-- /Jarvo:GEN skille -->\n"));
        assert!(!n.contains("stare"));
        assert!(!n.contains("Jarvo:RDZEN"));

        let mut gen_brak = BTreeMap::new();
        gen_brak.insert("agenci".to_owned(), String::new());
        let pusta = notatka(
            "## Zespół\n<!-- Jarvo:GEN agenci -->\nx\n<!-- /Jarvo:GEN agenci -->\n",
            None,
            &gen_brak,
            Some(&zrodla),
            "T",
        );
        assert!(
            pusta.contains("<!-- Jarvo:GEN agenci -->\n_Stan z źródło A._\n_brak danych_\n<!-- /Jarvo:GEN agenci -->")
        );

        let cron = vec![obiekt(&[
            ("nazwa", json!("poranny")),
            ("kiedy", json!("50 7 * * *")),
            ("agent", json!("web")),
            ("wlaczona", json!(true)),
        ])];
        let sciezki = vec![("skarbiec".to_owned(), "/x/knowledge".to_owned())];
        let r = rdzen(mapa, None, &cron, &sciezki);
        assert_eq!(
            r,
            "### Kim jestem\n- rdzeń\n\n### Gdzie co jest\n- skarbiec `/x/knowledge`\n\n### Kiedy\n- codziennie 07:50: poranny (web)"
        );
        assert_eq!(tokeny(""), 0);
        assert_eq!(tokeny("abc"), 0);
        assert_eq!(tokeny("abcd"), 1);
        assert_eq!(tokeny("abcdefg"), 2);
    }

    #[test]
    fn cron_profili_i_kalendarz() {
        let temp = Temp::nowy("cron");
        let profile = temp.sciezka().join("profiles");
        let alfa = profile.join("alfa").join("cron");
        let beta = profile.join("beta").join("cron");
        let zly = profile.join("zly").join("cron");
        fs::create_dir_all(&alfa).unwrap();
        fs::create_dir_all(&beta).unwrap();
        fs::create_dir_all(&zly).unwrap();
        fs::write(
            alfa.join("jobs.json"),
            r#"{"jobs": [
                {"id": "j1", "name": "Poranny", "schedule": {"kind": "cron", "expr": "50 7 * * *"}, "enabled": true, "deliver": "local"},
                {"name": "Pauza", "schedule": {"kind": "cron", "display": "coś"}, "enabled": true, "state": "paused", "deliver": "telegram:123"},
                {"id": "j3", "schedule": {"kind": "interval", "minutes": 15}, "enabled": false, "deliver": ""},
                {"name": "Wyłączony", "schedule": "every 2h", "enabled": 0}
            ]}"#,
        )
        .unwrap();
        fs::write(beta.join("jobs.json"), r#"[{"name": "Z", "schedule": "0 8 * * *"}]"#).unwrap();
        fs::write(zly.join("jobs.json"), "{").unwrap();
        let zadania = zadania_cron_profili(&profile);
        let prosto = |m: &Map<String, Value>| {
            [
                pole_tekst(m, "nazwa"),
                pole_tekst(m, "kiedy"),
                pole_tekst(m, "agent"),
                m.get("wlaczona")
                    .and_then(Value::as_bool)
                    .map(|b| if b { "1" } else { "0" })
                    .unwrap_or("?")
                    .to_owned(),
                pole_tekst(m, "dostarczanie"),
            ]
            .into_iter()
            .collect::<Vec<_>>()
            .join("|")
        };
        assert_eq!(
            zadania.iter().map(prosto).collect::<Vec<_>>(),
            vec![
                "Poranny|50 7 * * *|alfa|1|local",
                "Pauza|coś|alfa|0|telegram:123",
                "j3|every 15m|alfa|0|",
                "Wyłączony|every 2h|alfa|0|",
                "Z|0 8 * * *|beta|1|",
            ]
        );
        assert_eq!(kalendarz_po_polsku("*-*-* 06:30:00"), "codziennie 06:30");
        assert_eq!(kalendarz_po_polsku("*-*-* *:15:00"), "co godzinę o :15");
        assert_eq!(kalendarz_po_polsku("*-*-* *:00/5:00"), "co 5 min");
        assert_eq!(kalendarz_po_polsku("*-*-* *:0/10:00"), "co 10 min");
        assert_eq!(kalendarz_po_polsku("Mon *-*-* 06:00:00"), "`Mon *-*-* 06:00:00`");
        assert!(timery_systemd(Some(&temp.sciezka().join("brak"))).is_empty());
    }
}
