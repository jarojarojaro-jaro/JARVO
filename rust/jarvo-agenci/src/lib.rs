//! Natywny adapter polecenia `jarvo agent nowy|lista|wdroz` (jarvo-logika-instalacji `agenci`) bez PyO3.
//!
//! Logika wpisów `fleet.yaml`, `SOUL.md`, stanu wdrożenia i pętli czekania jest w `jarvo_logika_instalacji::agenci`; ta skrzynia
//! wykonuje jej zależności: wejście i wyjście, budowę i instalację floty (`jarvo_flota::instaluj`), restart usług
//! przez kanał nadzorcy (`jarvo_kanal::{status, restart}`) i potwierdzenie restartu panelu
//! (`jarvo_flota::potwierdz_restart_panelu`).

mod karty;

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::agenci::{self as rdzen, BladInstrukcji, BladWywolania, WynikWdrozenia, Wywolanie};
use jarvo_logika_instalacji::aktualizacja::BladAkt;

use crate::karty::karty_w_toku;

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

fn pole_tekst(pola: &Value, klucz: &str) -> String {
    match pole(pola, klucz) {
        Some(Value::String(s)) => s.clone(),
        _ => String::new(),
    }
}

fn pole_tekst_opcjonalny(pola: &Value, klucz: &str) -> Option<String> {
    match pole(pola, klucz) {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(s.clone()),
        Some(v) => Some(v.to_string()),
    }
}

fn oserror_io(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => jarvo_fundament::system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn oserror_bledu(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => zrodlo
            .raw_os_error()
            .map(jarvo_fundament::system::opis_bledu)
            .filter(|opis| !opis.is_empty())
            .unwrap_or_else(|| zrodlo.to_string()),
        _ => blad.to_string(),
    }
}

fn wywolanie(blad: Blad) -> Wywolanie<Blad> {
    let typ = jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(&blad);
    let oserror = matches!(blad, Blad::System { .. }).then(|| oserror_bledu(&blad));
    let tekst = blad.to_string();
    Wywolanie::nowe(blad, &typ, tekst, oserror)
}

fn wyjatek(blad: Blad) -> BladWywolania<Blad> {
    BladWywolania::Wyjatek(Box::new(wywolanie(blad)))
}

fn przerwanie() -> BladWywolania<Blad> {
    BladWywolania::Przerwanie(Box::new(Wywolanie::nowe(
        Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        "KeyboardInterrupt",
        String::new(),
        None,
    )))
}

fn z_aktualizacji(blad: BladAkt) -> BladWywolania<Blad> {
    match blad {
        BladAkt::Przerwanie => przerwanie(),
        BladAkt::Blad(blad) => {
            let aktualizacji = matches!(
                &blad,
                Blad::Komunikat {
                    rodzaj: Rodzaj::Aktualizacja,
                    ..
                }
            );
            let w = wywolanie(blad);
            if aktualizacji {
                BladWywolania::Aktualizacji(Box::new(w))
            } else {
                BladWywolania::Wyjatek(Box::new(w))
            }
        }
        BladAkt::Wywolanie(w) => {
            let typ = w.typ;
            let tekst = w.tekst;
            let aktualizacji = typ == "BladAktualizacji";
            let rodzaj = if aktualizacji || !w.oserror {
                Rodzaj::Aktualizacja
            } else {
                Rodzaj::System
            };
            let wy = Wywolanie::nowe(
                Blad::komunikat(rodzaj, tekst.clone()),
                &typ,
                tekst,
                w.oserror.then(|| "OSError".to_owned()),
            );
            if aktualizacji {
                BladWywolania::Aktualizacji(Box::new(wy))
            } else {
                BladWywolania::Wyjatek(Box::new(wy))
            }
        }
    }
}

fn pisz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pisz_blad(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stderr().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn env_value(env: &HashMap<String, String>) -> Value {
    let mut klucze: Vec<&String> = env.keys().collect();
    klucze.sort();
    let mut mapa = Map::new();
    for k in klucze {
        if let Some(v) = env.get(k.as_str()) {
            mapa.insert(k.clone(), Value::String(v.clone()));
        }
    }
    Value::Object(mapa)
}

fn lista_napisow(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(lista)) => lista.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        _ => Vec::new(),
    }
}

