//! Natywne wejście `jarvo skrypt poczekalnia`: poczekalnia skilli floty (lista, zatwierdzenie, odrzucenie).
//!
//! Logika z `jarvo skrypt poczekalnia` (wyrocznia 0a30e08f): odcisk SHA-256 wersji zmiany, skan treści
//! przez `jarvo_build::skan::skanuj_tekst`, brama `skills.write_approval` z `config.yaml` i log decyzji w
//! `<dane>/jarvo/poczekalnia.jsonl`. Zastosowanie zmiany idzie kodem Hermesa w jego Pythonie (`HERMES_SRC`/`HERMES_PY`),
//! jak w oryginale; natywnie nie odtwarzamy `write_approval` i nie osłabiamy kontroli.

use crate::evals_wyniki::{akcja_pomocy, akcja_pozycyjna, podparser, wypisz_stderr, wypisz_stdout};
use crate::kuznia::{BLOKUJE};
use crate::zgodnosc::{akcja_flaga};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use chrono::Local;
use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::skan::{self, Ustalenie};
use jarvo_build::yaml;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{
    dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry,
};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{nazwa_path, zlacz, zlacz_wiele};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::{Otoczenie, Proces};
use jarvo_narzedzia::profiles__sciezki;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use serde_json::{Map, Value, json};

const POLA_TEKSTU: [&str; 3] = ["content", "file_content", "new_string"];
const STARE_DNI: i64 = 14;

const OPIS_CLI: &str = r#"Poczekalnia skilli floty (docs/RSI.md §R1): skille, które agenci chcą sobie dopisać albo zmienić, czekają na zgodę
właściciela, zanim trafią do profilu. Bez modelu (0 tokenów).

Specjaliści mają w config.yaml `skills.write_approval: true`: zapis `skill_manage` Hermes odkłada do
`<profil>/pending/skills/<id>.json` zamiast do katalogu skilli. Ten skrypt zbiera poczekalnie wszystkich profili,
skanuje treść tymi samymi wzorcami co skille zewnętrzne (`scripts/skan_skilli.py`: wstrzyknięcia, sekrety,
pobierz-i-uruchom, ukryte znaki, groźny kod) i zatwierdza albo odrzuca wpis po decyzji właściciela.

    jarvo skrypt poczekalnia lista [--json]
    jarvo skrypt poczekalnia zatwierdz <agent> <id> --odcisk <12 znaków z listy>
    jarvo skrypt poczekalnia odrzuc <agent> <id> [--powod "…"]

- Odcisk = SHA-256 agenta, id i treści zmiany. Zgoda dotyczy dokładnie tej wersji: inna treść = inny odcisk = brak zgody.
- Ustalenie skanu `high`/`critical` blokuje zatwierdzenie (wpis do odrzucenia albo do przeglądu w repo).
- `brama_wylaczona`: profil, który sam tworzy skille (`creation_nudge_interval` > 0), a nie ma `write_approval`.
  Wdrożenie przywraca config z repo; do tego czasu zapisy omijają poczekalnię.
- Każda decyzja trafia do `<dane>/jarvo/poczekalnia.jsonl`.
Ostatnia linia wyjścia `lista` to JSON.
"#;

/// Skrót liczy się z wpisu, który Hermes zaraz zastosuje: zgoda i skan dotyczyły właśnie tej treści (`odcisk`).
const ZASTOSUJ: &str = r#"
import hashlib, json, sys
from tools import write_approval as wa
from tools.skill_manager_tool import apply_skill_pending
rec = wa.get_pending(wa.SKILLS, sys.argv[1])
if not rec:
    print(json.dumps({"success": False, "error": "wpis zniknął"})); sys.exit(0)
tresc = {"agent": sys.argv[2], "id": rec.get("id"), "payload": rec.get("payload")}
if hashlib.sha256(json.dumps(tresc, ensure_ascii=False, sort_keys=True).encode()).hexdigest()[:12] != sys.argv[3]:
    print(json.dumps({"success": False, "error": "wpis w poczekalni ma inną treść niż ta ze zgody"})); sys.exit(0)
res = json.loads(apply_skill_pending(rec["payload"]))
if res.get("success"):
    wa.discard_pending(wa.SKILLS, rec["id"])
print(json.dumps(res, ensure_ascii=False))
"#;

pub(crate) fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn system_exit(komunikat: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::SystemExit, komunikat)
}

fn blad_atrybutu(v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute 'get'", typ_pythona(v)),
    )
}

