//! Dostawa natywnej binarki `jarvo` i modułu wtyczek Hermesa z wydania `rdzen-<skrót12>`.
//!
//! Kod pobrany z codeload nie ma ani binarki `jarvo`, ani modułu `jarvo_rdzen`. Przed instalatorem nowej wersji
//! `zapewnij` liczy skrót treści `rust/` (ten sam algorytm co `scripts/rdzen.py`: SHA-256 posortowanej listy
//! `<sha256 pliku>  <ścieżka>` z ścieżkami względem katalogu kodu i `/`), pobiera `SUMY.txt` oraz pliki platformy
//! z wydania `rdzen-<skrót12>`, sprawdza obie sumy przed jakimkolwiek zapisem i kładzie atomowo:
//! - binarkę do `app/bin/jarvo` (Windows `jarvo.exe`),
//! - moduł wtyczek Hermesa do `app/jarvo/jarvo_rdzen.abi3.so` (Windows `jarvo_rdzen.pyd`),
//! - znacznik `app/jarvo/jarvo_rdzen.skrot` z pełnym skrótem i platformą.
//!
//! Nazwy plików wydania są takie jak w `.github/workflows/rdzen.yml`: `jarvo-<platforma>[.exe]`,
//! `jarvo_rdzen-<platforma>.<so|pyd>` i `SUMY.txt`. Domyślnie pliki idą z GitHuba przez HTTPS; `JARVO_RDZEN_WYDANIA`
//! zmienia bazę wydań jak w `scripts/rdzen.py` (próby mogą podać lokalny `http://127.0.0.1:…` albo
//! `http://localhost:…`), a `JARVO_TOKEN` pozwala pobrać wydanie z prywatnej kopii przez API GitHuba. Klucz idzie
//! wyłącznie w nagłówku do `api.github.com` i nigdy nie trafia do komunikatu błędu.
//!
//! Zapis jest transakcyjny: oba pliki są najpierw pobrane i sprawdzone w pamięci, potem powstają pliki tymczasowe,
//! a dopiero na końcu następuje podmiana celów; przy błędzie wcześniejsze cele wracają do poprzedniej treści, a
//! pliki tymczasowe i nowo utworzone katalogi znikają. Dowiązania w celach (i w źródle `rust/`) są odrzucane, a
//! pliki poświadczeń nigdy nie są otwierane.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Duration;

use serde_json::Value;

use jarvo_rdzen::Blad;
use jarvo_rdzen::aktualizacja::BladAkt;
use jarvo_rdzen::fundament::siec;
use jarvo_rdzen::fundament::skrot as fundament_skrot;
use jarvo_rdzen::fundament::tekst;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sciezki;
use jarvo_rdzen::system;

const REPO_GH: &str = "jarojarojaro-jaro/JARVO";
const API: &str = "https://api.github.com";
const WYDANIA: &str = "https://github.com/jarojarojaro-jaro/JARVO/releases/download";
const SUMY: &str = "SUMY.txt";
const PROBY: usize = 3;
const CZAS_S: u64 = 60;

static LICZNIK_TYMCZASOWY: AtomicU64 = AtomicU64::new(0);

/// Zmienne wydania odczytane z procesu. Klucza nie wypisujemy nigdzie i nie przenosimy do komunikatów.
struct SrodowiskoWydan {
    baza: Option<String>,
    klucz: Option<String>,
}

impl SrodowiskoWydan {
    fn z_procesu() -> Self {
        let baza = std::env::var_os("JARVO_RDZEN_WYDANIA")
            .and_then(|w| w.into_string().ok())
            .filter(|w| !w.is_empty());
        if baza.is_some() {
            return Self { baza, klucz: None };
        }
        let klucz = std::env::var_os("JARVO_TOKEN")
            .and_then(|w| w.into_string().ok())
            .filter(|w| !w.is_empty());
        Self { baza: None, klucz }
    }
}

/// Zapewnia binarkę `jarvo`, moduł wtyczek Hermesa i znacznik w katalogu kodu `app` z wydania `rdzen-<skrót12>`.
/// Zwraca ścieżkę binarki `app/bin/jarvo` (Windows `jarvo.exe`).
pub(crate) fn zapewnij(app: &Path) -> Result<PathBuf, BladAkt> {
    let srodowisko = SrodowiskoWydan::z_procesu();
    let klucz = srodowisko.klucz.clone();
    zapewnij_wewnetrznie(app, &srodowisko).map_err(|e| oczysc_blad(e, klucz.as_deref()))
}

fn zapewnij_wewnetrznie(app: &Path, srodowisko: &SrodowiskoWydan) -> Result<PathBuf, BladAkt> {
    sprawdz_app(app)?;
    let skrot_rust = skrot(app)?;
    let plat = sciezki::platforma(None, None)?;
    let wydanie = nazwa_wydania(&skrot_rust);
    let windows = plat.starts_with("windows");
    let cele = Cele {
        binarka: plik_binarki(app, windows),
        modul: plik_modulu(app, windows),
        znacznik: plik_skrotu(app),
    };
    sprawdz_cele(app, &cele)?;

    let nazwa_bin = nazwa_binarki(&plat);
    let nazwa_mod = nazwa_modulu(&plat);
    let nazwy = vec![SUMY.to_owned(), nazwa_mod.clone(), nazwa_bin.clone()];
    let adresy = adresy_wydania(&wydanie, &nazwy, srodowisko).map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    let accept = adresy.accept.as_deref();
    let klucz = adresy.klucz.as_deref();
    let adres_sum = adres(&adresy, SUMY)?;
    let sumy_dane = pobierz(adres_sum, &format!("{SUMY} wydania {wydanie}"), accept, klucz)
        .map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    let sumy_tekst =
        String::from_utf8(sumy_dane).map_err(|_| BladAkt::akt(format!("{SUMY} wydania {wydanie} nie jest w UTF-8")))?;
    let sumy = parsuj_sumy(&sumy_tekst).map_err(|e| BladAkt::akt(format!("{SUMY} wydania {wydanie}: {e}")))?;
    let suma_mod = suma_z_sumy(&sumy, &nazwa_mod, &wydanie).map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    let suma_bin = suma_z_sumy(&sumy, &nazwa_bin, &wydanie).map_err(|e| z_wydania_err(e, &wydanie, &plat))?;

    let znacznik = format!("{skrot_rust}\n{plat}\n").into_bytes();
    if pliki_juz_gotowe(&cele, &suma_bin, &suma_mod, &znacznik) {
        return Ok(cele.binarka);
    }

    let adres_mod = adres(&adresy, &nazwa_mod)?;
    let dane_mod = pobierz(adres_mod, &format!("{nazwa_mod} z wydania {wydanie}"), accept, klucz)
        .map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    sprawdz_sume(&dane_mod, &suma_mod, &nazwa_mod, &wydanie)?;

    let adres_bin = adres(&adresy, &nazwa_bin)?;
    let dane_bin = pobierz(adres_bin, &format!("{nazwa_bin} z wydania {wydanie}"), accept, klucz)
        .map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    sprawdz_sume(&dane_bin, &suma_bin, &nazwa_bin, &wydanie)?;

    sprawdz_app(app)?;
    sprawdz_cele(app, &cele)?;
    zainstaluj(app, &cele, dane_mod, dane_bin, znacznik)?;
    Ok(cele.binarka)
}

// --------------------------------------------------------------------------- nazwy i platforma

fn nazwa_wydania(skrot_rust: &str) -> String {
    format!("rdzen-{}", skrot_rust.chars().take(12).collect::<String>())
}

fn nazwa_binarki(plat: &str) -> String {
    format!("jarvo-{plat}{}", if plat.starts_with("windows") { ".exe" } else { "" })
}

fn nazwa_modulu(plat: &str) -> String {
    let rozszerzenie = if plat.starts_with("windows") { ".pyd" } else { ".so" };
    format!("jarvo_rdzen-{plat}{rozszerzenie}")
}

fn plik_binarki(app: &Path, windows: bool) -> PathBuf {
    app.join("bin").join(if windows { "jarvo.exe" } else { "jarvo" })
}

fn plik_modulu(app: &Path, windows: bool) -> PathBuf {
    app.join("jarvo").join(if windows {
        "jarvo_rdzen.pyd"
    } else {
        "jarvo_rdzen.abi3.so"
    })
}

fn plik_skrotu(app: &Path) -> PathBuf {
    app.join("jarvo").join("jarvo_rdzen.skrot")
}

