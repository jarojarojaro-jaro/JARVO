//! Panel wiedzy (Mózg): port `wiedza/plugin/dashboard/panel.py` z c69cbc2b oraz
//! `Indeks.graf` (`wiedza/wiedza.py` 1831-1908) i odczytu/zapisu pamięci (2610-2882),
//! których nie ma publicznie w `jarvo-skarbiec::pamiec`.
//!
//! Wejście: `panel(ix, dane, operacja, args, hermes)`, gdzie `operacja` to nazwa metody
//! `Panel` (`note`, `historia`, `graph`, `search`, `add_remark`, `pamiec`,
//! `zapisz_pamiec`), a `args` to obiekt nazwanych parametrów tej metody.
//!
//! Błędy:
//! - `BladPamieci` (kod, opis, status HTTP, dane) wraca jako `Ok({"blad", "kod",
//!   "status", "dane"})`; cienki styk Pythona robi z tego `BladPamieci(kod, blad,
//!   status, **dane)` i `jako_json()`.
//! - `ValueError` / `FileNotFoundError` i błędy systemu wracają jako `Err(Blad)`
//!   (`ZlaWartosc`, `BrakPliku`, `Blad::System` z ENOENT); styk mapuje je na te same
//!   wyjątki Pythona.
//!
//! Skaner zagrożeń Hermesa jest wołany przez `hermes("first_threat_message",
//! [tekst, "strict"])`: wynik prawdziwy to komunikat blokady, `null`/pusty/fałsz to
//! brak zagrożenia, a `Err` przerywa zapis (brak `tools.threat_patterns` styk
//! oddaje jako `Ok(null)`, tak jak `_skaner()` zwraca `None`).
//!
//! Bazy: panel dostaje `Indeks` (wiedza.db) od wołającego; pamięć Hermesa to pliki
//! `memories/MEMORY.md` i `memories/USER.md` (bez SQLite).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

use jarvo_skarbiec::indeks::{Indeks, WierszPliku};
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, Blokada, HUB_AGENTA_RE, KSIEGA, LIMITY_PAMIECI, LUSTRO_REPO, MAX_STRESZCZENIA_HUBA, NOTATKI_PAMIECI,
    NOTATKI_PAMIECI_AGENTA, PLIKI_PAMIECI, PROFIL_TOZSAMOSCI, SEPARATOR_PAMIECI, SUROWE, Skarbiec, TOZSAMOSC, TYPY,
    dzis, hub_folder, mtime_f64, nazwa_pliku, podziel, podsumowanie_huba, wartosc_str_or_empty, zawiera_sekret,
};

const ZASIANE_BLEDY: &str = "bledy-zasiane.json";

/// `korzen_danych(hermes_home)` z `panel.py`: katalog danych z profilu Hermesa (`.../profiles/<agent>` → dwa poziomy wyżej).
pub fn korzen_danych(hermes_home: &str) -> PathBuf {
    let h = system::pathlib(std::ffi::OsStr::new(hermes_home));
    let rodzic = h.parent().map(Path::to_path_buf);
    if rodzic
        .as_deref()
        .and_then(Path::file_name)
        .is_some_and(|n| n.to_str() == Some("profiles"))
    {
        let wynik = rodzic
            .as_deref()
            .and_then(Path::parent)
            .map_or_else(|| h.clone(), Path::to_path_buf);
        system::pathlib(wynik.as_os_str())
    } else {
        h
    }
}

enum BladPanelu {
    Pamieci {
        kod: &'static str,
        opis: String,
        status: i64,
        dane: Map<String, Value>,
    },
    Blad(Blad),
}

impl From<Blad> for BladPanelu {
    fn from(blad: Blad) -> Self {
        BladPanelu::Blad(blad)
    }
}

fn wartosc_bledu(opis: impl Into<String>) -> BladPanelu {
    BladPanelu::Blad(Blad::komunikat(Rodzaj::ZlaWartosc, opis))
}

fn brak_pliku(opis: impl Into<String>) -> BladPanelu {
    BladPanelu::Blad(Blad::komunikat(Rodzaj::BrakPliku, opis))
}

fn blad_pamieci(kod: &'static str, opis: impl Into<String>, status: i64, dane: Map<String, Value>) -> BladPanelu {
    BladPanelu::Pamieci {
        kod,
        opis: opis.into(),
        status,
        dane,
    }
}

fn dane_indeks(indeks: usize) -> Map<String, Value> {
    let mut dane = Map::new();
    dane.insert("indeks".to_owned(), Value::from(indeks as i64));
    dane
}

/// Punkt wejścia panelu Mózgu. `operacja` to nazwa metody `Panel`, `args` obiekt nazwanych parametrów.
pub fn panel(
    ix: &mut Indeks,
    dane: Option<&Path>,
    operacja: &str,
    args: &Value,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Value, Blad> {
    let wynik = match operacja {
        "note" => op_note(ix, args),
        "historia" => op_historia(ix, args),
        "graph" => op_graph(ix),
        "search" => op_search(ix, args),
        "add_remark" => op_add_remark(ix, args),
        "pamiec" => op_pamiec(ix, dane, args),
        "zapisz_pamiec" => op_zapisz_pamiec(ix, dane, args, hermes),
        _ => Err(wartosc_bledu(format!("nieznana operacja panelu: {operacja}"))),
    };
    match wynik {
        Ok(v) => Ok(v),
        Err(BladPanelu::Blad(b)) => Err(b),
        Err(BladPanelu::Pamieci { kod, opis, status, dane }) => {
            let mut m = Map::new();
            m.insert("blad".to_owned(), Value::String(opis));
            m.insert("kod".to_owned(), Value::String(kod.to_owned()));
            m.insert("status".to_owned(), Value::from(status));
            m.insert("dane".to_owned(), Value::Object(dane));
            Ok(Value::Object(m))
        }
    }
}

// ------------------------------------------------------------------------------------------------ argumenty

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn arg_tekst(args: &Value, klucze: &[&str], domyslny: &str) -> String {
    for klucz in klucze {
        if let Some(v) = args.get(*klucz) {
            if !prawdziwa(v) {
                return domyslny.to_owned();
            }
            return tekst_pythona(v);
        }
    }
    domyslny.to_owned()
}

fn arg_sciezka(args: &Value) -> String {
    arg_tekst(args, &["sciezka", "path"], "")
}

fn arg_liczba(args: &Value, klucz: &str, domyslna: i64) -> i64 {
    match args.get(klucz) {
        None | Some(Value::Null) => domyslna,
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
                f.trunc() as i64
            } else {
                domyslna
            }
        }
        Some(Value::String(s)) => s.trim().parse::<i64>().unwrap_or(domyslna),
        _ => domyslna,
    }
}

