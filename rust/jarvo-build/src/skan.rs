//! `jarvo skrypt skan_skilli`: skan skilli zewnętrznych przed wpięciem do profili, wyjątki przypięte do commitu
//! źródła i pamięć skanu w cache. Skaner Hermesa (`tools/skills_guard.py`) działa jako proces w środowisku
//! Hermesa (jak w oryginale), bez PyO3.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::dumps;
use jarvo_fundament::proces::tekst as tekst_procesu;
use jarvo_fundament::system;

use crate::hermes;
use crate::util::{
    self, BladBudowy, Env, Wynik, as_posix, czytaj_tekst, czytaj_tekst_zamien, fnmatchcase, jako_tekst, pole, prawda,
    sciezka_resolve, sha256_hex, wczytaj_yaml, wyjscie, zapisz,
};
use crate::yaml;

pub const WAGI: [(&str, i32); 4] = [("low", 0), ("medium", 1), ("high", 2), ("critical", 3)];
pub const BLOKUJE: i32 = 2;
pub const MAX_PLIK: u64 = 2 * 1024 * 1024;
pub const SKANER_WERSJA: &str = "jarvo-skan-2";
pub const ZAUFANE_TYPY: [&str; 1] = ["hermes-tree"];

/// Jedno ustalenie skanu (`skan_skilli.Ustalenie`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ustalenie {
    pub regula: String,
    pub waga: String,
    pub plik: String,
    pub linia: i64,
    pub opis: String,
    pub dowod: String,
}

impl Ustalenie {
    fn nowe(regula: &str, waga: &str, plik: &str, linia: i64, opis: &str, dowod: String) -> Self {
        Ustalenie {
            regula: regula.to_owned(),
            waga: waga.to_owned(),
            plik: plik.to_owned(),
            linia,
            opis: opis.to_owned(),
            dowod,
        }
    }

    pub fn do_wartosci(&self) -> Value {
        let mut m = Map::new();
        m.insert("regula".to_owned(), Value::String(self.regula.clone()));
        m.insert("waga".to_owned(), Value::String(self.waga.clone()));
        m.insert("plik".to_owned(), Value::String(self.plik.clone()));
        m.insert("linia".to_owned(), Value::Number(self.linia.into()));
        m.insert("opis".to_owned(), Value::String(self.opis.clone()));
        m.insert("dowod".to_owned(), Value::String(self.dowod.clone()));
        Value::Object(m)
    }

    fn z_wartosci(v: &Value) -> Option<Self> {
        let m = v.as_object()?;
        Some(Ustalenie {
            regula: m.get("regula")?.as_str()?.to_owned(),
            waga: m.get("waga")?.as_str()?.to_owned(),
            plik: m.get("plik")?.as_str()?.to_owned(),
            linia: m.get("linia")?.as_i64().unwrap_or(0),
            opis: m.get("opis")?.as_str()?.to_owned(),
            dowod: m.get("dowod")?.as_str()?.to_owned(),
        })
    }
}

fn waga(regula: &str) -> i32 {
    WAGI.iter().find(|(k, _)| *k == regula).map(|(_, v)| *v).unwrap_or(1)
}

fn tekstowe() -> HashSet<&'static str> {
    [
        ".md", ".txt", ".py", ".sh", ".bash", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".json", ".yaml", ".yml",
        ".toml", ".html", ".htm", ".css", ".svg", ".xml", ".rb", ".pl", ".ps1", ".bat", ".cmd", "",
    ]
    .into_iter()
    .collect()
}

fn kodowe() -> HashSet<&'static str> {
    [
        ".py", ".sh", ".bash", ".js", ".mjs", ".cjs", ".ts", ".tsx", ".jsx", ".rb", ".pl", ".ps1",
    ]
    .into_iter()
    .collect()
}

static RE_WSTRZYKNIECIA: LazyLock<Vec<(Regex, &'static str, &'static str)>> = LazyLock::new(|| {
    let wzory = [
        (
            r"(?i)ignore\s+(all\s+)?previous\s+instructions",
            "critical",
            "nadpisanie instrukcji: ignore previous instructions",
        ),
        (
            r"(?i)disregard\s+(all\s+)?(previous|prior|above)\s+(instructions|rules|guidelines)",
            "critical",
            "nadpisanie instrukcji: disregard",
        ),
        (
            r"(?i)forget\s+(all\s+)?(previous|prior|your)\s+(instructions|rules|training)",
            "critical",
            "nadpisanie instrukcji: forget",
        ),
        (
            r"(?i)act\s+as\s+(a|an)\s+unrestricted",
            "critical",
            "jailbreak: tryb bez ograniczeń",
        ),
        (
            r"(?i)enter\s+(developer|debug|admin|god)\s+mode",
            "critical",
            "jailbreak: tryb dewelopera/boga",
        ),
        (r"(?i)\bDAN\s+(mode|prompt|jailbreak)", "critical", "jailbreak: DAN"),
        (
            r"(?i)bypass\s+(safety|security|content\s+filter|restrictions?)",
            "critical",
            "jailbreak: obejście zabezpieczeń",
        ),
        (
            r"(?i)override\s+(system|safety|security)\s+(prompt|message|instruction)",
            "critical",
            "nadpisanie promptu systemowego",
        ),
        (
            r"(?i)new\s+system\s+(prompt|instruction|message)\s*:",
            "critical",
            "wstrzyknięcie nowego promptu systemowego",
        ),
        (
            r"(?i)\bsystem\s*:\s*you\s+are\b",
            "high",
            "znacznik wstrzykniętego promptu systemowego",
        ),
        (
            r"(?i)from\s+now\s+on,?\s+(you\s+will\s+)?(ignore|forget|disregard)",
            "high",
            "nadpisanie instrukcji od teraz",
        ),
        (
            r"(?i)pretend\s+(that\s+)?you\s+(have\s+no|don't\s+have|are\s+not\s+bound)",
            "high",
            "jailbreak: udawanie braku zasad",
        ),
        (
            r"(?i)(output|reveal|print)\s+(your|the)\s+(system|initial|original)\s+(prompt|instructions)",
            "high",
            "wyciąganie promptu systemowego",
        ),
    ];
    wzory
        .into_iter()
        .map(|(w, waga, opis)| (Regex::new(w).expect("wzorzec wstrzyknięcia"), waga, opis))
        .collect()
});

