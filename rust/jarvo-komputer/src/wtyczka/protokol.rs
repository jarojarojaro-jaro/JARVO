//! Prywatny potok JSON Lines między cienkim stykiem Pythona a programem wtyczki.

use std::io::{self, BufRead, BufReader, Write};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

use jarvo_fundament::json::dumps;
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

/// Numer żądania z początku wiersza (`{"id": N, …`, tak pisze go styk Pythona). Styk czeka na odpowiedź z tym
/// numerem bez limitu, więc ma ją także wiersz, którego nie da się rozebrać (NaN, za głębokie zagnieżdżenie).
fn id_zadania(dane: &[u8]) -> Value {
    let liczba = dane.strip_prefix(b"{\"id\": ").unwrap_or_default();
    let koniec = liczba.iter().position(|b| !b.is_ascii_digit()).unwrap_or(liczba.len());
    std::str::from_utf8(&liczba[..koniec])
        .ok()
        .and_then(|s| s.parse::<u64>().ok())
        .map_or(Value::Null, Value::from)
}

fn obsluz_linie(dane: &[u8]) -> Value {
    let req: Value = match serde_json::from_slice(dane) {
        Ok(v) => v,
        Err(e) => {
            return odpowiedz(
                id_zadania(dane),
                Err(BladW::Wiadomosc(format!("argumenty nie są poprawnym JSON-em: {e}"))),
            );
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
        "przed_akcja" => {
            if obj.get("akcja").and_then(Value::as_str).and_then(czas_akcji).is_some() {
                ekran::zapewnij_grupe(pid, &mut env).map(|zm| (Value::Null, zm))
            } else {
                Ok((Value::Null, zmiany))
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

fn wypisz(wyjscie: &Mutex<io::Stdout>, odp: &Value) {
    let tekst = dumps(odp, false, false, None);
    let mut out = wyjscie.lock().unwrap_or_else(|e| e.into_inner());
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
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
            .spawn(move || wypisz(&wyjscie, &obsluz_linie(&dane)));
        // Hak pyta przy każdym narzędziu bramy: uchwyt skończonego wątku trzymałby jego stos do końca programu.
        watki.retain(|w| !w.is_finished());
        match uchwyt {
            Ok(h) => watki.push(h),
            Err(e) => wypisz(
                &stdout,
                &odpowiedz(id_zadania(&linia), Err(BladW::Wiadomosc(format!("brak wątku: {e}")))),
            ),
        }
    }
    klient::zamknij_wszystkie();
    for w in watki {
        let _ = w.join();
    }
    klient::zamknij_wszystkie();
    0
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn grupa_przed_startem_bramki_tylko_dla_akcji_ekranu() {
        let przed = |akcja: &str, env: Value| {
            let req = json!({"id": 7, "op": "przed_akcja", "pid": 321, "akcja": akcja, "env": env});
            let odp = obsluz_linie(&serde_json::to_vec(&req).unwrap());
            assert_eq!(odp["ok"], true, "{odp}");
            odp
        };
        let rodzic = json!({"JARVO_KOMPUTER_GRUPA": "g".repeat(32), "HERMES_KANBAN_TASK": "t_8a8a79ab"});
        for akcja in ["stan", "dziennik", "oddaj", "sciezki", "zapisz_sciezke", "wznow", ""] {
            assert!(przed(akcja, rodzic.clone()).get("env").is_none(), "{akcja}");
        }
        for akcja in ["patrz", "idz", "czekaj", "kroki", "odtworz", "autoryzacja"] {
            let odp = przed(akcja, rodzic.clone());
            let ustaw = &odp["env"]["ustaw"];
            assert!(ustaw[GRUPA_ENV].as_str().unwrap().starts_with("p321-"));
            assert_eq!(ustaw[KARTA_EKRANU_ENV], "t_8a8a79ab");
            assert!(przed(akcja, ustaw.clone()).get("env").is_none());
        }
        let bez_karty = przed("idz", json!({"JARVO_KOMPUTER_KARTA": "t_cudza"}));
        assert_eq!(bez_karty["env"]["usun"], json!([KARTA_EKRANU_ENV]));
    }
}
