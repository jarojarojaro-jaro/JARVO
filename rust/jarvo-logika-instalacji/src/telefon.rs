//! Telefony właściciela dla floty przez serwer MCP PHONEUSE: `jarvo telefon on|off|status|przydziel|zabierz|spis`
//! (docs/MOBILE.md „Telefon przez PHONEUSE”).
//!
//! Logika `jarvo/telefon.py` bez Pythona: stan `<stan>/telefon.json`, wpis `mcp_servers.phone` w profilach
//! (YAML czytany i pisany Pythonem Hermesa z kodu aktywnej wersji Jarva), sprawdzenie serwera i SDK, restart bramy
//! bez kart w toku i spis telefonów z pomiaru adb. Zależności spoza modułu (android, flota, nadzorca, przy_uzyciu,
//! stan, hq/plugin/prace.py, czas i wypisywanie) idą przez trait `Operacje`, żeby logika działała też bez Pythona.

use std::collections::BTreeMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, float_json, parsuj, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json,
};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::{Uklad, WINDOWS};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as podziel_linie;
use jarvo_fundament::{limit_czasu, sprawdz_przerwanie};

/// Plik stanu w `<stan>`.
pub const STAN: &str = "telefon.json";
/// Nazwa serwera MCP: narzędzia `mcp__phone__<narzędzie>`.
pub const SERWER: &str = "phone";
/// Klucz serwera w config.yaml profilu.
pub const KLUCZ: &str = "mcp_servers.phone";
/// Profile z serwerem phone (wszystkie narzędzia).
pub const PROFILE: [&str; 1] = ["jarvo"];
/// Wzór agenta biznesowego z przydziałem telefonu.
pub const WZOR_PROFILU_BIZNESOWEGO: &str = r"^jarvo-[a-z0-9][a-z0-9-]{0,47}$";
/// Zmienna katalogu domowego (`os.path.expanduser`).
pub const DOM: &str = if WINDOWS { "USERPROFILE" } else { "HOME" };
/// Wymagane SDK MCP.
pub const SDK: &str = "mcp>=2.3,<3";
/// Wzór nazwy telefonu z PHONEUSE (jak NAME w phone_mcp.py).
pub const WZOR_NAZWY_TELEFONU: &str = r"^[A-Za-z0-9][A-Za-z0-9_-]{0,63}$";
/// Limit czasu sprawdzenia SDK (sekundy).
pub const CZAS_SDK: f64 = 60.0;
/// Limit czasu Pythona Hermesa (sekundy).
pub const CZAS_HERMESA: f64 = 300.0;
/// Kod sprawdzający MCP SDK 2.x (import jak phone_mcp.load_sdk).
pub const KOD_SDK: &str = "import importlib.metadata as m, mcp.server.mcpserver; print(m.version('mcp'))";
/// Kod YAML profili Pythonem Hermesa: argv = katalog scripts/, <dane>, tryb, agenci.
pub const KOD_KONFIGU: &str = r##"
import json, sys
from pathlib import Path
skrypty, dane, tryb, agenci = sys.argv[1], Path(sys.argv[2]), sys.argv[3], sys.argv[4:]
sys.path.insert(0, skrypty)
if tryb == "czytaj":
    import fleetlib
    load, _ = fleetlib.rt_yaml()
    wynik = {}
    for agent in agenci:
        p = dane / "profiles" / agent / "config.yaml"
        cfg = load(p) if p.is_file() else None
        serwery = cfg.get("mcp_servers") if isinstance(cfg, dict) else None
        wpis = serwery.get("phone") if isinstance(serwery, dict) else None
        wynik[agent] = None if cfg is None else (wpis if isinstance(wpis, dict) else False)
    print(json.dumps(wynik, default=str))
else:
    import install_fleet
    a = install_fleet.parser().parse_args(["--dane", str(dane), "--bez-sekretow", "--ustawienia-profili", tryb])
    f = install_fleet.Flota(a, wypisz=lambda t: print(t.strip()))
    for agent in agenci:
        f.ustaw_klucze_profilu(agent, dane / "profiles" / agent / "config.yaml")
"##;
/// Wykonawca `task` (wykonawca kroków na telefonie): dostawca głównego modelu profilu, URL API i zmienna klucza.
pub const WYKONAWCA: [(&str, &str, &str); 1] = [(
    "commandcode",
    "https://api.commandcode.ai/provider/v1",
    "COMMANDCODE_API_KEY",
)];
/// Notatka spisu telefonów względem `<dane>`.
pub const NOTATKA_SPISU: [&str; 4] = ["jarvo", "knowledge", "fleet", "telefony.md"];
/// Początek bloku spisu w notatce.
pub const POCZATEK_SPISU: &str = "<!-- spis:start -->";
/// Koniec bloku spisu w notatce.
pub const KONIEC_SPISU: &str = "<!-- spis:koniec -->";
/// Limit czasu jednego polecenia adb (sekundy).
pub const CZAS_SPISU: f64 = 20.0;
/// Nazwy usług znanych kont.
pub const USLUGI: [(&str, &str); 10] = [
    ("com.google", "Google"),
    ("com.github.android", "GitHub"),
    ("com.reddit.account", "Reddit"),
    ("com.twitter.android.auth.login", "X"),
    ("com.facebook.auth.login", "Facebook"),
    ("www.instagram.com", "Instagram"),
    ("com.linkedin.android", "LinkedIn"),
    ("org.telegram.messenger", "Telegram"),
    ("com.whatsapp", "WhatsApp"),
    ("com.microsoft.workaccount", "Microsoft"),
];
/// Typy kont pomijane w spisie.
pub const POMIJANE_TYPY: [&str; 5] = [
    "com.google.android.apps.tachyon",
    "USIM Account",
    "com.android.localphone",
    "com.android.sim",
    "com.google.android.apps.meetings",
];
/// Nazwy kont pomijane w spisie.
pub const POMIJANE_NAZWY: [&str; 6] = ["Reddit for Android", "Meet", "USIM1", "USIM2", "SIM1", "SIM2"];
/// Linia telefonu, który nie odpowiadał w ostatnim spisie.
pub const NIE_ODPOWIADA: &str = "- nie odpowiada, dane z poprzedniego spisu";
/// Wzór konta w `dumpsys account`.
pub const WZOR_KONTA: &str = r"Account \{name=(.*?), type=([^}]*)\}";
/// Wzór subskrypcji SIM w `dumpsys isub`.
pub const WZOR_SUBSKRYPCJI: &str = r"^\s*(?:\{|\[SubscriptionInfoInternal:\s*)id=(\d+)\b";
/// Wzór gniazda subskrypcji SIM.
pub const WZOR_SLOTU: &str = r"\bsimSlotIndex=(-?\d+)";
/// Wzór nazwy operatora SIM.
pub const WZOR_NAZWY_SIM: &str = r"\bdisplayName=(.*?)\s+\w+=";
/// Stany SIM widoczne dla telefonu.
pub const WIDOCZNA: [&str; 2] = ["READY", "LOADED"];

static KONTO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_KONTA).unwrap());
static SUBSKRYPCJA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SUBSKRYPCJI).unwrap());
static SLOT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_SLOTU).unwrap());
static NAZWA_SIM_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAZWY_SIM).unwrap());

/// Błąd operacji wywołującej Pythona: rozpoznaje wyjątki łapane w module.
///
/// W obecnym rdzeniu nie ma osobnego wariantu `Rodzaj::Telefon`; błędy `BladTelefonu` mają wariant
/// `Rodzaj::Flota`, tak jak `BladFloty` tłumaczony na `BladTelefonu` w oryginale.
pub trait BladOperacji: From<Blad> {
    /// `str(e)`, gdy wyjątek jest `BladTelefonu` (`except BladTelefonu`).
    fn telefon(&self) -> Option<String>;
    /// `str(e)`, gdy wyjątek jest `(BladTelefonu, ValueError, IndexError)`.
    fn profil(&self) -> Option<String>;
    /// `str(e)`, gdy wyjątek jest `(OSError, BladTelefonu, ImportError)`.
    fn nie_sprawdze(&self) -> Option<String>;
}

impl BladOperacji for Blad {
    fn telefon(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota, ..
            } => Some(self.to_string()),
            _ => None,
        }
    }

    fn profil(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota | Rodzaj::ZlaWartosc | Rodzaj::Indeks,
                ..
            }
            | Blad::Json { .. } => Some(self.to_string()),
            _ => None,
        }
    }

    fn nie_sprawdze(&self) -> Option<String> {
        match self {
            Blad::System { .. } => Some(self.to_string()),
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota | Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
                ..
            } => Some(self.to_string()),
            _ => None,
        }
    }
}

/// Operacje zależne od środowiska i innych modułów Jarva (podmieniane w testach).
pub trait Operacje<E: BladOperacji> {
    /// Bieżące `os.environ` jako obiekt JSON.
    fn env_procesu(&mut self) -> Result<Value, E>;
    /// `przy_uzyciu.natywnie(u)`.
    fn natywnie(&mut self) -> Result<bool, E>;
    /// `android.adb(u)`.
    fn adb(&mut self) -> Result<Option<PathBuf>, E>;
    /// `flota.python_hermesa(u)[1]`, z `flota.BladFloty` zamienionym na `BladTelefonu`.
    fn python_hermesa(&mut self) -> Result<PathBuf, E>;
    /// `flota.katalog_kodu(u)`.
    fn katalog_kodu(&mut self) -> Result<PathBuf, E>;
    /// `flota._env(u, os.environ, python)` jako pary w kolejności słownika.
    fn env_floty(&mut self, python: &Path) -> Result<Vec<(String, String)>, E>;
    /// `stan.z_yaml(p, sekcja, klucz)`.
    fn z_yaml(&mut self, p: &Path, sekcja: &str, klucz: &str) -> Result<String, E>;
    /// `zrestartuj_brame(u)` z `jarvo.nadzorca` (podmieniany w testach).
    fn zrestartuj_brame(&mut self) -> Result<String, E>;
    /// `prace.karty_w_toku(baza)` z `hq/plugin/prace.py`.
    fn prace_karty_w_toku(&mut self, baza: &Path) -> Result<Vec<Value>, E>;
    /// `time.strftime(fmt)`.
    fn strftime(&mut self, fmt: &str) -> Result<String, E>;
    /// `time.time()`.
    fn czas_epoch(&mut self) -> Result<f64, E>;
    /// `print(tekst, file=sys.stderr if blad else sys.stdout)`.
    fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), E>;
    /// Publiczna funkcja `karty_w_toku(u)` modułu (podmieniana w testach).
    fn modul_karty_w_toku(&mut self) -> Result<Vec<Value>, E>;
    /// Publiczna funkcja `ustaw_w_profilach(u, klucze)` modułu (podmieniana w testach).
    fn modul_ustaw_w_profilach(&mut self, klucze: Value) -> Result<Vec<String>, E>;
    /// Publiczna funkcja `klucze_profili(u, agenci)` modułu (podmieniana w testach).
    fn modul_klucze_profili(&mut self, agenci: Option<Vec<String>>) -> Result<Value, E>;
    /// Publiczna funkcja `wpisy_w_profilach(u, agenci)` modułu (podmieniana w testach).
    fn modul_wpisy_w_profilach(&mut self, agenci: Option<Vec<String>>) -> Result<Value, E>;
    /// Publiczna funkcja `restart_bramy_gdy_wolno(u)` modułu (podmieniana w testach).
    fn modul_restart_bramy_gdy_wolno(&mut self) -> Result<(String, String), E>;
    /// Publiczna funkcja `restart_gdy_wolno(u, co)` modułu (podmieniana w testach).
    fn modul_restart_gdy_wolno(&mut self, co: &str) -> Result<i32, E>;
}

pub(crate) fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn mapa_get(v: &Value) -> Result<&Map<String, Value>, Blad> {
    jako_mapa(v, "get")
}

fn prawdziwe(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

pub(crate) fn sciezka_z_value(v: &Value) -> Result<PathBuf, Blad> {
    match v {
        Value::String(s) => Ok(system::pathlib(OsStr::new(s))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
        )),
    }
}

fn sciezka_ze_str(v: Option<&Value>) -> Result<PathBuf, Blad> {
    match v {
        Some(x) if prawdziwa(x) => Ok(system::pathlib(OsStr::new(&tekst_pythona(x)))),
        _ => Ok(system::pathlib(OsStr::new(""))),
    }
}

