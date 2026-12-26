//! Licznik kontekstu Hermesa: wejście ostatniego wywołania w aktywnej sesji.

use std::collections::HashMap;
use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::SystemTime;

use jarvo_fundament::{json::parsuj, tekst::linie};
use regex::Regex;

const OGON: u64 = 400_000;
static WEJSCIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"API call #\d+: .*?\bin=(\d+)").unwrap());

#[derive(Debug)]
struct Odczyt {
    zmiana: SystemTime,
    rozmiar: u64,
    tokeny: u64,
}

/// Jedna pamięć na czytnik. Ścieżkę podaje czytnik po sprawdzeniu profilu względem floty.
#[derive(Debug, Default)]
pub(crate) struct Prompty(Mutex<HashMap<PathBuf, HashMap<String, Odczyt>>>);

impl Prompty {
    pub(crate) fn prompt_z_logu(&self, plik: &Path, sesja: &str) -> u64 {
        if sesja.is_empty() {
            return 0;
        }
        let Ok(meta) = plik.metadata() else { return 0 };
        let Ok(zmiana) = meta.modified() else { return 0 };
        let rozmiar = meta.len();
        {
            let pamiec = self.0.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(w) = pamiec.get(plik).and_then(|sesje| sesje.get(sesja))
                && w.zmiana == zmiana
                && w.rozmiar == rozmiar
            {
                return w.tokeny;
            }
        }
        let tokeny = odczytaj(plik, sesja).unwrap_or_default();
        let mut pamiec = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let sesje = pamiec.entry(plik.to_owned()).or_default();
        sesje.insert(
            sesja.to_owned(),
            Odczyt {
                zmiana,
                rozmiar,
                tokeny,
            },
        );
        tokeny
    }
}

fn odczytaj(plik: &Path, sesja: &str) -> io::Result<u64> {
    let mut f = File::open(plik)?;
    let rozmiar = f.seek(SeekFrom::End(0))?;
    f.seek(SeekFrom::Start(rozmiar.saturating_sub(OGON)))?;
    let mut dane = Vec::with_capacity(rozmiar.min(OGON) as usize);
    f.read_to_end(&mut dane)?;
    let tekst = String::from_utf8_lossy(&dane);
    let znak = format!("[{sesja}]");
    Ok(linie(&tekst)
        .into_iter()
        .rev()
        .find_map(|w| {
            if !w.contains(&znak) || !w.contains("API call #") {
                return None;
            }
            parsuj(WEJSCIE.captures(w)?.get(1)?.as_str())
        })
        .unwrap_or_default())
}

/// Wspólny wynik dla licznika i decyzji o streszczeniu historii: (kontekst, szacunek).
pub(crate) fn kontekst(prompt: u64, znaki: u64) -> (u64, bool) {
    if prompt == 0 {
        (znaki.div_ceil(4), true)
    } else {
        (prompt, false)
    }
}

/// Pusta nazwa oznacza automatyczny wybór modelu profilu razem z jego oknem.
pub(crate) fn inne_okno(profil: (&str, &str), wybrany: (&str, &str)) -> bool {
    !wybrany.0.is_empty() && wybrany != profil
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::fs;

    #[test]
    fn ostatnie_wywolanie_aktywnej_sesji_z_ogona() {
        let kat = Katalog::nowy();
        let log = kat.sciezka().join("agent.log");
        let pamiec = Prompty::default();
        assert_eq!(kontekst(pamiec.prompt_z_logu(&log, "a"), 17), (5, true));
        fs::write(&log, "[a] API call #1: model=m in=50\n[a] API call #2: model=m in=695313 out=4\n[b] API call #3: model=m in=12\n").unwrap();
        assert_eq!(kontekst(pamiec.prompt_z_logu(&log, "a"), 17), (695313, false));
        assert_eq!(pamiec.prompt_z_logu(&log, "b"), 12);
        fs::write(
            &log,
            format!("[a] API call #3: model=m in=1\n{}", "x".repeat(OGON as usize)),
        )
        .unwrap();
        assert_eq!(pamiec.prompt_z_logu(&log, "a"), 0);
    }

    #[test]
    fn auto_zachowuje_okno_profilu() {
        let profil = ("model", "dostawca");
        assert!(!inne_okno(profil, ("", "inny")));
        assert!(!inne_okno(profil, profil));
        assert!(inne_okno(profil, ("model", "inny")));
    }
}
