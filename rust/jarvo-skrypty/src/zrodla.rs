//! Natywne wejście skryptu `zrodla.py`: spis źródeł Jarva (`vendor/zrodla.yaml`) i nowości w repo.
//!
//! Port `scripts/zrodla.py` (wyrocznia c69cbc2b, zmiany main 0a30e08f): CLI parsuje
//! `jarvo_argumenty::parsuj_skrypt`, lock floty bierze `jarvo_build::fleet::load_lock`, procesy `git`
//! idą przez `jarvo_rdzen::fundament::proces`, HTTP przez `fundament::siec::Klient`, archiwa przez
//! `jarvo_rdzen::pobieracz::rozpakuj`. Moduł wypisuje identyczny stdout i stderr oraz zwraca kod wyjścia.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{LazyLock, Mutex, mpsc};
use std::time::Duration;

use chrono::{TimeZone, Utc};
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, Env, as_posix};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{nazwa_path, tekst_sciezki};
use jarvo_rdzen::fundament::siec::Klient;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

const OPIS_CLI: &str =
    "Spis źródeł Jarva (vendor/zrodla.yaml): co nowego w repo, z których bierzemy kod, skille albo wzorce.";
const STATUSY: [&str; 4] = ["uzywane", "do-wdrozenia", "czeka", "odlozone"];
const PACZKA_MAX: u64 = 50 * 1024 * 1024;
const POKAZ_COMMITOW: usize = 12;
const POKAZ_POZYCJI: usize = 15;

static RE_SHA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9a-f]{40}\z").expect("wzorzec SHA"));
static RE_SHA256: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[0-9a-f]{64}\z").expect("wzorzec SHA-256"));
static RE_LICENCJA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\A(LICEN[CS]E|COPYING|NOTICE)(\.[A-Za-z]+)?\n?\z").expect("wzorzec licencji")
});
static RE_SPLIT_LOCKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[\s=<>!~;@\[]").expect("wzorzec podziału wymagania"));
static RE_CIAG_DALSZY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\\\r?\n").expect("wzorzec kontynuacji linii locka"));

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Spis(String),
    Runtime(String),
    Timeout(String),
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }

    fn z_rdzenia(blad: Blad) -> Self {
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

    fn z_io(e: io::Error, p: &Path) -> Self {
        Self::z_rdzenia(Blad::systemu(e, p))
    }

    fn z_budowy(blad: BladBudowy) -> Self {
        match blad {
            BladBudowy::SystemExit(komunikat) => BladSkryptu::SystemExit(komunikat),
            BladBudowy::Rdzen(blad) => Self::z_rdzenia(blad),
        }
    }

    fn tekst(&self) -> &str {
        match self {
            BladSkryptu::SystemExit(t)
            | BladSkryptu::Spis(t)
            | BladSkryptu::Runtime(t)
            | BladSkryptu::Timeout(t) => t,
            BladSkryptu::Wyjatek { tekst, .. } => tekst,
        }
    }
}

type Wynik<T> = Result<T, BladSkryptu>;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(&v);
        if let Ok(real) = system::realpath(p.as_os_str()) {
            return system::pathlib(real.as_os_str());
        }
        return system::pathlib(&v);
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("vendor").join("zrodla.yaml").is_file()
            || p.join("scripts").join("zrodla.py").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
    }
    PathBuf::from(".")
}

fn env_procesu() -> Env {
    let pary: Vec<(String, String)> = std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Env::z_par(&pary)
}

fn env_git(env: &Env) -> Env {
    let mut git_env = env.clone();
    git_env.ustaw("GIT_TERMINAL_PROMPT", "0");
    git_env.ustaw("GIT_ASKPASS", "true");
    git_env.ustaw("GCM_INTERACTIVE", "never");
    git_env.ustaw("LC_ALL", "C");
    git_env
}

fn attr_error(v: &Value, atrybut: &str) -> BladSkryptu {
    BladSkryptu::wyjatek(
        "AttributeError",
        format!("'{}' object has no attribute '{}'", typ_pythona(v), atrybut),
    )
}

fn key_error(klucz: &str) -> BladSkryptu {
    BladSkryptu::wyjatek("KeyError", system::repr_napisu(klucz))
}

fn mapa<'a>(v: &'a Value, metoda: &str) -> Wynik<&'a Map<String, Value>> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(attr_error(inne, metoda)),
    }
}

fn or_value(v: Option<&Value>, domyslna: Value) -> Value {
    match v {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => domyslna,
    }
}

