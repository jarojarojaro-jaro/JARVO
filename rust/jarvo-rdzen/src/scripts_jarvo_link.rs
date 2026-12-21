//! Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).
//!
//! `scripts/jarvo_link.py` wypisuje adres działający w przeglądarce właściciela: strona HTML z CSS/JS/obrazkami obok,
//! obraz, PDF, wideo, tekst. Katalog oznacza jego `index.html`. Tylko pliki z
//! `<JARVO_DIR>/{workspaces,missions,knowledge,inbox}`. Link jest ważny 7 dni; ten sam katalog dostaje ten sam link.
//! Podgląd stron słucha na 127.0.0.1 i, gdy panel jest w sieci Tailscale, także na jego adresie w sieci (wtedy link ma
//! ten adres). Ekran telefonu pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`).

use std::ffi::OsStr;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{prawdziwa, typ_pythona};
use crate::fundament::sciezka::{tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use crate::otoczenie::Otoczenie;
use crate::sciezki::WINDOWS;
use crate::system;

/// Pomoc polecenia `scripts/jarvo_link.py -h` (dawny `__doc__.strip()`).
pub const POMOC: &str = "Link do obejrzenia wyniku w przeglądarce użytkownika (serwer podglądu Jarvo HQ, port 9120).\n\n    python3 scripts/jarvo_link.py <plik albo katalog> [...]\n\nWypisuje adres, który działa w przeglądarce użytkownika: strona HTML z CSS/JS/obrazkami obok, obraz, PDF, wideo, tekst.\nKatalog oznacza jego index.html. Tylko pliki z <JARVO_DIR>/{workspaces,missions,knowledge,inbox}.\nLink jest ważny 7 dni; ten sam katalog dostaje ten sam link.\nPodgląd stron słucha na 127.0.0.1 i, gdy panel jest w sieci Tailscale, także na jego adresie w sieci (wtedy link\nma ten adres). Ekran telefonu pokazuje okno scrcpy na komputerze właściciela (`jarvo android ekran`).";

/// Adres podglądu, gdy nie ma zmiennej i pliku `state/preview.json`.
pub const DOMYSLNY_URL: &str = "http://127.0.0.1:9120";

/// Błąd wywołania zwrotnego albo błąd rdzenia; wiązanie PyO3 zwraca tu wyjątek Pythona.
pub trait BladOperacji: From<Blad> {
    /// Komunikat wyjątku, gdy Python złapałby go przez `except ValueError`, inaczej `None`.
    fn wartosc(&self) -> Option<String>;
}

impl BladOperacji for Blad {
    fn wartosc(&self) -> Option<String> {
        match self {
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
            | Blad::Utf8 { .. }
            | Blad::Json { .. } => Some(self.to_string()),
            _ => None,
        }
    }
}

/// Operacje `core` z `hq_core`: konstruktor `Roots`, dozwolona ścieżka, katalog strony i token linku.
pub trait Operacje<E: BladOperacji> {
    /// Typ obiektu `core.Roots`.
    type Roots;
    /// `core.JARVO_DIR`.
    fn jarvo_dir(&mut self) -> Result<PathBuf, E>;
    /// `core.LINKS_FILE`.
    fn links_file(&mut self) -> Result<PathBuf, E>;
    /// `core.Roots()`.
    fn roots(&mut self) -> Result<Self::Roots, E>;
    /// `core.safe_path(raw, roots)`.
    fn safe_path(&mut self, raw: &str, roots: &Self::Roots) -> Result<Option<PathBuf>, E>;
    /// `core.site_root(file, roots)`.
    fn site_root(&mut self, file: &Path, roots: &Self::Roots) -> Result<PathBuf, E>;
    /// `core.link_for(path, root, now)`.
    fn link_for(&mut self, path: &Path, root: &Path, now: f64) -> Result<String, E>;
}

fn z_preview(klucz: &str, jarvo_dir: &Path) -> Option<Value> {
    let sciezka = zlacz_wiele(jarvo_dir, &["state", "preview.json"]);
    let tekst = fs::read_to_string(sciezka).ok()?;
    let info: Value = serde_json::from_str(&tekst).ok()?;
    let mapa = info.as_object()?;
    if klucz == "url" {
        if let Some(v) = mapa.get("url_siec") {
            if prawdziwa(v) {
                return Some(v.clone());
            }
        }
    }
    mapa.get(klucz).cloned()
}

fn base_url_z(env_wartosc: Option<&str>, klucz: &str, domyslny: &str, jarvo_dir: &Path) -> Result<String, Blad> {
    let url = match env_wartosc.filter(|s| !s.is_empty()) {
        Some(s) => Some(Value::String(s.to_owned())),
        None => z_preview(klucz, jarvo_dir),
    };
    let wybrany = match url {
        Some(v) if prawdziwa(&v) => v,
        _ => Value::String(domyslny.to_owned()),
    };
    match wybrany {
        Value::String(s) => Ok(s.trim_end_matches('/').to_owned()),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'rstrip'", typ_pythona(&inne)),
        )),
    }
}