fn dane_domyslne() -> Result<PathBuf, Blad> {
    profiles__sciezki::dane(&Proces)
}

fn teraz_epoch() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn python_stem(nazwa: &str) -> String {
    match nazwa.rfind('.') {
        Some(i) if i > 0 => nazwa[..i].to_owned(),
        _ => nazwa.to_owned(),
    }
}

fn wartosc_str(v: Option<&Value>, domyslna: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslna.to_owned(),
    }
}

fn teksty(payload: &Map<String, Value>) -> Result<Vec<(String, String)>, Blad> {
    let nazwa = wartosc_str(payload.get("name"), "?");
    let plik = wartosc_str(payload.get("file_path"), "SKILL.md");
    let mut out = Vec::new();
    for klucz in POLA_TEKSTU {
        if let Some(Value::String(tekst)) = payload.get(klucz)
            && !tekst.is_empty()
        {
            out.push((format!("{nazwa}/{plik}"), tekst.clone()));
        }
    }
    let elementy: Vec<&Value> = match payload.get("operations") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(lista) => lista.iter().collect(),
            Value::Object(_) | Value::String(_) => Vec::new(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        },
        _ => Vec::new(),
    };
    for (i, op) in elementy.into_iter().enumerate() {
        let Value::Object(mapa) = op else {
            continue;
        };
        let plik_op = wartosc_str(mapa.get("file_path"), &plik);
        for klucz in POLA_TEKSTU {
            if let Some(Value::String(tekst)) = mapa.get(klucz)
                && !tekst.is_empty()
            {
                out.push((format!("{nazwa}/{plik_op}#op{}", i + 1), tekst.clone()));
            }
        }
    }
    Ok(out)
}

fn skanuj(payload: &Map<String, Value>) -> Result<Vec<Ustalenie>, Blad> {
    let mut out = Vec::new();
    for (rel, tekst) in teksty(payload)? {
        out.extend(skan::skanuj_tekst(&tekst, &rel));
    }
    Ok(out)
}

fn ustalenie_json(u: &Ustalenie) -> Value {
    let mut mapa = Map::new();
    mapa.insert("waga".to_owned(), Value::String(u.waga.clone()));
    mapa.insert("regula".to_owned(), Value::String(u.regula.clone()));
    mapa.insert("plik".to_owned(), Value::String(u.plik.clone()));
    mapa.insert("linia".to_owned(), Value::Number(u.linia.into()));
    mapa.insert("opis".to_owned(), Value::String(u.opis.clone()));
    Value::Object(mapa)
}

fn ustalenia_json(lista: &[Ustalenie]) -> Value {
    Value::Array(lista.iter().map(ustalenie_json).collect())
}

fn czy_blokuje(lista: &[Ustalenie]) -> bool {
    lista.iter().any(|u| BLOKUJE.contains(&u.waga.as_str()))
}

fn odcisk(agent: &str, rekord: &Map<String, Value>) -> String {
    let mut obj = Map::new();
    obj.insert("agent".to_owned(), Value::String(agent.to_owned()));
    obj.insert("id".to_owned(), rekord.get("id").cloned().unwrap_or(Value::Null));
    obj.insert(
        "payload".to_owned(),
        rekord.get("payload").cloned().unwrap_or(Value::Null),
    );
    let tresc = dumps(&Value::Object(obj), false, true, None);
    sha256_hex(tresc.as_bytes())[..12].to_owned()
}

fn odcisk_wartosci(agent: &str, rekord: &Value) -> Result<String, Blad> {
    let mapa = rekord.as_object().ok_or_else(|| blad_atrybutu(rekord))?;
    Ok(odcisk(agent, mapa))
}

fn payload_or_empty(rekord: &Value) -> Result<Map<String, Value>, Blad> {
    let mapa = rekord.as_object().ok_or_else(|| blad_atrybutu(rekord))?;
    match mapa.get("payload") {
        Some(Value::Object(payload)) => Ok(payload.clone()),
        Some(v) if prawdziwa(v) => Err(blad_atrybutu(v)),
        _ => Ok(Map::new()),
    }
}

fn profile(dane: &Path) -> Result<Vec<(String, PathBuf)>, Blad> {
    let katalog = zlacz(dane, "profiles");
    if !katalog.is_dir() {
        return Ok(Vec::new());
    }
    let wpisy = fs::read_dir(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let mut wynik = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, &katalog))?;
        let sciezka = system::pathlib(wpis.path().as_os_str());
        if sciezka.is_dir() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            wynik.push((nazwa, sciezka));
        }
    }
    wynik.sort_by(|a, b| {
        system::normcase(a.1.as_os_str()).cmp(&system::normcase(b.1.as_os_str()))
    });
    Ok(wynik)
}

