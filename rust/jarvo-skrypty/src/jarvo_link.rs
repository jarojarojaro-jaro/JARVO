//! Natywne wejście skryptu `jarvo_link.py`: link do obejrzenia wyniku w przeglądarce użytkownika.
//!
//! Logika `main` i `link` jest w `jarvo_narzedzia::scripts_jarvo_link`; tutaj operacje `hq_core`
//! (`hq_hq_core::safe_path` ze strażnikiem plików z poświadczeniami, `site_root`, tokeny linków),
//! ścieżki danych z `hq_sciezki::korzen_danych` i wypisanie tekstów jak `print` w Pythonie.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use base64::Engine as _;
use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use regex::Regex;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_sciezki;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::Proces;
use jarvo_narzedzia::scripts_jarvo_link as rdzen;
use jarvo_narzedzia::scripts_jarvo_link::Operacje;
use jarvo_fundament::system;

/// `core.Roots`: katalog Jarva i korzeń danych (dla aliasu `/opt/data/...`).
#[derive(Debug, Clone)]
struct Korzenie {
    jarvo_dir: PathBuf,
    korzen: PathBuf,
}

/// Stan skryptu: `core.JARVO_DIR` i `core.HOME` wyznaczone przy starcie, jak stałe modułu w Pythonie.
struct OperacjeLink {
    jarvo_dir: PathBuf,
    korzen: PathBuf,
}

impl OperacjeLink {
    fn nowe() -> Result<Self, Blad> {
        let os_name = if cfg!(windows) { "nt" } else { "posix" };
        let korzen = hq_sciezki::korzen_danych(None, &Proces, os_name, system::SYS_PLATFORM)?;
        let env_dir = std::env::var("JARVO_DATA_DIR").ok();
        let jarvo_dir = hq_hq_core::jarvo_dir(&korzen, env_dir.as_deref());
        Ok(Self { jarvo_dir, korzen })
    }
}

impl Operacje<Blad> for OperacjeLink {
    type Roots = Korzenie;

    fn jarvo_dir(&mut self) -> Result<PathBuf, Blad> {
        Ok(self.jarvo_dir.clone())
    }

    fn links_file(&mut self) -> Result<PathBuf, Blad> {
        Ok(hq_hq_core::links_file(&self.jarvo_dir))
    }

    fn roots(&mut self) -> Result<Korzenie, Blad> {
        Ok(Korzenie {
            jarvo_dir: self.jarvo_dir.clone(),
            korzen: self.korzen.clone(),
        })
    }

    fn safe_path(&mut self, raw: &str, roots: &Korzenie) -> Result<Option<PathBuf>, Blad> {
        let mut na_dysk = |r: &str| -> Result<PathBuf, Blad> {
            let os = hq_sciezki::na_dysk(OsStr::new(r), roots.korzen.as_os_str());
            Ok(system::pathlib(&os))
        };
        let mut allowed = || hq_hq_core::allowed(&roots.jarvo_dir);
        let mut poufny = |tekst: &str| -> Result<bool, Blad> { Ok(poufny_krok(tekst)) };
        hq_hq_core::safe_path(raw, &mut na_dysk, &mut allowed, &mut poufny)
    }

    fn site_root(&mut self, file: &Path, roots: &Korzenie) -> Result<PathBuf, Blad> {
        let allowed = hq_hq_core::allowed(&roots.jarvo_dir)?;
        Ok(hq_hq_core::site_root(file, &allowed))
    }

    fn link_for(&mut self, path: &Path, root: &Path, now: f64) -> Result<String, Blad> {
        let mut token = generuj_token;
        let mut przerwanie = || Ok::<(), io::Error>(());
        hq_hq_core::link_for(
            path,
            root,
            now,
            hq_hq_core::LINK_TTL as f64,
            &mut token,
            &mut przerwanie,
        )
    }
}

