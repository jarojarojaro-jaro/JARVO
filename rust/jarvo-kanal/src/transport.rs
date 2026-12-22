//! Zależności kanału nadzorcy: prawdziwy transport i losowe bajty systemu.

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_logika_instalacji::nadzorca::{BladPol, KanalZaleznosci, Polaczenie, Przerwanie, Sluchacz};

/// Zależności kanału dla serwera i klienta: gniazdo AF_UNIX na POSIX, potok nazwany na Windows.
#[derive(Debug, Default, Clone, Copy)]
pub struct Zaleznosci;

impl Zaleznosci {
    /// Konstruktor zależności; to samo daje `zaleznosci()`.
    pub fn nowy() -> Self {
        Zaleznosci
    }
}

impl KanalZaleznosci for Zaleznosci {
    fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad> {
        let mut bajty = vec![0u8; n];
        if n == 0 {
            return Ok(bajty);
        }
        let wynik = {
            #[cfg(unix)]
            {
                crate::unix::wypelnij_losowe(&mut bajty)
            }
            #[cfg(windows)]
            {
                crate::windows::wypelnij_losowe(&mut bajty)
            }
            #[cfg(not(any(unix, windows)))]
            {
                Err("kanał nadzorcy działa tylko na POSIX i Windows".to_owned())
            }
        };
        wynik.map_err(|tekst| Blad::komunikat(Rodzaj::System, tekst))?;
        Ok(bajty)
    }

    fn nowy_sluchacz(&self, adres: &str, rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
        #[cfg(unix)]
        {
            crate::unix::nowy_sluchacz(adres, rodzina)
        }
        #[cfg(windows)]
        {
            crate::windows::nowy_sluchacz(adres, rodzina)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (adres, rodzina);
            Err(Blad::komunikat(
                Rodzaj::System,
                "kanał nadzorcy działa tylko na POSIX i Windows",
            ))
        }
    }

    fn polacz_kanal(
        &self,
        adres: &str,
        rodzina: &str,
        limit: f64,
        przerwanie: &dyn Przerwanie,
    ) -> Result<Box<dyn Polaczenie>, BladPol> {
        #[cfg(unix)]
        {
            crate::unix::polacz_kanal(adres, rodzina, limit, przerwanie)
        }
        #[cfg(windows)]
        {
            crate::windows::polacz_kanal(adres, rodzina, limit, przerwanie)
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (adres, rodzina, limit, przerwanie);
            Err(BladPol::Ose(
                "kanał nadzorcy działa tylko na POSIX i Windows".to_owned(),
            ))
        }
    }
}