fn python_int_string_positive(s: &str) -> bool {
    if let Some(n) = parsuj::<i128>(s) {
        return n > 0;
    }
    let tekst = system::py_strip(s);
    let mut znaki = tekst.chars().peekable();
    let neg = match znaki.peek().copied() {
        Some('-') => {
            znaki.next();
            true
        }
        Some('+') => {
            znaki.next();
            false
        }
        _ => false,
    };
    let mut jakakolwiek = false;
    let mut poprzednia_cyfra = false;
    let mut niezerowa = false;
    while let Some(c) = znaki.next() {
        if c == '_' {
            if !poprzednia_cyfra || znaki.peek().copied().and_then(wartosc_cyfry).is_none() {
                return false;
            }
            poprzednia_cyfra = false;
            continue;
        }
        let Some(cyfra) = wartosc_cyfry(c) else {
            return false;
        };
        jakakolwiek = true;
        poprzednia_cyfra = true;
        if cyfra != 0 {
            niezerowa = true;
        }
    }
    jakakolwiek && poprzednia_cyfra && niezerowa && !neg
}

fn python_int_positive(v: &Value) -> bool {
    if !prawdziwa(v) {
        return false;
    }
    match v {
        Value::Bool(_) => true,
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return i > 0;
            }
            if let Some(u) = n.as_u64() {
                return u > 0;
            }
            if let Some(f) = n.as_f64() {
                return f.is_finite() && f.trunc() > 0.0;
            }
            false
        }
        Value::String(s) => python_int_string_positive(s),
        Value::Null | Value::Array(_) | Value::Object(_) => false,
    }
}

fn wczytaj_yaml(profil: &Path) -> Value {
    let plik = zlacz(profil, "config.yaml");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Value::Object(Map::new()),
    };
    match yaml::parsuj(&tekst) {
        Ok(v) if prawdziwa(&v) => v,
        _ => Value::Object(Map::new()),
    }
}

fn brama(profil: &Path) -> Result<(bool, bool), Blad> {
    let root = wczytaj_yaml(profil);
    let root_map = root.as_object().ok_or_else(|| blad_atrybutu(&root))?;
    let skills_val = root_map.get("skills").cloned().unwrap_or(Value::Null);
    let skills = if prawdziwa(&skills_val) {
        match skills_val {
            Value::Object(mapa) => mapa,
            inne => return Err(blad_atrybutu(&inne)),
        }
    } else {
        Map::new()
    };
    let write_approval = skills
        .get("write_approval")
        .cloned()
        .unwrap_or(Value::Bool(false));
    let tekst = tekst_pythona(&write_approval);
    let wlaczona = matches!(
        system::py_strip(&tekst).to_lowercase().as_str(),
        "true" | "on" | "yes" | "1" | "approve" | "enabled"
    );
    let nudge = skills
        .get("creation_nudge_interval")
        .cloned()
        .unwrap_or(Value::Null);
    let tworzy = python_int_positive(&nudge);
    Ok((wlaczona, tworzy))
}

fn nieczytelny(agent: &str, stem: &str) -> Value {
    let mut obj = Map::new();
    obj.insert("agent".to_owned(), Value::String(agent.to_owned()));
    obj.insert("id".to_owned(), Value::String(stem.to_owned()));
    obj.insert(
        "blad".to_owned(),
        Value::String("nieczytelny wpis".to_owned()),
    );
    Value::Object(obj)
}

