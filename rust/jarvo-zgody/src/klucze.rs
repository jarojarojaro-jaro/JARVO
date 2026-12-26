//! Strażnik kluczy wtyczki jarvo-zgody: lista miejsc poufnych i maskowanie wyników narzędzi.
//!
//! Port `zgody/plugin/klucze.py` (commit c69cbc2b) bez rejestracji w Hermesie. Decyzje, kolejność
//! i teksty są te same co w Pythonie; redakcję Hermesa wołamy przez `crate::kontekst::redaguj`.

pub(crate) use crate::powloka::{MACOS, WINDOWS};
pub use jarvo_fundament::wspolne::WZORY_SEKRETOW;
use std::cmp::Reverse;
use std::collections::hash_map::Entry;
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fmt::{self, Write as _};
use std::hash::{Hash, Hasher};
use std::io::Read;
use std::panic::{self, AssertUnwindSafe};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Instant, UNIX_EPOCH};

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::json::repr_float;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as linie_py;

// ------------------------------------------------------------------------------------------------ miejsca poufne

/// Katalogi w domu (każdego z domów: właściciela i HOME terminala), poufne w całości.
pub(crate) const KATALOGI_DOMU: &[(&str, &str)] = &[
    (".ssh", "~/.ssh"),
    (".config/gh", "~/.config/gh"),
    (".secrets", "~/.secrets"),
    ("deploy3", "~/deploy3"),
    (".vnc", "~/.vnc"),
    (".agy-konta", "~/.agy-konta"),
    (".local/share/keyrings", "~/.local/share/keyrings"),
    (".gnupg", "~/.gnupg"),
];

/// Sejf konfiguracji Jarva względem korzenia danych.
pub(crate) const SEJF: (&str, &str) = ("jarvo", "konfig");

/// Katalogi, których nie przeglądamy, szukając plików poufnych w drzewie.
pub(crate) const POMIJANE: &[&str] = &[
    "node_modules",
    ".git",
    "__pycache__",
    ".venv",
    "venv",
    ".mypy_cache",
    ".pytest_cache",
    ".ruff_cache",
    ".svelte-kit",
    ".next",
    ".nuxt",
    ".turbo",
    "dist",
    "build",
    "target",
    ".tox",
    "site-packages",
];

pub(crate) const SKAN_KATALOGOW: usize = 1500;
pub(crate) const SKAN_GLEBOKOSC: usize = 8;
pub(crate) const SKAN_TTL_S: f64 = 20.0;

/// Nazwy typowe dla katalogów poufnych: zawężenie odczytu hurtowego.
pub(crate) const NAZWY_W_KATALOGACH: &[&str] = &[
    "id_ed25519",
    "id_rsa",
    "hosts.yml",
    "x",
    "a.env",
    "jarvo.env",
    "github-token",
    "passwd",
    "login.keyring",
    "konto.json",
    "body_token",
    "klucz.key",
    "x.txt",
    "x.json",
    "sekret",
];

// ------------------------------------------------------------------------------------------------ wartości z sejfu

pub(crate) const ZNACZNIK: &str = "[klucz ukryty: {}]";
pub(crate) const UKRYTE: &str = "[klucz ukryty]";
pub(crate) const MIN_DLUGOSC: usize = 12;
pub(crate) const MAKS_PLIK: usize = 256 * 1024;
pub(crate) const MAKS_PLIKOW: usize = 400;
pub(crate) const MAKS_WARTOSCI: usize = 3000;

pub(crate) const BANALNE: &[&str] = &[
    "true",
    "false",
    "none",
    "null",
    "yes",
    "no",
    "on",
    "off",
    "production",
    "development",
    "localhost",
    "undefined",
    "changeme",
    "password",
    "example",
    "default",
];

pub(crate) const CZLONY_KLUCZA: &[&str] = &[
    "key",
    "apikey",
    "token",
    "secret",
    "sekret",
    "klucz",
    "password",
    "passwd",
    "pass",
    "pwd",
    "haslo",
    "hasło",
    "cred",
    "creds",
    "credentials",
    "auth",
    "cookie",
    "cookies",
    "session",
    "sid",
    "bearer",
    "refresh",
    "access",
    "private",
    "priv",
    "signature",
    "pin",
    "otp",
    "seed",
    "mnemonic",
    "phrase",
    "jwt",
    "cert",
    "code",
    "codes",
    "kod",
    "kody",
    "recovery",
    "webhook",
    "dsn",
    "pat",
];

pub(crate) const BRAMKI: &[&[&str]] = &[
    &["PRIVATE KEY-----"],
    &["sk-"],
    &["sk-"],
    &["ghp_", "gho_", "ghu_", "ghs_", "ghr_"],
    &["github_pat_"],
    &["glpat-"],
    &["AKIA"],
    &["ASIA"],
    &["xox"],
    &["AIza"],
    &["hf_"],
    &["npm_"],
    &["_live_"],
    &["eyJ"],
    &[":AA"],
    &["apikey_"],
];

pub(crate) const HERMES_DO: usize = 64 * 1024;

// ------------------------------------------------------------------------------------------------ wzorce

static JAWNE_W_SSH_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:config|known_hosts(?:\.[\p{L}\p{N}_.-]+)?|[^/\\]+\.pub)(?:\n)?\z").expect("JAWNE_W_SSH")
});

static NAZWY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^(?:\.env|\.env\.[\p{L}\p{N}_.-]+|\.envrc|[\p{L}\p{N}_.@+-]+\.env|auth\.json|[\p{L}\p{N}_.@+-]+\.token|[\p{L}\p{N}_.@+-]+-token|body_token|adbkey(?:\.pub)?|[\p{L}\p{N}_.@+ -]+\.(?:pem|key|jks|keystore|p12|pfx|sekret|klucz)|(?:[\p{L}\p{N}_.-]*[._-])?credentials(?:\.(?:json|db|toml|ya?ml|xml|ini|txt))?|\.netrc|_netrc|\.git-credentials|\.pypirc|id_(?:rsa|ed25519|ecdsa|dsa)(?:_[\p{L}\p{N}_-]+)?|state\.db(?:-wal|-shm|-journal)?|Cookies(?:-journal)?|Login Data(?: For Account)?(?:-journal)?|Web Data(?:-journal)?|Local State)(?:\n)?\z",
    )
    .expect("NAZWY")
});

static SZABLONY_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|[._-])(?:example|sample|template|dist|defaults?|schema)(?:\.env)?(?:\n)?\z")
        .expect("SZABLONY")
});

static JAWNE_W_SEJFIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)^[^/\\]+\.(?:json|ya?ml|md|txt|lock)(?:\n)?\z").expect("JAWNE_W_SEJFIE"));

static SLOWA_KLUCZA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:token|secret|sekret|klucz|key|hasl|hasł|passw|cred|auth|cookie)").expect("SLOWA_KLUCZA")
});

static PRZYPISANIE_ENV_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\s\x1c-\x1f]*(?:export[\s\x1c-\x1f]+)?([A-Za-z_][A-Za-z0-9_.-]*)[\s\x1c-\x1f]*[=:][\s\x1c-\x1f]*(.*?)[\s\x1c-\x1f]*(?:\n)?\z")
        .expect("PRZYPISANIE_ENV")
});

static ZMIENNA_SEKRETU_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:^|_)(?:API_?KEY|TOKEN|SECRET|PASSWORD|PASSWD|PASS|PWD|CREDENTIALS?|AUTH|COOKIE|PRIVATE_KEY|WEBHOOK(?:_URL)?|DSN)(?:_|(?:\n)?\z)")
        .expect("ZMIENNA_SEKRETU")
});

static MODEL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9._-]*/[a-z0-9._:/-]+\z").expect("MODEL"));

static URL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://").expect("URL"));

static URL_HASLO_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^[a-z][a-z0-9+.-]*://[^/\s\x1c-\x1f:@]+:([^@/\s\x1c-\x1f]+)@").expect("URL_HASLO")
});

static BINARNE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:\.(?:pem|key|jks|keystore|p12|pfx|db|db-wal|db-shm|keyring|gpg|kdbx|sqlite3?)(?:\n)?\z|^(?:Cookies|Login Data|Web Data|Local State|state\.db))")
        .expect("BINARNE")
});

static JAWNA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[\p{L}\p{N}_.+-]+@[\p{L}\p{N}_-]+(?:\.[\p{L}\p{N}_-]+)+|\p{Nd}{1,3}(?:\.\p{Nd}{1,3}){3}(?::\p{Nd}+)?|[a-z0-9-]{1,40}(?:\.[a-z0-9-]{1,40})*\.[a-z]{2,10}(?::\p{Nd}+)?|\p{Nd}{4}-\p{Nd}{2}-\p{Nd}{2}(?:[T ][\p{Nd}:.+Z-]*)?)(?:\n)?\z")
        .expect("JAWNA")
});

static ND_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\p{Nd}").expect("Nd"));

static BEZ_KOMENTARZA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[\s\x1c-\x1f]+#.*\z").expect("komentarz"));

static PROC_ENVIRON_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^/proc/(?:\p{Nd}+|self|thread-self)/(?:task/\p{Nd}+/)?environ(?:\n)?\z").expect("PROC_ENVIRON")
});

static BIEG_B64_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[A-Za-z0-9+/_-]{16,}").expect("BIEG_B64"));

static HASLO_W_ADRESIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(://[^:/\s\x1c-\x1f@"]+:)[^@/\s\x1c-\x1f"]+(@)"#).expect("HASLO_W_ADRESIE"));

static PEM_JSON_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r#"-----BEGIN [A-Z ]*PRIVATE KEY-----(?:[^"\\]|\\.)*?(?:-----END [A-Z ]*PRIVATE KEY-----|(?="))"#)
        .expect("PEM_JSON")
});

static BEARER_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?i)(?<![\p{L}\p{N}_])(bearer|basic)([\s\x1c-\x1f]+)(?=[A-Za-z0-9._~+/-]*\p{Nd})[A-Za-z0-9._~+/-]{8,}=*",
    )
    .expect("BEARER")
});

static NETRC_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"(?<![\p{L}\p{N}_])(?:password|passwd)[\s\x1c-\x1f]+([^\s\x1c-\x1f]+)").expect("NETRC")
});

static PY_WORD_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").expect("słowo Pythona"));

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

fn slowo_py(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    let mut bufor = [0u8; 4];
    PY_WORD_RE.is_match(c.encode_utf8(&mut bufor))
}

// ------------------------------------------------------------------------------------------------ ścieżki

