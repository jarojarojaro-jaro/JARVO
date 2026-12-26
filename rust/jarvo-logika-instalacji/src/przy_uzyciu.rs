//! Instalacja przy pierwszym użyciu (docs/NATYWNIE.md: c3 pkt 9, etap E11: E11, E13, M04, U05).
//!
//! Instalator bierze z manifestu (vendor/natywne.lock.json) tylko wpisy `kiedy: instalacja`. Wpisy `kiedy: przy-uzyciu`
//! instaluje program, który ich potrzebuje, w chwili pierwszego użycia, tą samą drogą co instalator:
//!
//!   narzędzie  plik z manifestu przez rust/jarvo-logika-instalacji/src/pobieracz.rs (suma sha256 przed rozpakowaniem, katalog wersji, pasek na
//!              stderr) do `<program>/narzedzia/<nazwa>/<wersja>`: platform-tools i scrcpy (`jarvo android`, po
//!              akceptacji licencji Google), three (podgląd warsztatu 3D bez Node.js),
//!   venv       lock z sumami przez rust/jarvo-logika-instalacji/src/venvy.rs (uv i Python z instalacji, --require-hashes) do
//!              `<program>/venvs/<nazwa>-<12 znaków sumy locka>`: cad (warsztat 3D), manimgx (Wideograf).
//!
//! Wynik trafia do `<stan>/narzedzia.json` (ten sam wpis co z instalatora: wersja, katalog, bin, env; venv także python)
//! pod blokadą i zapisem atomowym, w tym samym formacie co instalator, a `<stan>/srodowisko.json` dostaje jego zmienne
//! tak, jak zapisałby je instalator: następny przebieg instalacji niczego tu nie zmienia (zachowuje te wpisy, bo czyta
//! narzedzia.json i dokłada swoje). Procesy Jarva uruchomione później mają te programy w PATH i ich zmienne (np.
//! JARVO_CAD_PYTHON, ADB_MDNS); procesy, które już działają (brama i panel), dostają je dopiero po restarcie, dlatego
//! programy floty pytają o narzędzie tym modułem (`gotowe_narzedzie`, `gotowy_venv`), a nie tylko o zmienną.
//!
//! Wołają go procesy Jarva i floty (`jarvo android`, jarvo skrypt cad w terminalu agenta, manimgx): korzeń z JARVO_ROOT albo
//! domyślny (rust/jarvo-fundament/src/sciezki.rs), kod aktywnej wersji z `<program>/current.json`, katalog cache instalacji z jej zapisu
//! (`uklad_instalacji`: na Linuksie JARVO_ROOT z otoczenia floty przeniósłby cache pod korzeń). Bez instalacji natywnej
//! (kontener: narzędzia są w obrazie) `natywnie()` daje False i nic nie instalujemy. Każdy błąd instalacji (sieć, suma,
//! uv zablokowany przez ochronę systemu, zapis na dysku) to BladPrzyUzyciu z radą, nigdy ślad stosu. Pobieraniem
//! sterują wołający (c3 pkt 9: „z paskiem i pytaniem”): `jarvo android` pyta o licencję Google, a program manimgx
//! instaluje venv dopiero za zgodą (pytanie w terminalu właściciela albo `manimgx --jarvo-zainstaluj`).

use std::ffi::OsStr;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::manifest::BladPliku;
use crate::{instalator, venvy};
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json, zaokraglij,
};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;

/// Wpis w `<stan>/narzedzia.json`.
pub(crate) const SPIS: &str = "narzedzia.json";
/// Zamek zapisu wpisu w `<stan>/narzedzia.json` (odczyt, zmiana, zapis atomowy).
pub(crate) const ZAMEK_SPISU: &str = "narzedzia.lock";
/// Jedno pobieranie narzędzia naraz (dwa terminale agentów przy pierwszym użyciu).
pub const ZAMEK: &str = "przy-uzyciu.lock";

/// Narzędzia albo venvu nie da się zainstalować (komunikat po polsku z radą, bez sekretów).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladPrzyUzyciu {
    pub komunikat: String,
}

impl BladPrzyUzyciu {
    pub(crate) fn nowy(komunikat: impl Into<String>) -> Self {
        BladPrzyUzyciu {
            komunikat: komunikat.into(),
        }
    }
}

impl fmt::Display for BladPrzyUzyciu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.komunikat)
    }
}

impl std::error::Error for BladPrzyUzyciu {}

/// Błąd operacji modułu: własny wyjątek `BladPrzyUzyciu` albo błąd rdzenia.
#[derive(Debug)]
pub enum BladOperacji {
    PrzyUzyciu(BladPrzyUzyciu),
    Rdzen(Blad),
}

impl From<Blad> for BladOperacji {
    fn from(blad: Blad) -> Self {
        BladOperacji::Rdzen(blad)
    }
}

impl From<BladPrzyUzyciu> for BladOperacji {
    fn from(blad: BladPrzyUzyciu) -> Self {
        BladOperacji::PrzyUzyciu(blad)
    }
}

impl fmt::Display for BladOperacji {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladOperacji::PrzyUzyciu(b) => b.fmt(f),
            BladOperacji::Rdzen(b) => b.fmt(f),
        }
    }
}

impl std::error::Error for BladOperacji {}

/// Wyjątek Pythona według kategorii z `except` modułu: tekst jest już tym, co Python wstawia w komunikat.
#[derive(Debug, Default, Clone, PartialEq, Eq)]
pub struct OpisBledu {
    pub oserror_opis: Option<String>,
    pub oserror_pelny: Option<String>,
    pub wartosc: Option<String>,
    pub typ: Option<String>,
    pub atrybut: Option<String>,
    pub uklad: Option<String>,
    pub venv: Option<String>,
    pub hermes: Option<String>,
    pub pobieranie: Option<String>,
}

/// Kategorie błędu rdzenia jak wyjątki Pythona, które rzucał oryginalny moduł.
pub fn opis_bledu(b: &Blad) -> OpisBledu {
    let mut o = OpisBledu::default();
    match b {
        Blad::System { zrodlo, .. } => {
            let krotki = match zrodlo.raw_os_error() {
                Some(kod) => system::opis_bledu(kod),
                None => zrodlo.to_string(),
            };
            o.oserror_opis = Some(krotki);
            o.oserror_pelny = Some(b.to_string());
        }
        Blad::Komunikat { rodzaj, tekst } => match rodzaj {
            Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => {
                o.oserror_opis = Some(tekst.clone());
                o.oserror_pelny = Some(tekst.clone());
            }
            Rodzaj::ZlaWartosc => o.wartosc = Some(tekst.clone()),
            Rodzaj::BrakKlucza => o.wartosc = Some(b.to_string()),
            Rodzaj::ZlyTyp => o.typ = Some(tekst.clone()),
            Rodzaj::BrakAtrybutu => o.atrybut = Some(tekst.clone()),
            Rodzaj::Uklad => o.uklad = Some(tekst.clone()),
            Rodzaj::Venv => o.venv = Some(tekst.clone()),
            Rodzaj::Hermes => o.hermes = Some(tekst.clone()),
            Rodzaj::Pobieranie => o.pobieranie = Some(tekst.clone()),
            _ => {}
        },
        Blad::Utf8 { .. } | Blad::Json { .. } => o.wartosc = Some(b.to_string()),
    }
    o
}

/// Błąd operacji z rozpoznaniem kategorii wyjątku Pythona.
pub trait BladPrzyUzyciuOps: From<Blad> + From<BladPrzyUzyciu> + From<BladOperacji> {
    fn opis_bledu(&self) -> OpisBledu;

    fn oserror_opis(&self) -> Option<String> {
        self.opis_bledu().oserror_opis
    }

    fn oserror_pelny(&self) -> Option<String> {
        self.opis_bledu().oserror_pelny
    }

    fn wartosc(&self) -> Option<String> {
        self.opis_bledu().wartosc
    }

    fn typ(&self) -> Option<String> {
        self.opis_bledu().typ
    }

