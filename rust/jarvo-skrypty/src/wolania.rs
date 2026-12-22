//! Natywne wejście skryptu `wolania.py`: wołania nazw, których nie ma.
//!
//! Port 1:1 `scripts/wolania.py` (wyrocznia `c69cbc2b`, zmiany main `0a30e08f`): sama analiza składni
//! plików `.py` repo i skryptów bez rozszerzenia z `infra/bin` i `bin`, bez importowania kodu. Parser
//! Pythona jest własny, na istniejących zależnościach (`regex`/`serde_json`/fundament), bez nowych skrzyń.
//! `prog` to `wolania.py`; argumenty bez nazwy programu.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz};
use jarvo_rdzen::fundament::tekst::linie as linie_pythona;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

const POMIN: [&str; 8] = [
    ".git",
    ".claude",
    ".venv",
    "build",
    "node_modules",
    "__pycache__",
    ".pytest_cache",
    "vendor",
];

fn wypisz(tekst: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn wypisz_blad(tekst: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.write_all(b"\n");
    let _ = err.flush();
}

/// Katalog kodu Jarva, odpowiednik `Path(__file__).resolve().parent.parent` w `scripts/wolania.py`.
fn korzen_repo() -> PathBuf {
    let zrealizuj = |p: &Path| match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    };
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return zrealizuj(&PathBuf::from(repo));
    }
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in &korzenie {
        if korzen.join("scripts").join("wolania.py").is_file() || korzen.join("fleet.yaml").is_file() {
            return zrealizuj(korzen);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        return zrealizuj(&cwd);
    }
    PathBuf::from(".")
}

fn sciezka_znane(repo: &Path) -> PathBuf {
    repo.join("scripts").join("wolania-znane.txt")
}

fn czy_pomin(rel: &Path) -> bool {
    rel.components().any(|c| {
        let nazwa = c.as_os_str().to_string_lossy();
        POMIN.contains(&nazwa.as_ref())
    })
}

fn klucz_sciezki(p: &Path, korzen: &Path) -> Vec<String> {
    let rel = wzgledna(p, korzen).unwrap_or_else(|_| p.to_path_buf());
    rel.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) { s.to_lowercase() } else { s }
        })
        .collect()
}

fn sufiks_pathlib(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    match nazwa.rfind('.') {
        Some(i) if i > 0 => nazwa[i..].to_owned(),
        _ => String::new(),
    }
}

fn czy_plik_pythona_bez_rozszerzenia(p: &Path) -> bool {
    if !p.is_file() || !sufiks_pathlib(p).is_empty() {
        return false;
    }
    use std::io::Read;
    let Ok(mut plik) = fs::File::open(p) else {
        return false;
    };
    let mut bufor = [0u8; 80];
    let Ok(n) = plik.read(&mut bufor) else {
        return false;
    };
    let pierwsza = bufor[..n].split(|&b| b == b'\n').next().unwrap_or(&[]);
    pierwsza.windows(6).any(|w| w == b"python")
}

fn pliki_pythona(korzen: &Path) -> Vec<PathBuf> {
    let korzen = system::pathlib(korzen.as_os_str());
    let mut pliki: Vec<PathBuf> = Vec::new();
    let mut stos: Vec<PathBuf> = vec![korzen.clone()];
    while let Some(katalog) = stos.pop() {
        let Ok(czytnik) = fs::read_dir(&katalog) else {
            continue;
        };
        for wpis in czytnik.flatten() {
            let p = wpis.path();
            let Ok(meta_link) = fs::symlink_metadata(&p) else {
                continue;
            };
            let jest_link = meta_link.file_type().is_symlink();
            let Ok(meta) = fs::metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                if jest_link {
                    continue;
                }
                let rel = wzgledna(&p, &korzen).unwrap_or_default();
                if !czy_pomin(&rel) {
                    stos.push(system::pathlib(p.as_os_str()));
                }
            } else if meta.is_file() {
                let nazwa = p.file_name().and_then(|s| s.to_str()).unwrap_or("");
                let pasuje = if cfg!(windows) {
                    nazwa.to_lowercase().ends_with(".py")
                } else {
                    nazwa.ends_with(".py")
                };
                if pasuje {
                    let rel = wzgledna(&p, &korzen).unwrap_or_default();
                    if !czy_pomin(&rel) {
                        pliki.push(system::pathlib(p.as_os_str()));
                    }
                }
            }
        }
    }
    pliki.sort_by(|a, b| klucz_sciezki(a, &korzen).cmp(&klucz_sciezki(b, &korzen)));
    let infra_bin = korzen.join("infra").join("bin");
    for katalog in [zlacz(&korzen, &infra_bin), zlacz(&korzen, Path::new("bin"))] {
        if !katalog.is_dir() {
            continue;
        }
        let mut wpisy: Vec<PathBuf> = match fs::read_dir(&katalog) {
            Ok(czytnik) => czytnik
                .flatten()
                .map(|w| system::pathlib(w.path().as_os_str()))
                .filter(|p| czy_plik_pythona_bez_rozszerzenia(p))
                .collect(),
            Err(_) => continue,
        };
        wpisy.sort_by(|a, b| klucz_sciezki(a, &katalog).cmp(&klucz_sciezki(b, &katalog)));
        pliki.extend(wpisy);
    }
    pliki
}

