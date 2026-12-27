//! Decyzje o bramce zgód Hermesa: czy zapyta strażnika smart albo człowieka, czy nie rozbierze polecenia i ile może
//! trwać AppleScript. Obiekty Hermesa zostają w Pythonie, który podaje fakty przez wywołania zwrotne. Każdy fakt
//! jest pobierany dopiero wtedy, gdy zależy od niego decyzja, w kolejności sprawdzeń Hermesa.

use serde_json::Value;

use crate::{ile, tekst, wywolaj};

/// AppleScript potrafi wisieć do limitu narzędzia, a dopisek właściciela dochodzi dopiero po jego końcu.
const OSASCRIPT_S: i64 = 30;

fn pobierz(nazwa: &str) -> Value {
    wywolaj(nazwa, Value::Array(Vec::new()))
}

fn logiczna(nazwa: &str, wartosc: &Value) -> Result<bool, String> {
    wartosc
        .as_bool()
        .ok_or_else(|| format!("{nazwa}: oczekiwano wartości logicznej"))
}

fn fakt(nazwa: &str) -> Result<bool, String> {
    logiczna(nazwa, &pobierz(nazwa))
}

fn smart(tryb: &Value, yolo: impl FnOnce() -> Result<bool, String>) -> Result<bool, String> {
    Ok(tryb == "smart" && !yolo()?)
}

/// Kolejne reguły Hermesa odczytujemy tylko do pierwszej rozstrzygającej.
fn wzorzec_terminala(
    reguly: impl IntoIterator<Item = Result<bool, String>>,
    wykrycie: impl FnOnce() -> Result<(bool, Value, Value), String>,
) -> Result<Option<(Value, Value)>, String> {
    for rozstrzyga in reguly {
        if rozstrzyga? {
            return Ok(None);
        }
    }
    let (groznie, klucz, opis) = wykrycie()?;
    Ok(groznie.then_some((klucz, opis)))
}

fn nieczytelne(opisy: &[Value], mut rozpoznane: impl Iterator<Item = Value>) -> bool {
    rozpoznane.any(|opis| opisy.contains(&opis))
}

/// Poza CLI bezpośrednio pytają tylko brama i panel. `execute_code` ma dodatkową blokadę bez człowieka.
fn jest_kogo_pytac(kod: bool, (cli, brama, pyta): (bool, bool, bool), bez_czlowieka: bool) -> bool {
    if kod {
        !bez_czlowieka && (brama || pyta)
    } else {
        cli || brama || pyta
    }
}

fn pytanie(sesja: Value, klucz: Value, opis: Value, nasza: bool, zatwierdzone: bool) -> Option<Vec<Value>> {
    // Zgoda wtyczki nie zwalnia z oceny kolejnego wywołania. Zgoda człowieka zwalnia.
    (!zatwierdzone || nasza).then(|| vec![sesja, klucz, opis])
}

/// Zgoda na ten klucz: klucz sesji, czy dała ją wtyczka i czy Hermes ją pamięta.
fn zgoda(klucz: &Value) -> Result<(Value, bool, bool), String> {
    serde_json::from_value(wywolaj("zgoda", Value::Array(vec![klucz.clone()]))).map_err(|e| format!("zgoda: {e}"))
}

/// `[klucz sesji, klucz wzorca, opis]`, gdy Hermes nie zapyta o to wywołanie tylko dlatego, że wcześniejszą zgodę na ten
/// wzorzec dała w tej sesji wtyczka, a nie człowiek. Działa w każdym trybie Hermesa.
fn zgoda_wtyczki(narzedzie: &str) -> Result<Option<Vec<Value>>, String> {
    let (klucz, opis) = if narzedzie == "execute_code" {
        (Value::from("execute_code"), pobierz("opis_kodu"))
    } else {
        let (groznie, klucz, opis): (bool, Value, Value) =
            serde_json::from_value(pobierz("grozne")).map_err(|e| format!("grozne: {e}"))?;
        if !groznie {
            return Ok(None);
        }
        (klucz, opis)
    };
    let (sesja, nasza, zatwierdzone) = zgoda(&klucz)?;
    Ok((nasza && zatwierdzone).then(|| vec![sesja, klucz, opis]))
}