    fn atrybut(&self) -> Option<String> {
        self.opis_bledu().atrybut
    }

    fn uklad(&self) -> Option<String> {
        self.opis_bledu().uklad
    }

    fn venv(&self) -> Option<String> {
        self.opis_bledu().venv
    }

    fn hermes(&self) -> Option<String> {
        self.opis_bledu().hermes
    }

    fn pobieranie(&self) -> Option<String> {
        self.opis_bledu().pobieranie
    }
}

impl BladPrzyUzyciuOps for BladOperacji {
    fn opis_bledu(&self) -> OpisBledu {
        match self {
            BladOperacji::PrzyUzyciu(_) => OpisBledu::default(),
            BladOperacji::Rdzen(b) => opis_bledu(b),
        }
    }
}

/// Operacje zależne od modułów sąsiadów: zapis atomowy, ustawienia instalatora i instalacja venvu.
pub trait Sasiedzi<E: BladPrzyUzyciuOps> {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), E>;

    fn ustawienia(&mut self) -> Result<Vec<String>, E>;

    // Sygnatura zgodna z venvy.zainstaluj i wywołaniem z testów; grupowanie zmieniłoby interfejs.
    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), E>;
}

/// Sąsiedzi tej instalacji: prawdziwy zapis, ustawienia instalatora i venvy.
#[derive(Debug)]
pub struct NatywniSasiedzi;

impl<E: BladPrzyUzyciuOps> Sasiedzi<E> for NatywniSasiedzi {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), E> {
        Ok(przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20)?)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, E> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), E> {
        venvy::zainstaluj(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

/// Układ z katalogiem cache, z którym działa instalacja (None: bez zmian). Procesy floty mają JARVO_ROOT
/// w otoczeniu, a na Linuksie JARVO_ROOT przenosi cache z katalogów XDG pod korzeń (sciezki.uklad), więc przy
/// domyślnym korzeniu pierwsze użycie z terminala agenta zapisałoby w srodowisko.json inne UV_CACHE_DIR, PIP_CACHE_DIR,
/// npm_config_cache, HF_HOME i XDG_CACHE_HOME niż instalator. Cache bierzemy z zapisu instalatora:
/// UV_CACHE_DIR = <cache>/uv w <stan>/srodowisko.json. Bez pliku (instalacja niedokończona) układ bez zmian.
pub(crate) fn uklad_instalacji(u: &Uklad) -> Result<Option<Uklad>, Blad> {
    let zapis = wczytaj_json(&zlacz(&u.stan, "srodowisko.json"));
    let zapis = match zapis {
        Value::Object(mapa) => match mapa.get("UV_CACHE_DIR") {
            Some(Value::String(s)) => s.clone(),
            _ => return Ok(None),
        },
        _ => return Ok(None),
    };
    if !system::isabs(OsStr::new(&zapis)) {
        return Ok(None);
    }
    let p = system::pathlib(OsStr::new(&zapis));
    if nazwa_path(&p) != "uv" {
        return Ok(None);
    }
    let cache = rodzic_pathlib(&p);
    let a = system::abspath(cache.as_os_str()).map_err(Blad::bez_sciezki)?;
    let b = system::abspath(u.cache.as_os_str()).map_err(Blad::bez_sciezki)?;
    if system::normcase(a.as_os_str()) != system::normcase(b.as_os_str()) {
        let mut nowy = u.clone();
        nowy.cache = system::pathlib(cache.as_os_str());
        Ok(Some(nowy))
    } else {
        Ok(None)
    }
}

/// Układ katalogów instalacji: JARVO_ROOT z otoczenia (procesy Jarva i floty go mają) albo domyślny korzeń,
/// z katalogiem cache tej instalacji (`uklad_instalacji`).
pub fn uklad(env: &impl Otoczenie) -> Result<Uklad, Blad> {
    let u = jarvo_fundament::sciezki::uklad(env)?;
    Ok(uklad_instalacji(&u)?.unwrap_or(u))
}

/// Stan strumienia do rozpoznania terminala.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum StanStrumienia {
    NieTerminal,
    Terminal,
    Deskryptor(i64),
}

/// Czy strumień jest terminalem, w którym można zapytać właściciela. Na Windows isatty() daje True także dla NUL
/// (stdin=DEVNULL procesu w tle, zadanie Harmonogramu), więc tam liczy się jeszcze GetConsoleMode uchwytu.
pub fn terminal(strumien: StanStrumienia, windows: bool, konsola: impl FnOnce(i64) -> bool) -> bool {
    match strumien {
        StanStrumienia::NieTerminal => false,
        StanStrumienia::Terminal => true,
        StanStrumienia::Deskryptor(fd) => {
            if !windows {
                true
            } else {
                konsola(fd)
            }
        }
    }
}

/// Czy to instalacja natywna (jest `<program>/current.json`), a nie kontener albo kopia repo bez instalacji.
pub fn natywnie(u: &Uklad) -> bool {
    zlacz(&u.program, "current.json").is_file()
}

/// Kod aktywnej wersji Jarva (manifest i locki venvów), a bez current.json katalog tego modułu.
pub fn app_instalacji(u: &Uklad, app_domyslny: &Path) -> Result<PathBuf, Blad> {
    let biez = crate::srodowisko::biezace(u);
    let app = match biez {
        Value::Object(mapa) => match mapa.get("app") {
            Some(v) if prawdziwa(v) => Some(v.clone()),
            _ => None,
        },
        _ => None,
    };
    match app {
        Some(Value::String(s)) => Ok(system::pathlib(OsStr::new(&s))),
        Some(inne) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(&inne)),
        )),
        None => Ok(system::pathlib(app_domyslny.as_os_str())),
    }
}

fn json_dane(dane: &Value) -> String {
    format!("{}\n", dumps(dane, false, true, Some(2)))
}

/// Wpis `klucz` z `<stan>/narzedzia.json` jako słownik albo None.
pub fn wpis(u: &Uklad, klucz: &str) -> Option<Value> {
    match crate::srodowisko::narzedzia(u) {
        Value::Object(mapa) => match mapa.get(klucz) {
            Some(Value::Object(w)) => Some(Value::Object(w.clone())),
            _ => None,
        },
        _ => None,
    }
}

