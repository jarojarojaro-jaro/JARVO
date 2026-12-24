//! Wtyczka `jarvo-komputer`: tryb `jarvo-komputer wtyczka`, pełny przekład `komputer/plugin/__init__.py`.
//! Cienki styk Pythona (Hermes) rozmawia z programem prywatnym potokiem JSON Lines na stdin/stdout.

mod autoryzacja;
pub(crate) mod ekran;
mod kanal;
mod klient;
mod migawka;
mod model;
pub(crate) mod obsluz;
mod protokol;
mod sciezki;
pub(crate) mod stale;
mod strona;
mod zadanie;

/// Wejście trybu `jarvo-komputer wtyczka`: obsługuje żądania JSON Lines do końca wejścia.
pub fn main() -> i32 {
    protokol::uruchom()
}
