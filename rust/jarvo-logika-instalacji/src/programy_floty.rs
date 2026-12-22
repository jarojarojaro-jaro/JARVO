//! Programy floty Jarva w `<program>/bin-floty` (docs/NATYWNIE.md: S01, F12, V01, V05, V11, E05).
//!
//! Skrypty z infra/bin (jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model, jarvo-ekran) uruchamiane są przez wspólne
//! wejście w `<program>/bin-floty`, a build floty wpisuje do poleceń bramy pełną ścieżkę `<program>/bin-floty/jarvo-stt`
//! (HERMES_LOCAL_STT_COMMAND) i `jarvo-tts` (tts.providers.matcha.command; na Windows `.exe`).
//!
//! jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model i jarvo-ekran uruchamiają skrypt `<app>/infra/bin/<nazwa>` aktywnej
//! wersji Jarva (`<program>/current.json`) w tym samym procesie, więc lektor i rozpoznawanie mowy idą za aktualizacją
//! bez nowych programów. python3 (Windows) to Python venvu narzędzi z tymi samymi argumentami; tesseract to program
//! z instalacji pixi (`<stan>/narzedzia.json`, wpis tesseract, pole program). Uruchomione poza procesami Jarva (np.
//! z terminala właściciela pełną ścieżką) biorą brakujące zmienne z `<stan>/srodowisko.json` (modele, PATH narzędzi),
//! nigdy nie nadpisując tych, które już są. W lekkiej instalacji (JARVO_LEKKA=1) program bez swojej części (DODATKI)
//! kończy się kodem 1 z poleceniem `jarvo dodatki <nazwa>`, które ją doinstaluje.
//!
//! Tu jest cała logika bez Pythona: czytanie plików JSON, szukanie `<program>`, skryptu i programu narzędzia, lekka
//! instalacja, uzupełnianie środowiska, sprzątanie obcego Pythona i rozpoznanie programu. Wiązanie `jarvo-py`
//! dokłada tylko to, co zależy od Pythona: `sys.argv`, `sys.path`, `os.environ`, `runpy`, `subprocess` i `signal`.

use std::collections::HashSet;
use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::przenosne::nowe_linie;
use jarvo_fundament::system;

/// Skrypty z infra/bin aktywnej wersji.
pub const SKRYPTY: [&str; 5] = ["jarvo-tts", "jarvo-stt", "jarvo-klucz", "jarvo-model", "jarvo-ekran"];
/// Programy z instalacji wołane z tymi samymi argumentami.
pub const PROGRAMY: [&str; 2] = ["python3", "tesseract"];
/// Tyle katalogów w górę szukamy current.json.
pub const POZIOMY: usize = 5;

/// Wpis lekkiej instalacji: dodatek, co to, wpisy narzedzia.json potrzebne wszystkie i z których wystarczy jeden.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Dodatek {
    pub dodatek: &'static str,
    pub co: &'static str,
    pub wszystkie: &'static [&'static str],
    pub ktorys: &'static [&'static str],
}