fn profil_biznesowy(profil: &str) -> bool {
    let Some(reszta) = profil.strip_prefix("jarvo-") else {
        return false;
    };
    let mut znaki = reszta.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !(pierwszy.is_ascii_lowercase() || pierwszy.is_ascii_digit()) {
        return false;
    }
    if reszta.chars().count() > 48 {
        return false;
    }
    znaki.all(|z| z.is_ascii_lowercase() || z.is_ascii_digit() || z == '-')
}

fn nazwa_telefonu(nazwa: &str) -> bool {
    let mut znaki = nazwa.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !pierwszy.is_ascii_alphanumeric() {
        return false;
    }
    if nazwa.chars().count() > 64 {
        return false;
    }
    znaki.all(|z| z.is_ascii_alphanumeric() || z == '_' || z == '-')
}

fn _wynik(nazwa: &str, stan: &str, opis: &str, rada: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
    mapa.insert("rada".to_owned(), Value::String(rada.to_owned()));
    Value::Object(mapa)
}

/// `<stan>/telefon.json`: {"wlaczony", "python", "serwer", "telefon", "dom", "kiedy", "profile"}.
pub fn stan_telefonu(u: &Uklad) -> Value {
    wczytaj_json(&zlacz(&u.stan, STAN))
}

fn przydzialy_map(st: &Value) -> Result<BTreeMap<String, String>, Blad> {
    let mapa = mapa_get(st)?;
    let Some(surowe) = mapa.get("profile") else {
        return Ok(BTreeMap::new());
    };
    let Value::Object(surowe) = surowe else {
        return Ok(BTreeMap::new());
    };
    let mut wynik = BTreeMap::new();
    for (p, t) in surowe {
        let Value::String(t) = t else {
            continue;
        };
        if profil_biznesowy(p) && nazwa_telefonu(t) {
            wynik.insert(p.clone(), t.clone());
        }
    }
    Ok(wynik)
}

/// Poprawne przydziały z telefon.json (zły wpis, np. ręczna edycja, nie daje serwera nikomu).
pub fn przydzialy(st: &Value) -> Result<Value, Blad> {
    let mapa = przydzialy_map(st)?;
    let mut wynik = Map::new();
    for (p, t) in mapa {
        wynik.insert(p, Value::String(t));
    }
    Ok(Value::Object(wynik))
}

/// Profile, które mogą mieć serwer phone: jarvo (wszystkie telefony) i agenci z przydziałem.
pub fn profile_z_telefonem(st: &Value) -> Result<Vec<String>, Blad> {
    let mut wynik: Vec<String> = PROFILE.iter().map(|p| (*p).to_owned()).collect();
    wynik.extend(przydzialy_map(st)?.into_keys());
    Ok(wynik)
}

/// Zapis `<stan>/telefon.json` atomowo, z posortowanymi kluczami i wcięciem 2.
pub fn zapisz_stan(u: &Uklad, dane: &Value) -> Result<(), Blad> {
    let tekst = format!("{}\n", dumps(dane, false, true, Some(2)));
    przenosne::zapisz_atomowo(&zlacz(&u.stan, STAN), tekst.as_bytes(), None, 20)
}

/// Venv, który zakłada PHONEUSE tools/mcp_setup.py: ~/.phoneuse/mcp-venv.
pub fn python_domyslny() -> Result<PathBuf, Blad> {
    let dom = system::dom()?;
    let venv = zlacz(&zlacz(&dom, ".phoneuse"), "mcp-venv");
    let program = if WINDOWS { "Scripts/python.exe" } else { "bin/python" };
    Ok(zlacz(&venv, program))
}

/// Katalog domowy, w którym PHONEUSE ma `~/.phoneuse/`: zapisany przy `on`, a bez niego katalog domowy procesu,
/// chyba że to dom profilu pod <dane> (proces floty): wtedy None.
pub fn dom_wlasciciela(u: &Uklad, st: &Value) -> Result<Option<String>, Blad> {
    let mapa = mapa_get(st)?;
    if let Some(dom) = mapa.get("dom")
        && prawdziwa(dom)
    {
        return Ok(Some(tekst_pythona(dom)));
    }
    let dom = system::absolute(system::dom()?.as_os_str()).map_err(Blad::bez_sciezki)?;
    let dane = system::absolute(u.dane.as_os_str()).map_err(Blad::bez_sciezki)?;
    let dom_n = system::normcase(dom.as_os_str());
    let dane_n = system::normcase(dane.as_os_str());
    if wzgledna(Path::new(dom_n.as_os_str()), Path::new(dane_n.as_os_str())).is_ok() {
        return Ok(None);
    }
    Ok(Some(tekst_sciezki(&dom)))
}

/// adb serwera telefonu: ten sam co `jarvo android` (platform-tools Jarva), albo None.
pub fn adb_floty<E: BladOperacji>(op: &mut impl Operacje<E>) -> Result<Option<PathBuf>, E> {
    op.adb()
}

/// PHONEUSE_TASK_URL, _MODEL i _KEY dla `task` z modelu profilu; dostawca spoza WYKONAWCA albo brak modelu: {}.
pub fn wykonawca_env<E: BladOperacji>(op: &mut impl Operacje<E>, u: &Uklad, agent: &str) -> Result<Value, E> {
    let cfg = config_profilu(u, agent);
    let dostawca = op.z_yaml(&cfg, "model", "provider")?;
    let model = op.z_yaml(&cfg, "model", "default")?;
    let Some((_, url, klucz)) = WYKONAWCA.iter().find(|(nazwa, _, _)| *nazwa == dostawca) else {
        return Ok(Value::Object(Map::new()));
    };
    if model.is_empty() {
        return Ok(Value::Object(Map::new()));
    }
    let mut mapa = Map::new();
    mapa.insert("PHONEUSE_TASK_URL".to_owned(), Value::String((*url).to_owned()));
    mapa.insert("PHONEUSE_TASK_MODEL".to_owned(), Value::String(model));
    mapa.insert("PHONEUSE_TASK_KEY".to_owned(), Value::String(format!("${{{klucz}}}")));
    Ok(Value::Object(mapa))
}

/// Wpis `mcp_servers.phone` profilu (jeden wzór dla `jarvo telefon on` i flota.ustawienia_profili).
pub fn wpis_serwera(
    st: &Value,
    adb: Option<&str>,
    dom: Option<&str>,
    tylko: Option<&str>,
    wykonawca: Option<&Value>,
) -> Result<Value, Blad> {
    let mapa = match st {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not subscriptable", typ_pythona(inne)),
            ));
        }
    };
    let python = mapa
        .get("python")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "python"))?;
    let serwer = mapa
        .get("serwer")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "serwer"))?;
    let mut wpis = Map::new();
    wpis.insert("command".to_owned(), Value::String(tekst_pythona(python)));
    wpis.insert(
        "args".to_owned(),
        Value::Array(vec![Value::String(tekst_pythona(serwer))]),
    );
    wpis.insert("trust".to_owned(), Value::String("full".to_owned()));
    wpis.insert("timeout".to_owned(), Value::Number(360.into()));
    wpis.insert("connect_timeout".to_owned(), Value::Number(60.into()));
    wpis.insert("lazy".to_owned(), Value::Bool(true));
    wpis.insert("idle_timeout_seconds".to_owned(), Value::Number(900.into()));
    let mut tools = Map::new();
    tools.insert("resources".to_owned(), Value::Bool(false));
    tools.insert("prompts".to_owned(), Value::Bool(false));
    wpis.insert("tools".to_owned(), Value::Object(tools));
    let mut env = Map::new();
    if let Some(adb) = adb.filter(|s| !s.is_empty()) {
        env.insert("ADB".to_owned(), Value::String(adb.to_owned()));
    }
    if let Some(tylko) = tylko.filter(|s| !s.is_empty()) {
        env.insert("PHONEUSE_PHONE".to_owned(), Value::String(tylko.to_owned()));
        env.insert("PHONEUSE_ONLY".to_owned(), Value::String(tylko.to_owned()));
    } else if let Some(telefon) = mapa.get("telefon")
        && prawdziwa(telefon)
    {
        env.insert("PHONEUSE_PHONE".to_owned(), Value::String(tekst_pythona(telefon)));
    }
    if let Some(dom) = dom.filter(|s| !s.is_empty()) {
        env.insert(DOM.to_owned(), Value::String(dom.to_owned()));
    }
    if let Some(wykonawca) = wykonawca {
        match wykonawca {
            Value::Object(mapa_w) => {
                for (k, v) in mapa_w {
                    env.insert(k.clone(), v.clone());
                }
            }
            inne if prawdziwa(inne) => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
            _ => {}
        }
    }
    if !env.is_empty() {
        wpis.insert("env".to_owned(), Value::Object(env));
    }
    Ok(Value::Object(wpis))
}

/// {agent: {"mcp_servers.phone": wpis}} dla install_fleet.py --ustawienia-profili, gdy telefon jest włączony.
pub fn klucze_profili<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    agenci: Option<&[String]>,
) -> Result<Value, E> {
    let st = stan_telefonu(u);
    let mapa = mapa_get(&st)?;
    if !prawdziwe(mapa.get("wlaczony")) || !prawdziwe(mapa.get("python")) || !prawdziwe(mapa.get("serwer")) {
        return Ok(Value::Object(Map::new()));
    }
    let adb = adb_floty(op)?;
    let adb_tekst = adb.as_ref().map(|p| tekst_sciezki(p));
    let dom = dom_wlasciciela(u, &st)?;
    let mut wynik = Map::new();
    for a in PROFILE {
        if agenci.is_none_or(|lista| lista.iter().any(|x| x == a)) {
            let wyk = wykonawca_env(op, u, a)?;
            let wpis = wpis_serwera(&st, adb_tekst.as_deref(), dom.as_deref(), None, Some(&wyk))?;
            let mut klucz = Map::new();
            klucz.insert(KLUCZ.to_owned(), wpis);
            wynik.insert(a.to_owned(), Value::Object(klucz));
        }
    }
    for (agent, tel) in przydzialy_map(&st)? {
        if agenci.is_none_or(|lista| lista.contains(&agent)) {
            let wyk = wykonawca_env(op, u, &agent)?;
            let wpis = wpis_serwera(&st, adb_tekst.as_deref(), dom.as_deref(), Some(&tel), Some(&wyk))?;
            let mut klucz = Map::new();
            klucz.insert(KLUCZ.to_owned(), wpis);
            wynik.insert(agent, Value::Object(klucz));
        }
    }
    Ok(Value::Object(wynik))
}

fn lista_repr(argv: &[String]) -> String {
    let elementy: Vec<String> = argv.iter().map(|a| system::repr_napisu(a)).collect();
    format!("[{}]", elementy.join(", "))
}

fn uruchom_proces<E: BladOperacji>(
    argv: &[String],
    cwd: Option<&Path>,
    env: Option<&[(String, String)]>,
    limit: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<io::Result<Option<Output>>, E> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    if let Some(env) = env {
        cmd.env_clear();
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    }
    cmd.stdin(Stdio::null());
    let mut sprawdz = || sprawdz_przerwanie(przerwanie).map_err(E::from);
    proces::wynik(&mut cmd, limit, false, None, &mut sprawdz, &mut proces::spij::<E>)
}

