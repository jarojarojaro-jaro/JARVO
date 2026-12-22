//! Wspólne klocki skryptów Wideografa: formaty, FFmpeg/ffprobe, lektor, napisy ASS/SRT, cache.
//!
//! Port 1:1 `profiles/jarvo-wideo/scripts/wideo_lib.py` bez Pythona i PyO3. Logika edytora HQ jest w
//! `crate::edytor`, a liczby w tekście w `jarvo_narzedzia::profiles_fakty` (ten sam zapis co Wideograf).
//! Lektor lokalny idzie przez `jarvo-tts` i `jarvo-stt`; Edge TTS nie jest przeniesiony (jasny błąd).

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fs::{self, File, OpenOptions};
use std::io::{Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{LazyLock, Mutex, Once};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Number, Value};
use sha2::{Digest, Sha256};
use unicode_normalization::{UnicodeNormalization, char::is_combining_mark};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_fundament::{json as fjson, proces, skrot, tekst as ftekst};
use jarvo_narzedzia::profiles_eksperyment;
use jarvo_narzedzia::profiles_fakty;

use crate::edytor::{self, Dane, ZasadyNapisy};

// ------------------------------------------------------------------ formaty

/// Proporcje → rozdzielczość finalna (szkic: połowa), w kolejności jak w Pythonie.
pub const FORMATS: [(&str, (i64, i64)); 4] = [
    ("9:16", (1080, 1920)),
    ("16:9", (1920, 1080)),
    ("1:1", (1080, 1080)),
    ("4:5", (1080, 1350)),
];
pub const FPS: i64 = 30;
/// Zakres „TV” (limited) + yuv420p.
pub const TV_RANGE: &str = "scale=out_range=tv,format=yuv420p";
/// Sceny normalizowane naraz (`JARVO_WIDEO_ROWNOLEGLE`).
pub static PARALLEL: LazyLock<i64> = LazyLock::new(|| {
    std::env::var("JARVO_WIDEO_ROWNOLEGLE")
        .ok()
        .and_then(|s| system::py_strip(&s).parse::<i64>().ok())
        .map_or(1, |n| n.max(1))
});
pub const DEFAULT_VOICE: &str = "pl-PL-Matcha-Meski";
pub const PL_VOICES: [(&str, &str); 2] = [
    ("pl-PL-MarekNeural", "męski, spokojny"),
    ("pl-PL-ZofiaNeural", "żeński, ciepły"),
];
pub const LOCAL_VOICES: [(&str, &str); 3] = [
    (
        "pl-PL-Matcha-Meski",
        "polski, męski, lokalny (Matcha, bez sieci, głos syntetyczny)",
    ),
    (
        "pl-PL-Matcha-Damski",
        "polski, żeński, lokalny (Matcha, bez sieci, głos syntetyczny)",
    ),
    ("en-US-Paradee", "angielski, lokalny (Paradee, bez sieci)"),
];
pub const EDGE_FALLBACK: [(&str, &str); 2] = [
    ("pl-PL-Matcha-Meski", "pl-PL-MarekNeural"),
    ("pl-PL-Matcha-Damski", "pl-PL-ZofiaNeural"),
];

pub fn bez_klamer(text: &str) -> String {
    text.replace(['{', '}'], "")
}

pub fn parse_format(fmt: &str) -> Result<(i64, i64), Blad> {
    let f = system::py_strip(fmt).replace(['x', '/'], ":");
    for (nazwa, rozmiar) in FORMATS {
        if nazwa == f {
            return Ok(rozmiar);
        }
    }
    let dostepne: Vec<&str> = FORMATS.iter().map(|(k, _)| *k).collect();
    Err(Blad::komunikat(
        Rodzaj::Wyjscie,
        format!(
            "Nieznany format {}. Dostępne: {}",
            system::repr_napisu(&f),
            dostepne.join(", ")
        ),
    ))
}

pub fn fmt_slug(fmt: &str) -> String {
    fmt.replace(':', "x")
}

pub fn orientation(fmt: &str) -> Result<&'static str, Blad> {
    let (w, h) = parse_format(fmt)?;
    Ok(if h > w {
        "portrait"
    } else if w > h {
        "landscape"
    } else {
        "square"
    })
}

/// Pythonowe `int(round(n / 2)) * 2` (połówki do parzystej).
pub fn even(n: f64) -> i64 {
    edytor::zaokraglij_do_int(n / 2.0) * 2
}

// ------------------------------------------------------------------ cache i ścieżki

/// Wspólny cache Wideografa (pobrane ujęcia, lektor, znormalizowane sceny).
pub fn cache_dir(parts: &[&str]) -> Result<PathBuf, Blad> {
    let mut baza: Option<OsString> = std::env::var_os("JARVO_WIDEO_CACHE").filter(|v| !v.is_empty());
    if baza.is_none()
        && let Some(dane) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty())
    {
        let mut p = PathBuf::from(dane);
        p.push("cache");
        p.push("wideo");
        baza = Some(p.into_os_string());
    }
    let base = match baza {
        Some(v) => PathBuf::from(v),
        None => system::dom()?.join(".cache").join("jarvo-wideo"),
    };
    let mut p = base;
    for part in parts {
        p.push(*part);
    }
    fs::create_dir_all(&p).map_err(|e| Blad::systemu(e, &p))?;
    Ok(system::pathlib(p.as_os_str()))
}

/// Katalog na katalogi robocze renderu (`dir` dla tempfile); natywnie `<dane>/jarvo/cache/wideo/robocze`.
pub fn baza_robocza() -> Result<Option<PathBuf>, Blad> {
    if std::env::var_os("JARVO_DATA_DIR").is_some_and(|v| !v.is_empty()) {
        Ok(Some(cache_dir(&["robocze"])?))
    } else {
        Ok(None)
    }
}

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

/// Nowy katalog na pliki robocze renderu w `baza_robocza()` (albo w katalogu tymczasowym systemu).
pub fn katalog_roboczy(prefix: &str) -> Result<PathBuf, Blad> {
    let baza = baza_robocza()?;
    mkdtemp(prefix, baza.as_deref())
}

fn mkdtemp(prefix: &str, katalog: Option<&Path>) -> Result<PathBuf, Blad> {
    const ZNAKI: &[u8; 37] = b"abcdefghijklmnopqrstuvwxyz0123456789_";
    let baza = match katalog {
        Some(k) => k.to_path_buf(),
        None => std::env::temp_dir(),
    };
    let mut buf = [0u8; 8];
    for _ in 0..10_000 {
        if getrandom::getrandom(&mut buf).is_err() {
            let mut ziarno = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map(|d| d.as_nanos() as u64)
                .unwrap_or(0)
                ^ ((std::process::id() as u64) << 32)
                ^ LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
            for b in &mut buf {
                ziarno ^= ziarno << 13;
                ziarno ^= ziarno >> 7;
                ziarno ^= ziarno << 17;
                *b = (ziarno & 0xff) as u8;
            }
        }
        let nazwa: String = buf
            .iter()
            .map(|b| char::from(ZNAKI[(*b as usize) % ZNAKI.len()]))
            .collect();
        let p = baza.join(format!("{prefix}{nazwa}"));
        #[cfg(not(unix))]
        let db = fs::DirBuilder::new();
        #[cfg(unix)]
        let db = {
            use std::os::unix::fs::DirBuilderExt;
            let mut db = fs::DirBuilder::new();
            db.mode(0o700);
            db
        };
        match db.create(&p) {
            Ok(()) => return Ok(system::pathlib(p.as_os_str())),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(Blad::systemu(e, &p)),
        }
    }
    Err(Blad::komunikat(
        Rodzaj::PlikIstnieje,
        "No usable temporary directory name found",
    ))
}

// ------------------------------------------------------------------ miejsca renderu

pub const RENDER_MIEJSCA: i64 = 2;
pub const RENDER_WOLNA: f64 = 30.0;
/// Windows: blokujemy bajt daleko za treścią, więc pid w pliku miejsca da się przeczytać.
pub const BAJT_BLOKADY: i64 = 1 << 20;

#[cfg(windows)]
#[repr(C)]
struct MemoryStatusEx {
    dw_length: u32,
    dw_memory_load: u32,
    ull_total_phys: u64,
    ull_avail_phys: u64,
    ull_total_page_file: u64,
    ull_avail_page_file: u64,
    ull_total_virtual: u64,
    ull_avail_virtual: u64,
    ull_avail_extended_virtual: u64,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GlobalMemoryStatusEx(lp_buffer: *mut MemoryStatusEx) -> i32;
}

/// `(procent, GB)` dostępnej pamięci z GlobalMemoryStatusEx; None poza Windows.
pub fn _pamiec_windows() -> Option<(f64, f64)> {
    #[cfg(windows)]
    {
        let mut stan = MemoryStatusEx {
            dw_length: std::mem::size_of::<MemoryStatusEx>() as u32,
            dw_memory_load: 0,
            ull_total_phys: 0,
            ull_avail_phys: 0,
            ull_total_page_file: 0,
            ull_avail_page_file: 0,
            ull_total_virtual: 0,
            ull_avail_virtual: 0,
            ull_avail_extended_virtual: 0,
        };
        // SAFETY: struktura ma rozmiar i układ Win32 MEMORYSTATUSEX, wskaźnik jest lokalny i żywy.
        let ok = unsafe { GlobalMemoryStatusEx(&mut stan) };
        if ok == 0 || stan.ull_total_phys == 0 {
            return None;
        }
        Some((
            100.0 * stan.ull_avail_phys as f64 / stan.ull_total_phys as f64,
            stan.ull_avail_phys as f64 / 1_073_741_824.0,
        ))
    }
    #[cfg(not(windows))]
    {
        None
    }
}

/// `(procent, GB)` dostępnej pamięci: cgroup v2, potem /proc/meminfo, na Windows GlobalMemoryStatusEx.
pub fn wolna_pamiec() -> (f64, f64) {
    if let Ok(limit_s) = fs::read_to_string("/sys/fs/cgroup/memory.max") {
        let limit_s = system::py_strip(&limit_s);
        if !limit_s.is_empty()
            && limit_s.chars().all(|c| c.is_ascii_digit())
            && let Ok(limit) = limit_s.parse::<u64>()
            && limit > 0
            && let Ok(cur_s) = fs::read_to_string("/sys/fs/cgroup/memory.current")
            && let Ok(cur) = system::py_strip(&cur_s).parse::<u64>()
        {
            let wolne = limit as i128 - cur as i128;
            let wolne_f = wolne as f64;
            return (100.0 * wolne_f / limit as f64, wolne_f / 1_073_741_824.0);
        }
    }
    if let Ok(info) = fs::read_to_string("/proc/meminfo") {
        let mut avail: Option<u64> = None;
        let mut total: Option<u64> = None;
        for line in info.lines() {
            if let Some((k, v)) = line.split_once(':') {
                match k {
                    "MemAvailable" => {
                        avail = system::py_split(v).next().and_then(|x| x.parse::<u64>().ok());
                    }
                    "MemTotal" => {
                        total = system::py_split(v).next().and_then(|x| x.parse::<u64>().ok());
                    }
                    _ => {}
                }
            }
        }
        if let (Some(a), Some(t)) = (avail, total)
            && t > 0
        {
            return (100.0 * a as f64 / t as f64, a as f64 / 1_048_576.0);
        }
    }
    if let Some(wynik) = _pamiec_windows() {
        return wynik;
    }
    (100.0, 8.0)
}

// ------------------------------------------------------------------ blokada pliku (POSIX i Windows)

#[cfg(windows)]
#[repr(C)]
struct Overlapped {
    internal: usize,
    internal_high: usize,
    offset: u32,
    offset_high: u32,
    h_event: *mut std::ffi::c_void,
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn LockFileEx(
        h_file: *mut std::ffi::c_void,
        flags: u32,
        reserved: u32,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
    fn UnlockFileEx(
        h_file: *mut std::ffi::c_void,
        reserved: u32,
        bytes_low: u32,
        bytes_high: u32,
        overlapped: *mut Overlapped,
    ) -> i32;
}

#[cfg(windows)]
fn nakladka_blokady() -> Overlapped {
    Overlapped {
        internal: 0,
        internal_high: 0,
        offset: BAJT_BLOKADY as u32,
        offset_high: 0,
        h_event: std::ptr::null_mut(),
    }
}

/// Wyłączna blokada otwartego pliku: flock na POSIX, LockFileEx (bajt `BAJT_BLOKADY`) na Windows.
/// `Ok(false)` przy `czekaj=false`, gdy plik trzyma ktoś inny.
pub fn zablokuj(plik: &File, czekaj: bool) -> Result<bool, Blad> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        let tryb = libc::LOCK_EX | (if czekaj { 0 } else { libc::LOCK_NB });
        loop {
            // SAFETY: deskryptor otwartego pliku.
            if unsafe { libc::flock(plik.as_raw_fd(), tryb) } == 0 {
                return Ok(true);
            }
            let blad = std::io::Error::last_os_error();
            match blad.kind() {
                std::io::ErrorKind::Interrupted => continue,
                std::io::ErrorKind::WouldBlock if !czekaj => return Ok(false),
                _ => return Err(Blad::bez_sciezki(blad)),
            }
        }
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        const LOCKFILE_FAIL_IMMEDIATELY: u32 = 0x0000_0001;
        const LOCKFILE_EXCLUSIVE_LOCK: u32 = 0x0000_0002;
        loop {
            let mut o = nakladka_blokady();
            let flagi = LOCKFILE_EXCLUSIVE_LOCK | (if czekaj { 0 } else { LOCKFILE_FAIL_IMMEDIATELY });
            // SAFETY: uchwyt otwartego pliku, struktura OVERLAPPED z przesunięciem na BAJT_BLOKADY.
            let ok = unsafe { LockFileEx(plik.as_raw_handle(), flagi, 0, 1, 0, &mut o) };
            if ok != 0 {
                return Ok(true);
            }
            if !czekaj {
                return Ok(false);
            }
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (plik, czekaj);
        Err(Blad::komunikat(
            Rodzaj::Runtime,
            "blokada pliku niedostępna na tej platformie",
        ))
    }
}

/// Zwalnia blokadę z `zablokuj` (plik zostaje otwarty).
pub fn odblokuj(plik: &File) -> Result<(), Blad> {
    #[cfg(unix)]
    {
        use std::os::unix::io::AsRawFd;
        // SAFETY: deskryptor otwartego pliku.
        if unsafe { libc::flock(plik.as_raw_fd(), libc::LOCK_UN) } != 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::AsRawHandle;
        let mut o = nakladka_blokady();
        // SAFETY: uchwyt otwartego pliku i ta sama struktura OVERLAPPED co przy blokadzie.
        let ok = unsafe { UnlockFileEx(plik.as_raw_handle(), 0, 1, 0, &mut o) };
        if ok == 0 {
            return Err(Blad::bez_sciezki(std::io::Error::last_os_error()));
        }
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = plik;
        Ok(())
    }
}

