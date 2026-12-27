//! `lint(sk, ix)` z `wiedza/wiedza.py`: zdrowie skarbca bez modelu, LINT.md i `state/wiedza-lint.json`.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fs;
use std::path::Path;
use std::sync::LazyLock;

use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::system;
use jarvo_logika_instalacji::zmiany_hosta::casefold;

use crate::indeks::Indeks;
use crate::skarbiec::{
    BEZ_FRONTMATTERU, BEZ_ZRODLA, DATA_RE, FOLDERY_SKARBCA, LINK_RE, MAX_SCIEZKI, O_FLOCIE, POZA_WYSZUKIWANIEM,
    SKRYPT_RE, SLOWO_RE, STATUSY, STOPSLOWA, Skarbiec, TYPY, WYMAGANE, ZAKAZANE_W_NAZWIE, bez_ogonkow, czas_epoch,
    dzis, hub_folder, mtime_f64, nieprzenosna, wartosc_str_or_empty, zawiera_sekret, zly_naglowek,
};

/// Wzorzec sygnatury księgi błędów (`fancy-regex`, jak `re` w Pythonie: lookahead i backreference).
pub type Wzorzec = FancyRegex;

/// Typograficzne apostrofy i cudzysłowy tłumaczone na proste (`_ZNAKI_KOMUNIKATU`).
pub(crate) const ZNAKI_KOMUNIKATU: [(char, char); 8] = [
    ('’', '\''),
    ('‘', '\''),
    ('ʼ', '\''),
    ('“', '"'),
    ('”', '"'),
    ('„', '"'),
    ('«', '"'),
    ('»', '"'),
];

/// Najwyżej tyle sygnatur bierze `sygnatury`.
pub const MAX_SYGNATUR: usize = 12;
/// Długość jednej sygnatury po przycięciu.
pub(crate) const MAX_ZNAKOW_SYGNATURY: usize = 200;

static JAK_START_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?im)^\W*jak poprawnie\W*?:\**[ \t]*").expect("JAK_START_RE"));
static JAK_BLANK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)\n[\s\x1c-\x1f]*\n").expect("JAK_BLANK_RE"));
static JAK_ETYKIETA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\n\W*(?:objaw|przyczyna)\W*?:").expect("JAK_ETYKIETA_RE"));
static JAK_NAGLOWEK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n#").expect("JAK_NAGLOWEK_RE"));

/// `_lista_fm(v)` z `wiedza.py`: lista napisów (lista albo jeden tekst), każdy po `str(x).strip()`, bez pustych.
pub fn lista_fm(v: Option<&Value>) -> Vec<String> {
    let lista = match v {
        Some(Value::Array(a)) => a.as_slice(),
        Some(v @ Value::String(_)) => std::slice::from_ref(v),
        _ => return Vec::new(),
    };
    let mut out = Vec::new();
    for x in lista {
        let s = tekst_pythona(x);
        let t = system::py_strip(&s);
        if !t.is_empty() {
            out.push(t.to_owned());
        }
    }
    out
}

/// `sygnatury(fm)` z `wiedza.py`: pole `sygnatury:` notatki albo szkicu, najwyżej `MAX_SYGNATUR` po
/// `MAX_ZNAKOW_SYGNATURY`.
pub fn sygnatury(fm: &Map<String, Value>) -> Vec<String> {
    lista_fm(fm.get("sygnatury"))
        .into_iter()
        .take(MAX_SYGNATUR)
        .map(|s| s.chars().take(MAX_ZNAKOW_SYGNATURY).collect())
        .collect()
}

/// `norm_komunikatu(s)` z `wiedza.py`: typograficzne apostrofy i cudzysłowy jak proste, białe znaki pojedynczo, małe
/// litery (`casefold`); ogonki zostają.
pub fn norm_komunikatu(s: &str) -> String {
    let przetlumaczony: String = s
        .chars()
        .map(|c| ZNAKI_KOMUNIKATU.iter().find(|(z, _)| *z == c).map_or(c, |(_, n)| *n))
        .collect();
    casefold(&system::py_split(&przetlumaczony).collect::<Vec<_>>().join(" "))
}