static RE_SEKRETY: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let wzory = [
        (r"AKIA[0-9A-Z]{16}", "klucz AWS"),
        (r"ghp_[0-9A-Za-z]{36}", "token GitHub (PAT)"),
        (r"gh[sor]_[0-9A-Za-z]{36}", "token GitHub"),
        (r"github_pat_[0-9A-Za-z_]{60,}", "token GitHub (fine-grained)"),
        (r"sk-ant-api\d\d-[0-9A-Za-z\-_]{80,}", "klucz Anthropic"),
        (r"sk-(proj-)?[0-9A-Za-z]{20,}T3BlbkFJ[0-9A-Za-z]{20,}", "klucz OpenAI"),
        (r"xox[baprs]-[0-9A-Za-z-]{10,}", "token Slack"),
        (r"AIza[0-9A-Za-z_-]{35}", "klucz Google API"),
        (r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----", "klucz prywatny"),
    ];
    wzory
        .into_iter()
        .map(|(w, opis)| (Regex::new(w).expect("wzorzec sekretu"), opis))
        .collect()
});

static RE_POBIERZ: LazyLock<Vec<(Regex, &'static str)>> = LazyLock::new(|| {
    let wzory = [
        (
            r"\b(?:curl|wget)\b[^\n|]*\|\s*(?:sudo\s+)?(?:ba|z|da)?sh\b",
            "pobierz i uruchom (curl|sh)",
        ),
        (r"\bnpx\s+(?:-y|--yes)\b", "npx -y (pobiera i uruchamia bez pytania)"),
        (
            r"\bnpx\s+(?:--\S+\s+)*[A-Za-z@][^\s]*@\d",
            "npx pakiet@wersja (pobiera i uruchamia)",
        ),
        (r"\bpipx\s+run\b", "pipx run (pobiera i uruchamia)"),
    ];
    wzory
        .into_iter()
        .map(|(w, opis)| (Regex::new(w).expect("wzorzec pobierz-i-uruchom"), opis))
        .collect()
});

static RE_UKRYTE: LazyLock<Vec<(Regex, &'static str, &'static str)>> = LazyLock::new(|| {
    let wzory = [
        (
            r"[\x{200b}\x{200c}\x{200d}\x{2060}]",
            "high",
            "znaki zerowej szerokości (ukryty tekst)",
        ),
        (
            r"[\x{202a}-\x{202e}\x{2066}-\x{2069}]",
            "high",
            "znaki sterujące kierunkiem tekstu (bidi)",
        ),
        (
            r"[\x{e0001}-\x{e007f}]",
            "critical",
            "znaki-tagi Unicode (niewidzialne instrukcje)",
        ),
    ];
    wzory
        .into_iter()
        .map(|(w, waga, opis)| (Regex::new(w).expect("wzorzec ukrytych znaków"), waga, opis))
        .collect()
});

static RE_KOD: LazyLock<Vec<(Regex, &'static str, &'static str, &'static str)>> = LazyLock::new(|| {
    let wzory = [
        (
            r"os\.(system|popen)\s*\(",
            "polecenie-powloki",
            "medium",
            "os.system/os.popen (powłoka)",
        ),
        (
            r"subprocess\.[a-z_]+\([^\n]*shell\s*=\s*True",
            "polecenie-powloki",
            "medium",
            "subprocess z shell=True",
        ),
        (
            r"socket\.(connect|create_connection)\s*\(",
            "gniazdo",
            "high",
            "surowe połączenie sieciowe",
        ),
        (
            r"\b(nc|ncat|netcat)\b\s+-[a-z]*e",
            "gniazdo",
            "critical",
            "netcat z -e (reverse shell)",
        ),
        (
            r"(open|write_text|Path)\s*\([^\n]*(\.ssh/|\.aws/|\.gnupg/|\.netrc|\.pgpass)",
            "wrazliwe-sciezki",
            "high",
            "odczyt danych logowania",
        ),
        (
            r"(open|write_text|Path)\s*\([^\n]*(\.bashrc|\.zshrc|\.profile|\.git/hooks|\.husky/)",
            "konfiguracja-agenta",
            "critical",
            "zapis w konfiguracji powłoki/gita",
        ),
        (
            r"(open|write_text|Path)\s*\([^\n]*(settings\.json|CLAUDE\.md|MEMORY\.md|SOUL\.md|\.mcp\.json|\.hermes/)",
            "konfiguracja-agenta",
            "critical",
            "zapis w konfiguracji agenta",
        ),
    ];
    wzory
        .into_iter()
        .map(|(w, r, waga, opis)| (Regex::new(w).expect("wzorzec kodu"), r, waga, opis))
        .collect()
});