fn or_tekst(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn argumenty(lista: &[&str]) -> Vec<String> {
    lista.iter().map(|s| (*s).to_owned()).collect()
}

fn str_sciezki(p: &Path) -> String {
    tekst_sciezki(p)
}

// ------------------------------------------------------------------------------------------------ YAML spisu

fn wczytaj(path: &Path) -> Wynik<Map<String, Value>> {
    let wartosc = fleet::load_yaml(path).map_err(BladSkryptu::z_budowy)?;
    let data = if prawdziwa(&wartosc) {
        wartosc
    } else {
        Value::Object(Map::new())
    };
    let mut data_map = match data {
        Value::Object(mapa) => mapa,
        inne => return Err(attr_error(&inne, "get")),
    };
    let zrodla_val = data_map.remove("zrodla").unwrap_or(Value::Null);
    let mut zrodla_map = match zrodla_val {
        Value::Object(mapa) if !mapa.is_empty() => mapa,
        _ => {
            return Err(BladSkryptu::Spis(format!(
                "{}: brak sekcji `zrodla`",
                str_sciezki(path)
            )));
        }
    };
    for spec in zrodla_map.values_mut() {
        if let Value::Object(spec_map) = spec {
            let nowe = match spec_map.get("przejrzane") {
                Some(Value::Null) | None => None,
                Some(v) => Some(tekst_pythona(v)),
            };
            if let Some(s) = nowe {
                spec_map.insert("przejrzane".to_owned(), Value::String(s));
            }
        }
    }
    Ok(zrodla_map)
}

// ------------------------------------------------------------------------------------------------ git

fn command_git(args: &[String], cwd: Option<&Path>, env: &Env) -> Command {
    let mut cmd = Command::new("git");
    cmd.args(args);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.env_clear();
    for (k, v) in env.iter() {
        cmd.env(k, v);
    }
    cmd
}

fn blad_timeoutu(args: &[String], timeout_s: u64) -> BladSkryptu {
    let mut wszystkie: Vec<String> = Vec::with_capacity(args.len() + 1);
    wszystkie.push("git".to_owned());
    wszystkie.extend(args.iter().cloned());
    let lista = wszystkie
        .iter()
        .map(|a| system::repr_napisu(a))
        .collect::<Vec<_>>()
        .join(", ");
    BladSkryptu::Timeout(format!(
        "Command '[{lista}]' timed out after {timeout_s} seconds"
    ))
}

fn git(args: &[String], cwd: Option<&Path>, timeout_s: u64, env: &Env) -> Wynik<String> {
    let mut cmd = command_git(args, cwd, env);
    let out = match proces::proba(&mut cmd, Duration::from_secs(timeout_s)) {
        Ok(Some(out)) => out,
        Ok(None) => return Err(blad_timeoutu(args, timeout_s)),
        Err(e) => return Err(BladSkryptu::z_io(e, Path::new("git"))),
    };
    let kod = proces::kod(out.status);
    let stdout = proces::tekst(&out.stdout);
    let stderr = proces::tekst(&out.stderr);
    if kod != 0 {
        let zrodlo = if !stderr.is_empty() { stderr.as_str() } else { stdout.as_str() };
        let przyciete = system::py_strip(zrodlo);
        let msg = if !przyciete.is_empty() {
            linie(przyciete).last().copied().unwrap_or("").to_owned()
        } else {
            format!(
                "git {}: kod {kod}",
                args.first().map(String::as_str).unwrap_or("")
            )
        };
        return Err(BladSkryptu::Runtime(msg));
    }
    Ok(stdout)
}

fn glowa(url: &str, galaz: &str, env: &Env) -> Wynik<(String, String)> {
    if !galaz.is_empty() {
        let refs = format!("refs/heads/{galaz}");
        let args = argumenty(&["ls-remote", url, refs.as_str()]);
        let out = git(&args, None, 60, env)?;
        let sha = out.split_once('\t').map_or(out.as_str(), |(przed, _)| przed).to_owned();
        if !RE_SHA.is_match(&sha) {
            return Err(BladSkryptu::Runtime(format!("repo bez gałęzi {galaz}")));
        }
        return Ok((galaz.to_owned(), sha));
    }
    let args = argumenty(&["ls-remote", "--symref", url, "HEAD"]);
    let out = git(&args, None, 60, env)?;
    let mut galaz_wynik = String::new();
    let mut sha = String::new();
    for line in linie(&out) {
        if line.starts_with("ref: ") && line.ends_with("\tHEAD") {
            let srodek = &line[5..line.len() - 5];
            galaz_wynik = srodek
                .strip_prefix("refs/heads/")
                .unwrap_or(srodek)
                .to_owned();
        } else if line.ends_with("\tHEAD") {
            sha = line.split('\t').next().unwrap_or("").to_owned();
        }
    }
    if galaz_wynik.is_empty() || !RE_SHA.is_match(&sha) {
        return Err(BladSkryptu::Runtime("repo bez gałęzi domyślnej".to_owned()));
    }
    Ok((galaz_wynik, sha))
}

fn drzewo(
    repo: &Path,
    sha: &str,
    env: &Env,
) -> Wynik<(HashSet<String>, HashSet<String>, HashMap<String, String>)> {
    let args = argumenty(&["ls-tree", "-r", "-d", "--name-only", sha]);
    let out = git(&args, Some(repo), 300, env)?;
    let katalogi: HashSet<String> = linie(&out)
        .into_iter()
        .filter(|p| p.matches('/').count() <= 1)
        .map(str::to_owned)
        .collect();
    let args = argumenty(&["ls-tree", "-r", "--name-only", sha]);
    let out = git(&args, Some(repo), 300, env)?;
    let skille: HashSet<String> = linie(&out)
        .into_iter()
        .filter(|p| p.rsplit('/').next().unwrap_or("") == "SKILL.md")
        .map(str::to_owned)
        .collect();
    let args = argumenty(&["ls-tree", sha]);
    let out = git(&args, Some(repo), 300, env)?;
    let mut licencje: HashMap<String, String> = HashMap::new();
    for line in linie(&out) {
        let Some((meta, name)) = line.split_once('\t') else {
            return Err(BladSkryptu::wyjatek(
                "ValueError",
                "not enough values to unpack (expected 2, got 1)",
            ));
        };
        if RE_LICENCJA.is_match(name) {
            let czesci: Vec<&str> = meta.split_whitespace().collect();
            let blob = czesci.get(2).ok_or_else(|| {
                BladSkryptu::wyjatek("IndexError", "list index out of range")
            })?;
            licencje.insert(name.to_owned(), (*blob).to_owned());
        }
    }
    Ok((katalogi, skille, licencje))
}

fn nowosci(
    url: &str,
    galaz: &str,
    od_wejsciowe: &str,
    _do: &str,
    robocze: &Path,
    env: &Env,
) -> Wynik<Value> {
    let repo = robocze;
    let mut wynik = Map::new();
    wynik.insert("przepisana".to_owned(), Value::Bool(false));
    let repo_tekst = str_sciezki(repo);
    let args = argumenty(&["init", "-q", "--bare", repo_tekst.as_str()]);
    git(&args, None, 300, env)?;
    let args = argumenty(&["remote", "add", "origin", url]);
    git(&args, Some(repo), 300, env)?;
    let args = argumenty(&["config", "remote.origin.promisor", "true"]);
    git(&args, Some(repo), 300, env)?;
    let args = argumenty(&["config", "remote.origin.partialclonefilter", "blob:none"]);
    git(&args, Some(repo), 300, env)?;
    let mut od = od_wejsciowe.to_owned();
    let args = argumenty(&["fetch", "-q", "--no-tags", "--depth=1", "origin", od.as_str()]);
    match git(&args, Some(repo), 300, env) {
        Ok(_) => {}
        Err(BladSkryptu::Runtime(_)) => od.clear(),
        Err(e) => return Err(e),
    }
    let ref_name = format!("refs/heads/{galaz}");
    if !od.is_empty() {
        let args = argumenty(&["log", "-1", "--format=%ct", od.as_str()]);
        let log_out = git(&args, Some(repo), 300, env)?;
        let ts_txt = system::py_strip(&log_out);
        let ts: i64 = ts_txt.parse().map_err(|_| {
            BladSkryptu::wyjatek(
                "ValueError",
                format!(
                    "invalid literal for int() with base 10: {}",
                    system::repr_napisu(ts_txt)
                ),
            )
        })?;
        let kiedy = Utc.timestamp_opt(ts, 0).single().ok_or_else(|| {
            BladSkryptu::wyjatek("ValueError", "timestamp out of range")
        })?;
        let od_daty = (kiedy - chrono::Duration::days(1))
            .format("%Y-%m-%dT%H:%M:%SZ")
            .to_string();
        let od_daty_arg = format!("--shallow-since={od_daty}");
        let refspec = format!("+{ref_name}:{ref_name}");
        let args = argumenty(&[
            "fetch",
            "-q",
            "--no-tags",
            od_daty_arg.as_str(),
            "origin",
            refspec.as_str(),
        ]);
        match git(&args, Some(repo), 300, env) {
            Ok(_) => {}
            Err(BladSkryptu::Runtime(_)) => {
                let args = argumenty(&[
                    "fetch",
                    "-q",
                    "--no-tags",
                    "--depth=200",
                    "origin",
                    refspec.as_str(),
                ]);
                git(&args, Some(repo), 300, env)?;
            }
            Err(e) => return Err(e),
        }
        let args = argumenty(&["merge-base", "--is-ancestor", od.as_str(), ref_name.as_str()]);
        let mut cmd = command_git(&args, Some(repo), env);
        let out = cmd
            .output()
            .map_err(|e| BladSkryptu::z_io(e, Path::new("git")))?;
        if !out.status.success() {
            wynik.insert("przepisana".to_owned(), Value::Bool(true));
        }
    } else {
        let refspec = format!("+{ref_name}:{ref_name}");
        let args = argumenty(&[
            "fetch",
            "-q",
            "--no-tags",
            "--depth=50",
            "origin",
            refspec.as_str(),
        ]);
        git(&args, Some(repo), 300, env)?;
        wynik.insert("przepisana".to_owned(), Value::Bool(true));
    }
    let przepisana = matches!(wynik.get("przepisana"), Some(Value::Bool(true)));
    let mut zakres: Vec<String> = if !od.is_empty() && !przepisana {
        vec![ref_name.clone(), "--not".to_owned(), od.clone()]
    } else {
        vec![ref_name.clone(), "-n".to_owned(), "50".to_owned()]
    };
    let mut args = argumenty(&["log", "--no-merges", "--format=%h%x09%cs%x09%s"]);
    args.append(&mut zakres);
    let log_out = git(&args, Some(repo), 300, env)?;
    let mut commity = Vec::new();
    for line in linie(&log_out) {
        if line.is_empty() {
            continue;
        }
        let mut czesci = line.splitn(3, '\t');
        let mut wpis = Map::new();
        for klucz in ["sha", "data", "tytul"] {
            let Some(czesc) = czesci.next() else {
                break;
            };
            wpis.insert(klucz.to_owned(), Value::String(czesc.to_owned()));
        }
        commity.push(Value::Object(wpis));
    }
    wynik.insert("commity".to_owned(), Value::Array(commity));
    if od.is_empty() {
        return Ok(Value::Object(wynik));
    }
    let args = argumenty(&["diff", "--no-renames", "--name-status", od.as_str(), ref_name.as_str()]);
    let diff_out = git(&args, Some(repo), 300, env)?;
    let mut zmiany: HashMap<String, Vec<String>> = HashMap::new();
    zmiany.insert("A".to_owned(), Vec::new());
    zmiany.insert("M".to_owned(), Vec::new());
    zmiany.insert("D".to_owned(), Vec::new());
    for line in linie(&diff_out) {
        let Some((kod, sciezka)) = line.split_once('\t') else {
            return Err(BladSkryptu::wyjatek(
                "ValueError",
                "not enough values to unpack (expected 2, got 1)",
            ));
        };
        let pierwszy = kod.chars().next().ok_or_else(|| {
            BladSkryptu::wyjatek("IndexError", "string index out of range")
        })?;
        zmiany
            .entry(pierwszy.to_string())
            .or_default()
            .push(sciezka.to_owned());
    }
    let (k0, s0, l0) = drzewo(repo, &od, env)?;
    let (k1, s1, l1) = drzewo(repo, &ref_name, env)?;
    let nowe: HashSet<String> = k1.difference(&k0).cloned().collect();
    let dodane = zmiany.get("A").cloned().unwrap_or_default();
    let mut zmienione = zmiany.get("M").cloned().unwrap_or_default();
    if let Some(t) = zmiany.get("T") {
        zmienione.extend(t.iter().cloned());
    }
    let usuniete = zmiany.get("D").cloned().unwrap_or_default();
    let mut nowe_katalogi: Vec<String> = nowe
        .iter()
        .filter(|k| {
            !k.contains('/')
                || k.rsplit_once('/')
                    .map(|(rodzic, _)| !nowe.contains(rodzic))
                    .unwrap_or(true)
        })
        .cloned()
        .collect();
    nowe_katalogi.sort();
    let mut nowe_skille: Vec<String> = s1.difference(&s0).cloned().collect();
    nowe_skille.sort();
    let zmiany_m = zmiany.get("M").cloned().unwrap_or_default();
    let mut zmienione_skille: Vec<String> = zmiany_m
        .iter()
        .filter(|s| s1.contains(*s) && s.rsplit('/').next().unwrap_or("") == "SKILL.md")
        .cloned()
        .collect();
    zmienione_skille.sort();
    let mut wszystkie_licencje: HashSet<String> = l0.keys().cloned().collect();
    wszystkie_licencje.extend(l1.keys().cloned());
    let mut licencja: Vec<String> = wszystkie_licencje
        .into_iter()
        .filter(|n| l0.get(n) != l1.get(n))
        .collect();
    licencja.sort();
    wynik.insert(
        "dodane".to_owned(),
        Value::Array(dodane.iter().map(|x| Value::String(x.clone())).collect()),
    );
    wynik.insert(
        "zmienione".to_owned(),
        Value::Array(zmienione.iter().map(|x| Value::String(x.clone())).collect()),
    );
    wynik.insert(
        "usuniete".to_owned(),
        Value::Array(usuniete.iter().map(|x| Value::String(x.clone())).collect()),
    );
    wynik.insert(
        "nowe_katalogi".to_owned(),
        Value::Array(nowe_katalogi.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "nowe_skille".to_owned(),
        Value::Array(nowe_skille.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "zmienione_skille".to_owned(),
        Value::Array(zmienione_skille.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "licencja".to_owned(),
        Value::Array(licencja.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(wynik))
}

// ------------------------------------------------------------------------------------------------ paczki

fn pobierz(url: &str) -> Wynik<Vec<u8>> {
    let parsed = match url::Url::parse(url) {
        Ok(u) => u,
        Err(_) => {
            return Err(BladSkryptu::wyjatek(
                "ValueError",
                format!("unknown url type: {}", system::repr_napisu(url)),
            ));
        }
    };
    match parsed.scheme() {
        "file" => {
            let path = parsed.to_file_path().map_err(|_| {
                BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {url}>"))
            })?;
            let plik = fs::File::open(&path).map_err(|e| {
                let b = Blad::systemu(e, &path);
                BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {b}>"))
            })?;
            let mut dane = Vec::new();
            plik
                .take(PACZKA_MAX + 1)
                .read_to_end(&mut dane)
                .map_err(|e| {
                    let b = Blad::bez_sciezki(e);
                    BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {b}>"))
                })?;
            if dane.len() as u64 > PACZKA_MAX {
                return Err(BladSkryptu::Runtime(format!(
                    "paczka większa niż {} MB",
                    PACZKA_MAX / (1024 * 1024)
                )));
            }
            Ok(dane)
        }
        "http" | "https" => {
            let klient = Klient::z_limitem(Duration::from_secs(60)).map_err(|e| {
                BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {e}>"))
            })?;
            let odp = klient
                .odpowiedz(url, "Python-urllib/3.13", &[], 0)
                .map_err(|e| {
                    BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {e}>"))
                })?;
            let status = odp.status();
            if status >= 400 {
                return Err(BladSkryptu::wyjatek(
                    "urllib.error.HTTPError",
                    format!("HTTP Error {status}: {}", odp.status_text()),
                ));
            }
            let mut dane = Vec::new();
            odp.into_reader()
                .take(PACZKA_MAX + 1)
                .read_to_end(&mut dane)
                .map_err(|e| {
                    BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {e}>"))
                })?;
            if dane.len() as u64 > PACZKA_MAX {
                return Err(BladSkryptu::Runtime(format!(
                    "paczka większa niż {} MB",
                    PACZKA_MAX / (1024 * 1024)
                )));
            }
            Ok(dane)
        }
        _ => Err(BladSkryptu::wyjatek(
            "ValueError",
            format!("unknown url type: {}", system::repr_napisu(url)),
        )),
    }
}

struct TempDir {
    sciezka: PathBuf,
}

impl TempDir {
    fn nowy(prefix: &str) -> Wynik<Self> {
        let baza = system::abspath(std::env::temp_dir().as_os_str())
            .map_err(|e| BladSkryptu::z_rdzenia(Blad::bez_sciezki(e)))?;
        for _ in 0..100 {
            let mut losowe = [0u8; 8];
            let _ = getrandom::getrandom(&mut losowe);
            let ogon: String = losowe.iter().map(|b| format!("{b:02x}")).collect();
            let p = baza.join(format!("{prefix}{ogon}"));
            match fs::create_dir(&p) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o700));
                    }
                    return Ok(TempDir { sciezka: p });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(BladSkryptu::z_io(e, &p)),
            }
        }
        Err(BladSkryptu::wyjatek(
            "FileExistsError",
            "[Errno 17] No usable temporary directory name found",
        ))
    }

    fn sciezka(&self) -> &Path {
        &self.sciezka
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

fn czy_zip(dane: &[u8]) -> bool {
    if dane.len() < 4 {
        return false;
    }
    let start_ok = dane.starts_with(b"PK\x03\x04")
        || dane.starts_with(b"PK\x05\x06")
        || dane.starts_with(b"PK\x07\x08");
    if !start_ok {
        return false;
    }
    if dane.starts_with(b"PK\x05\x06") {
        return dane.len() >= 22;
    }
    let start = dane.len().saturating_sub(65557);
    dane[start..].windows(4).any(|w| w == b"PK\x05\x06")
}

fn zbierz_pliki(katalog: &Path, wynik: &mut Vec<PathBuf>, sledz_dowiazania: bool) -> Wynik<()> {
    let mut wpisy: Vec<PathBuf> = Vec::new();
    let odczyt = fs::read_dir(katalog).map_err(|e| BladSkryptu::z_io(e, katalog))?;
    for wpis in odczyt {
        let wpis = wpis.map_err(|e| BladSkryptu::z_io(e, katalog))?;
        wpisy.push(wpis.path());
    }
    wpisy.sort();
    for p in wpisy {
        let meta = fs::symlink_metadata(&p).map_err(|e| BladSkryptu::z_io(e, &p))?;
        if meta.file_type().is_symlink() {
            if sledz_dowiazania
                && fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false)
            {
                wynik.push(p);
            }
            continue;
        }
        if meta.is_dir() {
            zbierz_pliki(&p, wynik, sledz_dowiazania)?;
        } else if meta.is_file() {
            wynik.push(p);
        }
    }
    Ok(())
}

fn pliki_paczki(dane: &[u8]) -> Wynik<Map<String, Value>> {
    let tmp = TempDir::nowy("jarvo-zrodla-paczki-")?;
    let archiwum = tmp.sciezka().join("archiwum");
    fs::write(&archiwum, dane).map_err(|e| BladSkryptu::z_io(e, &archiwum))?;
    let format = if czy_zip(dane) { "zip" } else { "tar" };
    let out = tmp.sciezka().join("out");
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    jarvo_rdzen::pobieracz::rozpakuj(&archiwum, &out, format, 0, None, &mut przerwanie).map_err(
        |blad| {
            let klasa = if format == "zip" { "BadZipFile" } else { "ReadError" };
            BladSkryptu::wyjatek(klasa, blad.to_string())
        },
    )?;
    let out_real = system::realpath(out.as_os_str()).map_err(|e| BladSkryptu::z_io(e, &out))?;
    let mut pliki = Vec::new();
    zbierz_pliki(&out_real, &mut pliki, false)?;
    let mut wynik = Map::new();
    for p in pliki {
        let rel = p
            .strip_prefix(&out_real)
            .map_err(|e| BladSkryptu::z_io(io::Error::other(e.to_string()), &p))?;
        let nazwa = as_posix(rel).replace('\\', "/");
        let przycieta = nazwa.trim_start_matches(|c| c == '.' || c == '/');
        let Some((_pierwszy, reszta)) = przycieta.split_once('/') else {
            continue;
        };
        if reszta.is_empty() {
            continue;
        }
        let bajty = fs::read(&p).map_err(|e| BladSkryptu::z_io(e, &p))?;
        wynik.insert(reszta.to_owned(), Value::String(sha256_hex(&bajty)));
    }
    Ok(wynik)
}

fn pliki_kopii(kopia: &Path, nazwy: &Map<String, Value>) -> Wynik<HashMap<String, String>> {
    let mut wstecz: HashMap<String, String> = HashMap::new();
    for (k, v) in nazwy {
        match v {
            Value::String(s) => {
                wstecz.insert(s.clone(), k.clone());
            }
            Value::Array(_) => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    "unhashable type: 'list'",
                ));
            }
            Value::Object(_) => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    "unhashable type: 'dict'",
                ));
            }
            _ => {}
        }
    }
    let mut wynik: HashMap<String, String> = HashMap::new();
    if !kopia.is_dir() {
        return Ok(wynik);
    }
    let mut pliki = Vec::new();
    zbierz_pliki(kopia, &mut pliki, true)?;
    for p in pliki {
        let jest_plikiem = fs::metadata(&p).map(|m| m.is_file()).unwrap_or(false);
        if !jest_plikiem {
            continue;
        }
        let rel = p.strip_prefix(kopia).map_err(|e| {
            BladSkryptu::z_io(io::Error::other(e.to_string()), &p)
        })?;
        let rel_posix = as_posix(rel).replace('\\', "/");
        let klucz = wstecz
            .get(&rel_posix)
            .cloned()
            .unwrap_or_else(|| rel_posix.clone());
        let bajty = fs::read(&p).map_err(|e| BladSkryptu::z_io(e, &p))?;
        wynik.insert(klucz, sha256_hex(&bajty));
    }
    Ok(wynik)
}

