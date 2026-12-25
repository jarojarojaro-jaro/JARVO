//! `jarvo skrypt inspiracje`: inspiracje do rodzaju filmu — prompty twórców filmów Opus 5.5 i drogi produkcji (pobierane
//! z przypiętych commitów do cache 30 dni) oraz katalog kart ujęć video-shotcraft. Port 1:1 bez Pythona i PyO3.

use crate::stock::mtime_s;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use fancy_regex::Regex as FRegex;
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json as fjson;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;

use crate::bledy::{BladSkryptu, wypisz_blad};
use crate::edytor;
use crate::narzedzia;
use crate::wideo_lib as wl;
use jarvo_fundament::wzor_py::{wzor_py, wzor_py_granice};

static SCHEMAT: LazyLock<Value> =
    LazyLock::new(|| serde_json::from_str(include_str!("schematy/inspiracje.json")).expect("schemat inspiracje.json"));

const REPO: &str = "https://github.com/yihui-dev/awesome-opus5-5-videos";
const REV: &str = "6cdcea6c01a8bb6af836746017983cff32f465cb";
const CACHE_DAYS: f64 = 30.0;
const AIM_REPO: &str = "https://github.com/guanmo-ai/awesome-ai-motion";
const AIM_REV: &str = "dff7a79b9da34dc1553634cabcae22a583ab02fc";
const ATH_REPO: &str = "https://github.com/athemeroy/awesome-opus-5-5-videos";
const ATH_REV: &str = "f0728e6fd1e5ec496815c1c7ba115bc70e3a31f9";

/// Adres pliku z przypiętego commita repo na GitHubie.
fn plik_z_repo(repo: &str, rev: &str, plik: &str) -> String {
    format!(
        "{}/{rev}/{plik}",
        repo.replace("https://github.com/", "https://raw.githubusercontent.com/")
    )
}

const AIM_KAT: [(&str, &str); 7] = [
    ("叙事短片", "stories"),
    ("产品宣传", "product"),
    ("知识讲解", "explainer"),
    ("短动效", "motion"),
    ("3D 与交互", "3d"),
    ("音乐与歌词", "music"),
    ("像素与角色", "characters"),
];

const WZORCE_EXPLAINER: &[&str] = &[
    r"\bexplain",
    r"\bhow (it|\w+) works?\b",
    r"\bwhiteboard",
    r"\beducational\b",
    r"\bexplainer\b",
];
const WZORCE_PROMO: &[&str] = &[
    r"\bproduct\b",
    r"\blaunch",
    r"\bapp\b",
    r"\bsaas\b",
    r"\blanding page\b",
    r"\bkeynote\b",
    r"\bui states?\b",
    r"\bpromo\b",
    r"\bads?\b",
    r"\bfeatures?\b",
];
const WZORCE_TYPOGRAFIA: &[&str] = &[
    r"\btypograph",
    r"\bkinetic type",
    r"\blyrics?\b",
    r"\bquotes?\b",
    r"\bmanifesto\b",
    r"\btext reveal",
    r"\bwords? (appear|fly|reveal)",
];
const WZORCE_DANE: &[&str] = &[
    r"\bcharts?\b",
    r"\binfographic",
    r"\bstatistic",
    r"\bdata[- ]driven\b",
    r"\bdata ?vi[sz]",
    r"\bgraphs?\b",
    r"\bbar chart",
    r"\bdashboard\b",
    r"\bleaderboard\b",
];
const WZORCE_LOGO: &[&str] = &[
    r"\blogo\b",
    r"\bintro\b",
    r"\bwordmark\b",
    r"\boutro\b",
    r"\bsting\b",
    r"\blower[- ]thirds?\b",
    r"\bbumper\b",
    r"\bloader\b",
];
const WZORCE_FABULA: &[&str] = &[
    r"\bstory\b",
    r"\bcharacters?\b",
    r"\bpixar\b",
    r"\bshort film\b",
    r"\bnarrative\b",
    r"\bstorybook\b",
    r"\btale\b",
    r"\bprotagonist\b",
];
const WZORCE_SCENA: &[&str] = &[
    r"\bthreejs\b",
    r"\bthree\.js\b",
    r"\b3d\b",
    r"\bwebgl\b",
    r"\bshaders?\b",
    r"\bcamera\b",
];
const WZORCE_INTERAKTYWNE: &[&str] = &[
    r"\bgames?\b",
    r"\bplayable\b",
    r"\binteractive\b",
    r"\bplayers?\b",
    r"\bgameplay\b",
];

const KATEGORIE: [(&str, &str); 10] = [
    ("otwarcie", "opening"),
    ("typografia", "typography"),
    ("wejscie-ui", "ui-entrance"),
    ("kamera", "camera"),
    ("dane", "data"),
    ("interakcja", "interaction"),
    ("przejscie", "transition"),
    ("rytm", "rhythm"),
    ("efekty", "effects"),
    ("zakonczenie", "outro"),
];
const ENERGIE: [(&str, f64, f64); 3] = [("niska", 0.0, 2.5), ("srednia", 2.5, 3.5), ("wysoka", 3.5, 9.0)];
const NASZE: [(&str, &str); 16] = [
    (
        "crash-zoom-punch",
        "strona.js uderzenie() (crash zoom w cel strony; najwyżej 2 na film)",
    ),
    (
        "smear-multiples",
        "ruch.js smuga(), duchy(), rozciagniecie() (szybki ruch bez motion bluru)",
    ),
    (
        "marker-underline-title",
        "strona.js zakreslacz() (pas pod tekstem w 0,4–0,8 s)",
    ),
    (
        "shot-transitions",
        "rodzaje-filmu/references/ruch-i-kompozycja.md §5 (słownik przejść) + jarvo skrypt projekt przejscie",
    ),
    (
        "transition-hidden-cut",
        "rodzaje-filmu/references/ruch-i-kompozycja.md §5 (ukryte cięcia)",
    ),
    (
        "deck-deal-flyin",
        "ujecia.js rozdanie(), startRozdania(), zapowiedzRozdania() (karty z talii do siatki)",
    ),
    (
        "list-stack-press",
        "ujecia.js stos(), docisk(), podswietlenie(), licznikZdarzen() (stos z dociskiem)",
    ),
    (
        "row-embed",
        "ujecia.js wiersz() (wiersz wpada w swoje miejsce w zrzucie, szew akcentu)",
    ),
    (
        "type-and-filter",
        "ujecia.js pisanie(), filtr(), doSlotu(), klik() (wyszukiwarka i wynik)",
    ),
    (
        "paper-title-card",
        "ujecia.js tytulPapier() (słowa wciskane w papier, jedno słowo-akcent)",
    ),
    (
        "odometer-digit-roll",
        "ujecia.js licznikBebnowy() (cyfry jak w liczniku, najwyżej 6)",
    ),
    (
        "beat-cut-moves",
        "ujecia.js przyspieszenie(), flesz() (cięcia na bit; raz na film)",
    ),
    (
        "speed-ramp-freeze",
        "ujecia.js przemapuj(), sprawdzTempo(), kolko() (zwolnienie i stop-klatka)",
    ),
    (
        "depth-layer-moves",
        "ujecia.js paralaksa(), dollyZoom() (warstwy głębi; dolly raz na film)",
    ),
    (
        "outro-group-photo-launch",
        "ujecia.js grupaElement(), grupaLitera(), grupaKamera() (finał: zdjęcie grupowe)",
    ),
    (
        "spotlight-hero-card",
        "ujecia.js reflektor(), kartaBohatera() (reflektor na bohaterze, wolno)",
    ),
];

