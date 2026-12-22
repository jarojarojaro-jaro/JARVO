//! `uruchom`: natywne wykonanie programów floty bez Pythona jako launchera.

use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitStatus};

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::proces::kod as kod_procesu;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::system;
use jarvo_logika_instalacji::programy_floty::{self as rdzen, RodzajProgramu, Slownik};

use crate::METADANE;

/// Nazwa programu floty z `argv[0]`: sama nazwa pliku, na Windows bez `.exe` (wielkość liter bez znaczenia), na
/// POSIX dokładnie. `None`, gdy to nie jest program floty (np. `jarvo`).
pub fn nazwa_z_argv0(argv0: &OsStr) -> Option<&'static str> {
    nazwa_z_argv0_dla(argv0, WINDOWS)
}

fn nazwa_z_argv0_dla(argv0: &OsStr, windows: bool) -> Option<&'static str> {
    let baza = system::basename(argv0);
    let baza = baza.as_os_str().to_str()?;
    let baza = if windows {
        match baza.len().checked_sub(4) {
            Some(przeciecie) if baza.get(przeciecie..).is_some_and(|s| s.eq_ignore_ascii_case(".exe")) => {
                &baza[..przeciecie]
            }
            _ => baza,
        }
    } else {
        baza
    };
    for nazwa in rdzen::SKRYPTY
        .iter()
        .chain(rdzen::NATYWNE.iter())
        .chain(rdzen::PROGRAMY.iter())
        .copied()
        .chain(std::iter::once(crate::manimgx::NAZWA))
    {
        let pasuje = if windows {
            baza.eq_ignore_ascii_case(nazwa)
        } else {
            baza == nazwa
        };
        if pasuje {
            return Some(nazwa);
        }
    }
    None
}

/// Program floty `nazwa` z argumentami `argv`: skrypty `<app>/infra/bin/<nazwa>` aktywną wersją Pythona z
/// instalacji, `python3` i `tesseract` jako programy z `<stan>/narzedzia.json`, `manimgx` natywnym launcheriem
/// ManimGX. Dziedziczy wejście, wyjście i błędy potomka; zwraca jego kod wyjścia (na POSIX ujemny numer sygnału,
/// jak `subprocess.call`). Błędy dziedziny (`Rodzaj::Programy`, np. brak `current.json`, skryptu, lekkiej instalacji,
/// programu narzędzia) i błąd startu procesu wypisuje jako `nazwa: komunikat` na stderr i zwraca `Ok(1)`; inne błędy
/// zwraca jako `Err`.
pub fn uruchom(nazwa: &str, argv: &[OsString]) -> Result<i32, Blad> {
    let wynik = if nazwa == crate::manimgx::NAZWA {
        crate::manimgx::uruchom(argv)
    } else {
        let poczatki = poczatki_programu();
        let mut env = Srodowisko::z_procesu();
        match rdzen::rodzaj_programu(nazwa) {
            Some(RodzajProgramu::Natywny) => uruchom_natywny(nazwa, argv, &poczatki, &mut env),
            Some(RodzajProgramu::Skrypt) => uruchom_skrypt(nazwa, argv, &poczatki, &mut env),
            Some(RodzajProgramu::Program) => uruchom_program(nazwa, argv, &poczatki, &mut env),
            None => Err(Blad::komunikat(Rodzaj::Programy, rdzen::nieznany_program())),
        }
    };
    match wynik {
        Ok(kod) => Ok(kod),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Programy,
            tekst,
        }) => {
            wypisz_blad(nazwa, &tekst);
            Ok(1)
        }
        Err(blad) => Err(blad),
    }
}

fn poczatki_programu() -> Vec<OsString> {
    let mut wynik = Vec::new();
    if let Some(argv0) = std::env::args_os().next()
        && !argv0.is_empty()
    {
        if Path::new(&argv0).components().count() <= 1
            && let Some(znaleziony) = system::ktory(argv0.as_os_str(), None)
        {
            wynik.push(znaleziony);
        }
        wynik.push(argv0);
    }
    if let Ok(exe) = std::env::current_exe() {
        let exe = bez_prefixu_nt(exe);
        if !exe.as_os_str().is_empty() {
            wynik.push(exe.into_os_string());
        }
    }
    wynik
}

