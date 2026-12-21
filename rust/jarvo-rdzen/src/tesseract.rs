//! Tesseract z conda-forge przez pixi (docs/NATYWNIE.md: E05, L04, I22, I23; vendor/pixi/tesseract).
//!
//! pixi z manifestu (wpis pixi, z sumą) instaluje dokładnie to, co jest w vendor/pixi/tesseract/pixi.lock (każda paczka
//! z sha256 i md5): `pixi install --locked` w kopii projektu w `<program>/narzedzia/tesseract/<12 znaków sha256
//! locka>` (pixi.toml, pixi.lock, .pixi/config.toml bez skryptów post-link i bez detektorów pakietów kanału), bez
//! `pixi run` i bez aktywacji środowiska. Windows arm64: `--platform win-64` (emulacja x64, I27: conda-forge nie ma
//! Tesseracta win-arm64). Środowisko pixi: PIXI_NO_TELEMETRY, PIXI_NO_CONFIG (z manifestu), cache pakietów
//! w `<cache>/pixi`, PIXI_HOME w `<cache>/pixi-home` (nic w katalogu domowym właściciela).
//!
//! Języki: TESSDATA_PREFIX wskazuje model tessdata-fast z manifestu (`<dane>/jarvo/models/tessdata-fast`: pol, eng,
//! osd z sumami). Paczka conda ma ok. 125 języków (340 MB), więc pliki .traineddata ze środowiska pixi usuwamy,
//! a konfiguracje Tesseracta (configs/ z tsv, hocr, txt, pdf…, tessconfigs/ i pdf.ttf, licencja Apache-2.0 jak
//! program) kopiujemy obok modeli: bez nich `tesseract … tsv` (skill odczyt-ekranu, ocr.py) nie znajdzie konfiguracji.
//! Znacznik `.jarvo-tesseract.json` mówi, że instalacja jest gotowa: drugi przebieg nie woła pixi i nie potrzebuje sieci.
//!
//! Miejsce (c3 pkt 11, Z31): `miejsce(app, platforma)` liczy cache i środowisko z rozmiarów paczek w pixi.lock (pole
//! `size` każdej paczki środowiska default tej platformy), a `sprzatnij_cache` po udanej instalacji usuwa cache paczek
//! (`<cache>/pixi`): środowisko w `<program>` zostaje (twarde dowiązania z cache albo kopie), a języki paczki usunięte
//! przez porządki zwalniają miejsce dopiero wtedy, bo cache trzymał ich drugie dowiązanie (zmierzone 2026-10-25 na
//! Windows 11: cache 527 MB, z tego 364 MB tylko w cache). Sprzątanie bierze ten sam zamek co `pixi install`
//! (ZAMEK w <stan>), bez czekania: gdy drugi instalator właśnie instaluje Tesseracta, cache zostaje do następnej
//! instalacji.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsString;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::{self, nowe_linie, Zamek};
use crate::sciezki::{Uklad, WINDOWS};
use crate::srodowisko;
use crate::system;

/// Projekt pixi w kodzie Jarva (`vendor/pixi/tesseract`).
pub const PROJEKT: [&str; 3] = ["vendor", "pixi", "tesseract"];
/// Pliki projektu pixi kopiowane do katalogu instalacji.
pub const PLIKI_PROJEKTU: [&str; 3] = ["pixi.toml", "pixi.lock", ".pixi/config.toml"];
/// Znacznik gotowej instalacji z sumą locka.
pub const ZNACZNIK: &str = ".jarvo-tesseract.json";
/// Zamek w `<stan>`: `pixi install` i sprzątanie cache pixi.
pub const ZAMEK: &str = "tesseract.lock";
/// Elementy z share/tessdata paczki kopiowane do katalogu TESSDATA_PREFIX.
pub const KONFIGURACJE: [&str; 3] = ["configs", "tessconfigs", "pdf.ttf"];
/// Katalog modelu języków w `<dane>/jarvo/models`.
pub const MODEL: &str = "tessdata-fast";
/// Platforma manifestu Jarva na platformę pixi.lock (Windows arm64 bierze paczki win-64 w emulacji, I27).
pub const PLATFORMY_PIXI: [(&str, &str); 5] = [
    ("windows-x64", "win-64"),
    ("windows-arm64", "win-64"),
    ("macos-arm64", "osx-arm64"),
    ("linux-x64", "linux-64"),
    ("linux-arm64", "linux-aarch64"),
];
/// Rozpakowana paczka conda ≈ jej `size` z pixi.lock × WSP_CONDA.
pub const WSP_CONDA: f64 = 2.5;
/// Języki paczki tesseract ≈ jej `size` × WSP_JEZYKOW (zmierzone 2026-10-25 na Windows 11 x64).
pub const WSP_JEZYKOW: f64 = 2.0;
/// Wzór nagłówka platformy w environments.default.packages.
pub const WZOR_PLATFORMY_LOCKA: &str = r"^ {6}([A-Za-z0-9_-]+):\s*$";
/// Wzór paczki środowiska w environments.default.packages.
pub const WZOR_PACZKI_SRODOWISKA: &str = r"^ {6}- (?:conda|pypi): (\S+)\s*$";
/// Wzór nagłówka paczki w packages.
pub const WZOR_PACZKI: &str = r"^- (?:conda|pypi): (\S+)\s*$";
/// Wzór pola size paczki w packages.
pub const WZOR_ROZMIARU: &str = r"^  size: (\d+)\s*$";

/// Ścieżka projektu pixi względem katalogu kodu Jarva (`Path("vendor") / "pixi" / "tesseract"`).
pub fn sciezka_projektu() -> PathBuf {
    zlacz_wiele(Path::new(PROJEKT[0]), &[PROJEKT[1], PROJEKT[2]])
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    system::pathlib(wynik.as_os_str())
}

/// `str(p)` bez normalizacji: ścieżki z `pathlib.Path` są już normalne, a napis ma zostać taki, jak podano.
fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `hashlib.sha256(Path(p).read_bytes()).hexdigest()`.
pub fn sha256(p: &Path) -> Result<String, Blad> {
    let p = system::pathlib(p.as_os_str());
    let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    let mut skrot = Sha256::new();
    skrot.update(&dane);
    let wynik = skrot.finalize();
    let mut hex = String::with_capacity(wynik.len() * 2);
    for bajt in wynik {
        let _ = write!(&mut hex, "{bajt:02x}");
    }
    Ok(hex)
}

/// Projekt pixi w kodzie Jarva albo None (wersja bez Tesseracta z pixi).
pub fn projekt(app: &Path) -> Option<PathBuf> {
    let app = system::pathlib(app.as_os_str());
    let p = zlacz_wiele(&app, &PROJEKT);
    if PLIKI_PROJEKTU.iter().all(|f| zlacz(&p, f).is_file()) {
        Some(p)
    } else {
        None
    }
}

/// Wersja Tesseracta z pixi.toml (`tesseract = "==5.5.3"`).
pub fn wersja(app: &Path) -> Result<String, Blad> {
    let app = system::pathlib(app.as_os_str());
    let p = zlacz_wiele(&app, &[PROJEKT[0], PROJEKT[1], PROJEKT[2], "pixi.toml"]);
    let dane = match fs::read(&p) {
        Ok(dane) => dane,
        Err(_) => return Ok("?".to_owned()),
    };
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    let tekst = nowe_linie(tekst);
    for linia in tekst.lines() {
        if system::py_strip(linia).starts_with("tesseract") && linia.contains('=') {
            let wartosc = linia.split_once('=').map_or("", |(_, po)| po);
            let wartosc = system::py_strip(wartosc)
                .trim_matches('"')
                .trim_start_matches('=')
                .trim_matches(system::py_isspace);
            return Ok(if wartosc.is_empty() {
                "?".to_owned()
            } else {
                wartosc.to_owned()
            });
        }
    }
    Ok("?".to_owned())
}

/// `<program>/narzedzia/tesseract/<12 znaków sha256 locka>`.
pub fn katalog(u: &Uklad, app: &Path) -> Result<PathBuf, Blad> {
    let app = system::pathlib(app.as_os_str());
    let lock = zlacz_wiele(&app, &[PROJEKT[0], PROJEKT[1], PROJEKT[2], "pixi.lock"]);
    let suma = sha256(&lock)?;
    Ok(zlacz_wiele(
        &u.program,
        &["narzedzia", "tesseract", &suma[..12]],
    ))
}

/// Katalog środowiska pixi w katalogu instalacji.
pub fn srodowisko_pixi(kat: &Path) -> PathBuf {
    let kat = system::pathlib(kat.as_os_str());
    zlacz_wiele(&kat, &[".pixi", "envs", "default"])
}

/// Program Tesseracta w środowisku pixi.
pub fn program(kat: &Path) -> PathBuf {
    let env = srodowisko_pixi(kat);
    if WINDOWS {
        zlacz_wiele(&env, &["Library", "bin", "tesseract.exe"])
    } else {
        zlacz_wiele(&env, &["bin", "tesseract"])
    }
}

/// Katalogi tessdata paczki: na Windows conda ma konfiguracje w Library/share/tessdata, a języki w share/tessdata
/// (sprawdzone 2026-10-25, tesseract 5.5.3 he87eeb8_0); na POSIX jedno share/tessdata.
pub fn katalogi_tessdata(kat: &Path) -> Vec<PathBuf> {
    let env = srodowisko_pixi(kat);
    let kandydaci = [
        zlacz_wiele(&env, &["Library", "share", "tessdata"]),
        zlacz_wiele(&env, &["share", "tessdata"]),
    ];
    kandydaci.into_iter().filter(|k| k.is_dir()).collect()
}

fn ustaw_do_zapisu(p: &Path) -> io::Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(p, fs::Permissions::from_mode(0o600))
    }
    #[cfg(windows)]
    {
        let meta = fs::metadata(p)?;
        let mut uprawnienia = meta.permissions();
        uprawnienia.set_readonly(false);
        fs::set_permissions(p, uprawnienia)
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = p;
        Ok(())
    }
}

