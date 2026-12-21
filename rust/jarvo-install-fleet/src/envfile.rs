//! Pliki `.env`: odczyt z maskowaniem, scalanie z sekretów, wspólne klucze floty i ochrona uprawnień.

use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::thread;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::WINDOWS;
use jarvo_rdzen::system;

static LINIA_ENV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=(.*)$").expect("LINIA_ENV"));

pub const BEGIN: &str = "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)";
pub const END: &str = "# <<< Jarvo: klucze wspólne";
pub const STATE: &str = ".jarvo-shared-keys.json";
const FALLBACK_SUFFIXES: [&str; 6] = [
    "_API_KEY",
    "_API_TOKEN",
    "_BASE_URL",
    "_API_URL",
    "_ACCESS_KEY",
    "_SECRET_KEY",
];
const NEVER_SHARED: [&str; 3] = [
    "API_SERVER_KEY",
    "HERMES_DASHBOARD_BASIC_AUTH_PASSWORD",
    "SUDO_PASSWORD",
];

fn rstrip_py(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

/// Linie tekstu jak `str.splitlines()` (bez końcowej pustej linii po ostatnim `\n`).
fn splitlines(text: &str) -> Vec<String> {
    let mut linie: Vec<String> = text.split('\n').map(str::to_owned).collect();
    if linie.last().is_some_and(|l| l.is_empty()) {
        linie.pop();
    }
    linie
}

/// `czytaj_env`: `{nazwa: wartość}` z `.env` (cudzysłowy zdjęte, komentarz po wartości bez cudzysłowu obcięty);
/// brak pliku = pusty słownik. Zachowuje kolejność pierwszego wystąpienia klucza.
pub fn czytaj_env(plik: &Path) -> Vec<(String, String)> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8Sig, 10) {
        Ok(t) => t,
        Err(_) => return Vec::new(),
    };
    let mut wynik: Vec<(String, String)> = Vec::new();
    for linia in splitlines(&tekst) {
        if linia.trim_start().starts_with('#') {
            continue;
        }
        let Some(m) = LINIA_ENV.captures(&linia) else {
            continue;
        };
        let nazwa = m.get(1).map_or("", |x| x.as_str()).to_owned();
        let mut wartosc = system::py_strip(m.get(2).map_or("", |x| x.as_str())).to_owned();
        let znaki: Vec<char> = wartosc.chars().collect();
        if znaki.len() >= 2 && znaki[0] == znaki[znaki.len() - 1] && (znaki[0] == '\'' || znaki[0] == '"') {
            wartosc = znaki[1..znaki.len() - 1].iter().collect();
        } else if let Some((przed, _)) = wartosc.split_once(" #") {
            wartosc = rstrip_py(przed).to_owned();
        }
        if let Some((_, v)) = wynik.iter_mut().find(|(k, _)| *k == nazwa) {
            *v = wartosc;
        } else {
            wynik.push((nazwa, wartosc));
        }
    }
    wynik
}

fn parse_env_surowe(plik: &Path) -> Result<Vec<(String, String)>, Blad> {
    if !plik.exists() {
        return Ok(Vec::new());
    }
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    let mut out: Vec<(String, String)> = Vec::new();
    for linia in splitlines(&tekst) {
        if linia.trim_start().starts_with('#') {
            continue;
        }
        let Some(m) = LINIA_ENV.captures(&linia) else {
            continue;
        };
        let nazwa = m.get(1).map_or("", |x| x.as_str()).to_owned();
        let wartosc = system::py_strip(m.get(2).map_or("", |x| x.as_str())).to_owned();
        if let Some((_, v)) = out.iter_mut().find(|(k, _)| *k == nazwa) {
            *v = wartosc;
        } else {
            out.push((nazwa, wartosc));
        }
    }
    Ok(out)
}

/// Dostęp pliku tylko dla właściciela (POSIX 0600, Windows ACL).
pub fn tylko_dla_wlasciciela(plik: &Path) -> Result<(), Blad> {
    przenosne::chron(plik, Some(false))
}

