//! Wspólny styk wywołań procesów spoza programu (zadania 34, 35, 36): wybór programu i budowa argv dla
//! Komputera (`usluga.py`, `jarvo_cua.py`), kompilacji skarbca, usługi wektorów i serwera MLX.
//!
//! Wektory i MLX zawsze zostają modelami w Pythonie; Komputer i kompilacja mają tu jedno miejsce podmiany
//! wykonania na natywne, bez zmian w poleceniach. Wyrocznia: c69cbc2b.

use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_fundament::sciezki::Uklad;

/// Flagi izolowanego Pythona z UTF-8, wspólne dla skryptów Jarva.
const FLAGI_PYTHONA: [&str; 3] = ["-I", "-X", "utf8"];

fn poczatek_pythona(program: &Path, skrypt: &Path) -> Vec<String> {
    let mut argv = Vec::with_capacity(FLAGI_PYTHONA.len() + 2);
    argv.push(tekst_sciezki(program));
    argv.extend(FLAGI_PYTHONA.iter().map(|a| (*a).to_owned()));
    argv.push(tekst_sciezki(skrypt));
    argv
}

/// Ścieżka skryptu usługi Komputera: `<app>/komputer/usluga.py`.
fn skrypt_uslugi_komputera(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["komputer", "usluga.py"])
}

/// Czy jest wykonanie usługi Komputera (dziś skrypt Pythona; natywne wykonanie podmieni tę funkcję).
pub fn komputer_usluga_dostepna(app: &Path) -> bool {
    skrypt_uslugi_komputera(app).is_file()
}

/// Ścieżka bramki Komputera: `<app>/komputer/jarvo_cua.py`.
fn skrypt_bramki_komputera(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["komputer", "jarvo_cua.py"])
}

