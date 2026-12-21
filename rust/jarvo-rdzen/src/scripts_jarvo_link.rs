//! Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).
//!
//! `scripts/jarvo_link.py` wypisuje adres działający w przeglądarce właściciela: strona HTML z CSS/JS/obrazkami obok,
//! obraz, PDF, wideo, tekst. Katalog oznacza jego `index.html`. Tylko pliki z
//! `<JARVO_DIR>/{workspaces,missions,knowledge,inbox}`. Link jest ważny 7 dni; ten sam katalog dostaje ten sam link.
//! Podgląd stron słucha na 127.0.0.1 i, gdy panel jest w sieci Tailscale, także na jego adresie w sieci (wtedy link ma
//! ten adres). Ekran telefonu pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`).

use std::collections::hash_map::RandomState;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::hash::{BuildHasher, Hasher};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{dumps, float_json, prawdziwa, typ_pythona};
use crate::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, z_nazwa, zlacz, zlacz_wiele};
use crate::przenosne::{self, Kodowanie, Zamek};
use crate::sciezki::{MACOS, WINDOWS};
use crate::system;

/// Katalogi podglądu pod katalogiem Jarva.
pub const PREVIEW_ROOTS: [&str; 4] = ["workspaces", "missions", "knowledge", "inbox"];
/// Załączniki kart kanbana obok katalogu Jarva.
pub const PREVIEW_KANBAN: [(&str, &str); 2] = [("kanban", "attachments"), ("kanban", "workspaces")];
/// Nazwy katalogów, od których liczymy stronę: ścieżki absolutne w zbudowanym serwisie działają.
pub const SITE_DIRS: [&str; 7] = ["out", "dist", "build", "public", "site", "_site", "www"];
/// Ważność linku podglądu.
pub const LINK_TTL: f64 = 7.0 * 86400.0;
/// Najwięcej linków w pliku `preview-links.json`.
pub const LINKS_MAX: usize = 500;
/// Adres podglądu, gdy nie ma zmiennej i pliku `state/preview.json`.
pub const DOMYSLNY_URL: &str = "http://127.0.0.1:9120";
/// Alias ścieżek danych z dawnych rozmów.
pub const ALIAS_DANYCH: &str = "/opt/data";

/// Pomoc polecenia `scripts/jarvo_link.py -h` (dawny `__doc__.strip()`).
pub const POMOC: &str = "Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).\n\n    python3 scripts/jarvo_link.py <plik albo katalog> [...]\n\nWypisuje adres, który działa w przeglądarce użytkownika: strona HTML z CSS/JS/obrazkami obok, obraz, PDF, wideo, tekst.\nKatalog oznacza jego index.html. Tylko pliki z <JARVO_DIR>/{workspaces,missions,knowledge,inbox}.\nLink jest ważny 7 dni; ten sam katalog dostaje ten sam link.\nPodgląd stron słucha na 127.0.0.1 i, gdy panel jest w sieci Tailscale, także na jego adresie w sieci (wtedy link\nma ten adres). Ekran telefonu pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`).";

static PLIK_POSWIADCZEN_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"(?:^|[\s/"'=:(<])(?:[\w.-]*\.env|\.env(?:\.[\w-]+)?|\.envrc|auth\.json|[\w.-]+\.token|body_token|adbkey|state\.db(?:-wal|-shm)?|[\w.-]+\.(?:keystore|jks|p12|pfx|sekret|klucz)|[\w.-]+-token|id_(?:rsa|ed25519|ecdsa|dsa))(?:$|[\s"';|)&>,])"#,
    )
    .expect("wzorzec plików z poświadczeniami")
});
static PLIK_POSWIADCZEN_2: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r#"/(?:[\w.-]+\.(?:pem|key)|(?:[\w.-]*[._-])?credentials(?:\.\w+)?|\.netrc|\.git-credentials|\.pypirc|Cookies|Login Data(?: For Account)?|Web Data|Local State)(?:$|[\s"';|)&>,])"#,
    )
    .expect("wzorzec kluczy i danych logowania")
});
static SSH_ZNACZNIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.ssh/").expect("wzorzec .ssh/"));
static SSH_WYLACZONE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:config\b|[\w.-]+\.pub\b)").expect("wzorzec wyjątków .ssh/"));
static PROC_ENVIRON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/proc/[^/\s]+/environ\b").expect("wzorzec /proc/.../environ"));
const POUFNE_FRAGMENTY: [&str; 7] = [
    ".secrets/",
    ".config/gh/",
    "deploy3/",
    ".vnc/",
    ".agy-konta/",
    ".local/share/keyrings/",
    ".gnupg/",
];

