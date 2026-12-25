//! Pomocnicze rzeczy testów: katalog tymczasowy usuwany po teście.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

static LICZNIK: AtomicU32 = AtomicU32::new(0);

/// Własny katalog testu w katalogu tymczasowym systemu; znika razem z obiektem.
#[derive(Debug)]
pub struct Katalog(PathBuf);

impl Katalog {
    pub fn nowy() -> Self {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!("jarvo-rdzen-test-{}-{numer}", std::process::id()));
        std::fs::create_dir_all(&sciezka).expect("katalog testu");
        Katalog(sciezka)
    }

    pub fn sciezka(&self) -> &Path {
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
pub fn w_osobnym_procesie(test: &str, otoczenie: &[(&str, &std::ffi::OsStr)]) -> Option<std::process::Output> {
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
pub fn bez_ffmpeg() -> bool {
    let brak = ["ffmpeg", "ffprobe"]
        .iter()
        .any(|p| jarvo_fundament::system::ktory(p.as_ref(), None).is_none());
    if brak {
        eprintln!("pominięte: brak ffmpeg");
    }
    brak
}

/// Plik zrobiony przez `ffmpeg -f lavfi -i wejscie opcje…`.
pub fn lavfi(wejscie: &str, opcje: &[&str], plik: &Path) {
    let wynik = std::process::Command::new("ffmpeg")
        .args(["-nostdin", "-v", "error", "-y", "-f", "lavfi", "-i", wejscie])
        .args(opcje)
        .arg(plik)
        .output()
        .expect("ffmpeg");
    assert!(wynik.status.success(), "{}", String::from_utf8_lossy(&wynik.stderr));
}
