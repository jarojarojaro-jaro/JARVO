//! Samonaprawa lokalnego serwera modeli i przerwanie czytania MLX w tle, bez blokowania pętli silnika.
//! Cała logika w `jarvo-logika-instalacji::lokalny_instalator`, wykonanie w `jarvo-local-ai`.

use super::*;

struct NaprawaZwalniacz(Arc<Stan>);

impl Drop for NaprawaZwalniacz {
    fn drop(&mut self) {
        let mut trwa = self.0.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        *trwa = false;
    }
}

pub(super) fn samonapraw_w_tle(stan: &Arc<Stan>, powod: &str) -> bool {
    if !stan.dostepne {
        return false;
    }
    {
        let mut trwa = stan.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        if *trwa {
            return false;
        }
        *trwa = true;
    }
    let stan2 = stan.clone();
    let powod2 = powod.to_owned();
    let wynik = std::thread::Builder::new()
        .name("jarvo-lokalne-naprawa".to_owned())
        .spawn(move || {
            let _zwalniacz = NaprawaZwalniacz(stan2.clone());
            let _ = samonapraw(&stan2, &powod2);
        });
    if wynik.is_err() {
        let mut trwa = stan.naprawa_trwa.lock().unwrap_or_else(|e| e.into_inner());
        *trwa = false;
        return false;
    }
    true
}

fn samonapraw(stan: &Arc<Stan>, powod: &str) -> Option<Value> {
    if !stan.dostepne {
        return None;
    }
    let u = uklad_instalacji()?;
    let wynik = jarvo_local_ai::samonapraw_serwer(&u, powod).ok()??;
    {
        let mut cache = stan.serwery_cache.lock().unwrap_or_else(|e| e.into_inner());
        *cache = None;
        let mut rozmiary = stan.rozmiary_cache.lock().unwrap_or_else(|e| e.into_inner());
        *rozmiary = None;
        let mut plan = stan.plan_cache.lock().unwrap_or_else(|e| e.into_inner());
        *plan = None;
    }
    Some(wynik)
}

pub(super) fn przerwij_czytanie_w_tle(stan: &Arc<Stan>) {
    if !stan.dostepne {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("jarvo-lokalne-przerwij".to_owned())
        .spawn(|| {
            if let Some(u) = uklad_instalacji() {
                let _ = jarvo_local_ai::przerwij_czytanie_mlx(&u);
            }
        });
}
