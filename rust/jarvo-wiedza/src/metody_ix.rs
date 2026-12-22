//! Dyspozytor metod indeksu, wyszukiwania, oceny i wektorów z `wiedza/wiedza.py`
//! (`c69cbc2b`, linie 1331–2241 oraz `status`, `lint`, `odswiez_listy_hubow`, `zbuduj_index`,
//! `pokrycie_wektorow`, `opis_wektorow`).
//!
//! Interfejs: [`wywolaj`]. Operacje nazywają się jak metody i funkcje Pythona; metody
//! `KlientWektorow` mają prefiks `klient.`. `args` to obiekt nazwanych parametrów oryginału.
//! `Indeks` trzymany jest pod numerem `ix` (`otworz` z `args.sk = {root, stan}` -> `id`,
//! `zamknij` z `args.ix`), a `KlientWektorow` pod numerem `klient` (`klient.otworz`).
//!
//! Testowe wektory ze sztucznego klienta przychodzą przez `hermes`:
//! - `wektory_model []` -> model (gdy deskryptor nie ma `model`),
//! - `wektory_osadz [teksty, czas_s]` -> lista wektorów albo `null`,
//! - `wektory_najblizsze [teksty, n, zakres, czas_s]` -> lista par `[ścieżka, kosinus]` albo `null`.
//!
//! Baza `wiedza.db` jest otwierana wyłącznie przez `jarvo_skarbiec::indeks::Indeks` (rusqlite);
//! moduł nie wykonuje SQL przekazanego z zewnątrz i nie otwiera baz Hermesa.

use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use rusqlite::types::ValueRef;
use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{float_json, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::sqlite::czy_blad_sqlite;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::system::py_strip;

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::lint;
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, BEZ_KLUCZY, INDEKS_SWIEZY_S, KSIEGA, LUSTRO_REPO, MAX_ALIASOW, MAX_PYTAN_KLUCZY,
    MAX_SLOW_KLUCZY, MAX_STRESZCZENIA_HUBA, MAX_ZNAKOW_PYTANIA, MAX_ZNAKOW_SLOWA, MAX_ZNAKOW_WEKTORA,
    Notatka, PLIK_KLUCZY, POZA_WYSZUKIWANIEM, PROFIL_TOZSAMOSCI, SUROWE, Skarbiec, TOZSAMOSC,
    WEKTORY_CZAS_ZAPISU_S, WEKTORY_PACZKA, WERSJA_INDEKSU, aliasy_notatki,
};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::szukanie::{self, MAX_SLOW_ZAPYTANIA, SILNIK, SILNIKI, Szukanie};
use crate::zapisy;

macro_rules! szukanie_opcje {
    ($limit:expr, $folder:expr, $agent:expr, $zrodla:expr, $zakres:expr, $wektory:expr, $silnik:expr) => {
        Szukanie {
            limit: $limit,
            folder: $folder,
            agent: $agent,
            zrodla: $zrodla,
            zakres: $zakres,
            wektory: $wektory,
            silnik: $silnik,
        }
    };
}

static NASTEPNY_ID: AtomicU64 = AtomicU64::new(1);
static INDEKSY: LazyLock<Mutex<HashMap<u64, Arc<Mutex<Indeks>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static KLIENCI: LazyLock<Mutex<HashMap<u64, Arc<Mutex<KlientWektorow>>>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

fn nowy_id() -> u64 {
    NASTEPNY_ID.fetch_add(1, Ordering::Relaxed)
}

fn z_indeks_arc(id: u64) -> Result<Arc<Mutex<Indeks>>, Blad> {
    let rejestr = INDEKSY.lock().unwrap_or_else(|e| e.into_inner());
    rejestr
        .get(&id)
        .cloned()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznana instancja: {id}")))
}

fn z_klient_arc(id: u64) -> Result<Arc<Mutex<KlientWektorow>>, Blad> {
    let rejestr = KLIENCI.lock().unwrap_or_else(|e| e.into_inner());
    rejestr
        .get(&id)
        .cloned()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznany klient: {id}")))
}

fn z_indeksem<T>(
    mapa: &Map<String, Value>,
    f: impl FnOnce(&mut Indeks) -> Result<T, Blad>,
) -> Result<T, Blad> {
    let id = ix_id(mapa)?;
    let arc = z_indeks_arc(id)?;
    let mut ix = arc.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut ix)
}

fn z_klientem<T>(
    mapa: &Map<String, Value>,
    f: impl FnOnce(&mut KlientWektorow) -> Result<T, Blad>,
) -> Result<T, Blad> {
    let id = klient_id(mapa)?;
    let arc = z_klient_arc(id)?;
    let mut klient = arc.lock().unwrap_or_else(|e| e.into_inner());
    f(&mut klient)
}

// ------------------------------------------------------------------------------------------------ argumenty

fn mapa_argumentow(args: &Value) -> Result<&Map<String, Value>, Blad> {
    args.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argumenty operacji muszą być obiektem",
        )
    })
}

fn tekst_wymagany<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match mapa.get(klucz) {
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

fn tekst_opcjonalny(mapa: &Map<String, Value>, klucz: &str) -> Result<Option<String>, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być tekstem, jest {}", typ_pythona(v)),
        )),
    }
}

fn wartosc_u64(v: &Value, nazwa: &str) -> Result<u64, Blad> {
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(u)
            } else if let Some(i) = n.as_i64() {
                u64::try_from(i).map_err(|_| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, format!("{nazwa} musi być liczbą nieujemną"))
                })
            } else {
                Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("{nazwa} musi być liczbą całkowitą"),
                ))
            }
        }
        Value::String(s) => s.trim().parse::<u64>().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument {nazwa} musi być liczbą"),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "argument {nazwa} musi być liczbą, jest {}",
                typ_pythona(inne)
            ),
        )),
    }
}

fn ix_id(mapa: &Map<String, Value>) -> Result<u64, Blad> {
    match mapa.get("ix") {
        Some(v) => wartosc_u64(v, "ix"),
        None => Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: ix")),
    }
}

fn klient_id(mapa: &Map<String, Value>) -> Result<u64, Blad> {
    match mapa.get("klient") {
        Some(v) => wartosc_u64(v, "klient"),
        None => Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: klient")),
    }
}

fn bool_arg(mapa: &Map<String, Value>, klucz: &str, domyslna: bool) -> bool {
    match mapa.get(klucz) {
        None | Some(Value::Null) => domyslna,
        Some(v) => prawdziwa(v),
    }
}

fn liczba_i64_arg(mapa: &Map<String, Value>, klucz: &str, domyslna: i64) -> Result<i64, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(domyslna),
        Some(Value::Bool(b)) => Ok(if *b { 1 } else { 0 }),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, format!("{klucz} poza zakresem"))
                })
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("{klucz} musi być liczbą całkowitą"),
                ))
            }
        }
        Some(Value::String(s)) => s.trim().parse::<i64>().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument {klucz} musi być liczbą całkowitą"),
            )
        }),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być liczbą, jest {}", typ_pythona(v)),
        )),
    }
}

fn liczba_f64_arg(
    mapa: &Map<String, Value>,
    klucz: &str,
    domyslna: Option<f64>,
) -> Result<Option<f64>, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(domyslna),
        Some(Value::Number(n)) => n.as_f64().map(Some).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("{klucz} musi być liczbą"),
            )
        }),
        Some(Value::Bool(b)) => Ok(Some(if *b { 1.0 } else { 0.0 })),
        Some(Value::String(s)) => s.trim().parse::<f64>().map(Some).map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument {klucz} musi być liczbą"),
            )
        }),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być liczbą, jest {}", typ_pythona(v)),
        )),
    }
}

fn lista_tekstow_wymagana(
    mapa: &Map<String, Value>,
    klucz: &str,
) -> Result<Vec<String>, Blad> {
    match mapa.get(klucz) {
        None => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("brak argumentu: {klucz}"),
        )),
        Some(Value::Array(_)) => lista_tekstow_arg(mapa, klucz),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być listą, jest {}", typ_pythona(v)),
        )),
    }
}

fn liczba_i64_wymagana(mapa: &Map<String, Value>, klucz: &str) -> Result<i64, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("brak argumentu: {klucz}"),
        )),
        Some(_) => liczba_i64_arg(mapa, klucz, 0),
    }
}

fn lista_tekstow_arg(mapa: &Map<String, Value>, klucz: &str) -> Result<Vec<String>, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(lista)) => {
            let mut out = Vec::with_capacity(lista.len());
            for v in lista {
                match v {
                    Value::String(s) => out.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "argument {klucz} musi być listą tekstów, jest element {}",
                                typ_pythona(inne)
                            ),
                        ));
                    }
                }
            }
            Ok(out)
        }
        Some(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być listą, jest {}", typ_pythona(v)),
        )),
    }
}

fn pomin_tozsamosc_arg(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) | Some(Value::Bool(false)) => String::new(),
        Some(Value::Bool(true)) => PROFIL_TOZSAMOSCI.to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(inne) if prawdziwa(inne) => tekst_pythona(inne),
        Some(_) => String::new(),
    }
}

// ------------------------------------------------------------------------------------------------ skarbiec