fn bez_prefixu_nt(p: PathBuf) -> PathBuf {
    #[cfg(windows)]
    {
        let tekst = p.to_string_lossy().into_owned();
        if let Some(reszta) = tekst.strip_prefix("\\\\?\\")
            && reszta.as_bytes().get(1) == Some(&b':')
        {
            return PathBuf::from(reszta);
        }
    }
    p
}

#[derive(Debug)]
struct Srodowisko {
    pary: Vec<(OsString, OsString)>,
}

impl Srodowisko {
    fn z_procesu() -> Self {
        let mut srodowisko = Srodowisko {
            pary: std::env::vars_os().collect(),
        };
        srodowisko.usun_obce_pythona();
        srodowisko
    }

    fn usun_obce_pythona(&mut self) {
        self.pary.retain(|(klucz, _)| {
            let k = klucz.to_string_lossy();
            let obca = if WINDOWS {
                k.eq_ignore_ascii_case("PYTHONPATH") || k.eq_ignore_ascii_case("PYTHONHOME")
            } else {
                k == "PYTHONPATH" || k == "PYTHONHOME"
            };
            !obca
        });
    }

    fn indeks(&self, klucz: &str) -> Option<usize> {
        self.pary.iter().position(|(k, _)| {
            let k = k.to_string_lossy();
            if WINDOWS {
                k.to_uppercase() == klucz.to_uppercase()
            } else {
                k == klucz
            }
        })
    }

    fn wartosc(&self, klucz: &str) -> Option<&OsString> {
        self.indeks(klucz).map(|i| &self.pary[i].1)
    }
}

impl Slownik for Srodowisko {
    type Blad = Blad;

    fn klucze(&self) -> Result<Vec<String>, Blad> {
        Ok(self
            .pary
            .iter()
            .map(|(klucz, _)| klucz.to_string_lossy().into_owned())
            .collect())
    }

    fn pobierz(&self, klucz: &str) -> Result<String, Blad> {
        Ok(self
            .wartosc(klucz)
            .map(|wartosc| wartosc.to_string_lossy().into_owned())
            .unwrap_or_default())
    }

    fn ustaw(&mut self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
        if let Some(i) = self.indeks(klucz) {
            self.pary[i].1 = OsString::from(wartosc);
        } else {
            self.pary.push((OsString::from(klucz), OsString::from(wartosc)));
        }
        Ok(())
    }
}

fn uruchom_natywny(nazwa: &str, argv: &[OsString], poczatki: &[OsString], env: &mut Srodowisko) -> Result<i32, Blad> {
    let program = rdzen::katalog_programu(poczatki)?;
    rdzen::uzupelnij_srodowisko(&program, env)?;
    let argv: Vec<String> = argv.iter().map(|a| a.to_string_lossy().into_owned()).collect();
    if nazwa == "jarvo-model" {
        crate::model::uruchom(&argv, &program, &env.pary)
    } else {
        crate::ekran::uruchom(&argv, &env.pary)
    }
}

fn uruchom_skrypt(nazwa: &str, argv: &[OsString], poczatki: &[OsString], env: &mut Srodowisko) -> Result<i32, Blad> {
    let (program, p) = rdzen::przygotuj_skrypt(nazwa, poczatki)?;
    let python = python_dla_skryptu(&program)?;
    rdzen::uzupelnij_srodowisko(&program, env)?;
    let mut cmd = Command::new(python.as_str());
    cmd.arg(p.as_os_str());
    cmd.args(argv);
    ustaw_env(&mut cmd, env);
    match czekaj(&mut cmd) {
        Ok(status) => Ok(kod_procesu(status)),
        Err(e) => {
            wypisz_blad(nazwa, &Blad::systemu(e, Path::new(&python)).to_string());
            Ok(1)
        }
    }
}