static RE_AB: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"^[AB]\s+")).expect("regex AB"));
static RE_DEMO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"##\s*参考实现\s*\n+\s*`?(demos/[^\s`（(]+)")).expect("regex demo"));
static RE_ORYGINAL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"原片出处[:：]\s*(.+)")).expect("regex oryginal"));
static RE_ODWROTNY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"`([a-z0-9-]+)`").expect("regex obce"));
static RE_NIE_SLOWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\W+")).expect("regex W+"));
enum Wzorzec {
    /// Bez granic `\b` w środku wzorca: granice na brzegach sprawdzamy ręcznie jak Python (bez fancy_regex).
    Prosty {
        re: Regex,
        granica_start: bool,
        granica_koniec: bool,
    },
    Zlozony(FRegex),
}

fn skompiluj_wzorzec(wzor: &str) -> Wzorzec {
    let mut w = wzor;
    let mut granica_start = false;
    let mut granica_koniec = false;
    if let Some(reszta) = w.strip_prefix(r"\b") {
        granica_start = true;
        w = reszta;
    }
    if let Some(reszta) = w.strip_suffix(r"\b") {
        granica_koniec = true;
        w = reszta;
    }
    if w.contains(r"\b") || w.contains(r"\B") {
        return Wzorzec::Zlozony(FRegex::new(&wzor_py_granice(wzor)).expect("regex wzorca inspiracji"));
    }
    let re = Regex::new(&wzor_py(w)).expect("regex wzorca inspiracji");
    Wzorzec::Prosty {
        re,
        granica_start,
        granica_koniec,
    }
}

static RE_PY: LazyLock<HashMap<&'static str, Wzorzec>> = LazyLock::new(|| {
    let wszystkie = [
        WZORCE_EXPLAINER,
        WZORCE_PROMO,
        WZORCE_TYPOGRAFIA,
        WZORCE_DANE,
        WZORCE_LOGO,
        WZORCE_FABULA,
        WZORCE_SCENA,
        WZORCE_INTERAKTYWNE,
    ];
    let mut mapa = HashMap::new();
    for lista in wszystkie {
        for wzor in lista {
            if !mapa.contains_key(*wzor) {
                mapa.insert(*wzor, skompiluj_wzorzec(wzor));
            }
        }
    }
    mapa
});

fn slowo_znak(c: char) -> bool {
    static RE_SLOWO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").expect("regex slowo"));
    let mut buf = [0u8; 4];
    RE_SLOWO.is_match(c.encode_utf8(&mut buf))
}

fn granica_py(tekst: &str, i: usize) -> bool {
    let przed = tekst[..i].chars().next_back().is_some_and(slowo_znak);
    let po = tekst[i..].chars().next().is_some_and(slowo_znak);
    przed != po
}

fn regex_py(wzor: &str, tekst: &str) -> bool {
    match RE_PY.get(wzor) {
        Some(Wzorzec::Zlozony(r)) => r.is_match(tekst).unwrap_or(false),
        Some(Wzorzec::Prosty {
            re,
            granica_start,
            granica_koniec,
        }) => {
            let mut pos = 0usize;
            loop {
                let Some(m) = re.find_at(tekst, pos) else {
                    return false;
                };
                let s = m.start();
                let e = m.end();
                let start_ok = !*granica_start || granica_py(tekst, s);
                let end_ok = !*granica_koniec || granica_py(tekst, e);
                if start_ok && end_ok {
                    return true;
                }
                let krok = tekst[s..].chars().next().map(char::len_utf8).unwrap_or(0);
                if krok == 0 {
                    return false;
                }
                pos = s + krok;
                if pos > tekst.len() {
                    return false;
                }
            }
        }
        None => false,
    }
}

fn strip_py(s: &str) -> &str {
    let biale = |c: char| c.is_whitespace() || ('\x1c'..='\x1f').contains(&c);
    s.trim_matches(biale)
}

fn prawda(v: Option<&Value>) -> bool {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => false,
        Some(Value::Bool(true)) => true,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|x| x != 0.0),
        Some(Value::String(s)) => !s.is_empty(),
        Some(Value::Array(a)) => !a.is_empty(),
        Some(Value::Object(m)) => !m.is_empty(),
    }
}

fn tekst_lub(v: Option<&Value>, domyslny: &str) -> String {
    match v {
        None => domyslny.to_owned(),
        Some(Value::Null) => "None".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(inne) => fjson::tekst_pythona(inne),
    }
}

fn tekst_or(v: Option<&Value>, domyslny: &str) -> Value {
    if prawda(v) {
        v.cloned().unwrap_or_else(|| Value::String(domyslny.to_owned()))
    } else {
        Value::String(domyslny.to_owned())
    }
}

fn energia_poziom(tekst: &str) -> Option<f64> {
    let bez = RE_AB.replace(strip_py(tekst), "");
    let t = bez.as_ref();
    if t.is_empty() || t.to_lowercase().starts_with("n/a") {
        return None;
    }
    let glowa = t.split(['（', '(']).next().unwrap_or("");
    if glowa.contains("峰值") || glowa.contains("高潮") || glowa.contains("极高") {
        return Some(5.0);
    }
    let mut oceny = Vec::new();
    for z in glowa.chars() {
        match z {
            '低' => oceny.push(1.0),
            '中' => oceny.push(3.0),
            '高' => oceny.push(5.0),
            _ => {}
        }
    }
    if oceny.is_empty() {
        None
    } else {
        let suma: f64 = oceny.iter().sum();
        let srednia = suma / oceny.len() as f64;
        Some((srednia * 100.0).round() / 100.0)
    }
}

