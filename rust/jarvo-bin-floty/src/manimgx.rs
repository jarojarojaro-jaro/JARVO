//! `manimgx`: natywny launcher ManimGX z argv0 binarki Jarva (bez Pythona w launcherze).
//!
//! Cała logika polecenia (tryby `--jarvo-stan` i `--jarvo-zainstaluj`, pytanie o zgodę, katalog cache, katalog
//! pliku z `render -o`, przekazanie do programu venvu) jest w `jarvo_narzedzia::manimgx`. Ta skrzynia dokłada cechy
//! `Natywne`, `StanZaleznosci` i `MainZaleznosci`: instalację venvu przez `jarvo_logika_instalacji::przy_uzyciu`, proces
//! programu venvu, sygnały i wejście/wyjście. Zewnętrzny program `manimgx` i jego venv to narzędzie; launcher
//! Jarva nie uruchamia Pythona.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, BufRead, Write};
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::otoczenie::Otoczenie;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::przy_uzyciu;
use jarvo_logika_instalacji::srodowisko;
use jarvo_logika_instalacji::venvy;
use jarvo_narzedzia::manimgx as rdzen;

#[cfg(windows)]
use jarvo_fundament::proces::kod as kod_procesu;

/// Nazwa programu floty rozpoznawana z `argv[0]`.
pub(crate) const NAZWA: &str = "manimgx";

/// Błąd launchera ManimGX: błąd domenowy `BladManimgx`, błąd `przy_uzyciu` albo błąd rdzenia.
#[derive(Debug)]
enum BladLauncher {
    Manimgx(rdzen::BladManimgx),
    PrzyUzyciu(przy_uzyciu::BladPrzyUzyciu),
    Rdzen(Blad),
}

impl From<Blad> for BladLauncher {
    fn from(blad: Blad) -> Self {
        BladLauncher::Rdzen(blad)
    }
}

impl From<rdzen::BladManimgx> for BladLauncher {
    fn from(blad: rdzen::BladManimgx) -> Self {
        BladLauncher::Manimgx(blad)
    }
}

impl From<przy_uzyciu::BladPrzyUzyciu> for BladLauncher {
    fn from(blad: przy_uzyciu::BladPrzyUzyciu) -> Self {
        BladLauncher::PrzyUzyciu(blad)
    }
}

impl From<przy_uzyciu::BladOperacji> for BladLauncher {
    fn from(blad: przy_uzyciu::BladOperacji) -> Self {
        match blad {
            przy_uzyciu::BladOperacji::PrzyUzyciu(b) => BladLauncher::PrzyUzyciu(b),
            przy_uzyciu::BladOperacji::Rdzen(b) => BladLauncher::Rdzen(b),
        }
    }
}

impl rdzen::BladManimgxOps for BladLauncher {
    fn manimgx(&self) -> Option<&rdzen::BladManimgx> {
        match self {
            BladLauncher::Manimgx(b) => Some(b),
            _ => None,
        }
    }
}

impl przy_uzyciu::BladPrzyUzyciuOps for BladLauncher {
    fn opis_bledu(&self) -> przy_uzyciu::OpisBledu {
        match self {
            BladLauncher::Rdzen(b) => przy_uzyciu::opis_bledu(b),
            _ => przy_uzyciu::OpisBledu::default(),
        }
    }
}

/// Kontekst instalacji natywnej: kod aktywnej wersji i jej układ.
struct Kontekst {
    app: PathBuf,
    u: Uklad,
}

fn klucz_env(klucz: OsString) -> String {
    let tekst = klucz.to_string_lossy().into_owned();
    if rdzen::WINDOWS { tekst.to_uppercase() } else { tekst }
}

/// `przy_uzyciu(env)` z oryginału: kod aktywnej wersji (`rust/jarvo-logika-instalacji/src/przy_uzyciu.rs`) i układ, gdy to instalacja natywna.
fn kontekst(env: &HashMap<String, OsString>, argv0: Option<&OsStr>) -> Result<Option<Kontekst>, BladLauncher> {
    let Some(korzen) = rdzen::korzen_instalacji(env, argv0)? else {
        return Ok(None);
    };
    let current = rdzen::czytaj_json(&zlacz_wiele(&korzen, &["program", "current.json"]));
    let repo = env.zmienna("JARVO_REPO").map(|v| v.to_string_lossy().into_owned());
    let Some(app) = rdzen::sciezka_aplikacji(repo.as_deref(), &current) else {
        return Ok(None);
    };
    let mut z_korzeniem = env.clone();
    z_korzeniem.insert("JARVO_ROOT".to_owned(), OsString::from(tekst_sciezki(&korzen)));
    let u = przy_uzyciu::uklad(&z_korzeniem)?;
    Ok(Some(Kontekst { app, u }))
}

