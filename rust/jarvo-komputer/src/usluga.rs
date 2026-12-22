//! Usługa Komputera Jarva natywnie (`komputer/usluga.py`, wyrocznia `c69cbc2b` + `28ae79c3`): jeden proces
//! właściciela, bez kluczy floty.
//!
//!     jarvo-komputer usluga [--korzen <root>] [--okno|--w-tle] [--przegladarka <program>]
//!                          [--strona-testowa <katalog>] [--zastap] [--port-proxy <port>]
//!
//! Kolejność startu: blokada i token właściciela, proxy filtrujące z samotestem, przeglądarka Jarva z CDP przez
//! potok i sterownikiem z samotestem, kanały `ster` i `cua`, stan w `<stan>/komputer/usluga.json`. Przeglądarka,
//! która padnie, wstaje od nowa (przerwa rośnie do 60 s). SIGTERM, SIGINT i Ctrl+Break zatrzymują usługę łagodnie.
//! Karty ze stroną http(s) wracają po restarcie, a przy bezczynności ekranu przechodzą na `about:blank` (postój).

use std::collections::HashMap;
use std::ffi::OsStr;
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::chrome;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, wczytaj_json};
use jarvo_rdzen::komputer_kanal as kanal;
use jarvo_rdzen::komputer_kanal::Strumien;
use jarvo_rdzen::otoczenie::{Otoczenie, Proces};
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::system;
use jarvo_rdzen::zmiany_hosta;
use serde_json::{json, Map, Value};

use crate::filtr;
use crate::przegladarka;
use crate::proces::{self, Przegladarka as PrzegladarkaProcesu, Sygnaly};
use crate::proxy::{OpcjeProxy, Proxy};
use crate::sterownik::{czas, czas_epoch, Sterownik};
use crate::wejscie::Wejscie;

pub(crate) const KOD_BLAD: i32 = 1;
pub(crate) const KOD_FILTR: i32 = 3;
pub(crate) const PORT_PANELU: u16 = 9119;
pub(crate) const CZAS_ZASTAPIENIA: f64 = 40.0;
pub(crate) const POSTOJ_PO: f64 = 60.0;
pub(crate) const PRZYWROC_DO: f64 = 1800.0;
pub(crate) const POSTOJ_PO_PRZYWROCENIU: f64 = 300.0;
pub(crate) const CISZA_SESJI: f64 = 900.0;
pub(crate) const CO_ILE_FOKUS: f64 = 5.0;
pub(crate) const ZMIENNE_EKRANU: [&str; 3] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"];

const UZYCIE: &str = "\
usage: komputer-usluga [-h] [--korzen KORZEN] [--okno | --w-tle]
                       [--strona-testowa KATALOG] [--przegladarka PROGRAM]
                       [--zastap] [--port-proxy PORT_PROXY]";

const POMOC: &str = "\
usage: komputer-usluga [-h] [--korzen KORZEN] [--okno | --w-tle]
                       [--strona-testowa KATALOG] [--przegladarka PROGRAM]
                       [--zastap] [--port-proxy PORT_PROXY]

Usługa Komputera Jarva (przeglądarka Jarva).

options:
  -h, --help            show this help message and exit
  --korzen KORZEN       korzeń instalacji (jak JARVO_ROOT)
  --okno                okno przeglądarki widoczne na pulpicie
  --w-tle               przeglądarka w tle (--headless=new)
  --strona-testowa KATALOG
                        próby: strona z katalogu pod https://*.jarvo.test/
  --przegladarka PROGRAM
                        program przeglądarki (jarvo komputer on podaje Google
                        Chrome z systemu); bez niego zmienna próby albo Chrome
                        z systemu
  --zastap              zastąp usługę tego korzenia uruchomioną poza nadzorcą
  --port-proxy PORT_PROXY
                        port proxy filtrującego na 127.0.0.1 (domyślnie
                        dowolny wolny)
";

const DLUGIE: [&str; 8] = [
    "--help",
    "--korzen",
    "--okno",
    "--w-tle",
    "--strona-testowa",
    "--przegladarka",
    "--zastap",
    "--port-proxy",
];

#[derive(Debug, Clone)]
struct Katalogi {
    dane: PathBuf,
    profil: PathBuf,
    pobrane: PathBuf,
    wysylane: PathBuf,
    stan: PathBuf,
    karty: PathBuf,
    sejf_kart: PathBuf,
    sejf_hasel: PathBuf,
    ustawienia: PathBuf,
    usluga: PathBuf,
    token: PathBuf,
    blokada: PathBuf,
    log_przegladarki: PathBuf,
}

fn katalogi(u: &Uklad) -> Katalogi {
    let jarvo_dane = u.jarvo_dane();
    let dane = jarvo_dane.join("komputer");
    let stan = kanal::katalog_stanu(&u.root);
    Katalogi {
        profil: dane.join("profil"),
        pobrane: dane.join("pobrane"),
        wysylane: dane.join("wysylane"),
        karty: stan.join("karty.json"),
        sejf_kart: jarvo_dane.join("konfig").join("karty"),
        sejf_hasel: jarvo_dane.join("konfig").join("hasla"),
        ustawienia: stan.join("ustawienia.json"),
        usluga: stan.join("usluga.json"),
        token: stan.join("wlasciciel.klucz"),
        blokada: stan.join("usluga.lock"),
        log_przegladarki: u.logi.join("komputer-przegladarka.log"),
        dane,
        stan,
    }
}

fn ustawienia(u: &Uklad) -> Value {
    wczytaj_json(&katalogi(u).ustawienia)
}

fn zapisz_ustawienia(u: &Uklad, okno: bool) -> Result<Value, BladUslugi> {
    let k = katalogi(u);
    let mut biezace = ustawienia(u);
    if let Some(obj) = biezace.as_object_mut() {
        obj.insert("okno".to_owned(), Value::Bool(okno));
    }
    let tekst = format!("{}\n", dumps(&biezace, false, false, Some(2)));
    przenosne::zapisz_atomowo(&k.ustawienia, tekst.as_bytes(), None, 20)
        .map_err(|e| BladUslugi::Os(e.to_string()))?;
    Ok(biezace)
}

#[derive(Debug, Clone)]
enum BladUslugi {
    Runtime(String),
    Os(String),
}

impl BladUslugi {
    fn typ(&self) -> &'static str {
        match self {
            BladUslugi::Runtime(_) => "RuntimeError",
            BladUslugi::Os(_) => "OSError",
        }
    }
}

impl std::fmt::Display for BladUslugi {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladUslugi::Runtime(tekst) | BladUslugi::Os(tekst) => f.write_str(tekst),
        }
    }
}

struct Zadanie {
    co: String,
    p: Value,
    wynik: Arc<(Mutex<Option<Value>>, Condvar)>,
}