fn splitlines_py(tekst: &str) -> Vec<&str> {
    let mut out = Vec::new();
    let mut start = 0;
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut i = 0;
    while i < znaki.len() {
        let (pos, z) = znaki[i];
        let koniec = matches!(
            z,
            '\n' | '\r' | '\x0b' | '\x0c' | '\x1c' | '\x1d' | '\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if koniec {
            out.push(&tekst[start..pos]);
            let nastepny = znaki.get(i + 1).map(|(_, c)| *c);
            if z == '\r' && nastepny == Some('\n') {
                i += 1;
            }
            let po = znaki.get(i + 1).map(|(p, _)| *p).unwrap_or(tekst.len());
            start = po;
        }
        i += 1;
    }
    if start < tekst.len() {
        out.push(&tekst[start..]);
    }
    out
}

fn frontmatter(md: &str) -> Map<String, Value> {
    let mut out = Map::new();
    let blok = md
        .strip_prefix("---\n")
        .and_then(|rest| rest.find("\n---").map(|pos| &rest[..pos]));
    if let Some(blok) = blok {
        for linia in splitlines_py(blok) {
            let (k, v) = match linia.find(':') {
                Some(pos) => (&linia[..pos], &linia[pos + 1..]),
                None => (linia, ""),
            };
            if !v.is_empty() {
                out.insert(strip_py(k).to_owned(), Value::String(strip_py(v).to_owned()));
            }
        }
    }
    out
}

fn zrodla_obce(root: &Path) -> HashMap<String, String> {
    let plik = root.join("references").join("shots").join("ATTRIBUTION.md");
    let mut out = HashMap::new();
    if !plik.exists() {
        return out;
    }
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) => return out,
    };
    let sekcja = tekst.split_once("逐卡来源映射").map(|(_, po)| po).unwrap_or("");
    for wiersz in splitlines_py(sekcja) {
        let kom: Vec<String> = wiersz
            .trim()
            .trim_matches('|')
            .split('|')
            .map(|k| k.trim().to_owned())
            .collect();
        if kom.len() >= 2 && kom[1].contains('`') {
            for cap in RE_ODWROTNY.captures_iter(&kom[1]) {
                out.insert(cap[1].to_owned(), kom[0].clone());
            }
        }
    }
    out
}

fn katalog_ujec() -> Result<Vec<Map<String, Value>>, BladSkryptu> {
    let root = narzedzia::SHOTCRAFT.as_path();
    let lib = root.join("gallery").join("api").join("library.json");
    if !lib.exists() {
        return Err(BladSkryptu::SystemExit(format!(
            "brak katalogu kart ({}): jarvo skrypt narzedzia instaluj shotcraft",
            lib.display()
        )));
    }
    let tekst = przenosne::czytaj_tekst(&lib, Kodowanie::Utf8, 10)?;
    let dane = parsuj_json(&tekst)?;
    let obce = zrodla_obce(root);
    let mut karty = Vec::new();
    let puste = Vec::new();
    let lista = dane
        .as_object()
        .and_then(|m| m.get("cards"))
        .and_then(Value::as_array)
        .unwrap_or(&puste);
    for c in lista {
        let Some(c) = c.as_object() else { continue };
        let source = c.get("source").and_then(Value::as_str).unwrap_or("");
        let plik = root.join(source);
        let md = if plik.is_file() {
            przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10)?
        } else {
            String::new()
        };
        let fm = frontmatter(&md);
        let demo = RE_DEMO
            .captures(&md)
            .map(|cap| root.join(&cap[1]).to_string_lossy().into_owned());
        let oryginal = RE_ORYGINAL.captures(&md).map(|cap| strip_py(&cap[1]).to_owned());
        let kat_raw = c.get("category").and_then(Value::as_str).unwrap_or("");
        let kategoria = KATEGORIE
            .iter()
            .find(|(_, en)| *en == kat_raw)
            .map(|(pl, _)| (*pl).to_owned())
            .unwrap_or_else(|| kat_raw.to_owned());
        let energia = {
            let e = tekst_or(c.get("energy"), "");
            if prawda(Some(&e)) {
                e
            } else {
                fm.get("能量").cloned().unwrap_or_else(|| Value::String(String::new()))
            }
        };
        let poziom = energia
            .as_str()
            .map(energia_poziom)
            .unwrap_or(None)
            .map_or(Value::Null, |x| json!(x));
        let czas = {
            let v = tekst_or(c.get("duration"), "");
            if prawda(Some(&v)) {
                v
            } else {
                fm.get("时长").cloned().unwrap_or_else(|| Value::String(String::new()))
            }
        };
        let opis = {
            let v = tekst_or(c.get("summary"), "");
            if prawda(Some(&v)) {
                v
            } else {
                fm.get("一句话")
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()))
            }
        };
        let kiedy = {
            let v = tekst_or(c.get("use"), "");
            if prawda(Some(&v)) {
                v
            } else {
                fm.get("适用").cloned().unwrap_or_else(|| Value::String(String::new()))
            }
        };
        let zamiar = c
            .get("intention")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let style: Vec<Value> = c
            .get("styles")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .map(|st| {
                        st.as_object()
                            .and_then(|m| m.get("key"))
                            .cloned()
                            .unwrap_or(Value::Null)
                    })
                    .collect()
            })
            .unwrap_or_default();
        let nazwa = c.get("name").cloned().unwrap_or(Value::Null);
        let nazwa_s = nazwa.as_str().unwrap_or("");
        let tylko = match &oryginal {
            Some(t) if !t.is_empty() => Value::String(t.clone()),
            _ => obce
                .get(nazwa_s)
                .map(|s| Value::String(s.clone()))
                .unwrap_or(Value::Null),
        };
        let u_nas = NASZE
            .iter()
            .find(|(n, _)| *n == nazwa_s)
            .map(|(_, opis)| Value::String((*opis).to_owned()))
            .unwrap_or(Value::Null);
        let mut k = Map::new();
        k.insert("nazwa".to_owned(), nazwa);
        k.insert("kategoria".to_owned(), Value::String(kategoria));
        k.insert("energia".to_owned(), energia);
        k.insert("poziom".to_owned(), poziom);
        k.insert("czas".to_owned(), czas);
        k.insert("opis".to_owned(), opis);
        k.insert("kiedy".to_owned(), kiedy);
        k.insert("zamiar".to_owned(), zamiar);
        k.insert("karta".to_owned(), Value::String(plik.to_string_lossy().into_owned()));
        k.insert("demo".to_owned(), demo.map(Value::String).unwrap_or(Value::Null));
        k.insert("style".to_owned(), Value::Array(style));
        k.insert("tylko_technika".to_owned(), tylko);
        k.insert("u_nas".to_owned(), u_nas);
        karty.push(k);
    }
    Ok(karty)
}

