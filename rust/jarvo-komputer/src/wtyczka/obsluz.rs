//! Główne wejście narzędzia `komputer`: akcje stanu, dziennika, oddania ekranu, stron i ścieżek oraz hak 3DS.

#[cfg(test)]
mod testy_natywne;

use std::sync::LazyLock;
use std::time::Instant;

use jarvo_fundament::json::dumps;
use serde_json::{Map, Value};

use super::ekran::{Env, klucz_kontekstu, rozmowa_sesji, wartosc_sesji, zapewnij_grupe};
use super::kanal;
use super::klient;
use super::sciezki;
use super::stale::*;
use super::strona;

pub(crate) fn stan(
    kontekst: Option<&Value>,
    ma_korzen: bool,
    mut ster: impl FnMut(&Value, f64) -> Result<Value, BladW>,
    obudz: impl FnOnce() -> String,
) -> Result<Value, BladW> {
    let pytanie = serde_json::json!({"polecenie": "stan", "rozmowa": rozmowa_sesji(wartosc_sesji(kontekst))});
    let mut odp = ster(&pytanie, 5.0)?;
    if ma_korzen && !odp.get("ok").is_some_and(prawda) {
        let powod = obudz();
        if powod.is_empty() {
            odp = ster(&pytanie, 5.0)?;
        } else {
            odp["blad"] = Value::String(powod);
        }
    }
    Ok(Value::Object(stan_odp(&odp)))
}

/// Literówka w nazwie pola („acja”) bez tego zmieniałaby działanie w pytanie o stan albo gubiła adres.
fn nieznane_pole(args: &Value) -> Option<String> {
    static POLA: LazyLock<Vec<String>> = LazyLock::new(|| {
        let pola = schemat()["parameters"]["properties"]
            .as_object()
            .cloned()
            .unwrap_or_default();
        pola.into_iter().map(|(k, _)| k).collect()
    });
    let zle = args.as_object()?.keys().find(|k| !POLA.contains(k))?;
    Some(format!(
        "BŁĄD pole: nie ma pola `{zle}`; nic nie zrobione. Pola: {}",
        POLA.join(", ")
    ))
}

