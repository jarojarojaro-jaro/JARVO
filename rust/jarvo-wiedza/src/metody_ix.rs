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
//! Sztuczny klient jest lokalnym [`Osadzacz`] z callbackiem `hermes`; nie tworzy serwera ani
//! katalogu stanu.
//!
//! Baza `wiedza.db` jest otwierana wyłącznie przez `jarvo_skarbiec::indeks::Indeks` (rusqlite);
//! moduł nie wykonuje SQL przekazanego z zewnątrz i nie otwiera baz Hermesa.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use rusqlite::types::ValueRef;
use serde_json::{Map, Value, json};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{float_json, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::sqlite::czy_blad_sqlite;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;

use jarvo_skarbiec::indeks::{self, Indeks};
use jarvo_skarbiec::lint;
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM, BEZ_KLUCZY, INDEKS_SWIEZY_S, KSIEGA, LUSTRO_REPO, MAX_ALIASOW, MAX_PYTAN_KLUCZY,
    MAX_SLOW_KLUCZY, MAX_STRESZCZENIA_HUBA, MAX_ZNAKOW_PYTANIA, MAX_ZNAKOW_SLOWA, MAX_ZNAKOW_WEKTORA,
    Notatka, PLIK_KLUCZY, POZA_WYSZUKIWANIEM, PROFIL_TOZSAMOSCI, SUROWE, Skarbiec, TOZSAMOSC,
    WEKTORY_CZAS_ZAPISU_S, WEKTORY_PACZKA, WERSJA_INDEKSU, aliasy_notatki,
};
use jarvo_skarbiec::wektory::{dekoduj_base64, KlientWektorow, Osadzacz};

use crate::szukanie::{self, MAX_SLOW_ZAPYTANIA, SILNIK, SILNIKI, Szukanie};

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
        Value::String(s) => dekoduj_base64(s)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "zły zapis base64 bajtów")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("bajty muszą być listą liczb albo base64, jest {}", typ_pythona(inne)),
        )),
    }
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

fn model_hermesa(hermes: &crate::Hermes<'_>) -> Result<String, Blad> {
    match hermes("wektory_model", json!([]))? {
        Value::Null => Ok(String::new()),
        Value::String(s) => Ok(s),
        inne => Ok(tekst_pythona(&inne)),
    }
}

struct KlientHermes<'a, 'h>
where
    'h: 'a,
{
    model: String,
    ma_najblizsze: bool,
    stan: Option<PathBuf>,
    hermes: &'a crate::Hermes<'h>,
}

impl<'a, 'h> std::fmt::Debug for KlientHermes<'a, 'h>
where
    'h: 'a,
{
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("KlientHermes")
            .field("model", &self.model)
            .field("ma_najblizsze", &self.ma_najblizsze)
            .field("stan", &self.stan)
            .finish()
    }
}

fn klient_hermes<'a, 'h>(
    model: &Option<String>,
    ma_najblizsze: bool,
    stan: &Option<String>,
    hermes: &'a crate::Hermes<'h>,
) -> Result<KlientHermes<'a, 'h>, Blad>
where
    'h: 'a,
{
    let model = match model {
        Some(m) => m.clone(),
        None => model_hermesa(hermes)?,
    };
    Ok(KlientHermes {
        model,
        ma_najblizsze,
        stan: stan.as_deref().map(PathBuf::from),
        hermes,
    })
}