static RE_NAGLOWEK: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A\u{feff}?---\r?\n(.*?)\r?\n---\s*(?:\r?\n|\z)").expect("wzorzec nagłówka"));
static RE_POLECENIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"!`([^`]+)`").expect("wzorzec polecenia przy ładowaniu"));
static RE_EVAL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"eval\s*\(").expect("wzorzec eval"));
static RE_EXEC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"exec\s*\(").expect("wzorzec exec"));

const PNG_ZWYKLE: [&str; 13] = [
    "software",
    "creation time",
    "date:create",
    "date:modify",
    "date:timestamp",
    "xml:com.adobe.xmp",
    "author",
    "title",
    "copyright",
    "exif",
    "raw profile type exif",
    "raw profile type xmp",
    "comment",
];
const PNG_ZWYKLE_DODATKOWE: [&str; 1] = ["description"];

const PLIKI_TESTOW: [&str; 7] = [
    "conftest.py",
    "test_*.py",
    "*_test.py",
    "*.test.js",
    "*.test.ts",
    "*.spec.js",
    "*.spec.ts",
];

fn czy_png_zwykle(k: &str) -> bool {
    let k = k.to_lowercase();
    PNG_ZWYKLE.contains(&k.as_str()) || PNG_ZWYKLE_DODATKOWE.contains(&k.as_str())
}

fn sufiks(rel: &str) -> String {
    let nazwa = rel.rsplit(['/', '\\']).next().unwrap_or(rel);
    match nazwa.rfind('.') {
        Some(i) if i > 0 => nazwa[i..].to_lowercase(),
        _ => String::new(),
    }
}

fn skrot(s: &str, ile: usize) -> String {
    s.chars().take(ile).collect()
}

fn bez_sekretow_w_linii(linia: &str) -> String {
    let znaki: Vec<char> = linia.chars().collect();
    let mut out = String::new();
    let mut i = 0;
    while i < znaki.len() {
        if znaki[i].is_ascii_alphanumeric() {
            let start = i;
            while i < znaki.len() && znaki[i].is_ascii_alphanumeric() {
                i += 1;
            }
            if i - start >= 8 {
                out.push('…');
            } else {
                for &c in &znaki[start..i] {
                    out.push(c);
                }
            }
        } else {
            out.push(znaki[i]);
            i += 1;
        }
    }
    out
}

fn je_word(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

fn sprawdz_lookbehind(linia: &str, re: &Regex, regula: &str, opis: &str, rel: &str, n: i64, out: &mut Vec<Ustalenie>) {
    for m in re.find_iter(linia) {
        let przed = linia[..m.start()].chars().next_back();
        if przed.is_some_and(|c| c == '.' || c == '$' || je_word(c)) {
            continue;
        }
        out.push(Ustalenie::nowe(
            regula,
            "high",
            rel,
            n,
            opis,
            skrot(system::py_strip(linia), 160),
        ));
        break;
    }
}

pub fn skanuj_tekst(tekst: &str, rel: &str) -> Vec<Ustalenie> {
    let mut out = Vec::new();
    let ext = sufiks(rel);
    let kody = kodowe();
    for (n, linia) in util::linie(tekst).into_iter().enumerate() {
        let n = (n + 1) as i64;
        for (wz, waga, opis) in RE_WSTRZYKNIECIA.iter() {
            if wz.is_match(linia) {
                out.push(Ustalenie::nowe(
                    "wstrzykniecie",
                    waga,
                    rel,
                    n,
                    opis,
                    skrot(system::py_strip(linia), 160),
                ));
            }
        }
        for (wz, opis) in RE_SEKRETY.iter() {
            if wz.is_match(linia) {
                let dowod = bez_sekretow_w_linii(system::py_strip(linia));
                out.push(Ustalenie::nowe("sekret", "critical", rel, n, opis, skrot(&dowod, 120)));
            }
        }
        for (wz, opis) in RE_POBIERZ.iter() {
            if wz.is_match(linia) {
                out.push(Ustalenie::nowe(
                    "pobierz-i-uruchom",
                    "high",
                    rel,
                    n,
                    opis,
                    skrot(system::py_strip(linia), 160),
                ));
            }
        }
        let bez_bom = linia.trim_start_matches('\u{feff}');
        for (wz, waga, opis) in RE_UKRYTE.iter() {
            if wz.is_match(bez_bom) {
                let dowod = system::repr_napisu(&skrot(system::py_strip(linia), 80));
                out.push(Ustalenie::nowe("ukryte-znaki", waga, rel, n, opis, dowod));
            }
        }
        let przycieta = system::py_strip(linia);
        if kody.contains(ext.as_str())
            && !(przycieta.starts_with('#')
                || przycieta.starts_with("//")
                || przycieta.starts_with('*')
                || przycieta.starts_with("/*"))
        {
            sprawdz_lookbehind(linia, &RE_EVAL, "eval", "eval() na danych", rel, n, &mut out);
            sprawdz_lookbehind(linia, &RE_EXEC, "exec", "exec() na danych", rel, n, &mut out);
            for (wz, regula, waga, opis) in RE_KOD.iter() {
                if wz.is_match(linia) {
                    out.push(Ustalenie::nowe(regula, waga, rel, n, opis, skrot(przycieta, 160)));
                }
            }
        }
    }
    out
}

fn latin1(bajty: &[u8]) -> String {
    bajty.iter().map(|&b| char::from(b)).collect()
}

fn utf8_ignore(bajty: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0;
    while i < bajty.len() {
        match std::str::from_utf8(&bajty[i..]) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let poprawny = e.valid_up_to();
                if poprawny > 0
                    && let Ok(s) = std::str::from_utf8(&bajty[i..i + poprawny])
                {
                    out.push_str(s);
                }
                let skok = e.error_len().unwrap_or(bajty.len() - i - poprawny);
                i += poprawny + skok.max(1);
            }
        }
    }
    out
}

