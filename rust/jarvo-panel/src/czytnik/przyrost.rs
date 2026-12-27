//! Odczyt przyrostowy sesji (`czytaj_przyrostowo` z `hq/plugin/czytnik.py`): lekki odcisk starych wierszy w SQLite,
//! a z bazy tylko wiersze nowsze niż ostatnio. Pełny odczyt przy pierwszym czytaniu, zmianie starych wierszy,
//! kompresji i wszędzie tam, gdzie nowy wiersz mógłby zmienić wcześniejsze pozycje.

use sha2::{Digest, Sha256};

use super::*;

type Odcisk = [u8; 32];

/// Stan ostatniego odczytu jednej sesji.
struct Stan {
    kolumny: HashSet<String>,
    ma_trigger: bool,
    indeks: bool,
    max_id: i64,
    max_order: i64,
    /// SHA-256 odcisków wszystkich wierszy do `max_id`; nowe wiersze dopisują się na końcu.
    skrot: Sha256,
    znak: Option<Znak>,
    /// Skróty tożsamości widocznych wierszy; tylko dla sesji bez pełnego indeksu.
    tozsamosci: HashSet<Odcisk>,
    /// Bez indeksu: wiadomość użytkownika ze streszczeniem kompresji ma tożsamość zależną od rozpakowanej treści.
    nosnik: bool,
    /// Skróty `message_uid`; powtórka (także skrótu) znaczy tylko pełny odczyt.
    uids: HashSet<u64>,
    sesja: SesjaCzytnika,
}

/// Tani znak wierszy sesji z samych indeksów i licznika zmian Hermesa (`transcript_revision`, który podbijają triggery
/// przy każdej zmianie treści i metadanych): równy znak = te same wiersze, bez czytania ich z dysku.
#[derive(Clone, Copy, PartialEq, Eq)]
struct Znak {
    rewizja: i64,
    wiersze: i64,
    aktywne: i64,
    widoczne: i64,
    kolejnosc: i64,
}

const SQL_ZNAKU: &str = "SELECT s.transcript_revision, a.n, a.aktywne, w.n, w.kolejnosc FROM sessions s, \
    (SELECT COUNT(*) AS n, COALESCE(SUM(active), 0) AS aktywne FROM messages \
        INDEXED BY idx_messages_session_active WHERE session_id = ?1 AND id <= ?2) a, \
    (SELECT COUNT(*) AS n, COALESCE(SUM(display_order), 0) AS kolejnosc FROM messages \
        INDEXED BY idx_messages_display_page WHERE session_id = ?1 AND (active = 1 OR compacted = 1) AND id <= ?2) w \
    WHERE s.id = ?1 AND 2 = (SELECT COUNT(*) FROM sqlite_master WHERE type = 'trigger' \
        AND name IN ('messages_transcript_revision_update', 'messages_display_revision_update'))";

/// Znak wierszy o id ≤ `granica`; `None`: baza bez licznika zmian albo indeksów (starszy Hermes), decyduje odcisk.
fn znak(conn: &Connection, sesja_id: &str, granica: i64) -> Result<Option<Znak>, Blad> {
    let Ok(mut stmt) = conn.prepare(SQL_ZNAKU) else {
        return Ok(None);
    };
    Ok(stmt
        .query_row(rusqlite::params![sesja_id, granica], |r| {
            Ok(Znak {
                rewizja: r.get(0)?,
                wiersze: r.get(1)?,
                aktywne: r.get(2)?,
                widoczne: r.get(3)?,
                kolejnosc: r.get(4)?,
            })
        })
        .optional()?)
}

impl Stan {
    fn bajty(&self) -> usize {
        let skroty = (self.sesja.skroty.len() + self.uids.capacity()) * size_of::<u64>();
        self.sesja.wiersze.bajty() + skroty + self.tozsamosci.capacity() * size_of::<Odcisk>()
    }
}