/// `[klucz sesji, klucz wzorca, opis]`, gdy Hermes odda wywołanie strażnikowi smart; `None`, gdy rozstrzygnie sam.
/// `zgoda:<narzędzie>` pyta tylko o zgodę wtyczki (`zgoda_wtyczki`).
fn zapyta(narzedzie: &str) -> Result<Option<Vec<Value>>, String> {
    if let Some(narzedzie) = narzedzie.strip_prefix("zgoda:") {
        return zgoda_wtyczki(narzedzie);
    }
    if !smart(&pobierz("tryb"), || fakt("yolo"))? {
        return Ok(None);
    }
    let obecnosc = serde_json::from_value(pobierz("obecnosc")).map_err(|e| format!("obecnosc: {e}"))?;
    let kod = narzedzie == "execute_code";
    if !jest_kogo_pytac(kod, obecnosc, kod && fakt("bez_czlowieka")?) {
        return Ok(None);
    }
    let (klucz, opis) = if kod {
        (Value::from("execute_code"), pobierz("opis_kodu"))
    } else {
        let reguly = ["twarde", "zakazane", "na_stale"].into_iter().map(fakt);
        let Some(wzorzec) = wzorzec_terminala(reguly, || {
            serde_json::from_value(pobierz("grozne")).map_err(|e| format!("grozne: {e}"))
        })?
        else {
            return Ok(None);
        };
        wzorzec
    };
    let (sesja, nasza, zatwierdzone) = zgoda(&klucz)?;
    Ok(pytanie(sesja, klucz, opis, nasza, zatwierdzone))
}

fn osascript(polecenie: &str, tlo: bool) -> bool {
    !tlo && polecenie.contains("osascript")
}

/// Limit czasu AppleScript: żądany, ale najwyżej `OSASCRIPT_S`; bez żądania `OSASCRIPT_S`.
fn limit_osascript(zadany: &Value) -> Result<Value, String> {
    match zadany {
        Value::Null => Ok(OSASCRIPT_S.into()),
        // Liczba całkowita Pythona spoza i64 rozstrzyga się samym znakiem.
        Value::Number(n) => Ok(match n.as_i64() {
            Some(s) => s.min(OSASCRIPT_S).into(),
            None if n.to_string().starts_with('-') => zadany.clone(),
            None => OSASCRIPT_S.into(),
        }),
        _ => Err("limit_osascript: argument musi być liczbą całkowitą albo null".to_owned()),
    }
}