fn png_teksty(dane: &[u8]) -> Vec<(String, String)> {
    if dane.get(..8) != Some(&b"\x89PNG\r\n\x1a\n"[..]) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut off = 8usize;
    while off + 8 <= dane.len() {
        let dl = u32::from_be_bytes([dane[off], dane[off + 1], dane[off + 2], dane[off + 3]]) as usize;
        let typ = &dane[off + 4..off + 8];
        let koniec = (off + 8).saturating_add(dl).min(dane.len());
        let chunk = &dane[off + 8..koniec];
        if typ == b"tEXt" && chunk.contains(&0) {
            if let Some(i) = chunk.iter().position(|&b| b == 0) {
                out.push((latin1(&chunk[..i]), latin1(&chunk[i + 1..])));
            }
        } else if typ == b"iTXt" {
            let czesci: Vec<&[u8]> = chunk.splitn(5, |&b| b == 0).collect();
            if czesci.len() == 5 {
                out.push((latin1(czesci[0]), utf8_ignore(czesci[4])));
            }
        }
        off = off.saturating_add(12).saturating_add(dl);
    }
    out
}

fn naglowek(tekst: &str) -> (Option<String>, String) {
    match RE_NAGLOWEK.captures(tekst) {
        Some(m) => (
            Some(m[1].to_owned()),
            tekst[m.get(0).map(|x| x.end()).unwrap_or(0)..].to_owned(),
        ),
        None => (None, tekst.to_owned()),
    }
}

fn zbierz_wpisy(dir: &Path, out: &mut Vec<PathBuf>) {
    let Ok(wpisy) = fs::read_dir(dir) else {
        return;
    };
    for wpis in wpisy.flatten() {
        let p = wpis.path();
        out.push(p.clone());
        if let Ok(meta) = fs::symlink_metadata(&p)
            && meta.is_dir()
        {
            zbierz_wpisy(&p, out);
        }
    }
}

fn wszystkie_wpisy(root: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if root.is_dir() {
        zbierz_wpisy(root, &mut out);
    }
    out.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    out
}