// ------------------------------------------------------------------------------------------------ note / historia / graph

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    Blad::komunikat(Rodzaj::Sqlite, e.to_string())
}

fn op_note(ix: &mut Indeks, args: &Value) -> Result<Value, BladPanelu> {
    let sk = ix.sk.clone();
    let sciezka = arg_sciezka(args);
    let n = sk.wczytaj(&sciezka)?;
    ix.odswiez(false, &mut |_: &str| {})?;
    let we: Vec<(Option<String>, Option<String>, bool)> = {
        let db = ix.baza()?;
        let mut stmt = db
            .prepare(
                "SELECT l.z, p.tytul, l.auto FROM linki l JOIN pliki p ON p.sciezka = l.z \
                 WHERE l.do_ = ? AND l.rozwiazany = 1 ORDER BY l.auto, l.z",
            )
            .map_err(blad_sqlite)?;
        let wiersze = stmt
            .query_map(rusqlite::params![n.sciezka.as_str()], |r| {
                Ok((
                    r.get::<_, Option<String>>(0)?,
                    r.get::<_, Option<String>>(1)?,
                    r.get::<_, Option<i64>>(2)?.unwrap_or(0) != 0,
                ))
            })
            .map_err(blad_sqlite)?;
        let mut out = Vec::new();
        for w in wiersze {
            out.push(w.map_err(blad_sqlite)?);
        }
        out
    };
    let tytuly: HashMap<String, String> = ix.notatki()?.into_iter().map(|r| (r.sciezka, r.tytul)).collect();
    let (zbior, znane) = sk.mapa();
    let mut linki_wy = Vec::new();
    for (cel, etykieta, auto) in n.linki.iter() {
        let r = sk.rozwiaz(cel, Some(&znane), Some(&zbior))?;
        let cel_out = match &r {
            Some(s) if !s.is_empty() => s.clone(),
            _ => cel.clone(),
        };
        let klucz = r.as_deref().filter(|s| !s.is_empty()).unwrap_or("");
        let tytul = tytuly.get(klucz).cloned().unwrap_or_default();
        let mut m = Map::new();
        m.insert("cel".to_owned(), Value::String(cel_out));
        m.insert("etykieta".to_owned(), Value::String(etykieta.clone()));
        m.insert("istnieje".to_owned(), Value::Bool(r.is_some()));
        m.insert("auto".to_owned(), Value::Bool(*auto));
        m.insert("tytul".to_owned(), Value::String(tytul));
        linki_wy.push(Value::Object(m));
    }
    let zrodlo = wartosc_str_or_empty(&n.fm, "zrodlo");
    let mut zrodla = Vec::new();
    for z in zrodlo.split(';') {
        let tekst = system::py_strip(z);
        if tekst.is_empty() {
            continue;
        }
        let sciezka_z = if sk.istnieje(tekst)? {
            Value::String(tekst.to_owned())
        } else {
            Value::Null
        };
        let mut m = Map::new();
        m.insert("tekst".to_owned(), Value::String(tekst.to_owned()));
        m.insert("sciezka".to_owned(), sciezka_z);
        zrodla.push(Value::Object(m));
    }
    let mut linki_we = Vec::new();
    for (z, tytul, auto) in we {
        let mut m = Map::new();
        m.insert("z".to_owned(), z.map_or(Value::Null, Value::String));
        m.insert("tytul".to_owned(), tytul.map_or(Value::Null, Value::String));
        m.insert("auto".to_owned(), Value::Bool(auto));
        linki_we.push(Value::Object(m));
    }
    let historia = historia_impl(&sk, &n.sciezka, "8")?;
    let mut m = Map::new();
    m.insert("sciezka".to_owned(), Value::String(n.sciezka.clone()));
    m.insert("tytul".to_owned(), Value::String(n.tytul.clone()));
    m.insert("streszczenie".to_owned(), Value::String(n.streszczenie.clone()));
    m.insert("frontmatter".to_owned(), Value::Object(n.fm.clone()));
    m.insert("tresc".to_owned(), Value::String(n.tresc.clone()));
    m.insert("slowa".to_owned(), Value::from(n.slowa));
    m.insert("hub".to_owned(), Value::Bool(n.hub()));
    m.insert("folder".to_owned(), Value::String(n.folder()));
    m.insert("linki_wy".to_owned(), Value::Array(linki_wy));
    m.insert("linki_we".to_owned(), Value::Array(linki_we));
    m.insert("zrodla".to_owned(), Value::Array(zrodla));
    m.insert("historia".to_owned(), historia);
    Ok(Value::Object(m))
}

fn op_historia(ix: &mut Indeks, args: &Value) -> Result<Value, BladPanelu> {
    let sk = ix.sk.clone();
    let sciezka = arg_sciezka(args);
    let n_val = args.get("n").cloned().unwrap_or(Value::from(8));
    let n = tekst_pythona(&n_val);
    historia_impl(&sk, &sciezka, &n)
}

fn historia_impl(sk: &Skarbiec, sciezka: &str, n: &str) -> Result<Value, BladPanelu> {
    if !sk.root.join(".git").exists() {
        return Ok(Value::Array(Vec::new()));
    }
    let krotka = format!("-{n}");
    let plik = format!("{sciezka}.md");
    let Some(r) = sk.git(&[
        "log",
        krotka.as_str(),
        "--format=%h%x09%ad%x09%s",
        "--date=short",
        "--",
        plik.as_str(),
    ]) else {
        return Ok(Value::Array(Vec::new()));
    };
    if !r.status.success() {
        return Ok(Value::Array(Vec::new()));
    }
    let stdout = String::from_utf8_lossy(&r.stdout);
    let stdout = przenosne::nowe_linie(&stdout);
    let mut out = Vec::new();
    for linia in linie(&stdout) {
        let czesci: Vec<&str> = linia.splitn(3, '\t').collect();
        if czesci.len() == 3 {
            let mut m = Map::new();
            m.insert("rev".to_owned(), Value::String(czesci[0].to_owned()));
            m.insert("data".to_owned(), Value::String(czesci[1].to_owned()));
            m.insert("opis".to_owned(), Value::String(czesci[2].to_owned()));
            out.push(Value::Object(m));
        }
    }
    Ok(Value::Array(out))
}