fn wpisy(dane: &Path, teraz: f64) -> Result<Vec<Value>, Blad> {
    let mut wynik = Vec::new();
    for (agent, profil) in profile(dane)? {
        let katalog = zlacz_wiele(&profil, &["pending", "skills"]);
        if !katalog.is_dir() {
            continue;
        }
        let wpisy_katalogu = match fs::read_dir(&katalog) {
            Ok(wpisy) => wpisy,
            Err(_) => continue,
        };
        let mut pliki: Vec<(String, PathBuf)> = Vec::new();
        for wpis in wpisy_katalogu.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            let pasuje = if cfg!(windows) {
                nazwa.to_lowercase().ends_with(".json")
            } else {
                nazwa.ends_with(".json")
            };
            if !pasuje {
                continue;
            }
            let sciezka = system::pathlib(wpis.path().as_os_str());
            pliki.push((nazwa, sciezka));
        }
        pliki.sort_by(|a, b| {
            system::normcase(a.1.as_os_str()).cmp(&system::normcase(b.1.as_os_str()))
        });
        for (nazwa_pliku, plik) in pliki {
            let stem = python_stem(&nazwa_pliku);
            let tresc = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
                Ok(tekst) => tekst,
                Err(_) => {
                    wynik.push(nieczytelny(&agent, &stem));
                    continue;
                }
            };
            let wartosc: Value = match serde_json::from_str(&tresc) {
                Ok(v) => v,
                Err(_) => {
                    wynik.push(nieczytelny(&agent, &stem));
                    continue;
                }
            };
            let rekord = match wartosc.as_object() {
                Some(mapa) => mapa,
                None => return Err(blad_atrybutu(&wartosc)),
            };
            let puste: Map<String, Value> = Map::new();
            let payload: &Map<String, Value> = match rekord.get("payload") {
                Some(Value::Object(mapa)) => mapa,
                Some(v) if prawdziwa(v) => return Err(blad_atrybutu(v)),
                _ => &puste,
            };
            let ustalenia = skanuj(payload)?;
            let utworzono = match rekord.get("created_at") {
                Some(v) if prawdziwa(v) => float_json(v)?,
                _ => teraz,
            };
            let dni = ((teraz - utworzono) / 86400.0).floor() as i64;
            let id = match rekord.get("id") {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => Value::String(stem.clone()),
            };
            let akcja = match payload.get("action") {
                Some(v) => v.clone(),
                None => match rekord.get("action") {
                    Some(v) => v.clone(),
                    None => Value::String(String::new()),
                },
            };
            let skill = payload
                .get("name")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let plik_pola = match payload.get("file_path") {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => Value::String(String::new()),
            };
            let opis = rekord
                .get("summary")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let skad = if rekord.get("origin").and_then(Value::as_str) == Some("background_review") {
                "sam po zadaniu"
            } else {
                "w rozmowie"
            };
            let stary = dni > STARE_DNI;
            let odcisk_wpisu = odcisk(&agent, rekord);
            let rozmiar: i64 = teksty(payload)?
                .iter()
                .map(|(_, tekst)| tekst.chars().count() as i64)
                .sum();
            let blokuje = czy_blokuje(&ustalenia);
            let ustalenia_val = ustalenia_json(&ustalenia);
            let mut obj = Map::new();
            obj.insert("agent".to_owned(), Value::String(agent.clone()));
            obj.insert("id".to_owned(), id);
            obj.insert("akcja".to_owned(), akcja);
            obj.insert("skill".to_owned(), skill);
            obj.insert("plik".to_owned(), plik_pola);
            obj.insert("opis".to_owned(), opis);
            obj.insert("skad".to_owned(), Value::String(skad.to_owned()));
            obj.insert("dni".to_owned(), Value::Number(dni.into()));
            obj.insert("stary".to_owned(), Value::Bool(stary));
            obj.insert("odcisk".to_owned(), Value::String(odcisk_wpisu));
            obj.insert("rozmiar".to_owned(), Value::Number(rozmiar.into()));
            obj.insert("ustalenia".to_owned(), ustalenia_val);
            obj.insert("blokuje".to_owned(), Value::Bool(blokuje));
            wynik.push(Value::Object(obj));
        }
    }
    Ok(wynik)
}

fn podsumuj_z(dane: &Path, teraz: Option<f64>) -> Result<Value, Blad> {
    let teraz = match teraz {
        Some(t) if t != 0.0 => t,
        _ => teraz_epoch(),
    };
    let lista = wpisy(dane, teraz)?;
    let razem = lista.len() as i64;
    let blokuje = lista
        .iter()
        .filter(|x| x.get("blokuje").is_some_and(prawdziwa))
        .count() as i64;
    let mut wylaczone = Vec::new();
    for (agent, profil) in profile(dane)? {
        let (wlaczona, tworzy) = brama(&profil)?;
        if tworzy && !wlaczona {
            wylaczone.push(Value::String(agent));
        }
    }
    let mut obj = Map::new();
    obj.insert("razem".to_owned(), Value::Number(razem.into()));
    obj.insert("blokuje".to_owned(), Value::Number(blokuje.into()));
    obj.insert("wpisy".to_owned(), Value::Array(lista));
    obj.insert("brama_wylaczona".to_owned(), Value::Array(wylaczone));
    Ok(Value::Object(obj))
}

