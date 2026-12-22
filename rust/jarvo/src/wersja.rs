//! `jarvo version`: wersja kodu Jarva i przypięty Hermes, ten sam wiersz co `polecenie_wersja` z jarvo/cli.py.
//! Odpowiedniki `srodowisko.wczytaj_json` i `biezace` oraz `instalator.katalog_aplikacji`, `wersja_aplikacji`
//! i `head_gita` dla tego jednego polecenia; te moduły przejdą do jarvo-rdzen w częściach 3 i 4.

use std::collections::HashMap;
use std::fs;
use std::path::{Path, PathBuf};

use jarvo_rdzen::fundament::json::{tekst_pythona, typ_pythona};
use jarvo_rdzen::manifest;
use jarvo_rdzen::przenosne::{self, Kodowanie, nowe_linie};
use jarvo_rdzen::{Blad, system};
use serde_json::Value;
use serde_json::value::RawValue;

/// Wyjątek, który w Pythonie przerywał polecenie (`BŁĄD: <klasa>: <komunikat>`).
#[derive(Debug, PartialEq, Eq)]
pub struct Awaria {
    pub klasa: &'static str,
    pub komunikat: String,
}

impl Awaria {
    /// Klasa wyjątku Pythona dla błędu rdzenia i jego komunikat.
    pub fn z_bledu(blad: &Blad) -> Self {
        use jarvo_rdzen::Rodzaj;
        let klasa = match blad {
            Blad::Utf8 { .. } => "UnicodeDecodeError",
            Blad::Json { .. } => "JSONDecodeError",
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::ZlyTyp => "TypeError",
                Rodzaj::BrakAtrybutu => "AttributeError",
                Rodzaj::BrakDomu => "RuntimeError",
                Rodzaj::ZlaWartosc => "ValueError",
                Rodzaj::BrakKlucza => "KeyError",
                Rodzaj::Uklad => "BladUkladu",
                Rodzaj::Venv => "BladVenvu",
                Rodzaj::Tesseract => "BladTesseracta",
                Rodzaj::Hermes => "BladHermesa",
                _ => "OSError",
            },
            Blad::System { zrodlo, .. } if zrodlo.kind() == std::io::ErrorKind::NotFound => "FileNotFoundError",
            Blad::System { zrodlo, .. } if system::odmowa_dostepu(zrodlo) => "PermissionError",
            Blad::System { .. } => "OSError",
        };
        Awaria {
            klasa,
            komunikat: blad.to_string(),
        }
    }
}

/// Katalog aplikacji według bieżącej wersji albo kodu uruchomionego polecenia.
pub fn katalog_aplikacji(program: &Path, kod: &Path) -> Result<PathBuf, Awaria> {
    let Ok(tekst) = przenosne::czytaj_tekst(&program.join("current.json"), Kodowanie::Utf8Sig, 10) else {
        return Ok(kod.to_path_buf());
    };
    let Ok(pola) = serde_json::from_str::<HashMap<String, &RawValue>>(&tekst) else {
        return Ok(kod.to_path_buf());
    };
    let Some(raw) = pola.get("app") else {
        return Ok(kod.to_path_buf());
    };
    let zapis = raw.get();
    let typ = match zapis.as_bytes()[0] {
        b'"' => {
            let Ok(app) = serde_json::from_str::<String>(zapis) else {
                return Ok(kod.to_path_buf());
            };
            if !app.is_empty() {
                let app = system::pathlib(app.as_ref());
                if app.join("jarvo").join("start.py").is_file() {
                    return Ok(app);
                }
            }
            return Ok(kod.to_path_buf());
        }
        b'[' | b'{' => {
            if zapis[1..zapis.len() - 1].trim().is_empty() {
                return Ok(kod.to_path_buf());
            }
            if zapis.as_bytes()[0] == b'[' { "list" } else { "dict" }
        }
        b't' | b'f' | b'n' => {
            if zapis != "true" {
                return Ok(kod.to_path_buf());
            }
            "bool"
        }
        _ => {
            let Ok(liczba) = zapis.parse::<f64>() else {
                return Ok(kod.to_path_buf());
            };
            if liczba == 0.0 {
                return Ok(kod.to_path_buf());
            }
            if zapis.bytes().any(|b| matches!(b, b'.' | b'e' | b'E')) {
                "float"
            } else {
                "int"
            }
        }
    };
    Err(Awaria {
        klasa: "TypeError",
        komunikat: format!(
            "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{typ}'"
        ),
    })
}