fn op_graph(ix: &mut Indeks) -> Result<Value, BladPanelu> {
    ix.odswiez(false, &mut |_: &str| {})?;
    graf_impl(ix)
}

fn w_grafie(s: &str) -> bool {
    if !SUROWE.iter().any(|p| s.starts_with(p)) {
        return true;
    }
    s.strip_prefix(LUSTRO_REPO).is_some_and(|reszta| reszta.starts_with('/'))
}

fn zasiane_bledy(stan: &Path) -> HashMap<String, String> {
    let Ok(dane) = fs::read(stan.join(ZASIANE_BLEDY)) else {
        return HashMap::new();
    };
    let Ok(tekst) = std::str::from_utf8(&dane) else {
        return HashMap::new();
    };
    let tekst = przenosne::nowe_linie(tekst);
    let Ok(v) = serde_json::from_str::<Value>(&tekst) else {
        return HashMap::new();
    };
    let Value::Object(mapa) = v else {
        return HashMap::new();
    };
    let mut out = HashMap::new();
    for (k, val) in mapa.iter() {
        if let Value::String(s) = val
            && !s.is_empty()
        {
            out.insert(k.clone(), s.clone());
        }
    }
    out
}

fn wbudowana(sk: &Skarbiec, r: &WierszPliku, zasiane: &HashMap<String, String>) -> bool {
    let rel = &r.sciezka;
    if rel.strip_prefix(LUSTRO_REPO).is_some_and(|reszta| reszta.starts_with('/')) {
        return true;
    }
    if r.status == "generowane" {
        return !r.hub && !(rel.starts_with("jarvo/") || rel.starts_with("agenci/"));
    }
    let skrot = if rel.strip_prefix(KSIEGA).is_some_and(|reszta| reszta.starts_with('/')) {
        let nfc: String = rel.nfc().collect();
        zasiane.get(&nfc)
    } else {
        None
    };
    let Some(skrot) = skrot else {
        return false;
    };
    if skrot.is_empty() {
        return false;
    }
    let Ok(p) = sk.plik(rel) else {
        return false;
    };
    let Ok(dane) = fs::read(&p) else {
        return false;
    };
    let Ok(tekst) = std::str::from_utf8(&dane) else {
        return false;
    };
    let tekst = przenosne::nowe_linie(tekst);
    sha256_hex(tekst.as_bytes()) == skrot.as_str()
}

fn pola_mozgu(sk: &Skarbiec, rel: &str, hub: bool) -> Map<String, Value> {
    let Ok(p) = sk.plik(rel) else {
        return Map::new();
    };
    let Ok(dane) = fs::read(&p) else {
        return Map::new();
    };
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst);
    let (fm, tresc) = podziel(&tekst);
    let mut out = Map::new();
    for klucz in [
        "edycja",
        "pamiec",
        "profil",
        "plik",
        "zastapiona_przez",
        "wycofano",
        "streszczono",
    ] {
        if let Some(v) = fm.get(klucz)
            && prawdziwa(v)
        {
            out.insert(klucz.to_owned(), Value::String(tekst_pythona(v)));
        }
    }
    if hub {
        let p = podsumowanie_huba(&tresc);
        if !p.is_empty() {
            out.insert(
                "podsumowanie".to_owned(),
                Value::String(p.chars().take(MAX_STRESZCZENIA_HUBA).collect()),
            );
        }
    }
    out
}

