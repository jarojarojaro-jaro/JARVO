//! Decyzja `sesja_panelu_kanbana` (port z `sesje/plugin/__init__.py`).
//!
//! UWAGA (zasada 15): zapytanie SQLite do `rozmowy.db` NIE idzie przez `rusqlite` w tym procesie —
//! idzie przez wywołanie zwrotne Pythona (`sqlite3`), żeby jeden plik bazy miał jeden silnik SQLite.

use std::path::{Path, PathBuf};

/// Wyznacza katalog danych na podstawie `HERMES_HOME` (tak jak `_dane()`).
pub fn katalog_danych(hermes_home: Option<&str>) -> Option<PathBuf> {
    let h = hermes_home.filter(|s| !s.is_empty())?;
    let p = Path::new(h);
    if p.parent().and_then(Path::file_name).and_then(|n| n.to_str()) == Some("profiles") {
        p.parent().and_then(Path::parent).map(Path::to_path_buf)
    } else {
        Some(p.to_path_buf())
    }
}

/// Decyzja, czy subskrypcja kanbana należy do rozmowy panelu HQ (`api_server`).
/// `sprawdz_db(sciezka_db, chat_id)` wykonuje zapytanie `SELECT 1 FROM sesje WHERE sesja_id = ? LIMIT 1`
/// po stronie Pythona (ta sama baza `rozmowy.db` co reszta procesu).
pub fn sesja_panelu_kanbana<F>(
    platform: &str,
    chat_id: Option<&str>,
    dane: Option<&Path>,
    env_budzenia: &str,
    env_hermes_home: Option<&str>,
    mut sprawdz_db: F,
) -> bool
where
    F: FnMut(&Path, &str) -> bool,
{
    if platform.to_lowercase() != "api_server" {
        return false;
    }
    let env_norm = env_budzenia.trim().to_lowercase();
    if matches!(env_norm.as_str(), "0" | "false" | "no" | "off") {
        return false;
    }
    let chat_id = chat_id.unwrap_or("").trim();
    if chat_id.is_empty() {
        return false;
    }
    if chat_id.starts_with("jarvo_") {
        return true;
    }
    let korzen = dane.map(Path::to_path_buf).or_else(|| katalog_danych(env_hermes_home));
    let Some(korzen) = korzen else {
        return false;
    };
    let db = korzen.join("jarvo").join("state").join("rozmowy.db");
    if !db.is_file() {
        return false;
    }
    sprawdz_db(&db, chat_id)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decyzje_bez_bazy() {
        assert!(!sesja_panelu_kanbana(
            "telegram",
            Some("jarvo_1"),
            None,
            "",
            None,
            |_, _| panic!()
        ));
        assert!(!sesja_panelu_kanbana(
            "api_server",
            Some("jarvo_1"),
            None,
            "0",
            None,
            |_, _| panic!()
        ));
        assert!(!sesja_panelu_kanbana(
            "api_server",
            Some("jarvo_1"),
            None,
            "FALSE",
            None,
            |_, _| panic!()
        ));
        assert!(!sesja_panelu_kanbana(
            "api_server",
            Some("   "),
            None,
            "",
            None,
            |_, _| panic!()
        ));
        assert!(sesja_panelu_kanbana(
            "API_SERVER",
            Some("jarvo_abc"),
            None,
            "",
            None,
            |_, _| panic!()
        ));
        assert!(!sesja_panelu_kanbana(
            "api_server",
            Some("inna"),
            None,
            "",
            None,
            |_, _| panic!()
        ));
    }

    #[test]
    fn profil_rozwiazuje_katalog_danych() {
        assert_eq!(
            katalog_danych(Some("/dom/.hermes/profiles/jarvo-web")),
            Some(PathBuf::from("/dom/.hermes"))
        );
        assert_eq!(
            katalog_danych(Some("/dom/.hermes")),
            Some(PathBuf::from("/dom/.hermes"))
        );
        assert_eq!(katalog_danych(None), None);
    }
}
