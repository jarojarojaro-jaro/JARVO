//! Wspólne pomocniki build floty: wynik z `SystemExit`/błędem rdzenia, środowisko, pliki, JSON/YAML, gzip, git.

pub use jarvo_fundament::wspolne::{as_posix, pole, prawda};
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use flate2::Compression;
use flate2::GzBuilder;
use regex::Regex;
use serde_json::Value;
use sha2::{Digest, Sha256};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::tekst::linie as linie_pythona;
use jarvo_fundament::{proces, system};

use crate::yaml;

/// Wynik build floty: `SystemExit` z komunikatem (Python kończy kod 1 po wypisaniu) albo błąd rdzenia.
#[derive(Debug)]
pub enum BladBudowy {
    SystemExit(String),
    Rdzen(Blad),
}

impl BladBudowy {
    pub fn system_exit(komunikat: impl Into<String>) -> Self {
        BladBudowy::SystemExit(komunikat.into())
    }

    pub fn tekst(&self) -> String {
        match self {
            BladBudowy::SystemExit(t) => t.clone(),
            BladBudowy::Rdzen(b) => b.to_string(),
        }
    }
}

impl From<Blad> for BladBudowy {
    fn from(blad: Blad) -> Self {
        BladBudowy::Rdzen(blad)
    }
}

pub type Wynik<T> = Result<T, BladBudowy>;

/// `SystemExit(komunikat)` jak w Pythonie.
pub fn wyjscie<T>(komunikat: impl Into<String>) -> Wynik<T> {
    Err(BladBudowy::SystemExit(komunikat.into()))
}

/// `raise SystemExit(komunikat)` bez zwracania wartości.
pub fn system_exit(komunikat: impl Into<String>) -> BladBudowy {
    BladBudowy::SystemExit(komunikat.into())
}

/// Błąd YAML jako `Blad` (ValueError z komunikatem parsera).
pub fn blad_yaml(blad: yaml::BladYaml) -> BladBudowy {
    BladBudowy::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, blad.to_string()))
}

/// Odczyt UTF-8 z uniwersalnymi końcami linii jak `Path.read_text(encoding="utf-8")`.
pub fn czytaj_tekst(p: &Path) -> Result<String, Blad> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)
}

/// Odczyt UTF-8 z zamianą złych bajtów na U+FFFD (`errors="replace"`).
pub fn czytaj_tekst_zamien(p: &Path) -> Result<String, Blad> {
    let dane = przenosne::czytaj(p, 10)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

/// Zapis tekstu UTF-8 z LF (`path.write_text(..., encoding="utf-8", newline="\n")`).
pub fn zapisz(p: &Path, tekst: &str) -> Wynik<()> {
    fs::write(p, tekst.as_bytes()).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, p)))
}

/// `fl.write_json`: `json.dumps(data, ensure_ascii=False, indent=2) + "\n"` i katalogi rodziców.
pub fn write_json(p: &Path, dane: &Value) -> Wynik<()> {
    if let Some(rodzic) = p.parent() {
        fs::create_dir_all(rodzic).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, rodzic)))?;
    }
    let tekst = format!("{}\n", dumps(dane, false, false, Some(2)));
    zapisz(p, &tekst)
}

/// `shutil.copy2`: treść i prawa pliku (bez tworzenia katalogu rodzica).
pub fn kopiuj_plik(src: &Path, dst: &Path) -> Wynik<()> {
    let meta = fs::metadata(src).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, src)))?;
    fs::copy(src, dst).map_err(|e| BladBudowy::Rdzen(Blad::systemu2(e, src, dst)))?;
    let _ = fs::set_permissions(dst, meta.permissions());
    Ok(())
}

