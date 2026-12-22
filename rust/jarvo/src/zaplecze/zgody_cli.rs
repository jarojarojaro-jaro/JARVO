//! Kontrola `jarvo doctor` dla wtyczki zgód (`jarvo/zgody_cli.py` z c69cbc2b): profil hosta i profile bramy,
//! konfiguracja `plugins.enabled`, pliki wtyczki, start działającej bramy i błędy ładowania w logach Hermesa.
//!
//! Bez Pythona: `config.yaml` czytamy własnym parserem (`yaml`), czas i logi liczymy natywnie. Obecność środowiska
//! Hermesa sprawdzamy tak jak oryginał (ścieżka interpretera z `srodowisko::hermes_python`), ale go nie uruchamiamy.

use std::collections::BTreeSet;
use std::fs::{self, File};
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::UNIX_EPOCH;

use chrono::{FixedOffset, Local, NaiveDate, NaiveDateTime, TimeZone};
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::Blad;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::{flota, lekki_profil, nadzorca, srodowisko};

use super::yaml;

const NAZWA: &str = "jarvo-zgody";
const SPRAWDZENIE: &str = "zgody w profilach";
const LADOWANIE: &str = "wtyczki bramy";
const OGON_LOGU: u64 = 3 * 1024 * 1024;
const TOLERANCJA_STARTU: f64 = 1.0;

static CZAS_LINII: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d),(\d{3})\b").expect("wzór czasu logu"));

static NIEZALADOWANA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(concat!(
        r"(?m)^(\d{4}-\d\d-\d\d \d\d:\d\d:\d\d),(\d{3}) \S+(?: \[[^\]]+\])? hermes_cli\.plugins: ",
        r"(?:Failed to load plugin '(jarvo-[^']+)'|Plugin '(jarvo-[^']+)'[^\n]*",
        r"(?:\bskipped\b|\bnot loaded\b|has no register\(\) function))"
    ))
    .expect("wzór błędu ładowania wtyczki")
});

fn wynik(stan: &str, opis: impl Into<String>, rada: impl Into<String>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(SPRAWDZENIE.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.into()));
    mapa.insert("rada".to_owned(), Value::String(rada.into()));
    Value::Object(mapa)
}

fn wynik_ladowania(stan: &str, opis: impl Into<String>, rada: impl Into<String>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(LADOWANIE.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.into()));
    mapa.insert("rada".to_owned(), Value::String(rada.into()));
    Value::Object(mapa)
}

fn python_hermesa(u: &Uklad) -> Option<PathBuf> {
    let biez = srodowisko::biezace(u);
    let checkout = biez.get("hermes").and_then(Value::as_str).filter(|s| !s.is_empty())?;
    let python = srodowisko::hermes_python(Path::new(checkout));
    python.is_file().then_some(python)
}

fn domy_bramy(u: &Uklad) -> Vec<(String, PathBuf)> {
    let mut wynik = vec![("host".to_owned(), u.dane.clone())];
    let mut wpisy: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(rd) = fs::read_dir(u.dane.join("profiles")) {
        for wpis in rd.flatten() {
            let p = wpis.path();
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if p.is_dir() && nazwa != lekki_profil::PROFIL && p.join("config.yaml").is_file() {
                wpisy.push((nazwa, p));
            }
        }
    }
    wpisy.sort_by(|a, b| a.0.cmp(&b.0));
    wynik.extend(wpisy);
    wynik
}

#[derive(Debug, Clone, Copy)]
enum Strefa {
    Lokalna,
    Stala(i32),
}

fn epoch_f64(t: std::time::SystemTime) -> f64 {
    match t.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -(e.duration().as_secs_f64()),
    }
}

#[cfg(unix)]
fn odswiez_strefe() {
    // SAFETY: tzset czyta TZ i odświeża strefę lokalną procesu; CLI jest jednowątkowe.
    unsafe {
        libc::tzset();
    }
}

#[cfg(not(unix))]
fn odswiez_strefe() {}

