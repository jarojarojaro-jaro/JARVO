//! Test różnicowy porcji Hermesa: porównuje funkcje Rusta z wynikami Pythona zapisanymi w pliku JSONL.
//! Plik wskazuje `JARVO_PORCJA_HERMESA`; gdy zmiennej nie ma, używany jest mały zbiór przypadków krawędziowych
//! na danych sztucznych. Test wypisuje tylko numery wierszy różnic i podsumowanie liczb, bez treści danych.

use std::fs;
use std::path::Path;

use serde_json::{Value, json};

const KOMIT_HERMESA: &str = "a6a705983d77be85fa50121eb5f7768f4f6c321d";
const NIEUDANA_TURA_1: &str =
    "Your request was not processed. Send it again if you still want me to carry it out.";
const NIEUDANA_TURA_2: &str =
    "This turn did not complete. Some actions may already have run; verify their effects before resending.";

#[test]
fn porcja_hermesa_roznicowy() {
    let przypadki = match std::env::var_os("JARVO_PORCJA_HERMESA").filter(|v| !v.as_os_str().is_empty()) {
        Some(sciezka) => wczytaj_plik(Path::new(&sciezka)),
        None => przypadki_wbudowane()
            .into_iter()
            .enumerate()
            .map(|(indeks, przypadek)| (indeks + 1, przypadek))
            .collect(),
    };
    sprawdz(przypadki);
}

#[test]
fn pin_hermesa() {
    const MANIFEST: &str = include_str!("../../../vendor/natywne.yaml");
    let mut w_sekcji_hermesa = false;
    let mut commit = None;
    for linia in MANIFEST.lines() {
        if let Some(pierwszy) = linia.chars().next() {
            if !pierwszy.is_whitespace() {
                w_sekcji_hermesa = linia.trim_end() == "hermes:";
                continue;
            }
        }
        if w_sekcji_hermesa {
            if let Some(wartosc) = linia.trim_start().strip_prefix("commit:") {
                commit = Some(wartosc.trim().to_owned());
                break;
            }
        }
    }
    assert_eq!(
        commit.as_deref(),
        Some(KOMIT_HERMESA),
        "vendor/natywne.yaml: Hermes musi być przypięty do commitu {KOMIT_HERMESA}"
    );
}

fn sprawdz(przypadki: Vec<(usize, Value)>) {
    let liczba = przypadki.len();
    let mut roznice = Vec::new();
    for (numer, przypadek) in przypadki {
        if !porownaj(przypadek) {
            roznice.push(numer);
        }
    }
    for numer in &roznice {
        println!("wiersz {numer}: różnica");
    }
    println!("przypadki: {liczba}, różnice: {}", roznice.len());
    assert!(liczba > 0, "brak przypadków do porównania");
    assert!(
        roznice.is_empty(),
        "wiersze różnic: {roznice:?}; przypadki: {liczba}, różnice: {}",
        roznice.len()
    );
}

fn wczytaj_plik(sciezka: &Path) -> Vec<(usize, Value)> {
    let tekst = fs::read_to_string(sciezka)
        .unwrap_or_else(|_| panic!("nie można odczytać pliku z JARVO_PORCJA_HERMESA"));
    let mut przypadki = Vec::new();
    for (indeks, linia) in tekst.lines().enumerate() {
        if linia.trim().is_empty() {
            continue;
        }
        let wartosc = serde_json::from_str::<Value>(linia).unwrap_or(Value::Null);
        przypadki.push((indeks + 1, wartosc));
    }
    przypadki
}

fn porownaj(przypadek: Value) -> bool {
    let Value::Object(mapa) = przypadek else {
        return false;
    };
    let Some(Value::String(typ)) = mapa.get("typ") else {
        return false;
    };
    let Some(dane) = mapa.get("dane") else {
        return false;
    };
    let Some(oczekiwane) = mapa.get("oczekiwane") else {
        return false;
    };
    match typ.as_str() {
        "utajnij" => {
            let Value::String(tekst) = dane else {
                return false;
            };
            let Value::String(oczek) = oczekiwane else {
                return false;
            };
            crate::redakcja::utajnij(tekst).as_str() == oczek.as_str()
        }
        "utajnij_krok" => {
            let Value::String(tekst) = dane else {
                return false;
            };
            let Value::String(oczek) = oczekiwane else {
                return false;
            };
            crate::redakcja::utajnij_krok(tekst).as_str() == oczek.as_str()
        }
        "poufny_krok" => {
            let Value::String(tekst) = dane else {
                return false;
            };
            let Value::Bool(oczek) = oczekiwane else {
                return false;
            };
            crate::redakcja::poufny_krok(tekst) == *oczek
        }
        "projektuj" => {
            let Value::Array(wiersze) = dane else {
                return false;
            };
            let wynik = Value::Array(crate::czytnik::projektuj(wiersze.to_vec()));
            rowne_json(&wynik, oczekiwane)
        }
        _ => false,
    }
}

