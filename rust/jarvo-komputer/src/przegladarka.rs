//! Przeglądarka Jarva natywnie: program, flagi startu, preferencje profilu i pobrane pliki.
//! Przekład 1:1 z `komputer/przegladarka.py` (wyrocznia c69cbc2b + 28ae79c3).

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::path::Path;
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jarvo_rdzen::chrome;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::otoczenie::{Otoczenie, Proces};
use jarvo_rdzen::system;
use serde_json::{json, Map, Value};

pub const WINDOWS: bool = cfg!(windows);
pub const MACOS: bool = cfg!(target_os = "macos");
pub const LINUX: bool = cfg!(target_os = "linux");
pub const EKRAN: (f64, f64) = (1440.0, 900.0);
pub const ZMIENNA_PROBY: &str = "JARVO_KOMPUTER_CHROME_PROBA";
pub const MYSZ_W_TLE: &str =
    "primaryPointerType=4,availablePointerTypes=4,primaryHoverType=2,availableHoverTypes=2";

pub static WYKONYWALNE: LazyLock<HashSet<&'static str>> = LazyLock::new(|| {
    "exe msi msix msixbundle appx appxbundle bat cmd com scr pif cpl vbs vbe js jse wsf wsh wsc ps1 psm1 psd1 ps1xml \
     hta lnk url reg jar dll sys drv ocx inf application appref-ms gadget chm msc msp mst iso img vhd vhdx \
     app dmg pkg mpkg command tool scpt applescript workflow terminal kext prefpane dylib \
     sh bash zsh ksh csh fish run bin deb rpm appimage desktop snap flatpakref so elf \
     py pyw pyc pyz pl rb php lua"
        .split_whitespace()
        .collect()
});

pub const LIMIT_CPU: &str = "150%";
pub const LIMIT_CPU_GLOWNY: &str = "50%";
pub const WAGA_CPU: &str = "100";
pub const WZOR_JEDNOSTKI: &str = "jarvo-komputer-przegladarka-";

/// Otoczenie ze słownika `HashMap<String, String>` (Python dict) jako `Otoczenie` rdzenia.
#[derive(Debug)]
pub struct Slownik<'a>(pub &'a HashMap<String, String>);

impl Otoczenie for Slownik<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.0.get(nazwa).map(OsString::from)
    }
}

struct OtoczenieWskaznik<'a>(&'a dyn Otoczenie);

impl Otoczenie for OtoczenieWskaznik<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        self.0.surowa(nazwa)
    }
}

