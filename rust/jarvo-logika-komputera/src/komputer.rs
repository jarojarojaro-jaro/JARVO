//! Polecenie `jarvo komputer` natywnie (docs/NATYWNIE.md N13, J01, J09, J11, J12): przeglądarka Jarva.
//!
//! Logika bez Pythona i bez zależności od modułów Pythona: ustawienia Komputera, stan usługi z kanału `ster`,
//! nadzorca przez kanał (wykonanie w skrzyni `jarvo-komputer`), bramka `jarvo-cua` dla Hermesa, karty w sejfie
//! konfiguracji (`karty/NAZWA.json`, 0600) i hasła kont w sejfie Komputera (`hasla/*.json`). Wyrocznia: c69cbc2b.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wartosc_cyfry, wczytaj_json};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, tekst_sciezki, wzgledna};
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_fundament::{Prawa, usun_drzewo};
use jarvo_logika_instalacji::chrome;
use jarvo_logika_instalacji::nadzorca::fmt_g;
use jarvo_logika_instalacji::srodowisko;

pub(crate) const CZAS_STARTU: f64 = 120.0;
pub(crate) const CZAS_STOPU: f64 = 40.0;
pub(crate) const LOG: &str = "komputer.log";
pub(crate) const ZMIENNE_EKRANU: [&str; 3] = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"];
pub(crate) const PIN_CFT: [&str; 3] = ["chrome", "wersja", "sha256"];
pub(crate) const ZMIENNA_PROBY: &str = "JARVO_KOMPUTER_CHROME_PROBA";

static WAZNOSC_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(0?[1-9]|1[0-2]) ?/ ?(20\d{2}|\d{2})").expect("wzorzec ważności karty"));
static WAZNOSC_PELNA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(0?[1-9]|1[0-2]) ?/ ?(20\d{2}|\d{2})\z").expect("wzorzec pełnej ważności"));
static KLUCZ_NUMERU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)KART|CARD|NUMER|PAN").expect("wzorzec klucza numeru"));
static KLUCZ_CVC: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)CVC|CVV|CSC|CVN|KOD_?BEZP|SECURITY").expect("wzorzec klucza CVC"));
static KLUCZ_WAZNOSCI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)WAZN|WAŻN|EXP|VALID|DATA").expect("wzorzec klucza ważności"));
static KLUCZ_MIESIACA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)MIES|MONTH").expect("wzorzec klucza miesiąca"));
static KLUCZ_ROKU: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)ROK|YEAR").expect("wzorzec klucza roku"));
static KLUCZ_IMIENIA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)IMIE|IMIĘ|NAZWISK|HOLDER|POSIADACZ|WLASCICIEL|WŁAŚCICIEL|NAME.?ON.?CARD|FULL.?NAME")
        .expect("wzorzec klucza imienia")
});
static MIESIAC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(?:0?[1-9]|1[0-2])\z").expect("wzorzec miesiąca"));
static ROK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A(?:20\d{2}|\d{2})\z").expect("wzorzec roku"));
static CVC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\A\d{3,4}\z").expect("wzorzec CVC"));
static IMIE_WZOR: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\A[\p{L}\p{Nl}\p{No}]+(?:[ .'-]+[\p{L}\p{Nl}\p{No}]+)+\z").expect("wzorzec imienia na karcie")
});
static NAZWA_WPISU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[a-z0-9][a-z0-9_-]{0,63}\z").expect("wzorzec nazwy wpisu"));
static KARTA_WPROWADZANA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A(\d{1,2}) ?/ ?(\d{2}|\d{4})\z").expect("wzorzec ważności wprowadzanej karty"));
static NUMER_WPROWADZANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\d{12,19}\z").expect("wzorzec numeru karty"));

const DLUGOSCI_NUMERU: [usize; 7] = [16, 15, 19, 14, 13, 17, 18];

/// Zależności systemowe polecenia (wykonanie w skrzyni `jarvo-komputer`).
pub trait Zaleznosci {
    fn env(&self) -> HashMap<String, String>;
    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad>;
    fn zegar(&self) -> f64;
    fn czekaj(&self, sekundy: f64) -> Result<(), Blad>;
    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, Blad>;
    fn zyje(&self, pid: Option<i64>) -> bool;
    fn wypisz(&self, tekst: &str);
    fn wypisz_blad(&self, tekst: &str);
    fn czy_tty(&self) -> bool;
    fn czytaj_linie(&self) -> String;
    fn getpass(&self, napis: &str) -> String;
    fn input(&self, napis: &str) -> String;
    fn kanal_pid_uslugi(&self, u: &Uklad) -> Option<i64>;
    fn kanal_zapytaj(&self, u: &Uklad, polecenie: &Value, czas: f64) -> Result<Value, String>;
    fn nadzorca_usluga(&self, u: &Uklad) -> Option<Value>;
    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), String>;
}

/// Katalogi Komputera (stan i dane przeżywają aktualizacje).
#[derive(Debug, Clone)]
pub(crate) struct Katalogi {
    pub stan: PathBuf,
    pub dane: PathBuf,
    pub ustawienia: PathBuf,
    pub usluga: PathBuf,
    pub token: PathBuf,
    pub profil: PathBuf,
    pub pobrane: PathBuf,
    pub wysylane: PathBuf,
    pub dziennik: PathBuf,
    pub pauza: PathBuf,
    pub log: PathBuf,
}

pub(crate) fn katalogi(u: &Uklad) -> Katalogi {
    let stan = u.stan.join("komputer");
    let dane = u.jarvo_dane().join("komputer");
    Katalogi {
        ustawienia: stan.join("ustawienia.json"),
        usluga: stan.join("usluga.json"),
        token: stan.join("wlasciciel.klucz"),
        profil: dane.join("profil"),
        pobrane: dane.join("pobrane"),
        wysylane: dane.join("wysylane"),
        dziennik: dane.join("dziennik.jsonl"),
        pauza: dane.join("pauza"),
        log: u.logi.join(LOG),
        stan,
        dane,
    }
}

pub(crate) fn ustawienia(u: &Uklad) -> Value {
    wczytaj_json(&katalogi(u).ustawienia)
}

/// Dopisuje `zmiany` do ustawień; wartość `None` usuwa klucz.
pub(crate) fn zapisz_ustawienia(u: &Uklad, zmiany: &[(String, Option<Value>)]) -> Result<Value, Blad> {
    let biezace = ustawienia(u);
    let mut mapa = match biezace {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    };
    for (klucz, wartosc) in zmiany {
        match wartosc {
            None => {
                mapa.remove(klucz);
            }
            Some(wartosc) => {
                mapa.insert(klucz.clone(), wartosc.clone());
            }
        }
    }
    mapa.retain(|_, wartosc| !wartosc.is_null());
    let wartosc = Value::Object(mapa);
    let tekst = format!("{}\n", dumps(&wartosc, false, false, Some(2)));
    przenosne::zapisz_atomowo(&katalogi(u).ustawienia, tekst.as_bytes(), None, 20)?;
    Ok(wartosc)
}

fn zmiana(klucz: &str, wartosc: Option<Value>) -> (String, Option<Value>) {
    (klucz.to_owned(), wartosc)
}

fn zmiany_pin_cft() -> Vec<(String, Option<Value>)> {
    PIN_CFT.iter().map(|klucz| ((*klucz).to_owned(), None)).collect()
}

fn token(u: &Uklad) -> String {
    match przenosne::czytaj_tekst(&katalogi(u).token, Kodowanie::Utf8, 10) {
        Ok(tekst) => system::py_strip(&tekst).to_owned(),
        Err(_) => String::new(),
    }
}

#[derive(Debug)]
enum BladK {
    Rdzen(Blad),
    Kanal(String),
}

impl From<Blad> for BladK {
    fn from(blad: Blad) -> Self {
        BladK::Rdzen(blad)
    }
}

type Wynik<T> = Result<T, BladK>;

fn zapytaj(u: &Uklad, mut polecenie: Value, czas: f64, wlasciciel: bool, z: &dyn Zaleznosci) -> Wynik<Value> {
    if wlasciciel && let Value::Object(mapa) = &mut polecenie {
        mapa.insert("token".to_owned(), Value::String(token(u)));
    }
    z.kanal_zapytaj(u, &polecenie, czas).map_err(BladK::Kanal)
}

/// Stan usługi z kanału (None, gdy nie działa).
pub(crate) fn dziala(u: &Uklad, z: &dyn Zaleznosci) -> Option<Value> {
    z.kanal_pid_uslugi(u)?;
    let odp = zapytaj(u, serde_json::json!({"polecenie": "stan"}), 5.0, false, z).ok()?;
    if odp.get("ok").is_some_and(prawdziwa) {
        Some(odp)
    } else {
        None
    }
}