fn zmienna(nazwa: &str) -> Option<OsString> {
    std::env::var_os(nazwa).filter(|w| !w.is_empty())
}

fn z_dyskiem_str(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b.len() == 2 || b[2] == b'\\' || b[2] == b'/')
}

fn jako_tekst(korzen: &Path) -> String {
    let p = system::pathlib(korzen.as_os_str());
    let s = p.to_string_lossy().into_owned();
    let mut s = if z_dyskiem_str(&s) || WINDOWS {
        s.replace('\\', "/")
    } else {
        s
    };
    while s.ends_with('/') {
        s.pop();
    }
    if s.is_empty() { "/".to_owned() } else { s }
}

/// `sciezki.na_dysk`: ścieżka z tekstu albo z przeglądarki na tym komputerze (`/opt/data/...` pod korzeniem danych,
/// zapis Git Bash `/c/...` jako `C:/...` tylko przy korzeniu z literą dysku); inna bez zmian.
pub fn na_dysk(raw: &str, korzen: &Path) -> String {
    let k = jako_tekst(korzen);
    if k != ALIAS_DANYCH && (raw == ALIAS_DANYCH || raw.starts_with("/opt/data/")) {
        return format!("{k}{}", &raw[ALIAS_DANYCH.len()..]);
    }
    if z_dyskiem_str(&k) {
        let b = raw.as_bytes();
        if b.len() >= 2 && b[0] == b'/' && b[1].is_ascii_alphabetic() && (b.len() == 2 || b[2] == b'/') {
            let litera = char::from(b[1]).to_ascii_uppercase();
            let reszta = &raw[2..];
            let reszta = if reszta.is_empty() { "/" } else { reszta };
            return format!("{litera}:{reszta}");
        }
    }
    raw.to_owned()
}

/// Domyślny katalog danych w układzie natywnym (`<dane>`).
pub fn domyslne_dane() -> Result<PathBuf, Blad> {
    if let Some(root) = zmienna("JARVO_ROOT") {
        let p = system::rozwin_dom(&root)?;
        return Ok(zlacz(&p, "dane"));
    }
    if WINDOWS {
        let baza = match zmienna("LOCALAPPDATA") {
            Some(v) => system::pathlib(&v),
            None => {
                let dom = match zmienna("USERPROFILE") {
                    Some(v) => system::pathlib(&v),
                    None => system::dom()?,
                };
                zlacz_wiele(&dom, &["AppData", "Local"])
            }
        };
        return Ok(zlacz_wiele(&baza, &["Jarvo", "dane"]));
    }
    if MACOS {
        return Ok(zlacz_wiele(&system::dom()?, &[".jarvo", "dane"]));
    }
    let baza = match zmienna("XDG_DATA_HOME") {
        Some(v) => system::pathlib(&v),
        None => zlacz_wiele(&system::dom()?, &[".local", "share"]),
    };
    Ok(zlacz_wiele(&baza, &["jarvo", "dane"]))
}

/// Korzeń danych Hermesa (`HERMES_HOME`, domyślnie układ natywny). Wykonawca karty działa z `HERMES_HOME` profilu
/// (`<korzeń>/profiles/<agent>`), a dane floty leżą w `<korzeń>/jarvo`.
pub fn korzen_danych(home: Option<&OsStr>) -> Result<PathBuf, Blad> {
    let raw = match home {
        Some(h) => h.to_os_string(),
        None => match zmienna("HERMES_HOME") {
            Some(v) => v,
            None => domyslne_dane()?.into_os_string(),
        },
    };
    let h = system::pathlib(&raw);
    let rodzic = rodzic_pathlib(&h);
    if nazwa_path(&rodzic) == "profiles" {
        Ok(rodzic_pathlib(&rodzic))
    } else {
        Ok(h)
    }
}

/// `core.HOME` z `hq_core`: korzeń danych z `HERMES_HOME` albo układu natywnego.
pub fn home() -> Result<PathBuf, Blad> {
    korzen_danych(None)
}

