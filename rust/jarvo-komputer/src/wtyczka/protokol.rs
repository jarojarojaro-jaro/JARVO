//! Prywatny potok JSON Lines między cienkim stykiem Pythona a programem wtyczki.

use std::io::{self, BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use jarvo_rdzen::fundament::json::dumps;
use serde_json::{Map, Value};

use super::ekran::{self, Env};
use super::kanal;
use super::klient;
use super::migawka;
use super::obsluz;
use super::stale;
use super::stale::*;

fn odpowiedz(id: Value, wynik: Result<(Value, EnvZmiany), BladW>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("id".to_owned(), id);
    match wynik {
        Ok((wartosc, zmiany)) => {
            mapa.insert("ok".to_owned(), Value::Bool(true));
            mapa.insert("wynik".to_owned(), wartosc);
            if let Some(env) = zmiany_json(&zmiany) {
                mapa.insert("env".to_owned(), env);
            }
        }
        Err(e) => {
            mapa.insert("ok".to_owned(), Value::Bool(false));
            if matches!(&e, BladW::BrakBramki(_)) {
                mapa.insert("kod".to_owned(), Value::String("brak_bramki".to_owned()));
            }
            mapa.insert("blad".to_owned(), Value::String(e.to_string()));
        }
    }
    Value::Object(mapa)
}

fn zmiany_json(zmiany: &EnvZmiany) -> Option<Value> {
    zmiany.do_json()
}

fn obsluz_linie(dane: &[u8]) -> Value {
    let req: Value = match serde_json::from_slice(dane) {
        Ok(v) => v,
        Err(_) => {
            return odpowiedz(Value::Null, Err(BladW::Wiadomosc("zły JSON".to_owned())));
        }
    };
    let Some(obj) = req.as_object() else {
        return odpowiedz(Value::Null, Err(BladW::Wiadomosc("zadanie to nie obiekt".to_owned())));
    };
    let id = obj.get("id").cloned().unwrap_or(Value::Null);
    let op = obj.get("op").and_then(Value::as_str).unwrap_or("").to_owned();
    let pid = obj
        .get("pid")
        .and_then(Value::as_u64)
        .map(|n| n as u32)
        .unwrap_or_else(std::process::id);
    let mut env = Env::z_zadania(obj.get("env").and_then(Value::as_object));
    let mut zmiany = EnvZmiany::default();
    let wynik: Result<(Value, EnvZmiany), BladW> = match op.as_str() {
        #[cfg(feature = "proby")]
        "proba_wygas_3ds" | "proba_nagranie" => {
            let sid = obj.get("session_id").and_then(Value::as_str).unwrap_or("");
            let c = klient::znajdz(sid).expect("brak klienta próby");
            let mut stan = c.dane.lock().unwrap_or_else(|e| e.into_inner());
            if op == "proba_wygas_3ds" {
                let (_, _, termin) = stan.poczta_3ds.as_mut().expect("brak aktywnej pary 3DS");
                *termin = std::time::Instant::now();
                Ok((Value::Null, zmiany))
            } else {
                Ok((Value::Array(stan.nagranie.clone()), zmiany))
            }
        }
        "grupa_ekranu" => ekran::zapewnij_grupe(pid, &mut env).map(|zm| {
            let klucz = env.get(GRUPA_ENV).unwrap_or("").to_owned();
            (Value::String(klucz), zm)
        }),
        "rozmowa_sesji" => Ok((Value::String(ekran::rozmowa_sesji(obj.get("session_id"))), zmiany)),
        "obsluz" => {
            let args = obj.get("args").cloned().unwrap_or(Value::Null);
            let kontekst = obj.get("kontekst");
            let wynik_obsluz = obsluz::obsluz(&args, kontekst, &mut env, pid, &mut zmiany);
            wynik_obsluz.map(|s| (Value::String(s), zmiany))
        }
        "poczta_zamiast_telefonu" => Ok((
            obsluz::poczta_zamiast_telefonu(obj.get("tool_name"), obj.get("args"), obj.get("session_id")),
            zmiany,
        )),
        "adres_natywny" => {
            let root = obj.get("root").map(|v| tekst_py(Some(v))).unwrap_or_default();
            kanal::adres_natywny(&root).map(|s| (Value::String(s), zmiany))
        }
        "wywolanie_bramki" => kanal::wywolanie_bramki(&env)
            .map(|lista| (Value::Array(lista.into_iter().map(Value::String).collect()), zmiany)),
        "zamknij_wszystkie" => {
            klient::zamknij_wszystkie();
            Ok((Value::Null, zmiany))
        }
        "schemat" => Ok((stale::schemat(), zmiany)),
        "krok_schemat" => Ok((stale::krok_schemat(), zmiany)),
        "czasy" => Ok((stale::czasy(), zmiany)),
        "teksty" => Ok((stale::teksty(), zmiany)),
        "rejestracja" => Ok((stale::rejestracja(), zmiany)),
        "drzewo" => {
            let elementy = obj.get("elementy").cloned().unwrap_or_else(|| Value::Array(Vec::new()));
            migawka::drzewo(&elementy)
                .map(|linie| (Value::Array(linie.into_iter().map(Value::String).collect()), zmiany))
        }
        "opis_migawki" => {
            let sc = obj.get("sc").cloned().unwrap_or_else(|| Value::Object(Map::new()));
            migawka::opis_migawki(&sc)
                .map(|linie| (Value::Array(linie.into_iter().map(Value::String).collect()), zmiany))
        }
        "stan_odp" => {
            let odp = obj.get("odp").cloned().unwrap_or_else(|| Value::Object(Map::new()));
            Ok((Value::Object(obsluz::stan_odp(&odp)), zmiany))
        }
        _ => Err(BladW::Wiadomosc(format!("nieznana operacja: {op}"))),
    };
    odpowiedz(id, wynik)
}

pub(crate) fn uruchom() -> i32 {
    let stdin = io::stdin();
    let mut reader = BufReader::new(stdin.lock());
    let stdout = Arc::new(Mutex::new(io::stdout()));
    let mut watki: Vec<JoinHandle<()>> = Vec::new();
    let mut linia: Vec<u8> = Vec::new();
    loop {
        linia.clear();
        match reader.read_until(b'\n', &mut linia) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        if linia.iter().all(|b| b.is_ascii_whitespace()) {
            continue;
        }
        let dane = linia.clone();
        let wyjscie = Arc::clone(&stdout);
        let uchwyt = thread::Builder::new()
            .name("jarvo-komputer-wtyczka".to_owned())
            .spawn(move || {
                let odp = obsluz_linie(&dane);
                let tekst = dumps(&odp, false, false, None);
                let mut out = wyjscie.lock().unwrap_or_else(|e| e.into_inner());
                let _ = out.write_all(tekst.as_bytes());
                let _ = out.write_all(b"\n");
                let _ = out.flush();
            });
        if let Ok(h) = uchwyt {
            watki.push(h);
        }
    }
    klient::zamknij_wszystkie();
    for w in watki {
        let _ = w.join();
    }
    klient::zamknij_wszystkie();
    0
}
