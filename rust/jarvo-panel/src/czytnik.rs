//! Czytnik sesji Hermesa do osi rozmów panelu (`hq/plugin/czytnik.py`): wiersze jednej sesji ze `state.db`
//! profilu, tylko do odczytu, bez Pythona.
//!
//! Drogą główną jest projekcja Hermesa 1.0.8 przeniesiona do Rusta (`projekcja::projektuj`, widoczna też
//! jako `projektuj`): wiersze widoku DISPLAY ze `state.db` (widoczne, bez `model_only`, grupowanie po
//! `display_order` przy pełnym indeksie albo deduplikacja po tożsamości w starych sesjach), streszczenia
//! kompresji, sterowanie, komentarze historii, nieudane tury i kontekst tury w wierszu użytkownika. Gdy
//! projekcja zawiedzie, czytnik przechodzi na drogę zapasową (`czytaj_zapasowo`). Wyjście tekstowe jest
//! redagowane `crate::utajnij`.

mod projekcja;

pub(crate) fn rozgrzej() {
    projekcja::rozgrzej();
}

use std::collections::hash_map::DefaultHasher;
use std::collections::{HashMap, HashSet};
use std::hash::{Hash, Hasher};
use std::path::{Component, Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_logika_panelu::hq_agenci;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_scalanie::SesjaLinii;
use rusqlite::types::{Value as SqlValue, ValueRef};
use rusqlite::{Connection, OptionalExtension, params_from_iter};
use serde_json::{Map, Number, Value};

const PREFIKS_JSON: &str = "\0json:";
const PRZEDROSTKI_STRESZCZENIA: [&str; 2] = ["[CONTEXT COMPACTION — ", "[CONTEXT SUMMARY]:"];
const GRANICA_SCALENIA: &str = "[END OF PRIOR CONTEXT — COMPACTION SUMMARY BELOW]";
const KONTEKST_TURY: &str = "\n<memory-context>";
const NAGLOWEK_SCALENIA: &str = "[PRIOR CONTEXT — for reference only; not a new message]";
const KONIEC_STRESZCZENIA: &str =
    "--- END OF CONTEXT SUMMARY — respond to the message below, not the summary above ---";
const NIEUDANA_TURA: [&str; 4] = [
    concat!(
        "Your request was not processed. ",
        "Send it again if you still want me to carry it out.",
    ),
    concat!(
        "This turn did not complete. Some actions may already have run; ",
        "verify their effects before resending.",
    ),
    concat!(
        "An automated delivery was interrupted and was not run again. ",
        "Some actions may already have run; verify their effects.",
    ),
    concat!(
        "Hermes restarted before it finished your last message, so that request was stopped ",
        "and will not be run again. It may have partly run: check what it did before you send it again. ",
        "The conversation is not paused, so your next message runs normally.",
    ),
];
const BRAK_SESJI: &str = "brak_sesji";
const STEER_OTWARCIE: &str = "[OUT-OF-BAND USER MESSAGE";
const STEER_ZAMKNIECIE: &str = "[/OUT-OF-BAND USER MESSAGE]";
const WIDOCZNE: &str = " AND (active = 1 OR compacted = 1)";
const BEZ_MODEL_ONLY: &str = concat!(
    " AND COALESCE(json_extract(CASE WHEN json_valid(display_metadata) THEN display_metadata ",
    "ELSE json_object() END, '$.model_only'), 0) = 0"
);
const SCHEMAT_WYMAGANY: [(&str, &[&str]); 3] = [
    (
        "messages",
        &[
            "id",
            "session_id",
            "role",
            "content",
            "tool_calls",
            "tool_call_id",
            "tool_name",
            "timestamp",
            "active",
            "compacted",
            "_compressed_summary",
            "display_kind",
            "display_metadata",
            "display_order",
        ],
    ),
    (
        "sessions",
        &[
            "id",
            "source",
            "title",
            "parent_session_id",
            "started_at",
            "last_activity_at",
            "end_reason",
        ],
    ),
    (
        "session_turn_leases",
        &["conversation_id", "holder", "acquired_at", "expires_at"],
    ),
];

/// Projekcja wiadomości Hermesa 1.0.8 (`_project_for_display`) na wierszach z `state.db`, do porównań
/// z Hermesem; bez argumentu `home` czyta `HERMES_HOME/config.yaml`, gdy jest ustawione.
#[cfg(test)]
pub(crate) fn projektuj(wiersze: Vec<serde_json::Value>) -> Vec<serde_json::Value> {
    projekcja::projektuj(wiersze, None)
}

/// Tożsamość pliku i `PRAGMA data_version`.
type WersjaBazy = ((u64, u64), i64);
type Polaczenia = HashMap<PathBuf, ((u64, u64), Connection)>;
/// Plik bazy i sesje rodowodu, wersja bazy, wiersze.
type OdczytLinii = ((PathBuf, Vec<String>), WersjaBazy, Arc<Vec<SesjaCzytnika>>);

/// Ile odczytów linii zostaje w pamięci; najdawniej użyte wypadają.
const PAMIEC_ODCZYTOW: usize = 16;

static WERSJE: LazyLock<Mutex<Polaczenia>> = LazyLock::new(Mutex::default);
static PAMIEC_CZYTNIKA: LazyLock<Mutex<Vec<OdczytLinii>>> = LazyLock::new(Mutex::default);

/// `_Wersje.wersja`: `data_version` liczy zapisy innych połączeń tylko względem tego samego połączenia, więc na plik
/// jest jedno stałe; ta sama liczba = te same wiersze, także po zmianie wiersza w miejscu.
fn wersja_bazy(sciezka: &Path) -> Option<WersjaBazy> {
    let ident = system::identyfikator_pliku(sciezka, &std::fs::metadata(sciezka).ok()?).ok()?;
    let mut wersje = WERSJE.lock().unwrap_or_else(|e| e.into_inner());
    if wersje.get(sciezka).is_none_or(|(stara, _)| *stara != ident) {
        wersje.remove(sciezka);
        wersje.insert(sciezka.to_owned(), (ident, otworz_baze(sciezka).ok()?));
    }
    let (_, conn) = wersje.get(sciezka)?;
    match conn.query_row("PRAGMA data_version", [], |r| r.get(0)) {
        Ok(numer) => Some((ident, numer)),
        Err(_) => {
            wersje.remove(sciezka);
            None
        }
    }
}

/// Sesja rodowodu członka: `stan` ok albo brak_sesji, wiersze i ich skróty liczone raz przy odczycie. Kopia dzieli
/// wiersze, więc odświeżenie rozmowy bez nowych zapisów niczego nie kopiuje.
#[derive(Debug, Clone)]
pub(crate) struct SesjaCzytnika {
    sesja_id: String,
    stan: &'static str,
    pub(crate) wiersze: Arc<Vec<Value>>,
    skroty: Arc<Vec<usize>>,
    skrot: Option<u64>,
}

impl SesjaCzytnika {
    fn nowa(sesja_id: &str, wiersze: Option<Vec<Value>>) -> Self {
        let (stan, wiersze) = match wiersze {
            Some(wiersze) => ("ok", wiersze.into_iter().map(utajnij_wiersz).collect::<Vec<_>>()),
            None => (BRAK_SESJI, Vec::new()),
        };
        let mut calosc = DefaultHasher::new();
        wiersze.len().hash(&mut calosc);
        let skroty: Vec<usize> = wiersze
            .iter()
            .map(|w| {
                let mut h = DefaultHasher::new();
                haszuj_wartosc(w, &mut h);
                let skrot = h.finish();
                skrot.hash(&mut calosc);
                skrot as usize
            })
            .collect();
        SesjaCzytnika {
            sesja_id: sesja_id.to_owned(),
            stan,
            skrot: (!wiersze.is_empty()).then(|| calosc.finish()),
            wiersze: Arc::new(wiersze),
            skroty: Arc::new(skroty),
        }
    }

    pub(crate) fn do_osi<K>(&self, klucz: impl Fn(u64) -> K) -> SesjaLinii<K> {
        SesjaLinii {
            sesja_id: Value::String(self.sesja_id.clone()),
            stan: Value::String(self.stan.to_owned()),
            wiersze: self.wiersze.clone(),
            id_wierszy: self.skrot.map(klucz),
            wiersze_id: self.skroty.clone(),
        }
    }
}

fn haszuj_wartosc(v: &Value, h: &mut DefaultHasher) {
    match v {
        Value::Null => 0u8.hash(h),
        Value::Bool(b) => {
            1u8.hash(h);
            b.hash(h);
        }
        Value::Number(n) => {
            2u8.hash(h);
            if let Some(i) = n.as_i64() {
                3u8.hash(h);
                i.hash(h);
            } else if let Some(u) = n.as_u64() {
                4u8.hash(h);
                u.hash(h);
            } else if let Some(f) = n.as_f64() {
                5u8.hash(h);
                f.to_bits().hash(h);
            } else {
                6u8.hash(h);
                n.to_string().hash(h);
            }
        }
        Value::String(s) => {
            7u8.hash(h);
            s.hash(h);
        }
        Value::Array(a) => {
            8u8.hash(h);
            a.len().hash(h);
            for x in a {
                haszuj_wartosc(x, h);
            }
        }
        Value::Object(o) => {
            9u8.hash(h);
            o.len().hash(h);
            for (k, x) in o {
                k.hash(h);
                haszuj_wartosc(x, h);
            }
        }
    }
}

/// `Czytnik.linia`: każda sesja rodowodu członka.
pub(crate) fn linia(home: &Path, agent: &str, sesje: &[String]) -> Result<Arc<Vec<SesjaCzytnika>>, Blad> {
    if sesje.is_empty() {
        return Ok(Arc::default());
    }
    let sciezka = state_db_dla_agenta(home, agent)?;
    if !sciezka.exists() {
        return Ok(Arc::new(
            sesje.iter().map(|sid| SesjaCzytnika::nowa(sid, None)).collect(),
        ));
    }
    let klucz = (sciezka.clone(), sesje.to_vec());
    let wersja = wersja_bazy(&sciezka);
    if let Some(wersja) = &wersja {
        let mut pamiec = PAMIEC_CZYTNIKA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(i) = pamiec.iter().position(|(k, w, _)| *k == klucz && w == wersja) {
            let wpis = pamiec.remove(i);
            let wiersze = wpis.2.clone();
            pamiec.push(wpis);
            return Ok(wiersze);
        }
    }
    let conn = otworz_baze(&sciezka)?;
    let brak = sprawdz_schemat_conn(&conn)?;
    if !brak.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::Runtime,
            format!("{agent}: brak kolumn {}", brak.join(", ")),
        ));
    }
    let katalog = sciezka.parent().map_or_else(PathBuf::new, Path::to_path_buf);
    let mut out = Vec::with_capacity(sesje.len());
    for sid in sesje {
        let wiersze = match czytaj_hermesa(&conn, sid, Some(katalog.as_path())) {
            Ok(wiersze) => wiersze,
            Err(_) => czytaj_zapasowo(&conn, sid)?,
        };
        out.push(SesjaCzytnika::nowa(sid, wiersze));
    }
    let out = Arc::new(out);
    if let Some(wersja) = wersja {
        let mut pamiec = PAMIEC_CZYTNIKA.lock().unwrap_or_else(|e| e.into_inner());
        pamiec.retain(|(k, _, _)| *k != klucz);
        if pamiec.len() >= PAMIEC_ODCZYTOW {
            pamiec.remove(0);
        }
        pamiec.push((klucz, wersja, out.clone()));
    }
    Ok(out)
}