/// `base_url`: adres serwera podglądu, jak widzi go przeglądarka; gdy panel jest w sieci Tailscale, adres w sieci
/// (`url_siec`), bo 127.0.0.1 nie otworzy się na telefonie właściciela.
pub fn base_url(
    env: &impl Otoczenie,
    nazwa_env: &str,
    klucz: &str,
    domyslny: &str,
    jarvo_dir: &Path,
) -> Result<String, Blad> {
    let wartosc = env.zmienna(nazwa_env).map(|v| v.to_string_lossy().into_owned());
    base_url_z(wartosc.as_deref(), klucz, domyslny, jarvo_dir)
}

fn jako_posix(p: &Path) -> String {
    let p = system::pathlib(p.as_os_str());
    let tekst = p.to_string_lossy();
    if WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    }
}

/// `link`: adres podglądu pliku albo katalogu (`index.html`). Tylko pliki z dozwolonych katalogów; inaczej
/// `ValueError` z komunikatem jak w Pythonie.
pub fn link<E, O>(
    raw: &str,
    roots: &O::Roots,
    now: f64,
    env: &impl Otoczenie,
    op: &mut O,
) -> Result<String, E>
where
    E: BladOperacji,
    O: Operacje<E> + ?Sized,
{
    let p = system::rozwin_dom(OsStr::new(raw)).map_err(E::from)?;
    let p = if p.is_dir() { zlacz(&p, "index.html") } else { p };
    let f = match op.safe_path(&tekst_sciezki(&p), roots)? {
        Some(f) => f,
        None => {
            let jd = op.jarvo_dir()?;
            return Err(E::from(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!(
                    "{raw}: nie istnieje albo leży poza {}/{{workspaces,missions,knowledge,inbox}}",
                    tekst_sciezki(&jd)
                ),
            )));
        }
    };
    let root = op.site_root(&f, roots)?;
    let links = op.links_file()?;
    let token = op.link_for(&links, &root, now)?;
    let jd = op.jarvo_dir()?;
    let baza = base_url(env, "JARVO_PREVIEW_URL", "url", DOMYSLNY_URL, &jd).map_err(E::from)?;
    let rel = wzgledna(&f, &root).map_err(E::from)?;
    Ok(format!("{baza}/{token}/{}", jako_posix(&rel)))
}

fn czas_teraz() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

