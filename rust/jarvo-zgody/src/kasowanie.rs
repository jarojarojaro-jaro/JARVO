//! Strażnik kasowania i strażnik pracowników kart: port `zgody/plugin/__init__.py` (c69cbc2b),
//! wiersze 1866-2523 oraz 2692-3169. Decyzje, kolejność i teksty jak w Pythonie; AST Pythona
//! obsługuje `crate::python::kasowania_pythona`, a my udostępniamy `zabijanie_pid` i `zagniezdzone_polecenie`.

use crate::powloka::{CHRONIONE_PLIKI, MAX_DOPASOWAN, PLIKI_INSTRUKCJI, URZADZENIA_PUSTE};
use std::collections::{HashMap, HashSet, VecDeque};
use std::path::Path;
use std::sync::{LazyLock, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine;
use base64::alphabet;
use base64::engine::{DecodePaddingMode, GeneralPurpose, GeneralPurposeConfig};
use fancy_regex::Regex as FancyRegex;
use serde_json::Value;

use crate::powloka::{
    Arg, Jezyk, PRZECINEK, Polecenie, Slowo, analizuj_kod, glob_znak, odglob_znak, opcje, plaski, sciezki_celu,
};
use crate::sciezki::{Miejsca, klucz, poczatek, pokaz, realna, skladnik, skladniki, wewnatrz};

// Stałe z sekcji strażnika kasowania (i początek pliku Pythona potrzebny w tej części).
const WYNIKI_BUDOWANIA: &[&str] = &[
    "node_modules",
    "dist",
    "build",
    ".svelte-kit",
    "__pycache__",
    ".next",
    ".nuxt",
    ".turbo",
    ".parcel-cache",
    ".pytest_cache",
    ".mypy_cache",
    ".ruff_cache",
    ".tox",
    ".nox",
    "coverage",
    "htmlcov",
    "target",
    ".gradle",
    ".venv",
    "venv",
    ".cache",
];
/// Tyle najwyżej trwa szukanie repozytorium w katalogu do skasowania; niesprawdzony do końca katalog nie idzie do kosza.
const SKAN_CZAS: Duration = Duration::from_secs(3);
pub(crate) const MAX_ZAGNIEZDZEN: usize = 4;
/// Ile następnych słów zabiera opcja powłoki (`-o pipefail`, `-euo pipefail`, `--rcfile plik`).
fn wartosci_opcji_powloki(opcja: &str) -> usize {
    match opcja {
        "--rcfile" | "--init-file" => 1,
        o if o.starts_with("--") => 0,
        o => o.chars().filter(|z| matches!(z, 'o' | 'O')).count(),
    }
}

/// Skąd powłoka bierze kod do wykonania.
pub(crate) enum KodPowloki<'a> {
    /// `bash -c kod`
    Argument(&'a Arg),
    /// `bash <<EOF`, a także `bash -s argument <<EOF`
    Wejscie,
    /// `bash plik.sh`: strażnik go nie czyta.
    Skrypt,
}

pub(crate) fn kod_powloki(argi: &[Arg]) -> KodPowloki<'_> {
    let mut z_wejscia = false;
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        let t = a.plaski().unwrap_or_default();
        if !t.starts_with(['-', '+']) {
            // po `-s` zwykłe słowo to parametr skryptu, a nie jego plik
            return if z_wejscia {
                KodPowloki::Wejscie
            } else {
                KodPowloki::Skrypt
            };
        }
        let wartosci = wartosci_opcji_powloki(&t);
        if t.starts_with('-') && !t.starts_with("--") {
            if t.contains('c') {
                return argi
                    .get(i + 1 + wartosci)
                    .map_or(KodPowloki::Skrypt, KodPowloki::Argument);
            }
            z_wejscia = z_wejscia || t.contains('s');
        }
        i += 1 + wartosci;
    }
    KodPowloki::Wejscie
}

pub(crate) const POWLOKI: &[&str] = &["sh", "bash", "zsh", "dash", "ksh", "ash", "mksh", "yash"];
const KASUJACE_PROGRAMY: &[&str] = &["rm", "shred", "unlink"];
const ZABIJAJACE: &[&str] = &["kill", "pkill", "killall"];
/// Kasowanie w PowerShellu (`Remove-Item` i skróty) i w cmd (`del`, `rd`).
const KASUJACE_WINDOWS: &[&str] = &["remove-item", "del", "erase", "rd"];
const ZABIJAJACE_WINDOWS: &[&str] = &["taskkill", "stop-process", "spps"];
const URUCHAMIACZE: &[&str] = &["uv", "poetry", "pipenv", "pdm", "rye", "hatch"];
const URUCHAMIACZE_Z_WARTOSCIA: &[&str] = &[
    "--with",
    "--python",
    "-p",
    "--directory",
    "-C",
    "--project",
    "-P",
    "--package",
    "--extra",
    "--group",
    "--env-file",
    "--index",
    "-e",
    "--env",
];
const FIND_NAZWY: &[&str] = &[
    "-name",
    "-iname",
    "-path",
    "-ipath",
    "-wholename",
    "-iwholename",
    "-regex",
    "-iregex",
    "-lname",
    "-ilname",
];
const FIND_FILTRY: &[&str] = &[
    "-newer",
    "-anewer",
    "-cnewer",
    "-mtime",
    "-mmin",
    "-atime",
    "-amin",
    "-ctime",
    "-cmin",
    "-size",
    "-user",
    "-group",
    "-uid",
    "-gid",
    "-perm",
    "-links",
    "-inum",
    "-samefile",
    "-used",
    "-newermt",
    "-newerct",
    "-newerat",
    "-fstype",
];
const FIND_FILTRY_BEZ_WARTOSCI: &[&str] = &["-empty", "-nouser", "-nogroup", "-executable", "-readable", "-writable"];
const FIND_Z_WARTOSCIA: &[&str] = &[
    "-maxdepth",
    "-mindepth",
    "-type",
    "-xtype",
    "-printf",
    "-fprint",
    "-fprintf",
    "-fprint0",
    "-fls",
    "-regextype",
    "-D",
];
const RSYNC_Z_WARTOSCIA: &[&str] = &[
    "-e",
    "--rsh",
    "--rsync-path",
    "--exclude",
    "--include",
    "--filter",
    "-f",
    "--files-from",
    "--exclude-from",
    "--include-from",
    "--link-dest",
    "--compare-dest",
    "--copy-dest",
    "--backup-dir",
    "--suffix",
    "--chmod",
    "--chown",
    "--usermap",
    "--groupmap",
    "--log-file",
    "--log-file-format",
    "--partial-dir",
    "--temp-dir",
    "-T",
    "--timeout",
    "--contimeout",
    "--port",
    "--password-file",
    "--bwlimit",
    "--max-size",
    "--min-size",
    "--max-delete",
    "--out-format",
    "--info",
    "--debug",
    "-B",
    "--block-size",
    "-M",
    "--remote-option",
    "--iconv",
    "--checksum-choice",
    "--compress-choice",
    "--compress-level",
    "--skip-compress",
    "--modify-window",
    "--sockopts",
    "--outbuf",
    "--stop-after",
    "--stop-at",
    "--write-batch",
    "--only-write-batch",
    "--read-batch",
    "--protocol",
    "--address",
    "--checksum-seed",
    "--copy-as",
    "--early-input",
];
const PKILL_Z_WARTOSCIA_PKILL: &str = "sugGPtFrq";
const PKILL_Z_WARTOSCIA_KILLALL: &str = "suoynZ";
const PKILL_DLUGIE_Z_WARTOSCIA: &[&str] = &[
    "--signal",
    "--session",
    "--euid",
    "--uid",
    "--group",
    "--parent",
    "--pgroup",
    "--terminal",
    "--pidfile",
    "--ns",
    "--nslist",
    "--runstates",
    "--queue",
    "--user",
    "--older-than",
    "--younger-than",
    "--context",
    "--cgroup",
    "--env",
];

pub(crate) const PY_POWLOKA: &[&str] = &[
    "system",
    "popen",
    "run",
    "call",
    "check_call",
    "check_output",
    "Popen",
    "getoutput",
    "getstatusoutput",
];

#[derive(Clone, Debug, Default)]
pub(crate) struct Kasowanie {
    pub forma: String,
    pub rodzaj: String,
    pub sciezki: Option<Vec<String>>,
    pub pokaz: String,
    pub rekurencyjne: bool,
    pub wymuszone: bool,
    pub pusto: bool,
    pub uwaga: String,
    pub karta: String,
}

#[derive(Clone, Debug, Default)]
pub(crate) struct Krytyczne {
    pub cale: Vec<(String, String)>,
    pub wnetrze: Vec<(String, String)>,
    pub jarvo: Vec<(String, String)>,
    pub robocze: Vec<String>,
    pub jednorazowe: Vec<String>,
    pub konfig_k: Option<String>,
    pub robocze_plikow: Vec<String>,
}

#[derive(Clone, Debug, Default)]
struct Proces {
    pid: i64,
    ppid: i64,
    pgid: i64,
    nazwa: String,
    polecenie: String,
    program: String,
    karta: String,
}

fn nowe_kasowanie(
    forma: &str,
    rodzaj: &str,
    sciezki: Option<Vec<String>>,
    pokaz: &str,
    rekurencyjne: bool,
    wymuszone: bool,
    pusto: bool,
) -> Kasowanie {
    Kasowanie {
        forma: forma.to_string(),
        rodzaj: rodzaj.to_string(),
        sciezki,
        pokaz: pokaz.to_string(),
        rekurencyjne,
        wymuszone,
        pusto,
        uwaga: String::new(),
        karta: String::new(),
    }
}

fn przyciete(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

// ------------------------------------------------------------------------------------------------ wyrażenia

fn regex_kasujace() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(
            r#"(?<![\w.-])(?:rm|shred|unlink|truncate|wipefs|mkfs(?:\.\w+)?|rmtree|removedirs|rm_rf|rmSync)(?![\w-])|(?<![\w-])-delete\b|--del(?:ete)?\b|\bgit\b[^\n]*?\b(?:clean|reset|push)\b|\bdd\b[^\n]*?\bof=|(?i:\bRemove-Item\b|\b(?:rd|rmdir|del|erase)\s+//?[sqf]\b|(?<![\w./\\-])(?:rd|rmdir|del|erase)//?[sqf]\b)"#,
        )
        .expect("regex KASUJACE_RE")
    });
    &R
}

fn regex_obce_kasowanie() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(
            r#"(?:\.(?:rmSync|rmdirSync|rm|rmdir)\b|\brimraf(?:\.sync)?|\bFileUtils\.(?:rm_rf|rm_r|remove_dir|remove_entry(?:_secure)?)|\brmtree|\bremove_tree|\bDeno\.remove)\s*\(?\s*(?:(['"])([^'"\n]*)\1)?"#,
        )
        .expect("regex OBCE_KASOWANIE")
    });
    &R
}

fn regex_python() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        // Python `re.match` z `$` dopuszcza jeden końcowy `\n`.
        FancyRegex::new(r"^(?:python|pypy|py)(?:\d+(?:\.\d+)*)?w?\n?$").expect("regex PYTHON")
    });
    &R
}

fn regex_formatujace() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        // Python `re.match` z `$` dopuszcza jeden końcowy `\n`.
        FancyRegex::new(r"^(?:mkfs(?:\..+)?|mke2fs|mkswap|wipefs|blkdiscard|mkntfs|mkdosfs|newfs(?:_.+)?)\n?$")
            .expect("regex FORMATUJACE")
    });
    &R
}

fn regex_przypisanie() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"^([A-Za-z_][A-Za-z0-9_]*)\+?=").expect("regex PRZYPISANIE"));
    &R
}

fn regex_sygnal() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(
            r"^(?:(?:SIG)?(?:HUP|INT|QUIT|ILL|TRAP|ABRT|IOT|BUS|FPE|KILL|USR1|SEGV|USR2|PIPE|ALRM|TERM|STKFLT|CHLD|CONT|STOP|TSTP|TTIN|TTOU|URG|XCPU|XFSZ|VTALRM|PROF|WINCH|IO|POLL|PWR|SYS|RTMIN(?:\+\d+)?|RTMAX(?:-\d+)?)|\d+)$",
        )
        .expect("regex SYGNAL")
    });
    &R
}

#[cfg(not(windows))]
fn regex_karta_pracownika() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"\bwork kanban task\s+(\S+)").expect("regex KARTA_PRACOWNIKA"));
    &R
}

fn regex_slowa_pracownika() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| {
        FancyRegex::new(r"(?i)kanban|hermes|\bt_[0-9a-f]{8}\b|\$\{?PPID\b|getppid").expect("regex SLOWA_PRACOWNIKA")
    });
    &R
}

fn regex_delete_file() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"(?m)^\*\*\*\s*Delete\s+File:\s*(.+?)\s*$").expect("regex Delete File"));
    &R
}

fn regex_tee_a() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^-[a-z]*a[a-z]*$").expect("regex tee -a"));
    &R
}

fn regex_python_c() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^-[a-zA-Z]*c$").expect("regex python -c"));
    &R
}

fn regex_inne_e() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^-[a-zA-Z]*[eE]$").expect("regex inne -e"));
    &R
}

fn regex_zero() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^0+[a-zA-Z]*$").expect("regex zero"));
    &R
}

fn regex_find_rek() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"^(?:-[a-zA-Z]*[rR][a-zA-Z]*|--recursive)$").expect("regex find rek"));
    &R
}

fn regex_kill_pid() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^-?\d+$").expect("regex kill pid"));
    &R
}

fn regex_rsync_host() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^[^/\\]*:").expect("regex rsync host"));
    &R
}

fn regex_rsync_drive() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(r"^[A-Za-z]:[\\/]").expect("regex rsync drive"));
    &R
}

// ------------------------------------------------------------------------------------------------ pomocnicze ścieżki

fn k_realny(s: &str) -> Option<String> {
    if s.is_empty() {
        return None;
    }
    realna(s, None, false, None).map(|r| klucz(&r))
}

fn dodaj_do(lista: &mut Vec<(String, String)>, sciezka: Option<&str>, opis: &str) {
    if let Some(k) = sciezka.and_then(k_realny)
        && !lista.iter().any(|(x, _)| x == &k)
    {
        lista.push((k, opis.to_string()));
    }
}

fn dodaj_path(lista: &mut Vec<(String, String)>, p: &Path, opis: &str) {
    let s = p.to_string_lossy();
    let s_ref: &str = s.as_ref();
    dodaj_do(lista, Some(s_ref), opis);
}

#[cfg(windows)]
fn basename_py(s: &str) -> String {
    match s.rfind(['/', '\\']) {
        Some(i) => s[i + 1..].to_string(),
        None => s.to_string(),
    }
}

#[cfg(not(windows))]
fn basename_py(s: &str) -> String {
    match s.rfind('/') {
        Some(i) => s[i + 1..].to_string(),
        None => s.to_string(),
    }
}

#[cfg(windows)]
fn dirname_py(s: &str) -> String {
    if s.is_empty() {
        return String::new();
    }
    match Path::new(s).parent() {
        Some(p) => p.to_string_lossy().to_string(),
        None => s.to_string(),
    }
}

#[cfg(not(windows))]
fn dirname_py(s: &str) -> String {
    match s.rfind('/') {
        None => String::new(),
        Some(i) => {
            let head = &s[..=i];
            if !head.is_empty() && !head.chars().all(|c| c == '/') {
                head.trim_end_matches('/').to_string()
            } else {
                head.to_string()
            }
        }
    }
}

#[cfg(unix)]
fn pwd_home() -> Option<String> {
    use std::ffi::CStr;
    // SAFETY: getpwuid zwraca wskaźnik do statycznego wpisu; czytamy z niego pw_dir od razu, bez zapisu.
    unsafe {
        let pw = libc::getpwuid(libc::getuid());
        if pw.is_null() {
            return None;
        }
        let dir = (*pw).pw_dir;
        if dir.is_null() {
            return None;
        }
        Some(CStr::from_ptr(dir).to_string_lossy().into_owned())
    }
}

#[cfg(windows)]
fn expanduser_tilde() -> String {
    if let Ok(v) = std::env::var("USERPROFILE") {
        return if v.is_empty() { "~".to_string() } else { v };
    }
    if let Ok(hp) = std::env::var("HOMEPATH") {
        let drive = std::env::var("HOMEDRIVE").unwrap_or_default();
        let joined = Path::new(drive.as_str())
            .join(hp.as_str())
            .to_string_lossy()
            .to_string();
        return if joined.is_empty() { "~".to_string() } else { joined };
    }
    "~".to_string()
}

#[cfg(not(windows))]
fn expanduser_tilde() -> String {
    match std::env::var("HOME") {
        Ok(h) => {
            if h.is_empty() {
                "~".to_string()
            } else {
                h
            }
        }
        Err(_) => {
            #[cfg(unix)]
            {
                if let Some(h) = pwd_home()
                    && !h.is_empty()
                {
                    return h;
                }
            }
            "~".to_string()
        }
    }
}

#[cfg(unix)]
fn dir_writable(p: &Path) -> bool {
    use std::ffi::CString;
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: `c` to poprawny napis zakończony zerem; access tylko go czyta.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn dir_writable(p: &Path) -> bool {
    p.is_dir()
}

fn tempdir_py() -> String {
    static TD: LazyLock<String> = LazyLock::new(oblicz_tempdir);
    TD.clone()
}

fn oblicz_tempdir() -> String {
    let mut kandydaci: Vec<String> = Vec::new();
    for nazwa in ["TMPDIR", "TEMP", "TMP"] {
        if let Ok(v) = std::env::var(nazwa)
            && !v.is_empty()
        {
            kandydaci.push(v);
        }
    }
    if cfg!(windows) {
        if let Ok(root) = std::env::var("SYSTEMROOT")
            && !root.is_empty()
        {
            kandydaci.push(Path::new(root.as_str()).join("Temp").to_string_lossy().to_string());
        }
        for p in ["c:\\temp", "c:\\tmp", "\\temp", "\\tmp"] {
            kandydaci.push(p.to_string());
        }
    } else {
        for p in ["/tmp", "/var/tmp", "/usr/tmp"] {
            kandydaci.push(p.to_string());
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        kandydaci.push(cwd.to_string_lossy().to_string());
    }
    for d in &kandydaci {
        let p = Path::new(d.as_str());
        if p.is_dir() && dir_writable(p) {
            return d.clone();
        }
    }
    std::env::temp_dir().to_string_lossy().to_string()
}

pub(crate) fn domy() -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    let kandydaci = [
        crate::kontekst::dom(),
        expanduser_tilde(),
        std::env::var("HOME").unwrap_or_default(),
        std::env::var("USERPROFILE").unwrap_or_default(),
    ];
    for d in kandydaci {
        if d.is_empty() {
            continue;
        }
        if let Some(r) = realna(&d, None, false, None)
            && !wynik.contains(&r)
        {
            wynik.push(r);
        }
    }
    wynik
}

pub(crate) fn tymczasowe() -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    let kandydaci = [
        tempdir_py(),
        std::env::var("TMPDIR").unwrap_or_default(),
        "/tmp".to_string(),
        "/var/tmp".to_string(),
    ];
    for d in kandydaci {
        if d.is_empty() {
            continue;
        }
        if let Some(r) = realna(&d, None, false, None)
            && Path::new(r.as_str()).is_dir()
            && !wynik.contains(&r)
        {
            wynik.push(r);
        }
    }
    wynik
}

fn krytyczne(m: &Miejsca) -> Krytyczne {
    let mut cale: Vec<(String, String)> = Vec::new();
    let mut wnetrze: Vec<(String, String)> = Vec::new();
    let mut jarvo: Vec<(String, String)> = Vec::new();

    for d in domy() {
        dodaj_do(&mut cale, Some(d.as_str()), "katalog domowy");
        for nazwa in ["dev", "strony", "jarvo-testy"] {
            let p = Path::new(d.as_str()).join(nazwa);
            dodaj_path(&mut cale, &p, &format!("~/{nazwa}"));
        }
        for nazwa in [".ssh", ".config", ".phoneuse"] {
            let p = Path::new(d.as_str()).join(nazwa);
            dodaj_path(&mut wnetrze, &p, &format!("~/{nazwa}"));
        }
        for p in [
            Path::new(d.as_str()).join(".local").join("share").join("jarvo"),
            Path::new(d.as_str()).join(".jarvo"),
        ] {
            dodaj_path(&mut jarvo, &p, "dane Jarva");
        }
    }
    if let Ok(local) = std::env::var("LOCALAPPDATA")
        && !local.is_empty()
    {
        let p = Path::new(local.as_str()).join("Jarvo");
        dodaj_path(&mut jarvo, &p, "dane Jarva");
    }
    let home = crate::kontekst::hermes_home();
    let korzen = crate::sciezki::korzen_danych(&home);
    for sciezka in [
        Some(home.to_string_lossy().to_string()),
        Some(korzen.to_string_lossy().to_string()),
        std::env::var("JARVO_ROOT").ok(),
        std::env::var("HERMES_SRC").ok(),
    ] {
        dodaj_do(&mut jarvo, sciezka.as_deref(), "dane Jarva");
    }
    let ws = korzen.join("jarvo").join("workspaces");
    dodaj_do(&mut cale, Some(m.wiedza.as_str()), "skarbiec wiedzy");
    dodaj_do(&mut cale, Some(m.misje.as_str()), "misje");
    dodaj_path(&mut cale, &ws, "katalogi robocze kart");

    let jarvo_klucze: Vec<String> = jarvo.iter().map(|(r, _)| r.clone()).collect();
    for r in jarvo_klucze {
        for dane in [
            Path::new(r.as_str()).join("dane").join("jarvo"),
            Path::new(r.as_str()).join("jarvo"),
        ] {
            for (nazwa, opis) in [
                ("knowledge", "skarbiec wiedzy"),
                ("missions", "misje"),
                ("workspaces", "katalogi robocze kart"),
            ] {
                let p = dane.join(nazwa);
                if p.is_dir() {
                    dodaj_path(&mut cale, &p, opis);
                }
            }
        }
    }
    let robocze: Vec<String> = cale
        .iter()
        .filter(|(k, _)| jarvo.iter().any(|(j, _)| wewnatrz(k, j)))
        .map(|(k, _)| k.clone())
        .collect();
    let mut jednorazowe: Vec<String> = tymczasowe().iter().filter_map(|t| k_realny(t)).collect();
    jednorazowe.extend(
        cale.iter()
            .filter(|(_, opis)| opis.as_str() == "katalogi robocze kart")
            .map(|(k, _)| k.clone()),
    );
    let mut robocze_plikow = robocze.clone();
    robocze_plikow.extend(m.robocze.iter().cloned());
    Krytyczne {
        cale,
        wnetrze,
        jarvo,
        robocze,
        jednorazowe,
        konfig_k: m.konfig_k.clone(),
        robocze_plikow,
    }
}