/// Tekst dopisku z wiersza `steer` (bez znacznika Hermesa); wynik przechodzi przez `crate::utajnij`.
pub(crate) fn tekst_steera(tresc: &str) -> String {
    crate::utajnij(&tekst_steera_surowy(tresc))
}

/// Czy wiersz `steer` niesie dopisek `tekst` całymi liniami, po kolei.
pub(crate) fn dopisek_w_steerze(tresc: &str, tekst: &str) -> bool {
    let szukane: Vec<&str> = system::py_strip(tekst).split('\n').collect();
    if szukane.len() == 1 && szukane[0].is_empty() {
        return false;
    }
    let surowy = tekst_steera_surowy(tresc);
    let linie: Vec<&str> = surowy.split('\n').collect();
    if linie.len() < szukane.len() {
        return false;
    }
    linie.windows(szukane.len()).any(|okno| okno == szukane.as_slice())
}

/// `Czytnik.odpowiedz_tury` dla osi floty: ostatni tekst asystenta w turze zaczętej wierszem `po_id`.
pub(crate) fn odpowiedz_tury(home: &Path, agent: &str, sesje: &[String], po_id: i64) -> Result<String, Blad> {
    let sciezka = match state_db_dla_agenta(home, agent) {
        Ok(sciezka) => sciezka,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => return Ok(String::new()),
        Err(blad) => return Err(blad),
    };
    if !sciezka.exists() || sesje.is_empty() || po_id <= 0 {
        return Ok(String::new());
    }
    let Ok(conn) = otworz_baze(&sciezka) else {
        return Ok(String::new());
    };
    let Ok(tekst) = tekst_tury(&conn, sesje, po_id, 400) else {
        return Ok(String::new());
    };
    Ok(crate::utajnij(&tekst))
}

