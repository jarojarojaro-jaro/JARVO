//! Dostawa natywnej binarki `jarvo` i modułu wtyczek Hermesa z wydania `rdzen-<skrót12>`.
//!
//! Kod pobrany z codeload nie ma ani binarki `jarvo`, ani modułu `jarvo_rdzen`. Przed instalatorem nowej wersji
//! `zapewnij` liczy skrót treści `rust/` (ten sam algorytm co `scripts/rdzen.py`: SHA-256 posortowanej listy
//! `<sha256 pliku>  <ścieżka>` ze ścieżkami względem katalogu kodu i `/`), pobiera `SUMY.txt` oraz pliki platformy
//! z wydania `rdzen-<skrót12>`, sprawdza wszystkie sumy przed jakimkolwiek zapisem i kładzie atomowo:
//! - moduł wtyczek Hermesa do `app/jarvo/jarvo_rdzen.abi3.so` (Windows `jarvo_rdzen.pyd`),
//! - sterowanie przeglądarką do `app/jarvo/jarvo-komputer` (Windows `jarvo-komputer.exe`),
//! - znacznik `app/jarvo/jarvo_rdzen.skrot` z pełnym skrótem i platformą,
//! - serwer panelu `jarvo-panel` do `app/bin/jarvo-panel` (Windows `jarvo-panel.exe`),
//! - binarkę do `app/bin/jarvo` (Windows `jarvo.exe`) na końcu, tylko gdy jej jeszcze nie ma.
//!
//! Nazwy plików wydania są takie jak w `.github/workflows/rdzen.yml`: `jarvo-<platforma>[.exe]`,
//! `jarvo-panel-<platforma>[.exe]`, `jarvo-komputer-<platforma>[.exe]`, `jarvo_rdzen-<platforma>.<so|pyd>`
//! i `SUMY.txt`. Domyślnie pliki idą z GitHuba przez HTTPS; `JARVO_RDZEN_WYDANIA`
//! zmienia bazę wydań jak w `scripts/rdzen.py` (próby mogą podać lokalny `http://127.0.0.1:…` albo
//! `http://localhost:…`), a `JARVO_TOKEN` pozwala pobrać wydanie z prywatnej kopii przez API GitHuba. Klucz idzie
//! wyłącznie w nagłówku do `api.github.com` i nigdy nie trafia do komunikatu błędu.
//!
//! Sieć obsługuje `fundament::siec::Klient::instalator` (HTTPS i jawny lokalny HTTP, przekierowania pod kontrolą).
//! Zapis jest atomowy (`przenosne::zapisz_atomowo`): przy błędzie nie zostaje uruchamialna wersja z częściowym
//! zapisem, a istniejąca binarka zostaje nietknięta. Dowiązania w celach (i w źródle `rust/`) są odrzucane, a pliki
//! poświadczeń nigdy nie są otwierane.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read};
use std::path::{Component, Path, PathBuf};
use std::time::Duration;

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki;
use jarvo_fundament::siec;
use jarvo_fundament::skrot as fundament_skrot;
use jarvo_fundament::system;
use jarvo_fundament::tekst;
use jarvo_logika_instalacji::aktualizacja::BladAkt;

const REPO_GH: &str = "jarojarojaro-jaro/JARVO";
const API: &str = "https://api.github.com";
const WYDANIA: &str = "https://github.com/jarojarojaro-jaro/JARVO/releases/download";
const SUMY: &str = "SUMY.txt";
const PROBY: usize = 3;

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
/// Zwraca ścieżkę binarki `app/bin/jarvo` (Windows `jarvo.exe`). `klucz`: klucz GitHuba aktualizacji (magazyn systemu),
/// gdy nie ma JARVO_TOKEN.
pub(crate) fn zapewnij(app: &Path, klucz: Option<&str>) -> Result<PathBuf, BladAkt> {
    let mut srodowisko = SrodowiskoWydan::z_procesu();
    if srodowisko.baza.is_none() && srodowisko.klucz.is_none() {
        srodowisko.klucz = klucz.filter(|k| !k.is_empty()).map(str::to_owned);
    }
    zapewnij_wewnetrznie(app, &srodowisko).map_err(|e| oczysc_blad(e, srodowisko.klucz.as_deref()))
}

