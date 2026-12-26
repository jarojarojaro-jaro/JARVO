//! Programy floty Jarva w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V01, V05, V11, E05).
//!
//! Skrypty z infra/bin (jarvo-tts, jarvo-stt) uruchamiane są przez wspólne
//! wejście w `<program>/bin-floty`, a build floty wpisuje do poleceń bramy pełną ścieżkę `<program>/bin-floty/jarvo-stt`
//! (HERMES_LOCAL_STT_COMMAND) i `jarvo-tts` (tts.providers.matcha.command; na Windows `.exe`).
//!
//! jarvo-tts i jarvo-stt uruchamiają skrypt `<app>/infra/bin/<nazwa>` aktywnej wersji Jarva
//! (`<program>/current.json`), jarvo-model i jarvo-ekran wykonuje sam program Jarva, więc lektor i rozpoznawanie mowy idą za aktualizacją
//! bez nowych programów. python3 (Windows) to Python venvu narzędzi z tymi samymi argumentami; tesseract to program
//! z instalacji pixi (`<stan>/narzedzia.json`, wpis tesseract, pole program). Uruchomione poza procesami Jarva (np.
//! z terminala właściciela pełną ścieżką) biorą brakujące zmienne z `<stan>/srodowisko.json` (modele, PATH narzędzi),
//! nigdy nie nadpisując tych, które już są. W lekkiej instalacji (JARVO_LEKKA=1) program bez swojej części (DODATKI)
//! kończy się kodem 1 z poleceniem `jarvo dodatki <nazwa>`, które ją doinstaluje.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona, wczytaj_json};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;

/// Programy z modelami w Pythonie: skrypt `<app>/infra/bin/<nazwa>` aktywnej wersji.
pub const SKRYPTY: [&str; 2] = ["jarvo-tts", "jarvo-stt"];
/// Programy wykonywane w całości przez Jarva.
pub const NATYWNE: [&str; 2] = ["jarvo-model", "jarvo-ekran"];
pub const NA_ZYWO: [&str; 5] = ["python3", "jarvo-tts", "jarvo-stt", "jarvo-model", "jarvo-ekran"];
pub const WSZYSTKIE: [&str; 6] = [
    "python3",
    "jarvo-tts",
    "jarvo-stt",
    "jarvo-model",
    "jarvo-ekran",
    "tesseract",
];
/// Programy z instalacji wołane z tymi samymi argumentami.
pub const PROGRAMY: [&str; 2] = ["python3", "tesseract"];
/// Tyle katalogów w górę szukamy current.json.
pub const POZIOMY: usize = 5;

/// Wpis lekkiej instalacji: dodatek, co to, wpisy narzedzia.json potrzebne wszystkie i z których wystarczy jeden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Dodatek {
    pub dodatek: &'static str,
    pub co: &'static str,
    pub wszystkie: &'static [&'static str],
    pub ktorys: &'static [&'static str],
}

/// Lekka instalacja (JARVO_LEKKA=1, docs/INSTALER.md): część, bez której program nie ruszy, i dodatek `jarvo dodatki`,
/// który ją daje.
pub(crate) const DODATKI: [(&str, Dodatek); 3] = [
    (
        "jarvo-stt",
        Dodatek {
            dodatek: "narzedzia",
            co: "rozpoznawanie mowy",
            wszystkie: &["venv-narzedzia"],
            ktorys: &[],
        },
    ),
    (
        "jarvo-tts",
        Dodatek {
            dodatek: "lektor",
            co: "lektor",
            wszystkie: &["venv-narzedzia"],
            ktorys: &["model-matcha-pl", "model-paradee"],
        },
    ),
    (
        "tesseract",
        Dodatek {
            dodatek: "ocr",
            co: "Tesseract",
            wszystkie: &["tesseract"],
            ktorys: &[],
        },
    ),
];

/// `os.pathsep`.
const PATHSEP: char = if cfg!(windows) { ';' } else { ':' };

/// Rodzic jak `Path.parent`: `.` dla samej nazwy, korzeń dla korzenia.
fn rodzic(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => p.to_path_buf(),
    }
}

/// `str(Path(p))` z `pathlib`.
fn normalizuj(p: &Path) -> PathBuf {
    system::pathlib(p.as_os_str())
}

