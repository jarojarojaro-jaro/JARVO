//! Natywny adapter polecenia `jarvo local-ai status|on|off|zainstaluj` (jarvo-logika-instalacji `local_ai` i
//! `lokalny_instalator`) bez PyO3.
//!
//! Logika ustawienia, wpisu `providers.local-ai`, listy zapasowych i instalacji lokalnego modelu jest w rdzeniu;
//! ta skrzynia wykonuje cechę `local_ai::Interfejs` oraz `lokalny_instalator::Swiat` (procesy, sieć, pliki,
//! venvy i sąsiedzi) i woła kanał nadzorcy (`jarvo-kanal`).

mod http;
mod swiat;

use std::collections::HashMap;
use std::fs::{self, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wczytaj_json};
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::local_ai::{self, ListaArg, PlanWynik};
use jarvo_logika_instalacji::lokalny_instalator::{self, BladL};
use jarvo_logika_instalacji::nadzorca::{self, RestartZaleznosci};

use crate::swiat::{SasiadLekki, SwiatLokalny};

const KOD_KONFIGU: &str = r##"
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

/// Błąd instalatora jako błąd rdzenia.
fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) => Blad::komunikat(Rodzaj::System, t),
        BladI::Autostart(t) => Blad::komunikat(Rodzaj::Autostart, t),
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            let tekst = if tekst.is_empty() { typ } else { tekst };
            Blad::komunikat(rodzaj, tekst)
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

fn pisz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pisz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stderr().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

fn pole_tekst_truthy(pola: &Value, klucz: &str) -> Option<String> {
    match pole(pola, klucz) {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => Some(s.clone()),
            inne => Some(tekst_pythona(inne)),
        },
        _ => None,
    }
}

/// Katalog kodu Jarva, z którego działa ta binarka (jak `Path(__file__).resolve().parent.parent` w oryginale).
fn katalog_kodu() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(&p).ok())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();
    let ma_kod = |k: &Path| {
        k.join("jarvo").join("start.py").is_file()
            || k.join("vendor").join("natywne.lock.json").is_file()
            || k.join("scripts").join("build.py").is_file()
    };
    if let Some(k) = program.ancestors().skip(1).find(|k| ma_kod(k)) {
        return k.to_path_buf();
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(k) = cwd.ancestors().find(|k| ma_kod(k))
    {
        return k.to_path_buf();
    }
    program.parent().map(Path::to_path_buf).unwrap_or_default()
}

fn config_profilu(u: &Uklad, agent: &str) -> PathBuf {
    u.dane.join("profiles").join(agent).join("config.yaml")
}

fn utworz_tymczasowy(katalog: &Path) -> Result<(fs::File, PathBuf), Blad> {
    let pid = std::process::id();
    for proba in 0u64..1000 {
        let nazwa = katalog.join(format!(".telefon-klucze.{pid}.{proba}.json"));
        let mut opcje = OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&nazwa) {
            Ok(plik) => return Ok((plik, nazwa)),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &nazwa)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "[Errno 17] No usable temporary file name found",
    ))
}