fn graf_impl(ix: &Indeks) -> Result<Value, BladPanelu> {
    let sk = &ix.sk;
    let mut we: HashMap<String, i64> = HashMap::new();
    let mut wy: HashMap<String, i64> = HashMap::new();
    let mut linki: Vec<Map<String, Value>> = Vec::new();
    for l in ix.linki()? {
        if !l.rozwiazany {
            continue;
        }
        *we.entry(l.do_.clone()).or_insert(0) += 1;
        *wy.entry(l.z.clone()).or_insert(0) += 1;
        let mut m = Map::new();
        m.insert("z".to_owned(), Value::String(l.z));
        m.insert("do_".to_owned(), Value::String(l.do_));
        m.insert("auto".to_owned(), Value::Bool(l.auto_));
        linki.push(m);
    }
    let zasiane = zasiane_bledy(&sk.stan);
    let archiwum_prefix = format!("{ARCHIWUM}/");
    let mut wezly = Vec::new();
    for r in ix.notatki()? {
        if !w_grafie(&r.sciezka) {
            continue;
        }
        let mut w = Map::new();
        w.insert("id".to_owned(), Value::String(r.sciezka.clone()));
        w.insert("tytul".to_owned(), Value::String(r.tytul.clone()));
        w.insert("folder".to_owned(), Value::String(r.folder.clone()));
        w.insert("typ".to_owned(), Value::String(r.typ.clone()));
        w.insert("status".to_owned(), Value::String(r.status.clone()));
        w.insert("hub".to_owned(), Value::Bool(r.hub));
        w.insert("agent".to_owned(), Value::String(r.agent.clone()));
        w.insert("zmieniono".to_owned(), Value::String(r.zmieniono.clone()));
        w.insert(
            "we".to_owned(),
            Value::from(*we.get(&r.sciezka).unwrap_or(&0)),
        );
        w.insert(
            "wy".to_owned(),
            Value::from(*wy.get(&r.sciezka).unwrap_or(&0)),
        );
        if r.hub || r.typ == "tozsamosc" || r.sciezka.starts_with(&archiwum_prefix) {
            for (k, v) in pola_mozgu(sk, &r.sciezka, r.hub).iter() {
                w.insert(k.clone(), v.clone());
            }
        }
        if wbudowana(sk, &r, &zasiane) {
            w.insert("wbudowana".to_owned(), Value::Bool(true));
        }
        wezly.push(Value::Object(w));
    }
    let linki_out: Vec<Value> = linki
        .into_iter()
        .filter(|m| m.get("z").and_then(Value::as_str).is_some_and(w_grafie))
        .map(Value::Object)
        .collect();
    let mut out = Map::new();
    out.insert("wezly".to_owned(), Value::Array(wezly));
    out.insert("linki".to_owned(), Value::Array(linki_out));
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------------------------------------ search / add_remark

fn op_search(ix: &mut Indeks, args: &Value) -> Result<Value, BladPanelu> {
    let q = arg_tekst(args, &["q"], "");
    let q_obciete: String = q.chars().take(300).collect();
    let limit_raw = arg_liczba(args, "limit", 12);
    let limit = limit_raw.clamp(1, 30) as usize;
    let folder_raw = str_or_empty(args.get("folder"));
    let folder = if folder_raw.is_empty() {
        None
    } else {
        Some(folder_raw)
    };
    ix.odswiez(false, &mut |_: &str| {})?;
    let opcje = crate::szukanie::Szukanie {
        limit,
        folder: folder.as_deref(),
        agent: None,
        zrodla: false,
        zakres: &[],
        wektory: None,
        silnik: None,
        ..Default::default()
    };
    let wyniki = crate::szukanie::szukaj(ix, &q_obciete, opcje)?;
    Ok(Value::Array(wyniki))
}

fn op_add_remark(ix: &mut Indeks, args: &Value) -> Result<Value, BladPanelu> {
    let sk = ix.sk.clone();
    let sciezka = arg_sciezka(args);
    let n = sk.wczytaj(&sciezka)?;
    let uwaga_raw = str_or_empty(args.get("uwaga"));
    let uwaga_z: String = system::py_split(&uwaga_raw).collect::<Vec<_>>().join(" ");
    let uwaga: String = uwaga_z.chars().take(2000).collect();
    if uwaga.chars().count() < 5 {
        return Err(wartosc_bledu("uwaga jest za krótka"));
    }
    let typ_notatki = n.typ();
    let typ = if TYPY.iter().any(|t| *t == typ_notatki.as_str())
        && !matches!(typ_notatki.as_str(), "hub" | "orzeczenia" | "zrodlo")
    {
        typ_notatki
    } else {
        "fakt".to_owned()
    };
    let tytul: String = format!("Poprawka: {}", n.tytul).chars().take(70).collect();
    let tresc = format!("{uwaga}\n\nDotyczy notatki [[{}]].", n.sciezka);
    let zrodlo = format!("człowiek, Mózg ({})", dzis());
    let mut a = Map::new();
    a.insert("typ".to_owned(), Value::String(typ));
    a.insert("tytul".to_owned(), Value::String(tytul));
    a.insert("tresc".to_owned(), Value::String(tresc));
    a.insert("zrodlo".to_owned(), Value::String(zrodlo));
    a.insert("agent".to_owned(), Value::String("czlowiek".to_owned()));
    a.insert(
        "tagi".to_owned(),
        Value::Array(vec![Value::String("uwaga".to_owned())]),
    );
    a.insert("linki".to_owned(), Value::Null);
    a.insert("skad".to_owned(), Value::String("Mózg".to_owned()));
    a.insert("marka".to_owned(), Value::String(String::new()));
    a.insert("sygnatury_bledu".to_owned(), Value::Null);
    let rel = crate::zapisy::zapisz_szkic(&sk, &Value::Object(a))?;
    let mut out = Map::new();
    out.insert("szkic".to_owned(), Value::String(rel));
    Ok(Value::Object(out))
}

// ------------------------------------------------------------------------------------------------ pamięć: odczyt/zapis

struct PamiecOdczyt {
    wpisy: Vec<String>,
    wersja: String,
    uzyte: i64,
    zmieniono: String,
}

impl PamiecOdczyt {
    fn do_mapy(&self) -> Map<String, Value> {
        let mut m = Map::new();
        m.insert(
            "wpisy".to_owned(),
            Value::Array(self.wpisy.iter().cloned().map(Value::String).collect()),
        );
        m.insert("wersja".to_owned(), Value::String(self.wersja.clone()));
        m.insert("uzyte".to_owned(), Value::from(self.uzyte));
        m.insert("zmieniono".to_owned(), Value::String(self.zmieniono.clone()));
        m
    }
}

fn opis_os(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn czas_iso(mtime: f64) -> String {
    if mtime == 0.0 {
        return String::new();
    }
    use chrono::TimeZone;
    let sek = mtime.floor() as i64;
    match chrono::Local.timestamp_opt(sek, 0).single() {
        Some(dt) => dt.to_rfc3339_opts(chrono::SecondsFormat::Secs, false),
        None => String::new(),
    }
}

fn wpisy_z_pamieci(surowy: &str) -> Vec<String> {
    surowy
        .split(SEPARATOR_PAMIECI)
        .map(system::py_strip)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .collect()
}

fn nazwa_pliku_pamieci(cel: &str) -> Result<&'static str, BladPanelu> {
    for wpis in PLIKI_PAMIECI.iter() {
        if wpis.0 == cel {
            return Ok(wpis.1);
        }
    }
    Err(wartosc_bledu(format!(
        "nieznana pamięć `{cel}` (memory albo user)"
    )))
}

fn plik_pamieci(profil: &Path, cel: &str) -> Result<PathBuf, BladPanelu> {
    Ok(profil.join("memories").join(nazwa_pliku_pamieci(cel)?))
}

fn czytaj_pamiec(plik: &Path) -> Result<PamiecOdczyt, BladPanelu> {
    let nazwa = plik.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let (dane, mtime) = match fs::read(plik) {
        Ok(d) => match fs::metadata(plik) {
            Ok(meta) => (d, mtime_f64(&meta)),
            Err(e) if e.kind() == io::ErrorKind::NotFound => (Vec::new(), 0.0),
            Err(e) => return Err(wartosc_bledu(format!("nie czytam {nazwa}: {}", opis_os(&e)))),
        },
        Err(e) if e.kind() == io::ErrorKind::NotFound => (Vec::new(), 0.0),
        Err(e) => return Err(wartosc_bledu(format!("nie czytam {nazwa}: {}", opis_os(&e)))),
    };
    let bez_bom = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(dane.as_slice());
    let tekst = match std::str::from_utf8(bez_bom) {
        Ok(t) => t,
        Err(_) => {
            return Err(wartosc_bledu(format!(
                "{nazwa} nie jest poprawnym UTF-8 (Hermes też go nie zapisze)"
            )));
        }
    };
    let surowy = przenosne::nowe_linie(tekst);
    let mut wpisy: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for w in wpisy_z_pamieci(&surowy) {
        if widziane.insert(w.clone()) {
            wpisy.push(w);
        }
    }
    let wersja = sha256_hex(&dane);
    let uzyte = wpisy.join(SEPARATOR_PAMIECI).chars().count() as i64;
    let zmieniono = czas_iso(mtime);
    Ok(PamiecOdczyt {
        wpisy,
        wersja,
        uzyte,
        zmieniono,
    })
}

fn limity_z_configu(profil: &Path) -> Option<(Option<i64>, Option<i64>)> {
    let tekst = fs::read_to_string(profil.join("config.yaml")).ok()?;
    let tekst = przenosne::nowe_linie(&tekst);
    let linie_tekstu: Vec<&str> = tekst.lines().collect();
    let mut memory: Option<i64> = None;
    let mut user: Option<i64> = None;
    let mut i = 0usize;
    while i < linie_tekstu.len() {
        let linia = linie_tekstu[i];
        if let Some(wart) = linia.strip_prefix("memory:") {
            let reszta = wart.split('#').next().unwrap_or("").trim();
            if reszta.starts_with('{') && reszta.ends_with('}') {
                for czesc in reszta[1..reszta.len() - 1].split(',') {
                    if let Some((k, v)) = czesc.split_once(':') {
                        let k = k.trim().trim_matches(|c| c == '\'' || c == '"');
                        if let Some(n) = parsuj_limit(v) {
                            match k {
                                "memory_char_limit" => memory = Some(n),
                                "user_char_limit" => user = Some(n),
                                _ => {}
                            }
                        }
                    }
                }
            }
            i += 1;
            while i < linie_tekstu.len() {
                let l = linie_tekstu[i];
                if !l.trim().is_empty() && !matches!(l.chars().next(), Some(' ' | '\t')) {
                    break;
                }
                if let Some((k, v)) = l.trim().split_once(':') {
                    let k = k.trim().trim_matches(|c| c == '\'' || c == '"');
                    if let Some(n) = parsuj_limit(v) {
                        match k {
                            "memory_char_limit" => memory = Some(n),
                            "user_char_limit" => user = Some(n),
                            _ => {}
                        }
                    }
                }
                i += 1;
            }
            continue;
        }
        i += 1;
    }
    Some((memory, user))
}

fn parsuj_limit(v: &str) -> Option<i64> {
    let v = v.split('#').next().unwrap_or("").trim();
    let v = v.trim_matches(|c| c == '\'' || c == '"');
    let n = parsuj::<i64>(v)?;
    if n > 0 { Some(n) } else { None }
}

fn limity_pamieci(profil: &Path) -> (i64, i64) {
    let mut out = LIMITY_PAMIECI;
    if let Some((m, u)) = limity_z_configu(profil) {
        if let Some(v) = m {
            out.0 = v;
        }
        if let Some(v) = u {
            out.1 = v;
        }
        return out;
    }
    let dane = match fs::read(profil.join("config.yaml")) {
        Ok(d) => d,
        Err(_) => return out,
    };
    let tekst = String::from_utf8_lossy(&dane);
    let tekst = przenosne::nowe_linie(&tekst);
    let Ok(re) =
        regex::Regex::new(r"(?m)^memory:[ \t]*(?:#.*)?\n((?:[ \t]+.*(?:\n|$)|[ \t]*\n)*)")
    else {
        return out;
    };
    if let Some(caps) = re.captures(&tekst)
        && let Some(sekcja) = caps.get(1)
    {
        for (cel, klucz) in [("memory", "memory_char_limit"), ("user", "user_char_limit")] {
            let Ok(wzor) = regex::Regex::new(&format!(r#"(?m)^[ \t]+{klucz}:[ \t]*['"]?(\d+)"#)) else {
                continue;
            };
            if let Some(k) = wzor.captures(sekcja.as_str())
                && let Some(c) = k.get(1)
                && let Some(n) = parsuj::<i64>(c.as_str())
                && n > 0
            {
                if cel == "memory" {
                    out.0 = n;
                } else {
                    out.1 = n;
                }
            }
        }
    }
    out
}

struct ZamekPamieci {
    blokada: Option<przenosne::Blokada>,
}

impl Drop for ZamekPamieci {
    fn drop(&mut self) {
        if let Some(b) = self.blokada.take() {
            let _ = b.zwolnij();
        }
    }
}

#[cfg(unix)]
fn eloop() -> i32 {
    #[cfg(target_os = "linux")]
    {
        40
    }
    #[cfg(not(target_os = "linux"))]
    {
        62
    }
}

#[cfg(unix)]
fn ustaw_prawo(lock: &Path) -> Result<(), BladPanelu> {
    przenosne::chron(lock, Some(false)).map_err(BladPanelu::Blad)
}

#[cfg(not(unix))]
fn ustaw_prawo(_lock: &Path) -> Result<(), BladPanelu> {
    Ok(())
}

#[cfg(unix)]
fn sprawdz_lock_symlink(lock: &Path) -> Result<(), BladPanelu> {
    if let Ok(meta) = fs::symlink_metadata(lock)
        && meta.file_type().is_symlink()
    {
        let err = io::Error::from_raw_os_error(eloop());
        return Err(BladPanelu::Blad(Blad::systemu(err, lock)));
    }
    Ok(())
}

#[cfg(not(unix))]
fn sprawdz_lock_symlink(_lock: &Path) -> Result<(), BladPanelu> {
    Ok(())
}

fn zamek_pamieci(plik: &Path, czekaj_s: f64, wymagaj: bool) -> Result<Option<ZamekPamieci>, BladPanelu> {
    let nazwa = plik.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let lock = plik.with_file_name(format!("{nazwa}.lock"));
    if let Some(parent) = lock.parent() {
        fs::create_dir_all(parent).map_err(|e| BladPanelu::Blad(Blad::systemu(e, parent)))?;
    }
    sprawdz_lock_symlink(&lock)?;
    let zamek = przenosne::Zamek::new(&lock, false);
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    let mut prawo = false;
    loop {
        match zamek.zajmij(&mut || Ok::<(), io::Error>(())) {
            Ok(b) => {
                ustaw_prawo(&lock)?;
                return Ok(Some(ZamekPamieci { blokada: Some(b) }));
            }
            Err(e) if przenosne::zajety(&e) => {
                if !prawo {
                    ustaw_prawo(&lock)?;
                    prawo = true;
                }
                if Instant::now() >= koniec {
                    return Err(blad_pamieci(
                        "zajeta",
                        format!("{nazwa} zapisuje teraz Jarvo; spróbuj za chwilę"),
                        503,
                        Map::new(),
                    ));
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e @ Blad::System { sciezka: Some(_), .. }) => {
                return Err(BladPanelu::Blad(e));
            }
            Err(_) => {
                if !prawo {
                    ustaw_prawo(&lock)?;
                    prawo = true;
                }
                if wymagaj {
                    return Err(blad_pamieci(
                        "zajeta",
                        format!("{nazwa} zapisuje teraz Jarvo; spróbuj za chwilę"),
                        503,
                        Map::new(),
                    ));
                }
                return Ok(None);
            }
        }
    }
}

fn sprawdz_wpisy(
    wpisy: &Value,
    limit: i64,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Vec<String>, BladPanelu> {
    let Value::Array(lista) = wpisy else {
        return Err(blad_pamieci(
            "zly_wpis",
            "`wpisy` to lista tekstów",
            400,
            Map::new(),
        ));
    };
    let mut czyste: Vec<String> = Vec::new();
    for (i, w_val) in lista.iter().enumerate() {
        let Value::String(surowy) = w_val else {
            return Err(blad_pamieci(
                "zly_wpis",
                format!("wpis {} nie jest tekstem", i + 1),
                400,
                dane_indeks(i),
            ));
        };
        let w = system::py_strip(&surowy.replace("\r\n", "\n")).to_owned();
        if w.is_empty() {
            return Err(blad_pamieci(
                "pusty_wpis",
                format!("wpis {} jest pusty (usuń go albo wpisz treść)", i + 1),
                400,
                dane_indeks(i),
            ));
        }
        let proba = format!("a{SEPARATOR_PAMIECI}{w}{SEPARATOR_PAMIECI}b");
        let oczekiwane = vec!["a".to_owned(), w.clone(), "b".to_owned()];
        if wpisy_z_pamieci(&proba) != oczekiwane {
            return Err(blad_pamieci(
                "zly_wpis",
                format!(
                    "wpis {} ma znak „§” w osobnej linii (to separator wpisów)",
                    i + 1
                ),
                400,
                dane_indeks(i),
            ));
        }
        if let Some(pos) = czyste.iter().position(|x| x == &w) {
            return Err(blad_pamieci(
                "zly_wpis",
                format!("wpis {} powtarza wpis {}", i + 1, pos + 1),
                400,
                dane_indeks(i),
            ));
        }
        if let Some(sekret) = zawiera_sekret(&w) {
            return Err(blad_pamieci(
                "zly_wpis",
                format!("wpis {} zawiera sekret ({sekret}); sekrety tylko w sejfie", i + 1),
                400,
                dane_indeks(i),
            ));
        }
        let wynik_skanera = hermes("first_threat_message", serde_json::json!([w.as_str(), "strict"]))?;
        if prawdziwa(&wynik_skanera) {
            let powod = tekst_pythona(&wynik_skanera);
            return Err(blad_pamieci(
                "zly_wpis",
                format!("wpis {}: {powod}", i + 1),
                400,
                dane_indeks(i),
            ));
        }
        czyste.push(w);
    }
    let uzyte = czyste.join(SEPARATOR_PAMIECI).chars().count() as i64;
    if uzyte > limit {
        let mut dane = Map::new();
        dane.insert("limit".to_owned(), Value::from(limit));
        dane.insert("uzyte".to_owned(), Value::from(uzyte));
        return Err(blad_pamieci(
            "limit",
            format!("{uzyte} znaków z {limit}: skróć albo usuń wpisy"),
            400,
            dane,
        ));
    }
    Ok(czyste)
}

fn json_bez_powtorzen(tekst: &str) -> bool {
    let mut p = JsonParser { s: tekst, i: 0 };
    p.pomin_ws();
    if !p.wartosc() {
        return false;
    }
    p.pomin_ws();
    p.i == p.s.len()
}

struct JsonParser<'a> {
    s: &'a str,
    i: usize,
}

impl JsonParser<'_> {
    fn pomin_ws(&mut self) {
        while let Some(&b) = self.s.as_bytes().get(self.i) {
            if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                self.i += 1;
            } else {
                break;
            }
        }
    }

    fn napis(&mut self) -> Option<String> {
        if self.s.as_bytes().get(self.i) != Some(&b'"') {
            return None;
        }
        let start = self.i;
        self.i += 1;
        while let Some(&b) = self.s.as_bytes().get(self.i) {
            if b == b'\\' {
                self.i += 2;
                continue;
            }
            if b == b'"' {
                self.i += 1;
                return serde_json::from_str::<String>(&self.s[start..self.i]).ok();
            }
            self.i += 1;
        }
        None
    }

    fn wartosc(&mut self) -> bool {
        self.pomin_ws();
        match self.s.as_bytes().get(self.i).copied() {
            Some(b'{') => {
                self.i += 1;
                let mut klucze: HashSet<String> = HashSet::new();
                self.pomin_ws();
                if self.s.as_bytes().get(self.i) == Some(&b'}') {
                    self.i += 1;
                    return true;
                }
                loop {
                    self.pomin_ws();
                    let Some(klucz) = self.napis() else {
                        return false;
                    };
                    if !klucze.insert(klucz) {
                        return false;
                    }
                    self.pomin_ws();
                    if self.s.as_bytes().get(self.i) != Some(&b':') {
                        return false;
                    }
                    self.i += 1;
                    if !self.wartosc() {
                        return false;
                    }
                    self.pomin_ws();
                    match self.s.as_bytes().get(self.i).copied() {
                        Some(b',') => self.i += 1,
                        Some(b'}') => {
                            self.i += 1;
                            return true;
                        }
                        _ => return false,
                    }
                }
            }
            Some(b'[') => {
                self.i += 1;
                self.pomin_ws();
                if self.s.as_bytes().get(self.i) == Some(&b']') {
                    self.i += 1;
                    return true;
                }
                loop {
                    if !self.wartosc() {
                        return false;
                    }
                    self.pomin_ws();
                    match self.s.as_bytes().get(self.i).copied() {
                        Some(b',') => self.i += 1,
                        Some(b']') => {
                            self.i += 1;
                            return true;
                        }
                        _ => return false,
                    }
                }
            }
            Some(b'"') => self.napis().is_some(),
            Some(_) => {
                let start = self.i;
                while let Some(&b) = self.s.as_bytes().get(self.i) {
                    if matches!(b, b',' | b']' | b'}' | b' ' | b'\t' | b'\n' | b'\r') {
                        break;
                    }
                    self.i += 1;
                }
                self.i > start
            }
            None => false,
        }
    }
}

fn meta_agentow(stan: &Path) -> Result<Map<String, Value>, BladPanelu> {
    let plik = stan.join("wiedza-agenci.json");
    let dane = match fs::read(&plik) {
        Ok(d) => d,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(_) => return Err(wartosc_bledu("Nie można odczytać przypisań agentów w skarbcu.")),
    };
    let tekst = match std::str::from_utf8(&dane) {
        Ok(t) => t,
        Err(_) => return Err(wartosc_bledu("Nie można odczytać przypisań agentów w skarbcu.")),
    };
    let tekst = przenosne::nowe_linie(tekst);
    let v: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return Err(wartosc_bledu("Nie można odczytać przypisań agentów w skarbcu.")),
    };
    if !json_bez_powtorzen(&tekst) {
        return Err(wartosc_bledu("Nie można odczytać przypisań agentów w skarbcu."));
    }
    let Value::Object(mapa) = v else {
        return Err(wartosc_bledu("Nieprawidłowe przypisania agentów w skarbcu."));
    };
    if !mapa.values().all(Value::is_object) {
        return Err(wartosc_bledu("Nieprawidłowe przypisania agentów w skarbcu."));
    }
    Ok(mapa)
}