/// `re.escape(s)` z Pythona: backslash przed znakami specjalnymi i białymi ASCII.
fn escape_regex_pythona(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        if matches!(
            c,
            '\\' | '.'
                | '+'
                | '*'
                | '?'
                | '('
                | ')'
                | '|'
                | '['
                | ']'
                | '{'
                | '}'
                | '^'
                | '$'
                | '#'
                | '&'
                | '-'
                | '~'
                | ' '
                | '\t'
                | '\n'
                | '\r'
                | '\x0b'
                | '\x0c'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// Kompiluje wzorzec sygnatury z napisu (po `as_str()` z `wzorzec_sygnatury`) z `re.I`, jak w Pythonie.
pub fn wzorzec_z_napisu(wzor: &str) -> Result<Wzorzec, Box<fancy_regex::Error>> {
    FancyRegexBuilder::new(wzor)
        .case_insensitive(true)
        .build()
        .map_err(Box::new)
}

/// `wzorzec_sygnatury(s)` z `wiedza.py`: `/…/` = wyrażenie regularne (`re.I`), inne = dosłowny fragment komunikatu
/// (po `norm_komunikatu`); `None` = pusta albo błędne wyrażenie.
pub fn wzorzec_sygnatury(s: &str) -> Option<Wzorzec> {
    let s = system::py_strip(s);
    if s.len() > 2 && s.starts_with('/') && s.ends_with('/') {
        return wzorzec_z_napisu(&s[1..s.len() - 1]).ok();
    }
    let norm = norm_komunikatu(s);
    if norm.is_empty() {
        None
    } else {
        FancyRegex::new(&escape_regex_pythona(&norm)).ok()
    }
}

/// `wystapienia(fm)` z `wiedza.py`: liczba wystąpień (pusto/nie-liczba = 0, nigdy ujemna).
pub fn wystapienia(fm: &Map<String, Value>) -> i64 {
    let s = match fm.get("wystapienia") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "0".to_owned(),
    };
    parsuj::<i64>(&s).unwrap_or(0).max(0)
}

/// `jak_poprawnie(tresc)` z `wiedza.py`: akapit „Jak poprawnie: …” w jednej linii, bez pogrubień i z etykietami
/// zamiast linków; pusto, gdy go nie ma.
pub fn jak_poprawnie(tresc: &str) -> String {
    let Some(m) = JAK_START_RE.find(tresc) else {
        return String::new();
    };
    let reszta = &tresc[m.end()..];
    let koniec = [
        JAK_BLANK_RE.find(reszta).map(|x| x.start()),
        JAK_ETYKIETA_RE.find(reszta).map(|x| x.start()),
        JAK_NAGLOWEK_RE.find(reszta).map(|x| x.start()),
    ]
    .into_iter()
    .flatten()
    .min()
    .unwrap_or(reszta.len());
    let surowy = system::py_strip(&reszta[..koniec]);
    if surowy.is_empty() {
        return String::new();
    }
    let podmieniony = LINK_RE.replace_all(surowy, |caps: &regex::Captures<'_>| {
        let cel = caps.get(1).map_or("", |m| m.as_str());
        let etykieta = caps.get(3).map_or("", |m| m.as_str());
        let wybrana = if etykieta.is_empty() { cel } else { etykieta };
        system::py_strip(wybrana).to_owned()
    });
    let bez = podmieniony.replace("**", "");
    system::py_split(&bez).collect::<Vec<_>>().join(" ")
}

/// `lint_bledu(n)` z `wiedza.py`: (błędy, ostrzeżenia) notatki księgi błędów.
pub(crate) fn lint_bledu(n: &crate::skarbiec::Notatka) -> (Vec<String>, Vec<String>) {
    let mut bledy = Vec::new();
    let mut ostrz = Vec::new();
    let syg = sygnatury(&n.fm);
    for s in &syg {
        if wzorzec_sygnatury(s).is_none() {
            bledy.push(format!(
                "błędne wyrażenie w sygnaturze `{}`",
                s.chars().take(60).collect::<String>()
            ));
        }
    }
    if let Some(v) = n.fm.get("wystapienia")
        && !matches!(v, Value::Null)
        && !(matches!(v, Value::String(s) if s.is_empty()))
        && !tekst_pythona(v).chars().all(|c| c.is_numeric())
    {
        bledy.push(format!("`wystapienia: {}` nie jest liczbą", tekst_pythona(v)));
    }
    if syg.is_empty() {
        ostrz.push("błąd bez sygnatur (wtyczka nie przypomni go pod wynikiem narzędzia)".to_owned());
    }
    if jak_poprawnie(&n.tresc).is_empty() {
        ostrz.push("błąd bez akapitu „Jak poprawnie:”".to_owned());
    }
    if n.typ() != "blad" {
        ostrz.push(format!("w księdze błędów typ `{}` zamiast `blad`", n.typ()));
    }
    (bledy, ostrz)
}

