//! Żywy ekran obu skryptów instalacji w prawdziwym pseudoterminalu.

use super::{polecenie, repo, serwer, suma, uv};
use jarvo_fundament::testowe::Katalog;
use regex::Regex;
use std::fs::{self, File, OpenOptions};
use std::io::{Error, Read};
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::OpenOptionsExt;
use std::os::unix::process::CommandExt;

fn ustaw_okno(terminal: &File, kolumny: u16) {
    let okno = libc::winsize {
        ws_row: 24,
        ws_col: kolumny,
        ws_xpixel: 0,
        ws_ypixel: 0,
    };
    // SAFETY: deskryptor terminala jest otwarty, a wskaźnik pokazuje żywe winsize.
    let wynik = unsafe { libc::ioctl(terminal.as_raw_fd(), libc::TIOCSWINSZ, &raw const okno) };
    assert_eq!(wynik, 0, "{}", Error::last_os_error());
}

/// Obie strony terminala: (ekran, program). Od razu z CLOEXEC, bo program z równoległego testu, który odziedziczyłby
/// stronę programu, nie pozwoliłby skończyć czytania ekranu.
fn pseudoterminal() -> (File, File) {
    let ekran = OpenOptions::new()
        .read(true)
        .write(true)
        .custom_flags(libc::O_NOCTTY)
        .open("/dev/ptmx")
        .unwrap();
    // SAFETY: deskryptor strony ekranu jest otwarty.
    let wynik = unsafe { libc::unlockpt(ekran.as_raw_fd()) };
    assert_eq!(wynik, 0, "{}", Error::last_os_error());
    let flagi = libc::O_RDWR | libc::O_NOCTTY | libc::O_CLOEXEC;
    // SAFETY: jak wyżej; TIOCGPTPEER bierze flagi otwarcia i zwraca nowy deskryptor albo -1.
    let fd = unsafe { libc::ioctl(ekran.as_raw_fd(), libc::TIOCGPTPEER, flagi) };
    assert!(fd >= 0, "{}", Error::last_os_error());
    // SAFETY: nowy deskryptor należy wyłącznie do tego obiektu.
    let program = unsafe { File::from_raw_fd(fd) };
    (ekran, program)
}

/// Skrypt basha w terminalu: (kod wyjścia, wszystko, co poszło na ekran). `zmiana` = (tekst, kolumny): okno zmienia
/// szerokość, gdy tekst pojawi się na ekranie.
fn w_oknie(
    skrypt: &str,
    t: &Katalog,
    env: &[(&str, &str)],
    kolumny: u16,
    mut zmiana: Option<(&str, u16)>,
) -> (Option<i32>, String) {
    let (mut ekran, program) = pseudoterminal();
    ustaw_okno(&ekran, kolumny);
    let mut cmd = polecenie("bash", t);
    cmd.args(["-c", skrypt])
        .envs(env.iter().copied())
        .stdin(program.try_clone().unwrap())
        .stdout(program.try_clone().unwrap())
        .stderr(program);
    // SAFETY: między fork a exec są tylko setsid i ioctl (async-signal-safe); deskryptor 0 to już terminal.
    unsafe {
        cmd.pre_exec(|| {
            if libc::setsid() == -1 || libc::ioctl(0, libc::TIOCSCTTY, 0) == -1 {
                return Err(Error::last_os_error());
            }
            Ok(())
        });
    }
    let mut proces = cmd.spawn().unwrap();
    // Command trzyma stronę programu: bez zamknięcia jej tutaj ekran nigdy by się nie skończył.
    drop(cmd);

    let mut dane = Vec::new();
    let mut porcja = [0; 4096];
    loop {
        match ekran.read(&mut porcja) {
            Ok(0) => break,
            Ok(ile) => dane.extend_from_slice(&porcja[..ile]),
            // Linux: EIO po zamknięciu drugiej strony.
            Err(e) if e.raw_os_error() == Some(libc::EIO) => break,
            Err(e) => panic!("czytanie ekranu: {e}"),
        }
        if let Some((tekst, nowe)) = zmiana
            && dane.windows(tekst.len()).any(|w| w == tekst.as_bytes())
        {
            ustaw_okno(&ekran, nowe);
            zmiana = None;
        }
    }
    let kod = proces.wait().unwrap().code();
    (kod, String::from_utf8(dane).unwrap())
}