/// (wersja mcp, błąd): import MCP SDK 2.x tym Pythonem (-I: bez zmiennych i katalogu bieżącego).
pub fn wersja_sdk(
    python: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(Option<String>, String), Blad> {
    let argv = vec![
        tekst_sciezki(python),
        "-I".to_owned(),
        "-c".to_owned(),
        KOD_SDK.to_owned(),
    ];
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.stdin(Stdio::null());
    let mut sprawdz = || sprawdz_przerwanie(przerwanie);
    let wynik = proces::wynik(
        &mut cmd,
        limit_czasu(CZAS_SDK),
        false,
        None,
        &mut sprawdz,
        &mut proces::spij::<Blad>,
    )?;
    let w = match wynik {
        Ok(Some(w)) => w,
        Ok(None) => {
            let e = format!(
                "Command '{}' timed out after {} seconds",
                lista_repr(&argv),
                repr_float(CZAS_SDK)
            );
            return Ok((None, format!("{} się nie uruchamia ({e})", tekst_sciezki(python))));
        }
        Err(e) => {
            let e = Blad::systemu(e, python).to_string();
            return Ok((None, format!("{} się nie uruchamia ({e})", tekst_sciezki(python))));
        }
    };
    let kod = proces::kod(w.status);
    let stdout = proces::tekst(&w.stdout);
    let stderr = proces::tekst(&w.stderr);
    let przyciety = system::py_strip(&stdout);
    let wersja = if przyciety.is_empty() {
        String::new()
    } else {
        let linie = podziel_linie(przyciety);
        system::py_strip(linie.last().copied().unwrap_or("")).to_owned()
    };
    if kod != 0 || wersja.is_empty() {
        let err_przyciety = system::py_strip(&stderr);
        let err_linie = podziel_linie(err_przyciety);
        let ogon = err_linie.last().copied().unwrap_or("brak wyjścia");
        let ogon: String = ogon.chars().take(200).collect();
        return Ok((None, format!("ten Python nie importuje MCP SDK 2.x ({ogon})")));
    }
    let glowna = wersja.split('.').next().unwrap_or("");
    if glowna != "2" {
        return Ok((
            None,
            format!("ten Python ma mcp {wersja}, a phone_mcp.py potrzebuje {SDK}"),
        ));
    }
    Ok((Some(wersja), String::new()))
}

/// Błąd z radą albo None, gdy serwer jest, a Python ma MCP SDK 2.x.
pub fn sprawdz_pliki(
    python: &Path,
    serwer: &Path,
    phoneuse: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, Blad> {
    let katalog = match phoneuse {
        Some(p) => system::pathlib(p.as_os_str()),
        None => rodzic_pathlib(&rodzic_pathlib(serwer)),
    };
    let rada = format!(
        "Załóż venv z SDK: python3 {} (albo podaj --python z {SDK}).",
        tekst_sciezki(&zlacz(&zlacz(&katalog, "tools"), "mcp_setup.py"))
    );
    if !serwer.is_file() {
        return Ok(Some(format!(
            "Nie ma serwera MCP PHONEUSE: {}. Podaj katalog repo PHONEUSE w --phoneuse.",
            tekst_sciezki(serwer)
        )));
    }
    if !python.is_file() {
        return Ok(Some(format!(
            "Nie ma Pythona serwera: {}. {rada}",
            tekst_sciezki(python)
        )));
    }
    let (_, blad) = wersja_sdk(python, przerwanie)?;
    Ok(if blad.is_empty() {
        None
    } else {
        Some(format!("{blad}. {rada}"))
    })
}

/// `flota.python_hermesa(u)[1]` (w Pythonie `_python_hermesa`).
pub fn python_hermesa<E: BladOperacji>(op: &mut impl Operacje<E>) -> Result<PathBuf, E> {
    op.python_hermesa()
}

/// KOD_KONFIGU Pythonem Hermesa ze scripts/ aktywnej wersji Jarva; wyjście albo BladTelefonu.
pub fn konfig_hermesem<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    tryb: &str,
    agenci: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, E> {
    let python = python_hermesa(op)?;
    let skrypty = zlacz(&op.katalog_kodu()?, "scripts");
    let mut argv = vec![
        tekst_sciezki(&python),
        "-c".to_owned(),
        KOD_KONFIGU.to_owned(),
        tekst_sciezki(&skrypty),
        tekst_sciezki(&u.dane),
        tryb.to_owned(),
    ];
    argv.extend(agenci.iter().cloned());
    let env = op.env_floty(&python)?;
    let wynik = uruchom_proces::<E>(&argv, Some(&u.dane), Some(&env), limit_czasu(CZAS_HERMESA), przerwanie)?;
    let w = match wynik {
        Ok(Some(w)) => w,
        Ok(None) => {
            let e = format!(
                "Command '{}' timed out after {} seconds",
                lista_repr(&argv),
                repr_float(CZAS_HERMESA)
            );
            return Err(Blad::komunikat(
                Rodzaj::Flota,
                format!("Python Hermesa ({}): {e}", tekst_sciezki(&python)),
            )
            .into());
        }
        Err(e) => {
            let gdzie: &Path = if !u.dane.is_dir() { &u.dane } else { &python };
            let e = Blad::systemu(e, gdzie).to_string();
            return Err(Blad::komunikat(
                Rodzaj::Flota,
                format!("Python Hermesa ({}): {e}", tekst_sciezki(&python)),
            )
            .into());
        }
    };
    let kod = proces::kod(w.status);
    let stdout = proces::tekst(&w.stdout);
    let stderr = proces::tekst(&w.stderr);
    if kod != 0 {
        let polaczone = format!("{stdout}{stderr}");
        let linie = podziel_linie(&polaczone);
        let start = linie.len().saturating_sub(3);
        let ogon = linie[start..]
            .iter()
            .filter(|x| !system::py_strip(x).is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" / ");
        return Err(Blad::komunikat(Rodzaj::Flota, format!("config profili: kod {kod}: {ogon}")).into());
    }
    Ok(stdout)
}

/// `<dane>/profiles/<agent>/config.yaml`.
pub fn config_profilu(u: &Uklad, agent: &str) -> PathBuf {
    zlacz_wiele(&u.dane, &["profiles", agent, "config.yaml"])
}

/// Zainstalowane profile, które mogą mieć serwer phone (jarvo i agenci z przydziałem).
pub fn zainstalowane(u: &Uklad) -> Result<Vec<String>, Blad> {
    let st = stan_telefonu(u);
    Ok(profile_z_telefonem(&st)?
        .into_iter()
        .filter(|a| config_profilu(u, a).is_file())
        .collect())
}

fn blad_json(dokument: &str, e: serde_json::Error) -> Blad {
    let mut pozycja = 0;
    let mut biezaca = 1;
    for (i, z) in dokument.chars().enumerate() {
        if biezaca == e.line() {
            pozycja = i + e.column().saturating_sub(1);
            break;
        }
        if z == '\n' {
            biezaca += 1;
        }
        pozycja = i + 1;
    }
    let pelny = e.to_string();
    let kod = pelny.split(" at line ").next().unwrap_or(&pelny);
    let komunikat = match kod {
        "expected value" | "expected ident" | "invalid number" | "number out of range" => "Expecting value",
        "key must be a string" | "expected `\"`" => "Expecting property name enclosed in double quotes",
        "expected `:`" => "Expecting ':' delimiter",
        "expected `,` or `}`" | "expected `,` or `]`" => "Expecting ',' delimiter",
        "trailing characters" => "Extra data",
        "trailing comma" => "Illegal trailing comma before end of object",
        "invalid escape" => "Invalid \\escape",
        "control character (\\u0000-\\u001F) found while parsing a string" => "Invalid control character at",
        "EOF while parsing a string" => "Unterminated string starting at",
        "EOF while parsing a value" | "EOF while parsing a list" => "Expecting value",
        _ => kod,
    };
    Blad::Json {
        komunikat: komunikat.to_owned(),
        dokument: dokument.to_owned(),
        pozycja,
    }
}

/// {agent: wpis phone (dict), False = profil bez wpisu, None = brak profilu}.
pub fn wpisy_w_profilach<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    agenci: Option<Vec<String>>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let agenci = match agenci {
        Some(a) => a,
        None => profile_z_telefonem(&stan_telefonu(u))?,
    };
    let wyjscie = konfig_hermesem(op, u, "czytaj", &agenci, przerwanie)?;
    let przyciete = system::py_strip(&wyjscie);
    let linie = podziel_linie(przyciete);
    let ostatnia = linie
        .last()
        .copied()
        .ok_or_else(|| Blad::komunikat(Rodzaj::Indeks, "list index out of range"))?;
    let wynik: Value = serde_json::from_str(ostatnia).map_err(|e| blad_json(ostatnia, e))?;
    let mapa = jako_mapa(&wynik, "get")?;
    let mut out = Map::new();
    for a in agenci {
        out.insert(a.clone(), mapa.get(&a).cloned().unwrap_or(Value::Null));
    }
    Ok(Value::Object(out))
}

fn utworz_plik_tymczasowy(katalog: &Path) -> Result<(File, PathBuf), Blad> {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let katalog = system::pathlib(katalog.as_os_str());
    for _ in 0..1000 {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let nazwa = format!(".telefon-klucze.{:08x}{:08x}.json", std::process::id(), numer);
        let sciezka = zlacz(&katalog, &nazwa);
        let mut opcje = OpenOptions::new();
        opcje.read(true).write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&sciezka) {
            Ok(plik) => return Ok((plik, sciezka)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &sciezka)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "[Errno 17] No usable temporary file name found",
    ))
}

/// Klucze w config.yaml zainstalowanych profili kodem install_fleet.ustaw_klucze_profilu; zwraca zmienione profile.
pub fn ustaw_w_profilach<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    klucze: &Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<String>, E> {
    let mapa_kluczy = match klucze {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    };
    let agenci: Vec<String> = mapa_kluczy
        .keys()
        .filter(|a| config_profilu(u, a).is_file())
        .cloned()
        .collect();
    if agenci.is_empty() {
        return Ok(Vec::new());
    }
    let mut przed: Vec<(String, Vec<u8>)> = Vec::with_capacity(agenci.len());
    for a in &agenci {
        let dane = przenosne::czytaj(&config_profilu(u, a), 10)?;
        przed.push((a.clone(), dane));
    }
    fs::create_dir_all(&u.stan).map_err(|e| Blad::systemu(e, &u.stan))?;
    let (mut plik, nazwa) = utworz_plik_tymczasowy(&u.stan)?;
    let wynik_wew = (|| -> Result<(), E> {
        let mut profile = Map::new();
        for a in &agenci {
            let wartosc = mapa_kluczy.get(a).cloned().unwrap_or(Value::Null);
            profile.insert(a.clone(), wartosc);
        }
        let mut dane = Map::new();
        dane.insert("wersja".to_owned(), Value::Number(1.into()));
        dane.insert("wszystkie".to_owned(), Value::Object(Map::new()));
        dane.insert("profile".to_owned(), Value::Object(profile));
        let tekst = dumps(&Value::Object(dane), false, false, None);
        plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, &nazwa))?;
        drop(plik);
        konfig_hermesem(op, u, &tekst_sciezki(&nazwa), &agenci, przerwanie)?;
        Ok(())
    })();
    let usuniecie = match fs::remove_file(&nazwa) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, &nazwa)),
    };
    if let Err(e) = usuniecie {
        return Err(e.into());
    }
    wynik_wew?;
    let mut zmienione = Vec::new();
    for (a, dawne) in przed {
        let teraz = przenosne::czytaj(&config_profilu(u, &a), 10)?;
        if teraz != dawne {
            zmienione.push(a);
        }
    }
    Ok(zmienione)
}

/// Karty `running` wszystkich tablic: `<dane>/kanban.db` (default) i `<dane>/kanban/boards/<tablica>/kanban.db`.
pub fn karty_w_toku<E: BladOperacji>(op: &mut impl Operacje<E>, u: &Uklad) -> Result<Value, E> {
    let dane = system::pathlib(u.dane.as_os_str());
    let mut bazy = vec![zlacz(&dane, "kanban.db")];
    let boards = zlacz(&zlacz(&dane, "kanban"), "boards");
    let mut z_tablic = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&boards) {
        for wpis in wpisy.flatten() {
            let katalog = wpis.path();
            if katalog.is_dir() && katalog.join("kanban.db").exists() {
                z_tablic.push(system::pathlib(katalog.join("kanban.db").as_os_str()));
            }
        }
    }
    z_tablic.sort_by_key(|p| system::normcase(p.as_os_str()));
    bazy.extend(z_tablic);
    let mut wynik = Vec::new();
    for baza in bazy {
        wynik.extend(op.prace_karty_w_toku(&baza)?);
    }
    Ok(Value::Array(wynik))
}

fn opis_kart(karty: &[Value]) -> Result<String, Blad> {
    let mut czesci = Vec::new();
    for k in karty.iter().take(3) {
        let tytul = pole(k, "tytul")?;
        let wykonawca = pole(k, "wykonawca")?;
        let wykonawca = if prawdziwa(wykonawca) {
            tekst_pythona(wykonawca)
        } else {
            "?".to_owned()
        };
        czesci.push(format!("„{}” ({wykonawca})", tekst_pythona(tytul)));
    }
    Ok(czesci.join(", "))
}