fn znajdz_chrome<E: Otoczenie>(env: &E) -> Option<String> {
    let mut ktory = |nazwa: &str, path: Option<&OsStr>| -> Result<Option<OsString>, jarvo_rdzen::Blad> {
        Ok(system::ktory(OsStr::new(nazwa), path))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, jarvo_rdzen::Blad> { Ok(chrome::jest_plikiem(p)) };
    match chrome::znajdz(env, None, &mut ktory, &mut istnieje, None) {
        Ok(Some(p)) => Some(p.to_string_lossy().into_owned()),
        _ => None,
    }
}

/// Program przeglądarki: zmienna próby, przeglądarka próby z ustawień Komputera (`proba`), potem Google Chrome
/// z systemu (`jarvo/chrome.py`). `None`, gdy Chrome nie ma.
pub fn program(env: Option<&dyn Otoczenie>, ustawienia: Option<&Value>) -> Option<String> {
    let z_env = match env {
        Some(otoczenie) => otoczenie.surowa(ZMIENNA_PROBY),
        None => Proces.surowa(ZMIENNA_PROBY),
    };
    if let Some(wartosc) = z_env {
        let tekst = wartosc.to_string_lossy();
        let oczyszczony = system::py_strip(&tekst);
        if !oczyszczony.is_empty() {
            return Some(oczyszczony.to_owned());
        }
    }
    if let Some(Value::Object(mapa)) = ustawienia {
        if let Some(wartosc) = mapa.get("proba") {
            if prawdziwa(wartosc) {
                let tekst = tekst_pythona(wartosc);
                let oczyszczony = system::py_strip(&tekst);
                if !oczyszczony.is_empty() {
                    return Some(oczyszczony.to_owned());
                }
            }
        }
    }
    match env {
        Some(otoczenie) => znajdz_chrome(&OtoczenieWskaznik(otoczenie)),
        None => znajdz_chrome(&Proces),
    }
}

/// Przeglądarka x64 na Windows ARM64 (nagłówek PE pliku, bez uruchamiania): działa w emulacji Prism.
pub fn x64_w_emulacji(program: &Path, maszyna: &str) -> bool {
    if !WINDOWS && maszyna.is_empty() {
        return false;
    }
    let maszyna = if maszyna.is_empty() {
        jarvo_rdzen::sciezki::maszyna_windows()
    } else {
        maszyna.to_owned()
    };
    if maszyna.to_uppercase() != "ARM64" {
        return false;
    }
    let mut plik = match fs::File::open(program) {
        Ok(plik) => plik,
        Err(_) => return false,
    };
    let mut naglowek = [0u8; 4096];
    let mut ile = 0usize;
    loop {
        match plik.read(&mut naglowek[ile..]) {
            Ok(0) => break,
            Ok(n) => {
                ile += n;
                if ile == naglowek.len() {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(_) => return false,
        }
    }
    let naglowek = &naglowek[..ile];
    if naglowek.len() < 2 || &naglowek[..2] != b"MZ" {
        return false;
    }
    let mut pe: u64 = 0;
    if naglowek.len() > 0x3C {
        let koniec = naglowek.len().min(0x40);
        for (i, &b) in naglowek[0x3C..koniec].iter().enumerate() {
            pe |= (b as u64) << (8 * i);
        }
    }
    let Some(poczatek) = usize::try_from(pe).ok().and_then(|p| p.checked_add(4)) else {
        return false;
    };
    let numer = if poczatek + 1 < naglowek.len() {
        u16::from_le_bytes([naglowek[poczatek], naglowek[poczatek + 1]])
    } else if poczatek < naglowek.len() {
        naglowek[poczatek] as u16
    } else {
        0
    };
    numer == 0x8664
}

#[derive(Debug, Clone)]
pub struct OpcjeFlag<'a> {
    pub profil: &'a Path,
    pub port_proxy: Option<u16>,
    pub okno: bool,
    pub ekran: (f64, f64),
    pub bez_piaskownicy: bool,
    pub jezyk: &'a str,
    pub emulacja: bool,
    pub program: Option<&'a Path>,
}

impl<'a> OpcjeFlag<'a> {
    pub fn nowe(profil: &'a Path, port_proxy: Option<u16>, okno: bool) -> Self {
        Self {
            profil,
            port_proxy,
            okno,
            ekran: EKRAN,
            bez_piaskownicy: false,
            jezyk: "pl",
            emulacja: false,
            program: None,
        }
    }
}

fn liczba_ekranu(x: f64) -> String {
    if x.is_finite() && x.fract() == 0.0 {
        format!("{}", x as i64)
    } else {
        format!("{x}")
    }
}

/// Argumenty startu przeglądarki Jarva (bez `--remote-debugging-pipe`, który dokłada cdp.Przegladarka).
pub fn flagi(opcje: &OpcjeFlag<'_>) -> Vec<String> {
    let profil = opcje.profil.to_string_lossy();
    let mut f: Vec<String> = vec![
        format!("--user-data-dir={}", &*profil),
        "--site-per-process".to_owned(),
        "--no-first-run".to_owned(),
        "--no-default-browser-check".to_owned(),
        "--disable-sync".to_owned(),
        "--disable-extensions".to_owned(),
        "--disable-component-extensions-with-background-pages".to_owned(),
        "--disable-default-apps".to_owned(),
        "--no-service-autorun".to_owned(),
        "--no-pings".to_owned(),
        "--disable-quic".to_owned(),
        "--deny-permission-prompts".to_owned(),
        "--force-webrtc-ip-handling-policy=disable_non_proxied_udp".to_owned(),
        "--disable-features=MediaRouter,GlobalMediaControls,DialMediaRouteProvider,CastMediaRouteProvider,\
Translate,AutofillServerCommunication,OptimizationHints,WebUIReloadButton,WebUIOmniboxPopup,\
WebUIOmniboxAimPopup,SpareRendererForSitePerProcess,BackForwardCache"
            .to_owned(),
        "--disable-search-engine-choice-screen".to_owned(),
        "--hide-crash-restore-bubble".to_owned(),
        "--disable-blink-features=AutomationControlled".to_owned(),
        format!("--lang={}", opcje.jezyk),
        if opcje.jezyk == "pl" {
            format!("--accept-lang={}-PL,{},en-US,en", opcje.jezyk, opcje.jezyk)
        } else {
            format!("--accept-lang={}", opcje.jezyk)
        },
        format!(
            "--window-size={},{}",
            liczba_ekranu(opcje.ekran.0),
            liczba_ekranu(opcje.ekran.1)
        ),
    ];
    if let Some(port) = opcje.port_proxy {
        if port != 0 {
            f.push(format!("--proxy-server=http://127.0.0.1:{port}"));
            f.push("--proxy-bypass-list=<-loopback>".to_owned());
        }
    }
    if opcje.okno {
        f.push("--test-type".to_owned());
    } else {
        let szer = 1920.0_f64.max(opcje.ekran.0);
        let wys = 1080.0_f64.max(opcje.ekran.1 + 48.0);
        f.push("--headless=new".to_owned());
        f.push("--mute-audio".to_owned());
        f.push(format!(
            "--screen-info={{0,0 {}x{} workAreaBottom=48}}",
            liczba_ekranu(szer),
            liczba_ekranu(wys)
        ));
        f.push(format!("--blink-settings={MYSZ_W_TLE}"));
        if LINUX && !opcje.emulacja && gpu_linux() {
            f.push("--use-gl=angle".to_owned());
            f.push("--use-angle=gl-egl".to_owned());
        }
        if let Some(ua) = user_agent(opcje.program) {
            f.push(format!("--user-agent={ua}"));
        }
    }
    if opcje.emulacja {
        f.push("--disable-gpu".to_owned());
        f.push("--disable-software-rasterizer".to_owned());
        f.push("--renderer-process-limit=100".to_owned());
    }
    if MACOS {
        f.push("--use-mock-keychain".to_owned());
    }
    if LINUX {
        f.push("--password-store=basic".to_owned());
    }
    if opcje.bez_piaskownicy {
        f.push("--no-sandbox".to_owned());
    }
    f.push("about:blank".to_owned());
    f
}

/// User-agent jak Chrome z oknem tej samej wersji (`chrome.wersja`: katalog wersji, Info.plist albo `--version`).
pub fn user_agent(program: Option<&Path>) -> Option<String> {
    let program = program?;
    let wersja = chrome::wersja(program.as_os_str())?;
    let system = if WINDOWS {
        "Windows NT 10.0; Win64; x64"
    } else if MACOS {
        "Macintosh; Intel Mac OS X 10_15_7"
    } else {
        "X11; Linux x86_64"
    };
    let glowna = wersja.split('.').next().unwrap_or("");
    Some(format!(
        "Mozilla/5.0 ({system}) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/{glowna}.0.0.0 Safari/537.36"
    ))
}

/// Linux: karta graficzna dostępna dla tego użytkownika (`/dev/dri/renderD*`, odczyt i zapis).
pub fn gpu_linux() -> bool {
    #[cfg(unix)]
    {
        use std::ffi::CString;
        use std::os::unix::ffi::OsStrExt;
        let wpisy = match fs::read_dir("/dev/dri") {
            Ok(wpisy) => wpisy,
            Err(_) => return false,
        };
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name();
            if !nazwa.as_os_str().as_bytes().starts_with(b"renderD") {
                continue;
            }
            let sciezka = wpis.path();
            let Ok(c) = CString::new(sciezka.as_os_str().as_bytes()) else {
                continue;
            };
            // SAFETY: napis C zakończony zerem, access tylko sprawdza prawa dostępu.
            if unsafe { libc::access(c.as_ptr(), libc::R_OK | libc::W_OK) } == 0 {
                return true;
            }
        }
        false
    }
    #[cfg(not(unix))]
    {
        false
    }
}

/// Polecenie przed programem przeglądarki, które zamyka ją we własnej jednostce systemd z limitem CPU; pusta lista
/// poza Linuksem, bez `systemd-run` albo bez menedżera użytkownika (przeglądarka startuje wtedy jak dotąd).
pub fn limit_cpu(
    otoczenie: Option<&dyn Otoczenie>,
    znajdz: Option<&dyn Fn(&str) -> Option<String>>,
) -> Vec<String> {
    if !LINUX {
        return Vec::new();
    }
    let program = match znajdz {
        Some(f) => f("systemd-run"),
        None => system::ktory(
            OsStr::new("systemd-run"),
            Some(OsStr::new("/usr/bin:/bin")),
        )
        .map(|p| p.to_string_lossy().into_owned()),
    };
    let wartosc = match otoczenie {
        Some(o) => o.surowa("XDG_RUNTIME_DIR"),
        None => Proces.surowa("XDG_RUNTIME_DIR"),
    };
    let katalog = match wartosc {
        Some(w) if !w.is_empty() => w.to_string_lossy().into_owned(),
        _ => String::new(),
    };
    let Some(program) = program.filter(|p| !p.is_empty()) else {
        return Vec::new();
    };
    if katalog.is_empty()
        || !Path::new(&katalog)
            .join("systemd")
            .join("private")
            .exists()
    {
        return Vec::new();
    }
    let milisekundy = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| (d.as_millis() % 100_000_000) as u64)
        .unwrap_or(0);
    let nazwa = format!("{WZOR_JEDNOSTKI}{}-{}", std::process::id(), milisekundy);
    vec![
        program,
        "--user".to_owned(),
        "--scope".to_owned(),
        "--quiet".to_owned(),
        "--collect".to_owned(),
        "-p".to_owned(),
        format!("CPUQuota={LIMIT_CPU}"),
        "-p".to_owned(),
        format!("CPUWeight={WAGA_CPU}"),
        "--unit".to_owned(),
        nazwa,
        "--".to_owned(),
    ]
}

