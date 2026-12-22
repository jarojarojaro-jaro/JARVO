//! Ekran próby starego wejścia: wspólny stan pauzy, sesji przy ekranie i limitu działań z produkcji
//! (`crate::wejscie::EkranNatywny`), z możliwością ustawienia stałych wstrzykniętych przez test.

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::Value;

use crate::wejscie::{EkranNatywny, KluczEkranu, SterownikWejscia, zamek};

pub(crate) struct EkranProb {
    inner: Mutex<EkranNatywny>,
}

impl EkranProb {
    pub(crate) fn nowy(plik_pauzy: PathBuf, zajete_s: f64, limit_dzialan: usize, czytaj_pauze: bool) -> Self {
        let sterownik: Arc<Mutex<Option<Arc<dyn SterownikWejscia>>>> = Arc::new(Mutex::new(None));
        let ekran = EkranNatywny::nowy_z_ustawieniami(
            sterownik,
            plik_pauzy,
            zajete_s,
            limit_dzialan,
            czytaj_pauze,
        );
        Self {
            inner: Mutex::new(ekran),
        }
    }

    pub(crate) fn ustaw_stale(&self, zajete_s: f64, limit_dzialan: usize) {
        let mut ekran = zamek(&self.inner);
        ekran.ustaw_stale(zajete_s, limit_dzialan);
    }

    pub(crate) fn wstrzymane(&self) -> bool {
        zamek(&self.inner).wstrzymane()
    }

    pub(crate) fn powod_pauzy(&self) -> String {
        zamek(&self.inner).powod_pauzy()
    }

    pub(crate) fn pauza_snapshot(&self) -> Option<Value> {
        zamek(&self.inner).pauza_snapshot().map(Value::Object)
    }

    pub(crate) fn ustaw_pauze(
        &self,
        tak: bool,
        powod: Option<&Value>,
        kto: &str,
        rozmowa: Option<&str>,
    ) -> Result<(), String> {
        zamek(&self.inner)
            .ustaw_pauze(tak, powod, kto, rozmowa)
            .map_err(|e| e.to_string())
    }

    pub(crate) fn zajmij(&self, klucz: &KluczEkranu, opis: &str, widok: bool) -> Option<Value> {
        zamek(&self.inner).zajmij_wynik(klucz, opis, widok)
    }

    pub(crate) fn zwolnij(&self, klucz: &KluczEkranu) {
        zamek(&self.inner).zwolnij(klucz);
    }

    pub(crate) fn limit(&self) -> bool {
        zamek(&self.inner).limit()
    }
}