impl<'a, 'h> Osadzacz for KlientHermes<'a, 'h>
where
    'h: 'a,
{
    fn model(&self) -> String {
        self.model.clone()
    }

    fn osadz(&self, teksty: &[String], czas_s: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad> {
        let w = (self.hermes)("wektory_osadz", json!([teksty, czas_s]))?;
        match w {
            Value::Null => Ok(None),
            Value::Array(lista) => {
                if lista.is_empty() {
                    return Ok(None);
                }
                Ok(parsuj_wektory(&lista))
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("wektory_osadz zwróciło {}", typ_pythona(&inne)),
            )),
        }
    }

    fn ma_najblizsze(&self) -> bool {
        self.ma_najblizsze
    }

    fn stan(&self) -> Option<&Path> {
        self.stan.as_deref()
    }

    fn najblizsze(
        &self,
        teksty: &[String],
        n: usize,
        zakres: &[String],
        czas_s: Option<f64>,
    ) -> Result<Option<Vec<(String, f64)>>, Blad> {
        let w = (self.hermes)("wektory_najblizsze", json!([teksty, n, zakres, czas_s]))?;
        match w {
            Value::Null => Ok(None),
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
                    out.push((s, x));
                }
                Ok(Some(out))
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("wektory_najblizsze zwróciło {}", typ_pythona(&inne)),
            )),
        }
    }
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
            let osadzacz: &dyn Osadzacz = &*klient;
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            let osadzacz: &dyn Osadzacz = &klient;
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
            )
        }
        RodzajWektorow::Hermes {
            model,
            ma_najblizsze,
            stan,
        } => {
            let klient = klient_hermes(model, *ma_najblizsze, stan, hermes)?;
            let osadzacz: &dyn Osadzacz = &klient;
            szukaj_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    folder.as_deref(),
                    agent.as_deref(),
                    zrodla,
                    &zakres,
                    Some(osadzacz),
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
            let osadzacz: &dyn Osadzacz = &*klient;
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            let osadzacz: &dyn Osadzacz = &klient;
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Hermes {
            model,
            ma_najblizsze,
            stan,
        } => {
            let klient = klient_hermes(model, *ma_najblizsze, stan, hermes)?;
            let osadzacz: &dyn Osadzacz = &klient;
            notatki_przypomnienia_wynik(
                ix,
                q,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
    }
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
        return Err(szukanie::blad_zestawu());
    };
    let Value::Array(zestaw) = zestaw_val else {
        return Err(szukanie::blad_zestawu());
    };
    szukanie::sprawdz_zestaw(zestaw)?;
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
            let osadzacz: &dyn Osadzacz = &*klient;
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            let osadzacz: &dyn Osadzacz = &klient;
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
                    silnik.as_deref()
                ),
                &pomin,
            )
        }
        RodzajWektorow::Hermes {
            model,
            ma_najblizsze,
            stan,
        } => {
            let klient = klient_hermes(model, *ma_najblizsze, stan, hermes)?;
            let osadzacz: &dyn Osadzacz = &klient;
            ocena_wynik(
                ix,
                zestaw,
                szukanie_opcje!(
                    limit,
                    None,
                    None,
                    false,
                    &zakres,
                    Some(osadzacz),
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
    let wynik = match &rodzaj {
        RodzajWektorow::Brak => None,
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            let osadzacz: &dyn Osadzacz = &*klient;
            szukanie::szukaj_wektorami(ix, osadzacz, q, n, &zakres)?
        }
        RodzajWektorow::Nowy { stan, czas_s } => {
            let klient = KlientWektorow::nowy(stan, *czas_s);
            let osadzacz: &dyn Osadzacz = &klient;
            szukanie::szukaj_wektorami(ix, osadzacz, q, n, &zakres)?
        }
        RodzajWektorow::Hermes {
            model,
            ma_najblizsze,
            stan,
        } => {
            let klient = klient_hermes(model, *ma_najblizsze, stan, hermes)?;
            let osadzacz: &dyn Osadzacz = &klient;
            szukanie::szukaj_wektorami(ix, osadzacz, q, n, &zakres)?
        }
    };
    Ok(pary_do_value(wynik))
}

fn brak_wektorow() -> Value {
    json!({
        "model": "",
        "nowe": 0,
        "usuniete": 0,
        "wektorow": 0,
        "notatek": 0,
        "przerwane": true
    })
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
        RodzajWektorow::Brak => Ok(brak_wektorow()),
        RodzajWektorow::Id(id) => {
            let arc = z_klient_arc(*id)?;
            let klient = arc.lock().unwrap_or_else(|e| e.into_inner());
            let osadzacz: &dyn Osadzacz = &*klient;
            ix.odswiez_wektory(osadzacz, czas_s, przerwa_s)
        }
        RodzajWektorow::Nowy { stan, czas_s: c } => {
            let klient = KlientWektorow::nowy(stan, *c);
            let osadzacz: &dyn Osadzacz = &klient;
            ix.odswiez_wektory(osadzacz, czas_s, przerwa_s)
        }
        RodzajWektorow::Hermes {
            model,
            ma_najblizsze,
            stan,
        } => {
            let klient = klient_hermes(model, *ma_najblizsze, stan, hermes)?;
            if klient.model().is_empty() {
                return Ok(brak_wektorow());
            }
            let osadzacz: &dyn Osadzacz = &klient;
            ix.odswiez_wektory(osadzacz, czas_s, przerwa_s)
        }
    }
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
            let (aktualne, razem) = indeks::pokrycie_wektorow(ix.baza()?, model)?;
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
        "stan_kluczy" => z_indeksem(mapa, |ix| indeks::stan_kluczy(ix.baza()?)),
        "stan_wektorow" => z_indeksem(mapa, |ix| {
            let sk = skarbiec_dla(mapa, ix)?;
            indeks::stan_wektorow(&sk, ix.baza()?)
        }),
        "stale" => stale_op(mapa),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: {op}"),
        )),
    }
}