/// Limit CPU dla procesu głównego przeglądarki: Chrome z paczki sam przenosi go do `app-com.google.Chrome-<pid>`
/// `.scope`, więc ta druga jednostka dostaje własny, mniejszy limit. Zwraca nazwę jednostki albo "".
pub fn ogranicz_cpu(pid: Option<i32>) -> String {
    ogranicz_cpu_z(pid, None)
}

pub fn ogranicz_cpu_z(
    pid: Option<i32>,
    uruchom: Option<&dyn Fn(&[String]) -> Option<i32>>,
) -> String {
    if !LINUX {
        return String::new();
    }
    let Some(pid) = pid.filter(|&p| p != 0) else {
        return String::new();
    };
    let tekst = match fs::read_to_string(format!("/proc/{pid}/cgroup")) {
        Ok(tekst) => tekst,
        Err(_) => return String::new(),
    };
    let oczyszczony = system::py_strip(&tekst);
    let jednostka = oczyszczony.rsplit('/').next().unwrap_or("");
    if !jednostka.ends_with(".scope") || jednostka.starts_with(WZOR_JEDNOSTKI) {
        return String::new();
    }
    let argumenty: Vec<String> = vec![
        "/usr/bin/systemctl".to_owned(),
        "--user".to_owned(),
        "set-property".to_owned(),
        "--runtime".to_owned(),
        jednostka.to_owned(),
        format!("CPUQuota={LIMIT_CPU_GLOWNY}"),
        format!("CPUWeight={WAGA_CPU}"),
    ];
    let kod = match uruchom {
        Some(f) => f(&argumenty),
        None => {
            let mut cmd = Command::new("/usr/bin/systemctl");
            cmd.args(argumenty[1..].iter().map(String::as_str));
            match proces::proba(&mut cmd, Duration::from_secs(10)) {
                Ok(Some(wynik)) => Some(proces::kod(wynik.status)),
                _ => None,
            }
        }
    };
    if kod == Some(0) {
        jednostka.to_owned()
    } else {
        String::new()
    }
}