/// Wspólny typ błędu wywołania logu w funkcjach rdzenia.
pub type Log<'a, E> = &'a mut dyn FnMut(&str) -> Result<(), E>;

/// Konfiguracje paczki obok języków z modelu, języki paczki usunięte. True = coś zmieniono.
pub fn porzadki<E: From<Blad>>(
    kat: &Path,
    modele: &Path,
    mut log: Option<Log<'_, E>>,
) -> Result<bool, E> {
    let mut zmiana = false;
    for tessdata in katalogi_tessdata(kat) {
        zmiana |= kopiuj_konfiguracje(&tessdata, &zlacz_wiele(&system::pathlib(modele.as_os_str()), &[MODEL]))?;
        let mb = usun_jezyki(&tessdata)?;
        if mb != 0 {
            zmiana = true;
            if let Some(log) = log.as_deref_mut() {
                log(&format!(
                    "Tesseract: języki z paczki usunięte ({mb} MB); języki z modelu {MODEL} (pol, eng, osd)"
                ))?;
            }
        }
    }
    Ok(zmiana)
}

/// Wpis `tesseract` dla narzedzia.json: bez katalogu w PATH (bin-floty ma shim `tesseract`), program i języki.
pub fn wpis_spisu(app: &Path, kat: &Path, modele: &Path) -> Result<Value, Blad> {
    let mut env = Map::new();
    env.insert(
        "TESSDATA_PREFIX".to_owned(),
        Value::String(tekst(&zlacz_wiele(
            &system::pathlib(modele.as_os_str()),
            &[MODEL],
        ))),
    );
    let mut wpis = Map::new();
    wpis.insert("wersja".to_owned(), Value::String(wersja(app)?));
    wpis.insert("katalog".to_owned(), Value::String(tekst(kat)));
    wpis.insert("program".to_owned(), Value::String(tekst(&program(kat))));
    wpis.insert("bin".to_owned(), Value::Array(Vec::new()));
    wpis.insert("env".to_owned(), Value::Object(env));
    Ok(Value::Object(wpis))
}

fn ustaw_zmienna(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

/// Środowisko pixi: bez PIXI_*, RATTLER_*, CONDA_* i MAMBA_* właściciela, zmienne z manifestu (PIXI_NO_TELEMETRY,
/// PIXI_NO_CONFIG), cache i PIXI_HOME w katalogu Jarva.
pub fn env_pixi(
    u: &Uklad,
    env_narzedzia: &[(String, String)],
    baza: &[(String, String)],
) -> Vec<(String, String)> {
    let mut env: Vec<(String, String)> = Vec::new();
    for (k, v) in baza {
        let duza = k.to_uppercase();
        if duza.starts_with("PIXI_")
            || duza.starts_with("RATTLER_")
            || duza.starts_with("CONDA_")
            || duza.starts_with("MAMBA_")
            || srodowisko::OBCE.iter().any(|o| o.to_uppercase() == duza)
        {
            continue;
        }
        env.push((k.clone(), v.clone()));
    }
    for (k, v) in env_narzedzia {
        ustaw_zmienna(&mut env, k, v);
    }
    let cache = system::pathlib(u.cache.as_os_str());
    let cache_pixi = tekst(&zlacz(&cache, "pixi"));
    let pixi_home = tekst(&zlacz(&cache, "pixi-home"));
    // PIXI_NO_PROGRESS przyjmuje tylko true/false (pixi 0.83.0: „invalid value '1' for '--no-progress'”)
    for (k, v) in [
        ("PIXI_NO_TELEMETRY", "1".to_owned()),
        ("PIXI_NO_CONFIG", "1".to_owned()),
        ("PIXI_CACHE_DIR", cache_pixi.clone()),
        ("RATTLER_CACHE_DIR", cache_pixi),
        ("PIXI_HOME", pixi_home),
        ("PIXI_NO_PROGRESS", "true".to_owned()),
        ("NO_COLOR", "1".to_owned()),
    ] {
        ustaw_zmienna(&mut env, k, &v);
    }
    if WINDOWS {
        ustaw_zmienna(&mut env, "NoDefaultCurrentDirectoryInExePath", "1");
    }
    env
}

/// Tesseract z pixi.lock tej wersji już jest (znacznik z sumą locka i program).
pub fn gotowy(kat: &Path, suma_locka: &str) -> bool {
    let kat = system::pathlib(kat.as_os_str());
    let znacznik = srodowisko::wczytaj_json(&zlacz(&kat, ZNACZNIK));
    let zgadza_sie = znacznik
        .as_object()
        .and_then(|m| m.get("lock_sha256"))
        .and_then(Value::as_str)
        == Some(suma_locka);
    zgadza_sie && program(&kat).is_file()
}

/// Tesseract z pixi.lock tej wersji już jest (znacznik z sumą locka i program).
pub fn zainstalowany(u: &Uklad, app: &Path) -> Result<bool, Blad> {
    let Some(zrodlo) = projekt(app) else {
        return Ok(false);
    };
    let suma = sha256(&zlacz(&zrodlo, "pixi.lock"))?;
    let kat = katalog(u, app)?;
    Ok(gotowy(&kat, &suma))
}

fn dopasuj_platforme_locka(linia: &str) -> Option<&str> {
    let reszta = linia.strip_prefix("      ")?;
    let (nazwa, reszta) = reszta.split_once(':')?;
    if nazwa.is_empty()
        || !nazwa
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return None;
    }
    if reszta.chars().all(system::py_isspace) {
        Some(nazwa)
    } else {
        None
    }
}

fn dopasuj_token(reszta: &str) -> Option<&str> {
    let koniec = reszta
        .char_indices()
        .find(|(_, c)| system::py_isspace(*c))
        .map_or(reszta.len(), |(i, _)| i);
    if koniec == 0 {
        return None;
    }
    if reszta[koniec..].chars().all(system::py_isspace) {
        Some(&reszta[..koniec])
    } else {
        None
    }
}

fn dopasuj_paczke_srodowiska(linia: &str) -> Option<&str> {
    let reszta = linia.strip_prefix("      - ")?;
    let reszta = reszta
        .strip_prefix("conda: ")
        .or_else(|| reszta.strip_prefix("pypi: "))?;
    dopasuj_token(reszta)
}

fn dopasuj_paczke(linia: &str) -> Option<&str> {
    let reszta = linia.strip_prefix("- ")?;
    let reszta = reszta
        .strip_prefix("conda: ")
        .or_else(|| reszta.strip_prefix("pypi: "))?;
    dopasuj_token(reszta)
}

fn dopasuj_rozmiar(linia: &str) -> Option<i64> {
    let reszta = linia.strip_prefix("  size: ")?;
    let koniec = reszta.bytes().take_while(u8::is_ascii_digit).count();
    if koniec == 0 {
        return None;
    }
    if !reszta[koniec..].chars().all(system::py_isspace) {
        return None;
    }
    reszta[..koniec].parse().ok()
}

fn platforma_pixi(platforma: &str) -> &str {
    PLATFORMY_PIXI
        .iter()
        .find(|(nazwa, _)| *nazwa == platforma)
        .map_or("", |(_, pixi)| *pixi)
}

/// (wszystkie paczki, sama paczka tesseract) w bajtach z pixi.lock: paczki środowiska default dla platformy pixi
/// (PLATFORMY_PIXI) i ich pole `size`. Bez locka albo bez pól size: (0, 0).
pub fn rozmiary_paczek(app: &Path, platforma: &str) -> Result<(i64, i64), Blad> {
    let app = system::pathlib(app.as_os_str());
    let lock = zlacz_wiele(&app, &[PROJEKT[0], PROJEKT[1], PROJEKT[2], "pixi.lock"]);
    let dane = match fs::read(&lock) {
        Ok(dane) => dane,
        Err(_) => return Ok((0, 0)),
    };
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    let tekst = nowe_linie(tekst);
    let cel = platforma_pixi(platforma);
    let mut sekcja = "";
    let mut platforma_locka = "";
    let mut paczka = "";
    let mut adresy: HashSet<String> = HashSet::new();
    let mut rozmiary: HashMap<String, i64> = HashMap::new();
    for linia in tekst.lines() {
        if !linia.is_empty() && !linia.starts_with(' ') && !linia.starts_with('-') {
            sekcja = linia.split_once(':').map_or(linia, |(nazwa, _)| nazwa);
            continue;
        }
        if sekcja == "environments" {
            if let Some(nazwa) = dopasuj_platforme_locka(linia) {
                platforma_locka = nazwa;
            } else if let Some(adres) = dopasuj_paczke_srodowiska(linia)
                && platforma_locka == cel
            {
                adresy.insert(adres.to_owned());
            }
        } else if sekcja == "packages" {
            if let Some(adres) = dopasuj_paczke(linia) {
                paczka = adres;
            } else if let Some(rozmiar) = dopasuj_rozmiar(linia)
                && !paczka.is_empty()
            {
                rozmiary.insert(paczka.to_owned(), rozmiar);
            }
        }
    }
    let razem: i64 = adresy
        .iter()
        .map(|adres| rozmiary.get(adres).copied().unwrap_or(0))
        .sum();
    let sam: i64 = adresy
        .iter()
        .filter(|adres| {
            adres
                .rsplit('/')
                .next()
                .unwrap_or(adres)
                .starts_with("tesseract-")
        })
        .map(|adres| rozmiary.get(adres).copied().unwrap_or(0))
        .sum();
    Ok((razem, sam))
}

