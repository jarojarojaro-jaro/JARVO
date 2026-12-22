//! API pamięci Hermesa i sterowania kompilacją z `wiedza/wiedza.py` (c69cbc2b, bez zmian do 15860eb5):
//! linie 2608-3150 (`BladPamieci` i funkcje pamięci) oraz 393-598 (`pid_zyje` do `utf8_wyjscie`, w tym `Blokada`).
//!
//! `wywolaj(op, args, hermes)` przyjmuje nazwę funkcji z Pythona i obiekt nazwanych parametrów z oryginału.
//! `sk` to `{root, stan}` jako teksty, ścieżki są napisami, `meta`/`p` to obiekty pól oryginału (albo `null`).
//! Funkcje pamięci używają gotowych `jarvo_skarbiec::pamiec` i `jarvo_skarbiec::skarbiec`; `meta_agentow` woła
//! `crate::zapisy::meta_agentow`. Ten moduł nie otwiera żadnej bazy SQLite: `sk` służy tylko do operacji na plikach
//! skarbca, a jedyne wywołanie Hermesa to skaner zagrożeń `hermes("first_threat_message", [tekst, "strict"])`.
//!
//! Błędy `BladPamieci` wracają jako `Ok({"blad": opis, "kod": kod, "status": status, "dane": {...}})` (ta sama
//! umowa co `panel.rs`; cienki styk Pythona robi z tego `BladPamieci(kod, blad, status, **dane)`). Pozostałe
//! wyjątki to `Err(Blad)` (`ValueError`, `FileNotFoundError`, `OSError`, `TypeError`) z tekstami oryginału.
//!
//! Kontekstowe blokady (`zamek_pliku`, `zamek_pamieci`) i `Blokada` trzymają stan po identyfikatorze `u64`:
//! `zamek_pliku {p, czekaj_s?}` daje `{id, wzieta}`, `zamek_pamieci {plik, czekaj_s?, wymagaj?}` daje `id`
//! (albo błąd `zajeta` 503), a `zamek_pliku_zwolnij {id}` / `zamek_pamieci_zwolnij {id}` zwalniają.
//! `Blokada {stan, czekaj_s?}` daje `id`; metody to `Blokada.wez`, `Blokada.zwolnij`, `Blokada.powod`,
//! `Blokada.usun` (oraz aliasy `blokada_*`, `wez`, `zwolnij`, `powod`), wszystkie z argumentem `id`.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};

use serde_json::{json, Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, float_json, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::WINDOWS;
use jarvo_rdzen::system::py_strip;

use jarvo_skarbiec::pamiec::{
    ZamekPamieci, ZamekPliku, czytaj_pamiec, dopisz_szkic_pamieci, formatuj_wpis_listy, liczba,
    limity_pamieci, limity_z_configu, nazwa_pliku_pamieci, nazwy_agenta, notatka_pamieci,
    obecne_wpisy_listy, odchudz_pamiec, plik_pamieci, progi_pamieci, skrot_wpisu, synchronizuj_pamiec,
    wpisy_z_pamieci, zapisz_jak_hermes, zapisz_notatke_pamieci, zapisz_tozsamosc, zamek_pamieci,
    zamek_pliku, zapewnij_hub,
};
use jarvo_skarbiec::skarbiec::{
    ARCHIWUM_PAMIECI, Blokada, KOMPILACJA_NOC, KOMPILACJA_PO_AWARII_S, LIMITY_PAMIECI, PAMIEC_WOLNE_MIN,
    PAMIEC_WOLNE_PO, PLIKI_PAMIECI, PROFIL_TOZSAMOSCI, SEPARATOR_PAMIECI, STAN_PAMIECI, SZKIC_NAJSTARSZY_S,
    SZKIC_SPOKOJ_S, Skarbiec, ZAMEK_PAMIECI, pid_zyje, pora_kompilacji, zawiera_sekret, znacznik_blokady,
};

/// `STAN_KOMPILACJI` z `wiedza.py` (stała w `jarvo-skarbiec::skarbiec` nie jest publiczna).
pub const STAN_KOMPILACJI: &str = "wiedza-kompilacja.json";

/// `BladPamieci` z `wiedza.py`: zapis pamięci odrzucony (`kod`, `opis`, `status` HTTP i `dane` dla panelu).
#[derive(Debug, Clone)]
pub struct BladPamieci {
    pub kod: String,
    pub opis: String,
    pub status: i64,
    pub dane: Map<String, Value>,
}

impl BladPamieci {
    pub fn nowy(
        kod: impl Into<String>,
        opis: impl Into<String>,
        status: i64,
        dane: Map<String, Value>,
    ) -> Self {
        Self {
            kod: kod.into(),
            opis: opis.into(),
            status,
            dane,
        }
    }

    /// `BladPamieci.jako_json()` z oryginału: `{"blad": {"kod", "opis", **dane}}`.
    pub fn jako_json(&self) -> Value {
        let mut blad = Map::new();
        blad.insert("kod".to_owned(), Value::String(self.kod.clone()));
        blad.insert("opis".to_owned(), Value::String(self.opis.clone()));
        for (klucz, wartosc) in &self.dane {
            blad.insert(klucz.clone(), wartosc.clone());
        }
        let mut out = Map::new();
        out.insert("blad".to_owned(), Value::Object(blad));
        Value::Object(out)
    }

    /// Wynik `wywolaj` dla `BladPamieci`, zgodny z `panel.rs`: styk robi z tego
    /// `BladPamieci(kod, blad, status, **dane)`.
    pub fn jako_wynik(&self) -> Value {
        let mut out = Map::new();
        out.insert("blad".to_owned(), Value::String(self.opis.clone()));
        out.insert("kod".to_owned(), Value::String(self.kod.clone()));
        out.insert("status".to_owned(), Value::from(self.status));
        out.insert("dane".to_owned(), Value::Object(self.dane.clone()));
        Value::Object(out)
    }
}

impl std::fmt::Display for BladPamieci {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.opis)
    }
}

