//! `jarvo flota miejsce`: pytanie o miejsce na ciężką pracę z terminala i ze skryptów.

use std::collections::HashMap;
use std::process::Command;
use std::time::Duration;

use serde_json::{Value, json};

use jarvo_fundament::Blad;
use jarvo_fundament::json::{dumps, prawdziwa};
use jarvo_fundament::sciezki::Uklad;

use crate::czas;
use crate::miejsce::{self, KOD_ZAJETE, Konfiguracja, Odpowiedz, Prosba, Zajete};

const CO_ILE: Duration = Duration::from_secs(15);

pub(crate) fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let (stan, konfig) = miejsce::stan_i_konfig(&u.jarvo_dane());
    let konf = Konfiguracja::wczytaj(&konfig);
    let obraz = miejsce::czytaj(&stan.join(miejsce::PLIK_OBRAZU));
    let (kto, nazwa) = miejsce::pytajacy(env, &miejsce::czytaj(&konfig.join("sesje.json")), &obraz);
    let praca: Vec<String> = pola["polecenie_pracy"]
        .as_array()
        .into_iter()
        .flatten()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect();
    let opis = pola["opis"].as_str().map_or_else(|| skrot(&praca), str::to_owned);
    let prosba = Prosba {
        kto,
        nazwa,
        opis,
        rdzenie: pola["rdzenie"].as_f64().filter(|r| *r > 0.0).unwrap_or(1.0),
        minuty: pola["minut"].as_f64().filter(|m| *m > 0.0),
        wlasciciel: pola.get("wlasciciel").is_some_and(prawdziwa).then_some(true),
        // polecenie po `--` przejmuje ten proces, więc rezerwacja kończy się razem z nim
        pid: (!praca.is_empty()).then(|| std::process::id().cast_signed()),
    };
    let koniec = czas::monotonic() + pola["czekaj"].as_f64().unwrap_or(0.0) * 60.0;
    let odp = loop {
        let odp = miejsce::zapytaj(&stan, &konf, &prosba)?;
        if !matches!(odp, Odpowiedz::Czekaj { .. }) || czas::monotonic() >= koniec {
            break odp;
        }
        std::thread::sleep(CO_ILE);
    };
    let wolne = matches!(odp, Odpowiedz::Wolne { .. });
    if pola.get("json").is_some_and(prawdziwa) {
        println!("{}", dumps(&w_json(&odp), false, false, None));
    } else if wolne && !praca.is_empty() {
        eprintln!("{}", zdanie(&odp)?);
    } else {
        println!("{}", zdanie(&odp)?);
    }
    if !wolne {
        return Ok(KOD_ZAJETE);
    }
    match praca.split_first() {
        Some((program, argi)) => uruchom(program, argi),
        None => Ok(0),
    }
}

fn skrot(praca: &[String]) -> String {
    praca.join(" ").chars().take(80).collect()
}

#[cfg(unix)]
fn uruchom(program: &str, argi: &[String]) -> Result<i32, Blad> {
    use std::os::unix::process::CommandExt;
    let blad = Command::new(program).args(argi).exec();
    Err(Blad::systemu(blad, std::path::Path::new(program)))
}

#[cfg(not(unix))]
fn uruchom(program: &str, argi: &[String]) -> Result<i32, Blad> {
    let kod = Command::new(program)
        .args(argi)
        .status()
        .map_err(|e| Blad::systemu(e, std::path::Path::new(program)))?;
    Ok(kod.code().unwrap_or(1))
}

fn w_json(odp: &Odpowiedz) -> Value {
    let zajete = |z: &Zajete| json!({"kto": z.kto, "opis": z.opis, "rdzenie": miejsce::zaokr(z.rdzenie), "od": z.od, "do": z.do_});
    match odp {
        Odpowiedz::Wolne { wolne } => {
            json!({"wynik": "wolne", "maszyna": miejsce::SERWER, "wolne": miejsce::zaokr(*wolne)})
        }
        Odpowiedz::Idz { maszyna, zajete: z } => {
            json!({"wynik": "idz", "maszyna": maszyna.id, "jak": maszyna.jak, "zajete": zajete(z)})
        }
        Odpowiedz::Czekaj { zajete: z } => json!({"wynik": "czekaj", "zajete": zajete(z)}),
    }
}

fn liczba(x: f64) -> String {
    format!("{x:.1}").replace('.', ",")
}

/// Odpowiedź jednym zdaniem: kto, co, ile, od kiedy, do kiedy i dokąd iść.
pub(crate) fn zdanie(odp: &Odpowiedz) -> Result<String, Blad> {
    let (zajete, dokad) = match odp {
        Odpowiedz::Wolne { wolne } => {
            return Ok(format!(
                "Wolne: ruszaj na serwerze (wolne rdzenie: {}).",
                liczba(wolne.max(0.0))
            ));
        }
        Odpowiedz::Idz { maszyna, zajete } => {
            let jak = if maszyna.jak.is_empty() {
                String::new()
            } else {
                format!(": {}", maszyna.jak)
            };
            (zajete, format!("Idź na {}{jak}", maszyna.nazwa))
        }
        Odpowiedz::Czekaj { zajete } => (
            zajete,
            "Wolnej maszyny teraz nie ma: poczekaj (--czekaj MINUTY) i zapytaj jeszcze raz.".to_owned(),
        ),
    };
    if zajete.kto.is_empty() {
        return Ok(format!("Serwer zajęty. {dokad}"));
    }
    let mut z = format!("Serwer zajęty: {}", zajete.kto);
    if !zajete.opis.is_empty() {
        z.push_str(&format!(" ({})", zajete.opis));
    }
    z.push_str(&format!(", {} rdzenia", liczba(zajete.rdzenie)));
    if let Some(od) = zajete.od {
        z.push_str(&format!(", od {}", czas::strftime("%H:%M", Some(od))?));
    }
    if let Some(do_) = zajete.do_.filter(|d| *d > czas::epoch()) {
        z.push_str(&format!(", do ok. {}", czas::strftime("%H:%M", Some(do_))?));
    }
    Ok(format!("{z}. {dokad}"))
}
