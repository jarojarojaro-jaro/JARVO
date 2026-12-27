use jarvo_zgody::dyspozytor;
use serde_json::json;

const PRACA: &[&str] = &["user", "assistant", "tool"];

fn kontynuuj(role: &[&str], tresc: Option<&str>, powod: &str) -> bool {
    let stan = json!({"role": role, "content": tresc, "finish_reason": powod, "tool_calls": false});
    dyspozytor("kontynuuj", &[stan]).unwrap().as_bool().unwrap()
}

#[test]
fn samo_rozumowanie_po_narzedziu_nie_konczy_pracy() {
    assert!(kontynuuj(PRACA, None, "stop"));
}

#[test]
fn rozmowe_odpowiedz_i_limit_dlugosci_obsluguje_hermes() {
    assert!(!kontynuuj(&["user"], None, "stop"));
    assert!(!kontynuuj(PRACA, Some("Gotowe."), "stop"));
    assert!(!kontynuuj(PRACA, None, "length"));
}
