//! Uruchamianie programów zewnętrznych (ffmpeg, ffprobe, jarvo-stt, html_wideo.py) w wątku blokującym:
//! wyjście linia po linii (`-progress`, `klatka`), uchwyt do przerwania z innej trasy, limit czasu i całe drzewo
//! procesów (grupa procesów na POSIX, Job Object z KILL_ON_JOB_CLOSE na Windows).

#![allow(dead_code)]

use std::ffi::{OsStr, OsString};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::fundament::limit_czasu;
use jarvo_rdzen::fundament::proces as fundament_proces;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

// SAFETY: `killpg` jest funkcją libc na każdym systemie POSIX (SIGKILL ma numer 9).
#[cfg(unix)]
unsafe extern "C" {
    fn killpg(pgrp: std::os::raw::c_int, sig: std::os::raw::c_int) -> std::os::raw::c_int;
}

#[cfg(windows)]
type Zadanie = Option<std::os::windows::io::OwnedHandle>;
#[cfg(not(windows))]
type Zadanie = ();

/// Błąd uruchomienia jak w `przenosne.uruchom`: limit czasu ma pusty komunikat (`asyncio.TimeoutError`), a `_proc`
/// zamienia go na `"Przekroczony czas"` (patrz `uruchom_capture`).
#[derive(Debug)]
pub enum BladProcesu {
    Timeout,
    Komunikat(String),
}

impl std::fmt::Display for BladProcesu {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            BladProcesu::Timeout => Ok(()),
            BladProcesu::Komunikat(s) => f.write_str(s),
        }
    }
}


struct Stan {
    dziecko: Option<Child>,
    pid: u32,
    zadanie: Zadanie,
    zakonczone: bool,
}

impl Stan {
    /// Koniec programu i jego drzewa bez czekania: grupa procesów (POSIX) albo Job Object (Windows), potem sam
    /// program. Zakończony program nie jest zabijany ponownie.
    fn zatrzymaj(&mut self) {
        if self.zakonczone && self.dziecko.is_none() {
            return;
        }
        #[cfg(unix)]
        if self.dziecko.is_some() {
            // SAFETY: proces uruchomiony w `uruchom_z_env` jest liderem własnej grupy procesów, SIGKILL = 9.
            unsafe {
                killpg(self.pid as std::os::raw::c_int, 9);
            }
        }
        #[cfg(windows)]
        if let Some(zadanie) = self.zadanie.take() {
            use std::os::windows::io::AsRawHandle;
            // SAFETY: uchwyt zadania jest otwarty i należy do tego procesu.
            unsafe {
                windows_sys::Win32::System::JobObjects::TerminateJobObject(zadanie.as_raw_handle(), 1);
            }
        }
        if let Some(dziecko) = self.dziecko.as_mut() {
            if !matches!(dziecko.try_wait(), Ok(Some(_))) {
                let _ = dziecko.kill();
            }
        }
        self.zakonczone = true;
    }
}

/// Uchwyt procesu, który trasy trzymają w zadaniu (anulowanie z `/edit/job/{jid}/cancel`).
pub struct Proces {
    stan: Arc<Mutex<Stan>>,
}

impl std::fmt::Debug for Proces {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("Proces")
    }
}

impl Proces {
    /// `zabij_drzewo`: zakończony pomija, żywy dostaje koniec całego drzewa.
    pub fn zabij(&self) {
        let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        g.zatrzymaj();
    }
}

impl Drop for Proces {
    fn drop(&mut self) {
        let mut g = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        g.zatrzymaj();
    }
}

