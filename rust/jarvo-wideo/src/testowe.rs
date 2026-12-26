//! Pomocnicze rzeczy testów: katalog tymczasowy usuwany po teście.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static LICZNIK: AtomicU32 = AtomicU32::new(0);

/// Własny katalog testu w katalogu tymczasowym systemu; znika razem z obiektem.
#[derive(Debug)]
pub(crate) struct Katalog(PathBuf);

impl Katalog {
    pub(crate) fn nowy() -> Self {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!("jarvo-rdzen-test-{}-{numer}", std::process::id()));
        std::fs::create_dir_all(&sciezka).expect("katalog testu");
        Katalog(sciezka)
    }

    pub(crate) fn sciezka(&self) -> &Path {
        &self.0
    }
}

impl Drop for Katalog {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

/// Ten sam test jeszcze raz w osobnym procesie z podanym otoczeniem: dla kodu, który czyta zmienne procesu
/// (katalog pamięci, PATH) albo tylko pisze na ekran. W tamtym procesie zwraca `None` i test robi swoją część.
pub(crate) fn w_osobnym_procesie(test: &str, otoczenie: &[(&str, &std::ffi::OsStr)]) -> Option<std::process::Output> {
    const ZNAK: &str = "JARVO_TEST_OSOBNY_PROCES";
    if std::env::var_os(ZNAK).is_some() {
        return None;
    }
    let wynik = std::process::Command::new(std::env::current_exe().expect("program testów"))
        .args(["--exact", test, "--nocapture"])
        .envs(otoczenie.iter().copied())
        .env(ZNAK, "1")
        .output()
        .expect("osobny proces testu");
    let ekran = String::from_utf8_lossy(&wynik.stdout);
    assert!(
        wynik.status.success() && ekran.contains("1 passed"),
        "{ekran}\n{}",
        String::from_utf8_lossy(&wynik.stderr)
    );
    Some(wynik)
}

/// Maszyna bez ffmpeg (GitHub) pomija testy, które robią filmy.
pub(crate) fn bez_ffmpeg() -> bool {
    let brak = ["ffmpeg", "ffprobe"]
        .iter()
        .any(|p| jarvo_fundament::system::ktory(p.as_ref(), None).is_none());
    if brak {
        eprintln!("pominięte: brak ffmpeg");
    }
    brak
}

/// Plik zrobiony przez `ffmpeg -f lavfi -i wejscie opcje…`.
pub(crate) fn lavfi(wejscie: &str, opcje: &[&str], plik: &Path) {
    let wynik = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", wejscie])
        .args(opcje)
        .arg(plik)
        .output()
        .expect("ffmpeg");
    assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
}

/// Zapis ponad `bajtow` w jednym pliku kończy się błędem w połowie, jak na pełnym dysku. Limit obejmuje cały
/// proces, więc tylko wewnątrz `w_osobnym_procesie`.
#[cfg(unix)]
pub(crate) fn na_pelnym_dysku<T>(bajtow: u64, zrob: impl FnOnce() -> T) -> T {
    let mut limit = libc::rlimit {
        rlim_cur: 0,
        rlim_max: 0,
    };
    // SAFETY: `limit` to poprawna struktura rlimit na stosie; zmiana dotyczy tylko procesu testu.
    unsafe {
        libc::signal(libc::SIGXFSZ, libc::SIG_IGN);
        assert_eq!(libc::getrlimit(libc::RLIMIT_FSIZE, &raw mut limit), 0);
    }
    let ustaw = |ile: libc::rlim_t| {
        let nowy = libc::rlimit {
            rlim_cur: ile,
            rlim_max: limit.rlim_max,
        };
        // SAFETY: j.w.
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_FSIZE, &raw const nowy) }, 0);
    };
    ustaw(bajtow as libc::rlim_t);
    let wynik = zrob();
    ustaw(limit.rlim_cur);
    wynik
}

/// Serwer HTTP, który na każde zapytanie oddaje `tresc`; zwraca swój adres.
#[cfg(unix)]
pub(crate) fn serwer(tresc: Vec<u8>) -> String {
    use std::io::{Read, Write};

    let nasluch = std::net::TcpListener::bind("127.0.0.1:0").expect("port testu");
    let adres = format!("http://{}", nasluch.local_addr().expect("adres testu"));
    std::thread::spawn(move || {
        for polaczenie in nasluch.incoming() {
            let mut p = polaczenie.expect("połączenie testu");
            let mut zapytanie = Vec::new();
            let mut bufor = [0u8; 1024];
            while !zapytanie.windows(4).any(|w| w == b"\r\n\r\n") {
                match p.read(&mut bufor) {
                    Ok(n) if n > 0 => zapytanie.extend_from_slice(&bufor[..n]),
                    _ => break,
                }
            }
            let naglowek = format!(
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                tresc.len()
            );
            let _ = p.write_all(naglowek.as_bytes()).and_then(|()| p.write_all(&tresc));
        }
    });
    adres
}
