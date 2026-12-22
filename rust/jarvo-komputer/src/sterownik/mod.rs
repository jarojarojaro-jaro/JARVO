//! Sterownik ekranu przeglądarki Jarva przez CDP: rdzeń stanu, błędy, okna, cele i pobrania.
//! Przekład 1:1 z `komputer/sterownik_cdp.py` (wyrocznia c69cbc2b).

#[allow(unused_imports)]
use std::collections::{HashMap, HashSet, VecDeque};
#[allow(unused_imports)]
use std::path::{Path, PathBuf};
#[allow(unused_imports)]
use std::sync::{Arc, Condvar, LazyLock, Mutex, MutexGuard, OnceLock, Weak};
#[allow(unused_imports)]
use std::time::{Duration, Instant};

use indexmap::IndexMap;
use jarvo_rdzen::komputer_cdp::{BladCdp, Oczekiwanie, Przegladarka, Sluchacz};
use serde_json::{json, Map, Value};

mod stale;
pub(crate) use stale::*;

mod cele;
mod okna;
mod pobrania;

pub(crate) type Wynik<T> = Result<T, Blad>;
pub(crate) type Cel = (String, i64, Option<String>);
pub(crate) type Mapa = HashMap<i64, Cel>;

#[derive(Debug, Clone)]
pub(crate) struct Blad {
    pub(crate) kod: String,
    pub(crate) tekst: String,
    pub(crate) dane: Value,
}

impl Blad {
    pub(crate) fn nowy(kod: &str, tekst: impl Into<String>) -> Self {
        Self {
            kod: kod.to_owned(),
            tekst: tekst.into(),
            dane: Value::Object(Map::new()),
        }
    }

    pub(crate) fn z(mut self, dane: Value) -> Self {
        self.dane = dane;
        self
    }

    pub(crate) fn odpowiedz(self) -> Value {
        blad(&self.kod, self.tekst, self.dane)
    }
}

impl From<BladCdp> for Blad {
    fn from(blad: BladCdp) -> Self {
        match blad {
            BladCdp::KoniecPrzegladarki { .. } => Blad::nowy(
                "przegladarka",
                "przeglądarka Jarva nie działa (usługa uruchomi ją ponownie)",
            ),
            BladCdp::Blad { tekst, .. } | BladCdp::KoniecCelu { tekst, .. } => {
                Blad::nowy("cdp", format!("przeglądarka: {tekst}"))
            }
            BladCdp::Przerwane(e) | BladCdp::System(e) => {
                Blad::nowy("cdp", format!("przeglądarka: {e}"))
            }
            BladCdp::ZlyStatus(s) => {
                Blad::nowy("cdp", format!("przeglądarka: invalid wait status: {s}"))
            }
        }
    }
}

pub(crate) fn wynik(tekst: impl Into<String>, sc: Value) -> Value {
    let tekst = tekst.into();
    let mut structured = Map::new();
    structured.insert("ok".to_owned(), Value::Bool(true));
    structured.insert("message".to_owned(), Value::String(tekst.clone()));
    if let Value::Object(mapa) = sc {
        for (k, v) in mapa {
            structured.insert(k, v);
        }
    }
    let mut root = Map::new();
    root.insert(
        "content".to_owned(),
        json!([{"type": "text", "text": &tekst}]),
    );
    root.insert("structuredContent".to_owned(), Value::Object(structured));
    root.insert("isError".to_owned(), Value::Bool(false));
    Value::Object(root)
}

pub(crate) fn blad(kod: &str, tekst: impl Into<String>, sc: Value) -> Value {
    let tekst = tekst.into();
    let mut structured = Map::new();
    structured.insert("ok".to_owned(), Value::Bool(false));
    structured.insert("code".to_owned(), Value::String(kod.to_owned()));
    structured.insert("message".to_owned(), Value::String(tekst.clone()));
    if let Value::Object(mapa) = sc {
        for (k, v) in mapa {
            structured.insert(k, v);
        }
    }
    let mut root = Map::new();
    root.insert(
        "content".to_owned(),
        json!([{"type": "text", "text": &tekst}]),
    );
    root.insert("isError".to_owned(), Value::Bool(true));
    root.insert("structuredContent".to_owned(), Value::Object(structured));
    Value::Object(root)
}