// ---------------------------------------------------------------- przeglądarka z systemu

fn tekst_wartosci_strip(wartosc: Option<&Value>) -> String {
    match wartosc {
        None | Some(Value::Null) => String::new(),
        Some(wartosc) if !prawdziwa(wartosc) => String::new(),
        Some(wartosc) => system::py_strip(&tekst_pythona(wartosc)).to_owned(),
    }
}

fn env_strip(env: &HashMap<String, String>, nazwa: &str) -> String {
    match env.get(nazwa) {
        Some(wartosc) if !wartosc.is_empty() => system::py_strip(wartosc).to_owned(),
        _ => String::new(),
    }
}

struct EnvZmiennych<'a>(&'a HashMap<String, String>);

impl Otoczenie for EnvZmiennych<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.0.get(nazwa).map(|wartosc| OsString::from(wartosc.as_str()))
    }
}

fn chrome_znajdz(env: &HashMap<String, String>) -> Option<String> {
    let mut szukaj = |nazwa: &str, sciezka: Option<&OsStr>| -> Result<Option<OsString>, Blad> {
        Ok(system::ktory(OsStr::new(nazwa), sciezka))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, Blad> { Ok(chrome::jest_plikiem(p)) };
    chrome::znajdz(&EnvZmiennych(env), None, &mut szukaj, &mut istnieje, None)
        .ok()
        .flatten()
        .map(|p| p.to_string_lossy().into_owned())
}

fn program_z_ustawien(env: &HashMap<String, String>, ust: &Value) -> Option<String> {
    let z_env = env_strip(env, ZMIENNA_PROBY);
    if !z_env.is_empty() {
        return Some(z_env);
    }
    let z_ust = tekst_wartosci_strip(ust.get("proba"));
    if !z_ust.is_empty() {
        return Some(z_ust);
    }
    chrome_znajdz(env)
}

/// Przeglądarka Jarva (zmienna próby, próba z ustawień, Google Chrome z systemu) albo None.
pub(crate) fn program_przegladarki(u: &Uklad, env: &HashMap<String, String>) -> Result<Option<String>, Blad> {
    let p = program_z_ustawien(env, &ustawienia(u));
    Ok(match p {
        Some(p) if Path::new(&p).is_file() => Some(p),
        _ => None,
    })
}

/// Bramka usługi `komputer` nadzorcy: właściciel włączył Komputer i przeglądarka jest w systemie.
pub(crate) fn do_startu(u: &Uklad, env: &HashMap<String, String>) -> Result<bool, Blad> {
    let wlaczony = ustawienia(u).get("wlaczony").is_some_and(prawdziwa);
    Ok(wlaczony && program_przegladarki(u, env)?.is_some())
}

/// Program przeglądarki dla usługi; błąd z jednym zdaniem dla właściciela, gdy go nie ma.
pub(crate) fn przegladarka_do_startu(env: &HashMap<String, String>) -> Result<String, String> {
    let proba = env_strip(env, ZMIENNA_PROBY);
    if !proba.is_empty() {
        if !Path::new(&proba).is_file() {
            return Err(format!("{ZMIENNA_PROBY}: nie ma pliku {proba}"));
        }
        return Ok(proba);
    }
    match chrome_znajdz(env) {
        Some(program) => Ok(program),
        None => Err(chrome::brak(None, None)),
    }
}

/// `<program>/bin-floty/jarvo-cua(.cmd)`: bramka natywnego `jarvo-komputer bramka` dla Hermesa.
pub fn nakladka_bramki(u: &Uklad, app: &Path) -> Result<PathBuf, Blad> {
    let tresc = jarvo_logika_instalacji::wywolania::komputer_bramka_nakladka(app, sciezki::WINDOWS);
    if sciezki::WINDOWS {
        let cel = system::pathlib(u.bin_floty().join("jarvo-cua.cmd").as_os_str());
        przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 20)?;
        Ok(cel)
    } else {
        let cel = system::pathlib(u.bin_floty().join("jarvo-cua").as_os_str());
        przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), Some(0o755), 20)?;
        Ok(cel)
    }
}

// ---------------------------------------------------------------- polecenia

fn czekaj_na_start(u: &Uklad, pid: i64, czas: f64, z: &dyn Zaleznosci) -> Wynik<Option<Value>> {
    let koniec = z.zegar() + czas;
    while z.zegar() < koniec {
        if let Some(stan) = dziala(u, z) {
            return Ok(Some(stan));
        }
        if !z.zyje(Some(pid)) {
            return Ok(None);
        }
        z.czekaj(0.5)?;
    }
    Ok(None)
}

fn wartosc_nie_null(v: Option<&Value>) -> Option<Value> {
    match v {
        None | Some(Value::Null) => None,
        Some(v) => Some(v.clone()),
    }
}

fn czekaj_na_nadzorce(u: &Uklad, czas: f64, z: &dyn Zaleznosci) -> Wynik<(Option<Value>, String)> {
    let mut ruszona = false;
    let mut przed: Option<Value> = None;
    let mut od = z.zegar();
    let koniec = od + czas;
    while z.zegar() < koniec {
        if let Some(stan) = dziala(u, z) {
            return Ok((Some(stan), String::new()));
        }
        let Some(us) = z.nadzorca_usluga(u) else {
            return Ok((None, "nadzorca Jarva przestał odpowiadać".to_owned()));
        };
        let stan_us = us.get("stan").and_then(Value::as_str).unwrap_or("");
        if stan_us == "ponowienie" || stan_us == "postoj" {
            if !ruszona {
                if let Err(powod) = z.nadzorca_restart(u, "komputer") {
                    return Ok((None, powod));
                }
                ruszona = true;
                przed = wartosc_nie_null(us.get("restarty"));
                od = z.zegar();
            } else if wartosc_nie_null(us.get("restarty")) != przed || z.zegar() - od > 5.0 {
                let powod = us
                    .get("powod")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .or_else(|| us.get("stan").filter(|v| prawdziwa(v)).map(tekst_pythona))
                    .unwrap_or_else(|| "None".to_owned());
                return Ok((None, powod));
            }
        } else if stan_us == "wylaczona" && z.zegar() - od > 10.0 {
            return Ok((
                None,
                "nadzorca nie widzi włączonego Komputera z zainstalowaną przeglądarką".to_owned(),
            ));
        }
        z.czekaj(0.5)?;
    }
    Ok((None, format!("usługa nie odpowiedziała w {} s", fmt_g(czas))))
}

/// Domyślne okno przy pierwszym `on`: Windows i macOS mają pulpit, Linux tylko ze zmiennymi pulpitu.
pub(crate) fn ma_pulpit(env: &HashMap<String, String>) -> bool {
    !sciezki::LINUX || !env_strip(env, "DISPLAY").is_empty() || !env_strip(env, "WAYLAND_DISPLAY").is_empty()
}

fn ekran_zmiany(env: &HashMap<String, String>) -> Vec<(String, Option<Value>)> {
    if !sciezki::LINUX {
        return Vec::new();
    }
    let mut mapa = Map::new();
    for zmienna in ZMIENNE_EKRANU {
        if let Some(wartosc) = env.get(zmienna)
            && !wartosc.is_empty()
        {
            mapa.insert(zmienna.to_owned(), Value::String(wartosc.clone()));
        }
    }
    if mapa.is_empty() {
        Vec::new()
    } else {
        vec![zmiana("ekran", Some(Value::Object(mapa)))]
    }
}

fn ogon_logu(u: &Uklad) -> String {
    let k = katalogi(u);
    let bajty = match przenosne::czytaj(&k.log, 10) {
        Ok(bajty) => bajty,
        Err(_) => return String::new(),
    };
    let tekst = String::from_utf8_lossy(&bajty);
    let wszystkie = linie(&tekst);
    let start = wszystkie.len().saturating_sub(12);
    wszystkie[start..].join("\n")
}

fn srodowisko_uslugi(u: &Uklad, z: &dyn Zaleznosci) -> Result<Vec<(String, String)>, Blad> {
    let mut baza = Map::new();
    for (klucz, wartosc) in z.env() {
        if srodowisko::przechodzi(&klucz) {
            baza.insert(klucz, Value::String(wartosc));
        }
    }
    let wynik = srodowisko::srodowisko(u, &Value::Object(baza), None, None, None)?;
    let mut pary = Vec::new();
    if let Value::Object(mapa) = wynik {
        for (klucz, wartosc) in mapa {
            let wartosc = match wartosc {
                Value::String(s) => s,
                inne => tekst_pythona(&inne),
            };
            pary.push((klucz, wartosc));
        }
    }
    Ok(pary)
}

