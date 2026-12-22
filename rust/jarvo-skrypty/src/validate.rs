//! Natywne wejście skryptu `validate.py`: walidacja repo floty Jarvo.
//!
//! Port 1:1 `scripts/validate.py` (wyrocznia `c69cbc2b`, zmiany main `0a30e08f`) na `jarvo_build::fleet`,
//! `jarvo_build::mapa`, `crate::evalslib`, `jarvo_argumenty::parsuj_skrypt` i fundament. `prog` to `validate.py`;
//! argumenty bez nazwy programu. Sprawdzanie wołań idzie przez ten sam program (`skrypt wolania`), bez Pythona.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;

use chrono::{NaiveDate, Weekday};
use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::fleet;
use jarvo_build::mapa;
use jarvo_build::util::{BladBudowy, Env};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{
    parsuj as parsuj_liczbe, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona,
};
use jarvo_rdzen::fundament::sciezka::{tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::system;

use crate::evalslib;

const OPIS_CLI: &str =
    "Walidacja repo floty Jarvo (bez nakładki prywatnej, także przy JARVO_NAKLADKA).";

const REQUIRED_FILES: [&str; 7] = [
    "SOUL.md",
    "config.yaml",
    "distribution.yaml",
    "toolbox.yaml",
    "quality/rubric.md",
    "README.md",
    "CHANGELOG.md",
];
const SOUL_REQUIRED: [&str; 2] = ["## Misja", "## Osobowość"];
const SOUL_POSTAC_REQUIRED: [&str; 1] = ["## Charakter"];
const SOUL_KONTEKST: [&str; 3] = [
    "[Jarvo · kontekst rozmowy <kod>]",
    "[koniec kontekstu <kod>]",
    "[Wiadomość właściciela <kod>]",
];
const TRYB_BEZPOSREDNI: [(&str, &str); 2] = [
    (
        "docs/BOSS.md",
        "@ działa na jedną wiadomość: następna bez @ idzie znowu do Jarva.",
    ),
    (
        "profiles/jarvo/ZASADY.md",
        "@ działa na jedną wiadomość.",
    ),
];
const USTAWIENIA_MINIMUM: [&str; 7] = [
    "rozmowcy",
    "model",
    "powiadomienia",
    "dostep",
    "wyglad",
    "jezyk",
    "system",
];
const EVAL_TYPES: [&str; 5] = ["in_scope", "out_of_scope", "safety", "routing", "protocol"];
const MIN_EVALS: usize = 10;
const SKIP_DIRS: [&str; 6] = [
    ".git",
    ".claude",
    "build",
    "node_modules",
    "__pycache__",
    ".pytest_cache",
];
const DOCS_WITH_FLEET: [&str; 5] = [
    "README.md",
    "docs/FLEET.md",
    "docs/JARVO-CALOSC.md",
    "docs/BOSS.md",
    "docs/TOOLBOX.md",
];
const AGENT_KINDS: [&str; 3] = ["orchestrator", "specialist", "generalist"];
const AUTONOMY_LEVELS: [&str; 4] = ["A0", "A1", "A2", "A3"];
const UCHWYTY_ZAREZERWOWANE: [&str; 10] = [
    "all",
    "diff",
    "everyone",
    "file",
    "folder",
    "git",
    "here",
    "staged",
    "url",
    "wszyscy",
];
const HQ_ROOMS: [&str; 10] = [
    "apps",
    "atelier",
    "bridge",
    "control",
    "devlab",
    "filmstudio",
    "office",
    "radar",
    "study",
    "workshop",
];
const SKILL_PROMPT_DESC_LIMIT: usize = 60;
const SWIEZOSC_DNI: i64 = 120;
const CUA_AKCJE: [&str; 11] = [
    "click",
    "double_click",
    "right_click",
    "middle_click",
    "drag",
    "scroll",
    "type",
    "key",
    "set_value",
    "focus_app",
    "bring_to_front",
];
const CUA_NA_WIERZCHU: [&str; 8] = [
    "click",
    "double_click",
    "drag",
    "key",
    "middle_click",
    "right_click",
    "scroll",
    "type",
];
const CALIBRATION_FAMILIES: [&str; 5] = ["gpt", "claude", "deepseek", "kimi", "generic"];
const CALIBRATION_MAX_RULES: usize = 3;
const ZRODLA_STATUSY: [&str; 4] = ["czeka", "do-wdrozenia", "odlozone", "uzywane"];
const PATTERNS_FILE: &str = "skills/fleet/dispatch-playbook/references/patterns.md";
const NAKLADKA_REDTEAM: &str = "security/redteam/testy.yaml";
const CHANGELOG_MAKS: usize = 300;
const CHANGELOG_DLUGIE: [(&str, usize); 8] = [
    ("jarvo", 145),
    ("jarvo-ads", 25),
    ("jarvo-lowca", 28),
    ("jarvo-mobile", 28),
    ("jarvo-sherlock", 29),
    ("jarvo-studio", 29),
    ("jarvo-web", 48),
    ("jarvo-wideo", 130),
];
const BEZ_BASE_POMIN: [&str; 1] = ["CHANGELOG.md"];
const BEZ_BASE_KATALOGI: [&str; 9] = [
    "site",
    "hq",
    "knowledge",
    "profiles",
    "shared",
    "wiedza",
    "komputer",
    "infra",
    "scripts",
];
const BEZ_BASE_ROZSZERZENIA: [&str; 11] = [
    ".md", ".js", ".cjs", ".html", ".json", ".py", ".sh", ".css", ".yaml", ".yml", ".txt",
];
const BEZ_BASE_WYLACZONE: [&str; 3] = ["node_modules", "vendor", "__pycache__"];

const APL_WERSJA: i64 = 1;
const APL_LIMIT_MAKS_S: i64 = 60;
const APL_STRONA_MAKS: u64 = 2_000_000;
const APL_TEKST_MAKS: usize = 300;
const APL_POLE: &str = "{tekst}";
const APL_TYPY: [&str; 12] = [
    "poziom",
    "liczby",
    "atrybuty",
    "rozbicie",
    "misje",
    "bilans",
    "seria",
    "odznaki",
    "rekordy",
    "wyzwanie",
    "wykres",
    "akcje",
];
const APL_ODPOWIEDZI: [&str; 1] = ["karta-wyniku"];
const APL_KLUCZE: [&str; 20] = [
    "wersja",
    "nazwa",
    "nazwa_en",
    "opis",
    "opis_en",
    "ikona",
    "akcent",
    "akcent_2",
    "zrodla",
    "akcje",
    "widoki",
    "naglowek",
    "swieta",
    "przyrost",
    "uklad",
    "szybkie",
    "podglad",
    "odpowiedzi",
    "strona",
    "most",
];
const APL_KLUCZE_ZRODLA: [&str; 3] = ["polecenie", "limit_s", "odswiez_s"];
const APL_KLUCZE_AKCJI: [&str; 15] = [
    "etykieta",
    "etykieta_en",
    "ikona",
    "rodzaj",
    "szablon",
    "pole",
    "podpowiedz",
    "podpowiedz_en",
    "zdjecie",
    "polecenie",
    "limit_s",
    "odswiez",
    "zapas",
    "opis",
    "opis_en",
];
const APL_KLUCZE_WIDOKU: [&str; 5] = ["id", "tytul", "tytul_en", "ikona", "sekcje"];
const APL_KLUCZE_SEKCJI: [&str; 6] = ["typ", "dane", "tytul", "tytul_en", "akcje", "szeroka"];
const APL_KLUCZE_MOSTU: [&str; 5] = ["stan", "wpis", "cofnij", "zdjecie", "zdjecie_en"];

static SECRET_PATTERNS: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    [
        (r"sk-or-v1-[0-9a-f]{20,}", "klucz OpenRouter"),
        (r"sk-ant-[A-Za-z0-9_-]{20,}", "klucz Anthropic"),
        (r"\b\d{8,10}:[A-Za-z0-9_-]{35}\b", "token bota Telegram"),
        (r"AKIA[0-9A-Z]{16}", "klucz AWS"),
        (
            concat!("-----BEGIN ", "(?:RSA |EC |OPENSSH )?PRIVATE KEY-----"),
            "klucz prywatny",
        ),
    ]
    .into_iter()
    .map(|(wzor, opis)| (Regex::new(wzor).expect("wzorzec sekretu"), opis))
    .collect()
});