impl std::error::Error for BladPamieci {}

enum BladPm {
    Pamieci(BladPamieci),
    Zwykly(Blad),
}

impl From<Blad> for BladPm {
    fn from(blad: Blad) -> Self {
        BladPm::Zwykly(blad)
    }
}

impl From<BladPamieci> for BladPm {
    fn from(blad: BladPamieci) -> Self {
        BladPm::Pamieci(blad)
    }
}

type Rejestr<T> = LazyLock<Mutex<HashMap<u64, Arc<Mutex<T>>>>>;

static NASTEPNY_ID: AtomicU64 = AtomicU64::new(1);
static BLOKADY: Rejestr<Blokada> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ZAMKI_PLIKOW: Rejestr<ZamekPliku> = LazyLock::new(|| Mutex::new(HashMap::new()));
static ZAMKI_PAMIECI: Rejestr<ZamekPamieci> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn nastepny_id() -> u64 {
    NASTEPNY_ID.fetch_add(1, Ordering::Relaxed)
}

// ------------------------------------------------------------------------------------------------ argumenty

fn obiekt(args: &Value) -> Result<&Map<String, Value>, Blad> {
    args.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argumenty muszą być obiektem, jest {}", typ_pythona(args)),
        )
    })
}

fn brak_argumentu(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, format!("brak argumentu: {klucz}"))
}

fn zly_typ(klucz: &str, oczekiwany: &str, v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!("argument {klucz} musi być {oczekiwany}, jest {}", typ_pythona(v)),
    )
}

fn tekst_wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(zly_typ(klucz, "tekstem", v)),
        None => Err(brak_argumentu(klucz)),
    }
}

/// `str(wartość or "")` jak w oryginale.
fn tekst_lub_pusty(obj: &Map<String, Value>, klucz: &str) -> Result<String, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(String::new()),
        Some(Value::String(s)) => Ok(s.to_owned()),
        Some(v) if !prawdziwa(v) => Ok(String::new()),
        Some(v) => Ok(tekst_pythona(v)),
    }
}

fn sciezka(obj: &Map<String, Value>, klucz: &str) -> Result<PathBuf, Blad> {
    Ok(PathBuf::from(tekst_wymagany(obj, klucz)?))
}

fn int_wartosc(v: &Value, nazwa: &str) -> Result<i64, Blad> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| zly_typ(nazwa, "liczbą całkowitą", v))
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Ok(f as i64)
                } else {
                    Err(zly_typ(nazwa, "liczbą całkowitą", v))
                }
            } else {
                Err(zly_typ(nazwa, "liczbą całkowitą", v))
            }
        }
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        _ => Err(zly_typ(nazwa, "liczbą całkowitą", v)),
    }
}

fn int_arg(obj: &Map<String, Value>, klucz: &str) -> Result<i64, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    int_wartosc(v, klucz)
}

fn float_wartosc(v: &Value, nazwa: &str) -> Result<f64, Blad> {
    match v {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| zly_typ(nazwa, "liczbą", v)),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        _ => Err(zly_typ(nazwa, "liczbą", v)),
    }
}

fn float_arg(obj: &Map<String, Value>, klucz: &str) -> Result<f64, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    float_wartosc(v, klucz)
}

fn float_arg_lub(obj: &Map<String, Value>, klucz: &str, domyslna: f64) -> Result<f64, Blad> {
    match obj.get(klucz) {
        None | Some(Value::Null) => Ok(domyslna),
        Some(v) => float_wartosc(v, klucz),
    }
}

fn bool_arg(obj: &Map<String, Value>, klucz: &str, domyslna: bool) -> bool {
    obj.get(klucz).map(prawdziwa).unwrap_or(domyslna)
}

fn id_arg(obj: &Map<String, Value>) -> Result<u64, Blad> {
    let v = obj.get("id").ok_or_else(|| brak_argumentu("id"))?;
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Ok(u)
            } else if let Some(i) = n.as_i64() {
                u64::try_from(i)
                    .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "id musi być liczbą nieujemną"))
            } else {
                Err(zly_typ("id", "liczbą całkowitą", v))
            }
        }
        _ => Err(zly_typ("id", "liczbą całkowitą", v)),
    }
}

