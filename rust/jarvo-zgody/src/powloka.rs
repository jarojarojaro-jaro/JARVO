//! Powłoka zgód: rozbiór polecenia, rozwinięcie, klasyfikacja i analiza terminala
//! (`zgody/plugin/__init__.py`, wiersze 872-1865 i stałe z początku pliku). Bez Pythona i PyO3.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use jarvo_rdzen::system;

use crate::kasowanie::{self, Kasowanie};
use crate::kontekst::maskuj;
use crate::sciezki::{realna, z_msys};

// ------------------------------------------------------------------------------------------------ stałe z początku pliku

pub const NAZWA: &str = "jarvo-zgody";
pub const TRYBY: [&str; 4] = ["pytaj", "projekt", "auto", "pelny"];
pub const DOMYSLNY_TRYB: &str = "auto";
pub const ZMIENNA_TRYBU: &str = "JARVO_TRYB_ZGOD";
pub const ZMIENNA_FOLDERU: &str = "JARVO_FOLDER_PROJEKTU";

pub const WINDOWS: bool = cfg!(windows);
pub const MACOS: bool = cfg!(target_os = "macos");

pub const OBSLUGIWANE: &[&str] = &[
    "write_file",
    "patch",
    "terminal",
    "execute_code",
    "browser_exec",
    "process_manage",
    "cronjob_manage",
];
pub static POLE_KODU: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("terminal", "command");
    m.insert("execute_code", "code");
    m.insert("browser_exec", "code");
    m.insert("process_manage", "data");
    m
});
pub const KOD_PYTHONA: &[&str] = &["execute_code", "browser_exec"];
pub const PROCESY_ODCZYT: &[&str] = &["list", "poll", "log", "wait"];
pub const RUTYNY_ODCZYT: &[&str] = &["list"];
pub const NARZEDZIA_EKRANU: &[&str] = &["computer_use", "komputer", "pulpit"];
pub const TELEFON: &str = "phone";
pub const TELEFON_POTWIERDZENIA: &[&str] = &["mcp__phone__act", "mcp__phone__batch"];
pub const NIE: &[&str] = &["", "false", "0", "no", "off", "none", "null", "nie"];

pub const WZOR_PLATNOSC: &str = r#"(?i)(?<!\w)(?:kup(?:uj[eę])?|zap[lł]a[cć]|p[lł]ac[eę]|p[lł]atno[sś][cć]|zam[oó]w(?:ienie)?|zamawiam|blik|przelew|do[lł]aduj|subskrybuj|wykup|buy|purchase|pay|check ?out|place (?:your )?order|subscribe|top ?up|usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account)(?!\w)"#;
pub static PLATNOSC: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(WZOR_PLATNOSC).expect("wzór płatności"));

pub const CHRONIONE_KATALOGI: &[&str] = &[".git", ".vscode", ".idea", ".claude", ".hermes"];
pub const CHRONIONE_PLIKI: &[&str] = &[
    ".gitconfig",
    ".bashrc",
    ".zshrc",
    ".npmrc",
    ".mcp.json",
    ".bash_profile",
    ".bash_login",
    ".profile",
    ".zprofile",
    ".zshenv",
    ".zlogin",
    ".envrc",
];
pub const PLIKI_INSTRUKCJI: &[&str] = &["agents.md", "claude.md", "soul.md", ".cursorrules"];
pub const NAZWA_KONFIGU: &str = "config.yaml";
pub const ROBOCZE_PROFILU: &[&str] = &[
    "cache",
    "home",
    "workspace",
    "plans",
    "sandboxes",
    "audio_cache",
    "image_cache",
];
pub const KOD_FLOTY_PROFILU: [(&str, &str); 6] = [
    ("skills", "zainstalowane skille"),
    ("plugins", "wtyczki"),
    ("hooks", "haki bramy"),
    ("scripts", "skrypty floty"),
    ("SOUL.md", "instrukcja agenta"),
    ("mcp.json", "serwery MCP"),
];
pub const ZLECENIE_FLOTY: &str = "DLA-CLAUDE.md";
pub const KOD_FLOTY: &str = "kod floty";
pub const HERMES_CZEKA: &str = "zapis, o który Hermes pyta człowieka";
pub const SMART_LIMIT_S: f64 = 20.0;