/// Do nazwy katalogu miejsc renderu: uid na POSIX, nazwa konta na Windows.
pub fn _uzytkownik() -> String {
    #[cfg(unix)]
    {
        // SAFETY: getuid() nie ma błędów i nie dotyka pamięci.
        unsafe { libc::getuid() }.to_string()
    }
    #[cfg(windows)]
    {
        for nazwa in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
            if let Ok(v) = std::env::var(nazwa)
                && !v.is_empty()
            {
                return v;
            }
        }
        "uzytkownik".to_owned()
    }
    #[cfg(not(any(unix, windows)))]
    {
        "uzytkownik".to_owned()
    }
}

struct StrazMiejsca {
    plik: Option<File>,
    stare_zajete: Option<OsString>,
    ustawione_zajete: bool,
}

impl Drop for StrazMiejsca {
    fn drop(&mut self) {
        if self.ustawione_zajete {
            // SAFETY: przywracamy zmienną środowiskową ustawioną przez z_miejscem_renderu w tym samym wątku.
            unsafe {
                match &self.stare_zajete {
                    Some(v) => std::env::set_var("JARVO_RENDER_ZAJETE", v.as_os_str()),
                    None => std::env::remove_var("JARVO_RENDER_ZAJETE"),
                }
            }
        }
        if let Some(plik) = self.plik.take() {
            let _ = odblokuj(&plik);
        }
    }
}

fn otworz_miejsce(path: &Path) -> Result<File, Blad> {
    let mut opcje = OpenOptions::new();
    opcje.read(true).append(true).create(true);
    opcje.open(path).map_err(|e| Blad::systemu(e, path))
}

fn zajmij_miejsce(co: &str, czekaj_s: f64) -> Result<StrazMiejsca, Blad> {
    if std::env::var_os("JARVO_RENDER_ZAJETE").is_some_and(|v| v.as_os_str() == OsStr::new("1")) {
        return Ok(StrazMiejsca {
            plik: None,
            stare_zajete: None,
            ustawione_zajete: false,
        });
    }
    let miejsca = std::env::var("JARVO_RENDER_MIEJSCA")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| fjson::parsuj::<i64>(&s))
        .unwrap_or(RENDER_MIEJSCA)
        .max(1);
    let prog = std::env::var("JARVO_RENDER_WOLNA")
        .ok()
        .filter(|s| !s.is_empty())
        .and_then(|s| fjson::parsuj::<f64>(&s))
        .unwrap_or(RENDER_WOLNA);
    let katalog = std::env::var_os("JARVO_RENDER_KATALOG")
        .filter(|v| !v.is_empty())
        .map(PathBuf::from)
        .unwrap_or_else(|| std::env::temp_dir().join(format!("jarvo-render-{}", _uzytkownik())));
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    let start = Instant::now();
    let mut nastepny_komunikat = 0.0f64;
    let moje: File = loop {
        let mut moje: Option<File> = None;
        let mut zajete = 0i64;
        for i in 0..miejsca {
            let sciezka = katalog.join(format!("miejsce{i}"));
            let plik = otworz_miejsce(&sciezka)?;
            if !zablokuj(&plik, false)? {
                zajete += 1;
                continue;
            }
            if moje.is_none() {
                moje = Some(plik);
            } else {
                odblokuj(&plik)?;
            }
        }
        if moje.is_some() && (zajete == 0 || wolna_pamiec().0 >= prog) {
            break match moje {
                Some(p) => p,
                None => {
                    return Err(Blad::komunikat(Rodzaj::Runtime, "brak miejsca renderu"));
                }
            };
        }
        let mam_miejsce = moje.is_some();
        if let Some(plik) = moje.take() {
            odblokuj(&plik)?;
        }
        let czekam = start.elapsed().as_secs_f64();
        if czekam >= nastepny_komunikat {
            let powod = if mam_miejsce {
                format!("wolna pamięć < {}% przy trwającym renderze", edytor::py_g(prog))
            } else {
                "wszystkie miejsca zajęte".to_owned()
            };
            eprintln!("⏳ {co}: czekam na miejsce renderu ({powod}; najwyżej {miejsca} naraz)");
            nastepny_komunikat = czekam + 60.0;
        }
        if czekaj_s > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(czekaj_s));
        }
    };
    let stare = std::env::var_os("JARVO_RENDER_ZAJETE");
    // SAFETY: podprocesy renderu (ffmpeg, html_wideo) mają wiedzieć, że są już w środku renderu.
    unsafe {
        std::env::set_var("JARVO_RENDER_ZAJETE", "1");
    }
    let mut straz = StrazMiejsca {
        plik: Some(moje),
        stare_zajete: stare,
        ustawione_zajete: true,
    };
    if let Some(plik) = straz.plik.as_mut() {
        plik.seek(SeekFrom::Start(0)).map_err(Blad::bez_sciezki)?;
        plik.set_len(0).map_err(Blad::bez_sciezki)?;
        plik.write_all(format!("{} {}\n", std::process::id(), co).as_bytes())
            .map_err(Blad::bez_sciezki)?;
        plik.flush().map_err(Blad::bez_sciezki)?;
    }
    Ok(straz)
}

/// Najwyżej `JARVO_RENDER_MIEJSCA` renderów naraz; kolejny obok trwającego przy wolnej pamięci ≥ progu.
/// Render z renderu (`JARVO_RENDER_ZAJETE=1`) nie zajmuje drugiego miejsca.
pub fn z_miejscem_renderu<T>(co: &str, czekaj_s: f64, f: impl FnOnce() -> T) -> T {
    match zajmij_miejsce(co, czekaj_s) {
        Ok(straz) => {
            let wynik = f();
            drop(straz);
            wynik
        }
        Err(e) => {
            eprintln!("⚠️ {co}: nie udało się zająć miejsca renderu ({e}); renderuję bez miejsca");
            f()
        }
    }
}

// ------------------------------------------------------------------ skróty, klucze, slug

/// `sha256(json.dumps(it, sort_keys=True, ensure_ascii=False, default=str) + "\0" ...)` obcięty do 20 znaków.
pub fn digest(items: &[Value]) -> String {
    let mut h = Sha256::new();
    for it in items {
        let s = fjson::dumps(it, false, true, None);
        h.update(s.as_bytes());
        h.update(b"\0");
    }
    let skrot = skrot::hex(&h.finalize());
    skrot.chars().take(20).collect()
}

/// `[str(path.resolve()), st_size, int(st_mtime)]`.
pub fn file_key(path: &Path) -> Result<Value, Blad> {
    let meta = fs::metadata(path).map_err(|e| Blad::systemu(e, path))?;
    let rozwiazana = system::realpath(path.as_os_str()).map_err(Blad::bez_sciezki)?;
    let mtime = match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs() as i64,
            Err(e) => -(e.duration().as_secs() as i64),
        },
        Err(e) => return Err(Blad::bez_sciezki(e)),
    };
    Ok(Value::Array(vec![
        Value::String(edytor::tekst_sciezki(&rozwiazana)),
        Value::Number(meta.len().into()),
        Value::Number(mtime.into()),
    ]))
}

/// NFKD, bez znaków łączących, małe litery, niealfanumeryczne → `-`; limit znaków, bez końcowego `-`.
pub fn slugify(text: &str, limit: usize) -> String {
    let zamienione = text.replace('ł', "l").replace('Ł', "L");
    let bez_znakow: String = zamienione
        .nfkd()
        .filter(|c| !is_combining_mark(*c))
        .collect::<String>()
        .to_lowercase();
    let t = RE_NIE_ALNUM.replace_all(&bez_znakow, "-");
    let t = t.trim_matches('-');
    let obciete: String = t.chars().take(limit).collect();
    let wynik = obciete.trim_end_matches('-');
    if wynik.is_empty() {
        "film".to_owned()
    } else {
        wynik.to_owned()
    }
}

static RE_NIE_ALNUM: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").expect("wzorzec slugify"));

// ------------------------------------------------------------------ FFmpeg

/// Wynik uruchomienia ffmpeg/ffprobe (odpowiednik `subprocess.CompletedProcess`).
#[derive(Debug, Clone)]
pub struct Wynik {
    pub args: Vec<String>,
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

fn blad_wyjscie(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Wyjscie, tekst)
}

fn blad_wartosc(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn blad_zly_typ(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, tekst)
}

fn json_parse(tekst: &str) -> Result<Value, Blad> {
    profiles_eksperyment::parsuj_json(tekst)
}

fn float_tekstu(s: &str) -> Result<f64, Blad> {
    fjson::parsuj::<f64>(s)
        .ok_or_else(|| blad_wartosc(format!("could not convert string to float: {}", system::repr_napisu(s))))
}

fn int_tekstu(s: &str) -> Result<i64, Blad> {
    fjson::parsuj::<i64>(s).ok_or_else(|| {
        blad_wartosc(format!(
            "invalid literal for int() with base 10: {}",
            system::repr_napisu(s)
        ))
    })
}

fn int_z_json(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(u as i64)
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(blad_zly_typ("int() argument must be a string or a real number"))
            }
        }
        Value::String(s) => int_tekstu(s),
        _ => Err(blad_zly_typ(format!(
            "int() argument must be a string or a real number, not '{}'",
            fjson::typ_pythona(v)
        ))),
    }
}

fn liczba_f64_value(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn env_biezace() -> HashMap<String, String> {
    std::env::vars_os()
        .map(|(k, v)| (k.to_string_lossy().into_owned(), v.to_string_lossy().into_owned()))
        .collect()
}

fn ostatnie_linie(stderr: &str, stdout: &str, ile: usize) -> String {
    let wybrane = if !stderr.is_empty() { stderr } else { stdout };
    let linie: Vec<&str> = ftekst::linie(system::py_strip(wybrane));
    let start = linie.len().saturating_sub(ile);
    linie[start..].join("\n")
}

fn ogon_bledu(stderr: &str, stdout: &str) -> String {
    let wybrane = if !stderr.is_empty() { stderr } else { stdout };
    let linie: Vec<&str> = ftekst::linie(system::py_strip(wybrane));
    let mut wynik: Vec<&str> = Vec::new();
    for l in linie.iter().take(6) {
        if !wynik.contains(l) {
            wynik.push(l);
        }
    }
    for l in linie.iter().skip(linie.len().saturating_sub(6)) {
        if !wynik.contains(l) {
            wynik.push(l);
        }
    }
    wynik.join("\n")
}

/// Program z PATH albo SystemExit z komunikatem Jarva.
pub fn need(tool: &str) -> Result<String, Blad> {
    match system::ktory(OsStr::new(tool), None) {
        Some(p) => Ok(p.to_string_lossy().into_owned()),
        None => Err(blad_wyjscie(format!(
            "Brak {tool} w PATH (instalacja Jarva ma FFmpeg z manifestu, obraz Hermesa w /usr/bin)."
        ))),
    }
}

/// Uruchom FFmpeg/ffprobe; przy błędzie zwraca `Rodzaj::Runtime` z ogonem stderr (pierwsze i ostatnie 6 linii).
pub fn run<S: AsRef<str>>(cmd: &[S], cwd: Option<&Path>, quiet: bool) -> Result<Wynik, Blad> {
    let mut argv: Vec<String> = cmd.iter().map(|x| x.as_ref().to_owned()).collect();
    if argv.is_empty() {
        return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
    }
    if argv[0] == "ffmpeg" {
        let mut nowe = Vec::with_capacity(argv.len() + 4);
        nowe.push("ffmpeg".to_owned());
        nowe.push("-nostdin".to_owned());
        nowe.push("-hide_banner".to_owned());
        nowe.push("-loglevel".to_owned());
        nowe.push((if quiet { "error" } else { "info" }).to_owned());
        nowe.extend(argv.into_iter().skip(1));
        argv = nowe;
    }
    let mut command = Command::new(&argv[0]);
    command.args(&argv[1..]);
    if let Some(cwd) = cwd {
        command.current_dir(cwd);
    }
    let env = env_krojow(None)?;
    if let Some(v) = env.get("FONTCONFIG_FILE") {
        command.env("FONTCONFIG_FILE", v.as_str());
    }
    let wyjscie = command.output().map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
    let returncode = proces::kod(wyjscie.status);
    let stdout = proces::tekst(&wyjscie.stdout);
    let stderr = proces::tekst(&wyjscie.stderr);
    if returncode != 0 {
        let tail = ogon_bledu(&stderr, &stdout);
        return Err(Blad::komunikat(
            Rodzaj::Runtime,
            format!("{} zakończył się błędem ({}):\n{}", argv[0], returncode, tail),
        ));
    }
    Ok(Wynik {
        args: argv,
        returncode,
        stdout,
        stderr,
    })
}

/// Obrót wyświetlania w stopniach: macierz obrotu albo stary tag `rotate`.
pub fn obrot(v: &Value) -> i64 {
    let dane = edytor::dane_z_json(v);
    edytor::obrot(&dane)
}

/// Parametry pliku: te same klucze i wartości co w Pythonie.
pub fn probe(path: &Path) -> Result<Value, Blad> {
    let show = format!(
        "stream=index,codec_type,codec_name,width,height,r_frame_rate,pix_fmt,sample_rate,channels,{}:stream_side_data={}:stream_tags=rotate:format=duration,size,format_name",
        edytor::PROBE_KOLOR,
        edytor::PROBE_SIDE
    );
    let cmd = vec![
        "ffprobe".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-show_entries".to_owned(),
        show,
        "-of".to_owned(),
        "json".to_owned(),
        edytor::tekst_sciezki(path),
    ];
    let res = run(&cmd, None, true)?;
    let tekst = if res.stdout.is_empty() {
        "{}"
    } else {
        res.stdout.as_str()
    };
    let data = json_parse(tekst)?;
    let streams = data
        .get("streams")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let v = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("video"));
    let a = streams
        .iter()
        .find(|s| s.get("codec_type").and_then(Value::as_str) == Some("audio"));
    let mut fps = 0.0f64;
    if let Some(v) = v
        && let Some(r) = v
            .get("r_frame_rate")
            .filter(|x| fjson::prawdziwa(x))
            .and_then(Value::as_str)
        && r.contains('/')
    {
        let czesci: Vec<&str> = r.split('/').collect();
        if czesci.len() != 2 {
            return Err(blad_wartosc("too many values to unpack (expected 2)"));
        }
        let n = float_tekstu(czesci[0])?;
        let d = float_tekstu(czesci[1])?;
        fps = if d != 0.0 { n / d } else { 0.0 };
    }
    let fmt = data.get("format").and_then(Value::as_object);
    let duration = match fmt.and_then(|m| m.get("duration")).filter(|x| fjson::prawdziwa(x)) {
        Some(x) => fjson::float_json(x)?,
        None => 0.0,
    };
    let size = match fmt.and_then(|m| m.get("size")).filter(|x| fjson::prawdziwa(x)) {
        Some(x) => int_z_json(x)?,
        None => 0,
    };
    let format_name = fmt
        .and_then(|m| m.get("format_name"))
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));

    let video = match v {
        Some(v) => {
            let mut vo = Map::new();
            vo.insert("codec".to_owned(), v.get("codec_name").cloned().unwrap_or(Value::Null));
            let obrocone = matches!(obrot(v), 90 | 270);
            let (wv, hv) = if obrocone {
                (
                    v.get("height").cloned().unwrap_or(Value::Null),
                    v.get("width").cloned().unwrap_or(Value::Null),
                )
            } else {
                (
                    v.get("width").cloned().unwrap_or(Value::Null),
                    v.get("height").cloned().unwrap_or(Value::Null),
                )
            };
            vo.insert("width".to_owned(), wv);
            vo.insert("height".to_owned(), hv);
            vo.insert("fps".to_owned(), liczba_f64_value(edytor::zaokraglij(fps, 3)));
            vo.insert("pix_fmt".to_owned(), v.get("pix_fmt").cloned().unwrap_or(Value::Null));
            let hd = if is_image(path) {
                None
            } else {
                edytor::hdr(&edytor::dane_z_json(v))
            };
            let hdr_rodzaj = hd
                .as_ref()
                .and_then(|d| d.get("rodzaj"))
                .map(edytor::json_z_dane)
                .unwrap_or(Value::Null);
            let hdr_uwaga = hd
                .as_ref()
                .and_then(|d| d.get("uwaga"))
                .map(edytor::json_z_dane)
                .unwrap_or(Value::Null);
            let sdr_lancuch = edytor::sdr_filter(hd.as_ref());
            vo.insert("hdr".to_owned(), hdr_rodzaj);
            vo.insert("hdr_uwaga".to_owned(), hdr_uwaga);
            vo.insert("sdr".to_owned(), Value::String(sdr_lancuch));
            Value::Object(vo)
        }
        None => Value::Null,
    };
    let audio = match a {
        Some(a) => {
            let sr = match a.get("sample_rate").filter(|x| fjson::prawdziwa(x)) {
                Some(x) => int_z_json(x)?,
                None => 0,
            };
            let mut ao = Map::new();
            ao.insert("codec".to_owned(), a.get("codec_name").cloned().unwrap_or(Value::Null));
            ao.insert("sample_rate".to_owned(), Value::Number(sr.into()));
            ao.insert("channels".to_owned(), a.get("channels").cloned().unwrap_or(Value::Null));
            Value::Object(ao)
        }
        None => Value::Null,
    };
    let mut wynik = Map::new();
    wynik.insert("duration".to_owned(), liczba_f64_value(duration));
    wynik.insert("size".to_owned(), Value::Number(size.into()));
    wynik.insert("format_name".to_owned(), format_name);
    wynik.insert("video".to_owned(), video);
    wynik.insert("audio".to_owned(), audio);
    Ok(Value::Object(wynik))
}