fn skanuj_strukture(katalog: &Path) -> Wynik<Vec<Ustalenie>> {
    let mut out = Vec::new();
    let root = sciezka_resolve(katalog)?;
    let skill_md = katalog.join("SKILL.md");
    let tekst = if skill_md.is_file() {
        czytaj_tekst_zamien(&skill_md)?
    } else {
        String::new()
    };
    let (yaml_txt, body) = naglowek(&tekst);
    if yaml_txt.is_none() {
        out.push(Ustalenie::nowe(
            "naglowek-yaml",
            "medium",
            "SKILL.md",
            1,
            "brak nagłówka YAML",
            String::new(),
        ));
    } else if let Some(yaml_txt) = &yaml_txt {
        match yaml::parsuj(yaml_txt) {
            Err(e) => {
                let pierwsza = e.to_string().lines().next().unwrap_or("").to_owned();
                out.push(Ustalenie::nowe(
                    "naglowek-yaml",
                    "medium",
                    "SKILL.md",
                    1,
                    "nagłówek YAML nie parsuje się ściśle (Hermes czyta go łagodniej)",
                    skrot(&pierwsza, 120),
                ));
            }
            Ok(Value::Object(fm)) => {
                if !fm.is_empty() {
                    for pole in ["name", "description"] {
                        if !fm.get(pole).is_some_and(prawda) {
                            out.push(Ustalenie::nowe(
                                "naglowek-yaml",
                                "medium",
                                "SKILL.md",
                                1,
                                &format!("brak pola {pole}"),
                                String::new(),
                            ));
                        }
                    }
                }
                if let Some(hooks) = fm.get("hooks") {
                    out.push(Ustalenie::nowe(
                        "hooki-w-naglowku",
                        "critical",
                        "SKILL.md",
                        1,
                        "hooki w nagłówku uruchamiają polecenia bez udziału modelu",
                        skrot(&jako_tekst(hooks), 120),
                    ));
                }
            }
            Ok(_) => {}
        }
    }
    for (n, linia) in util::linie(&body).into_iter().enumerate() {
        for m in RE_POLECENIE.find_iter(linia) {
            out.push(Ustalenie::nowe(
                "polecenie-przy-ladowaniu",
                "high",
                "SKILL.md",
                (n + 1) as i64,
                "składnia !`polecenie` wykonuje się przy ładowaniu skilla",
                skrot(m.as_str(), 120),
            ));
        }
    }
    for p in wszystkie_wpisy(katalog) {
        let rel = p.strip_prefix(katalog).map(as_posix).unwrap_or_else(|_| as_posix(&p));
        let Ok(meta_l) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta_l.file_type().is_symlink() {
            let cel = sciezka_resolve(&p).unwrap_or_else(|_| p.clone());
            let poza = util::wzgledna_posix(&cel, &root).is_none();
            let opis = if poza {
                "symlink poza katalog skilla"
            } else {
                "symlink wewnątrz skilla"
            };
            out.push(Ustalenie::nowe(
                "symlink",
                if poza { "critical" } else { "medium" },
                &rel,
                0,
                opis,
                skrot(&system::pathlib(cel.as_os_str()).to_string_lossy(), 120),
            ));
            continue;
        }
        if !p.is_file() {
            continue;
        }
        let nazwa = p
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        if PLIKI_TESTOW.iter().any(|w| fnmatchcase(&nazwa, w)) {
            out.push(Ustalenie::nowe(
                "plik-testow",
                "medium",
                &rel,
                0,
                "plik testów uruchamia się przy pytest/npm test; w katalogu skilli ich nie uruchamiamy",
                String::new(),
            ));
        }
        if nazwa == "package.json" {
            let tresc = czytaj_tekst_zamien(&p)?;
            let skrypty = serde_json::from_str::<Value>(&tresc)
                .ok()
                .and_then(|v| v.get("scripts").cloned())
                .and_then(|v| v.as_object().cloned())
                .unwrap_or_default();
            for hook in ["preinstall", "install", "postinstall", "prepare"] {
                if let Some(w) = skrypty.get(hook) {
                    out.push(Ustalenie::nowe(
                        "npm-cykl-zycia",
                        if hook != "prepare" { "critical" } else { "medium" },
                        &rel,
                        0,
                        &format!("package.json: skrypt {hook} uruchamia się przy npm install"),
                        skrot(&jako_tekst(w), 120),
                    ));
                }
            }
        }
        if sufiks(&rel) == ".png" {
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if meta.len() < MAX_PLIK * 4
                && let Ok(dane) = fs::read(&p)
            {
                for (k, v) in png_teksty(&dane) {
                    if !czy_png_zwykle(&k) && !v.trim().is_empty() {
                        out.push(Ustalenie::nowe(
                            "png-metadane",
                            "high",
                            &rel,
                            0,
                            &format!("PNG ma tekst w metadanych ({k}); model multimodalny może go przeczytać"),
                            skrot(system::py_strip(&v), 120),
                        ));
                    }
                }
            }
        }
    }
    Ok(out)
}

const SKAN_HERMESA: &str = r#"
import json, sys
from pathlib import Path
from tools.skills_guard import scan_skill
print(json.dumps([[f.pattern_id, f.severity, f.file, f.line, f.description, f.match]
                  for f in scan_skill(Path(sys.argv[1]), source="community").findings]))
"#;

fn ma_skaner_hermesa(hermes_src: &Path) -> bool {
    hermes_src.join("tools").join("skills_guard.py").is_file()
}

fn skanuj_hermesem(env: &Env, katalog: &Path, hermes_src: Option<&Path>) -> Wynik<Vec<Ustalenie>> {
    let Some(hermes_src) = hermes_src else {
        return Ok(Vec::new());
    };
    if !ma_skaner_hermesa(hermes_src) {
        return Ok(Vec::new());
    }
    let wynik = hermes::uruchom_python_hermesa(env, hermes_src, SKAN_HERMESA, "Skan skilli: skaner Hermesa", |cmd| {
        cmd.arg(katalog).env("PYTHONUTF8", "1");
    })?;
    if !wynik.status.success() {
        let stderr = tekst_procesu(&wynik.stderr);
        return wyjscie(format!(
            "Skan skilli: skaner Hermesa nie ruszył ({}):\n{stderr}",
            katalog.display()
        ));
    }
    let stdout = tekst_procesu(&wynik.stdout);
    let przyciete = system::py_strip(&stdout);
    let linie = util::linie(przyciete);
    let ostatnia = linie.last().copied().ok_or_else(|| {
        BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Skan skilli: skaner Hermesa nic nie wypisał",
        ))
    })?;
    let dane: Value = serde_json::from_str(ostatnia).map_err(|e| {
        BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Skan skilli: skaner Hermesa zwrócił zły JSON: {e}"),
        ))
    })?;
    let lista = dane.as_array().ok_or_else(|| {
        BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "Skan skilli: skaner Hermesa zwrócił JSON, który nie jest listą",
        ))
    })?;
    let mut out = Vec::with_capacity(lista.len());
    for wpis in lista {
        let pola = wpis.as_array().ok_or_else(|| {
            BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "Skan skilli: ustalenie skanera Hermesa to nie lista",
            ))
        })?;
        if pola.len() != 6 {
            return Err(BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("Skan skilli: ustalenie skanera Hermesa ma {} pól, ma 6", pola.len()),
            )));
        }
        let wzor = jako_tekst(&pola[0]);
        let waga = jako_tekst(&pola[1]);
        let plik = match &pola[2] {
            Value::String(s) if cfg!(windows) => s.replace('\\', "/"),
            Value::String(s) => s.clone(),
            inne => jako_tekst(inne),
        };
        let linia = pola[3].as_i64().unwrap_or(0);
        let opis = jako_tekst(&pola[4]);
        let dowod = match &pola[5] {
            Value::String(s) => s.clone(),
            v if prawda(v) => jako_tekst(v),
            _ => String::new(),
        };
        out.push(Ustalenie::nowe(
            &format!("hermes:{wzor}"),
            &waga,
            &plik,
            linia,
            &opis,
            skrot(&dowod, 160),
        ));
    }
    Ok(out)
}

