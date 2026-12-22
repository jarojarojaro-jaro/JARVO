//! Natywne wejście skryptu `patrol.py`: patrol floty Jarvo bez modelu
//! (`jarvo_narzedzia::profiles_patrol`).

use std::io::{self, Write};
use std::path::PathBuf;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::sciezka::zlacz;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::otoczenie::{Otoczenie, Proces};
use jarvo_narzedzia::profiles_patrol as rdzen;
use jarvo_fundament::system;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

/// Uruchamia `patrol.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    let env = Proces;
    let misje = match rdzen::misje(&env) {
        Ok(p) => p,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let state_domyslny: PathBuf = match env.zmienna("JARVO_PATROL_STATE") {
        Some(w) => system::pathlib(w.as_os_str()),
        None => match rdzen::stan(&env) {
            Ok(stan) => zlacz(&stan, "patrol.json"),
            Err(blad) => {
                wypisz_blad(&blad);
                return 1;
            }
        },
    };
    let ready = env.surowa("JARVO_PATROL_READY_STALE_MIN");
    let review = env.surowa("JARVO_PATROL_REVIEW_STALE_MIN");
    let running = env.surowa("JARVO_PATROL_RUNNING_STALE_MIN");
    let realert = env.surowa("JARVO_PATROL_REALERT_HOURS");
    let check_loop = env.surowa("JARVO_PATROL_CHECK_LOOP_MIN");
    let ust = match rdzen::ustawienia(
        ready.as_deref(),
        review.as_deref(),
        running.as_deref(),
        realert.as_deref(),
        check_loop.as_deref(),
    ) {
        Ok(u) => u,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let hermes = rdzen::hermes(&env);
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match rdzen::main_cli(
        argv,
        "patrol.py",
        &state_domyslny,
        &misje,
        hermes.as_os_str(),
        &ust,
        &mut przerwanie,
    ) {
        Ok(rdzen::WynikCli::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(rdzen::WynikCli::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(rdzen::WynikCli::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