pub fn duration(path: &Path) -> Result<f64, Blad> {
    let p = probe(path)?;
    Ok(p.get("duration").and_then(Value::as_f64).unwrap_or(0.0))
}

/// `edytor.koder_wideo(crf, preset, limity, wymiar)` z bieżącego otoczenia (karta albo x264).
pub fn koder_wideo(crf: i64, preset: &str, limity: bool, wymiar: Option<(i64, i64)>) -> Result<edytor::Koder, Blad> {
    edytor::koder_wideo(crf, preset, limity, wymiar)
}

/// Łańcuch HDR → zwykły obraz albo "" (zwykły film, zdjęcie, brak obrazu).
pub fn sdr(path: &Path) -> Result<String, Blad> {
    let p = probe(path)?;
    sdr_z_probe(path, &p)
}

/// Jak `sdr`, na już odczytanym `probe` (bez drugiego ffprobe).
pub fn sdr_z_probe(path: &Path, p: &Value) -> Result<String, Blad> {
    let v = p.get("video").and_then(Value::as_object);
    let hdr = v
        .and_then(|m| m.get("hdr"))
        .filter(|x| fjson::prawdziwa(x))
        .and_then(Value::as_str);
    if let Some(h) = hdr {
        let uwaga = v
            .and_then(|m| m.get("hdr_uwaga"))
            .filter(|x| fjson::prawdziwa(x))
            .and_then(Value::as_str);
        let mut tekst = format!(
            "HDR ({h}): {} przeliczam na zwykły obraz (SDR)",
            edytor::nazwa_sciezki(path)
        );
        if let Some(u) = uwaga {
            tekst.push_str(&format!("; uwaga: {u}"));
        }
        eprintln!("{tekst}");
    }
    let lancuch = v.and_then(|m| m.get("sdr")).and_then(Value::as_str).unwrap_or("");
    Ok(lancuch.to_owned())
}

// ------------------------------------------------------------------ kroje

/// Zmienne instalacji Jarva z krojami (kolejność ZMIENNE_KROJOW).
pub const ZMIENNE_KROJOW: [&str; 4] = [
    "JARVO_FONTY_INTER",
    "JARVO_FONTY_DEJAVU",
    "JARVO_FONTY_NOTO_SANS",
    "JARVO_FONTY_NOTO_EMOJI",
];

pub fn katalogi_krojow() -> Vec<PathBuf> {
    let mut out = Vec::new();
    for zmienna in ZMIENNE_KROJOW {
        if let Some(k) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = system::pathlib(k.as_os_str());
            if p.is_dir() {
                out.push(p);
            }
        }
    }
    out
}

pub fn sciezka_filtra(p: &Path) -> Result<String, Blad> {
    let s = if cfg!(windows) {
        edytor::as_posix(p)
    } else {
        edytor::tekst_sciezki(p)
    };
    if s.contains('\'') {
        return Err(blad_wartosc(format!("apostrof w ścieżce: {s}")));
    }
    Ok(format!("'{}'", s.replace(':', "\\:")))
}

pub fn kroje_napisow() -> Option<PathBuf> {
    let k = std::env::var_os("JARVO_FONTY_INTER")?;
    if k.is_empty() {
        return None;
    }
    let katalog = system::pathlib(k.as_os_str());
    if !katalog.is_dir() {
        return None;
    }
    let ma = fs::read_dir(&katalog).ok().is_some_and(|it| {
        it.filter_map(|e| e.ok()).any(|e| {
            let nazwa = e.file_name();
            let nazwa = nazwa.to_string_lossy();
            nazwa.starts_with("Inter-") && nazwa.ends_with(".otf")
        })
    });
    if ma { Some(katalog) } else { None }
}

pub fn opcja_fontsdir(katalog: Option<&Path>) -> String {
    let kat = match katalog {
        Some(k) => Some(k.to_path_buf()),
        None => kroje_napisow(),
    };
    let Some(kat) = kat else {
        return String::new();
    };
    match sciezka_filtra(&kat) {
        Ok(s) => format!(":fontsdir={s}"),
        Err(_) => String::new(),
    }
}