/// (cache pixi, środowisko w czasie instalacji, środowisko po porządkach) w bajtach z rozmiarów paczek z pixi.lock:
/// cache to paczki rozpakowane (× WSP_CONDA). Środowisko dzieli pliki z cache (pixi robi twarde dowiązania na NTFS
/// i ext4, klony na APFS; zmierzone 2026-10-25 na Windows 11: 166 z 169 MB), więc w trakcie zajmuje najwyżej tyle,
/// ile zostaje po porządkach: paczki bez języków paczki tesseract (× WSP_JEZYKOW), które usuwa usun_jezyki.
pub fn miejsce(app: &Path, platforma: &str) -> Result<(i64, i64, i64), Blad> {
    let (razem, sam) = rozmiary_paczek(app, platforma)?;
    let cache = (razem as f64 * WSP_CONDA) as i64;
    let zostaje = ((razem as f64 * WSP_CONDA - sam as f64 * WSP_JEZYKOW) as i64).max(0);
    Ok((cache, zostaje, zostaje))
}

fn zajety(blad: &Blad) -> bool {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety,
            ..
        } => true,
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::WouldBlock,
        _ => false,
    }
}

fn ponow(
    op: impl Fn() -> io::Result<()>,
    sciezka: &Path,
    zostalo: &mut usize,
) {
    if op().is_ok() {
        return;
    }
    if ustaw_do_zapisu(sciezka).is_err() || op().is_err() {
        *zostalo += 1;
    }
}

fn usun_drzewo_ponow_wewnatrz(sciezka: &Path, meta: &fs::Metadata, zostalo: &mut usize) {
    if przenosne::jest_dowiazaniem(sciezka) {
        let op = || {
            if WINDOWS && sciezka.is_dir() {
                fs::remove_dir(sciezka)
            } else {
                fs::remove_file(sciezka)
            }
        };
        ponow(op, sciezka, zostalo);
        return;
    }
    if meta.is_dir() {
        let wpisy = match fs::read_dir(sciezka) {
            Ok(wpisy) => Some(wpisy),
            Err(_) => {
                if ustaw_do_zapisu(sciezka).is_ok() {
                    fs::read_dir(sciezka).ok()
                } else {
                    None
                }
            }
        };
        let Some(wpisy) = wpisy else {
            *zostalo += 1;
            return;
        };
        for wpis in wpisy {
            match wpis {
                Ok(wpis) => {
                    let dziecko = wpis.path();
                    match fs::symlink_metadata(&dziecko) {
                        Ok(meta) => usun_drzewo_ponow_wewnatrz(&dziecko, &meta, zostalo),
                        Err(_) => ponow(|| fs::remove_file(&dziecko), &dziecko, zostalo),
                    }
                }
                Err(_) => *zostalo += 1,
            }
        }
        ponow(|| fs::remove_dir(sciezka), sciezka, zostalo);
    } else {
        ponow(|| fs::remove_file(sciezka), sciezka, zostalo);
    }
}

fn usun_drzewo_ponow(sciezka: &Path, zostalo: &mut usize) -> Result<(), Blad> {
    let meta = fs::symlink_metadata(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    if meta.file_type().is_symlink() {
        return Err(Blad::komunikat(
            Rodzaj::System,
            "Cannot call rmtree on a symbolic link",
        ));
    }
    usun_drzewo_ponow_wewnatrz(sciezka, &meta, zostalo);
    Ok(())
}

fn usun_z_ponowieniem(op: impl Fn() -> io::Result<()>, sciezka: &Path) -> Result<(), Blad> {
    if op().is_err() {
        ustaw_do_zapisu(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
        op().map_err(|e| Blad::systemu(e, sciezka))?;
    }
    Ok(())
}

fn usun_drzewo(sciezka: &Path) -> Result<(), Blad> {
    let meta = fs::symlink_metadata(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
    if meta.file_type().is_symlink() {
        return Err(Blad::komunikat(
            Rodzaj::System,
            "Cannot call rmtree on a symbolic link",
        ));
    }
    usun_drzewo_wewnatrz(sciezka, &meta)
}

fn usun_drzewo_wewnatrz(sciezka: &Path, meta: &fs::Metadata) -> Result<(), Blad> {
    if przenosne::jest_dowiazaniem(sciezka) {
        let op = || {
            if WINDOWS && sciezka.is_dir() {
                fs::remove_dir(sciezka)
            } else {
                fs::remove_file(sciezka)
            }
        };
        return usun_z_ponowieniem(op, sciezka);
    }
    if meta.is_dir() {
        let wpisy = match fs::read_dir(sciezka) {
            Ok(wpisy) => wpisy,
            Err(_) => {
                ustaw_do_zapisu(sciezka).map_err(|e| Blad::systemu(e, sciezka))?;
                fs::read_dir(sciezka).map_err(|e| Blad::systemu(e, sciezka))?
            }
        };
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| Blad::systemu(e, sciezka))?;
            let dziecko = wpis.path();
            let meta = fs::symlink_metadata(&dziecko).map_err(|e| Blad::systemu(e, &dziecko))?;
            usun_drzewo_wewnatrz(&dziecko, &meta)?;
        }
        usun_z_ponowieniem(|| fs::remove_dir(sciezka), sciezka)
    } else {
        usun_z_ponowieniem(|| fs::remove_file(sciezka), sciezka)
    }
}

/// Cache paczek pixi (`<cache>/pixi`, PIXI_CACHE_DIR i RATTLER_CACHE_DIR z env_pixi) po udanej instalacji
/// (docstring modułu), pod zamkiem ZAMEK bez czekania: zajęty = drugi instalator właśnie robi `pixi install`, więc
/// cache zostaje. Plik, którego nie da się usunąć (zajęty na Windows), zostaje do następnej instalacji. True = cache
/// usunięty cały.
pub fn sprzatnij_cache<E: From<Blad>>(u: &Uklad, log: Log<'_, E>) -> Result<bool, E> {
    let cache = system::pathlib(u.cache.as_os_str());
    let kat = zlacz(&cache, "pixi");
    if !kat.is_dir() {
        return Ok(false);
    }
    let zamek_sciezka = zlacz(&system::pathlib(u.stan.as_os_str()), ZAMEK);
    let blokada = match Zamek::new(&zamek_sciezka, false).zajmij(&mut || Ok(())) {
        Ok(blokada) => blokada,
        Err(blad) if zajety(&blad) => {
            log("Tesseract: cache paczek pixi zostaje do następnej instalacji (drugi instalator właśnie instaluje Tesseracta)")?;
            return Ok(false);
        }
        Err(blad) => return Err(E::from(blad)),
    };
    let mut zostalo = 0usize;
    let wynik = usun_drzewo_ponow(&kat, &mut zostalo);
    let zwolnienie = blokada.zwolnij();
    if let Err(blad) = zwolnienie {
        return Err(E::from(blad));
    }
    wynik?;
    if zostalo != 0 {
        log(&format!(
            "Tesseract: {zostalo} plików cache pixi zostaje (zajęte), usunie je następna instalacja"
        ))?;
    } else {
        log("Tesseract: cache paczek pixi usunięty (środowisko zostaje, znacznik pomija pixi w kolejnym przebiegu)")?;
    }
    Ok(zostalo == 0)
}

fn zbierz_pliki(
    katalog: &Path,
    wzgledna: &Path,
    wynik: &mut Vec<(PathBuf, PathBuf)>,
) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let sciezka = wpis.path();
        let rel = wzgledna.join(wpis.file_name());
        let meta = fs::symlink_metadata(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
        if przenosne::jest_dowiazaniem(&sciezka) {
            if sciezka.is_file() {
                wynik.push((sciezka, rel));
            }
        } else if meta.is_dir() {
            zbierz_pliki(&sciezka, &rel, wynik)?;
        } else if meta.is_file() {
            wynik.push((sciezka, rel));
        }
    }
    Ok(())
}

/// configs/, tessconfigs/ i pdf.ttf z paczki do katalogu języków (tylko przy innej treści). True = zmiana.
pub fn kopiuj_konfiguracje(zrodlo: &Path, cel: &Path) -> Result<bool, Blad> {
    let zrodlo = system::pathlib(zrodlo.as_os_str());
    let cel = system::pathlib(cel.as_os_str());
    let mut zmiana = false;
    for nazwa in KONFIGURACJE {
        let z = zlacz(&zrodlo, nazwa);
        if !z.exists() {
            continue;
        }
        let mut pliki: Vec<(PathBuf, PathBuf)> = Vec::new();
        if z.is_file() {
            pliki.push((z, PathBuf::from(nazwa)));
        } else if z.is_dir() {
            zbierz_pliki(&z, Path::new(nazwa), &mut pliki)?;
        }
        pliki.sort_by_key(|(p, _)| system::normcase(p.as_os_str()));
        for (p, rel) in pliki {
            let c = system::pathlib(cel.join(&rel).as_os_str());
            let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
            if c.is_file() {
                let obecne = fs::read(&c).map_err(|e| Blad::systemu(e, &c))?;
                if obecne == dane {
                    continue;
                }
            }
            przenosne::zapisz_atomowo(&c, &dane, None, 20)?;
            zmiana = true;
        }
    }
    Ok(zmiana)
}

fn zaokraglij_python(x: f64) -> i64 {
    x.round_ties_even() as i64
}

/// Usuwa pliki .traineddata ze środowiska pixi (języki bierzemy z modelu tessdata-fast); zwraca liczbę MB.
pub fn usun_jezyki(tessdata: &Path) -> Result<i64, Blad> {
    let tessdata = system::pathlib(tessdata.as_os_str());
    let Ok(wpisy) = fs::read_dir(&tessdata) else {
        return Ok(0);
    };
    let mut pliki: Vec<PathBuf> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name();
        let nazwa_tekst = nazwa.to_string_lossy();
        let pasuje = if WINDOWS {
            nazwa_tekst.to_lowercase().ends_with(".traineddata")
        } else {
            nazwa_tekst.ends_with(".traineddata")
        };
        if pasuje {
            pliki.push(wpis.path());
        }
    }
    pliki.sort_by_key(|p| system::normcase(p.as_os_str()));
    let mut razem: i64 = 0;
    for p in pliki {
        let Ok(meta) = fs::metadata(&p) else {
            continue;
        };
        razem += meta.len() as i64;
        if ustaw_do_zapisu(&p).is_err() {
            continue;
        }
        let _ = fs::remove_file(&p);
    }
    Ok(zaokraglij_python(razem as f64 / 1e6))
}

