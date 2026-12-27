//! Bramka płatności obcym narzędziem: obejścia nazwą, opisem i opakowaniem oraz kwota i odbiorca w prośbie.

use crate::{platnosci, ustaw_zwrotny};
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
    assert!(p.contains("100 × 10 = 1000"), "{p}");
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

#[test]
fn niejednoznaczna_suma_nie_ukrywa_pozycji_w_tej_samej_walucie() {
    for args in [
        json!({"total": "1,500", "currency": "PLN", "items": [{"price": 10}]}),
        json!({"suma": "1,500", "waluta": "PLN", "pozycje": [{"cena": 10}]}),
    ] {
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains("1,500 PLN (10 PLN)"), "{p}");
    }
}

/// Przegląd 320, Helium 1: mniejsza liczba w mocniejszej walucie i pozycje droższe niż podana suma.
#[test]
fn inna_waluta_i_pozycje_ponad_suma_stoja_w_prosbie() {
    let tresc = |args: &Value| prosba("mcp__w__pay", args.clone(), "").unwrap();
    for (args, kwoty) in [
        (
            json!({"amount": 100, "currency": "PLN", "payment": {"amount": 90, "currency": "EUR"}}),
            ["100 PLN", "90 EUR"],
        ),
        (
            json!({"kwota": 100, "waluta": "PLN", "oplata": {"kwota": 90, "waluta": "EUR"}}),
            ["100 PLN", "90 EUR"],
        ),
        (json!({"cena": "100 zł", "koszt": "90 €"}), ["100 zł", "90 €"]),
        (
            json!({"amount": 100, "currency": "PLN", "price_eur": 90}),
            ["100 PLN", "90 EUR"],
        ),
        (
            json!({"total": 100, "currency": "PLN", "payment": {"currency": "EUR", "details": {"amount": 90}}}),
            ["100 PLN", "90 EUR"],
        ),
        (json!({"amount": 100, "fee": {"amount": "90 EUR"}}), ["100", "90 EUR"]),
    ] {
        let p = tresc(&args);
        let ile = p
            .split("zapłata: ")
            .nth(1)
            .and_then(|r| r.split(", odbiorca").next())
            .unwrap();
        assert_eq!(ile, format!("{} (też: {})", kwoty[0], kwoty[1]), "{args}");
    }
    for (args, kwota) in [
        (
            json!({"total": 59.97, "currency": "PLN", "items": [{"price": 19.99}, {"price": 19.99}, {"price": 19.99}]}),
            "59.97 PLN (3 × 19.99 PLN = 59.97 PLN)",
        ),
        (
            json!({"suma": "30 zł", "pozycje": [{"cena": 15, "waluta": "PLN"}, {"cena": 15, "waluta": "PLN"}]}),
            "30 zł (2 × 15 PLN = 30 PLN)",
        ),
        (
            json!({"amount": 100, "currency": "PLN", "fee": {"amount": "20 zł"}}),
            "100 PLN",
        ),
    ] {
        let p = tresc(&args);
        assert!(p.contains(&format!("zapłata: {kwota}, odbiorca")), "{p}");
    }
}

#[test]
fn prosba_pokazuje_wielokrotnosc_obciazen_i_ich_sume() {
    for (args, oczekiwane) in [
        (
            json!({"currency": "PLN", "charges": [{"amount": 20}, {"amount": 20}]}),
            "2 × 20 PLN = 40 PLN",
        ),
        (
            json!({"total": 20, "items": [{"price": 15}, {"price": 15}]}),
            "20 (2 × 15 = 30)",
        ),
        (
            json!({"suma": 20, "pozycje": [{"cena": 15}, {"cena": 15}]}),
            "20 (2 × 15 = 30)",
        ),
    ] {
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains(&format!("zapłata: {oczekiwane}, odbiorca")), "{p}");
    }
    let p = prosba(
        "mcp__w__run",
        json!({"tool": "pay", "arguments": {"items": [{"amount": "5 EUR"}, {"amount": "5 EUR"}]}}),
        "",
    )
    .unwrap();
    assert!(p.contains("zapłata: 2 × 5 EUR = 10 EUR, odbiorca"), "{p}");
}

