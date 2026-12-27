//! Oś czasu wątku (docs/HQ.md „Rozmowy”): wpisy panelu i wiersze sesji Hermesa lub omp.
//! Logika `hq/plugin/scalanie.py` bez Pythona; wartości JSON trzymają kolejność kluczy (`serde_json` preserve_order).

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
pub(crate) use jarvo_fundament::wspolne::pole;
use std::borrow::{Borrow, Cow};
use std::collections::{HashMap, HashSet, VecDeque};
use std::fmt::Write as _;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard, TryLockError};
use std::time::Duration;

use chrono::{DateTime, Local, LocalResult, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use sha2::{Digest, Sha256};

use crate::hq_pamiec::{Blok, PamiecBajtow, koniec_pakowania, rozmiar};

/// Największy limit pozycji strony osi.
pub const LIMIT_MAKS: i64 = 200;
/// Ile znaków wyniku narzędzia pokazuje podgląd kroku.
pub(crate) const PODGLAD_KROKU: usize = 300;
/// Ile znaków wyniku narzędzia idzie do redakcji.
pub(crate) const PRZED_PODGLADEM: usize = 4096;
/// Najwięcej gotowych podglądów w pamięci procesu.
pub(crate) const PODGLADY_MAKS: usize = 8192;
/// Ile znaków intencji kroku sesji omp pokazuje podgląd.
pub(crate) const INTENCJA_KROKU: usize = 140;
/// Najwięcej gotowych intencji w pamięci procesu.
pub(crate) const INTENCJE_MAKS: usize = 8192;
/// Okno czasu między wysłaniem prośby a jej kopią w sesji.
pub(crate) const OKNO_SHA: f64 = 2.0;
/// Ile znaków najwyżej idzie do redakcji w widoku kroku.
pub(crate) const PRZED_REDAKCJA: usize = 262_144;
/// Znacznik ukrytej treści pliku z poświadczeniami.
pub(crate) const UKRYTE_POSWIADCZENIA: &str = "[ukryte: plik z poświadczeniami]";
/// Ile bajtów osi sesji omp trzyma proces (każda najwyżej 200 wpisów).
pub(crate) const PAMIEC_OSI_OMP: usize = 6 << 20;
/// Ile bajtów pozycji członków trzyma proces.
pub(crate) const PAMIEC_CZLONKOW: usize = 16 << 20;
/// Rodzaje dostaw tła.
pub(crate) const DOSTAWY: [&str; 2] = ["async_delegation_complete", "process_complete"];
/// Polskie opisy rodzajów systemowych.
pub(crate) const SYSTEMOWE: [(&str, &str); 5] = [
    ("auto_continue", "Automatyczna kontynuacja"),
    ("model_switch", "Zmiana modelu"),
    ("personality_switch", "Zmiana osobowości"),
    ("skill_invocation", "Użyto umiejętności"),
    ("internal_notification", "Komunikat systemowy"),
];
/// Ukryte argumenty kroku w widoku.
pub(crate) const UKRYTE_ARGUMENTY: [&str; 3] = ["i", "intent", "_i"];
/// Stany przebiegu, które trzymają turę w toku.
pub(crate) const AKTYWNE_STANY: [&str; 8] = [
    "kolejka",
    "wysylanie",
    "przyjety",
    "pracuje",
    "czeka_na_ture",
    "czeka_na_zgode",
    "zatrzymywanie",
    "dopisany",
];
/// Limit widoku kroku: (linie, bajty).
pub(crate) type LimityWidoku = (i64, i64);
/// Limity widoku kroku: (linie, bajty) dla zwykłego widoku i po „Pokaż więcej”.
pub(crate) const WIDOK_KROKU: [(&str, LimityWidoku, LimityWidoku); 4] = [
    ("wynik", (60, 4096), (2000, 65536)),
    ("pole", (60, 4096), (1000, 32768)),
    ("mysl", (40, 4096), (1000, 32768)),
    ("zmiana", (80, 6144), (2000, 65536)),
];

/// Pusty obiekt JSON.
pub(crate) fn pusty() -> Value {
    Value::Object(Map::new())
}

/// Wstawia pole do obiektu (istniejący klucz zostaje na miejscu).
pub(crate) fn ustaw(v: &mut Value, klucz: &str, wartosc: Value) {
    if let Value::Object(m) = v {
        m.insert(klucz.to_owned(), wartosc);
    }
}

/// Liczba zmiennoprzecinkowa z wartości JSON.
pub(crate) fn jako_f64(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem")),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby")),
    }
}

fn float_lub(v: Option<&Value>, domyslna: f64) -> Result<f64, Blad> {
    match v {
        Some(x) if prawdziwa(x) => jako_f64(x),
        _ => Ok(domyslna),
    }
}

/// Liczba całkowita z wartości JSON.
pub(crate) fn jako_i64(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "oczekiwano liczby całkowitej")),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano liczby całkowitej")),
    }
}

fn int_lub_zero(v: Option<&Value>) -> Result<i64, Blad> {
    match v {
        Some(x) if prawdziwa(x) => jako_i64(x),
        _ => Ok(0),
    }
}

fn tablica(v: Option<&Value>) -> &[Value] {
    match v {
        Some(Value::Array(a)) => a,
        _ => &[],
    }
}

fn wartosc_z_par(pary: Vec<(&str, Value)>) -> Value {
    let mut m = Map::with_capacity(pary.len());
    for (k, v) in pary {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn systemowy(rodzaj: &Value) -> Value {
    if let Value::String(s) = rodzaj {
        for (k, v) in SYSTEMOWE {
            if k == s {
                return Value::String(v.to_owned());
            }
        }
    }
    Value::String("Komunikat systemowy".to_owned())
}

/// Wartość pozycji osi z kolejnością kluczy jak `_pozycja` w Pythonie. Kopia dzieli pola, zmiana je rozdziela.
#[derive(Debug, Clone)]
pub(crate) struct Pozycja {
    pola: Arc<Map<String, Value>>,
    pliki_krotka: bool,
}

impl Pozycja {
    pub(crate) fn nowa() -> Self {
        let mut p = Map::with_capacity(16);
        p.insert("id".to_owned(), Value::String(String::new()));
        p.insert("rodzaj".to_owned(), Value::String(String::new()));
        p.insert("kanal".to_owned(), Value::Null);
        p.insert("ts".to_owned(), Value::from(0.0));
        p.insert("agent".to_owned(), Value::Null);
        p.insert("tryb".to_owned(), Value::Null);
        p.insert("tekst".to_owned(), Value::String(String::new()));
        p.insert("kroki".to_owned(), Value::Array(Vec::new()));
        p.insert("pliki".to_owned(), Value::Array(Vec::new()));
        p.insert("przebieg_id".to_owned(), Value::Null);
        p.insert("w_toku".to_owned(), Value::Bool(false));
        Pozycja {
            pola: Arc::new(p),
            pliki_krotka: false,
        }
    }

    pub(crate) fn z_polami(pola: Vec<(String, Value)>, pliki_krotka: bool) -> Self {
        let mut p = Pozycja::nowa();
        p.pliki_krotka = pliki_krotka;
        let wspolne = Arc::make_mut(&mut p.pola);
        for (k, v) in pola {
            wspolne.insert(k, v);
        }
        p
    }

    pub(crate) fn z_mapy(pola: Map<String, Value>, pliki_krotka: bool) -> Self {
        Pozycja {
            pola: Arc::new(pola),
            pliki_krotka,
        }
    }

    pub(crate) fn pola(&self) -> &Map<String, Value> {
        &self.pola
    }

    #[cfg(test)]
    pub(crate) fn do_value(&self) -> Value {
        Value::Object(self.pola.as_ref().clone())
    }

    pub(crate) fn pole(&self, klucz: &str) -> Option<&Value> {
        self.pola.get(klucz)
    }

    pub(crate) fn pole_mut(&mut self, klucz: &str) -> Option<&mut Value> {
        Arc::make_mut(&mut self.pola).get_mut(klucz)
    }

    pub(crate) fn ustaw(&mut self, klucz: &str, wartosc: Value) {
        Arc::make_mut(&mut self.pola).insert(klucz.to_owned(), wartosc);
    }

    pub(crate) fn pliki_krotka(&self) -> bool {
        self.pliki_krotka
    }

    #[cfg(test)]
    pub(crate) fn ustaw_pliki(&mut self, wartosc: Value, krotka: bool) {
        Arc::make_mut(&mut self.pola).insert("pliki".to_owned(), wartosc);
        self.pliki_krotka = krotka;
    }
}

/// Pozycja z pól w kolejności jak `_pozycja(**pola)`.
pub(crate) fn pozycja(pola: Vec<(String, Value)>) -> Pozycja {
    Pozycja::z_polami(pola, false)
}

/// Wynik `_pliki`: karty plików albo odłożone ścieżki (krotka).
#[derive(Debug, Clone)]
pub(crate) enum Pliki {
    Lista(Vec<Value>),
    Krotka(Vec<String>),
}

impl Pliki {
    pub(crate) fn do_wartosci(self) -> (Value, bool) {
        match self {
            Pliki::Lista(items) => (Value::Array(items), false),
            Pliki::Krotka(items) => (Value::Array(items.into_iter().map(Value::String).collect()), true),
        }
    }
}

/// Sposób sprawdzania plików w pozycji.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PlikArg {
    Brak,
    Odlozone,
    Funkcja,
}

/// Błąd czytnika sesji: ValueError (pominięty) albo RuntimeError/sqlite3.Error (członek niedostępny).
#[derive(Debug)]
pub enum BladCzytnika<E> {
    Wartosc,
    Runtime(String),
    Inny(E),
}

/// Początek linii, którą panel dokleja do dopisku (`czytnik::z_przypomnieniem`); dalej stoi numer przebiegu dopisku.
pub const ZNAK_DOPISKU: &str = "[Panel: dopisek w trakcie pracy";
/// Treść dopisku bez linii, które dokleja panel: to polecenie programu dla agenta, nie słowa właściciela.
pub fn bez_dopisku(tekst: &str) -> String {
    let mut out = tekst.to_owned();
    while let Some(od) = out.find(ZNAK_DOPISKU) {
        let koniec = out[od..].find('\n').map_or(out.len(), |n| od + n);
        let poczatek = out[..od].trim_end_matches('\n').len();
        out.replace_range(poczatek..koniec, "");
    }
    out
}

/// Ile wierszy trzyma jedna paczka historii.
const PACZKA_WIERSZY: usize = 64;

#[derive(Debug, PartialEq, Eq)]
struct Paczka {
    json: Blok,
    konce: Box<[u32]>,
    /// Posortowane skróty id wywołań narzędzi z tych wierszy: krok szuka swoich bez rozpakowania historii.
    wywolania: Box<[u32]>,
}

#[derive(Debug, PartialEq, Eq)]
struct Swiezy {
    json: Box<[u8]>,
    wywolania: Box<[u32]>,
}

/// Wiersze sesji w pamięci jako zwarty JSON: starsze w spakowanych paczkach, ostatnie osobno. Długa rozmowa ma ich
/// dziesiątki tysięcy, a do osi po kroku agenta potrzebny jest sam ogon.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Wiersze {
    paczki: Vec<Arc<Paczka>>,
    ogon: Vec<Arc<Swiezy>>,
    bajty: usize,
}

fn skrot_wywolania(id: &str) -> u32 {
    let mut h = DefaultHasher::new();
    id.hash(&mut h);
    h.finish() as u32
}

fn wywolania_wiersza(w: &Value) -> Box<[u32]> {
    let wlasne = pole(w, "tool_call_id").into_iter();
    let zlecone = tablica(pole(w, "tool_calls")).iter().filter_map(|t| pole(t, "id"));
    wlasne
        .chain(zlecone)
        .filter(|id| prawdziwa(id))
        .map(|id| skrot_wywolania(&tekst_pythona(id)))
        .collect()
}

impl Wiersze {
    pub fn dopisz<'a>(&mut self, nowe: impl IntoIterator<Item = &'a Value>) {
        for w in nowe {
            let json = serde_json::to_vec(w).expect("wartość JSON zawsze się zapisuje");
            self.bajty += json.len();
            self.ogon.push(Arc::new(Swiezy {
                json: json.into(),
                wywolania: wywolania_wiersza(w),
            }));
            if self.ogon.len() == 2 * PACZKA_WIERSZY {
                self.spakuj_starsze();
            }
        }
        koniec_pakowania();
    }

    fn spakuj_starsze(&mut self) {
        let mut json = Vec::with_capacity(self.ogon[..PACZKA_WIERSZY].iter().map(|w| w.json.len()).sum());
        let mut konce = Vec::with_capacity(PACZKA_WIERSZY);
        let mut wywolania = Vec::new();
        for w in self.ogon.drain(..PACZKA_WIERSZY) {
            json.extend_from_slice(&w.json);
            konce.push(json.len() as u32);
            wywolania.extend_from_slice(&w.wywolania);
        }
        wywolania.sort_unstable();
        wywolania.dedup();
        let blok = Blok::spakowany(&json);
        self.bajty = self.bajty - json.len() + blok.bajty();
        self.paczki.push(Arc::new(Paczka {
            json: blok,
            konce: konce.into(),
            wywolania: wywolania.into(),
        }));
    }

    /// Pamięć zajęta przez treść wierszy.
    pub fn bajty(&self) -> usize {
        self.bajty
    }

    pub fn len(&self) -> usize {
        self.paczki.len() * PACZKA_WIERSZY + self.ogon.len()
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    /// Wiersze od numeru `od`.
    pub(crate) fn od(&self, od: usize) -> impl Iterator<Item = Value> {
        let (paczka, w_paczce) = (od / PACZKA_WIERSZY, od % PACZKA_WIERSZY);
        let z_paczek = self.paczki.iter().skip(paczka).enumerate().flat_map(move |(i, p)| {
            let json = p.json.rozpakuj();
            (if i == 0 { w_paczce } else { 0 }..PACZKA_WIERSZY).map(move |n| z_jsona(p.wiersz(json.as_deref(), n)))
        });
        let w_ogonie = od.saturating_sub(self.paczki.len() * PACZKA_WIERSZY);
        z_paczek.chain(self.ogon.iter().skip(w_ogonie).map(|w| z_jsona(&w.json)))
    }

    /// Wiersze zlecenia i wyniku wywołania narzędzia o tym id, w kolejności sesji.
    pub fn z_wywolaniem(&self, id: &str) -> impl Iterator<Item = Value> {
        let skrot = skrot_wywolania(id);
        let ma = move |w: &Value| wywolania_wiersza(w).contains(&skrot);
        let z_paczek = self
            .paczki
            .iter()
            .filter(move |p| p.wywolania.binary_search(&skrot).is_ok())
            .flat_map(|p| {
                let json = p.json.rozpakuj();
                (0..PACZKA_WIERSZY).map(move |n| z_jsona(p.wiersz(json.as_deref(), n)))
            })
            .filter(ma);
        let z_ogona = self.ogon.iter().filter(move |w| w.wywolania.contains(&skrot));
        z_paczek.chain(z_ogona.map(|w| z_jsona(&w.json)))
    }
}

impl Paczka {
    fn wiersz<'a>(&'a self, rozpakowane: Option<&'a [u8]>, n: usize) -> &'a [u8] {
        let json = rozpakowane.or(self.json.wprost()).unwrap_or_default();
        let poczatek = if n == 0 { 0 } else { self.konce[n - 1] };
        &json[poczatek as usize..self.konce[n] as usize]
    }
}

fn z_jsona(json: &[u8]) -> Value {
    serde_json::from_slice(json).expect("własny zapis JSON")
}

/// Gotowa pozycja osi w pamięci: czas i numer do układania, a reszta jako zwarty JSON rozpakowywany dla strony.
#[derive(Debug, Clone)]
pub struct Zwarta {
    ts: Option<f64>,
    nr: Option<i64>,
    pliki_krotka: bool,
    /// Zapis partii sąsiednich pozycji i miejsce tej jednej: tysiące małych bloków dzieliłyby strony pamięci
    /// z danymi roboczymi odczytu i nie wracałyby do systemu.
    partia: Arc<Blok>,
    zakres: Range<u32>,
}

/// Ile bajtów JSON-a trzyma jedna partia pozycji; strona osi rozpakowuje kilka.
const PARTIA_BAJTOW: usize = 64 * 1024;

/// Ostatnio rozpakowane partie: sąsiednie pozycje strony leżą w tych samych.
#[derive(Debug, Default)]
pub(crate) struct Rozpakowane(Vec<(Arc<Blok>, Vec<u8>)>);

impl Rozpakowane {
    fn partia<'a>(&'a mut self, blok: &'a Arc<Blok>) -> &'a [u8] {
        if let Some(wprost) = blok.wprost() {
            return wprost;
        }
        let i = match self.0.iter().position(|(b, _)| Arc::ptr_eq(b, blok)) {
            Some(i) => i,
            None => {
                if self.0.len() == 4 {
                    self.0.remove(0);
                }
                self.0.push((blok.clone(), blok.rozpakuj().unwrap_or_default()));
                self.0.len() - 1
            }
        };
        &self.0[i].1
    }
}

impl Zwarta {
    pub(crate) fn rozpakuj(&self, partie: &mut Rozpakowane) -> Pozycja {
        let json = &partie.partia(&self.partia)[self.zakres.start as usize..self.zakres.end as usize];
        Pozycja::z_mapy(
            serde_json::from_slice(json).expect("własny zapis JSON"),
            self.pliki_krotka,
        )
    }

    fn numer(&self) -> Result<i64, Blad> {
        self.nr.ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "_i"))
    }
}

/// Pozycje w zwartych partiach; `pakuj` zmienia bajty na partię w pamięci (pozycje do pamięci podręcznej pakują się,
/// a te na jedną odpowiedź nie).
fn zwarte(pozycje: &[Pozycja], pakuj: fn(&[u8]) -> Blok) -> Vec<Zwarta> {
    let mut out = Vec::with_capacity(pozycje.len());
    let mut json = Vec::new();
    let mut zakresy: Vec<Range<u32>> = Vec::new();
    let mut reszta = pozycje;
    for (i, p) in pozycje.iter().enumerate() {
        let poczatek = json.len() as u32;
        serde_json::to_writer(&mut json, p.pola()).expect("wartość JSON zawsze się zapisuje");
        zakresy.push(poczatek..json.len() as u32);
        if json.len() < PARTIA_BAJTOW && i + 1 < pozycje.len() {
            continue;
        }
        let partia = Arc::new(pakuj(&json));
        let (te, dalsze) = reszta.split_at(zakresy.len());
        out.extend(te.iter().zip(zakresy.drain(..)).map(|(p, zakres)| Zwarta {
            ts: p.pole("ts").and_then(Value::as_f64),
            nr: p.pole("_i").and_then(|v| jako_i64(v).ok()),
            pliki_krotka: p.pliki_krotka,
            partia: partia.clone(),
            zakres,
        }));
        reszta = dalsze;
        json.clear();
    }
    koniec_pakowania();
    out
}

/// Pamięć zajęta przez pozycje: każda partia raz.
fn bajty_zwartych(pozycje: &[Zwarta]) -> usize {
    let partie = pozycje.chunk_by(|a, b| Arc::ptr_eq(&a.partia, &b.partia));
    size_of_val(pozycje) + partie.map(|p| p[0].partia.bajty()).sum::<usize>()
}

/// Wiersz z rozmowy.db: niezmieniony dzielą kolejne odczyty i pamięć pozycji.
pub(crate) type Wiersz = Arc<Value>;

/// Wpisy wątku dla osi: pola, z których korzystają pozycje członków, a całe wpisy raz, w pozycjach źródła `w`.
#[derive(Debug, Default)]
pub struct WpisyOsi {
    pub lista: Arc<Vec<Wiersz>>,
    stan: Mutex<StanWpisow>,
}

#[derive(Debug)]
enum StanWpisow {
    Cale(Vec<Value>),
    /// Skrót obiektów kontekstu, dla których policzono pozycje.
    Pozycje(u64, Arc<Vec<Zwarta>>),
}

impl Default for StanWpisow {
    fn default() -> Self {
        StanWpisow::Cale(Vec::new())
    }
}

impl WpisyOsi {
    pub(crate) fn nowe(cale: Vec<Value>) -> Self {
        let lista = cale
            .iter()
            .map(|w| Arc::new(wybrane_pola(w, &["id", "tryb", "dane"])))
            .collect();
        WpisyOsi {
            lista: Arc::new(lista),
            stan: Mutex::new(StanWpisow::Cale(cale)),
        }
    }

    /// Pamięć listy i wpisów (całych, dopóki pozycje nie są policzone i spakowane).
    pub(crate) fn bajty(&self) -> usize {
        let lista: usize = self.lista.iter().map(|w| rozmiar(w)).sum();
        lista
            + match &*self.stan.lock().unwrap_or_else(|e| e.into_inner()) {
                StanWpisow::Cale(w) => w.iter().map(rozmiar).sum(),
                StanWpisow::Pozycje(_, p) => bajty_zwartych(p),
            }
    }
}

fn wybrane_pola(w: &Value, pola: &[&str]) -> Value {
    let Value::Object(w) = w else { return w.clone() };
    let mut m = Map::with_capacity(pola.len());
    for k in pola {
        if let Some(v) = w.get(*k) {
            m.insert((*k).to_owned(), v.clone());
        }
    }
    Value::Object(m)
}

/// Sesja czytnika z tożsamością listy wierszy i tożsamościami samych wierszy.
#[derive(Debug, Clone)]
pub struct SesjaLinii<K> {
    pub sesja_id: Value,
    pub stan: Value,
    pub wiersze: Arc<Wiersze>,
    pub id_wierszy: Option<K>,
    pub wiersze_id: Arc<Vec<usize>>,
}

/// Linia czytnika (lista sesji).
#[derive(Debug, Clone)]
pub struct Linia<K> {
    pub sesje: Vec<SesjaLinii<K>>,
}

