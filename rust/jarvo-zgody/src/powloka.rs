//! Powłoka zgód: rozbiór polecenia, rozwinięcie, klasyfikacja i analiza terminala
//! (`zgody/plugin/__init__.py`, wiersze 872-1865 i stałe z początku pliku). Bez Pythona i PyO3.

use std::cmp::Ordering;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use regex::Regex;

use jarvo_fundament::system;

use crate::kasowanie::{self, Kasowanie};
use crate::kontekst::maskuj;
use crate::sciezki::{realna, z_msys};

mod windows;

// ------------------------------------------------------------------------------------------------ stałe z początku pliku

pub(crate) const NAZWA: &str = "jarvo-zgody";
pub(crate) const TRYBY: [&str; 4] = ["pytaj", "projekt", "auto", "pelny"];
pub(crate) const DOMYSLNY_TRYB: &str = "auto";
pub(crate) const ZMIENNA_TRYBU: &str = "JARVO_TRYB_ZGOD";
pub(crate) const ZMIENNA_FOLDERU: &str = "JARVO_FOLDER_PROJEKTU";

pub(crate) const WINDOWS: bool = cfg!(windows);
pub(crate) const MACOS: bool = cfg!(target_os = "macos");

pub(crate) const OBSLUGIWANE: &[&str] = &[
    "write_file",
    "patch",
    "terminal",
    "execute_code",
    "browser_exec",
    "process_manage",
    "cronjob_manage",
];
pub(crate) static POLE_KODU: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("terminal", "command");
    m.insert("execute_code", "code");
    m.insert("browser_exec", "code");
    m.insert("process_manage", "data");
    m
});
pub(crate) const KOD_PYTHONA: &[&str] = &["execute_code", "browser_exec"];
pub(crate) const PROCESY_ODCZYT: &[&str] = &["list", "poll", "log", "wait"];
pub(crate) const RUTYNY_ODCZYT: &[&str] = &["list"];
pub(crate) const NARZEDZIA_EKRANU: &[&str] = &["computer_use", "komputer", "pulpit"];
pub(crate) const TELEFON: &str = "phone";
pub(crate) const TELEFON_POTWIERDZENIA: &[&str] = &["mcp__phone__act", "mcp__phone__batch"];
pub(crate) const NIE: &[&str] = &["", "false", "0", "no", "off", "none", "null", "nie"];

pub(crate) const WZOR_PLATNOSC: &str = r#"(?i)(?<!\w)(?:kup(?:uj[eę])?|zap[lł]a[cć]|p[lł]ac[eę]|p[lł]atno[sś][cć]|zam[oó]w(?:ienie)?|zamawiam|blik|przelew|do[lł]aduj|subskrybuj|wykup|buy|purchase|pay|check ?out|place (?:your )?order|subscribe|top ?up|usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account)(?!\w)"#;
pub(crate) static PLATNOSC: LazyLock<FancyRegex> = LazyLock::new(|| FancyRegex::new(WZOR_PLATNOSC).expect("wzór płatności"));

pub(crate) const CHRONIONE_KATALOGI: &[&str] = &[".git", ".vscode", ".idea", ".claude", ".hermes"];
pub(crate) const CHRONIONE_PLIKI: &[&str] = &[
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
pub(crate) const PLIKI_INSTRUKCJI: &[&str] = &["agents.md", "claude.md", "soul.md", ".cursorrules"];
pub(crate) const NAZWA_KONFIGU: &str = "config.yaml";
pub(crate) const ROBOCZE_PROFILU: &[&str] = &[
    "cache",
    "home",
    "workspace",
    "plans",
    "sandboxes",
    "audio_cache",
    "image_cache",
];
pub(crate) const KOD_FLOTY_PROFILU: [(&str, &str); 6] = [
    ("skills", "zainstalowane skille"),
    ("plugins", "wtyczki"),
    ("hooks", "haki bramy"),
    ("scripts", "skrypty floty"),
    ("SOUL.md", "instrukcja agenta"),
    ("mcp.json", "serwery MCP"),
];
pub(crate) const ZLECENIE_FLOTY: &str = "DLA-CLAUDE.md";
pub(crate) const KOD_FLOTY: &str = "kod floty";
pub(crate) const HERMES_CZEKA: &str = "zapis, o który Hermes pyta człowieka";
pub(crate) const SMART_LIMIT_S: f64 = 20.0;

pub(crate) const WZOR_NAGRYWANIE_EKRANU: &str = r#"(?is)\b(?:ffmpeg|avconv)(?:\.exe)?\b.*?-f[\s"',]*(?:x11grab|gdigrab|avfoundation|kmsgrab|fbdev)\b|\b(?:ddagrab|ximagesrc|wf-recorder|recordmydesktop|byzanz-record|simplescreenrecorder|vokoscreen(?:ng)?|kazam)\b"#;
pub(crate) static NAGRYWANIE_EKRANU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_NAGRYWANIE_EKRANU).expect("wzór nagrywania ekranu"));
pub(crate) const NAGRAJ: &str = "$HERMES_HOME/skills/ekran/praca-na-ekranie/scripts/nagraj.py";

pub(crate) static KONTEKSTY: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
    let mut m = HashMap::new();
    m.insert("kanban", "karta kanbana");
    m.insert("cron", "rutyna (cron)");
    m.insert("q", "jednorazowe zapytanie (-q)");
    m.insert("podagent", "podagent (delegate_task)");
    m.insert("webhook", "webhook");
    m.insert("brak", "sesja bez człowieka");
    m
});
pub(crate) static OPISY_TRYBOW: LazyLock<HashMap<&'static str, &'static str>> = LazyLock::new(|| {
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

pub(crate) const MAX_POLECENIA: usize = 100_000;
pub(crate) const MAX_WARIANTOW: usize = 64;
pub(crate) const MAX_DOPASOWAN: usize = 100;

// ------------------------------------------------------------------------------------------------ stałe powłoki

pub(crate) const URZADZENIA_PUSTE: &[&str] = &[
    "/dev/null",
    "/dev/stdout",
    "/dev/stderr",
    "/dev/tty",
    "/dev/fd/1",
    "/dev/fd/2",
];

pub(crate) const SEPARATORY: [&str; 9] = ["&&", "||", ";;", "|&", ";", "|", "&", "(", ")"];
pub(crate) const PRZEKIEROWANIA: [&str; 12] = ["&>>", "&>", "<<<", "<<-", "<<", "<>", "<&", ">>", ">|", ">&", "<", ">"];
pub(crate) const ZAPISUJACE: &[&str] = &[">", ">>", ">|", "&>", "&>>", ">&", "<>"];

pub(crate) const WZOR_NAZWA_ZM: &str = r"[A-Za-z_][A-Za-z0-9_]*";
pub(crate) static NAZWA_ZM: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_NAZWA_ZM).expect("wzór nazwy zmiennej"));
pub(crate) const GLOB: [(char, char); 3] = [('*', '\u{e000}'), ('?', '\u{e001}'), ('[', '\u{e002}')];
pub(crate) const ODGLOB: [(char, char); 3] = [('\u{e000}', '*'), ('\u{e001}', '?'), ('\u{e002}', '[')];
/// Przecinek poza cudzysłowem w kodzie cmd i PowerShella: rozdziela cele, a ten w cudzysłowie należy do nazwy.
pub(crate) const PRZECINEK: char = '\u{e003}';
pub(crate) const WZOR_PRZYPISANIE: &str = r"^([A-Za-z_][A-Za-z0-9_]*)\+?=";
pub(crate) static PRZYPISANIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_PRZYPISANIE).expect("wzór przypisania"));
pub(crate) const WZOR_ZMIENNE_ZNANE: &str = r"^(?:HERMES_\w+|JARVO_\w+|TERMINAL_CWD)\n?$";
pub(crate) static ZMIENNE_ZNANE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_ZMIENNE_ZNANE).expect("wzór znanych zmiennych"));
pub(crate) const WZOR_ZMIENNE_GROZNE: &str = r"(?i)^(?:PATH|LD_\w*|DYLD_\w*|BASH_ENV|ENV|SHELLOPTS|BASHOPTS|IFS|CDPATH|GLOBIGNORE|PS4|PROMPT_COMMAND|LESS\w*|PAGER|MANPAGER|MANOPT|GIT_\w*|EDITOR|VISUAL|PYTHON\w*|NODE_\w*|NPM_CONFIG_\w*|PERL\w*|RUBY\w*|HOME|USERPROFILE|XDG_CONFIG_\w*|GCONV_PATH|LOCPATH|SSH_ASKPASS|SUDO_ASKPASS|BROWSER|TERMINFO\w*|INPUTRC|ZDOTDIR|COMSPEC|PATHEXT|MSYS\w*|CYGWIN)\n?$";
pub(crate) static ZMIENNE_GROZNE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(WZOR_ZMIENNE_GROZNE).expect("wzór groźnych zmiennych"));