fn iterowalne_wartosci(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Program z katalogów `bin` wpisu (Windows: .exe), np. adb z platform-tools, scrcpy, uv.
pub fn program_narzedzia(wpis_narzedzia: Option<&Value>, nazwa: &str) -> Result<Option<PathBuf>, Blad> {
    let Some(Value::Object(mapa)) = wpis_narzedzia else {
        return Ok(None);
    };
    let bin = mapa.get("bin").filter(|v| prawdziwa(v));
    let katalogi = match bin {
        Some(v) => iterowalne_wartosci(v)?,
        None => Vec::new(),
    };
    let katalogi = if katalogi.is_empty() {
        let katalog = mapa.get("katalog").cloned().unwrap_or(Value::Null);
        let katalog = if prawdziwa(&katalog) {
            katalog
        } else {
            Value::String(String::new())
        };
        vec![katalog]
    } else {
        katalogi
    };
    let plik = if jarvo_fundament::sciezki::WINDOWS {
        format!("{nazwa}.exe")
    } else {
        nazwa.to_owned()
    };
    for k in katalogi {
        let s = tekst_pythona(&k);
        if s.is_empty() {
            continue;
        }
        let katalog = system::pathlib(OsStr::new(&s));
        let p = zlacz(&katalog, plik.as_str());
        if p.is_file() {
            return Ok(Some(p));
        }
    }
    Ok(None)
}

/// python.exe (Windows) albo bin/python3 z wpisu Pythona z manifestu (python312, python313).
pub(crate) fn python_narzedzia(wpis_narzedzia: Option<&Value>) -> Result<Option<PathBuf>, Blad> {
    let Some(Value::Object(mapa)) = wpis_narzedzia else {
        return Ok(None);
    };
    let Some(katalog) = mapa.get("katalog").filter(|v| prawdziwa(v)) else {
        return Ok(None);
    };
    let k = system::pathlib(OsStr::new(&tekst_pythona(katalog)));
    let p = if jarvo_fundament::sciezki::WINDOWS {
        zlacz(&k, "python.exe")
    } else {
        zlacz(&zlacz(&k, "bin"), "python3")
    };
    Ok(p.is_file().then_some(p))
}

fn blad_niepelny(nazwa: &str, sciezka: &Path, e: &Blad) -> BladPrzyUzyciu {
    BladPrzyUzyciu::nowy(format!(
        "{nazwa}: wpis w manifeście {} jest niepełny ({}): uruchom instalację Jarva jeszcze raz",
        tekst_sciezki(sciezka),
        e
    ))
}

fn plik_manifestu(app: &Path, nazwa: &str, platforma: Option<&str>) -> Result<(String, Value), BladOperacji> {
    let sciezka = crate::manifest::sciezka_locka(app);
    let narz = match crate::manifest::wczytaj(app) {
        Ok(n) => n,
        Err(b) => {
            let o = opis_bledu(&b);
            if o.oserror_pelny.is_some() || o.wartosc.is_some() {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "manifest narzędzi {} jest nieczytelny ({}): uruchom instalację Jarva jeszcze raz",
                    tekst_sciezki(&sciezka),
                    b
                ))
                .into());
            }
            return Err(b.into());
        }
    };
    let mapa = match &narz {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument of type '{}' is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    };
    if !mapa.contains_key(nazwa) {
        return Err(BladPrzyUzyciu::nowy(format!(
            "{nazwa}: nie ma go w manifeście tej wersji Jarva ({})",
            tekst_sciezki(&sciezka)
        ))
        .into());
    }
    let plat = match platforma.filter(|p| !p.is_empty()) {
        Some(p) => p.to_owned(),
        None => match jarvo_fundament::sciezki::platforma(None, None) {
            Ok(p) => p,
            Err(b) => return Err(blad_niepelny(nazwa, &sciezka, &b).into()),
        },
    };
    let plik = match crate::manifest::plik(&narz, nazwa, &plat) {
        Ok(p) => p,
        Err(BladPliku::BrakNarzedzia(k)) => return Err(BladPrzyUzyciu::nowy(k).into()),
        Err(BladPliku::Wartosc(b)) => {
            let o = opis_bledu(&b);
            if o.wartosc.is_some() || o.typ.is_some() || o.uklad.is_some() {
                return Err(blad_niepelny(nazwa, &sciezka, &b).into());
            }
            return Err(b.into());
        }
    };
    let wersja = match crate::manifest::wersja(&narz, nazwa) {
        Ok(w) => w,
        Err(b) => {
            let o = opis_bledu(&b);
            if o.wartosc.is_some() || o.typ.is_some() || o.uklad.is_some() {
                return Err(blad_niepelny(nazwa, &sciezka, &b).into());
            }
            return Err(b.into());
        }
    };
    let ma_sume = match &plik {
        Value::Object(m) => m.get("sha256").is_some_and(prawdziwa),
        _ => false,
    };
    if !ma_sume {
        return Err(
            BladPrzyUzyciu::nowy(format!("{nazwa}: wpis w manifeście bez pliku z sumą dla tej platformy")).into(),
        );
    }
    Ok((wersja, plik))
}

fn sciezka_z_wartosci(b: &Value, katalog: &Path) -> Result<String, Blad> {
    match b {
        Value::String(s) => Ok(tekst_sciezki(&zlacz(katalog, s.as_str()))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "unsupported operand type(s) for /: 'PosixPath' and '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

/// Wpis jak instalator._Instalacja.narzedzie: wersja, katalog, bin, env ({katalog} rozwinięty).
pub(crate) fn spis_narzedzia(wersja: &str, plik: &Value, katalog: &Path) -> Result<Value, Blad> {
    let mapa = match plik {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let katalog_tekst = tekst_sciezki(katalog);
    let mut bin = Vec::new();
    if let Some(wartosc) = mapa.get("bin").filter(|v| prawdziwa(v)) {
        let elementy = iterowalne_wartosci(wartosc)?;
        for b in elementy {
            bin.push(Value::String(sciezka_z_wartosci(&b, katalog)?));
        }
    }
    let mut env = Map::new();
    if let Some(wartosc) = mapa.get("env").filter(|v| prawdziwa(v)) {
        let Value::Object(mapa_env) = wartosc else {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'items'", typ_pythona(wartosc)),
            ));
        };
        for (k, v) in mapa_env {
            let tekst = tekst_pythona(v).replace("{katalog}", &katalog_tekst);
            env.insert(k.clone(), Value::String(tekst));
        }
    }
    let mut wynik = Map::new();
    wynik.insert("wersja".to_owned(), Value::String(wersja.to_owned()));
    wynik.insert("katalog".to_owned(), Value::String(katalog_tekst));
    wynik.insert("bin".to_owned(), Value::Array(bin));
    wynik.insert("env".to_owned(), Value::Object(env));
    Ok(Value::Object(wynik))
}

fn gotowy_katalog(katalog: &Path, plik: &Value) -> Result<bool, Blad> {
    let suma = match plik {
        Value::Object(m) => m.get("sha256"),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona(inne)),
            ));
        }
    };
    let sciezka = zlacz(katalog, ".jarvo-suma");
    let tekst =
        match jarvo_fundament::przenosne::czytaj_tekst(&sciezka, jarvo_fundament::przenosne::Kodowanie::Utf8, 10) {
            Ok(t) => t,
            Err(Blad::System { .. }) => return Ok(false),
            Err(b) => return Err(b),
        };
    let suma = match suma {
        Some(Value::String(s)) => s.as_str(),
        _ => return Ok(false),
    };
    Ok(suma == system::py_strip(&tekst))
}

fn int_z_value(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u)
                    .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "Python int too large to convert to C long"))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Ok(0)
            }
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        Value::Null | Value::Array(_) | Value::Object(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(v)
            ),
        )),
    }
}

fn int_albo_zero(v: Option<&Value>) -> Result<i64, Blad> {
    match v {
        Some(w) if prawdziwa(w) => int_z_value(w),
        _ => Ok(0),
    }
}

/// Ile MB pobierze narzędzie (rozmiar pliku z manifestu) albo None.
pub fn rozmiar_mb(app: &Path, nazwa: &str, platforma: Option<&str>) -> Result<Option<f64>, BladOperacji> {
    let (_, plik) = match plik_manifestu(app, nazwa, platforma) {
        Ok(w) => w,
        Err(BladOperacji::PrzyUzyciu(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let mapa = match &plik {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )
            .into());
        }
    };
    let bajty = int_albo_zero(mapa.get("rozmiar")).map_err(BladOperacji::Rdzen)?;
    let mb = zaokraglij(bajty as f64 / 1e6, 1);
    Ok(if mb == 0.0 { None } else { Some(mb) })
}

/// Wpis narzędzia, gdy jest na dysku w wersji z manifestu (bez sieci i bez zapisu), inaczej None.
pub fn gotowe_narzedzie(
    u: &Uklad,
    nazwa: &str,
    app: Option<&Path>,
    platforma: Option<&str>,
    app_domyslny: &Path,
) -> Result<Option<Value>, BladOperacji> {
    let app = match app {
        Some(p) => system::pathlib(p.as_os_str()),
        None => app_instalacji(u, app_domyslny).map_err(BladOperacji::Rdzen)?,
    };
    let (wersja, plik) = match plik_manifestu(&app, nazwa, platforma) {
        Ok(w) => w,
        Err(BladOperacji::PrzyUzyciu(_)) => return Ok(None),
        Err(e) => return Err(e),
    };
    let katalog = zlacz_wiele(
        &u.program,
        &["narzedzia", nazwa, &crate::pobieracz::katalog_wersji(&wersja)],
    );
    if !gotowy_katalog(&katalog, &plik).map_err(BladOperacji::Rdzen)? {
        return Ok(None);
    }
    let spis = spis_narzedzia(&wersja, &plik, &katalog).map_err(BladOperacji::Rdzen)?;
    Ok(Some(spis))
}