impl<K> Default for Linia<K> {
    fn default() -> Self {
        Linia { sesje: Vec::new() }
    }
}

/// Sesja w pamięci pozycji: identyfikator listy wierszy (tylko gdy niepusta) i tożsamości wierszy.
#[derive(Debug, Clone)]
pub struct SesjaCache<K> {
    pub sesja_id: Value,
    pub stan: Value,
    pub id_wierszy: Option<K>,
    pub wiersze_id: Arc<Vec<usize>>,
}

impl<K: Clone> SesjaCache<K> {
    pub(crate) fn z_linii(s: &SesjaLinii<K>) -> Self {
        SesjaCache {
            sesja_id: s.sesja_id.clone(),
            stan: s.stan.clone(),
            id_wierszy: s.id_wierszy.clone(),
            wiersze_id: s.wiersze_id.clone(),
        }
    }
}

/// Indeks `wpisy_id` z `zrodla` i `_czlonek`.
#[derive(Debug)]
pub(crate) struct WpisyId<'a> {
    pub lista: &'a [Wiersz],
    pub mapa: HashMap<Cow<'a, str>, usize>,
}

impl<'a> WpisyId<'a> {
    pub(crate) fn nowy(lista: &'a [Wiersz]) -> Result<Self, Blad> {
        let mut mapa = HashMap::new();
        for (i, w) in lista.iter().enumerate() {
            let id = pole(w, "id").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
            let id = match id {
                Value::String(s) => Cow::Borrowed(s.as_str()),
                inne => Cow::Owned(tekst_pythona(inne)),
            };
            mapa.insert(id, i);
        }
        Ok(WpisyId { lista, mapa })
    }

    pub(crate) fn pobierz(&self, klucz: &str) -> Option<&Value> {
        self.mapa.get(klucz).and_then(|i| self.lista.get(*i)).map(|w| &**w)
    }
}

/// Pamięć podglądów, intencji i pozycji członków z ewykcją najstarszego wpisu.
#[derive(Debug)]
pub struct Lru<K, V> {
    mapa: HashMap<K, V>,
    kolejnosc: VecDeque<K>,
}

impl<K: Clone + Eq + Hash, V> Lru<K, V> {
    pub(crate) fn nowa() -> Self {
        Lru {
            mapa: HashMap::new(),
            kolejnosc: VecDeque::new(),
        }
    }

    pub(crate) fn pobierz(&self, klucz: &K) -> Option<&V> {
        self.mapa.get(klucz)
    }

    pub(crate) fn zapisz(&mut self, klucz: K, wartosc: V, maks: usize) {
        if !self.mapa.contains_key(&klucz)
            && self.mapa.len() >= maks
            && let Some(stary) = self.kolejnosc.pop_front()
        {
            self.mapa.remove(&stary);
        }
        if self.mapa.insert(klucz.clone(), wartosc).is_none() {
            self.kolejnosc.push_back(klucz);
        }
    }
}

/// Ślad wznowienia liczenia pozycji od ogona: granica w linii czytnika i stan liczników.
#[derive(Debug, Clone)]
pub struct Wznow {
    pub si: usize,
    pub j: usize,
    pub i: i64,
    pub out: usize,
    pub biezacy: Option<Value>,
    pub od_ponownie: Option<i64>,
    pub skompaktowane: i64,
    pub ts: f64,
    pub licznik: HashMap<String, i64>,
    pub wywolania: HashSet<String>,
}

/// Wpis pamięci pozycji członka.
#[derive(Debug, Clone)]
pub struct WpisCache<K> {
    pub obiekty: [K; 4],
    pub wartosci: [Value; 2],
    pub przebiegi: Arc<Vec<Wiersz>>,
    pub wpisy: Arc<Vec<Wiersz>>,
    pub linia: Vec<SesjaCache<K>>,
    pub pozycje: Arc<Vec<Zwarta>>,
    pub inf: Value,
    pub wznow: Option<Wznow>,
}

impl<K> WpisCache<K> {
    fn bajty(&self) -> usize {
        const NAPIS: usize = 64;
        let slady = self.wznow.as_ref().map_or(0, |w| w.licznik.len() + w.wywolania.len());
        let przebiegi: usize = self.przebiegi.iter().map(|p| rozmiar(p)).sum();
        bajty_zwartych(&self.pozycje) + slady * NAPIS + przebiegi
    }
}

/// Wątek, agent i rola.
pub(crate) type SlotCzlonka = (String, String, String);

/// Wspólne pamięci procesu.
#[derive(Debug)]
pub struct Pamieci<K: Clone + Eq + Hash> {
    pub podglady: Mutex<Lru<(K, Skrot), String>>,
    pub intencje: Mutex<Lru<(K, Skrot), String>>,
    pub czlonkowie: Mutex<PamiecBajtow<SlotCzlonka, WpisCache<K>>>,
    omp: Mutex<PamiecBajtow<String, OsOmp<K>>>,
}

/// Pozycje osi sesji omp i dane, z których powstały.
#[derive(Debug)]
struct OsOmp<K> {
    utajnij: Option<K>,
    agent: Option<Value>,
    os: Arc<Value>,
    tury: Vec<TuraTla>,
    dopisane: Vec<(String, String)>,
    pozycje: Arc<Vec<Zwarta>>,
}

/// Początek, koniec i id przebiegu tury spoza panelu.
type TuraTla = (f64, Option<f64>, String);

/// SHA-256 tekstu jako klucz pamięci: sam tekst zajmowałby więcej niż wynik.
type Skrot = [u8; 32];

fn skrot_tekstu(tekst: &str) -> Skrot {
    Sha256::digest(tekst).into()
}

impl<K: Clone + Eq + Hash> Pamieci<K> {
    pub fn nowe() -> Self {
        Pamieci {
            podglady: Mutex::new(Lru::nowa()),
            intencje: Mutex::new(Lru::nowa()),
            czlonkowie: Mutex::new(PamiecBajtow::nowa(PAMIEC_CZLONKOW)),
            omp: Mutex::new(PamiecBajtow::nowa(PAMIEC_OSI_OMP)),
        }
    }
}

/// Zamek przerywalny: czeka w pętli na `try_lock`, sprawdzając sygnały przez `c.przerwanie()`.
fn zablokuj<'a, T, C: Kontekst>(m: &'a Mutex<T>, c: &mut C) -> Result<MutexGuard<'a, T>, C::Blad> {
    loop {
        c.przerwanie()?;
        match m.try_lock() {
            Ok(guard) => return Ok(guard),
            Err(TryLockError::Poisoned(poisoned)) => return Ok(poisoned.into_inner()),
            Err(TryLockError::WouldBlock) => std::thread::sleep(Duration::from_millis(1)),
        }
    }
}

/// Operacje na otoczeniu Pythona i funkcjach sąsiadów wtyczki. Wiązanie PyO3 implementuje ją na
/// obiektach Pythona, testy rdzenia na prostym kontekście.
pub trait Kontekst: Sized {
    type Blad: From<Blad>;
    type Klucz: Clone + Eq + Hash + std::fmt::Debug + Send + Sync + 'static;

    fn przerwanie(&mut self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn znajdz_sciezki(&mut self, tekst: &str) -> Result<Vec<String>, Self::Blad> {
        let _ = tekst;
        Ok(Vec::new())
    }

    fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = sciezka;
        Ok(None)
    }

    fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(tekst.to_owned())
    }

    fn utajnij_klucz(&self) -> Option<Self::Klucz> {
        None
    }

    fn poufny_obecny(&self) -> bool {
        false
    }

    fn poufny(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
        let _ = tekst;
        Ok(false)
    }

    fn etykieta(&mut self, nazwa: &str, args: &Value) -> Result<Value, Self::Blad> {
        let _ = args;
        Ok(etykieta_domyslna(Some(nazwa)))
    }

    fn parsuj_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = tekst;
        Ok(None)
    }

    fn rutyna_budzenie(&mut self, tekst: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = tekst;
        Ok(None)
    }

    fn dopisek_w_steerze(&mut self, tresc: &str, d: &str) -> Result<bool, Self::Blad> {
        let _ = (tresc, d);
        Ok(false)
    }

    fn tekst_steera(&mut self, tresc: &str) -> Result<String, Self::Blad> {
        Ok(tresc.to_owned())
    }

    fn argumenty_urzadzenia(&mut self, nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad> {
        let _ = (nazwa, args);
        Ok(None)
    }

    fn tool_label(&mut self, nazwa: &str) -> Result<Value, Self::Blad> {
        Ok(etykieta_domyslna(Some(nazwa)))
    }

    fn blad_tury(&mut self, tresc: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = tresc;
        Ok(None)
    }

    fn watek(&mut self, wid: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = wid;
        Ok(None)
    }

    fn wpisy_db(&mut self, wid: &str, limit: usize) -> Result<Arc<WpisyOsi>, Self::Blad> {
        let _ = (wid, limit);
        Ok(Arc::default())
    }

    fn przebiegi_db(&mut self, wid: &str) -> Result<Arc<Vec<Wiersz>>, Self::Blad> {
        let _ = wid;
        Ok(Arc::default())
    }

    fn rozmowca_watku(&mut self, wid: &str) -> Result<Option<Value>, Self::Blad> {
        let _ = wid;
        Ok(None)
    }

    fn czlonkowie(&mut self, wid: &str) -> Result<Vec<Value>, Self::Blad> {
        let _ = wid;
        Ok(Vec::new())
    }

    fn sesje_watku(&mut self, wid: &str, agent: &str, rola: &str) -> Result<Vec<Value>, Self::Blad> {
        let _ = (wid, agent, rola);
        Ok(Vec::new())
    }

    fn linia(&mut self, agent: &str, sesje: &[String]) -> Result<Linia<Self::Klucz>, BladCzytnika<Self::Blad>> {
        let _ = (agent, sesje);
        Err(BladCzytnika::Wartosc)
    }

    fn omp_os(&mut self, r: Option<&Value>) -> Result<Arc<Value>, Self::Blad> {
        let _ = r;
        Ok(Arc::new(brak_czytnika_omp()))
    }

    fn linie_niezmienne(&self) -> bool {
        false
    }

    fn wiersze_niezmienne(&self) -> bool {
        false
    }

    fn id_obiekty(&mut self) -> Result<[Self::Klucz; 4], Self::Blad>;
}

/// Domyślna odpowiedź `zrodla`, gdy nie ma czytnika omp.
pub(crate) fn brak_czytnika_omp() -> Value {
    wartosc_z_par(vec![("blad", Value::String("brak czytnika".to_owned()))])
}

/// Wartość `str(x)` dla liczb i napisów w `_sha`.
pub(crate) fn sha_hex(tekst: &str) -> String {
    sha256_hex(tekst.as_bytes())
}

/// Hermes 1.0.8 dodaje przed zrzutem ekranu ścieżki kopii, których nie było w prośbie panelu.
pub(crate) fn projekcja_wiersza(tresc: &str) -> std::borrow::Cow<'_, str> {
    const WZOR: &str = r"\n\n(?:\[Image attached at: [^\n]*\]\n)+\[screenshot\]";
    static OBRAZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR).unwrap());
    if tresc.contains("[Image attached at: ") {
        OBRAZ.replace_all(tresc, "\n[screenshot]")
    } else {
        tresc.into()
    }
}

fn sha_projekcji(tresc: &str) -> String {
    sha_hex(&projekcja_wiersza(tresc))
}

fn dlugosc_znakow(s: &str) -> usize {
    s.chars().count()
}

fn poczatek_znakow(s: &str, n: usize) -> String {
    match s.char_indices().nth(n) {
        Some((i, _)) => s[..i].to_owned(),
        None => s.to_owned(),
    }
}

fn linia_ciszy(linia: &str) -> bool {
    let bialy = |z: char| z == ' ' || z == '\t';
    let s = linia.trim_start_matches(bialy);
    let s = s.strip_prefix('`').unwrap_or(s);
    let Some((slowo, s)) = s.split_at_checked("[SILENT]".len()) else {
        return false;
    };
    if !slowo.eq_ignore_ascii_case("[SILENT]") {
        return false;
    }
    let s = s.strip_prefix('`').unwrap_or(s);
    let s = s.strip_prefix(['.', '!']).unwrap_or(s);
    s.chars().all(bialy)
}

/// `bez_ciszy(tekst)`: tekst odpowiedzi bez linii `[SILENT]`.
pub fn bez_ciszy(tekst: &str) -> String {
    if !tekst.to_lowercase().contains("silent") {
        return tekst.to_owned();
    }
    let mut out = String::with_capacity(tekst.len());
    let mut pierwsza = true;
    for linia in tekst.split('\n') {
        if pierwsza {
            pierwsza = false;
        } else {
            out.push('\n');
        }
        if !linia_ciszy(linia) {
            out.push_str(linia);
        }
    }
    system::py_strip(&out).to_owned()
}

/// Początek błędu narzędzia (wzór `BLAD_NARZEDZIA`).
pub(crate) fn blad_narzedzia(tekst: &str) -> bool {
    let reszta = tekst.trim_start_matches(system::py_isspace);
    if let Some(po) = reszta.strip_prefix('{')
        && let Some(po) = po.trim_start_matches(system::py_isspace).strip_prefix('"')
        && (po.starts_with("error\"") || po.starts_with("blad\""))
    {
        return true;
    }
    ["Error", "ERROR", "Traceback"].iter().any(|pref| {
        reszta
            .strip_prefix(pref)
            .is_some_and(|po| !po.starts_with(|c: char| c.is_alphanumeric() || c == '_'))
    })
}

fn dopasuj_ref_o(ref_: &str) -> Option<Vec<String>> {
    let reszta = ref_.strip_prefix("o:")?;
    let (pierwsza, reszta) = reszta.split_once(':')?;
    if !(1..=64).contains(&pierwsza.chars().count()) {
        return None;
    }
    if !pierwsza
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    if !(1..=160).contains(&reszta.chars().count()) || !reszta.chars().all(znak_id_wywolania) {
        return None;
    }
    Some(vec![pierwsza.to_owned(), reszta.to_owned()])
}

fn dopasuj_ref_h(ref_: &str) -> Option<Vec<String>> {
    let reszta = ref_.strip_prefix("h:")?;
    let (pierwsza, reszta) = reszta.split_once(':')?;
    let (druga, trzecia) = reszta.split_once(':')?;
    if !(1..=64).contains(&pierwsza.chars().count())
        || !pierwsza
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '-')
    {
        return None;
    }
    if !(1..=32).contains(&druga.chars().count())
        || !druga
            .chars()
            .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == '_' || c == '-')
    {
        return None;
    }
    if !(1..=160).contains(&trzecia.chars().count()) || !trzecia.chars().all(znak_id_wywolania) {
        return None;
    }
    Some(vec![pierwsza.to_owned(), druga.to_owned(), trzecia.to_owned()])
}

fn znak_id_wywolania(c: char) -> bool {
    c.is_ascii_alphanumeric() || matches!(c, '_' | '.' | ':' | '|' | '+' | '=' | '-')
}

/// `ref_kroku(rodzaj, *czesci)`: adres kroku na osi albo None.
pub(crate) fn ref_kroku(rodzaj: &str, czesci: &[Value]) -> Option<String> {
    if rodzaj != "o" && rodzaj != "h" {
        return None;
    }
    if czesci.iter().any(|c| !prawdziwa(c)) {
        return None;
    }
    let mut ref_ = rodzaj.to_owned();
    for c in czesci {
        ref_.push(':');
        ref_.push_str(&tekst_pythona(c));
    }
    let pasuje = match rodzaj {
        "o" => dopasuj_ref_o(&ref_).is_some(),
        "h" => dopasuj_ref_h(&ref_).is_some(),
        _ => false,
    };
    if pasuje { Some(ref_) } else { None }
}

/// `czytaj_ref(ref)`: (rodzaj, części) adresu kroku; zły adres to ValueError.
pub fn czytaj_ref(ref_: &str) -> Result<(String, Vec<String>), Blad> {
    if let Some(grupy) = dopasuj_ref_o(ref_) {
        return Ok(("o".to_owned(), grupy));
    }
    if let Some(grupy) = dopasuj_ref_h(ref_) {
        return Ok(("h".to_owned(), grupy));
    }
    Err(Blad::komunikat(Rodzaj::ZlaWartosc, "zły adres kroku"))
}

/// Kursor osi: pokolenie kompresji i numery źródeł. `seq`: numery źródła `w` pochodzą z `seq` wpisu; starsze kursory
/// (do 27.12) liczyły miejsce w oknie ostatnich wpisów.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Kursor {
    pub g: i64,
    pub z: Vec<(String, [i64; 2])>,
    pub seq: bool,
}

/// `koduj_kursor(g, z)`: nieprzezroczysty kursor base64.
pub(crate) fn koduj_kursor(g: i64, z: &[(String, [i64; 2])]) -> String {
    let mut surowe = String::new();
    let _ = write!(&mut surowe, "{{\"g\":{g},\"z\":{{");
    for (i, (klucz, wartosc)) in z.iter().enumerate() {
        if i > 0 {
            surowe.push(',');
        }
        surowe.push_str(&dumps(&Value::String(klucz.clone()), true, false, None));
        let _ = write!(&mut surowe, ":[{},{}]", wartosc[0], wartosc[1]);
    }
    surowe.push_str("},\"seq\":1}");
    URL_SAFE_NO_PAD.encode(surowe.as_bytes())
}

fn liczba_kursora(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::String(s) => jarvo_fundament::json::parsuj(s),
        Value::Number(n) => match jarvo_fundament::json::jako_float(n) {
            Some(f) if (i64::MIN as f64..-(i64::MIN as f64)).contains(&f) => Some(f as i64),
            Some(_) => None,
            None => n.as_i64(),
        },
        _ => None,
    }
}

/// `dekoduj_kursor(tekst)`: kursor osi albo None; zły kursor to ValueError.
pub(crate) fn dekoduj_kursor(tekst: Option<&str>) -> Result<Option<Kursor>, Blad> {
    let Some(tekst) = tekst else {
        return Ok(None);
    };
    if tekst.is_empty() {
        return Ok(None);
    }
    let zly = || Blad::komunikat(Rodzaj::ZlaWartosc, "zły kursor osi");
    let surowe = URL_SAFE_NO_PAD.decode(tekst.trim_end_matches('=')).map_err(|_| zly())?;
    let tekst_surowy = String::from_utf8(surowe).map_err(|_| zly())?;
    let d = jarvo_fundament::json::loads(&tekst_surowy).map_err(|_| zly())?;
    let Value::Object(mapa) = d else {
        return Err(zly());
    };
    let mut z = Vec::new();
    if let Some(v) = mapa.get("z")
        && prawdziwa(v)
    {
        let Value::Object(zmapa) = v else {
            return Err(zly());
        };
        for (k, v) in zmapa {
            let Value::Array(items) = v else {
                return Err(zly());
            };
            if items.len() < 2 {
                return Err(zly());
            }
            let a = liczba_kursora(&items[0]).ok_or_else(zly)?;
            let b = liczba_kursora(&items[1]).ok_or_else(zly)?;
            z.push((k.clone(), [a, b]));
        }
    }
    let g = match mapa.get("g") {
        Some(v) if prawdziwa(v) => liczba_kursora(v).ok_or_else(zly)?,
        _ => 0,
    };
    let seq = mapa.get("seq").is_some_and(prawdziwa);
    Ok(Some(Kursor { g, z, seq }))
}

fn epoch_mikro(sekundy: i128, nanosekundy: u32) -> f64 {
    let mikrosekundy = (nanosekundy / 1000) as i128;
    (sekundy * 1_000_000 + mikrosekundy) as f64 / 1_000_000.0
}

fn lokalny_epoch(naive: NaiveDateTime) -> f64 {
    match Local.from_local_datetime(&naive) {
        LocalResult::Single(dt) | LocalResult::Ambiguous(dt, _) => {
            epoch_mikro(dt.timestamp() as i128, dt.timestamp_subsec_nanos())
        }
        LocalResult::None => {
            let utc = naive.and_utc();
            for godz in 1..=48 {
                let wczesniej = naive - chrono::Duration::hours(godz);
                let offset = match Local.offset_from_local_datetime(&wczesniej) {
                    LocalResult::Single(offset) | LocalResult::Ambiguous(offset, _) => Some(offset),
                    LocalResult::None => None,
                };
                if let Some(offset) = offset {
                    let sek = utc.timestamp() as i128 - offset.local_minus_utc() as i128;
                    return epoch_mikro(sek, utc.timestamp_subsec_nanos());
                }
            }
            epoch_mikro(utc.timestamp() as i128, utc.timestamp_subsec_nanos())
        }
    }
}

fn czas_z_iso(tekst: &str) -> Option<f64> {
    let tekst = tekst.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&tekst) {
        return Some(epoch_mikro(dt.timestamp() as i128, dt.timestamp_subsec_nanos()));
    }
    for fmt in [
        "%Y%m%dT%H%M%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%dT%H:%M%z",
        "%Y-%m-%dT%H:%M:%S%:z",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S%:z",
        "%Y-%m-%d %H:%M:%S%z",
    ] {
        if let Ok(dt) = DateTime::parse_from_str(&tekst, fmt) {
            return Some(epoch_mikro(dt.timestamp() as i128, dt.timestamp_subsec_nanos()));
        }
    }
    let naive = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ]
    .iter()
    .find_map(|fmt| NaiveDateTime::parse_from_str(&tekst, fmt).ok())
    .or_else(|| {
        NaiveDate::parse_from_str(&tekst, "%Y-%m-%d")
            .or_else(|_| NaiveDate::parse_from_str(&tekst, "%G-W%V-%u"))
            .ok()
            .and_then(|d| d.and_hms_opt(0, 0, 0))
    })?;
    Some(lokalny_epoch(naive))
}