fn kapitalizuj(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(pierwszy) => {
            let mut out: String = pierwszy.to_uppercase().collect();
            out.push_str(&znaki.as_str().to_lowercase());
            out
        }
        None => String::new(),
    }
}

fn nazwy_agenta(agent: &str, meta: Option<&Map<String, Value>>) -> (String, String, String) {
    let mut hub = meta.map(|m| wartosc_str_or_empty(m, "hub")).unwrap_or_default();
    if !HUB_AGENTA_RE.is_match(&hub) || hub.split('/').nth(1) != Some(agent) {
        let krotka = nazwa_pliku(agent.strip_prefix("jarvo-").unwrap_or(agent)).replace(' ', "-");
        hub = format!("agenci/{agent}/_hub-{krotka}");
    }
    let k = hub
        .rsplit_once("/_hub-")
        .map_or_else(|| hub.clone(), |(_, k)| k.to_owned());
    let s = match meta.and_then(|m| m.get("short")) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => kapitalizuj(&k),
    };
    (hub, k, s)
}

fn notatka_pamieci(
    agent: &str,
    cel: &str,
    meta: Option<&Map<String, Value>>,
) -> Result<(String, String, String, String), BladPanelu> {
    if agent == PROFIL_TOZSAMOSCI {
        let wpis = NOTATKI_PAMIECI
            .iter()
            .find(|x| x.0 == cel)
            .ok_or_else(|| wartosc_bledu(format!("nieznana pamięć `{cel}` (memory albo user)")))?;
        let hub = hub_folder(TOZSAMOSC)
            .map(|(h, _)| h)
            .unwrap_or("_hub-jarvo");
        return Ok((
            wpis.1.to_owned(),
            wpis.2.to_owned(),
            wpis.3.to_owned(),
            format!("[[{TOZSAMOSC}/{hub}|Jarvo]]"),
        ));
    }
    let wpis = NOTATKI_PAMIECI_AGENTA
        .iter()
        .find(|x| x.0 == cel)
        .ok_or_else(|| wartosc_bledu(format!("nieznana pamięć `{cel}` (memory albo user)")))?;
    let (hub, k, s) = nazwy_agenta(agent, meta);
    let katalog = hub.rsplit_once('/').map_or("", |(a, _)| a);
    let rel = format!("{katalog}/{}", wpis.1.replace("{k}", &k));
    let tytul = wpis.2.replace("{s}", &s);
    let opis = wpis.3.replace("{s}", &s);
    Ok((rel, tytul, opis, format!("[[{hub}|{s}]]")))
}

