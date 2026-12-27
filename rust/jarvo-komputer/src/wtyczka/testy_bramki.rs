//! Co wtyczka pokazuje modelowi: schemat kroków paczki i drzewo elementów bez danych karty.

use std::collections::BTreeSet;

use serde_json::json;

use super::migawka::drzewo;
use super::stale::krok_schemat;
use crate::sterownik::KROKI_PACZKI;

/// 12.12 Jarvo na GLM 5.3 Flash wysłał 40 razy `"kroki": [{}]`, bo element listy miał tylko `{"type": "object"}`:
/// krok ma co najmniej jedno pole, a schemat nazywa każde działanie, które przyjmuje paczka sterownika.
#[test]
fn schemat_krokow_nazywa_kazde_dzialanie_paczki() {
    let krok = krok_schemat();
    assert_eq!(krok["minProperties"], 1);
    assert_eq!(krok["additionalProperties"], true);
    let pola = krok["properties"].as_object().unwrap();
    let nazwane: BTreeSet<&str> = pola.keys().map(String::as_str).collect();
    let przyjmowane: BTreeSet<&str> = KROKI_PACZKI.iter().copied().chain(["wait_for"]).collect();
    assert_eq!(nazwane, przyjmowane);
    for (nazwa, pole) in pola {
        assert_eq!(pole["type"], "object", "{nazwa}");
        assert!(pole["description"].as_str().is_some_and(|o| !o.is_empty()), "{nazwa}");
    }
}

/// 12.12 Jarvo przepisał do rozmowy CVC z migawki: numer, ważność i CVC karty pokazują się jako wpisane, bez wartości.
#[test]
fn drzewo_ukrywa_wartosci_pol_karty() {
    let linie = drzewo(&json!([
        {"element_index": 1, "role": "entry", "label": "Numer karty", "value": "4242 4242 4242 4242"},
        {"element_index": 2, "role": "entry", "label": "Kod bezpieczeństwa", "value": "091"},
        {"element_index": 3, "role": "entry", "label": "Data ważności", "value": "12 / 31"},
        {"element_index": 4, "role": "entry", "label": "Imię i nazwisko", "value": "JAREK JAROSZ"},
        {"element_index": 5, "role": "entry", "label": "CID", "value": "1214"}
    ]))
    .unwrap();
    assert_eq!(linie.len(), 5);
    for i in [0, 1, 2, 4] {
        assert!(linie[i].contains("•••• (wpisane)"), "{}", linie[i]);
    }
    let razem = linie.join("\n");
    for wartosc in ["4242", "091", "12 / 31", "1214"] {
        assert!(!razem.contains(wartosc), "{wartosc}: {razem}");
    }
    assert!(linie[3].ends_with("= „JAREK JAROSZ”"), "{}", linie[3]);
}
