//! Natywne wejście skryptu `nagraj.py` (skill `praca-na-ekranie`, profil `jarvo`).
//!
//! Logika, stan, strażnik i ffmpeg są w `jarvo_rdzen::profiles_nagraj`; tutaj wypisanie tych samych
//! tekstów na stdout i stderr, kod wyjścia jak `sys.exit(main())` w Pythonie oraz program strażnika.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::profiles_nagraj::{self as rdzen, ZegarSystemowy};

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

/// Prefiks wywołania programu (np. `["skrypt", "nagraj"]`), z którego uruchomiono ten skrypt.
fn prefiks_wywołania() -> Vec<OsString> {
    let argumenty: Vec<OsString> = std::env::args_os().collect();
    for i in 1..argumenty.len() {
        if argumenty[i].as_os_str() == OsStr::new("skrypt")
            && i + 1 < argumenty.len()
            && argumenty[i + 1].as_os_str() == OsStr::new("nagraj")
        {
            return vec![argumenty[i].clone(), argumenty[i + 1].clone()];
        }
    }
    vec![OsString::from("skrypt"), OsString::from("nagraj")]
}

fn cytat_shell(tekst: &str) -> String {
    format!("'{}'", tekst.replace('\'', "'\\''"))
}

fn launcher_unix(exe: &Path, prefiks: &[OsString]) -> String {
    let mut tresc = String::from("#!/bin/sh\nshift\nexec ");
    tresc.push_str(&cytat_shell(&exe.to_string_lossy()));
    for element in prefiks {
        tresc.push(' ');
        tresc.push_str(&cytat_shell(&element.to_string_lossy()));
    }
    tresc.push_str(" \"$@\"\n");
    tresc
}

fn escape_batch(tekst: &str) -> String {
    tekst.replace('%', "%%")
}

fn launcher_windows(exe: &Path, prefiks: &[OsString]) -> String {
    let mut linia = format!("\"{}\"", escape_batch(&exe.to_string_lossy()));
    for element in prefiks {
        linia.push_str(&format!(" \"{}\"", escape_batch(&element.to_string_lossy())));
    }
    // odpal_straz woła [program, skrypt, "_pilnuj", "--katalog", k, "--nr", nr]:
    // %1 to pomijany skrypt, %2..%6 to właściwe argumenty strażnika.
    linia.push_str(" %2 %3 \"%~4\" %5 %6");
    format!("@echo off\r\n{linia}\r\n")
}

fn zbuduj_launcher(exe: &Path, prefiks: &[OsString]) -> io::Result<PathBuf> {
    let katalog = std::env::temp_dir().join("jarvo-straz-nagraj");
    fs::create_dir_all(&katalog)?;
    let mut dane = Vec::new();
    dane.extend_from_slice(exe.to_string_lossy().as_bytes());
    for element in prefiks {
        dane.push(0);
        dane.extend_from_slice(element.to_string_lossy().as_bytes());
    }
    let skrot = sha256_hex(&dane);
    let rozszerzenie = if cfg!(windows) { "cmd" } else { "sh" };
    let nazwa = format!("straz-{}.{rozszerzenie}", &skrot[..16]);
    let sciezka = katalog.join(&nazwa);
    let tresc = if cfg!(windows) {
        launcher_windows(exe, prefiks)
    } else {
        launcher_unix(exe, prefiks)
    };
    let aktualna = fs::read(&sciezka).ok();
    if aktualna.as_deref() != Some(tresc.as_bytes()) {
        let tmp = katalog.join(format!("{nazwa}.{}.tmp", std::process::id()));
        fs::write(&tmp, tresc.as_bytes())?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755))?;
        }
        #[cfg(windows)]
        {
            let _ = fs::remove_file(&sciezka);
        }
        fs::rename(&tmp, &sciezka)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let meta = fs::metadata(&sciezka)?;
        if meta.permissions().mode() & 0o111 == 0 {
            fs::set_permissions(&sciezka, fs::Permissions::from_mode(0o755))?;
        }
    }
    Ok(sciezka)
}

/// Program i pierwszy argument strażnika dla `odpal_straz(k, nr, python, skrypt)`.
///
/// Rdzeń uruchamia `[python, skrypt, "_pilnuj", "--katalog", k, "--nr", nr]`, a natywnie strażnikiem
/// jest ten sam program z `skrypt nagraj`; launcher w katalogu tymczasowym pomija pierwszy argument
/// i przekazuje resztę do `current_exe() skrypt nagraj ...`.
fn program_straza() -> (PathBuf, PathBuf) {
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(_) => return (PathBuf::from("jarvo"), PathBuf::from("skrypt")),
    };
    let prefiks = prefiks_wywołania();
    match zbuduj_launcher(&exe, &prefiks) {
        Ok(sciezka) => (sciezka, PathBuf::from("skrypt")),
        Err(_) => (exe, PathBuf::from("skrypt")),
    }
}

/// Uruchamia `nagraj.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `nagraj.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let (python, skrypt) = if argv.iter().any(|arg| arg.as_str() == "start") {
        program_straza()
    } else {
        (PathBuf::from("jarvo"), PathBuf::from("skrypt"))
    };
    let mut zegar = ZegarSystemowy;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let wynik = match rdzen::main_z_przerwaniem(
        argv,
        "nagraj.py",
        &python,
        &skrypt,
        &mut zegar,
        &mut przerwanie,
    ) {
        Ok(wynik) => wynik,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    if !wynik.stdout.is_empty() {
        wypisz_stdout(&wynik.stdout);
    }
    if !wynik.stderr.is_empty() {
        wypisz_stderr(&wynik.stderr);
    }
    wynik.kod
}