/// `_k`: postać do porównań bez końcowego ukośnika, bez wielkości liter na Windows i macOS.
pub(crate) fn k(p: &str) -> String {
    let mut s = p.to_owned();
    if WINDOWS {
        s = system::normcase(OsStr::new(s.as_str())).to_string_lossy().into_owned();
    } else if MACOS {
        s = jarvo_logika_instalacji::zmiany_hosta::casefold(&s);
    }
    while s.chars().count() > 1 {
        let ostatni = s.chars().last().unwrap_or('\0');
        if ostatni != '\\' && ostatni != '/' {
            break;
        }
        let rodzic = system::dirname(OsStr::new(s.as_str()));
        if rodzic.as_os_str() == OsStr::new(s.as_str()) {
            break;
        }
        s.truncate(s.len() - ostatni.len_utf8());
    }
    s
}

pub(crate) fn wewnatrz(k: &str, korzen: &str) -> bool {
    if k == korzen {
        return true;
    }
    if korzen.is_empty() {
        return false;
    }
    let ostatni = korzen.chars().last().unwrap_or('\0');
    if ostatni == '\\' || ostatni == '/' {
        k.starts_with(korzen)
    } else {
        let mut pref = String::with_capacity(korzen.len() + 1);
        pref.push_str(korzen);
        pref.push(if WINDOWS { '\\' } else { '/' });
        k.starts_with(&pref)
    }
}

pub(crate) fn nazwa_poufna(nazwa: &str) -> bool {
    NAZWY_RE.is_match(nazwa) && !SZABLONY_RE.is_match(nazwa)
}

pub(crate) fn realna(p: &str) -> Option<String> {
    if p.is_empty() || p.contains('\0') {
        return None;
    }
    let rozwin = system::rozwin_dom_os(OsStr::new(p));
    match system::realpath(&rozwin) {
        Ok(sciezka) => Some(sciezka.to_string_lossy().into_owned()),
        Err(_) => None,
    }
}

#[cfg(unix)]
fn dom_z_bazy() -> Option<String> {
    // SAFETY: passwd to struktura C z liczb i wskaźników; zera to jej poprawna wartość przed wypełnieniem.
    let mut wpis: libc::passwd = unsafe { std::mem::zeroed() };
    let mut wynik: *mut libc::passwd = std::ptr::null_mut();
    let mut bufor: Vec<libc::c_char> = vec![0; 16384];
    // SAFETY: getpwuid_r dostaje wskaźniki na poprawną strukturę, bufor o podanej długości i miejsce na wynik.
    let kod = unsafe { libc::getpwuid_r(libc::getuid(), &mut wpis, bufor.as_mut_ptr(), bufor.len(), &mut wynik) };
    if kod != 0 || wynik.is_null() || wpis.pw_dir.is_null() {
        return None;
    }
    // SAFETY: pw_dir wskazuje napis zakończony zerem w buforze, który jeszcze żyje.
    let bajty = unsafe { std::ffi::CStr::from_ptr(wpis.pw_dir) }.to_bytes();
    Some(String::from_utf8_lossy(bajty).into_owned())
}

#[cfg(not(unix))]
fn dom_z_bazy() -> Option<String> {
    None
}

/// Domy właściciela procesu (pwd, ~, $HOME, %USERPROFILE%) po realpath.
pub(crate) fn domy() -> Vec<String> {
    let mut kandydaci: Vec<String> = vec![
        system::rozwin_dom_os(OsStr::new("~")).to_string_lossy().into_owned(),
        std::env::var_os("HOME")
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default(),
        std::env::var_os("USERPROFILE")
            .map(|v| v.to_string_lossy().into_owned())
            .unwrap_or_default(),
    ];
    if let Some(d) = dom_z_bazy() {
        kandydaci.push(d);
    }
    let mut wynik: Vec<String> = Vec::new();
    for d in kandydaci {
        if d.is_empty() {
            continue;
        }
        if let Some(r) = realna(&d)
            && !wynik.contains(&r)
        {
            wynik.push(r);
        }
    }
    wynik
}

/// Korzeń danych Hermesa/Jarva (HERMES_HOME bez `profiles/<profil>`).
pub(crate) fn korzen_danych() -> Option<String> {
    let env_home = std::env::var_os("HERMES_HOME")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut home = system::py_strip(&env_home).to_owned();
    if home.is_empty() {
        let h = crate::kontekst::hermes_home();
        if h.as_os_str().is_empty() {
            return None;
        }
        home = h.to_string_lossy().into_owned();
    }
    if home.contains('\0') {
        return None;
    }
    let p = system::realpath(OsStr::new(home.as_str())).ok()?;
    let p_str = p.to_string_lossy().into_owned();
    let rodzic = system::dirname(OsStr::new(p_str.as_str()));
    let nazwa = system::basename(rodzic.as_os_str());
    if nazwa.to_string_lossy().to_lowercase() == "profiles" {
        let wyzej = system::dirname(rodzic.as_os_str());
        return Some(wyzej.to_string_lossy().into_owned());
    }
    Some(p_str)
}

/// Katalogi sejfu konfiguracji: <dane>/jarvo/konfig i <JARVO_DIR>/konfig.
pub(crate) fn sejfy(korzen: Option<&str>) -> Vec<String> {
    let pierwsza: Option<String> = match korzen {
        Some(x) if !x.is_empty() => Some(x.to_owned()),
        _ => korzen_danych(),
    };
    let mut wynik: Vec<String> = Vec::new();
    for baza in [pierwsza, None] {
        let p: Option<PathBuf> = match baza {
            Some(b) => {
                if b.is_empty() {
                    None
                } else {
                    let p1 = system::join(OsStr::new(b.as_str()), OsStr::new(SEJF.0));
                    Some(system::join(p1.as_os_str(), OsStr::new(SEJF.1)))
                }
            }
            None => {
                let jarvo_dir = std::env::var_os("JARVO_DIR")
                    .map(|v| v.to_string_lossy().into_owned())
                    .unwrap_or_default();
                if jarvo_dir.is_empty() {
                    None
                } else {
                    Some(system::join(OsStr::new(jarvo_dir.as_str()), OsStr::new(SEJF.1)))
                }
            }
        };
        if let Some(p) = p {
            let p_str = p.to_string_lossy().into_owned();
            if let Some(r) = realna(&p_str)
                && !wynik.contains(&r)
            {
                wynik.push(r);
            }
        }
    }
    wynik
}

// ------------------------------------------------------------------------------------------------ Miejsca

pub(crate) type KluczSkanu = (String, bool, Vec<String>, Vec<String>, Vec<String>);

#[derive(Debug, Default)]
pub struct Miejsca {
    pub katalogi: Vec<(String, String)>,
    pub sejfy: Vec<String>,
    pub pamiec: Mutex<HashMap<KluczSkanu, (f64, Option<String>)>>,
}

impl Clone for Miejsca {
    fn clone(&self) -> Self {
        let pamiec = zablokuj(&self.pamiec).clone();
        Self {
            katalogi: self.katalogi.clone(),
            sejfy: self.sejfy.clone(),
            pamiec: Mutex::new(pamiec),
        }
    }
}

static MONO_POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);

fn monotonic() -> f64 {
    MONO_POCZATEK.elapsed().as_secs_f64()
}

impl Miejsca {
    /// Miejsca poufne dla danych domów i sejfów: `poufna(ścieżka)` i `zawiera(katalog)`.
    pub fn new(domy: Vec<String>, sejfy: Vec<String>) -> Self {
        let mut miejsca = Miejsca::default();
        let mut widziane_d: HashSet<String> = HashSet::new();
        for d in domy {
            if d.is_empty() {
                continue;
            }
            if !widziane_d.insert(d.clone()) {
                continue;
            }
            for &(rel, opis) in KATALOGI_DOMU {
                let mut p = PathBuf::from(d.as_str());
                for czesc in rel.split('/') {
                    p = system::join(p.as_os_str(), OsStr::new(czesc));
                }
                let surowa_sciezka = p.to_string_lossy().into_owned();
                if let Some(r) = realna(&surowa_sciezka) {
                    let kr = k(&r);
                    if !miejsca.katalogi.iter().any(|(kk, oo)| kk == &kr && oo.as_str() == opis) {
                        miejsca.katalogi.push((kr, opis.to_owned()));
                    }
                }
                let surowa = k(&surowa_sciezka);
                if !miejsca
                    .katalogi
                    .iter()
                    .any(|(kk, oo)| kk == &surowa && oo.as_str() == opis)
                {
                    miejsca.katalogi.push((surowa, opis.to_owned()));
                }
            }
        }
        let mut widziane_s: HashSet<String> = HashSet::new();
        for s in sejfy {
            if s.is_empty() {
                continue;
            }
            if widziane_s.insert(s.clone()) {
                miejsca.sejfy.push(k(&s));
            }
        }
        miejsca
    }

    /// Opis miejsca poufnego (np. „~/.ssh”, „plik .env”) albo None.
    pub fn poufna(&self, sciezka: &str) -> Option<String> {
        if sciezka.is_empty() {
            return None;
        }
        let kk = k(sciezka);
        for (kat, opis) in &self.katalogi {
            if wewnatrz(&kk, kat) {
                let rel = kk[kat.len()..].trim_start_matches(['\\', '/']);
                if opis.as_str() == "~/.ssh" && !rel.is_empty() {
                    let rel_ukos = rel.replace('\\', "/");
                    let ostatni = rel_ukos.rsplit('/').next().unwrap_or("");
                    if JAWNE_W_SSH_RE.is_match(ostatni) && (!rel_ukos.contains('/') || rel.ends_with(".pub")) {
                        return None;
                    }
                }
                return Some(opis.clone());
            }
        }
        for s in &self.sejfy {
            if wewnatrz(&kk, s) {
                let rel = kk[s.len()..].trim_start_matches(['\\', '/']);
                if rel.is_empty() {
                    return Some("sejf konfig/".to_owned());
                }
                if rel.contains('/')
                    || rel.contains('\\')
                    || !JAWNE_W_SEJFIE_RE.is_match(rel)
                    || SLOWA_KLUCZA_RE.is_match(rel)
                {
                    return Some("sejf konfig/".to_owned());
                }
                return None;
            }
        }
        if PROC_ENVIRON_RE.is_match(&kk) {
            return Some("otoczenie procesu (/proc/…/environ)".to_owned());
        }
        let bez_konca = kk.trim_end_matches(['\\', '/']);
        let mut nazwa = system::basename(OsStr::new(bez_konca)).to_string_lossy().into_owned();
        if nazwa.is_empty() {
            nazwa = kk.clone();
        }
        let bez_konca_oryg = sciezka.trim_end_matches(['\\', '/']);
        let nazwa_oryg = system::basename(OsStr::new(bez_konca_oryg))
            .to_string_lossy()
            .into_owned();
        if nazwa_poufna(&nazwa_oryg) || ((WINDOWS || MACOS) && nazwa_poufna(&nazwa)) {
            return Some(format!("plik {nazwa_oryg}"));
        }
        None
    }