pub(super) fn dyspozytor(nazwa: &str, argumenty: &[Value]) -> Result<Value, String> {
    match nazwa {
        "bramka.nieczytelne" => {
            ile(argumenty, 1, nazwa)?;
            let opisy = argumenty[0]
                .as_array()
                .ok_or_else(|| format!("{nazwa}: argument musi być listą"))?;
            Ok(nieczytelne(opisy, ["opis_twardej", "opis_groznego"].into_iter().map(pobierz)).into())
        }
        "bramka.zapyta" => {
            ile(argumenty, 1, nazwa)?;
            Ok(zapyta(tekst(argumenty, 0, nazwa)?)?.map_or(Value::Null, Value::Array))
        }
        "bramka.limit_osascript" => {
            ile(argumenty, 2, nazwa)?;
            if osascript(tekst(argumenty, 0, nazwa)?, logiczna("tlo", &argumenty[1])?) {
                limit_osascript(&pobierz("timeout"))
            } else {
                Ok(Value::Null)
            }
        }
        _ => Err(format!("nieznana operacja: {nazwa}")),
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn tylko_smart_bez_rozstrzygajacej_reguly() {
        for tryb in ["manual", "off"] {
            assert!(!smart(&json!(tryb), || panic!("tryb wyklucza smart")).unwrap());
        }
        assert!(!smart(&json!("smart"), || Ok(true)).unwrap());
        assert!(smart(&json!("smart"), || Ok(false)).unwrap());
        for i in 0..3 {
            let reguly = (0..3).map(|j| Ok(i == j));
            assert_eq!(wzorzec_terminala(reguly, || panic!("reguła")).unwrap(), None);
        }
        let zwykle = || Ok((false, Value::Null, Value::Null));
        assert_eq!(wzorzec_terminala([], zwykle).unwrap(), None);
        let grozne = || Ok((true, json!("recursive delete"), json!("kasowanie")));
        assert_eq!(
            wzorzec_terminala([Ok(false), Ok(false), Ok(false)], grozne).unwrap(),
            Some((json!("recursive delete"), json!("kasowanie")))
        );
    }

    #[test]
    fn terminal_i_kod_wymagaja_obecnosci() {
        for (obecnosc, terminal, kod) in [
            ((false, false, false), false, false),
            ((true, false, false), true, false),
            ((false, true, false), true, true),
            ((false, false, true), true, true),
        ] {
            assert_eq!(jest_kogo_pytac(false, obecnosc, false), terminal);
            assert_eq!(jest_kogo_pytac(true, obecnosc, false), kod);
            assert!(!jest_kogo_pytac(true, obecnosc, true));
        }
    }

    #[test]
    fn tylko_zgoda_czlowieka_zwalnia_z_ponownej_oceny() {
        let decyzja = |nasza, zgoda| {
            pytanie(
                json!("panel"),
                json!("recursive delete"),
                json!("recursive delete"),
                nasza,
                zgoda,
            )
        };
        let prosba = Some(vec![
            json!("panel"),
            json!("recursive delete"),
            json!("recursive delete"),
        ]);
        assert_eq!(decyzja(false, false), prosba);
        assert_eq!(decyzja(true, true), prosba);
        assert_eq!(decyzja(false, true), None);
    }

    /// Neon, cały kod (zgody 4): po zgodzie wtyczki Hermes już nie zapyta, więc w trybie z pytaniem musi zapytać wtyczka.
    #[test]
    fn zgoda_wtyczki_widoczna_takze_poza_trybem_smart() {
        let odpowiedz = |narzedzie: &str, grozne: bool, nasza: bool, zgoda: bool| {
            let _k = crate::ustaw_zwrotny(Box::new(move |nazwa: &str, a: Value| {
                Ok(match nazwa {
                    "tryb" => json!("manual"),
                    "opis_kodu" => json!("opis kodu"),
                    "grozne" => json!([grozne, "recursive delete", "kasowanie"]),
                    "zgoda" => {
                        assert!(["execute_code", "recursive delete"].contains(&a[0].as_str().unwrap()));
                        json!(["panel", nasza, zgoda])
                    }
                    _ => panic!("zbędne pytanie: {nazwa}"),
                })
            }));
            dyspozytor("bramka.zapyta", &[json!(narzedzie)]).unwrap()
        };
        let kod = "zgoda:execute_code";
        assert_eq!(
            odpowiedz(kod, false, true, true),
            json!(["panel", "execute_code", "opis kodu"])
        );
        let terminal = "zgoda:terminal";
        assert_eq!(
            odpowiedz(terminal, true, true, true),
            json!(["panel", "recursive delete", "kasowanie"])
        );
        assert_eq!(odpowiedz(terminal, false, true, true), Value::Null);
        // Bez zgody Hermes zapyta sam, a zgoda człowieka zwalnia.
        for (nasza, zgoda) in [(false, false), (false, true), (true, false)] {
            assert_eq!(odpowiedz(kod, false, nasza, zgoda), Value::Null);
            assert_eq!(odpowiedz(terminal, true, nasza, zgoda), Value::Null);
        }
    }

    #[test]
    fn nieczytelne_polecenie_z_obu_parserow() {
        let opisy = [
            json!("command parser limit exceeded"),
            json!("command parser limit or malformed executable payload"),
        ];
        assert!(nieczytelne(&opisy, [opisy[0].clone()].into_iter()));
        assert!(nieczytelne(&opisy, [Value::Null, opisy[1].clone()].into_iter()));
        assert!(!nieczytelne(
            &opisy,
            [Value::Null, json!("recursive delete")].into_iter()
        ));
    }

    #[test]
    fn applescript_najwyzej_30_s_poza_tlem() {
        let osa = r#"ssh mac 'osascript -e "tell application \"Finder\""' "#;
        assert!(osascript(osa, false));
        for (zadany, limit) in [(Value::Null, 30), (json!(120), 30), (json!(10), 10)] {
            assert_eq!(limit_osascript(&zadany).unwrap(), limit);
        }
        assert!(!osascript(osa, true));
        assert!(!osascript("ffmpeg -i a.mp4 b.mp4", false));
        assert!(!osascript("ls", false));
    }
}