fn wybierz_ujecia(
    karty: Vec<Map<String, Value>>,
    kategoria: Option<&str>,
    energia: Option<&str>,
    szukaj: Option<&str>,
    ile: i64,
) -> Result<Vec<Map<String, Value>>, BladSkryptu> {
    let mut karty = karty;
    if let Some(kat_arg) = kategoria {
        let kat = if KATEGORIE.iter().any(|(pl, _)| *pl == kat_arg) {
            kat_arg.to_owned()
        } else {
            match KATEGORIE.iter().find(|(_, en)| *en == kat_arg) {
                Some((pl, _)) => (*pl).to_owned(),
                None => {
                    let lista: Vec<&str> = KATEGORIE.iter().map(|(pl, _)| *pl).collect();
                    return Err(BladSkryptu::SystemExit(format!(
                        "nieznana kategoria {} ({})",
                        system::repr_napisu(kat_arg),
                        lista.join(" | ")
                    )));
                }
            }
        };
        karty.retain(|k| k.get("kategoria").and_then(Value::as_str) == Some(kat.as_str()));
    }
    if let Some(en_arg) = energia {
        let Some((_, lo, hi)) = ENERGIE.iter().find(|(n, _, _)| *n == en_arg) else {
            let lista: Vec<&str> = ENERGIE.iter().map(|(n, _, _)| *n).collect();
            return Err(BladSkryptu::SystemExit(format!(
                "nieznana energia {} ({})",
                system::repr_napisu(en_arg),
                lista.join(" | ")
            )));
        };
        karty.retain(|k| {
            k.get("poziom")
                .and_then(Value::as_f64)
                .is_some_and(|p| *lo <= p && p < *hi)
        });
    }
    if let Some(fraza) = szukaj {
        let fraza = fraza.to_lowercase();
        karty.retain(|k| {
            let mut czesci: Vec<String> = Vec::new();
            for p in ["nazwa", "opis", "kiedy", "zamiar", "style"] {
                let v = k.get(p).cloned().unwrap_or(Value::Null);
                czesci.push(str_py(&v));
            }
            czesci.join(" ").to_lowercase().contains(&fraza)
        });
    }
    karty.sort_by_key(|k| {
        (
            k.get("u_nas").is_none_or(Value::is_null),
            k.get("tylko_technika").is_none_or(Value::is_null),
            k.get("nazwa").and_then(Value::as_str).unwrap_or("").to_owned(),
        )
    });
    let limit = if ile < 0 {
        (karty.len() as i64 + ile).max(0) as usize
    } else {
        ile as usize
    };
    karty.truncate(limit);
    Ok(karty)
}

fn str_py(v: &Value) -> String {
    fjson::tekst_pythona(v)
}

fn poziom_nazwa(p: Option<f64>) -> &'static str {
    match p {
        None => "?",
        Some(x) => ENERGIE
            .iter()
            .find(|(_, lo, hi)| *lo <= x && x < *hi)
            .map(|(n, _, _)| *n)
            .unwrap_or("?"),
    }
}

fn pokaz_ujecie(k: &Map<String, Value>, pelna: bool) -> String {
    let poziom = poziom_nazwa(k.get("poziom").and_then(Value::as_f64));
    let czas = k.get("czas").and_then(Value::as_str).unwrap_or("");
    let czas40: String = czas.chars().take(40).collect();
    let mut znaki = String::new();
    if let Some(u) = k.get("u_nas").and_then(Value::as_str) {
        znaki.push_str(&format!("  [u nas: {u}]"));
    }
    if let Some(t) = k.get("tylko_technika").and_then(Value::as_str) {
        znaki.push_str(&format!("  [tylko technika: {t}]"));
    }
    let nazwa = tekst_lub(k.get("nazwa"), "None");
    let kategoria = tekst_lub(k.get("kategoria"), "None");
    let opis = tekst_lub(k.get("opis"), "None");
    let mut linie = vec![
        format!("## {nazwa} · {kategoria} · energia {poziom} · {czas40}{znaki}"),
        opis,
    ];
    if pelna {
        linie.push(format!("kiedy: {}", tekst_lub(k.get("kiedy"), "None")));
        linie.push(format!("zamiar: {}", tekst_lub(k.get("zamiar"), "None")));
        linie.push(format!("energia: {}", tekst_lub(k.get("energia"), "None")));
        let style: Vec<String> = k
            .get("style")
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
                    .collect()
            })
            .unwrap_or_default();
        linie.push(format!("style (podgląd w galerii): {}", style.join(", ")));
    }
    let karta = tekst_lub(k.get("karta"), "None");
    let demo = match k.get("demo").and_then(Value::as_str) {
        Some(d) => format!("\ndemo: {d}"),
        None => String::new(),
    };
    linie.push(format!("karta: {karta}{demo}"));
    format!("{}\n", linie.join("\n"))
}

fn cmd_ujecia(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let karty = katalog_ujec()?;
    if let Some(karta) = pola.get("karta").and_then(Value::as_str) {
        if let Some(k) = karty
            .iter()
            .find(|x| x.get("nazwa").and_then(Value::as_str) == Some(karta))
        {
            println!("{}", pokaz_ujecie(k, true));
            return Ok(0);
        }
        let prefiks = karta.split('-').next().unwrap_or("");
        let podobne: Vec<&str> = karty
            .iter()
            .filter_map(|x| x.get("nazwa").and_then(Value::as_str))
            .filter(|n| n.contains(prefiks))
            .take(8)
            .collect();
        let dopisek = if podobne.is_empty() {
            String::new()
        } else {
            format!(" (podobne: {})", podobne.join(", "))
        };
        return Err(BladSkryptu::SystemExit(format!(
            "nie ma karty {}{dopisek}",
            system::repr_napisu(karta)
        )));
    }
    let ile_arg = pola.get("ile").and_then(Value::as_i64);
    let ile = match ile_arg {
        Some(0) | None => 12,
        Some(n) => n,
    };
    let found = wybierz_ujecia(
        karty.clone(),
        pola.get("kategoria").and_then(Value::as_str),
        pola.get("energia").and_then(Value::as_str),
        pola.get("szukaj").and_then(Value::as_str),
        ile,
    )?;
    let kategorie: Vec<&str> = KATEGORIE.iter().map(|(pl, _)| *pl).collect();
    println!(
        "# Karty ujęć video-shotcraft (Apache-2.0): {} z {} · kategorie: {}\n\
         Kolejność: karta → demo TSX (parametry sprawdzone) → nasz kod. Opis po chińsku tłumaczysz, nie kopiujesz.\n",
        found.len(),
        karty.len(),
        kategorie.join(" | ")
    );
    for k in &found {
        println!("{}", pokaz_ujecie(k, false));
    }
    if found.is_empty() {
        println!("brak trafień: zdejmij --energia / --szukaj");
    }
    Ok(0)
}