fn lista_tekstow(obj: &Map<String, Value>, klucz: &str) -> Result<Vec<String>, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    let Value::Array(lista) = v else {
        return Err(zly_typ(klucz, "listą tekstów", v));
    };
    let mut out = Vec::with_capacity(lista.len());
    for element in lista {
        let Value::String(s) = element else {
            return Err(zly_typ(klucz, "listą tekstów", element));
        };
        out.push(s.to_owned());
    }
    Ok(out)
}

fn meta_arg(obj: &Map<String, Value>) -> Result<Option<Map<String, Value>>, Blad> {
    match obj.get("meta") {
        None | Some(Value::Null) => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(mapa)) => Ok(Some(mapa.clone())),
        Some(v) => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(v)),
        )),
    }
}

fn p_arg(obj: &Map<String, Value>) -> Result<Option<Map<String, Value>>, Blad> {
    match obj.get("p") {
        None | Some(Value::Null) => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(mapa)) => Ok(Some(mapa.clone())),
        Some(v) => Err(zly_typ("p", "obiektem albo None", v)),
    }
}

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

fn skarbiec_arg(obj: &Map<String, Value>) -> Result<Skarbiec, Blad> {
    let v = obj.get("sk").ok_or_else(|| brak_argumentu("sk"))?;
    let Value::Object(mapa) = v else {
        return Err(zly_typ("sk", "obiektem {root, stan}", v));
    };
    let root = tekst_wymagany(mapa, "root")?;
    let stan = match mapa.get("stan") {
        Some(Value::String(s)) if !s.is_empty() => PathBuf::from(s.as_str()),
        None | Some(Value::Null) | Some(Value::String(_)) => stan_domyslny(Path::new(root)),
        Some(v) => return Err(zly_typ("sk.stan", "tekstem", v)),
    };
    Skarbiec::nowy(Path::new(root), &stan)
}

fn dane_indeksu(i: usize) -> Map<String, Value> {
    let mut dane = Map::new();
    dane.insert("indeks".to_owned(), Value::from(i as i64));
    dane
}

fn blad_zajeta(plik: &Path) -> BladPamieci {
    BladPamieci::nowy(
        "zajeta",
        format!(
            "{} zapisuje teraz Jarvo; spróbuj za chwilę",
            plik.file_name().and_then(|n| n.to_str()).unwrap_or("")
        ),
        503,
        Map::new(),
    )
}

// ------------------------------------------------------------------------------------------------ pamięć: sprawdzanie i zapis

fn sprawdz_wpisy_inner(
    wpisy: &Value,
    limit: i64,
    skaner: bool,
    hermes: &crate::Hermes<'_>,
) -> Result<Vec<String>, BladPm> {
    let Value::Array(lista) = wpisy else {
        return Err(BladPm::Pamieci(BladPamieci::nowy(
            "zly_wpis",
            "`wpisy` to lista tekstów",
            400,
            Map::new(),
        )));
    };
    let mut czyste: Vec<String> = Vec::new();
    for (i, w_val) in lista.iter().enumerate() {
        let Value::String(surowy) = w_val else {
            return Err(BladPm::Pamieci(BladPamieci::nowy(
                "zly_wpis",
                format!("wpis {} nie jest tekstem", i + 1),
                400,
                dane_indeksu(i),
            )));
        };
        let w = py_strip(&surowy.replace("\r\n", "\n")).to_owned();
        if w.is_empty() {
            return Err(BladPm::Pamieci(BladPamieci::nowy(
                "pusty_wpis",
                format!("wpis {} jest pusty (usuń go albo wpisz treść)", i + 1),
                400,
                dane_indeksu(i),
            )));
        }
        let proba = format!("a{SEPARATOR_PAMIECI}{w}{SEPARATOR_PAMIECI}b");
        if wpisy_z_pamieci(&proba) != vec!["a".to_owned(), w.clone(), "b".to_owned()] {
            return Err(BladPm::Pamieci(BladPamieci::nowy(
                "zly_wpis",
                format!(
                    "wpis {} ma znak „§” w osobnej linii (to separator wpisów)",
                    i + 1
                ),
                400,
                dane_indeksu(i),
            )));
        }
        if let Some(pos) = czyste.iter().position(|x| x == &w) {
            return Err(BladPm::Pamieci(BladPamieci::nowy(
                "zly_wpis",
                format!("wpis {} powtarza wpis {}", i + 1, pos + 1),
                400,
                dane_indeksu(i),
            )));
        }
        if let Some(sekret) = zawiera_sekret(&w) {
            return Err(BladPm::Pamieci(BladPamieci::nowy(
                "zly_wpis",
                format!("wpis {} zawiera sekret ({sekret}); sekrety tylko w sejfie", i + 1),
                400,
                dane_indeksu(i),
            )));
        }
        if skaner {
            let wynik = hermes("first_threat_message", json!([w.as_str(), "strict"]))?;
            if prawdziwa(&wynik) {
                let powod = tekst_pythona(&wynik);
                return Err(BladPm::Pamieci(BladPamieci::nowy(
                    "zly_wpis",
                    format!("wpis {}: {powod}", i + 1),
                    400,
                    dane_indeksu(i),
                )));
            }
        }
        czyste.push(w);
    }
    let uzyte = czyste.join(SEPARATOR_PAMIECI).chars().count() as i64;
    if uzyte > limit {
        let mut dane = Map::new();
        dane.insert("limit".to_owned(), Value::from(limit));
        dane.insert("uzyte".to_owned(), Value::from(uzyte));
        return Err(BladPm::Pamieci(BladPamieci::nowy(
            "limit",
            format!("{uzyte} znaków z {limit}: skróć albo usuń wpisy"),
            400,
            dane,
        )));
    }
    Ok(czyste)
}