/// Linux: przeglądarka nie wstała, bo jądro nie daje przestrzeni nazw użytkownika (AppArmor, I41).
pub fn brak_piaskownicy(log: &Path) -> bool {
    let bajty = match fs::read(log) {
        Ok(bajty) => bajty,
        Err(_) => return false,
    };
    let tekst = String::from_utf8_lossy(&bajty);
    let liczba = tekst.chars().count();
    let start = if liczba > 4000 {
        tekst
            .char_indices()
            .nth(liczba - 4000)
            .map(|(i, _)| i)
            .unwrap_or(0)
    } else {
        0
    };
    let ogon = tekst[start..].to_lowercase();
    ogon.contains("sandbox")
        && (ogon.contains("namespace") || ogon.contains("no usable sandbox"))
}

/// PID-y procesów z `--user-data-dir=<profil>` w argumentach (Linux: /proc, macOS: ps; Windows: brak).
pub fn procesy_profilu(profil: &Path) -> Vec<i32> {
    let wlasny = std::process::id() as i32;
    let mut pidy: Vec<i32> = Vec::new();
    #[cfg(target_os = "linux")]
    {
        use std::os::unix::ffi::OsStrExt;
        let mut znak = b"--user-data-dir=".to_vec();
        znak.extend_from_slice(profil.as_os_str().as_bytes());
        if let Ok(wpisy) = fs::read_dir("/proc") {
            for wpis in wpisy.flatten() {
                let nazwa_os = wpis.file_name();
                let nazwa = nazwa_os.to_string_lossy();
                if nazwa.is_empty() || !nazwa.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Ok(pid) = nazwa.parse::<i32>() else {
                    continue;
                };
                if pid == wlasny {
                    continue;
                }
                let Ok(argv) = fs::read(format!("/proc/{nazwa}/cmdline")) else {
                    continue;
                };
                if argv
                    .split(|&b| b == 0)
                    .any(|argument| argument == znak.as_slice())
                {
                    pidy.push(pid);
                }
            }
        }
    }
    #[cfg(target_os = "macos")]
    {
        let znak = format!("--user-data-dir={}", profil.to_string_lossy());
        let mut cmd = Command::new("ps");
        cmd.args(["-axww", "-o", "pid=,command="]);
        if let Ok(Some(wynik)) = proces::proba(&mut cmd, Duration::from_secs(10)) {
            let wyjscie = String::from_utf8_lossy(&wynik.stdout);
            let tekst = jarvo_rdzen::przenosne::nowe_linie(&wyjscie);
            let igla = format!(" {znak} ");
            for linia in tekst.lines() {
                let linia = system::py_strip(linia);
                let (pid, polecenie) = match linia.split_once(' ') {
                    Some((pid, reszta)) => (pid, reszta),
                    None => (linia, ""),
                };
                if pid.is_empty() || !pid.bytes().all(|b| b.is_ascii_digit()) {
                    continue;
                }
                let Ok(pid) = pid.parse::<i32>() else {
                    continue;
                };
                if pid == wlasny {
                    continue;
                }
                let haystack = format!(" {polecenie} ");
                if haystack.contains(igla.as_str()) {
                    pidy.push(pid);
                }
            }
        }
    }
    pidy
}