fn zapewnij_wewnetrznie(app: &Path, srodowisko: &SrodowiskoWydan) -> Result<PathBuf, BladAkt> {
    sprawdz_app(app)?;
    let plat = sciezki::platforma(None, None)?;
    let cele = Cele::nowe(app, plat.starts_with("windows"));
    sprawdz_cele(app, &cele)?;
    if [&cele.binarka, &cele.panel, &cele.komputer]
        .iter()
        .all(|p| fs::symlink_metadata(p).is_ok())
    {
        return Ok(cele.binarka);
    }

    let skrot_rust = skrot(app)?;
    let wydanie = nazwa_wydania(&skrot_rust);
    // Kolejność zapisu: binarka na końcu, dopiero ona czyni wersję uruchamialną.
    let modul_x64 = app.join("jarvo").join("jarvo_rdzen-x64.pyd");
    let mut pliki = vec![(nazwa_modulu(&plat), &cele.modul)];
    // Windows ARM64: Hermes działa na Pythonie arm64, a programy mowy na Pythonie x64.
    if plat == "windows-arm64" {
        pliki.push((nazwa_modulu("windows-x64"), &modul_x64));
    }
    pliki.extend([
        (nazwa_programu("jarvo-komputer", &plat), &cele.komputer),
        (nazwa_programu("jarvo-panel", &plat), &cele.panel),
        (nazwa_programu("jarvo", &plat), &cele.binarka),
    ]);
    let nazwy: Vec<&str> = pliki.iter().map(|(nazwa, _)| nazwa.as_str()).collect();
    let klient = siec::Klient::instalator().map_err(BladAkt::Blad)?;
    let adresy =
        adresy_wydania(&klient, &wydanie, &nazwy, srodowisko).map_err(|e| z_wydania_err(e, &wydanie, &plat))?;
    let pobierz_plik = |nazwa: &str, adres: &str| {
        let co = format!("{nazwa} z wydania {wydanie}");
        pobierz(&klient, adres, &co, adresy.accept.as_deref(), adresy.klucz.as_deref())
            .map_err(|e| z_wydania_err(e, &wydanie, &plat))
    };

    let sumy_tekst = String::from_utf8(pobierz_plik(SUMY, &adresy.sumy)?)
        .map_err(|_| BladAkt::akt(format!("{SUMY} wydania {wydanie} nie jest w UTF-8")))?;
    let sumy = parsuj_sumy(&sumy_tekst).map_err(|e| BladAkt::akt(format!("{SUMY} wydania {wydanie}: {e}")))?;
    let oczekiwane = nazwy
        .iter()
        .map(|nazwa| suma_z_sumy(&sumy, nazwa, &wydanie).map_err(|e| z_wydania_err(e, &wydanie, &plat)))
        .collect::<Result<Vec<_>, _>>()?;
    let mut tresci = Vec::with_capacity(pliki.len());
    for ((nazwa, adres), suma) in nazwy.iter().zip(&adresy.pliki).zip(&oczekiwane) {
        let dane = pobierz_plik(nazwa, adres)?;
        sprawdz_sume(&dane, suma, nazwa, &wydanie)?;
        tresci.push(dane);
    }

    let znacznik = format!("{skrot_rust}\n{plat}\n").into_bytes();
    zainstaluj(app, &cele, pliki.iter().map(|(_, cel)| *cel).zip(&tresci), &znacznik)?;
    Ok(cele.binarka)
}

// --------------------------------------------------------------------------- nazwy i platforma

fn nazwa_wydania(skrot_rust: &str) -> String {
    format!("rdzen-{}", skrot_rust.chars().take(12).collect::<String>())
}

/// Program z wydania: `jarvo`, `jarvo-panel` albo `jarvo-komputer`.
fn nazwa_programu(program: &str, plat: &str) -> String {
    format!(
        "{program}-{plat}{}",
        if plat.starts_with("windows") { ".exe" } else { "" }
    )
}

fn nazwa_modulu(plat: &str) -> String {
    let rozszerzenie = if plat.starts_with("windows") { ".pyd" } else { ".so" };
    format!("jarvo_rdzen-{plat}{rozszerzenie}")
}

struct Cele {
    binarka: PathBuf,
    panel: PathBuf,
    komputer: PathBuf,
    modul: PathBuf,
    znacznik: PathBuf,
}

impl Cele {
    fn nowe(app: &Path, windows: bool) -> Self {
        Self {
            binarka: app.join("bin").join(if windows { "jarvo.exe" } else { "jarvo" }),
            panel: app
                .join("bin")
                .join(if windows { "jarvo-panel.exe" } else { "jarvo-panel" }),
            komputer: app.join("jarvo").join(if windows {
                "jarvo-komputer.exe"
            } else {
                "jarvo-komputer"
            }),
            modul: app.join("jarvo").join(if windows {
                "jarvo_rdzen.pyd"
            } else {
                "jarvo_rdzen.abi3.so"
            }),
            znacznik: app.join("jarvo").join("jarvo_rdzen.skrot"),
        }
    }
}

// --------------------------------------------------------------------------- skrót treści rust/