fn stan_domyslny(root: &Path) -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_STATE_DIR").filter(|v| !v.is_empty()) {
        return PathBuf::from(v);
    }
    let root_abs =
        jarvo_rdzen::system::realpath(root.as_os_str()).unwrap_or_else(|_| root.to_path_buf());
    root_abs
        .parent()
        .map_or_else(|| PathBuf::from("state"), |p| p.join("state"))
}

fn skarbiec_z_wartosci(v: &Value) -> Result<Skarbiec, Blad> {
    let Some(mapa) = v.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument sk musi być obiektem, jest {}", typ_pythona(v)),
        ));
    };
    let root = tekst_wymagany(mapa, "root")?;
    let stan = match mapa.get("stan") {
        Some(Value::String(s)) if !s.is_empty() => PathBuf::from(s.as_str()),
        None | Some(Value::Null) | Some(Value::String(_)) => stan_domyslny(Path::new(root)),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument stan musi być tekstem, jest {}", typ_pythona(v)),
            ));
        }
    };
    Skarbiec::nowy(Path::new(root), &stan)
}

fn skarbiec_dla(mapa: &Map<String, Value>, ix: &Indeks) -> Result<Skarbiec, Blad> {
    match mapa.get("sk") {
        Some(v) if !v.is_null() => skarbiec_z_wartosci(v),
        _ => Ok(ix.sk.clone()),
    }
}

fn skarbiec_z_args(mapa: &Map<String, Value>) -> Result<Skarbiec, Blad> {
    if let Some(v) = mapa.get("sk")
        && !v.is_null()
    {
        return skarbiec_z_wartosci(v);
    }
    if mapa.contains_key("ix") {
        let id = ix_id(mapa)?;
        let arc = z_indeks_arc(id)?;
        let ix = arc.lock().unwrap_or_else(|e| e.into_inner());
        return Ok(ix.sk.clone());
    }
    Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: sk"))
}

fn sk_do_value(sk: &Skarbiec) -> Value {
    let mut m = Map::new();
    m.insert(
        "root".to_owned(),
        Value::String(tekst_sciezki(&sk.root)),
    );
    m.insert(
        "stan".to_owned(),
        Value::String(tekst_sciezki(&sk.stan)),
    );
    Value::Object(m)
}

// ------------------------------------------------------------------------------------------------ SQLite

fn wartosc_sqlite(v: ValueRef<'_>) -> Value {
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => Value::from(f),
        ValueRef::Text(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
        ValueRef::Blob(b) => Value::Array(b.iter().map(|x| Value::from(*x)).collect()),
    }
}

fn wiersze_notatek(ix: &Indeks) -> Result<Value, Blad> {
    let db = ix.baza()?;
    let mut stmt = db.prepare(
        "SELECT sciezka, mtime, rozmiar, tytul, streszczenie, typ, status, agent, folder, zmieniono, \
         wazne_do, hub, slowa FROM pliki ORDER BY sciezka",
    )?;
    let kolumny = [
        "sciezka",
        "mtime",
        "rozmiar",
        "tytul",
        "streszczenie",
        "typ",
        "status",
        "agent",
        "folder",
        "zmieniono",
        "wazne_do",
        "hub",
        "slowa",
    ];
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut m = Map::new();
        for (i, nazwa) in kolumny.iter().enumerate() {
            m.insert((*nazwa).to_owned(), wartosc_sqlite(row.get_ref(i)?));
        }
        out.push(Value::Object(m));
    }
    Ok(Value::Array(out))
}

fn wiersze_linkow(ix: &Indeks) -> Result<Value, Blad> {
    let db = ix.baza()?;
    let mut stmt = db.prepare("SELECT z, do_, etykieta, auto, rozwiazany FROM linki")?;
    let kolumny = ["z", "do_", "etykieta", "auto", "rozwiazany"];
    let mut rows = stmt.query([])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let mut m = Map::new();
        for (i, nazwa) in kolumny.iter().enumerate() {
            m.insert((*nazwa).to_owned(), wartosc_sqlite(row.get_ref(i)?));
        }
        out.push(Value::Object(m));
    }
    Ok(Value::Array(out))
}

fn pokrycie_wektorow_db(ix: &Indeks, model: &str) -> Result<(i64, i64), Blad> {
    let db = ix.baza()?;
    let mut stmt = db.prepare(
        "SELECT w.sciezka, v.sciezka IS NOT NULL FROM wpisy w LEFT JOIN wektory v \
         ON v.sciezka=w.sciezka AND v.mtime=w.mtime AND v.rozmiar=w.rozmiar \
         AND (?='' OR v.model=?) AND length(v.wektor)>0",
    )?;
    let mut rows = stmt.query(params![model, model])?;
    let mut aktualne = 0i64;
    let mut razem = 0i64;
    while let Some(row) = rows.next()? {
        let sciezka: String = row.get(0)?;
        let pasuje: i64 = row.get(1)?;
        if POZA_WYSZUKIWANIEM
            .iter()
            .any(|p| sciezka.starts_with(*p))
        {
            continue;
        }
        razem += 1;
        if pasuje != 0 {
            aktualne += 1;
        }
    }
    Ok((aktualne, razem))
}

fn stan_kluczy_op(ix: &Indeks) -> Result<Value, Blad> {
    let db = ix.baza()?;
    let z_kluczami: HashSet<String> = {
        let mut stmt = db.prepare("SELECT sciezka FROM klucze")?;
        let mut rows = stmt.query([])?;
        let mut set = HashSet::new();
        while let Some(row) = rows.next()? {
            set.insert(row.get::<_, String>(0)?);
        }
        set
    };
    let mut notatek = 0i64;
    let mut z = 0i64;
    {
        let mut stmt = db.prepare("SELECT sciezka FROM pliki")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let rel: String = row.get(0)?;
            if zapisy::notatka_do_kluczy(&rel) {
                notatek += 1;
                if z_kluczami.contains(&rel) {
                    z += 1;
                }
            }
        }
    }
    let mut m = Map::new();
    m.insert("notatek".to_owned(), Value::from(notatek));
    m.insert("z_kluczami".to_owned(), Value::from(z));
    Ok(Value::Object(m))
}

fn stan_wektorow_op(ix: &Indeks, sk: &Skarbiec) -> Result<Value, Blad> {
    let klient = KlientWektorow::nowy(&sk.stan, None);
    let mut modele = Map::new();
    {
        let db = ix.baza()?;
        let mut stmt = db.prepare("SELECT model, count(*) FROM wektory GROUP BY model")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let model: Option<String> = row.get(0)?;
            let ile: i64 = row.get(1)?;
            let klucz = model.unwrap_or_else(|| "null".to_owned());
            modele.insert(klucz, Value::from(ile));
        }
    }
    let (wektorow, notatek) = pokrycie_wektorow_db(ix, &klient.model())?;
    let mut m = Map::new();
    m.insert("usluga".to_owned(), Value::Bool(klient.dostepny()));
    m.insert("model".to_owned(), Value::String(klient.model()));
    m.insert(
        "powod".to_owned(),
        Value::String(if klient.dostepny() {
            String::new()
        } else {
            klient.blad()
        }),
    );
    m.insert("modele".to_owned(), Value::Object(modele));
    m.insert("wektorow".to_owned(), Value::from(wektorow));
    m.insert("notatek".to_owned(), Value::from(notatek));
    Ok(Value::Object(m))
}

// ------------------------------------------------------------------------------------------------ wektory: bajty i JSON

fn wektory_do_value(wynik: Option<Vec<Vec<f32>>>) -> Value {
    match wynik {
        None => Value::Null,
        Some(lista) => Value::Array(
            lista
                .into_iter()
                .map(|v| {
                    Value::Array(v.into_iter().map(|x| Value::from(f64::from(x))).collect())
                })
                .collect(),
        ),
    }
}

fn pary_do_value(wynik: Option<Vec<(String, f64)>>) -> Value {
    match wynik {
        None => Value::Null,
        Some(lista) => Value::Array(
            lista
                .into_iter()
                .map(|(s, x)| Value::Array(vec![Value::String(s), Value::from(x)]))
                .collect(),
        ),
    }
}

fn parsuj_wektory(lista: &[Value]) -> Option<Vec<Vec<f32>>> {
    let mut out = Vec::with_capacity(lista.len());
    for v in lista {
        let Value::Array(a) = v else {
            return None;
        };
        let mut wektor = Vec::with_capacity(a.len());
        for x in a {
            let f = x.as_f64()?;
            wektor.push(f as f32);
        }
        out.push(wektor);
    }
    Some(out)
}

fn wektory_foremne(wektory: &[Vec<f32>]) -> bool {
    let Some(pierwszy) = wektory.first() else {
        return false;
    };
    !pierwszy.is_empty() && wektory.iter().all(|v| v.len() == pierwszy.len())
}

fn pary_z_wartosci(v: &Value) -> Result<Value, Blad> {
    match v {
        Value::Null => Ok(Value::Null),
        Value::Array(lista) => {
            let mut out = Vec::with_capacity(lista.len());
            for para in lista {
                let Value::Array(pola) = para else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "wektory_najblizsze: element nie jest parą",
                    ));
                };
                if pola.len() != 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        "wektory_najblizsze: para musi mieć dwa elementy",
                    ));
                }
                let s = tekst_pythona(&pola[0]);
                let x = float_json(&pola[1])?;
                out.push(Value::Array(vec![Value::String(s), Value::from(x)]));
            }
            Ok(Value::Array(out))
        }
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("wektory_najblizsze zwróciło {}", typ_pythona(inne)),
        )),
    }
}