fn stan_pamieci_value(
    profil: &Path,
    cel: &str,
    meta: Option<&Map<String, Value>>,
) -> Result<Value, Blad> {
    let p = czytaj_pamiec(&plik_pamieci(profil, cel)?)?;
    let (m, u) = limity_pamieci(profil);
    let limit = if cel == "memory" { m } else { u };
    let nazwa_profilu = profil.file_name().and_then(|n| n.to_str()).unwrap_or("");
    let nazwa_pliku = nazwa_pliku_pamieci(cel)?;
    let notatka = notatka_pamieci(nazwa_profilu, cel, meta)?.0;
    let mut out = p;
    out.insert("limit".to_owned(), Value::from(limit));
    out.insert(
        "plik".to_owned(),
        Value::String(format!(
            "profiles/{nazwa_profilu}/memories/{nazwa_pliku}"
        )),
    );
    out.insert("notatka".to_owned(), Value::String(notatka));
    Ok(Value::Object(out))
}

fn op_zapisz_pamiec(
    obj: &Map<String, Value>,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, BladPm> {
    let profil = sciezka(obj, "profil")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let plik = plik_pamieci(&profil, cel)?;
    let (m, u) = limity_pamieci(&profil);
    let limit = if cel == "memory" { m } else { u };
    let puste = Value::Null;
    let wpisy = obj.get("wpisy").unwrap_or(&puste);
    let skaner = obj.get("skaner").is_some_and(prawdziwa);
    let czyste = sprawdz_wpisy_inner(wpisy, limit, skaner, hermes)?;
    let meta = meta_arg(obj)?;
    let zamek = zamek_pamieci(&plik, 10.0, false).ok_or_else(|| blad_zajeta(&plik))?;
    let teraz = czytaj_pamiec(&plik)?;
    let wersja = tekst_lub_pusty(obj, "wersja")?;
    let teraz_wersja = teraz
        .get("wersja")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if wersja != teraz_wersja {
        let aktualna = stan_pamieci_value(&profil, cel, meta.as_ref())?;
        let mut dane = Map::new();
        dane.insert("aktualna".to_owned(), aktualna);
        return Err(BladPm::Pamieci(BladPamieci::nowy(
            "zmieniona",
            "pamięć zmieniła się w międzyczasie (agent albo inne okno); wczytaj ponownie",
            409,
            dane,
        )));
    }
    let tresc = czyste.join(SEPARATOR_PAMIECI);
    let ochrona = plik.with_extension("mozg.json");
    let skroty: Vec<Value> = czyste
        .iter()
        .map(|w| Value::String(skrot_wpisu(w)))
        .collect();
    let teraz_wpisy: Vec<String> = teraz
        .get("wpisy")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect::<Vec<String>>()
        })
        .unwrap_or_default();
    if !ochrona.exists() || teraz_wpisy != czyste {
        let json = dumps(&Value::Array(skroty), true, false, None);
        przenosne::zapisz_tekst(&ochrona, &json, None)?;
    }
    let os_ls = if WINDOWS { "\r\n" } else { "\n" };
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
    Ok(stan_pamieci_value(&profil, cel, meta.as_ref())?)
}

fn op_sprawdz_wpisy(
    obj: &Map<String, Value>,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, BladPm> {
    let puste = Value::Null;
    let wpisy = obj.get("wpisy").unwrap_or(&puste);
    let limit = int_arg(obj, "limit")?;
    let skaner = obj.get("skaner").is_some_and(prawdziwa);
    let czyste = sprawdz_wpisy_inner(wpisy, limit, skaner, hermes)?;
    Ok(Value::Array(
        czyste.into_iter().map(Value::String).collect(),
    ))
}

// ------------------------------------------------------------------------------------------------ pamięć: operacje

fn op_plik_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let profil = sciezka(obj, "profil")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let p = plik_pamieci(&profil, cel)?;
    Ok(Value::String(tekst_sciezki(&p)))
}

fn op_wpisy_z_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let surowy = tekst_wymagany(obj, "surowy")?;
    Ok(Value::Array(
        wpisy_z_pamieci(surowy)
            .into_iter()
            .map(Value::String)
            .collect(),
    ))
}

fn op_czytaj_pamiec(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let plik = sciezka(obj, "plik")?;
    Ok(Value::Object(czytaj_pamiec(&plik)?))
}

fn op_limity_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let profil = sciezka(obj, "profil")?;
    let (m, u) = limity_pamieci(&profil);
    let mut out = Map::new();
    out.insert("memory".to_owned(), Value::from(m));
    out.insert("user".to_owned(), Value::from(u));
    Ok(Value::Object(out))
}

