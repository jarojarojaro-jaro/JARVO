//! Wspólny styk wywołań procesów spoza programu (zadania 34, 35, 36): wybór programu i budowa argv dla
//! Komputera (`usluga.py`, `jarvo_cua.py`), kompilacji skarbca, usługi wektorów i serwera MLX.
//!
//! Wektory i MLX zawsze zostają modelami w Pythonie; Komputer i kompilacja mają tu jedno miejsce podmiany
//! wykonania na natywne, bez zmian w poleceniach. Wyrocznia: c69cbc2b.

use std::path::{Path, PathBuf};

use serde_json::Value;

use crate::fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use crate::sciezki::Uklad;

/// Rodzaj procesu wywoływanego przez wspólny styk.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rodzaj {
    KomputerUsluga,
    KomputerBramka,
    Kompilacja,
    Wiedza,
    Wektory,
    Mlx,
}

impl Rodzaj {
    /// Wektory i MLX zawsze zostają modelami w Pythonie (decyzja Operatora, punkt 3).
    pub fn zawsze_python(self) -> bool {
        matches!(self, Self::Wektory | Self::Mlx)
    }
}

/// Polecenie procesu: program (`argv[0]`) i argumenty.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Polecenie {
    pub program: String,
    pub argumenty: Vec<String>,
}

impl Polecenie {
    /// Pełne `argv` z programem na początku.
    pub fn argv(&self) -> Vec<String> {
        let mut wynik = Vec::with_capacity(self.argumenty.len() + 1);
        wynik.push(self.program.clone());
        wynik.extend(self.argumenty.iter().cloned());
        wynik
    }
}

/// Wybiera program dla rodzaju. Dziś wszystkie te procesy idą przez podany Python; po przeniesieniu Komputera
/// i kompilacji do Rusta (zadania 34, 35) zmienia się tylko ta funkcja i budowniczowie argumentów w tym module.
pub fn program(rodzaj: Rodzaj, python: &Path) -> PathBuf {
    match rodzaj {
        Rodzaj::KomputerUsluga
        | Rodzaj::KomputerBramka
        | Rodzaj::Kompilacja
        | Rodzaj::Wiedza
        | Rodzaj::Wektory
        | Rodzaj::Mlx => python.to_path_buf(),
    }
}

/// Flagi izolowanego Pythona z UTF-8, wspólne dla skryptów Jarva.
const FLAGI_PYTHONA: [&str; 3] = ["-I", "-X", "utf8"];

fn poczatek_pythona(program: &Path, skrypt: &Path) -> (String, Vec<String>) {
    let mut argumenty = Vec::with_capacity(FLAGI_PYTHONA.len() + 1);
    argumenty.extend(FLAGI_PYTHONA.iter().map(|a| (*a).to_owned()));
    argumenty.push(tekst_sciezki(skrypt));
    (tekst_sciezki(program), argumenty)
}

/// Ścieżka skryptu usługi Komputera: `<app>/komputer/usluga.py`.
pub fn skrypt_uslugi_komputera(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["komputer", "usluga.py"])
}

/// Czy jest wykonanie usługi Komputera (dziś skrypt Pythona; natywne wykonanie podmieni tę funkcję).
pub fn komputer_usluga_dostepna(app: &Path) -> bool {
    skrypt_uslugi_komputera(app).is_file()
}

/// Ścieżka bramki Komputera: `<app>/komputer/jarvo_cua.py`.
pub fn skrypt_bramki_komputera(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["komputer", "jarvo_cua.py"])
}

/// Opcje usługi Komputera (`komputer/usluga.py`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UslugaKomputera<'a> {
    pub korzen: Option<&'a Path>,
    pub zastap: bool,
    pub okno: Option<bool>,
    pub przegladarka: Option<&'a str>,
    pub strona_testowa: Option<&'a str>,
}