fn korzen_repo(p: &str) -> Option<String> {
    let mut d = p.to_string();
    for _ in 0..64 {
        let baza = Path::new(d.as_str());
        if std::fs::symlink_metadata(baza.join(".git")).is_ok() {
            return Some(d);
        }
        if std::fs::metadata(baza.join("HEAD"))
            .map(|m| m.is_file())
            .unwrap_or(false)
            && baza.join("objects").is_dir()
        {
            return Some(d);
        }
        let wyzej = dirname_py(&d);
        if wyzej == d {
            return None;
        }
        d = wyzej;
    }
    None
}

/// Pierwsze repozytorium git w katalogu; `Err`, gdy do `termin` nie dało się przejrzeć całości.
fn repo_w_srodku(katalog: &str, termin: Instant) -> Result<Option<String>, ()> {
    let mut kolejka: VecDeque<String> = VecDeque::from([katalog.to_string()]);
    while let Some(d) = kolejka.pop_front() {
        if Instant::now() >= termin {
            return Err(());
        }
        let wpisy: Vec<std::fs::DirEntry> = match std::fs::read_dir(d.as_str()) {
            Ok(rd) => rd.filter_map(Result::ok).collect(),
            Err(_) => continue,
        };
        if wpisy
            .iter()
            .any(|e| e.file_name().to_string_lossy().into_owned() == ".git")
        {
            return Ok(Some(d));
        }
        for e in wpisy {
            let name = e.file_name();
            let name = name.to_string_lossy();
            let name_str: &str = name.as_ref();
            if WYNIKI_BUDOWANIA.contains(&name_str) {
                continue;
            }
            let ft = match e.file_type() {
                Ok(ft) => ft,
                Err(_) => continue,
            };
            if !ft.is_dir() {
                continue;
            }
            kolejka.push_back(e.path().to_string_lossy().to_string());
        }
    }
    Ok(None)
}

pub(crate) fn nazwa_programu(nazwa: &str) -> String {
    let prog = nazwa.rsplit(['/', '\\']).next().unwrap_or("").to_lowercase();
    for rozsz in [".exe", ".cmd", ".bat", ".com"] {
        if prog.ends_with(rozsz) && prog.chars().count() > rozsz.chars().count() {
            return prog[..prog.len() - rozsz.len()].to_string();
        }
    }
    prog
}

fn caly_wzor(s: &str) -> bool {
    let mut t = s;
    if let Some(rest) = t.strip_prefix('.') {
        t = rest;
    }
    let first = t.chars().take_while(|c| *c == '\u{e000}' || *c == '\u{e001}').count();
    if first == 0 {
        return false;
    }
    let rest: String = t.chars().skip(first).collect();
    if rest.is_empty() {
        return true;
    }
    let rest = match rest.strip_prefix('.') {
        Some(r) => r,
        None => return false,
    };
    !rest.is_empty() && rest.chars().all(|c| c == '\u{e000}' || c == '\u{e001}')
}

fn caly_glob(tekst: &str) -> bool {
    let skl: Vec<&str> = tekst.split(['/', '\\']).filter(|s| !s.is_empty()).collect();
    let idx = skl
        .iter()
        .position(|c| c.chars().any(|ch| matches!(ch, '\u{e000}' | '\u{e001}' | '\u{e002}')));
    match idx {
        Some(i) if i == skl.len() - 1 => caly_wzor(skl[i]),
        _ => false,
    }
}

fn lacze(plaski: &str, cwd: Option<&str>, dom: &str) -> Option<String> {
    let bez = plaski.trim_end_matches(['/', '\\']);
    let nazwa = basename_py(bez);
    if nazwa.is_empty() || nazwa == "." || nazwa == ".." {
        return None;
    }
    let mut rodzic_arg = dirname_py(bez);
    if rodzic_arg.is_empty() {
        rodzic_arg = ".".to_string();
    }
    let rodzic = realna(&rodzic_arg, cwd, true, Some(dom))?;
    let sciezka = Path::new(rodzic.as_str()).join(nazwa.as_str());
    let jest_lacze = std::fs::symlink_metadata(&sciezka)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false);
    if jest_lacze {
        Some(sciezka.to_string_lossy().to_string())
    } else {
        None
    }
}

// ------------------------------------------------------------------------------------------------ cele kasowania

#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct FlagiCelu {
    pub rekurencyjne: bool,
    pub wymuszone: bool,
    pub pusto: bool,
}

impl FlagiCelu {
    pub(crate) const fn nowe(rekurencyjne: bool, wymuszone: bool, pusto: bool) -> Self {
        Self {
            rekurencyjne,
            wymuszone,
            pusto,
        }
    }
}

pub(crate) fn dodaj_cel(
    wynik: &mut Vec<Kasowanie>,
    arg: &Arg,
    cwd: Option<&str>,
    dom: &str,
    forma: &str,
    rodzaj: &str,
    flagi: FlagiCelu,
) {
    let FlagiCelu {
        rekurencyjne: rek,
        wymuszone: wym,
        pusto,
    } = flagi;
    let t = match &arg.tekst {
        None => {
            wynik.push(nowe_kasowanie(forma, rodzaj, None, &arg.pokaz, rek, wym, pusto));
            return;
        }
        Some(t) => t,
    };
    if t.is_empty() || URZADZENIA_PUSTE.contains(&t.as_str()) {
        return;
    }
    if t.chars().any(|ch| matches!(ch, '\u{e000}' | '\u{e001}' | '\u{e002}')) {
        let sc = sciezki_celu(t, cwd, dom);
        let sc = match sc {
            None => {
                wynik.push(nowe_kasowanie(forma, rodzaj, None, &arg.pokaz, rek, wym, pusto));
                return;
            }
            Some(sc) => sc,
        };
        if sc.is_empty() {
            return;
        }
        let baza = sc[0].clone();
        let trafienia: Vec<String> = sc[1..].to_vec();
        if (rodzaj == "usun" || rodzaj == "zawartosc" || rodzaj == "filtr")
            && (caly_glob(t) || trafienia.len() >= MAX_DOPASOWAN)
        {
            wynik.push(nowe_kasowanie(
                forma,
                "zawartosc",
                Some(vec![baza]),
                &arg.pokaz,
                true,
                wym,
                false,
            ));
        }
        if !trafienia.is_empty() {
            wynik.push(nowe_kasowanie(
                forma,
                rodzaj,
                Some(trafienia),
                &arg.pokaz,
                rek,
                wym,
                pusto,
            ));
        }
        return;
    }
    let plaski_arg = arg.plaski().unwrap_or_default();
    if (rodzaj == "usun" || rodzaj == "plik")
        && !(plaski_arg.ends_with('/') || plaski_arg.ends_with('\\'))
        && let Some(l) = lacze(&plaski_arg, cwd, dom)
    {
        wynik.push(nowe_kasowanie(
            forma,
            "plik",
            Some(vec![l]),
            &arg.pokaz,
            false,
            false,
            false,
        ));
        return;
    }
    let r = realna(&plaski_arg, cwd, true, Some(dom));
    wynik.push(nowe_kasowanie(
        forma,
        rodzaj,
        r.map(|x| vec![x]),
        &arg.pokaz,
        rek,
        wym,
        pusto,
    ));
}

pub(crate) fn kasowanie_nierozebrane(tekst: &str, powod: &str, wynik: &mut Vec<Kasowanie>) {
    if regex_kasujace().is_match(tekst).unwrap_or(false) {
        wynik.push(Kasowanie {
            forma: "kasowanie".to_string(),
            rodzaj: "usun".to_string(),
            sciezki: None,
            pokaz: poczatek(tekst, 80),
            rekurencyjne: true,
            wymuszone: true,
            pusto: false,
            uwaga: format!("{powod}, a widać w nim kasowanie"),
            karta: String::new(),
        });
    }
}

pub(crate) fn zagniezdzone_polecenie(
    tekst: &str,
    jezyk: Jezyk,
    cwd: Option<&str>,
    dom: &str,
    wynik: &mut Vec<Kasowanie>,
    glebokosc: usize,
) {
    if glebokosc >= MAX_ZAGNIEZDZEN {
        kasowanie_nierozebrane(tekst, "polecenie zagnieżdżone zbyt głęboko", wynik);
        return;
    }
    let _ = analizuj_kod(tekst, jezyk, cwd, dom, Some(wynik), glebokosc + 1);
}

pub(crate) fn kasowania_podstawien(
    p: &Polecenie,
    cwd: Option<&str>,
    dom: &str,
    wynik: &mut Vec<Kasowanie>,
    glebokosc: usize,
) {
    for slowo in p.slowa.iter().chain(p.przekierowania.iter().map(|(_, s)| s)) {
        for (rodzaj, t) in &slowo.czesci {
            if *rodzaj != 'x' {
                continue;
            }
            let ts = t.as_str();
            if ts.starts_with("$(") || ts.starts_with("<(") || ts.starts_with(">(") {
                let wn = if ts.len() >= 3 { &ts[2..ts.len() - 1] } else { "" };
                zagniezdzone_polecenie(wn, Jezyk::Powloka, cwd, dom, wynik, glebokosc);
            } else if ts.starts_with('`') {
                let wn = if ts.len() >= 2 { &ts[1..ts.len() - 1] } else { "" };
                zagniezdzone_polecenie(wn, Jezyk::Powloka, cwd, dom, wynik, glebokosc);
            }
        }
    }
}

pub(crate) fn kod_z_wejscia(p: &Polecenie) -> Vec<String> {
    let mut wynik = p.heredoki.clone();
    for (op, slowo) in &p.przekierowania {
        if op.as_str() == "<<<"
            && let Some(t) = slowo.zwykle()
        {
            wynik.push(t.to_string());
        }
    }
    wynik
}

pub(crate) fn bez_tresci(slowa: &[Slowo], zmienne: &HashMap<String, Option<String>>, dom: &str) -> bool {
    if slowa.is_empty() {
        return true;
    }
    let nazwa = match plaski(&slowa[0], zmienne, dom) {
        Some(n) => n,
        None => return false,
    };
    let prog = nazwa_programu(&nazwa);
    let reszta: Vec<Option<String>> = slowa[1..].iter().map(|s| plaski(s, zmienne, dom)).collect();
    if prog == ":" || prog == "true" || prog == "false" {
        return true;
    }
    if prog == "cat" {
        return !reszta.is_empty()
            && reszta
                .iter()
                .all(|r| r.as_deref().is_some_and(|s| URZADZENIA_PUSTE.contains(&s)));
    }
    if prog == "echo" {
        return !reszta.is_empty() && reszta.iter().all(|r| r.as_deref() == Some("-n"));
    }
    if prog == "printf" {
        return reszta.iter().all(|r| r.as_deref() == Some(""));
    }
    false
}

/// Miejsce programu za opcjami owijki. `katalog` to jej opcja zmiany katalogu, a drugi wynik to podany w niej katalog:
/// `-C kat`, `-Ckat`, `-iC kat`, `--chdir kat`, `--chdir=kat`.
fn pomin_opcje(
    argi: &[Arg],
    krotkie: &str,
    dlugie: &[&str],
    przypisania: bool,
    katalog: Option<(char, &str)>,
) -> (usize, Option<Arg>) {
    let mut i = 0usize;
    let mut cel: Option<Arg> = None;
    while i < argi.len() {
        let t = match argi[i].plaski() {
            Some(t) => t,
            // `-C$X`: wartości nie znamy, ale to dalej opcja
            None if argi[i].pokaz.starts_with('-') => argi[i].pokaz.clone(),
            None => return (i, cel),
        };
        let wartosc = |ile: usize| Arg {
            tekst: argi[i].tekst.is_some().then(|| t.chars().skip(ile).collect()),
            pokaz: t.chars().skip(ile).collect(),
        };
        if przypisania && regex_przypisanie().is_match(&t).unwrap_or(false) {
            i += 1;
            continue;
        }
        if t == "--" {
            return (i + 1, cel);
        }
        if !t.starts_with('-') || t == "-" {
            return (i, cel);
        }
        if t.starts_with("--") {
            if let Some((_, dluga)) = katalog
                && let Some(reszta) = t.strip_prefix(dluga)
            {
                if reszta.is_empty() {
                    cel = argi.get(i + 1).cloned();
                } else if reszta.starts_with('=') {
                    cel = Some(wartosc(dluga.len() + 1));
                }
            }
            i += if dlugie.contains(&t.as_str()) && !t.contains('=') {
                2
            } else {
                1
            };
            continue;
        }
        let chars: Vec<char> = t.chars().collect();
        let mut j = 1usize;
        let mut zajete = 1usize;
        while j < chars.len() {
            let litera = chars[j];
            if krotkie.contains(litera) {
                let osobno = j + 1 >= chars.len();
                if katalog.is_some_and(|(krotka, _)| krotka == litera) {
                    cel = if osobno {
                        argi.get(i + 1).cloned()
                    } else {
                        Some(wartosc(j + 1))
                    };
                }
                zajete += usize::from(osobno);
                break;
            }
            j += 1;
        }
        i += zajete;
    }
    (i, cel)
}

fn owijka(prog: &str) -> Option<(&'static str, &'static [&'static str], usize)> {
    match prog {
        "sudo" => Some((
            "ugCDhprtUT",
            &[
                "--user",
                "--group",
                "--chdir",
                "--host",
                "--prompt",
                "--role",
                "--type",
                "--other-user",
                "--close-from",
                "--command-timeout",
            ],
            0,
        )),
        "doas" => Some(("uC", &[], 0)),
        "env" => Some(("uCS", &["--unset", "--chdir", "--split-string"], 0)),
        "nice" => Some(("n", &["--adjustment"], 0)),
        "ionice" => Some(("cnpPu", &["--class", "--classdata", "--pid", "--pgid", "--uid"], 0)),
        "nohup" => Some(("", &[], 0)),
        "time" => Some(("fo", &["--format", "--output"], 0)),
        "exec" => Some(("a", &[], 0)),
        "builtin" => Some(("", &[], 0)),
        "command" => Some(("", &[], 0)),
        "stdbuf" => Some(("ioe", &["--input", "--output", "--error"], 0)),
        "setsid" => Some(("", &[], 0)),
        "chronic" => Some(("", &[], 0)),
        "unbuffer" => Some(("", &[], 0)),
        "busybox" => Some(("", &[], 0)),
        "catchsegv" => Some(("", &[], 0)),
        "timeout" => Some(("sk", &["--signal", "--kill-after"], 1)),
        "flock" => Some(("wE", &["--timeout", "--conflict-exit-code"], 1)),
        "taskset" => Some(("", &[], 1)),
        "chrt" => Some(("", &[], 1)),
        "xargs" => Some((
            "adEILnPs",
            &[
                "--arg-file",
                "--delimiter",
                "--eof",
                "--replace",
                "--max-lines",
                "--max-args",
                "--max-procs",
                "--max-chars",
                "--process-slot-var",
            ],
            0,
        )),
        _ => None,
    }
}

/// Miejsce programu w `uv run program`, także za opcjami przed `run`, i katalog, który zmieniają te opcje.
fn za_uruchamiaczem(prog: &str, argi: &[Arg]) -> Option<(usize, Option<Arg>)> {
    let mut run = false;
    let mut cel = None;
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        let t = match a.plaski() {
            Some(t) => t,
            // `--directory="$X"`: wartości nie znamy, ale to dalej opcja
            None if a.pokaz.starts_with('-') => a.pokaz.clone(),
            None => break,
        };
        let wartosc = |reszta: &str| Arg {
            tekst: a.tekst.is_some().then(|| reszta.to_owned()),
            pokaz: reszta.to_owned(),
        };
        if !run && t == "run" {
            run = true;
            i += 1;
            continue;
        }
        if !t.starts_with('-') {
            break;
        }
        if t == "--directory" || (t == "-C" && prog == "poetry") {
            cel = argi.get(i + 1).cloned();
        } else if let Some(reszta) = t.strip_prefix("--directory=") {
            cel = Some(wartosc(reszta));
        } else if let Some(reszta) = t.strip_prefix("-C").filter(|_| prog == "poetry") {
            cel = Some(wartosc(reszta));
        }
        i += if URUCHAMIACZE_Z_WARTOSCIA.contains(&t.as_str()) {
            2
        } else {
            1
        };
    }
    run.then_some((i, cel))
}

pub(crate) fn bez_owijek(
    prog: &str,
    argi: &[Arg],
    cwd: Option<&str>,
    dom: &str,
) -> (String, Vec<Arg>, Option<String>, bool) {
    let mut prog = prog.to_string();
    let mut argi = argi;
    let mut cwd: Option<String> = cwd.map(|s| s.to_string());
    let mut xargs = false;
    for _ in 0..8 {
        let i: usize;
        let katalog: Option<Arg>;
        if URUCHAMIACZE.contains(&prog.as_str())
            && let Some((k, cel)) = za_uruchamiaczem(&prog, argi)
        {
            (i, katalog) = (k, cel);
        } else if let Some((krotkie, dlugie, pozycyjne)) = owijka(&prog) {
            if prog == "command" && !argi.is_empty() && matches!(argi[0].plaski().as_deref(), Some("-v") | Some("-V")) {
                return (String::new(), Vec::new(), cwd, xargs);
            }
            if prog == "xargs" {
                xargs = true;
            }
            let zmiana = match prog.as_str() {
                "env" => Some(('C', "--chdir")),
                "sudo" => Some(('D', "--chdir")),
                _ => None,
            };
            let przypisania = matches!(prog.as_str(), "env" | "sudo" | "doas");
            let (k, cel) = pomin_opcje(argi, krotkie, dlugie, przypisania, zmiana);
            (i, katalog) = (k + pozycyjne, cel);
        } else {
            break;
        }
        if let Some(katalog) = katalog {
            // program za owijką liczy ścieżki od tego katalogu
            cwd = match crate::powloka::sciezki_arg(&katalog, cwd.as_deref(), dom) {
                Some(v) if v.len() == 1 => Some(v[0].clone()),
                _ => None,
            };
        }
        if i >= argi.len() || argi[i].plaski().is_none() {
            return (String::new(), Vec::new(), cwd, xargs);
        }
        let nast = argi[i].plaski().unwrap();
        prog = nazwa_programu(&nast);
        argi = &argi[i + 1..];
    }
    (prog, argi.to_vec(), cwd, xargs)
}

fn rm(argi: &[Arg], cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    let mut rek = false;
    let mut wym = false;
    let mut po_kreskach = false;
    let mut cele: Vec<&Arg> = Vec::new();
    for a in argi {
        let t = a.plaski();
        let Some(s) = t.as_deref() else {
            cele.push(a);
            continue;
        };
        if po_kreskach || s == "-" || !s.starts_with('-') {
            cele.push(a);
        } else if s == "--" {
            po_kreskach = true;
        } else if s.starts_with("--") {
            rek = rek || s == "--recursive";
            wym = wym || s == "--force";
        } else {
            rek = rek || s.contains('r') || s.contains('R');
            wym = wym || s.contains('f');
        }
    }
    let forma = if rek || wym {
        format!("rm -{}{}", if rek { "r" } else { "" }, if wym { "f" } else { "" })
    } else {
        "rm".to_string()
    };
    for a in cele {
        dodaj_cel(
            wynik,
            a,
            cwd,
            dom,
            &forma,
            if rek { "usun" } else { "plik" },
            FlagiCelu::nowe(rek, wym, false),
        );
    }
}

fn czysty_wzorzec(v: Option<&str>) -> bool {
    let v = match v {
        Some(v) => v,
        None => return false,
    };
    if v == ".*" || v == ".+" || v == "^.*$" {
        return true;
    }
    let mut t = v;
    if let Some(rest) = t.strip_prefix('.') {
        t = rest;
    }
    let first = t.chars().take_while(|c| *c == '*' || *c == '?').count();
    if first == 0 {
        return false;
    }
    let rest: String = t.chars().skip(first).collect();
    if rest.is_empty() {
        return true;
    }
    let rest = match rest.strip_prefix('.') {
        Some(r) => r,
        None => return false,
    };
    !rest.is_empty() && rest.chars().all(|c| c == '*' || c == '?')
}

fn find_cmd(argi: &[Arg], cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    let mut i = 0usize;
    while i < argi.len() {
        let pl = argi[i].plaski();
        let s = pl.as_deref();
        let start_ok = matches!(s, Some("-H") | Some("-L") | Some("-P")) || s.unwrap_or("").starts_with("-O");
        if !start_ok {
            break;
        }
        i += 1;
    }
    let mut starty: Vec<&Arg> = Vec::new();
    while i < argi.len() {
        let pl = argi[i].plaski();
        let ts = pl.as_deref();
        let s = match ts {
            Some(v) if !v.is_empty() => v,
            _ => "x",
        };
        let first = s.chars().next().unwrap_or('x');
        let stop = first == '-' || first == '(' || first == ')' || first == '!' || ts == Some(",");
        if stop {
            break;
        }
        starty.push(&argi[i]);
        i += 1;
    }
    let wyr = &argi[i..];
    let mut kasuje = false;
    let mut rek = false;
    let mut filtr = false;
    let mut negacja = false;
    let mut j = 0usize;
    while j < wyr.len() {
        let t = wyr[j].plaski();
        let ts = t.as_deref();
        if ts == Some("-delete") {
            kasuje = true;
        } else if matches!(ts, Some("-exec") | Some("-execdir") | Some("-ok") | Some("-okdir")) {
            let mut k = j + 1;
            while k < wyr.len() && !matches!(wyr[k].plaski().as_deref(), Some(";") | Some("+")) {
                k += 1;
            }
            let polecenie = &wyr[j + 1..k];
            let nazwa = if polecenie.is_empty() {
                String::new()
            } else {
                nazwa_programu(&polecenie[0].plaski().unwrap_or_default())
            };
            let tekst = polecenie
                .iter()
                .map(|a| a.plaski().filter(|s| !s.is_empty()).unwrap_or_else(|| a.pokaz.clone()))
                .collect::<Vec<_>>()
                .join(" ");
            if KASUJACE_PROGRAMY.contains(&nazwa.as_str())
                || (POWLOKI.contains(&nazwa.as_str()) && regex_kasujace().is_match(&tekst).unwrap_or(false))
            {
                kasuje = true;
                rek = rek
                    || polecenie.iter().skip(1).any(|a| {
                        let pl = a.plaski().unwrap_or_default();
                        regex_find_rek().is_match(&pl).unwrap_or(false)
                    });
            }
            j = k;
        } else if matches!(ts, Some("!") | Some("-not") | Some("-o") | Some("-or")) {
            negacja = true;
        } else if ts.is_some_and(|s| FIND_NAZWY.contains(&s)) {
            let v = if j + 1 < wyr.len() { wyr[j + 1].plaski() } else { None };
            filtr = filtr || !czysty_wzorzec(v.as_deref());
            j += 1;
        } else if ts.is_some_and(|s| FIND_FILTRY.contains(&s)) {
            filtr = true;
            j += 1;
        } else if ts.is_some_and(|s| FIND_FILTRY_BEZ_WARTOSCI.contains(&s)) {
            filtr = true;
        } else if ts.is_some_and(|s| FIND_Z_WARTOSCIA.contains(&s)) {
            j += 1;
        }
        j += 1;
    }
    if !kasuje {
        return;
    }
    let rodzaj = if filtr && !negacja { "filtr" } else { "usun" };
    let forma = if !rek { "find -delete" } else { "find -exec rm -r" };
    if starty.is_empty() {
        let domyslny = Arg {
            tekst: Some(".".to_string()),
            pokaz: ".".to_string(),
        };
        dodaj_cel(
            wynik,
            &domyslny,
            cwd,
            dom,
            forma,
            rodzaj,
            FlagiCelu::nowe(true, true, false),
        );
    } else {
        for a in starty {
            dodaj_cel(wynik, a, cwd, dom, forma, rodzaj, FlagiCelu::nowe(true, true, false));
        }
    }
}

