//! Klient kanału `ster` usługi Komputera Jarva (komputer/kanal.py): adres z korzenia, PID usługi z
//! `<stan>/komputer/usluga.json` i jedno polecenie JSON z odpowiedzią (gniazdo AF_UNIX na POSIX, potok nazwany na
//! Windows). Błędy kanału wracają jako tekst (odpowiednik `BladKanalu`).

use jarvo_fundament::wspolne::pierwszy_wiersz;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::json::dumps;
use jarvo_fundament::system;
use jarvo_logika_instalacji::nadzorca::fmt_g;
use jarvo_logika_komputera::komputer_kanal;

const BUFOR: usize = 1 << 16;
const MAKS_ODPOWIEDZI: usize = 1 << 20;

fn katalog_stanu(root: &Path) -> PathBuf {
    system::pathlib(root.as_os_str()).join("stan").join("komputer")
}

/// PID usługi z `<stan>/komputer/usluga.json`, albo None.
pub(crate) fn pid_uslugi(root: &Path) -> Option<i64> {
    let sciezka = katalog_stanu(root).join("usluga.json");
    let dane = std::fs::read(sciezka).ok()?;
    let wartosc: Value = serde_json::from_slice(&dane).ok()?;
    let pid = wartosc.as_object()?.get("pid")?;
    match pid {
        Value::Number(liczba) => {
            if let Some(i) = liczba.as_i64() {
                (i > 0).then_some(i)
            } else if let Some(u) = liczba.as_u64() {
                (u > 0 && u <= i64::MAX as u64).then_some(u as i64)
            } else {
                None
            }
        }
        _ => None,
    }
}

fn opis_io(blad: &std::io::Error) -> String {
    match blad.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => blad.to_string(),
    }
}

fn parsuj_odpowiedz(linia: &[u8]) -> Result<Value, String> {
    let odp = if linia.is_empty() {
        b"{}".to_vec()
    } else {
        linia.to_vec()
    };
    let wartosc: Value =
        serde_json::from_slice(&odp).map_err(|_| "Komputer odpowiedział nie po JSON-owemu.".to_owned())?;
    if wartosc.is_object() {
        Ok(wartosc)
    } else {
        let mut mapa = Map::new();
        mapa.insert("ok".to_owned(), Value::Bool(false));
        mapa.insert("blad".to_owned(), Value::String("zła odpowiedź".to_owned()));
        Ok(Value::Object(mapa))
    }
}

/// Jedno polecenie JSON na kanale `ster` i odpowiedź (słownik).
pub(crate) fn zapytaj(root: &Path, polecenie: &Value, czas: f64) -> Result<Value, String> {
    let adres = komputer_kanal::adres(root, "ster").map_err(|e| e.to_string())?;
    let pid = pid_uslugi(root);
    zapytaj_adres(&adres, polecenie, czas, pid)
}

#[cfg(unix)]
fn zapytaj_adres(adres: &str, polecenie: &Value, czas: f64, _oczekiwany_pid: Option<i64>) -> Result<Value, String> {
    use std::io::{Read, Write};
    use std::os::unix::net::UnixStream;
    use std::time::Duration;

    if !Path::new(adres).exists() {
        return Err("Komputer Jarva nie działa (brak gniazda usługi).".to_owned());
    }
    let mut strumien =
        UnixStream::connect(adres).map_err(|e| format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e)))?;
    let limit = Duration::from_secs_f64(czas.max(0.05));
    let _ = strumien.set_read_timeout(Some(limit));
    let _ = strumien.set_write_timeout(Some(limit));
    let mut dane = dumps(polecenie, false, false, None).into_bytes();
    dane.push(b'\n');
    if let Err(e) = strumien.write_all(&dane).and_then(|()| strumien.flush()) {
        if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
            return Err(format!("Komputer nie odpowiedział w {} s.", fmt_g(czas)));
        }
        return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e)));
    }
    let mut bufor = Vec::new();
    let mut tmp = [0u8; BUFOR];
    while bufor.len() < MAKS_ODPOWIEDZI {
        match strumien.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                bufor.extend_from_slice(&tmp[..n]);
                if bufor.contains(&b'\n') {
                    break;
                }
            }
            Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock => {
                return Err(format!("Komputer nie odpowiedział w {} s.", fmt_g(czas)));
            }
            Err(e) => return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e))),
        }
    }
    parsuj_odpowiedz(pierwszy_wiersz(&bufor))
}

// SAFETY: deklaracja funkcji systemowej z poprawną sygnaturą typów C.
#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetNamedPipeServerProcessId(pipe: *mut core::ffi::c_void, pid: *mut u32) -> i32;
}