fn uruchom_program(nazwa: &str, argv: &[OsString], poczatki: &[OsString], env: &mut Srodowisko) -> Result<i32, Blad> {
    let program = if nazwa == "python3" {
        katalog_programu_python(poczatki)?
    } else {
        rdzen::katalog_programu(poczatki)?
    };
    let cel = if nazwa == "python3" {
        python_dla_programu(&program)?
    } else {
        rdzen::program_narzedzia(nazwa, &program, "")?
    };
    rdzen::uzupelnij_srodowisko(&program, env)?;
    let mut cmd = Command::new(cel.as_str());
    cmd.args(argv);
    ustaw_env(&mut cmd, env);
    match czekaj(&mut cmd) {
        Ok(status) => Ok(kod_procesu(status)),
        Err(e) => {
            wypisz_blad(nazwa, &Blad::systemu(e, Path::new(&cel)).to_string());
            Ok(1)
        }
    }
}

fn katalog_programu_python(poczatki: &[OsString]) -> Result<PathBuf, Blad> {
    match rdzen::katalog_programu(poczatki) {
        Ok(program) => Ok(program),
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Programy,
            tekst,
        }) => {
            for start in poczatki {
                if start.is_empty() {
                    continue;
                }
                let pelna = system::abspath(start).map_err(Blad::bez_sciezki)?;
                let mut p = rodzic_pathlib(&system::pathlib(pelna.as_os_str()));
                for _ in 0..rdzen::POZIOMY {
                    if zlacz(&zlacz(&p, "bin-floty"), METADANE).is_file() {
                        return Ok(p);
                    }
                    let wyzej = rodzic_pathlib(&p);
                    if wyzej == p {
                        break;
                    }
                    p = wyzej;
                }
            }
            Err(Blad::komunikat(Rodzaj::Programy, tekst))
        }
        Err(blad) => Err(blad),
    }
}

fn python_dla_skryptu(program: &Path) -> Result<String, Blad> {
    if let Some(python) = python_z_metadanych(program) {
        return Ok(python);
    }
    python_dla_programu(program)
}

fn python_dla_programu(program: &Path) -> Result<String, Blad> {
    let fallback = python_z_metadanych(program)
        .or_else(|| {
            let p = python_domyslny(program);
            (!p.is_empty()).then_some(p)
        })
        .or_else(|| python_z_path(program));
    rdzen::program_narzedzia("python3", program, &fallback.unwrap_or_default())
}

fn python_z_path(program: &Path) -> Option<String> {
    let sciezka = std::env::var_os("PATH")?;
    let bin_floty = system::normcase(zlacz(program, "bin-floty").as_os_str());
    let katalogi: Vec<OsString> = std::env::split_paths(&sciezka)
        .filter(|katalog| {
            let katalog = system::pathlib(katalog.as_os_str());
            system::normcase(katalog.as_os_str()) != bin_floty
        })
        .map(|katalog| katalog.into_os_string())
        .collect();
    let przefiltrowana = std::env::join_paths(katalogi).ok()?;
    let biezacy = std::env::current_exe().ok();
    let mut nazwy: Vec<&str> = vec!["python3"];
    if WINDOWS {
        nazwy.push("python");
    }
    for nazwa in nazwy {
        if let Some(p) = system::ktory(OsStr::new(nazwa), Some(przefiltrowana.as_os_str())) {
            let p = system::pathlib(p.as_os_str());
            if p.is_file() && !biezacy.as_ref().is_some_and(|exe| ten_sam_plik(&p, exe)) {
                return Some(tekst_sciezki(&p));
            }
        }
    }
    None
}

fn ten_sam_plik(a: &Path, b: &Path) -> bool {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;

        match (std::fs::metadata(a), std::fs::metadata(b)) {
            (Ok(x), Ok(y)) => x.dev() == y.dev() && x.ino() == y.ino(),
            _ => false,
        }
    }
    #[cfg(not(unix))]
    {
        match (std::fs::canonicalize(a), std::fs::canonicalize(b)) {
            (Ok(x), Ok(y)) => system::normcase(x.as_os_str()) == system::normcase(y.as_os_str()),
            _ => false,
        }
    }
}