fn rsync(argi: &[Arg], cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    if !teksty.iter().any(|t| {
        t.as_deref()
            .is_some_and(|s| !s.is_empty() && (s == "--del" || s.starts_with("--delete")))
    }) {
        return;
    }
    let mut poz: Vec<&Arg> = Vec::new();
    let mut i = 0usize;
    while i < argi.len() {
        let t = teksty[i].as_deref();
        if let Some(s) = t
            && s.starts_with('-')
        {
            i += if RSYNC_Z_WARTOSCIA.contains(&s) && !s.contains('=') {
                2
            } else {
                1
            };
            continue;
        }
        poz.push(&argi[i]);
        i += 1;
    }
    if poz.len() < 2 {
        return;
    }
    let cel = *poz.last().unwrap();
    let zrodla = &poz[..poz.len() - 1];
    if let Some(cp) = cel.plaski()
        && regex_rsync_host().is_match(&cp).unwrap_or(false)
        && !regex_rsync_drive().is_match(&cp).unwrap_or(false)
    {
        return;
    }
    for z in zrodla {
        let zt = z.plaski();
        let efekt = match (cel.tekst.as_ref(), zt.as_deref()) {
            (Some(ct), Some(zs)) if !(zs.ends_with('/') || zs.ends_with('\\') || zs.ends_with("/.") || zs == ".") => {
                let zt_trim = zs.trim_end_matches(['/', '\\']);
                let ostatni = zt_trim.rsplit(['/', '\\', ':']).next().unwrap_or("");
                Arg {
                    tekst: Some(format!("{}/{}", ct.trim_end_matches(['/', '\\']), ostatni)),
                    pokaz: cel.pokaz.clone(),
                }
            }
            _ => Arg {
                tekst: cel.tekst.clone(),
                pokaz: cel.pokaz.clone(),
            },
        };
        dodaj_cel(
            wynik,
            &efekt,
            cwd,
            dom,
            "rsync --delete",
            "zawartosc",
            FlagiCelu::nowe(true, true, false),
        );
    }
}

fn git_cmd(argi: &[Arg], cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    let mut sciezka: Option<String> = cwd.map(|s| s.to_string());
    let mut i = 0usize;
    let n = argi.len();
    while i < n {
        let t = argi[i].plaski();
        let ts = match t.as_deref() {
            None => {
                sciezka = None;
                i += 1;
                continue;
            }
            Some(s) => s,
        };
        if ts == "-C" {
            let x = if i + 1 < n { argi[i + 1].plaski() } else { None };
            sciezka = match (x.as_deref(), sciezka.as_deref()) {
                (Some(xs), Some(sc)) if !xs.is_empty() && !sc.is_empty() => realna(xs, Some(sc), true, Some(dom)),
                _ => None,
            };
            i += 2;
            continue;
        }
        if ts.starts_with("--git-dir") || ts.starts_with("--work-tree") {
            let x: Option<String>;
            if let Some((_, rest)) = ts.split_once('=') {
                x = Some(rest.to_string());
                i += 1;
            } else {
                x = if i + 1 < n { argi[i + 1].plaski() } else { None };
                i += 2;
            }
            let r = match x.as_deref() {
                Some(xs) if !xs.is_empty() => realna(xs, sciezka.as_deref(), true, Some(dom)),
                _ => None,
            };
            let r = match r {
                Some(rv) if ts.starts_with("--git-dir") && basename_py(&rv) == ".git" => Some(dirname_py(&rv)),
                other => other,
            };
            sciezka = r;
            continue;
        }
        if matches!(
            ts,
            "-c" | "--namespace" | "--exec-path" | "--config-env" | "--super-prefix"
        ) {
            i += 2;
            continue;
        }
        if ts.starts_with('-') {
            i += 1;
            continue;
        }
        break;
    }
    if i >= n {
        return;
    }
    let pod = argi[i].plaski();
    let reszta: Vec<Option<String>> = argi[i + 1..].iter().map(|a| a.plaski()).collect();
    let krotkie: Vec<String> = reszta
        .iter()
        .filter_map(|x| x.as_ref())
        .filter(|x| x.starts_with('-') && !x.starts_with("--"))
        .cloned()
        .collect();
    let mut forma = String::new();
    match pod.as_deref() {
        Some("clean") => {
            let sila = reszta.iter().any(|x| x.is_none())
                || reszta.iter().any(|x| x.as_deref() == Some("--force"))
                || krotkie.iter().any(|x| x.chars().skip(1).any(|c| c == 'f'));
            let proba = reszta.iter().any(|x| x.as_deref() == Some("--dry-run"))
                || krotkie.iter().any(|x| x.chars().skip(1).any(|c| c == 'n'));
            if sila && !proba {
                forma = "git clean -f".to_string();
            }
        }
        Some("reset") => {
            if reszta.iter().any(|x| {
                x.as_deref()
                    .is_some_and(|s| !s.is_empty() && s.chars().count() >= 3 && "--hard".starts_with(s))
            }) {
                forma = "git reset --hard".to_string();
            }
        }
        Some("push") => {
            if reszta.iter().any(|x| x.as_deref() == Some("--mirror")) {
                forma = "git push --mirror".to_string();
            } else if reszta.iter().any(|x| {
                x.as_deref().is_some_and(|s| {
                    !s.is_empty() && (s.starts_with("--force") || (s.starts_with('+') && s.chars().count() > 1))
                })
            }) || krotkie.iter().any(|x| x.chars().skip(1).any(|c| c == 'f'))
            {
                forma = "git push --force".to_string();
            }
        }
        _ => {}
    }
    if !forma.is_empty() {
        let forma_kopia = forma.clone();
        wynik.push(Kasowanie {
            forma: forma_kopia,
            rodzaj: "repo".to_string(),
            sciezki: sciezka.filter(|s| !s.is_empty()).map(|s| vec![s]),
            pokaz: forma,
            rekurencyjne: true,
            wymuszone: true,
            pusto: false,
            uwaga: "nie wiadomo, w którym repozytorium (katalog ze zmiennej albo po `cd -`)".to_string(),
            karta: String::new(),
        });
    }
}

pub(crate) fn kasowania_polecenia(
    prog: &str,
    argi: &[Arg],
    p: &Polecenie,
    cwd: Option<&str>,
    dom: &str,
    wynik: &mut Vec<Kasowanie>,
    glebokosc: usize,
) {
    let (prog, argi, cwd, xargs) = bez_owijek(prog, argi, cwd, dom);
    if prog.is_empty() {
        return;
    }
    if polecenie_windows(&prog, &argi, p, cwd.as_deref(), dom, wynik, glebokosc) {
        return;
    }
    if ZABIJAJACE.contains(&prog.as_str()) {
        if xargs {
            let pokaz = poczatek(&argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" "), 80);
            wynik.push(nowe_kasowanie(
                &format!("xargs {prog}"),
                "zabij_xargs",
                None,
                &pokaz,
                false,
                false,
                false,
            ));
        }
        zabijanie(&prog, &argi, wynik);
        return;
    }
    if xargs && (KASUJACE_PROGRAMY.contains(&prog.as_str()) || POWLOKI.contains(&prog.as_str())) {
        let pokaz = poczatek(&argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" "), 80);
        wynik.push(nowe_kasowanie(
            &format!("xargs {prog}"),
            "xargs",
            None,
            &pokaz,
            false,
            false,
            false,
        ));
    }
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    if prog == "rm" {
        rm(&argi, cwd.as_deref(), dom, wynik);
    } else if prog == "unlink" {
        for a in &argi {
            if !a.plaski().unwrap_or_default().starts_with('-') {
                dodaj_cel(
                    wynik,
                    a,
                    cwd.as_deref(),
                    dom,
                    "unlink",
                    "plik",
                    FlagiCelu::nowe(false, false, false),
                );
            }
        }
    } else if prog == "shred" {
        let (poz, _, _) = opcje(&argi, "ns", &["--iterations", "--size", "--random-source"]);
        for a in &poz {
            let pl = a.plaski().unwrap_or_default();
            if pl.starts_with("/dev/") && !URZADZENIA_PUSTE.contains(&pl.as_str()) {
                wynik.push(nowe_kasowanie(
                    "shred",
                    "urzadzenie",
                    None,
                    &a.pokaz,
                    false,
                    false,
                    false,
                ));
            } else {
                dodaj_cel(
                    wynik,
                    a,
                    cwd.as_deref(),
                    dom,
                    "shred",
                    "oproznij",
                    FlagiCelu::nowe(false, false, true),
                );
            }
        }
    } else if prog == "find" {
        find_cmd(&argi, cwd.as_deref(), dom, wynik);
    } else if prog == "rsync" {
        rsync(&argi, cwd.as_deref(), dom, wynik);
    } else if prog == "git" {
        git_cmd(&argi, cwd.as_deref(), dom, wynik);
    } else if prog == "truncate" {
        let (poz, wart, _) = opcje(&argi, "sr", &["--size", "--reference"]);
        let mut rozmiar: Vec<Option<String>> = Vec::new();
        if let Some(v) = wart.get("s") {
            rozmiar.extend(v.iter().map(|x| x.plaski()));
        }
        if let Some(v) = wart.get("--size") {
            rozmiar.extend(v.iter().map(|x| x.plaski()));
        }
        if rozmiar
            .iter()
            .any(|r| r.as_deref().is_some_and(|s| !s.is_empty() && s.starts_with('+')))
        {
            return;
        }
        let pusto = rozmiar
            .iter()
            .any(|r| r.as_deref().is_some_and(|s| regex_zero().is_match(s).unwrap_or(false)));
        for a in &poz {
            dodaj_cel(
                wynik,
                a,
                cwd.as_deref(),
                dom,
                "truncate",
                "oproznij",
                FlagiCelu::nowe(false, false, pusto),
            );
        }
    } else if prog == "dd" {
        for a in &argi {
            let pl = a.plaski();
            if let Some(s) = pl.as_deref()
                && !s.is_empty()
                && s.starts_with("of=")
            {
                let tekst = a
                    .tekst
                    .as_ref()
                    .filter(|t| !t.is_empty())
                    .map(|t| t.chars().skip(3).collect::<String>());
                let cel = Arg {
                    tekst,
                    pokaz: a.pokaz.clone(),
                };
                let cp = cel.plaski().unwrap_or_default();
                if cp.starts_with("/dev/") && !URZADZENIA_PUSTE.contains(&cp.as_str()) {
                    wynik.push(nowe_kasowanie(
                        "dd of=",
                        "urzadzenie",
                        None,
                        &a.pokaz,
                        false,
                        false,
                        false,
                    ));
                } else {
                    dodaj_cel(
                        wynik,
                        &cel,
                        cwd.as_deref(),
                        dom,
                        "dd of=",
                        "oproznij",
                        FlagiCelu::nowe(false, false, false),
                    );
                }
            }
        }
    } else if regex_formatujace().is_match(&prog).unwrap_or(false) {
        let pokaz = poczatek(&argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" "), 80);
        wynik.push(nowe_kasowanie(&prog, "urzadzenie", None, &pokaz, false, false, false));
    } else if prog == "tee" {
        let append = teksty.iter().any(|t| {
            t.as_deref()
                .is_some_and(|s| s == "--append" || regex_tee_a().is_match(s).unwrap_or(false))
        });
        if !append {
            for a in &argi {
                if !a.plaski().unwrap_or_default().starts_with('-') {
                    dodaj_cel(
                        wynik,
                        a,
                        cwd.as_deref(),
                        dom,
                        "tee",
                        "oproznij",
                        FlagiCelu::nowe(false, false, false),
                    );
                }
            }
        }
    } else if prog == "cp" {
        let (poz, wart, _) = opcje(&argi, "tS", &["--target-directory", "--suffix"]);
        let mut katalog: Vec<Arg> = Vec::new();
        if let Some(v) = wart.get("t") {
            katalog.extend(v.iter().cloned());
        }
        if let Some(v) = wart.get("--target-directory") {
            katalog.extend(v.iter().cloned());
        }
        let zrodla: &[Arg] = if !katalog.is_empty() {
            &poz[..]
        } else if poz.is_empty() {
            &poz[..0]
        } else {
            &poz[..poz.len() - 1]
        };
        let pusto_we = zrodla
            .iter()
            .any(|a| a.plaski().as_deref().is_some_and(|s| URZADZENIA_PUSTE.contains(&s)));
        if pusto_we && (!katalog.is_empty() || poz.len() >= 2) {
            if !katalog.is_empty() {
                for a in &katalog {
                    dodaj_cel(
                        wynik,
                        a,
                        cwd.as_deref(),
                        dom,
                        "cp /dev/null",
                        "oproznij",
                        FlagiCelu::nowe(false, false, true),
                    );
                }
            } else {
                let a = &poz[poz.len() - 1];
                dodaj_cel(
                    wynik,
                    a,
                    cwd.as_deref(),
                    dom,
                    "cp /dev/null",
                    "oproznij",
                    FlagiCelu::nowe(false, false, true),
                );
            }
        }
    } else if POWLOKI.contains(&prog.as_str()) {
        match kod_powloki(&argi) {
            KodPowloki::Argument(kod) => match kod.plaski() {
                None => kasowanie_nierozebrane(&kod.pokaz, "polecenie z nieznaną treścią ($…)", wynik),
                Some(kp) => zagniezdzone_polecenie(&kp, Jezyk::Powloka, cwd.as_deref(), dom, wynik, glebokosc),
            },
            KodPowloki::Wejscie => {
                for tresc in kod_z_wejscia(p) {
                    zagniezdzone_polecenie(&tresc, Jezyk::Powloka, cwd.as_deref(), dom, wynik, glebokosc);
                }
            }
            KodPowloki::Skrypt => {}
        }
    } else if prog == "eval" {
        if teksty.iter().any(|t| t.is_none()) {
            let pokaz = argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" ");
            kasowanie_nierozebrane(&pokaz, "eval z nieznaną treścią ($…)", wynik);
        } else {
            let kod = teksty.iter().filter_map(|t| t.as_deref()).collect::<Vec<_>>().join(" ");
            zagniezdzone_polecenie(&kod, Jezyk::Powloka, cwd.as_deref(), dom, wynik, glebokosc);
        }
    } else if regex_python().is_match(&prog).unwrap_or(false) {
        let mut i = 0usize;
        while i < argi.len() {
            let t = match argi[i].plaski() {
                Some(t) => t,
                None => return,
            };
            if t == "-m" || !t.starts_with('-') {
                return;
            }
            if t == "-" {
                break;
            }
            if regex_python_c().is_match(&t).unwrap_or(false) {
                if i + 1 < argi.len() {
                    let kod = &argi[i + 1];
                    match kod.plaski() {
                        None => kasowanie_nierozebrane(&kod.pokaz, "kod Pythona z nieznaną treścią ($…)", wynik),
                        Some(kp) => crate::python::kasowania_pythona(&kp, cwd.as_deref(), dom, wynik, glebokosc),
                    }
                }
                return;
            }
            i += if matches!(t.as_str(), "-X" | "-W" | "-Q") { 2 } else { 1 };
        }
        for tresc in kod_z_wejscia(p) {
            crate::python::kasowania_pythona(&tresc, cwd.as_deref(), dom, wynik, glebokosc);
        }
    } else if let Some(flagi) = inne_jezyki(&prog) {
        let mut kody: Vec<String> = kod_z_wejscia(p);
        if !argi.is_empty() {
            for i in 0..argi.len() - 1 {
                let t = argi[i].plaski();
                if let Some(ts) = t.as_deref()
                    && (flagi.contains(&ts)
                        || ((prog == "perl" || prog == "ruby") && regex_inne_e().is_match(ts).unwrap_or(false)))
                {
                    let nast = argi[i + 1].plaski().unwrap_or_else(|| argi[i + 1].pokaz.clone());
                    kody.push(nast);
                }
            }
        }
        for kod in kody {
            kasowania_obcego_kodu(&kod, &prog, cwd.as_deref(), dom, wynik);
        }
    }
}

// ------------------------------------------------------------------------------------------------ polecenia Windows

/// Opcje cmd z jednego słowa, małymi literami i bez ukośników, z wartością po dwukropku: `/F`, `/IM:jarvo.exe`,
/// sklejone `/s/q`, a w Git Bashu `//F`. Ścieżka Uniksa też się tak dzieli: nazwy ocenia wołający.
fn opcje_cmd(a: &Arg) -> Vec<(String, Option<Arg>)> {
    let t = a.plaski().unwrap_or_else(|| a.pokaz.clone());
    if !t.starts_with('/') {
        return Vec::new();
    }
    t.split('/')
        .filter(|o| !o.is_empty())
        .map(|o| {
            let (nazwa, wartosc) = o.split_once(':').unwrap_or((o, ""));
            let wartosc = (!wartosc.is_empty()).then(|| Arg {
                tekst: a.tekst.is_some().then(|| wartosc.to_owned()),
                pokaz: wartosc.to_owned(),
            });
            (nazwa.to_lowercase(), wartosc)
        })
        .collect()
}

/// Czy to opcja `del` albo `rd`; `sklejona` = jedna z kilku w słowie (`/f/ah/q`), bo samo `/ala` może być ścieżką.
fn opcja_kasowania_cmd(o: &str, sklejona: bool) -> bool {
    matches!(o, "s" | "q" | "f" | "p" | "a")
        || (sklejona && o.starts_with('a') && o.chars().all(|z| "arhsilo-".contains(z)))
}

/// Program cmd i przyklejone do niego opcje: `rd/s/q`, `taskkill/F`. Ścieżka w rodzaju `del/skrypt.sh` to nie to.
pub(crate) fn program_z_opcjami(nazwa: &str) -> Option<(&str, Option<Arg>)> {
    let (program, opcje) = nazwa.split_at(nazwa.find('/')?);
    let a = Arg {
        tekst: Some(opcje.to_owned()),
        pokaz: opcje.to_owned(),
    };
    let znane = match nazwa_programu(program).as_str() {
        "rd" | "rmdir" | "del" | "erase" => opcje_cmd(&a).iter().all(|(o, _)| opcja_kasowania_cmd(o, true)),
        "taskkill" => opcje_cmd(&a)
            .iter()
            .all(|(o, _)| matches!(o.as_str(), "f" | "t" | "im" | "pid" | "fi" | "s" | "u" | "p")),
        "cmd" | "powershell" => {
            matches!(opcje_cmd(&a).as_slice(), [.., (o, _)] if matches!(o.as_str(), "c" | "k" | "r"))
        }
        _ => false,
    };
    znane.then_some((program, Some(a)))
}

/// `/c`, `/k` albo `/r` wśród opcji cmd, także sklejonych (`/s/c`), i kod przyklejony do tej opcji (`/crd`).
fn kod_po_opcji_cmd(a: &Arg) -> Option<Option<Arg>> {
    let t = a.tekst.as_deref().unwrap_or(&a.pokaz);
    let mut reszta = t.strip_prefix('/')?.trim_start_matches('/');
    while !reszta.starts_with(['c', 'C', 'k', 'K', 'r', 'R']) {
        reszta = reszta.split_once('/')?.1.trim_start_matches('/');
    }
    let kod = &reszta[1..];
    Some((!kod.is_empty()).then(|| Arg {
        tekst: a.tekst.is_some().then(|| kod.to_owned()),
        pokaz: kod.to_owned(),
    }))
}

/// Kreski, od których PowerShell zaczyna parametr (także długie, wklejone z edytora tekstu).
const KRESKI_PS: [char; 4] = ['-', '\u{2013}', '\u{2014}', '\u{2015}'];

/// Parametr PowerShella małymi literami, bez kreski, i wartość po dwukropku (`-Name:jarvo`, `-Recurse:$true`).
/// Słowo ze zmienną (`-Path:$x`) nie ma znanego tekstu, ale nazwę parametru widać w jego zapisie.
pub(crate) fn parametr_ps(a: &Arg) -> Option<(String, Option<Arg>)> {
    let o = a.tekst.as_deref().unwrap_or(&a.pokaz).strip_prefix(KRESKI_PS)?;
    let (nazwa, wartosc) = match o.split_once(':') {
        Some(para) => para,
        None if a.tekst.is_none() => return None,
        None => (o, ""),
    };
    if nazwa.is_empty() || (a.tekst.is_none() && !nazwa.chars().all(char::is_alphanumeric)) {
        return None;
    }
    let wartosc = (!wartosc.is_empty()).then(|| Arg {
        tekst: a.tekst.is_some().then(|| wartosc.to_owned()),
        pokaz: a.pokaz.split_once(':').map_or(&*a.pokaz, |(_, w)| w).to_owned(),
    });
    Some((nazwa.to_lowercase(), wartosc))
}