fn nazwy_slownik(spec_map: &Map<String, Value>) -> Wynik<Map<String, Value>> {
    let val = or_value(spec_map.get("nazwy"), Value::Object(Map::new()));
    match val {
        Value::Object(mapa) => Ok(mapa),
        Value::Array(lista) => {
            let mut out = Map::new();
            for (i, elem) in lista.iter().enumerate() {
                let (k, v) = match elem {
                    Value::Array(para) if para.len() == 2 => {
                        (para[0].clone(), para[1].clone())
                    }
                    Value::Array(para) => {
                        return Err(BladSkryptu::wyjatek(
                            "ValueError",
                            format!(
                                "dictionary update sequence element #{i} has length {}; 2 is required",
                                para.len()
                            ),
                        ));
                    }
                    Value::String(s) => {
                        let znaki: Vec<char> = s.chars().collect();
                        if znaki.len() == 2 {
                            (
                                Value::String(znaki[0].to_string()),
                                Value::String(znaki[1].to_string()),
                            )
                        } else {
                            return Err(BladSkryptu::wyjatek(
                                "ValueError",
                                format!(
                                    "dictionary update sequence element #{i} has length {}; 2 is required",
                                    znaki.len()
                                ),
                            ));
                        }
                    }
                    Value::Object(mapa) => {
                        let klucze: Vec<String> = mapa.keys().cloned().collect();
                        if klucze.len() == 2 {
                            (
                                Value::String(klucze[0].clone()),
                                Value::String(klucze[1].clone()),
                            )
                        } else {
                            return Err(BladSkryptu::wyjatek(
                                "ValueError",
                                format!(
                                    "dictionary update sequence element #{i} has length {}; 2 is required",
                                    klucze.len()
                                ),
                            ));
                        }
                    }
                    inne => {
                        return Err(BladSkryptu::wyjatek(
                            "TypeError",
                            format!("'{}' object is not iterable", typ_pythona(inne)),
                        ));
                    }
                };
                match &k {
                    Value::Array(_) => {
                        return Err(BladSkryptu::wyjatek(
                            "TypeError",
                            "unhashable type: 'list'",
                        ));
                    }
                    Value::Object(_) => {
                        return Err(BladSkryptu::wyjatek(
                            "TypeError",
                            "unhashable type: 'dict'",
                        ));
                    }
                    _ => {}
                }
                out.insert(tekst_pythona(&k), v);
            }
            Ok(out)
        }
        Value::String(_) => Err(BladSkryptu::wyjatek(
            "ValueError",
            "dictionary update sequence element #0 has length 1; 2 is required",
        )),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

fn sprawdz_paczke(nazwa: &str, spec: &Value, repo: &Path, _env: &Env) -> Wynik<Value> {
    let spec_map = mapa(spec, "get")?;
    let url = spec_map
        .get("paczka")
        .map(tekst_pythona)
        .unwrap_or_default();
    let mut w = Map::new();
    w.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    w.insert("repo".to_owned(), Value::String(url.clone()));
    w.insert("paczka".to_owned(), Value::Bool(true));
    w.insert(
        "status".to_owned(),
        spec_map.get("status").cloned().unwrap_or(Value::Null),
    );
    w.insert(
        "przejrzane".to_owned(),
        spec_map.get("przejrzane").cloned().unwrap_or(Value::Null),
    );
    w.insert("pin".to_owned(), Value::Null);
    let dane = match pobierz(&url) {
        Ok(dane) => dane,
        Err(e @ BladSkryptu::SystemExit(_)) => return Err(e),
        Err(e) => {
            w.insert(
                "blad".to_owned(),
                Value::String(format!("niedostępne: {}", e.tekst())),
            );
            return Ok(Value::Object(w));
        }
    };
    let glowa_sha = sha256_hex(&dane);
    w.insert("glowa".to_owned(), Value::String(glowa_sha.clone()));
    let zmiany = !matches!(
        w.get("przejrzane"),
        Some(Value::String(s)) if s.as_str() == glowa_sha.as_str()
    );
    w.insert("zmiany".to_owned(), Value::Bool(zmiany));
    if !zmiany {
        return Ok(Value::Object(w));
    }
    let nowe = match pliki_paczki(&dane) {
        Ok(nowe) => nowe,
        Err(e @ BladSkryptu::SystemExit(_)) => return Err(e),
        Err(e) => {
            w.insert(
                "blad".to_owned(),
                Value::String(format!("nie da się otworzyć paczki: {}", e.tekst())),
            );
            return Ok(Value::Object(w));
        }
    };
    w.insert("commity".to_owned(), Value::Array(Vec::new()));
    if spec_map.get("kopia").is_some_and(prawdziwa) {
        let kopia_tekst = tekst_pythona(spec_map.get("kopia").unwrap());
        let kopia_path = repo.join(&kopia_tekst);
        let nazwy_map = nazwy_slownik(spec_map)?;
        let stare = pliki_kopii(&kopia_path, &nazwy_map)?;
        let mut dodane: Vec<String> = nowe
            .keys()
            .filter(|k| !stare.contains_key(*k))
            .cloned()
            .collect();
        dodane.sort();
        let mut usuniete: Vec<String> = stare
            .keys()
            .filter(|k| !nowe.contains_key(*k))
            .cloned()
            .collect();
        usuniete.sort();
        let mut zmienione: Vec<String> = nowe
            .iter()
            .filter_map(|(k, v)| {
                let nowa = tekst_pythona(v);
                match stare.get(k) {
                    Some(stara) if stara.as_str() != nowa.as_str() => Some(k.clone()),
                    _ => None,
                }
            })
            .collect();
        zmienione.sort();
        w.insert(
            "dodane".to_owned(),
            Value::Array(dodane.iter().map(|x| Value::String(x.clone())).collect()),
        );
        w.insert(
            "usuniete".to_owned(),
            Value::Array(usuniete.iter().map(|x| Value::String(x.clone())).collect()),
        );
        w.insert(
            "zmienione".to_owned(),
            Value::Array(zmienione.iter().map(|x| Value::String(x.clone())).collect()),
        );
        let mut licencja: Vec<String> = dodane
            .iter()
            .chain(zmienione.iter())
            .chain(usuniete.iter())
            .filter(|p| RE_LICENCJA.is_match(p.rsplit('/').next().unwrap_or("")))
            .cloned()
            .collect();
        licencja.sort();
        w.insert(
            "licencja".to_owned(),
            Value::Array(licencja.into_iter().map(Value::String).collect()),
        );
        let zmienione_skille: Vec<Value> = zmienione
            .iter()
            .filter(|p| p.rsplit('/').next().unwrap_or("") == "SKILL.md")
            .cloned()
            .map(Value::String)
            .collect();
        w.insert(
            "zmienione_skille".to_owned(),
            Value::Array(zmienione_skille),
        );
    }
    Ok(Value::Object(w))
}

fn sprawdz_jedno(
    nazwa: &str,
    spec: &Value,
    piny: &HashMap<String, String>,
    robocze: &Path,
    repo: &Path,
    env: &Env,
) -> Wynik<Value> {
    let spec_map = mapa(spec, "get")?;
    if spec_map.get("paczka").is_some_and(prawdziwa) {
        return sprawdz_paczke(nazwa, spec, repo, env);
    }
    let url = spec_map
        .get("repo")
        .map(tekst_pythona)
        .unwrap_or_default();
    let klucz_pinu = {
        let niski = url.to_lowercase();
        niski.strip_suffix(".git").unwrap_or(niski.as_str()).to_owned()
    };
    let pin = piny
        .get(&klucz_pinu)
        .map(|s| Value::String(s.clone()))
        .unwrap_or(Value::Null);
    let mut w = Map::new();
    w.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    w.insert("repo".to_owned(), Value::String(url.clone()));
    w.insert(
        "status".to_owned(),
        spec_map.get("status").cloned().unwrap_or(Value::Null),
    );
    w.insert(
        "przejrzane".to_owned(),
        spec_map.get("przejrzane").cloned().unwrap_or(Value::Null),
    );
    w.insert("pin".to_owned(), pin);
    let galaz_arg = or_tekst(spec_map.get("galaz"));
    match glowa(&url, &galaz_arg, env) {
        Ok((galaz, glowa_sha)) => {
            w.insert("galaz".to_owned(), Value::String(galaz.clone()));
            w.insert("glowa".to_owned(), Value::String(glowa_sha.clone()));
            let zmiany = !matches!(
                w.get("przejrzane"),
                Some(Value::String(s)) if s.as_str() == glowa_sha.as_str()
            );
            w.insert("zmiany".to_owned(), Value::Bool(zmiany));
            if zmiany {
                let przejrzane = w
                    .get("przejrzane")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let robocze_repo = robocze.join(format!("{nazwa}.git"));
                match nowosci(
                    &url,
                    &galaz,
                    &przejrzane,
                    &glowa_sha,
                    &robocze_repo,
                    env,
                ) {
                    Ok(nowe) => {
                        if let Value::Object(mapa) = nowe {
                            for (k, v) in mapa {
                                w.insert(k, v);
                            }
                        }
                    }
                    Err(BladSkryptu::Runtime(msg)) => {
                        w.insert(
                            "blad".to_owned(),
                            Value::String(format!("nie udało się pobrać historii: {msg}")),
                        );
                    }
                    Err(BladSkryptu::Timeout(msg)) => {
                        w.insert(
                            "blad".to_owned(),
                            Value::String(format!("nie udało się pobrać historii: {msg}")),
                        );
                    }
                    Err(e) => return Err(e),
                }
            }
        }
        Err(BladSkryptu::Runtime(msg)) => {
            w.insert(
                "blad".to_owned(),
                Value::String(format!("niedostępne: {msg}")),
            );
        }
        Err(BladSkryptu::Timeout(msg)) => {
            w.insert(
                "blad".to_owned(),
                Value::String(format!("niedostępne: {msg}")),
            );
        }
        Err(e) => return Err(e),
    }
    Ok(Value::Object(w))
}

fn piny_z_locka(repo: &Path, env: &Env) -> Wynik<HashMap<String, String>> {
    let lock = fleet::load_lock(repo, env, None).map_err(BladSkryptu::z_budowy)?;
    let lock_map = mapa(&lock, "get")?;
    let sources = or_value(lock_map.get("sources"), Value::Object(Map::new()));
    let sources_map = mapa(&sources, "values")?;
    let mut out = HashMap::new();
    for spec in sources_map.values() {
        let spec_map = mapa(spec, "get")?;
        if spec_map.get("type").and_then(Value::as_str) == Some("git")
            && spec_map.get("repo").is_some_and(prawdziwa)
        {
            let repo_val = spec_map.get("repo").unwrap();
            let niski = tekst_pythona(repo_val).to_lowercase();
            let klucz = niski.strip_suffix(".git").unwrap_or(niski.as_str()).to_owned();
            let rev = spec_map
                .get("rev")
                .map(tekst_pythona)
                .unwrap_or_default();
            out.insert(klucz, rev);
        }
    }
    Ok(out)
}

fn sprawdz(
    zrodla: &Map<String, Value>,
    nazwy: Option<&[String]>,
    repo: &Path,
    env: &Env,
) -> Wynik<Vec<Value>> {
    let lista: Vec<String> = match nazwy {
        Some(n) if !n.is_empty() => n.to_vec(),
        _ => zrodla.keys().cloned().collect(),
    };
    let mut wybrane: Vec<(String, Value)> = Vec::new();
    for n in lista {
        if wybrane.iter().any(|(x, _)| x == &n) {
            continue;
        }
        let spec = zrodla
            .get(&n)
            .cloned()
            .ok_or_else(|| key_error(&n))?;
        wybrane.push((n, spec));
    }
    let piny = piny_z_locka(repo, env)?;
    let tmp = TempDir::nowy("jarvo-zrodla-")?;
    if wybrane.is_empty() {
        return Ok(Vec::new());
    }
    let kolejka: Mutex<VecDeque<(usize, String, Value)>> = Mutex::new(
        wybrane
            .iter()
            .enumerate()
            .map(|(i, (n, s))| (i, n.clone(), s.clone()))
            .collect(),
    );
    let (nadawca, odbiorca) = mpsc::channel::<(usize, Wynik<Value>)>();
    let watki = 8usize.min(wybrane.len()).max(1);
    let repo_ref = repo;
    let env_ref = env;
    std::thread::scope(|zakres| {
        for _ in 0..watki {
            let nadawca = nadawca.clone();
            let kolejka_ref = &kolejka;
            let piny_ref = &piny;
            let tmp_ref = &tmp;
            let _ = zakres.spawn(move || loop {
                let zadanie = {
                    let mut q = kolejka_ref.lock().unwrap_or_else(|e| e.into_inner());
                    q.pop_front()
                };
                let Some((idx, nazwa, spec)) = zadanie else {
                    break;
                };
                let wynik = sprawdz_jedno(&nazwa, &spec, piny_ref, tmp_ref.sciezka(), repo_ref, env_ref);
                let _ = nadawca.send((idx, wynik));
            });
        }
    });
    drop(nadawca);
    let mut slots: Vec<Option<Wynik<Value>>> = (0..wybrane.len()).map(|_| None).collect();
    for (idx, wynik) in odbiorca {
        slots[idx] = Some(wynik);
    }
    let mut out = Vec::with_capacity(wybrane.len());
    for slot in slots {
        match slot {
            Some(Ok(v)) => out.push(v),
            Some(Err(e)) => return Err(e),
            None => {
                return Err(BladSkryptu::wyjatek(
                    "RuntimeError",
                    "brak wyniku sprawdzania źródła",
                ));
            }
        }
    }
    Ok(out)
}

// ------------------------------------------------------------------------------------------------ raport

fn krotko(v: Option<&Value>) -> String {
    match v {
        Some(Value::String(s)) => s.chars().take(7).collect(),
        _ => String::new(),
    }
}

fn krotko_str(s: &str) -> String {
    s.chars().take(7).collect()
}

fn commity_liczba(n: usize) -> String {
    if n == 1 {
        return "1 commit".to_owned();
    }
    let m10 = n % 10;
    let m100 = n % 100;
    if (2..=4).contains(&m10) && !(12..=14).contains(&m100) {
        format!("{n} commity")
    } else {
        format!("{n} commitów")
    }
}

fn lista_wynikowa(tytul: &str, v: Option<&Value>, pelny: bool) -> Vec<String> {
    let pozycje: Vec<String> = match v {
        Some(Value::Array(lista)) => lista.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) if !s.is_empty() => s.chars().map(|c| c.to_string()).collect(),
        Some(Value::Object(mapa)) if !mapa.is_empty() => mapa.keys().cloned().collect(),
        _ => return Vec::new(),
    };
    if pozycje.is_empty() {
        return Vec::new();
    }
    let widac: Vec<String> = if pelny {
        pozycje.clone()
    } else {
        pozycje.iter().take(POKAZ_POZYCJI).cloned().collect()
    };
    let reszta = pozycje.len() - widac.len();
    let lista = widac
        .iter()
        .map(|p| format!("`{p}`"))
        .collect::<Vec<_>>()
        .join(", ");
    let ogon = if reszta > 0 {
        format!(" i {reszta} więcej")
    } else {
        String::new()
    };
    vec![format!("- {tytul}: {lista}{ogon}")]
}

fn liczba_elementow(w: &Map<String, Value>, klucz: &str) -> usize {
    w.get(klucz)
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0)
}