/// `wiedza_cli.wdroz_flote(u, ot)`: build i instalacja floty, potem restart usług przez nadzorcę.
fn wdroz_flote(u: &Uklad, env: &HashMap<String, String>) -> Result<WynikWdrozenia, Blad> {
    let baza = env_value(env);
    let srod = jarvo_logika_instalacji::srodowisko::srodowisko(u, &baza, None, None, None)?;
    let mut wynik = jarvo_flota::instaluj(u, &srod, &[])?;
    let dziala = u.stan.is_dir() && jarvo_kanal::status(u).is_ok();
    {
        let mapa = wynik
            .as_object_mut()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "podsumowanie floty: oczekiwano słownika"))?;
        mapa.insert("zrestartowane".to_owned(), Value::Array(Vec::new()));
        mapa.insert("serwis_dziala".to_owned(), Value::Bool(dziala));
    }
    if dziala {
        let nazwy = jarvo_logika_instalacji::flota::uslugi_do_restartu(&wynik);
        let mut zrestartowane = Vec::with_capacity(nazwy.len());
        for nazwa in nazwy {
            jarvo_kanal::restart(u, &nazwa)?;
            zrestartowane.push(Value::String(nazwa));
        }
        let panel = zrestartowane.iter().any(|v| v.as_str() == Some("panel"));
        if let Some(mapa) = wynik.as_object_mut() {
            mapa.insert("zrestartowane".to_owned(), Value::Array(zrestartowane));
        }
        if panel {
            let odcisk = wynik.get("odcisk_panelu").and_then(Value::as_str).unwrap_or("");
            jarvo_flota::potwierdz_restart_panelu(u, odcisk)?;
        }
    }
    let agenci = match wynik.get("agenci") {
        Some(Value::Array(lista)) => lista.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect(),
        Some(Value::Null) | None => Vec::new(),
        Some(v) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", jarvo_fundament::json::typ_pythona(v)),
            ));
        }
    };
    let zrestartowane = lista_napisow(wynik.get("zrestartowane"));
    Ok(WynikWdrozenia { agenci, zrestartowane })
}

/// `jarvo agent wdroz`: czekanie na koniec pracy agentów, build i instalacja floty pod zamkiem aktualizacji.
fn wdroz(u: &Uklad, env: &HashMap<String, String>) -> Result<i32, Blad> {
    let mut karty_cb =
        |u_arg: &Uklad| -> Result<Vec<String>, BladWywolania<Blad>> { karty_w_toku(u_arg).map_err(z_aktualizacji) };
    let mut flota_cb =
        |u_arg: &Uklad| -> Result<WynikWdrozenia, BladWywolania<Blad>> { wdroz_flote(u_arg, env).map_err(wyjatek) };
    let mut log_cb = |tekst: &str| -> Result<(), BladWywolania<Blad>> { pisz_stdout(tekst).map_err(wyjatek) };
    let mut czekaj_cb = |sekundy: f64| -> Result<(), BladWywolania<Blad>> {
        if sekundy > 0.0 && sekundy.is_finite() {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    let mut zegar_cb = || Ok::<f64, BladWywolania<Blad>>(jarvo_logika_instalacji::nadzorca::teraz_mono());
    let mut przerwanie_cb = || Ok(());
    rdzen::wdroz::<Blad>(
        u,
        &mut karty_cb,
        &mut flota_cb,
        &mut log_cb,
        &mut czekaj_cb,
        &mut zegar_cb,
        jarvo_logika_instalacji::aktualizacja::ZAMEK,
        &mut przerwanie_cb,
    )
}

fn polecenie_nowy(u: &Uklad, env: &HashMap<String, String>, pola: &Value) -> Result<i32, Blad> {
    let nazwa = pole_tekst(pola, "nazwa");
    let rola = pole_tekst(pola, "rola");
    let instrukcja = pole_tekst_opcjonalny(pola, "instrukcja");
    let opis = instrukcja.clone().unwrap_or_else(|| "None".to_owned());
    let zrodlo = instrukcja.filter(|s| !s.is_empty());
    let od_razu = pole_bool(pola, "teraz");
    let mut stdin_cb = || -> Result<String, BladInstrukcji<Blad>> {
        let mut bajty = Vec::new();
        io::stdin()
            .lock()
            .read_to_end(&mut bajty)
            .map_err(|e| BladInstrukcji::OsError(oserror_io(&e)))?;
        match String::from_utf8(bajty) {
            Ok(tekst) => Ok(tekst),
            Err(e) => {
                let blad = Blad::utf8(e.as_bytes(), e.utf8_error());
                Err(BladInstrukcji::Inne(blad))
            }
        }
    };
    let mut wypisz_cb =
        |tekst: &str, blad: bool| -> Result<(), Blad> { if blad { pisz_blad(tekst) } else { pisz_stdout(tekst) } };
    let mut wdroz_cb = |u_arg: &Uklad| -> Result<i32, Blad> { wdroz(u_arg, env) };
    rdzen::polecenie_nowy::<Blad>(
        u,
        &nazwa,
        &rola,
        zrodlo.as_deref(),
        &opis,
        od_razu,
        &mut stdin_cb,
        &mut wypisz_cb,
        &mut wdroz_cb,
    )
}

fn polecenie_lista(u: &Uklad, pola: &Value) -> Result<i32, Blad> {
    let jako_json = pole_bool(pola, "json");
    let mut wypisz = |tekst: &str| pisz_stdout(tekst);
    rdzen::polecenie_lista::<Blad>(u, jako_json, &mut wypisz)
}

/// `jarvo agent nowy|lista|wdroz` z pól argparse (`agent_polecenie`, `nazwa`, `rola`, `instrukcja`, `teraz`, `json`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &serde_json::Value) -> Result<i32, Blad> {
    let podpolecenie = pole(pola, "agent_polecenie").and_then(Value::as_str).unwrap_or("");
    match podpolecenie {
        "nowy" => polecenie_nowy(u, env, pola),
        "lista" | "" => polecenie_lista(u, pola),
        "wdroz" => wdroz(u, env),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznane polecenie agent: {inne}"),
        )),
    }
}