/// `_czas(v)`: czas wpisu sesji omp (ISO 8601 albo liczba sekund / milisekund) w sekundach epoki.
/// Napis ISO bez strefy to czas lokalny, jak `datetime.timestamp()`.
pub(crate) fn czas(v: &Value) -> f64 {
    match v {
        Value::Number(n) => {
            let f = n.as_f64().unwrap_or(0.0);
            if f > 1e11 { f / 1000.0 } else { f }
        }
        Value::Bool(b) => f64::from(*b),
        Value::String(s) => czas_z_iso(s).unwrap_or(0.0),
        _ => 0.0,
    }
}

/// `_przytnij(tekst, linie, bajty)`: przycięcie wierszy i bajtów UTF-8.
pub(crate) fn przytnij(tekst: &str, linie: i64, bajty: i64) -> (String, bool) {
    let wiersze: Vec<&str> = tekst.split('\n').collect();
    let mut przyciety = (wiersze.len() as i64) > linie;
    let mut wynik = if przyciety {
        let n = if linie >= 0 {
            linie as usize
        } else {
            (wiersze.len() as i64 + linie).max(0) as usize
        };
        let n = n.min(wiersze.len());
        wiersze[..n].join("\n")
    } else {
        tekst.to_owned()
    };
    let b = wynik.as_bytes();
    let limit = if bajty >= 0 {
        bajty as usize
    } else {
        (b.len() as i64 + bajty).max(0) as usize
    };
    if b.len() > limit {
        let ciecie = limit.min(b.len());
        let koniec = match std::str::from_utf8(&b[..ciecie]) {
            Ok(_) => ciecie,
            Err(e) => e.valid_up_to(),
        };
        wynik = String::from_utf8_lossy(&b[..koniec]).into_owned();
        przyciety = true;
    }
    (wynik, przyciety)
}

/// `_etykieta_domyslna(nazwa, args=None)`: domyślny opis narzędzia.
pub(crate) fn etykieta_domyslna(nazwa: Option<&str>) -> Value {
    let nazwa = match nazwa {
        Some(s) if !s.is_empty() => s,
        _ => "?",
    };
    let verb = nazwa.replace('_', " ");
    wartosc_z_par(vec![
        ("tool", Value::String(nazwa.to_owned())),
        ("verb", Value::String(verb.clone())),
        ("verb_en", Value::String(verb)),
        ("detail", Value::String(String::new())),
    ])
}

/// `_args(tc)`: argumenty wywołania narzędzia jako słownik.
pub(crate) fn args(tc: &Value) -> Value {
    let f = pole(tc, "function").filter(|v| v.is_object());
    let f_truthy = f.is_some_and(prawdziwa);
    let raw = if f_truthy {
        f.and_then(|x| pole(x, "arguments"))
    } else {
        pole(tc, "arguments")
    };
    if let Some(r) = raw {
        if r.is_object() {
            return r.clone();
        }
        if let Value::String(s) = r
            && !s.is_empty()
            && let Ok(v) = jarvo_fundament::json::loads(s)
            && v.is_object()
        {
            return v;
        }
    }
    Value::Object(Map::new())
}

/// `_nazwa_narzedzia(tc)`: nazwa narzędzia z wywołania.
pub(crate) fn nazwa_narzedzia(tc: &Value) -> String {
    let f = pole(tc, "function").filter(|v| v.is_object());
    let kandydat = f
        .filter(|v| prawdziwa(v))
        .and_then(|f| pole(f, "name"))
        .filter(|v| prawdziwa(v))
        .or_else(|| pole(tc, "name").filter(|v| prawdziwa(v)));
    match kandydat {
        Some(v) => tekst_pythona(v),
        None => "?".to_owned(),
    }
}

/// `_kandydaci(tekst)`: ścieżki z tekstu w kolejności i bez powtórzeń.
pub(crate) fn kandydaci<C: Kontekst>(c: &mut C, tekst: &str) -> Result<Vec<String>, C::Blad> {
    let mut out = Vec::new();
    let mut widziane = HashSet::new();
    for s in c.znajdz_sciezki(tekst)? {
        let p = s
            .trim_end_matches(['.', ',', ':', ';', '!', '?', '…', '*', '_', ')'])
            .to_owned();
        if widziane.insert(p.clone()) {
            out.push(p);
        }
    }
    Ok(out)
}

/// `_z_kandydatow(sciezki, plik)`: karty plików z gotowych ścieżek, najwyżej 8.
pub(crate) fn z_kandydatow<C: Kontekst>(c: &mut C, sciezki: &[String], plik: PlikArg) -> Result<Vec<Value>, C::Blad> {
    if plik == PlikArg::Brak {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for s in sciezki {
        if let Some(e) = c.plik(s)?
            && prawdziwa(&e)
        {
            out.push(e);
        }
        if out.len() >= 8 {
            break;
        }
    }
    Ok(out)
}

/// `_pliki(tekst, plik)`: karty plików z tekstu albo odłożone ścieżki.
pub(crate) fn pliki<C: Kontekst>(c: &mut C, tekst: &str, plik: PlikArg) -> Result<Pliki, C::Blad> {
    match plik {
        PlikArg::Brak => Ok(Pliki::Lista(Vec::new())),
        PlikArg::Odlozone => Ok(Pliki::Krotka(kandydaci(c, tekst)?)),
        PlikArg::Funkcja => {
            let sciezki = kandydaci(c, tekst)?;
            Ok(Pliki::Lista(z_kandydatow(c, &sciezki, plik)?))
        }
    }
}

/// `_rozwiaz_pliki(pliki, plik)`: zamiana odłożonej krotki ścieżek albo załączników na karty plików.
pub(crate) fn rozwiaz_pliki<C: Kontekst>(
    c: &mut C,
    pliki: &Value,
    krotka: bool,
    plik: PlikArg,
) -> Result<Vec<Value>, C::Blad> {
    if krotka {
        let items = match pliki {
            Value::Array(a) => a,
            _ => return Ok(Vec::new()),
        };
        if items.is_empty() {
            return Ok(Vec::new());
        }
        if matches!(items[0], Value::String(_)) {
            let sciezki: Vec<String> = items
                .iter()
                .map(|v| match v {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                })
                .collect();
            return z_kandydatow(c, &sciezki, plik);
        }
        let mut out = Vec::with_capacity(items.len());
        for z in items {
            let wynik = if plik == PlikArg::Brak {
                None
            } else {
                let sciezka = pole(z, "path").map(tekst_pythona).unwrap_or_default();
                c.plik(&sciezka)?
            };
            if let Some(w) = wynik
                && prawdziwa(&w)
            {
                out.push(w);
            } else {
                out.push(z.clone());
            }
        }
        return Ok(out);
    }
    match pliki {
        Value::Array(items) => Ok(items.clone()),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "object is not iterable").into()),
    }
}

/// `_podglad(tresc, utajnij)`: początek wyniku narzędzia po redakcji z pamięcią procesu.
pub(crate) fn podglad<C: Kontekst>(c: &mut C, pamieci: &Pamieci<C::Klucz>, tresc: &str) -> Result<String, C::Blad> {
    let poczatek = poczatek_znakow(tresc, PRZED_PODGLADEM);
    let Some(id) = c.utajnij_klucz() else {
        return Ok(poczatek_znakow(&poczatek, PODGLAD_KROKU));
    };
    let klucz = (id, skrot_tekstu(&poczatek));
    {
        let guard = zablokuj(&pamieci.podglady, c)?;
        if let Some(gotowe) = guard.pobierz(&klucz) {
            return Ok(gotowe.clone());
        }
    }
    let schowany = c.utajnij(&poczatek)?;
    let gotowe = poczatek_znakow(&schowany, PODGLAD_KROKU);
    {
        let mut guard = zablokuj(&pamieci.podglady, c)?;
        guard.zapisz(klucz, gotowe.clone(), PODGLADY_MAKS);
    }
    Ok(gotowe)
}

/// `_intencja(tekst, utajnij)`: intencja kroku sesji omp po redakcji z pamięcią procesu.
pub(crate) fn intencja<C: Kontekst>(c: &mut C, pamieci: &Pamieci<C::Klucz>, tekst: &str) -> Result<String, C::Blad> {
    let Some(id) = c.utajnij_klucz() else {
        return Ok(poczatek_znakow(tekst, INTENCJA_KROKU));
    };
    let klucz = (id, skrot_tekstu(tekst));
    {
        let guard = zablokuj(&pamieci.intencje, c)?;
        if let Some(gotowe) = guard.pobierz(&klucz) {
            return Ok(gotowe.clone());
        }
    }
    let schowany = c.utajnij(tekst)?;
    let gotowe = poczatek_znakow(&schowany, INTENCJA_KROKU);
    {
        let mut guard = zablokuj(&pamieci.intencje, c)?;
        guard.zapisz(klucz, gotowe.clone(), INTENCJE_MAKS);
    }
    Ok(gotowe)
}

fn ts_float(m: &Value) -> Result<f64, Blad> {
    let ts = pole(m, "ts").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
    jako_f64(ts)
}

fn id_biezacego(przebiegi: &[Wiersz], biezacy: Option<usize>) -> Result<Value, Blad> {
    match biezacy {
        Some(i) => pole(&przebiegi[i], "id")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id")),
        None => Ok(Value::Null),
    }
}

#[allow(clippy::too_many_arguments)]
fn wspolne(
    przebiegi: &[Wiersz],
    wpisy_id: &WpisyId<'_>,
    agent: &str,
    rola: &str,
    biezacy: Option<usize>,
    m: &Value,
    idx: i64,
    od_ponownie: &mut Option<i64>,
) -> Result<Vec<(String, Value)>, Blad> {
    let w_toku = biezacy.is_some_and(|i| aktywny(&przebiegi[i]));
    if w_toku && od_ponownie.is_none() {
        *od_ponownie = Some(idx);
    }
    let mut d = vec![
        ("ts".to_owned(), Value::from(ts_float(m)?)),
        ("agent".to_owned(), Value::String(agent.to_owned())),
        ("rola".to_owned(), Value::String(rola.to_owned())),
        ("przebieg_id".to_owned(), id_biezacego(przebiegi, biezacy)?),
        ("w_toku".to_owned(), Value::Bool(w_toku)),
        ("_i".to_owned(), Value::from(idx)),
    ];
    if let Some(i) = biezacy
        && pole(m, "rola") == Some(&Value::String("assistant".to_owned()))
        && let Some(Value::Object(uzycie)) = pole(&przebiegi[i], "uzycie")
        && let Some(wykonawca) = uzycie.get("wykonawca")
        && prawdziwa(wykonawca)
    {
        d.push(("wykonawca".to_owned(), wykonawca.clone()));
    }
    if let Some(i) = biezacy {
        let wpis_id = pole(&przebiegi[i], "wpis_id")
            .map(tekst_lub_pusty_val)
            .unwrap_or_default();
        if let Some(w) = wpisy_id.pobierz(&wpis_id)
            && prawdziwa(w)
            && let Some(dane) = pole(w, "dane")
            && prawdziwa(dane)
            && pole(dane, "czat").is_some_and(prawdziwa)
        {
            d.push(("czat".to_owned(), Value::Bool(true)));
        }
    }
    Ok(d)
}

fn tekst_lub_pusty_val(v: &Value) -> String {
    if prawdziwa(v) { tekst_pythona(v) } else { String::new() }
}

fn tryb_biezacego(przebiegi: &[Wiersz], wpisy_id: &WpisyId<'_>, biezacy: Option<usize>) -> Option<Value> {
    let i = biezacy?;
    if pole(&przebiegi[i], "zrodlo") == Some(&Value::String("przekaz".to_owned())) {
        return Some(Value::String("przekaz".to_owned()));
    }
    let wpis_id = pole(&przebiegi[i], "wpis_id")
        .map(tekst_lub_pusty_val)
        .unwrap_or_default();
    let w = wpisy_id.pobierz(&wpis_id)?;
    if !prawdziwa(w) {
        return None;
    }
    pole(w, "tryb").cloned()
}

/// Błąd liczenia członka: błąd kontekstu albo ogon dotyka kroku sprzed granicy wznowienia.
enum BladCzlonka<E> {
    Kontekst(E),
    BezWznowienia,
}

impl<E: From<Blad>> From<Blad> for BladCzlonka<E> {
    fn from(b: Blad) -> Self {
        BladCzlonka::Kontekst(E::from(b))
    }
}

type WynikCzlonka<E> = Result<(Vec<Pozycja>, Value, Option<Wznow>), BladCzlonka<E>>;
type WynikOgon<E> = Result<(Vec<Zwarta>, Value, Option<Wznow>), E>;

/// Stan przed wierszem, od którego można wznowić liczenie od ogona.
#[derive(Debug, Clone)]
struct Punkt {
    si: usize,
    j: usize,
    i: i64,
    out: usize,
    biezacy: Option<Value>,
    od_ponownie: Option<i64>,
    skompaktowane: i64,
    ts: f64,
    dziennik: usize,
    znane: usize,
}

fn id_biezacego_opt(przebiegi: &[Wiersz], biezacy: Option<usize>) -> Option<Value> {
    biezacy
        .and_then(|i| pole(&przebiegi[i], "id").cloned())
        .filter(|v| !v.is_null())
}

