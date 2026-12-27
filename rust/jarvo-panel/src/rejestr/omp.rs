//! Zaplecze omp w silniku przebiegów (`hq/plugin/przebiegi.py`): skrzynka sesji, pętle przebiegów i tur,
//! zdarzenia huba, stop/dopisz, rozmówcy omp i podagenci. Korzysta z `jarvo_logika_panelu::hq_omp_sesje`,
//! `hq_rozmowcy` i `hq_podagenci_omp`; bez Pythona i bez atrap.

use crate::aplikacja::fleet_file;
use crate::redakcja::{poufny_krok, utajnij_krok};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_logika_panelu::hq_agenci::{self, Agenci};
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_konce_prac::KoniecPracy;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use jarvo_logika_panelu::hq_podagenci_omp::{
    BladOtoczenia as BladCzujnika, Czujnik, OtoczenieCzujnika, SygKatalogu, Zdarzenie,
};
use jarvo_logika_panelu::hq_prace;
use jarvo_logika_panelu::hq_prace_w_tle::{Ochrona, Zrodlo};
use jarvo_logika_panelu::hq_rozmowcy::{
    self, BladOtoczenia as BladRozmowcow, Cecha, RaportDoDodania, Stat, SygnaturaWpisu, Zaleznosci,
};
use jarvo_logika_panelu::hq_rozmowy::{self, BazaSqlite, BladSqlite, Rozmowy};
use regex::Regex;
use serde_json::{Map, Value, json};
use tokio::runtime::Handle;

use super::{
    BladPrzebiegu, BladRejestru, PODGLAD_MAKS, Rejestr, TURA_OMP, jako_prawda, jako_tekst, liczba, mapa_z_pol,
    ostatnie_znaki, payload_map, skroc, tura_tla, z_k, zablokuj, zegar,
};

const DOBA: Duration = Duration::from_secs(86400);
const OMP_ODSTEP_S: f64 = 0.5;
const OMP_SZYBKO_S: f64 = 0.05;
const OMP_BRAK_S: f64 = 10.0;
const OMP_STOP_PONOW_S: f64 = 5.0;

#[derive(Debug, Clone, Default)]
pub(super) struct WpisyOmp(Vec<(String, Wpis)>);

pub(super) struct OmpStan {
    rozmowcy: Mutex<hq_rozmowcy::Stan<WpisyOmp>>,
    podagenci: Mutex<Czujnik>,
    syg: Mutex<Option<Vec<SygnaturaWpisu>>>,
}

impl OmpStan {
    pub(super) fn nowy(home: &Path) -> Self {
        OmpStan {
            rozmowcy: Mutex::new(hq_rozmowcy::Stan::nowy(home.to_path_buf())),
            podagenci: Mutex::new(Czujnik::nowy()),
            syg: Mutex::new(None),
        }
    }

    pub(super) fn zamknij(&self) {
        {
            let mut cz = zablokuj(&self.podagenci);
            cz.zamknij();
        }
        *zablokuj(&self.syg) = None;
    }
}

#[derive(Debug)]
pub(super) struct BladOmp(Blad);

impl From<Blad> for BladOmp {
    fn from(b: Blad) -> Self {
        BladOmp(b)
    }
}

impl From<BladSqlite> for BladOmp {
    fn from(b: BladSqlite) -> Self {
        BladOmp(b.0)
    }
}

impl BladOmp {
    fn nowy(rodzaj: Rodzaj, tekst: &str) -> Self {
        BladOmp(Blad::komunikat(rodzaj, tekst.to_owned()))
    }

    fn nazwa(&self) -> String {
        let nazwa = match &self.0 {
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::ZlaWartosc => "ValueError",
                Rodzaj::ZlyTyp => "TypeError",
                Rodzaj::BrakKlucza => "KeyError",
                Rodzaj::BrakAtrybutu => "AttributeError",
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => "OSError",
                Rodzaj::Sqlite
                | Rodzaj::SqliteZajety
                | Rodzaj::SqliteBaza
                | Rodzaj::SqliteIntegralnosc
                | Rodzaj::SqliteDane
                | Rodzaj::SqliteWewnetrzny
                | Rodzaj::SqliteInterfejs
                | Rodzaj::SqliteProgramowanie => "OperationalError",
                Rodzaj::Timeout => "TimeoutError",
                _ => "RuntimeError",
            },
            Blad::System { .. } => "OSError",
            Blad::Utf8 { .. } => "UnicodeDecodeError",
            Blad::Json { .. } => "JSONDecodeError",
        };
        nazwa.to_owned()
    }

    fn czy_value_lub_runtime(&self) -> bool {
        matches!(
            &self.0,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc | Rodzaj::Runtime,
                ..
            }
        )
    }

    fn czy_oserror(&self) -> bool {
        self.0.zrodlo_systemu().is_some()
    }
}

impl BladRozmowcow for BladOmp {
    fn nazwa_wyjatku(&self) -> String {
        self.nazwa()
    }

    fn czy_zwykly_wyjatek(&self) -> bool {
        true
    }

    fn czy_value_lub_runtime(&self) -> bool {
        self.czy_value_lub_runtime()
    }

    fn czy_oserror(&self) -> bool {
        self.czy_oserror()
    }
}

impl BladCzujnika for BladOmp {
    fn nazwa_wyjatku(&self) -> String {
        self.nazwa()
    }
}

fn path_string(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn mtime_ns_metadanych(meta: &std::fs::Metadata) -> i64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_nanos() as i64,
            Err(e) => -(e.duration().as_nanos() as i64),
        },
        Err(_) => 0,
    }
}

fn ino_metadanych(meta: &std::fs::Metadata) -> u64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.ino()
    }
    #[cfg(not(unix))]
    {
        let _ = meta;
        0
    }
}

fn katalog_jarvo(home: &Path) -> PathBuf {
    hq_hq_core::jarvo_dir(home, std::env::var("JARVO_DATA_DIR").ok().as_deref())
}

/// Zdania skrzynki sesji (`sesje_omp.rs`: `zamknij`, `padl`; `hq_omp_sesje.rs`: `Wpis::blad`) po angielsku. Cudzy tekst,
/// np. błąd dostawcy modelu, zostaje, jaki jest.
fn zdanie_skrzynki_en(pl: &str) -> String {
    static PROCES: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"proces (\S+) skończył się w trakcie tury \(kod (-?\d+)\)").expect("wzorzec procesu")
    });
    match pl {
        "omp nie przyjął tury" => "omp did not accept the turn".to_owned(),
        "zatrzymana (stop z panelu)" => "stopped (Stop in the app)".to_owned(),
        "przerwana w omp" => "interrupted in omp".to_owned(),
        "błąd modelu" => "model error".to_owned(),
        "tura bez odpowiedzi" => "the turn ended without a reply".to_owned(),
        "zły wpis" => "bad entry".to_owned(),
        "zły klucz" => "bad key".to_owned(),
        "brak sesji" => "no session".to_owned(),
        "niebezpieczna ścieżka" => "unsafe path".to_owned(),
        _ if pl.strip_prefix("kod ").is_some_and(|n| n.parse::<i64>().is_ok()) => pl.replacen("kod", "code", 1),
        _ => PROCES
            .replace(pl, "the $1 process ended during the turn (code $2)")
            .replace(
                "zatrzymana przez właściciela (Stop w panelu)",
                "stopped by the owner (Stop in the app)",
            )
            .replace("omp skończył się sam", "omp ended by itself")
            .replace("sygnał z zewnątrz (", "signal from outside (")
            .replace(
                ": nie wysłała go skrzynka ani kod Jarva, który zapisuje sygnały w tym logu",
                ": not sent by the session inbox or by Jarvo",
            ),
    }
}

/// Błąd tury ze skrzynki sesji; bez opisu ogólne zdanie.
fn blad_tury(opis: Option<&Value>) -> BladPrzebiegu {
    let pl = opis.filter(|v| prawdziwa(v)).map(tekst_pythona).unwrap_or_default();
    if pl.is_empty() {
        return BladPrzebiegu::nowy("omp", "Tura się nie udała.", "The turn failed.");
    }
    BladPrzebiegu::nowy("omp", skroc(&pl, 300), skroc(&zdanie_skrzynki_en(&pl), 300))
}

fn powod_omp(st: Option<&Value>) -> String {
    let Some(st) = st else {
        return "kolejka".to_owned();
    };
    if st.get("terminal").is_some_and(prawdziwa) {
        return "terminal".to_owned();
    }
    if st.get("start").is_some_and(prawdziwa) || st.get("stan").and_then(Value::as_str) == Some("pracuje") {
        String::new()
    } else {
        "kolejka".to_owned()
    }
}

fn media_z_payload(payload: &Map<String, Value>) -> Vec<String> {
    let mut out = Vec::new();
    if let Some(Value::Array(obrazy)) = payload.get("obrazy") {
        for o in obrazy {
            if let Some(path) = o.get("path").filter(|v| prawdziwa(v)) {
                out.push(hq_rozmowy::tekst_z_value(path));
            }
        }
    }
    out
}