    /// Cel zapisu w miejscu poufnym (sejf, ~/.ssh, ~/.secrets): kopia klucza tam nie wynosi go na zewnątrz.
    pub(crate) fn w_sejfie(&self, sciezka: &str) -> bool {
        if sciezka.is_empty() {
            return false;
        }
        let kk = k(sciezka);
        self.sejfy.iter().any(|s| wewnatrz(&kk, s))
            || self.katalogi.iter().any(|(kat, _)| wewnatrz(&kk, kat))
            || self.poufna(sciezka).is_some()
    }

    /// Opis miejsca poufnego w drzewie `katalog` (odczyt hurtowy) albo None.
    pub(crate) fn zawiera(
        &self,
        katalog: &str,
        ukryte: bool,
        wyklucz: &[String],
        wyklucz_kat: &[String],
        tylko: &[String],
    ) -> Option<String> {
        if katalog.is_empty() {
            return None;
        }
        let wyklucz_n = ostatni(wyklucz);
        let wyklucz_kat_n = ostatni(wyklucz_kat);
        let tylko_n = ostatni(tylko);
        let wyklucz_m: Vec<Fnmatch> = wyklucz_n.iter().map(|w| Fnmatch::new(w.as_str())).collect();
        let wyklucz_kat_m: Vec<Fnmatch> = wyklucz_kat_n.iter().map(|w| Fnmatch::new(w.as_str())).collect();
        let tylko_m: Vec<Fnmatch> = tylko_n.iter().map(|w| Fnmatch::new(w.as_str())).collect();
        let pominiety = |nazwa: &str, plik: bool| -> bool {
            if !ukryte && nazwa.starts_with('.') {
                return true;
            }
            let lista = if plik { &wyklucz_m } else { &wyklucz_kat_m };
            if lista.iter().any(|m| m.pasuje(nazwa)) {
                return true;
            }
            plik && !tylko_m.is_empty() && !tylko_m.iter().any(|m| m.pasuje(nazwa))
        };

        if let Some(sam) = self.poufna(katalog) {
            return Some(sam);
        }
        let kk = k(katalog);
        for (kat, opis) in self.znane() {
            if kat != kk && wewnatrz(&kat, &kk) {
                let rel = &kat[kk.len()..];
                let skl: Vec<&str> = rel.split(['\\', '/']).filter(|c| !c.is_empty()).collect();
                if skl.iter().any(|c| pominiety(c, false) || POMIJANE.contains(c)) {
                    continue;
                }
                if Path::new(kat.as_str()).is_dir()
                    && (tylko_m.is_empty() || tylko_m.iter().any(|m| NAZWY_W_KATALOGACH.iter().any(|n| m.pasuje(n))))
                {
                    return Some(opis);
                }
            }
        }
        let klucz: KluczSkanu = (kk, ukryte, wyklucz_n, wyklucz_kat_n, tylko_n);
        let teraz = monotonic();
        {
            let pamiec = zablokuj(&self.pamiec);
            if let Some(wynik) = pamiec
                .get(&klucz)
                .and_then(|(t, w)| (teraz - *t < SKAN_TTL_S).then_some(w))
            {
                return wynik.clone();
            }
        }
        let wynik = self.skanuj(katalog, &pominiety);
        zablokuj(&self.pamiec).insert(klucz, (teraz, wynik.clone()));
        wynik
    }

    /// Katalogi poufne w całości: katalogi domu i sejfy.
    pub(crate) fn znane(&self) -> Vec<(String, String)> {
        let mut wynik = self.katalogi.clone();
        for s in &self.sejfy {
            wynik.push((s.clone(), "sejf konfig/".to_owned()));
        }
        wynik
    }

    /// Plik o nazwie poufnej w drzewie (BFS, najwyżej SKAN_KATALOGOW katalogów).
    pub(crate) fn skanuj(&self, katalog: &str, pominiety: &dyn Fn(&str, bool) -> bool) -> Option<String> {
        let znane: HashSet<String> = self.znane().into_iter().map(|(k, _)| k).collect();
        let mut kolejka: VecDeque<(String, usize)> = VecDeque::new();
        kolejka.push_back((katalog.to_owned(), 0));
        let mut widziane = 0usize;
        while let Some((d, gl)) = kolejka.pop_front() {
            if widziane >= SKAN_KATALOGOW {
                break;
            }
            widziane += 1;
            let it = match std::fs::read_dir(d.as_str()) {
                Ok(it) => it,
                Err(_) => continue,
            };
            let mut wpisy = Vec::new();
            let mut blad = false;
            for e in it {
                match e {
                    Ok(w) => wpisy.push(w),
                    Err(_) => {
                        blad = true;
                        break;
                    }
                }
            }
            if blad {
                continue;
            }
            for w in wpisy {
                let nazwa_os = w.file_name();
                let nazwa = nazwa_os.to_string_lossy().into_owned();
                let typ = match w.file_type() {
                    Ok(t) => t,
                    Err(_) => continue,
                };
                if typ.is_dir() {
                    let kandydat =
                        gl < SKAN_GLEBOKOSC && !POMIJANE.contains(&nazwa.as_str()) && !pominiety(&nazwa, false);
                    if kandydat {
                        let p = system::join(OsStr::new(d.as_str()), nazwa_os.as_os_str());
                        let p_str = p.to_string_lossy().into_owned();
                        if !znane.contains(&k(&p_str)) {
                            kolejka.push_back((p_str, gl + 1));
                        }
                    }
                } else if !pominiety(&nazwa, true) && nazwa_poufna(&nazwa) {
                    return Some(format!("plik {nazwa}"));
                }
            }
        }
        None
    }
}

fn ostatni(wz: &[String]) -> Vec<String> {
    wz.iter()
        .map(|w| {
            let uciety = w.trim_end_matches(['/', '\\']);
            let zamienione = uciety.replace('\\', "/");
            let czesc = zamienione.rsplit('/').next().unwrap_or("");
            if czesc.is_empty() { w.clone() } else { czesc.to_owned() }
        })
        .collect()
}

// ------------------------------------------------------------------------------------------------ fnmatch

struct Fnmatch {
    regex: Option<Regex>,
}

impl Fnmatch {
    fn new(pat: &str) -> Self {
        let regex = przetlumacz_fnmatch(pat).and_then(|wzor| Regex::new(&wzor).ok());
        Self { regex }
    }

    fn pasuje(&self, nazwa: &str) -> bool {
        self.regex.as_ref().is_some_and(|r| r.is_match(nazwa))
    }
}