/// `_czlonek`: pozycje jednego członka i informacje do kursora.
fn czlonek_wewnatrz<C: Kontekst>(
    c: &mut C,
    wejscie: CzlonekWejscie<'_, C::Klucz>,
    wznow: Option<&Wznow>,
    buduj_slad: bool,
) -> WynikCzlonka<C::Blad> {
    let CzlonekWejscie {
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        import_,
        zrodlo_obcej,
        plik,
    } = wejscie;
    let agent_val = Value::String(agent.to_owned());
    let rola_val = Value::String(rola.to_owned());
    let mut nasze: Vec<usize> = Vec::new();
    for (i, p) in przebiegi.iter().enumerate() {
        let agent_p = pole(p, "agent").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
        let rola_p = match pole(p, "rola") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => Value::String("rozmowa".to_owned()),
        };
        let wyslany = pole(p, "wyslany_at").is_some_and(|v| !v.is_null());
        let user_msg = pole(p, "user_msg_id").is_some_and(|v| !v.is_null());
        if agent_p == &agent_val && rola_p == rola_val && (wyslany || user_msg) {
            nasze.push(i);
        }
    }
    let mut po_id: HashMap<i64, usize> = HashMap::new();
    for &i in &nasze {
        if let Some(v) = pole(&przebiegi[i], "user_msg_id")
            && !v.is_null()
        {
            po_id.insert(jako_i64(v)?, i);
        }
    }
    let po_sha: Vec<usize> = nasze
        .iter()
        .copied()
        .filter(|&i| pole(&przebiegi[i], "payload_sha").is_some_and(prawdziwa))
        .collect();
    let mut dopisane: Vec<String> = Vec::new();
    for p in przebiegi {
        let agent_p = pole(p, "agent").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
        let dopisany = pole(p, "dopisany_do").is_some_and(prawdziwa);
        if agent_p == &agent_val && dopisany {
            let payload = pole(p, "payload").filter(|v| prawdziwa(v));
            let prosba = payload
                .and_then(|x| pole(x, "prosba"))
                .map(tekst_lub_pusty_val)
                .unwrap_or_default();
            let tekst = system::py_strip(&prosba).to_owned();
            if !tekst.is_empty() && !dopisane.contains(&tekst) {
                dopisane.push(tekst);
            }
        }
    }
    let zrodlo_truthy = zrodlo_obcej.is_some_and(|s| !s.is_empty());
    let mut out: Vec<Pozycja> = Vec::new();
    let mut i: i64 = 0;
    let mut biezacy: Option<usize> = None;
    let mut grupa_idx: Option<usize> = None;
    let mut kroki_wywolan: HashMap<String, (usize, usize)> = HashMap::new();
    let mut licznik_krokow: HashMap<String, i64> = HashMap::new();
    let mut od_ponownie: Option<i64> = None;
    let mut skompaktowane: i64 = 0;
    let mut ostatni_ts: f64 = 0.0;
    let mut przekazania: HashMap<String, usize> = HashMap::new();
    let mut punkt: Option<Punkt> = None;
    let mut dziennik: Vec<String> = Vec::new();
    let mut znane: Vec<String> = Vec::new();
    let mut stare_id: HashSet<String> = HashSet::new();
    let mut kroki_biezacego: Option<(usize, Cow<'_, [Value]>)> = None;
    if let Some(w) = wznow {
        i = w.i;
        od_ponownie = w.od_ponownie;
        skompaktowane = w.skompaktowane;
        ostatni_ts = w.ts;
        if let Some(id_w) = &w.biezacy {
            let mut znaleziony = None;
            for &idx in &nasze {
                let id_p = pole(&przebiegi[idx], "id").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
                if id_p == id_w {
                    znaleziony = Some(idx);
                    break;
                }
            }
            if znaleziony.is_none() {
                return Err(BladCzlonka::BezWznowienia);
            }
            biezacy = znaleziony;
        }
        licznik_krokow = w.licznik.clone();
        stare_id = w.wywolania.clone();
    }
    for (si, s) in linia.sesje.iter().enumerate() {
        if let Some(w) = wznow
            && si < w.si
        {
            continue;
        }
        if matches!(&s.stan, Value::String(st) if st == "brak_sesji") {
            let pola = vec![
                (
                    "id".to_owned(),
                    Value::String(format!("l:{agent}:{}", tekst_pythona(&s.sesja_id))),
                ),
                ("rodzaj".to_owned(), Value::String("luka".to_owned())),
                ("ts".to_owned(), Value::from(ostatni_ts)),
                ("agent".to_owned(), agent_val.clone()),
                ("_i".to_owned(), Value::from(i)),
                (
                    "tekst".to_owned(),
                    Value::String("Starsza część rozmowy została usunięta przez Hermesa".to_owned()),
                ),
            ];
            out.push(pozycja(pola));
            i += 1;
            continue;
        }
        let start_j = match wznow {
            Some(w) if si == w.si => w.j,
            _ => 0,
        };
        for (j, m) in s.wiersze.od(start_j).enumerate() {
            let (j, m) = (start_j + j, &m);
            if grupa_idx.is_none() {
                punkt = Some(Punkt {
                    si,
                    j,
                    i,
                    out: out.len(),
                    biezacy: id_biezacego_opt(przebiegi, biezacy),
                    od_ponownie,
                    skompaktowane,
                    ts: ostatni_ts,
                    dziennik: dziennik.len(),
                    znane: znane.len(),
                });
            }
            let idx = i;
            i += 1;
            let ts_row = pole(m, "ts");
            if let Some(v) = ts_row
                && prawdziwa(v)
            {
                ostatni_ts = jako_f64(v)?;
            }
            if pole(m, "skompaktowany").is_some_and(prawdziwa) {
                skompaktowane += 1;
            }
            let rodzaj = pole(m, "rodzaj").cloned().unwrap_or(Value::Null);
            let rola_m = pole(m, "rola").cloned().unwrap_or(Value::Null);
            let mut tresc = pole(m, "tresc").map(tekst_lub_pusty_val).unwrap_or_default();
            if rola_m == Value::String("assistant".to_owned()) {
                tresc = bez_ciszy(&tresc);
            }
            let m_klucz = pole(m, "klucz").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "klucz"))?;
            let m_klucz_s = tekst_pythona(m_klucz);
            let klucz = if rola == "rozmowa" {
                format!("m:{agent}:{m_klucz_s}")
            } else {
                format!("m:{agent}.{rola}:{m_klucz_s}")
            };
            if rodzaj == Value::String("hidden".to_owned()) {
                continue;
            }
            if rola_m == Value::String("tool".to_owned()) {
                let tcid = pole(m, "tool_call_id").map(tekst_lub_pusty_val).unwrap_or_default();
                if stare_id.contains(&tcid) {
                    return Err(BladCzlonka::BezWznowienia);
                }
                if let Some(&(out_i, krok_i)) = kroki_wywolan.get(&tcid) {
                    let blad = blad_narzedzia(&tresc);
                    if let Some(Value::Array(kroki)) = out.get_mut(out_i).and_then(|p| p.pole_mut("kroki"))
                        && let Some(Value::Object(krok)) = kroki.get_mut(krok_i)
                    {
                        krok.insert("blad".to_owned(), Value::Bool(blad));
                        // krok z adresem: panel pokazuje wynik dopiero po rozwinięciu, z trasy `krok`
                        if !krok.get("ref").is_some_and(prawdziwa) {
                            let podglad_tresci = poczatek_znakow(&tresc, PRZED_PODGLADEM);
                            krok.insert("_wynik".to_owned(), Value::String(podglad_tresci));
                        }
                    }
                    if let Some(&p_idx) = przekazania.get(&tcid)
                        && let Ok(wynik_json) = jarvo_fundament::json::loads(&tresc)
                        && wynik_json.is_object()
                        && let Some(task_id) = pole(&wynik_json, "task_id")
                        && prawdziwa(task_id)
                    {
                        let mut karta = match out[p_idx].pole("karta") {
                            Some(v) if prawdziwa(v) && v.is_object() => v.clone(),
                            _ => Value::Object(Map::new()),
                        };
                        ustaw(&mut karta, "task_id", Value::String(tekst_pythona(task_id)));
                        out[p_idx].ustaw("karta", karta);
                    }
                }
                continue;
            }
            if rola_m == "user" {
                grupa_idx = None;
                // Dopisek z końca tury Hermes puszcza jako następną turę, bez rodzaju steer i czasem bez znacznika.
                let dopisek = if rodzaj == "steer" {
                    Some(c.tekst_steera(&tresc).map_err(BladCzlonka::Kontekst)?)
                } else if !prawdziwa(&rodzaj)
                    && (system::py_strip(&tresc).starts_with("[OUT-OF-BAND USER MESSAGE")
                        || tresc.contains(ZNAK_DOPISKU))
                {
                    let tekst = c.tekst_steera(&tresc).map_err(BladCzlonka::Kontekst)?;
                    (tekst != system::py_strip(&tresc)).then_some(tekst)
                } else {
                    None
                };
                if let Some(tekst_steera) = dopisek {
                    let mut nasz_steer = false;
                    for d in &dopisane {
                        if c.dopisek_w_steerze(&tresc, d).map_err(BladCzlonka::Kontekst)? {
                            nasz_steer = true;
                            break;
                        }
                    }
                    if nasz_steer {
                        continue;
                    }
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("dopisano".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tekst_steera)));
                    out.push(pozycja(pola));
                    continue;
                }
                if let Value::String(r) = &rodzaj
                    && DOSTAWY.contains(&r.as_str())
                {
                    let opis = poczatek_znakow(&tresc, 300);
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("dostawa".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                    pola.push((
                        "dostawa".to_owned(),
                        wartosc_z_par(vec![
                            ("rodzaj", Value::String(r.clone())),
                            ("opis", Value::String(opis)),
                        ]),
                    ));
                    out.push(pozycja(pola));
                    continue;
                }
                if prawdziwa(&rodzaj) {
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("system".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), systemowy(&rodzaj)));
                    out.push(pozycja(pola));
                    continue;
                }
                let mut nasz: Option<usize> = None;
                let msg_id = match pole(m, "id") {
                    Some(v) if prawdziwa(v) => jako_i64(v)?,
                    _ => 0,
                };
                if let Some(&n) = po_id.get(&msg_id) {
                    nasz = Some(n);
                }
                if nasz.is_none() && !po_sha.is_empty() {
                    let sha = sha_projekcji(&tresc);
                    let ts = ts_float(m)?;
                    let mut pasuja: Vec<usize> = Vec::new();
                    for &pidx in &po_sha {
                        let p = &przebiegi[pidx];
                        let p_sha = pole(p, "payload_sha").map(tekst_pythona).unwrap_or_default();
                        if p_sha == sha {
                            let wyslany = float_lub(pole(p, "wyslany_at"), 0.0)?;
                            if ts >= wyslany - OKNO_SHA {
                                pasuja.push(pidx);
                            }
                        }
                    }
                    nasz = pasuja
                        .iter()
                        .copied()
                        .find(|&pidx| matches!(pole(&przebiegi[pidx], "user_msg_id"), None | Some(Value::Null)));
                    if nasz.is_none() {
                        let mut najlepszy: Option<(usize, f64)> = None;
                        for &pidx in &pasuja {
                            let wyslany = float_lub(pole(&przebiegi[pidx], "wyslany_at"), 0.0)?;
                            if najlepszy.is_none_or(|(_, best)| wyslany > best) {
                                najlepszy = Some((pidx, wyslany));
                            }
                        }
                        nasz = najlepszy.map(|(pidx, _)| pidx);
                    }
                }
                if let Some(n) = nasz {
                    biezacy = Some(n);
                    if aktywny(&przebiegi[n]) && od_ponownie.is_none() {
                        od_ponownie = Some(idx);
                    }
                    if pole(&przebiegi[n], "zrodlo") == Some(&Value::String("system".to_owned()))
                        && let Some(b) = c.parsuj_budzenie(&tresc).map_err(BladCzlonka::Kontekst)?
                        && prawdziwa(&b)
                    {
                        let mut pola: Vec<(String, Value)> = vec![
                            ("id".to_owned(), Value::String(format!("b:{agent}:{m_klucz_s}"))),
                            ("rodzaj".to_owned(), Value::String("budzenie".to_owned())),
                        ];
                        pola.extend(wspolne(
                            przebiegi,
                            wpisy_id,
                            agent,
                            rola,
                            biezacy,
                            m,
                            idx,
                            &mut od_ponownie,
                        )?);
                        pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                        pola.push(("budzenie".to_owned(), b));
                        out.push(pozycja(pola));
                    }
                    continue;
                }
                biezacy = None;
                let b = c.parsuj_budzenie(&tresc).map_err(BladCzlonka::Kontekst)?;
                let b_prawda = b.as_ref().is_some_and(prawdziwa);
                let r = if b_prawda {
                    None
                } else {
                    c.rutyna_budzenie(&tresc).map_err(BladCzlonka::Kontekst)?
                };
                let r_prawda = r.as_ref().is_some_and(prawdziwa);
                if b_prawda {
                    let b = b.unwrap_or(Value::Null);
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(format!("b:{agent}:{m_klucz_s}"))),
                        ("rodzaj".to_owned(), Value::String("budzenie".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                    pola.push(("budzenie".to_owned(), b));
                    out.push(pozycja(pola));
                } else if r_prawda {
                    let r = r.unwrap_or(Value::Null);
                    let tekst_r = pole(&r, "tekst")
                        .cloned()
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "tekst"))?;
                    let nazwa_r = pole(&r, "nazwa")
                        .cloned()
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "nazwa"))?;
                    let pliki_wynik = pliki(c, &tekst_pythona(&tekst_r), plik).map_err(BladCzlonka::Kontekst)?;
                    let (pliki_val, pliki_krotka) = pliki_wynik.do_wartosci();
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("rutyna".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), tekst_r));
                    pola.push(("rutyna".to_owned(), wartosc_z_par(vec![("nazwa", nazwa_r)])));
                    pola.push(("pliki".to_owned(), pliki_val));
                    out.push(Pozycja::z_polami(pola, pliki_krotka));
                } else if pole(m, "podsumowanie").is_some_and(prawdziwa) {
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("kompresja".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push((
                        "tekst".to_owned(),
                        Value::String("Streszczenie wcześniejszej rozmowy".to_owned()),
                    ));
                    out.push(pozycja(pola));
                } else if import_ || zrodlo_truthy {
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("wlasciciel".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                    pola.push(("wpis".to_owned(), Value::Null));
                    pola.push((
                        "zrodlo".to_owned(),
                        zrodlo_obcej.map(|s| Value::String(s.to_owned())).unwrap_or(Value::Null),
                    ));
                    let mut poz = pozycja(pola);
                    if zrodlo_truthy {
                        poz.ustaw("agent", Value::Null);
                    }
                    out.push(poz);
                } else {
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz)),
                        ("rodzaj".to_owned(), Value::String("obca".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                    out.push(pozycja(pola));
                }
                continue;
            }
            if rola_m != Value::String("assistant".to_owned()) {
                continue;
            }
            if rodzaj == Value::String("failed_turn".to_owned()) {
                grupa_idx = None;
                let mut pola: Vec<(String, Value)> = vec![
                    ("id".to_owned(), Value::String(klucz)),
                    ("rodzaj".to_owned(), Value::String("blad_tury".to_owned())),
                ];
                pola.extend(wspolne(
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )?);
                pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                let mut poz = pozycja(pola);
                if let Some(b) = c.blad_tury(&tresc).map_err(BladCzlonka::Kontekst)? {
                    poz.ustaw("blad", b);
                }
                out.push(poz);
                continue;
            }
            if prawdziwa(&rodzaj) {
                let mut pola: Vec<(String, Value)> = vec![
                    ("id".to_owned(), Value::String(klucz)),
                    ("rodzaj".to_owned(), Value::String("system".to_owned())),
                ];
                pola.extend(wspolne(
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )?);
                pola.push(("tekst".to_owned(), systemowy(&rodzaj)));
                out.push(pozycja(pola));
                continue;
            }
            if pole(m, "tool_calls").is_some_and(prawdziwa) {
                if grupa_idx.is_none() {
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(klucz.clone())),
                        ("rodzaj".to_owned(), Value::String("kroki".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    out.push(pozycja(pola));
                    grupa_idx = Some(out.len() - 1);
                }
                if kroki_biezacego.as_ref().map(|(b, _)| *b) != biezacy {
                    kroki_biezacego = biezacy.map(|b| (b, kroki_przebiegu(&przebiegi[b])));
                }
                let zapisane = kroki_biezacego.as_ref().map_or(&[][..], |(_, k)| k);
                let tool_calls: Vec<Value> = match pole(m, "tool_calls") {
                    Some(Value::Array(v)) => v.clone(),
                    _ => Vec::new(),
                };
                for tc in &tool_calls {
                    if !tc.is_object() {
                        continue;
                    }
                    let nazwa = nazwa_narzedzia(tc);
                    let args_dane = args(tc);
                    let e = c.etykieta(&nazwa, &args_dane).map_err(BladCzlonka::Kontekst)?;
                    let klucz_przebiegu = biezacy
                        .and_then(|b| pole(&przebiegi[b], "id"))
                        .map(tekst_lub_pusty_val)
                        .unwrap_or_default();
                    let n = licznik_krokow.get(&klucz_przebiegu).copied().unwrap_or(0);
                    licznik_krokow.insert(klucz_przebiegu.clone(), n + 1);
                    dziennik.push(klucz_przebiegu);
                    let mut czas = Value::Null;
                    if n >= 0 && (n as usize) < zapisane.len() {
                        let zap = &zapisane[n as usize];
                        if zap.is_object() && pole(zap, "narzedzie") == Some(&Value::String(nazwa.clone())) {
                            czas = pole(zap, "czas_ms").cloned().unwrap_or(Value::Null);
                        }
                    }
                    let id_tc = pole(tc, "id").cloned().unwrap_or(Value::Null);
                    let ref_wartosc = ref_kroku(
                        "h",
                        &[
                            Value::String(agent.to_owned()),
                            Value::String(rola.to_owned()),
                            id_tc.clone(),
                        ],
                    );
                    let verb = pole(&e, "verb").cloned().unwrap_or(Value::String(nazwa.clone()));
                    let verb_en = pole(&e, "verb_en").cloned().unwrap_or(Value::String(nazwa.clone()));
                    let detail = pole(&e, "detail").cloned().unwrap_or(Value::String(String::new()));
                    let mut krok = wartosc_z_par(vec![
                        ("ts", Value::from(ts_float(m)?)),
                        ("narzedzie", Value::String(nazwa.clone())),
                        ("verb", verb),
                        ("verb_en", verb_en),
                        ("detail", detail),
                        ("czas_ms", czas),
                        ("blad", Value::Bool(false)),
                        ("podglad", Value::String(String::new())),
                        ("ref", ref_wartosc.map(Value::String).unwrap_or(Value::Null)),
                    ]);
                    if let Some(u) = c
                        .argumenty_urzadzenia(&nazwa, &args_dane)
                        .map_err(BladCzlonka::Kontekst)?
                    {
                        ustaw(&mut krok, "args", u);
                    }
                    let g_idx = grupa_idx.ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "brak grupy kroków"))?;
                    let idx_kroki =
                        if let Some(Value::Array(kroki)) = out.get_mut(g_idx).and_then(|p| p.pole_mut("kroki")) {
                            let i_k = kroki.len();
                            kroki.push(krok);
                            i_k
                        } else {
                            return Err(Blad::komunikat(Rodzaj::Nieosiagalne, "brak listy kroków").into());
                        };
                    if prawdziwa(&id_tc) {
                        let id_s = tekst_pythona(&id_tc);
                        kroki_wywolan.insert(id_s.clone(), (g_idx, idx_kroki));
                        znane.push(id_s);
                    }
                    if nazwa == "kanban_create" {
                        let tytul = pole(&args_dane, "title").map(tekst_lub_pusty_val).unwrap_or_default();
                        let assignee = pole(&args_dane, "assignee")
                            .map(tekst_lub_pusty_val)
                            .unwrap_or_default();
                        let mut pola: Vec<(String, Value)> = vec![
                            ("id".to_owned(), Value::String(format!("{klucz}:p{}", idx_kroki + 1))),
                            ("rodzaj".to_owned(), Value::String("przekazanie".to_owned())),
                        ];
                        pola.extend(wspolne(
                            przebiegi,
                            wpisy_id,
                            agent,
                            rola,
                            biezacy,
                            m,
                            idx,
                            &mut od_ponownie,
                        )?);
                        pola.push(("tekst".to_owned(), Value::String(tytul.clone())));
                        pola.push((
                            "karta".to_owned(),
                            wartosc_z_par(vec![
                                ("task_id", Value::Null),
                                ("tytul", Value::String(tytul)),
                                ("agent", Value::String(assignee)),
                            ]),
                        ));
                        let p_idx = out.len();
                        out.push(pozycja(pola));
                        if prawdziwa(&id_tc) {
                            przekazania.insert(tekst_pythona(&id_tc), p_idx);
                        }
                    }
                }
                if !system::py_strip(&tresc).is_empty() {
                    grupa_idx = None;
                    let mut pola: Vec<(String, Value)> = vec![
                        ("id".to_owned(), Value::String(format!("{klucz}:t"))),
                        ("rodzaj".to_owned(), Value::String("agent".to_owned())),
                    ];
                    pola.extend(wspolne(
                        przebiegi,
                        wpisy_id,
                        agent,
                        rola,
                        biezacy,
                        m,
                        idx,
                        &mut od_ponownie,
                    )?);
                    pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                    pola.push((
                        "tryb".to_owned(),
                        tryb_biezacego(przebiegi, wpisy_id, biezacy).unwrap_or(Value::Null),
                    ));
                    let pliki_wynik = pliki(c, &tresc, plik).map_err(BladCzlonka::Kontekst)?;
                    let (pliki_val, pliki_krotka) = pliki_wynik.do_wartosci();
                    pola.push(("pliki".to_owned(), pliki_val));
                    out.push(Pozycja::z_polami(pola, pliki_krotka));
                }
                continue;
            }
            if !system::py_strip(&tresc).is_empty() {
                grupa_idx = None;
                let mut pola: Vec<(String, Value)> = vec![
                    ("id".to_owned(), Value::String(klucz)),
                    ("rodzaj".to_owned(), Value::String("agent".to_owned())),
                ];
                pola.extend(wspolne(
                    przebiegi,
                    wpisy_id,
                    agent,
                    rola,
                    biezacy,
                    m,
                    idx,
                    &mut od_ponownie,
                )?);
                pola.push(("tekst".to_owned(), Value::String(tresc.clone())));
                pola.push((
                    "tryb".to_owned(),
                    tryb_biezacego(przebiegi, wpisy_id, biezacy).unwrap_or(Value::Null),
                ));
                let pliki_wynik = pliki(c, &tresc, plik).map_err(BladCzlonka::Kontekst)?;
                let (pliki_val, pliki_krotka) = pliki_wynik.do_wartosci();
                pola.push(("pliki".to_owned(), pliki_val));
                out.push(Pozycja::z_polami(pola, pliki_krotka));
            }
        }
    }
    if let Some(g_idx) = grupa_idx {
        let grupa_i = out[g_idx].pole("_i").and_then(|v| v.as_i64()).unwrap_or(0);
        od_ponownie = Some(match od_ponownie {
            None => grupa_i,
            Some(o) => o.min(grupa_i),
        });
    }
    if grupa_idx.is_none() {
        punkt = None;
        if let Some(last) = linia.sesje.last()
            && !matches!(&last.stan, Value::String(st) if st == "brak_sesji")
        {
            punkt = Some(Punkt {
                si: linia.sesje.len() - 1,
                j: last.wiersze.len(),
                i,
                out: out.len(),
                biezacy: id_biezacego_opt(przebiegi, biezacy),
                od_ponownie,
                skompaktowane,
                ts: ostatni_ts,
                dziennik: dziennik.len(),
                znane: znane.len(),
            });
        }
    }
    let slad = if buduj_slad {
        punkt.map(|p| {
            let mut licznik = wznow.map(|w| w.licznik.clone()).unwrap_or_default();
            for kl in dziennik.iter().take(p.dziennik) {
                *licznik.entry(kl.clone()).or_insert(0) += 1;
            }
            let mut wywolania = stare_id;
            for id in znane.iter().take(p.znane) {
                wywolania.insert(id.clone());
            }
            Wznow {
                si: p.si,
                j: p.j,
                i: p.i,
                out: p.out + wznow.map(|w| w.out).unwrap_or(0),
                biezacy: p.biezacy,
                od_ponownie: p.od_ponownie,
                skompaktowane: p.skompaktowane,
                ts: p.ts,
                licznik,
                wywolania,
            }
        })
    } else {
        None
    };
    let inf = wartosc_z_par(vec![
        ("koniec", Value::from(i)),
        ("od_ponownie", od_ponownie.map(Value::from).unwrap_or(Value::Null)),
        ("skompaktowane", Value::from(skompaktowane)),
    ]);
    Ok((out, inf, slad))
}

/// `_czlonek` bez wznowienia.
pub(crate) fn czlonek<C: Kontekst>(
    c: &mut C,
    wejscie: CzlonekWejscie<'_, C::Klucz>,
) -> Result<(Vec<Pozycja>, Value), C::Blad> {
    match czlonek_wewnatrz(c, wejscie, None, false) {
        Ok((out, inf, _)) => Ok((out, inf)),
        Err(BladCzlonka::Kontekst(e)) => Err(e),
        Err(BladCzlonka::BezWznowienia) => {
            Err(Blad::komunikat(Rodzaj::Nieosiagalne, "wznowienie bez wznowienia").into())
        }
    }
}

/// Te same wiersze: ten sam obiekt z pamięci odczytu albo równe wartości.
fn te_same(a: &Arc<Vec<Wiersz>>, b: &Arc<Vec<Wiersz>>) -> bool {
    Arc::ptr_eq(a, b) || a == b
}

/// Kroki przebiegu: lista albo jej zapis JSON (`przebiegi_osi` trzyma zapis, bo rozpakowane kroki zajmują wielokrotnie
/// więcej, a potrzebne są tylko przy liczeniu pozycji).
fn kroki_przebiegu(p: &Value) -> Cow<'_, [Value]> {
    match pole(p, "kroki") {
        Some(Value::Array(a)) => Cow::Borrowed(a),
        Some(Value::String(s)) => match jarvo_fundament::json::loads(s) {
            Ok(Value::Array(a)) => Cow::Owned(a),
            _ => Cow::Borrowed(&[]),
        },
        _ => Cow::Borrowed(&[]),
    }
}

/// Czy przebieg na pewno nie dotyczy wierszy sprzed granicy wznowienia: jeszcze nie wysłany albo wysłany po niej.
fn po_granicy(p: &Value, granica: &Wznow) -> bool {
    let jest = |klucz| pole(p, klucz).is_some_and(|v| !v.is_null());
    let wyslany_po = || {
        pole(p, "wyslany_at")
            .and_then(Value::as_f64)
            .is_some_and(|ts| ts - OKNO_SHA > granica.ts)
    };
    !pole(p, "dopisany_do").is_some_and(prawdziwa) && (!jest("wyslany_at") && !jest("user_msg_id") || wyslany_po())
}

/// Przebiegi, przy których pozycje sprzed granicy wznowienia zostają takie same: doszły albo zmieniły się tylko
/// przebiegi zza granicy, a w tym, który trwa, tylko kroki policzone już za nią.
fn te_same_przed_granica(stare: &[Wiersz], nowe: &[Wiersz], granica: &Wznow) -> bool {
    let id = |p: &Value| pole(p, "id").map(tekst_lub_pusty_val).unwrap_or_default();
    let bez_krokow = |p: &Value, q: &Value| match (p, q) {
        (Value::Object(p), Value::Object(q)) => {
            p.len() == q.len() && p.iter().all(|(k, v)| k == "kroki" || q.get(k) == Some(v))
        }
        _ => false,
    };
    let te_same_kroki = |p: &Value, q: &Value| {
        let ile = granica.licznik.get(&id(q)).map_or(0, |n| *n as usize);
        let (stare, nowe) = (kroki_przebiegu(p), kroki_przebiegu(q));
        (0..ile).all(|n| stare.get(n) == nowe.get(n))
    };
    let znane: HashMap<String, &Wiersz> = stare.iter().map(|p| (id(p), p)).collect();
    let mut wspolnych = 0;
    let zgodne = nowe.iter().all(|q| match znane.get(&id(q)) {
        Some(p) => {
            wspolnych += 1;
            *p == q || bez_krokow(p, q) && te_same_kroki(p, q) || po_granicy(p, granica) && po_granicy(q, granica)
        }
        None => po_granicy(q, granica),
    });
    zgodne && wspolnych == stare.len()
}

fn ta_sama_sesje<K: PartialEq>(stara: &[SesjaCache<K>], nowe: &[SesjaLinii<K>]) -> bool {
    if stara.len() != nowe.len() {
        return false;
    }
    for (old, s) in stara.iter().zip(nowe.iter()) {
        if old.sesja_id != s.sesja_id || old.stan != s.stan || old.id_wierszy != s.id_wierszy {
            return false;
        }
    }
    true
}

/// `_ta_sama_linia(stara, linia)`: czy linia czytnika jest ta sama co zapamiętana.
fn ta_sama_linia<K: PartialEq>(stara: &[SesjaCache<K>], linia: &Linia<K>) -> bool {
    ta_sama_sesje(stara, &linia.sesje)
}

/// `_tylko_dopisek(stara, linia)`: te same sesje, a ostatnia ma stare wiersze na początku i najwyżej nowe na końcu.
fn tylko_dopisek<K: PartialEq>(stara: &[SesjaCache<K>], linia: &Linia<K>) -> bool {
    if linia.sesje.is_empty() || stara.len() != linia.sesje.len() {
        return false;
    }
    let (old, s) = match (stara.last(), linia.sesje.last()) {
        (Some(o), Some(s)) => (o, s),
        _ => return false,
    };
    if !ta_sama_sesje(&stara[..stara.len() - 1], &linia.sesje[..linia.sesje.len() - 1]) {
        return false;
    }
    if old.sesja_id != s.sesja_id {
        return false;
    }
    if !matches!(&old.stan, Value::String(st) if st == "ok") || !matches!(&s.stan, Value::String(st) if st == "ok") {
        return false;
    }
    if s.wiersze.len() < old.wiersze_id.len() {
        return false;
    }
    old.wiersze_id.iter().zip(s.wiersze_id.iter()).all(|(a, b)| a == b)
}

