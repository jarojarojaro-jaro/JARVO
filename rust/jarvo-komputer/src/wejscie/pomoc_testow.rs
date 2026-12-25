//! Rozmowa właściciela w bazie panelu: kolumny, które czyta `zgoda.rs`.

use super::czas_epoch;
use std::path::Path;

/// Trwająca rozmowa właściciela z Jarvem; `wiadomosc_za` to przesunięcie czasu jego wiadomości w sekundach.
/// Zwraca skrót rozmowy, którym przedstawia się sesja Komputera.
pub(crate) fn rozmowa_wlasciciela(dane: &Path, wiadomosc_za: f64) -> String {
    let stan = dane.join("jarvo/state");
    std::fs::create_dir_all(&stan).unwrap();
    let db = rusqlite::Connection::open(stan.join("rozmowy.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE wpisy(id, watek_id, rodzaj, klucz, utworzony_at);
         CREATE TABLE przebiegi(id, watek_id, wpis_id, agent, rola, zrodlo, lancuch_zrodlo, sesja_id, stan,
                                stop_lokalny, odlaczony);
         INSERT INTO przebiegi VALUES ('p_1', 'w_1', 'm_1', 'jarvo', 'rozmowa', 'wlasciciel', 'wpis', 'zakup',
                                       'pracuje', 0, 0);",
    )
    .unwrap();
    db.execute(
        "INSERT INTO wpisy VALUES ('m_1', 'w_1', 'wlasciciel', NULL, ?)",
        [czas_epoch() + wiadomosc_za],
    )
    .unwrap();
    jarvo_fundament::skrot::sha256_hex(b"zakup")[..16].to_owned()
}