fn konfig_hermesem(u: &Uklad, tryb: &str, agenci: &[String], env: &[(String, String)]) -> Result<String, Blad> {
    let (_checkout, python) =
        jarvo_logika_instalacji::flota::python_hermesa(u).map_err(|e| Blad::komunikat(Rodzaj::Flota, e.to_string()))?;
    let katalog = jarvo_logika_instalacji::flota::katalog_kodu(u, &katalog_kodu())
        .map_err(|e| Blad::komunikat(Rodzaj::Flota, e.to_string()))?;
    let skrypty = katalog.join("scripts");
    let python_tekst = python.to_string_lossy().into_owned();
    let mut argv = vec![
        python_tekst.clone(),
        "-c".to_owned(),
        KOD_KONFIGU.to_owned(),
        skrypty.to_string_lossy().into_owned(),
        u.dane.to_string_lossy().into_owned(),
        tryb.to_owned(),
    ];
    argv.extend(agenci.iter().cloned());
    let env_hermesa = jarvo_logika_instalacji::flota::_env(u, env, &python);
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    cmd.current_dir(&u.dane);
    cmd.env_clear();
    cmd.envs(env_hermesa.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    cmd.stdin(Stdio::null());
    let mut przerwanie = || Ok::<(), Blad>(());
    let mut sen = |s: f64| proces::spij::<Blad>(s);
    let wynik = proces::wynik::<Blad>(
        &mut cmd,
        jarvo_fundament::limit_czasu(300.0),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    );
    let blad_telefonu = |tekst: String| Blad::komunikat(Rodzaj::Flota, tekst);
    match wynik {
        Err(blad) => Err(blad_telefonu(format!("Python Hermesa ({python_tekst}): {blad}"))),
        Ok(Err(e)) => {
            let gdzie: &Path = if !u.dane.is_dir() { &u.dane } else { &python };
            let opis = Blad::systemu(e, gdzie).to_string();
            Err(blad_telefonu(format!("Python Hermesa ({python_tekst}): {opis}")))
        }
        Ok(Ok(None)) => {
            let lista = argv
                .iter()
                .map(|a| system::repr_napisu(a))
                .collect::<Vec<_>>()
                .join(", ");
            let czas = jarvo_fundament::json::repr_float(300.0);
            let tekst = format!("Command '[{lista}]' timed out after {czas} seconds");
            Err(blad_telefonu(format!("Python Hermesa ({python_tekst}): {tekst}")))
        }
        Ok(Ok(Some(out))) => {
            let kod = proces::kod(out.status);
            let stdout = proces::tekst(&out.stdout);
            let stderr = proces::tekst(&out.stderr);
            if kod != 0 {
                let razem = format!("{stdout}{stderr}");
                let linie: Vec<&str> = razem.lines().filter(|x| !system::py_strip(x).is_empty()).collect();
                let start = linie.len().saturating_sub(3);
                let ogon = linie[start..].join(" / ");
                return Err(blad_telefonu(format!("config profili: kod {kod}: {ogon}")));
            }
            Ok(stdout)
        }
    }
}

/// `telefon.ustaw_w_profilach(u, klucze)`: klucze w `config.yaml` zainstalowanych profili.
fn ustaw_w_profilach(u: &Uklad, klucze: &Value, env: &[(String, String)]) -> Result<Vec<String>, Blad> {
    let mapa = match klucze {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let agenci: Vec<String> = mapa
        .keys()
        .filter(|a| config_profilu(u, a).is_file())
        .cloned()
        .collect();
    if agenci.is_empty() {
        return Ok(Vec::new());
    }
    let mut przed: Vec<(String, Vec<u8>)> = Vec::with_capacity(agenci.len());
    for a in &agenci {
        let dane = jarvo_fundament::przenosne::czytaj(&config_profilu(u, a), 10)?;
        przed.push((a.clone(), dane));
    }
    fs::create_dir_all(&u.stan).map_err(|e| Blad::systemu(e, &u.stan))?;
    let (mut plik, nazwa) = utworz_tymczasowy(&u.stan)?;
    let mut profile = Map::new();
    for a in &agenci {
        profile.insert(a.clone(), mapa.get(a).cloned().unwrap_or(Value::Null));
    }
    let mut dane = Map::new();
    dane.insert("wersja".to_owned(), Value::from(1));
    dane.insert("wszystkie".to_owned(), Value::Object(Map::new()));
    dane.insert("profile".to_owned(), Value::Object(profile));
    let tekst = dumps(&Value::Object(dane), false, false, None);
    let zapis = plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, &nazwa));
    drop(plik);
    let nazwa_tekst = nazwa.to_string_lossy().into_owned();
    let wynik_wew = match zapis {
        Ok(()) => konfig_hermesem(u, &nazwa_tekst, &agenci, env).map(|_| ()),
        Err(e) => Err(e),
    };
    let usun = match fs::remove_file(&nazwa) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, &nazwa)),
    };
    usun?;
    wynik_wew?;
    let mut zmienione = Vec::new();
    for (a, dawne) in przed {
        let teraz = jarvo_fundament::przenosne::czytaj(&config_profilu(u, &a), 10)?;
        if teraz != dawne {
            zmienione.push(a);
        }
    }
    Ok(zmienione)
}