fn python_z_metadanych(program: &Path) -> Option<String> {
    let bin_dir = zlacz(program, "bin-floty");
    let meta = zlacz(&bin_dir, METADANE);
    let dane = rdzen::czytaj_json(&meta);
    match dane.get("python") {
        Some(Value::String(sciezka)) if !sciezka.is_empty() => {
            let p = system::pathlib(Path::new(sciezka).as_os_str());
            if p.is_file() { Some(tekst_sciezki(&p)) } else { None }
        }
        _ => None,
    }
}

fn python_domyslny(program: &Path) -> String {
    let stan = zlacz(&rodzic_pathlib(program), "stan");
    let narz = rdzen::czytaj_json(&zlacz(&stan, "narzedzia.json"));
    let katalog = match narz.get("python313") {
        Some(Value::Object(mapa)) => match mapa.get("katalog") {
            Some(Value::String(s)) if !s.is_empty() => s,
            _ => return String::new(),
        },
        _ => return String::new(),
    };
    let k = system::pathlib(Path::new(katalog).as_os_str());
    let p = if WINDOWS {
        k.join("python.exe")
    } else {
        k.join("bin").join("python3")
    };
    let p = system::pathlib(p.as_os_str());
    if p.is_file() { tekst_sciezki(&p) } else { String::new() }
}

fn ustaw_env(cmd: &mut Command, env: &Srodowisko) {
    cmd.env_clear();
    for (klucz, wartosc) in &env.pary {
        cmd.env(klucz.as_os_str(), wartosc.as_os_str());
    }
}

fn wypisz_blad(nazwa: &str, tekst: &str) {
    let mut blad = io::stderr().lock();
    let _ = writeln!(blad, "{}", rdzen::blad(nazwa, tekst));
}

fn czekaj(cmd: &mut Command) -> io::Result<ExitStatus> {
    let _straz = StrazSigint::now();
    cmd.status()
}

pub(crate) struct StrazSigint {
    #[cfg(unix)]
    stary: libc::sighandler_t,
    #[cfg(windows)]
    ok: bool,
}

impl StrazSigint {
    pub(crate) fn now() -> Self {
        #[cfg(unix)]
        {
            // SAFETY: ustawienie obsługi SIGINT w bieżącym procesie na czas czekania na potomka.
            let stary = unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) };
            StrazSigint { stary }
        }
        #[cfg(windows)]
        {
            use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
            // SAFETY: wywołanie Win32 bez wskaźników i bez wątków; przywracane w Drop.
            let ok = unsafe { SetConsoleCtrlHandler(None, 1) } != 0;
            StrazSigint { ok }
        }
        #[cfg(not(any(unix, windows)))]
        {
            StrazSigint {}
        }
    }
}

impl Drop for StrazSigint {
    fn drop(&mut self) {
        #[cfg(unix)]
        {
            if self.stary != libc::SIG_ERR {
                // SAFETY: przywrócenie poprzedniej obsługi SIGINT w bieżącym procesie.
                unsafe {
                    libc::signal(libc::SIGINT, self.stary);
                }
            }
        }
        #[cfg(windows)]
        {
            if self.ok {
                use windows_sys::Win32::System::Console::SetConsoleCtrlHandler;
                // SAFETY: przywrócenie domyślnej obsługi Ctrl+C; brak wskaźników i wątków.
                unsafe {
                    SetConsoleCtrlHandler(None, 0);
                }
            }
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::fs;

    use crate::testy::Katalog;

    fn pary(pary: &[(&str, &str)]) -> Srodowisko {
        Srodowisko {
            pary: pary
                .iter()
                .map(|(k, v)| (OsString::from(*k), OsString::from(*v)))
                .collect(),
        }
    }

    fn wartosc(env: &Srodowisko, klucz: &str) -> Option<String> {
        env.wartosc(klucz).map(|v| v.to_string_lossy().into_owned())
    }

    fn zapisz(p: &Path, dane: &[u8]) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, dane).unwrap();
    }

