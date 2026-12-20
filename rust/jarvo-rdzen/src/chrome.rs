//! Google Chrome stable z systemu: jedyna przeglądarka Chromium Jarva natywnie (decyzja właściciela 29.11).
//!
//! Komputer (okno albo `--headless=new`, własny profil, CDP po potoku), przeglądarka agentów (`browser_exec` Hermesa,
//! `browser.executable_path`) i cała praca na pikselach (zrzuty, PDF, HyperFrames, Puppeteer, Playwright, Lighthouse,
//! rendery 3D) biorą Chrome zainstalowany w systemie jak u człowieka: aktualizuje się sam (Linux: repo apt Google,
//! Windows i macOS: aktualizator Google), Jarvo go nie pobiera i nie przypina. Zapas po odmowie strony zostaje na
//! Camoufoksie.
//!
//! Kolejność szukania (`kandydaci`):
//!
//! ```text
//! zmienna próby JARVO_CHROME_PROBA (testy i próby; plik, którego nie ma, znaczy „brak Chrome”, bez szukania dalej),
//! Linux    `google-chrome-stable` i `google-chrome` z PATH, potem /opt/google/chrome/chrome,
//! macOS    /Applications/Google Chrome.app/…/Google Chrome, potem to samo w ~/Applications,
//! Windows  %ProgramFiles%, %ProgramFiles(x86)% i %LOCALAPPDATA% z Google\Chrome\Application\chrome.exe.
//! ```
//!
//! Procesy Jarva dostają znalezioną ścieżkę w `ZMIENNE_FLOTY` (jarvo/srodowisko.py), a bez Chrome zdanie z poleceniem
//! instalacji w `JARVO_CHROME_BRAK`: skrypty floty wypisują je zamiast własnego komunikatu.

use std::ffi::{OsStr, OsString};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use crate::blad::Blad;
use crate::otoczenie::Otoczenie;
use crate::przenosne::nowe_linie;
use crate::system;

/// Zmienna próby: ścieżka przeglądarki, która wygrywa zawsze (także plik, którego nie ma).
pub const ZMIENNA_PROBY: &str = "JARVO_CHROME_PROBA";
/// Zmienna ze zdaniem dla właściciela, gdy Chrome nie ma.
pub const ZMIENNA_BRAKU: &str = "JARVO_CHROME_BRAK";
/// Zmienne, z których skrypty floty, Puppeteer, HyperFrames i Lighthouse (chrome-launcher) biorą przeglądarkę.
pub const ZMIENNE_FLOTY: [&str; 3] = ["CHROME_PATH", "PUPPETEER_EXECUTABLE_PATH", "HYPERFRAMES_BROWSER_PATH"];
/// Strona Google Chrome dla Windows i macOS.
pub const STRONA: &str = "https://www.google.com/chrome";
/// Paczka .deb Google Chrome stable dla Linuksa (`{arch}`: amd64 albo arm64).
pub const DEB: &str = "https://dl.google.com/linux/direct/google-chrome-stable_current_{arch}.deb";