/// Bajty wierszy rozmów w pamięci. Najdłuższa rozmowa (Jarvo, 36 tys. wierszy) ma po spakowaniu ok. 24 MB, a mieści się
/// razem z kilkoma następnymi: rozmowa wypchnięta przez inną otwiera się po 1,5 do 10 s zamiast po 40 ms.
const PAMIEC_WIERSZY: usize = 48 << 20;

type Wpis = std::sync::Arc<Mutex<Option<Stan>>>;
type KluczSesji = (PathBuf, String);
static STANY: Mutex<PamiecBajtow<KluczSesji, Wpis>> = Mutex::new(PamiecBajtow::nowa(PAMIEC_WIERSZY));

fn skrot_uid(uid: &Value) -> u64 {
    let mut h = DefaultHasher::new();
    tekst_pythona(uid).hash(&mut h);
    h.finish()
}

/// Sesje linii oddanej z `PAMIEC_CZYTNIKA` są w użyciu: nie wypadają przed dawniej otwartymi.
pub(super) fn odswiez(plik: &Path, sesje: &[String]) {
    let mut stany = STANY.lock().unwrap_or_else(|e| e.into_inner());
    for sid in sesje {
        stany.znajdz(|(p, s), _| s == sid && p == plik);
    }
}

const DODATKI: [&str; 7] = [
    "display_kind",
    "display_metadata",
    "reasoning",
    "reasoning_content",
    "codex_message_items",
    "message_uid",
    "absorbed_message_uids",
];

/// Pole jednoznacznie: NULL (`N`), pusty tekst (`0:`) i dowolny tekst bez escapowania.
fn pole_net(kolumna: &str) -> String {
    format!("CASE WHEN {kolumna} IS NULL THEN 'N' ELSE OCTET_LENGTH({kolumna}) || ':' || {kolumna} END")
}

/// Odcisk wiersza w SQL. Z triggerem Hermesa `display_identity` zastępuje treść i `tool_calls`, więc SQLite nie czyta
/// ich z dysku; wiersz bez indeksu wchodzi cały.
fn sql_odcisku(kolumny: &HashSet<String>, ma_trigger: bool) -> String {
    let ufaj = ma_trigger && kolumny.contains("display_identity");
    let ident = if ufaj {
        "COALESCE(hex(substr(display_identity, 1, 16)), 'N')"
    } else {
        "'N'"
    };
    let mut sql = format!(
        "COALESCE(id, 'N') || ',' || COALESCE(active, 'N') || ',' || COALESCE(compacted, 'N') || ',' || \
         COALESCE(_compressed_summary, 'N') || ',' || COALESCE(display_order, 'N') || ',' || {ident}"
    );
    let dodatki: Vec<&str> = DODATKI.into_iter().filter(|k| kolumny.contains(*k)).collect();
    if !dodatki.is_empty() {
        let warunek = dodatki.iter().map(|k| format!("{k} IS NOT NULL")).collect::<Vec<_>>();
        let wartosci = dodatki.iter().map(|k| pole_net(k)).collect::<Vec<_>>();
        sql.push_str(&format!(
            " || CASE WHEN {} THEN '|' || {} ELSE '' END",
            warunek.join(" OR "),
            wartosci.join(" || '|' || ")
        ));
    }
    let tresc = format!(
        "'#' || {} || '|' || {} || '|' || CASE WHEN timestamp IS NULL THEN 'N' ELSE printf('%.17g', timestamp) END \
         || '|' || {} || '|' || {} || '|' || {}",
        pole_net("role"),
        pole_net("content"),
        pole_net("tool_call_id"),
        pole_net("tool_calls"),
        pole_net("tool_name")
    );
    if ufaj {
        sql.push_str(&format!(
            " || CASE WHEN display_identity IS NULL THEN {tresc} ELSE '' END"
        ));
    } else {
        sql.push_str(&format!(" || {tresc}"));
    }
    format!("SELECT id, {sql} FROM messages WHERE session_id = ?1 AND id > ?2 AND id <= ?3 ORDER BY id")
}