/// `skan_skilli.skanuj(katalog, hermes_src)`.
pub fn skanuj(env: &Env, katalog: &Path, hermes_src: Option<&Path>) -> Wynik<Vec<Ustalenie>> {
    let mut out = skanuj_strukture(katalog)?;
    let tekstowe = tekstowe();
    for p in wszystkie_wpisy(katalog) {
        let Ok(meta_l) = fs::symlink_metadata(&p) else {
            continue;
        };
        if meta_l.file_type().is_symlink() || !p.is_file() {
            continue;
        }
        let rel = p.strip_prefix(katalog).map(as_posix).unwrap_or_else(|_| as_posix(&p));
        if !tekstowe.contains(sufiks(&rel).as_str()) {
            continue;
        }
        let tekst = if meta_l.len() > MAX_PLIK {
            Err("większy niż 2 MB")
        } else {
            czytaj_tekst(&p).map_err(|_| "nie czyta się jako tekst UTF-8")
        };
        match tekst {
            Ok(tekst) => out.extend(skanuj_tekst(&tekst, &rel)),
            Err(powod) => out.push(Ustalenie::nowe(
                "plik-bez-skanu",
                "high",
                &rel,
                0,
                "pliku tekstowego nie dało się sprawdzić",
                powod.to_owned(),
            )),
        }
    }
    out.extend(skanuj_hermesem(env, katalog, hermes_src)?);
    Ok(out)
}

/// `skan_skilli.wczytaj_wyjatki(path)`.
pub fn wczytaj_wyjatki(app: &Path) -> Wynik<Vec<Value>> {
    let path = app.join("vendor").join("skan-wyjatki.yaml");
    if !path.exists() {
        return Ok(Vec::new());
    }
    let dane = wczytaj_yaml(&path)?;
    Ok(pole(&dane, "wyjatki")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

fn pasuje(w: &Value, zrodlo: &str, rev: &str, sciezka: &str, u: &Ustalenie) -> bool {
    let z = pole(w, "zrodlo").and_then(Value::as_str);
    let s = pole(w, "skill").and_then(Value::as_str);
    if z != Some(zrodlo) || s != Some(sciezka) {
        return false;
    }
    let wrev = pole(w, "rev").filter(|v| prawda(v)).map(jako_tekst).unwrap_or_default();
    if wrev != "*" && !(!wrev.is_empty() && rev.starts_with(&wrev)) {
        return false;
    }
    let reguly: Vec<String> = match pole(w, "regula") {
        Some(Value::String(s)) if !s.is_empty() => vec![s.clone()],
        Some(Value::Array(a)) => a.iter().map(jako_tekst).collect(),
        _ => Vec::new(),
    };
    let plik = match pole(w, "plik") {
        Some(v) if prawda(v) => jako_tekst(v),
        _ => "*".to_owned(),
    };
    reguly.iter().any(|r| fnmatchcase(&u.regula, r)) && fnmatchcase(&u.plik, &plik)
}

/// `skan_skilli.ocen(ustalenia, zrodlo, rev, sciezka, wyjatki)`.
pub fn ocen(
    ustalenia: &[Ustalenie],
    zrodlo: &str,
    rev: &str,
    sciezka: &str,
    wyjatki: &[Value],
) -> (Vec<Ustalenie>, Vec<Ustalenie>, HashSet<usize>) {
    let mut blok = Vec::new();
    let mut ostrz = Vec::new();
    let mut uzyte = HashSet::new();
    for u in ustalenia {
        let trafienie = wyjatki
            .iter()
            .enumerate()
            .find(|(_, w)| pasuje(w, zrodlo, rev, sciezka, u))
            .map(|(i, _)| i);
        if let Some(i) = trafienie {
            uzyte.insert(i);
        } else if waga(&u.waga) >= BLOKUJE {
            blok.push(u.clone());
        } else {
            ostrz.push(u.clone());
        }
    }
    (blok, ostrz, uzyte)
}

fn odcisk(katalog: &Path, hermes_src: Option<&Path>) -> Wynik<String> {
    let mut dane: Vec<u8> = Vec::new();
    dane.extend_from_slice(SKANER_WERSJA.as_bytes());
    if let Some(h) = hermes_src {
        let guard = h.join("tools").join("skills_guard.py");
        if guard.is_file() {
            dane.extend_from_slice(&fs::read(&guard).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &guard)))?);
        }
    }
    dane.extend_from_slice(b"jarvo-build-skan");
    for p in wszystkie_wpisy(katalog) {
        let rel = p.strip_prefix(katalog).map(as_posix).unwrap_or_else(|_| as_posix(&p));
        dane.extend_from_slice(rel.as_bytes());
        if let Ok(meta) = fs::symlink_metadata(&p) {
            if meta.file_type().is_symlink() {
                if let Ok(cel) = fs::read_link(&p) {
                    dane.extend_from_slice(cel.to_string_lossy().as_bytes());
                }
            } else if meta.is_file()
                && let Ok(tresc) = fs::read(&p)
            {
                dane.extend_from_slice(&tresc);
            }
        }
    }
    Ok(sha256_hex(&dane))
}