/// `shutil.copytree`: kopia drzewa z pomijaniem nazw wg `pomin`.
pub fn kopiuj_drzewo(src: &Path, dst: &Path, pomin: &dyn Fn(&str) -> bool, dirs_exist_ok: bool) -> Wynik<()> {
    if dst.exists() && !dirs_exist_ok {
        let e = std::io::Error::from_raw_os_error(17);
        return Err(BladBudowy::Rdzen(Blad::systemu(e, dst)));
    }
    let meta = fs::metadata(src).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, src)))?;
    if !meta.is_dir() {
        let e = std::io::Error::from_raw_os_error(20);
        return Err(BladBudowy::Rdzen(Blad::systemu(e, src)));
    }
    fs::create_dir_all(dst).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, dst)))?;
    let wpisy = fs::read_dir(src).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, src)))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, src)))?;
        let nazwa = wpis.file_name();
        let nazwa_tekst = nazwa.to_string_lossy();
        if pomin(&nazwa_tekst) {
            continue;
        }
        let zrodlo = wpis.path();
        let cel = dst.join(&nazwa);
        let m = fs::metadata(&zrodlo).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &zrodlo)))?;
        if m.is_dir() {
            kopiuj_drzewo(&zrodlo, &cel, pomin, true)?;
        } else {
            kopiuj_plik(&zrodlo, &cel)?;
        }
    }
    let _ = fs::set_permissions(dst, meta.permissions());
    Ok(())
}

/// `shutil.rmtree` z prawem zatrzymania (`fundament::usun_drzewo`).
pub fn usun_drzewo(p: &Path) -> Result<(), Blad> {
    jarvo_fundament::usun_drzewo::<Blad>(p, jarvo_fundament::Prawa::Zachowaj, &mut || Ok(()))
}

/// `jarvo skrypt build: remove_tree(path)`: usuwa stary wynik budowy, a przy braku praw (pliki innego użytkownika)
/// odkłada katalog na bok i próbuje dosprzątać starsze `.nazwa.old-*`.
pub fn remove_tree(path: &Path, log: &mut dyn FnMut(&str) -> Result<(), Blad>) -> Result<(), Blad> {
    if !path.exists() {
        return Ok(());
    }
    match usun_drzewo(path) {
        Ok(()) => Ok(()),
        Err(e) => {
            let brak_praw = e
                .zrodlo_systemu()
                .map(|io| io.kind() == std::io::ErrorKind::PermissionDenied)
                == Some(true);
            if !brak_praw {
                return Err(e);
            }
            let parent = path.parent().unwrap_or_else(|| Path::new("."));
            let nazwa = path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let czas = chrono::Local::now().format("%Y%m%d%H%M%S").to_string();
            let trash = parent.join(format!(".{nazwa}.old-{czas}"));
            fs::rename(path, &trash).map_err(|e2| Blad::systemu2(e2, path, &trash))?;
            let trash_nazwa = trash
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            log(&format!(
                "  ! {} miał pliki innego użytkownika: odłożony do {} (usuń ręcznie: sudo rm -rf)",
                path.display(),
                trash_nazwa
            ))?;
            let prefiks = format!(".{nazwa}.old-");
            if let Ok(wpisy) = fs::read_dir(parent) {
                for w in wpisy.flatten() {
                    let n = w.file_name().to_string_lossy().into_owned();
                    if n.starts_with(&prefiks) {
                        let _ = usun_drzewo(&w.path());
                    }
                }
            }
            Ok(())
        }
    }
}

/// `fleetlib.load_yaml`: odczyt i parsowanie YAML.
pub fn wczytaj_yaml(p: &Path) -> Wynik<Value> {
    let tekst = czytaj_tekst(p)?;
    yaml::parsuj(&tekst).map_err(blad_yaml)
}

/// `fleetlib.loads_yaml`.
pub fn parsuj_yaml(tekst: &str) -> Wynik<Value> {
    yaml::parsuj(tekst).map_err(blad_yaml)
}

/// `fleetlib.dump_yaml`.
pub fn dump_yaml(v: &Value) -> String {
    yaml::dump(v)
}

/// `str(x)` z JSON.
pub fn jako_tekst(v: &Value) -> String {
    tekst_pythona(v)
}

/// Pole tekstowe mapy (tylko gdy napis).
pub fn pole_str<'a>(v: &'a Value, klucz: &str) -> Option<&'a str> {
    pole(v, klucz).and_then(Value::as_str)
}

/// `str(v.get(klucz) or "")`.
pub fn pole_or_tekst(v: &Value, klucz: &str) -> String {
    match pole(v, klucz) {
        Some(x) if prawda(x) => jako_tekst(x),
        _ => String::new(),
    }
}