pub const WZOR_NAGRYWANIE_EKRANU: &str = r#"(?is)\b(?:ffmpeg|avconv)(?:\.exe)?\b.*?-f[\s"',]*(?:x11grab|gdigrab|avfoundation|kmsgrab|fbdev)\b|\b(?:ddagrab|ximagesrc|wf-recorder|recordmydesktop|byzanz-record|simplescreenrecorder|vokoscreen(?:ng)?|kazam)\b"#;
pub static NAGRYWANIE_EKRANU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_NAGRYWANIE_EKRANU).expect("wzór nagrywania ekranu"));
pub const NAGRAJ: &str = "$HERMES_HOME/skills/ekran/praca-na-ekranie/scripts/nagraj.py";

pub static KONTEKSTY: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("kanban", "karta kanbana");
    m.insert("cron", "rutyna (cron)");
    m.insert("q", "jednorazowe zapytanie (-q)");
    m.insert("podagent", "podagent (delegate_task)");
    m.insert("webhook", "webhook");
    m.insert("brak", "sesja bez człowieka");
    m
});
pub static OPISY_TRYBOW: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert(
        "pytaj",
        "pytam o każdy zapis, polecenie spoza listy tylko do odczytu, execute_code, procesy w tle i rutyny",
    );
    m.insert(
        "projekt",
        "zapisy i proste polecenia plikowe w folderze projektu bez pytania, poza nim pytam",
    );
    m.insert(
        "auto",
        "bez pytania: polecenia, zapisy, kod, procesy i rutyny, także w chronionych miejscach; pytam tylko o płatność albo zakup; masowe kasowanie, usuwanie danych Jarva, config.yaml i kod floty blokuję od razu, a to, o co Hermes zapytałby człowieka, rozstrzygam od razu jego oceną polecenia",
    );
    m.insert("pelny", "Hermes sam zatwierdza prośby (YOLO, tylko ta sesja)");
    m
});

pub const MAX_POLECENIA: usize = 100_000;
pub const MAX_WARIANTOW: usize = 64;
pub const MAX_DOPASOWAN: usize = 100;

// ------------------------------------------------------------------------------------------------ stałe powłoki

pub const URZADZENIA_PUSTE: &[&str] = &[
    "/dev/null",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
    "/dev/fd/1",
    "/dev/fd/2",
];

pub const SEPARATORY: [&str; 9] = ["&&", "||", ";;", "|&", ";", "|", "&", "(", ")"];
pub const PRZEKIEROWANIA: [&str; 12] = [
    "&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", ">>", ">|", ">&", "<", ">",
];
pub const ZAPISUJACE: &[&str] = &[">", ">>", ">|", "&>", "&>>", ">&", "<>"];

pub const WZOR_NAZWA_ZM: &str = r"[A-Za-z_][A-Za-z0-9_]*";
pub static NAZWA_ZM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_NAZWA_ZM).expect("wzór nazwy zmiennej"));
pub const GLOB: [(char, char); 3] = [('*', '\u{e000}'), ('?', '\u{e001}'), ('[', '\u{e002}')];
pub const ODGLOB: [(char, char); 3] = [('\u{e000}', '*'), ('\u{e001}', '?'), ('\u{e002}', '[')];
pub const WZOR_PRZYPISANIE: &str = r"^([A-Za-z_][A-Za-z0-9_]*)\+?=";
pub static PRZYPISANIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_PRZYPISANIE).expect("wzór przypisania"));
pub const WZOR_ZMIENNE_ZNANE: &str = r"^(?:HERMES_\w+|JARVO_\w+|TERMINAL_CWD)\n?$";
pub static ZMIENNE_ZNANE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_ZMIENNE_ZNANE).expect("wzór znanych zmiennych"));
pub const WZOR_ZMIENNE_GROZNE: &str = r"(?i)^(?:PATH|LD_\w*|DYLD_\w*|BASH_ENV|ENV|SHELLOPTS|BASHOPTS|IFS|CDPATH|GLOBIGNORE|PS4|PROMPT_COMMAND|LESS\w*|PAGER|MANPAGER|MANOPT|GIT_\w*|EDITOR|VISUAL|PYTHON\w*|NODE_\w*|NPM_CONFIG_\w*|PERL\w*|RUBY\w*|HOME|USERPROFILE|XDG_CONFIG_\w*|GCONV_PATH|LOCPATH|SSH_ASKPASS|SUDO_ASKPASS|BROWSER|TERMINFO\w*|INPUTRC|ZDOTDIR|COMSPEC|PATHEXT|MSYS\w*|CYGWIN)\n?$";
pub static ZMIENNE_GROZNE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_ZMIENNE_GROZNE).expect("wzór groźnych zmiennych"));