#[cfg(windows)]
fn uruchom_w_zadaniu(proces: &Child) -> std::io::Result<std::os::windows::io::OwnedHandle> {
    use std::mem;
    use std::os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle};
    use std::ptr;
    use windows_sys::Win32::Foundation::INVALID_HANDLE_VALUE;
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{
        CreateToolhelp32Snapshot, TH32CS_SNAPTHREAD, THREADENTRY32, Thread32First, Thread32Next,
    };
    use windows_sys::Win32::System::JobObjects::{
        AssignProcessToJobObject, CreateJobObjectW, JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE,
        JOBOBJECT_EXTENDED_LIMIT_INFORMATION, JobObjectExtendedLimitInformation, SetInformationJobObject,
    };
    use windows_sys::Win32::System::Threading::{OpenThread, ResumeThread, THREAD_SUSPEND_RESUME};

    // SAFETY: uchwyty są sprawdzane przed przejęciem własności, a wpis ma rozmiar struktury Win32.
    unsafe {
        let job = CreateJobObjectW(ptr::null(), ptr::null());
        if job.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let job = OwnedHandle::from_raw_handle(job);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = mem::zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            job.as_raw_handle(),
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            mem::size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
        {
            return Err(std::io::Error::last_os_error());
        }
        if AssignProcessToJobObject(job.as_raw_handle(), proces.as_raw_handle()) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        let lista = CreateToolhelp32Snapshot(TH32CS_SNAPTHREAD, 0);
        if lista == INVALID_HANDLE_VALUE {
            return Err(std::io::Error::last_os_error());
        }
        let lista = OwnedHandle::from_raw_handle(lista);
        let mut wpis = THREADENTRY32::default();
        wpis.dwSize = mem::size_of::<THREADENTRY32>() as u32;
        if Thread32First(lista.as_raw_handle(), &mut wpis) == 0 {
            return Err(std::io::Error::last_os_error());
        }
        while wpis.th32OwnerProcessID != proces.id() {
            wpis.dwSize = mem::size_of::<THREADENTRY32>() as u32;
            if Thread32Next(lista.as_raw_handle(), &mut wpis) == 0 {
                return Err(std::io::Error::last_os_error());
            }
        }
        let watek = OpenThread(THREAD_SUSPEND_RESUME, 0, wpis.th32ThreadID);
        if watek.is_null() {
            return Err(std::io::Error::last_os_error());
        }
        let watek = OwnedHandle::from_raw_handle(watek);
        if ResumeThread(watek.as_raw_handle()) == u32::MAX {
            return Err(std::io::Error::last_os_error());
        }
        Ok(job)
    }
}

/// `przenosne.uruchom`: program w wątku blokującym → (kod, stdout, stderr). Z `na_linie` stdout czytany
/// linia po linii (w wyniku pusty), `przy_starcie` dostaje uchwyt zaraz po starcie. Limit czasu kończy całe
/// drzewo i zwraca `BladProcesu::Timeout` (puste `str()` jak `asyncio.TimeoutError`).
pub fn uruchom(
    argv: &[String],
    timeout: Option<f64>,
    na_linie: Option<Box<dyn Fn(Vec<u8>) + Send + 'static>>,
    przy_starcie: Option<Box<dyn Fn(Arc<Proces>) + Send + 'static>>,
) -> Result<(i32, Vec<u8>, Vec<u8>), BladProcesu> {
    uruchom_z_env(argv, timeout, na_linie, przy_starcie, &[])
}

fn blad_startu(argv: &[String], e: &std::io::Error) -> String {
    let Some(kod) = e.raw_os_error() else {
        return e.to_string();
    };
    let opis = system::opis_bledu(kod);
    let program = system::repr_napisu(&argv[0]);
    #[cfg(windows)]
    {
        format!("[WinError {kod}] {opis}: {program}")
    }
    #[cfg(not(windows))]
    {
        format!("[Errno {kod}] {opis}: {program}")
    }
}