fn podwoj_backslashe(v: &[char]) -> Vec<char> {
    let mut out = Vec::new();
    for &c in v {
        if c == '\\' {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

/// `fnmatch.translate` z Pythona 3.14 bez grup atomowych (dla pełnego dopasowania boolowskiego
/// równoważnych z `.*`).
fn przetlumacz_fnmatch(pat: &str) -> Option<String> {
    let p: Vec<char> = pat.chars().collect();
    let n = p.len();
    let mut res = String::new();
    let mut i = 0usize;
    while i < n {
        let c = p[i];
        i += 1;
        match c {
            '*' => {
                while i < n && p[i] == '*' {
                    i += 1;
                }
                res.push_str(".*");
            }
            '?' => res.push('.'),
            '[' => {
                let mut j = i;
                if j < n && p[j] == '!' {
                    j += 1;
                }
                if j < n && p[j] == ']' {
                    j += 1;
                }
                while j < n && p[j] != ']' {
                    j += 1;
                }
                if j >= n {
                    res.push_str("\\[");
                } else {
                    let mut stuff: Vec<char> = p[i..j].to_vec();
                    if !stuff.contains(&'-') {
                        stuff = podwoj_backslashe(&stuff);
                    } else {
                        let mut chunks: Vec<Vec<char>> = Vec::new();
                        let mut k = if p[i] == '!' { i + 2 } else { i + 1 };
                        loop {
                            let mut znaleziony = None;
                            let mut idx = k;
                            while idx < j {
                                if p[idx] == '-' {
                                    znaleziony = Some(idx);
                                    break;
                                }
                                idx += 1;
                            }
                            let Some(kk) = znaleziony else { break };
                            chunks.push(p[i..kk].to_vec());
                            i = kk + 1;
                            k = kk + 3;
                        }
                        let chunk: Vec<char> = p[i..j].to_vec();
                        if !chunk.is_empty() {
                            chunks.push(chunk);
                        } else {
                            let ostatni_chunk = chunks.last_mut()?;
                            ostatni_chunk.push('-');
                        }
                        let mut idx = chunks.len();
                        while idx > 1 {
                            idx -= 1;
                            if chunks[idx - 1].is_empty() || chunks[idx].is_empty() {
                                continue;
                            }
                            let a = chunks[idx - 1].last().copied();
                            let b = chunks[idx].first().copied();
                            let (Some(a), Some(b)) = (a, b) else {
                                continue;
                            };
                            if a > b {
                                let dlugosc = chunks[idx - 1].len();
                                let mut nowy = chunks[idx - 1][..dlugosc - 1].to_vec();
                                nowy.extend_from_slice(&chunks[idx][1..]);
                                chunks[idx - 1] = nowy;
                                chunks.remove(idx);
                            }
                        }
                        let czesci: Vec<String> = chunks
                            .into_iter()
                            .map(|ch| {
                                let s: String = ch.into_iter().collect();
                                s.replace('\\', "\\\\").replace('-', "\\-")
                            })
                            .collect();
                        let s = czesci.join("-");
                        stuff = s.chars().collect();
                    }
                    i = j + 1;
                    if stuff.is_empty() {
                        return None;
                    }
                    if stuff.len() == 1 && stuff[0] == '!' {
                        res.push('.');
                    } else {
                        let mut s = String::new();
                        for &ch in &stuff {
                            if matches!(ch, '&' | '~' | '|') {
                                s.push('\\');
                            }
                            s.push(ch);
                        }
                        let mut chars: Vec<char> = s.chars().collect();
                        if chars[0] == '!' {
                            chars[0] = '^';
                        } else if chars[0] == '^' || chars[0] == '[' {
                            chars.insert(0, '\\');
                        }
                        let pozycja = if chars.first() == Some(&'^') { 1 } else { 0 };
                        if chars.get(pozycja) == Some(&']') {
                            chars.insert(pozycja, '\\');
                        }
                        let s: String = chars.into_iter().collect();
                        res.push('[');
                        res.push_str(&s);
                        res.push(']');
                    }
                }
            }
            _ => {
                if matches!(
                    c,
                    '\\' | '.' | '+' | '*' | '?' | '(' | ')' | '|' | '[' | ']' | '{' | '}' | '^' | '$'
                ) {
                    res.push('\\');
                }
                res.push(c);
            }
        }
    }
    Some(format!("\\A(?s:{res})\\z"))
}

// ------------------------------------------------------------------------------------------------ wartości z tekstu

/// Wartość, którą maskujemy: co najmniej MIN_DLUGOSC znaków, nie banalna, nie ścieżka, nie adres bez hasła.
pub(crate) fn wartosc_ok(v: &str) -> bool {
    let v = system::py_strip(v);
    let male = v.to_lowercase();
    if v.chars().count() < MIN_DLUGOSC
        || BANALNE.contains(&male.as_str())
        || v.chars().collect::<HashSet<char>>().len() < 4
    {
        return false;
    }
    let pierwszy = v.chars().next().unwrap_or('\0');
    if matches!(pierwszy, '/' | '~' | '$') || v.starts_with("./") || v.starts_with("../") || wyglada_na_dysk(v) {
        return false;
    }
    if URL_RE.is_match(v) && !URL_HASLO_RE.is_match(v) {
        return false;
    }
    if MODEL_RE.is_match(v) {
        return false;
    }
    !v.contains('\n')
}

fn wyglada_na_dysk(v: &str) -> bool {
    let mut it = v.chars();
    let Some(a) = it.next() else { return false };
    if !a.is_ascii_alphabetic() {
        return false;
    }
    if it.next() != Some(':') {
        return false;
    }
    matches!(it.next(), Some('\\') | Some('/'))
}

pub(crate) fn losowa(v: &str) -> bool {
    v.chars().count() >= 20
        && !v.chars().any(system::py_isspace)
        && ND_RE.is_match(v)
        && v.bytes().any(|b| b.is_ascii_alphabetic())
        && !JAWNA_RE.is_match(v)
}

/// Czy nazwa zmiennej albo pola mówi, że wartość jest kluczem.
pub(crate) fn nazwa_klucza(nazwa: &str) -> bool {
    let znaki: Vec<char> = nazwa.chars().collect();
    let mut z_podkresleniami = String::with_capacity(nazwa.len() + 4);
    for (i, &c) in znaki.iter().enumerate() {
        if i > 0 {
            let poprzedni = znaki[i - 1];
            if matches!(poprzedni, 'a'..='z' | '0'..='9') && c.is_ascii_uppercase() {
                z_podkresleniami.push('_');
            }
        }
        z_podkresleniami.push(c);
    }
    let male = z_podkresleniami.to_lowercase();
    let mut czlony =
        male.split(|c: char| !matches!(c, 'a'..='z' | '0'..='9' | 'ą' | 'ć' | 'ę' | 'ł' | 'ń' | 'ó' | 'ś' | 'ź' | 'ż'));
    const FRAGMENTY: &[&str] = &["token", "secret", "sekret", "passw", "apikey", "klucz"];
    czlony.any(|c| CZLONY_KLUCZA.contains(&c) || FRAGMENTY.iter().any(|s| c.contains(*s)))
}

pub(crate) fn bez_cudzyslowu(v: &str) -> String {
    let v = system::py_strip(v);
    let znaki: Vec<char> = v.chars().collect();
    if znaki.len() >= 2 && znaki[0] == znaki[znaki.len() - 1] && (znaki[0] == '\'' || znaki[0] == '"') {
        return znaki[1..znaki.len() - 1].iter().collect();
    }
    BEZ_KOMENTARZA_RE.replace_all(v, "").into_owned()
}

/// (nazwa, wartość) z treści pliku poufnego.
pub fn wartosci_z_tekstu(nazwa_pliku: &str, tekst: &str) -> Vec<(String, String)> {
    let mut wynik: Vec<(String, String)> = Vec::new();
    let t = tekst.trim_start_matches('\u{feff}');
    let pierwszy = t.trim_start_matches(system::py_isspace).chars().next();
    let dane_json = if matches!(pierwszy, Some('{') | Some('[')) {
        json_loads(t)
    } else {
        None
    };
    if let Some(dane) = dane_json {
        chodz_json(&dane, "", 0, &mut wynik, nazwa_pliku);
        wynik.retain(|(_, v)| wartosc_ok(v));
        return wynik;
    }
    let linie: Vec<&str> = linie_py(t)
        .into_iter()
        .filter(|x| {
            let x = *x;
            !system::py_strip(x).is_empty() && !x.trim_start_matches(system::py_isspace).starts_with('#')
        })
        .collect();
    for &linia in &linie {
        let przycieta = system::py_strip(linia);
        if let Some(g1) = URL_HASLO_RE
            .captures(przycieta)
            .and_then(|caps| caps.get(1).map(|m| m.as_str().to_owned()))
        {
            wynik.push((nazwa_pliku.to_owned(), g1));
            continue;
        }
        let mut netrc_znalezione: Vec<String> = Vec::new();
        for caps in NETRC_RE.captures_iter(linia) {
            let Ok(caps) = caps else { break };
            if let Some(g1) = caps.get(1) {
                netrc_znalezione.push(g1.as_str().to_owned());
            }
        }
        if !netrc_znalezione.is_empty() {
            for h in netrc_znalezione {
                wynik.push((nazwa_pliku.to_owned(), h));
            }
            continue;
        }
        if let Some(caps) = PRZYPISANIE_ENV_RE.captures(linia) {
            let g2 = caps.get(2).map_or("", |m| m.as_str());
            if !system::py_strip(g2).is_empty() {
                let nazwa = caps.get(1).map_or("", |m| m.as_str()).to_owned();
                let v = bez_cudzyslowu(g2);
                if nazwa_klucza(&nazwa) || losowa(&v) {
                    wynik.push((nazwa, v));
                }
                continue;
            }
        }
        if linie.len() <= 3 && !przycieta.chars().any(system::py_isspace) {
            wynik.push((nazwa_pliku.to_owned(), przycieta.to_owned()));
        }
    }
    wynik.retain(|(_, v)| wartosc_ok(v));
    wynik
}

fn chodz_json(x: &Json, klucz: &str, gl: usize, wynik: &mut Vec<(String, String)>, nazwa_pliku: &str) {
    if gl > 12 {
        return;
    }
    match x {
        Json::Object(pary) => {
            for (kk, vv) in pary {
                chodz_json(vv, kk, gl + 1, wynik, nazwa_pliku);
            }
        }
        Json::Array(lista) => {
            for vv in lista {
                chodz_json(vv, klucz, gl + 1, wynik, nazwa_pliku);
            }
        }
        Json::Str(s) if (nazwa_klucza(klucz) || losowa(s)) => {
            let nazwa = if klucz.is_empty() {
                nazwa_pliku.to_owned()
            } else {
                format!("{nazwa_pliku}:{klucz}")
            };
            wynik.push((nazwa, s.clone()));
        }
        _ => {}
    }
}

fn b64_koduj(bytes: &[u8], urlsafe: bool) -> String {
    const STD: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    const URL: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let alpha = if urlsafe { URL } else { STD };
    let mut out = String::new();
    for chunk in bytes.chunks(3) {
        let b0 = chunk[0];
        let b1 = chunk.get(1).copied();
        let b2 = chunk.get(2).copied();
        out.push(alpha[(b0 >> 2) as usize] as char);
        out.push(alpha[(((b0 & 0x03) << 4) | (b1.unwrap_or(0) >> 4)) as usize] as char);
        if let Some(b1v) = b1 {
            out.push(alpha[(((b1v & 0x0f) << 2) | (b2.unwrap_or(0) >> 6)) as usize] as char);
            if let Some(b2v) = b2 {
                out.push(alpha[(b2v & 0x3f) as usize] as char);
            } else {
                out.push('=');
            }
        } else {
            out.push('=');
            out.push('=');
        }
    }
    out
}

fn quote_py(s: &str, plus: bool) -> String {
    const HEX: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let bezpieczny = b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-' | b'~');
        if bezpieczny {
            out.push(b as char);
        } else if plus && b == b' ' {
            out.push('+');
        } else {
            out.push('%');
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
    }
    out
}

fn json_escape_content(s: &str, ensure_ascii: bool) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\u{08}' => out.push_str("\\b"),
            '\u{0c}' => out.push_str("\\f"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if (c as u32) < 0x20 || (ensure_ascii && (c as u32) > 0x7e) => {
                let mut bufor = [0u16; 2];
                for u in c.encode_utf16(&mut bufor) {
                    let _ = write!(out, "\\u{:04x}", *u);
                }
            }
            c => out.push(c),
        }
    }
    out
}

/// ([(postać tekstowa, czy bezpieczna w tekście JSON)], fragmenty base64).
pub(crate) fn warianty(v: &str) -> (Vec<(String, bool)>, Vec<String>) {
    let sama_ok = !v.chars().any(|c| c == '"' || c == '\\' || (c as u32) < 0x20);
    let teksty = [
        (v.to_owned(), sama_ok),
        (json_escape_content(v, false), true),
        (json_escape_content(v, true), true),
        (quote_py(v, false), true),
        (quote_py(v, true), true),
    ];
    let b = v.as_bytes();
    let mut b64: Vec<String> = Vec::new();
    for o in 0..3usize {
        for urlsafe in [false, true] {
            let mut dane: Vec<u8> = Vec::with_capacity(o + b.len());
            dane.extend(std::iter::repeat_n(0u8, o));
            dane.extend_from_slice(b);
            let s = b64_koduj(&dane, urlsafe);
            let start = (8 * o).div_ceil(6);
            let end = (8 * (o + b.len())) / 6;
            let frag = if start >= s.len() || end <= start {
                String::new()
            } else {
                let koniec = end.min(s.len());
                s[start..koniec].to_owned()
            };
            if frag.chars().count() >= 16 {
                b64.push(frag);
            }
        }
    }
    let mut wynik: Vec<(String, bool)> = Vec::new();
    let mut indeks: HashMap<String, usize> = HashMap::new();
    for (t, ok) in teksty {
        match indeks.entry(t.clone()) {
            Entry::Occupied(e) => {
                let i = *e.get();
                wynik[i].1 = wynik[i].1 || ok;
            }
            Entry::Vacant(e) => {
                e.insert(wynik.len());
                wynik.push((t, ok));
            }
        }
    }
    let mut b64_wynik: Vec<String> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    for x in b64 {
        if widziane.insert(x.clone()) {
            b64_wynik.push(x);
        }
    }
    (wynik, b64_wynik)
}

/// (katalogi przeglądane w głąb, pojedyncze pliki) z wartościami kluczy dla maskowania.
pub(crate) fn zrodla_domyslne() -> (Vec<String>, Vec<String>) {
    let korzen = korzen_danych();
    let mut katalogi: Vec<String> = sejfy(korzen.as_deref());
    let mut pliki: Vec<String> = Vec::new();
    for d in domy() {
        for rel in [".secrets", "deploy3", ".agy-konta", ".phoneuse"] {
            katalogi.push(
                system::join(OsStr::new(d.as_str()), OsStr::new(rel))
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        let p1 = system::join(OsStr::new(d.as_str()), OsStr::new(".config"));
        katalogi.push(
            system::join(p1.as_os_str(), OsStr::new("gh"))
                .to_string_lossy()
                .into_owned(),
        );
        for nazwa in [".git-credentials", ".netrc", ".pypirc", ".env"] {
            pliki.push(
                system::join(OsStr::new(d.as_str()), OsStr::new(nazwa))
                    .to_string_lossy()
                    .into_owned(),
            );
        }
        let grok = system::join(OsStr::new(d.as_str()), OsStr::new(".grok"));
        pliki.push(
            system::join(grok.as_os_str(), OsStr::new("auth.json"))
                .to_string_lossy()
                .into_owned(),
        );
    }
    if let Some(k) = korzen.as_ref().filter(|k| !k.is_empty()) {
        pliki.push(
            system::join(OsStr::new(k.as_str()), OsStr::new(".env"))
                .to_string_lossy()
                .into_owned(),
        );
        pliki.push(
            system::join(OsStr::new(k.as_str()), OsStr::new("auth.json"))
                .to_string_lossy()
                .into_owned(),
        );
        let profile = system::join(OsStr::new(k.as_str()), OsStr::new("profiles"));
        let profile_str = profile.to_string_lossy().into_owned();
        if let Ok(it) = std::fs::read_dir(profile_str.as_str()) {
            for wpis in it {
                let Ok(w) = wpis else { break };
                let sciezka = w.path();
                if std::fs::metadata(&sciezka).is_ok_and(|m| m.is_dir()) {
                    let p_str = sciezka.to_string_lossy().into_owned();
                    pliki.push(
                        system::join(OsStr::new(p_str.as_str()), OsStr::new(".env"))
                            .to_string_lossy()
                            .into_owned(),
                    );
                    pliki.push(
                        system::join(OsStr::new(p_str.as_str()), OsStr::new("auth.json"))
                            .to_string_lossy()
                            .into_owned(),
                    );
                }
            }
        }
    }
    (katalogi, pliki)
}

pub(crate) fn podpis(p: &str) -> Option<(i128, u64)> {
    if p.contains('\0') {
        return None;
    }
    let meta = std::fs::metadata(p).ok()?;
    let rozmiar = meta.len();
    let czas = meta.modified().ok()?;
    let ns: i128 = match czas.duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs() as i128 * 1_000_000_000 + d.subsec_nanos() as i128,
        Err(e) => {
            let d = e.duration();
            -(d.as_secs() as i128 * 1_000_000_000 + d.subsec_nanos() as i128)
        }
    };
    Some((ns, rozmiar))
}

// ------------------------------------------------------------------------------------------------ JSON jak w Pythonie

#[derive(Clone, Debug)]
enum Json {
    Null,
    Bool(bool),
    Int(String),
    Float(f64),
    Str(String),
    Array(Vec<Json>),
    Object(Vec<(String, Json)>),
}

struct JsonParser<'a> {
    s: &'a str,
    b: &'a [u8],
    i: usize,
}

impl<'a> JsonParser<'a> {
    fn new(s: &'a str) -> Self {
        Self {
            s,
            b: s.as_bytes(),
            i: 0,
        }
    }

    fn skip_ws(&mut self) {
        while self.i < self.b.len() && matches!(self.b[self.i], b' ' | b'\t' | b'\n' | b'\r') {
            self.i += 1;
        }
    }

    fn parse_value(&mut self, poziom: usize) -> Option<Json> {
        if poziom > 1000 {
            return None;
        }
        self.skip_ws();
        if self.i >= self.b.len() {
            return None;
        }
        match self.b[self.i] {
            b'{' => self.parse_object(poziom),
            b'[' => self.parse_array(poziom),
            b'"' => self.parse_string().map(Json::Str),
            b't' => self.literal("true", Json::Bool(true)),
            b'f' => self.literal("false", Json::Bool(false)),
            b'n' => self.literal("null", Json::Null),
            b'N' => self.literal("NaN", Json::Float(f64::NAN)),
            b'I' => self.literal("Infinity", Json::Float(f64::INFINITY)),
            b'-' => {
                if self.s[self.i..].starts_with("-Infinity") {
                    self.i += 9;
                    Some(Json::Float(f64::NEG_INFINITY))
                } else {
                    self.parse_number()
                }
            }
            b'0'..=b'9' => self.parse_number(),
            _ => None,
        }
    }

    fn literal(&mut self, lit: &str, val: Json) -> Option<Json> {
        if self.s[self.i..].starts_with(lit) {
            self.i += lit.len();
            Some(val)
        } else {
            None
        }
    }

    fn parse_number(&mut self) -> Option<Json> {
        let start = self.i;
        if self.b[self.i] == b'-' {
            self.i += 1;
        }
        if self.i >= self.b.len() {
            return None;
        }
        match self.b[self.i] {
            b'0' => self.i += 1,
            b'1'..=b'9' => {
                self.i += 1;
                while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                    self.i += 1;
                }
            }
            _ => return None,
        }
        let int_end = self.i;
        let mut ma_frac = false;
        let mut ma_exp = false;
        if self.i < self.b.len()
            && self.b[self.i] == b'.'
            && self.i + 1 < self.b.len()
            && self.b[self.i + 1].is_ascii_digit()
        {
            ma_frac = true;
            self.i += 2;
            while self.i < self.b.len() && self.b[self.i].is_ascii_digit() {
                self.i += 1;
            }
        }
        if self.i < self.b.len() && (self.b[self.i] == b'e' || self.b[self.i] == b'E') {
            let mut j = self.i + 1;
            if j < self.b.len() && (self.b[j] == b'+' || self.b[j] == b'-') {
                j += 1;
            }
            if j < self.b.len() && self.b[j].is_ascii_digit() {
                ma_exp = true;
                j += 1;
                while j < self.b.len() && self.b[j].is_ascii_digit() {
                    j += 1;
                }
                self.i = j;
            }
        }
        let liczba = &self.s[start..self.i];
        if ma_frac || ma_exp {
            let f: f64 = liczba.parse().ok()?;
            Some(Json::Float(f))
        } else {
            let integer = &self.s[start..int_end];
            let cyfry = integer.strip_prefix('-').unwrap_or(integer);
            if cyfry.len() > 4300 {
                return None;
            }
            let canonical = if cyfry.chars().all(|c| c == '0') {
                "0".to_owned()
            } else {
                integer.to_owned()
            };
            Some(Json::Int(canonical))
        }
    }

    fn parse_hex4(&self, start: usize) -> Option<u16> {
        if start + 4 > self.b.len() {
            return None;
        }
        let mut v: u16 = 0;
        for &b in &self.b[start..start + 4] {
            let d = match b {
                b'0'..=b'9' => (b - b'0') as u16,
                b'a'..=b'f' => (b - b'a' + 10) as u16,
                b'A'..=b'F' => (b - b'A' + 10) as u16,
                _ => return None,
            };
            v = (v << 4) | d;
        }
        Some(v)
    }

    fn parse_string(&mut self) -> Option<String> {
        if self.b.get(self.i) != Some(&b'"') {
            return None;
        }
        self.i += 1;
        let mut out = String::new();
        loop {
            if self.i >= self.b.len() {
                return None;
            }
            let b = self.b[self.i];
            if b == b'"' {
                self.i += 1;
                return Some(out);
            }
            if b == b'\\' {
                self.i += 1;
                if self.i >= self.b.len() {
                    return None;
                }
                let esc = self.b[self.i];
                match esc {
                    b'"' => {
                        out.push('"');
                        self.i += 1;
                    }
                    b'\\' => {
                        out.push('\\');
                        self.i += 1;
                    }
                    b'/' => {
                        out.push('/');
                        self.i += 1;
                    }
                    b'b' => {
                        out.push('\u{08}');
                        self.i += 1;
                    }
                    b'f' => {
                        out.push('\u{0c}');
                        self.i += 1;
                    }
                    b'n' => {
                        out.push('\n');
                        self.i += 1;
                    }
                    b'r' => {
                        out.push('\r');
                        self.i += 1;
                    }
                    b't' => {
                        out.push('\t');
                        self.i += 1;
                    }
                    b'u' => {
                        let u = self.parse_hex4(self.i + 1)?;
                        self.i += 5;
                        if (0xD800..=0xDBFF).contains(&u) {
                            if self.i + 1 < self.b.len() && self.b[self.i] == b'\\' && self.b[self.i + 1] == b'u' {
                                let u2 = self.parse_hex4(self.i + 2)?;
                                if (0xDC00..=0xDFFF).contains(&u2) {
                                    let kod = 0x10000 + (((u as u32) - 0xD800) << 10) + ((u2 as u32) - 0xDC00);
                                    {
                                        let c = char::from_u32(kod)?;
                                        out.push(c);
                                    }
                                    self.i += 6;
                                } else {
                                    out.push('\u{FFFD}');
                                }
                            } else {
                                out.push('\u{FFFD}');
                            }
                        } else if (0xDC00..=0xDFFF).contains(&u) {
                            out.push('\u{FFFD}');
                        } else {
                            let c = char::from_u32(u as u32)?;
                            out.push(c);
                        }
                    }
                    _ => return None,
                }
            } else if b < 0x20 {
                return None;
            } else if b < 0x80 {
                out.push(b as char);
                self.i += 1;
            } else {
                let rest = &self.s[self.i..];
                let c = rest.chars().next()?;
                out.push(c);
                self.i += c.len_utf8();
            }
        }
    }

    fn parse_object(&mut self, poziom: usize) -> Option<Json> {
        self.i += 1;
        self.skip_ws();
        let mut pary: Vec<(String, Json)> = Vec::new();
        let mut indeks: HashMap<String, usize> = HashMap::new();
        if self.b.get(self.i) == Some(&b'}') {
            self.i += 1;
            return Some(Json::Object(pary));
        }
        loop {
            self.skip_ws();
            if self.b.get(self.i) != Some(&b'"') {
                return None;
            }
            let klucz = self.parse_string()?;
            self.skip_ws();
            if self.b.get(self.i) != Some(&b':') {
                return None;
            }
            self.i += 1;
            let wartosc = self.parse_value(poziom + 1)?;
            match indeks.entry(klucz.clone()) {
                Entry::Occupied(e) => {
                    pary[*e.get()].1 = wartosc;
                }
                Entry::Vacant(e) => {
                    e.insert(pary.len());
                    pary.push((klucz, wartosc));
                }
            }
            self.skip_ws();
            match self.b.get(self.i) {
                Some(b'}') => {
                    self.i += 1;
                    return Some(Json::Object(pary));
                }
                Some(b',') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.b.get(self.i) == Some(&b'}') {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }

    fn parse_array(&mut self, poziom: usize) -> Option<Json> {
        self.i += 1;
        self.skip_ws();
        let mut lista: Vec<Json> = Vec::new();
        if self.b.get(self.i) == Some(&b']') {
            self.i += 1;
            return Some(Json::Array(lista));
        }
        loop {
            let v = self.parse_value(poziom + 1)?;
            lista.push(v);
            self.skip_ws();
            match self.b.get(self.i) {
                Some(b']') => {
                    self.i += 1;
                    return Some(Json::Array(lista));
                }
                Some(b',') => {
                    self.i += 1;
                    self.skip_ws();
                    if self.b.get(self.i) == Some(&b']') {
                        return None;
                    }
                }
                _ => return None,
            }
        }
    }
}

fn json_loads(s: &str) -> Option<Json> {
    let mut p = JsonParser::new(s);
    let v = p.parse_value(0)?;
    p.skip_ws();
    if p.i != p.b.len() {
        return None;
    }
    Some(v)
}

fn format_json_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".to_owned();
    }
    if f.is_infinite() {
        return if f > 0.0 {
            "Infinity".to_owned()
        } else {
            "-Infinity".to_owned()
        };
    }
    repr_float(f)
}

fn pisz_json(v: &Json, ensure_ascii: bool, out: &mut String) {
    match v {
        Json::Null => out.push_str("null"),
        Json::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
        Json::Int(s) => out.push_str(s),
        Json::Float(f) => out.push_str(&format_json_float(*f)),
        Json::Str(s) => {
            out.push('"');
            out.push_str(&json_escape_content(s, ensure_ascii));
            out.push('"');
        }
        Json::Array(lista) => {
            out.push('[');
            for (i, x) in lista.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                pisz_json(x, ensure_ascii, out);
            }
            out.push(']');
        }
        Json::Object(pary) => {
            out.push('{');
            for (i, (k, x)) in pary.iter().enumerate() {
                if i > 0 {
                    out.push_str(", ");
                }
                out.push('"');
                out.push_str(&json_escape_content(k, ensure_ascii));
                out.push_str("\": ");
                pisz_json(x, ensure_ascii, out);
            }
            out.push('}');
        }
    }
}

