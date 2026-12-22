//! Natywne wejście skryptu `indeks_przewodnikow.py`: INDEX.tsv przewodników Modern Web Guidance.
//!
//! Port `scripts/indeks_przewodnikow.py` (wyrocznia 0a30e08f): lock z `jarvo_build::fleet`, pliki
//! i git przez `std::process`, wzorce `regex`. Moduł wypisuje identyczny stdout i stderr oraz zwraca kod wyjścia.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use regex::Regex;

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::Value;

use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, Env, as_posix};
use jarvo_fundament::Blad;
use jarvo_fundament::Rodzaj;
use jarvo_fundament::json::{tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::{nazwa_path, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

const ZRODLO: &str = "modern-web-guidance";
const AGENT: &str = "jarvo-web";
const LIMIT_OPISU: usize = 220;

const OPIS: &str = r#"INDEX.tsv nakładki `modern-web-guidance` (jarvo-web): lokalna wyszukiwarka przewodników Modern Web Guidance.

    python3 scripts/indeks_przewodnikow.py <klon modern-web-guidance na commicie z locka>

Wejście: klon repo dystrybucji (https://github.com/GoogleChrome/modern-web-guidance) na commicie `rev` źródła
`modern-web-guidance` z vendor/skills.lock.yaml (skrypt sprawdza HEAD). Wyjście: INDEX.tsv w skillu własnym, nad
którym leży wpis locka (`dest` = web/modern-web-guidance/upstream), wiersz na przewodnik, posortowane po id:

    id <TAB> tytuł (H1) <TAB> opis <TAB> upstream/guides/<kategoria>/<id>.md

Opis = opis z listy przewodników w README dystrybucji (ten sam co w wyszukiwarce CLI upstreamu); przewodnik spoza
listy dostaje pierwsze zdanie swojego tekstu (≤ 220 znaków). Wynik zależy tylko od plików klonu (deterministyczny).

Po zmianie `rev` w locku: przejrzyj diff upstreamu, sklonuj nowy commit, uruchom ten skrypt i dołącz zmieniony
INDEX.tsv do tego samego commita. Build (scripts/build.py) zatrzymuje się, gdy indeks nie pasuje do przewodników.
"#;

static WPIS_README: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?m)^- \*\*\[([^\]]+)\]\([^)]*\)\*\*: (.+)$").expect("wzorzec listy przewodników w README")
});
static LISTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^(?:[-*+]|\d+\.)\s")).expect("wzorzec listy"));
static NUMER_SEKCJI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^\d+\.\s*")).expect("wzorzec numeru sekcji"));
static ZDANIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^(.+?[.!?])(\s|$)")).expect("wzorzec pierwszego zdania"));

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

fn wypisz_blad(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(komunikat) => {
            wypisz_stderr(&format!("{komunikat}\n"));
        }
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
        }
    }
    1
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return system::pathlib(&v);
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("vendor").join("skills.lock.yaml").is_file()
            || p.join("scripts").join("indeks_przewodnikow.py").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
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

fn pole_mapy<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladSkryptu> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| BladSkryptu::z_rdzenia(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

fn obetnij(zdanie: String, lista: bool) -> String {
    if zdanie.chars().count() <= LIMIT_OPISU {
        return zdanie;
    }
    let krotsze: String = zdanie.chars().take(LIMIT_OPISU - 1).collect();
    let obciete = if lista {
        krotsze.trim_end_matches([' ', ';'])
    } else {
        krotsze.trim_end_matches(system::py_isspace)
    };
    format!("{obciete}…")
}

fn pierwsze_zdanie(tekst: &str) -> String {
    let mut w_kodzie = false;
    let mut akapit: Vec<String> = Vec::new();
    for linia in linie(tekst) {
        let lewa = linia.trim_start_matches(system::py_isspace);
        if lewa.starts_with("```") {
            w_kodzie = !w_kodzie;
            continue;
        }
        if w_kodzie || linia.starts_with('#') {
            continue;
        }
        let przycieta = system::py_strip(linia);
        if !przycieta.is_empty() {
            akapit.push(przycieta.to_owned());
        } else if !akapit.is_empty() {
            break;
        }
    }
    if !akapit.is_empty() && LISTA.is_match(&akapit[0]) {
        let sekcje: Vec<String> = linie(tekst)
            .into_iter()
            .filter(|l| l.starts_with("## "))
            .map(|l| {
                let reszta = system::py_strip(&l[3..]);
                NUMER_SEKCJI.replace(reszta, "").into_owned()
            })
            .filter(|s| {
                let male = s.to_lowercase();
                male != "table of contents" && male != "overview"
            })
            .collect();
        let zdanie = sekcje.join("; ");
        return obetnij(zdanie, true);
    }
    let polaczone = akapit.join(" ");
    let mut zdanie = pole(&polaczone);
    if let Some(caps) = ZDANIE.captures(&zdanie)
        && let Some(m) = caps.get(1) {
            zdanie = m.as_str().to_owned();
        }
    obetnij(zdanie, false)
}

fn rdzen_nazwy(p: &Path) -> String {
    let name = nazwa_path(p);
    if let Some(i) = name.rfind('.') {
        let stem = &name[..i];
        if stem.chars().any(|c| c != '.') {
            return stem.to_owned();
        }
    }
    name
}

fn klucz_sciezki(p: &Path) -> Vec<String> {
    p.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy().into_owned();
            if cfg!(windows) { s.to_lowercase() } else { s }
        })
        .collect()
}