struct Cele {
    binarka: PathBuf,
    modul: PathBuf,
    znacznik: PathBuf,
}

// --------------------------------------------------------------------------- skrót treści rust/

fn skrot(app: &Path) -> Result<String, BladAkt> {
    let pliki = pliki_rust(app)?;
    let mut bufor = Vec::new();
    let mut przerwanie = || Ok::<(), io::Error>(());
    for rel in pliki {
        sprawdz_sciezke_zrodla(&rel)?;
        let pelna = sciezka_z_rel(app, &rel)?;
        sprawdz_plik_zrodla(&pelna, &rel)?;
        let hex = fundament_skrot::plik_hex(&pelna, &mut przerwanie).map_err(BladAkt::Blad)?;
        bufor.extend_from_slice(format!("{hex}  {rel}\n").as_bytes());
    }
    Ok(fundament_skrot::sha256_hex(&bufor))
}

fn pliki_rust(app: &Path) -> Result<Vec<String>, BladAkt> {
    let rust = app.join("rust");
    let meta = match fs::symlink_metadata(&rust) {
        Ok(m) => m,
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            return Err(BladAkt::akt(format!(
                "{} nie ma katalogu rust/: to nie jest drzewo Jarva z modułem natywnym",
                app.display()
            )));
        }
        Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &rust))),
    };
    if przenosne::jest_dowiazaniem(&rust) {
        return Err(BladAkt::akt(format!(
            "{} jest dowiązaniem: odmawiam czytania rust/",
            rust.display()
        )));
    }
    if !meta.is_dir() {
        return Err(BladAkt::akt(format!(
            "{} nie ma katalogu rust/: to nie jest drzewo Jarva z modułem natywnym",
            app.display()
        )));
    }
    if let Some(lista) = pliki_z_gita(app)? {
        return Ok(lista);
    }
    let mut wynik = Vec::new();
    zbierz_pliki_rust(&rust, &rust, app, &mut wynik)?;
    wynik.sort();
    Ok(wynik)
}

/// `git ls-files -z -- rust` jak w `scripts/rdzen.py`, gdy drzewo jest checkoutem z `.git`; inaczej `None`.
fn pliki_z_gita(app: &Path) -> Result<Option<Vec<String>>, BladAkt> {
    if fs::metadata(app.join(".git")).is_err() {
        return Ok(None);
    }
    let Some(git) = system::ktory(OsStr::new("git"), None) else {
        return Ok(None);
    };
    let wyjscie = match std::process::Command::new(&git)
        .arg("-C")
        .arg(app)
        .arg("ls-files")
        .arg("-z")
        .arg("--")
        .arg("rust")
        .stdin(std::process::Stdio::null())
        .output()
    {
        Ok(w) => w,
        Err(_) => return Ok(None),
    };
    if !wyjscie.status.success() {
        return Ok(None);
    }
    let tekst =
        String::from_utf8(wyjscie.stdout).map_err(|_| BladAkt::akt("git ls-files: ścieżki w rust/ nie są w UTF-8"))?;
    let mut wynik = Vec::new();
    for rel in tekst.split('\0').filter(|p| !p.is_empty()) {
        sprawdz_sciezke_zrodla(rel)?;
        let pelna = sciezka_z_rel(app, rel)?;
        match fs::symlink_metadata(&pelna) {
            Ok(meta) => {
                if przenosne::jest_dowiazaniem(&pelna) {
                    return Err(BladAkt::akt(format!("dowiązanie w rust/: {rel}: odmawiam czytania")));
                }
                if meta.is_file() {
                    sprawdz_plik_zrodla(&pelna, rel)?;
                    wynik.push(rel.to_owned());
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &pelna))),
        }
    }
    wynik.sort();
    Ok(Some(wynik))
}

fn zbierz_pliki_rust(katalog: &Path, korzen: &Path, app: &Path, wynik: &mut Vec<String>) -> Result<(), BladAkt> {
    let mut wpisy = Vec::new();
    for wpis in fs::read_dir(katalog).map_err(|e| BladAkt::Blad(Blad::systemu(e, katalog)))? {
        wpisy.push(wpis.map_err(|e| BladAkt::Blad(Blad::systemu(e, katalog)))?);
    }
    wpisy.sort_by_key(|w| w.file_name());
    for wpis in wpisy {
        let p = wpis.path();
        let nazwa = wpis.file_name();
        let rel = wzgledna_posix(app, &p)?;
        sprawdz_sciezke_zrodla(&rel)?;
        let meta = fs::symlink_metadata(&p).map_err(|e| BladAkt::Blad(Blad::systemu(e, &p)))?;
        if katalog == korzen && nazwa == OsStr::new("target") {
            let katalogowy = meta.is_dir()
                || (meta.file_type().is_symlink() && fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false));
            if katalogowy {
                continue;
            }
        }
        if meta.file_type().is_symlink() || przenosne::jest_dowiazaniem(&p) {
            return Err(BladAkt::akt(format!("dowiązanie w rust/: {rel}: odmawiam czytania")));
        }
        if meta.is_dir() {
            zbierz_pliki_rust(&p, korzen, app, wynik)?;
        } else if meta.is_file() {
            sprawdz_plik_zrodla(&p, &rel)?;
            wynik.push(rel);
        } else {
            return Err(BladAkt::akt(format!(
                "niedozwolona ścieżka w rust/: {rel} (to nie zwykły plik)"
            )));
        }
    }
    Ok(())
}

fn sciezka_z_rel(app: &Path, rel: &str) -> Result<PathBuf, BladAkt> {
    sprawdz_sciezke_zrodla(rel)?;
    let mut p = app.to_path_buf();
    for cz in rel.split('/') {
        p.push(cz);
    }
    Ok(p)
}

fn wzgledna_posix(app: &Path, p: &Path) -> Result<String, BladAkt> {
    let rel = p
        .strip_prefix(app)
        .map_err(|_| BladAkt::akt(format!("niedozwolona ścieżka poza katalogiem kodu: {}", p.display())))?;
    let mut czesci = Vec::new();
    for komponent in rel.components() {
        match komponent {
            Component::Normal(s) => {
                let s = s
                    .to_str()
                    .ok_or_else(|| BladAkt::akt(format!("niedozwolona ścieżka (nie UTF-8): {}", p.display())))?;
                if !bezpieczny_element(s) {
                    return Err(BladAkt::akt(format!("niedozwolona ścieżka: {}", p.display())));
                }
                czesci.push(s);
            }
            _ => return Err(BladAkt::akt(format!("niedozwolona ścieżka: {}", p.display()))),
        }
    }
    if czesci.is_empty() {
        return Err(BladAkt::akt(format!("niedozwolona ścieżka: {}", p.display())));
    }
    Ok(czesci.join("/"))
}

fn bezpieczny_element(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.contains('\0')
        && !s.contains('/')
        && !s.contains('\\')
        && !s.contains(':')
}

fn sprawdz_sciezke_zrodla(rel: &str) -> Result<(), BladAkt> {
    if !rel.starts_with("rust/") || rel.len() == "rust/".len() {
        return Err(BladAkt::akt(format!("niedozwolona ścieżka w rust/: {rel}")));
    }
    if rel.split('/').any(|cz| !bezpieczny_element(cz)) {
        return Err(BladAkt::akt(format!("niedozwolona ścieżka w rust/: {rel}")));
    }
    if czy_zakazana_sciezka(Path::new(rel)) {
        return Err(BladAkt::akt(format!(
            "odmawiam: {rel} to plik albo katalog poświadczeń (nie czytam takich ścieżek)"
        )));
    }
    Ok(())
}

fn sprawdz_plik_zrodla(pelna: &Path, rel: &str) -> Result<(), BladAkt> {
    sprawdz_sciezke_zrodla(rel)?;
    let meta = fs::symlink_metadata(pelna).map_err(|e| BladAkt::Blad(Blad::systemu(e, pelna)))?;
    if przenosne::jest_dowiazaniem(pelna) || meta.file_type().is_symlink() {
        return Err(BladAkt::akt(format!("dowiązanie w rust/: {rel}: odmawiam czytania")));
    }
    if !meta.is_file() {
        return Err(BladAkt::akt(format!(
            "niedozwolona ścieżka w rust/: {rel} (to nie zwykły plik)"
        )));
    }
    Ok(())
}