/// `Path(a) / element` z `pathlib`: bez `.` i pustych elementów.
fn dolacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

/// `<program>` instalacji: pierwszy katalog nad programem (kolejne `poczatki`, wiązanie dokłada `sys.argv[0]` i
/// `__file__`) z current.json. Bez resolve(): krótka nazwa 8.3 `<program>` zostaje (c1).
pub fn katalog_programu(poczatki: &[OsString]) -> Result<PathBuf, Blad> {
    for start in poczatki {
        if start.is_empty() {
            continue;
        }
        let pelna = system::abspath(start).map_err(Blad::bez_sciezki)?;
        let mut p = rodzic(&normalizuj(&pelna));
        for _ in 0..POZIOMY {
            if dolacz(&p, "current.json").is_file() {
                return Ok(p);
            }
            let wyzej = rodzic(&p);
            if wyzej == p {
                break;
            }
            p = wyzej;
        }
    }
    Err(Blad::komunikat(
        Rodzaj::Programy,
        "nie znalazłem <program>/current.json nad tym programem: Jarvo nie jest zainstalowane w tym miejscu \
         (uruchom instalację jeszcze raz)",
    ))
}

fn miejsce(env: &[(OsString, OsString)], klucz: &str, windows: bool) -> Option<usize> {
    env.iter().position(|(k, _)| {
        let k = k.to_string_lossy();
        if windows {
            k.to_uppercase() == klucz.to_uppercase()
        } else {
            k == klucz
        }
    })
}

fn ustaw(env: &mut Vec<(OsString, OsString)>, klucz: &str, wartosc: &str, windows: bool) {
    match miejsce(env, klucz, windows) {
        Some(i) => env[i].1 = OsString::from(wartosc),
        None => env.push((OsString::from(klucz), OsString::from(wartosc))),
    }
}

/// Zmienne Jarva z `<stan>/srodowisko.json`, których brak w `env`; katalogi z PATH Jarva, których nie ma w PATH,
/// idą na początek. Mutuje `env` w miejscu.
pub fn uzupelnij_srodowisko(program: &Path, env: &mut Vec<(OsString, OsString)>) {
    uzupelnij_srodowisko_dla(program, env, cfg!(windows))
}

/// `uzupelnij_srodowisko` z jawnym rozstrzygnięciem `os.name == "nt"` (testy na każdym systemie).
fn uzupelnij_srodowisko_dla(program: &Path, env: &mut Vec<(OsString, OsString)>, windows: bool) {
    let program = normalizuj(program);
    let stan = dolacz(&rodzic(&program), "stan");
    let jarva = wczytaj_json(&dolacz(&stan, "srodowisko.json"));
    let jarva = jarva.as_object().into_iter().flatten();
    let obecne_nazwy: HashSet<String> = env
        .iter()
        .map(|(k, _)| k.to_string_lossy())
        .map(|k| if windows { k.to_uppercase() } else { k.into_owned() })
        .collect();
    for (klucz, wartosc) in jarva.clone() {
        let Value::String(wartosc) = wartosc else {
            continue;
        };
        if klucz.to_uppercase() == "PATH" {
            continue;
        }
        let szukany = if windows { klucz.to_uppercase() } else { klucz.clone() };
        if !obecne_nazwy.contains(&szukany) {
            ustaw(env, klucz, wartosc, windows);
        }
    }
    let sciezka_jarva = jarva
        .into_iter()
        .find_map(|(klucz, wartosc)| {
            (klucz.to_uppercase() == "PATH")
                .then_some(wartosc)
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    if !sciezka_jarva.is_empty() {
        let nazwa = env
            .iter()
            .map(|(k, _)| k.to_string_lossy())
            .find(|k| k.to_uppercase() == "PATH")
            .map_or_else(|| "PATH".to_owned(), |k| k.into_owned());
        let obecny = miejsce(env, &nazwa, windows)
            .map(|i| env[i].1.to_string_lossy().into_owned())
            .unwrap_or_default();
        let obecne: Vec<&str> = obecny.split(PATHSEP).filter(|x| !x.is_empty()).collect();
        let klucze: HashSet<OsString> = obecne.iter().map(|x| system::normcase(OsStr::new(x))).collect();
        let brak: Vec<&str> = sciezka_jarva
            .split(PATHSEP)
            .filter(|x| !x.is_empty() && !klucze.contains(&system::normcase(OsStr::new(x))))
            .collect();
        if !brak.is_empty() {
            let mut polaczone: Vec<&str> = brak;
            polaczone.extend(obecne);
            ustaw(env, &nazwa, &polaczone.join(&PATHSEP.to_string()), windows);
        }
    }
}

/// `<app>/infra/bin/<nazwa>` aktywnej wersji Jarva.
pub(crate) fn skrypt(nazwa: &str, program: &Path) -> Result<PathBuf, Blad> {
    let program = normalizuj(program);
    let biezacy = dolacz(&program, "current.json");
    let dane = wczytaj_json(&biezacy);
    let app = match dane.get("app") {
        Some(wartosc) if prawdziwa(wartosc) => match wartosc {
            Value::String(app) => app.clone(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                        typ_pythona(inne)
                    ),
                ));
            }
        },
        _ => {
            return Err(Blad::komunikat(
                Rodzaj::Programy,
                format!("{} nie wskazuje kodu Jarva (pole app)", biezacy.display()),
            ));
        }
    };
    let app = normalizuj(Path::new(&app));
    let p = dolacz(&dolacz(&dolacz(&app, "infra"), "bin"), nazwa);
    if !p.is_file() {
        return Err(Blad::komunikat(
            Rodzaj::Programy,
            format!("brak {} w kodzie Jarva", p.display()),
        ));
    }
    Ok(p)
}

