//! Odczyt osi floty z `<dane>/jarvo/state/os-floty.db` (tylko do odczytu): port `lista`, `szukaj`, `wpis`,
//! `normuj`, `slowa_frazy` i `fragment` z `hq/plugin/os_floty.py` (c69cbc2b). Bez Pythona.

use std::collections::BTreeMap;
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Row, params_from_iter};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::sqlite;
use jarvo_rdzen::system;

use crate::czas;

pub(crate) const SZUKAJ_MAKS: i64 = 100;
const DNI_MAKS: i64 = 60;
const DZIEN_MAKS: i64 = 1000;
const FRAZA_MAKS: usize = 200;
const SLOWA_MAKS: usize = 8;
const FRAGMENT_PRZED: usize = 50;
const FRAGMENT_PO: usize = 110;
const TYTUL_WIDAC: usize = 40;
const CZAS_NA_BAZE: Duration = Duration::from_secs(2);

static NIC: Value = Value::Null;

static DZIEN_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\d{4}-\d{2}-\d{2}\n?\z").expect("wzór dnia jest poprawny"));

const SKROT: [&str; 16] = [
    "id",
    "rodzaj",
    "agent",
    "zlecil",
    "kanal",
    "tytul",
    "stan",
    "start_at",
    "koniec_at",
    "wynik",
    "wywolania",
    "zasoby",
    "rodzic",
    "watek_id",
    "klucz",
    "zmieniono_at",
];

const WPIS_KOLUMNY: [&str; 18] = [
    "id",
    "rodzaj",
    "agent",
    "zlecil",
    "kanal",
    "tytul",
    "prompt",
    "stan",
    "start_at",
    "koniec_at",
    "wynik",
    "wynik_pelny",
    "wywolania",
    "zasoby",
    "rodzic",
    "watek_id",
    "klucz",
    "zmieniono_at",
];

struct Kandydat {
    agent: String,
    w: Map<String, Value>,
    tytul: String,
    prompt: String,
    wynik: String,
}

fn blad_sqlite(blad: rusqlite::Error) -> Blad {
    let rodzaj = match blad.sqlite_error_code() {
        Some(rusqlite::ErrorCode::ConstraintViolation) => Rodzaj::SqliteIntegralnosc,
        Some(rusqlite::ErrorCode::DatabaseCorrupt | rusqlite::ErrorCode::NotADatabase) => Rodzaj::SqliteBaza,
        _ => Rodzaj::Sqlite,
    };
    let tekst = match &blad {
        rusqlite::Error::SqliteFailure(_, Some(tekst)) => tekst.clone(),
        _ => blad.to_string(),
    };
    Blad::komunikat(rodzaj, tekst)
}

fn wartosc_sqlita(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::Number(i.into()),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) | ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
    }
}

fn parsuj_zasoby(v: &Value) -> Value {
    match v {
        Value::String(s) if !s.is_empty() => {
            serde_json::from_str::<Value>(s).unwrap_or_else(|_| Value::Array(Vec::new()))
        }
        _ => Value::Array(Vec::new()),
    }
}

fn wiersz_z_rzadu(r: &Row<'_>, kolumny: &[&str]) -> Result<Map<String, Value>, Blad> {
    let mut mapa = Map::new();
    for (i, nazwa) in kolumny.iter().enumerate() {
        let mut wartosc = wartosc_sqlita(r.get_ref(i).map_err(blad_sqlite)?);
        if *nazwa == "zasoby" {
            wartosc = parsuj_zasoby(&wartosc);
        }
        mapa.insert((*nazwa).to_owned(), wartosc);
    }
    Ok(mapa)
}

fn param_tekst(s: &str) -> SqlValue {
    SqlValue::Text(s.to_owned())
}

fn param_liczba(n: i64) -> SqlValue {
    SqlValue::Integer(n)
}

fn param_real(f: f64) -> SqlValue {
    SqlValue::Real(f)
}