fn czas_z_linii(data: &str, ms: &str, strefa: Strefa) -> Option<f64> {
    let ms: i64 = ms.parse().ok()?;
    let naiwny = NaiveDateTime::parse_from_str(data, "%Y-%m-%d %H:%M:%S").ok()?;
    let naiwny = naiwny + chrono::Duration::milliseconds(ms);
    match strefa {
        Strefa::Lokalna => {
            odswiez_strefe();
            match Local.from_local_datetime(&naiwny) {
                chrono::LocalResult::Single(dt) => Some(dt.timestamp_micros() as f64 / 1_000_000.0),
                chrono::LocalResult::Ambiguous(dt, _) => Some(dt.timestamp_micros() as f64 / 1_000_000.0),
                chrono::LocalResult::None => None,
            }
        }
        Strefa::Stala(off) => {
            let tz = FixedOffset::east_opt(off)?;
            let dt = tz.from_local_datetime(&naiwny).single()?;
            Some(dt.timestamp_micros() as f64 / 1_000_000.0)
        }
    }
}

fn strefa_pliku(sciezka: &Path, tekst: &str, domyslna: Strefa) -> Strefa {
    let Some(m) = CZAS_LINII.captures_iter(tekst).last() else {
        return domyslna;
    };
    let (Some(data), Some(ms)) = (m.get(1), m.get(2)) else {
        return domyslna;
    };
    let Some(naiwny_utc) = czas_z_linii(data.as_str(), ms.as_str(), Strefa::Stala(0)) else {
        return domyslna;
    };
    let Ok(meta) = fs::metadata(sciezka) else {
        return domyslna;
    };
    let Ok(mtime) = meta.modified() else {
        return domyslna;
    };
    let mtime = epoch_f64(mtime);
    let roznica = naiwny_utc - mtime;
    let przesuniecie = (roznica / 900.0).round_ties_even() * 900.0;
    if (-12.0 * 3600.0..=14.0 * 3600.0).contains(&przesuniecie) && (roznica - przesuniecie).abs() <= 120.0 {
        Strefa::Stala(przesuniecie as i32)
    } else {
        domyslna
    }
}

fn czytaj_log(sciezka: &Path) -> (Option<String>, bool) {
    let Ok(mut plik) = File::open(sciezka) else {
        return (None, false);
    };
    let Ok(meta) = plik.metadata() else {
        return (None, false);
    };
    let rozmiar = meta.len();
    let obciety = rozmiar > OGON_LOGU;
    let start = if obciety { rozmiar - OGON_LOGU } else { 0 };
    if plik.seek(SeekFrom::Start(start)).is_err() {
        return (None, false);
    }
    let mut dane = Vec::new();
    if plik.read_to_end(&mut dane).is_err() {
        return (None, false);
    }
    (Some(String::from_utf8_lossy(&dane).into_owned()), obciety)
}

fn skanuj_ladowanie(u: &Uklad, start: f64, strefa: Option<Strefa>) -> (Vec<(String, String)>, Vec<String>) {
    let mut braki: Vec<(String, String)> = Vec::new();
    let mut niepelne: Vec<String> = Vec::new();
    let domyslna = strefa.unwrap_or(Strefa::Lokalna);
    let prog = start - TOLERANCJA_STARTU;
    for (imie, dom) in domy_bramy(u) {
        let log = dom.join("logs").join("errors.log");
        let kopia = dom.join("logs").join("errors.log.1");
        let ma_kopie = kopia.exists();
        if !log.is_file() && !ma_kopie {
            continue;
        }
        let sciezki: Vec<&Path> = if ma_kopie { vec![&kopia, &log] } else { vec![&log] };
        let mut czesci: Vec<(String, Strefa)> = Vec::new();
        let mut niepelny = false;
        let mut obciety_caly = false;
        for p in sciezki {
            let (tekst, obciety) = czytaj_log(p);
            let Some(tekst) = tekst else {
                niepelny = true;
                continue;
            };
            let tz = strefa.unwrap_or_else(|| strefa_pliku(p, &tekst, domyslna));
            czesci.push((tekst, tz));
            obciety_caly = obciety_caly || obciety;
        }
        let mut najstarszy: Option<f64> = None;
        for (tekst, tz) in &czesci {
            if najstarszy.is_none()
                && let Some(m0) = CZAS_LINII.captures(tekst)
                && let Some(d) = m0.get(1)
                && let Some(ms) = m0.get(2)
            {
                najstarszy = czas_z_linii(d.as_str(), ms.as_str(), *tz);
            }
            for m in NIEZALADOWANA.captures_iter(tekst) {
                let (Some(d), Some(ms)) = (m.get(1), m.get(2)) else {
                    continue;
                };
                let Some(wtyczka) = m.get(3).or(m.get(4)) else {
                    continue;
                };
                let kiedy = czas_z_linii(d.as_str(), ms.as_str(), *tz);
                let wtyczka = wtyczka.as_str().to_owned();
                if kiedy.is_some_and(|k| k >= prog) && !braki.iter().any(|(p, w)| p == &imie && w == &wtyczka) {
                    braki.push((imie.clone(), wtyczka));
                }
            }
        }
        if niepelny || ((ma_kopie || obciety_caly) && najstarszy.is_none_or(|n| n > prog)) {
            niepelne.push(imie);
        }
    }
    (braki, niepelne)
}