/// Dane instalacji Tesseracta: katalogi, projekt, pixi, otoczenie i platforma.
#[derive(Debug)]
pub struct Instalacja<'a> {
    pub u: &'a Uklad,
    pub app: &'a Path,
    pub pixi: &'a Path,
    pub env_narzedzia: &'a [(String, String)],
    pub platforma: &'a str,
    pub modele: &'a Path,
    pub baza_env: &'a [(String, String)],
}

/// Znacznik instalacji w formacie `json.dumps({...}, indent=2) + "\n"` (kolejność kluczy jak w Pythonie).
fn json_znacznika(suma: &str, wersja: &str, platforma: &str) -> String {
    let napis = |s: &str| {
        let mut wynik = String::with_capacity(s.len() + 2);
        wynik.push('"');
        for z in s.chars() {
            match z {
                '"' => wynik.push_str("\\\""),
                '\\' => wynik.push_str("\\\\"),
                '\u{08}' => wynik.push_str("\\b"),
                '\u{09}' => wynik.push_str("\\t"),
                '\u{0a}' => wynik.push_str("\\n"),
                '\u{0c}' => wynik.push_str("\\f"),
                '\u{0d}' => wynik.push_str("\\r"),
                z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
                z if z.is_ascii() => wynik.push(z),
                z => {
                    let k = z as u32;
                    if k < 0x10000 {
                        wynik.push_str(&format!("\\u{k:04x}"));
                    } else {
                        let k = k - 0x10000;
                        let wysoki = 0xD800 + (k >> 10);
                        let niski = 0xDC00 + (k & 0x3FF);
                        wynik.push_str(&format!("\\u{wysoki:04x}\\u{niski:04x}"));
                    }
                }
            }
        }
        wynik.push('"');
        wynik
    };
    format!(
        "{{\n  \"lock_sha256\": {},\n  \"wersja\": {},\n  \"platforma\": {}\n}}\n",
        napis(suma),
        napis(wersja),
        napis(platforma)
    )
}

fn czy_word(z: char) -> bool {
    z.is_alphanumeric() || z == '_'
}

/// `_bez_sekretow` z hermes.py: hasło albo token w adresie (https://ktoś:token@…) nie trafia do logu.
fn bez_sekretow(tekst: &str) -> String {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0;
    while i < znaki.len() {
        let mut j = i;
        while j < znaki.len() && czy_word(znaki[j].1) {
            j += 1;
        }
        if j > i && j < znaki.len() && tekst[znaki[j].0..].starts_with("://") {
            let po = znaki[j].0 + 3;
            let mut k = po;
            let mut ma_znak = false;
            let mut malpa = None;
            while k < tekst.len() {
                let c = tekst[k..].chars().next().unwrap_or_default();
                if c == '/' || system::py_isspace(c) || c == '@' {
                    if c == '@' && ma_znak {
                        malpa = Some(k);
                    }
                    break;
                }
                ma_znak = true;
                k += c.len_utf8();
            }
            if let Some(malpa) = malpa {
                wynik.push_str(&tekst[znaki[i].0..po]);
                wynik.push_str("***@");
                let po_malpie = malpa + 1;
                i = znaki
                    .iter()
                    .position(|(b, _)| *b >= po_malpie)
                    .unwrap_or(znaki.len());
                continue;
            }
        }
        wynik.push(znaki[i].1);
        i += 1;
    }
    wynik
}


/// `_ANSI.sub("", tekst)` z hermes.py: kolory i czyszczenie linii poza logiem.
fn usun_ansi(tekst: &str) -> String {
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == 0x1b && i + 1 < bajty.len() && bajty[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bajty.len() && matches!(bajty[j], b'0'..=b'9' | b';' | b'?') {
                j += 1;
            }
            if j < bajty.len() && bajty[j].is_ascii_alphabetic() {
                i = j + 1;
                continue;
            }
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

/// `_POSTEP.search(linia)` z hermes.py: `\d{1,3}%`.
fn zawiera_postep(linia: &str) -> bool {
    let mut poprzedni: Option<char> = None;
    for z in linia.chars() {
        if z == '%' && poprzedni_digit(poprzedni) {
            return true;
        }
        poprzedni = Some(z);
    }
    false
}

fn poprzedni_digit(poprzedni: Option<char>) -> bool {
    poprzedni.is_some_and(|z| z.is_ascii_digit())
}

struct CzytnikLinii<R: Read> {
    zrodlo: R,
    bufor: Vec<u8>,
    eof: bool,
}

impl<R: Read> CzytnikLinii<R> {
    fn nowy(zrodlo: R) -> Self {
        CzytnikLinii {
            zrodlo,
            bufor: Vec::new(),
            eof: false,
        }
    }

    fn nastepna(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some((koniec, dlugosc)) = znajdz_koniec(&self.bufor, self.eof) {
                let linia = self.bufor[..koniec].to_vec();
                self.bufor.drain(..koniec + dlugosc);
                return Ok(Some(linia));
            }
            if self.eof {
                if self.bufor.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(std::mem::take(&mut self.bufor)));
            }
            let mut kawalek = [0u8; 4096];
            let n = self.zrodlo.read(&mut kawalek)?;
            if n == 0 {
                self.eof = true;
            } else {
                self.bufor.extend_from_slice(&kawalek[..n]);
            }
        }
    }
}

fn znajdz_koniec(bufor: &[u8], eof: bool) -> Option<(usize, usize)> {
    for (i, &bajt) in bufor.iter().enumerate() {
        if bajt == b'\n' {
            return Some((i, 1));
        }
        if bajt == b'\r' {
            if let Some(&nastepny) = bufor.get(i + 1) {
                return Some((i, if nastepny == b'\n' { 2 } else { 1 }));
            }
            if eof {
                return Some((i, 1));
            }
            return None;
        }
    }
    None
}

fn czytaj_linie_z_strumienia<R: Read + Send + 'static>(
    zrodlo: R,
    nadawca: mpsc::Sender<io::Result<String>>,
) -> io::Result<()> {
    let mut czytnik = CzytnikLinii::nowy(zrodlo);
    loop {
        match czytnik.nastepna() {
            Ok(Some(linia)) => {
                let tekst = String::from_utf8_lossy(&linia).into_owned();
                if nadawca.send(Ok(tekst)).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(blad) => {
                let _ = nadawca.send(Err(blad));
                break;
            }
        }
    }
    Ok(())
}

fn czytaj_wszystko(mut strumien: Option<impl Read>) -> io::Result<Vec<u8>> {
    let mut bajty = Vec::new();
    if let Some(s) = strumien.as_mut() {
        s.read_to_end(&mut bajty)?;
    }
    Ok(bajty)
}

fn kod_wyjscia(status: ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

fn skroc_znaki(s: &str, max: usize) -> String {
    s.chars().take(max).collect()
}

#[cfg(windows)]
fn ma_konsole() -> bool {
    // SAFETY: GetConsoleWindow nie przyjmuje wskaźników i zwraca uchwyt okna albo NULL.
    let okno = unsafe { windows_sys::Win32::System::Console::GetConsoleWindow() };
    !okno.is_null()
}

fn zakoncz_proces(proces: &mut Child) {
    if proces.try_wait().ok().flatten().is_some() {
        return;
    }
    #[cfg(unix)]
    {
        let pid = proces.id() as i32;
        // SAFETY: pid to nasz proces potomny w nowej grupie procesów.
        unsafe {
            libc::kill(-pid, libc::SIGTERM);
        }
        let koniec = Instant::now() + Duration::from_secs(5);
        loop {
            match proces.try_wait() {
                Ok(Some(_)) => break,
                _ if Instant::now() < koniec => thread::sleep(Duration::from_millis(20)),
                _ => {
                    // SAFETY: pid to nasz proces potomny w nowej grupie procesów.
                    unsafe {
                        libc::kill(-pid, libc::SIGKILL);
                    }
                    break;
                }
            }
        }
        let _ = proces.kill();
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let system_root = std::env::var_os("SystemRoot")
            .filter(|w| !w.is_empty())
            .unwrap_or_else(|| OsString::from(r"C:\Windows"));
        let taskkill = PathBuf::from(system_root).join("System32").join("taskkill.exe");
        let pid = proces.id().to_string();
        let _ = Command::new(taskkill)
            .arg("/PID")
            .arg(pid)
            .arg("/T")
            .arg("/F")
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW)
            .status();
        let _ = proces.kill();
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = proces.kill();
    }
    let _ = proces.wait();
}

fn uruchom_strumien<E: From<Blad>>(
    argv: &[OsString],
    cwd: &Path,
    env: &[(String, String)],
    log: Log<'_, E>,
) -> Result<(i32, Vec<String>), E> {
    let nazwa_programu = argv.first().cloned().unwrap_or_default();
    let mut polecenie = Command::new(&nazwa_programu);
    polecenie.args(argv.iter().skip(1));
    polecenie.current_dir(cwd);
    polecenie.env_clear();
    polecenie.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    polecenie.stdin(Stdio::null());
    polecenie.stdout(Stdio::piped());
    polecenie.stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        polecenie.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        let flagi = if ma_konsole() {
            0
        } else {
            windows_sys::Win32::System::Threading::CREATE_NO_WINDOW
        };
        polecenie.creation_flags(flagi);
    }
    let mut proces = match polecenie.spawn() {
        Ok(proces) => proces,
        Err(blad) => {
            let nazwa = system::nazwa(&system::pathlib(nazwa_programu.as_os_str()))
                .to_string_lossy()
                .into_owned();
            let tekst_bledu = Blad::systemu(blad, Path::new(&nazwa_programu)).to_string();
            return Err(E::from(Blad::komunikat(
                Rodzaj::Hermes,
                format!("Nie uruchomię {nazwa}: {tekst_bledu}"),
            )));
        }
    };
    let (nadawca, odbiorca) = mpsc::channel::<io::Result<String>>();
    let mut watki = Vec::new();
    if let Some(stdout) = proces.stdout.take() {
        let nadawca = nadawca.clone();
        watki.push(thread::spawn(move || {
            czytaj_linie_z_strumienia(stdout, nadawca)
        }));
    }
    if let Some(stderr) = proces.stderr.take() {
        let nadawca = nadawca.clone();
        watki.push(thread::spawn(move || {
            czytaj_linie_z_strumienia(stderr, nadawca)
        }));
    }
    drop(nadawca);
    let mut ogon: VecDeque<String> = VecDeque::new();
    let mut ostatni_postep: Option<Instant> = None;
    let mut blad_logu: Option<E> = None;
    let mut blad_czytania: Option<io::Error> = None;
    for wynik in odbiorca {
        let surowa = match wynik {
            Ok(surowa) => surowa,
            Err(blad) => {
                blad_czytania = Some(blad);
                break;
            }
        };
        let bez_ansi = usun_ansi(&surowa);
        let przycieta = bez_ansi.trim_end_matches(system::py_isspace);
        let linia = bez_sekretow(przycieta);
        if linia.trim_matches(system::py_isspace).is_empty() {
            continue;
        }
        if ogon.len() == 40 {
            ogon.pop_front();
        }
        ogon.push_back(linia.clone());
        if zawiera_postep(&linia) && !linia.contains("100%") {
            let teraz = Instant::now();
            if let Some(ostatni) = ostatni_postep
                && teraz.duration_since(ostatni) < Duration::from_secs(5)
            {
                continue;
            }
            ostatni_postep = Some(teraz);
        }
        if let Err(blad) = log(&format!("    {linia}")) {
            blad_logu = Some(blad);
            break;
        }
    }
    if blad_logu.is_some() || blad_czytania.is_some() {
        zakoncz_proces(&mut proces);
        for watek in watki {
            let _ = watek.join();
        }
        if let Some(blad) = blad_logu {
            return Err(blad);
        }
        return Err(E::from(Blad::bez_sciezki(
            blad_czytania.unwrap_or_else(|| io::Error::other("odczyt wyjścia")),
        )));
    }
    for watek in watki {
        let _ = watek.join();
    }
    let status = match proces.wait() {
        Ok(status) => status,
        Err(blad) => return Err(E::from(Blad::bez_sciezki(blad))),
    };
    Ok((kod_wyjscia(status), ogon.into_iter().collect()))
}

