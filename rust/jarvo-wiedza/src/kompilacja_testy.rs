//! Kompilacja od szkicu do notatki z atrapą modelu: skarbiec w katalogu tymczasowym, bez Hermesa.
use std::cell::RefCell;

use serde_json::{Map, Value, json};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::testowe::Katalog;
use jarvo_skarbiec::skarbiec::{Skarbiec, sklej};

use super::{SYSTEM, kompiluj};

fn skarbiec() -> (Katalog, Skarbiec) {
    let kat = Katalog::nowy();
    let (root, stan) = (kat.sciezka().join("knowledge"), kat.sciezka().join("state"));
    std::fs::create_dir_all(&root).unwrap();
    std::fs::create_dir_all(&stan).unwrap();
    let sk = Skarbiec::nowy(&root, &stan).unwrap();
    (kat, sk)
}

fn szkic(sk: &Skarbiec, tytul: &str, tresc: &str) {
    let args =
        json!({"typ": "fakt", "tytul": tytul, "tresc": tresc, "zrodlo": "rozmowa z właścicielem", "agent": "jarvo"});
    crate::zapisy::zapisz_szkic(sk, &args).unwrap();
}

/// Uruchamia kompilację; `odpowiedz(user)` to wynik modelu dla szkicu, reszta pytań dostaje pusty obiekt.
fn kompilacja(sk: &Skarbiec, odpowiedz: &dyn Fn(&str) -> Value) -> (Map<String, Value>, Vec<String>) {
    let pytania = RefCell::new(Vec::new());
    let jedno = |a: &Value| -> Value {
        let (system, user) = (a[0].as_str().unwrap_or(""), a[1].as_str().unwrap_or(""));
        if system.starts_with(&SYSTEM[..40]) {
            pytania.borrow_mut().push(user.to_owned());
            Value::String(json!({"wyniki": [odpowiedz(user)]}).to_string())
        } else {
            Value::String("{}".to_owned())
        }
    };
    let hermes = |operacja: &str, args: Value| -> Result<Value, Blad> {
        Ok(match operacja {
            "model" => jedno(&args),
            "modele" => Value::Array(
                args[0]
                    .as_array()
                    .map(|l| l.iter().map(&jedno).collect())
                    .unwrap_or_default(),
            ),
            _ => Value::Null,
        })
    };
    let raport = kompiluj(sk, &json!({}), &hermes).unwrap();
    (raport.as_object().cloned().unwrap(), pytania.into_inner())
}

#[test]
fn drugi_szkic_o_tym_samym_temacie_w_jednej_fali_pyta_model_od_nowa() {
    let (_kat, sk) = skarbiec();
    let temat = "tematy/torty";
    let fm = json!({"typ": "temat", "sekcje": true, "status": "aktualna", "utworzono": "2026-12-01", "zmieniono": "2026-12-01"});
    let tresc = "# Torty\n\n**Zamówienia i terminy tortów.**\n\n## Stan teraz\n\n## Dziennik\n";
    sk.zapisz_plik(temat, &sklej(fm.as_object().unwrap(), tresc)).unwrap();
    // właściciel zmienił zdanie dwie minuty później: oba szkice czekają na tę samą kompilację
    szkic(&sk, "Termin tortów", "Torty urodzinowe zamawia się 3 dni wcześniej.");
    szkic(
        &sk,
        "Termin tortów zmiana",
        "Torty urodzinowe zamawia się 5 dni wcześniej.",
    );
    let (raport, pytania) = kompilacja(&sk, &|user| {
        let dni = if user.contains("5 dni") { "5" } else { "3" };
        json!({"decyzja": "temat", "sciezka": temat, "powod": "test",
               "wpisy": [{"sekcja": "stan", "tekst": format!("Torty urodzinowe zamawia się {dni} dni wcześniej.")}]})
    });
    assert_eq!(raport.get("ponowione"), Some(&json!(1)), "{raport:?}");
    // przy drugim pytaniu model widzi już wpis pierwszego szkicu, więc może go zastąpić
    let ostatnie = pytania.last().unwrap();
    assert!(
        pytania.len() == 3 && ostatnie.contains("5 dni") && ostatnie.contains("3 dni wcześniej"),
        "{pytania:?}"
    );
}