struct Usluga {
    u: Uklad,
    k: Katalogi,
    program: String,
    okno: AtomicBool,
    strona_testowa: Option<PathBuf>,
    port_panelu: u16,
    port_proxy: i64,
    stop: Arc<AtomicBool>,
    zadania: Mutex<Vec<Zadanie>>,
    proxy: Mutex<Option<Proxy>>,
    przegl: Mutex<Option<Arc<PrzegladarkaProcesu>>>,
    sterownik: Mutex<Option<Arc<Sterownik>>>,
    wejscie: Mutex<Option<Arc<Wejscie>>>,
    serwery: Mutex<Vec<Arc<kanaly::Serwer>>>,
    bez_piaskownicy: AtomicBool,
    bez_limitu_cpu: AtomicBool,
    samotest: Mutex<Value>,
    od: String,
    restarty: AtomicU64,
    postoj: Mutex<Option<String>>,
    wolny_od: Mutex<Option<f64>>,
    fokus_sprawdzony: Mutex<f64>,
    zastap: bool,
}

impl std::fmt::Debug for Usluga {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Usluga")
            .field("program", &self.program)
            .field("okno", &self.okno())
            .field("port_panelu", &self.port_panelu)
            .field("port_proxy", &self.port_proxy)
            .finish()
    }
}

struct Sprzatanie<'a>(&'a Usluga);

impl Drop for Sprzatanie<'_> {
    fn drop(&mut self) {
        self.0.sprzatnij();
    }
}

/// Otoczenie przeglądarki w kolejności jak dict z Pythona: pary klucz-wartość z nadpisaniem w miejscu.
struct Env {
    pary: Vec<(String, String)>,
}

fn klucze_rowne(a: &str, b: &str) -> bool {
    if cfg!(windows) {
        a.eq_ignore_ascii_case(b)
    } else {
        a == b
    }
}

impl Env {
    fn z_procesu() -> Self {
        let mut pary = Vec::new();
        for (klucz, wartosc) in std::env::vars_os() {
            let k = klucz.to_string_lossy().into_owned();
            if !jarvo_rdzen::srodowisko::przechodzi(&k) {
                continue;
            }
            let gora = k.to_uppercase();
            if gora.starts_with("HERMES_") || gora.starts_with("JARVO_") {
                continue;
            }
            pary.push((k, wartosc.to_string_lossy().into_owned()));
        }
        Env { pary }
    }

    fn znajdz(&self, klucz: &str) -> Option<usize> {
        self.pary
            .iter()
            .position(|(k, _)| klucze_rowne(k, klucz))
    }

    fn set(&mut self, klucz: &str, wartosc: String) {
        if let Some(i) = self.znajdz(klucz) {
            self.pary[i].1 = wartosc;
        } else {
            self.pary.push((klucz.to_owned(), wartosc));
        }
    }

    fn setdefault(&mut self, klucz: &str, wartosc: String) {
        if self.znajdz(klucz).is_none() {
            self.pary.push((klucz.to_owned(), wartosc));
        }
    }

    fn do_mapy(&self) -> HashMap<String, String> {
        self.pary.iter().cloned().collect()
    }
}

fn czekaj_stop(stop: &AtomicBool, sekundy: f64) {
    if !sekundy.is_finite() || sekundy <= 0.0 {
        return;
    }
    let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
    while !stop.load(Ordering::SeqCst) {
        let teraz = Instant::now();
        if teraz >= koniec {
            break;
        }
        let zostalo = koniec - teraz;
        let krok = if zostalo < Duration::from_millis(50) {
            zostalo
        } else {
            Duration::from_millis(50)
        };
        thread::sleep(krok);
    }
}

fn pid_uslugi_i64(root: &Path) -> Option<i64> {
    match kanal::pid_uslugi(root) {
        Some(Value::Number(n)) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        Some(Value::Bool(true)) => Some(1),
        _ => None,
    }
}

/// `int(tekst)` z Pythona dla liczb całkowitych: białe znaki, znak, cyfry Unicode i podkreślenia; wartość
/// spoza `i64` jest nasycana (Python trzyma dowolnie duże, a port i tak musi zmieścić się w `u16`).
fn int_py_i64(tekst: &str) -> Option<i64> {
    let t = system::py_strip(tekst);
    if t.is_ascii() && !t.contains('_') {
        if let Ok(n) = t.parse::<i128>() {
            return Some(n.clamp(i64::MIN as i128, i64::MAX as i128) as i64);
        }
    }
    let mut iter = t.chars().peekable();
    let mut znak: i128 = 1;
    match iter.peek().copied() {
        Some('+') => {
            iter.next();
        }
        Some('-') => {
            znak = -1;
            iter.next();
        }
        _ => {}
    }
    let mut cyfry = String::new();
    let mut poprz_cyfra = false;
    while let Some(c) = iter.next() {
        if c == '_' {
            if !poprz_cyfra
                || iter
                    .peek()
                    .copied()
                    .and_then(jarvo_rdzen::fundament::json::wartosc_cyfry)
                    .is_none()
            {
                return None;
            }
            poprz_cyfra = false;
        } else if let Some(d) = jarvo_rdzen::fundament::json::wartosc_cyfry(c) {
            cyfry.push(char::from_digit(d, 10)?);
            poprz_cyfra = true;
        } else {
            return None;
        }
    }
    if cyfry.is_empty() || !poprz_cyfra {
        return None;
    }
    let mut wartosc: i128 = 0;
    let mut przelew = false;
    for c in cyfry.chars() {
        let d = c.to_digit(10)? as i128;
        match wartosc.checked_mul(10).and_then(|x| x.checked_add(d)) {
            Some(n) => wartosc = n,
            None => {
                przelew = true;
                break;
            }
        }
    }
    if przelew {
        wartosc = i128::MAX;
    }
    let wartosc = if znak < 0 { -wartosc } else { wartosc };
    Some(wartosc.clamp(i64::MIN as i128, i64::MAX as i128) as i64)
}

fn int_z_value(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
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
        Value::String(s) => int_py_i64(s),
        _ => None,
    }
}

/// Port podglądu stron HQ z `state/preview.json` (edycja ujęcia w edytorze filmów); brak pliku = `None`.
fn port_podgladu(dane: &Path, port_panelu: u16) -> Option<u16> {
    let plik = dane.join("jarvo").join("state").join("preview.json");
    let tekst = std::fs::read_to_string(&plik).ok()?;
    let wartosc: Value = serde_json::from_str(&tekst).ok()?;
    let port = wartosc.get("port")?;
    let liczba: i64 = match port {
        Value::Number(n) => n.as_i64()?,
        Value::Bool(b) => {
            if *b {
                1
            } else {
                0
            }
        }
        _ => return None,
    };
    if liczba == i64::from(port_panelu) {
        return None;
    }
    u16::try_from(liczba).ok()
}

