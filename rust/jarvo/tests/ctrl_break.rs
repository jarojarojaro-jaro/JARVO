//! Łagodny stop usług na Windows: `jarvo --ctrl-break PID` kończy proces w jego własnej, ukrytej konsoli.
#![cfg(windows)]

use std::io::{BufRead, BufReader};
use std::os::windows::process::CommandExt;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jarvo_fundament::sygnaly;
use jarvo_logika_instalacji::nadzorca::{CREATE_NEW_PROCESS_GROUP, CREATE_NO_WINDOW};

/// Usługa dla testu niżej: obsługuje zdarzenia konsoli tak jak usługi Jarva i kończy się kodem 0 tylko po sygnale.
#[test]
#[ignore = "proces potomny testu ctrl_break_konczy_usluge"]
fn usluga() {
    let _handlery = sygnaly::Handlery::zainstaluj();
    println!("gotowe");
    let koniec = Instant::now() + Duration::from_secs(120);
    while sygnaly::sprawdz().is_ok() {
        assert!(Instant::now() < koniec, "Ctrl+Break nie dotarł");
        std::thread::sleep(Duration::from_millis(50));
    }
}

#[test]
fn ctrl_break_konczy_usluge() {
    let mut usluga = Command::new(std::env::current_exe().unwrap())
        .args(["--ignored", "--exact", "usluga", "--nocapture"])
        .creation_flags(CREATE_NO_WINDOW | CREATE_NEW_PROCESS_GROUP)
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    // Potok zostaje otwarty do końca: zamknięty zmieniłby kod wyjścia usługi.
    let mut wyjscie = BufReader::new(usluga.stdout.take().unwrap()).lines();
    assert!(wyjscie.any(|linia| linia.unwrap().contains("gotowe")));
    let kod = Command::new(env!("CARGO_BIN_EXE_jarvo"))
        .args(["--ctrl-break", &usluga.id().to_string()])
        .status()
        .unwrap();
    let koniec = Instant::now() + Duration::from_secs(20);
    while usluga.try_wait().unwrap().is_none() && Instant::now() < koniec {
        std::thread::sleep(Duration::from_millis(100));
    }
    let skonczona = usluga.try_wait().unwrap();
    let _ = usluga.kill();
    assert!(
        kod.success() && skonczona.is_some_and(|s| s.success()),
        "kod {kod}, usługa {skonczona:?}"
    );
}