/// Jawne ścieżki i nazwy plików poświadczeń z zasad pracy (także podkatalogi zagnieżdżone w drzewie kodu).
fn czy_zakazana_sciezka(p: &Path) -> bool {
    let czesci: Vec<String> = p
        .components()
        .filter_map(|c| match c {
            Component::Normal(s) => Some(s.to_string_lossy().to_lowercase()),
            _ => None,
        })
        .collect();
    for (i, c) in czesci.iter().enumerate() {
        if czy_zakazana_nazwa(c) {
            return true;
        }
        if matches!(
            c.as_str(),
            ".ssh" | ".secrets" | "deploy3" | ".agy-konta" | ".phoneuse" | ".android" | ".vnc" | "keystore"
        ) {
            return true;
        }
        if c == ".config" && czesci.get(i + 1).map(String::as_str) == Some("gh") {
            return true;
        }
        if c == "jarvo" && czesci.get(i + 1).map(String::as_str) == Some("konfig") {
            return true;
        }
    }
    false
}

fn czy_zakazana_nazwa(nazwa: &str) -> bool {
    let n = nazwa.to_lowercase();
    n == ".env"
        || n == "env"
        || n.ends_with(".env")
        || n.ends_with(".token")
        || n == "auth.json"
        || n == "state.db"
        || n.starts_with("state.db-")
        || n == "body_token"
        || n == "adbkey"
        || n.contains("keystore")
        || n.contains("credential")
}

// --------------------------------------------------------------------------- cele i ich ochrona

fn sprawdz_app(app: &Path) -> Result<(), BladAkt> {
    if app.as_os_str().is_empty() {
        return Err(BladAkt::akt("niedozwolona ścieżka aplikacji: pusta"));
    }
    if app.to_string_lossy().contains('\0') || app.components().any(|c| matches!(c, Component::ParentDir)) {
        return Err(BladAkt::akt(format!(
            "niedozwolona ścieżka aplikacji: {}",
            app.display()
        )));
    }
    if czy_zakazana_sciezka(app) {
        return Err(BladAkt::akt(format!(
            "odmawiam: {} to niedozwolona ścieżka (poświadczenia)",
            app.display()
        )));
    }
    let meta = fs::symlink_metadata(app).map_err(|e| BladAkt::Blad(Blad::systemu(e, app)))?;
    if przenosne::jest_dowiazaniem(app) || meta.file_type().is_symlink() {
        return Err(BladAkt::akt(format!(
            "{} jest dowiązaniem: odmawiam zapisu tam",
            app.display()
        )));
    }
    if !meta.is_dir() {
        return Err(BladAkt::akt(format!(
            "{} nie jest katalogiem kodu: odmawiam",
            app.display()
        )));
    }
    Ok(())
}

fn sprawdz_cele(app: &Path, cele: &Cele) -> Result<(), BladAkt> {
    for katalog in [app.join("jarvo"), app.join("bin")] {
        match fs::symlink_metadata(&katalog) {
            Ok(meta) => {
                if przenosne::jest_dowiazaniem(&katalog) || meta.file_type().is_symlink() {
                    return Err(BladAkt::akt(format!(
                        "{} jest dowiązaniem: odmawiam zapisu tam",
                        katalog.display()
                    )));
                }
                if !meta.is_dir() {
                    return Err(BladAkt::akt(format!(
                        "{} nie jest katalogiem: odmawiam zapisu tam",
                        katalog.display()
                    )));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &katalog))),
        }
    }
    for p in [&cele.modul, &cele.binarka, &cele.znacznik] {
        match fs::symlink_metadata(p) {
            Ok(meta) => {
                if przenosne::jest_dowiazaniem(p) || meta.file_type().is_symlink() {
                    return Err(BladAkt::akt(format!(
                        "{} jest dowiązaniem: odmawiam zapisu tam",
                        p.display()
                    )));
                }
                if !meta.is_file() {
                    return Err(BladAkt::akt(format!(
                        "{} nie jest zwykłym plikiem: odmawiam zapisu tam",
                        p.display()
                    )));
                }
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, p))),
        }
    }
    Ok(())
}

#[cfg(unix)]
fn plik_wykonywalny(p: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    fs::metadata(p)
        .map(|m| m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

#[cfg(not(unix))]
fn plik_wykonywalny(_p: &Path) -> bool {
    true
}

fn pliki_juz_gotowe(cele: &Cele, suma_bin: &str, suma_mod: &str, znacznik: &[u8]) -> bool {
    for p in [&cele.binarka, &cele.modul, &cele.znacznik] {
        match fs::symlink_metadata(p) {
            Ok(meta) if !przenosne::jest_dowiazaniem(p) && !meta.file_type().is_symlink() && meta.is_file() => {}
            _ => return false,
        }
    }
    if !plik_wykonywalny(&cele.binarka) || !plik_wykonywalny(&cele.modul) {
        return false;
    }
    let Ok(meta_znacznika) = fs::symlink_metadata(&cele.znacznik) else {
        return false;
    };
    if meta_znacznika.len() != znacznik.len() as u64 {
        return false;
    }
    let mut przerwanie = || Ok::<(), io::Error>(());
    let Ok(hex_bin) = fundament_skrot::plik_hex(&cele.binarka, &mut przerwanie) else {
        return false;
    };
    if hex_bin != suma_bin {
        return false;
    }
    let Ok(hex_mod) = fundament_skrot::plik_hex(&cele.modul, &mut przerwanie) else {
        return false;
    };
    if hex_mod != suma_mod {
        return false;
    }
    match przenosne::czytaj(&cele.znacznik, 20) {
        Ok(dane) => dane == znacznik,
        Err(_) => false,
    }
}

fn sprawdz_sume(dane: &[u8], oczekiwana: &str, nazwa: &str, wydanie: &str) -> Result<(), BladAkt> {
    let suma = fundament_skrot::sha256_hex(dane);
    if suma != oczekiwana {
        let plik_krotko: String = suma.chars().take(16).collect();
        let sumy_krotko: String = oczekiwana.chars().take(16).collect();
        return Err(BladAkt::akt(format!(
            "suma {nazwa} z wydania {wydanie} się nie zgadza (plik {plik_krotko}…, {SUMY} {sumy_krotko}…): nic nie \
             zapisano. Spróbuj jeszcze raz."
        )));
    }
    Ok(())
}

// --------------------------------------------------------------------------- transakcyjny zapis

struct Sprzatanie {
    tymczasowe: Vec<PathBuf>,
    katalogi: Vec<PathBuf>,
    sprzataj: bool,
}

impl Sprzatanie {
    fn nowe() -> Self {
        Self {
            tymczasowe: Vec::new(),
            katalogi: Vec::new(),
            sprzataj: true,
        }
    }
}

impl Drop for Sprzatanie {
    fn drop(&mut self) {
        if !self.sprzataj {
            return;
        }
        for p in self.tymczasowe.drain(..).rev() {
            let _ = przenosne::usun_plik(&p);
        }
        for k in self.katalogi.drain(..).rev() {
            let _ = fs::remove_dir(&k);
        }
    }
}

#[cfg(unix)]
fn ustaw_tryb(plik: &File, tryb: u32) -> io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    plik.set_permissions(fs::Permissions::from_mode(tryb))
}

#[cfg(not(unix))]
fn ustaw_tryb(_plik: &File, _tryb: u32) -> io::Result<()> {
    Ok(())
}

#[cfg(unix)]
fn tryb_pliku(meta: &fs::Metadata) -> Option<u32> {
    use std::os::unix::fs::PermissionsExt;
    Some(meta.permissions().mode() & 0o777)
}

#[cfg(not(unix))]
fn tryb_pliku(_meta: &fs::Metadata) -> Option<u32> {
    None
}

fn utworz_katalog(p: &Path, sprzatanie: &mut Sprzatanie) -> Result<(), BladAkt> {
    match fs::symlink_metadata(p) {
        Ok(meta) => {
            if przenosne::jest_dowiazaniem(p) || meta.file_type().is_symlink() {
                return Err(BladAkt::akt(format!(
                    "{} jest dowiązaniem: odmawiam zapisu tam",
                    p.display()
                )));
            }
            if !meta.is_dir() {
                return Err(BladAkt::akt(format!(
                    "{} nie jest katalogiem: odmawiam zapisu tam",
                    p.display()
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(p) {
            Ok(()) => {
                if let Err(e) = przenosne::chron(p, Some(true)) {
                    let _ = fs::remove_dir(p);
                    return Err(BladAkt::Blad(e));
                }
                sprzatanie.katalogi.push(p.to_path_buf());
                Ok(())
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                let meta = fs::symlink_metadata(p).map_err(|e| BladAkt::Blad(Blad::systemu(e, p)))?;
                if przenosne::jest_dowiazaniem(p) || meta.file_type().is_symlink() || !meta.is_dir() {
                    return Err(BladAkt::akt(format!(
                        "{} nie jest katalogiem: odmawiam zapisu tam",
                        p.display()
                    )));
                }
                Ok(())
            }
            Err(e) => Err(BladAkt::Blad(Blad::systemu(e, p))),
        },
        Err(e) => Err(BladAkt::Blad(Blad::systemu(e, p))),
    }
}

fn utworz_tymczasowy(katalog: &Path, nazwa: &str, dane: &[u8], tryb: u32) -> Result<PathBuf, BladAkt> {
    for _ in 0..10_000 {
        let numer = LICZNIK_TYMCZASOWY.fetch_add(1, Ordering::Relaxed);
        let sciezka = katalog.join(format!(".{nazwa}.{}.{numer}.tmp", std::process::id()));
        let mut opcje = OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600).custom_flags(libc::O_NOFOLLOW);
        }
        let mut plik = match opcje.open(&sciezka) {
            Ok(f) => f,
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &sciezka))),
        };
        let wynik = (|| -> io::Result<()> {
            plik.write_all(dane)?;
            ustaw_tryb(&plik, tryb)?;
            plik.sync_all()
        })();
        drop(plik);
        if let Err(e) = wynik {
            let _ = przenosne::usun_plik(&sciezka);
            return Err(BladAkt::Blad(Blad::systemu(e, &sciezka)));
        }
        return Ok(sciezka);
    }
    Err(BladAkt::akt(format!(
        "nie utworzyłem pliku tymczasowego w {} (za dużo nazw)",
        katalog.display()
    )))
}

fn wczytaj_stary(cel: &Path) -> Result<Option<(Vec<u8>, Option<u32>)>, BladAkt> {
    match fs::symlink_metadata(cel) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(BladAkt::Blad(Blad::systemu(e, cel))),
        Ok(meta) => {
            if przenosne::jest_dowiazaniem(cel) || meta.file_type().is_symlink() {
                return Err(BladAkt::akt(format!(
                    "{} jest dowiązaniem: odmawiam zapisu tam",
                    cel.display()
                )));
            }
            if !meta.is_file() {
                return Err(BladAkt::akt(format!(
                    "{} nie jest zwykłym plikiem: odmawiam zapisu tam",
                    cel.display()
                )));
            }
            let dane = przenosne::czytaj(cel, 20).map_err(BladAkt::Blad)?;
            Ok(Some((dane, tryb_pliku(&meta))))
        }
    }
}