fn tekst_wartosci(v: &Value) -> String {
    if !prawdziwa(v) {
        return String::new();
    }
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

fn normuj_tekst(tekst: &str) -> String {
    let t: String = tekst
        .chars()
        .flat_map(char::to_lowercase)
        .map(|z| match z {
            'ł' => 'l',
            'đ' => 'd',
            'ø' => 'o',
            'ı' => 'i',
            _ => z,
        })
        .collect();
    t.as_str()
        .nfd()
        .filter(|z| !('\u{0300}'..='\u{036f}').contains(z))
        .collect()
}

fn normuj_wielu(teksty: &[&str]) -> String {
    normuj_tekst(&teksty.join("\n"))
}

pub(crate) fn slowa_frazy(fraza: &str) -> Vec<String> {
    let obcieta: String = fraza.chars().take(FRAZA_MAKS).collect();
    let norm = normuj_tekst(&obcieta);
    let mut wynik: Vec<String> = Vec::new();
    for slowo in system::py_split(&norm) {
        if !wynik.iter().any(|s| s.as_str() == slowo) {
            wynik.push(slowo.to_owned());
            if wynik.len() >= SLOWA_MAKS {
                break;
            }
        }
    }
    wynik
}

pub(crate) fn dzien_ok(dzien: &str) -> bool {
    DZIEN_RE.is_match(dzien)
}

fn znajdz_znak(tekst: &str, slowo: &str) -> Option<usize> {
    tekst.find(slowo).map(|b| tekst[..b].chars().count())
}

fn fragment(tekst: &str, slowa: &[String]) -> String {
    if slowa.is_empty() {
        return String::new();
    }
    let znaki: Vec<char> = tekst.chars().collect();
    let norm = normuj_tekst(tekst);
    let mapa: Option<Vec<usize>>;
    let norm_tekst: String;
    if norm.chars().count() != znaki.len() {
        let czesci: Vec<String> = znaki.iter().map(|z| normuj_tekst(&z.to_string())).collect();
        let mut sklejone = String::new();
        let mut m = Vec::new();
        for (i, czesc) in czesci.iter().enumerate() {
            sklejone.push_str(czesc);
            for _ in czesc.chars() {
                m.push(i);
            }
        }
        norm_tekst = sklejone;
        mapa = Some(m);
    } else {
        norm_tekst = norm;
        mapa = None;
    }
    let pozycje: Vec<usize> = slowa
        .iter()
        .filter_map(|s| znajdz_znak(&norm_tekst, s.as_str()))
        .collect();
    let Some(&min_pozycja) = pozycje.iter().min() else {
        return String::new();
    };
    let i = match &mapa {
        Some(m) if !m.is_empty() => m[min_pozycja],
        _ => min_pozycja,
    };
    let len = znaki.len();
    let mut od = i.saturating_sub(FRAGMENT_PRZED);
    let mut do_ = i.saturating_add(FRAGMENT_PO).min(len);
    if od > 0
        && let Some(j) = (od..i).find(|&j| system::py_isspace(znaki[j]))
    {
        od = j + 1;
    }
    if do_ < len {
        let stop = i.max(do_.saturating_sub(30));
        let mut j = do_;
        while j > stop {
            if system::py_isspace(znaki[j]) {
                do_ = j;
                break;
            }
            j -= 1;
        }
    }
    let wycinek: String = znaki[od..do_].iter().collect();
    let w = system::py_split(&wycinek).collect::<Vec<_>>().join(" ");
    let mut wynik = String::new();
    if od > 0 {
        wynik.push('…');
    }
    wynik.push_str(&w);
    if do_ < len {
        wynik.push('…');
    }
    wynik
}

fn trafienie(tytul: &str, prompt: &str, wynik: &str, slowa: &[String]) -> Value {
    let tytul_norm = normuj_tekst(tytul);
    let reszta: Vec<String> = slowa
        .iter()
        .filter(|s| match znajdz_znak(&tytul_norm, s.as_str()) {
            Some(i) => i >= TYTUL_WIDAC,
            None => true,
        })
        .cloned()
        .collect();
    if reszta.is_empty() {
        return Value::Null;
    }
    let f = fragment(prompt, &reszta);
    if !f.is_empty() {
        return serde_json::json!({"pole": "prompt", "tekst": f});
    }
    let f = fragment(wynik, &reszta);
    if !f.is_empty() {
        return serde_json::json!({"pole": "wynik", "tekst": f});
    }
    Value::Null
}

fn wynik_do_szukania(wynik_pelny: &Value, wynik: &Value) -> String {
    if prawdziwa(wynik_pelny) {
        tekst_wartosci(wynik_pelny)
    } else {
        tekst_wartosci(wynik)
    }
}

pub(crate) fn lista(
    plik: &Path,
    dzien: Option<&str>,
    agent: Option<&str>,
    teraz: Option<f64>,
    q: Option<&str>,
) -> Result<Value, Blad> {
    if let Some(q) = q
        && !slowa_frazy(q).is_empty()
    {
        return szukaj(plik, Some(q), agent, SZUKAJ_MAKS);
    }
    let dzis = czas::dzis(teraz)?;
    let dzien_ = dzien.filter(|s| !s.is_empty()).unwrap_or(dzis.as_str());
    if !dzien_ok(dzien_) {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły dzień"));
    }
    if !plik.is_file() {
        return Ok(serde_json::json!({"dzien": dzien_, "dni": [], "zadania": []}));
    }
    let (od, do_) = czas::granice_dnia(dzien_)?;
    let agenci: Vec<String> = agent
        .unwrap_or("")
        .split(',')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    let warunek = if agenci.is_empty() {
        String::new()
    } else {
        let znaki = vec!["?"; agenci.len()].join(", ");
        format!("AND agent IN ({znaki})")
    };
    let db = sqlite::otworz_ro(plik, CZAS_NA_BAZE).map_err(blad_sqlite)?;
    let kolumny = SKROT.join(", ");
    let start = "COALESCE(start_at, koniec_at, zmieniono_at)";
    let sql_dni = format!(
        "SELECT DISTINCT date({start}, 'unixepoch', 'localtime') AS d FROM zadania WHERE 1=1 {warunek} \
         ORDER BY d DESC LIMIT ?"
    );
    let mut dni = Vec::new();
    {
        let mut parametry: Vec<SqlValue> = agenci.iter().map(|a| param_tekst(a)).collect();
        parametry.push(param_liczba(DNI_MAKS));
        let mut stmt = db.prepare(&sql_dni).map_err(blad_sqlite)?;
        let mut wiersze = stmt.query(params_from_iter(parametry)).map_err(blad_sqlite)?;
        loop {
            let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                break;
            };
            let d: Option<String> = r.get(0).map_err(blad_sqlite)?;
            if let Some(d) = d.filter(|d| !d.is_empty()) {
                dni.push(Value::String(d));
            }
        }
    }
    let dzis_rowne = dzien_ == dzis.as_str();
    let filtr_dnia = if dzis_rowne {
        String::new()
    } else {
        format!(" AND {start} >= ? AND {start} < ?")
    };
    let sql_gora = format!(
        "SELECT {kolumny} FROM zadania WHERE stan IN ('w_toku', 'pytanie') {warunek}{filtr_dnia} \
         ORDER BY {start}, id"
    );
    let mut parametry_gora: Vec<SqlValue> = agenci.iter().map(|a| param_tekst(a)).collect();
    if !dzis_rowne {
        parametry_gora.push(param_real(od));
        parametry_gora.push(param_real(do_));
    }
    let mut gora = Vec::new();
    {
        let mut stmt = db.prepare(&sql_gora).map_err(blad_sqlite)?;
        let mut wiersze = stmt.query(params_from_iter(parametry_gora)).map_err(blad_sqlite)?;
        loop {
            let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                break;
            };
            gora.push(Value::Object(wiersz_z_rzadu(r, &SKROT)?));
        }
    }
    let sql_reszta = format!(
        "SELECT {kolumny} FROM zadania WHERE NOT stan IN ('w_toku', 'pytanie') {warunek} \
         AND {start} >= ? AND {start} < ? ORDER BY {start} DESC, id DESC LIMIT ?"
    );
    let mut parametry_reszta: Vec<SqlValue> = agenci.iter().map(|a| param_tekst(a)).collect();
    parametry_reszta.push(param_real(od));
    parametry_reszta.push(param_real(do_));
    parametry_reszta.push(param_liczba(DZIEN_MAKS));
    let mut reszta = Vec::new();
    {
        let mut stmt = db.prepare(&sql_reszta).map_err(blad_sqlite)?;
        let mut wiersze = stmt.query(params_from_iter(parametry_reszta)).map_err(blad_sqlite)?;
        loop {
            let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                break;
            };
            reszta.push(Value::Object(wiersz_z_rzadu(r, &SKROT)?));
        }
    }
    let mut zadania = gora;
    zadania.extend(reszta);
    let mut wynik = Map::new();
    wynik.insert("dzien".to_owned(), Value::String(dzien_.to_owned()));
    wynik.insert("dni".to_owned(), Value::Array(dni));
    wynik.insert("zadania".to_owned(), Value::Array(zadania));
    Ok(Value::Object(wynik))
}