// ---------------------------------------------------------------- parser Pythona

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Ctx {
    Load,
    Store,
    Del,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rodzaj {
    Module,
    FunctionDef,
    AsyncFunctionDef,
    ClassDef,
    Arguments,
    Arg,
    Keyword,
    Alias,
    Import,
    ImportFrom,
    Global,
    Nonlocal,
    ExceptHandler,
    NamedExpr,
    Call,
    Attribute,
    Name,
    ConstantStr,
    Inne,
    Expr,
    Return,
    Delete,
    Assign,
    AugAssign,
    AnnAssign,
    For,
    AsyncFor,
    While,
    If,
    With,
    AsyncWith,
    WithItem,
    Try,
    TryStar,
    Raise,
    Assert,
    BinOp,
    BoolOp,
    UnaryOp,
    Compare,
    IfExp,
    Lambda,
    List,
    Tuple,
    Set,
    Dict,
    Subscript,
    Slice,
    Starred,
    Await,
    Yield,
    YieldFrom,
    JoinedStr,
    FormattedValue,
    ListComp,
    SetComp,
    DictComp,
    GeneratorExp,
    Comprehension,
    Pass,
    Break,
    Continue,
}

#[derive(Debug, Clone)]
struct Wezel {
    rodzaj: Rodzaj,
    linia: u32,
    tekst: Option<String>,
    asname: Option<String>,
    modul: Option<String>,
    poziom: u32,
    ctx: Ctx,
    dzieci: Vec<Wezel>,
}

impl Wezel {
    fn nowy(rodzaj: Rodzaj, linia: u32) -> Self {
        Wezel {
            rodzaj,
            linia,
            tekst: None,
            asname: None,
            modul: None,
            poziom: 0,
            ctx: Ctx::Load,
            dzieci: Vec::new(),
        }
    }

    fn z(rodzaj: Rodzaj, linia: u32, dzieci: Vec<Wezel>) -> Self {
        let mut w = Self::nowy(rodzaj, linia);
        w.dzieci = dzieci;
        w
    }
}

#[derive(Debug, Clone)]
enum FStrCzesc {
    Literal(String),
    Wyrazenie { raw: String, line: u32 },
}

#[derive(Debug, Clone)]
struct StrLit {
    raw: bool,
    bytes: bool,
    fstring: bool,
    content: String,
    czesci: Vec<FStrCzesc>,
}

#[derive(Debug, Clone)]
enum Tok {
    Name(String),
    Number,
    Str(StrLit),
    Op(String),
    Newline,
    Indent,
    Dedent,
    Eof,
}

#[derive(Debug, Clone)]
struct Token {
    tok: Tok,
    line: u32,
}

fn jest_start_ident(c: char) -> bool {
    c == '_' || c.is_alphabetic()
}

fn jest_znak_laczony(c: char) -> bool {
    matches!(
        c as u32,
        0x0300..=0x036F | 0x1AB0..=0x1AFF | 0x1DC0..=0x1DFF | 0x20D0..=0x20FF | 0xFE20..=0xFE2F
    )
}

fn jest_czesc_ident(c: char) -> bool {
    c == '_' || c.is_alphanumeric() || jest_znak_laczony(c)
}

fn jest_identyfikatorem(s: &str) -> bool {
    let mut znaki = s.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    jest_start_ident(pierwszy) && znaki.all(jest_czesc_ident)
}

fn poczatek_stringa_znaki(z: &[char], i: usize) -> Option<(String, usize)> {
    let c = *z.get(i)?;
    if c == '\'' || c == '"' {
        return Some((String::new(), 0));
    }
    if !c.is_ascii_alphabetic() {
        return None;
    }
    for dl in [2usize, 1usize] {
        if i + dl >= z.len() {
            continue;
        }
        let pref: String = z[i..i + dl].iter().collect::<String>().to_ascii_lowercase();
        if !matches!(pref.as_str(), "r" | "u" | "b" | "f" | "rb" | "br" | "rf" | "fr") {
            continue;
        }
        let q = z[i + dl];
        if q == '\'' || q == '"' {
            return Some((pref, dl));
        }
    }
    None
}

fn pomin_string_znaki(z: &[char], i: usize, prefix: &str, line: &mut u32) -> Result<usize, ()> {
    let Some(&q) = z.get(i) else {
        return Err(());
    };
    if q != '\'' && q != '"' {
        return Err(());
    }
    let triple = i + 2 < z.len() && z[i + 1] == q && z[i + 2] == q;
    let mut j = if triple { i + 3 } else { i + 1 };
    let fstring = prefix.contains('f');
    let mut glebokosc = 0usize;
    while j < z.len() {
        let c = z[j];
        if c == '\\' {
            j += 1;
            if j >= z.len() {
                return Err(());
            }
            if z[j] == '\n' {
                *line += 1;
            }
            j += 1;
            continue;
        }
        if c == q && glebokosc == 0 {
            if triple {
                if j + 2 < z.len() && z[j + 1] == q && z[j + 2] == q {
                    return Ok(j + 3);
                }
                j += 1;
                continue;
            }
            return Ok(j + 1);
        }
        if c == '\n' {
            if !triple && !fstring {
                return Err(());
            }
            *line += 1;
            j += 1;
            continue;
        }
        if fstring {
            if c == '{' {
                if j + 1 < z.len() && z[j + 1] == '{' {
                    j += 2;
                    continue;
                }
                glebokosc += 1;
            } else if c == '}' && glebokosc > 0 {
                glebokosc -= 1;
            }
        }
        j += 1;
    }
    Err(())
}

struct Tokenizer {
    z: Vec<char>,
    i: usize,
    linia: u32,
    wciecia: Vec<usize>,
    na_poczatku: bool,
    glebokosc: i32,
    linia_ma_tok: bool,
    fragment: bool,
    wynik: Vec<Token>,
}

impl Tokenizer {
    fn nowy(tekst: &str, linia_start: u32, fragment: bool) -> Self {
        Tokenizer {
            z: tekst.chars().collect(),
            i: 0,
            linia: linia_start,
            wciecia: vec![0],
            na_poczatku: !fragment,
            glebokosc: 0,
            linia_ma_tok: false,
            fragment,
            wynik: Vec::new(),
        }
    }

    fn wypchnij(&mut self, tok: Tok, line: u32) {
        self.wynik.push(Token { tok, line });
    }

    fn poczatek_stringa(&self) -> Option<(String, usize)> {
        poczatek_stringa_znaki(&self.z, self.i)
    }

    fn skanuj_string(&mut self, prefix: String) -> Result<StrLit, ()> {
        let raw = prefix.contains('r');
        let bytes = prefix.contains('b');
        let fstring = prefix.contains('f');
        if bytes && fstring {
            return Err(());
        }
        let Some(&q) = self.z.get(self.i) else {
            return Err(());
        };
        if q != '\'' && q != '"' {
            return Err(());
        }
        let triple = self.i + 2 < self.z.len() && self.z[self.i + 1] == q && self.z[self.i + 2] == q;
        self.i += if triple { 3 } else { 1 };
        if !fstring {
            let mut content = String::new();
            loop {
                if self.i >= self.z.len() {
                    return Err(());
                }
                let c = self.z[self.i];
                if c == '\\' {
                    content.push(c);
                    self.i += 1;
                    if self.i >= self.z.len() {
                        return Err(());
                    }
                    let n = self.z[self.i];
                    if n == '\n' {
                        self.linia += 1;
                    }
                    content.push(n);
                    self.i += 1;
                    continue;
                }
                if c == q {
                    if triple {
                        if self.i + 2 < self.z.len() && self.z[self.i + 1] == q && self.z[self.i + 2] == q {
                            self.i += 3;
                            break;
                        }
                        content.push(c);
                        self.i += 1;
                        continue;
                    }
                    self.i += 1;
                    break;
                }
                if c == '\n' {
                    if !triple {
                        return Err(());
                    }
                    self.linia += 1;
                    content.push(c);
                    self.i += 1;
                    continue;
                }
                content.push(c);
                self.i += 1;
            }
            return Ok(StrLit {
                raw,
                bytes,
                fstring,
                content,
                czesci: Vec::new(),
            });
        }
        let mut czesci: Vec<FStrCzesc> = Vec::new();
        let mut lit = String::new();
        loop {
            if self.i >= self.z.len() {
                return Err(());
            }
            let c = self.z[self.i];
            if c == '\\' {
                lit.push(c);
                self.i += 1;
                if self.i >= self.z.len() {
                    return Err(());
                }
                let n = self.z[self.i];
                if n == '\n' {
                    self.linia += 1;
                }
                lit.push(n);
                self.i += 1;
                continue;
            }
            if c == q {
                if triple {
                    if self.i + 2 < self.z.len() && self.z[self.i + 1] == q && self.z[self.i + 2] == q {
                        self.i += 3;
                        break;
                    }
                    lit.push(c);
                    self.i += 1;
                    continue;
                }
                self.i += 1;
                break;
            }
            if c == '\n' {
                if !triple {
                    return Err(());
                }
                self.linia += 1;
                lit.push(c);
                self.i += 1;
                continue;
            }
            if c == '{' {
                if self.i + 1 < self.z.len() && self.z[self.i + 1] == '{' {
                    lit.push('{');
                    self.i += 2;
                    continue;
                }
                if !lit.is_empty() {
                    czesci.push(FStrCzesc::Literal(std::mem::take(&mut lit)));
                }
                self.i += 1;
                let expr_line = self.linia;
                let raw_expr = self.skanuj_wyrazenie_fstring()?;
                czesci.push(FStrCzesc::Wyrazenie {
                    raw: raw_expr,
                    line: expr_line,
                });
                continue;
            }
            if c == '}' {
                if self.i + 1 < self.z.len() && self.z[self.i + 1] == '}' {
                    lit.push('}');
                    self.i += 2;
                    continue;
                }
                return Err(());
            }
            lit.push(c);
            self.i += 1;
        }
        if !lit.is_empty() {
            czesci.push(FStrCzesc::Literal(lit));
        }
        Ok(StrLit {
            raw,
            bytes,
            fstring,
            content: String::new(),
            czesci,
        })
    }

    fn skanuj_wyrazenie_fstring(&mut self) -> Result<String, ()> {
        let mut raw = String::new();
        let mut stos: Vec<char> = Vec::new();
        let mut w_spec = false;
        loop {
            if self.i >= self.z.len() {
                return Err(());
            }
            if (!w_spec || !stos.is_empty())
                && let Some((pref, dl)) = self.poczatek_stringa()
            {
                let start = self.i;
                self.i += dl;
                let _ = self.skanuj_string(pref)?;
                raw.extend(self.z[start..self.i].iter().copied());
                continue;
            }
            let c = self.z[self.i];
            if c == ':' && stos.is_empty() {
                w_spec = true;
                raw.push(c);
                self.i += 1;
                continue;
            }
            if c == '#' && !w_spec {
                while self.i < self.z.len() && self.z[self.i] != '\n' {
                    raw.push(self.z[self.i]);
                    self.i += 1;
                }
                continue;
            }
            if c == '\\' {
                if w_spec && stos.is_empty() {
                    raw.push(c);
                    self.i += 1;
                    continue;
                }
                raw.push(c);
                self.i += 1;
                if self.i >= self.z.len() {
                    return Err(());
                }
                if self.z[self.i] == '\n' {
                    self.linia += 1;
                }
                raw.push(self.z[self.i]);
                self.i += 1;
                continue;
            }
            if c == '\n' {
                self.linia += 1;
                raw.push(c);
                self.i += 1;
                continue;
            }
            if c == '{' || ((!w_spec || !stos.is_empty()) && (c == '(' || c == '[')) {
                stos.push(match c {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                });
                raw.push(c);
                self.i += 1;
                continue;
            }
            if c == ')' || c == ']' || c == '}' {
                if c == '}' && stos.is_empty() {
                    self.i += 1;
                    return Ok(raw);
                }
                if stos.last() == Some(&c) {
                    stos.pop();
                    raw.push(c);
                    self.i += 1;
                    continue;
                }
                if w_spec && stos.is_empty() && (c == ')' || c == ']') {
                    raw.push(c);
                    self.i += 1;
                    continue;
                }
                return Err(());
            }
            raw.push(c);
            self.i += 1;
        }
    }

    fn uruchom(&mut self) -> Result<(), ()> {
        loop {
            if self.na_poczatku && self.glebokosc == 0 && !self.fragment {
                let mut kol = 0usize;
                let mut j = self.i;
                while j < self.z.len() {
                    match self.z[j] {
                        ' ' => kol += 1,
                        '\t' => kol = (kol / 8 + 1) * 8,
                        '\x0c' => kol = 0,
                        _ => break,
                    }
                    j += 1;
                }
                if j >= self.z.len() {
                    self.i = j;
                    break;
                }
                if self.z[j] == '\n' {
                    self.i = j + 1;
                    self.linia += 1;
                    continue;
                }
                if self.z[j] == '#' {
                    while j < self.z.len() && self.z[j] != '\n' {
                        j += 1;
                    }
                    if j < self.z.len() && self.z[j] == '\n' {
                        j += 1;
                        self.linia += 1;
                    }
                    self.i = j;
                    continue;
                }
                let biezacy = *self.wciecia.last().unwrap_or(&0);
                if kol > biezacy {
                    self.wciecia.push(kol);
                    self.wypchnij(Tok::Indent, self.linia);
                } else if kol < biezacy {
                    while self.wciecia.last().copied().unwrap_or(0) > kol {
                        self.wciecia.pop();
                        self.wypchnij(Tok::Dedent, self.linia);
                    }
                    if self.wciecia.last().copied().unwrap_or(0) != kol {
                        return Err(());
                    }
                }
                self.i = j;
                self.na_poczatku = false;
            }
            if self.i >= self.z.len() {
                break;
            }
            let c = self.z[self.i];
            if c == ' ' || c == '\t' || c == '\x0c' {
                self.i += 1;
                continue;
            }
            if c == '#' {
                while self.i < self.z.len() && self.z[self.i] != '\n' {
                    self.i += 1;
                }
                continue;
            }
            if c == '\n' {
                self.i += 1;
                self.linia += 1;
                if self.fragment {
                    continue;
                }
                if self.glebokosc == 0 {
                    if self.linia_ma_tok {
                        self.wypchnij(Tok::Newline, self.linia.saturating_sub(1));
                        self.linia_ma_tok = false;
                    }
                    self.na_poczatku = true;
                }
                continue;
            }
            if c == '\\' {
                if self.i + 1 < self.z.len() && self.z[self.i + 1] == '\n' {
                    self.i += 2;
                    self.linia += 1;
                    continue;
                }
                return Err(());
            }
            if let Some((pref, dl)) = self.poczatek_stringa() {
                let line = self.linia;
                self.i += dl;
                let lit = self.skanuj_string(pref)?;
                self.wypchnij(Tok::Str(lit), line);
                self.linia_ma_tok = true;
                continue;
            }
            if jest_start_ident(c) {
                let start = self.i;
                self.i += 1;
                while self.i < self.z.len() && jest_czesc_ident(self.z[self.i]) {
                    self.i += 1;
                }
                let nazwa: String = self.z[start..self.i].iter().collect();
                self.wypchnij(Tok::Name(nazwa), self.linia);
                self.linia_ma_tok = true;
                continue;
            }
            if c.is_ascii_digit() || (c == '.' && self.i + 1 < self.z.len() && self.z[self.i + 1].is_ascii_digit()) {
                let start = self.i;
                let hex = c == '0'
                    && self.i + 1 < self.z.len()
                    && matches!(self.z[self.i + 1], 'x' | 'X' | 'b' | 'B' | 'o' | 'O');
                if hex {
                    self.i += 2;
                    while self.i < self.z.len()
                        && (self.z[self.i].is_ascii_hexdigit() || self.z[self.i] == '_')
                    {
                        self.i += 1;
                    }
                } else {
                    let mut kropka = false;
                    if c == '.' {
                        kropka = true;
                        self.i += 1;
                    }
                    while self.i < self.z.len()
                        && (self.z[self.i].is_ascii_digit() || self.z[self.i] == '_')
                    {
                        self.i += 1;
                    }
                    if !kropka && self.i < self.z.len() && self.z[self.i] == '.' {
                        kropka = true;
                        self.i += 1;
                        while self.i < self.z.len()
                            && (self.z[self.i].is_ascii_digit() || self.z[self.i] == '_')
                        {
                            self.i += 1;
                        }
                    }
                    if self.i < self.z.len() && matches!(self.z[self.i], 'e' | 'E') {
                        self.i += 1;
                        if self.i < self.z.len() && matches!(self.z[self.i], '+' | '-') {
                            self.i += 1;
                        }
                        while self.i < self.z.len()
                            && (self.z[self.i].is_ascii_digit() || self.z[self.i] == '_')
                        {
                            self.i += 1;
                        }
                    }
                    if self.i < self.z.len() && matches!(self.z[self.i], 'j' | 'J') {
                        self.i += 1;
                    }
                }
                if self.i == start {
                    self.i += 1;
                }
                self.wypchnij(Tok::Number, self.linia);
                self.linia_ma_tok = true;
                continue;
            }
            const OPS: [&str; 48] = [
                "**=", "//=", ">>=", "<<=", "...", ":=", "->", "==", "!=", "<=", ">=", "**", "//", "<<", ">>",
                "+=", "-=", "*=", "/=", "%=", "&=", "|=", "^=", "@=", "(", ")", "[", "]", "{", "}", ":", ",",
                ".", ";", "@", "=", "+", "-", "*", "/", "%", "&", "|", "^", "~", "<", ">", "!",
            ];
            let mut znaleziony = None;
            for op in OPS {
                let dl = op.chars().count();
                if self.i + dl <= self.z.len()
                    && self.z[self.i..self.i + dl].iter().copied().eq(op.chars())
                {
                    znaleziony = Some(op);
                    break;
                }
            }
            let Some(op) = znaleziony else {
                return Err(());
            };
            let dl = op.chars().count();
            self.i += dl;
            match op {
                "(" | "[" | "{" => self.glebokosc += 1,
                ")" | "]" | "}" => {
                    self.glebokosc -= 1;
                    if self.glebokosc < 0 {
                        return Err(());
                    }
                }
                _ => {}
            }
            self.wypchnij(Tok::Op(op.to_owned()), self.linia);
            self.linia_ma_tok = true;
        }
        if !self.fragment {
            if self.glebokosc != 0 {
                return Err(());
            }
            if self.linia_ma_tok {
                self.wypchnij(Tok::Newline, self.linia);
            }
            while self.wciecia.len() > 1 {
                self.wciecia.pop();
                self.wypchnij(Tok::Dedent, self.linia);
            }
        }
        self.wypchnij(Tok::Eof, self.linia);
        Ok(())
    }
}

fn tokenizuj(tekst: &str, linia_start: u32, fragment: bool) -> Result<Vec<Token>, ()> {
    let mut t = Tokenizer::nowy(tekst, linia_start, fragment);
    t.uruchom()?;
    Ok(t.wynik)
}

fn odkoduj_napis(raw: &str, raw_flag: bool) -> String {
    if raw_flag {
        return raw.to_owned();
    }
    let z: Vec<char> = raw.chars().collect();
    let mut out = String::new();
    let mut i = 0usize;
    while i < z.len() {
        let c = z[i];
        if c != '\\' {
            out.push(c);
            i += 1;
            continue;
        }
        i += 1;
        if i >= z.len() {
            out.push('\\');
            break;
        }
        let e = z[i];
        i += 1;
        match e {
            '\n' => {}
            '\\' => out.push('\\'),
            '\'' => out.push('\''),
            '"' => out.push('"'),
            'a' => out.push('\x07'),
            'b' => out.push('\x08'),
            'f' => out.push('\x0c'),
            'n' => out.push('\n'),
            'r' => out.push('\r'),
            't' => out.push('\t'),
            'v' => out.push('\x0b'),
            'x' => {
                if i + 2 <= z.len()
                    && let (Some(a), Some(b)) = (z[i].to_digit(16), z[i + 1].to_digit(16))
                {
                    let v = a * 16 + b;
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                    i += 2;
                } else {
                    out.push('\\');
                    out.push('x');
                }
            }
            'u' => {
                if i + 4 <= z.len() && z[i..i + 4].iter().all(|c| c.is_ascii_hexdigit()) {
                    let hex: String = z[i..i + 4].iter().collect();
                    if let Ok(v) = u32::from_str_radix(&hex, 16) {
                        out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                    }
                    i += 4;
                } else {
                    out.push('\\');
                    out.push('u');
                }
            }
            'U' => {
                if i + 8 <= z.len() && z[i..i + 8].iter().all(|c| c.is_ascii_hexdigit()) {
                    let hex: String = z[i..i + 8].iter().collect();
                    if let Ok(v) = u32::from_str_radix(&hex, 16) {
                        out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                    }
                    i += 8;
                } else {
                    out.push('\\');
                    out.push('U');
                }
            }
            '0'..='7' => {
                let mut v = e.to_digit(8).unwrap_or(0);
                let mut n = 1;
                while n < 3 && i < z.len() {
                    if let Some(d) = z[i].to_digit(8) {
                        v = v * 8 + d;
                        i += 1;
                        n += 1;
                    } else {
                        break;
                    }
                }
                out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
            }
            _ => {
                out.push('\\');
                out.push(e);
            }
        }
    }
    out
}

fn znajdz_debug_eq_chars(z: &[char]) -> Option<usize> {
    let mut stos: Vec<char> = Vec::new();
    let mut i = 0usize;
    let mut kandydat = None;
    while i < z.len() {
        if let Some((pref, dl)) = poczatek_stringa_znaki(z, i) {
            let mut linia = 0u32;
            let Ok(nowy) = pomin_string_znaki(z, i + dl, &pref, &mut linia) else {
                return None;
            };
            i = nowy;
            continue;
        }
        let c = z[i];
        match c {
            '(' => {
                stos.push(')');
                i += 1;
            }
            '[' => {
                stos.push(']');
                i += 1;
            }
            '{' => {
                stos.push('}');
                i += 1;
            }
            ')' | ']' | '}' => {
                if stos.last() == Some(&c) {
                    stos.pop();
                }
                i += 1;
            }
            '=' if stos.is_empty() => {
                let poprz = if i > 0 { Some(z[i - 1]) } else { None };
                let nast = z.get(i + 1).copied();
                let czesc_operatora = matches!(poprz, Some('=' | '!' | '<' | '>' | ':' | '-'))
                    || matches!(nast, Some('=' | '>'));
                if !czesc_operatora {
                    kandydat = Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    let k = kandydat?;
    if z[k + 1..].iter().all(|c| c.is_whitespace()) {
        Some(k)
    } else {
        None
    }
}

fn rozloz_wyrazenie_fstring(raw: &str, start_line: u32) -> Result<(String, Option<(String, u32)>), ()> {
    let z: Vec<char> = raw.chars().collect();
    let mut stos: Vec<char> = Vec::new();
    let mut i = 0usize;
    let mut koniec_expr = z.len();
    let mut spec_start = None;
    while i < z.len() {
        if let Some((pref, dl)) = poczatek_stringa_znaki(&z, i) {
            let mut linia = 0u32;
            i = pomin_string_znaki(&z, i + dl, &pref, &mut linia)?;
            continue;
        }
        let c = z[i];
        match c {
            '(' => {
                stos.push(')');
                i += 1;
            }
            '[' => {
                stos.push(']');
                i += 1;
            }
            '{' => {
                stos.push('}');
                i += 1;
            }
            ')' | ']' | '}' => {
                if stos.last() == Some(&c) {
                    stos.pop();
                }
                i += 1;
            }
            ':' if stos.is_empty() => {
                if koniec_expr == z.len() {
                    koniec_expr = i;
                }
                spec_start = Some(i + 1);
                break;
            }
            '!' if stos.is_empty()
                && i + 1 < z.len()
                && matches!(z[i + 1], 'r' | 's' | 'a')
                && (i + 2 >= z.len() || !jest_czesc_ident(z[i + 2])) =>
            {
                koniec_expr = i;
                i += 2;
            }
            _ => i += 1,
        }
    }
    let expr_chars = &z[..koniec_expr];
    let koniec = znajdz_debug_eq_chars(expr_chars).unwrap_or(expr_chars.len());
    let expr: String = expr_chars[..koniec].iter().collect();
    let spec = spec_start.map(|s| {
        let nowe_linie = z[..s].iter().filter(|&&c| c == '\n').count() as u32;
        (z[s..].iter().collect::<String>(), start_line + nowe_linie)
    });
    Ok((expr, spec))
}

fn podziel_fstring_tekst(tekst: &str, start_line: u32) -> Result<Vec<FStrCzesc>, ()> {
    let z: Vec<char> = tekst.chars().collect();
    let mut i = 0usize;
    let mut line = start_line;
    let mut lit = String::new();
    let mut czesci = Vec::new();
    while i < z.len() {
        let c = z[i];
        if c == '\\' {
            lit.push(c);
            i += 1;
            if i >= z.len() {
                return Err(());
            }
            if z[i] == '\n' {
                line += 1;
            }
            lit.push(z[i]);
            i += 1;
            continue;
        }
        if c == '\n' {
            line += 1;
            lit.push(c);
            i += 1;
            continue;
        }
        if c == '{' {
            if i + 1 < z.len() && z[i + 1] == '{' {
                lit.push('{');
                i += 2;
                continue;
            }
            if !lit.is_empty() {
                czesci.push(FStrCzesc::Literal(std::mem::take(&mut lit)));
            }
            i += 1;
            let expr_line = line;
            let mut raw = String::new();
            let mut stos: Vec<char> = Vec::new();
            let mut zamkniete = false;
            while i < z.len() {
                if let Some((pref, dl)) = poczatek_stringa_znaki(&z, i) {
                    let start = i;
                    i += dl;
                    i = pomin_string_znaki(&z, i, &pref, &mut line)?;
                    raw.extend(z[start..i].iter().copied());
                    continue;
                }
                let c2 = z[i];
                if c2 == '\\' {
                    raw.push(c2);
                    i += 1;
                    if i >= z.len() {
                        return Err(());
                    }
                    if z[i] == '\n' {
                        line += 1;
                    }
                    raw.push(z[i]);
                    i += 1;
                    continue;
                }
                if c2 == '\n' {
                    line += 1;
                    raw.push(c2);
                    i += 1;
                    continue;
                }
                if c2 == '(' || c2 == '[' || c2 == '{' {
                    stos.push(match c2 {
                        '(' => ')',
                        '[' => ']',
                        _ => '}',
                    });
                    raw.push(c2);
                    i += 1;
                    continue;
                }
                if c2 == ')' || c2 == ']' || c2 == '}' {
                    if c2 == '}' && stos.is_empty() {
                        i += 1;
                        zamkniete = true;
                        break;
                    }
                    if stos.last() == Some(&c2) {
                        stos.pop();
                        raw.push(c2);
                        i += 1;
                        continue;
                    }
                    return Err(());
                }
                raw.push(c2);
                i += 1;
            }
            if !zamkniete {
                return Err(());
            }
            czesci.push(FStrCzesc::Wyrazenie {
                raw,
                line: expr_line,
            });
            continue;
        }
        if c == '}' {
            if i + 1 < z.len() && z[i + 1] == '}' {
                lit.push('}');
                i += 2;
                continue;
            }
            return Err(());
        }
        lit.push(c);
        i += 1;
    }
    if !lit.is_empty() {
        czesci.push(FStrCzesc::Literal(lit));
    }
    Ok(czesci)
}

fn wypusc_literal(bufor: &mut String, wartosci: &mut Vec<Wezel>, linia: u32) {
    if bufor.is_empty() {
        return;
    }
    let tekst = std::mem::take(bufor);
    if jest_identyfikatorem(&tekst) {
        let mut w = Wezel::nowy(Rodzaj::ConstantStr, linia);
        w.tekst = Some(tekst);
        wartosci.push(w);
    }
}

fn parsuj_wyrazenie_fstring(raw: &str, line: u32, raw_flag: bool) -> Result<Wezel, ()> {
    let (expr_raw, spec) = rozloz_wyrazenie_fstring(raw, line)?;
    let expr = Parser::parsuj_wyrazenie_z_tekstu(&expr_raw, line)?;
    let mut dzieci = vec![expr];
    if let Some((spec_raw, spec_line)) = spec {
        dzieci.push(zbuduj_spec_fstring(&spec_raw, spec_line, raw_flag)?);
    }
    let mut fv = Wezel::nowy(Rodzaj::FormattedValue, line);
    fv.dzieci = dzieci;
    Ok(fv)
}

fn zbuduj_spec_fstring(spec: &str, line: u32, raw_flag: bool) -> Result<Wezel, ()> {
    let czesci = podziel_fstring_tekst(spec, line)?;
    let mut wartosci = Vec::new();
    let mut bufor = String::new();
    for czesc in czesci {
        match czesc {
            FStrCzesc::Literal(raw) => {
                let dek = odkoduj_napis(&raw, raw_flag);
                bufor.push_str(&dek);
            }
            FStrCzesc::Wyrazenie { raw, line } => {
                wypusc_literal(&mut bufor, &mut wartosci, line);
                wartosci.push(parsuj_wyrazenie_fstring(&raw, line, raw_flag)?);
            }
        }
    }
    wypusc_literal(&mut bufor, &mut wartosci, line);
    let mut w = Wezel::nowy(Rodzaj::JoinedStr, line);
    w.dzieci = wartosci;
    Ok(w)
}

fn przekonwertuj_ctx(w: &mut Wezel, ctx: Ctx) {
    match w.rodzaj {
        Rodzaj::Name | Rodzaj::Attribute | Rodzaj::Subscript => {
            w.ctx = ctx;
        }
        Rodzaj::Tuple | Rodzaj::List => {
            w.ctx = ctx;
            for d in &mut w.dzieci {
                przekonwertuj_ctx(d, ctx);
            }
        }
        Rodzaj::Starred => {
            w.ctx = ctx;
            for d in &mut w.dzieci {
                przekonwertuj_ctx(d, ctx);
            }
        }
        _ => {}
    }
}

struct Parser {
    toks: Vec<Token>,
    i: usize,
}

impl Parser {
    fn nowy(toks: Vec<Token>) -> Self {
        Parser { toks, i: 0 }
    }

    fn parsuj_wyrazenie_z_tekstu(tekst: &str, linia: u32) -> Result<Wezel, ()> {
        let toks = tokenizuj(tekst, linia, true)?;
        let mut p = Parser::nowy(toks);
        let w = p.parsuj_testlist()?;
        if !matches!(&p.szczyt().tok, Tok::Eof) {
            return Err(());
        }
        Ok(w)
    }

    fn szczyt(&self) -> &Token {
        self.toks.get(self.i).unwrap_or_else(|| self.toks.last().expect("tokeny z Eof"))
    }

    fn linia(&self) -> u32 {
        self.szczyt().line
    }

    fn naprzod(&mut self) {
        if self.i + 1 < self.toks.len() {
            self.i += 1;
        }
    }

    fn jest_op(&self, op: &str) -> bool {
        matches!(&self.szczyt().tok, Tok::Op(s) if s == op)
    }

    fn jest_name(&self, nazwa: &str) -> bool {
        matches!(&self.szczyt().tok, Tok::Name(s) if s == nazwa)
    }

    fn nastepny_jest_name(&self, nazwa: &str) -> bool {
        matches!(self.toks.get(self.i + 1).map(|t| &t.tok), Some(Tok::Name(s)) if s == nazwa)
    }

    fn zjedz_op(&mut self, op: &str) -> bool {
        if self.jest_op(op) {
            self.naprzod();
            true
        } else {
            false
        }
    }

    fn zjedz_name(&mut self, nazwa: &str) -> bool {
        if self.jest_name(nazwa) {
            self.naprzod();
            true
        } else {
            false
        }
    }

    fn oczekuj_op(&mut self, op: &str) -> Result<(), ()> {
        if self.zjedz_op(op) { Ok(()) } else { Err(()) }
    }

    fn zjedz_dowolna_nazwe(&mut self) -> Result<(String, u32), ()> {
        let line = self.linia();
        let nazwa = match &self.szczyt().tok {
            Tok::Name(s) => s.clone(),
            _ => return Err(()),
        };
        self.naprzod();
        Ok((nazwa, line))
    }

    fn parsuj_modul(&mut self) -> Result<Wezel, ()> {
        let mut body = Vec::new();
        loop {
            while matches!(&self.szczyt().tok, Tok::Newline) {
                self.naprzod();
            }
            if matches!(&self.szczyt().tok, Tok::Eof) {
                break;
            }
            if matches!(&self.szczyt().tok, Tok::Dedent | Tok::Indent) {
                return Err(());
            }
            let mut stmts = self.parsuj_statement()?;
            body.append(&mut stmts);
        }
        Ok(Wezel::z(Rodzaj::Module, 1, body))
    }

    fn parsuj_statement(&mut self) -> Result<Vec<Wezel>, ()> {
        if self.jest_op("@") {
            let deks = self.parsuj_dekoratory()?;
            let w = self.parsuj_def_lub_klase(deks)?;
            return Ok(vec![w]);
        }
        if self.jest_name("if") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_if(line)?]);
        }
        if self.jest_name("while") {
            let line = self.linia();
            self.naprzod();
            let test = self.parsuj_wyrazenie()?;
            self.oczekuj_op(":")?;
            let body = self.parsuj_suite()?;
            let orelse = if self.zjedz_name("else") {
                self.oczekuj_op(":")?;
                self.parsuj_suite()?
            } else {
                Vec::new()
            };
            let mut dzieci = Vec::with_capacity(1 + body.len() + orelse.len());
            dzieci.push(test);
            dzieci.extend(body);
            dzieci.extend(orelse);
            return Ok(vec![Wezel::z(Rodzaj::While, line, dzieci)]);
        }
        if self.jest_name("for") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_for(line, false)?]);
        }
        if self.jest_name("async") && self.nastepny_jest_name("for") {
            let line = self.linia();
            self.naprzod();
            self.naprzod();
            return Ok(vec![self.parsuj_for(line, true)?]);
        }
        if self.jest_name("with") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_with(line, false)?]);
        }
        if self.jest_name("async") && self.nastepny_jest_name("with") {
            let line = self.linia();
            self.naprzod();
            self.naprzod();
            return Ok(vec![self.parsuj_with(line, true)?]);
        }
        if self.jest_name("try") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_try(line)?]);
        }
        if self.jest_name("def") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_def_po_slowie(line, Vec::new(), false)?]);
        }
        if self.jest_name("async") && self.nastepny_jest_name("def") {
            let line = self.linia();
            self.naprzod();
            self.naprzod();
            return Ok(vec![self.parsuj_def_po_slowie(line, Vec::new(), true)?]);
        }
        if self.jest_name("class") {
            let line = self.linia();
            self.naprzod();
            return Ok(vec![self.parsuj_class_po_slowie(line, Vec::new())?]);
        }
        self.parsuj_prosty_linia()
    }

    fn parsuj_dekoratory(&mut self) -> Result<Vec<Wezel>, ()> {
        let mut deks = Vec::new();
        while self.zjedz_op("@") {
            let w = self.parsuj_wyrazenie()?;
            deks.push(w);
            if matches!(&self.szczyt().tok, Tok::Newline) {
                self.naprzod();
            } else if !matches!(&self.szczyt().tok, Tok::Eof) {
                return Err(());
            }
        }
        Ok(deks)
    }

    fn parsuj_def_lub_klase(&mut self, deks: Vec<Wezel>) -> Result<Wezel, ()> {
        let line = self.linia();
        if self.jest_name("async") && self.nastepny_jest_name("def") {
            self.naprzod();
            self.naprzod();
            return self.parsuj_def_po_slowie(line, deks, true);
        }
        if self.zjedz_name("def") {
            return self.parsuj_def_po_slowie(line, deks, false);
        }
        if self.zjedz_name("class") {
            return self.parsuj_class_po_slowie(line, deks);
        }
        Err(())
    }

    fn parsuj_parametry_typu(&mut self) -> Result<(), ()> {
        if !self.jest_op("[") {
            return Ok(());
        }
        let mut glebokosc = 0i32;
        loop {
            if matches!(&self.szczyt().tok, Tok::Eof) {
                return Err(());
            }
            if self.jest_op("[") {
                glebokosc += 1;
            } else if self.jest_op("]") {
                glebokosc -= 1;
                if glebokosc == 0 {
                    self.naprzod();
                    return Ok(());
                }
            }
            self.naprzod();
        }
    }

    fn parsuj_def_po_slowie(&mut self, line: u32, deks: Vec<Wezel>, is_async: bool) -> Result<Wezel, ()> {
        let (name, _) = self.zjedz_dowolna_nazwe()?;
        self.parsuj_parametry_typu()?;
        self.oczekuj_op("(")?;
        let args = self.parsuj_argumenty(false, ")")?;
        self.oczekuj_op(")")?;
        let returns = if self.zjedz_op("->") {
            Some(self.parsuj_wyrazenie()?)
        } else {
            None
        };
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let mut dzieci = Vec::new();
        dzieci.push(args);
        dzieci.extend(body);
        dzieci.extend(deks);
        if let Some(r) = returns {
            dzieci.push(r);
        }
        let rodzaj = if is_async {
            Rodzaj::AsyncFunctionDef
        } else {
            Rodzaj::FunctionDef
        };
        let mut w = Wezel::z(rodzaj, line, dzieci);
        w.tekst = Some(name);
        Ok(w)
    }

    fn parsuj_class_po_slowie(&mut self, line: u32, deks: Vec<Wezel>) -> Result<Wezel, ()> {
        let (name, _) = self.zjedz_dowolna_nazwe()?;
        self.parsuj_parametry_typu()?;
        let mut bases = Vec::new();
        let mut keywords = Vec::new();
        if self.zjedz_op("(") {
            if !self.jest_op(")") {
                loop {
                    if self.jest_op("**") {
                        let l = self.linia();
                        self.naprzod();
                        let value = self.parsuj_wyrazenie()?;
                        let mut kw = Wezel::nowy(Rodzaj::Keyword, l);
                        kw.dzieci = vec![value];
                        keywords.push(kw);
                    } else if matches!(&self.szczyt().tok, Tok::Name(_))
                        && matches!(self.toks.get(self.i + 1).map(|t| &t.tok), Some(Tok::Op(s)) if s == "=")
                    {
                        let l = self.linia();
                        let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                        self.naprzod();
                        let value = self.parsuj_wyrazenie()?;
                        let mut kw = Wezel::nowy(Rodzaj::Keyword, l);
                        kw.tekst = Some(nazwa);
                        kw.dzieci = vec![value];
                        keywords.push(kw);
                    } else if self.jest_op("*") {
                        let l = self.linia();
                        self.naprzod();
                        let value = self.parsuj_wyrazenie()?;
                        let mut st = Wezel::z(Rodzaj::Starred, l, vec![value]);
                        st.ctx = Ctx::Load;
                        bases.push(st);
                    } else {
                        bases.push(self.parsuj_wyrazenie()?);
                    }
                    if self.zjedz_op(",") {
                        if self.jest_op(")") {
                            break;
                        }
                        continue;
                    }
                    break;
                }
            }
            self.oczekuj_op(")")?;
        }
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let mut dzieci = Vec::new();
        dzieci.extend(bases);
        dzieci.extend(keywords);
        dzieci.extend(body);
        dzieci.extend(deks);
        let mut w = Wezel::z(Rodzaj::ClassDef, line, dzieci);
        w.tekst = Some(name);
        Ok(w)
    }

    fn parsuj_if(&mut self, line: u32) -> Result<Wezel, ()> {
        let test = self.parsuj_wyrazenie()?;
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let mut orelse = Vec::new();
        if self.jest_name("elif") {
            let l = self.linia();
            self.naprzod();
            orelse.push(self.parsuj_if(l)?);
        } else if self.zjedz_name("else") {
            self.oczekuj_op(":")?;
            orelse = self.parsuj_suite()?;
        }
        let mut dzieci = Vec::new();
        dzieci.push(test);
        dzieci.extend(body);
        dzieci.extend(orelse);
        Ok(Wezel::z(Rodzaj::If, line, dzieci))
    }

    fn parsuj_for(&mut self, line: u32, is_async: bool) -> Result<Wezel, ()> {
        let mut target = self.parsuj_cel_listy()?;
        przekonwertuj_ctx(&mut target, Ctx::Store);
        if !self.zjedz_name("in") {
            return Err(());
        }
        let iter = self.parsuj_testlist()?;
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let orelse = if self.zjedz_name("else") {
            self.oczekuj_op(":")?;
            self.parsuj_suite()?
        } else {
            Vec::new()
        };
        let mut dzieci = Vec::new();
        dzieci.push(target);
        dzieci.push(iter);
        dzieci.extend(body);
        dzieci.extend(orelse);
        Ok(Wezel::z(
            if is_async { Rodzaj::AsyncFor } else { Rodzaj::For },
            line,
            dzieci,
        ))
    }

    fn parsuj_with(&mut self, line: u32, is_async: bool) -> Result<Wezel, ()> {
        let mut items = Vec::new();
        loop {
            let l = self.linia();
            let expr = self.parsuj_wyrazenie()?;
            let mut dzieci = vec![expr];
            if self.zjedz_name("as") {
                let mut target = self.parsuj_cel()?;
                przekonwertuj_ctx(&mut target, Ctx::Store);
                dzieci.push(target);
            }
            items.push(Wezel::z(Rodzaj::WithItem, l, dzieci));
            if !self.zjedz_op(",") {
                break;
            }
            if self.jest_op(":") {
                break;
            }
        }
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let mut dzieci = items;
        dzieci.extend(body);
        Ok(Wezel::z(
            if is_async { Rodzaj::AsyncWith } else { Rodzaj::With },
            line,
            dzieci,
        ))
    }

    fn parsuj_try(&mut self, line: u32) -> Result<Wezel, ()> {
        self.oczekuj_op(":")?;
        let body = self.parsuj_suite()?;
        let mut handlers = Vec::new();
        let mut gwiazdka = false;
        while self.jest_name("except") {
            let l = self.linia();
            self.naprzod();
            if self.zjedz_op("*") {
                gwiazdka = true;
            }
            let typ = if self.jest_op(":") {
                None
            } else {
                Some(self.parsuj_wyrazenie()?)
            };
            let name = if self.zjedz_name("as") {
                Some(self.zjedz_dowolna_nazwe()?.0)
            } else {
                None
            };
            self.oczekuj_op(":")?;
            let hbody = self.parsuj_suite()?;
            let mut dzieci = Vec::new();
            if let Some(t) = typ {
                dzieci.push(t);
            }
            dzieci.extend(hbody);
            let mut h = Wezel::z(Rodzaj::ExceptHandler, l, dzieci);
            h.tekst = name;
            handlers.push(h);
        }
        let orelse = if self.zjedz_name("else") {
            self.oczekuj_op(":")?;
            self.parsuj_suite()?
        } else {
            Vec::new()
        };
        let finalbody = if self.zjedz_name("finally") {
            self.oczekuj_op(":")?;
            self.parsuj_suite()?
        } else {
            Vec::new()
        };
        let mut dzieci = Vec::new();
        dzieci.extend(body);
        dzieci.extend(handlers);
        dzieci.extend(orelse);
        dzieci.extend(finalbody);
        Ok(Wezel::z(
            if gwiazdka { Rodzaj::TryStar } else { Rodzaj::Try },
            line,
            dzieci,
        ))
    }

    fn parsuj_suite(&mut self) -> Result<Vec<Wezel>, ()> {
        if matches!(&self.szczyt().tok, Tok::Newline) {
            self.naprzod();
            if !matches!(&self.szczyt().tok, Tok::Indent) {
                return Err(());
            }
            self.naprzod();
            let mut body = Vec::new();
            loop {
                while matches!(&self.szczyt().tok, Tok::Newline) {
                    self.naprzod();
                }
                if matches!(&self.szczyt().tok, Tok::Dedent) {
                    self.naprzod();
                    break;
                }
                if matches!(&self.szczyt().tok, Tok::Eof) {
                    return Err(());
                }
                let mut stmts = self.parsuj_statement()?;
                body.append(&mut stmts);
            }
            Ok(body)
        } else {
            self.parsuj_prosty_linia()
        }
    }

    fn parsuj_prosty_linia(&mut self) -> Result<Vec<Wezel>, ()> {
        let mut wynik = Vec::new();
        loop {
            if matches!(&self.szczyt().tok, Tok::Newline | Tok::Eof | Tok::Dedent) {
                break;
            }
            if self.zjedz_op(";") {
                continue;
            }
            let stmt = self.parsuj_male_statement()?;
            wynik.push(stmt);
            if self.zjedz_op(";") {
                continue;
            }
            break;
        }
        if matches!(&self.szczyt().tok, Tok::Newline) {
            self.naprzod();
        } else if !matches!(&self.szczyt().tok, Tok::Eof | Tok::Dedent) {
            return Err(());
        }
        Ok(wynik)
    }

    fn parsuj_male_statement(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        if self.zjedz_name("pass") {
            return Ok(Wezel::nowy(Rodzaj::Pass, line));
        }
        if self.zjedz_name("break") {
            return Ok(Wezel::nowy(Rodzaj::Break, line));
        }
        if self.zjedz_name("continue") {
            return Ok(Wezel::nowy(Rodzaj::Continue, line));
        }
        if self.zjedz_name("return") {
            let mut dzieci = Vec::new();
            if !self.koniec_prostego() {
                dzieci.push(self.parsuj_testlist()?);
            }
            return Ok(Wezel::z(Rodzaj::Return, line, dzieci));
        }
        if self.zjedz_name("raise") {
            let mut dzieci = Vec::new();
            if !self.koniec_prostego() {
                dzieci.push(self.parsuj_wyrazenie()?);
                if self.zjedz_name("from") {
                    dzieci.push(self.parsuj_wyrazenie()?);
                }
            }
            return Ok(Wezel::z(Rodzaj::Raise, line, dzieci));
        }
        if self.zjedz_name("assert") {
            let test = self.parsuj_wyrazenie()?;
            let mut dzieci = vec![test];
            if self.zjedz_op(",") {
                dzieci.push(self.parsuj_wyrazenie()?);
            }
            return Ok(Wezel::z(Rodzaj::Assert, line, dzieci));
        }
        let globalne = self.zjedz_name("global");
        if globalne || self.zjedz_name("nonlocal") {
            let rodzaj = if globalne { Rodzaj::Global } else { Rodzaj::Nonlocal };
            let mut nazwy = Vec::new();
            loop {
                let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                nazwy.push(nazwa);
                if !self.zjedz_op(",") {
                    break;
                }
            }
            let mut w = Wezel::nowy(rodzaj, line);
            w.tekst = Some(nazwy.join("\u{0}"));
            return Ok(w);
        }
        if self.zjedz_name("del") {
            let mut dzieci = Vec::new();
            loop {
                let mut t = self.parsuj_wyrazenie()?;
                przekonwertuj_ctx(&mut t, Ctx::Del);
                dzieci.push(t);
                if !self.zjedz_op(",") {
                    break;
                }
            }
            return Ok(Wezel::z(Rodzaj::Delete, line, dzieci));
        }
        if self.jest_name("import") {
            self.naprzod();
            let mut aliasy = Vec::new();
            loop {
                let l = self.linia();
                let mut nazwa = self.zjedz_dowolna_nazwe()?.0;
                while self.zjedz_op(".") {
                    let (czesc, _) = self.zjedz_dowolna_nazwe()?;
                    nazwa.push('.');
                    nazwa.push_str(&czesc);
                }
                let asname = if self.zjedz_name("as") {
                    Some(self.zjedz_dowolna_nazwe()?.0)
                } else {
                    None
                };
                let mut a = Wezel::nowy(Rodzaj::Alias, l);
                a.tekst = Some(nazwa);
                a.asname = asname;
                aliasy.push(a);
                if !self.zjedz_op(",") {
                    break;
                }
            }
            return Ok(Wezel::z(Rodzaj::Import, line, aliasy));
        }
        if self.zjedz_name("from") {
            let mut poziom = 0u32;
            while self.zjedz_op(".") {
                poziom += 1;
            }
            let modul = if matches!(&self.szczyt().tok, Tok::Name(s) if s != "import") {
                let mut nazwa = self.zjedz_dowolna_nazwe()?.0;
                while self.zjedz_op(".") {
                    let (czesc, _) = self.zjedz_dowolna_nazwe()?;
                    nazwa.push('.');
                    nazwa.push_str(&czesc);
                }
                Some(nazwa)
            } else {
                None
            };
            if !self.zjedz_name("import") {
                return Err(());
            }
            let mut aliasy = Vec::new();
            if self.zjedz_op("*") {
                let mut a = Wezel::nowy(Rodzaj::Alias, line);
                a.tekst = Some("*".to_owned());
                aliasy.push(a);
            } else {
                let w_nawiasie = self.zjedz_op("(");
                loop {
                    if w_nawiasie && self.jest_op(")") {
                        break;
                    }
                    let l = self.linia();
                    let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                    let asname = if self.zjedz_name("as") {
                        Some(self.zjedz_dowolna_nazwe()?.0)
                    } else {
                        None
                    };
                    let mut a = Wezel::nowy(Rodzaj::Alias, l);
                    a.tekst = Some(nazwa);
                    a.asname = asname;
                    aliasy.push(a);
                    if !self.zjedz_op(",") {
                        break;
                    }
                }
                if w_nawiasie {
                    self.oczekuj_op(")")?;
                }
            }
            let mut w = Wezel::z(Rodzaj::ImportFrom, line, aliasy);
            w.modul = modul;
            w.poziom = poziom;
            return Ok(w);
        }
        let mut lewa = self.parsuj_testlist()?;
        if self.zjedz_op(":") {
            przekonwertuj_ctx(&mut lewa, Ctx::Store);
            let annotacja = self.parsuj_wyrazenie()?;
            let mut dzieci = vec![lewa, annotacja];
            if self.zjedz_op("=") {
                dzieci.push(self.parsuj_testlist()?);
            }
            return Ok(Wezel::z(Rodzaj::AnnAssign, line, dzieci));
        }
        const AUG: [&str; 13] = [
            "+=", "-=", "*=", "/=", "//=", "%=", "**=", ">>=", "<<=", "&=", "|=", "^=", "@=",
        ];
        if AUG.iter().any(|op| self.jest_op(*op)) {
            self.naprzod();
            przekonwertuj_ctx(&mut lewa, Ctx::Store);
            let wartosc = self.parsuj_testlist()?;
            return Ok(Wezel::z(Rodzaj::AugAssign, line, vec![lewa, wartosc]));
        }
        if self.zjedz_op("=") {
            let mut cele = vec![lewa];
            let wartosc = loop {
                let mut nastepny = self.parsuj_testlist()?;
                if self.zjedz_op("=") {
                    przekonwertuj_ctx(&mut nastepny, Ctx::Store);
                    cele.push(nastepny);
                } else {
                    break nastepny;
                }
            };
            for c in &mut cele {
                przekonwertuj_ctx(c, Ctx::Store);
            }
            let mut dzieci = cele;
            dzieci.push(wartosc);
            return Ok(Wezel::z(Rodzaj::Assign, line, dzieci));
        }
        Ok(Wezel::z(Rodzaj::Expr, line, vec![lewa]))
    }

    fn koniec_prostego(&self) -> bool {
        match &self.szczyt().tok {
            Tok::Newline | Tok::Eof | Tok::Dedent => true,
            Tok::Op(s) => matches!(s.as_str(), ";" | ":" | "=" | ","),
            _ => false,
        }
    }

    fn parsuj_testlist(&mut self) -> Result<Wezel, ()> {
        let pierwszy = self.parsuj_element_listy()?;
        if !self.jest_op(",") {
            return Ok(pierwszy);
        }
        let line = pierwszy.linia;
        let mut elts = vec![pierwszy];
        while self.zjedz_op(",") {
            if self.koniec_elementu() {
                break;
            }
            elts.push(self.parsuj_element_listy()?);
        }
        Ok(Wezel::z(Rodzaj::Tuple, line, elts))
    }

    fn koniec_elementu(&self) -> bool {
        match &self.szczyt().tok {
            Tok::Newline | Tok::Eof | Tok::Dedent => true,
            Tok::Op(s) => matches!(s.as_str(), ")" | "]" | "}" | ":" | ";" | "=" | "->"),
            _ => false,
        }
    }

    fn parsuj_element_listy(&mut self) -> Result<Wezel, ()> {
        if self.jest_op("*") {
            let line = self.linia();
            self.naprzod();
            let value = self.parsuj_wyrazenie()?;
            let mut w = Wezel::z(Rodzaj::Starred, line, vec![value]);
            w.ctx = Ctx::Load;
            return Ok(w);
        }
        self.parsuj_wyrazenie()
    }

    fn parsuj_cel_listy(&mut self) -> Result<Wezel, ()> {
        let pierwszy = self.parsuj_cel()?;
        if !self.jest_op(",") {
            return Ok(pierwszy);
        }
        let line = pierwszy.linia;
        let mut elts = vec![pierwszy];
        while self.zjedz_op(",") {
            if self.koniec_elementu() || self.jest_name("in") {
                break;
            }
            elts.push(self.parsuj_cel()?);
        }
        Ok(Wezel::z(Rodzaj::Tuple, line, elts))
    }

    fn parsuj_cel(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        if self.zjedz_op("*") {
            let value = self.parsuj_cel()?;
            let mut w = Wezel::z(Rodzaj::Starred, line, vec![value]);
            w.ctx = Ctx::Store;
            return Ok(w);
        }
        if self.zjedz_op("(") {
            if self.zjedz_op(")") {
                return Ok(Wezel::z(Rodzaj::Tuple, line, Vec::new()));
            }
            let pierwszy = self.parsuj_cel()?;
            if self.jest_op(",") {
                let mut elts = vec![pierwszy];
                while self.zjedz_op(",") {
                    if self.jest_op(")") {
                        break;
                    }
                    elts.push(self.parsuj_cel()?);
                }
                self.oczekuj_op(")")?;
                return Ok(Wezel::z(Rodzaj::Tuple, line, elts));
            }
            self.oczekuj_op(")")?;
            return Ok(pierwszy);
        }
        if self.zjedz_op("[") {
            let mut elts = Vec::new();
            while !self.jest_op("]") {
                elts.push(self.parsuj_cel()?);
                if !self.zjedz_op(",") {
                    break;
                }
            }
            self.oczekuj_op("]")?;
            return Ok(Wezel::z(Rodzaj::List, line, elts));
        }
        let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
        let mut w = Wezel::nowy(Rodzaj::Name, line);
        w.tekst = Some(nazwa);
        loop {
            if self.jest_op(".") {
                let l = w.linia;
                self.naprzod();
                let (attr, _) = self.zjedz_dowolna_nazwe()?;
                let mut a = Wezel::nowy(Rodzaj::Attribute, l);
                a.tekst = Some(attr);
                a.dzieci = vec![w];
                w = a;
            } else if self.jest_op("[") {
                let l = w.linia;
                self.naprzod();
                let slice = self.parsuj_wycinek_subskryptu()?;
                self.oczekuj_op("]")?;
                w = Wezel::z(Rodzaj::Subscript, l, vec![w, slice]);
            } else {
                break;
            }
        }
        Ok(w)
    }

    fn parsuj_wyrazenie(&mut self) -> Result<Wezel, ()> {
        if self.jest_name("yield") {
            return self.parsuj_yield();
        }
        if self.jest_name("lambda") {
            return self.parsuj_lambda();
        }
        let mut wynik = self.parsuj_lub()?;
        if self.zjedz_op(":=") {
            let wartosc = self.parsuj_wyrazenie()?;
            przekonwertuj_ctx(&mut wynik, Ctx::Store);
            let line = wynik.linia;
            return Ok(Wezel::z(Rodzaj::NamedExpr, line, vec![wynik, wartosc]));
        }
        if self.zjedz_name("if") {
            let test = self.parsuj_lub()?;
            if !self.zjedz_name("else") {
                return Err(());
            }
            let orelse = self.parsuj_wyrazenie()?;
            let line = wynik.linia;
            return Ok(Wezel::z(Rodzaj::IfExp, line, vec![test, wynik, orelse]));
        }
        Ok(wynik)
    }

    fn parsuj_yield(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        self.naprzod();
        if self.zjedz_name("from") {
            let v = self.parsuj_wyrazenie()?;
            return Ok(Wezel::z(Rodzaj::YieldFrom, line, vec![v]));
        }
        if self.koniec_elementu() || self.koniec_prostego() {
            return Ok(Wezel::nowy(Rodzaj::Yield, line));
        }
        let v = self.parsuj_testlist()?;
        Ok(Wezel::z(Rodzaj::Yield, line, vec![v]))
    }

    fn parsuj_lambda(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        self.naprzod();
        let args = self.parsuj_argumenty(true, ":")?;
        self.oczekuj_op(":")?;
        let body = self.parsuj_wyrazenie()?;
        Ok(Wezel::z(Rodzaj::Lambda, line, vec![args, body]))
    }

    fn parsuj_argumenty(&mut self, lambda: bool, koniec: &str) -> Result<Wezel, ()> {
        let line = self.linia();
        let mut posonly: Vec<Wezel> = Vec::new();
        let mut args: Vec<Wezel> = Vec::new();
        let mut vararg: Option<Wezel> = None;
        let mut kwonly: Vec<Wezel> = Vec::new();
        let mut kw_defaults: Vec<Option<Wezel>> = Vec::new();
        let mut kwarg: Option<Wezel> = None;
        let mut defaults: Vec<Wezel> = Vec::new();
        let mut po_gwiazdce = false;
        loop {
            if self.jest_op(koniec) {
                break;
            }
            if self.jest_op("/") {
                self.naprzod();
                posonly = std::mem::take(&mut args);
                if self.zjedz_op(",") {
                    continue;
                }
                break;
            }
            if self.jest_op("*") {
                self.naprzod();
                if self.jest_op(",") || self.jest_op(koniec) {
                    po_gwiazdce = true;
                    self.zjedz_op(",");
                    continue;
                }
                let l = self.linia();
                let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                let mut arg = Wezel::nowy(Rodzaj::Arg, l);
                arg.tekst = Some(nazwa);
                if !lambda && self.zjedz_op(":") {
                    arg.dzieci.push(self.parsuj_wyrazenie()?);
                }
                vararg = Some(arg);
                po_gwiazdce = true;
                if self.zjedz_op(",") {
                    continue;
                }
                break;
            }
            if self.jest_op("**") {
                self.naprzod();
                let l = self.linia();
                let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                let mut arg = Wezel::nowy(Rodzaj::Arg, l);
                arg.tekst = Some(nazwa);
                if !lambda && self.zjedz_op(":") {
                    arg.dzieci.push(self.parsuj_wyrazenie()?);
                }
                kwarg = Some(arg);
                if self.zjedz_op(",") {
                    continue;
                }
                break;
            }
            let l = self.linia();
            let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
            let mut arg = Wezel::nowy(Rodzaj::Arg, l);
            arg.tekst = Some(nazwa);
            if !lambda && self.zjedz_op(":") {
                arg.dzieci.push(self.parsuj_wyrazenie()?);
            }
            let domyslna = if self.zjedz_op("=") {
                Some(self.parsuj_wyrazenie()?)
            } else {
                None
            };
            if po_gwiazdce {
                kwonly.push(arg);
                kw_defaults.push(domyslna);
            } else {
                args.push(arg);
                if let Some(d) = domyslna {
                    defaults.push(d);
                }
            }
            if self.zjedz_op(",") {
                continue;
            }
            break;
        }
        let mut dzieci = Vec::new();
        dzieci.extend(posonly);
        dzieci.extend(args);
        if let Some(v) = vararg {
            dzieci.push(v);
        }
        dzieci.extend(kwonly);
        for d in kw_defaults {
            if let Some(d) = d {
                dzieci.push(d);
            }
        }
        if let Some(k) = kwarg {
            dzieci.push(k);
        }
        dzieci.extend(defaults);
        Ok(Wezel::z(Rodzaj::Arguments, line, dzieci))
    }

    fn parsuj_lub(&mut self) -> Result<Wezel, ()> {
        let pierwszy = self.parsuj_i()?;
        if !self.jest_name("or") {
            return Ok(pierwszy);
        }
        let line = pierwszy.linia;
        let mut values = vec![pierwszy];
        while self.zjedz_name("or") {
            values.push(self.parsuj_i()?);
        }
        Ok(Wezel::z(Rodzaj::BoolOp, line, values))
    }

    fn parsuj_i(&mut self) -> Result<Wezel, ()> {
        let pierwszy = self.parsuj_not()?;
        if !self.jest_name("and") {
            return Ok(pierwszy);
        }
        let line = pierwszy.linia;
        let mut values = vec![pierwszy];
        while self.zjedz_name("and") {
            values.push(self.parsuj_not()?);
        }
        Ok(Wezel::z(Rodzaj::BoolOp, line, values))
    }

    fn parsuj_not(&mut self) -> Result<Wezel, ()> {
        if self.jest_name("not") {
            let line = self.linia();
            self.naprzod();
            let operand = self.parsuj_not()?;
            return Ok(Wezel::z(Rodzaj::UnaryOp, line, vec![operand]));
        }
        self.parsuj_porownanie()
    }

    fn parsuj_porownanie(&mut self) -> Result<Wezel, ()> {
        let lewa = self.parsuj_bit_or()?;
        let mut comparators = Vec::new();
        loop {
            let ma_op = matches!(&self.szczyt().tok, Tok::Op(s) if matches!(s.as_str(), "==" | "!=" | "<" | "<=" | ">" | ">="))
                || self.jest_name("in")
                || self.jest_name("is")
                || (self.jest_name("not") && self.nastepny_jest_name("in"));
            if !ma_op {
                break;
            }
            if self.jest_name("is") {
                self.naprzod();
                self.zjedz_name("not");
            } else if self.jest_name("not") {
                self.naprzod();
                if !self.zjedz_name("in") {
                    return Err(());
                }
            } else {
                self.naprzod();
            }
            comparators.push(self.parsuj_bit_or()?);
        }
        if comparators.is_empty() {
            return Ok(lewa);
        }
        let line = lewa.linia;
        let mut dzieci = vec![lewa];
        dzieci.extend(comparators);
        Ok(Wezel::z(Rodzaj::Compare, line, dzieci))
    }

    fn parsuj_binop<F>(&mut self, ops: &[&str], nastepny: F) -> Result<Wezel, ()>
    where
        F: Fn(&mut Self) -> Result<Wezel, ()>,
    {
        let mut lewa = nastepny(self)?;
        loop {
            if !ops.iter().any(|op| self.jest_op(*op)) {
                break;
            }
            self.naprzod();
            let prawa = nastepny(self)?;
            let line = lewa.linia;
            lewa = Wezel::z(Rodzaj::BinOp, line, vec![lewa, prawa]);
        }
        Ok(lewa)
    }

    fn parsuj_bit_or(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["|"], Self::parsuj_bit_xor)
    }

    fn parsuj_bit_xor(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["^"], Self::parsuj_bit_and)
    }

    fn parsuj_bit_and(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["&"], Self::parsuj_przesuniecie)
    }

    fn parsuj_przesuniecie(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["<<", ">>"], Self::parsuj_arytmetyka)
    }

    fn parsuj_arytmetyka(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["+", "-"], Self::parsuj_mnozenie)
    }

    fn parsuj_mnozenie(&mut self) -> Result<Wezel, ()> {
        self.parsuj_binop(&["*", "/", "//", "%", "@"], Self::parsuj_czynnik)
    }

    fn parsuj_czynnik(&mut self) -> Result<Wezel, ()> {
        if self.jest_op("+") || self.jest_op("-") || self.jest_op("~") {
            let line = self.linia();
            self.naprzod();
            let operand = self.parsuj_czynnik()?;
            return Ok(Wezel::z(Rodzaj::UnaryOp, line, vec![operand]));
        }
        self.parsuj_potega()
    }

    fn parsuj_potega(&mut self) -> Result<Wezel, ()> {
        let lewa = self.parsuj_glowny()?;
        if self.zjedz_op("**") {
            let prawa = self.parsuj_czynnik()?;
            let line = lewa.linia;
            return Ok(Wezel::z(Rodzaj::BinOp, line, vec![lewa, prawa]));
        }
        Ok(lewa)
    }

    fn parsuj_glowny(&mut self) -> Result<Wezel, ()> {
        if self.jest_name("await") {
            let line = self.linia();
            self.naprzod();
            let v = self.parsuj_glowny()?;
            return Ok(Wezel::z(Rodzaj::Await, line, vec![v]));
        }
        let atom = self.parsuj_atom()?;
        self.parsuj_trailery(atom)
    }

    fn parsuj_trailery(&mut self, mut w: Wezel) -> Result<Wezel, ()> {
        loop {
            if self.jest_op("(") {
                let line = w.linia;
                let (args, kws) = self.parsuj_argumenty_wywolania()?;
                let mut dzieci = Vec::with_capacity(1 + args.len() + kws.len());
                dzieci.push(w);
                dzieci.extend(args);
                dzieci.extend(kws);
                w = Wezel::z(Rodzaj::Call, line, dzieci);
            } else if self.jest_op("[") {
                let line = w.linia;
                self.naprzod();
                let slice = self.parsuj_wycinek_subskryptu()?;
                self.oczekuj_op("]")?;
                w = Wezel::z(Rodzaj::Subscript, line, vec![w, slice]);
            } else if self.zjedz_op(".") {
                let line = w.linia;
                let (attr, _) = self.zjedz_dowolna_nazwe()?;
                let mut a = Wezel::nowy(Rodzaj::Attribute, line);
                a.tekst = Some(attr);
                a.dzieci = vec![w];
                w = a;
            } else {
                break;
            }
        }
        Ok(w)
    }

    fn parsuj_argumenty_wywolania(&mut self) -> Result<(Vec<Wezel>, Vec<Wezel>), ()> {
        self.oczekuj_op("(")?;
        let mut args = Vec::new();
        let mut kws = Vec::new();
        if self.zjedz_op(")") {
            return Ok((args, kws));
        }
        loop {
            if self.jest_op("**") {
                let line = self.linia();
                self.naprzod();
                let value = self.parsuj_wyrazenie()?;
                let mut kw = Wezel::nowy(Rodzaj::Keyword, line);
                kw.dzieci = vec![value];
                kws.push(kw);
            } else if self.jest_op("*") {
                let line = self.linia();
                self.naprzod();
                let value = self.parsuj_wyrazenie()?;
                let mut st = Wezel::z(Rodzaj::Starred, line, vec![value]);
                st.ctx = Ctx::Load;
                args.push(st);
            } else if matches!(&self.szczyt().tok, Tok::Name(_))
                && matches!(self.toks.get(self.i + 1).map(|t| &t.tok), Some(Tok::Op(s)) if s == "=")
            {
                let line = self.linia();
                let (nazwa, _) = self.zjedz_dowolna_nazwe()?;
                self.naprzod();
                let value = self.parsuj_wyrazenie()?;
                let mut kw = Wezel::nowy(Rodzaj::Keyword, line);
                kw.tekst = Some(nazwa);
                kw.dzieci = vec![value];
                kws.push(kw);
            } else {
                let mut expr = self.parsuj_wyrazenie()?;
                if self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for")) {
                    let line = expr.linia;
                    let gens = self.parsuj_generatory()?;
                    let mut dzieci = vec![expr];
                    dzieci.extend(gens);
                    expr = Wezel::z(Rodzaj::GeneratorExp, line, dzieci);
                }
                args.push(expr);
            }
            if self.zjedz_op(",") {
                if self.jest_op(")") {
                    break;
                }
                continue;
            }
            break;
        }
        self.oczekuj_op(")")?;
        Ok((args, kws))
    }

    fn parsuj_wycinek_subskryptu(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        let pierwszy = self.parsuj_element_wycinka()?;
        if !self.jest_op(",") {
            return Ok(pierwszy);
        }
        let mut elts = vec![pierwszy];
        while self.zjedz_op(",") {
            if self.jest_op("]") {
                break;
            }
            elts.push(self.parsuj_element_wycinka()?);
        }
        Ok(Wezel::z(Rodzaj::Tuple, line, elts))
    }

    fn parsuj_element_wycinka(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        if self.jest_op(":") {
            self.naprzod();
            let gora = if self.jest_op(":") || self.jest_op(",") || self.jest_op("]") {
                None
            } else {
                Some(self.parsuj_wyrazenie()?)
            };
            let krok = if self.zjedz_op(":") {
                if self.jest_op(",") || self.jest_op("]") {
                    None
                } else {
                    Some(self.parsuj_wyrazenie()?)
                }
            } else {
                None
            };
            let mut dzieci = Vec::new();
            if let Some(g) = gora {
                dzieci.push(g);
            }
            if let Some(k) = krok {
                dzieci.push(k);
            }
            return Ok(Wezel::z(Rodzaj::Slice, line, dzieci));
        }
        if self.jest_op("*") {
            self.naprzod();
            let value = self.parsuj_wyrazenie()?;
            return Ok(Wezel::z(Rodzaj::Starred, line, vec![value]));
        }
        let dol = self.parsuj_wyrazenie()?;
        if !self.zjedz_op(":") {
            return Ok(dol);
        }
        let gora = if self.jest_op(":") || self.jest_op(",") || self.jest_op("]") {
            None
        } else {
            Some(self.parsuj_wyrazenie()?)
        };
        let krok = if self.zjedz_op(":") {
            if self.jest_op(",") || self.jest_op("]") {
                None
            } else {
                Some(self.parsuj_wyrazenie()?)
            }
        } else {
            None
        };
        let mut dzieci = vec![dol];
        if let Some(g) = gora {
            dzieci.push(g);
        }
        if let Some(k) = krok {
            dzieci.push(k);
        }
        Ok(Wezel::z(Rodzaj::Slice, line, dzieci))
    }

    fn parsuj_atom(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        let tok = self.szczyt().tok.clone();
        match tok {
            Tok::Name(nazwa) => {
                self.naprzod();
                if matches!(nazwa.as_str(), "True" | "False" | "None") {
                    return Ok(Wezel::nowy(Rodzaj::Inne, line));
                }
                let mut w = Wezel::nowy(Rodzaj::Name, line);
                w.tekst = Some(nazwa);
                Ok(w)
            }
            Tok::Number => {
                self.naprzod();
                Ok(Wezel::nowy(Rodzaj::Inne, line))
            }
            Tok::Str(_) => self.zbuduj_napisy(),
            Tok::Op(s) if s == "..." => {
                self.naprzod();
                Ok(Wezel::nowy(Rodzaj::Inne, line))
            }
            Tok::Op(s) if s == "(" => self.parsuj_nawias(),
            Tok::Op(s) if s == "[" => self.parsuj_liste(),
            Tok::Op(s) if s == "{" => self.parsuj_klamre(),
            _ => Err(()),
        }
    }

    fn parsuj_nawias(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        self.naprzod();
        if self.zjedz_op(")") {
            return Ok(Wezel::z(Rodzaj::Tuple, line, Vec::new()));
        }
        let pierwszy = self.parsuj_element_listy()?;
        if self.jest_op(",") {
            let mut elts = vec![pierwszy];
            while self.zjedz_op(",") {
                if self.jest_op(")") {
                    break;
                }
                elts.push(self.parsuj_element_listy()?);
            }
            self.oczekuj_op(")")?;
            return Ok(Wezel::z(Rodzaj::Tuple, line, elts));
        }
        if self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for")) {
            let l = pierwszy.linia;
            let gens = self.parsuj_generatory()?;
            self.oczekuj_op(")")?;
            let mut dzieci = vec![pierwszy];
            dzieci.extend(gens);
            return Ok(Wezel::z(Rodzaj::GeneratorExp, l, dzieci));
        }
        self.oczekuj_op(")")?;
        Ok(pierwszy)
    }

    fn parsuj_liste(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        self.naprzod();
        if self.zjedz_op("]") {
            return Ok(Wezel::z(Rodzaj::List, line, Vec::new()));
        }
        let pierwszy = self.parsuj_element_listy()?;
        if self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for")) {
            let gens = self.parsuj_generatory()?;
            self.oczekuj_op("]")?;
            let mut dzieci = vec![pierwszy];
            dzieci.extend(gens);
            return Ok(Wezel::z(Rodzaj::ListComp, line, dzieci));
        }
        let mut elts = vec![pierwszy];
        while self.zjedz_op(",") {
            if self.jest_op("]") {
                break;
            }
            elts.push(self.parsuj_element_listy()?);
        }
        self.oczekuj_op("]")?;
        Ok(Wezel::z(Rodzaj::List, line, elts))
    }

    fn parsuj_klamre(&mut self) -> Result<Wezel, ()> {
        let line = self.linia();
        self.naprzod();
        if self.zjedz_op("}") {
            return Ok(Wezel::z(Rodzaj::Dict, line, Vec::new()));
        }
        if self.jest_op("**") {
            let mut keys: Vec<Option<Wezel>> = Vec::new();
            let mut values: Vec<Wezel> = Vec::new();
            loop {
                if self.zjedz_op("**") {
                    let v = self.parsuj_wyrazenie()?;
                    keys.push(None);
                    values.push(v);
                } else {
                    let k = self.parsuj_wyrazenie()?;
                    if !self.zjedz_op(":") {
                        return Err(());
                    }
                    let v = self.parsuj_wyrazenie()?;
                    keys.push(Some(k));
                    values.push(v);
                }
                if !self.zjedz_op(",") {
                    break;
                }
                if self.jest_op("}") {
                    break;
                }
            }
            self.oczekuj_op("}")?;
            let mut dzieci: Vec<Wezel> = keys.into_iter().flatten().collect();
            dzieci.extend(values);
            return Ok(Wezel::z(Rodzaj::Dict, line, dzieci));
        }
        let pierwszy = self.parsuj_element_listy()?;
        if self.zjedz_op(":") {
            let wartosc = self.parsuj_wyrazenie()?;
            if self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for")) {
                let gens = self.parsuj_generatory()?;
                self.oczekuj_op("}")?;
                let mut dzieci = vec![pierwszy, wartosc];
                dzieci.extend(gens);
                return Ok(Wezel::z(Rodzaj::DictComp, line, dzieci));
            }
            let mut keys = vec![Some(pierwszy)];
            let mut values = vec![wartosc];
            loop {
                if !self.zjedz_op(",") {
                    break;
                }
                if self.jest_op("}") {
                    break;
                }
                if self.zjedz_op("**") {
                    let v = self.parsuj_wyrazenie()?;
                    keys.push(None);
                    values.push(v);
                } else {
                    let k = self.parsuj_wyrazenie()?;
                    if !self.zjedz_op(":") {
                        return Err(());
                    }
                    let v = self.parsuj_wyrazenie()?;
                    keys.push(Some(k));
                    values.push(v);
                }
            }
            self.oczekuj_op("}")?;
            let mut dzieci: Vec<Wezel> = keys.into_iter().flatten().collect();
            dzieci.extend(values);
            return Ok(Wezel::z(Rodzaj::Dict, line, dzieci));
        }
        if self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for")) {
            let gens = self.parsuj_generatory()?;
            self.oczekuj_op("}")?;
            let mut dzieci = vec![pierwszy];
            dzieci.extend(gens);
            return Ok(Wezel::z(Rodzaj::SetComp, line, dzieci));
        }
        let mut elts = vec![pierwszy];
        while self.zjedz_op(",") {
            if self.jest_op("}") {
                break;
            }
            elts.push(self.parsuj_element_listy()?);
        }
        self.oczekuj_op("}")?;
        Ok(Wezel::z(Rodzaj::Set, line, elts))
    }

    fn parsuj_generatory(&mut self) -> Result<Vec<Wezel>, ()> {
        let mut wynik = Vec::new();
        loop {
            let line = self.linia();
            let is_async = self.jest_name("async");
            if is_async {
                self.naprzod();
            }
            if !self.zjedz_name("for") {
                return Err(());
            }
            let mut target = self.parsuj_cel_listy()?;
            przekonwertuj_ctx(&mut target, Ctx::Store);
            if !self.zjedz_name("in") {
                return Err(());
            }
            let iter = self.parsuj_lub()?;
            let mut ifs = Vec::new();
            while self.zjedz_name("if") {
                ifs.push(self.parsuj_lub()?);
            }
            let mut dzieci = vec![target, iter];
            dzieci.extend(ifs);
            wynik.push(Wezel::z(Rodzaj::Comprehension, line, dzieci));
            if !(self.jest_name("for") || (self.jest_name("async") && self.nastepny_jest_name("for"))) {
                break;
            }
        }
        Ok(wynik)
    }

    fn zbuduj_napisy(&mut self) -> Result<Wezel, ()> {
        let start_line = self.linia();
        let mut bufor = String::new();
        let mut wartosci: Vec<Wezel> = Vec::new();
        let mut ma_f = false;
        let mut ma_b = false;
        let mut ma_s = false;
        loop {
            let lit = match self.szczyt().tok.clone() {
                Tok::Str(l) => {
                    self.naprzod();
                    l
                }
                _ => break,
            };
            if lit.bytes {
                ma_b = true;
                if ma_s || ma_f {
                    return Err(());
                }
                continue;
            }
            ma_s = true;
            if ma_b {
                return Err(());
            }
            let raw_flag = lit.raw;
            if lit.fstring {
                ma_f = true;
                for czesc in lit.czesci {
                    match czesc {
                        FStrCzesc::Literal(raw) => {
                            let dek = odkoduj_napis(&raw, raw_flag);
                            bufor.push_str(&dek);
                        }
                        FStrCzesc::Wyrazenie { raw, line } => {
                            wypusc_literal(&mut bufor, &mut wartosci, start_line);
                            wartosci.push(parsuj_wyrazenie_fstring(&raw, line, raw_flag)?);
                        }
                    }
                }
            } else {
                let dek = odkoduj_napis(&lit.content, raw_flag);
                bufor.push_str(&dek);
            }
        }
        if ma_f {
            wypusc_literal(&mut bufor, &mut wartosci, start_line);
            let mut w = Wezel::nowy(Rodzaj::JoinedStr, start_line);
            w.dzieci = wartosci;
            Ok(w)
        } else if ma_b && !ma_s {
            Ok(Wezel::nowy(Rodzaj::Inne, start_line))
        } else if jest_identyfikatorem(&bufor) {
            let mut w = Wezel::nowy(Rodzaj::ConstantStr, start_line);
            w.tekst = Some(bufor);
            Ok(w)
        } else {
            Ok(Wezel::nowy(Rodzaj::Inne, start_line))
        }
    }
}