/// Resztki przeglądarki Jarva na tym profilu (usługa zabita bez sprzątania, proces po fork bez exec): SIGTERM,
/// po 3 s SIGKILL. Zwraca PID-y, które znalazła.
pub fn sprzatnij_osierocone(profil: &Path, log: Option<&dyn Fn(&str)>) -> Vec<i32> {
    let pidy = procesy_profilu(profil);
    if pidy.is_empty() {
        return Vec::new();
    }
    #[cfg(unix)]
    {
        for sygnal in [libc::SIGTERM, libc::SIGKILL] {
            for &pid in &pidy {
                // SAFETY: wysyłamy sygnał do procesu z naszego profilu; błąd (proces już nie żyje) ignorujemy.
                unsafe {
                    libc::kill(pid, sygnal);
                }
            }
            let koniec = Instant::now() + Duration::from_secs(3);
            while Instant::now() < koniec && pidy.iter().any(|&p| zyje(p)) {
                std::thread::sleep(Duration::from_millis(100));
            }
            if !pidy.iter().any(|&p| zyje(p)) {
                break;
            }
        }
    }
    if let Some(log) = log {
        let lista: Vec<String> = pidy.iter().take(8).map(|p| p.to_string()).collect();
        log(&format!(
            "sprzątanie: {} procesów przeglądarki Jarva z poprzedniego startu zakończonych (pid {})",
            pidy.len(),
            lista.join(", ")
        ));
    }
    pidy
}

fn zyje(pid: i32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: kill(pid, 0) tylko sprawdza istnienie procesu.
        if unsafe { libc::kill(pid, 0) } != 0 {
            return false;
        }
        #[cfg(target_os = "linux")]
        {
            let Ok(stat) = fs::read_to_string(format!("/proc/{pid}/stat")) else {
                return false;
            };
            let po = stat.rsplit(')').next().unwrap_or("");
            return po.split_whitespace().next() != Some("Z");
        }
        #[cfg(not(target_os = "linux"))]
        {
            true
        }
    }
    #[cfg(not(unix))]
    {
        let _ = pid;
        false
    }
}

