//! ManimGX w Jarvie natywnie: program `manimgx` z instalacją przy pierwszym użyciu (docs/NATYWNIE.md M04, etap E11).
//!
//! Skille Wideografa wołają `manimgx inspect|render …` (profiles/jarvo-wideo/skills/wideo/film-z-kodu/references/
//! manimgx.md). Venv `manimgx` z manifestu (vendor/natywne.yaml, `kiedy: przy-uzyciu`: ManimGX 0.1.1 na Pythonie 3.13
//! z locka infra/python/requirements-manimgx.txt z sumami sha256) instaluje rust/jarvo-logika-instalacji/src/przy_uzyciu.rs, z postępem na stderr
//! (ok. 85 MB pobrania na Windows, 64 MB na macOS, ok. 230 MB na dysku; próba na Windows 11: 12 s), ale dopiero za
//! zgodą (docs/NATYWNIE.md c3 pkt 9: „z paskiem i pytaniem”): w terminalu właściciela pierwsze wywołanie pyta
//! „Pobrać teraz? [t/N]”, a proces floty (agent, rutyna, karta kanbana; znaczniki jak w rust/jarvo-logika-instalacji/src/srodowisko.rs) albo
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
#[cfg(test)]
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst, z_nazwa, zlacz, zlacz_wiele};
use jarvo_fundament::system;

/// Ten kod działa na Windows (`os.name == "nt"`).
pub const WINDOWS: bool = cfg!(windows);
/// Wpis `venvy.manimgx` w vendor/natywne.yaml.
pub const VENV: &str = "manimgx";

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
#[cfg(test)]
#[derive(Debug)]
pub(crate) enum BladOperacji {
    Manimgx(BladManimgx),
    Rdzen(Blad),
}

#[cfg(test)]
impl From<BladManimgx> for BladOperacji {
    fn from(blad: BladManimgx) -> Self {
        BladOperacji::Manimgx(blad)
    }
}

#[cfg(test)]
impl From<Blad> for BladOperacji {
    fn from(blad: Blad) -> Self {
        BladOperacji::Rdzen(blad)
    }
}

#[cfg(test)]
impl std::fmt::Display for BladOperacji {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladOperacji::Manimgx(b) => b.fmt(f),
            BladOperacji::Rdzen(b) => b.fmt(f),
        }
    }
}

#[cfg(test)]
impl std::error::Error for BladOperacji {}

/// Błąd operacji z możliwością rozpoznania błędu domenowego (do `stan` i `main`, które go łapią).
pub trait BladManimgxOps: From<Blad> + From<BladManimgx> {
    fn manimgx(&self) -> Option<&BladManimgx>;
}

#[cfg(test)]
impl BladManimgxOps for BladOperacji {
    fn manimgx(&self) -> Option<&BladManimgx> {
        match self {
            BladOperacji::Manimgx(b) => Some(b),
            BladOperacji::Rdzen(_) => None,
        }
    }
}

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
    jarvo_fundament::json::wczytaj_json(p)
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
/// `rust/jarvo-logika-instalacji/src/przy_uzyciu.rs`; inaczej None (nigdy kod z katalogu bieżącego).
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
    if zlacz_wiele(&app, &["vendor", "natywne.lock.json"]).is_file() {
        Some(app)
    } else {
        None
    }
}

/// Program manimgx venvu.
pub(crate) fn program_venvu(katalog: &Path) -> PathBuf {
    let katalog = system::pathlib(katalog.as_os_str());
    let p = if WINDOWS {
        katalog.join("Scripts").join("manimgx.exe")
    } else {
        katalog.join("bin").join("manimgx")
    };
    system::pathlib(p.as_os_str())
}

/// Błąd „jeszcze nie zainstalowany” z tym, ile pobierze pierwsza instalacja (manifest tej wersji, bez sieci).
pub(crate) fn przed_instalacja(pobranie_mb: Option<&str>, venv_mb: Option<&str>) -> BladManimgx {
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
pub(crate) fn katalog_wyniku(args: &[String]) -> Option<PathBuf> {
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
pub(crate) fn odpowiedz_zgody(linia: &str) -> bool {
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
pub(crate) enum Tryb {
    JarvoStan,
    JarvoZainstaluj,
    Normalny,
}

/// Tryb `main` z pierwszego argumentu (`args[:1] == [...]`).
pub(crate) fn tryb_args(args: &[String]) -> Tryb {
    match args.first().map(String::as_str) {
        Some("--jarvo-stan") => Tryb::JarvoStan,
        Some("--jarvo-zainstaluj") => Tryb::JarvoZainstaluj,
        _ => Tryb::Normalny,
    }
}

/// Katalogi do założenia przed uruchomieniem: cache i katalog pliku z `-o`, bez `""` i `"."`.
pub(crate) fn katalogi_do_zalozenia(cache: &Path, wynik: Option<&Path>) -> Vec<PathBuf> {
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

#[cfg(test)]
mod testy {
    use std::collections::{HashMap, VecDeque};
    use std::ffi::OsString;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::testowe::Katalog;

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
        fs::create_dir_all(app.join("vendor")).unwrap();
        fs::write(app.join("vendor").join("natywne.lock.json"), b"{}").unwrap();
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
}