/// `core.JARVO_DIR`: katalog Jarva z `JARVO_DATA_DIR` albo `<HOME>/jarvo`.
pub fn jarvo_dir() -> Result<PathBuf, Blad> {
    let home = home()?;
    Ok(match std::env::var_os("JARVO_DATA_DIR") {
        Some(v) => system::pathlib(&v),
        None => zlacz(&home, "jarvo"),
    })
}

/// `core.LINKS_FILE`: wspólny plik tokenów podglądu (`state/preview-links.json`).
pub fn links_file() -> Result<PathBuf, Blad> {
    Ok(zlacz_wiele(&jarvo_dir()?, &["state", "preview-links.json"]))
}

/// Zakresy katalogów, z których wolno pokazać plik (`core.Roots`).
#[derive(Debug, Clone)]
pub struct Roots {
    pub jarvo_dir: PathBuf,
    pub korzen: PathBuf,
}

impl Roots {
    pub fn domyslne() -> Result<Self, Blad> {
        Ok(Roots {
            jarvo_dir: jarvo_dir()?,
            korzen: home()?,
        })
    }

    pub fn allowed(&self) -> Result<Vec<PathBuf>, Blad> {
        let mut wynik = Vec::with_capacity(PREVIEW_ROOTS.len() + PREVIEW_KANBAN.len());
        for r in PREVIEW_ROOTS {
            let p = zlacz(&self.jarvo_dir, r);
            wynik.push(system::realpath(p.as_os_str()).map_err(Blad::bez_sciezki)?);
        }
        let rodzic = rodzic_pathlib(&self.jarvo_dir);
        for (a, b) in PREVIEW_KANBAN {
            let p = zlacz_wiele(&rodzic, &[a, b]);
            wynik.push(system::realpath(p.as_os_str()).map_err(Blad::bez_sciezki)?);
        }
        Ok(wynik)
    }
}

fn as_posix(p: &Path) -> String {
    let p = system::pathlib(p.as_os_str());
    let tekst = p.to_string_lossy();
    if WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    }
}

/// Czy tekst wskazuje plik z poświadczeniami (kopia `ochrona.poufny_krok`).
pub fn poufny_krok(tekst: &str) -> bool {
    if PLIK_POSWIADCZEN_1.is_match(tekst) || PLIK_POSWIADCZEN_2.is_match(tekst) || PROC_ENVIRON.is_match(tekst) {
        return true;
    }
    if POUFNE_FRAGMENTY.iter().any(|f| tekst.contains(f)) {
        return true;
    }
    let mut start = 0;
    while let Some(m) = SSH_ZNACZNIK.find_at(tekst, start) {
        if !SSH_WYLACZONE.is_match(&tekst[m.end()..]) {
            return true;
        }
        start = m.end();
        if start >= tekst.len() {
            break;
        }
    }
    false
}

fn rozwiaz_stale(p: &Path) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    let real = system::realpath(p.as_os_str()).map_err(Blad::bez_sciezki)?;
    fs::metadata(&real).map_err(|e| Blad::systemu(e, &real))?;
    Ok(system::pathlib(real.as_os_str()))
}

/// `core.safe_path`: ścieżka pliku do podglądu, tylko wewnątrz dozwolonych katalogów (bez `../` i symlinków na
/// zewnątrz). Przyjmuje też alias `/opt/data/...` i zapis Git Bash `/c/...`; plik z poświadczeniami jest odrzucany.
pub fn safe_path(raw: &str, roots: &Roots) -> Result<Option<PathBuf>, Blad> {
    if raw.is_empty() || raw.contains('\0') {
        return Ok(None);
    }
    let przetworzona = na_dysk(raw, &roots.korzen);
    let p = system::pathlib(OsStr::new(&przetworzona));
    let Ok(f) = rozwiaz_stale(&p) else {
        return Ok(None);
    };
    for root in roots.allowed()? {
        if wzgledna(&f, &root).is_ok() {
            return Ok(if f.is_file() && !poufny_krok(&as_posix(&f)) {
                Some(f)
            } else {
                None
            });
        }
    }
    Ok(None)
}

