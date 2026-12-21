//! `wiedza/mapa.py` w części używanej przez build: sekcje mapy, rdzeń promptu (bloki RDZEN i zwarte GEN),
//! harmonogram i ścieżki po polsku.

use std::sync::LazyLock;

use regex::Regex;
use serde_json::Value;

use jarvo_rdzen::system::py_strip;

use crate::util::{jako_tekst, pole, pole_or_tekst, prawda};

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
const SEKCJA_GEN: [(&str, &str); 5] = [
    ("agenci", "Zespół"),
    ("skille", "Zespół"),
    ("arsenal", "Co mogę"),
    ("sciezki", "Gdzie co jest"),
    ("harmonogram", "Kiedy"),
];
const GEN_W_RDZENIU: [&str; 2] = ["sciezki", "harmonogram"];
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

static RE_INTERVAL: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(?:every )?(\d+)\s*(m|min|minutes?|h|hours?|d|days?)$").expect("wzorzec interwału")
});
static RE_DNI_RANGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d)-(\d)$").expect("wzorzec dni"));
static RE_DNI_LISTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d(,\d)+$").expect("wzorzec listy dni"));

/// `mapa.sekcje(tekst)`: sekcje `## ` w kolejności pliku (nazwa → treść bez nagłówka).
fn sekcje(tekst: &str) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = Vec::new();
    let mut biezaca: Option<String> = None;
    let mut tresc: Vec<&str> = Vec::new();
    let dodaj = |nazwa: Option<String>, tresc: &mut Vec<&str>, out: &mut Vec<(String, String)>| {
        if let Some(n) = nazwa {
            let t = tresc.join("\n");
            let t = t.trim_matches('\n').to_owned();
            if let Some((_, stara)) = out.iter_mut().find(|(k, _)| k.as_str() == n.as_str()) {
                if !stara.is_empty() {
                    stara.push_str("\n\n");
                }
                stara.push_str(&t);
            } else {
                out.push((n, t));
            }
        }
        tresc.clear();
    };
    for linia in tekst.split_inclusive('\n') {
        let bez_konca = linia.trim_end_matches(['\n', '\r']);
        if let Some(nazwa) = bez_konca.strip_prefix("## ") {
            dodaj(biezaca.take(), &mut tresc, &mut out);
            biezaca = Some(nazwa.trim().to_owned());
            continue;
        }
        if biezaca.is_some() {
            tresc.push(bez_konca);
        }
    }
    dodaj(biezaca.take(), &mut tresc, &mut out);
    out
}

/// `mapa.zloz(mapa_repo, mapa_nakladka)`: sekcje w stałej kolejności, potem pozostałe w kolejności plików.
fn zloz(mapa_repo: &str, mapa_nakladka: &str) -> Vec<(String, String)> {
    let repo = sekcje(mapa_repo);
    let nakl = sekcje(mapa_nakladka);
    let mut kolejnosc: Vec<String> = SEKCJE.iter().map(|s| (*s).to_owned()).collect();
    for (n, _) in repo.iter().chain(nakl.iter()) {
        if !kolejnosc.contains(n) {
            kolejnosc.push(n.clone());
        }
    }
    let mut out = Vec::new();
    for nazwa in kolejnosc {
        let mut czesci = Vec::new();
        for mapa in [&repo, &nakl] {
            if let Some((_, tekst)) = mapa.iter().find(|(k, _)| *k == nazwa) {
                let t = py_strip(tekst).to_owned();
                if !t.is_empty() {
                    czesci.push(t);
                }
            }
        }
        if !czesci.is_empty() {
            out.push((nazwa, czesci.join("\n\n")));
        }
    }
    out
}