pub(crate) fn czas() -> f64 {
    static START: LazyLock<Instant> = LazyLock::new(Instant::now);
    START.elapsed().as_secs_f64()
}

pub(crate) fn czas_epoch() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub(crate) fn zamek<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) fn prawda(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

pub(crate) fn tekst_py(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => "None".to_owned(),
        Some(Value::Bool(true)) => "True".to_owned(),
        Some(Value::Bool(false)) => "False".to_owned(),
        Some(Value::String(s)) => s.clone(),
        Some(other) => other.to_string(),
    }
}

pub(crate) fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(val) if prawda(val) => tekst_py(Some(val)),
        _ => String::new(),
    }
}

pub(crate) fn tekst_lub(v: Option<&Value>, domyslny: &str) -> String {
    let s = tekst_lub_pusty(v);
    if s.is_empty() {
        domyslny.to_owned()
    } else {
        s
    }
}

pub(crate) fn przyciety(tekst: &str, maks: usize) -> String {
    tekst.chars().take(maks).collect()
}

pub(crate) fn round_py(x: f64) -> i64 {
    x.round_ties_even() as i64
}

pub(crate) fn zaokraglij_3(x: f64) -> f64 {
    (x * 1000.0).round_ties_even() / 1000.0
}

pub(crate) fn jako_nr(v: &Value) -> Option<u64> {
    match v {
        Value::Number(n) => {
            if let Some(u) = n.as_u64() {
                Some(u)
            } else if let Some(i) = n.as_i64() {
                u64::try_from(i).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f >= 0.0 && f <= u64::MAX as f64 {
                    Some(f.trunc() as u64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::String(s) => {
            let t = s.trim();
            if let Ok(u) = t.parse::<u64>() {
                Some(u)
            } else {
                t.parse::<i128>().ok().and_then(|i| u64::try_from(i).ok())
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

pub(crate) fn jako_i64_val(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() {
                    Some(f.trunc() as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::String(s) => s.trim().parse::<i64>().ok(),
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

pub(crate) fn pid_rowny(v: &Value, pid: Option<i32>) -> bool {
    match (v, pid) {
        (Value::Number(n), Some(p)) => {
            if let Some(i) = n.as_i64() {
                i == p as i64
            } else if let Some(u) = n.as_u64() {
                u == p as u64
            } else if let Some(f) = n.as_f64() {
                f == p as f64
            } else {
                false
            }
        }
        (Value::Bool(b), Some(p)) => (*b as i32) == p,
        _ => false,
    }
}

pub(crate) fn schemat_zakazany(url: &str) -> bool {
    let u = url.to_lowercase();
    SCHEMATY_ZAKAZANE.iter().any(|p| u.starts_with(*p))
}

pub(crate) fn puste_adresy(url: &str) -> bool {
    PUSTE_ADRESY.iter().any(|a| *a == url)
}

pub(crate) fn sesja_wartosc(sesja: Option<&str>) -> Option<Value> {
    sesja.map(|s| Value::String(s.to_owned()))
}

pub(crate) fn zwieksz_statystyke_w(stan: &mut Stan, klucz: &str) {
    if let Some(mapa) = stan.statystyki.as_object_mut() {
        let nowa = mapa.get(klucz).and_then(Value::as_i64).unwrap_or(0) + 1;
        mapa.insert(klucz.to_owned(), json!(nowa));
    }
}

pub(crate) fn przypisz_w_stanie(stan: &mut Stan, okno: &Okno, wl: &str) {
    {
        let mut d = okno.stan();
        d.wlasciciel = Some(wl.to_owned());
        d.byly = Some(wl.to_owned());
    }
    stan.aktywne_wl.insert(wl.to_owned(), okno.nr);
}

/// Marki `navigator.userAgentData` tak, jak liczy je Chromium tej wersji (marka-zmyłka GREASE, Chromium i `marka`).
pub(crate) fn marki_chromium(pelna: &str, marka: Option<&str>) -> (Vec<Value>, Vec<Value>) {
    let pierwszy = pelna.split('.').next().unwrap_or("");
    let glowna: i64 = if pierwszy.is_empty() {
        0
    } else {
        pierwszy.parse().unwrap_or(0)
    };
    let znaki = (" ", "(", ":", "-", ".", "/", ")", ";", "=", "?", "_");
    let i1 = glowna.rem_euclid(11) as usize;
    let i2 = (glowna + 1).rem_euclid(11) as usize;
    let zmylka = format!("Not{}A{}Brand", znaki[i1], znaki[i2]);
    let wersje = ["8", "99", "24"];
    let wersja = wersje[glowna.rem_euclid(3) as usize];
    let zmylka_t = (
        zmylka,
        wersja.to_owned(),
        format!("{wersja}.0.0.0"),
    );
    let chromium = (
        "Chromium".to_owned(),
        glowna.to_string(),
        pelna.to_owned(),
    );
    let kolej: Vec<(String, String, String)> = if let Some(marka) = marka.filter(|m| !m.is_empty()) {
        let kolejnosc: [(usize, usize, usize); 6] = [
            (0, 1, 2),
            (0, 2, 1),
            (1, 0, 2),
            (1, 2, 0),
            (2, 0, 1),
            (2, 1, 0),
        ];
        let k = kolejnosc[glowna.rem_euclid(6) as usize];
        let wpisy = [
            zmylka_t,
            chromium,
            (marka.to_owned(), glowna.to_string(), pelna.to_owned()),
        ];
        let mut kolej: Vec<Option<(String, String, String)>> = vec![None, None, None];
        for (miejsce, wpis) in k.into_iter().zip(wpisy.into_iter()) {
            kolej[miejsce] = Some(wpis);
        }
        kolej.into_iter().flatten().collect()
    } else if glowna.rem_euclid(2) != 0 {
        vec![chromium, zmylka_t]
    } else {
        vec![zmylka_t, chromium]
    };
    let krotkie = kolej
        .iter()
        .map(|(m, w, _)| json!({"brand": m, "version": w}))
        .collect();
    let pelne = kolej
        .iter()
        .map(|(m, _, p)| json!({"brand": m, "version": p}))
        .collect();
    (krotkie, pelne)
}

#[derive(Debug)]
pub(crate) struct DaneOkna {
    pub(crate) tytul: String,
    pub(crate) url: String,
    pub(crate) dialog: Option<Value>,
    pub(crate) gmail_3ds: Option<u64>,
    pub(crate) wybor_pliku: Option<Value>,
    pub(crate) wybor_wlasciciela: Option<Value>,
    pub(crate) fokus_oceniony: Option<(Option<Cel>, f64)>,
    pub(crate) pasek: Option<String>,
    pub(crate) ramki: IndexMap<String, String>,
    pub(crate) skala: f64,
    pub(crate) rozmiar: (f64, f64),
    pub(crate) zmierzone: bool,
    pub(crate) swiaty: HashMap<(String, String), i64>,
    pub(crate) utworzone: f64,
    pub(crate) trafienia: HashMap<(i64, i64), (f64, String, i64)>,
    pub(crate) padniecia: Vec<f64>,
    pub(crate) laduje: f64,
    pub(crate) stan: Option<Value>,
    pub(crate) przed: Value,
    pub(crate) gotowe: bool,
    pub(crate) wlasciciel: Option<String>,
    pub(crate) byly: Option<String>,
    pub(crate) zwolniona: f64,
    pub(crate) okno_przegl: Option<i64>,
    pub(crate) mysz: Option<(f64, f64)>,
    pub(crate) siec: HashMap<String, f64>,
    pub(crate) niewczytane: HashSet<(String, i64)>,
}

impl DaneOkna {
    fn nowe() -> Self {
        let ekran = crate::przegladarka::EKRAN;
        Self {
            tytul: String::new(),
            url: String::new(),
            dialog: None,
            gmail_3ds: None,
            wybor_pliku: None,
            wybor_wlasciciela: None,
            fokus_oceniony: None,
            pasek: None,
            ramki: IndexMap::new(),
            skala: 1.0,
            rozmiar: (ekran.0 as f64, ekran.1 as f64),
            zmierzone: false,
            swiaty: HashMap::new(),
            utworzone: czas(),
            trafienia: HashMap::new(),
            padniecia: Vec::new(),
            laduje: 0.0,
            stan: None,
            przed: json!({}),
            gotowe: false,
            wlasciciel: None,
            byly: None,
            zwolniona: 0.0,
            okno_przegl: None,
            mysz: None,
            siec: HashMap::new(),
            niewczytane: HashSet::new(),
        }
    }
}

/// Karta przeglądarki (cel CDP typu page). Klon jest tani: dane karty dzieli `Arc<Mutex<DaneOkna>>`.
#[derive(Debug, Clone)]
pub(crate) struct Okno {
    pub(crate) nr: u64,
    pub(crate) target_id: String,
    pub(crate) sesja: String,
    dane: Arc<Mutex<DaneOkna>>,
}

impl Okno {
    pub(crate) fn nowy(nr: u64, target_id: impl Into<String>, sesja: impl Into<String>) -> Self {
        Self {
            nr,
            target_id: target_id.into(),
            sesja: sesja.into(),
            dane: Arc::new(Mutex::new(DaneOkna::nowe())),
        }
    }

    pub(crate) fn stan(&self) -> MutexGuard<'_, DaneOkna> {
        zamek(&self.dane)
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Migawka {
    pub(crate) nr: u64,
    pub(crate) elementy: Vec<Value>,
    pub(crate) mapa: Mapa,
}

#[derive(Debug)]
pub(crate) struct Stan {
    pub(crate) okna: HashMap<u64, Okno>,
    pub(crate) po_celu: HashMap<String, u64>,
    pub(crate) sesje_ramek: HashMap<String, (u64, String, String)>,
    pub(crate) nr: u64,
    pub(crate) aktywne: Option<u64>,
    pub(crate) aktywne_wl: HashMap<String, u64>,
    pub(crate) migawki: IndexMap<String, Arc<Migawka>>,
    pub(crate) pobrania: HashMap<String, Value>,
    pub(crate) pobrania_start: u64,
    pub(crate) statystyki: Value,
    pub(crate) zawracane: HashSet<Option<String>>,
    pub(crate) ua: Option<String>,
    pub(crate) produkt: String,
}

/// Narzędzia MCP sterownika na jednej przeglądarce (CDP).
#[derive(Debug)]
pub(crate) struct Sterownik {
    pub(crate) b: Arc<Przegladarka>,
    pub(crate) pobrane: PathBuf,
    pub(crate) w_toku: PathBuf,
    pub(crate) wysylane: PathBuf,
    pub(crate) strona_testowa: Option<PathBuf>,
    pub(crate) sejf_kart: Option<PathBuf>,
    pub(crate) sejf_hasel: Option<PathBuf>,
    pub(crate) w_tle: bool,
    pub(crate) marka: Option<String>,
    pub(crate) wpisane_hasla: Mutex<HashSet<String>>,
    pub(crate) wpisane_karty: Mutex<HashSet<String>>,
    pub(crate) sejf_hasel_lock: Mutex<()>,
    pub(crate) podglad: Mutex<Value>,
    pub(crate) podglad_zmiana: Condvar,
    pub(crate) stan: Mutex<Stan>,
    pub(crate) nowe_okno: Condvar,
    pub(crate) tworzenie: Mutex<()>,
    ja: OnceLock<Weak<Sterownik>>,
}

impl Sterownik {
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn nowy(
        b: Arc<jarvo_rdzen::komputer_cdp::Przegladarka>,
        pobrane: PathBuf,
        w_tle: bool,
        strona_testowa: Option<PathBuf>,
        wysylane: Option<PathBuf>,
        marka: Option<String>,
        sejf_kart: Option<PathBuf>,
        sejf_hasel: Option<PathBuf>,
    ) -> Arc<Self> {
        let w_toku = pobrane.join(".w-toku");
        let wysylane = match wysylane {
            Some(p) => p,
            None => pobrane
                .parent()
                .unwrap_or(&pobrane)
                .join("wysylane"),
        };
        let s = Arc::new(Sterownik {
            b,
            pobrane,
            w_toku,
            wysylane,
            strona_testowa,
            sejf_kart,
            sejf_hasel,
            w_tle,
            marka,
            wpisane_hasla: Mutex::new(HashSet::new()),
            wpisane_karty: Mutex::new(HashSet::new()),
            sejf_hasel_lock: Mutex::new(()),
            podglad: Mutex::new(json!({
                "okno": null,
                "klatka": null,
                "nr": 0,
                "pytanie": 0.0,
                "jakosc": PODGLAD_JAKOSC,
                "maks": PODGLAD_MAKS,
                "klatki": PODGLAD_KLATKI,
                "potwierdzenie": 0.0,
                "tryb": "screencast",
                "ruch": [],
                "zrzut": null,
                "zrzut_czas": 0.0,
                "spokoj": 0.0
            })),
            podglad_zmiana: Condvar::new(),
            stan: Mutex::new(Stan {
                okna: HashMap::new(),
                po_celu: HashMap::new(),
                sesje_ramek: HashMap::new(),
                nr: 0,
                aktywne: None,
                aktywne_wl: HashMap::new(),
                migawki: IndexMap::new(),
                pobrania: HashMap::new(),
                pobrania_start: 0,
                statystyki: json!({
                    "pobrane": 0,
                    "odrzucone": 0,
                    "nawigacje_zablokowane": 0,
                    "wejscie_wlasciciela": 0
                }),
                zawracane: HashSet::new(),
                ua: None,
                produkt: String::new(),
            }),
            nowe_okno: Condvar::new(),
            tworzenie: Mutex::new(()),
            ja: OnceLock::new(),
        });
        let _ = s.ja.set(Arc::downgrade(&s));
        s
    }

    pub(crate) fn stan(&self) -> MutexGuard<'_, Stan> {
        zamek(&self.stan)
    }

    pub(crate) fn ja_arc(&self) -> Option<Arc<Self>> {
        self.ja.get().and_then(Weak::upgrade)
    }

    pub(crate) fn uruchom_w_tle<F>(&self, f: F)
    where
        F: FnOnce(Arc<Self>) + Send + 'static,
    {
        if let Some(ja) = self.ja_arc() {
            let _ = std::thread::Builder::new().spawn(move || f(ja));
        }
    }

    pub(crate) fn log(&self, _tekst: impl AsRef<str>) {}

    pub(crate) fn wyslij_w_tle(&self, metoda: &str, params: Value, sesja: Option<&str>) {
        if let Ok(oczekiwanie) = self
            .b
            .nadaj(metoda, params, sesja_wartosc(sesja), &mut || Ok(()))
        {
            let _ = std::thread::Builder::new().spawn(move || {
                let _ = oczekiwanie.wynik(
                    jarvo_rdzen::komputer_cdp::CZAS_POLECENIA,
                    &mut || Ok(()),
                );
            });
        }
    }

    pub(crate) fn zwieksz_statystyke(&self, klucz: &str) {
        let mut stan = self.stan();
        zwieksz_statystyke_w(&mut stan, klucz);
    }

    pub(crate) fn blad_z_cdp(&self, e: BladCdp) -> Blad {
        let mut b = Blad::from(e);
        if b.kod == "cdp" {
            if let Some(tekst) = b.tekst.strip_prefix("przeglądarka: ").map(str::to_owned) {
                let zamaskowany = self.bez_hasla(&tekst);
                b.tekst = format!("przeglądarka: {}", przyciety(&zamaskowany, 200));
            }
        }
        b
    }

    pub(crate) fn cdp_czas(
        &self,
        sesja: &str,
        metoda: &str,
        params: Value,
        limit: f64,
    ) -> Wynik<Value> {
        let s = if sesja.is_empty() {
            None
        } else {
            Some(Value::String(sesja.to_owned()))
        };
        match self
            .b
            .wyslij(metoda, params, s, Some(limit), &mut || Ok(()))
        {
            Ok(v) => Ok(v),
            Err(e) => Err(self.blad_z_cdp(e)),
        }
    }

    pub(crate) fn cdp(&self, sesja: &str, metoda: &str, params: Value) -> Wynik<Value> {
        self.cdp_czas(sesja, metoda, params, jarvo_rdzen::komputer_cdp::CZAS_POLECENIA)
    }

    pub(crate) fn start(self: &Arc<Self>) -> Wynik<()> {
        std::fs::create_dir_all(&self.w_toku)
            .map_err(|e| Blad::nowy("system", e.to_string()))?;
        let sluchacz: Arc<dyn Sluchacz> = Arc::new(SluchaczSterownika(self.clone()));
        self.b.sluchaj(sluchacz, &mut || Ok(()))?;
        let wersja = self.cdp("", "Browser.getVersion", json!({}))?;
        {
            let mut stan = self.stan();
            stan.ua = Some(tekst_lub_pusty(wersja.get("userAgent")));
            stan.produkt = tekst_lub_pusty(wersja.get("product"));
        }
        self.cdp("", "Target.setDiscoverTargets", json!({"discover": true}))?;
        self.cdp(
            "",
            "Browser.setDownloadBehavior",
            json!({
                "behavior": "allowAndName",
                "downloadPath": self.w_toku.to_string_lossy().to_string(),
                "eventsEnabled": true
            }),
        )?;
        for nazwa in UPRAWNIENIA_ODMOWA.iter() {
            let _ = self.cdp_czas(
                "",
                "Browser.setPermission",
                json!({"permission": {"name": nazwa}, "setting": "denied"}),
                5.0,
            );
        }
        self.cdp(
            "",
            "Target.setAutoAttach",
            json!({"autoAttach": true, "waitForDebuggerOnStart": true, "flatten": true}),
        )?;
        let koniec = czas() + 10.0;
        let mut stan = self.stan();
        while stan.okna.is_empty() && czas() < koniec {
            let zostalo = (koniec - czas()).max(0.0);
            if zostalo <= 0.0 {
                break;
            }
            let czekaj = Duration::from_secs_f64(zostalo.min(0.2));
            let (g, _) = self
                .nowe_okno
                .wait_timeout(stan, czekaj)
                .unwrap_or_else(|e| e.into_inner());
            stan = g;
        }
        Ok(())
    }

    pub(crate) fn pid(&self) -> Option<i32> {
        self.b.pid()
    }

    pub(crate) fn rodzic(&self, sesja: &str) -> Option<String> {
        let stan = self.stan();
        stan
            .sesje_ramek
            .get(sesja)
            .map(|(_, _, rodzic)| rodzic.clone())
            .filter(|r| !r.is_empty())
    }

    pub(crate) fn migawka(&self, sid: &str) -> Option<Arc<Migawka>> {
        let stan = self.stan();
        stan.migawki.get(sid).cloned()
    }

    pub(crate) fn klatka(&self, p: &Value, sesja: Option<&str>) {
        let okno = self.okno_sesji(sesja);
        let meta = p.get("metadata");
        let mut ruch = false;
        let teraz = czas();
        let kiedy;
        {
            let mut podglad = zamek(&self.podglad);
            if podglad.get("tryb").and_then(Value::as_str) == Some("zrzuty") {
                return;
            }
            let okno_pasuje = match &okno {
                Some(o) => {
                    Some(o.sesja.as_str()) == sesja
                        && podglad.get("okno").and_then(Value::as_u64) == Some(o.nr)
                }
                None => false,
            };
            let powiadom =
                okno_pasuje && prawda(p.get("data").unwrap_or(&Value::Null));
            if powiadom {
                let nr = podglad.get("nr").and_then(Value::as_u64).unwrap_or(0) + 1;
                let okno_nr = okno.as_ref().map(|o| o.nr).unwrap_or(0);
                let szer_css = meta
                    .and_then(|m| m.get("deviceWidth"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let wys_css = meta
                    .and_then(|m| m.get("deviceHeight"))
                    .cloned()
                    .unwrap_or(Value::Null);
                let klatka = json!({
                    "nr": nr,
                    "okno": okno_nr,
                    "typ": "image/jpeg",
                    "dane": p.get("data").cloned().unwrap_or(Value::Null),
                    "szer_css": szer_css,
                    "wys_css": wys_css,
                    "czas": zaokraglij_3(czas_epoch())
                });
                let mut czasy: Vec<f64> = podglad
                    .get("ruch")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(Value::as_f64).collect())
                    .unwrap_or_default();
                czasy.retain(|t| teraz - *t < PODGLAD_RUCH as f64);
                czasy.push(teraz);
                let klatki = podglad
                    .get("klatki")
                    .and_then(Value::as_f64)
                    .unwrap_or(PODGLAD_KLATKI as f64);
                if let Some(mapa) = podglad.as_object_mut() {
                    mapa.insert("nr".to_owned(), json!(nr));
                    mapa.insert("klatka".to_owned(), klatka);
                    mapa.insert(
                        "ruch".to_owned(),
                        Value::Array(czasy.iter().map(|t| json!(t)).collect()),
                    );
                }
                let tryb = podglad
                    .get("tryb")
                    .and_then(Value::as_str)
                    .unwrap_or("screencast")
                    .to_owned();
                if tryb == "screencast" && czasy.len() as f64 >= prog_ruchu(klatki) {
                    if let Some(mapa) = podglad.as_object_mut() {
                        mapa.insert("tryb".to_owned(), json!("zrzuty"));
                        mapa.insert("ruch".to_owned(), json!([]));
                        mapa.insert("zrzut".to_owned(), Value::Null);
                        mapa.insert("spokoj".to_owned(), json!(teraz));
                        mapa.insert("zrzut_czas".to_owned(), json!(teraz));
                    }
                    ruch = true;
                }
                self.podglad_zmiana.notify_all();
            }
            let potwierdzenie = podglad
                .get("potwierdzenie")
                .and_then(Value::as_f64)
                .unwrap_or(0.0);
            let klatki = podglad
                .get("klatki")
                .and_then(Value::as_f64)
                .unwrap_or(PODGLAD_KLATKI as f64);
            kiedy = teraz.max(potwierdzenie + 1.0 / klatki);
            if !ruch {
                if let Some(mapa) = podglad.as_object_mut() {
                    mapa.insert("potwierdzenie".to_owned(), json!(kiedy));
                }
            }
        }
        if ruch {
            self.wyslij_w_tle("Page.stopScreencast", json!({}), sesja);
            return;
        }
        if kiedy - teraz <= 0.005 {
            self.potwierdz_klatke(p, sesja);
        } else {
            let p_ack = p.clone();
            let sesja_ack = sesja.map(str::to_owned);
            let opoznienie = (kiedy - teraz).max(0.0);
            self.uruchom_w_tle(move |st| {
                std::thread::sleep(Duration::from_secs_f64(opoznienie));
                st.potwierdz_klatke(&p_ack, sesja_ack.as_deref());
            });
        }
    }

    pub(crate) fn potwierdz_klatke(&self, p: &Value, sesja: Option<&str>) {
        let params = json!({
            "sessionId": p.get("sessionId").cloned().unwrap_or(Value::Null)
        });
        self.wyslij_w_tle("Page.screencastFrameAck", params, sesja);
    }
}

/// `PODGLAD_RUCH * klatki - 1` z Pythona (próg przejścia na zrzuty).
fn prog_ruchu(klatki: f64) -> f64 {
    PODGLAD_RUCH as f64 * klatki - 1.0
}

struct SluchaczSterownika(Arc<Sterownik>);

impl Sluchacz for SluchaczSterownika {
    fn zdarzenie(&self, metoda: &str, params: &Value, sesja: Option<&Value>) {
        let sesja = sesja.and_then(Value::as_str);
        self.0.zdarzenie(metoda, params, sesja);
    }
}