fn tekst_steera_surowy(tresc: &str) -> String {
    let t = system::py_strip(tresc);
    if t.starts_with(STEER_OTWARCIE) && t.ends_with(STEER_ZAMKNIECIE) {
        let reszta = t.split_once('\n').map_or("", |(_, reszta)| reszta);
        let bez = if reszta.len() >= STEER_ZAMKNIECIE.len() {
            &reszta[..reszta.len() - STEER_ZAMKNIECIE.len()]
        } else {
            ""
        };
        return bez.trim_matches('\n').to_owned();
    }
    t.to_owned()
}

fn znani_agenci(home: &Path) -> Result<HashSet<String>, Blad> {
    let fleet_json = home
        .join("plugins")
        .join("jarvo-hq")
        .join("dashboard")
        .join("fleet.json");
    let env_dir = std::env::var("JARVO_DATA_DIR").ok();
    let jarvo_dir = hq_hq_core::jarvo_dir(home, env_dir.as_deref());
    let agenci_json = jarvo_dir.join("state").join("agenci.json");
    let mut agenci = hq_agenci::Agenci::nowy(fleet_json, agenci_json);
    let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
    let lista = agenci.nazwy(tryb)?;
    let mut znani = HashSet::new();
    for v in lista {
        if let Value::String(s) = v {
            znani.insert(s);
        }
    }
    if znani.contains("jarvo") {
        znani.insert("jarvo-lekki".to_owned());
    }
    Ok(znani)
}

fn state_db_dla_agenta(home: &Path, agent: &str) -> Result<PathBuf, Blad> {
    let znani = znani_agenci(home)?;
    if !hq_agenci::profil_pasuje(agent) || !znani.contains(agent) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznany profil {}", system::repr_napisu(agent)),
        ));
    }
    let root = home.join("profiles");
    let root_r = rozwiaz_sciezke(&root);
    let plik = root.join(agent).join("state.db");
    let sciezka = rozwiaz_sciezke(&plik);
    if sciezka == root_r || !sciezka.starts_with(&root_r) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("profil {} poza katalogiem profili", system::repr_napisu(agent)),
        ));
    }
    Ok(sciezka)
}

/// `Path.resolve()` bez wymagania istnienia końcowego pliku (dowiązania w istniejącym prefiksie są rozwiązywane).
fn rozwiaz_sciezke(p: &Path) -> PathBuf {
    let abs = if p.is_absolute() {
        p.to_path_buf()
    } else {
        match std::env::current_dir() {
            Ok(cwd) => cwd.join(p),
            Err(_) => p.to_path_buf(),
        }
    };
    let mut wynik = PathBuf::new();
    if rozwiaz_sciezke_wew(&abs, &mut wynik, 0).is_none() {
        return std::fs::canonicalize(&abs).unwrap_or(abs);
    }
    if wynik.as_os_str().is_empty() { abs } else { wynik }
}

fn rozwiaz_sciezke_wew(p: &Path, wynik: &mut PathBuf, glebokosc: usize) -> Option<()> {
    if glebokosc > 40 {
        return None;
    }
    for comp in p.components() {
        match comp {
            Component::Prefix(pre) => wynik.push(pre.as_os_str()),
            Component::RootDir => {
                if !wynik.has_root() {
                    wynik.push(comp.as_os_str());
                }
            }
            Component::CurDir => {}
            Component::ParentDir => {
                wynik.pop();
            }
            Component::Normal(czesc) => {
                let kandydat = wynik.join(czesc);
                match std::fs::symlink_metadata(&kandydat) {
                    Ok(meta) if meta.file_type().is_symlink() => {
                        let cel = std::fs::read_link(&kandydat).ok()?;
                        if cel.is_absolute() {
                            wynik.clear();
                        }
                        rozwiaz_sciezke_wew(&cel, wynik, glebokosc + 1)?;
                    }
                    _ => *wynik = kandydat,
                }
            }
        }
    }
    Some(())
}