pub const ODCZYT: &[&str] = &[
    "ls", "dir", "vdir", "cat", "tac", "head", "tail", "wc", "grep", "egrep", "fgrep", "file",
    "stat", "du", "df", "pwd", "echo", "printf", "which", "whereis", "type", "true", "false", ":",
    "test", "[", "[[", "whoami", "id", "uname", "printenv", "basename", "dirname", "realpath",
    "readlink", "cut", "tr", "nl", "column", "sleep", "diff", "cmp", "comm", "md5sum", "sha1sum",
    "sha256sum", "sha512sum", "cksum", "b2sum", "tree", "jq", "less", "more", "ps", "seq", "od",
    "strings", "nproc", "cygpath", "where", "tasklist", "locale", "exit", "return", "wait", "jobs",
    "help", "rev", "fold", "fmt", "expand", "unexpand", "join", "paste", "numfmt", "uptime",
    "free", "groups",
];
pub const ODCZYT_ZAKAZANE_OPCJE: [(&str, &str, &[&str]); 3] = [
    ("tree", "o", &["--output"]),
    ("file", "C", &["--compile"]),
    ("less", "oO", &["--log-file", "--LOG-FILE"]),
];
pub const PLIKOWE: &[&str] = &["mkdir", "touch", "cp", "mv", "rm", "rmdir", "tee"];
pub const STAN_POWLOKI: &[&str] = &[
    "export",
    "unset",
    "set",
    "shopt",
    "declare",
    "typeset",
    "local",
    "readonly",
    "umask",
];
pub const KLUCZOWE: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac",
    "select", "function", "time", "!", "coproc", "]]", "in",
];
pub const NAGLOWKI: &[&str] = &["for", "select", "case", "function"];
pub const GIT_ODCZYT: &[&str] = &[
    "status",
    "log",
    "diff",
    "show",
    "rev-parse",
    "ls-files",
    "ls-tree",
    "cat-file",
    "blame",
    "describe",
    "shortlog",
    "grep",
    "rev-list",
    "name-rev",
    "show-ref",
    "for-each-ref",
    "merge-base",
    "count-objects",
    "check-ignore",
    "var",
    "help",
    "version",
    "whatchanged",
];
pub const GIT_BRANCH_ODCZYT: &[&str] = &[
    "-a",
    "-r",
    "-v",
    "-vv",
    "--all",
    "--remotes",
    "--list",
    "-l",
    "--show-current",
    "--verbose",
    "--no-color",
    "--color",
    "--no-column",
    "--column",
];
pub const FIND_ZAPIS: &[&str] = &[
    "-delete",
    "-exec",
    "-execdir",
    "-ok",
    "-okdir",
    "-fprint",
    "-fprint0",
    "-fprintf",
    "-fls",
];
pub const WERSJA: &[&str] = &["--version", "-V", "-v", "--help", "-h"];
pub const OPCJE_Z_WARTOSCIA: [(&str, &str, &[&str]); 7] = [
    ("mkdir", "m", &["--mode"]),
    ("touch", "dtr", &["--date", "--reference", "--time"]),
    ("cp", "tS", &["--target-directory", "--suffix"]),
    ("mv", "tS", &["--target-directory", "--suffix"]),
    ("rm", "", &[]),
    ("rmdir", "", &[]),
    ("tee", "", &[]),
];

// ------------------------------------------------------------------------------------------------ typy powłoki

/// Jedno słowo polecenia: części (`u` bez cudzysłowu, `d` w cudzysłowie, `s` dosłownie, `x` podstawienie).
#[derive(Clone, Debug, Default)]
pub struct Slowo {
    pub czesci: Vec<(char, String)>,
}

impl Slowo {
    pub fn surowe(&self) -> String {
        self.czesci.iter().map(|(_, t)| t.as_str()).collect()
    }

    pub fn zwykle(&self) -> Option<String> {
        if self.czesci.iter().any(|(r, _)| *r == 'x') {
            return None;
        }
        Some(self.czesci.iter().map(|(_, t)| t.as_str()).collect())
    }
}

