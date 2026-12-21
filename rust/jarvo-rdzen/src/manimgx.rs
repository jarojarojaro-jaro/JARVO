//! ManimGX w Jarvie natywnie: program `manimgx` z instalacją przy pierwszym użyciu (docs/NATYWNIE.md M04, etap E11).
//!
//! Skille Wideografa wołają `manimgx inspect|render …` (profiles/jarvo-wideo/skills/wideo/film-z-kodu/references/
//! manimgx.md). Venv `manimgx` z manifestu (vendor/natywne.yaml, `kiedy: przy-uzyciu`: ManimGX 0.1.1 na Pythonie 3.13
//! z locka infra/python/requirements-manimgx.txt z sumami sha256) instaluje jarvo/przy_uzyciu.py, z postępem na stderr
//! (ok. 85 MB pobrania na Windows, 64 MB na macOS, ok. 230 MB na dysku; próba na Windows 11: 12 s), ale dopiero za
//! zgodą (docs/NATYWNIE.md c3 pkt 9: „z paskiem i pytaniem”): w terminalu właściciela pierwsze wywołanie pyta
//! „Pobrać teraz? [t/N]”, a proces floty (agent, rutyna, karta kanbana; znaczniki jak w jarvo/srodowisko.py) albo
//! wywołanie bez terminala dostaje kod 127 z tym, ile pobierze i jak zainstalować: agent pyta właściciela w rozmowie i
//! za jego zgodą woła `manimgx --jarvo-zainstaluj`. Także `--version` przed instalacją niczego nie pobiera. Potem
//! program przekazuje argumenty do `Scripts\manimgx.exe` (macOS i Linux: bin/manimgx) venvu, z MANIMGX_CACHE_DIR w
//! `<dane>/jarvo/cache/manimgx`, i zwraca jego kod wyjścia. Katalog pliku z `render -o` zakłada przed renderem
//! (ManimGX sam tego nie robi).
//!
//! Program w `<program>/bin-floty` zakłada `zainstaluj(bin_floty, python)` (krok „Programy floty” instalatora, Python
//! 3.13 z instalacji): na Windows `manimgx.exe` = launcher distlib z koła pip tego Pythona, wiersz #! i ten moduł w
//! zipie jako __main__.py; na macOS i Linuksie dwa wiersze sh i ten sam zip (`program`). Bez .cmd: cmd.exe
//! przetwarzałby argumenty po swojemu. Program w zipie nie importuje pakietu jarvo z siebie: kod Jarva bierze z
//! JARVO_REPO albo `<program>/current.json`. Sama biblioteka standardowa.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;
use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, DateTime, ZipArchive, ZipWriter};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona};
use crate::otoczenie::Otoczenie;
use crate::system;

/// Ten kod działa na Windows (`os.name == "nt"`).
pub const WINDOWS: bool = cfg!(windows);
/// Wpis `venvy.manimgx` w vendor/natywne.yaml.
pub const VENV: &str = "manimgx";
/// Nagłówek programu w bin-floty.
pub const NAGLOWEK_SH: &str = "# Jarvo: ManimGX (jarvo/manimgx.py); plik pisze instalacja Jarva, zmiany znikną";
/// Argumenty Pythona programu: bez PYTHONPATH, site-packages i katalogu bieżącego; UTF-8 zawsze.
pub const ARGUMENTY_PYTHONA: [&str; 4] = ["-I", "-S", "-X", "utf8"];
/// Maszyna z nagłówka PE python.exe → launcher distlib.
pub const LAUNCHERY: [(u16, &str); 2] = [(0x8664, "t64.exe"), (0xAA64, "t64-arm.exe")];
/// Rozmiar porcji odczytu i zapisu, przy której sprawdzamy przerwanie sygnałem.
const PORCJA: usize = 64 * 1024;

/// `BladManimgx`: instalacja natywna bez venvu, który da się teraz zainstalować (za zgodą); `opis` = co pobierze,
/// `rada` = jak zainstalować bez terminala właściciela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladManimgx {
    pub opis: String,
    pub rada: String,
    pub do_instalacji: bool,
}

impl BladManimgx {
    pub fn new(opis: impl Into<String>, rada: impl Into<String>, do_instalacji: bool) -> Self {
        BladManimgx {
            opis: opis.into(),
            rada: rada.into(),
            do_instalacji,
        }
    }

    /// `str(e)` z Pythona: `f"{opis} {rada}".strip()`.
    pub fn komunikat(&self) -> String {
        let polaczone = format!("{} {}", self.opis, self.rada);
        system::py_strip(&polaczone).to_owned()
    }
}

impl std::fmt::Display for BladManimgx {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.komunikat())
    }
}

impl std::error::Error for BladManimgx {}

/// Błąd operacji manimgx: błąd domenowy `BladManimgx` albo inny błąd rdzenia (OSError, ValueError…).
#[derive(Debug)]
pub enum BladOperacji {
    Manimgx(BladManimgx),
    Rdzen(Blad),
}

impl From<BladManimgx> for BladOperacji {
    fn from(blad: BladManimgx) -> Self {
        BladOperacji::Manimgx(blad)
    }
}

impl From<Blad> for BladOperacji {
    fn from(blad: Blad) -> Self {
        BladOperacji::Rdzen(blad)
    }
}

impl std::fmt::Display for BladOperacji {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladOperacji::Manimgx(b) => b.fmt(f),
            BladOperacji::Rdzen(b) => b.fmt(f),
        }
    }
}

impl std::error::Error for BladOperacji {}

/// Błąd operacji z możliwością rozpoznania błędu domenowego (do `stan` i `main`, które go łapią).
pub trait BladManimgxOps: From<Blad> + From<BladManimgx> {
    fn manimgx(&self) -> Option<&BladManimgx>;
}

impl BladManimgxOps for BladOperacji {
    fn manimgx(&self) -> Option<&BladManimgx> {
        match self {
            BladOperacji::Manimgx(b) => Some(b),
            BladOperacji::Rdzen(_) => None,
        }
    }
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `Path(p).parent` z pathlib: `"."` dla samej nazwy i dla `.`, korzeń dla korzenia.
fn rodzic_pathlib(p: &Path) -> PathBuf {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b == b"." || b.last() == Some(&sep) {
        return n;
    }
    match n.parent() {
        Some(par) if par.as_os_str().is_empty() => PathBuf::from("."),
        Some(par) => system::pathlib(par.as_os_str()),
        None => n,
    }
}

/// `Path(p).name` z pathlib: ostatni element, `..` zostaje, dla korzenia i `.` puste.
fn nazwa_path(p: &Path) -> String {
    let n = system::pathlib(p.as_os_str());
    let b = system::bajty(n.as_os_str());
    let sep = if WINDOWS { b'\\' } else { b'/' };
    if b.is_empty() || b == b"." || b.last() == Some(&sep) {
        return String::new();
    }
    let start = b.iter().rposition(|&z| z == sep).map_or(0, |i| i + 1);
    let czesc = &b[start..];
    if WINDOWS && czesc.len() == 2 && czesc[0].is_ascii_alphabetic() && czesc[1] == b':' {
        return String::new();
    }
    String::from_utf8_lossy(czesc).into_owned()
}

/// `Path(p).with_name(nazwa)` z pathlib.
fn z_nazwa(p: &Path, nazwa: &str) -> Result<PathBuf, Blad> {
    let p = system::pathlib(p.as_os_str());
    if nazwa_path(&p).is_empty() {
        let klasa = if WINDOWS { "WindowsPath" } else { "PosixPath" };
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{klasa}({}) has an empty name", system::repr_napisu(&tekst(&p))),
        ));
    }
    if nazwa.is_empty() || nazwa.contains('/') || (WINDOWS && nazwa.contains('\\')) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("Invalid name {}", system::repr_napisu(nazwa)),
        ));
    }
    Ok(zlacz(&rodzic_pathlib(&p), nazwa))
}

/// `os.path.isabs` dla napisu.
fn jest_bezwzgledna(s: &str) -> bool {
    #[cfg(windows)]
    {
        let znaki: Vec<char> = s.chars().collect();
        if znaki.is_empty() {
            return false;
        }
        if znaki[0] == '/' || znaki[0] == '\\' {
            return true;
        }
        znaki.len() >= 3 && znaki[1] == ':' && (znaki[2] == '/' || znaki[2] == '\\')
    }
    #[cfg(not(windows))]
    {
        s.starts_with('/')
    }
}

/// `_czytaj_json`: JSON z pliku jako słownik; brak pliku, błąd odczytu, dekodowania albo JSON, a także wartość,
/// która nie jest słownikiem, to `{}`.
pub fn czytaj_json(p: &Path) -> Value {
    crate::srodowisko::wczytaj_json(p)
}

/// `os.path.abspath` i `Path.parent` trzy razy dla `sys.argv[0]`.
fn korzen_z_argv(argv0: &OsStr) -> Result<PathBuf, Blad> {
    let pelna = system::abspath(argv0).map_err(Blad::bez_sciezki)?;
    let p = system::pathlib(pelna.as_os_str());
    let p = rodzic_pathlib(&rodzic_pathlib(&rodzic_pathlib(&p)));
    Ok(p)
}

/// Korzeń instalacji natywnej: JARVO_ROOT (procesy floty), a bez niego katalog nad `<program>/bin-floty`, z którego
/// uruchomiono program (sys.argv[0]); musi mieć `program/current.json`. Bez resolve(): krótka nazwa 8.3 (c1).
pub fn korzen_instalacji(env: &impl Otoczenie, argv0: Option<&OsStr>) -> Result<Option<PathBuf>, Blad> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(root) = env.zmienna("JARVO_ROOT") {
        kandydaci.push(system::pathlib(&root));
    }
    if let Some(argv0) = argv0 {
        kandydaci.push(korzen_z_argv(argv0)?);
    }
    for k in kandydaci {
        if zlacz_wiele(&k, &["program", "current.json"]).is_file() {
            return Ok(Some(k));
        }
    }
    Ok(None)
}