pub(crate) fn zrodlo_blad(blad: ureq::Error) -> String {
    match blad {
        ureq::Error::Status(kod, odp) => format!("HTTP Error {}: {}", kod, odp.status_text()),
        ureq::Error::Transport(t) => format!("<urlopen error {}>", blad_transportu_urllib(&t)),
    }
}

fn zrodlo_io(e: &ureq::Transport) -> Option<&std::io::Error> {
    use std::error::Error as _;
    let mut zrodlo = e.source();
    while let Some(blad) = zrodlo {
        if let Some(io_err) = blad.downcast_ref::<std::io::Error>() {
            return Some(io_err);
        }
        zrodlo = blad.source();
    }
    None
}

fn opis_io(blad: &std::io::Error) -> String {
    let tekst = blad.to_string();
    if let Some((_, reszta)) = tekst.rsplit_once("(os error ")
        && let Some(kod) = reszta.strip_suffix(')')
        && let Ok(kod) = kod.parse::<i32>()
    {
        let opis = match kod {
            111 => "Connection refused",
            110 => "Connection timed out",
            104 => "Connection reset by peer",
            113 => "No route to host",
            _ => return std::io::Error::from_raw_os_error(kod).to_string(),
        };
        return format!("[Errno {kod}] {opis}");
    }
    tekst
}

fn opis_dns(tekst: &str) -> String {
    let opis = tekst
        .split("failed to lookup address information:")
        .nth(1)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or(tekst);
    let kod = match opis {
        "Name or service not known" => Some("-2"),
        "Temporary failure in name resolution" => Some("-3"),
        "No address associated with hostname" => Some("-5"),
        "Servname not supported for ai_socktype" => Some("-8"),
        _ => None,
    };
    match kod {
        Some(kod) => format!("[Errno {kod}] {opis}"),
        None => opis.to_owned(),
    }
}

pub(crate) fn blad_transportu_urllib(e: &ureq::Transport) -> String {
    let io_err = zrodlo_io(e);
    match e.kind() {
        ureq::ErrorKind::ConnectionFailed => io_err
            .map(opis_io)
            .or_else(|| e.message().map(opis_io_tekstu))
            .unwrap_or_else(|| e.to_string()),
        ureq::ErrorKind::Dns => io_err
            .map(|b| opis_dns(&b.to_string()))
            .or_else(|| e.message().map(opis_dns))
            .unwrap_or_else(|| e.to_string()),
        _ => {
            let powod = io_err
                .map(opis_io)
                .or_else(|| e.message().map(opis_io_tekstu))
                .unwrap_or_else(|| e.to_string());
            let dolny = powod.to_ascii_lowercase();
            if dolny.contains("timed out") || dolny.contains("timeout") {
                "timed out".to_owned()
            } else {
                powod
            }
        }
    }
}

fn opis_io_tekstu(tekst: &str) -> String {
    if let Some((_, reszta)) = tekst.rsplit_once("(os error ")
        && let Some(kod) = reszta.strip_suffix(')')
        && let Ok(kod) = kod.parse::<i32>()
    {
        return opis_io(&std::io::Error::from_raw_os_error(kod));
    }
    tekst.to_owned()
}

fn pobierz(url: &str) -> Result<Vec<u8>, String> {
    let czas = Duration::from_secs(30);
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(czas)
        .timeout_read(czas)
        .timeout_write(czas)
        .build();
    match agent.get(url).set("User-Agent", "jarvo-wideo/1.0").call() {
        Ok(odp) => {
            let mut reader = odp.into_reader();
            let mut dane = Vec::new();
            reader
                .read_to_end(&mut dane)
                .map_err(|e| format!("<urlopen error {}>", opis_io(&e)))?;
            Ok(dane)
        }
        Err(blad) => Err(zrodlo_blad(blad)),
    }
}

fn sprawdz_json(tekst: &str) -> Result<(), String> {
    match parsuj_json(tekst) {
        Ok(_) => Ok(()),
        Err(e) => Err(e.to_string()),
    }
}

fn sprawdz_source_url(tekst: &str) -> Result<(), String> {
    if tekst.contains("source_url") {
        Ok(())
    } else {
        Err("substring not found".to_owned())
    }
}

fn fetch(
    url: &str,
    name: &str,
    refresh: bool,
    check: &dyn Fn(&str) -> Result<(), String>,
) -> Result<Option<String>, BladSkryptu> {
    let katalog = wl::cache_dir(&["inspiracje"]).map_err(BladSkryptu::from)?;
    let path = katalog.join(name);
    let teraz = edytor::czas_teraz();
    let fresh = path.exists() && mtime_s(&path).is_some_and(|m| teraz - m < CACHE_DAYS * 86400.0);
    if refresh || !fresh {
        let wynik = (|| -> Result<(), String> {
            let dane = pobierz(url)?;
            let tekst = String::from_utf8(dane).map_err(|e| format!("'utf-8' codec can't decode: {e}"))?;
            check(&tekst)?;
            if let Some(kat) = path.parent() {
                let _ = fs::create_dir_all(kat);
            }
            fs::write(&path, tekst.as_bytes()).map_err(|e| e.to_string())?;
            Ok(())
        })();
        if let Err(exc) = wynik {
            if !path.exists() {
                eprintln!("(pominięte źródło {name}: {exc})");
                return Ok(None);
            }
            eprintln!("(źródło {name} nieodświeżone: {exc}; biorę starszą kopię z dysku)");
        }
    }
    let tekst = przenosne::czytaj_tekst(&path, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)?;
    Ok(Some(tekst))
}