fn opis_pracy(praca: &Value) -> Result<Vec<String>, Blad> {
    let mapa = match praca {
        Value::Object(mapa) => mapa,
        _ => return Ok(Vec::new()),
    };
    let Some(opis) = mapa.get("opis") else {
        return Ok(Vec::new());
    };
    if !prawdziwa(opis) {
        return Ok(Vec::new());
    }
    match opis {
        Value::Array(lista) => Ok(lista
            .iter()
            .map(tekst_pythona)
            .filter(|x| !x.starts_with("s:"))
            .collect()),
        Value::Object(mapa) => Ok(mapa.keys().filter(|x| !x.starts_with("s:")).cloned().collect()),
        Value::String(s) => Ok(s
            .chars()
            .map(|z| z.to_string())
            .filter(|x| !x.starts_with("s:"))
            .collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Restart bramy przez nadzorcę, ale tylko bez kart w toku i bez pracy agentów: (wynik, szczegół).
pub fn restart_bramy_gdy_wolno<E: BladOperacji>(op: &mut impl Operacje<E>, u: &Uklad) -> Result<(String, String), E> {
    let karty = match op.modul_karty_w_toku() {
        Ok(k) => k,
        Err(e) => {
            return match e.nie_sprawdze() {
                Some(msg) => Ok(("nie_sprawdze".to_owned(), msg)),
                None => Err(e),
            };
        }
    };
    if !karty.is_empty() {
        let opis = opis_kart(&karty)?;
        return Ok(("karty".to_owned(), format!("{} kart(y) kanbana ({opis})", karty.len())));
    }
    let praca = wczytaj_json(&zlacz_wiele(&u.dane, &["jarvo", "state", "praca.json"]));
    let trwa = opis_pracy(&praca)?;
    if !trwa.is_empty() {
        let at = {
            let mapa = mapa_get(&praca)?;
            match mapa.get("at") {
                Some(v) if prawdziwa(v) => float_json(v)?,
                _ => 0.0,
            }
        };
        let teraz = op.czas_epoch()?;
        if teraz - at < 120.0 {
            let opis: String = trwa.join(", ").chars().take(200).collect();
            return Ok(("praca".to_owned(), opis));
        }
    }
    let wynik = op.zrestartuj_brame()?;
    if matches!(wynik.as_str(), "zrestartowana" | "nie_dziala" | "bez_nadzorcy") {
        return Ok((wynik, String::new()));
    }
    let reszta: String = wynik.chars().skip(5).collect();
    Ok(("blad".to_owned(), system::py_strip(&reszta).to_owned()))
}

/// `restart_bramy_gdy_wolno` z komunikatem w terminalu; 1 tylko wtedy, gdy restart się nie udał.
pub fn restart_gdy_wolno<E: BladOperacji>(op: &mut impl Operacje<E>, _u: &Uklad, co: &str) -> Result<i32, E> {
    let (wynik, opis) = op.modul_restart_bramy_gdy_wolno()?;
    match wynik.as_str() {
        "nie_sprawdze" => op.wypisz(
            &format!(
                "Nie sprawdzę kart kanbana w toku ({opis}), więc nie restartuję bramy. {co} zadziała po następnym \
                 restarcie bramy albo po jarvo update; restart teraz: jarvo serwis --restart brama."
            ),
            false,
        )?,
        "karty" => op.wypisz(
            &format!(
                "Brama Jarva bez restartu: w toku {opis}, restart przerwałby ich pracę. {co} zadziała po następnym \
                 restarcie bramy albo po jarvo update. Gdy karty się skończą: jarvo serwis --restart brama."
            ),
            false,
        )?,
        "praca" => op.wypisz(
            &format!(
                "Brama Jarva bez restartu: trwa praca ({opis}), restart by ją przerwał. {co} zadziała po następnym \
                 restarcie bramy albo po jarvo update; gdy agenci skończą: jarvo serwis --restart brama."
            ),
            false,
        )?,
        "zrestartowana" => op.wypisz(
            &format!("Brama Jarva zrestartowana przez nadzorcę: {co} działa."),
            false,
        )?,
        "nie_dziala" => op.wypisz(
            &format!("Brama Jarva nie działa: {co} zadziała przy jej starcie (jarvo up)."),
            false,
        )?,
        "bez_nadzorcy" => op.wypisz(
            &format!(
                "Brama Jarva działa bez nadzorcy: {co} zadziała po jej restarcie (jarvo serwis --restart brama albo \
                 zatrzymaj i uruchom ją od nowa)."
            ),
            false,
        )?,
        _ => {
            op.wypisz(
                &format!("Bramy Jarva nie udało się zrestartować ({opis}): zrób to sam, jarvo serwis --restart brama."),
                true,
            )?;
            return Ok(1);
        }
    }
    Ok(0)
}

/// Kod 1 z komunikatem, gdy polecenie wywołał proces Jarva (agent, rutyna, karta kanbana), a nie właściciel.
pub fn odmowa_floty<E: BladOperacji>(op: &mut impl Operacje<E>, u: &Uklad, co: &str) -> Result<Option<i32>, E> {
    let env = op.env_procesu()?;
    let znak = crate::srodowisko::proces_floty(&env, &u.dane)?;
    let Some(znak) = znak else {
        return Ok(None);
    };
    op.wypisz(
        &format!(
            "{co} tylko właściciel, w swoim terminalu. To polecenie wywołał proces Jarva ({znak}): odmowa. Poproś \
             właściciela o to polecenie."
        ),
        true,
    )?;
    Ok(Some(1))
}

/// Komunikat o braku instalacji natywnej; kod 1.
pub fn bez_instalacji<E: BladOperacji>(op: &mut impl Operacje<E>, u: &Uklad) -> Result<i32, E> {
    op.wypisz(
        &format!(
            "Jarvo nie jest zainstalowane natywnie w {}: telefon przez PHONEUSE działa w instalacji natywnej.",
            tekst_sciezki(&u.root)
        ),
        true,
    )?;
    Ok(1)
}

/// Argumenty `polecenie_on`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentyOn {
    /// `--telefon` (None: domyślny telefon serwera).
    pub telefon: Option<String>,
    /// `--phoneuse` (katalog repo PHONEUSE).
    pub phoneuse: PathBuf,
    /// `--python` (None: venv z python_domyslny).
    pub python: Option<PathBuf>,
}

fn rozwin_absolute(p: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    let p = system::rozwin_dom(p.as_os_str())?;
    system::absolute(p.as_os_str())
        .map(|p| system::pathlib(p.as_os_str()))
        .map_err(Blad::bez_sciezki)
}

/// `jarvo telefon on`: sprawdza PHONEUSE i SDK, zapisuje stan, ustawia wpisy i restartuje bramę.
pub fn polecenie_on<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    a: &ArgumentyOn,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    if !op.natywnie()? {
        return bez_instalacji(op, u);
    }
    if let Some(kod) = odmowa_floty(op, u, "Telefon dla floty włącza")? {
        return Ok(kod);
    }
    if let Some(telefon) = &a.telefon
        && !nazwa_telefonu(telefon)
    {
        op.wypisz(
            &format!(
                "--telefon {}: nazwa telefonu z PHONEUSE (litery, cyfry, - i _; lista: list_phones).",
                system::repr_napisu(telefon)
            ),
            true,
        )?;
        return Ok(2);
    }
    let phoneuse = rozwin_absolute(&a.phoneuse)?;
    let serwer = zlacz(&zlacz(&phoneuse, "tools"), "phone_mcp.py");
    let python = match &a.python {
        Some(p) => rozwin_absolute(p)?,
        None => python_domyslny()?,
    };
    if let Some(blad) = sprawdz_pliki(&python, &serwer, Some(&phoneuse), przerwanie)? {
        op.wypisz(&format!("BŁĄD: {blad}"), true)?;
        return Ok(1);
    }
    let mut st = Map::new();
    st.insert("wlaczony".to_owned(), Value::Bool(true));
    st.insert("python".to_owned(), Value::String(tekst_sciezki(&python)));
    st.insert("serwer".to_owned(), Value::String(tekst_sciezki(&serwer)));
    st.insert(
        "telefon".to_owned(),
        a.telefon.clone().map(Value::String).unwrap_or(Value::Null),
    );
    st.insert(
        "dom".to_owned(),
        dom_wlasciciela(u, &Value::Object(Map::new()))?
            .map(Value::String)
            .unwrap_or(Value::Null),
    );
    st.insert("kiedy".to_owned(), Value::String(op.strftime("%Y-%m-%dT%H:%M:%S")?));
    let poprzedni = stan_telefonu(u);
    if !przydzialy_map(&poprzedni)?.is_empty()
        && let Some(profile) = poprzedni.get("profile")
    {
        st.insert("profile".to_owned(), profile.clone());
    }
    let st_value = Value::Object(st);
    zapisz_stan(u, &st_value)?;
    op.wypisz(
        &format!(
            "Telefon dla floty włączony: serwer MCP {} ({}).",
            tekst_sciezki(&serwer),
            tekst_sciezki(&python)
        ),
        false,
    )?;
    let zmienione = match (|| -> Result<Vec<String>, E> {
        let klucze = op.modul_klucze_profili(None)?;
        op.modul_ustaw_w_profilach(klucze)
    })() {
        Ok(z) => z,
        Err(e) => {
            if let Some(msg) = e.telefon() {
                op.wypisz(
                    &format!(
                        "BŁĄD: stan zapisany, ale profili nie zmieniłem: {msg}. Wpis dopisze następne jarvo update \
                         albo jarvo telefon on jeszcze raz."
                    ),
                    true,
                )?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    if zainstalowane(u)?.is_empty() {
        op.wypisz(
            "Profil jarvo (ani agent z przydziałem) nie jest jeszcze zainstalowany: wpis dopisze instalacja floty.",
            false,
        )?;
        return Ok(0);
    }
    if zmienione.is_empty() {
        op.wypisz("Profile miały już ten wpis: bez restartu bramy.", false)?;
        return Ok(0);
    }
    let przydz = przydzialy_map(&st_value)?;
    let opis: Vec<String> = zmienione
        .iter()
        .map(|ag| match przydz.get(ag) {
            Some(tel) => format!("{ag} (tylko telefon {tel})"),
            None => format!("{ag} (wszystkie telefony)"),
        })
        .collect();
    op.wypisz(
        &format!("Wpis mcp_servers.{SERWER} w profilach: {}.", opis.join(", ")),
        false,
    )?;
    op.modul_restart_gdy_wolno("telefon w profilach")
}

/// `jarvo telefon off`: wlaczony=false w stanie i enabled: false w profilach.
pub fn polecenie_off<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let _ = przerwanie;
    if !op.natywnie()? {
        return bez_instalacji(op, u);
    }
    if let Some(kod) = odmowa_floty(op, u, "Telefon dla floty wyłącza")? {
        return Ok(kod);
    }
    let st = stan_telefonu(u);
    let mut mapa = match st {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    mapa.insert("wlaczony".to_owned(), Value::Bool(false));
    mapa.insert("kiedy".to_owned(), Value::String(op.strftime("%Y-%m-%dT%H:%M:%S")?));
    zapisz_stan(u, &Value::Object(mapa))?;
    op.wypisz(
        "Telefon dla floty wyłączony: następna instalacja floty nie dopisze serwera phone. Włączenie: jarvo telefon \
         on --phoneuse KATALOG.",
        false,
    )?;
    if zainstalowane(u)?.is_empty() {
        return Ok(0);
    }
    let wynik = (|| -> Result<Vec<String>, E> {
        let wpisy = op.modul_wpisy_w_profilach(None)?;
        let mapa_wpisow = mapa_get(&wpisy)?;
        let mut klucze = Map::new();
        for (ag, w) in mapa_wpisow {
            if matches!(w, Value::Object(_)) {
                let mut inner = Map::new();
                inner.insert(format!("{KLUCZ}.enabled"), Value::Bool(false));
                klucze.insert(ag.clone(), Value::Object(inner));
            }
        }
        op.modul_ustaw_w_profilach(Value::Object(klucze))
    })();
    let zmienione = match wynik {
        Ok(z) => z,
        Err(e) => {
            if let Some(msg) = e.telefon() {
                op.wypisz(
                    &format!(
                        "BŁĄD: profili nie zmieniłem: {msg}. Serwer phone zniknie z nich przy następnym jarvo \
                         update."
                    ),
                    true,
                )?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    if zmienione.is_empty() {
        return Ok(0);
    }
    op.wypisz(
        &format!(
            "mcp_servers.{SERWER}.enabled: false w profilach: {}.",
            zmienione.join(", ")
        ),
        false,
    )?;
    op.modul_restart_gdy_wolno("wyłączenie telefonu")
}

fn zly_profil<E: BladOperacji>(op: &mut impl Operacje<E>, profil: &str) -> Result<bool, E> {
    if profil_biznesowy(profil) {
        return Ok(false);
    }
    op.wypisz(
        &format!(
            "{}: przydział dostaje agent biznesowy floty (jarvo-<nazwa>, np. jarvo-sklep); Jarvo ma wszystkie \
             telefony bez przydziału.",
            system::repr_napisu(profil)
        ),
        true,
    )?;
    Ok(true)
}

/// Argumenty `polecenie_przydziel`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentyPrzydziel {
    pub profil: String,
    pub telefon: String,
}

/// Jeden telefon dla agenta biznesowego: serwer phone z PHONEUSE_ONLY tylko w jego profilu.
pub fn polecenie_przydziel<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    a: &ArgumentyPrzydziel,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    if !op.natywnie()? {
        return bez_instalacji(op, u);
    }
    if let Some(kod) = odmowa_floty(op, u, "Telefon agentowi przydziela")? {
        return Ok(kod);
    }
    if zly_profil(op, &a.profil)? {
        return Ok(2);
    }
    if !nazwa_telefonu(&a.telefon) {
        op.wypisz(
            &format!(
                "{}: nazwa telefonu z PHONEUSE (litery, cyfry, - i _; lista: list_phones).",
                system::repr_napisu(&a.telefon)
            ),
            true,
        )?;
        return Ok(2);
    }
    let st = stan_telefonu(u);
    let mut mapa = match st {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    let mut profile = Map::new();
    for (ag, tel) in przydzialy_map(&Value::Object(mapa.clone()))? {
        profile.insert(ag, Value::String(tel));
    }
    profile.insert(a.profil.clone(), Value::String(a.telefon.clone()));
    mapa.insert("profile".to_owned(), Value::Object(profile));
    let st_value = Value::Object(mapa);
    zapisz_stan(u, &st_value)?;
    op.wypisz(
        &format!(
            "{}: przydzielony telefon {} (serwer phone tylko z tym telefonem, PHONEUSE_ONLY).",
            a.profil, a.telefon
        ),
        false,
    )?;
    if !prawdziwe(mapa_get(&st_value)?.get("wlaczony")) {
        op.wypisz(
            "Telefon dla floty nie jest włączony: wpis w profilu dopisze jarvo telefon on --phoneuse KATALOG.",
            false,
        )?;
        return Ok(0);
    }
    if !config_profilu(u, &a.profil).is_file() {
        op.wypisz(
            &format!(
                "Profil {} nie jest jeszcze zainstalowany: wpis dopisze instalacja floty.",
                a.profil
            ),
            false,
        )?;
        return Ok(0);
    }
    let wynik = (|| -> Result<Vec<String>, E> {
        let klucze = op.modul_klucze_profili(Some(vec![a.profil.clone()]))?;
        op.modul_ustaw_w_profilach(klucze)
    })();
    let zmienione = match wynik {
        Ok(z) => z,
        Err(e) => {
            if let Some(msg) = e.telefon() {
                op.wypisz(
                    &format!(
                        "BŁĄD: przydział zapisany, ale profilu nie zmieniłem: {msg}. Wpis dopisze następne jarvo \
                         update."
                    ),
                    true,
                )?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    if zmienione.is_empty() {
        op.wypisz(
            &format!("Profil {} miał już ten wpis: bez restartu bramy.", a.profil),
            false,
        )?;
        return Ok(0);
    }
    let _ = przerwanie;
    op.modul_restart_gdy_wolno(&format!("telefon {} w profilu {}", a.telefon, a.profil))
}

/// Argumenty `polecenie_zabierz`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentyZabierz {
    pub profil: String,
}

/// Bez przydziału agent biznesowy nie ma serwera phone: enabled: false teraz, jarvo update usuwa wpis.
pub fn polecenie_zabierz<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    a: &ArgumentyZabierz,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let _ = przerwanie;
    if !op.natywnie()? {
        return bez_instalacji(op, u);
    }
    if let Some(kod) = odmowa_floty(op, u, "Telefon agentowi zabiera")? {
        return Ok(kod);
    }
    if zly_profil(op, &a.profil)? {
        return Ok(2);
    }
    let st = stan_telefonu(u);
    let mut mapa = match st {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    let zostaja: Map<String, Value> = przydzialy_map(&Value::Object(mapa.clone()))?
        .into_iter()
        .filter(|(ag, _)| *ag != a.profil)
        .map(|(ag, tel)| (ag, Value::String(tel)))
        .collect();
    if zostaja.is_empty() {
        mapa.remove("profile");
    } else {
        mapa.insert("profile".to_owned(), Value::Object(zostaja));
    }
    zapisz_stan(u, &Value::Object(mapa))?;
    op.wypisz(&format!("{}: bez telefonu (przydział zdjęty).", a.profil), false)?;
    if !config_profilu(u, &a.profil).is_file() {
        return Ok(0);
    }
    let wynik = (|| -> Result<Option<Vec<String>>, E> {
        let wpisy = op.modul_wpisy_w_profilach(Some(vec![a.profil.clone()]))?;
        let wpis = mapa_get(&wpisy)?.get(&a.profil).cloned().unwrap_or(Value::Null);
        if !matches!(wpis, Value::Object(_)) {
            return Ok(None);
        }
        let mut klucze = Map::new();
        let mut inner = Map::new();
        inner.insert(format!("{KLUCZ}.enabled"), Value::Bool(false));
        klucze.insert(a.profil.clone(), Value::Object(inner));
        Ok(Some(op.modul_ustaw_w_profilach(Value::Object(klucze))?))
    })();
    let zmienione = match wynik {
        Ok(Some(z)) => z,
        Ok(None) => return Ok(0),
        Err(e) => {
            if let Some(msg) = e.telefon() {
                op.wypisz(
                    &format!(
                        "BŁĄD: profilu nie zmieniłem: {msg}. Serwer phone zniknie z niego przy następnym jarvo \
                         update."
                    ),
                    true,
                )?;
                return Ok(1);
            }
            return Err(e);
        }
    };
    if zmienione.is_empty() {
        return Ok(0);
    }
    op.wypisz(
        &format!("mcp_servers.{SERWER}.enabled: false w profilu {}.", a.profil),
        false,
    )?;
    op.modul_restart_gdy_wolno(&format!("zabranie telefonu profilowi {}", a.profil))
}

/// Stan telefonu dla statusu i JSON.
pub fn opis_stanu<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let st = stan_telefonu(u);
    let mapa = mapa_get(&st)?;
    let python = if prawdziwe(mapa.get("python")) {
        sciezka_z_value(mapa.get("python").unwrap())?
    } else {
        python_domyslny()?
    };
    let serwer = if prawdziwe(mapa.get("serwer")) {
        Some(sciezka_z_value(mapa.get("serwer").unwrap())?)
    } else {
        None
    };
    let (wersja, blad_sdk) = if python.is_file() {
        wersja_sdk(&python, przerwanie)?
    } else {
        (None, "brak pliku".to_owned())
    };
    let adb = op.adb()?;
    let (profile, blad_profili) = match op.modul_wpisy_w_profilach(None) {
        Ok(v) => (v, Value::Null),
        Err(e) => match e.profil() {
            Some(msg) => (Value::Null, Value::String(msg)),
            None => return Err(e),
        },
    };
    let mut wynik = Map::new();
    wynik.insert("wlaczony".to_owned(), Value::Bool(prawdziwe(mapa.get("wlaczony"))));
    wynik.insert("wlaczano".to_owned(), Value::Bool(!mapa.is_empty()));
    wynik.insert("kiedy".to_owned(), mapa.get("kiedy").cloned().unwrap_or(Value::Null));
    wynik.insert("python".to_owned(), Value::String(tekst_sciezki(&python)));
    wynik.insert("python_jest".to_owned(), Value::Bool(python.is_file()));
    wynik.insert("sdk".to_owned(), wersja.map(Value::String).unwrap_or(Value::Null));
    wynik.insert(
        "blad_sdk".to_owned(),
        if blad_sdk.is_empty() {
            Value::Null
        } else {
            Value::String(blad_sdk)
        },
    );
    wynik.insert(
        "serwer".to_owned(),
        serwer
            .as_ref()
            .map(|p| Value::String(tekst_sciezki(p)))
            .unwrap_or(Value::Null),
    );
    wynik.insert(
        "serwer_jest".to_owned(),
        Value::Bool(serwer.as_ref().is_some_and(|p| p.is_file())),
    );
    wynik.insert(
        "telefon".to_owned(),
        mapa.get("telefon").cloned().unwrap_or(Value::Null),
    );
    wynik.insert(
        "adb".to_owned(),
        adb.as_ref()
            .map(|p| Value::String(tekst_sciezki(p)))
            .unwrap_or(Value::Null),
    );
    wynik.insert("przydzialy".to_owned(), przydzialy(&st)?);
    wynik.insert("profile".to_owned(), profile);
    wynik.insert("blad_profili".to_owned(), blad_profili);
    Ok(Value::Object(wynik))
}

fn join_lista(v: &Value) -> Result<String, Blad> {
    match v {
        Value::Array(lista) => {
            let mut czesci = Vec::with_capacity(lista.len());
            for (i, x) in lista.iter().enumerate() {
                let Value::String(s) = x else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("sequence item {i}: expected str instance, {} found", typ_pythona(x)),
                    ));
                };
                czesci.push(s.clone());
            }
            Ok(czesci.join(", "))
        }
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect::<Vec<_>>().join(", ")),
        Value::Object(mapa) => Ok(mapa.keys().cloned().collect::<Vec<_>>().join(", ")),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "can only join an iterable")),
    }
}

fn opis_wpisu(w: &Value) -> Result<String, Blad> {
    if w.is_null() {
        return Ok("profil niezainstalowany".to_owned());
    }
    if matches!(w, Value::Bool(false)) {
        return Ok("bez serwera phone".to_owned());
    }
    let mapa = mapa_get(w)?;
    let stan = if matches!(mapa.get("enabled"), Some(Value::Bool(false))) {
        "wyłączony (enabled: false)"
    } else {
        "włączony"
    };
    let include = match mapa.get("tools") {
        Some(Value::Object(t)) => t.get("include"),
        _ => None,
    };
    let narzedzia = match include {
        Some(v) if prawdziwa(v) => format!("narzędzia: {}", join_lista(v)?),
        _ => "wszystkie narzędzia".to_owned(),
    };
    let tylko = match mapa.get("env") {
        Some(Value::Object(e)) => e.get("PHONEUSE_ONLY"),
        _ => None,
    };
    let tylko = match tylko {
        Some(v) if prawdziwa(v) => format!(", tylko telefon {}", tekst_pythona(v)),
        _ => String::new(),
    };
    Ok(format!("serwer phone {stan}, {narzedzia}{tylko}"))
}

/// `jarvo telefon status [--json]`.
pub fn polecenie_status<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    json: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    if !op.natywnie()? {
        return bez_instalacji(op, u);
    }
    let s = opis_stanu(op, u, przerwanie)?;
    if json {
        op.wypisz(&dumps(&s, false, false, Some(2)), false)?;
        return Ok(0);
    }
    let mapa = mapa_get(&s)?;
    let wlaczony = prawdziwe(mapa.get("wlaczony"));
    let wlaczano = prawdziwe(mapa.get("wlaczano"));
    let stan = if wlaczony {
        "włączony"
    } else if wlaczano {
        "wyłączony (jarvo telefon on --phoneuse KATALOG)"
    } else {
        "jeszcze nie włączony (jarvo telefon on --phoneuse KATALOG)"
    };
    op.wypisz(
        &format!("Telefon dla floty (PHONEUSE, serwer MCP {SERWER}): {stan}"),
        false,
    )?;
    if let Some(serwer) = mapa.get("serwer")
        && prawdziwa(serwer)
    {
        let braki = if prawdziwe(mapa.get("serwer_jest")) {
            ""
        } else {
            " (BRAK PLIKU)"
        };
        op.wypisz(&format!("  serwer: {}{braki}", tekst_pythona(serwer)), false)?;
    }
    let python = mapa.get("python").map(tekst_pythona).unwrap_or_default();
    let sdk = mapa.get("sdk");
    let blad_sdk = mapa.get("blad_sdk").map(tekst_pythona).unwrap_or_default();
    if prawdziwe(sdk) {
        op.wypisz(
            &format!("  python: {python}, mcp {}", tekst_pythona(sdk.unwrap())),
            false,
        )?;
    } else {
        op.wypisz(&format!("  python: {python} ({blad_sdk})"), false)?;
    }
    if let Some(adb) = mapa.get("adb")
        && prawdziwa(adb)
    {
        op.wypisz(
            &format!("  adb: {} (ten sam co jarvo android)", tekst_pythona(adb)),
            false,
        )?;
    } else {
        op.wypisz(
            "  adb: platform-tools Jarva nie ma (jarvo android on): PHONEUSE weźmie swój adb",
            false,
        )?;
    }
    if let Some(telefon) = mapa.get("telefon")
        && prawdziwa(telefon)
    {
        op.wypisz(&format!("  telefon domyślny: {}", tekst_pythona(telefon)), false)?;
    }
    if let Some(Value::Object(przydz)) = mapa.get("przydzialy") {
        for (agent, tel) in przydz {
            op.wypisz(
                &format!(
                    "  przydział: {agent} → {} (jarvo telefon zabierz {agent})",
                    tekst_pythona(tel)
                ),
                false,
            )?;
        }
    }
    match mapa.get("profile") {
        Some(Value::Null) | None => {
            let blad = mapa.get("blad_profili").map(tekst_pythona).unwrap_or_default();
            op.wypisz(&format!("  profile: nie sprawdzę ({blad})"), false)?;
        }
        Some(Value::Object(profile)) => {
            for (agent, w) in profile {
                op.wypisz(&format!("  {agent}: {}", opis_wpisu(w)?), false)?;
            }
        }
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    }
    Ok(0)
}