pub(crate) fn szukaj(plik: &Path, q: Option<&str>, agent: Option<&str>, limit: i64) -> Result<Value, Blad> {
    let slowa = slowa_frazy(q.unwrap_or(""));
    let q_tekst: String = system::py_strip(q.unwrap_or("")).chars().take(FRAZA_MAKS).collect();
    let mut wynik = Map::new();
    wynik.insert("q".to_owned(), Value::String(q_tekst));
    wynik.insert("trafien".to_owned(), Value::Number(0.into()));
    wynik.insert("agenci".to_owned(), Value::Object(Map::new()));
    wynik.insert("zadania".to_owned(), Value::Array(Vec::new()));
    if slowa.is_empty() || !plik.is_file() {
        return Ok(Value::Object(wynik));
    }
    let agenci: Vec<String> = agent
        .unwrap_or("")
        .split(',')
        .filter(|a| !a.is_empty())
        .map(str::to_owned)
        .collect();
    let db = sqlite::otworz_ro(plik, CZAS_NA_BAZE).map_err(blad_sqlite)?;
    let ma_szukaj = {
        let mut stmt = db.prepare("PRAGMA table_info(zadania)").map_err(blad_sqlite)?;
        let mut wiersze = stmt.query([]).map_err(blad_sqlite)?;
        let mut jest = false;
        loop {
            let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                break;
            };
            let nazwa: Option<String> = r.get(1).map_err(blad_sqlite)?;
            if nazwa.as_deref() == Some("szukaj") {
                jest = true;
            }
        }
        jest
    };
    let start = "COALESCE(start_at, koniec_at, zmieniono_at)";
    let kolumny_szukania = {
        let mut k: Vec<&str> = SKROT.to_vec();
        k.push("prompt");
        k.push("wynik_pelny");
        k.join(", ")
    };
    let (agenci_map, zadania) = if ma_szukaj {
        let warunek = slowa
            .iter()
            .map(|_| "instr(szukaj, ?) > 0")
            .collect::<Vec<_>>()
            .join(" AND ");
        let sql_agenci =
            format!("SELECT agent, COUNT(*) AS n FROM zadania WHERE {warunek} GROUP BY agent ORDER BY n DESC, agent");
        let parametry_agenci: Vec<SqlValue> = slowa.iter().map(|s| param_tekst(s)).collect();
        let mut agenci_map = Map::new();
        {
            let mut stmt = db.prepare(&sql_agenci).map_err(blad_sqlite)?;
            let mut wiersze = stmt.query(params_from_iter(parametry_agenci)).map_err(blad_sqlite)?;
            loop {
                let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                    break;
                };
                let nazwa_agenta: Option<String> = r.get(0).map_err(blad_sqlite)?;
                let n: i64 = r.get(1).map_err(blad_sqlite)?;
                if let Some(a) = nazwa_agenta {
                    agenci_map.insert(a, Value::Number(n.into()));
                }
            }
        }
        let mut warunek_z_agentem = warunek;
        if !agenci.is_empty() {
            let znaki = vec!["?"; agenci.len()].join(", ");
            warunek_z_agentem.push_str(&format!(" AND agent IN ({znaki})"));
        }
        let sql_wiersze = format!(
            "SELECT {kolumny_szukania} FROM zadania WHERE {warunek_z_agentem} \
             ORDER BY {start} DESC, id DESC LIMIT ?"
        );
        let mut parametry: Vec<SqlValue> = slowa.iter().map(|s| param_tekst(s)).collect();
        parametry.extend(agenci.iter().map(|a| param_tekst(a)));
        parametry.push(param_liczba(limit));
        let mut zadania = Vec::new();
        {
            let mut stmt = db.prepare(&sql_wiersze).map_err(blad_sqlite)?;
            let mut wiersze = stmt.query(params_from_iter(parametry)).map_err(blad_sqlite)?;
            loop {
                let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                    break;
                };
                let mut w = wiersz_z_rzadu(r, &SKROT)?;
                let prompt_val = wartosc_sqlita(r.get_ref(SKROT.len()).map_err(blad_sqlite)?);
                let wynik_pelny_val = wartosc_sqlita(r.get_ref(SKROT.len() + 1).map_err(blad_sqlite)?);
                let tytul = tekst_wartosci(w.get("tytul").unwrap_or(&NIC));
                let prompt = tekst_wartosci(&prompt_val);
                let wynik = wynik_do_szukania(&wynik_pelny_val, w.get("wynik").unwrap_or(&NIC));
                w.insert("trafienie".to_owned(), trafienie(&tytul, &prompt, &wynik, &slowa));
                zadania.push(Value::Object(w));
            }
        }
        (agenci_map, zadania)
    } else {
        let sql_wszystkie = format!("SELECT {kolumny_szukania} FROM zadania ORDER BY {start} DESC, id DESC");
        let mut liczniki: BTreeMap<String, i64> = BTreeMap::new();
        let mut kandydaci: Vec<Kandydat> = Vec::new();
        {
            let mut stmt = db.prepare(&sql_wszystkie).map_err(blad_sqlite)?;
            let mut wiersze = stmt.query([]).map_err(blad_sqlite)?;
            loop {
                let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
                    break;
                };
                let tytul_val = wartosc_sqlita(r.get_ref(5).map_err(blad_sqlite)?);
                let prompt_val = wartosc_sqlita(r.get_ref(SKROT.len()).map_err(blad_sqlite)?);
                let wynik_pelny_val = wartosc_sqlita(r.get_ref(SKROT.len() + 1).map_err(blad_sqlite)?);
                let tytul = tekst_wartosci(&tytul_val);
                let prompt = tekst_wartosci(&prompt_val);
                let wynik_pelny = tekst_wartosci(&wynik_pelny_val);
                let norm = normuj_wielu(&[tytul.as_str(), prompt.as_str(), wynik_pelny.as_str()]);
                if !slowa.iter().all(|s| norm.contains(s.as_str())) {
                    continue;
                }
                let w = wiersz_z_rzadu(r, &SKROT)?;
                let agent = tekst_wartosci(w.get("agent").unwrap_or(&NIC));
                *liczniki.entry(agent.clone()).or_insert(0) += 1;
                let wynik = wynik_do_szukania(&wynik_pelny_val, w.get("wynik").unwrap_or(&NIC));
                kandydaci.push(Kandydat {
                    agent,
                    w,
                    tytul,
                    prompt,
                    wynik,
                });
            }
        }
        let mut pary: Vec<(String, i64)> = liczniki.into_iter().collect();
        pary.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| a.0.cmp(&b.0)));
        let mut agenci_map = Map::new();
        for (a, n) in pary {
            agenci_map.insert(a, Value::Number(n.into()));
        }
        let limit_usz = if limit < 0 {
            usize::MAX
        } else {
            usize::try_from(limit).unwrap_or(usize::MAX)
        };
        let mut zadania = Vec::new();
        for mut kand in kandydaci {
            if !agenci.is_empty() && !agenci.iter().any(|a| a == &kand.agent) {
                continue;
            }
            if zadania.len() >= limit_usz {
                break;
            }
            let znalezione = trafienie(&kand.tytul, &kand.prompt, &kand.wynik, &slowa);
            kand.w.insert("trafienie".to_owned(), znalezione);
            zadania.push(Value::Object(kand.w));
        }
        (agenci_map, zadania)
    };
    let trafien: i64 = agenci_map
        .iter()
        .filter(|(a, _)| agenci.is_empty() || agenci.iter().any(|f| f == *a))
        .map(|(_, n)| n.as_i64().unwrap_or(0))
        .sum();
    wynik.insert("trafien".to_owned(), Value::Number(trafien.into()));
    wynik.insert("agenci".to_owned(), Value::Object(agenci_map));
    wynik.insert("zadania".to_owned(), Value::Array(zadania));
    Ok(Value::Object(wynik))
}