fn katalog_z_wpisu(v: &Value) -> Result<String, BladLauncher> {
    match v {
        Value::Object(mapa) => match mapa.get("katalog") {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
            )
            .into()),
            None => Err(Blad::komunikat(Rodzaj::BrakKlucza, "katalog").into()),
        },
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )
        .into()),
    }
}

fn wartosc_lub_none(v: Option<&Value>) -> Option<String> {
    v.filter(|x| prawdziwa(x)).map(tekst_pythona)
}

fn log_manimgx(tekst: &str) -> Result<(), BladLauncher> {
    let mut err = io::stderr().lock();
    writeln!(err, "{}", rdzen::log_tekst(tekst)).map_err(|e| BladLauncher::from(Blad::bez_sciezki(e)))?;
    err.flush().map_err(|e| BladLauncher::from(Blad::bez_sciezki(e)))?;
    Ok(())
}

/// Wspólny stan dla `--jarvo-stan`, `znajdz`, `zgoda` i `main`.
struct NatywneManimgx {
    app: PathBuf,
    u: Uklad,
}

impl rdzen::Natywne<BladLauncher> for NatywneManimgx {
    fn gotowy_venv(&mut self) -> Result<Option<String>, BladLauncher> {
        match przy_uzyciu::gotowy_venv(&self.u, rdzen::VENV, None, &self.app) {
            Ok(Some(wpis)) => katalog_z_wpisu(&wpis).map(Some),
            Ok(None) => Ok(None),
            Err(przy_uzyciu::BladOperacji::PrzyUzyciu(_)) => Ok(None),
            Err(przy_uzyciu::BladOperacji::Rdzen(b)) => Err(b.into()),
        }
    }

    fn zainstaluj_venv(&mut self) -> Result<String, BladLauncher> {
        let mut log = |tekst: &str| -> Result<(), BladLauncher> { log_manimgx(tekst) };
        let mut sasiedzi = SasiedziManimgx;
        let mut przerwanie = || Ok::<(), io::Error>(());
        match przy_uzyciu::venv(
            &self.u,
            rdzen::VENV,
            None,
            &self.app,
            &mut log,
            &mut sasiedzi,
            &mut przerwanie,
        ) {
            Ok(wpis) => katalog_z_wpisu(&wpis),
            Err(BladLauncher::PrzyUzyciu(b)) => Err(rdzen::BladManimgx::new(b.komunikat, "", false).into()),
            Err(inny) => Err(inny),
        }
    }

    fn opis_venvu(&mut self) -> Result<Option<rdzen::OpisVenvu>, BladLauncher> {
        match przy_uzyciu::opis_venvu(&self.u, rdzen::VENV, None, None, &self.app) {
            Ok(v) => Ok(Some((
                wartosc_lub_none(v.get("pobranie_mb")),
                wartosc_lub_none(v.get("venv_mb")),
            ))),
            Err(przy_uzyciu::BladOperacji::PrzyUzyciu(_)) => Ok(None),
            Err(przy_uzyciu::BladOperacji::Rdzen(b)) => Err(b.into()),
        }
    }
}

struct SasiedziManimgx;

impl przy_uzyciu::Sasiedzi<BladLauncher> for SasiedziManimgx {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladLauncher> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladLauncher::from)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, BladLauncher> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), BladLauncher>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), BladLauncher> {
        venvy::zainstaluj::<BladLauncher>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

fn znajdz(env: &HashMap<String, OsString>, instaluj: bool, argv0: Option<&OsStr>) -> Result<PathBuf, BladLauncher> {
    let natywne = kontekst(env, argv0)?.map(|k| NatywneManimgx { app: k.app, u: k.u });
    rdzen::znajdz(env, instaluj, natywne)
}

fn katalog_cache(env: &HashMap<String, OsString>, argv0: Option<&OsStr>) -> Result<PathBuf, BladLauncher> {
    rdzen::katalog_cache(env, || Ok(kontekst(env, argv0)?.map(|k| k.u.jarvo_dane())))
}

struct StanZ<'a, 'b> {
    env: &'a HashMap<String, OsString>,
    argv0: Option<&'b OsStr>,
}

impl rdzen::StanZaleznosci<BladLauncher> for StanZ<'_, '_> {
    type Opis = Value;

    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, BladLauncher> {
        znajdz(self.env, instaluj, self.argv0)
    }

    fn katalog_cache(&mut self) -> Result<PathBuf, BladLauncher> {
        katalog_cache(self.env, self.argv0)
    }