fn bloki_rdzen(tekst: &str) -> Vec<String> {
    const OPEN: &str = "<!-- Jarvo:RDZEN -->";
    const CLOSE: &str = "<!-- /Jarvo:RDZEN -->";
    let mut out = Vec::new();
    let mut reszta = tekst;
    while let Some(start) = reszta.find(OPEN) {
        let po = start + OPEN.len();
        let Some(koniec) = reszta[po..].find(CLOSE) else {
            break;
        };
        let wewnatrz = py_strip(&reszta[po..po + koniec]);
        if !wewnatrz.is_empty() {
            out.push(wewnatrz.to_owned());
        }
        reszta = &reszta[po + koniec + CLOSE.len()..];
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
    if pole.len() == 1 && pole.chars().all(|c| c.is_ascii_digit()) {
        let n = pole.parse::<usize>().unwrap_or(0);
        return DNI.get(n).copied().unwrap_or("").to_owned();
    }
    if let Some(m) = RE_DNI_RANGE.captures(pole) {
        let a: usize = m[1].parse().unwrap_or(0);
        let b: usize = m[2].parse().unwrap_or(0);
        return format!(
            "od {} do {}",
            dopelniacz(DNI.get(a).copied().unwrap_or("")),
            dopelniacz(DNI.get(b).copied().unwrap_or(""))
        );
    }
    if RE_DNI_LISTA.is_match(pole) {
        let dni: Vec<&str> = pole
            .split(',')
            .map(|x| DNI.get(x.parse::<usize>().unwrap_or(0)).copied().unwrap_or(""))
            .collect();
        if dni.len() >= 2 {
            return format!("{} i {}", dni[..dni.len() - 1].join(", "), dni[dni.len() - 1]);
        }
    }
    String::new()
}

/// `mapa.czas_po_polsku`: harmonogram zadania Hermesa po polsku.
pub fn czas_po_polsku(kiedy: &str) -> String {
    let k = kiedy.split_whitespace().collect::<Vec<_>>().join(" ");
    if let Some(m) = RE_INTERVAL.captures(&k) {
        let n: i64 = m[1].parse().unwrap_or(0);
        let j = m[2].chars().next().unwrap_or('m').to_ascii_lowercase();
        if j == 'd' {
            return if n == 1 { "codziennie".to_owned() } else { format!("co {n} dni") };
        }
        return format!("co {n} {}", if j == 'm' { "min" } else { "h" });
    }
    let pola: Vec<&str> = k.split(' ').collect();
    if pola.len() == 5
        && !pola[0].is_empty()
        && pola[0].chars().all(|c| c.is_ascii_digit())
        && !pola[1].is_empty()
        && pola[1].chars().all(|c| c.is_ascii_digit())
    {
        let minuta: i64 = pola[0].parse().unwrap_or(0);
        let godzina: i64 = pola[1].parse().unwrap_or(0);
        let godz = format!("{godzina:02}:{minuta:02}");
        let dzien_m = pola[2];
        let miesiac = pola[3];
        let dzien_t = pola[4];
        if dzien_m == "*" && miesiac == "*" {
            if dzien_t == "*" {
                return format!("codziennie {godz}");
            }
            let dni = dni_tygodnia(dzien_t);
            if !dni.is_empty() {
                return format!("{dni} {godz}");
            }
        }
        if dzien_m.chars().all(|c| c.is_ascii_digit()) && miesiac == "*" && dzien_t == "*" {
            return format!("{}. dnia miesiąca {godz}", dzien_m.parse::<i64>().unwrap_or(0));
        }
    }
    format!("`{k}`")
}

fn klucz_czasu(kiedy: &str) -> (u8, i64) {
    let pola: Vec<&str> = kiedy.split_whitespace().collect();
    if pola.len() == 5
        && !pola[0].is_empty()
        && pola[0].chars().all(|c| c.is_ascii_digit())
        && !pola[1].is_empty()
        && pola[1].chars().all(|c| c.is_ascii_digit())
    {
        let min: i64 = pola[0].parse().unwrap_or(0);
        let godz: i64 = pola[1].parse().unwrap_or(0);
        return (1, godz * 60 + min);
    }
    (0, 0)
}

fn dostarczanie(deliver: &str) -> String {
    let mut cele: Vec<String> = Vec::new();
    for c in deliver.split(',').map(|x| x.trim()).filter(|x| !x.is_empty()) {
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

/// `mapa.render_harmonogram(cron, zwarty=True)`.
pub fn render_harmonogram(cron: &[Value], zwarty: bool) -> String {
    let mut posortowane: Vec<&Value> = cron.iter().collect();
    posortowane.sort_by(|a, b| {
        let ka = klucz_czasu(&pole_or_tekst(a, "kiedy"));
        let kb = klucz_czasu(&pole_or_tekst(b, "kiedy"));
        ka.cmp(&kb).then_with(|| pole_or_tekst(a, "nazwa").cmp(&pole_or_tekst(b, "nazwa")))
    });
    let mut linie = Vec::new();
    for z in posortowane {
        let wlaczona = pole(z, "wlaczona").map(prawda).unwrap_or(true);
        if zwarty && !wlaczona {
            continue;
        }
        let kiedy = pole_or_tekst(z, "kiedy");
        let nazwa = {
            let n = pole_or_tekst(z, "nazwa");
            if n.is_empty() {
                let id = pole_or_tekst(z, "id");
                if id.is_empty() { "?".to_owned() } else { id }
            } else {
                n
            }
        };
        let mut linia = format!("- {}: {nazwa}", czas_po_polsku(&kiedy));
        let agent = pole_or_tekst(z, "agent");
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
        let gdzie = dostarczanie(&pole_or_tekst(z, "dostarczanie"));
        if !gdzie.is_empty() {
            dodatki.push(gdzie);
        }
        if !dodatki.is_empty() {
            linia.push_str(&format!(" ({})", dodatki.join(", ")));
        }
        linie.push(linia);
    }
    linie.join("\n")
}

/// `mapa.rdzen(mapa_repo, mapa_nakladka, cron, sciezki)`: rdzeń mapy do promptu Jarva.
pub fn rdzen(mapa_repo: &str, mapa_nakladka: &str, cron: &[Value], sciezki: &[(String, String)]) -> String {
    let gen_sciezki = if sciezki.is_empty() {
        String::new()
    } else {
        render_sciezki(sciezki, true)
    };
    let gen_harmonogram = if cron.is_empty() {
        String::new()
    } else {
        render_harmonogram(cron, true)
    };
    let generowane: [(&str, &str); 2] = [("sciezki", gen_sciezki.as_str()), ("harmonogram", gen_harmonogram.as_str())];
    let mut out = Vec::new();
    for (nazwa, tekst) in zloz(mapa_repo, mapa_nakladka) {
        let mut linie = bloki_rdzen(&tekst);
        for n in GEN_W_RDZENIU {
            if SEKCJA_GEN
                .iter()
                .any(|(k, s)| *k == n && *s == nazwa.as_str())
            {
                if let Some((_, g)) = generowane.iter().find(|(k, _)| *k == n) {
                    if !g.is_empty() {
                        linie.push((*g).to_owned());
                    }
                }
            }
        }
        if !linie.is_empty() {
            out.push(format!("### {nazwa}\n{}", linie.join("\n")));
        }
    }
    out.join("\n\n")
}

/// Pomocnicze: tekst wartości z pola `nazwa`/`id` do testów zgodności.
pub fn tekst_pola(v: &Value, klucz: &str) -> String {
    pole(v, klucz).map(jako_tekst).unwrap_or_default()
}
