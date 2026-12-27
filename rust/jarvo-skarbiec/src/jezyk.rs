//! Język właściciela: pole „Język” w `user/USER.md`, które wypełnia pierwsze spotkanie i przełącznik języka w panelu.
//! Z tego samego miejsca biorą go panel, przypomnienia, wyciągi i główne tematy; z treści rozmów nikt go nie zgaduje.

use jarvo_fundament::system::py_strip;

use crate::skarbiec::{Skarbiec, czytaj_tekst_zastepczo};

/// Profil właściciela w skarbcu.
pub const PROFIL: &str = "user/USER.md";
/// Wartość pola „Język” u kogoś, kto ma Jarva po angielsku. Każda inna wartość znaczy polski.
pub const ANGIELSKI: &str = "angielski: pisz do mnie i oddawaj wyniki po angielsku";

/// Wspólny odczyt i zapis pola „Język”. Podobne etykiety, np. „Języki obce”, należą do właściciela.
pub fn pole_jezyka(linia: &str) -> Option<&str> {
    let (etykieta, wartosc) = py_strip(linia).strip_prefix('-')?.split_once(':')?;
    (py_strip(etykieta).to_lowercase() == "język").then(|| py_strip(wartosc))
}

/// Czy treść `USER.md` mówi, że właściciel ma Jarva po angielsku (pierwsza linia `- Język: …`).
pub fn po_angielsku(user_md: &str) -> bool {
    user_md.lines().find_map(pole_jezyka) == Some(ANGIELSKI)
}

/// Czy właściciel tego skarbca ma Jarva po angielsku; bez profilu polski.
pub fn angielski(sk: &Skarbiec) -> bool {
    czytaj_tekst_zastepczo(&sk.root.join(PROFIL)).is_ok_and(|t| po_angielsku(&t))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn jezyk_ma_dokladna_etykiete_przed_dwukropkiem() {
        assert!(po_angielsku(&format!(
            "- Języki obce: angielski\n- Język roboczy: PL\n - JĘZYK : {ANGIELSKI}"
        )));
        assert!(!po_angielsku(&format!("- Język {ANGIELSKI}")));
    }

    #[test]
    fn jezyk_z_pola_profilu() {
        assert!(po_angielsku(&format!("# Emma\n- Imię: Emma\n- Język: {ANGIELSKI}\n")));
        for inne in ["polski", "angielski w pracy", ""] {
            assert!(!po_angielsku(&format!("- Język: {inne}\n")), "{inne}");
        }
        assert!(!po_angielsku("I speak English, please write in English.\n"));
    }
}