fn tekst_z_payload(payload: &Map<String, Value>) -> String {
    payload
        .get("tekst")
        .filter(|v| prawdziwa(v))
        .or_else(|| payload.get("prosba").filter(|v| prawdziwa(v)))
        .map(hq_rozmowy::tekst_z_value)
        .unwrap_or_default()
}

pub(super) struct ZaleznosciOmp<'a> {
    rej: &'a Rejestr,
    db: &'a Rozmowy<BazaSqlite>,
    podagenci: bool,
}

impl<'a> ZaleznosciOmp<'a> {
    pub(super) fn nowy(rej: &'a Rejestr, db: &'a Rozmowy<BazaSqlite>) -> Self {
        ZaleznosciOmp {
            rej,
            db,
            podagenci: true,
        }
    }
}

impl Zaleznosci for ZaleznosciOmp<'_> {
    type Blad = BladOmp;
    type Wpisy = WpisyOmp;
    type Wpis = Wpis;

    fn teraz(&mut self) -> Result<f64, BladOmp> {
        Ok(zegar())
    }

    fn log(&mut self, tekst: &str) -> Result<(), BladOmp> {
        self.rej.loguj(tekst);
        Ok(())
    }

    fn ma(&self, co: Cecha) -> bool {
        match co {
            Cecha::Omp => true,
            Cecha::Podagenci | Cecha::Czytnik | Cecha::CzytnikOmp => self.podagenci,
        }
    }

    fn omp_rozmowcy(&mut self, dane: &Path) -> Result<Vec<Value>, BladOmp> {
        hq_omp_sesje::rozmowcy(dane, None, &BrakZaleznosci).map_err(BladOmp::from)
    }

    fn agenci_rozmowcy(&mut self, wpisy: &[Value]) -> Result<Vec<Value>, BladOmp> {
        let home = self.rej.home();
        let agenci_json = katalog_jarvo(home).join("state").join("agenci.json");
        let mut agenci = Agenci::nowy(fleet_file(home), agenci_json);
        let tryb = hq_agenci::e2e_z_wartosci(std::env::var("JARVO_E2E").ok().as_deref());
        let lista = Value::Array(wpisy.to_vec());
        agenci.rozmowcy(Some(&lista), tryb).map_err(BladOmp::from)
    }

    fn db_zsynchronizuj_rozmowcow(&mut self, lista: &[Value]) -> Result<Value, BladOmp> {
        let mut mapa = Vec::with_capacity(lista.len());
        for r in lista {
            match r {
                Value::Object(m) => mapa.push(m.clone()),
                inne => {
                    return Err(BladOmp::nowy(
                        Rodzaj::ZlyTyp,
                        &format!("rozmówca nie jest obiektem: {inne}"),
                    ));
                }
            }
        }
        let db = self.db;
        let (teraz, nowe, usuniete) = z_k(|k| db.zsynchronizuj_rozmowcow(k, &mapa)).map_err(BladOmp::from)?;
        for (klucz, wid) in &usuniete {
            if let Some(wid) = wid {
                let mut dane = Map::new();
                dane.insert("typ".to_owned(), Value::String("rozmowca_usuniety".to_owned()));
                let klucz_w = format!("usuniety:{klucz}:{}", teraz as i64);
                let _ = z_k(|k| {
                    db.dodaj_wpis(
                        k,
                        wid,
                        "system",
                        "Rozmówca usunięty z konfiguracji",
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        &dane,
                        Some(&klucz_w),
                        None,
                    )
                });
            }
        }
        let usuniete_klucze: Vec<Value> = usuniete.iter().map(|(k, _)| Value::String(k.clone())).collect();
        Ok(Value::Object(mapa_z_pol(vec![
            ("nowe", Value::Array(nowe.into_iter().map(Value::String).collect())),
            ("usuniete", Value::Array(usuniete_klucze)),
        ])))
    }

    fn db_rozmowcy(&mut self) -> Result<Vec<Value>, BladOmp> {
        let db = self.db;
        let lista = db.rozmowcy(db.polaczenie(), false).map_err(BladOmp::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_watek(&mut self, wid: &str) -> Result<Value, BladOmp> {
        let db = self.db;
        let w = db.watek(db.polaczenie(), wid).map_err(BladOmp::from)?;
        Ok(w.map_or(Value::Null, Value::Object))
    }

    fn db_rozmowca(&mut self, klucz: &str) -> Result<Value, BladOmp> {
        let db = self.db;
        let r = db.rozmowca(db.polaczenie(), klucz).map_err(BladOmp::from)?;
        Ok(r.map_or(Value::Null, Value::Object))
    }

    fn db_wpisy(&mut self, wid: &str, limit: usize) -> Result<Vec<Value>, BladOmp> {
        let db = self.db;
        db.wpisy(db.polaczenie(), wid, None, None, limit as i64)
            .map_err(BladOmp::from)
    }

    fn db_dodaj_raport(&mut self, wid: &str, raport: RaportDoDodania) -> Result<Value, BladOmp> {
        let RaportDoDodania {
            tekst,
            klucz,
            at,
            otwarty,
            podglad,
            dane,
        } = raport;
        let dane_map = match dane {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        let db = self.db;
        let wynik = z_k(|k| {
            db.dodaj_raport(
                k,
                wid,
                &klucz,
                &tekst,
                &dane_map,
                at,
                &podglad,
                otwarty,
                |k, wid, klucz, tekst, dane, at| {
                    db.dodaj_wpis(
                        k,
                        wid,
                        "system",
                        tekst,
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        dane,
                        Some(klucz),
                        Some(at),
                    )
                },
                |k, wid, at, plus, podglad| db.aktywnosc(k, wid, at, Some(podglad.to_owned()), plus, None, None),
            )
        })
        .map_err(BladOmp::from)?;
        Ok(wynik.map_or(Value::Null, Value::Object))
    }

    fn db_przebiegi_watku(&mut self, wid: &str) -> Result<Vec<Value>, BladOmp> {
        let db = self.db;
        let lista = db.przebiegi_watku(db.polaczenie(), wid, true).map_err(BladOmp::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_przebiegi_agenta(&mut self, agent: &str) -> Result<Vec<Value>, BladOmp> {
        let db = self.db;
        let lista = db.przebiegi_agenta(db.polaczenie(), agent).map_err(BladOmp::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn karty_w_toku(&mut self) -> Vec<hq_prace::Karta> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        hq_prace::karty_w_toku(&self.rej.home().join("kanban.db"), &mut przerwanie).unwrap_or_default()
    }

    fn db_sesje_watku(&mut self, wid: &str, agent: &str) -> Result<Vec<Value>, BladOmp> {
        let db = self.db;
        let lista = db
            .sesje_watku(db.polaczenie(), wid, Some(agent), None)
            .map_err(BladOmp::from)?;
        Ok(lista.into_iter().map(Value::Object).collect())
    }

    fn db_watek_sesji(&mut self, agent: &str, sesja: &str) -> Result<Option<String>, BladOmp> {
        let db = self.db;
        let wynik = db.watek_sesji(db.polaczenie(), agent, sesja).map_err(BladOmp::from)?;
        Ok(wynik.map(|(watek, _)| watek))
    }

    fn db_zmien_rozmowce(&mut self, klucz: &str, stan: &str) -> Result<Value, BladOmp> {
        let db = self.db;
        let wynik = z_k(|k| db.zmien_rozmowce(k, klucz, stan)).map_err(BladOmp::from)?;
        Ok(wynik.map_or(Value::Null, Value::Object))
    }

    fn db_aktywnosc(&mut self, wid: &str, at: f64, plus: i64) -> Result<Value, BladOmp> {
        let db = self.db;
        let wynik = z_k(|k| db.aktywnosc(k, wid, at, None, plus, None, None)).map_err(BladOmp::from)?;
        Ok(wynik.map_or(Value::Null, Value::Object))
    }

    fn hub_nadaj(&mut self, typ: &str, dane: &Value, watek_id: Option<&Value>) -> Result<(), BladOmp> {
        let wid = watek_id.and_then(Value::as_str);
        self.rej.hub().nadaj(typ, dane.clone(), wid);
        Ok(())
    }

    fn hub_subskrybowane_watki(&mut self) -> Result<Vec<String>, BladOmp> {
        Ok(self.rej.hub().subskrybowane_watki().into_iter().collect())
    }

    fn czytnik_dzierzawa(&mut self, agent: &str, rodowod: &[String], teraz: f64) -> Result<bool, BladOmp> {
        Ok(self.rej.dzierzawa(agent, rodowod, teraz))
    }

    fn czytnik_omp_odpowiedzi(&mut self, plik: &Path) -> Result<Option<i64>, BladOmp> {
        let mut c = zablokuj(&crate::os_rozmowy::CZYTNIK_OMP);
        Ok(c.odpowiedzi(plik))
    }

    fn podagenci_stan(&mut self, klucz: &str) -> Result<Value, BladOmp> {
        let cz = zablokuj(&self.rej.wewn.omp.podagenci);
        Ok(cz.stan(klucz).json())
    }

    fn plik_konfiguracji(&mut self) -> Result<PathBuf, BladOmp> {
        Ok(PathBuf::from(hq_omp_sesje::PLIK_KONFIGURACJI))
    }

    fn stat(&mut self, p: &Path) -> Result<Option<Stat>, BladOmp> {
        let Ok(meta) = std::fs::metadata(p) else {
            return Ok(None);
        };
        Ok(Some(Stat {
            ino: ino_metadanych(&meta),
            mtime_ns: mtime_ns_metadanych(&meta),
            size: meta.len() as i64,
        }))
    }

    fn omp_wpisy(&mut self, dane: &Path) -> Result<WpisyOmp, BladOmp> {
        hq_omp_sesje::wpisy(dane, None, &BrakZaleznosci)
            .map(WpisyOmp)
            .map_err(BladOmp::from)
    }

    fn wpisy_puste(&mut self) -> WpisyOmp {
        WpisyOmp(Vec::new())
    }

    fn wpis_pobierz(&mut self, wpisy: &WpisyOmp, cel: &str) -> Result<Option<Wpis>, BladOmp> {
        Ok(wpisy.0.iter().find(|(k, _)| k == cel).map(|(_, w)| w.clone()))
    }

    fn wpis_czy_none(&mut self, _w: &Wpis) -> bool {
        false
    }

    fn wpis_atrybut(&mut self, w: &Wpis, nazwa: &str, domyslny: Option<&Value>) -> Result<Value, BladOmp> {
        let skrzynka = |czesc: &str| -> Value {
            match &w.skrzynka {
                Some(s) => Value::String(path_string(&s.join(czesc))),
                None => Value::Null,
            }
        };
        let wartosc = match nazwa {
            "klucz" => Value::String(w.klucz.clone()),
            "nazwa" => Value::String(w.nazwa.clone()),
            "blad" => Value::String(w.blad.clone()),
            "sesja" => Value::String(w.sesja.clone()),
            "skrzynka" => match &w.skrzynka {
                Some(s) => Value::String(path_string(s)),
                None => Value::Null,
            },
            "sesje" => match &w.sesje {
                Some(s) => Value::String(path_string(s)),
                None => Value::Null,
            },
            "plik_stanu" => skrzynka("stan.json"),
            "nowe" => skrzynka("nowe"),
            "zrobione" => skrzynka("zrobione"),
            "bledy" => skrzynka("bledy"),
            "wycofane" => skrzynka("wycofane"),
            "tura" => skrzynka("tura"),
            "komendy" => skrzynka("komendy"),
            "opis" => Value::String(w.opis.clone()),
            "kolejnosc" => Value::Number(w.kolejnosc.into()),
            "potwierdzenia" => Value::Bool(w.potwierdzenia),
            _ => domyslny.cloned().unwrap_or(Value::Null),
        };
        Ok(wartosc)
    }

    fn omp_stan(&mut self, w: &Wpis) -> Result<Value, BladOmp> {
        let mut przerwanie = || Ok::<(), io::Error>(());
        hq_omp_sesje::stan(w, self.rej.mono(), &mut przerwanie, &BrakZaleznosci).map_err(BladOmp::from)
    }

    fn omp_plik_sesji(&mut self, w: &Wpis) -> Result<Option<PathBuf>, BladOmp> {
        hq_omp_sesje::plik_sesji(w).map_err(BladOmp::from)
    }

    fn blad_wartosci(&mut self, tekst: &str) -> BladOmp {
        BladOmp::nowy(Rodzaj::ZlaWartosc, tekst)
    }

    fn blad_atrybutu(&mut self, tekst: &str) -> BladOmp {
        BladOmp::nowy(Rodzaj::BrakAtrybutu, tekst)
    }

    fn blad_klucza(&mut self, tekst: &str) -> BladOmp {
        BladOmp::nowy(Rodzaj::BrakKlucza, tekst)
    }

    fn blad_typu(&mut self, tekst: &str) -> BladOmp {
        BladOmp::nowy(Rodzaj::ZlyTyp, tekst)
    }
}

struct OtoczenieOmp<'a> {
    rej: &'a Rejestr,
}

impl Ochrona for OtoczenieOmp<'_> {
    fn utajnij(&mut self, tekst: &str) -> String {
        utajnij_krok(tekst)
    }

    fn poufny(&mut self, tekst: &str) -> bool {
        poufny_krok(tekst)
    }
}

impl OtoczenieCzujnika for OtoczenieOmp<'_> {
    type Wpis = Wpis;
    type Blad = BladOmp;

    fn wpisy(&mut self) -> Result<Vec<Wpis>, BladOmp> {
        let lista = hq_omp_sesje::wpisy(&self.rej.wewn.home, None, &BrakZaleznosci).map_err(BladOmp::from)?;
        Ok(lista.into_iter().map(|(_, w)| w).collect())
    }

    fn czy_pominac(&mut self, w: &Wpis) -> Result<bool, BladOmp> {
        Ok(!w.blad.is_empty() || w.sesje.is_none() || w.sesja.is_empty())
    }

    fn klucz(&mut self, w: &Wpis) -> Result<String, BladOmp> {
        Ok(format!("s:{}", w.klucz))
    }

    fn sygnatura_katalogu(&mut self, w: &Wpis) -> Result<Option<SygKatalogu>, BladOmp> {
        let Some(sesje) = &w.sesje else {
            return Ok(None);
        };
        let Ok(meta) = std::fs::metadata(sesje) else {
            return Ok(None);
        };
        Ok(Some(SygKatalogu {
            sesje: path_string(sesje),
            sesja: w.sesja.clone(),
            ino: ino_metadanych(&meta),
            mtime_ns: mtime_ns_metadanych(&meta),
        }))
    }

    fn plik_sesji(&mut self, w: &Wpis) -> Result<Option<String>, BladOmp> {
        hq_omp_sesje::plik_sesji(w)
            .map(|o| o.map(|p| path_string(&p)))
            .map_err(BladOmp::from)
    }

    fn katalog_prac(&mut self, w: &Wpis) -> Option<PathBuf> {
        Some(w.skrzynka.as_ref()?.join("w-tle"))
    }

    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, BladOmp> {
        #[cfg(unix)]
        {
            let p = PathBuf::from("/proc");
            Ok(p.is_dir().then_some(p))
        }
        #[cfg(not(unix))]
        {
            Ok(None)
        }
    }

    fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), BladOmp> {
        self.rej.hub().nadaj(typ, zdarzenie.json(), None);
        Ok(())
    }

    fn log(&mut self, tekst: &str) -> Result<(), BladOmp> {
        self.rej.loguj(tekst);
        Ok(())
    }

    fn stan_koncow(&mut self, klucz: &str) -> Result<Option<Value>, BladOmp> {
        let db = self.baza()?;
        let zapis = db
            .meta(db.polaczenie(), &klucz_koncow(klucz), None)
            .map_err(BladOmp::from)?;
        Ok(zapis.and_then(|z| serde_json::from_str(&z).ok()))
    }

    fn zapisz_stan_koncow(&mut self, klucz: &str, stan: &Value) -> Result<(), BladOmp> {
        let db = self.baza()?;
        z_k(|k| db.ustaw_meta(k, &klucz_koncow(klucz), &stan.to_string())).map_err(BladOmp::from)
    }

    /// Wpis systemowy z kluczem końca i licznik nieprzeczytanych w jednej transakcji. Nie zakłada przebiegu, więc nie
    /// budzi agenta i nie trafia do jego kontekstu.
    fn dodaj_koniec(&mut self, klucz: &str, koniec: &KoniecPracy) -> Result<bool, BladOmp> {
        let db = self.baza()?;
        let rozmowca = db.rozmowca(db.polaczenie(), klucz).map_err(BladOmp::from)?;
        let Some(wid) = rozmowca
            .filter(|r| !r.get("usuniety_at").is_some_and(prawdziwa))
            .and_then(|r| r.get("watek_id")?.as_str().map(str::to_owned))
        else {
            return Ok(false);
        };
        let koniec = KoniecPracy {
            nazwa: utajnij_krok(&koniec.nazwa),
            opis: utajnij_krok(&koniec.opis),
            wynik: utajnij_krok(&koniec.wynik),
            ..koniec.clone()
        };
        let dane = koniec.dane();
        let skrot = jako_tekst(dane.get("skrot"));
        let hub = self.rej.hub();
        let otwarty = hub.subskrybowane_watki().contains(&wid);
        let mut wpis = Value::Null;
        let watek = z_k(|k| {
            db.dodaj_raport(
                k,
                &wid,
                &koniec.klucz,
                &koniec.zdanie(&skrot),
                &dane,
                koniec.kiedy,
                &skroc(&format!("{}: {skrot}", koniec.nazwa), 160),
                otwarty,
                |k, wid, klucz, tekst, dane, at| {
                    let w = db.dodaj_wpis(
                        k,
                        wid,
                        "system",
                        tekst,
                        "",
                        &[],
                        "jarvo",
                        &[],
                        &[],
                        dane,
                        Some(klucz),
                        Some(at),
                    )?;
                    wpis = Value::Object(w.clone());
                    Ok(w)
                },
                |k, wid, at, plus, podglad| db.aktywnosc(k, wid, at, Some(podglad.to_owned()), plus, None, None),
            )
        })
        .map_err(BladOmp::from)?;
        let Some(watek) = watek else {
            return Ok(true);
        };
        self.rej.loguj(&format!(
            "jarvo-hq: koniec pracy {} ({}) w rozmowie {klucz}",
            koniec.nazwa, koniec.stan
        ));
        hub.nadaj("watek.wpis", json!({"watek_id": wid, "wpis": wpis}), Some(&wid));
        hub.nadaj(
            "watek.zmiana",
            json!({"watek": hq_rozmowcy::watek_podglad(&Value::Object(watek))}),
            None,
        );
        hub.nadaj(
            "rozmowca.koniec",
            json!({"klucz": klucz, "nazwa": koniec.nazwa, "stan": koniec.stan, "skrot": skrot, "at": koniec.kiedy}),
            None,
        );
        Ok(true)
    }
}

fn klucz_koncow(klucz: &str) -> String {
    format!("konce:{klucz}")
}

impl OtoczenieOmp<'_> {
    fn baza(&self) -> Result<std::sync::Arc<Rozmowy<BazaSqlite>>, BladOmp> {
        self.rej.db().map_err(BladOmp::from)
    }
}