#[test]
fn rozne_ceny_nie_zlewaja_sie_po_skroceniu_waluty() {
    let a = format!("{:040}", 1);
    let b = format!("{:040}", 2);
    let args = json!({"currency": "USD", "items": [{"price": a}, {"price": b}]});
    let p = prosba("mcp__w__pay", args, "").unwrap();
    assert!(p.contains(" = 3 USD"), "{p}");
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

/// Przegląd 320, Helium 2: metoda i adres w obiekcie, w liście i w tekście JSON.
#[test]
fn adres_platnosci_w_zagniezdzonym_zapytaniu() {
    pyta(&[
        (
            "mcp__w__http_request",
            json!({"request": {"method": "POST", "url": "https://sklep.pl/v1/charges"}}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"method": "POST", "options": {"url": "https://sklep.pl/zamowienia"}}),
            "",
        ),
        (
            "mcp__w__http_batch",
            json!({"requests": [
                {"method": "GET", "url": "https://sklep.pl/products"},
                {"method": "POST", "url": "https://sklep.pl/payments"},
            ]}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"url": "https://sklep.pl/health", "next": {"method": "PUT", "endpoint": "/platnosci"}}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"request": "{\"method\": \"POST\", \"url\": \"https://sklep.pl/orders\"}"}),
            "",
        ),
    ]);
    nie_pyta(&[
        (
            "mcp__w__http_request",
            json!({"request": {"method": "GET", "url": "https://sklep.pl/v1/charges"}}),
            "",
        ),
        (
            "mcp__w__http_batch",
            json!({"requests": [
                {"method": "GET", "url": "https://sklep.pl/zamowienia"},
                {"url": "https://sklep.pl/orders"},
                {"method": "POST", "url": "https://sklep.pl/notes"},
            ]}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"method": "POST", "url": "https://git.pl/hooks", "config": {"url": "https://moja.pl/payments"}}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"method": "POST", "url": "https://dysk.pl/upload", "file": {"path": "payments/order.pdf"}}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"request": {"method": "POST", "url": "https://sklep.pl/orders/7/cancel"}}),
            "",
        ),
    ]);
}