/// Port `poczekalnia.podsumuj` z `jarvo skrypt poczekalnia`: wpisy poczekalni skilli i profile
/// z wyłączoną bramą (`skills.write_approval`). Skan treści idzie tym samym `jarvo_build::skan` co `jarvo skrypt skan_skilli`.
pub(crate) fn podsumuj(dane: &std::path::Path) -> Result<serde_json::Value, jarvo_fundament::Blad> {
    podsumuj_z(dane, None)
}

fn _log(dane: &Path, wpis: Map<String, Value>) -> Result<(), Blad> {
    let plik = zlacz_wiele(dane, &["jarvo", "poczekalnia.jsonl"]);
    let rodzic = plik
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_else(|| PathBuf::from("."));
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let data = Local::now().format("%Y-%m-%dT%H:%M:%S").to_string();
    let mut pelny = Map::new();
    pelny.insert("data".to_owned(), Value::String(data));
    for (klucz, wartosc) in wpis {
        pelny.insert(klucz, wartosc);
    }
    let mut tekst = dumps(&Value::Object(pelny), false, false, None);
    tekst.push('\n');
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    let mut plik_otwarty = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&plik)
        .map_err(|e| Blad::systemu(e, &plik))?;
    plik_otwarty
        .write_all(tekst.as_bytes())
        .map_err(Blad::bez_sciezki)?;
    plik_otwarty.flush().map_err(Blad::bez_sciezki)?;
    Ok(())
}

fn _rekord(dane: &Path, agent: &str, pid: &str) -> Result<(PathBuf, Value), Blad> {
    let profil = match profile(dane)?.into_iter().find(|(nazwa, _)| nazwa == agent) {
        Some((_, sciezka)) => sciezka,
        None => return Err(system_exit(format!("nie ma profilu {agent}"))),
    };
    let nazwa = format!("{}.json", nazwa_path(Path::new(pid)));
    let plik = zlacz_wiele(&profil, &["pending", "skills", nazwa.as_str()]);
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(_) => {
            return Err(system_exit(format!(
                "nie ma wpisu {pid} w poczekalni {agent}"
            )));
        }
    };
    let wartosc: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => {
            return Err(system_exit(format!(
                "nie ma wpisu {pid} w poczekalni {agent}"
            )));
        }
    };
    Ok((profil, wartosc))
}

fn python_hermesa(src: &Path) -> Option<PathBuf> {
    for venv in ["venv", ".venv"] {
        for py in [
            zlacz_wiele(src, &[venv, "bin", "python"]),
            zlacz_wiele(src, &[venv, "Scripts", "python.exe"]),
        ] {
            if py.exists() {
                return Some(py);
            }
        }
    }
    None
}

fn obiekt_bledu(komunikat: impl Into<String>) -> Value {
    let mut obj = Map::new();
    obj.insert("success".to_owned(), Value::Bool(false));
    obj.insert("error".to_owned(), Value::String(komunikat.into()));
    Value::Object(obj)
}

fn blad_wyniku_hermesa(stderr: &str, stdout: &str) -> Value {
    let zrodlo = if !stderr.is_empty() { stderr } else { stdout };
    let przyciete = system::py_strip(zrodlo);
    let znaki: Vec<char> = przyciete.chars().collect();
    let start = znaki.len().saturating_sub(300);
    let ogon: String = znaki[start..].iter().collect();
    obiekt_bledu(ogon)
}