fn opcjonalny_i64(mapa: &Map<String, Value>, klucz: &str) -> Result<Option<i64>, Blad> {
    match mapa.get(klucz) {
        None | Some(Value::Null) => Ok(None),
        Some(v) => Ok(Some(int_z_value(v)?)),
    }
}

fn opcjonalny_tekst(mapa: &Map<String, Value>, klucz: &str) -> Result<Option<String>, Blad> {
    match mapa.get(klucz) {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => Ok(Some(s.clone())),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
            )),
        },
        _ => Ok(None),
    }
}

fn lista_tekstow(mapa: &Map<String, Value>, klucz: &str) -> Result<Vec<String>, Blad> {
    let Some(v) = mapa.get(klucz) else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    let elementy = iterowalne_wartosci(v)?;
    let mut wynik = Vec::new();
    for e in elementy {
        match e {
            Value::String(s) => wynik.push(s),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(&inne)),
                ));
            }
        }
    }
    Ok(wynik)
}

fn pary_tekstow(mapa: &Map<String, Value>, klucz: &str) -> Result<Vec<(String, String)>, Blad> {
    let Some(v) = mapa.get(klucz) else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    let elementy = match v {
        Value::Array(a) => a.clone(),
        Value::Object(m) => m
            .iter()
            .map(|(k, v)| Value::Array(vec![Value::String(k.clone()), v.clone()]))
            .collect(),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut wynik = Vec::new();
    for e in elementy {
        let Value::Array(para) = e else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "cannot unpack non-iterable object"));
        };
        if para.len() != 2 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("not enough values to unpack (expected 2, got {})", para.len()),
            ));
        }
        let (a, b) = match (&para[0], &para[1]) {
            (Value::String(a), Value::String(b)) => (a.clone(), b.clone()),
            _ => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "expected str, bytes or os.PathLike object",
                ));
            }
        };
        wynik.push((a, b));
    }
    Ok(wynik)
}

fn wpis_pliku_z(plik: &Value) -> Result<crate::pobieracz::WpisPliku, Blad> {
    let mapa = match plik {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let tekst = |klucz: &str| -> Result<String, Blad> {
        match mapa.get(klucz) {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
            )),
            None => Err(Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        }
    };
    Ok(crate::pobieracz::WpisPliku {
        url: tekst("url")?,
        sha256: tekst("sha256")?,
        rozmiar: opcjonalny_i64(mapa, "rozmiar")?,
        format: opcjonalny_tekst(mapa, "format")?,
        usun_poziom: int_albo_zero(mapa.get("usun_poziom"))?,
        nazwa_pliku: opcjonalny_tekst(mapa, "nazwa_pliku")?,
        usun: lista_tekstow(mapa, "usun")?,
        zmien_nazwe: pary_tekstow(mapa, "zmien_nazwe")?,
    })
}

fn wpis_venvu(app: &Path, nazwa: &str) -> Result<Value, BladOperacji> {
    let sciezka = crate::manifest::sciezka_locka(app);
    let venvy = match crate::manifest::venvy(app) {
        Ok(v) => v,
        Err(b) => {
            let o = opis_bledu(&b);
            if o.oserror_pelny.is_some() || o.wartosc.is_some() || o.typ.is_some() || o.atrybut.is_some() {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "manifest narzędzi {} jest nieczytelny ({})",
                    tekst_sciezki(&sciezka),
                    b
                ))
                .into());
            }
            return Err(b.into());
        }
    };
    let w = match &venvy {
        Value::Object(mapa) => mapa.get(nazwa).cloned(),
        inne => {
            let b = Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            );
            return Err(BladPrzyUzyciu::nowy(format!(
                "manifest narzędzi {} jest nieczytelny ({})",
                tekst_sciezki(&sciezka),
                b
            ))
            .into());
        }
    };
    let Some(Value::Object(mapa)) = w else {
        return Err(BladPrzyUzyciu::nowy(format!(
            "venv {nazwa}: nie ma go w manifeście tej wersji Jarva ({})",
            tekst_sciezki(&sciezka)
        ))
        .into());
    };
    let sha = mapa.get("sha256").is_some_and(prawdziwa);
    let lock = mapa.get("lock").is_some_and(prawdziwa);
    if !sha || !lock {
        return Err(BladPrzyUzyciu::nowy(format!(
            "venv {nazwa}: wpis w manifeście bez locka albo jego sumy ({})",
            tekst_sciezki(&sciezka)
        ))
        .into());
    }
    Ok(Value::Object(mapa))
}

fn programy_venvu(u: &Uklad, w: &Value, nazwa: &str) -> Result<(PathBuf, PathBuf), BladOperacji> {
    let narz = crate::srodowisko::narzedzia(u);
    let mapa = match &narz {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )
            .into());
        }
    };
    let py_wart = match w {
        Value::Object(m) => m.get("python"),
        _ => None,
    };
    let py_nazwa = match py_wart {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => "python312".to_owned(),
    };
    let uv = program_narzedzia(mapa.get("uv"), "uv").map_err(BladOperacji::Rdzen)?;
    let py = python_narzedzia(mapa.get(&py_nazwa)).map_err(BladOperacji::Rdzen)?;
    if uv.is_none() || py.is_none() {
        let brak = if uv.is_none() && py.is_none() {
            format!("uv i {py_nazwa}")
        } else if uv.is_none() {
            "uv".to_owned()
        } else {
            py_nazwa
        };
        return Err(BladPrzyUzyciu::nowy(format!(
            "venv {nazwa} potrzebuje {brak} z instalacji Jarva, a nie ma ich w {}: uruchom instalację jeszcze raz",
            tekst_sciezki(&zlacz(&u.stan, SPIS))
        ))
        .into());
    }
    Ok((uv.unwrap(), py.unwrap()))
}

/// Wpis venvu `nazwa`, gdy jest gotowy dla locka z manifestu tej wersji (znacznik venvu), inaczej None.
pub fn gotowy_venv(
    u: &Uklad,
    nazwa: &str,
    app: Option<&Path>,
    app_domyslny: &Path,
) -> Result<Option<Value>, BladOperacji> {
    let app = match app {
        Some(p) => system::pathlib(p.as_os_str()),
        None => app_instalacji(u, app_domyslny).map_err(BladOperacji::Rdzen)?,
    };
    let wynik = (|| -> Result<Option<Value>, BladOperacji> {
        let w = wpis_venvu(&app, nazwa)?;
        let (_uv, py) = programy_venvu(u, &w, nazwa)?;
        let kat = crate::venvy::katalog(u, nazwa, &w).map_err(BladOperacji::Rdzen)?;
        if crate::venvy::gotowy(&kat, &w, &py).map_err(BladOperacji::Rdzen)? {
            let spis = crate::venvy::wpis_spisu(nazwa, &w, &kat).map_err(BladOperacji::Rdzen)?;
            Ok(Some(spis))
        } else {
            Ok(None)
        }
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(BladOperacji::PrzyUzyciu(_)) => Ok(None),
        Err(BladOperacji::Rdzen(b)) => {
            let o = opis_bledu(&b);
            if o.oserror_pelny.is_some() {
                Ok(None)
            } else {
                Err(BladOperacji::Rdzen(b))
            }
        }
    }
}

/// Co zainstaluje pierwsze użycie: {"venv", "python", "pobranie_mb", "venv_mb", "paczek"} (bez sieci).
pub fn opis_venvu(
    u: &Uklad,
    nazwa: &str,
    app: Option<&Path>,
    platforma: Option<&str>,
    app_domyslny: &Path,
) -> Result<Value, BladOperacji> {
    let app = match app {
        Some(p) => system::pathlib(p.as_os_str()),
        None => app_instalacji(u, app_domyslny).map_err(BladOperacji::Rdzen)?,
    };
    let w = wpis_venvu(&app, nazwa)?;
    let platforma = match platforma.filter(|p| !p.is_empty()) {
        Some(p) => p.to_owned(),
        None => jarvo_fundament::sciezki::platforma(None, None).map_err(BladOperacji::Rdzen)?,
    };
    let mapa = match &w {
        Value::Object(m) => m,
        _ => {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "venv: wpis nie jest słownikiem").into());
        }
    };
    let python = mapa.get("python").cloned().unwrap_or(Value::Null);
    let pobranie_mb = match mapa.get("pobranie_mb") {
        Some(v) if prawdziwa(v) => match v {
            Value::Object(m) => m.get(&platforma).cloned().unwrap_or(Value::Null),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                )
                .into());
            }
        },
        _ => Value::Null,
    };
    let venv_mb = mapa.get("venv_mb").cloned().unwrap_or(Value::Null);
    let paczek = mapa.get("paczek").cloned().unwrap_or(Value::Null);
    let mut wynik = Map::new();
    wynik.insert("venv".to_owned(), Value::String(nazwa.to_owned()));
    wynik.insert("python".to_owned(), python);
    wynik.insert("pobranie_mb".to_owned(), pobranie_mb);
    wynik.insert("venv_mb".to_owned(), venv_mb);
    wynik.insert("paczek".to_owned(), paczek);
    Ok(Value::Object(wynik))
}