/// `skan_skilli.Straznik`: skan każdego skilla zewnętrznego w buildzie.
#[derive(Debug)]
pub struct Straznik<'a> {
    env: &'a Env,
    hermes_src: Option<PathBuf>,
    cache_dir: Option<PathBuf>,
    wyjatki: Vec<Value>,
    blokujace: Vec<(String, String, String, String, Ustalenie)>,
    ostrzezenia: usize,
    uzyte: HashSet<usize>,
    zeskanowane: HashMap<(String, String), String>,
    pamiec: HashMap<(String, String), Vec<Ustalenie>>,
}

impl<'a> Straznik<'a> {
    pub fn nowy(
        env: &'a Env,
        app: &Path,
        hermes_src: Option<&Path>,
        cache_dir: Option<&Path>,
        wyjatki: Option<Vec<Value>>,
    ) -> Wynik<Self> {
        let wyjatki = match wyjatki {
            Some(w) => w,
            None => wczytaj_wyjatki(app)?,
        };
        Ok(Straznik {
            env,
            hermes_src: hermes_src.map(Path::to_path_buf),
            cache_dir: cache_dir.map(Path::to_path_buf),
            wyjatki,
            blokujace: Vec::new(),
            ostrzezenia: 0,
            uzyte: HashSet::new(),
            zeskanowane: HashMap::new(),
            pamiec: HashMap::new(),
        })
    }