fn xml_escape(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

fn sciezka_fonts(p: &Path) -> String {
    let s = if cfg!(windows) {
        edytor::as_posix(p)
    } else {
        edytor::tekst_sciezki(p)
    };
    xml_escape(&s)
}

pub fn fonts_conf(katalogi: &[PathBuf], cache: &Path) -> String {
    let mut wiersze: Vec<String> = vec![
        "<?xml version=\"1.0\"?>".to_owned(),
        "<!DOCTYPE fontconfig SYSTEM \"urn:fontconfig:fonts.dtd\">".to_owned(),
        "<!-- Jarvo: kroje Wideografa (profiles/jarvo-wideo/scripts/wideo_lib.py, fonts_conf); plik odtwarzany -->"
            .to_owned(),
        "<fontconfig>".to_owned(),
    ];
    for k in katalogi {
        wiersze.push(format!("  <dir>{}</dir>", sciezka_fonts(k)));
    }
    if cfg!(windows) {
        wiersze.push("  <dir>WINDOWSFONTDIR</dir>".to_owned());
    } else if system::SYS_PLATFORM == "darwin" {
        for d in ["/System/Library/Fonts", "/Library/Fonts", "~/Library/Fonts"] {
            wiersze.push(format!("  <dir>{d}</dir>"));
        }
    } else if Path::new("/etc/fonts/fonts.conf").is_file() {
        wiersze.push("  <include ignore_missing=\"yes\">/etc/fonts/fonts.conf</include>".to_owned());
    }
    wiersze.push(format!("  <cachedir>{}</cachedir>", sciezka_fonts(cache)));
    wiersze.push("</fontconfig>".to_owned());
    wiersze.push(String::new());
    wiersze.join("\n")
}

/// fonts.conf Jarva w cache Wideografa (`fontconfig/fonts.conf`, zapis tylko przy innej treści), raz na proces.
pub static _FONTS_CONF: LazyLock<Mutex<Vec<Option<String>>>> = LazyLock::new(|| Mutex::new(Vec::new()));

pub fn plik_fonts_conf() -> Result<Option<String>, Blad> {
    {
        let lista = _FONTS_CONF.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = lista.first() {
            return Ok(w.clone());
        }
    }

    let katalogi = katalogi_krojow();
    let wynik = if katalogi.is_empty() {
        None
    } else {
        let katalog = cache_dir(&["fontconfig"])?;
        let cel = katalog.join("fonts.conf");
        let tresc = fonts_conf(&katalogi, &katalog.join("cache"));
        let zapis = (|| -> Result<(), Blad> {
            let trzeba = if !cel.is_file() {
                true
            } else {
                let obecna = przenosne::czytaj_tekst(&cel, Kodowanie::Utf8, 10)?;
                obecna != tresc
            };
            if trzeba {
                let tmp = cel.with_file_name(format!(".fonts.conf.{}.tmp", std::process::id()));
                fs::write(&tmp, tresc.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
                przenosne::zamien(&tmp, &cel).map_err(|e| Blad::systemu2(e, &tmp, &cel))?;
            }
            Ok(())
        })();
        match zapis {
            Ok(()) => Some(edytor::tekst_sciezki(&cel)),
            Err(e @ Blad::Utf8 { .. }) => return Err(e),
            Err(_) => {
                if cel.is_file() {
                    Some(edytor::tekst_sciezki(&cel))
                } else {
                    None
                }
            }
        }
    };
    let mut lista = _FONTS_CONF.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = lista.first() {
        return Ok(w.clone());
    }
    lista.push(wynik.clone());
    Ok(wynik)
}

pub fn env_krojow(env: Option<&HashMap<String, String>>) -> Result<HashMap<String, String>, Blad> {
    let mut out = match env {
        Some(e) => e.clone(),
        None => env_biezace(),
    };
    if out.get("FONTCONFIG_FILE").is_none_or(|v| v.is_empty())
        && let Some(p) = plik_fonts_conf()?
    {
        out.insert("FONTCONFIG_FILE".to_owned(), p);
    }
    Ok(out)
}

pub const GNIAZDO_MAX: usize = 107;
pub const _GNIAZDO_CHROME: &str = "/com.google.Chrome.XXXXXX/SingletonSocket";
pub static _KATALOG_PRZEGLADARKI: LazyLock<Mutex<Vec<String>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn zmienna_env(env: Option<&HashMap<String, String>>, nazwa: &str) -> Option<String> {
    match env {
        Some(m) => m.get(nazwa).cloned(),
        None => std::env::var_os(nazwa).map(|v| v.to_string_lossy().into_owned()),
    }
}

#[cfg(unix)]
fn zapisywalny(p: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    let Ok(c) = std::ffi::CString::new(p.as_os_str().as_bytes()) else {
        return false;
    };
    // SAFETY: napis C zakończony zerem, access nie modyfikuje pamięci.
    unsafe { libc::access(c.as_ptr(), libc::W_OK) == 0 }
}

#[cfg(not(unix))]
fn zapisywalny(_p: &Path) -> bool {
    false
}

extern "C" fn sprzataj_katalogi_przegladarki() {
    if let Ok(mut lista) = _KATALOG_PRZEGLADARKI.lock() {
        for p in lista.iter() {
            let _ = fs::remove_dir_all(p);
        }
        lista.clear();
    }
}

fn zarejestruj_sprzatanie_przegladarki() {
    static RAZ: Once = Once::new();
    RAZ.call_once(|| {
        // SAFETY: atexit woła naszą funkcję przy normalnym wyjściu procesu; callback nie panikuje.
        unsafe {
            libc::atexit(sprzataj_katalogi_przegladarki);
        }
    });
}

/// Krótki katalog tymczasowy Chrome, jeden na proces, usuwany przy wyjściu; poza POSIX None.
pub fn katalog_przegladarki(env: Option<&HashMap<String, String>>) -> Result<Option<String>, Blad> {
    if !cfg!(unix) {
        return Ok(None);
    }
    {
        let lista = _KATALOG_PRZEGLADARKI.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = lista.first() {
            return Ok(Some(k.clone()));
        }
    }
    let xdg = zmienna_env(env, "XDG_RUNTIME_DIR");
    for baza in [xdg, Some("/tmp".to_owned())] {
        let Some(baza) = baza.filter(|b| !b.is_empty()) else {
            continue;
        };
        let bp = Path::new(&baza);
        if !bp.is_dir() || !zapisywalny(bp) {
            continue;
        }
        let kandydat = bp.join("jarvo-chrome-XXXXXXXX");
        let dlugosc = edytor::tekst_sciezki(&kandydat).chars().count() + _GNIAZDO_CHROME.chars().count();
        if dlugosc > GNIAZDO_MAX {
            continue;
        }
        let kat = mkdtemp("jarvo-chrome-", Some(bp))?;
        zarejestruj_sprzatanie_przegladarki();
        let tekst = edytor::tekst_sciezki(&kat);
        let mut lista = _KATALOG_PRZEGLADARKI.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = lista.first() {
            return Ok(Some(k.clone()));
        }
        lista.push(tekst.clone());
        return Ok(Some(tekst));
    }
    Ok(None)
}

pub fn env_przegladarki(env: Option<&HashMap<String, String>>) -> Result<HashMap<String, String>, Blad> {
    let mut out = match env {
        Some(e) => e.clone(),
        None => env_biezace(),
    };
    if let Some(kat) = katalog_przegladarki(env)? {
        out.insert("TMPDIR".to_owned(), kat);
    }
    Ok(out)
}

pub fn pliki_krojow(gruby: bool) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Some(jarva) = std::env::var_os("JARVO_FONTY_DEJAVU").filter(|v| !v.is_empty()) {
        let baza = system::pathlib(jarva.as_os_str());
        if baza.is_dir() {
            out.push(baza.join(if gruby { "DejaVuSans-Bold.ttf" } else { "DejaVuSans.ttf" }));
        }
    }
    out.extend(_kroje_systemu(gruby));
    out
}

pub fn _kroje_systemu(gruby: bool) -> Vec<PathBuf> {
    if system::SYS_PLATFORM == "darwin" {
        let sup = Path::new("/System/Library/Fonts/Supplemental");
        let mut out = Vec::new();
        if gruby {
            out.push(sup.join("Arial Bold.ttf"));
        }
        out.push(PathBuf::from("/Library/Fonts/Arial Unicode.ttf"));
        out.push(sup.join("Arial Unicode.ttf"));
        out.push(sup.join("Arial.ttf"));
        out
    } else if cfg!(windows) {
        let baza = match std::env::var_os("WINDIR").filter(|v| !v.is_empty()) {
            Some(w) => system::pathlib(w.as_os_str()),
            None => system::pathlib(OsStr::new("C:/Windows")),
        };
        let fonts = baza.join("Fonts");
        let mut out = Vec::new();
        if gruby {
            out.push(fonts.join("segoeuib.ttf"));
            out.push(fonts.join("arialbd.ttf"));
        }
        out.push(fonts.join("segoeui.ttf"));
        out.push(fonts.join("arial.ttf"));
        out
    } else {
        [
            "/usr/share/fonts/truetype/dejavu",
            "/usr/share/fonts/TTF",
            "/usr/share/fonts/dejavu",
        ]
        .iter()
        .map(|d| Path::new(*d).join(if gruby { "DejaVuSans-Bold.ttf" } else { "DejaVuSans.ttf" }))
        .collect()
    }
}

/// Wybór kroju z polskimi znakami. PIL nie ma w Ruście: zwracamy ścieżkę pliku TTF/OTF,
/// a rysowanie w `kadry.rs` robi biblioteka czcionek po stronie prowadzącego.
pub fn czcionka(_rozmiar: i32, gruby: bool) -> Result<PathBuf, Blad> {
    let mut kandydaci = Vec::new();
    if gruby {
        kandydaci.extend(pliki_krojow(true));
    }
    kandydaci.extend(pliki_krojow(false));
    if let Some(p) = kandydaci.into_iter().find(|p| p.exists()) {
        return Ok(p);
    }
    Err(Blad::komunikat(
        Rodzaj::Nieosiagalne,
        "Brak kroju z polskimi znakami (PIL/ImageFont niedostępny w Ruście)",
    ))
}

pub fn drawtext_kroj() -> String {
    if system::SYS_PLATFORM.starts_with("linux") && std::env::var_os("JARVO_FONTY_DEJAVU").is_none_or(|v| v.is_empty())
    {
        return String::new();
    }
    let Some(p) = pliki_krojow(false).into_iter().find(|p| p.exists()) else {
        return String::new();
    };
    match sciezka_filtra(&p) {
        Ok(s) => format!(":fontfile={s}"),
        Err(_) => String::new(),
    }
}

/// `chain` + przeliczenie HDR (gdy jest), przecinkiem; pusty łańcuch zostaje pusty.
pub fn z_sdr(chain: &str, sdr_vf: &str) -> String {
    [chain, sdr_vf]
        .into_iter()
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(",")
}

/// Filtr: stały klatkaż `fps` bez gubienia końca filmu o zmiennym klatkażu (VFR).
pub fn stala_klatka(fps: i64, sek: f64) -> String {
    format!("fps={fps},tpad=stop_mode=clone:stop_duration={:.3}", sek.max(1.0))
}

pub const IMAGE_EXT: [&str; 6] = [".jpg", ".jpeg", ".png", ".webp", ".avif", ".bmp"];
pub const VIDEO_EXT: [&str; 7] = [".mp4", ".mov", ".m4v", ".webm", ".mkv", ".avi", ".gif"];
pub const AUDIO_EXT: [&str; 7] = [".mp3", ".wav", ".m4a", ".aac", ".flac", ".ogg", ".opus"];

pub fn is_image(path: &Path) -> bool {
    let s = edytor::sufiks_sciezki(path).to_lowercase();
    IMAGE_EXT.contains(&s.as_str())
}

// ------------------------------------------------------------------ lektor

/// Słowo lektora z czasem.
#[derive(Debug, Clone, PartialEq)]
pub struct Word {
    pub start: f64,
    pub end: f64,
    pub text: String,
    /// Po tym słowie kończy się grupa napisów (`|` i koniec linii w `film.py narracja`).
    pub podzial: bool,
}

impl Word {
    pub fn new(start: f64, end: f64, text: impl Into<String>) -> Self {
        Word {
            start,
            end,
            text: text.into(),
            podzial: false,
        }
    }
}

/// Wynik lektora dla jednego tekstu.
#[derive(Debug, Clone, PartialEq)]
pub struct Speech {
    pub audio: PathBuf,
    pub duration: f64,
    pub words: Vec<Word>,
}

fn edge_brak() -> Blad {
    blad_wyjscie(
        "Brak lektora Edge TTS w Ruście: edge_tts (Python) nie jest przeniesiony; użyj głosu lokalnego z LOCAL_VOICES (jarvo-tts).",
    )
}

/// Edge TTS nie jest przeniesiony do Rusta; zwraca jasny błąd.
pub fn _import_edge_tts() -> Result<(), Blad> {
    Err(edge_brak())
}

/// Bez znaczenia w Ruście (brak certifi/edge-tts).
pub fn _ssl_bundle() {}

const EDGE_VOICES_BRIDGE: &str = r#"import asyncio, json, os, sys
from pathlib import Path
def _import():
    try:
        import edge_tts
        return edge_tts
    except ImportError:
        pass
    target = os.environ.get("HERMES_LAZY_INSTALL_TARGET")
    if target and Path(target, "edge_tts").is_dir() and target not in sys.path:
        sys.path.insert(0, target)
        try:
            import edge_tts
            return edge_tts
        except ImportError:
            pass
    raise SystemExit("Brak pakietu edge-tts. Użyj raz narzędzia text_to_speech (Hermes go doinstaluje) albo: pip install edge-tts==7.2.7")
def _ssl():
    bundle = os.environ.get("SSL_CERT_FILE") or os.environ.get("REQUESTS_CA_BUNDLE")
    if bundle and Path(bundle).is_file():
        try:
            import certifi
            certifi.where = lambda: bundle
        except ImportError:
            pass
edge_tts = _import()
_ssl()
locale = sys.argv[1]
voices = asyncio.run(edge_tts.list_voices())
print(json.dumps([v for v in voices if v.get("Locale", "").lower().startswith(locale.lower())], ensure_ascii=False))
"#;

/// Lista głosów Edge TTS (filtr po `Locale`) przez cienki most do Pythona z pakietem `edge-tts`; bez pakietu
/// ten sam komunikat co Python.
pub fn list_voices(locale: &str) -> Result<Vec<Value>, crate::bledy::BladSkryptu> {
    let python = crate::narzedzia::sys_executable();
    let wyjscie = Command::new(&python)
        .arg("-c")
        .arg(EDGE_VOICES_BRIDGE)
        .arg(locale)
        .stdin(std::process::Stdio::null())
        .output()
        .map_err(|e| crate::bledy::BladSkryptu::from(Blad::systemu(e, Path::new(&python))))?;
    if !wyjscie.status.success() {
        let stderr = String::from_utf8_lossy(&wyjscie.stderr).into_owned();
        let stderr = stderr.trim_end();
        if stderr.contains("Traceback (most recent call last):")
            && let Some(ostatnia) = stderr
                .lines()
                .rev()
                .find(|l| !l.is_empty() && !l.starts_with([' ', '\t']))
            && let Some((typ, tekst)) = ostatnia.split_once(": ")
        {
            return Err(crate::bledy::traceback(typ, tekst));
        }
        return Err(crate::bledy::BladSkryptu::SystemExit(stderr.to_owned()));
    }
    let tekst = String::from_utf8_lossy(&wyjscie.stdout);
    let wartosc = profiles_eksperyment::parsuj_json(&tekst).map_err(crate::bledy::BladSkryptu::from)?;
    Ok(wartosc.as_array().cloned().unwrap_or_default())
}

/// Synteza Edge TTS; w Ruście zwraca błąd, bo Edge TTS nie jest przeniesiony.
pub fn _synth(
    _text: &str,
    _voice: &str,
    _rate: &str,
    _volume: &str,
    _pitch: &str,
    _out: &Path,
) -> Result<Vec<Word>, Blad> {
    Err(edge_brak())
}

static RE_PROCENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A\s*([+-]?\d+(?:\.\d+)?)\s*%\s*\z").expect("wzorzec procentów"));

/// Tempo Edge („+10%”) → szybkość lokalnego lektora (1.1), w granicach 0.5–2.0.
pub fn _speed(rate: &str) -> f64 {
    let Some(m) = RE_PROCENT.captures(rate) else {
        return 1.0;
    };
    let Some(v) = m.get(1).and_then(|g| fjson::parsuj::<f64>(g.as_str())) else {
        return 1.0;
    };
    (1.0 + v / 100.0).clamp(0.5, 2.0)
}

/// Głośność Edge („-50%”) → mnożnik lokalnego lektora (0.5), nie mniej niż 0.
pub fn _volume(volume: &str) -> f64 {
    let Some(m) = RE_PROCENT.captures(volume) else {
        return 1.0;
    };
    let Some(v) = m.get(1).and_then(|g| fjson::parsuj::<f64>(g.as_str())) else {
        return 1.0;
    };
    (1.0 + v / 100.0).max(0.0)
}

fn _norm(tok: &str) -> String {
    tok.to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || *c == '_')
        .collect()
}

/// `difflib.SequenceMatcher(None, a, b, autojunk=False).get_matching_blocks()`.
fn dopasuj_bloki(a: &[String], b: &[String]) -> Vec<(usize, usize, usize)> {
    let mut b2j: HashMap<String, Vec<usize>> = HashMap::new();
    for (j, el) in b.iter().enumerate() {
        b2j.entry(el.clone()).or_default().push(j);
    }
    let mut queue: Vec<(usize, usize, usize, usize)> = vec![(0, a.len(), 0, b.len())];
    let mut bloki: Vec<(usize, usize, usize)> = Vec::new();
    while let Some((alo, ahi, blo, bhi)) = queue.pop() {
        let (i, j, k) = najdluzszy_wspolny(a, b, &b2j, alo, ahi, blo, bhi);
        if k > 0 {
            bloki.push((i, j, k));
            if alo < i && blo < j {
                queue.push((alo, i, blo, j));
            }
            if i + k < ahi && j + k < bhi {
                queue.push((i + k, ahi, j + k, bhi));
            }
        }
    }
    bloki.sort();
    let mut wynik: Vec<(usize, usize, usize)> = Vec::new();
    let (mut i1, mut j1, mut k1) = (0usize, 0usize, 0usize);
    for (i2, j2, k2) in bloki {
        if i1 + k1 == i2 && j1 + k1 == j2 {
            k1 += k2;
        } else {
            if k1 > 0 {
                wynik.push((i1, j1, k1));
            }
            i1 = i2;
            j1 = j2;
            k1 = k2;
        }
    }
    if k1 > 0 {
        wynik.push((i1, j1, k1));
    }
    wynik.push((a.len(), b.len(), 0));
    wynik
}

fn najdluzszy_wspolny(
    a: &[String],
    b: &[String],
    b2j: &HashMap<String, Vec<usize>>,
    alo: usize,
    ahi: usize,
    blo: usize,
    bhi: usize,
) -> (usize, usize, usize) {
    let mut besti = alo;
    let mut bestj = blo;
    let mut bestsize = 0usize;
    let mut j2len: HashMap<usize, usize> = HashMap::new();
    for (i, element) in a.iter().enumerate().take(ahi).skip(alo) {
        let mut newj2len: HashMap<usize, usize> = HashMap::new();
        if let Some(indeksy) = b2j.get(element) {
            for &j in indeksy {
                if j < blo {
                    continue;
                }
                if j >= bhi {
                    break;
                }
                let poprzedni = if j == 0 {
                    0
                } else {
                    j2len.get(&(j - 1)).copied().unwrap_or(0)
                };
                let k = poprzedni + 1;
                newj2len.insert(j, k);
                if k > bestsize {
                    besti = i + 1 - k;
                    bestj = j + 1 - k;
                    bestsize = k;
                }
            }
        }
        j2len = newj2len;
    }
    while besti > alo && bestj > blo && a[besti - 1] == b[bestj - 1] {
        besti -= 1;
        bestj -= 1;
        bestsize += 1;
    }
    while besti + bestsize < ahi && bestj + bestsize < bhi && a[besti + bestsize] == b[bestj + bestsize] {
        bestsize += 1;
    }
    (besti, bestj, bestsize)
}

/// Słowa tekstu lektora z czasem: dopasowanie do słów Parakeeta, luki proporcjonalnie.
pub fn time_script_words(text: &str, heard: &[Word], sentences: &[(f64, f64, String)]) -> Vec<Word> {
    let toks: Vec<String> = system::py_split(text).map(str::to_owned).collect();
    let mut base = words_from_lines(sentences);
    if base.len() != toks.len() {
        let end = sentences.last().map(|x| x.1).unwrap_or(0.0);
        base = if toks.is_empty() {
            Vec::new()
        } else {
            words_from_lines(&[(0.0, end, text)])
        };
    }
    if heard.is_empty() {
        return base
            .iter()
            .zip(toks.iter())
            .map(|(w, t)| Word {
                start: w.start,
                end: w.end,
                text: t.clone(),
                podzial: false,
            })
            .collect();
    }
    let mut times: Vec<Option<(f64, f64)>> = vec![None; toks.len()];
    let a_seq: Vec<String> = toks.iter().map(|t| _norm(t)).collect();
    let b_seq: Vec<String> = heard.iter().map(|w| _norm(&w.text)).collect();
    for (ai, bi, size) in dopasuj_bloki(&a_seq, &b_seq) {
        for k in 0..size {
            let h = &heard[bi + k];
            if let Some(slot) = times.get_mut(ai + k) {
                *slot = Some((h.start, h.end));
            }
        }
    }
    let mut i = 0usize;
    while i < toks.len() {
        if times[i].is_some() {
            i += 1;
            continue;
        }
        let mut j = i;
        while j < toks.len() && times[j].is_none() {
            j += 1;
        }
        let a = if i > 0 {
            times[i - 1].map(|x| x.1).unwrap_or(0.0)
        } else if !base.is_empty() {
            base[0].start
        } else {
            0.0
        };
        let b = if j < toks.len() {
            times[j].map(|x| x.0).unwrap_or(a)
        } else if !base.is_empty() {
            base.get(j - 1).map(|w| w.end).unwrap_or(a)
        } else {
            a
        };
        if b - a < 0.08 * ((j - i) as f64) {
            for (k, slot) in times.iter_mut().enumerate().take(j).skip(i) {
                *slot = if !base.is_empty() {
                    base.get(k).map(|w| (w.start, w.end)).or(Some((a, a)))
                } else {
                    Some((a, a))
                };
            }
        } else {
            let tekst = toks[i..j].join(" ");
            let run = words_from_lines(&[(a, b, tekst)]);
            for (k, w) in (i..j).zip(run) {
                times[k] = Some((w.start, w.end));
            }
        }
        i = j;
    }
    let mut out = Vec::with_capacity(toks.len());
    for (t, slot) in toks.iter().zip(times.iter()) {
        let (a, b) = slot.unwrap_or((0.0, 0.0));
        out.push(Word {
            start: edytor::zaokraglij(a, 3),
            end: edytor::zaokraglij(b, 3),
            text: t.clone(),
            podzial: false,
        });
    }
    out
}