/// `adb -s ADRES shell POLECENIE`: wyjście albo None (telefon nie odpowiada, błąd, przekroczony czas).
pub fn powloka(
    adb: &str,
    adres: &str,
    polecenie: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<String>, Blad> {
    let mut cmd = Command::new(adb);
    cmd.args(["-s", adres, "shell", polecenie]);
    let mut sprawdz = || sprawdz_przerwanie(przerwanie);
    let wynik = proces::wynik(
        &mut cmd,
        limit_czasu(CZAS_SPISU),
        false,
        None,
        &mut sprawdz,
        &mut proces::spij::<Blad>,
    )?;
    match wynik {
        Ok(Some(w)) => {
            if proces::kod(w.status) == 0 {
                Ok(Some(proces::tekst(&w.stdout)))
            } else {
                Ok(None)
            }
        }
        Ok(None) => Ok(None),
        Err(_) => Ok(None),
    }
}

fn konta_z_dumpsys_pary(tekst: &str) -> (Vec<String>, Vec<(String, String)>) {
    let mut google: Vec<String> = Vec::new();
    let mut aplikacje: Vec<(String, String)> = Vec::new();
    for caps in KONTO_RE.captures_iter(tekst) {
        let nazwa = system::py_strip(&caps[1]);
        let typ = system::py_strip(&caps[2]);
        if POMIJANE_TYPY.contains(&typ) || POMIJANE_NAZWY.contains(&nazwa) {
            continue;
        }
        if typ == "com.google" {
            if !google.iter().any(|x| x == nazwa) {
                google.push(nazwa.to_owned());
            }
            continue;
        }
        let usluga = USLUGI
            .iter()
            .find(|(id, _)| *id == typ)
            .map_or(typ.to_owned(), |(_, nazwa_uslugi)| (*nazwa_uslugi).to_owned());
        let wpis = (usluga, nazwa.to_owned());
        if !aplikacje.contains(&wpis) {
            aplikacje.push(wpis);
        }
    }
    (google, aplikacje)
}

/// Konta Google i konta w aplikacjach z `dumpsys account` (bez powtórzeń i kont systemowych).
pub fn konta_z_dumpsys(tekst: &str) -> (Vec<String>, Vec<Value>) {
    let (google, aplikacje) = konta_z_dumpsys_pary(tekst);
    let aplikacje = aplikacje
        .into_iter()
        .map(|(usluga, login)| {
            let mut m = Map::new();
            m.insert("usluga".to_owned(), Value::String(usluga));
            m.insert("login".to_owned(), Value::String(login));
            Value::Object(m)
        })
        .collect();
    (google, aplikacje)
}

/// Subskrypcja SIM z `dumpsys isub`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Subskrypcja {
    pub id: String,
    pub slot: i64,
    pub nazwa: String,
}

