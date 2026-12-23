//! Rozmowa próbna: test na żywym panelu, telefonie albo Komputerze, po którym nic nie zostaje.
//!
//! Znacznikiem jest sam identyfikator wątku panelu (`wp_…` zamiast `w_…`), a przez niego identyfikator sesji Hermesa
//! (`jarvo_<wątek>_<agent>`). Znacznika nie da się więc zmienić w trakcie rozmowy, nie wymaga pytania bazy i zostaje
//! prawdziwy, gdy rozmowa jest już usunięta, a brama dopiero kończy sesję.

/// Prefiks identyfikatora wątku próbnego (bez `_`), jak `w` zwykłego wątku.
pub const PREFIKS: &str = "wp";

/// Czy wątek panelu jest próbny.
pub fn watek(id: &str) -> bool {
    id.strip_prefix(PREFIKS).is_some_and(|r| r.starts_with('_'))
}

/// Czy sesja Hermesa należy do wątku próbnego. Sesje potomne (kompresja, podagent) mają własne id: ich rodowód
/// sprawdza wtyczka `jarvo-wiedza`.
pub fn sesja(sid: &str) -> bool {
    sid.strip_prefix("jarvo_").is_some_and(watek)
}

/// Czy napis jest identyfikatorem wątku panelu: `w_` albo `wp_` i 21 cyfr szesnastkowych.
pub fn id_watku(s: &str) -> bool {
    s.strip_prefix("w_")
        .or_else(|| s.strip_prefix("wp_"))
        .is_some_and(|r| r.len() == 21 && r.bytes().all(|c| matches!(c, b'0'..=b'9' | b'a'..=b'f')))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn proba_tylko_po_pelnym_prefiksie() {
        assert!(watek("wp_001a1ea6a581b8ccb70c1"));
        assert!(!watek("w_001a1ea6a581b8ccb70c1"));
        assert!(!watek("wpis"));
        assert!(sesja("jarvo_wp_001a1ea6a581b8ccb70c1_jarvo-web"));
        assert!(!sesja("jarvo_w_001a1ea6a581b8ccb70c1_jarvo"));
        assert!(!sesja("20261116_000040_cb"));
        assert!(id_watku("w_001a1ea6a581b8ccb70c1"));
        assert!(id_watku("wp_001a1ea6a581b8ccb70c1"));
        assert!(!id_watku("wp_001a1ea6a581b8ccb70c"));
        assert!(!id_watku("wx_001a1ea6a581b8ccb70c1"));
    }
}