/// Tesseract z pixi.lock do `<program>/narzedzia/tesseract/<skrót locka>`; zwraca (wpis narzedzia.json, czy
/// coś zainstalowano). Gotowa instalacja (znacznik z tą samą sumą locka) = bez pixi i bez sieci.
pub fn zainstaluj<E: From<Blad>>(
    dane: &Instalacja<'_>,
    log: Log<'_, E>,
) -> Result<(Value, bool), E> {
    let u = dane.u;
    let app = dane.app;
    let pixi = dane.pixi;
    let env_narzedzia = dane.env_narzedzia;
    let platforma = dane.platforma;
    let modele = dane.modele;
    let baza_env = dane.baza_env;
    let zrodlo = match projekt(app) {
        Some(zrodlo) => zrodlo,
        None => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::Tesseract,
                format!("brak projektu {} w kodzie Jarva", tekst(&sciezka_projektu())),
            )));
        }
    };
    let suma = sha256(&zlacz(&zrodlo, "pixi.lock"))?;
    let kat = katalog(u, app)?;
    if gotowy(&kat, &suma) {
        let spis = wpis_spisu(app, &kat, modele)?;
        let zmiana = porzadki(&kat, modele, Some(&mut *log))?;
        return Ok((spis, zmiana));
    }
    if !system::pathlib(pixi.as_os_str()).is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Tesseract,
            format!(
                "brak programu pixi ({}): krok narzędzi się nie wykonał",
                tekst(pixi)
            ),
        )));
    }
    let zamek_sciezka = zlacz(&system::pathlib(u.stan.as_os_str()), ZAMEK);
    let blokada = Zamek::new(&zamek_sciezka, true).zajmij(&mut || Ok(()))?;
    let wynik_wewnatrz: Result<(), E> = (|| {
        if kat.exists() && !gotowy(&kat, &suma) {
            log("Tesseract: resztka przerwanej instalacji, instaluję od nowa")?;
            usun_drzewo(&kat)?;
        }
        for rel in PLIKI_PROJEKTU {
            let zrodlo_rel = zlacz(&zrodlo, rel);
            let dane = fs::read(&zrodlo_rel).map_err(|e| Blad::systemu(e, &zrodlo_rel))?;
            let cel = zlacz(&kat, rel);
            przenosne::zapisz_atomowo(&cel, &dane, None, 20)?;
        }
        let mut argv: Vec<OsString> = vec![
            pixi.as_os_str().to_os_string(),
            OsString::from("install"),
            OsString::from("--locked"),
            OsString::from("--manifest-path"),
            zlacz(&kat, "pixi.toml").into_os_string(),
        ];
        if platforma == "windows-arm64" {
            argv.push(OsString::from("--platform"));
            argv.push(OsString::from("win-64"));
        }
        log(&format!(
            "Tesseract {}: pixi install --locked (paczki conda-forge z sumami z pixi.lock)…",
            wersja(app)?
        ))?;
        let env = env_pixi(u, env_narzedzia, baza_env);
        let (kod, ogon) = uruchom_strumien(&argv, &kat, &env, &mut *log)?;
        if kod != 0 || !program(&kat).is_file() {
            let start = ogon.len().saturating_sub(8);
            let ostatnie: Vec<String> = ogon[start..].iter().map(|x| format!("    {x}")).collect();
            return Err(E::from(Blad::komunikat(
                Rodzaj::Tesseract,
                format!(
                    "pixi install --locked nie przeszedł (kod {kod}); nie instaluję niczego spoza pixi.lock. \
                     Ostatnie linie:\n{}",
                    ostatnie.join("\n")
                ),
            )));
        }
        porzadki(&kat, modele, Some(&mut *log))?;
        let znacznik = json_znacznika(&suma, &wersja(app)?, platforma);
        przenosne::zapisz_atomowo(
            &zlacz(&kat, ZNACZNIK),
            znacznik.as_bytes(),
            None,
            20,
        )?;
        Ok(())
    })();
    let zwolnienie = blokada.zwolnij();
    if let Err(blad) = zwolnienie {
        return Err(E::from(blad));
    }
    wynik_wewnatrz?;
    log(&format!(
        "Tesseract {}: gotowy ({})",
        wersja(app)?,
        tekst(&program(&kat))
    ))?;
    let spis = wpis_spisu(app, &kat, modele)?;
    Ok((spis, true))
}

fn format_czas(czas: f64) -> String {
    if czas.fract() == 0.0 && czas.abs() < 1e16 {
        format!("{czas:.0}")
    } else {
        format!("{czas}")
    }
}