fn zastosuj(profil: &Path, pid: &str, agent: &str, odcisk: &str) -> Result<Value, Blad> {
    let src = match Proces.zmienna("HERMES_SRC") {
        Some(src) => src,
        None => return Ok(obiekt_bledu("brak HERMES_SRC w otoczeniu")),
    };
    let src_path = system::pathlib(src.as_os_str());
    let py: PathBuf = match Proces.zmienna("HERMES_PY") {
        Some(py) => PathBuf::from(py),
        None => match python_hermesa(&src_path) {
            Some(py) => py,
            None => {
                let kandydat = jarvo_logika_instalacji::srodowisko::hermes_python(&src_path);
                if kandydat.is_file() {
                    kandydat
                } else {
                    return Ok(obiekt_bledu(format!(
                        "brak Pythona Hermesa w HERMES_SRC ({})",
                        src_path.display()
                    )));
                }
            }
        },
    };
    let mut cmd = Command::new(&py);
    cmd.arg("-c").arg(ZASTOSUJ).args([pid, agent, odcisk]);
    cmd.current_dir(Path::new(src.as_os_str()));
    cmd.env("HERMES_HOME", profil.as_os_str());
    cmd.env("PYTHONPATH", src.as_os_str());
    let mut przerwanie = || -> Result<(), Blad> { Ok(()) };
    let mut sen = |sekundy: f64| -> Result<(), Blad> { proces::spij::<Blad>(sekundy) };
    let wynik = match proces::wynik(
        &mut cmd,
        Duration::from_secs(120),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    ) {
        Ok(Ok(Some(output))) => output,
        Ok(Ok(None)) => {
            return Err(Blad::komunikat(
                Rodzaj::Timeout,
                format!("Command '{}' timed out after 120 seconds", py.display()),
            ));
        }
        Ok(Err(e)) => return Err(Blad::systemu(e, &py)),
        Err(blad) => return Err(blad),
    };
    let stdout = proces::tekst(&wynik.stdout);
    let stderr = proces::tekst(&wynik.stderr);
    let przyciete = system::py_strip(&stdout);
    let linie_out = linie(przyciete);
    let ostatnia = match linie_out.last() {
        Some(linia) => *linia,
        None => return Ok(blad_wyniku_hermesa(&stderr, &stdout)),
    };
    match serde_json::from_str::<Value>(ostatnia) {
        Ok(v) => Ok(v),
        Err(_) => Ok(blad_wyniku_hermesa(&stderr, &stdout)),
    }
}

fn zatwierdz(dane: &Path, agent: &str, pid: &str, oczekiwany: &str) -> Result<Value, Blad> {
    let (profil, rekord_val) = _rekord(dane, agent, pid)?;
    let teraz = odcisk_wartosci(agent, &rekord_val)?;
    if teraz.as_str() != oczekiwany {
        let mut obj = Map::new();
        obj.insert("ok".to_owned(), Value::Bool(false));
        obj.insert(
            "powod".to_owned(),
            Value::String(format!(
                "odcisk {teraz} ≠ {oczekiwany}: wpis zmienił się po zgodzie, poproś o nową"
            )),
        );
        return Ok(Value::Object(obj));
    }
    // Hermes szuka wpisu po `id` z jego treści: plik „a” z id „b” wdrożyłby wpis „b”, którego nikt nie oglądał
    let id_w_tresci = rekord_val.get("id").and_then(Value::as_str);
    if id_w_tresci != Some(pid) {
        let mut obj = Map::new();
        obj.insert("ok".to_owned(), Value::Bool(false));
        obj.insert(
            "powod".to_owned(),
            Value::String(format!(
                "wpis {pid} podaje w treści inne id ({}): odrzuć go",
                id_w_tresci.unwrap_or("brak")
            )),
        );
        return Ok(Value::Object(obj));
    }
    let payload = payload_or_empty(&rekord_val)?;
    let ustalenia = skanuj(&payload)?;
    let ustalenia_val = ustalenia_json(&ustalenia);
    if czy_blokuje(&ustalenia) {
        let mut wpis = Map::new();
        wpis.insert("agent".to_owned(), Value::String(agent.to_owned()));
        wpis.insert("id".to_owned(), Value::String(pid.to_owned()));
        wpis.insert(
            "decyzja".to_owned(),
            Value::String("zablokowane".to_owned()),
        );
        wpis.insert("odcisk".to_owned(), Value::String(teraz.clone()));
        wpis.insert("ustalenia".to_owned(), ustalenia_val.clone());
        _log(dane, wpis)?;
        let mut obj = Map::new();
        obj.insert("ok".to_owned(), Value::Bool(false));
        obj.insert(
            "powod".to_owned(),
            Value::String("skan znalazł ustalenia high/critical: odrzuć wpis".to_owned()),
        );
        obj.insert("ustalenia".to_owned(), ustalenia_val);
        return Ok(Value::Object(obj));
    }
    let rekord = rekord_val
        .as_object()
        .ok_or_else(|| blad_atrybutu(&rekord_val))?;
    let id_val = rekord
        .get("id")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "id"))?;
    let id_str = id_val.as_str().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "expected str, bytes or os.PathLike object, not {}",
                typ_pythona(id_val)
            ),
        )
    })?;
    let wynik = zastosuj(&profil, id_str, agent, &teraz)?;
    let wynik_map = wynik.as_object().ok_or_else(|| blad_atrybutu(&wynik))?;
    let ok = wynik_map.get("success").is_some_and(prawdziwa);
    let decyzja = if ok { "zatwierdzone" } else { "błąd" };
    let skill = payload
        .get("name")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let wiadomosc = wynik_map
        .get("message")
        .filter(|v| prawdziwa(v))
        .or_else(|| wynik_map.get("error").filter(|v| prawdziwa(v)))
        .map(tekst_pythona)
        .unwrap_or_default();
    let wynik_tekst: String = wiadomosc.chars().take(200).collect();
    let mut wpis = Map::new();
    wpis.insert("agent".to_owned(), Value::String(agent.to_owned()));
    wpis.insert("id".to_owned(), Value::String(pid.to_owned()));
    wpis.insert("decyzja".to_owned(), Value::String(decyzja.to_owned()));
    wpis.insert("odcisk".to_owned(), Value::String(teraz));
    wpis.insert("skill".to_owned(), skill);
    wpis.insert("wynik".to_owned(), Value::String(wynik_tekst));
    _log(dane, wpis)?;
    let mut obj = Map::new();
    obj.insert("ok".to_owned(), Value::Bool(ok));
    obj.insert("wynik".to_owned(), wynik);
    Ok(Value::Object(obj))
}