/// `merge_env.py`: scalenie sekretów z pliku źródłowego do docelowego `.env`; zwraca linie wyjścia pomocnika.
pub fn merge_env(src: &Path, dst: &Path, tylko: &[String]) -> Result<Vec<String>, Blad> {
    let zrodlo = parse_env_surowe(src)?;
    let mut lines: Vec<String> = if dst.exists() {
        let tekst = przenosne::czytaj_tekst(dst, Kodowanie::Utf8, 10)?;
        splitlines(&tekst)
    } else {
        Vec::new()
    };
    let parent1 = dst.parent();
    let parent2 = parent1.and_then(|p| p.parent());
    let host = if parent2.and_then(|p| p.file_name()).and_then(|n| n.to_str()) == Some("profiles") {
        parent2
            .and_then(|p| p.parent())
            .map(|p| p.join(".env"))
            .unwrap_or_else(|| dst.to_path_buf())
    } else {
        dst.to_path_buf()
    };
    let root_lines: Vec<String> = if host == dst {
        lines.clone()
    } else if host.exists() {
        let tekst = przenosne::czytaj_tekst(&host, Kodowanie::Utf8, 10)?;
        splitlines(&tekst)
    } else {
        Vec::new()
    };
    let mut panel: HashSet<String> = HashSet::new();
    for s in &root_lines {
        if let Some(wartosc) = s.strip_prefix("# jarvo:panel ") {
            panel.insert(wartosc.to_owned());
        }
    }
    if !panel.is_empty() {
        let mut obecne: HashSet<String> = HashSet::new();
        for s in &root_lines {
            if let Some(m) = LINIA_ENV.captures(s) {
                let v = system::py_strip(m.get(2).map_or("", |x| x.as_str()));
                if !matches!(v, "" | "\"\"" | "''") {
                    obecne.insert(m.get(1).map_or("", |x| x.as_str()).to_owned());
                }
            }
        }
        panel.retain(|k| obecne.contains(k));
    }
    let mut updates: Vec<(String, String)> = Vec::new();
    for (k, v) in zrodlo {
        if panel.contains(&k) || matches!(v.as_str(), "" | "\"\"" | "''") {
            continue;
        }
        if !tylko.is_empty() && !tylko.iter().any(|t| *t == k) {
            continue;
        }
        updates.push((k, v));
    }
    let mut seen: HashSet<String> = HashSet::new();
    for linia in &mut lines {
        let Some(m) = LINIA_ENV.captures(linia) else {
            continue;
        };
        if linia.trim_start().starts_with('#') {
            continue;
        }
        let nazwa = m.get(1).map_or("", |x| x.as_str()).to_owned();
        if let Some((_, wartosc)) = updates.iter().find(|(k, _)| *k == nazwa) {
            *linia = format!("{nazwa}={wartosc}");
            seen.insert(nazwa);
        }
    }
    for (k, v) in &updates {
        if !seen.contains(k) {
            lines.push(format!("{k}={v}"));
        }
    }
    if let Some(rodzic) = dst.parent() {
        fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
    }
    let tresc = format!("{}\n", lines.join("\n"));
    fs::write(dst, tresc.as_bytes()).map_err(|e| Blad::systemu(e, dst))?;
    tylko_dla_wlasciciela(dst)?;
    let mut nazwy: Vec<String> = updates.iter().map(|(k, _)| k.clone()).collect();
    nazwy.sort();
    Ok(vec![format!(
        "{}: ustawiono {} kluczy ({})",
        dst.display(),
        updates.len(),
        nazwy.join(", ")
    )])
}

// ------------------------------------------------------------------------------------------------ share_keys

fn is_shared(name: &str, blocked: &HashSet<String>) -> bool {
    if blocked.contains(name) {
        return false;
    }
    FALLBACK_SUFFIXES.iter().any(|s| name.ends_with(s))
}

fn parse_blok(text: &str) -> (Vec<String>, Vec<String>) {
    let mut outside = Vec::new();
    let mut inside = Vec::new();
    let mut w_bloku = false;
    for linia in splitlines(text) {
        if linia.trim() == BEGIN {
            w_bloku = true;
        } else if linia.trim() == END {
            w_bloku = false;
        } else if w_bloku {
            inside.push(linia);
        } else {
            outside.push(linia);
        }
    }
    (outside, inside)
}