impl Usluga {
    fn nowy(
        u: Uklad,
        program: String,
        okno: bool,
        strona_testowa: Option<PathBuf>,
        port_panelu: u16,
        port_proxy: i64,
        zastap: bool,
    ) -> Arc<Self> {
        let k = katalogi(&u);
        Arc::new(Usluga {
            u,
            k,
            program,
            okno: AtomicBool::new(okno),
            strona_testowa,
            port_panelu,
            port_proxy,
            stop: Arc::new(AtomicBool::new(false)),
            zadania: Mutex::new(Vec::new()),
            proxy: Mutex::new(None),
            przegl: Mutex::new(None),
            sterownik: Mutex::new(None),
            wejscie: Mutex::new(None),
            serwery: Mutex::new(Vec::new()),
            bez_piaskownicy: AtomicBool::new(false),
            bez_limitu_cpu: AtomicBool::new(false),
            samotest: Mutex::new(json!({})),
            od: proces::czas_iso(),
            restarty: AtomicU64::new(0),
            postoj: Mutex::new(None),
            wolny_od: Mutex::new(None),
            fokus_sprawdzony: Mutex::new(0.0),
            zastap,
        })
    }

    fn okno(&self) -> bool {
        self.okno.load(Ordering::SeqCst)
    }

    // ------------------------------------------------------------------ przeglądarka

    fn argumenty(&self) -> Vec<String> {
        let port_proxy = self
            .proxy
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .map(|p| p.port);
        let emulacja = przegladarka::x64_w_emulacji(Path::new(self.program.as_str()), "");
        let opcje = przegladarka::OpcjeFlag {
            profil: &self.k.profil,
            port_proxy,
            okno: self.okno(),
            ekran: przegladarka::EKRAN,
            bez_piaskownicy: self.bez_piaskownicy.load(Ordering::SeqCst),
            jezyk: "pl",
            emulacja,
            program: Some(Path::new(self.program.as_str())),
        };
        przegladarka::flagi(&opcje)
    }

    fn env_przegladarki(&self) -> Env {
        let mut env = Env::z_procesu();
        if sciezki::LINUX {
            env.set("LANGUAGE", "pl".to_owned());
            let xdg = self
                .k
                .profil
                .parent()
                .unwrap_or_else(|| Path::new(""))
                .join("xdg");
            env.set(
                "XDG_CONFIG_HOME",
                xdg.join("config").to_string_lossy().into_owned(),
            );
            env.set(
                "XDG_CACHE_HOME",
                xdg.join("cache").to_string_lossy().into_owned(),
            );
            env.set(
                "XDG_DATA_HOME",
                xdg.join("data").to_string_lossy().into_owned(),
            );
            if self.okno() {
                let ust = ustawienia(&self.u);
                if let Some(Value::Object(ekran)) = ust.get("ekran") {
                    for (k, v) in ekran {
                        if ZMIENNE_EKRANU.contains(&k.as_str()) {
                            if let Some(s) = v.as_str() {
                                if !s.is_empty() {
                                    env.setdefault(k, s.to_owned());
                                }
                            }
                        }
                    }
                }
            }
        }
        env
    }