fn bajty_z_wartosci(v: &Value) -> Result<Vec<u8>, Blad> {
    match v {
        Value::Array(lista) => {
            let mut out = Vec::with_capacity(lista.len());
            for x in lista {
                let n = x.as_u64().ok_or_else(|| {
                    Blad::komunikat(Rodzaj::ZlyTyp, "bajt musi być liczbą 0..255")
                })?;
                out.push(u8::try_from(n).map_err(|_| {
                    Blad::komunikat(Rodzaj::ZlyTyp, "bajt musi być liczbą 0..255")
                })?);
            }
            Ok(out)
        }
        Value::String(s) => base64_decode(s)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "zły zapis base64 bajtów")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("bajty muszą być listą liczb albo base64, jest {}", typ_pythona(inne)),
        )),
    }
}

fn base64_encode(dane: &[u8]) -> String {
    const ZNAKI: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(dane.len().div_ceil(3) * 4);
    for chunk in dane.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = if chunk.len() > 1 { u32::from(chunk[1]) } else { 0 };
        let b2 = if chunk.len() > 2 { u32::from(chunk[2]) } else { 0 };
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(ZNAKI[((n >> 18) & 63) as usize] as char);
        out.push(ZNAKI[((n >> 12) & 63) as usize] as char);
        if chunk.len() > 1 {
            out.push(ZNAKI[((n >> 6) & 63) as usize] as char);
        } else {
            out.push('=');
        }
        if chunk.len() > 2 {
            out.push(ZNAKI[(n & 63) as usize] as char);
        } else {
            out.push('=');
        }
    }
    out
}

fn base64_decode(s: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    let mut pad = 0usize;
    for c in s.bytes() {
        if c.is_ascii_whitespace() {
            continue;
        }
        if c == b'=' {
            pad += 1;
            if pad > 2 {
                return None;
            }
            continue;
        }
        if pad > 0 {
            return None;
        }
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => return None,
        } as u32;
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((buf >> bits) as u8);
            buf &= (1 << bits) - 1;
        }
    }
    if bits >= 6 {
        return None;
    }
    Some(out)
}

// ------------------------------------------------------------------------------------------------ wektory: klient testowy

enum RodzajWektorow {
    Brak,
    Id(u64),
    Nowy {
        stan: PathBuf,
        czas_s: Option<f64>,
    },
    Hermes {
        model: Option<String>,
        ma_najblizsze: bool,
        stan: Option<String>,
    },
}

fn rodzaj_wektorow(v: Option<&Value>) -> Result<RodzajWektorow, Blad> {
    match v {
        None | Some(Value::Null) => Ok(RodzajWektorow::Brak),
        Some(Value::Number(n)) => {
            let wartosc = Value::Number(n.clone());
            let id = wartosc_u64(&wartosc, "wektory")?;
            Ok(RodzajWektorow::Id(id))
        }
        Some(Value::String(s)) if s.as_str() == "hermes" => Ok(RodzajWektorow::Hermes {
            model: None,
            ma_najblizsze: false,
            stan: None,
        }),
        Some(Value::Object(m)) => {
            let jest_hermes = m.get("hermes").is_some_and(prawdziwa)
                || (m.contains_key("model") && !m.contains_key("stan"));
            if jest_hermes {
                let model = match m.get("model") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(inne) => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "argument model musi być tekstem, jest {}",
                                typ_pythona(inne)
                            ),
                        ));
                    }
                };
                let ma_najblizsze = m.get("ma_najblizsze").is_some_and(prawdziwa);
                let stan = match m.get("stan") {
                    None | Some(Value::Null) => None,
                    Some(Value::String(s)) => Some(s.clone()),
                    Some(inne) => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "argument stan musi być tekstem, jest {}",
                                typ_pythona(inne)
                            ),
                        ));
                    }
                };
                Ok(RodzajWektorow::Hermes {
                    model,
                    ma_najblizsze,
                    stan,
                })
            } else {
                let stan = match m.get("stan") {
                    Some(Value::String(s)) => s.clone(),
                    Some(inne) => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "argument stan musi być tekstem, jest {}",
                                typ_pythona(inne)
                            ),
                        ));
                    }
                    None => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            "argument wektory musi mieć stan albo hermes",
                        ));
                    }
                };
                let czas_s = match m.get("czas_s") {
                    None | Some(Value::Null) => None,
                    Some(x) => x.as_f64().map(Some).ok_or_else(|| {
                        Blad::komunikat(Rodzaj::ZlyTyp, "argument czas_s musi być liczbą")
                    })?,
                };
                Ok(RodzajWektorow::Nowy {
                    stan: PathBuf::from(stan),
                    czas_s,
                })
            }
        }
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "argument wektory ma zły typ: {}",
                typ_pythona(inne)
            ),
        )),
    }
}

fn model_z_rodzaju(rodzaj: &RodzajWektorow, hermes: &crate::Hermes<'_>) -> Result<String, Blad> {
    match rodzaj {
        RodzajWektorow::Hermes { model, .. } => match model {
            Some(m) => Ok(m.clone()),
            None => match hermes("wektory_model", json!([]))? {
                Value::Null => Ok(String::new()),
                Value::String(s) => Ok(s),
                inne => Ok(tekst_pythona(&inne)),
            },
        },
        _ => Ok(String::new()),
    }
}

fn hermes_osadz(
    hermes: &crate::Hermes<'_>,
    teksty: &[String],
    czas_s: Option<f64>,
) -> Result<Option<Vec<Vec<f32>>>, Blad> {
    let w = hermes("wektory_osadz", json!([teksty, czas_s]))?;
    match w {
        Value::Null => Ok(None),
        Value::Array(lista) => {
            if lista.is_empty() {
                return Ok(None);
            }
            match parsuj_wektory(&lista) {
                Some(v) => Ok(Some(v)),
                None => Ok(None),
            }
        }
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("wektory_osadz zwróciło {}", typ_pythona(&inne)),
        )),
    }
}

fn przygotuj_teksty(
    ix: &Indeks,
    q: &str,
    zakres: &[String],
) -> Result<Vec<String>, Blad> {
    let mut out = Vec::new();
    for z in szukanie::zdania_zapytania(q) {
        let rozszerzone = szukanie::rozszerz(ix, &z, zakres)?;
        out.push(format!("query: {rozszerzone}"));
    }
    Ok(out)
}

fn czy_ma_wiersze(ix: &Indeks, model: &str) -> Result<bool, Blad> {
    let db = ix.baza()?;
    let wynik: Option<i64> = db
        .query_row(
            "SELECT 1 FROM wektory WHERE model = ? LIMIT 1",
            params![model],
            |r| r.get(0),
        )
        .optional()?;
    Ok(wynik.is_some())
}

fn wiersze_wektorow(ix: &Indeks, model: &str) -> Result<Vec<(String, Vec<u8>)>, Blad> {
    let db = ix.baza()?;
    let mut stmt = db.prepare("SELECT sciezka, wektor FROM wektory WHERE model = ?")?;
    let mut rows = stmt.query(params![model])?;
    let mut out = Vec::new();
    while let Some(row) = rows.next()? {
        let s: String = row.get(0)?;
        let blob: Option<Vec<u8>> = row.get(1)?;
        out.push((s, blob.unwrap_or_default()));
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ proxy HTTP dla sztucznego klienta

enum Plan {
    Wektory(Vec<Vec<f32>>),
    Brak,
}

struct ProxyWektorow {
    klient: KlientWektorow,
    katalog: PathBuf,
    stop: Arc<AtomicBool>,
    watek: Option<thread::JoinHandle<()>>,
}

impl ProxyWektorow {
    fn nowy(model: &str, plany: Vec<Plan>) -> Result<Self, Blad> {
        let katalog = std::env::temp_dir().join(format!(
            "jarvo-wiedza-wektory-{}-{}",
            std::process::id(),
            nowy_id()
        ));
        std::fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| Blad::systemu(e, &katalog))?;
        let port = listener
            .local_addr()
            .map_err(|e| Blad::systemu(e, &katalog))?
            .port();
        let stan = json!({"port": port, "token": "t", "model": model});
        let plik = katalog.join("wektory.json");
        let tekst = serde_json::to_string(&stan)
            .map_err(|e| Blad::komunikat(Rodzaj::Runtime, e.to_string()))?;
        std::fs::write(&plik, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
        let _ = listener.set_nonblocking(true);
        let stop = Arc::new(AtomicBool::new(false));
        let stop_watku = Arc::clone(&stop);
        let model_w = model.to_owned();
        let watek = thread::spawn(move || {
            let mut kolejka: VecDeque<Plan> = plany.into_iter().collect();
            while !stop_watku.load(Ordering::Relaxed) {
                match listener.accept() {
                    Ok((mut strumien, _)) => {
                        let _ = strumien.set_read_timeout(Some(Duration::from_secs(30)));
                        let _ = strumien.set_write_timeout(Some(Duration::from_secs(30)));
                        obsluz_zadanie(&mut strumien, &mut kolejka, &model_w);
                    }
                    Err(e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                        thread::sleep(Duration::from_millis(1));
                    }
                    Err(_) => break,
                }
            }
        });
        let klient = KlientWektorow::nowy(&katalog, Some(30.0));
        Ok(Self {
            klient,
            katalog,
            stop,
            watek: Some(watek),
        })
    }
}

impl Drop for ProxyWektorow {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        if let Some(watek) = self.watek.take() {
            let _ = watek.join();
        }
        let _ = std::fs::remove_dir_all(&self.katalog);
    }
}

fn czytaj_zadanie(strumien: &mut TcpStream) -> Option<(String, String, Vec<u8>)> {
    let mut buf = Vec::new();
    let mut tmp = [0u8; 4096];
    let koniec_naglowkow = loop {
        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
            break pos;
        }
        if buf.len() > 1 << 20 {
            return None;
        }
        let n = strumien.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        buf.extend_from_slice(&tmp[..n]);
    };
    let naglowki = String::from_utf8_lossy(&buf[..koniec_naglowkow]).into_owned();
    let mut linie = naglowki.split("\r\n");
    let pierwsza = linie.next()?;
    let mut czesci = pierwsza.split_whitespace();
    let metoda = czesci.next()?.to_owned();
    let sciezka = czesci.next()?.to_owned();
    let mut dlugosc = 0usize;
    for linia in linie {
        if let Some((nazwa, wartosc)) = linia.split_once(':')
            && nazwa.trim().eq_ignore_ascii_case("content-length")
        {
            dlugosc = wartosc.trim().parse::<usize>().ok()?;
        }
    }
    let mut cialo = buf[koniec_naglowkow + 4..].to_vec();
    while cialo.len() < dlugosc {
        let n = strumien.read(&mut tmp).ok()?;
        if n == 0 {
            return None;
        }
        cialo.extend_from_slice(&tmp[..n]);
    }
    cialo.truncate(dlugosc);
    Some((metoda, sciezka, cialo))
}