#[derive(Debug, Clone)]
struct WavParametry {
    kanaly: u16,
    szerokosc: u16,
    czestosc: u32,
}

fn czytaj_wav(p: &Path) -> Result<(WavParametry, Vec<u8>, f64), Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    if dane.len() < 12 || &dane[0..4] != b"RIFF" || &dane[8..12] != b"WAVE" {
        return Err(blad_wartosc("WAV: zły nagłówek"));
    }
    let mut pos = 12usize;
    let mut fmt: Option<(u16, u16, u32, u16)> = None;
    let mut data: Option<&[u8]> = None;
    while pos + 8 <= dane.len() {
        let id = &dane[pos..pos + 4];
        let size = u32::from_le_bytes([dane[pos + 4], dane[pos + 5], dane[pos + 6], dane[pos + 7]]) as usize;
        let start = pos + 8;
        let koniec = start.saturating_add(size).min(dane.len());
        if id == b"fmt " && koniec >= start + 16 {
            let mut format = u16::from_le_bytes([dane[start], dane[start + 1]]);
            let kanaly = u16::from_le_bytes([dane[start + 2], dane[start + 3]]);
            let rate = u32::from_le_bytes([dane[start + 4], dane[start + 5], dane[start + 6], dane[start + 7]]);
            let bits = u16::from_le_bytes([dane[start + 14], dane[start + 15]]);
            if format == 0xFFFE && koniec >= start + 26 {
                format = u16::from_le_bytes([dane[start + 24], dane[start + 25]]);
            }
            let szer = (bits as u32).div_ceil(8) as u16;
            fmt = Some((format, kanaly, rate, szer));
        } else if id == b"data" && data.is_none() {
            data = Some(&dane[start..koniec]);
        }
        pos = start.saturating_add(size + (size & 1));
    }
    let (format, kanaly, czestosc, szerokosc) = fmt.ok_or_else(|| blad_wartosc("WAV: brak nagłówka fmt"))?;
    if format != 1 {
        return Err(blad_wartosc("WAV: nieobsługiwany format (tylko PCM)"));
    }
    if kanaly == 0 || szerokosc == 0 {
        return Err(blad_wartosc("WAV: złe parametry kanałów"));
    }
    if czestosc == 0 {
        return Err(Blad::komunikat(Rodzaj::ZeroDzielenie, "division by zero"));
    }
    let data = data.ok_or_else(|| blad_wartosc("WAV: brak danych"))?;
    let ramka = kanaly as usize * szerokosc as usize;
    let nframes = data.len() / ramka;
    let dlugosc = nframes as f64 / czestosc as f64;
    let parametry = WavParametry {
        kanaly,
        szerokosc,
        czestosc,
    };
    Ok((parametry, data[..nframes * ramka].to_vec(), dlugosc))
}

fn zapisz_wav(p: &Path, params: &WavParametry, dane: &[u8]) -> Result<(), Blad> {
    let blok = params.kanaly as u32 * params.szerokosc as u32;
    let data_len = dane.len() as u32;
    let mut out: Vec<u8> = Vec::with_capacity(44 + dane.len());
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&params.kanaly.to_le_bytes());
    out.extend_from_slice(&params.czestosc.to_le_bytes());
    out.extend_from_slice(&(params.czestosc * blok).to_le_bytes());
    out.extend_from_slice(&(blok as u16).to_le_bytes());
    out.extend_from_slice(&(params.szerokosc * 8).to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    out.extend_from_slice(dane);
    fs::write(p, out).map_err(|e| Blad::systemu(e, p))
}

/// Słowa usłyszane przez Parakeeta w każdym nagraniu (WAV-y sklejone z 0,6 s ciszy).
pub fn _heard_per_item(wavs: &[PathBuf], tmp: &Path) -> Result<Vec<Vec<Word>>, Blad> {
    const GAP: f64 = 0.6;
    let mut spans: Vec<(f64, f64)> = Vec::new();
    let mut frames: Vec<Vec<u8>> = Vec::new();
    let mut params: Option<WavParametry> = None;
    let mut t = 0.0f64;
    for w in wavs {
        let (p, data, dur) = czytaj_wav(w)?;
        if params.is_none() {
            params = Some(p);
        }
        if !frames.is_empty() {
            if let Some(pr) = params.as_ref() {
                let gap_frames = (GAP * pr.czestosc as f64) as usize;
                let zeros = gap_frames * pr.szerokosc as usize * pr.kanaly as usize;
                frames.push(vec![0u8; zeros]);
            }
            t += GAP;
        }
        frames.push(data);
        spans.push((t, t + dur));
        t += dur;
    }
    if frames.is_empty() {
        return Ok(vec![Vec::new(); wavs.len()]);
    }
    let Some(params) = params else {
        return Ok(vec![Vec::new(); wavs.len()]);
    };
    let joined = tmp.join("razem.wav");
    let mut razem: Vec<u8> = Vec::new();
    for f in &frames {
        razem.extend_from_slice(f);
    }
    zapisz_wav(&joined, &params, &razem)?;
    let heard = match transcribe_words(&joined) {
        Ok(h) => h,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Wyjscie,
            ..
        }) => return Ok(vec![Vec::new(); wavs.len()]),
        Err(e) => return Err(e),
    };
    let mut per: Vec<Vec<Word>> = vec![Vec::new(); wavs.len()];
    for h in heard {
        let mid = (h.start + h.end) / 2.0;
        for (k, (a, b)) in spans.iter().enumerate() {
            if *a - GAP / 2.0 <= mid && mid < *b + GAP / 2.0 {
                let start = edytor::zaokraglij(0.0f64.max(h.start - *a), 3);
                let end = edytor::zaokraglij((*b - *a).min(0.0f64.max(h.end - *a)), 3);
                per[k].push(Word {
                    start,
                    end,
                    text: h.text.clone(),
                    podzial: false,
                });
                break;
            }
        }
    }
    Ok(per)
}

fn znajdz_bin(env_nazwa: &str, program: &str) -> Option<String> {
    if let Some(v) = std::env::var_os(env_nazwa).filter(|v| !v.is_empty()) {
        let p = PathBuf::from(v.as_os_str());
        if p.exists() {
            return Some(p.to_string_lossy().into_owned());
        }
    }
    system::ktory(OsStr::new(program), None).map(|x| x.to_string_lossy().into_owned())
}

struct KatalogTymczasowy(PathBuf);

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// Jedno zadanie lektora lokalnego dla `_speak_local`.
#[derive(Debug, Clone)]
pub struct LokalneZadanie {
    pub indeks: usize,
    pub tekst: String,
    pub glos: String,
    pub rate: String,
    pub volume: String,
    pub mp3: PathBuf,
    pub meta: PathBuf,
}

fn word_do_wartosci(w: &Word) -> Value {
    let mut m = Map::new();
    m.insert("start".to_owned(), liczba_f64_value(w.start));
    m.insert("end".to_owned(), liczba_f64_value(w.end));
    m.insert("text".to_owned(), Value::String(w.text.clone()));
    m.insert("podzial".to_owned(), Value::Bool(w.podzial));
    Value::Object(m)
}

fn zapisz_tekst_platformowo(path: &Path, tekst: &str) -> Result<(), Blad> {
    let dane = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(path, dane).map_err(|e| Blad::systemu(e, path))
}

/// Lektor lokalny: jedno wywołanie jarvo-tts na wszystkie teksty, WAV → MP3, czasy z Parakeeta.
pub fn _speak_local(todo: &[LokalneZadanie]) -> Result<Vec<(usize, Speech)>, Blad> {
    let Some(tts) = znajdz_bin("JARVO_TTS_BIN", "jarvo-tts") else {
        return Err(blad_wyjscie(
            "Brak jarvo-tts (<program>/bin-floty): głosy lokalne działają tylko w instalacji Jarva.",
        ));
    };
    let tmp = KatalogTymczasowy(mkdtemp("jarvo-tts-", None)?);
    let tmpd = &tmp.0;
    let mut jobs: Vec<Value> = Vec::with_capacity(todo.len());
    let mut wyjscia: Vec<PathBuf> = Vec::with_capacity(todo.len());
    for (n, it) in todo.iter().enumerate() {
        let wav = tmpd.join(format!("{n}.wav"));
        let mut m = Map::new();
        m.insert("tekst".to_owned(), Value::String(it.tekst.clone()));
        m.insert("wyjscie".to_owned(), Value::String(edytor::tekst_sciezki(&wav)));
        m.insert("szybkosc".to_owned(), liczba_f64_value(_speed(&it.rate)));
        m.insert("glos".to_owned(), Value::String(it.glos.clone()));
        jobs.push(Value::Object(m));
        wyjscia.push(wav);
    }
    let plan = tmpd.join("zadania.json");
    let plan_tekst = fjson::dumps(&Value::Array(jobs), false, false, None);
    zapisz_tekst_platformowo(&plan, &plan_tekst)?;
    let wyjscie = Command::new(&tts)
        .arg("--wsad")
        .arg(&plan)
        .output()
        .map_err(|e| Blad::systemu(e, Path::new(&tts)))?;
    let returncode = proces::kod(wyjscie.status);
    let stdout = proces::tekst(&wyjscie.stdout);
    let stderr = proces::tekst(&wyjscie.stderr);
    if returncode != 0 {
        let tail = ostatnie_linie(&stderr, &stdout, 6);
        return Err(blad_wyjscie(format!(
            "Lektor lokalny (jarvo-tts) nie powiódł się:\n{tail}"
        )));
    }
    let done = json_parse(&stdout)?;
    let done_lista = done
        .as_array()
        .ok_or_else(|| blad_wartosc("jarvo-tts: oczekiwano listy wyników"))?;
    let heard = _heard_per_item(&wyjscia, tmpd)?;
    let mut wyniki: Vec<(usize, Speech)> = Vec::with_capacity(todo.len());
    for (n, it) in todo.iter().enumerate() {
        let Some(r) = done_lista.get(n) else {
            break;
        };
        let zdania_val = r
            .get("zdania")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "zdania"))?;
        let zdania_arr = zdania_val
            .as_array()
            .ok_or_else(|| blad_wartosc("jarvo-tts: zdania to nie lista"))?;
        let mut zdania: Vec<(f64, f64, String)> = Vec::with_capacity(zdania_arr.len());
        for z in zdania_arr {
            let za = z
                .as_array()
                .ok_or_else(|| blad_wartosc("jarvo-tts: zdanie to nie lista"))?;
            if za.len() != 3 {
                return Err(blad_wartosc("jarvo-tts: zdanie bez trzech pól"));
            }
            let a = fjson::float_json(&za[0])?;
            let b = fjson::float_json(&za[1])?;
            let tekst = za[2]
                .as_str()
                .ok_or_else(|| blad_wartosc("jarvo-tts: zdanie bez tekstu"))?
                .to_owned();
            zdania.push((a, b, tekst));
        }
        let h = heard.get(n).cloned().unwrap_or_default();
        let tmp_mp3 = it.mp3.with_extension("part.mp3");
        let vol = _volume(&it.volume);
        let args = vec![
            "ffmpeg".to_owned(),
            "-y".to_owned(),
            "-i".to_owned(),
            edytor::tekst_sciezki(&wyjscia[n]),
            "-af".to_owned(),
            format!("volume={vol:.3}"),
            "-ar".to_owned(),
            "24000".to_owned(),
            "-ac".to_owned(),
            "1".to_owned(),
            "-c:a".to_owned(),
            "libmp3lame".to_owned(),
            "-b:a".to_owned(),
            "128k".to_owned(),
            edytor::tekst_sciezki(&tmp_mp3),
        ];
        run(&args, None, true)?;
        przenosne::zamien(&tmp_mp3, &it.mp3).map_err(|e| Blad::systemu2(e, &tmp_mp3, &it.mp3))?;
        let zdania_bez: Vec<(f64, f64, String)> = zdania.into_iter().map(|(a, b, z)| (a, b, bez_klamer(&z))).collect();
        let words = time_script_words(&bez_klamer(&it.tekst), &h, &zdania_bez);
        let dur = duration(&it.mp3)?;
        let mut meta = Map::new();
        meta.insert("duration".to_owned(), liczba_f64_value(dur));
        meta.insert(
            "words".to_owned(),
            Value::Array(words.iter().map(word_do_wartosci).collect()),
        );
        meta.insert("text".to_owned(), Value::String(it.tekst.clone()));
        meta.insert("voice".to_owned(), Value::String(it.glos.clone()));
        meta.insert(
            "czasy".to_owned(),
            Value::String((if h.is_empty() { "zdania" } else { "parakeet" }).to_owned()),
        );
        let meta_tekst = fjson::dumps(&Value::Object(meta), false, false, None);
        zapisz_tekst_platformowo(&it.meta, &meta_tekst)?;
        wyniki.push((
            it.indeks,
            Speech {
                audio: it.mp3.clone(),
                duration: dur,
                words,
            },
        ));
    }
    Ok(wyniki)
}

fn cache_ok(mp3: &Path, meta: &Path) -> bool {
    mp3.exists() && meta.exists() && fs::metadata(mp3).map(|m| m.len() > 0).unwrap_or(false)
}

fn speech_z_meta(mp3: &Path, meta: &Path) -> Result<Speech, Blad> {
    let tekst = przenosne::czytaj_tekst(meta, Kodowanie::Utf8, 10)?;
    let m = json_parse(&tekst)?;
    let obj = m
        .as_object()
        .ok_or_else(|| blad_zly_typ("meta lektora: oczekiwano obiektu"))?;
    let duration = fjson::float_json(
        obj.get("duration")
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "duration"))?,
    )?;
    let words_val = obj
        .get("words")
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "words"))?;
    let words_arr = words_val
        .as_array()
        .ok_or_else(|| blad_zly_typ("meta lektora: words to nie lista"))?;
    let mut words = Vec::with_capacity(words_arr.len());
    for w in words_arr {
        let wo = w
            .as_object()
            .ok_or_else(|| blad_zly_typ("meta lektora: słowo to nie obiekt"))?;
        let start = fjson::float_json(
            wo.get("start")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "start"))?,
        )?;
        let end = fjson::float_json(
            wo.get("end")
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "end"))?,
        )?;
        let text = wo
            .get("text")
            .and_then(Value::as_str)
            .ok_or_else(|| blad_zly_typ("meta lektora: text to nie napis"))?
            .to_owned();
        let podzial = wo.get("podzial").map(fjson::prawdziwa).unwrap_or(false);
        words.push(Word {
            start,
            end,
            text,
            podzial,
        });
    }
    Ok(Speech {
        audio: mp3.to_path_buf(),
        duration,
        words,
    })
}