fn skrot(app: &Path) -> Result<String, BladAkt> {
    let mut bufor = Vec::new();
    let mut przerwanie = || Ok::<(), io::Error>(());
    for rel in pliki_rust(app)? {
        let pelna = app.join(&rel);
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
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Err(brak_rust(app)),
        Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &rust))),
    };
    if przenosne::jest_dowiazaniem(&rust) {
        return Err(BladAkt::akt(format!(
            "{} jest dowiązaniem: odmawiam czytania rust/",
            rust.display()
        )));
    }
    if !meta.is_dir() {
        return Err(brak_rust(app));
    }
    if let Some(lista) = pliki_z_gita(app)? {
        return Ok(lista);
    }
    let mut wynik = Vec::new();
    zbierz_pliki_rust(&rust, "rust", &mut wynik)?;
    wynik.sort();
    Ok(wynik)
}

fn brak_rust(app: &Path) -> BladAkt {
    BladAkt::akt(format!(
        "{} nie ma katalogu rust/: to nie jest drzewo Jarva z modułem natywnym",
        app.display()
    ))
}

/// `git ls-files -z -- rust` jak w `scripts/rdzen.py`, gdy drzewo jest checkoutem z `.git`; inaczej `None`.
fn pliki_z_gita(app: &Path) -> Result<Option<Vec<String>>, BladAkt> {
    if fs::metadata(app.join(".git")).is_err() {
        return Ok(None);
    }
    let Some(git) = system::ktory(OsStr::new("git"), None) else {
        return Ok(None);
    };
    let Ok(wyjscie) = std::process::Command::new(&git)
        .arg("-C")
        .arg(app)
        .args(["ls-files", "-z", "--", "rust"])
        .stdin(std::process::Stdio::null())
        .output()
    else {
        return Ok(None);
    };
    if !wyjscie.status.success() {
        return Ok(None);
    }
    let tekst =
        String::from_utf8(wyjscie.stdout).map_err(|_| BladAkt::akt("git ls-files: ścieżki w rust/ nie są w UTF-8"))?;
    let mut wynik = Vec::new();
    for rel in tekst.split('\0').filter(|p| !p.is_empty()) {
        sprawdz_sciezke_zrodla(rel)?;
        let pelna = app.join(rel);
        match fs::symlink_metadata(&pelna) {
            Ok(_) if przenosne::jest_dowiazaniem(&pelna) => return Err(blad_dowiazania_rust(rel)),
            Ok(meta) if meta.is_file() => wynik.push(rel.to_owned()),
            Ok(_) => {}
            Err(e) if e.kind() == io::ErrorKind::NotFound => {}
            Err(e) => return Err(BladAkt::Blad(Blad::systemu(e, &pelna))),
        }
    }
    wynik.sort();
    Ok(Some(wynik))
}

fn zbierz_pliki_rust(katalog: &Path, rel_katalogu: &str, wynik: &mut Vec<String>) -> Result<(), BladAkt> {
    let mut wpisy = Vec::new();
    for wpis in fs::read_dir(katalog).map_err(|e| BladAkt::Blad(Blad::systemu(e, katalog)))? {
        wpisy.push(wpis.map_err(|e| BladAkt::Blad(Blad::systemu(e, katalog)))?);
    }
    wpisy.sort_by_key(|w| w.file_name());
    for wpis in wpisy {
        let p = wpis.path();
        let nazwa = wpis
            .file_name()
            .into_string()
            .map_err(|_| BladAkt::akt(format!("niedozwolona ścieżka (nie UTF-8): {}", p.display())))?;
        let rel = format!("{rel_katalogu}/{nazwa}");
        sprawdz_sciezke_zrodla(&rel)?;
        let meta = fs::symlink_metadata(&p).map_err(|e| BladAkt::Blad(Blad::systemu(e, &p)))?;
        if rel_katalogu == "rust" && nazwa == "target" {
            let katalogowy = meta.is_dir()
                || (meta.file_type().is_symlink() && fs::metadata(&p).map(|m| m.is_dir()).unwrap_or(false));
            if katalogowy {
                continue;
            }
        }
        if przenosne::jest_dowiazaniem(&p) {
            return Err(blad_dowiazania_rust(&rel));
        }
        if meta.is_dir() {
            zbierz_pliki_rust(&p, &rel, wynik)?;
        } else if meta.is_file() {
            wynik.push(rel);
        } else {
            return Err(blad_zwyklego_pliku(&rel));
        }
    }
    Ok(())
}