fn apply_nadpisz(pozycje: &mut [Pozycja], nadpisz: Option<&Value>) {
    if let Some(Value::Object(n)) = nadpisz
        && !n.is_empty()
    {
        for p in pozycje.iter_mut() {
            for (k, v) in n {
                p.ustaw(k, v.clone());
            }
        }
    }
}

/// `_ogon`: sam ogon, gdy linia różni się od zapamiętanej tylko dopiskiem; inaczej całość.
#[allow(clippy::too_many_arguments)]
fn ogon<C: Kontekst>(
    c: &mut C,
    stary: Option<&WpisCache<C::Klucz>>,
    agent: &str,
    rola: &str,
    linia: &Linia<C::Klucz>,
    przebiegi: &Arc<Vec<Wiersz>>,
    wpisy_id: &WpisyId<'_>,
    wpisy_lista: &Arc<Vec<Wiersz>>,
    obiekty: &[C::Klucz; 4],
    wartosci: &[Value; 2],
    nadpisz: Option<&Value>,
    import_: bool,
    zrodlo_obcej: Option<&str>,
) -> WynikOgon<C::Blad> {
    let w = stary.and_then(|j| j.wznow.as_ref());
    let mozliwy = w.is_some()
        && c.wiersze_niezmienne()
        && stary.is_some_and(|j| {
            j.obiekty.as_slice() == obiekty.as_slice()
                && j.wartosci.as_slice() == wartosci.as_slice()
                && w.is_some_and(|w| te_same_przed_granica(&j.przebiegi, przebiegi, w))
                && wpisy_lista.starts_with(&j.wpisy)
                && tylko_dopisek(&j.linia, linia)
        });
    if mozliwy && let Some(w) = w {
        let wejscie = CzlonekWejscie {
            agent,
            rola,
            linia,
            przebiegi,
            wpisy_id,
            import_,
            zrodlo_obcej,
            plik: PlikArg::Odlozone,
        };
        match czlonek_wewnatrz(c, wejscie, Some(w), true) {
            Ok((mut ogon, inf, slad)) => {
                apply_nadpisz(&mut ogon, nadpisz);
                let stara_pozycje = stary.map(|j| j.pozycje.as_slice()).unwrap_or(&[]);
                let pref = w.out.min(stara_pozycje.len());
                let mut wynik = Vec::with_capacity(pref + ogon.len());
                wynik.extend_from_slice(&stara_pozycje[..pref]);
                wynik.extend(zwarte(&ogon, Blok::spakowany));
                return Ok((wynik, inf, slad));
            }
            Err(BladCzlonka::BezWznowienia) => {}
            Err(BladCzlonka::Kontekst(e)) => return Err(e),
        }
    }
    let wejscie = CzlonekWejscie {
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        import_,
        zrodlo_obcej,
        plik: PlikArg::Odlozone,
    };
    let (mut pozycje, inf, slad) = match czlonek_wewnatrz(c, wejscie, None, true) {
        Ok(v) => v,
        Err(BladCzlonka::Kontekst(e)) => return Err(e),
        Err(BladCzlonka::BezWznowienia) => {
            return Err(Blad::komunikat(Rodzaj::Nieosiagalne, "wznowienie bez wznowienia").into());
        }
    };
    apply_nadpisz(&mut pozycje, nadpisz);
    Ok((zwarte(&pozycje, Blok::spakowany), inf, slad))
}

/// `_wydanie(agent, rola, ...)`: wynik `_czlonek` z pamięci procesu, gdy dane wejściowe są te same.
#[allow(clippy::too_many_arguments)]
pub(crate) fn wydanie<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    agent: &str,
    rola: &str,
    linia: &Linia<C::Klucz>,
    przebiegi: &Arc<Vec<Wiersz>>,
    wpisy_id: &WpisyId<'_>,
    wid: &str,
    wpisy_lista: &Arc<Vec<Wiersz>>,
    nadpisz: Option<&Value>,
    import_: bool,
    zrodlo_obcej: Option<&str>,
) -> Result<(Arc<Vec<Zwarta>>, Value), C::Blad> {
    if !c.linie_niezmienne() {
        let wejscie = CzlonekWejscie {
            agent,
            rola,
            linia,
            przebiegi,
            wpisy_id,
            import_,
            zrodlo_obcej,
            plik: PlikArg::Odlozone,
        };
        let (mut pozycje, inf) = czlonek(c, wejscie)?;
        apply_nadpisz(&mut pozycje, nadpisz);
        return Ok((Arc::new(zwarte(&pozycje, Blok::surowy)), inf));
    }
    let slot = (wid.to_owned(), agent.to_owned(), rola.to_owned());
    let obiekty = c.id_obiekty()?;
    let wartosci = [
        Value::Bool(import_),
        zrodlo_obcej.map(|s| Value::String(s.to_owned())).unwrap_or(Value::Null),
    ];
    let mut stary = {
        let mut guard = zablokuj(&pamieci.czlonkowie, c)?;
        guard.zabierz(&slot)
    };
    let zgodny = stary.as_ref().is_some_and(|j| {
        j.obiekty == obiekty
            && j.wartosci.as_slice() == wartosci.as_slice()
            && ta_sama_linia(&j.linia, linia)
            && te_same(&j.przebiegi, przebiegi)
            && te_same(&j.wpisy, wpisy_lista)
    });
    if zgodny && let Some(j) = stary.take() {
        let wynik = (j.pozycje.clone(), j.inf.clone());
        {
            let bajty = j.bajty();
            zablokuj(&pamieci.czlonkowie, c)?.zapisz(slot.clone(), j, bajty);
        }
        return Ok(wynik);
    }
    match ogon(
        c,
        stary.as_ref(),
        agent,
        rola,
        linia,
        przebiegi,
        wpisy_id,
        wpisy_lista,
        &obiekty,
        &wartosci,
        nadpisz,
        import_,
        zrodlo_obcej,
    ) {
        Ok((pozycje, inf, slad)) => {
            let pozycje = Arc::new(pozycje);
            let nowy = WpisCache {
                obiekty,
                wartosci,
                przebiegi: przebiegi.clone(),
                wpisy: wpisy_lista.clone(),
                linia: linia.sesje.iter().map(SesjaCache::z_linii).collect(),
                pozycje: pozycje.clone(),
                inf: inf.clone(),
                wznow: slad,
            };
            {
                let bajty = nowy.bajty();
                zablokuj(&pamieci.czlonkowie, c)?.zapisz(slot, nowy, bajty);
            }
            Ok((pozycje, inf))
        }
        Err(e) => {
            if let Some(j) = stary {
                let bajty = j.bajty();
                let _ = zablokuj(&pamieci.czlonkowie, c).map(|mut guard| guard.zapisz(slot, j, bajty));
            }
            Err(e)
        }
    }
}

/// Pozycje sesji omp z pamięci procesu, gdy sesja, tury i dopiski są te same.
fn os_omp<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    wid: &str,
    r: &Value,
    os: &Arc<Value>,
    tury: Vec<TuraTla>,
    dopisane: Vec<(String, String)>,
) -> Result<Arc<Vec<Zwarta>>, C::Blad> {
    let (utajnij, agent) = (c.utajnij_klucz(), pole(r, "klucz").cloned());
    if let Some(j) = zablokuj(&pamieci.omp, c)?.pobierz(&wid.to_owned())
        && Arc::ptr_eq(&j.os, os)
        && (&j.utajnij, &j.agent) == (&utajnij, &agent)
        && (&j.tury, &j.dopisane) == (&tury, &dopisane)
    {
        return Ok(j.pozycje.clone());
    }
    let pozycje = Arc::new(zwarte(&pozycje_omp(c, pamieci, r, os, &tury, &dopisane)?, Blok::surowy));
    let bajty = rozmiar(os) + bajty_zwartych(&pozycje);
    let nowa = OsOmp {
        utajnij,
        agent,
        os: os.clone(),
        tury,
        dopisane,
        pozycje: pozycje.clone(),
    };
    zablokuj(&pamieci.omp, c)?.zapisz(wid.to_owned(), nowa, bajty);
    Ok(pozycje)
}

/// `pozycje_omp(r, os_, utajnij, tury, dopisane)`: oś sesji omp jako pozycje osi.
pub(crate) fn pozycje_omp<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    r: &Value,
    os_: &Value,
    tury: &[TuraTla],
    dopisane: &[(String, String)],
) -> Result<Vec<Pozycja>, C::Blad> {
    let mut out = Vec::new();
    let agent_val = pole(r, "klucz")
        .cloned()
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "klucz"))?;
    let agent = tekst_pythona(&agent_val);
    let mut tura: Vec<String> = Vec::new();
    let mut tura_ts: f64 = 0.0;
    let mut tla: Vec<TuraTla> = tury.to_vec();
    tla.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    let starty: Vec<f64> = tla.iter().map(|t| t.0).collect();
    let wpisy_os = tablica(pole(os_, "wpisy"));
    for (i, e) in wpisy_os.iter().enumerate() {
        if !e.is_object() {
            continue;
        }
        let id_e = pole(e, "id").cloned().unwrap_or(Value::Null);
        let ts = czas(pole(e, "czas").unwrap_or(&Value::Null));
        let mut wsp: Vec<(String, Value)> = vec![
            (
                "id".to_owned(),
                Value::String(format!("o:{agent}:{}", tekst_pythona(&id_e))),
            ),
            ("ts".to_owned(), Value::from(ts)),
            ("agent".to_owned(), agent_val.clone()),
            ("rola".to_owned(), Value::String("rozmowa".to_owned())),
            (
                "_i".to_owned(),
                match pole(e, "n") {
                    Some(Value::Number(n)) if n.is_i64() || n.is_u64() => Value::from(jako_i64(pole(e, "n").unwrap())?),
                    _ => Value::from(i as i64),
                },
            ),
        ];
        let typ = pole(e, "typ").cloned().unwrap_or(Value::Null);
        if let Some(silnik) = pole(e, "silnik")
            && prawdziwa(silnik)
        {
            let czesci = [
                tekst_pythona(silnik),
                pole(e, "model").map(tekst_lub_pusty_val).unwrap_or_default(),
            ];
            let tekst: String = czesci
                .iter()
                .filter(|s| !s.is_empty())
                .cloned()
                .collect::<Vec<_>>()
                .join(" ");
            wsp.push(("silnik".to_owned(), Value::String(tekst)));
        }
        if typ == Value::String("uzytkownik".to_owned()) {
            tura = tablica(pole(e, "klucze")).iter().map(tekst_pythona).collect();
            tura_ts = ts;
            if !dopisane.is_empty() {
                let mut nowa: Vec<String> = Vec::new();
                let mut widziane = HashSet::new();
                for k in &tura {
                    if let Some((_, v)) = dopisane.iter().find(|(kk, _)| kk == k)
                        && widziane.insert(v.clone())
                    {
                        nowa.push(v.clone());
                    }
                }
                for k in &tura {
                    if widziane.insert(k.clone()) {
                        nowa.push(k.clone());
                    }
                }
                tura = nowa;
            }
            let bloki: Vec<Value> = match pole(e, "bloki") {
                Some(Value::Array(v)) if !v.is_empty() => v.clone(),
                _ => vec![wartosc_z_par(vec![
                    ("zrodlo", pole(e, "zrodlo").cloned().unwrap_or(Value::Null)),
                    ("tekst", pole(e, "tekst").cloned().unwrap_or(Value::Null)),
                ])],
            };
            for (j, b) in bloki.iter().enumerate() {
                if !b.is_object() {
                    continue;
                }
                if matches!(pole(b, "zrodlo"), Some(Value::String(s)) if s == "panel" || s == "limit") {
                    continue;
                }
                let tekst = pole(b, "tekst").map(tekst_lub_pusty_val).unwrap_or_default();
                let zrodlo = pole(b, "zrodlo")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "terminal".to_owned());
                let id_wsp = wsp
                    .iter()
                    .find(|(k, _)| k == "id")
                    .map(|(_, v)| tekst_pythona(v))
                    .unwrap_or_default();
                let id_poz = if j == 0 { id_wsp } else { format!("{id_wsp}:{j}") };
                let mut pola: Vec<(String, Value)> = vec![
                    ("rodzaj".to_owned(), Value::String("wlasciciel".to_owned())),
                    ("tekst".to_owned(), Value::String(tekst)),
                    ("wpis".to_owned(), Value::Null),
                    ("zrodlo".to_owned(), Value::String(zrodlo)),
                ];
                for (k, v) in &wsp {
                    let wartosc = match k.as_str() {
                        "agent" => Value::Null,
                        "id" => Value::String(id_poz.clone()),
                        _ => v.clone(),
                    };
                    pola.push((k.clone(), wartosc));
                }
                out.push(pozycja(pola));
            }
            continue;
        }
        let nr = starty.partition_point(|&s| s <= ts) as i64 - 1;
        let w_turze = if nr >= 0 {
            let t = &tla[nr as usize];
            t.1.is_none_or(|koniec| ts <= koniec)
        } else {
            false
        };
        if w_turze {
            let t = &tla[nr as usize];
            let dopiski: Vec<String> = if tura_ts >= t.0 { tura.clone() } else { Vec::new() };
            let ostatni = dopiski.last().cloned().unwrap_or_else(|| t.2.clone());
            let mut przebiegi = vec![t.2.clone()];
            for d in &dopiski {
                if !przebiegi.contains(d) {
                    przebiegi.push(d.clone());
                }
            }
            wsp.push(("przebieg_id".to_owned(), Value::String(ostatni)));
            wsp.push((
                "przebiegi".to_owned(),
                Value::Array(przebiegi.into_iter().map(Value::String).collect()),
            ));
        } else if !tura.is_empty() {
            wsp.push((
                "przebieg_id".to_owned(),
                Value::String(tura.last().cloned().unwrap_or_default()),
            ));
            wsp.push((
                "przebiegi".to_owned(),
                Value::Array(tura.iter().cloned().map(Value::String).collect()),
            ));
        }
        if typ == Value::String("asystent".to_owned()) {
            let mut pola: Vec<(String, Value)> = vec![
                ("rodzaj".to_owned(), Value::String("agent".to_owned())),
                (
                    "tekst".to_owned(),
                    Value::String(pole(e, "tekst").map(tekst_lub_pusty_val).unwrap_or_default()),
                ),
                (
                    "czeka_na_tak".to_owned(),
                    Value::Bool(pole(e, "czeka_na_tak").is_some_and(prawdziwa)),
                ),
            ];
            if pole(e, "oddane").is_some_and(prawdziwa) {
                pola.push(("oddane".to_owned(), Value::Bool(true)));
            }
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        } else if typ == Value::String("kroki".to_owned()) {
            let mut kroki_out = Vec::new();
            for k in tablica(pole(e, "kroki")) {
                if !k.is_object() {
                    continue;
                }
                let nazwa = pole(k, "nazwa")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let slowo = c.tool_label(&nazwa)?;
                let verb = pole(&slowo, "verb")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "verb"))?;
                let verb_en = pole(&slowo, "verb_en")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "verb_en"))?;
                let intencja_txt = pole(k, "intencja").map(tekst_lub_pusty_val).unwrap_or_default();
                let detail = intencja(c, pamieci, &intencja_txt)?;
                let ref_w = ref_kroku(
                    "o",
                    &[
                        pole(k, "wpis").cloned().unwrap_or(Value::Null),
                        pole(k, "id").cloned().unwrap_or(Value::Null),
                    ],
                );
                // krok ma godzinę swojej wiadomości; grupa kroków z kilku wiadomości nie nadaje wszystkim pierwszej
                let ts_kroku = match pole(k, "czas").filter(|v| prawdziwa(v)) {
                    Some(v) => czas(v),
                    None => ts,
                };
                let mut krok = wartosc_z_par(vec![
                    ("ts", Value::from(ts_kroku)),
                    ("narzedzie", Value::String(nazwa)),
                    ("verb", verb),
                    ("verb_en", verb_en),
                    ("detail", Value::String(detail)),
                    ("czas_ms", Value::Null),
                    ("blad", Value::Bool(false)),
                    ("podglad", Value::String(String::new())),
                    ("ref", ref_w.map(Value::String).unwrap_or(Value::Null)),
                ]);
                if let Some(Value::Object(args_k)) = pole(k, "args") {
                    ustaw(&mut krok, "args", Value::Object(args_k.clone()));
                }
                kroki_out.push(krok);
            }
            let mut pola: Vec<(String, Value)> = vec![
                ("rodzaj".to_owned(), Value::String("kroki".to_owned())),
                ("kroki".to_owned(), Value::Array(kroki_out)),
            ];
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        } else if typ == Value::String("streszczenie".to_owned()) {
            let przed = int_lub_zero(pole(e, "przed"))?;
            let po = int_lub_zero(pole(e, "po"))?;
            let mut pola: Vec<(String, Value)> = vec![
                ("rodzaj".to_owned(), Value::String("kompresja".to_owned())),
                (
                    "tekst".to_owned(),
                    Value::String("Streszczenie wcześniejszej rozmowy".to_owned()),
                ),
                (
                    "tokeny".to_owned(),
                    wartosc_z_par(vec![("przed", Value::from(przed)), ("po", Value::from(po))]),
                ),
            ];
            pola.extend(wsp.clone());
            out.push(pozycja(pola));
        }
    }
    Ok(out)
}

/// Sesja omp spoza rozmów (podagent, praca w tle) jako gotowe pozycje osi.
pub fn pozycje_sesji_omp<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    os_: &Value,
    plik: PlikArg,
) -> Result<Vec<Value>, C::Blad> {
    let r = wartosc_z_par(vec![("klucz", Value::String("praca".to_owned()))]);
    let zwarte = zwarte(&pozycje_omp(c, pamieci, &r, os_, &[], &[])?, Blok::surowy);
    let strona: Vec<(&str, &Zwarta)> = zwarte.iter().map(|p| ("praca", p)).collect();
    gotowa_strona(c, pamieci, &strona, plik)
}

/// `_scal(zr)`: scalanie k-drożne źródeł po czasie następnej pozycji.
pub(crate) fn scal_listy(zr: &[(String, Arc<Vec<Zwarta>>)]) -> Result<Vec<(&str, &Zwarta)>, Blad> {
    let mut idx = vec![0usize; zr.len()];
    let mut out = Vec::with_capacity(zr.iter().map(|(_, pozycje)| pozycje.len()).sum());
    loop {
        let mut wybrany: Option<(usize, f64)> = None;
        for (s, (_, pozycje)) in zr.iter().enumerate() {
            let Some(p) = pozycje.get(idx[s]) else { continue };
            let ts = p.ts.ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
            if wybrany.is_none_or(|(_, najwczesniej)| ts < najwczesniej) {
                wybrany = Some((s, ts));
            }
        }
        let Some((s, _)) = wybrany else { break };
        out.push((zr[s].0.as_str(), &zr[s].1[idx[s]]));
        idx[s] += 1;
    }
    Ok(out)
}

/// `_gotowa_strona(strona, plik, utajnij)`: kopie pozycji tylko dla zwracanej strony.
pub(crate) fn gotowa_strona<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    strona: &[(&str, &Zwarta)],
    plik: PlikArg,
) -> Result<Vec<Value>, C::Blad> {
    let mut out = Vec::with_capacity(strona.len());
    let mut partie = Rozpakowane::default();
    for (_, p) in strona {
        let p = p.rozpakuj(&mut partie);
        let pliki_krotka = p.pliki_krotka();
        let pola = Arc::unwrap_or_clone(p.pola);
        let mut poz = Map::with_capacity(pola.len());
        let mut kroki_we = Vec::new();
        for (k, v) in pola {
            if k == "kroki" {
                poz.insert(k, Value::Null);
                if let Value::Array(a) = v {
                    kroki_we = a;
                }
            } else if !k.starts_with('_') {
                poz.insert(k, v);
            }
        }
        let mut kroki_out = Vec::with_capacity(kroki_we.len());
        for k in kroki_we {
            let mut kd = match k {
                Value::Object(m) => m,
                _ => Map::new(),
            };
            if let Some(wynik) = kd.get("_wynik").cloned() {
                let podglad_txt = podglad(c, pamieci, &tekst_pythona(&wynik))?;
                let mut nowy = Map::new();
                for (klucz, wartosc) in kd {
                    if klucz == "_wynik" {
                        continue;
                    }
                    if klucz == "podglad" {
                        nowy.insert(klucz, Value::String(podglad_txt.clone()));
                    } else {
                        nowy.insert(klucz, wartosc);
                    }
                }
                if !nowy.contains_key("podglad") {
                    nowy.insert("podglad".to_owned(), Value::String(podglad_txt));
                }
                kd = nowy;
            }
            kroki_out.push(Value::Object(kd));
        }
        poz.insert("kroki".to_owned(), Value::Array(kroki_out));
        let pliki_old = poz
            .get_mut("pliki")
            .map(Value::take)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "pliki"))?;
        let pliki_new = rozwiaz_pliki(c, &pliki_old, pliki_krotka, plik)?;
        poz.insert("pliki".to_owned(), Value::Array(pliki_new));
        out.push(Value::Object(poz));
    }
    Ok(out)
}

/// Czy przebieg jest w toku: pole `aktywny` od wywołującego albo stan.
fn aktywny(p: &Value) -> bool {
    match pole(p, "aktywny") {
        Some(v) => prawdziwa(v),
        None => matches!(pole(p, "stan"), Some(Value::String(s)) if AKTYWNE_STANY.contains(&s.as_str())),
    }
}

/// Wynik `zrodla` (słowniki `zrodla` i `info`, pokolenie `g`, błędy członków).
#[derive(Debug)]
pub(crate) struct ZrodlaWynik {
    pub zrodla: Vec<(String, Arc<Vec<Zwarta>>)>,
    pub info: Vec<(String, Value)>,
    pub g: i64,
    pub bledy: Vec<Value>,
}