/// Dopisuje do skrótu odciski wierszy o id w `(od, granica]`; zwraca najwyższe id albo `None`, gdy takich nie ma.
fn dopisz_odciski(
    conn: &Connection,
    sesja_id: &str,
    sql: &str,
    od: i64,
    granica: i64,
    skrot: &mut Sha256,
) -> Result<Option<i64>, Blad> {
    let mut stmt = conn.prepare(sql)?;
    let mut rows = stmt.query(rusqlite::params![sesja_id, od, granica])?;
    let mut max_id = None;
    while let Some(row) = rows.next()? {
        max_id = Some(row.get(0)?);
        if let ValueRef::Text(t) | ValueRef::Blob(t) = row.get_ref(1)? {
            skrot.update(t);
        }
        skrot.update([0x1e]);
    }
    Ok(max_id)
}

fn skrot_tozsamosci(r: &Map<String, Value>) -> Odcisk {
    let mut h = Sha256::new();
    for pole in klucz_tozsamosci(r).0 {
        let (typ, bajty): (u8, Vec<u8>) = match pole {
            KluczWartosc::Null => (0, Vec::new()),
            KluczWartosc::Int(i) => (1, i.to_le_bytes().to_vec()),
            KluczWartosc::Real(f) => (2, f.to_le_bytes().to_vec()),
            KluczWartosc::Text(t) => (3, t.into_bytes()),
        };
        h.update([typ]);
        h.update((bajty.len() as u64).to_le_bytes());
        h.update(bajty);
    }
    h.finalize().into()
}

fn calkowita(r: &Map<String, Value>, pole: &str) -> Option<i64> {
    r.get(pole).and_then(Value::as_i64)
}

fn niepuste<'a>(r: &'a Map<String, Value>, pole: &str) -> Option<&'a Value> {
    r.get(pole).filter(|v| prawdziwa(v))
}

fn przekazanie(r: &Map<String, Value>) -> bool {
    niepuste(r, "_compressed_summary").is_some()
        || czy_streszczenie(&dekoduj_tresc(r.get("content").unwrap_or(&Value::Null)))
}

/// Nowe wiersze jako czysty dopisek: widoczne do dodania. `None`: potrzebny pełny odczyt.
fn dopisek(nowe: Vec<Map<String, Value>>, stan: &mut Stan) -> Option<Vec<Map<String, Value>>> {
    let mut wynik = Vec::with_capacity(nowe.len());
    for r in nowe {
        if niepuste(&r, "absorbed_message_uids").is_some_and(|v| v.as_str() != Some("[]")) {
            return None;
        }
        if let Some(uid) = niepuste(&r, "message_uid")
            && !stan.uids.insert(skrot_uid(uid))
        {
            return None;
        }
        if calkowita(&r, "active") != Some(1) && calkowita(&r, "compacted") != Some(1) {
            continue;
        }
        let model_only = meta_z_wiersza(&r).is_some_and(|m| m.get("model_only").is_some_and(prawdziwa));
        if stan.indeks {
            let kolejnosc = calkowita(&r, "display_order")?;
            let bez_tozsamosci = r.get("display_identity").is_some_and(Value::is_null);
            if bez_tozsamosci || kolejnosc <= stan.max_order {
                return None;
            }
            if model_only {
                // zapytanie o widok patrzy na jedno dekodowanie JSON, a `meta` na dwa: rozstrzyga pełny odczyt
                return None;
            }
            stan.max_order = kolejnosc;
        } else {
            if model_only {
                continue;
            }
            let uzytkownik = r.get("role").and_then(Value::as_str) == Some("user");
            if (stan.nosnik && uzytkownik) || !stan.tozsamosci.insert(skrot_tozsamosci(&r)) {
                return None;
            }
        }
        // streszczenie zmienia dobór sąsiednich wierszy; wiersz z danymi Codeksa też idzie pełnym odczytem
        if przekazanie(&r) || niepuste(&r, "codex_message_items").is_some() {
            return None;
        }
        wynik.push(r);
    }
    Some(wynik)
}