fn polecenie_on(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let app = z.katalog_aplikacji(u)?;
    let stan = dziala(u, z);
    let env = z.env();
    let ust = ustawienia(u);
    let okno = match pola.get("okno").and_then(Value::as_bool) {
        Some(okno) => okno,
        None => match ust.get("okno") {
            Some(Value::Null) | None => ma_pulpit(&env),
            Some(wartosc) => prawdziwa(wartosc),
        },
    };
    let ekran = if okno { ekran_zmiany(&env) } else { Vec::new() };
    let k = katalogi(u);
    if let Some(stan) = stan {
        nakladka_bramki(u, &app)?;
        let mut zmiany = vec![
            zmiana("wlaczony", Some(Value::Bool(true))),
            zmiana("okno", Some(Value::Bool(okno))),
        ];
        zmiany.extend(ekran.clone());
        zmiany.extend(zmiany_pin_cft());
        zapisz_ustawienia(u, &zmiany)?;
        let okno_uslugi = stan
            .get("usluga")
            .filter(|v| prawdziwa(v))
            .and_then(|v| v.get("okno"))
            .is_some_and(prawdziwa);
        if okno_uslugi != okno {
            let _ = zapytaj(
                u,
                serde_json::json!({"polecenie": "okno", "okno": okno}),
                120.0,
                true,
                z,
            )?;
        }
        z.wypisz(&format!(
            "Komputer Jarva już działa ({}).",
            if okno { "okno widoczne" } else { "w tle" }
        ));
        return Ok(0);
    }
    let program = match przegladarka_do_startu(&env) {
        Ok(program) => program,
        Err(powod) => {
            z.wypisz_blad(&format!("BŁĄD: {powod}"));
            return Ok(1);
        }
    };
    let nakladka = nakladka_bramki(u, &app)?;
    for katalog in [&k.dane, &k.profil, &k.pobrane, &k.wysylane] {
        fs::create_dir_all(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    }
    let proba = if !env_strip(&env, ZMIENNA_PROBY).is_empty() {
        Some(Value::String(program.clone()))
    } else {
        None
    };
    let strona = match pola
        .get("strona_testowa")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        Some(tekst) => {
            let p = system::realpath(OsStr::new(tekst)).map_err(Blad::bez_sciezki)?;
            Some(tekst_sciezki(&system::pathlib(p.as_os_str())))
        }
        None => None,
    };
    let mut zmiany = vec![
        zmiana("wlaczony", Some(Value::Bool(true))),
        zmiana("uspiony", None),
        zmiana("okno", Some(Value::Bool(okno))),
        zmiana("proba", proba),
        zmiana("strona_testowa", strona.as_ref().map(|s| Value::String(s.clone()))),
    ];
    zmiany.extend(ekran);
    zmiany.extend(zmiany_pin_cft());
    zapisz_ustawienia(u, &zmiany)?;
    z.wypisz(&format!(
        "Startuję Komputer Jarva (przeglądarka {}, filtr ruchu z samotestem)…",
        if okno { "w oknie" } else { "w tle" }
    ));
    let (stan, powod) = if z.nadzorca_usluga(u).is_some() {
        czekaj_na_nadzorce(u, CZAS_STARTU, z)?
    } else {
        let argv = jarvo_logika_instalacji::wywolania::komputer_usluga(
            &app,
            &jarvo_logika_instalacji::wywolania::UslugaKomputera {
                korzen: Some(&u.root),
                okno: Some(okno),
                przegladarka: Some(program.as_str()),
                strona_testowa: strona.as_deref(),
                ..Default::default()
            },
        );
        let env_pary = srodowisko_uslugi(u, z)?;
        let pid = z.uruchom_w_tle(&argv, &env_pary, &k.log)?;
        (czekaj_na_start(u, pid, CZAS_STARTU, z)?, String::new())
    };
    let Some(_stan) = stan else {
        let powod = if powod.is_empty() {
            String::new()
        } else {
            format!(" ({powod})")
        };
        z.wypisz_blad(&format!(
            "BŁĄD: Komputer nie wstał{powod}. Ostatnie wiersze logu:\n{}",
            ogon_logu(u)
        ));
        return Ok(1);
    };
    z.wypisz(&opis_stanu(u, z)?);
    z.wypisz(&format!(
        "Bramka dla Hermesa: {} (HERMES_CUA_DRIVER_CMD).",
        tekst_sciezki(&nakladka)
    ));
    Ok(0)
}

fn polecenie_off(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let uspij = pola.get("uspij").and_then(Value::as_bool).unwrap_or(false);
    let zmiany = vec![
        zmiana("wlaczony", Some(Value::Bool(false))),
        zmiana("uspiony", if uspij { Some(Value::Bool(true)) } else { None }),
        zmiana("proba", None),
        zmiana("strona_testowa", None),
    ];
    zapisz_ustawienia(u, &zmiany)?;
    let k = katalogi(u);
    let pid = z.kanal_pid_uslugi(u);
    if dziala(u, z).is_none() {
        z.wypisz(&format!(
            "Komputer Jarva nie działa.{}",
            if uspij {
                " Wstanie sam, gdy agent go użyje."
            } else {
                ""
            }
        ));
        return Ok(0);
    }
    match zapytaj(u, serde_json::json!({"polecenie": "stop"}), 10.0, true, z) {
        Ok(_) => {}
        Err(BladK::Kanal(powod)) => {
            if z.nadzorca_usluga(u).is_none() {
                return Err(BladK::Kanal(powod));
            }
        }
        Err(inny) => return Err(inny),
    }
    let koniec = z.zegar() + CZAS_STOPU;
    while z.zegar() < koniec && z.zyje(pid) && k.usluga.exists() {
        z.czekaj(0.3)?;
    }
    z.wypisz(&format!(
        "Komputer Jarva zatrzymany (profil, pobrane pliki, dziennik i pauza zostają).{}",
        if uspij {
            " Wstanie sam, gdy agent go użyje."
        } else {
            ""
        }
    ));
    Ok(0)
}

/// Stan Komputera (JSON jak `status --json`).
pub(crate) fn zbierz_stan(u: &Uklad, z: &dyn Zaleznosci) -> Result<Value, Blad> {
    let k = katalogi(u);
    let ust = ustawienia(u);
    let stan = dziala(u, z);
    let env = z.env();
    let program = program_przegladarki(u, &env)?;
    let wersja = program
        .as_deref()
        .and_then(|p| chrome::wersja(OsStr::new(p)))
        .map(Value::String)
        .unwrap_or(Value::Null);
    let pobrane = if k.pobrane.is_dir() {
        let mut nazwy = Vec::new();
        for wpis in fs::read_dir(&k.pobrane).map_err(|e| Blad::systemu(e, &k.pobrane))? {
            let wpis = wpis.map_err(|e| Blad::systemu(e, &k.pobrane))?;
            if wpis.path().is_file() {
                nazwy.push(wpis.file_name().to_string_lossy().into_owned());
            }
        }
        nazwy.sort();
        nazwy.truncate(50);
        nazwy.into_iter().map(Value::String).collect()
    } else {
        Vec::new()
    };
    let mut wynik = Map::new();
    wynik.insert(
        "wlaczony".to_owned(),
        Value::Bool(ust.get("wlaczony").is_some_and(prawdziwa)),
    );
    wynik.insert("dziala".to_owned(), Value::Bool(stan.is_some()));
    wynik.insert("okno".to_owned(), Value::Bool(ust.get("okno").is_some_and(prawdziwa)));
    wynik.insert(
        "przegladarka".to_owned(),
        program.map(Value::String).unwrap_or(Value::Null),
    );
    wynik.insert("wersja".to_owned(), wersja);
    wynik.insert("profil".to_owned(), Value::String(tekst_sciezki(&k.profil)));
    wynik.insert("pobrane".to_owned(), Value::Array(pobrane));
    if let Some(stan) = stan {
        for klucz in ["wstrzymane", "sesje", "pauza", "usluga"] {
            wynik.insert(klucz.to_owned(), stan.get(klucz).cloned().unwrap_or(Value::Null));
        }
    } else {
        let pauza = przenosne::czytaj_tekst(&k.pauza, Kodowanie::Utf8, 10)
            .ok()
            .and_then(|tekst| serde_json::from_str::<Value>(&tekst).ok());
        match pauza {
            Some(wartosc) => {
                wynik.insert("pauza".to_owned(), wartosc);
                wynik.insert("wstrzymane".to_owned(), Value::Bool(true));
            }
            None => {
                wynik.insert("wstrzymane".to_owned(), Value::Bool(false));
            }
        }
    }
    Ok(Value::Object(wynik))
}

fn tekst_lub(wartosc: Option<&Value>, domyslna: &str) -> String {
    match wartosc {
        Some(wartosc) if prawdziwa(wartosc) => tekst_pythona(wartosc),
        _ => domyslna.to_owned(),
    }
}