/// Wartość opcji: stoi po dwukropku albo w następnym słowie, które wtedy jest już przeczytane.
pub(crate) fn wartosc_opcji(po_dwukropku: Option<Arg>, argi: &[Arg], i: &mut usize) -> Option<Arg> {
    po_dwukropku.or_else(|| {
        let nastepne = argi.get(*i).cloned();
        *i += 1;
        nastepne
    })
}

/// PowerShell przyjmuje parametr skrócony do początku nazwy (`-Rec`, `-Fo`).
pub(crate) fn skrot_ps(parametr: &str, nazwy: &[&str]) -> bool {
    nazwy.iter().any(|n| n.starts_with(parametr))
}

/// Parametry `Remove-Item`, które mówią, co i jak skasować (`lp` = `LiteralPath`).
const PARAMETRY_REMOVE_ITEM: &[&str] = &["recurse", "force", "path", "literalpath", "lp"];

/// Parametry `Remove-Item` i wspólne dla poleceń PowerShella z wartością w następnym słowie, która nie jest celem. Nieznany parametr niczego nie
/// zabiera: słowo po nim liczy się jako cel.
pub(crate) const PS_Z_WARTOSCIA: &[&str] = &[
    "filter",
    "include",
    "exclude",
    "credential",
    "stream",
    "erroraction",
    "ea",
    "errorvariable",
    "ev",
    "warningaction",
    "wa",
    "warningvariable",
    "wv",
    "informationaction",
    "infa",
    "informationvariable",
    "iv",
    "progressaction",
    "proga",
    "outvariable",
    "ov",
    "outbuffer",
    "ob",
    "pipelinevariable",
    "pv",
];

/// Stan przełącznika PowerShella (`-Recurse`, `-Recurse:$false`); `None` = wartości nie widać.
fn przelacznik(po_dwukropku: &Option<Arg>) -> Option<bool> {
    match po_dwukropku {
        None => Some(true),
        Some(w) => match w.pokaz.to_lowercase().as_str() {
            "$true" | "1" => Some(true),
            "$false" | "0" => Some(false),
            _ => None,
        },
    }
}

/// Cele jednego słowa: `Remove-Item a,b` ma dwa, `Remove-Item 'a, b'` jeden. W samym bashu cudzysłowów już nie widać,
/// więc liczy się i całe słowo, i jego części. Gwiazdka działa w cmd i PowerShellu także w cudzysłowie, a po
/// `-LiteralPath` (`doslownie`) wcale.
pub(crate) fn cele_windows(a: &Arg, jezyk: Jezyk, doslownie: bool) -> Vec<Arg> {
    let Some(t) = a.tekst.as_deref() else {
        return vec![a.clone()];
    };
    let przecinek = if jezyk == Jezyk::Powloka { ',' } else { PRZECINEK };
    let calosc = (jezyk == Jezyk::Powloka && t.contains(',')).then_some(t);
    let znak = |z: char| match z {
        _ if doslownie => odglob_znak(z).unwrap_or(z),
        '[' if jezyk != Jezyk::PowerShell => z,
        _ => glob_znak(z).unwrap_or(z),
    };
    t.split(przecinek)
        .chain(calosc)
        .filter(|c| !c.is_empty())
        .map(|c| {
            let mut cel = Arg {
                tekst: Some(c.chars().map(znak).collect()),
                pokaz: String::new(),
            };
            cel.pokaz = cel.plaski().unwrap_or_default();
            cel
        })
        .collect()
}

/// Polecenia cmd i PowerShella, także wołane z basha; `false`, gdy `prog` nie jest z Windows.
fn polecenie_windows(
    prog: &str,
    argi: &[Arg],
    p: &Polecenie,
    cwd: Option<&str>,
    dom: &str,
    wynik: &mut Vec<Kasowanie>,
    glebokosc: usize,
) -> bool {
    // `rm`, `rmdir`, `kill` i `ri` (dokumentacja Ruby) są też w Uniksie: po opcji widać, które to, a w PowerShellu znaczą zawsze jedno
    let parametry_ps = |nazwy: &[&str]| {
        p.jezyk == Jezyk::PowerShell
            || argi
                .iter()
                .take_while(|a| a.tekst.as_deref() != Some("--"))
                .filter_map(parametr_ps)
                .any(|(o, w)| (o.len() > 1 || w.is_some()) && skrot_ps(&o, nazwy))
    };
    let rmdir_cmd = || {
        argi.iter().any(|a| {
            let opcje = opcje_cmd(a);
            opcje.iter().any(|(o, _)| o == "s") && opcje.iter().all(|(o, _)| opcja_kasowania_cmd(o, opcje.len() > 1))
        })
    };
    if KASUJACE_WINDOWS.contains(&prog)
        || (matches!(prog, "rm" | "rmdir" | "ri") && parametry_ps(PARAMETRY_REMOVE_ITEM))
        || (prog == "rmdir" && rmdir_cmd())
    {
        usun_windows(prog, argi, p.jezyk, cwd, dom, wynik);
    } else if prog == "taskkill" {
        taskkill(argi, wynik);
    } else if ZABIJAJACE_WINDOWS.contains(&prog)
        || (prog == "kill" && parametry_ps(&["name", "processname", "id", "force"]))
    {
        stop_process(argi, wynik);
        // pwsh na Linuksie i macOS woła tu `kill` z Uniksa (`kill -9 -1`)
        let sygnal = argi.first().and_then(Arg::plaski);
        let sygnal = sygnal.as_deref().and_then(|t| t.strip_prefix('-'));
        if prog == "kill" && sygnal.is_some_and(|s| s == "s" || regex_sygnal().is_match(s).unwrap_or(false)) {
            kill_cmd(argi, wynik);
        }
    } else if let Some((jezyk, kody)) = kod_powloki_windows(prog, argi, p, wynik) {
        for kod in kody {
            zagniezdzone_polecenie(&kod, jezyk, cwd, dom, wynik, glebokosc);
        }
    } else {
        return false;
    }
    true
}

/// Kod, który wykona `cmd`, `powershell` albo `iex`, i jego język; `None`, gdy `prog` to inny program. Kod o nieznanej
/// treści trafia do `wynik` tak jak w bashu.
pub(crate) fn kod_powloki_windows(
    prog: &str,
    argi: &[Arg],
    p: &Polecenie,
    wynik: &mut Vec<Kasowanie>,
) -> Option<(Jezyk, Vec<String>)> {
    if prog == "cmd" {
        let mut opcje = argi.iter().enumerate();
        let kody = match opcje.find_map(|(i, a)| Some((i, kod_po_opcji_cmd(a)?))) {
            Some((i, przyklejony)) => {
                let kod: Vec<Arg> = przyklejony.into_iter().chain(argi[i + 1..].iter().cloned()).collect();
                kod_z_argumentow(&kod, wynik).into_iter().collect()
            }
            None => kod_z_wejscia(p),
        };
        Some((Jezyk::Cmd, kody))
    } else if prog == "powershell" || prog == "pwsh" {
        Some((Jezyk::PowerShell, powershell(argi, p, wynik)))
    } else if p.jezyk == Jezyk::PowerShell && matches!(prog, "iex" | "invoke-expression") {
        // `-Command` nazywa jedyny parametr, a kod stoi po nim albo po dwukropku
        let mut kod: Vec<Arg> = Vec::new();
        let mut i = 0usize;
        while let Some(a) = argi.get(i) {
            i += 1;
            match parametr_ps(a) {
                None => kod.push(a.clone()),
                Some((o, w)) if "command".starts_with(&o) => kod.extend(w),
                Some((o, None)) if skrot_ps(&o, PS_Z_WARTOSCIA) => i += 1,
                Some(_) => {}
            }
        }
        Some((Jezyk::PowerShell, kod_z_argumentow(&kod, wynik).into_iter().collect()))
    } else {
        None
    }
}

/// Opcje programu PowerShell bez wartości w następnym słowie.
const PRZELACZNIKI_POWERSHELLA: &[&str] = &[
    "noprofile",
    "nologo",
    "noexit",
    "noninteractive",
    "interactive",
    "sta",
    "mta",
    "login",
    "help",
];

/// Parametr programu PowerShell: `-c`, `-Command:kod`, a także `/c` i w Git Bashu `//c`.
fn parametr_powershella(a: &Arg) -> Option<(String, Option<Arg>)> {
    let z_kreska = |t: &str| {
        let nazwa = t.strip_prefix('/')?;
        Some(format!("-{}", nazwa.strip_prefix('/').unwrap_or(nazwa)))
    };
    parametr_ps(a).or_else(|| {
        let a = Arg {
            tekst: a.tekst.as_deref().and_then(z_kreska),
            pokaz: z_kreska(&a.pokaz)?,
        };
        parametr_ps(&a).filter(|(o, _)| o.chars().all(char::is_alphanumeric))
    })
}

/// Kod PowerShella z `-Command`, z `-EncodedCommand` i ze standardowego wejścia. Skrypt z pliku (`-File`) jest tym
/// samym, czym `bash plik.sh`: strażnik kasowania go nie czyta, o zgodę pyta ogólna reguła dla programów.
fn powershell(argi: &[Arg], p: &Polecenie, wynik: &mut Vec<Kasowanie>) -> Vec<String> {
    let mut i = 0usize;
    let mut przyklejony = None;
    while let Some(a) = argi.get(i) {
        let Some((o, po_dwukropku)) = parametr_powershella(a) else {
            break;
        };
        i += 1;
        if o == "cwa" || "commandwithargs".starts_with(&o) {
            przyklejony = po_dwukropku;
            break;
        } else if o == "ec" || "encodedcommand".starts_with(&o) {
            let Some(zakodowany) = wartosc_opcji(po_dwukropku, argi, &mut i) else {
                return Vec::new();
            };
            let kod = zakodowany.plaski().as_deref().and_then(kod_z_base64);
            if kod.is_none() {
                let powod = "zakodowane polecenie, którego nie da się odczytać";
                kasowanie_nierozebrane(&zakodowany.pokaz, powod, wynik);
            }
            return kod.into_iter().collect();
        } else if "file".starts_with(&o) {
            let plik = wartosc_opcji(po_dwukropku, argi, &mut i).and_then(|plik| plik.plaski());
            if plik.as_deref() != Some("-") {
                return Vec::new();
            }
        } else if po_dwukropku.is_none()
            && !skrot_ps(&o, PRZELACZNIKI_POWERSHELLA)
            && argi.get(i).is_some_and(|nastepne| parametr_ps(nastepne).is_none())
        {
            i += 1;
        }
    }
    let kod: Vec<Arg> = przyklejony.into_iter().chain(argi.iter().skip(i).cloned()).collect();
    let kod = kod_z_argumentow(&kod, wynik);
    kod.into_iter().chain(kod_z_wejscia(p)).collect()
}

/// Kod z `-EncodedCommand`: base64 tekstu UTF-16LE, także bez końcowych `=`.
fn kod_z_base64(t: &str) -> Option<String> {
    const BASE64: GeneralPurpose = GeneralPurpose::new(
        &alphabet::STANDARD,
        GeneralPurposeConfig::new()
            .with_decode_padding_mode(DecodePaddingMode::Indifferent)
            .with_decode_allow_trailing_bits(true),
    );
    let bajty = BASE64.decode(t.split_whitespace().collect::<String>()).ok()?;
    let znaki = bajty.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b));
    let kod = char::decode_utf16(znaki).map(|z| z.unwrap_or(char::REPLACEMENT_CHARACTER));
    Some(kod.collect())
}

/// Kod cmd albo PowerShella z argumentów; kod o nieznanej treści trafia do `wynik` tak jak w bashu.
fn kod_z_argumentow(argi: &[Arg], wynik: &mut Vec<Kasowanie>) -> Option<String> {
    let slowa: Option<Vec<String>> = argi.iter().map(Arg::plaski).collect();
    let Some(mut slowa) = slowa else {
        let pokaz = argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" ");
        kasowanie_nierozebrane(&pokaz, "polecenie z nieznaną treścią ($…)", wynik);
        return None;
    };
    if slowa.len() > 1 {
        // `cmd /c rd "C:\\Moje pliki"`: słowo ze spacją zostaje jednym słowem
        for w in slowa.iter_mut().filter(|w| w.contains(' ') && !w.contains('"')) {
            *w = format!("\"{w}\"");
        }
    }
    Some(slowa.join(" "))
}

fn usun_windows(prog: &str, argi: &[Arg], jezyk: Jezyk, cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    let mut rek = false;
    let mut wym = false;
    let mut cele: Vec<Arg> = Vec::new();
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        i += 1;
        // `rm` nie jest poleceniem cmd, więc `/s` to dla niego ścieżka
        let opcje = if prog == "rm" { Vec::new() } else { opcje_cmd(a) };
        if matches!(opcje.as_slice(), [(o, None)] if o == "?") && argi.len() == 1 {
            return;
        }
        if !opcje.is_empty() && opcje.iter().all(|(o, _)| opcja_kasowania_cmd(o, opcje.len() > 1)) {
            rek = rek || opcje.iter().any(|(o, _)| o == "s");
            wym = wym || opcje.iter().any(|(o, _)| o == "q" || o == "f");
            continue;
        }
        // cmd nie zna parametrów PowerShella: `rd /s /q C:\kat -WhatIf` kasuje katalog i szuka drugiego o nazwie `-WhatIf`
        if jezyk == Jezyk::Cmd && prog != "rm" {
            cele.extend(cele_windows(a, jezyk, false));
            continue;
        }
        let Some((o, po_dwukropku)) = parametr_ps(a) else {
            cele.extend(cele_windows(a, jezyk, false));
            continue;
        };
        // pwsh na Linuksie i macOS woła `rm` z Uniksa: `-rf`, `--recursive`
        if prog == "rm" && (o.starts_with('-') || o.chars().all(|z| "rfidv".contains(z))) {
            rek = rek || o == "-recursive" || (!o.starts_with('-') && o.contains('r'));
            wym = wym || o == "-force" || (!o.starts_with('-') && o.contains('f'));
        } else if o == "wi" || (o.len() > 1 && "whatif".starts_with(&o)) {
            if przelacznik(&po_dwukropku) == Some(true) {
                return;
            }
        } else if "recurse".starts_with(&o) {
            rek = przelacznik(&po_dwukropku) != Some(false);
        } else if "force".starts_with(&o) && o != "f" {
            wym = przelacznik(&po_dwukropku) != Some(false);
        } else if skrot_ps(&o, PARAMETRY_REMOVE_ITEM) {
            if let Some(cel) = wartosc_opcji(po_dwukropku, argi, &mut i) {
                let doslownie = o == "lp" || "literalpath".starts_with(&o);
                cele.extend(cele_windows(&cel, jezyk, doslownie));
            }
        } else if po_dwukropku.is_none() && skrot_ps(&o, PS_Z_WARTOSCIA) {
            i += 1;
        }
    }
    if cele.is_empty() {
        wynik.push(nowe_kasowanie(prog, "xargs", None, "", rek, wym, false));
    }
    let forma = format!(
        "{prog}{}{}",
        if rek { " (rekurencyjnie)" } else { "" },
        if wym { " (na siłę)" } else { "" }
    );
    for a in &cele {
        dodaj_cel(
            wynik,
            a,
            cwd,
            dom,
            &forma,
            if rek { "usun" } else { "plik" },
            FlagiCelu::nowe(rek, wym, false),
        );
    }
}

/// Czy nazwa programu z taskkill albo Stop-Process (`*` = dowolna reszta) trafia w Jarva, Hermesa albo proces, w którym
/// działa agent. Na Windows wszystkie usługi Jarva działają jako `jarvo.exe`.
fn nazwa_naszego(wzorzec: &str) -> bool {
    let w = wzorzec.to_lowercase();
    let w = w.strip_suffix(".exe").unwrap_or(&w);
    let trafia = |nazwa: &str| {
        let nazwa = nazwa_programu(nazwa);
        match w.split_once('*') {
            Some((poczatek, _)) => nazwa.starts_with(poczatek),
            None => nazwa == w,
        }
    };
    ["jarvo", "hermes"].into_iter().any(|n| w.starts_with(n) || trafia(n))
        || chronione().iter().any(|(p, _)| !p.nazwa.is_empty() && trafia(&p.nazwa))
}

fn zabij_nazwe(forma: &str, cel: &Arg, wynik: &mut Vec<Kasowanie>) {
    let nazwa = cel.plaski().unwrap_or_else(|| cel.pokaz.clone());
    if nazwa.split(',').any(nazwa_naszego) || znajdz_slad(&nazwa).is_some() {
        let powod = format!("`{forma} {}` zabija Jarva albo Hermesa", cel.pokaz);
        zabij(wynik, forma, &cel.pokaz, &powod, "");
    }
}

fn zabij_pidy(forma: &str, cel: &Arg, wynik: &mut Vec<Kasowanie>) {
    match cel.plaski() {
        None => zabijanie_pid_z(forma, None, &cel.pokaz, wynik, None),
        Some(t) => {
            for pid in t
                .split(',')
                .filter_map(|x| x.trim().parse::<i64>().ok())
                .filter(|p| *p > 0)
            {
                zabijanie_pid_z(forma, Some(pid), &cel.pokaz, wynik, None);
            }
        }
    }
}

fn taskkill(argi: &[Arg], wynik: &mut Vec<Kasowanie>) {
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        i += 1;
        for (o, po_dwukropku) in opcje_cmd(a).into_iter().chain(parametr_ps(a)) {
            if !matches!(o.as_str(), "im" | "pid" | "fi" | "s" | "u") {
                continue;
            }
            let Some(cel) = wartosc_opcji(po_dwukropku, argi, &mut i) else {
                // `… | xargs taskkill /PID`
                if o == "pid" {
                    wynik.push(zabicie_bez_celu("taskkill /PID", ""));
                }
                continue;
            };
            match o.as_str() {
                "im" => zabij_nazwe("taskkill /IM", &cel, wynik),
                "pid" => {
                    zabij_pidy("taskkill /PID", &cel, wynik);
                    if cel.tekst.is_none() {
                        wynik.push(zabicie_bez_celu("taskkill /PID", &cel.pokaz));
                    }
                }
                "fi" => {
                    // `/FI "IMAGENAME eq jarvo*"`: ostatnie słowo filtra to nazwa albo PID
                    let filtr = cel.plaski().unwrap_or_default().to_lowercase();
                    let slowa: Vec<&str> = filtr.split_whitespace().collect();
                    if let ["imagename" | "pid", "eq", wartosc] = slowa.as_slice() {
                        let wartosc = Arg {
                            tekst: Some((*wartosc).to_owned()),
                            pokaz: cel.pokaz.clone(),
                        };
                        zabij_nazwe("taskkill /FI", &wartosc, wynik);
                        zabij_pidy("taskkill /FI", &wartosc, wynik);
                    }
                }
                _ => {}
            }
        }
    }
}

fn stop_process(argi: &[Arg], wynik: &mut Vec<Kasowanie>) {
    let mut ma_cel = false;
    let mut i = 0usize;
    while let Some(a) = argi.get(i) {
        i += 1;
        let (nazwa, pid, cel) = match parametr_ps(a) {
            Some((o, w)) if skrot_ps(&o, &["name", "processname"]) => (true, false, wartosc_opcji(w, argi, &mut i)),
            Some((o, w)) if o == "id" => (false, true, wartosc_opcji(w, argi, &mut i)),
            Some((o, w)) if o.len() > 1 && "inputobject".starts_with(&o) => {
                (false, false, wartosc_opcji(w, argi, &mut i))
            }
            Some((o, None)) if skrot_ps(&o, &["erroraction", "ea"]) => {
                i += 1;
                continue;
            }
            Some(_) => continue,
            // `-Name notepad, jarvo`: druga nazwa z listy stoi jako osobne słowo
            None => (true, true, Some(a.clone())),
        };
        let Some(cel) = cel else {
            continue;
        };
        if nazwa {
            zabij_nazwe("Stop-Process -Name", &cel, wynik);
        }
        if pid {
            zabij_pidy("Stop-Process -Id", &cel, wynik);
        }
        if cel.tekst.is_none() {
            wynik.push(zabicie_bez_celu("Stop-Process", &cel.pokaz));
        }
        ma_cel = true;
    }
    if !ma_cel {
        wynik.push(zabicie_bez_celu("Stop-Process", ""));
    }
}

/// Zabicie procesu, którego w samym poleceniu nie widać: `pokaz` to zmienna (`$_.Id`), a pusty znaczy, że cel idzie z
/// potoku. Rozstrzyga reszta polecenia (`zabijanie_z_potoku`).
fn zabicie_bez_celu(forma: &str, pokaz: &str) -> Kasowanie {
    nowe_kasowanie(forma, "zabij_xargs", None, pokaz, false, false, false)
}

fn inne_jezyki(prog: &str) -> Option<&'static [&'static str]> {
    match prog {
        "node" | "bun" => Some(&["-e", "--eval", "-p", "--print"]),
        "deno" => Some(&["eval"]),
        "perl" => Some(&["-e", "-E"]),
        "ruby" => Some(&["-e"]),
        "php" => Some(&["-r"]),
        _ => None,
    }
}

fn kasowania_obcego_kodu(kod: &str, prog: &str, cwd: Option<&str>, dom: &str, wynik: &mut Vec<Kasowanie>) {
    for caps in regex_obce_kasowanie().captures_iter(kod) {
        let caps = match caps {
            Ok(c) => c,
            Err(_) => continue,
        };
        let calkowite = match caps.get(0) {
            Some(m) => m.as_str().to_string(),
            None => continue,
        };
        let sciezka = if caps.get(1).is_some() {
            caps.get(2).map(|m| m.as_str().to_string())
        } else {
            None
        };
        let pokaz = przyciete(&crate::kontekst::maskuj(&calkowite), 80);
        let prefiks = calkowite.split('(').next().unwrap_or("").trim();
        let forma = format!("{prog}: {prefiks}");
        let arg = Arg { tekst: sciezka, pokaz };
        dodaj_cel(
            wynik,
            &arg,
            cwd,
            dom,
            &forma,
            "usun",
            FlagiCelu::nowe(true, true, false),
        );
    }
}

// ------------------------------------------------------------------------------------------------ strażnik pracowników

fn ja() -> i64 {
    std::process::id() as i64
}

#[cfg(not(windows))]
fn grupa1(re: &FancyRegex, tekst: &str) -> Option<String> {
    match re.captures(tekst) {
        Ok(Some(caps)) => caps.get(1).map(|m| m.as_str().to_string()),
        _ => None,
    }
}