    fn opis_przy_uzyciu(&mut self) -> Result<Option<Value>, BladLauncher> {
        let Some(k) = kontekst(self.env, self.argv0)? else {
            return Ok(None);
        };
        match przy_uzyciu::opis_venvu(&k.u, rdzen::VENV, None, None, &k.app) {
            Ok(v) => Ok(Some(v)),
            Err(przy_uzyciu::BladOperacji::PrzyUzyciu(_)) => Ok(None),
            Err(przy_uzyciu::BladOperacji::Rdzen(b)) => Err(b.into()),
        }
    }
}

fn stan_json(env: &HashMap<String, OsString>, argv0: Option<&OsStr>) -> Result<String, BladLauncher> {
    let stan = rdzen::stan(StanZ { env, argv0 })?;
    let mut mapa = Map::new();
    match stan {
        rdzen::Stan::Gotowy { program, cache } => {
            mapa.insert("program".to_owned(), Value::String(program));
            mapa.insert("gotowy".to_owned(), Value::Bool(true));
            mapa.insert("cache".to_owned(), Value::String(cache));
        }
        rdzen::Stan::Niegotowy {
            powod,
            cache,
            przy_uzyciu,
        } => {
            mapa.insert("program".to_owned(), Value::Null);
            mapa.insert("gotowy".to_owned(), Value::Bool(false));
            mapa.insert("powod".to_owned(), Value::String(powod));
            mapa.insert("cache".to_owned(), Value::String(cache));
            if let Some(o) = przy_uzyciu {
                mapa.insert("przy_uzyciu".to_owned(), o);
            }
        }
    }
    Ok(dumps(&Value::Object(mapa), false, false, Some(2)))
}

fn env_jako_json(env: &HashMap<String, OsString>) -> Value {
    let mut mapa = Map::new();
    for (klucz, wartosc) in env {
        mapa.insert(klucz.clone(), Value::String(wartosc.to_string_lossy().into_owned()));
    }
    Value::Object(mapa)
}

#[cfg(unix)]
fn terminal_wejscia() -> bool {
    use std::io::IsTerminal;

    let stan = if io::stdin().is_terminal() {
        przy_uzyciu::StanStrumienia::Terminal
    } else {
        przy_uzyciu::StanStrumienia::NieTerminal
    };
    przy_uzyciu::terminal(stan, false, |_| false)
}

#[cfg(windows)]
fn konsola_windows(_fd: i64) -> bool {
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Console::{GetConsoleMode, GetStdHandle, STD_INPUT_HANDLE};

    // SAFETY: GetStdHandle nie przyjmuje wskaźników i zwraca uchwyt standardowego wejścia procesu.
    let uchwyt = unsafe { GetStdHandle(STD_INPUT_HANDLE) };
    if uchwyt.is_null() || uchwyt == INVALID_HANDLE_VALUE {
        return false;
    }
    let mut tryb: u32 = 0;
    // SAFETY: `tryb` to lokalna zmienna u32; GetConsoleMode pisze do niej tylko dla poprawnego uchwytu konsoli.
    unsafe { GetConsoleMode(uchwyt, &mut tryb) != 0 }
}

#[cfg(windows)]
fn terminal_wejscia() -> bool {
    use std::io::IsTerminal;

    if !io::stdin().is_terminal() {
        return false;
    }
    przy_uzyciu::terminal(przy_uzyciu::StanStrumienia::Deskryptor(0), true, konsola_windows)
}

#[cfg(not(any(unix, windows)))]
fn terminal_wejscia() -> bool {
    false
}

fn zgoda_w_terminalu(
    env: &HashMap<String, OsString>,
    blad: &rdzen::BladManimgx,
    argv0: Option<&OsStr>,
) -> Result<bool, BladLauncher> {
    let Some(k) = kontekst(env, argv0)? else {
        return Ok(false);
    };
    let terminal = terminal_wejscia();
    if !terminal {
        return Ok(false);
    }
    let flota = srodowisko::proces_floty(&env_jako_json(env), &k.u.dane)?;
    if flota.is_some() {
        return Ok(false);
    }
    let pytanie = rdzen::pytanie_zgody(&blad.opis);
    {
        let mut err = io::stderr().lock();
        err.write_all(pytanie.as_bytes())
            .map_err(|e| BladLauncher::from(Blad::bez_sciezki(e)))?;
        err.flush().map_err(|e| BladLauncher::from(Blad::bez_sciezki(e)))?;
    }
    let mut linia = String::new();
    io::stdin()
        .lock()
        .read_line(&mut linia)
        .map_err(|e| BladLauncher::from(Blad::bez_sciezki(e)))?;
    Ok(rdzen::zgoda_w_terminalu(terminal, flota.as_deref(), &linia))
}

fn wypisz_tekst(tekst: &str, blad: bool) -> Result<(), Blad> {
    if blad {
        let mut err = io::stderr().lock();
        writeln!(err, "{tekst}").map_err(Blad::bez_sciezki)?;
        err.flush().map_err(Blad::bez_sciezki)?;
    } else {
        let mut out = io::stdout().lock();
        writeln!(out, "{tekst}").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)?;
    }
    Ok(())
}