fn zbierz_md(katalog: &Path, out: &mut Vec<PathBuf>) {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return;
    };
    for wpis in wpisy.flatten() {
        let p = wpis.path();
        let Ok(meta) = fs::metadata(&p) else {
            continue;
        };
        if meta.is_dir() {
            zbierz_md(&p, out);
        } else if meta.is_file() {
            let nazwa = wpis.file_name();
            let nazwa = nazwa.to_string_lossy();
            let pasuje = if cfg!(windows) {
                nazwa.to_lowercase().ends_with(".md")
            } else {
                nazwa.ends_with(".md")
            };
            if pasuje {
                out.push(p);
            }
        }
    }
}

fn wiersze(
    klon: &Path,
    sciezka: &str,
    prefiks: &str,
) -> Result<Vec<(String, String, String, String)>, BladSkryptu> {
    let readme = zlacz(klon, "README.md");
    let tekst_readme = przenosne::czytaj_tekst(&readme, Kodowanie::Utf8, 10).map_err(BladSkryptu::z_rdzenia)?;
    let mut opisy: HashMap<String, String> = HashMap::new();
    for caps in WPIS_README.captures_iter(&tekst_readme) {
        let id = caps.get(1).map(|m| m.as_str().to_owned()).unwrap_or_default();
        let opis = caps.get(2).map(|m| pole(m.as_str())).unwrap_or_default();
        opisy.insert(id, opis);
    }
    let skill = zlacz(klon, sciezka);
    let guides = zlacz(&skill, "guides");
    let mut pliki: Vec<PathBuf> = Vec::new();
    zbierz_md(&guides, &mut pliki);
    pliki.sort_by_key(|a| klucz_sciezki(a));
    let mut out: Vec<(String, String, String, String)> = Vec::with_capacity(pliki.len());
    for md in pliki {
        let tekst = przenosne::czytaj_tekst(&md, Kodowanie::Utf8, 10).map_err(BladSkryptu::z_rdzenia)?;
        let id = rdzen_nazwy(&md);
        let tytul = linie(&tekst)
            .into_iter()
            .find(|l| l.starts_with("# "))
            .map(|l| pole(&l[2..]))
            .unwrap_or_else(|| id.clone());
        let opis = match opisy.get(&id) {
            Some(s) if !s.is_empty() => s.clone(),
            _ => pierwsze_zdanie(&tekst),
        };
        let rel = wzgledna(&md, &skill).map_err(BladSkryptu::z_rdzenia)?;
        let sciezka_w = format!("{prefiks}/{}", as_posix(&rel));
        out.push((id, tytul, opis, sciezka_w));
    }
    let mut ids: Vec<&str> = out.iter().map(|w| w.0.as_str()).collect();
    ids.sort_unstable();
    ids.dedup();
    if ids.len() != out.len() {
        return Err(BladSkryptu::SystemExit(
            "zduplikowane id przewodników: indeks po id byłby niejednoznaczny".to_owned(),
        ));
    }
    out.sort();
    Ok(out)
}

fn opis_bledu_git(status: std::process::ExitStatus) -> String {
    if let Some(k) = status.code() {
        return format!("Command '['git', 'rev-parse', 'HEAD']' returned non-zero exit status {k}.");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        let sygnal = status.signal().unwrap_or(0);
        let nazwa = match sygnal {
            1 => "SIGHUP",
            2 => "SIGINT",
            3 => "SIGQUIT",
            6 => "SIGABRT",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            13 => "SIGPIPE",
            14 => "SIGALRM",
            15 => "SIGTERM",
            _ => "SIGUNKNOWN",
        };
        format!("Command '['git', 'rev-parse', 'HEAD']' died with <Signals.{nazwa}: {sygnal}>.")
    }
    #[cfg(not(unix))]
    {
        "Command '['git', 'rev-parse', 'HEAD']' died.".to_owned()
    }
}

fn blad_katalogu(klon: &Path) -> Option<BladSkryptu> {
    if klon.is_dir() {
        return None;
    }
    let klasa = if cfg!(windows) { "WindowsPath" } else { "PosixPath" };
    let opis = format!("{klasa}({})", system::repr_napisu(&tekst_sciezki(klon)));
    if klon.exists() {
        Some(BladSkryptu::wyjatek(
            "NotADirectoryError",
            format!("[Errno 20] Not a directory: {opis}"),
        ))
    } else {
        Some(BladSkryptu::wyjatek(
            "FileNotFoundError",
            format!("[Errno 2] No such file or directory: {opis}"),
        ))
    }
}