fn znajdz_slad(tekst: &str) -> Option<String> {
    match regex_slowa_pracownika().find(tekst) {
        Ok(Some(m)) => Some(m.as_str().to_string()),
        _ => None,
    }
}

#[cfg(not(windows))]
fn env_hermes_karta(env_bytes: &[u8]) -> Option<String> {
    let prefiks = b"HERMES_KANBAN_TASK=";
    for wpis in env_bytes.split(|b| *b == 0) {
        if wpis.starts_with(prefiks) {
            let wartosc = &wpis[prefiks.len()..];
            if !wartosc.is_empty() {
                return Some(String::from_utf8_lossy(wartosc).trim().to_string());
            }
        }
    }
    None
}

#[cfg(not(windows))]
fn split_n_whitespace(s: &str, max: usize) -> Vec<&str> {
    let mut res: Vec<&str> = Vec::new();
    let mut rest = s;
    for k in 0..max {
        rest = rest.trim_start_matches(char::is_whitespace);
        if rest.is_empty() {
            break;
        }
        if k == max - 1 {
            res.push(rest);
            break;
        }
        match rest.find(char::is_whitespace) {
            Some(end) => {
                res.push(&rest[..end]);
                rest = &rest[end..];
            }
            None => {
                res.push(rest);
                break;
            }
        }
    }
    res
}

/// Toolhelp podaje nazwy i rodziców, ale nie całe polecenia, więc karty pracownika tu nie widać (`nasze_windows`).
#[cfg(windows)]
fn procesy() -> Vec<Proces> {
    jarvo_logika_instalacji::nadzorca::procesy_windows()
        .into_iter()
        .map(|(pid, ppid, exe)| Proces {
            pid,
            ppid,
            pgid: -1,
            nazwa: nazwa_programu(&exe),
            program: exe,
            ..Default::default()
        })
        .collect()
}

/// Procesy Jarva i Hermesa po nazwie i rodzicu: `jarvo.exe`, `hermes.exe`, Python uruchomiony przez nie (brama, pracownik
/// karty) i przodkowie procesu `ja`.
#[cfg(any(windows, test))]
fn nasze_windows(lista: Vec<Proces>, ja: i64) -> Vec<(Proces, String)> {
    let nasz = |p: &Proces| p.nazwa.starts_with("jarvo") || p.nazwa.starts_with("hermes");
    let python = |p: &Proces| p.nazwa.starts_with("python");
    let po_pid: HashMap<i64, &Proces> = lista.iter().map(|p| (p.pid, p)).collect();
    let mut chronione: HashSet<i64> = lista
        .iter()
        .filter(|p| nasz(p) || (python(p) && po_pid.get(&p.ppid).is_some_and(|r| nasz(r))))
        .map(|p| p.pid)
        .collect();
    // Windows oddaje numer zakończonego rodzica nowemu procesowi, więc łańcuch rodziców może wrócić do siebie
    let mut odwiedzone: HashSet<i64> = HashSet::new();
    let mut pid = ja;
    while let Some(p) = po_pid.get(&pid).filter(|p| p.pid == ja || nasz(p) || python(p))
        && odwiedzone.insert(pid)
    {
        pid = p.ppid;
    }
    chronione.extend(odwiedzone);
    lista
        .into_iter()
        .filter(|p| chronione.contains(&p.pid))
        .map(|p| {
            let opis = if p.pid == ja {
                "proces Hermesa, w którym działasz".to_owned()
            } else {
                format!("proces Jarva albo Hermesa ({})", p.program)
            };
            (p, opis)
        })
        .collect()
}

#[cfg(not(windows))]
fn procesy() -> Vec<Proces> {
    let mut wynik: Vec<Proces> = Vec::new();
    if Path::new("/proc/self").is_dir() {
        let rd = match std::fs::read_dir("/proc") {
            Ok(rd) => rd,
            Err(_) => return wynik,
        };
        for wpis in rd.filter_map(Result::ok) {
            let name_os = wpis.file_name();
            let name = name_os.to_string_lossy().to_string();
            if name.is_empty() || !name.chars().all(|c| c.is_ascii_digit()) {
                continue;
            }
            let pid = match name.parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let stat_path = format!("/proc/{name}/stat");
            let cmd_path = format!("/proc/{name}/cmdline");
            let stat_bytes = match std::fs::read(stat_path.as_str()) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let cmd_bytes = match std::fs::read(cmd_path.as_str()) {
                Ok(b) => b,
                Err(_) => continue,
            };
            let stat = String::from_utf8_lossy(&stat_bytes).into_owned();
            let argv: Vec<String> = cmd_bytes
                .split(|b| *b == 0)
                .filter(|a| !a.is_empty())
                .map(|a| String::from_utf8_lossy(a).into_owned())
                .collect();
            let lp = match stat.find('(') {
                Some(i) => i + 1,
                None => continue,
            };
            let rp = match stat.rfind(')') {
                Some(i) => i,
                None => continue,
            };
            if lp > rp {
                continue;
            }
            let start = rp + 2;
            if start > stat.len() || !stat.is_char_boundary(start) {
                continue;
            }
            let nazwa = stat[lp..rp].to_string();
            let pola: Vec<&str> = stat[start..].split_whitespace().collect();
            if pola.len() < 3 {
                continue;
            }
            let ppid = match pola[1].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let pgid = match pola[2].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let polecenie = argv.join(" ");
            let program = if argv.is_empty() {
                String::new()
            } else {
                basename_py(&argv[0])
            };
            let mut karta = String::new();
            if let Some(k) = grupa1(regex_karta_pracownika(), &polecenie) {
                karta = k;
            } else if nazwa == "hermes" || polecenie.contains("hermes_cli") {
                let env_path = format!("/proc/{name}/environ");
                if let Ok(env_bytes) = std::fs::read(env_path.as_str())
                    && let Some(k) = env_hermes_karta(&env_bytes)
                {
                    karta = k;
                }
            }
            wynik.push(Proces {
                pid,
                ppid,
                pgid,
                nazwa,
                polecenie,
                program,
                karta,
            });
        }
    } else {
        let out = match std::process::Command::new("ps")
            .args(["-axww", "-o", "pid=,ppid=,pgid=,args="])
            .output()
        {
            Ok(o) => o,
            Err(_) => return wynik,
        };
        let wyjscie = String::from_utf8_lossy(&out.stdout);
        for linia in wyjscie.lines() {
            let pola = split_n_whitespace(linia, 4);
            if pola.len() < 4 {
                continue;
            }
            if !pola[..3]
                .iter()
                .all(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))
            {
                continue;
            }
            let pid = match pola[0].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let ppid = match pola[1].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let pgid = match pola[2].parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            let program = pola[3].split_whitespace().next().map(basename_py).unwrap_or_default();
            let karta = grupa1(regex_karta_pracownika(), pola[3]).unwrap_or_default();
            wynik.push(Proces {
                pid,
                ppid,
                pgid,
                nazwa: program.chars().take(15).collect(),
                polecenie: pola[3].to_string(),
                program,
                karta,
            });
        }
    }
    wynik
}

fn chronione() -> Vec<(Proces, String)> {
    let ja_pid = ja();
    #[cfg(windows)]
    let mut wynik = nasze_windows(procesy(), ja_pid);
    #[cfg(not(windows))]
    let mut wynik: Vec<(Proces, String)> = Vec::new();
    #[cfg(not(windows))]
    for p in procesy() {
        if !p.karta.is_empty() {
            let mut opis = format!("pracownika karty {}", p.karta);
            if p.pid == ja_pid {
                opis.push_str(" (to Ty)");
            }
            wynik.push((p, opis));
        } else if p.pid == ja_pid {
            wynik.push((p, "proces Hermesa, w którym działasz (rozmowa albo brama)".to_string()));
        }
    }
    if !wynik.iter().any(|(p, _)| p.pid == ja_pid) {
        wynik.push((
            Proces {
                pid: ja_pid,
                ppid: -1,
                pgid: -1,
                ..Default::default()
            },
            "proces Hermesa, w którym działasz".to_string(),
        ));
    }
    wynik
}

fn zabij(wynik: &mut Vec<Kasowanie>, forma: &str, pokaz: &str, powod: &str, karta: &str) {
    wynik.push(Kasowanie {
        forma: forma.to_string(),
        rodzaj: "zabij".to_string(),
        sciezki: None,
        pokaz: pokaz.to_string(),
        rekurencyjne: false,
        wymuszone: false,
        pusto: false,
        uwaga: powod.to_string(),
        karta: karta.to_string(),
    });
}

pub(crate) fn zabijanie_pid<P: TryInto<i64>>(forma: &str, pid: Option<P>, pokaz: &str, wynik: &mut Vec<Kasowanie>) {
    let pid: Option<i64> = pid.and_then(|p| TryInto::<i64>::try_into(p).ok());
    zabijanie_pid_z(forma, pid, pokaz, wynik, None);
}

fn zabijanie_pid_z(
    forma: &str,
    pid: Option<i64>,
    pokaz: &str,
    wynik: &mut Vec<Kasowanie>,
    chronione_lista: Option<&[(Proces, String)]>,
) {
    let pid = match pid {
        None => {
            if let Some(slad) = znajdz_slad(pokaz) {
                let powod = format!("`{forma} {pokaz}` celuje w proces Hermesa albo pracownika karty (widać `{slad}`)");
                zabij(wynik, forma, pokaz, &powod, "");
            }
            return;
        }
        Some(pid) => pid,
    };
    if pid == -1 {
        let powod =
            format!("`{forma} -1` wysyła sygnał do wszystkich Twoich procesów, także do Hermesa i pracowników kart");
        zabij(wynik, forma, pokaz, &powod, "");
        return;
    }
    let domyslne: Vec<(Proces, String)>;
    let lista: &[(Proces, String)] = match chronione_lista {
        Some(l) => l,
        None => {
            domyslne = chronione();
            &domyslne
        }
    };
    for (p, opis) in lista {
        if (pid > 0 && p.pid == pid) || (pid < -1 && p.pgid == -pid) {
            let co = if pid < 0 {
                format!("grupę procesów {}, a w niej {}", -pid, opis)
            } else {
                opis.clone()
            };
            let powod = format!("`{forma} {pid}` zabija {co}");
            zabij(wynik, forma, pokaz, &powod, &p.karta);
            return;
        }
    }
}

fn bez_sygnalu(sygnal: &str) -> bool {
    let s = sygnal.trim().to_uppercase();
    let t = s.strip_prefix("SIG").unwrap_or(&s);
    t == "0"
}

fn kill_cmd(argi: &[Arg], wynik: &mut Vec<Kasowanie>) {
    let mut sygnal = String::new();
    let mut i = 0usize;
    if i < argi.len() {
        let t_opt = argi[i].plaski();
        if let Some(t) = t_opt.as_deref()
            && t.starts_with('-')
            && t != "-"
        {
            i += 1;
            match t {
                "--" => {}
                "-l" | "-L" | "--list" | "--table" => return,
                "-s" | "-n" | "--signal" => {
                    sygnal = if i < argi.len() {
                        argi[i]
                            .plaski()
                            .filter(|s| !s.is_empty())
                            .unwrap_or_else(|| "?".to_string())
                    } else {
                        String::new()
                    };
                    i += 1;
                }
                _ => {
                    if let Some(rest) = t.strip_prefix("--signal=") {
                        sygnal = rest.to_string();
                    } else {
                        sygnal = t[1..].to_string();
                    }
                }
            }
        }
    }
    if bez_sygnalu(&sygnal) {
        return;
    }
    let forma = if sygnal.is_empty() {
        "kill".to_string()
    } else {
        format!("kill -{sygnal}")
    };
    let mut chronione_cache: Option<Vec<(Proces, String)>> = None;
    let start = i.min(argi.len());
    for a in &argi[start..] {
        let t = a.plaski();
        let ts = t.as_deref();
        if ts.is_some_and(|s| s.starts_with('%')) {
            continue;
        }
        if ts.is_some_and(|s| regex_kill_pid().is_match(s).unwrap_or(false)) {
            let pid = match ts.unwrap().parse::<i64>() {
                Ok(v) => v,
                Err(_) => continue,
            };
            if chronione_cache.is_none() {
                chronione_cache = Some(chronione());
            }
            zabijanie_pid_z(&forma, Some(pid), &a.pokaz, wynik, chronione_cache.as_deref());
        } else {
            let pokaz = match ts {
                None => a.pokaz.clone(),
                Some(s) => s.to_string(),
            };
            zabijanie_pid_z(&forma, None, &pokaz, wynik, None);
        }
    }
}

fn liczby(wartosc: &str) -> Option<HashSet<i64>> {
    let mut wynik: HashSet<i64> = HashSet::new();
    for x in wartosc.split(',') {
        let t = x.trim();
        if t.is_empty() {
            continue;
        }
        match t.parse::<i64>() {
            Ok(v) => {
                wynik.insert(v);
            }
            Err(_) => {
                let bez_znaku = t.strip_prefix('-').or_else(|| t.strip_prefix('+')).unwrap_or(t);
                if !bez_znaku.is_empty() && bez_znaku.chars().all(|c| c.is_ascii_digit()) {
                    // Python int() przyjmuje dowolnie duże liczby; taka wartość nie trafia w żaden PID.
                    wynik.insert(i64::MIN);
                } else {
                    return None;
                }
            }
        }
    }
    if wynik.is_empty() { None } else { Some(wynik) }
}

fn pasuje(wzorzec: &str, tekst: &str, bez_wielkosci: bool, dokladnie: bool) -> bool {
    let pattern = if dokladnie {
        if bez_wielkosci {
            format!("(?i)^(?:{wzorzec})$")
        } else {
            format!("^(?:{wzorzec})$")
        }
    } else if bez_wielkosci {
        format!("(?i){wzorzec}")
    } else {
        wzorzec.to_string()
    };
    match FancyRegex::new(&pattern) {
        Ok(r) => r.is_match(tekst).unwrap_or(true),
        Err(_) => {
            if bez_wielkosci {
                tekst.to_lowercase().contains(&wzorzec.to_lowercase())
            } else {
                tekst.contains(wzorzec)
            }
        }
    }
}

fn male(s: &str, bez_wielkosci: bool) -> String {
    if bez_wielkosci { s.to_lowercase() } else { s.to_string() }
}

fn pkill_cmd(prog: &str, argi: &[Arg], wynik: &mut Vec<Kasowanie>) {
    let z_wartoscia = if prog == "pkill" {
        PKILL_Z_WARTOSCIA_PKILL
    } else {
        PKILL_Z_WARTOSCIA_KILLALL
    };
    let mut pelny = false;
    let mut dokladnie = false;
    // macOS: Python z frameworka nazywa się „Python”, a polecenie pisze się małą literą
    let mut bez_wielkosci = cfg!(target_os = "macos");
    let mut odwrotnie = false;
    let mut wyrazenie = false;
    let mut po = false;
    let mut sygnal = String::new();
    let mut rodzice: Option<HashSet<i64>> = None;
    let mut grupy: Option<HashSet<i64>> = None;
    let mut wzorce: Vec<Arg> = Vec::new();
    let mut i = 0usize;
    while i < argi.len() {
        let a = &argi[i];
        let t_opt = a.plaski();
        i += 1;
        let t = match t_opt.as_deref() {
            Some(ts) => ts,
            None => {
                wzorce.push(a.clone());
                continue;
            }
        };
        if po || !t.starts_with('-') || t == "-" {
            wzorce.push(a.clone());
            continue;
        }
        if t == "--" {
            po = true;
            continue;
        }
        if t.starts_with("--") {
            let (nazwa, rowna, wart0) = match t.split_once('=') {
                Some((x, y)) => (x, true, y.to_string()),
                None => (t, false, String::new()),
            };
            let mut wart = wart0;
            if !rowna && PKILL_DLUGIE_Z_WARTOSCIA.contains(&nazwa) && i < argi.len() {
                wart = argi[i].plaski().unwrap_or_default();
                i += 1;
            }
            if nazwa == "--full" {
                pelny = true;
            }
            if nazwa == "--exact" {
                dokladnie = true;
            }
            if nazwa == "--ignore-case" {
                bez_wielkosci = true;
            }
            if nazwa == "--inverse" {
                odwrotnie = true;
            }
            if nazwa == "--regexp" {
                wyrazenie = true;
            }
            if nazwa == "--parent" {
                rodzice = liczby(&wart);
            } else if nazwa == "--pgroup" {
                grupy = liczby(&wart);
            } else if nazwa == "--signal" {
                sygnal = wart;
            }
            continue;
        }
        if regex_sygnal().is_match(&t[1..]).unwrap_or(false) {
            sygnal = t[1..].to_string();
            continue;
        }
        let chars: Vec<char> = t.chars().collect();
        let mut j = 1usize;
        while j < chars.len() {
            let litera = chars[j];
            if z_wartoscia.contains(litera) {
                let mut wart: String = chars[j + 1..].iter().copied().collect();
                if wart.is_empty() && i < argi.len() {
                    wart = argi[i].plaski().unwrap_or_default();
                    i += 1;
                }
                if prog == "pkill" && litera == 'P' {
                    rodzice = liczby(&wart);
                } else if prog == "pkill" && litera == 'g' {
                    grupy = liczby(&wart);
                } else if prog == "killall" && litera == 's' {
                    sygnal = wart;
                }
                break;
            }
            if prog == "pkill" {
                if litera == 'f' {
                    pelny = true;
                }
                if litera == 'x' {
                    dokladnie = true;
                }
                if litera == 'i' {
                    bez_wielkosci = true;
                }
                if litera == 'v' {
                    odwrotnie = true;
                }
            } else {
                if litera == 'e' {
                    dokladnie = true;
                }
                if litera == 'I' {
                    bez_wielkosci = true;
                }
                if litera == 'r' {
                    wyrazenie = true;
                }
            }
            j += 1;
        }
    }
    if bez_sygnalu(&sygnal) {
        return;
    }
    let forma = format!(
        "{prog}{}{}",
        if sygnal.is_empty() {
            String::new()
        } else {
            format!(" -{sygnal}")
        },
        if pelny { " -f" } else { "" }
    );
    for a in &wzorce {
        let szukane = match a.plaski() {
            None => a.pokaz.clone(),
            Some(p) => p,
        };
        if let Some(slad) = znajdz_slad(&szukane) {
            let powod = format!(
                "`{forma} {}`: wzorzec trafia w procesy Hermesa albo pracowników kart (widać `{slad}`)",
                a.pokaz
            );
            zabij(wynik, &forma, &a.pokaz, &powod, "");
            return;
        }
    }
    if wzorce.iter().any(|a| a.plaski().is_none()) || (wzorce.is_empty() && rodzice.is_none() && grupy.is_none()) {
        return;
    }
    for (p, opis) in chronione() {
        let trafia: bool = if prog == "pkill" {
            if let Some(r) = &rodzice
                && !r.contains(&p.ppid)
            {
                continue;
            }
            if let Some(g) = &grupy
                && !g.contains(&p.pgid)
            {
                continue;
            }
            let mut t1 = if wzorce.is_empty() {
                true
            } else {
                let wz0 = wzorce[0].plaski().unwrap_or_default();
                let cel_tekst = if pelny { p.polecenie.as_str() } else { p.nazwa.as_str() };
                pasuje(&wz0, cel_tekst, bez_wielkosci, dokladnie)
            };
            t1 = t1 != (odwrotnie && !wzorce.is_empty());
            t1
        } else if wyrazenie {
            let mut t1 = false;
            for a in &wzorce {
                if let Some(pl) = a.plaski()
                    && pasuje(&pl, &p.nazwa, bez_wielkosci, false)
                {
                    t1 = true;
                    break;
                }
            }
            t1
        } else {
            let mut nazwy: HashSet<String> = HashSet::new();
            for n in [&p.nazwa, &p.program] {
                if !n.is_empty() {
                    nazwy.insert(male(n.as_str(), bez_wielkosci));
                }
            }
            let mut t1 = false;
            for a in &wzorce {
                if let Some(pl) = a.plaski() {
                    let m1 = male(&pl, bez_wielkosci);
                    let m2 = male(&pl.chars().take(15).collect::<String>(), bez_wielkosci);
                    if nazwy.contains(&m1) || nazwy.contains(&m2) {
                        t1 = true;
                        break;
                    }
                }
            }
            t1
        };
        if trafia {
            let joined = argi.iter().map(|a| a.pokaz.clone()).collect::<Vec<_>>().join(" ");
            let cel = poczatek(&joined, 80);
            let powod = format!("`{prog} {cel}` zabija {opis}");
            zabij(wynik, &forma, &cel, &powod, &p.karta);
            return;
        }
    }
}

fn zabijanie(prog: &str, argi: &[Arg], wynik: &mut Vec<Kasowanie>) {
    if prog == "kill" {
        kill_cmd(argi, wynik);
    } else {
        pkill_cmd(prog, argi, wynik);
    }
}