fn sql_na_json(v: rusqlite::types::ValueRef<'_>) -> Value {
    use rusqlite::types::ValueRef;
    match v {
        ValueRef::Null => Value::Null,
        ValueRef::Integer(i) => Value::from(i),
        ValueRef::Real(f) => serde_json::Number::from_f64(f).map_or(Value::Null, Value::Number),
        ValueRef::Text(b) | ValueRef::Blob(b) => Value::String(String::from_utf8_lossy(b).into_owned()),
    }
}

fn falsy_do_pustego(v: Value) -> Value {
    if prawdziwa(&v) { v } else { Value::String(String::new()) }
}

fn karty_z_bazy(baza: &Path) -> Vec<Value> {
    if !baza.is_file() {
        return Vec::new();
    }
    let Ok(conn) = jarvo_fundament::sqlite::otworz_ro(baza, Duration::from_secs(2)) else {
        return Vec::new();
    };
    let wynik = (|| -> Result<Vec<Value>, rusqlite::Error> {
        let mut stmt =
            conn.prepare("SELECT id, title, assignee FROM tasks WHERE status = 'running' ORDER BY started_at, id")?;
        let mut rows = stmt.query([])?;
        let mut lista = Vec::new();
        while let Some(row) = rows.next()? {
            let task_id = sql_na_json(row.get_ref(0)?);
            let tytul = falsy_do_pustego(sql_na_json(row.get_ref(1)?));
            let wykonawca = falsy_do_pustego(sql_na_json(row.get_ref(2)?));
            let mut mapa = Map::new();
            mapa.insert("task_id".to_owned(), task_id);
            mapa.insert("tytul".to_owned(), tytul);
            mapa.insert("wykonawca".to_owned(), wykonawca);
            lista.push(Value::Object(mapa));
        }
        Ok(lista)
    })();
    wynik.unwrap_or_default()
}

/// `telefon.karty_w_toku(u)`: karty `running` wszystkich tablic kanbana.
fn karty_w_toku(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let mut bazy = vec![u.dane.join("kanban.db")];
    let boards = u.dane.join("kanban").join("boards");
    let mut z_tablic = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&boards) {
        for wpis in wpisy.flatten() {
            let katalog = wpis.path();
            if katalog.is_dir() && katalog.join("kanban.db").exists() {
                z_tablic.push(katalog.join("kanban.db"));
            }
        }
    }
    z_tablic.sort_by_key(|p| system::normcase(p.as_os_str()));
    bazy.extend(z_tablic);
    let mut wynik = Vec::new();
    for baza in bazy {
        wynik.extend(karty_z_bazy(&baza));
    }
    Ok(wynik)
}

fn float_pythona(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem")),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn elementy_iterowalne(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().map(Value::String).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

struct RestartZaleznosciNatywne {
    env: HashMap<String, String>,
}

impl RestartZaleznosci for RestartZaleznosciNatywne {
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        if !u.stan.is_dir() {
            return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
        }
        match jarvo_kanal::status(u) {
            Ok(stan) => {
                let stan = if stan.is_object() {
                    stan
                } else {
                    let mut mapa = Map::new();
                    mapa.insert("stan".to_owned(), stan);
                    Value::Object(mapa)
                };
                Ok((Some(stan), String::new()))
            }
            Err(e) => {
                let tekst = system::py_strip(&e.to_string()).chars().take(160).collect::<String>();
                let opis = if tekst.is_empty() {
                    jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(&e)
                } else {
                    tekst
                };
                Ok((None, opis))
            }
        }
    }

    fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
        Ok(instalator::usluga_nadzorcy(Some(stan), nazwa))
    }

    fn czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad> {
        let wlasna = if self.env.get("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
            1
        } else {
            0
        };
        let mut aktywne = || Ok::<i64, BladI>(instalator::aktywne_tury(u));
        let mut log = |tekst: &str| -> Result<(), BladI> { pisz_stdout(tekst).map_err(BladI::from) };
        let mut czekaj = |sekundy: f64| -> Result<(), BladI> {
            if sekundy > 0.0 && sekundy.is_finite() {
                std::thread::sleep(Duration::from_secs_f64(sekundy));
            }
            Ok(())
        };
        let mut zegar = || Ok::<f64, BladI>(nadzorca::teraz_mono());
        let mut przerwanie = || Ok::<(), io::Error>(());
        instalator_czekaj(&mut aktywne, &mut log, &mut czekaj, &mut zegar, wlasna, &mut przerwanie)
    }

    fn polacz_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), Blad> {
        jarvo_kanal::restart(u, nazwa)
    }

    fn brama_gotowa(&self, dane: &Path) -> Result<bool, Blad> {
        Ok(nadzorca::brama_gotowa(dane))
    }
}