pub(crate) const ODCZYT: &[&str] = &[
    "ls",
    "dir",
    "vdir",
    "cat",
    "tac",
    "head",
    "tail",
    "wc",
    "grep",
    "egrep",
    "fgrep",
    "file",
    "stat",
    "du",
    "df",
    "pwd",
    "echo",
    "printf",
    "which",
    "whereis",
    "type",
    "true",
    "false",
    ":",
    "test",
    "[",
    "[[",
    "whoami",
    "id",
    "uname",
    "printenv",
    "basename",
    "dirname",
    "realpath",
    "readlink",
    "cut",
    "tr",
    "nl",
    "column",
    "sleep",
    "diff",
    "cmp",
    "comm",
    "md5sum",
    "sha1sum",
    "sha256sum",
    "sha512sum",
    "cksum",
    "b2sum",
    "tree",
    "jq",
    "less",
    "more",
    "ps",
    "seq",
    "od",
    "strings",
    "nproc",
    "cygpath",
    "where",
    "tasklist",
    "locale",
    "exit",
    "return",
    "wait",
    "jobs",
    "help",
    "rev",
    "fold",
    "fmt",
    "expand",
    "unexpand",
    "join",
    "paste",
    "numfmt",
    "uptime",
    "free",
    "groups",
];
pub(crate) const ODCZYT_ZAKAZANE_OPCJE: [(&str, &str, &[&str]); 3] = [
    ("tree", "o", &["--output"]),
    ("file", "C", &["--compile"]),
    ("less", "oO", &["--log-file", "--LOG-FILE"]),
];
pub(crate) const PLIKOWE: &[&str] = &["mkdir", "touch", "cp", "mv", "rm", "rmdir", "tee"];
pub(crate) const STAN_POWLOKI: &[&str] = &[
    "export", "unset", "set", "shopt", "declare", "typeset", "local", "readonly", "umask",
];
pub(crate) const KLUCZOWE: &[&str] = &[
    "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done", "case", "esac", "select", "function",
    "time", "!", "coproc", "]]", "in",
];
pub(crate) const NAGLOWKI: &[&str] = &["for", "select", "case", "function"];
pub(crate) const GIT_ODCZYT: &[&str] = &[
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
pub(crate) const GIT_BRANCH_ODCZYT: &[&str] = &[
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
pub(crate) const FIND_ZAPIS: &[&str] = &[
    "-delete", "-exec", "-execdir", "-ok", "-okdir", "-fprint", "-fprint0", "-fprintf", "-fls",
];
pub(crate) const WERSJA: &[&str] = &["--version", "-V", "-v", "--help", "-h"];
pub(crate) const OPCJE_Z_WARTOSCIA: [(&str, &str, &[&str]); 7] = [
    ("mkdir", "m", &["--mode"]),
    ("touch", "dtr", &["--date", "--reference", "--time"]),
    ("cp", "tS", &["--target-directory", "--suffix"]),
    ("mv", "tS", &["--target-directory", "--suffix"]),
    ("rm", "", &[]),
    ("rmdir", "", &[]),
    ("tee", "", &[]),
];

// ------------------------------------------------------------------------------------------------ typy powłoki

/// Jedno słowo polecenia: części (`u` bez cudzysłowu, `d` w cudzysłowie, `s` dosłownie, `x` podstawienie,
/// `,` przecinek listy).
#[derive(Clone, Debug, Default)]
pub struct Slowo {
    pub czesci: Vec<(char, String)>,
}

impl Slowo {
    pub fn surowe(&self) -> String {
        self.czesci.iter().map(|(_, t)| t.as_str()).collect()
    }

    pub(crate) fn zwykle(&self) -> Option<String> {
        if self.czesci.iter().any(|(r, _)| *r == 'x') {
            return None;
        }
        Some(self.czesci.iter().map(|(_, t)| t.as_str()).collect())
    }
}

/// Język, w którym napisany jest kod: ten sam wyraz znaczy w nich co innego (`ri` to w PowerShellu `Remove-Item`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Jezyk {
    #[default]
    Powloka,
    Cmd,
    PowerShell,
}

/// Proste polecenie po rozbiorze powłoki.
#[derive(Clone, Debug, Default)]
pub struct Polecenie {
    pub slowa: Vec<Slowo>,
    pub przekierowania: Vec<(String, Slowo)>,
    pub lacznik: String,
    pub heredoki: Vec<String>,
    pub jezyk: Jezyk,
}

/// Jedno słowo po rozwinięciu (wariant klamer to osobny argument, jak w bash).
#[derive(Clone, Debug, Default)]
pub(crate) struct Arg {
    pub tekst: Option<String>,
    pub pokaz: String,
}

impl Arg {
    pub(crate) fn plaski(&self) -> Option<String> {
        self.tekst
            .as_ref()
            .map(|t| t.chars().map(|ch| odglob_znak(ch).unwrap_or(ch)).collect())
    }
}

/// Wynik analizy jednego polecenia terminala.
#[derive(Clone, Debug)]
pub(crate) struct Analiza {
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

pub(crate) type Zmienne = HashMap<String, Option<String>>;

// ------------------------------------------------------------------------------------------------ znaki i liczby

pub(crate) fn glob_znak(c: char) -> Option<char> {
    for &(a, b) in GLOB.iter() {
        if a == c {
            return Some(b);
        }
    }
    None
}

pub(crate) fn odglob_znak(c: char) -> Option<char> {
    if c == PRZECINEK {
        return Some(',');
    }
    for &(a, b) in ODGLOB.iter() {
        if a == c {
            return Some(b);
        }
    }
    None
}

const ND_ZERA: [u32; 71] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66, 0x0DE6,
    0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50, 0x1BB0, 0x1C40,
    0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10, 0x104A0, 0x10D30, 0x10D40, 0x11066,
    0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0, 0x116D0, 0x11730, 0x118E0, 0x11950,
    0x11BF0, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16130, 0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE,
    0x1E140, 0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950, 0x1FBF0,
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
    for (k, c) in (i..).zip(s.chars()) {
        if k >= t.len() || t[k] != c {
            return false;
        }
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
    fn nowy(tekst: &str) -> Self {
        Self {
            tekst: tekst.chars().collect(),
            polecenia: Vec::new(),
            biez: Polecenie::default(),
            czesci: Vec::new(),
            w_slowie: false,
            oczekuje: None,
            zlozone: false,
            heredoki: Vec::new(),
        }
    }

    fn dodaj(&mut self, rodzaj: char, t: &str) {
        if let Some((r, tekst)) = self.czesci.last_mut()
            && *r == rodzaj
            && rodzaj != 'x'
        {
            tekst.push_str(t);
            self.w_slowie = true;
            return;
        }
        self.czesci.push((rodzaj, t.to_string()));
        self.w_slowie = true;
    }

    fn dodaj_znak(&mut self, rodzaj: char, c: char) {
        if let Some((r, tekst)) = self.czesci.last_mut()
            && *r == rodzaj
            && rodzaj != 'x'
        {
            tekst.push(c);
            self.w_slowie = true;
            return;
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
                if porownywana == spec.ogr.as_str() {
                    break;
                }
                if !spec.cytowany && (linia.contains("$(") || linia.contains('`')) {
                    self.zlozone = true;
                }
                let zapisywana = if spec.bez_tabow {
                    linia.trim_start_matches('\t').to_string()
                } else {
                    linia.clone()
                };
                linie.push(zapisywana);
            }
            let tresc = linie.join("\n");
            if let WlascicielHeredoku::Polecenie(idx) = spec.wlasciciel
                && let Some(cmd) = self.polecenia.get_mut(idx)
            {
                cmd.heredoki.push(tresc);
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
                let mut op: Option<&'static str> = None;
                for &o in PRZEKIEROWANIA.iter() {
                    if zaczyna(&self.tekst, i, o) {
                        op = Some(o);
                        break;
                    }
                }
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
            let mut sep: Option<&'static str> = None;
            for &s in SEPARATORY.iter() {
                if zaczyna(&self.tekst, i, s) {
                    sep = Some(s);
                    break;
                }
            }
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
    Rozbieracz::nowy(tekst).uruchom()
}

// ------------------------------------------------------------------------------------------------ liczby w klamrach

#[derive(Clone, Debug, PartialEq, Eq)]
struct DuzaLiczba {
    neg: bool,
    cyfry: Vec<u8>,
}

impl DuzaLiczba {
    fn zero() -> Self {
        Self {
            neg: false,
            cyfry: Vec::new(),
        }
    }

    fn z_cyfr(neg: bool, cyfry: Vec<u8>) -> Self {
        let start = cyfry.iter().position(|&d| d != 0).unwrap_or(cyfry.len());
        let cyfry = cyfry[start..].to_vec();
        if cyfry.is_empty() {
            Self::zero()
        } else {
            Self { neg, cyfry }
        }
    }

    fn is_zero(&self) -> bool {
        self.cyfry.is_empty()
    }

    fn abs_value(&self) -> Self {
        Self {
            neg: false,
            cyfry: self.cyfry.clone(),
        }
    }

    fn cmp_abs(&self, other: &Self) -> Ordering {
        if self.cyfry.len() != other.cyfry.len() {
            return self.cyfry.len().cmp(&other.cyfry.len());
        }
        self.cyfry.cmp(&other.cyfry)
    }

    fn cmp(&self, other: &Self) -> Ordering {
        if self.is_zero() && other.is_zero() {
            return Ordering::Equal;
        }
        if self.neg != other.neg {
            return if self.neg { Ordering::Less } else { Ordering::Greater };
        }
        let c = self.cmp_abs(other);
        if self.neg { c.reverse() } else { c }
    }

    fn add_abs(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut wynik = Vec::new();
        let mut ia = a.len() as isize - 1;
        let mut ib = b.len() as isize - 1;
        let mut carry = 0u8;
        while ia >= 0 || ib >= 0 || carry > 0 {
            let mut suma = carry;
            if ia >= 0 {
                suma += a[ia as usize];
                ia -= 1;
            }
            if ib >= 0 {
                suma += b[ib as usize];
                ib -= 1;
            }
            wynik.push(suma % 10);
            carry = suma / 10;
        }
        wynik.reverse();
        wynik
    }

    fn sub_abs(a: &[u8], b: &[u8]) -> Vec<u8> {
        let mut wynik = Vec::new();
        let mut ia = a.len() as isize - 1;
        let mut ib = b.len() as isize - 1;
        let mut borrow = 0i8;
        while ia >= 0 {
            let mut roz = a[ia as usize] as i8 - borrow;
            if ib >= 0 {
                roz -= b[ib as usize] as i8;
                ib -= 1;
            }
            if roz < 0 {
                roz += 10;
                borrow = 1;
            } else {
                borrow = 0;
            }
            wynik.push(roz as u8);
            ia -= 1;
        }
        wynik.reverse();
        let start = wynik.iter().position(|&d| d != 0).unwrap_or(wynik.len());
        wynik[start..].to_vec()
    }

    fn add_signed(&self, other: &Self) -> Self {
        if self.is_zero() {
            return other.clone();
        }
        if other.is_zero() {
            return self.clone();
        }
        if self.neg == other.neg {
            let d = Self::add_abs(&self.cyfry, &other.cyfry);
            Self::z_cyfr(self.neg, d)
        } else {
            match self.cmp_abs(other) {
                Ordering::Equal => Self::zero(),
                Ordering::Greater => {
                    let d = Self::sub_abs(&self.cyfry, &other.cyfry);
                    Self::z_cyfr(self.neg, d)
                }
                Ordering::Less => {
                    let d = Self::sub_abs(&other.cyfry, &self.cyfry);
                    Self::z_cyfr(other.neg, d)
                }
            }
        }
    }

    fn sub_signed(&self, other: &Self) -> Self {
        let mut o = other.clone();
        if !o.is_zero() {
            o.neg = !o.neg;
        }
        self.add_signed(&o)
    }

    fn mul_small(&self, n: u32) -> Self {
        if self.is_zero() || n == 0 {
            return Self::zero();
        }
        let mut wynik = Vec::new();
        let mut carry = 0u32;
        for &d in self.cyfry.iter().rev() {
            let il = d as u32 * n + carry;
            wynik.push((il % 10) as u8);
            carry = il / 10;
        }
        while carry > 0 {
            wynik.push((carry % 10) as u8);
            carry /= 10;
        }
        wynik.reverse();
        Self::z_cyfr(self.neg, wynik)
    }

    fn to_decimal(&self) -> String {
        if self.is_zero() {
            return "0".to_string();
        }
        let mut s = String::new();
        if self.neg {
            s.push('-');
        }
        for &d in &self.cyfry {
            s.push((b'0' + d) as char);
        }
        s
    }
}

fn parsuj_liczbe(znaki: &[char], i: &mut usize) -> Option<DuzaLiczba> {
    let neg = znaki.get(*i) == Some(&'-');
    if matches!(znaki.get(*i), Some('-' | '+')) {
        *i += 1;
    }
    let pocz = *i;
    while *i < znaki.len() && cyfra_nd(znaki[*i]).is_some() {
        *i += 1;
    }
    if *i == pocz {
        return None;
    }
    let cyfry: Vec<u8> = znaki[pocz..*i].iter().map(|&c| cyfra_nd(c).unwrap()).collect();
    Some(DuzaLiczba::z_cyfr(neg, cyfry))
}

fn parsuj_sekwencje_liczbowa(s: &str) -> Option<(DuzaLiczba, DuzaLiczba, DuzaLiczba)> {
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    let a = parsuj_liczbe(&znaki, &mut i)?;
    if i + 2 > znaki.len() || znaki[i] != '.' || znaki[i + 1] != '.' {
        return None;
    }
    i += 2;
    let b = parsuj_liczbe(&znaki, &mut i)?;
    let krok = if i < znaki.len() {
        if i + 2 > znaki.len() || znaki[i] != '.' || znaki[i + 1] != '.' {
            return None;
        }
        i += 2;
        let c = parsuj_liczbe(&znaki, &mut i)?;
        let abs = if c.neg { c.abs_value() } else { c };
        if abs.is_zero() {
            DuzaLiczba::z_cyfr(false, vec![1])
        } else {
            abs
        }
    } else {
        DuzaLiczba::z_cyfr(false, vec![1])
    };
    if i != znaki.len() {
        return None;
    }
    Some((a, b, krok))
}

/// `{01..10}`: gdy koniec ma zero wiodące, bash dopełnia zerami wszystkie liczby do szerokości dłuższego końca.
fn szerokosc_z_zerami(srodek: &str) -> usize {
    let konce = || srodek.split("..").take(2);
    let z_zerem = |k: &str| {
        let cyfry = k.trim_start_matches(['-', '+']);
        cyfry.len() > 1 && cyfry.starts_with('0')
    };
    if konce().any(z_zerem) {
        konce().map(str::len).max().unwrap_or(0)
    } else {
        0
    }
}

fn z_zerami(liczba: &DuzaLiczba, szerokosc: usize) -> String {
    let tekst = liczba.to_decimal();
    match tekst.strip_prefix('-') {
        Some(cyfry) => format!("-{cyfry:0>0$}", szerokosc.saturating_sub(1)),
        None => format!("{tekst:0>szerokosc$}"),
    }
}

fn parsuj_zakres_liter(s: &str) -> Option<(u32, u32)> {
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() != 4
        || !znaki[0].is_ascii_alphabetic()
        || znaki[1] != '.'
        || znaki[2] != '.'
        || !znaki[3].is_ascii_alphabetic()
    {
        return None;
    }
    Some((znaki[0] as u32, znaki[3] as u32))
}

// ------------------------------------------------------------------------------------------------ powłoka: rozwinięcie

pub(crate) fn dom_powloki(dom: &str) -> String {
    if !WINDOWS {
        return dom.to_string();
    }
    let s = dom.replace('\\', "/");
    let znaki: Vec<char> = s.chars().collect();
    let n = znaki.len();
    let end = if n > 0 && znaki[n - 1] == '\n' { n - 1 } else { n };
    if end >= 2 && znaki[0].is_ascii_alphabetic() && znaki[1] == ':' {
        let reszta: String = znaki[2..end].iter().collect();
        if (reszta.is_empty() || reszta.starts_with('/')) && !reszta.contains('\n') {
            let ogon = reszta.trim_end_matches('/');
            return format!("/{}{}", znaki[0].to_ascii_lowercase(), ogon);
        }
    }
    s
}

pub(crate) fn wartosc(nazwa: &str, zmienne: &Zmienne, dom: &str) -> Option<String> {
    if let Some(w) = zmienne.get(nazwa) {
        return w.clone();
    }
    if nazwa == "HOME" {
        return Some(dom_powloki(dom));
    }
    if ZMIENNE_ZNANE.is_match(nazwa) {
        std::env::var(nazwa).ok()
    } else {
        None
    }
}

fn pelne_dopasowanie_nazwy_zm(s: &str) -> bool {
    let mut it = s.chars();
    let Some(first) = it.next() else {
        return false;
    };
    if !(first.is_ascii_alphabetic() || first == '_') {
        return false;
    }
    it.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn nazwa_zm_na(znaki: &[char], start: usize) -> Option<(String, usize)> {
    if start >= znaki.len() {
        return None;
    }
    let pierwszy = znaki[start];
    if !(pierwszy.is_ascii_alphabetic() || pierwszy == '_') {
        return None;
    }
    let mut i = start + 1;
    while i < znaki.len() && (znaki[i].is_ascii_alphanumeric() || znaki[i] == '_') {
        i += 1;
    }
    Some((znaki[start..i].iter().collect(), i))
}

pub(crate) fn zmienne_w(t: &str, zmienne: &Zmienne, dom: &str, nieosloniete: bool) -> Option<String> {
    if !t.contains('$') {
        return Some(t.to_string());
    }
    let znaki: Vec<char> = t.chars().collect();
    let n = znaki.len();
    let mut wynik = String::new();
    let mut i = 0usize;
    while i < n {
        let c = znaki[i];
        if c != '$' || i + 1 >= n {
            wynik.push(c);
            i += 1;
            continue;
        }
        let (nazwa, nowe_i) = if znaki[i + 1] == '{' {
            let j = znajdz_znak(&znaki, i + 2, '}')?;
            let wnetrze = podciag(&znaki, i + 2, j);
            if !pelne_dopasowanie_nazwy_zm(&wnetrze) {
                return None;
            }
            (wnetrze, j + 1)
        } else if let Some((nazwa, end)) = nazwa_zm_na(&znaki, i + 1) {
            (nazwa, end)
        } else {
            if "0123456789@*#?$!-".contains(znaki[i + 1]) {
                return None;
            }
            wynik.push(c);
            i += 1;
            continue;
        };
        let w = wartosc(&nazwa, zmienne, dom)?;
        if nieosloniete && w.chars().any(system::py_isspace) {
            return None;
        }
        wynik.push_str(&w);
        i = nowe_i;
    }
    Some(wynik)
}

fn pierwsza_klamra_znaki(znaki: &[char]) -> Option<(usize, usize, Vec<String>)> {
    let n = znaki.len();
    let mut i = 0usize;
    while i < n {
        if znaki[i] == '$' && i + 1 < n && znaki[i + 1] == '{' {
            let j = znajdz_znak(znaki, i + 2, '}');
            i = match j {
                Some(j) => j + 1,
                None => n,
            };
            continue;
        }
        if znaki[i] == '{' {
            let mut gl = 1usize;
            let mut j = i + 1;
            let mut czesci: Vec<String> = Vec::new();
            let mut ost = i + 1;
            while j < n && gl > 0 {
                if znaki[j] == '{' {
                    gl += 1;
                } else if znaki[j] == '}' {
                    gl -= 1;
                } else if znaki[j] == ',' && gl == 1 {
                    czesci.push(podciag(znaki, ost, j));
                    ost = j + 1;
                }
                j += 1;
            }
            if gl > 0 {
                return None;
            }
            let srodek = podciag(znaki, i + 1, j - 1);
            if !czesci.is_empty() {
                czesci.push(podciag(znaki, ost, j - 1));
                return Some((i, j - 1, czesci));
            }
            if let Some((a, b, krok)) = parsuj_sekwencje_liczbowa(&srodek) {
                let prog = krok.mul_small((MAX_WARIANTOW as u32) + 1);
                let diff = if a.cmp(&b) != Ordering::Less {
                    a.sub_signed(&b)
                } else {
                    b.sub_signed(&a)
                };
                if diff.cmp(&prog) != Ordering::Less {
                    return None;
                }
                let szerokosc = szerokosc_z_zerami(&srodek);
                let mut wynik = Vec::new();
                if a.cmp(&b) != Ordering::Greater {
                    let mut v = a.clone();
                    while v.cmp(&b) != Ordering::Greater {
                        wynik.push(z_zerami(&v, szerokosc));
                        v = v.add_signed(&krok);
                        if wynik.len() > MAX_WARIANTOW + 1 {
                            break;
                        }
                    }
                } else {
                    let mut v = a.clone();
                    while v.cmp(&b) != Ordering::Less {
                        wynik.push(z_zerami(&v, szerokosc));
                        v = v.sub_signed(&krok);
                        if wynik.len() > MAX_WARIANTOW + 1 {
                            break;
                        }
                    }
                }
                return Some((i, j - 1, wynik));
            }
            if let Some((a, b)) = parsuj_zakres_liter(&srodek) {
                let wynik: Vec<String> = if a <= b {
                    (a..=b).filter_map(char::from_u32).map(|c| c.to_string()).collect()
                } else {
                    (b..=a)
                        .rev()
                        .filter_map(char::from_u32)
                        .map(|c| c.to_string())
                        .collect()
                };
                return Some((i, j - 1, wynik));
            }
            i = j;
            continue;
        }
        i += 1;
    }
    None
}

pub(crate) fn pierwsza_klamra(t: &str) -> Option<(usize, usize, Vec<String>)> {
    pierwsza_klamra_znaki(&t.chars().collect::<Vec<char>>())
}

static BEZ_ZMIENNYCH_KLAMER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\$\{[^}]*\}").expect("wzór bez zmiennych w klamrach"));

fn klamry_znaki(t: &[char], glebokosc: usize) -> Option<Vec<String>> {
    let ma_klamre = t.iter().any(|&c| c == '{' || c == '}');
    if !ma_klamre {
        let tekst: String = t.iter().collect();
        return Some(vec![tekst]);
    }
    if glebokosc > 8 {
        return None;
    }
    match pierwsza_klamra_znaki(t) {
        None => {
            let tekst: String = t.iter().collect();
            let bez_zm = BEZ_ZMIENNYCH_KLAMER.replace_all(&tekst, "").into_owned();
            let lewe = bez_zm.chars().filter(|&c| c == '{').count();
            let prawe = bez_zm.chars().filter(|&c| c == '}').count();
            if lewe != prawe && (bez_zm.contains(',') || bez_zm.contains("..")) {
                return None;
            }
            Some(vec![tekst])
        }
        Some((a, b, czesci)) => {
            let mut wynik = Vec::new();
            for c in czesci {
                let mut nowe: Vec<char> = Vec::with_capacity(t.len() + c.chars().count());
                nowe.extend_from_slice(&t[..a]);
                nowe.extend(c.chars());
                nowe.extend_from_slice(&t[b + 1..]);
                let dalej = klamry_znaki(&nowe, glebokosc + 1)?;
                wynik.extend(dalej);
                if wynik.len() > MAX_WARIANTOW {
                    return None;
                }
            }
            Some(wynik)
        }
    }
}

pub fn klamry(t: &str, glebokosc: usize) -> Option<Vec<String>> {
    klamry_znaki(&t.chars().collect::<Vec<char>>(), glebokosc)
}

pub(crate) fn rozwin(slowo: &Slowo, zmienne: &Zmienne, dom: &str) -> Option<Vec<String>> {
    let mut warianty: Vec<String> = vec![String::new()];
    for (idx, (rodzaj, t)) in slowo.czesci.iter().enumerate() {
        if *rodzaj == 'x' {
            return None;
        }
        let kawalki: Vec<String> = if *rodzaj == 's' {
            vec![t.clone()]
        } else if *rodzaj == ',' {
            vec![PRZECINEK.to_string()]
        } else {
            let mut tekst = t.clone();
            if *rodzaj == 'u' && idx == 0 && tekst.starts_with('~') {
                let znaki: Vec<char> = tekst.chars().collect();
                let koniec = znaki.iter().position(|&c| c == '/');
                let glowa: String = match koniec {
                    Some(k) => znaki[..k].iter().collect(),
                    None => tekst.clone(),
                };
                let reszta: String = match koniec {
                    Some(k) => znaki[k..].iter().collect(),
                    None => String::new(),
                };
                if glowa == "~" {
                    tekst = format!("{}{}", dom_powloki(dom), reszta);
                } else if pelne_dopasowanie_nazwy_zm(&glowa[1..]) {
                    let rozw = system::rozwin_dom_os(OsStr::new(glowa.as_str()))
                        .to_string_lossy()
                        .into_owned();
                    if rozw == glowa {
                        return None;
                    }
                    tekst = format!("{}{}", rozw, reszta);
                } else {
                    return None;
                }
            }
            let surowe: Vec<String> = if *rodzaj == 'u' {
                klamry(&tekst, 0)?
            } else {
                vec![tekst.clone()]
            };
            let mut kawalki = Vec::new();
            for s in surowe {
                let r = zmienne_w(&s, zmienne, dom, *rodzaj == 'u')?;
                if *rodzaj == 'u' {
                    kawalki.push(r.chars().map(|ch| glob_znak(ch).unwrap_or(ch)).collect::<String>());
                } else {
                    kawalki.push(r);
                }
            }
            kawalki
        };
        let mut nowe = Vec::new();
        for w in &warianty {
            for k in &kawalki {
                let mut s = String::with_capacity(w.len() + k.len());
                s.push_str(w);
                s.push_str(k);
                nowe.push(s);
            }
        }
        warianty = nowe;
        if warianty.len() > MAX_WARIANTOW {
            return None;
        }
    }
    Some(warianty)
}

pub(crate) fn argumenty(slowo: &Slowo, zmienne: &Zmienne, dom: &str) -> Vec<Arg> {
    let surowe = slowo.surowe();
    let pokaz = przyciagnij_znaki(&maskuj(&surowe), 120);
    let warianty = rozwin(slowo, zmienne, dom);
    match warianty {
        None => vec![Arg { tekst: None, pokaz }],
        Some(warianty) => warianty
            .into_iter()
            .map(|w| Arg {
                tekst: Some(w),
                pokaz: pokaz.clone(),
            })
            .collect(),
    }
}

pub(crate) fn plaski(slowo: &Slowo, zmienne: &Zmienne, dom: &str) -> Option<String> {
    let w = rozwin(slowo, zmienne, dom)?;
    if w.len() != 1 {
        return None;
    }
    Some(w[0].chars().map(|ch| odglob_znak(ch).unwrap_or(ch)).collect())
}

// ------------------------------------------------------------------------------------------------ glob jak w Pythonie

fn ma_magic(s: &str) -> bool {
    s.chars().any(|c| c == '*' || c == '?' || c == '[')
}

fn ukryta(s: &str) -> bool {
    s.starts_with('.')
}

fn lexists(p: &str) -> bool {
    std::fs::symlink_metadata(std::path::Path::new(p)).is_ok()
}

fn isdir(p: &str) -> bool {
    std::fs::metadata(std::path::Path::new(p))
        .map(|m| m.is_dir())
        .unwrap_or(false)
}

fn python_split(p: &str) -> (String, String) {
    let d = system::dirname(OsStr::new(p)).to_string_lossy().into_owned();
    let b = system::basename(OsStr::new(p)).to_string_lossy().into_owned();
    (d, b)
}

fn python_join(a: &str, b: &str) -> String {
    system::join(OsStr::new(a), OsStr::new(b))
        .to_string_lossy()
        .into_owned()
}

fn zlacz_glob(dirname: &str, basename: &str) -> String {
    if dirname.is_empty() || basename.is_empty() {
        if dirname.is_empty() {
            basename.to_string()
        } else {
            dirname.to_string()
        }
    } else {
        python_join(dirname, basename)
    }
}

fn znaki_normcase(s: &str) -> Vec<char> {
    if WINDOWS {
        s.replace('/', "\\").to_lowercase().chars().collect()
    } else {
        s.chars().collect()
    }
}

#[derive(Clone, Debug)]
enum TokenGlob {
    Lit(char),
    One,
    Star,
    Class { neg: bool, items: Vec<(char, char)> },
    Never,
}

fn parsuj_klase(chars: &[char]) -> Vec<(char, char)> {
    let mut items = Vec::new();
    let mut i = 0usize;
    while i < chars.len() {
        if i + 2 < chars.len() && chars[i + 1] == '-' {
            let a = chars[i];
            let b = chars[i + 2];
            if a <= b {
                items.push((a, b));
            }
            i += 3;
        } else {
            items.push((chars[i], chars[i]));
            i += 1;
        }
    }
    items
}

fn parsuj_wzorzec_glob(pat: &[char]) -> Vec<TokenGlob> {
    let n = pat.len();
    let mut tokens = Vec::new();
    let mut i = 0usize;
    while i < n {
        let c = pat[i];
        i += 1;
        match c {
            '*' => {
                while i < n && pat[i] == '*' {
                    i += 1;
                }
                tokens.push(TokenGlob::Star);
            }
            '?' => tokens.push(TokenGlob::One),
            '[' => {
                let start = i;
                let mut j = i;
                if j < n && pat[j] == '!' {
                    j += 1;
                }
                if j < n && pat[j] == ']' {
                    j += 1;
                }
                while j < n && pat[j] != ']' {
                    j += 1;
                }
                if j >= n {
                    tokens.push(TokenGlob::Lit('['));
                    i = start;
                } else {
                    let stuff = &pat[start..j];
                    i = j + 1;
                    if stuff.is_empty() {
                        tokens.push(TokenGlob::Never);
                    } else if stuff.len() == 1 && stuff[0] == '!' {
                        tokens.push(TokenGlob::One);
                    } else {
                        let (neg, chars) = if stuff[0] == '!' {
                            (true, &stuff[1..])
                        } else {
                            (false, stuff)
                        };
                        tokens.push(TokenGlob::Class {
                            neg,
                            items: parsuj_klase(chars),
                        });
                    }
                }
            }
            other => tokens.push(TokenGlob::Lit(other)),
        }
    }
    tokens
}

fn token_pasuje(t: &TokenGlob, c: char) -> bool {
    match t {
        TokenGlob::Lit(x) => *x == c,
        TokenGlob::One => true,
        TokenGlob::Class { neg, items } => {
            let jest = items.iter().any(|&(a, b)| c >= a && c <= b);
            if *neg { !jest } else { jest }
        }
        TokenGlob::Never => false,
        TokenGlob::Star => true,
    }
}

fn fnmatch_tokeny(name: &[char], tokens: &[TokenGlob]) -> bool {
    let mut ti = 0usize;
    let mut ni = 0usize;
    let mut star: Option<(usize, usize)> = None;
    while ni < name.len() {
        if ti < tokens.len() {
            match &tokens[ti] {
                TokenGlob::Star => {
                    star = Some((ti, ni));
                    ti += 1;
                    continue;
                }
                t => {
                    if token_pasuje(t, name[ni]) {
                        ti += 1;
                        ni += 1;
                        continue;
                    }
                }
            }
        }
        if let Some((sti, sni)) = star {
            ti = sti + 1;
            ni = sni + 1;
            star = Some((sti, sni + 1));
        } else {
            return false;
        }
    }
    while ti < tokens.len() && matches!(&tokens[ti], TokenGlob::Star) {
        ti += 1;
    }
    ti == tokens.len()
}

fn glob_listdir(dirname: &str, dironly: bool) -> Vec<String> {
    let arg = if dirname.is_empty() { "." } else { dirname };
    let mut names = Vec::new();
    let Ok(rd) = std::fs::read_dir(std::path::Path::new(arg)) else {
        return names;
    };
    for entry in rd {
        let Ok(entry) = entry else {
            continue;
        };
        if dironly && !entry.path().is_dir() {
            continue;
        }
        names.push(entry.file_name().to_string_lossy().into_owned());
    }
    names
}

fn glob1(dirname: &str, pattern: &str, dironly: bool) -> Vec<String> {
    let names = glob_listdir(dirname, dironly);
    let wzor_hidden = ukryta(pattern);
    let tokeny = parsuj_wzorzec_glob(&znaki_normcase(pattern));
    let mut wynik = Vec::new();
    for name in names {
        if !wzor_hidden && ukryta(&name) {
            continue;
        }
        if fnmatch_tokeny(&znaki_normcase(&name), &tokeny) {
            wynik.push(name);
        }
    }
    wynik
}

fn glob0(dirname: &str, basename: &str) -> Vec<String> {
    if !basename.is_empty() {
        let p = zlacz_glob(dirname, basename);
        if lexists(&p) {
            vec![basename.to_string()]
        } else {
            Vec::new()
        }
    } else if isdir(dirname) {
        vec![String::new()]
    } else {
        Vec::new()
    }
}

fn process_dir(dirname: &str, basename: &str, dironly: bool, emit: &mut dyn FnMut(String) -> bool) -> bool {
    let names = if ma_magic(basename) {
        glob1(dirname, basename, dironly)
    } else {
        glob0(dirname, basename)
    };
    for name in names {
        if !emit(python_join(dirname, &name)) {
            return false;
        }
    }
    true
}

fn iglob_emit(pathname: &str, dironly: bool, emit: &mut dyn FnMut(String) -> bool) -> bool {
    let (dirname, basename) = python_split(pathname);
    if !ma_magic(pathname) {
        if !basename.is_empty() {
            if lexists(pathname) {
                return emit(pathname.to_string());
            }
        } else if isdir(&dirname) {
            return emit(pathname.to_string());
        }
        return true;
    }
    if dirname.is_empty() {
        for name in glob1("", &basename, dironly) {
            if !emit(name) {
                return false;
            }
        }
        return true;
    }
    if dirname != pathname && ma_magic(&dirname) {
        let mut proces = |d: String| -> bool { process_dir(&d, &basename, dironly, &mut *emit) };
        iglob_emit(&dirname, true, &mut proces)
    } else {
        process_dir(&dirname, &basename, dironly, emit)
    }
}

fn python_glob(pattern: &str, limit: usize) -> Vec<String> {
    if pattern.is_empty() || limit == 0 {
        return Vec::new();
    }
    let mut wynik = Vec::new();
    {
        let mut emit = |s: String| -> bool {
            wynik.push(s);
            wynik.len() < limit
        };
        iglob_emit(pattern, false, &mut emit);
    }
    wynik
}

// ------------------------------------------------------------------------------------------------ powłoka: ścieżki i opcje

fn podziel_plus(s: &[char]) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut biez = String::new();
    let mut i = 0usize;
    while i < s.len() {
        let c = s[i];
        if c == '/' || c == '\\' {
            wynik.push(std::mem::take(&mut biez));
            while i < s.len() && (s[i] == '/' || s[i] == '\\') {
                i += 1;
            }
        } else {
            biez.push(c);
            i += 1;
        }
    }
    wynik.push(biez);
    wynik
}

pub(crate) fn sciezki_celu(tekst: &str, cwd: Option<&str>, dom: &str) -> Option<Vec<String>> {
    let niski = tekst.to_lowercase();
    if URZADZENIA_PUSTE.contains(&tekst) || (WINDOWS && matches!(niski.as_str(), "nul" | "nul:")) {
        return Some(Vec::new());
    }
    let znaki: Vec<char> = tekst.chars().collect();
    let pierwszy = znaki.iter().position(|&ch| odglob_znak(ch).is_some());
    let Some(pierwszy) = pierwszy else {
        let r = realna(tekst, cwd, true, Some(dom));
        return r.map(|p| vec![p]);
    };
    let mut sep: isize = -1;
    for idx in (0..pierwszy).rev() {
        if znaki[idx] == '/' || znaki[idx] == '\\' {
            sep = idx as isize;
            break;
        }
    }
    let reszta = podziel_plus(&znaki[pierwszy..]);
    let drugi: String = znaki[pierwszy..]
        .iter()
        .map(|&c| if c == '\\' { '/' } else { c })
        .collect();
    if reszta.iter().skip(1).any(|c| c.as_str() == "..") || drugi.split('/').any(|c| c == "..") {
        return None;
    }
    let prefiks = if sep < 0 {
        ".".to_string()
    } else if sep == 0 {
        znaki[0].to_string()
    } else {
        let mut p = podciag(&znaki, 0, sep as usize);
        if p.ends_with(':') {
            p.push('\\');
        }
        p
    };
    let baza = realna(&prefiks, cwd, true, Some(dom))?;
    let mut wynik = vec![baza];
    let mut wzor_raw = String::new();
    for &ch in &znaki {
        if let Some(orig) = odglob_znak(ch) {
            wzor_raw.push(orig);
        } else if ch == '*' {
            wzor_raw.push_str("[*]");
        } else if ch == '?' {
            wzor_raw.push_str("[?]");
        } else if ch == '[' {
            wzor_raw.push_str("[[]");
        } else {
            wzor_raw.push(ch);
        }
    }
    let wzor = z_msys(&wzor_raw);
    let wzor = if !system::isabs(OsStr::new(wzor.as_str())) {
        let cwd_str = cwd?;
        if cwd_str.is_empty() {
            return None;
        }
        let cwd_z = z_msys(cwd_str);
        system::join(OsStr::new(cwd_z.as_str()), OsStr::new(wzor.as_str()))
            .to_string_lossy()
            .into_owned()
    } else {
        wzor
    };
    let trafienia = python_glob(&wzor, MAX_DOPASOWAN);
    for t in trafienia {
        if t.contains('\0') {
            return None;
        }
        match system::realpath(OsStr::new(t.as_str())) {
            Ok(p) => wynik.push(p.to_string_lossy().into_owned()),
            Err(_) => return None,
        }
    }
    Some(wynik)
}

pub(crate) fn sciezki_arg(arg: &Arg, cwd: Option<&str>, dom: &str) -> Option<Vec<String>> {
    let tekst = arg.tekst.as_deref()?;
    if tekst.is_empty() {
        return Some(Vec::new());
    }
    sciezki_celu(tekst, cwd, dom)
}

pub(crate) fn opcje(argi: &[Arg], krotkie: &str, dlugie: &[&str]) -> (Vec<Arg>, HashMap<String, Vec<Arg>>, bool) {
    let mut pozycyjne: Vec<Arg> = Vec::new();
    let mut wartosci: HashMap<String, Vec<Arg>> = HashMap::new();
    let mut nieznane = false;
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argi.len() {
        let arg = &argi[i];
        let t = arg.plaski();
        i += 1;
        let Some(t) = t else {
            pozycyjne.push(arg.clone());
            nieznane = true;
            continue;
        };
        if po_kreskach || t == "-" || !t.starts_with('-') {
            pozycyjne.push(arg.clone());
            continue;
        }
        if t == "--" {
            po_kreskach = true;
            continue;
        }
        if t.starts_with("--") {
            let (nazwa, rowna, wart) = match t.split_once('=') {
                Some((n, w)) => (n, true, Some(w)),
                None => (t.as_str(), false, None),
            };
            if dlugie.contains(&nazwa) {
                if rowna {
                    wartosci.entry(nazwa.to_string()).or_default().push(Arg {
                        tekst: Some(wart.unwrap_or("").to_string()),
                        pokaz: arg.pokaz.clone(),
                    });
                } else if i < argi.len() {
                    wartosci.entry(nazwa.to_string()).or_default().push(argi[i].clone());
                    i += 1;
                }
            }
            continue;
        }
        let t_znaki: Vec<char> = t.chars().collect();
        let mut j = 1usize;
        while j < t_znaki.len() {
            let litera = t_znaki[j];
            if krotkie.contains(litera) {
                let reszta: String = t_znaki[j + 1..].iter().collect();
                let klucz = litera.to_string();
                if !reszta.is_empty() {
                    wartosci.entry(klucz).or_default().push(Arg {
                        tekst: Some(reszta),
                        pokaz: arg.pokaz.clone(),
                    });
                } else if i < argi.len() {
                    wartosci.entry(klucz).or_default().push(argi[i].clone());
                    i += 1;
                }
                break;
            }
            j += 1;
        }
    }
    (pozycyjne, wartosci, nieznane)
}

// ------------------------------------------------------------------------------------------------ powłoka: klasyfikacja

fn czy_flag_p(t: &str) -> bool {
    let znaki: Vec<char> = t.chars().collect();
    znaki.len() >= 2
        && znaki[0] == '-'
        && znaki[1..].iter().all(|c| c.is_ascii_lowercase())
        && znaki[1..].contains(&'p')
}

fn czy_dysk(t: &str) -> bool {
    let z: Vec<char> = t.chars().collect();
    (z.len() == 2 && z[0].is_ascii_alphabetic() && z[1] == ':')
        || (z.len() == 3 && z[0].is_ascii_alphabetic() && z[1] == ':' && (z[2] == '/' || z[2] == '\\'))
}

fn czy_set_a(t: &str) -> bool {
    let z: Vec<char> = t.chars().collect();
    z.len() >= 2 && z[0] == '-' && z[1..].iter().all(|c| c.is_ascii_alphabetic()) && z[1..].contains(&'a')
}

fn zakazane_opcje(prog: &str) -> Option<(&'static str, &'static [&'static str])> {
    for &(p, litery, dlugie) in ODCZYT_ZAKAZANE_OPCJE.iter() {
        if p == prog {
            return Some((litery, dlugie));
        }
    }
    None
}

fn sed_do_ogranicznika(s: &[char], mut i: usize, d: char) -> Option<usize> {
    while i < s.len() {
        if s[i] == '\\' {
            i += 2;
            continue;
        }
        if s[i] == d {
            return Some(i);
        }
        if s[i] == '\n' {
            return None;
        }
        i += 1;
    }
    None
}

fn sed_spacje(s: &[char], mut i: usize) -> usize {
    let n = s.len();
    while i < n && (s[i] == ' ' || s[i] == '\t') {
        i += 1;
    }
    i
}

fn sed_adres(s: &[char], mut i: usize) -> Option<usize> {
    let n = s.len();
    i = sed_spacje(s, i);
    if i < n && py_isdigit(s[i]) {
        while i < n && py_isdigit(s[i]) {
            i += 1;
        }
        if i < n && s[i] == '~' {
            i += 1;
            while i < n && py_isdigit(s[i]) {
                i += 1;
            }
        }
    } else if i < n && s[i] == '$' {
        i += 1;
    } else if i < n && s[i] == '/' {
        let j = sed_do_ogranicznika(s, i + 1, '/')?;
        i = j + 1;
        while i < n && (s[i] == 'I' || s[i] == 'M') {
            i += 1;
        }
    }
    Some(i)
}

pub fn sed_bezpieczny(skrypt: &str) -> bool {
    let s: Vec<char> = skrypt.chars().collect();
    let n = s.len();
    let mut i = 0usize;
    loop {
        while i < n && matches!(s[i], ' ' | '\t' | ';' | '\n') {
            i += 1;
        }
        if i >= n {
            return true;
        }
        i = match sed_adres(&s, i) {
            Some(v) => v,
            None => return false,
        };
        i = sed_spacje(&s, i);
        if i < n && s[i] == ',' {
            i = match sed_adres(&s, i + 1) {
                Some(v) => v,
                None => return false,
            };
        }
        i = sed_spacje(&s, i);
        if i < n && s[i] == '!' {
            i = sed_spacje(&s, i + 1);
        }
        if i >= n {
            return false;
        }
        let c = s[i];
        if "pd=lnNPDgGhHxzF".contains(c) {
            i += 1;
        } else if c == 'q' || c == 'Q' {
            i += 1;
            while i < n && py_isdigit(s[i]) {
                i += 1;
            }
        } else if c == 's' || c == 'y' {
            if i + 1 >= n {
                return false;
            }
            let d = s[i + 1];
            if d == '\\' || d == '\n' || d == ' ' || py_isalnum(d) {
                return false;
            }
            let j = sed_do_ogranicznika(&s, i + 2, d);
            let k = match j {
                Some(j) => sed_do_ogranicznika(&s, j + 1, d),
                None => None,
            };
            let Some(k) = k else {
                return false;
            };
            i = k + 1;
            if c == 's' {
                while i < n && "gGiIpPmM0123456789".contains(s[i]) {
                    i += 1;
                }
            }
        } else {
            return false;
        }
        i = sed_spacje(&s, i);
        if i < n && s[i] != ';' && s[i] != '\n' {
            return false;
        }
    }
}

pub(crate) fn plikowe(prog: &str, argi: &[Arg]) -> (Vec<Arg>, bool) {
    let (krotkie, dlugie): (&str, &[&str]) = match prog {
        "mkdir" => ("m", &["--mode"]),
        "touch" => ("dtr", &["--date", "--reference", "--time"]),
        "cp" => ("tS", &["--target-directory", "--suffix"]),
        "mv" => ("tS", &["--target-directory", "--suffix"]),
        "rm" => ("", &[]),
        "rmdir" => ("", &[]),
        "tee" => ("", &[]),
        _ => ("", &[]),
    };
    let (poz, wart, nieznane) = opcje(argi, krotkie, dlugie);
    let mut katalog: Vec<Arg> = Vec::new();
    if let Some(v) = wart.get("t") {
        katalog.extend(v.iter().cloned());
    }
    if let Some(v) = wart.get("--target-directory") {
        katalog.extend(v.iter().cloned());
    }
    let cele = if prog == "cp" {
        if !katalog.is_empty() || poz.len() >= 2 {
            if !katalog.is_empty() {
                katalog
            } else {
                poz[poz.len() - 1..].to_vec()
            }
        } else {
            Vec::new()
        }
    } else if prog == "mv" {
        if !katalog.is_empty() || poz.len() >= 2 {
            let mut wynik = poz;
            wynik.extend(katalog);
            wynik
        } else {
            Vec::new()
        }
    } else if prog == "rmdir"
        && argi.iter().any(|a| {
            let p = a.plaski().unwrap_or_default();
            p == "--parents" || czy_flag_p(&p)
        })
    {
        let mut wynik = Vec::new();
        for a in &poz {
            let Some(t0) = a.tekst.as_ref() else {
                wynik.push(a.clone());
                continue;
            };
            if t0.chars().any(|c| odglob_znak(c).is_some()) {
                wynik.push(a.clone());
                continue;
            }
            let mut t = t0.clone();
            while !t.is_empty() && t != "/" && t != "." && t != "\\" && !czy_dysk(&t) {
                wynik.push(Arg {
                    tekst: Some(t.clone()),
                    pokaz: a.pokaz.clone(),
                });
                let bez = t.trim_end_matches(['/', '\\']);
                let nowy = system::dirname(OsStr::new(bez)).to_string_lossy().into_owned();
                if nowy == t {
                    break;
                }
                t = nowy;
            }
        }
        wynik
    } else {
        poz
    };
    (cele, nieznane)
}

pub(crate) fn sed(argi: &[Arg]) -> (&'static str, Vec<Arg>, bool) {
    let mut w_miejscu = false;
    let mut skrypty: Vec<Option<String>> = Vec::new();
    let mut z_pliku = false;
    let mut nieznane = false;
    let mut pozycyjne: Vec<Arg> = Vec::new();
    let mut po_kreskach = false;
    let mut i = 0usize;
    while i < argi.len() {
        let arg = &argi[i];
        let t = arg.plaski();
        i += 1;
        let Some(t) = t else {
            pozycyjne.push(arg.clone());
            nieznane = true;
            continue;
        };
        if po_kreskach || t == "-" || !t.starts_with('-') {
            pozycyjne.push(arg.clone());
            continue;
        }
        if t == "--" {
            po_kreskach = true;
            continue;
        }
        if t.starts_with("--") {
            let (nazwa, rowna, wart) = match t.split_once('=') {
                Some((n, w)) => (n, true, Some(w)),
                None => (t.as_str(), false, None),
            };
            if nazwa == "--in-place" {
                w_miejscu = true;
            } else if nazwa == "--expression" || nazwa == "--file" || nazwa == "--line-length" {
                let tresc: Option<String> = if rowna {
                    Some(wart.unwrap_or("").to_string())
                } else {
                    let v = argi.get(i).and_then(|a| a.plaski());
                    i += 1;
                    v
                };
                if nazwa == "--expression" {
                    skrypty.push(tresc);
                } else if nazwa == "--file" {
                    z_pliku = true;
                }
            }
            continue;
        }
        let t_znaki: Vec<char> = t.chars().collect();
        let mut j = 1usize;
        while j < t_znaki.len() {
            let litera = t_znaki[j];
            if litera == 'i' {
                w_miejscu = true;
                break;
            }
            if litera == 'e' || litera == 'f' || litera == 'l' {
                let reszta: String = t_znaki[j + 1..].iter().collect();
                let tresc = if !reszta.is_empty() {
                    Some(reszta)
                } else {
                    let v = argi.get(i).and_then(|a| a.plaski());
                    i += 1;
                    v
                };
                if litera == 'e' {
                    skrypty.push(tresc);
                } else if litera == 'f' {
                    z_pliku = true;
                }
                break;
            }
            j += 1;
        }
    }
    if skrypty.is_empty() && !z_pliku && !pozycyjne.is_empty() {
        let pierwszy = pozycyjne.remove(0);
        skrypty.push(pierwszy.plaski());
    }
    let bezpieczny = !z_pliku
        && skrypty.iter().all(|s| match s {
            Some(t) => sed_bezpieczny(t),
            None => false,
        });
    if w_miejscu {
        (if bezpieczny { "plikowe" } else { "inne" }, pozycyjne, nieznane)
    } else {
        (if bezpieczny { "odczyt" } else { "inne" }, Vec::new(), nieznane)
    }
}

/// Opcja, z którą odczyt gita uruchamia program albo pisze do pliku. Git przyjmuje też skrót długiej opcji
/// (`--open=program`), a `git grep` kilka krótkich razem (`-nOprogram`).
fn git_opcja_z_dzialaniem(sub: &str, opcja: &str) -> bool {
    if opcja.starts_with("--") {
        let nazwa = opcja.split('=').next().unwrap_or(opcja);
        return ["--output", "--open-files-in-pager", "--ext-diff"]
            .iter()
            .any(|p| opcja.starts_with(p) || (nazwa.len() > 2 && p.starts_with(nazwa)));
    }
    // po -e, -f, -A, -B, -C i -m reszta słowa jest wartością tej opcji
    opcja.starts_with("-O")
        || (sub == "grep"
            && opcja.starts_with('-')
            && opcja[1..]
                .chars()
                .take_while(|c| !"efABCm".contains(*c))
                .any(|c| c == 'O'))
}

pub fn git_odczyt(teksty: &[Option<String>]) -> bool {
    let mut i = 0usize;
    while i < teksty.len() && teksty[i].as_deref().unwrap_or("").starts_with('-') {
        let o = teksty[i].as_deref().unwrap_or("");
        if o == "-C" {
            i += 2;
            continue;
        }
        if matches!(o, "--no-pager" | "-P" | "--no-optional-locks" | "--version" | "--help") {
            i += 1;
            continue;
        }
        return false;
    }
    if i >= teksty.len() {
        return true;
    }
    let Some(sub) = teksty[i].as_deref() else {
        return false;
    };
    let reszta = &teksty[i + 1..];
    if reszta.iter().any(|r| match r {
        None => true,
        Some(s) => git_opcja_z_dzialaniem(sub, s),
    }) {
        return false;
    }
    if GIT_ODCZYT.contains(&sub) {
        return true;
    }
    match sub {
        "branch" => reszta.iter().all(|r| {
            let s = r.as_deref().unwrap_or("");
            GIT_BRANCH_ODCZYT.contains(&s)
                || [
                    "--contains",
                    "--merged",
                    "--no-merged",
                    "--format",
                    "--sort",
                    "--points-at",
                ]
                .iter()
                .any(|p| s.starts_with(*p))
        }),
        "remote" => {
            reszta.is_empty()
                || reszta
                    .iter()
                    .all(|r| matches!(r.as_deref(), Some("-v") | Some("--verbose")))
                || matches!(
                    reszta.first().and_then(|r| r.as_deref()),
                    Some("show") | Some("get-url")
                )
        }
        "tag" => {
            reszta.is_empty()
                || matches!(
                    reszta.first().and_then(|r| r.as_deref()),
                    Some("-l") | Some("--list") | Some("-n")
                )
        }
        "config" => reszta.iter().any(|r| {
            matches!(
                r.as_deref(),
                Some("--get")
                    | Some("--get-all")
                    | Some("--get-regexp")
                    | Some("--list")
                    | Some("-l")
                    | Some("--get-urlmatch")
            )
        }),
        "stash" => {
            !reszta.is_empty() && matches!(reszta.first().and_then(|r| r.as_deref()), Some("list") | Some("show"))
        }
        "worktree" => !reszta.is_empty() && reszta.first().and_then(|r| r.as_deref()) == Some("list"),
        "reflog" => reszta.is_empty() || reszta.first().and_then(|r| r.as_deref()) == Some("show"),
        _ => false,
    }
}

pub(crate) fn klasyfikuj(prog: &str, goly: bool, argi: &[Arg]) -> (&'static str, Vec<Arg>, bool) {
    let teksty: Vec<Option<String>> = argi.iter().map(|a| a.plaski()).collect();
    if !goly {
        return ("inne", Vec::new(), false);
    }
    if prog == "cd" || prog == "pushd" || prog == "popd" {
        return ("cd", Vec::new(), false);
    }
    if STAN_POWLOKI.contains(&prog) {
        return ("stan", Vec::new(), false);
    }
    if prog == "command" {
        let odczyt = teksty
            .first()
            .is_some_and(|t| matches!(t.as_deref(), Some("-v") | Some("-V")));
        return (if odczyt { "odczyt" } else { "inne" }, Vec::new(), false);
    }
    if prog == "env" {
        return (if argi.is_empty() { "odczyt" } else { "inne" }, Vec::new(), false);
    }
    if teksty.len() == 1 && teksty[0].as_deref().is_some_and(|t| WERSJA.contains(&t)) {
        return ("odczyt", Vec::new(), false);
    }
    if prog == "git" {
        return (if git_odczyt(&teksty) { "odczyt" } else { "inne" }, Vec::new(), false);
    }
    if prog == "find" {
        let zapis = teksty
            .iter()
            .any(|t| t.is_none() || t.as_deref().is_some_and(|s| FIND_ZAPIS.contains(&s)));
        return (if zapis { "inne" } else { "odczyt" }, Vec::new(), false);
    }
    if prog == "rg" {
        let inne = teksty
            .iter()
            .any(|t| t.is_none() || t.as_deref().is_some_and(|s| s.starts_with("--pre")));
        return (if inne { "inne" } else { "odczyt" }, Vec::new(), false);
    }
    if prog == "sort" {
        if teksty
            .iter()
            .any(|t| t.is_none() || t.as_deref().is_some_and(|s| s.starts_with("--compress-program")))
        {
            return ("inne", Vec::new(), false);
        }
        let (_poz, wart, niez) = opcje(
            argi,
            "otkSTy",
            &[
                "--output",
                "--key",
                "--buffer-size",
                "--temporary-directory",
                "--field-separator",
                "--parallel",
                "--files0-from",
                "--batch-size",
            ],
        );
        let mut cele = Vec::new();
        if let Some(v) = wart.get("o") {
            cele.extend(v.iter().cloned());
        }
        if let Some(v) = wart.get("--output") {
            cele.extend(v.iter().cloned());
        }
        return (if !cele.is_empty() { "zapis" } else { "odczyt" }, cele, niez);
    }
    if prog == "uniq" {
        let (poz, _wart, niez) = opcje(
            argi,
            "fsw",
            &[
                "--skip-fields",
                "--skip-chars",
                "--check-chars",
                "--group",
                "--all-repeated",
            ],
        );
        let zapis = poz.len() >= 2;
        let cele = if zapis { vec![poz[1].clone()] } else { Vec::new() };
        return (if zapis { "zapis" } else { "odczyt" }, cele, niez);
    }
    if prog == "date" {
        let inne = teksty
            .iter()
            .any(|t| t.is_none() || t.as_deref().is_some_and(|s| s == "-s" || s.starts_with("--set")));
        return (if inne { "inne" } else { "odczyt" }, Vec::new(), false);
    }
    if prog == "hostname" {
        let inne = teksty
            .iter()
            .any(|t| t.is_none() || t.as_deref().is_some_and(|s| !s.starts_with('-')));
        return (if inne { "inne" } else { "odczyt" }, Vec::new(), false);
    }
    if prog == "sed" {
        return sed(argi);
    }
    if PLIKOWE.contains(&prog) {
        let (cele, niez) = plikowe(prog, argi);
        return (if !cele.is_empty() || niez { "plikowe" } else { "odczyt" }, cele, niez);
    }
    if ODCZYT.contains(&prog) {
        if let Some((litery, dlugie)) = zakazane_opcje(prog) {
            for t in &teksty {
                let zle = match t {
                    None => true,
                    Some(s) => {
                        dlugie.iter().any(|p| s.starts_with(*p))
                            || (s.starts_with('-')
                                && !s.starts_with("--")
                                && s.as_str()[1..].chars().any(|c| litery.contains(c)))
                    }
                };
                if zle {
                    return ("inne", Vec::new(), false);
                }
            }
        }
        return ("odczyt", Vec::new(), false);
    }
    ("inne", Vec::new(), false)
}

pub(crate) fn jedno_slowo(slowo: &Slowo, wartosci: &[&str]) -> bool {
    slowo.czesci.len() == 1 && slowo.czesci[0].0 == 'u' && wartosci.contains(&slowo.czesci[0].1.as_str())
}

// ------------------------------------------------------------------------------------------------ powłoka: analiza terminala

struct Przypisanie {
    nazwa: String,
    koniec: usize,
    plus: bool,
}

fn przypisanie(s: &str) -> Option<Przypisanie> {
    let bytes = s.as_bytes();
    if bytes.is_empty() {
        return None;
    }
    let first = bytes[0];
    if !(first.is_ascii_alphabetic() || first == b'_') {
        return None;
    }
    let mut i = 1usize;
    while i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_') {
        i += 1;
    }
    let nazwa = s[..i].to_string();
    let mut plus = false;
    if i < bytes.len() && bytes[i] == b'+' {
        plus = true;
        i += 1;
    }
    if i >= bytes.len() || bytes[i] != b'=' {
        return None;
    }
    i += 1;
    Some(Przypisanie { nazwa, koniec: i, plus })
}

pub(crate) fn analizuj_terminal(
    polecenie: &str,
    cwd0: Option<&str>,
    dom: &str,
    kasowania: Option<&mut Vec<Kasowanie>>,
    glebokosc: usize,
) -> Analiza {
    analizuj_kod(polecenie, Jezyk::Powloka, cwd0, dom, kasowania, glebokosc)
}

pub(crate) fn analizuj_kod(
    polecenie: &str,
    jezyk: Jezyk,
    cwd0: Option<&str>,
    dom: &str,
    kasowania: Option<&mut Vec<Kasowanie>>,
    glebokosc: usize,
) -> Analiza {
    let mut a = Analiza::default();
    let mut kasowania = kasowania;
    // wpisy polecenia nadrzędnego rozstrzyga jego treść, a nie kod z `iex` albo `cmd /c`
    let wczesniejsze = match jezyk {
        Jezyk::Powloka => 0,
        _ => kasowania.as_ref().map_or(0, |k| k.len()),
    };
    if polecenie.chars().count() > MAX_POLECENIA {
        a.nieznane = true;
        a.tylko_odczyt = false;
        if let Some(k) = kasowania.as_mut() {
            kasowanie::kasowanie_nierozebrane(polecenie, "polecenie za długie, żeby je rozebrać", k);
        }
        return a;
    }
    let rozebrane = match jezyk {
        Jezyk::Powloka => rozbierz(polecenie),
        Jezyk::Cmd => windows::rozbierz_cmd(polecenie).map(|p| (p, true)),
        Jezyk::PowerShell => windows::rozbierz_powershell(polecenie).map(|p| (p, true)),
    };
    let (polecenia, zlozone) = match rozebrane {
        Ok(v) => v,
        Err(e) => {
            a.nieznane = true;
            a.tylko_odczyt = false;
            if let Some(k) = kasowania.as_mut() {
                let powod = format!("polecenia nie da się rozebrać ({e})");
                kasowanie::kasowanie_nierozebrane(polecenie, &powod, k);
            }
            return a;
        }
    };
    a.nieznane = zlozone;
    let mut cwd: Option<String> = cwd0.map(|s| s.to_string());
    let mut zmienne: Zmienne = HashMap::new();
    zmienne.insert("PWD".to_string(), cwd0.map(|s| s.to_string()));
    let mut w_potoku = false;
    let mut odlozone: Vec<Option<String>> = Vec::new();
    for p in polecenia {
        if jezyk == Jezyk::Powloka
            && let Some(k) = kasowania.as_mut()
        {
            kasowanie::kasowania_podstawien(&p, cwd.as_deref(), dom, k, glebokosc);
        }
        let mut slowa: Vec<Slowo> = p.slowa.clone();
        let mut przypisania: Vec<Slowo> = Vec::new();
        while jezyk == Jezyk::Powloka && !slowa.is_empty() {
            if slowa[0].czesci.is_empty() {
                break;
            }
            if slowa[0].czesci[0].0 == 'u' && przypisanie(&slowa[0].czesci[0].1).is_some() {
                przypisania.push(slowa.remove(0));
            } else {
                break;
            }
        }
        for s in &przypisania {
            if let Some(przyp) = przypisanie(&s.czesci[0].1)
                && ZMIENNE_GROZNE.is_match(&przyp.nazwa)
            {
                a.nieznane = true;
            }
        }
        const KLAMRY_SLOWA: [&str; 2] = ["{", "}"];
        while !slowa.is_empty() && (jedno_slowo(&slowa[0], KLUCZOWE) || jedno_slowo(&slowa[0], &KLAMRY_SLOWA)) {
            if !jedno_slowo(&slowa[0], &KLAMRY_SLOWA) {
                a.nieznane = true;
            }
            if jedno_slowo(&slowa[0], NAGLOWKI) {
                slowa.clear();
                break;
            }
            slowa.remove(0);
        }
        if jezyk == Jezyk::PowerShell && slowa.first().is_some_and(|s| s.surowe().eq_ignore_ascii_case("return")) {
            slowa.remove(0);
        }
        let mut cele: Vec<Arg> = Vec::new();
        let mut rodzaj: &'static str = "pusty";
        if slowa.is_empty() {
            for s in &przypisania {
                let surowy = &s.czesci[0].1;
                if let Some(przyp) = przypisanie(surowy) {
                    let mut czesci: Vec<(char, String)> = vec![('u', surowy.as_str()[przyp.koniec..].to_string())];
                    if s.czesci.len() > 1 {
                        czesci.extend(s.czesci[1..].iter().cloned());
                    }
                    let wartosc = if przyp.plus {
                        None
                    } else {
                        plaski(&Slowo { czesci }, &zmienne, dom)
                    };
                    zmienne.insert(przyp.nazwa, wartosc);
                }
            }
        } else {
            let nazwa = plaski(&slowa[0], &zmienne, dom);
            if let Some(nazwa) = nazwa {
                let goly = !(nazwa.contains('/') || nazwa.contains('\\'));
                // `rd/s/q cel` bez `cmd /c`; samo `del/a` to program z katalogu `del`
                let rozdzielone = if slowa.len() > 1 {
                    kasowanie::program_z_opcjami(&nazwa)
                } else {
                    None
                };
                let (nazwa, sklejone) = rozdzielone.unwrap_or((&nazwa, None));
                let prog_raw = nazwa.rsplit(['/', '\\']).next().unwrap_or("");
                let mut prog = prog_raw.to_lowercase();
                for rozsz in [".exe", ".cmd", ".bat", ".com"] {
                    if prog.ends_with(rozsz) && prog.len() > rozsz.len() {
                        let nowa_len = prog.len() - rozsz.len();
                        prog.truncate(nowa_len);
                    }
                }
                let slowa_argow = slowa[1..].iter().flat_map(|s| argumenty(s, &zmienne, dom));
                let mut argi: Vec<Arg> = sklejone.into_iter().chain(slowa_argow).collect();
                windows::przejscie(jezyk, &mut prog, &mut argi);
                let (nowy_rodzaj, nowe_cele, niez) = klasyfikuj(&prog, goly, &argi);
                rodzaj = nowy_rodzaj;
                cele = nowe_cele;
                if let Some(k) = kasowania.as_mut() {
                    kasowanie::kasowania_polecenia(prog.as_str(), &argi, &p, cwd.as_deref(), dom, k, glebokosc);
                }
                a.nieznane = a.nieznane || niez;
                if rodzaj == "inne" {
                    a.inne.push(przyciagnij_znaki(&maskuj(&prog), 40));
                } else if rodzaj == "stan" {
                    for x in &argi {
                        let Some(t) = x.plaski() else {
                            a.nieznane = true;
                            continue;
                        };
                        let m = przypisanie(&t);
                        let nazwa_zm: String = if let Some(mm) = &m {
                            mm.nazwa.clone()
                        } else if matches!(
                            prog.as_str(),
                            "unset" | "export" | "declare" | "typeset" | "local" | "readonly"
                        ) {
                            t.clone()
                        } else {
                            String::new()
                        };
                        if !nazwa_zm.is_empty() && ZMIENNE_GROZNE.is_match(&nazwa_zm) {
                            a.nieznane = true;
                        }
                        if prog == "set" && (t == "allexport" || t == "-a" || czy_set_a(&t)) {
                            a.nieznane = true;
                        }
                        if prog != "unset"
                            && let Some(mm) = m
                        {
                            let wartosc = if mm.plus {
                                None
                            } else {
                                Some(t.as_str()[mm.koniec..].to_string())
                            };
                            zmienne.insert(mm.nazwa, wartosc);
                        } else if prog == "unset" && !t.is_empty() {
                            zmienne.insert(t, None);
                        }
                    }
                } else if rodzaj == "cd"
                    && (jezyk == Jezyk::PowerShell
                        || (matches!(p.lacznik.as_str(), "" | ";" | "&&" | "||" | "\n") && !w_potoku))
                {
                    // w PowerShellu zmiana katalogu w potoku i w bloku { } zostaje po nich
                    let cel_cd = argi.first().and_then(|a| a.plaski());
                    if prog == "pushd" {
                        odlozone.push(cwd.clone());
                    }
                    if prog == "popd" && jezyk != Jezyk::Powloka {
                        cwd = odlozone.pop().flatten();
                    } else if prog == "popd" || cel_cd.as_deref() == Some("-") || (argi.is_empty() && w_potoku) {
                        cwd = None;
                    } else if argi.is_empty() {
                        // `cd` bez celu w cmd tylko wypisuje katalog
                        if jezyk != Jezyk::Cmd {
                            cwd = realna(dom, None, false, None);
                        }
                    } else if std::env::var("CDPATH").ok().is_some_and(|v| !v.is_empty())
                        && cel_cd.as_deref().is_some_and(|s| {
                            if s.is_empty() || s.starts_with('.') || s.starts_with('~') {
                                return false;
                            }
                            let z = z_msys(s);
                            !system::isabs(OsStr::new(z.as_str()))
                        })
                    {
                        cwd = None;
                    } else {
                        let sc = sciezki_arg(&argi[0], cwd.as_deref(), dom);
                        cwd = match sc {
                            Some(v) if v.len() == 1 => Some(v[0].clone()),
                            _ => None,
                        };
                    }
                    zmienne.insert("PWD".to_string(), cwd.clone());
                }
            } else {
                rodzaj = "inne";
                let surowe = slowa[0].surowe();
                a.inne.push(przyciagnij_znaki(&maskuj(&surowe), 40));
                a.nieznane = true;
            }
        }
        for (op, cel) in &p.przekierowania {
            if !ZAPISUJACE.contains(&op.as_str()) {
                continue;
            }
            let t = cel.zwykle();
            if op.as_str() == ">&"
                && t.as_deref()
                    .is_some_and(|s| (!s.is_empty() && s.chars().all(py_isdigit)) || s == "-")
            {
                continue;
            }
            if kasowania.is_some() && matches!(op.as_str(), ">" | ">|" | "&>" | ">&") {
                let pusto = kasowanie::bez_tresci(&slowa, &zmienne, dom);
                let forma = format!("przekierowanie {op}");
                let argumenty_celu = argumenty(cel, &zmienne, dom);
                if let Some(k) = kasowania.as_mut() {
                    for x in &argumenty_celu {
                        kasowanie::dodaj_cel(
                            k,
                            x,
                            cwd.as_deref(),
                            dom,
                            &forma,
                            "oproznij",
                            kasowanie::FlagiCelu::nowe(false, false, pusto),
                        );
                    }
                }
            }
            cele.extend(argumenty(cel, &zmienne, dom));
        }
        let mut zapisy: Vec<(String, Option<Vec<String>>)> = Vec::new();
        for cel in &cele {
            let s = sciezki_arg(cel, cwd.as_deref(), dom);
            if let Some(v) = &s
                && v.is_empty()
            {
                continue;
            }
            zapisy.push((cel.pokaz.clone(), s));
        }
        if !["odczyt", "cd", "stan", "pusty"].contains(&rodzaj) || !zapisy.is_empty() {
            a.tylko_odczyt = false;
        }
        a.cele.extend(zapisy);
        w_potoku = p.lacznik.as_str() == "|" || p.lacznik.as_str() == "|&";
    }
    if a.nieznane {
        a.tylko_odczyt = false;
    }
    if let Some(k) = kasowania.as_mut() {
        kasowanie::zabijanie_z_potoku(polecenie, jezyk, k, wczesniejsze);
    }
    a
}