/// Zmienne otoczenia, z których korzystają `kandydaci` i `znajdz`.
pub const ZMIENNE: [&str; 8] = [
    ZMIENNA_PROBY,
    "PATH",
    "ProgramFiles",
    "PROGRAMFILES",
    "ProgramFiles(x86)",
    "PROGRAMFILES(X86)",
    "LOCALAPPDATA",
    "LocalAppData",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Rodzina {
    Windows,
    Macos,
    Linux,
}

/// Rodzina systemu z `sys.platform` (domyślnie tego).
fn rodzina(system: Option<&str>) -> Rodzina {
    let s = system
        .filter(|s| !s.is_empty())
        .unwrap_or(system::SYS_PLATFORM)
        .to_lowercase();
    if s.starts_with("win") || s == "nt" {
        Rodzina::Windows
    } else if s == "darwin" {
        Rodzina::Macos
    } else {
        Rodzina::Linux
    }
}

/// Szukanie programu `(nazwa, path)` jak `shutil.which`: ścieżka albo `None`, błąd z wywołania Pythona.
pub type Ktory<'a, E> = dyn FnMut(&str, Option<&OsStr>) -> Result<Option<OsString>, E> + 'a;

/// Miejsca Google Chrome stable dla systemu, w kolejności szukania (bez zmiennej próby). `ktory(nazwa, path)`
/// szuka programu jak `shutil.which` (domyślnie `system::ktory`), `dom` zastępuje katalog domowy dla macOS.
pub fn kandydaci<E: From<Blad>>(
    env: &impl Otoczenie,
    system: Option<&str>,
    ktory: &mut Ktory<'_, E>,
    dom: Option<&OsStr>,
) -> Result<Vec<OsString>, E> {
    match rodzina(system) {
        Rodzina::Linux => {
            let path = env.surowa("PATH");
            let mut lista = Vec::new();
            for nazwa in ["google-chrome-stable", "google-chrome"] {
                lista.extend(ktory(nazwa, path.as_deref())?.filter(|p| !p.is_empty()));
            }
            lista.push(OsString::from("/opt/google/chrome/chrome"));
            Ok(lista)
        }
        Rodzina::Macos => {
            let app = "Google Chrome.app/Contents/MacOS/Google Chrome";
            // napisem, jak ścieżki Windows niżej: lista dla macOS jest ta sama na każdym systemie, na którym biegnie kod
            let dom = match dom.filter(|d| !d.is_empty()) {
                Some(d) => d.to_owned(),
                None => system::dom()?.into_os_string(),
            };
            let b = system::bajty(&dom);
            let koniec = b.iter().rposition(|&z| z != b'/').map_or(0, |k| k + 1);
            let mut w_domu = system::z_bajtow(b[..koniec].to_vec());
            w_domu.push(format!("/Applications/{app}"));
            Ok(vec![OsString::from(format!("/Applications/{app}")), w_domu])
        }
        Rodzina::Windows => {
            let pierwsza = |nazwy: [&str; 2], domyslna: &str| {
                nazwy
                    .iter()
                    .find_map(|n| env.zmienna(n))
                    .unwrap_or_else(|| OsString::from(domyslna))
            };
            let katalogi = [
                pierwsza(["ProgramFiles", "PROGRAMFILES"], "C:\\Program Files"),
                pierwsza(["ProgramFiles(x86)", "PROGRAMFILES(X86)"], "C:\\Program Files (x86)"),
                pierwsza(["LOCALAPPDATA", "LocalAppData"], ""),
            ];
            Ok(katalogi
                .into_iter()
                .filter(|k| !k.is_empty())
                .map(|k| {
                    let b = system::bajty(&k);
                    let koniec = b.iter().rposition(|&z| z != b'\\').map_or(0, |i| i + 1);
                    let mut sciezka = system::z_bajtow(b[..koniec].to_vec());
                    sciezka.push("\\Google\\Chrome\\Application\\chrome.exe");
                    sciezka
                })
                .collect())
        }
    }
}

/// Pierwszy istniejący Google Chrome z `kandydaci` albo `None`. Zmienna próby wygrywa zawsze. `istnieje` sprawdza
/// plik (domyślnie jak `os.path.isfile`).
pub fn znajdz<E: From<Blad>>(
    env: &impl Otoczenie,
    system: Option<&str>,
    ktory: &mut Ktory<'_, E>,
    istnieje: &mut dyn FnMut(&OsStr) -> Result<bool, E>,
    dom: Option<&OsStr>,
) -> Result<Option<OsString>, E> {
    if let Some(proba) = env
        .zmienna(ZMIENNA_PROBY)
        .map(|w| system::py_strip_os(&w))
        .filter(|w| !w.is_empty())
    {
        return Ok(if istnieje(&proba)? { Some(proba) } else { None });
    }
    for kandydat in kandydaci(env, system, ktory, dom)? {
        if istnieje(&kandydat)? {
            return Ok(Some(kandydat));
        }
    }
    Ok(None)
}

/// `os.path.isfile`.
pub fn jest_plikiem(p: &OsStr) -> bool {
    Path::new(p).is_file()
}

/// Jedno zdanie dla właściciela, gdy Google Chrome nie ma: polecenie instalacji (Linux) albo strona Google.
pub fn brak(system: Option<&str>, maszyna: Option<&str>) -> String {
    if rodzina(system) != Rodzina::Linux {
        return format!("Brak Google Chrome: zainstaluj go ze strony {STRONA} i uruchom polecenie jeszcze raz.");
    }
    let m = maszyna
        .filter(|m| !m.is_empty())
        .map_or_else(system::maszyna, str::to_owned)
        .to_lowercase();
    let arch = if m == "arm64" || m == "aarch64" || m.starts_with("armv8") {
        "arm64"
    } else {
        "amd64"
    };
    format!(
        "Brak Google Chrome: zainstaluj go poleceniem `wget -O /tmp/chrome.deb {} && sudo apt install -y \
         /tmp/chrome.deb` i uruchom polecenie jeszcze raz.",
        DEB.replace("{arch}", arch)
    )
}

/// Zmienne przeglądarki dla procesów Jarva: `ZMIENNE_FLOTY` na `program`, a bez niego zdanie braku.
pub fn env_floty(program: Option<&OsStr>) -> Vec<(&'static str, OsString)> {
    match program.filter(|p| !p.is_empty()) {
        Some(p) => ZMIENNE_FLOTY.iter().map(|z| (*z, p.to_owned())).collect(),
        None => vec![(ZMIENNA_BRAKU, OsString::from(brak(None, None)))],
    }
}

/// Długość ciągu cyfr ASCII od początku.
fn cyfry(s: &[u8]) -> usize {
    s.iter().take_while(|b| b.is_ascii_digit()).count()
}

/// Długość wersji `\d+\.\d+\.\d+\.\d+` od początku (`None`, gdy jej tam nie ma).
fn dlugosc_wersji(s: &[u8]) -> Option<usize> {
    let mut i = 0;
    for numer in 0..4 {
        if numer > 0 {
            if s.get(i) != Some(&b'.') {
                return None;
            }
            i += 1;
        }
        let n = cyfry(&s[i..]);
        if n == 0 {
            return None;
        }
        i += n;
    }
    Some(i)
}

fn tekst_wersji(s: &[u8]) -> String {
    String::from_utf8_lossy(s).into_owned()
}

/// `re.search(r"(\d+\.\d+\.\d+\.\d+)", tekst)`.
fn wersja_w_tekscie(tekst: &str) -> Option<String> {
    let b = tekst.as_bytes();
    (0..b.len()).find_map(|i| dlugosc_wersji(&b[i..]).map(|n| tekst_wersji(&b[i..i + n])))
}

/// `re.search(r"[/\\](\d+\.\d+\.\d+\.\d+)[/\\]", tekst)`: katalog wersji w ścieżce.
fn wersja_w_sciezce(tekst: &str) -> Option<String> {
    let b = tekst.as_bytes();
    let sep = |z: Option<&u8>| matches!(z, Some(b'/' | b'\\'));
    (0..b.len()).filter(|&i| sep(b.get(i))).find_map(|i| {
        let n = dlugosc_wersji(&b[i + 1..])?;
        sep(b.get(i + 1 + n)).then(|| tekst_wersji(&b[i + 1..i + 1 + n]))
    })
}

/// `re.search(r"<key>CFBundleShortVersionString</key>\s*<string>([\d.]+)</string>", tekst)`.
fn wersja_z_plist(tekst: &str) -> Option<String> {
    const KLUCZ: &str = "<key>CFBundleShortVersionString</key>";
    tekst.match_indices(KLUCZ).find_map(|(i, _)| {
        let reszta = tekst[i + KLUCZ.len()..].trim_start_matches(system::py_isspace);
        let reszta = reszta.strip_prefix("<string>")?;
        let n = reszta.bytes().take_while(|b| b.is_ascii_digit() || *b == b'.').count();
        (n > 0 && reszta[n..].starts_with("</string>")).then(|| reszta[..n].to_owned())
    })
}

/// Przyrostek nazwy jak `Path.suffix`.
fn przyrostek(p: &Path) -> String {
    let nazwa = system::nazwa(p).to_string_lossy();
    match nazwa.rfind('.') {
        Some(i) if 0 < i && i < nazwa.len() - 1 => nazwa[i..].to_owned(),
        _ => String::new(),
    }
}

/// Rodzic jak `Path.parent` (korzeń dla korzenia).
fn rodzic(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => p.to_path_buf(),
    }
}