impl Subskrypcja {
    pub fn do_wartosci(&self) -> Value {
        let mut m = Map::new();
        m.insert("id".to_owned(), Value::String(self.id.clone()));
        m.insert("slot".to_owned(), Value::Number(self.slot.into()));
        m.insert("nazwa".to_owned(), Value::String(self.nazwa.clone()));
        Value::Object(m)
    }

    pub fn z_wartosci(v: &Value) -> Result<Self, Blad> {
        let slot = match pole(v, "slot")? {
            Value::Number(n) => n
                .as_i64()
                .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "'float' object cannot be interpreted as an integer"))?,
            Value::Bool(b) => i64::from(*b),
            Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
                )
            })?,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "int() argument must be a string or a real number, not '{}'",
                        typ_pythona(inne)
                    ),
                ));
            }
        };
        let nazwa = match pole(v, "nazwa")? {
            Value::String(s) => s.clone(),
            inne => tekst_pythona(inne),
        };
        let id = match v {
            Value::Object(m) => m.get("id").map(tekst_pythona).unwrap_or_default(),
            _ => String::new(),
        };
        Ok(Subskrypcja { id, slot, nazwa })
    }
}

/// Subskrypcje SIM z `dumpsys isub` bez powtórzeń; wygrywa wpis z gniazdem (slot >= 0).
pub fn subskrypcje_z_isub(tekst: &str) -> Result<Vec<Subskrypcja>, Blad> {
    let mut kolejka: Vec<Subskrypcja> = Vec::new();
    let mut indeks: BTreeMap<String, usize> = BTreeMap::new();
    for linia in podziel_linie(tekst) {
        let Some(m) = SUBSKRYPCJA_RE.captures(linia) else {
            continue;
        };
        let id = m[1].to_owned();
        let slot = match SLOT_RE.captures(linia) {
            Some(c) => parsuj::<i64>(&c[1]).ok_or_else(|| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(&c[1])),
                )
            })?,
            None => -1,
        };
        let nazwa = match NAZWA_SIM_RE.captures(linia) {
            Some(c) => system::py_strip(&c[1]).to_owned(),
            None => String::new(),
        };
        let wpis = Subskrypcja {
            id: id.clone(),
            slot,
            nazwa,
        };
        let podmien = match indeks.get(&id) {
            None => true,
            Some(&i) => kolejka[i].slot < 0 && wpis.slot >= 0,
        };
        if podmien {
            match indeks.get(&id) {
                Some(&i) => kolejka[i] = wpis,
                None => {
                    indeks.insert(id.clone(), kolejka.len());
                    kolejka.push(wpis);
                }
            }
        }
    }
    Ok(kolejka)
}

/// Tekst SIM: „SIM X”, „SIM niewidoczna dla telefonu (…)” albo None (bez SIM).
pub fn opis_sim(subs: &[Subskrypcja], stany: &[String], operator: &str) -> Option<String> {
    let widoczna = stany.iter().any(|s| WIDOCZNA.contains(&s.as_str()));
    if widoczna {
        let znaleziona = subs.iter().find_map(|s| {
            if s.slot >= 0
                && (s.slot as usize) < stany.len()
                && WIDOCZNA.contains(&stany[s.slot as usize].as_str())
                && !s.nazwa.is_empty()
            {
                Some(s.nazwa.as_str())
            } else {
                None
            }
        });
        let nazwa = znaleziona.unwrap_or(operator);
        let nazwa = if nazwa.is_empty() { "bez nazwy" } else { nazwa };
        return Some(format!("SIM {nazwa}"));
    }
    if !subs.is_empty() {
        Some("SIM niewidoczna dla telefonu (sprawdź SIM w gnieździe)".to_owned())
    } else {
        None
    }
}

/// Pomiar jednego telefonu adb: konta, SIM, model, numer i czas.
pub fn zmierz_telefon<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    adb: &str,
    nazwa: &str,
    adres: &str,
    numer: &Value,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let mut wynik = Map::new();
    wynik.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    wynik.insert("adres".to_owned(), Value::String(adres.to_owned()));
    wynik.insert("numer".to_owned(), numer.clone());
    wynik.insert("odpowiada".to_owned(), Value::Bool(false));
    wynik.insert("model".to_owned(), Value::Null);
    wynik.insert("sim".to_owned(), Value::Null);
    wynik.insert("google".to_owned(), Value::Array(Vec::new()));
    wynik.insert("aplikacje".to_owned(), Value::Array(Vec::new()));
    wynik.insert("kiedy".to_owned(), Value::String(op.strftime("%Y-%m-%d %H:%M")?));
    let konta = powloka(adb, adres, "dumpsys account", przerwanie)?;
    let props = powloka(
        adb,
        adres,
        "getprop gsm.sim.state; getprop gsm.operator.alpha; getprop ro.product.model",
        przerwanie,
    )?;
    let (Some(konta), Some(props)) = (konta, props) else {
        return Ok(Value::Object(wynik));
    };
    let isub = powloka(adb, adres, "dumpsys isub", przerwanie)?.unwrap_or_default();
    let mut linie = podziel_linie(&props);
    linie.extend(["", "", ""]);
    let stany: Vec<String> = linie[0].split(',').map(|s| system::py_strip(s).to_owned()).collect();
    let operator = linie[1]
        .split(',')
        .map(system::py_strip)
        .find(|s| !s.is_empty())
        .unwrap_or("")
        .to_owned();
    let (google, aplikacje) = konta_z_dumpsys(&konta);
    let subs = subskrypcje_z_isub(&isub)?;
    let sim = opis_sim(&subs, &stany, &operator);
    let model = {
        let m = system::py_strip(linie[2]);
        if m.is_empty() {
            Value::Null
        } else {
            Value::String(m.to_owned())
        }
    };
    wynik.insert(
        "google".to_owned(),
        Value::Array(google.into_iter().map(Value::String).collect()),
    );
    wynik.insert("aplikacje".to_owned(), Value::Array(aplikacje));
    wynik.insert("odpowiada".to_owned(), Value::Bool(true));
    wynik.insert("model".to_owned(), model);
    wynik.insert("sim".to_owned(), sim.map(Value::String).unwrap_or(Value::Null));
    Ok(Value::Object(wynik))
}