fn wartosc_tekst(w: &Map<String, Value>, klucz: &str) -> String {
    w.get(klucz).map(tekst_pythona).unwrap_or_default()
}

fn pole_w(c: &Value, klucz: &str) -> String {
    c.get(klucz).map(tekst_pythona).unwrap_or_default()
}

fn raport(wyniki: &[Value], pelny: bool) -> String {
    let zmienione: Vec<&Map<String, Value>> = wyniki
        .iter()
        .filter_map(Value::as_object)
        .filter(|w| w.get("zmiany").is_some_and(prawdziwa) && !w.get("blad").is_some_and(prawdziwa))
        .collect();
    let bledy: Vec<&Map<String, Value>> = wyniki
        .iter()
        .filter_map(Value::as_object)
        .filter(|w| w.get("blad").is_some_and(prawdziwa))
        .collect();
    let pelne: Vec<&Map<String, Value>> = zmienione
        .iter()
        .copied()
        .filter(|w| !matches!(w.get("status"), Some(Value::String(s)) if s.as_str() == "odlozone"))
        .collect();
    let skrot: Vec<&Map<String, Value>> = zmienione
        .iter()
        .copied()
        .filter(|w| matches!(w.get("status"), Some(Value::String(s)) if s.as_str() == "odlozone"))
        .collect();
    let dzis = chrono::Local::now().date_naive().format("%Y-%m-%d").to_string();
    let mut out: Vec<String> = Vec::new();
    out.push(format!("# Źródła Jarva: nowości ({dzis})"));
    out.push(String::new());
    out.push(format!(
        "Sprawdzone: {} · bez zmian: {} · ze zmianami: {} · niedostępne: {}",
        wyniki.len(),
        wyniki.len() - zmienione.len() - bledy.len(),
        zmienione.len(),
        bledy.len()
    ));
    out.push(String::new());
    if zmienione.is_empty() && bledy.is_empty() {
        out.push("Nic nowego od ostatniego przeglądu.".to_owned());
    }
    for w in pelne {
        let mut ile = if w.get("przepisana").is_some_and(prawdziwa) {
            "ostatnie commity".to_owned()
        } else {
            commity_liczba(liczba_elementow(w, "commity"))
        };
        let paczka = w.get("paczka").is_some_and(prawdziwa);
        if paczka {
            ile = "nowa wersja paczki".to_owned();
        }
        let nazwa = wartosc_tekst(w, "nazwa");
        let status = w
            .get("status")
            .map(tekst_pythona)
            .unwrap_or_else(|| "None".to_owned());
        out.push(format!(
            "## {nazwa} ({status}): {ile} od `{}`",
            krotko(w.get("przejrzane"))
        ));
        out.push(String::new());
        if let Some(Value::String(repo)) = w.get("repo")
            && repo.starts_with("https://github.com/")
        {
            out.push(format!(
                "{repo}/compare/{}...{}",
                krotko(w.get("przejrzane")),
                krotko(w.get("glowa"))
            ));
            out.push(String::new());
        }
        if w.get("przepisana").is_some_and(prawdziwa) {
            out.push(
                "- ⚠ przejrzanego commitu nie ma już w historii gałęzi (historia przepisana): przejrzyj od nowa"
                    .to_owned(),
            );
        }
        if w.get("pin").is_some_and(prawdziwa) {
            let same = matches!(
                (w.get("pin"), w.get("przejrzane")),
                (Some(Value::String(a)), Some(Value::String(b))) if a.as_str() == b.as_str()
            );
            out.push(format!(
                "- we flocie: `{}` (skills.lock.yaml){}",
                krotko(w.get("pin")),
                if same { ", to samo co przejrzane" } else { "" }
            ));
        }
        if let Some(Value::Array(licencja)) = w.get("licencja")
            && !licencja.is_empty()
        {
            let lista = licencja
                .iter()
                .map(|p| format!("`{}`", tekst_pythona(p)))
                .collect::<Vec<_>>()
                .join(", ");
            out.push(format!(
                "- ⚠ zmiana licencji: {lista} (sprawdź, czy nadal wolno nam z tego korzystać)"
            ));
        }
        out.extend(lista_wynikowa("nowe katalogi", w.get("nowe_katalogi"), pelny));
        out.extend(lista_wynikowa("nowe skille", w.get("nowe_skille"), pelny));
        out.extend(lista_wynikowa(
            "zmienione skille",
            w.get("zmienione_skille"),
            pelny,
        ));
        if paczka {
            out.push(format!(
                "- paczka {}: SHA-256 `{}…` (przejrzana `{}…`)",
                wartosc_tekst(w, "repo"),
                krotko(w.get("glowa")),
                krotko(w.get("przejrzane"))
            ));
            out.extend(lista_wynikowa(
                "nowe pliki względem naszej kopii",
                w.get("dodane"),
                pelny,
            ));
            out.extend(lista_wynikowa("zmienione pliki", w.get("zmienione"), pelny));
            out.extend(lista_wynikowa(
                "pliki, których już nie ma",
                w.get("usuniete"),
                pelny,
            ));
        } else if w.contains_key("dodane") {
            out.push(format!(
                "- pliki: {} nowych, {} zmienionych, {} usuniętych",
                liczba_elementow(w, "dodane"),
                liczba_elementow(w, "zmienione"),
                liczba_elementow(w, "usuniete")
            ));
        }
        let commity: Vec<Value> = match w.get("commity") {
            Some(Value::Array(lista)) => lista.clone(),
            _ => Vec::new(),
        };
        let widac: Vec<Value> = if pelny {
            commity.clone()
        } else {
            commity.iter().take(POKAZ_COMMITOW).cloned().collect()
        };
        if !widac.is_empty() {
            out.push("- commity:".to_owned());
            for c in &widac {
                out.push(format!(
                    "  - `{}` {} {}",
                    pole_w(c, "sha"),
                    pole_w(c, "data"),
                    pole_w(c, "tytul")
                ));
            }
            if commity.len() > widac.len() {
                out.push(format!(
                    "  - … i {} starszych",
                    commity.len() - widac.len()
                ));
            }
        }
        out.push(String::new());
    }
    if !skrot.is_empty() {
        out.push("## Odłożone (tylko skrót)".to_owned());
        out.push(String::new());
        for w in skrot {
            out.push(format!(
                "- {}: {} ({})",
                wartosc_tekst(w, "nazwa"),
                commity_liczba(liczba_elementow(w, "commity")),
                wartosc_tekst(w, "repo")
            ));
        }
        out.push(String::new());
    }
    if !bledy.is_empty() {
        out.push("## Niedostępne".to_owned());
        out.push(String::new());
        for w in bledy {
            out.push(format!(
                "- {} ({}): {}",
                wartosc_tekst(w, "nazwa"),
                wartosc_tekst(w, "repo"),
                wartosc_tekst(w, "blad")
            ));
        }
        out.push(String::new());
    }
    if !zmienione.is_empty() {
        out.push(
            "Po przeglądzie: `python3 scripts/zrodla.py przejrzane <nazwa>` (zapisuje obecny commit jako przejrzany). Wdrożenie czegokolwiek tylko po zgodzie właściciela."
                .to_owned(),
        );
    }
    let tekst = out.join("\n");
    let przyciete = tekst.trim_end_matches(system::py_isspace);
    format!("{przyciete}\n")
}