pub(crate) fn obsluz(
    args: &Value,
    kontekst: Option<&Value>,
    env: &mut Env,
    pid: u32,
    zmiany: &mut EnvZmiany,
) -> Result<String, BladW> {
    let puste = Value::Object(Map::new());
    let args = if args.is_object() { args } else { &puste };
    if let Some(blad) = nieznane_pole(args) {
        return Ok(blad);
    }
    let akcja = match args.get("akcja") {
        Some(v) if prawda(v) => tekst_py(Some(v)),
        _ => "stan".to_owned(),
    };
    if akcja == "sciezki" || akcja == "zapisz_sciezke" {
        let klucz = klucz_kontekstu(kontekst);
        let c = klient::znajdz(&klucz);
        let wynik = match c {
            Some(c) => {
                let _guard = c.lock.lock().unwrap_or_else(|e| e.into_inner());
                if akcja == "sciezki" {
                    sciezki::lista(args, Some(c.as_ref()), env)
                } else {
                    sciezki::zapisz_sciezke(args, Some(c.as_ref()), env)
                }
            }
            None => {
                if akcja == "sciezki" {
                    sciezki::lista(args, None, env)
                } else {
                    sciezki::zapisz_sciezke(args, None, env)
                }
            }
        };
        return match wynik {
            Ok(s) => Ok(s),
            Err(BladW::Sciezki(e)) => Ok(format!("BŁĄD sciezka: {e}")),
            Err(BladW::Os(msg)) => Ok(format!("BŁĄD sciezka: {msg}")),
            Err(e) => Err(e),
        };
    }
    if czas_akcji(&akcja).is_some() {
        let zm = match zapewnij_grupe(pid, env) {
            Ok(z) => z,
            Err(e) => return Ok(format!("BŁĄD komputer: {e}")),
        };
        zmiany.scal(zm);
        let klucz = klucz_kontekstu(kontekst);
        let rozmowa = rozmowa_sesji(wartosc_sesji(kontekst));
        let c = match klient::klient(&klucz, &rozmowa, env) {
            Ok(c) => c,
            Err(BladW::BrakBramki(e)) | Err(BladW::Os(e)) => {
                return Ok(format!("BŁĄD komputer: {e}"));
            }
            Err(e) => return Err(e),
        };
        let _guard = c.lock.lock().unwrap_or_else(|e| e.into_inner());
        return match strona::strona(&akcja, args, c.as_ref(), env) {
            Ok(s) => Ok(s),
            Err(BladW::Klient(e)) => {
                let powod = if !c.zyje() { c.powod_konca() } else { String::new() };
                klient::porzuc(&klucz, &c);
                let powod = if powod.is_empty() { WYLACZONY.to_owned() } else { powod };
                Ok(format!("BŁĄD komputer: {e}. {powod}"))
            }
            Err(e) => Err(e),
        };
    }
    let wynik: Value = if akcja == "stan" {
        stan(
            kontekst,
            env.get("JARVO_ROOT").is_some_and(|r| !r.is_empty()),
            |p, czas| kanal::ster(p, czas, env),
            || kanal::obudz(env),
        )?
    } else if akcja == "dziennik" {
        let n = match args.get("n") {
            None => 20,
            Some(v) => match int_not_bool(v) {
                Some(n) if n > 0 && n <= MAKS_WPISOW => n,
                _ => 20,
            },
        };
        let mut pytanie = Map::new();
        pytanie.insert("polecenie".to_owned(), Value::String("dziennik".to_owned()));
        pytanie.insert("n".to_owned(), Value::from(n));
        let odp = kanal::ster(&Value::Object(pytanie), 5.0, env)?;
        if odp.get("ok").is_some_and(prawda) {
            let mut mapa = Map::new();
            mapa.insert("ok".to_owned(), Value::Bool(true));
            mapa.insert(
                "wpisy".to_owned(),
                odp.get("wpisy").cloned().unwrap_or_else(|| Value::Array(Vec::new())),
            );
            Value::Object(mapa)
        } else {
            odp
        }
    } else if akcja == "oddaj" {
        let prosba = skroc_znaki(&split_join(&tekst_or_pusty(args.get("prosba"))), MAKS_PROSBA);
        if prosba.chars().count() < 8 {
            let mut mapa = Map::new();
            mapa.insert("ok".to_owned(), Value::Bool(false));
            mapa.insert(
                "blad".to_owned(),
                Value::String(
                    "oddaj: napisz w `prosba`, co właściciel ma zrobić w oknie Komputera (np. „kliknij Zapłać 129 zł i daj znać”)"
                        .to_owned(),
                ),
            );
            return Ok(dumps(&Value::Object(mapa), false, false, None));
        }
        let mut pytanie = Map::new();
        pytanie.insert("polecenie".to_owned(), Value::String("pauza".to_owned()));
        pytanie.insert("powod".to_owned(), Value::String(prosba));
        pytanie.insert(
            "rozmowa".to_owned(),
            Value::String(rozmowa_sesji(wartosc_sesji(kontekst))),
        );
        let odp = kanal::ster(&Value::Object(pytanie), 5.0, env)?;
        let mut wynik = stan_odp(&odp);
        if wynik.get("ok").is_some_and(prawda) {
            wynik.insert(
                "dalej".to_owned(),
                Value::String(
                    "To zadanie czeka na właściciela. Powiedz mu dokładnie, co ma zrobić (to samo, co w prośbie), zakończ swoją część albo zablokuj kartę z tym powodem. Po wznowieniu zacznij od nowego odczytu strony (patrz albo capture)."
                        .to_owned(),
                ),
            );
            let wlasciciel = matches!(
                wynik.get("kto_wstrzymal"),
                Some(Value::String(s)) if s.as_str() == "właściciel"
            );
            if wlasciciel {
                let stare = wynik.get("dalej").cloned().unwrap_or(Value::Null);
                wynik.insert(
                    "dalej".to_owned(),
                    Value::String(format!(
                        "Właściciel już wstrzymał Komputer; Twoja prośba nie nadpisała jego pauzy. {}",
                        tekst_py(Some(&stare))
                    )),
                );
            }
        }
        Value::Object(wynik)
    } else {
        let mut mapa = Map::new();
        mapa.insert("ok".to_owned(), Value::Bool(false));
        mapa.insert(
            "blad".to_owned(),
            Value::String(
                "akcja: stan, dziennik, oddaj, idz, patrz, kroki, czekaj, sciezki, zapisz_sciezke, autoryzacja albo odtworz"
                    .to_owned(),
            ),
        );
        Value::Object(mapa)
    };
    Ok(dumps(&wynik, false, false, None))
}