#[cfg(unix)]
fn uruchom_program(program: &Path, args: &[OsString], env: &HashMap<String, OsString>) -> Result<i32, Blad> {
    use std::os::unix::process::CommandExt;

    io::stdout().flush().map_err(Blad::bez_sciezki)?;
    io::stderr().flush().map_err(Blad::bez_sciezki)?;
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.env_clear();
    for (klucz, wartosc) in env {
        cmd.env(klucz, wartosc);
    }
    let blad = cmd.exec();
    Err(Blad::systemu(blad, program))
}

#[cfg(windows)]
fn uruchom_program(program: &Path, args: &[OsString], env: &HashMap<String, OsString>) -> Result<i32, Blad> {
    let _straz = crate::uruchom::StrazSigint::now();
    let mut cmd = Command::new(program);
    cmd.args(args);
    cmd.env_clear();
    for (klucz, wartosc) in env {
        cmd.env(klucz, wartosc);
    }
    match cmd.status() {
        Ok(status) => Ok(kod_procesu(status)),
        Err(e) => {
            let opis = match e.raw_os_error() {
                Some(kod) => jarvo_fundament::system::opis_bledu(kod),
                None => e.to_string(),
            };
            wypisz_tekst(&rdzen::komunikat_uruchomienia(program, &opis), true)?;
            Ok(126)
        }
    }
}

#[cfg(not(any(unix, windows)))]
fn uruchom_program(_program: &Path, _args: &[OsString], _env: &HashMap<String, OsString>) -> Result<i32, Blad> {
    Err(Blad::komunikat(
        Rodzaj::Programy,
        "manimgx: uruchamianie programu nie jest obsługiwane na tej platformie",
    ))
}

struct MainManimgx {
    argv: Vec<OsString>,
    env: HashMap<String, OsString>,
    argv0: Option<OsString>,
}

impl MainManimgx {
    fn nowy(argv: &[OsString]) -> Self {
        let mut env = HashMap::new();
        for (klucz, wartosc) in std::env::vars_os() {
            env.insert(klucz_env(klucz), wartosc);
        }
        let argv0 = std::env::args_os().next().filter(|a| !a.is_empty());
        MainManimgx {
            argv: argv.to_vec(),
            env,
            argv0,
        }
    }
}

impl rdzen::MainZaleznosci<BladLauncher> for MainManimgx {
    fn args(&mut self) -> Result<Vec<String>, BladLauncher> {
        Ok(self.argv.iter().map(|a| a.to_string_lossy().into_owned()).collect())
    }

    fn stan_json(&mut self) -> Result<String, BladLauncher> {
        stan_json(&self.env, self.argv0.as_deref())
    }

    fn znajdz(&mut self, instaluj: bool) -> Result<PathBuf, BladLauncher> {
        znajdz(&self.env, instaluj, self.argv0.as_deref())
    }

    fn zgoda(&mut self, blad: &rdzen::BladManimgx) -> Result<bool, BladLauncher> {
        zgoda_w_terminalu(&self.env, blad, self.argv0.as_deref())
    }

    fn katalog_cache(&mut self) -> Result<PathBuf, BladLauncher> {
        katalog_cache(&self.env, self.argv0.as_deref())
    }

    fn ustaw_cache(&mut self, cache: &Path) -> Result<(), BladLauncher> {
        self.env
            .insert("MANIMGX_CACHE_DIR".to_owned(), OsString::from(tekst_sciezki(cache)));
        Ok(())
    }

    fn zrob_katalog(&mut self, katalog: &Path) {
        let _ = fs::create_dir_all(katalog);
    }

    fn uruchom(&mut self, program: &Path, _args: &[String]) -> Result<i32, BladLauncher> {
        uruchom_program(program, &self.argv, &self.env).map_err(BladLauncher::from)
    }

    fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), BladLauncher> {
        wypisz_tekst(tekst, blad).map_err(BladLauncher::from)
    }
}

/// Polecenie `manimgx` z argumentami `argv` (bez `argv[0]`); kod wyjścia albo błąd rdzenia.
pub(crate) fn uruchom(argv: &[OsString]) -> Result<i32, Blad> {
    let mut main = MainManimgx::nowy(argv);
    match rdzen::main(&mut main) {
        Ok(kod) => Ok(kod),
        Err(BladLauncher::Rdzen(b)) => Err(b),
        Err(BladLauncher::PrzyUzyciu(b)) => Err(Blad::komunikat(Rodzaj::Programy, b.komunikat)),
        Err(BladLauncher::Manimgx(b)) => Err(Blad::komunikat(Rodzaj::Programy, b.komunikat())),
    }
}