fn tekst_pola(w: &Value, klucz: &str, domyslna: &str) -> String {
    match w.get(klucz) {
        Some(wartosc) => tekst_pythona(wartosc),
        None => domyslna.to_owned(),
    }
}

/// Opis stanu Komputera dla `status` i po starcie.
pub(crate) fn opis_stanu(u: &Uklad, z: &dyn Zaleznosci) -> Result<String, Blad> {
    let s = zbierz_stan(u, z)?;
    let dziala = s.get("dziala").is_some_and(prawdziwa);
    let wlaczony = s.get("wlaczony").is_some_and(prawdziwa);
    let mut linie_wynik: Vec<String> = Vec::new();
    if !dziala {
        linie_wynik.push(format!(
            "Komputer Jarva: nie działa{}",
            if wlaczony {
                " (włączony, ale usługa stoi: jarvo komputer on)"
            } else {
                " (jarvo komputer on)"
            }
        ));
    } else {
        let us = s.get("usluga").filter(|v| prawdziwa(v)).unwrap_or(&Value::Null);
        let filtr = us.get("filtr").filter(|v| prawdziwa(v)).unwrap_or(&Value::Null);
        let okno = us.get("okno").is_some_and(prawdziwa);
        let przegladarka = tekst_lub(us.get("przegladarka"), "przeglądarka");
        let pid = us.get("pid_przegladarki").unwrap_or(&Value::Null);
        let okna = us.get("okna").unwrap_or(&Value::Null);
        let sesje = s.get("sesje").unwrap_or(&Value::Null);
        linie_wynik.push(format!(
            "Komputer Jarva: działa, {}; {przegladarka} (pid {}), kart: {}, sesje Jarva: {}",
            if okno { "okno widoczne" } else { "w tle" },
            tekst_pythona(pid),
            tekst_pythona(okna),
            tekst_pythona(sesje)
        ));
        let proxy = us.get("proxy").unwrap_or(&Value::Null);
        let zablokowane = filtr.get("zablokowane").cloned().unwrap_or_else(|| Value::from(0));
        let sam_ok = us
            .get("samotest")
            .filter(|v| prawdziwa(v))
            .and_then(|v| v.get("filtr"))
            .and_then(|v| v.get("ok"))
            .is_some_and(prawdziwa);
        linie_wynik.push(format!(
            "  filtr ruchu: proxy 127.0.0.1:{}, zablokowane połączenia: {}{}",
            tekst_pythona(proxy),
            tekst_pythona(&zablokowane),
            if sam_ok { "" } else { " (samotest NIE przeszedł)" }
        ));
        let pobrania = us.get("pobrania").filter(|v| prawdziwa(v)).unwrap_or(&Value::Null);
        let pobrane = pobrania.get("pobrane").cloned().unwrap_or_else(|| Value::from(0));
        let odrzucone = pobrania.get("odrzucone").cloned().unwrap_or_else(|| Value::from(0));
        linie_wynik.push(format!(
            "  pobrane: {}, odrzucone programy: {}",
            tekst_pythona(&pobrane),
            tekst_pythona(&odrzucone)
        ));
        let piaskownica = match us.get("piaskownica") {
            Some(wartosc) => prawdziwa(wartosc),
            None => true,
        };
        if !piaskownica {
            linie_wynik.push(
                "  UWAGA: przeglądarka bez piaskownicy (--no-sandbox): brak przestrzeni nazw użytkownika \
                 (docs/NATYWNIE.md I41)"
                    .to_owned(),
            );
        }
        if us.get("postoj").is_some_and(prawdziwa) {
            linie_wynik.push(format!(
                "  postój od {}: nikt nie korzystał z ekranu, karty stoją na pustej stronie \
                 (zalogowania zostają, strona wraca przez Wstecz)",
                tekst_pythona(us.get("postoj").unwrap_or(&Value::Null))
            ));
        }
    }
    if s.get("wstrzymane").is_some_and(prawdziwa) {
        let p = s.get("pauza").filter(|v| prawdziwa(v)).unwrap_or(&Value::Null);
        let powod = p
            .get("opis")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .or_else(|| p.get("powod").filter(|v| prawdziwa(v)).map(tekst_pythona))
            .unwrap_or_else(|| "właściciel zatrzymał Komputer".to_owned());
        linie_wynik.push(format!("  PAUZA: {powod} (wznawia właściciel: jarvo komputer wznow)"));
    }
    let profil = s.get("profil").and_then(Value::as_str).unwrap_or("");
    linie_wynik.push(format!("  profil: {profil}"));
    Ok(linie_wynik.join("\n"))
}

fn polecenie_status(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let s = zbierz_stan(u, z)?;
    let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    if json {
        z.wypisz(&dumps(&s, false, false, Some(2)));
    } else {
        z.wypisz(&opis_stanu(u, z)?);
    }
    Ok(if s.get("dziala").is_some_and(prawdziwa) { 0 } else { 1 })
}

fn polecenie_okno(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let okno = pola.get("stan").and_then(Value::as_str) == Some("on");
    let env = z.env();
    let mut zmiany = vec![zmiana("okno", Some(Value::Bool(okno)))];
    if okno {
        zmiany.extend(ekran_zmiany(&env));
    }
    zapisz_ustawienia(u, &zmiany)?;
    if dziala(u, z).is_some() {
        let odp = zapytaj(
            u,
            serde_json::json!({"polecenie": "okno", "okno": okno}),
            120.0,
            true,
            z,
        )?;
        if !odp.get("ok").is_some_and(prawdziwa) {
            z.wypisz_blad(&format!(
                "BŁĄD: {}",
                tekst_pythona(odp.get("blad").unwrap_or(&Value::Null))
            ));
            return Ok(1);
        }
    }
    z.wypisz(if okno {
        "Przeglądarka Jarva w oknie na pulpicie: zaloguj się w niej sam, Jarvo korzysta z tej sesji."
    } else {
        "Przeglądarka Jarva w tle (podgląd w HQ, K4)."
    });
    Ok(0)
}

fn polecenie_pauza(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    if dziala(u, z).is_none() {
        z.wypisz_blad("Komputer Jarva nie działa.");
        return Ok(1);
    }
    let powod = match pola.get("powod") {
        Some(Value::Array(lista)) => lista
            .iter()
            .map(|v| match v {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            })
            .collect::<Vec<_>>()
            .join(" "),
        _ => String::new(),
    };
    let odp = zapytaj(
        u,
        serde_json::json!({"polecenie": "pauza", "powod": powod}),
        10.0,
        true,
        z,
    )?;
    if odp.get("wstrzymane").is_some_and(prawdziwa) {
        z.wypisz("Komputer Jarva wstrzymany: Jarvo patrzy, ale nie działa. Wznowienie: jarvo komputer wznow");
        Ok(0)
    } else {
        z.wypisz_blad(&format!(
            "BŁĄD: {}",
            tekst_pythona(odp.get("blad").unwrap_or(&Value::Null))
        ));
        Ok(1)
    }
}

fn polecenie_wznow(u: &Uklad, _pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    if dziala(u, z).is_none() {
        z.wypisz_blad("Komputer Jarva nie działa.");
        return Ok(1);
    }
    let odp = zapytaj(u, serde_json::json!({"polecenie": "wznow"}), 10.0, true, z)?;
    if odp.get("ok").is_some_and(prawdziwa) && !odp.get("wstrzymane").is_some_and(prawdziwa) {
        z.wypisz("Komputer Jarva wznowiony.");
        Ok(0)
    } else {
        z.wypisz_blad(&format!("BŁĄD: {}", tekst_lub(odp.get("blad"), "pauza została")));
        Ok(1)
    }
}

fn wpisy_z_pliku(u: &Uklad, n: i64) -> Vec<Value> {
    let k = katalogi(u);
    let tekst = match przenosne::czytaj_tekst(&k.dziennik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Vec::new(),
    };
    let wszystkie = linie(&tekst);
    let start = wszystkie.len().saturating_sub(n.max(0) as usize);
    let mut wpisy = Vec::new();
    for linia in &wszystkie[start..] {
        if let Ok(wartosc) = serde_json::from_str::<Value>(linia) {
            wpisy.push(wartosc);
        }
    }
    wpisy
}

fn n_z_pola(pola: &Value) -> i64 {
    let n = match pola.get("n") {
        Some(Value::Number(liczba)) => {
            if let Some(i) = liczba.as_i64() {
                i
            } else if let Some(u) = liczba.as_u64() {
                if u > 200 { 200 } else { u as i64 }
            } else if let Some(f) = liczba.as_f64() {
                if f > 200.0 {
                    200
                } else if f < 1.0 {
                    1
                } else {
                    f as i64
                }
            } else {
                30
            }
        }
        _ => 30,
    };
    n.clamp(1, 200)
}

