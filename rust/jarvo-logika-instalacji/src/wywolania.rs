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

/// Program Komputera: `<app>/jarvo/jarvo-komputer(.exe)`.
pub fn program_komputera(app: &Path) -> PathBuf {
    app.join("jarvo").join(if cfg!(windows) {
        "jarvo-komputer.exe"
    } else {
        "jarvo-komputer"
    })
}

/// Czy jest wykonanie usługi Komputera (natywny program `jarvo-komputer`).
pub fn komputer_usluga_dostepna(app: &Path) -> bool {
    program_komputera(app).is_file()
}

/// Czy jest bramka Komputera (ten sam natywny program `jarvo-komputer`).
pub fn komputer_bramka_dostepna(app: &Path) -> bool {
    komputer_usluga_dostepna(app)
}

/// Opcje usługi Komputera (`jarvo-komputer usluga`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UslugaKomputera<'a> {
    pub korzen: Option<&'a Path>,
    pub zastap: bool,
    pub okno: Option<bool>,
    pub przegladarka: Option<&'a str>,
    pub strona_testowa: Option<&'a str>,
}

/// `<app>/jarvo/jarvo-komputer usluga [--korzen R] [--zastap] [--okno|--w-tle] [--przegladarka P]
/// [--strona-testowa S]`.
pub fn komputer_usluga(app: &Path, opcje: &UslugaKomputera<'_>) -> Vec<String> {
    let mut argv = vec![tekst_sciezki(&program_komputera(app)), "usluga".to_owned()];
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

fn cytat_sh(tekst: &str) -> String {
    if !tekst.is_empty() && tekst.chars().all(|c| c.is_ascii_alphanumeric() || "_-./+".contains(c)) {
        return tekst.to_owned();
    }
    format!("'{}'", tekst.replace('\'', "'\\''"))
}

/// Treść nakładki `jarvo-cua(.cmd)`: natywna bramka `jarvo-komputer bramka` z przekazaniem argumentów Hermesa.
pub fn komputer_bramka_nakladka(app: &Path, windows: bool) -> String {
    let bramka = tekst_sciezki(&program_komputera(app));
    if windows {
        format!(
            "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{bramka}\" bramka %*\r\n"
        )
    } else {
        format!(
            "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec {} bramka \"$@\"\n",
            cytat_sh(&bramka)
        )
    }
}

/// Zadanie skarbca z modelem Hermesa (`kompilacja` albo `wiedza`): `python -I -X utf8 <app>/wiedza/model.py <zadanie>
/// --skarbiec K --stan S <argumenty>`.
pub fn wiedza_z_modelem(
    python: &Path,
    app: &Path,
    zadanie: &str,
    skarbiec: &Path,
    stan: &Path,
    argumenty: &[String],
) -> Vec<String> {
    let mut argv = poczatek_pythona(python, &zlacz_wiele(app, &["wiedza", "model.py"]));
    argv.push(zadanie.to_owned());
    argv.push("--skarbiec".to_owned());
    argv.push(tekst_sciezki(skarbiec));
    argv.push("--stan".to_owned());
    argv.push(tekst_sciezki(stan));
    argv.extend(argumenty.iter().cloned());
    argv
}

/// Kompilacja skarbca dla nadzorcy i `jarvo wiedza kompiluj`.
pub fn kompilacja(python: &Path, app: &Path, skarbiec: &Path, stan: &Path, argumenty: &[String]) -> Vec<String> {
    wiedza_z_modelem(python, app, "kompilacja", skarbiec, stan, argumenty)
}

/// Narzędzie z manifestu z ONNX Runtime arm64, instalowane tylko na Windows arm64: `jarvo` jest tam programem arm64,
/// a venv narzędzi ma bibliotekę x64.
const ONNX_WINDOWS_ARM64: &str = "onnxruntime-windows-arm64";

/// Biblioteka ONNX Runtime z pakietu `onnxruntime` w środowisku Pythona narzędzi.
fn biblioteka_onnx(python: &Path) -> Option<PathBuf> {
    let venv = python.parent()?.parent()?;
    let pakiety = if jarvo_fundament::sciezki::WINDOWS {
        venv.join("Lib")
    } else {
        std::fs::read_dir(venv.join("lib"))
            .ok()?
            .flatten()
            .find(|w| w.file_name().to_string_lossy().starts_with("python3"))?
            .path()
    };
    let katalog = zlacz_wiele(&pakiety, &["site-packages", "onnxruntime", "capi"]);
    std::fs::read_dir(katalog)
        .ok()?
        .flatten()
        .find(|w| {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            nazwa == "onnxruntime.dll"
                || nazwa.starts_with("libonnxruntime.so")
                || (nazwa.starts_with("libonnxruntime.") && nazwa.ends_with(".dylib"))
        })
        .map(|w| w.path())
}

/// Polecenie usługi wektorów: program tej wersji, model i biblioteka z `narzedzia.json` (z venvu narzędzi, a na
/// Windows arm64 z osobnego narzędzia).
pub fn wektory_usluga(u: &Uklad, app: &Path, model_klucz: &str, watki: &str) -> Option<Vec<String>> {
    let narz = crate::srodowisko::narzedzia(u);
    let pole = |wpis: &str, pole: &str| {
        let wartosc = narz.get(wpis)?.get(pole)?.as_str()?;
        (!wartosc.is_empty()).then(|| PathBuf::from(wartosc))
    };
    let biblioteka = match pole(ONNX_WINDOWS_ARM64, "katalog") {
        Some(katalog) => zlacz_wiele(&katalog, &["capi", "onnxruntime.dll"]),
        None => biblioteka_onnx(&pole("venv-narzedzia", "python")?)?,
    };
    let model = pole(&format!("model-{model_klucz}"), "katalog").filter(|m| m.is_dir())?;
    let program = app.join("bin").join(if jarvo_fundament::sciezki::WINDOWS {
        "jarvo.exe"
    } else {
        "jarvo"
    });
    let dane = u.jarvo_dane();
    let mut argv: Vec<String> = ["skrypt", "wektory", "serwuj"].map(str::to_owned).into();
    argv.insert(0, tekst_sciezki(&program));
    for (opcja, wartosc) in [
        ("--model", tekst_sciezki(&model)),
        ("--biblioteka", tekst_sciezki(&biblioteka)),
        ("--stan", tekst_sciezki(&dane.join("state"))),
        ("--skarbiec", tekst_sciezki(&dane.join("knowledge"))),
        ("--watki", watki.to_owned()),
    ] {
        argv.extend([opcja.to_owned(), wartosc]);
    }
    Some(argv)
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
        let app = sciezka(&["program", "zażółć", "app"]);
        let root = sciezka(&["dane", "zażółć gęślą jaźń"]);
        let program = tekst_sciezki(&program_komputera(&app));
        let nadzorca = komputer_usluga(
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
                program.clone(),
                "usluga".to_owned(),
                "--korzen".to_owned(),
                tekst_sciezki(&root),
                "--zastap".to_owned(),
            ]
        );
        let chrome = tekst_sciezki(&sciezka(&["opt", "Chrome z spację", "chrome"]));
        let strona = tekst_sciezki(&sciezka(&["tmp", "zażółć"]));
        let on = komputer_usluga(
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
                "usluga".to_owned(),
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
        let app = sciezka(&["program", "zażółć", "app"]);
        let bramka = tekst_sciezki(&program_komputera(&app));
        let posix = komputer_bramka_nakladka(&app, false);
        assert_eq!(
            posix,
            format!(
                "#!/bin/sh\n# Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD); tworzy ją `jarvo komputer on`.\nexec {} bramka \"$@\"\n",
                cytat_sh(&bramka)
            )
        );
        let windows = komputer_bramka_nakladka(&app, true);
        assert_eq!(
            windows,
            format!(
                "@echo off\r\nrem Bramka Komputera Jarva dla Hermesa (HERMES_CUA_DRIVER_CMD), zapis: jarvo komputer on\r\n\"{}\" bramka %*\r\n",
                bramka
            )
        );
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("app");
        assert!(!komputer_usluga_dostepna(&katalog));
        assert!(!komputer_bramka_dostepna(&katalog));
        napisz(&program_komputera(&katalog), "");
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
                tekst_sciezki(&zlacz_wiele(&app, &["wiedza", "model.py"])),
                "kompilacja".to_owned(),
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
        let klucze = wiedza_z_modelem(&py, &app, "wiedza", &skarbiec, &stan, &["klucze".to_owned()]);
        assert_eq!(klucze[5], "wiedza");
        assert_eq!(klucze.last().map(String::as_str), Some("klucze"));
    }

    #[test]
    fn serwer_mlx() {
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
    fn usluga_wektorow_z_biblioteka_i_modelem() {
        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let app = t.sciezka().join("app");
        assert_eq!(wektory_usluga(&u, &app, "e5-small", "2"), None);
        let venv = t.sciezka().join("venv");
        let model = t.sciezka().join("models").join("e5-small");
        fs::create_dir_all(&model).unwrap();
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({
                "venv-narzedzia": {"python": venv.join("bin").join("python")},
                "model-e5-small": {"katalog": model},
            })
            .to_string(),
        );
        assert_eq!(wektory_usluga(&u, &app, "e5-small", "2"), None);
        let (lib, plik) = if jarvo_fundament::sciezki::WINDOWS {
            (venv.join("Lib"), "onnxruntime.dll")
        } else {
            (venv.join("lib").join("python3.12"), "libonnxruntime.so.1.29.0")
        };
        let capi = lib.join("site-packages").join("onnxruntime").join("capi");
        napisz(&capi.join("libonnxruntime_providers_shared.so"), "");
        napisz(&capi.join(plik), "");
        let argv = wektory_usluga(&u, &app, "e5-small", "2").unwrap();
        assert_eq!(argv[1..4], ["skrypt", "wektory", "serwuj"]);
        assert!(argv.contains(&tekst_sciezki(&capi.join(plik))));
        assert_eq!(argv.last().map(String::as_str), Some("2"));
        fs::remove_dir_all(&model).unwrap();
        assert_eq!(wektory_usluga(&u, &app, "e5-small", "2"), None);
    }

    #[test]
    fn usluga_wektorow_na_windows_arm64_bierze_biblioteke_arm64() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..");
        let narzedzia = crate::manifest::wczytaj(&repo).unwrap();
        for platforma in jarvo_fundament::sciezki::PLATFORMY {
            assert_eq!(
                crate::manifest::plik(&narzedzia, ONNX_WINDOWS_ARM64, platforma).is_ok(),
                platforma == "windows-arm64",
                "{platforma}"
            );
        }

        let t = Katalog::nowy();
        let u = uklad_t(&t);
        let venv = t.sciezka().join("venv");
        let model = t.sciezka().join("models").join("e5-small");
        fs::create_dir_all(&model).unwrap();
        let (lib, plik) = if jarvo_fundament::sciezki::WINDOWS {
            (venv.join("Lib"), "onnxruntime.dll")
        } else {
            (venv.join("lib").join("python3.12"), "libonnxruntime.so.1.29.0")
        };
        napisz(
            &lib.join("site-packages").join("onnxruntime").join("capi").join(plik),
            "",
        );
        let onnx = t.sciezka().join("narzedzia").join(ONNX_WINDOWS_ARM64).join("1.29.0");
        napisz(
            &u.stan.join("narzedzia.json"),
            &json!({
                "venv-narzedzia": {"python": venv.join("bin").join("python")},
                "model-e5-small": {"katalog": model},
                ONNX_WINDOWS_ARM64: {"katalog": onnx},
            })
            .to_string(),
        );
        let argv = wektory_usluga(&u, &t.sciezka().join("app"), "e5-small", "2").unwrap();
        let i = argv.iter().position(|a| a == "--biblioteka").unwrap();
        assert_eq!(argv[i + 1], tekst_sciezki(&onnx.join("capi").join("onnxruntime.dll")));
    }
}