fn timestamp_lokalny(naiwny: NaiveDateTime) -> Option<f64> {
    odswiez_strefe();
    match Local.from_local_datetime(&naiwny) {
        chrono::LocalResult::Single(dt) => Some(dt.timestamp_micros() as f64 / 1_000_000.0),
        chrono::LocalResult::Ambiguous(dt, _) => Some(dt.timestamp_micros() as f64 / 1_000_000.0),
        chrono::LocalResult::None => None,
    }
}

fn parsuj_iso(tekst: &str) -> Option<f64> {
    if let Ok(dt) = chrono::DateTime::<FixedOffset>::parse_from_rfc3339(tekst) {
        return Some(dt.timestamp_micros() as f64 / 1_000_000.0);
    }
    for fmt in [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d %H:%M",
    ] {
        if let Ok(naiwny) = NaiveDateTime::parse_from_str(tekst, fmt) {
            return timestamp_lokalny(naiwny);
        }
    }
    if let Ok(data) = NaiveDate::parse_from_str(tekst, "%Y-%m-%d") {
        let naiwny = data.and_hms_opt(0, 0, 0)?;
        return timestamp_lokalny(naiwny);
    }
    None
}

pub(crate) fn dzialajaca_brama(u: &Uklad) -> Option<(i64, f64)> {
    let stan = nadzorca::stan_z_pliku(u);
    let mapa = stan.as_object()?;
    if !mapa.get("dziala").is_some_and(prawdziwa) {
        return None;
    }
    let brama = mapa
        .get("uslugi")
        .and_then(Value::as_object)
        .and_then(|m| m.get("brama"))
        .and_then(Value::as_object)?;
    if brama.get("stan").and_then(Value::as_str) != Some("dziala") {
        return None;
    }
    let od_val = brama.get("od")?;
    if !prawdziwa(od_val) {
        return None;
    }
    let pid = brama.get("pid").and_then(Value::as_i64)?;
    if pid <= 0 {
        return None;
    }
    let odcisk = brama.get("odcisk").and_then(Value::as_str)?;
    if odcisk.is_empty() {
        return None;
    }
    if nadzorca::odcisk_procesu(Some(pid)).as_deref() != Some(odcisk) {
        return None;
    }
    let od_tekst = tekst_pythona(od_val);
    let start = parsuj_iso(&od_tekst)?;
    Some((pid, start))
}

fn start_bramy(u: &Uklad) -> Option<f64> {
    dzialajaca_brama(u).map(|(_, start)| start)
}

fn nazwa_bledu_io(e: &std::io::Error) -> String {
    match e.kind() {
        std::io::ErrorKind::NotFound => "FileNotFoundError",
        std::io::ErrorKind::PermissionDenied => "PermissionError",
        _ => "OSError",
    }
    .to_owned()
}