    fn slad_raportow_awarii(&self) -> Result<(), BladUslugi> {
        if sciezki::MACOS {
            let dom = system::dom().map_err(|e| BladUslugi::Runtime(e.to_string()))?;
            let cel = dom
                .join("Library")
                .join("Application Support")
                .join("Google")
                .join("Chrome");
            self.zapisz_slad(&cel, &["Crashpad".to_owned()]);
        } else if sciezki::WINDOWS {
            if let Some(lokalny) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
                let cel = PathBuf::from(lokalny).join("Google").join("Chrome");
                self.zapisz_slad(&cel, &["User Data/Crashpad".to_owned()]);
            }
        }
        Ok(())
    }

    fn zapisz_slad(&self, cel: &Path, dozwolone: &[String]) {
        let wynik = zmiany_hosta::katalog_przed_zmiana::<jarvo_rdzen::Blad>(
            &self.u,
            cel,
            dozwolone,
            &mut || Ok(()),
        );
        if let Err(e) = wynik {
            proces::log(format!(
                "dziennik zmian hosta: nie zapisałem katalogu raportów przeglądarki ({e})"
            ));
        }
    }

    fn uruchom_przegladarke(&self) -> Result<(), BladUslugi> {
        {
            let log_fn = |tekst: &str| proces::log(tekst);
            let log_ref: &dyn Fn(&str) = &log_fn;
            przegladarka::sprzatnij_osierocone(&self.k.profil, Some(log_ref));
        }
        przegladarka::przygotuj_profil(&self.k.profil, &self.k.pobrane)
            .map_err(|e| BladUslugi::Os(jarvo_rdzen::Blad::bez_sciezki(e).to_string()))?;
        self.slad_raportow_awarii()?;
        if let Some(rodzic) = self.k.log_przegladarki.parent() {
            std::fs::create_dir_all(rodzic)
                .map_err(|e| BladUslugi::Os(jarvo_rdzen::Blad::systemu(e, rodzic).to_string()))?;
        }
        let mut b_wynik: Option<Arc<PrzegladarkaProcesu>> = None;
        let mut limit_wynik: Vec<String> = Vec::new();
        for _proba in 0..3 {
            let mut env = self.env_przegladarki();
            if let Some(xdg_rt) = std::env::var_os("XDG_RUNTIME_DIR").filter(|v| !v.is_empty()) {
                env.setdefault(
                    "XDG_RUNTIME_DIR",
                    xdg_rt.to_string_lossy().into_owned(),
                );
            }
            let limit = if self.bez_limitu_cpu.load(Ordering::SeqCst) {
                Vec::new()
            } else {
                let mapa = env.do_mapy();
                let slownik = przegladarka::Slownik(&mapa);
                let ot: &dyn Otoczenie = &slownik;
                przegladarka::limit_cpu(Some(ot), None)
            };
            let b = PrzegladarkaProcesu::nowy(
                self.program.clone(),
                self.argumenty(),
                env.pary.clone(),
                Some(self.k.log_przegladarki.clone()),
                limit.clone(),
            );
            if let Err(e) = b.start() {
                return Err(BladUslugi::Os(
                    jarvo_rdzen::Blad::bez_sciezki(e).to_string(),
                ));
            }
            match b.wyslij("Browser.getVersion", json!({}), None, Some(30.0)) {
                Ok(_) => {
                    b_wynik = Some(b);
                    limit_wynik = limit;
                    break;
                }
                Err(e) => {
                    let _ = b.zamknij(5.0);
                    if sciezki::LINUX
                        && !self.bez_piaskownicy.load(Ordering::SeqCst)
                        && przegladarka::brak_piaskownicy(&self.k.log_przegladarki)
                    {
                        proces::log(
                            "przeglądarka nie wstała z piaskownicą (brak przestrzeni nazw użytkownika): start z \
                             --no-sandbox; zainstaluj profil AppArmor (docs/NATYWNIE.md I41)",
                        );
                        self.bez_piaskownicy.store(true, Ordering::SeqCst);
                        continue;
                    }
                    if !limit.is_empty() {
                        proces::log(format!(
                            "przeglądarka nie wstała w jednostce z limitem CPU ({}): start bez limitu",
                            proces::tekst_cdp(&e)
                        ));
                        self.bez_limitu_cpu.store(true, Ordering::SeqCst);
                        continue;
                    }
                    return Err(BladUslugi::Runtime(format!(
                        "przeglądarka Jarva nie wstała: {}",
                        proces::tekst_cdp(&e)
                    )));
                }
            }
        }
        let Some(b) = b_wynik else {
            return Err(BladUslugi::Runtime(
                "przeglądarka Jarva nie wstała".to_owned(),
            ));
        };
        let glowny = przegladarka::ogranicz_cpu(b.pid());
        let czesc_limit = if !limit_wynik.is_empty() {
            let jednostka = limit_wynik
                .get(limit_wynik.len().saturating_sub(2))
                .cloned()
                .unwrap_or_default();
            format!(
                "strony {} (jednostka {})",
                przegladarka::LIMIT_CPU,
                jednostka
            )
        } else {
            "brak systemd --user, strony bez limitu".to_owned()
        };
        let czesc_glowny = if !glowny.is_empty() {
            format!(
                ", proces główny {} ({})",
                przegladarka::LIMIT_CPU_GLOWNY,
                glowny
            )
        } else {
            String::new()
        };
        proces::log(format!(
            "limit CPU przeglądarki: {czesc_limit}{czesc_glowny}"
        ));
        std::fs::create_dir_all(&self.k.wysylane)
            .map_err(|e| BladUslugi::Os(jarvo_rdzen::Blad::systemu(e, &self.k.wysylane).to_string()))?;
        let marka = match chrome::markowy(OsStr::new(self.program.as_str())) {
            Ok(true) => Some("Google Chrome".to_owned()),
            Ok(false) => None,
            Err(e) => return Err(BladUslugi::Os(e.to_string())),
        };
        let st = Sterownik::nowy(
            b.rdzen(),
            self.k.pobrane.clone(),
            !self.okno(),
            self.strona_testowa.clone(),
            Some(self.k.wysylane.clone()),
            marka,
            Some(self.k.sejf_kart.clone()),
            Some(self.k.sejf_hasel.clone()),
        );
        if let Err(e) = Sterownik::start(&st) {
            let _ = b.zamknij(10.0);
            return Err(BladUslugi::Runtime(e.tekst));
        }
        *self.przegl.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&b));
        *self.sterownik.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&st));
        let wej = self
            .wejscie
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(wej) = wej {
            wej.ustaw_sterownik(Some(Arc::clone(&st)));
        }
        let produkt = st.stan().produkt.clone();
        let pid_tekst = match b.pid() {
            Some(pid) => pid.to_string(),
            None => "None".to_owned(),
        };
        let tryb = if self.okno() {
            "okno widoczne"
        } else {
            "w tle"
        };
        let piaskownica = if self.bez_piaskownicy.load(Ordering::SeqCst) {
            ", BEZ piaskownicy"
        } else {
            ""
        };
        proces::log(format!(
            "przeglądarka: {produkt} (pid {pid_tekst}), {tryb}{piaskownica}"
        ));
        Ok(())
    }

    fn zatrzymaj_przegladarke(&self) -> Vec<Value> {
        let wej = self
            .wejscie
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(wej) = wej {
            wej.ustaw_sterownik(None);
        }
        let b = self.przegl.lock().unwrap_or_else(|e| e.into_inner()).take();
        let st = self
            .sterownik
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let karty = match st.as_ref() {
            Some(st) => st.karty(),
            None => Vec::new(),
        };
        if let Some(b) = b {
            let _ = b.zamknij(10.0);
        }
        karty
    }

    fn przywroc_karty(&self, karty: Vec<Value>, skad: &str) {
        let st = match self
            .sterownik
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(st) => st,
            None => return,
        };
        if karty.is_empty() {
            return;
        }
        let skad = skad.to_owned();
        let _ = thread::Builder::new()
            .name("przywroc-karty".to_owned())
            .spawn(move || {
                let ile = st.przywroc(&karty);
                proces::log(format!(
                    "karty sprzed {skad}: {ile} z {} otwarte z powrotem (zalogowania z profilu)",
                    karty.len()
                ));
            });
    }

    fn zapisz_karty(&self, karty: &[Value]) {
        if karty.is_empty() {
            return;
        }
        let mut obj = Map::new();
        obj.insert("zapisano".to_owned(), json!(czas_epoch()));
        obj.insert("karty".to_owned(), Value::Array(karty.to_vec()));
        let tekst = format!("{}\n", dumps(&Value::Object(obj), false, false, None));
        if let Err(e) = przenosne::zapisz_atomowo(&self.k.karty, tekst.as_bytes(), Some(0o600), 20) {
            proces::log(format!(
                "karty: nie zapisałem kart przed zatrzymaniem ({e})"
            ));
        }
    }

    fn karty_sprzed_restartu(&self) -> Vec<Value> {
        let plik = &self.k.karty;
        let dane = wczytaj_json(plik);
        let _ = std::fs::remove_file(plik);
        let karty = match dane.get("karty") {
            Some(Value::Array(lista)) => lista.clone(),
            _ => return Vec::new(),
        };
        let zapisano = match dane.get("zapisano") {
            Some(Value::Number(n)) => n.as_f64(),
            Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        };
        let Some(zapisano) = zapisano else {
            return Vec::new();
        };
        if czas_epoch() - zapisano > PRZYWROC_DO {
            return Vec::new();
        }
        karty
    }

    fn samotest_przegladarki(&self) -> Result<Value, BladUslugi> {
        let statystyki = match self
            .proxy
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
        {
            Some(proxy) => proxy.statystyki.clone(),
            None => return Err(BladUslugi::Runtime("brak proxy".to_owned())),
        };
        let przegl = match self
            .przegl
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(przegl) => przegl,
            None => return Err(BladUslugi::Runtime("brak przeglądarki".to_owned())),
        };
        let przed = statystyki.zablokowane();
        let cel = przegl
            .wyslij(
                "Target.createTarget",
                json!({"url": format!("https://127.0.0.1:{}/jarvo-samotest", self.port_panelu)}),
                None,
                None,
            )
            .map_err(|e| BladUslugi::Runtime(proces::tekst_cdp(&e)))?;
        let koniec = czas() + 15.0;
        while czas() < koniec && statystyki.zablokowane() == przed {
            thread::sleep(Duration::from_millis(100));
        }
        let target_id = cel
            .get("targetId")
            .cloned()
            .ok_or_else(|| BladUslugi::Runtime("targetId".to_owned()))?;
        let _ = przegl.wyslij(
            "Target.closeTarget",
            json!({"targetId": target_id}),
            None,
            Some(5.0),
        );
        let cel_tekst = format!("127.0.0.1:{}", self.port_panelu);
        let ok = statystyki
            .ostatnie()
            .iter()
            .any(|(_, c, _)| c.as_str() == cel_tekst.as_str());
        Ok(json!({
            "ok": ok,
            "cel": format!("https://127.0.0.1:{}/", self.port_panelu)
        }))
    }

    // ------------------------------------------------------------------ polecenia właściciela (kanał ster)

    fn polecenie(&self, co: &str, p: &Value) -> Value {
        if co == "stan" {
            return self.stan();
        }
        if co == "stop" {
            self.stop.store(true, Ordering::SeqCst);
            return json!({"ok": true, "stop": true});
        }
        let slot = Arc::new((Mutex::new(None::<Value>), Condvar::new()));
        {
            let mut zadania = self.zadania.lock().unwrap_or_else(|e| e.into_inner());
            zadania.push(Zadanie {
                co: co.to_owned(),
                p: p.clone(),
                wynik: Arc::clone(&slot),
            });
        }
        let (lock, cv) = &*slot;
        let mut guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        let deadline = Instant::now() + Duration::from_secs(90);
        loop {
            if let Some(v) = guard.take() {
                return if prawdziwa(&v) {
                    v
                } else {
                    json!({"ok": true})
                };
            }
            let teraz = Instant::now();
            if teraz >= deadline {
                return json!({"ok": false, "blad": format!("{co}: usługa nie skończyła w 90 s")});
            }
            let (g, _) = cv
                .wait_timeout(guard, deadline - teraz)
                .unwrap_or_else(|e| e.into_inner());
            guard = g;
        }
    }

    fn wykonaj(&self, co: &str, p: &Value) -> Result<Value, BladUslugi> {
        match co {
            "okno" => {
                let okno = p.get("okno").map(prawdziwa).unwrap_or(false);
                self.okno.store(okno, Ordering::SeqCst);
                let _ = zapisz_ustawienia(&self.u, okno)?;
                let karty = self.zatrzymaj_przegladarke();
                self.uruchom_przegladarke()?;
                self.przywroc_karty(karty, "zmiany okna");
                Ok(json!({"ok": true, "okno": okno}))
            }
            "restart" => {
                let karty = self.zatrzymaj_przegladarke();
                self.uruchom_przegladarke()?;
                self.przywroc_karty(karty, "restartu przeglądarki");
                Ok(json!({"ok": true}))
            }
            "wyczysc" => {
                let _ = self.zatrzymaj_przegladarke();
                for sciezka in [&self.k.profil, &self.k.pobrane, &self.k.wysylane] {
                    let _ = std::fs::remove_dir_all(sciezka);
                }
                self.uruchom_przegladarke()?;
                Ok(json!({"ok": true, "wyczyszczone": ["profil", "pobrane", "wysylane"]}))
            }
            _ => Ok(json!({"ok": false, "blad": format!("nieznane polecenie {co}")})),
        }
    }

    fn stan(&self) -> Value {
        let st = self
            .sterownik
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let przegl = self.przegl.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let (produkt, pobrania) = match st.as_ref() {
            Some(st) => {
                let g = st.stan();
                let pobrania = if g.statystyki.is_object() {
                    g.statystyki.clone()
                } else {
                    json!({})
                };
                (Value::String(g.produkt.clone()), pobrania)
            }
            None => (Value::Null, json!({})),
        };
        let okna = st.as_ref().map(|st| st.okna().len()).unwrap_or(0);
        let podglad = st
            .as_ref()
            .map(|st| st.podglad_wlaczony())
            .unwrap_or(false);
        let (proxy_port, filtr) = match self.proxy.lock().unwrap_or_else(|e| e.into_inner()).as_ref() {
            Some(proxy) => (json!(proxy.port), proxy.statystyki.slownik()),
            None => (Value::Null, json!({})),
        };
        let pid_przegl = match przegl.as_ref().and_then(|p| p.pid()) {
            Some(pid) => json!(pid),
            None => Value::Null,
        };
        let dziala = przegl.as_ref().map(|p| p.dziala()).unwrap_or(false);
        let samotest = self
            .samotest
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let postoj = self
            .postoj
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
            .map(Value::String)
            .unwrap_or(Value::Null);
        json!({
            "pid": std::process::id(),
            "od": self.od.clone(),
            "okno": self.okno(),
            "program": self.program.clone(),
            "przegladarka": produkt,
            "pid_przegladarki": pid_przegl,
            "dziala": dziala,
            "proxy": proxy_port,
            "filtr": filtr,
            "pobrania": pobrania,
            "okna": okna,
            "podglad": podglad,
            "piaskownica": !self.bez_piaskownicy.load(Ordering::SeqCst),
            "samotest": samotest,
            "restarty": self.restarty.load(Ordering::SeqCst),
            "strona_testowa": self.strona_testowa.is_some(),
            "postoj": postoj
        })
    }

    fn zapisz_stan(&self) {
        let mut dane = self.stan();
        let cua = match kanal::adres(&self.u.root, "cua") {
            Ok(s) => s,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                String::new()
            }
        };
        let ster = match kanal::adres(&self.u.root, "ster") {
            Ok(s) => s,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                String::new()
            }
        };
        if let Some(obj) = dane.as_object_mut() {
            obj.insert("cua".to_owned(), Value::String(cua));
            obj.insert("ster".to_owned(), Value::String(ster));
            obj.insert("zapisano".to_owned(), Value::String(proces::czas_iso()));
        }
        let tekst = format!("{}\n", dumps(&dane, false, false, Some(2)));
        if let Err(e) = przenosne::zapisz_atomowo(&self.k.usluga, tekst.as_bytes(), None, 20) {
            proces::log(format!("BŁĄD: zapis stanu: {e}"));
        }
    }

    // ------------------------------------------------------------------ cykl życia

    fn uruchom(self: &Arc<Self>) -> i32 {
        if let Err(e) = std::fs::create_dir_all(&self.k.stan) {
            proces::log(format!(
                "BŁĄD: {}",
                jarvo_rdzen::Blad::systemu(e, &self.k.stan)
            ));
            return KOD_BLAD;
        }
        if let Err(e) = przenosne::chron(&self.k.stan, Some(true)) {
            proces::log(format!("ochrona katalogu stanu: {e}"));
        }
        let zamek_plik = przenosne::Zamek::new(&self.k.blokada, false);
        let blokada = match self.zajmij(&zamek_plik) {
            Ok(Some(blokada)) => blokada,
            Ok(None) => {
                proces::log("usługa Komputera już działa dla tego korzenia");
                return KOD_BLAD;
            }
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        let sprzatanie = Sprzatanie(&**self);
        let wynik = self.uruchom_pod_blokada();
        drop(sprzatanie);
        let _ = blokada.zwolnij();
        wynik
    }

    fn zajmij(
        &self,
        zamek_plik: &przenosne::Zamek,
    ) -> Result<Option<przenosne::Blokada>, jarvo_rdzen::Blad> {
        match zamek_plik.zajmij(&mut || Ok(())) {
            Ok(blokada) => return Ok(Some(blokada)),
            Err(e) => {
                if przenosne::zajety(&e) {
                    if !self.zastap {
                        return Ok(None);
                    }
                } else {
                    return Err(e);
                }
            }
        }
        proces::log(
            "usługa Komputera już działa dla tego korzenia poza nadzorcą: proszę ją o koniec i zastępuję",
        );
        match przenosne::czytaj_tekst(&self.k.token, Kodowanie::Utf8, 10) {
            Ok(tekst) => {
                let token = system::py_strip(&tekst).to_owned();
                let wynik = (|| -> Result<Value, jarvo_rdzen::Blad> {
                    let adres = kanal::adres(&self.u.root, "ster")?;
                    let polecenie = json!({"polecenie": "stop", "token": token});
                    kanal::zapytaj(
                        &adres,
                        &polecenie,
                        10.0,
                        pid_uslugi_i64(&self.u.root),
                        1 << 20,
                        &mut || Ok(()),
                    )
                })();
                if let Err(e) = wynik {
                    proces::log(format!(
                        "poprzednia usługa nie przyjęła polecenia stop ({e})"
                    ));
                }
            }
            Err(e) => proces::log(format!(
                "poprzednia usługa nie przyjęła polecenia stop ({e})"
            )),
        }
        let koniec = czas() + CZAS_ZASTAPIENIA;
        while czas() < koniec && !self.stop.load(Ordering::SeqCst) {
            match zamek_plik.zajmij(&mut || Ok(())) {
                Ok(blokada) => return Ok(Some(blokada)),
                Err(e) if przenosne::zajety(&e) => {
                    czekaj_stop(&self.stop, 0.5);
                }
                Err(e) => return Err(e),
            }
        }
        Ok(None)
    }

    fn uruchom_pod_blokada(self: &Arc<Self>) -> i32 {
        let token = match proces::token_urlsafe(32) {
            Ok(token) => token,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        if let Err(e) = przenosne::zapisz_atomowo(&self.k.token, token.as_bytes(), Some(0o600), 20) {
            proces::log(format!("BŁĄD: {e}"));
            return KOD_BLAD;
        }
        if let Err(e) = przenosne::chron(&self.k.token, Some(false)) {
            proces::log(format!("BŁĄD: {e}"));
            return KOD_BLAD;
        }
        let port_proxy = match u16::try_from(self.port_proxy) {
            Ok(port) => port,
            Err(_) => {
                proces::log(format!(
                    "BŁĄD: proxy Komputera: port must be 0-65535, not {}",
                    self.port_proxy
                ));
                return KOD_BLAD;
            }
        };
        let dane = self.u.dane.clone();
        let port_panelu = self.port_panelu;
        let log_proxy: Arc<dyn Fn(&str) + Send + Sync> =
            Arc::new(|tekst: &str| proces::log(tekst));
        let podglad_proxy: Arc<dyn Fn() -> Option<u16> + Send + Sync> =
            Arc::new(move || port_podgladu(&dane, port_panelu));
        let opcje = OpcjeProxy {
            filtr: None,
            host: "127.0.0.1".to_owned(),
            port: port_proxy,
            log: Some(log_proxy),
            rozwiaz: None,
            panel: Some(port_panelu),
            podglad: Some(podglad_proxy),
        };
        let mut proxy = Proxy::nowy(opcje);
        let port = match proxy.start() {
            Ok(port) => port,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        *self.proxy.lock().unwrap_or_else(|e| e.into_inner()) = Some(proxy);
        let test = filtr::samotest(port, port_panelu);
        let test_ok = test.get("ok").map(prawdziwa).unwrap_or(false);
        let cele_len = test
            .get("cele")
            .and_then(Value::as_array)
            .map(|cele| cele.len())
            .unwrap_or(0);
        if !test_ok {
            let zle: Vec<String> = test
                .get("cele")
                .and_then(Value::as_array)
                .map(|cele| {
                    cele.iter()
                        .filter_map(|c| {
                            let kod = c.get("kod").unwrap_or(&Value::Null);
                            if kod != &json!(403) {
                                Some(
                                    c.get("cel")
                                        .and_then(Value::as_str)
                                        .unwrap_or("")
                                        .to_owned(),
                                )
                            } else {
                                None
                            }
                        })
                        .collect()
                })
                .unwrap_or_default();
            *self.samotest.lock().unwrap_or_else(|e| e.into_inner()) = json!({"filtr": test});
            proces::log(format!(
                "BŁĄD: filtr ruchu przepuścił albo nie odpowiedział dla {}: Komputer nie wstaje",
                zle.join(", ")
            ));
            return KOD_FILTR;
        }
        *self.samotest.lock().unwrap_or_else(|e| e.into_inner()) = json!({"filtr": test});
        proces::log(format!(
            "filtr ruchu: proxy 127.0.0.1:{port}, samotest {cele_len} adresów zakazanych: odrzucone"
        ));
        if let Err(e) = self.uruchom_przegladarke() {
            proces::log(format!("BŁĄD: {e}"));
            return KOD_BLAD;
        }
        let test_b = match self.samotest_przegladarki() {
            Ok(test_b) => test_b,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        let ok_b = test_b.get("ok").map(prawdziwa).unwrap_or(false);
        {
            let mut sam = self.samotest.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(obj) = sam.as_object_mut() {
                obj.insert("przegladarka".to_owned(), test_b);
            }
        }
        if !ok_b {
            proces::log(
                "BŁĄD: przeglądarka nie poszła przez filtr ruchu do panelu Jarva: Komputer nie wstaje",
            );
            return KOD_FILTR;
        }
        proces::log("filtr ruchu: przeglądarka idzie przez proxy (adres panelu Jarva odrzucony)");
        let slabe = Arc::downgrade(self);
        let polecenie_uslugi: Arc<dyn Fn(&str, &Value) -> Value + Send + Sync> =
            Arc::new(move |co: &str, p: &Value| match slabe.upgrade() {
                Some(usluga) => usluga.polecenie(co, p),
                None => json!({"ok": false, "blad": "brak usługi"}),
            });
        let wejscie = Wejscie::nowe(
            self.k.dane.clone(),
            token,
            polecenie_uslugi,
            Some(self.u.dane.clone()),
        );
        let st = self
            .sterownik
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        wejscie.ustaw_sterownik(st);
        *self.wejscie.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&wejscie));
        let adres_ster = match kanal::adres(&self.u.root, "ster") {
            Ok(adres) => adres,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        let adres_cua = match kanal::adres(&self.u.root, "cua") {
            Ok(adres) => adres,
            Err(e) => {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
        };
        for (nazwa, adres) in [("ster", adres_ster.clone()), ("cua", adres_cua.clone())] {
            let wej = Arc::clone(&wejscie);
            let obsluga: Arc<dyn Fn(Strumien) + Send + Sync> = if nazwa == "ster" {
                Arc::new(move |strumien: Strumien| {
                    Wejscie::obsluz_ster(&wej, strumien);
                })
            } else {
                Arc::new(move |strumien: Strumien| {
                    Wejscie::obsluz_cua(&wej, strumien);
                })
            };
            let serwer = kanaly::Serwer::nowy(adres, obsluga, nazwa);
            if let Err(e) = kanaly::Serwer::start(&serwer) {
                proces::log(format!("BŁĄD: {e}"));
                return KOD_BLAD;
            }
            self.serwery
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .push(serwer);
        }
        self.zapisz_stan();
        let wstrzymane = wejscie
            .stan()
            .get("wstrzymane")
            .map(prawdziwa)
            .unwrap_or(false);
        proces::log(format!(
            "gotowe: kanały {adres_cua} i {adres_ster}, pauza {}",
            if wstrzymane { "tak" } else { "nie" }
        ));
        let karty = self.karty_sprzed_restartu();
        if !karty.is_empty() {
            *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner()) =
                Some(czas() + POSTOJ_PO_PRZYWROCENIU - POSTOJ_PO);
            self.przywroc_karty(karty, "zatrzymania usługi");
        }
        self.petla()
    }

    fn petla(&self) -> i32 {
        let mut przerwa = 2.0_f64;
        let mut ostatni_zapis = czas();
        while !self.stop.load(Ordering::SeqCst) {
            czekaj_stop(&self.stop, 0.25);
            let zadania = {
                let mut zadania = self.zadania.lock().unwrap_or_else(|e| e.into_inner());
                std::mem::take(&mut *zadania)
            };
            for zadanie in zadania {
                let wynik = match self.wykonaj(&zadanie.co, &zadanie.p) {
                    Ok(v) => v,
                    Err(e) => json!({
                        "ok": false,
                        "blad": format!("{}: {}: {}", zadanie.co, e.typ(), e)
                    }),
                };
                {
                    let (lock, cv) = &*zadanie.wynik;
                    let mut g = lock.lock().unwrap_or_else(|e| e.into_inner());
                    *g = Some(wynik);
                    drop(g);
                    cv.notify_all();
                }
                self.zapisz_stan();
            }
            let st = self
                .sterownik
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .clone();
            if let Some(st) = st {
                st.podglad_bezczynny();
                self.postoj(czas());
            }
            let przegl = self.przegl.lock().unwrap_or_else(|e| e.into_inner()).clone();
            if let Some(przegl) = przegl {
                if !przegl.dziala() && !self.stop.load(Ordering::SeqCst) {
                    proces::log(format!(
                        "przeglądarka Jarva skończyła pracę; start od nowa za {} s",
                        proces::format_g(przerwa)
                    ));
                    let powtorna = przerwa > 2.0;
                    czekaj_stop(&self.stop, przerwa);
                    przerwa = (przerwa * 2.0).min(60.0);
                    let karty = self.zatrzymaj_przegladarke();
                    match self.uruchom_przegladarke() {
                        Ok(()) => {
                            self.restarty.fetch_add(1, Ordering::SeqCst);
                            if !powtorna {
                                self.przywroc_karty(karty, "padnięcia przeglądarki");
                            }
                        }
                        Err(e) => proces::log(format!("przeglądarka nie wstała: {e}")),
                    }
                    self.zapisz_stan();
                }
            }
            if czas() - ostatni_zapis > 30.0 {
                przerwa = 2.0_f64.max(przerwa / 2.0);
                self.zapisz_stan();
                ostatni_zapis = czas();
            }
        }
        proces::log("zatrzymanie");
        0
    }

    fn postoj(&self, teraz: f64) {
        let st = match self
            .sterownik
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(st) => st,
            None => return,
        };
        let wej = match self
            .wejscie
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone()
        {
            Some(wej) => wej,
            None => return,
        };
        if wej.w_uzyciu(CISZA_SESJI, teraz) || st.podglad_wlaczony() {
            *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner()) = None;
            *self.postoj.lock().unwrap_or_else(|e| e.into_inner()) = None;
            return;
        }
        let wolny = *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner());
        if wolny.is_none() {
            *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner()) = Some(teraz);
        }
        let fokus = *self
            .fokus_sprawdzony
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if teraz - fokus >= CO_ILE_FOKUS {
            *self
                .fokus_sprawdzony
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = teraz;
            if st.wlasciciel_przy_oknie() {
                *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner()) = Some(teraz);
                *self.postoj.lock().unwrap_or_else(|e| e.into_inner()) = None;
            }
        }
        let wolny_od = self
            .wolny_od
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .unwrap_or(teraz);
        if teraz - wolny_od < POSTOJ_PO {
            return;
        }
        *self.wolny_od.lock().unwrap_or_else(|e| e.into_inner()) = Some(teraz);
        let ile = st.zaparkuj();
        if ile > 0 {
            *self.postoj.lock().unwrap_or_else(|e| e.into_inner()) = Some(proces::czas_iso());
            proces::log(format!(
                "postój: nikt nie korzysta z ekranu od {} s, kart na pustej stronie: {} \
                 (zalogowania zostają, strona wraca przez Wstecz)",
                proces::format_g(POSTOJ_PO),
                ile
            ));
            wej.zapisz(json!({"narzedzie": "usluga", "decyzja": "postoj", "karty": ile}));
            self.zapisz_stan();
        }
    }

    fn sprzatnij(&self) {
        let serwery = {
            let mut serwery = self.serwery.lock().unwrap_or_else(|e| e.into_inner());
            std::mem::take(&mut *serwery)
        };
        for serwer in serwery {
            serwer.zamknij();
        }
        let karty = self.zatrzymaj_przegladarke();
        self.zapisz_karty(&karty);
        let _ = self
            .wejscie
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .take();
        let proxy = self.proxy.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(mut proxy) = proxy {
            proxy.zatrzymaj();
        }
        let _ = std::fs::remove_file(&self.k.usluga);
        let _ = std::fs::remove_file(&self.k.token);
    }
}