/// Wyjście `program --version` (stdin dziedziczony, jak `subprocess.run(..., capture_output=True)`); `None` przy
/// błędzie uruchomienia albo po `limit` (proces zabity).
fn wyjscie_programu(program: &Path, limit: Duration) -> Option<String> {
    let mut proces = Command::new(program)
        .arg("--version")
        .stdin(Stdio::inherit())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .ok()?;
    let czytaj = |strumien: Option<Box<dyn Read + Send>>| {
        std::thread::spawn(move || {
            let mut bajty = Vec::new();
            if let Some(mut s) = strumien {
                let _ = s.read_to_end(&mut bajty);
            }
            bajty
        })
    };
    let wyjscie = czytaj(proces.stdout.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let bledy = czytaj(proces.stderr.take().map(|s| Box::new(s) as Box<dyn Read + Send>));
    let koniec = Instant::now() + limit;
    loop {
        match proces.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < koniec => std::thread::sleep(Duration::from_millis(10)),
            _ => {
                let _ = proces.kill();
                let _ = proces.wait();
                return None;
            }
        }
    }
    let _ = bledy.join();
    let bajty = wyjscie.join().ok()?;
    Some(nowe_linie(&String::from_utf8_lossy(&bajty)).into_owned())
}

/// Pełna wersja Chrome (np. 158.0.8127.88): z katalogu wersji w ścieżce albo obok programu (Windows:
/// Application/<wersja>/), z Info.plist (macOS), inaczej `<program> --version` (Linux, ok. 30 ms).
pub fn wersja(program: &OsStr) -> Option<String> {
    if let Some(w) = wersja_w_sciezce(&program.to_string_lossy()) {
        return Some(w);
    }
    let sciezka = system::pathlib(program);
    if przyrostek(&sciezka).to_lowercase() == ".exe" {
        let mut wersje: Vec<(Vec<u128>, String)> = Vec::new();
        for wpis in std::fs::read_dir(rodzic(&sciezka)).ok()? {
            let nazwa = wpis.ok()?.file_name().to_string_lossy().into_owned();
            if dlugosc_wersji(nazwa.as_bytes()) == Some(nazwa.len()) {
                let klucz = nazwa.split('.').map(|c| c.parse().unwrap_or(u128::MAX)).collect();
                wersje.push((klucz, nazwa));
            }
        }
        wersje.sort();
        return wersje.pop().map(|(_, nazwa)| nazwa);
    }
    let plist = rodzic(&rodzic(&sciezka)).join("Info.plist");
    if plist.is_file() {
        let bajty = std::fs::read(&plist).ok()?;
        return wersja_z_plist(&nowe_linie(&String::from_utf8_lossy(&bajty)));
    }
    wersja_w_tekscie(&wyjscie_programu(&sciezka, Duration::from_secs(15))?)
}