fn otworz_baze(sciezka: &Path) -> Result<Connection, Blad> {
    let conn = sqlite::otworz_ro(sciezka, Duration::from_secs(5))?;
    conn.execute_batch("PRAGMA query_only = 1")?;
    Ok(conn)
}

pub(crate) fn stan_schematu(home: &Path, agenci: &[Value]) -> &'static str {
    for agent in agenci.iter().filter_map(|a| a.get("name")?.as_str()) {
        let Ok(plik) = state_db_dla_agenta(home, agent) else {
            return "nieznany";
        };
        if !plik.exists() {
            continue;
        }
        match otworz_baze(&plik).and_then(|conn| sprawdz_schemat_conn(&conn)) {
            Ok(braki) if braki.is_empty() => (),
            Ok(_) => return "zmieniony",
            Err(_) => return "nieznany",
        }
    }
    "ok"
}

fn sprawdz_schemat_conn(conn: &Connection) -> Result<Vec<String>, Blad> {
    let mut brak = Vec::new();
    for (tabela, kolumny) in SCHEMAT_WYMAGANY {
        let sa = kolumny_tabeli(conn, tabela)?;
        for kolumna in kolumny {
            if !sa.contains(*kolumna) {
                brak.push(format!("{tabela}.{kolumna}"));
            }
        }
    }
    Ok(brak)
}

fn kolumny_tabeli(conn: &Connection, tabela: &str) -> Result<HashSet<String>, Blad> {
    let mut stmt = conn.prepare(&format!("PRAGMA table_info({tabela})"))?;
    let mut rows = stmt.query([])?;
    let mut kolumny = HashSet::new();
    while let Some(row) = rows.next()? {
        let nazwa: String = row.get(1)?;
        kolumny.insert(nazwa);
    }
    Ok(kolumny)
}

fn utajnij_wiersz(wiersz: Value) -> Value {
    let mut mapa = match wiersz {
        Value::Object(mapa) => mapa,
        inne => return inne,
    };
    for pole in ["tresc", "mysl"] {
        let schowane = match mapa.get(pole) {
            Some(Value::String(s)) => Some(crate::utajnij(s)),
            _ => None,
        };
        if let Some(s) = schowane {
            mapa.insert(pole.to_owned(), Value::String(s));
        }
    }
    for pole in ["tool_calls", "meta"] {
        let schowane = mapa.get(pole).map(utajnij_wartosc);
        if let Some(v) = schowane {
            mapa.insert(pole.to_owned(), v);
        }
    }
    Value::Object(mapa)
}

fn utajnij_wartosc(v: &Value) -> Value {
    match v {
        Value::String(s) => Value::String(crate::utajnij(s)),
        Value::Array(items) => Value::Array(items.iter().map(utajnij_wartosc).collect()),
        Value::Object(mapa) => {
            let mut out = Map::new();
            for (k, v) in mapa {
                out.insert(k.clone(), utajnij_wartosc(v));
            }
            Value::Object(out)
        }
        inne => inne.clone(),
    }
}

fn czytaj_zapasowo(conn: &Connection, sesja_id: &str) -> Result<Option<Vec<Value>>, Blad> {
    let istnieje = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE id = ?",
            rusqlite::params![sesja_id],
            |_| Ok(1i64),
        )
        .optional()?
        .is_some();
    if !istnieje {
        return Ok(None);
    }
    conn.execute_batch("BEGIN")?;
    let wiersze = wiersze_widoku(conn, sesja_id);
    let _ = conn.execute_batch("ROLLBACK");
    let wiersze = wiersze?;
    let mut out = Vec::with_capacity(wiersze.len());
    for w in wiersze {
        let m = jak_hermes(&w);
        let m = projektuj_zapasowo(m);
        out.push(normalizuj(&m, sesja_id)?);
    }
    Ok(Some(out))
}

/// Droga główna czytnika: wiersze widoku DISPLAY (jak `open_persistence_reader`) i pełna projekcja Hermesa.
fn czytaj_hermesa(conn: &Connection, sesja_id: &str, home: Option<&Path>) -> Result<Option<Vec<Value>>, Blad> {
    let istnieje = conn
        .query_row(
            "SELECT 1 FROM sessions WHERE id = ?",
            rusqlite::params![sesja_id],
            |_| Ok(1i64),
        )
        .optional()?
        .is_some();
    if !istnieje {
        return Ok(None);
    }
    conn.execute_batch("BEGIN")?;
    let wiersze = wiersze_widoku(conn, sesja_id);
    let _ = conn.execute_batch("ROLLBACK");
    let wiersze = wiersze?;
    let wire: Vec<Value> = wiersze.into_iter().map(|w| Value::Object(jak_hermes(&w))).collect();
    let projected = projekcja::projektuj(wire, home);
    let mut out = Vec::with_capacity(projected.len());
    for w in projected {
        let Value::Object(map) = w else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "projekcja zwróciła wiersz spoza słownika".to_owned(),
            ));
        };
        out.push(normalizuj(&map, sesja_id)?);
    }
    Ok(Some(out))
}

fn ma_pelny_indeks(conn: &Connection, sesja_id: &str, kolumny: &HashSet<String>) -> Result<bool, Blad> {
    if !kolumny.contains("display_order") || !kolumny.contains("display_identity") {
        return Ok(false);
    }
    let sql = format!(
        "SELECT 1 FROM messages WHERE session_id = ?{} AND (display_order IS NULL OR display_identity IS NULL) LIMIT 1",
        WIDOCZNE
    );
    let jest = conn
        .query_row(&sql, rusqlite::params![sesja_id], |_| Ok(1i64))
        .optional()?;
    Ok(jest.is_none())
}