/// Część `Default/Preferences` profilu, którą ustawiamy przed każdym startem (reszta należy do przeglądarki).
pub fn preferencje(pobrane: &Path) -> Value {
    let pobrane = pobrane.to_string_lossy().into_owned();
    json!({
        "credentials_enable_service": true,
        "credentials_enable_autosignin": true,
        "profile": {
            "password_manager_enabled": true,
            "exit_type": "Normal",
            "exited_cleanly": true,
            "default_content_setting_values": {
                "notifications": 2,
                "geolocation": 2,
                "media_stream_camera": 2,
                "media_stream_mic": 2,
                "clipboard": 2,
                "midi_sysex": 2,
                "sensors": 2,
                "idle_detection": 2,
                "local_fonts": 2,
                "window_placement": 2,
                "file_system_write_guard": 2,
                "serial_guard": 2,
                "usb_guard": 2,
                "hid_guard": 2,
                "bluetooth_guard": 2,
                "automatic_downloads": 2,
                "protocol_handlers": 2
            }
        },
        "autofill": {"enabled": false, "profile_enabled": false, "credit_card_enabled": false},
        "signin": {"allowed": false, "allowed_on_next_startup": false},
        "browser": {"check_default_browser": false, "has_seen_welcome_page": true},
        "download": {
            "default_directory": pobrane.as_str(),
            "prompt_for_download": false,
            "directory_upgrade": true
        },
        "savefile": {"default_directory": pobrane.as_str()},
        "safebrowsing": {"enabled": true},
        "webrtc": {
            "ip_handling_policy": "disable_non_proxied_udp",
            "multiple_routes_enabled": false,
            "nonproxied_udp_enabled": false
        },
        "translate": {"enabled": false},
        "search": {"suggest_enabled": false},
        "alternate_error_pages": {"enabled": false},
        "session": {"restore_on_startup": 5}
    })
}

fn scal(baza: &mut Map<String, Value>, nowe: Map<String, Value>) {
    for (k, v) in nowe {
        match v {
            Value::Object(nowe_dziecko) => {
                let jest_obiekt = matches!(baza.get(&k), Some(Value::Object(_)));
                if jest_obiekt {
                    if let Some(Value::Object(dziecko)) = baza.get_mut(&k) {
                        scal(dziecko, nowe_dziecko);
                    }
                } else {
                    baza.insert(k, Value::Object(nowe_dziecko));
                }
            }
            inne => {
                baza.insert(k, inne);
            }
        }
    }
}

/// Katalog profilu i preferencje Jarva (scalone z tym, co zapisała przeglądarka).
pub fn przygotuj_profil(profil: &Path, pobrane: &Path) -> io::Result<()> {
    let domyslny = profil.join("Default");
    fs::create_dir_all(&domyslny)?;
    fs::create_dir_all(pobrane)?;
    let plik = domyslny.join("Preferences");
    let mut biezace = match fs::read_to_string(&plik) {
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(Value::Object(mapa)) => mapa,
            _ => Map::new(),
        },
        Err(_) => Map::new(),
    };
    if let Value::Object(nowe) = preferencje(pobrane) {
        scal(&mut biezace, nowe);
    }
    let wartosc = Value::Object(biezace);
    let tekst = dumps(&wartosc, false, false, None);
    let tmp = plik.with_file_name("Preferences.jarvo-tmp");
    fs::write(&tmp, tekst.as_bytes())?;
    jarvo_rdzen::przenosne::zamien(&tmp, &plik)?;
    for blokada in ["SingletonLock", "SingletonSocket", "SingletonCookie"] {
        let _ = fs::remove_file(profil.join(blokada));
    }
    Ok(())
}

pub fn rozszerzenie(nazwa: &str) -> String {
    if let Some((_, rozsz)) = nazwa.rsplit_once('.') {
        rozsz.to_lowercase()
    } else {
        String::new()
    }
}