/// Google Chrome z marką (navigator.userAgentData: „Google Chrome” obok „Chromium”), a nie Chromium bez marki
/// (Chrome for Testing, chrome-headless-shell, Chromium dystrybucji) podany zmienną próby.
pub fn markowy(program: &OsStr) -> Result<bool, Blad> {
    let p = system::realpath(program).map_err(Blad::bez_sciezki)?;
    let tekst = p.to_string_lossy().replace('\\', "/");
    if tekst.contains("Google Chrome.app/") {
        return Ok(!tekst.contains("for Testing"));
    }
    if przyrostek(&p).to_lowercase() == ".exe" {
        let a = rodzic(&p);
        let c = rodzic(&a);
        let g = rodzic(&c);
        let nazwa = |x: &Path| system::nazwa(x).to_string_lossy().to_lowercase();
        return Ok(nazwa(&a) == "application" && nazwa(&c) == "chrome" && nazwa(&g) == "google");
    }
    Ok(rodzic(&p).join("CHROME_VERSION_EXTRA").is_file())
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::fs;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::testowe::Katalog;

    type Wynik<T> = Result<T, Blad>;

    fn env(pary: &[(&str, &str)]) -> HashMap<String, OsString> {
        slownik(pary.iter().map(|(k, v)| (*k, OsStr::new(v))))
    }

    fn which_systemu(n: &str, _path: Option<&OsStr>) -> Wynik<Option<OsString>> {
        Ok(match n {
            "google-chrome-stable" => Some("/usr/bin/google-chrome-stable".into()),
            "google-chrome" => Some("/usr/bin/google-chrome".into()),
            _ => None,
        })
    }

    fn jest(sciezki: &[&str]) -> impl FnMut(&OsStr) -> Wynik<bool> {
        let zbior: Vec<OsString> = sciezki.iter().map(OsString::from).collect();
        move |p| Ok(zbior.iter().any(|s| s == p))
    }

    fn lista(v: Vec<OsString>) -> Vec<String> {
        v.into_iter().map(|s| s.to_string_lossy().into_owned()).collect()
    }

    #[test]
    fn kolejnosc_linux() {
        let k = kandydaci(&env(&[("PATH", "/usr/bin")]), Some("linux"), &mut which_systemu, None).unwrap();
        assert_eq!(
            lista(k),
            [
                "/usr/bin/google-chrome-stable",
                "/usr/bin/google-chrome",
                "/opt/google/chrome/chrome"
            ]
        );
        let znajdz_z = |jest_: &[&str]| {
            znajdz(&env(&[]), Some("linux"), &mut which_systemu, &mut jest(jest_), None)
                .unwrap()
                .map(|p| p.to_string_lossy().into_owned())
        };
        assert_eq!(
            znajdz_z(&["/usr/bin/google-chrome", "/opt/google/chrome/chrome"]).as_deref(),
            Some("/usr/bin/google-chrome")
        );
        assert_eq!(
            znajdz_z(&["/opt/google/chrome/chrome"]).as_deref(),
            Some("/opt/google/chrome/chrome")
        );
        assert_eq!(znajdz_z(&[]), None);
        // which dostaje PATH z otoczenia, także pusty
        let mut sciezki = Vec::new();
        let mut zapisz = |_: &str, path: Option<&OsStr>| -> Wynik<Option<OsString>> {
            sciezki.push(path.map(OsStr::to_os_string));
            Ok(None)
        };
        kandydaci(&env(&[("PATH", "")]), Some("linux"), &mut zapisz, None).unwrap();
        assert_eq!(sciezki, [Some(OsString::new()), Some(OsString::new())]);
    }

    #[test]
    fn kolejnosc_macos_i_windows() {
        let mac = kandydaci(
            &env(&[]),
            Some("darwin"),
            &mut which_systemu,
            Some(OsStr::new("/Users/jaro")),
        )
        .unwrap();
        let mac = lista(mac);
        assert_eq!(
            mac,
            [
                "/Applications/Google Chrome.app/Contents/MacOS/Google Chrome",
                "/Users/jaro/Applications/Google Chrome.app/Contents/MacOS/Google Chrome"
            ]
        );
        let znaleziony = znajdz(
            &env(&[]),
            Some("darwin"),
            &mut which_systemu,
            &mut jest(&[mac[1].as_str()]),
            Some(OsStr::new("/Users/jaro/")),
        );
        assert_eq!(znaleziony.unwrap(), Some(OsString::from(&mac[1])));
        let e = env(&[
            ("ProgramFiles", "D:\\PF"),
            ("ProgramFiles(x86)", "D:\\PF86\\"),
            ("LOCALAPPDATA", "C:\\Users\\j\\AppData\\Local"),
        ]);
        let win = lista(kandydaci(&e, Some("win32"), &mut which_systemu, None).unwrap());
        assert_eq!(
            win,
            [
                "D:\\PF\\Google\\Chrome\\Application\\chrome.exe",
                "D:\\PF86\\Google\\Chrome\\Application\\chrome.exe",
                "C:\\Users\\j\\AppData\\Local\\Google\\Chrome\\Application\\chrome.exe"
            ]
        );
        let znaleziony = znajdz(
            &e,
            Some("win32"),
            &mut which_systemu,
            &mut jest(&[win[2].as_str(), win[1].as_str()]),
            None,
        )
        .unwrap();
        assert_eq!(znaleziony, Some(OsString::from(&win[1])));
        let domyslne = lista(kandydaci(&env(&[]), Some("win32"), &mut which_systemu, None).unwrap());
        assert_eq!(
            domyslne,
            [
                "C:\\Program Files\\Google\\Chrome\\Application\\chrome.exe",
                "C:\\Program Files (x86)\\Google\\Chrome\\Application\\chrome.exe"
            ]
        );
    }

    #[test]
    fn zmienna_proby_wygrywa_takze_brakiem() {
        let t = Katalog::nowy();
        let prog = t.sciezka().join("chrome");
        fs::write(&prog, b"").unwrap();
        let prog_s = prog.to_string_lossy().into_owned();
        let mut zawsze = |_: &OsStr| -> Wynik<bool> { Ok(true) };
        let w = znajdz(
            &env(&[(ZMIENNA_PROBY, prog_s.as_str())]),
            Some("linux"),
            &mut which_systemu,
            &mut zawsze,
            None,
        );
        assert_eq!(w.unwrap(), Some(prog.clone().into_os_string()));
        let nie_ma = t.sciezka().join("nie-ma").to_string_lossy().into_owned();
        let mut systemowy = jest(&["/opt/google/chrome/chrome"]); // Chrome w systemie jest, próba nie
        let w = znajdz(
            &env(&[(ZMIENNA_PROBY, nie_ma.as_str())]),
            Some("linux"),
            &mut which_systemu,
            &mut systemowy,
            None,
        );
        assert_eq!(w.unwrap(), None);
        let mut nic = |_: &str, _: Option<&OsStr>| -> Wynik<Option<OsString>> { Ok(None) };
        let w = znajdz(&env(&[]), Some("linux"), &mut nic, &mut systemowy, None).unwrap();
        assert_eq!(w, Some(OsString::from("/opt/google/chrome/chrome")));
        // domyślne sprawdzenie pliku
        assert!(jest_plikiem(prog.as_os_str()) && !jest_plikiem(t.sciezka().as_os_str()));
    }

    #[test]
    fn zdanie_braku_jedno_z_poleceniem() {
        for (maszyna, arch) in [("x86_64", "amd64"), ("aarch64", "arm64")] {
            let z = brak(Some("linux"), Some(maszyna));
            assert_eq!(z.matches("/tmp/chrome.deb").count(), 2);
            assert!(z.contains(&format!("google-chrome-stable_current_{arch}.deb")));
            assert!(z.contains("wget -O /tmp/chrome.deb https://dl.google.com/linux/direct/"));
            assert!(z.contains("&& sudo apt install -y /tmp/chrome.deb") && !z.contains('—') && !z.contains('–'));
        }
        for system in ["darwin", "win32"] {
            assert!(
                brak(Some(system), None).contains("https://www.google.com/chrome")
                    && !brak(Some(system), None).contains("apt")
            );
        }
        let floty = env_floty(Some(OsStr::new("/c")));
        assert_eq!(
            floty,
            ZMIENNE_FLOTY
                .iter()
                .map(|z| (*z, OsString::from("/c")))
                .collect::<Vec<_>>()
        );
        let bez = env_floty(None);
        assert_eq!(bez.iter().map(|(z, _)| *z).collect::<Vec<_>>(), [ZMIENNA_BRAKU]);
        assert_eq!(bez[0].1, OsString::from(brak(None, None)));
    }

    #[test]
    fn wersja_i_marka() {
        let t = Katalog::nowy();
        let tmp = t.sciezka();
        let w = wersja(
            tmp.join("chrome-komputer/158.0.8127.36/chrome-linux64/chrome")
                .as_os_str(),
        );
        assert_eq!(w.as_deref(), Some("158.0.8127.36"));
        let app = tmp.join("Google").join("Chrome").join("Application");
        fs::create_dir_all(app.join("157.0.1.2")).unwrap();
        fs::create_dir_all(app.join("158.0.8127.88")).unwrap();
        fs::create_dir_all(app.join("158.0.8127.9")).unwrap();
        fs::write(app.join("chrome.exe"), b"").unwrap();
        assert_eq!(
            wersja(app.join("chrome.exe").as_os_str()).as_deref(),
            Some("158.0.8127.88")
        );
        assert!(markowy(app.join("chrome.exe").as_os_str()).unwrap());
        let opt = tmp.join("opt").join("chrome");
        fs::create_dir_all(&opt).unwrap();
        fs::write(opt.join("chrome"), b"").unwrap();
        assert!(!markowy(opt.join("chrome").as_os_str()).unwrap());
        fs::write(opt.join("CHROME_VERSION_EXTRA"), "stable\n").unwrap();
        assert!(markowy(opt.join("chrome").as_os_str()).unwrap());
        let cft = tmp
            .join("chrome-mac-arm64")
            .join("Google Chrome for Testing.app")
            .join("Contents");
        assert!(!markowy(cft.as_os_str()).unwrap());
        let mac = tmp
            .join("Google Chrome.app")
            .join("Contents")
            .join("MacOS")
            .join("Google Chrome");
        assert!(markowy(mac.as_os_str()).unwrap());
    }

    #[test]
    fn wersja_z_info_plist_i_z_wyjscia_programu() {
        let t = Katalog::nowy();
        let contents = t.sciezka().join("Google Chrome.app").join("Contents");
        fs::create_dir_all(contents.join("MacOS")).unwrap();
        fs::write(
            contents.join("Info.plist"),
            "<dict>\r\n<key>CFBundleShortVersionString</key>\n\t<string>abc</string>\
             <key>CFBundleShortVersionString</key>\n\t<string>158.0.8127.88</string>",
        )
        .unwrap();
        assert_eq!(
            wersja(contents.join("MacOS").join("Google Chrome").as_os_str()).as_deref(),
            Some("158.0.8127.88")
        );
        assert_eq!(
            wersja_w_tekscie("Google Chrome 158.0.8127.88 \n").as_deref(),
            Some("158.0.8127.88")
        );
        assert_eq!(wersja_w_tekscie("1.2.3.4.5").as_deref(), Some("1.2.3.4"));
        assert_eq!(wersja_w_tekscie("x 1.2.3 y"), None);
        assert_eq!(wersja_w_sciezce("/a/1.2.3.4.5/b"), None);
        assert_eq!(wersja(t.sciezka().join("nie-ma").join("chrome").as_os_str()), None);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let prog = t.sciezka().join("chrome");
            fs::write(&prog, "#!/bin/sh\necho 'Google Chrome 158.0.8127.88 '\n").unwrap();
            fs::set_permissions(&prog, fs::Permissions::from_mode(0o755)).unwrap();
            assert_eq!(wersja(prog.as_os_str()).as_deref(), Some("158.0.8127.88"));
        }
    }
}