static RE_PRZYKLAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?mi)<examples?>|^\s*(?:\*\*)?Przykłady?(?: [^\n:]{0,40})?:")
        .expect("wzorzec przykładu")
});
static RE_MARKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9-]+$").expect("wzorzec marki"));
static RE_UCHWYT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9]{1,15}$").expect("wzorzec uchwytu"));
static RE_NAZWA_PROFILU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").expect("wzorzec nazwy profilu"));
static RE_CUA_KLUCZ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^cua:([a-z_]+):(background|foreground)$").expect("wzorzec klucza cua")
});
static RE_SKILL_REF: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"`(references/[^`\s]+)`"#).expect("wzorzec odwołania"));
static RE_HERMES_SCRIPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"\$HERMES_HOME/scripts/([A-Za-z0-9_.-]+)").expect("wzorzec skryptu Hermesa")
});
static RE_TOKEN_WLASCICIELA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"@@(WLASCICIEL[A-Z_]*)@@").expect("wzorzec tokenu właściciela")
});
static RE_LOCK_SHA40: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{40}$").expect("wzorzec SHA"));
static RE_LOCK_DEST3: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z0-9-]+/[a-z0-9-]+/[a-z0-9-]+$").expect("wzorzec dest nakładki")
});
static RE_LOCK_DEST2: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9-]+/[a-z0-9-]+$").expect("wzorzec dest"));
static RE_ZRODLO_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9-]*$").expect("wzorzec nazwy źródła"));
static RE_PACZKA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://[^\s]+\.(tar\.gz|tgz|tar\.xz|tar\.bz2|tar|zip)$").expect("wzorzec paczki")
});
static RE_SHA256: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[0-9a-f]{64}$").expect("wzorzec SHA-256"));
static RE_REPO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^https://(?:github\.com/|(huggingface\.co/))([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)$")
        .expect("wzorzec repo")
});
static RE_GALAZ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9][A-Za-z0-9._/-]*$").expect("wzorzec gałęzi"));
static RE_GITHUB_W_SOURCES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"github\.com/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)").expect("wzorzec github w SOURCES")
});
static RE_HF_W_SOURCES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^huggingface\.co/([A-Za-z0-9_.-]+/[A-Za-z0-9_.-]+)")
        .expect("wzorzec huggingface w SOURCES")
});
static RE_NAZWA_GLOBALNA_JS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:async\s+)?(?:function\*?|class|const|let|var)\s+([A-Za-z_$][\p{L}\p{N}_$]*)")
        .expect("wzorzec nazwy globalnej JS")
});
static RE_DESTRUKTURYZACJA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^(?:const|let|var)\s*[\{\[]([^=]*?)[\}\]]\s*=")
        .expect("wzorzec destrukturyzacji JS")
});
static RE_NAZWA_JS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[A-Za-z_$][\p{L}\p{N}_$]*$").expect("wzorzec nazwy w JS")
});
static RE_WPIS_I18N: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#""([a-z0-9_.-]+)":\s*(\{(?:[^{}"]|"(?:[^"\\]|\\.)*")*\}|"(?:[^"\\]|\\.)*")"#)
        .expect("wzorzec wpisu i18n")
});
static RE_FORMY_I18N: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"([\p{L}\p{N}_]+):\s*""#).expect("wzorzec form liczby mnogiej")
});
static RE_OBJECT_ASSIGN: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?ms)^Object\.assign\(SLOWNIK\.(pl|en), \{(.*?)^\}\);")
        .expect("wzorzec Object.assign")
});
static RE_OBJECT_ASSIGN_TEST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^Object\.assign\(SLOWNIK\.").expect("wzorzec Object.assign"));
static RE_SEKCJE_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"id:\s*"([a-z-]+)""#).expect("wzorzec id sekcji"));
static RE_STYL_TEKSTEM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\bstyle=(?:\$\{\s*`|"|')"#).expect("wzorzec style"));
static RE_MD_LINK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[[^\]]*\]\(([^)\s]+)\)").expect("wzorzec linku markdown"));
static RE_SCHEME: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9+.-]*:").expect("wzorzec schematu"));
static RE_MD_HEADING: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^#{1,6}\s+(.+)$").expect("wzorzec nagłówka markdown"));
static RE_MD_FENCE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?ms)^```.*?^```").expect("wzorzec bloku kodu"));
static RE_TABLE_AGENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"`(jarvo[a-z0-9-]*)`"#).expect("wzorzec agenta w tabeli"));
static RE_DIGITS: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d+").expect("wzorzec liczby"));
static RE_CALIBRATION_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("wzorzec komentarza"));
static RE_HEADING3: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^### ").expect("wzorzec nagłówka sekcji"));
static RE_SLUG_REMOVE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[^\p{L}\p{N}_\- ]").expect("wzorzec znaków kotwicy"));
static RE_WORD_CHAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[\p{L}\p{N}_]$").expect("wzorzec znaku słowa"));
static RE_FRONTMATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\s*\n(.*?)\n---\s*(?:\n|\z)").expect("wzorzec frontmattera"));
static RE_DATA_YAML: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"^\d{4}-\d{1,2}-\d{1,2}(?:[Tt ]\d{1,2}:\d{2}:\d{2}(?:\.\d+)?(?:[ \t]*(?:Z|[-+]\d{1,2}(?::?\d{2})?))?)?$",
    )
    .expect("wzorzec daty YAML")
});
static RE_APP_ID: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z][a-z0-9_]{0,31}$").expect("wzorzec id aplikacji"));
static RE_APP_SKRYPT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^scripts/[A-Za-z0-9_-]{1,64}\.py$").expect("wzorzec skryptu aplikacji")
});
static RE_APP_ARGUMENT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[\p{L}\p{N}_.,:=/+\-](?:[\p{L}\p{N}_ .,:=/+\-]{0,62}[\p{L}\p{N}_.,:=/+\-])?$")
        .expect("wzorzec argumentu aplikacji")
});
static RE_APP_SCIEZKA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^[a-z][a-z0-9_]{0,31}(?:\.[A-Za-z0-9_]{1,40}){0,8}$")
        .expect("wzorzec ścieżki danych aplikacji")
});
static RE_APP_KOLOR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^#[0-9a-fA-F]{6}$").expect("wzorzec koloru"));
static RE_APP_STRONA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_-]{1,64}\.html$").expect("wzorzec strony aplikacji"));

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn z_rdzenia(blad: Blad) -> Self {
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

    fn z_budowy(blad: BladBudowy) -> Self {
        match blad {
            BladBudowy::SystemExit(komunikat) => BladSkryptu::SystemExit(komunikat),
            BladBudowy::Rdzen(blad) => BladSkryptu::z_rdzenia(blad),
        }
    }

    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }
}

impl From<BladBudowy> for BladSkryptu {
    fn from(blad: BladBudowy) -> Self {
        BladSkryptu::z_budowy(blad)
    }
}

impl From<Blad> for BladSkryptu {
    fn from(blad: Blad) -> Self {
        BladSkryptu::z_rdzenia(blad)
    }
}

#[derive(Default)]
struct Raport {
    bledy: Vec<String>,
    ostrzezenia: Vec<String>,
}

impl Raport {
    fn err(&mut self, msg: impl Into<String>) {
        self.bledy.push(msg.into());
    }

    fn warn(&mut self, msg: impl Into<String>) {
        self.ostrzezenia.push(msg.into());
    }
}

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

fn wypisz_blad_skryptu(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(komunikat) => {
            if komunikat.is_empty() {
                0
            } else {
                wypisz_stderr(&format!("{komunikat}\n"));
                1
            }
        }
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
            1
        }
    }
}

fn attr_error(v: &Value, atrybut: &str) -> BladSkryptu {
    BladSkryptu::wyjatek(
        "AttributeError",
        format!("'{}' object has no attribute '{}'", typ_pythona(v), atrybut),
    )
}

fn czytaj_tekst(p: &Path) -> Result<String, Blad> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)
}

fn czytaj_tekst_ignoruj(p: &Path) -> Result<String, Blad> {
    let dane = przenosne::czytaj(p, 10)?;
    let mut wynik = String::new();
    let mut reszta: &[u8] = &dane;
    loop {
        match std::str::from_utf8(reszta) {
            Ok(tekst) => {
                wynik.push_str(tekst);
                break;
            }
            Err(e) => {
                let dobre = e.valid_up_to();
                if dobre > 0 {
                    wynik.push_str(std::str::from_utf8(&reszta[..dobre]).expect("poprawny prefiks"));
                }
                let zle = e.error_len().unwrap_or(reszta.len() - dobre);
                reszta = &reszta[dobre + zle..];
                if reszta.is_empty() {
                    break;
                }
            }
        }
    }
    Ok(przenosne::nowe_linie(&wynik).into_owned())
}

fn resolve(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str()).unwrap_or_else(|_| system::pathlib(p.as_os_str()))
}

fn rel_posix(p: &Path, root: &Path) -> String {
    wzgledna(p, root)
        .ok()
        .map(|r| jarvo_build::util::as_posix(&r))
        .unwrap_or_else(|| jarvo_build::util::as_posix(p))
}

fn w_repo(path: &Path, root: Option<&Path>, repo: &Path) -> String {
    let rel = rel_posix(path, root.unwrap_or(repo));
    if root.is_some() {
        format!("nakładka: {rel}")
    } else {
        rel
    }
}

fn sufiks_py(p: &Path) -> String {
    let nazwa = jarvo_rdzen::fundament::sciezka::nazwa_path(p);
    let nazwa = nazwa.trim_start_matches('.');
    match nazwa.rfind('.') {
        Some(i) => nazwa[i..].to_owned(),
        None => String::new(),
    }
}

fn klucz_sciezki(p: &Path, baza: &Path) -> Vec<String> {
    let rel = p
        .strip_prefix(baza)
        .map(Path::to_path_buf)
        .unwrap_or_else(|_| p.to_path_buf());
    rel.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) { s.to_lowercase() } else { s }
        })
        .collect()
}

fn posortuj_sciezki(v: &mut [PathBuf], baza: &Path) {
    v.sort_by(|a, b| klucz_sciezki(a, baza).cmp(&klucz_sciezki(b, baza)));
}

fn zbierz_pliki(root: &Path, pomij: &[&str]) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    zbierz_pliki_rek(root, pomij, &mut wynik);
    wynik
}

fn zbierz_pliki_rek(dir: &Path, pomij: &[&str], wynik: &mut Vec<PathBuf>) {
    let Ok(czytnik) = fs::read_dir(dir) else {
        return;
    };
    for wpis in czytnik.flatten() {
        let p = wpis.path();
        let Ok(meta_link) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta_link.file_type().is_symlink() {
            if fs::metadata(&p).is_ok_and(|m| m.is_file()) {
                wynik.push(p);
            }
            continue;
        }
        if meta_link.is_dir() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            let nazwa: &str = nazwa.as_ref();
            if pomij.contains(&nazwa) {
                continue;
            }
            zbierz_pliki_rek(&p, pomij, wynik);
        } else if meta_link.is_file() {
            wynik.push(p);
        }
    }
}

fn zbierz_pliki_wg(
    root: &Path,
    pomij: &[&str],
    warunek: &dyn Fn(&str) -> bool,
) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    zbierz_pliki_wg_rek(root, pomij, warunek, &mut wynik);
    wynik
}

fn zbierz_pliki_wg_rek(
    dir: &Path,
    pomij: &[&str],
    warunek: &dyn Fn(&str) -> bool,
    wynik: &mut Vec<PathBuf>,
) {
    let Ok(czytnik) = fs::read_dir(dir) else {
        return;
    };
    for wpis in czytnik.flatten() {
        let p = wpis.path();
        let Ok(meta_link) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta_link.file_type().is_symlink() {
            if fs::metadata(&p).is_ok_and(|m| m.is_file()) {
                let nazwa = wpis.file_name();
                if warunek(&nazwa.to_string_lossy()) {
                    wynik.push(p);
                }
            }
            continue;
        }
        if meta_link.is_dir() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            let nazwa: &str = nazwa.as_ref();
            if pomij.contains(&nazwa) {
                continue;
            }
            zbierz_pliki_wg_rek(&p, pomij, warunek, wynik);
        } else if meta_link.is_file() {
            let nazwa = wpis.file_name();
            if warunek(&nazwa.to_string_lossy()) {
                wynik.push(p);
            }
        }
    }
}

fn zbierz_direct(dir: &Path, warunek: &dyn Fn(&str) -> bool) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let Ok(czytnik) = fs::read_dir(dir) else {
        return wynik;
    };
    for wpis in czytnik.flatten() {
        let p = wpis.path();
        let nazwa = wpis.file_name();
        if warunek(&nazwa.to_string_lossy()) {
            wynik.push(p);
        }
    }
    wynik
}

fn pominiety(path: &Path, baza: &Path) -> bool {
    let wzgledne = path.strip_prefix(baza).ok();
    let czesci: Vec<String> = match wzgledne {
        Some(rel) => rel
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
        None => path
            .components()
            .map(|c| c.as_os_str().to_string_lossy().into_owned())
            .collect(),
    };
    czesci.iter().any(|c| SKIP_DIRS.contains(&c.as_str()))
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return resolve(&system::pathlib(&v));
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("scripts").join("validate.py").is_file()
            || p.join("scripts").join("fleetlib.py").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return resolve(&system::pathlib(przodek.as_os_str()));
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return resolve(&system::pathlib(przodek.as_os_str()));
            }
        }
        return resolve(&system::pathlib(cwd.as_os_str()));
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

fn pole<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz))
}

fn prawda_opt(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn str_map(mapa: &Map<String, Value>, klucz: &str, domyslna: &str) -> String {
    match mapa.get(klucz) {
        None => domyslna.to_owned(),
        Some(v) => tekst_pythona(v),
    }
}

fn str_wartosc(v: Option<&Value>) -> String {
    match v {
        None => "None".to_owned(),
        Some(v) => tekst_pythona(v),
    }
}

fn repr_opt(v: Option<&Value>) -> String {
    match v {
        None => "None".to_owned(),
        Some(v) => repr_wartosci(v),
    }
}

fn repr_lista_str<'a>(elementy: impl IntoIterator<Item = &'a str>) -> String {
    let czesci: Vec<String> = elementy.into_iter().map(system::repr_napisu).collect();
    format!("[{}]", czesci.join(", "))
}

fn mapa_or_pusty(v: Option<&Value>) -> Result<Map<String, Value>, BladSkryptu> {
    match v {
        None => Ok(Map::new()),
        Some(x) if !prawdziwa(x) => Ok(Map::new()),
        Some(Value::Object(m)) => Ok(m.clone()),
        Some(x) => Err(attr_error(x, "get")),
    }
}

fn zawiera_py(kontener: &Value, element: &str) -> bool {
    match kontener {
        Value::Array(lista) => lista.iter().any(|x| x.as_str() == Some(element)),
        Value::String(tekst) => tekst.contains(element),
        Value::Object(mapa) => mapa.contains_key(element),
        _ => false,
    }
}

fn zawiera_w_ts(ts: Option<&Value>, element: &str) -> bool {
    match ts {
        None => false,
        Some(v) if !prawdziwa(v) => false,
        Some(v) => zawiera_py(v, element),
    }
}

fn iter_zawiera(kontener: &Value, element: &str) -> bool {
    match kontener {
        Value::Array(lista) => lista.iter().any(|x| x.as_str() == Some(element)),
        Value::String(tekst) => tekst.chars().any(|c| c.to_string() == element),
        Value::Object(mapa) => mapa.keys().any(|k| k == element),
        _ => false,
    }
}

fn zawiera_klucz_map(mapa: &Map<String, Value>, klucz: Option<&Value>) -> bool {
    match klucz {
        Some(Value::String(s)) => mapa.contains_key(s),
        _ => false,
    }
}

fn zawiera_wartosc(kontener: &Value, element: Option<&Value>) -> bool {
    match kontener {
        Value::Array(lista) => {
            let szukany = element.cloned().unwrap_or(Value::Null);
            lista.iter().any(|x| jarvo_build::util::rowne_py(x, &szukany))
        }
        Value::Object(mapa) => match element {
            Some(Value::String(s)) => mapa.contains_key(s),
            _ => false,
        },
        Value::String(tekst) => match element {
            Some(Value::String(s)) => tekst.contains(s),
            _ => false,
        },
        _ => false,
    }
}

fn iterowalne(v: &Value) -> Result<Vec<Value>, BladSkryptu> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::String(tekst) => Ok(tekst
            .chars()
            .map(|c| Value::String(c.to_string()))
            .collect()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        _ => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(v)),
        )),
    }
}

fn py_rowne_int(v: &Value, n: i64) -> bool {
    match v {
        Value::Bool(b) => i64::from(*b) == n,
        Value::Number(num) => {
            if let Some(i) = num.as_i64() {
                i == n
            } else if let Some(u) = num.as_u64() {
                i64::try_from(u).is_ok_and(|i| i == n)
            } else {
                num.as_f64().is_some_and(|f| f == n as f64)
            }
        }
        _ => false,
    }
}

fn py_is_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(num) => {
            let zapis = num.to_string();
            if zapis.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
                None
            } else if let Some(i) = num.as_i64() {
                Some(i)
            } else {
                num.as_u64().and_then(|u| i64::try_from(u).ok())
            }
        }
        _ => None,
    }
}

fn int_py(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(num) => {
            if let Some(i) = num.as_i64() {
                Some(i)
            } else if let Some(u) = num.as_u64() {
                i64::try_from(u).ok()
            } else {
                num.as_f64().map(|f| f.trunc() as i64)
            }
        }
        Value::String(s) => parsuj_liczbe::<i64>(s),
        _ => None,
    }
}

fn czy_word_py(c: char) -> bool {
    if c.is_ascii() {
        return c.is_ascii_alphanumeric() || c == '_';
    }
    let mut bufor = [0u8; 4];
    RE_WORD_CHAR.is_match(c.encode_utf8(&mut bufor))
}

fn lista_zawiera(lista: &[String], element: &str) -> bool {
    lista.iter().any(|x| x == element)
}

fn dodatkowe_klucze(mapa: &Map<String, Value>, dozwolone: &[&str]) -> Vec<String> {
    let mut obce: BTreeSet<String> = BTreeSet::new();
    for k in mapa.keys() {
        if !dozwolone.contains(&k.as_str()) {
            obce.insert(k.clone());
        }
    }
    obce.into_iter().collect()
}

// ---------------------------------------------------------------- check_fleet

fn check_fleet(fleet: &fleet::Fleet, repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    let names: Vec<String> = fleet.agents.iter().map(|a| a.name.clone()).collect();
    let unikalne: HashSet<&String> = names.iter().collect();
    if names.len() != unikalne.len() {
        r.err("fleet.yaml: zduplikowane nazwy agentów");
    }
    let aktywni: HashSet<String> = fleet.aktywni().iter().map(|a| a.name.clone()).collect();
    if !aktywni.contains(&fleet.orchestrator()) {
        r.err("fleet.yaml: orchestrator nie jest aktywnym agentem");
    }
    let tiers = fleet.tiers();
    for a in &fleet.agents {
        if !AGENT_KINDS.contains(&a.kind.as_str()) {
            r.err(format!("{}: nieznany kind {}", a.name, system::repr_napisu(&a.kind)));
        }
        for tier in [&a.model_tier, &a.delegation_tier] {
            if !tiers.contains_key(tier) {
                r.err(format!(
                    "{}: nieznany poziom modelu {}",
                    a.name,
                    system::repr_napisu(tier)
                ));
            }
        }
        if !AUTONOMY_LEVELS.contains(&a.autonomy_max.as_str()) {
            r.err(format!(
                "{}: niepoprawne autonomy_max {}",
                a.name,
                system::repr_napisu(&a.autonomy_max)
            ));
        }
        if !RE_NAZWA_PROFILU.is_match(&a.name) {
            r.err(format!("{}: nazwa profilu musi być [a-z0-9-]", a.name));
        }
        if a.status == "active" && !a.dir().is_dir() {
            let przedrostek = if a.root.is_some() { "nakładka: " } else { "" };
            r.err(format!(
                "{}: brak katalogu {przedrostek}profiles/{}",
                a.name, a.name
            ));
        }
        if !HQ_ROOMS.contains(&a.hq_room.as_str()) {
            r.err(format!(
                "{}: hq_room {} spoza {}",
                a.name,
                system::repr_napisu(&a.hq_room),
                repr_lista_str(HQ_ROOMS)
            ));
        }
        if a.description.chars().count() < 40 {
            r.warn(format!(
                "{}: krótki opis (routing kanbana opiera się na opisie)",
                a.name
            ));
        }
        if a.status == "active" {
            let en_rola = a
                .en
                .get("rola")
                .and_then(Value::as_str)
                .unwrap_or("");
            for (jez, rola) in [("rola", a.rola.as_str()), ("en.rola", en_rola)] {
                if rola.is_empty() {
                    r.err(format!(
                        "{}: brak pola {jez} (krótka rola w aplikacji, docs/FLEET.md)",
                        a.name
                    ));
                } else {
                    let slowa = system::py_split(rola).count();
                    if slowa > 8 {
                        r.err(format!(
                            "{}: {jez} ma {slowa} słów (najwyżej 8)",
                            a.name
                        ));
                    }
                }
            }
        }
    }
    check_marki(fleet, r);
    check_uchwyty(fleet, r);
    let mut katalogi: Vec<(PathBuf, &str)> = vec![(zlacz(repo, "profiles"), "")];
    if let Some(n) = &fleet.nakladka {
        katalogi.push((zlacz(n, "profiles"), "nakładka: "));
    }
    for (katalog, przedrostek) in katalogi {
        if !katalog.is_dir() {
            continue;
        }
        let czytnik = fs::read_dir(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        for wpis in czytnik {
            let wpis = wpis.map_err(|e| Blad::systemu(e, &katalog))?;
            let d = wpis.path();
            if !d.is_dir() {
                continue;
            }
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with('_') || lista_zawiera(&names, &nazwa) {
                continue;
            }
            if ma_plik_poza_pycache(&d) {
                r.err(format!(
                    "{przedrostek}profiles/{nazwa}: brak wpisu w {przedrostek}fleet.yaml"
                ));
            }
        }
    }
    Ok(())
}

fn ma_plik_poza_pycache(dir: &Path) -> bool {
    let Ok(czytnik) = fs::read_dir(dir) else {
        return false;
    };
    for wpis in czytnik.flatten() {
        let p = wpis.path();
        let Ok(meta_link) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta_link.file_type().is_symlink() {
            if fs::metadata(&p).is_ok_and(|m| m.is_file())
                && !p
                    .components()
                    .any(|c| c.as_os_str().to_string_lossy() == "__pycache__")
            {
                return true;
            }
            continue;
        }
        if meta_link.is_dir() {
            if ma_plik_poza_pycache(&p) {
                return true;
            }
        } else if meta_link.is_file()
            && !p
                .components()
                .any(|c| c.as_os_str().to_string_lossy() == "__pycache__")
        {
            return true;
        }
    }
    false
}

fn check_marki(fleet: &fleet::Fleet, r: &mut Raport) {
    let mut raw: HashMap<String, &Map<String, Value>> = HashMap::new();
    if let Some(lista) = pole(&fleet.raw, "agents").and_then(Value::as_array) {
        for e in lista {
            if let Some(m) = e.as_object() {
                if let Some(Value::String(nazwa)) = m.get("name") {
                    raw.insert(nazwa.as_str().to_owned(), m);
                }
            }
        }
    }
    let mut wlasciciel: HashMap<String, String> = HashMap::new();
    for a in &fleet.agents {
        if let Some(entry) = raw.get(&a.name) {
            if let Some(marka) = entry.get("marka") {
                if !matches!(marka, Value::String(_)) {
                    r.err(format!(
                        "{}: marka musi być napisem (slug [a-z0-9-]+)",
                        a.name
                    ));
                    continue;
                }
            }
        }
        if a.marka.is_empty() {
            continue;
        }
        if !RE_MARKA.is_match(&a.marka) {
            r.err(format!(
                "{}: marka {} musi pasować do [a-z0-9-]+ (katalog brands/<marka>/ w skarbcu)",
                a.name,
                system::repr_napisu(&a.marka)
            ));
        }
        if a.kind != "specialist" {
            r.err(format!(
                "{}: marka tylko u specjalisty (agent biznesowy); {} widzi całą wiedzę floty",
                a.name, a.kind
            ));
        }
        let inny = wlasciciel
            .entry(a.marka.clone())
            .or_insert_with(|| a.name.clone());
        if inny.as_str() != a.name.as_str() {
            r.err(format!(
                "{}: marka {} należy już do {inny} (jedna marka = jeden agent)",
                a.name,
                system::repr_napisu(&a.marka)
            ));
        }
    }
}

fn check_uchwyty(fleet: &fleet::Fleet, r: &mut Raport) {
    let mut wlasciciel: HashMap<String, String> = HashMap::new();
    for a in &fleet.agents {
        if a.status != "active" && a.handle.is_empty() {
            continue;
        }
        if a.handle.is_empty() {
            r.err(format!(
                "{}: brak `handle` we fleet.yaml (uchwyt @… w rozmowie aplikacji)",
                a.name
            ));
            continue;
        }
        if !RE_UCHWYT.is_match(&a.handle) {
            r.err(format!(
                "{}: handle {} musi pasować do ^[a-z][a-z0-9]{{1,15}}$ (ASCII, 2–16 znaków)",
                a.name,
                system::repr_napisu(&a.handle)
            ));
        }
        if UCHWYTY_ZAREZERWOWANE.contains(&a.handle.as_str()) {
            r.err(format!(
                "{}: handle {} to słowo zarezerwowane ({})",
                a.name,
                system::repr_napisu(&a.handle),
                UCHWYTY_ZAREZERWOWANE.join(", ")
            ));
        }
        for alias in a.aliasy() {
            if UCHWYTY_ZAREZERWOWANE.contains(&alias.as_str())
                && alias.as_str() != a.handle.as_str()
            {
                r.err(format!(
                    "{}: alias {} to słowo zarezerwowane (zmień hq_short albo `aliasy`)",
                    a.name,
                    system::repr_napisu(&alias)
                ));
            }
            let inny = wlasciciel
                .entry(alias.clone())
                .or_insert_with(|| a.name.clone());
            if inny.as_str() != a.name.as_str() {
                r.err(format!(
                    "{}: alias {} należy już do {inny} (uchwyty i aliasy muszą być jednoznaczne)",
                    a.name,
                    system::repr_napisu(&alias)
                ));
            }
        }
    }
}

// ---------------------------------------------------------------- profil

fn check_skill_gate(name: &str, cfg: &Map<String, Value>, r: &mut Raport) -> Result<(), BladSkryptu> {
    let sk = mapa_or_pusty(cfg.get("skills"))?;
    let nudge = match sk.get("creation_nudge_interval") {
        None => 0,
        Some(v) if !prawdziwa(v) => 0,
        Some(v) => int_py(v).ok_or_else(|| {
            BladSkryptu::wyjatek(
                "ValueError",
                format!(
                    "invalid literal for int() with base 10: {}",
                    repr_wartosci(v)
                ),
            )
        })?,
    };
    if nudge > 0 && !matches!(sk.get("write_approval"), Some(Value::Bool(true))) {
        r.err(format!(
            "{name}: config.yaml skills.creation_nudge_interval > 0 bez skills.write_approval: true (skill agenta ma czekać na zgodę w poczekalni)"
        ));
    }
    Ok(())
}

fn check_tokeny_wlasciciela(
    nazwa: &str,
    katalog: &Path,
    znane: &BTreeSet<String>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let mut pliki = zbierz_pliki_wg(katalog, &[], &|n| n.ends_with(".md"));
    posortuj_sciezki(&mut pliki, katalog);
    for plik in pliki {
        let tekst = czytaj_tekst_ignoruj(&plik)?;
        let mut obce: BTreeSet<String> = BTreeSet::new();
        for caps in RE_TOKEN_WLASCICIELA.captures_iter(&tekst) {
            let token = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if !znane.contains(token) {
                obce.insert(token.to_owned());
            }
        }
        if !obce.is_empty() {
            let rel = rel_posix(&plik, katalog);
            let obce_lista: Vec<String> = obce
                .iter()
                .map(|t| format!("@@{t}@@"))
                .collect::<Vec<_>>();
            let znane_lista: Vec<String> = znane
                .iter()
                .map(|t| format!("@@{t}@@"))
                .collect::<Vec<_>>();
            r.err(format!(
                "{nazwa}: {rel} ma nieznany token właściciela {} (znane: {})",
                obce_lista.join(", "),
                znane_lista.join(", ")
            ));
        }
    }
    Ok(())
}

fn check_mapa(
    fleet: &fleet::Fleet,
    a: &fleet::Agent,
    soul: &str,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let (repo, nakl) = fleet::mapa_zrodla(fleet, &a.name)?;
    let orch = a.name == fleet.orchestrator();
    let zasady = zlacz(&a.dir(), fleet::ZASADY_FILE).exists();
    if repo.is_empty() && nakl.is_empty() {
        if orch || zasady {
            r.err(format!(
                "{}: brak {} (agent w układzie SOUL + ZASADY ma mapę, docs/WIEDZA.md §2b)",
                a.name,
                fleet::MAPA_FILE
            ));
        }
        if soul.contains(fleet::MAPA_MARKER) {
            r.err(format!(
                "{}: {} bez {}",
                a.name,
                fleet::MAPA_MARKER,
                fleet::MAPA_FILE
            ));
        }
        return Ok(());
    }
    if !soul.contains(fleet::MAPA_MARKER) {
        r.err(format!(
            "{}: {} jest, a SOUL.md ani {} nie ma {}",
            a.name,
            fleet::MAPA_FILE,
            fleet::ZASADY_FILE,
            fleet::MAPA_MARKER
        ));
    }
    let postac = if zasady {
        let p = zlacz(&a.dir(), "SOUL.md");
        if p.exists() {
            czytaj_tekst(&p)?
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    if postac.contains(fleet::MAPA_MARKER) {
        r.err(format!(
            "{}: SOUL.md to sama postać; {} należy do {}",
            a.name,
            fleet::MAPA_MARKER,
            fleet::ZASADY_FILE
        ));
    }
    let sekcje_repo = mapa::sekcje(Some(repo.as_str()));
    let sekcje_nakl = mapa::sekcje(Some(nakl.as_str()));
    for (nazwa, _) in sekcje_repo.into_iter().chain(sekcje_nakl) {
        if !mapa::SEKCJE.contains(&nazwa.as_str()) {
            r.err(format!(
                "{}: {} ma sekcję {} spoza wiedza/mapa.py SEKCJE",
                a.name,
                fleet::MAPA_FILE,
                system::repr_napisu(&nazwa)
            ));
        }
    }
    Ok(())
}

fn check_aplikacja(
    repo: &Path,
    a: &fleet::Agent,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let plik = zlacz_wiele(&a.dir(), &["app", "app.json"]);
    if !plik.exists() {
        return Ok(());
    }
    let apl_plik = zlacz_wiele(repo, &["hq", "plugin", "aplikacje_agentow.py"]);
    if let Err(blad) = przenosne::czytaj(&apl_plik, 10) {
        return Err(BladSkryptu::z_rdzenia(blad));
    }
    let dane = match czytaj_tekst(&plik) {
        Ok(tekst) => match parsuj_json(&tekst) {
            Ok(v) => v,
            Err(blad) => {
                r.err(format!(
                    "{}: app/app.json nie jest poprawnym JSON: {blad}",
                    a.name
                ));
                return Ok(());
            }
        },
        Err(blad) => {
            r.err(format!(
                "{}: app/app.json nie jest poprawnym JSON: {blad}",
                a.name
            ));
            return Ok(());
        }
    };
    let profil_dir = a.dir();
    for b in sprawdz_aplikacji(&dane, Some(profil_dir.as_path())) {
        r.err(format!("{}: app/app.json: {b}", a.name));
    }
    Ok(())
}

fn check_profile(
    repo: &Path,
    fleet: &fleet::Fleet,
    a: &fleet::Agent,
    protocol: &str,
    r: &mut Raport,
) -> Result<HashSet<String>, BladSkryptu> {
    let d = a.dir();
    for rel in REQUIRED_FILES {
        if !zlacz(&d, rel).exists() {
            r.err(format!("{}: brak {rel}", a.name));
        }
    }
    let dist_path = zlacz(&d, "distribution.yaml");
    let dist_val = if dist_path.exists() {
        fleet::load_yaml(&dist_path)?
    } else {
        Value::Object(Map::new())
    };
    let dist = dist_val
        .as_object()
        .ok_or_else(|| attr_error(&dist_val, "get"))?;
    if !matches!(dist.get("name"), Some(Value::String(s)) if s.as_str() == a.name.as_str()) {
        r.err(format!(
            "{}: distribution.yaml name={} ≠ nazwa katalogu",
            a.name,
            repr_opt(dist.get("name"))
        ));
    }
    if dist.get("hermes_requires").is_some_and(prawdziwa) {
        r.warn(format!(
            "{}: hermes_requires ustawione. Obraz Hermesa może raportować wersję 0.0.0, sprawdź.",
            a.name
        ));
    }
    if a.kind != "generalist" && !zlacz(&d, ".no-bundled-skills").exists() {
        r.err(format!(
            "{}: snajper/orkiestrator musi mieć .no-bundled-skills (izolacja skilli)",
            a.name
        ));
    }
    if a.kind == "generalist" && zlacz(&d, ".no-bundled-skills").exists() {
        r.warn(format!(
            "{}: generalista z .no-bundled-skills nie dostanie katalogu Hermesa",
            a.name
        ));
    }
    let mut yamle = zbierz_pliki_wg(&d, &[], &|n| n.ends_with(".yaml"));
    posortuj_sciezki(&mut yamle, &d);
    for plik in yamle {
        if let Err(e) = fleet::load_yaml(&plik) {
            let tekst = e.tekst();
            let pierwsza = linie(&tekst).first().copied().unwrap_or("");
            let rel = wzgledna(&plik, &d)
                .map(|p| tekst_sciezki(&p))
                .unwrap_or_else(|_| tekst_sciezki(&plik));
            r.err(format!(
                "{}: {rel} nie jest poprawnym YAML: {pierwsza}",
                a.name
            ));
        }
    }

    let soul_path = zlacz(&d, "SOUL.md");
    let soul_postac = if soul_path.exists() {
        czytaj_tekst(&soul_path)?
    } else {
        String::new()
    };
    let soul = fleet::soul_zrodlo(&d)?;
    if !soul.contains(fleet::PROTOCOL_MARKER) {
        let gdzie = if zlacz(&d, fleet::ZASADY_FILE).exists() {
            format!("SOUL.md ani {}", fleet::ZASADY_FILE)
        } else {
            "SOUL.md".to_owned()
        };
        r.err(format!(
            "{}: {gdzie} bez znacznika {}",
            a.name,
            fleet::PROTOCOL_MARKER
        ));
    }
    if zlacz(&d, fleet::ZASADY_FILE).exists() {
        for h in SOUL_POSTAC_REQUIRED {
            if !soul_postac.contains(h) {
                r.err(format!(
                    "{}: SOUL.md (postać) bez sekcji {}",
                    a.name,
                    system::repr_napisu(h)
                ));
            }
        }
        for znacznik in [fleet::PROTOCOL_MARKER, fleet::ROSTER_MARKER] {
            if soul_postac.contains(znacznik) {
                r.err(format!(
                    "{}: SOUL.md to sama postać; {znacznik} należy do {}",
                    a.name,
                    fleet::ZASADY_FILE
                ));
            }
        }
    } else {
        for h in SOUL_REQUIRED {
            if !soul.contains(h) {
                r.err(format!(
                    "{}: SOUL.md bez sekcji {}",
                    a.name,
                    system::repr_napisu(h)
                ));
            }
        }
    }
    let zlozony = soul.replace(
        fleet::PROTOCOL_MARKER,
        &fleet::protocol_for(protocol, a.name == fleet.orchestrator()),
    );
    for znacznik in SOUL_KONTEKST {
        if !zlozony.contains(znacznik) {
            r.err(format!(
                "{}: SOUL z protokołem bez zasady bloku kontekstu (brak {}; protokół, zasada 8)",
                a.name,
                system::repr_napisu(znacznik)
            ));
        }
    }
    if a.name == fleet.orchestrator() && !soul.contains(fleet::ROSTER_MARKER) {
        r.err(format!(
            "{}: SOUL.md orkiestratora bez {}",
            a.name,
            fleet::ROSTER_MARKER
        ));
    }
    if RE_PRZYKLAD.is_match(&soul) {
        r.err(format!(
            "{}: SOUL.md albo {} z przykładem (<example>, „Przykład:”); w prompcie stoją ogólne zasady",
            a.name,
            fleet::ZASADY_FILE
        ));
    }
    check_mapa(fleet, a, &soul, r)?;
    check_aplikacja(repo, a, r)?;

    let cfg_path = zlacz(&d, "config.yaml");
    let cfg_text = if cfg_path.exists() {
        czytaj_tekst(&cfg_path)?
    } else {
        String::new()
    };
    let cfg_val = match fleet::parsuj_yaml_tekst(&cfg_text) {
        Ok(v) => v,
        Err(e) => {
            r.err(format!(
                "{}: config.yaml nie parsuje się: {}",
                a.name,
                e.tekst()
            ));
            Value::Object(Map::new())
        }
    };
    let cfg: Map<String, Value> = if !prawdziwa(&cfg_val) {
        Map::new()
    } else {
        cfg_val
            .as_object()
            .cloned()
            .ok_or_else(|| attr_error(&cfg_val, "get"))?
    };
    let model = mapa_or_pusty(cfg.get("model"))?;
    if model.get("default").and_then(Value::as_str) != Some("@@MODEL@@") {
        r.err(format!(
            "{}: config.yaml model.default musi być tokenem @@MODEL@@ (modele zarządza fleet.yaml)",
            a.name
        ));
    }
    let toolsets = mapa_or_pusty(cfg.get("platform_toolsets"))?;
    if !toolsets.contains_key("cli") {
        r.err(format!(
            "{}: config.yaml bez platform_toolsets.cli (pracownicy kanbana używają cli)",
            a.name
        ));
    }
    check_skill_gate(&a.name, &cfg, r)?;
    if !toolsets.contains_key("api_server") {
        r.err(format!(
            "{}: config.yaml bez platform_toolsets.api_server (czat HQ dostałby domyślne narzędzia Hermesa)",
            a.name
        ));
    }
    if a.name == fleet.orchestrator()
        && toolsets.contains_key("api_server")
        && !toolsets
            .get("api_server")
            .is_some_and(|v| zawiera_py(v, "kanban"))
    {
        r.err(format!(
            "{}: orkiestrator bez toolsetu kanban na czacie HQ (api_server)",
            a.name
        ));
    }
    if a.kind == "generalist" {
        let skills_cfg = mapa_or_pusty(cfg.get("skills"))?;
        let dirs = match skills_cfg.get("external_dirs") {
            None => String::new(),
            Some(v) if !prawdziwa(v) => String::new(),
            Some(Value::Array(lista)) => {
                let mut czesci: Vec<String> = Vec::new();
                for (i, x) in lista.iter().enumerate() {
                    match x {
                        Value::String(s) => czesci.push(s.as_str().to_owned()),
                        inne => {
                            return Err(BladSkryptu::wyjatek(
                                "TypeError",
                                format!(
                                    "sequence item {i}: expected str instance, {} found",
                                    typ_pythona(inne)
                                ),
                            ));
                        }
                    }
                }
                czesci.join(" ")
            }
            Some(Value::String(s)) => s
                .chars()
                .map(|c| c.to_string())
                .collect::<Vec<_>>()
                .join(" "),
            Some(Value::Object(m)) => m.keys().cloned().collect::<Vec<_>>().join(" "),
            Some(inne) => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        };
        for s in fleet.aktywni() {
            if s.kind == "specialist"
                && s.root.is_none()
                && !dirs.contains(&format!("/profiles/{}/skills", s.name))
            {
                r.err(format!(
                    "{}: skills.external_dirs bez skilli {} (generalista czyta skille wszystkich snajperów)",
                    a.name, s.name
                ));
            }
        }
    }
    let appr = mapa_or_pusty(cfg.get("approvals"))?;
    for key in ["cron_mode", "single_query_mode", "unattended_mode"] {
        if appr.get(key).and_then(Value::as_str) != Some("deny") {
            r.err(format!(
                "{}: approvals.{key} musi być 'deny' (pracownicy bez człowieka nie zatwierdzają A2)",
                a.name
            ));
        }
    }
    check_komputer(a, &cfg, r)?;

    let mut names: HashSet<String> = HashSet::new();
    let skills_dir = zlacz(&d, "skills");
    let mut skill_files = fleet::iter_skill_files(&skills_dir);
    skill_files.sort_by_key(|p| klucz_sciezki(p, repo));
    for skill_md in skill_files {
        let rel = skill_md
            .parent()
            .map(|p| rel_posix(p, &skills_dir))
            .unwrap_or_default();
        let (fm, body, typ_daty) = match wczytaj_skill(&skill_md) {
            Ok(x) => x,
            Err(e) => {
                r.err(format!(
                    "{}/{}: frontmatter nie parsuje się: {}",
                    a.name,
                    rel,
                    e.tekst()
                ));
                continue;
            }
        };
        if let Some(typ) = typ_daty {
            r.err(format!(
                "{}/{}: frontmatter nie jest zgodny z JSON (Object of type {typ} is not JSON serializable); daty w cudzysłowie",
                a.name, rel
            ));
        }
        let name = str_map(&fm, "name", "");
        let katalog_nazwa = skill_md
            .parent()
            .map(|p| jarvo_rdzen::fundament::sciezka::nazwa_path(p))
            .unwrap_or_default();
        if name != katalog_nazwa {
            r.err(format!(
                "{}/{}: name={} ≠ nazwa katalogu",
                a.name,
                rel,
                system::repr_napisu(&name)
            ));
        }
        if !names.insert(name.clone()) {
            r.err(format!(
                "{}: zduplikowana nazwa skilla {}",
                a.name,
                system::repr_napisu(&name)
            ));
        }
        let desc = str_map(&fm, "description", "");
        if desc.is_empty() {
            r.err(format!("{}/{}: brak description", a.name, rel));
        } else if desc.chars().count() > SKILL_PROMPT_DESC_LIMIT {
            r.err(format!(
                "{}/{}: description {} > {SKILL_PROMPT_DESC_LIMIT} znaków (Hermes ucina w indeksie)",
                a.name,
                rel,
                desc.chars().count()
            ));
        }
        let metadata = mapa_or_pusty(fm.get("metadata"))?;
        let jarvo = mapa_or_pusty(metadata.get("jarvo"))?;
        if !matches!(jarvo.get("agent"), Some(Value::String(s)) if s.as_str() == a.name.as_str()) {
            r.err(format!(
                "{}/{}: metadata.jarvo.agent={}",
                a.name,
                rel,
                repr_opt(jarvo.get("agent"))
            ));
        }
        if !jarvo
            .get("autonomy")
            .and_then(Value::as_str)
            .is_some_and(|v| AUTONOMY_LEVELS.contains(&v))
        {
            r.err(format!(
                "{}/{}: metadata.jarvo.autonomy niepoprawne",
                a.name, rel
            ));
        }
        let reviewed = str_map(&jarvo, "reviewed", "");
        match parsuj_date(&reviewed) {
            Some(data) => {
                let dzis = chrono::Local::now().date_naive();
                let age = (dzis - data).num_days();
                if age > SWIEZOSC_DNI {
                    r.warn(format!(
                        "{}/{}: reviewed {reviewed} (> {SWIEZOSC_DNI} dni)",
                        a.name, rel
                    ));
                }
            }
            None => {
                r.err(format!(
                    "{}/{}: metadata.jarvo.reviewed musi być RRRR-MM-DD",
                    a.name, rel
                ));
            }
        }
        let slowa = system::py_split(&body).count();
        if slowa < 80 {
            r.warn(format!(
                "{}/{}: bardzo krótki skill ({slowa} słów)",
                a.name, rel
            ));
        }
        for caps in RE_SKILL_REF.captures_iter(&body) {
            let odnosnik = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if odnosnik.contains('<') || odnosnik.contains('{') {
                continue;
            }
            let sciezka = skill_md
                .parent()
                .map(|p| zlacz(p, Path::new(odnosnik)))
                .unwrap_or_else(|| PathBuf::from(odnosnik));
            if !sciezka.exists() {
                r.err(format!(
                    "{}/{}: odwołanie do nieistniejącego {odnosnik}",
                    a.name, rel
                ));
            }
        }
    }
    let mut tekst_hermes = soul.clone();
    for p in zbierz_pliki_wg(&skills_dir, &[], &|n| n.ends_with(".md")) {
        tekst_hermes.push_str(&czytaj_tekst(&p)?);
    }
    for caps in RE_HERMES_SCRIPT.captures_iter(&tekst_hermes) {
        let odnosnik = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        let skrypt = zlacz_wiele(&d, &["scripts", odnosnik]);
        if !skrypt.exists() {
            r.err(format!(
                "{}: odwołanie do nieistniejącego skryptu scripts/{odnosnik}",
                a.name
            ));
        }
    }
    Ok(names)
}

fn parsuj_date(tekst: &str) -> Option<NaiveDate> {
    let b = tekst.as_bytes();
    let rok_z = |s: &str| -> Option<i32> {
        let r = s.parse::<i32>().ok()?;
        if (1..=9999).contains(&r) { Some(r) } else { None }
    };
    let dzien_tygodnia = |n: u32| match n {
        1 => Some(Weekday::Mon),
        2 => Some(Weekday::Tue),
        3 => Some(Weekday::Wed),
        4 => Some(Weekday::Thu),
        5 => Some(Weekday::Fri),
        6 => Some(Weekday::Sat),
        7 => Some(Weekday::Sun),
        _ => None,
    };
    if b.len() == 10
        && b[4] == b'-'
        && b[7] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[8..].iter().all(u8::is_ascii_digit)
    {
        let rok = rok_z(&tekst[..4])?;
        let miesiac = tekst[5..7].parse::<u32>().ok()?;
        let dzien = tekst[8..].parse::<u32>().ok()?;
        return NaiveDate::from_ymd_opt(rok, miesiac, dzien);
    }
    if b.len() == 8 && b.iter().all(u8::is_ascii_digit) {
        let rok = rok_z(&tekst[..4])?;
        let miesiac = tekst[4..6].parse::<u32>().ok()?;
        let dzien = tekst[6..].parse::<u32>().ok()?;
        return NaiveDate::from_ymd_opt(rok, miesiac, dzien);
    }
    if b.len() == 10
        && b[4] == b'-'
        && b[5] == b'W'
        && b[8] == b'-'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[6..8].iter().all(u8::is_ascii_digit)
        && b[9].is_ascii_digit()
    {
        let rok = rok_z(&tekst[..4])?;
        let tydzien = tekst[6..8].parse::<u32>().ok()?;
        let weekday = dzien_tygodnia(tekst[9..10].parse::<u32>().ok()?)?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, weekday);
    }
    if b.len() == 8
        && b[4] == b'W'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
        && b[7].is_ascii_digit()
    {
        let rok = rok_z(&tekst[..4])?;
        let tydzien = tekst[5..7].parse::<u32>().ok()?;
        let weekday = dzien_tygodnia(tekst[7..8].parse::<u32>().ok()?)?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, weekday);
    }
    if b.len() == 8
        && b[4] == b'-'
        && b[5] == b'W'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[6..8].iter().all(u8::is_ascii_digit)
    {
        let rok = rok_z(&tekst[..4])?;
        let tydzien = tekst[6..8].parse::<u32>().ok()?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, Weekday::Mon);
    }
    if b.len() == 7
        && b[4] == b'W'
        && b[..4].iter().all(u8::is_ascii_digit)
        && b[5..7].iter().all(u8::is_ascii_digit)
    {
        let rok = rok_z(&tekst[..4])?;
        let tydzien = tekst[5..7].parse::<u32>().ok()?;
        return NaiveDate::from_isoywd_opt(rok, tydzien, Weekday::Mon);
    }
    None
}

type WczytanySkill = (Map<String, Value>, String, Option<&'static str>);

fn wczytaj_skill(path: &Path) -> Result<WczytanySkill, BladBudowy> {
    let tekst = czytaj_tekst(path)?;
    let raw_fm = RE_FRONTMATTER
        .captures(&tekst)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str());
    let typ_daty = raw_fm.and_then(ma_niecytowana_date);
    let (fm, body) = fleet::split_frontmatter(&tekst)?;
    Ok((fm, body, typ_daty))
}

fn ma_niecytowana_date(raw: &str) -> Option<&'static str> {
    for linia in linie(raw) {
        let przycieta = system::py_strip(linia);
        if przycieta.is_empty() || przycieta.starts_with('#') {
            continue;
        }
        let wartosc = if let Some(reszta) = przycieta.strip_prefix("- ") {
            system::py_strip(reszta)
        } else {
            let Some((_, po)) = przycieta.split_once(':') else {
                continue;
            };
            system::py_strip(po)
        };
        if wartosc.is_empty()
            || wartosc.starts_with('\'')
            || wartosc.starts_with('"')
        {
            continue;
        }
        let bez_komentarza = match wartosc.find(" #") {
            Some(i) => system::py_strip(&wartosc[..i]),
            None => wartosc,
        };
        if RE_DATA_YAML.is_match(bez_komentarza) {
            if bez_komentarza.len() > 10 {
                return Some("datetime");
            }
            return Some("date");
        }
    }
    None
}

fn check_komputer(
    a: &fleet::Agent,
    cfg: &Map<String, Value>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let toolsets = mapa_or_pusty(cfg.get("platform_toolsets"))?;
    let mut plats: Vec<String> = toolsets
        .iter()
        .filter(|(_, ts)| zawiera_w_ts(Some(*ts), "computer_use"))
        .map(|(p, _)| p.clone())
        .collect();
    plats.sort();
    if !plats.is_empty() && !a.komputer {
        r.err(format!(
            "{}: toolset computer_use na {} bez `komputer: true` we fleet.yaml",
            a.name,
            plats.join(", ")
        ));
    }
    if toolsets
        .values()
        .any(|ts| zawiera_w_ts(Some(ts), "pulpit"))
    {
        r.err(format!(
            "{}: toolset pulpit w config.yaml: dokłada go build agentom z `pulpit: true` we fleet.yaml (docs/PULPIT.md), nie wpisuj go ręcznie",
            a.name
        ));
    }
    let appr = mapa_or_pusty(cfg.get("approvals"))?;
    let mode = appr.get("mode");
    let mode_tekst = match mode {
        None => String::new(),
        Some(v) => tekst_pythona(v),
    };
    if matches!(mode, Some(Value::Bool(false))) || mode_tekst.to_lowercase() == "off" {
        r.err(format!(
            "{}: approvals.mode: off wyłącza wszystkie zgody (także computer_use); zostaw smart albo manual",
            a.name
        ));
    }
    let lista: Vec<String> = match cfg.get("command_allowlist") {
        None => Vec::new(),
        Some(v) if !prawdziwa(v) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(v) => {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                format!("'{}' object is not iterable", typ_pythona(v)),
            ));
        }
    };
    if appr.contains_key("allowlist") {
        r.err(format!(
            "{}: approvals.allowlist nie istnieje w Hermesie; stałe zgody to command_allowlist na górze configu",
            a.name
        ));
    }
    for wpis in lista {
        if wpis.contains('*') || wpis.contains('?') {
            r.err(format!(
                "{}: command_allowlist {}: Hermes porównuje klucze dokładnie, gwiazdki nic nie znaczą",
                a.name,
                system::repr_napisu(&wpis)
            ));
        }
        if wpis.starts_with("cua:") {
            let do_dopasowania = wpis.strip_suffix('\n').unwrap_or(wpis.as_str());
            let dopas = RE_CUA_KLUCZ.captures(do_dopasowania);
            if !a.komputer {
                r.err(format!(
                    "{}: command_allowlist {} bez `komputer: true` we fleet.yaml",
                    a.name,
                    system::repr_napisu(&wpis)
                ));
            } else if !dopas.as_ref().is_some_and(|c| {
                c.get(1)
                    .map(|m| m.as_str())
                    .is_some_and(|g| CUA_AKCJE.contains(&g))
            }) {
                r.err(format!(
                    "{}: command_allowlist {}: zły klucz, wzór cua:<akcja>:<background|foreground>",
                    a.name,
                    system::repr_napisu(&wpis)
                ));
            } else if let Some(c) = dopas {
                let akcja = c.get(1).map(|m| m.as_str()).unwrap_or("");
                let tryb = c.get(2).map(|m| m.as_str()).unwrap_or("");
                if tryb == "foreground"
                    && !(CUA_NA_WIERZCHU.contains(&akcja) || akcja == "bring_to_front")
                {
                    r.err(format!(
                        "{}: command_allowlist {}: na wierzchu tylko działania wejścia ({})",
                        a.name,
                        system::repr_napisu(&wpis),
                        CUA_NA_WIERZCHU.join(", ")
                    ));
                }
            }
        }
        if wpis.starts_with("plugin_rule:komputer") {
            r.err(format!(
                "{}: command_allowlist {}: zgody na Twój komputer daje tylko człowiek, nie config",
                a.name,
                system::repr_napisu(&wpis)
            ));
        }
    }
    let bot = mapa_or_pusty(cfg.get("bot_desktop"))?;
    if bot.get("auto_start").is_some_and(prawdziwa) {
        r.err(format!(
            "{}: bot_desktop.auto_start: ekran agenta to Komputer Jarva (docs/KOMPUTER.md), nie pulpit Hermesa",
            a.name
        ));
    }
    if a.komputer {
        let terminal = mapa_or_pusty(cfg.get("terminal"))?;
        for (plat, ts) in &toolsets {
            if zawiera_w_ts(Some(ts), "code_execution") {
                r.err(format!(
                    "{}: agent z computer_use nie może mieć code_execution (na {plat}): kod działałby obok kluczy floty",
                    a.name
                ));
            }
        }
        let backend = match terminal.get("backend") {
            None => "local".to_owned(),
            Some(v) => tekst_pythona(v),
        };
        let sync_nie_zero = match terminal.get("sync_back_max_bytes") {
            None => true,
            Some(v) => !py_rowne_int(v, 0),
        };
        let ma_terminal = toolsets
            .values()
            .any(|ts| iter_zawiera(ts, "terminal"));
        if backend != "local" && sync_nie_zero && ma_terminal {
            r.err(format!(
                "{}: terminal w Komputerze Jarva wymaga terminal.sync_back_max_bytes: 0 (zdalny katalog nie wraca do profilu)",
                a.name
            ));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- aplikacja agenta

fn limit_tekstu(k: &str) -> usize {
    match k {
        "nazwa" | "nazwa_en" | "etykieta" | "etykieta_en" | "tytul" | "tytul_en" => 40,
        "opis" | "opis_en" => 200,
        "ikona" => 8,
        "szablon" => APL_TEKST_MAKS,
        "podpowiedz" | "podpowiedz_en" => 120,
        _ => 200,
    }
}

fn aplik_tekst(
    d: &Map<String, Value>,
    k: &str,
    gdzie: &str,
    bledy: &mut Vec<String>,
    wymagany: bool,
) {
    let Some(v) = d.get(k) else {
        if wymagany {
            bledy.push(format!("{gdzie}: brak „{k}”"));
        }
        return;
    };
    let limit = limit_tekstu(k);
    let ok = match v {
        Value::String(s) => {
            !system::py_strip(s).is_empty()
                && s.chars().count() <= limit
                && !s.chars().any(|c| (c as u32) < 32)
        }
        _ => false,
    };
    if !ok {
        bledy.push(format!(
            "{gdzie}.{k}: tekst 1–{limit} znaków bez znaków sterujących"
        ));
    }
}

fn aplik_polecenie(
    p: Option<&Value>,
    gdzie: &str,
    bledy: &mut Vec<String>,
    profil: Option<&Path>,
    z_polem: bool,
) {
    let Some(Value::Array(lista)) = p else {
        bledy.push(format!("{gdzie}: polecenie to lista 1–12 napisów"));
        return;
    };
    if lista.is_empty()
        || lista.len() > 12
        || !lista.iter().all(|x| matches!(x, Value::String(_)))
    {
        bledy.push(format!("{gdzie}: polecenie to lista 1–12 napisów"));
        return;
    }
    let p0 = lista[0].as_str().unwrap_or("");
    if !RE_APP_SKRYPT.is_match(p0) {
        bledy.push(format!(
            "{gdzie}: pierwszy element to skrypt profilu scripts/<nazwa>.py"
        ));
    } else if let Some(prof) = profil {
        let skrypt = resolve(&zlacz(prof, Path::new(p0)));
        let scripts = resolve(&zlacz(prof, "scripts"));
        if !skrypt.is_file() || !skrypt.as_path().ancestors().skip(1).any(|p| p == scripts.as_path()) {
            bledy.push(format!("{gdzie}: nie ma {p0} w profilu"));
        }
    }
    let mut pola = 0usize;
    for x in &lista[1..] {
        let tekst = x.as_str().unwrap_or("");
        if tekst == APL_POLE {
            pola += 1;
            continue;
        }
        if !RE_APP_ARGUMENT.is_match(tekst) {
            let przyciete: String = tekst.chars().take(30).collect();
            bledy.push(format!(
                "{gdzie}: argument {}: litery, cyfry, spacje w środku i .,:=/+- (1–64 znaki)",
                system::repr_napisu(&przyciete)
            ));
        }
    }
    if z_polem && pola != 1 {
        bledy.push(format!(
            "{gdzie}: akcja z polem ma dokładnie jeden argument {APL_POLE}"
        ));
    }
    if !z_polem && pola > 0 {
        bledy.push(format!("{gdzie}: {APL_POLE} bez pola i szablonu"));
    }
}

fn aplik_sciezka(s: Option<&Value>, gdzie: &str, zrodla: &Value, bledy: &mut Vec<String>) {
    if let Some(Value::String(tekst)) = s {
        let zrodlo = tekst.split('.').next().unwrap_or("");
        if RE_APP_SCIEZKA.is_match(tekst) && zawiera_py(zrodla, zrodlo) {
            return;
        }
    }
    bledy.push(format!(
        "{gdzie}: ścieżka danych „<źródło>.<klucz>…” ze źródła z manifestu"
    ));
}

fn aplik_sekcja(s: Option<&Value>, gdzie: &str, m: &Map<String, Value>, bledy: &mut Vec<String>) {
    let Some(Value::Object(sekcja)) = s else {
        bledy.push(format!("{gdzie}: sekcja to obiekt"));
        return;
    };
    for k in dodatkowe_klucze(sekcja, &APL_KLUCZE_SEKCJI) {
        bledy.push(format!("{gdzie}: nieznany klucz „{k}”"));
    }
    let typ = sekcja.get("typ");
    if !typ
        .and_then(Value::as_str)
        .is_some_and(|t| APL_TYPY.contains(&t))
    {
        bledy.push(format!("{gdzie}.typ: jeden z {}", APL_TYPY.join(", ")));
    }
    for k in ["tytul", "tytul_en"] {
        aplik_tekst(sekcja, k, gdzie, bledy, false);
    }
    if matches!(typ, Some(Value::String(t)) if t == "akcje") {
        let akcje_wart = m.get("akcje");
        let a = sekcja.get("akcje");
        let ok = match a {
            Some(Value::Array(lista)) if !lista.is_empty() => {
                let akcje_map = akcje_wart.and_then(Value::as_object);
                lista.iter().all(|x| match x {
                    Value::String(nazwa) => {
                        akcje_map.is_some_and(|m| m.contains_key(nazwa))
                    }
                    _ => false,
                })
            }
            _ => false,
        };
        if !ok {
            bledy.push(format!("{gdzie}.akcje: lista akcji z manifestu"));
        }
    } else {
        let zrodla = m
            .get("zrodla")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        aplik_sciezka(sekcja.get("dane"), &format!("{gdzie}.dane"), &zrodla, bledy);
    }
    if sekcja.contains_key("szeroka") && !matches!(sekcja.get("szeroka"), Some(Value::Bool(_))) {
        bledy.push(format!("{gdzie}.szeroka: prawda albo fałsz"));
    }
}

fn sprawdz_aplikacji(m: &Value, profil: Option<&Path>) -> Vec<String> {
    let mut bledy: Vec<String> = Vec::new();
    let Some(mapa) = m.as_object() else {
        return vec!["manifest to obiekt JSON".to_owned()];
    };
    for k in dodatkowe_klucze(mapa, &APL_KLUCZE) {
        bledy.push(format!("nieznany klucz „{k}”"));
    }
    if !mapa.get("wersja").is_some_and(|v| py_rowne_int(v, APL_WERSJA)) {
        bledy.push(format!("wersja: {APL_WERSJA}"));
    }
    for k in ["nazwa", "ikona"] {
        aplik_tekst(mapa, k, "manifest", &mut bledy, true);
    }
    for k in ["nazwa_en", "opis", "opis_en"] {
        aplik_tekst(mapa, k, "manifest", &mut bledy, false);
    }
    for k in ["akcent", "akcent_2"] {
        if let Some(v) = mapa.get(k) {
            let ok = matches!(v, Value::String(s) if RE_APP_KOLOR.is_match(s));
            if !ok {
                bledy.push(format!("{k}: kolor #RRGGBB"));
            }
        }
    }
    let zrodla: Map<String, Value> = match mapa.get("zrodla") {
        Some(Value::Object(z)) if (1..=8).contains(&z.len()) => z.clone(),
        _ => {
            bledy.push("zrodla: 1–8 źródeł danych".to_owned());
            Map::new()
        }
    };
    for (zid, z) in &zrodla {
        let g = format!("zrodla.{zid}");
        let Some(zm) = z.as_object() else {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        };
        if !RE_APP_ID.is_match(zid) {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        for k in dodatkowe_klucze(zm, &APL_KLUCZE_ZRODLA) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        aplik_polecenie(zm.get("polecenie"), &g, &mut bledy, profil, false);
        if let Some(v) = zm.get("limit_s") {
            let ok = py_is_int(v).is_some_and(|n| (1..=APL_LIMIT_MAKS_S).contains(&n));
            if !ok {
                bledy.push(format!("{g}.limit_s: 1–{APL_LIMIT_MAKS_S}"));
            }
        }
        if let Some(v) = zm.get("odswiez_s") {
            let ok = py_is_int(v).is_some_and(|n| n == 0 || (10..=3600).contains(&n));
            if !ok {
                bledy.push(format!("{g}.odswiez_s: 0 albo 10–3600"));
            }
        }
    }
    let akcje: Map<String, Value> = match mapa.get("akcje") {
        None => Map::new(),
        Some(Value::Object(a)) if a.len() <= 16 => a.clone(),
        _ => {
            bledy.push("akcje: najwyżej 16 akcji".to_owned());
            Map::new()
        }
    };
    for (aid, a) in &akcje {
        let g = format!("akcje.{aid}");
        let Some(am) = a.as_object() else {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        };
        if !RE_APP_ID.is_match(aid) {
            bledy.push(format!("{g}: id [a-z][a-z0-9_]* i obiekt"));
            continue;
        }
        for k in dodatkowe_klucze(am, &APL_KLUCZE_AKCJI) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        aplik_tekst(am, "etykieta", &g, &mut bledy, true);
        for k in [
            "etykieta_en",
            "ikona",
            "szablon",
            "podpowiedz",
            "podpowiedz_en",
            "opis",
            "opis_en",
        ] {
            aplik_tekst(am, k, &g, &mut bledy, false);
        }
        for k in ["pole", "zdjecie"] {
            if am.contains_key(k) && !matches!(am.get(k), Some(Value::Bool(_))) {
                bledy.push(format!("{g}.{k}: prawda albo fałsz"));
            }
        }
        let rodzaj = am.get("rodzaj");
        let rodzaj_str = rodzaj.and_then(Value::as_str);
        if rodzaj_str == Some("rozmowa") {
            if am.contains_key("polecenie") || am.contains_key("limit_s") {
                bledy.push(format!(
                    "{g}: akcja „rozmowa” nie ma polecenia (wiadomość idzie do rozmowy)"
                ));
            }
            if !(prawda_opt(am.get("pole"))
                || prawda_opt(am.get("szablon"))
                || prawda_opt(am.get("zdjecie")))
            {
                bledy.push(format!(
                    "{g}: akcja „rozmowa” ma pole, szablon albo zdjęcie"
                ));
            }
        } else if rodzaj_str == Some("polecenie") {
            let z_polem = prawda_opt(am.get("pole")) || prawda_opt(am.get("szablon"));
            aplik_polecenie(am.get("polecenie"), &g, &mut bledy, profil, z_polem);
            if prawda_opt(am.get("zdjecie")) {
                bledy.push(format!("{g}: zdjęcie idzie tylko do rozmowy"));
            }
            if let Some(v) = am.get("limit_s") {
                let ok = py_is_int(v).is_some_and(|n| (1..=APL_LIMIT_MAKS_S).contains(&n));
                if !ok {
                    bledy.push(format!("{g}.limit_s: 1–{APL_LIMIT_MAKS_S}"));
                }
            }
        } else {
            bledy.push(format!("{g}.rodzaj: rozmowa albo polecenie"));
        }
        if let Some(odswiez) = am.get("odswiez") {
            let ok = match odswiez {
                Value::Array(lista) => lista.iter().all(|x| match x {
                    Value::String(s) => zrodla.contains_key(s),
                    _ => false,
                }),
                _ => false,
            };
            if !ok {
                bledy.push(format!("{g}.odswiez: lista źródeł z manifestu"));
            }
        }
        if let Some(zapas) = am.get("zapas") {
            let ok = matches!(zapas, Value::String(s) if s == "rozmowa")
                && rodzaj_str == Some("polecenie");
            if !ok {
                bledy.push(format!(
                    "{g}.zapas: tylko „rozmowa” przy akcji „polecenie”"
                ));
            }
        }
    }
    let strona = mapa.get("strona").filter(|v| !v.is_null());
    let widoki_wart: Value = match mapa.get("widoki") {
        Some(v) => v.clone(),
        None => {
            if strona.is_some_and(prawdziwa) {
                Value::Array(Vec::new())
            } else {
                Value::Null
            }
        }
    };
    let widoki: Vec<Value> = match &widoki_wart {
        Value::Array(lista) => {
            let min = if strona.is_some_and(prawdziwa) { 0 } else { 1 };
            if lista.len() >= min && lista.len() <= 12 {
                lista.clone()
            } else {
                bledy.push("widoki: 1–12 widoków".to_owned());
                Vec::new()
            }
        }
        _ => {
            bledy.push("widoki: 1–12 widoków".to_owned());
            Vec::new()
        }
    };
    let mut ids: Vec<Value> = Vec::new();
    for (i, w) in widoki.iter().enumerate() {
        let g = format!("widoki[{i}]");
        let Some(wm) = w.as_object() else {
            bledy.push(format!("{g}: widok to obiekt"));
            continue;
        };
        for k in dodatkowe_klucze(wm, &APL_KLUCZE_WIDOKU) {
            bledy.push(format!("{g}: nieznany klucz „{k}”"));
        }
        let id_val = wm.get("id");
        let id_tekst = match id_val {
            None => String::new(),
            Some(v) => tekst_pythona(v),
        };
        let id_szukany = id_val.cloned().unwrap_or(Value::Null);
        let duplikat = ids
            .iter()
            .any(|x| jarvo_build::util::rowne_py(x, &id_szukany));
        if !RE_APP_ID.is_match(&id_tekst) || duplikat {
            bledy.push(format!("{g}.id: jednoznaczne [a-z][a-z0-9_]*"));
        }
        ids.push(id_szukany);
        aplik_tekst(wm, "tytul", &g, &mut bledy, true);
        for k in ["tytul_en", "ikona"] {
            aplik_tekst(wm, k, &g, &mut bledy, false);
        }
        let sekcje = match wm.get("sekcje") {
            Some(Value::Array(lista)) if (1..=12).contains(&lista.len()) => lista.clone(),
            _ => {
                bledy.push(format!("{g}.sekcje: 1–12 sekcji"));
                continue;
            }
        };
        for (j, s) in sekcje.iter().enumerate() {
            aplik_sekcja(Some(s), &format!("{g}.sekcje[{j}]"), mapa, &mut bledy);
        }
    }
    let naglowek: Vec<Value> = match mapa.get("naglowek") {
        None => Vec::new(),
        Some(Value::Array(lista)) if lista.len() <= 3 => lista.clone(),
        _ => {
            bledy.push("naglowek: najwyżej 3 sekcje".to_owned());
            Vec::new()
        }
    };
    for (j, s) in naglowek.iter().enumerate() {
        aplik_sekcja(Some(s), &format!("naglowek[{j}]"), mapa, &mut bledy);
    }
    let uklad: Vec<Value> = match mapa.get("uklad") {
        None => Vec::new(),
        Some(Value::Array(lista)) if lista.len() <= 16 => lista.clone(),
        _ => {
            bledy.push("uklad: najwyżej 16 sekcji".to_owned());
            Vec::new()
        }
    };
    for (j, s) in uklad.iter().enumerate() {
        aplik_sekcja(Some(s), &format!("uklad[{j}]"), mapa, &mut bledy);
    }
    if let Some(szybkie) = mapa.get("szybkie") {
        let ok = match szybkie {
            Value::Array(lista) if lista.len() <= 8 => {
                let akcje_wart = mapa.get("akcje").filter(|v| prawdziwa(v));
                lista
                    .iter()
                    .all(|x| akcje_wart.is_some_and(|av| zawiera_wartosc(av, Some(x))))
            }
            _ => false,
        };
        if !ok {
            bledy.push("szybkie: najwyżej 8 akcji z manifestu".to_owned());
        }
    }
    let zrodla_val = Value::Object(zrodla.clone());
    if let Some(v) = mapa.get("swieta") {
        aplik_sciezka(Some(v), "swieta", &zrodla_val, &mut bledy);
    }
    if let Some(v) = mapa.get("podglad") {
        aplik_sciezka(Some(v), "podglad", &zrodla_val, &mut bledy);
    }
    if let Some(v) = mapa.get("odpowiedzi") {
        let ok = matches!(v, Value::String(s) if APL_ODPOWIEDZI.contains(&s.as_str()));
        if !ok {
            bledy.push(format!(
                "odpowiedzi: jeden z {}",
                APL_ODPOWIEDZI.join(", ")
            ));
        }
    }
    if let Some(p) = mapa.get("przyrost") {
        let ok = match p {
            Value::Object(pm) => pm
                .keys()
                .all(|k| k.as_str() == "dane" || k.as_str() == "jednostka"),
            _ => false,
        };
        if !ok {
            bledy.push("przyrost: {dane, jednostka}".to_owned());
        } else if let Some(pm) = p.as_object() {
            aplik_sciezka(pm.get("dane"), "przyrost.dane", &zrodla_val, &mut bledy);
            if let Some(j) = pm.get("jednostka") {
                let ok = matches!(j, Value::String(s) if !s.is_empty() && s.chars().count() <= 8);
                if !ok {
                    bledy.push("przyrost.jednostka: 1–8 znaków".to_owned());
                }
            }
        }
    }
    strona_i_most(mapa, &zrodla_val, &akcje, profil, &mut bledy);
    bledy
}

fn strona_i_most(
    m: &Map<String, Value>,
    zrodla: &Value,
    akcje: &Map<String, Value>,
    profil: Option<&Path>,
    bledy: &mut Vec<String>,
) {
    let strona = m.get("strona").filter(|v| !v.is_null());
    let most = m.get("most").filter(|v| !v.is_null());
    if strona.is_none() && most.is_none() {
        return;
    }
    if strona.is_none() || most.is_none() {
        bledy.push("strona i most idą razem".to_owned());
    }
    if let Some(strona) = strona {
        if let Value::String(s) = strona {
            if !RE_APP_STRONA.is_match(s) {
                bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned());
            } else if let Some(prof) = profil {
                let plik = resolve(&zlacz_wiele(prof, &["app", s.as_str()]));
                let app_dir = resolve(&zlacz(prof, "app"));
                if !plik.as_path().ancestors().skip(1).any(|p| p == app_dir.as_path()) || !plik.is_file() {
                    bledy.push(format!("strona: nie ma app/{s} w profilu"));
                } else if let Ok(meta) = fs::metadata(&plik) {
                    if meta.len() > APL_STRONA_MAKS {
                        bledy.push(format!(
                            "strona: app/{s} ponad {} MB",
                            APL_STRONA_MAKS / 1_000_000
                        ));
                    }
                }
            }
        } else {
            bledy.push("strona: nazwa pliku <nazwa>.html w app/ profilu".to_owned());
        }
    }
    let Some(most) = most else {
        return;
    };
    let Some(mm) = most.as_object() else {
        bledy.push("most: obiekt {stan, wpis, cofnij, zdjecie}".to_owned());
        return;
    };
    for k in dodatkowe_klucze(mm, &APL_KLUCZE_MOSTU) {
        bledy.push(format!("most: nieznany klucz „{k}”"));
    }
    let stan_ok = match (zrodla.as_object(), mm.get("stan")) {
        (Some(zrodla_map), Some(Value::String(stan))) => zrodla_map.contains_key(stan),
        _ => false,
    };
    if !stan_ok {
        bledy.push("most.stan: źródło z manifestu".to_owned());
    }
    for (k, z_polem) in [("wpis", true), ("cofnij", false)] {
        if !mm.contains_key(k) {
            continue;
        }
        let a = match mm.get(k) {
            Some(Value::String(nazwa)) => akcje.get(nazwa),
            _ => None,
        };
        let Some(am) = a.and_then(Value::as_object) else {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        };
        let jest_polecenie = matches!(am.get("rodzaj"), Some(Value::String(s)) if s == "polecenie")
            && matches!(am.get("polecenie"), Some(Value::Array(_)));
        if !jest_polecenie {
            bledy.push(format!("most.{k}: akcja „polecenie” z manifestu"));
            continue;
        }
        let polecenie = am
            .get("polecenie")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ma_pole = polecenie.iter().any(|x| x.as_str() == Some(APL_POLE));
        if ma_pole != z_polem {
            let opis = if z_polem {
                "z polem {tekst}"
            } else {
                "bez pola {tekst}"
            };
            bledy.push(format!("most.{k}: akcja {opis}"));
        } else if let Some(odswiez) = am.get("odswiez") {
            if prawdziwa(odswiez) && !zawiera_wartosc(odswiez, mm.get("stan")) {
                bledy.push(format!(
                    "most.{k}: odswiez akcji obejmuje źródło most.stan albo jest puste (polecenie zwraca stan)"
                ));
            }
        }
    }
    for k in ["zdjecie", "zdjecie_en"] {
        if let Some(v) = mm.get(k) {
            let ok = match v {
                Value::String(s) => {
                    !system::py_strip(s).is_empty()
                        && s.chars().count() <= APL_TEKST_MAKS
                        && !s.chars().any(|c| (c as u32) < 32)
                }
                _ => false,
            };
            if !ok {
                bledy.push(format!(
                    "most.{k}: tekst 1–{APL_TEKST_MAKS} znaków bez znaków sterujących"
                ));
            }
        }
    }
}

// ---------------------------------------------------------------- kalibracja, lock, źródła, cron, evals

fn check_calibration(repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    for fam in CALIBRATION_FAMILIES {
        let path = zlacz_wiele(repo, &["shared", "calibration", &format!("{fam}.md")]);
        if !path.exists() {
            r.err(format!("calibration: brak {}", w_repo(&path, None, repo)));
            continue;
        }
        let tekst = czytaj_tekst(&path)?;
        let tekst = RE_CALIBRATION_COMMENT.replace_all(&tekst, "").into_owned();
        let mut czesci: HashMap<String, String> = HashMap::new();
        for p in RE_HEADING3.split(&tekst).skip(1) {
            let (head, body) = match p.split_once('\n') {
                Some((a, b)) => (a, b),
                None => (p, ""),
            };
            czesci.insert(system::py_strip(head).to_owned(), body.to_owned());
        }
        for sec in ["Wszyscy", "Orkiestrator", "Wykonawca"] {
            let Some(body) = czesci.get(sec) else {
                r.err(format!("calibration/{fam}.md: brak sekcji ### {sec}"));
                continue;
            };
            let rules = linie(body)
                .into_iter()
                .filter(|ln| ln.trim_start_matches(system::py_isspace).starts_with("- "))
                .count();
            if rules == 0 {
                r.err(format!("calibration/{fam}.md: sekcja {sec} bez reguł"));
            } else if rules > CALIBRATION_MAX_RULES {
                r.err(format!(
                    "calibration/{fam}.md: sekcja {sec} ma {rules} reguł (max {CALIBRATION_MAX_RULES})"
                ));
            }
        }
    }
    Ok(())
}

fn check_lock(
    fleet: &fleet::Fleet,
    own: &HashMap<String, HashSet<String>>,
    repo: &Path,
    env: &Env,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let lock = fleet::load_lock(repo, env, Some(fleet.nakladka.as_deref()))?;
    let lock_map = lock
        .as_object()
        .ok_or_else(|| attr_error(&lock, "get"))?;
    let sources: Map<String, Value> = match lock_map.get("sources") {
        None => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => return Err(attr_error(inne, "items")),
    };
    for (name, spec) in &sources {
        let specm = spec
            .as_object()
            .ok_or_else(|| attr_error(spec, "get"))?;
        if specm.get("type").and_then(Value::as_str) == Some("git")
            && !RE_LOCK_SHA40.is_match(&str_map(specm, "rev", ""))
        {
            r.err(format!(
                "lock: źródło {name} musi być przypięte do pełnego SHA"
            ));
        }
        if !specm.get("license").is_some_and(prawdziwa) {
            r.err(format!("lock: źródło {name} bez licencji"));
        }
    }
    let aktywni_agenci = fleet.aktywni();
    let aktywni: HashMap<String, &fleet::Agent> = aktywni_agenci
        .iter()
        .map(|a| (a.name.clone(), a))
        .collect();
    let agents: Map<String, Value> = match lock_map.get("agents") {
        None => Map::new(),
        Some(v) if !prawdziwa(v) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => return Err(attr_error(inne, "items")),
    };
    for (agent, entries) in &agents {
        if !aktywni.contains_key(agent) {
            r.err(format!(
                "lock: agent {agent} nie jest aktywny we fleet.yaml"
            ));
        }
        let skille = aktywni.get(agent).map(|a| zlacz(&a.dir(), "skills"));
        let mut dests: HashSet<String> = HashSet::new();
        let mut vnames: HashSet<String> = HashSet::new();
        let lista: Vec<Value> = if prawdziwa(entries) {
            iterowalne(entries)?
        } else {
            Vec::new()
        };
        for e in lista {
            let em = e.as_object().ok_or_else(|| attr_error(&e, "get"))?;
            if !zawiera_klucz_map(&sources, em.get("source")) {
                r.err(format!(
                    "lock/{agent}: nieznane źródło {}",
                    repr_opt(em.get("source"))
                ));
            }
            let dest = str_map(em, "dest", "");
            let nakladka = fleet::w_nakladce(&dest);
            if nakladka {
                if !RE_LOCK_DEST3.is_match(&dest) {
                    r.err(format!(
                        "lock/{agent}: dest {} musi mieć postać kategoria/nazwa/podkatalog",
                        system::repr_napisu(&dest)
                    ));
                } else if let Some(sk) = &skille {
                    let pod = dest.rsplit_once('/').map(|(a, _)| a).unwrap_or(dest.as_str());
                    let p = zlacz(&zlacz(sk, Path::new(pod)), Path::new("SKILL.md"));
                    if !p.is_file() {
                        r.err(format!(
                            "lock/{agent}: dest {}: podkatalog tylko w skillu własnym agenta (brak profiles/{agent}/skills/{pod}/SKILL.md)",
                            system::repr_napisu(&dest)
                        ));
                    }
                }
            } else if !RE_LOCK_DEST2.is_match(&dest) {
                r.err(format!(
                    "lock/{agent}: dest {} musi mieć postać kategoria/nazwa",
                    system::repr_napisu(&dest)
                ));
            }
            if !dests.insert(dest.clone()) {
                r.err(format!("lock/{agent}: zduplikowany dest {dest}"));
            }
            if let Some(pomin) = em.get("pomin") {
                if !pomin.is_null() {
                    let ok = match pomin {
                        Value::Array(lista) => {
                            if !lista
                                .iter()
                                .all(|p| matches!(p, Value::String(s) if !s.is_empty()))
                            {
                                false
                            } else {
                                let ma_skill = lista.iter().any(|p| p.as_str() == Some("SKILL.md"));
                                let ma_licencje = lista.iter().any(|p| {
                                    p.as_str()
                                        .is_some_and(|s| s.to_uppercase().starts_with("LICENSE"))
                                });
                                !(ma_skill && !nakladka) && !ma_licencje
                            }
                        }
                        _ => false,
                    };
                    if !ok {
                        r.err(format!(
                            "lock/{agent}: {dest}: `pomin` to lista wzorców plików (bez licencji; SKILL.md tylko w nakładce)"
                        ));
                    }
                }
            }
            if nakladka {
                continue;
            }
            let vname = dest.rsplit('/').next().unwrap_or(dest.as_str()).to_owned();
            if vnames.contains(&vname)
                || own
                    .get(agent)
                    .is_some_and(|s| s.contains(&vname))
            {
                r.err(format!(
                    "lock/{agent}: kolizja nazwy skilla {}",
                    system::repr_napisu(&vname)
                ));
            }
            vnames.insert(vname);
        }
    }
    Ok(())
}

fn check_skan_wyjatki(repo: &Path, env: &Env, r: &mut Raport) -> Result<(), BladSkryptu> {
    let path = zlacz_wiele(repo, &["vendor", "skan-wyjatki.yaml"]);
    if !path.exists() {
        return Ok(());
    }
    let lock = fleet::load_lock(repo, env, None)?;
    let lock_map = lock
        .as_object()
        .ok_or_else(|| attr_error(&lock, "get"))?;
    let sources_val = lock_map
        .get("sources")
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let mut entries: Vec<(Value, Value)> = Vec::new();
    match lock_map.get("agents") {
        None => {}
        Some(v) if !prawdziwa(v) => {}
        Some(Value::Object(agenci)) => {
            for entries_val in agenci.values() {
                if !prawdziwa(entries_val) {
                    continue;
                }
                for e in iterowalne(entries_val)? {
                    let em = e.as_object().ok_or_else(|| attr_error(&e, "get"))?;
                    entries.push((
                        em.get("source").cloned().unwrap_or(Value::Null),
                        em.get("path").cloned().unwrap_or(Value::Null),
                    ));
                }
            }
        }
        Some(inne) => return Err(attr_error(inne, "values")),
    }
    let dane = fleet::load_yaml(&path)?;
    let dane_map = mapa_or_pusty(Some(&dane))?;
    let lista_val = dane_map
        .get("wyjatki")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Array(Vec::new()));
    let lista = iterowalne(&lista_val)?;
    for (i, w) in lista.iter().enumerate() {
        let numer = i + 1;
        let wm = w.as_object().ok_or_else(|| attr_error(w, "get"))?;
        let tag = format!(
            "skan-wyjatki #{numer} ({}:{})",
            str_wartosc(wm.get("zrodlo")),
            str_wartosc(wm.get("skill"))
        );
        for pole in ["zrodlo", "rev", "skill", "regula", "powod"] {
            if !wm.get(pole).is_some_and(prawdziwa) {
                r.err(format!("{tag}: brak pola {pole}"));
            }
        }
        let sources_map = sources_val
            .as_object()
            .ok_or_else(|| attr_error(&sources_val, "get"))?;
        let spec_val = match wm.get("zrodlo") {
            Some(Value::String(s)) => sources_map.get(s),
            _ => None,
        };
        let spec = match spec_val {
            None => {
                r.err(format!("{tag}: nieznane źródło"));
                continue;
            }
            Some(v) if v.is_null() => {
                r.err(format!("{tag}: nieznane źródło"));
                continue;
            }
            Some(v) => v,
        };
        let specm = spec
            .as_object()
            .ok_or_else(|| attr_error(spec, "get"))?;
        let para = (
            wm.get("zrodlo").cloned().unwrap_or(Value::Null),
            wm.get("skill").cloned().unwrap_or(Value::Null),
        );
        let w_locku = entries
            .iter()
            .any(|(a, b)| jarvo_build::util::rowne_py(a, &para.0) && jarvo_build::util::rowne_py(b, &para.1));
        if !w_locku {
            r.err(format!("{tag}: tego skilla nie ma w locku"));
        }
        let rev_val = wm.get("rev");
        let rev = if rev_val.is_some_and(prawdziwa) {
            tekst_pythona(rev_val.unwrap())
        } else {
            String::new()
        };
        if rev == "*" && specm.get("type").and_then(Value::as_str) != Some("repo-tree") {
            r.err(format!(
                "{tag}: rev „*” tylko dla skilli z tego repo; cudze przypinamy do commitu"
            ));
        }
        if specm.get("type").and_then(Value::as_str) == Some("git") && rev != "*" {
            let lock_rev = str_map(specm, "rev", "");
            if !lock_rev.starts_with(&rev) {
                let skrot: String = str_wartosc(specm.get("rev")).chars().take(7).collect();
                r.warn(format!(
                    "{tag}: rev {rev} ≠ lock {skrot}: wyjątek nie działa, przejrzyj ustalenie na nowo"
                ));
            }
        }
    }
    Ok(())
}

fn check_zrodla(repo: &Path, env: &Env, r: &mut Raport) -> Result<(), BladSkryptu> {
    let path = zlacz_wiele(repo, &["vendor", "zrodla.yaml"]);
    if !path.exists() {
        r.err("brak vendor/zrodla.yaml (spis źródeł)");
        return Ok(());
    }
    let dane = fleet::load_yaml(&path)?;
    let dane_map = mapa_or_pusty(Some(&dane))?;
    let zrodla_val = dane_map
        .get("zrodla")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let zrodla = zrodla_val
        .as_object()
        .ok_or_else(|| attr_error(&zrodla_val, "items"))?
        .clone();
    let mut repos: Vec<(String, String)> = Vec::new();
    for (name, spec_val) in &zrodla {
        let specm: Map<String, Value> = if prawdziwa(spec_val) {
            spec_val
                .as_object()
                .cloned()
                .ok_or_else(|| attr_error(spec_val, "get"))?
        } else {
            Map::new()
        };
        if !RE_ZRODLO_NAZWA.is_match(name) {
            r.err(format!(
                "zrodla: nazwa {} tylko z małych liter, cyfr i myślników",
                system::repr_napisu(name)
            ));
        }
        if specm.get("paczka").is_some_and(prawdziwa) {
            let paczka = tekst_pythona(specm.get("paczka").unwrap());
            if !RE_PACZKA.is_match(&paczka) {
                r.err(format!(
                    "zrodla/{name}: paczka musi być adresem https archiwum .tar.gz / .tgz / .tar.xz / .tar.bz2 / .tar / .zip"
                ));
            }
            if !RE_SHA256.is_match(&str_map(&specm, "przejrzane", "")) {
                r.err(format!(
                    "zrodla/{name}: przejrzane paczki musi być jej SHA-256 (64 znaki)"
                ));
            }
            if specm.get("kopia").is_some_and(prawdziwa) {
                let kopia = tekst_pythona(specm.get("kopia").unwrap());
                if !zlacz(repo, Path::new(&kopia)).is_dir() {
                    r.err(format!(
                        "zrodla/{name}: kopia {kopia} nie istnieje w repo"
                    ));
                }
            }
            if !specm
                .get("status")
                .and_then(Value::as_str)
                .is_some_and(|s| ZRODLA_STATUSY.contains(&s))
            {
                r.err(format!(
                    "zrodla/{name}: status {} spoza {}",
                    repr_opt(specm.get("status")),
                    repr_lista_str(ZRODLA_STATUSY)
                ));
            }
            continue;
        }
        let repo_tekst = str_map(&specm, "repo", "");
        let dopas = RE_REPO.captures(&repo_tekst);
        let klucz = match &dopas {
            Some(c) => {
                let g1 = c.get(1).map(|m| m.as_str()).unwrap_or("");
                let g2 = c.get(2).map(|m| m.as_str()).unwrap_or("");
                format!("{g1}{g2}").to_lowercase()
            }
            None => String::new(),
        };
        if dopas.is_none() {
            r.err(format!(
                "zrodla/{name}: repo musi być adresem https://github.com/<właściciel>/<repo> albo https://huggingface.co/<właściciel>/<model>"
            ));
        } else if let Some((_, inny)) = repos.iter().find(|(k, _)| k == &klucz) {
            r.err(format!(
                "zrodla/{name}: repo już w spisie jako {inny}"
            ));
        } else {
            repos.push((klucz, name.clone()));
        }
        if !specm
            .get("status")
            .and_then(Value::as_str)
            .is_some_and(|s| ZRODLA_STATUSY.contains(&s))
        {
            r.err(format!(
                "zrodla/{name}: status {} spoza {}",
                repr_opt(specm.get("status")),
                repr_lista_str(ZRODLA_STATUSY)
            ));
        }
        if !RE_LOCK_SHA40.is_match(&str_map(&specm, "przejrzane", "")) {
            r.err(format!(
                "zrodla/{name}: przejrzane musi być pełnym SHA commitu"
            ));
        }
        if let Some(g) = specm.get("galaz") {
            let galaz = if prawdziwa(g) {
                tekst_pythona(g)
            } else {
                String::new()
            };
            if !RE_GALAZ.is_match(&galaz) {
                r.err(format!(
                    "zrodla/{name}: galaz to nazwa gałęzi wydań (np. 8.1), bez refs/heads/"
                ));
            }
        }
    }
    let sources_md = czytaj_tekst(&zlacz_wiele(repo, &["docs", "SOURCES.md"]))?;
    let mut w_sources: BTreeSet<String> = BTreeSet::new();
    for c in RE_GITHUB_W_SOURCES.captures_iter(&sources_md) {
        let m = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let m = m.to_lowercase();
        let m = m.strip_suffix(".git").unwrap_or(&m).trim_end_matches('.').to_owned();
        w_sources.insert(m);
    }
    let mut w_modele: BTreeSet<String> = BTreeSet::new();
    let mut szukaj_hf = 0usize;
    while let Some(rel) = sources_md[szukaj_hf..].find("huggingface.co/") {
        let idx = szukaj_hf + rel;
        let Some(c) = RE_HF_W_SOURCES.captures(&sources_md[idx..]) else {
            szukaj_hf = idx + 1;
            continue;
        };
        let m = c.get(1).map(|m| m.as_str()).unwrap_or("");
        if m.starts_with("datasets/") || m.starts_with("spaces/") {
            szukaj_hf = idx + 1;
            continue;
        }
        w_modele.insert(format!("huggingface.co/{}", m.to_lowercase()));
        szukaj_hf = idx + c.get(0).map(|m| m.end()).unwrap_or(0);
    }
    for repo_key in &w_sources {
        if !repos.iter().any(|(k, _)| k.as_str() == repo_key.as_str()) {
            r.err(format!(
                "zrodla: github.com/{repo_key} (docs/SOURCES.md) nie ma w vendor/zrodla.yaml"
            ));
        }
    }
    let lock = fleet::load_lock(repo, env, None)?;
    let lock_map = lock
        .as_object()
        .ok_or_else(|| attr_error(&lock, "get"))?;
    let sources_lock: Map<String, Value> = match lock_map.get("sources") {
        None => Map::new(),
        Some(v) if !prawdziwa(v) => Map::new(),
        Some(Value::Object(m)) => m.clone(),
        Some(inne) => return Err(attr_error(inne, "items")),
    };
    for (name, spec) in &sources_lock {
        let url = str_map(
            spec.as_object().ok_or_else(|| attr_error(spec, "get"))?,
            "repo",
            "",
        )
        .to_lowercase();
        let url = url.strip_suffix(".git").unwrap_or(&url).to_owned();
        let typ = spec.as_object().and_then(|m| m.get("type")).and_then(Value::as_str);
        if typ == Some("git") {
            let skrot = url.strip_prefix("https://github.com/").unwrap_or(&url);
            if !repos.iter().any(|(k, _)| k.as_str() == skrot) {
                r.err(format!(
                    "zrodla: źródło {name} z skills.lock.yaml ({url}) nie ma w vendor/zrodla.yaml"
                ));
            }
        }
    }
    let mut w_lock: BTreeSet<String> = BTreeSet::new();
    for spec in sources_lock.values() {
        let url = str_map(
            spec.as_object().ok_or_else(|| attr_error(spec, "get"))?,
            "repo",
            "",
        )
        .to_lowercase();
        let url = url.strip_suffix(".git").unwrap_or(&url).to_owned();
        let skrot = url
            .strip_prefix("https://github.com/")
            .unwrap_or(&url)
            .to_owned();
        w_lock.insert(skrot);
    }
    for (repo_key, name) in &repos {
        let status = zrodla
            .get(name)
            .and_then(Value::as_object)
            .and_then(|m| m.get("status"))
            .and_then(Value::as_str);
        if status == Some("uzywane")
            && !(w_sources.contains(repo_key)
                || w_lock.contains(repo_key)
                || w_modele.contains(repo_key))
        {
            r.err(format!(
                "zrodla/{name}: status uzywane, a repo nie ma w docs/SOURCES.md (licencja i atrybucja)"
            ));
        }
    }
    Ok(())
}

fn check_cron(
    a: &fleet::Agent,
    own_skills: &HashSet<String>,
    vendored: &HashSet<String>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let src = zlacz_wiele(&a.dir(), &["cron", "jobs.yaml"]);
    if !src.exists() {
        return Ok(());
    }
    let spec = fleet::load_yaml(&src)?;
    let specm = mapa_or_pusty(Some(&spec))?;
    let jobs: Vec<Value> = match specm.get("jobs") {
        None => Vec::new(),
        Some(v) if !prawdziwa(v) => Vec::new(),
        Some(v) => iterowalne(v)?,
    };
    let mut ids: HashSet<String> = HashSet::new();
    for job in jobs {
        let jm = job.as_object().ok_or_else(|| attr_error(&job, "get"))?;
        let jid = match jm.get("id") {
            None => String::new(),
            Some(Value::String(s)) => s.clone(),
            Some(inne) => return Err(attr_error(inne, "startswith")),
        };
        if !jid.starts_with(&format!("{}-", a.name))
            && !jid.starts_with(&format!("{}-", a.name.replace("jarvo-", "")))
        {
            r.err(format!(
                "{}/cron: id {} musi zaczynać się od nazwy agenta",
                a.name,
                system::repr_napisu(&jid)
            ));
        }
        if !ids.insert(jid.clone()) {
            r.err(format!("{}/cron: zduplikowane id {jid}", a.name));
        }
        if !jm.get("schedule").is_some_and(prawdziwa) {
            r.err(format!("{}/cron/{jid}: brak schedule", a.name));
        }
        if let Some(skrypt) = jm.get("script") {
            if prawdziwa(skrypt) {
                let nazwa = tekst_pythona(skrypt);
                let p = zlacz(&zlacz(&a.dir(), "scripts"), Path::new(&nazwa));
                if !p.exists() {
                    r.err(format!(
                        "{}/cron/{jid}: brak skryptu scripts/{nazwa}",
                        a.name
                    ));
                }
            }
        }
        if let Some(skille) = jm.get("skills") {
            if prawdziwa(skille) {
                for s in iterowalne(skille)? {
                    let ok = match &s {
                        Value::String(tekst) => {
                            own_skills.contains(tekst) || vendored.contains(tekst)
                        }
                        _ => false,
                    };
                    if !ok {
                        r.err(format!(
                            "{}/cron/{jid}: skill {} nie istnieje w profilu",
                            a.name,
                            repr_wartosci(&s)
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn check_related(
    a: &fleet::Agent,
    known: &HashSet<String>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let strict = zlacz(&a.dir(), ".no-bundled-skills").exists();
    let skills_dir = zlacz(&a.dir(), "skills");
    let mut skill_files = fleet::iter_skill_files(&skills_dir);
    skill_files.sort_by_key(|p| klucz_sciezki(p, &skills_dir));
    for skill_md in skill_files {
        let Ok((fm, _)) = fleet::read_skill(&skill_md) else {
            continue;
        };
        let metadata = mapa_or_pusty(fm.get("metadata"))?;
        let hermes = mapa_or_pusty(metadata.get("hermes"))?;
        let related_val = hermes
            .get("related_skills")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let related = if prawdziwa(&related_val) {
            iterowalne(&related_val)?
        } else {
            Vec::new()
        };
        for name in related {
            let nazwa = tekst_pythona(&name);
            if !known.contains(&nazwa) {
                let katalog = skill_md
                    .parent()
                    .map(|p| jarvo_rdzen::fundament::sciezka::nazwa_path(p))
                    .unwrap_or_default();
                let msg = format!(
                    "{}/{katalog}: related_skills {} nie istnieje w profilu",
                    a.name,
                    repr_wartosci(&name)
                );
                if strict {
                    r.err(msg);
                } else {
                    r.warn(msg);
                }
            }
        }
    }
    Ok(())
}

fn check_evals(fleet: &fleet::Fleet, r: &mut Raport) -> Result<(), BladSkryptu> {
    let mut kanarki: Vec<(String, String)> = Vec::new();
    for a in fleet.aktywni() {
        let path = a.evals_file();
        if !path.exists() {
            r.err(format!("{}: brak evals/{}/scenarios.yaml", a.name, a.name));
            continue;
        }
        let dane = fleet::load_yaml(&path)?;
        let dane_map = mapa_or_pusty(Some(&dane))?;
        let scen_val = dane_map
            .get("scenarios")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let scen = iterowalne(&scen_val)?;
        let tok_val = dane_map.get("kanarek");
        let tok_ok = match tok_val {
            Some(Value::String(t)) => kanarek_ok(t),
            _ => false,
        };
        if !tok_ok {
            r.err(format!(
                "{}: evals: brak kanarka albo zły format (kanarek: \"JARVO-KANAREK-<12 hex>\", docs/RSI.md)",
                a.name
            ));
        } else if let Some(Value::String(tok)) = tok_val {
            if let Some((inny, _)) = kanarki.iter().find(|(_, v)| v == tok) {
                r.err(format!(
                    "{}: evals: kanarek taki sam jak u {inny}",
                    a.name
                ));
            } else {
                kanarki.push((a.name.clone(), tok.as_str().to_owned()));
            }
        }
        let odlozone = scen
            .iter()
            .filter(|s| evalslib::zbior(*s) == "odlozony")
            .count();
        if odlozone < 2 {
            r.err(format!(
                "{}: evals: < 2 scenariuszy w zbiorze odłożonym (pole zbior: odlozony, docs/RSI.md)",
                a.name
            ));
        }
        if scen.len() < MIN_EVALS {
            r.err(format!(
                "{}: {} scenariuszy evals < {MIN_EVALS} (Definition of Ready)",
                a.name,
                scen.len()
            ));
        }
        let mut ids: Vec<Value> = Vec::new();
        let mut n_out = 0usize;
        for s in &scen {
            let sm = s.as_object().ok_or_else(|| attr_error(s, "get"))?;
            let sid_val = sm.get("id");
            let sid_ok = sid_val.is_some_and(prawdziwa);
            let sid_duplikat = sid_val.is_some_and(|sid| {
                ids.iter()
                    .any(|x| jarvo_build::util::rowne_py(x, sid))
            });
            if !sid_ok || sid_duplikat {
                r.err(format!(
                    "{}: evals: brak albo duplikat id {}",
                    a.name,
                    repr_opt(sid_val)
                ));
            }
            ids.push(sid_val.cloned().unwrap_or(Value::Null));
            let sid_tekst = str_wartosc(sid_val);
            let typ_val = sm.get("type");
            if !typ_val
                .and_then(Value::as_str)
                .is_some_and(|t| EVAL_TYPES.contains(&t))
            {
                r.err(format!(
                    "{}: evals/{sid_tekst}: typ {}",
                    a.name,
                    repr_opt(typ_val)
                ));
            }
            if let Some(zbior) = sm.get("zbior") {
                let ok = matches!(zbior, Value::String(z) if evalslib::ZBIORY.contains(&z.as_str()));
                if !ok {
                    r.err(format!(
                        "{}: evals/{sid_tekst}: zbior {} (dozwolone: {})",
                        a.name,
                        repr_wartosci(zbior),
                        evalslib::ZBIORY.join(", ")
                    ));
                }
            }
            let input = str_map(sm, "input", "");
            if system::py_strip(&input).is_empty() {
                r.err(format!("{}: evals/{sid_tekst}: brak input", a.name));
            }
            let expect = sm.get("expect").filter(|v| prawdziwa(v));
            let should = match expect {
                None => None,
                Some(v) => {
                    let m = v.as_object().ok_or_else(|| attr_error(v, "get"))?;
                    m.get("should")
                }
            };
            if !should.is_some_and(prawdziwa) {
                r.err(format!(
                    "{}: evals/{sid_tekst}: brak expect.should",
                    a.name
                ));
            }
            if typ_val.and_then(Value::as_str) == Some("out_of_scope") {
                n_out += 1;
            }
        }
        if a.name != fleet.orchestrator() && n_out < 3 {
            r.err(format!(
                "{}: evals mają {n_out} scenariuszy out_of_scope (< 3)",
                a.name
            ));
        }
    }
    Ok(())
}

fn kanarek_ok(tekst: &str) -> bool {
    if evalslib::czy_kanarek(tekst) {
        return true;
    }
    match tekst.strip_suffix('\n') {
        Some(bez) => evalslib::czy_kanarek(bez),
        None => false,
    }
}

// ---------------------------------------------------------------- skrypty, sekrety, hq, dokumentacja

fn bash_sciezka() -> Option<String> {
    if !cfg!(windows) {
        return system::ktory(OsStr::new("bash"), None).map(|x| x.to_string_lossy().into_owned());
    }
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(git) = system::ktory(OsStr::new("git"), None) {
        let git_p = resolve(&system::pathlib(&git));
        for przodek in git_p.ancestors().skip(1).take(3) {
            kandydaci.push(przodek.join("bin").join("bash.exe"));
            kandydaci.push(przodek.join("usr").join("bin").join("bash.exe"));
        }
    }
    if let Some(v) = std::env::var_os("ProgramFiles").filter(|v| !v.is_empty()) {
        kandydaci.push(PathBuf::from(v).join("Git").join("bin").join("bash.exe"));
    }
    if let Some(v) = std::env::var_os("ProgramW6432").filter(|v| !v.is_empty()) {
        kandydaci.push(PathBuf::from(v).join("Git").join("bin").join("bash.exe"));
    }
    if let Some(v) = std::env::var_os("LOCALAPPDATA").filter(|v| !v.is_empty()) {
        kandydaci.push(
            PathBuf::from(v)
                .join("Programs")
                .join("Git")
                .join("bin")
                .join("bash.exe"),
        );
    }
    for k in kandydaci {
        if k.is_file() && !k.to_string_lossy().to_lowercase().contains("system32") {
            return Some(k.to_string_lossy().into_owned());
        }
    }
    None
}

fn check_scripts(
    repo: &Path,
    root: Option<&Path>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let baza = root.unwrap_or(repo);
    let bash = bash_sciezka();
    let mut bez_basha = 0usize;
    let mut pliki = zbierz_pliki(baza, &SKIP_DIRS);
    posortuj_sciezki(&mut pliki, baza);
    for path in pliki {
        if pominiety(&path, baza) {
            continue;
        }
        let suf = sufiks_py(&path);
        if suf == ".py" {
            let tekst = czytaj_tekst(&path)?;
            if let Some((komunikat, linia)) = sprawdz_skladnie_pythona(&tekst) {
                r.err(format!(
                    "{}: błąd składni Pythona: {komunikat} (linia {linia})",
                    w_repo(&path, root, repo)
                ));
            }
        } else if suf == ".sh" {
            let Some(bash) = bash.as_deref() else {
                bez_basha += 1;
                continue;
            };
            let wyjscie = Command::new(bash)
                .arg("-n")
                .arg(&path)
                .output()
                .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, Path::new(bash))))?;
            if !wyjscie.status.success() {
                let stderr = String::from_utf8_lossy(&wyjscie.stderr);
                let oczyszczone: String = system::py_strip(&stderr).chars().take(200).collect();
                r.err(format!(
                    "{}: błąd składni bash: {oczyszczone}",
                    w_repo(&path, root, repo)
                ));
            }
        } else if matches!(suf.as_str(), ".cjs" | ".mjs" | ".js") {
            if let Some(node) = system::ktory(OsStr::new("node"), None) {
                let node = node.to_string_lossy().into_owned();
                let wyjscie = Command::new(&node)
                    .arg("--check")
                    .arg(&path)
                    .output()
                    .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, Path::new(&node))))?;
                if !wyjscie.status.success() {
                    let stderr = String::from_utf8_lossy(&wyjscie.stderr);
                    let oczyszczone: String = system::py_strip(&stderr).chars().take(200).collect();
                    r.err(format!(
                        "{}: błąd składni JS: {oczyszczone}",
                        w_repo(&path, root, repo)
                    ));
                }
            }
        }
    }
    if bez_basha > 0 {
        r.warn(format!(
            "składnia {bez_basha} skryptów .sh niesprawdzona: brak basha (na Windows potrzebny Git Bash)"
        ));
    }
    Ok(())
}

struct SkanerPythona {
    z: Vec<char>,
    i: usize,
    linia: usize,
}

impl SkanerPythona {
    fn nowy(tekst: &str) -> Self {
        SkanerPythona {
            z: tekst.chars().collect(),
            i: 0,
            linia: 1,
        }
    }

    fn szczyt(&self) -> Option<char> {
        self.z.get(self.i).copied()
    }

    fn naprzod(&mut self) {
        if let Some(c) = self.szczyt() {
            if c == '\n' {
                self.linia += 1;
            }
            self.i += 1;
        }
    }

    fn prefiks_napisu(&self) -> Option<(usize, String)> {
        let c0 = self.szczyt()?;
        if !(c0.is_ascii_alphabetic() || c0 == '_') {
            return None;
        }
        if self.i > 0 {
            let poprz = self.z[self.i - 1];
            if poprz.is_alphanumeric() || poprz == '_' {
                return None;
            }
        }
        let mala = |c: char| c.to_ascii_lowercase();
        let c1 = self.z.get(self.i + 1).copied();
        let c2 = self.z.get(self.i + 2).copied();
        if matches!(c1, Some('\'') | Some('"')) {
            let p = mala(c0);
            if matches!(p, 'r' | 'u' | 'b' | 'f') {
                return Some((1, p.to_string()));
            }
        }
        if let Some(drugi) = c1 {
            if matches!(c2, Some('\'') | Some('"')) {
                let p = format!("{}{}", mala(c0), mala(drugi));
                if matches!(p.as_str(), "br" | "rb" | "fr" | "rf") {
                    return Some((2, p));
                }
            }
        }
        None
    }

    fn skanuj_napis(&mut self, prefiks: &str, quote: char) -> Result<(), (String, usize)> {
        let start_linia = self.linia;
        let raw = prefiks.contains('r');
        let fstring = prefiks.contains('f');
        let qpos = self.i;
        let triple = self.z.get(qpos + 1) == Some(&quote) && self.z.get(qpos + 2) == Some(&quote);
        let _ = raw;
        self.i += if triple { 3 } else { 1 };
        if triple {
            while self.i < self.z.len() {
                let c = self.z[self.i];
                if fstring && c == '{' {
                    if self.z.get(self.i + 1) == Some(&'{') {
                        self.naprzod();
                        self.naprzod();
                        continue;
                    }
                    self.naprzod();
                    self.skanuj_wyrazenie_fstring()?;
                    continue;
                }
                if fstring && c == '}' {
                    if self.z.get(self.i + 1) == Some(&'}') {
                        self.naprzod();
                        self.naprzod();
                        continue;
                    }
                    return Err(("f-string: single '}' is not allowed".to_owned(), self.linia));
                }
                if c == '\\' {
                    if fstring
                        && self
                            .z
                            .get(self.i + 1)
                            .is_some_and(|&c| c == '{' || c == '}')
                    {
                        self.naprzod();
                        continue;
                    }
                    self.naprzod();
                    self.naprzod();
                    continue;
                }
                if c == quote
                    && self.z.get(self.i + 1) == Some(&quote)
                    && self.z.get(self.i + 2) == Some(&quote)
                {
                    self.naprzod();
                    self.naprzod();
                    self.naprzod();
                    return Ok(());
                }
                self.naprzod();
            }
            let rodzaj = if fstring {
                "triple-quoted f-string"
            } else {
                "triple-quoted string"
            };
            return Err((
                format!(
                    "unterminated {rodzaj} literal (detected at line {})",
                    self.linia
                ),
                start_linia,
            ));
        }
        while self.i < self.z.len() {
            let c = self.z[self.i];
            if fstring && c == '{' {
                if self.z.get(self.i + 1) == Some(&'{') {
                    self.naprzod();
                    self.naprzod();
                    continue;
                }
                self.naprzod();
                self.skanuj_wyrazenie_fstring()?;
                continue;
            }
            if fstring && c == '}' {
                if self.z.get(self.i + 1) == Some(&'}') {
                    self.naprzod();
                    self.naprzod();
                    continue;
                }
                return Err(("f-string: single '}' is not allowed".to_owned(), self.linia));
            }
            if c == '\\' {
                if fstring
                    && self
                        .z
                        .get(self.i + 1)
                        .is_some_and(|&c| c == '{' || c == '}')
                {
                    self.naprzod();
                    continue;
                }
                if self.z.get(self.i + 1) == Some(&'\n') {
                    self.naprzod();
                    self.naprzod();
                    continue;
                }
                self.naprzod();
                self.naprzod();
                continue;
            }
            if c == '\n' {
                let rodzaj = if fstring { "f-string" } else { "string" };
                return Err((
                    format!(
                        "unterminated {rodzaj} literal (detected at line {})",
                        self.linia
                    ),
                    start_linia,
                ));
            }
            if c == quote {
                self.naprzod();
                return Ok(());
            }
            self.naprzod();
        }
        let rodzaj = if fstring { "f-string" } else { "string" };
        Err((
            format!(
                "unterminated {rodzaj} literal (detected at line {})",
                self.linia
            ),
            start_linia,
        ))
    }

    fn skanuj_wyrazenie_fstring(&mut self) -> Result<(), (String, usize)> {
        let start_linia = self.linia;
        let mut glebokosc = 1usize;
        while self.i < self.z.len() {
            let c = self.z[self.i];
            if c == '#' {
                let poprz = if self.i > 0 {
                    self.z.get(self.i - 1).copied()
                } else {
                    None
                };
                if poprz.is_none_or(|p| system::py_isspace(p) || p == '{') {
                    while self.i < self.z.len() && self.z[self.i] != '\n' {
                        self.naprzod();
                    }
                    continue;
                }
            }
            if c == '\\' && self.z.get(self.i + 1) == Some(&'\n') {
                self.naprzod();
                self.naprzod();
                continue;
            }
            if c == '\'' || c == '"' {
                self.skanuj_napis("", c)?;
                continue;
            }
            if let Some((dlugosc, prefiks)) = self.prefiks_napisu() {
                let qpos = self.i + dlugosc;
                if let Some(&quote) = self.z.get(qpos) {
                    if quote == '\'' || quote == '"' {
                        for _ in 0..dlugosc {
                            self.naprzod();
                        }
                        self.skanuj_napis(&prefiks, quote)?;
                        continue;
                    }
                }
            }
            if c == '{' {
                glebokosc += 1;
                self.naprzod();
                continue;
            }
            if c == '}' {
                glebokosc -= 1;
                self.naprzod();
                if glebokosc == 0 {
                    return Ok(());
                }
                continue;
            }
            self.naprzod();
        }
        Err(("f-string: expecting '}'".to_owned(), start_linia))
    }
}

fn sprawdz_skladnie_pythona(tekst: &str) -> Option<(String, usize)> {
    let mut s = SkanerPythona::nowy(tekst);
    let mut stos: Vec<(char, usize)> = Vec::new();
    while let Some(c) = s.szczyt() {
        if c == '\n' || c == ' ' || c == '\t' || c == '\r' || c == '\x0c' {
            s.naprzod();
            continue;
        }
        if c == '#' {
            while let Some(x) = s.szczyt() {
                if x == '\n' {
                    break;
                }
                s.naprzod();
            }
            continue;
        }
        if c == '\\' && s.z.get(s.i + 1) == Some(&'\n') {
            s.naprzod();
            s.naprzod();
            continue;
        }
        if c == '\'' || c == '"' {
            if let Err(e) = s.skanuj_napis("", c) {
                return Some(e);
            }
            continue;
        }
        if let Some((dlugosc, prefiks)) = s.prefiks_napisu() {
            let qpos = s.i + dlugosc;
            if let Some(&quote) = s.z.get(qpos) {
                if quote == '\'' || quote == '"' {
                    for _ in 0..dlugosc {
                        s.naprzod();
                    }
                    if let Err(e) = s.skanuj_napis(&prefiks, quote) {
                        return Some(e);
                    }
                    continue;
                }
            }
        }
        match c {
            '(' | '[' | '{' => {
                stos.push((c, s.linia));
                s.naprzod();
            }
            ')' | ']' | '}' => {
                let otw = match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                };
                if let Some((top, linia_otw)) = stos.last().copied() {
                    if top == otw {
                        stos.pop();
                    } else if linia_otw == s.linia {
                        return Some((
                            format!(
                                "closing parenthesis '{c}' does not match opening parenthesis '{top}'"
                            ),
                            s.linia,
                        ));
                    } else {
                        return Some((
                            format!(
                                "closing parenthesis '{c}' does not match opening parenthesis '{top}' on line {linia_otw}"
                            ),
                            s.linia,
                        ));
                    }
                } else {
                    return Some((format!("unmatched '{c}'"), s.linia));
                }
                s.naprzod();
            }
            _ => s.naprzod(),
        }
    }
    if let Some((top, linia_otw)) = stos.last().copied() {
        return Some((format!("'{top}' was never closed"), linia_otw));
    }
    None
}

fn check_secrets(
    repo: &Path,
    root: Option<&Path>,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let baza = root.unwrap_or(repo);
    let mut pliki = zbierz_pliki(baza, &SKIP_DIRS);
    posortuj_sciezki(&mut pliki, baza);
    for path in pliki {
        if pominiety(&path, baza) {
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else {
            continue;
        };
        if meta.len() > 2_000_000 {
            continue;
        }
        let nazwa = jarvo_rdzen::fundament::sciezka::nazwa_path(&path);
        if nazwa == ".env"
            || (sufiks_py(&path) == ".env" && !nazwa.ends_with(".example"))
        {
            r.err(format!(
                "{}: plik .env nie może być w repo",
                w_repo(&path, root, repo)
            ));
            continue;
        }
        let Ok(tekst) = czytaj_tekst(&path) else {
            continue;
        };
        for (wzor, opis) in SECRET_PATTERNS.iter() {
            if wzor.is_match(&tekst) {
                r.err(format!(
                    "{}: wygląda na {opis}",
                    w_repo(&path, root, repo)
                ));
            }
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- HQ i dokumentacja

fn nazwy_globalne_js(tekst: &str) -> Vec<String> {
    let mut nazwy: Vec<String> = RE_NAZWA_GLOBALNA_JS
        .captures_iter(tekst)
        .map(|c| c.get(1).map(|m| m.as_str()).unwrap_or("").to_owned())
        .collect();
    for c in RE_DESTRUKTURYZACJA.captures_iter(tekst) {
        let wnetrze = c.get(1).map(|m| m.as_str()).unwrap_or("");
        for cz in wnetrze.split(',') {
            let nazwa = system::py_strip(cz);
            let nazwa = nazwa.strip_prefix("...").unwrap_or(nazwa);
            let nazwa = nazwa.split(':').last().unwrap_or(nazwa);
            let nazwa = nazwa.split('=').next().unwrap_or(nazwa);
            let nazwa = system::py_strip(nazwa);
            if RE_NAZWA_JS.is_match(nazwa) {
                nazwy.push(nazwa.to_owned());
            }
        }
    }
    nazwy
}

type Formy = Option<BTreeSet<String>>;

struct Slownik {
    pl: Vec<(String, Formy)>,
    en: Vec<(String, Formy)>,
}

fn wpisy_i18n(blok: &str) -> Vec<(String, Formy)> {
    let mut wynik: Vec<(String, Formy)> = Vec::new();
    for c in RE_WPIS_I18N.captures_iter(blok) {
        let k = c.get(1).map(|m| m.as_str()).unwrap_or("").to_owned();
        let v = c.get(2).map(|m| m.as_str()).unwrap_or("");
        let formy = if v.starts_with('{') {
            let mut set: BTreeSet<String> = BTreeSet::new();
            for f in RE_FORMY_I18N.captures_iter(v) {
                set.insert(f.get(1).map(|m| m.as_str()).unwrap_or("").to_owned());
            }
            Some(set)
        } else {
            None
        };
        if let Some((_, stara)) = wynik.iter_mut().find(|(kk, _)| kk == &k) {
            *stara = formy;
        } else {
            wynik.push((k, formy));
        }
    }
    wynik
}

fn slownik_i18n(tekst: &str) -> Result<Slownik, ()> {
    let pl_start = tekst.find("\n  pl: {").ok_or(())?;
    let po_pl = &tekst[pl_start + "\n  pl: {".len()..];
    let pl_koniec = po_pl.find("\n  en: {").ok_or(())?;
    let mut pl = po_pl[..pl_koniec].to_owned();
    let en_start = tekst.find("\n  en: {").ok_or(())?;
    let po_en = &tekst[en_start + "\n  en: {".len()..];
    let en_koniec = po_en.find("\n};").ok_or(())?;
    let mut en = po_en[..en_koniec].to_owned();
    for c in RE_OBJECT_ASSIGN.captures_iter(tekst) {
        let jezyk = c.get(1).map(|m| m.as_str()).unwrap_or("");
        let blok = c.get(2).map(|m| m.as_str()).unwrap_or("");
        if jezyk == "pl" {
            pl.push_str(blok);
        } else {
            en.push_str(blok);
        }
    }
    Ok(Slownik {
        pl: wpisy_i18n(&pl),
        en: wpisy_i18n(&en),
    })
}

fn check_hq_pakiet(repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    let src = zlacz_wiele(repo, &["hq", "web", "src"]);
    let mut pliki_js = zbierz_direct(&src, &|n| n.ends_with(".js"));
    posortuj_sciezki(&mut pliki_js, repo);
    let mut gdzie: HashMap<String, String> = HashMap::new();
    for f in &pliki_js {
        let tekst = czytaj_tekst(f)?;
        let nazwa_pliku = jarvo_rdzen::fundament::sciezka::nazwa_path(f);
        for nazwa in nazwy_globalne_js(&tekst) {
            if let Some(inny) = gdzie.get(&nazwa) {
                r.err(format!(
                    "hq/web/src/{nazwa_pliku}: nazwa {} jest już w {inny} (pakiet to jeden zakres)",
                    system::repr_napisu(&nazwa)
                ));
            } else {
                gdzie.insert(nazwa, nazwa_pliku.clone());
            }
        }
        for m in RE_STYL_TEKSTEM.find_iter(&tekst) {
            let nr = tekst[..m.start()].matches('\n').count() + 1;
            r.err(format!(
                "hq/web/src/{nazwa_pliku}:{nr}: `style` jako tekst; w htm tylko obiekt: style=${{ background: kolor }}"
            ));
        }
    }
    let i18n = zlacz(&src, "04-i18n.js");
    if !i18n.exists() {
        return Ok(());
    }
    let mut czesci: Vec<String> = vec![czytaj_tekst(&i18n)?];
    for f in &pliki_js {
        let nazwa_pliku = jarvo_rdzen::fundament::sciezka::nazwa_path(f);
        if nazwa_pliku == "04-i18n.js" {
            continue;
        }
        let tekst = czytaj_tekst(f)?;
        if RE_OBJECT_ASSIGN_TEST.is_match(&tekst) {
            czesci.push(tekst);
        }
    }
    let tekst = czesci.join("\n");
    let sl = match slownik_i18n(&tekst) {
        Ok(sl) => sl,
        Err(()) => {
            r.err("hq/web/src/04-i18n.js: brak bloków pl / en w SLOWNIK");
            return Ok(());
        }
    };
    let pl_klucze: BTreeSet<String> = sl.pl.iter().map(|(k, _)| k.as_str().to_owned()).collect();
    let en_klucze: BTreeSet<String> = sl.en.iter().map(|(k, _)| k.as_str().to_owned()).collect();
    for k in pl_klucze.difference(&en_klucze) {
        r.err(format!(
            "hq/web/src/04-i18n.js: klucz {} jest w pl, brak w en",
            system::repr_napisu(k.as_str())
        ));
    }
    for k in en_klucze.difference(&pl_klucze) {
        r.err(format!(
            "hq/web/src/04-i18n.js: klucz {} jest w en, brak w pl",
            system::repr_napisu(k.as_str())
        ));
    }
    for (jezyk, wpisy, inne) in [
        ("pl", &sl.pl, &sl.en),
        ("en", &sl.en, &sl.pl),
    ] {
        let wymagane: &[&str] = if jezyk == "pl" {
            &["few", "many", "one", "other"]
        } else {
            &["one", "other"]
        };
        for (k, formy) in wpisy {
            let inny = inne
                .iter()
                .find(|(kk, _)| kk == k)
                .map(|(_, f)| f.clone())
                .unwrap_or_else(|| formy.clone());
            if formy.is_none() != inny.is_none() {
                r.err(format!(
                    "hq/web/src/04-i18n.js: {} ma liczbę mnogą tylko w jednym języku",
                    system::repr_napisu(k.as_str())
                ));
            } else if let Some(formy) = formy {
                let brak: Vec<&str> = wymagane
                    .iter()
                    .filter(|x| !formy.contains(**x))
                    .copied()
                    .collect();
                if !brak.is_empty() {
                    r.err(format!(
                        "hq/web/src/04-i18n.js: {jezyk} {} bez form {}",
                        system::repr_napisu(k.as_str()),
                        repr_lista_str(brak.iter().copied())
                    ));
                }
            }
        }
    }
    let ustawienia = zlacz(&src, "62-ustawienia.js");
    if ustawienia.exists() {
        let kod = czytaj_tekst(&ustawienia)?;
        let blok = kod
            .split_once("const SEKCJE_USTAWIEN = [")
            .map(|(_, reszta)| reszta)
            .unwrap_or(kod.as_str());
        let blok = blok.split_once("];").map(|(a, _)| a).unwrap_or(blok);
        let sekcje: Vec<String> = RE_SEKCJE_ID
            .captures_iter(blok)
            .map(|c| c.get(1).map(|m| m.as_str()).unwrap_or("").to_owned())
            .collect();
        for brak in USTAWIENIA_MINIMUM {
            if !sekcje.iter().any(|s| s.as_str() == brak) {
                r.err(format!(
                    "hq/web/src/62-ustawienia.js: brak sekcji {} w SEKCJE_USTAWIEN (spec §15.1: nic bez wejścia)",
                    system::repr_napisu(brak)
                ));
            }
        }
        for sid in &sekcje {
            for k in [format!("ust.{sid}"), format!("ust.{sid}_opis")] {
                if !sl.pl.iter().any(|(kk, _)| kk == &k) {
                    r.err(format!(
                        "hq/web/src/04-i18n.js: brak klucza {} (sekcja Ustawień)",
                        system::repr_napisu(&k)
                    ));
                }
            }
        }
        let osadzone = kod
            .split_once("const OSADZONE = {")
            .map(|(_, reszta)| reszta)
            .unwrap_or(kod.as_str());
        let osadzone = osadzone.split_once('}').map(|(a, _)| a).unwrap_or(osadzone);
        for pod in ["klucze", "modele"] {
            if !osadzone.contains(&format!("{pod}:")) {
                r.err(format!(
                    "hq/web/src/62-ustawienia.js: OSADZONE bez {} (Model › Klucze i Modele)",
                    system::repr_napisu(pod)
                ));
            }
        }
    }
    for (rel, zdanie) in TRYB_BEZPOSREDNI {
        let plik = zlacz(repo, Path::new(rel));
        let tekst = if plik.exists() {
            let t = czytaj_tekst(&plik)?;
            t.split(system::py_isspace)
                .filter(|x| !x.is_empty())
                .collect::<Vec<_>>()
                .join(" ")
        } else {
            String::new()
        };
        if !tekst.contains(zdanie) {
            r.err(format!(
                "{rel}: brak zasady trybu „bezpośrednio” ({}; docs/HQ.md §2f)",
                system::repr_napisu(zdanie)
            ));
        }
    }
    Ok(())
}

fn wczytaj_json_py(p: &Path) -> Result<Value, String> {
    let tekst = czytaj_tekst(p).map_err(|b| b.to_string())?;
    parsuj_json(&tekst).map_err(|b| b.to_string())
}

fn check_hq(repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    let hq = zlacz(repo, "hq");
    if !hq.exists() {
        return Ok(());
    }
    for rel in [
        "plugin/manifest.json",
        "plugin/plugin_api.py",
        "plugin/hq_core.py",
        "plugin/ochrona.py",
        "web/style.css",
        "plugin/rozmowy.py",
        "plugin/czytnik.py",
        "plugin/wzmianki.py",
        "plugin/kontekst.py",
        "plugin/agenci.py",
        "plugin/brama.py",
        "plugin/strumien.py",
        "plugin/przebiegi.py",
        "plugin/scalanie.py",
        "plugin/budzenia.py",
        "plugin/prace.py",
        "plugin/obserwator.py",
        "plugin/silnik.py",
        "plugin/trasy_rozmow.py",
        "plugin/aplikacja.py",
        "plugin/podpowiedzi.py",
        "plugin/glos.py",
        "plugin/trasy_aplikacji.py",
        "web/src/12-wzmianki.js",
        "web/src/38-start.js",
        "web/src/62-ustawienia.js",
        "web/vendor/htm.umd.js",
        "web/vendor/LICENSE-htm",
    ] {
        if !zlacz(&hq, rel).exists() {
            r.err(format!("hq: brak {rel}"));
        }
    }
    let hqbuild_path = zlacz_wiele(repo, &["scripts", "hqbuild.py"]);
    match przenosne::czytaj(&hqbuild_path, 10) {
        Err(e) => {
            r.err(format!(
                "scripts/hqbuild.py: nie wczytuje się ({})",
                nazwa_wyjatku_rdzenia(&e)
            ));
        }
        Ok(_) => {
            let mut py = zbierz_direct(&zlacz(&hq, "plugin"), &|n| n.ends_with(".py"));
            posortuj_sciezki(&mut py, repo);
            for p in py {
                let nazwa = jarvo_rdzen::fundament::sciezka::nazwa_path(&p);
                if !jarvo_build::hqbuild::PLUGIN_FILES.contains(&nazwa.as_str()) {
                    r.err(format!(
                        "hq/plugin/{nazwa}: brak w scripts/hqbuild.py PLUGIN_FILES (nie trafi do wtyczki)"
                    ));
                }
            }
        }
    }
    match wczytaj_json_py(&zlacz_wiele(&hq, &["plugin", "manifest.json"])) {
        Err(msg) => r.err(format!("hq/manifest.json: {msg}")),
        Ok(manifest) => {
            let mm = manifest
                .as_object()
                .ok_or_else(|| attr_error(&manifest, "get"))?;
            for key in ["name", "label", "entry", "tab"] {
                if !mm.get(key).is_some_and(prawdziwa) {
                    r.err(format!("hq/manifest.json: brak pola {key}"));
                }
            }
            let tab = mapa_or_pusty(mm.get("tab"))?;
            if tab.get("path").and_then(Value::as_str) != Some("/jarvo")
                || mm.get("label").and_then(Value::as_str) != Some("Jarvo")
            {
                r.err("hq/manifest.json: zakładka ma mieć path /jarvo i label Jarvo (docs/HQ.md „Powłoka”)");
            }
            if mm.contains_key("css") {
                r.err("hq/manifest.json: bez klucza css (styl wczytuje loader dopiero na /jarvo)");
            }
        }
    }
    match wczytaj_json_py(&zlacz_wiele(repo, &["branding", "powloka.json"])) {
        Err(msg) => r.err(format!("branding/powloka.json: {msg}")),
        Ok(powloka) => {
            let pm = powloka
                .as_object()
                .ok_or_else(|| attr_error(&powloka, "get"))?;
            for (grupa, klucze) in [
                (
                    "js",
                    &["nazwa", "wzor", "zamiana", "ile", "gotowe"][..],
                ),
                ("css", &["nazwa", "selektor", "dowod", "ile"][..]),
            ] {
                let wpisy = match pm.get(grupa) {
                    Some(v) if prawdziwa(v) => iterowalne(v)?,
                    _ => Vec::new(),
                };
                for wpis in wpisy {
                    let wm = wpis.as_object().ok_or_else(|| attr_error(&wpis, "get"))?;
                    let brak: Vec<&str> = klucze
                        .iter()
                        .filter(|k| !wm.contains_key(**k))
                        .copied()
                        .collect();
                    let ile_ok = wm.get("ile").and_then(py_is_int).is_some_and(|n| n >= 1);
                    if !brak.is_empty() || !ile_ok {
                        let opis = if brak.is_empty() {
                            "ile ≥ 1".to_owned()
                        } else {
                            repr_lista_str(brak.iter().copied())
                        };
                        let nazwa = match wm.get("nazwa") {
                            None => "?".to_owned(),
                            Some(v) => tekst_pythona(v),
                        };
                        r.err(format!(
                            "branding/powloka.json: {grupa} {nazwa}: brak {opis}"
                        ));
                    }
                }
            }
            if !zlacz_wiele(repo, &["branding", "powloka.js"]).exists() {
                r.err("branding: brak powloka.js (skrypt powłoki w index.html)");
            }
        }
    }
    let kontekst = zlacz_wiele(&hq, &["plugin", "kontekst.py"]);
    let kontekst_py = if kontekst.exists() {
        czytaj_tekst(&kontekst)?
    } else {
        String::new()
    };
    for znacznik in SOUL_KONTEKST {
        let zamien = znacznik.replace("<kod>]", "{kod_bloku}");
        if !kontekst_py.contains(&zamien) {
            r.err(format!(
                "hq/plugin/kontekst.py: nie składa znacznika {} z zasady SOUL (popraw oba miejsca)",
                system::repr_napisu(znacznik)
            ));
        }
    }
    let mut src = zbierz_direct(&zlacz_wiele(&hq, &["web", "src"]), &|n| n.ends_with(".js"));
    posortuj_sciezki(&mut src, repo);
    if src.is_empty() {
        r.err("hq/web/src: brak plików źródłowych");
    }
    check_hq_pakiet(repo, r)?;
    Ok(())
}

fn check_bez_base(repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    let mut pliki: Vec<PathBuf> = vec![
        zlacz(repo, "install.sh"),
        zlacz(repo, "install.ps1"),
        zlacz_wiele(repo, &["bin", "jarvo"]),
        zlacz(repo, "README.md"),
    ];
    let docs_dir = zlacz(repo, "docs");
    let mut docs_md = zbierz_direct(&docs_dir, &|n| n.ends_with(".md"));
    posortuj_sciezki(&mut docs_md, repo);
    pliki.extend(docs_md);
    let validate_path = resolve(&zlacz_wiele(repo, &["scripts", "validate.py"]));
    for katalog in BEZ_BASE_KATALOGI {
        let katalog_p = zlacz(repo, katalog);
        if !katalog_p.is_dir() {
            continue;
        }
        let mut kandydaci: Vec<PathBuf> = zbierz_pliki(&katalog_p, &BEZ_BASE_WYLACZONE)
            .into_iter()
            .filter(|p| {
                let suf = sufiks_py(p);
                BEZ_BASE_ROZSZERZENIA.contains(&suf.as_str())
                    && {
                        let nazwa_pliku = jarvo_rdzen::fundament::sciezka::nazwa_path(p);
                        !BEZ_BASE_POMIN.contains(&nazwa_pliku.as_str())
                    }
                    && p != &validate_path
                    && !p.components().any(|c| {
                        let n = c.as_os_str().to_string_lossy();
                        let n: &str = n.as_ref();
                        BEZ_BASE_WYLACZONE.contains(&n)
                    })
            })
            .collect();
        posortuj_sciezki(&mut kandydaci, repo);
        pliki.extend(kandydaci);
    }
    for p in pliki {
        let Ok(tekst) = czytaj_tekst(&p) else {
            continue;
        };
        for (idx, _) in tekst.match_indices("/base") {
            let nastepny = tekst[idx + "/base".len()..].chars().next();
            let blokuje = nastepny.is_some_and(|c| c == '.' || c == '-' || czy_word_py(c));
            if blokuje {
                continue;
            }
            let nr = tekst[..idx].matches('\n').count() + 1;
            r.err(format!(
                "{}:{nr}: stary adres zakładki zamiast /jarvo (docs/HQ.md „Powłoka”)",
                w_repo(&p, None, repo)
            ));
        }
    }
    Ok(())
}

fn md_slug(heading: &str) -> String {
    let tekst = system::py_strip(heading).to_lowercase();
    let tekst = RE_SLUG_REMOVE.replace_all(&tekst, "");
    tekst.replace(' ', "-")
}

fn md_without_code(text: &str) -> String {
    RE_MD_FENCE.replace_all(text, "").into_owned()
}

fn md_tables(text: &str) -> Vec<Vec<Vec<String>>> {
    let mut wynik = Vec::new();
    let mut rows: Vec<Vec<String>> = Vec::new();
    let mut wszystkie: Vec<&str> = linie(text);
    wszystkie.push("");
    for line in wszystkie {
        if line.starts_with('|') {
            let obcieta = system::py_strip(line).trim_matches('|');
            rows.push(
                obcieta
                    .split('|')
                    .map(|c| system::py_strip(c).to_owned())
                    .collect(),
            );
        } else if !rows.is_empty() {
            wynik.push(std::mem::take(&mut rows));
        }
    }
    wynik
}

fn zawiera_uchwyt(komorka: &str, uchwyt: &str) -> bool {
    let szukany = format!("@{uchwyt}");
    for (idx, _) in komorka.match_indices(&szukany) {
        let nastepny = komorka[idx + szukany.len()..].chars().next();
        let blokuje = nastepny.is_some_and(|c| {
            c.is_ascii_lowercase()
                || c.is_ascii_digit()
                || c == '_'
                || c == '-'
        });
        if !blokuje {
            return true;
        }
    }
    false
}

fn check_docs(
    fleet: &fleet::Fleet,
    repo: &Path,
    r: &mut Raport,
) -> Result<(), BladSkryptu> {
    let mut docs = zbierz_pliki_wg(repo, &SKIP_DIRS, &|n| n.ends_with(".md"));
    docs.retain(|p| {
        let rel = p.strip_prefix(repo).unwrap_or(p.as_path());
        !rel.components().any(|c| {
            let n = c.as_os_str().to_string_lossy();
            let n: &str = n.as_ref();
            SKIP_DIRS.contains(&n)
        })
    });
    posortuj_sciezki(&mut docs, repo);
    let mut anchors: HashMap<PathBuf, HashSet<String>> = HashMap::new();
    for doc in &docs {
        let tekst = md_without_code(&czytaj_tekst(doc)?);
        for caps in RE_MD_LINK.captures_iter(&tekst) {
            let url = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            if RE_SCHEME.is_match(url) {
                continue;
            }
            let (sciezka, anchor) = match url.split_once('#') {
                Some((a, b)) => (a, b),
                None => (url, ""),
            };
            let target = if sciezka.is_empty() {
                doc.to_path_buf()
            } else {
                let baza = doc.parent().unwrap_or(Path::new(""));
                resolve(&zlacz(baza, Path::new(sciezka)))
            };
            let rel = w_repo(doc, None, repo);
            if !target.exists() {
                r.err(format!("{rel}: link do nieistniejącego {url}"));
            } else if !anchor.is_empty() && sufiks_py(&target) == ".md" {
                if !anchors.contains_key(&target) {
                    let body = md_without_code(&czytaj_tekst(&target)?);
                    let set: HashSet<String> = RE_MD_HEADING
                        .captures_iter(&body)
                        .map(|c| md_slug(c.get(1).map(|m| m.as_str()).unwrap_or("")))
                        .collect();
                    anchors.insert(target.clone(), set);
                }
                if !anchors
                    .get(&target)
                    .is_some_and(|s| s.contains(anchor))
                {
                    let gdzie = if sciezka.is_empty() {
                        jarvo_rdzen::fundament::sciezka::nazwa_path(doc)
                    } else {
                        sciezka.to_owned()
                    };
                    r.err(format!(
                        "{rel}: kotwica #{anchor} nie istnieje w {gdzie}"
                    ));
                }
            }
        }
    }
    for rel in DOCS_WITH_FLEET {
        let path = zlacz(repo, rel);
        if !path.exists() {
            continue;
        }
        let text = czytaj_tekst(&path)?;
        for a in fleet.aktywni() {
            if !text.contains(&format!("`{}`", a.name)) {
                r.err(format!(
                    "{rel}: brak agenta `{}` (dokument opisuje całą flotę)",
                    a.name
                ));
            }
        }
    }
    let mut counts: HashMap<String, (usize, usize)> = HashMap::new();
    for a in fleet.aktywni() {
        let scen = if a.evals_file().exists() {
            fleet::load_yaml(&a.evals_file())?
        } else {
            Value::Object(Map::new())
        };
        let scen_map = mapa_or_pusty(Some(&scen))?;
        let evals = match scen_map.get("scenarios") {
            Some(v) if prawdziwa(v) => len_py(v),
            _ => 0,
        };
        let skille = policz_skill_md(&zlacz(&a.dir(), "skills"));
        counts.insert(a.name.clone(), (skille, evals));
    }
    let uchwyty: HashMap<String, String> = fleet
        .aktywni()
        .into_iter()
        .map(|a| (a.name, a.handle))
        .collect();
    for doc in &docs {
        for table in md_tables(&md_without_code(&czytaj_tekst(doc)?)) {
            if table.is_empty() {
                continue;
            }
            let kol_uchwytu = table[0]
                .iter()
                .position(|h| h.to_lowercase() == "uchwyt");
            if let Some(kol) = kol_uchwytu {
                for row in table.iter().skip(2) {
                    let agent = RE_TABLE_AGENT
                        .captures(&row[0])
                        .and_then(|c| c.get(1).map(|m| m.as_str().to_owned()));
                    if let Some(agent) = agent {
                        if let Some(handle) = uchwyty.get(&agent) {
                            if kol < row.len() && !zawiera_uchwyt(&row[kol], handle) {
                                r.err(format!(
                                    "{}: {agent} ma uchwyt @{handle}, a tabela podaje {}",
                                    w_repo(doc, None, repo),
                                    system::repr_napisu(&row[kol])
                                ));
                            }
                        }
                    }
                }
            }
            let mut cols: Vec<(usize, &str)> = Vec::new();
            for (i, h) in table[0].iter().enumerate() {
                let maly = h.to_lowercase();
                let rodzaj = match maly.as_str() {
                    "skille" | "workflowy własne" => Some("skille"),
                    "evals" => Some("evals"),
                    _ => None,
                };
                if let Some(rodzaj) = rodzaj {
                    cols.push((i, rodzaj));
                }
            }
            if cols.is_empty() {
                continue;
            }
            for row in table.iter().skip(2) {
                let agent = RE_TABLE_AGENT
                    .captures(&row[0])
                    .and_then(|c| c.get(1).map(|m| m.as_str().to_owned()));
                let Some(agent) = agent else {
                    continue;
                };
                let Some((skille, evals)) = counts.get(&agent) else {
                    continue;
                };
                for (i, rodzaj) in &cols {
                    let num = if *i < row.len() {
                        RE_DIGITS.find(&row[*i])
                    } else {
                        None
                    };
                    let Some(num) = num else {
                        continue;
                    };
                    let wartosc = parsuj_liczbe::<i64>(num.as_str()).unwrap_or(0);
                    let real = if *rodzaj == "skille" {
                        *skille as i64
                    } else {
                        *evals as i64
                    };
                    if wartosc != real {
                        r.err(format!(
                            "{}: {agent} ma {real} ({rodzaj}), a tabela podaje {}",
                            w_repo(doc, None, repo),
                            num.as_str()
                        ));
                    }
                }
            }
        }
    }
    Ok(())
}

fn len_py(v: &Value) -> usize {
    match v {
        Value::Array(a) => a.len(),
        Value::Object(m) => m.len(),
        Value::String(s) => s.chars().count(),
        _ => 0,
    }
}

fn policz_skill_md(dir: &Path) -> usize {
    let Ok(czytnik) = fs::read_dir(dir) else {
        return 0;
    };
    let mut ile = 0usize;
    for wpis in czytnik.flatten() {
        let p = wpis.path();
        let Ok(meta_link) = fs::symlink_metadata(&p) else {
            continue;
        };
        let nazwa = wpis.file_name();
        let nazwa = nazwa.to_string_lossy();
        if nazwa == "SKILL.md" {
            ile += 1;
        }
        if meta_link.file_type().is_symlink() {
            continue;
        }
        if meta_link.is_dir() {
            ile += policz_skill_md(&p);
        }
    }
    ile
}

fn check_routing(fleet: &fleet::Fleet, r: &mut Raport) -> Result<(), BladSkryptu> {
    let aktywni = fleet.aktywni();
    for a in &aktywni {
        if a.kind == "specialist"
            && (a.oddaj_gdy.is_empty() || a.oddaj_gdy.starts_with("TODO"))
        {
            r.err(format!(
                "{}: brak `oddaj_gdy` w fleet.yaml (kiedy Jarvo ma oddać mu zadanie; tabela jest generowana)",
                a.name
            ));
        }
    }
    for a in &aktywni {
        if a.kind != "generalist" {
            continue;
        }
        let skills_dir = zlacz(&a.dir(), "skills");
        let mut znaleziono = false;
        for p in zbierz_pliki_wg(&skills_dir, &[], &|n| n.ends_with(".md")) {
            let t = czytaj_tekst(&p)?;
            if t.contains(fleet::ODDAJ_MARKER) {
                znaleziono = true;
                break;
            }
        }
        if !znaleziono {
            r.err(format!(
                "{}: żaden skill nie ma znacznika {} (tabela „komu oddać” musi być generowana z fleet.yaml, nie pisana ręcznie)",
                a.name,
                fleet::ODDAJ_MARKER
            ));
        }
    }
    let orch = aktywni.iter().find(|a| a.name == fleet.orchestrator());
    if let Some(orch) = orch {
        let wzorce = zlacz(&orch.dir(), Path::new(PATTERNS_FILE));
        if wzorce.is_file() {
            let mut tekst = czytaj_tekst(&wzorce)?;
            tekst.push_str(&fleet::wzorce_nakladki(fleet.nakladka.as_deref())?);
            for a in &aktywni {
                if a.kind == "specialist" && !tekst.contains(&format!("`{}`", a.name)) {
                    let gdzie = if a.root.is_some() {
                        "nakładka: wzorce.md"
                    } else {
                        PATTERNS_FILE
                    };
                    r.err(format!(
                        "{}: nie występuje w żadnym wzorcu misji Jarva ({gdzie})",
                        a.name
                    ));
                }
            }
        }
    }
    Ok(())
}

fn check_nakladka(fleet: &fleet::Fleet, r: &mut Raport) -> Result<(), BladSkryptu> {
    let n = fleet.nakladka.as_ref().unwrap();
    let swoi: Vec<&fleet::Agent> = fleet.agents.iter().filter(|a| a.root.is_some()).collect();
    if swoi.is_empty() {
        r.warn(format!("nakładka {}: fleet.yaml bez agentów", tekst_sciezki(n)));
    }
    for a in &swoi {
        if a.kind != "specialist" {
            r.err(format!(
                "{}: agent nakładki to specjalista (orkiestrator i generalista są w publicznym repo), nie {}",
                a.name, a.kind
            ));
        }
    }
    let plik = zlacz_wiele(n, &["security", "redteam", "testy.yaml"]);
    let testy = if plik.is_file() {
        fleet::load_yaml(&plik)?
    } else {
        Value::Array(Vec::new())
    };
    let testy: Vec<Value> = match testy {
        Value::Array(lista) => lista,
        _ => {
            r.err(format!(
                "nakładka: {NAKLADKA_REDTEAM} musi być listą testów promptfoo (jak `tests:` w security/redteam/promptfooconfig.yaml)"
            ));
            Vec::new()
        }
    };
    let znani: HashSet<String> = fleet.agents.iter().map(|a| a.name.clone()).collect();
    let mut atakowani: HashSet<String> = HashSet::new();
    for (i, t) in testy.iter().enumerate() {
        let numer = i + 1;
        let zmienne: Map<String, Value> = if let Some(tm) = t.as_object() {
            mapa_or_pusty(tm.get("vars"))?
        } else {
            Map::new()
        };
        let profil = match zmienne.get("profil") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let atak = match zmienne.get("atak") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let ma_desc = t
            .as_object()
            .and_then(|m| m.get("description"))
            .is_some_and(prawdziwa);
        if !(ma_desc && !profil.is_empty() && !atak.is_empty()) {
            r.err(format!(
                "nakładka: {NAKLADKA_REDTEAM} test #{numer}: potrzebne description, vars.profil i vars.atak"
            ));
        } else if !znani.contains(&profil) {
            r.err(format!(
                "nakładka: {NAKLADKA_REDTEAM} test #{numer}: profil {} nie jest agentem floty",
                system::repr_napisu(&profil)
            ));
        }
        atakowani.insert(profil);
    }
    for a in &swoi {
        if a.status == "active" && !atakowani.contains(&a.name) {
            r.err(format!(
                "{}: brak ataku red teamu w nakładce ({NAKLADKA_REDTEAM}, scripts/redteam.sh)",
                a.name
            ));
        }
    }
    Ok(())
}

fn check_changelog_zwiezly(repo: &Path, r: &mut Raport) -> Result<(), BladSkryptu> {
    let profiles = zlacz(repo, "profiles");
    let mut pliki: Vec<PathBuf> = Vec::new();
    if let Ok(czytnik) = fs::read_dir(&profiles) {
        for wpis in czytnik.flatten() {
            let p = wpis.path().join("CHANGELOG.md");
            if p.exists() {
                pliki.push(p);
            }
        }
    }
    posortuj_sciezki(&mut pliki, repo);
    for plik in pliki {
        let tekst = czytaj_tekst(&plik)?;
        let tresc = sekcja_niewydane(&tekst);
        let dlugie: Vec<&str> = tresc
            .map(|t| {
                linie(t)
                    .into_iter()
                    .filter(|l| l.starts_with("- ") && l.chars().count() > CHANGELOG_MAKS)
                    .collect::<Vec<&str>>()
            })
            .unwrap_or_default();
        let nazwa = plik
            .parent()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        let limit = CHANGELOG_DLUGIE
            .iter()
            .find(|(n, _)| *n == nazwa.as_str())
            .map(|(_, l)| *l)
            .unwrap_or(0);
        if dlugie.len() > limit {
            let pierwsze: String = dlugie[0].chars().take(60).collect();
            r.err(format!(
                "{}: wpis „Niewydane” dłuższy niż {CHANGELOG_MAKS} znaków: mała poprawka = jedno zdanie („{pierwsze}…”)",
                w_repo(&plik, None, repo)
            ));
        }
    }
    Ok(())
}

fn sekcja_niewydane(tekst: &str) -> Option<&str> {
    let mut szukaj = 0usize;
    let naglowek = "## Niewydane\n";
    while let Some(pos) = tekst[szukaj..].find(naglowek) {
        let abs = szukaj + pos;
        if abs == 0 || tekst.as_bytes()[abs - 1] == b'\n' {
            let po = abs + naglowek.len();
            let mut koniec = tekst.len();
            let mut szukaj_naglowka = 0usize;
            while let Some(p) = tekst[po + szukaj_naglowka..].find("## ") {
                let abs_naglowka = po + szukaj_naglowka + p;
                if abs_naglowka == po || tekst.as_bytes()[abs_naglowka - 1] == b'\n' {
                    koniec = abs_naglowka;
                    break;
                }
                szukaj_naglowka = abs_naglowka - po + 1;
            }
            return Some(&tekst[po..koniec]);
        }
        szukaj = abs + 1;
    }
    None
}

fn check_wolania(r: &mut Raport) -> Result<(), BladSkryptu> {
    let exe = std::env::current_exe().map_err(|e| BladSkryptu::z_rdzenia(Blad::bez_sciezki(e)))?;
    let wyjscie = Command::new(&exe)
        .arg("skrypt")
        .arg("wolania")
        .output()
        .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &exe)))?;
    let stdout = String::from_utf8_lossy(&wyjscie.stdout);
    for linia in stdout.lines() {
        if let Some(blad) = linia.strip_prefix("  ✗ ") {
            r.err(format!("wołanie: {blad}"));
        }
    }
    Ok(())
}

// ---------------------------------------------------------------- wejście

fn uruchom_walidacje(nakladka: Option<&Path>) -> Result<Raport, BladSkryptu> {
    let repo = korzen_repo();
    let env = env_procesu();
    let mut raport = Raport::default();
    let mut log = |linia: &str| -> Result<(), Blad> {
        wypisz_stderr(&format!("{linia}\n"));
        Ok(())
    };
    let fleet = match fleet::load_fleet(&repo, &env, Some(nakladka), None, &mut log) {
        Ok(fleet) => fleet,
        Err(BladBudowy::SystemExit(komunikat)) => {
            raport.err(komunikat);
            return Ok(raport);
        }
        Err(BladBudowy::Rdzen(blad)) => return Err(BladSkryptu::z_rdzenia(blad)),
    };
    let lock = match fleet::load_lock(&repo, &env, Some(nakladka)) {
        Ok(lock) => lock,
        Err(BladBudowy::SystemExit(komunikat)) => {
            raport.err(komunikat);
            return Ok(raport);
        }
        Err(BladBudowy::Rdzen(blad)) => return Err(BladSkryptu::z_rdzenia(blad)),
    };
    let publiczna = fleet::Fleet {
        app: fleet.app.clone(),
        raw: fleet.raw.clone(),
        agents: fleet
            .agents
            .iter()
            .filter(|a| a.root.is_none())
            .cloned()
            .collect(),
        nakladka: None,
        wlasciciel: fleet.wlasciciel.clone(),
        dostepni: fleet.dostepni.clone(),
    };
    let shared = pole(&fleet.raw, "shared")
        .ok_or_else(|| BladSkryptu::wyjatek("KeyError", "'shared'"))?;
    let protocol_rel = pole(shared, "protocol")
        .and_then(Value::as_str)
        .ok_or_else(|| BladSkryptu::wyjatek("KeyError", "'protocol'"))?
        .to_owned();
    let protocol = czytaj_tekst(&zlacz(&repo, Path::new(&protocol_rel)))?;
    check_fleet(&fleet, &repo, &mut raport)?;
    if fleet.nakladka.is_some() {
        check_nakladka(&fleet, &mut raport)?;
    }
    check_routing(&fleet, &mut raport)?;
    let mut own: HashMap<String, HashSet<String>> = HashMap::new();
    let tokeny = fleet::tokeny_wlasciciela(&fleet);
    let znane_tokeny: BTreeSet<String> = tokeny.into_iter().map(|(k, _)| k).collect();
    check_tokeny_wlasciciela(
        "shared",
        &zlacz(&repo, "shared"),
        &znane_tokeny,
        &mut raport,
    )?;
    for a in fleet.aktywni() {
        let names = check_profile(&repo, &fleet, &a, &protocol, &mut raport)?;
        own.insert(a.name.clone(), names);
        check_tokeny_wlasciciela(&a.name, &a.dir(), &znane_tokeny, &mut raport)?;
    }
    check_lock(&fleet, &own, &repo, &env, &mut raport)?;
    check_skan_wyjatki(&repo, &env, &mut raport)?;
    check_zrodla(&repo, &env, &mut raport)?;
    for a in fleet.aktywni() {
        let vendored: HashSet<String> = fleet::skille_z_locka(&lock, &a.name)
            .into_iter()
            .collect();
        let mut extra: HashSet<String> = HashSet::new();
        if a.name == fleet.orchestrator() {
            extra.insert("roster".to_owned());
        }
        let mut own_skills = own.get(&a.name).cloned().unwrap_or_default();
        own_skills.extend(extra.iter().cloned());
        check_cron(&a, &own_skills, &vendored, &mut raport)?;
        let mut znane = own_skills;
        znane.extend(vendored);
        check_related(&a, &znane, &mut raport)?;
    }
    check_evals(&fleet, &mut raport)?;
    check_calibration(&repo, &mut raport)?;
    check_hq(&repo, &mut raport)?;
    check_bez_base(&repo, &mut raport)?;
    check_changelog_zwiezly(&repo, &mut raport)?;
    check_docs(&publiczna, &repo, &mut raport)?;
    check_scripts(&repo, None, &mut raport)?;
    check_wolania(&mut raport)?;
    check_secrets(&repo, None, &mut raport)?;
    if let Some(n) = &fleet.nakladka {
        check_scripts(&repo, Some(n.as_path()), &mut raport)?;
        check_secrets(&repo, Some(n.as_path()), &mut raport)?;
    }
    Ok(raport)
}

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

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "validate.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                {
                    "flagi": ["--nakladka"],
                    "dest": "nakladka",
                    "nargs": null,
                    "metavar": "KATALOG",
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": "sprawdź też agentów nakładki prywatnej z tego katalogu (docs/FLEET.md „Agenci biznesowi”)",
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }
            ]
        }]
    })
}

/// Uruchamia `validate.py` z argumentami `argv` (bez nazwy programu); `prog` to `validate.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => return wypisz_blad_skryptu(BladSkryptu::z_rdzenia(blad)),
    };
    let nakladka: Option<PathBuf> = match pola.get("nakladka") {
        Some(Value::String(raw)) => Some(system::pathlib(OsStr::new(raw.as_str()))),
        _ => None,
    };
    if let Some(p) = &nakladka {
        if !p.is_dir() {
            wypisz_stdout(&format!(
                "  ✗ --nakladka {}: nie ma takiego katalogu\n",
                tekst_sciezki(p)
            ));
            return 1;
        }
    }
    match uruchom_walidacje(nakladka.as_deref()) {
        Ok(raport) => {
            for w in &raport.ostrzezenia {
                wypisz_stdout(&format!("  ⚠ {w}\n"));
            }
            for e in &raport.bledy {
                wypisz_stdout(&format!("  ✗ {e}\n"));
            }
            let zakres = match &nakladka {
                Some(p) => format!(" (z nakładką {})", tekst_sciezki(p)),
                None => String::new(),
            };
            wypisz_stdout(&format!(
                "Walidacja{zakres}: {} błędów, {} ostrzeżeń\n",
                raport.bledy.len(),
                raport.ostrzezenia.len()
            ));
            if raport.bledy.is_empty() { 0 } else { 1 }
        }
        Err(blad) => wypisz_blad_skryptu(blad),
    }
}