fn stan_pamieci(
    profil: &Path,
    cel: &str,
    meta: Option<&Map<String, Value>>,
) -> Result<Value, BladPanelu> {
    let p = czytaj_pamiec(&plik_pamieci(profil, cel)?)?;
    let limity = limity_pamieci(profil);
    let limit = if cel == "memory" { limity.0 } else { limity.1 };
    let nazwa_profilu = profil.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let nazwa_pliku = nazwa_pliku_pamieci(cel)?;
    let notatka = notatka_pamieci(nazwa_profilu, cel, meta)?.0;
    let mut m = p.do_mapy();
    m.insert("limit".to_owned(), Value::from(limit));
    m.insert(
        "plik".to_owned(),
        Value::String(format!("profiles/{nazwa_profilu}/memories/{nazwa_pliku}")),
    );
    m.insert("notatka".to_owned(), Value::String(notatka));
    Ok(Value::Object(m))
}

fn agent_ok(agent: &str) -> bool {
    let znaki: Vec<char> = agent.chars().collect();
    if znaki.is_empty() || znaki.len() > 64 {
        return false;
    }
    let pierwszy = znaki[0];
    if !(pierwszy.is_ascii_lowercase() || pierwszy.is_ascii_digit()) {
        return false;
    }
    znaki[1..]
        .iter()
        .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || *c == '-')
}

