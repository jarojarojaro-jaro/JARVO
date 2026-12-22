//! Logika panelu wiedzy (Mózg) bez Pythona: notatki, graf, wyszukiwanie, uwagi i pamięć agentów.
//! Port `wiedza/plugin/dashboard/panel.py` i potrzebnych funkcji z `wiedza/wiedza.py`.

pub mod panel;
pub mod szukanie;
pub mod zapisy;

/// Minimalna część `kompilacja::pomoc`, z której korzysta `zapisy.rs` (nazwa wyjątku modelu).
pub(crate) mod kompilacja {
    pub(crate) mod pomoc {
        use jarvo_fundament::blad::{Blad, Rodzaj};

        pub(crate) fn nazwa_wyjatku_modelu(e: &Blad) -> String {
            if let Blad::Komunikat {
                rodzaj: Rodzaj::Timeout,
                ..
            } = e
            {
                return "TimeoutError".to_owned();
            }
            if let Blad::System { zrodlo, .. } = e {
                if zrodlo.kind() == std::io::ErrorKind::TimedOut {
                    return "TimeoutError".to_owned();
                }
                if cfg!(unix)
                    && let Some(kod) = zrodlo.raw_os_error()
                {
                    match kod {
                        20 => return "NotADirectoryError".to_owned(),
                        21 => return "IsADirectoryError".to_owned(),
                        _ => {}
                    }
                }
            }
            jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(e)
        }
    }
}