fn info_pobierz<'a>(inf: &'a Value, klucz: &str) -> Option<&'a Value> {
    pole(inf, klucz)
}

fn info_od_ponownie(inf: &Value) -> Result<Option<i64>, Blad> {
    match info_pobierz(inf, "od_ponownie") {
        Some(v) if !v.is_null() => Ok(Some(jako_i64(v)?)),
        _ => Ok(None),
    }
}

fn info_koniec(inf: &Value) -> Result<i64, Blad> {
    info_pobierz(inf, "koniec")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "koniec"))
        .and_then(jako_i64)
}

fn info_skompaktowane(inf: &Value) -> Result<i64, Blad> {
    info_pobierz(inf, "skompaktowane").map(jako_i64).unwrap_or(Ok(0))
}

/// `zrodla(db, czytnik, wid, ...)`: źródła osi i informacje do kursora.
pub(crate) fn zrodla<C: Kontekst>(c: &mut C, pamieci: &Pamieci<C::Klucz>, wid: &str) -> Result<ZrodlaWynik, C::Blad> {
    let watek = c.watek(wid)?.filter(prawdziwa).unwrap_or_else(pusty);
    let wpisy_osi = c.wpisy_db(wid, 10_000)?;
    let wpisy_lista = &wpisy_osi.lista;
    let przebiegi = c.przebiegi_db(wid)?;
    if przebiegi.iter().any(|p| pole(p, "stan").is_none()) {
        return Err(Blad::komunikat(Rodzaj::BrakKlucza, "stan").into());
    }
    let wpisy_id = WpisyId::nowy(wpisy_lista)?;
    let pozycje_w = pozycje_wpisow(c, &wpisy_osi)?;
    let koniec_w = pozycje_w.last().map(Zwarta::numer).transpose()?.map_or(0, |nr| nr + 1);
    let mut out_zrodla = vec![("w".to_owned(), pozycje_w)];
    let mut out_info: Vec<(String, Value)> = vec![(
        "w".to_owned(),
        wartosc_z_par(vec![
            ("koniec", Value::from(koniec_w)),
            ("od_ponownie", Value::Null),
            ("skompaktowane", Value::from(0i64)),
        ]),
    )];
    let mut g: i64 = 0;
    let mut bledy: Vec<Value> = Vec::new();
    if pole(&watek, "zaplecze") == Some(&Value::String("omp".to_owned())) {
        let r = c.rozmowca_watku(wid)?;
        let os_ = c.omp_os(r.as_ref())?;
        if let Some(blad_val) = pole(&os_, "blad").filter(|v| prawdziwa(v)) {
            let agent = r
                .as_ref()
                .and_then(|r| pole(r, "klucz"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| "omp".to_owned());
            bledy.push(wartosc_z_par(vec![
                ("agent", Value::String(agent)),
                ("blad", Value::String(tekst_pythona(blad_val))),
            ]));
        } else {
            let mut tury: Vec<TuraTla> = Vec::new();
            for p in przebiegi.iter() {
                let lancuch = pole(p, "lancuch_id").map(tekst_lub_pusty_val).unwrap_or_default();
                let zrodlo = pole(p, "zrodlo") == Some(&Value::String("system".to_owned()));
                let wpis_id_p = pole(p, "wpis_id").is_some_and(prawdziwa);
                if lancuch.starts_with("tura:") && zrodlo && !wpis_id_p {
                    let start_val = match pole(p, "przyjety_at").filter(|v| prawdziwa(v)) {
                        Some(v) => v.clone(),
                        None => pole(p, "utworzony_at")
                            .cloned()
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?,
                    };
                    let start = jako_f64(&start_val)?;
                    let aktywny = aktywny(p);
                    let koniec = if aktywny {
                        None
                    } else {
                        match pole(p, "zakonczony_at") {
                            Some(v) if !v.is_null() => Some(jako_f64(v)?),
                            _ => None,
                        }
                    };
                    let id = pole(p, "id")
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))
                        .map(tekst_pythona)?;
                    tury.push((start, koniec, id));
                }
            }
            let mut dopisane: Vec<(String, String)> = Vec::new();
            for p in przebiegi.iter() {
                let wpis_id_p = pole(p, "wpis_id").map(tekst_lub_pusty_val).unwrap_or_default();
                let cel = wpisy_id
                    .pobierz(&wpis_id_p)
                    .filter(|w| prawdziwa(w))
                    .and_then(|w| pole(w, "dane"))
                    .filter(|d| prawdziwa(d))
                    .and_then(|d| pole(d, "dopisane_do"))
                    .filter(|v| prawdziwa(v));
                if let Some(cel) = cel {
                    let pid = pole(p, "id").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
                    if cel != pid {
                        dopisane.push((tekst_pythona(pid), tekst_pythona(cel)));
                    }
                }
            }
            let aktualne: Vec<usize> = przebiegi
                .iter()
                .enumerate()
                .filter(|(_, p)| {
                    matches!(
                        pole(p, "stan"),
                        Some(Value::String(s))
                            if s == "pracuje" || s == "czeka_na_zgode" || s == "zatrzymywanie"
                    )
                })
                .map(|(i, _)| i)
                .collect();
            if aktualne.len() == 1 {
                let cel = &przebiegi[aktualne[0]];
                let od_val = match pole(cel, "przyjety_at").filter(|v| prawdziwa(v)) {
                    Some(v) => v.clone(),
                    None => pole(cel, "utworzony_at")
                        .cloned()
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?,
                };
                let od = jako_f64(&od_val)?;
                let cel_agent = pole(cel, "agent").filter(|v| !v.is_null()).cloned();
                let cel_id = pole(cel, "id")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))
                    .map(tekst_pythona)?;
                for p in przebiegi.iter() {
                    let wlaczony = pole(p, "stan") == Some(&Value::String("wlaczony".to_owned()));
                    let ten_agent = pole(p, "agent").filter(|v| !v.is_null()).cloned() == cel_agent;
                    let koniec_val = match pole(p, "zakonczony_at").filter(|v| prawdziwa(v)) {
                        Some(v) => v.clone(),
                        None => pole(p, "utworzony_at")
                            .cloned()
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))?,
                    };
                    let koniec_ok = jako_f64(&koniec_val)? >= od;
                    if wlaczony && ten_agent && koniec_ok {
                        let pid = pole(p, "id")
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))
                            .map(tekst_pythona)?;
                        if !dopisane.iter().any(|(k, _)| k == &pid) {
                            dopisane.push((pid, cel_id.clone()));
                        }
                    }
                }
            }
            let pozycje = os_omp(
                c,
                pamieci,
                wid,
                r.as_ref().unwrap_or(&Value::Null),
                &os_,
                tury,
                dopisane,
            )?;
            let ost = match pole(&os_, "wpisy") {
                Some(Value::Array(v)) if !v.is_empty() => v.last().cloned().unwrap_or_else(pusty),
                _ => pusty(),
            };
            let koniec = pozycje.iter().filter_map(|p| p.nr).map(|i| i + 1).max().unwrap_or(0);
            let od_ponownie = if pole(&ost, "typ") == Some(&Value::String("kroki".to_owned()))
                && matches!(pole(&ost, "n"), Some(Value::Number(n)) if n.is_i64() || n.is_u64())
            {
                Some(jako_i64(pole(&ost, "n").unwrap())?)
            } else {
                None
            };
            out_zrodla.push(("omp".to_owned(), pozycje));
            out_info.push((
                "omp".to_owned(),
                wartosc_z_par(vec![
                    ("koniec", Value::from(koniec)),
                    ("skompaktowane", Value::from(0i64)),
                    ("pelny", Value::Bool(pole(&os_, "pelny").is_some_and(prawdziwa))),
                    ("od_ponownie", od_ponownie.map(Value::from).unwrap_or(Value::Null)),
                ]),
            ));
        }
        return Ok(ZrodlaWynik {
            zrodla: out_zrodla,
            info: out_info,
            g: 0,
            bledy,
        });
    }
    let czlonkowie = c.czlonkowie(wid)?;
    for cz in &czlonkowie {
        let agent = pole(cz, "agent")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))
            .map(tekst_pythona)?;
        let rola = pole(cz, "rola")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rola"))
            .map(tekst_pythona)?;
        let sesje_dane = c.sesje_watku(wid, &agent, &rola)?;
        let sesje: Vec<String> = sesje_dane
            .iter()
            .map(|s| {
                pole(s, "sesja_id")
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "sesja_id"))
                    .map(tekst_pythona)
            })
            .collect::<Result<_, _>>()?;
        if sesje.is_empty() {
            continue;
        }
        let linia = match c.linia(&agent, &sesje) {
            Ok(l) => l,
            Err(BladCzytnika::Wartosc) => continue,
            Err(BladCzytnika::Runtime(nazwa)) => {
                bledy.push(wartosc_z_par(vec![
                    ("agent", Value::String(agent.clone())),
                    ("blad", Value::String(nazwa)),
                ]));
                continue;
            }
            Err(BladCzytnika::Inny(e)) => return Err(e),
        };
        let klucz = format!("{agent}:{rola}");
        let import_ = pole(&watek, "rodzaj") == Some(&Value::String("import".to_owned()));
        let zrodlo_obcej = if pole(&watek, "rozmowca").is_some_and(prawdziwa) {
            Some("telegram")
        } else {
            None
        };
        let (pozycje, inf) = wydanie(
            c,
            pamieci,
            &agent,
            &rola,
            &linia,
            &przebiegi,
            &wpisy_id,
            wid,
            wpisy_lista,
            None,
            import_,
            zrodlo_obcej,
        )?;
        g += info_skompaktowane(&inf)?;
        out_zrodla.push((klucz.clone(), pozycje));
        out_info.push((klucz, inf));
    }
    let sesje_l_dane = c.sesje_watku(wid, "jarvo-lekki", "rozmowa")?;
    let sesje_l: Vec<String> = sesje_l_dane
        .iter()
        .map(|s| {
            pole(s, "sesja_id")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "sesja_id"))
                .map(tekst_pythona)
        })
        .collect::<Result<_, _>>()?;
    if !sesje_l.is_empty() {
        let linia_l = match c.linia("jarvo-lekki", &sesje_l) {
            Ok(l) => Some(l),
            Err(BladCzytnika::Wartosc) => None,
            Err(BladCzytnika::Runtime(nazwa)) => {
                bledy.push(wartosc_z_par(vec![
                    ("agent", Value::String("jarvo-lekki".to_owned())),
                    ("blad", Value::String(nazwa)),
                ]));
                None
            }
            Err(BladCzytnika::Inny(e)) => return Err(e),
        };
        if let Some(linia_l) = linia_l {
            let zbior_l: HashSet<String> = sesje_l.iter().cloned().collect();
            let mut przeb_l = Vec::new();
            for p in przebiegi.iter() {
                let agent_p = pole(p, "agent").ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?;
                if agent_p != &Value::String("jarvo".to_owned()) {
                    continue;
                }
                let rola_ok = match pole(p, "rola") {
                    Some(v) if prawdziwa(v) => v == &Value::String("rozmowa".to_owned()),
                    _ => true,
                };
                if !rola_ok {
                    continue;
                }
                let sesja_ok = match pole(p, "sesja_id") {
                    Some(Value::String(s)) => zbior_l.contains(s),
                    Some(Value::Null) | None => true,
                    Some(_) => false,
                };
                if sesja_ok {
                    let mut kopia = Value::clone(p);
                    ustaw(&mut kopia, "agent", Value::String("jarvo-lekki".to_owned()));
                    przeb_l.push(Arc::new(kopia));
                }
            }
            let import_ = pole(&watek, "rodzaj") == Some(&Value::String("import".to_owned()));
            let nadpisz = wartosc_z_par(vec![
                ("agent", Value::String("jarvo".to_owned())),
                ("lekki", Value::Bool(true)),
            ]);
            let (pozycje_l, inf_l) = wydanie(
                c,
                pamieci,
                "jarvo-lekki",
                "rozmowa",
                &linia_l,
                &Arc::new(przeb_l),
                &wpisy_id,
                wid,
                wpisy_lista,
                Some(&nadpisz),
                import_,
                None,
            )?;
            g += info_skompaktowane(&inf_l)?;
            out_zrodla.push(("jarvo-lekki:rozmowa".to_owned(), pozycje_l));
            out_info.push(("jarvo-lekki:rozmowa".to_owned(), inf_l));
        }
    }
    Ok(ZrodlaWynik {
        zrodla: out_zrodla,
        info: out_info,
        g,
        bledy,
    })
}

/// Normalizacja limitu strony: `max(1, min(limit, LIMIT_MAKS))`.
pub(crate) fn normalizuj_limit(limit: i64) -> i64 {
    limit.clamp(1, LIMIT_MAKS)
}

fn nowe_pobierz(nowe: &[(String, [i64; 2])], klucz: &str) -> Option<[i64; 2]> {
    nowe.iter().find(|(k, _)| k == klucz).map(|(_, v)| *v)
}

fn nowe_ustaw(nowe: &mut Vec<(String, [i64; 2])>, klucz: &str, wartosc: [i64; 2]) {
    if let Some((_, v)) = nowe.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc;
    } else {
        nowe.push((klucz.to_owned(), wartosc));
    }
}

/// `os_watku(db, czytnik, wid, ...)`: strona osi czasu. `trwa`: `seq` wpisów, które klient zna jako trwające komendy.
/// Ich wynik zmienia stary wpis zamiast dodać nowy, więc strona `po` oddaje je zawsze w bieżącym stanie.
#[allow(clippy::too_many_arguments)]
pub fn os_watku<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    wid: &str,
    przed: Option<&str>,
    po: Option<&str>,
    trwa: &[i64],
    limit: i64,
    plik: PlikArg,
) -> Result<Value, C::Blad> {
    let limit = normalizuj_limit(limit) as usize;
    let k = dekoduj_kursor(przed.or(po))?;
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    // Kursor sprzed numerów `seq` zgadza się z nimi, dopóki okno zaczyna się od pierwszego wpisu rozmowy.
    let okno_przesuniete = match dane.zrodla.iter().find(|(s, _)| s == "w").and_then(|(_, p)| p.first()) {
        Some(p) => p.numer()? > 0,
        None => false,
    };
    let pelny = k
        .as_ref()
        .is_some_and(|k| k.g != dane.g || (okno_przesuniete && !k.seq));
    let strona: Vec<(&str, &Zwarta)>;
    let mut nowe: Vec<(String, [i64; 2])>;
    if let Some(k) = &k
        && !pelny
        && przed.is_some()
    {
        let mut wybrane: Vec<(&str, &Zwarta)> = Vec::new();
        for &(s, p) in &scalone {
            if let Some((_, v)) = k.z.iter().find(|(ks, _)| ks == s) {
                let idx = p.numer()?;
                if idx < v[0] {
                    wybrane.push((s, p));
                }
            }
        }
        if wybrane.len() > limit {
            wybrane = wybrane[wybrane.len() - limit..].to_vec();
        }
        strona = wybrane;
        nowe = k.z.clone();
    } else if let Some(k) = &k
        && !pelny
        && po.is_some()
    {
        let mut wybrane: Vec<(&str, &Zwarta)> = Vec::new();
        let mut nowych = 0;
        for &(s, p) in &scalone {
            let prog = k.z.iter().find(|(ks, _)| ks == s).map(|(_, v)| v[1]).unwrap_or(0);
            let nr = p.numer()?;
            if nr >= prog {
                wybrane.push((s, p));
                nowych += 1;
                if nowych >= limit {
                    break;
                }
            } else if s == "w" && trwa.contains(&(nr + 1)) {
                wybrane.push((s, p));
            }
        }
        strona = wybrane;
        nowe = k.z.clone();
    } else {
        strona = if scalone.len() > limit {
            scalone[scalone.len() - limit..].to_vec()
        } else {
            scalone.clone()
        };
        nowe = Vec::new();
        for (s, inf) in &dane.info {
            let koniec = info_koniec(inf)?;
            nowe.push((s.clone(), [koniec, koniec]));
        }
    }
    for &(s, p) in &strona {
        let idx = p.numer()?;
        let [a, b] = nowe_pobierz(&nowe, s).unwrap_or([idx, idx + 1]);
        nowe_ustaw(&mut nowe, s, [a.min(idx), b.max(idx + 1)]);
    }
    for (s, inf) in &dane.info {
        if let Some(od) = info_od_ponownie(inf)?
            && let Some((_, v)) = nowe.iter_mut().find(|(k, _)| k == s)
        {
            v[1] = v[0].max(v[1].min(od));
        }
    }
    let mut ma_starsze = false;
    for &(s, p) in &scalone {
        let pierwszy = nowe_pobierz(&nowe, s).unwrap_or([0, 0])[0];
        if p.numer()? < pierwszy {
            ma_starsze = true;
            break;
        }
    }
    let kursor = koduj_kursor(dane.g, &nowe);
    let pozycje = gotowa_strona(c, pamieci, &strona, plik)?;
    let mut wynik = Map::new();
    wynik.insert("pozycje".to_owned(), Value::Array(pozycje));
    wynik.insert(
        "przed".to_owned(),
        if ma_starsze {
            Value::String(kursor.clone())
        } else {
            Value::Null
        },
    );
    wynik.insert("po".to_owned(), Value::String(kursor));
    if pelny {
        wynik.insert("pelny".to_owned(), Value::Bool(true));
    }
    if !dane.bledy.is_empty() {
        let mut agenci: Vec<String> = Vec::new();
        for b in &dane.bledy {
            let t = pole(b, "agent")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))
                .map(tekst_pythona)?;
            if !agenci.contains(&t) {
                agenci.push(t);
            }
        }
        agenci.sort();
        wynik.insert(
            "niedostepni".to_owned(),
            Value::Array(agenci.into_iter().map(Value::String).collect()),
        );
    }
    Ok(Value::Object(wynik))
}

/// `pozycje_eksportu(db, czytnik, wid, limit, ...)`: ostatnie pozycje osi od najstarszej.
pub fn pozycje_eksportu<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    wid: &str,
    limit: i64,
    plik: PlikArg,
) -> Result<Vec<Value>, C::Blad> {
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    let n = limit.max(1) as usize;
    let strona = if scalone.len() > n {
        scalone[scalone.len() - n..].to_vec()
    } else {
        scalone
    };
    gotowa_strona(c, pamieci, &strona, plik)
}

/// `pozycje_kontekstu(db, czytnik, wid, ...)`: pozycje osi w kształcie wejścia kontekst.blok.
pub fn pozycje_kontekstu<C: Kontekst>(
    c: &mut C,
    pamieci: &Pamieci<C::Klucz>,
    wid: &str,
) -> Result<Vec<Value>, C::Blad> {
    let dane = zrodla(c, pamieci, wid)?;
    let scalone = scal_listy(&dane.zrodla)?;
    let mut out = Vec::new();
    let mut partie = Rozpakowane::default();
    for (_, p) in &scalone {
        let p = p.rozpakuj(&mut partie);
        let rodzaj = p
            .pole("rodzaj")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rodzaj"))?;
        let wpis = p.pole("wpis").filter(|w| prawdziwa(w));
        match (rodzaj, wpis) {
            (Value::String(r), Some(w)) if r.as_str() == "wlasciciel" => {
                let ts = p
                    .pole("ts")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
                let adresaci = pole(w, "adresaci")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .unwrap_or(Value::Array(Vec::new()));
                let tekst = pole(w, "tresc")
                    .filter(|v| prawdziwa(v))
                    .or_else(|| pole(w, "tekst").filter(|v| prawdziwa(v)))
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let pliki: Vec<Value> = tablica(pole(w, "zalaczniki"))
                    .iter()
                    .filter_map(|z| pole(z, "path").filter(|v| prawdziwa(v)).cloned())
                    .collect();
                let obrazy: Vec<Value> = tablica(pole(w, "obrazy"))
                    .iter()
                    .filter_map(|o| pole(o, "path").filter(|v| prawdziwa(v)).cloned())
                    .collect();
                let wpis_id = pole(w, "id")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
                out.push(wartosc_z_par(vec![
                    ("ts", ts),
                    ("rodzaj", Value::String("wlasciciel".to_owned())),
                    ("adresaci", adresaci),
                    ("tekst", tekst),
                    ("pliki", Value::Array(pliki)),
                    ("obrazy", Value::Array(obrazy)),
                    ("wpis_id", wpis_id),
                ]));
            }
            (Value::String(r), Some(w)) if r.as_str() == "system" => {
                let typ = pole(w, "dane").filter(|d| prawdziwa(d)).and_then(|d| pole(d, "typ"));
                if matches!(
                    typ,
                    Some(Value::String(s))
                        if ["dolaczyl", "kompresja", "komenda", "tryb_zmiana", "tryb_flota"].contains(&s.as_str())
                ) {
                    continue;
                }
                let ts = p
                    .pole("ts")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
                out.push(wartosc_z_par(vec![
                    ("ts", ts),
                    ("rodzaj", Value::String("system".to_owned())),
                    (
                        "tekst",
                        p.pole("tekst")
                            .filter(|v| prawdziwa(v))
                            .cloned()
                            .unwrap_or_else(|| Value::String(String::new())),
                    ),
                ]));
            }
            (Value::String(r), Some(w)) if r.as_str() == "rutyna" => {
                let ts = p
                    .pole("ts")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
                let d = pole(w, "dane").filter(|d| prawdziwa(d)).cloned().unwrap_or_else(pusty);
                let nazwa = pole(&d, "nazwa").map(tekst_lub_pusty_val).unwrap_or_default();
                let tekst_p = p.pole("tekst").map(tekst_lub_pusty_val).unwrap_or_default();
                let tekst = format!("raport rutyny „{nazwa}”: {tekst_p}");
                let pliki = pole(&d, "plik")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .map(|v| vec![v])
                    .unwrap_or_default();
                out.push(wartosc_z_par(vec![
                    ("ts", ts),
                    ("rodzaj", Value::String("system".to_owned())),
                    ("tekst", Value::String(tekst)),
                    ("pliki", Value::Array(pliki)),
                ]));
            }
            (Value::String(r), _) if r.as_str() == "agent" => {
                let ts = p
                    .pole("ts")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
                out.push(wartosc_z_par(vec![
                    ("ts", ts),
                    ("rodzaj", Value::String("agent".to_owned())),
                    (
                        "agent",
                        p.pole("agent")
                            .cloned()
                            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "agent"))?,
                    ),
                    (
                        "rola",
                        p.pole("rola")
                            .filter(|v| prawdziwa(v))
                            .cloned()
                            .unwrap_or_else(|| Value::String("rozmowa".to_owned())),
                    ),
                    (
                        "tekst",
                        p.pole("tekst")
                            .filter(|v| prawdziwa(v))
                            .cloned()
                            .unwrap_or_else(|| Value::String(String::new())),
                    ),
                    ("lekki", Value::Bool(p.pole("lekki").is_some_and(prawdziwa))),
                ]));
            }
            (Value::String(r), _) if r.as_str() == "budzenie" => {
                let ts = p
                    .pole("ts")
                    .cloned()
                    .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
                let b = p
                    .pole("budzenie")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .unwrap_or_else(pusty);
                let karta = wartosc_z_par(vec![
                    ("task_id", pole(&b, "task_id").cloned().unwrap_or(Value::Null)),
                    ("tytul", pole(&b, "tytul").cloned().unwrap_or(Value::Null)),
                    ("agent", pole(&b, "wykonawca").cloned().unwrap_or(Value::Null)),
                    ("status_pl", pole(&b, "status_pl").cloned().unwrap_or(Value::Null)),
                ]);
                out.push(wartosc_z_par(vec![
                    ("ts", ts),
                    ("rodzaj", Value::String("budzenie".to_owned())),
                    ("karta", karta),
                ]));
            }
            _ => {}
        }
    }
    Ok(out)
}