fn instalator_czekaj(
    aktywne: &mut dyn FnMut() -> Result<i64, BladI>,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    czekaj: &mut dyn FnMut(f64) -> Result<(), BladI>,
    zegar: &mut dyn FnMut() -> Result<f64, BladI>,
    wlasna: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    instalator::czekaj_na_tury(aktywne, log, instalator::CZAS_TUR, czekaj, zegar, wlasna, przerwanie)
        .map(|_| ())
        .map_err(blad_z_blad_i)
}

fn zrestartuj_brame(u: &Uklad, env: &HashMap<String, String>) -> Result<String, Blad> {
    let z = RestartZaleznosciNatywne { env: env.clone() };
    nadzorca::zrestartuj_brame_z(u, &z)
}

/// `telefon.restart_bramy_gdy_wolno(u)`: restart bramy przez nadzorcę, tylko bez kart i pracy agentów.
fn restart_bramy_gdy_wolno(u: &Uklad, env: &HashMap<String, String>) -> Result<(String, String), Blad> {
    let karty = match karty_w_toku(u) {
        Ok(k) => k,
        Err(e) => return Ok(("nie_sprawdze".to_owned(), e.to_string())),
    };
    if !karty.is_empty() {
        let opis = karty
            .iter()
            .take(3)
            .map(|k| {
                let tytul = k.get("tytul").map(tekst_pythona).unwrap_or_default();
                let wykonawca = k
                    .get("wykonawca")
                    .map(tekst_pythona)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "?".to_owned());
                format!("„{tytul}” ({wykonawca})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        return Ok(("karty".to_owned(), format!("{} kart(y) kanbana ({opis})", karty.len())));
    }
    let praca = wczytaj_json(&u.dane.join("jarvo").join("state").join("praca.json"));
    let trwa: Vec<String> = match praca.get("opis") {
        Some(v) if prawdziwa(v) => elementy_iterowalne(v)?
            .iter()
            .map(tekst_pythona)
            .filter(|x| !x.starts_with("s:"))
            .collect(),
        _ => Vec::new(),
    };
    if !trwa.is_empty() {
        let at = match praca.get("at") {
            Some(v) if prawdziwa(v) => float_pythona(v)?,
            _ => 0.0,
        };
        if nadzorca::teraz_epoch() - at < 120.0 {
            let opis: String = trwa.join(", ").chars().take(200).collect();
            return Ok(("praca".to_owned(), opis));
        }
    }
    let wynik = zrestartuj_brame(u, env)?;
    if matches!(wynik.as_str(), "zrestartowana" | "nie_dziala" | "bez_nadzorcy") {
        return Ok((wynik, String::new()));
    }
    let reszta: String = wynik.chars().skip(5).collect();
    Ok(("blad".to_owned(), system::py_strip(&reszta).to_owned()))
}

/// `telefon.restart_gdy_wolno(u, co)` z komunikatem w terminalu; 1 tylko wtedy, gdy restart się nie udał.
fn restart_gdy_wolno(u: &Uklad, co: &str, env: &HashMap<String, String>) -> Result<i64, Blad> {
    let (wynik, opis) = restart_bramy_gdy_wolno(u, env)?;
    match wynik.as_str() {
        "nie_sprawdze" => pisz_stdout(&format!(
            "Nie sprawdzę kart kanbana w toku ({opis}), więc nie restartuję bramy. {co} zadziała po następnym \
             restarcie bramy albo po jarvo update; restart teraz: jarvo serwis --restart brama."
        ))?,
        "karty" => pisz_stdout(&format!(
            "Brama Jarva bez restartu: w toku {opis}, restart przerwałby ich pracę. {co} zadziała po następnym \
             restarcie bramy albo po jarvo update. Gdy karty się skończą: jarvo serwis --restart brama."
        ))?,
        "praca" => pisz_stdout(&format!(
            "Brama Jarva bez restartu: trwa praca ({opis}), restart by ją przerwał. {co} zadziała po następnym \
             restarcie bramy albo po jarvo update; gdy agenci skończą: jarvo serwis --restart brama."
        ))?,
        "zrestartowana" => pisz_stdout(&format!("Brama Jarva zrestartowana przez nadzorcę: {co} działa."))?,
        "nie_dziala" => pisz_stdout(&format!(
            "Brama Jarva nie działa: {co} zadziała przy jej starcie (jarvo up)."
        ))?,
        "bez_nadzorcy" => pisz_stdout(&format!(
            "Brama Jarva działa bez nadzorcy: {co} zadziała po jej restarcie (jarvo serwis --restart brama albo \
             zatrzymaj i uruchom ją od nowa)."
        ))?,
        _ => {
            pisz_stderr(&format!(
                "Bramy Jarva nie udało się zrestartować ({opis}): zrób to sam, jarvo serwis --restart brama."
            ))?;
            return Ok(1);
        }
    }
    Ok(0)
}

fn lista_opt(lista: ListaArg<'_>) -> Option<&Value> {
    match lista {
        ListaArg::Domyslna => None,
        ListaArg::Wartosc(v) if v.is_null() => None,
        ListaArg::Wartosc(v) => Some(v),
    }
}

fn plan_wynik(wynik: Result<Value, BladL>) -> Result<PlanWynik, Blad> {
    match wynik {
        Ok(v) => Ok(PlanWynik::Plan(v)),
        Err(BladL::Instalacji(b)) => Ok(PlanWynik::BladInstalacji(b.pl)),
        Err(BladL::Rdzen(b)) => Err(b),
        Err(BladL::Zewnetrzny(t)) => Err(Blad::komunikat(Rodzaj::LokalnyInstalator, t)),
        Err(BladL::Przerwane) => Err(Blad::komunikat(Rodzaj::SystemExit, "przerwano")),
    }
}

#[derive(Debug)]
pub(crate) struct InterfejsLocalAi {
    env: HashMap<String, String>,
    pola: Value,
    app: PathBuf,
}

impl InterfejsLocalAi {
    pub(crate) fn nowy(_u: &Uklad, env: &HashMap<String, String>, pola: &Value, app: PathBuf) -> Self {
        InterfejsLocalAi {
            env: env.clone(),
            pola: pola.clone(),
            app,
        }
    }

    pub(crate) fn z_ustawien(_u: &Uklad, env: &[(String, String)]) -> Self {
        InterfejsLocalAi {
            env: env.iter().cloned().collect(),
            pola: Value::Null,
            app: PathBuf::new(),
        }
    }

    pub(crate) fn pusty() -> Self {
        InterfejsLocalAi {
            env: HashMap::new(),
            pola: Value::Null,
            app: PathBuf::new(),
        }
    }

    fn env_pary(&self) -> Vec<(String, String)> {
        let mut klucze: Vec<&String> = self.env.keys().collect();
        klucze.sort();
        klucze
            .into_iter()
            .filter_map(|k| self.env.get(k.as_str()).map(|v| (k.clone(), v.clone())))
            .collect()
    }
}

impl local_ai::Interfejs for InterfejsLocalAi {
    type Blad = Blad;
    type Restart = (String, String);

    fn pobierz_http(&mut self, url: &str, czas: f64, klucz: &str) -> Result<Option<Vec<u8>>, Blad> {
        let limit = if czas.is_finite() && czas > 0.0 {
            Duration::try_from_secs_f64(czas).unwrap_or(Duration::from_secs(60))
        } else {
            return Ok(None);
        };
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(limit)
            .timeout_read(limit)
            .timeout_write(limit)
            .build();
        let mut zapytanie = agent.get(url);
        if !klucz.is_empty() {
            zapytanie = zapytanie.set("Authorization", &format!("Bearer {klucz}"));
        }
        let odpowiedz = match zapytanie.call() {
            Ok(odpowiedz) => odpowiedz,
            Err(_) => return Ok(None),
        };
        if odpowiedz.status() >= 400 {
            return Ok(None);
        }
        let mut dane = Vec::new();
        match odpowiedz.into_reader().read_to_end(&mut dane) {
            Ok(_) => Ok(Some(dane)),
            Err(_) => Ok(None),
        }
    }

    fn wywolaj_modele(&mut self, adres: &str) -> Result<Value, Blad> {
        local_ai::modele(adres, local_ai::CZAS_S, "", self)
    }

    fn wywolaj_ustawienie(&mut self, u: &Uklad) -> Result<Value, Blad> {
        Ok(local_ai::ustawienie(u))
    }

    fn wywolaj_wpis(&mut self, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
        local_ai::wpis(d, lista_opt(lista), self)
    }

    fn wywolaj_model_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<String, Blad> {
        local_ai::model_zapasowy(u, d, lista_opt(lista))
    }

    fn wywolaj_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
        local_ai::zapasowy(u, d, lista_opt(lista), self)
    }

    fn wywolaj_zapisz(&mut self, u: &Uklad, d: &Value, lista: &Value, domyslny: Option<bool>) -> Result<Value, Blad> {
        let lista_opt = if lista.is_null() { None } else { Some(lista) };
        local_ai::zapisz_ustawienie(u, d, lista_opt, domyslny.unwrap_or(false), self)
    }

    fn wywolaj_zapisz_i_ustaw(&mut self, u: &Uklad, d: &Value, co: &str, lista: ListaArg<'_>) -> Result<i64, Blad> {
        local_ai::zapisz_i_ustaw(u, d, co, lista_opt(lista), self)
    }

    fn wywolaj_ustaw_w_profilach(&mut self, u: &Uklad, klucze: &Value) -> Result<Vec<String>, Blad> {
        let env = self.env_pary();
        ustaw_w_profilach(u, klucze, &env)
    }

    fn wywolaj_restart_bramy_gdy_wolno(&mut self, u: &Uklad) -> Result<Self::Restart, Blad> {
        restart_bramy_gdy_wolno(u, &self.env)
    }

    fn wywolaj_restart_gdy_wolno(&mut self, u: &Uklad, co: &str) -> Result<i64, Blad> {
        restart_gdy_wolno(u, co, &self.env)
    }

    fn wywolaj_profil_lekkiego(&mut self) -> Result<String, Blad> {
        Ok(jarvo_logika_instalacji::lekki_profil::PROFIL.to_owned())
    }

    fn wywolaj_lekki_zapewnij(&mut self, u: &Uklad, d: &Value, lista: &Value) -> Result<Value, Blad> {
        let mut sasiad = SasiadLekki;
        jarvo_logika_instalacji::lekki_profil::zapewnij(&mut sasiad, u, Some(d), Some(lista))
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        pisz_stdout(tekst)
    }

    #[allow(clippy::type_complexity)] // typ callbacku pobierania JSON z lokalnego instalatora
    fn plan_hf(&mut self, app: &Path, hf: &str, u: &Uklad) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>> = None;
        let wynik = lokalny_instalator::plan_hf(&mut swiat, app, hf, None, "", Some(u), pobierz_json, &mut przerwanie);
        plan_wynik(wynik)
    }

    fn plan_instalacji(&mut self, app: &Path, model_id: &str, u: &Uklad) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let wynik = lokalny_instalator::plan_instalacji(&mut swiat, app, None, model_id, Some(u), &mut przerwanie);
        plan_wynik(wynik)
    }

    #[allow(clippy::type_complexity)] // typ callbacków postępu i pobierania JSON z lokalnego instalatora
    fn zainstaluj_lokalny(
        &mut self,
        u: &Uklad,
        app: &Path,
        model_id: &str,
        hf: &str,
        domyslny: bool,
    ) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let postep: Option<&mut dyn FnMut(Value) -> Result<(), BladL>> = None;
        let pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>> = None;
        let wynik = lokalny_instalator::zainstaluj(
            &mut swiat,
            u,
            app,
            None,
            model_id,
            hf,
            "",
            domyslny,
            true,
            postep,
            true,
            pobierz_json,
            &mut przerwanie,
        );
        plan_wynik(wynik)
    }

    fn format_rozmiar(&mut self, bajty: i64) -> Result<String, Blad> {
        Ok(lokalny_instalator::format_rozmiar(bajty).0)
    }

    fn a_nazwa(&mut self) -> Result<Option<String>, Blad> {
        Ok(pole_tekst_truthy(&self.pola, "nazwa"))
    }

    fn a_adres(&mut self) -> Result<Option<String>, Blad> {
        Ok(pole_tekst_truthy(&self.pola, "adres"))
    }

    fn a_hf(&mut self) -> Result<String, Blad> {
        match pole(&self.pola, "hf") {
            Some(Value::String(s)) => Ok(system::py_strip(s).to_owned()),
            Some(v) if prawdziwa(v) => Ok(system::py_strip(&tekst_pythona(v)).to_owned()),
            _ => Ok(String::new()),
        }
    }

    fn a_model(&mut self) -> Result<String, Blad> {
        match pole(&self.pola, "model") {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v) if prawdziwa(v) => Ok(tekst_pythona(v)),
            _ => Ok(String::new()),
        }
    }

    fn a_plan(&mut self) -> Result<bool, Blad> {
        Ok(pole_bool(&self.pola, "plan"))
    }

    fn a_domyslny(&mut self) -> Result<bool, Blad> {
        Ok(pole_bool(&self.pola, "domyslny"))
    }
}