/// `odswiez_srodowisko`: `<stan>/srodowisko.json` z nowym wpisem, ta sama treść, którą zapisałby krok
/// „Środowisko procesów” instalatora (baza = ustawienia instalacji). Bez pliku (instalacja niedokończona) nic nie robi.
pub(crate) fn odswiez_srodowisko<E: BladPrzyUzyciuOps, S: Sasiedzi<E>>(
    u: &Uklad,
    narz: Option<&Value>,
    sasiedzi: &mut S,
) -> Result<bool, E> {
    let cel = zlacz(&u.stan, "srodowisko.json");
    if !cel.is_file() {
        return Ok(false);
    }
    let ustawienia = sasiedzi.ustawienia()?;
    let dane = wczytaj_json(&zlacz(&u.stan, "ustawienia.json"));
    let mut ust = Map::new();
    if let Value::Object(mapa) = dane {
        for (k, v) in mapa {
            if ustawienia.iter().any(|u| u == &k) && prawdziwa(&v) {
                let tekst = system::py_strip(&tekst_pythona(&v)).to_owned();
                if !tekst.is_empty() {
                    ust.insert(k, Value::String(tekst));
                }
            }
        }
    }
    let narz = match narz {
        Some(n) => n.clone(),
        None => crate::srodowisko::narzedzia(u),
    };
    let przed = std::fs::read(&cel).map_err(|e| E::from(Blad::systemu(e, &cel)))?;
    let baza = Value::Object(ust);
    let env = crate::srodowisko::srodowisko(u, &baza, None, Some(&narz), None).map_err(E::from)?;
    crate::srodowisko::zapisz(u, &env, Some(&narz), None).map_err(E::from)?;
    let po = std::fs::read(&cel).map_err(|e| E::from(Blad::systemu(e, &cel)))?;
    Ok(po != przed)
}

/// Wpis `klucz` w `<stan>/narzedzia.json` (reszta pliku bez zmian), potem `<stan>/srodowisko.json` z jego zmiennymi,
/// tak jak zapisałby go instalator. True = plik się zmienił.
pub fn zapisz_wpis<E: BladPrzyUzyciuOps, S: Sasiedzi<E>>(
    u: &Uklad,
    klucz: &str,
    nowy: &Value,
    sasiedzi: &mut S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, E> {
    let zamek = jarvo_fundament::przenosne::Zamek::new(&zlacz(&u.stan, ZAMEK_SPISU), true);
    let _blokada = zamek.zajmij(przerwanie).map_err(E::from)?;
    let dane = crate::srodowisko::narzedzia(u);
    let Value::Object(mut mapa) = dane else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "narzedzia.json: nie słownik").into());
    };
    if mapa.get(klucz) == Some(nowy) {
        return Ok(false);
    }
    mapa.insert(klucz.to_owned(), nowy.clone());
    let dane = Value::Object(mapa);
    let tekst = json_dane(&dane);
    sasiedzi.zapisz_atomowo(&zlacz(&u.stan, SPIS), &tekst)?;
    odswiez_srodowisko(u, Some(&dane), sasiedzi)?;
    Ok(true)
}

/// Co `narzedzie` potrzebuje do wywołania: instalacja, nazwa, kod Jarva, platforma i pasek.
#[derive(Debug)]
pub struct Zadanie<'a> {
    pub u: &'a Uklad,
    pub nazwa: &'a str,
    pub app: Option<&'a Path>,
    pub platforma: Option<&'a str>,
    pub app_domyslny: &'a Path,
    pub pasek: bool,
}

/// Narzędzie `nazwa` z manifestu: gotowe zostaje (bez sieci), inaczej pobranie z sumą i wpis w narzedzia.json.
/// Zwraca wpis (wersja, katalog, bin, env). BladPrzyUzyciu, gdy manifest go nie ma albo pobranie się nie uda.
pub fn narzedzie<E: BladPrzyUzyciuOps, S: Sasiedzi<E>>(
    zadanie: &Zadanie<'_>,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    wyjscie: &mut dyn crate::pobieracz::Wyjscie<E>,
    sasiedzi: &mut S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let u = zadanie.u;
    let nazwa = zadanie.nazwa;
    if !natywnie(u) {
        return Err(BladPrzyUzyciu::nowy(format!(
            "{nazwa}: brak instalacji natywnej Jarva w {} (instalacja przy pierwszym użyciu działa tylko w niej)",
            tekst_sciezki(&u.root)
        ))
        .into());
    }
    let app = match zadanie.app {
        Some(p) => system::pathlib(p.as_os_str()),
        None => app_instalacji(u, zadanie.app_domyslny).map_err(E::from)?,
    };
    let (wersja, plik) = plik_manifestu(&app, nazwa, zadanie.platforma).map_err(E::from)?;
    let katalog = zlacz_wiele(
        &u.program,
        &["narzedzia", nazwa, &crate::pobieracz::katalog_wersji(&wersja)],
    );
    let spis = spis_narzedzia(&wersja, &plik, &katalog).map_err(E::from)?;
    let wynik = (|| -> Result<Value, E> {
        if gotowy_katalog(&katalog, &plik).map_err(E::from)? {
            if wpis(u, nazwa).as_ref() != Some(&spis) {
                zapisz_wpis(u, nazwa, &spis, sasiedzi, przerwanie)?;
            }
            return Ok(spis.clone());
        }
        let zamek = jarvo_fundament::przenosne::Zamek::new(&zlacz(&u.stan, ZAMEK), true);
        let _blokada = zamek.zajmij(przerwanie).map_err(E::from)?;
        if !gotowy_katalog(&katalog, &plik).map_err(E::from)? {
            let mapa = match &plik {
                Value::Object(m) => m,
                _ => unreachable!(),
            };
            let bajty = int_albo_zero(mapa.get("rozmiar")).map_err(|b| E::from(BladOperacji::Rdzen(b)))?;
            let mb = zaokraglij(bajty as f64 / 1e6, 1);
            log(&format!(
                "{nazwa} {wersja}: pierwsze użycie, pobieram z sumą z manifestu ({} MB)",
                repr_float(mb)
            ))?;
            let wpis_pliku = wpis_pliku_z(&plik).map_err(|b| E::from(BladOperacji::Rdzen(b)))?;
            let katalog_narzedzi = zlacz(&u.program, "narzedzia");
            let pobrane = zlacz(&u.cache, "pobrane");
            let mut opcje = crate::pobieracz::OpcjeInstalacji {
                pasek: zadanie.pasek,
                wyjscie,
                usun_archiwum: true,
                postep: None,
            };
            crate::pobieracz::zainstaluj(
                nazwa,
                &wersja,
                &wpis_pliku,
                &katalog_narzedzi,
                &pobrane,
                &mut opcje,
                przerwanie,
            )?;
        }
        zapisz_wpis(u, nazwa, &spis, sasiedzi, przerwanie)?;
        Ok(spis.clone())
    })();
    let spis = match wynik {
        Ok(w) => w,
        Err(e) => {
            if let Some(tekst) = e.pobieranie() {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "{}. Przy błędzie sieci spróbuj jeszcze raz (pobieranie wznowi się); inna suma albo uszkodzone \
                     archiwum to sprawa do zgłoszenia, nie do obejścia.",
                    tekst.trim_end_matches('.')
                ))
                .into());
            }
            if let Some(opis) = e.oserror_opis() {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "{nazwa}: instalacja w {} albo zapis w {} się nie udał ({opis}): sprawdź miejsce na dysku i \
                     uprawnienia, potem spróbuj jeszcze raz",
                    tekst_sciezki(&katalog),
                    tekst_sciezki(&u.stan)
                ))
                .into());
            }
            return Err(e);
        }
    };
    log(&format!("{nazwa} {wersja}: gotowe ({})", tekst_sciezki(&katalog)))?;
    Ok(spis)
}