fn obsluz_zadanie(strumien: &mut TcpStream, kolejka: &mut VecDeque<Plan>, model: &str) {
    let Some((metoda, sciezka, _cialo)) = czytaj_zadanie(strumien) else {
        return;
    };
    let (status, powod, cialo) = if metoda == "POST" && sciezka == "/osadz" {
        match kolejka.pop_front() {
            Some(Plan::Wektory(wektory))
                if !wektory.is_empty() && wektory.iter().all(|v| v.len() == wektory[0].len()) =>
            {
                let wymiar = wektory[0].len();
                let mut bajty = Vec::with_capacity(wymiar * 4 * wektory.len());
                for v in &wektory {
                    for x in v {
                        bajty.extend_from_slice(&x.to_le_bytes());
                    }
                }
                let odp = json!({
                    "model": model,
                    "wymiar": wymiar,
                    "wektory": base64_encode(&bajty),
                });
                (
                    200u16,
                    "OK",
                    serde_json::to_string(&odp).unwrap_or_else(|_| "{}".to_owned()),
                )
            }
            _ => (500u16, "Internal Server Error", "{\"blad\":\"brak\"}".to_owned()),
        }
    } else if metoda == "POST" && sciezka == "/szukaj" {
        (500u16, "Internal Server Error", "{\"blad\":\"brak\"}".to_owned())
    } else {
        (404u16, "Not Found", "{\"blad\":\"nieznana ścieżka\"}".to_owned())
    };
    let odp = format!(
        "HTTP/1.1 {status} {powod}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{cialo}",
        cialo.len()
    );
    let _ = strumien.write_all(odp.as_bytes());
    let _ = strumien.flush();
}

// ------------------------------------------------------------------------------------------------ wyszukiwanie i ocena

fn szukaj_wynik(ix: &mut Indeks, q: &str, opcje: Szukanie<'_>) -> Result<Value, Blad> {
    Ok(Value::Array(szukanie::szukaj(ix, q, opcje)?))
}

fn szukaj_op(
    mapa: &Map<String, Value>,
    ix: &mut Indeks,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let q = tekst_wymagany(mapa, "q")?;
    let limit = usize::try_from(liczba_i64_arg(mapa, "limit", 5)?.max(0)).unwrap_or(usize::MAX);
    let folder = tekst_opcjonalny(mapa, "folder")?;
    let agent = tekst_opcjonalny(mapa, "agent")?;
    let zrodla = bool_arg(mapa, "zrodla", false);
    let silnik = tekst_opcjonalny(mapa, "silnik")?;
    let zakres = lista_tekstow_arg(mapa, "zakres")?;
    let rodzaj = rodzaj_wektorow(mapa.get("wektory"))?;
    match &rodzaj {
        RodzajWektorow::Brak => szukaj_wynik(
            ix,
            q,
            szukanie_opcje!(
                limit,
                folder.as_deref(),
                agent.as_deref(),
                zrodla,
                &zakres,
                None,
                silnik.as_deref()
            ),
        ),
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(&*klient),
                    silnik.as_deref()
                ),
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(&klient),
                    silnik.as_deref()
                ),
            )
        }
        RodzajWektorow::Hermes { .. } => {
            let model = model_z_rodzaju(&rodzaj, hermes)?;
            let efektywny = silnik
                .as_deref()
                .filter(|s| SILNIKI.iter().any(|x| x == s))
                .unwrap_or(SILNIK);
            if model.is_empty() || efektywny == "slowa" {
                return szukaj_wynik(
                    ix,
                    q,
                    szukanie_opcje!(
                        limit,
                        folder.as_deref(),
                        agent.as_deref(),
                        zrodla,
                        &zakres,
                        None,
                        silnik.as_deref()
                    ),
                );
            }
            let teksty = przygotuj_teksty(ix, q, &zakres)?;
            if !czy_ma_wiersze(ix, &model)? {
                return szukaj_wynik(
                    ix,
                    q,
                    szukanie_opcje!(
                        limit,
                        folder.as_deref(),
                        agent.as_deref(),
                        zrodla,
                        &zakres,
                        None,
                        silnik.as_deref()
                    ),
                );
            }
            let Some(wektory) = hermes_osadz(hermes, &teksty, None)? else {
                return szukaj_wynik(
                    ix,
                    q,
                    szukanie_opcje!(
                        limit,
                        folder.as_deref(),
                        agent.as_deref(),
                        zrodla,
                        &zakres,
                        None,
                        silnik.as_deref()
                    ),
                );
            };
            if !wektory_foremne(&wektory) {
                return szukaj_wynik(
                    ix,
                    q,
                    szukanie_opcje!(
                        limit,
                        folder.as_deref(),
                        agent.as_deref(),
                        zrodla,
                        &zakres,
                        None,
                        silnik.as_deref()
                    ),
                );
            }
            let proxy = ProxyWektorow::nowy(&model, vec![Plan::Wektory(wektory)])?;
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(&proxy.klient),
                    silnik.as_deref()
                ),
            )
        }
    }
}

fn notatki_przypomnienia_wynik(
    ix: &mut Indeks,
    q: &str,
    opcje: Szukanie<'_>,
    pomin: &str,
) -> Result<Value, Blad> {
    Ok(Value::Array(szukanie::notatki_przypomnienia(
        ix, q, opcje, pomin,
    )?))
}

