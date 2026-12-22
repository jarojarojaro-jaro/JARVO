//! Macierz wektorów usługi wiedzy: dostęp SQLite do tabeli `wektory` w `<stan>/wiedza.db`.
//!
//! Przeniesione z `wiedza/wektory.py::MacierzWektorow` (c69cbc2b, bez zmian do 15860eb5) wyłącznie
//! połączenie i zapytania. Model, filtrowanie wymiaru, macierz numpy i ranking zostają w Pythonie.
//!
//! Kontrakt `wywolaj(op, args)`:
//! - `otworz {baza, model}` -> `id` (u64): rejestruje macierz, połączenie otwiera leniwie przy pierwszym
//!   `aktualne` (indeks może założyć bazę później). `baza` musi mieć nazwę `wiedza.db`; inne nazwy są
//!   odrzucane, żadna baza Hermesa nie jest otwierana.
//! - `aktualne {id}` -> `null` (bez zmian) albo lista par `[sciezka, wektor base64]` w kolejności
//!   `ORDER BY sciezka` z oryginału. `null` jest wtedy, gdy `PRAGMA data_version` się nie zmieniła albo
//!   po jej zmianie odcisk `(sciezka, hash)` jest ten sam. Pierwsze wywołanie zawsze zwraca listę,
//!   także pustą, jak `MacierzWektorow._aktualne`.
//! - `zamknij {id}` -> `null`: zamyka połączenie i usuwa macierz z rejestru (wywołanie powtórne też daje `null`).
//!
//! Połączenie jest wyłącznie do odczytu (`otworz_ro`, busy timeout 5 s) i jest trzymane w stanie macierzy.
//! Przy zmianie `data_version` czytany jest najpierw tylko odcisk `sciezka, hash`; wiersze z `wektor`
//! są czytane dopiero przy zmianie odcisku, więc zapis indeksu bez zmiany wektorów nie przeładowuje macierzy.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use rusqlite::params;
use serde_json::{Map, Value};

use jarvo_build::util::base64;
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::typ_pythona;
use jarvo_rdzen::fundament::sqlite::otworz_ro;

const NAZWA_BAZY: &str = "wiedza.db";
const CZAS_ZAJETOSCI: Duration = Duration::from_secs(5);

type Odcisk = Vec<(String, Option<String>)>;

struct Macierz {
    baza: PathBuf,
    model: String,
    db: Option<rusqlite::Connection>,
    wersja: Option<i64>,
    odcisk: Option<Odcisk>,
}

static NASTEPNY_ID: AtomicU64 = AtomicU64::new(1);
static MACIERZE: LazyLock<Mutex<HashMap<u64, Arc<Mutex<Macierz>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn obiekt(args: &Value) -> Result<&Map<String, Value>, Blad> {
    args.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argumenty muszą być obiektem, jest {}", typ_pythona(args)),
        )
    })
}

fn tekst_wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być tekstem, jest {}", typ_pythona(v)),
        )),
        None => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("brak argumentu: {klucz}"),
        )),
    }
}

fn id_arg(obj: &Map<String, Value>) -> Result<u64, Blad> {
    match obj.get("id") {
        Some(Value::Number(n)) => {
            if let Some(u) = n.as_u64() {
                Ok(u)
            } else if let Some(i) = n.as_i64() {
                u64::try_from(i).map_err(|_| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, "id musi być liczbą nieujemną")
                })
            } else {
                Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "id musi być liczbą całkowitą",
                ))
            }
        }
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("id musi być liczbą, jest {}", typ_pythona(v)),
        )),
        None => Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: id")),
    }
}

fn odmowa_bazy(baza: &Path) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!(
            "macierz wektorów otwiera tylko bazę {NAZWA_BAZY}, nie: {}",
            baza.display()
        ),
    )
}

fn sprawdz_nazwe_bazy(baza: &Path) -> Result<(), Blad> {
    if baza.file_name() != Some(OsStr::new(NAZWA_BAZY)) {
        return Err(odmowa_bazy(baza));
    }
    if let Ok(kanoniczna) = std::fs::canonicalize(baza)
        && kanoniczna.file_name() != Some(OsStr::new(NAZWA_BAZY))
    {
        return Err(odmowa_bazy(baza));
    }
    Ok(())
}