// ---------------------------------------------------------------- analiza i kontrole

#[derive(Debug, Clone)]
struct ImportAlias {
    nazwa: String,
    asname: Option<String>,
}

#[derive(Debug, Clone)]
enum ImportZdarzenie {
    Import(Vec<ImportAlias>),
    ImportFrom {
        poziom: u32,
        modul: Option<String>,
        aliasy: Vec<ImportAlias>,
    },
}

#[derive(Debug, Clone)]
struct Atrybut {
    obiekt: String,
    nazwa: String,
    linia: u32,
}

#[derive(Debug, Clone, Default)]
struct DanePliku {
    nazwy: HashSet<String>,
    dynamiczny: bool,
    importy: Vec<ImportZdarzenie>,
    przesloniete: HashSet<String>,
    atrybuty: Vec<Atrybut>,
    zdefiniowane: HashSet<String>,
    wolane: Vec<(String, u32)>,
}

fn parsuj_plik(tekst: &str) -> Result<Wezel, ()> {
    let toks = tokenizuj(tekst, 1, false)?;
    let mut p = Parser::nowy(toks);
    p.parsuj_modul()
}

fn cel_modulu(t: &Wezel, nazwy: &mut HashSet<String>) {
    match t.rodzaj {
        Rodzaj::Name => {
            if let Some(id) = &t.tekst {
                nazwy.insert(id.clone());
            }
        }
        Rodzaj::Tuple | Rodzaj::List => {
            for e in &t.dzieci {
                cel_modulu(e, nazwy);
            }
        }
        Rodzaj::Starred => {
            if let Some(e) = t.dzieci.first() {
                cel_modulu(e, nazwy);
            }
        }
        _ => {}
    }
}