// ------------------------------------------------------------------------------------------------ zapis spisu

fn linia_lamie(c: char) -> bool {
    matches!(
        c,
        '\n' | '\r' | '\x0b' | '\x0c' | '\x1c'..='\x1e' | '\u{85}' | '\u{2028}' | '\u{2029}'
    )
}

fn splitlines_keepends(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((i, c)) = iter.next() {
        if linia_lamie(c) {
            let mut end = i + c.len_utf8();
            if c == '\r' && iter.peek().is_some_and(|&(_, n)| n == '\n') {
                let (j, n) = iter.next().unwrap();
                end = j + n.len_utf8();
            }
            out.push(s[start..end].to_owned());
            start = end;
        }
    }
    if start < s.len() {
        out.push(s[start..].to_owned());
    }
    out
}

fn usun_pierwszy_token(s: &str) -> String {
    let mut iter = s.char_indices().peekable();
    while let Some((_, c)) = iter.peek().copied() {
        if system::py_isspace(c) {
            iter.next();
        } else {
            break;
        }
    }
    let Some((start, c)) = iter.peek().copied() else {
        return s.to_owned();
    };
    if c == '#' || system::py_isspace(c) {
        return s.to_owned();
    }
    let mut koniec = start;
    while let Some((i, z)) = iter.peek().copied() {
        if z == '#' || system::py_isspace(z) {
            break;
        }
        iter.next();
        koniec = i + z.len_utf8();
    }
    s[koniec..].to_owned()
}