/// Wpis lekkiej instalacji dla programu `nazwa`.
pub(crate) fn dodatek(nazwa: &str) -> Option<&'static Dodatek> {
    DODATKI
        .iter()
        .find(|(program, _)| *program == nazwa)
        .map(|(_, wpis)| wpis)
}

/// Lekka instalacja (JARVO_LEKKA=1 w `<stan>/ustawienia.json`) bez części, której program `nazwa` potrzebuje
/// (DODATKI): komunikat z poleceniem `jarvo dodatki <dodatek>`; inaczej None (pełna instalacja: bez zmian).
pub(crate) fn brak_dodatku(nazwa: &str, program: &Path) -> Option<String> {
    let wpis = dodatek(nazwa)?;
    let program = normalizuj(program);
    let stan = dolacz(&rodzic(&program), "stan");
    let ustawienia = wczytaj_json(&dolacz(&stan, "ustawienia.json"));
    let lekka = ustawienia
        .get("JARVO_LEKKA")
        .map(|wartosc| {
            if prawdziwa(wartosc) {
                tekst_pythona(wartosc)
            } else {
                String::new()
            }
        })
        .unwrap_or_default();
    if system::py_strip(&lekka) != "1" {
        return None;
    }
    let narz = wczytaj_json(&dolacz(&stan, "narzedzia.json"));
    let wszystkie = wpis.wszystkie.iter().all(|k| narz.get(*k).is_some());
    let ktorys = wpis.ktorys.is_empty() || wpis.ktorys.iter().any(|k| narz.get(*k).is_some());
    if wszystkie && ktorys {
        return None;
    }
    Some(format!(
        "{}: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki {}",
        wpis.co, wpis.dodatek
    ))
}

/// Program z instalacji: python3 = Python venvu narzędzi (venv-narzedzia), tesseract = wpis tesseract
/// (`<stan>/narzedzia.json`, pole program). `python_domyslny` to `sys.executable` dla python3.
pub fn program_narzedzia(nazwa: &str, program: &Path, python_domyslny: &str) -> Result<String, Blad> {
    let program = normalizuj(program);
    let stan = dolacz(&rodzic(&program), "stan");
    let narz = wczytaj_json(&dolacz(&stan, "narzedzia.json"));
    let klucz = if nazwa == "python3" { "venv-narzedzia" } else { nazwa };
    let pole = if nazwa == "python3" { "python" } else { "program" };
    let mut sciezka = match narz.get(klucz) {
        Some(Value::Object(mapa)) if !mapa.is_empty() => mapa.get(pole).cloned(),
        _ => None,
    };
    if nazwa == "python3" && !sciezka.as_ref().is_some_and(prawdziwa) {
        sciezka = if python_domyslny.is_empty() {
            None
        } else {
            Some(Value::String(python_domyslny.to_owned()))
        };
    }
    let sciezka = match sciezka.as_ref().filter(|wartosc| prawdziwa(wartosc)) {
        None => return Err(blad_programu_narzedzia(nazwa, &program, &stan)),
        Some(Value::String(sciezka)) => sciezka.clone(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                    typ_pythona(inne)
                ),
            ));
        }
    };
    if !normalizuj(Path::new(&sciezka)).is_file() {
        return Err(blad_programu_narzedzia(nazwa, &program, &stan));
    }
    Ok(sciezka)
}