fn wiersze_widoku(conn: &Connection, sesja_id: &str) -> Result<Vec<Map<String, Value>>, Blad> {
    let kolumny = kolumny_tabeli(conn, "messages")?;
    let indeks = ma_pelny_indeks(conn, sesja_id, &kolumny)?;
    if indeks {
        let sql = format!(
            r#"WITH page AS (SELECT display_order FROM messages WHERE session_id = ?{}{}
                              GROUP BY display_order)
                SELECT chosen.* FROM page JOIN messages AS chosen ON chosen.id = (
                    SELECT candidate.id FROM messages AS candidate
                    WHERE candidate.session_id = ? AND candidate.display_order = page.display_order
                      AND (candidate.active = 1 OR candidate.compacted = 1){}
                    ORDER BY candidate.active DESC, candidate.id DESC LIMIT 1)
                ORDER BY page.display_order ASC"#,
            WIDOCZNE, BEZ_MODEL_ONLY, BEZ_MODEL_ONLY
        );
        let parametry = vec![SqlValue::Text(sesja_id.to_owned()), SqlValue::Text(sesja_id.to_owned())];
        return pobierz_wiersze(conn, &sql, parametry);
    }
    let sql = format!(
        "SELECT * FROM messages WHERE session_id = ?{} ORDER BY id ASC",
        WIDOCZNE
    );
    let wiersze = pobierz_wiersze(conn, &sql, vec![SqlValue::Text(sesja_id.to_owned())])?;
    let mut wybrane: Vec<Map<String, Value>> = Vec::new();
    let mut indeksy: HashMap<KluczTozsamosci, usize> = HashMap::new();
    for r in wiersze {
        if let Some(meta_map) = meta_z_wiersza(&r)
            && meta_map.get("model_only").is_some_and(prawdziwa)
        {
            continue;
        }
        let klucz = klucz_tozsamosci(&r);
        match indeksy.get(&klucz) {
            Some(&idx) => {
                if aktywnosc_id(&r) > aktywnosc_id(&wybrane[idx]) {
                    wybrane[idx] = r;
                }
            }
            None => {
                indeksy.insert(klucz, wybrane.len());
                wybrane.push(r);
            }
        }
    }
    Ok(wybrane)
}

fn pobierz_wiersze(conn: &Connection, sql: &str, parametry: Vec<SqlValue>) -> Result<Vec<Map<String, Value>>, Blad> {
    let mut stmt = conn.prepare(sql)?;
    let kolumny: Vec<String> = stmt.column_names().map(str::to_owned).collect();
    let mut rows = stmt.query(params_from_iter(parametry))?;
    let mut wynik = Vec::new();
    while let Some(row) = rows.next()? {
        let mut mapa = Map::new();
        for (i, kolumna) in kolumny.iter().enumerate() {
            mapa.insert(kolumna.clone(), wartosc_z_ref(row.get_ref(i)?)?);
        }
        wynik.push(mapa);
    }
    Ok(wynik)
}

fn wartosc_z_ref(v: ValueRef<'_>) -> Result<Value, Blad> {
    match v {
        ValueRef::Null => Ok(Value::Null),
        ValueRef::Integer(i) => Ok(Value::from(i)),
        ValueRef::Real(f) => Ok(liczba_z_f64(f)),
        ValueRef::Text(b) => match std::str::from_utf8(b) {
            Ok(s) => Ok(Value::String(s.to_owned())),
            Err(_) => Err(Blad::komunikat(Rodzaj::Sqlite, "Could not decode to UTF-8".to_owned())),
        },
        ValueRef::Blob(b) => Ok(Value::String(repr_bajtow(b))),
    }
}

fn liczba_z_f64(f: f64) -> Value {
    if f.is_finite() {
        Number::from_f64(f).map_or(Value::Null, Value::Number)
    } else {
        Value::String(repr_float_py(f))
    }
}