fn bezpieczny_element(s: &str) -> bool {
    !s.is_empty()
        && s != "."
        && s != ".."
        && !s.bytes().any(|b| matches!(b, 0 | b'/' | b'\\' | b':'))
        && !s.chars().any(char::is_control)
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

fn blad_dowiazania_rust(rel: &str) -> BladAkt {
    BladAkt::akt(format!("dowiązanie w rust/: {rel}: odmawiam czytania"))
}

fn blad_zwyklego_pliku(rel: &str) -> BladAkt {
    BladAkt::akt(format!("niedozwolona ścieżka w rust/: {rel} (to nie zwykły plik)"))
}

fn sprawdz_plik_zrodla(pelna: &Path, rel: &str) -> Result<(), BladAkt> {
    let meta = fs::symlink_metadata(pelna).map_err(|e| BladAkt::Blad(Blad::systemu(e, pelna)))?;
    if przenosne::jest_dowiazaniem(pelna) {
        return Err(blad_dowiazania_rust(rel));
    }
    if !meta.is_file() {
        return Err(blad_zwyklego_pliku(rel));
    }
    Ok(())
}

/// Jawne ścieżki i nazwy plików poświadczeń z zasad pracy (także podkatalogi zagnieżdżone w drzewie kodu).
fn czy_zakazana_sciezka(p: &Path) -> bool {
    let mut poprzedni = String::new();
    for c in p.components() {
        let Component::Normal(s) = c else { continue };
        let c = s.to_string_lossy().to_lowercase();
        if czy_zakazana_nazwa(&c)
            || matches!(
                c.as_str(),
                ".ssh" | ".secrets" | "deploy3" | ".agy-konta" | ".phoneuse" | ".android" | ".vnc" | "keystore"
            )
            || (poprzedni == ".config" && c == "gh")
            || (poprzedni == "jarvo" && c == "konfig")
        {
            return true;
        }
        poprzedni = c;
    }
    false
}

fn czy_zakazana_nazwa(nazwa: &str) -> bool {
    let n = nazwa.to_lowercase();
    matches!(
        n.as_str(),
        ".env" | "env" | "auth.json" | "state.db" | "body_token" | "adbkey"
    ) || n.ends_with(".env")
        || n.ends_with(".token")
        || n.starts_with("state.db-")
        || n.contains("keystore")
        || n.contains("credential")
}

// --------------------------------------------------------------------------- cele i ich ochrona

fn blad_dowiazania_celu(p: &Path) -> BladAkt {
    BladAkt::akt(format!("{} jest dowiązaniem: odmawiam zapisu tam", p.display()))
}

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
    if przenosne::jest_dowiazaniem(app) {
        return Err(blad_dowiazania_celu(app));
    }
    if !meta.is_dir() {
        return Err(BladAkt::akt(format!(
            "{} nie jest katalogiem kodu: odmawiam",
            app.display()
        )));
    }
    Ok(())
}

fn sprawdz_cel(p: &Path, katalog: bool) -> Result<(), BladAkt> {
    match fs::symlink_metadata(p) {
        Ok(meta) => {
            if przenosne::jest_dowiazaniem(p) {
                return Err(blad_dowiazania_celu(p));
            }
            let ok = if katalog { meta.is_dir() } else { meta.is_file() };
            if !ok {
                let co = if katalog { "katalogiem" } else { "zwykłym plikiem" };
                return Err(BladAkt::akt(format!(
                    "{} nie jest {co}: odmawiam zapisu tam",
                    p.display()
                )));
            }
            Ok(())
        }
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(BladAkt::Blad(Blad::systemu(e, p))),
    }
}

fn sprawdz_cele(app: &Path, cele: &Cele) -> Result<(), BladAkt> {
    for katalog in [app.join("jarvo"), app.join("bin")] {
        sprawdz_cel(&katalog, true)?;
    }
    for plik in [&cele.modul, &cele.komputer, &cele.panel, &cele.binarka, &cele.znacznik] {
        sprawdz_cel(plik, false)?;
    }
    Ok(())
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

// --------------------------------------------------------------------------- zapis atomowy

fn utworz_katalog(p: &Path) -> Result<(), BladAkt> {
    match fs::symlink_metadata(p) {
        Ok(_) => sprawdz_cel(p, true),
        Err(e) if e.kind() == io::ErrorKind::NotFound => match fs::create_dir(p) {
            Ok(()) => przenosne::chron(p, Some(true)).map_err(BladAkt::Blad),
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => sprawdz_cel(p, true),
            Err(e) => Err(BladAkt::Blad(Blad::systemu(e, p))),
        },
        Err(e) => Err(BladAkt::Blad(Blad::systemu(e, p))),
    }
}

fn zainstaluj<'a>(
    app: &Path,
    cele: &Cele,
    pliki: impl Iterator<Item = (&'a PathBuf, &'a Vec<u8>)>,
    znacznik: &[u8],
) -> Result<(), BladAkt> {
    for katalog in [app.join("jarvo"), app.join("bin")] {
        utworz_katalog(&katalog)?;
    }
    for (cel, dane) in pliki {
        if *cel == cele.binarka {
            przenosne::zapisz_atomowo(&cele.znacznik, znacznik, Some(0o644), 20).map_err(BladAkt::Blad)?;
            if fs::symlink_metadata(cel).is_ok() {
                continue;
            }
        }
        przenosne::zapisz_atomowo(cel, dane, Some(0o755), 20).map_err(BladAkt::Blad)?;
    }
    Ok(())
}