fn sekcja(t: &Value) -> Result<String, Blad> {
    let nazwa = pole(t, "nazwa")?;
    let adres = pole(t, "adres")?;
    let model = pole(t, "model")?;
    let sim = pole(t, "sim")?;
    let numer = pole(t, "numer")?;
    let google = pole(t, "google")?;
    let aplikacje = pole(t, "aplikacje")?;
    let kiedy = pole(t, "kiedy")?;
    let apl = match aplikacje {
        Value::Array(lista) if lista.is_empty() => "brak".to_owned(),
        Value::Array(lista) => {
            let mut czesci = Vec::new();
            for a in lista {
                let usluga = pole(a, "usluga")?;
                let login = pole(a, "login")?;
                czesci.push(format!("{}: {}", tekst_pythona(usluga), tekst_pythona(login)));
            }
            czesci.join("; ")
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let google_tekst = join_lista(google)?;
    let google_tekst = if google_tekst.is_empty() {
        "brak".to_owned()
    } else {
        google_tekst
    };
    let model_tekst = if prawdziwa(model) {
        tekst_pythona(model)
    } else {
        "nieznany".to_owned()
    };
    let sim_tekst = if prawdziwa(sim) {
        tekst_pythona(sim)
    } else {
        "bez SIM".to_owned()
    };
    let numer_tekst = if prawdziwa(numer) {
        tekst_pythona(numer)
    } else {
        "numer nieustalony".to_owned()
    };
    Ok(format!(
        "### {}\n- adres adb: {}\n- model: {model_tekst}\n- {sim_tekst}\n- numer: {numer_tekst}\n- konta Google: \
         {google_tekst}\n- konta w aplikacjach: {apl}\n- pomiar: {}",
        tekst_pythona(nazwa),
        tekst_pythona(adres),
        tekst_pythona(kiedy)
    ))
}

fn podziel_na_sekcje(blok: &str) -> Vec<&str> {
    let mut punkty = Vec::new();
    if blok.starts_with("### ") {
        punkty.push(0);
    }
    let mut od = 0;
    while let Some(pos) = blok[od..].find("\n### ") {
        let p = od + pos + 1;
        punkty.push(p);
        od = p + 1;
    }
    let mut wynik = Vec::new();
    for (i, &p) in punkty.iter().enumerate() {
        let koniec = punkty.get(i + 1).copied().unwrap_or(blok.len());
        wynik.push(&blok[p..koniec]);
    }
    wynik
}

fn stare_sekcje(notatka: &str) -> Result<Map<String, Value>, Blad> {
    let mut sekcje = Map::new();
    if !notatka.contains(POCZATEK_SPISU) || !notatka.contains(KONIEC_SPISU) {
        return Ok(sekcje);
    }
    let po = notatka.split_once(POCZATEK_SPISU).map(|(_, b)| b).unwrap_or("");
    let blok = po.split_once(KONIEC_SPISU).map(|(a, _)| a).unwrap_or(po);
    for kawalek in podziel_na_sekcje(blok) {
        if !kawalek.starts_with("### ") {
            continue;
        }
        let przyciety = system::py_strip(kawalek);
        let linie: Vec<&str> = podziel_linie(przyciety)
            .into_iter()
            .filter(|x| !x.starts_with(NIE_ODPOWIADA))
            .collect();
        if linie.is_empty() {
            continue;
        }
        let klucz: String = linie[0].chars().skip(4).collect();
        let klucz = system::py_strip(&klucz).to_owned();
        sekcje.insert(klucz, Value::String(linie.join("\n")));
    }
    Ok(sekcje)
}

/// Blok spisu telefonów między znacznikami; stara notatka zachowuje sekcje telefonów, które nie odpowiadają.
pub fn blok_spisu(pomiar: &[Value], stara_notatka: &str) -> Result<String, Blad> {
    let stare = stare_sekcje(stara_notatka)?;
    let mut czesci = Vec::new();
    for t in pomiar {
        if prawdziwa(pole(t, "odpowiada")?) {
            czesci.push(sekcja(t)?);
        } else {
            let nazwa = pole(t, "nazwa")?;
            let adres = pole(t, "adres")?;
            let kiedy = pole(t, "kiedy")?;
            let nazwa_tekst = tekst_pythona(nazwa);
            let stara = match nazwa {
                Value::String(s) => stare.get(s).and_then(Value::as_str).map(str::to_owned),
                _ => None,
            };
            let baza = stara
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| format!("### {nazwa_tekst}\n- adres adb: {}", tekst_pythona(adres)));
            czesci.push(format!("{baza}\n{NIE_ODPOWIADA} (próba {})", tekst_pythona(kiedy)));
        }
    }
    Ok(format!(
        "{POCZATEK_SPISU}\n_Blok generuje `jarvo telefon spis` z pomiaru adb; nie edytuj go ręcznie._\n\n{}\n\
         {KONIEC_SPISU}",
        czesci.join("\n\n")
    ))
}

/// Nowa notatka spisu telefonów z datą `dzis` (YYYY-MM-DD).
pub fn nowa_notatka(blok: &str, dzis: &str) -> String {
    format!(
        "---\ntyp: fakt\ntagi: [telefony, flota, konta, sim]\nutworzono: {dzis}\nzmieniono: {dzis}\nstatus: \
         aktualna\nzrodlo: pomiar `jarvo telefon spis` (adb dumpsys account, getprop) i wpisy agentów\n---\n# \
         Telefony floty\n\n**Działasz na telefonie, którego konto jest potrzebne, a polecenie „na każdym telefonie” \
         robisz po kolei na każdym; numer do SMS tylko z tego spisu.**\n\n## Spis z pomiaru\n{blok}\n\n## Konta \
         założone w serwisach\nKażde konto założone na telefonie floty dopisujesz tu od razu: serwis, login lub \
         mail, telefon, data.\n"
    )
}

/// Zapis spisu do notatki: istniejący blok między znacznikami, dopisanie na końcu albo nowa notatka.
pub fn zapisz_spis<E: BladOperacji>(op: &mut impl Operacje<E>, sciezka: &Path, pomiar: &[Value]) -> Result<(), E> {
    let stara = if sciezka.is_file() {
        przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10)?
    } else {
        String::new()
    };
    let blok = blok_spisu(pomiar, &stara)?;
    let nowa = if stara.contains(POCZATEK_SPISU) && stara.contains(KONIEC_SPISU) {
        let (przed, reszta) = stara.split_once(POCZATEK_SPISU).unwrap();
        let po = reszta
            .split_once(KONIEC_SPISU)
            .map(|(_, b)| b)
            .ok_or_else(|| Blad::komunikat(Rodzaj::Indeks, "list index out of range"))?;
        format!("{przed}{blok}{po}")
    } else if !stara.is_empty() {
        format!("{}\n\n## Spis z pomiaru\n{blok}\n", stara.trim_end_matches('\n'))
    } else {
        let dzis = op.strftime("%Y-%m-%d")?;
        nowa_notatka(&blok, &dzis)
    };
    let rodzic = rodzic_pathlib(sciezka);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    przenosne::zapisz_atomowo(sciezka, nowa.as_bytes(), None, 20)?;
    Ok(())
}

/// Argumenty `polecenie_spis`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ArgumentySpis {
    pub json: bool,
    pub bez_zapisu: bool,
}

/// `jarvo telefon spis`: pomiar adb, opcjonalny zapis notatki i wypisanie wyniku.
pub fn polecenie_spis<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    a: ArgumentySpis,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let st = stan_telefonu(u);
    let mapa = mapa_get(&st)?;
    let adresy = match mapa.get("adresy") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    let numery = match mapa.get("numery") {
        Some(Value::Object(m)) => m.clone(),
        _ => Map::new(),
    };
    if adresy.is_empty() {
        op.wypisz(
            "BŁĄD: brak adresów telefonów (klucz `adresy` w <stan>/telefon.json, np. {\"first\": \
             \"100.99.219.95:5555\"}).",
            true,
        )?;
        return Ok(1);
    }
    let adb = match adb_floty(op)? {
        Some(p) => p,
        None => {
            op.wypisz("BŁĄD: brak adb Jarva (jarvo android on).", true)?;
            return Ok(1);
        }
    };
    let mut pary: Vec<(&String, &Value)> = adresy.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    let adb_tekst = tekst_sciezki(&adb);
    let mut pomiar = Vec::new();
    for (nazwa, adr) in pary {
        let numer = numery.get(nazwa).cloned().unwrap_or(Value::Null);
        let adr_tekst = tekst_pythona(adr);
        pomiar.push(zmierz_telefon(op, &adb_tekst, nazwa, &adr_tekst, &numer, przerwanie)?);
    }
    let sciezka = zlacz_wiele(&u.dane, &NOTATKA_SPISU);
    if !a.bez_zapisu {
        zapisz_spis(op, &sciezka, &pomiar)?;
    }
    if a.json {
        op.wypisz(&dumps(&Value::Array(pomiar), false, false, Some(2)), false)?;
    } else {
        for t in &pomiar {
            let tekst = if prawdziwa(pole(t, "odpowiada")?) {
                sekcja(t)?
            } else {
                format!("### {}\n{}", tekst_pythona(pole(t, "nazwa")?), &NIE_ODPOWIADA[2..])
            };
            op.wypisz(&tekst, false)?;
        }
        if !a.bez_zapisu {
            op.wypisz(&format!("\nZapisane w {}", tekst_sciezki(&sciezka)), false)?;
        }
    }
    Ok(0)
}