fn notatki_przypomnienia_op(
    mapa: &Map<String, Value>,
    ix: &mut Indeks,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let q = tekst_wymagany(mapa, "q")?;
    let limit = usize::try_from(liczba_i64_arg(mapa, "limit", 5)?.max(0)).unwrap_or(usize::MAX);
    let silnik = tekst_opcjonalny(mapa, "silnik")?;
    let zakres = lista_tekstow_arg(mapa, "zakres")?;
    let pomin = pomin_tozsamosc_arg(mapa.get("pomin_tozsamosc"));
    let rodzaj = rodzaj_wektorow(mapa.get("wektory"))?;
    match &rodzaj {
        RodzajWektorow::Brak => notatki_przypomnienia_wynik(
            ix,
            q,
            szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
            &pomin,
        ),
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&*klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Hermes { .. } => {
            let model = model_z_rodzaju(&rodzaj, hermes)?;
            let efektywny = silnik
                .as_deref()
                .filter(|s| SILNIKI.iter().any(|x| x == s))
                .unwrap_or(SILNIK);
            if model.is_empty() || efektywny == "slowa" {
                return notatki_przypomnienia_wynik(
                    ix,
                    q,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let teksty = przygotuj_teksty(ix, q, &zakres)?;
            if !czy_ma_wiersze(ix, &model)? {
                return notatki_przypomnienia_wynik(
                    ix,
                    q,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let Some(wektory) = hermes_osadz(hermes, &teksty, None)? else {
                return notatki_przypomnienia_wynik(
                    ix,
                    q,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            };
            if !wektory_foremne(&wektory) {
                return notatki_przypomnienia_wynik(
                    ix,
                    q,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let proxy = ProxyWektorow::nowy(&model, vec![Plan::Wektory(wektory)])?;
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&proxy.klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
    }
}

fn blad_zestawu() -> Blad {
    Blad::komunikat(
        Rodzaj::ZlaWartosc,
        "zestaw to lista [{\"pytanie\": \"...\", \"wzor\": [\"ścieżka notatki\", ...]}]",
    )
}

fn zestaw_poprawny(zestaw: &[Value]) -> bool {
    for p in zestaw {
        let Value::Object(obj) = p else {
            return false;
        };
        let pytanie_ok = match obj.get("pytanie") {
            Some(v) if prawdziwa(v) => {
                let tekst = tekst_pythona(v);
                !py_strip(&tekst).is_empty()
            }
            _ => false,
        };
        if !pytanie_ok || !matches!(obj.get("wzor"), Some(Value::Array(_))) {
            return false;
        }
    }
    true
}

fn ocena_wynik(
    ix: &mut Indeks,
    zestaw: &[Value],
    opcje: Szukanie<'_>,
    pomin: &str,
) -> Result<Value, Blad> {
    szukanie::ocena(ix, zestaw, opcje, pomin)
}

fn ocena_op(
    mapa: &Map<String, Value>,
    ix: &mut Indeks,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let Some(zestaw_val) = mapa.get("zestaw") else {
        return Err(blad_zestawu());
    };
    let Value::Array(zestaw) = zestaw_val else {
        return Err(blad_zestawu());
    };
    if !zestaw_poprawny(zestaw) {
        return Err(blad_zestawu());
    }
    let limit = usize::try_from(liczba_i64_arg(mapa, "limit", 5)?.max(0)).unwrap_or(usize::MAX);
    let silnik = tekst_opcjonalny(mapa, "silnik")?;
    let zakres = lista_tekstow_arg(mapa, "zakres")?;
    let pomin = pomin_tozsamosc_arg(mapa.get("pomin_tozsamosc"));
    let rodzaj = rodzaj_wektorow(mapa.get("wektory"))?;
    match &rodzaj {
        RodzajWektorow::Brak => ocena_wynik(
            ix,
            zestaw,
            szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
            &pomin,
        ),
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&*klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Hermes { .. } => {
            let model = model_z_rodzaju(&rodzaj, hermes)?;
            let efektywny = silnik
                .as_deref()
                .filter(|s| SILNIKI.iter().any(|x| x == s))
                .unwrap_or(SILNIK);
            if model.is_empty() || efektywny == "slowa" {
                return ocena_wynik(
                    ix,
                    zestaw,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
            ix.odswiez(false, &mut ostrzezenia)?;
            if !czy_ma_wiersze(ix, &model)? {
                return ocena_wynik(
                    ix,
                    zestaw,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let mut plany = Vec::with_capacity(zestaw.len());
            for p in zestaw {
                let Value::Object(obj) = p else {
                    return Err(blad_zestawu());
                };
                let pytanie = obj.get("pytanie").map(tekst_pythona).unwrap_or_default();
                let teksty = przygotuj_teksty(ix, &pytanie, &zakres)?;
                let wektory = hermes_osadz(hermes, &teksty, None)?;
                match wektory {
                    Some(w) if wektory_foremne(&w) => plany.push(Plan::Wektory(w)),
                    _ => plany.push(Plan::Brak),
                }
            }
            if !plany.iter().any(|p| matches!(p, Plan::Wektory(_))) {
                return ocena_wynik(
                    ix,
                    zestaw,
                    szukanie_opcje!(limit, None, None, false, &zakres, None, silnik.as_deref()),
                    &pomin,
                );
            }
            let proxy = ProxyWektorow::nowy(&model, plany)?;
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(&proxy.klient),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
    }
}

fn szukaj_wektorami_op(
    mapa: &Map<String, Value>,
    ix: &Indeks,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let q = tekst_wymagany(mapa, "q")?;
    let n = usize::try_from(liczba_i64_arg(mapa, "n", 30)?.max(0)).unwrap_or(usize::MAX);
    let zakres = lista_tekstow_arg(mapa, "zakres")?;
    if !mapa.contains_key("osadzacz") {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: osadzacz"));
    }
    let rodzaj = rodzaj_wektorow(mapa.get("osadzacz"))?;
    match &rodzaj {
        RodzajWektorow::Brak => Ok(Value::Null),
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            let wynik = szukanie::szukaj_wektorami(ix, &*klient, q, n, &zakres)?;
            Ok(pary_do_value(wynik))
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            let wynik = szukanie::szukaj_wektorami(ix, &klient, q, n, &zakres)?;
            Ok(pary_do_value(wynik))
        }
        RodzajWektorow::Hermes {
            ma_najblizsze,
            stan,
            ..
        } => {
            let model = model_z_rodzaju(&rodzaj, hermes)?;
            if model.is_empty() {
                return Ok(Value::Null);
            }
            let teksty = przygotuj_teksty(ix, q, &zakres)?;
            let stan_ix = tekst_sciezki(&ix.sk.stan);
            if *ma_najblizsze && stan.as_deref() == Some(stan_ix.as_str()) {
                let wynik = hermes(
                    "wektory_najblizsze",
                    json!([teksty, n, zakres, Value::Null]),
                )?;
                return pary_z_wartosci(&wynik);
            }
            let wiersze = wiersze_wektorow(ix, &model)?;
            if wiersze.is_empty() {
                return Ok(Value::Null);
            }
            let Some(pytania) = hermes_osadz(hermes, &teksty, None)? else {
                return Ok(Value::Null);
            };
            if pytania.is_empty() {
                return Ok(Value::Null);
            }
            let lista = szukanie::najblizsze_wektory(&wiersze, &pytania, n, &zakres);
            Ok(pary_do_value(Some(lista)))
        }
    }
}

fn odswiez_wektory_op(
    mapa: &Map<String, Value>,
    ix: &mut Indeks,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
    let przerwa_s = liczba_f64_arg(mapa, "przerwa_s", Some(0.0))?.unwrap_or(0.0);
    if !mapa.contains_key("osadzacz") {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: osadzacz"));
    }
    let rodzaj = rodzaj_wektorow(mapa.get("osadzacz"))?;
    match &rodzaj {
        RodzajWektorow::Brak => {
            let klient = KlientWektorow::nowy(&pusty_katalog(), None);
            ix.odswiez_wektory(&klient, czas_s, przerwa_s)
        }
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            ix.odswiez_wektory(&*klient, czas_s, przerwa_s)
        }
        RodzajWektorow::Nowy { stan, czas_s: c } => {
            let klient = KlientWektorow::nowy(stan, *c);
            ix.odswiez_wektory(&klient, czas_s, przerwa_s)
        }
        RodzajWektorow::Hermes { .. } => {
            let model = model_z_rodzaju(&rodzaj, hermes)?;
            if model.is_empty() {
                let klient = KlientWektorow::nowy(&pusty_katalog(), None);
                return ix.odswiez_wektory(&klient, czas_s, przerwa_s);
            }
            let plany = zaplanuj_osadzanie(ix, &model, hermes, czas_s)?;
            let proxy = ProxyWektorow::nowy(&model, plany)?;
            ix.odswiez_wektory(&proxy.klient, czas_s, przerwa_s)
        }
    }
}

fn pusty_katalog() -> PathBuf {
    std::env::temp_dir().join(format!(
        "jarvo-wiedza-brak-{}-{}",
        std::process::id(),
        nowy_id()
    ))
}

fn zaplanuj_osadzanie(
    ix: &Indeks,
    model: &str,
    hermes: &crate::Hermes<'_>,
    czas_s: Option<f64>,
) -> Result<Vec<Plan>, Blad> {
    let db = ix.baza()?;
    let mut stare: HashMap<String, (f64, i64, Option<String>)> = HashMap::new();
    {
        let mut stmt = db.prepare(
            "SELECT sciezka, mtime, rozmiar, hash FROM wektory \
             WHERE (model = ? OR model IS NULL) AND sciezka IN (SELECT sciezka FROM wpisy)",
        )?;
        let mut rows = stmt.query(params![model])?;
        while let Some(row) = rows.next()? {
            let s: String = row.get(0)?;
            let m: f64 = row.get::<_, Option<f64>>(1)?.unwrap_or(0.0);
            let n: i64 = row.get::<_, Option<i64>>(2)?.unwrap_or(0);
            let h: Option<String> = row.get(3)?;
            stare.insert(s, (m, n, h));
        }
    }
    let mut szukane: Vec<(String, f64, i64)> = Vec::new();
    {
        let mut stmt = db.prepare("SELECT sciezka, mtime, rozmiar FROM wpisy")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let s: String = row.get(0)?;
            let m: f64 = row.get::<_, Option<f64>>(1)?.unwrap_or(0.0);
            let n: i64 = row.get::<_, Option<i64>>(2)?.unwrap_or(0);
            if !POZA_WYSZUKIWANIEM.iter().any(|p| s.starts_with(*p)) {
                szukane.push((s, m, n));
            }
        }
    }
    let zmienione: Vec<(String, f64, i64)> = szukane
        .into_iter()
        .filter(|(s, m, n)| {
            stare
                .get(s)
                .map(|(sm, sn, _)| (*sm, *sn) != (*m, *n))
                .unwrap_or(true)
        })
        .collect();
    let zmienione_zbior: HashSet<&str> = zmienione.iter().map(|(s, _, _)| s.as_str()).collect();
    let mut teksty: HashMap<String, String> = HashMap::new();
    {
        let mut stmt = db.prepare("SELECT sciezka, tytul, streszczenie, tresc FROM fts")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let s: String = row.get(0)?;
            if zmienione_zbior.contains(s.as_str()) {
                let t: String = row.get::<_, Option<String>>(1)?.unwrap_or_default();
                let st: String = row.get::<_, Option<String>>(2)?.unwrap_or_default();
                let tr: String = row.get::<_, Option<String>>(3)?.unwrap_or_default();
                teksty.insert(s, szukanie::tekst_wektora(&t, &st, &tr));
            }
        }
    }
    let mut kolejka: Vec<String> = Vec::new();
    for (s, _m, _n) in &zmienione {
        let Some(tekst) = teksty.get(s) else {
            continue;
        };
        let hex = sha256_hex(tekst.as_bytes());
        let h = hex[..16].to_owned();
        if let Some((_, _, Some(sh))) = stare.get(s)
            && sh == &h
        {
            continue;
        }
        kolejka.push(tekst.clone());
    }
    let mut plany = Vec::new();
    for paczka in kolejka.chunks(WEKTORY_PACZKA) {
        let teksty_paczki: Vec<String> = paczka.to_vec();
        let wynik = hermes("wektory_osadz", json!([teksty_paczki, czas_s]))?;
        match wynik {
            Value::Array(lista) if lista.len() == paczka.len() => match parsuj_wektory(&lista) {
                Some(w) if wektory_foremne(&w) => plany.push(Plan::Wektory(w)),
                _ => {
                    plany.push(Plan::Brak);
                    break;
                }
            },
            _ => {
                plany.push(Plan::Brak);
                break;
            }
        }
    }
    Ok(plany)
}

// ------------------------------------------------------------------------------------------------ funkcje modułu

fn tekst_wektora_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let tytul = tekst_wymagany(mapa, "tytul")?;
    let streszczenie = tekst_opcjonalny(mapa, "streszczenie")?.unwrap_or_default();
    let tresc = tekst_opcjonalny(mapa, "tresc")?.unwrap_or_default();
    Ok(Value::String(szukanie::tekst_wektora(
        tytul,
        &streszczenie,
        &tresc,
    )))
}

fn wektor_do_bajtow_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let Some(Value::Array(lista)) = mapa.get("v") else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument v musi być listą liczb",
        ));
    };
    let mut wektor = Vec::with_capacity(lista.len());
    for x in lista {
        wektor.push(float_json(x)? as f32);
    }
    let bajty = szukanie::wektor_do_bajtow(&wektor);
    Ok(Value::Array(
        bajty.into_iter().map(|b| Value::from(b as i64)).collect(),
    ))
}

fn wektor_z_bajtow_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let Some(b_val) = mapa.get("b") else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: b"));
    };
    let bajty = bajty_z_wartosci(b_val)?;
    let wektor = szukanie::wektor_z_bajtow(&bajty);
    Ok(Value::Array(
        wektor
            .into_iter()
            .map(|x| Value::from(f64::from(x)))
            .collect(),
    ))
}

fn najblizsze_wektory_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let Some(Value::Array(wiersze_val)) = mapa.get("wiersze") else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument wiersze musi być listą par",
        ));
    };
    let mut wiersze: Vec<(String, Vec<u8>)> = Vec::with_capacity(wiersze_val.len());
    for w in wiersze_val {
        let Value::Array(pola) = w else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "wiersz musi być parą [ścieżka, bajty]",
            ));
        };
        if pola.len() != 2 {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "wiersz musi być parą [ścieżka, bajty]",
            ));
        }
        let s = tekst_pythona(&pola[0]);
        let b = bajty_z_wartosci(&pola[1])?;
        wiersze.push((s, b));
    }
    let Some(Value::Array(pytania_val)) = mapa.get("pytania") else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument pytania musi być listą wektorów",
        ));
    };
    let Some(pytania) = parsuj_wektory(pytania_val) else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument pytania musi być listą wektorów liczb",
        ));
    };
    let n = usize::try_from(liczba_i64_wymagana(mapa, "n")?.max(0)).unwrap_or(usize::MAX);
    let zakres = lista_tekstow_arg(mapa, "zakres")?;
    let lista = szukanie::najblizsze_wektory(&wiersze, &pytania, n, &zakres);
    Ok(pary_do_value(Some(lista)))
}

