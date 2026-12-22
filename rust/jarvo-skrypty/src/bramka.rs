//! Natywne wejście skryptu `bramka.py` (profil `jarvo-mobile`).
//!
//! Logika, parser argumentów i werdykt są w `jarvo_narzedzia::profiles_bramka`; warstwa web korzysta z gotowego
//! serwera SPA `jarvo_narzedzia::profiles_aplikacja::SerwerSpa`. Tutaj tylko wypisanie tych samych tekstów na stdout
//! i stderr oraz kod wyjścia jak `sys.exit(main())` w Pythonie.

use std::io::{self, Write};
use std::path::{Path, PathBuf};

use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_narzedzia::profiles_aplikacja::{self, BladAplikacji};
use jarvo_narzedzia::profiles_bramka as rdzen;
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};

/// Serwer SPA z `profiles_aplikacja` zamykany po zakończeniu `wrogie.cjs`.
struct SerwerAplikacji(profiles_aplikacja::SerwerSpa);

impl rdzen::SerwerSpa for SerwerAplikacji {
    fn zamknij(&mut self) -> Result<(), rdzen::BladBramki> {
        self.0.shutdown();
        Ok(())
    }
}

struct ZaleznosciNatywne;

fn blad_aplikacji(blad: BladAplikacji) -> rdzen::BladBramki {
    match blad {
        BladAplikacji::Rdzen(blad) => rdzen::BladBramki::Rdzen(blad),
        BladAplikacji::Blad(tekst) => rdzen::BladBramki::Rdzen(Blad::komunikat(Rodzaj::System, tekst)),
        BladAplikacji::Timeout { cmd, timeout } => rdzen::BladBramki::Timeout { cmd, timeout },
        BladAplikacji::IndexError(tekst) => rdzen::BladBramki::Rdzen(Blad::komunikat(Rodzaj::Indeks, tekst)),
    }
}

impl rdzen::Zaleznosci for ZaleznosciNatywne {
    type Serwer = SerwerAplikacji;

    fn serwer_spa(&mut self, katalog: &Path, prefiks: &str) -> Result<(Self::Serwer, u16), rdzen::BladBramki> {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let serwer =
            profiles_aplikacja::SerwerSpa::nowy(katalog, prefiks, &mut przerwanie).map_err(blad_aplikacji)?;
        let port = serwer.port();
        Ok((SerwerAplikacji(serwer), port))
    }
}

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog skryptów profilu `jarvo-mobile` w kodzie Jarva (JARVO_REPO, katalog bieżący albo obok programu).
fn katalog_skryptow() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = PathBuf::from(repo)
            .join("profiles")
            .join("jarvo-mobile")
            .join("scripts");
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = korzen
                .join("profiles")
                .join("jarvo-mobile")
                .join("scripts");
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    zrealizuj(Path::new("profiles/jarvo-mobile/scripts"))
}

/// Ścieżka `bramka.py` w instalacji (do wyznaczenia katalogu `wrogie.cjs`).
fn plik_skryptu() -> PathBuf {
    katalog_skryptow().join("bramka.py")
}

fn wypisz(blad: bool, tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    if blad {
        let stderr = io::stderr();
        let mut out = stderr.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    } else {
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.flush();
    }
}

/// `print(tekst)` wiązania PyO3: tekst i nowa linia na wybranym strumieniu.
fn wypisz_linie(blad: bool, tekst: &str) {
    wypisz(blad, &format!("{tekst}\n"));
}

fn wypisz_blad(blad: &rdzen::BladBramki) {
    match blad {
        rdzen::BladBramki::Rdzen(b) => match b {
            Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit,
                tekst,
            } => {
                if !tekst.is_empty() {
                    wypisz(true, &format!("{tekst}\n"));
                }
            }
            _ => wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  {}: {b}\n",
                    nazwa_wyjatku_rdzenia(b)
                ),
            ),
        },
        rdzen::BladBramki::Timeout { cmd, timeout } => {
            let lista = cmd
                .iter()
                .map(|s| system::repr_napisu(s))
                .collect::<Vec<_>>()
                .join(", ");
            wypisz(
                true,
                &format!(
                    "Traceback (most recent call last):\n  TimeoutExpired: Command '[{lista}]' timed out after {timeout} seconds\n"
                ),
            );
        }
        rdzen::BladBramki::Przerwanie(e) => {
            wypisz(
                true,
                &format!("Traceback (most recent call last):\n  KeyboardInterrupt: {e}\n"),
            );
        }
        rdzen::BladBramki::Python => {
            wypisz(
                true,
                "Traceback (most recent call last):\n  RuntimeError: błąd wywołania Pythona\n",
            );
        }
    }
}

/// Uruchamia `bramka.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `bramka.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let plik = plik_skryptu();
    let mut zaleznosci = ZaleznosciNatywne;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main(argv, "bramka.py", &plik, &mut zaleznosci, &mut przerwanie) {
        Ok(rdzen::WynikMain::Kod { kod, wyjscia }) => {
            for w in wyjscia {
                wypisz_linie(w.blad, &w.tekst);
            }
            kod
        }
        Ok(rdzen::WynikMain::Wyjscie { kod, tekst, blad }) => {
            wypisz(blad, &tekst);
            kod
        }
        Ok(rdzen::WynikMain::Blad { wyjscia, blad }) => {
            for w in wyjscia {
                wypisz_linie(w.blad, &w.tekst);
            }
            wypisz_blad(&blad);
            1
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