fn json_dumps(v: &Json, ensure_ascii: bool) -> String {
    let mut out = String::new();
    pisz_json(v, ensure_ascii, &mut out);
    out
}

// ------------------------------------------------------------------------------------------------ Sejf

type Sygnatura = (i128, u64);

#[derive(Clone, Debug, Default)]
struct StanSejfu {
    katalogi: HashMap<String, (Sygnatura, Vec<String>, Vec<String>)>,
    pliki: HashMap<String, (Sygnatura, Vec<(String, String)>)>,
    odcisk: Option<Vec<(String, String)>>,
    teksty: Vec<(String, String, bool)>,
    tab: Vec<u32>,
    next: Vec<u32>,
    b64: Vec<(String, String)>,
}

pub(crate) type ZrodlaFn = Arc<dyn Fn() -> (Vec<String>, Vec<String>) + Send + Sync>;
pub(crate) type MiejscaFn = Arc<dyn Fn() -> Miejsca + Send + Sync>;

/// Wartości kluczy z plików (odświeżane po zmianie mtime albo rozmiaru) i igły do maskowania.
pub struct Sejf {
    pub zrodla: ZrodlaFn,
    pub miejsca: Option<MiejscaFn>,
    stan: Mutex<StanSejfu>,
    odswiezanie: Mutex<()>,
}