/// `tesseract --list-langs` z TESSDATA_PREFIX (doctor i próba po instalacji): (ok, opis).
pub fn sprawdz(
    tess: &Path,
    tessdata: &Path,
    czas: f64,
    baza: &[(String, String)],
) -> (bool, String) {
    let mut env = baza.to_vec();
    ustaw_zmienna(&mut env, "TESSDATA_PREFIX", &tekst(tessdata));
    let mut polecenie = Command::new(tess);
    polecenie.arg("--list-langs");
    polecenie.env_clear();
    polecenie.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    polecenie.stdout(Stdio::piped());
    polecenie.stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(windows_sys::Win32::System::Threading::CREATE_NO_WINDOW);
    }
    let mut proces = match polecenie.spawn() {
        Ok(proces) => proces,
        Err(blad) => {
            return (
                false,
                skroc_znaki(&Blad::systemu(blad, tess).to_string(), 200),
            );
        }
    };
    let stdout = proces.stdout.take();
    let stderr = proces.stderr.take();
    let watek_out = thread::spawn(move || czytaj_wszystko(stdout));
    let watek_err = thread::spawn(move || czytaj_wszystko(stderr));
    let limit = if czas.is_finite() && czas > 0.0 {
        Duration::from_secs_f64(czas)
    } else {
        Duration::ZERO
    };
    let koniec = Instant::now() + limit;
    let status = loop {
        match proces.try_wait() {
            Ok(Some(status)) => break Some(status),
            Ok(None) => {
                if Instant::now() >= koniec {
                    let _ = proces.kill();
                    let _ = proces.wait();
                    break None;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Err(blad) => {
                let _ = proces.kill();
                let _ = proces.wait();
                let _ = watek_out.join();
                let _ = watek_err.join();
                return (
                    false,
                    skroc_znaki(&Blad::bez_sciezki(blad).to_string(), 200),
                );
            }
        }
    };
    let wynik_out = watek_out.join().unwrap_or_else(|_| Ok(Vec::new()));
    let wynik_err = watek_err.join().unwrap_or_else(|_| Ok(Vec::new()));
    let Some(status) = status else {
        let polecenie = format!(
            "[{}, {}]",
            system::repr_napisu(&tekst(tess)),
            system::repr_napisu("--list-langs")
        );
        let komunikat = format!(
            "Command '{polecenie}' timed out after {} seconds",
            format_czas(czas)
        );
        return (false, skroc_znaki(&komunikat, 200));
    };
    let out_bajty = match wynik_out {
        Ok(bajty) => bajty,
        Err(blad) => {
            return (
                false,
                skroc_znaki(&Blad::bez_sciezki(blad).to_string(), 200),
            );
        }
    };
    let err_bajty = match wynik_err {
        Ok(bajty) => bajty,
        Err(blad) => {
            return (
                false,
                skroc_znaki(&Blad::bez_sciezki(blad).to_string(), 200),
            );
        }
    };
    let kod = kod_wyjscia(status);
    let stdout_tekst = nowe_linie(&String::from_utf8_lossy(&out_bajty)).into_owned();
    let stderr_tekst = nowe_linie(&String::from_utf8_lossy(&err_bajty)).into_owned();
    let jezyki: Vec<String> = stdout_tekst
        .lines()
        .skip(1)
        .map(|x| system::py_strip(x).to_owned())
        .filter(|x| !x.is_empty())
        .collect();
    let ok = kod == 0
        && jezyki.iter().any(|x| x == "pol")
        && jezyki.iter().any(|x| x == "eng");
    let opis = if jezyki.is_empty() {
        let blad = system::py_strip(&stderr_tekst);
        if blad.is_empty() {
            format!("kod {kod}")
        } else {
            skroc_znaki(blad, 200)
        }
    } else {
        jezyki.join(", ")
    };
    (ok, opis)
}


#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::fs;

    use super::*;
    use crate::testowe::Katalog;

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    fn uklad(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("j");
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    fn pary(pary: &[(&str, &str)]) -> Vec<(String, String)> {
        pary.iter()
            .map(|(k, v)| ((*k).to_owned(), (*v).to_owned()))
            .collect()
    }

    fn mapa(pary: &[(String, String)]) -> HashMap<String, String> {
        pary.iter().cloned().collect()
    }

    fn zrob_projekt(app: &Path, wersja_toml: &str, lock: &str) {
        let projekt = app.join(PROJEKT[0]).join(PROJEKT[1]).join(PROJEKT[2]);
        fs::create_dir_all(projekt.join(".pixi")).unwrap();
        fs::write(projekt.join("pixi.toml"), wersja_toml).unwrap();
        fs::write(projekt.join("pixi.lock"), lock).unwrap();
        fs::write(projekt.join(".pixi").join("config.toml"), "# config\n").unwrap();
    }

    #[test]
    fn sha256_i_projekt() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("abc");
        fs::write(&p, b"abc").unwrap();
        assert_eq!(
            sha256(&p).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let blad = sha256(&t.sciezka().join("nie-ma")).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::NotFound)
        );
        assert!(projekt(t.sciezka()).is_none());
        zrob_projekt(t.sciezka(), "tesseract = \"==5.5.3\"\n", "lock");
        let p = projekt(t.sciezka()).unwrap();
        assert_eq!(p, t.sciezka().join("vendor").join("pixi").join("tesseract"));
    }

    #[test]
    fn wersja_z_pixi_toml() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        assert_eq!(wersja(&app).unwrap(), "?");
        zrob_projekt(&app, "[dependencies]\ntesseract = \"==5.5.3\"\n", "lock");
        assert_eq!(wersja(&app).unwrap(), "5.5.3");
        let toml = app.join("vendor").join("pixi").join("tesseract").join("pixi.toml");
        fs::write(&toml, "tesseract = \"5.5.3\"\r\n").unwrap();
        assert_eq!(wersja(&app).unwrap(), "5.5.3");
        fs::write(&toml, "tesseract =\n").unwrap();
        assert_eq!(wersja(&app).unwrap(), "?");
        fs::write(&toml, b"tesseract = \"\xff\"\n").unwrap();
        assert!(matches!(wersja(&app), Err(Blad::Utf8 { .. })));
    }

    #[test]
    fn sciezki_tesseracta() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let kat = katalog(&u, &app).unwrap();
        assert_eq!(
            kat,
            u.program
                .join("narzedzia")
                .join("tesseract")
                .join("ba7816bf8f01")
        );
        assert_eq!(
            srodowisko_pixi(&kat),
            kat.join(".pixi").join("envs").join("default")
        );
        let prog = program(&kat);
        if WINDOWS {
            assert!(prog.ends_with("Library/bin/tesseract.exe"));
        } else {
            assert!(prog.ends_with("bin/tesseract"));
        }
        assert!(katalogi_tessdata(&kat).is_empty());
        let env = srodowisko_pixi(&kat);
        fs::create_dir_all(env.join("Library").join("share").join("tessdata")).unwrap();
        fs::create_dir_all(env.join("share").join("tessdata")).unwrap();
        assert_eq!(
            katalogi_tessdata(&kat),
            [
                env.join("Library").join("share").join("tessdata"),
                env.join("share").join("tessdata")
            ]
        );
    }

    #[test]
    fn wpis_spisu_i_env_pixi() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let kat = katalog(&u, &app).unwrap();
        let modele = t.sciezka().join("modele");
        let wpis = wpis_spisu(&app, &kat, &modele).unwrap();
        assert_eq!(wpis["wersja"], "5.5.3");
        assert_eq!(wpis["katalog"], tekst(&kat));
        assert_eq!(wpis["program"], tekst(&program(&kat)));
        assert_eq!(wpis["bin"], serde_json::json!([]));
        assert_eq!(
            wpis["env"]["TESSDATA_PREFIX"],
            tekst(&modele.join(MODEL))
        );
        let baza = pary(&[
            ("PATH", "/usr/bin"),
            ("PIXI_HOME", "zly"),
            ("RATTLER_CACHE_DIR", "zly"),
            ("CONDA_PREFIX", "zly"),
            ("MAMBA_ROOT_PREFIX", "zly"),
            ("HERMES_HOME", "zly"),
            ("npm_config_prefix", "zly"),
            ("INNE", "zostaje"),
        ]);
        let env = env_pixi(
            &u,
            &pary(&[("PIXI_NO_TELEMETRY", "1"), ("WLASNE", "tak")]),
            &baza,
        );
        let env = mapa(&env);
        assert_eq!(env.get("PATH").map(String::as_str), Some("/usr/bin"));
        assert_eq!(env.get("INNE").map(String::as_str), Some("zostaje"));
        assert_eq!(env.get("WLASNE").map(String::as_str), Some("tak"));
        assert_eq!(env.get("PIXI_NO_TELEMETRY").map(String::as_str), Some("1"));
        assert_eq!(env.get("PIXI_NO_CONFIG").map(String::as_str), Some("1"));
        assert_eq!(env.get("PIXI_NO_PROGRESS").map(String::as_str), Some("true"));
        assert_eq!(env.get("NO_COLOR").map(String::as_str), Some("1"));
        assert_eq!(
            env.get("PIXI_CACHE_DIR").map(String::as_str),
            Some(tekst(&u.cache.join("pixi")).as_str())
        );
        assert_eq!(
            env.get("RATTLER_CACHE_DIR").map(String::as_str),
            Some(tekst(&u.cache.join("pixi")).as_str())
        );
        assert_eq!(
            env.get("PIXI_HOME").map(String::as_str),
            Some(tekst(&u.cache.join("pixi-home")).as_str())
        );
        assert!(!env.contains_key("CONDA_PREFIX"));
        assert!(!env.contains_key("MAMBA_ROOT_PREFIX"));
        assert!(!env.contains_key("HERMES_HOME"));
        assert!(!env.contains_key("npm_config_prefix"));
        assert_eq!(
            env.contains_key("NoDefaultCurrentDirectoryInExePath"),
            WINDOWS
        );
        assert!(env_pixi(&u, &[], &[]).iter().any(|(k, v)| k == "PIXI_HOME" && v.ends_with("pixi-home")));
    }

    #[test]
    fn gotowy_i_zainstalowany() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        assert!(!zainstalowany(&u, &app).unwrap());
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let suma = sha256(&app.join(PROJEKT[0]).join(PROJEKT[1]).join(PROJEKT[2]).join("pixi.lock")).unwrap();
        let kat = katalog(&u, &app).unwrap();
        assert!(!gotowy(&kat, &suma));
        assert!(!zainstalowany(&u, &app).unwrap());
        let prog = program(&kat);
        fs::create_dir_all(prog.parent().unwrap()).unwrap();
        fs::write(&prog, b"atrapa").unwrap();
        fs::write(
            kat.join(ZNACZNIK),
            format!("{{\"lock_sha256\": \"{suma}\"}}"),
        )
        .unwrap();
        assert!(gotowy(&kat, &suma));
        assert!(!gotowy(&kat, "inna"));
        assert!(zainstalowany(&u, &app).unwrap());
        fs::remove_file(&prog).unwrap();
        assert!(!gotowy(&kat, &suma));
    }

    #[test]
    fn rozmiary_i_miejsce_z_prawdziwego_locka() {
        const MB: i64 = 1_000_000;
        const GB: i64 = 1_000_000_000;
        let r = repo();
        for platforma in ["windows-x64", "windows-arm64", "macos-arm64", "linux-x64", "linux-arm64"] {
            let (razem, sam) = rozmiary_paczek(&r, platforma).unwrap();
            assert!(
                razem > 100 * MB && razem < GB && sam > 100 * MB && sam < razem,
                "{platforma}: {razem} {sam}"
            );
            let (cache, srod, zostaje) = miejsce(&r, platforma).unwrap();
            assert_eq!(cache, (razem as f64 * WSP_CONDA) as i64);
            assert!(srod == zostaje && zostaje > 0 && zostaje < cache / 2);
            if platforma == "windows-arm64" {
                assert_eq!(
                    (razem, sam),
                    rozmiary_paczek(&r, "windows-x64").unwrap()
                );
            }
            assert_eq!(rozmiary_paczek(&r.join("nie-ma"), platforma).unwrap(), (0, 0));
        }
        assert_eq!(rozmiary_paczek(&r, "nieznana").unwrap(), (0, 0));
        assert_eq!(miejsce(&r.join("nie-ma"), "linux-x64").unwrap(), (0, 0, 0));
    }

    #[test]
    fn parsowanie_malego_locka() {
        let t = Katalog::nowy();
        let app = t.sciezka();
        zrob_projekt(
            &app,
            "tesseract = \"==5.5.3\"\n",
            "environments:\n  default:\n    packages:\n      linux-64:\n      - conda: https://x/a-1.conda\n      - pypi: https://x/tesseract-1.whl\n      win-64:\n      - conda: https://x/b-1.conda\npackages:\n- conda: https://x/a-1.conda\n  size: 10\n- conda: https://x/tesseract-1.whl\n  size: 30\n- conda: https://x/b-1.conda\n  size: 20\n",
        );
        assert_eq!(rozmiary_paczek(&app, "linux-x64").unwrap(), (40, 30));
        assert_eq!(rozmiary_paczek(&app, "windows-x64").unwrap(), (20, 0));
        assert_eq!(rozmiary_paczek(&app, "linux-arm64").unwrap(), (0, 0));
        let (cache, srod, zostaje) = miejsce(&app, "linux-x64").unwrap();
        assert_eq!((cache, srod, zostaje), (100, 40, 40));
    }

    #[test]
    fn kopiuj_konfiguracje_i_usun_jezyki() {
        let t = Katalog::nowy();
        let zrodlo = t.sciezka().join("tessdata");
        let cel = t.sciezka().join("model");
        fs::create_dir_all(zrodlo.join("configs").join("podkatalog")).unwrap();
        fs::create_dir_all(zrodlo.join("tessconfigs")).unwrap();
        fs::write(zrodlo.join("configs").join("tsv"), "tsv\n").unwrap();
        fs::write(zrodlo.join("configs").join("podkatalog").join("x"), "x").unwrap();
        fs::write(zrodlo.join("tessconfigs").join("y"), "y").unwrap();
        fs::write(zrodlo.join("pdf.ttf"), "kroj").unwrap();
        assert!(kopiuj_konfiguracje(&zrodlo, &cel).unwrap());
        assert_eq!(fs::read_to_string(cel.join("configs").join("tsv")).unwrap(), "tsv\n");
        assert_eq!(fs::read_to_string(cel.join("configs").join("podkatalog").join("x")).unwrap(), "x");
        assert_eq!(fs::read_to_string(cel.join("tessconfigs").join("y")).unwrap(), "y");
        assert_eq!(fs::read_to_string(cel.join("pdf.ttf")).unwrap(), "kroj");
        assert!(!kopiuj_konfiguracje(&zrodlo, &cel).unwrap());
        fs::write(zrodlo.join("configs").join("tsv"), "nowe\n").unwrap();
        assert!(kopiuj_konfiguracje(&zrodlo, &cel).unwrap());
        assert_eq!(fs::read_to_string(cel.join("configs").join("tsv")).unwrap(), "nowe\n");
        fs::write(zrodlo.join("eng.traineddata"), vec![b'x'; 1_000_000]).unwrap();
        fs::write(zrodlo.join("pol.traineddata"), vec![b'x'; 1_000_000]).unwrap();
        assert_eq!(usun_jezyki(&zrodlo).unwrap(), 2);
        assert!(!zrodlo.join("eng.traineddata").exists());
        assert!(!zrodlo.join("pol.traineddata").exists());
        assert_eq!(usun_jezyki(&zrodlo.join("nie-ma")).unwrap(), 0);
    }

    #[test]
    fn porzadki_konfiguracje_obok_jezykow() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let kat = katalog(&u, &app).unwrap();
        let modele = t.sciezka().join("models");
        let env = srodowisko_pixi(&kat);
        let tessdata = env.join("Library").join("share").join("tessdata");
        let tessdata2 = env.join("share").join("tessdata");
        fs::create_dir_all(tessdata.join("configs")).unwrap();
        fs::create_dir_all(&tessdata2).unwrap();
        fs::write(tessdata.join("configs").join("tsv"), "tsv").unwrap();
        fs::write(tessdata.join("pdf.ttf"), "kroj").unwrap();
        fs::write(tessdata.join("eng.traineddata"), vec![b'j'; 1_000_000]).unwrap();
        fs::write(tessdata2.join("pol.traineddata"), vec![b'j'; 500_000]).unwrap();
        let mut logi: Vec<String> = Vec::new();
        let zmiana = porzadki::<Blad>(&kat, &modele, Some(&mut |t| {
            logi.push(t.to_owned());
            Ok(())
        }))
        .unwrap();
        assert!(zmiana);
        let jezyki = modele.join(MODEL);
        assert_eq!(fs::read_to_string(jezyki.join("configs").join("tsv")).unwrap(), "tsv");
        assert_eq!(fs::read_to_string(jezyki.join("pdf.ttf")).unwrap(), "kroj");
        assert!(!tessdata.join("eng.traineddata").exists());
        assert!(!tessdata2.join("pol.traineddata").exists());
        assert!(logi.iter().any(|x| x == "Tesseract: języki z paczki usunięte (1 MB); języki z modelu tessdata-fast (pol, eng, osd)"));
        logi.clear();
        let zmiana2 = porzadki::<Blad>(&kat, &modele, Some(&mut |t| {
            logi.push(t.to_owned());
            Ok(())
        }))
        .unwrap();
        assert!(!zmiana2 && logi.is_empty());
    }

    #[test]
    fn sprzatnij_cache_z_zamkiem() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut logi: Vec<String> = Vec::new();
        assert!(
            !sprzatnij_cache::<Blad>(&u, &mut |t| {
                logi.push(t.to_owned());
                Ok(())
            })
            .unwrap()
        );
        assert!(logi.is_empty());
        let plik = u.cache.join("pixi").join("pkgs").join("tesseract").join("eng.traineddata");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(&plik, b"x").unwrap();
        let mut uprawnienia = fs::metadata(&plik).unwrap().permissions();
        uprawnienia.set_readonly(true);
        fs::set_permissions(&plik, uprawnienia).unwrap();
        let zamek = Zamek::new(&u.stan.join(ZAMEK), false)
            .zajmij(&mut || Ok(()))
            .unwrap();
        assert!(
            !sprzatnij_cache::<Blad>(&u, &mut |t| {
                logi.push(t.to_owned());
                Ok(())
            })
            .unwrap()
        );
        assert_eq!(
            logi,
            ["Tesseract: cache paczek pixi zostaje do następnej instalacji (drugi instalator właśnie instaluje Tesseracta)"]
        );
        assert!(plik.is_file());
        zamek.zwolnij().unwrap();
        logi.clear();
        assert!(
            sprzatnij_cache::<Blad>(&u, &mut |t| {
                logi.push(t.to_owned());
                Ok(())
            })
            .unwrap()
        );
        assert!(!u.cache.join("pixi").exists());
        assert_eq!(
            logi,
            ["Tesseract: cache paczek pixi usunięty (środowisko zostaje, znacznik pomija pixi w kolejnym przebiegu)"]
        );
    }

    #[test]
    fn sprawdz_tesseracta() {
        let t = Katalog::nowy();
        let nie_ma = t.sciezka().join("nie-ma");
        let (ok, opis) = sprawdz(&nie_ma, t.sciezka(), 60.0, &[]);
        assert!(!ok);
        assert!(opis.contains("nie-ma"));
        if WINDOWS {
            assert!(opis.starts_with("[WinError"), "{opis}");
        } else {
            assert!(opis.starts_with("[Errno 2]"), "{opis}");
        }
    }

    #[cfg(unix)]
    fn skrypt(t: &Katalog, nazwa: &str, tresc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = t.sciezka().join(nazwa);
        fs::write(&p, tresc).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn sprawdz_z_atrapa_tesseracta() {
        let t = Katalog::nowy();
        let tessdata = t.sciezka().join("tessdata");
        let prog = skrypt(
            &t,
            "tesseract",
            &format!(
                "#!/bin/sh\n[ \"$TESSDATA_PREFIX\" = \"{0}\" ] || exit 7\nprintf 'List of available languages in {0} (3):\\npol\\neng\\nosd\\n'\n",
                tekst(&tessdata)
            ),
        );
        let env = pary(&[("TESSDATA_PREFIX", "zly")]);
        let (ok, opis) = sprawdz(&prog, &tessdata, 60.0, &env);
        assert!(ok);
        assert_eq!(opis, "pol, eng, osd");
        let bez_pol = skrypt(
            &t,
            "tesseract-bez-pol",
            "#!/bin/sh\nprintf 'List:\\neng\\n'\n",
        );
        let (ok, opis) = sprawdz(&bez_pol, &tessdata, 60.0, &[]);
        assert!(!ok && opis == "eng");
        let blad = skrypt(
            &t,
            "tesseract-blad",
            "#!/bin/sh\necho 'zly plik' >&2\nexit 2\n",
        );
        let (ok, opis) = sprawdz(&blad, &tessdata, 60.0, &[]);
        assert!(!ok && opis == "zly plik");
        let kod = skrypt(&t, "tesseract-kod", "#!/bin/sh\nexit 2\n");
        let (ok, opis) = sprawdz(&kod, &tessdata, 60.0, &[]);
        assert!(!ok && opis == "kod 2");
        let pusty = skrypt(&t, "tesseract-pusty", "#!/bin/sh\nprintf 'List:\\n'\n");
        let (ok, opis) = sprawdz(&pusty, &tessdata, 60.0, &[]);
        assert!(!ok && opis == "kod 0");
        let wolny = skrypt(&t, "tesseract-wolny", "#!/bin/sh\nsleep 1\n");
        let (ok, opis) = sprawdz(&wolny, &tessdata, 0.05, &[]);
        assert!(!ok);
        assert!(opis.contains("timed out after 0.05 seconds"), "{opis}");
    }

    #[test]
    fn zainstaluj_gotowy_bez_pixi() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let suma = sha256(&app.join(PROJEKT[0]).join(PROJEKT[1]).join(PROJEKT[2]).join("pixi.lock")).unwrap();
        let kat = katalog(&u, &app).unwrap();
        let prog = program(&kat);
        fs::create_dir_all(prog.parent().unwrap()).unwrap();
        fs::write(&prog, b"atrapa").unwrap();
        let tessdata = srodowisko_pixi(&kat).join("share").join("tessdata");
        fs::create_dir_all(tessdata.join("configs")).unwrap();
        fs::write(tessdata.join("configs").join("tsv"), "tsv").unwrap();
        fs::write(
            kat.join(ZNACZNIK),
            format!("{{\"lock_sha256\": \"{suma}\"}}"),
        )
        .unwrap();
        let modele = t.sciezka().join("models");
        let mut logi: Vec<String> = Vec::new();
        let pixi_brak = t.sciezka().join("nie-ma-pixi");
        let dane = Instalacja {
            u: &u,
            app: &app,
            pixi: &pixi_brak,
            env_narzedzia: &[],
            platforma: "linux-x64",
            modele: &modele,
            baza_env: &[],
        };
        let (spis, zmiana) = zainstaluj::<Blad>(&dane, &mut |x| {
            logi.push(x.to_owned());
            Ok(())
        })
        .unwrap();
        assert!(zmiana);
        assert_eq!(spis["wersja"], "5.5.3");
        assert_eq!(
            fs::read_to_string(modele.join(MODEL).join("configs").join("tsv")).unwrap(),
            "tsv"
        );
        let (spis2, zmiana2) = zainstaluj::<Blad>(&dane, &mut |x| {
            logi.push(x.to_owned());
            Ok(())
        })
        .unwrap();
        assert_eq!(spis2, spis);
        assert!(!zmiana2);
        let pusta = t.sciezka().join("pusta");
        fs::create_dir_all(&pusta).unwrap();
        let dane_puste = Instalacja {
            u: &u,
            app: &pusta,
            pixi: &pixi_brak,
            env_narzedzia: &[],
            platforma: "linux-x64",
            modele: &modele,
            baza_env: &[],
        };
        let blad = zainstaluj::<Blad>(&dane_puste, &mut |_| Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Tesseract,
                tekst
            } if tekst == &format!("brak projektu {} w kodzie Jarva", tekst(&sciezka_projektu()))
        ));
        let app2 = t.sciezka().join("app2");
        zrob_projekt(&app2, "tesseract = \"==5.5.3\"\n", "inny");
        let dane_bez_pixi = Instalacja {
            u: &u,
            app: &app2,
            pixi: &pixi_brak,
            env_narzedzia: &[],
            platforma: "linux-x64",
            modele: &modele,
            baza_env: &[],
        };
        let blad = zainstaluj::<Blad>(&dane_bez_pixi, &mut |_| Ok(())).unwrap_err();
        let oczekiwany = format!(
            "brak programu pixi ({}): krok narzędzi się nie wykonał",
            tekst(&t.sciezka().join("nie-ma-pixi"))
        );
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Tesseract,
                tekst
            } if tekst == &oczekiwany
        ));
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_z_atrapa_pixi() {
        for platforma in ["windows-x64", "windows-arm64", "linux-x64"] {
            let t = Katalog::nowy();
            let u = uklad(&t);
            let app = t.sciezka().join("app");
            zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
            let log_pixi = t.sciezka().join("pixi.log");
            let pixi = skrypt(
                &t,
                "pixi",
                "#!/bin/sh\n\
                 {\n\
                 printf 'ARGV:'\n\
                 for a in \"$@\"; do printf ' %s' \"$a\"; done\n\
                 printf '\\n'\n\
                 printf 'ENV:%s|%s|%s|%s\\n' \"$PIXI_NO_TELEMETRY\" \"$PIXI_NO_CONFIG\" \"$PIXI_CACHE_DIR\" \"$PIXI_HOME\"\n\
                 } >> \"$ATRAPA_PIXI_LOG\"\n\
                 kat=\"\"\n\
                 poprzedni=\"\"\n\
                 for a in \"$@\"; do\n\
                   if [ \"$poprzedni\" = \"--manifest-path\" ]; then kat=$(dirname \"$a\"); fi\n\
                   poprzedni=\"$a\"\n\
                 done\n\
                 envdir=\"$kat/.pixi/envs/default\"\n\
                 mkdir -p \"$envdir/bin\" \"$envdir/share/tessdata/configs\"\n\
                 printf 'atrapa' > \"$envdir/bin/tesseract\"\n\
                 printf 'tsv' > \"$envdir/share/tessdata/configs/tsv\"\n\
                 printf 'kroj' > \"$envdir/share/tessdata/pdf.ttf\"\n\
                 printf 'j' > \"$envdir/share/tessdata/pol.traineddata\"\n\
                 echo \"The default environment has been installed.\"\n",
            );
            let modele = t.sciezka().join("models");
            let log_tekst = tekst(&log_pixi);
            let baza = pary(&[("ATRAPA_PIXI_LOG", log_tekst.as_str()), ("PIXI_HOME", "zly")]);
            let env_narzedzia = pary(&[("PIXI_NO_TELEMETRY", "1")]);
            let mut logi: Vec<String> = Vec::new();
            let dane = Instalacja {
                u: &u,
                app: &app,
                pixi: &pixi,
                env_narzedzia: &env_narzedzia,
                platforma,
                modele: &modele,
                baza_env: &baza,
            };
            let (spis, zmiana) = zainstaluj::<Blad>(&dane, &mut |x| {
                logi.push(x.to_owned());
                Ok(())
            })
            .unwrap();
            let kat = katalog(&u, &app).unwrap();
            assert!(zmiana);
            assert_eq!(spis["program"], tekst(&program(&kat)));
            assert_eq!(spis["wersja"], "5.5.3");
            assert_eq!(spis["bin"], serde_json::json!([]));
            assert_eq!(
                spis["env"]["TESSDATA_PREFIX"],
                tekst(&modele.join(MODEL))
            );
            let tresc_logu = fs::read_to_string(&log_pixi).unwrap();
            let linie: Vec<&str> = tresc_logu.lines().collect();
            assert_eq!(linie.len(), 2);
            assert!(linie[0].starts_with("ARGV: install --locked --manifest-path "));
            assert_eq!(
                linie[0].ends_with(" --platform win-64"),
                platforma == "windows-arm64"
            );
            assert_eq!(
                linie[1].to_owned(),
                format!(
                    "ENV:1|1|{}|{}",
                    tekst(&u.cache.join("pixi")),
                    tekst(&u.cache.join("pixi-home"))
                )
            );
            assert_eq!(
                fs::read(kat.join("pixi.lock")).unwrap(),
                fs::read(app.join(PROJEKT[0]).join(PROJEKT[1]).join(PROJEKT[2]).join("pixi.lock")).unwrap()
            );
            assert_eq!(
                fs::read_to_string(modele.join(MODEL).join("configs").join("tsv")).unwrap(),
                "tsv"
            );
            assert_eq!(
                fs::read_to_string(modele.join(MODEL).join("pdf.ttf")).unwrap(),
                "kroj"
            );
            let envdir = srodowisko_pixi(&kat).join("share").join("tessdata");
            assert!(!envdir.join("pol.traineddata").exists());
            assert!(logi.iter().any(|x| x == "    The default environment has been installed."));
            assert!(logi.iter().any(|x| x.starts_with("Tesseract 5.5.3: gotowy (")));
            let mut logi2: Vec<String> = Vec::new();
            let (spis2, zmiana2) = zainstaluj::<Blad>(&dane, &mut |x| {
                logi2.push(x.to_owned());
                Ok(())
            })
            .unwrap();
            assert_eq!(spis2, spis);
            assert!(!zmiana2);
            assert_eq!(fs::read_to_string(&log_pixi).unwrap().lines().count(), 2);
            assert!(logi2.is_empty());
        }
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_blad_pixi_pokazuje_ostatnie_linie() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let app = t.sciezka().join("app");
        zrob_projekt(&app, "tesseract = \"==5.5.3\"\n", "abc");
        let pixi = skrypt(
            &t,
            "pixi",
            "#!/bin/sh\nfor i in 1 2 3 4 5 6 7 8 9 10; do echo \"linia $i\"; done\nexit 3\n",
        );
        let modele = t.sciezka().join("models");
        let dane = Instalacja {
            u: &u,
            app: &app,
            pixi: &pixi,
            env_narzedzia: &[],
            platforma: "linux-x64",
            modele: &modele,
            baza_env: &[],
        };
        let blad = zainstaluj::<Blad>(&dane, &mut |_| Ok(())).unwrap_err();
        let tekst_bledu = blad.to_string();
        assert!(tekst_bledu.starts_with("pixi install --locked nie przeszedł (kod 3); nie instaluję niczego spoza pixi.lock. Ostatnie linie:\n"));
        assert!(tekst_bledu.contains("    linia 3") && tekst_bledu.contains("    linia 10"));
        assert!(!tekst_bledu.contains("    linia 2"));
        let kat = katalog(&u, &app).unwrap();
        assert!(!kat.join(ZNACZNIK).exists());
    }

    #[test]
    fn linie_logu_bez_ansi_i_sekretow() {
        assert_eq!(usun_ansi("\x1b[31mczerwony\x1b[0m"), "czerwony");
        assert_eq!(usun_ansi("bez \x1b[?25l koloru"), "bez  koloru");
        assert_eq!(
            bez_sekretow("https://ktoś:token@example.com/x"),
            "https://***@example.com/x"
        );
        assert_eq!(bez_sekretow("bez http://a/b@c"), "bez http://a/b@c");
        assert_eq!(bez_sekretow("http://@x"), "http://@x");
        assert!(zawiera_postep("50%"));
        assert!(zawiera_postep("100%"));
        assert!(zawiera_postep("x 1234%"));
        assert!(!zawiera_postep("abc%"));
        assert_eq!(
            json_znacznika("abc", "5.5.3", "linux-x64"),
            "{\n  \"lock_sha256\": \"abc\",\n  \"wersja\": \"5.5.3\",\n  \"platforma\": \"linux-x64\"\n}\n"
        );
        assert_eq!(json_znacznika("a", "ż", "x"), "{\n  \"lock_sha256\": \"a\",\n  \"wersja\": \"\\u017c\",\n  \"platforma\": \"x\"\n}\n");
    }
}