fn aliasy_notatki_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let n_val = mapa
        .get("n")
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: n"))?;
    let Some(obj) = n_val.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument n musi być obiektem notatki",
        ));
    };
    let tekst = |klucz: &str| -> Result<String, Blad> {
        match obj.get(klucz) {
            None | Some(Value::Null) => Ok(String::new()),
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("pole {klucz} notatki musi być tekstem, jest {}", typ_pythona(v)),
            )),
        }
    };
    let fm = match obj.get("fm") {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("pole fm notatki musi być obiektem, jest {}", typ_pythona(v)),
            ));
        }
    };
    let mut linki: Vec<(String, String, bool)> = Vec::new();
    if let Some(Value::Array(lista)) = obj.get("linki") {
        for l in lista {
            match l {
                Value::Array(pola) if pola.len() >= 2 => {
                    let cel = tekst_pythona(&pola[0]);
                    let etykieta = tekst_pythona(&pola[1]);
                    let auto = pola.get(2).is_some_and(prawdziwa);
                    linki.push((cel, etykieta, auto));
                }
                Value::Object(m) => {
                    let cel = m.get("cel").map(tekst_pythona).unwrap_or_default();
                    let etykieta = m.get("etykieta").map(tekst_pythona).unwrap_or_default();
                    let auto = m.get("auto").is_some_and(prawdziwa);
                    linki.push((cel, etykieta, auto));
                }
                _ => {}
            }
        }
    }
    let slowa = liczba_i64_arg(obj, "slowa", 0)?;
    let mtime = liczba_f64_arg(obj, "mtime", Some(0.0))?.unwrap_or(0.0);
    let rozmiar = liczba_i64_arg(obj, "rozmiar", 0)?;
    let notatka = Notatka {
        sciezka: tekst("sciezka")?,
        tytul: tekst("tytul")?,
        streszczenie: tekst("streszczenie")?,
        fm,
        tresc: tekst("tresc")?,
        linki,
        slowa,
        mtime,
        rozmiar,
    };
    let lista = aliasy_notatki(&notatka);
    Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
}