impl fmt::Debug for Sejf {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let stan = zablokuj(&self.stan);
        f.debug_struct("Sejf")
            .field("zrodla", &"<fn>")
            .field("miejsca", &self.miejsca.is_some())
            .field("teksty", &stan.teksty.len())
            .field("b64", &stan.b64.len())
            .finish()
    }
}

impl Clone for Sejf {
    fn clone(&self) -> Self {
        let stan = zablokuj(&self.stan).clone();
        Self {
            zrodla: Arc::clone(&self.zrodla),
            miejsca: self.miejsca.clone(),
            stan: Mutex::new(stan),
            odswiezanie: Mutex::new(()),
        }
    }
}

impl Default for Sejf {
    fn default() -> Self {
        Self::new()
    }
}

impl Sejf {
    pub(crate) fn new() -> Self {
        let zrodla: ZrodlaFn = Arc::new(zrodla_domyslne);
        Self {
            zrodla,
            miejsca: None,
            stan: Mutex::new(StanSejfu::default()),
            odswiezanie: Mutex::new(()),
        }
    }

    pub fn z_zrodlami<F>(zrodla: F) -> Self
    where
        F: Fn() -> (Vec<String>, Vec<String>) + Send + Sync + 'static,
    {
        let zrodla: ZrodlaFn = Arc::new(zrodla);
        Self {
            zrodla,
            miejsca: None,
            stan: Mutex::new(StanSejfu::default()),
            odswiezanie: Mutex::new(()),
        }
    }

    pub(crate) fn z_zrodlami_i_miejscami<F, G>(zrodla: F, miejsca: G) -> Self
    where
        F: Fn() -> (Vec<String>, Vec<String>) + Send + Sync + 'static,
        G: Fn() -> Miejsca + Send + Sync + 'static,
    {
        let zrodla: ZrodlaFn = Arc::new(zrodla);
        let miejsca: MiejscaFn = Arc::new(miejsca);
        Self {
            zrodla,
            miejsca: Some(miejsca),
            stan: Mutex::new(StanSejfu::default()),
            odswiezanie: Mutex::new(()),
        }
    }

    pub(crate) fn z_miejscami<G>(miejsca: G) -> Self
    where
        G: Fn() -> Miejsca + Send + Sync + 'static,
    {
        let zrodla: ZrodlaFn = Arc::new(zrodla_domyslne);
        let miejsca: MiejscaFn = Arc::new(miejsca);
        Self {
            zrodla,
            miejsca: Some(miejsca),
            stan: Mutex::new(StanSejfu::default()),
            odswiezanie: Mutex::new(()),
        }
    }

    pub fn teksty(&self) -> Vec<(String, String, bool)> {
        zablokuj(&self.stan).teksty.clone()
    }

    pub(crate) fn b64(&self) -> Vec<(String, String)> {
        zablokuj(&self.stan).b64.clone()
    }

    pub(crate) fn lista(&self, katalog: &str, gl: usize) -> Vec<String> {
        let mut stan = zablokuj(&self.stan);
        self.lista_wew(&mut stan, katalog, gl)
    }

    pub(crate) fn z_pliku(&self, p: &str) -> Vec<(String, String)> {
        let mut stan = zablokuj(&self.stan);
        self.z_pliku_wew(&mut stan, p)
    }

    fn lista_wew(&self, stan: &mut StanSejfu, katalog: &str, gl: usize) -> Vec<String> {
        let Some(sygnatura) = podpis(katalog) else {
            stan.katalogi.remove(katalog);
            return Vec::new();
        };
        let (pliki, podkatalogi) = match stan.katalogi.get(katalog) {
            Some((p, pliki, podki)) if *p == sygnatura => (pliki.clone(), podki.clone()),
            _ => {
                let mut pliki: Vec<String> = Vec::new();
                let mut podkatalogi: Vec<String> = Vec::new();
                if let Ok(it) = std::fs::read_dir(katalog) {
                    for wpis in it {
                        let Ok(w) = wpis else { break };
                        let Ok(typ) = w.file_type() else { continue };
                        if typ.is_dir() {
                            podkatalogi.push(w.path().to_string_lossy().into_owned());
                        } else if std::fs::metadata(w.path()).is_ok_and(|m| m.is_file()) {
                            pliki.push(w.path().to_string_lossy().into_owned());
                        }
                    }
                }
                stan.katalogi
                    .insert(katalog.to_owned(), (sygnatura, pliki.clone(), podkatalogi.clone()));
                (pliki, podkatalogi)
            }
        };
        let mut wynik = pliki;
        if gl < 3 {
            for p in podkatalogi {
                let mut pod = self.lista_wew(stan, &p, gl + 1);
                wynik.append(&mut pod);
            }
        }
        wynik
    }

    fn z_pliku_wew(&self, stan: &mut StanSejfu, p: &str) -> Vec<(String, String)> {
        let Some(sygnatura) = podpis(p) else {
            stan.pliki.remove(p);
            return Vec::new();
        };
        if let Some(wartosci) = stan.pliki.get(p).and_then(|(z, w)| (*z == sygnatura).then_some(w)) {
            return wartosci.clone();
        }
        let mut wartosci: Vec<(String, String)> = Vec::new();
        let nazwa = system::basename(OsStr::new(p)).to_string_lossy().into_owned();
        let otwarty = if sygnatura.1 <= MAKS_PLIK as u64 && !BINARNE_RE.is_match(&nazwa) {
            std::fs::File::open(p).ok()
        } else {
            None
        };
        if let Some(mut f) = otwarty {
            let mut surowe = Vec::new();
            let odczyt = {
                let mut ograniczenie = (&mut f).take((MAKS_PLIK + 1) as u64);
                ograniczenie.read_to_end(&mut surowe)
            };
            if odczyt.is_ok() {
                let pierwsze = &surowe[..surowe.len().min(4096)];
                if !pierwsze.contains(&0u8) {
                    let tekst = String::from_utf8_lossy(&surowe);
                    wartosci = wartosci_z_tekstu(&nazwa, tekst.as_ref());
                }
            }
        }
        stan.pliki.insert(p.to_owned(), (sygnatura, wartosci.clone()));
        wartosci
    }