fn polecenie_dziennik(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let n = n_z_pola(pola);
    let wpisy = if dziala(u, z).is_some() {
        let odp = zapytaj(u, serde_json::json!({"polecenie": "dziennik", "n": n}), 10.0, false, z)?;
        odp.get("wpisy").cloned().unwrap_or_else(|| Value::Array(Vec::new()))
    } else {
        Value::Array(wpisy_z_pliku(u, n))
    };
    let json = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    if json {
        z.wypisz(&dumps(&wpisy, false, false, Some(1)));
        return Ok(0);
    }
    if let Value::Array(lista) = &wpisy {
        for w in lista {
            let cel = if w.get("cel").is_some_and(prawdziwa) {
                format!(" {}", tekst_pythona(w.get("cel").unwrap_or(&Value::Null)))
            } else {
                String::new()
            };
            let zasada = if w.get("zasada").is_some_and(prawdziwa) {
                format!(" [{}]", tekst_pythona(w.get("zasada").unwrap_or(&Value::Null)))
            } else {
                String::new()
            };
            let t = tekst_pola(w, "t", "");
            let narzedzie = tekst_pola(w, "narzedzie", "");
            let decyzja = tekst_pola(w, "decyzja", "");
            z.wypisz(&format!("{t} {narzedzie}: {decyzja}{zasada}{cel}"));
        }
    }
    if !prawdziwa(&wpisy) {
        z.wypisz("Dziennik jest pusty.");
    }
    Ok(0)
}

fn polecenie_wyczysc(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let tak = pola.get("tak").and_then(Value::as_bool).unwrap_or(false);
    if !tak {
        let odp = z.input(
            "Skasować profil przeglądarki Jarva (zalogowania, ciasteczka, historia), pobrane pliki i pliki do wysłania? Wpisz „tak”: ",
        );
        let odp = system::py_strip(&odp).to_lowercase();
        if !matches!(odp.as_str(), "tak" | "t" | "yes" | "y") {
            z.wypisz("Nic nie skasowane.");
            return Ok(1);
        }
    }
    let k = katalogi(u);
    if dziala(u, z).is_some() {
        let odp = zapytaj(u, serde_json::json!({"polecenie": "wyczysc"}), 120.0, true, z)?;
        if !odp.get("ok").is_some_and(prawdziwa) {
            z.wypisz_blad(&format!(
                "BŁĄD: {}",
                tekst_pythona(odp.get("blad").unwrap_or(&Value::Null))
            ));
            return Ok(1);
        }
    } else {
        for katalog in [&k.profil, &k.pobrane, &k.wysylane] {
            let _ = usun_drzewo::<Blad>(katalog, Prawa::Zachowaj, &mut || Ok(()));
        }
    }
    z.wypisz("Profil przeglądarki Jarva, pobrane pliki i pliki do wysłania skasowane (dziennik i pauza zostają).");
    Ok(0)
}

// ---------------------------------------------------------------- karta i hasła

fn ostatnie(tekst: &str, n: usize) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let start = znaki.len().saturating_sub(n);
    znaki[start..].iter().collect()
}

fn pierwsze(tekst: &str, n: usize) -> String {
    tekst.chars().take(n).collect()
}

fn liczba_z_cyfr(tekst: &str) -> Option<u32> {
    if tekst.is_empty() {
        return None;
    }
    let mut liczba = 0u32;
    for znak in tekst.chars() {
        let cyfra = wartosc_cyfry(znak)?;
        liczba = liczba.checked_mul(10)?.checked_add(cyfra)?;
    }
    Some(liczba)
}

fn luhn(cyfry: &str) -> bool {
    let mut suma = 0u64;
    for (i, znak) in cyfry.chars().rev().enumerate() {
        let Some(cyfra) = wartosc_cyfry(znak) else {
            return false;
        };
        let mut d = u64::from(cyfra);
        if i % 2 == 1 {
            d *= 2;
            if d > 9 {
                d -= 9;
            }
        }
        suma += d;
    }
    suma.is_multiple_of(10)
}

fn znak_zakazany(znak: char) -> bool {
    wartosc_cyfry(znak).is_some() || matches!(znak, '/' | '.' | '-')
}

fn ciagi_cyfr(tekst: &str) -> Vec<&str> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let granica = |znak: char| znak.is_alphanumeric() || znak == '_' || znak == '/' || znak == '-';
    let mut wynik = Vec::new();
    let mut i = 0usize;
    while i < znaki.len() {
        let (start, znak) = znaki[i];
        if wartosc_cyfry(znak).is_none() || (i > 0 && granica(znaki[i - 1].1)) {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < znaki.len() && (wartosc_cyfry(znaki[j].1).is_some() || znaki[j].1 == ' ' || znaki[j].1 == '-') {
            j += 1;
        }
        let mut wybrana: Option<usize> = None;
        for k in (i + 1..j).rev() {
            if wartosc_cyfry(znaki[k].1).is_some() && (k + 1 >= znaki.len() || !granica(znaki[k + 1].1)) {
                wybrana = Some(k);
                break;
            }
        }
        let Some(ostatnia) = wybrana else {
            i += 1;
            continue;
        };
        let koniec = znaki[ostatnia].0 + znaki[ostatnia].1.len_utf8();
        wynik.push(&tekst[start..koniec]);
        i = ostatnia + 1;
    }
    wynik
}

fn znajdz_waznosc(tekst: &str) -> Option<(usize, usize, u32, String)> {
    let mut pozycja = 0usize;
    while pozycja <= tekst.len() {
        let caps = WAZNOSC_KARTY.captures_at(tekst, pozycja)?;
        let m = caps.get(0)?;
        let przed_ok = tekst[..m.start()]
            .chars()
            .next_back()
            .is_none_or(|znak| !znak_zakazany(znak));
        let po_ok = tekst[m.end()..].chars().next().is_none_or(|znak| !znak_zakazany(znak));
        if przed_ok && po_ok {
            let miesiac = liczba_z_cyfr(caps.get(1)?.as_str())?;
            let rok = caps.get(2)?.as_str();
            return Some((m.start(), m.end(), miesiac, ostatnie(rok, 2)));
        }
        let nastepna = tekst[m.start()..].chars().next()?;
        let nastepna = m.start() + nastepna.len_utf8();
        if nastepna <= pozycja {
            break;
        }
        pozycja = nastepna;
    }
    None
}

fn reszta_po_waznosci(tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut biezacy = String::new();
    for znak in tekst.chars() {
        if wartosc_cyfry(znak).is_some() {
            biezacy.push(znak);
        } else if !biezacy.is_empty() {
            wynik.push(std::mem::take(&mut biezacy));
        }
    }
    if !biezacy.is_empty() {
        wynik.push(biezacy);
    }
    wynik
}

fn splaszcz_json(mapa: &Map<String, Value>, przod: &str, pary: &mut Vec<(String, String)>) {
    for (klucz, wartosc) in mapa {
        let pelny = format!("{przod}{klucz}");
        match wartosc {
            Value::Object(podmapa) => splaszcz_json(podmapa, &format!("{pelny}_"), pary),
            Value::String(tekst) => pary.push((pelny, tekst.clone())),
            Value::Number(liczba) if liczba.is_i64() || liczba.is_u64() => {
                let tekst = match (liczba.as_i64(), liczba.as_u64()) {
                    (Some(i), _) => i.to_string(),
                    (_, Some(u)) => u.to_string(),
                    _ => liczba.to_string(),
                };
                pary.push((pelny, tekst));
            }
            _ => {}
        }
    }
}

fn odetnij_komentarz(tekst: &str) -> &str {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut i = 0usize;
    while i < znaki.len() {
        if system::py_isspace(znaki[i].1) {
            let mut j = i;
            while j < znaki.len() && system::py_isspace(znaki[j].1) {
                j += 1;
            }
            if j < znaki.len() && znaki[j].1 == '#' {
                return &tekst[..znaki[i].0];
            }
            i = j;
        } else {
            i += 1;
        }
    }
    tekst
}

fn pary_sejfu(tekst: &str) -> Vec<(String, String)> {
    if let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(tekst) {
        let mut pary = Vec::new();
        splaszcz_json(&mapa, "", &mut pary);
        return pary;
    }
    let mut pary = Vec::new();
    for linia in linie(tekst) {
        let linia = system::py_strip(linia);
        if linia.is_empty() || linia.starts_with('#') || !linia.contains('=') {
            continue;
        }
        let bez_export = linia.strip_prefix("export ").unwrap_or(linia);
        let Some((klucz, wartosc)) = bez_export.split_once('=') else {
            continue;
        };
        let mut wartosc = system::py_strip(wartosc).to_owned();
        let bajty = wartosc.as_bytes();
        if bajty.len() >= 2 && bajty[0] == bajty[bajty.len() - 1] && (bajty[0] == b'\'' || bajty[0] == b'"') {
            wartosc = wartosc[1..wartosc.len() - 1].to_owned();
        } else {
            wartosc = system::py_strip(odetnij_komentarz(&wartosc)).to_owned();
        }
        pary.push((system::py_strip(klucz).to_owned(), wartosc));
    }
    pary
}