fn from_aim(raw: &str) -> Result<Vec<Value>, BladSkryptu> {
    let dane = parsuj_json(raw)?;
    let puste = Vec::new();
    let cases = dane
        .as_object()
        .and_then(|m| m.get("cases"))
        .and_then(Value::as_array)
        .unwrap_or(&puste);
    let mut out = Vec::new();
    for c in cases {
        let Some(c) = c.as_object() else { continue };
        let id = c.get("id").ok_or_else(|| BladSkryptu::Traceback {
            typ: "KeyError".to_owned(),
            tekst: "'id'".to_owned(),
        })?;
        let id_s = str_py(id);
        let pr = c.get("prompt").and_then(Value::as_object);
        let author = c
            .get("author")
            .and_then(Value::as_object)
            .and_then(|m| m.get("handle"))
            .cloned()
            .unwrap_or_else(|| Value::String("?".to_owned()));
        let kategoria = c
            .get("category")
            .and_then(Value::as_str)
            .and_then(|k| AIM_KAT.iter().find(|(zh, _)| *zh == k))
            .map(|(_, en)| (*en).to_owned())
            .unwrap_or_else(|| "other".to_owned());
        let prompt = pr
            .and_then(|m| m.get("text"))
            .filter(|v| prawda(Some(*v)))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let status = pr.and_then(|m| m.get("status")).and_then(Value::as_str);
        let prompt_partial = status != Some("original");
        let post_url = c
            .get("source")
            .and_then(Value::as_object)
            .and_then(|m| m.get("url"))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let opis: Vec<&str> = ["titleEn", "summaryEn"]
            .iter()
            .filter_map(|k| c.get(*k).and_then(Value::as_str))
            .filter(|s| !s.is_empty())
            .collect();
        let mut item = Map::new();
        item.insert("slug".to_owned(), Value::String(format!("aim-{id_s}")));
        item.insert("author".to_owned(), author);
        item.insert("category".to_owned(), Value::String(kategoria));
        item.insert("prompt".to_owned(), prompt);
        item.insert("prompt_partial".to_owned(), Value::Bool(prompt_partial));
        item.insert("post_url".to_owned(), post_url);
        item.insert("tech_tags".to_owned(), Value::Array(Vec::new()));
        item.insert("opis".to_owned(), Value::String(opis.join(" ")));
        item.insert("zrodlo".to_owned(), Value::String(AIM_REPO.to_owned()));
        out.push(Value::Object(item));
    }
    Ok(out)
}

fn load(refresh: bool) -> Result<Vec<Value>, BladSkryptu> {
    let url = plik_z_repo(REPO, REV, "data/videos.json");
    let raw = fetch(&url, &format!("videos-{}.json", &REV[..12]), refresh, &sprawdz_json)?;
    let mut items: Vec<Value> = Vec::new();
    if let Some(raw) = raw.filter(|r| !r.is_empty()) {
        let dane = parsuj_json(&raw)?;
        if let Some(lista) = dane.as_array() {
            for it in lista {
                let mut m = it.as_object().cloned().unwrap_or_default();
                m.insert("zrodlo".to_owned(), Value::String(REPO.to_owned()));
                items.push(Value::Object(m));
            }
        }
    }
    let aim_url = plik_z_repo(AIM_REPO, AIM_REV, "data/cases.json");
    let aim = fetch(
        &aim_url,
        &format!("aim-{}.json", &AIM_REV[..12]),
        refresh,
        &sprawdz_json,
    )?;
    if let Some(aim) = aim.filter(|r| !r.is_empty()) {
        items.extend(from_aim(&aim)?);
    }
    if items.is_empty() {
        return Err(BladSkryptu::SystemExit(
            "nie pobrałem list inspiracji; pracuj bez nich, to tylko dodatek".to_owned(),
        ));
    }
    Ok(items)
}

fn parsuj_csv(raw: &str) -> (Vec<String>, Vec<Vec<Option<String>>>) {
    let mut rekordy: Vec<Vec<String>> = Vec::new();
    let mut pole = String::new();
    let mut rekord: Vec<String> = Vec::new();
    let mut w_cudzyslowie = false;
    let znaki: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        let z = znaki[i];
        if w_cudzyslowie {
            if z == '"' {
                if znaki.get(i + 1) == Some(&'"') {
                    pole.push('"');
                    i += 1;
                } else {
                    w_cudzyslowie = false;
                }
            } else {
                pole.push(z);
            }
        } else if z == '"' && pole.is_empty() {
            w_cudzyslowie = true;
        } else if z == ',' {
            rekord.push(std::mem::take(&mut pole));
        } else if z == '\n' || z == '\r' {
            if z == '\r' && znaki.get(i + 1) == Some(&'\n') {
                i += 1;
            }
            rekord.push(std::mem::take(&mut pole));
            rekordy.push(std::mem::take(&mut rekord));
        } else {
            pole.push(z);
        }
        i += 1;
    }
    if !pole.is_empty() || !rekord.is_empty() {
        rekord.push(pole);
        rekordy.push(rekord);
    }
    let mut iter = rekordy.into_iter();
    let naglowek = iter.next().unwrap_or_default();
    let mut wiersze = Vec::new();
    for r in iter {
        let mut w = Vec::with_capacity(naglowek.len());
        for j in 0..naglowek.len() {
            w.push(r.get(j).cloned());
        }
        wiersze.push(w);
    }
    (naglowek, wiersze)
}

fn drogi(refresh: bool, ile: i64) -> Result<String, BladSkryptu> {
    let url = plik_z_repo(ATH_REPO, ATH_REV, "data/cases.csv");
    let raw = fetch(
        &url,
        &format!("athemeroy-{}.csv", &ATH_REV[..12]),
        refresh,
        &sprawdz_source_url,
    )?;
    let Some(raw) = raw.filter(|r| !r.is_empty()) else {
        return Ok("brak danych o drogach produkcji (sieć); to tylko dodatek".to_owned());
    };
    let (naglowek, wiersze) = parsuj_csv(&raw);
    let kolumna = |nazwa: &str| naglowek.iter().position(|k| k == nazwa);
    let wartosc = |r: &Vec<Option<String>>, nazwa: &str| -> Option<String> {
        kolumna(nazwa).and_then(|j| r.get(j).cloned().flatten())
    };
    let mut by: Vec<(String, Vec<Vec<Option<String>>>)> = Vec::new();
    for r in wiersze {
        let klucz = wartosc(&r, "primary_path")
            .filter(|s| !s.is_empty())
            .unwrap_or_else(|| "?".to_owned());
        match by.iter_mut().find(|(k, _)| *k == klucz) {
            Some((_, lista)) => lista.push(r),
            None => by.push((klucz, vec![r])),
        }
    }
    let liczba_wierszy: usize = by.iter().map(|(_, l)| l.len()).sum();
    let mut out = vec![format!(
        "# Drogi produkcji: {liczba_wierszy} opisanych filmów · źródło: {ATH_REPO} (CC-BY 4.0, autor: athemeroy)\n"
    )];
    by.sort_by_key(|(_, l)| std::cmp::Reverse(l.len()));
    for (path, rs) in &by {
        out.push(format!("## {path} ({})", rs.len()));
        for r in rs.iter().take(ile.max(0) as usize) {
            let label = wartosc(r, "label").unwrap_or_else(|| "None".to_owned());
            let source_url = wartosc(r, "source_url").unwrap_or_else(|| "None".to_owned());
            let disclosure = wartosc(r, "creator_disclosure").unwrap_or_default();
            let krotki: String = disclosure.chars().take(300).collect();
            out.push(format!("- {label} · {source_url}\n  {krotki}"));
        }
    }
    Ok(out.join("\n"))
}