/// `core.site_root`: katalog serwowany jako strona dla pliku, najbliższy przodek o nazwie z `SITE_DIRS` (do 4
/// poziomów w górę, nie wyżej niż dozwolone katalogi), inaczej katalog pliku.
pub fn site_root(file: &Path, roots: &Roots) -> Result<PathBuf, Blad> {
    let file = system::pathlib(file.as_os_str());
    let allowed = roots.allowed()?;
    let mut d = rodzic_pathlib(&file);
    for _ in 0..4 {
        let wewnatrz = allowed.iter().any(|r| wzgledna(&d, r).is_ok() && &d != r);
        if !wewnatrz {
            break;
        }
        let nazwa = nazwa_path(&d).to_lowercase();
        if SITE_DIRS.contains(&nazwa.as_str()) {
            return Ok(d);
        }
        let nast = rodzic_pathlib(&d);
        if nast == d {
            break;
        }
        d = nast;
    }
    Ok(rodzic_pathlib(&file))
}

/// `core.links_load`: zawartość pliku linków albo `{}` (błąd odczytu, dekodowania, JSON albo inny typ niż słownik).
pub fn links_load(path: &Path) -> Map<String, Value> {
    let p = system::pathlib(path.as_os_str());
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10) else {
        return Map::new();
    };
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    }
}

fn z_sufiksem(p: &Path, sufiks: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    let nazwa = nazwa_path(&p);
    if nazwa.is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst_sciezki(&p))),
        ));
    }
    let b = nazwa.as_bytes();
    let kropka = b.iter().rposition(|&x| x == b'.').filter(|&i| i > 0 && i + 1 < b.len());
    let nowa = match kropka {
        Some(i) => format!("{}{}", &nazwa[..i], sufiks),
        None => format!("{nazwa}{sufiks}"),
    };
    z_nazwa(&p, &nowa)
}

#[cfg(unix)]
fn czytaj_losowe(b: &mut [u8]) -> bool {
    use std::io::Read;
    fs::File::open("/dev/urandom").and_then(|mut f| f.read_exact(b)).is_ok()
}

#[cfg(not(unix))]
fn czytaj_losowe(_b: &mut [u8]) -> bool {
    false
}

fn losowe_z_hasza(n: usize) -> Vec<u8> {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    let stan = RandomState::new();
    let czas = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos() as u64)
        .unwrap_or(0);
    let pid = u64::from(std::process::id());
    let mut material = Vec::with_capacity(32);
    for i in 0..4u64 {
        let mut h = stan.build_hasher();
        h.write_u64(i);
        h.write_u64(czas);
        h.write_u64(pid);
        h.write_u64(LICZNIK.fetch_add(1, Ordering::Relaxed));
        material.extend_from_slice(&h.finish().to_le_bytes());
    }
    let skrot = Sha256::digest(&material);
    skrot[..n].to_vec()
}

fn base64url(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for chunk in dane.chunks(3) {
        let b0 = u32::from(chunk[0]);
        let b1 = chunk.get(1).copied().map(u32::from).unwrap_or(0);
        let b2 = chunk.get(2).copied().map(u32::from).unwrap_or(0);
        let v = (b0 << 16) | (b1 << 8) | b2;
        wynik.push(char::from(ALFABET[((v >> 18) & 63) as usize]));
        wynik.push(char::from(ALFABET[((v >> 12) & 63) as usize]));
        if chunk.len() > 1 {
            wynik.push(char::from(ALFABET[((v >> 6) & 63) as usize]));
        }
        if chunk.len() > 2 {
            wynik.push(char::from(ALFABET[(v & 63) as usize]));
        }
    }
    wynik
}

fn token_urlsafe(bajty: usize) -> String {
    let mut dane = vec![0u8; bajty];
    if !czytaj_losowe(&mut dane) {
        dane = losowe_z_hasza(bajty);
    }
    base64url(&dane)
}