/// Jak `uruchom`, z dodatkowymi zmiennymi środowiska programu (`env` nadpisuje dziedziczone).
pub fn uruchom_z_env(
    argv: &[String],
    timeout: Option<f64>,
    na_linie: Option<Box<dyn Fn(Vec<u8>) + Send + 'static>>,
    przy_starcie: Option<Box<dyn Fn(Arc<Proces>) + Send + 'static>>,
    env: &[(String, String)],
) -> Result<(i32, Vec<u8>, Vec<u8>), BladProcesu> {
    if argv.is_empty() {
        return Err(BladProcesu::Komunikat("pusta lista argumentów".to_owned()));
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    for (k, v) in env {
        cmd.env(k, v);
    }
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        use windows_sys::Win32::System::Threading::{CREATE_NO_WINDOW, CREATE_SUSPENDED};
        cmd.creation_flags(CREATE_NO_WINDOW | CREATE_SUSPENDED);
    }
    let mut dziecko = cmd
        .spawn()
        .map_err(|e| BladProcesu::Komunikat(blad_startu(argv, &e)))?;
    #[cfg(windows)]
    let zadanie_uchwyt = match uruchom_w_zadaniu(&dziecko) {
        Ok(z) => z,
        Err(e) => {
            let _ = dziecko.kill();
            let _ = dziecko.wait();
            return Err(BladProcesu::Komunikat(e.to_string()));
        }
    };
    let pid = dziecko.id();
    let stdout = dziecko.stdout.take();
    let stderr = dziecko.stderr.take();
    #[cfg(windows)]
    let zadanie: Zadanie = Some(zadanie_uchwyt);
    #[cfg(not(windows))]
    let zadanie: Zadanie = ();
    let stan = Arc::new(Mutex::new(Stan {
        dziecko: Some(dziecko),
        pid,
        zadanie,
        zakonczone: false,
    }));
    let proces = Arc::new(Proces { stan: stan.clone() });
    if let Some(f) = przy_starcie {
        f(proces.clone());
    }
    let out_watek = thread::spawn(move || -> Vec<u8> {
        let Some(mut out) = stdout else {
            return Vec::new();
        };
        if let Some(f) = na_linie {
            let mut reader = BufReader::new(&mut out);
            loop {
                let mut linia = Vec::new();
                match reader.read_until(b'\n', &mut linia) {
                    Ok(0) => break,
                    Ok(_) => f(linia),
                    Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                    Err(_) => break,
                }
            }
            Vec::new()
        } else {
            let mut dane = Vec::new();
            let _ = out.read_to_end(&mut dane);
            dane
        }
    });
    let err_watek = thread::spawn(move || -> Vec<u8> {
        let Some(mut err) = stderr else {
            return Vec::new();
        };
        let mut dane = Vec::new();
        let _ = err.read_to_end(&mut dane);
        dane
    });
    let limit = timeout.map(limit_czasu);
    let start = Instant::now();
    let status = loop {
        let wynik = {
            let mut g = stan.lock().unwrap_or_else(|e| e.into_inner());
            match g.dziecko.as_mut() {
                Some(dziecko) => match dziecko.try_wait() {
                    Ok(Some(st)) => Some(Ok(st)),
                    Ok(None) => None,
                    Err(e) => Some(Err(e)),
                },
                None => Some(Err(std::io::Error::other("brak procesu"))),
            }
        };
        match wynik {
            Some(Ok(st)) => break st,
            Some(Err(e)) => {
                let mut g = stan.lock().unwrap_or_else(|e| e.into_inner());
                g.zatrzymaj();
                if let Some(dziecko) = g.dziecko.as_mut() {
                    let _ = dziecko.wait();
                }
                g.dziecko = None;
                return Err(BladProcesu::Komunikat(e.to_string()));
            }
            None => {}
        }
        if let Some(limit) = limit
            && start.elapsed() >= limit
        {
            let mut g = stan.lock().unwrap_or_else(|e| e.into_inner());
            g.zatrzymaj();
            if let Some(dziecko) = g.dziecko.as_mut() {
                let _ = dziecko.wait();
            }
            g.dziecko = None;
            return Err(BladProcesu::Timeout);
        }
        thread::sleep(Duration::from_millis(5));
    };
    {
        let mut g = stan.lock().unwrap_or_else(|e| e.into_inner());
        g.zatrzymaj();
        g.dziecko = None;
    }
    let out = out_watek.join().unwrap_or_default();
    let err = err_watek.join().unwrap_or_default();
    Ok((fundament_proces::kod(status), out, err))
}