fn swiat_procesu(u: &Uklad) -> swiat::SwiatLokalny {
    swiat::SwiatLokalny::nowy(u, std::env::vars().collect())
}

/// Uruchamia model zapisany w `<stan>/llama-server.json` (nadzorca, systemd albo proces) i sprawdza jego odpowiedź.
pub fn uruchom_zainstalowany(u: &Uklad) -> Result<Value, BladL> {
    lokalny_instalator::uruchom_zainstalowany(&mut swiat_procesu(u), u, 90.0, 60.0, &mut || Ok(()))
}

/// Plan instalacji modelu dobranego do sprzętu.
pub fn plan_instalacji(u: &Uklad, app: &Path) -> Result<Value, BladL> {
    lokalny_instalator::plan_instalacji(&mut swiat_procesu(u), app, None, "", Some(u), &mut || Ok(()))
}

/// Warianty modelu z linku Hugging Face ocenione dla tego sprzętu.
pub fn sprawdz_hf(u: &Uklad, link: &str) -> Result<Value, BladL> {
    lokalny_instalator::sprawdz_hf(&mut swiat_procesu(u), link, None, None)
}

/// Samonaprawa serwera modelu: lżejsze okno albo KV i restart, najwyżej raz na 10 min.
pub fn samonapraw_serwer(u: &Uklad, powod: &str) -> Result<Option<Value>, BladL> {
    lokalny_instalator::samonapraw_serwer(&mut swiat_procesu(u), u, powod, None, None, 600.0, &mut || Ok(()))
}