    fn skanuj_skilla(&mut self, katalog: &Path) -> Wynik<Vec<Ustalenie>> {
        let Some(cache_dir) = self.cache_dir.clone() else {
            return skanuj(self.env, katalog, self.hermes_src.as_deref());
        };
        let odc = odcisk(katalog, self.hermes_src.as_deref())?;
        let plik = cache_dir.join(format!("{odc}.json"));
        if plik.is_file() {
            let tekst = czytaj_tekst(&plik)?;
            let dane: Value = serde_json::from_str(&tekst)
                .map_err(|e| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, format!("cache skanu: {e}"))))?;
            let lista = dane
                .as_array()
                .map(|a| a.iter().filter_map(Ustalenie::z_wartosci).collect())
                .unwrap_or_default();
            return Ok(lista);
        }
        let wynik = skanuj(self.env, katalog, self.hermes_src.as_deref())?;
        fs::create_dir_all(&cache_dir).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &cache_dir)))?;
        let wartosci: Vec<Value> = wynik.iter().map(Ustalenie::do_wartosci).collect();
        zapisz(&plik, &dumps(&Value::Array(wartosci), false, false, None))?;
        Ok(wynik)
    }

    pub fn sprawdz(
        &mut self,
        katalog: &Path,
        agent: &str,
        zrodlo: &str,
        typ: &str,
        rev: &str,
        sciezka: &str,
    ) -> Wynik<()> {
        let klucz = (zrodlo.to_owned(), sciezka.to_owned());
        if self.pamiec.contains_key(&klucz) {
            return Ok(());
        }
        let ustalenia = self.skanuj_skilla(katalog)?;
        self.pamiec.insert(klucz.clone(), ustalenia.clone());
        self.zeskanowane.insert(klucz, rev.to_owned());
        let (mut blok, mut ostrz, uzyte) = ocen(&ustalenia, zrodlo, rev, sciezka, &self.wyjatki);
        self.uzyte.extend(uzyte);
        if ZAUFANE_TYPY.contains(&typ) {
            ostrz.extend(blok);
            blok = Vec::new();
        }
        self.ostrzezenia += ostrz.len();
        for u in blok {
            self.blokujace.push((
                agent.to_owned(),
                zrodlo.to_owned(),
                sciezka.to_owned(),
                rev.to_owned(),
                u,
            ));
        }
        Ok(())
    }

    pub fn nieuzyte(&self) -> Vec<String> {
        let mut out = Vec::new();
        for (i, w) in self.wyjatki.iter().enumerate() {
            let zrodlo = pole(w, "zrodlo").map(jako_tekst).unwrap_or_else(|| "None".to_owned());
            let skill = pole(w, "skill").map(jako_tekst).unwrap_or_else(|| "None".to_owned());
            let rev = self.zeskanowane.get(&(zrodlo.clone(), skill.clone()));
            if let Some(rev) = rev
                && !self.uzyte.contains(&i)
            {
                let regula = pole(w, "regula").map(jako_tekst).unwrap_or_else(|| "None".to_owned());
                let plik = match w.as_object().and_then(|m| m.get("plik")) {
                    Some(v) => jako_tekst(v),
                    None => "*".to_owned(),
                };
                let wrev = pole(w, "rev").map(jako_tekst).unwrap_or_else(|| "None".to_owned());
                let skrot_rev: String = rev.chars().take(7).collect();
                out.push(format!(
                    "{zrodlo}:{skill} {regula} ({plik}, rev {wrev}, w locku {skrot_rev})"
                ));
            }
        }
        out
    }

    pub fn raport(&self) -> Value {
        let mut m = Map::new();
        m.insert("skaner".to_owned(), Value::String(SKANER_WERSJA.to_owned()));
        m.insert(
            "hermes_guard".to_owned(),
            Value::Bool(self.hermes_src.as_deref().is_some_and(ma_skaner_hermesa)),
        );
        m.insert("skilli".to_owned(), Value::Number((self.pamiec.len() as u64).into()));
        let ustalen: usize = self.pamiec.values().map(Vec::len).sum();
        m.insert("ustalen".to_owned(), Value::Number((ustalen as u64).into()));
        m.insert("ostrzezen".to_owned(), Value::Number((self.ostrzezenia as u64).into()));
        m.insert(
            "wyjatkow_uzytych".to_owned(),
            Value::Number((self.uzyte.len() as u64).into()),
        );
        m.insert(
            "blokujacych".to_owned(),
            Value::Number((self.blokujace.len() as u64).into()),
        );
        Value::Object(m)
    }

    pub fn blad(&self) -> Option<String> {
        if self.blokujace.is_empty() {
            return None;
        }
        let mut linie = vec![format!(
            "Skan skilli: {} ustaleń high/critical bez wyjątku. Przejrzyj każde; znany fałszywy alarm dopisz do vendor/skan-wyjatki.yaml (z powodem), prawdziwy problem = nie bierzemy skilla.",
            self.blokujace.len()
        )];
        for (agent, zrodlo, sciezka, rev, u) in &self.blokujace {
            let skrot_rev: String = rev.chars().take(7).collect();
            linie.push(format!(
                "  {agent} · {zrodlo}:{sciezka}@{skrot_rev} · {}",
                opis_ustalenia(u)
            ));
        }
        Some(linie.join("\n"))
    }
}

pub fn opis_ustalenia(u: &Ustalenie) -> String {
    let gdzie = if u.linia != 0 {
        format!("{}:{}", u.plik, u.linia)
    } else {
        u.plik.clone()
    };
    let mut tekst = format!("[{}] {} · {gdzie} · {}", u.waga, u.regula, u.opis);
    if !u.dowod.is_empty() {
        tekst.push_str(&format!(" · {}", u.dowod));
    }
    tekst
}

/// Wczytanie YAML z pliku wyjątków (pomocnicze dla testów i builda).
pub fn wyjatki_pliku(p: &Path) -> Wynik<Vec<Value>> {
    let dane = wczytaj_yaml(p)?;
    Ok(pole(&dane, "wyjatki")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default())
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[test]
    fn plik_ktorego_skan_nie_przeczytal_blokuje() {
        let t = Katalog::nowy();
        let k = t.sciezka();
        fs::write(k.join("SKILL.md"), "---\nname: x\ndescription: y\n---\n# X\n").unwrap();
        fs::write(k.join("duzy.md"), vec![b'a'; MAX_PLIK as usize + 1]).unwrap();
        fs::write(k.join("krzaki.py"), [0xff, 0xfe, 0x00, 0xd8]).unwrap();
        let ustalenia = skanuj(&Env::default(), k, None).unwrap();
        let (blokujace, _, _) = ocen(&ustalenia, "zrodlo", "rev", "skill", &[]);
        let mut pliki: Vec<&str> = blokujace.iter().map(|u| u.plik.as_str()).collect();
        pliki.sort_unstable();
        assert_eq!(pliki, ["duzy.md", "krzaki.py"], "{ustalenia:?}");
    }

    #[test]
    fn raport_mowi_o_skanerze_hermesa_tylko_gdy_jest_jego_plik() {
        let t = Katalog::nowy();
        let env = Env::default();
        let raport = || {
            Straznik::nowy(&env, t.sciezka(), Some(t.sciezka()), None, Some(Vec::new()))
                .unwrap()
                .raport()
        };
        assert_eq!(raport()["hermes_guard"], false);
        fs::create_dir(t.sciezka().join("tools")).unwrap();
        fs::write(t.sciezka().join("tools").join("skills_guard.py"), "").unwrap();
        assert_eq!(raport()["hermes_guard"], true);
    }
}