fn blok_modulu(instrukcje: &[Wezel], nazwy: &mut HashSet<String>, dynamiczny: &mut bool) {
    for s in instrukcje {
        match s.rodzaj {
            Rodzaj::FunctionDef | Rodzaj::AsyncFunctionDef | Rodzaj::ClassDef => {
                if let Some(n) = &s.tekst {
                    nazwy.insert(n.clone());
                    if n == "__getattr__" {
                        *dynamiczny = true;
                    }
                }
            }
            Rodzaj::Assign => {
                if let Some((_, cele)) = s.dzieci.split_last() {
                    for t in cele {
                        cel_modulu(t, nazwy);
                    }
                }
            }
            Rodzaj::AnnAssign | Rodzaj::AugAssign => {
                if let Some(t) = s.dzieci.first() {
                    cel_modulu(t, nazwy);
                }
            }
            Rodzaj::Import => {
                for a in &s.dzieci {
                    if let Some(n) = &a.tekst {
                        let b = a.asname.as_deref().unwrap_or(n);
                        let pierwszy = b.split('.').next().unwrap_or("");
                        nazwy.insert(pierwszy.to_owned());
                    }
                }
            }
            Rodzaj::ImportFrom => {
                for a in &s.dzieci {
                    if let Some(n) = &a.tekst {
                        if n == "*" {
                            *dynamiczny = true;
                        }
                        let b = a.asname.as_deref().unwrap_or(n);
                        nazwy.insert(b.to_owned());
                    }
                }
            }
            Rodzaj::If | Rodzaj::While | Rodzaj::For | Rodzaj::AsyncFor => {
                if matches!(s.rodzaj, Rodzaj::For | Rodzaj::AsyncFor)
                    && let Some(t) = s.dzieci.first()
                {
                    cel_modulu(t, nazwy);
                }
                blok_modulu(&s.dzieci, nazwy, dynamiczny);
            }
            Rodzaj::With | Rodzaj::AsyncWith => {
                for d in &s.dzieci {
                    if d.rodzaj == Rodzaj::WithItem {
                        if let Some(opt) = d.dzieci.get(1) {
                            cel_modulu(opt, nazwy);
                        }
                    } else {
                        blok_modulu(std::slice::from_ref(d), nazwy, dynamiczny);
                    }
                }
            }
            Rodzaj::Try => {
                for d in &s.dzieci {
                    if d.rodzaj == Rodzaj::ExceptHandler {
                        blok_modulu(&d.dzieci, nazwy, dynamiczny);
                    } else {
                        blok_modulu(std::slice::from_ref(d), nazwy, dynamiczny);
                    }
                }
            }
            Rodzaj::TryStar => {}
            _ => {}
        }
    }
}