fn rowne_json(a: &Value, b: &Value) -> bool {
    match (serde_json::to_string(a), serde_json::to_string(b)) {
        (Ok(a), Ok(b)) => a == b,
        _ => false,
    }
}

fn przypadek(typ: &str, dane: Value, oczekiwane: Value) -> Value {
    json!({"typ": typ, "dane": dane, "oczekiwane": oczekiwane})
}

fn przypadki_wbudowane() -> Vec<Value> {
    let tekst_unicode = "Cześć, żółć! 😀 e\u{0301}";
    let wiadomosc = json!({"role": "user", "content": tekst_unicode});
    let tresc_1 = format!("  {NIEUDANA_TURA_1}\n");
    let nieudana = json!({"role": "assistant", "content": tresc_1.clone()});
    let nieudana_oczek = json!({
        "role": "assistant",
        "content": tresc_1,
        "display_kind": "failed_turn"
    });
    let streszczenie = json!({"role": "user", "content": "[CONTEXT SUMMARY]: skrót"});
    let streszczenie_oczek = json!({
        "role": "user",
        "content": "[CONTEXT SUMMARY]: skrót",
        "display_kind": "hidden"
    });
    let oznaczone = json!({
        "role": "assistant",
        "content": NIEUDANA_TURA_1,
        "display_kind": "x"
    });
    let tresc_2 = format!("  {NIEUDANA_TURA_2}\n");
    let druga = json!({"role": "assistant", "content": tresc_2.clone()});
    let druga_oczek = json!({
        "role": "assistant",
        "content": tresc_2,
        "display_kind": "failed_turn"
    });
    vec![
        przypadek("utajnij", json!(""), json!("")),
        przypadek("utajnij", json!(tekst_unicode), json!(tekst_unicode)),
        przypadek(
            "utajnij",
            json!("-----BEGIN PRIVATE KEY-----\nAAAA\n-----END PRIVATE KEY-----"),
            json!("[REDACTED PRIVATE KEY]"),
        ),
        przypadek(
            "utajnij",
            json!("klucz pk_live_AAAAAAAAAAAAAAAAAAAAAAAA"),
            json!("klucz [ukryte]"),
        ),
        przypadek(
            "utajnij",
            json!("karta 4111 1111 1111 1111 koniec"),
            json!("karta [ukryte] koniec"),
        ),
        przypadek(
            "utajnij",
            json!("numer 4111 1111 1111 1112"),
            json!("numer 4111 1111 1111 1112"),
        ),
        przypadek(
            "utajnij",
            json!("numer 12345678901234567890"),
            json!("numer 12345678901234567890"),
        ),
        przypadek(
            "utajnij_krok",
            json!("Bearer abcdefgh1234"),
            json!("Bearer [ukryte]"),
        ),
        przypadek(
            "utajnij_krok",
            json!("https://user:haslo123@example.com"),
            json!("https://user:[ukryte]@example.com"),
        ),
        przypadek(
            "utajnij_krok",
            json!("max_tokens: 4096"),
            json!("max_tokens: 4096"),
        ),
        przypadek("poufny_krok", json!("cat ~/.ssh/id_rsa"), json!(true)),
        przypadek("poufny_krok", json!("cat ~/.ssh/config"), json!(false)),
        przypadek("poufny_krok", json!("cat ~/.ssh/id_ed25519.pub"), json!(false)),
        przypadek("poufny_krok", json!("open /home/jaro/.env"), json!(true)),
        przypadek("poufny_krok", json!("state.db-wal"), json!(true)),
        przypadek("poufny_krok", json!("/proc/123/environ"), json!(true)),
        przypadek("poufny_krok", json!("echo Cześć"), json!(false)),
        przypadek("projektuj", json!([wiadomosc.clone()]), json!([wiadomosc])),
        przypadek("projektuj", json!([nieudana]), json!([nieudana_oczek])),
        przypadek("projektuj", json!([streszczenie]), json!([streszczenie_oczek])),
        przypadek("projektuj", json!([oznaczone.clone()]), json!([oznaczone])),
        przypadek(
            "projektuj",
            json!([
                {"role": "user", "content": "Cześć"},
                druga
            ]),
            json!([
                {"role": "user", "content": "Cześć"},
                druga_oczek
            ]),
        ),
    ]
}