pub(crate) fn profile(u: &Uklad) -> Result<Vec<Value>, String> {
    if python_hermesa(u).is_none() {
        return Err("brak środowiska Hermesa".to_owned());
    }
    let mut wynik = Vec::new();
    for (imie, dom) in domy_bramy(u) {
        let mut blad: Option<String> = None;
        let mut wl: Vec<String> = Vec::new();
        match fs::read(dom.join("config.yaml")) {
            Ok(bajty) => match String::from_utf8(bajty) {
                Ok(tekst) => match yaml::wlaczone_wtyczki(&tekst) {
                    Ok(lista) => wl = lista,
                    Err(e) => blad = Some(e),
                },
                Err(_) => blad = Some("UnicodeDecodeError".to_owned()),
            },
            Err(e) => blad = Some(nazwa_bledu_io(&e)),
        }
        let wlaczona = wl.iter().any(|n| n.as_str() == NAZWA);
        let wt = dom.join("plugins").join(NAZWA);
        let lacze = przenosne::jest_dowiazaniem(&wt);
        let od = if lacze {
            fs::symlink_metadata(&wt)
                .ok()
                .and_then(|m| m.modified().ok())
                .map(epoch_f64)
        } else {
            None
        };
        let jest = wt.join("plugin.yaml").is_file() && wt.join("__init__.py").is_file();
        let mut mapa = Map::new();
        mapa.insert("profil".to_owned(), Value::String(imie));
        mapa.insert("wlaczona".to_owned(), Value::Bool(wlaczona));
        mapa.insert("jest".to_owned(), Value::Bool(jest));
        mapa.insert(
            "wtyczka_od".to_owned(),
            od.and_then(serde_json::Number::from_f64)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
        mapa.insert("blad".to_owned(), blad.map(Value::String).unwrap_or(Value::Null));
        wynik.push(Value::Object(mapa));
    }
    Ok(wynik)
}

pub(crate) fn sprawdzenie(u: &Uklad) -> Result<Value, Blad> {
    sprawdzenie_od(u, None, None, true)
}

pub(crate) fn sprawdzenie_od(
    u: &Uklad,
    flota_agenci: Option<&[String]>,
    start: Option<f64>,
    z_bramy: bool,
) -> Result<Value, Blad> {
    if !u.dane.join("config.yaml").is_file() {
        return Ok(wynik(
            "uwaga",
            "nie sprawdzone (brak <dane>/config.yaml: Jarvo nie jest zainstalowane)",
            "",
        ));
    }
    let stan = match profile(u) {
        Ok(s) => s,
        Err(tekst) => {
            return Ok(wynik(
                "uwaga",
                format!("nie sprawdzone ({tekst})"),
                "Uruchom instalację ponownie.",
            ));
        }
    };
    let oczekiwane: Vec<String> = match flota_agenci {
        Some(lista) => lista.to_vec(),
        None => flota::agenci_buildu(u)?,
    };
    if flota_agenci.is_none() && oczekiwane.is_empty() {
        return Ok(wynik(
            "uwaga",
            "nie można ustalić listy profili floty z BUILD.json",
            "Sprawdź instalację floty.",
        ));
    }
    let mut floty: BTreeSet<String> = oczekiwane.iter().cloned().collect();
    floty.insert("host".to_owned());
    let obecne: BTreeSet<String> = stan
        .iter()
        .filter_map(Value::as_object)
        .filter_map(|m| m.get("profil"))
        .map(tekst_pythona)
        .collect();
    let brakujace: Vec<String> = floty
        .difference(&obecne)
        .filter(|n| n.as_str() != lekki_profil::PROFIL)
        .cloned()
        .collect();
    if !brakujace.is_empty() {
        return Ok(wynik(
            "blad",
            format!("brak profilu lub konfiguracji: {}", brakujace.join(", ")),
            "Sprawdź instalację profili i ich config.yaml.",
        ));
    }
    let start = if z_bramy { start_bramy(u) } else { start };
    let mut bez_floty: Vec<String> = Vec::new();
    let mut bez_innych: Vec<String> = Vec::new();
    let mut po_starcie: Vec<String> = Vec::new();
    for p in &stan {
        let Some(m) = p.as_object() else {
            continue;
        };
        let imie = m.get("profil").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        if imie.as_str() == lekki_profil::PROFIL {
            continue;
        }
        let wlaczona = m.get("wlaczona").is_some_and(prawdziwa);
        let jest = m.get("jest").is_some_and(prawdziwa);
        if !(wlaczona && jest) {
            if floty.contains(&imie) {
                bez_floty.push(imie);
            } else {
                bez_innych.push(imie);
            }
        } else if let Some(start) = start
            && let Some(od) = m.get("wtyczka_od").and_then(Value::as_f64)
            && od > start + 1.0
        {
            po_starcie.push(imie);
        }
    }
    if !bez_floty.is_empty() {
        return Ok(wynik(
            "blad",
            format!(
                "bez {NAZWA}: {} (zapisy plików i polecenia bez pytania)",
                bez_floty.join(", ")
            ),
            "Uruchom instalację ponownie: instalator dodaje wtyczkę zgód hostowi i każdemu profilowi floty.",
        ));
    }
    if !po_starcie.is_empty() {
        return Ok(wynik(
            "uwaga",
            format!(
                "brama nie widzi jeszcze wtyczki zgód w: {} (doszła po jej starcie; Hermes wczytuje wtyczki profilu raz)",
                po_starcie.join(", ")
            ),
            "jarvo serwis --restart brama",
        ));
    }
    if !bez_innych.is_empty() {
        return Ok(wynik(
            "uwaga",
            format!(
                "profile spoza floty bez {NAZWA}: {} (tam zapisy bez pytania)",
                bez_innych.join(", ")
            ),
            "Usuń taki profil albo skopiuj do niego wtyczkę z <dane>/plugins i włącz ją w jego config.yaml; potem jarvo serwis --restart brama.",
        ));
    }
    let profili = stan
        .iter()
        .filter_map(Value::as_object)
        .filter(|m| {
            m.get("profil")
                .map(tekst_pythona)
                .is_some_and(|n| n.as_str() != "host" && n.as_str() != lekki_profil::PROFIL)
        })
        .count();
    Ok(wynik(
        "ok",
        format!("host i {profili} profili z {NAZWA}: pliki i konfiguracja"),
        "",
    ))
}

pub(crate) fn sprawdzenie_ladowania(u: &Uklad) -> Value {
    match dzialajaca_brama(u) {
        Some((pid, start)) => sprawdzenie_ladowania_od(u, start, Some(pid)),
        None => wynik_ladowania("ok", "brama nie działa, sprawdzę po jej starcie", ""),
    }
}

pub(crate) fn sprawdzenie_ladowania_od(u: &Uklad, start: f64, pid: Option<i64>) -> Value {
    let (braki, niepelne) = skanuj_ladowanie(u, start, None);
    let et = match pid {
        Some(p) => format!(" (PID {p})"),
        None => String::new(),
    };
    if !braki.is_empty() {
        let lista = braki
            .iter()
            .map(|(p, w)| format!("{p}: {w}"))
            .collect::<Vec<_>>()
            .join(", ");
        let dodatek = if niepelne.is_empty() {
            String::new()
        } else {
            format!("; niepełny log w: {}", niepelne.join(", "))
        };
        return wynik_ladowania(
            "uwaga",
            format!(
                "od startu bramy{et} w logach są błędy ładowania wtyczek (mogą też pochodzić z innego wywołania Hermesa): {lista}{dodatek}"
            ),
            "jarvo serwis --restart brama",
        );
    }
    if !niepelne.is_empty() {
        return wynik_ladowania(
            "uwaga",
            format!(
                "brak pełnego dowodu ładowania wtyczek bramy{et} (errors.log nie sięga startu bramy w: {})",
                niepelne.join(", ")
            ),
            "",
        );
    }
    wynik_ladowania(
        "ok",
        format!("w logach od startu bramy{et} brak błędów ładowania wtyczek"),
        "",
    )
}
