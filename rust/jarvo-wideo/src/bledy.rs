//! Wspólne wypisywanie błędów skryptów Wideografa: `SystemExit` bez ramek, pozostałe wyjątki jak
//! znormalizowany traceback Pythona (nagłówek i typ z treścią, bez ramek stosu interpretera).

use std::io::{self, Write};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;

#[derive(Debug)]
pub enum BladSkryptu {
    SystemExit(String),
    SystemExitKod(i32),
    Traceback { typ: String, tekst: String },
    Lancuch(Vec<(String, String)>),
}

impl From<Blad> for BladSkryptu {
    fn from(blad: Blad) -> Self {
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Wyjscie,
                tekst,
            } => BladSkryptu::SystemExit(tekst),
            Blad::Komunikat {
                rodzaj: Rodzaj::WyjscieKod,
                tekst,
            } => match tekst.trim().parse::<i32>() {
                Ok(kod) => BladSkryptu::SystemExitKod(kod),
                Err(_) => BladSkryptu::SystemExit(tekst),
            },
            inne => BladSkryptu::Traceback {
                typ: nazwa_wyjatku(&inne),
                tekst: inne.to_string(),
            },
        }
    }
}

pub(crate) fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            io::ErrorKind::IsADirectory => "IsADirectoryError",
            io::ErrorKind::NotADirectory => "NotADirectoryError",
            io::ErrorKind::BrokenPipe => "BrokenPipeError",
            _ => "OSError",
        }
        .to_owned(),
        Blad::Komunikat {
            rodzaj: Rodzaj::Projekt,
            ..
        } => "ProjectError".to_owned(),
        Blad::Komunikat {
            rodzaj: Rodzaj::Przerwanie,
            ..
        } => "KeyboardInterrupt".to_owned(),
        Blad::Komunikat {
            rodzaj: Rodzaj::BadZip, ..
        } => "zipfile.BadZipFile".to_owned(),
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

pub(crate) fn traceback(typ: &str, tekst: impl Into<String>) -> BladSkryptu {
    BladSkryptu::Traceback {
        typ: typ.to_owned(),
        tekst: tekst.into(),
    }
}

pub(crate) fn lancuch(ogniwa: Vec<(String, String)>) -> BladSkryptu {
    BladSkryptu::Lancuch(ogniwa)
}

/// Łańcuch wyjątków Pythona dla błędu DNS z `urllib.request.urlopen`: `socket.gaierror` → `urllib.error.URLError`.
pub(crate) fn lancuch_dns(tekst: &str) -> Option<Vec<(String, String)>> {
    if !(tekst.contains("Dns Failed") || tekst.contains("failed to lookup address information")) {
        return None;
    }
    let opis = tekst
        .split("failed to lookup address information:")
        .nth(1)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Name or service not known")
        .to_owned();
    let kod = if opis.contains("Temporary failure") { -3 } else { -2 };
    Some(vec![
        ("socket.gaierror".to_owned(), format!("[Errno {kod}] {opis}")),
        (
            "urllib.error.URLError".to_owned(),
            format!("<urlopen error [Errno {kod}] {opis}>"),
        ),
    ])
}

pub(crate) fn wypisz_blad(blad: &BladSkryptu) -> i32 {
    let tekst = match blad {
        BladSkryptu::SystemExit(tekst) => format!("{tekst}\n"),
        BladSkryptu::SystemExitKod(kod) => return *kod,
        BladSkryptu::Traceback { typ, tekst } => {
            format!("Traceback (most recent call last):\n{typ}: {tekst}\n")
        }
        BladSkryptu::Lancuch(ogniwa) => {
            let mut s = String::new();
            for (typ, tekst) in ogniwa {
                s.push_str(&format!("Traceback (most recent call last):\n{typ}: {tekst}\n"));
            }
            s
        }
    };
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
    1
}
