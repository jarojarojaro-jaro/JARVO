//! Uruchamianie programów zewnętrznych (ffmpeg, ffprobe, jarvo-stt, projekt.py) w wątku blokującym:
//! wyjście linia po linii (`-progress`, `klatka`), uchwyt do przerwania z innej trasy, limit czasu.

#![allow(dead_code)]

use std::io::{BufRead, BufReader, Read};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

/// Uchwyt procesu, który trasy trzymają w zadaniu (anulowanie z `/edit/job/{jid}/cancel`).
pub struct Proces {
    child: Arc<Mutex<Option<Child>>>,
}

impl Proces {
    /// `zabij_drzewo`: zakończony pomija, żywy dostaje kill (SIGKILL na POSIX, TerminateProcess na Windows).
    pub fn zabij(&self) {
        let mut g = self.child.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(c) = g.as_mut() {
            match c.try_wait() {
                Ok(Some(_)) => {}
                _ => {
                    let _ = c.kill();
                }
            }
        }
    }
}

fn kod_status(status: ExitStatus) -> i32 {
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.code().unwrap_or_else(|| -status.signal().unwrap_or(1))
    }
    #[cfg(windows)]
    {
        status.code().unwrap_or(-1)
    }
}

/// `przenosne.uruchom`: program w wątku blokującym → (kod, stdout, stderr). Z `na_linie` stdout czytany
/// linia po linii (w wyniku pusty), `przy_starcie` dostaje uchwyt zaraz po starcie. Limit czasu kończy proces
/// i zwraca `Err("Przekroczony czas")` (jak `RuntimeError` z `_uruchom`).
pub fn uruchom(
    argv: &[String],
    timeout: Option<f64>,
    na_linie: Option<Box<dyn Fn(Vec<u8>) + Send + 'static>>,
    przy_starcie: Option<Box<dyn Fn(Arc<Proces>) + Send + 'static>>,
) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    if argv.is_empty() {
        return Err("pusta lista argumentów".to_owned());
    }
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdout(Stdio::piped()).stderr(Stdio::piped());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    let mut dziecko = cmd.spawn().map_err(|e| e.to_string())?;
    let stdout = dziecko.stdout.take();
    let stderr = dziecko.stderr.take();
    let uchwyt = Arc::new(Mutex::new(Some(dziecko)));
    let proces = Arc::new(Proces {
        child: uchwyt.clone(),
    });
    if let Some(f) = przy_starcie {
        f(proces);
    }
    let stdout_watek = thread::spawn(move || -> Vec<u8> {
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
    let stderr_watek = thread::spawn(move || -> Vec<u8> {
        let Some(mut err) = stderr else {
            return Vec::new();
        };
        let mut dane = Vec::new();
        let _ = err.read_to_end(&mut dane);
        dane
    });
    let start = Instant::now();
    let status = loop {
        let wynik = {
            let mut g = uchwyt.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_mut() {
                Some(c) => Some(c.try_wait()),
                None => None,
            }
        };
        match wynik {
            Some(Ok(Some(st))) => {
                *uchwyt.lock().unwrap_or_else(|e| e.into_inner()) = None;
                break Some(st);
            }
            Some(Ok(None)) => {}
            Some(Err(_)) => {
                *uchwyt.lock().unwrap_or_else(|e| e.into_inner()) = None;
                break None;
            }
            None => break None,
        }
        if let Some(limit) = timeout
            && start.elapsed().as_secs_f64() >= limit
        {
            let mut g = uchwyt.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(c) = g.as_mut() {
                let _ = c.kill();
                let _ = c.wait();
            }
            *g = None;
            return Err("Przekroczony czas".to_owned());
        }
        thread::sleep(Duration::from_millis(5));
    };
    let out = stdout_watek.join().unwrap_or_default();
    let err = stderr_watek.join().unwrap_or_default();
    match status {
        Some(st) => Ok((kod_status(st), out, err)),
        None => Err("proces zakończył się bez kodu".to_owned()),
    }
}

pub fn uruchom_capture(argv: &[String], timeout: Option<f64>) -> Result<(i32, Vec<u8>, Vec<u8>), String> {
    uruchom(argv, timeout, None, None)
}

/// Windows: Job Object z KILL_ON_JOB_CLOSE. W tym module proces jest zabijany `Child::kill`; pełne drzewo
/// wymaga wspólnego pomocnika w rdzeniu (patrz raport).
pub fn przypnij_drzewo(_p: &Arc<Proces>) -> bool {
    false
}

pub fn zabij_drzewo(p: &Arc<Proces>) {
    p.zabij();
}
