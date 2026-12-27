//! `jarvo skrypt piaskownica` naprawdę uruchomiona (bubblewrap) na atrapie instalacji: żywe dane zostają nietknięte,
//! a kopia znika.
#![cfg(target_os = "linux")]

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsString;
use std::fs;
use std::io::{BufRead, BufReader, Write};
use std::net::TcpListener;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_fundament::proces;
use jarvo_fundament::testowe::Katalog;

/// Kopie leżą we wspólnym `/var/tmp`, a każde uruchomienie sprząta porzucone, więc testy idą po kolei.
static KOLEJKA: Mutex<()> = Mutex::new(());

/// Atrapa instalacji i pusty katalog domowy. Dom leży poza `/tmp`, bo tam piaskownica ma własny, zapisywalny katalog.
struct Instalacja {
    katalog: Katalog,
    root: PathBuf,
    dom: PathBuf,
    _kolejka: MutexGuard<'static, ()>,
}

impl Drop for Instalacja {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.dom);
    }
}

impl Instalacja {
    /// `None`, gdy w systemie nie ma bubblewrap albo przestrzeni nazw użytkownika.
    fn nowa() -> Option<Self> {
        let proba = Command::new("bwrap")
            .args(["--ro-bind", "/", "/", "--unshare-pid", "--unshare-net"])
            .args(["--proc", "/proc", "true"])
            .output();
        if !proba.is_ok_and(|w| w.status.success()) {
            eprintln!("test pominięty: bez bubblewrap albo przestrzeni nazw użytkownika");
            return None;
        }
        let kolejka = KOLEJKA.lock().unwrap_or_else(PoisonError::into_inner);
        let katalog = Katalog::nowy();
        let root = katalog.sciezka().join("jarvo");
        for k in [
            "dane/jarvo/knowledge",
            "dane/jarvo/state",
            "dane/profiles/jarvo/cron",
            "stan",
        ] {
            fs::create_dir_all(root.join(k)).unwrap();
        }
        for (plik, tresc) in [
            ("dane/jarvo/knowledge/notatka.md", "# Żywa notatka\n"),
            ("dane/.env", "KLUCZ=tajne-7731\n"),
            (
                "dane/profiles/jarvo/cron/jobs.json",
                r#"{"jobs": [{"id": "r1", "name": "Brief"}]}"#,
            ),
        ] {
            fs::write(root.join(plik), tresc).unwrap();
        }
        let dom = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("dom-piaskownicy-{}", std::process::id()));
        fs::create_dir_all(&dom).unwrap();
        Some(Instalacja {
            katalog,
            root,
            dom,
            _kolejka: kolejka,
        })
    }

    /// Nowy katalog testu poza instalacją.
    fn obok(&self, nazwa: &str) -> PathBuf {
        let p = self.katalog.sciezka().join(nazwa);
        fs::create_dir(&p).unwrap();
        p
    }

    fn polecenie(&self, argv: &[&str]) -> Command {
        let mut cmd = Command::new(env!("CARGO_BIN_EXE_jarvo"));
        cmd.args(["skrypt", "piaskownica"])
            .args(argv)
            .env("JARVO_ROOT", &self.root)
            .env("HERMES_KANBAN_TASK", "t_1")
            .env("HOME", &self.dom)
            .stdin(Stdio::null());
        cmd
    }

    fn wynik(&self, argv: &[&str]) -> Output {
        proces::proba(&mut self.polecenie(argv), Duration::from_secs(120))
            .unwrap()
            .expect("piaskownica nie skończyła się w 120 s")
    }
}

/// Uruchomiona piaskownica; nieudany test nie zostawia jej w tle.
struct Uruchomiona(Child);

