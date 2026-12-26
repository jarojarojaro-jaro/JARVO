//! Ctrl+C i SIGTERM w czasie `eas metadata:push`: hasło konta demo znika z `store.config.json`, zanim program się skończy.
#![cfg(unix)]

use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::Path;
use std::process::Command;
use std::time::{Duration, Instant};

const KARTA: &str = "{\"apple\": {\"review\": {\"demoUsername\": \"demo\"}}}\n";

#[test]
fn haslo_demo_znika_z_pliku_po_sygnale_w_czasie_wysylki() {
    for sygnal in [libc::SIGINT, libc::SIGTERM] {
        let app = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("karta-{}-{sygnal}", std::process::id()));
        fs::create_dir_all(app.join("out/sklep")).unwrap();
        fs::write(
            app.join("jarvo.app.json"),
            r#"{"wersja":"1.0.0","funkcje":{"konta":true}}"#,
        )
        .unwrap();
        fs::write(app.join("out/sklep/check.json"), r#"{"wyniki":[]}"#).unwrap();
        let karta = app.join("store.config.json");
        fs::write(&karta, KARTA).unwrap();
        let npx = app.join("npx");
        fs::write(
            &npx,
            "#!/bin/sh\ncp store.config.json w-trakcie.tmp && mv w-trakcie.tmp w-trakcie\nsleep 30\n",
        )
        .unwrap();
        fs::set_permissions(&npx, fs::Permissions::from_mode(0o755)).unwrap();
        let mut program = Command::new(env!("CARGO_BIN_EXE_jarvo"));
        program
            .args(["skrypt", "wydanie", "karta"])
            .arg(&app)
            .args(["--zgoda", "tak, wyślij kartę do App Store"])
            .env("PATH", format!("{}:{}", app.display(), std::env::var("PATH").unwrap()))
            .env("EXPO_TOKEN", "x")
            .env("JARVO_DEMO_HASLO", "TajneHaslo");
        // testy puszczone w tle powłoki dziedziczą ignorowanie Ctrl+C, a ignorowany sygnał niczego nie przerywa
        // SAFETY: między fork i exec tylko `signal`, dozwolone w tym miejscu.
        unsafe {
            program.pre_exec(move || {
                libc::signal(sygnal, libc::SIG_DFL);
                Ok(())
            });
        }
        let mut program = program.spawn().unwrap();
        let start = Instant::now();
        while !app.join("w-trakcie").exists() {
            assert!(start.elapsed() < Duration::from_secs(20), "wysyłka nie ruszyła");
            std::thread::sleep(Duration::from_millis(20));
        }
        // SAFETY: sygnał do własnego procesu potomnego.
        unsafe { libc::kill(program.id() as libc::pid_t, sygnal) };
        let kod = program.wait().unwrap().code();
        let w_trakcie = fs::read_to_string(app.join("w-trakcie")).unwrap();
        let po = fs::read_to_string(&karta).unwrap();
        fs::remove_dir_all(&app).unwrap();
        assert!(w_trakcie.contains("TajneHaslo"));
        assert_eq!((kod, po.as_str()), (Some(130), KARTA), "sygnał {sygnal}");
    }
}