fn zamien_z_ponowieniem(z: &Path, na: &Path) -> Result<(), BladAkt> {
    let mut proba = 0u32;
    loop {
        match przenosne::zamien(z, na) {
            Ok(()) => return Ok(()),
            Err(e) if cfg!(windows) && system::odmowa_dostepu(&e) && proba < 20 => {
                proba += 1;
                std::thread::sleep(Duration::from_millis(50 * u64::from(proba)));
            }
            Err(e) => return Err(BladAkt::Blad(Blad::systemu2(e, z, na))),
        }
    }
}

fn przywroc(cel: &Path, stary: &Option<(Vec<u8>, Option<u32>)>) -> Result<(), BladAkt> {
    match stary {
        Some((dane, tryb)) => przenosne::zapisz_atomowo(cel, dane, *tryb, 20).map_err(BladAkt::Blad),
        None => match przenosne::usun_plik(cel) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(BladAkt::Blad(Blad::systemu(e, cel))),
        },
    }
}

fn zainstaluj(app: &Path, cele: &Cele, modul: Vec<u8>, binarka: Vec<u8>, znacznik: Vec<u8>) -> Result<(), BladAkt> {
    sprawdz_app(app)?;
    sprawdz_cele(app, cele)?;
    let mut sprzatanie = Sprzatanie::nowe();
    utworz_katalog(&app.join("jarvo"), &mut sprzatanie)?;
    utworz_katalog(&app.join("bin"), &mut sprzatanie)?;

    let pliki: Vec<(PathBuf, Vec<u8>, u32)> = vec![
        (cele.modul.clone(), modul, 0o755),
        (cele.binarka.clone(), binarka, 0o755),
        (cele.znacznik.clone(), znacznik, 0o644),
    ];
    let mut tymcz = Vec::with_capacity(pliki.len());
    for (cel, dane, tryb) in &pliki {
        let katalog = cel
            .parent()
            .ok_or_else(|| BladAkt::akt(format!("niedozwolona ścieżka celu: {}", cel.display())))?;
        let nazwa = cel
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or_else(|| BladAkt::akt(format!("niedozwolona nazwa celu: {}", cel.display())))?;
        let tmp = utworz_tymczasowy(katalog, nazwa, dane, *tryb)?;
        sprzatanie.tymczasowe.push(tmp.clone());
        tymcz.push(tmp);
    }

    let mut stare = Vec::with_capacity(pliki.len());
    for (cel, _, _) in &pliki {
        stare.push(wczytaj_stary(cel)?);
    }

    let mut zrobione = Vec::with_capacity(pliki.len());
    for i in 0..pliki.len() {
        match zamien_z_ponowieniem(&tymcz[i], &pliki[i].0) {
            Ok(()) => zrobione.push(i),
            Err(e) => {
                let mut bledy = Vec::new();
                for &j in zrobione.iter().rev() {
                    if let Err(er) = przywroc(&pliki[j].0, &stare[j]) {
                        bledy.push(er.tekst());
                    }
                }
                let mut tekst = format!("nie zapisałem {}: {}", pliki[i].0.display(), e.tekst());
                if !bledy.is_empty() {
                    tekst.push_str(&format!(" (nie udało się cofnąć: {})", bledy.join("; ")));
                }
                return Err(BladAkt::akt(tekst));
            }
        }
    }
    sprzatanie.sprzataj = false;
    Ok(())
}

// --------------------------------------------------------------------------- sieć i wydanie

enum BladPobrania {
    BrakWydania(String),
    Blad(String),
    Ponow(String),
}

struct AdresyWydania {
    pliki: HashMap<String, String>,
    accept: Option<String>,
    klucz: Option<String>,
}

fn adres<'a>(adresy: &'a AdresyWydania, nazwa: &str) -> Result<&'a str, BladAkt> {
    adresy
        .pliki
        .get(nazwa)
        .map(String::as_str)
        .ok_or_else(|| BladAkt::akt(format!("brak adresu pliku {nazwa} w wydaniu")))
}

fn adresy_wydania(
    wydanie: &str,
    nazwy: &[String],
    srodowisko: &SrodowiskoWydan,
) -> Result<AdresyWydania, BladPobrania> {
    if let Some(baza) = srodowisko.baza.as_deref().filter(|b| !b.is_empty()) {
        let baza = baza.trim_end_matches('/');
        let mut pliki = HashMap::new();
        for nazwa in nazwy {
            pliki.insert(nazwa.clone(), format!("{baza}/{wydanie}/{nazwa}"));
        }
        return Ok(AdresyWydania {
            pliki,
            accept: None,
            klucz: None,
        });
    }
    let Some(klucz) = srodowisko.klucz.as_deref().filter(|k| !k.is_empty()) else {
        let baza = WYDANIA.trim_end_matches('/');
        let mut pliki = HashMap::new();
        for nazwa in nazwy {
            pliki.insert(nazwa.clone(), format!("{baza}/{wydanie}/{nazwa}"));
        }
        return Ok(AdresyWydania {
            pliki,
            accept: None,
            klucz: None,
        });
    };
    let adres = format!("{API}/repos/{REPO_GH}/releases/tags/{wydanie}");
    let dane = pobierz(
        &adres,
        &format!("wydanie {wydanie}"),
        Some("application/vnd.github+json"),
        Some(klucz),
    )?;
    let wartosc: Value = serde_json::from_slice(&dane)
        .map_err(|e| BladPobrania::Blad(format!("wydanie {wydanie}: zły JSON z GitHuba ({e})")))?;
    let mut dostepne: HashMap<String, String> = HashMap::new();
    if let Some(lista) = wartosc.get("assets").and_then(Value::as_array) {
        for a in lista {
            let Some(nazwa) = a.get("name").and_then(Value::as_str) else {
                continue;
            };
            let Some(url) = a.get("url").and_then(Value::as_str) else {
                continue;
            };
            if !nazwa.is_empty() && !url.is_empty() {
                dostepne.insert(nazwa.to_owned(), url.to_owned());
            }
        }
    }
    let brak: Vec<String> = nazwy
        .iter()
        .filter(|n| !dostepne.contains_key(n.as_str()))
        .cloned()
        .collect();
    if !brak.is_empty() {
        return Err(BladPobrania::BrakWydania(format!(
            "wydanie {wydanie}: nie ma plików {}",
            brak.join(", ")
        )));
    }
    let mut pliki = HashMap::new();
    for nazwa in nazwy {
        pliki.insert(nazwa.clone(), dostepne[nazwa.as_str()].clone());
    }
    Ok(AdresyWydania {
        pliki,
        accept: Some("application/octet-stream".to_owned()),
        klucz: Some(klucz.to_owned()),
    })
}

