//! Wspólne wypisywanie błędów skryptów Wideografa: `SystemExit` bez ramek, pozostałe wyjątki jak
//! znormalizowany traceback Pythona (nagłówek i typ z treścią, bez ramek stosu interpretera).

use std::io::{self, Write};

use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;

#[derive(Debug)]
pub enum BladSkryptu {
    SystemExit(String),
    SystemExitKod(i32),
    Traceback { typ: String, tekst: String },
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

pub fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            io::ErrorKind::IsADirectory => "IsADirectoryError",
            io::ErrorKind::NotADirectory => "NotADirectoryError",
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
            rodzaj: Rodzaj::BadZip,
            ..
        } => "zipfile.BadZipFile".to_owned(),
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

pub fn traceback(typ: &str, tekst: impl Into<String>) -> BladSkryptu {
    BladSkryptu::Traceback {
        typ: typ.to_owned(),
        tekst: tekst.into(),
    }
}

pub fn wypisz_blad(blad: &BladSkryptu) -> i32 {
    let tekst = match blad {
        BladSkryptu::SystemExit(tekst) => format!("{tekst}\n"),
        BladSkryptu::SystemExitKod(kod) => return *kod,
        BladSkryptu::Traceback { typ, tekst } => {
            format!("Traceback (most recent call last):\n  {typ}: {tekst}\n")
        }
    };
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
    1
}