fn uruchom_wewnetrznie(argv: &[String]) -> Result<i32, BladSkryptu> {
    if argv.len() != 1 {
        wypisz_stdout(&format!("{OPIS}\n"));
        return Ok(1);
    }
    let klon = system::pathlib(OsStr::new(&argv[0]));
    let repo = korzen_repo();
    let env = env_procesu();
    let lock = fleet::load_lock(&repo, &env, None).map_err(BladSkryptu::z_budowy)?;
    let rev_val = pole_mapy(&lock, "sources")?;
    let rev_val = pole_mapy(rev_val, ZRODLO)?;
    let rev_val = pole_mapy(rev_val, "rev")?;
    let (rev_str, rev_tekst) = match rev_val {
        Value::String(s) => (Some(s.as_str()), s.clone()),
        inne => (None, tekst_pythona(inne)),
    };

    if let Some(blad) = blad_katalogu(&klon) {
        return Err(blad);
    }
    let mut cmd = Command::new("git");
    cmd.args(["rev-parse", "HEAD"])
        .current_dir(&klon)
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let out = match cmd.output() {
        Ok(out) => out,
        Err(e) => {
            let p = if klon.is_dir() { Path::new("git") } else { klon.as_path() };
            return Err(BladSkryptu::z_rdzenia(Blad::systemu(e, p)));
        }
    };
    if !out.status.success() {
        return Err(BladSkryptu::wyjatek("CalledProcessError", opis_bledu_git(out.status)));
    }
    let stdout = std::str::from_utf8(&out.stdout)
        .map_err(|e| BladSkryptu::z_rdzenia(Blad::utf8(&out.stdout, e)))?;
    let nowe = przenosne::nowe_linie(stdout);
    let head = system::py_strip(&nowe).to_owned();
    let rozne = match rev_str {
        Some(rev) => head != rev,
        None => true,
    };
    if rozne {
        let klon_tekst = tekst_sciezki(&klon);
        return Err(BladSkryptu::SystemExit(format!(
            "klon jest na {head}, lock wymaga {rev_tekst} (git -C {klon_tekst} checkout {rev_tekst})"
        )));
    }
    let rev = rev_str.unwrap_or("");

    let agents = pole_mapy(&lock, "agents")?;
    let lista_agenta = pole_mapy(agents, AGENT)?;
    let lista = lista_agenta.as_array().ok_or_else(|| {
        BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(lista_agenta)),
        )
    })?;
    let mut wpis: Option<&Value> = None;
    for e in lista {
        let zrodlo = pole_mapy(e, "source")?;
        if zrodlo.as_str() == Some(ZRODLO) {
            wpis = Some(e);
            break;
        }
    }
    let wpis = wpis.ok_or_else(|| BladSkryptu::wyjatek("StopIteration", ""))?;
    let dest_val = pole_mapy(wpis, "dest")?;
    let dest = match dest_val {
        Value::String(s) => s.as_str(),
        inne => {
            return Err(BladSkryptu::wyjatek(
                "AttributeError",
                format!("'{}' object has no attribute 'rsplit'", typ_pythona(inne)),
            ));
        }
    };
    let Some((nakladka, podkatalog)) = dest.rsplit_once('/') else {
        return Err(BladSkryptu::wyjatek(
            "ValueError",
            "not enough values to unpack (expected 2, got 1)",
        ));
    };
    let sciezka_val = pole_mapy(wpis, "path")?;
    let sciezka = match sciezka_val {
        Value::String(s) => s.as_str(),
        inne => {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    typ_pythona(inne)
                ),
            ));
        }
    };
    let profiles = zlacz(&repo, "profiles");
    let cel = zlacz_wiele(&profiles, &[AGENT, "skills", nakladka, "INDEX.tsv"]);
    let tabela = wiersze(&klon, sciezka, podkatalog)?;
    let mut tresc = String::new();
    for w in &tabela {
        tresc.push_str(&w.0);
        tresc.push('\t');
        tresc.push_str(&w.1);
        tresc.push('\t');
        tresc.push_str(&w.2);
        tresc.push('\t');
        tresc.push_str(&w.3);
        tresc.push('\n');
    }
    fs::write(&cel, tresc.as_bytes()).map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &cel)))?;
    let rel = wzgledna(&cel, &repo).map_err(BladSkryptu::z_rdzenia)?;
    let rev_krotkie: String = rev.chars().take(7).collect();
    wypisz_stdout(&format!(
        "{}: {} przewodników (rev {rev_krotkie})\n",
        as_posix(&rel),
        tabela.len()
    ));
    Ok(0)
}

/// Uruchamia `indeks_przewodnikow.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `indeks_przewodnikow.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    match uruchom_wewnetrznie(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
