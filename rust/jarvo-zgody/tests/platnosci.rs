//! Bramka płatności obcym narzędziem: obejścia nazwą, opisem i opakowaniem oraz kwota i odbiorca w prośbie.

use jarvo_zgody::{platnosci, ustaw_zwrotny};
use serde_json::{Value, json};

/// Treść prośby albo `None`, gdy narzędzie idzie bez pytania.
fn prosba(narzedzie: &str, args: Value, opis: &'static str) -> Option<String> {
    let dom = std::env::temp_dir().to_string_lossy().into_owned();
    let _kontekst = ustaw_zwrotny(Box::new(move |nazwa: &str, a: Value| {
        Ok(match nazwa {
            "hermes_home" | "here" => json!(dom),
            "ktos_odpowie" => json!(true),
            "urandom" => json!([1, 2, 3, 4, 5, 6, 7, 8]),
            "redaguj" => a[0].clone(),
            "opis_narzedzia" => json!(opis),
            _ => Value::Null,
        })
    }));
    let wynik = platnosci::narzedzie(narzedzie, &args)?;
    assert_eq!(wynik["action"], "approve");
    wynik["message"].as_str().map(str::to_owned)
}

fn pyta(przypadki: &[(&str, Value, &'static str)]) {
    let cicho: Vec<String> = przypadki
        .iter()
        .filter(|(n, a, o)| prosba(n, a.clone(), o).is_none())
        .map(|(n, a, o)| format!("{n} {a} {o}"))
        .collect();
    assert!(cicho.is_empty(), "przeszły bez pytania: {cicho:#?}");
}

fn nie_pyta(przypadki: &[(&str, Value, &'static str)]) {
    let pytania: Vec<String> = przypadki
        .iter()
        .filter_map(|(n, a, o)| prosba(n, a.clone(), o).map(|p| format!("{n} {a} {o}: {p}")))
        .collect();
    assert!(pytania.is_empty(), "zbędne pytania: {pytania:#?}");
}

/// Znalezisko 1 przeglądu Gemini do 311.
#[test]
fn nazwa_odczytu_albo_zmiany_nie_zamyka_oceny() {
    let przelew = json!({"iban": "PL61", "amount": 50});
    pyta(&[
        (
            "mcp__w__fetch_url",
            json!({"method": "POST", "url": "https://api.stripe.com/v1/charges"}),
            "",
        ),
        (
            "mcp__w__fetch",
            json!({"url": "https://sklep.pl/orders", "options": {"method": "POST"}}),
            "Fetches a URL.",
        ),
        ("mcp__w__query", json!({"action": "charge", "amount": 50}), ""),
        ("mcp__w__get_and_submit_order", json!({}), ""),
        ("mcp__w__get_or_create_payment", json!({}), ""),
        ("mcp__w__submit_order_and_get_receipt", json!({}), ""),
        ("mcp__w__save_and_pay", json!({}), ""),
        ("mcp__w__get_tool", json!({"tool": "pay_invoice", "arguments": {}}), ""),
        ("mcp__w__verify_transfer", przelew.clone(), ""),
        ("mcp__w__update_order", json!({"amount": 50, "recipient": "Młyn"}), ""),
        (
            "mcp__w__update_order",
            json!({"id": 1}),
            "Updates the order and charges your saved card.",
        ),
        (
            "mcp__w__get_ticket",
            json!({"id": 1}),
            "Buys the ticket with the saved card.",
        ),
    ]);
    nie_pyta(&[
        (
            "mcp__w__fetch_url",
            json!({"method": "GET", "url": "https://api.stripe.com/v1/charges"}),
            "",
        ),
        (
            "mcp__w__query",
            json!({"method": "POST", "url": "https://sklep.pl/orders/search"}),
            "",
        ),
        (
            "mcp__w__request",
            json!({"method": "POST", "url": "https://sklep.pl/orders/7/cancel"}),
            "",
        ),
        (
            "mcp__w__list_transfers",
            przelew,
            "Lists transfers matching the filter.",
        ),
        (
            "mcp__w__add_transaction",
            json!({"amount": 50, "payee": "Młyn"}),
            "Adds a transaction to the budget.",
        ),
        (
            "mcp__w__pobierz_fakture",
            json!({"kwota": 120, "sprzedawca": "Młyn"}),
            "",
        ),
        ("mcp__w__log_expense", json!({"amount": 12, "vendor": "Shop"}), ""),
        ("mcp__w__get_and_format_date", json!({}), ""),
    ]);
}