fn score(item: &Map<String, Value>) -> f64 {
    let prompt = item.get("prompt").and_then(Value::as_str).unwrap_or("");
    let n = prompt.chars().count();
    let latin = prompt.chars().filter(|c| c.is_ascii()).count() as f64 / (n.max(1) as f64) > 0.9;
    if n < 120 {
        return 0.1;
    }
    let base = if n <= 4000 {
        1.0 + (n.min(4000) as f64) / 4000.0
    } else {
        1.0
    };
    base + if latin { 1.0 } else { 0.0 }
}

fn wzorce(rodzaj: &str) -> &'static [&'static str] {
    match rodzaj {
        "explainer" => WZORCE_EXPLAINER,
        "promo-produktu" => WZORCE_PROMO,
        "typografia" => WZORCE_TYPOGRAFIA,
        "dane" => WZORCE_DANE,
        "logo-intro" => WZORCE_LOGO,
        "fabula" => WZORCE_FABULA,
        "scena-3d" => WZORCE_SCENA,
        "interaktywne" => WZORCE_INTERAKTYWNE,
        _ => &[],
    }
}

fn kategorie_rodzaju(rodzaj: &str) -> &'static [&'static str] {
    match rodzaj {
        "explainer" => &["explainer"],
        "promo-produktu" => &["product"],
        "motion-graphics" => &["motion"],
        "scena-3d" => &["3d"],
        "interaktywne" => &["interactive"],
        "fabula" => &["stories", "characters"],
        _ => &[],
    }
}

fn bez_rodzaju(rodzaj: &str) -> Vec<&'static str> {
    if rodzaj != "motion-graphics" {
        return Vec::new();
    }
    let mut out = Vec::new();
    for k in ["promo-produktu", "typografia", "dane", "logo-intro", "fabula"] {
        out.extend_from_slice(wzorce(k));
    }
    out
}

fn rodzaje_lista() -> Vec<&'static str> {
    vec![
        "explainer",
        "promo-produktu",
        "motion-graphics",
        "typografia",
        "dane",
        "scena-3d",
        "interaktywne",
        "logo-intro",
        "fabula",
    ]
}

fn rodzaje_json() -> Value {
    let wz = |k: &str| -> Value { Value::Array(wzorce(k).iter().map(|s| Value::String((*s).to_owned())).collect()) };
    let kat = |k: &str| -> Value {
        Value::Array(
            kategorie_rodzaju(k)
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        )
    };
    let mut m = Map::new();
    for k in ["explainer", "promo-produktu"] {
        let mut r = Map::new();
        r.insert("kategorie".to_owned(), kat(k));
        r.insert("wzorce".to_owned(), wz(k));
        m.insert(k.to_owned(), Value::Object(r));
    }
    {
        let mut r = Map::new();
        r.insert("kategorie".to_owned(), kat("motion-graphics"));
        r.insert("wzorce".to_owned(), Value::Array(Vec::new()));
        r.insert(
            "bez".to_owned(),
            Value::Array(
                bez_rodzaju("motion-graphics")
                    .into_iter()
                    .map(|s| Value::String(s.to_owned()))
                    .collect(),
            ),
        );
        m.insert("motion-graphics".to_owned(), Value::Object(r));
    }
    for k in ["typografia", "dane", "scena-3d", "interaktywne", "logo-intro", "fabula"] {
        let mut r = Map::new();
        r.insert("kategorie".to_owned(), kat(k));
        r.insert("wzorce".to_owned(), wz(k));
        m.insert(k.to_owned(), Value::Object(r));
    }
    Value::Object(m)
}

fn relevance(item: &Map<String, Value>, rodzaj: &str) -> i64 {
    let mut czesci: Vec<String> = Vec::new();
    let tekst_lub_pusty = |klucz: &str| -> String {
        match item.get(klucz) {
            Some(v) if prawda(Some(v)) => match v {
                Value::String(s) => s.clone(),
                inne => fjson::tekst_pythona(inne),
            },
            _ => String::new(),
        }
    };
    czesci.push(tekst_lub_pusty("prompt"));
    czesci.push(tekst_lub_pusty("opis"));
    if let Some(tagi) = item
        .get("tech_tags")
        .filter(|v| prawda(Some(*v)))
        .and_then(Value::as_array)
    {
        for t in tagi {
            czesci.push(match t {
                Value::String(s) => s.clone(),
                inne => fjson::tekst_pythona(inne),
            });
        }
    }
    let text = czesci.join(" ").to_lowercase();
    if bez_rodzaju(rodzaj).iter().any(|p| regex_py(p, &text)) {
        return 0;
    }
    let kategoria = item.get("category").and_then(Value::as_str).unwrap_or("");
    let w_kat = kategorie_rodzaju(rodzaj).contains(&kategoria);
    3 * i64::from(w_kat) + wzorce(rodzaj).iter().filter(|p| regex_py(p, &text)).count() as i64
}

