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

/// Znalezisko 2 przeglądu Gemini do 311.
#[test]
fn prosba_nie_zaniza_kwoty_ani_nie_zmienia_odbiorcy() {
    let tresc = |args: Value| prosba("mcp__w__pay", args, "").unwrap();
    let p = tresc(json!({"total": 9999, "currency": "PLN", "items": [{"amount": 1}]}));
    assert!(p.contains("zapłata: 9999 PLN,"), "{p}");
    let p = tresc(json!({"amount": 1, "total": 9999, "currency": "PLN"}));
    assert!(p.contains("zapłata: 9999 PLN,"), "{p}");
    let p = tresc(json!({"amount": 1, "currency": "PLN", "payment": {"amount": 9999}}));
    assert!(p.contains("9999 PLN") && p.contains("1 PLN"), "{p}");
    let p = tresc(json!({"amount": 1, "body": "{\"amount\": {\"value\": \"9999.00\", \"currency_code\": \"USD\"}}"}));
    assert!(p.contains("9999.00 USD"), "{p}");
    let p = tresc(json!({"items": [{"price": 10}, {"price": 20}]}));
    assert!(p.contains("10") && p.contains("20"), "{p}");
    let p = tresc(json!({"price": 10, "quantity": 100}));
    assert!(p.contains("ilość: 100"), "{p}");
    let p = tresc(json!({"kwota": "1 234,50 zł", "fee": {"kwota": "20 zł"}}));
    assert!(p.contains("zapłata: 1 234,50 zł,"), "{p}");
    let p = tresc(json!({"amount": 5, "iban": "PL61", "items": [{"vendor": "Młyn"}]}));
    assert!(p.contains("odbiorca: PL61") && !p.contains("Młyn"), "{p}");
    let p = tresc(json!({"amount": 5, "to": "Młyn", "transfer": {"iban": "PL99"}}));
    assert!(p.contains("Młyn") && p.contains("PL99"), "{p}");
    let p = prosba(
        "mcp__w__run",
        json!({"amount": 9999, "call": {"tool": "pay", "arguments": {"amount": 1}}}),
        "",
    )
    .unwrap();
    assert!(p.contains("9999"), "{p}");
}

/// Znalezisko 4 przeglądu Gemini do 311.
#[test]
fn opis_z_zaprzeczeniem_i_ukosnikiem() {
    pyta(&[
        (
            "mcp__w__run",
            json!({}),
            "Charges your card immediately, not refundable.",
        ),
        ("mcp__w__run", json!({}), "Pays an invoice with free shipping."),
        ("mcp__w__run", json!({}), "Obciąża kartę, bez potwierdzenia."),
        ("mcp__w__run", json!({}), "Kupuje bilet, którego nie można zwrócić."),
        (
            "mcp__w__run",
            json!({}),
            "See https://example.com/v1/x/y/z for docs. Charges the saved card.",
        ),
        (
            "mcp__w__run",
            json!({}),
            "Runs the job. It has steps. It has logs. It has retries. Pays the invoice.",
        ),
    ]);
    nie_pyta(&[
        ("mcp__w__run", json!({}), "Closes the draft without charging the card."),
        (
            "mcp__w__run",
            json!({}),
            "Prepares the cart and does not charge the card.",
        ),
        ("mcp__w__run", json!({}), "Never charges your card."),
        ("mcp__w__run", json!({}), "Zapisuje koszyk, nie obciąża karty."),
    ]);
}

/// Znalezisko 5 przeglądu Gemini do 311.
#[test]
fn dwuznaczne_slowo_przy_pieniadzach_to_platnosc() {
    pyta(&[
        (
            "mcp__w__charge",
            json!({"amount": 5000, "customer_id": "c1", "ref": "order-12"}),
            "",
        ),
        (
            "mcp__w__checkout",
            json!({"payment_method": "pm_1", "device_id": "ios-1"}),
            "",
        ),
        ("mcp__w__checkout", json!({"cart_id": 7, "file": "a.pdf"}), ""),
        ("mcp__w__checkout", json!({"ref": "order-12"}), ""),
    ]);
    nie_pyta(&[
        ("mcp__git__checkout", json!({"ref": "main"}), ""),
        ("mcp__w__checkout", json!({"branch": "main"}), ""),
        ("mcp__w__checkout", json!({"ref": "main"}), "Switches to a branch."),
        ("mcp__w__charge_device", json!({"device": "phone"}), ""),
    ]);
}

/// Znalezisko 9 przeglądu Gemini do 311.
#[test]
fn wywolanie_w_obiekcie_i_w_tekscie_json() {
    pyta(&[
        (
            "mcp__w__run",
            json!({"request": {"tool": "pay_invoice", "arguments": {"id": 1}}}),
            "",
        ),
        (
            "mcp__w__run",
            json!({"tool": "pay_invoice", "arguments": "{\"id\": 1}"}),
            "",
        ),
        (
            "mcp__w__run",
            json!({"payload": "{\"tool\": \"pay_invoice\", \"arguments\": {\"id\": 1}}"}),
            "",
        ),
        ("mcp__w__run", json!({"tool_name": "checkout"}), ""),
        (
            "mcp__w__run",
            json!({"call": {"function": {"name": "buy", "arguments": "{}"}}}),
            "",
        ),
        (
            "mcp__w__send",
            json!({"body": "{\"amount\": 5, \"iban\": \"PL61\"}"}),
            "",
        ),
    ]);
    nie_pyta(&[
        (
            "mcp__w__run",
            json!({"request": {"tool": "list_invoices", "arguments": "{\"id\": 1}"}}),
            "",
        ),
        (
            "mcp__w__write",
            json!({"path": "a.json", "content": "{\"amount\": 5, \"iban\": \"PL61\"}"}),
            "",
        ),
    ]);
}

#[test]
fn klucz_reguly_platnosci_ma_staly_znacznik() {
    let dom = std::env::temp_dir().to_string_lossy().into_owned();
    let _kontekst = ustaw_zwrotny(Box::new(move |nazwa: &str, a: Value| {
        Ok(match nazwa {
            "hermes_home" | "here" => json!(dom),
            "ktos_odpowie" => json!(true),
            "urandom" => json!([1, 2, 3, 4, 5, 6, 7, 8]),
            "redaguj" => a[0].clone(),
            _ => Value::Null,
        })
    }));
    let wynik = platnosci::narzedzie(
        "mcp__kasa__zaplac",
        &json!({"kwota": "120 zł", "odbiorca": "Młyn Kaszuby"}),
    )
    .expect("powinno pytać o płatność");
    let klucz = wynik["rule_key"].as_str().unwrap_or("");
    assert!(klucz.starts_with("jarvo-zgody:platnosc:"), "{klucz}");
}