fn repr_bajtow(b: &[u8]) -> String {
    let cudzyslow = if b.contains(&b'\'') && !b.contains(&b'"') {
        '"'
    } else {
        '\''
    };
    let mut wynik = String::from("b");
    wynik.push(cudzyslow);
    for &z in b {
        match z {
            b'\\' => wynik.push_str("\\\\"),
            b'\n' => wynik.push_str("\\n"),
            b'\r' => wynik.push_str("\\r"),
            b'\t' => wynik.push_str("\\t"),
            z if z == cudzyslow as u8 => {
                wynik.push('\\');
                wynik.push(z as char);
            }
            0x20..=0x7e => wynik.push(z as char),
            z => wynik.push_str(&format!("\\x{z:02x}")),
        }
    }
    wynik.push(cudzyslow);
    wynik
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
enum KluczWartosc {
    Null,
    Int(i64),
    Real(u64),
    Text(String),
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct KluczTozsamosci([KluczWartosc; 6]);

fn klucz_wartosci(v: &Value) -> KluczWartosc {
    match v {
        Value::Null => KluczWartosc::Null,
        Value::Bool(b) => KluczWartosc::Int(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return KluczWartosc::Int(i);
            }
            if let Some(u) = n.as_u64() {
                return match i64::try_from(u) {
                    Ok(i) => KluczWartosc::Int(i),
                    Err(_) => KluczWartosc::Real((u as f64).to_bits()),
                };
            }
            match n.as_f64() {
                Some(f) => klucz_f64(f),
                None => KluczWartosc::Text(n.to_string()),
            }
        }
        Value::String(s) => KluczWartosc::Text(s.clone()),
        inne => KluczWartosc::Text(tekst_pythona(inne)),
    }
}

fn klucz_f64(f: f64) -> KluczWartosc {
    if f.is_nan() {
        return KluczWartosc::Real(f.to_bits());
    }
    if f == 0.0 {
        return KluczWartosc::Int(0);
    }
    if f.is_finite() && f.fract() == 0.0 && (-9_223_372_036_854_775_808.0..9_223_372_036_854_775_808.0).contains(&f) {
        return KluczWartosc::Int(f as i64);
    }
    KluczWartosc::Real(f.to_bits())
}

fn klucz_tozsamosci(r: &Map<String, Value>) -> KluczTozsamosci {
    let pole = |nazwa: &str| r.get(nazwa).map_or(KluczWartosc::Null, klucz_wartosci);
    KluczTozsamosci([
        pole("role"),
        pole("content"),
        pole("timestamp"),
        pole("tool_call_id"),
        pole("tool_calls"),
        pole("tool_name"),
    ])
}

fn wartosc_i64(v: &Value) -> i64 {
    match v {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .unwrap_or(0),
        Value::String(s) => parsuj::<i64>(s).unwrap_or(0),
        _ => 0,
    }
}

fn aktywnosc_id(r: &Map<String, Value>) -> (i64, i64) {
    let active = r.get("active").map_or(0, wartosc_i64);
    let id = r.get("id").map_or(0, wartosc_i64);
    (active, id)
}

fn meta(raw: &Value) -> Option<Map<String, Value>> {
    let mut m = raw.clone();
    for _ in 0..2 {
        if let Value::String(s) = &m {
            let nowe = json_py(s).unwrap_or(Value::Null);
            m = nowe;
        }
    }
    match m {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    }
}

fn meta_z_wiersza(r: &Map<String, Value>) -> Option<Map<String, Value>> {
    r.get("display_metadata").and_then(meta)
}

fn json_py(tekst: &str) -> Option<Value> {
    serde_json::from_str::<Value>(tekst).ok()
}

fn json_z_wartosci(raw: &Value, domyslna: Value) -> Value {
    match raw {
        Value::String(s) => json_py(s).unwrap_or(domyslna),
        _ => domyslna,
    }
}

fn dekoduj_tresc(raw: &Value) -> Value {
    if let Value::String(s) = raw
        && let Some(reszta) = s.strip_prefix(PREFIKS_JSON)
    {
        return json_py(reszta).unwrap_or_else(|| raw.clone());
    }
    raw.clone()
}

fn tresc_wiersza(raw: &Value) -> String {
    let dekodowane = if let Value::String(s) = raw
        && let Some(reszta) = s.strip_prefix(PREFIKS_JSON)
    {
        json_py(reszta).unwrap_or_else(|| raw.clone())
    } else {
        raw.clone()
    };
    tekst_tresci(&dekodowane)
}

fn tekst_tresci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<&str> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) => out.push(s.as_str()),
                    Value::Object(mapa) => {
                        let obraz = matches!(
                            mapa.get("type"),
                            Some(Value::String(s))
                                if s == "image_url" || s == "input_image" || s == "image"
                        );
                        if obraz {
                            out.push("[screenshot]");
                        } else if let Some(Value::String(s)) = mapa.get("text") {
                            out.push(s.as_str());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn tekst_czesci(content: &Value) -> String {
    match content {
        Value::Null => String::new(),
        Value::String(s) => s.clone(),
        Value::Array(items) => {
            let mut out: Vec<&str> = Vec::new();
            for p in items {
                match p {
                    Value::String(s) if !s.is_empty() => out.push(s.as_str()),
                    Value::Object(mapa) => {
                        if let Some(Value::String(s)) = mapa.get("text")
                            && !s.is_empty()
                        {
                            out.push(s.as_str());
                        }
                    }
                    _ => {}
                }
            }
            out.join("\n")
        }
        inne => tekst_pythona(inne),
    }
}

fn czy_streszczenie(content: &Value) -> bool {
    let tekst = tekst_czesci(content);
    let mut t = tekst.trim_start_matches(system::py_isspace);
    if let Some((_, po)) = t.split_once(GRANICA_SCALENIA) {
        t = po.trim_start_matches(system::py_isspace);
    }
    PRZEDROSTKI_STRESZCZENIA.iter().any(|poczatek| t.starts_with(poczatek))
}

fn bez_przekazania(content: &Value) -> Option<String> {
    let Value::String(s) = content else {
        return None;
    };
    let przed = if let Some((lewo, _)) = s.split_once(GRANICA_SCALENIA) {
        let mut p = system::py_strip(lewo).to_owned();
        if p.starts_with(NAGLOWEK_SCALENIA) {
            let reszta = p[NAGLOWEK_SCALENIA.len()..]
                .trim_start_matches(system::py_isspace)
                .to_owned();
            p = reszta;
        }
        p
    } else if let Some((_, prawo)) = s.split_once(KONIEC_STRESZCZENIA) {
        prawo.trim_start_matches(system::py_isspace).to_owned()
    } else {
        String::new()
    };
    if przed.is_empty() { None } else { Some(przed) }
}

fn bez_kontekstu_tury(tekst: &str) -> &str {
    match tekst.split_once(KONTEKST_TURY) {
        Some((przed, _)) => przed,
        None => tekst,
    }
}

fn rodzaj_wiersza(rola: &Value, display_kind: &Value, meta: Option<&Map<String, Value>>) -> Value {
    let rodzaj = if prawdziwa(display_kind) {
        Some(tekst_pythona(display_kind))
    } else {
        None
    };
    let rola_user = matches!(rola, Value::String(s) if s == "user");
    if rola_user && rodzaj.as_deref() == Some("internal_notification") {
        let submission = meta
            .and_then(|m| m.get("submission_id"))
            .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
            .unwrap_or_default();
        if submission.starts_with("run_") {
            return Value::Null;
        }
    }
    rodzaj.map_or(Value::Null, Value::String)
}

fn jak_hermes(row: &Map<String, Value>) -> Map<String, Value> {
    let mut m = Map::new();
    for (k, v) in row {
        if k != "display_identity" && k != "display_order" {
            m.insert(k.clone(), v.clone());
        }
    }
    let compressed = m.remove("_compressed_summary");
    if compressed.as_ref().is_some_and(prawdziwa) {
        m.insert("_compressed_summary".to_owned(), Value::Bool(true));
    }
    let content = m.get("content").cloned().unwrap_or(Value::Null);
    m.insert("content".to_owned(), dekoduj_tresc(&content));
    if m.get("tool_calls").is_some_and(prawdziwa) {
        let raw = m.get("tool_calls").cloned().unwrap_or(Value::Null);
        let parsed = json_z_wartosci(&raw, Value::Array(Vec::new()));
        m.insert("tool_calls".to_owned(), parsed);
    }
    if let Some(v) = m.get("display_metadata").cloned()
        && !v.is_null()
    {
        let meta_val = meta(&v).map_or(Value::Null, Value::Object);
        m.insert("display_metadata".to_owned(), meta_val);
    }
    m
}

fn projektuj_zapasowo(mut m: Map<String, Value>) -> Map<String, Value> {
    let tresc = m.get("content").cloned().unwrap_or(Value::Null);
    let brak_rodzaju = !m.get("display_kind").is_some_and(prawdziwa);
    let assistant = matches!(m.get("role"), Some(Value::String(s)) if s == "assistant");
    let nieudana = match &tresc {
        Value::String(s) => NIEUDANA_TURA.iter().any(|komunikat| system::py_strip(s) == *komunikat),
        _ => false,
    };
    if brak_rodzaju && assistant && nieudana {
        m.insert("display_kind".to_owned(), Value::String("failed_turn".to_owned()));
    }
    let podsumowanie = m.get("_compressed_summary").is_some_and(prawdziwa) || czy_streszczenie(&tresc);
    if !podsumowanie {
        return m;
    }
    match bez_przekazania(&tresc) {
        None => {
            if !m.get("display_kind").is_some_and(prawdziwa) {
                m.insert("display_kind".to_owned(), Value::String("hidden".to_owned()));
            }
        }
        Some(widok) => {
            m.insert("display_content".to_owned(), Value::String(widok));
            m.remove("display_kind");
        }
    }
    m
}

fn int_python(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64()
                && let Ok(i) = i64::try_from(u)
            {
                return Ok(i);
            }
            let f = n.as_f64().unwrap_or(0.0);
            if f.is_nan() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float NaN to integer".to_owned(),
                ));
            }
            if f.is_infinite() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float infinity to integer".to_owned(),
                ));
            }
            Ok(f.trunc() as i64)
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn repr_float_py(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x == f64::INFINITY {
        return "inf".to_owned();
    }
    if x == f64::NEG_INFINITY {
        return "-inf".to_owned();
    }
    repr_float(x)
}

