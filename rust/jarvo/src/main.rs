//! Polecenie `jarvo` w Ruście. `version` (też `wersja` i `--wersja`, z `--korzen KATALOG` na początku) ma szybką
//! ścieżkę z tym samym wynikiem co `polecenie_wersja` z cli.py, `skrypt` przekazuje własne argumenty do `jarvo_skrypty`; reszta idzie wprost przez `jarvo_logika_instalacji::cli::main`
//! z natywnymi `ot` i `zaplecze`, bez Pythona.

mod ot;
mod pakiet;
mod wersja;
mod wykonaj;
mod zaplecze;

pub(crate) use wykonaj::wykonaj;

use std::ffi::{OsStr, OsString};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::ExitCode;

use jarvo_fundament::otoczenie::{Otoczenie, Proces};
use jarvo_fundament::sciezki::{self, Uklad};
use jarvo_fundament::{Blad, Rodzaj, system};
use jarvo_logika_instalacji::manifest;

use crate::wersja::Awaria;

/// Otoczenie procesu z korzeniem z `--korzen` albo JARVO_ROOT jako ścieżką bezwzględną (`_ustal_korzen` z cli.py).
struct ZKorzeniem(Option<OsString>);

impl Otoczenie for ZKorzeniem {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        match (&self.0, nazwa) {
            (Some(korzen), "JARVO_ROOT") => Some(korzen.clone()),
            _ => Proces.surowa(nazwa),
        }
    }
}

/// `--korzen KATALOG` albo `--korzen=KATALOG` na początku argumentów.
fn zdejmij_korzen(argumenty: &[OsString]) -> (Option<OsString>, &[OsString]) {
    match argumenty {
        [flaga, korzen, reszta @ ..] if flaga == "--korzen" => (Some(korzen.clone()), reszta),
        [pierwszy, reszta @ ..] => match pierwszy.to_str().and_then(|a| a.strip_prefix("--korzen=")) {
            Some(korzen) => (Some(OsString::from(korzen)), reszta),
            None => (None, argumenty),
        },
        [] => (None, argumenty),
    }
}

/// Czy `katalog` wygląda na kod Jarva (jak `instalator.APP`): ma `jarvo/start.py` albo `vendor/natywne.lock.json`.
fn katalog_z_kodem(katalog: &Path) -> bool {
    katalog.join("jarvo").join("start.py").is_file() || manifest::sciezka_locka(katalog).is_file()
}

/// Katalog kodu Jarva, z którego działa ta binarka (jak `instalator.APP`): najbliższy katalog nad nią z
/// jarvo/start.py albo vendor/natywne.lock.json, ścieżką z argv[0] bez rozwiązywania dowiązań (jak
/// `os.path.abspath(__file__)`).
fn katalog_kodu() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(&p).ok())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();
    program
        .ancestors()
        .skip(1)
        .find(|k| katalog_z_kodem(k))
        .or_else(|| program.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Pełne wejście `jarvo`: `cli::main` z natywnym otoczeniem, zapleczem i adapterami modułów.
fn pelne() -> ExitCode {
    let app = katalog_kodu();
    let z = zaplecze::Zaplecze { app: app.clone() };
    let otoczenie = ot::Otoczenie::nowe(app.clone(), wykonaj::ModulyNatywne::nowe(app));
    match jarvo_logika_instalacji::cli::main(None, true, &otoczenie, &z) {
        Ok(jarvo_logika_instalacji::cli::WynikMain::Kod(kod)) => ExitCode::from(kod as u8),
        Ok(jarvo_logika_instalacji::cli::WynikMain::Ponow) => ExitCode::FAILURE,
        Err(blad) => awaria(&Awaria::z_bledu(&blad)),
    }
}

/// `cli._uklad` dla `version`: przy korzeniu z polskimi znakami, którego jeszcze nie ma (Windows), układ z samego
/// korzenia bez tworzenia czegokolwiek.
fn uklad(env: &impl Otoczenie) -> Result<Uklad, Blad> {
    match sciezki::uklad(env) {
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Uklad,
            tekst,
        }) => {
            let root = sciezki::korzen(env)?;
            if root.exists() {
                return Err(Blad::komunikat(Rodzaj::Uklad, tekst));
            }
            let w = |n: &str| root.join(n);
            Ok(Uklad::z_pol([
                root.clone(),
                w("program"),
                w("dane"),
                w("stan"),
                w("logi"),
                w("cache"),
                w("build"),
            ]))
        }
        wynik => wynik,
    }
}

fn wypisz(tekst: &OsStr) {
    let mut wyjscie = std::io::stdout().lock();
    #[cfg(unix)]
    let bajty = std::os::unix::ffi::OsStrExt::as_bytes(tekst).to_vec();
    #[cfg(windows)]
    let bajty = tekst.to_string_lossy().into_owned().into_bytes();
    let _ = wyjscie
        .write_all(&bajty)
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush());
}

fn awaria(a: &Awaria) -> ExitCode {
    eprintln!("BŁĄD: {}: {} (pełny ślad: JARVO_DEBUG=1)", a.klasa, a.komunikat);
    ExitCode::FAILURE
}