/// Ścieżka kodu aktywnej wersji z JARVO_REPO albo `program/current.json` (`app`), gdy jest bezwzględna i ma
/// `jarvo/przy_uzyciu.py`; inaczej None (nigdy kod z katalogu bieżącego).
pub fn sciezka_aplikacji(repo: Option<&str>, current_json: &Value) -> Option<PathBuf> {
    let sciezka_app = match repo {
        Some(r) => r.to_owned(),
        None => match current_json.get("app") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        },
    };
    if !jest_bezwzgledna(&sciezka_app) {
        return None;
    }
    let app = system::pathlib(OsStr::new(&sciezka_app));
    if zlacz_wiele(&app, &["jarvo", "przy_uzyciu.py"]).is_file() {
        Some(app)
    } else {
        None
    }
}

/// Program manimgx venvu.
pub fn program_venvu(katalog: &Path) -> PathBuf {
    let katalog = system::pathlib(katalog.as_os_str());
    let p = if WINDOWS {
        katalog.join("Scripts").join("manimgx.exe")
    } else {
        katalog.join("bin").join("manimgx")
    };
    system::pathlib(p.as_os_str())
}

/// Błąd „jeszcze nie zainstalowany” z tym, ile pobierze pierwsza instalacja (manifest tej wersji, bez sieci).
pub fn przed_instalacja(pobranie_mb: Option<&str>, venv_mb: Option<&str>) -> BladManimgx {
    let opis = format!(
        "ManimGX nie jest jeszcze zainstalowany na tym komputerze: pierwsza instalacja pobierze ok. {} MB (ok. {} MB \
         na dysku, zwykle 1–2 min).",
        pobranie_mb.unwrap_or("?"),
        venv_mb.unwrap_or("?")
    );
    let rada = "Zapytaj właściciela, czy pobrać; za jego zgodą: manimgx --jarvo-zainstaluj (limit czasu polecenia co \
                najmniej 300 s), potem to samo polecenie jeszcze raz. Bez zgody wybierz inny silnik.";
    BladManimgx::new(opis, rada, true)
}

/// Wartości `pu.opis_venvu(u, VENV)`: pobranie_mb i venv_mb (None, gdy brak albo fałszywe).
pub type OpisVenvu = (Option<String>, Option<String>);

/// Co `znajdz` potrzebuje od `jarvo.przy_uzyciu` (albo atrapy z testów).
pub trait Natywne<E> {
    /// `pu.gotowy_venv(u, VENV)`: katalog gotowego venvu albo None.
    fn gotowy_venv(&mut self) -> Result<Option<String>, E>;
    /// `pu.venv(u, VENV, log=_log)`: katalog venvu.
    fn zainstaluj_venv(&mut self) -> Result<String, E>;
    /// `pu.opis_venvu(u, VENV)`: (pobranie_mb, venv_mb); None, gdy `pu.BladPrzyUzyciu`.
    fn opis_venvu(&mut self) -> Result<Option<OpisVenvu>, E>;
}

/// Program manimgx venvu. Instalacja natywna: venv dla locka tej wersji Jarva (po aktualizacji nowy, a nie stary
/// ze zmiennej sprzed restartu bramy); brak venvu = BladManimgx(do_instalacji=True), a z `instaluj` (zgoda już
/// jest) instalacja teraz. Poza nią: JARVO_MANIMGX_VENV, obok JARVO_MANIMGX_PYTHON, obraz Jarva.
pub fn znajdz<E, N>(env: &impl Otoczenie, instaluj: bool, mut natywne: Option<N>) -> Result<PathBuf, E>
where
    E: From<Blad> + From<BladManimgx>,
    N: Natywne<E>,
{
    if let Some(n) = natywne.as_mut() {
        let gotowy = n.gotowy_venv()?;
        let katalog = match gotowy {
            Some(k) => k,
            None => {
                if !instaluj {
                    let (pobranie, venv) = n.opis_venvu()?.unwrap_or((None, None));
                    return Err(przed_instalacja(pobranie.as_deref(), venv.as_deref()).into());
                }
                n.zainstaluj_venv()?
            }
        };
        let p = program_venvu(Path::new(&katalog));
        if !p.is_file() {
            return Err(BladManimgx::new(
                format!("w venvie {katalog} nie ma programu manimgx (uruchom instalację Jarva jeszcze raz)"),
                "",
                false,
            )
            .into());
        }
        return Ok(p);
    }
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(venv) = env.zmienna("JARVO_MANIMGX_VENV") {
        kandydaci.push(program_venvu(Path::new(&venv)));
    }
    if let Some(python) = env.zmienna("JARVO_MANIMGX_PYTHON") {
        let p = system::pathlib(&python);
        kandydaci.push(z_nazwa(&p, if WINDOWS { "manimgx.exe" } else { "manimgx" })?);
    }
    for p in kandydaci {
        if p.is_file() {
            return Ok(p);
        }
    }
    Err(BladManimgx::new(
        "brak ManimGX: w instalacji natywnej instaluje go za zgodą właściciela program manimgx \
         (manimgx --jarvo-zainstaluj)",
        "",
        false,
    )
    .into())
}

/// MANIMGX_CACHE_DIR: z otoczenia, `<dane>/jarvo/cache/manimgx` (JARVO_DATA_DIR albo instalacja), w ostateczności
/// ~/.cache/manimgx. `przy_uzyciu` zwraca katalog `jarvo_dane` instalacji natywnej albo None.
pub fn katalog_cache<E: From<Blad> + From<BladManimgx>>(
    env: &impl Otoczenie,
    mut przy_uzyciu: impl FnMut() -> Result<Option<PathBuf>, E>,
) -> Result<PathBuf, E> {
    if let Some(k) = env.zmienna("MANIMGX_CACHE_DIR") {
        return Ok(system::pathlib(&k));
    }
    if let Some(dane) = env.zmienna("JARVO_DATA_DIR") {
        let dane = system::pathlib(&dane);
        return Ok(zlacz_wiele(&dane, &["cache", "manimgx"]));
    }
    if let Some(dane) = przy_uzyciu()? {
        return Ok(zlacz_wiele(&dane, &["cache", "manimgx"]));
    }
    let baza = match env.zmienna("XDG_CACHE_HOME") {
        Some(x) => system::pathlib(&x),
        None => zlacz(&system::dom()?, ".cache"),
    };
    Ok(zlacz(&baza, "manimgx"))
}

/// Katalog pliku z `render … -o out/szkic/scena.mp4`: ManimGX go nie zakłada (Windows: „os error 3”), a skille
/// podają ścieżki z podkatalogami out/.
pub fn katalog_wyniku(args: &[String]) -> Option<PathBuf> {
    if args.first().map(String::as_str) != Some("render") {
        return None;
    }
    for (i, a) in args.iter().enumerate() {
        if (a == "-o" || a == "--output") && i + 1 < args.len() {
            return Some(rodzic_pathlib(&system::pathlib(OsStr::new(&args[i + 1]))));
        }
        if let Some(wartosc) = a.strip_prefix("--output=") {
            return Some(rodzic_pathlib(&system::pathlib(OsStr::new(wartosc))));
        }
    }
    None
}

/// Co `stan` potrzebuje od modułu (funkcje `znajdz`, `katalog_cache`, `przy_uzyciu` z wiązania).
pub trait StanZaleznosci<E> {
    type Opis;
    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, E>;
    fn katalog_cache(&mut self) -> Result<PathBuf, E>;
    fn opis_przy_uzyciu(&mut self) -> Result<Option<Self::Opis>, E>;
}

/// Wynik `stan`: program albo co pobierze pierwsze wywołanie.
#[derive(Debug)]
pub enum Stan<O> {
    Gotowy {
        program: String,
        cache: String,
    },
    Niegotowy {
        powod: String,
        cache: String,
        przy_uzyciu: Option<O>,
    },
}

/// Bez instalacji i bez uruchamiania: program albo co pobierze pierwsze wywołanie.
pub fn stan<E, Z>(mut z: Z) -> Result<Stan<Z::Opis>, E>
where
    E: BladManimgxOps,
    Z: StanZaleznosci<E>,
{
    let proba = (|| -> Result<(PathBuf, PathBuf), E> {
        let program = z.znajdz(false)?;
        let cache = z.katalog_cache()?;
        Ok((program, cache))
    })();
    match proba {
        Ok((program, cache)) => Ok(Stan::Gotowy {
            program: tekst(&program),
            cache: tekst(&cache),
        }),
        Err(blad) => {
            let Some(manimgx) = blad.manimgx().cloned() else {
                return Err(blad);
            };
            let powod = manimgx.komunikat();
            let cache = z.katalog_cache()?;
            let przy_uzyciu = z.opis_przy_uzyciu()?;
            Ok(Stan::Niegotowy {
                powod,
                cache: tekst(&cache),
                przy_uzyciu,
            })
        }
    }
}

/// Pytanie przed pobraniem (c3 pkt 9), tylko w terminalu właściciela.
pub fn pytanie_zgody(opis: &str) -> String {
    format!("manimgx: {opis} Pobrać teraz? [t/N] ")
}

/// Odpowiedź właściciela na pytanie o zgodę: `(readline() or "").strip().lower() in ("t", "tak", "y", "yes")`.
pub fn odpowiedz_zgody(linia: &str) -> bool {
    matches!(
        system::py_strip(linia).to_lowercase().as_str(),
        "t" | "tak" | "y" | "yes"
    )
}