/// Proste polecenie po rozbiorze powłoki.
#[derive(Clone, Debug, Default)]
pub struct Polecenie {
    pub slowa: Vec<Slowo>,
    pub przekierowania: Vec<(String, Slowo)>,
    pub lacznik: String,
    pub heredoki: Vec<String>,
}

/// Jedno słowo po rozwinięciu (wariant klamer to osobny argument, jak w bash).
#[derive(Clone, Debug, Default)]
pub struct Arg {
    pub tekst: Option<String>,
    pub pokaz: String,
}

impl Arg {
    pub fn plaski(&self) -> Option<String> {
        self.tekst.as_ref().map(|t| {
            t.chars()
                .map(|ch| odglob_znak(ch).unwrap_or(ch))
                .collect()
        })
    }
}

/// Wynik analizy jednego polecenia terminala.
#[derive(Clone, Debug)]
pub struct Analiza {
    pub cele: Vec<(String, Option<Vec<String>>)>,
    pub inne: Vec<String>,
    pub nieznane: bool,
    pub tylko_odczyt: bool,
}

impl Default for Analiza {
    fn default() -> Self {
        Self {
            cele: Vec::new(),
            inne: Vec::new(),
            nieznane: false,
            tylko_odczyt: true,
        }
    }
}

pub type Zmienne = HashMap<String, Option<String>>;

// ------------------------------------------------------------------------------------------------ znaki i liczby

pub fn glob_znak(c: char) -> Option<char> {
    GLOB.iter().find(|(a, _)| *a == c).map(|(_, b)| *b)
}

pub fn odglob_znak(c: char) -> Option<char> {
    ODGLOB.iter().find(|(a, _)| *a == c).map(|(_, b)| *b)
}

const ND_ZERA: [u32; 71] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6,
    0x0D66, 0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80,
    0x1A90, 0x1B50, 0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0,
    0xFF10, 0x104A0, 0x10D30, 0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0,
    0x11650, 0x116C0, 0x116D0, 0x11730, 0x118E0, 0x11950, 0x11BF0, 0x11C50, 0x11D50, 0x11DA0, 0x11F50,
    0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE, 0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1,
    0x1E950, 0x1FBF0,
];

const DODATKOWE_CYFRY: [(u32, u32); 20] = [
    (0x00B2, 0x00B3),
    (0x00B9, 0x00B9),
    (0x1369, 0x1371),
    (0x19DA, 0x19DA),
    (0x2070, 0x2070),
    (0x2074, 0x2079),
    (0x2080, 0x2089),
    (0x2460, 0x2468),
    (0x2474, 0x247C),
    (0x2488, 0x2490),
    (0x24EA, 0x24EA),
    (0x24F5, 0x24FD),
    (0x24FF, 0x24FF),
    (0x2776, 0x277E),
    (0x2780, 0x2788),
    (0x278A, 0x2792),
    (0x10A40, 0x10A43),
    (0x10E60, 0x10E68),
    (0x11052, 0x1105A),
    (0x1F100, 0x1F10A),
];

fn cyfra_nd(c: char) -> Option<u8> {
    let cp = c as u32;
    for &zero in &ND_ZERA {
        if cp >= zero && cp < zero + 10 {
            return Some((cp - zero) as u8);
        }
    }
    None
}

fn py_isdigit(c: char) -> bool {
    if cyfra_nd(c).is_some() {
        return true;
    }
    let cp = c as u32;
    DODATKOWE_CYFRY.iter().any(|&(a, b)| cp >= a && cp <= b)
}

fn py_isdigit_string(s: &str) -> bool {
    !s.is_empty() && s.chars().all(py_isdigit)
}

fn py_isalnum(c: char) -> bool {
    c.is_alphanumeric() || py_isdigit(c)
}

fn zaczyna(t: &[char], i: usize, s: &str) -> bool {
    let mut k = i;
    for c in s.chars() {
        if k >= t.len() || t[k] != c {
            return false;
        }
        k += 1;
    }
    true
}

fn znajdz_znak(t: &[char], start: usize, znak: char) -> Option<usize> {
    if start >= t.len() {
        return None;
    }
    t[start..].iter().position(|&c| c == znak).map(|p| p + start)
}

fn podciag(t: &[char], od: usize, do_: usize) -> String {
    let od = od.min(t.len());
    let do_ = do_.min(t.len());
    if od >= do_ {
        String::new()
    } else {
        t[od..do_].iter().collect()
    }
}