fn pozycje(wiersze: Vec<Map<String, Value>>, sesja_id: &str) -> Result<Vec<Value>, Blad> {
    wiersze
        .into_iter()
        .map(|w| normalizuj(projekcja::projektuj(jak_hermes(w)), sesja_id))
        .collect()
}

/// Dopisane wiersze doczytane do `stary`; `None`: potrzebny pełny odczyt.
fn doczytaj(
    conn: &Connection,
    sesja_id: &str,
    mut stary: Stan,
    kolumny: &HashSet<String>,
    ma_trigger: bool,
) -> Result<Option<Stan>, Blad> {
    if stary.kolumny != *kolumny || stary.ma_trigger != ma_trigger {
        return Ok(None);
    }
    let sql = sql_odcisku(kolumny, ma_trigger);
    let teraz = znak(conn, sesja_id, stary.max_id)?;
    if teraz.is_none() || teraz != stary.znak {
        let mut skrot = Sha256::new();
        dopisz_odciski(conn, sesja_id, &sql, i64::MIN, stary.max_id, &mut skrot)?;
        if skrot.finalize() != stary.skrot.clone().finalize() {
            return Ok(None);
        }
        stary.znak = teraz;
    }
    let Some(max_id) = dopisz_odciski(conn, sesja_id, &sql, stary.max_id, i64::MAX, &mut stary.skrot)? else {
        return Ok(Some(stary));
    };
    let nowe = pobierz_wiersze(
        conn,
        "SELECT * FROM messages WHERE session_id = ? AND id > ? ORDER BY id ASC",
        vec![SqlValue::Text(sesja_id.to_owned()), SqlValue::Integer(stary.max_id)],
    )?;
    let Some(nowe) = dopisek(nowe, &mut stary) else {
        return Ok(None);
    };
    stary.sesja.dopisz(pozycje(nowe, sesja_id)?);
    stary.max_id = max_id;
    stary.znak = znak(conn, sesja_id, max_id)?;
    Ok(Some(stary))
}

fn pelny(conn: &Connection, sesja_id: &str, kolumny: HashSet<String>, ma_trigger: bool) -> Result<Stan, Blad> {
    #[cfg(test)]
    if sesja_id == "s" {
        testy::PELNE.fetch_add(1, std::sync::atomic::Ordering::SeqCst);
    }
    let mut skrot = Sha256::new();
    let sql = sql_odcisku(&kolumny, ma_trigger);
    let max_id = dopisz_odciski(conn, sesja_id, &sql, i64::MIN, i64::MAX, &mut skrot)?.unwrap_or(0);
    let indeks = ma_pelny_indeks(conn, sesja_id, &kolumny)?;
    let wiersze = wiersze_widoku(conn, sesja_id)?;
    let mut max_order = 0;
    let mut tozsamosci = HashSet::new();
    let mut nosnik = false;
    if indeks {
        max_order = wiersze
            .iter()
            .filter_map(|r| calkowita(r, "display_order"))
            .max()
            .unwrap_or(0);
    } else {
        tozsamosci = wiersze.iter().map(skrot_tozsamosci).collect();
        nosnik = wiersze
            .iter()
            .any(|r| r.get("role").and_then(Value::as_str) == Some("user") && przekazanie(r));
    }
    let mut uids = HashSet::new();
    if kolumny.contains("message_uid") {
        let mut stmt = conn.prepare(
            "SELECT DISTINCT message_uid FROM messages WHERE session_id = ? AND message_uid IS NOT NULL AND message_uid != ''",
        )?;
        let mut rows = stmt.query([sesja_id])?;
        while let Some(row) = rows.next()? {
            uids.insert(skrot_uid(&wartosc_z_ref(row.get_ref(0)?)?));
        }
    }
    Ok(Stan {
        kolumny,
        ma_trigger,
        indeks,
        max_id,
        max_order,
        znak: znak(conn, sesja_id, max_id)?,
        skrot,
        tozsamosci,
        nosnik,
        uids,
        sesja: SesjaCzytnika::nowa(sesja_id, Some(pozycje(wiersze, sesja_id)?)),
    })
}