/// Czy pytać właściciela: tylko w terminalu i poza procesem floty (znaczniki floty).
pub fn zgoda_w_terminalu(terminal: bool, flota: Option<&str>, odpowiedz: &str) -> bool {
    if !terminal || flota.is_some() {
        return false;
    }
    odpowiedz_zgody(odpowiedz)
}

/// Pierwszy argument wybiera tryb `main`.
#[derive(Debug)]
pub enum Tryb {
    JarvoStan,
    JarvoZainstaluj,
    Normalny,
}

/// Tryb `main` z pierwszego argumentu (`args[:1] == [...]`).
pub fn tryb_args(args: &[String]) -> Tryb {
    match args.first().map(String::as_str) {
        Some("--jarvo-stan") => Tryb::JarvoStan,
        Some("--jarvo-zainstaluj") => Tryb::JarvoZainstaluj,
        _ => Tryb::Normalny,
    }
}

/// Katalogi do założenia przed uruchomieniem: cache i katalog pliku z `-o`, bez `""` i `"."`.
pub fn katalogi_do_zalozenia(cache: &Path, wynik: Option<&Path>) -> Vec<PathBuf> {
    let mut katalogi = Vec::new();
    for katalog in [Some(cache), wynik].into_iter().flatten() {
        let s = tekst(katalog);
        if !s.is_empty() && s != "." {
            katalogi.push(katalog.to_path_buf());
        }
    }
    katalogi
}

/// Co `main` potrzebuje od modułu i Pythona.
pub trait MainZaleznosci<E> {
    fn args(&mut self) -> Result<Vec<String>, E>;
    fn stan_json(&mut self) -> Result<String, E>;
    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, E>;
    fn zgoda(&mut self, blad: &BladManimgx) -> Result<bool, E>;
    fn katalog_cache(&mut self) -> Result<PathBuf, E>;
    fn ustaw_cache(&mut self, cache: &Path) -> Result<(), E>;
    fn zrob_katalog(&mut self, katalog: &Path);
    fn uruchom(&mut self, program: &Path, args: &[String]) -> Result<i32, E>;
    fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), E>;
}

/// Polecenie `manimgx` w programie z bin-floty.
pub fn main<E, M>(m: &mut M) -> Result<i32, E>
where
    E: BladManimgxOps,
    M: MainZaleznosci<E>,
{
    let args = m.args()?;
    match tryb_args(&args) {
        Tryb::JarvoStan => {
            let json = m.stan_json()?;
            m.wypisz(&json, false)?;
            Ok(0)
        }
        Tryb::JarvoZainstaluj => match m.znajdz(true) {
            Ok(program) => {
                m.wypisz(&format!("ManimGX gotowy: {}", tekst(&program)), false)?;
                Ok(0)
            }
            Err(e) => {
                if let Some(b) = e.manimgx().cloned() {
                    m.wypisz(&format!("manimgx: {}", b.komunikat()), true)?;
                    Ok(127)
                } else {
                    Err(e)
                }
            }
        },
        Tryb::Normalny => {
            let program = match m.znajdz(false) {
                Ok(p) => p,
                Err(e) => {
                    let Some(b) = e.manimgx().cloned() else {
                        return Err(e);
                    };
                    let zgoda = if b.do_instalacji { m.zgoda(&b)? } else { false };
                    if !zgoda {
                        m.wypisz(&format!("manimgx: {}", b.komunikat()), true)?;
                        return Ok(127);
                    }
                    match m.znajdz(true) {
                        Ok(p) => p,
                        Err(e2) => {
                            if let Some(b2) = e2.manimgx().cloned() {
                                m.wypisz(&format!("manimgx: {}", b2.komunikat()), true)?;
                                return Ok(127);
                            }
                            return Err(e2);
                        }
                    }
                }
            };
            let cache = m.katalog_cache()?;
            m.ustaw_cache(&cache)?;
            let wynik = katalog_wyniku(&args);
            for katalog in katalogi_do_zalozenia(&cache, wynik.as_deref()) {
                m.zrob_katalog(&katalog);
            }
            m.uruchom(&program, &args)
        }
    }
}

/// Komunikat błędu uruchomienia programu (Windows): `manimgx: nie uruchomię {program}: {e.strerror or e}`.
pub fn komunikat_uruchomienia(program: &Path, opis: &str) -> String {
    format!("manimgx: nie uruchomię {}: {opis}", tekst(program))
}

/// Linia logu instalacji venvu: `manimgx: {tekst}`.
pub fn log_tekst(tekst: &str) -> String {
    format!("manimgx: {tekst}")
}

fn zip_blad(e: zip::result::ZipError) -> BladOperacji {
    Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()).into()
}

fn bez_przerwania() -> io::Result<()> {
    Ok(())
}

/// Sprawdza przerwanie sygnałem; błąd wywołania (np. KeyboardInterrupt z Pythona) przerywa operację.
fn sprawdz(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    przerwanie().map_err(Blad::bez_sciezki)
}