/// Lekka instalacja (JARVO_LEKKA=1, docs/INSTALER.md): część, bez której program nie ruszy, i dodatek `jarvo dodatki`,
/// który ją daje.
pub const DODATKI: [(&str, Dodatek); 3] = [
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

/// Punkty wejścia koła (Windows: trampoliny uv `<nazwa>.exe`): program w bin-floty → funkcja w module.
pub const PUNKTY_WEJSCIA: [(&str, &str); 7] = [
    ("jarvo-tts", "jarvo_tts"),
    ("jarvo-stt", "jarvo_stt"),
    ("jarvo-klucz", "jarvo_klucz"),
    ("jarvo-model", "jarvo_model"),
    ("jarvo-ekran", "jarvo_ekran"),
    ("jarvo-python3", "python3"),
    ("jarvo-tesseract", "tesseract"),
];

/// Program w bin-floty → punkt wejścia koła (uv odrzuca nazwę `python3`: „Scripts must not use the reserved name”).
pub const WEJSCIE_PROGRAMU: [(&str, &str); 7] = [
    ("python3", "jarvo-python3"),
    ("tesseract", "jarvo-tesseract"),
    ("jarvo-tts", "jarvo-tts"),
    ("jarvo-stt", "jarvo-stt"),
    ("jarvo-klucz", "jarvo-klucz"),
    ("jarvo-model", "jarvo-model"),
    ("jarvo-ekran", "jarvo-ekran"),
];

/// `os.pathsep`.
const PATHSEP: char = if cfg!(windows) { ';' } else { ':' };
const PATHSEP_BAJT: u8 = if cfg!(windows) { b';' } else { b':' };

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

/// `_czytaj_json`: słownik z pliku JSON (utf-8-sig), `{}` przy braku pliku, błędzie odczytu, złym JSON albo innym
/// typie wartości.
pub fn czytaj_json(p: &Path) -> Map<String, Value> {
    let Ok(dane) = fs::read(p) else {
        return Map::new();
    };
    let tresc = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&dane);
    let Ok(tekst) = std::str::from_utf8(tresc) else {
        return Map::new();
    };
    let tekst = nowe_linie(tekst);
    match serde_json::from_str::<Value>(&tekst) {
        Ok(Value::Object(mapa)) => mapa,
        _ => Map::new(),
    }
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

/// Słownik środowiska jak `env` z Pythona: klucze w kolejności iteracji, `env.get(klucz) or ""` jako napis i
/// `env[klucz] = wartosc`.
pub trait Slownik {
    type Blad;
    /// Klucze w kolejności iteracji `for k in env`.
    fn klucze(&self) -> Result<Vec<String>, Self::Blad>;
    /// `str(env.get(klucz) or "")`.
    fn pobierz(&self, klucz: &str) -> Result<String, Self::Blad>;
    /// `env[klucz] = wartosc`.
    fn ustaw(&mut self, klucz: &str, wartosc: &str) -> Result<(), Self::Blad>;
}

/// Zmienne Jarva z `<stan>/srodowisko.json`, których brak w `env`; katalogi z PATH Jarva, których nie ma w PATH,
/// idą na początek. Mutuje `env` w miejscu.
pub fn uzupelnij_srodowisko<S: Slownik>(program: &Path, env: &mut S) -> Result<(), S::Blad> {
    uzupelnij_srodowisko_dla(program, env, cfg!(windows))
}

/// `uzupelnij_srodowisko` z jawnym rozstrzygnięciem `os.name == "nt"` (testy na każdym systemie).
fn uzupelnij_srodowisko_dla<S: Slownik>(program: &Path, env: &mut S, windows: bool) -> Result<(), S::Blad> {
    let program = normalizuj(program);
    let stan = dolacz(&rodzic(&program), "stan");
    let jarva = czytaj_json(&dolacz(&stan, "srodowisko.json"));
    let obecne_nazwy: HashSet<String> = env
        .klucze()?
        .into_iter()
        .map(|k| if windows { k.to_uppercase() } else { k })
        .collect();
    for (klucz, wartosc) in &jarva {
        let Value::String(wartosc) = wartosc else {
            continue;
        };
        if klucz.to_uppercase() == "PATH" {
            continue;
        }
        let szukany = if windows { klucz.to_uppercase() } else { klucz.clone() };
        if !obecne_nazwy.contains(&szukany) {
            env.ustaw(klucz, wartosc)?;
        }
    }
    let sciezka_jarva = jarva
        .iter()
        .find_map(|(klucz, wartosc)| {
            (klucz.to_uppercase() == "PATH")
                .then_some(wartosc)
                .and_then(Value::as_str)
        })
        .unwrap_or("");
    if !sciezka_jarva.is_empty() {
        let nazwa = env
            .klucze()?
            .into_iter()
            .find(|k| k.to_uppercase() == "PATH")
            .unwrap_or_else(|| "PATH".to_owned());
        let obecny = env.pobierz(&nazwa)?;
        let obecne: Vec<&str> = obecny.split(PATHSEP).filter(|x| !x.is_empty()).collect();
        let klucze: HashSet<OsString> = obecne.iter().map(|x| system::normcase(OsStr::new(x))).collect();
        let brak: Vec<&str> = sciezka_jarva
            .split(PATHSEP)
            .filter(|x| !x.is_empty() && !klucze.contains(&system::normcase(OsStr::new(x))))
            .collect();
        if !brak.is_empty() {
            let mut polaczone: Vec<&str> = brak;
            polaczone.extend(obecne);
            env.ustaw(&nazwa, &polaczone.join(&PATHSEP.to_string()))?;
        }
    }
    Ok(())
}

/// `<app>/infra/bin/<nazwa>` aktywnej wersji Jarva.
pub fn skrypt(nazwa: &str, program: &Path) -> Result<PathBuf, Blad> {
    let program = normalizuj(program);
    let biezacy = dolacz(&program, "current.json");
    let dane = czytaj_json(&biezacy);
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
pub fn dodatek(nazwa: &str) -> Option<&'static Dodatek> {
    DODATKI
        .iter()
        .find(|(program, _)| *program == nazwa)
        .map(|(_, wpis)| wpis)
}

/// Lekka instalacja (JARVO_LEKKA=1 w `<stan>/ustawienia.json`) bez części, której program `nazwa` potrzebuje
/// (DODATKI): komunikat z poleceniem `jarvo dodatki <dodatek>`; inaczej None (pełna instalacja: bez zmian).
pub fn brak_dodatku(nazwa: &str, program: &Path) -> Option<String> {
    let wpis = dodatek(nazwa)?;
    let program = normalizuj(program);
    let stan = dolacz(&rodzic(&program), "stan");
    let ustawienia = czytaj_json(&dolacz(&stan, "ustawienia.json"));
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
    let narz = czytaj_json(&dolacz(&stan, "narzedzia.json"));
    let wszystkie = wpis.wszystkie.iter().all(|k| narz.contains_key(*k));
    let ktorys = wpis.ktorys.is_empty() || wpis.ktorys.iter().any(|k| narz.contains_key(*k));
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
    let narz = czytaj_json(&dolacz(&stan, "narzedzia.json"));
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

/// Przygotowanie programu z instalacji: `<program>` i ścieżka programu narzędzia (try z `uruchom_program` w
/// Pythonie).
pub fn przygotuj_program(nazwa: &str, poczatki: &[OsString], python_domyslny: &str) -> Result<(PathBuf, String), Blad> {
    let program = katalog_programu(poczatki)?;
    let cel = program_narzedzia(nazwa, &program, python_domyslny)?;
    Ok((program, cel))
}

/// Rodzaj programu floty.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RodzajProgramu {
    Skrypt,
    Program,
}

/// Rozpoznanie nazwy programu floty.
pub fn rodzaj_programu(nazwa: &str) -> Option<RodzajProgramu> {
    if SKRYPTY.contains(&nazwa) {
        Some(RodzajProgramu::Skrypt)
    } else if PROGRAMY.contains(&nazwa) {
        Some(RodzajProgramu::Program)
    } else {
        None
    }
}

/// Komunikat o nieznanym programie floty.
pub fn nieznany_program() -> String {
    let nazwy: Vec<&str> = SKRYPTY.iter().chain(PROGRAMY.iter()).copied().collect();
    format!("nieznany program floty (są: {})", nazwy.join(", "))
}

/// `użycie: jarvo_programy_floty.py <programy> [argumenty…]` dla `main` bez argumentów.
pub fn uzycie() -> String {
    let nazwy: Vec<&str> = WEJSCIE_PROGRAMU.iter().map(|(nazwa, _)| *nazwa).collect();
    format!("użycie: jarvo_programy_floty.py <{}> [argumenty…]", nazwy.join("|"))
}

/// Napis wypisywany przez `_blad`: `nazwa: e`.
pub fn blad(nazwa: &str, e: &str) -> String {
    format!("{nazwa}: {e}")
}

/// Obce katalogi z `PYTHONPATH`: `os.path.normcase(os.path.abspath(p))` dla niepustych elementów po `os.pathsep`.
pub fn obce_pythona(pythonpath: &OsStr) -> Result<Vec<OsString>, Blad> {
    let mut obce = Vec::new();
    for czesc in system::bajty(pythonpath).split(|&b| b == PATHSEP_BAJT) {
        if czesc.is_empty() {
            continue;
        }
        let p = system::z_bajtow(czesc.to_vec());
        let pelna = system::abspath(&p).map_err(Blad::bez_sciezki)?;
        let znormalizowana = system::normcase(pelna.as_os_str());
        if !obce.contains(&znormalizowana) {
            obce.push(znormalizowana);
        }
    }
    Ok(obce)
}

/// Czy wpis `sys.path` (albo `.`, gdy pusty) wskazuje obcy katalog z `obce`.
pub fn czy_obca(p: Option<&OsStr>, obce: &[OsString]) -> Result<bool, Blad> {
    let pelna = system::abspath(p.unwrap_or(OsStr::new("."))).map_err(Blad::bez_sciezki)?;
    let znormalizowana = system::normcase(pelna.as_os_str());
    Ok(obce.iter().any(|o| o == &znormalizowana))
}

#[cfg(test)]
mod testy {
    use std::convert::Infallible;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[derive(Debug, Default)]
    struct Pary(Vec<(String, String)>);

    impl Pary {
        fn nowe(pary: &[(&str, &str)]) -> Self {
            Pary(pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect())
        }

        fn wartosc(&self, klucz: &str) -> Option<&str> {
            self.0.iter().find(|(k, _)| k == klucz).map(|(_, v)| v.as_str())
        }
    }

    impl Slownik for Pary {
        type Blad = Infallible;

        fn klucze(&self) -> Result<Vec<String>, Infallible> {
            Ok(self.0.iter().map(|(k, _)| k.clone()).collect())
        }

        fn pobierz(&self, klucz: &str) -> Result<String, Infallible> {
            Ok(self.wartosc(klucz).unwrap_or("").to_owned())
        }

        fn ustaw(&mut self, klucz: &str, wartosc: &str) -> Result<(), Infallible> {
            if let Some((_, v)) = self.0.iter_mut().find(|(k, _)| k == klucz) {
                *v = wartosc.to_owned();
            } else {
                self.0.push((klucz.to_owned(), wartosc.to_owned()));
            }
            Ok(())
        }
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
    fn czytaj_json_odporne_na_bledy_i_bom() {
        let t = Katalog::nowy();
        let k = t.sciezka();
        assert!(czytaj_json(&k.join("nie-ma.json")).is_empty());
        zapisz(&k.join("ok.json"), b"{\"a\": 1, \"b\": \"x\"}");
        let d = czytaj_json(&k.join("ok.json"));
        assert_eq!(d.get("a"), Some(&serde_json::json!(1)));
        assert_eq!(d.get("b").and_then(Value::as_str), Some("x"));
        zapisz(&k.join("bom.json"), b"\xef\xbb\xbf{\"a\": true}");
        assert_eq!(
            czytaj_json(&k.join("bom.json")).get("a"),
            Some(&serde_json::json!(true))
        );
        zapisz(&k.join("zly.json"), b"{x");
        assert!(czytaj_json(&k.join("zly.json")).is_empty());
        zapisz(&k.join("lista.json"), b"[1, 2]");
        assert!(czytaj_json(&k.join("lista.json")).is_empty());
        zapisz(&k.join("utf8.json"), b"{\"a\": \"\xff\"}");
        assert!(czytaj_json(&k.join("utf8.json")).is_empty());
        fs::create_dir_all(k.join("katalog.json")).unwrap();
        assert!(czytaj_json(&k.join("katalog.json")).is_empty());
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
        let mut env = Pary::nowe(&[("STARA", "z otoczenia"), ("PATH", &obecny_path)]);
        uzupelnij_srodowisko(&program, &mut env).unwrap();
        assert_eq!(env.wartosc("STARA"), Some("z otoczenia"));
        assert_eq!(env.wartosc("JARVO_TTS_MODEL_DIR"), Some("/m/paradee"));
        assert_eq!(env.wartosc("LICZBA"), None);
        let oczekiwany_path = format!("/jarva/bin{PATHSEP}/wspolne{PATHSEP}/usr/bin");
        assert_eq!(env.wartosc("PATH"), Some(oczekiwany_path.as_str()));
        // brak PATH w env: wstawiamy cały PATH Jarva
        let mut bez_path = Pary::nowe(&[]);
        uzupelnij_srodowisko(&program, &mut bez_path).unwrap();
        let oczekiwany_jarva = format!("/jarva/bin{PATHSEP}/wspolne");
        assert_eq!(bez_path.wartosc("PATH"), Some(oczekiwany_jarva.as_str()));
        // zły JSON albo inny typ: bez zmian
        zapisz(&stan.join("srodowisko.json"), b"[]");
        let mut bez_zmian = Pary::nowe(&[("STARA", "x")]);
        uzupelnij_srodowisko(&program, &mut bez_zmian).unwrap();
        assert_eq!(bez_zmian.wartosc("STARA"), Some("x"));
        assert_eq!(bez_zmian.wartosc("PATH"), None);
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
        let mut env = Pary::nowe(&[("stara", "z otoczenia"), ("path", &stary_path)]);
        uzupelnij_srodowisko_dla(&program, &mut env, true).unwrap();
        assert_eq!(env.wartosc("stara"), Some("z otoczenia"));
        assert_eq!(env.wartosc("STARA"), None);
        let oczekiwany = format!("/jarva/bin{PATHSEP}/wspolne");
        assert_eq!(env.wartosc("path"), Some(oczekiwany.as_str()));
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
        assert_eq!(brak_dodatku("jarvo-klucz", &program), None);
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
        let (znaleziony, cel) = przygotuj_program("python3", &poczatki, "/fallback").unwrap();
        assert_eq!(znaleziony, program);
        assert_eq!(cel, python.display().to_string());
        zapisz(&stan.join("ustawienia.json"), b"{\"JARVO_LEKKA\": \"1\"}");
        let blad = przygotuj_skrypt("jarvo-tts", &poczatki).unwrap_err();
        assert_eq!(
            blad.to_string(),
            "lektor: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki lektor"
        );
        // python3 z istniejącym wpisem venv-narzedzia działa; tesseract bez wpisu dostaje dodatek ocr
        let (_, cel) = przygotuj_program("python3", &poczatki, "/fallback").unwrap();
        assert_eq!(cel, python.display().to_string());
        let blad = przygotuj_program("tesseract", &poczatki, "/fallback").unwrap_err();
        assert_eq!(
            blad.to_string(),
            "Tesseract: brak w tej lekkiej instalacji Jarva; doinstaluj: jarvo dodatki ocr"
        );
    }

    #[test]
    fn rodzaj_programu_nieznany_i_uzycie() {
        for nazwa in SKRYPTY {
            assert_eq!(rodzaj_programu(nazwa), Some(RodzajProgramu::Skrypt));
        }
        for nazwa in PROGRAMY {
            assert_eq!(rodzaj_programu(nazwa), Some(RodzajProgramu::Program));
        }
        assert_eq!(rodzaj_programu("nieznany"), None);
        assert_eq!(
            nieznany_program(),
            "nieznany program floty (są: jarvo-tts, jarvo-stt, jarvo-klucz, jarvo-model, jarvo-ekran, python3, tesseract)"
        );
        assert_eq!(
            uzycie(),
            "użycie: jarvo_programy_floty.py <python3|tesseract|jarvo-tts|jarvo-stt|jarvo-klucz|jarvo-model|jarvo-ekran> \
             [argumenty…]"
        );
        assert_eq!(blad("jarvo-tts", "błąd"), "jarvo-tts: błąd");
        assert_eq!(PUNKTY_WEJSCIA.len(), 7);
        assert_eq!(WEJSCIE_PROGRAMU.len(), 7);
        assert_eq!(WEJSCIE_PROGRAMU[0], ("python3", "jarvo-python3"));
        assert_eq!(PUNKTY_WEJSCIA[0], ("jarvo-tts", "jarvo_tts"));
        let stt = dodatek("jarvo-stt").unwrap();
        assert_eq!(
            (stt.dodatek, stt.co, stt.wszystkie, stt.ktorys),
            ("narzedzia", "rozpoznawanie mowy", &["venv-narzedzia"][..], &[][..])
        );
        assert!(dodatek("jarvo-klucz").is_none());
    }

    #[test]
    fn obce_pythona_i_czy_obca() {
        let t = Katalog::nowy();
        let a = t.sciezka().join("hermes").join("site-packages");
        let b = t.sciezka().join("hermes");
        let pythonpath = format!(
            "{}{PATHSEP}{}{PATHSEP}{}{PATHSEP}",
            a.display(),
            b.display(),
            a.display()
        );
        let obce = obce_pythona(OsStr::new(&pythonpath)).unwrap();
        assert_eq!(obce.len(), 2);
        assert_eq!(obce[0], system::normcase(a.as_os_str()));
        assert_eq!(obce[1], system::normcase(b.as_os_str()));
        assert!(czy_obca(Some(a.as_os_str()), &obce).unwrap());
        assert!(czy_obca(Some(b.as_os_str()), &obce).unwrap());
        assert!(!czy_obca(Some(t.sciezka().as_os_str()), &obce).unwrap());
        assert!(obce_pythona(OsStr::new("")).unwrap().is_empty());
        let cwd = system::abspath(OsStr::new(".")).unwrap();
        let obce_cwd = vec![system::normcase(cwd.as_os_str())];
        assert!(czy_obca(None, &obce_cwd).unwrap());
    }
}