fn tekst_parametru(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        inne => fjson::tekst_pythona(inne),
    }
}

struct PozycjaLektora {
    indeks: usize,
    tekst_json: Value,
    tekst: String,
    glos: String,
    rate_json: Value,
    volume_json: Value,
    pitch_json: Value,
    rate_tekst: String,
    volume_tekst: String,
    mp3: PathBuf,
    meta: PathBuf,
}

fn klucz_tts(tekst: &Value, glos: &Value, rate: &Value, volume: &Value, pitch: &Value) -> String {
    digest(&[
        Value::String("tts-v1".to_owned()),
        tekst.clone(),
        glos.clone(),
        rate.clone(),
        volume.clone(),
        pitch.clone(),
    ])
}

struct EdgePozycja {
    indeks: usize,
    tekst: String,
    glos: String,
    rate: String,
    volume: String,
    pitch: String,
    mp3: PathBuf,
    meta: PathBuf,
}

const EDGE_BRIDGE: &str = r#"import asyncio, json, os, sys
from pathlib import Path
def _import():
    try:
        import edge_tts
        return edge_tts
    except ImportError:
        pass
    target = os.environ.get("HERMES_LAZY_INSTALL_TARGET")
    if target and Path(target, "edge_tts").is_dir() and target not in sys.path:
        sys.path.insert(0, target)
        try:
            import edge_tts
            return edge_tts
        except ImportError:
            pass
    raise SystemExit("Brak pakietu edge-tts. Użyj raz narzędzia text_to_speech (Hermes go doinstaluje) albo: pip install edge-tts==7.2.7")
def _ssl():
    bundle = os.environ.get("SSL_CERT_FILE") or os.environ.get("REQUESTS_CA_BUNDLE")
    if bundle and Path(bundle).is_file():
        try:
            import certifi
            certifi.where = lambda: bundle
        except ImportError:
            pass
edge_tts = _import()
_ssl()
plan = json.load(sys.stdin)
async def synth(item):
    comm = edge_tts.Communicate(item["text"], item["voice"], rate=item["rate"], volume=item["volume"], pitch=item["pitch"], boundary="WordBoundary")
    words = []
    with open(item["wyjscie"], "wb") as f:
        async for chunk in comm.stream():
            if chunk["type"] == "audio":
                f.write(chunk["data"])
            elif chunk["type"] == "WordBoundary":
                s = chunk["offset"] / 1e7
                words.append([round(s, 3), round(s + chunk["duration"] / 1e7, 3), chunk["text"]])
    return words
async def main():
    sem = asyncio.Semaphore(4)
    async def worker(item):
        async with sem:
            for attempt in range(3):
                try:
                    return await synth(item)
                except Exception as exc:
                    if attempt == 2:
                        raise SystemExit(f"Lektor (Edge TTS) nie odpowiedział: {exc}")
                    await asyncio.sleep(1.5 * (attempt + 1))
    return await asyncio.gather(*(worker(item) for item in plan))
print(json.dumps(asyncio.run(main()), ensure_ascii=False))
"#;

fn edge_tts_synteza(todo: &[EdgePozycja], out: &mut [Option<Speech>]) -> Result<(), Blad> {
    use std::io::Write as _;
    let python = crate::narzedzia::sys_executable();
    let mut plan = Vec::with_capacity(todo.len());
    for p in todo {
        let mut m = Map::new();
        m.insert("text".to_owned(), Value::String(bez_klamer(&p.tekst)));
        m.insert("voice".to_owned(), Value::String(p.glos.clone()));
        m.insert("rate".to_owned(), Value::String(p.rate.clone()));
        m.insert("volume".to_owned(), Value::String(p.volume.clone()));
        m.insert("pitch".to_owned(), Value::String(p.pitch.clone()));
        let part = p.mp3.with_extension("part");
        m.insert("wyjscie".to_owned(), Value::String(edytor::tekst_sciezki(&part)));
        plan.push(Value::Object(m));
    }
    let wejscie = fjson::dumps(&Value::Array(plan), false, false, None);
    let mut dziecko = Command::new(&python)
        .arg("-c")
        .arg(EDGE_BRIDGE)
        .stdin(std::process::Stdio::piped())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .map_err(|e| Blad::systemu(e, Path::new(&python)))?;
    if let Some(mut stdin) = dziecko.stdin.take() {
        let _ = stdin.write_all(wejscie.as_bytes());
    }
    let wyjscie = dziecko.wait_with_output().map_err(Blad::bez_sciezki)?;
    let kod = proces::kod(wyjscie.status);
    let stdout = proces::tekst(&wyjscie.stdout);
    let stderr = proces::tekst(&wyjscie.stderr);
    if kod != 0 {
        let msg = system::py_strip(&stderr).to_owned();
        let msg = if msg.is_empty() {
            ostatnie_linie(&stderr, &stdout, 6)
        } else {
            msg
        };
        return Err(blad_wyjscie(msg));
    }
    let wyniki = json_parse(&stdout)?;
    let lista = wyniki
        .as_array()
        .ok_or_else(|| blad_wartosc("edge-tts: oczekiwano listy wyników"))?;
    for (p, slowa) in todo.iter().zip(lista.iter()) {
        let part = p.mp3.with_extension("part");
        if part.exists() {
            przenosne::zamien(&part, &p.mp3).map_err(|e| Blad::systemu2(e, &part, &p.mp3))?;
        }
        let dur = duration(&p.mp3)?;
        let mut words: Vec<Word> = Vec::new();
        if let Some(arr) = slowa.as_array() {
            for w in arr {
                let Some(wa) = w.as_array() else { continue };
                if wa.len() < 3 {
                    continue;
                }
                let start = fjson::float_json(&wa[0])?;
                let end = fjson::float_json(&wa[1])?;
                let text = wa[2].as_str().unwrap_or("").to_owned();
                words.push(Word {
                    start,
                    end,
                    text,
                    podzial: false,
                });
            }
        }
        let mut meta = Map::new();
        meta.insert("duration".to_owned(), liczba_f64_value(dur));
        meta.insert(
            "words".to_owned(),
            Value::Array(words.iter().map(word_do_wartosci).collect()),
        );
        meta.insert("text".to_owned(), Value::String(p.tekst.clone()));
        meta.insert("voice".to_owned(), Value::String(p.glos.clone()));
        let meta_tekst = fjson::dumps(&Value::Object(meta), false, false, None);
        zapisz_tekst_platformowo(&p.meta, &meta_tekst)?;
        if let Some(slot) = out.get_mut(p.indeks) {
            *slot = Some(Speech {
                audio: p.mp3.clone(),
                duration: dur,
                words,
            });
        }
    }
    Ok(())
}

/// Lektor dla wielu tekstów naraz z cache w `cache_dir("lektor")`: głosy lokalne przez `jarvo-tts`, głosy Edge
/// przez cienki most do Pythona z pakietem `edge-tts` (albo ten sam komunikat co Python, gdy pakietu nie ma).
pub fn speak_many(items: &[Value], _concurrency: usize) -> Result<Vec<Speech>, Blad> {
    let mut out: Vec<Option<Speech>> = vec![None; items.len()];
    let mut lokalne: Vec<PozycjaLektora> = Vec::new();
    let mut edge_todo: Vec<EdgePozycja> = Vec::new();
    for (i, item) in items.iter().enumerate() {
        let obj = item
            .as_object()
            .ok_or_else(|| blad_zly_typ("element lektora musi być obiektem"))?;
        let tekst_json = obj
            .get("text")
            .cloned()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "text"))?;
        let tekst = match &tekst_json {
            Value::String(s) => s.clone(),
            inne => fjson::tekst_pythona(inne),
        };
        let glos_json = match obj.get("voice") {
            Some(v) if fjson::prawdziwa(v) => v.clone(),
            _ => Value::String(DEFAULT_VOICE.to_owned()),
        };
        let glos = match &glos_json {
            Value::String(s) => s.clone(),
            inne => fjson::tekst_pythona(inne),
        };
        let rate_json = obj
            .get("rate")
            .cloned()
            .unwrap_or_else(|| Value::String("+0%".to_owned()));
        let volume_json = obj
            .get("volume")
            .cloned()
            .unwrap_or_else(|| Value::String("+0%".to_owned()));
        let pitch_json = obj
            .get("pitch")
            .cloned()
            .unwrap_or_else(|| Value::String("+0Hz".to_owned()));
        let rate_tekst = tekst_parametru(&rate_json);
        let volume_tekst = tekst_parametru(&volume_json);
        let pitch_tekst = tekst_parametru(&pitch_json);
        let key = klucz_tts(&tekst_json, &glos_json, &rate_json, &volume_json, &pitch_json);
        let lektor = cache_dir(&["lektor"])?;
        let mp3 = lektor.join(format!("{key}.mp3"));
        let meta = mp3.with_extension("json");
        if cache_ok(&mp3, &meta) {
            out[i] = Some(speech_z_meta(&mp3, &meta)?);
            continue;
        }
        let lokalny = glos_json
            .as_str()
            .is_some_and(|s| LOCAL_VOICES.iter().any(|(k, _)| *k == s));
        if lokalny {
            lokalne.push(PozycjaLektora {
                indeks: i,
                tekst_json,
                tekst,
                glos,
                rate_json,
                volume_json,
                pitch_json,
                rate_tekst,
                volume_tekst,
                mp3,
                meta,
            });
        } else {
            edge_todo.push(EdgePozycja {
                indeks: i,
                tekst: tekst.clone(),
                glos: glos.clone(),
                rate: rate_tekst.clone(),
                volume: volume_tekst.clone(),
                pitch: pitch_tekst.clone(),
                mp3: mp3.clone(),
                meta: meta.clone(),
            });
        }
    }
    if !lokalne.is_empty() {
        let zadania: Vec<LokalneZadanie> = lokalne
            .iter()
            .map(|p| LokalneZadanie {
                indeks: p.indeks,
                tekst: p.tekst.clone(),
                glos: p.glos.clone(),
                rate: p.rate_tekst.clone(),
                volume: p.volume_tekst.clone(),
                mp3: p.mp3.clone(),
                meta: p.meta.clone(),
            })
            .collect();
        match _speak_local(&zadania) {
            Ok(wyniki) => {
                for (idx, sp) in wyniki {
                    if let Some(slot) = out.get_mut(idx) {
                        *slot = Some(sp);
                    }
                }
            }
            Err(e) => {
                let wyjscie = matches!(
                    &e,
                    Blad::Komunikat {
                        rodzaj: Rodzaj::Wyjscie,
                        ..
                    }
                );
                if !wyjscie {
                    return Err(e);
                }
                if lokalne
                    .iter()
                    .any(|p| !EDGE_FALLBACK.iter().any(|(k, _)| *k == p.glos.as_str()))
                {
                    return Err(e);
                }
                let pierwsza = match &e {
                    Blad::Komunikat { tekst, .. } => ftekst::linie(system::py_strip(tekst))
                        .first()
                        .copied()
                        .unwrap_or("")
                        .to_owned(),
                    _ => String::new(),
                };
                let mut zapas_glosy: Vec<String> = lokalne
                    .iter()
                    .filter_map(|p| {
                        EDGE_FALLBACK
                            .iter()
                            .find(|(k, _)| *k == p.glos.as_str())
                            .map(|(_, v)| (*v).to_owned())
                    })
                    .collect();
                zapas_glosy.sort();
                zapas_glosy.dedup();
                eprintln!(
                    "Uwaga: lektor lokalny nie zadziałał ({pierwsza}); zapas: Edge TTS {}.",
                    zapas_glosy.join(", ")
                );
                for p in &lokalne {
                    let zapas_glos = EDGE_FALLBACK
                        .iter()
                        .find(|(k, _)| *k == p.glos.as_str())
                        .map(|(_, v)| (*v).to_owned())
                        .unwrap_or_default();
                    let glos_json = Value::String(zapas_glos.clone());
                    let key = klucz_tts(&p.tekst_json, &glos_json, &p.rate_json, &p.volume_json, &p.pitch_json);
                    let lektor = cache_dir(&["lektor"])?;
                    let mp3 = lektor.join(format!("{key}.mp3"));
                    let meta = mp3.with_extension("json");
                    if cache_ok(&mp3, &meta) {
                        out[p.indeks] = Some(speech_z_meta(&mp3, &meta)?);
                    } else {
                        edge_todo.push(EdgePozycja {
                            indeks: p.indeks,
                            tekst: p.tekst.clone(),
                            glos: zapas_glos,
                            rate: p.rate_tekst.clone(),
                            volume: p.volume_tekst.clone(),
                            pitch: tekst_parametru(&p.pitch_json),
                            mp3: mp3.clone(),
                            meta: meta.clone(),
                        });
                    }
                }
            }
        }
    }
    if !edge_todo.is_empty() {
        edge_tts_synteza(&edge_todo, &mut out)?;
    }
    Ok(out.into_iter().flatten().collect())
}

// ------------------------------------------------------------------ napisy