/// Lista napisów z wartości (jak `[str(x) for x in lista]`).
pub fn lista_tekstow(v: &Value) -> Vec<String> {
    match v {
        Value::Array(a) => a.iter().map(jako_tekst).collect(),
        Value::Null => Vec::new(),
        inne => vec![jako_tekst(inne)],
    }
}

/// Wartość listy z `v.get(klucz) or []`.
pub fn lista_pola(v: &Value, klucz: &str) -> Vec<Value> {
    match pole(v, klucz) {
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    }
}

/// Porównanie wartości JSON jak `==` w Pythonie (słowniki bez względu na kolejność kluczy, 1 == 1.0).
pub fn rowne_py(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::Null, Value::Null) => true,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Number(x), Value::Number(y)) => {
            if let (Some(i), Some(j)) = (x.as_i64(), y.as_i64()) {
                i == j
            } else if let (Some(u), Some(v)) = (x.as_u64(), y.as_u64()) {
                u == v
            } else {
                x.as_f64() == y.as_f64()
            }
        }
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Array(x), Value::Array(y)) => x.len() == y.len() && x.iter().zip(y).all(|(p, q)| rowne_py(p, q)),
        (Value::Object(x), Value::Object(y)) => {
            x.len() == y.len() && x.iter().all(|(k, v)| y.get(k).is_some_and(|w| rowne_py(v, w)))
        }
        _ => false,
    }
}

/// `fnmatch.fnmatchcase` (bez względu na system, wielkość liter znacząca): `*`, `?`, `[abc]`, `[!abc]`, `[a-z]`.
pub fn fnmatchcase(nazwa: &str, wzor: &str) -> bool {
    let n: Vec<char> = nazwa.chars().collect();
    let w: Vec<char> = wzor.chars().collect();
    let mut pamiec: HashMap<(usize, usize), bool> = HashMap::new();
    fn dopasuj(n: &[char], w: &[char], i: usize, j: usize, pamiec: &mut HashMap<(usize, usize), bool>) -> bool {
        if let Some(&wynik) = pamiec.get(&(i, j)) {
            return wynik;
        }
        let wynik = if j == w.len() {
            i == n.len()
        } else {
            match w[j] {
                '*' => {
                    let mut k = j;
                    while k < w.len() && w[k] == '*' {
                        k += 1;
                    }
                    if k == w.len() {
                        true
                    } else {
                        (i..=n.len()).any(|x| dopasuj(n, w, x, k, pamiec))
                    }
                }
                '?' => i < n.len() && dopasuj(n, w, i + 1, j + 1, pamiec),
                '[' => {
                    let mut k = j + 1;
                    let negacja = k < w.len() && (w[k] == '!' || w[k] == '^');
                    if negacja {
                        k += 1;
                    }
                    let poczatek = k;
                    if k < w.len() && w[k] == ']' {
                        k += 1;
                    }
                    while k < w.len() && w[k] != ']' {
                        k += 1;
                    }
                    if k >= w.len() {
                        i < n.len() && n[i] == '[' && dopasuj(n, w, i + 1, j + 1, pamiec)
                    } else if i >= n.len() {
                        false
                    } else {
                        let c = n[i];
                        let mut trafienie = false;
                        let mut p = poczatek;
                        while p < k {
                            if p + 2 < k && w[p + 1] == '-' {
                                if w[p] <= c && c <= w[p + 2] {
                                    trafienie = true;
                                }
                                p += 3;
                            } else {
                                if w[p] == c {
                                    trafienie = true;
                                }
                                p += 1;
                            }
                        }
                        let pasuje = if negacja { !trafienie } else { trafienie };
                        pasuje && dopasuj(n, w, i + 1, k + 1, pamiec)
                    }
                }
                c => i < n.len() && n[i] == c && dopasuj(n, w, i + 1, j + 1, pamiec),
            }
        };
        pamiec.insert((i, j), wynik);
        wynik
    }
    dopasuj(&n, &w, 0, 0, &mut pamiec)
}