fn przyciagnij_znaki(s: &str, limit: usize) -> String {
    s.chars().take(limit).collect()
}

// ------------------------------------------------------------------------------------------------ powłoka: rozbiór

fn koniec_nawiasu(t: &[char], mut i: usize) -> Option<usize> {
    let mut gl = 1usize;
    let n = t.len();
    while i < n {
        let c = t[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if c == '\'' {
            let j = znajdz_znak(t, i + 1, '\'')?;
            i = j + 1;
            continue;
        }
        if c == '"' {
            i += 1;
            while i < n && t[i] != '"' {
                i += if t[i] == '\\' { 2 } else { 1 };
            }
            i += 1;
            continue;
        }
        if c == '(' {
            gl += 1;
        } else if c == ')' {
            gl -= 1;
            if gl == 0 {
                return Some(i);
            }
        }
        i += 1;
    }
    None
}

fn koniec_backticku(t: &[char], mut i: usize) -> Option<usize> {
    let n = t.len();
    while i < n {
        if t[i] == '\\' {
            i += 2;
            continue;
        }
        if t[i] == '`' {
            return Some(i);
        }
        i += 1;
    }
    None
}

#[derive(Clone, Copy, Debug)]
enum WlascicielHeredoku {
    Biez,
    Polecenie(usize),
    Utracony,
}

#[derive(Clone, Debug)]
struct Heredok {
    ogr: String,
    bez_tabow: bool,
    cytowany: bool,
    wlasciciel: WlascicielHeredoku,
}

struct Rozbieracz {
    tekst: Vec<char>,
    polecenia: Vec<Polecenie>,
    biez: Polecenie,
    czesci: Vec<(char, String)>,
    w_slowie: bool,
    oczekuje: Option<&'static str>,
    zlozone: bool,
    heredoki: Vec<Heredok>,
}

impl Rozbieracz {
    fn dodaj(&mut self, rodzaj: char, t: &str) {
        if let Some((r, tekst)) = self.czesci.last_mut() {
            if *r == rodzaj && rodzaj != 'x' {
                tekst.push_str(t);
                self.w_slowie = true;
                return;
            }
        }
        self.czesci.push((rodzaj, t.to_string()));
        self.w_slowie = true;
    }

    fn dodaj_znak(&mut self, rodzaj: char, c: char) {
        if let Some((r, tekst)) = self.czesci.last_mut() {
            if *r == rodzaj && rodzaj != 'x' {
                tekst.push(c);
                self.w_slowie = true;
                return;
            }
        }
        let mut s = String::new();
        s.push(c);
        self.czesci.push((rodzaj, s));
        self.w_slowie = true;
    }

    fn zamknij_slowo(&mut self) {
        if !self.w_slowie {
            return;
        }
        let slowo = Slowo {
            czesci: std::mem::take(&mut self.czesci),
        };
        self.w_slowie = false;
        let op = self.oczekuje.take();
        if let Some(op) = op {
            if op == "<<" || op == "<<-" {
                let cytowany = slowo.czesci.iter().any(|(r, _)| *r == 's' || *r == 'd');
                let ogr = slowo.surowe();
                self.heredoki.push(Heredok {
                    ogr,
                    bez_tabow: op == "<<-",
                    cytowany,
                    wlasciciel: WlascicielHeredoku::Biez,
                });
            } else {
                self.biez.przekierowania.push((op.to_string(), slowo));
            }
        } else {
            self.biez.slowa.push(slowo);
        }
    }

    fn zamknij_polecenie(&mut self, lacznik: &str) -> Result<(), String> {
        self.zamknij_slowo();
        if self.oczekuje.is_some() {
            return Err("przekierowanie bez celu".to_string());
        }
        if !self.biez.slowa.is_empty() || !self.biez.przekierowania.is_empty() {
            self.biez.lacznik = lacznik.to_string();
            let cmd = std::mem::take(&mut self.biez);
            self.polecenia.push(cmd);
            let idx = self.polecenia.len() - 1;
            for h in &mut self.heredoki {
                if matches!(h.wlasciciel, WlascicielHeredoku::Biez) {
                    h.wlasciciel = WlascicielHeredoku::Polecenie(idx);
                }
            }
        } else {
            self.biez = Polecenie::default();
            for h in &mut self.heredoki {
                if matches!(h.wlasciciel, WlascicielHeredoku::Biez) {
                    h.wlasciciel = WlascicielHeredoku::Utracony;
                }
            }
        }
        Ok(())
    }

    fn podwojny(&mut self, mut i: usize) -> Result<usize, String> {
        let n = self.tekst.len();
        let mut bufor = String::new();
        while i < n {
            let c = self.tekst[i];
            if c == '"' {
                if !bufor.is_empty() {
                    let b = std::mem::take(&mut bufor);
                    self.dodaj('d', &b);
                }
                self.dodaj('d', "");
                return Ok(i + 1);
            }
            if c == '\\' && i + 1 < n {
                let nx = self.tekst[i + 1];
                if nx == '\n' {
                    i += 2;
                    continue;
                }
                if nx == '$' || nx == '`' || nx == '"' || nx == '\\' {
                    if !bufor.is_empty() {
                        let b = std::mem::take(&mut bufor);
                        self.dodaj('d', &b);
                    }
                    self.dodaj_znak('s', nx);
                    i += 2;
                    continue;
                }
            }
            if c == '`' {
                if !bufor.is_empty() {
                    let b = std::mem::take(&mut bufor);
                    self.dodaj('d', &b);
                }
                let Some(j) = koniec_backticku(&self.tekst, i + 1) else {
                    return Err("niezamknięty `".to_string());
                };
                let s = podciag(&self.tekst, i, j + 1);
                self.dodaj('x', &s);
                self.zlozone = true;
                i = j + 1;
                continue;
            }
            if c == '$' && zaczyna(&self.tekst, i, "$(") {
                if !bufor.is_empty() {
                    let b = std::mem::take(&mut bufor);
                    self.dodaj('d', &b);
                }
                let Some(j) = koniec_nawiasu(&self.tekst, i + 2) else {
                    return Err("niezamknięte $(".to_string());
                };
                let s = podciag(&self.tekst, i, j + 1);
                self.dodaj('x', &s);
                self.zlozone = true;
                i = j + 1;
                continue;
            }
            bufor.push(c);
            i += 1;
        }
        Err("niezamknięty cudzysłów".to_string())
    }

    fn wczytaj_heredoki(&mut self, mut i: usize) -> usize {
        let specy = std::mem::take(&mut self.heredoki);
        let n = self.tekst.len();
        for spec in specy {
            let mut linie: Vec<String> = Vec::new();
            while i < n {
                let j = znajdz_znak(&self.tekst, i, '\n');
                let koniec = j.unwrap_or(n);
                let linia_raw = podciag(&self.tekst, i, koniec);
                i = if j.is_some() { koniec + 1 } else { n };
                let linia = linia_raw.trim_end_matches('\r').to_string();
                let porownywana = if spec.bez_tabow {
                    linia.trim_start_matches('\t')
                } else {
                    linia.as_str()
                };
                if porownywana == spec.ogr {
                    break;
                }
                if !spec.cytowany && (linia.contains("$(") || linia.contains('`')) {
                    self.zlozone = true;
                }
                let zapisywana = if spec.bez_tabow {
                    linia.trim_start_matches('\t').to_string()
                } else {
                    linia
                };
                linie.push(zapisywana);
            }
            let tresc = linie.join("\n");
            if let WlascicielHeredoku::Polecenie(idx) = spec.wlasciciel {
                if let Some(cmd) = self.polecenia.get_mut(idx) {
                    cmd.heredoki.push(tresc);
                }
            }
        }
        i
    }

    fn uruchom(mut self) -> Result<(Vec<Polecenie>, bool), String> {
        let n = self.tekst.len();
        let mut i = 0usize;
        while i < n {
            let c = self.tekst[i];
            if c == '\\' {
                if i + 1 < n && self.tekst[i + 1] == '\n' {
                    i += 2;
                } else if i + 1 < n {
                    let nx = self.tekst[i + 1];
                    self.dodaj_znak('s', nx);
                    i += 2;
                } else {
                    i += 1;
                }
                continue;
            }
            if c == '\'' {
                let Some(j) = znajdz_znak(&self.tekst, i + 1, '\'') else {
                    return Err("niezamknięty cudzysłów".to_string());
                };
                let s = podciag(&self.tekst, i + 1, j);
                self.dodaj('s', &s);
                i = j + 1;
                continue;
            }
            if c == '"' {
                i = self.podwojny(i + 1)?;
                continue;
            }
            if c == '`' {
                let Some(j) = koniec_backticku(&self.tekst, i + 1) else {
                    return Err("niezamknięty `".to_string());
                };
                let s = podciag(&self.tekst, i, j + 1);
                self.dodaj('x', &s);
                self.zlozone = true;
                i = j + 1;
                continue;
            }
            if c == '$' {
                if zaczyna(&self.tekst, i, "$(") {
                    let Some(j) = koniec_nawiasu(&self.tekst, i + 2) else {
                        return Err("niezamknięte $(".to_string());
                    };
                    let s = podciag(&self.tekst, i, j + 1);
                    self.dodaj('x', &s);
                    self.zlozone = true;
                    i = j + 1;
                    continue;
                }
                if zaczyna(&self.tekst, i, "$'") || zaczyna(&self.tekst, i, "$\"") {
                    let q = self.tekst[i + 1];
                    let mut j = i + 2;
                    while j < n && self.tekst[j] != q {
                        j += if self.tekst[j] == '\\' { 2 } else { 1 };
                    }
                    if j >= n {
                        return Err("niezamknięty cudzysłów".to_string());
                    }
                    let s = podciag(&self.tekst, i, j + 1);
                    self.dodaj('x', &s);
                    self.zlozone = true;
                    i = j + 1;
                    continue;
                }
                self.dodaj_znak('u', '$');
                i += 1;
                continue;
            }
            if c == '#' && !self.w_slowie {
                let j = znajdz_znak(&self.tekst, i, '\n');
                i = j.unwrap_or(n);
                continue;
            }
            if c == ' ' || c == '\t' || c == '\r' {
                self.zamknij_slowo();
                i += 1;
                continue;
            }
            if c == '\n' {
                self.zamknij_polecenie("\n")?;
                i += 1;
                if !self.heredoki.is_empty() {
                    i = self.wczytaj_heredoki(i);
                }
                continue;
            }
            if (c == '<' || c == '>') && i + 1 < n && self.tekst[i + 1] == '(' {
                let Some(j) = koniec_nawiasu(&self.tekst, i + 2) else {
                    return Err("niezamknięte <(".to_string());
                };
                self.zamknij_slowo();
                let s = podciag(&self.tekst, i, j + 1);
                self.dodaj('x', &s);
                self.zlozone = true;
                i = j + 1;
                continue;
            }
            if c == '<' || c == '>' || c == '&' {
                let op = PRZEKIEROWANIA
                    .iter()
                    .find(|o| zaczyna(&self.tekst, i, o))
                    .copied();
                if let Some(op) = op {
                    let deskryptor = self.w_slowie
                        && self.czesci.len() == 1
                        && self.czesci[0].0 == 'u'
                        && py_isdigit_string(&self.czesci[0].1);
                    if deskryptor {
                        self.czesci.clear();
                        self.w_slowie = false;
                    } else {
                        self.zamknij_slowo();
                    }
                    if self.oczekuje.is_some() {
                        return Err("dwa przekierowania".to_string());
                    }
                    self.oczekuje = Some(op);
                    i += op.len();
                    continue;
                }
            }
            let sep = SEPARATORY
                .iter()
                .find(|s| zaczyna(&self.tekst, i, s))
                .copied();
            if let Some(sep) = sep {
                if sep == "(" || sep == ")" {
                    self.zlozone = true;
                }
                let lacznik = if sep == "(" || sep == ")" || sep == ";;" {
                    ";"
                } else {
                    sep
                };
                self.zamknij_polecenie(lacznik)?;
                i += sep.len();
                continue;
            }
            self.dodaj_znak('u', c);
            i += 1;
        }
        self.zamknij_polecenie("")?;
        Ok((self.polecenia, self.zlozone))
    }
}

/// Rozbiór polecenia powłoki na (proste polecenia, złożone).
pub fn rozbierz(tekst: &str) -> Result<(Vec<Polecenie>, bool), String> {
    let r = Rozbieracz {
        tekst: tekst.chars().collect(),
        polecenia: Vec::new(),
        biez: Polecenie::default(),
        czesci: Vec::new(),
        w_slowie: false,
        oczekuje: None,
        zlozone: false,
        heredoki: Vec::new(),
    };
    r.uruchom()
}