fn skroc_adres(url: &str) -> String {
    let bez = url.split(['?', '#']).next().unwrap_or(url);
    if bez.chars().count() <= 200 {
        bez.to_owned()
    } else {
        format!("{}…", bez.chars().take(200).collect::<String>())
    }
}

fn sciezka_adresu_bezpieczna(reszta: &str) -> bool {
    let bez = reszta.split(['?', '#']).next().unwrap_or(reszta);
    let sciezka = bez.find('/').map_or("", |i| &bez[i..]);
    !sciezka.split('/').any(|cz| {
        let dol = cz.to_ascii_lowercase();
        cz == ".." || dol == "%2e%2e" || dol == ".%2e" || dol == "%2e."
    })
}

fn sprawdz_adres(url: &str) -> Result<(), String> {
    if url.is_empty() || url.bytes().any(|b| b <= 0x20 || b == 0x7f) {
        return Err(format!("tylko adresy https (dostałem {})", skroc_adres(url)));
    }
    if let Some(reszta) = url.strip_prefix("https://") {
        let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
        let authority = &reszta[..koniec];
        if authority.is_empty() || authority.contains('@') || authority.contains('\\') {
            return Err(format!("niedozwolony adres ({})", skroc_adres(url)));
        }
        if !sciezka_adresu_bezpieczna(reszta) {
            return Err(format!("niedozwolona ścieżka w adresie ({})", skroc_adres(url)));
        }
        return Ok(());
    }
    if let Some(reszta) = url.strip_prefix("http://") {
        let koniec = reszta.find(['/', '?', '#']).unwrap_or(reszta.len());
        let authority = &reszta[..koniec];
        if authority.contains('@') || authority.contains('\\') {
            return Err(format!("niedozwolony adres ({})", skroc_adres(url)));
        }
        let (host, port) = authority.rsplit_once(':').ok_or_else(|| {
            format!(
                "tylko adresy https (lokalny HTTP wymaga portu) (dostałem {})",
                skroc_adres(url)
            )
        })?;
        if !(host == "127.0.0.1" || host == "localhost") || port.is_empty() || !port.bytes().all(|b| b.is_ascii_digit())
        {
            return Err(format!(
                "tylko adresy https (lokalny HTTP tylko 127.0.0.1 albo localhost) (dostałem {})",
                skroc_adres(url)
            ));
        }
        if !sciezka_adresu_bezpieczna(reszta) {
            return Err(format!("niedozwolona ścieżka w adresie ({})", skroc_adres(url)));
        }
        return Ok(());
    }
    Err(format!("tylko adresy https (dostałem {})", skroc_adres(url)))
}

fn naglowki_do_wyslania(url: &str, accept: Option<&str>, klucz: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let mut naglowki = Vec::new();
    if let Some(a) = accept {
        naglowki.push(("Accept".to_owned(), a.to_owned()));
    }
    if let Some(k) = klucz
        && url.strip_prefix(API).is_some_and(|reszta| reszta.starts_with('/'))
    {
        if k.is_empty() || k.bytes().any(|b| b < 0x21 || b > 0x7e) {
            return Err("JARVO_TOKEN ma niedozwolone znaki".to_owned());
        }
        naglowki.push(("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned()));
        naglowki.push(("Authorization".to_owned(), format!("Bearer {k}")));
    }
    Ok(naglowki)
}

fn pobierz(url: &str, co: &str, accept: Option<&str>, klucz: Option<&str>) -> Result<Vec<u8>, BladPobrania> {
    sprawdz_adres(url).map_err(BladPobrania::Blad)?;
    for proba in 1..=PROBY {
        match pobierz_raz(url, co, accept, klucz) {
            Ok(dane) => return Ok(dane),
            Err(BladPobrania::BrakWydania(e)) => return Err(BladPobrania::BrakWydania(e)),
            Err(BladPobrania::Blad(e)) => return Err(BladPobrania::Blad(e)),
            Err(BladPobrania::Ponow(e)) => {
                if proba == PROBY {
                    return Err(BladPobrania::Blad(e));
                }
                std::thread::sleep(Duration::from_secs(2 * proba as u64));
            }
        }
    }
    unreachable!()
}

fn pobierz_raz(url: &str, co: &str, accept: Option<&str>, klucz: Option<&str>) -> Result<Vec<u8>, BladPobrania> {
    let naglowki = naglowki_do_wyslania(url, accept, klucz).map_err(BladPobrania::Blad)?;
    let opis = skroc_adres(url);
    if url.starts_with("http://") {
        let (kod, dane) = http_lokalny_get(url, &naglowki).map_err(|e| BladPobrania::Ponow(format!("{co}: {e}")))?;
        if kod == 404 {
            return Err(BladPobrania::BrakWydania(format!("{co}: nie ma go (HTTP 404, {opis})")));
        }
        if !(200..300).contains(&kod) {
            let tekst = format!("{co}: HTTP {kod} ({opis})");
            return Err(if kod >= 500 {
                BladPobrania::Ponow(tekst)
            } else {
                BladPobrania::Blad(tekst)
            });
        }
        return Ok(dane);
    }
    let klient = siec::Klient::z_limitem(Duration::from_secs(CZAS_S))
        .map_err(|e| BladPobrania::Blad(format!("{co}: nie udało się ustawić HTTPS ({e})")))?;
    let odp = match klient.odpowiedz(url, "jarvo-rdzen", &naglowki, 0) {
        Ok(o) => o,
        Err(e) => {
            if e == "niedozwolony adres docelowy" || e.contains("za wiele przekierowań") {
                return Err(BladPobrania::Blad(format!("{co}: {e} ({opis})")));
            }
            return Err(BladPobrania::Ponow(format!(
                "{co}: brak połączenia ({e}). Sprawdź sieć i spróbuj jeszcze raz."
            )));
        }
    };
    let kod = odp.status();
    if kod == 404 {
        return Err(BladPobrania::BrakWydania(format!("{co}: nie ma go (HTTP 404, {opis})")));
    }
    if !(200..300).contains(&kod) {
        let tekst = format!("{co}: HTTP {kod} ({opis})");
        return Err(if kod >= 500 {
            BladPobrania::Ponow(tekst)
        } else {
            BladPobrania::Blad(tekst)
        });
    }
    let mut czytnik = odp.into_reader();
    let mut dane = Vec::new();
    match czytnik.read_to_end(&mut dane) {
        Ok(_) => Ok(dane),
        Err(e) => Err(BladPobrania::Ponow(format!(
            "{co}: połączenie urwało się ({e}). Spróbuj jeszcze raz."
        ))),
    }
}

/// Minimalny klient HTTP/1.x wyłącznie dla jawnego lokalnego serwera prób (`127.0.0.1`/`localhost`).
fn http_lokalny_get(url: &str, naglowki: &[(String, String)]) -> Result<(u16, Vec<u8>), String> {
    let reszta = url
        .strip_prefix("http://")
        .ok_or_else(|| "niedozwolony adres docelowy".to_owned())?;
    let (authority, sciezka) = match reszta.find('/') {
        Some(i) => (&reszta[..i], &reszta[i..]),
        None => (reszta, "/"),
    };
    let (host, port_txt) = authority
        .rsplit_once(':')
        .ok_or_else(|| "tylko adresy https (lokalny HTTP wymaga portu)".to_owned())?;
    if !(host == "127.0.0.1" || host == "localhost") {
        return Err("niedozwolony adres docelowy".to_owned());
    }
    let port: u16 = port_txt
        .parse()
        .map_err(|_| "tylko adresy https (zły port lokalnego HTTP)".to_owned())?;
    let mut strumien = TcpStream::connect((host, port))
        .map_err(|e| format!("brak połączenia ({e}). Sprawdź sieć i spróbuj jeszcze raz."))?;
    let limit = Some(Duration::from_secs(CZAS_S));
    let _ = strumien.set_read_timeout(limit);
    let _ = strumien.set_write_timeout(limit);
    if sciezka.bytes().any(|b| b < 0x20 || b == 0x7f) {
        return Err("niedozwolona ścieżka w adresie".to_owned());
    }
    let mut zapytanie =
        format!("GET {sciezka} HTTP/1.1\r\nHost: {authority}\r\nUser-Agent: jarvo-rdzen\r\nConnection: close\r\n");
    for (nazwa, wartosc) in naglowki {
        if nazwa.bytes().any(|b| b < 0x20 || b == 0x7f || b == b':') || wartosc.bytes().any(|b| b < 0x20 || b == 0x7f) {
            return Err("niedozwolony nagłówek HTTP".to_owned());
        }
        zapytanie.push_str(&format!("{nazwa}: {wartosc}\r\n"));
    }
    zapytanie.push_str("\r\n");
    strumien
        .write_all(zapytanie.as_bytes())
        .map_err(|e| format!("połączenie urwało się ({e}). Spróbuj jeszcze raz."))?;
    let mut odp = Vec::new();
    strumien
        .read_to_end(&mut odp)
        .map_err(|e| format!("połączenie urwało się ({e}). Spróbuj jeszcze raz."))?;
    let (koniec, dlugosc_konca) = if let Some(i) = odp.windows(4).position(|w| w == b"\r\n\r\n") {
        (i, 4)
    } else if let Some(i) = odp.windows(2).position(|w| w == b"\n\n") {
        (i, 2)
    } else {
        return Err("połączenie urwało się (zła odpowiedź HTTP). Spróbuj jeszcze raz.".to_owned());
    };
    let naglowki_tekst = String::from_utf8_lossy(&odp[..koniec]);
    let mut linie = naglowki_tekst.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l));
    let status = linie.next().ok_or_else(|| "zła odpowiedź HTTP".to_owned())?;
    let mut czesci = status.split_whitespace();
    let wersja = czesci.next().unwrap_or("");
    if !wersja.starts_with("HTTP/") {
        return Err("zła odpowiedź HTTP".to_owned());
    }
    let kod: u16 = czesci
        .next()
        .and_then(|s| s.parse().ok())
        .ok_or_else(|| "zła odpowiedź HTTP".to_owned())?;
    let mut content_length: Option<usize> = None;
    let mut chunked = false;
    for linia in linie {
        if linia.is_empty() {
            continue;
        }
        let Some((nazwa, wartosc)) = linia.split_once(':') else {
            continue;
        };
        let nazwa = nazwa.trim().to_ascii_lowercase();
        let wartosc = wartosc.trim();
        if nazwa == "content-length" {
            content_length = Some(
                wartosc
                    .parse()
                    .map_err(|_| "zła odpowiedź HTTP (Content-Length)".to_owned())?,
            );
        } else if nazwa == "transfer-encoding" && wartosc.to_ascii_lowercase().contains("chunked") {
            chunked = true;
        }
    }
    let cialo = &odp[koniec + dlugosc_konca..];
    if chunked {
        return Ok((kod, dekoduj_chunked(cialo)?));
    }
    if let Some(dl) = content_length {
        if cialo.len() < dl {
            return Err("połączenie urwało się (krótsze ciało niż Content-Length). Spróbuj jeszcze raz.".to_owned());
        }
        return Ok((kod, cialo[..dl].to_vec()));
    }
    Ok((kod, cialo.to_vec()))
}