fn wartosc_albo_pytajnik(v: Option<&Value>) -> String {
    match v {
        Some(w) if prawdziwa(w) => tekst_pythona(w),
        _ => "?".to_owned(),
    }
}

/// Venv `nazwa` z locka manifestu: gotowy zostaje (bez uv i bez sieci), inaczej instalacja przez rust/jarvo-logika-instalacji/src/venvy.rs
/// z wyjściem uv w `log` i wpis `venv-<nazwa>` w narzedzia.json. Zwraca wpis (katalog, python, env).
pub fn venv<E: BladPrzyUzyciuOps, S: Sasiedzi<E>>(
    u: &Uklad,
    nazwa: &str,
    app: Option<&Path>,
    app_domyslny: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    sasiedzi: &mut S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    if !natywnie(u) {
        return Err(BladPrzyUzyciu::nowy(format!(
            "venv {nazwa}: brak instalacji natywnej Jarva w {}",
            tekst_sciezki(&u.root)
        ))
        .into());
    }
    let app = match app {
        Some(p) => system::pathlib(p.as_os_str()),
        None => app_instalacji(u, app_domyslny).map_err(E::from)?,
    };
    let w = wpis_venvu(&app, nazwa).map_err(E::from)?;
    let (uv, py) = programy_venvu(u, &w, nazwa).map_err(E::from)?;
    let wynik = (|| -> Result<Value, E> {
        let kat = crate::venvy::katalog(u, nazwa, &w).map_err(E::from)?;
        if !crate::venvy::gotowy(&kat, &w, &py).map_err(E::from)? {
            let o = opis_venvu(u, nazwa, Some(&app), None, app_domyslny).map_err(E::from)?;
            let mapa = match &o {
                Value::Object(m) => m,
                _ => unreachable!(),
            };
            let paczek = wartosc_albo_pytajnik(mapa.get("paczek"));
            let pobranie = wartosc_albo_pytajnik(mapa.get("pobranie_mb"));
            let venv_mb = wartosc_albo_pytajnik(mapa.get("venv_mb"));
            log(&format!(
                "venv {nazwa}: pierwsze użycie, instaluję z locka z sumami ({paczek} paczek, ok. {pobranie} MB \
                 pobrania, ok. {venv_mb} MB na dysku; zwykle 1–3 min)"
            ))?;
        }
        let (spis, _zmiana) = sasiedzi.zainstaluj_venv(u, &app, nazwa, &w, &uv, &py, log, przerwanie)?;
        zapisz_wpis(u, &format!("venv-{nazwa}"), &spis, sasiedzi, przerwanie)?;
        Ok(spis)
    })();
    match wynik {
        Ok(w) => Ok(w),
        Err(e) => {
            if let Some(tekst) = e.venv() {
                return Err(BladPrzyUzyciu::nowy(tekst).into());
            }
            if let Some(tekst) = e.hermes() {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "venv {nazwa}: {}. Gdy system blokuje uv ({}), np. Smart App Control albo antywirus, dopuść \
                     program instalacji Jarva i spróbuj jeszcze raz.",
                    tekst.trim_end_matches('.'),
                    tekst_sciezki(&uv)
                ))
                .into());
            }
            if let Some(opis) = e.oserror_opis().or_else(|| e.wartosc()).or_else(|| e.typ()) {
                return Err(BladPrzyUzyciu::nowy(format!(
                    "venv {nazwa}: instalacja albo zapis w {} i {} się nie udał ({opis}): sprawdź miejsce na dysku \
                     i uprawnienia, potem spróbuj jeszcze raz",
                    tekst_sciezki(&zlacz(&u.program, "venvs")),
                    tekst_sciezki(&u.stan)
                ))
                .into());
            }
            Err(e)
        }
    }
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::sync::mpsc;
    use std::thread;
    use std::time::Duration;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

    fn uklad_testowy(root: &Path) -> Uklad {
        jarvo_fundament::sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap()
    }

    fn app_z_manifestem(t: &Katalog, dane: &Value) -> PathBuf {
        let app = t.sciezka().join("app");
        fs::create_dir_all(app.join("vendor")).unwrap();
        fs::write(
            app.join("vendor").join("natywne.lock.json"),
            dumps(dane, false, false, None),
        )
        .unwrap();
        app
    }

    fn manifest_narzedzia() -> Value {
        json!({
            "version": 1,
            "narzedzia": {
                "atrapa": {
                    "wersja": "1.0",
                    "kiedy": "przy-uzyciu",
                    "pliki": {
                        "windows-x64": {
                            "url": "https://example.test/atrapa.zip",
                            "sha256": "a".repeat(64),
                            "rozmiar": 8_200_000,
                            "bin": ["."],
                            "env": {"ATRAPA_DIR": "{katalog}"}
                        },
                        "linux-arm64": {"brak": "atrapa nie ma wydania na Linux arm64"}
                    }
                },
                "zle": {"wersja": "1"},
                "brak": {
                    "wersja": "2",
                    "pliki": {"windows-x64": {"brak": "nie wydaje wersji"}}
                }
            },
            "venvy": {
                "cad": {
                    "python": "python312",
                    "lock": "lock.txt",
                    "sha256": "b".repeat(64),
                    "paczek": 1,
                    "pobranie_mb": {"windows-x64": 215},
                    "venv_mb": 597
                }
            }
        })
    }

    struct TestSasiedzi {
        ustawienia: Vec<String>,
        zapisy: Vec<(PathBuf, String)>,
        blad_zapisu: Option<Blad>,
        wynik_venvu: Option<Result<(Value, bool), Blad>>,
        ustawienia_wolane: usize,
    }

    impl TestSasiedzi {
        fn nowy() -> Self {
            TestSasiedzi {
                ustawienia: Vec::new(),
                zapisy: Vec::new(),
                blad_zapisu: None,
                wynik_venvu: None,
                ustawienia_wolane: 0,
            }
        }
    }

    impl Sasiedzi<BladOperacji> for TestSasiedzi {
        fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladOperacji> {
            if let Some(blad) = self.blad_zapisu.take() {
                return Err(BladOperacji::Rdzen(blad));
            }
            self.zapisy.push((cel.to_path_buf(), tekst.to_owned()));
            jarvo_fundament::przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladOperacji::Rdzen)
        }

        fn ustawienia(&mut self) -> Result<Vec<String>, BladOperacji> {
            self.ustawienia_wolane += 1;
            Ok(self.ustawienia.clone())
        }

        fn zainstaluj_venv(
            &mut self,
            u: &Uklad,
            app: &Path,
            nazwa: &str,
            wpis: &Value,
            uv: &Path,
            python: &Path,
            log: &mut dyn FnMut(&str) -> Result<(), BladOperacji>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(Value, bool), BladOperacji> {
            if let Some(wynik) = self.wynik_venvu.take() {
                return wynik.map_err(BladOperacji::Rdzen);
            }
            crate::venvy::zainstaluj(u, app, nazwa, wpis, uv, python, log, przerwanie)
        }
    }

    struct PusteWyjscie;

    impl crate::pobieracz::Wyjscie<BladOperacji> for PusteWyjscie {
        fn isatty(&mut self) -> Result<bool, BladOperacji> {
            Ok(false)
        }

        fn pisz(&mut self, _tekst: &str) -> Result<(), BladOperacji> {
            Ok(())
        }

        fn oproznij(&mut self) -> Result<(), BladOperacji> {
            Ok(())
        }
    }

    #[test]
    fn uklad_instalacji_czyta_cache_instalatora() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("root");
        let u = uklad_testowy(&root);
        fs::create_dir_all(&u.stan).unwrap();
        assert!(uklad_instalacji(&u).unwrap().is_none());

        let xdg = t.sciezka().join("xdg");
        let zapis = json!({"UV_CACHE_DIR": tekst_sciezki(&xdg.join("uv"))});
        fs::write(u.stan.join("srodowisko.json"), zapis.to_string()).unwrap();
        let nowy = uklad_instalacji(&u).unwrap().unwrap();
        assert_eq!(nowy.cache, system::pathlib(xdg.as_os_str()));
        assert_eq!(nowy.root, u.root);
        assert_eq!(nowy.stan, u.stan);

        fs::write(
            u.stan.join("srodowisko.json"),
            json!({"UV_CACHE_DIR": "wzgledny/uv"}).to_string(),
        )
        .unwrap();
        assert!(uklad_instalacji(&u).unwrap().is_none());
        fs::write(
            u.stan.join("srodowisko.json"),
            json!({"UV_CACHE_DIR": tekst_sciezki(&xdg.join("inny"))}).to_string(),
        )
        .unwrap();
        assert!(uklad_instalacji(&u).unwrap().is_none());
        fs::write(
            u.stan.join("srodowisko.json"),
            json!({"UV_CACHE_DIR": tekst_sciezki(&u.cache.join("uv"))}).to_string(),
        )
        .unwrap();
        assert!(uklad_instalacji(&u).unwrap().is_none());
    }

    #[test]
    fn plik_manifestu_bledy_i_rozmiar() {
        let t = Katalog::nowy();
        let app = app_z_manifestem(&t, &manifest_narzedzia());
        assert_eq!(rozmiar_mb(&app, "atrapa", Some("windows-x64")).unwrap(), Some(8.2));
        assert_eq!(rozmiar_mb(&app, "atrapa", Some("linux-arm64")).unwrap(), None);
        assert_eq!(rozmiar_mb(&app, "brak", Some("windows-x64")).unwrap(), None);
        assert_eq!(rozmiar_mb(&app, "nie-ma", Some("windows-x64")).unwrap(), None);
        let (wersja, plik) = plik_manifestu(&app, "atrapa", Some("windows-x64")).unwrap();
        assert_eq!(wersja, "1.0");
        assert_eq!(plik["sha256"], "a".repeat(64));

        let blad = plik_manifestu(&app, "nie-ma", Some("windows-x64")).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("nie ma go w manifeście")));
        let blad = plik_manifestu(&app, "zle", Some("windows-x64")).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("brak pliku")));
        let blad = plik_manifestu(&app, "brak", Some("windows-x64")).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("nie wydaje wersji")));

        let pusty = t.sciezka().join("bez-manifestu");
        let blad = plik_manifestu(&pusty, "atrapa", Some("windows-x64")).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("jest nieczytelny")));
    }

    #[test]
    fn spis_narzedzia_kolejnosc_i_sciezki() {
        let plik = json!({
            "bin": [".", "bin"],
            "env": {"A": "{katalog}", "B": "x{katalog}y"}
        });
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("atrapa").join("1.0");
        let spis = spis_narzedzia("1.0", &plik, &katalog).unwrap();
        let mapa = spis.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["wersja", "katalog", "bin", "env"]);
        assert_eq!(mapa["bin"], json!([katalog, katalog.join("bin")]));
        assert_eq!(
            mapa["env"],
            json!({"A": katalog, "B": format!("x{}y", katalog.display())})
        );
    }

    #[test]
    fn program_i_python_narzedzia() {
        let t = Katalog::nowy();
        let bin = t.sciezka().join("bin-uv");
        fs::create_dir_all(&bin).unwrap();
        let nazwa_uv = if jarvo_fundament::sciezki::WINDOWS {
            "uv.exe"
        } else {
            "uv"
        };
        fs::write(bin.join(nazwa_uv), b"").unwrap();
        let wpis = json!({"bin": [tekst_sciezki(&bin)]});
        assert_eq!(
            program_narzedzia(Some(&wpis), "uv").unwrap(),
            Some(system::pathlib(bin.join(nazwa_uv).as_os_str()))
        );
        assert_eq!(program_narzedzia(None, "uv").unwrap(), None);
        assert_eq!(program_narzedzia(Some(&json!("nie-dict")), "uv").unwrap(), None);

        let py = t.sciezka().join("py312");
        let plik_py = if jarvo_fundament::sciezki::WINDOWS {
            py.join("python.exe")
        } else {
            py.join("bin").join("python3")
        };
        fs::create_dir_all(plik_py.parent().unwrap()).unwrap();
        fs::write(&plik_py, b"").unwrap();
        let wpis_py = json!({"katalog": tekst_sciezki(&py)});
        assert_eq!(
            python_narzedzia(Some(&wpis_py)).unwrap(),
            Some(system::pathlib(plik_py.as_os_str()))
        );
        assert_eq!(python_narzedzia(Some(&json!({"katalog": ""}))).unwrap(), None);
        assert_eq!(python_narzedzia(None).unwrap(), None);
    }

    #[test]
    fn narzedzie_gotowe_bez_sieci_i_bledy_zapisu() {
        let t = Katalog::nowy();
        let app = app_z_manifestem(&t, &manifest_narzedzia());
        let u = uklad_testowy(&t.sciezka().join("root"));
        fs::create_dir_all(&u.program).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.program.join("current.json"),
            json!({"app": tekst_sciezki(&app)}).to_string(),
        )
        .unwrap();
        let katalog = u.program.join("narzedzia").join("atrapa").join("1.0");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join(".jarvo-suma"), format!("{}\n", "a".repeat(64))).unwrap();

        let gotowy = gotowe_narzedzie(&u, "atrapa", None, Some("windows-x64"), &app)
            .unwrap()
            .unwrap();
        assert_eq!(gotowy["katalog"], tekst_sciezki(&katalog));
        assert_eq!(gotowy["bin"], json!([tekst_sciezki(&katalog)]));

        let mut sasiedzi = TestSasiedzi::nowy();
        let logi = std::rc::Rc::new(std::cell::RefCell::new(Vec::new()));
        let logi_c = logi.clone();
        let mut log = move |tekst: &str| -> Result<(), BladOperacji> {
            logi_c.borrow_mut().push(tekst.to_owned());
            Ok(())
        };
        let mut wyjscie = PusteWyjscie;
        let mut nic = || Ok(());
        let zadanie = Zadanie {
            u: &u,
            nazwa: "atrapa",
            app: None,
            platforma: Some("windows-x64"),
            app_domyslny: &app,
            pasek: false,
        };
        let spis = narzedzie(&zadanie, &mut log, &mut wyjscie, &mut sasiedzi, &mut nic).unwrap();
        assert_eq!(spis, gotowy);
        assert_eq_ostatni_log(logi.borrow().as_slice(), "atrapa 1.0: gotowe");
        assert_eq!(sasiedzi.zapisy.len(), 1);
        assert!(sasiedzi.zapisy[0].1.ends_with('\n'));
        assert_eq!(wpis(&u, "atrapa"), Some(spis.clone()));
        let przed = sasiedzi.zapisy.len();
        let spis2 = narzedzie(&zadanie, &mut log, &mut wyjscie, &mut sasiedzi, &mut nic).unwrap();
        assert_eq!(spis2, spis);
        assert_eq!(sasiedzi.zapisy.len(), przed);

        fs::remove_file(u.stan.join(SPIS)).unwrap();
        sasiedzi.blad_zapisu = Some(Blad::komunikat(Rodzaj::System, "No space left on device"));
        let blad = narzedzie(&zadanie, &mut log, &mut wyjscie, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladOperacji::PrzyUzyciu(b)
                if b.komunikat.contains("No space left on device") && b.komunikat.contains("miejsce na dysku")
        ));

        fs::remove_file(u.program.join("current.json")).unwrap();
        let blad = narzedzie(&zadanie, &mut log, &mut wyjscie, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("instalacji natywnej")));
    }

    fn assert_eq_ostatni_log(logi: &[String], poczatek: &str) {
        let ostatni = logi.last().map(String::as_str).unwrap_or("");
        assert!(ostatni.starts_with(poczatek), "{ostatni}");
    }

    #[test]
    fn zapisz_wpis_i_odswiez_srodowisko() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t.sciezka().join("root"));
        fs::create_dir_all(&u.stan).unwrap();
        let mut sasiedzi = TestSasiedzi::nowy();
        sasiedzi.ustawienia = vec!["JARVO_PANEL_PORT".to_owned(), "JARVO_INNE".to_owned()];
        assert!(!odswiez_srodowisko(&u, None, &mut sasiedzi).unwrap());
        assert_eq!(sasiedzi.ustawienia_wolane, 0);

        fs::write(
            u.stan.join("ustawienia.json"),
            json!({"JARVO_PANEL_PORT": "19260", "JARVO_INNE": "x", "POMIJANE": "y"}).to_string(),
        )
        .unwrap();
        fs::write(u.stan.join("srodowisko.json"), "{}\n").unwrap();
        let nowy = json!({"wersja": "1.0", "env": {"ATRAPA_DIR": "/a"}});
        let mut nic = || Ok(());
        assert!(zapisz_wpis(&u, "atrapa", &nowy, &mut sasiedzi, &mut nic).unwrap());
        assert_eq!(sasiedzi.ustawienia_wolane, 1);
        let tekst = fs::read_to_string(u.stan.join(SPIS)).unwrap();
        assert_eq!(tekst, json_dane(&json!({"atrapa": nowy})));
        let env = wczytaj_json(&u.stan.join("srodowisko.json"));
        assert_eq!(env["JARVO_PANEL_PORT"], "19260");
        assert_eq!(env["JARVO_INNE"], "x");
        assert!(env.get("POMIJANE").is_none());
        assert!(!zapisz_wpis(&u, "atrapa", &nowy, &mut sasiedzi, &mut nic).unwrap());
        assert_eq!(sasiedzi.ustawienia_wolane, 1);
        assert_eq!(sasiedzi.zapisy.len(), 1);
    }

    #[test]
    fn venv_bledy_i_opis() {
        let t = Katalog::nowy();
        let app = app_z_manifestem(&t, &manifest_narzedzia());
        let u = uklad_testowy(&t.sciezka().join("root"));
        fs::create_dir_all(&u.program).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.program.join("current.json"),
            json!({"app": tekst_sciezki(&app)}).to_string(),
        )
        .unwrap();
        fs::write(app.join("lock.txt"), b"x==1\n").unwrap();
        let mut sasiedzi = TestSasiedzi::nowy();
        let mut log = |_t: &str| -> Result<(), BladOperacji> { Ok(()) };
        let mut nic = || Ok(());
        let blad = venv(&u, "cad", None, &app, &mut log, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("uv i python312")));

        let uv_dir = t.sciezka().join("uv");
        fs::create_dir_all(&uv_dir).unwrap();
        let uv_plik = uv_dir.join(if jarvo_fundament::sciezki::WINDOWS {
            "uv.exe"
        } else {
            "uv"
        });
        fs::write(&uv_plik, b"").unwrap();
        let py_dir = t.sciezka().join("py312");
        let py_plik = if jarvo_fundament::sciezki::WINDOWS {
            py_dir.join("python.exe")
        } else {
            py_dir.join("bin").join("python3")
        };
        fs::create_dir_all(py_plik.parent().unwrap()).unwrap();
        fs::write(&py_plik, b"").unwrap();
        fs::write(
            u.stan.join(SPIS),
            json!({
                "uv": {"wersja": "0.12.13", "katalog": tekst_sciezki(&uv_dir), "bin": [tekst_sciezki(&uv_dir)]},
                "python312": {"wersja": "3.12.15", "katalog": tekst_sciezki(&py_dir), "bin": []}
            })
            .to_string(),
        )
        .unwrap();
        assert!(gotowy_venv(&u, "cad", None, &app).unwrap().is_none());

        let opis = opis_venvu(&u, "cad", None, Some("windows-x64"), &app).unwrap();
        let klucze: Vec<&str> = opis.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["venv", "python", "pobranie_mb", "venv_mb", "paczek"]);
        assert_eq!(opis["venv"], "cad");
        assert_eq!(opis["python"], "python312");
        assert_eq!(opis["pobranie_mb"], 215);
        assert_eq!(opis["venv_mb"], 597);
        assert_eq!(opis["paczek"], 1);

        sasiedzi.wynik_venvu = Some(Err(Blad::komunikat(
            Rodzaj::Hermes,
            "Nie uruchomię uv.exe: zablokowany.",
        )));
        let blad = venv(&u, "cad", None, &app, &mut log, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladOperacji::PrzyUzyciu(b)
                if b.komunikat.contains("Smart App Control")
                    && b.komunikat.contains("Nie uruchomię uv.exe: zablokowany.")
        ));

        sasiedzi.wynik_venvu = Some(Err(Blad::komunikat(
            Rodzaj::Venv,
            "suma pliku z PyPI nie zgadza się z lockiem",
        )));
        let blad = venv(&u, "cad", None, &app, &mut log, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladOperacji::PrzyUzyciu(b) if b.komunikat == "suma pliku z PyPI nie zgadza się z lockiem"
        ));

        sasiedzi.wynik_venvu = Some(Err(Blad::komunikat(Rodzaj::System, "No space left on device")));
        let blad = venv(&u, "cad", None, &app, &mut log, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladOperacji::PrzyUzyciu(b)
                if b.komunikat.contains("No space left on device") && b.komunikat.contains("miejsce na dysku")
        ));

        let blad = venv(&u, "nie-ma", None, &app, &mut log, &mut sasiedzi, &mut nic).unwrap_err();
        assert!(matches!(blad, BladOperacji::PrzyUzyciu(b) if b.komunikat.contains("nie ma go w manifeście")));
    }

    #[test]
    fn zapisz_wpis_przerywany_sygnalem() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t.sciezka().join("root"));
        fs::create_dir_all(&u.stan).unwrap();
        let sciezka = zlacz(&u.stan, ZAMEK_SPISU);
        let (tx, rx) = mpsc::channel();
        let watek = thread::spawn(move || {
            let zamek = jarvo_fundament::przenosne::Zamek::new(&sciezka, true);
            let blokada = zamek.zajmij(&mut || Ok(())).unwrap();
            tx.send(()).unwrap();
            thread::sleep(Duration::from_millis(300));
            drop(blokada);
        });
        rx.recv().unwrap();
        let mut sasiedzi = TestSasiedzi::nowy();
        let mut przerwan = 0;
        let wynik = zapisz_wpis(&u, "x", &json!({}), &mut sasiedzi, &mut || {
            przerwan += 1;
            Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
        });
        assert!(wynik.is_err());
        assert!(przerwan > 0);
        watek.join().unwrap();
    }

    #[test]
    fn terminal_stany() {
        assert!(!terminal(StanStrumienia::NieTerminal, false, |_| true));
        assert!(terminal(StanStrumienia::Terminal, true, |_| false));
        assert!(terminal(StanStrumienia::Deskryptor(1), false, |_| false));
        assert!(terminal(StanStrumienia::Deskryptor(1), true, |fd| fd == 1));
        assert!(!terminal(StanStrumienia::Deskryptor(2), true, |fd| fd == 1));
    }
}