fn przejdz_bfs(root: &Wezel, mut f: impl FnMut(&Wezel)) {
    let mut kolejka: VecDeque<&Wezel> = VecDeque::new();
    kolejka.push_back(root);
    while let Some(w) = kolejka.pop_front() {
        f(w);
        for d in &w.dzieci {
            kolejka.push_back(d);
        }
    }
}

fn analizuj(drzewo: &Wezel) -> DanePliku {
    let mut d = DanePliku::default();
    let mut call_dynamiczny = false;
    let mut namedexpr = Vec::new();
    let mut globale = Vec::new();
    przejdz_bfs(drzewo, |w| match w.rodzaj {
        Rodzaj::FunctionDef | Rodzaj::AsyncFunctionDef | Rodzaj::ClassDef => {
            if let Some(n) = &w.tekst {
                d.zdefiniowane.insert(n.clone());
                d.przesloniete.insert(n.clone());
            }
        }
        Rodzaj::Name => {
            if let Some(id) = &w.tekst {
                match w.ctx {
                    Ctx::Store => {
                        d.zdefiniowane.insert(id.clone());
                        d.przesloniete.insert(id.clone());
                    }
                    Ctx::Del => {
                        d.przesloniete.insert(id.clone());
                    }
                    Ctx::Load => {}
                }
            }
        }
        Rodzaj::Attribute => {
            if let Some(attr) = &w.tekst {
                match w.ctx {
                    Ctx::Store => {
                        d.zdefiniowane.insert(attr.clone());
                    }
                    Ctx::Load => {
                        if let Some(val) = w.dzieci.first()
                            && val.rodzaj == Rodzaj::Name
                            && let Some(id) = &val.tekst
                        {
                            d.atrybuty.push(Atrybut {
                                obiekt: id.clone(),
                                nazwa: attr.clone(),
                                linia: w.linia,
                            });
                        }
                    }
                    Ctx::Del => {}
                }
            }
        }
        Rodzaj::Arg => {
            if let Some(n) = &w.tekst {
                d.zdefiniowane.insert(n.clone());
                d.przesloniete.insert(n.clone());
            }
        }
        Rodzaj::Keyword => {
            if let Some(n) = &w.tekst {
                d.zdefiniowane.insert(n.clone());
            }
        }
        Rodzaj::Alias => {
            if let Some(n) = &w.tekst {
                let b = w.asname.as_deref().unwrap_or(n);
                let ostatni = b.rsplit('.').next().unwrap_or(b);
                d.zdefiniowane.insert(ostatni.to_owned());
            }
        }
        Rodzaj::ConstantStr => {
            if let Some(v) = &w.tekst {
                d.zdefiniowane.insert(v.clone());
            }
        }
        Rodzaj::Import => {
            let aliasy = w
                .dzieci
                .iter()
                .map(|a| ImportAlias {
                    nazwa: a.tekst.clone().unwrap_or_default(),
                    asname: a.asname.clone(),
                })
                .collect();
            d.importy.push(ImportZdarzenie::Import(aliasy));
        }
        Rodzaj::ImportFrom => {
            let aliasy = w
                .dzieci
                .iter()
                .map(|a| ImportAlias {
                    nazwa: a.tekst.clone().unwrap_or_default(),
                    asname: a.asname.clone(),
                })
                .collect();
            d.importy.push(ImportZdarzenie::ImportFrom {
                poziom: w.poziom,
                modul: w.modul.clone(),
                aliasy,
            });
        }
        Rodzaj::ExceptHandler => {
            if let Some(n) = &w.tekst
                && !n.is_empty()
            {
                d.przesloniete.insert(n.clone());
            }
        }
        Rodzaj::Call => {
            if let Some(f) = w.dzieci.first() {
                if f.rodzaj == Rodzaj::Attribute {
                    if let Some(attr) = &f.tekst {
                        d.wolane.push((attr.clone(), w.linia));
                    }
                }
                if f.rodzaj == Rodzaj::Name
                    && let Some(id) = &f.tekst
                    && (id == "globals" || id == "setattr")
                {
                    call_dynamiczny = true;
                }
            }
        }
        Rodzaj::NamedExpr => {
            if let Some(t) = w.dzieci.first()
                && t.rodzaj == Rodzaj::Name
                && let Some(id) = &t.tekst
            {
                namedexpr.push(id.clone());
            }
        }
        Rodzaj::Global => {
            if let Some(n) = &w.tekst {
                for x in n.split('\u{0}') {
                    if !x.is_empty() {
                        globale.push(x.to_owned());
                    }
                }
            }
        }
        _ => {}
    });
    d.dynamiczny = call_dynamiczny;
    blok_modulu(&drzewo.dzieci, &mut d.nazwy, &mut d.dynamiczny);
    for id in namedexpr {
        d.nazwy.insert(id);
    }
    for n in globale {
        d.nazwy.insert(n);
    }
    d
}