/// Plik, którego Komputer nie zapisuje: rozszerzenie programu albo skryptu (także „faktura.pdf.exe”).
pub fn wykonywalny(nazwa: &str) -> bool {
    let oczyszczona = system::py_strip(nazwa).trim_end_matches(|c| c == '.' || c == ' ');
    let rozsz = rozszerzenie(oczyszczona);
    WYKONYWALNE.contains(rozsz.as_str())
}

fn basename_py(tekst: &str) -> &str {
    if !WINDOWS {
        return tekst.rsplit('/').next().unwrap_or("");
    }
    let po_drive = if let Some(reszta) = tekst.strip_prefix("//") {
        let mut czesci = reszta.splitn(3, '/');
        let serwer = czesci.next().unwrap_or("");
        match czesci.next() {
            Some(udzial) => {
                let zuzyte = 2 + serwer.len() + 1 + udzial.len();
                &tekst[zuzyte..]
            }
            None => "",
        }
    } else if tekst.len() >= 2
        && tekst.as_bytes()[1] == b':'
        && tekst.as_bytes()[0].is_ascii_alphabetic()
    {
        &tekst[2..]
    } else {
        tekst
    };
    po_drive.rsplit('/').next().unwrap_or("")
}

/// Nazwa pobranego pliku bez ścieżek, znaków zakazanych na Windows i nazw urządzeń, najwyżej 150 znaków.
pub fn czysta_nazwa(nazwa: &str) -> String {
    let z_ukosnikami = nazwa.replace('\\', "/");
    let basename = basename_py(&z_ukosnikami);
    let oczyszczona: String = basename
        .chars()
        .map(|c| {
            let kod = c as u32;
            if kod <= 0x1F
                || matches!(c, '<' | '>' | ':' | '"' | '/' | '\\' | '|' | '?' | '*')
            {
                '_'
            } else {
                c
            }
        })
        .collect();
    let po_stripie = system::py_strip(&oczyszczona);
    let mut nazwa = po_stripie.trim_matches('.').to_owned();
    let podstawa = nazwa.split('.').next().unwrap_or("");
    let podstawa_upper = podstawa.to_uppercase();
    let zarezerwowana = matches!(podstawa_upper.as_str(), "CON" | "PRN" | "AUX" | "NUL")
        || {
            let bajty = podstawa_upper.as_bytes();
            bajty.len() == 4
                && (bajty.starts_with(b"COM") || bajty.starts_with(b"LPT"))
                && bajty[3].is_ascii_digit()
        };
    if nazwa.is_empty() || zarezerwowana {
        let rozsz = rozszerzenie(&nazwa);
        nazwa = if rozsz.is_empty() {
            "pobrany-plik".to_owned()
        } else {
            format!("pobrany-plik.{rozsz}")
        };
    }
    if nazwa.chars().count() > 150 {
        let (rdzen, kropka, rozsz) = match nazwa.rsplit_once('.') {
            Some((rdzen, rozsz)) => (rdzen, ".", rozsz),
            None => (nazwa.as_str(), "", ""),
        };
        let rozsz: String = rozsz.chars().take(20).collect();
        let limit = 150usize.saturating_sub(rozsz.chars().count() + kropka.chars().count());
        let rdzen: String = rdzen.chars().take(limit).collect();
        let rdzen_przyciety = rdzen
            .trim_end_matches(|c| c == '.' || c == ' ')
            .to_owned();
        let rdzen = if rdzen_przyciety.is_empty() {
            "pobrany-plik".to_owned()
        } else {
            rdzen_przyciety
        };
        nazwa = format!("{rdzen}{kropka}{rozsz}");
    }
    nazwa
}

/// `czysta_nazwa`, unikalna w `katalog` („faktura (2).pdf”).
pub fn bezpieczna_nazwa(nazwa: &str, katalog: &Path) -> String {
    let nazwa = czysta_nazwa(nazwa);
    let (rdzen, kropka, rozsz) = match nazwa.rsplit_once('.') {
        Some((rdzen, rozsz)) => (rdzen, ".", rozsz),
        None => (nazwa.as_str(), "", ""),
    };
    let mut kandydat = nazwa.clone();
    let mut i: u64 = 1;
    while katalog.join(&kandydat).exists() {
        i += 1;
        kandydat = if kropka.is_empty() {
            format!("{nazwa} ({i})")
        } else {
            format!("{rdzen} ({i}){kropka}{rozsz}")
        };
    }
    kandydat
}
