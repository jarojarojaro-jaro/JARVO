//! Język właściciela: pole „Język” w `user/USER.md`, które wypełnia pierwsze spotkanie i przełącznik języka w panelu.
//! Z tego samego miejsca biorą go panel, przypomnienia, wyciągi i główne tematy; z treści rozmów nikt go nie zgaduje.

use jarvo_fundament::system::py_strip;

use crate::skarbiec::{Skarbiec, czytaj_tekst_zastepczo};

/// Profil właściciela w skarbcu.
pub const PROFIL: &str = "user/USER.md";
/// Wartość pola „Język” u kogoś, kto ma Jarva po angielsku. Każda inna wartość znaczy polski.
pub const ANGIELSKI: &str = "angielski: pisz do mnie i oddawaj wyniki po angielsku";

/// Czy treść `USER.md` mówi, że właściciel ma Jarva po angielsku (pierwsza linia `- Język: …`).
pub fn po_angielsku(user_md: &str) -> bool {
    user_md
        .lines()
        .filter_map(|l| py_strip(l).strip_prefix('-'))
        .map(|l| l.trim_start())
        .find(|l| l.to_lowercase().starts_with("język"))
        .is_some_and(|l| {
            let wartosc: String = l.chars().skip("język".chars().count()).collect();
            py_strip(wartosc.trim_start_matches([' ', ':'])) == ANGIELSKI
        })
}

/// Czy właściciel tego skarbca ma Jarva po angielsku; bez profilu polski.
pub fn angielski(sk: &Skarbiec) -> bool {
    czytaj_tekst_zastepczo(&sk.root.join(PROFIL)).is_ok_and(|t| po_angielsku(&t))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn jezyk_z_pola_profilu() {
        assert!(po_angielsku(&format!("# Emma\n- Imię: Emma\n- Język: {ANGIELSKI}\n")));
        for inne in ["polski", "angielski w pracy", ""] {
            assert!(!po_angielsku(&format!("- Język: {inne}\n")), "{inne}");
        }
        assert!(!po_angielsku("I speak English, please write in English.\n"));
    }
}