impl Rejestr {
    pub(super) fn mono(&self) -> f64 {
        self.wewn.mono.elapsed().as_secs_f64()
    }

    fn zapisz_goraca(&self, pid: &str) {
        let mut st = self.stan_lock();
        self.zapisz_goraca_wew(&mut st, pid);
    }

    fn wpis_omp(&self, p: &Map<String, Value>) -> Option<Wpis> {
        let wid = jako_tekst(p.get("watek_id"));
        let db = self.db().ok()?;
        let r = db.rozmowca_watku(db.polaczenie(), &wid).ok().flatten()?;
        if jako_tekst(r.get("zaplecze")) != "omp" {
            return None;
        }
        let cel = jako_tekst(r.get("cel"));
        let lista = hq_omp_sesje::wpisy(&self.wewn.home, None, &BrakZaleznosci).ok()?;
        lista.into_iter().find(|(k, _)| k == &cel).map(|(_, w)| w)
    }

    fn omp_niedostepny(&self, p: &Map<String, Value>, w: Option<&Wpis>) {
        let powod = w.map(|w| w.blad.clone()).unwrap_or_default();
        let blad = if powod.is_empty() {
            BladPrzebiegu::nowy(
                "niedostepny",
                "Rozmówca jest niedostępny.",
                "This contact is unavailable.",
            )
        } else {
            BladPrzebiegu::nowy(
                "niedostepny",
                format!("Rozmówca jest niedostępny ({powod})."),
                format!("This contact is unavailable ({}).", zdanie_skrzynki_en(&powod)),
            )
        };
        let _ = self.koniec(Some(p), "blad", Some(blad), None);
    }

