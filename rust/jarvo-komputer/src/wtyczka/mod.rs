//! Wtyczka `jarvo-komputer`: tryb `jarvo-komputer wtyczka`, pełny przekład `komputer/plugin/__init__.py`.
//! Cienki styk Pythona (Hermes) rozmawia z programem prywatnym potokiem JSON Lines na stdin/stdout.

mod autoryzacja;
pub(crate) mod ekran;
mod kanal;
mod klient;
pub(crate) mod migawka;
pub(crate) mod obsluz;
mod protokol;
mod sciezki;
pub(crate) mod stale;
mod strona;
#[cfg(test)]
mod testy_bramki;

/// Wejście trybu `jarvo-komputer wtyczka`: obsługuje żądania JSON Lines do końca wejścia.
pub(crate) fn main() -> i32 {
    protokol::uruchom()
}