/// Ślad Jarva albo Hermesa w poleceniu, w którym `Stop-Process` albo `taskkill` nie ma widocznego celu:
/// - nazwa w tym samym potoku co lista procesów (`Get-Process`, `tasklist`), także w bloku `{ … }`;
/// - wszystkie procesy naraz (`Get-Process | Stop-Process`);
/// - w kodzie cmd i PowerShella także nazwa, z którą coś jest porównywane albo która trafia do zmiennej (`-eq "jarvo"`,
///   `$n = "jarvo"`). W bashu `APP="jarvo-web"` nic o zabijanym procesie nie mówi.
///
/// Sama ścieżka albo osobne polecenie z `jarvo` nie liczy się. `ps` to `Get-Process` tylko w PowerShellu.
fn regex_lista_procesow(jezyk: Jezyk) -> &'static FancyRegex {
    const NASZ: &str = r"\b(?:jarvo|hermes)";
    let regex = |zrodlo: &str, porownania: bool| {
        // `for /f … in ('tasklist …')` ma polecenie w cudzysłowie
        let zrodlo = format!(r#"(?:^|[\s;|&({{=])(?:{zrodlo}|["'`]?tasklist)\b"#);
        let napis = r#"["'][^"'\\/\s]*"#;
        let lista = format!(r#"[@(\s]*(?:{napis}["']\s*,\s*)*{napis}?{NASZ}"#);
        let mut wzor = vec![
            format!(r"{zrodlo}(?:[^;{{}}\n]|[|`,]\s*\n|\n\s*\||\{{[^{{}}]*\}})*?(?:\{{[^{{}}]*?)?{NASZ}"),
            format!(r#"{zrodlo}\s*(?:["']?\*["']?\s*)?\|\s*(?:stop-process|spps|kill)\b"#),
        ];
        if porownania {
            wzor.push(format!(
                r"\s-[ic]?(?:eq|like|match|contains|in)\s+(?:{lista}|[\w*.,-]*?{NASZ})"
            ));
            wzor.push(format!(r"(?:=|\sin\s){lista}"));
        }
        FancyRegex::new(&format!("(?i){}", wzor.join("|"))).expect("regex LISTA_PROCESOW")
    };
    static POWLOKA: OnceLock<FancyRegex> = OnceLock::new();
    static CMD: OnceLock<FancyRegex> = OnceLock::new();
    static POWERSHELL: OnceLock<FancyRegex> = OnceLock::new();
    match jezyk {
        Jezyk::Powloka => POWLOKA.get_or_init(|| regex("(?:get-process|gps)", false)),
        Jezyk::Cmd => CMD.get_or_init(|| regex("(?:get-process|gps)", true)),
        Jezyk::PowerShell => POWERSHELL.get_or_init(|| regex("(?:get-process|gps|ps)", true)),
    }
}

/// `powershell "(Get-Process jarvo).Id" | xargs kill`: PID-y dla programu z Uniksa.
fn regex_get_process() -> &'static FancyRegex {
    static R: LazyLock<FancyRegex> =
        LazyLock::new(|| FancyRegex::new(r"(?i)\b(?:get-process|gps)\b[^|;]*?\bjarvo").expect("regex GET_PROCESS"));
    &R
}

/// `od` = ile wpisów dodało polecenie nadrzędne: te rozstrzyga jego własna treść.
pub(crate) fn zabijanie_z_potoku(polecenie: &str, jezyk: Jezyk, kasowania: &mut Vec<Kasowanie>, od: usize) {
    if !kasowania[od..].iter().any(|k| k.rodzaj == "zabij_xargs") {
        return;
    }
    let znajdz = |re: &FancyRegex| {
        let m = re.find(polecenie).ok()??;
        Some(poczatek(m.as_str().trim(), 80))
    };
    for i in (od..kasowania.len()).rev() {
        if kasowania[i].rodzaj != "zabij_xargs" {
            continue;
        }
        let slad = if !matches!(kasowania[i].forma.as_str(), "Stop-Process" | "taskkill /PID") {
            znajdz_slad(polecenie).or_else(|| znajdz(regex_get_process()))
        } else if kasowania[i].pokaz.is_empty() {
            znajdz(regex_lista_procesow(jezyk)).or_else(|| znajdz_slad(polecenie))
        } else {
            // `Stop-Process $p` ma cel, więc samo słowo `hermes` gdzieś w poleceniu (np. w ścieżce) o niczym nie mówi
            znajdz(regex_lista_procesow(jezyk))
        };
        if let Some(s) = slad {
            let forma = kasowania[i].forma.clone();
            let pokaz = kasowania[i].pokaz.clone();
            kasowania[i] = Kasowanie {
                forma: forma.clone(),
                rodzaj: "zabij".to_string(),
                sciezki: None,
                pokaz,
                rekurencyjne: false,
                wymuszone: false,
                pusto: false,
                uwaga: format!(
                    "`{forma}` bierze procesy z potoku albo ze zmiennej, a w poleceniu widać `{s}` (proces Hermesa albo pracownik karty)"
                ),
                karta: String::new(),
            };
        } else {
            kasowania.remove(i);
        }
    }
}

fn kontekst_opis(klucz: &str) -> Option<&'static str> {
    match klucz {
        "kanban" => Some("karta kanbana"),
        "cron" => Some("rutyna (cron)"),
        "q" => Some("jednorazowe zapytanie (-q)"),
        "podagent" => Some("podagent (delegate_task)"),
        "webhook" => Some("webhook"),
        "brak" => Some("sesja bez człowieka"),
        _ => None,
    }
}

fn opis_kontekstu(m: &Miejsca) -> String {
    let klucz = m.bez_czl.as_deref().unwrap_or("");
    if let Some(opis) = kontekst_opis(klucz) {
        opis.to_string()
    } else if m.yolo {
        "pełny (YOLO)".to_string()
    } else {
        format!("tryb {} z człowiekiem", m.tryb)
    }
}

fn straznik_zabijania(narzedzie: &str, zabicia: &[&Kasowanie], m: &Miejsca) -> Value {
    let mut unik: Vec<&str> = Vec::new();
    for k in zabicia.iter().take(3) {
        if !unik.contains(&k.uwaga.as_str()) {
            unik.push(k.uwaga.as_str());
        }
    }
    let powody = unik.join("; ");
    let karta = zabicia
        .iter()
        .map(|k| k.karta.as_str())
        .find(|s| !s.is_empty())
        .unwrap_or("<karta>");
    let kontekst = opis_kontekstu(m);
    let powody_log = przyciete(&crate::kontekst::maskuj(&powody), 600);
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowane zabicie pracownika karty ({narzedzie}, {kontekst}): {powody_log}"
        )]),
    );
    let rada = if m.bez_czl.as_deref() == Some("kanban") {
        "swoją kartę kończysz narzędziem kanbana: kanban_block(kind=\"needs_input\", reason=\"…\"), gdy czekasz na właściciela albo coś Cię blokuje, albo kanban_complete(summary=\"…\"), gdy praca jest skończona".to_string()
    } else {
        format!(
            "kartę zatrzymaj narzędziem kanbana: kanban_block(task_id=\"{karta}\", kind=\"needs_input\", reason=\"…\") (pracownika zamknie sam dyspozytor), a skończoną kończy kanban_complete"
        )
    };
    let komunikat = format!(
        "zabicie pracownika karty albo Hermesa ({narzedzie}): {}. Dyspozytor kanbana uznaje zabitego pracownika za awarię (protocol violation) i uruchamia kartę od nowa (16.11 trzy razy z rzędu). Ta blokada działa w każdym trybie i nie da się jej zatwierdzić. Co zrobić: {rada}. Proces, który sam uruchomiłeś (nagrywanie, serwer), zatrzymasz przez process_manage(action=\"kill\") albo kill jego własnego PID.",
        crate::kontekst::maskuj(&powody)
    );
    crate::blok(&komunikat)
}

fn powod_kasowania(ks: &Kasowanie, kr: &Krytyczne) -> Option<String> {
    if ks.rodzaj == "urzadzenie" {
        return Some(format!(
            "`{}`: formatowanie albo zapis wprost na dysk niszczy cały system plików",
            ks.pokaz
        ));
    }
    if ks.rodzaj == "xargs" {
        return Some(format!(
            "{} bierze cele z wejścia (potoku), więc nie wiadomo, co skasuje",
            ks.forma
        ));
    }
    if ks.sciezki.is_none() {
        if ks.rekurencyjne || ks.wymuszone || ks.rodzaj == "zawartosc" || ks.rodzaj == "filtr" || ks.rodzaj == "repo" {
            let uwaga = if ks.uwaga.is_empty() {
                "nie da się ustalić, co skasuje (zmienna, $(…), glob albo nieznany katalog), a kasowanie jest rekurencyjne albo wymuszone (-r/-f)"
            } else {
                ks.uwaga.as_str()
            };
            return Some(format!("`{}`: {uwaga}", ks.pokaz));
        }
        return None;
    }
    if let Some(sciezki) = &ks.sciezki {
        for p in sciezki {
            if let Some(powod) = powod_sciezki(ks, p, kr) {
                return Some(powod);
            }
        }
    }
    None
}

fn nad(lista: &[(String, String)], k: &str) -> Option<String> {
    for (r, opis) in lista {
        if wewnatrz(r, k) {
            return Some(opis.clone());
        }
    }
    None
}

fn w(lista: &[(String, String)], k: &str) -> Option<String> {
    for (r, opis) in lista {
        if wewnatrz(k, r) {
            return Some(opis.clone());
        }
    }
    None
}

fn powod_sciezki(ks: &Kasowanie, p: &str, kr: &Krytyczne) -> Option<String> {
    let k = klucz(p);
    let roboczy = kr.robocze.iter().any(|r| wewnatrz(&k, r));
    let jednorazowy = kr.jednorazowe.iter().any(|r| wewnatrz(&k, r));
    let pokaz_p = pokaz(p, 110);
    if ks.rodzaj == "repo" {
        let repo = korzen_repo(p)?;
        let repo_k = klucz(&repo);
        if kr.jednorazowe.iter().any(|r| wewnatrz(&repo_k, r)) {
            return None;
        }
        return Some(format!(
            "{} w repozytorium {} niszczy niezatwierdzoną pracę albo historię",
            ks.forma,
            pokaz(&repo, 110)
        ));
    }
    if ks.rodzaj == "oproznij" || ks.rodzaj == "plik" {
        let p_path = Path::new(p);
        let lexists = std::fs::symlink_metadata(p_path).is_ok();
        let is_file = std::fs::metadata(p_path).map(|m| m.is_file()).unwrap_or(false);
        if !lexists || (ks.rodzaj == "oproznij" && !is_file) {
            return None;
        }
        let nazwa = skladnik(&basename_py(&k));
        let mut opis: Option<String> = w(&kr.wnetrze, &k).or_else(|| {
            if ks.rodzaj == "oproznij" && !roboczy && w(&kr.jarvo, &k).is_some() {
                Some("dane Jarva".to_string())
            } else {
                None
            }
        });
        if opis.is_none()
            && ks.rodzaj == "plik"
            && w(&kr.jarvo, &k).is_some()
            && !kr.robocze_plikow.iter().any(|r| wewnatrz(&k, r))
        {
            opis = Some("dane Jarva".to_string());
        }
        if opis.is_none() && CHRONIONE_PLIKI.contains(&nazwa.as_str()) {
            opis = Some(basename_py(p));
        }
        if ks.rodzaj == "oproznij" && opis.is_none() {
            let skl = skladniki(&k, None);
            let bez_ostatniego = &skl[..skl.len().saturating_sub(1)];
            if bez_ostatniego.iter().any(|c| c.as_str() == ".git") {
                opis = Some("wnętrze .git".to_string());
            } else if ks.pusto && PLIKI_INSTRUKCJI.contains(&nazwa.as_str()) {
                opis = Some(format!("plik instrukcji {}", basename_py(p)));
            } else if let Some(kk) = &kr.konfig_k
                && &k == kk
            {
                opis = Some("config.yaml Hermesa".to_string());
            }
        }
        let opis = opis?;
        let co = if ks.rodzaj == "plik" {
            "usunie"
        } else {
            "opróżni albo nadpisze"
        };
        return Some(format!("`{}` {} chroniony plik {} ({})", ks.forma, co, pokaz_p, opis));
    }
    if let Some(opis) = nad(&kr.wnetrze, &k) {
        return Some(format!(
            "`{}` skasuje {}, a w nim {} (klucze, tokeny, konfiguracja)",
            ks.forma, pokaz_p, opis
        ));
    }
    if let Some(opis) = w(&kr.wnetrze, &k) {
        return Some(format!(
            "`{}` skasuje {} w {} (klucze, tokeny, konfiguracja)",
            ks.forma, pokaz_p, opis
        ));
    }
    if let Some(opis) = nad(&kr.jarvo, &k) {
        return Some(format!(
            "`{}` skasuje {}, a w nim {} (profile, sesje, kod Jarva)",
            ks.forma, pokaz_p, opis
        ));
    }
    if !roboczy && w(&kr.jarvo, &k).is_some() {
        return Some(format!(
            "`{}` skasuje {} w danych Jarva (profile, sesje, kod Jarva)",
            ks.forma, pokaz_p
        ));
    }
    if ks.rodzaj == "filtr" {
        return None;
    }
    if let Some(opis) = nad(&kr.cale, &k) {
        let cale = kr.cale.iter().any(|(r, _)| r.as_str() == k.as_str());
        let miejsce = if cale {
            "całe chronione miejsce"
        } else {
            "katalog nad chronionym miejscem"
        };
        return Some(format!("`{}` skasuje {} {} ({})", ks.forma, miejsce, pokaz_p, opis));
    }
    if jednorazowy || !Path::new(p).is_dir() {
        return None;
    }
    if skladnik(&basename_py(&k)).as_str() == ".git" {
        return Some(format!("`{}` skasuje historię repozytorium {}", ks.forma, pokaz_p));
    }
    if std::fs::symlink_metadata(Path::new(p).join(".git")).is_ok() {
        return Some(format!(
            "`{}` skasuje całe repozytorium git {} (projekt z historią)",
            ks.forma, pokaz_p
        ));
    }
    match repo_w_srodku(p, Instant::now() + SKAN_CZAS) {
        Ok(None) => None,
        Ok(Some(z)) => Some(format!(
            "`{}` skasuje {}, a w środku jest repozytorium git {}",
            ks.forma,
            pokaz_p,
            pokaz(&z, 110)
        )),
        Err(()) => Some(format!(
            "`{}` skasuje {}, a katalog jest za duży, żeby sprawdzić, czy nie ma w nim repozytorium git (kasuj po podkatalogu)",
            ks.forma, pokaz_p
        )),
    }
}

fn rada_kasowania(kasowania: &[&Kasowanie], m: &Miejsca) -> String {
    let mut rady: Vec<String> = Vec::new();
    if kasowania.iter().any(|k| k.forma.starts_with("git ")) {
        rady.push("przy git zamiast reset --hard i clean użyj `git stash` albo nowej gałęzi, a zamiast push --force zwykłego push albo nowej gałęzi".to_string());
    }
    if kasowania.iter().any(|k| k.rodzaj == "oproznij") {
        rady.push(
            "chroniony plik zmieniaj konkretnymi liniami (patch) albo dopisuj (`>>`), nie opróżniaj go".to_string(),
        );
    }
    if kasowania.iter().any(|k| k.rodzaj == "plik") {
        rady.push("chroniony plik (dane Jarva, ~/.ssh, pliki startowe powłoki) zostaw, a zbędny opisz właścicielowi jednym zdaniem ze ścieżką, to usunie go sam".to_string());
    }
    if kasowania.iter().any(|k| k.sciezki.is_none()) {
        rady.push("podaj jawne ścieżki (bez zmiennych, $(…), xargs i globów spoza projektu)".to_string());
    }
    rady.push("skasuj konkretne pliki albo wyniki budowania w projekcie (node_modules, dist, .svelte-kit, __pycache__) po ścieżce".to_string());
    if m.bez_czl.as_deref() == Some("kanban") {
        rady.push("a jeśli naprawdę trzeba usunąć całość, zatrzymaj kartę: kanban_block(kind=\"needs_input\", reason=\"potrzebne kasowanie …: zrobi je właściciel\")".to_string());
    } else if m.bez_czl.as_deref() == Some("podagent") {
        rady.push("a jeśli naprawdę trzeba usunąć całość, opisz to w wyniku: właściciel zrobi to sam".to_string());
    } else {
        rady.push("a jeśli naprawdę trzeba usunąć całość, poproś właściciela, żeby zrobił to sam".to_string());
    }
    format!("{}.", rady.join("; "))
}

pub(crate) fn straznik_kasowania(narzedzie: &str, kasowania: &[Kasowanie], m: &Miejsca) -> Option<Value> {
    let zabicia: Vec<&Kasowanie> = kasowania.iter().filter(|k| k.rodzaj == "zabij").collect();
    if !zabicia.is_empty() {
        return Some(straznik_zabijania(narzedzie, &zabicia, m));
    }
    let kasowania: Vec<&Kasowanie> = kasowania.iter().filter(|k| k.rodzaj != "zabij_xargs").collect();
    if kasowania.is_empty() {
        return None;
    }
    let kr = krytyczne(m);
    let mut zle: Vec<(&Kasowanie, String)> = Vec::new();
    for k in &kasowania {
        if let Some(p) = powod_kasowania(k, &kr) {
            zle.push((*k, p));
        }
    }
    if zle.is_empty() {
        return None;
    }
    let mut unik: Vec<&str> = Vec::new();
    for (_, p) in zle.iter().take(3) {
        if !unik.contains(&p.as_str()) {
            unik.push(p.as_str());
        }
    }
    let mut powody = unik.join("; ");
    if zle.len() > 3 {
        powody.push_str(&format!(" (i {} innych)", zle.len() - 3));
    }
    let kontekst = opis_kontekstu(m);
    let powody_log = przyciete(&crate::kontekst::maskuj(&powody), 600);
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowane kasowanie ({narzedzie}, {kontekst}): {powody_log}"
        )]),
    );
    let refs: Vec<&Kasowanie> = zle.iter().map(|(k, _)| *k).collect();
    let rada = rada_kasowania(&refs, m);
    let komunikat = format!(
        "masowe kasowanie albo zniszczenie danych ({narzedzie}): {}. Ta blokada działa w każdym trybie (z człowiekiem, na karcie, w rutynie i pod YOLO) i nie da się jej zatwierdzić. Co zrobić: {rada}",
        crate::kontekst::maskuj(&powody)
    );
    Some(crate::blok(&komunikat))
}

