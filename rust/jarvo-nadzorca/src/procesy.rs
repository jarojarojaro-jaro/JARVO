//! Prawdziwe procesy usług nadzorcy: uruchamianie z logiem, ankieta kodu wyjścia i zabicie procesu.

use std::any::Any;
use std::io::{self, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::sync::atomic::AtomicBool;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::proces;
use jarvo_logika_instalacji::nadzorca::{BladProcesu, Proces, Procesy};

#[derive(Debug)]
pub(crate) struct ProcesNadzorcy {
    dziecko: Mutex<Child>,
    pid: i64,
    kod: Mutex<Option<i32>>,
}

impl ProcesNadzorcy {
    fn nowy(dziecko: Child) -> Self {
        let pid = i64::from(dziecko.id());
        ProcesNadzorcy {
            dziecko: Mutex::new(dziecko),
            pid,
            kod: Mutex::new(None),
        }
    }
}

impl Proces for ProcesNadzorcy {
    fn pid(&self) -> i64 {
        self.pid
    }

    fn poll(&self) -> Option<i32> {
        if let Some(kod) = *self.kod.lock().unwrap_or_else(|e| e.into_inner()) {
            return Some(kod);
        }
        let mut dziecko = self.dziecko.lock().unwrap_or_else(|e| e.into_inner());
        match dziecko.try_wait() {
            Ok(Some(status)) => {
                let kod = proces::kod(status);
                *self.kod.lock().unwrap_or_else(|e| e.into_inner()) = Some(kod);
                Some(kod)
            }
            _ => None,
        }
    }

    fn kill(&self) -> Result<(), Blad> {
        if self.poll().is_some() {
            return Ok(());
        }
        let mut dziecko = self.dziecko.lock().unwrap_or_else(|e| e.into_inner());
        match dziecko.kill() {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::InvalidInput => Ok(()),
            Err(e) => Err(Blad::bez_sciezki(e)),
        }
    }

    fn jako_any(&self) -> &dyn Any {
        self
    }
}

#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct ProcesyNadzorcy;

fn klasyfikuj(e: io::Error) -> BladProcesu {
    if e.kind() == io::ErrorKind::PermissionDenied {
        return BladProcesu::BrakDostepu;
    }
    if e.raw_os_error().is_some() {
        return BladProcesu::Ose(e.to_string());
    }
    if e.kind() == io::ErrorKind::InvalidInput {
        return BladProcesu::Wartosc(e.to_string());
    }
    BladProcesu::Inny(e.to_string())
}

impl Procesy for ProcesyNadzorcy {
    fn uruchom(
        &self,
        argv: &[String],
        cwd: Option<&Path>,
        env: &[(String, String)],
        plik: Box<dyn Any + Send>,
        naglowek: &str,
        breakaway: &AtomicBool,
        log: &dyn Fn(&str),
    ) -> Result<Box<dyn Proces>, BladProcesu> {
        let mut plik = match plik.downcast::<std::fs::File>() {
            Ok(p) => *p,
            Err(_) => return Err(BladProcesu::Inny("brak pliku logu".to_owned())),
        };
        if let Err(e) = plik.write_all(naglowek.as_bytes()) {
            return Err(klasyfikuj(e));
        }
        let plik_bledow = match plik.try_clone() {
            Ok(p) => p,
            Err(e) => return Err(klasyfikuj(e)),
        };
        let Some(program) = argv.first() else {
            return Err(BladProcesu::Wartosc("brak programu".to_owned()));
        };
        let mut cmd = Command::new(program);
        cmd.args(&argv[1..]);
        if let Some(katalog) = cwd {
            cmd.current_dir(katalog);
        }
        cmd.env_clear();
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::from(plik));
        cmd.stderr(Stdio::from(plik_bledow));
        let _ = (breakaway, log);

        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: setsid działa w procesie potomnym przed exec i nie dotyka pamięci procesu nadrzędnego.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
            let dziecko = cmd.spawn().map_err(klasyfikuj)?;
            Ok(Box::new(ProcesNadzorcy::nowy(dziecko)) as Box<dyn Proces>)
        }
        #[cfg(windows)]
        {
            use jarvo_logika_instalacji::nadzorca::{
                CREATE_BREAKAWAY_FROM_JOB, CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW,
            };
            use std::os::windows::process::CommandExt;
            use std::sync::atomic::Ordering;
            let flagi = CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP;
            let wynik = if breakaway.load(Ordering::Acquire) {
                cmd.creation_flags(flagi | CREATE_BREAKAWAY_FROM_JOB);
                match cmd.spawn() {
                    Ok(dziecko) => Ok(dziecko),
                    Err(e) if e.kind() == io::ErrorKind::PermissionDenied => {
                        cmd.creation_flags(flagi);
                        match cmd.spawn() {
                            Ok(dziecko) => {
                                breakaway.store(false, Ordering::Release);
                                log(
                                    "nadzorca: job rodzica nie pozwala na CREATE_BREAKAWAY_FROM_JOB, startuję bez tej flagi",
                                );
                                Ok(dziecko)
                            }
                            Err(e) => Err(e),
                        }
                    }
                    Err(e) => Err(e),
                }
            } else {
                cmd.creation_flags(flagi);
                cmd.spawn()
            };
            let dziecko = wynik.map_err(klasyfikuj)?;
            Ok(Box::new(ProcesNadzorcy::nowy(dziecko)) as Box<dyn Proces>)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (breakaway, log);
            let dziecko = cmd.spawn().map_err(klasyfikuj)?;
            Ok(Box::new(ProcesNadzorcy::nowy(dziecko)) as Box<dyn Proces>)
        }
    }

    fn uruchom_kompilacje(
        &self,
        argv: &[String],
        env: &[(String, String)],
        cwd: Option<&Path>,
    ) -> Result<Box<dyn Proces>, BladProcesu> {
        let Some(program) = argv.first() else {
            return Err(BladProcesu::Wartosc("brak programu".to_owned()));
        };
        let mut cmd = Command::new(program);
        cmd.args(&argv[1..]);
        if let Some(katalog) = cwd {
            cmd.current_dir(katalog);
        }
        cmd.env_clear();
        cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::null());
        cmd.stderr(Stdio::null());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(jarvo_logika_instalacji::nadzorca::CREATE_NO_WINDOW);
        }
        let dziecko = cmd.spawn().map_err(klasyfikuj)?;
        Ok(Box::new(ProcesNadzorcy::nowy(dziecko)) as Box<dyn Proces>)
    }
}