static RE_KONIEC_ALIGN: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[.!?…]["'”»)\]]*$"#).expect("wzorzec końca zdania"));

/// Słowa z lektora → słowa do napisów w pisowni oryginału (z ? i !, bez przecinków i kropek, bez {klamer}).
pub fn align_display(words: &[Word], text: &str) -> Vec<Word> {
    let toks: Vec<String> = system::py_split(&bez_klamer(text)).map(str::to_owned).collect();
    let mut j = 0usize;
    let mut out = Vec::with_capacity(words.len());
    for w in words {
        let n = _norm(&w.text);
        let mut disp = w.text.clone();
        let koniec = (j + 4).min(toks.len());
        for (k, tok) in toks.iter().enumerate().take(koniec).skip(j) {
            if !n.is_empty() && _norm(tok) == n {
                disp = tok.clone();
                j = k + 1;
                break;
            }
        }
        let zdanie = RE_KONIEC_ALIGN.is_match(&disp)
            && (j >= toks.len() || !toks[j].chars().next().map(|c| c.is_lowercase()).unwrap_or(false));
        let disp: String = disp
            .trim_matches(|c: char| "\"'„”«»()[]".contains(c))
            .trim_end_matches(|c: char| ",.;:…".contains(c))
            .to_owned();
        let tekst = if disp.is_empty() { w.text.clone() } else { disp };
        out.push(Word {
            start: w.start,
            end: w.end,
            text: tekst,
            podzial: w.podzial || zdanie,
        });
    }
    out
}

/// Kolor `#RRGGBB` → ASS `&HAABBGGRR` (alpha na początku).
pub fn hex_to_ass(color: &str, alpha: u32) -> Result<String, Blad> {
    let mut c = color.trim_start_matches('#').to_owned();
    if c.chars().count() == 3 {
        c = c.chars().flat_map(|ch| [ch, ch]).collect();
    }
    let ok = c.len() == 6 && c.bytes().all(|b| b.is_ascii_hexdigit());
    if !ok {
        return Err(blad_wyjscie(format!(
            "Kolor {}: podaj #RRGGBB",
            system::repr_napisu(color)
        )));
    }
    let r = &c[0..2];
    let g = &c[2..4];
    let b = &c[4..6];
    Ok(format!("&H{alpha:02X}{b}{g}{r}").to_uppercase())
}

pub fn ass_time(t: f64) -> String {
    let mut cs = edytor::zaokraglij_do_int(t * 100.0).max(0);
    let h = cs / 360_000;
    cs %= 360_000;
    let m = cs / 6000;
    cs %= 6000;
    let s = cs / 100;
    let cs = cs % 100;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

pub fn ass_escape(text: &str) -> String {
    text.replace('\\', "/")
        .replace('{', "(")
        .replace('}', ")")
        .replace('\n', "\\N")
}

/// Styl napisów (domyślnie karaoke Inter biały z żółtym akcentem).
#[derive(Debug, Clone, PartialEq)]
pub struct SubStyle {
    pub styl: String,
    pub font: String,
    pub kolor: String,
    pub akcent: String,
    pub obrys: String,
    pub pozycja: String,
    pub wielkie: bool,
    pub rozmiar: f64,
}

impl Default for SubStyle {
    fn default() -> Self {
        SubStyle {
            styl: "karaoke".to_owned(),
            font: "Inter".to_owned(),
            kolor: "#FFFFFF".to_owned(),
            akcent: "#FFD400".to_owned(),
            obrys: "#000000".to_owned(),
            pozycja: "dol".to_owned(),
            wielkie: true,
            rozmiar: 1.0,
        }
    }
}

impl SubStyle {
    pub fn from_dict(d: Option<&Value>) -> SubStyle {
        let mut s = SubStyle::default();
        let m = match d {
            Some(Value::Object(m)) => m,
            _ => return s,
        };
        for (k, v) in m {
            match k.as_str() {
                "styl" => s.styl = fjson::tekst_pythona(v),
                "font" => s.font = fjson::tekst_pythona(v),
                "kolor" => s.kolor = fjson::tekst_pythona(v),
                "akcent" => s.akcent = fjson::tekst_pythona(v),
                "obrys" => s.obrys = fjson::tekst_pythona(v),
                "pozycja" => s.pozycja = fjson::tekst_pythona(v),
                "wielkie" => s.wielkie = fjson::prawdziwa(v),
                "rozmiar" => {
                    if let Ok(x) = fjson::float_json(v) {
                        s.rozmiar = x;
                    }
                }
                _ => {}
            }
        }
        s
    }
}

/// Prostokąt kadru `(x0, y0, x1, y1)` jako ułamki kadru.
pub type Prostokat = (f64, f64, f64, f64);

/// Strefy interfejsu w kadrze 9:16: (góra, dół, lewo, prawo) jako ułamki kadru.
pub const STREFY_UI: [(&str, Prostokat); 3] = [
    ("tiktok", (0.068, 0.252, 0.041, 0.13)),
    ("reels", (0.14, 0.35, 0.06, 0.06)),
    ("shorts", (0.094, 0.203, 0.056, 0.111)),
];
/// Nazwy platform skryptów → zestaw stref.
pub const STREFY_PLATFORMY: [(&str, &str); 5] = [
    ("ig-reel", "reels"),
    ("fb-reel", "reels"),
    ("ig-story", "reels"),
    ("yt-short", "shorts"),
    ("yt-shorts", "shorts"),
];

fn strefa_ui(nazwa: &str) -> (f64, f64, f64, f64) {
    STREFY_UI
        .iter()
        .find(|(k, _)| *k == nazwa)
        .map(|(_, z)| *z)
        .unwrap_or(STREFY_UI[0].1)
}

fn strefa_platformy(platforma: Option<&str>) -> String {
    let p = platforma.unwrap_or("");
    STREFY_PLATFORMY
        .iter()
        .find(|(k, _)| *k == p)
        .map(|(_, v)| (*v).to_owned())
        .unwrap_or_else(|| p.to_owned())
}

/// Prostokąty (nazwa, (x0, y0, x1, y1)) zasłaniane przez interfejs platformy; tylko kadr pionowy.
pub fn strefy_ui(w: i64, h: i64, platforma: Option<&str>) -> Vec<(String, Prostokat)> {
    if w as f64 / h as f64 > 0.65 {
        return Vec::new();
    }
    let p = strefa_platformy(platforma);
    let (t, b, l, r) = strefa_ui(p.as_str());
    let wf = w as f64;
    let hf = h as f64;
    let y0 = hf * t;
    let y1 = hf * (1.0 - b);
    vec![
        ("góra (zakładki, nazwa konta)".to_owned(), (0.0, 0.0, wf, y0)),
        ("dół (opis, konto, dźwięk)".to_owned(), (0.0, y1, wf, hf)),
        ("lewy margines".to_owned(), (0.0, y0, wf * l, y1)),
        ("prawy pasek przycisków".to_owned(), (wf * (1.0 - r), y0, wf, y1)),
    ]
}

pub const NAPIS_ODSTEP: f64 = 0.01;
pub const NAPIS_ZAPAS_BOK: f64 = 0.02;

/// Napisy lektora w kadrze pionowym 9:16 nad strefą interfejsu; w innym kadrze pusty obiekt.
pub fn napisy_w_pionie(w: i64, h: i64, platforma: Option<&str>, kroj: f64) -> Value {
    if strefy_ui(w, h, platforma).is_empty() {
        return Value::Object(Map::new());
    }
    let zestaw: Vec<(f64, f64, f64, f64)> = if platforma.is_some_and(|p| !p.is_empty()) {
        vec![strefa_ui(strefa_platformy(platforma).as_str())]
    } else {
        STREFY_UI.iter().map(|(_, z)| *z).collect()
    };
    let max_dol = zestaw.iter().map(|z| z.1).fold(f64::NEG_INFINITY, f64::max);
    let granica = h as f64 * (1.0 - max_dol);
    let dol = (granica - h as f64 * NAPIS_ODSTEP) as i64;
    let pol = 1.28 * kroj * (w.min(h) as f64) / 1080.0;
    let y = (((dol as f64 - pol) / h as f64 * 100.0) as i64) as f64 / 100.0;
    let max_lr = zestaw.iter().map(|z| z.2.max(z.3)).fold(f64::NEG_INFINITY, f64::max);
    let maxw = edytor::zaokraglij(1.0 - 2.0 * (max_lr + NAPIS_ZAPAS_BOK), 2);
    let mut m = Map::new();
    m.insert(
        "granica".to_owned(),
        Value::Number(edytor::zaokraglij_do_int(granica).into()),
    );
    m.insert("dol".to_owned(), Value::Number(dol.into()));
    m.insert("y".to_owned(), liczba_f64_value(y));
    m.insert("maxw".to_owned(), liczba_f64_value(maxw));
    Value::Object(m)
}

#[derive(Debug, Clone, Copy)]
struct Marginesy {
    dol: i64,
    srodek: i64,
    gora: i64,
    l: i64,
    r: i64,
}

fn marginesy(w: i64, h: i64) -> Marginesy {
    if h > w {
        Marginesy {
            dol: even(h as f64 * 0.26),
            srodek: 0,
            gora: even(h as f64 * 0.14),
            l: even(w as f64 * 0.08),
            r: even(w as f64 * 0.16),
        }
    } else {
        Marginesy {
            dol: even(h as f64 * 0.08),
            srodek: 0,
            gora: even(h as f64 * 0.08),
            l: even(w as f64 * 0.06),
            r: even(w as f64 * 0.06),
        }
    }
}

/// Marginesy napisów poza strefami interfejsu platform (9:16: nad opisem TikToka, szerszy margines przycisków).
pub fn safe_margins(w: i64, h: i64) -> Value {
    let m = marginesy(w, h);
    let mut o = Map::new();
    o.insert("dol".to_owned(), Value::Number(m.dol.into()));
    o.insert("srodek".to_owned(), Value::Number(m.srodek.into()));
    o.insert("gora".to_owned(), Value::Number(m.gora.into()));
    o.insert("l".to_owned(), Value::Number(m.l.into()));
    o.insert("r".to_owned(), Value::Number(m.r.into()));
    Value::Object(o)
}

/// Pas napisów lektora: część kadru, którą zakryją napisy.
pub const PAS_NAPISOW: [(&str, Prostokat); 2] = [
    ("pion", (0.075, 1220.0 / 1920.0, 0.875, 1440.0 / 1920.0)),
    ("poziom", (0.055, 830.0 / 1080.0, 0.945, 1005.0 / 1080.0)),
];

/// Prostokąt pasa napisów lektora w px kadru w×h.
pub fn pas_napisow(w: i64, h: i64) -> Prostokat {
    let klucz = if h > w { "pion" } else { "poziom" };
    let (x0, y0, x1, y1) = PAS_NAPISOW
        .iter()
        .find(|(k, _)| *k == klucz)
        .map(|(_, z)| *z)
        .unwrap_or(PAS_NAPISOW[0].1);
    (w as f64 * x0, h as f64 * y0, w as f64 * x1, h as f64 * y1)
}

/// Dolny margines treści (`safe.bottom` gramatyk), przy którym nic nie wchodzi w pas napisów.
pub fn margines_napisow(w: i64, h: i64) -> i64 {
    let y0 = pas_napisow(w, h).1;
    (h as f64 - y0 - 1e-6).ceil() as i64
}

fn dane_f64(v: &Dane) -> f64 {
    match v {
        Dane::Float(f) => *f,
        Dane::Int(i) => *i as f64,
        Dane::Bool(b) if *b => 1.0,
        _ => 0.0,
    }
}

/// Plik ASS: napisy z czasu słów (karaoke = aktywne słowo w kolorze akcentu) + teksty ekranowe scen.
#[allow(clippy::too_many_arguments)]
pub fn build_ass(
    w: i64,
    h: i64,
    words: &[Word],
    style: &SubStyle,
    titles: Option<&[(f64, f64, String)]>,
    dol_px: Option<f64>,
    fps: f64,
    ciecia: &[f64],
) -> Result<String, Blad> {
    let portrait = h > w;
    let size = even(w.min(h) as f64 * (if portrait { 0.074 } else { 0.058 }) * style.rozmiar);
    let outline = edytor::zaokraglij_do_int(size as f64 * 0.075).max(2);
    let mut m = marginesy(w, h);
    if let Some(dol_px) = dol_px {
        m.dol = (h as f64 - dol_px).ceil() as i64 + outline + (outline / 2).max(1);
    }
    let align = match style.pozycja.as_str() {
        "dol" => 2,
        "srodek" => 5,
        "gora" => 8,
        _ => 2,
    };
    let margin_v = match style.pozycja.as_str() {
        "dol" => m.dol,
        "srodek" => m.srodek,
        "gora" => m.gora,
        "l" => m.l,
        "r" => m.r,
        _ => m.dol,
    };
    let prim = hex_to_ass(&style.kolor, 0)?;
    let acc = hex_to_ass(&style.akcent, 0)?;
    let out = hex_to_ass(&style.obrys, 0)?;
    let tsize = even(size as f64 * 1.25);
    let head = vec![
        "[Script Info]".to_owned(),
        "ScriptType: v4.00+".to_owned(),
        format!("PlayResX: {w}"),
        format!("PlayResY: {h}"),
        "WrapStyle: 0".to_owned(),
        "ScaledBorderAndShadow: yes".to_owned(),
        "YCbCr Matrix: TV.709".to_owned(),
        String::new(),
        "[V4+ Styles]".to_owned(),
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding"
            .to_owned(),
        format!(
            "Style: Napisy,{},{size},{prim},{acc},{out},&H64000000,-1,0,0,0,100,100,0,0,1,{outline},{},{align},{},{},{margin_v},1",
            style.font,
            (outline / 2).max(1),
            m.l,
            m.r
        ),
        format!(
            "Style: Tytul,{},{tsize},{prim},{acc},&H00000000,&H78000000,-1,0,0,0,100,100,0,0,3,{},0,8,{},{},{},1",
            style.font,
            even(tsize as f64 * 0.22),
            m.l,
            m.r,
            m.gora
        ),
        String::new(),
        "[Events]".to_owned(),
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text".to_owned(),
    ];
    let mut ev: Vec<String> = Vec::new();
    if let Some(titles) = titles {
        for (a, b, text) in titles {
            let t = ass_escape(&if style.wielkie {
                text.to_uppercase()
            } else {
                text.as_str().to_owned()
            });
            let fade = if *a <= 0.01 {
                "{\\fad(0,120)}"
            } else {
                "{\\fad(120,120)}"
            };
            ev.push(format!(
                "Dialogue: 1,{},{},Tytul,,0,0,0,,{fade}{t}",
                ass_time(*a),
                ass_time(*b)
            ));
        }
    }
    if style.styl != "brak" && !words.is_empty() {
        let karaoke = style.styl == "karaoke";
        let mianownik = size as f64 * (if style.wielkie { 0.62 } else { 0.52 });
        if mianownik == 0.0 {
            return Err(Blad::komunikat(Rodzaj::ZeroDzielenie, "division by zero"));
        }
        let znaki = ((w - m.l - m.r) as f64 / mianownik) as i64;
        let limit = if portrait {
            edytor::NAPIS_ZNAKI_PION
        } else {
            edytor::NAPIS_ZNAKI
        };
        let znaki = 8i64.max(limit.min(znaki));
        let slowa_dane: Vec<Dane> = words
            .iter()
            .map(|x| {
                let tekst = if style.wielkie {
                    x.text.to_uppercase()
                } else {
                    x.text.clone()
                };
                Dane::List(vec![
                    Dane::Float(x.start),
                    Dane::Float(x.end),
                    Dane::Str(tekst),
                    Dane::Bool(x.podzial),
                ])
            })
            .collect();
        let zasady = ZasadyNapisy {
            max_chars: znaki,
            max_lines: if karaoke { 1 } else { 2 },
            fps,
            ciecia: ciecia.to_vec(),
            ..Default::default()
        };
        let linie = edytor::lines_from_words(&slowa_dane, &zasady);
        for ln in &linie {
            let start = ln.get("start").map(dane_f64).unwrap_or(0.0);
            let end = ln.get("end").map(dane_f64).unwrap_or(0.0);
            let tekst_linii = ln.get("text").map(Dane::tekst).unwrap_or_default();
            if !karaoke {
                ev.push(format!(
                    "Dialogue: 0,{},{},Napisy,,0,0,0,,{}",
                    ass_time(start),
                    ass_time(end),
                    ass_escape(&tekst_linii)
                ));
                continue;
            }
            let Some(ws) = ln.get("words").and_then(Dane::as_lista) else {
                continue;
            };
            for wi in 0..ws.len() {
                let off_start = ws[wi].as_lista().and_then(|l| l.first()).map(dane_f64).unwrap_or(0.0);
                let a = end.min(start + (if wi == 0 { 0.0 } else { off_start }));
                let b = if wi + 1 < ws.len() {
                    let next = ws[wi + 1]
                        .as_lista()
                        .and_then(|l| l.first())
                        .map(dane_f64)
                        .unwrap_or(0.0);
                    end.min(start + next)
                } else {
                    end
                };
                if b <= a {
                    continue;
                }
                let mut czesci = Vec::with_capacity(ws.len());
                for (k, x) in ws.iter().enumerate() {
                    let tekst = x.as_lista().and_then(|l| l.get(2)).map(Dane::tekst).unwrap_or_default();
                    if k == wi {
                        czesci.push(format!(
                            "{{\\c{acc}\\fscx108\\fscy108}}{}{{\\c{prim}\\fscx100\\fscy100}}",
                            ass_escape(&tekst)
                        ));
                    } else {
                        czesci.push(ass_escape(&tekst));
                    }
                }
                ev.push(format!(
                    "Dialogue: 0,{},{},Napisy,,0,0,0,,{}",
                    ass_time(a),
                    ass_time(b),
                    czesci.join(" ")
                ));
            }
        }
    }
    let mut wszystko = head;
    wszystko.extend(ev);
    Ok(format!("{}\n", wszystko.join("\n")))
}

/// SRT do wgrania na platformę i do korekty przez człowieka: zasady Netflix z `edytor::lines_from_words`.
pub fn build_srt(words: &[Word], fps: f64, ciecia: &[f64]) -> String {
    let slowa_dane: Vec<Dane> = words
        .iter()
        .map(|w| {
            Dane::List(vec![
                Dane::Float(w.start),
                Dane::Float(w.end),
                Dane::Str(w.text.clone()),
                Dane::Bool(w.podzial),
            ])
        })
        .collect();
    let zasady = ZasadyNapisy {
        fps,
        ciecia: ciecia.to_vec(),
        ..Default::default()
    };
    let linie = edytor::lines_from_words(&slowa_dane, &zasady);
    edytor::to_srt(&linie)
}

fn podziel_na(s: &str, sep: char, ile: usize) -> Result<Vec<&str>, Blad> {
    let czesci: Vec<&str> = s.split(sep).collect();
    if czesci.len() < ile {
        return Err(blad_wartosc(format!(
            "not enough values to unpack (expected {ile}, got {})",
            czesci.len()
        )));
    }
    if czesci.len() > ile {
        return Err(blad_wartosc(format!("too many values to unpack (expected {ile})")));
    }
    Ok(czesci)
}

fn podziel_dwie<'a>(s: &'a str, sep: &str) -> Result<(&'a str, &'a str), Blad> {
    let mut it = s.split(sep);
    let a = it.next().unwrap_or("");
    let Some(b) = it.next() else {
        return Err(blad_wartosc("not enough values to unpack (expected 2, got 1)"));
    };
    if it.next().is_some() {
        return Err(blad_wartosc("too many values to unpack (expected 2)"));
    }
    Ok((a, b))
}

fn czas_srt(s: &str) -> Result<f64, Blad> {
    let s = system::py_strip(s).replace('.', ",");
    let czesci = podziel_na(&s, ':', 3)?;
    let hh = int_tekstu(czesci[0])?;
    let mm = int_tekstu(czesci[1])?;
    let rest = podziel_na(czesci[2], ',', 2)?;
    let ss = int_tekstu(rest[0])?;
    let ms = int_tekstu(rest[1])?;
    let sek = hh as i128 * 3600 + mm as i128 * 60 + ss as i128;
    Ok(sek as f64 + ms as f64 / 1000.0)
}

static RE_BLOK_SRT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").expect("wzorzec bloku SRT"));

/// SRT → `[(start, end, tekst)]`.
pub fn parse_srt(text: &str) -> Result<Vec<(f64, f64, String)>, Blad> {
    let tekst = system::py_strip(text);
    let mut out = Vec::new();
    for blok in RE_BLOK_SRT.split(tekst) {
        let blok = system::py_strip(blok);
        let rows: Vec<&str> = ftekst::linie(blok)
            .into_iter()
            .filter(|r| !system::py_strip(r).is_empty())
            .collect();
        if rows.len() >= 2 && rows[1].contains("-->") {
            let (a, b) = podziel_dwie(rows[1], "-->")?;
            out.push((
                czas_srt(a)?,
                czas_srt(b)?,
                system::py_strip(&rows[2..].join(" ")).to_owned(),
            ));
        } else if !rows.is_empty() && rows[0].contains("-->") {
            let (a, b) = podziel_dwie(rows[0], "-->")?;
            out.push((
                czas_srt(a)?,
                czas_srt(b)?,
                system::py_strip(&rows[1..].join(" ")).to_owned(),
            ));
        }
    }
    Ok(out)
}

/// Linie SRT → słowa z czasem rozłożonym proporcjonalnie do długości.
pub fn words_from_lines<S: AsRef<str>>(lines: &[(f64, f64, S)]) -> Vec<Word> {
    let mut out: Vec<Word> = Vec::new();
    for (a, b, text) in lines {
        let a = *a;
        let b = *b;
        let toks: Vec<&str> = system::py_split(text.as_ref()).collect();
        if toks.is_empty() {
            continue;
        }
        let total: usize = toks.iter().map(|t| t.chars().count() + 1).sum();
        let mut t0 = a;
        for tok in toks {
            let dt = (b - a) * (tok.chars().count() as f64 + 1.0) / total as f64;
            out.push(Word {
                start: edytor::zaokraglij(t0, 3),
                end: edytor::zaokraglij(t0 + dt, 3),
                text: tok.to_owned(),
                podzial: false,
            });
            t0 += dt;
        }
    }
    out
}

/// Słowa z czasem z nagrania: Parakeet przez jarvo-stt (SRT z jednym słowem na linię).
pub fn transcribe_words(media: &Path) -> Result<Vec<Word>, Blad> {
    let Some(stt) = znajdz_bin("JARVO_STT_BIN", "jarvo-stt") else {
        return Err(blad_wyjscie("Brak jarvo-stt (<program>/bin-floty)."));
    };
    let tmp = cache_dir(&["transkrypcje"])?.join(format!(
        "{}.srt",
        digest(&[Value::String("stt-v1".to_owned()), file_key(media)?])
    ));
    if !tmp.exists() {
        let part = tmp.with_extension("part.srt");
        let wyjscie = Command::new(&stt)
            .arg(media)
            .arg("--srt")
            .arg(&part)
            .arg("--max-chars")
            .arg("1")
            .output()
            .map_err(|e| Blad::systemu(e, Path::new(&stt)))?;
        let returncode = proces::kod(wyjscie.status);
        let stdout = proces::tekst(&wyjscie.stdout);
        let stderr = proces::tekst(&wyjscie.stderr);
        if returncode != 0 || !part.exists() {
            let tail = ostatnie_linie(&stderr, &stdout, 6);
            return Err(blad_wyjscie(format!(
                "Transkrypcja (jarvo-stt) nie powiodła się:\n{tail}"
            )));
        }
        przenosne::zamien(&part, &tmp).map_err(|e| Blad::systemu2(e, &part, &tmp))?;
    }
    let tekst = przenosne::czytaj_tekst(&tmp, Kodowanie::Utf8, 10)?;
    let linie = parse_srt(&tekst)?;
    Ok(linie
        .into_iter()
        .map(|(a, b, w)| Word {
            start: a,
            end: b,
            text: w,
            podzial: false,
        })
        .collect())
}

/// Zapis JSON z wcięciem 1 (jak `json.dumps(..., ensure_ascii=False, indent=1, default=str)`).
pub fn write_json(path: &Path, data: &Value) -> Result<(), Blad> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
    }
    let tekst = fjson::dumps(data, false, false, Some(1));
    zapisz_tekst_platformowo(path, &tekst)
}

