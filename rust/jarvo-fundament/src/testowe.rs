//! Pomocnicze rzeczy testów: katalog tymczasowy usuwany po teście.

use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU32, Ordering};

static LICZNIK: AtomicU32 = AtomicU32::new(0);

/// Zamek testów, które otwierają gniazdo na porcie efemerycznym: bez niego test sprawdzający
/// zamknięcie portu może trafić na gniazdo otwarte równolegle przez inny test.
pub static ZAMEK_GNIAZDA: Mutex<()> = Mutex::new(());

/// Własny katalog testu w katalogu tymczasowym systemu; znika razem z obiektem.
#[derive(Debug)]
pub struct Katalog(PathBuf);

impl Katalog {
    pub fn nowy() -> Self {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!("jarvo-rdzen-test-{}-{numer}", std::process::id()));
        std::fs::create_dir_all(&sciezka).expect("katalog testu");
        // Jak Path.resolve() w instalatorze: /var na macOS i krótkie nazwy 8.3 na Windows.
        Katalog(crate::system::realpath(sciezka.as_os_str()).expect("pełna ścieżka katalogu testu"))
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