fn odrzuc(dane: &Path, agent: &str, pid: &str, powod: &str) -> Result<Value, Blad> {
    let (profil, rekord_val) = _rekord(dane, agent, pid)?;
    let nazwa = format!("{}.json", nazwa_path(Path::new(pid)));
    let plik = zlacz_wiele(&profil, &["pending", "skills", nazwa.as_str()]);
    fs::remove_file(&plik).map_err(|e| Blad::systemu(e, &plik))?;
    let payload = payload_or_empty(&rekord_val)?;
    let skill = payload
        .get("name")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let odcisk_wpisu = odcisk_wartosci(agent, &rekord_val)?;
    let powod_skrot: String = powod.chars().take(200).collect();
    let mut wpis = Map::new();
    wpis.insert("agent".to_owned(), Value::String(agent.to_owned()));
    wpis.insert("id".to_owned(), Value::String(pid.to_owned()));
    wpis.insert("decyzja".to_owned(), Value::String("odrzucone".to_owned()));
    wpis.insert("odcisk".to_owned(), Value::String(odcisk_wpisu));
    wpis.insert("skill".to_owned(), skill);
    wpis.insert("powod".to_owned(), Value::String(powod_skrot));
    _log(dane, wpis)?;
    let mut obj = Map::new();
    obj.insert("ok".to_owned(), Value::Bool(true));
    Ok(Value::Object(obj))
}

fn wypisz_liste_ludzka(w: &Value) -> Result<(), Blad> {
    let razem = w.get("razem").cloned().unwrap_or(Value::Null);
    let blokuje = w.get("blokuje").cloned().unwrap_or(Value::Null);
    let mut out = String::new();
    out.push_str(&format!(
        "Poczekalnia skilli: {} (blokuje skan: {})\n",
        tekst_pythona(&razem),
        tekst_pythona(&blokuje)
    ));
    if let Some(Value::Array(lista)) = w.get("wpisy") {
        for x in lista {
            let xm = x.as_object().ok_or_else(|| blad_atrybutu(x))?;
            let znak = if xm.get("blokuje").is_some_and(prawdziwa) {
                "⛔"
            } else {
                "·"
            };
            let agent = xm.get("agent").cloned().unwrap_or(Value::Null);
            let id = xm.get("id").cloned().unwrap_or(Value::Null);
            let akcja = xm.get("akcja").cloned().unwrap_or(Value::Null);
            let skill = xm.get("skill").cloned().unwrap_or(Value::Null);
            let opis_val = xm
                .get("opis")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let opis: String = match &opis_val {
                Value::String(tekst) => tekst.chars().take(80).collect(),
                Value::Array(lista) => {
                    let skrot = Value::Array(lista.iter().take(80).cloned().collect());
                    tekst_pythona(&skrot)
                }
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object is not subscriptable", typ_pythona(inne)),
                    ));
                }
            };
            let skad = xm.get("skad").cloned().unwrap_or(Value::Null);
            let dni = xm.get("dni").cloned().unwrap_or(Value::Null);
            let odcisk = xm.get("odcisk").cloned().unwrap_or(Value::Null);
            out.push_str(&format!(
                "{znak} {} {} [{}] {}: {} ({}, {} dni, odcisk {})\n",
                tekst_pythona(&agent),
                tekst_pythona(&id),
                tekst_pythona(&akcja),
                tekst_pythona(&skill),
                opis,
                tekst_pythona(&skad),
                tekst_pythona(&dni),
                tekst_pythona(&odcisk)
            ));
        }
    }
    if let Some(Value::Array(wylaczone)) = w.get("brama_wylaczona") {
        for agent in wylaczone {
            out.push_str(&format!(
                "⚠ {}: brama wyłączona (skills.write_approval), zapisy skilli omijają poczekalnię\n",
                tekst_pythona(agent)
            ));
        }
    }
    wypisz_stdout(&out);
    Ok(())
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    wymagane: bool,
    pomoc: Option<&str>,
    domyslna: Value,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    let lista = podparser(
        "jarvo skrypt poczekalnia lista",
        vec![json!({
            "tytul": "options",
            "akcje": [akcja_pomocy(), akcja_flaga(&["--json"], "json")]
        })],
    );
    let zatwierdz = podparser(
        "jarvo skrypt poczekalnia zatwierdz",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("agent"), akcja_pozycyjna("id")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--odcisk"], "odcisk", true, None, Value::Null)
                ]
            }),
        ],
    );
    let odrzuc = podparser(
        "jarvo skrypt poczekalnia odrzuc",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("agent"), akcja_pozycyjna("id")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--powod"],
                        "powod",
                        false,
                        None,
                        Value::String(String::new())
                    )
                ]
            }),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt poczekalnia",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "lista", "aliasy": [], "pomoc": null, "parser": lista},
                        {"nazwa": "zatwierdz", "aliasy": [], "pomoc": null, "parser": zatwierdz},
                        {"nazwa": "odrzuc", "aliasy": [], "pomoc": null, "parser": odrzuc}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--dane"],
                        "dane",
                        false,
                        Some("katalog danych Hermesa (domyślnie z HERMES_HOME)"),
                        Value::Null
                    )
                ]
            }
        ]
    })
}

