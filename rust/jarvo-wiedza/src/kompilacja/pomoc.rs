//! Pomocnicze elementy kompilacji: nazwy wyjątków Pythona, blokada pliku lustra pamięci, wyszukiwanie plików,
//! foldery kompilatora i parametry konstruktora.

use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::WINDOWS;

use jarvo_skarbiec::skarbiec::FOLDERY_SKARBCA;

/// Nazwa wyjątku Pythona dla błędu rdzenia (podklasy `OSError` z errno, `TimeoutError`).
pub(super) fn nazwa_wyjatku(e: &Blad) -> String {
    if let Blad::System { zrodlo, .. } = e {
        if zrodlo.kind() == std::io::ErrorKind::TimedOut {
            return "TimeoutError".to_owned();
        }
        if cfg!(unix)
            && let Some(kod) = zrodlo.raw_os_error()
        {
            match kod {
                20 => return "NotADirectoryError".to_owned(),
                21 => return "IsADirectoryError".to_owned(),
                _ => {}
            }
        }
    }
    jarvo_rdzen_nazwa_wyjatku(e)
}

fn jarvo_rdzen_nazwa_wyjatku(e: &Blad) -> String {
    jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(e)
}

/// Nazwa wyjątku wywołania modelu: `Rodzaj::Timeout` w kontekście modelu to `TimeoutError`.
pub(crate) fn nazwa_wyjatku_modelu(e: &Blad) -> String {
    if let Blad::Komunikat {
        rodzaj: Rodzaj::Timeout,
        ..
    } = e
    {
        return "TimeoutError".to_owned();
    }
    nazwa_wyjatku(e)
}

/// `except (OSError, ValueError)` dla `Skarbiec.wczytaj`.
pub(super) fn czy_wczytaj_zlapany(e: &Blad) -> bool {
    matches!(
        e,
        Blad::System { .. }
            | Blad::Utf8 { .. }
            | Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc | Rodzaj::BrakPliku,
                ..
            }
    )
}

/// `except (ValueError, FileNotFoundError)` dla treści kandydata w prompcie.
pub(super) fn czy_wczytaj_zlapany_wasko(e: &Blad) -> bool {
    match e {
        Blad::Utf8 { .. } => true,
        Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc | Rodzaj::BrakPliku,
            ..
        } => true,
        Blad::System { zrodlo, .. } => zrodlo.kind() == std::io::ErrorKind::NotFound,
        _ => false,
    }
}

/// `folder in FOLDERY_NOTATEK` (foldery z `kompilator: true`).
pub(super) fn folder_notatek(nazwa: &str) -> bool {
    FOLDERY_SKARBCA.iter().any(|f| f.kompilator && f.nazwa == nazwa)
}

/// `hub_marki(marka)` z `wiedza.py`.
pub(super) fn hub_marki(marka: &str) -> String {
    format!("brands/{marka}/_hub-{marka}")
}

/// Strażnik blokady pliku (`zamek_pliku`): zwalnia w `Drop` (POSIX zamyka `flock`, Windows odblokowuje).
pub(super) struct ZamekPliku {
    blokada: Option<przenosne::Blokada>,
    wziety: bool,
}

impl ZamekPliku {
    pub(super) fn wziety(&self) -> bool {
        self.wziety
    }
}

impl Drop for ZamekPliku {
    fn drop(&mut self) {
        if let Some(b) = self.blokada.take() {
            let _ = b.zwolnij();
        }
    }
}

