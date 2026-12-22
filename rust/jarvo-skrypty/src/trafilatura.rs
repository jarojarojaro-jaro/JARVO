//! Główna treść strony programem `trafilatura` z venvu narzędzi floty (w PATH procesów floty).

use std::borrow::Cow;
use std::io::{self, Write as _};
use std::process::Command;
use std::time::Duration;

use jarvo_fundament::proces;
use serde_json::{Map, Value};

const CZAS: Duration = Duration::from_secs(120);

/// Pola JSON trafilatury (`title`, `author`, `date`, `text`…). `None`: brak programu albo jego błąd,
/// pusta mapa: strona bez głównej treści.
pub(crate) fn wyciagnij(html: &[u8], url: &str) -> Option<Map<String, Value>> {
    let mut cmd = Command::new(crate::pobierz_link::narzedzie("trafilatura")?);
    cmd.args(["--json", "--with-metadata", "--no-comments", "--precision"])
        .env("PYTHONUTF8", "1");
    let (odczyt, mut zapis) = io::pipe().ok()?;
    cmd.stdin(odczyt);
    let dane = z_adresem(html, url).into_owned();
    let pisarz = std::thread::spawn(move || {
        let _ = zapis.write_all(&dane);
    });
    let wynik = proces::proba(&mut cmd, CZAS);
    // `cmd` trzyma koniec do odczytu: bez zamknięcia pisarz czekałby na proces, który już się skończył
    drop(cmd);
    let _ = pisarz.join();
    let wynik = wynik.ok()??;
    if !wynik.status.success() {
        return None;
    }
    pola(&wynik.stdout)
}

fn pola(stdout: &[u8]) -> Option<Map<String, Value>> {
    if stdout.trim_ascii().is_empty() {
        return Some(Map::new());
    }
    serde_json::from_slice(stdout).ok()
}

/// Ze standardowego wejścia program nie zna adresu strony, a bierze z niego serwis i datę („/2026/11/05/”):
/// stronie bez własnego adresu kanonicznego dopisujemy go w `<head>`.
fn z_adresem<'a>(html: &'a [u8], url: &str) -> Cow<'a, [u8]> {
    let male = html.to_ascii_lowercase();
    let znajdz = |wzor: &[u8]| male.windows(wzor.len()).position(|okno| okno == wzor);
    if znajdz(b"canonical").is_some() {
        return Cow::Borrowed(html);
    }
    let Some(miejsce) = znajdz(b"<head>").map(|i| i + b"<head>".len()) else {
        return Cow::Borrowed(html);
    };
    let adres = url.replace('&', "&amp;").replace('"', "&quot;");
    let znacznik = format!("<link rel=\"canonical\" href=\"{adres}\">");
    Cow::Owned([&html[..miejsce], znacznik.as_bytes(), &html[miejsce..]].concat())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adres_strony_tylko_bez_kanonicznego() {
        let z = z_adresem(b"<html><HEAD><title>x</title>", "https://a.pl/2026/11/05/?a=1&b=2");
        assert_eq!(
            String::from_utf8_lossy(&z),
            "<html><HEAD><link rel=\"canonical\" href=\"https://a.pl/2026/11/05/?a=1&amp;b=2\"><title>x</title>"
        );
        let swoj = b"<head><link rel=canonical href=https://b.pl></head>";
        assert_eq!(&*z_adresem(swoj, "https://a.pl"), &swoj[..]);
    }

    #[test]
    fn pusty_wynik_to_strona_bez_tresci() {
        assert_eq!(pola(b"\n"), Some(Map::new()));
        assert_eq!(pola("{\"title\": \"Żółw\"}\n".as_bytes()).unwrap()["title"], "Żółw");
        assert_eq!(pola(b"ERROR"), None);
    }
}