fn jeden_rozny(lista: &[String]) -> Option<String> {
    let pierwszy = lista.first()?;
    if lista.iter().all(|x| x == pierwszy) {
        Some(pierwszy.clone())
    } else {
        None
    }
}

/// Dane karty z pliku sejfu konfiguracji: numer, ważność MM/RR, CVC i imię, gdy jest.
pub(crate) fn karta_z_sejfu_tekstu(tekst: &str) -> (Option<Value>, String) {
    let pary = pary_sejfu(tekst);
    let mut numery: Vec<(String, Vec<String>)> = Vec::new();
    for (klucz, wartosc) in &pary {
        for ciag in ciagi_cyfr(wartosc) {
            let grupy: Vec<&str> = ciag.split([' ', '-']).filter(|s| !s.is_empty()).collect();
            let mut dobre: HashMap<usize, String> = HashMap::new();
            let mut sklejone = String::new();
            for grupa in &grupy {
                sklejone.push_str(grupa);
                let dlugosc = sklejone.chars().count();
                if (13..=19).contains(&dlugosc) && luhn(&sklejone) {
                    dobre.insert(dlugosc, sklejone.clone());
                }
            }
            let dlugosc = DLUGOSCI_NUMERU
                .iter()
                .copied()
                .find(|dlugosc| dobre.contains_key(dlugosc));
            if let Some(dlugosc) = dlugosc {
                let numer = dobre.get(&dlugosc).unwrap().clone();
                if let Some(pozycja) = numery.iter().position(|wpis| wpis.0 == numer) {
                    numery[pozycja].1.push(klucz.clone());
                } else {
                    numery.push((numer, vec![klucz.clone()]));
                }
            }
        }
    }
    if numery.is_empty() {
        return (
            None,
            "w pliku nie ma numeru karty (13 do 19 cyfr z poprawną sumą kontrolną)".to_owned(),
        );
    }
    if numery.len() > 1 {
        let nazwane: Vec<(String, Vec<String>)> = numery
            .iter()
            .filter(|wpis| wpis.1.iter().any(|k| KLUCZ_NUMERU.is_match(k)))
            .cloned()
            .collect();
        if !nazwane.is_empty() {
            numery = nazwane;
        }
    }
    if numery.len() > 1 {
        let mut klucze: Vec<String> = Vec::new();
        for (_, lista) in &numery {
            klucze.extend(lista.iter().cloned());
        }
        klucze.sort();
        klucze.dedup();
        return (
            None,
            format!(
                "w pliku są różne numery kart (klucze {}): zostaw w nim jedną kartę",
                klucze.join(", ")
            ),
        );
    }
    let (numer, klucze_numeru) = numery.remove(0);
    let razem: Vec<&String> = pary
        .iter()
        .filter(|wpis| klucze_numeru.contains(&wpis.0))
        .map(|wpis| &wpis.1)
        .collect();
    let mut waznosc: Option<(u32, String)> = None;
    let mut cvc: Option<String> = None;
    for wartosc in razem {
        if let Some((_, koniec, miesiac, rok)) = znajdz_waznosc(wartosc) {
            waznosc = Some((miesiac, rok));
            let reszta = reszta_po_waznosci(&wartosc[koniec..]);
            cvc = reszta
                .into_iter()
                .find(|token| (3..=4).contains(&token.chars().count()));
        }
    }
    if waznosc.is_none() {
        let mut kandydaci: Vec<(String, u32, String)> = Vec::new();
        for (klucz, wartosc) in &pary {
            let wartosc = system::py_strip(wartosc);
            if let Some(caps) = WAZNOSC_PELNA.captures(wartosc) {
                let miesiac = caps.get(1).unwrap().as_str();
                let rok = caps.get(2).unwrap().as_str();
                if let Some(miesiac) = liczba_z_cyfr(miesiac) {
                    kandydaci.push((klucz.clone(), miesiac, ostatnie(rok, 2)));
                }
            }
        }
        let nazwane: Vec<(String, u32, String)> = kandydaci
            .iter()
            .filter(|wpis| KLUCZ_WAZNOSCI.is_match(&wpis.0))
            .cloned()
            .collect();
        let wybrane = if nazwane.is_empty() { kandydaci } else { nazwane };
        if let Some((_, miesiac, rok)) = wybrane.first()
            && wybrane.iter().all(|(_, m, r)| m == miesiac && r == rok)
        {
            waznosc = Some((*miesiac, rok.as_str().to_owned()));
        }
    }
    if waznosc.is_none() {
        let mies: Vec<String> = pary
            .iter()
            .filter(|wpis| KLUCZ_MIESIACA.is_match(&wpis.0) && MIESIAC_RE.is_match(system::py_strip(&wpis.1)))
            .map(|wpis| system::py_strip(&wpis.1).to_owned())
            .collect();
        let rok: Vec<String> = pary
            .iter()
            .filter(|wpis| KLUCZ_ROKU.is_match(&wpis.0) && ROK_RE.is_match(system::py_strip(&wpis.1)))
            .map(|wpis| system::py_strip(&wpis.1).to_owned())
            .collect();
        if let (Some(miesiac), Some(rok)) = (jeden_rozny(&mies), jeden_rozny(&rok))
            && let Some(miesiac) = liczba_z_cyfr(&miesiac)
        {
            waznosc = Some((miesiac, ostatnie(&rok, 2)));
        }
    }
    if cvc.is_none() {
        let mut cvcs: HashSet<String> = HashSet::new();
        for (klucz, wartosc) in &pary {
            let wartosc = system::py_strip(wartosc);
            if KLUCZ_CVC.is_match(klucz) && CVC_RE.is_match(wartosc) {
                cvcs.insert(wartosc.to_owned());
            }
        }
        if cvcs.len() == 1 {
            cvc = cvcs.into_iter().next();
        }
    }
    let mut brak: Vec<&str> = Vec::new();
    if waznosc.is_none() {
        brak.push("ważności MM/RR");
    }
    if cvc.is_none() {
        brak.push("CVC");
    }
    if !brak.is_empty() {
        return (
            None,
            format!(
                "numer karty jest (klucz {}), ale w pliku nie ma {}: dopisz je do pliku sejfu pod kluczami \
                 KARTA_WAZNOSC=MM/RR i KARTA_CVC",
                klucze_numeru.join(", "),
                brak.join(" ani ")
            ),
        );
    }
    let mut imiona: Vec<String> = Vec::new();
    for (klucz, wartosc) in &pary {
        if !KLUCZ_IMIENIA.is_match(klucz) {
            continue;
        }
        let normalne = system::py_split(wartosc).collect::<Vec<_>>().join(" ");
        if IMIE_WZOR.is_match(&normalne) {
            imiona.push(normalne);
        }
    }
    let imie = {
        let rozne: HashSet<&String> = imiona.iter().collect();
        if rozne.len() == 1 {
            pierwsze(&imiona[0], 80)
        } else {
            String::new()
        }
    };
    let (miesiac, rok) = waznosc.unwrap();
    let cvc = cvc.unwrap();
    let mut karta = Map::new();
    karta.insert("numer".to_owned(), Value::String(numer));
    karta.insert("waznosc".to_owned(), Value::String(format!("{miesiac:02}/{rok}")));
    karta.insert("cvc".to_owned(), Value::String(cvc));
    karta.insert("imie".to_owned(), Value::String(imie));
    (Some(Value::Object(karta)), String::new())
}

fn zapisz_karte(sejf: &Path, plik: &Path, karta: &Map<String, Value>) -> Result<(), Blad> {
    fs::create_dir_all(sejf).map_err(|e| Blad::systemu(e, sejf))?;
    przenosne::chron(sejf, Some(true))?;
    let tekst = format!("{}\n", dumps(&Value::Object(karta.clone()), false, false, None));
    przenosne::zapisz_atomowo(plik, tekst.as_bytes(), Some(0o600), 20)?;
    przenosne::chron(plik, Some(false))?;
    Ok(())
}