/// Czy jest bramka Komputera (`<app>/komputer/jarvo_cua.py`).
pub fn komputer_bramka_dostepna(app: &Path) -> bool {
    skrypt_bramki_komputera(app).is_file()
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
pub fn komputer_usluga(python: &Path, app: &Path, opcje: &UslugaKomputera<'_>) -> Vec<String> {
    let mut argv = poczatek_pythona(python, &skrypt_uslugi_komputera(app));
    if let Some(korzen) = opcje.korzen {
        argv.push("--korzen".to_owned());
        argv.push(tekst_sciezki(korzen));
    }
    if opcje.zastap {
        argv.push("--zastap".to_owned());
    }
    if let Some(okno) = opcje.okno {
        argv.push(if okno { "--okno" } else { "--w-tle" }.to_owned());
    }
    if let Some(przegladarka) = opcje.przegladarka {
        argv.push("--przegladarka".to_owned());
        argv.push(przegladarka.to_owned());
    }
    if let Some(strona) = opcje.strona_testowa {
        argv.push("--strona-testowa".to_owned());
        argv.push(strona.to_owned());
    }
    argv
}

/// Treść nakładki `jarvo-cua(.cmd)`: wybrane polecenie bramki z przekazaniem argumentów Hermesa.
pub fn komputer_bramka_nakladka(python: &Path, app: &Path, windows: bool) -> String {
    let program = tekst_sciezki(python);
    let bramka = tekst_sciezki(&skrypt_bramki_komputera(app));
    if windows {
        format!(
            "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{program}\" -I -X utf8 \"{bramka}\" %*\r\n"
        )
    } else {
        format!(
            "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec '{program}' -I -X utf8 '{bramka}' \"$@\"\n"
        )
    }
}

/// Ścieżka skryptu skarbca wiedzy: `<app>/wiedza/<skrypt>`.
fn skrypt_wiedzy(app: &Path, skrypt: &str) -> PathBuf {
    zlacz_wiele(app, &["wiedza", skrypt])
}

/// `python -I -X utf8 <app>/wiedza/<skrypt> --skarbiec K --stan S <argumenty>` (kompilacja, `wiedza.py klucze`).
pub fn wiedza_z_modelem(
    python: &Path,
    app: &Path,
    skrypt: &str,
    skarbiec: &Path,
    stan: &Path,
    argumenty: &[String],
) -> Vec<String> {
    let mut argv = poczatek_pythona(python, &skrypt_wiedzy(app, skrypt));
    argv.push("--skarbiec".to_owned());
    argv.push(tekst_sciezki(skarbiec));
    argv.push("--stan".to_owned());
    argv.push(tekst_sciezki(stan));
    argv.extend(argumenty.iter().cloned());
    argv
}

/// `kompilacja.py --profil jarvo ...` — skrót dla nadzorcy i `jarvo wiedza kompiluj`.
pub fn kompilacja(python: &Path, app: &Path, skarbiec: &Path, stan: &Path, argumenty: &[String]) -> Vec<String> {
    wiedza_z_modelem(python, app, "kompilacja.py", skarbiec, stan, argumenty)
}

/// Ścieżka skryptu usługi wektorów: `<app>/wiedza/wektory.py`.
fn skrypt_wektorow(app: &Path) -> PathBuf {
    zlacz_wiele(app, &["wiedza", "wektory.py"])
}

/// Python usługi wektorów z wpisu `narzedzia.json` (`venv-narzedzia.python`), gdy plik istnieje.
fn python_wektorow_z_narzedzi(narz: &Value) -> Option<PathBuf> {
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

/// `python -I -X utf8 <app>/wiedza/wektory.py serwuj --model M --stan S --skarbiec K --watki W`.
pub fn wektory(python: &Path, app: &Path, model: &str, stan: &Path, skarbiec: &Path, watki: &str) -> Vec<String> {
    let mut argv = Vec::with_capacity(FLAGI_PYTHONA.len() + 10);
    argv.push(python.to_string_lossy().into_owned());
    argv.extend(FLAGI_PYTHONA.iter().map(|a| (*a).to_owned()));
    argv.push(tekst_sciezki(&skrypt_wektorow(app)));
    argv.push("serwuj".to_owned());
    argv.push("--model".to_owned());
    argv.push(model.to_owned());
    argv.push("--stan".to_owned());
    argv.push(tekst_sciezki(stan));
    argv.push("--skarbiec".to_owned());
    argv.push(tekst_sciezki(skarbiec));
    argv.push("--watki".to_owned());
    argv.push(watki.to_owned());
    argv
}

/// Wybór Pythona venvu narzędzi, skryptu i modelu z `narzedzia.json` oraz gotowe argv usługi wektorów.
pub fn wektory_usluga(u: &Uklad, app: &Path, model_klucz: &str, watki: &str) -> Option<Vec<String>> {
    if !skrypt_wektorow(app).is_file() {
        return None;
    }
    let narz = crate::srodowisko::narzedzia(u);
    let python = python_wektorow_z_narzedzi(&narz)?;
    let model = narz
        .get(format!("model-{model_klucz}"))
        .and_then(|v| v.get("katalog"))
        .and_then(Value::as_str)
        .unwrap_or("");
    if model.is_empty() || !Path::new(model).is_dir() {
        return None;
    }
    let stan = u.jarvo_dane().join("state");
    let skarbiec = u.jarvo_dane().join("knowledge");
    Some(wektory(&python, app, model, &stan, &skarbiec, watki))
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
        let p = if jarvo_fundament::sciezki::WINDOWS {
            k.join("python.exe")
        } else {
            k.join("bin").join("python3")
        };
        if p.is_file() {
            return Some(jarvo_fundament::system::pathlib(p.as_os_str()));
        }
    }
    let biez = crate::srodowisko::biezace(u);
    if let Some(hermes) = biez.get("hermes").and_then(Value::as_str).filter(|s| !s.is_empty()) {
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
        let p = jarvo_fundament::system::pathlib(Path::new(python).as_os_str());
        if p.is_file() {
            return Some(p);
        }
    }
    None
}

/// Domyślny skrypt serwera MLX: `<app>/jarvo/mlx_serwer.py` z `current.json`, gdy jest, inaczej `mlx_serwer.py`.
pub fn domyslna_sciezka_mlx(u: &Uklad) -> PathBuf {
    let biez = crate::srodowisko::biezace(u);
    if let Some(app) = biez.get("app").and_then(Value::as_str).filter(|s| !s.is_empty()) {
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
pub fn mlx_serwer_z_argumentami(python_mlx: &str, skrypt: &Path, reszta: &[String]) -> Vec<String> {
    let mut argv = Vec::with_capacity(reszta.len() + 3);
    argv.push(python_mlx.to_owned());
    argv.push("-u".to_owned());
    argv.push(tekst_sciezki(skrypt));
    argv.extend(reszta.iter().cloned());
    argv
}

/// `python -u <app>/jarvo/mlx_serwer.py --model M --host H --port P [parametry]`.
pub fn mlx_serwer(
    python_mlx: &str,
    skrypt: &Path,
    katalog_modelu: &str,
    parametry: Option<&[String]>,
    host: &str,
    port: u16,
) -> Vec<String> {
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

    use jarvo_fundament::testowe::Katalog;

    fn uklad_t(t: &Katalog) -> Uklad {
        let mut env: HashMap<String, OsString> = HashMap::new();
        env.insert(
            "JARVO_ROOT".to_owned(),
            OsString::from(t.sciezka().to_string_lossy().into_owned()),
        );
        jarvo_fundament::sciezki::uklad(&env).unwrap()
    }

    fn napisz(p: &Path, tekst: &str) {
        if let Some(k) = p.parent() {
            fs::create_dir_all(k).unwrap();
        }
        fs::write(p, tekst).unwrap();
    }

    fn sciezka(czesci: &[&str]) -> PathBuf {
        let mut p = PathBuf::new();
        for czesc in czesci {
            p.push(*czesc);
        }
        p
    }

    #[test]
    fn komputer_usluga_argv_nadzorcy_i_on() {
        let py = sciezka(&["opt", "Python 3", "bin", "python3"]);
        let app = sciezka(&["program", "zażółć", "app"]);
        let root = sciezka(&["dane", "zażółć gęślą jaźń"]);
        let nadzorca = komputer_usluga(
            &py,
            &app,
            &UslugaKomputera {
                korzen: Some(&root),
                zastap: true,
                ..Default::default()
            },
        );
        assert_eq!(
            nadzorca,
            vec![
                tekst_sciezki(&py),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_uslugi_komputera(&app)),
                "--korzen".to_owned(),
                tekst_sciezki(&root),
                "--zastap".to_owned(),
            ]
        );
        let chrome = tekst_sciezki(&sciezka(&["opt", "Chrome z spację", "chrome"]));
        let strona = tekst_sciezki(&sciezka(&["tmp", "zażółć"]));
        let on = komputer_usluga(
            &py,
            &app,
            &UslugaKomputera {
                korzen: Some(&root),
                okno: Some(false),
                przegladarka: Some(&chrome),
                strona_testowa: Some(&strona),
                ..Default::default()
            },
        );
        assert_eq!(
            on[1..].to_vec(),
            vec![
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_uslugi_komputera(&app)),
                "--korzen".to_owned(),
                tekst_sciezki(&root),
                "--w-tle".to_owned(),
                "--przegladarka".to_owned(),
                chrome,
                "--strona-testowa".to_owned(),
                strona,
            ]
        );
        let okno = komputer_usluga(
            &py,
            &app,
            &UslugaKomputera {
                okno: Some(true),
                ..Default::default()
            },
        );
        assert!(okno.iter().any(|a| a == "--okno"));
        assert!(!okno.iter().any(|a| a == "--w-tle"));
        assert!(!okno.iter().any(|a| a == "--zastap"));
        assert!(!okno.iter().any(|a| a == "--korzen"));
    }

    #[test]
    fn komputer_bramka_nakladka_i_dostepnosc() {
        let py = sciezka(&["opt", "Python 3", "bin", "python3"]);
        let app = sciezka(&["program", "zażółć", "app"]);
        let bramka = tekst_sciezki(&skrypt_bramki_komputera(&app));
        let posix = komputer_bramka_nakladka(&py, &app, false);
        assert_eq!(
            posix,
            format!(
                "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec '{}' -I -X utf8 '{}' \"$@\"\n",
                tekst_sciezki(&py),
                bramka
            )
        );
        let windows = komputer_bramka_nakladka(&py, &app, true);
        assert_eq!(
            windows,
            format!(
                "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{}\" -I -X utf8 \"{}\" %*\r\n",
                tekst_sciezki(&py),
                bramka
            )
        );
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("app");
        assert!(!komputer_usluga_dostepna(&katalog));
        assert!(!komputer_bramka_dostepna(&katalog));
        napisz(&skrypt_uslugi_komputera(&katalog), "");
        napisz(&skrypt_bramki_komputera(&katalog), "");
        assert!(komputer_usluga_dostepna(&katalog));
        assert!(komputer_bramka_dostepna(&katalog));
    }

    #[test]
    fn kompilacja_i_wiedza_z_modelem() {
        let py = sciezka(&["opt", "Python Hermes", "bin", "python"]);
        let app = sciezka(&["program", "zażółć", "app"]);
        let skarbiec = sciezka(&["dane", "jarvo", "knowledge"]);
        let stan = sciezka(&["dane", "jarvo", "state"]);
        let argumenty = vec![
            "--profil".to_owned(),
            "jarvo".to_owned(),
            "--limit".to_owned(),
            "7".to_owned(),
        ];
        let polecenie = kompilacja(&py, &app, &skarbiec, &stan, &argumenty);
        assert_eq!(
            polecenie,
            vec![
                tekst_sciezki(&py),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_wiedzy(&app, "kompilacja.py")),
                "--skarbiec".to_owned(),
                tekst_sciezki(&skarbiec),
                "--stan".to_owned(),
                tekst_sciezki(&stan),
                "--profil".to_owned(),
                "jarvo".to_owned(),
                "--limit".to_owned(),
                "7".to_owned(),
            ]
        );
        let klucze = wiedza_z_modelem(&py, &app, "wiedza.py", &skarbiec, &stan, &["klucze".to_owned()]);
        assert_eq!(klucze[4], tekst_sciezki(&skrypt_wiedzy(&app, "wiedza.py")));
        assert_eq!(klucze.last().map(String::as_str), Some("klucze"));
    }

    #[test]
    fn wektory_i_mlx() {
        let app = sciezka(&["program", "zażółć", "app"]);
        let stan = sciezka(&["dane", "jarvo", "state"]);
        let skarbiec = sciezka(&["dane", "jarvo", "knowledge"]);
        let python = sciezka(&["venv", "zażółć", "python"]);
        let wek = wektory(&python, &app, "modele", &stan, &skarbiec, "2");
        assert_eq!(
            wek,
            vec![
                python.to_string_lossy().into_owned(),
                "-I".to_owned(),
                "-X".to_owned(),
                "utf8".to_owned(),
                tekst_sciezki(&skrypt_wektorow(&app)),
                "serwuj".to_owned(),
                "--model".to_owned(),
                "modele".to_owned(),
                "--stan".to_owned(),
                tekst_sciezki(&stan),
                "--skarbiec".to_owned(),
                tekst_sciezki(&skarbiec),
                "--watki".to_owned(),
                "2".to_owned(),
            ]
        );
        let skrypt = sciezka(&["program", "app", "jarvo", "mlx_serwer.py"]);
        let python_mlx = tekst_sciezki(&sciezka(&["venv", "mlx", "zażółć", "python"]));
        let mlx = mlx_serwer(
            &python_mlx,
            &skrypt,
            "modele",
            Some(&["--kv-bits".to_owned(), "4".to_owned()]),
            "127.0.0.1",
            8091,
        );
        assert_eq!(
            mlx,
            vec![
                python_mlx.clone(),
                "-u".to_owned(),
                tekst_sciezki(&skrypt),
                "--model".to_owned(),
                "modele".to_owned(),
                "--host".to_owned(),
                "127.0.0.1".to_owned(),
                "--port".to_owned(),
                "8091".to_owned(),
                "--kv-bits".to_owned(),
                "4".to_owned(),
            ]
        );
        let bez_parametrow = mlx_serwer(&python_mlx, &skrypt, "modele", None, "127.0.0.1", 8091);
        assert!(!bez_parametrow.iter().any(|a| a == "--kv-bits"));
        assert_eq!(
            mlx_serwer_z_argumentami(&python_mlx, &skrypt, &["--model".to_owned()]),
            vec![
                python_mlx,
                "-u".to_owned(),
                tekst_sciezki(&skrypt),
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
        assert_eq!(domyslna_sciezka_mlx(&u), app.join("jarvo").join("mlx_serwer.py"));
        assert_eq!(
            skrypt_serwera_mlx(Some(&app), || panic!("skrypt jest w app")),
            app.join("jarvo").join("mlx_serwer.py")
        );
        let inny = t.sciezka().join("inny");
        assert_eq!(
            skrypt_serwera_mlx(Some(&inny), || PathBuf::from("mlx_serwer.py")),
            PathBuf::from("mlx_serwer.py")
        );
        assert_eq!(skrypt_serwera_mlx(None, || PathBuf::from("dom")), PathBuf::from("dom"));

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
        let py313_bin = if jarvo_fundament::sciezki::WINDOWS {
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
            Some(jarvo_fundament::system::pathlib(py313_bin.as_os_str()))
        );
    }

    #[test]
    fn wektory_usluga_wybor_pythona_i_modelu() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let app = t.sciezka().join("app");
        napisz(&app.join("wiedza").join("wektory.py"), "#\n");
        assert_eq!(wektory_usluga(&u, &app, "e5-small", "2"), None);
        let py = t.sciezka().join("venv").join("python");
        napisz(&py, "");
        let model = t.sciezka().join("models").join("e5-small");
        fs::create_dir_all(&model).unwrap();
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({
                "venv-narzedzia": {"python": py.to_string_lossy().into_owned()},
                "model-e5-small": {"katalog": model.to_string_lossy().into_owned()},
            })
            .to_string(),
        );
        let argv = wektory_usluga(&u, &app, "e5-small", "2").unwrap();
        assert_eq!(argv[0], py.to_string_lossy().into_owned());
        assert!(argv.contains(&tekst_sciezki(&skrypt_wektorow(&app))));
        assert_eq!(argv.last().map(String::as_str), Some("2"));
        fs::remove_dir_all(&model).unwrap();
        assert_eq!(wektory_usluga(&u, &app, "e5-small", "2"), None);
    }
}
