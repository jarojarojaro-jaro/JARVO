//! Transport kanału na Windows: potok nazwany z DACL właściciela z `jarvo_logika_instalacji::nadzorca::potoki`.

use std::sync::{Arc, Mutex};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::nadzorca::potoki::{self, PotokWlasciciela};
use jarvo_logika_instalacji::nadzorca::{BladPol, Polaczenie, Przerwanie, Sluchacz, tekst_bledu};

/// Losowe bajty z systemowego generatora Windows (BCryptGenRandom).
pub(super) fn wypelnij_losowe(bajty: &mut [u8]) -> Result<(), String> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};

    let mut od = 0usize;
    while od < bajty.len() {
        let porcja = (bajty.len() - od).min(u32::MAX as usize) as u32;
        // SAFETY: bufor wskazuje zapisywalną porcję pamięci, BCryptGenRandom wypełnia ją losowymi bajtami.
        let status = unsafe {
            BCryptGenRandom(
                std::ptr::null_mut(),
                bajty[od..].as_mut_ptr(),
                porcja,
                BCRYPT_USE_SYSTEM_PREFERRED_RNG,
            )
        };
        if status < 0 {
            let kod = status as u32;
            return Err(format!("BCryptGenRandom: 0x{kod:08x}"));
        }
        od += porcja as usize;
    }
    Ok(())
}

#[derive(Debug)]
struct SluchaczPotoku {
    potok: Mutex<Option<Arc<PotokWlasciciela>>>,
    dacl: bool,
}

pub(super) fn nowy_sluchacz(adres: &str, rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
    if rodzina != "AF_PIPE" {
        return Err(Blad::komunikat(Rodzaj::System, "AF_UNIX jest tylko na POSIX"));
    }
    let potok = PotokWlasciciela::nowy(adres)?;
    let dacl = potok.dacl();
    Ok(Box::new(SluchaczPotoku {
        potok: Mutex::new(Some(Arc::new(potok))),
        dacl,
    }))
}

impl Sluchacz for SluchaczPotoku {
    fn accept(&self) -> Result<Option<Box<dyn Polaczenie>>, BladPol> {
        let potok = {
            let g = self.potok.lock().unwrap_or_else(|e| e.into_inner());
            g.clone()
        };
        let Some(potok) = potok else {
            return Err(BladPol::Ose("listener is closed".to_owned()));
        };
        match potok.accept() {
            Ok(polaczenie) => Ok(Some(Box::new(polaczenie) as Box<dyn Polaczenie>)),
            Err(blad) => Err(BladPol::Ose(tekst_bledu(&blad))),
        }
    }

    fn close(&self) -> Result<(), BladPol> {
        let potok = self.potok.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(potok) = potok {
            potok.close();
        }
        Ok(())
    }

    fn dacl(&self) -> bool {
        self.dacl
    }
}

pub(super) fn polacz_kanal(
    adres: &str,
    rodzina: &str,
    limit: f64,
    przerwanie: &dyn Przerwanie,
) -> Result<Box<dyn Polaczenie>, BladPol> {
    if rodzina != "AF_PIPE" {
        return Err(BladPol::Ose("AF_UNIX jest tylko na POSIX".to_owned()));
    }
    potoki::polacz(adres, limit, przerwanie).map(|potok| Box::new(potok) as Box<dyn Polaczenie>)
}