// --------------------------------------------------------------------------- sieć i wydanie

enum BladPobrania {
    BrakWydania(String),
    Blad(String),
    Ponow(String),
}

struct AdresyWydania {
    sumy: String,
    /// W kolejności nazw podanych do `adresy_wydania`.
    pliki: Vec<String>,
    accept: Option<String>,
    klucz: Option<String>,
}

impl AdresyWydania {
    fn z_bazy(baza: &str, wydanie: &str, nazwy: &[&str]) -> Self {
        let baza = baza.trim_end_matches('/');
        Self {
            sumy: format!("{baza}/{wydanie}/{SUMY}"),
            pliki: nazwy.iter().map(|nazwa| format!("{baza}/{wydanie}/{nazwa}")).collect(),
            accept: None,
            klucz: None,
        }
    }
}

fn adresy_wydania(
    klient: &siec::Klient,
    wydanie: &str,
    nazwy: &[&str],
    srodowisko: &SrodowiskoWydan,
) -> Result<AdresyWydania, BladPobrania> {
    if let Some(baza) = srodowisko.baza.as_deref().filter(|b| !b.is_empty()) {
        return Ok(AdresyWydania::z_bazy(baza, wydanie, nazwy));
    }
    let Some(klucz) = srodowisko.klucz.as_deref().filter(|k| !k.is_empty()) else {
        return Ok(AdresyWydania::z_bazy(WYDANIA, wydanie, nazwy));
    };
    let adres = format!("{API}/repos/{REPO_GH}/releases/tags/{wydanie}");
    let dane = pobierz(
        klient,
        &adres,
        &format!("wydanie {wydanie}"),
        Some("application/vnd.github+json"),
        Some(klucz),
    )?;
    let wartosc: Value = serde_json::from_slice(&dane)
        .map_err(|e| BladPobrania::Blad(format!("wydanie {wydanie}: zły JSON z GitHuba ({e})")))?;
    let dostepne: HashMap<&str, &str> = wartosc
        .get("assets")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(|a| Some((a.get("name")?.as_str()?, a.get("url")?.as_str()?)))
        .filter(|(n, u)| !n.is_empty() && !u.is_empty())
        .collect();
    let brak: Vec<&str> = [SUMY]
        .iter()
        .chain(nazwy)
        .copied()
        .filter(|n| !dostepne.contains_key(n))
        .collect();
    if !brak.is_empty() {
        return Err(BladPobrania::BrakWydania(format!(
            "wydanie {wydanie}: nie ma plików {}",
            brak.join(", ")
        )));
    }
    let adres_pliku = |nazwa: &str| dostepne.get(nazwa).copied().unwrap_or_default().to_owned();
    Ok(AdresyWydania {
        sumy: adres_pliku(SUMY),
        pliki: nazwy.iter().map(|nazwa| adres_pliku(nazwa)).collect(),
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

fn naglowki_do_wyslania(url: &str, accept: Option<&str>, klucz: Option<&str>) -> Result<Vec<(String, String)>, String> {
    let mut naglowki = Vec::new();
    if let Some(a) = accept {
        naglowki.push(("Accept".to_owned(), a.to_owned()));
    }
    if let Some(k) = klucz
        && url.strip_prefix(API).is_some_and(|reszta| reszta.starts_with('/'))
    {
        if k.is_empty() || k.bytes().any(|b| !(0x21..=0x7e).contains(&b)) {
            return Err("JARVO_TOKEN ma niedozwolone znaki".to_owned());
        }
        naglowki.push(("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned()));
        naglowki.push(("Authorization".to_owned(), format!("Bearer {k}")));
    }
    Ok(naglowki)
}

fn pobierz(
    klient: &siec::Klient,
    url: &str,
    co: &str,
    accept: Option<&str>,
    klucz: Option<&str>,
) -> Result<Vec<u8>, BladPobrania> {
    let naglowki = naglowki_do_wyslania(url, accept, klucz).map_err(BladPobrania::Blad)?;
    let opis = skroc_adres(url);
    for proba in 1..=PROBY {
        match pobierz_raz(klient, url, co, &naglowki, &opis) {
            Ok(dane) => return Ok(dane),
            Err(BladPobrania::Ponow(_)) if proba < PROBY => {
                std::thread::sleep(Duration::from_secs(2 * proba as u64));
            }
            Err(e) => return Err(e),
        }
    }
    unreachable!()
}

fn pobierz_raz(
    klient: &siec::Klient,
    url: &str,
    co: &str,
    naglowki: &[(String, String)],
    opis: &str,
) -> Result<Vec<u8>, BladPobrania> {
    let odp = match klient.odpowiedz(url, "jarvo-rdzen", naglowki, 0) {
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
    let mut dane = Vec::new();
    let mut czytnik = odp.into_reader();
    czytnik
        .read_to_end(&mut dane)
        .map_err(|e| BladPobrania::Ponow(format!("{co}: połączenie urwało się ({e}). Spróbuj jeszcze raz.")))?;
    Ok(dane)
}

fn z_wydania_err(e: BladPobrania, wydanie: &str, plat: &str) -> BladAkt {
    match e {
        BladPobrania::BrakWydania(detail) => BladAkt::akt(format!(
            "programy tej wersji dla {plat} jeszcze się budują na GitHubie (brak wydania {wydanie}). Rada: uruchom \
             aktualizację jeszcze raz za kilkanaście minut ({detail})."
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
        if !bezpieczny_element(nazwa) {
            return Err(format!("niedozwolona nazwa pliku w SUMY.txt: {nazwa:?}"));
        }
        sumy.insert(nazwa.to_owned(), czesci[0].to_lowercase());
    }
    Ok(sumy)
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
    use std::io::Write;
    use std::net::TcpListener;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
    use std::thread::JoinHandle;

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            let p = std::env::temp_dir().join(format!(
                "jarvo-wydanie-test-{}-{}",
                std::process::id(),
                LICZNIK.fetch_add(1, Ordering::Relaxed)
            ));
            fs::create_dir_all(&p).unwrap();
            Katalog(p)
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn plat() -> String {
        sciezki::platforma(None, None).unwrap()
    }

    fn drzewo(app: &Path) {
        fs::create_dir_all(app.join("rust/jarvo-rdzen/src")).unwrap();
        fs::write(app.join("rust/Cargo.toml"), b"[workspace]\n").unwrap();
        fs::write(app.join("rust/jarvo-rdzen/src/lib.rs"), b"fn a() {}\n").unwrap();
        fs::write(app.join("rust/.gitignore"), b"/target/\n").unwrap();
        fs::create_dir_all(app.join("rust/target/release")).unwrap();
        fs::write(app.join("rust/target/release/smiec"), b"\0").unwrap();
        fs::create_dir_all(app.join("jarvo")).unwrap();
    }

    fn suma(dane: &[u8]) -> String {
        fundament_skrot::sha256_hex(dane)
    }

    const PROGRAMY: [&str; 3] = ["jarvo", "jarvo-panel", "jarvo-komputer"];

    /// Wydanie z czterema plikami; treść każdego to jego nazwa.
    fn wydanie_pliki(skrot_rust: &str, plat: &str) -> HashMap<String, Vec<u8>> {
        let wydanie = nazwa_wydania(skrot_rust);
        let mut nazwy: Vec<String> = PROGRAMY.iter().map(|p| nazwa_programu(p, plat)).collect();
        nazwy.push(nazwa_modulu(plat));
        if plat == "windows-arm64" {
            nazwy.push(nazwa_modulu("windows-x64"));
        }
        let sumy: String = nazwy
            .iter()
            .map(|n| format!("{}  *{n}\r\n", suma(n.as_bytes())))
            .collect();
        let mut pliki: HashMap<String, Vec<u8>> = nazwy
            .iter()
            .map(|n| (format!("/{wydanie}/{n}"), n.clone().into_bytes()))
            .collect();
        pliki.insert(format!("/{wydanie}/{SUMY}"), sumy.into_bytes());
        pliki
    }

    struct Serwer {
        adres: String,
        stop: Arc<AtomicBool>,
        watek: Option<JoinHandle<()>>,
    }

    impl Serwer {
        fn nowy(pliki: HashMap<String, Vec<u8>>) -> Self {
            let gniazdo = TcpListener::bind("127.0.0.1:0").unwrap();
            gniazdo.set_nonblocking(true).unwrap();
            let adres = format!("http://127.0.0.1:{}", gniazdo.local_addr().unwrap().port());
            let stop = Arc::new(AtomicBool::new(false));
            let (s2, pliki) = (Arc::clone(&stop), Arc::new(pliki));
            let watek = std::thread::spawn(move || {
                while !s2.load(Ordering::Relaxed) {
                    let Ok((mut s, _)) = gniazdo.accept() else {
                        std::thread::sleep(Duration::from_millis(5));
                        continue;
                    };
                    // Windows i macOS: połączenie dziedziczy po nasłuchu tryb bez czekania
                    let _ = s.set_nonblocking(false);
                    let mut req = Vec::new();
                    let mut buf = [0u8; 1024];
                    while !req.windows(4).any(|w| w == b"\r\n\r\n") {
                        let Ok(n) = s.read(&mut buf) else { break };
                        if n == 0 {
                            break;
                        }
                        req.extend_from_slice(&buf[..n]);
                    }
                    let tekst = String::from_utf8_lossy(&req);
                    let sciezka = tekst
                        .lines()
                        .next()
                        .and_then(|l| l.split_whitespace().nth(1))
                        .unwrap_or("/");
                    let (status, dane) = match pliki.get(sciezka) {
                        Some(d) => ("200 OK", d.clone()),
                        None => ("404 Not Found", Vec::new()),
                    };
                    let naglowki = format!(
                        "HTTP/1.1 {status}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        dane.len()
                    );
                    let _ = s.write_all(naglowki.as_bytes());
                    let _ = s.write_all(&dane);
                }
            });
            Serwer {
                adres,
                stop,
                watek: Some(watek),
            }
        }

        fn srodowisko(&self) -> SrodowiskoWydan {
            SrodowiskoWydan {
                baza: Some(self.adres.clone()),
                klucz: None,
            }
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

    #[test]
    fn skrot_pomija_target_i_odrzuca_poswiadczenia_oraz_dowiazanie() {
        let t = Katalog::nowy();
        let app = &t.0;
        drzewo(app);
        let pliki = [
            ("rust/.gitignore", fs::read(app.join("rust/.gitignore")).unwrap()),
            ("rust/Cargo.toml", fs::read(app.join("rust/Cargo.toml")).unwrap()),
            (
                "rust/jarvo-rdzen/src/lib.rs",
                fs::read(app.join("rust/jarvo-rdzen/src/lib.rs")).unwrap(),
            ),
        ];
        let mut bufor = Vec::new();
        for (rel, dane) in &pliki {
            bufor.extend_from_slice(format!("{}  {rel}\n", suma(dane)).as_bytes());
        }
        assert_eq!(skrot(app).unwrap(), suma(&bufor));
        assert!(
            sprawdz_sciezke_zrodla("rust/.env")
                .unwrap_err()
                .tekst()
                .contains("poświadczeń")
        );
        #[cfg(unix)]
        {
            let cel = t.0.join("sekret");
            fs::write(&cel, b"s").unwrap();
            std::os::unix::fs::symlink(&cel, app.join("rust/link")).unwrap();
            assert!(skrot(app).unwrap_err().tekst().contains("dowiązanie"));
        }
    }

    #[test]
    fn zapewnij_pobiera_programy_modul_i_znacznik() {
        let t = Katalog::nowy();
        let app = &t.0;
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let serwer = Serwer::nowy(wydanie_pliki(&skrot_rust, &plat));
        let wynik = zapewnij_wewnetrznie(app, &serwer.srodowisko()).unwrap();
        let cele = Cele::nowe(app, plat.starts_with("windows"));
        assert_eq!(wynik, cele.binarka);
        for (cel, nazwa) in [&cele.binarka, &cele.panel, &cele.komputer]
            .into_iter()
            .zip(PROGRAMY.map(|p| nazwa_programu(p, &plat)))
            .chain([(&cele.modul, nazwa_modulu(&plat))])
        {
            assert_eq!(fs::read(cel).unwrap(), nazwa.as_bytes());
        }
        assert_eq!(
            fs::read(&cele.znacznik).unwrap(),
            format!("{skrot_rust}\n{plat}\n").into_bytes()
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let tryb = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
            assert_eq!(tryb(&cele.binarka), 0o755);
            assert_eq!(tryb(&cele.panel), 0o755);
            assert_eq!(tryb(&cele.komputer), 0o755);
            assert_eq!(tryb(&cele.modul), 0o755);
            assert_eq!(tryb(&cele.znacznik), 0o644);
        }
        for katalog in [app.join("jarvo"), app.join("bin")] {
            for wpis in fs::read_dir(katalog).unwrap() {
                assert!(!wpis.unwrap().file_name().to_string_lossy().ends_with(".tmp"));
            }
        }
    }

    #[test]
    fn zapewnij_zachowuje_istniejaca_binarke_bez_sieci() {
        let t = Katalog::nowy();
        let app = &t.0;
        drzewo(app);
        let cele = Cele::nowe(app, plat().starts_with("windows"));
        fs::create_dir_all(app.join("bin")).unwrap();
        fs::write(&cele.binarka, b"dziala").unwrap();
        fs::write(&cele.panel, b"panel").unwrap();
        fs::write(&cele.komputer, b"komputer").unwrap();
        let serwer = Serwer::nowy(HashMap::new());
        assert_eq!(zapewnij_wewnetrznie(app, &serwer.srodowisko()).unwrap(), cele.binarka);
        assert_eq!(fs::read(&cele.binarka).unwrap().as_slice(), b"dziala".as_slice());
    }

    #[test]
    fn zapewnij_odmawia_przy_zlej_lub_brakujacej_sumie_i_nic_nie_zapisuje() {
        let t = Katalog::nowy();
        let app = &t.0;
        drzewo(app);
        let plat = plat();
        let skrot_rust = skrot(app).unwrap();
        let wydanie = nazwa_wydania(&skrot_rust);
        let cele = Cele::nowe(app, plat.starts_with("windows"));
        let nazwy: Vec<String> = PROGRAMY
            .iter()
            .map(|p| nazwa_programu(p, &plat))
            .chain([nazwa_modulu(&plat)])
            .collect();
        for (zepsuta, usun) in nazwy.iter().flat_map(|n| [(n, true), (n, false)]) {
            let mut pliki = wydanie_pliki(&skrot_rust, &plat);
            let sumy: String = nazwy
                .iter()
                .filter(|n| !usun || *n != zepsuta)
                .map(|n| {
                    let s = if n == zepsuta {
                        "0".repeat(64)
                    } else {
                        suma(n.as_bytes())
                    };
                    format!("{s}  {n}\n")
                })
                .collect();
            pliki.insert(format!("/{wydanie}/{SUMY}"), sumy.into_bytes());
            let serwer = Serwer::nowy(pliki);
            let err = zapewnij_wewnetrznie(app, &serwer.srodowisko()).unwrap_err();
            assert!(
                err.tekst().contains("brak wydania") || err.tekst().contains("suma"),
                "{}",
                err.tekst()
            );
            for cel in [&cele.binarka, &cele.panel, &cele.komputer, &cele.modul, &cele.znacznik] {
                assert!(!cel.exists(), "{zepsuta} {usun}: {}", cel.display());
            }
        }
    }

    #[test]
    fn zapewnij_odmawia_dowiazania_w_celu() {
        #[cfg(unix)]
        {
            let t = Katalog::nowy();
            let app = t.0.join("app");
            fs::create_dir_all(&app).unwrap();
            drzewo(&app);
            let zewnatrz = t.0.join("zewnatrz");
            fs::create_dir_all(&zewnatrz).unwrap();
            std::os::unix::fs::symlink(&zewnatrz, app.join("bin")).unwrap();
            let plat = plat();
            let serwer = Serwer::nowy(wydanie_pliki(&skrot(&app).unwrap(), &plat));
            let err = zapewnij_wewnetrznie(&app, &serwer.srodowisko()).unwrap_err();
            assert!(err.tekst().contains("dowiązanie"), "{}", err.tekst());
            assert!(!zewnatrz.join("jarvo").exists());
            assert!(!app.join("jarvo/jarvo_rdzen.abi3.so").exists());
        }
    }

    #[test]
    fn adresy_klucz_sumy_i_nazwy() {
        let t = Katalog::nowy();
        let app = &t.0;
        drzewo(app);
        for baza in [
            "http://example.com",
            "file:///tmp/wydanie",
            "https://user:haslo@example.com/w",
        ] {
            let env = SrodowiskoWydan {
                baza: Some(baza.to_owned()),
                klucz: None,
            };
            assert!(
                zapewnij_wewnetrznie(app, &env).unwrap_err().tekst().contains("adres"),
                "{baza}"
            );
        }
        let h = naglowki_do_wyslania(
            "https://api.github.com/repos/x",
            Some("application/json"),
            Some("sekret123"),
        )
        .unwrap();
        assert!(h.iter().any(|(k, v)| k == "Authorization" && v == "Bearer sekret123"));
        let h = naglowki_do_wyslania("https://github.com/x", None, Some("sekret123")).unwrap();
        assert!(h.iter().all(|(k, _)| k != "Authorization"));
        let h = naglowki_do_wyslania("https://api.github.com.zly/x", None, Some("sekret123")).unwrap();
        assert!(h.iter().all(|(k, _)| k != "Authorization"));
        assert!(naglowki_do_wyslania("https://api.github.com/x", None, Some("zly klucz")).is_err());
        let e = oczysc_blad(BladAkt::akt("blad sekret123"), Some("sekret123"));
        assert!(e.tekst().contains("<ukryty>") && !e.tekst().contains("sekret123"));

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
        assert_eq!(nazwa_programu("jarvo", "windows-arm64"), "jarvo-windows-arm64.exe");
        assert_eq!(nazwa_modulu("windows-arm64"), "jarvo_rdzen-windows-arm64.pyd");

        let skrot_rust = skrot(app).unwrap();
        let mut pliki = HashMap::new();
        pliki.insert(format!("/{}/{}", nazwa_wydania(&skrot_rust), SUMY), b"zle".to_vec());
        let serwer = Serwer::nowy(pliki);
        let env = SrodowiskoWydan {
            baza: Some(serwer.adres.clone()),
            klucz: Some("sekret123".to_owned()),
        };
        let err = zapewnij_wewnetrznie(app, &env).unwrap_err();
        assert!(!err.tekst().contains("sekret123"), "{}", err.tekst());
    }
}