impl Drop for Uruchomiona {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

fn kopie() -> BTreeSet<OsString> {
    fs::read_dir("/var/tmp")
        .unwrap()
        .map(|w| w.unwrap().file_name())
        .filter(|n| n.to_string_lossy().starts_with("jarvo-piaskownica-"))
        .collect()
}

/// Kopie, których nie było `przed`. Cudza porzucona kopia może w tym czasie zniknąć, bo piaskownica ją sprząta.
fn nowe_kopie(przed: &BTreeSet<OsString>) -> Vec<OsString> {
    kopie().difference(przed).cloned().collect()
}

/// Wszystkie pliki drzewa z treścią.
fn stan(katalog: &Path) -> BTreeMap<PathBuf, Vec<u8>> {
    let mut pliki = BTreeMap::new();
    for wpis in fs::read_dir(katalog).unwrap() {
        let p = wpis.unwrap().path();
        if p.is_dir() {
            pliki.extend(stan(&p));
        } else {
            let tresc = fs::read(&p).unwrap();
            pliki.insert(p, tresc);
        }
    }
    pliki
}

fn doczekaj(limit: Duration, mut warunek: impl FnMut() -> bool) -> bool {
    let start = Instant::now();
    while !warunek() {
        if start.elapsed() > limit {
            return false;
        }
        thread::sleep(Duration::from_millis(50));
    }
    true
}

/// Czy w systemie pracuje `sleep 7731` z piaskownicy (jej procesy widać z zewnątrz).
fn sleep_pracuje() -> bool {
    let cmdline = |w: fs::DirEntry| fs::read(w.path().join("cmdline")).unwrap_or_default();
    fs::read_dir("/proc")
        .unwrap()
        .flatten()
        .any(|w| cmdline(w) == b"sleep\x007731\0")
}

/// Serwer HTTP na 127.0.0.1, który pod `/w.txt` ma `most`.
fn serwer() -> u16 {
    let gniazdo = TcpListener::bind(("127.0.0.1", 0)).unwrap();
    let port = gniazdo.local_addr().unwrap().port();
    thread::spawn(move || {
        for mut klient in gniazdo.incoming().flatten() {
            let naglowek: Vec<String> = BufReader::new(&klient)
                .lines()
                .map_while(Result::ok)
                .take_while(|w| !w.is_empty())
                .collect();
            let odpowiedz = if naglowek.first().is_some_and(|w| w.starts_with("GET /w.txt ")) {
                "HTTP/1.1 200 OK\r\nContent-Length: 4\r\nConnection: close\r\n\r\nmost"
            } else {
                "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
            };
            let _ = klient.write_all(odpowiedz.as_bytes());
        }
    });
    port
}

#[test]
fn polecenie_widzi_kopie_a_zywe_dane_i_dysk_zostaja() {
    let Some(inst) = Instalacja::nowa() else { return };
    let (przed, kopie_przed) = (stan(&inst.root), kopie());
    let wyniki = inst.obok("wyniki");
    let (dane, zapis) = (inst.root.join("dane"), wyniki.display().to_string());
    let skrypt = format!(
        r#"
        cat {dane}/jarvo/knowledge/notatka.md {dane}/.env
        echo zmiana > {dane}/jarvo/knowledge/notatka.md; echo nowa > {dane}/jarvo/knowledge/nowa.md
        echo x > {dane}/.env || echo "klucz tylko do odczytu"
        ls {dane}/profiles/jarvo/cron | wc -l; echo "karta=${{HERMES_KANBAN_TASK:-brak}}"
        touch "$HOME/ślad-piaskownicy" || echo "dysk tylko do odczytu"
        curl -sS -m 5 https://api.telegram.org || echo "bez telegrama"
        echo wynik > {zapis}/w.txt; exit 7"#,
        dane = dane.display()
    );
    let w = inst.wynik(&["--kontrola", "--zapis", &zapis, "--", "bash", "-c", &skrypt]);
    let (out, err) = (proces::tekst(&w.stdout), proces::tekst(&w.stderr));
    assert_eq!(w.status.code(), Some(7), "{err}");
    for napis in [
        "# Żywa notatka",
        "KLUCZ=tajne-7731",
        "klucz tylko do odczytu",
        "karta=brak",
        "dysk tylko do odczytu",
        "bez telegrama",
        "+ nowa.md",
        "~ notatka.md",
        "PRZYBYŁO: 2",
    ] {
        assert!(out.contains(napis), "{napis}\n{out}\n{err}");
    }
    assert!(out.contains("\n0\n"), "rutyny żywego Jarva nie ruszą w kopii: {out}");
    // połączenie zatrzymał pośrednik piaskownicy, a nie brak sieci na tym komputerze
    assert!(
        err.contains("zatrzymane połączenia: api.telegram.org:443 (1×)"),
        "{err}"
    );
    assert_eq!(fs::read_to_string(wyniki.join("w.txt")).unwrap(), "wynik\n");
    assert_eq!(stan(&inst.root), przed);
    assert!(stan(&inst.dom).is_empty(), "ślad w katalogu domowym");
    assert!(nowe_kopie(&kopie_przed).is_empty(), "kopia została");
}

fn przerwana_nie_zostawia_kopii_ani_procesow(sygnal: libc::c_int) {
    let Some(inst) = Instalacja::nowa() else { return };
    let kopie_przed = kopie();
    let znak = inst.obok("znak");
    let zapis = znak.display().to_string();
    let skrypt = format!("touch {zapis}/start; sleep 7731");
    let mut p = Uruchomiona(
        inst.polecenie(&["--zapis", &zapis, "--", "bash", "-c", &skrypt])
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap(),
    );
    let ruszyla = doczekaj(Duration::from_secs(30), || {
        znak.join("start").exists() && sleep_pracuje()
    });
    assert!(ruszyla, "polecenie w piaskownicy nie ruszyło");
    assert_eq!(nowe_kopie(&kopie_przed).len(), 1);
    // SAFETY: sygnał do własnego procesu potomnego, którego jeszcze nie odebraliśmy przez `wait`.
    unsafe { libc::kill(p.0.id() as libc::pid_t, sygnal) };
    let koniec = doczekaj(Duration::from_secs(30), || p.0.try_wait().unwrap().is_some());
    assert!(koniec, "piaskownica nie skończyła się po sygnale");
    if sygnal == libc::SIGKILL {
        // sprząta następne uruchomienie
        let w = inst.wynik(&["--", "true"]);
        assert_eq!(w.status.code(), Some(0), "{}", proces::tekst(&w.stderr));
    }
    let zniknal = doczekaj(Duration::from_secs(5), || !sleep_pracuje());
    assert!(zniknal, "proces piaskownicy przeżył przerwanie");
    assert!(nowe_kopie(&kopie_przed).is_empty(), "kopia została");
}

#[test]
fn przerwana_sigint_nie_zostawia_kopii_ani_procesow() {
    przerwana_nie_zostawia_kopii_ani_procesow(libc::SIGINT);
}

#[test]
fn przerwana_sigterm_nie_zostawia_kopii_ani_procesow() {
    przerwana_nie_zostawia_kopii_ani_procesow(libc::SIGTERM);
}

#[test]
fn przerwana_sigkill_nie_zostawia_kopii_ani_procesow() {
    przerwana_nie_zostawia_kopii_ani_procesow(libc::SIGKILL);
}

#[test]
fn port_z_tego_komputera_jest_w_piaskownicy_a_inne_nie() {
    let Some(inst) = Instalacja::nowa() else { return };
    let (otwarty, zamkniety) = (serwer(), serwer());
    let skrypt = format!(
        "curl -sf -m 5 http://127.0.0.1:{otwarty}/w.txt; echo; \
         curl -sf -m 5 http://127.0.0.1:{zamkniety}/w.txt || echo zamkniety"
    );
    let w = inst.wynik(&["--port", &otwarty.to_string(), "--", "bash", "-c", &skrypt]);
    let out = proces::tekst(&w.stdout);
    let slowa: Vec<&str> = out.split_whitespace().collect();
    assert_eq!(slowa, ["most", "zamkniety"], "{}", proces::tekst(&w.stderr));
}