    /// Odśwież wartości z plików i zmiennych otoczenia, jeśli zmienił się odcisk.
    pub(crate) fn odswiez(&self) {
        let _kolejka = zablokuj(&self.odswiezanie);
        let (katalogi, pliki) = (*self.zrodla)();
        let m = self.miejsca.as_ref().map(|f| (**f)());
        let mut stan = zablokuj(&self.stan);
        let mut wszystkie: Vec<String> = Vec::new();
        let mut widziane_k: HashSet<String> = HashSet::new();
        for kk in katalogi {
            if !widziane_k.insert(kk.clone()) {
                continue;
            }
            let znalezione = self.lista_wew(&mut stan, &kk, 0);
            for p in znalezione {
                if m.as_ref().is_none_or(|mm| mm.poufna(&p).is_some()) {
                    wszystkie.push(p);
                }
            }
        }
        let obecne: HashSet<String> = wszystkie.iter().cloned().collect();
        let mut widziane_p: HashSet<String> = HashSet::new();
        for p in pliki {
            if !widziane_p.insert(p.clone()) {
                continue;
            }
            if !obecne.contains(&p) {
                wszystkie.push(p);
            }
        }
        wszystkie.truncate(MAKS_PLIKOW);
        let mut pary: Vec<(String, String)> = Vec::new();
        for p in &wszystkie {
            let wart = self.z_pliku_wew(&mut stan, p);
            pary.extend(wart);
        }
        for (nazwa_os, v_os) in std::env::vars_os() {
            let nazwa = nazwa_os.to_string_lossy();
            let v = v_os.to_string_lossy();
            let nazwa_s: &str = &nazwa;
            let v_s: &str = &v;
            if ZMIENNA_SEKRETU_RE.is_match(nazwa_s) && wartosc_ok(v_s) {
                pary.push((nazwa.into_owned(), v.into_owned()));
            }
        }
        pary.truncate(MAKS_WARTOSCI);
        if stan.odcisk.as_ref() == Some(&pary) {
            return;
        }
        let nowy_odcisk = pary.clone();
        let mut posortowane = pary;
        posortowane.sort_by_cached_key(|(_, v)| Reverse(v.chars().count()));
        let mut teksty: Vec<(String, (String, bool))> = Vec::new();
        let mut indeks_teksty: HashMap<String, usize> = HashMap::new();
        let mut b64: Vec<(String, String)> = Vec::new();
        let mut indeks_b64: HashMap<String, usize> = HashMap::new();
        for (nazwa, v) in posortowane {
            let oczyszczona: String = nazwa
                .chars()
                .map(|c| {
                    if slowo_py(c) || c == '.' || c == ':' || c == '-' {
                        c
                    } else {
                        '_'
                    }
                })
                .collect();
            let krotka: String = oczyszczona.chars().take(60).collect();
            let zam = ZNACZNIK.replacen("{}", krotka.as_str(), 1);
            let (t, b) = warianty(&v);
            for (x, ok) in t {
                if let Entry::Vacant(e) = indeks_teksty.entry(x.clone()) {
                    e.insert(teksty.len());
                    teksty.push((x, (zam.clone(), ok)));
                }
            }
            for x in b {
                if let Entry::Vacant(e) = indeks_b64.entry(x.clone()) {
                    e.insert(b64.len());
                    b64.push((x, zam.clone()));
                }
            }
        }
        let mut wynik_teksty: Vec<(String, String, bool)> = teksty.into_iter().map(|(x, (z, ok))| (x, z, ok)).collect();
        wynik_teksty.sort_by_cached_key(|(x, _, _)| Reverse(x.chars().count()));
        b64.sort_by_cached_key(|(x, _)| Reverse(x.chars().count()));
        stan.teksty = wynik_teksty;
        let mut tab = vec![u32::MAX; 1 << 16];
        let mut next = vec![u32::MAX; stan.teksty.len()];
        for (i, (igla, _, _)) in stan.teksty.iter().enumerate() {
            let b = igla.as_bytes();
            if b.len() >= 2 {
                let p = ((b[0] as usize) << 8) | b[1] as usize;
                next[i] = tab[p];
                tab[p] = i as u32;
            }
        }
        stan.tab = tab;
        stan.next = next;
        stan.b64 = b64;
        stan.odcisk = Some(nowy_odcisk);
        maskowane_wyczysc();
    }
}

static SEJF_INSTANCJA: LazyLock<Sejf> = LazyLock::new(|| {
    let zrodla: ZrodlaFn = Arc::new(zrodla_domyslne);
    let miejsca: MiejscaFn = Arc::new(|| Miejsca::new(domy(), sejfy(None)));
    Sejf {
        zrodla,
        miejsca: Some(miejsca),
        stan: Mutex::new(StanSejfu::default()),
        odswiezanie: Mutex::new(()),
    }
});

pub(crate) fn sejf() -> &'static Sejf {
    &SEJF_INSTANCJA
}

static MASKOWANE: LazyLock<Mutex<VecDeque<u64>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

fn skrot_tekstu(s: &str) -> u64 {
    let mut h = std::collections::hash_map::DefaultHasher::new();
    s.hash(&mut h);
    h.finish()
}

fn maskowane_zawiera(s: &str) -> bool {
    let skrot = skrot_tekstu(s);
    zablokuj(&MASKOWANE).contains(&skrot)
}

fn maskowane_dodaj(s: &str) {
    let skrot = skrot_tekstu(s);
    let mut g = zablokuj(&MASKOWANE);
    if g.len() >= 64 {
        g.pop_front();
    }
    g.push_back(skrot);
}

fn maskowane_wyczysc() {
    zablokuj(&MASKOWANE).clear();
}

fn bez_paniki<F, R>(f: F) -> Option<R>
where
    F: FnOnce() -> R,
{
    panic::catch_unwind(AssertUnwindSafe(f)).ok()
}

fn ostrzez(tresc: &str) {
    let _ = panic::catch_unwind(AssertUnwindSafe(|| {
        crate::wywolaj("warning", serde_json::json!([tresc]));
    }));
}

// ------------------------------------------------------------------------------------------------ maskowanie

/// Które igły z `teksty` występują w `tekst`; filtr dwubajtowych prefiksów w tablicy `tab` i łańcuchach `next`.
fn znajdz_trafienia(tekst: &str, teksty: &[(String, String, bool)], tab: &[u32], next: &[u32]) -> Vec<bool> {
    let mut trafi = vec![false; teksty.len()];
    for (i, (igla, _, _)) in teksty.iter().enumerate() {
        if igla.len() < 2 {
            trafi[i] = tekst.contains(igla.as_str());
        }
    }
    let b = tekst.as_bytes();
    if b.len() < 2 {
        return trafi;
    }
    for pos in 0..b.len() - 1 {
        let p = ((b[pos] as usize) << 8) | b[pos + 1] as usize;
        let mut i = tab[p];
        while i != u32::MAX {
            let idx = i as usize;
            let igla = teksty[idx].0.as_bytes();
            if !trafi[idx] && b.len() - pos >= igla.len() && &b[pos..pos + igla.len()] == igla {
                trafi[idx] = true;
            }
            i = next[idx];
        }
    }
    trafi
}

/// Wartości z sejfu w tekście → [klucz ukryty: NAZWA] (sama, JSON, URL-encoded, fragment base64).
pub(crate) fn maskuj_wartosci(tekst: &str, sejf: &Sejf, json_tekst: bool) -> String {
    let stan = zablokuj(&sejf.stan);
    let mut wynik = tekst.to_owned();
    if stan.tab.len() == 1 << 16 {
        let mut trafi = znajdz_trafienia(&wynik, &stan.teksty, &stan.tab, &stan.next);
        for (i, (igla, zam, json_ok)) in stan.teksty.iter().enumerate() {
            if json_tekst && !*json_ok {
                continue;
            }
            if !trafi[i] {
                continue;
            }
            wynik = wynik.replace(igla.as_str(), zam.as_str());
            trafi = znajdz_trafienia(&wynik, &stan.teksty, &stan.tab, &stan.next);
        }
    } else {
        for (igla, zam, json_ok) in &stan.teksty {
            if json_tekst && !*json_ok {
                continue;
            }
            if wynik.contains(igla.as_str()) {
                wynik = wynik.replace(igla.as_str(), zam.as_str());
            }
        }
    }
    if !stan.b64.is_empty() {
        let biegi = {
            let mut unikalne: HashSet<&str> = HashSet::new();
            for m in BIEG_B64_RE.find_iter(&wynik) {
                unikalne.insert(m.as_str());
            }
            if unikalne.is_empty() {
                String::new()
            } else {
                unikalne.into_iter().collect::<Vec<_>>().join("\n")
            }
        };
        if !biegi.is_empty() {
            for (igla, zam) in &stan.b64 {
                if biegi.contains(igla.as_str()) {
                    wynik = wynik.replace(igla.as_str(), zam.as_str());
                }
            }
        }
    }
    wynik
}

enum Wzor {
    Zwykly(Regex),
    Fancy(FancyRegex),
}

impl Wzor {
    fn zamien(&self, tekst: &str, zam: &str) -> String {
        match self {
            Wzor::Zwykly(r) => r.replace_all(tekst, zam).into_owned(),
            Wzor::Fancy(r) => r.replace_all(tekst, zam).into_owned(),
        }
    }
}

fn przetlumacz_sekret(wzor: &str) -> (String, bool) {
    let mut s = wzor.to_owned();
    let mut fancy = false;
    if let Some(reszta) = s.strip_prefix("\\b") {
        let mut nowy = String::from(r"(?<![\p{L}\p{N}_])");
        nowy.push_str(reszta);
        s = nowy;
        fancy = true;
    }
    if let Some(bez_konca) = s.strip_suffix("\\b") {
        let mut nowy = bez_konca.to_owned();
        nowy.push_str(r"(?![\p{L}\p{N}_])");
        s = nowy;
        fancy = true;
    }
    if let Some(bez_konca) = s.strip_suffix("|$)") {
        let mut nowy = bez_konca.to_owned();
        nowy.push_str(r"|(?=\n?\z))");
        s = nowy;
        fancy = true;
    }
    (s, fancy)
}

static SEKRETY_OSOBNO: LazyLock<Vec<(Vec<&'static str>, Wzor)>> = LazyLock::new(|| {
    BRAMKI
        .iter()
        .zip(WZORY_SEKRETOW.iter())
        .map(|(bramki, wzor)| {
            let (przetlumaczony, fancy) = przetlumacz_sekret(wzor);
            let skompilowany = if fancy {
                Wzor::Fancy(FancyRegex::new(&przetlumaczony).expect("wzór sekretu"))
            } else {
                Wzor::Zwykly(Regex::new(&przetlumaczony).expect("wzór sekretu"))
            };
            let lista_bramek: Vec<&'static str> = (*bramki).to_vec();
            (lista_bramek, skompilowany)
        })
        .collect()
});