fn dekoduj_chunked(cialo: &[u8]) -> Result<Vec<u8>, String> {
    let mut wynik = Vec::new();
    let mut i = 0usize;
    loop {
        let koniec = cialo[i..]
            .windows(2)
            .position(|w| w == b"\r\n")
            .map(|p| i + p)
            .or_else(|| cialo[i..].iter().position(|&b| b == b'\n').map(|p| i + p))
            .ok_or_else(|| "połączenie urwało się (chunked). Spróbuj jeszcze raz.".to_owned())?;
        let linia = std::str::from_utf8(&cialo[i..koniec]).map_err(|_| "zła odpowiedź HTTP".to_owned())?;
        let rozmiar_txt = linia.split(';').next().unwrap_or("").trim();
        let rozmiar = usize::from_str_radix(rozmiar_txt, 16).map_err(|_| "zła odpowiedź HTTP".to_owned())?;
        i = if cialo.get(koniec) == Some(&b'\r') && cialo.get(koniec + 1) == Some(&b'\n') {
            koniec + 2
        } else {
            koniec + 1
        };
        if rozmiar == 0 {
            break;
        }
        let koniec_danych = i
            .checked_add(rozmiar)
            .ok_or_else(|| "zła odpowiedź HTTP (chunked)".to_owned())?;
        if koniec_danych > cialo.len() {
            return Err("połączenie urwało się (chunked). Spróbuj jeszcze raz.".to_owned());
        }
        wynik.extend_from_slice(&cialo[i..koniec_danych]);
        i = koniec_danych;
        if cialo[i..].starts_with(b"\r\n") {
            i += 2;
        } else if cialo[i..].starts_with(b"\n") {
            i += 1;
        } else {
            return Err("zła odpowiedź HTTP (chunked)".to_owned());
        }
    }
    Ok(wynik)
}

fn z_wydania_err(e: BladPobrania, wydanie: &str, plat: &str) -> BladAkt {
    match e {
        BladPobrania::BrakWydania(detail) => BladAkt::akt(format!(
            "brak wydania {wydanie} z binarką jarvo i modułem jarvo_rdzen dla {plat} ({detail}). Rada: poczekaj, aż \
             GitHub Actions (workflow rdzen) opublikuje wydanie {wydanie} (kilkanaście minut po pushu), i uruchom \
             polecenie jeszcze raz."
        )),
        BladPobrania::Blad(detail) | BladPobrania::Ponow(detail) => BladAkt::akt(detail),
    }
}

fn parsuj_sumy(tekst: &str) -> Result<HashMap<String, String>, String> {
    let mut sumy = HashMap::new();
    for wiersz in tekst::linie(tekst) {
        let czesci: Vec<&str> = wiersz.split_whitespace().collect();
        if czesci.len() != 2 {
            continue;
        }
        let nazwa = czesci[1].trim_start_matches('*');
        if !bezpieczna_nazwa_sumy(nazwa) {
            return Err(format!("niedozwolona nazwa pliku w SUMY.txt: {nazwa:?}"));
        }
        sumy.insert(nazwa.to_owned(), czesci[0].to_lowercase());
    }
    Ok(sumy)
}

fn bezpieczna_nazwa_sumy(nazwa: &str) -> bool {
    !nazwa.is_empty()
        && nazwa != "."
        && nazwa != ".."
        && !nazwa.contains('\0')
        && !nazwa.contains('/')
        && !nazwa.contains('\\')
        && !nazwa.contains(':')
        && !nazwa.chars().any(|c| c.is_control())
}

fn suma_z_sumy(sumy: &HashMap<String, String>, nazwa: &str, wydanie: &str) -> Result<String, BladPobrania> {
    let Some(suma) = sumy.get(nazwa) else {
        return Err(BladPobrania::BrakWydania(format!(
            "{SUMY} wydania {wydanie} nie ma pliku {nazwa}"
        )));
    };
    if suma.len() != 64 || !suma.bytes().all(|b| b.is_ascii_hexdigit()) {
        return Err(BladPobrania::Blad(format!(
            "suma {nazwa} z wydania {wydanie} w {SUMY} nie jest pełnym SHA-256: nic nie zapisano"
        )));
    }
    Ok(suma.clone())
}

fn bez_klucza(tekst: &str, klucz: Option<&str>) -> String {
    match klucz {
        Some(k) if !k.is_empty() => tekst.replace(k, "<ukryty>"),
        _ => tekst.to_owned(),
    }
}