pub(crate) fn stan_odp(odp: &Value) -> Map<String, Value> {
    let Some(m) = odp.as_object() else {
        return Map::new();
    };
    if !m.get("ok").is_some_and(prawda) {
        return m.clone();
    }
    let drzewo = m.get("atspi").is_some_and(prawda);
    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(true));
    wynik.insert("dziala".to_owned(), Value::Bool(true));
    wynik.insert(
        "wstrzymane".to_owned(),
        Value::Bool(m.get("wstrzymane").is_some_and(prawda)),
    );
    wynik.insert("sesje".to_owned(), m.get("sesje").cloned().unwrap_or(Value::Null));
    wynik.insert("drzewo_dostepnosci".to_owned(), Value::Bool(drzewo));
    if m.get("platnosci_na_polecenie").is_some_and(prawda) {
        wynik.insert("platnosci_na_polecenie".to_owned(), Value::Bool(true));
    }
    if let Some(pauza) = m.get("pauza").filter(|v| prawda(v)) {
        let opis = pauza
            .get("opis")
            .filter(|v| prawda(v))
            .map(|v| tekst_py(Some(v)))
            .unwrap_or_default();
        wynik.insert("pauza".to_owned(), Value::String(opis));
        let flota = pauza
            .get("kto")
            .is_some_and(|v| rowne_py(v, &Value::String("flota".to_owned())));
        wynik.insert(
            "kto_wstrzymal".to_owned(),
            Value::String(
                if flota {
                    "Jarvo (czeka na właściciela)"
                } else {
                    "właściciel"
                }
                .to_owned(),
            ),
        );
    }
    if !drzewo {
        wynik.insert(
            "uwaga".to_owned(),
            Value::String(
                "drzewo dostępności nie działa: elementy tylko ze zrzutu (capture mode=som), punkty klikasz ostrożnie"
                    .to_owned(),
            ),
        );
    }
    wynik
}

fn blokuj(wiadomosc: String) -> Value {
    let mut mapa = Map::new();
    mapa.insert("action".to_owned(), Value::String("block".to_owned()));
    mapa.insert("message".to_owned(), Value::String(wiadomosc));
    Value::Object(mapa)
}

pub(crate) fn poczta_zamiast_telefonu(
    tool_name: Option<&Value>,
    args: Option<&Value>,
    session_id: Option<&Value>,
) -> Value {
    let tool = match tool_name {
        Some(Value::String(s)) => s.as_str(),
        _ => "",
    };
    if !session_id.is_some_and(prawda) || !matches!(tool, "mcp__phone__ping" | "mcp__phone__act" | "computer_use") {
        return Value::Null;
    }
    if tool.ends_with("__act") {
        let puste = Map::new();
        let a = args.and_then(Value::as_object).unwrap_or(&puste);
        let cmd_ok = a
            .get("cmd")
            .is_some_and(|v| rowne_py(v, &Value::String("open".to_owned())));
        if !cmd_ok {
            return Value::Null;
        }
        let zrodlo = match a.get("args") {
            Some(v) if prawda(v) => v.as_object().unwrap_or(a),
            _ => a,
        };
        let pakiet_ok = zrodlo
            .get("package")
            .is_some_and(|v| rowne_py(v, &Value::String("com.google.android.gm".to_owned())));
        if !pakiet_ok {
            return Value::Null;
        }
    }
    let klucz = tekst_py(session_id);
    let poczta = match klient::znajdz(&klucz) {
        Some(c) => c.dane.lock().unwrap_or_else(|e| e.into_inner()).poczta_3ds.clone(),
        None => None,
    };
    let Some((gmail, bank, termin)) = poczta else {
        return Value::Null;
    };
    if Instant::now() >= termin {
        return Value::Null;
    }
    if tool == "computer_use" {
        let puste = Map::new();
        let a = args.and_then(Value::as_object).unwrap_or(&puste);
        let okno = a.get("window_id");
        let dozwolone = match okno {
            None => true,
            Some(Value::Null) => true,
            Some(v) => rowne_py(v, &gmail) || rowne_py(v, &bank),
        };
        if !dozwolone {
            return Value::Null;
        }
        let akcja = a.get("action");
        let blokuj_teraz = matches!(
            akcja,
            Some(Value::String(s)) if s.as_str() == "capture" || s.as_str() == "list_windows"
        ) || (matches!(akcja, Some(Value::String(s)) if s.as_str() == "click")
            && a.get("coordinate").is_some_and(prawda));
        if blokuj_teraz {
            return blokuj(format!(
                "Trwa 3D Secure. Bank: okno {}, Gmail: okno {}. Przy wyborze e-mail użyj raz komputer akcja=autoryzacja w oknie banku. Po wysłaniu kodu użyj komputer akcja=patrz i kroki z element_token, bez zrzutów i klikania w punkt.",
                tekst_py(Some(&bank)),
                tekst_py(Some(&gmail))
            ));
        }
        return Value::Null;
    }
    blokuj(format!(
        "Telefon pominięty. Gmail jest w Komputerze w oknie {}. Użyj komputer akcja=patrz okno={}, po odczycie wróć do banku w oknie {}.",
        tekst_py(Some(&gmail)),
        tekst_py(Some(&gmail)),
        tekst_py(Some(&bank))
    ))
}