type Cache = HashMap<PathBuf, Rc<Option<DanePliku>>>;

fn dane_pliku(plik: &Path, cache: &mut Cache) -> Rc<Option<DanePliku>> {
    if let Some(d) = cache.get(plik) {
        return Rc::clone(d);
    }
    let wynik = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => match parsuj_plik(&tekst) {
            Ok(drzewo) => Some(analizuj(&drzewo)),
            Err(()) => None,
        },
        Err(_) => None,
    };
    let rc = Rc::new(wynik);
    cache.insert(plik.to_path_buf(), Rc::clone(&rc));
    rc
}

fn z_nazwa_py(p: &Path) -> PathBuf {
    let nazwa = nazwa_path(p);
    let nowa = match nazwa.rfind('.') {
        Some(i) if i > 0 => format!("{}.py", &nazwa[..i]),
        _ => format!("{nazwa}.py"),
    };
    let rodzic = rodzic_pathlib(p);
    if rodzic == Path::new(".") {
        PathBuf::from(nowa)
    } else {
        zlacz(&rodzic, Path::new(&nowa))
    }
}

fn dodaj_czesci(baza: &Path, modul: &str) -> PathBuf {
    let mut wynik = system::pathlib(baza.as_os_str());
    for czesc in modul.split('.') {
        wynik = zlacz(&wynik, Path::new(czesc));
    }
    wynik
}