fn print_pomoc() {
    print!("{POMOC}");
    let _ = std::io::stdout().flush();
}

fn blad_argparse(komunikat: &str) -> i32 {
    eprintln!("{UZYCIE}");
    eprintln!("komputer-usluga: error: {komunikat}");
    2
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    if let Some((cala, ulamek)) = reszta.split_once('.') {
        return !cala.is_empty()
            && !ulamek.is_empty()
            && cala.bytes().all(|b| b.is_ascii_digit())
            && ulamek.bytes().all(|b| b.is_ascii_digit());
    }
    false
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s != "-" && !liczba_ujemna(s)
}

#[derive(Debug)]
struct Opcje {
    korzen: Option<String>,
    okno: Option<bool>,
    strona_testowa: Option<String>,
    przegladarka: Option<String>,
    zastap: bool,
    port_proxy: i64,
}

fn parsuj_argumenty(args: &[String]) -> Result<Opcje, i32> {
    let domyslny_port: i64 = match std::env::var_os("JARVO_KOMPUTER_PORT_PROXY") {
        Some(wartosc) if !wartosc.is_empty() => {
            let tekst = wartosc.to_string_lossy();
            match int_py_i64(&tekst) {
                Some(n) => n,
                None => {
                    eprintln!(
                        "ValueError: invalid literal for int() with base 10: {}",
                        system::repr_napisu(&tekst)
                    );
                    return Err(1);
                }
            }
        }
        _ => 0,
    };
    let mut opcje = Opcje {
        korzen: None,
        okno: None,
        strona_testowa: None,
        przegladarka: None,
        zastap: false,
        port_proxy: domyslny_port,
    };
    let mut grupa: Option<&'static str> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        i += 1;
        if arg == "--" {
            extras.push(arg.clone());
            extras.extend(args[i..].iter().cloned());
            break;
        }
        if arg.starts_with("-h") && !arg.starts_with("--") {
            print_pomoc();
            return Err(0);
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wartosc_wlasna) = match arg.split_once('=') {
                Some((n, w)) => (n.to_owned(), Some(w.to_owned())),
                None => (arg.clone(), None),
            };
            let kandydaci: Vec<&'static str> = DLUGIE
                .iter()
                .copied()
                .filter(|o| o.starts_with(nazwa.as_str()))
                .collect();
            let wybrana: Option<&'static str> = if DLUGIE.contains(&nazwa.as_str()) {
                DLUGIE.iter().copied().find(|o| *o == nazwa.as_str())
            } else if kandydaci.len() == 1 {
                Some(kandydaci[0])
            } else if kandydaci.len() > 1 {
                let lista = kandydaci.join(", ");
                return Err(blad_argparse(&format!(
                    "ambiguous option: {nazwa} could match {lista}"
                )));
            } else {
                None
            };
            let Some(wybrana) = wybrana else {
                extras.push(arg.clone());
                continue;
            };
            match wybrana {
                "--help" => {
                    if let Some(w) = wartosc_wlasna {
                        return Err(blad_argparse(&format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(&w)
                        )));
                    }
                    print_pomoc();
                    return Err(0);
                }
                "--okno" | "--w-tle" => {
                    if let Some(w) = wartosc_wlasna {
                        return Err(blad_argparse(&format!(
                            "argument {wybrana}: ignored explicit argument {}",
                            system::repr_napisu(&w)
                        )));
                    }
                    if let Some(poprzednia) = grupa {
                        if poprzednia != wybrana {
                            return Err(blad_argparse(&format!(
                                "argument {wybrana}: not allowed with argument {poprzednia}"
                            )));
                        }
                    } else {
                        grupa = Some(wybrana);
                    }
                    opcje.okno = Some(wybrana == "--okno");
                }
                "--zastap" => {
                    if let Some(w) = wartosc_wlasna {
                        return Err(blad_argparse(&format!(
                            "argument {wybrana}: ignored explicit argument {}",
                            system::repr_napisu(&w)
                        )));
                    }
                    opcje.zastap = true;
                }
                "--korzen" | "--strona-testowa" | "--przegladarka" | "--port-proxy" => {
                    let wartosc = match wartosc_wlasna {
                        Some(w) => w,
                        None => {
                            if i >= args.len() || wyglada_na_opcje(&args[i]) {
                                return Err(blad_argparse(&format!(
                                    "argument {wybrana}: expected one argument"
                                )));
                            }
                            let w = args[i].clone();
                            i += 1;
                            w
                        }
                    };
                    match wybrana {
                        "--korzen" => opcje.korzen = Some(wartosc),
                        "--strona-testowa" => opcje.strona_testowa = Some(wartosc),
                        "--przegladarka" => opcje.przegladarka = Some(wartosc),
                        "--port-proxy" => match int_py_i64(&wartosc) {
                            Some(n) => opcje.port_proxy = n,
                            None => {
                                return Err(blad_argparse(&format!(
                                    "argument --port-proxy: invalid int value: {}",
                                    system::repr_napisu(&wartosc)
                                )))
                            }
                        },
                        _ => {}
                    }
                }
                _ => {}
            }
            continue;
        }
        extras.push(arg.clone());
    }
    if !extras.is_empty() {
        return Err(blad_argparse(&format!(
            "unrecognized arguments: {}",
            extras.join(" ")
        )));
    }
    Ok(opcje)
}