/// `shutil.ignore_patterns` jako predykat nazwy.
pub fn pomin_wg_wzorcow(wzorce: &[String]) -> impl Fn(&str) -> bool + '_ {
    move |nazwa: &str| wzorce.iter().any(|w| fnmatchcase(nazwa, w))
}

static RE_SLOWO: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z0-9_./:@%+=,-]+$").expect("wzorzec słowa polecenia"));

/// `build.slowo_polecenia`: program bez zmian, gdy ma same bezpieczne znaki, inaczej w podwójnym cudzysłowie.
pub fn slowo_polecenia(sciezka: &str) -> String {
    if RE_SLOWO.is_match(sciezka) {
        sciezka.to_owned()
    } else {
        format!("\"{sciezka}\"")
    }
}

/// Środowisko procesu/argumentu `env` z porządkiem i porównywaniem nazw jak `os.environ` (Windows bez wielkości liter).
#[derive(Debug, Clone, Default)]
pub struct Env {
    pary: Vec<(String, String)>,
}

impl Env {
    pub fn z_par(pary: &[(String, String)]) -> Self {
        let mut env = Env::default();
        for (k, v) in pary {
            env.ustaw(k, v);
        }
        env
    }

    pub fn pary(&self) -> &[(String, String)] {
        &self.pary
    }

    fn szukaj(&self, klucz: &str) -> Option<usize> {
        self.pary.iter().position(|(k, _)| {
            if cfg!(windows) {
                k.eq_ignore_ascii_case(klucz)
            } else {
                k == klucz
            }
        })
    }

    pub fn get(&self, klucz: &str) -> Option<&str> {
        self.szukaj(klucz).map(|i| self.pary[i].1.as_str())
    }

    pub fn ustaw(&mut self, klucz: &str, wartosc: &str) {
        if let Some(i) = self.szukaj(klucz) {
            self.pary[i].1 = wartosc.to_owned();
        } else {
            self.pary.push((klucz.to_owned(), wartosc.to_owned()));
        }
    }

    pub fn bez_prefiksu(&self, prefiks: &str) -> Env {
        Env {
            pary: self
                .pary
                .iter()
                .filter(|(k, _)| !k.starts_with(prefiks))
                .cloned()
                .collect(),
        }
    }

    pub fn iter(&self) -> impl Iterator<Item = &(String, String)> {
        self.pary.iter()
    }
}

/// Limit jednego programu w budowie (git, Python Hermesa). Pobranie źródła na wolnym łączu trwa minuty, a program,
/// który stoi pół godziny, już nie skończy i zatrzymałby instalację na zawsze.
pub const CZAS_PROCESU: Duration = Duration::from_secs(30 * 60);

/// `subprocess.run` bez powłoki z przechwyceniem wyjścia i środowiskiem `env`.
pub fn uruchom_program(program: &str, argumenty: &[String], cwd: Option<&Path>, env: &Env) -> Result<Output, Blad> {
    let mut cmd = Command::new(program);
    cmd.args(argumenty);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    cmd.env_clear();
    for (k, v) in env.iter() {
        cmd.env(k, v);
    }
    // Repozytorium, którego nie ma, to błąd, a nie pytanie o hasło, na które przy budowie nikt nie odpowie.
    cmd.env("GIT_TERMINAL_PROMPT", "0");
    wyjscie_w_limicie(&mut cmd, CZAS_PROCESU)
}

/// Wyjście programu bez wejścia; po limicie giną też jego procesy potomne.
pub fn wyjscie_w_limicie(cmd: &mut Command, limit: Duration) -> Result<Output, Blad> {
    let wynik = proces::proba(cmd.stdin(Stdio::null()), limit);
    let program = Path::new(cmd.get_program());
    wynik.map_err(|e| Blad::systemu(e, program))?.ok_or_else(|| {
        let nazwa = system::nazwa(program).to_string_lossy();
        Blad::komunikat(
            Rodzaj::Timeout,
            format!("{nazwa}: brak końca po {} min", limit.as_secs() / 60),
        )
    })
}

/// `_git` z `jarvo skrypt build`: `git …` z przechwyconym wyjściem (kod wyjścia sprawdza wołający).
pub fn git(argumenty: &[String], cwd: Option<&Path>, env: &Env) -> Result<Output, Blad> {
    uruchom_program("git", argumenty, cwd, env)
}