pub(crate) fn licznik_bledow(stan: &Path) -> Map<String, Value> {
    let p = stan.join("bledy-licznik.json");
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(m)) => m,
        _ => Map::new(),
    }
}

pub(crate) fn wiersz_bledu(sk: &Skarbiec, sciezka: &str, tytul: &str, licznik: &Map<String, Value>) -> String {
    let n = sk.wczytaj(sciezka).ok();
    let ile = n.as_ref().map(|n| wystapienia(&n.fm)).unwrap_or(0);
    let lic = licznik.get(sciezka).and_then(Value::as_object);
    let przyp = match lic {
        Some(l) if l.get("przypomnien").is_some_and(prawdziwa) => {
            let ostatnio = l.get("ostatnio").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
            let ile = l
                .get("przypomnien")
                .map(tekst_pythona)
                .unwrap_or_else(|| "0".to_owned());
            format!(" · przypomniano: {ile} (ostatnio {ostatnio})")
        }
        _ => String::new(),
    };
    format!("- [[{sciezka}|{tytul}]] · wystąpień: {ile}{przyp}")
}

fn nazwy_nieprzenosne(sk: &Skarbiec) -> Result<Vec<String>, Blad> {
    let mut out = Vec::new();
    chodz_nieprzenosne(sk, &sk.root, &mut out)?;
    Ok(out)
}