/// `ostatnia_praca(pozycje, koordynator)`: ostatnia odpowiedź agenta innego niż koordynator.
pub fn ostatnia_praca(pozycje: &[Value], koordynator: &str) -> Result<Option<Value>, Blad> {
    for p in pozycje.iter().rev() {
        if pole(p, "rodzaj") != Some(&Value::String("agent".to_owned())) {
            continue;
        }
        let Some(agent) = pole(p, "agent") else {
            continue;
        };
        if !prawdziwa(agent) || agent == &Value::String(koordynator.to_owned()) {
            continue;
        }
        let tryb = pole(p, "tryb")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String("bezposrednio".to_owned()));
        let ts = pole(p, "ts")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "ts"))?;
        return Ok(Some(wartosc_z_par(vec![
            ("agent", agent.clone()),
            ("tryb", tryb),
            ("ts", ts),
        ])));
    }
    Ok(None)
}

/// `krok_hermesa(linia, wywolanie)`: surowe szczegóły kroku członka Hermesa z kolejnych wierszy jego linii.
pub fn krok_hermesa(wiersze: impl IntoIterator<Item: Borrow<Value>>, wywolanie: &str) -> Result<Option<Value>, Blad> {
    let mut out: Option<Map<String, Value>> = None;
    for m in wiersze {
        let m: &Value = m.borrow();
        if !m.is_object() {
            continue;
        }
        if let Some(out_ref) = out.as_mut() {
            if pole(m, "rola") == Some(&Value::String("tool".to_owned()))
                && pole(m, "tool_call_id").map(tekst_lub_pusty_val).as_deref() == Some(wywolanie)
            {
                let tresc = pole(m, "tresc").map(tekst_lub_pusty_val).unwrap_or_default();
                out_ref.insert("blad".to_owned(), Value::Bool(blad_narzedzia(&tresc)));
                out_ref.insert("wynik".to_owned(), Value::String(tresc.clone()));
                if tresc.trim_start_matches(system::py_isspace).starts_with('{')
                    && let Ok(d) = jarvo_fundament::json::loads(&tresc)
                    && d.is_object()
                    && let Some(Value::String(output)) = pole(&d, "output")
                {
                    let blad_dop = match pole(&d, "error") {
                        Some(Value::String(e)) if !e.is_empty() => format!("\n{e}"),
                        _ => String::new(),
                    };
                    out_ref.insert("wynik".to_owned(), Value::String(format!("{output}{blad_dop}")));
                    if let Some(exit_code) = pole(&d, "exit_code")
                        && (matches!(exit_code, Value::Number(n) if n.is_i64() || n.is_u64()) || exit_code.is_boolean())
                    {
                        out_ref.insert("kod".to_owned(), exit_code.clone());
                    }
                }
                let ts = float_lub(pole(m, "ts"), 0.0)?;
                let ts0 = out_ref.get("_ts").and_then(Value::as_f64).unwrap_or(0.0);
                if ts >= ts0 && ts0 > 0.0 {
                    let ms = ((ts - ts0) * 1000.0).round_ties_even() as i64;
                    out_ref.insert("czas_ms".to_owned(), Value::from(ms));
                }
                out_ref.remove("_ts");
                return Ok(out.map(Value::Object));
            }
            continue;
        }
        if pole(m, "rola") != Some(&Value::String("assistant".to_owned())) {
            continue;
        }
        let tool_calls = tablica(pole(m, "tool_calls"));
        let tc = tool_calls
            .iter()
            .find(|t| t.is_object() && pole(t, "id").map(tekst_lub_pusty_val).as_deref() == Some(wywolanie));
        let Some(tc) = tc else {
            continue;
        };
        let mysl1 = system::py_strip(&pole(m, "mysl").map(tekst_lub_pusty_val).unwrap_or_default()).to_owned();
        let tresc_str = pole(m, "tresc").map(tekst_lub_pusty_val).unwrap_or_default();
        let mysl2 = system::py_strip(&bez_ciszy(&tresc_str)).to_owned();
        let mysl = [mysl1, mysl2]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join("\n\n");
        let ts = float_lub(pole(m, "ts"), 0.0)?;
        out = Some(
            wartosc_z_par(vec![
                ("narzedzie", Value::String(nazwa_narzedzia(tc))),
                ("intencja", Value::String(String::new())),
                ("argumenty", args(tc)),
                ("mysl", Value::String(mysl)),
                ("wynik", Value::Null),
                ("blad", Value::Bool(false)),
                ("zmiana", Value::Null),
                ("kod", Value::Null),
                ("czas_ms", Value::Null),
                ("_ts", Value::from(ts)),
            ])
            .as_object()
            .cloned()
            .unwrap_or_default(),
        );
    }
    if let Some(out_ref) = out.as_mut() {
        out_ref.remove("_ts");
    }
    Ok(out.map(Value::Object))
}

fn limity_widoku(rodzaj: &str, wiecej: bool) -> (i64, i64) {
    for (k, zwykle, pelne) in WIDOK_KROKU {
        if k == rodzaj {
            return if wiecej { pelne } else { zwykle };
        }
    }
    (60, 4096)
}

fn pole_widoku<C: Kontekst>(c: &mut C, tekst: &str, lim: (i64, i64), przyciete: &mut bool) -> Result<String, C::Blad> {
    let obciety = poczatek_znakow(tekst, PRZED_REDAKCJA);
    let schowany = c.utajnij(&obciety)?;
    let (t, cut) = przytnij(&schowany, lim.0, lim.1);
    *przyciete = *przyciete || cut;
    Ok(t)
}

/// `widok_kroku(surowy, *, utajnij, poufny=None, wiecej=False)`: szczegóły kroku do panelu.
pub fn widok_kroku<C: Kontekst>(c: &mut C, surowy: &Value, wiecej: bool) -> Result<Value, C::Blad> {
    let mut przyciete = false;
    let argumenty_map: Vec<(String, Value)> = match pole(surowy, "argumenty") {
        Some(Value::Object(m)) if !m.is_empty() => m.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        _ => Vec::new(),
    };
    let mut args: Vec<(String, String)> = Vec::new();
    for (k, v) in argumenty_map {
        if UKRYTE_ARGUMENTY.contains(&k.as_str()) {
            continue;
        }
        let tekst = if let Value::String(s) = &v {
            s.clone()
        } else {
            dumps(&v, false, false, Some(2))
        };
        args.push((k, tekst));
    }
    let intencja_txt = pole(surowy, "intencja").map(tekst_lub_pusty_val).unwrap_or_default();
    let mut tajny = false;
    if c.poufny_obecny() {
        if c.poufny(&intencja_txt)? {
            tajny = true;
        } else {
            for (_, v) in &args {
                if c.poufny(v)? {
                    tajny = true;
                    break;
                }
            }
        }
    }
    let mut argumenty_out = Vec::with_capacity(args.len());
    for (k, v) in &args {
        let wartosc = if tajny && (v.contains('\n') || dlugosc_znakow(v) > 200) {
            UKRYTE_POSWIADCZENIA.to_owned()
        } else {
            pole_widoku(c, v, limity_widoku("pole", wiecej), &mut przyciete)?
        };
        argumenty_out.push(wartosc_z_par(vec![
            ("klucz", Value::String(k.clone())),
            ("wartosc", Value::String(wartosc)),
        ]));
    }
    let wynik_val = pole(surowy, "wynik").cloned().unwrap_or(Value::Null);
    let zmiana_val = pole(surowy, "zmiana").cloned().unwrap_or(Value::Null);
    let mysl_str = pole(surowy, "mysl").map(tekst_lub_pusty_val).unwrap_or_default();
    let intencja_out = c.utajnij(&poczatek_znakow(&intencja_txt, 400))?;
    let mysl_out = if mysl_str.is_empty() {
        String::new()
    } else {
        pole_widoku(c, &mysl_str, limity_widoku("mysl", wiecej), &mut przyciete)?
    };
    let wynik_out = if tajny || wynik_val.is_null() {
        Value::Null
    } else {
        Value::String(pole_widoku(
            c,
            &tekst_pythona(&wynik_val),
            limity_widoku("wynik", wiecej),
            &mut przyciete,
        )?)
    };
    let zmiana_out = if tajny || !prawdziwa(&zmiana_val) {
        Value::Null
    } else {
        Value::String(pole_widoku(
            c,
            &tekst_pythona(&zmiana_val),
            limity_widoku("zmiana", wiecej),
            &mut przyciete,
        )?)
    };
    let linie = if wynik_val.is_null() {
        0
    } else {
        tekst_pythona(&wynik_val).matches('\n').count() as i64 + 1
    };
    let narzedzie = pole(surowy, "narzedzie")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    Ok(wartosc_z_par(vec![
        ("narzedzie", Value::String(narzedzie)),
        ("intencja", Value::String(intencja_out)),
        ("argumenty", Value::Array(argumenty_out)),
        ("mysl", Value::String(mysl_out)),
        ("wynik", wynik_out),
        ("zmiana", zmiana_out),
        ("linie", Value::from(linie)),
        ("gotowy", Value::Bool(!wynik_val.is_null())),
        ("blad", Value::Bool(pole(surowy, "blad").is_some_and(prawdziwa))),
        ("kod", pole(surowy, "kod").cloned().unwrap_or(Value::Null)),
        ("czas_ms", pole(surowy, "czas_ms").cloned().unwrap_or(Value::Null)),
        ("poufny", Value::Bool(tajny)),
        ("przyciete", Value::Bool(przyciete)),
        ("wiecej", Value::Bool(wiecej)),
    ]))
}

/// Pozycje wpisów: policzone raz dla tej samej listy i tych samych obiektów kontekstu. Po policzeniu całe wpisy zostają
/// tylko w polu `wpis` pozycji.
fn pozycje_wpisow<C: Kontekst>(c: &mut C, osi: &WpisyOsi) -> Result<Arc<Vec<Zwarta>>, C::Blad> {
    let mut h = DefaultHasher::new();
    c.id_obiekty()?.hash(&mut h);
    let obiekty = h.finish();
    let mut stan = zablokuj(&osi.stan, c)?;
    let pozycje = match &*stan {
        StanWpisow::Pozycje(o, p) if *o == obiekty => return Ok(p.clone()),
        StanWpisow::Pozycje(_, p) => {
            let mut partie = Rozpakowane::default();
            let cale: Vec<Value> = p
                .iter()
                .map(|p| p.rozpakuj(&mut partie).pole("wpis").cloned().unwrap_or(Value::Null))
                .collect();
            wpisy(c, &cale)?
        }
        StanWpisow::Cale(cale) => wpisy(c, cale)?,
    };
    let pozycje = Arc::new(zwarte(&pozycje, Blok::spakowany));
    *stan = StanWpisow::Pozycje(obiekty, pozycje.clone());
    Ok(pozycje)
}

/// `_wpisy(wpisy)`: pozycje wpisów wątku. Numer to `seq` wpisu od zera, a nie miejsce na liście: lista to okno
/// ostatnich wpisów, więc w długiej rozmowie miejsce nowego wpisu stoi w miejscu i kursor by go pominął.
pub(crate) fn wpisy<C: Kontekst>(c: &mut C, wpisy: &[Value]) -> Result<Vec<Pozycja>, C::Blad> {
    let mut out = Vec::with_capacity(wpisy.len());
    for w in wpisy {
        let nr = pole(w, "seq")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "seq"))
            .and_then(jako_i64)?
            - 1;
        let d = pole(w, "dane").filter(|v| prawdziwa(v)).cloned().unwrap_or_else(pusty);
        let id = pole(w, "id")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
        let rodzaj = pole(w, "rodzaj")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "rodzaj"))?;
        let ts = pole(w, "utworzony_at")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "utworzony_at"))
            .and_then(jako_f64)?;
        let czy_rutyna = rodzaj == Value::String("system".to_owned())
            && pole(&d, "typ") == Some(&Value::String("rutyna".to_owned()));
        if czy_rutyna {
            let tekst = pole(w, "tekst")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let tekst_s = tekst_pythona(&tekst);
            let pliki_wynik = pliki(c, &tekst_s, PlikArg::Odlozone)?;
            let (pliki_val, pliki_krotka) = pliki_wynik.do_wartosci();
            let nazwa = pole(&d, "nazwa")
                .filter(|v| prawdziwa(v))
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let pola = vec![
                ("id".to_owned(), id),
                ("rodzaj".to_owned(), Value::String("rutyna".to_owned())),
                ("ts".to_owned(), Value::from(ts)),
                ("agent".to_owned(), pole(&d, "agent").cloned().unwrap_or(Value::Null)),
                ("rola".to_owned(), Value::String("rozmowa".to_owned())),
                ("tekst".to_owned(), tekst),
                ("rutyna".to_owned(), wartosc_z_par(vec![("nazwa", nazwa)])),
                ("pliki".to_owned(), pliki_val),
                ("wpis".to_owned(), w.clone()),
                ("_i".to_owned(), Value::from(nr)),
            ];
            out.push(Pozycja::z_polami(pola, pliki_krotka));
            continue;
        }
        let tekst = pole(w, "tekst")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let tryb = pole(w, "tryb").cloned().unwrap_or(Value::Null);
        let zalaczniki = tablica(pole(w, "zalaczniki")).to_vec();
        let pola = vec![
            ("id".to_owned(), id),
            ("rodzaj".to_owned(), rodzaj),
            ("ts".to_owned(), Value::from(ts)),
            ("tekst".to_owned(), tekst),
            ("tryb".to_owned(), tryb),
            ("pliki".to_owned(), Value::Array(zalaczniki)),
            ("wpis".to_owned(), w.clone()),
            ("_i".to_owned(), Value::from(nr)),
        ];
        out.push(Pozycja::z_polami(pola, true));
    }
    Ok(out)
}

/// Wejście `_czlonek`.
#[derive(Debug)]
pub(crate) struct CzlonekWejscie<'a, K: Clone + Eq + Hash + std::fmt::Debug + Send + Sync + 'static> {
    pub agent: &'a str,
    pub rola: &'a str,
    pub linia: &'a Linia<K>,
    pub przebiegi: &'a [Wiersz],
    pub wpisy_id: &'a WpisyId<'a>,
    pub import_: bool,
    pub zrodlo_obcej: Option<&'a str>,
    pub plik: PlikArg,
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    type FUtajnij = Box<dyn FnMut(&str) -> String>;
    type FPlik = Box<dyn FnMut(&str) -> Option<Value>>;

    #[derive(Default)]
    struct TestKontekst {
        sciezki: Vec<String>,
        utajnij_fn: Option<FUtajnij>,
        utajnij_wolania: usize,
        plik_fn: Option<FPlik>,
        poufny: bool,
        wpisy: Vec<Value>,
        przerwania: usize,
        przerwanie_od: usize,
    }

    impl Kontekst for TestKontekst {
        type Blad = Blad;
        type Klucz = u64;