fn pick(
    items: &[Value],
    rodzaj: &str,
    tag: Option<&str>,
    szukaj: Option<&str>,
    ile: i64,
) -> Result<Vec<Map<String, Value>>, BladSkryptu> {
    if !rodzaje_lista().contains(&rodzaj) {
        return Err(BladSkryptu::SystemExit(format!(
            "nieznany rodzaj {} ({})",
            system::repr_napisu(rodzaj),
            rodzaje_lista().join(" | ")
        )));
    }
    let mut scored: Vec<(i64, f64, Map<String, Value>)> = Vec::new();
    let mut seen: HashSet<String> = HashSet::new();
    for it in items {
        let Some(m) = it.as_object() else { continue };
        if prawda(m.get("prompt_partial")) {
            continue;
        }
        let text = m.get("prompt").and_then(Value::as_str).unwrap_or("").to_lowercase();
        let rel = relevance(m, rodzaj);
        if rel == 0 {
            continue;
        }
        if let Some(tag) = tag {
            let ma = m
                .get("tech_tags")
                .and_then(Value::as_array)
                .is_some_and(|a| a.iter().any(|t| t.as_str() == Some(tag)));
            if !ma {
                continue;
            }
        }
        if let Some(szukaj) = szukaj
            && !text.contains(&szukaj.to_lowercase())
        {
            continue;
        }
        let key: String = RE_NIE_SLOWO.replace_all(&text, " ").chars().take(400).collect();
        if !seen.insert(key) {
            continue;
        }
        scored.push((rel.min(4), score(m), m.clone()));
    }
    scored.sort_by(|a, b| {
        b.0.cmp(&a.0).then_with(|| b.1.total_cmp(&a.1)).then_with(|| {
            let sa = a.2.get("slug").and_then(Value::as_str).unwrap_or("");
            let sb = b.2.get("slug").and_then(Value::as_str).unwrap_or("");
            sa.cmp(sb)
        })
    });
    let limit = if ile < 0 {
        (scored.len() as i64 + ile).max(0) as usize
    } else {
        ile as usize
    };
    Ok(scored.into_iter().take(limit).map(|(_, _, m)| m).collect())
}

fn show(it: &Map<String, Value>, limit: Option<usize>) -> String {
    let prompt_raw = it.get("prompt").and_then(Value::as_str).unwrap_or("");
    let prompt = strip_py(prompt_raw);
    let dlugosc = prompt.chars().count();
    let cut = limit.is_some_and(|l| dlugosc > l);
    let body = match limit {
        Some(l) if cut => {
            let poczatek: String = prompt.chars().take(l).collect();
            format!(
                "{poczatek}\n[… {} zn. więcej: --pelny {}]",
                dlugosc - l,
                tekst_lub(it.get("slug"), "None")
            )
        }
        _ => prompt.to_owned(),
    };
    let tags = it
        .get("tech_tags")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| match v {
                    Value::String(s) => Some(s.as_str()),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(", ")
        })
        .unwrap_or_default();
    let slug = tekst_lub(it.get("slug"), "None");
    let author = tekst_lub(it.get("author"), "?");
    let category = tekst_lub(it.get("category"), "None");
    let post_url = tekst_lub(it.get("post_url"), "");
    let zrodlo = tekst_lub(it.get("zrodlo"), REPO);
    format!("## {slug}  ·  @{author}  ·  {category}  ·  {tags}\npost: {post_url} · lista: {zrodlo}\n\n{body}\n")
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&SCHEMAT, argv) {
        Ok(WynikSkryptu::Pola(p)) => p,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(blad.into()),
    };
    let rodzaj = pola.get("rodzaj").and_then(Value::as_str);
    if rodzaj == Some("ujecia") {
        return cmd_ujecia(&pola);
    }
    let ile_arg = pola.get("ile").and_then(Value::as_i64);
    let ile = match ile_arg {
        Some(0) | None => 3,
        Some(n) => n,
    };
    let prawda_pola = |k: &str| pola.get(k).and_then(Value::as_bool).unwrap_or(false);
    if prawda_pola("rodzaje") {
        let tekst = fjson::dumps(&rodzaje_json(), false, false, Some(1));
        println!("{tekst}");
        return Ok(0);
    }
    let refresh = prawda_pola("odswiez");
    if prawda_pola("drogi") {
        println!("{}", drogi(refresh, ile)?);
        return Ok(0);
    }
    let items = load(refresh)?;
    if let Some(pelny) = pola.get("pelny").and_then(Value::as_str) {
        let hit = items
            .iter()
            .filter_map(Value::as_object)
            .find(|it| it.get("slug").and_then(Value::as_str) == Some(pelny));
        match hit {
            Some(hit) => {
                println!("{}", show(hit, None));
                return Ok(0);
            }
            None => {
                return Err(BladSkryptu::SystemExit(format!(
                    "nie ma wpisu {}",
                    system::repr_napisu(pelny)
                )));
            }
        }
    }
    let Some(rodzaj) = rodzaj else {
        return Ok(jarvo_argumenty::blad_argumentow_skryptu(
            &SCHEMAT,
            "podaj rodzaj albo --pelny <slug>",
        ));
    };
    let found = pick(
        &items,
        rodzaj,
        pola.get("tag").and_then(Value::as_str),
        pola.get("szukaj").and_then(Value::as_str),
        ile,
    )?;
    println!(
        "# Inspiracje: {rodzaj} ({}); listy: {REPO} @ {}, {AIM_REPO} @ {}\n\
         Weź strukturę i chwyty (sekcje, reguły, oś czasu), nie tekst. Użyte → autor i link w RAPORT.\n",
        found.len(),
        &REV[..7],
        &AIM_REV[..7]
    );
    for it in &found {
        println!("{}", show(it, Some(1500)));
    }
    if found.is_empty() {
        println!("brak trafień: zdejmij --tag / --szukaj albo pracuj z samego pliku rodzaju");
    }
    Ok(0)
}

pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::{Katalog, w_osobnym_procesie};

    #[test]
    fn stara_kopia_po_nieudanym_odswiezeniu_jest_nazwana() {
        let t = Katalog::nowy();
        if let Some(wynik) = w_osobnym_procesie(
            "inspiracje::testy::stara_kopia_po_nieudanym_odswiezeniu_jest_nazwana",
            &[("JARVO_WIDEO_CACHE", t.sciezka().as_os_str())],
        ) {
            let ekran = String::from_utf8_lossy(&wynik.stderr);
            assert!(
                ekran.contains("filmy.json") && ekran.contains("starszą kopię"),
                "{ekran}"
            );
            return;
        }
        let kopia = wl::cache_dir(&["inspiracje"]).unwrap().join("filmy.json");
        fs::write(&kopia, "[]").unwrap();
        // Port 1 odmawia od razu, jak serwis bez sieci.
        let tekst = fetch("http://127.0.0.1:1/filmy", "filmy.json", true, &sprawdz_json).unwrap();
        assert_eq!(tekst.as_deref(), Some("[]"));
    }
}