fn assignments(lines: &[String]) -> Vec<(String, (String, String))> {
    let mut out: Vec<(String, (String, String))> = Vec::new();
    for line in lines {
        if line.trim_start().starts_with('#') {
            continue;
        }
        let Some(m) = LINIA_ENV.captures(line) else {
            continue;
        };
        let nazwa = m.get(1).map_or("", |x| x.as_str()).to_owned();
        let para = (
            system::py_strip(line).to_owned(),
            system::py_strip(m.get(2).map_or("", |x| x.as_str())).to_owned(),
        );
        if let Some((_, v)) = out.iter_mut().find(|(k, _)| *k == nazwa) {
            *v = para;
        } else {
            out.push((nazwa, para));
        }
    }
    out
}

fn digest(value: &str) -> String {
    sha256_hex(value.as_bytes()).chars().take(16).collect()
}

fn zamien(tmp: &Path, cel: &Path) -> Result<(), Blad> {
    for proba in 0..10 {
        match przenosne::zamien(tmp, cel) {
            Ok(()) => return Ok(()),
            Err(e) if WINDOWS && e.kind() == std::io::ErrorKind::PermissionDenied && proba < 9 => {
                thread::sleep(Duration::from_millis(100));
            }
            Err(e) => return Err(Blad::systemu2(e, tmp, cel)),
        }
    }
    Ok(())
}