fn otworz(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let baza = tekst_wymagany(obj, "baza")?;
    let model = tekst_wymagany(obj, "model")?;
    sprawdz_nazwe_bazy(Path::new(baza))?;
    let macierz = Macierz {
        baza: PathBuf::from(baza),
        model: model.to_owned(),
        db: None,
        wersja: None,
        odcisk: None,
    };
    let id = NASTEPNY_ID.fetch_add(1, Ordering::Relaxed);
    MACIERZE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(Mutex::new(macierz)));
    Ok(Value::from(id))
}

fn aktualne(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(obj)?;
    let macierz = {
        let rejestr = MACIERZE.lock().unwrap_or_else(|e| e.into_inner());
        rejestr
            .get(&id)
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznana macierz: {id}")))?
    };
    let mut m = macierz.lock().unwrap_or_else(|e| e.into_inner());
    if m.db.is_none() {
        sprawdz_nazwe_bazy(&m.baza)?;
        let db = otworz_ro(&m.baza, CZAS_ZAJETOSCI)?;
        m.db = Some(db);
    }
    let (wersja, nowy_odcisk, lista): (i64, Option<Odcisk>, Option<Vec<Value>>) = {
        let db = m.db.as_ref().expect("połączenie macierzy otwarte");
        let wersja: i64 = db.query_row("PRAGMA data_version", [], |r| r.get(0))?;
        if m.wersja == Some(wersja) {
            return Ok(Value::Null);
        }
        let odcisk: Odcisk = {
            let mut stmt =
                db.prepare("SELECT sciezka, hash FROM wektory WHERE model = ? ORDER BY sciezka")?;
            let wiersze = stmt.query_map(params![m.model.as_str()], |r| {
                Ok((r.get::<_, String>(0)?, r.get::<_, Option<String>>(1)?))
            })?;
            wiersze.collect::<rusqlite::Result<Vec<_>>>()?
        };
        if m.odcisk.as_ref() == Some(&odcisk) {
            (wersja, None, None)
        } else {
            let wiersze: Vec<(String, Option<String>, Vec<u8>)> = {
                let mut stmt = db.prepare(
                    "SELECT sciezka, hash, wektor FROM wektory WHERE model = ? ORDER BY sciezka",
                )?;
                let wiersze = stmt.query_map(params![m.model.as_str()], |r| {
                    Ok((
                        r.get::<_, String>(0)?,
                        r.get::<_, Option<String>>(1)?,
                        r.get::<_, Vec<u8>>(2)?,
                    ))
                })?;
                wiersze.collect::<rusqlite::Result<Vec<_>>>()?
            };
            let mut odcisk_nowy = Vec::with_capacity(wiersze.len());
            let mut lista_wierszy = Vec::with_capacity(wiersze.len());
            for (s, h, b) in wiersze {
                odcisk_nowy.push((s.clone(), h));
                lista_wierszy.push(Value::Array(vec![
                    Value::String(s),
                    Value::String(base64(&b)),
                ]));
            }
            (wersja, Some(odcisk_nowy), Some(lista_wierszy))
        }
    };
    m.wersja = Some(wersja);
    if let Some(odcisk) = nowy_odcisk {
        m.odcisk = Some(odcisk);
    }
    match lista {
        Some(wiersze) => Ok(Value::Array(wiersze)),
        None => Ok(Value::Null),
    }
}

fn zamknij(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(obj)?;
    let usunieta = {
        let mut rejestr = MACIERZE.lock().unwrap_or_else(|e| e.into_inner());
        rejestr.remove(&id)
    };
    drop(usunieta);
    Ok(Value::Null)
}

/// Wejście macierzy wektorów: operacje `otworz`, `aktualne` i `zamknij` z kontraktem w opisie modułu.
pub fn wywolaj(op: &str, args: &Value) -> Result<Value, Blad> {
    let obj = obiekt(args)?;
    match op {
        "otworz" => otworz(obj),
        "aktualne" => aktualne(obj),
        "zamknij" => zamknij(obj),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja macierzy: {op}"),
        )),
    }
}