fn profil_pamieci(
    sk: &Skarbiec,
    dane: Option<&Path>,
    profil: &str,
) -> Result<(PathBuf, String, Option<Map<String, Value>>), BladPanelu> {
    let Some(dane) = dane else {
        return Err(brak_pliku("brak katalogu danych (profil agenta nieznany)"));
    };
    let oczyszczony = system::py_strip(profil);
    let agent = if oczyszczony.is_empty() {
        PROFIL_TOZSAMOSCI.to_owned()
    } else {
        oczyszczony.to_owned()
    };
    let mut meta = None;
    if agent != PROFIL_TOZSAMOSCI {
        let flota = meta_agentow(&sk.stan)?;
        if !agent_ok(&agent) || !flota.contains_key(&agent) {
            let skrot: String = agent.chars().take(64).collect();
            return Err(wartosc_bledu(format!("`{skrot}` nie jest agentem floty")));
        }
        meta = flota.get(&agent).and_then(Value::as_object).cloned();
    }
    let katalog = dane.join("profiles").join(&agent);
    if !katalog.is_dir() {
        return Err(brak_pliku(format!("profil `{agent}` nie jest zainstalowany")));
    }
    Ok((katalog, agent, meta))
}

fn zapisz_jak_hermes(plik: &Path, tresc: &str) -> Result<(), Blad> {
    let cel = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.to_path_buf());
    let tresc = if cfg!(windows) {
        tresc.replace('\n', "\r\n")
    } else {
        tresc.to_owned()
    };
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 10)
}

