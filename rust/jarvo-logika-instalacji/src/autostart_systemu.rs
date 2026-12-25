//! `autostart` na tym komputerze: system, użytkownik i rejestr HKCU brane z systemu. Wspólne dla instalatora,
//! aktualizacji, odinstalowania i poleceń `jarvo`, które różnią się tylko wykonaniem procesu i logiem.

use std::collections::HashMap;
use std::ffi::OsString;
use std::io;

use serde_json::Value;

use crate::autostart::{self, Log, PRZERWA_LAUNCHCTL, Wykonaj};
use crate::zmiany_hosta::{Rejestr, RejestrSystemu};
use jarvo_fundament::blad::Blad;
use jarvo_fundament::sciezki::Uklad;

struct Komputer {
    system: String,
    kto_windows: String,
    uid: i64,
    env: HashMap<String, OsString>,
}

impl Komputer {
    fn nowy(env: &HashMap<String, String>) -> Result<Self, Blad> {
        let system = autostart::system_wybierz(None)?;
        Ok(Komputer {
            kto_windows: if system == "windows" {
                autostart::uzytkownik_windows()?
            } else {
                String::new()
            },
            uid: if system == "macos" { autostart::uid() } else { 0 },
            env: env.iter().map(|(k, v)| (k.clone(), v.into())).collect(),
            system,
        })
    }

    fn rejestr<E: From<Blad>>(&self) -> Option<&dyn Rejestr<E>> {
        (self.system == "windows").then_some(&RejestrSystemu as &dyn Rejestr<E>)
    }
}

/// `autostart::stan` tego komputera.
pub fn stan<E: From<Blad>>(u: &Uklad, env: &HashMap<String, String>, wykonaj: &mut Wykonaj<'_, E>) -> Result<Value, E> {
    let k = Komputer::nowy(env)?;
    let kto_posix = if k.system == "linux" {
        autostart::uzytkownik_posix()?
    } else {
        String::new()
    };
    autostart::stan(
        u,
        wykonaj,
        Some(&k.system),
        None,
        k.rejestr(),
        &k.env,
        &k.kto_windows,
        &kto_posix,
        k.uid,
    )
}

/// `autostart::wlacz` na tym komputerze.
pub fn wlacz<E: From<Blad>>(
    u: &Uklad,
    argv: &[String],
    start: bool,
    env: &HashMap<String, String>,
    log: Option<&mut Log<'_, E>>,
    wykonaj: &mut Wykonaj<'_, E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let k = Komputer::nowy(env)?;
    autostart::wlacz(
        u,
        argv,
        wykonaj,
        start,
        Some(&k.system),
        None,
        k.rejestr(),
        &k.env,
        log,
        &k.kto_windows,
        k.uid,
        PRZERWA_LAUNCHCTL,
        przerwanie,
    )
}

/// `autostart::wylacz` na tym komputerze.
pub fn wylacz<E: From<Blad>>(
    u: &Uklad,
    env: &HashMap<String, String>,
    log: Option<&mut Log<'_, E>>,
    wykonaj: &mut Wykonaj<'_, E>,
) -> Result<Value, E> {
    let k = Komputer::nowy(env)?;
    autostart::wylacz(
        u,
        wykonaj,
        Some(&k.system),
        None,
        k.rejestr(),
        &k.env,
        log,
        &k.kto_windows,
        k.uid,
    )
}