/// Token dla katalogu strony (`core.link_for`): ten sam, póki ważny jeszcze co najmniej pół terminu. Zapis pod
/// blokadą `przenosne::Zamek`, bo panel i agenci dopisują do tego samego pliku; katalog zapisany z „/”.
pub fn link_for(
    path: &Path,
    root: &Path,
    now: f64,
    ttl: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let path = system::pathlib(path.as_os_str());
    let root = system::pathlib(root.as_os_str());
    let rodzic = rodzic_pathlib(&path);
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let lock = z_sufiksem(&path, ".lock")?;
    let _blokada = Zamek::new(&lock, true).zajmij(przerwanie)?;
    let wczytane = links_load(&path);
    let mut pary: Vec<(String, Value, f64)> = Vec::new();
    for (tok, v) in wczytane {
        let Some(obj) = v.as_object() else {
            continue;
        };
        let exp = match obj.get("exp") {
            Some(x) => float_json(x)?,
            None => 0.0,
        };
        if exp > now {
            pary.push((tok, v, exp));
        }
    }
    let root_posix = as_posix(&root);
    for (tok, v, exp) in &pary {
        let Some(obj) = v.as_object() else {
            continue;
        };
        if obj.get("root").and_then(Value::as_str) == Some(root_posix.as_str()) && exp - now > ttl / 2.0 {
            return Ok(tok.clone());
        }
    }
    let tok = token_urlsafe(18);
    let mut wpis = Map::new();
    wpis.insert("root".to_owned(), Value::String(root_posix));
    let exp_nowy = now + ttl;
    wpis.insert(
        "exp".to_owned(),
        Number::from_f64(exp_nowy).map_or(Value::Null, Value::Number),
    );
    pary.push((tok.clone(), Value::Object(wpis), exp_nowy));
    if pary.len() > LINKS_MAX {
        pary.sort_by(|a, b| a.2.partial_cmp(&b.2).unwrap_or(std::cmp::Ordering::Equal));
        let start = pary.len() - LINKS_MAX;
        pary = pary.into_iter().skip(start).collect();
    }
    let mut mapa = Map::new();
    for (t, v, _) in pary {
        mapa.insert(t, v);
    }
    let tekst = dumps(&Value::Object(mapa), true, false, None);
    przenosne::zapisz_atomowo(&path, tekst.as_bytes(), None, 40)?;
    Ok(tok)
}

/// Katalog strony dla tokenu (`core.link_root`) albo `None` (brak tokenu, wygasł, zły token).
pub fn link_root(path: &Path, token: Option<&str>, now: f64) -> Result<Option<PathBuf>, Blad> {
    let token = match token {
        Some(t) if !t.is_empty() => t,
        _ => return Ok(None),
    };
    let dane = links_load(path);
    let Some(v) = dane.get(token) else {
        return Ok(None);
    };
    let Some(obj) = v.as_object() else {
        return Ok(None);
    };
    let exp = match obj.get("exp") {
        Some(x) => float_json(x)?,
        None => 0.0,
    };
    if exp <= now {
        return Ok(None);
    }
    let Some(root) = obj.get("root") else {
        return Err(Blad::komunikat(Rodzaj::BrakKlucza, "root"));
    };
    let Value::String(tekst) = root else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(root)),
        ));
    };
    Ok(Some(system::pathlib(OsStr::new(tekst.as_str()))))
}

fn base_url_z(env_wartosc: Option<&str>, klucz: &str, domyslny: &str, jarvo_dir: &Path) -> String {
    let z_pliku = || -> Option<String> {
        let p = zlacz_wiele(jarvo_dir, &["state", "preview.json"]);
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).ok()?;
        let info: Value = serde_json::from_str(&tekst).ok()?;
        let mapa = info.as_object()?;
        let pierwszy = if klucz == "url" { mapa.get("url_siec") } else { None };
        let wybrany = if pierwszy.is_some_and(prawdziwa) {
            pierwszy
        } else {
            mapa.get(klucz)
        };
        match wybrany {
            Some(Value::String(s)) if !s.is_empty() => Some(s.clone()),
            _ => None,
        }
    };
    let url = env_wartosc
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(z_pliku)
        .unwrap_or_else(|| domyslny.to_owned());
    url.trim_end_matches('/').to_owned()
}

/// `base_url`: adres serwera podglądu, jak widzi go przeglądarka; gdy panel jest w sieci Tailscale, adres w sieci
/// (`url_siec`), bo 127.0.0.1 nie otworzy się na telefonie właściciela.
pub fn base_url(env: &str, klucz: &str, domyslny: &str) -> Result<String, Blad> {
    let wartosc = std::env::var_os(env).map(|v| v.to_string_lossy().into_owned());
    if let Some(s) = wartosc.as_deref().filter(|s| !s.is_empty()) {
        return Ok(s.trim_end_matches('/').to_owned());
    }
    let jd = jarvo_dir()?;
    Ok(base_url_z(None, klucz, domyslny, &jd))
}