fn zapisz_pamiec_pamieci(
    profil: &Path,
    cel: &str,
    wpisy: &Value,
    wersja: &str,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
    meta: Option<&Map<String, Value>>,
) -> Result<Value, BladPanelu> {
    let plik = plik_pamieci(profil, cel)?;
    let limity = limity_pamieci(profil);
    let limit = if cel == "memory" { limity.0 } else { limity.1 };
    let czyste = sprawdz_wpisy(wpisy, limit, hermes)?;
    let zamek = zamek_pamieci(&plik, 10.0, false)?;
    let teraz = czytaj_pamiec(&plik)?;
    if wersja != teraz.wersja.as_str() {
        let aktualna = stan_pamieci(profil, cel, meta)?;
        let mut dane = Map::new();
        dane.insert("aktualna".to_owned(), aktualna);
        return Err(blad_pamieci(
            "zmieniona",
            "pamięć zmieniła się w międzyczasie (agent albo inne okno); wczytaj ponownie",
            409,
            dane,
        ));
    }
    let tresc = czyste.join(SEPARATOR_PAMIECI);
    let ochrona = plik.with_extension("mozg.json");
    let skroty: Vec<Value> = czyste
        .iter()
        .map(|w| Value::String(sha256_hex(w.as_bytes())))
        .collect();
    if !ochrona.exists() || teraz.wpisy != czyste {
        let json = dumps(&Value::Array(skroty), true, false, None);
        przenosne::zapisz_tekst(&ochrona, &json, None)?;
    }
    let os_ls = if cfg!(windows) { "\r\n" } else { "\n" };
    let oczekiwane = tresc.replace('\n', os_ls);
    let zapisz = if plik.exists() {
        let dane = fs::read(&plik).map_err(|e| Blad::systemu(e, &plik))?;
        dane != oczekiwane.as_bytes()
    } else {
        true
    };
    if zapisz {
        zapisz_jak_hermes(&plik, &tresc)?;
    }
    drop(zamek);
    stan_pamieci(profil, cel, meta)
}

fn op_pamiec(ix: &mut Indeks, dane: Option<&Path>, args: &Value) -> Result<Value, BladPanelu> {
    let sk = ix.sk.clone();
    let profil = str_or_empty(args.get("profil"));
    let (katalog, _agent, meta) = profil_pamieci(&sk, dane, &profil)?;
    let mut m = Map::new();
    for wpis in PLIKI_PAMIECI.iter() {
        let cel = wpis.0;
        let stan = stan_pamieci(&katalog, cel, meta.as_ref())?;
        m.insert(cel.to_owned(), stan);
    }
    Ok(Value::Object(m))
}

fn op_zapisz_pamiec(
    ix: &mut Indeks,
    dane: Option<&Path>,
    args: &Value,
    hermes: &dyn Fn(&str, Value) -> Result<Value, Blad>,
) -> Result<Value, BladPanelu> {
    let sk = ix.sk.clone();
    let profil = str_or_empty(args.get("profil"));
    let (katalog, agent, meta) = profil_pamieci(&sk, dane, &profil)?;
    let cel = arg_tekst(args, &["cel"], "");
    if !PLIKI_PAMIECI.iter().any(|wpis| wpis.0 == cel.as_str()) {
        return Err(brak_pliku(format!(
            "nieznana pamięć `{cel}` (memory albo user)"
        )));
    }
    let przed = czytaj_pamiec(&plik_pamieci(&katalog, &cel)?)?.wpisy;
    let wpisy = args.get("wpisy").cloned().unwrap_or(Value::Null);
    let wersja = str_or_empty(args.get("wersja"));
    zapisz_pamiec_pamieci(&katalog, &cel, &wpisy, &wersja, hermes, meta.as_ref())?;
    let marka = meta
        .as_ref()
        .map(|m| wartosc_str_or_empty(m, "marka"))
        .unwrap_or_default();
    jarvo_skarbiec::pamiec::synchronizuj_pamiec(&sk, &katalog, &agent, &marka)?;
    let wynik = stan_pamieci(&katalog, &cel, meta.as_ref())?;
    let kto = if agent == PROFIL_TOZSAMOSCI {
        "Jarva".to_owned()
    } else {
        agent.clone()
    };
    let nazwa = nazwa_pliku_pamieci(&cel)?;
    let liczba_przed = przed.len();
    let liczba_po = wynik
        .get("wpisy")
        .and_then(Value::as_array)
        .map_or(0, |a| a.len());
    let notatka = wynik
        .get("notatka")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let mut blok = Blokada::nowa(&sk.stan, 2.0);
    if blok.wez()? {
        let tresc_log = format!(
            "zmiana z Mózgu: {nazwa} {kto}, wpisów {liczba_przed} → {liczba_po} (lustro: {notatka})"
        );
        let wynik_log = sk.dopisz_log("pamiec", &tresc_log);
        if wynik_log.is_ok() {
            let _ = sk.punkt_zapisu(&format!("pamięć z Mózgu: {nazwa} {kto}"));
        }
        let wynik_zwolnij = blok.zwolnij();
        wynik_zwolnij?;
        wynik_log?;
    }
    ix.odswiez(false, &mut |_: &str| {})?;
    Ok(wynik)
}