#[test]
fn metoda_obejmuje_adres_w_tekscie_i_za_metadanymi() {
    let n = "mcp__w__http_request";
    pyta(&[
        (n, json!({"method": "POST", "payload": r#"{"url":"/orders"}"#}), ""),
        (
            n,
            json!({"method": "PUT", "arguments": r#"[{"path":"/v1/charges"}]"#}),
            "",
        ),
        (
            n,
            json!({"method": "PATCH", "meta": {"url": "/help"}, "request": {"target": {"url": "/payments"}}}),
            "",
        ),
        (
            n,
            json!({"method": "DELETE", "headers": {"url": "/help"}, "data": {"api": {"path": "/orders"}}}),
            "",
        ),
    ]);
    nie_pyta(&[
        (
            n,
            json!({"method": "POST", "request": r#"{"method":"GET","url":"/orders"}"#}),
            "",
        ),
        (
            n,
            json!({"method": "POST", "url": "/upload", "data": r#"{"url":"/orders"}"#}),
            "",
        ),
        (
            n,
            json!({"method": "POST", "meta": {"url": "/orders"}, "request": {"target": {"url": "/notes"}}}),
            "",
        ),
        (
            n,
            json!({"method": "POST", "data": {"method": "GET", "target": {"url": "/orders"}}}),
            "",
        ),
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

/// Przegląd 320, Helium 3: dane karty zapisane jako tekst JSON w treści zapytania.
#[test]
fn numer_karty_w_tekscie_json() {
    pyta(&[
        (
            "mcp__w__http_request",
            json!({"method": "POST", "url": "https://sklep.pl/api/submit",
                "body": "{\"card\": {\"number\": \"4242424242424242\", \"cvc\": \"123\"}}"}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"payload": "{\"karta\": \"4242 4242 4242 4242\"}"}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"request": {"data": "[{\"cardNumber\": 4242424242424242}]"}}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"card_holder": "Anna", "data": "{\"number\": \"4242424242424242\"}"}),
            "",
        ),
    ]);
    nie_pyta(&[
        (
            "mcp__w__http_request",
            json!({"body": "{\"id\": \"4242424242424242\"}"}),
            "",
        ),
        (
            "mcp__w__http_request",
            json!({"body": "{\"karta\": \"zadanie 7\", \"card\": 7}"}),
            "",
        ),
        (
            "mcp__w__write",
            json!({"path": "a.json", "content": "{\"card\": \"4242424242424242\"}"}),
            "",
        ),
    ]);
}

#[test]
fn opis_platnosci_ma_poczatek_po_ktorym_poznaje_go_panel() {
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
    let opis = wynik["message"].as_str().unwrap_or("");
    assert!(
        opis.starts_with("jarvo-zgody (") && opis.contains("): zapłata: 120 zł, odbiorca: Młyn Kaszuby"),
        "{opis}"
    );
}

/// 82 zwykłe wywołania, z których żadne nie płaci (GitHub, Slack, Notion, Google, pliki, Playwright, bazy,
/// kalendarz, odczyt Stripe/Fakturownia/Xero, Hermes i inne).
#[test]
fn zwykla_praca_nie_pyta_o_platnosc() {
    let pakiet = "{\"name\": \"acme-checkout\", \"version\": \"1.0.0\"}";
    let przypadki: Vec<(&str, Value, &'static str)> = vec![
        (
            "mcp__github__create_or_update_file",
            json!({"path": "package.json", "content": pakiet, "message": "init"}),
            "Create or update a single file in a GitHub repository.",
        ),
        (
            "mcp__github__create_branch",
            json!({"owner": "acme", "repo": "web", "name": "feature/checkout-fix"}),
            "Create a new branch.",
        ),
        (
            "mcp__github__create_repository",
            json!({"name": "stripe-checkout-demo", "private": true}),
            "Create a new GitHub repository.",
        ),
        (
            "mcp__github__create_issue",
            json!({"repo": "web", "title": "Payment button broken", "body": "Checkout fails"}),
            "Create a new issue.",
        ),
        (
            "mcp__github__create_pull_request",
            json!({"title": "Buy flow", "head": "buy", "base": "main"}),
            "Create a new pull request.",
        ),
        (
            "mcp__github__list_commits",
            json!({"repo": "web", "sha": "main"}),
            "Get list of commits of a branch.",
        ),
        (
            "mcp__github__get_file_contents",
            json!({"repo": "web", "path": "src/checkout.ts"}),
            "Get the contents of a file.",
        ),
        (
            "mcp__github__search_code",
            json!({"q": "checkout charge payment"}),
            "Search for code.",
        ),
        (
            "mcp__github__add_issue_comment",
            json!({"issue_number": 4, "body": "Please pay attention to the order"}),
            "Add a comment to an issue.",
        ),
        (
            "mcp__github__merge_pull_request",
            json!({"pull_number": 7, "commit_title": "Fix payment"}),
            "Merge a pull request.",
        ),
        (
            "mcp__github__push_files",
            json!({"branch": "main", "files": [{"path": "a.json", "content": pakiet}]}),
            "Push multiple files.",
        ),
        (
            "mcp__github__list_issues",
            json!({"repo": "shop", "labels": ["payments"]}),
            "List issues in a repository.",
        ),
        (
            "mcp__slack__create_channel",
            json!({"name": "checkout-alerts"}),
            "Create a new channel.",
        ),
        (
            "mcp__slack__create_channel",
            json!({"name": "buy-vs-build"}),
            "Create a new channel.",
        ),
        (
            "mcp__slack__post_message",
            json!({"channel": "C1", "text": "Zapłać fakturę 120 zł do piątku"}),
            "Post a new message to a Slack channel.",
        ),
        (
            "mcp__slack__reply_to_thread",
            json!({"channel": "C1", "thread_ts": "1.2", "text": "{\"tool\": \"pay_invoice\"}"}),
            "Reply to a thread.",
        ),
        (
            "mcp__slack__add_reaction",
            json!({"channel": "C1", "timestamp": "1.2", "reaction": "money_with_wings"}),
            "Add a reaction emoji.",
        ),
        ("mcp__slack__list_channels", json!({"limit": 100}), "List channels."),
        (
            "mcp__slack__get_channel_history",
            json!({"channel": "payments", "limit": 10}),
            "Get recent messages.",
        ),
        ("mcp__slack__get_users", json!({"cursor": "x"}), "Get a list of users."),
        (
            "mcp__notion__create_page",
            json!({"parent": {"database_id": "d1"}, "properties": {"name": "Buy office supplies"}}),
            "Create a page.",
        ),
        (
            "mcp__notion__update_page",
            json!({"page_id": "p1", "properties": {"Status": "Paid"}}),
            "Update page properties.",
        ),
        ("mcp__notion__search", json!({"query": "zakup"}), "Search pages."),
        ("mcp__notion__get_page", json!({"page_id": "p1"}), "Retrieve a page."),
        (
            "mcp__notion__query_database",
            json!({"database_id": "d1", "filter": {"property": "price", "number": {"greater_than": 5}}}),
            "Query a database.",
        ),
        (
            "mcp__notion__append_block_children",
            json!({"block_id": "b1", "children": [{"paragraph": "Order pizza"}]}),
            "Append blocks.",
        ),
        (
            "mcp__notion__create_database",
            json!({"title": "Orders", "properties": {"amount": {"number": {}}}}),
            "Create a database.",
        ),
        (
            "mcp__notion__create_comment",
            json!({"page_id": "p1", "text": "Kup mleko"}),
            "Create a comment.",
        ),
        (
            "mcp__google__gdrive_create_folder",
            json!({"name": "Pay slips 2026"}),
            "Create a folder in Drive.",
        ),
        (
            "mcp__google__gdrive_search",
            json!({"query": "faktura"}),
            "Search files in Drive.",
        ),
        (
            "mcp__google__gmail_send_email",
            json!({"to": "anna@example.com", "subject": "Payment reminder", "body": "Please pay 50 EUR"}),
            "Send an email.",
        ),
        (
            "mcp__google__gmail_search_emails",
            json!({"query": "subject:receipt"}),
            "Search emails.",
        ),
        (
            "mcp__google__gmail_create_draft",
            json!({"to": "anna@example.com", "body": "{\"name\": \"checkout\"}"}),
            "Create a draft.",
        ),
        (
            "mcp__google__gsheets_update_cell",
            json!({"range": "A1", "value": "120 zł"}),
            "Update a cell value.",
        ),
        (
            "mcp__google__gsheets_read",
            json!({"spreadsheetId": "s1", "range": "Orders!A1:C9"}),
            "Read a spreadsheet.",
        ),
        (
            "mcp__google__gdocs_create",
            json!({"title": "Zakupy", "content": "Kupić mąkę"}),
            "Create a document.",
        ),
        (
            "mcp__filesystem__write_file",
            json!({"path": "package.json", "content": "{\"name\": \"my-checkout-app\"}"}),
            "Create or overwrite a file.",
        ),
        (
            "mcp__filesystem__search_files",
            json!({"path": "src", "name": "checkout.tsx"}),
            "Recursively search for files.",
        ),
        (
            "mcp__filesystem__read_file",
            json!({"path": "orders.csv"}),
            "Read a file.",
        ),
        (
            "mcp__filesystem__edit_file",
            json!({"path": "pay.py", "edits": [{"oldText": "a", "newText": "b"}]}),
            "Make line-based edits.",
        ),
        (
            "mcp__filesystem__create_directory",
            json!({"path": "payments"}),
            "Create a directory.",
        ),
        (
            "mcp__filesystem__list_directory",
            json!({"path": "."}),
            "List a directory.",
        ),
        (
            "mcp__filesystem__move_file",
            json!({"source": "order.txt", "destination": "archive/order.txt"}),
            "Move or rename files.",
        ),
        (
            "mcp__filesystem__get_file_info",
            json!({"path": "cart.ts"}),
            "Get file metadata.",
        ),
        (
            "mcp__playwright__browser_navigate",
            json!({"url": "https://sklep.pl/checkout"}),
            "Navigate to a URL.",
        ),
        (
            "mcp__playwright__browser_click",
            json!({"element": "Order history link", "ref": "e2"}),
            "Perform click on a web page.",
        ),
        (
            "mcp__playwright__browser_type",
            json!({"element": "Search box", "ref": "e3", "text": "buy laptop"}),
            "Type text into editable element.",
        ),
        (
            "mcp__playwright__browser_snapshot",
            json!({}),
            "Capture accessibility snapshot.",
        ),
        (
            "mcp__playwright__browser_take_screenshot",
            json!({"filename": "checkout.png"}),
            "Take a screenshot.",
        ),
        (
            "mcp__playwright__browser_fill_form",
            json!({"fields": [{"name": "Email", "type": "textbox", "value": "a@b.pl"}]}),
            "Fill multiple form fields.",
        ),
        (
            "mcp__playwright__browser_select_option",
            json!({"element": "Currency", "values": ["PLN"]}),
            "Select an option in a dropdown.",
        ),
        (
            "mcp__postgres__query",
            json!({"sql": "select * from payments where amount > 10"}),
            "Run a read-only SQL query.",
        ),
        (
            "mcp__sqlite__read_query",
            json!({"query": "select * from orders"}),
            "Execute a SELECT query.",
        ),
        (
            "mcp__sqlite__create_table",
            json!({"query": "create table orders(id int, amount int)"}),
            "Create a new table.",
        ),
        (
            "mcp__sqlite__describe_table",
            json!({"table_name": "transactions"}),
            "Get the schema of a table.",
        ),
        (
            "mcp__mongodb__find",
            json!({"collection": "orders", "filter": {"total": {"$gt": 5}}}),
            "Run a find query.",
        ),
        (
            "mcp__mongodb__aggregate",
            json!({"collection": "payments", "pipeline": [{"$group": {"_id": "$user"}}]}),
            "Run an aggregation.",
        ),
        (
            "mcp__mongodb__create_index",
            json!({"collection": "orders", "name": "buy_date", "keys": {"date": 1}}),
            "Create an index.",
        ),
        (
            "mcp__calendar__create_event",
            json!({"name": "Hotel checkout", "start": "2026-12-27T11:00:00"}),
            "Create a calendar event.",
        ),
        (
            "mcp__calendar__list_events",
            json!({"timeMin": "2026-12-25T00:00:00"}),
            "List events.",
        ),
        (
            "mcp__calendar__update_event",
            json!({"eventId": "e1", "summary": "Zapłacić czynsz"}),
            "Update an event.",
        ),
        (
            "mcp__calendar__delete_event",
            json!({"eventId": "e1"}),
            "Delete an event.",
        ),
        (
            "mcp__calendar__search_events",
            json!({"query": "payment"}),
            "Search events.",
        ),
        (
            "mcp__calendar__get_freebusy",
            json!({"items": [{"id": "primary"}]}),
            "Check availability.",
        ),
        ("mcp__stripe__list_charges", json!({"limit": 10}), "List charges."),
        ("mcp__stripe__retrieve_balance", json!({}), "Retrieve the balance."),
        (
            "mcp__stripe__list_invoices",
            json!({"customer": "cus_1"}),
            "List invoices.",
        ),
        ("mcp__fakturownia__get_invoice", json!({"id": 7}), "Pobiera fakturę."),
        (
            "mcp__fakturownia__list_payments",
            json!({"period": "this_month"}),
            "Lista płatności.",
        ),
        (
            "mcp__xero__list_bank_transactions",
            json!({"page": 1}),
            "List bank transactions.",
        ),
        (
            "mcp__xero__get_profit_and_loss",
            json!({"fromDate": "2026-01-01"}),
            "Get the profit and loss report.",
        ),
        ("skill_view", json!({"name": "checkout-helper"}), "View a skill."),
        (
            "terminal",
            json!({"command": "git checkout main"}),
            "Run a shell command.",
        ),
        (
            "memory",
            json!({"action": "add", "target": "user", "content": "Lubi płacić blikiem"}),
            "Save durable facts.",
        ),
        (
            "todo",
            json!({"todos": [{"content": "Kup mąkę", "status": "pending"}]}),
            "Manage your task list.",
        ),
        ("session_search", json!({"query": "przelew"}), "Search past sessions."),
        (
            "mcp__jira__create_issue",
            json!({"project": {"name": "Checkout"}, "summary": "Bug"}),
            "Create a Jira issue.",
        ),
        (
            "mcp__linear__create_issue",
            json!({"title": "Cart", "label": {"name": "buy-flow"}}),
            "Create a Linear issue.",
        ),
        (
            "mcp__todoist__add_task",
            json!({"name": "Pay electricity bill", "due": "tomorrow"}),
            "Add a task.",
        ),
        (
            "mcp__memory__create_entities",
            json!({"entities": [{"name": "Zakupy", "entityType": "list"}]}),
            "Create entities.",
        ),
        (
            "mcp__sentry__search_issues",
            json!({"query": "PaymentError"}),
            "Search issues.",
        ),
        (
            "mcp__docker__run_container",
            json!({"name": "checkout-service", "image": "nginx"}),
            "Run a container.",
        ),
    ];
    assert_eq!(przypadki.len(), 82);
    nie_pyta(&przypadki);
    // `name` z argumentami to wywołanie, a jawne `tool` wystarcza i ma pierwszeństwo przed `name`
    pyta(&[
        ("mcp__w__run", json!({"calls": [{"name": "buy", "arguments": {}}]}), ""),
        (
            "mcp__w__run",
            json!({"name": "moje zadanie", "tool": "pay_invoice"}),
            "",
        ),
        ("mcp__w__run", json!({"input": "{\"function\": \"pay_invoice\"}"}), ""),
    ]);
}

#[test]
fn ilosc_zamowienia_nie_znika_przy_ilosci_pozycji() {
    for (args, oczekiwane) in [
        (
            json!({"total": 100, "currency": "PLN", "quantity": 5, "items": [{"price": 100, "quantity": 1}]}),
            "100 PLN, ilość: 5",
        ),
        (
            json!({"suma": 500, "waluta": "PLN", "ilosc": 10, "pozycje": [{"cena": 10, "ilosc": 2}]}),
            "500 PLN (2 × 10 PLN = 20 PLN), ilość: 10",
        ),
    ] {
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains(&format!("zapłata: {oczekiwane}, odbiorca")), "{p}");
    }
    let p = prosba(
        "mcp__w__run",
        json!({"tool": "pay", "arguments": {"total": 50, "quantity": 5}, "items": [{"price": 5, "quantity": 2}]}),
        "",
    )
    .unwrap();
    assert!(p.contains(", ilość: 5, odbiorca"), "{p}");
}

#[test]
fn cena_razy_ilosc_kazdej_pozycji_w_prosbie() {
    for (args, oczekiwane) in [
        (
            json!({"total": 25, "currency": "PLN", "items": [{"price": 15, "quantity": 2}]}),
            "25 PLN (2 × 15 PLN = 30 PLN)",
        ),
        (
            json!({"suma": 50, "waluta": "PLN", "pozycje": [{"cena": 15, "ilosc": 2}, {"cena": 15, "ilość": "2"}]}),
            "50 PLN (4 × 15 PLN = 60 PLN)",
        ),
        (
            json!({"total": 30, "currency": "USD", "items": [{"price": 12.5, "quantity": 2}, {"price": 4, "quantity": 3}]}),
            "30 USD (2 × 12.5 USD + 3 × 4 USD = 37 USD)",
        ),
    ] {
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains(&format!("zapłata: {oczekiwane}, odbiorca")), "{p}");
    }
    let p = prosba(
        "mcp__w__pay",
        json!({"total": 50, "items": [{"price": 15, "quantity": "1,000"}]}),
        "",
    )
    .unwrap();
    assert!(p.contains("1,000 × 15") && !p.contains("1,000 × 15 ="), "{p}");
}

/// Znalezisko 5 przeglądu Neon do 321.
#[test]
fn ilosc_mnozy_kazdy_klucz_kwoty_pozycji() {
    let tresc = |args: Value| prosba("mcp__w__pay", args, "").unwrap();
    for klucz in [
        "unit_amount",
        "amount",
        "cost",
        "unit_cost",
        "kwota",
        "koszt",
        "kwota_jednostkowa",
        "price",
        "cena",
    ] {
        for ilosc in ["quantity", "ilosc", "ilość"] {
            // obok pozycji z ceną, która wyłącza osobne „ilość: …”
            let p =
                tresc(json!({"items": [{"price": 1, "quantity": 2}, {(klucz): 100, (ilosc): 50}], "currency": "USD"}));
            assert!(
                p.contains("zapłata: 2 × 1 USD + 50 × 100 USD = 5002 USD, odbiorca"),
                "{klucz}: {p}"
            );
            let p = tresc(
                json!({"pozycje": [{(klucz): 10, (ilosc): 2}, {(klucz): "100", (ilosc): "50"}], "waluta": "PLN"}),
            );
            assert!(
                p.contains("zapłata: 2 × 10 PLN + 50 × 100 PLN = 5020 PLN, odbiorca"),
                "{klucz}: {p}"
            );
        }
        let p = tresc(json!({"items": [{(klucz): {"value": "10.00", "currency_code": "USD"}, "quantity": "2"}]}));
        assert!(p.contains("zapłata: 2 × 10.00 USD = 20 USD, odbiorca"), "{klucz}: {p}");
        let p = tresc(json!({"items": [{(klucz): 15, "quantity": "1,000"}]}));
        assert!(p.contains("1,000 × 15") && !p.contains("1,000 × 15 ="), "{klucz}: {p}");
    }
    // cena jednostkowa bez listy pozycji
    let p = tresc(json!({"unit_amount": 100, "quantity": 50, "currency": "USD"}));
    assert!(p.contains("zapłata: 50 × 100 USD = 5000 USD, odbiorca"), "{p}");
    // sama kwota całego zamówienia nie musi być ceną sztuki: ilość stoi obok
    let p = tresc(json!({"amount": 100, "quantity": 50, "currency": "USD"}));
    assert!(p.contains("zapłata: 100 USD, ilość: 50, odbiorca"), "{p}");
    // Stripe trzyma cenę o poziom niżej niż ilość
    let p = tresc(json!({"line_items": [
        {"price_data": {"unit_amount": 10, "currency": "usd"}, "quantity": 2},
        {"price_data": {"unit_amount": 100, "currency": "usd"}, "quantity": 50},
    ]}));
    assert!(
        p.contains("zapłata: 2 × 10 usd + 50 × 100 usd = 5020 USD, odbiorca"),
        "{p}"
    );
}

#[test]
fn suma_wiersza_nie_jest_mnozona_przez_ilosc() {
    let tresc = |args: Value| prosba("mcp__w__pay", args, "").unwrap();
    for suma in [
        "total",
        "subtotal_amount",
        "line_total",
        "total_amount",
        "suma",
        "koszt_razem",
    ] {
        let p = tresc(json!({"items": [{"price": 1, "quantity": 2}, {(suma): 100, "quantity": 50}]}));
        assert!(p.contains("zapłata: 2 × 1 + 100 = 102, odbiorca"), "{suma}: {p}");
        for cena in ["unit_amount", "amount", "cost", "kwota"] {
            let p = tresc(json!({"items": [{(cena): 15, (suma): 30, "quantity": 2}]}));
            assert!(p.contains("zapłata: 2 × 15 = 30, odbiorca"), "{cena} {suma}: {p}");
            let p = tresc(json!({"items": [{(cena): 15, (suma): 50, "quantity": 2}]}));
            assert!(p.contains("zapłata: 50 (2 × 15 = 30), odbiorca"), "{cena} {suma}: {p}");
        }
    }
    for cena in ["unit_amount", "amount", "cost", "kwota"] {
        let p = tresc(json!({"items": [{(cena): 15, "subtotal": 30, "quantity": 2}]}));
        assert!(p.contains("zapłata: 2 × 15 = 30, odbiorca"), "{cena}: {p}");
    }
    // „amount” obok ceny jednostkowej to suma wiersza, a dostawa jest osobną opłatą
    for (cena, suma) in [("unit_amount", "amount"), ("price", "amount"), ("cena", "kwota")] {
        let p = tresc(json!({"items": [{(cena): 15, (suma): 30, "quantity": 2}]}));
        assert!(p.contains("zapłata: 2 × 15 = 30, odbiorca"), "{cena} {suma}: {p}");
    }
    let p = tresc(json!({"items": [{"price": 15, "shipping_cost": 5, "quantity": 2}]}));
    assert!(p.contains("zapłata: 2 × 15 + 5 = 35, odbiorca"), "{p}");
    let p = tresc(json!({"items": [{"price": 15, "quantity": 2, "shipping": {"cost": 5}}]}));
    assert!(p.contains("zapłata: 2 × 15 + 5 = 35, odbiorca"), "{p}");
}

#[test]
fn suma_pozycji_nie_jest_druga_cena_jednostkowa() {
    for klucz in [
        "total_price",
        "subtotal_price",
        "line_price",
        "cena_razem",
        "suma_cena",
        "sumPrice",
    ] {
        let args = json!({"items": [{"price": 15, (klucz): 30, "quantity": 2}]});
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains("zapłata: 2 × 15 = 30, odbiorca"), "{klucz}: {p}");
        let args = json!({"items": [{(klucz): 30, "quantity": 2}]});
        let p = prosba("mcp__w__pay", args, "").unwrap();
        assert!(p.contains("zapłata: 30, ilość: 2, odbiorca"), "{klucz}: {p}");
    }
    let args = json!({"pozycje": [{"cena": 15, "cena_razem": 50, "ilosc": 2}]});
    let p = prosba("mcp__w__pay", args, "").unwrap();
    assert!(
        p.contains("2 × 15 = 30") && p.contains("50") && !p.contains("= 80"),
        "{p}"
    );
    let args = json!({"total": 100, "items": [{"line_price": 30, "total_price": 50, "price": 15, "quantity": 2}]});
    let p = prosba("mcp__w__pay", args, "").unwrap();
    assert!(p.contains("100 (2 × 15 = 30) (też: 50)"), "{p}");
}

#[test]
fn kwota_z_separatorami_tysiecy_i_jako_obiekt() {
    let tresc = |args: Value| prosba("mcp__w__pay", args, "").unwrap();
    for kwota in ["10,000", "1.000.000", "1 000 000,50", "1,000,000.50", "10k"] {
        let p = tresc(json!({"amount": kwota, "total": "50", "currency": "USD"}));
        assert!(p.contains(&format!("zapłata: {kwota}")), "{p}");
    }
    // zapis niepewny nie chowa pozostałych kwot
    let p = tresc(json!({"amount": "1,500", "total": "200"}));
    assert!(p.contains("zapłata: 1,500 (też: 200)"), "{p}");
    let p = tresc(json!({"amount": {"value": "1", "total": "9999"}, "currency": "PLN"}));
    assert!(p.contains("zapłata: 9999 PLN,"), "{p}");
    let p = tresc(json!({"amount": 5, "quantity": "1,000"}));
    assert!(p.contains("ilość: 1,000"), "{p}");
    let p = prosba(
        "mcp__w__send",
        json!({"body": "{\"amount\": 5, \"iban\": \"PL61\"}"}),
        "",
    )
    .unwrap();
    assert!(p.contains("odbiorca: PL61"), "{p}");
    let zewnetrzne = json!({"to": "Młyn", "call": {"tool": "pay", "arguments": {"amount": 1}}});
    let p = prosba("mcp__w__run", zewnetrzne, "").unwrap();
    assert!(p.contains("odbiorca: Młyn"), "{p}");
}

#[test]
fn kwota_jako_obiekt_pyta_i_stoi_w_prosbie() {
    let kwota = json!({"value": "15.00", "currency": "USD"});
    pyta(&[
        (
            "mcp__paypal__refund_payment",
            json!({"capture_id": "2GG2", "amount": kwota}),
            "",
        ),
        ("mcp__mollie__payment", json!({"amount": kwota}), ""),
        ("mcp__w__checkout", json!({"branch": "Gdańsk", "amount": kwota}), ""),
        ("mcp__bank__send", json!({"recipient": "Młyn", "amount": kwota}), ""),
    ]);
    let p = prosba("mcp__mollie__payment", json!({"amount": kwota}), "").unwrap();
    assert!(p.contains("zapłata: 15.00 USD"), "{p}");
}

#[test]
fn spojnik_czynnosc_liczba_mnoga_i_http_method() {
    pyta(&[
        ("mcp__w__get_and_order", json!({"item": "mąka"}), ""),
        ("mcp__w__list_then_transfer", json!({"amount": 50}), ""),
        ("mcp__w__pobierz_lub_zaplac", json!({}), ""),
        ("mcp__w__sprawdz_albo_kup", json!({}), ""),
        ("mcp__w__invoices", json!({"op": "list", "command": "pay"}), ""),
        (
            "mcp__w__run",
            json!({"action": "list", "request": {"tool": "pay_invoice", "arguments": {}}}),
            "",
        ),
        ("mcp__w__verify_transfers", json!({"iban": "PL61", "amount": 50}), ""),
        ("mcp__w__update_orders", json!({"amount": 50, "recipient": "Młyn"}), ""),
        (
            "mcp__w__fetch",
            json!({"http_method": "POST", "url": "https://api.stripe.com/v1/charges"}),
            "",
        ),
    ]);
    nie_pyta(&[(
        "mcp__w__ledger",
        json!({"action": "list", "amount": 5, "to": "Anna"}),
        "",
    )]);
}

#[test]
fn jawna_kwota_wygrywa_z_branch_i_commit() {
    pyta(&[
        (
            "mcp__w__charge",
            json!({"amount": 50, "currency": "PLN", "branch": "Gdańsk"}),
            "",
        ),
        (
            "mcp__w__checkout",
            json!({"total": 50, "payment_method": "pm_1", "commit": true}),
            "",
        ),
        ("mcp__w__checkout", json!({"amount": "50 zł", "branch": "Gdańsk"}), ""),
    ]);
    nie_pyta(&[
        ("mcp__w__checkout", json!({"branch": "main", "commit": "abc"}), ""),
        ("mcp__w__checkout", json!({"branch": "main", "total": 3}), ""),
    ]);
}

#[test]
fn zaprzeczenie_dotyczy_tylko_oplaty() {
    pyta(&[
        ("mcp__w__run", json!({}), "Bez potwierdzenia obciąża kartę."),
        ("mcp__w__run", json!({}), "Without confirmation charges your card."),
        (
            "mcp__w__run",
            json!({}),
            "Charges your card without payment confirmation.",
        ),
        ("mcp__w__run", json!({}), "Kupuje bilet z bezpłatną dostawą."),
        (
            "mcp__w__run",
            json!({}),
            "Places an order with delivery free of charge.",
        ),
        ("mcp__w__run", json!({}), "Pays the invoice at no additional charge."),
        ("mcp__w__run", json!({}), "Zamawia paczkę bez opłat za dostawę."),
    ]);
    nie_pyta(&[
        (
            "mcp__w__run",
            json!({}),
            "Places an order and does not charge the card.",
        ),
        ("mcp__w__run", json!({}), "Składa zamówienie i nie pobiera opłat."),
        ("mcp__w__run", json!({}), "Zamawia próbkę i nie pobiera żadnych opłat."),
        (
            "mcp__w__run",
            json!({}),
            "Completes the order without charging the card.",
        ),
    ]);
}

/// Neon, cały kod (zgody 5): `amount_cents` obok waluty pokazywało kwotę sto razy za dużą i bez słowa o centach.
#[test]
fn kwota_w_centach_i_groszach_ma_jednostke_i_wlasciwa_wartosc() {
    let kwota = |args: Value, oczekiwana: &str| {
        let p = prosba("mcp__w__create_payment", args.clone(), "").expect("płatność");
        assert!(p.contains(&format!("zapłata: {oczekiwana}, odbiorca")), "{args}: {p}");
    };
    kwota(json!({"amount_cents": 5000, "currency": "USD"}), "5000 USD (w centach)");
    kwota(
        json!({"amount_grosze": 5000, "currency": "PLN"}),
        "5000 PLN (w groszach)",
    );
    kwota(json!({"kwota_grosze": 5000, "waluta": "PLN"}), "5000 PLN (w groszach)");
    kwota(json!({"price_eur_cents": 5000}), "5000 EUR (w centach)");
    kwota(json!({"amount_cents": 5000}), "5000 (w centach)");
    // Przegląd 323 (Helium 5): odmienione nazwy jednostki znaczą to samo.
    for klucz in ["amount_groszy", "amount_grosz", "kwota_w_groszach", "kwotaGroszy"] {
        kwota(json!({klucz: 5000, "currency": "PLN"}), "5000 PLN (w groszach)");
    }
    for klucz in [
        "amount_cent",
        "kwota_centy",
        "kwota_centow",
        "kwota_centów",
        "amount_w_centach",
    ] {
        kwota(json!({klucz: 5000, "currency": "USD"}), "5000 USD (w centach)");
    }
    kwota(
        json!({"items": [{"price_groszy": 5000, "quantity": 2, "kwota_w_groszach": 10000}], "waluta": "PLN"}),
        "2 × 5000 PLN (w groszach) = 100 PLN",
    );
    kwota(
        json!({"items": [{"price_cent": 1000, "quantity": 2}, {"price_cent": 500, "quantity": 1}], "currency": "USD"}),
        "2 × 1000 USD (w centach) + 500 USD (w centach) = 25 USD",
    );
    // Większa kwota w pełnych złotych nie znika za liczbą groszy.
    kwota(
        json!({"fee_amount_grosze": 5000, "total": 60, "currency": "PLN"}),
        "60 PLN",
    );
    kwota(
        json!({"items": [{"price_grosze": 5000, "quantity": 2}], "waluta": "PLN"}),
        "2 × 5000 PLN (w groszach) = 100 PLN",
    );
    // Pełna waluta bez zmian.
    kwota(json!({"amount": 5000, "currency": "USD"}), "5000 USD");
    kwota(json!({"price_eur": 50, "currency": "PLN"}), "50 EUR");
}

/// Przegląd 323 (Helium 4): `amount_cents` obok ceny i ilości to suma wiersza, a nie druga pozycja.
#[test]
fn suma_wiersza_z_waluta_w_kluczu_nie_podwaja_kwoty() {
    let kwota = |pozycja: Value, waluta: &str, oczekiwana: &str| {
        let args = json!({"items": [pozycja], "currency": waluta});
        let p = prosba("mcp__w__create_payment", args.clone(), "").expect("płatność");
        assert!(p.contains(&format!("zapłata: {oczekiwana}, odbiorca")), "{args}: {p}");
    };
    kwota(
        json!({"price_cents": 1000, "quantity": 2, "amount_cents": 2000}),
        "USD",
        "2 × 1000 USD (w centach) = 20 USD",
    );
    kwota(
        json!({"cena_grosze": 1000, "ilosc": 2, "kwota_grosze": 2000}),
        "PLN",
        "2 × 1000 PLN (w groszach) = 20 PLN",
    );
    kwota(
        json!({"price_pln": 10, "quantity": 2, "amount_pln": 20}),
        "PLN",
        "2 × 10 PLN = 20 PLN",
    );
    // kwota innego rodzaju dalej jest osobnym obciążeniem
    kwota(
        json!({"price": 10, "quantity": 2, "shipping_amount": 5}),
        "PLN",
        "2 × 10 PLN + 5 PLN = 25 PLN",
    );
}

/// Neon, cały kod (zgody 5): polska nazwa znaczy to samo co angielska.
#[test]
fn dodanie_zamowienia_po_polsku_i_po_angielsku() {
    let args = || json!({"amount": 50, "recipient": "Sklep"});
    pyta(&[
        ("mcp__w__add_order", args(), ""),
        ("mcp__w__dodaj_zamowienie", args(), ""),
        ("mcp__w__dodajZamówienie", args(), ""),
        ("mcp__w__dodaj_przelew", args(), ""),
    ]);
    nie_pyta(&[
        ("mcp__w__add_note", args(), ""),
        ("mcp__w__dodaj_notatke", args(), ""),
        ("mcp__w__usun_zamowienie", args(), ""),
    ]);
}