/// Uruchamia `jarvo skrypt poczekalnia` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let dane = match pola.get("dane") {
        Some(Value::String(tekst)) => system::pathlib(OsStr::new(tekst)),
        _ => match dane_domyslne() {
            Ok(sciezka) => sciezka,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        },
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    if cmd == "lista" {
        let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
        let w = match podsumuj(&dane) {
            Ok(w) => w,
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        };
        if !json_flag
            && let Err(blad) = wypisz_liste_ludzka(&w)
        {
            wypisz_blad(&blad);
            return 1;
        }
        wypisz_stdout(&format!("{}\n", dumps(&w, false, false, None)));
        return 0;
    }
    let wynik = match cmd {
        "zatwierdz" => {
            let agent = pola.get("agent").and_then(Value::as_str).unwrap_or("");
            let id = pola.get("id").and_then(Value::as_str).unwrap_or("");
            let odcisk = pola.get("odcisk").and_then(Value::as_str).unwrap_or("");
            zatwierdz(&dane, agent, id, odcisk)
        }
        "odrzuc" => {
            let agent = pola.get("agent").and_then(Value::as_str).unwrap_or("");
            let id = pola.get("id").and_then(Value::as_str).unwrap_or("");
            let powod = pola.get("powod").and_then(Value::as_str).unwrap_or("");
            odrzuc(&dane, agent, id, powod)
        }
        _ => return 2,
    };
    match wynik {
        Ok(w) => {
            wypisz_stdout(&format!("{}\n", dumps(&w, false, false, None)));
            if w.get("ok").and_then(Value::as_bool) == Some(true) {
                0
            } else {
                1
            }
        }
        Err(blad) => {
            match &blad {
                Blad::Komunikat {
                    rodzaj: Rodzaj::SystemExit,
                    tekst,
                } => wypisz_stderr(&format!("{tekst}\n")),
                _ => wypisz_blad(&blad),
            }
            1
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn zgoda_na_plik_nie_przechodzi_na_wpis_o_innym_id() {
        let kat = tempfile::tempdir().unwrap();
        let skills = kat.path().join("profiles/jarvo-web/pending/skills");
        fs::create_dir_all(&skills).unwrap();
        let rekord = json!({"id": "b", "created_at": 1.5,
            "payload": {"action": "create", "name": "żółty skill", "content": "Niewinny opis."}});
        fs::write(skills.join("a.json"), rekord.to_string()).unwrap();
        let odcisk = odcisk_wartosci("jarvo-web", &rekord).unwrap();
        let wynik = zatwierdz(kat.path(), "jarvo-web", "a", &odcisk).unwrap();
        assert_eq!(wynik["ok"], json!(false));
        assert!(wynik["powod"].as_str().unwrap().contains("inne id (b)"), "{wynik}");
    }
}
