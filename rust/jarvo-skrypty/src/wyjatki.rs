//! Wspólne wyjście skryptów instalacji floty: nazwy wyjątków jak w Pythonie i linie na stdout.

use crate::evals_wyniki::wypisz_stdout;
use std::io;

use jarvo_fundament::blad::Blad;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;

pub(crate) fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError".to_owned(),
            io::ErrorKind::PermissionDenied => "PermissionError".to_owned(),
            io::ErrorKind::AlreadyExists => "FileExistsError".to_owned(),
            io::ErrorKind::WouldBlock => "BlockingIOError".to_owned(),
            io::ErrorKind::IsADirectory => "IsADirectoryError".to_owned(),
            io::ErrorKind::NotADirectory => "NotADirectoryError".to_owned(),
            _ => nazwa_wyjatku_rdzenia(blad),
        },
        Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

pub(crate) fn wypisz_linie(linie: &[String]) {
    for linia in linie {
        wypisz_stdout(&format!("{linia}\n"));
    }
}