        fn przerwanie(&mut self) -> Result<(), Self::Blad> {
            self.przerwania += 1;
            if self.przerwanie_od > 0 && self.przerwania >= self.przerwanie_od {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "przerwano"));
            }
            Ok(())
        }

        fn znajdz_sciezki(&mut self, _tekst: &str) -> Result<Vec<String>, Self::Blad> {
            Ok(self.sciezki.clone())
        }

        fn plik(&mut self, sciezka: &str) -> Result<Option<Value>, Self::Blad> {
            match self.plik_fn.as_mut() {
                Some(f) => Ok(f(sciezka)),
                None => Ok(None),
            }
        }

        fn utajnij(&mut self, tekst: &str) -> Result<String, Self::Blad> {
            self.utajnij_wolania += 1;
            match self.utajnij_fn.as_mut() {
                Some(f) => Ok(f(tekst)),
                None => Ok(tekst.to_owned()),
            }
        }

        fn wpisy_db(&mut self, _wid: &str, limit: usize) -> Result<Arc<WpisyOsi>, Self::Blad> {
            let od = self.wpisy.len().saturating_sub(limit);
            Ok(Arc::new(WpisyOsi::nowe(self.wpisy[od..].to_vec())))
        }

        fn utajnij_klucz(&self) -> Option<Self::Klucz> {
            self.utajnij_fn.as_ref().map(|_| 1)
        }

        fn poufny_obecny(&self) -> bool {
            self.poufny
        }

        fn poufny(&mut self, tekst: &str) -> Result<bool, Self::Blad> {
            Ok(self.poufny && tekst.contains(".env"))
        }

        fn linie_niezmienne(&self) -> bool {
            true
        }

        fn wiersze_niezmienne(&self) -> bool {
            true
        }

        fn id_obiekty(&mut self) -> Result<[Self::Klucz; 4], Self::Blad> {
            Ok([1, 2, 3, 4])
        }
    }

    fn wiersz(id: i64, rola: &str, tresc: &str, ts: f64, reszta: Vec<(&str, Value)>) -> Value {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::from(id));
        m.insert("klucz".to_owned(), Value::String(id.to_string()));
        m.insert("ts".to_owned(), Value::from(ts));
        m.insert("rola".to_owned(), Value::String(rola.to_owned()));
        m.insert("rodzaj".to_owned(), Value::Null);
        m.insert("tresc".to_owned(), Value::String(tresc.to_owned()));
        for (k, v) in reszta {
            m.insert(k.to_owned(), v);
        }
        Value::Object(m)
    }

    #[test]
    fn test_bez_ciszy_i_blad_narzedzia() {
        assert_eq!(bez_ciszy("[SILENT]"), "");
        assert_eq!(bez_ciszy(" `[silent]`.\n"), "");
        assert_eq!(bez_ciszy("Web skończył audyt.\n[SILENT]"), "Web skończył audyt.");
        assert_eq!(bez_ciszy("Cytuję [SILENT] w zdaniu."), "Cytuję [SILENT] w zdaniu.");
        assert!(blad_narzedzia("  Error: brak"));
        assert!(blad_narzedzia("{\"error\": 1}"));
        assert!(!blad_narzedzia("Errorless"));
    }

    #[test]
    fn test_kursor_roundtrip_i_bledy() {
        let z = vec![("w".to_owned(), [0, 4]), ("web:rozmowa".to_owned(), [2, 9])];
        let k = koduj_kursor(3, &z);
        let dek = dekoduj_kursor(Some(&k)).unwrap().unwrap();
        assert_eq!(dek.g, 3);
        assert_eq!(dek.z, z);
        assert!(dek.seq);
        // kursor wydany przed 27.12
        let stary = dekoduj_kursor(Some("eyJnIjozLCJ6Ijp7InciOlswLDRdLCJ3ZWI6cm96bW93YSI6WzIsOV19fQ"))
            .unwrap()
            .unwrap();
        assert_eq!((stary.g, stary.z, stary.seq), (3, z, false));
        assert_eq!(dekoduj_kursor(None).unwrap(), None);
        assert_eq!(dekoduj_kursor(Some("")).unwrap(), None);
        let pusty = dekoduj_kursor(Some("e30")).unwrap().unwrap();
        assert_eq!(pusty.g, 0);
        assert!(pusty.z.is_empty());
        for zly in ["%%%", "bm90IGpzb24", "eyJ6Ijp7InciOjF9fQ"] {
            let blad = dekoduj_kursor(Some(zly)).unwrap_err();
            assert!(matches!(blad, Blad::Komunikat { tekst, .. } if tekst == "zły kursor osi"));
        }
        let surowe = URL_SAFE_NO_PAD
            .decode(koduj_kursor(0, &[("ż".to_owned(), [0, 1])]))
            .unwrap();
        assert_eq!(
            String::from_utf8(surowe).unwrap(),
            "{\"g\":0,\"z\":{\"\\u017c\":[0,1]},\"seq\":1}"
        );
    }

    fn wpis_testu(seq: i64) -> Value {
        json!({"id": format!("e{seq}"), "seq": seq, "rodzaj": "wlasciciel", "tekst": "x", "utworzony_at": seq})
    }

    fn ids(strona: &Value) -> Vec<&str> {
        let pozycje = strona["pozycje"].as_array().unwrap();
        pozycje.iter().map(|p| p["id"].as_str().unwrap()).collect()
    }

    /// Rozmowa dłuższa niż okno 10 000 wpisów: powrót z kursorem oddaje każdą nową wiadomość raz, a wcześniejsze
    /// strony łączą się bez dziur, także z kursorem wydanym przed 27.12 (miejsce w oknie zamiast `seq`).
    #[test]
    fn os_rozmowy_dluzszej_niz_okno_nie_gubi_ani_nie_dubluje_wpisow() {
        let mut c = TestKontekst {
            wpisy: (1..=10_000).map(wpis_testu).collect(),
            ..Default::default()
        };
        let pamieci: Pamieci<u64> = Pamieci::nowe();
        let os = |c: &mut TestKontekst, przed: Option<&str>, po: Option<&str>| {
            os_watku(c, &pamieci, "w", przed, po, &[], 3, PlikArg::Funkcja).unwrap()
        };
        let stary = URL_SAFE_NO_PAD.encode("{\"g\":0,\"z\":{\"w\":[9997,10000]}}");
        let pierwsza = os(&mut c, None, None);
        assert_eq!(ids(&pierwsza), ["e9998", "e9999", "e10000"]);
        assert!(ids(&os(&mut c, None, Some(&stary))).is_empty());
        assert_eq!(ids(&os(&mut c, Some(&stary), None)), ["e9995", "e9996", "e9997"]);

        c.wpisy.extend([wpis_testu(10_001), wpis_testu(10_002)]);
        let po = os(&mut c, None, pierwsza["po"].as_str());
        assert_eq!(ids(&po), ["e10001", "e10002"]);
        assert!(po.get("pelny").is_none());
        assert!(ids(&os(&mut c, None, po["po"].as_str())).is_empty());
        let wczesniej = os(&mut c, pierwsza["przed"].as_str(), None);
        assert_eq!(ids(&wczesniej), ["e9995", "e9996", "e9997"]);

        for ze_starym in [os(&mut c, None, Some(&stary)), os(&mut c, Some(&stary), None)] {
            assert_eq!(ze_starym["pelny"], true);
            assert_eq!(ids(&ze_starym), ["e10000", "e10001", "e10002"]);
        }
    }

    #[test]
    fn wynik_komendy_zapisany_po_kursorze_wraca_do_klienta_ktory_zna_ja_jako_trwajaca() {
        let mut c = TestKontekst {
            wpisy: (1..=6).map(wpis_testu).collect(),
            ..Default::default()
        };
        c.wpisy[1]["dane"] = json!({"typ": "komenda", "trwa": true});
        let pamieci: Pamieci<u64> = Pamieci::nowe();
        let os = |c: &mut TestKontekst, po: Option<&str>, trwa: &[i64]| {
            os_watku(c, &pamieci, "w", None, po, trwa, 1, PlikArg::Funkcja).unwrap()
        };
        let pierwsza = os(&mut c, None, &[]);
        c.wpisy[1]["dane"] = json!({"typ": "komenda", "wynik": "gotowe"});
        let po = os(&mut c, pierwsza["po"].as_str(), &[2]);
        assert_eq!(ids(&po), ["e2"]);
        assert_eq!(po["pozycje"][0]["wpis"]["dane"]["wynik"], "gotowe");
        // komenda, która wciąż trwa, nie zajmuje miejsca nowym wpisom i nie zatrzymuje kursora
        c.wpisy.extend([wpis_testu(7), wpis_testu(8)]);
        let po = os(&mut c, po["po"].as_str(), &[2]);
        assert_eq!(ids(&po), ["e2", "e7"]);
        let po = os(&mut c, po["po"].as_str(), &[2]);
        assert_eq!(ids(&po), ["e2", "e8"]);
        assert!(ids(&os(&mut c, po["po"].as_str(), &[])).is_empty());
    }

    #[test]
    fn test_ref_kroku_i_czytaj_ref() {
        let id = Value::String("call_1".to_owned());
        assert_eq!(
            ref_kroku(
                "h",
                &[Value::String("web".to_owned()), Value::String("rozmowa".to_owned()), id,],
            ),
            Some("h:web:rozmowa:call_1".to_owned())
        );
        assert_eq!(
            czytaj_ref("h:web:rozmowa:call_1").unwrap(),
            (
                "h".to_owned(),
                vec!["web".to_owned(), "rozmowa".to_owned(), "call_1".to_owned()]
            )
        );
        for zly in [
            "",
            "x:a:b",
            "o::c1",
            "o:a/b:c1",
            "h:Web:rozmowa:c1",
            "h:web:rozmowa",
            "o:a1:c 1",
            "h:web:rozmowa:c1\n",
        ] {
            assert!(czytaj_ref(zly).is_err(), "przyjął zły adres {zly:?}");
        }
        assert_eq!(ref_kroku("x", &[Value::String("a".to_owned())]), None);
        assert_eq!(ref_kroku("o", &[Value::String("a1".to_owned()), Value::Null]), None);
    }

    #[test]
    fn test_czas_iso_strefy_i_liczby() {
        assert_eq!(czas(&json!("2026-11-30T10:52:00.000Z")), 1796035920.0);
        assert_eq!(czas(&json!("2026-11-30T12:52:00+02:00")), 1796035920.0);
        assert_eq!(czas(&json!("2026-11-30T12:52:00+0200")), 1796035920.0);
        assert_eq!(czas(&json!("2026-11-30 10:52:00+00:00")), 1796035920.0);
        assert_eq!(czas(&json!("2026-11-30")), czas(&json!("2026-11-30T00:00:00")));
        assert_eq!(czas(&json!(1796035920)), 1796035920.0);
        assert_eq!(czas(&json!(1796035920000i64)), 1796035920.0);
        assert_eq!(czas(&json!("nie-data")), 0.0);
        assert_eq!(czas(&json!(true)), 1.0);
        assert_eq!(czas(&json!("20261130T105200Z")), 1796035920.0);
        assert_eq!(czas(&json!("2026-W51-1")), czas(&json!("2026-12-14")));
    }

    #[test]
    fn test_przytnij_granice() {
        assert_eq!(przytnij("a\nb\nc", 2, 100), ("a\nb".to_owned(), true));
        assert_eq!(przytnij("zażółć", 10, 3), ("za".to_owned(), true));
        assert_eq!(przytnij("abc", 10, 100), ("abc".to_owned(), false));
        assert_eq!(przytnij("a\nb", -1, 100), ("a".to_owned(), true));
    }

    #[test]
    fn test_pozycja_kolejnosc_i_gotowa_strona_z_pamiecia() {
        let mut c = TestKontekst {
            utajnij_fn: Some(Box::new(|t| t.replace("sekret", "[ukryte]"))),
            sciezki: vec!["/opt/data/a.txt".to_owned()],
            plik_fn: Some(Box::new(|s| Some(json!({"path": s})))),
            ..Default::default()
        };
        let pamieci: Pamieci<u64> = Pamieci::nowe();
        let mut p = pozycja(vec![
            ("id".to_owned(), Value::String("p1".to_owned())),
            ("rodzaj".to_owned(), Value::String("agent".to_owned())),
            ("ts".to_owned(), Value::from(1.0)),
            ("tekst".to_owned(), Value::String("tekst".to_owned())),
            ("rola".to_owned(), Value::String("rozmowa".to_owned())),
            ("_i".to_owned(), Value::from(0i64)),
        ]);
        let (pliki_val, krotka) = pliki(&mut c, "wynik /opt/data/a.txt", PlikArg::Odlozone)
            .unwrap()
            .do_wartosci();
        p.ustaw_pliki(pliki_val, krotka);
        let krok = wartosc_z_par(vec![
            ("podglad", Value::String(String::new())),
            ("_wynik", Value::String("sekret w wyniku".to_owned())),
        ]);
        p.ustaw("kroki", Value::Array(vec![krok]));
        let zwarta = zwarte(&[p], Blok::spakowany);
        let strona = vec![("w", &zwarta[0])];
        let wynik = gotowa_strona(&mut c, &pamieci, &strona, PlikArg::Funkcja).unwrap();
        let poz = wynik[0].as_object().unwrap();
        let klucze: Vec<&str> = poz.keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "id",
                "rodzaj",
                "kanal",
                "ts",
                "agent",
                "tryb",
                "tekst",
                "kroki",
                "pliki",
                "przebieg_id",
                "w_toku",
                "rola"
            ]
        );
        assert!(poz.get("kroki").is_some_and(|k| k[0].get("_wynik").is_none()));
        assert_eq!(poz["kroki"][0]["podglad"].as_str(), Some("[ukryte] w wyniku"));
        assert_eq!(poz["pliki"][0]["path"].as_str(), Some("/opt/data/a.txt"));
        let drugi = gotowa_strona(&mut c, &pamieci, &strona, PlikArg::Funkcja).unwrap();
        assert_eq!(drugi, wynik);
        assert_eq!(c.utajnij_wolania, 1);
    }

    #[test]
    fn wiersze_w_paczkach_oddaja_to_samo_od_kazdego_numeru() {
        let wszystkie: Vec<Value> = (0..1300)
            .map(|i| json!({"id": i, "tool_call_id": format!("call_{i}"), "ts": 1797957216.0664907 + f64::from(i)}))
            .collect();
        let mut w = Wiersze::default();
        for (i, porcja) in wszystkie.chunks(7).enumerate() {
            w.dopisz(porcja);
            assert_eq!(w.len(), wszystkie.len().min((i + 1) * 7));
        }
        for od in [0, 1, 63, 64, 65, 127, 128, 1023, 1024, 1025, 1299, 1300, 5000] {
            assert_eq!(w.od(od).collect::<Vec<_>>(), wszystkie[od.min(1300)..], "od {od}");
        }
        assert_eq!(w.z_wywolaniem("call_1299").collect::<Vec<_>>(), wszystkie[1299..]);
        assert_eq!(w.z_wywolaniem("call_300").collect::<Vec<_>>(), wszystkie[300..301]);
        assert_eq!(w.z_wywolaniem("call_30000").count(), 0);
        let mut w = Wiersze::default();
        let zlecenie = json!({"tool_calls": [{"id": "a"}, {"id": "z \"cudzysłowem\""}]});
        w.dopisz(&[
            zlecenie.clone(),
            json!({"tool_call_id": "a", "tresc": "z \"cudzysłowem\""}),
        ]);
        assert_eq!(w.z_wywolaniem("z \"cudzysłowem\"").collect::<Vec<_>>(), [zlecenie]);
    }

    #[test]
    fn test_przerwanie_zamka() {
        let mut c = TestKontekst {
            przerwanie_od: 2,
            ..Default::default()
        };
        let m = Mutex::new(1u8);
        let _guard = m.lock().unwrap();
        let blad = zablokuj(&m, &mut c).unwrap_err();
        assert!(matches!(blad, Blad::Komunikat { tekst, .. } if tekst == "przerwano"));
        assert!(c.przerwania >= 2);
    }

    #[test]
    fn test_czlonek_ukrywa_nasze_i_grupuje_kroki() {
        let mut c = TestKontekst::default();
        let mut wpis = Map::new();
        wpis.insert("id".to_owned(), Value::String("e1".to_owned()));
        wpis.insert("rodzaj".to_owned(), Value::String("wlasciciel".to_owned()));
        wpis.insert("utworzony_at".to_owned(), Value::from(100.0));
        wpis.insert("tekst".to_owned(), Value::String("zrób".to_owned()));
        let wpis = Value::Object(wpis);
        let wpisy_lista = vec![Arc::new(wpis)];
        let wpisy_id = WpisyId::nowy(&wpisy_lista).unwrap();
        let mut przebieg = Map::new();
        przebieg.insert("id".to_owned(), Value::String("p1".to_owned()));
        przebieg.insert("agent".to_owned(), Value::String("web".to_owned()));
        przebieg.insert("rola".to_owned(), Value::String("rozmowa".to_owned()));
        przebieg.insert("stan".to_owned(), Value::String("pracuje".to_owned()));
        przebieg.insert("aktywny".to_owned(), Value::Bool(true));
        przebieg.insert("user_msg_id".to_owned(), Value::from(1i64));
        let przebiegi = vec![Arc::new(Value::Object(przebieg))];
        let wiersze = vec![
            wiersz(1, "user", "zrób", 100.0, vec![]),
            wiersz(
                2,
                "assistant",
                "",
                101.0,
                vec![(
                    "tool_calls",
                    json!([{"id": "c1", "function": {"name": "terminal", "arguments": "{}"}}]),
                )],
            ),
            wiersz(3, "tool", "Error: brak", 102.0, vec![("tool_call_id", json!("c1"))]),
            wiersz(4, "assistant", "Gotowe", 103.0, vec![]),
        ];
        let mut spakowane = Wiersze::default();
        spakowane.dopisz(&wiersze);
        let linia = Linia {
            sesje: vec![SesjaLinii {
                sesja_id: json!("s1"),
                stan: json!("ok"),
                wiersze: Arc::new(spakowane),
                id_wierszy: Some(7),
                wiersze_id: Arc::new(vec![1, 2, 3, 4]),
            }],
        };
        let wejscie = CzlonekWejscie {
            agent: "web",
            rola: "rozmowa",
            linia: &linia,
            przebiegi: &przebiegi,
            wpisy_id: &wpisy_id,
            import_: false,
            zrodlo_obcej: None,
            plik: PlikArg::Odlozone,
        };
        let (pozycje, inf) = czlonek(&mut c, wejscie).unwrap();
        assert_eq!(pozycje.len(), 2);
        assert_eq!(pole(&inf, "koniec").and_then(Value::as_i64), Some(4));
        assert_eq!(pole(&inf, "od_ponownie").and_then(Value::as_i64), Some(0));
        assert_eq!(pozycje[0].pole("rodzaj").and_then(Value::as_str), Some("kroki"));
        assert_eq!(pozycje[1].pole("rodzaj").and_then(Value::as_str), Some("agent"));
        // wynik kroku z adresem czeka na rozwinięcie: oś nie niesie jego początku
        let krok = &pozycje[0].pole("kroki").unwrap()[0];
        assert_eq!(krok["ref"], "h:web:rozmowa:c1");
        assert_eq!((&krok["blad"], &krok["podglad"]), (&json!(true), &json!("")));
        assert!(krok.get("_wynik").is_none());
    }

    /// Losowe tury (nowe wiadomości, kroki, czasy, dopiski, końce i zmiany starych przebiegów): oś dopisywana po
    /// każdym zdarzeniu jest taka sama jak liczona od zera.
    #[test]
    fn os_po_kazdym_zdarzeniu_jak_liczona_od_zera() {
        for ziarno in 1u64..40 {
            let mut stan = ziarno.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut los = |n: usize| {
                stan ^= stan << 13;
                stan ^= stan >> 7;
                stan ^= stan << 17;
                (stan % n as u64) as usize
            };
            let mut c = TestKontekst::default();
            let pamieci: Pamieci<u64> = Pamieci::nowe();
            let (mut wiersze, mut przebiegi, mut wpisy): (Vec<Value>, Vec<Value>, Vec<Value>) = Default::default();
            let mut ts = 1000.0;
            for krok in 0..160i64 {
                ts += [0.1, 1.0, 5.0][los(3)];
                let nr = wiersze.len() as i64 + 1;
                let ostatni = przebiegi.len().checked_sub(1);
                match (los(10), ostatni) {
                    (0, _) | (_, None) => {
                        let id = format!("p{}", przebiegi.len());
                        wpisy.push(json!({"id": format!("e{id}"), "tryb": "czat", "dane": {"czat": los(2) == 0}}));
                        przebiegi.push(json!({"id": id, "agent": "web", "rola": "rozmowa", "stan": "kolejka",
                            "wpis_id": format!("e{id}"), "wyslany_at": null, "user_msg_id": null, "kroki": [],
                            "dopisany_do": null, "payload": {"prosba": "tak"}, "payload_sha": sha_projekcji("tak")}));
                    }
                    (1, Some(i)) if przebiegi[i]["wyslany_at"].is_null() => {
                        przebiegi[i]["stan"] = json!("pracuje");
                        przebiegi[i]["wyslany_at"] = json!(ts);
                        wiersze.push(wiersz(nr, "user", "tak", ts + 0.05, vec![]));
                        if los(2) == 0 {
                            przebiegi[i]["user_msg_id"] = json!(nr);
                        }
                    }
                    (2..=4, Some(i)) => {
                        let id = format!("c{nr}");
                        wiersze.push(wiersz(
                            nr,
                            "assistant",
                            ["", "Robię"][los(2)],
                            ts,
                            vec![(
                                "tool_calls",
                                json!([{"id": id, "function": {"name": "terminal", "arguments": "{}"}}]),
                            )],
                        ));
                        if los(3) > 0 {
                            let kroki = przebiegi[i]["kroki"].as_array_mut().unwrap();
                            kroki.push(json!({"narzedzie": "terminal", "czas_ms": null}));
                        }
                    }
                    (5, Some(i)) => {
                        let kroki = przebiegi[i]["kroki"].as_array_mut().unwrap();
                        let ile = kroki.len();
                        if ile > 0 {
                            kroki[los(ile)]["czas_ms"] = json!(krok);
                        }
                    }
                    (6, _) => {
                        let bez_wyniku = wiersze.iter().rev().find_map(|w| w["tool_calls"][0]["id"].as_str());
                        let id = bez_wyniku.unwrap_or("brak").to_owned();
                        wiersze.push(wiersz(nr, "tool", "wynik", ts, vec![("tool_call_id", json!(id))]));
                    }
                    (7, _) => wiersze.push(wiersz(nr, "assistant", "Gotowe", ts, vec![])),
                    (8, Some(i)) => {
                        let i = if los(4) == 0 { los(i + 1) } else { i };
                        przebiegi[i]["stan"] = json!(["ukonczone", "zatrzymane"][los(2)]);
                    }
                    _ => wiersze.push(wiersz(nr, "user", ["tak", "inne"][los(2)], ts, vec![])),
                }
                let mut spakowane = Wiersze::default();
                spakowane.dopisz(&wiersze);
                let linia = Linia {
                    sesje: vec![SesjaLinii {
                        sesja_id: json!("s1"),
                        stan: json!("ok"),
                        wiersze: Arc::new(spakowane),
                        id_wierszy: Some(wiersze.len() as u64),
                        wiersze_id: Arc::new((0..wiersze.len()).collect()),
                    }],
                };
                let wspolne = |w: &[Value]| Arc::new(w.iter().cloned().map(Arc::new).collect::<Vec<_>>());
                let (przebiegi, wpisy) = (wspolne(&przebiegi), wspolne(&wpisy));
                let wpisy_id = WpisyId::nowy(&wpisy).unwrap();
                let mut os = |pamieci: &Pamieci<u64>| {
                    let (pozycje, inf) = wydanie(
                        &mut c, pamieci, "web", "rozmowa", &linia, &przebiegi, &wpisy_id, "w", &wpisy, None, false,
                        None,
                    )
                    .unwrap();
                    let mut partie = Rozpakowane::default();
                    let pozycje: Vec<Value> = pozycje.iter().map(|p| p.rozpakuj(&mut partie).do_value()).collect();
                    (pozycje, inf)
                };
                assert_eq!(os(&pamieci), os(&Pamieci::nowe()), "ziarno {ziarno}, zdarzenie {krok}");
            }
        }
    }

    #[test]
    fn test_widok_kroku_redakcja_i_poufny() {
        let mut c = TestKontekst {
            utajnij_fn: Some(Box::new(|t| t.replace("ghp_abc", "[ukryte]"))),
            poufny: true,
            ..Default::default()
        };
        let surowy = json!({
            "narzedzie": "bash",
            "argumenty": {"command": "ls", "i": "ukryte"},
            "wynik": "ghp_abc\n".repeat(100),
            "mysl": ""
        });
        let w = widok_kroku(&mut c, &surowy, false).unwrap();
        assert_eq!(pole(&w, "argumenty").and_then(Value::as_array).map(Vec::len), Some(1));
        assert!(pole(&w, "przyciete").and_then(Value::as_bool).unwrap_or(false));
        assert!(!tekst_pythona(pole(&w, "wynik").unwrap()).contains("ghp_abc"));
        let tajny = json!({
            "argumenty": {"path": "/home/x/.env", "content": "A=1\nB=2"},
            "wynik": "A=1"
        });
        let w = widok_kroku(&mut c, &tajny, false).unwrap();
        assert_eq!(pole(&w, "poufny").and_then(Value::as_bool), Some(true));
        assert!(pole(&w, "wynik").is_some_and(Value::is_null));
    }

    #[test]
    fn test_krok_hermesa_i_mysl_wynik_czas() {
        let wiersze = [
            wiersz(
                1,
                "assistant",
                "Sprawdzam.",
                100.0,
                vec![
                    ("mysl", json!("Muszę sprawdzić.")),
                    (
                        "tool_calls",
                        json!([{"id": "c1", "function": {"name": "terminal", "arguments": "{\"command\": \"ls\"}"}}]),
                    ),
                ],
            ),
            wiersz(
                2,
                "tool",
                "{\"output\": \"ok\", \"exit_code\": 0}",
                102.5,
                vec![("tool_call_id", json!("c1"))],
            ),
        ];
        let surowy = krok_hermesa(&wiersze, "c1").unwrap().unwrap();
        assert_eq!(pole(&surowy, "narzedzie").and_then(Value::as_str), Some("terminal"));
        assert_eq!(
            pole(&surowy, "mysl").and_then(Value::as_str),
            Some("Muszę sprawdzić.\n\nSprawdzam.")
        );
        assert_eq!(pole(&surowy, "wynik").and_then(Value::as_str), Some("ok"));
        assert_eq!(pole(&surowy, "czas_ms").and_then(Value::as_i64), Some(2500));
        assert!(krok_hermesa(&wiersze, "c9").unwrap().is_none());
    }
}
