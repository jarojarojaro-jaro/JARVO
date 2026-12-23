//! Odmowy modelu zwykłym zdaniem. Teksty błędów mają kształt z klienta Hermesa (`Error code: … - {…}`).

use super::*;

fn odmowa(surowy: &str, powod: &str, dostawca: &str) -> (String, String, String) {
    let b = blad_modelu(surowy, powod, dostawca, "", "").unwrap_or_else(|| panic!("brak komunikatu: {surowy}"));
    let pole = |nazwa: &str| b[nazwa].as_str().unwrap_or("").to_owned();
    (pole("kod"), pole("komunikat"), pole("komunikat_en"))
}

#[test]
fn odmowa_dostawcy_mowi_co_sie_stalo_i_co_zrobic() {
    for (surowy, powod, dostawca, kod, pl, en) in [
        (
            "Error code: 429 - {'error': {'message': 'Rate limit reached'}}",
            "",
            "openrouter",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "",
            "rate_limited",
            "deepseek",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "Error code: 429 - {'error': {'code': 'insufficient_quota'}}",
            "",
            "openai-api",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 402 - {'error': {'message': 'Payment Required'}}",
            "",
            "openrouter",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 412 - {'error': {'message': 'Account x is suspended, possibly due to reaching the monthly spending limit'}}",
            "",
            "custom",
            "model",
            "Dostawca modelu",
            "The model provider",
        ),
        (
            "Error code: 401 - {'error': {'message': 'Incorrect API key provided'}}",
            "",
            "anthropic-api",
            "klucz",
            "klucz API jest zły",
            "API key is wrong",
        ),
        (
            "Error code: 503 - overloaded",
            "",
            "gemini",
            "awaria_modelu",
            "awaria po stronie dostawcy",
            "outage",
        ),
        (
            "Connection error.",
            "",
            "openrouter",
            "siec_modelu",
            "Sprawdź internet",
            "internet connection",
        ),
    ] {
        let (k, p, e) = odmowa(surowy, powod, dostawca);
        assert_eq!(k, kod, "{surowy}");
        assert!(p.contains(pl) && p.contains("Ponów"), "{surowy}: {p}");
        assert!(e.contains(en) && e.contains("Retry"), "{surowy}: {e}");
    }
}

#[test]
fn model_na_tym_komputerze_i_konto_z_logowaniem_maja_swoje_komunikaty() {
    assert_eq!(odmowa("Connection refused", "", "local-ai").0, "lokalny_serwer");
    assert_eq!(
        odmowa("Error code: 401 - not authenticated", "", "openai-codex").0,
        "brak_logowania"
    );
    assert!(blad_modelu("list index out of range", "", "openrouter", "", "").is_none());
}