fn w_terminalu(skrypt: &str, t: &Katalog, env: &[(&str, &str)]) -> (Option<i32>, String) {
    w_oknie(skrypt, t, env, 80, None)
}

#[track_caller]
fn zawiera(tekst: &str, czesci: &[&str]) {
    for czesc in czesci {
        assert!(tekst.contains(czesc), "brak „{czesc}”:\n{tekst}");
    }
}

fn bootstrap() -> String {
    repo().join("jarvo/bootstrap/install.sh").display().to_string()
}

/// Od pierwszej chwili rysuje bootstrap; bez żywego ekranu jedno zdanie w języku komputera.
#[test]
fn glowny_install_sh_na_zywym_ekranie_milczy() {
    let t = Katalog::nowy();
    let skrypt = format!(
        r#"curl() {{ cat > /dev/null; echo "echo BOOTSTRAP"; }}; export -f curl; bash "{}""#,
        repo().join("install.sh").display()
    );
    let (kod, ekran) = w_terminalu(&skrypt, &t, &[("JARVO_BEZ_PATH", "1")]);
    assert_eq!(kod, Some(0), "{ekran}");
    assert_eq!(ekran.split_whitespace().collect::<Vec<_>>(), ["BOOTSTRAP"]);

    for (locale, zdanie) in [
        ("pl_PL.UTF-8", "Jarvo na Linuksie działa natywnie"),
        ("C.UTF-8", "Jarvo runs natively on Linux"),
    ] {
        let env = [("JARVO_BEZ_PATH", "1"), ("NO_COLOR", "1"), ("LANG", locale)];
        let (kod, ekran) = w_terminalu(&skrypt, &t, &env);
        assert_eq!(kod, Some(0), "{ekran}");
        zawiera(&ekran, &[zdanie, "BOOTSTRAP"]);
    }
}

const KROKI: &str = "DRY=0; platforma; katalogi; ekran_start; krok 1 0 5; narzedzie uv; krok 2 5 7; narzedzie uv";

#[test]
fn bootstrap_sh_zywy_ekran_a_szczegoly_w_logu() {
    let t = Katalog::nowy();
    let root = t.sciezka().join("root");
    let od_nowa = || fs::remove_dir_all(&root).unwrap();
    let tgz = uv();
    let dobra = suma(&tgz);
    let zla = "0".repeat(64);
    let serwer = serwer("uv.tar.gz", tgz);
    let (sh, url) = (bootstrap(), &serwer.url);
    let skrypt = |sha: &str| {
        let plik = format!("plik() {{ K=1.0; P=1; F=tar.gz; U='{url}'; S={sha}; }}");
        format!("source \"{sh}\"\n{plik}\n{KROKI}\n")
    };

    let (kod, ekran) = w_terminalu(&skrypt(&dobra), &t, &[("JARVO_LEKKA", "1")]);
    assert_eq!(kod, Some(0), "{ekran}");
    zawiera(&ekran, &["▀", "Za około 5 minut", "Pobieram Jarva: 2 z 4"]);
    assert!(!ekran.contains("[jarvo]"), "{ekran}");
    let program = root.join("program").display().to_string();
    assert!(!ekran.contains(&program), "{ekran}");
    let log = fs::read_to_string(root.join("logi/instalacja.log")).unwrap();
    zawiera(&log, &["pobieram uv 1.0", "uv 1.0: już jest"]);

    // błąd: po ludzku, z jednym poleceniem (z ustawieniami tego przebiegu) i logiem
    od_nowa();
    let env = [("JARVO_LEKKA", "1"), ("JARVO_TOKEN", "tajny-klucz")];
    let (kod, ekran) = w_terminalu(&skrypt(&zla), &t, &env);
    assert_eq!(kod, Some(1), "{ekran}");
    let ponownie = format!("JARVO_ROOT={} JARVO_LEKKA=1 bash", root.display());
    zawiera(
        &ekran,
        &[
            "Nie udał się etap „Pobieram Jarva”.",
            "Suma sha256",
            &ponownie,
            "instalacja.log",
        ],
    );
    assert!(!ekran.contains("tajny-klucz"), "{ekran}");

    // bez kolorów, w CI i na prostym terminalu: sam tekst linia po linii
    for env in [
        [("NO_COLOR", "1")],
        [("CI", "true")],
        [("TERM", "dumb")],
        [("JARVO_EKRAN", "0")],
    ] {
        od_nowa();
        let (kod, ekran) = w_terminalu(&skrypt(&dobra), &t, &env);
        assert_eq!(kod, Some(0), "{env:?}\n{ekran}");
        zawiera(&ekran, &["[jarvo] pobieram uv 1.0"]);
        assert!(!ekran.contains('\x1b'), "{env:?}\n{ekran}");
    }

    // konsola bez UTF-8: ASCII zamiast bloków i polskich liter
    od_nowa();
    let (kod, ekran) = w_terminalu(&skrypt(&dobra), &t, &[("LANG", "C")]);
    assert_eq!(kod, Some(0), "{ekran}");
    assert!(ekran.is_ascii(), "{ekran}");
    zawiera(&ekran, &["J A R V O", "Downloading Jarvo: 2 of 4"]);
    od_nowa();
    let (kod, ekran) = w_terminalu(&skrypt(&dobra), &t, &[("LANG", "pl_PL")]);
    assert_eq!(kod, Some(0), "{ekran}");
    assert!(ekran.is_ascii(), "{ekran}");
    zawiera(&ekran, &["Za okolo 8 minut"]);

    // angielski ekran błędu bez polskich słów
    od_nowa();
    let (kod, ekran) = w_terminalu(&skrypt(&zla), &t, &[("LANG", "en_US.UTF-8")]);
    assert_eq!(kod, Some(1), "{ekran}");
    zawiera(&ekran, &["This step failed: Downloading Jarvo.", "doesn't match"]);
    let polskie = Regex::new(r"(?i)[ąćęłńóśźż]|\b(plik|pobieram|nie)\b").unwrap();
    assert!(!polskie.is_match(&ekran), "{ekran}");
}