fn oczysc_blad(e: BladAkt, klucz: Option<&str>) -> BladAkt {
    match e {
        BladAkt::Blad(b) => {
            let tekst = b.to_string();
            let nowy = bez_klucza(&tekst, klucz);
            if nowy == tekst {
                BladAkt::Blad(b)
            } else {
                BladAkt::akt(nowy)
            }
        }
        BladAkt::Przerwanie => BladAkt::Przerwanie,
        BladAkt::Wywolanie(mut w) => {
            w.tekst = bez_klucza(&w.tekst, klucz);
            if let Some(slad) = &mut w.slad {
                *slad = bez_klucza(slad, klucz);
            }
            BladAkt::Wywolanie(w)
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::collections::HashMap;
    use std::net::TcpListener;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::sync::{Arc, Mutex};
    use std::thread::JoinHandle;

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("jarvo-wydanie-test-{}-{numer}", std::process::id()));
            fs::create_dir_all(&p).expect("katalog testu");
            Katalog(p)
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn plat() -> String {
        sciezki::platforma(None, None).expect("platforma")
    }

    fn drzewo(app: &Path) {
        fs::create_dir_all(app.join("rust").join("jarvo-rdzen").join("src")).unwrap();
        fs::write(app.join("rust").join("Cargo.toml"), b"[workspace]\n").unwrap();
        fs::write(
            app.join("rust").join("jarvo-rdzen").join("src").join("lib.rs"),
            b"fn a() {}\n",
        )
        .unwrap();
        fs::write(app.join("rust").join(".gitignore"), b"/target/\n").unwrap();
        fs::create_dir_all(app.join("rust").join("target").join("release")).unwrap();
        fs::write(app.join("rust").join("target").join("release").join("smiec"), b"\0").unwrap();
        fs::create_dir_all(app.join("jarvo")).unwrap();
    }

    fn suma(dane: &[u8]) -> String {
        fundament_skrot::sha256_hex(dane)
    }

    fn wydanie_pliki(skrot_rust: &str, plat: &str, dane_bin: &[u8], dane_mod: &[u8]) -> HashMap<String, Vec<u8>> {
        let wydanie = nazwa_wydania(skrot_rust);
        let nazwa_bin = nazwa_binarki(plat);
        let nazwa_mod = nazwa_modulu(plat);
        let mut pliki = HashMap::new();
        pliki.insert(format!("/{wydanie}/{nazwa_bin}"), dane_bin.to_vec());
        pliki.insert(format!("/{wydanie}/{nazwa_mod}"), dane_mod.to_vec());
        let sumy = format!(
            "{}  {nazwa_mod}\r\n{}  *{nazwa_bin}\r\n",
            suma(dane_mod),
            suma(dane_bin)
        );
        pliki.insert(format!("/{wydanie}/{SUMY}"), sumy.into_bytes());
        pliki
    }

    struct Serwer {
        adres: String,
        stop: Arc<AtomicBool>,
        watek: Option<JoinHandle<()>>,
        zapytania: Arc<Mutex<Vec<String>>>,
    }

    impl Serwer {
        fn nowy(pliki: HashMap<String, Vec<u8>>) -> Self {
            let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
            gniazdo.set_nonblocking(true).unwrap();
            let adres = format!("http://127.0.0.1:{}", gniazdo.local_addr().unwrap().port());
            let stop = Arc::new(AtomicBool::new(false));
            let zapytania = Arc::new(Mutex::new(Vec::new()));
            let pliki = Arc::new(pliki);
            let s2 = Arc::clone(&stop);
            let z2 = Arc::clone(&zapytania);
            let watek = std::thread::spawn(move || {
                while !s2.load(Ordering::Relaxed) {
                    match gniazdo.accept() {
                        Ok((mut strumien, _)) => {
                            let mut zadanie = Vec::new();
                            let mut bufor = [0u8; 1024];
                            loop {
                                let n = match strumien.read(&mut bufor) {
                                    Ok(0) => break,
                                    Ok(n) => n,
                                    Err(_) => break,
                                };
                                zadanie.extend_from_slice(&bufor[..n]);
                                if zadanie.windows(4).any(|w| w == b"\r\n\r\n") {
                                    break;
                                }
                            }
                            let tekst = String::from_utf8_lossy(&zadanie);
                            let sciezka = tekst
                                .lines()
                                .next()
                                .and_then(|l| l.split_whitespace().nth(1))
                                .unwrap_or("/")
                                .to_owned();
                            z2.lock().unwrap().push(sciezka.clone());
                            let (status, dane) = match pliki.get(&sciezka) {
                                Some(d) => ("200 OK", d.clone()),
                                None => ("404 Not Found", Vec::new()),
                            };
                            let naglowki = format!(
                                "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                dane.len()
                            );
                            let _ = strumien.write_all(naglowki.as_bytes());
                            let _ = strumien.write_all(&dane);
                            let _ = strumien.flush();
                        }
                        Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                            std::thread::sleep(Duration::from_millis(5));
                        }
                        Err(_) => break,
                    }
                }
            });
            Serwer {
                adres,
                stop,
                watek: Some(watek),
                zapytania,
            }
        }

        fn adres(&self) -> &str {
            &self.adres
        }

        fn zapytania(&self) -> Vec<String> {
            self.zapytania.lock().unwrap().clone()
        }
    }

    impl Drop for Serwer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::Relaxed);
            if let Some(w) = self.watek.take() {
                let _ = w.join();
            }
        }
    }

    fn srodowisko(serwer: &Serwer) -> SrodowiskoWydan {
        SrodowiskoWydan {
            baza: Some(serwer.adres().to_owned()),
            klucz: None,
        }
    }

    #[test]
    fn skrot_liczy_posortowane_sciezki_z_ukosnikiem_i_pomija_target() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        let pliki = [
            (
                "rust/.gitignore",
                fs::read(app.join("rust").join(".gitignore")).unwrap(),
            ),
            (
                "rust/Cargo.toml",
                fs::read(app.join("rust").join("Cargo.toml")).unwrap(),
            ),
            (
                "rust/jarvo-rdzen/src/lib.rs",
                fs::read(app.join("rust").join("jarvo-rdzen").join("src").join("lib.rs")).unwrap(),
            ),
        ];
        let mut bufor = Vec::new();
        for (rel, dane) in &pliki {
            bufor.extend_from_slice(format!("{}  {rel}\n", suma(dane)).as_bytes());
        }
        assert_eq!(skrot(app).unwrap(), suma(&bufor));
    }

    #[test]
    fn skrot_odrzuca_plik_poswiadczen_i_dowiazanie() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        fs::write(app.join("rust").join(".env"), b"TAJNE=1\n").unwrap();
        let err = skrot(app).unwrap_err();
        assert!(err.tekst().contains("poświadczeń"), "{}", err.tekst());
        fs::remove_file(app.join("rust").join(".env")).unwrap();
        #[cfg(unix)]
        {
            let cel = t.sciezka().join("sekret");
            fs::write(&cel, b"s").unwrap();
            std::os::unix::fs::symlink(&cel, app.join("rust").join("link")).unwrap();
            let err = skrot(app).unwrap_err();
            assert!(err.tekst().contains("dowiązanie"), "{}", err.tekst());
        }
    }

    #[test]
    fn skrot_z_gita_pomija_niesledzone_pliki() {
        if system::ktory(OsStr::new("git"), None).is_none() {
            return;
        }
        let t = Katalog::nowy();
        let app = t.sciezka().join("kod");
        drzewo(&app);
        let git = |args: &[&str]| {
            let status = std::process::Command::new("git")
                .arg("-C")
                .arg(&app)
                .args(["-c", "user.name=t", "-c", "user.email=t@example.invalid"])
                .args(args)
                .status()
                .unwrap();
            assert!(status.success());
        };
        git(&["init", "-q"]);
        git(&["add", "-A"]);
        git(&["commit", "-q", "-m", "a"]);
        let pierwszy = skrot(&app).unwrap();
        fs::write(app.join("rust").join("nieśledzony.rs"), b"x\n").unwrap();
        assert_eq!(skrot(&app).unwrap(), pierwszy);
    }

    #[test]
    fn zapewnij_pobiera_binarke_modul_i_znacznik() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let dane_bin = b"binarka-test";
        let dane_mod = b"modul-test";
        let serwer = Serwer::nowy(wydanie_pliki(&skrot_rust, &plat, dane_bin, dane_mod));
        let env = srodowisko(&serwer);
        let wynik = zapewnij_wewnetrznie(app, &env).unwrap();
        let windows = plat.starts_with("windows");
        let bin = plik_binarki(app, windows);
        let modul = plik_modulu(app, windows);
        assert_eq!(wynik, bin);
        assert_eq!(fs::read(&bin).unwrap(), dane_bin);
        assert_eq!(fs::read(&modul).unwrap(), dane_mod);
        assert_eq!(
            fs::read(plik_skrotu(app)).unwrap(),
            format!("{skrot_rust}\n{plat}\n").into_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&bin).unwrap().permissions().mode() & 0o777, 0o755);
            assert_eq!(fs::metadata(&modul).unwrap().permissions().mode() & 0o777, 0o755);
            assert_eq!(
                fs::metadata(plik_skrotu(app)).unwrap().permissions().mode() & 0o777,
                0o644
            );
        }
        for katalog in [app.join("jarvo"), app.join("bin")] {
            for wpis in fs::read_dir(katalog).unwrap() {
                let nazwa = wpis.unwrap().file_name().to_string_lossy().into_owned();
                assert!(!nazwa.ends_with(".tmp"), "{nazwa}");
            }
        }
    }

    #[test]
    fn zapewnij_jest_idempotentne_gdy_pliki_i_sumy_sie_zgadzaja() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let dane_bin = b"binarka-test";
        let dane_mod = b"modul-test";
        let serwer = Serwer::nowy(wydanie_pliki(&skrot_rust, &plat, dane_bin, dane_mod));
        let env = srodowisko(&serwer);
        assert!(zapewnij_wewnetrznie(app, &env).is_ok());
        let wydanie = nazwa_wydania(&skrot_rust);
        let sumy = format!(
            "{}  {}\n{}  {}\n",
            suma(dane_mod),
            nazwa_modulu(&plat),
            suma(dane_bin),
            nazwa_binarki(&plat)
        );
        let tylko_sumy = HashMap::from([(format!("/{wydanie}/{SUMY}"), sumy.into_bytes())]);
        let drugi = Serwer::nowy(tylko_sumy);
        let env2 = srodowisko(&drugi);
        assert!(zapewnij_wewnetrznie(app, &env2).is_ok());
        let zap = drugi.zapytania();
        assert_eq!(zap.len(), 1, "{zap:?}");
        assert!(zap[0].ends_with(SUMY), "{zap:?}");
    }

    #[test]
    fn zapewnij_odmawia_przy_braku_lub_zlej_sumie_i_nic_nie_zapisuje() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let wydanie = nazwa_wydania(&skrot_rust);
        let nazwa_bin = nazwa_binarki(&plat);
        let nazwa_mod = nazwa_modulu(&plat);
        let dane_bin = b"binarka";
        let dane_mod = b"modul";
        let mut pliki = wydanie_pliki(&skrot_rust, &plat, dane_bin, dane_mod);
        pliki.insert(
            format!("/{wydanie}/{SUMY}"),
            format!("{}  {nazwa_mod}\n", suma(dane_mod)).into_bytes(),
        );
        let serwer = Serwer::nowy(pliki);
        let env = srodowisko(&serwer);
        let err = zapewnij_wewnetrznie(app, &env).unwrap_err();
        assert!(err.tekst().contains("brak wydania"), "{}", err.tekst());
        assert!(err.tekst().contains(&nazwa_bin), "{}", err.tekst());
        assert!(!plik_binarki(app, plat.starts_with("windows")).exists());
        assert!(!plik_modulu(app, plat.starts_with("windows")).exists());
        assert!(!plik_skrotu(app).exists());

        let mut pliki = wydanie_pliki(&skrot_rust, &plat, dane_bin, dane_mod);
        pliki.insert(
            format!("/{wydanie}/{SUMY}"),
            format!("{}  {nazwa_mod}\n{}  {nazwa_bin}\n", suma(dane_mod), "0".repeat(64)).into_bytes(),
        );
        let serwer = Serwer::nowy(pliki);
        let env = srodowisko(&serwer);
        let err = zapewnij_wewnetrznie(app, &env).unwrap_err();
        assert!(err.tekst().contains("suma"), "{}", err.tekst());
        assert!(err.tekst().contains(&nazwa_bin), "{}", err.tekst());
        assert!(!plik_binarki(app, plat.starts_with("windows")).exists());
        assert!(!plik_modulu(app, plat.starts_with("windows")).exists());
        assert!(!plik_skrotu(app).exists());
    }

    #[test]
    fn zapewnij_odmawia_dowiazania_w_celu() {
        #[cfg(unix)]
        {
            let t = Katalog::nowy();
            let app = t.sciezka().join("app");
            fs::create_dir_all(&app).unwrap();
            drzewo(&app);
            let zewnatrz = t.sciezka().join("zewnatrz");
            fs::create_dir_all(&zewnatrz).unwrap();
            std::os::unix::fs::symlink(&zewnatrz, app.join("bin")).unwrap();
            let plat = plat();
            let skrot_rust = skrot(&app).unwrap();
            let serwer = Serwer::nowy(wydanie_pliki(&skrot_rust, &plat, b"bin", b"mod"));
            let env = srodowisko(&serwer);
            let err = zapewnij_wewnetrznie(&app, &env).unwrap_err();
            assert!(err.tekst().contains("dowiązanie"), "{}", err.tekst());
            assert!(!zewnatrz.join("jarvo").exists());
            assert!(!app.join("jarvo").join("jarvo_rdzen.abi3.so").exists());
        }
    }

    #[test]
    fn zapewnij_odrzuca_niedozwolony_adres_i_nie_ujawnia_klucza() {
        assert!(sprawdz_adres("http://example.com/a").is_err());
        assert!(sprawdz_adres("file:///tmp/a").is_err());
        assert!(sprawdz_adres("https://user:haslo@example.com/a").is_err());
        assert!(sprawdz_adres("https://example.com/a/../b").is_err());
        assert!(sprawdz_adres("https://github.com/jarojarojaro-jaro/JARVO/releases/download").is_ok());
        assert!(sprawdz_adres("http://127.0.0.1:8080/rdzen-a/SUMY.txt").is_ok());
        assert!(sprawdz_adres("http://localhost:8080/rdzen-a/SUMY.txt").is_ok());

        let t = Katalog::nowy();
        let app = t.sciezka();
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let serwer = Serwer::nowy(wydanie_pliki(&skrot_rust, &plat, b"bin", b"mod"));
        let env = SrodowiskoWydan {
            baza: Some(serwer.adres().to_owned()),
            klucz: Some("sekret123".to_owned()),
        };
        // Przy lokalnej bazie klucz nie jest wysyłany i nie trafia do komunikatu błędu.
        let mut pliki = HashMap::new();
        pliki.insert(format!("/{}/{}", nazwa_wydania(&skrot_rust), SUMY), b"zle".to_vec());
        let serwer2 = Serwer::nowy(pliki);
        let env2 = SrodowiskoWydan {
            baza: Some(serwer2.adres().to_owned()),
            klucz: Some("sekret123".to_owned()),
        };
        let _ = zapewnij_wewnetrznie(app, &env);
        let err = zapewnij_wewnetrznie(app, &env2).unwrap_err();
        assert!(!err.tekst().contains("sekret123"), "{}", err.tekst());
    }

    #[test]
    fn parsuj_sumy_obsluguje_gwiazdke_i_crlf_i_odrzuca_sciezki() {
        let sumy = parsuj_sumy(&format!(
            "{}  *a\r\n{}  b\r\n{}\tc\r\nzly wiersz z trzema polami\r\n",
            "a".repeat(64),
            "b".repeat(64),
            "c".repeat(64)
        ))
        .unwrap();
        assert_eq!(sumy.get("a").unwrap(), &"a".repeat(64));
        assert_eq!(sumy.get("b").unwrap(), &"b".repeat(64));
        assert_eq!(sumy.get("c").unwrap(), &"c".repeat(64));
        assert!(parsuj_sumy(&format!("{}  ../a\n", "a".repeat(64))).is_err());
    }

    #[test]
    fn nazwy_platform() {
        assert_eq!(nazwa_binarki("linux-x64"), "jarvo-linux-x64");
        assert_eq!(nazwa_modulu("linux-x64"), "jarvo_rdzen-linux-x64.so");
        assert_eq!(nazwa_binarki("windows-arm64"), "jarvo-windows-arm64.exe");
        assert_eq!(nazwa_modulu("windows-arm64"), "jarvo_rdzen-windows-arm64.pyd");
        assert_eq!(nazwa_wydania(&"a".repeat(64)), format!("rdzen-{}", "a".repeat(12)));
    }
}