    #[test]
    fn nazwa_z_argv0_posix_i_windows() {
        assert_eq!(
            nazwa_z_argv0_dla(OsStr::new("/x/bin-floty/jarvo-tts"), false),
            Some("jarvo-tts")
        );
        assert_eq!(nazwa_z_argv0_dla(OsStr::new("python3"), false), Some("python3"));
        assert_eq!(nazwa_z_argv0_dla(OsStr::new("jarvo-tts.exe"), false), None);
        assert_eq!(nazwa_z_argv0_dla(OsStr::new("/x/jarvo"), false), None);
        assert_eq!(
            nazwa_z_argv0_dla(OsStr::new("/x/jarvo-stt.exe"), true),
            Some("jarvo-stt")
        );
        assert_eq!(
            nazwa_z_argv0_dla(OsStr::new("/x/JARVO-STT.EXE"), true),
            Some("jarvo-stt")
        );
        assert_eq!(
            nazwa_z_argv0_dla(OsStr::new("/x/tesseract.exe"), true),
            Some("tesseract")
        );
        assert_eq!(nazwa_z_argv0_dla(OsStr::new("/x/jarvo"), true), None);
    }

    #[test]
    fn srodowisko_dodaje_brakujace_i_path_bez_obcego_pythona() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let stan = t.sciezka().join("stan");
        let sep = if WINDOWS { ';' } else { ':' };
        let srodowisko = serde_json::json!({
            "JARVO_TTS_MODEL_DIR": "/m/paradee",
            "STARA": "z pliku",
            "PATH": format!("/jarva/bin{sep}/wspolne"),
            "LICZBA": 1
        });
        zapisz(
            &stan.join("srodowisko.json"),
            serde_json::to_string(&srodowisko).unwrap().as_bytes(),
        );
        let stary_path = format!("/wspolne{sep}/usr/bin");
        let mut env = pary(&[
            ("PYTHONPATH", "/obce"),
            ("PYTHONHOME", "/obce"),
            ("STARA", "z otoczenia"),
            ("PATH", stary_path.as_str()),
        ]);
        env.usun_obce_pythona();
        assert!(wartosc(&env, "PYTHONPATH").is_none());
        assert!(wartosc(&env, "PYTHONHOME").is_none());
        rdzen::uzupelnij_srodowisko(&program, &mut env).unwrap();
        assert_eq!(wartosc(&env, "STARA").as_deref(), Some("z otoczenia"));
        assert_eq!(wartosc(&env, "JARVO_TTS_MODEL_DIR").as_deref(), Some("/m/paradee"));
        assert_eq!(wartosc(&env, "LICZBA"), None);
        let oczekiwany_path = format!("/jarva/bin{sep}/wspolne{sep}/usr/bin");
        assert_eq!(wartosc(&env, "PATH").as_deref(), Some(oczekiwany_path.as_str()));
    }

    #[test]
    fn python_z_metadanych_i_python313_z_narzedzi() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let python = t.sciezka().join("venv").join("python");
        zapisz(&python, b"");
        let meta = serde_json::json!({"python": tekst_sciezki(&python)});
        zapisz(
            &program.join("bin-floty").join(METADANE),
            serde_json::to_string(&meta).unwrap().as_bytes(),
        );
        assert_eq!(
            python_z_metadanych(&program).as_deref(),
            Some(tekst_sciezki(&python).as_str())
        );
        assert_eq!(python_dla_skryptu(&program).unwrap(), tekst_sciezki(&python));
        assert_eq!(python_dla_programu(&program).unwrap(), tekst_sciezki(&python));
        let katalog = t.sciezka().join("python313");
        let p313 = if WINDOWS {
            katalog.join("python.exe")
        } else {
            katalog.join("bin").join("python3")
        };
        zapisz(&p313, b"");
        let narz = serde_json::json!({"python313": {"katalog": tekst_sciezki(&katalog)}});
        zapisz(
            &t.sciezka().join("stan").join("narzedzia.json"),
            serde_json::to_string(&narz).unwrap().as_bytes(),
        );
        assert_eq!(python_domyslny(&program), tekst_sciezki(&p313));
    }
}
