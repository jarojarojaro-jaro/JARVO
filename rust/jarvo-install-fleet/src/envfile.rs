//! Pliki `.env`: odczyt z maskowaniem, scalanie z sekretów, wspólne klucze floty i ochrona uprawnień.

use jarvo_fundament::wspolne::{FALLBACK_SUFFIXES, NEVER_SHARED};
use std::collections::HashSet;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;
use jarvo_logika_instalacji::local_ai;

static LINIA_ENV: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\s*(?:export\s+)?([A-Za-z_][A-Za-z0-9_]*)\s*=(.*)$").expect("LINIA_ENV"));

pub(crate) const BEGIN: &str =
    "# >>> Jarvo: klucze wspólne z głównego .env (zarządzane automatycznie, nie edytuj tego bloku)";
pub(crate) const END: &str = "# <<< Jarvo: klucze wspólne";
pub(crate) const STATE: &str = ".jarvo-shared-keys.json";
/// Wpis w `STATE` obok profili: nazwy, których Hermes nie pozwala dać agentom.
const ZABLOKOWANE: &str = ".zablokowane";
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
pub(crate) fn czytaj_env(plik: &Path) -> Vec<(String, String)> {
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

/// Zapisany klucz serwera Local AI dla `adres` (`<dane>/.env`); pusty, gdy klucz jest dla innego serwera albo go nie ma.
pub fn klucz_local_ai(ustawienie: &Value, dane: &Path, adres: &str) -> String {
    if !local_ai::klucz_dla_adresu(ustawienie, adres) {
        return String::new();
    }
    czytaj_env(&dane.join(".env"))
        .into_iter()
        .find(|(nazwa, _)| nazwa == local_ai::KLUCZ_ENV)
        .map(|(_, klucz)| klucz)
        .unwrap_or_default()
}

/// `jarvo skrypt merge_env`: scalenie sekretów z pliku źródłowego do docelowego `.env`; zwraca linie wyjścia pomocnika.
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
        if !tylko.is_empty() && !tylko.contains(&k) {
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
    zapisz_env(dst, &format!("{}\n", lines.join("\n")))?;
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

/// Nazwy kluczy z rejestru Hermesa. Zna je panel, bo tylko on pyta Hermesa; blokady zostają w `STATE`, więc instalator
/// i strażnik też ich słuchają.
#[derive(Debug, Default)]
pub struct RejestrKluczy {
    pub wspolne: HashSet<String>,
    pub zablokowane: HashSet<String>,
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
            if let Some((_, (_, wspolna))) = shared.iter().find(|(k, _)| *k == name)
                && *wspolna == value
            {
                continue;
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
        zapisz_env(env_path, &new)?;
    }
    let mut wynik = Map::new();
    for (name, (_, value)) in shared {
        if !own.contains(name) {
            wynik.insert(name.clone(), Value::String(digest(value)));
        }
    }
    Ok(wynik)
}

/// Wspólne klucze z głównego `.env` do profili; zwraca liczbę profili.
pub fn share_keys_z_rejestrem(home: &Path, nadpisz: &HashSet<String>, rejestr: &RejestrKluczy) -> Result<usize, Blad> {
    let root_env = home.join(".env");
    let root_lines = if root_env.exists() {
        let text = przenosne::czytaj_tekst(&root_env, Kodowanie::Utf8, 10)?;
        parse_blok(&text).0
    } else {
        Vec::new()
    };
    let state_path = home.join(STATE);
    let mut state: Map<String, Value> = match przenosne::czytaj_tekst(&state_path, Kodowanie::Utf8, 10) {
        Ok(t) => match serde_json::from_str::<Value>(&t) {
            Ok(Value::Object(m)) => m,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    if !rejestr.zablokowane.is_empty() {
        let mut nazwy: Vec<&str> = rejestr.zablokowane.iter().map(String::as_str).collect();
        nazwy.sort_unstable();
        state.insert(ZABLOKOWANE.to_owned(), Value::from(nazwy));
    }
    let zablokowany = |k: &str| {
        let nazwy = state.get(ZABLOKOWANE).and_then(Value::as_array);
        nazwy.is_some_and(|l| l.iter().any(|n| n.as_str() == Some(k)))
    };
    // klucz raz podzielony zostaje: nazwy z rejestru Hermesa zna tylko panel, a dzieli też instalator i strażnik
    let dotad = |k: &str| state.values().any(|profil| profil.get(k).is_some());
    let shared: Vec<(String, (String, String))> = assignments(&root_lines)
        .into_iter()
        .filter(|(k, (_, v))| {
            !v.is_empty()
                && !NEVER_SHARED.contains(&k.as_str())
                && !zablokowany(k)
                && (FALLBACK_SUFFIXES.iter().any(|s| k.ends_with(s)) || rejestr.wspolne.contains(k) || dotad(k))
        })
        .collect();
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
    zapisz_env(&state_path, &dumps(&Value::Object(state), true, false, Some(1)))?;
    Ok(ile)
}

/// `jarvo skrypt share_keys` (bez trybu `--watch`): wspólne klucze z głównego `.env` do profili; zwraca liczbę profili.
pub fn share_keys(home: &Path, nadpisz: &HashSet<String>) -> Result<usize, Blad> {
    share_keys_z_rejestrem(home, nadpisz, &RejestrKluczy::default())
}

/// Zapis kluczy: przez plik tymczasowy tylko dla właściciela, więc treści ani przez chwilę nie czyta nikt inny.
pub(crate) fn zapisz_env(plik: &Path, tekst: &str) -> Result<(), Blad> {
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
pub(crate) fn nazwa_sekretu(nazwa: &str) -> bool {
    let gora = nazwa.to_uppercase();
    ["TOKEN", "KEY", "SECRET", "PASS", "HASLO", "KLUCZ", "AUTH", "COOKIE"]
        .iter()
        .any(|s| gora.contains(s))
}

#[cfg(test)]
mod testy {
    use super::*;

    /// Dom z głównym `.env` i jednym agentem.
    fn dom(glowny: &str) -> (tempfile::TempDir, PathBuf) {
        let dom = tempfile::tempdir().unwrap();
        let profil = dom.path().join("profiles/jarvo");
        fs::create_dir_all(&profil).unwrap();
        fs::write(profil.join("config.yaml"), "").unwrap();
        fs::write(dom.path().join(".env"), glowny).unwrap();
        (dom, profil.join(".env"))
    }

    fn wspolne(plik: &Path) -> Vec<String> {
        parse_blok(&fs::read_to_string(plik).unwrap()).1
    }

    /// Nazwy spoza końcówek zna tylko rejestr Hermesa, a ten przebieg go nie pyta.
    #[test]
    fn klucz_raz_podzielony_zostaje_dopoki_stoi_w_glownym_env() {
        let (dom, env) = dom("OPENAI_API_KEY=a\nFOO_TOKEN=b\nPRYWATNE=c\n");
        fs::write(&env, format!("{BEGIN}\nFOO_TOKEN=b\n{END}\n")).unwrap();
        fs::write(
            dom.path().join(STATE),
            serde_json::json!({"jarvo": {"FOO_TOKEN": digest("b")}}).to_string(),
        )
        .unwrap();
        for _ in 0..2 {
            share_keys(dom.path(), &HashSet::new()).unwrap();
            assert_eq!(wspolne(&env), ["FOO_TOKEN=b", "OPENAI_API_KEY=a"]);
        }
        fs::write(dom.path().join(".env"), "OPENAI_API_KEY=a\n").unwrap();
        share_keys(dom.path(), &HashSet::new()).unwrap();
        assert_eq!(wspolne(&env), ["OPENAI_API_KEY=a"]);
    }

    #[test]
    fn klucz_z_rejestru_hermesa_trafia_do_agentow_i_zostaje() {
        let (dom, env) = dom("API_SERVER_KEY=a\nCZAT_API_KEY=b\nFOO_TOKEN=c\n");
        let nazwa = |n: &str| HashSet::from([n.to_owned()]);
        let rejestr = RejestrKluczy {
            wspolne: nazwa("FOO_TOKEN"),
            zablokowane: nazwa("CZAT_API_KEY"),
        };
        share_keys_z_rejestrem(dom.path(), &HashSet::new(), &rejestr).unwrap();
        assert_eq!(wspolne(&env), ["FOO_TOKEN=c"]);
        share_keys(dom.path(), &HashSet::new()).unwrap();
        assert!(wspolne(&env).contains(&"FOO_TOKEN=c".to_owned()));
    }

    /// Listę blokad zna tylko panel, bo pyta o nią Hermesa. Instalator i strażnik mają jej potem słuchać.
    #[test]
    fn klucz_zablokowany_przez_hermesa_nie_wraca_do_agentow() {
        let (dom, env) = dom("CZAT_API_KEY=b\nOPENAI_API_KEY=a\n");
        let zablokowane = |n: &str| RejestrKluczy {
            wspolne: HashSet::new(),
            zablokowane: HashSet::from([n.to_owned()]),
        };
        share_keys_z_rejestrem(dom.path(), &HashSet::new(), &zablokowane("CZAT_API_KEY")).unwrap();
        assert_eq!(wspolne(&env), ["OPENAI_API_KEY=a"]);
        // nowy klucz w głównym `.env`: strażnik rozdaje go, a zablokowanego dalej nie
        fs::write(
            dom.path().join(".env"),
            "CZAT_API_KEY=b\nOPENAI_API_KEY=a\nXAI_API_KEY=c\n",
        )
        .unwrap();
        for _ in 0..2 {
            share_keys(dom.path(), &HashSet::new()).unwrap();
            assert_eq!(wspolne(&env), ["OPENAI_API_KEY=a", "XAI_API_KEY=c"]);
        }
        // Hermes zmienił listę: obowiązuje nowa
        share_keys_z_rejestrem(dom.path(), &HashSet::new(), &zablokowane("XAI_API_KEY")).unwrap();
        share_keys(dom.path(), &HashSet::new()).unwrap();
        assert_eq!(wspolne(&env), ["CZAT_API_KEY=b", "OPENAI_API_KEY=a"]);
    }

    /// Kto otworzył plik, zanim stał się prywatny, czyta z uchwytu wszystko, co potem do tego pliku wpadnie.
    #[cfg(unix)]
    fn otwarty_dla_wszystkich(plik: &Path) -> fs::File {
        use std::os::unix::fs::PermissionsExt;
        fs::write(plik, "").unwrap();
        fs::set_permissions(plik, fs::Permissions::from_mode(0o644)).unwrap();
        fs::File::open(plik).unwrap()
    }

    #[cfg(unix)]
    fn podejrzane(mut uchwyt: fs::File) -> String {
        let mut tekst = String::new();
        std::io::Read::read_to_string(&mut uchwyt, &mut tekst).unwrap();
        tekst
    }

    #[cfg(unix)]
    fn tryb(plik: &Path) -> u32 {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(plik).unwrap().permissions().mode() & 0o777
    }

    #[cfg(unix)]
    #[test]
    fn rozdanie_kluczy_nie_przechodzi_przez_plik_czytelny_dla_innych() {
        let (dom, env) = dom("OPENAI_API_KEY=sekret\n");
        let stan = dom.path().join(STATE);
        let tymczasowy = otwarty_dla_wszystkich(&env.with_file_name(".env.jarvo-tmp"));
        let skroty = otwarty_dla_wszystkich(&stan);
        share_keys(dom.path(), &HashSet::new()).unwrap();
        assert_eq!(wspolne(&env), ["OPENAI_API_KEY=sekret"]);
        assert_eq!((tryb(&env), tryb(&stan)), (0o600, 0o600));
        assert_eq!(
            (podejrzane(tymczasowy), podejrzane(skroty)),
            (String::new(), String::new())
        );
    }

    #[cfg(unix)]
    #[test]
    fn scalenie_kluczy_nie_przechodzi_przez_plik_czytelny_dla_innych() {
        let (dom, env) = dom("OPENAI_API_KEY=sekret\n");
        let uchwyt = otwarty_dla_wszystkich(&env);
        merge_env(&dom.path().join(".env"), &env, &[]).unwrap();
        assert_eq!(fs::read_to_string(&env).unwrap(), "OPENAI_API_KEY=sekret\n");
        assert_eq!(tryb(&env), 0o600);
        assert_eq!(podejrzane(uchwyt), "");
    }
}
