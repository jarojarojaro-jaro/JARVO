//! Wtyczka `jarvo-komputer`: tryb `jarvo-komputer wtyczka`, pełny przekład `komputer/plugin/__init__.py`.
//! Cienki styk Pythona (Hermes) rozmawia z programem prywatnym potokiem JSON Lines na stdin/stdout.

mod stale;
mod ekran;
mod kanal;
mod klient;
mod migawka;
mod sciezki;
mod autoryzacja;
mod strona;
mod obsluz;
mod protokol;

/// Wejście trybu `jarvo-komputer wtyczka`: obsługuje żądania JSON Lines do końca wejścia.
pub fn main() -> i32 {
    protokol::uruchom()
}