fn polecenie_karta(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let nazwa = pola.get("nazwa").and_then(Value::as_str).unwrap_or("");
    if !NAZWA_WPISU.is_match(nazwa) {
        z.wypisz_blad("BŁĄD: nazwa wpisu: małe litery, cyfry, - i _ (np. solcard)");
        return Ok(2);
    }
    let usun = pola.get("usun").and_then(Value::as_bool).unwrap_or(false);
    let bez_zgody = pola.get("bez_zgody").and_then(Value::as_bool).unwrap_or(false);
    let z_klikiem = pola.get("z_klikiem").and_then(Value::as_bool).unwrap_or(false);
    let z_pliku = pola
        .get("z_pliku")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(str::to_owned);
    let konfig = u.jarvo_dane().join("konfig");
    let sejf = konfig.join("karty");
    let plik = sejf.join(format!("{nazwa}.json"));
    if usun {
        match fs::remove_file(&plik) {
            Ok(()) => {}
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {}
            Err(e) => return Err(Blad::systemu(e, &plik).into()),
        }
        z.wypisz(&format!("Karta „{nazwa}” usunięta z sejfu."));
        return Ok(0);
    }
    let bez_klikania = !z_klikiem;
    let stary: Option<Map<String, Value>> = if plik.is_file() {
        match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
            Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
                Ok(Value::Object(mapa)) => Some(mapa),
                Ok(Value::Null) => None,
                Ok(_) | Err(_) => Some(Map::new()),
            },
            Err(_) => Some(Map::new()),
        }
    } else {
        None
    };
    let chroniona = stary
        .as_ref()
        .is_some_and(|mapa| matches!(mapa.get("bez_zgody"), Some(Value::Bool(false))));
    if chroniona && bez_klikania && !z.czy_tty() && (bez_zgody || z_pliku.is_some()) {
        z.wypisz_blad(&format!(
            "BŁĄD: karta „{nazwa}” wymaga kliknięcia właściciela; zdjąć to może tylko on w terminalu \
             (jarvo komputer karta {nazwa} --bez-zgody)"
        ));
        return Ok(2);
    }
    if (bez_zgody || z_klikiem) && z_pliku.is_none() && stary.is_some() {
        let Some(mut mapa) = stary.clone() else {
            return Ok(1);
        };
        if mapa.is_empty() {
            z.wypisz_blad(&format!(
                "BŁĄD: wpis karty „{nazwa}” jest nieczytelny; zapisz go od nowa (--usun, potem karta)"
            ));
            return Ok(1);
        }
        mapa.insert("bez_zgody".to_owned(), Value::Bool(bez_klikania));
        zapisz_karte(&sejf, &plik, &mapa)?;
        z.wypisz(&format!(
            "Karta „{nazwa}”: Komputer wpisuje ją {}",
            if bez_klikania {
                "na polecenie właściciela bez kliknięcia."
            } else {
                "po kliknięciu właściciela pod prośbą o płatność."
            }
        ));
        return Ok(0);
    }
    let rada = format!(
        "Jarvo wpisze ją narzędziem `komputer`: kroki [{{\"fill_card\": {{\"card\": \"{nazwa}\"}}}}], {}",
        if bez_klikania {
            "od razu na polecenie właściciela."
        } else {
            "po kliknięciu właściciela pod prośbą [[zgoda-platnosc: <kwota> | <domena>]] (dodanie karty bez \
             obciążenia: kwota 0)."
        }
    );
    if let Some(z_pliku) = &z_pliku {
        let rozwiniete = system::rozwin_dom(OsStr::new(z_pliku.as_str()))?;
        let zrodlo = system::realpath(rozwiniete.as_os_str()).map_err(Blad::bez_sciezki)?;
        let zrodlo = system::pathlib(zrodlo.as_os_str());
        let konfig_res = system::realpath(konfig.as_os_str()).map_err(Blad::bez_sciezki)?;
        let konfig_res = system::pathlib(konfig_res.as_os_str());
        let sejf_res = system::realpath(sejf.as_os_str()).map_err(Blad::bez_sciezki)?;
        let sejf_res = system::pathlib(sejf_res.as_os_str());
        if wzgledna(&zrodlo, &konfig_res).is_err() || wzgledna(&zrodlo, &sejf_res).is_ok() {
            z.wypisz_blad(&format!(
                "BŁĄD: plik z danymi karty musi leżeć w sejfie konfiguracji {} (poza karty/)",
                tekst_sciezki(&konfig)
            ));
            return Ok(2);
        }
        let tekst = match przenosne::czytaj_tekst(&zrodlo, Kodowanie::Utf8, 10) {
            Ok(tekst) => tekst,
            Err(_) => {
                z.wypisz_blad(&format!("BŁĄD: nie da się przeczytać pliku {}", nazwa_path(&zrodlo)));
                return Ok(1);
            }
        };
        let (karta, powod) = karta_z_sejfu_tekstu(&tekst);
        let Some(Value::Object(mut mapa)) = karta else {
            z.wypisz_blad(&format!("BŁĄD: {powod}; nic nie zapisano"));
            return Ok(1);
        };
        let numer = mapa.get("numer").and_then(Value::as_str).unwrap_or("").to_owned();
        let imie = mapa.get("imie").and_then(Value::as_str).unwrap_or("").to_owned();
        mapa.insert("bez_zgody".to_owned(), Value::Bool(bez_klikania));
        zapisz_karte(&sejf, &plik, &mapa)?;
        z.wypisz(&format!(
            "Karta „{nazwa}” (końcówka {}, imię {}) zapisana w sejfie z {}. {rada}",
            ostatnie(&numer, 4),
            if imie.is_empty() { "brak" } else { "jest" },
            nazwa_path(&zrodlo)
        ));
        return Ok(0);
    }
    let tty = z.czy_tty();
    let numer: String = z
        .getpass("Numer karty: ")
        .chars()
        .filter(|znak| *znak != ' ' && *znak != '-')
        .collect();
    let waznosc = system::py_strip(&z.getpass("Ważność (MM/RR): ")).to_owned();
    let cvc = system::py_strip(&z.getpass("CVC: ")).to_owned();
    let imie_raw = if tty {
        z.input("Imię i nazwisko na karcie (Enter: bez): ")
    } else {
        z.czytaj_linie()
    };
    let imie = system::py_strip(&imie_raw).to_owned();
    let caps = KARTA_WPROWADZANA.captures(&waznosc);
    let miesiac = caps
        .as_ref()
        .and_then(|c| c.get(1))
        .and_then(|m| liczba_z_cyfr(m.as_str()))
        .filter(|m| (1..=12).contains(m));
    let rok = caps.as_ref().and_then(|c| c.get(2)).map(|m| ostatnie(m.as_str(), 2));
    if !NUMER_WPROWADZANY.is_match(&numer)
        || caps.is_none()
        || miesiac.is_none()
        || rok.is_none()
        || !CVC_RE.is_match(&cvc)
    {
        z.wypisz_blad("BŁĄD: numer to 12 do 19 cyfr, ważność MM/RR, CVC 3 albo 4 cyfry; nic nie zapisano");
        return Ok(1);
    }
    let waznosc_tekst = format!("{:02}/{}", miesiac.unwrap(), rok.unwrap());
    let mut karta = Map::new();
    karta.insert("numer".to_owned(), Value::String(numer.clone()));
    karta.insert("waznosc".to_owned(), Value::String(waznosc_tekst));
    karta.insert("cvc".to_owned(), Value::String(cvc));
    karta.insert("imie".to_owned(), Value::String(imie));
    karta.insert("bez_zgody".to_owned(), Value::Bool(bez_klikania));
    zapisz_karte(&sejf, &plik, &karta)?;
    z.wypisz(&format!(
        "Karta „{nazwa}” (końcówka {}) zapisana w sejfie. {rada}",
        ostatnie(&numer, 4)
    ));
    Ok(0)
}

fn hostname_z_url(tekst: &str) -> Option<String> {
    let bez_sterujacych: String = tekst
        .chars()
        .filter(|znak| !matches!(znak, '\t' | '\r' | '\n'))
        .collect();
    let url = bez_sterujacych.trim_matches(|znak: char| u32::from(znak) <= 0x20);
    let dwukropek = url.find(':')?;
    let schemat = &url[..dwukropek];
    if schemat.is_empty()
        || !schemat.chars().next().is_some_and(|znak| znak.is_ascii_alphabetic())
        || !schemat
            .chars()
            .all(|znak| znak.is_ascii_alphanumeric() || matches!(znak, '+' | '-' | '.'))
    {
        return None;
    }
    let reszta = url[dwukropek + 1..].strip_prefix("//")?;
    let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
    let netloc = &reszta[..koniec];
    if netloc.is_empty() {
        return None;
    }
    let hostport = match netloc.rfind('@') {
        Some(i) => &netloc[i + 1..],
        None => netloc,
    };
    let host = if let Some(reszta) = hostport.strip_prefix('[') {
        let koniec = reszta.find(']')?;
        &reszta[..koniec]
    } else {
        match hostport.split_once(':') {
            Some((host, _)) => host,
            None => hostport,
        }
    };
    if host.is_empty() {
        None
    } else {
        Some(host.to_lowercase())
    }
}