fn op_limity_z_configu(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let profil = sciezka(obj, "profil")?;
    let Some(mapa) = limity_z_configu(&profil) else {
        return Ok(Value::Null);
    };
    let mut out = Map::new();
    if let Some(v) = mapa.get("memory") {
        out.insert("memory".to_owned(), Value::from(*v));
    }
    if let Some(v) = mapa.get("user") {
        out.insert("user".to_owned(), Value::from(*v));
    }
    Ok(Value::Object(out))
}

fn op_meta_agentow(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let stan = sciezka(obj, "stan")?;
    Ok(Value::Object(crate::zapisy::meta_agentow(&stan)?))
}

fn op_nazwy_agenta(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let agent = tekst_wymagany(obj, "agent")?;
    let meta = meta_arg(obj)?;
    let (hub, k, s) = nazwy_agenta(agent, meta.as_ref());
    Ok(Value::Array(vec![
        Value::String(hub),
        Value::String(k),
        Value::String(s),
    ]))
}

fn op_notatka_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let agent = tekst_wymagany(obj, "agent")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let meta = meta_arg(obj)?;
    let (rel, tytul, opis, hub) = notatka_pamieci(agent, cel, meta.as_ref())?;
    Ok(Value::Array(vec![
        Value::String(rel),
        Value::String(tytul),
        Value::String(opis),
        Value::String(hub),
    ]))
}

fn op_stan_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let profil = sciezka(obj, "profil")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let meta = meta_arg(obj)?;
    stan_pamieci_value(&profil, cel, meta.as_ref())
}

fn op_zapisz_jak_hermes(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let plik = sciezka(obj, "plik")?;
    let tresc = tekst_wymagany(obj, "tresc")?;
    zapisz_jak_hermes(&plik, tresc)?;
    Ok(Value::Null)
}

fn op_liczba(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let n = int_arg(obj, "n")?;
    let n = usize::try_from(n)
        .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "n musi być liczbą nieujemną"))?;
    let jeden = tekst_wymagany(obj, "jeden")?;
    let kilka = tekst_wymagany(obj, "kilka")?;
    let wiele = tekst_wymagany(obj, "wiele")?;
    Ok(Value::String(liczba(n, jeden, kilka, wiele)))
}

fn op_zapisz_tozsamosc(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_arg(obj)?;
    let rel = tekst_wymagany(obj, "rel")?;
    let body = tekst_wymagany(obj, "body")?;
    let zmieniono = tekst_wymagany(obj, "zmieniono")?;
    let plik = tekst_wymagany(obj, "plik")?;
    let edycja = tekst_wymagany(obj, "edycja")?;
    let pamiec = tekst_lub_pusty(obj, "pamiec")?;
    let sekcje = bool_arg(obj, "sekcje", false);
    let profil = tekst_lub_pusty(obj, "profil")?;
    let wynik = zapisz_tozsamosc(
        &sk, rel, body, zmieniono, plik, edycja, &pamiec, sekcje, &profil,
    )?;
    Ok(Value::Bool(wynik))
}

fn op_zapewnij_hub(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_arg(obj)?;
    let folder = tekst_wymagany(obj, "folder")?;
    Ok(Value::Bool(zapewnij_hub(&sk, folder)?))
}

fn op_zapisz_notatke_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_arg(obj)?;
    let profil = sciezka(obj, "profil")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let p = p_arg(obj)?;
    let agent = match obj.get("agent") {
        None | Some(Value::Null) => PROFIL_TOZSAMOSCI.to_owned(),
        Some(Value::String(s)) => s.to_owned(),
        Some(v) => return Err(zly_typ("agent", "tekstem", v)),
    };
    let meta = meta_arg(obj)?;
    let wynik = zapisz_notatke_pamieci(&sk, &profil, cel, p.as_ref(), &agent, meta.as_ref())?;
    Ok(Value::Bool(wynik))
}

fn op_skrot_wpisu(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let w = tekst_wymagany(obj, "w")?;
    Ok(Value::String(skrot_wpisu(w)))
}

fn op_formatuj_wpis_listy(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let w = tekst_wymagany(obj, "w")?;
    Ok(Value::String(formatuj_wpis_listy(w)))
}

fn op_obecne_wpisy_listy(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let plik = sciezka(obj, "plik")?;
    let etykieta = tekst_wymagany(obj, "etykieta")?;
    let mut lista: Vec<String> = obecne_wpisy_listy(&plik, etykieta).into_iter().collect();
    lista.sort();
    Ok(Value::Array(
        lista.into_iter().map(Value::String).collect(),
    ))
}

fn op_dopisz_szkic_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_arg(obj)?;
    let agent = tekst_wymagany(obj, "agent")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let wpisy = lista_tekstow(obj, "wpisy")?;
    let marka = tekst_lub_pusty(obj, "marka")?;
    let rel = dopisz_szkic_pamieci(&sk, agent, cel, &wpisy, &marka)?;
    Ok(Value::String(rel))
}