/// `_proc` z `plugin_api.py`: limit czasu kończy drzewo i daje `"Przekroczony czas"` (`RuntimeError`).
pub fn uruchom_capture(
    argv: &[String],
    timeout: Option<f64>,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    uruchom(argv, timeout, None, None).map_err(|e| match e {
        BladProcesu::Timeout => "Przekroczony czas".to_owned(),
        BladProcesu::Komunikat(s) => s,
    })
}

pub fn zabij_drzewo(p: &Arc<Proces>) {
    p.zabij();
}

// ------------------------------------------------------------------ narzędzia i skrypty profilu

pub fn var_os_niepuste(nazwa: &str) -> Option<OsString> {
    std::env::var_os(nazwa).filter(|v| !v.is_empty())
}

/// `shutil.which` z `przenosne.program` (także `NoDefaultCurrentDirectoryInExePath` i PATHEXT na Windows).
pub fn program(nazwa: &str) -> Option<String> {
    przenosne::program(OsStr::new(nazwa), None).map(|p| p.to_string_lossy().into_owned())
}

/// `edytor.stt_bin`: `JARVO_STT_BIN`, gdy wskazuje istniejący plik, inaczej `jarvo-stt` z PATH.
pub fn stt_bin() -> Option<String> {
    if let Some(env) = var_os_niepuste("JARVO_STT_BIN") {
        return if Path::new(env.as_os_str()).exists() {
            Some(env.to_string_lossy().into_owned())
        } else {
            None
        };
    }
    program("jarvo-stt")
}

/// `sys.executable` panelu w Ruście: `JARVO_HERMES_PYTHON`, inaczej Python z PATH jako ścieżka bezwzględna.
pub fn python_hermesa() -> OsString {
    if let Some(v) = var_os_niepuste("JARVO_HERMES_PYTHON") {
        return v;
    }
    for nazwa in ["python3", "python"] {
        if let Some(p) = przenosne::program(OsStr::new(nazwa), None) {
            if let Ok(pelna) = system::abspath(p.as_os_str()) {
                return pelna.into_os_string();
            }
            return p;
        }
    }
    OsString::from("python3")
}

/// `os.environ.get("JARVO_TOOLS_PYTHON") or sys.executable`.
pub fn python_narzedzi() -> OsString {
    var_os_niepuste("JARVO_TOOLS_PYTHON").unwrap_or_else(python_hermesa)
}

/// Katalog wtyczki w instalacji: `<home>/plugins/jarvo-hq/dashboard` (po rozwiązaniu dowiązań).
pub fn katalog_wtyczki(home: &Path) -> PathBuf {
    let p = home.join("plugins").join("jarvo-hq").join("dashboard");
    system::realpath(p.as_os_str())
        .map(|r| system::pathlib(r.as_os_str()))
        .unwrap_or_else(|_| system::pathlib(p.as_os_str()))
}

/// `_wideo_skrypt(name)`: skrypt Wideografa z zainstalowanego profilu albo z repo (z fallbackiem JARVO_REPO).
pub fn wideo_skrypt(home: &Path, plugin_dir: &Path, nazwa: &str) -> Option<PathBuf> {
    let mut kandydaci: Vec<PathBuf> = vec![home
        .join("profiles")
        .join("jarvo-wideo")
        .join("scripts")
        .join(nazwa)];
    if let Some(p1) = plugin_dir.parent()
        && let Some(p2) = p1.parent()
    {
        kandydaci.push(
            p2.join("profiles")
                .join("jarvo-wideo")
                .join("scripts")
                .join(nazwa),
        );
    }
    if let Some(v) = var_os_niepuste("JARVO_REPO") {
        kandydaci.push(
            system::pathlib(v.as_os_str())
                .join("profiles")
                .join("jarvo-wideo")
                .join("scripts")
                .join(nazwa),
        );
    }
    kandydaci.push(
        Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("profiles")
            .join("jarvo-wideo")
            .join("scripts")
            .join(nazwa),
    );
    for p in kandydaci {
        if p.is_file() {
            return Some(system::pathlib(p.as_os_str()));
        }
    }
    None
}