fn stale_op(mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let mut m = Map::new();
    m.insert(
        "MAX_SLOW_ZAPYTANIA".to_owned(),
        Value::from(MAX_SLOW_ZAPYTANIA as i64),
    );
    m.insert(
        "MAX_SLOW_OCENIANYCH".to_owned(),
        Value::from(szukanie::MAX_SLOW_OCENIANYCH as i64),
    );
    m.insert(
        "DLUGIE_ZAPYTANIE".to_owned(),
        Value::from(szukanie::DLUGIE_ZAPYTANIE as i64),
    );
    m.insert(
        "MAX_ZDAN".to_owned(),
        Value::from(szukanie::MAX_ZDAN as i64),
    );
    m.insert(
        "MIN_SLOW_ZDANIA".to_owned(),
        Value::from(szukanie::MIN_SLOW_ZDANIA as i64),
    );
    m.insert(
        "WEKTOROW_W_RANKINGU".to_owned(),
        Value::from(szukanie::WEKTOROW_W_RANKINGU as i64),
    );
    m.insert(
        "RRF_K".to_owned(),
        Value::from(szukanie::RRF_K as i64),
    );
    m.insert(
        "WEKTOROW_HYBRYDY".to_owned(),
        Value::from(szukanie::WEKTOROW_HYBRYDY as i64),
    );
    m.insert(
        "RRF_K_HYBRYDY".to_owned(),
        Value::from(szukanie::RRF_K_HYBRYDY as i64),
    );
    m.insert(
        "SILNIKI".to_owned(),
        Value::Array(
            SILNIKI
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        ),
    );
    m.insert("SILNIK".to_owned(), Value::String(SILNIK.to_owned()));
    m.insert(
        "MAX_DOPISKOW_ALIASOW".to_owned(),
        Value::from(szukanie::MAX_DOPISKOW_ALIASOW as i64),
    );
    m.insert(
        "MAX_NOTATEK_ALIASU".to_owned(),
        Value::from(szukanie::MAX_NOTATEK_ALIASU as i64),
    );
    m.insert(
        "WAGA_KLUCZY".to_owned(),
        Value::from(szukanie::WAGA_KLUCZY),
    );
    m.insert(
        "MAX_ALIASOW".to_owned(),
        Value::from(MAX_ALIASOW as i64),
    );
    m.insert(
        "WERSJA_INDEKSU".to_owned(),
        Value::String(WERSJA_INDEKSU.to_owned()),
    );
    m.insert(
        "INDEKS_SWIEZY_S".to_owned(),
        Value::from(INDEKS_SWIEZY_S),
    );
    m.insert(
        "WEKTORY_CZAS_ZAPISU_S".to_owned(),
        Value::from(WEKTORY_CZAS_ZAPISU_S),
    );
    m.insert(
        "WEKTORY_CZAS_NARZEDZIA_S".to_owned(),
        Value::from(crate::narzedzia::WEKTORY_CZAS_NARZEDZIA_S),
    );
    m.insert(
        "WEKTORY_PACZKA".to_owned(),
        Value::from(WEKTORY_PACZKA as i64),
    );
    m.insert(
        "MAX_ZNAKOW_WEKTORA".to_owned(),
        Value::from(MAX_ZNAKOW_WEKTORA as i64),
    );
    m.insert(
        "POZA_WYSZUKIWANIEM".to_owned(),
        Value::Array(
            POZA_WYSZUKIWANIEM
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        ),
    );
    m.insert(
        "PLIK_KLUCZY".to_owned(),
        Value::String(PLIK_KLUCZY.to_owned()),
    );
    m.insert(
        "BEZ_KLUCZY".to_owned(),
        Value::Array(
            BEZ_KLUCZY
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        ),
    );
    m.insert(
        "MAX_PYTAN_KLUCZY".to_owned(),
        Value::from(MAX_PYTAN_KLUCZY as i64),
    );
    m.insert(
        "MAX_ZNAKOW_PYTANIA".to_owned(),
        Value::from(MAX_ZNAKOW_PYTANIA as i64),
    );
    m.insert(
        "MAX_SLOW_KLUCZY".to_owned(),
        Value::from(MAX_SLOW_KLUCZY as i64),
    );
    m.insert(
        "MAX_ZNAKOW_SLOWA".to_owned(),
        Value::from(MAX_ZNAKOW_SLOWA as i64),
    );
    m.insert("ARCHIWUM".to_owned(), Value::String(ARCHIWUM.to_owned()));
    m.insert("TOZSAMOSC".to_owned(), Value::String(TOZSAMOSC.to_owned()));
    m.insert(
        "PROFIL_TOZSAMOSCI".to_owned(),
        Value::String(PROFIL_TOZSAMOSCI.to_owned()),
    );
    m.insert("KSIEGA".to_owned(), Value::String(KSIEGA.to_owned()));
    m.insert(
        "LUSTRO_REPO".to_owned(),
        Value::String(LUSTRO_REPO.to_owned()),
    );
    m.insert(
        "SUROWE".to_owned(),
        Value::Array(
            SUROWE
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        ),
    );
    m.insert(
        "MAX_STRESZCZENIA_HUBA".to_owned(),
        Value::from(MAX_STRESZCZENIA_HUBA as i64),
    );
    m.insert(
        "WSPOLNE_DLA_MAREK".to_owned(),
        Value::Array(
            szukanie::WSPOLNE_DLA_MAREK
                .iter()
                .map(|s| Value::String((*s).to_owned()))
                .collect(),
        ),
    );
    if let Some(Value::String(nazwa)) = mapa.get("nazwa") {
        return m
            .get(nazwa.as_str())
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznana stała: {nazwa}")));
    }
    Ok(Value::Object(m))
}

// ------------------------------------------------------------------------------------------------ klient wektorów

fn klient_wywolaj(metoda: &str, mapa: &Map<String, Value>) -> Result<Value, Blad> {
    match metoda {
        "otworz" | "nowy" | "KlientWektorow" => {
            let stan = tekst_wymagany(mapa, "stan")?;
            let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
            let klient = KlientWektorow::nowy(Path::new(stan), czas_s);
            let id = nowy_id();
            KLIENCI
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(Mutex::new(klient)));
            Ok(Value::from(id))
        }
        "zamknij" | "usun" => {
            let id = klient_id(mapa)?;
            let _ = KLIENCI
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            Ok(Value::Null)
        }
        "zdrowie" => z_klientem(mapa, |klient| {
            let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
            Ok(klient.zdrowie(czas_s).unwrap_or(Value::Null))
        }),
        "osadz" => z_klientem(mapa, |klient| {
            let teksty = lista_tekstow_wymagana(mapa, "teksty")?;
            let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
            Ok(wektory_do_value(klient.osadz(&teksty, czas_s)))
        }),
        "najblizsze" => z_klientem(mapa, |klient| {
            let teksty = lista_tekstow_wymagana(mapa, "teksty")?;
            let n = usize::try_from(liczba_i64_wymagana(mapa, "n")?.max(0)).unwrap_or(usize::MAX);
            let zakres = lista_tekstow_arg(mapa, "zakres")?;
            let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
            Ok(pary_do_value(klient.najblizsze(
                &teksty, n, &zakres, czas_s,
            )))
        }),
        "_zapytaj" | "zapytaj" => z_klientem(mapa, |klient| {
            let metoda_http = tekst_wymagany(mapa, "metoda")?;
            let sciezka = tekst_wymagany(mapa, "sciezka")?;
            let cialo = match mapa.get("cialo") {
                None | Some(Value::Null) => None,
                Some(v) => Some(v),
            };
            let czas_s = liczba_f64_arg(mapa, "czas_s", None)?;
            Ok(klient
                .zapytaj(metoda_http, sciezka, cialo, czas_s)
                .unwrap_or(Value::Null))
        }),
        "dostepny" => z_klientem(mapa, |klient| Ok(Value::Bool(klient.dostepny()))),
        "model" => z_klientem(mapa, |klient| Ok(Value::String(klient.model()))),
        "blad" => z_klientem(mapa, |klient| Ok(Value::String(klient.blad()))),
        "stan" => z_klientem(mapa, |klient| {
            Ok(Value::String(tekst_sciezki(klient.stan())))
        }),
        "ustaw_model" => z_klientem(mapa, |klient| {
            let model = tekst_wymagany(mapa, "model")?;
            klient.ustaw_model(model.to_owned());
            Ok(Value::Null)
        }),
        "ustaw_token" => z_klientem(mapa, |klient| {
            let token = tekst_wymagany(mapa, "token")?;
            klient.ustaw_token(token.to_owned());
            Ok(Value::Null)
        }),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja klienta: {metoda}"),
        )),
    }
}

// ------------------------------------------------------------------------------------------------ dyspozytor

fn poczytaj_marke(mapa: &Map<String, Value>) -> Result<String, Blad> {
    if !mapa.contains_key("marka") {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: marka"));
    }
    szukanie::sprawdz_marke_wartosc(mapa.get("marka"))
}

fn czy_blad_sqlite_bladu(e: &Blad) -> bool {
    match e {
        Blad::Komunikat { rodzaj, .. } => czy_blad_sqlite(*rodzaj),
        _ => false,
    }
}