fn op_odchudz_pamiec(obj: &Map<String, Value>, pelny: bool) -> Result<Value, Blad> {
    let profil = sciezka(obj, "profil")?;
    let cel = tekst_wymagany(obj, "cel")?;
    let w_skarbcu = lista_tekstow(obj, "w_skarbcu")?;
    let (zdjete, po, nieudane) = odchudz_pamiec(&profil, cel, &w_skarbcu);
    if !pelny {
        return Ok(Value::Array(
            zdjete.into_iter().map(Value::String).collect(),
        ));
    }
    let po_val = match po {
        Some(mapa) => Value::Object(mapa),
        None => Value::Null,
    };
    Ok(Value::Array(vec![
        Value::Array(zdjete.into_iter().map(Value::String).collect()),
        po_val,
        Value::Bool(nieudane),
    ]))
}

fn op_synchronizuj_pamiec(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let sk = skarbiec_arg(obj)?;
    let profil = sciezka(obj, "profil")?;
    let agent = tekst_wymagany(obj, "agent")?;
    let marka = tekst_lub_pusty(obj, "marka")?;
    let wynik = synchronizuj_pamiec(&sk, &profil, agent, &marka)?;
    Ok(Value::Object(wynik))
}

fn op_progi_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let limit = int_arg(obj, "limit")?;
    let (pelna, po) = progi_pamieci(limit);
    Ok(Value::Array(vec![Value::from(pelna), Value::from(po)]))
}

// ------------------------------------------------------------------------------------------------ blokady i zamki

fn op_zamek_pliku(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let p = sciezka(obj, "p")?;
    let czekaj_s = float_arg_lub(obj, "czekaj_s", 5.0)?;
    let zamek = zamek_pliku(&p, czekaj_s)?;
    let wzieta = match &zamek {
        ZamekPliku::Wziety(_) => true,
        ZamekPliku::Zajety => false,
    };
    let id = nastepny_id();
    ZAMKI_PLIKOW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(Mutex::new(zamek)));
    let mut out = Map::new();
    out.insert("id".to_owned(), Value::from(id));
    out.insert("wzieta".to_owned(), Value::Bool(wzieta));
    Ok(Value::Object(out))
}

fn op_zwolnij_zamek_pliku(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(obj)?;
    let usuniety = ZAMKI_PLIKOW
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    drop(usuniety);
    Ok(Value::Null)
}

fn op_zamek_pamieci(obj: &Map<String, Value>) -> Result<Value, BladPm> {
    let plik = sciezka(obj, "plik")?;
    let czekaj_s = float_arg_lub(obj, "czekaj_s", 10.0)?;
    let wymagaj = bool_arg(obj, "wymagaj", false);
    let zamek = zamek_pamieci(&plik, czekaj_s, wymagaj).ok_or_else(|| blad_zajeta(&plik))?;
    let id = nastepny_id();
    ZAMKI_PAMIECI
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(Mutex::new(zamek)));
    Ok(Value::from(id))
}

fn op_zwolnij_zamek_pamieci(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(obj)?;
    let usuniety = ZAMKI_PAMIECI
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    drop(usuniety);
    Ok(Value::Null)
}

fn op_blokada(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let stan = sciezka(obj, "stan")?;
    let czekaj_s = float_arg_lub(obj, "czekaj_s", 0.0)?;
    let blokada = Blokada::nowa(&stan, czekaj_s);
    let id = nastepny_id();
    BLOKADY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(Mutex::new(blokada)));
    Ok(Value::from(id))
}

fn blokada_z_id(obj: &Map<String, Value>) -> Result<Arc<Mutex<Blokada>>, Blad> {
    let id = id_arg(obj)?;
    BLOKADY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("nieznana blokada: {id}")))
}

fn op_blokada_wez(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let blokada = blokada_z_id(obj)?;
    let mut straz = blokada.lock().unwrap_or_else(|e| e.into_inner());
    Ok(Value::Bool(straz.wez()?))
}

fn op_blokada_zwolnij(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let blokada = blokada_z_id(obj)?;
    let mut straz = blokada.lock().unwrap_or_else(|e| e.into_inner());
    straz.zwolnij()?;
    Ok(Value::Null)
}

fn op_blokada_powod(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let blokada = blokada_z_id(obj)?;
    let straz = blokada.lock().unwrap_or_else(|e| e.into_inner());
    Ok(Value::String(straz.powod()))
}

fn op_blokada_usun(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let id = id_arg(obj)?;
    let usuniety = BLOKADY
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .remove(&id);
    drop(usuniety);
    Ok(Value::Null)
}

// ------------------------------------------------------------------------------------------------ sterowanie kompilacją

fn op_pid_zyje(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let pid = int_arg(obj, "pid")?;
    Ok(Value::Bool(pid_zyje(pid)))
}

fn op_znacznik_blokady(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let stan = sciezka(obj, "stan")?;
    Ok(znacznik_blokady(&stan)?.unwrap_or(Value::Null))
}