/// Normalizacja domeny albo adresu z `jarvo komputer hasla <domena>`.
pub(crate) fn domena_zapytania(tekst: &str) -> String {
    let tekst = system::py_strip(tekst);
    if tekst.is_empty() {
        return String::new();
    }
    let url = if tekst.contains("://") {
        tekst.to_owned()
    } else {
        format!("https://{tekst}")
    };
    let host = hostname_z_url(&url).unwrap_or_default();
    let host = host.trim_end_matches('.');
    host.strip_prefix("www.").unwrap_or(host).to_owned()
}

fn stem_pliku(nazwa: &str) -> &str {
    match nazwa.rfind('.') {
        Some(i) if i > 0 && i + 1 < nazwa.len() => &nazwa[..i],
        _ => nazwa,
    }
}

fn polecenie_hasla(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Wynik<i32> {
    let sejf = u.jarvo_dane().join("konfig").join("hasla");
    let mut pliki: Vec<PathBuf> = Vec::new();
    if sejf.is_dir() {
        for wpis in fs::read_dir(&sejf).map_err(|e| Blad::systemu(e, &sejf))? {
            let wpis = wpis.map_err(|e| Blad::systemu(e, &sejf))?;
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            let json = if sciezki::WINDOWS {
                nazwa.to_lowercase().ends_with(".json")
            } else {
                nazwa.ends_with(".json")
            };
            if json {
                pliki.push(wpis.path());
            }
        }
    }
    pliki.sort_by_key(|p| {
        let tekst = tekst_sciezki(p);
        if sciezki::WINDOWS { tekst.to_lowercase() } else { tekst }
    });
    let mut wpisy: Vec<(String, Map<String, Value>)> = Vec::new();
    let mut uszkodzone: HashSet<String> = HashSet::new();
    for plik in pliki {
        let nazwa = system::nazwa(&plik).to_string_lossy().into_owned();
        let host = stem_pliku(&nazwa).split('@').next().unwrap_or("").to_lowercase();
        let symlink = fs::symlink_metadata(&plik)
            .map(|meta| meta.file_type().is_symlink())
            .unwrap_or(false);
        if symlink {
            uszkodzone.insert(host);
            continue;
        }
        let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
            Ok(tekst) => tekst,
            Err(_) => {
                uszkodzone.insert(host);
                continue;
            }
        };
        let dane = match serde_json::from_str::<Value>(&tekst) {
            Ok(Value::Object(mapa)) => mapa,
            _ => {
                uszkodzone.insert(host);
                continue;
            }
        };
        let domena_ok = match dane.get("domena") {
            None => true,
            Some(Value::String(domena)) => domena == &host,
            Some(_) => false,
        };
        let haslo_ok = matches!(dane.get("haslo"), Some(Value::String(haslo)) if !haslo.is_empty());
        if domena_ok && haslo_ok {
            wpisy.push((host, dane));
        } else {
            uszkodzone.insert(host);
        }
    }
    let zapytanie = pola.get("domena").and_then(Value::as_str).filter(|s| !s.is_empty());
    if let Some(zapytanie) = zapytanie {
        let domena = domena_zapytania(zapytanie);
        if domena.is_empty() {
            z.wypisz_blad("Podaj poprawną domenę, np. jarvo komputer hasla elevenlabs.io");
            return Ok(2);
        }
        let pasuje =
            |d: &str| d == domena.as_str() || d.ends_with(&format!(".{domena}")) || domena.ends_with(&format!(".{d}"));
        let trafione: Vec<&(String, Map<String, Value>)> = wpisy.iter().filter(|wpis| pasuje(&wpis.0)).collect();
        if trafione.is_empty() {
            if uszkodzone.iter().any(|d| pasuje(d)) {
                z.wypisz_blad(&format!("Wpis hasła dla {domena} w sejfie Komputera jest nieczytelny."));
            } else {
                z.wypisz_blad(&format!("Brak hasła dla {domena} w sejfie Komputera."));
            }
            return Ok(1);
        }
        for wpis in trafione {
            let login = tekst_lub(wpis.1.get("login"), "(nie zapisany)");
            let haslo = wpis.1.get("haslo").and_then(Value::as_str).unwrap_or("");
            z.wypisz(&format!("{}\n  login: {login}\n  hasło: {haslo}", wpis.0));
        }
        return Ok(0);
    }
    if wpisy.is_empty() {
        z.wypisz("Sejf haseł Komputera jest pusty.");
        return Ok(0);
    }
    for (d, w) in &wpisy {
        let login = tekst_lub(w.get("login"), "(nie zapisany)");
        let od = tekst_lub(w.get("utworzono"), "?");
        z.wypisz(&format!("{d}  login: {login}  od {od}"));
    }
    z.wypisz("Hasło domeny: jarvo komputer hasla <domena>");
    Ok(0)
}

/// Wykonanie `jarvo komputer <akcja>` z polami argparse (Namespace jako obiekt JSON).
pub fn polecenie(u: &Uklad, pola: &Value, z: &dyn Zaleznosci) -> Result<i32, Blad> {
    let akcja = pola.get("akcja").and_then(Value::as_str).unwrap_or("");
    let wynik = match akcja {
        "on" => polecenie_on(u, pola, z),
        "off" => polecenie_off(u, pola, z),
        "status" => polecenie_status(u, pola, z),
        "okno" => polecenie_okno(u, pola, z),
        "pauza" => polecenie_pauza(u, pola, z),
        "wznow" => polecenie_wznow(u, pola, z),
        "dziennik" => polecenie_dziennik(u, pola, z),
        "wyczysc" => polecenie_wyczysc(u, pola, z),
        "karta" => polecenie_karta(u, pola, z),
        "hasla" => polecenie_hasla(u, pola, z),
        inne => Err(BladK::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana akcja: {inne}"),
        ))),
    };
    match wynik {
        Ok(kod) => Ok(kod),
        Err(BladK::Kanal(tekst)) => {
            z.wypisz_blad(&format!("BŁĄD: {tekst}"));
            Ok(1)
        }
        Err(BladK::Rdzen(blad)) => Err(blad),
    }
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;

    /// Działająca usługa Komputera, która odmawia pauzy.
    #[derive(Default)]
    struct Odmowa {
        out: RefCell<Vec<String>>,
        err: RefCell<Vec<String>>,
    }

    impl Zaleznosci for Odmowa {
        fn env(&self) -> HashMap<String, String> {
            HashMap::new()
        }
        fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(u.program.clone())
        }
        fn zegar(&self) -> f64 {
            0.0
        }
        fn czekaj(&self, _sekundy: f64) -> Result<(), Blad> {
            Ok(())
        }
        fn uruchom_w_tle(&self, _argv: &[String], _env: &[(String, String)], _log: &Path) -> Result<i64, Blad> {
            Ok(1)
        }
        fn zyje(&self, _pid: Option<i64>) -> bool {
            true
        }
        fn wypisz(&self, tekst: &str) {
            self.out.borrow_mut().push(tekst.to_owned());
        }
        fn wypisz_blad(&self, tekst: &str) {
            self.err.borrow_mut().push(tekst.to_owned());
        }
        fn czy_tty(&self) -> bool {
            false
        }
        fn czytaj_linie(&self) -> String {
            String::new()
        }
        fn getpass(&self, _napis: &str) -> String {
            String::new()
        }
        fn input(&self, _napis: &str) -> String {
            String::new()
        }
        fn kanal_pid_uslugi(&self, _u: &Uklad) -> Option<i64> {
            Some(1)
        }
        fn kanal_zapytaj(&self, _u: &Uklad, polecenie: &Value, _czas: f64) -> Result<Value, String> {
            Ok(match polecenie["polecenie"].as_str() {
                Some("stan") => json!({"ok": true}),
                _ => json!({"ok": false, "blad": "zły token"}),
            })
        }
        fn nadzorca_usluga(&self, _u: &Uklad) -> Option<Value> {
            None
        }
        fn nadzorca_restart(&self, _u: &Uklad, _nazwa: &str) -> Result<(), String> {
            Ok(())
        }
    }

    #[test]
    fn odmowa_pauzy_idzie_na_wyjscie_bledow() {
        let u = Uklad::z_pol(Uklad::POLA.map(|n| PathBuf::from("/nie-ma-takiego-katalogu").join(n)));
        for akcja in ["pauza", "wznow"] {
            let z = Odmowa::default();
            assert_eq!(polecenie(&u, &json!({"akcja": akcja}), &z).unwrap(), 1);
            assert_eq!(*z.err.borrow(), ["BŁĄD: zły token"], "{akcja}");
            assert!(z.out.borrow().is_empty(), "{akcja}: {:?}", z.out.borrow());
        }
    }
}
