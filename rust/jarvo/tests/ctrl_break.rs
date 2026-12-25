//! Łagodny stop usług na Windows: `jarvo --ctrl-break PID` kończy proces w jego własnej, ukrytej konsoli.
#![cfg(windows)]

use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jarvo_logika_instalacji::nadzorca::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

#[test]
fn ctrl_break_konczy_usluge() {
    let mut usluga = Command::new("powershell")
        .args(["-NoProfile", "-Command", "Write-Output gotowe; Start-Sleep 120"])
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut linia = String::new();
    std::io::BufRead::read_line(&mut std::io::BufReader::new(usluga.stdout.take().unwrap()), &mut linia).unwrap();
    let kod = Command::new(env!("CARGO_BIN_EXE_jarvo"))
        .args(["--ctrl-break", &usluga.id().to_string()])
        .status()
        .unwrap();
    let koniec = Instant::now() + Duration::from_secs(20);
    while usluga.try_wait().unwrap().is_none() && Instant::now() < koniec {
        std::thread::sleep(Duration::from_millis(100));
    }
    let skonczona = usluga.try_wait().unwrap().is_some();
    let _ = usluga.kill();
    assert!(kod.success() && skonczona, "kod {kod}, skończona {skonczona}");
}