/// `zamek_pliku(p, czekaj_s=5.0)` z `wiedza.py`: blokada systemu na pliku-zamku z czekaniem.
pub(super) fn zamek_pliku(p: &Path, czekaj_s: f64) -> Result<ZamekPliku, Blad> {
    let zamek = przenosne::Zamek::new(p, false);
    let koniec = Instant::now() + Duration::from_secs_f64(czekaj_s.max(0.0));
    loop {
        match zamek.zajmij(&mut || Ok::<(), std::io::Error>(())) {
            Ok(b) => {
                return Ok(ZamekPliku {
                    blokada: Some(b),
                    wziety: true,
                });
            }
            Err(e) if przenosne::zajety(&e) => {
                if Instant::now() >= koniec {
                    return Ok(ZamekPliku {
                        blokada: None,
                        wziety: false,
                    });
                }
                std::thread::sleep(Duration::from_millis(50));
            }
            Err(e) => {
                // System plików bez blokad (EOPNOTSUPP/ENOSYS): Python zwraca None, czyli blokadę uznaje za wziętą.
                let kod = match &e {
                    Blad::System { zrodlo, .. } => zrodlo.raw_os_error(),
                    _ => None,
                };
                let bez_blokad = cfg!(unix)
                    && (matches!(kod, Some(95) | Some(38))
                        || (cfg!(target_os = "macos") && matches!(kod, Some(45) | Some(78) | Some(102))));
                if bez_blokad {
                    return Ok(ZamekPliku {
                        blokada: None,
                        wziety: true,
                    });
                }
                return Err(e);
            }
        }
    }
}

/// Dopasowanie `*.md` jak `Path.glob` (na Windows bez znaczenia wielkości liter).
pub(super) fn pasuje_md(nazwa: &str) -> bool {
    if WINDOWS {
        nazwa.to_lowercase().ends_with(".md")
    } else {
        nazwa.ends_with(".md")
    }
}

/// Pliki o dokładnie tej nazwie w drzewie katalogu, posortowane jak `sorted(Path.rglob(...))` (po częściach ścieżki).
pub(super) fn znajdz_pliki_md(katalog: &Path, nazwa: &str) -> Vec<PathBuf> {
    fn zbierz(katalog: &Path, biezacy: &Path, nazwa: &str, out: &mut Vec<(Vec<String>, PathBuf)>) {
        let Ok(wpisy) = std::fs::read_dir(biezacy) else {
            return;
        };
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let nazwa_p = wpis.file_name().to_string_lossy().into_owned();
            let pasuje = if WINDOWS {
                nazwa_p.to_lowercase() == nazwa.to_lowercase()
            } else {
                nazwa_p == nazwa
            };
            if pasuje && p.is_file() {
                let rel = p.strip_prefix(katalog).unwrap_or(p.as_path());
                let czesci: Vec<String> = rel
                    .components()
                    .map(|c| c.as_os_str().to_string_lossy().into_owned())
                    .collect();
                out.push((czesci, p.clone()));
            }
            if wpis.file_type().is_ok_and(|t| t.is_dir()) {
                zbierz(katalog, &p, nazwa, out);
            }
        }
    }
    let mut znalezione: Vec<(Vec<String>, PathBuf)> = Vec::new();
    zbierz(katalog, katalog, nazwa, &mut znalezione);
    znalezione.sort_by(|a, b| a.0.cmp(&b.0));
    znalezione.into_iter().map(|(_, p)| p).collect()
}

/// `limit_szkicow` / `limit_notatek` z argumentów konstruktora.
pub(super) fn limit_z_args(v: Option<&Value>, domysl: usize) -> usize {
    match v {
        None | Some(Value::Null) => domysl,
        Some(Value::Bool(b)) => {
            if *b {
                1
            } else {
                0
            }
        }
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                if i < 0 { 0 } else { i as usize }
            } else if let Some(u) = n.as_u64() {
                usize::try_from(u).unwrap_or(usize::MAX)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() {
                    if f < 0.0 { 0 } else { f.trunc() as usize }
                } else {
                    domysl
                }
            } else {
                domysl
            }
        }
        _ => domysl,
    }
}

/// `max_tokens` wywołania modelu (`model_profilu` ma domyślnie 2000).
pub(super) fn max_tokens_z_args(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n
            .as_i64()
            .filter(|i| *i > 0)
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()).filter(|i| *i > 0))
            .unwrap_or(2000),
        _ => 2000,
    }
}

/// `time.time_ns()`.
pub(super) fn czas_ns() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0)
}