fn ustaw(path: &Path, nazwa: &str, klucz: &str, wartosc: &str) -> Wynik<()> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10)
        .map_err(BladSkryptu::z_rdzenia)?;
    let mut lines = splitlines_keepends(&tekst);
    let szukany = format!("  {nazwa}:");
    let start = lines
        .iter()
        .position(|l| l.trim_end_matches('\n') == szukany.as_str());
    let Some(start) = start else {
        return Err(BladSkryptu::Spis(format!(
            "nie ma źródła {} w {}",
            system::repr_napisu(nazwa),
            nazwa_path(path)
        )));
    };
    let prefiks = format!("    {klucz}:");
    for i in (start + 1)..lines.len() {
        if !lines[i].starts_with("    ") {
            break;
        }
        if lines[i].starts_with(prefiks.as_str()) {
            let po_dwukropku = lines[i].split_once(':').map(|(_, p)| p).unwrap_or("");
            let reszta = usun_pierwszy_token(po_dwukropku);
            let ogon = if system::py_strip(&reszta).is_empty() {
                "\n".to_owned()
            } else {
                reszta
            };
            lines[i] = format!("    {klucz}: {wartosc}{ogon}");
            let nowy = lines.concat();
            fs::write(path, nowy.as_bytes()).map_err(|e| BladSkryptu::z_io(e, path))?;
            return Ok(());
        }
    }
    Err(BladSkryptu::Spis(format!("{nazwa}: brak pola {klucz}")))
}