fn plik_modulu(
    plik: &Path,
    poziom: u32,
    modul: Option<&str>,
    nazwa: Option<&str>,
    korzen: &Path,
) -> Option<PathBuf> {
    let baza = if poziom > 0 {
        let mut b = rodzic_pathlib(plik);
        for _ in 1..poziom {
            b = rodzic_pathlib(&b);
        }
        if let Some(m) = modul.filter(|m| !m.is_empty()) {
            b = dodaj_czesci(&b, m);
        }
        b
    } else {
        let m = modul.filter(|m| !m.is_empty())?;
        let mut znaleziona = None;
        let rodzic = rodzic_pathlib(plik);
        for start in [korzen, rodzic.as_path()] {
            let k = dodaj_czesci(start, m);
            if k.is_dir() || z_nazwa_py(&k).is_file() {
                znaleziona = Some(k);
                break;
            }
        }
        znaleziona?
    };
    let k = match nazwa {
        None => baza,
        Some(n) => zlacz(&baza, Path::new(n)),
    };
    let py = z_nazwa_py(&k);
    if py.is_file() {
        return Some(py);
    }
    let init = zlacz(&k, Path::new("__init__.py"));
    if init.is_file() { Some(init) } else { None }
}

fn rel_posix(p: &Path, korzen: &Path) -> String {
    let rel = wzgledna(p, korzen).unwrap_or_else(|_| p.to_path_buf());
    let tekst = tekst_sciezki(&rel);
    if cfg!(windows) {
        tekst.replace('\\', "/")
    } else {
        tekst
    }
}