/// Najdłuższa linia postępu w znakach, bez kodów sterujących.
fn dlugosc_linii(ekran: &str) -> usize {
    let kody = Regex::new(r"\x1b\[[?0-9;]*[A-Za-z]").unwrap();
    ekran
        .split('\n')
        .filter(|w| w.contains("1 z 4"))
        .map(|w| kody.replace_all(w, "").trim_matches('\r').chars().count())
        .max()
        .expect("linia postępu na ekranie")
}

/// Terminal zawija stare wiersze po swojemu, więc po zmianie okna ekran jest czyszczony, a linia ma nową szerokość.
fn zmiana_szerokosci_okna(przed: u16, po: u16) {
    let t = Katalog::nowy();
    let skrypt = format!(
        "source \"{}\"\nDRY=0; platforma; katalogi; ekran_start; krok 1 0 5; wykonaj sleep 1.5; echo KONIEC\n",
        bootstrap()
    );
    let (kod, ekran) = w_oknie(&skrypt, &t, &[], przed, Some(("1 z 4", po)));
    assert_eq!(kod, Some(0), "{ekran}");
    assert!(ekran.trim_end().ends_with("KONIEC"), "{ekran}");
    let czesci: Vec<&str> = ekran.split("\x1b[2;1H\x1b[J\x1b[H\x1b[2K").collect();
    let [stare, nowe] = czesci[..] else {
        panic!("ekran ma być narysowany od nowa dokładnie raz:\n{ekran}");
    };
    assert_eq!(dlugosc_linii(stare), usize::from(przed - 2).min(96), "{ekran}");
    assert_eq!(dlugosc_linii(nowe), usize::from(po - 2).min(96), "{ekran}");
    zawiera(nowe, &["Wprowadzam się na Twój komputer."]);
}

#[test]
fn bootstrap_sh_zmiana_szerokosci_okna_rysuje_ekran_od_nowa_szerzej() {
    zmiana_szerokosci_okna(80, 116);
}

#[test]
fn bootstrap_sh_zmiana_szerokosci_okna_rysuje_ekran_od_nowa_wezej() {
    zmiana_szerokosci_okna(116, 62);
}