fn ostatnia_noc_oblicz(teraz: f64, pora: (i64, i64)) -> f64 {
    use chrono::{Local, LocalResult, TimeZone};
    let sek = teraz.floor() as i64;
    let nanos = ((teraz - teraz.floor()) * 1_000_000_000.0)
        .round()
        .clamp(0.0, 999_999_999.0) as u32;
    let chwila = match Local.timestamp_opt(sek, nanos) {
        LocalResult::Single(c) => c,
        LocalResult::Ambiguous(c, _) => c,
        LocalResult::None => return 0.0,
    };
    let mut noc = chwila
        .date_naive()
        .and_hms_opt(pora.0 as u32, pora.1 as u32, 0)
        .unwrap_or_else(|| chwila.naive_local());
    if noc > chwila.naive_local() {
        noc -= chrono::Duration::days(1);
    }
    match Local.from_local_datetime(&noc) {
        LocalResult::Single(t) => t.timestamp() as f64,
        LocalResult::Ambiguous(a, _) => a.timestamp() as f64,
        LocalResult::None => noc.and_utc().timestamp() as f64,
    }
}

fn op_ostatnia_noc(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let teraz = float_arg(obj, "teraz")?;
    let pora = match obj.get("pora") {
        None | Some(Value::Null) => KOMPILACJA_NOC,
        Some(Value::Array(lista)) if lista.len() == 2 => {
            let godzina = int_wartosc(&lista[0], "pora[0]")?;
            let minuta = int_wartosc(&lista[1], "pora[1]")?;
            (godzina, minuta)
        }
        Some(v) => return Err(zly_typ("pora", "parą [godzina, minuta]", v)),
    };
    Ok(Value::from(ostatnia_noc_oblicz(teraz, pora)))
}

fn stan_kompilacji_oblicz(stan: &Path) -> (f64, bool) {
    let p = stan.join(STAN_KOMPILACJI);
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return (0.0, false),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return (0.0, false),
    };
    let Value::Object(mapa) = dane else {
        return (0.0, false);
    };
    let ostatnia_val = mapa.get("ostatnia").cloned().unwrap_or(Value::Null);
    let ostatnia = if prawdziwa(&ostatnia_val) {
        match float_json(&ostatnia_val) {
            Ok(x) => x,
            Err(_) => return (0.0, false),
        }
    } else {
        0.0
    };
    let raport = mapa.get("raport").cloned().unwrap_or(Value::Null);
    let przerwana = if prawdziwa(&raport) {
        match raport {
            Value::Object(r) => r.get("przerwana").is_some_and(prawdziwa),
            _ => return (0.0, false),
        }
    } else {
        false
    };
    (ostatnia, przerwana)
}

fn op_stan_kompilacji(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let stan = sciezka(obj, "stan")?;
    let (ostatnia, przerwana) = stan_kompilacji_oblicz(&stan);
    Ok(Value::Array(vec![
        Value::from(ostatnia),
        Value::Bool(przerwana),
    ]))
}

fn op_pora_kompilacji(obj: &Map<String, Value>) -> Result<Value, Blad> {
    let skarbiec = sciezka(obj, "skarbiec")?;
    let stan = sciezka(obj, "stan")?;
    let teraz = float_arg(obj, "teraz")?;
    Ok(Value::Bool(pora_kompilacji(&skarbiec, &stan, teraz)?))
}

fn op_utf8_wyjscie() -> Result<Value, Blad> {
    Ok(Value::Null)
}

fn op_plik_pamieci_const() -> Value {
    let mut mapa = Map::new();
    for &(cel, plik) in PLIKI_PAMIECI.iter() {
        mapa.insert(cel.to_owned(), Value::String(plik.to_owned()));
    }
    Value::Object(mapa)
}

fn op_limity_pamieci_const() -> Value {
    let mut mapa = Map::new();
    mapa.insert("memory".to_owned(), Value::from(LIMITY_PAMIECI.0));
    mapa.insert("user".to_owned(), Value::from(LIMITY_PAMIECI.1));
    Value::Object(mapa)
}

// ------------------------------------------------------------------------------------------------ dyspozytor