/// `main`: wypisuje linki dla argumentów; `-h`/`--help` albo brak argumentów wypisuje pomoc (kod 0 albo 2),
/// `ValueError` dla pliku wypisuje `✗ komunikat` na błędach i zwraca 1.
pub fn main<E, O>(
    argv: &[String],
    wypisz: &mut dyn FnMut(&str, bool) -> Result<(), E>,
    env: &impl Otoczenie,
    op: &mut O,
) -> Result<i32, E>
where
    E: BladOperacji,
    O: Operacje<E> + ?Sized,
{
    if argv.is_empty() || argv[0] == "-h" || argv[0] == "--help" {
        wypisz(POMOC, false)?;
        return Ok(if argv.is_empty() { 2 } else { 0 });
    }
    let roots = op.roots()?;
    let now = czas_teraz();
    let mut bad = 0i32;
    for raw in argv {
        let wynik = link(raw, &roots, now, env, op).and_then(|url| wypisz(&url, false));
        match wynik {
            Ok(()) => {}
            Err(blad) => {
                if let Some(komunikat) = blad.wartosc() {
                    wypisz(&format!("✗ {komunikat}"), true)?;
                    bad += 1;
                } else {
                    return Err(blad);
                }
            }
        }
    }
    Ok(if bad > 0 { 1 } else { 0 })
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::io;

    use crate::testowe::Katalog;

    enum BladTest {
        Komunikat(Rodzaj, String),
        Przerwanie,
    }

    impl BladTest {
        fn zrob(&self) -> Blad {
            match self {
                BladTest::Komunikat(rodzaj, tekst) => Blad::komunikat(*rodzaj, tekst.clone()),
                BladTest::Przerwanie => {
                    Blad::bez_sciezki(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
                }
            }
        }
    }

    struct OperacjeTest {
        jarvo_dir: PathBuf,
        links_file: PathBuf,
        roots: i32,
        f: Option<PathBuf>,
        root: PathBuf,
        token: String,
        blad_safe: Option<BladTest>,
        blad_site: Option<BladTest>,
        blad_link_for: Option<BladTest>,
        odrzucone: Vec<String>,
        wywolania: Vec<String>,
        czasy: Vec<f64>,
    }

    impl OperacjeTest {
        fn nowe(jarvo_dir: &Path, links_file: &Path, root: &Path) -> Self {
            Self {
                jarvo_dir: system::pathlib(jarvo_dir.as_os_str()),
                links_file: system::pathlib(links_file.as_os_str()),
                roots: 7,
                f: None,
                root: system::pathlib(root.as_os_str()),
                token: "TOKEN".to_owned(),
                blad_safe: None,
                blad_site: None,
                blad_link_for: None,
                odrzucone: Vec::new(),
                wywolania: Vec::new(),
                czasy: Vec::new(),
            }
        }
    }

    impl Operacje<Blad> for OperacjeTest {
        type Roots = i32;

        fn jarvo_dir(&mut self) -> Result<PathBuf, Blad> {
            self.wywolania.push("jarvo_dir".to_owned());
            Ok(self.jarvo_dir.clone())
        }

        fn links_file(&mut self) -> Result<PathBuf, Blad> {
            self.wywolania.push("links_file".to_owned());
            Ok(self.links_file.clone())
        }

        fn roots(&mut self) -> Result<i32, Blad> {
            self.wywolania.push("roots".to_owned());
            Ok(self.roots)
        }

        fn safe_path(&mut self, raw: &str, roots: &i32) -> Result<Option<PathBuf>, Blad> {
            self.wywolania.push(format!("safe_path:{raw}:{roots}"));
            if let Some(blad) = &self.blad_safe {
                return Err(blad.zrob());
            }
            if self.odrzucone.iter().any(|o| o.as_str() == raw) {
                return Ok(None);
            }
            Ok(self.f.clone())
        }

        fn site_root(&mut self, file: &Path, roots: &i32) -> Result<PathBuf, Blad> {
            self.wywolania
                .push(format!("site_root:{}:{roots}", tekst_sciezki(file)));
            if let Some(blad) = &self.blad_site {
                return Err(blad.zrob());
            }
            Ok(self.root.clone())
        }

        fn link_for(&mut self, path: &Path, root: &Path, now: f64) -> Result<String, Blad> {
            self.wywolania.push(format!(
                "link_for:{}:{}:{now}",
                tekst_sciezki(path),
                tekst_sciezki(root)
            ));
            self.czasy.push(now);
            if let Some(blad) = &self.blad_link_for {
                return Err(blad.zrob());
            }
            Ok(self.token.clone())
        }
    }

    fn puste_env() -> HashMap<String, OsString> {
        HashMap::new()
    }

    #[test]
    fn base_url_env_i_plik_preview() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let stan = jarvo.join("state");
        fs::create_dir_all(&stan).unwrap();
        let plik = stan.join("preview.json");
        fs::write(
            &plik,
            r#"{"url": "http://127.0.0.1:9120/", "url_siec": "http://10.0.0.2:9120/"}"#,
        )
        .unwrap();
        let env = puste_env();
        assert_eq!(
            base_url(&env, "JARVO_PREVIEW_URL", "url", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://10.0.0.2:9120"
        );
        assert_eq!(
            base_url(&env, "JARVO_PREVIEW_URL", "url_siec", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://10.0.0.2:9120"
        );
        let mut z_env = HashMap::new();
        z_env.insert("JARVO_PREVIEW_URL".to_owned(), OsString::from("http://env:1//"));
        assert_eq!(
            base_url(&z_env, "JARVO_PREVIEW_URL", "url", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://env:1"
        );
        z_env.insert("JARVO_PREVIEW_URL".to_owned(), OsString::from(""));
        assert_eq!(
            base_url(&z_env, "JARVO_PREVIEW_URL", "url", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://10.0.0.2:9120"
        );
        fs::write(&plik, r#"{"url": "http://127.0.0.1:9120/"}"#).unwrap();
        assert_eq!(
            base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://127.0.0.1:9120"
        );
        assert_eq!(
            base_url_z(None, "url_siec", DOMYSLNY_URL, &jarvo).unwrap(),
            DOMYSLNY_URL
        );
        fs::write(&plik, r#"{"url_siec": "", "url": "http://a/"}"#).unwrap();
        assert_eq!(base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap(), "http://a");
        fs::write(&plik, r#"{"url_siec": "http://siec/", "url": "http://a/"}"#).unwrap();
        assert_eq!(
            base_url_z(None, "url_siec", DOMYSLNY_URL, &jarvo).unwrap(),
            "http://siec"
        );
        for zla in ["[]", "\"x\"", "{nie"] {
            fs::write(&plik, zla).unwrap();
            assert_eq!(
                base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap(),
                DOMYSLNY_URL
            );
        }
        fs::remove_file(&plik).unwrap();
        assert_eq!(
            base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap(),
            DOMYSLNY_URL
        );
    }

    #[test]
    fn base_url_nietypowa_wartosc_jak_attribute_error() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let stan = jarvo.join("state");
        fs::create_dir_all(&stan).unwrap();
        let plik = stan.join("preview.json");
        fs::write(&plik, r#"{"url": 5}"#).unwrap();
        let blad = base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap_err();
        match blad {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::BrakAtrybutu);
                assert_eq!(tekst, "'int' object has no attribute 'rstrip'");
            }
            inne => panic!("zly blad: {inne}"),
        }
        fs::write(&plik, r#"{"url": []}"#).unwrap();
        assert_eq!(
            base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap(),
            DOMYSLNY_URL
        );
        fs::write(&plik, r#"{"url_siec": ["x"], "url": "http://a/"}"#).unwrap();
        let blad = base_url_z(None, "url", DOMYSLNY_URL, &jarvo).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }
        ));
    }

    #[test]
    fn link_katalog_i_plik() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let root = jarvo.join("missions").join("M-1").join("out");
        let katalog = root.join("pakiet").join("landing");
        fs::create_dir_all(&katalog).unwrap();
        let index = system::pathlib(katalog.join("index.html").as_os_str());
        fs::write(&index, "<h1>x</h1>").unwrap();
        let links = t.sciezka().join("state").join("preview-links.json");
        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(index.clone());
        let env = puste_env();
        let url = link(katalog.to_string_lossy().as_ref(), &7, 1234.5, &env, &mut op).unwrap();
        assert_eq!(url, format!("{DOMYSLNY_URL}/TOKEN/pakiet/landing/index.html"));
        assert_eq!(
            op.wywolania,
            vec![
                format!("safe_path:{}:7", tekst_sciezki(&zlacz(&katalog, "index.html"))),
                format!("site_root:{}:7", tekst_sciezki(&index)),
                "links_file".to_owned(),
                format!(
                    "link_for:{}:{}:1234.5",
                    tekst_sciezki(&links),
                    tekst_sciezki(&root)
                ),
                "jarvo_dir".to_owned(),
            ]
        );
        assert_eq!(op.czasy, vec![1234.5]);

        let plik = system::pathlib(root.join("sub").join("plik.html").as_os_str());
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(&plik, "x").unwrap();
        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(plik.clone());
        let url = link(plik.to_string_lossy().as_ref(), &7, 99.0, &env, &mut op).unwrap();
        assert_eq!(url, format!("{DOMYSLNY_URL}/TOKEN/sub/plik.html"));
        assert_eq!(op.wywolania[0], format!("safe_path:{}:7", tekst_sciezki(&plik)));
    }

    #[test]
    fn link_odmowa_i_komunikat() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let links = t.sciezka().join("links.json");
        let root = jarvo.join("missions");
        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        let env = puste_env();
        let raw = t.sciezka().join("tajne.env").to_string_lossy().into_owned();
        let blad = link(&raw, &7, 1.0, &env, &mut op).unwrap_err();
        match blad {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::ZlaWartosc);
                assert_eq!(
                    tekst,
                    format!(
                        "{raw}: nie istnieje albo leży poza {}/{{workspaces,missions,knowledge,inbox}}",
                        tekst_sciezki(&jarvo)
                    )
                );
            }
            inne => panic!("zly blad: {inne}"),
        }
        assert_eq!(op.wywolania.len(), 2);
        assert!(op.wywolania[0].starts_with("safe_path:"));
        assert_eq!(op.wywolania[1], "jarvo_dir");
        assert!(op.czasy.is_empty());
    }

    #[test]
    fn link_bledy_wywolan_i_wzglednej() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let root = jarvo.join("missions");
        let plik = root.join("index.html");
        fs::create_dir_all(&root).unwrap();
        fs::write(&plik, "x").unwrap();
        let links = t.sciezka().join("links.json");
        let env = puste_env();

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.blad_safe = Some(BladTest::Przerwanie);
        let blad = link(plik.to_string_lossy().as_ref(), &7, 1.0, &env, &mut op).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(|e| e.kind()),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(blad.wartosc().is_none());

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(plik.clone());
        op.blad_site = Some(BladTest::Komunikat(Rodzaj::ZlyTyp, "site".to_owned()));
        let blad = link(plik.to_string_lossy().as_ref(), &7, 1.0, &env, &mut op).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                ..
            }
        ));

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(plik.clone());
        op.blad_link_for = Some(BladTest::Komunikat(Rodzaj::ZlaWartosc, "token".to_owned()));
        let blad = link(plik.to_string_lossy().as_ref(), &7, 1.0, &env, &mut op).unwrap_err();
        assert_eq!(blad.wartosc().as_deref(), Some("token"));

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        let poza = system::pathlib(t.sciezka().join("poza").join("index.html").as_os_str());
        fs::create_dir_all(poza.parent().unwrap()).unwrap();
        fs::write(&poza, "x").unwrap();
        op.f = Some(poza.clone());
        let blad = link(poza.to_string_lossy().as_ref(), &7, 1.0, &env, &mut op).unwrap_err();
        match blad {
            Blad::Komunikat { rodzaj, tekst } => {
                assert_eq!(rodzaj, Rodzaj::ZlaWartosc);
                assert!(tekst.contains("is not in the subpath of"));
            }
            inne => panic!("zly blad: {inne}"),
        }
    }

    #[test]
    fn main_pomoc_kody_i_bledy() {
        let t = Katalog::nowy();
        let jarvo = system::pathlib(t.sciezka().join("jarvo").as_os_str());
        let root = jarvo.join("missions");
        fs::create_dir_all(&root).unwrap();
        let plik = system::pathlib(root.join("index.html").as_os_str());
        fs::write(&plik, "x").unwrap();
        let links = t.sciezka().join("links.json");
        let env = puste_env();

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        let mut wyjscie = Vec::new();
        let kod = main(
            &[],
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap();
        assert_eq!(kod, 2);
        assert_eq!(wyjscie, vec![(false, POMOC.to_owned())]);
        assert!(op.wywolania.is_empty());

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        let mut wyjscie = Vec::new();
        let kod = main(
            &["-h".to_owned()],
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap();
        assert_eq!(kod, 0);
        assert_eq!(wyjscie, vec![(false, POMOC.to_owned())]);
        assert!(op.wywolania.is_empty());

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(plik.clone());
        let argv = vec![
            plik.to_string_lossy().into_owned(),
            plik.to_string_lossy().into_owned(),
        ];
        let mut wyjscie = Vec::new();
        let kod = main(
            &argv,
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap();
        assert_eq!(kod, 0);
        assert_eq!(op.czasy.len(), 2);
        assert_eq!(op.czasy[0], op.czasy[1]);
        assert_eq!(
            wyjscie,
            vec![
                (false, format!("{DOMYSLNY_URL}/TOKEN/index.html")),
                (false, format!("{DOMYSLNY_URL}/TOKEN/index.html")),
            ]
        );
        assert_eq!(
            op.wywolania.iter().filter(|w| w.as_str() == "roots").count(),
            1
        );

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.f = Some(plik.clone());
        let zly = t.sciezka().join("zly.env").to_string_lossy().into_owned();
        op.odrzucone.push(zly.clone());
        let argv = vec![plik.to_string_lossy().into_owned(), zly.clone()];
        let mut wyjscie = Vec::new();
        let kod = main(
            &argv,
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap();
        assert_eq!(kod, 1);
        assert_eq!(wyjscie[0], (false, format!("{DOMYSLNY_URL}/TOKEN/index.html")));
        assert!(wyjscie[1].0);
        assert!(wyjscie[1]
            .1
            .starts_with(&format!("✗ {zly}: nie istnieje albo leży poza ")));

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.blad_safe = Some(BladTest::Przerwanie);
        let mut wyjscie = Vec::new();
        let blad = main(
            &[plik.to_string_lossy().into_owned()],
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(|e| e.kind()),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(wyjscie.is_empty());

        let mut op = OperacjeTest::nowe(&jarvo, &links, &root);
        op.blad_safe = Some(BladTest::Komunikat(Rodzaj::ZlaWartosc, "zly".to_owned()));
        let mut wyjscie = Vec::new();
        let kod = main(
            &[plik.to_string_lossy().into_owned()],
            &mut |linia, do_bledu| {
                wyjscie.push((do_bledu, linia.to_owned()));
                Ok(())
            },
            &env,
            &mut op,
        )
        .unwrap();
        assert_eq!(kod, 1);
        assert_eq!(wyjscie, vec![(true, "✗ zly".to_owned())]);
    }
}