/// `gzip.compress(dane, compresslevel=poziom, mtime=0)`.
pub fn gzip_dane(dane: &[u8], poziom: u32) -> Result<Vec<u8>, Blad> {
    let mut enc = GzBuilder::new().mtime(0).write(Vec::new(), Compression::new(poziom));
    enc.write_all(dane).map_err(Blad::bez_sciezki)?;
    enc.finish().map_err(Blad::bez_sciezki)
}

/// SHA-256 w zapisie szesnastkowym.
pub fn sha256_hex(dane: &[u8]) -> String {
    let skrot = Sha256::digest(dane);
    jarvo_fundament::skrot::hex(&skrot)
}

/// Base64 standardowe z dopełnieniem (jak `base64.b64encode`).
pub fn base64(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(dane.len().div_ceil(3) * 4);
    for porcja in dane.chunks(3) {
        let b0 = porcja[0] as u32;
        let b1 = porcja.get(1).copied().unwrap_or(0) as u32;
        let b2 = porcja.get(2).copied().unwrap_or(0) as u32;
        let liczba = (b0 << 16) | (b1 << 8) | b2;
        out.push(char::from(ALFABET[((liczba >> 18) & 63) as usize]));
        out.push(char::from(ALFABET[((liczba >> 12) & 63) as usize]));
        if porcja.len() > 1 {
            out.push(char::from(ALFABET[((liczba >> 6) & 63) as usize]));
        } else {
            out.push('=');
        }
        if porcja.len() > 2 {
            out.push(char::from(ALFABET[(liczba & 63) as usize]));
        } else {
            out.push('=');
        }
    }
    out
}

/// `str.splitlines()` Pythona.
pub fn linie(s: &str) -> Vec<&str> {
    linie_pythona(s)
}

/// `Path(p).resolve()` (strict=False).
pub fn sciezka_resolve(p: &Path) -> Wynik<PathBuf> {
    system::realpath(p.as_os_str()).map_err(|e| BladBudowy::Rdzen(Blad::bez_sciezki(e)))
}

/// `os.path.expanduser` + `Path.resolve()` dla napisu.
pub fn rozwin_i_resolve(tekst: &str) -> Wynik<PathBuf> {
    let rozwin = system::rozwin_dom(OsStr::new(tekst)).map_err(BladBudowy::Rdzen)?;
    sciezka_resolve(&rozwin)
}

/// Nazwa pliku/katalogu (`Path.name`).
pub fn nazwa_path(p: &Path) -> String {
    jarvo_fundament::sciezka::nazwa_path(p)
}

/// Łączenie ścieżek z normalizacją pathlib.
pub fn zlacz(p: &Path, element: &str) -> PathBuf {
    jarvo_fundament::sciezka::zlacz(p, Path::new(element))
}

/// `Path(p).relative_to(przodek).as_posix()`.
pub fn wzgledna_posix(p: &Path, przodek: &Path) -> Option<String> {
    let p = system::pathlib(p.as_os_str());
    let przodek = system::pathlib(przodek.as_os_str());
    jarvo_fundament::sciezka::wzgledna(&p, &przodek)
        .ok()
        .map(|r| as_posix(&r))
}

/// `str.strip()` Pythona.
pub fn strip(s: &str) -> &str {
    system::py_strip(s)
}

/// `" ".join(str(x).split())`.
pub fn jednolinijkowy(v: &Value) -> String {
    jako_tekst(v)
        .split(system::py_isspace)
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(all(test, unix))]
mod testy {
    use std::time::Instant;

    use super::*;

    #[test]
    fn zawieszony_program_budowy_konczy_sie_w_limicie() {
        let mut cmd = Command::new("sh");
        cmd.args(["-c", "sleep 8 & wait"]);
        let start = Instant::now();
        let blad = wyjscie_w_limicie(&mut cmd, Duration::from_millis(300)).unwrap_err();
        assert!(start.elapsed() < Duration::from_secs(4));
        assert!(blad.to_string().starts_with("sh: brak końca po"), "{blad}");
    }
}