// ------------------------------------------------------------------------------------------------ CLI

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

#[allow(clippy::too_many_arguments)]
fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    wybory: Option<&[&str]>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let nargs = if matches!(akcja, "_StoreTrueAction" | "_HelpAction") {
        Value::String("0".to_owned())
    } else {
        Value::Null
    };
    let wybory_val = match wybory {
        Some(lista) => json!(lista),
        None => Value::Null,
    };
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": wybory_val,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_pozycyjna(
    dest: &str,
    nargs: Option<&str>,
    wybory: Option<&[&str]>,
    wymagane: bool,
) -> Value {
    let wybory_val = match wybory {
        Some(lista) => json!(lista),
        None => Value::Null,
    };
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": wybory_val,
        "wymagane": wymagane,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn podparser(prog: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn dziecko(nazwa: &str, pomoc: &str, parser: Value) -> Value {
    json!({
        "nazwa": nazwa,
        "aliasy": [],
        "pomoc": pomoc,
        "parser": parser
    })
}

fn schemat_argumentow(spis_domyslny: &str) -> Value {
    let lista = podparser(
        "zrodla.py lista",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy()]})],
    );
    let sprawdz = podparser(
        "zrodla.py sprawdz",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("nazwy", Some("*"), None, false)]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--json"],
                        "json",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        None
                    ),
                    akcja_opcji(
                        &["--pelny"],
                        "pelny",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("wszystkie commity i ścieżki, bez skracania")
                    )
                ]
            }),
        ],
    );
    let przejrzane = podparser(
        "zrodla.py przejrzane",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("nazwa", None, None, true),
                    akcja_pozycyjna("commit", Some("?"), None, false)
                ]
            }),
            json!({"tytul": "options", "akcje": [akcja_pomocy()]}),
        ],
    );
    let status = podparser(
        "zrodla.py status",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("nazwa", None, None, true),
                    akcja_pozycyjna("status", None, Some(&STATUSY[..]), true)
                ]
            }),
            json!({"tytul": "options", "akcje": [akcja_pomocy()]}),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "zrodla.py",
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
                        dziecko("lista", "wszystkie źródła ze statusem", lista),
                        dziecko("sprawdz", "nowości względem przejrzanych commitów", sprawdz),
                        dziecko("przejrzane", "zapisz przejrzany commit albo SHA-256 paczki (domyślnie obecny)", przejrzane),
                        dziecko("status", "zmień status źródła", status)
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
                        &["--spis"],
                        "spis",
                        "_StoreAction",
                        "str",
                        None,
                        Value::String(spis_domyslny.to_owned()),
                        Some("==SUPPRESS==")
                    )
                ]
            }
        ]
    })
}