pub(crate) fn wpis(plik: &Path, id: &str) -> Result<Option<Value>, Blad> {
    if !plik.is_file() {
        return Ok(None);
    }
    let db = sqlite::otworz_ro(plik, CZAS_NA_BAZE).map_err(blad_sqlite)?;
    let kolumny = WPIS_KOLUMNY.join(", ");
    let sql = format!("SELECT {kolumny} FROM zadania WHERE id = ?");
    let mut stmt = db.prepare(&sql).map_err(blad_sqlite)?;
    let mut wiersze = stmt.query(rusqlite::params![id]).map_err(blad_sqlite)?;
    let Some(r) = wiersze.next().map_err(blad_sqlite)? else {
        return Ok(None);
    };
    Ok(Some(Value::Object(wiersz_z_rzadu(r, &WPIS_KOLUMNY)?)))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn normuj_i_slowa_jak_w_pythonie() {
        assert_eq!(normuj_tekst("Żółw ŁÓDŹ Część"), "zolw lodz czesc");
        assert_eq!(normuj_tekst("e\u{0301}"), "e");
        assert_eq!(slowa_frazy("  Żółw  zolw SMS "), vec!["zolw", "sms"]);
        assert!(slowa_frazy("   ").is_empty());
        let dluga = "a ".repeat(300);
        assert_eq!(slowa_frazy(&dluga).len(), 1);
    }

    #[test]
    fn fragment_wycinak_z_elipsami() {
        let tekst = format!(
            "{}kup żółwia w sklepie{}",
            "szczegóły ".repeat(20),
            " i koniec".repeat(20)
        );
        let f = fragment(&tekst, &["zolwia".to_owned()]);
        assert!(f.starts_with('…') && f.contains("kup żółwia w sklepie"));
        assert!(f.ends_with('…'));
        assert_eq!(fragment("nic", &["brak".to_owned()]), "");
    }

    #[test]
    fn dzien_re_jak_w_pythonie() {
        assert!(dzien_ok("2026-11-28"));
        assert!(dzien_ok("2026-11-28\n"));
        assert!(!dzien_ok("2026-11-28\n\n"));
        assert!(!dzien_ok("28.11.2026"));
        assert!(!dzien_ok("2026-11-28x"));
    }

    #[test]
    fn brak_bazy_to_pusta_os() {
        let brak = Path::new("/nie-ma/takiego/os-floty.db");
        let d = lista(brak, Some("2026-11-28"), None, Some(0.0), None).unwrap();
        assert_eq!(d["dzien"], "2026-11-28");
        assert!(d["zadania"].as_array().unwrap().is_empty());
        assert!(wpis(brak, "p:1").unwrap().is_none());
        let s = szukaj(brak, Some("zolw"), None, SZUKAJ_MAKS).unwrap();
        assert_eq!(s["q"], "zolw");
        assert_eq!(s["trafien"], 0);
    }
}