/// `jarvo-komputer usluga ...`: `args` bez nazwy programu i bez słowa `usluga`.
pub(crate) fn main(args: &[String]) -> i32 {
    let opcje = match parsuj_argumenty(args) {
        Ok(opcje) => opcje,
        Err(kod) => return kod,
    };
    if let Some(korzen) = opcje.korzen.as_deref().filter(|s| !s.is_empty()) {
        let pelna = system::abspath(OsStr::new(korzen)).unwrap_or_else(|_| PathBuf::from(korzen));
        // SAFETY: usługa startuje przed utworzeniem wątków i to jedyny zapis JARVO_ROOT w tym procesie.
        unsafe {
            std::env::set_var("JARVO_ROOT", pelna.as_os_str());
        }
    }
    let u = match sciezki::uklad(&Proces) {
        Ok(u) => u,
        Err(e) => {
            proces::log(format!("BŁĄD: {e}"));
            return KOD_BLAD;
        }
    };
    let ust = ustawienia(&u);
    let program = match opcje.przegladarka.as_deref().filter(|s| !s.is_empty()) {
        Some(program) => Some(program.to_owned()),
        None => {
            let ot: &dyn Otoczenie = &Proces;
            przegladarka::program(Some(ot), Some(&ust))
        }
    };
    let program = match program {
        Some(program) if !program.is_empty() && Path::new(program.as_str()).is_file() => program,
        _ => {
            proces::log(format!(
                "BŁĄD: nie ma przeglądarki Jarva. {}",
                chrome::brak(None, None)
            ));
            return KOD_BLAD;
        }
    };
    let okno = match opcje.okno {
        Some(okno) => okno,
        None => ust.get("okno").map(prawdziwa).unwrap_or(false),
    };
    let port_val: Option<Value> =
        if let Some(s) = std::env::var_os("JARVO_PANEL_PORT").filter(|v| !v.is_empty()) {
            Some(Value::String(s.to_string_lossy().into_owned()))
        } else {
            let globalne = wczytaj_json(&u.stan.join("ustawienia.json"));
            match globalne.get("JARVO_PANEL_PORT") {
                Some(v) if prawdziwa(v) => Some(v.clone()),
                _ => None,
            }
        };
    let port_panelu_i64 = match port_val {
        Some(v) => match int_z_value(&v) {
            Some(n) => n,
            None => {
                proces::log("BŁĄD: zły port panelu".to_owned());
                return KOD_BLAD;
            }
        },
        None => i64::from(PORT_PANELU),
    };
    let port_panelu = match u16::try_from(port_panelu_i64) {
        Ok(port) => port,
        Err(_) => {
            proces::log(format!("BŁĄD: port panelu poza zakresem: {port_panelu_i64}"));
            return KOD_BLAD;
        }
    };
    let strona: Option<PathBuf> =
        if let Some(s) = opcje.strona_testowa.as_deref().filter(|s| !s.is_empty()) {
            Some(PathBuf::from(s))
        } else {
            match ust.get("strona_testowa") {
                Some(Value::String(s)) if !s.is_empty() => Some(PathBuf::from(s.as_str())),
                Some(v) if prawdziwa(v) => {
                    proces::log("BŁĄD: strona_testowa musi być ścieżką".to_owned());
                    return KOD_BLAD;
                }
                _ => None,
            }
        };
    let strona = strona.map(|p| system::realpath(p.as_os_str()).unwrap_or(p));
    let usluga = Usluga::nowy(
        u,
        program,
        okno,
        strona,
        port_panelu,
        opcje.port_proxy,
        opcje.zastap,
    );
    let sygnaly = Sygnaly::zainstaluj(Arc::clone(&usluga.stop));
    let wynik = Usluga::uruchom(&usluga);
    drop(sygnaly);
    wynik
}