/// Zip z kodem jako __main__.py (stała data: ta sama treść daje te same bajty, drugi przebieg nic nie zmienia).
pub fn zip_kodu_z_przerwaniem(
    kod: &[u8],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<u8>, BladOperacji> {
    let mut pisarz = ZipWriter::new(io::Cursor::new(Vec::new()));
    let opcje = SimpleFileOptions::default()
        .compression_method(CompressionMethod::Deflated)
        .last_modified_time(DateTime::default())
        .unix_permissions(0o644);
    sprawdz(przerwanie)?;
    pisarz.start_file("__main__.py", opcje).map_err(zip_blad)?;
    for porcja in kod.chunks(PORCJA) {
        sprawdz(przerwanie)?;
        pisarz.write_all(porcja).map_err(Blad::bez_sciezki)?;
    }
    sprawdz(przerwanie)?;
    let kursor = pisarz.finish().map_err(zip_blad)?;
    Ok(kursor.into_inner())
}

/// Zip z kodem jako __main__.py, bez przerwania (dla wołających spoza Pythona).
pub fn zip_kodu(kod: &[u8]) -> Result<Vec<u8>, BladOperacji> {
    zip_kodu_z_przerwaniem(kod, &mut bez_przerwania)
}

fn czytaj_do(
    plik: &mut fs::File,
    bufor: &mut [u8],
    sciezka: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<usize, BladOperacji> {
    let mut n = 0;
    while n < bufor.len() {
        sprawdz(przerwanie)?;
        match plik.read(&mut bufor[n..]) {
            Ok(0) => break,
            Ok(k) => n += k,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                sprawdz(przerwanie)?;
                continue;
            }
            Err(e) => return Err(Blad::systemu(e, sciezka).into()),
        }
    }
    Ok(n)
}

fn czytaj_plik(sciezka: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Vec<u8>, BladOperacji> {
    let mut plik = fs::File::open(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    let mut wynik = Vec::new();
    let mut bufor = [0u8; PORCJA];
    loop {
        sprawdz(przerwanie)?;
        match plik.read(&mut bufor) {
            Ok(0) => break,
            Ok(k) => wynik.extend_from_slice(&bufor[..k]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                sprawdz(przerwanie)?;
                continue;
            }
            Err(e) => return Err(Blad::systemu(e, sciezka).into()),
        }
    }
    Ok(wynik)
}

fn czytaj_wszystko(
    czytnik: &mut impl Read,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<u8>, BladOperacji> {
    let mut wynik = Vec::new();
    let mut bufor = [0u8; PORCJA];
    loop {
        sprawdz(przerwanie)?;
        match czytnik.read(&mut bufor) {
            Ok(0) => break,
            Ok(k) => wynik.extend_from_slice(&bufor[..k]),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {
                sprawdz(przerwanie)?;
                continue;
            }
            Err(e) => return Err(Blad::bez_sciezki(e).into()),
        }
    }
    Ok(wynik)
}

fn otworz_katalog(
    katalog: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<fs::ReadDir>, BladOperacji> {
    loop {
        sprawdz(przerwanie)?;
        match fs::read_dir(katalog) {
            Ok(wpisy) => return Ok(Some(wpisy)),
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return Ok(None),
        }
    }
}

/// Typ maszyny z nagłówka PE (0x8664 x64, 0xAA64 arm64): Windows arm64 bierze Pythona x64 w emulacji (I27).
pub fn maszyna_pe_z_przerwaniem(
    exe: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<u16, BladOperacji> {
    let mut plik = fs::File::open(exe).map_err(|e| Blad::systemu(e, exe))?;
    let mut dos = [0u8; 64];
    let n = czytaj_do(&mut plik, &mut dos, exe, przerwanie)?;
    if n < 2 || &dos[..2] != b"MZ" {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{}: to nie jest program Windows", tekst(exe)),
        )
        .into());
    }
    let mut offset_b = [0u8; 4];
    if n > 60 {
        let ile = (n - 60).min(4);
        offset_b[..ile].copy_from_slice(&dos[60..60 + ile]);
    }
    let offset = u64::from(u32::from_le_bytes(offset_b));
    plik.seek(SeekFrom::Start(offset)).map_err(|e| Blad::systemu(e, exe))?;
    let mut naglowek = [0u8; 6];
    let m = czytaj_do(&mut plik, &mut naglowek, exe, przerwanie)?;
    if m < 4 || &naglowek[..4] != b"PE\0\0" {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, format!("{}: brak nagłówka PE", tekst(exe))).into());
    }
    let mut maszyna = [0u8; 2];
    if m > 4 {
        let ile = (m - 4).min(2);
        maszyna[..ile].copy_from_slice(&naglowek[4..4 + ile]);
    }
    Ok(u16::from_le_bytes(maszyna))
}

/// Typ maszyny z nagłówka PE, bez przerwania (dla wołających spoza Pythona).
pub fn maszyna_pe(exe: &Path) -> Result<u16, BladOperacji> {
    maszyna_pe_z_przerwaniem(exe, &mut bez_przerwania)
}

fn dopasuj_wheel(nazwa: &str) -> bool {
    let porownaj = if WINDOWS {
        nazwa.to_lowercase()
    } else {
        nazwa.to_owned()
    };
    porownaj.len() >= 8 && porownaj.starts_with("pip-") && porownaj.ends_with(".whl")
}

/// Launcher distlib z koła pip, które Python ma w ensurepip (Lib/ensurepip/_bundled/pip-*.whl), dla maszyny tego
/// python.exe. Ten sam plik buduje każdy skrypt z `pip install` na Windows; przyszedł w archiwum Pythona z sumą.
pub fn launcher_windows_z_przerwaniem(
    python: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<u8>, BladOperacji> {
    let python = system::pathlib(python.as_os_str());
    let rodzic = rodzic_pathlib(&python);
    let katalog = zlacz_wiele(&rodzic, &["Lib", "ensurepip", "_bundled"]);
    let mut kola: Vec<PathBuf> = Vec::new();
    if let Some(wpisy) = otworz_katalog(&katalog, przerwanie)? {
        for wpis in wpisy {
            sprawdz(przerwanie)?;
            let Ok(wpis) = wpis else { continue };
            let nazwa = wpis.file_name();
            if dopasuj_wheel(&nazwa.to_string_lossy()) {
                kola.push(system::pathlib(wpis.path().as_os_str()));
            }
        }
    }
    kola.sort();
    if kola.is_empty() {
        return Err(Blad::komunikat(
            Rodzaj::BrakPliku,
            format!(
                "{}: brak koła pip w Lib/ensurepip/_bundled (launcher programu)",
                tekst(&rodzic)
            ),
        )
        .into());
    }
    let maszyna = maszyna_pe_z_przerwaniem(&python, przerwanie)?;
    let Some(nazwa) = LAUNCHERY
        .iter()
        .find_map(|(typ, nazwa)| (*typ == maszyna).then_some(*nazwa))
    else {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("{}: nieznany typ maszyny (launchery: x64, arm64)", tekst(&python)),
        )
        .into());
    };
    let kolo = kola.last().expect("kola niepuste");
    let dane = czytaj_plik(kolo, przerwanie)?;
    let mut archiwum =
        ZipArchive::new(io::Cursor::new(dane)).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
    let sciezka = format!("pip/_vendor/distlib/{nazwa}");
    if archiwum.index_for_name(&sciezka).is_none() {
        return Err(Blad::komunikat(Rodzaj::BrakKlucza, sciezka).into());
    }
    let mut plik = archiwum
        .by_name(&sciezka)
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
    czytaj_wszystko(&mut plik, przerwanie)
}

/// Launcher distlib z koła pip, bez przerwania (dla wołających spoza Pythona).
pub fn launcher_windows(python: &Path) -> Result<Vec<u8>, BladOperacji> {
    launcher_windows_z_przerwaniem(python, &mut bez_przerwania)
}

/// `_sh`: pojedynczy napis w cudzysłowie sh.
pub fn sh_cytuj(tekst: &str) -> String {
    format!("'{}'", tekst.replace('\'', "'\\''"))
}

/// Bajty samodzielnego programu z kodu Pythona: nagłówek uruchamiający `python` z ARGUMENTY_PYTHONA na tym samym
/// pliku i zip z kodem jako __main__.py (Python uruchamia zip także z dopisanym z przodu nagłówkiem). Windows:
/// launcher distlib i wiersz #!; macOS i Linux: dwa wiersze sh.
pub fn program_z_przerwaniem(
    python: &Path,
    kod: &[u8],
    windows: bool,
    opis: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<u8>, BladOperacji> {
    let python_tekst = tekst(python);
    if windows {
        if !python_tekst.is_ascii() || python_tekst.contains('"') {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("{python_tekst}: ścieżka Pythona programu musi być w ASCII (docs/NATYWNIE.md B13)"),
            )
            .into());
        }
        let wiersz = format!("#!\"{python_tekst}\" {}\r\n", ARGUMENTY_PYTHONA.join(" "));
        let mut wynik = launcher_windows_z_przerwaniem(python, przerwanie)?;
        wynik.extend_from_slice(wiersz.as_bytes());
        wynik.extend_from_slice(&zip_kodu_z_przerwaniem(kod, przerwanie)?);
        Ok(wynik)
    } else {
        let naglowek = format!(
            "#!/bin/sh\n{opis}\nexec {} {} \"$0\" \"$@\"\n",
            sh_cytuj(&python_tekst),
            ARGUMENTY_PYTHONA.join(" ")
        );
        let mut wynik = naglowek.into_bytes();
        wynik.extend_from_slice(&zip_kodu_z_przerwaniem(kod, przerwanie)?);
        Ok(wynik)
    }
}

/// Bajty samodzielnego programu z kodu Pythona, bez przerwania (dla wołających spoza Pythona).
pub fn program(python: &Path, kod: &[u8], windows: bool, opis: &str) -> Result<Vec<u8>, BladOperacji> {
    program_z_przerwaniem(python, kod, windows, opis, &mut bez_przerwania)
}

fn utworz_katalogi(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), Blad> {
    sprawdz(przerwanie)?;
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            let wyzej = rodzic_pathlib(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&wyzej, przerwanie)?;
            match fs::create_dir(p) {
                Err(e) if !p.is_dir() => Err(Blad::systemu(e, p)),
                _ => Ok(()),
            }
        }
        Err(_) if p.is_dir() => Ok(()),
        Err(e) => Err(Blad::systemu(e, p)),
    }
}

fn zamien(z: &Path, na: &Path) -> io::Result<()> {
    #[cfg(windows)]
    {
        system::windows::zamien(z, na)
    }
    #[cfg(unix)]
    {
        fs::rename(z, na)
    }
    #[cfg(not(any(unix, windows)))]
    {
        fs::rename(z, na)
    }
}