/// `secrets.token_urlsafe(18)` jak w panelu (`linki::generuj_token`).
fn generuj_token() -> Result<String, Blad> {
    let mut bajty = [0u8; 18];
    getrandom::getrandom(&mut bajty).map_err(|e| Blad::bez_sciezki(io::Error::other(e.to_string())))?;
    Ok(URL_SAFE_NO_PAD.encode(bajty))
}

/// `ochrona.poufny_krok`: czy tekst wskazuje plik z poświadczeniami (jak `redakcja::poufny_krok` w panelu).
fn poufny_krok(tekst: &str) -> bool {
    if tekst.is_empty() {
        return false;
    }
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| poufny_krok_wewn(tekst))).unwrap_or(true)
}

fn poufny_krok_wewn(tekst: &str) -> bool {
    plik_poswiadczen_alt1_re().is_match(tekst)
        || plik_poswiadczen_alt2_re().is_match(tekst)
        || plik_poswiadczen_alt3_re().is_match(tekst)
        || ma_ssh_bez_wykluczenia(tekst)
}

fn plik_poswiadczen_alt1_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"(?:^|[\s/"'=:(<])(?:[\w.-]*\.env|\.env(?:\.[\w-]+)?|\.envrc|auth\.json|[\w.-]+\.token|body_token|adbkey|state\.db(?:-wal|-shm)?|[\w.-]+\.(?:keystore|jks|p12|pfx|sekret|klucz)|[\w.-]+-token|id_(?:rsa|ed25519|ecdsa|dsa))(?:\z|[\s"';|)&>,])"#,
        )
        .expect("wzorzec plikow poswiadczen 1")
    });
    &RE
}

fn plik_poswiadczen_alt2_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r#"/(?:[\w.-]+\.(?:pem|key)|(?:[\w.-]*[._-])?credentials(?:\.\w+)?|\.netrc|\.git-credentials|\.pypirc|Cookies|Login Data(?: For Account)?|Web Data|Local State)(?:\z|[\s"';|)&>,])"#,
        )
        .expect("wzorzec plikow poswiadczen 2")
    });
    &RE
}

fn plik_poswiadczen_alt3_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(
            r"\.secrets/|\.config/gh/|deploy3/|\.vnc/|\.agy-konta/|\.local/share/keyrings/|\.gnupg/|/proc/[^/\s]+/environ\b",
        )
        .expect("wzorzec plikow poswiadczen 3")
    });
    &RE
}

fn ssh_po_re() -> &'static Regex {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\.ssh/").expect("wzorzec .ssh/"));
    &RE
}

fn ssh_wykluczenie_re() -> &'static Regex {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^(?:config\b|[\w.-]+\.pub\b)").expect("wzorzec wykluczenia .ssh"));
    &RE
}

fn ma_ssh_bez_wykluczenia(tekst: &str) -> bool {
    for m in ssh_po_re().find_iter(tekst) {
        let reszta = &tekst[m.end()..];
        if !ssh_wykluczenie_re().is_match(reszta) {
            return true;
        }
    }
    false
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Link do pliku albo katalogu (`index.html`) w przeglądarce użytkownika, z czasem `teraz`.
/// Tylko pliki z `<JARVO_DIR>/{workspaces,missions,knowledge,inbox}` i katalogów kanbana.
pub fn link(plik: &Path, teraz: f64) -> Result<String, Blad> {
    let mut op = OperacjeLink::nowe()?;
    let roots = op.roots()?;
    let raw = tekst_sciezki(plik);
    rdzen::link(&raw, &roots, teraz, &Proces, &mut op)
}

/// Uruchamia `jarvo_link.py` z argumentami bez nazwy programu; zwraca kod wyjścia (0, 1 albo 2).
pub fn uruchom(argv: &[String]) -> i32 {
    let mut op = match OperacjeLink::nowe() {
        Ok(op) => op,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let mut wypisz = |linia: &str, do_bledu: bool| -> Result<(), Blad> {
        let tekst = format!("{linia}\n");
        if do_bledu {
            wypisz_stderr(&tekst);
        } else {
            wypisz_stdout(&tekst);
        }
        Ok(())
    };
    match rdzen::main(argv, &mut wypisz, &Proces, &mut op) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