fn chodz_nieprzenosne(sk: &Skarbiec, katalog: &Path, out: &mut Vec<String>) -> Result<(), Blad> {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Ok(());
    };
    let mut katalogi: Vec<String> = Vec::new();
    let mut pliki: Vec<String> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        let Ok(ft) = wpis.file_type() else {
            continue;
        };
        if ft.is_dir() {
            if !nazwa.starts_with('.') {
                katalogi.push(nazwa);
            }
        } else if nazwa.ends_with(".md") {
            pliki.push(nazwa);
        }
    }
    katalogi.sort();
    let mut wszystkie: Vec<String> = katalogi.to_vec();
    wszystkie.extend(pliki.iter().cloned());
    wszystkie.sort();
    let rel_kat = if katalog == sk.root {
        String::new()
    } else {
        katalog
            .strip_prefix(&sk.root)
            .map(crate::skarbiec::as_posix)
            .unwrap_or_default()
    };
    let mut wg_liter: Vec<(String, Vec<String>)> = Vec::new();
    let mut wg_liter_indeks: HashMap<String, usize> = HashMap::new();
    for nazwa in &wszystkie {
        let rel = if rel_kat.is_empty() {
            nazwa.clone()
        } else {
            format!("{rel_kat}/{nazwa}")
        };
        let klucz = nazwa.as_str().nfc().collect::<String>().to_lowercase();
        if let Some(&i) = wg_liter_indeks.get(&klucz) {
            wg_liter[i].1.push(rel.clone());
        } else {
            wg_liter_indeks.insert(klucz.clone(), wg_liter.len());
            wg_liter.push((klucz, vec![rel.clone()]));
        }
        if let Some(powod) = nieprzenosna(nazwa) {
            out.push(format!("nazwa nieprzenośna ({powod}): `{rel}`"));
        } else if nazwa.ends_with(".md") {
            let pelna = tekst_sciezki(&katalog.join(nazwa));
            let dl = pelna.chars().count();
            if dl > MAX_SCIEZKI {
                out.push(format!(
                    "ścieżka dłuższa niż {MAX_SCIEZKI} znaków ({dl}; Windows bez długich ścieżek jej nie otworzy): `{rel}`"
                ));
            }
        }
    }
    for (_, rels) in wg_liter {
        if rels.len() > 1 {
            out.push(format!(
                "nazwy różnią się tylko wielkością liter (Windows i macOS widzą jeden plik): {}",
                rels.iter().map(|r| format!("`{r}`")).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    for nazwa in &katalogi {
        chodz_nieprzenosne(sk, &katalog.join(nazwa), out)?;
    }
    Ok(())
}

pub fn lint(sk: &Skarbiec, ix: &mut Indeks) -> Result<Value, Blad> {
    ix.odswiez(false, &mut |tekst| eprintln!("{tekst}"))?;
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    let mut info: Vec<String> = Vec::new();
    let (zbior, znane) = sk.mapa();
    let skrypty_repo: Option<HashSet<String>> = {
        let p = sk.stan.join("wiedza-kod.json");
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1).ok().and_then(|tekst| {
            serde_json::from_str::<Value>(&tekst)
                .ok()
                .and_then(|v| v.get("skrypty").and_then(Value::as_array).cloned())
                .map(|a| {
                    a.into_iter()
                        .filter_map(|x| x.as_str().map(str::to_owned))
                        .collect::<HashSet<String>>()
                })
        })
    };
    let wiersze = ix.notatki()?;
    let mut notatki: BTreeMap<String, crate::indeks::WierszPliku> = BTreeMap::new();
    for r in wiersze {
        notatki.insert(r.sciezka.clone(), r);
    }
    let linki = ix.linki()?;
    let mut we_reczne: HashMap<String, i64> = HashMap::new();
    for l in &linki {
        if l.rozwiazany && !l.auto_ {
            *we_reczne.entry(l.do_.clone()).or_insert(0) += 1;
        }
    }
    for l in &linki {
        if !l.rozwiazany && !l.z.starts_with("zrodla/") {
            bledy.push(format!("martwy link `[[{}]]` w [[{}]]", l.do_, l.z));
        }
    }
    let mut tytuly: Vec<(String, Vec<String>)> = Vec::new();
    let mut tytuly_indeks: HashMap<String, usize> = HashMap::new();
    for (rel, r) in &notatki {
        if rel.starts_with("zrodla/") || rel.starts_with("skrzynka/") {
            continue;
        }
        let nazwa = rel.rsplit('/').next().unwrap_or(rel.as_str());
        let mut zle: Vec<char> = nazwa.chars().filter(|c| ZAKAZANE_W_NAZWIE.contains(*c)).collect();
        zle.sort();
        zle.dedup();
        if !zle.is_empty() {
            bledy.push(format!(
                "nazwa pliku z zakazanymi znakami {}: [[{rel}]]",
                zle.into_iter().collect::<String>()
            ));
        }
        let n = sk.wczytaj(rel)?;
        if let Some(sekret) = zawiera_sekret(&n.tresc) {
            bledy.push(format!("sekret w treści ({sekret}): [[{rel}]]"));
        }
        let p = sk.plik(rel)?;
        let zly = if p.exists() {
            zly_naglowek(&crate::skarbiec::czytaj_tekst_zastepczo(&p)?)
        } else {
            String::new()
        };
        if !zly.is_empty() {
            let krotki: String = zly.chars().take(80).collect();
            bledy.push(format!(
                "frontmatter nie jest poprawnym YAML (wartość w cudzysłów): `{krotki}` w [[{rel}]]"
            ));
        }
        if rel.starts_with("archiwum/") || n.typ() == "tozsamosc" {
            continue;
        }
        if let Some(repo) = &skrypty_repo
            && O_FLOCIE.iter().any(|p| rel.starts_with(p))
            && !r.hub
        {
            let mut znalezione: BTreeSet<String> = BTreeSet::new();
            for caps in SKRYPT_RE.captures_iter(&n.tresc) {
                if let Some(m) = caps.get(1) {
                    znalezione.insert(m.as_str().to_owned());
                }
            }
            for nazwa_s in znalezione {
                let polecenie = nazwa_s
                    .rsplit_once('.')
                    .map_or(nazwa_s.as_str(), |(p, _)| p)
                    .replace('-', "_");
                if !repo.contains(&nazwa_s) && !repo.contains(&polecenie) {
                    ostrz.push(format!(
                        "nieaktualna wobec repo: skryptu `{nazwa_s}` nie ma we flocie: [[{rel}]]"
                    ));
                }
            }
        }
        let wlasny_format = BEZ_FRONTMATTERU.iter().any(|p| rel.starts_with(p)) && !r.hub;
        let typ = n.typ();
        if !wlasny_format {
            let brak: Vec<&str> = WYMAGANE
                .iter()
                .copied()
                .filter(|k| !n.fm.get(*k).is_some_and(prawdziwa))
                .collect();
            if !brak.is_empty() {
                bledy.push(format!("brak kluczy {}: [[{rel}]]", brak.join(", ")));
            }
            if !typ.is_empty() && !TYPY.contains(&typ.as_str()) {
                bledy.push(format!("typ spoza schematu `{typ}`: [[{rel}]]"));
            }
            let st = wartosc_str_or_empty(&n.fm, "status");
            if !st.is_empty() && !STATUSY.contains(&st.as_str()) {
                bledy.push(format!("status spoza schematu `{st}`: [[{rel}]]"));
            }
            for k in ["utworzono", "zmieniono", "wazne_do"] {
                if let Some(v) = n.fm.get(k)
                    && prawdziwa(v)
                {
                    let s = tekst_pythona(v);
                    if !DATA_RE.is_match(&s) {
                        bledy.push(format!("data `{k}: {s}` nie jest RRRR-MM-DD: [[{rel}]]"));
                    }
                }
            }
            if !BEZ_ZRODLA.contains(&typ.as_str()) && !n.fm.get("zrodlo").is_some_and(prawdziwa) {
                bledy.push(format!("brak źródła (`zrodlo:`): [[{rel}]]"));
            }
            if st == "sprzeczna" {
                info.push(format!("sprzeczność do rozstrzygnięcia: [[{rel}]]"));
            }
            if st == "do-sprawdzenia" {
                info.push(format!("do sprawdzenia: [[{rel}]]"));
            }
            let wd = wartosc_str_or_empty(&n.fm, "wazne_do");
            if !wd.is_empty() && DATA_RE.is_match(&wd) && wd < dzis() {
                ostrz.push(format!("przeterminowana (`wazne_do: {wd}`): [[{rel}]]"));
            }
            let limit = match typ.as_str() {
                "hub" => 400,
                "agent" => 600,
                "projekt" => 400,
                _ => 250,
            };
            if n.slowa > limit && !rel.starts_with("tematy/") {
                ostrz.push(format!("za długa ({} słów, limit {limit}): [[{rel}]]", n.slowa));
            }
            if !r.hub && n.streszczenie.is_empty() {
                ostrz.push(format!("bez streszczenia (pierwszy akapit po tytule): [[{rel}]]"));
            }
            if !r.hub && rel.starts_with("bledy/") {
                let (bledy_k, ostrz_k) = lint_bledu(&n);
                for b in bledy_k {
                    bledy.push(format!("{b}: [[{rel}]]"));
                }
                for o in ostrz_k {
                    ostrz.push(format!("{o}: [[{rel}]]"));
                }
            }
        }
        if !r.hub && !wlasny_format && !BEZ_ZRODLA.contains(&typ.as_str()) && rel.as_str() != "fleet/lekcje" {
            let reczne: Vec<String> = n
                .linki
                .iter()
                .filter_map(|(c, _, auto)| if *auto { None } else { Some(c.clone()) })
                .collect();
            let mut cele: Vec<Option<String>> = Vec::new();
            for c in &reczne {
                cele.push(sk.rozwiaz(c, Some(&znane), Some(&zbior))?);
            }
            let folder = n.folder();
            let hub_folderu = match hub_folder(&folder) {
                Some((hub, _)) => format!("{folder}/{hub}"),
                None => String::new(),
            };
            if !hub_folderu.is_empty()
                && !cele.iter().any(|c| c.as_deref() == Some(hub_folderu.as_str()))
                && !cele.iter().any(|c| {
                    c.as_deref().is_some_and(|c| {
                        c.starts_with(&format!("{folder}/")) && c.rsplit('/').next().unwrap_or(c).starts_with("_hub-")
                    })
                })
            {
                ostrz.push(format!("bez linku do huba folderu: [[{rel}]]"));
            }
            if !cele.iter().any(|c| {
                c.as_deref()
                    .is_some_and(|c| c.split('/').next() != Some(folder.as_str()))
            }) {
                ostrz.push(format!("bez linku do innego folderu: [[{rel}]]"));
            }
            if we_reczne.get(rel).copied().unwrap_or(0) == 0 {
                ostrz.push(format!("sierota (linkuje tylko lista huba): [[{rel}]]"));
            }
        }
        if !r.hub {
            let slowa: BTreeSet<String> = SLOWO_RE
                .find_iter(&bez_ogonkow(&n.tytul).to_lowercase())
                .map(|m| m.as_str().to_owned())
                .collect();
            let klucz = slowa
                .into_iter()
                .filter(|w| !STOPSLOWA.contains(w))
                .collect::<Vec<_>>()
                .join(" ");
            if !klucz.is_empty() {
                if let Some(&i) = tytuly_indeks.get(&klucz) {
                    tytuly[i].1.push(rel.clone());
                } else {
                    tytuly_indeks.insert(klucz.clone(), tytuly.len());
                    tytuly.push((klucz, vec![rel.clone()]));
                }
            }
        }
    }
    for (_, rels) in &tytuly {
        if rels.len() > 1 {
            ostrz.push(format!(
                "duplikat tytułu: {}",
                rels.iter().map(|r| format!("[[{r}]]")).collect::<Vec<_>>().join(", ")
            ));
        }
    }
    let mut slowa_t: Vec<(String, HashSet<String>)> = Vec::new();
    let mut slowa_map: HashMap<String, HashSet<String>> = HashMap::new();
    for (klucz, _) in &tytuly {
        let ws: HashSet<String> = klucz.split(' ').map(str::to_owned).collect();
        if ws.len() >= 3 {
            slowa_map.insert(klucz.clone(), ws.clone());
            slowa_t.push((klucz.clone(), ws));
        }
    }
    let mut odwrotny: HashMap<String, Vec<String>> = HashMap::new();
    for (k, ws) in &slowa_t {
        for w in ws {
            odwrotny.entry(w.clone()).or_default().push(k.clone());
        }
    }
    let mut pary: BTreeSet<(String, String)> = BTreeSet::new();
    for (k, ws) in &slowa_t {
        let mut kand: HashMap<String, usize> = HashMap::new();
        for w in ws {
            if let Some(lista) = odwrotny.get(w) {
                for k2 in lista {
                    if k2 != k {
                        *kand.entry(k2.clone()).or_insert(0) += 1;
                    }
                }
            }
        }
        for (k2, wspolne) in kand {
            if wspolne >= 2 {
                let Some(ws2) = slowa_map.get(&k2) else {
                    continue;
                };
                let suma = ws.union(ws2).count();
                if suma > 0 && wspolne as f64 / suma as f64 >= 0.8 {
                    let para = if k < &k2 { (k.clone(), k2) } else { (k2, k.clone()) };
                    pary.insert(para);
                }
            }
        }
    }
    for (k, k2) in pary {
        if let (Some(i), Some(j)) = (tytuly_indeks.get(&k), tytuly_indeks.get(&k2)) {
            ostrz.push(format!(
                "podobne tytuły: [[{}]] i [[{}]]",
                tytuly[*i].1[0], tytuly[*j].1[0]
            ));
        }
    }
    for folder in FOLDERY_SKARBCA.iter() {
        if folder.nazwa.is_empty()
            || folder.nazwa == "orzeczenia"
            || folder.nazwa == "jarvo"
            || folder.nazwa == "archiwum"
            || folder.hub.is_empty()
        {
            continue;
        }
        let prefiks = format!("{}/", folder.nazwa);
        let ile = notatki
            .values()
            .filter(|r| r.sciezka.starts_with(&prefiks) && !r.hub)
            .count();
        if ile < 3 {
            info.push(format!("cienki folder `{}/` ({ile} notatek)", folder.nazwa));
        }
    }
    let szkice: Vec<(String, f64)> = {
        let kat = sk.root.join("skrzynka");
        let mut v = Vec::new();
        if let Ok(wpisy) = fs::read_dir(&kat) {
            for w in wpisy.flatten() {
                let nazwa = w.file_name().to_string_lossy().into_owned();
                if !nazwa.ends_with(".md") {
                    continue;
                }
                if let Ok(meta) = w.metadata() {
                    v.push((nazwa, mtime_f64(&meta)));
                }
            }
        }
        v
    };
    if !szkice.is_empty() {
        let teraz = czas_epoch();
        let stare = szkice.iter().filter(|(_, mt)| teraz - *mt > 7.0 * 86400.0).count();
        let mut linia = format!("szkice w skrzynce: {}", szkice.len());
        if stare > 0 {
            linia.push_str(&format!(" (starsze niż 7 dni: {stare})"));
        }
        info.push(linia);
    }
    ostrz.extend(nazwy_nieprzenosne(sk)?);
    let liczba_notatek = notatki
        .keys()
        .filter(|r| !POZA_WYSZUKIWANIEM.iter().any(|p| r.as_str().starts_with(*p)))
        .count();
    let mut raport = Map::new();
    raport.insert(
        "bledy".to_owned(),
        Value::Array(bledy.iter().cloned().map(Value::String).collect()),
    );
    raport.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrz.iter().cloned().map(Value::String).collect()),
    );
    raport.insert(
        "informacje".to_owned(),
        Value::Array(info.iter().cloned().map(Value::String).collect()),
    );
    raport.insert("notatek".to_owned(), Value::from(liczba_notatek as i64));
    raport.insert("data".to_owned(), Value::String(dzis()));
    let mut linie = vec![
        format!("# Lint skarbca ({})", dzis()),
        String::new(),
        format!(
            "Notatek: {liczba_notatek} · błędy: {} · ostrzeżenia: {} · informacje: {}",
            bledy.len(),
            ostrz.len(),
            info.len()
        ),
        String::new(),
    ];
    for (naglowek, lista) in [("Błędy", &bledy), ("Ostrzeżenia", &ostrz), ("Informacje", &info)] {
        linie.push(format!("## {naglowek}"));
        linie.push(String::new());
        if lista.is_empty() {
            linie.push("- brak".to_owned());
        } else {
            for x in lista {
                linie.push(format!("- {x}"));
            }
        }
        linie.push(String::new());
    }
    sk.zapisz_plik("LINT", &linie.join("\n"))?;
    let mut podsumowanie = Map::new();
    podsumowanie.insert("data".to_owned(), Value::String(dzis()));
    podsumowanie.insert("notatek".to_owned(), Value::from(liczba_notatek as i64));
    podsumowanie.insert("bledy".to_owned(), Value::from(bledy.len() as i64));
    podsumowanie.insert("ostrzezenia".to_owned(), Value::from(ostrz.len() as i64));
    podsumowanie.insert("informacje".to_owned(), Value::from(info.len() as i64));
    podsumowanie.insert(
        "pierwsze_bledy".to_owned(),
        Value::Array(bledy.iter().take(5).cloned().map(Value::String).collect()),
    );
    let tresc = format!("{}\n", dumps(&Value::Object(podsumowanie), false, false, Some(1)));
    let cel = sk.stan.join("wiedza-lint.json");
    let stara = przenosne::czytaj_tekst(&cel, Kodowanie::Utf8, 1).ok();
    if stara.as_deref() != Some(tresc.as_str()) {
        let _ = przenosne::zapisz_tekst(&cel, &tresc, None);
    }
    Ok(Value::Object(raport))
}

#[cfg(test)]
mod testy {
    use super::*;

    const SYGNATURA_DECYZJI: &str =
        r#"/(decyzj\w* właściciela|właściciel zdecydował|zgod\w* właściciela)(?![^"]{0,60}")/"#;

    #[test]
    fn sygnatura_z_repo_przyjmuje_pozytywna_i_wyklucza_cytat() {
        let wzor = wzorzec_sygnatury(SYGNATURA_DECYZJI).expect("sygnatura z repo ma być poprawna");
        let pozytywny = norm_komunikatu("Decyzja właściciela z 23:15");
        assert!(wzor.is_match(&pozytywny).unwrap());
        let wykluczony = norm_komunikatu("Decyzja właściciela: „tak” 23:15");
        assert!(!wzor.is_match(&wykluczony).unwrap());
    }

    #[test]
    fn sygnatura_z_bledna_skladnia_to_none() {
        assert!(wzorzec_sygnatury("/(niedomkniety/").is_none());
        assert!(wzorzec_sygnatury("/(?!/").is_none());
    }
}