fn float_to_json(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn normalizuj(m: &Map<String, Value>, sesja_id: &str) -> Result<Value, Blad> {
    let mut tool_calls = m.get("tool_calls").cloned().unwrap_or(Value::Null);
    if let Value::String(s) = &tool_calls {
        let nowe = json_py(s).unwrap_or_else(|| Value::Array(Vec::new()));
        tool_calls = nowe;
    }
    let content = m.get("content").cloned().unwrap_or(Value::Null);
    let podsumowanie = m.get("_compressed_summary").is_some_and(prawdziwa) || czy_streszczenie(&content);
    let mut tresc = if podsumowanie {
        match m.get("display_content") {
            Some(v) => tekst_tresci(v),
            None => String::new(),
        }
    } else {
        tekst_tresci(&content)
    };
    let ts_wejsciowe = m.get("timestamp").cloned().unwrap_or(Value::Null);
    let ts_wartosc = if prawdziwa(&ts_wejsciowe) {
        ts_wejsciowe
    } else {
        Value::from(0i64)
    };
    let ts = float_json(&ts_wartosc)?;
    let rola = match m.get("role") {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => Value::String(String::new()),
    };
    let rola_user = matches!(&rola, Value::String(s) if s == "user");
    let rola_assistant = matches!(&rola, Value::String(s) if s == "assistant");
    if rola_user {
        let nowa = bez_kontekstu_tury(&tresc).to_owned();
        tresc = nowa;
    }
    let id_wejsciowe = m.get("id").cloned().unwrap_or(Value::Null);
    let id_wartosc = if prawdziwa(&id_wejsciowe) {
        id_wejsciowe
    } else {
        Value::from(0i64)
    };
    let id = int_python(&id_wartosc)?;
    let ma_tool_calls = prawdziwa(&tool_calls);
    let mysl = if rola_assistant && ma_tool_calls {
        let reasoning = m.get("reasoning").cloned().unwrap_or(Value::Null);
        let wybor = if prawdziwa(&reasoning) {
            reasoning
        } else {
            m.get("reasoning_content").cloned().unwrap_or(Value::Null)
        };
        tekst_tresci(&wybor)
    } else {
        String::new()
    };
    let tool_calls_wyjscie = match tool_calls {
        Value::Array(lista) => Value::Array(lista),
        _ => Value::Array(Vec::new()),
    };
    let display_metadata = m.get("display_metadata").cloned().unwrap_or(Value::Null);
    let meta_map = meta(&display_metadata);
    let rodzaj = rodzaj_wiersza(&rola, m.get("display_kind").unwrap_or(&Value::Null), meta_map.as_ref());
    let meta_wyjscie = meta_map.map_or(Value::Null, Value::Object);
    let aktywny = m.get("active").is_none_or(prawdziwa);
    let skompaktowany = m.get("compacted").is_some_and(prawdziwa);
    let klucz_tresc = format!("{}|{}|{tresc}", tekst_pythona(&rola), repr_float_py(ts));
    let klucz_hex = sha256_hex(klucz_tresc.as_bytes());
    let klucz = klucz_hex.get(..16).unwrap_or("").to_owned();
    let tool_call_id = m.get("tool_call_id").cloned().unwrap_or(Value::Null);
    let tool_name = m.get("tool_name").cloned().unwrap_or(Value::Null);
    let mut out = Map::new();
    out.insert("id".to_owned(), Value::from(id));
    out.insert("sesja_id".to_owned(), Value::String(sesja_id.to_owned()));
    out.insert("rola".to_owned(), rola);
    out.insert("tresc".to_owned(), Value::String(tresc));
    out.insert("tool_calls".to_owned(), tool_calls_wyjscie);
    out.insert("mysl".to_owned(), Value::String(mysl));
    out.insert("tool_call_id".to_owned(), tool_call_id);
    out.insert("tool_name".to_owned(), tool_name);
    out.insert("ts".to_owned(), float_to_json(ts));
    out.insert("rodzaj".to_owned(), rodzaj);
    out.insert("meta".to_owned(), meta_wyjscie);
    out.insert("podsumowanie".to_owned(), Value::Bool(podsumowanie));
    out.insert("aktywny".to_owned(), Value::Bool(aktywny));
    out.insert("skompaktowany".to_owned(), Value::Bool(skompaktowany));
    out.insert("klucz".to_owned(), Value::String(klucz));
    Ok(Value::Object(out))
}

fn tekst_tury(conn: &Connection, sesje: &[String], po_id: i64, maks: i64) -> Result<String, Blad> {
    let miejsca = vec!["?"; sesje.len()].join(", ");
    let sql = format!(
        "SELECT role, content, tool_calls, display_kind, display_metadata FROM messages \
         WHERE session_id IN ({miejsca}) AND id > ? AND role IN ('assistant', 'user') \
         AND (active = 1 OR compacted = 1) ORDER BY id LIMIT ?"
    );
    let mut parametry: Vec<SqlValue> = sesje.iter().map(|s| SqlValue::Text(s.clone())).collect();
    parametry.push(SqlValue::Integer(po_id));
    parametry.push(SqlValue::Integer(maks));
    let wiersze = pobierz_wiersze(conn, &sql, parametry)?;
    let mut wynik = String::new();
    for r in &wiersze {
        let meta_val = r.get("display_metadata").unwrap_or(&Value::Null);
        let meta_map = meta(meta_val);
        if meta_map
            .as_ref()
            .and_then(|m| m.get("model_only"))
            .is_some_and(prawdziwa)
        {
            continue;
        }
        let dk = r.get("display_kind").unwrap_or(&Value::Null);
        let rodzaj = if prawdziwa(dk) {
            tekst_pythona(dk)
        } else {
            String::new()
        };
        let rola = r.get("role").unwrap_or(&Value::Null);
        if matches!(rola, Value::String(s) if s == "user") {
            if rodzaj != "steer" {
                break;
            }
            continue;
        }
        if !matches!(rodzaj.as_str(), "" | "failed_turn") {
            continue;
        }
        let tool_calls = r.get("tool_calls").unwrap_or(&Value::Null);
        let tc = match tool_calls {
            Value::String(s) => json_py(s).unwrap_or(Value::Null),
            _ => Value::Null,
        };
        if prawdziwa(&tc) {
            continue;
        }
        let content = r.get("content").unwrap_or(&Value::Null);
        let tekst = tresc_wiersza(content);
        let tekst = system::py_strip(&tekst);
        if !tekst.is_empty() && tekst != "[SILENT]" {
            wynik = tekst.to_owned();
        }
    }
    Ok(wynik)
}

#[cfg(test)]
mod testy_wersji {
    use super::*;

    #[test]
    fn wersja_bazy_widzi_zmiane_wiersza_w_miejscu_i_podmiane_pliku() {
        let katalog = std::env::temp_dir().join(format!("jarvo-panel-wersja-{}", std::process::id()));
        std::fs::create_dir_all(&katalog).unwrap();
        let plik = katalog.join("state.db");
        let zapis = Connection::open(&plik).unwrap();
        zapis
            .execute_batch("PRAGMA journal_mode = WAL; CREATE TABLE m(id INTEGER PRIMARY KEY, active INT); INSERT INTO m VALUES (1, 1);")
            .unwrap();
        let pierwsza = wersja_bazy(&plik).unwrap();
        assert_eq!(wersja_bazy(&plik).unwrap(), pierwsza);
        zapis.execute("UPDATE m SET active = 0 WHERE id = 1", []).unwrap();
        let druga = wersja_bazy(&plik).unwrap();
        assert_ne!(druga, pierwsza);
        assert_eq!(wersja_bazy(&plik).unwrap(), druga);
        #[cfg(unix)]
        {
            let nowy = katalog.join("nowy.db");
            Connection::open(&nowy)
                .unwrap()
                .execute_batch("CREATE TABLE m(id INT);")
                .unwrap();
            std::fs::rename(&nowy, &plik).unwrap();
            assert_ne!(wersja_bazy(&plik).unwrap().0, druga.0);
        }
        WERSJE.lock().unwrap().remove(&plik);
        drop(zapis);
        std::fs::remove_dir_all(&katalog).unwrap();
    }
}