/// `kontrola.json` obok filmu: wynik jednego narzędzia pod jego kluczem, reszta pliku zostaje.
pub fn dopisz_kontrole(plik: &Path, klucz: &str, wynik: &Value) -> Result<(), Blad> {
    let mut d = if plik.is_file() {
        let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
        json_parse(&tekst)?
    } else {
        Value::Object(Map::new())
    };
    match &mut d {
        Value::Object(m) => {
            m.insert(klucz.to_owned(), wynik.clone());
        }
        inne => {
            return Err(blad_zly_typ(format!(
                "'{}' object does not support item assignment",
                fjson::typ_pythona(&*inne)
            )));
        }
    }
    write_json(plik, &d)
}

/// Plik z sekretem tylko dla właściciela: chmod 600 na POSIX, ACL przez icacls na Windows.
pub fn tylko_dla_wlasciciela(plik: &Path) -> Result<(), Blad> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(plik, fs::Permissions::from_mode(0o600)).map_err(|e| Blad::systemu(e, plik))
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use std::process::Stdio;
        let icacls = system::ktory(OsStr::new("icacls"), None)
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_else(|| {
                let root = std::env::var_os("SystemRoot")
                    .filter(|v| !v.is_empty())
                    .unwrap_or_else(|| OsString::from("C:/Windows"));
                edytor::tekst_sciezki(&PathBuf::from(root).join("System32").join("icacls.exe"))
            });
        let _ = Command::new(&icacls)
            .arg(plik)
            .arg("/inheritance:r")
            .arg("/grant:r")
            .arg(format!("{}:F", _uzytkownik()))
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .creation_flags(0x0800_0000)
            .output();
        Ok(())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = plik;
        Ok(())
    }
}

// ------------------------------------------------------------------ fakty do filmu (brief Sherlocka: fakty.json)

pub const _MNOZNIKI: [(&str, f64); 11] = profiles_fakty::MNOZNIKI;
pub const LICZBY_STRUKTURALNE: [f64; 4] = [0.0, 1.0, 2.0, 3.0];
pub const POLA_BEZ_FAKTOW: [&str; 4] = ["zrodla", "id", "tier", "wiarygodnosc"];

pub fn _mnoznik(slowo: Option<&str>) -> f64 {
    let s = slowo.unwrap_or("").trim_end_matches('.');
    for (klucz, wartosc) in _MNOZNIKI {
        if s == klucz {
            return wartosc;
        }
    }
    if s.starts_with("milion") {
        1e6
    } else if s.starts_with("miliard") {
        1e9
    } else {
        1.0
    }
}

/// Liczby zapisane cyframi: `[(zapis, możliwe wartości)]` (wartości jak zbiór, posortowane i bez powtórek).
pub fn liczby_w_tekscie(tekst: &str) -> Vec<(String, Vec<f64>)> {
    profiles_fakty::liczby(tekst)
}

pub fn _napisy_w(obj: &Value) -> Vec<String> {
    match obj {
        Value::String(s) => vec![s.clone()],
        Value::Object(m) => {
            let mut out = Vec::new();
            for (k, v) in m {
                if !POLA_BEZ_FAKTOW.contains(&k.as_str()) {
                    out.extend(_napisy_w(v));
                }
            }
            out
        }
        Value::Array(a) => {
            let mut out = Vec::new();
            for v in a {
                out.extend(_napisy_w(v));
            }
            out
        }
        Value::Number(_) => vec![fjson::tekst_pythona(obj)],
        _ => Vec::new(),
    }
}

fn unikalne(mut v: Vec<f64>) -> Vec<f64> {
    v.sort_by(|a, b| a.total_cmp(b));
    v.dedup();
    v
}

/// `fakty.json` → (liczby ze źródłem, liczby tylko z listy niepewnych).
pub fn liczby_faktow(fakty: &Value) -> (Vec<f64>, Vec<f64>) {
    fn zbierz(obj: &Value) -> Vec<f64> {
        let mut vs: Vec<f64> = Vec::new();
        for s in _napisy_w(obj) {
            for (_, wartosci) in liczby_w_tekscie(&s) {
                for v in wartosci {
                    if !vs.contains(&v) {
                        vs.push(v);
                    }
                }
            }
        }
        unikalne(vs)
    }
    let bez = match fakty {
        Value::Object(m) => {
            let mut nowa = Map::new();
            for (k, v) in m {
                if k.as_str() != "niepewne" {
                    nowa.insert(k.clone(), v.clone());
                }
            }
            Value::Object(nowa)
        }
        _ => Value::Object(Map::new()),
    };
    let pewne = zbierz(&bez);
    let zrodlo = match fakty.get("niepewne") {
        Some(v) if fjson::prawdziwa(v) => v.clone(),
        _ => Value::Array(Vec::new()),
    };
    let niepewne = unikalne(zbierz(&zrodlo).into_iter().filter(|v| !pewne.contains(v)).collect());
    (pewne, niepewne)
}

/// Liczby z tekstu bez pokrycia w faktach: `[(zapis, 'brak' | 'niepewna')]`; 0–3 pomijamy.
pub fn sprawdz_liczby(tekst: &str, pewne: &[f64], niepewne: &[f64]) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (zapis, vs) in liczby_w_tekscie(tekst) {
        if vs.iter().any(|v| LICZBY_STRUKTURALNE.contains(v)) {
            continue;
        }
        let pokryta = vs
            .iter()
            .any(|v| pewne.iter().any(|p| (*v - *p).abs() <= 1e-9 * 1.0f64.max(p.abs())));
        if pokryta {
            continue;
        }
        let rodzaj = if vs.iter().any(|v| niepewne.contains(v)) {
            "niepewna"
        } else {
            "brak"
        };
        out.push((zapis, rodzaj.to_owned()));
    }
    out
}

/// `fakty.json` obok strony albo pliku narracji, albo katalog wyżej (out/wideo/src/).
pub fn znajdz_fakty<I, P>(katalogi: I) -> Option<PathBuf>
where
    I: IntoIterator<Item = P>,
    P: AsRef<Path>,
{
    for k in katalogi {
        let k = k.as_ref();
        let rodzic = k.parent();
        for d in std::iter::once(Some(k)).chain(std::iter::once(rodzic)).flatten() {
            let kandydat = d.join("fakty.json");
            if kandydat.is_file() {
                return Some(kandydat);
            }
        }
    }
    None
}