fn sprawdz_moduly(korzen: &Path, pliki: &[PathBuf], cache: &mut Cache) -> Vec<String> {
    let mut bledy = Vec::new();
    for plik in pliki {
        let dane = dane_pliku(plik, cache);
        let Some(d) = &*dane else {
            continue;
        };
        let mut cele: HashMap<String, HashSet<Option<PathBuf>>> = HashMap::new();
        for imp in &d.importy {
            match imp {
                ImportZdarzenie::Import(aliasy) => {
                    for a in aliasy {
                        if a.asname.is_some() || !a.nazwa.contains('.') {
                            let nazwa = a.asname.clone().unwrap_or_else(|| a.nazwa.clone());
                            let cel = plik_modulu(plik, 0, Some(a.nazwa.as_str()), None, korzen);
                            cele.entry(nazwa).or_default().insert(cel);
                        }
                    }
                }
                ImportZdarzenie::ImportFrom {
                    poziom,
                    modul,
                    aliasy,
                } => {
                    for a in aliasy {
                        if a.nazwa != "*" {
                            let nazwa = a.asname.clone().unwrap_or_else(|| a.nazwa.clone());
                            let cel = plik_modulu(plik, *poziom, modul.as_deref(), Some(a.nazwa.as_str()), korzen);
                            cele.entry(nazwa).or_default().insert(cel);
                        }
                    }
                }
            }
        }
        let mut lokalne: HashMap<String, PathBuf> = HashMap::new();
        for (nazwa, cele_jednej) in cele {
            if cele_jednej.len() == 1 && !d.przesloniete.contains(&nazwa) {
                if let Some(Some(cel)) = cele_jednej.into_iter().next() {
                    if cel != *plik {
                        lokalne.insert(nazwa, cel);
                    }
                }
            }
        }
        if lokalne.is_empty() {
            continue;
        }
        for atr in &d.atrybuty {
            let Some(cel) = lokalne.get(&atr.obiekt) else {
                continue;
            };
            if atr.nazwa.starts_with("__") {
                continue;
            }
            let cel_dane = dane_pliku(cel, cache);
            let Some(cel_d) = &*cel_dane else {
                continue;
            };
            if cel_d.dynamiczny || cel_d.nazwy.contains(&atr.nazwa) {
                continue;
            }
            if nazwa_path(cel) == "__init__.py"
                && plik_modulu(cel, 1, None, Some(atr.nazwa.as_str()), korzen).is_some()
            {
                continue;
            }
            bledy.push(format!(
                "{}:{}: `{}.{}` nie istnieje w {}",
                rel_posix(plik, korzen),
                atr.linia,
                atr.obiekt,
                atr.nazwa,
                rel_posix(cel, korzen)
            ));
        }
    }
    bledy
}

fn znane_metody(znane: &Path) -> HashSet<String> {
    let Ok(tekst) = przenosne::czytaj_tekst(znane, Kodowanie::Utf8, 10) else {
        return HashSet::new();
    };
    linie_pythona(&tekst)
        .into_iter()
        .map(|l| system::py_strip(l.split('#').next().unwrap_or("")))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect()
}

fn nieznane_metody(
    pliki: &[PathBuf],
    korzen: &Path,
    cache: &mut Cache,
    znane: &HashSet<String>,
) -> Vec<(String, String, usize)> {
    let mut zdefiniowane: HashSet<String> = HashSet::new();
    for plik in pliki {
        let dane = dane_pliku(plik, cache);
        if let Some(d) = &*dane {
            zdefiniowane.extend(d.zdefiniowane.iter().cloned());
        }
    }
    let mut wolane: HashMap<String, (String, usize)> = HashMap::new();
    for plik in pliki {
        let dane = dane_pliku(plik, cache);
        let Some(d) = &*dane else {
            continue;
        };
        let rel = rel_posix(plik, korzen);
        for (nazwa, linia) in &d.wolane {
            if zdefiniowane.contains(nazwa) || znane.contains(nazwa) {
                continue;
            }
            let wpis = wolane
                .entry(nazwa.clone())
                .or_insert_with(|| (format!("{rel}:{linia}"), 0));
            wpis.1 += 1;
        }
    }
    let mut wynik: Vec<(String, String, usize)> = wolane
        .into_iter()
        .map(|(nazwa, (pierwsze, ile))| (nazwa, pierwsze, ile))
        .collect();
    wynik.sort_by(|a, b| a.0.cmp(&b.0));
    wynik
}

fn sprawdz(korzen: &Path, znane_path: &Path) -> Vec<String> {
    let pliki = pliki_pythona(korzen);
    let mut cache: Cache = HashMap::new();
    let mut bledy = sprawdz_moduly(korzen, &pliki, &mut cache);
    let znane = znane_metody(znane_path);
    for (nazwa, pierwsze, ile) in nieznane_metody(&pliki, korzen, &mut cache, &znane) {
        let mut tekst = format!(
            "{pierwsze}: wołana metoda `{nazwa}` nie istnieje w repo ani na liście scripts/wolania-znane.txt"
        );
        if ile > 1 {
            tekst.push_str(&format!(" (i {} inne miejsca)", ile - 1));
        }
        tekst.push_str("; własną zdefiniuj, metodę biblioteki dopisz: python scripts/wolania.py --dopisz ");
        tekst.push_str(&nazwa);
        bledy.push(tekst);
    }
    bledy
}

pub fn uruchom(argv: &[String]) -> i32 {
    let repo = korzen_repo();
    let znane = sciezka_znane(&repo);
    if argv.first().map(String::as_str) == Some("--dopisz") {
        let nowe: Vec<String> = argv[1..]
            .iter()
            .filter(|n| jest_identyfikatorem(n.as_str()))
            .cloned()
            .collect();
        let stare: Vec<String> = if znane.is_file() {
            match przenosne::czytaj_tekst(&znane, Kodowanie::Utf8, 10) {
                Ok(t) => linie_pythona(&t).into_iter().map(str::to_owned).collect(),
                Err(blad) => {
                    wypisz_blad(&format!("Traceback (most recent call last):\n  OSError: {blad}"));
                    return 1;
                }
            }
        } else {
            Vec::new()
        };
        let naglowek: Vec<String> = stare.iter().filter(|l| l.starts_with('#')).cloned().collect();
        let mut zbior: HashSet<String> = HashSet::new();
        for l in &stare {
            let przycieta = system::py_strip(l);
            if !l.starts_with('#') && !przycieta.is_empty() {
                zbior.insert(przycieta.to_owned());
            }
        }
        for n in &nowe {
            zbior.insert(n.clone());
        }
        let mut nazwy: Vec<String> = zbior.into_iter().collect();
        nazwy.sort();
        let mut czesci = naglowek;
        czesci.extend(nazwy.iter().cloned());
        let tresc = format!("{}\n", czesci.join("\n"));
        if let Err(e) = fs::write(&znane, tresc.as_bytes()) {
            wypisz_blad(&format!("Traceback (most recent call last):\n  OSError: {e}"));
            return 1;
        }
        wypisz(&format!(
            "dopisane: {} (razem {})",
            if nowe.is_empty() { "nic".to_owned() } else { nowe.join(", ") },
            nazwy.len()
        ));
        return 0;
    }
    let bledy = sprawdz(&repo, &znane);
    for b in &bledy {
        wypisz(&format!("  ✗ {b}"));
    }
    wypisz(&format!("Wołania: {} błędów", bledy.len()));
    if bledy.is_empty() { 0 } else { 1 }
}