/// `python -I -X utf8 <app>/komputer/usluga.py [--korzen R] [--zastap] [--okno|--w-tle] [--przegladarka P]
/// [--strona-testowa S]`.
pub fn komputer_usluga(python: &Path, app: &Path, opcje: &UslugaKomputera<'_>) -> Polecenie {
    let program = program(Rodzaj::KomputerUsluga, python);
    let (program, mut argumenty) = poczatek_pythona(&program, &skrypt_uslugi_komputera(app));
    if let Some(korzen) = opcje.korzen {
        argumenty.push("--korzen".to_owned());
        argumenty.push(tekst_sciezki(korzen));
    }
    if opcje.zastap {
        argumenty.push("--zastap".to_owned());
    }
    if let Some(okno) = opcje.okno {
        argumenty.push(if okno { "--okno" } else { "--w-tle" }.to_owned());
    }
    if let Some(przegladarka) = opcje.przegladarka {
        argumenty.push("--przegladarka".to_owned());
        argumenty.push(przegladarka.to_owned());
    }
    if let Some(strona) = opcje.strona_testowa {
        argumenty.push("--strona-testowa".to_owned());
        argumenty.push(strona.to_owned());
    }
    Polecenie { program, argumenty }
}

/// `python -I -X utf8 <app>/komputer/jarvo_cua.py <argumenty>` (bramka MCP Hermesa).
pub fn komputer_bramka(python: &Path, app: &Path, argumenty_bramki: &[String]) -> Polecenie {
    let program = program(Rodzaj::KomputerBramka, python);
    let (program, mut argumenty) = poczatek_pythona(&program, &skrypt_bramki_komputera(app));
    argumenty.extend(argumenty_bramki.iter().cloned());
    Polecenie { program, argumenty }
}

/// Treść nakładki `jarvo-cua(.cmd)`: wybrane polecenie bramki z przekazaniem argumentów Hermesa.
pub fn komputer_bramka_nakladka(python: &Path, app: &Path, windows: bool) -> String {
    let polecenie = komputer_bramka(python, app, &[]);
    let argv = polecenie.argv();
    let program = &argv[0];
    let reszta = &argv[1..];
    let (skrypt, flagi) = match reszta.split_last() {
        Some((skrypt, flagi)) => (skrypt.as_str(), flagi.join(" ")),
        None => ("", String::new()),
    };
    if windows {
        let wywolanie = if flagi.is_empty() {
            format!("\"{program}\" \"{skrypt}\"")
        } else {
            format!("\"{program}\" {flagi} \"{skrypt}\"")
        };
        format!(
            "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n{wywolanie} %*\r\n"
        )
    } else {
        let wywolanie = if flagi.is_empty() {
            format!("'{program}' '{skrypt}'")
        } else {
            format!("'{program}' {flagi} '{skrypt}'")
        };
        format!(
            "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec {wywolanie} \"$@\"\n"
        )
    }
}

/// Ścieżka skryptu skarbca wiedzy: `<app>/wiedza/<skrypt>`.
pub fn skrypt_wiedzy(app: &Path, skrypt: &str) -> PathBuf {
    zlacz_wiele(app, &["wiedza", skrypt])
}

/// Rodzaj wywołania skryptu wiedzy z modelem: `wiedza.py` to `Wiedza`, pozostałe to `Kompilacja`.
pub fn rodzaj_skryptu(skrypt: &str) -> Rodzaj {
    if skrypt == "wiedza.py" {
        Rodzaj::Wiedza
    } else {
        Rodzaj::Kompilacja
    }
}

/// `python -I -X utf8 <app>/wiedza/<skrypt> --skarbiec K --stan S <argumenty>` (kompilacja, `wiedza.py klucze`).
pub fn wiedza_z_modelem(
    python: &Path,
    app: &Path,
    skrypt: &str,
    skarbiec: &Path,
    stan: &Path,
    argumenty: &[String],
) -> Polecenie {
    let program = program(rodzaj_skryptu(skrypt), python);
    let (program, mut wynik) = poczatek_pythona(&program, &skrypt_wiedzy(app, skrypt));
    wynik.push("--skarbiec".to_owned());
    wynik.push(tekst_sciezki(skarbiec));
    wynik.push("--stan".to_owned());
    wynik.push(tekst_sciezki(stan));
    wynik.extend(argumenty.iter().cloned());
    Polecenie {
        program,
        argumenty: wynik,
    }
}

/// `kompilacja.py --profil jarvo ...` — skrót dla nadzorcy i `jarvo wiedza kompiluj`.
pub fn kompilacja(
    python: &Path,
    app: &Path,
    skarbiec: &Path,
    stan: &Path,
    argumenty: &[String],
) -> Polecenie {
    wiedza_z_modelem(python, app, "kompilacja.py", skarbiec, stan, argumenty)
}