/// Cały plik jako tekst UTF-8 jak `Path.read_text(encoding="utf-8")` (bez ponawiania).
fn tekst_pliku(p: &Path) -> Result<Option<String>, Awaria> {
    let Ok(bajty) = fs::read(p) else { return Ok(None) };
    match std::str::from_utf8(&bajty) {
        Ok(t) => Ok(Some(nowe_linie(t).into_owned())),
        Err(e) => Err(Awaria::z_bledu(&Blad::utf8(&bajty, e))),
    }
}

/// `str.splitlines()` po uniwersalnych końcach linii.
fn linie(s: &str) -> impl Iterator<Item = &str> {
    s.split([
        '\n', '\u{b}', '\u{c}', '\u{1c}', '\u{1d}', '\u{1e}', '\u{85}', '\u{2028}', '\u{2029}',
    ])
}

fn szesnastkowy(s: &str, dlugosci: std::ops::RangeInclusive<usize>) -> bool {
    dlugosci.contains(&s.len()) && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// `instalator.head_gita`: SHA commitu HEAD w checkoucie bez uruchamiania gita: odłączony HEAD, gałąź w refs albo
/// packed-refs, także w git worktree (plik .git z `gitdir:` i katalog wspólny z `commondir`).
pub fn head_gita(katalog: &Path) -> Result<Option<String>, Awaria> {
    let mut git = katalog.join(".git");
    if git.is_file() {
        let Some(wskazanie) = tekst_pliku(&git)? else {
            return Ok(None);
        };
        let wskazanie = system::py_strip(&wskazanie);
        let Some(gdzie) = wskazanie.strip_prefix("gitdir:") else {
            return Ok(None);
        };
        git = match system::realpath(katalog.join(system::py_strip(gdzie)).as_os_str()) {
            Ok(g) => g,
            Err(_) => return Ok(None),
        };
    }
    let Some(head) = tekst_pliku(&git.join("HEAD"))? else {
        return Ok(None);
    };
    let head = system::py_strip(&head);
    let Some(odwolanie) = head.strip_prefix("ref:") else {
        return Ok(szesnastkowy(head, 40..=40).then(|| head.to_owned()));
    };
    let odwolanie = system::py_strip(odwolanie);
    let mut bazy = vec![git.clone()];
    if git.join("commondir").is_file() {
        let Some(wspolny) = tekst_pliku(&git.join("commondir"))? else {
            return Ok(None);
        };
        match system::realpath(git.join(system::py_strip(&wspolny)).as_os_str()) {
            Ok(w) => bazy.push(w),
            Err(_) => return Ok(None),
        }
    }
    for baza in bazy {
        let plik = baza.join(odwolanie);
        if plik.is_file() {
            let Some(sha) = tekst_pliku(&plik)? else {
                return Ok(None);
            };
            let sha = system::py_strip(&sha);
            return Ok((!sha.is_empty()).then(|| sha.to_owned()));
        }
        let spakowane = baza.join("packed-refs");
        if spakowane.is_file() {
            let Some(tekst) = tekst_pliku(&spakowane)? else {
                return Ok(None);
            };
            for linia in linie(&tekst) {
                let mut czesci = system::py_split(linia);
                if let (Some(sha), Some(nazwa), None) = (czesci.next(), czesci.next(), czesci.next())
                    && nazwa == odwolanie
                {
                    return Ok(Some(sha.to_owned()));
                }
            }
        }
    }
    Ok(None)
}

/// `instalator.wersja_aplikacji`: `.jarvo-wersja` z bootstrapu (pełny SHA), w kopii repo HEAD gita, inaczej „dev”.
pub fn wersja_aplikacji(app: &Path) -> Result<String, Awaria> {
    let z_pliku = tekst_pliku(&app.join(".jarvo-wersja"))?.and_then(|t| system::py_split(&t).next().map(str::to_owned));
    let sha = match z_pliku {
        Some(sha) => sha,
        None => head_gita(app)?.unwrap_or_default(),
    };
    Ok(if szesnastkowy(&sha, 7..=40) {
        sha[..12.min(sha.len())].to_owned()
    } else {
        "dev".to_owned()
    })
}

/// Opis przypiętego Hermesa: `Hermes <wersja> (<tag>, <7 znaków commitu>)`, bez manifestu `Hermes: brak manifestu`.
pub fn opis_hermesa(app: &Path) -> Result<String, Awaria> {
    let pin = match manifest::hermes(app) {
        Ok(pin) => pin,
        Err(
            e @ Blad::Komunikat {
                rodzaj: jarvo_rdzen::Rodzaj::ZlyTyp,
                ..
            },
        ) => return Err(Awaria::z_bledu(&e)),
        // OSError, ValueError (zły JSON, zły UTF-8) i KeyError: brak manifestu
        Err(_) => return Ok("Hermes: brak manifestu".to_owned()),
    };
    let Value::Object(pin) = pin else {
        return Err(Awaria {
            klasa: "AttributeError",
            komunikat: format!("'{}' object has no attribute 'get'", typ_pythona(&pin)),
        });
    };
    let pole = |nazwa: &str| pin.get(nazwa).map_or_else(|| "None".to_owned(), tekst_pythona);
    let commit: String = pole("commit").chars().take(7).collect();
    Ok(format!("Hermes {} ({}, {commit})", pole("wersja"), pole("tag")))
}

#[cfg(test)]
mod testy {
    use super::*;

    const PIN: &str = "a6a705983d77be85fa50121eb5f7768f4f6c321d";
    const SHA_JARVA: &str = "0123456789abcdef0123456789abcdef01234567";

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy(nazwa: &str) -> Self {
            let k = std::env::temp_dir().join(format!("jarvo-wersja-{nazwa}-{}", std::process::id()));
            let _ = fs::remove_dir_all(&k);
            fs::create_dir_all(&k).unwrap();
            Katalog(k)
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn head_gita_bez_gita() {
        let t = Katalog::nowy("head");
        let tmp = &t.0;
        let k = tmp.join("odlaczony");
        fs::create_dir_all(k.join(".git")).unwrap();
        fs::write(k.join(".git").join("HEAD"), format!("{PIN}\n")).unwrap();
        assert_eq!(head_gita(&k).unwrap().as_deref(), Some(PIN));
        let g = tmp.join("galaz");
        fs::create_dir_all(g.join(".git").join("refs").join("heads")).unwrap();
        fs::write(g.join(".git").join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(
            g.join(".git").join("packed-refs"),
            format!("# pack-refs\n{} refs/heads/main\n", "b".repeat(40)),
        )
        .unwrap();
        assert_eq!(head_gita(&g).unwrap(), Some("b".repeat(40)));
        fs::write(
            g.join(".git").join("refs").join("heads").join("main"),
            format!("{}\n", "c".repeat(40)),
        )
        .unwrap();
        assert_eq!(head_gita(&g).unwrap(), Some("c".repeat(40)));
        // git worktree: .git to plik, refs we wspólnym katalogu
        let w = tmp.join("worktree");
        let wt = g.join(".git").join("worktrees").join("w");
        fs::create_dir_all(&wt).unwrap();
        fs::write(wt.join("HEAD"), "ref: refs/heads/main\n").unwrap();
        fs::write(wt.join("commondir"), "../..\n").unwrap();
        fs::create_dir_all(&w).unwrap();
        fs::write(w.join(".git"), format!("gitdir: {}\n", wt.display())).unwrap();
        assert_eq!(head_gita(&w).unwrap(), Some("c".repeat(40)));
        assert_eq!(head_gita(&tmp.join("nie-ma")).unwrap(), None);
        assert_eq!(wersja_aplikacji(&k).unwrap(), PIN[..12]);
        assert_eq!(wersja_aplikacji(&g).unwrap(), "c".repeat(12));
        assert_eq!(wersja_aplikacji(&tmp.join("nie-ma")).unwrap(), "dev");
        // z bootstrapu: pierwszeństwo
        fs::write(k.join(".jarvo-wersja"), format!("{SHA_JARVA}\n")).unwrap();
        assert_eq!(wersja_aplikacji(&k).unwrap(), SHA_JARVA[..12]);
    }

    #[test]
    fn katalog_aplikacji_z_current_json() {
        let t = Katalog::nowy("app");
        let (program, kod, app) = (t.0.join("program"), t.0.join("kod"), t.0.join("app"));
        fs::create_dir_all(&program).unwrap();
        assert_eq!(katalog_aplikacji(&program, &kod).unwrap(), kod);
        fs::write(
            program.join("current.json"),
            format!("\u{feff}{}", serde_json::json!({"app": format!("{}/", app.display())})),
        )
        .unwrap();
        assert_eq!(katalog_aplikacji(&program, &kod).unwrap(), kod); // bez jarvo/start.py w app
        fs::create_dir_all(app.join("jarvo")).unwrap();
        fs::write(app.join("jarvo").join("start.py"), "").unwrap();
        assert_eq!(katalog_aplikacji(&program, &kod).unwrap(), app);
        fs::write(program.join("current.json"), "{\"app\": 5}").unwrap();
        assert_eq!(katalog_aplikacji(&program, &kod).unwrap_err().klasa, "TypeError");
        fs::write(program.join("current.json"), "{\"app\": 1180591620717411303424}").unwrap();
        let blad = katalog_aplikacji(&program, &kod).unwrap_err();
        assert_eq!(blad.klasa, "TypeError");
        assert!(blad.komunikat.ends_with("not 'int'"), "{}", blad.komunikat);
        fs::write(program.join("current.json"), "{\"app\": 1.5}").unwrap();
        assert!(
            katalog_aplikacji(&program, &kod)
                .unwrap_err()
                .komunikat
                .ends_with("not 'float'")
        );
        fs::write(program.join("current.json"), "{\"app\": 1e3}").unwrap();
        assert!(
            katalog_aplikacji(&program, &kod)
                .unwrap_err()
                .komunikat
                .ends_with("not 'float'")
        );
        fs::write(
            program.join("current.json"),
            "{\"x\":{\"app\":1.5},\"\\u0061pp\":1180591620717411303424}",
        )
        .unwrap();
        assert!(
            katalog_aplikacji(&program, &kod)
                .unwrap_err()
                .komunikat
                .ends_with("not 'int'")
        );
        fs::write(program.join("current.json"), "[1]").unwrap();
        assert_eq!(katalog_aplikacji(&program, &kod).unwrap(), kod);
    }

    #[test]
    fn opis_hermesa_z_manifestu() {
        let t = Katalog::nowy("hermes");
        assert_eq!(opis_hermesa(&t.0).unwrap(), "Hermes: brak manifestu");
        fs::create_dir_all(t.0.join("vendor")).unwrap();
        let lock = t.0.join("vendor").join("natywne.lock.json");
        fs::write(
            &lock,
            format!("{{\"hermes\": {{\"wersja\": \"1.0.8\", \"tag\": \"v1.0.8\", \"commit\": \"{PIN}\"}}}}"),
        )
        .unwrap();
        assert_eq!(opis_hermesa(&t.0).unwrap(), "Hermes 1.0.8 (v1.0.8, a6a7059)");
        fs::write(&lock, "{\"hermes\": {\"wersja\": 1.0}}").unwrap();
        assert_eq!(opis_hermesa(&t.0).unwrap(), "Hermes 1.0 (None, None)");
        fs::write(&lock, "{\"inne\": 1}").unwrap();
        assert_eq!(opis_hermesa(&t.0).unwrap(), "Hermes: brak manifestu");
        fs::write(&lock, "{\"hermes\": \"x\"}").unwrap();
        assert_eq!(opis_hermesa(&t.0).unwrap_err().klasa, "AttributeError");
        fs::write(&lock, "[1]").unwrap();
        assert_eq!(opis_hermesa(&t.0).unwrap_err().klasa, "TypeError");
    }
}