fn main() -> ExitCode {
    let mut wejscie = std::env::args_os();
    let argv0 = wejscie.next().unwrap_or_default();
    let argumenty: Vec<OsString> = wejscie.collect();
    if let Some(nazwa) = jarvo_bin_floty::nazwa_z_argv0(&argv0) {
        return match jarvo_bin_floty::uruchom(nazwa, &argumenty) {
            Ok(kod) => ExitCode::from(kod as u8),
            Err(blad) => awaria(&Awaria::z_bledu(&blad)),
        };
    }
    #[cfg(windows)]
    if let [flaga, pid] = argumenty.as_slice()
        && flaga == jarvo_logika_instalacji::nadzorca::CTRL_BREAK
    {
        return ExitCode::from(jarvo_logika_instalacji::nadzorca::wyslij_ctrl_break(
            &pid.to_string_lossy(),
        ));
    }
    let (korzen, reszta) = zdejmij_korzen(&argumenty);
    if matches!(reszta, [p, ..] if p == "skrypt") {
        if let Some(k) = korzen.filter(|k| !k.is_empty()) {
            let root = match system::abspath(&system::rozwin_dom_os(&k)) {
                Ok(root) => root,
                Err(e) => return awaria(&Awaria::z_bledu(&Blad::bez_sciezki(e))),
            };
            // SAFETY: początek main, przed uruchomieniem wątków lub jakiegokolwiek skryptu.
            unsafe { std::env::set_var("JARVO_ROOT", root) };
        }
        let pomin = argumenty.len() - reszta.len() + 1;
        let argv = argumenty
            .into_iter()
            .skip(pomin)
            .map(OsString::into_string)
            .collect::<Result<Vec<_>, _>>();
        return match argv {
            Ok(argv) => ExitCode::from(jarvo_skrypty::uruchom(&argv) as u8),
            Err(_) => {
                eprintln!("Argument skryptu nie jest poprawnym tekstem Unicode.");
                ExitCode::from(2)
            }
        };
    }
    if !matches!(reszta, [p] if p == "version" || p == "wersja" || p == "--wersja") {
        return pelne();
    }
    let korzen = korzen
        .filter(|k| !k.is_empty())
        .or_else(|| Proces.zmienna("JARVO_ROOT"));
    let korzen = match korzen.map(|k| system::abspath(&system::rozwin_dom_os(&k))).transpose() {
        Ok(k) => k.map(PathBuf::into_os_string),
        Err(e) => return awaria(&Awaria::z_bledu(&Blad::bez_sciezki(e))),
    };
    let env = ZKorzeniem(korzen);
    let u = match uklad(&env) {
        Ok(u) => u,
        Err(
            e @ Blad::Komunikat {
                rodzaj: Rodzaj::Uklad, ..
            },
        ) => {
            eprintln!("BŁĄD: {e}");
            return ExitCode::FAILURE;
        }
        Err(e) => return awaria(&Awaria::z_bledu(&e)),
    };
    let wiersz = (|| -> Result<OsString, Awaria> {
        let app = wersja::katalog_aplikacji(&u.program, &katalog_kodu())?;
        let hermes = wersja::opis_hermesa(&app)?;
        let numer = wersja::wersja_aplikacji(&app)?;
        let mut wiersz = OsString::from(format!("Jarvo {numer} ("));
        wiersz.push(app.as_os_str());
        wiersz.push(format!("); {hermes}"));
        Ok(wiersz)
    })();
    match wiersz {
        Ok(w) => {
            wypisz(&w);
            ExitCode::SUCCESS
        }
        Err(a) => awaria(&a),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    fn argumenty(a: &[&str]) -> Vec<OsString> {
        a.iter().map(OsString::from).collect()
    }

    #[test]
    fn korzen_z_argumentow_jak_w_cli() {
        let a = argumenty(&["--korzen", "/r", "version"]);
        assert_eq!(zdejmij_korzen(&a), (Some(OsString::from("/r")), &a[2..]));
        let a = argumenty(&["--korzen=/r", "--wersja"]);
        assert_eq!(zdejmij_korzen(&a), (Some(OsString::from("/r")), &a[1..]));
        let a = argumenty(&["version", "--korzen", "/r"]);
        assert_eq!(zdejmij_korzen(&a), (None, &a[..]));
        let a = argumenty(&["--korzen"]);
        assert_eq!(zdejmij_korzen(&a), (None, &a[..]));
    }

    #[test]
    fn katalog_kodu_rozpoznaje_lock_bez_start_py() {
        use std::sync::atomic::{AtomicU64, Ordering};

        static KOLEJNY: AtomicU64 = AtomicU64::new(0);

        let k = loop {
            let numer = KOLEJNY.fetch_add(1, Ordering::Relaxed);
            let k = std::env::temp_dir().join(format!("jarvo-kod-{}-{numer}", std::process::id()));
            match std::fs::create_dir(&k) {
                Ok(()) => break k,
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => panic!("nie utworzyłem katalogu próby {}: {e}", k.display()),
            }
        };
        let vendor = k.join("vendor");
        std::fs::create_dir(&vendor).unwrap();
        assert!(!katalog_z_kodem(&k));
        let lock = vendor.join("natywne.lock.json");
        std::fs::write(&lock, "{}").unwrap();
        assert!(katalog_z_kodem(&k));
        std::fs::remove_file(&lock).unwrap();
        std::fs::remove_dir(&vendor).unwrap();
        std::fs::remove_dir(&k).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn korzen_zastepuje_jarvo_root_z_otoczenia() {
        let env = ZKorzeniem(Some(OsString::from("/inny")));
        assert_eq!(env.zmienna("JARVO_ROOT"), Some(OsString::from("/inny")));
        let u = uklad(&env).unwrap();
        assert_eq!(u.program, PathBuf::from("/inny/program"));
    }
}