/// Sesja z bazy: tylko nowe wiersze, gdy stare się nie zmieniły.
pub(super) fn czytaj(conn: &Connection, plik: &Path, sesja_id: &str) -> Result<SesjaCzytnika, Blad> {
    let klucz = (plik.to_owned(), sesja_id.to_owned());
    let wpis = {
        let mut stany = STANY.lock().unwrap_or_else(|e| e.into_inner());
        match stany.pobierz(&klucz) {
            Some(wpis) => wpis.clone(),
            None => {
                let wpis = Wpis::default();
                stany.zapisz(klucz.clone(), wpis.clone(), 0);
                wpis
            }
        }
    };
    // równoległe odczyty tej samej sesji czekają na pierwszy i biorą jego wynik, zamiast czytać całość drugi raz
    let mut miejsce = wpis.lock().unwrap_or_else(|e| e.into_inner());
    let stary = miejsce.take();
    let istnieje = conn
        .query_row("SELECT 1 FROM sessions WHERE id = ?", [sesja_id], |_| Ok(()))
        .optional()?;
    if istnieje.is_none() {
        return Ok(SesjaCzytnika::nowa(sesja_id, None));
    }
    conn.execute_batch("BEGIN")?;
    let stan = (|| {
        let kolumny = kolumny_tabeli(conn, "messages")?;
        let ma_trigger = conn
            .query_row(
                "SELECT 1 FROM sqlite_master WHERE type = 'trigger' AND name = 'messages_display_identity_update'",
                [],
                |_| Ok(()),
            )
            .optional()?
            .is_some();
        if let Some(stary) = stary
            && let Some(stan) = doczytaj(conn, sesja_id, stary, &kolumny, ma_trigger)?
        {
            return Ok(stan);
        }
        pelny(conn, sesja_id, kolumny, ma_trigger)
    })();
    let _ = conn.execute_batch("ROLLBACK");
    let stan: Stan = stan.map_err(|e: Blad| e)?;
    let sesja = stan.sesja.clone();
    let bajty = stan.bajty();
    *miejsce = Some(stan);
    let wypadly = STANY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .zapisz(klucz, wpis.clone(), bajty);
    if !wypadly.is_empty() {
        // gotowe linie dzielą wiersze ze stanami: bez tego wypchnięta sesja dalej zajmowałaby pamięć
        let mut linie = PAMIEC_CZYTNIKA.lock().unwrap_or_else(|e| e.into_inner());
        linie.retain(|((p, sesje), _, _)| !wypadly.iter().any(|(w, s)| w == p && sesje.contains(s)));
    }
    Ok(sesja)
}