pub(crate) fn kasowania_zapisu(narzedzie: &str, args: &Value, baza: Option<&str>, _dom: &str) -> Vec<Kasowanie> {
    let mut wynik: Vec<Kasowanie> = Vec::new();
    let p_val = args.get("path");
    let p_str = p_val.and_then(|v| v.as_str());
    let sciezka = match p_str {
        Some(s) if !s.trim().is_empty() => realna(s, baza, false, None),
        _ => None,
    };
    if narzedzie == "write_file" {
        let tresc = args.get("content").and_then(|v| v.as_str());
        if let (Some(sc), Some(t)) = (&sciezka, tresc)
            && t.trim().is_empty()
        {
            wynik.push(Kasowanie {
                forma: "write_file z pustą treścią".to_string(),
                rodzaj: "oproznij".to_string(),
                sciezki: Some(vec![sc.clone()]),
                pokaz: p_str.unwrap_or("").to_string(),
                rekurencyjne: false,
                wymuszone: false,
                pusto: true,
                uwaga: String::new(),
                karta: String::new(),
            });
        }
        return wynik;
    }
    let stare = args.get("old_string").and_then(|v| v.as_str());
    let nowe_val = args.get("new_string").filter(|v| !v.is_null());
    let nowe_ok = match nowe_val {
        None => true,
        Some(v) => match v.as_str() {
            Some(s) => s.trim().is_empty(),
            None => false,
        },
    };
    if let (Some(sc), Some(st)) = (&sciezka, stare)
        && !st.trim().is_empty()
        && nowe_ok
    {
        let rozmiar: i64 = std::fs::metadata(sc.as_str()).map(|m| m.len() as i64).unwrap_or(-1);
        if rozmiar >= 0 && (st.len() as i64) * 2 >= rozmiar {
            wynik.push(Kasowanie {
                forma: "patch usuwający treść".to_string(),
                rodzaj: "oproznij".to_string(),
                sciezki: Some(vec![sc.clone()]),
                pokaz: p_str.unwrap_or("").to_string(),
                rekurencyjne: false,
                wymuszone: false,
                pusto: true,
                uwaga: String::new(),
                karta: String::new(),
            });
        }
    }
    if let Some(latka) = args.get("patch").and_then(|v| v.as_str()) {
        let t = latka.replace("\r\n", "\n");
        for caps in regex_delete_file().captures_iter(&t) {
            let caps = match caps {
                Ok(c) => c,
                Err(_) => continue,
            };
            let nazwa = match caps.get(1) {
                Some(m) => m.as_str().to_string(),
                None => continue,
            };
            if let Some(r) = realna(&nazwa, baza, false, None) {
                wynik.push(Kasowanie {
                    forma: "patch *** Delete File".to_string(),
                    rodzaj: "oproznij".to_string(),
                    sciezki: Some(vec![r]),
                    pokaz: nazwa,
                    rekurencyjne: false,
                    wymuszone: false,
                    pusto: true,
                    uwaga: String::new(),
                    karta: String::new(),
                });
            }
        }
    }
    wynik
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn repozytorium_za_trzema_tysiacami_katalogow_i_gleboko() {
        let t = std::env::temp_dir().join(format!("jarvo-repo-{}", std::process::id()));
        for i in 0..3200 {
            std::fs::create_dir_all(t.join(format!("a{i}"))).unwrap();
        }
        let k = t.to_string_lossy().to_string();
        let za_minute = || Instant::now() + Duration::from_secs(60);
        assert_eq!(repo_w_srodku(&k, za_minute()), Ok(None));
        assert_eq!(repo_w_srodku(&k, Instant::now()), Err(()));
        let repo = ["a7", "b", "c", "d", "e", "f", "g", "projekt"]
            .iter()
            .fold(t.clone(), |sciezka, czesc| sciezka.join(czesc));
        std::fs::create_dir_all(repo.join(".git")).unwrap();
        let znalezione = repo_w_srodku(&k, za_minute());
        std::fs::remove_dir_all(&t).unwrap();
        assert_eq!(znalezione, Ok(Some(repo.to_string_lossy().to_string())));
    }

    /// Hermes w testach: dom `/home/ktos`, nic więcej nie wie.
    fn hermes() -> crate::KontekstZwrotny {
        crate::ustaw_zwrotny(Box::new(|nazwa, _| {
            Ok(match nazwa {
                "dom" => Value::from("/home/ktos"),
                "hermes_home" | "here" => Value::from("/home/ktos/.hermes"),
                n if n.starts_with("hermes_") || n == "yolo" || n == "podagent" => Value::from(false),
                _ => Value::Null,
            })
        }))
    }

    /// Decyzja strażnika dla polecenia terminala w trybie „pytaj”: `block`, prośba o zgodę albo nic. Polecenie rusza w
    /// katalogu tymczasowym: bez katalogu roboczego każda ścieżka względna byłaby nieznana, więc zablokowana.
    fn decyzja(polecenie: &str) -> String {
        let _k = hermes();
        let m = crate::sciezki::miejsca("pytaj", None, false);
        let w = crate::decyzje::terminal(
            &serde_json::json!({"command": polecenie, "workdir": std::env::temp_dir().to_string_lossy()}),
            &m,
            "",
        );
        w.map_or_else(|| "nic".to_owned(), |w| w["action"].as_str().unwrap_or("?").to_owned())
    }

    #[test]
    fn taskkill_i_stop_process_nie_zabijaja_jarva() {
        let ja = std::process::id();
        for polecenie in [
            "taskkill /F /IM jarvo.exe",
            "taskkill //F //IM jarvo.exe //T",
            "taskkill.exe /f /im JARVO-panel*",
            "taskkill /F /FI \"IMAGENAME eq jarvo.exe\"",
            "taskkill /F /IM *",
            &format!("taskkill /PID {ja} /F"),
            "powershell -NoProfile -Command \"Stop-Process -Name jarvo -Force\"",
            "powershell \"Get-Process jarvo | Stop-Process -Force\"",
            &format!("pwsh -c 'Stop-Process -Id {ja}'"),
            "cmd //c \"taskkill /F /IM hermes.exe\"",
        ] {
            assert_eq!(decyzja(polecenie), "block", "{polecenie}");
        }
        // cudzy program: zwykłe pytanie o zgodę
        for polecenie in [
            "taskkill /F /IM notepad.exe",
            "taskkill /PID 999999999",
            "powershell -Command \"Get-Process node | Stop-Process\"",
        ] {
            assert_eq!(decyzja(polecenie), "approve", "{polecenie}");
        }
    }

    #[test]
    fn kasowanie_z_powershella_i_cmd_ma_te_same_granice_co_rm() {
        for polecenie in [
            "powershell -Command \"Remove-Item -Recurse -Force ~\"",
            "powershell -Command 'Remove-Item -LiteralPath $env:USERPROFILE -Recurse -Force'",
            "pwsh -NoProfile -c 'Get-ChildItem ~ -Recurse | Remove-Item -Force'",
            "powershell -c 'ri -Rec -Fo ~/notatki,~'",
            "cmd /c \"rd /s /q %USERPROFILE%\"",
            "cmd //c rd //s //q /home/ktos",
            // Neon, cały kod (zgody 1): dla cmd te słowa to nazwy, a nie parametry PowerShella
            "cmd /c \"rd /s /q %USERPROFILE% -WhatIf\"",
            "cmd /c \"rd /s /q %USERPROFILE% -wi\"",
            "cmd /c \"rd /s /q nie_ma -e %USERPROFILE%\"",
            "cmd /c \"rd /s /q -Exclude %USERPROFILE%\"",
            "cmd /c \"rmdir /s /q -Recurse:$false %USERPROFILE%\"",
            "rm -rf /home/ktos",
        ] {
            assert_eq!(decyzja(polecenie), "block", "{polecenie}");
        }
        for polecenie in [
            "powershell -Command \"Remove-Item stary.log\"",
            "powershell -Command \"Remove-Item -Recurse -Force ~ -WhatIf\"",
            "cmd /c \"del notatka.txt\"",
            "cmd /c \"del notatka.txt -kopia.txt\"",
            "cmd /c \"rd /s /q build\"",
            "rmdir pusty",
        ] {
            assert_eq!(decyzja(polecenie), "approve", "{polecenie}");
        }
    }

    /// Numery procesów, które `nasze_windows` chroni. Liczy je osobny wątek: pętla bez końca to błąd testu, nie zawieszony test.
    fn chronione_pidy(lista: &[(i64, i64, &str)], ja: i64) -> Vec<i64> {
        let lista: Vec<Proces> = lista
            .iter()
            .map(|(pid, ppid, program)| Proces {
                pid: *pid,
                ppid: *ppid,
                pgid: -1,
                nazwa: nazwa_programu(program),
                program: (*program).to_owned(),
                ..Default::default()
            })
            .collect();
        let (nadaj, odbierz) = std::sync::mpsc::channel();
        std::thread::spawn(move || nadaj.send(nasze_windows(lista, ja)));
        let wynik = odbierz.recv_timeout(Duration::from_secs(20));
        let mut pidy: Vec<i64> = wynik
            .expect("nasze_windows nie kończy pracy")
            .iter()
            .map(|(p, _)| p.pid)
            .collect();
        pidy.sort_unstable();
        pidy
    }

    #[test]
    fn numer_rodzica_oddany_innemu_procesowi_nie_zapetla_sprawdzania() {
        // 100 uruchomił nadzorcę 200 i skończył, a jego numer dostała brama, dziecko nadzorcy
        let brama = [
            (100, 200, "python.exe"),
            (200, 100, "jarvo.exe"),
            (300, 100, "python.exe"),
            (400, 4, "notepad.exe"),
        ];
        assert_eq!(chronione_pidy(&brama, 300), [100, 200, 300]);
        assert_eq!(chronione_pidy(&brama, 200), [100, 200]);
        // dłuższy obieg, proces będący swoim rodzicem i brak procesu na liście
        let obieg = [
            (1, 3, "jarvo.exe"),
            (2, 1, "python.exe"),
            (3, 2, "hermes.exe"),
            (9, 3, "python.exe"),
        ];
        assert_eq!(chronione_pidy(&obieg, 9), [1, 2, 3, 9]);
        assert_eq!(chronione_pidy(&[(7, 7, "python.exe")], 7), [7]);
        assert_eq!(chronione_pidy(&brama, 12345), [100, 200]);
    }

    #[test]
    fn na_windows_chronione_sa_uslugi_jarva_i_przodkowie_agenta() {
        let lista = [
            (4, 0, "System"),
            (10, 4, "explorer.exe"),
            (20, 10, "jarvo.exe"),
            (21, 20, "python.exe"),
            (22, 21, "python3.12.exe"),
            (23, 22, "jarvo.exe"),
            (30, 10, "python.exe"),
            (40, 10, "notepad.exe"),
        ];
        assert_eq!(chronione_pidy(&lista, 23), [20, 21, 22, 23]);
    }

    #[test]
    fn rm_z_powershella_zna_wszystkie_parametry_remove_item() {
        // to samo polecenie z `rm` i z `ri` dostaje tę samą decyzję, wołane z basha i z PowerShella
        for (oczekiwane, parametry) in [
            ("approve", "-Recurse -Force -Confirm:$false jarvo-nie-ma"),
            ("approve", "-Recurse -Force jarvo-nie-ma -Confirm:$false"),
            (
                "approve",
                "-Recurse -Force -Verbose:$true -ErrorAction:SilentlyContinue jarvo-nie-ma",
            ),
            ("approve", "-Recurse -Force -Exclude ~ jarvo-nie-ma"),
            ("approve", "-Recurse -Force -WhatIf ~"),
            ("block", "-Recurse -Force -Confirm:$false ~"),
            ("block", "-Recurse -Confirm:$false -Path:~/.ssh"),
            ("block", "-Recurse -WhatIf:$false ~"),
            ("block", "-Recurse -Force -Confirm:$false $cel"),
            ("block", "-Recurse -Force"),
        ] {
            for prog in ["rm", "ri"] {
                let katalog = std::env::temp_dir().to_string_lossy().replace('\\', "/");
                let kod = format!("{prog} {parametry}").replace("jarvo-nie-ma", &format!("{katalog}/jarvo-nie-ma"));
                let polecenie = format!("powershell -c '{kod}'");
                assert_eq!(decyzja(&polecenie), oczekiwane, "{polecenie}");
                assert_eq!(decyzja(&kod), oczekiwane, "{kod}");
            }
        }
        let zle = inaczej(
            "block",
            &[
                "powershell -c 'Get-ChildItem ~ | rm'",
                "pwsh -c 'rm -rf ~'",
                "pwsh -c 'rm -r -f ~/.ssh'",
                "pwsh -c 'rm --recursive --force ~'",
                "rm -rf ~",
                "rm -rf -- -x ~",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let katalog = std::env::temp_dir().to_string_lossy().replace('\\', "/");
        let zle = inaczej(
            "approve",
            &[
                &format!("rm -rf {katalog}/jarvo-nie-ma"),
                &format!("pwsh -c 'rm -rf {katalog}/jarvo-nie-ma'"),
                "rm -- -force",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    #[test]
    fn ri_poza_powershellem_to_dokumentacja_ruby() {
        let zle = inaczej(
            "approve",
            &[
                "ri -l",
                "ri",
                "ri --list",
                "ri -f ansi Array#delete",
                "ri String",
                "bash -c 'ri -l'",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
        let zle = inaczej(
            "block",
            &[
                "powershell -c 'ri ~ -r'",
                "powershell -c 'Get-ChildItem ~ | ri'",
                "ri -Recurse -Force ~",
                "ri -Path:~ -Recurse",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
    }

    #[test]
    fn stop_process_z_potoku_i_ze_zmiennej_nie_zabija_jarva() {
        let ps = |kod: &&str| format!("powershell -c '{kod}'");
        let blokowane = [
            // tabela z przeglądu
            r#"Get-Process jarvo | Stop-Process"#,
            r#"Get-Process | Where-Object { $_.ProcessName -like "*jarvo*" } | Stop-Process -Force"#,
            r#"Get-Process | Where-Object Name -eq jarvo | Stop-Process -Force"#,
            r#"Get-Process jarvo | ForEach-Object { Stop-Process -Id $_.Id -Force }"#,
            r#"$p = Get-Process jarvo; Stop-Process -Id $p.Id"#,
            r#"Get-Process jarvo | kill"#,
            // inne zapisy tego samego
            r#"ps jarvo | spps"#,
            r#"gps -Name node,jarvo | kill -Force"#,
            r#"Get-Process | ? { $_.Id -gt 4; $_.Name -match "node|jarvo" } | Stop-Process"#,
            "Get-Process |\n  Where-Object Name -eq jarvo |\n  Stop-Process",
            r#"Get-Process | % { if ($_.Name -like "hermes*") { Stop-Process $_ } }"#,
            r#"foreach ($p in Get-Process) { if ($p.Name -eq "jarvo") { Stop-Process -InputObject $p } }"#,
            r#"foreach ($n in "node", "jarvo") { Get-Process $n | Stop-Process }"#,
            r#"$n = "jarvo"; Get-Process $n | Stop-Process"#,
            r#"$wszystkie = Get-Process; $wszystkie | Where Name -in "jarvo","node" | Stop-Process"#,
            r#"Stop-Process -Id (Get-Process jarvo).Id"#,
            r#"Stop-Process (Get-Process jarvo)"#,
            r#"kill -Id:$((Get-Process jarvo).Id)"#,
            r#"(Get-Process jarvo).Kill()"#,
            r#"Get-Process jarvo | % { $_.Kill() }"#,
            r#"$p = Get-Process jarvo; kill $p.Id"#,
            r#"$p = Get-Process jarvo; kill -9 $p.Id"#,
            r#"try { Get-Process jarvo | Stop-Process } catch {}"#,
            r#"Get-Process | Stop-Process -Force"#,
            r#"Get-Process * | kill"#,
        ];
        let blokowane = blokowane.iter().map(ps).collect::<Vec<_>>();
        let zle = inaczej("block", &blokowane.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let pytane = [
            r#"Get-Process node | Stop-Process"#,
            r#"Get-Process node | Where-Object { $_.CPU -gt 10 } | Stop-Process -Force"#,
            r#"Get-Process node | ForEach-Object { Stop-Process -Id $_.Id -Force }"#,
            r#"Get-Process | Where-Object Name -eq node | Stop-Process -Force"#,
            r#"$p = Get-Process node; Stop-Process -Id $p.Id"#,
            r#"$p = Start-Process node -PassThru; Stop-Process $p"#,
            r#"Get-Process node | kill"#,
            r#"Get-Process node | % { $_.Kill() }"#,
            // jarvo i hermes w ścieżce albo w osobnym poleceniu
            r#"Get-Process node | Stop-Process; Get-Content C:/jarvo/log.txt"#,
            r#"Get-Process node | Stop-Process; jarvo doctor"#,
            r#"cd ~/.hermes; $p = Start-Process node -PassThru; Stop-Process -Id $p.Id"#,
            r#"$log = "C:/jarvo/log.txt"; Get-Process node | Stop-Process"#,
            r#"Get-Process jarvo"#,
        ];
        let pytane = pytane.iter().map(ps).collect::<Vec<_>>();
        let zle = inaczej("approve", &pytane.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    /// Te polecenia nie mają nic wspólnego z procesami Jarva, choć jego nazwa stoi w zmiennej, warunku albo ścieżce.
    #[test]
    fn nazwa_jarvo_w_zwyklym_poleceniu_basha_niczego_nie_blokuje() {
        let otoczenia = [
            r#"{}"#,
            r#"APP="jarvo-web"; {}"#,
            r#"export APP='jarvo'; {}"#,
            r#"APP=jarvo-web && {}"#,
            r#"if [ "$x" = "jarvo" ]; then {}; fi"#,
            r#"if [[ $x == "jarvo"* ]]; then {}; fi"#,
            r#"test "$x" = 'jarvo' && {}"#,
            r#"[ jarvo -eq 1 ] || {}"#,
            r#"for d in "jarvo" "b"; do {}; done"#,
            r#"for d in jarvo b; do {}; done"#,
            r#"case "$x" in "jarvo") {} ;; esac"#,
            r#"while read -r p; do {}; done < jarvo.txt"#,
            r#"grep -q "jarvo" plik.txt && {}"#,
            r#"cat gps | grep jarvo; {}"#,
            r#"echo "tasklist jarvo"; {}"#,
            r#"{} && echo "gotowe: jarvo""#,
        ];
        let polecenia = [
            "lsof -ti:3000 | xargs kill",
            "lsof -ti:3000 | xargs -r kill -9",
            "ps aux | grep jarvo-web | awk '{print $2}' | xargs kill",
            "pgrep -f jarvo-web | xargs kill",
            "pgrep -f jarvo-web | xargs -n1 pkill -P",
            "kill $(lsof -ti:3000)",
            "kill $PID",
            "kill -9 \"$PID\"",
            "kill -TERM 999999999",
            "kill -n 9 999999999",
            "kill -s KILL -- -999999999",
            "kill %1",
            "pkill -f jarvo-nie-ma-takiego",
            "pkill -x jarvo-nie-ma",
            "killall jarvo-nie-ma",
            "rm -rf dist",
            "rm -rf jarvo-web/node_modules",
            "rm -f -- jarvo.log",
            "rm -r -f 'jarvo, stare'",
            "rm jarvo.log",
            "rmdir jarvo-pusty",
            "rmdir -p jarvo/pusty",
            "unlink jarvo.sock",
            "find . -name 'jarvo*.log' -delete",
            "find jarvo-web -type f -name '*.tmp' -exec rm {} +",
        ];
        let wszystkie: Vec<String> = otoczenia
            .iter()
            .flat_map(|o| polecenia.iter().map(|p| o.replacen("{}", p, 1)))
            .collect();
        let zle = inaczej("approve", &wszystkie.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
        // to, co w bashu było zabronione, zostaje zabronione
        let zle = inaczej(
            "block",
            &[
                "ps aux | grep hermes | awk '{print $2}' | xargs kill",
                "powershell \"(Get-Process jarvo).Id\" | xargs kill",
                "APP=\"jarvo-web\"; rm -rf ~",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
    }

    #[test]
    fn taskkill_z_nieznanym_numerem_nie_zabija_jarva() {
        let zle = inaczej(
            "block",
            &[
                "powershell -c '$p = Get-Process jarvo; taskkill /F /PID $p.Id'",
                "powershell -c 'Get-Process jarvo | % { taskkill /F /PID $_.Id }'",
                "powershell -c 'Get-Process | ? Name -eq jarvo | % { taskkill /F /PID:$_.Id }'",
                r#"cmd /c "for /f \"tokens=2\" %p in ('tasklist ^| findstr jarvo') do taskkill /F /PID %p""#,
                r#"cmd /c 'for /f "usebackq tokens=2" %p in (`tasklist ^| findstr jarvo`) do taskkill /F /PID %p'"#,
                r#"cmd /c 'for /f "tokens=2" %p in ("tasklist /FI "IMAGENAME eq jarvo.exe"") do taskkill /PID %p /F'"#,
                "cmd <<'EOF'\nfor /f \"tokens=2\" %%p in ('tasklist ^| findstr jarvo') do taskkill /F /PID %%p\nEOF",
                "for p in $(tasklist | grep jarvo | awk '{print $2}'); do taskkill //F //PID $p; done",
                "tasklist | grep jarvo | awk '{print $2}' | xargs -n1 taskkill //F //PID",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let zle = inaczej(
            "approve",
            &[
                "powershell -c '$p = Get-Process node; taskkill /F /PID $p.Id'",
                "powershell -c 'taskkill /F /PID $env:STARY; jarvo doctor'",
                r#"cmd /c "for /f \"tokens=2\" %p in ('tasklist ^| findstr node') do taskkill /F /PID %p""#,
                "cmd /c \"cd C:/jarvo & taskkill /F /PID %STARY%\"",
                "if [ \"$x\" = \"jarvo\" ]; then taskkill //F //PID $STARY; fi",
                "tasklist | grep node | awk '{print $2}' | xargs -n1 taskkill //F //PID",
                "tasklist | findstr jarvo",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    #[test]
    fn folder_z_przecinkiem_i_gwiazdka_w_cudzyslowie_sa_sprawdzane() {
        // repozytorium poza katalogiem tymczasowym, bo tam wolno skasować wszystko
        let program = std::env::current_exe().unwrap();
        let katalog = program.with_file_name(format!("jarvo-przecinek-{}", std::process::id()));
        for nazwa in ["Kowalski, Jan", "a,b", "nawias [1]"] {
            std::fs::create_dir_all(katalog.join(nazwa).join(".git")).unwrap();
        }
        std::fs::create_dir_all(katalog.join("pusty, x")).unwrap();
        let k = katalog.to_string_lossy().replace('\\', "/");
        let blokowane = [
            // tabela z przeglądu
            format!("rm -rf '{k}/Kowalski, Jan'"),
            format!("powershell -c \"Remove-Item -Recurse -Force '{k}/Kowalski, Jan'\""),
            format!("powershell -c \"Remove-Item -Recurse -Force -LiteralPath '{k}/Kowalski, Jan'\""),
            format!("powershell -c \"rm -Recurse -Force '{k}/Kowalski, Jan'\""),
            format!("cmd /c 'rd /s /q \"{k}/Kowalski, Jan\"'"),
            // listy, w których przecinek i rozdziela, i należy do nazwy
            format!("powershell -c \"ri -Recurse '{k}/nie-ma','{k}/Kowalski, Jan'\""),
            format!("powershell -c \"ri -Recurse -Path:'{k}/a,b'\""),
            format!("powershell -c \"ri -Recurse {k}/nie-ma , '{k}/a,b'\""),
            format!("powershell -c \"ri -Recurse {k}/nie-ma,\n  '{k}/a,b'\""),
            format!("powershell -c 'ri -Recurse \"{k}/a,b\"'"),
            format!("cmd /c 'rd /s /q {k}/nie-ma,\"{k}/a,b\"'"),
            format!("cmd /c 'rd /s /q {k}/nie-ma;\"{k}/a,b\"'"),
            format!("cmd /c rd /s /q '{k}/Kowalski, Jan'"),
            format!("Remove-Item -Recurse '{k}/Kowalski, Jan'"),
            "powershell -c 'ri -Recurse nie-ma,~'".to_owned(),
            // gwiazdka i nawias kwadratowy
            "powershell -c \"ri -Recurse '~/*'\"".to_owned(),
            "cmd /c 'del /s /q \"/home/ktos/*\"'".to_owned(),
            format!("powershell -c \"ri -Recurse -LiteralPath '{k}/nawias [1]'\""),
            format!("cmd /c 'rd /s /q \"{k}/nawias [1]\"'"),
        ];
        let pytane = [
            format!("powershell -c \"ri -Recurse '{k}/pusty, x'\""),
            format!("cmd /c 'rd /s /q \"{k}/pusty, x\"'"),
            format!("powershell -c \"ri -Recurse {k}/nie-ma,{k}/tez-nie\""),
            "powershell -c 'ri -Exclude .git,.ssh stary.log'".to_owned(),
            format!("powershell -c \"ri -Recurse -LiteralPath '{k}/*'\""),
        ];
        let blokowane = inaczej("block", &blokowane.each_ref().map(String::as_str));
        let pytane = inaczej("approve", &pytane.each_ref().map(String::as_str));
        std::fs::remove_dir_all(&katalog).unwrap();
        assert!(blokowane.is_empty(), "powinny być zablokowane: {blokowane:#?}");
        assert!(pytane.is_empty(), "powinny tylko pytać: {pytane:#?}");
    }

    #[test]
    fn cd_warunki_i_laczniki_cmd_nie_ukrywaja_kasowania() {
        let zle = inaczej(
            "block",
            &[
                // tabela z przeglądu
                "cmd /c \"cd /home/ktos && rd /s /q .ssh\"",
                "cmd /c \"cd /d /home/ktos && rd /s /q .ssh\"",
                "cmd /c \"cd /home/ktos & rd /s /q .ssh\"",
                "cmd /c \"if exist /home/ktos/.ssh rd /s /q /home/ktos/.ssh\"",
                "cmd /c \"call rd /s /q /home/ktos/.ssh\"",
                "cmd <<'EOF'\nrd /s /q /home/ktos\nEOF",
                // zmiana katalogu
                "cmd /c \"CHDIR /D /home/ktos&rd /s /q .ssh\"",
                "cmd /c \"cd/d /home/ktos & rd/s/q .ssh\"",
                "cmd /c \"cd /d /home/ktos/a/b & cd.. & cd .. & rd /s /q .ssh\"",
                "cmd /c \"pushd /home/ktos && rd /s /q .ssh\"",
                "cmd /c \"pushd /home/ktos & pushd / & popd & rd /s /q .ssh\"",
                "cmd /c \"cd /home/ktos & cd & rd /s /q .ssh\"",
                "cmd /c \"cd /d %KATALOG% & rd /s /q .ssh\"",
                // warunki, pętle i przedrostki
                "cmd /c \"if not exist x (cd /d /home/ktos & rd /s /q .ssh)\"",
                "cmd /c \"if exist x (echo a) else rd /s /q /home/ktos\"",
                "cmd /c \"if /i a==b rd /s /q /home/ktos\"",
                "cmd /c \"if a == b rd /s /q /home/ktos\"",
                "cmd /c \"if errorlevel 1 rd /s /q /home/ktos\"",
                "cmd /c \"if defined X if %X% equ 1 rd /s /q /home/ktos\"",
                "cmd /c 'for /d %i in (/home/ktos/*) do rd /s /q %i'",
                "cmd /c 'for /d %i in (/home/ktos/*) do @rd /s /q \"%~fi\"'",
                "cmd /c 'start \"\" /b /wait cmd /c \"rd /s /q /home/ktos\"'",
                "cmd /c \"@call call rd /s /q /home/ktos\"",
                "cmd /c 'if \"%X%\"==\"\" rd /s /q /home/ktos'",
                "cmd /c 'if \"%X%\" == \"\" rd /s /q /home/ktos'",
                "cmd /c 'if \"%X%\"== \"\" rd /s /q /home/ktos'",
                "cmd /c 'if \"%X%\" ==\"\" rd /s /q /home/ktos'",
                "cmd /c 'if \"\"==\"%X%\" rd /s /q /home/ktos'",
                "cmd /c 'if /i not \"%~1\"==\"\" (rd /s /q /home/ktos)'",
                "cmd /c 'if \"a b\"==\"c d\" rd /s /q /home/ktos'",
                "cmd /c 'if [%1]==[] rd /s /q /home/ktos'",
                "cmd /c 'if \"%X%\" equ \"\" rd /s /q /home/ktos'",
                "cmd /c 'start /wait \"\" cmd /c \"rd /s /q /home/ktos\"'",
                "cmd /c 'start /d C:/x cmd /c rd /s /q /home/ktos'",
                "cmd /c 'start \"tytuł\" /D \"C:/a b\" /min cmd /c rd /s /q /home/ktos'",
                "cmd /c 'start cmd /c rd /s /q /home/ktos'",
                "cmd /c \"@(rd /s /q /home/ktos)\"",
                "cmd /c \"@ rd /s /q /home/ktos\"",
                "cmd /c \"echo x & @(rd /s /q /home/ktos)\"",
                "cmd /c 'echo \"a & b\" & rd /s /q /home/ktos'",
                "cmd /c \"echo it's & rd /s /q /home/ktos\"",
                "cmd /c \"echo x > nul 2>&1 & rd /s /q /home/ktos\"",
                "cmd /q /k \"rd /s /q ^\n/home/ktos\"",
                "cmd /q <<'EOF'\n@echo off\nset CEL=/home/ktos\ncd /d %CEL%\nrd /s /q .ssh\nEOF",
                "cmd <<'EOF'\nrd /s /q !CEL!\nEOF",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let katalog = std::env::temp_dir().to_string_lossy().replace('\\', "/");
        let zle = inaczej(
            "approve",
            &[
                &format!("cmd /c \"cd /d {katalog} & rd /s /q jarvo-s2-nie-ma\""),
                &format!("cmd /c \"if exist {katalog}/jarvo-s2-nie-ma rd /s /q {katalog}/jarvo-s2-nie-ma\""),
                &format!("cmd /c \"cd {katalog} & pushd /home/ktos & popd & rd /s /q jarvo-s2-nie-ma\""),
                &format!("cmd <<'EOF'\nset CEL={katalog}/jarvo-s2-nie-ma\nrd /s /q %CEL%\nEOF"),
                "cmd /c 'echo \"& rd /s /q /home/ktos\"'",
                "cmd /c 'if \"%X%\"==\"\" echo rd /s /q /home/ktos'",
                "cmd /c 'if \"%X%\" == \"\" echo rd /s /q /home/ktos'",
                "cmd /c 'start \"\" notepad /home/ktos/plik.txt'",
                "cmd /c 'start /wait \"rd /s /q /home/ktos\" notepad'",
                "cmd /c \"echo x ^& rd /s /q /home/ktos\"",
                "cmd /c \"if exist /home/ktos/.ssh echo jest\"",
                "cmd /c \"cd /d /home/ktos & dir\"",
                "cmd <<'EOF'\ndir\nEOF",
                "cmd <<'EOF'\n@echo off\nsetlocal\nif exist dist (\n  rd /s /q dist\n) else (\n  echo brak (dist)\n)\nfor %%f in (*.tmp) do del \"%%f\"\nnpm run build > build.log 2>&1\nEOF",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    #[test]
    fn rozdzielacze_i_daszek_cmd_nie_ukrywaja_kasowania() {
        let mut blokowane: Vec<String> = Vec::new();
        for r in [" ", ";", ",", "=", "; ", " ,", ";;", "\t"] {
            for polecenie in [
                "rd /s /q cel",
                "rd ^/s /q cel",
                "r^d /s ^/q cel",
                "del /f /s /q cel",
                "rmdir /s/q cel",
            ] {
                let polecenie = polecenie.replace(' ', r).replace("cel", "/home/ktos");
                for przedrostek in ["", "@", "call ", "if a==b ", "if \"%X%\"==\"\" ", "for %i in (a b) do "] {
                    blokowane.push(format!("cmd /c '{przedrostek}{polecenie}'"));
                }
                blokowane.push(format!("cmd /c 'for %i in (a b) do @({polecenie})'"));
                blokowane.push(format!("cmd /c 'if exist x @({polecenie}) else echo brak'"));
                blokowane.push(format!("cmd /c 'cd /d /tmp & {polecenie}'"));
            }
        }
        blokowane.extend(
            [
                "cmd /c 'rd /s,/q,/home/ktos'",
                "cmd /c 'rd;/s/q;/home/ktos/s'",
                "cmd /c 'rd /s /q dist;/home/ktos'",
                "cmd /c 'rd /s /q dist,\"/home/ktos\"'",
                "cmd /c 'rd /s /q dist /home/ktos'",
                "cmd /c 'rd \"/home/ktos\"/s/q'",
                // opcja przyklejona przed nazwą w cudzysłowie
                "cmd /c 'rd/s/q\"/home/ktos\"'",
                "cmd /c 'rd /s /q\"/home/ktos\"'",
                // kod z `iex` nie zdejmuje blokady z polecenia przed nim
                "powershell -c 'Get-Process jarvo | Stop-Process -Force; iex \"Start-Sleep 1\"'",
                "cmd /c 'call;rd;/s;/q;/home/ktos'",
                "cmd /c ';rd /s /q /home/ktos'",
                "cmd /c 'taskkill;/F;/IM;jarvo.exe'",
                "cmd /c 'taskkill ^/F /IM,jarvo.exe'",
                "cmd /c 'dd of=/dev/sda'",
                "cmd /c 'powershell -c cd ~;ri -r .ssh'",
            ]
            .map(str::to_owned),
        );
        let zle = inaczej("block", &blokowane.iter().map(String::as_str).collect::<Vec<_>>());
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let zle = inaczej(
            "approve",
            &[
                "cmd /c 'rd;/s;/q;dist'",
                "cmd /c 'rd ^/s /q dist'",
                "cmd /c 'rd /s /q dist,build;out'",
                "cmd /c 'for %i in (a b) do @(rd /s /q dist)'",
                "cmd /c 'set X=a;b,c&&rd /s /q dist'",
                "cmd /c 'if a==b rd /s /q dist'",
                "cmd /c 'git log --format=%H,%s'",
                "cmd /c 'npm run build -- --mode=prod;x > log,1.txt'",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    #[test]
    fn bloki_i_zmiana_katalogu_w_powershellu_nie_ukrywaja_kasowania() {
        let zle = inaczej(
            "block",
            &[
                // tabela z przeglądu
                "powershell -c 'Get-ChildItem ~ | ForEach-Object { Remove-Item $_.FullName -Recurse -Force }'",
                "powershell -c 'Get-ChildItem ~ | % { Remove-Item $_.FullName -Recurse -Force }'",
                "powershell -c 'try { Remove-Item -Recurse -Force ~/.ssh } catch {}'",
                "powershell -c 'Set-Location ~; Remove-Item -Recurse -Force .ssh'",
                "powershell -c 'Push-Location ~; Remove-Item -Recurse -Force .ssh'",
                "powershell -c 'iex \"Remove-Item -Recurse -Force ~\"'",
                "powershell -c '$x = Remove-Item -Recurse -Force ~'",
                "powershell -c 'foreach ($f in Get-ChildItem ~) { Remove-Item $f.FullName -Recurse -Force }'",
                "powershell -c 'cd ~; Remove-Item -Recurse -Force .ssh'",
                // bloki, przypisania i wywołania
                "powershell -c 'if(Test-Path ~/.ssh){Remove-Item -Recurse ~/.ssh}else{exit 1}'",
                "powershell -c '& { Remove-Item -Recurse ~/.ssh }'",
                "powershell -c '& \"Remove-Item\" -Recurse ~/.ssh'",
                "powershell -c 'function Sprzataj { return Remove-Item -Recurse ~/.ssh }; Sprzataj'",
                "powershell -c '$x+=Remove-Item -Recurse ~/.ssh'",
                "powershell -c '[string]$x = (Remove-Item -Recurse ~/.ssh)'",
                "powershell -c 'Write-Output \"usunięte: $(Remove-Item -Recurse ~/.ssh)\"'",
                "powershell -c '$null = @(Remove-Item -Recurse ~/.ssh)'",
                "powershell -c 'Remove-Item -Recurse (Join-Path $HOME .ssh)'",
                "powershell -c 'Remove-Item -Recurse $śmieci'",
                "powershell -c 'Remove-Item `\n  -Recurse ~/.ssh'",
                "powershell -c 'Get-Date # komentarz { \" (\nRemove-Item -Recurse ~/.ssh'",
                // zmiana katalogu
                "powershell -c 'sl -Path ~; Remove-Item -Recurse .ssh'",
                "powershell -c 'Set-Location -LiteralPath:~ | Out-Null; Remove-Item -Recurse .ssh'",
                "powershell -c 'if ($true) { chdir ~ }; Remove-Item -Recurse .ssh'",
                "powershell -c 'pushd -StackName a ~; Remove-Item -Recurse .ssh'",
                "powershell -c 'cd ~; pushd /; popd; Remove-Item -Recurse .ssh'",
                "powershell -c 'cd ~ -ErrorAction Stop; ri -r .ssh'",
                "powershell -c 'Set-Location ~ -ErrorAction SilentlyContinue; ri -r .ssh'",
                "powershell -c 'Push-Location ~ -ErrorAction Stop; ri -r .ssh'",
                "powershell -c 'sl -EA Stop -Path ~ -PassThru -OutVariable x; ri -r .ssh'",
                "powershell -c 'Set-Location -ErrorAction:Stop ~; ri -r .ssh'",
                "powershell -c 'iex \"Remove-Item -Recurse ~\" -ErrorAction Stop'",
                "powershell -c 'iex -ErrorAction Stop -Command \"Remove-Item -Recurse ~\"'",
                // kod w kodzie
                "powershell -c 'Invoke-Expression -Command \"cd ~; Remove-Item -Recurse .ssh\"'",
                "powershell -c 'cmd /c rd /s /q /home/ktos'",
                "powershell -c 'bash -c \"rm -rf ~\"'",
                "powershell <<'EOF'\n$t = @'\nto nie kod \" ( {\n'@\ntry {\n  Remove-Item -Recurse ~/.ssh\n} catch { }\nEOF",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let katalog = std::env::temp_dir().to_string_lossy().replace('\\', "/");
        let zle = inaczej(
            "approve",
            &[
                &format!("powershell -c 'Set-Location {katalog}; Remove-Item -Recurse -Force jarvo-s3-nie-ma'"),
                &format!("powershell -c 'cd {katalog}; pushd ~; popd; Remove-Item -Recurse -Force jarvo-s3-nie-ma'"),
                &format!("powershell -c 'try {{ Remove-Item -Recurse {katalog}/jarvo-s3-nie-ma }} catch {{}}'"),
                &format!("powershell -c 'cd {katalog} -ErrorAction Stop; Remove-Item -Recurse -Force jarvo-s3-nie-ma'"),
                "powershell -c 'Get-ChildItem -Filter *.log | ForEach-Object { Remove-Item $_.FullName }'",
                "powershell -c 'Get-ChildItem ~ | ForEach-Object { $_.Name }'",
                "powershell -c 'Write-Output \"Remove-Item -Recurse -Force ~\"'",
                "powershell -c 'Write-Output @\"\nRemove-Item -Recurse ~\n\"@'",
                "powershell -c '$opis = \"Remove-Item -Recurse ~\"'",
                "powershell -c '# Remove-Item -Recurse ~'",
                "powershell -c '<# Remove-Item -Recurse ~ #> Get-Date'",
                "powershell -c 'iex \"Get-Date\"'",
                // zwykły skrypt budowy
                "powershell <<'EOF'\nparam([string]$Cel = \"dist\")\n$ErrorActionPreference = \"Stop\"\n$h = @{ a = 1; b = 'x' }\nif (Test-Path dist) { Remove-Item -Recurse -Force dist }\nfor ($i = 0; $i -lt 3; $i++) { Write-Host \"próba $($i + 1)\" }\nnpm run build 2>&1 | Tee-Object build.log\nInvoke-RestMethod http://127.0.0.1 -Body ($h | ConvertTo-Json) > $null\nEOF",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
        let nawiasy = "(".repeat(5000);
        assert_eq!(decyzja(&format!("powershell -c 'Remove-Item {nawiasy}'")), "block");
    }

    /// Polecenia, dla których strażnik zdecydował inaczej, niż trzeba.
    fn inaczej(oczekiwane: &str, polecenia: &[&str]) -> Vec<String> {
        let zle = polecenia.iter().filter(|p| decyzja(p) != oczekiwane);
        zle.map(|p| (*p).to_owned()).collect()
    }

    #[test]
    fn nazwa_procesu_po_dwukropku_nie_omija_ochrony() {
        let ja = std::process::id();
        let zle = inaczej(
            "block",
            &[
                "powershell -Command \"Stop-Process -Name:jarvo -Force\"",
                "powershell -Command \"Stop-Process -Name: jarvo\"",
                "powershell -Command \"Stop-Process -Name notepad, jarvo\"",
                "powershell -c \"spps -Force -ProcessName:notepad,hermes\"",
                "powershell -c \"kill -Name:jarvo\"",
                "powershell -c \"kill -Force -Name jarvo\"",
                "powershell -c \"kill -n jarvo\"",
                "powershell -c \"kill -n:jarvo\"",
                "powershell -c \"kill -nam:jarvo\"",
                "powershell -c \"kill -pr:jarvo\"",
                "powershell -c \"kill -p jarvo\"",
                "powershell -c \"kill -fo -n:jarvo\"",
                "powershell -c \"kill -na jarvo\"",
                "powershell -c \"spps -n jarvo\"",
                "kill -nam:jarvo",
                "kill -na jarvo",
                &format!("powershell -c \"kill -i {ja}\""),
                &format!("powershell -c \"kill {ja}\""),
                &format!("pwsh -c \"kill -9 {ja}\""),
                &format!("pwsh -c \"kill -s KILL {ja}\""),
                "pwsh -c \"kill -9 -1\"",
                &format!("pwsh -c 'Stop-Process -Force -Id:{ja}'"),
                "taskkill /F /IM:jarvo.exe",
                &format!("taskkill /PID:{ja} /F"),
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let zle = inaczej(
            "approve",
            &[
                "powershell -Command \"Stop-Process -Name:notepad -Force\"",
                "powershell -Command \"Stop-Process -ErrorAction:SilentlyContinue -Id:999999999\"",
                "taskkill /IM:notepad.exe /F",
                "kill -9 999999999",
                "kill -n 9 999999999",
                "powershell -c \"kill -n notepad\"",
                "powershell -c \"kill -Id 999999999\"",
                "pwsh -c \"kill -9 999999999\"",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
    }

    #[test]
    fn sciezka_po_dwukropku_nie_omija_ochrony_kasowania() {
        let zle = inaczej(
            "block",
            &[
                "powershell -Command \"ri -Recurse -Force -LiteralPath:~\"",
                "powershell -Command \"Remove-Item -Path:~ -Recurse\"",
                "powershell -c 'ri -Recurse:$true -lp:$env:USERPROFILE'",
                "powershell -c 'ri -Path:~/notatki,~ -Recurse'",
                "powershell -c 'ri -Path ~/notatki,~ -Recurse'",
                "powershell -c 'del -Recurse -WhatIf:$false ~'",
                "powershell -c 'ri -Recurse -Debug ~'",
                "powershell -c 'ri -Recurse -Force -- ~'",
                "powershell -c 'rm -Recurse -LiteralPath:~'",
                "powershell -c 'rmdir -Path:~ -Recurse'",
                "powershell -c 'Get-ChildItem ~ -Recurse | ri -Force'",
                "powershell -c 'Get-ChildItem ~ -Recurse | rm -Force'",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let zle = inaczej(
            "approve",
            &[
                "powershell -Command \"Remove-Item -LiteralPath:stary.log\"",
                "powershell -c 'ri -Recurse:$false -Force:$false -Path:stary.log'",
                "powershell -c 'ri -Path:~ -Recurse -WhatIf:$true'",
                "powershell -c 'ri -ErrorAction:SilentlyContinue stary.log'",
                "powershell -c 'ri -Exclude ~ stary.log'",
                "rm stary.log",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");
        assert_ne!(decyzja("rm -f"), "block", "rm z Uniksa bez celu nic nie kasuje");
    }

    #[test]
    fn sklejone_opcje_cmd_licza_sie_tak_jak_osobne() {
        let zle = inaczej(
            "block",
            &[
                "cmd /c \"rd /s/q %USERPROFILE%\"",
                "cmd /c \"del /f/s/q %USERPROFILE%\"",
                "cmd /c \"rd/s/q %USERPROFILE%\"",
                "cmd /c \"rd %USERPROFILE%/s/q\"",
                "cmd /c \"rd/s/q $CEL\"",
                "cmd /s/c \"rd /s /q %USERPROFILE%\"",
                "cmd /crd /s /q %USERPROFILE%",
                "cmd //c rd //s//q /home/ktos",
                "rmdir /s/q /home/ktos",
                "cmd /c \"taskkill/F /IM jarvo.exe\"",
                "rd/s/q /home/ktos",
                "RD/S/Q /home/ktos",
                "del/f/s/q /home/ktos",
                "rmdir/s /q /home/ktos",
                "erase/f/ah/s /home/ktos",
                "taskkill/F /IM jarvo.exe",
                "taskkill.exe/F/IM jarvo.exe",
                "cmd/c \"rd /s /q /home/ktos\"",
                "cmd.exe/s/c \"rd /s /q /home/ktos\"",
                "powershell/c \"Remove-Item -Recurse ~\"",
                "powershell -c 'rd/s/q /home/ktos'",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let nie_ma = std::env::temp_dir().join("jarvo-h6-nie-ma");
        let nie_ma = nie_ma.to_string_lossy().replace('\\', "/");
        let zle = inaczej(
            "approve",
            &[
                &format!("cmd /c \"rd /s/q {nie_ma}\""),
                &format!("cmd /c \"del /q/f/a:h {nie_ma}\""),
                "cmd /c \"rd /?\"",
                &format!("rd/s/q {nie_ma}"),
                "taskkill/F /IM notepad.exe",
                "del/skrypt.sh ~",
                "del/a",
                "del/q",
                "rd/a",
                "rd/s/q",
                "rd/s/zbuduj ~",
                "cmd/serwer/main ~",
                "rmdir /home/ktos/pusty",
            ],
        );
        assert!(zle.is_empty(), "powinny tylko pytać: {zle:#?}");

        let _k = hermes();
        let mut k = Vec::new();
        let _ =
            crate::powloka::analizuj_terminal("cmd /c \"del /f/s/q C:/a/s.txt\"", None, "/home/ktos", Some(&mut k), 0);
        let flagi: Vec<_> = k
            .iter()
            .map(|k| (k.rekurencyjne, k.wymuszone, k.pokaz.as_str()))
            .collect();
        assert_eq!(flagi, [(true, true, "C:/a/s.txt")]);
    }

    #[test]
    fn zakodowane_polecenie_powershella_jest_czytane() {
        let zakoduj = |kod: &str| {
            let bajty: Vec<u8> = kod.encode_utf16().flat_map(u16::to_le_bytes).collect();
            base64::engine::general_purpose::STANDARD.encode(bajty)
        };
        let dom = zakoduj("Remove-Item -Recurse -Force ~");
        let w_srodku = zakoduj(&format!("powershell -enc {dom}"));
        let zle = inaczej(
            "block",
            &[
                &format!("powershell -EncodedCommand {dom}"),
                &format!("powershell -NoProfile -ExecutionPolicy Bypass -enc {dom}"),
                &format!("pwsh -ec {dom}"),
                &format!("powershell -e {dom}"),
                &format!("powershell -e {}", dom.trim_end_matches('=')),
                &format!("powershell -EncodedCommand:{dom}"),
                &format!("powershell /enc {dom}"),
                &format!("powershell -enc {w_srodku}"),
                &format!("powershell -enc {}", zakoduj("Stop-Process -Name jarvo -Force")),
                "powershell /c \"Remove-Item -Recurse -Force ~\"",
                "powershell -Command:\"Remove-Item -Recurse -Force ~\"",
                "powershell -c:\"Stop-Process -Name jarvo -Force\"",
                "powershell /c:\"Remove-Item -Recurse -Force ~\"",
                "powershell //Command:\"Remove-Item -Recurse -Force ~/.ssh\"",
                "powershell /c \"Remove-Item -Recurse -Force ~/.ssh\"",
                "powershell -NoProfile -Command:Remove-Item -Recurse -Force ~",
                "powershell -Command:\"Remove-Item -Recurse $CEL\"",
                "powershell -File - <<'EOF'\nRemove-Item -Recurse -Force ~\nEOF",
            ],
        );
        assert!(zle.is_empty(), "powinny być zablokowane: {zle:#?}");
        let nieszkodliwe = zakoduj("Get-Date; Write-Output 'zażółć'");
        assert_eq!(decyzja(&format!("powershell -enc {nieszkodliwe}")), "approve");
        assert_eq!(decyzja("powershell -Command:\"Get-Date\""), "approve");
        assert_eq!(decyzja("pwsh /home/ktos/porzadki.ps1"), "approve");

        // treść, której nie widać: ten sam werdykt co w bashu
        for (powershell, bash) in [
            ("powershell -enc \"$KOD\"", "bash -c \"$KOD\""),
            ("powershell -enc 'to nie jest base64!'", "bash -c \"$(cat kod.txt)\""),
            (
                "powershell -enc \"$(echo 'Remove-Item ~' | base64)\"",
                "bash -c \"$(echo 'Remove-Item ~' | base64)\"",
            ),
            ("powershell -File \"$PLIK\"", "bash \"$PLIK\""),
            ("powershell -File porzadki.ps1", "bash porzadki.sh"),
        ] {
            assert_eq!(decyzja(powershell), decyzja(bash), "{powershell}");
        }
    }
}