/// Ścieżka skryptu usługi wektorów: `<app>/wiedza/wektory.py`.
pub fn skrypt_wektorow(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["wiedza", "wektory.py"])
}

/// Python usługi wektorów z wpisu `narzedzia.json` (`venv-narzedzia.python`), gdy plik istnieje.
pub fn python_wektorow_z_narzedzi(narz: &Value) -> Option<PathBuf> {
    let python = narz
        .get("venv-narzedzia")
        .and_then(|v| v.get("python"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if python.is_empty() {
        return None;
    }
    let p = PathBuf::from(python);
    p.is_file().then_some(p)
}

/// Python usługi wektorów z `<stan>/narzedzia.json` (`venv-narzedzia.python`), gdy plik istnieje.
pub fn python_wektorow(u: &Uklad) -> Option<PathBuf> {
    python_wektorow_z_narzedzi(&crate::srodowisko::narzedzia(u))
}

/// `python -I -X utf8 <app>/wiedza/wektory.py serwuj --model M --stan S --skarbiec K --watki W`.
pub fn wektory(
    python: &Path,
    app: &Path,
    model: &str,
    stan: &Path,
    skarbiec: &Path,
    watki: &str,
) -> Polecenie {
    let program = program(Rodzaj::Wektory, python);
    let mut argumenty = Vec::with_capacity(FLAGI_PYTHONA.len() + 9);
    argumenty.extend(FLAGI_PYTHONA.iter().map(|a| (*a).to_owned()));
    argumenty.push(tekst_sciezki(&skrypt_wektorow(app)));
    argumenty.push("serwuj".to_owned());
    argumenty.push("--model".to_owned());
    argumenty.push(model.to_owned());
    argumenty.push("--stan".to_owned());
    argumenty.push(tekst_sciezki(stan));
    argumenty.push("--skarbiec".to_owned());
    argumenty.push(tekst_sciezki(skarbiec));
    argumenty.push("--watki".to_owned());
    argumenty.push(watki.to_owned());
    Polecenie {
        program: program.to_string_lossy().into_owned(),
        argumenty,
    }
}

/// Python instalacji dla procesów natywnych: `python313` z narzędzi, a bez niego Python Hermesa albo venvu
/// narzędzi. Nie zwraca bieżącej binarki.
pub fn python_instalacji(u: &Uklad) -> Option<PathBuf> {
    let narz = crate::srodowisko::narzedzia(u);
    if let Some(katalog) = narz
        .get("python313")
        .and_then(|v| v.get("katalog"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let k = PathBuf::from(katalog);
        let p = if crate::sciezki::WINDOWS {
            k.join("python.exe")
        } else {
            k.join("bin").join("python3")
        };
        if p.is_file() {
            return Some(crate::system::pathlib(p.as_os_str()));
        }
    }
    let biez = crate::srodowisko::biezace(u);
    if let Some(hermes) = biez
        .get("hermes")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let p = crate::srodowisko::hermes_python(Path::new(hermes));
        if p.is_file() {
            return Some(p);
        }
    }
    if let Some(python) = narz
        .get("venv-narzedzia")
        .and_then(|v| v.get("python"))
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let p = crate::system::pathlib(Path::new(python).as_os_str());
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Domyślny skrypt serwera MLX: `<app>/jarvo/mlx_serwer.py` z `current.json`, gdy jest, inaczej `mlx_serwer.py`.
pub fn domyslna_sciezka_mlx(u: &Uklad) -> PathBuf {
    let biez = crate::srodowisko::biezace(u);
    if let Some(app) = biez
        .get("app")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
    {
        let p = zlacz_wiele(Path::new(app), &["jarvo", "mlx_serwer.py"]);
        if p.is_file() {
            return p;
        }
    }
    PathBuf::from("mlx_serwer.py")
}

/// Ścieżka skryptu serwera MLX: z `app`, gdy tam jest, inaczej `domyslny`.
pub fn skrypt_serwera_mlx(app: Option<&Path>, domyslny: impl FnOnce() -> PathBuf) -> PathBuf {
    if let Some(app) = app {
        let kand = zlacz_wiele(app, &["jarvo", "mlx_serwer.py"]);
        if kand.is_file() {
            return kand;
        }
    }
    domyslny()
}

/// `python -u <skrypt> <reszta>` — program serwera MLX zawsze Python.
pub fn mlx_serwer_z_argumentami(python_mlx: &str, skrypt: &Path, reszta: &[String]) -> Polecenie {
    let program = program(Rodzaj::Mlx, Path::new(python_mlx));
    let mut argumenty = Vec::with_capacity(reszta.len() + 2);
    argumenty.push("-u".to_owned());
    argumenty.push(skrypt.to_string_lossy().into_owned());
    argumenty.extend(reszta.iter().cloned());
    Polecenie {
        program: program.to_string_lossy().into_owned(),
        argumenty,
    }
}

/// `python -u <app>/jarvo/mlx_serwer.py --model M --host H --port P [parametry]`.
pub fn mlx_serwer(
    python_mlx: &str,
    skrypt: &Path,
    katalog_modelu: &str,
    parametry: Option<&[String]>,
    host: &str,
    port: u16,
) -> Polecenie {
    let mut reszta = vec![
        "--model".to_owned(),
        katalog_modelu.to_owned(),
        "--host".to_owned(),
        host.to_owned(),
        "--port".to_owned(),
        port.to_string(),
    ];
    if let Some(p) = parametry {
        reszta.extend(p.iter().cloned());
    }
    mlx_serwer_z_argumentami(python_mlx, skrypt, &reszta)
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::fs;

    use serde_json::json;

    use crate::testowe::Katalog;

    fn uklad_t(t: &Katalog) -> Uklad {
        let mut env: HashMap<String, OsString> = HashMap::new();
        env.insert(
            "JARVO_ROOT".to_owned(),
            OsString::from(t.sciezka().to_string_lossy().into_owned()),
        );
        crate::sciezki::uklad(&env).unwrap()
    }

    fn napisz(p: &Path, tekst: &str) {
        if let Some(k) = p.parent() {
            fs::create_dir_all(k).unwrap();
        }
        fs::write(p, tekst).unwrap();
    }

    #[test]
    fn program_i_rodzaje_modeli() {
        let py = Path::new("/opt/zażółć gęślą jaźń/python3");
        for rodzaj in [
            Rodzaj::KomputerUsluga,
            Rodzaj::KomputerBramka,
            Rodzaj::Kompilacja,
            Rodzaj::Wiedza,
            Rodzaj::Wektory,
            Rodzaj::Mlx,
        ] {
            assert_eq!(program(rodzaj, py), py.to_path_buf());
        }
        assert!(Rodzaj::Wektory.zawsze_python());
        assert!(Rodzaj::Mlx.zawsze_python());
        assert!(!Rodzaj::Kompilacja.zawsze_python());
        assert!(!Rodzaj::Wiedza.zawsze_python());
        assert!(!Rodzaj::KomputerUsluga.zawsze_python());
        assert!(!Rodzaj::KomputerBramka.zawsze_python());
        assert_eq!(rodzaj_skryptu("kompilacja.py"), Rodzaj::Kompilacja);
        assert_eq!(rodzaj_skryptu("wiedza.py"), Rodzaj::Wiedza);
        assert_eq!(rodzaj_skryptu("inny.py"), Rodzaj::Kompilacja);
    }

    #[test]
    fn komputer_usluga_argv_nadzorcy_i_on() {
        let py = Path::new("/opt/Python 3/bin/python3");
        let app = Path::new("/program/zażółć/app");
        let root = Path::new("/dane/zażółć gęślą jaźń");
        let nadzorca = komputer_usluga(
            py,
            app,
            &UslugaKomputera {
                korzen: Some(root),
                zastap: true,
                ..Default::default()
            },
        );
        let argv = nadzorca.argv();
        assert_eq!(argv[0], tekst_sciezki(py));
        assert_eq!(
            argv[1..].to_vec(),
            vec![
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_uslugi_komputera(app)),
                "--korzen".to_owned(),
                tekst_sciezki(root),
                "--zastap".to_owned(),
            ]
        );
        let on = komputer_usluga(
            py,
            app,
            &UslugaKomputera {
                korzen: Some(root),
                okno: Some(false),
                przegladarka: Some("/opt/Chrome z spację/chrome"),
                strona_testowa: Some("/tmp/zażółć/"),
                ..Default::default()
            },
        );
        let argv = on.argv();
        assert_eq!(
            argv[1..].to_vec(),
            vec![
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_uslugi_komputera(app)),
                "--korzen".to_owned(),
                tekst_sciezki(root),
                "--w-tle".to_owned(),
                "--przegladarka".to_owned(),
                "/opt/Chrome z spację/chrome".to_owned(),
                "--strona-testowa".to_owned(),
                "/tmp/zażółć/".to_owned(),
            ]
        );
        let okno = komputer_usluga(
            py,
            app,
            &UslugaKomputera {
                okno: Some(true),
                ..Default::default()
            },
        );
        let argv = okno.argv();
        assert!(argv.iter().any(|a| a == "--okno"));
        assert!(!argv.iter().any(|a| a == "--w-tle"));
        assert!(!argv.iter().any(|a| a == "--zastap"));
        assert!(!argv.iter().any(|a| a == "--korzen"));
    }

    #[test]
    fn komputer_bramka_i_nakladka() {
        let py = Path::new("/opt/Python 3/bin/python3");
        let app = Path::new("/program/zażółć/app");
        let bramka = komputer_bramka(py, app, &["mcp".to_owned(), "--no-overlay".to_owned()]);
        let argv = bramka.argv();
        assert_eq!(
            argv,
            vec![
                tekst_sciezki(py),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_bramki_komputera(app)),
                "mcp".to_owned(),
                "--no-overlay".to_owned(),
            ]
        );
        let posix = komputer_bramka_nakladka(py, app, false);
        assert_eq!(
            posix,
            format!(
                "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec '{}' -I -X utf8 '{}' \"$@\"\n",
                tekst_sciezki(py),
                tekst_sciezki(&skrypt_bramki_komputera(app))
            )
        );
        let windows = komputer_bramka_nakladka(py, app, true);
        assert_eq!(
            windows,
            format!(
                "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{}\" -I -X utf8 \"{}\" %*\r\n",
                tekst_sciezki(py),
                tekst_sciezki(&skrypt_bramki_komputera(app))
            )
        );
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("app");
        assert!(!komputer_usluga_dostepna(&katalog));
        napisz(&skrypt_uslugi_komputera(&katalog), "");
        assert!(komputer_usluga_dostepna(&katalog));
    }

    #[test]
    fn kompilacja_i_wiedza_z_modelem() {
        let py = Path::new("/opt/Python Hermes/bin/python");
        let app = Path::new("/program/zażółć/app");
        let skarbiec = Path::new("/dane/jarvo/knowledge");
        let stan = Path::new("/dane/jarvo/state");
        let argumenty = vec![
            "--profil".to_owned(),
            "jarvo".to_owned(),
            "--limit".to_owned(),
            "7".to_owned(),
        ];
        let polecenie = kompilacja(py, app, skarbiec, stan, &argumenty);
        assert_eq!(
            polecenie.argv(),
            vec![
                tekst_sciezki(py),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_wiedzy(app, "kompilacja.py")),
                "--skarbiec".to_owned(),
                tekst_sciezki(skarbiec),
                "--stan".to_owned(),
                tekst_sciezki(stan),
                "--profil".to_owned(),
                "jarvo".to_owned(),
                "--limit".to_owned(),
                "7".to_owned(),
            ]
        );
        let klucze = wiedza_z_modelem(
            py,
            app,
            "wiedza.py",
            skarbiec,
            stan,
            &["klucze".to_owned()],
        );
        let argv = klucze.argv();
        assert_eq!(argv[4], tekst_sciezki(&skrypt_wiedzy(app, "wiedza.py")));
        assert_eq!(argv.last().map(String::as_str), Some("klucze"));
    }

    #[test]
    fn wektory_i_mlx_zawsze_python() {
        let app = Path::new("/program/zażółć/app");
        let stan = Path::new("/dane/jarvo/state");
        let skarbiec = Path::new("/dane/jarvo/knowledge");
        let python = Path::new("/venv/zażółć/bin/python");
        let wek = wektory(python, app, "/modele/e5-small", stan, skarbiec, "2");
        assert_eq!(
            wek.argv(),
            vec![
                python.to_string_lossy().into_owned(),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_wektorow(app)),
                "serwuj".to_owned(),
                "--model".to_owned(),
                "/modele/e5-small".to_owned(),
                "--stan".to_owned(),
                tekst_sciezki(stan),
                "--skarbiec".to_owned(),
                tekst_sciezki(skarbiec),
                "--watki".to_owned(),
                "2".to_owned(),
            ]
        );
        let skrypt = Path::new("/program/app/jarvo/mlx_serwer.py");
        let mlx = mlx_serwer(
            "/venv/mlx/zażółć/python",
            skrypt,
            "/modele/mlx",
            Some(&["--kv-bits".to_owned(), "4".to_owned()]),
            "127.0.0.1",
            8091,
        );
        assert_eq!(
            mlx.argv(),
            vec![
                Path::new("/venv/mlx/zażółć/python")
                    .to_string_lossy()
                    .into_owned(),
                "-u".to_owned(),
                skrypt.to_string_lossy().into_owned(),
                "--model".to_owned(),
                "/modele/mlx".to_owned(),
                "--host".to_owned(),
                "127.0.0.1".to_owned(),
                "--port".to_owned(),
                "8091".to_owned(),
                "--kv-bits".to_owned(),
                "4".to_owned(),
            ]
        );
        let bez_parametrow = mlx_serwer("/venv/mlx/python", skrypt, "/modele/mlx", None, "127.0.0.1", 8091);
        assert!(!bez_parametrow.argv().iter().any(|a| a == "--kv-bits"));
        assert_eq!(
            mlx_serwer_z_argumentami("/venv/mlx/python", skrypt, &["--model".to_owned()]).argv(),
            vec![
                Path::new("/venv/mlx/python").to_string_lossy().into_owned(),
                "-u".to_owned(),
                skrypt.to_string_lossy().into_owned(),
                "--model".to_owned(),
            ]
        );
    }

    #[test]
    fn sciezki_mlx_i_python_instalacji() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        assert_eq!(domyslna_sciezka_mlx(&u), PathBuf::from("mlx_serwer.py"));
        let app = t.sciezka().join("app");
        napisz(&app.join("jarvo").join("mlx_serwer.py"), "x");
        napisz(
            &u.program.join("current.json"),
            &json!({"app": app.to_string_lossy().into_owned()}).to_string(),
        );
        assert_eq!(
            domyslna_sciezka_mlx(&u),
            app.join("jarvo").join("mlx_serwer.py")
        );
        assert_eq!(
            skrypt_serwera_mlx(Some(&app), || panic!("skrypt jest w app")),
            app.join("jarvo").join("mlx_serwer.py")
        );
        let inny = t.sciezka().join("inny");
        assert_eq!(
            skrypt_serwera_mlx(Some(&inny), || PathBuf::from("mlx_serwer.py")),
            PathBuf::from("mlx_serwer.py")
        );
        assert_eq!(
            skrypt_serwera_mlx(None, || PathBuf::from("dom")),
            PathBuf::from("dom")
        );

        assert_eq!(python_instalacji(&u), None);
        let venv_py = t.sciezka().join("venv").join("python");
        napisz(&venv_py, "");
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": venv_py.to_string_lossy().into_owned()}}).to_string(),
        );
        assert_eq!(python_instalacji(&u), Some(venv_py.clone()));

        let checkout = u.program.join("hermes").join("abc");
        let hermes_py = crate::srodowisko::hermes_python(&checkout);
        napisz(&hermes_py, "");
        napisz(
            &u.program.join("current.json"),
            &json!({"hermes": checkout.to_string_lossy().into_owned()}).to_string(),
        );
        assert_eq!(python_instalacji(&u), Some(hermes_py));

        let py313 = t.sciezka().join("py313");
        let py313_bin = if crate::sciezki::WINDOWS {
            py313.join("python.exe")
        } else {
            py313.join("bin").join("python3")
        };
        napisz(&py313_bin, "");
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({
                "python313": {"katalog": py313.to_string_lossy().into_owned()},
                "venv-narzedzia": {"python": venv_py.to_string_lossy().into_owned()},
            })
            .to_string(),
        );
        assert_eq!(
            python_instalacji(&u),
            Some(crate::system::pathlib(py313_bin.as_os_str()))
        );
    }

    #[test]
    fn python_wektorow_z_narzedzi() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        assert_eq!(python_wektorow(&u), None);
        let py = t.sciezka().join("venv").join("python");
        napisz(&py, "");
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": py.to_string_lossy().into_owned()}}).to_string(),
        );
        assert_eq!(python_wektorow(&u), Some(py));
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": t.sciezka().join("brak").to_string_lossy().into_owned()}}).to_string(),
        );
        assert_eq!(python_wektorow(&u), None);
    }
}