fn czas_teraz() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// `link`: adres podglądu pliku albo katalogu (`index.html`). Tylko pliki z dozwolonych katalogów; inaczej
/// `ValueError` z komunikatem jak w Pythonie.
pub fn link(
    raw: &str,
    roots: &Roots,
    now: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, Blad> {
    let p = system::rozwin_dom(OsStr::new(raw))?;
    let p = if p.is_dir() { zlacz(&p, "index.html") } else { p };
    let f = match safe_path(&p.to_string_lossy(), roots)? {
        Some(f) => f,
        None => {
            let jd = jarvo_dir()?;
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "{raw}: nie istnieje albo leży poza {}/{{workspaces,missions,knowledge,inbox}}",
                    tekst_sciezki(&jd)
                ),
            ));
        }
    };
    let root = site_root(&f, roots)?;
    let token = link_for(&links_file()?, &root, now, LINK_TTL, przerwanie)?;
    let baza = base_url("JARVO_PREVIEW_URL", "url", DOMYSLNY_URL)?;
    let rel = wzgledna(&f, &root)?;
    Ok(format!("{baza}/{token}/{}", as_posix(&rel)))
}

/// `main`: wypisuje linki dla argumentów; `-h`/`--help` albo brak argumentów wypisuje pomoc (kod 0 albo 2),
/// `ValueError` dla pliku wypisuje `✗ komunikat` na błędach i zwraca 1.
pub fn main(
    argv: &[String],
    wypisz: &mut dyn FnMut(&str, bool) -> Result<(), Blad>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, Blad> {
    if argv.is_empty() || argv[0] == "-h" || argv[0] == "--help" {
        wypisz(POMOC, false)?;
        return Ok(if argv.is_empty() { 2 } else { 0 });
    }
    let roots = Roots::domyslne()?;
    let now = czas_teraz();
    let mut bad = 0i32;
    for raw in argv {
        match link(raw, &roots, now, przerwanie) {
            Ok(url) => wypisz(&url, false)?,
            Err(blad)
                if matches!(
                    blad,
                    Blad::Komunikat {
                        rodzaj: Rodzaj::ZlaWartosc,
                        ..
                    }
                ) =>
            {
                wypisz(&format!("✗ {blad}"), true)?;
                bad += 1;
            }
            Err(blad) => return Err(blad),
        }
    }
    Ok(if bad > 0 { 1 } else { 0 })
}

#[cfg(test)]
mod testy {
    use super::*;
    use crate::testowe::Katalog;

    #[test]
    fn link_for_i_link_root_granice() {
        let t = Katalog::nowy();
        let links = t.sciezka().join("state").join("preview-links.json");
        let site = t
            .sciezka()
            .join("jarvo")
            .join("missions")
            .join("M-1")
            .join("web")
            .join("out");
        let now = 1_800_000_000.0;
        let mut nic = || Ok(());
        let t1 = link_for(&links, &site, now, LINK_TTL, &mut nic).unwrap();
        assert_eq!(t1.len(), 24);
        assert!(t1.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        let odczyt = link_root(&links, Some(&t1), now + 60.0).unwrap();
        assert_eq!(odczyt, Some(system::pathlib(site.as_os_str())));
        assert_eq!(link_for(&links, &site, now + 3600.0, LINK_TTL, &mut nic).unwrap(), t1);
        assert_eq!(link_root(&links, Some(&t1), now + LINK_TTL + 1.0).unwrap(), None);
        assert_eq!(link_root(&links, Some("zly-token"), now).unwrap(), None);
        assert_eq!(link_root(&links, Some(""), now).unwrap(), None);
        let t2 = link_for(&links, &site, now + LINK_TTL * 0.6, LINK_TTL, &mut nic).unwrap();
        assert_ne!(t2, t1);
        let dane: Value = serde_json::from_str(&fs::read_to_string(&links).unwrap()).unwrap();
        assert_eq!(
            dane.get(t1.as_str()).unwrap().get("root"),
            Some(&Value::String(as_posix(&system::pathlib(site.as_os_str()))))
        );
    }

    #[test]
    fn link_for_usuwa_wygasle_i_ogranicza_plik() {
        let t = Katalog::nowy();
        let links = t.sciezka().join("preview-links.json");
        let now = 1_000_000.0;
        let mut mapa = Map::new();
        for i in 0..(LINKS_MAX + 5) {
            let exp = if i < 5 { now - 10.0 } else { now + 100.0 + i as f64 };
            let mut wpis = Map::new();
            wpis.insert("root".to_owned(), Value::String(format!("/r/{i}")));
            wpis.insert("exp".to_owned(), Value::Number(Number::from_f64(exp).unwrap()));
            mapa.insert(format!("t{i:04}"), Value::Object(wpis));
        }
        fs::write(&links, dumps(&Value::Object(mapa), true, false, None)).unwrap();
        let root = t.sciezka().join("strona");
        let mut nic = || Ok(());
        let tok = link_for(&links, &root, now, LINK_TTL, &mut nic).unwrap();
        let po = links_load(&links);
        assert_eq!(po.len(), LINKS_MAX);
        assert!(!po.contains_key("t0000"));
        assert!(!po.contains_key("t0005"));
        assert!(po.contains_key("t0504"));
        assert!(po.contains_key(&tok));
        fs::write(&links, "nie json").unwrap();
        let tok2 = link_for(&links, &root, now, LINK_TTL, &mut nic).unwrap();
        let po2 = links_load(&links);
        assert_eq!(po2.len(), 1);
        assert!(po2.contains_key(&tok2));
    }

    #[test]
    fn link_for_przerwanie_czekania_na_zamku() {
        let t = Katalog::nowy();
        let links = t.sciezka().join("preview-links.json");
        let lock = z_sufiksem(&links, ".lock").unwrap();
        let _zamek = Zamek::new(&lock, true).zajmij(&mut || Ok(())).unwrap();
        let root = t.sciezka().join("strona");
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"));
        let wynik = link_for(&links, &root, 1.0, LINK_TTL, &mut przerwanie);
        assert!(wynik.is_err());
        assert!(!links.exists());
    }

    #[test]
    fn safe_path_i_site_root_granice() {
        let t = Katalog::nowy();
        let jarvo = t.sciezka().join("jarvo");
        let ws = jarvo.join("workspaces").join("agent");
        let out = ws.join("out").join("blog");
        fs::create_dir_all(&out).unwrap();
        let index = out.join("index.html");
        fs::write(&index, "<h1>x</h1>").unwrap();
        let tajne = ws.join(".env");
        fs::write(&tajne, "K=1").unwrap();
        let poza = t.sciezka().join("poza.txt");
        fs::write(&poza, "x").unwrap();
        let roots = Roots {
            jarvo_dir: system::pathlib(jarvo.as_os_str()),
            korzen: system::pathlib(t.sciezka().as_os_str()),
        };
        let prawdziwy = system::pathlib(system::realpath(index.as_os_str()).unwrap().as_os_str());
        assert_eq!(
            safe_path(index.to_string_lossy().as_ref(), &roots).unwrap(),
            Some(prawdziwy.clone())
        );
        assert_eq!(safe_path(tajne.to_string_lossy().as_ref(), &roots).unwrap(), None);
        assert_eq!(safe_path(poza.to_string_lossy().as_ref(), &roots).unwrap(), None);
        assert_eq!(safe_path(out.to_string_lossy().as_ref(), &roots).unwrap(), None);
        assert_eq!(safe_path("", &roots).unwrap(), None);
        let alias = "/opt/data/jarvo/workspaces/agent/out/blog/index.html";
        assert_eq!(safe_path(alias, &roots).unwrap(), Some(prawdziwy.clone()));
        let katalog_out = ws.join("out");
        assert_eq!(
            site_root(&prawdziwy, &roots).unwrap(),
            system::pathlib(system::realpath(katalog_out.as_os_str()).unwrap().as_os_str())
        );
        let gleboko = ws
            .join("site")
            .join("dist")
            .join("a")
            .join("b")
            .join("c")
            .join("d")
            .join("index.html");
        fs::create_dir_all(gleboko.parent().unwrap()).unwrap();
        fs::write(&gleboko, "x").unwrap();
        let gleboki = system::pathlib(system::realpath(gleboko.as_os_str()).unwrap().as_os_str());
        assert_eq!(site_root(&gleboki, &roots).unwrap(), rodzic_pathlib(&gleboki));
    }

    #[test]
    fn na_dysk_alias_i_poufne_pliki() {
        assert_eq!(
            na_dysk("/opt/data/jarvo/x", Path::new("/opt/data")),
            "/opt/data/jarvo/x"
        );
        assert_eq!(
            na_dysk("/opt/data/jarvo/x", Path::new("/tmp/dane")),
            "/tmp/dane/jarvo/x"
        );
        assert_eq!(
            na_dysk("/c/Users/ja/x.png", Path::new("C:/Users/ja/dane")),
            "C:/Users/ja/x.png"
        );
        assert_eq!(
            na_dysk("/c/Users/ja/x.png", Path::new("/home/ja/dane")),
            "/c/Users/ja/x.png"
        );
        assert!(poufny_krok("/x/workspaces/.env"));
        assert!(poufny_krok("/x/auth.json"));
        assert!(poufny_krok("/x/state.db-wal"));
        assert!(poufny_krok("/home/u/.ssh/id_rsa"));
        assert!(poufny_krok("/proc/123/environ"));
        assert!(!poufny_krok("/home/u/.ssh/config"));
        assert!(!poufny_krok("/home/u/.ssh/id_rsa.pub"));
        assert!(!poufny_krok("/x/notes.txt"));
    }

    #[test]
    fn base_url_z_pliku_preview() {
        let t = Katalog::nowy();
        let jarvo = t.sciezka().join("jarvo");
        fs::create_dir_all(jarvo.join("state")).unwrap();
        let plik = jarvo.join("state").join("preview.json");
        fs::write(
            &plik,
            r#"{"url": "http://127.0.0.1:9120/", "url_siec": "http://10.0.0.2:9120/"}"#,
        )
        .unwrap();
        assert_eq!(base_url_z(None, "url", DOMYSLNY_URL, &jarvo), "http://10.0.0.2:9120");
        assert_eq!(
            base_url_z(None, "url_siec", DOMYSLNY_URL, &jarvo),
            "http://10.0.0.2:9120"
        );
        assert_eq!(
            base_url_z(Some("http://env:1//"), "url", DOMYSLNY_URL, &jarvo),
            "http://env:1"
        );
        fs::write(&plik, "[]").unwrap();
        assert_eq!(base_url_z(None, "url", DOMYSLNY_URL, &jarvo), DOMYSLNY_URL);
        fs::write(&plik, "{nie").unwrap();
        assert_eq!(base_url_z(None, "url", DOMYSLNY_URL, &jarvo), DOMYSLNY_URL);
        fs::remove_file(&plik).unwrap();
        assert_eq!(base_url_z(None, "url", DOMYSLNY_URL, &jarvo), DOMYSLNY_URL);
    }

    #[test]
    fn korzen_danych_profili() {
        let t = Katalog::nowy();
        let w = t.sciezka().join("profiles").join("agent");
        let p = korzen_danych(Some(w.as_os_str())).unwrap();
        assert_eq!(p, system::pathlib(t.sciezka().as_os_str()));
        let w = t.sciezka().join("inne");
        let p = korzen_danych(Some(w.as_os_str())).unwrap();
        assert_eq!(p, system::pathlib(w.as_os_str()));
    }

    #[test]
    fn main_pomoc_i_kody() {
        let uruchom = |argv: &[String]| {
            let mut wyjscie = Vec::new();
            let mut bledy = Vec::new();
            let kod = main(
                argv,
                &mut |linia, do_bledu| {
                    if do_bledu {
                        bledy.push(linia.to_owned());
                    } else {
                        wyjscie.push(linia.to_owned());
                    }
                    Ok(())
                },
                &mut || Ok(()),
            )
            .unwrap();
            (kod, wyjscie, bledy)
        };
        let (kod, wyjscie, bledy) = uruchom(&[]);
        assert_eq!(kod, 2);
        assert_eq!(wyjscie, vec![POMOC.to_owned()]);
        assert!(bledy.is_empty());
        let (kod, wyjscie, _) = uruchom(&["-h".to_owned()]);
        assert_eq!(kod, 0);
        assert_eq!(wyjscie, vec![POMOC.to_owned()]);
        let (kod, _, _) = uruchom(&["--help".to_owned()]);
        assert_eq!(kod, 0);
    }
}