/// Wywołanie operacji modułu. `op` to nazwa metody lub funkcji z `wiedza/wiedza.py`
/// (dla `KlientWektorow` z prefiksem `klient.`), `args` to obiekt nazwanych parametrów.
pub fn wywolaj(
    op: &str,
    args: &Value,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let mapa = mapa_argumentow(args)?;
    if let Some(metoda) = op.strip_prefix("klient.") {
        return klient_wywolaj(metoda, mapa);
    }
    match op {
        "otworz" => {
            let sk_val = mapa
                .get("sk")
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: sk"))?;
            let sk = skarbiec_z_wartosci(sk_val)?;
            let ix = Indeks::nowy(sk)?;
            let id = nowy_id();
            INDEKSY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(Mutex::new(ix)));
            Ok(Value::from(id))
        }
        "zamknij" => {
            let id = ix_id(mapa)?;
            let arc = INDEKSY
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&id);
            if let Some(arc) = arc {
                let mut ix = arc.lock().unwrap_or_else(|e| e.into_inner());
                ix.zamknij();
            }
            Ok(Value::Null)
        }
        "silnik" => z_indeksem(mapa, |ix| Ok(Value::String(ix.silnik.clone()))),
        "sk" => z_indeksem(mapa, |ix| Ok(sk_do_value(&ix.sk))),
        "odswiez" => z_indeksem(mapa, |ix| {
            let pelny = bool_arg(mapa, "pelny", false);
            let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
            ix.odswiez(pelny, &mut ostrzezenia)
        }),
        "odswiez_przed_tura" => z_indeksem(mapa, |ix| {
            Ok(szukanie::odswiez_przed_tura(ix)?.unwrap_or(Value::Null))
        }),
        "porzadkuj_fts" => z_indeksem(mapa, |ix| match ix.porzadkuj_fts() {
            Ok(()) => Ok(Value::Bool(true)),
            Err(e) if czy_blad_sqlite_bladu(&e) => {
                eprintln!(
                    "wiedza: porządki indeksu FTS5 nieudane: {}: {}",
                    nazwa_wyjatku_rdzenia(&e),
                    e
                );
                Ok(Value::Bool(false))
            }
            Err(e) => Err(e),
        }),
        "slowa" => {
            let q = tekst_wymagany(mapa, "q")?;
            Ok(Value::Array(
                szukanie::slowa(q)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "zapytanie" => {
            let Some(q) = mapa.get("q") else {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: q"));
            };
            match q {
                Value::String(s) => Ok(Value::String(szukanie::zapytanie(s))),
                Value::Array(lista) => {
                    let mut slowa = Vec::with_capacity(lista.len());
                    for v in lista {
                        match v {
                            Value::String(s) => slowa.push(s.clone()),
                            inne => {
                                return Err(Blad::komunikat(
                                    Rodzaj::ZlyTyp,
                                    format!(
                                        "argument q musi być listą tekstów, jest element {}",
                                        typ_pythona(inne)
                                    ),
                                ));
                            }
                        }
                    }
                    Ok(Value::String(szukanie::zapytanie_ze_slow(&slowa)))
                }
                inne => Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "argument q musi być tekstem albo listą, jest {}",
                        typ_pythona(inne)
                    ),
                )),
            }
        }
        "slowa_informacyjne" => z_indeksem(mapa, |ix| {
            let q = tekst_wymagany(mapa, "q")?;
            let n = usize::try_from(liczba_i64_arg(mapa, "n", MAX_SLOW_ZAPYTANIA as i64)?.max(0))
                .unwrap_or(usize::MAX);
            let lista = szukanie::slowa_informacyjne(ix, q, n)?;
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }),
        "rozszerz" => z_indeksem(mapa, |ix| {
            let q = tekst_wymagany(mapa, "q")?;
            let zakres = lista_tekstow_arg(mapa, "zakres")?;
            Ok(Value::String(szukanie::rozszerz(ix, q, &zakres)?))
        }),
        "szukaj_wektorami" => z_indeksem(mapa, |ix| szukaj_wektorami_op(mapa, ix, hermes)),
        "szukaj" => z_indeksem(mapa, |ix| szukaj_op(mapa, ix, hermes)),
        "terminy_notatek" => z_indeksem(mapa, |ix| {
            let Some(Value::Array(wyniki)) = mapa.get("wyniki") else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "argument wyniki musi być listą",
                ));
            };
            let wynik = szukanie::terminy_notatek(ix, wyniki)?;
            Ok(Value::Object(wynik))
        }),
        "odswiez_wektory" => z_indeksem(mapa, |ix| odswiez_wektory_op(mapa, ix, hermes)),
        "notatki" => z_indeksem(mapa, |ix| wiersze_notatek(ix)),
        "linki" => z_indeksem(mapa, |ix| wiersze_linkow(ix)),
        "graf" => z_indeksem(mapa, |ix| {
            crate::panel::panel(ix, None, "graph", &Value::Null, hermes)
        }),
        "notatki_przypomnienia" => {
            z_indeksem(mapa, |ix| notatki_przypomnienia_op(mapa, ix, hermes))
        }
        "ocena" => z_indeksem(mapa, |ix| ocena_op(mapa, ix, hermes)),
        "trafia" => {
            let sciezka = tekst_wymagany(mapa, "sciezka")?;
            let wzor = lista_tekstow_wymagana(mapa, "wzor")?;
            Ok(Value::Bool(szukanie::trafia(sciezka, &wzor)))
        }
        "zdania_zapytania" => {
            let q = tekst_wymagany(mapa, "q")?;
            Ok(Value::Array(
                szukanie::zdania_zapytania(q)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "tekst_wektora" => tekst_wektora_op(mapa),
        "wektor_do_bajtow" => wektor_do_bajtow_op(mapa),
        "wektor_z_bajtow" => wektor_z_bajtow_op(mapa),
        "najblizsze_wektory" => najblizsze_wektory_op(mapa),
        "slowa_lista" | "_slowa_lista" => {
            let s = tekst_wymagany(mapa, "s")?;
            Ok(Value::Array(
                szukanie::slowa_lista(s)
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ))
        }
        "ma_fraze" | "_ma_fraze" => {
            let slowa = lista_tekstow_wymagana(mapa, "slowa")?;
            let fraza = lista_tekstow_wymagana(mapa, "fraza")?;
            Ok(Value::Bool(szukanie::ma_fraze(&slowa, &fraza)))
        }
        "slowa_ascii" | "_slowa_ascii" => {
            let s = tekst_wymagany(mapa, "s")?;
            let mut lista: Vec<String> = szukanie::slowa_ascii(s).into_iter().collect();
            lista.sort();
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }
        "hub_agenta_nazwany" => {
            let sciezka = tekst_wymagany(mapa, "sciezka")?;
            let slowa: HashSet<String> = lista_tekstow_wymagana(mapa, "slowa_pytania")?
                .into_iter()
                .collect();
            Ok(Value::Bool(szukanie::hub_agenta_nazwany(sciezka, &slowa)))
        }
        "tozsamosc_w_prompcie" => {
            let sciezka = tekst_wymagany(mapa, "sciezka")?;
            let agent = tekst_wymagany(mapa, "agent")?;
            Ok(Value::Bool(szukanie::tozsamosc_w_prompcie(
                sciezka, agent,
            )))
        }
        "tozsamosc_obca" => {
            let sciezka = tekst_wymagany(mapa, "sciezka")?;
            let agent = tekst_wymagany(mapa, "agent")?;
            let slowa: HashSet<String> = lista_tekstow_wymagana(mapa, "slowa_pytania")?
                .into_iter()
                .collect();
            Ok(Value::Bool(szukanie::tozsamosc_obca(
                sciezka, agent, &slowa,
            )))
        }
        "ustaw_przypomnienia" | "_ustaw_przypomnienia" => z_indeksem(mapa, |ix| {
            let q = tekst_wymagany(mapa, "q")?;
            let Some(Value::Array(wyniki_val)) = mapa.get("wyniki") else {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "argument wyniki musi być listą",
                ));
            };
            let mut wyniki = wyniki_val.clone();
            szukanie::ustaw_przypomnienia(ix, q, &mut wyniki)?;
            Ok(Value::Array(wyniki))
        }),
        "ze_streszczeniem" | "_ze_streszczeniem" => {
            let sk = skarbiec_z_args(mapa)?;
            let rel = tekst_wymagany(mapa, "rel")?;
            Ok(Value::Bool(szukanie::ze_streszczeniem(&sk, rel)?))
        }
        "aliasy_notatki" => aliasy_notatki_op(mapa),
        "sprawdz_marke" => Ok(Value::String(poczytaj_marke(mapa)?)),
        "zakres_marki" => {
            let marka = poczytaj_marke(mapa)?;
            let agent = tekst_opcjonalny(mapa, "agent")?.unwrap_or_default();
            let orzeczenia = tekst_opcjonalny(mapa, "orzeczenia")?.unwrap_or_default();
            let lista = szukanie::zakres_marki(&marka, &agent, &orzeczenia)?;
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }
        "marki_z_orzeczeniami" => {
            let sk = skarbiec_z_args(mapa)?;
            let lista = szukanie::marki_z_orzeczeniami(&sk);
            Ok(Value::Array(lista.into_iter().map(Value::String).collect()))
        }
        "w_zakresie" => {
            let rel = tekst_wymagany(mapa, "rel")?;
            let zakres = lista_tekstow_wymagana(mapa, "zakres")?;
            Ok(Value::Bool(szukanie::w_zakresie(rel, &zakres)))
        }
        "folder_w_zakresie" => {
            let folder = tekst_wymagany(mapa, "folder")?;
            let zakres = lista_tekstow_wymagana(mapa, "zakres")?;
            Ok(Value::Bool(szukanie::folder_w_zakresie(folder, &zakres)))
        }
        "status" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            let mut ostrzezenia = |tekst: &str| eprintln!("{tekst}");
            indeks::status(&sk, ix, &mut ostrzezenia)
        }),
        "lint" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            lint::lint(&sk, ix)
        }),
        "zbuduj_index" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            Ok(Value::from(indeks::zbuduj_index(&sk, ix)?))
        }),
        "odswiez_listy_hubow" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            Ok(Value::from(indeks::odswiez_listy_hubow(&sk, ix)?))
        }),
        "pokrycie_wektorow" => {
            let id = if mapa.contains_key("ix") {
                ix_id(mapa)?
            } else if let Some(db) = mapa.get("db") {
                match db {
                    Value::Number(_) => wartosc_u64(db, "db")?,
                    Value::Object(m) => match m.get("ix").or_else(|| m.get("id")) {
                        Some(v) => wartosc_u64(v, "db.ix")?,
                        None => {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                "argument db musi mieć ix",
                            ));
                        }
                    },
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("argument db ma zły typ: {}", typ_pythona(inne)),
                        ));
                    }
                }
            } else {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: ix"));
            };
            let model = tekst_wymagany(mapa, "model")?;
            let arc = z_indeks_arc(id)?;
            let ix = arc.lock().unwrap_or_else(|e| e.into_inner());
            let (aktualne, razem) = pokrycie_wektorow_db(&*ix, model)?;
            Ok(Value::Array(vec![
                Value::from(aktualne),
                Value::from(razem),
            ]))
        }
        "opis_wektorow" => {
            let Some(w) = mapa.get("w") else {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "brak argumentu: w"));
            };
            if !w.is_object() {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("argument w musi być obiektem, jest {}", typ_pythona(w)),
                ));
            }
            Ok(Value::String(indeks::opis_wektorow(w)))
        }
        "stan_kluczy" => z_indeksem(mapa, |ix| stan_kluczy_op(ix)),
        "stan_wektorow" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            stan_wektorow_op(ix, &sk)
        }),
        "stale" => stale_op(mapa),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: {op}"),
        )),
    }
}