fn blad_programu_narzedzia(nazwa: &str, program: &Path, stan: &Path) -> Blad {
    let tekst = brak_dodatku(nazwa, program).unwrap_or_else(|| {
        format!(
            "{nazwa}: nie ma go w tej instalacji ({})",
            dolacz(stan, "narzedzia.json").display()
        )
    });
    Blad::komunikat(Rodzaj::Programy, tekst)
}

/// Przygotowanie skryptu floty: `<program>`, skrypt aktywnej wersji i sprawdzenie lekkiej instalacji (try z
/// `uruchom_skrypt` w Pythonie).
pub fn przygotuj_skrypt(nazwa: &str, poczatki: &[OsString]) -> Result<(PathBuf, PathBuf), Blad> {
    let program = katalog_programu(poczatki)?;
    let p = skrypt(nazwa, &program)?;
    if let Some(blad) = brak_dodatku(nazwa, &program) {
        return Err(Blad::komunikat(Rodzaj::Programy, blad));
    }
    Ok((program, p))
}

/// Rodzaj programu floty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RodzajProgramu {
    Skrypt,
    Natywny,
    Program,
}

/// Rozpoznanie nazwy programu floty.
pub fn rodzaj_programu(nazwa: &str) -> Option<RodzajProgramu> {
    if SKRYPTY.contains(&nazwa) {
        Some(RodzajProgramu::Skrypt)
    } else if NATYWNE.contains(&nazwa) {
        Some(RodzajProgramu::Natywny)
    } else if PROGRAMY.contains(&nazwa) {
        Some(RodzajProgramu::Program)
    } else {
        None
    }
}

/// `<nazwa>` pliku programu na tym systemie.
pub fn nazwa_pliku(nazwa: &str) -> String {
    format!("{nazwa}{}", if cfg!(windows) { ".exe" } else { "" })
}

/// Komunikat o nieznanym programie floty.
pub fn nieznany_program() -> String {
    let nazwy: Vec<&str> = SKRYPTY
        .iter()
        .chain(NATYWNE.iter())
        .chain(PROGRAMY.iter())
        .copied()
        .collect();
    format!("nieznany program floty (są: {})", nazwy.join(", "))
}

#[cfg(unix)]
fn jest_program(p: &Path) -> Result<bool, Blad> {
    use std::os::unix::fs::PermissionsExt;
    if !p.is_file() {
        return Ok(false);
    }
    Ok(std::fs::metadata(p)
        .map_err(|e| Blad::systemu(e, p))?
        .permissions()
        .mode()
        & 0o100
        != 0)
}

#[cfg(not(unix))]
fn jest_program(p: &Path) -> Result<bool, Blad> {
    Ok(p.is_file())
}

/// Który program floty jest w bin-floty i da się go uruchomić (doctor), w kolejności `WSZYSTKIE`.
pub fn sprawdz(u: &Uklad) -> Result<Vec<(String, bool)>, Blad> {
    let bin_dir = system::pathlib(u.bin_floty().as_os_str());
    WSZYSTKIE
        .iter()
        .map(|&nazwa| Ok((nazwa.to_owned(), jest_program(&bin_dir.join(nazwa_pliku(nazwa)))?)))
        .collect()
}

#[cfg(test)]
mod testy {
    use std::fs;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn pary(pary: &[(&str, &str)]) -> Vec<(OsString, OsString)> {
        pary.iter().map(|(k, v)| (k.into(), v.into())).collect()
    }