/// Wyniki dla `jarvo doctor` (niczego nie zapisują). Telefon nie jest wymagany.
pub fn sprawdzenia<E: BladOperacji>(
    op: &mut impl Operacje<E>,
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Value>, E> {
    if !op.natywnie()? {
        return Ok(Vec::new());
    }
    let st = stan_telefonu(u);
    let mapa = mapa_get(&st)?;
    if !prawdziwe(mapa.get("wlaczony")) {
        return Ok(vec![_wynik(
            "telefon (PHONEUSE)",
            "ok",
            "nie włączony (opcjonalny): jarvo telefon on --phoneuse <katalog PHONEUSE>",
            "",
        )]);
    }
    let python = sciezka_ze_str(mapa.get("python"))?;
    let serwer = sciezka_ze_str(mapa.get("serwer"))?;
    if let Some(blad) = sprawdz_pliki(&python, &serwer, None, przerwanie)? {
        return Ok(vec![_wynik(
            "telefon (PHONEUSE)",
            "uwaga",
            &blad,
            "Potem jarvo telefon on --phoneuse <katalog PHONEUSE> albo jarvo telefon off.",
        )]);
    }
    let przydzialy_ = przydzialy_map(&st)?
        .into_iter()
        .map(|(ag, tel)| format!("{ag} → {tel}"))
        .collect::<Vec<_>>()
        .join(", ");
    let opis = format!(
        "serwer MCP {SERWER} włączony: jarvo, wszystkie narzędzia{}",
        if przydzialy_.is_empty() {
            String::new()
        } else {
            format!("; przydziały: {przydzialy_}")
        }
    );
    Ok(vec![_wynik("telefon (PHONEUSE)", "ok", &opis, "")])
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("j");
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    #[derive(Default)]
    struct Fake {
        env: Value,
        natywnie: bool,
        adb: Option<PathBuf>,
        python_hermesa: Option<PathBuf>,
        katalog_kodu: Option<PathBuf>,
        z_yaml: Vec<(String, String)>,
        zrestartuj: String,
        prace: Vec<Value>,
        czas: f64,
        wypisy: Vec<(String, bool)>,
        karty: Option<Result<Vec<Value>, Blad>>,
        wpisy: Option<Value>,
        ustaw: Option<Result<Vec<String>, Blad>>,
        klucze: Option<Value>,
        restart_brama: Option<Result<(String, String), Blad>>,
    }

    impl Fake {
        fn nowy() -> Self {
            Fake {
                env: Value::Object(Map::new()),
                natywnie: true,
                zrestartuj: "zrestartowana".to_owned(),
                czas: 1000.0,
                ..Fake::default()
            }
        }
    }

    impl Operacje<Blad> for Fake {
        fn env_procesu(&mut self) -> Result<Value, Blad> {
            Ok(self.env.clone())
        }
        fn natywnie(&mut self) -> Result<bool, Blad> {
            Ok(self.natywnie)
        }
        fn adb(&mut self) -> Result<Option<PathBuf>, Blad> {
            Ok(self.adb.clone())
        }
        fn python_hermesa(&mut self) -> Result<PathBuf, Blad> {
            self.python_hermesa
                .clone()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Flota, "brak Pythona Hermesa"))
        }
        fn katalog_kodu(&mut self) -> Result<PathBuf, Blad> {
            self.katalog_kodu
                .clone()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Flota, "brak katalogu kodu"))
        }
        fn env_floty(&mut self, _python: &Path) -> Result<Vec<(String, String)>, Blad> {
            Ok(Vec::new())
        }
        fn z_yaml(&mut self, _p: &Path, sekcja: &str, klucz: &str) -> Result<String, Blad> {
            let k = format!("{sekcja}.{klucz}");
            Ok(self
                .z_yaml
                .iter()
                .find(|(n, _)| *n == k)
                .map(|(_, v)| v.clone())
                .unwrap_or_default())
        }
        fn zrestartuj_brame(&mut self) -> Result<String, Blad> {
            Ok(self.zrestartuj.clone())
        }
        fn prace_karty_w_toku(&mut self, _baza: &Path) -> Result<Vec<Value>, Blad> {
            Ok(self.prace.clone())
        }
        fn strftime(&mut self, fmt: &str) -> Result<String, Blad> {
            Ok(match fmt {
                "%Y-%m-%dT%H:%M:%S" => "2026-12-21T12:00:00".to_owned(),
                "%Y-%m-%d %H:%M" => "2026-12-21 12:00".to_owned(),
                "%Y-%m-%d" => "2026-12-21".to_owned(),
                _ => "?".to_owned(),
            })
        }
        fn czas_epoch(&mut self) -> Result<f64, Blad> {
            Ok(self.czas)
        }
        fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
            self.wypisy.push((tekst.to_owned(), blad));
            Ok(())
        }
        fn modul_karty_w_toku(&mut self) -> Result<Vec<Value>, Blad> {
            match &self.karty {
                Some(Ok(k)) => Ok(k.clone()),
                Some(Err(e)) => Err(Blad::komunikat(Rodzaj::System, e.to_string())),
                None => Ok(Vec::new()),
            }
        }
        fn modul_ustaw_w_profilach(&mut self, _klucze: Value) -> Result<Vec<String>, Blad> {
            match &self.ustaw {
                Some(Ok(v)) => Ok(v.clone()),
                Some(Err(e)) => Err(Blad::komunikat(Rodzaj::Flota, e.to_string())),
                None => Ok(Vec::new()),
            }
        }
        fn modul_klucze_profili(&mut self, _agenci: Option<Vec<String>>) -> Result<Value, Blad> {
            Ok(self.klucze.clone().unwrap_or(Value::Object(Map::new())))
        }
        fn modul_wpisy_w_profilach(&mut self, _agenci: Option<Vec<String>>) -> Result<Value, Blad> {
            Ok(self.wpisy.clone().unwrap_or(Value::Object(Map::new())))
        }
        fn modul_restart_bramy_gdy_wolno(&mut self) -> Result<(String, String), Blad> {
            match &self.restart_brama {
                Some(Ok(v)) => Ok(v.clone()),
                Some(Err(e)) => Err(Blad::komunikat(Rodzaj::Flota, e.to_string())),
                None => restart_bramy_gdy_wolno(self, &uklad_pusty()),
            }
        }
        fn modul_restart_gdy_wolno(&mut self, _co: &str) -> Result<i32, Blad> {
            Ok(0)
        }
    }

    fn uklad_pusty() -> Uklad {
        Uklad {
            root: PathBuf::new(),
            program: PathBuf::new(),
            dane: PathBuf::new(),
            stan: PathBuf::new(),
            logi: PathBuf::new(),
            cache: PathBuf::new(),
            build: PathBuf::new(),
        }
    }

    #[test]
    fn przydzialy_filtruja_sortuja_i_wpis_serwera() {
        let st = serde_json::json!({
            "python": "/venv/bin/python",
            "serwer": "/ph/tools/phone_mcp.py",
            "telefon": "pixel",
            "profile": {"jarvo": "x", "jarvo-sklep": "fb", "jarvo-a": "a b", "jarvo-ok": "second"}
        });
        assert_eq!(
            przydzialy(&st).unwrap(),
            serde_json::json!({"jarvo-ok": "second", "jarvo-sklep": "fb"})
        );
        assert_eq!(
            profile_z_telefonem(&st).unwrap(),
            vec!["jarvo".to_owned(), "jarvo-ok".to_owned(), "jarvo-sklep".to_owned()]
        );
        let wpis = wpis_serwera(
            &st,
            Some("/pt/adb"),
            Some("/dom"),
            Some("fb"),
            Some(&serde_json::json!({"PHONEUSE_TASK_URL": "u"})),
        )
        .unwrap();
        assert_eq!(wpis["command"], "/venv/bin/python");
        assert_eq!(wpis["args"], serde_json::json!(["/ph/tools/phone_mcp.py"]));
        assert_eq!(wpis["env"]["PHONEUSE_ONLY"], "fb");
        assert_eq!(wpis["env"]["PHONEUSE_PHONE"], "fb");
        assert_eq!(wpis["env"][DOM], "/dom");
        assert_eq!(wpis["env"]["PHONEUSE_TASK_URL"], "u");
        let wpis = wpis_serwera(&st, None, None, None, None).unwrap();
        assert_eq!(wpis["env"]["PHONEUSE_PHONE"], "pixel");
        let brak = wpis_serwera(&serde_json::json!({}), None, None, None, None).unwrap_err();
        assert!(matches!(
            brak,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            }
        ));
    }

    #[test]
    fn dom_z_stanu_i_bez_domu() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let st = serde_json::json!({"dom": "/dom właściciela"});
        assert_eq!(dom_wlasciciela(&u, &st).unwrap().as_deref(), Some("/dom właściciela"));
        let st = serde_json::json!({});
        let dom = dom_wlasciciela(&u, &st).unwrap();
        assert!(dom.is_some());
    }

    #[test]
    fn konfig_hermesem_uruchamia_program_i_zbiera_ogon_bledu() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let t = Katalog::nowy();
            let u = uklad(&t);
            fs::create_dir_all(&u.dane).unwrap();
            let python = t.sciezka().join("py");
            let zapisz = |tresc: &str| {
                let tmp = t.sciezka().join("py.tmp");
                fs::write(&tmp, tresc).unwrap();
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
                fs::rename(&tmp, &python).unwrap();
            };
            zapisz("#!/bin/sh\nprintf '{\"jarvo\": false}'\n");
            let mut f = Fake::nowy();
            f.python_hermesa = Some(python.clone());
            f.katalog_kodu = Some(t.sciezka().to_path_buf());
            let out = konfig_hermesem(&mut f, &u, "czytaj", &["jarvo".to_owned()], &mut || Ok(())).unwrap();
            assert_eq!(out, "{\"jarvo\": false}");
            zapisz("#!/bin/sh\necho 'linia 1' >&2\necho 'linia 2' >&2\necho 'linia 3' >&2\nexit 3\n");
            let blad = konfig_hermesem(&mut f, &u, "czytaj", &[], &mut || Ok(())).unwrap_err();
            assert!(
                blad.to_string()
                    .contains("config profili: kod 3: linia 1 / linia 2 / linia 3"),
                "{blad}"
            );
        }
    }

    #[test]
    fn wpisy_w_profilach_czyta_json_i_zwraca_none_dla_braku() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let t = Katalog::nowy();
            let u = uklad(&t);
            fs::create_dir_all(&u.dane).unwrap();
            let python = t.sciezka().join("py");
            fs::write(
                &python,
                "#!/bin/sh\nprintf '{\"jarvo\": {\"command\": \"x\"}, \"jarvo-a\": false}'\n",
            )
            .unwrap();
            fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
            let mut f = Fake::nowy();
            f.python_hermesa = Some(python);
            f.katalog_kodu = Some(t.sciezka().to_path_buf());
            let wynik = wpisy_w_profilach(
                &mut f,
                &u,
                Some(vec!["jarvo".to_owned(), "jarvo-a".to_owned(), "brak".to_owned()]),
                &mut || Ok(()),
            )
            .unwrap();
            assert_eq!(wynik["jarvo"]["command"], "x");
            assert_eq!(wynik["jarvo-a"], false);
            assert_eq!(wynik["brak"], Value::Null);
        }
    }

    #[test]
    fn karty_w_toku_i_restart_bramy_rozne_wyniki() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        fs::create_dir_all(u.dane.join("kanban").join("boards").join("b")).unwrap();
        fs::write(u.dane.join("kanban").join("boards").join("b").join("kanban.db"), b"x").unwrap();
        let mut f = Fake::nowy();
        f.prace = vec![serde_json::json!({"task_id": "t", "tytul": "Formularz", "wykonawca": "jarvo"})];
        let karty = karty_w_toku(&mut f, &u).unwrap();
        assert_eq!(karty.as_array().unwrap().len(), 2); // Fake zwraca to samo dla obu baz
        let mut f = Fake::nowy();
        f.karty = Some(Ok(vec![serde_json::json!({"tytul": "Formularz", "wykonawca": ""})]));
        let (wynik, opis) = restart_bramy_gdy_wolno(&mut f, &u).unwrap();
        assert_eq!(wynik, "karty");
        assert_eq!(opis, "1 kart(y) kanbana („Formularz” (?))");
        let mut f = Fake::nowy();
        f.karty = Some(Err(Blad::komunikat(Rodzaj::System, "brak")));
        let (wynik, opis) = restart_bramy_gdy_wolno(&mut f, &u).unwrap();
        assert_eq!((wynik.as_str(), opis.as_str()), ("nie_sprawdze", "brak"));
        fs::create_dir_all(u.dane.join("jarvo").join("state")).unwrap();
        fs::write(
            u.dane.join("jarvo").join("state").join("praca.json"),
            serde_json::json!({"opis": ["Jarvo: rozmowa", "s:op: tura"], "at": 990.0}).to_string(),
        )
        .unwrap();
        let mut f = Fake::nowy();
        f.karty = Some(Ok(Vec::new()));
        f.czas = 1000.0;
        let (wynik, opis) = restart_bramy_gdy_wolno(&mut f, &u).unwrap();
        assert_eq!((wynik.as_str(), opis.as_str()), ("praca", "Jarvo: rozmowa"));
        let mut f = Fake::nowy();
        f.karty = Some(Ok(Vec::new()));
        f.czas = 2000.0;
        f.zrestartuj = "blad: nie ma".to_owned();
        let (wynik, opis) = restart_bramy_gdy_wolno(&mut f, &u).unwrap();
        assert_eq!((wynik.as_str(), opis.as_str()), ("blad", "nie ma"));
    }

    #[test]
    fn granice_subskrypcji_i_opisu_sim() {
        let isub = "  {id=1 simSlotIndex=-1 displayName=Stara carrierName=x}\n2026-01-01 - Active subscription info list changed. [{id=7 simSlotIndex=0 displayName=Stara}]\n  [SubscriptionInfoInternal: id=1 simSlotIndex=0 displayName=CrossMobile carrierName=CrossMobile nameSource=1]\n  [SubscriptionInfoInternal: id=2 simSlotIndex=-1 displayName=FONIA carrierName=x]\n";
        let subs = subskrypcje_z_isub(isub).unwrap();
        assert_eq!(subs.len(), 2);
        assert_eq!(
            (subs[0].id.as_str(), subs[0].slot, subs[0].nazwa.as_str()),
            ("1", 0, "CrossMobile")
        );
        assert_eq!(
            (subs[1].id.as_str(), subs[1].slot, subs[1].nazwa.as_str()),
            ("2", -1, "FONIA")
        );
        assert_eq!(
            opis_sim(&subs[1..], &["LOADED".to_owned()], "Operator").as_deref(),
            Some("SIM Operator")
        );
        assert_eq!(
            opis_sim(&[], &["READY".to_owned()], "").as_deref(),
            Some("SIM bez nazwy")
        );
    }

    #[test]
    fn przerwanie_w_wersji_sdk_i_powloka() {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let t = Katalog::nowy();
            let skrypt = t.sciezka().join("wolny");
            fs::write(&skrypt, "#!/bin/sh\nsleep 5\n").unwrap();
            fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
            let mut licznik = 0;
            let mut przerwanie = || {
                licznik += 1;
                if licznik >= 2 {
                    Err(io::ErrorKind::Interrupted.into())
                } else {
                    Ok(())
                }
            };
            let blad = wersja_sdk(&skrypt, &mut przerwanie).unwrap_err();
            assert!(matches!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::Interrupted)
            ));
            let mut przerwanie = || Err(io::ErrorKind::Interrupted.into());
            let adb = tekst_sciezki(&skrypt);
            let blad = powloka(&adb, "a", "x", &mut przerwanie).unwrap_err();
            assert!(matches!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::Interrupted)
            ));
            let u = uklad(&t);
            fs::create_dir_all(&u.dane).unwrap();
            let mut f = Fake::nowy();
            f.python_hermesa = Some(skrypt.clone());
            f.katalog_kodu = Some(t.sciezka().to_path_buf());
            let blad = konfig_hermesem(&mut f, &u, "czytaj", &[], &mut przerwanie).unwrap_err();
            assert!(matches!(
                blad.zrodlo_systemu().map(io::Error::kind),
                Some(io::ErrorKind::Interrupted)
            ));
        }
    }
}