/// Po Stopie tury: restart serwera MLX, który dalej czyta prompt.
pub fn przerwij_czytanie_mlx(u: &Uklad) -> Result<bool, BladL> {
    lokalny_instalator::przerwij_czytanie_mlx(&mut swiat_procesu(u), u)
}

/// `jarvo local-ai status|on|off|zainstaluj` z pól argparse (`local_ai_polecenie`, `adres`, `nazwa`, `model`, `hf`,
/// `plan`, `domyslny`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &serde_json::Value) -> Result<i32, Blad> {
    let app = katalog_kodu();
    let mut i = InterfejsLocalAi::nowy(u, env, pola, app);
    let podpolecenie = pole(pola, "local_ai_polecenie").and_then(Value::as_str).unwrap_or("");
    let kod = match podpolecenie {
        "status" | "" => local_ai::polecenie_status(u, &mut i)?,
        "on" => local_ai::polecenie_on(u, &mut i)?,
        "off" => local_ai::polecenie_off(u, &mut i)?,
        "zainstaluj" => {
            let app = i.app.clone();
            local_ai::polecenie_zainstaluj(u, &app, &mut i)?
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznane polecenie local-ai: {inne}"),
            ));
        }
    };
    Ok(i32::try_from(kod).unwrap_or(1))
}