fn zapisz_plik(cel: &Path, dane: &[u8], przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladOperacji> {
    sprawdz(przerwanie)?;
    let mut plik = fs::File::create(cel).map_err(|e| Blad::systemu(e, cel))?;
    for porcja in dane.chunks(PORCJA) {
        sprawdz(przerwanie)?;
        plik.write_all(porcja).map_err(|e| Blad::systemu(e, cel))?;
    }
    Ok(())
}

/// `_zapisz`: zapis tylko przy innej treści, przez plik obok i os.replace. Na Windows działający program (otwarty
/// .exe) da się przemianować, ale nie nadpisać: stary odsuwamy na bok i sprzątamy przy następnej instalacji.
pub fn zapisz_program_z_przerwaniem(
    cel: &Path,
    tresc: &[u8],
    tryb: u32,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<bool, BladOperacji> {
    let cel = system::pathlib(cel.as_os_str());
    if cel.is_file() {
        let stare = czytaj_plik(&cel, przerwanie)?;
        if stare == tresc {
            return Ok(false);
        }
    }
    let rodzic = rodzic_pathlib(&cel);
    utworz_katalogi(&rodzic, przerwanie)?;
    let nazwa = nazwa_path(&cel);
    let pid = std::process::id();
    let tmp = z_nazwa(&cel, &format!(".{nazwa}.{pid}.nowy"))?;
    if let Err(e) = zapisz_plik(&tmp, tresc, przerwanie) {
        let _ = fs::remove_file(&tmp);
        return Err(e);
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        if let Err(e) = fs::set_permissions(&tmp, fs::Permissions::from_mode(tryb)) {
            let _ = fs::remove_file(&tmp);
            return Err(Blad::systemu(e, &tmp).into());
        }
    }
    #[cfg(not(unix))]
    let _ = tryb;
    if let Err(e) = sprawdz(przerwanie) {
        let _ = fs::remove_file(&tmp);
        return Err(e.into());
    }
    match zamien(&tmp, &cel) {
        Ok(()) => Ok(true),
        Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
            if !WINDOWS || !cel.exists() {
                match fs::remove_file(&tmp) {
                    Ok(()) => {}
                    Err(usun) if usun.kind() == io::ErrorKind::NotFound => {}
                    Err(usun) => return Err(Blad::systemu(usun, &tmp).into()),
                }
                return Err(Blad::systemu2(e, &tmp, &cel).into());
            }
            let stary = z_nazwa(&cel, &format!(".{nazwa}.{pid}.stary"))?;
            if let Err(e) = zamien(&cel, &stary) {
                let _ = fs::remove_file(&tmp);
                return Err(Blad::systemu2(e, &cel, &stary).into());
            }
            zamien(&tmp, &cel).map_err(|e| Blad::systemu2(e, &tmp, &cel))?;
            Ok(true)
        }
        Err(e) => {
            let _ = fs::remove_file(&tmp);
            Err(Blad::systemu2(e, &tmp, &cel).into())
        }
    }
}

/// Zapis programu bez przerwania (dla wołających spoza Pythona).
pub fn zapisz_program(cel: &Path, tresc: &[u8], tryb: u32) -> Result<bool, BladOperacji> {
    zapisz_program_z_przerwaniem(cel, tresc, tryb, &mut bez_przerwania)
}

/// Program `manimgx` (Windows: manimgx.exe) w bin-floty dla Pythona `python` z instalacji (python313, bez venvu).
/// Zwraca zmienione pliki; ta sama treść = bez zapisu (drugi przebieg instalacji niczego nie zmienia).
/// `zrodlo` to plik manimgx.py wkładany do zipa jako __main__.py; `modul` to moduł natywny kopiowany obok programu,
/// żeby zip z -I -S mógł go zaimportować.
pub fn zainstaluj_z_przerwaniem(
    bin_floty: &Path,
    python: &Path,
    zrodlo: &Path,
    modul: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<PathBuf>, BladOperacji> {
    let bin_floty = system::pathlib(bin_floty.as_os_str());
    if let Some(wpisy) = otworz_katalog(&bin_floty, przerwanie)? {
        for wpis in wpisy {
            sprawdz(przerwanie)?;
            let Ok(wpis) = wpis else { continue };
            let nazwa = wpis.file_name();
            let s = nazwa.to_string_lossy();
            if s.starts_with('.') && s.ends_with(".stary") && s.len() >= 7 {
                let _ = fs::remove_file(wpis.path());
            }
        }
    }
    let cel = zlacz(&bin_floty, if WINDOWS { "manimgx.exe" } else { "manimgx" });
    let zrodlo = system::pathlib(zrodlo.as_os_str());
    let kod = czytaj_plik(&zrodlo, przerwanie)?;
    let tresc = program_z_przerwaniem(python, &kod, WINDOWS, NAGLOWEK_SH, przerwanie)?;
    let zmiana = zapisz_program_z_przerwaniem(&cel, &tresc, 0o755, przerwanie)?;
    if let Some(modul) = modul {
        let modul = system::pathlib(modul.as_os_str());
        if modul.is_file() {
            let dane = czytaj_plik(&modul, przerwanie)?;
            let nazwa = nazwa_path(&modul);
            if !nazwa.is_empty() {
                let cel_modulu = zlacz(&bin_floty, &nazwa);
                zapisz_program_z_przerwaniem(&cel_modulu, &dane, 0o755, przerwanie)?;
            }
        }
    }
    Ok(if zmiana { vec![cel] } else { Vec::new() })
}

/// Instalacja programu bez przerwania (dla wołających spoza Pythona).
pub fn zainstaluj(
    bin_floty: &Path,
    python: &Path,
    zrodlo: &Path,
    modul: Option<&Path>,
) -> Result<Vec<PathBuf>, BladOperacji> {
    zainstaluj_z_przerwaniem(bin_floty, python, zrodlo, modul, &mut bez_przerwania)
}

#[cfg(test)]
mod testy {
    use std::collections::{HashMap, VecDeque};
    use std::ffi::OsString;

    use serde_json::json;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    fn args(wartosci: &[&str]) -> Vec<String> {
        wartosci.iter().map(|s| (*s).to_owned()).collect()
    }

    fn env(pary: &[(&str, &Path)]) -> HashMap<String, OsString> {
        let pary: Vec<(&str, &OsStr)> = pary.iter().map(|(k, v)| (*k, v.as_os_str())).collect();
        slownik(pary)
    }

    fn przygotuj_program_venvu(venv: &Path) {
        let program = program_venvu(venv);
        fs::create_dir_all(program.parent().unwrap()).unwrap();
        fs::write(program, b"").unwrap();
    }

    fn zbuduj_pe(sciezka: &Path, maszyna: u16) {
        let mut dane = vec![0u8; 64];
        dane[0..2].copy_from_slice(b"MZ");
        dane[60..64].copy_from_slice(&64u32.to_le_bytes());
        dane.extend_from_slice(b"PE\0\0");
        dane.extend_from_slice(&maszyna.to_le_bytes());
        fs::write(sciezka, dane).unwrap();
    }

    fn zbuduj_zip(pliki: &[(&str, &[u8])]) -> Vec<u8> {
        let mut pisarz = ZipWriter::new(io::Cursor::new(Vec::new()));
        for (nazwa, dane) in pliki {
            let opcje = SimpleFileOptions::default()
                .compression_method(CompressionMethod::Deflated)
                .last_modified_time(DateTime::default());
            pisarz.start_file(*nazwa, opcje).unwrap();
            pisarz.write_all(dane).unwrap();
        }
        pisarz.finish().unwrap().into_inner()
    }

    struct Przerwanie {
        pozostalo: usize,
    }

    impl Przerwanie {
        fn nowe(po: usize) -> Self {
            Przerwanie { pozostalo: po }
        }

        fn sprawdz(&mut self) -> io::Result<()> {
            if self.pozostalo == 0 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                self.pozostalo -= 1;
                Ok(())
            }
        }
    }

    fn dane_losowe(n: usize) -> Vec<u8> {
        let mut x: u64 = 0x9e37_79b9_7f4a_7c15;
        let mut wynik = Vec::with_capacity(n);
        for _ in 0..n {
            x = x.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            wynik.push((x >> 33) as u8);
        }
        wynik
    }

    fn przerwany(blad: &BladOperacji) -> bool {
        matches!(
            blad,
            BladOperacji::Rdzen(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
        )
    }

    fn przygotuj_pythona_windows(katalog: &Path, maszyna: u16) -> PathBuf {
        let python = katalog.join("python.exe");
        let bundled = katalog.join("Lib").join("ensurepip").join("_bundled");
        fs::create_dir_all(&bundled).unwrap();
        zbuduj_pe(&python, maszyna);
        let wheel = bundled.join("pip-24.0-py3-none-any.whl");
        let dane = zbuduj_zip(&[
            ("pip/_vendor/distlib/t64.exe", b"launcher-x64"),
            ("pip/_vendor/distlib/t64-arm.exe", b"launcher-arm"),
        ]);
        fs::write(wheel, dane).unwrap();
        python
    }

    fn odczytaj_z_zipa(dane: &[u8], nazwa: &str) -> Vec<u8> {
        let start = dane.windows(4).position(|w| w == b"PK\x03\x04").expect("początek zipa");
        let mut archiwum = ZipArchive::new(io::Cursor::new(&dane[start..])).unwrap();
        let mut plik = archiwum.by_name(nazwa).unwrap();
        let mut wynik = Vec::new();
        plik.read_to_end(&mut wynik).unwrap();
        wynik
    }

    #[test]
    fn czytaj_json_czyta_slownik_i_ignoruje_bledy() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        fs::write(&p, b"\xef\xbb\xbf{\r\n  \"b\": 1,\r\n  \"a\": 2\r\n}").unwrap();
        let dane = czytaj_json(&p);
        assert_eq!(dane["a"], json!(2));
        assert_eq!(dane["b"], json!(1));
        fs::write(&p, "[1, 2]").unwrap();
        assert_eq!(czytaj_json(&p), json!({}));
        fs::write(&p, "{zly").unwrap();
        assert_eq!(czytaj_json(&p), json!({}));
        assert_eq!(czytaj_json(&t.sciezka().join("nie-ma.json")), json!({}));
    }

    #[test]
    fn korzen_instalacji_z_env_albo_argv0() {
        let t = Katalog::nowy();
        let root = t.sciezka().join("Jarvo");
        fs::create_dir_all(root.join("program")).unwrap();
        fs::write(root.join("program").join("current.json"), "{}").unwrap();
        let e = env(&[("JARVO_ROOT", &root)]);
        assert_eq!(korzen_instalacji(&e, None).unwrap(), Some(root.clone()));
        let argv0 = root.join("program").join("bin-floty").join("manimgx");
        let puste: HashMap<String, OsString> = HashMap::new();
        assert_eq!(
            korzen_instalacji(&puste, Some(argv0.as_os_str())).unwrap(),
            Some(root.clone())
        );
        fs::remove_file(root.join("program").join("current.json")).unwrap();
        assert_eq!(korzen_instalacji(&e, None).unwrap(), None);
        assert_eq!(korzen_instalacji(&puste, Some(argv0.as_os_str())).unwrap(), None);
    }

    #[test]
    fn sciezka_aplikacji_tylko_bezwzgledna_z_przy_uzyciu() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        fs::create_dir_all(app.join("jarvo")).unwrap();
        fs::write(app.join("jarvo").join("przy_uzyciu.py"), b"").unwrap();
        let biezace = json!({"app": app.to_string_lossy()});
        assert_eq!(sciezka_aplikacji(None, &biezace), Some(app.clone()));
        assert_eq!(sciezka_aplikacji(Some("app"), &biezace), None);
        assert_eq!(sciezka_aplikacji(Some(""), &biezace), None);
        let puste = json!({});
        assert_eq!(sciezka_aplikacji(None, &puste), None);
        let brak = json!({"app": t.sciezka().join("bez").to_string_lossy()});
        assert_eq!(sciezka_aplikacji(None, &brak), None);
        let app_str = app.to_string_lossy().into_owned();
        assert_eq!(sciezka_aplikacji(Some(&app_str), &puste), Some(app));
    }

    #[test]
    fn program_venvu_ma_sciezke_programu_venvu() {
        let t = Katalog::nowy();
        let oczekiwane = if WINDOWS {
            t.sciezka().join("Scripts").join("manimgx.exe")
        } else {
            t.sciezka().join("bin").join("manimgx")
        };
        assert_eq!(program_venvu(t.sciezka()), oczekiwane);
    }

    #[test]
    fn przed_instalacja_podaje_rozmiary_i_rade() {
        let b = przed_instalacja(Some("85"), Some("227"));
        assert!(b.do_instalacji);
        assert!(b.opis.contains("85 MB") && b.opis.contains("227 MB"));
        assert!(b.opis.contains("zwykle 1–2 min"));
        assert!(b.rada.contains("manimgx --jarvo-zainstaluj"));
        assert!(b.rada.contains("300 s"));
        assert_eq!(b.komunikat(), format!("{} {}", b.opis, b.rada));
        let pusty = przed_instalacja(None, None);
        assert!(pusty.opis.contains("ok. ? MB") && pusty.opis.contains("ok. ? MB na dysku"));
    }

    struct AtrapaNatywna {
        gotowy: Option<String>,
        zainstalowany: String,
        opis: Option<(Option<String>, Option<String>)>,
    }

    impl Natywne<BladOperacji> for AtrapaNatywna {
        fn gotowy_venv(&mut self) -> Result<Option<String>, BladOperacji> {
            Ok(self.gotowy.clone())
        }

        fn zainstaluj_venv(&mut self) -> Result<String, BladOperacji> {
            Ok(self.zainstalowany.clone())
        }

        fn opis_venvu(&mut self) -> Result<Option<OpisVenvu>, BladOperacji> {
            Ok(self.opis.clone())
        }
    }

    #[test]
    fn znajdz_w_instalacji_natywnej() {
        let t = Katalog::nowy();
        let venv = t.sciezka().join("venv");
        przygotuj_program_venvu(&venv);
        let puste: HashMap<String, OsString> = HashMap::new();
        let n = AtrapaNatywna {
            gotowy: Some(venv.to_string_lossy().into_owned()),
            zainstalowany: String::new(),
            opis: None,
        };
        let p = znajdz(&puste, false, Some(n)).unwrap();
        assert_eq!(p, program_venvu(&venv));

        let n = AtrapaNatywna {
            gotowy: None,
            zainstalowany: venv.to_string_lossy().into_owned(),
            opis: Some((Some("85".into()), Some("227".into()))),
        };
        let blad = znajdz(&puste, false, Some(n)).unwrap_err();
        match blad {
            BladOperacji::Manimgx(b) => {
                assert!(b.do_instalacji && b.opis.contains("85 MB") && b.opis.contains("227 MB"));
            }
            inne => panic!("zły błąd: {inne}"),
        }

        let n = AtrapaNatywna {
            gotowy: None,
            zainstalowany: venv.to_string_lossy().into_owned(),
            opis: None,
        };
        let p = znajdz(&puste, true, Some(n)).unwrap();
        assert_eq!(p, program_venvu(&venv));

        let pusty = t.sciezka().join("pusty");
        let n = AtrapaNatywna {
            gotowy: Some(pusty.to_string_lossy().into_owned()),
            zainstalowany: String::new(),
            opis: None,
        };
        let blad = znajdz(&puste, false, Some(n)).unwrap_err();
        assert!(blad.to_string().contains("nie ma programu manimgx"));
    }

    #[test]
    fn znajdz_poza_instalacja_z_env() {
        let t = Katalog::nowy();
        let venv = t.sciezka().join("venv");
        przygotuj_program_venvu(&venv);
        let e = env(&[("JARVO_MANIMGX_VENV", &venv)]);
        assert_eq!(
            znajdz::<BladOperacji, AtrapaNatywna>(&e, false, None).unwrap(),
            program_venvu(&venv)
        );

        let katalog = t.sciezka().join("py");
        fs::create_dir_all(&katalog).unwrap();
        let python = katalog.join("python");
        fs::write(&python, b"").unwrap();
        let program = katalog.join(if WINDOWS { "manimgx.exe" } else { "manimgx" });
        fs::write(&program, b"").unwrap();
        let e = env(&[("JARVO_MANIMGX_PYTHON", &python)]);
        assert_eq!(znajdz::<BladOperacji, AtrapaNatywna>(&e, false, None).unwrap(), program);

        let puste: HashMap<String, OsString> = HashMap::new();
        let blad = znajdz::<BladOperacji, AtrapaNatywna>(&puste, false, None).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "brak ManimGX: w instalacji natywnej instaluje go za zgodą właściciela program manimgx \
             (manimgx --jarvo-zainstaluj)"
        );
    }

    #[test]
    fn katalog_cache_kolejnosc_zrodel() {
        let t = Katalog::nowy();
        let cache = t.sciezka().join("c");
        let e = env(&[("MANIMGX_CACHE_DIR", &cache)]);
        let wynik = katalog_cache(&e, || Ok::<_, BladOperacji>(Some(PathBuf::from("nie-uzywane")))).unwrap();
        assert_eq!(wynik, cache);

        let dane = t.sciezka().join("dane").join("jarvo");
        let e = env(&[("JARVO_DATA_DIR", &dane)]);
        let wynik = katalog_cache(&e, || Ok::<_, BladOperacji>(None)).unwrap();
        assert_eq!(wynik, dane.join("cache").join("manimgx"));

        let jarvo_dane = t.sciezka().join("instalacja").join("jarvo");
        let e: HashMap<String, OsString> = HashMap::new();
        let wynik = katalog_cache(&e, || Ok::<_, BladOperacji>(Some(jarvo_dane.clone()))).unwrap();
        assert_eq!(wynik, jarvo_dane.join("cache").join("manimgx"));

        let xdg = t.sciezka().join("xdg");
        let e = env(&[("XDG_CACHE_HOME", &xdg)]);
        let wynik = katalog_cache(&e, || Ok::<_, BladOperacji>(None)).unwrap();
        assert_eq!(wynik, xdg.join("manimgx"));

        let dom = system::dom().unwrap();
        let e: HashMap<String, OsString> = HashMap::new();
        let wynik = katalog_cache(&e, || Ok::<_, BladOperacji>(None)).unwrap();
        assert_eq!(wynik, dom.join(".cache").join("manimgx"));
    }

    #[test]
    fn katalog_wyniku_z_render_o() {
        assert_eq!(
            katalog_wyniku(&args(&["render", "s.py", "S", "-o", "out/szkic/s.mp4"])),
            Some(PathBuf::from("out/szkic"))
        );
        assert_eq!(
            katalog_wyniku(&args(&["render", "s.py", "--output=a/b.mp4"])),
            Some(PathBuf::from("a"))
        );
        assert_eq!(katalog_wyniku(&args(&["inspect", "s.py", "-o", "x/y"])), None);
        assert_eq!(katalog_wyniku(&args(&[])), None);
        assert_eq!(
            katalog_wyniku(&args(&["render", "s.py", "--output="])),
            Some(PathBuf::from("."))
        );
        assert_eq!(katalog_wyniku(&args(&["render", "s.py", "-o"])), None);
        assert_eq!(
            katalog_wyniku(&args(&["render", "-o", "x/y", "--output", "a/b"])),
            Some(PathBuf::from("x"))
        );
    }

    struct StanZ {
        znajdz: VecDeque<Result<PathBuf, BladOperacji>>,
        cache: PathBuf,
        opis: Option<String>,
    }

    impl StanZaleznosci<BladOperacji> for StanZ {
        type Opis = String;
        fn znajdz(&mut self, _instaluj: bool) -> Result<PathBuf, BladOperacji> {
            self.znajdz.pop_front().unwrap()
        }
        fn katalog_cache(&mut self) -> Result<PathBuf, BladOperacji> {
            Ok(self.cache.clone())
        }
        fn opis_przy_uzyciu(&mut self) -> Result<Option<String>, BladOperacji> {
            Ok(self.opis.clone())
        }
    }

    #[test]
    fn stan_gotowy_i_niegotowy() {
        let p = PathBuf::from("/v/bin/manimgx");
        let c = PathBuf::from("/c/manimgx");
        let z = StanZ {
            znajdz: VecDeque::from([Ok(p.clone())]),
            cache: c.clone(),
            opis: None,
        };
        match stan(z).unwrap() {
            Stan::Gotowy { program, cache } => {
                assert_eq!(program, tekst(&p));
                assert_eq!(cache, tekst(&c));
            }
            _ => panic!("oczekiwano gotowego"),
        }
        let z = StanZ {
            znajdz: VecDeque::from([Err(BladManimgx::new("brak", "", false).into())]),
            cache: c.clone(),
            opis: Some("opis".into()),
        };
        match stan(z).unwrap() {
            Stan::Niegotowy {
                powod,
                cache,
                przy_uzyciu,
            } => {
                assert_eq!(powod, "brak");
                assert_eq!(cache, tekst(&c));
                assert_eq!(przy_uzyciu.as_deref(), Some("opis"));
            }
            _ => panic!("oczekiwano niegotowego"),
        }
        let z = StanZ {
            znajdz: VecDeque::from([Err(BladManimgx::new("brak", "", false).into())]),
            cache: c,
            opis: None,
        };
        match stan(z).unwrap() {
            Stan::Niegotowy { przy_uzyciu, .. } => assert!(przy_uzyciu.is_none()),
            _ => panic!("oczekiwano niegotowego"),
        }
    }

    #[test]
    fn zgoda_w_terminalu_wlasciciela() {
        assert!(zgoda_w_terminalu(true, None, "t\n"));
        assert!(zgoda_w_terminalu(true, None, " TAK "));
        assert!(zgoda_w_terminalu(true, None, "y"));
        assert!(zgoda_w_terminalu(true, None, "YES"));
        assert!(!zgoda_w_terminalu(true, None, "n\n"));
        assert!(!zgoda_w_terminalu(true, None, ""));
        assert!(!zgoda_w_terminalu(false, None, "t\n"));
        assert!(!zgoda_w_terminalu(true, Some("HERMES_KANBAN_TASK"), "t\n"));
        assert_eq!(pytanie_zgody("opis"), "manimgx: opis Pobrać teraz? [t/N] ");
    }

    #[test]
    fn tryb_i_katalogi_main() {
        assert!(matches!(tryb_args(&args(&["--jarvo-stan"])), Tryb::JarvoStan));
        assert!(matches!(
            tryb_args(&args(&["--jarvo-zainstaluj"])),
            Tryb::JarvoZainstaluj
        ));
        assert!(matches!(tryb_args(&args(&["render"])), Tryb::Normalny));
        assert!(matches!(tryb_args(&args(&[])), Tryb::Normalny));
        let cache = PathBuf::from("/c");
        assert_eq!(
            katalogi_do_zalozenia(&cache, Some(Path::new("out/a"))),
            vec![cache.clone(), PathBuf::from("out/a")]
        );
        assert_eq!(
            katalogi_do_zalozenia(Path::new("."), Some(Path::new("."))),
            Vec::<PathBuf>::new()
        );
    }

    struct MainZ {
        args: Vec<String>,
        stan_json: String,
        znajdz: VecDeque<Result<PathBuf, BladOperacji>>,
        zgoda: bool,
        zgody: usize,
        cache: PathBuf,
        wypisane: Vec<(String, bool)>,
        ustawione: Option<PathBuf>,
        zrobione: Vec<PathBuf>,
        uruchomione: Option<(PathBuf, Vec<String>)>,
        kod: i32,
    }

    impl MainZaleznosci<BladOperacji> for MainZ {
        fn args(&mut self) -> Result<Vec<String>, BladOperacji> {
            Ok(self.args.clone())
        }
        fn stan_json(&mut self) -> Result<String, BladOperacji> {
            Ok(self.stan_json.clone())
        }
        fn znajdz(&mut self, _instaluj: bool) -> Result<PathBuf, BladOperacji> {
            self.znajdz.pop_front().unwrap()
        }
        fn zgoda(&mut self, _blad: &BladManimgx) -> Result<bool, BladOperacji> {
            self.zgody += 1;
            Ok(self.zgoda)
        }
        fn katalog_cache(&mut self) -> Result<PathBuf, BladOperacji> {
            Ok(self.cache.clone())
        }
        fn ustaw_cache(&mut self, cache: &Path) -> Result<(), BladOperacji> {
            self.ustawione = Some(cache.to_path_buf());
            Ok(())
        }
        fn zrob_katalog(&mut self, katalog: &Path) {
            self.zrobione.push(katalog.to_path_buf());
        }
        fn uruchom(&mut self, program: &Path, args: &[String]) -> Result<i32, BladOperacji> {
            self.uruchomione = Some((program.to_path_buf(), args.to_vec()));
            Ok(self.kod)
        }
        fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), BladOperacji> {
            self.wypisane.push((tekst.to_owned(), blad));
            Ok(())
        }
    }

    fn atrapa_main(args_main: &[&str]) -> MainZ {
        MainZ {
            args: args(args_main),
            stan_json: "{\"gotowy\": false}".into(),
            znajdz: VecDeque::new(),
            zgoda: false,
            zgody: 0,
            cache: PathBuf::from("/c/manimgx"),
            wypisane: Vec::new(),
            ustawione: None,
            zrobione: Vec::new(),
            uruchomione: None,
            kod: 7,
        }
    }

    #[test]
    fn main_jarvo_stan_i_zainstaluj() {
        let mut m = atrapa_main(&["--jarvo-stan"]);
        assert_eq!(main(&mut m).unwrap(), 0);
        assert_eq!(m.wypisane, vec![("{\"gotowy\": false}".into(), false)]);

        let mut m = atrapa_main(&["--jarvo-zainstaluj"]);
        m.znajdz.push_back(Ok(PathBuf::from("/v/bin/manimgx")));
        assert_eq!(main(&mut m).unwrap(), 0);
        assert_eq!(m.wypisane[0].0, "ManimGX gotowy: /v/bin/manimgx");

        let mut m = atrapa_main(&["--jarvo-zainstaluj"]);
        m.znajdz.push_back(Err(BladManimgx::new("brak", "", false).into()));
        assert_eq!(main(&mut m).unwrap(), 127);
        assert_eq!(m.wypisane, vec![("manimgx: brak".into(), true)]);
    }

    #[test]
    fn main_normalny_z_uruchomieniem() {
        let mut m = atrapa_main(&["render", "s.py", "-o", "out/szkic/s.mp4"]);
        m.znajdz.push_back(Ok(PathBuf::from("/v/bin/manimgx")));
        assert_eq!(main(&mut m).unwrap(), 7);
        assert_eq!(m.ustawione, Some(PathBuf::from("/c/manimgx")));
        assert_eq!(
            m.zrobione,
            vec![PathBuf::from("/c/manimgx"), PathBuf::from("out/szkic")]
        );
        let (program, a) = m.uruchomione.unwrap();
        assert_eq!(program, PathBuf::from("/v/bin/manimgx"));
        assert_eq!(a, args(&["render", "s.py", "-o", "out/szkic/s.mp4"]));
    }

    #[test]
    fn main_normalny_bez_zgody_i_po_zgodzie() {
        let mut m = atrapa_main(&["--version"]);
        m.znajdz.push_back(Err(BladManimgx::new("brak", "", false).into()));
        assert_eq!(main(&mut m).unwrap(), 127);
        assert_eq!(m.zgody, 0);
        assert_eq!(m.wypisane, vec![("manimgx: brak".into(), true)]);

        let mut m = atrapa_main(&["--version"]);
        m.znajdz.push_back(Err(BladManimgx::new("brak", "rada", true).into()));
        m.zgoda = false;
        assert_eq!(main(&mut m).unwrap(), 127);
        assert_eq!(m.zgody, 1);
        assert_eq!(m.wypisane, vec![("manimgx: brak rada".into(), true)]);

        let mut m = atrapa_main(&["--version"]);
        m.znajdz.push_back(Err(BladManimgx::new("brak", "rada", true).into()));
        m.znajdz.push_back(Ok(PathBuf::from("/v/bin/manimgx")));
        m.zgoda = true;
        m.kod = 0;
        assert_eq!(main(&mut m).unwrap(), 0);
        assert_eq!(m.zgody, 1);

        let mut m = atrapa_main(&["--version"]);
        m.znajdz.push_back(Err(BladManimgx::new("brak", "rada", true).into()));
        m.znajdz.push_back(Err(BladManimgx::new("drugi", "", false).into()));
        m.zgoda = true;
        assert_eq!(main(&mut m).unwrap(), 127);
        assert_eq!(m.wypisane, vec![("manimgx: drugi".into(), true)]);
    }

    #[test]
    fn zip_kodu_jest_staly_i_czytelny() {
        let kod = b"print('ok')\n";
        let a = zip_kodu(kod).unwrap();
        let b = zip_kodu(kod).unwrap();
        assert_eq!(a, b);
        assert_eq!(odczytaj_z_zipa(&a, "__main__.py"), kod);
    }

    #[test]
    fn maszyna_pe_czyta_typ_maszyny() {
        let t = Katalog::nowy();
        let x64 = t.sciezka().join("x64.exe");
        zbuduj_pe(&x64, 0x8664);
        assert_eq!(maszyna_pe(&x64).unwrap(), 0x8664);
        let arm = t.sciezka().join("arm.exe");
        zbuduj_pe(&arm, 0xAA64);
        assert_eq!(maszyna_pe(&arm).unwrap(), 0xAA64);
        let zly = t.sciezka().join("zly.exe");
        fs::write(&zly, b"nie program").unwrap();
        let blad = maszyna_pe(&zly).unwrap_err();
        assert!(blad.to_string().contains("to nie jest program Windows"));
        let bez_pe = t.sciezka().join("bez-pe.exe");
        let mut dane = vec![0u8; 64];
        dane[0..2].copy_from_slice(b"MZ");
        fs::write(&bez_pe, dane).unwrap();
        let blad = maszyna_pe(&bez_pe).unwrap_err();
        assert!(blad.to_string().contains("brak nagłówka PE"));
    }

    #[test]
    fn launcher_windows_z_kola_pip() {
        let t = Katalog::nowy();
        let py = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        assert_eq!(launcher_windows(&py).unwrap(), b"launcher-x64");
        let py_arm = przygotuj_pythona_windows(&t.sciezka().join("py-arm"), 0xAA64);
        assert_eq!(launcher_windows(&py_arm).unwrap(), b"launcher-arm");
        let py_inny = przygotuj_pythona_windows(&t.sciezka().join("py-inny"), 0x1234);
        let blad = launcher_windows(&py_inny).unwrap_err();
        assert!(blad.to_string().contains("nieznany typ maszyny"));
        let bez = t.sciezka().join("bez");
        fs::create_dir_all(&bez).unwrap();
        let python = bez.join("python.exe");
        zbuduj_pe(&python, 0x8664);
        let blad = launcher_windows(&python).unwrap_err();
        assert!(blad.to_string().contains("brak koła pip"));
    }

    #[test]
    fn sh_i_program_posix() {
        assert_eq!(sh_cytuj("abc"), "'abc'");
        assert_eq!(sh_cytuj("a'b"), "'a'\\''b'");
        let kod = b"print(1)\n";
        let wynik = program(Path::new("/x/python3"), kod, false, "# opis").unwrap();
        let naglowek = b"#!/bin/sh\n# opis\nexec '/x/python3' -I -S -X utf8 \"$0\" \"$@\"\n";
        assert!(wynik.starts_with(naglowek));
        assert_eq!(odczytaj_z_zipa(&wynik, "__main__.py"), kod);
    }

    #[test]
    fn program_windows_z_launcherem_i_ascii() {
        let t = Katalog::nowy();
        let py = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        let kod = b"print(1)\n";
        let wynik = program(&py, kod, true, "# opis").unwrap();
        let launcher = b"launcher-x64";
        assert!(wynik.starts_with(launcher));
        let po = &wynik[launcher.len()..];
        let wiersz = format!("#!\"{}\" -I -S -X utf8\r\n", tekst(&py));
        assert!(po.starts_with(wiersz.as_bytes()));
        assert_eq!(odczytaj_z_zipa(&wynik, "__main__.py"), kod);
        let zly = Path::new("/tmp/ż/python");
        let blad = program(zly, kod, true, "# opis").unwrap_err();
        assert!(blad.to_string().contains("musi być w ASCII"));
        let cudzyslow = Path::new("/tmp/a\"b/python");
        let blad = program(cudzyslow, kod, true, "# opis").unwrap_err();
        assert!(blad.to_string().contains("musi być w ASCII"));
    }

    #[test]
    fn zapisz_program_tylko_przy_zmianie() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("bin").join("program");
        assert!(zapisz_program(&cel, b"jeden", 0o755).unwrap());
        assert_eq!(fs::read(&cel).unwrap(), b"jeden");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o755);
        }
        assert!(!zapisz_program(&cel, b"jeden", 0o755).unwrap());
        assert!(zapisz_program(&cel, b"dwa", 0o644).unwrap());
        assert_eq!(fs::read(&cel).unwrap(), b"dwa");
    }

    #[test]
    fn zainstaluj_program_i_modul_w_bin_floty() {
        let t = Katalog::nowy();
        let bin_floty = t.sciezka().join("bin-floty");
        fs::create_dir_all(&bin_floty).unwrap();
        let stary = bin_floty.join(".manimgx.123.stary");
        fs::write(&stary, b"stary").unwrap();
        let zrodlo = t.sciezka().join("manimgx.py");
        fs::write(&zrodlo, b"print('manimgx')\n").unwrap();
        let modul = t.sciezka().join("jarvo_rdzen.abi3.so");
        fs::write(&modul, b"natywny").unwrap();
        let python = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        let zmiany = zainstaluj(&bin_floty, &python, &zrodlo, Some(&modul)).unwrap();
        let cel = bin_floty.join(if WINDOWS { "manimgx.exe" } else { "manimgx" });
        assert_eq!(zmiany, vec![cel.clone()]);
        assert!(!stary.exists());
        let tresc = fs::read(&cel).unwrap();
        assert_eq!(odczytaj_z_zipa(&tresc, "__main__.py"), b"print('manimgx')\n");
        assert_eq!(fs::read(bin_floty.join("jarvo_rdzen.abi3.so")).unwrap(), b"natywny");
        assert!(
            zainstaluj(&bin_floty, &python, &zrodlo, Some(&modul))
                .unwrap()
                .is_empty()
        );
    }

    #[test]
    fn przerwanie_w_odczycie_pe_i_zipa() {
        let t = Katalog::nowy();
        let exe = t.sciezka().join("x64.exe");
        zbuduj_pe(&exe, 0x8664);
        let mut p = Przerwanie::nowe(1);
        let blad = maszyna_pe_z_przerwaniem(&exe, &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));
        assert_eq!(maszyna_pe(&exe).unwrap(), 0x8664);

        let kod = dane_losowe(PORCJA * 2 + 17);
        let mut p = Przerwanie::nowe(1);
        let blad = zip_kodu_z_przerwaniem(&kod, &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));
        assert_eq!(odczytaj_z_zipa(&zip_kodu(&kod).unwrap(), "__main__.py"), kod);
    }

    #[test]
    fn przerwanie_przy_ladowaniu_launchera() {
        let t = Katalog::nowy();
        let py = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        let katalog = t.sciezka().join("py").join("Lib").join("ensurepip").join("_bundled");
        let wheel = katalog.join("pip-24.0-py3-none-any.whl");
        let duzy = dane_losowe(PORCJA * 2 + 5);
        let dane = zbuduj_zip(&[
            ("pip/_vendor/distlib/t64.exe", &duzy),
            ("pip/_vendor/distlib/t64-arm.exe", b"launcher-arm"),
        ]);
        fs::write(&wheel, dane).unwrap();
        assert_eq!(launcher_windows(&py).unwrap(), duzy);

        let mut p = Przerwanie::nowe(1);
        let blad = launcher_windows_z_przerwaniem(&py, &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));

        let mut p = Przerwanie::nowe(10);
        let blad = launcher_windows_z_przerwaniem(&py, &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));

        let mut p = Przerwanie::nowe(10);
        let blad = program_z_przerwaniem(&py, b"print(1)\n", true, "# opis", &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));
        assert_eq!(launcher_windows(&py).unwrap(), duzy);
    }

    #[test]
    fn przerwanie_zapisu_programu_bez_czesciowych_zapisow() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("bin");
        fs::create_dir_all(&katalog).unwrap();
        let cel = katalog.join("program");
        let nowe = dane_losowe(PORCJA * 3 + 7);
        for limit in 0..=10 {
            fs::write(&cel, b"stary").unwrap();
            let mut p = Przerwanie::nowe(limit);
            let wynik = zapisz_program_z_przerwaniem(&cel, &nowe, 0o755, &mut || p.sprawdz());
            let tresc = fs::read(&cel).unwrap();
            assert!(tresc == b"stary" || tresc == nowe);
            if let Err(blad) = wynik {
                assert!(przerwany(&blad));
            }
            let mut pliki: Vec<OsString> = Vec::new();
            for wpis in fs::read_dir(&katalog).unwrap() {
                pliki.push(wpis.unwrap().file_name());
            }
            assert_eq!(pliki, vec![OsString::from("program")]);
        }

        let katalog2 = t.sciezka().join("nowe-bin");
        fs::create_dir_all(&katalog2).unwrap();
        let cel2 = katalog2.join("program");
        for limit in 0..=8 {
            let _ = fs::remove_file(&cel2);
            let mut p = Przerwanie::nowe(limit);
            let wynik = zapisz_program_z_przerwaniem(&cel2, &nowe, 0o755, &mut || p.sprawdz());
            let mut pliki: Vec<OsString> = Vec::new();
            for wpis in fs::read_dir(&katalog2).unwrap() {
                pliki.push(wpis.unwrap().file_name());
            }
            match wynik {
                Ok(zmiana) => {
                    assert!(zmiana);
                    assert_eq!(fs::read(&cel2).unwrap(), nowe);
                    assert_eq!(pliki, vec![OsString::from("program")]);
                }
                Err(blad) => {
                    assert!(przerwany(&blad));
                    assert!(!cel2.exists());
                    assert!(pliki.is_empty());
                }
            }
        }
    }

    #[test]
    fn przerwanie_instalacji_programu_bez_czesciowych_zapisow() {
        let t = Katalog::nowy();
        let bin_floty = t.sciezka().join("bin-floty");
        fs::create_dir_all(&bin_floty).unwrap();
        let zrodlo = t.sciezka().join("manimgx.py");
        let kod = dane_losowe(PORCJA + 11);
        fs::write(&zrodlo, &kod).unwrap();
        let modul = t.sciezka().join("jarvo_rdzen.abi3.so");
        let modul_dane = dane_losowe(PORCJA + 3);
        fs::write(&modul, &modul_dane).unwrap();
        let python = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        let cel = bin_floty.join(if WINDOWS { "manimgx.exe" } else { "manimgx" });
        let cel_modulu = bin_floty.join("jarvo_rdzen.abi3.so");
        let stara = b"stary program".to_vec();
        let stary_modul = b"stary modul".to_vec();
        let nowa = program(&python, &kod, WINDOWS, NAGLOWEK_SH).unwrap();
        for limit in 0..=40 {
            fs::write(&cel, &stara).unwrap();
            fs::write(&cel_modulu, &stary_modul).unwrap();
            let mut p = Przerwanie::nowe(limit);
            let wynik = zainstaluj_z_przerwaniem(&bin_floty, &python, &zrodlo, Some(&modul), &mut || p.sprawdz());
            let tresc = fs::read(&cel).unwrap();
            assert!(tresc == stara || tresc == nowa);
            let tresc_modulu = fs::read(&cel_modulu).unwrap();
            assert!(tresc_modulu == stary_modul || tresc_modulu == modul_dane);
            for wpis in fs::read_dir(&bin_floty).unwrap() {
                let nazwa = wpis.unwrap().file_name().to_string_lossy().into_owned();
                assert!(!nazwa.ends_with(".nowy"), "został plik tymczasowy {nazwa}");
            }
            match wynik {
                Ok(zmiany) => assert_eq!(zmiany, vec![cel.clone()]),
                Err(blad) => assert!(przerwany(&blad)),
            }
        }
    }

    #[test]
    fn przerwanie_przy_sprzataniu_starych_w_bin_floty() {
        let t = Katalog::nowy();
        let bin_floty = t.sciezka().join("bin-floty");
        fs::create_dir_all(&bin_floty).unwrap();
        for i in 0..3 {
            fs::write(bin_floty.join(format!(".manimgx.{i}.stary")), b"stary").unwrap();
        }
        let zrodlo = t.sciezka().join("manimgx.py");
        fs::write(&zrodlo, b"print(1)\n").unwrap();
        let python = przygotuj_pythona_windows(&t.sciezka().join("py"), 0x8664);
        let mut p = Przerwanie::nowe(2);
        let blad =
            zainstaluj_z_przerwaniem(&bin_floty, &python, &zrodlo, None, &mut || p.sprawdz()).unwrap_err();
        assert!(przerwany(&blad));
        let cel = bin_floty.join(if WINDOWS { "manimgx.exe" } else { "manimgx" });
        assert!(!cel.exists());
        let mut stare = 0;
        for wpis in fs::read_dir(&bin_floty).unwrap() {
            if wpis.unwrap().file_name().to_string_lossy().ends_with(".stary") {
                stare += 1;
            }
        }
        assert_eq!(stare, 2);
    }
}