#[cfg(windows)]
fn zapytaj_adres(adres: &str, polecenie: &Value, czas: f64, oczekiwany_pid: Option<i64>) -> Result<Value, String> {
    use std::io::{Read, Write};
    use std::os::windows::io::AsRawHandle;
    use std::sync::mpsc;
    use std::time::{Duration, Instant};

    let limit = Duration::from_secs_f64(czas.max(0.05));
    let koniec = Instant::now() + limit;
    let mut brak_od: Option<Instant> = None;
    let plik = loop {
        match std::fs::OpenOptions::new().read(true).write(true).open(adres) {
            Ok(plik) => break plik,
            Err(e) => {
                let kod = e.raw_os_error().unwrap_or(0);
                if kod == 2 || kod == 3 {
                    let od = *brak_od.get_or_insert_with(Instant::now);
                    if od.elapsed() > Duration::from_millis(300) || Instant::now() >= koniec {
                        return Err("Komputer Jarva nie działa (brak kanału usługi).".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                if (kod == 121 || kod == 231) && Instant::now() < koniec {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                return Err(format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e)));
            }
        }
    };
    if let Some(oczekiwany) = oczekiwany_pid {
        let mut pid: u32 = 0;
        // SAFETY: uchwyt otwartego potoku i wskaźnik na lokalną zmienną pid.
        let ok = unsafe { GetNamedPipeServerProcessId(plik.as_raw_handle(), &mut pid) };
        let pid_serwera = (ok != 0).then_some(i64::from(pid));
        if pid_serwera != Some(oczekiwany) {
            let opis = pid_serwera.map_or_else(|| "None".to_owned(), |p| p.to_string());
            return Err(format!(
                "Potok Komputera trzyma inny proces (PID {opis}) niż usługa Jarva (PID {oczekiwany}): \
                 połączenie przerwane."
            ));
        }
    }
    let mut plik = plik;
    let mut dane = dumps(polecenie, false, false, None).into_bytes();
    dane.push(b'\n');
    if let Err(e) = plik.write_all(&dane).and_then(|()| plik.flush()) {
        if e.kind() == std::io::ErrorKind::TimedOut || e.kind() == std::io::ErrorKind::WouldBlock {
            return Err(format!("Komputer nie odpowiedział w {} s.", fmt_g(czas)));
        }
        return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e)));
    }
    let mut do_odczytu = plik
        .try_clone()
        .map_err(|e| format!("Kanał Komputera przerwany ({}).", opis_io(&e)))?;
    let (nadawca, odbiorca) = mpsc::channel::<Result<Vec<u8>, std::io::Error>>();
    std::thread::spawn(move || {
        let mut bufor = Vec::new();
        let mut tmp = [0u8; BUFOR];
        let wynik = loop {
            if bufor.len() >= MAKS_ODPOWIEDZI {
                break Ok(bufor);
            }
            match do_odczytu.read(&mut tmp) {
                Ok(0) => break Ok(bufor),
                Ok(n) => {
                    bufor.extend_from_slice(&tmp[..n]);
                    if bufor.contains(&b'\n') {
                        break Ok(bufor);
                    }
                }
                Err(e) if e.kind() == std::io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        let _ = nadawca.send(wynik);
    });
    let bufor = match odbiorca.recv_timeout(limit) {
        Ok(Ok(bufor)) => bufor,
        Ok(Err(e)) => return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e))),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(format!("Komputer nie odpowiedział w {} s.", fmt_g(czas)));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err("Kanał Komputera przerwany (połączenie zamknięte).".to_owned());
        }
    };
    drop(plik);
    parsuj_odpowiedz(pierwszy_wiersz(&bufor))
}

#[cfg(not(any(unix, windows)))]
fn zapytaj_adres(_adres: &str, _polecenie: &Value, _czas: f64, _oczekiwany_pid: Option<i64>) -> Result<Value, String> {
    Err("kanał Komputera nieobsługiwany na tej platformie".to_owned())
}

#[cfg(all(test, unix))]
mod testy {
    use super::*;

    /// Zmienne środowiska są wspólne dla testów, więc próba biegnie w osobnym procesie z nieistniejącym `TMPDIR`.
    #[test]
    fn polecenie_trafia_do_uslugi_mimo_nieistniejacego_tmpdir() {
        const ZNAK: &str = "JARVO_TEST_KANAL_KOMPUTERA";
        if std::env::var_os(ZNAK).is_none() {
            let wynik = std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "kanal::testy::polecenie_trafia_do_uslugi_mimo_nieistniejacego_tmpdir",
                    "--nocapture",
                ])
                .env(ZNAK, "1")
                .env("TMPDIR", "/nie/ma/takiego/katalogu")
                .status()
                .unwrap();
            assert!(wynik.success());
            return;
        }
        let root = Path::new("/tmp").join(format!("{}-{}", "j".repeat(120), std::process::id()));
        let adres = komputer_kanal::adres(&root, "ster").unwrap();
        let gniazdo = komputer_kanal::Gniazdo::utworz(&adres).unwrap();
        let usluga = std::thread::spawn(move || {
            let klient = gniazdo.przyjmij(&mut || Ok(())).unwrap()?;
            klient.recv(4096, &mut || Ok(())).unwrap();
            klient.sendall(b"{\"ok\": true}\n", &mut || Ok(())).unwrap();
            Some(())
        });
        let odp = zapytaj(&root, &serde_json::json!({"polecenie": "stan"}), 5.0);
        usluga.join().unwrap();
        komputer_kanal::usun_gniazdo(&adres);
        let _ = std::fs::remove_dir(Path::new(&adres).parent().unwrap());
        assert_eq!(odp, Ok(serde_json::json!({"ok": true})));
    }
}