/// Pełny odczyt bez odcisków i znaku, na których opiera się dopisywanie.
pub(super) fn bez_pamieci(conn: &Connection, sesja_id: &str) -> Result<SesjaCzytnika, Blad> {
    let istnieje = conn
        .query_row("SELECT 1 FROM sessions WHERE id = ?", [sesja_id], |_| Ok(()))
        .optional()?;
    if istnieje.is_none() {
        return Ok(SesjaCzytnika::nowa(sesja_id, None));
    }
    conn.execute_batch("BEGIN")?;
    let wiersze = wiersze_widoku(conn, sesja_id);
    let _ = conn.execute_batch("ROLLBACK");
    Ok(SesjaCzytnika::nowa(sesja_id, Some(pozycje(wiersze?, sesja_id)?)))
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    pub(super) static PELNE: AtomicUsize = AtomicUsize::new(0);

    /// Rozmiary po spakowaniu: Jarvo, Hacker, Bigshort i Steve Jobs. Dopóki się nie mieściły, wejście do jednej
    /// wypychało drugą, a powrót czytał całą historię od nowa.
    #[test]
    fn dlugie_rozmowy_mieszcza_sie_razem() {
        let mut stany = PamiecBajtow::nowa(PAMIEC_WIERSZY);
        let wypadly: Vec<_> = [24, 8, 2, 2].map(|mb| stany.zapisz(mb, (), mb << 20)).concat();
        assert!(wypadly.is_empty(), "wypadły rozmowy {wypadly:?} MB");
    }

    #[test]
    fn rownolegle_odczyty_czytaja_calosc_raz() {
        let katalog = std::env::temp_dir().join(format!("jarvo-panel-przyrost-{}", std::process::id()));
        std::fs::create_dir_all(&katalog).unwrap();
        let plik = katalog.join("state.db");
        let zapis = Connection::open(&plik).unwrap();
        zapis
            .execute_batch(
                "PRAGMA journal_mode = WAL;
                 CREATE TABLE sessions(id TEXT PRIMARY KEY);
                 CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT,
                 timestamp REAL, active INT, compacted INT, tool_call_id TEXT, tool_calls TEXT, tool_name
                 TEXT, effect_disposition TEXT, token_count INTEGER, finish_reason TEXT, reasoning TEXT,
                 reasoning_content TEXT, reasoning_details TEXT, codex_reasoning_items TEXT,
                 codex_message_items TEXT, platform_message_id TEXT, observed INTEGER, _compressed_summary
                 INTEGER, api_content TEXT, display_kind TEXT, display_metadata TEXT, display_identity BLOB,
                 display_order INTEGER, message_uid TEXT, absorbed_message_uids TEXT, tool_call_uids TEXT,
                 tool_call_uid TEXT);
                 INSERT INTO sessions VALUES ('s');
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 3000)
                 INSERT INTO messages(id, session_id, role, content, timestamp, active, compacted)
                 SELECT i, 's', 'user', 'tekst ' || i, i, 1, 0 FROM n;",
            )
            .unwrap();
        std::thread::scope(|s| {
            for _ in 0..4 {
                s.spawn(|| {
                    let conn = Connection::open(&plik).unwrap();
                    czytaj(&conn, &plik, "s").unwrap();
                });
            }
        });
        assert_eq!(PELNE.load(Ordering::SeqCst), 1);
        drop(zapis);
        std::fs::remove_dir_all(&katalog).unwrap();
    }

    /// Tani znak zamiast czytania starych wierszy: po każdej zmianie wynik jak pełny odczyt, a dopisek nie czyta całości.
    #[test]
    fn znak_wykrywa_kazda_zmiane_starych_wierszy() {
        let katalog = std::env::temp_dir().join(format!("jarvo-panel-znak-{}", std::process::id()));
        std::fs::create_dir_all(&katalog).unwrap();
        let plik = katalog.join("state.db");
        let conn = Connection::open(&plik).unwrap();
        conn.execute_batch(
            "CREATE TABLE sessions(id TEXT PRIMARY KEY, transcript_revision INTEGER NOT NULL DEFAULT 0);
                 CREATE TABLE messages(id INTEGER PRIMARY KEY, session_id TEXT, role TEXT, content TEXT,
                 timestamp REAL, active INT, compacted INT, tool_call_id TEXT, tool_calls TEXT, tool_name
                 TEXT, effect_disposition TEXT, token_count INTEGER, finish_reason TEXT, reasoning TEXT,
                 reasoning_content TEXT, reasoning_details TEXT, codex_reasoning_items TEXT,
                 codex_message_items TEXT, platform_message_id TEXT, observed INTEGER, _compressed_summary
                 INTEGER, api_content TEXT, display_kind TEXT, display_metadata TEXT, display_identity BLOB,
                 display_order INTEGER, message_uid TEXT, absorbed_message_uids TEXT, tool_call_uids TEXT,
                 tool_call_uid TEXT);
                 CREATE INDEX idx_messages_session_active ON messages(session_id, active, timestamp);
                 CREATE INDEX idx_messages_display_page ON messages(session_id, display_order, active DESC, id
                 DESC) WHERE active = 1 OR compacted = 1;
                 CREATE TRIGGER messages_transcript_revision_update AFTER UPDATE OF role, content, api_content,
                 tool_calls, tool_call_id, tool_name, reasoning, reasoning_content, reasoning_details ON
                 messages BEGIN UPDATE sessions SET transcript_revision = transcript_revision + 1 WHERE id =
                 new.session_id; END;
                 CREATE TRIGGER messages_display_revision_update AFTER UPDATE OF codex_reasoning_items,
                 codex_message_items, display_kind, display_metadata ON messages BEGIN UPDATE sessions SET
                 transcript_revision = transcript_revision + 1 WHERE id = new.session_id; END;
                 CREATE TRIGGER messages_display_identity_update AFTER UPDATE OF role, content, timestamp,
                 tool_call_id, tool_calls, tool_name, display_kind ON messages WHEN new.role IS NOT old.role OR
                 new.content IS NOT old.content OR new.timestamp IS NOT old.timestamp OR new.tool_call_id IS NOT
                 old.tool_call_id OR new.tool_calls IS NOT old.tool_calls OR new.tool_name IS NOT old.tool_name
                 OR (new.display_kind IS NOT old.display_kind AND new.role = 'user') BEGIN UPDATE messages SET
                 display_identity = NULL, display_order = NULL WHERE id = new.id OR ( session_id =
                 old.session_id AND display_identity = old.display_identity AND (active = 1 OR compacted = 1) );
                 END;
                 INSERT INTO sessions(id) VALUES ('z');
                 WITH RECURSIVE n(i) AS (SELECT 1 UNION ALL SELECT i + 1 FROM n WHERE i < 40)
                 INSERT INTO messages(id, session_id, role, content, timestamp, active, compacted, message_uid,
                 display_identity, display_order)
                 SELECT i, 'z', 'user', 'tekst ' || i, i, 1, 0, 'u' || i, CAST('t' || i AS BLOB), i FROM n;",
        )
        .unwrap();
        assert!(znak(&conn, "z", i64::MAX).unwrap().is_some());
        let zmiany = [
            "SELECT 1",
            "INSERT INTO messages(id, session_id, role, content, timestamp, active, compacted, message_uid,
             display_identity, display_order) VALUES (41, 'z', 'assistant', 'nowa', 41, 1, 0, 'u41', x'41', 41)",
            "UPDATE messages SET content = 'poprawiona' WHERE id = 7",
            "UPDATE messages SET display_identity = x'07', display_order = 7 WHERE id = 7",
            "UPDATE messages SET display_metadata = '{\"a\": 1}' WHERE id = 9",
            "UPDATE messages SET api_content = 'x' WHERE id = 9",
            "UPDATE messages SET active = 0, compacted = 1 WHERE id < 20",
            "UPDATE messages SET compacted = 0 WHERE id = 3",
            "UPDATE messages SET display_order = 100 WHERE id = 30",
            "UPDATE messages SET active = 0 WHERE id = 35",
            "DELETE FROM messages WHERE id = 41",
            "DELETE FROM messages WHERE id = 25",
            "INSERT INTO messages(id, session_id, role, content, timestamp, active, compacted, message_uid,
             display_identity, display_order) VALUES (50, 'z', 'user', 'po usunięciu', 50, 1, 0, 'u50', x'50', 150)",
        ];
        for (i, zmiana) in zmiany.iter().enumerate() {
            conn.execute_batch(zmiana).unwrap();
            let przyrostowo = czytaj(&conn, &plik, "z").unwrap();
            let calosc = czytaj(&conn, &katalog.join(format!("inny-{i}")), "z").unwrap();
            assert_eq!(przyrostowo.wiersze, calosc.wiersze, "{zmiana}");
        }
        drop(conn);
        std::fs::remove_dir_all(&katalog).unwrap();
    }
}