/// Wzorce znanych kluczy: redakcja Hermesa (gdy jest), SEKRETY, Bearer/Basic, hasło w adresie.
pub(crate) fn maskuj_wzorce(tekst: &str, json_tekst: bool) -> String {
    let mut wynik = tekst.to_owned();
    if !json_tekst
        && wynik.chars().count() <= HERMES_DO
        && let Some(zredagowany) = bez_paniki(|| crate::kontekst::redaguj(&wynik))
    {
        wynik = zredagowany;
    }
    for (bramki, wzor) in &*SEKRETY_OSOBNO {
        if bramki.iter().any(|b| wynik.contains(*b)) {
            wynik = if json_tekst && bramki[0] == "PRIVATE KEY-----" {
                PEM_JSON_RE.replace_all(&wynik, UKRYTE).into_owned()
            } else {
                wzor.zamien(&wynik, UKRYTE)
            };
        }
    }
    if wynik.contains("earer") || wynik.contains("EARER") || wynik.contains("asic") || wynik.contains("ASIC") {
        let mut nowy = String::with_capacity(wynik.len());
        let mut ostatni = 0usize;
        for caps in BEARER_RE.captures_iter(&wynik) {
            let Ok(caps) = caps else { break };
            let Some(cale) = caps.get(0) else { continue };
            nowy.push_str(&wynik[ostatni..cale.start()]);
            if let (Some(g1), Some(g2)) = (caps.get(1), caps.get(2)) {
                nowy.push_str(g1.as_str());
                nowy.push_str(g2.as_str());
                nowy.push_str(UKRYTE);
            } else {
                nowy.push_str(cale.as_str());
            }
            ostatni = cale.end();
        }
        nowy.push_str(&wynik[ostatni..]);
        wynik = nowy;
    }
    if wynik.contains("://") {
        let mut nowy = String::with_capacity(wynik.len());
        let mut ostatni = 0usize;
        for caps in HASLO_W_ADRESIE_RE.captures_iter(&wynik) {
            let Some(cale) = caps.get(0) else { continue };
            nowy.push_str(&wynik[ostatni..cale.start()]);
            if let (Some(g1), Some(g2)) = (caps.get(1), caps.get(2)) {
                nowy.push_str(g1.as_str());
                nowy.push_str(UKRYTE);
                nowy.push_str(g2.as_str());
            } else {
                nowy.push_str(cale.as_str());
            }
            ostatni = cale.end();
        }
        nowy.push_str(&wynik[ostatni..]);
        wynik = nowy;
    }
    wynik
}

pub(crate) fn dane_obrazu(t: &str) -> bool {
    if !t.starts_with("data:") {
        return false;
    }
    let pierwsze: String = t.chars().take(80).collect();
    pierwsze.contains(";base64,")
}

fn maskuj_strukture_json(x: &Json, s: &Sejf, zmienione: &mut bool) -> Json {
    match x {
        Json::Str(t) => {
            if dane_obrazu(t) {
                return x.clone();
            }
            let a = maskuj_wartosci(t, s, false);
            let b = maskuj_wzorce(&a, false);
            if b.as_str() != t.as_str() {
                *zmienione = true;
            }
            Json::Str(b)
        }
        Json::Object(pary) => {
            let typ_obrazu = pary
                .iter()
                .find(|p| p.0.as_str() == "type")
                .and_then(|(_, v)| match v {
                    Json::Str(s) => Some(s.as_str()),
                    _ => None,
                })
                .is_some_and(|t| matches!(t, "image_url" | "image" | "input_image"));
            let ma_text = pary.iter().any(|p| p.0.as_str() == "text");
            if typ_obrazu && !ma_text {
                return x.clone();
            }
            Json::Object(
                pary.iter()
                    .map(|(k, v)| (k.clone(), maskuj_strukture_json(v, s, zmienione)))
                    .collect(),
            )
        }
        Json::Array(lista) => Json::Array(lista.iter().map(|v| maskuj_strukture_json(v, s, zmienione)).collect()),
        other => other.clone(),
    }
}

const UKRYTE_PO_AWARII: &str = "[ukryte: maskowanie nie powiodło się]";

/// Tekst wyniku bez wartości kluczy i bez znanych wzorców; tekst JSON zostaje poprawnym JSON-em.
/// Po awarii maskowania cały tekst znika: oryginał nigdy nie wraca.
pub fn maskuj_tekst(tekst: &str, s: Option<&Sejf>) -> String {
    if tekst.is_empty() || dane_obrazu(tekst) {
        return tekst.to_owned();
    }
    if maskowane_zawiera(tekst) {
        return tekst.to_owned();
    }
    let s = match s {
        Some(s) => s,
        None => sejf(),
    };
    let dane: Option<Json> = {
        let pierwszy = tekst.trim_start_matches(system::py_isspace).chars().next();
        if matches!(pierwszy, Some('{') | Some('[')) {
            json_loads(tekst)
        } else {
            None
        }
    };
    let json_tekst = dane.is_some();
    let odswiez_ok = bez_paniki(|| s.odswiez()).is_some();
    if !odswiez_ok {
        ostrzez("jarvo-zgody: sejf kluczy nieczytelny (panic); zostają wczytane wartości i wzorce");
    }
    let ukryty = || {
        ostrzez("jarvo-zgody: maskowanie nie powiodło się (panic); ukrywam cały tekst");
        UKRYTE_PO_AWARII.to_owned()
    };
    if odswiez_ok && let Some(dane_ref) = dane.as_ref().filter(|_| tekst.contains(";base64,")) {
        let nowy = bez_paniki(|| {
            let mut zmienione = false;
            let nowy = maskuj_strukture_json(dane_ref, s, &mut zmienione);
            if !zmienione {
                return tekst.to_owned();
            }
            let wynik = json_dumps(&nowy, false);
            if wynik.as_str() != tekst {
                maskowane_dodaj(&wynik);
            }
            wynik
        });
        return nowy.unwrap_or_else(ukryty);
    }
    let Some(mut wynik) = bez_paniki(|| maskuj_wzorce(&maskuj_wartosci(tekst, s, json_tekst), json_tekst)) else {
        return ukryty();
    };
    let popsuty = json_tekst && wynik.as_str() != tekst && json_loads(&wynik).is_none();
    if let Some(dane_ref) = dane.as_ref().filter(|_| popsuty) {
        let nowy = bez_paniki(|| {
            let mut zmienione = false;
            let nowy = maskuj_strukture_json(dane_ref, s, &mut zmienione);
            json_dumps(&nowy, false)
        });
        if let Some(nowy) = nowy {
            wynik = nowy;
        }
    }
    if wynik.as_str() != tekst {
        maskowane_dodaj(&wynik);
    }
    wynik
}

/// Struktura wyniku narzędzia (słownik, lista) z zamaskowanymi tekstami.
pub(crate) fn maskuj_strukture(x: &Value, s: &Sejf) -> Value {
    match x {
        Value::String(t) => {
            if dane_obrazu(t) {
                return x.clone();
            }
            let a = maskuj_wartosci(t, s, false);
            Value::String(maskuj_wzorce(&a, false))
        }
        Value::Object(map) => {
            let typ_obrazu = map
                .get("type")
                .and_then(|v| match v {
                    Value::String(t) => Some(t.as_str()),
                    _ => None,
                })
                .is_some_and(|t| matches!(t, "image_url" | "image" | "input_image"));
            if typ_obrazu && !map.contains_key("text") {
                return x.clone();
            }
            let mut nowa = Map::new();
            for (k, v) in map {
                nowa.insert(k.clone(), maskuj_strukture(v, s));
            }
            Value::Object(nowa)
        }
        Value::Array(a) => Value::Array(a.iter().map(|v| maskuj_strukture(v, s)).collect()),
        other => other.clone(),
    }
}

/// Wynik narzędzia (napis, koperta _multimodal, lista części) z zamaskowanymi tekstami.
pub fn maskuj_wynik(wynik: &Value) -> Value {
    let maskuj = || match wynik {
        Value::String(s) => Value::String(maskuj_tekst(s, None)),
        Value::Array(_) | Value::Object(_) => {
            let s = sejf();
            if bez_paniki(|| s.odswiez()).is_none() {
                ostrzez("jarvo-zgody: sejf kluczy nieczytelny (panic)");
            }
            maskuj_strukture(wynik, s)
        }
        other => other.clone(),
    };
    match bez_paniki(maskuj) {
        Some(wynik) => wynik,
        None => {
            ostrzez("jarvo-zgody: maskowanie wyniku nie powiodło się (panic)");
            maskuj_awaryjnie(wynik)
        }
    }
}

/// Po awarii maskowania całości: każdy napis osobno, a napis, którego i tak nie da się zamaskować, znika.
/// Oryginał nigdy nie wraca do modelu.
fn maskuj_awaryjnie(wynik: &Value) -> Value {
    match wynik {
        Value::String(t) => Value::String(
            bez_paniki(|| maskuj_wzorce(&maskuj_wartosci(t, sejf(), false), false))
                .unwrap_or_else(|| UKRYTE_PO_AWARII.to_owned()),
        ),
        Value::Array(a) => a.iter().map(maskuj_awaryjnie).collect(),
        Value::Object(m) => Value::Object(m.iter().map(|(k, v)| (k.clone(), maskuj_awaryjnie(v))).collect()),
        inne => inne.clone(),
    }
}

/// Hak transform_tool_result: zamaskowany wynik albo None.
pub(crate) fn hak_wyniku(_tool_name: &str, result: &Value) -> Option<String> {
    let Value::String(s) = result else {
        return None;
    };
    if s.is_empty() {
        return None;
    }
    match maskuj_wynik(result) {
        Value::String(nowy) if nowy.as_str() != s.as_str() => Some(nowy),
        _ => None,
    }
}

/// Hak transform_terminal_output: zamaskowane wyjście albo None.
pub(crate) fn hak_terminala(_command: &str, output: &Value) -> Option<String> {
    let Value::String(s) = output else {
        return None;
    };
    if s.is_empty() {
        return None;
    }
    match maskuj_wynik(output) {
        Value::String(nowy) if nowy.as_str() != s.as_str() => Some(nowy),
        _ => None,
    }
}

/// Middleware tool_execution: maskuje wynik, zanim zobaczą go haki innych wtyczek.
pub(crate) fn middleware<F>(_tool_name: &str, args: &Value, next_call: F) -> Value
where
    F: FnOnce(&Value) -> Value,
{
    maskuj_wynik(&next_call(args))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn awaria_maskowania_nie_oddaje_oryginalu() {
        // pierwsze wczytanie sejfu, żeby kolejne nie naprawiło tablicy
        let _ = bez_paniki(|| sejf().odswiez());
        // uszkodzona tablica igieł: maskowanie wartości z sejfu kończy się paniką
        {
            let mut stan = zablokuj(&sejf().stan);
            stan.teksty = vec![("abcdef".to_owned(), "[ukryte]".to_owned(), true)];
            stan.tab = vec![0; 1 << 16];
            stan.next = Vec::new();
        }
        let klucz = format!("sk-proj-{}", "A1b2".repeat(10));
        let tekst = format!("abcdef klucz {klucz}");
        for wynik in [
            serde_json::json!({"a": [{"b": tekst}], "n": 1}),
            Value::String(tekst.clone()),
            Value::String(serde_json::json!({"b": tekst}).to_string()),
            Value::String(serde_json::json!({"b": tekst, "o": "data:image/png;base64,AAAA"}).to_string()),
        ] {
            let po = maskuj_wynik(&wynik);
            assert_eq!(po["n"], wynik["n"]);
            let po = po.to_string();
            assert!(!po.contains(&klucz) && !po.contains("abcdef"), "{po}");
            assert!(po.contains("[ukryte: maskowanie nie powiodło się]"), "{po}");
        }
    }
}