    fn wartosc<'a>(env: &'a [(OsString, OsString)], klucz: &str) -> Option<&'a str> {
        env.iter().find(|(k, _)| k == klucz).and_then(|(_, v)| v.to_str())
    }

    fn zapisz(p: &Path, tresc: &[u8]) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    fn program_z_skryptem(t: &Katalog, skrypt: &str) -> (PathBuf, PathBuf) {
        let program = t.sciezka().join("program");
        let app = program.join("app").join("abc");
        let p = app.join("infra").join("bin").join(skrypt);
        zapisz(&p, b"");
        zapisz(
            &program.join("current.json"),
            serde_json::to_string(&serde_json::json!({"app": app.display().to_string()}))
                .unwrap()
                .as_bytes(),
        );
        (program, p)
    }

    #[test]
    fn katalog_programu_w_gore_po_current_json() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("Jarvo").join("program");
        zapisz(&program.join("current.json"), b"{}");
        let gleboko = program
            .join("venvs")
            .join("narzedzia-x")
            .join("Scripts")
            .join("jarvo-tts");
        assert_eq!(
            katalog_programu(&[gleboko.into_os_string()]).unwrap(),
            system::pathlib(program.as_os_str())
        );
        let obcy = t.sciezka().join("gdzies").join("jarvo-stt");
        let poczatki = [
            OsString::new(),
            obcy.into_os_string(),
            program.join("app").join("abc").join("x").into_os_string(),
        ];
        assert_eq!(katalog_programu(&poczatki).unwrap(), program);
        let blad = katalog_programu(&[t.sciezka().join("brak").into_os_string()]).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "nie znalazłem <program>/current.json nad tym programem: Jarvo nie jest zainstalowane w tym miejscu \
             (uruchom instalację jeszcze raz)"
        );
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Programy,
                ..
            }
        ));
        // szóste piętro w górę nie jest już sprawdzane
        let szesc = program.join("a").join("b").join("c").join("d").join("e").join("plik");
        assert!(katalog_programu(&[szesc.into_os_string()]).is_err());
    }

    #[test]
    fn uzupelnij_srodowisko_dodaje_brakujace_i_path() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let stan = t.sciezka().join("stan");
        let srodowisko = serde_json::json!({
            "JARVO_TTS_MODEL_DIR": "/m/paradee",
            "STARA": "z pliku",
            "PATH": format!("/jarva/bin{PATHSEP}/wspolne"),
            "LICZBA": 1
        });
        zapisz(
            &stan.join("srodowisko.json"),
            serde_json::to_string(&srodowisko).unwrap().as_bytes(),
        );
        let obecny_path = format!("/wspolne{PATHSEP}/usr/bin");
        let mut env = pary(&[("STARA", "z otoczenia"), ("PATH", &obecny_path)]);
        uzupelnij_srodowisko(&program, &mut env);
        assert_eq!(wartosc(&env, "STARA"), Some("z otoczenia"));
        assert_eq!(wartosc(&env, "JARVO_TTS_MODEL_DIR"), Some("/m/paradee"));
        assert_eq!(wartosc(&env, "LICZBA"), None);
        let oczekiwany_path = format!("/jarva/bin{PATHSEP}/wspolne{PATHSEP}/usr/bin");
        assert_eq!(wartosc(&env, "PATH"), Some(oczekiwany_path.as_str()));
        // brak PATH w env: wstawiamy cały PATH Jarva
        let mut bez_path = pary(&[]);
        uzupelnij_srodowisko(&program, &mut bez_path);
        let oczekiwany_jarva = format!("/jarva/bin{PATHSEP}/wspolne");
        assert_eq!(wartosc(&bez_path, "PATH"), Some(oczekiwany_jarva.as_str()));
        // zły JSON albo inny typ: bez zmian
        zapisz(&stan.join("srodowisko.json"), b"[]");
        let mut bez_zmian = pary(&[("STARA", "x")]);
        uzupelnij_srodowisko(&program, &mut bez_zmian);
        assert_eq!(wartosc(&bez_zmian, "STARA"), Some("x"));
        assert_eq!(wartosc(&bez_zmian, "PATH"), None);
    }

    #[test]
    fn uzupelnij_srodowisko_windows_bez_wielkosci_liter() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let stan = t.sciezka().join("stan");
        let srodowisko = serde_json::json!({
            "STARA": "z pliku",
            "Path": format!("/jarva/bin{PATHSEP}/wspolne")
        });
        zapisz(
            &stan.join("srodowisko.json"),
            serde_json::to_string(&srodowisko).unwrap().as_bytes(),
        );
        let stary_path = "/wspolne".to_owned();
        let mut env = pary(&[("stara", "z otoczenia"), ("path", &stary_path)]);
        uzupelnij_srodowisko_dla(&program, &mut env, true);
        assert_eq!(wartosc(&env, "stara"), Some("z otoczenia"));
        assert_eq!(wartosc(&env, "STARA"), None);
        let oczekiwany = format!("/jarva/bin{PATHSEP}/wspolne");
        assert_eq!(wartosc(&env, "path"), Some(oczekiwany.as_str()));
    }

    #[test]
    fn skrypt_i_bledy_current_json() {
        let t = Katalog::nowy();
        let (program, p) = program_z_skryptem(&t, "jarvo-tts");
        assert_eq!(skrypt("jarvo-tts", &program).unwrap(), system::pathlib(p.as_os_str()));
        let blad = skrypt("jarvo-tts", &t.sciezka().join("bez")).unwrap_err();
        assert_eq!(
            blad.to_string(),
            format!(
                "{} nie wskazuje kodu Jarva (pole app)",
                system::pathlib(t.sciezka().join("bez").join("current.json").as_os_str()).display()
            )
        );
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Programy,
                ..
            }
        ));
        let program2 = t.sciezka().join("program2");
        zapisz(&program2.join("current.json"), b"{}");
        assert!(skrypt("jarvo-tts", &program2).is_err());
        zapisz(&program2.join("current.json"), b"{\"app\": 5}");
        let blad = skrypt("jarvo-tts", &program2).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "argument should be a str or an os.PathLike object where __fspath__ returns a str, not 'int'"
        );
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));
        zapisz(&program2.join("current.json"), b"{\"app\": \"\"}");
        assert!(skrypt("jarvo-tts", &program2).is_err());
        let app = t.sciezka().join("app-bez-skryptu");
        zapisz(
            &program2.join("current.json"),
            serde_json::to_string(&serde_json::json!({"app": app.display().to_string()}))
                .unwrap()
                .as_bytes(),
        );
        let blad = skrypt("jarvo-tts", &program2).unwrap_err();
        assert_eq!(
            blad.to_string(),
            format!(
                "brak {} w kodzie Jarva",
                system::pathlib(app.join("infra").join("bin").join("jarvo-tts").as_os_str()).display()
            )
        );
    }

    #[test]
    fn brak_dodatku_w_lekkiej_instalacji() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let stan = t.sciezka().join("stan");
        fs::create_dir_all(&program).unwrap();
        fs::create_dir_all(&stan).unwrap();
        assert_eq!(brak_dodatku("jarvo-stt", &program), None);
        zapisz(&stan.join("ustawienia.json"), b"{\"JARVO_LEKKA\": \"1\"}");
        assert_eq!(
            brak_dodatku("jarvo-stt", &program).as_deref(),
            Some("rozpoznawanie mowy: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki narzedzia")
        );
        assert_eq!(
            brak_dodatku("jarvo-tts", &program).as_deref(),
            Some("lektor: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki lektor")
        );
        assert_eq!(brak_dodatku("jarvo-model", &program), None);
        let blad = program_narzedzia("tesseract", &program, "").unwrap_err();
        assert_eq!(
            blad.to_string(),
            "Tesseract: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki ocr"
        );
        zapisz(
            &stan.join("narzedzia.json"),
            b"{\"python313\": {}, \"venv-narzedzia\": {}, \"model-paradee\": {}}",
        );
        assert_eq!(brak_dodatku("jarvo-stt", &program), None);
        assert_eq!(brak_dodatku("jarvo-tts", &program), None);
        // liczba 1 i odstępy wokół napisu też znaczą „lekka”; true i 0 nie
        zapisz(&stan.join("narzedzia.json"), b"{\"python313\": {}}");
        for (wartosc, lekka) in [("\"1\"", true), ("\" 1 \"", true), ("\"0\"", false), ("true", false)] {
            let json = format!("{{\"JARVO_LEKKA\": {wartosc}}}");
            zapisz(&stan.join("ustawienia.json"), json.as_bytes());
            assert_eq!(brak_dodatku("jarvo-stt", &program).is_some(), lekka, "{wartosc}");
        }
        zapisz(&stan.join("ustawienia.json"), b"{\"JARVO_LEKKA\": 1}");
        assert!(brak_dodatku("jarvo-stt", &program).is_some());
        zapisz(&stan.join("ustawienia.json"), b"{\"JARVO_LEKKA\": true}");
        assert_eq!(brak_dodatku("jarvo-stt", &program), None);
    }

    #[test]
    fn program_narzedzia_python3_i_tesseract() {
        let t = Katalog::nowy();
        let program = t.sciezka().join("program");
        let stan = t.sciezka().join("stan");
        let python = t.sciezka().join("venv").join("python");
        let tess = t.sciezka().join("tess").join("tesseract");
        zapisz(&python, b"");
        zapisz(&tess, b"");
        let narzedzia = serde_json::json!({
            "venv-narzedzia": {"python": python.display().to_string()},
            "tesseract": {"program": tess.display().to_string()}
        });
        zapisz(
            &stan.join("narzedzia.json"),
            serde_json::to_string(&narzedzia).unwrap().as_bytes(),
        );
        assert_eq!(
            program_narzedzia("python3", &program, "/fallback").unwrap(),
            python.display().to_string()
        );
        assert_eq!(
            program_narzedzia("tesseract", &program, "").unwrap(),
            tess.display().to_string()
        );
        // brak pliku programu: komunikat z narzedzia.json
        let brakujacy = t.sciezka().join("brak.exe");
        let narzedzia = serde_json::json!({
            "venv-narzedzia": {"python": ""},
            "tesseract": {"program": brakujacy.display().to_string()}
        });
        zapisz(
            &stan.join("narzedzia.json"),
            serde_json::to_string(&narzedzia).unwrap().as_bytes(),
        );
        let blad = program_narzedzia("tesseract", &program, "").unwrap_err();
        assert_eq!(
            blad.to_string(),
            format!(
                "tesseract: nie ma go w tej instalacji ({})",
                system::pathlib(stan.join("narzedzia.json").as_os_str()).display()
            )
        );
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Programy,
                ..
            }
        ));
        // python3 bez wpisu w venv-narzedzia bierze sys.executable
        assert_eq!(
            program_narzedzia("python3", &program, &python.display().to_string()).unwrap(),
            python.display().to_string()
        );
        assert!(program_narzedzia("python3", &program, "").is_err());
        assert!(program_narzedzia("python3", &program, &brakujacy.display().to_string()).is_err());
        // wpis nie-dict: jak brak wpisu
        zapisz(&stan.join("narzedzia.json"), b"{\"venv-narzedzia\": 5}");
        assert_eq!(
            program_narzedzia("python3", &program, &python.display().to_string()).unwrap(),
            python.display().to_string()
        );
    }

    #[test]
    fn przygotuj_skrypt_i_program() {
        let t = Katalog::nowy();
        let (program, p) = program_z_skryptem(&t, "jarvo-tts");
        let start = program.join("bin-floty").join("jarvo-tts").into_os_string();
        let poczatki = [start];
        let (znaleziony, skrypt_path) = przygotuj_skrypt("jarvo-tts", &poczatki).unwrap();
        assert_eq!(znaleziony, program);
        assert_eq!(skrypt_path, system::pathlib(p.as_os_str()));
        let python = t.sciezka().join("python");
        zapisz(&python, b"");
        let stan = t.sciezka().join("stan");
        zapisz(
            &stan.join("narzedzia.json"),
            serde_json::to_string(&serde_json::json!({
                "venv-narzedzia": {"python": python.display().to_string()}
            }))
            .unwrap()
            .as_bytes(),
        );
        let (znaleziony, cel) = (
            program.clone(),
            program_narzedzia("python3", &program, "/fallback").unwrap(),
        );
        assert_eq!(znaleziony, program);
        assert_eq!(cel, python.display().to_string());
        zapisz(&stan.join("ustawienia.json"), b"{\"JARVO_LEKKA\": \"1\"}");
        let blad = przygotuj_skrypt("jarvo-tts", &poczatki).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "lektor: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki lektor"
        );
        // python3 z istniejącym wpisem venv-narzedzia działa; tesseract bez wpisu dostaje dodatek ocr
        let (_, cel) = (
            program.clone(),
            program_narzedzia("python3", &program, "/fallback").unwrap(),
        );
        assert_eq!(cel, python.display().to_string());
        let blad = program_narzedzia("tesseract", &program, "/fallback").unwrap_err();
        assert_eq!(
            blad.to_string(),
            "Tesseract: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki ocr"
        );
    }
}