fn sync_profile(
    env_path: &Path,
    shared: &[(String, (String, String))],
    last: &Map<String, Value>,
    nadpisz: &HashSet<String>,
) -> Result<Map<String, Value>, Blad> {
    let text = if env_path.exists() {
        przenosne::czytaj_tekst(env_path, Kodowanie::Utf8, 10)?
    } else {
        String::new()
    };
    let (mut outside, inside) = parse_blok(&text);
    outside.retain(|line| {
        let Some(m) = LINIA_ENV.captures(line) else {
            return true;
        };
        let nazwa = m.get(1).map_or("", |x| x.as_str());
        !(nadpisz.contains(nazwa) && shared.iter().any(|(k, _)| k == nazwa))
    });
    let mut own: HashSet<String> = assignments(&outside)
        .into_iter()
        .filter(|(_, (_, v))| !v.is_empty())
        .map(|(k, _)| k)
        .collect();
    for (name, (line, value)) in assignments(&inside) {
        if value.is_empty() || own.contains(&name) {
            continue;
        }
        let Some(stary) = last.get(&name).and_then(Value::as_str) else {
            continue;
        };
        if digest(&value) != stary {
            if let Some((_, (_, wspolna))) = shared.iter().find(|(k, _)| *k == name) {
                if *wspolna == value {
                    continue;
                }
            }
            outside.push(line);
            own.insert(name);
        }
    }
    let mut wspolne: Vec<(String, (String, String))> = shared.to_vec();
    wspolne.sort_by(|a, b| a.0.cmp(&b.0));
    let block: Vec<String> = wspolne
        .into_iter()
        .filter(|(name, _)| !own.contains(name))
        .map(|(_, (line, _))| line)
        .collect();
    while outside.last().is_some_and(|l| system::py_strip(l).is_empty()) {
        outside.pop();
    }
    let mut new = format!("{}\n", outside.join("\n"));
    if !block.is_empty() {
        new.push('\n');
        new.push_str(BEGIN);
        new.push('\n');
        new.push_str(&block.join("\n"));
        new.push('\n');
        new.push_str(END);
        new.push('\n');
    }
    if new != text {
        let nazwa = env_path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let tmp = env_path.with_file_name(format!("{nazwa}.jarvo-tmp"));
        fs::write(&tmp, new.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
        tylko_dla_wlasciciela(&tmp)?;
        zamien(&tmp, env_path)?;
    }
    let mut wynik = Map::new();
    for (name, (_, value)) in shared {
        if !own.contains(name) {
            wynik.insert(name.clone(), Value::String(digest(value)));
        }
    }
    Ok(wynik)
}

fn sync(home: &Path, nadpisz: &HashSet<String>) -> Result<usize, Blad> {
    let blocked: HashSet<String> = NEVER_SHARED.iter().map(|s| (*s).to_owned()).collect();
    let root_env = home.join(".env");
    let root_lines = if root_env.exists() {
        let text = przenosne::czytaj_tekst(&root_env, Kodowanie::Utf8, 10)?;
        parse_blok(&text).0
    } else {
        Vec::new()
    };
    let shared: Vec<(String, (String, String))> = assignments(&root_lines)
        .into_iter()
        .filter(|(k, (_, v))| !v.is_empty() && is_shared(k, &blocked))
        .collect();
    let state_path = home.join(STATE);
    let mut state: Map<String, Value> = match przenosne::czytaj_tekst(&state_path, Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    let profiles_dir = home.join("profiles");
    let mut profiles: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(czy) = fs::read_dir(&profiles_dir) {
        for wpis in czy.flatten() {
            let p = wpis.path();
            if p.is_dir() && p.join("config.yaml").exists() {
                profiles.push((wpis.file_name().to_string_lossy().into_owned(), p));
            }
        }
    }
    profiles.sort_by(|a, b| a.0.cmp(&b.0));
    let ile = profiles.len();
    for (name, prof) in profiles {
        let stare = match state.get(&name) {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let nowe = sync_profile(&prof.join(".env"), &shared, &stare, nadpisz)?;
        state.insert(name, Value::Object(nowe));
    }
    let tresc = dumps(&Value::Object(state), true, false, Some(1));
    fs::write(&state_path, tresc.as_bytes()).map_err(|e| Blad::systemu(e, &state_path))?;
    tylko_dla_wlasciciela(&state_path)?;
    Ok(ile)
}

/// `share_keys.py` (bez trybu `--watch`): wspólne klucze z głównego `.env` do profili; zwraca liczbę profili.
pub fn share_keys(home: &Path, nadpisz: &HashSet<String>) -> Result<usize, Blad> {
    sync(home, nadpisz)
}

/// Zapis `.env` instalatora: atomowo (0600 na POSIX) i uprawnienia tylko dla właściciela.
pub fn zapisz_env(plik: &Path, tekst: &str) -> Result<(), Blad> {
    przenosne::zapisz_atomowo(plik, tekst.as_bytes(), None, 20)?;
    match przenosne::chron(plik, Some(false)) {
        Ok(()) => Ok(()),
        Err(e) => Err(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "Nie mogę ograniczyć dostępu do {} do właściciela: {}",
                plik.display(),
                e
            ),
        )),
    }
}

/// Wstawia albo poprawia zmienną w pliku `.env`; `true` = zmieniono plik.
pub fn ustaw_w_env(plik: &Path, nazwa: &str, wartosc: &str) -> Result<bool, Blad> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8Sig, 10) {
        Ok(t) => t,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(e),
    };
    let linia = format!("{nazwa}={wartosc}");
    let wzor = Regex::new(&format!("(?m)^{}=.*$", regex::escape(nazwa))).expect("wzór env");
    let nowy = if wzor.is_match(&tekst) {
        wzor.replacen(&tekst, 1, |_: &regex::Captures<'_>| linia.clone())
            .into_owned()
    } else {
        let mut t = tekst.clone();
        if !t.is_empty() && !t.ends_with('\n') {
            t.push('\n');
        }
        t.push_str(&linia);
        t.push('\n');
        t
    };
    if nowy == tekst {
        return Ok(false);
    }
    zapisz_env(plik, &nowy)?;
    Ok(true)
}

/// Zmienne o nazwach sekretów (`SEKRET` z instalatora).
pub fn nazwa_sekretu(nazwa: &str) -> bool {
    let gora = nazwa.to_uppercase();
    ["TOKEN", "KEY", "SECRET", "PASS", "HASLO", "KLUCZ", "AUTH", "COOKIE"]
        .iter()
        .any(|s| gora.contains(s))
}
