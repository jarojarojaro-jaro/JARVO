//! Wywołania zewnętrzne dla przeniesionych obliczeń koloru (ffmpeg).

use std::ffi::OsString;
use std::process::Command;

pub(crate) struct Wynik {
    pub(crate) kod: i32,
    pub(crate) out: Vec<u8>,
    pub(crate) err: Vec<u8>,
}

pub(crate) fn uruchom_sync(args: Vec<OsString>, _limit: f64) -> Result<Wynik, String> {
    if args.is_empty() {
        return Err("puste polecenie".to_owned());
    }
    let wyjscie = Command::new(&args[0])
        .args(&args[1..])
        .output()
        .map_err(|e| e.to_string())?;
    Ok(Wynik {
        kod: wyjscie.status.code().unwrap_or(1),
        out: wyjscie.stdout,
        err: wyjscie.stderr,
    })
}

pub(crate) fn stderr_tekst(dane: &[u8]) -> String {
    String::from_utf8_lossy(dane).into_owned()
}