    pub(super) async fn wyslij_omp(&self, pid: &str) {
        let Some(p) = self.przebieg(pid) else {
            return;
        };
        if jako_tekst(p.get("stan")) != "wysylanie" {
            return;
        }
        if jako_prawda(p.get("stop_lokalny")) {
            let _ = self.koniec(Some(&p), "zatrzymane", None, None);
            return;
        }
        let w = self.wpis_omp(&p);
        if w.as_ref().is_none_or(|w| !w.blad.is_empty()) {
            self.omp_niedostepny(&p, w.as_ref());
            return;
        }
        let w = w.unwrap();
        let payload = payload_map(&p);
        let tekst = tekst_z_payload(&payload);
        let media = media_z_payload(&payload);
        if let Err(e) = hq_omp_sesje::dopisz(&w, &tekst, pid, &media, &BrakZaleznosci) {
            let nazwa = BladOmp::from(e).nazwa();
            self.loguj(&format!("jarvo-hq: przebieg {pid}: skrzynka sesji {nazwa}"));
            let blad = BladPrzebiegu::nowy(
                "wewnetrzny",
                "Nie udało się położyć wiadomości w skrzynce sesji.",
                "Could not put the message in the session inbox.",
            );
            let _ = self.koniec(Some(&p), "blad", Some(blad), None);
            return;
        }
        let mut przerwanie = || Ok::<(), io::Error>(());
        let st = hq_omp_sesje::przebieg(&w, pid, self.mono(), &mut przerwanie, &BrakZaleznosci).ok();
        let powod = powod_omp(st.as_ref());
        let teraz = zegar();
        let wyslany = p
            .get("wyslany_at")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| liczba(teraz));
        let p = self.przejdz(
            &p,
            "przyjety",
            Some(powod.as_str()),
            false,
            mapa_z_pol(vec![("wyslany_at", wyslany), ("przyjety_at", liczba(teraz))]),
        );
        if jako_prawda(p.get("stop_lokalny")) {
            let p = self.przejdz(&p, "zatrzymywanie", None, false, Map::new());
            self.omp_stop_control(&p);
        }
        self.sledz_omp(pid);
    }

    pub(super) fn sledz_omp(&self, pid: &str) {
        let tura = self.przebieg(pid).is_some_and(|p| !tura_tla(&p).is_empty());
        let mut st = self.stan_lock();
        if st.omp_petle.get(pid).is_some_and(|h| !h.is_finished()) {
            return;
        }
        let rej = self.clone();
        let pid_s = pid.to_owned();
        if let Ok(handle) = Handle::try_current() {
            let h = handle.spawn(async move {
                if tura {
                    rej.omp_petla_tury(&pid_s).await;
                } else {
                    rej.omp_petla(&pid_s).await;
                }
            });
            st.omp_petle.insert(pid.to_owned(), h);
        }
    }

    async fn omp_petla(&self, pid: &str) {
        self.omp_petla_run(pid).await;
        self.zapomnij_omp_petle(pid);
    }

    async fn omp_petla_tury(&self, pid: &str) {
        self.omp_petla_tury_run(pid).await;
        self.zapomnij_omp_petle(pid);
    }

    fn zapomnij_omp_petle(&self, pid: &str) {
        // woła to samo zadanie, więc jego uchwyt nigdy nie jest jeszcze skończony
        self.stan_lock().omp_petle.remove(pid);
    }

    async fn omp_petla_run(&self, pid: &str) {
        let mut tura: Option<String> = None;
        let mut od: i64 = 0;
        let mut rozmiar: i64 = -1;
        let mut w: Option<Wpis> = None;
        let mut stan_at = 0.0;
        let mut brak_od: Option<f64> = None;
        while self.wewn.dziala.load(Ordering::SeqCst) {
            let teraz = self.mono();
            let pelny = w.is_none() || teraz - stan_at >= OMP_ODSTEP_S;
            let p_opt = if pelny {
                self.przebieg(pid)
            } else {
                self.db()
                    .ok()
                    .and_then(|db| db.przebieg_strumienia(db.polaczenie(), pid).ok().flatten())
            };
            let Some(mut p) = p_opt else {
                return;
            };
            if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
                return;
            }
            let mut st_val: Option<Value> = None;
            if pelny {
                stan_at = teraz;
                w = self.wpis_omp(&p);
                if w.as_ref().is_none_or(|w| !w.blad.is_empty()) {
                    self.omp_niedostepny(&p, w.as_ref());
                    return;
                }
                if let Some(w_ref) = w.as_ref() {
                    let mut przerwanie = || Ok::<(), io::Error>(());
                    st_val = Some(
                        hq_omp_sesje::przebieg(w_ref, pid, self.mono(), &mut przerwanie, &BrakZaleznosci)
                            .unwrap_or_else(|_| Value::Object(Map::new())),
                    );
                }
                if let Some(st_v) = &st_val {
                    let nowa_tura = st_v.get("tura").filter(|v| prawdziwa(v)).map(hq_rozmowy::tekst_z_value);
                    if let Some(t_id) = nowa_tura
                        && tura.as_deref() != Some(t_id.as_str())
                        && matches!(
                            jako_tekst(st_v.get("stan")).as_str(),
                            "pracuje" | "gotowe" | "zatrzymane" | "blad"
                        )
                    {
                        tura = Some(t_id);
                        od = 0;
                        rozmiar = -1;
                    }
                }
            }
            if let (Some(t), Some(w_ref)) = (tura.clone(), w.as_ref()) {
                let nowy = hq_omp_sesje::rozmiar_tury(w_ref, &t);
                if st_val.is_some() || nowy != rozmiar {
                    rozmiar = nowy;
                    let (zdarzenia, nowy_od) = hq_omp_sesje::ogon(w_ref, &t, od).unwrap_or_else(|_| (Vec::new(), od));
                    od = nowy_od;
                    let mut koniec: Option<Value> = None;
                    for e in zdarzenia {
                        if e.get("typ").and_then(Value::as_str) == Some("koniec") {
                            koniec = Some(e);
                        } else {
                            self.omp_zdarzenie(pid, &e);
                        }
                    }
                    self.wyslij_delte(pid);
                    if st_val.is_some() || koniec.is_some() {
                        let Some(p_akt) = self.przebieg(pid) else {
                            return;
                        };
                        p = p_akt;
                        if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
                            return;
                        }
                        if let Some(k) = &koniec
                            && self.omp_koniec(&p, k)
                        {
                            return;
                        }
                    }
                }
            }
            if let Some(st_v) = st_val {
                if self.omp_stan(&p, &st_v, brak_od) {
                    return;
                }
                let s = jako_tekst(st_v.get("stan"));
                brak_od = if ["kolejka", "wlaczony", "pracuje", "gotowe", "zatrzymane", "blad"].contains(&s.as_str()) {
                    None
                } else {
                    Some(brak_od.unwrap_or(teraz))
                };
                self.zapisz_goraca(pid);
            }
            let czekaj = if tura.is_some() {
                OMP_SZYBKO_S
            } else {
                (stan_at + OMP_ODSTEP_S - self.mono()).max(0.0)
            };
            tokio::time::sleep(Duration::from_secs_f64(czekaj)).await;
        }
    }

    async fn omp_petla_tury_run(&self, pid: &str) {
        let mut od: i64 = 0;
        let mut rozmiar: i64 = -1;
        let mut w: Option<Wpis> = None;
        let mut stan_at = 0.0;
        let mut brak_od: Option<f64> = None;
        while self.wewn.dziala.load(Ordering::SeqCst) {
            let teraz = self.mono();
            let pelny = w.is_none() || teraz - stan_at >= OMP_ODSTEP_S;
            let p_opt = if pelny {
                self.przebieg(pid)
            } else {
                self.db()
                    .ok()
                    .and_then(|db| db.przebieg_strumienia(db.polaczenie(), pid).ok().flatten())
            };
            let Some(mut p) = p_opt else {
                return;
            };
            if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
                return;
            }
            let tura = tura_tla(&p);
            if tura.is_empty() {
                return;
            }
            if pelny {
                stan_at = teraz;
                w = self.wpis_omp(&p);
                if w.as_ref().is_none_or(|w| !w.blad.is_empty()) {
                    self.omp_niedostepny(&p, w.as_ref());
                    return;
                }
                if let Some(w_ref) = w.as_ref() {
                    let trwa = self.tura_trwa(w_ref, &tura);
                    brak_od = if trwa { None } else { Some(brak_od.unwrap_or(teraz)) };
                }
            }
            if let Some(w_ref) = w.as_ref() {
                let nowy = hq_omp_sesje::rozmiar_tury(w_ref, &tura);
                if pelny || nowy != rozmiar {
                    rozmiar = nowy;
                    let (zdarzenia, nowy_od) =
                        hq_omp_sesje::ogon(w_ref, &tura, od).unwrap_or_else(|_| (Vec::new(), od));
                    od = nowy_od;
                    let mut koniec: Option<Value> = None;
                    for e in zdarzenia {
                        if e.get("typ").and_then(Value::as_str) == Some("koniec") {
                            koniec = Some(e);
                        } else {
                            self.omp_zdarzenie(pid, &e);
                        }
                    }
                    self.wyslij_delte(pid);
                    if pelny || koniec.is_some() {
                        let Some(p_akt) = self.przebieg(pid) else {
                            return;
                        };
                        p = p_akt;
                        if hq_rozmowy::STANY_KONCOWE.contains(&jako_tekst(p.get("stan")).as_str()) {
                            return;
                        }
                        if let Some(k) = &koniec {
                            self.omp_koniec(&p, k);
                            return;
                        }
                    }
                }
            }
            if pelny {
                if brak_od.is_some_and(|b| self.mono() - b > OMP_BRAK_S) {
                    self.omp_koniec(&p, &Value::Object(mapa_z_pol(vec![("ok", Value::Bool(false))])));
                    return;
                }
                self.zapisz_goraca(pid);
            }
            tokio::time::sleep(Duration::from_secs_f64(OMP_SZYBKO_S)).await;
        }
    }

    fn tura_trwa(&self, w: &Wpis, tura: &str) -> bool {
        let Ok(st) = hq_omp_sesje::czytaj_stan(w) else {
            return false;
        };
        let Some(t) = st.get("tura").and_then(Value::as_object) else {
            return false;
        };
        let null = Value::Null;
        t.get("id").and_then(Value::as_str) == Some(tura) && hq_omp_sesje::zyje(t.get("pid").unwrap_or(&null))
    }

    fn omp_zdarzenie(&self, pid: &str, e: &Value) {
        let teraz = e.get("t").and_then(Value::as_f64).unwrap_or_else(zegar);
        let r = e
            .get("id")
            .filter(|v| prawdziwa(v))
            .map(|v| format!("o:_:{}", hq_rozmowy::tekst_z_value(v)))
            .unwrap_or_default();
        let typ = e.get("typ").and_then(Value::as_str).unwrap_or("");
        let mut ev: Option<Map<String, Value>> = None;
        if typ == "delta" && e.get("tekst").is_some_and(prawdziwa) {
            ev = Some(mapa_z_pol(vec![
                ("event", Value::String("message.delta".to_owned())),
                (
                    "delta",
                    Value::String(hq_rozmowy::tekst_z_value(e.get("tekst").unwrap_or(&Value::Null))),
                ),
                ("timestamp", liczba(teraz)),
            ]));
        } else if typ == "mysl_d" && e.get("tekst").is_some_and(prawdziwa) {
            let od = e.get("od").and_then(Value::as_f64).unwrap_or(teraz);
            let tekst = crate::utajnij(&hq_rozmowy::tekst_z_value(e.get("tekst").unwrap_or(&Value::Null)));
            ev = Some(mapa_z_pol(vec![
                ("event", Value::String("omp.mysl_delta".to_owned())),
                ("text", Value::String(tekst)),
                ("od", liczba(od)),
                ("timestamp", liczba(teraz)),
            ]));
        } else if typ == "mysl" && (e.get("tekst").is_some_and(prawdziwa) || e.get("od").is_some_and(|v| !v.is_null()))
        {
            let tekst = crate::utajnij(&hq_rozmowy::tekst_z_value(e.get("tekst").unwrap_or(&Value::Null)));
            ev = Some(mapa_z_pol(vec![
                ("event", Value::String("omp.mysl".to_owned())),
                ("text", Value::String(tekst)),
                ("od", e.get("od").cloned().unwrap_or(Value::Null)),
                ("timestamp", liczba(teraz)),
            ]));
        } else if typ == "narzedzie" {
            let nazwa = e
                .get("nazwa")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "?".to_owned());
            let intencja = e
                .get("intencja")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let mut dane = mapa_z_pol(vec![
                ("event", Value::String("tool.started".to_owned())),
                ("tool", Value::String(nazwa)),
                ("ref", Value::String(r.clone())),
                ("preview", Value::String(crate::utajnij(&intencja))),
                ("timestamp", liczba(teraz)),
            ]);
            if let Some(Value::Object(args)) = e.get("args") {
                dane.insert("args".to_owned(), Value::Object(args.clone()));
            }
            ev = Some(dane);
        } else if typ == "wyjscie" && !r.is_empty() {
            let tekst = e
                .get("tekst")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            ev = Some(mapa_z_pol(vec![
                ("event", Value::String("tool.output".to_owned())),
                ("ref", Value::String(r.clone())),
                ("preview", Value::String(crate::utajnij(&tekst))),
                ("timestamp", liczba(teraz)),
            ]));
        } else if typ == "narzedzie_koniec" {
            let start = if r.is_empty() {
                teraz
            } else {
                let st = self.stan_lock();
                let mut start = teraz;
                if let Some(dz) = st.dzienniki.get(pid) {
                    for k in dz.kroki.iter().rev() {
                        if k.get("ref").and_then(Value::as_str) == Some(r.as_str()) {
                            if let Some(ts) = k.get("ts").and_then(Value::as_f64) {
                                start = ts;
                            }
                            break;
                        }
                    }
                }
                start
            };
            let nazwa = e
                .get("nazwa")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_else(|| "?".to_owned());
            let tekst = e
                .get("tekst")
                .filter(|v| prawdziwa(v))
                .map(hq_rozmowy::tekst_z_value)
                .unwrap_or_default();
            let preview = ostatnie_znaki(&crate::utajnij(&tekst), PODGLAD_MAKS);
            ev = Some(mapa_z_pol(vec![
                ("event", Value::String("tool.completed".to_owned())),
                ("tool", Value::String(nazwa)),
                ("error", Value::Bool(e.get("blad").is_some_and(prawdziwa))),
                ("preview", Value::String(preview)),
                ("duration", liczba((teraz - start).max(0.0))),
                ("timestamp", liczba(teraz)),
            ]));
        }
        if let Some(ev) = ev {
            let _ = self.zdarzenie(pid, &Value::Object(ev));
        }
    }

    pub(super) fn omp_koniec(&self, p: &Map<String, Value>, e: &Value) -> bool {
        let pid = jako_tekst(p.get("id"));
        let p = self.przebieg(&pid).unwrap_or_else(|| p.clone());
        if e.get("ok").is_some_and(prawdziwa) {
            let odpowiedz = e
                .get("odpowiedz")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            if !odpowiedz.is_empty() {
                let mut st = self.stan_lock();
                let dz = st.dziennik(&pid);
                if dz.tekst.is_empty() {
                    dz.dopisz(&odpowiedz);
                }
            }
            let _ = self.koniec(Some(&p), "gotowe", None, None);
            return true;
        }
        if !tura_tla(&p).is_empty() {
            if jako_tekst(p.get("stan")) == "zatrzymywanie" || e.get("zatrzymana").is_some_and(prawdziwa) {
                let _ = self.koniec(Some(&p), "zatrzymane", None, None);
            } else if let Some(blad) = e.get("blad").filter(|v| prawdziwa(v)) {
                let _ = self.koniec(Some(&p), "blad", Some(blad_tury(Some(blad))), None);
            } else {
                let blad = BladPrzebiegu::nowy(
                    "omp",
                    "Tura sesji została przerwana.",
                    "The session turn was interrupted.",
                );
                let _ = self.koniec(Some(&p), "przerwane", Some(blad), None);
            }
            return true;
        }
        if e.get("blad").is_none() || e.get("ponowi").is_some_and(prawdziwa) {
            return false;
        }
        if jako_tekst(p.get("stan")) == "zatrzymywanie" || e.get("zatrzymana").is_some_and(prawdziwa) {
            let _ = self.koniec(Some(&p), "zatrzymane", None, None);
        } else {
            let _ = self.koniec(Some(&p), "blad", Some(blad_tury(e.get("blad"))), None);
        }
        true
    }

    fn omp_stan(&self, p: &Map<String, Value>, st_val: &Value, brak_od: Option<f64>) -> bool {
        let pid = jako_tekst(p.get("id"));
        let p = self.przebieg(&pid).unwrap_or_else(|| p.clone());
        let s = jako_tekst(st_val.get("stan"));
        let mut st = self.stan_lock();
        match s.as_str() {
            "kolejka" => {
                let powod = powod_omp(Some(st_val));
                let stan_p = jako_tekst(p.get("stan"));
                if stan_p == "dopisany" {
                    let teraz = zegar();
                    let pola = mapa_z_pol(vec![
                        ("dopisany_do", Value::Null),
                        ("wyslany_at", liczba(teraz)),
                        ("przyjety_at", liczba(teraz)),
                    ]);
                    let _ = self.przejdz_wew(&mut st, &p, "przyjety", Some(powod.as_str()), false, pola);
                } else if stan_p == "pracuje" {
                    let _ = self.przejdz_wew(&mut st, &p, "przyjety", Some(powod.as_str()), false, Map::new());
                } else if stan_p == "przyjety" && jako_tekst(p.get("powod")) != powod {
                    let _ = self.zmien_wew(&mut st, &p, mapa_z_pol(vec![("powod", Value::String(powod))]));
                }
                false
            }
            "wlaczony" => {
                let _ = self.koniec_wew(&mut st, Some(&p), "wlaczony", None, None);
                true
            }
            "pracuje" => {
                let stan_p = jako_tekst(p.get("stan"));
                if matches!(stan_p.as_str(), "przyjety" | "czeka_na_ture" | "dopisany") {
                    let pola = if stan_p == "dopisany" {
                        mapa_z_pol(vec![("dopisany_do", Value::Null)])
                    } else {
                        Map::new()
                    };
                    let _ = self.przejdz_wew(&mut st, &p, "pracuje", None, false, pola);
                }
                false
            }
            "gotowe" => {
                let odpowiedz = st_val
                    .get("odpowiedz")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                if !odpowiedz.is_empty() {
                    let dz = st.dziennik(&pid);
                    if dz.tekst.is_empty() {
                        dz.dopisz(&odpowiedz);
                    }
                }
                let _ = self.koniec_wew(&mut st, Some(&p), "gotowe", None, None);
                true
            }
            "zatrzymane" => {
                let _ = self.koniec_wew(&mut st, Some(&p), "zatrzymane", None, None);
                true
            }
            "blad" => {
                if jako_tekst(p.get("stan")) == "zatrzymywanie" {
                    let _ = self.koniec_wew(&mut st, Some(&p), "zatrzymane", None, None);
                } else {
                    let blad = blad_tury(st_val.get("blad"));
                    let _ = self.koniec_wew(&mut st, Some(&p), "blad", Some(blad), None);
                }
                true
            }
            _ => {
                if brak_od.is_some_and(|b| self.mono() - b > OMP_BRAK_S) {
                    let _ = self.koniec_wew(&mut st, Some(&p), "zgubione", None, None);
                    true
                } else {
                    false
                }
            }
        }
    }

    pub(super) fn stop_omp(&self, p: &Map<String, Value>) -> Result<Map<String, Value>, BladRejestru> {
        let pid = jako_tekst(p.get("id"));
        let trwa = |stan: &str| matches!(stan, "przyjety" | "pracuje" | "czeka_na_ture");
        let mut stan = jako_tekst(p.get("stan"));
        if !trwa(&stan) && stan != "wysylanie" {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Ta praca już się nie toczy.",
                "This run is not active.",
            ));
        }
        self.wstrzymaj_kolejke(p);
        let wysylany;
        let p = if stan == "wysylanie" {
            wysylany = self.zmien(p, mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]));
            stan = jako_tekst(wysylany.get("stan"));
            // resztę zrobi `wyslij_omp`, chyba że wiadomość weszła do skrzynki, zanim zobaczyła znacznik
            if !trwa(&stan) {
                return Ok(wysylany);
            }
            &wysylany
        } else {
            p
        };
        let w = self.wpis_omp(p);
        let mut przerwanie = || Ok::<(), io::Error>(());
        if stan != "pracuje" {
            if let Some(w) = w.as_ref().filter(|w| w.blad.is_empty())
                && hq_omp_sesje::wycofaj(w, &pid, &BrakZaleznosci).unwrap_or(false)
            {
                let _ = self.koniec(Some(p), "zatrzymane", None, None);
                return Ok(self.przebieg(&pid).unwrap_or_else(|| p.clone()));
            }
            let st = match w.as_ref().filter(|w| w.blad.is_empty()) {
                Some(w) => hq_omp_sesje::przebieg(w, &pid, self.mono(), &mut przerwanie, &BrakZaleznosci)
                    .unwrap_or_else(|_| Value::Object(Map::new())),
                None => Value::Object(Map::new()),
            };
            if jako_tekst(st.get("stan")) == "pracuje"
                && let Some(w) = w.as_ref().filter(|w| w.blad.is_empty())
                && hq_omp_sesje::zatrzymaj(w, Some(&pid), None, &mut przerwanie, &BrakZaleznosci).unwrap_or(false)
            {
                return Ok(self.przejdz(
                    p,
                    "zatrzymywanie",
                    None,
                    false,
                    mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]),
                ));
            }
            return Err(BladRejestru::nowy(
                409,
                "w_skrzynce",
                "Wiadomość weszła już do tury sesji; zatrzymaj ją, gdy tura ruszy.",
                "The message has already joined the session turn; stop it once the turn starts.",
            ));
        }
        let tid = tura_tla(p);
        let ok = match w.as_ref().filter(|w| w.blad.is_empty()) {
            Some(w) if tid.is_empty() => {
                hq_omp_sesje::zatrzymaj(w, Some(&pid), None, &mut przerwanie, &BrakZaleznosci).unwrap_or(false)
            }
            Some(w) => hq_omp_sesje::zatrzymaj(w, None, Some(&tid), &mut przerwanie, &BrakZaleznosci).unwrap_or(false),
            None => false,
        };
        if !ok {
            return Err(BladRejestru::nowy(
                409,
                "nieaktywny",
                "Nie udało się zatrzymać tury sesji.",
                "Could not stop the session turn.",
            ));
        }
        Ok(self.przejdz(
            p,
            "zatrzymywanie",
            None,
            false,
            mapa_z_pol(vec![("stop_lokalny", Value::Bool(true))]),
        ))
    }

    pub(super) fn omp_stara_tura(&self, p: &Map<String, Value>) -> bool {
        let Some(w) = self.wpis_omp(p) else {
            return false;
        };
        if !w.blad.is_empty() {
            return false;
        }
        let Ok(s) = hq_omp_sesje::czytaj_stan(&w) else {
            return false;
        };
        let Some(t) = s.get("tura").and_then(Value::as_object) else {
            return false;
        };
        let null = Value::Null;
        if !hq_omp_sesje::zyje(t.get("pid").unwrap_or(&null)) {
            return false;
        }
        matches!(hq_omp_sesje::proces_skrzynki(&w, Some(&s), &BrakZaleznosci), Ok(None))
    }

    pub(super) fn omp_dopisz(&self, q: &Map<String, Value>, pid: &str) -> Result<Value, ()> {
        let w = self.wpis_omp(q).ok_or(())?;
        if !w.blad.is_empty() {
            return Err(());
        }
        let payload = payload_map(q);
        let tekst = tekst_z_payload(&payload);
        let media = media_z_payload(&payload);
        hq_omp_sesje::dopisz(&w, &tekst, pid, &media, &BrakZaleznosci).map_err(|_| ())
    }

    fn dopisz_omp_dopisany(&self, pid: &str) {
        let Some(q) = self.przebieg(pid) else {
            self.stan_lock().w_locie.remove(pid);
            return;
        };
        if jako_tekst(q.get("stan")) != "dopisany" {
            self.stan_lock().w_locie.remove(pid);
            return;
        }
        let cel_id = q
            .get("dopisany_do")
            .filter(|v| prawdziwa(v))
            .map(hq_rozmowy::tekst_z_value)
            .unwrap_or_default();
        if !cel_id.is_empty()
            && let Some(wpis_id) = q.get("wpis_id").filter(|v| prawdziwa(v)).and_then(Value::as_str)
            && let Ok(db) = self.db()
            && let Ok(Some(wpis)) = db.wpis(db.polaczenie(), wpis_id)
        {
            self.zaznacz_ciecie(&cel_id, &wpis);
        }
        let wynik = self.omp_dopisz(&q, pid);
        let mut st = self.stan_lock();
        st.w_locie.remove(pid);
        match wynik {
            Ok(v) => {
                st.omp_wyslane.insert(pid.to_owned());
                let tryb = jako_tekst(v.get("tryb"));
                let agent = jako_tekst(q.get("agent"));
                self.loguj(&format!(
                    "jarvo-hq: przebieg {pid} {agent} kolejka→dopisany (do {cel_id}, {})",
                    if tryb.is_empty() { "?" } else { tryb.as_str() }
                ));
                let q_akt = self.przebieg(pid).unwrap_or_else(|| q.clone());
                let q_akt = if tryb == "kolejka" {
                    let teraz = zegar();
                    let pola = mapa_z_pol(vec![
                        ("dopisany_do", Value::Null),
                        ("wyslany_at", liczba(teraz)),
                        ("przyjety_at", liczba(teraz)),
                    ]);
                    self.przejdz_wew(&mut st, &q_akt, "przyjety", Some("kolejka"), false, pola)
                } else {
                    self.nadaj_stan_wew(&mut st, &q_akt);
                    q_akt
                };
                let wid = jako_tekst(q_akt.get("watek_id"));
                drop(st);
                self.status_watku(&wid);
                self.sledz_omp(pid);
            }
            Err(_) => {
                let powod_orig = {
                    let p = jako_tekst(q.get("powod"));
                    if p.is_empty() { "start".to_owned() } else { p }
                };
                let cel = if cel_id.is_empty() {
                    None
                } else {
                    self.przebieg(&cel_id)
                };
                let powod_rew = if cel.as_ref().is_some_and(|c| {
                    jako_prawda(c.get("stop_lokalny"))
                        || matches!(jako_tekst(c.get("stan")).as_str(), "zatrzymywanie" | "zatrzymane")
                }) {
                    "wstrzymane".to_owned()
                } else {
                    powod_orig
                };
                let q_akt = self.przebieg(pid).unwrap_or_else(|| q.clone());
                let mut pola = Map::new();
                pola.insert("dopisany_do".to_owned(), Value::Null);
                let mut payload = payload_map(&q);
                if payload.remove("klucz_dopisz").is_some() {
                    pola.insert("payload".to_owned(), Value::Object(payload));
                }
                let _ = self.przejdz_wew(&mut st, &q_akt, "kolejka", Some(powod_rew.as_str()), false, pola);
                st.omp_wyslane.remove(pid);
                drop(st);
                self.obudz();
            }
        }
    }

    fn omp_stop_control(&self, p: &Map<String, Value>) {
        let pid = jako_tekst(p.get("id"));
        let teraz = zegar();
        {
            let mut st = self.stan_lock();
            if st.omp_stop_at.get(&pid).is_some_and(|t| teraz - *t < OMP_STOP_PONOW_S) {
                return;
            }
            st.omp_stop_at.insert(pid.clone(), teraz);
        }
        let Some(w) = self.wpis_omp(p) else {
            self.omp_niedostepny(p, None);
            return;
        };
        if !w.blad.is_empty() {
            self.omp_niedostepny(p, Some(&w));
            return;
        }
        let mut przerwanie = || Ok::<(), io::Error>(());
        let tid = tura_tla(p);
        if !tid.is_empty() {
            let _ = hq_omp_sesje::zatrzymaj(&w, None, Some(&tid), &mut przerwanie, &BrakZaleznosci);
            return;
        }
        if hq_omp_sesje::wycofaj(&w, &pid, &BrakZaleznosci).unwrap_or(false) {
            let _ = self.koniec(Some(p), "zatrzymane", None, None);
            return;
        }
        let st_val = hq_omp_sesje::przebieg(&w, &pid, self.mono(), &mut przerwanie, &BrakZaleznosci)
            .unwrap_or_else(|_| Value::Object(Map::new()));
        let s = jako_tekst(st_val.get("stan"));
        if s == "pracuje" {
            let tid = tura_tla(p);
            let _ = if tid.is_empty() {
                hq_omp_sesje::zatrzymaj(&w, Some(&pid), None, &mut przerwanie, &BrakZaleznosci)
            } else {
                hq_omp_sesje::zatrzymaj(&w, None, Some(&tid), &mut przerwanie, &BrakZaleznosci)
            };
            return;
        }
        if matches!(s.as_str(), "zatrzymane" | "gotowe" | "blad" | "wlaczony") {
            self.sledz_omp(&pid);
        }
    }

    pub(super) fn kontrola_omp(&self) {
        let Ok(db) = self.db() else {
            return;
        };
        let aktywne = db.przebiegi_aktywne(db.polaczenie()).unwrap_or_default();
        for p in aktywne {
            if jako_tekst(p.get("zaplecze")) != "omp" {
                continue;
            }
            let pid = jako_tekst(p.get("id"));
            let stan = jako_tekst(p.get("stan"));
            if hq_rozmowy::STANY_KONCOWE.contains(&stan.as_str()) {
                continue;
            }
            match stan.as_str() {
                "dopisany" => {
                    let wyslane = self.stan_lock().omp_wyslane.contains(&pid);
                    if !wyslane {
                        let w_locie = {
                            let mut st = self.stan_lock();
                            if st.w_locie.contains(&pid) {
                                true
                            } else {
                                st.w_locie.insert(pid.clone());
                                false
                            }
                        };
                        if !w_locie {
                            self.dopisz_omp_dopisany(&pid);
                        }
                    }
                    let stan_akt = self
                        .przebieg(&pid)
                        .map(|p| jako_tekst(p.get("stan")))
                        .unwrap_or_default();
                    if matches!(stan_akt.as_str(), "dopisany" | "przyjety" | "pracuje" | "czeka_na_ture") {
                        self.sledz_omp(&pid);
                    }
                }
                "zatrzymywanie" => {
                    self.omp_stop_control(&p);
                    self.sledz_omp(&pid);
                }
                "przyjety" | "pracuje" | "czeka_na_ture" => {
                    self.sledz_omp(&pid);
                }
                _ => {}
            }
        }
    }

    pub(crate) fn tura_omp(&self, watek_id: &str, agent: &str, tura: &Value) -> Option<Map<String, Value>> {
        let zamek = self.stan_lock();
        let tura_obj = tura.as_object()?;
        let tid = tura_obj
            .get("id")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        if tid.is_empty() {
            return None;
        }
        let db = self.db().ok()?;
        let lancuch = format!("{TURA_OMP}{tid}");
        let lista = db.przebiegi_lancucha(db.polaczenie(), &lancuch).ok()?;
        if lista.iter().any(|q| !tura_tla(q).is_empty()) {
            return None;
        }
        if let Some(Value::Array(klucze)) = tura_obj.get("klucze") {
            for k in klucze {
                let k_id = hq_rozmowy::tekst_z_value(k);
                if self.przebieg(&k_id).is_some() {
                    return None;
                }
            }
        }
        let w = db.watek(db.polaczenie(), watek_id).ok().flatten()?;
        if jako_prawda(w.get("usuniety_at")) {
            return None;
        }
        let teraz = zegar();
        let start = match tura_obj.get("start") {
            Some(Value::Number(n)) => {
                let v = n.as_f64().unwrap_or(0.0);
                if v > 0.0 && v <= teraz { v } else { teraz }
            }
            _ => teraz,
        };
        let sama = tura_obj.get("sama").is_some_and(prawdziwa);
        let opis = if sama {
            "(praca własna sesji, bez wiadomości: np. po wyniku zadania w tle)"
        } else {
            "(tura sesji z wiadomości spoza panelu)"
        };
        let payload = Value::Object(mapa_z_pol(vec![
            ("prosba", Value::String(opis.to_owned())),
            ("obrazy", Value::Array(Vec::new())),
            ("sama", Value::Bool(sama)),
        ]));
        let pola = mapa_z_pol(vec![
            ("watek_id", Value::String(watek_id.to_owned())),
            ("wpis_id", Value::Null),
            ("agent", Value::String(agent.to_owned())),
            ("rola", Value::String("rozmowa".to_owned())),
            ("zrodlo", Value::String("system".to_owned())),
            ("lancuch_id", Value::String(lancuch)),
            ("lancuch_zrodlo", Value::String("obca".to_owned())),
            ("stan", Value::String("pracuje".to_owned())),
            ("powod", Value::String(String::new())),
            ("utworzony_at", liczba(start)),
            ("wyslany_at", liczba(start)),
            ("przyjety_at", liczba(start)),
            ("zaplecze", Value::String("omp".to_owned())),
            ("payload", payload),
        ]);
        let p = z_k(|k| db.dodaj_przebieg(k, None, pola)).ok()?;
        drop(zamek);
        let pid = jako_tekst(p.get("id"));
        self.loguj(&format!(
            "jarvo-hq: przebieg {pid} {agent} —→pracuje (tura sesji {tid}{})",
            if sama { ", sama" } else { "" }
        ));
        self.nadaj_stan(&p);
        self.status_watku(watek_id);
        self.sledz_omp(&pid);
        Some(p)
    }

    pub(crate) fn lista_rozmowcow_silnika(&self) -> Result<Vec<Value>, String> {
        let db = self.db().map_err(|e| BladOmp::from(e).nazwa())?;
        let mut stan = zablokuj(&self.wewn.omp.rozmowcy);
        let mut z = ZaleznosciOmp::nowy(self, &db);
        hq_rozmowcy::lista(&mut stan, &mut z).map_err(|e| e.nazwa())
    }

    /// Rozmówcy z samej bazy, gdy silnik panelu nie działa: bez stanu procesów i bez pól podagentów.
    pub(crate) fn lista_rozmowcow_z_bazy(&self, db: &Rozmowy<BazaSqlite>) -> Result<Vec<Value>, String> {
        let mut stan = hq_rozmowcy::Stan::nowy(self.home().to_path_buf());
        let mut z = ZaleznosciOmp::nowy(self, db);
        z.podagenci = false;
        hq_rozmowcy::lista(&mut stan, &mut z).map_err(|e| e.nazwa())
    }

    pub(crate) fn wstrzyknij_raporty(&self, raporty: &[Value]) -> bool {
        let Ok(db) = self.db() else {
            return false;
        };
        let mut stan = zablokuj(&self.wewn.omp.rozmowcy);
        let mut z = ZaleznosciOmp::nowy(self, &db);
        match hq_rozmowcy::raporty(&mut stan, &mut z, raporty) {
            Ok(_) => true,
            Err(e) => {
                self.loguj(&format!("jarvo-hq: raporty w rozmowach: {}", e.nazwa()));
                false
            }
        }
    }

    pub(crate) fn omp_synchronizuj(&self) {
        let Ok(db) = self.db() else {
            return;
        };
        let mut stan = zablokuj(&self.wewn.omp.rozmowcy);
        let mut z = ZaleznosciOmp::nowy(self, &db);
        if let Err(e) = hq_rozmowcy::synchronizuj(&mut stan, &mut z) {
            self.loguj(&format!("jarvo-hq: rozmowcy: {}", e.nazwa()));
        }
    }

    pub(super) fn omp_stany_sync(&self, tylko_omp: bool) -> Vec<Value> {
        let Ok(db) = self.db() else {
            return Vec::new();
        };
        let mut stan = zablokuj(&self.wewn.omp.rozmowcy);
        let mut z = ZaleznosciOmp::nowy(self, &db);
        if let Err(e) = hq_rozmowcy::stany(&mut stan, &mut z, tylko_omp) {
            self.loguj(&format!("jarvo-hq: rozmowcy: {}", e.nazwa()));
        }
        hq_rozmowcy::tury_omp(&stan)
    }

    /// Skąd czytać podgląd wiersza z listy podagentów i prac w tle rozmówcy.
    pub(crate) fn zrodlo_pracy(&self, klucz: &str, id: &str) -> Option<Zrodlo> {
        zablokuj(&self.wewn.omp.podagenci).zrodlo(klucz, id)
    }

    /// Podagenci i prace w tle jednej sesji omp (`s:op`), w kształcie listy z panelu.
    pub(crate) fn podagenci_sesji(&self, klucz: &str) -> Vec<Value> {
        match zablokuj(&self.wewn.omp.podagenci).stan(klucz).json() {
            Value::Object(mut m) => match m.remove("podagenci") {
                Some(Value::Array(lista)) => lista,
                _ => Vec::new(),
            },
            _ => Vec::new(),
        }
    }

    pub(crate) fn omp_czujnik_tik_sync(&self) -> Vec<Value> {
        {
            let mut cz = zablokuj(&self.wewn.omp.podagenci);
            let mut ot = OtoczenieOmp { rej: self };
            if let Err(e) = cz.tik(zegar(), &mut ot) {
                self.loguj(&format!("jarvo-hq: podagenci omp: {}", e.nazwa()));
            }
        }
        let Ok(db) = self.db() else {
            return Vec::new();
        };
        let mut stan = zablokuj(&self.wewn.omp.rozmowcy);
        let mut z = ZaleznosciOmp::nowy(self, &db);
        let syg = match hq_rozmowcy::sygnatura_omp(&mut stan, &mut z) {
            Ok(s) => s,
            Err(e) => {
                self.loguj(&format!("jarvo-hq: rozmowcy: {}", e.nazwa()));
                return Vec::new();
            }
        };
        let poprzednia = zablokuj(&self.wewn.omp.syg).clone();
        let zmiana = poprzednia.as_ref().is_some_and(|p| p != &syg);
        let mut tury = Vec::new();
        if zmiana {
            if let Err(e) = hq_rozmowcy::stany(&mut stan, &mut z, true) {
                self.loguj(&format!("jarvo-hq: rozmowcy: {}", e.nazwa()));
            }
            tury = hq_rozmowcy::tury_omp(&stan);
        }
        *zablokuj(&self.wewn.omp.syg) = Some(syg);
        tury
    }

    fn omp_tura_z_value(&self, t: &Value) {
        let wid = t.get("watek_id").map(hq_rozmowy::tekst_z_value).unwrap_or_default();
        let agent = t.get("agent").map(hq_rozmowy::tekst_z_value).unwrap_or_default();
        if let Some(tura) = t.get("tura") {
            let _ = self.tura_omp(&wid, &agent, tura);
        }
    }

    /// Pierwszy odczyt pliku sesji (setki MB) trwa sekundy, następne czytają tylko dopisane linie. Idzie przed pierwszą
    /// rundą stanów, bo runda trzyma zamek listy rozmówców.
    fn omp_wczytaj_sesje(&self) {
        for (_, w) in hq_omp_sesje::wpisy(&self.wewn.home, None, &BrakZaleznosci).unwrap_or_default() {
            if w.blad.is_empty()
                && let Ok(Some(plik)) = hq_omp_sesje::plik_sesji(&w)
            {
                zablokuj(&crate::os_rozmowy::CZYTNIK_OMP).odpowiedzi(&plik);
            }
        }
    }

    pub(super) async fn omp_rozmowcy_petla(&self) {
        let rej = self.clone();
        let _ = tokio::task::spawn_blocking(move || rej.omp_wczytaj_sesje()).await;
        while self.wewn.dziala.load(Ordering::SeqCst) {
            let rej = self.clone();
            let tury: Vec<Value> = tokio::task::spawn_blocking(move || rej.omp_stany_sync(false))
                .await
                .unwrap_or_default();
            for t in tury {
                self.omp_tura_z_value(&t);
            }
            let _ = tokio::time::timeout(Duration::from_secs(2), self.wewn.stany_budzik.notified()).await;
        }
    }

    /// Start panelu to zwykle aktualizacja albo restart, po których procesy omp śpią: sesje używane w ostatniej dobie
    /// wstają same. Druga prośba jest dla skrzynki ze starym kodem, która przy pierwszej dopiero kończy.
    pub(super) async fn omp_po_starcie(&self) {
        for za_s in [20, 70] {
            tokio::time::sleep(Duration::from_secs(za_s)).await;
            if !self.wewn.dziala.load(Ordering::SeqCst) {
                return;
            }
            let rej = self.clone();
            let _ = tokio::task::spawn_blocking(move || {
                let wpisy = hq_omp_sesje::wpisy(&rej.wewn.home, None, &BrakZaleznosci).unwrap_or_default();
                for (klucz, w) in wpisy {
                    if w.blad.is_empty()
                        && hq_omp_sesje::uzywana_od(&w, DOBA)
                        && let Err(e) = hq_omp_sesje::przygotuj(&w)
                    {
                        rej.loguj(&format!("jarvo-hq: sesja {klucz} na zapas: {e}"));
                    }
                }
            })
            .await;
        }
    }

    pub(super) async fn omp_czujnik_petla(&self) {
        while self.wewn.dziala.load(Ordering::SeqCst) {
            tokio::time::sleep(Duration::from_secs_f64(0.15)).await;
            if !self.wewn.dziala.load(Ordering::SeqCst) {
                break;
            }
            let rej = self.clone();
            let tury: Vec<Value> = tokio::task::spawn_blocking(move || rej.omp_czujnik_tik_sync())
                .await
                .unwrap_or_default();
            for t in tury {
                self.omp_tura_z_value(&t);
            }
        }
    }
}