/// Wywołanie funkcji z `wiedza/wiedza.py` po nazwie (`op`) i obiekcie nazwanych parametrów (`args`).
pub fn wywolaj(
    op: &str,
    args: &Value,
    hermes: &crate::Hermes<'_>,
) -> Result<Value, Blad> {
    let operacja = op.strip_prefix("wiedza.").unwrap_or(op);
    let obj = obiekt(args)?;
    let z = |r: Result<Value, Blad>| r.map_err(BladPm::Zwykly);
    let wynik: Result<Value, BladPm> = match operacja {
        // API pamięci (wiedza.py 2608-3150)
        "plik_pamieci" => z(op_plik_pamieci(obj)),
        "wpisy_z_pamieci" => z(op_wpisy_z_pamieci(obj)),
        "czytaj_pamiec" => z(op_czytaj_pamiec(obj)),
        "_limity_pamieci_z_configu" | "limity_pamieci_z_configu" => z(op_limity_z_configu(obj)),
        "limity_pamieci" => z(op_limity_pamieci(obj)),
        "zamek_pliku" => z(op_zamek_pliku(obj)),
        "zamek_pliku_zwolnij" | "zamek_pliku.zwolnij" => z(op_zwolnij_zamek_pliku(obj)),
        "zamek_pamieci" => op_zamek_pamieci(obj),
        "zamek_pamieci_zwolnij" | "zamek_pamieci.zwolnij" => z(op_zwolnij_zamek_pamieci(obj)),
        "_zapisz_jak_hermes" | "zapisz_jak_hermes" => z(op_zapisz_jak_hermes(obj)),
        "sprawdz_wpisy" => op_sprawdz_wpisy(obj, hermes),
        "meta_agentow" => z(op_meta_agentow(obj)),
        "nazwy_agenta" => z(op_nazwy_agenta(obj)),
        "notatka_pamieci" => z(op_notatka_pamieci(obj)),
        "stan_pamieci" => z(op_stan_pamieci(obj)),
        "zapisz_pamiec" => op_zapisz_pamiec(obj, hermes),
        "_liczba" | "liczba" => z(op_liczba(obj)),
        "_zapisz_tozsamosc" | "zapisz_tozsamosc" => z(op_zapisz_tozsamosc(obj)),
        "zapewnij_hub" => z(op_zapewnij_hub(obj)),
        "zapisz_notatke_pamieci" => z(op_zapisz_notatke_pamieci(obj)),
        "_skrot_wpisu" | "skrot_wpisu" => z(op_skrot_wpisu(obj)),
        "_formatuj_wpis_listy" | "formatuj_wpis_listy" => z(op_formatuj_wpis_listy(obj)),
        "_obecne_wpisy_listy" | "obecne_wpisy_listy" => z(op_obecne_wpisy_listy(obj)),
        "_dopisz_szkic_pamieci" | "dopisz_szkic_pamieci" => z(op_dopisz_szkic_pamieci(obj)),
        "_odchudz_pamiec" => z(op_odchudz_pamiec(obj, true)),
        "odchudz_pamiec" => z(op_odchudz_pamiec(obj, false)),
        "synchronizuj_pamiec" => z(op_synchronizuj_pamiec(obj)),
        "progi_pamieci" => z(op_progi_pamieci(obj)),
        // sterowanie kompilacją i blokadą (wiedza.py 393-598)
        "pid_zyje" => z(op_pid_zyje(obj)),
        "znacznik_blokady" => z(op_znacznik_blokady(obj)),
        "ostatnia_noc" => z(op_ostatnia_noc(obj)),
        "stan_kompilacji" => z(op_stan_kompilacji(obj)),
        "pora_kompilacji" => z(op_pora_kompilacji(obj)),
        "utf8_wyjscie" => z(op_utf8_wyjscie()),
        "Blokada" | "blokada" => z(op_blokada(obj)),
        "Blokada.wez" | "Blokada.__enter__" | "blokada_wez" | "blokada_enter" | "wez" => {
            z(op_blokada_wez(obj))
        }
        "Blokada.zwolnij" | "Blokada.__exit__" | "blokada_zwolnij" | "blokada_exit" | "zwolnij" => {
            z(op_blokada_zwolnij(obj))
        }
        "Blokada.powod" | "blokada_powod" | "powod" => z(op_blokada_powod(obj)),
        "Blokada.usun" | "blokada_usun" | "usun_blokade" => z(op_blokada_usun(obj)),
        // stałe pamięci i kompilacji
        "PLIKI_PAMIECI" => Ok(op_plik_pamieci_const()),
        "LIMITY_PAMIECI" => Ok(op_limity_pamieci_const()),
        "SEPARATOR_PAMIECI" => Ok(Value::String(SEPARATOR_PAMIECI.to_owned())),
        "STAN_PAMIECI" => Ok(Value::String(STAN_PAMIECI.to_owned())),
        "ARCHIWUM_PAMIECI" => Ok(Value::String(ARCHIWUM_PAMIECI.to_owned())),
        "ZAMEK_PAMIECI" => Ok(Value::String(ZAMEK_PAMIECI.to_owned())),
        "PROFIL_TOZSAMOSCI" => Ok(Value::String(PROFIL_TOZSAMOSCI.to_owned())),
        "PAMIEC_WOLNE_MIN" => Ok(Value::from(PAMIEC_WOLNE_MIN)),
        "PAMIEC_WOLNE_PO" => Ok(Value::from(PAMIEC_WOLNE_PO)),
        "SZKIC_SPOKOJ_S" => Ok(Value::from(SZKIC_SPOKOJ_S)),
        "SZKIC_NAJSTARSZY_S" => Ok(Value::from(SZKIC_NAJSTARSZY_S)),
        "KOMPILACJA_PO_AWARII_S" => Ok(Value::from(KOMPILACJA_PO_AWARII_S as i64)),
        "KOMPILACJA_NOC" => Ok(Value::Array(vec![
            Value::from(KOMPILACJA_NOC.0),
            Value::from(KOMPILACJA_NOC.1),
        ])),
        "STAN_KOMPILACJI" => Ok(Value::String(STAN_KOMPILACJI.to_owned())),
        _ => Err(BladPm::Zwykly(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja pamięci: {op}"),
        ))),
    };
    match wynik {
        Ok(v) => Ok(v),
        Err(BladPm::Zwykly(b)) => Err(b),
        Err(BladPm::Pamieci(bp)) => Ok(bp.jako_wynik()),
    }
}
