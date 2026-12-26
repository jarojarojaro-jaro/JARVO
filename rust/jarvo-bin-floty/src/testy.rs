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
        let sciezka = std::env::temp_dir().join(format!("jarvo-bin-floty-test-{}-{numer}", std::process::id()));
        std::fs::create_dir(&sciezka).expect("katalog testu");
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