fn pad_prawo(s: &str, szerokosc: usize) -> String {
    let dl = s.chars().count();
    if dl >= szerokosc {
        s.to_owned()
    } else {
        format!("{s}{}", " ".repeat(szerokosc - dl))
    }
}

fn pad_lewo(s: &str, szerokosc: usize) -> String {
    let dl = s.chars().count();
    if dl >= szerokosc {
        s.to_owned()
    } else {
        format!("{}{s}", " ".repeat(szerokosc - dl))
    }
}

fn format_13(v: &Value) -> Wynik<String> {
    match v {
        Value::String(s) => Ok(pad_prawo(s, 13)),
        Value::Bool(b) => Ok(pad_lewo(if *b { "1" } else { "0" }, 13)),
        Value::Number(_) => Ok(pad_lewo(&tekst_pythona(v), 13)),
        Value::Null | Value::Array(_) | Value::Object(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!(
                "unsupported format string passed to {}.__format__",
                typ_pythona(v)
            ),
        )),
    }
}

fn glowny(argv: &[String]) -> Wynik<i32> {
    let repo = korzen_repo();
    let env = env_git(&env_procesu());
    let spis_domyslny = repo.join("vendor").join("zrodla.yaml");
    let spis_domyslny_tekst = str_sciezki(&spis_domyslny);
    let pola = match parsuj_skrypt(&schemat_argumentow(&spis_domyslny_tekst), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(BladSkryptu::z_rdzenia(blad)),
    };
    let spis_arg = pola
        .get("spis")
        .and_then(Value::as_str)
        .unwrap_or(spis_domyslny_tekst.as_str())
        .to_owned();
    let spis_path = system::pathlib(std::ffi::OsStr::new(&spis_arg));
    let cmd = pola
        .get("cmd")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    let zrodla = wczytaj(&spis_path)?;
    if cmd == "lista" {
        let mut out = String::new();
        for (n, s) in &zrodla {
            let s_map = mapa(s, "get")?;
            let status = s_map
                .get("status")
                .cloned()
                .unwrap_or_else(|| Value::String(String::new()));
            let status_pad = format_13(&status)?;
            let repo_lub_paczka = match s_map.get("repo") {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => s_map.get("paczka").cloned().unwrap_or(Value::Null),
            };
            out.push_str(&format!(
                "{} {} {}  {}\n",
                pad_prawo(n, 32),
                status_pad,
                krotko(s_map.get("przejrzane")),
                tekst_pythona(&repo_lub_paczka)
            ));
        }
        wypisz_stdout(&out);
        return Ok(0);
    }
    if cmd == "sprawdz" {
        let nazwy_val = pola
            .get("nazwy")
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let nazwy: Vec<String> = match nazwy_val {
            Value::Array(lista) => lista.iter().map(tekst_pythona).collect(),
            inne => vec![tekst_pythona(&inne)],
        };
        let nieznane: Vec<String> = nazwy
            .iter()
            .filter(|n| !zrodla.contains_key(n.as_str()))
            .cloned()
            .collect();
        if !nieznane.is_empty() {
            return Err(BladSkryptu::Spis(format!(
                "nieznane źródła: {}",
                nieznane.join(", ")
            )));
        }
        let wyniki = sprawdz(
            &zrodla,
            if nazwy.is_empty() { None } else { Some(nazwy.as_slice()) },
            &repo,
            &env,
        )?;
        let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
        let pelny = pola.get("pelny").and_then(Value::as_bool).unwrap_or(false);
        if json_flag {
            let tekst = format!(
                "{}\n",
                dumps(&Value::Array(wyniki.clone()), false, false, Some(2))
            );
            wypisz_stdout(&tekst);
        } else {
            let tekst = raport(&wyniki, pelny);
            wypisz_stdout(&tekst);
        }
        let ma_blad = wyniki
            .iter()
            .any(|w| w.get("blad").is_some_and(prawdziwa));
        return Ok(if ma_blad { 1 } else { 0 });
    }
    let nazwa = pola
        .get("nazwa")
        .and_then(Value::as_str)
        .unwrap_or_default()
        .to_owned();
    if !zrodla.contains_key(&nazwa) {
        return Err(BladSkryptu::Spis(format!(
            "nie ma źródła {} w {}",
            system::repr_napisu(&nazwa),
            nazwa_path(&spis_path)
        )));
    }
    if cmd == "status" {
        let status = pola
            .get("status")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned();
        ustaw(&spis_path, &nazwa, "status", &status)?;
        wypisz_stdout(&format!("{nazwa}: status {status}\n"));
        return Ok(0);
    }
    let commit = pola
        .get("commit")
        .and_then(Value::as_str)
        .map(str::to_owned)
        .filter(|s| !s.is_empty());
    let spec = zrodla.get(&nazwa).unwrap();
    let spec_map = mapa(spec, "get")?;
    let sha = if spec_map.get("paczka").is_some_and(prawdziwa) {
        let sha = match commit {
            Some(c) => c,
            None => {
                let paczka_val = spec_map
                    .get("paczka")
                    .ok_or_else(|| key_error("paczka"))?;
                let url = tekst_pythona(paczka_val);
                let dane = pobierz(&url)?;
                sha256_hex(&dane)
            }
        };
        if !RE_SHA256.is_match(&sha) {
            return Err(BladSkryptu::Spis(
                "podaj SHA-256 paczki (64 znaki)".to_owned(),
            ));
        }
        sha
    } else {
        let sha = match commit {
            Some(c) => c,
            None => {
                let repo_val = spec_map.get("repo").ok_or_else(|| key_error("repo"))?;
                let url = tekst_pythona(repo_val);
                let galaz = or_tekst(spec_map.get("galaz"));
                let (_, glowa_sha) = glowa(&url, &galaz, &env)?;
                glowa_sha
            }
        };
        if !RE_SHA.is_match(&sha) {
            return Err(BladSkryptu::Spis(
                "podaj pełny SHA commitu (40 znaków)".to_owned(),
            ));
        }
        sha
    };
    ustaw(&spis_path, &nazwa, "przejrzane", &sha)?;
    wypisz_stdout(&format!(
        "{nazwa}: przejrzane do {}\n",
        krotko_str(&sha)
    ));
    Ok(0)
}

/// Uruchamia `zrodla.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(BladSkryptu::Spis(msg)) | Err(BladSkryptu::Runtime(msg)) => {
            wypisz_stderr(&format!("zrodla: {msg}\n"));
            1
        }
        Err(BladSkryptu::SystemExit(msg)) => {
            wypisz_stderr(&format!("{msg}\n"));
            1
        }
        Err(BladSkryptu::Timeout(msg)) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  subprocess.TimeoutExpired: {msg}\n"
            ));
            1
        }
        Err(BladSkryptu::Wyjatek { klasa, tekst }) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {klasa}: {tekst}\n"
            ));
            1
        }
    }
}
