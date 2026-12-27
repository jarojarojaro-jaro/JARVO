//! Potwierdzenia na telefonie (`confirm`), płatność narzędziem bez własnej bramki i werdykty rozmowy na kartach.

use super::*;
use jarvo_fundament::zgody_platnosci;
use std::time::{SystemTime, UNIX_EPOCH};

/// Skrypty `browser_exec`, które płacą, kupują albo usuwają konto.
const SKRYPTY_PLATNE: [&str; 10] = [
    "js(\"[...document.querySelectorAll('button')].find(b => b.innerText.includes('Kup teraz')).click()\")",
    "# Zapłać\nclick_at_xy(640, 410)",
    "click_at_xy(*srodek('Kupuję i płacę'))",
    "js(\"document.querySelector('#placeOrder').click()\")",
    "js(\"document.forms.checkout.submit()\")",
    "js(\"document.querySelector('button[name=pay_now]').click()\")",
    "fill_input('#cardNumber', '4242 4242 4242 4242 12/29')",
    // 13 cyfr (Visa) i 14 cyfr (Diners Club)
    "fill_input('#cardNumber', '4222 2222 2222 2')",
    "fill_input('#cardNumber', '4222222222222 12/29')",
    "fill_input('#cardNumber', '3056 930902 5904')",
];
const SKRYPT_KONTA: &str = "js(\"znajdz('Usuń konto').click()\")";
/// Zwykła praca: odczyt cen, klik w zgodę na ciasteczka, wyszukiwanie, adres ze słowem zakupu, długi numer produktu.
const SKRYPTY_ZWYKLE: [&str; 6] = [
    "new_tab('https://sklep.pl/kup/rower')\nwait_for_load()\nprint(js('document.body.innerText'))",
    "goto_url('https://sklep.pl/checkout/pay?id=1')\nclick_at_xy(20, 30)  # zgoda na ciasteczka",
    "print(js(\"[...document.querySelectorAll('.cena')].map(x => x.innerText + ' Kup teraz')\"))",
    "fill_input('#szukaj', 'jak zapłacić w Vinted')\npress_key('Enter')",
    "js(\"document.querySelector('.product-card').click()\")\nprint('5901234123457')",
    "js(\"document.querySelector('.product-card').click()\")\nprint('30569309025905', 1766873000000)",
];

/// Neon, cały kod (zgody 12): kod przeglądarki klika naprawdę, a nie miał żadnej kontroli płatności.
#[test]
fn skrypt_przegladarki_pyta_o_zakup_i_usuniecie_konta() {
    let skrypt = |kod: &str| hak("browser_exec", json!({"code": kod, "session": "zadanie"}));
    for tryb in ["auto", "projekt", "pytaj"] {
        scenariusz(tryb, |s| {
            s.tryb(tryb);
            for kod in SKRYPTY_PLATNE.into_iter().chain([SKRYPT_KONTA]) {
                let (w1, w2) = (skrypt(kod), skrypt(kod));
                assert_eq!(akcja(&w1), "approve", "{tryb}: {kod}: {w1}");
                assert_ne!(w1["rule_key"], w2["rule_key"], "„zawsze” nie zapamięta zakupu");
            }
            for kod in SKRYPTY_ZWYKLE {
                assert!(skrypt(kod).is_null(), "{tryb}: {kod}: {}", skrypt(kod));
            }
        });
    }
    for kontekst in ["kanban", "cron", "podagent"] {
        scenariusz(kontekst, |_| {
            for kod in SKRYPTY_PLATNE.into_iter().chain([SKRYPT_KONTA]) {
                let w = skrypt(kod);
                assert_eq!(akcja(&w), "block", "{kontekst}: {kod}: {w}");
                assert!(komunikat(&w).contains("bez kliknięć"), "{w}");
            }
            for kod in SKRYPTY_ZWYKLE {
                assert!(skrypt(kod).is_null(), "{kontekst}: {kod}: {}", skrypt(kod));
            }
        });
    }
}

/// Przegląd 323 (Helium 2): płatności na polecenie dotyczą Komputera Jarva i telefonu. Skrypt przeglądarki pyta zawsze,
/// a na karcie i w rutynie zostaje odmowa z radą.
#[test]
fn skrypt_przegladarki_przy_platnosci_na_polecenie() {
    scenariusz("", |s| {
        s.tryb("auto");
        wlacz_platnosci_na_polecenie(s);
        for kod in SKRYPTY_PLATNE.into_iter().chain([SKRYPT_KONTA]) {
            let w = decyzja("approve", "browser_exec", json!({"code": kod}));
            zawiera(&w, &["Zgoda = Twoje „tak”"]);
        }
        for kod in SKRYPTY_ZWYKLE {
            przechodzi("browser_exec", json!({"code": kod}));
        }
    });
    for kontekst in ["kanban", "cron"] {
        scenariusz(kontekst, |s| {
            wlacz_platnosci_na_polecenie(s);
            for kod in SKRYPTY_PLATNE {
                zawiera(
                    &decyzja("block", "browser_exec", json!({"code": kod})),
                    &["bez kliknięć"],
                );
            }
        });
    }
}

const AKT: &str = "mcp__phone__act";
const SERIA: &str = "mcp__phone__batch";
const KASA: &str = "mcp__kasa__zaplac";
const KARTA_CZEKA: &str = r#"kanban_block(kind="needs_input""#;

/// Narzędzie, argumenty i opis narzędzia z rejestru Hermesa.
type Przypadek = (&'static str, Value, &'static str);

fn przelew() -> Value {
    json!({"komu": "Młyn Kaszuby", "kwota_zl": 120, "tytul": "maka grudzien"})
}

#[track_caller]
fn przechodzi(narzedzie: &str, args: Value) {
    let w = hak(narzedzie, args.clone());
    assert!(w.is_null(), "{narzedzie} {args}: {w}");
}

/// Decyzja strażnika, gdy jej akcja jest zgodna z oczekiwaną.
#[track_caller]
fn decyzja(oczekiwana: &str, narzedzie: &str, args: Value) -> Value {
    let w = hak(narzedzie, args.clone());
    assert_eq!(akcja(&w), oczekiwana, "{narzedzie} {args}: {w}");
    w
}

#[track_caller]
fn zawiera(w: &Value, kawalki: &[&str]) {
    for kawalek in kawalki {
        assert!(komunikat(w).contains(kawalek), "brak „{kawalek}”: {w}");
    }
}

fn wlacz_platnosci_na_polecenie(s: &Sr) {
    let konfig = s.dane.join("jarvo").join("konfig");
    fs::create_dir_all(&konfig).unwrap();
    fs::write(konfig.join("platnosci-na-polecenie"), "").unwrap();
}

fn opis_tylko_dla(s: &Sr, narzedzie: &'static str, opis: &'static str) {
    s.zwrotny("opis_narzedzia", move |a: Value| {
        json!(if a[0] == narzedzie { opis } else { "" })
    });
}

// ---------------------------------------------------------------------------------------------- telefon (PHONEUSE)

/// Wpis o Jarvie na X, prompt generatora i pole wyszukiwania to zwykła praca; markę prowadzi zasada agenta.
#[test]
fn nazwa_jarvo_w_prompcie_i_wpisywanym_tekscie_przechodzi() {
    scenariusz("", |_| {
        przechodzi("image_generate", json!({"prompt": "Intro JARVO, złote J"}));
        let kroki = json!([{"type_text": {"text": "JARVO intro"}}]);
        przechodzi("komputer", json!({"akcja": "kroki", "kroki": kroki}));
        let kroki = json!([{"cmd": "type", "args": {"text": "Jarvo intro video"}}]);
        przechodzi(SERIA, json!({"phone": "first", "steps": kroki}));
    });
}

#[test]
fn telefon_confirm_z_czlowiekiem_to_prosba_o_te_jedna_akcje() {
    scenariusz("", |_| {
        let kup = json!({"phone": "first", "cmd": "tap", "args": {"text": "Kup teraz"}, "confirm": true});
        let w = decyzja("approve", AKT, kup.clone());
        zawiera(&w, &["Kup teraz", "confirm"]);
        let drugi = decyzja("approve", AKT, kup);
        // „zawsze” nie zapamięta zgody na następne
        assert!(w["rule_key"].is_string(), "{w}");
        assert_ne!(drugi["rule_key"], w["rule_key"]);
        // przez args
        let w_args = json!({"cmd": "tap", "args": {"index": 4, "confirm": true}});
        decyzja("approve", AKT, w_args);
        let kroki = json!([{"cmd": "tap", "text": "Szukaj"}, {"cmd": "tap", "text": "Usuń konto", "confirm": true}]);
        let w = decyzja("approve", SERIA, json!({"steps": kroki}));
        zawiera(&w, &["Usuń konto"]);
        // JSON w napisie
        let napis = r#"[{"cmd": "enter", "confirm": "true"}]"#;
        decyzja("approve", SERIA, json!({"steps": napis}));
    });
}

#[test]
fn telefon_bez_confirm_i_inne_narzedzia_bez_zdania() {
    scenariusz("", |_| {
        przechodzi(AKT, json!({"cmd": "tap", "args": {"index": 3}, "confirm": false}));
        przechodzi(AKT, json!({"cmd": "tap", "args": {"index": 3, "confirm": "false"}}));
        let kroki = json!([{"cmd": "tap", "text": "Szukaj"}, {"cmd": "type", "text": "rower"}]);
        przechodzi(SERIA, json!({"steps": kroki}));
        przechodzi("mcp__phone__screen", json!({"phone": "first"}));
        // tylko serwer phone
        przechodzi("mcp__inny__act", json!({"cmd": "tap", "confirm": true}));
    });
}

#[test]
fn telefon_confirm_bez_czlowieka_block() {
    for kontekst in KONTEKSTY {
        scenariusz(kontekst, |_| {
            let kroki = json!([{"cmd": "tap", "text": "Wyślij", "confirm": true}]);
            let w = decyzja("block", SERIA, json!({"steps": kroki}));
            zawiera(&w, &["confirm"]);
            assert_eq!(komunikat(&w).contains(KARTA_CZEKA), kontekst == "kanban", "{w}");
            przechodzi(AKT, json!({"cmd": "tap", "args": {"index": 3}}));
        });
    }
}

/// 13.11: rejestracja na telefonie z karty stawała na każdym needs_confirm (regulamin, „Załóż konto”), bo na karcie
/// nie ma kogo zapytać. Polecenie właściciela wpisane w kartę linią ZGODA WŁAŚCICIELA jest jego „tak”.
#[test]
fn telefon_confirm_na_karcie_z_zgoda_wlasciciela() {
    scenariusz("kanban", |s| {
        let kroki = json!([{"cmd": "tap", "text": "Akceptuję regulamin", "confirm": true}]);
        s.ustaw("zgoda_karty", json!(true));
        przechodzi(SERIA, json!({"steps": kroki}));
        s.ustaw("zgoda_karty", json!(false));
        decyzja("block", SERIA, json!({"steps": kroki}));
    });
}

/// Zgoda dla sklepu nie zatwierdza niezweryfikowanej akcji w aplikacji.
#[test]
fn telefon_nie_przenosi_zgody_na_inne_zamowienie() {
    scenariusz("kanban", |s| {
        s.ustaw("zgoda_karty", json!(true));
        let kroki = json!([{"cmd": "tap", "text": "Zapłać 49 zł", "confirm": true}]);
        decyzja("block", SERIA, json!({"steps": kroki}));

        let teraz = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs_f64()
            .floor();
        let zgoda = json!({
            "id": "a", "zrodlo": "w_1:m_1", "kwota": "49 zł", "odbiorca": "play.google.com", "adresat": "jarvo",
            "zlecenie": true, "utworzona": teraz, "wazna_do": teraz + zgody_platnosci::WAZNOSC_PLATNOSCI_S,
            "uzyta_przez": "", "uzyta_at": null
        });
        let zgody = [zgoda.as_object().unwrap().clone()];
        assert!(zgody_platnosci::poprawna(&zgody[0]), "{zgoda}");
        assert_eq!(zgody_platnosci::aktywne(&zgody, teraz).len(), 1, "{zgoda}");
        let rejestr = zgody_platnosci::plik(&s.dane);
        fs::create_dir_all(rejestr.parent().unwrap()).unwrap();
        fs::write(&rejestr, zgody_platnosci::tresc(&zgody)).unwrap();
        decyzja("block", SERIA, json!({"steps": kroki}));

        // linia zgody w zadaniu wystarcza
        for cel in [
            json!({"index": 2}),
            json!({"x": 20, "y": 45}),
            json!({"text": "OK", "index": 2}),
        ] {
            przechodzi(AKT, json!({"cmd": "tap", "confirm": true, "args": cel}));
        }
    });
}

/// 19.12 właściciel trzy razy dostał pytanie o zgodę na telefon przy lajku, komentarzu i zakładce: w trybie auto jego
/// polecenie w rozmowie jest zgodą, bez względu na to, czy cel podano numerem, punktem czy tekstem.
#[test]
fn telefon_w_rozmowie_w_trybie_auto_nie_pyta_o_zwykle_potwierdzenie() {
    scenariusz("", |s| {
        s.tryb("auto");
        for mut krok in [
            json!({"cmd": "tap", "args": {"index": 4}}),
            json!({"cmd": "tap", "args": {"x": 20, "y": 45}}),
            json!({"cmd": "enter"}),
            json!({"cmd": "type", "args": {"text": "Świetny wpis", "enter": true}}),
            json!({"cmd": "lock_screen"}),
            json!({"cmd": "tap", "args": {"text": "Opublikuj"}}),
        ] {
            krok["confirm"] = json!(true);
            przechodzi(SERIA, json!({"steps": [krok]}));
            krok["phone"] = json!("first");
            przechodzi(AKT, krok);
        }
    });
}

/// Płatności na polecenie (plik w sejfie konfiguracji): Jarvo w rozmowie potwierdza zakup na telefonie sam, usunięcie
/// konta dalej idzie przez pytanie.
#[test]
fn telefon_platnosc_w_trybie_na_polecenie_bez_pytania() {
    scenariusz("", |s| {
        s.tryb("auto");
        let stuknij = |tekst: &str| json!({"cmd": "tap", "args": {"text": tekst}, "confirm": true});
        decyzja("approve", AKT, stuknij("Kup teraz"));
        wlacz_platnosci_na_polecenie(s);
        przechodzi(AKT, stuknij("Kup teraz"));
        decyzja("approve", AKT, stuknij("Usuń konto"));
    });
}

/// YOLO zatwierdziłoby prośbę bez człowieka, a profil jarvo traktuje pod nim telefon jak computer_use.
#[test]
fn telefon_confirm_pod_yolo_block() {
    scenariusz("", |s| {
        s.ustaw("yolo", json!(true));
        decyzja("block", AKT, json!({"cmd": "enter", "confirm": true}));
        decyzja("block", "mcp__phone__screen", json!({"phone": "first"}));
    });
}

// ---------------------------------------------------------------------- płatność narzędziem bez własnej bramki (MCP)

fn platne() -> Vec<Przypadek> {
    vec![
        (KASA, przelew(), ""),
        ("mcp__shop__placeOrder", json!({"sku": "A1"}), ""),
        ("mcp__shop__checkout", json!({}), ""),
        ("mcp__sklep__zloz_zamowienie", json!({"produkt": "mąka"}), ""),
        ("mcp__sklep__kup-teraz", json!({"id": 7}), ""),
        (
            "mcp__bank__wyslij_przelew",
            json!({"iban": "PL61", "kwota": "120 zł"}),
            "",
        ),
        ("mcp__bank__transfer", json!({"to": "Anna", "amount": 5}), ""),
        (
            "mcp__stripe__create_charge",
            json!({"amount": 1200, "currency": "usd"}),
            "",
        ),
        ("mcp__stripe__payments", json!({"action": "create", "amount": 1200}), ""),
        ("mcp__shop__order", json!({"item": "flour", "quantity": 2}), ""),
        ("mcp__shop__update_cart", json!({"action": "checkout"}), ""),
        ("mcp__shop__get_quote_and_pay", json!({}), ""),
        ("mcp__konto__dodaj_srodki", json!({"kwota": 50}), ""),
        (
            "mcp__http__request",
            json!({"method": "POST", "url": "https://api.stripe.com/v1/charges"}),
            "",
        ),
        ("mcp__http__request", json!({"method": "post", "path": "/orders"}), ""),
        (
            "mcp__hub__execute",
            json!({"tool_name": "zaplac", "arguments": przelew()}),
            "",
        ),
        (
            "mcp__hub__batch",
            json!({"calls": [{"name": "get_cart", "arguments": {}}, {"name": "buy", "arguments": {}}]}),
            "",
        ),
        ("mcp__shop__cart", json!({"id": 1, "buy_now": true}), ""),
        (
            "mcp__form__submit",
            json!({"card": {"number": "4242 4242 4242 4242", "exp": "12/28", "cvc": "123"}}),
            "",
        ),
        ("mcp__shop__order_pizza", json!({"size": "L"}), ""),
        ("mcp__bank__sendMoney", json!({"to": "Anna"}), ""),
        ("mcp__krypto__send", json!({"to": "0xabc", "amount": "0.5"}), ""),
        (
            "mcp__www__browser_click",
            json!({"element": "Kup teraz 49 zł", "ref": "e5"}),
            "",
        ),
        (
            "mcp__www__browser_click",
            json!({"element": "Place order button", "ref": "e5"}),
            "",
        ),
        (
            "mcp__shop__finish",
            json!({}),
            "Submits the order and charges the saved card.",
        ),
        (
            "mcp__shop__finish",
            json!({}),
            "Kończy zakupy. Obciąża zapisaną kartę klienta.",
        ),
        ("nowe_narzedzie", json!({}), "Płaci przelewem z konta właściciela."),
    ]
}

fn darmowe() -> Vec<Przypadek> {
    vec![
        (
            "mcp__kasa__historia_platnosci",
            json!({}),
            "Wykonane płatności. / Payments made so far.",
        ),
        (
            "mcp__kasa__wyslij_wiadomosc",
            json!({"do": "Młyn", "tresc": "Zapłać 120 zł"}),
            "Wysyła wiadomość do człowieka.",
        ),
        (
            "mcp__shop__list_orders",
            json!({"status": "paid"}),
            "Lists orders and their payments.",
        ),
        ("mcp__shop__orders", json!({"page": 2, "sort": "price"}), ""),
        ("mcp__shop__orders", json!({"action": "list"}), ""),
        ("mcp__shop__order_status", json!({"id": 7}), ""),
        (
            "mcp__shop__get_price",
            json!({"product": "mąka", "currency": "PLN"}),
            "",
        ),
        ("mcp__shop__add_to_cart", json!({"product": "mąka", "price": 12}), ""),
        ("mcp__shop__cancel_order", json!({"id": 7}), ""),
        (
            "mcp__sklep__pobierz_fakture",
            json!({"kwota": 120, "sprzedawca": "Młyn"}),
            "",
        ),
        ("mcp__sklep__sprawdz_cene_zakupu", json!({"kwota": 120}), ""),
        (
            "mcp__sklep__wyslij_przypomnienie_o_platnosci",
            json!({"do": "Anna"}),
            "",
        ),
        ("mcp__shop__order_items", json!({"id": 7}), ""),
        ("mcp__stripe__create_payment_link", json!({"amount": 100}), ""),
        (
            "mcp__budzet__log_expense",
            json!({"amount": 12, "vendor": "Shop", "currency": "PLN"}),
            "",
        ),
        ("mcp__git__checkout", json!({"branch": "main"}), "Switch branches."),
        ("mcp__git__git_checkout", json!({}), ""),
        ("mcp__pliki__transfer_file", json!({"to": "/tmp/a"}), "Copies a file."),
        ("mcp__db__start_transaction", json!({}), "Opens a database transaction."),
        (
            "mcp__bus__subscribe",
            json!({"channel": "news"}),
            "Subscribes to a channel.",
        ),
        (
            "mcp__http__request",
            json!({"method": "GET", "url": "https://api.stripe.com/v1/charges"}),
            "",
        ),
        (
            "mcp__http__request",
            json!({"method": "POST", "url": "https://sklep.pl/orders/search"}),
            "",
        ),
        (
            "mcp__hub__execute",
            json!({"tool_name": "list_payments", "arguments": {"limit": 5}}),
            "",
        ),
        (
            "mcp__www__browser_click",
            json!({"element": "Purchase history", "ref": "e5"}),
            "",
        ),
        (
            "mcp__shop__finish",
            json!({}),
            "Closes the draft without charging the card.",
        ),
        ("mcp__ids__lookup_me", json!({"id": "4242424242424242"}), ""),
        (
            "todo",
            json!({"todos": [{"content": "Kup mąkę i zapłać 120 zł", "status": "pending"}]}),
            "Manage your task list.",
        ),
        (
            "web_search",
            json!({"query": "buy flour checkout price 120 zł"}),
            "Search the web.",
        ),
    ]
}

#[test]
fn platnosc_obcym_narzedziem_pyta() {
    scenariusz("", |s| {
        s.tryb("auto");
        for (narzedzie, args, opis) in platne() {
            opis_tylko_dla(s, narzedzie, opis);
            let w = decyzja("approve", narzedzie, args);
            zawiera(&w, &["tej jednej płatności"]);
            assert!(!komunikat(&w).contains("4242 4242"), "{w}");
        }
    });
}

#[test]
fn odczyt_i_darmowe_obcym_narzedziem_bez_pytania() {
    scenariusz("", |s| {
        s.tryb("auto");
        for (narzedzie, args, opis) in darmowe() {
            opis_tylko_dla(s, narzedzie, opis);
            przechodzi(narzedzie, args);
        }
    });
}

/// Pyta w każdym trybie, także przy płatnościach na polecenie: tamten tryb obejmuje Komputer, telefon i terminal.
#[test]
fn prosba_o_platnosc_ma_kwote_i_odbiorce_a_zgoda_dotyczy_jednej() {
    scenariusz("", |s| {
        wlacz_platnosci_na_polecenie(s);
        for tryb in ["auto", "projekt", "pytaj"] {
            s.tryb(tryb);
            let w1 = decyzja("approve", KASA, przelew());
            let w2 = decyzja("approve", KASA, przelew());
            zawiera(&w1, &["120 zł", "Młyn Kaszuby", "maka grudzien"]);
            assert!(w1["rule_key"].is_string(), "{tryb}: {w1}");
            assert_ne!(w1["rule_key"], w2["rule_key"], "{tryb}");
        }
    });
}

#[test]
fn platnosc_obcym_narzedziem_bez_czlowieka_stoi() {
    for (zmienna, rada) in [
        ("HERMES_KANBAN_TASK", KARTA_CZEKA),
        ("HERMES_CRON_SESSION", "zgodę da właściciel w czacie"),
        ("HERMES_DELEGATED_CHILD_CONTEXT", "on zapyta właściciela"),
    ] {
        z_env(zmienna, &[(zmienna, "1")], |s| {
            s.tryb("auto");
            let w = decyzja("block", KASA, przelew());
            zawiera(&w, &[rada, "120 zł", "Młyn Kaszuby"]);
            przechodzi("mcp__kasa__historia_platnosci", json!({}));
        });
    }
}

#[test]
fn platnosc_obcym_narzedziem_pod_yolo_stoi() {
    scenariusz("", |s| {
        s.ustaw("yolo", json!(true));
        decyzja("block", KASA, przelew());
    });
}

// ------------------------------------------------------------------------------------------------ werdykty na kartach

const WERDYKTY_KART: [&str; 4] = [
    "kanban_block",
    "kanban_complete",
    "kanban_request_changes",
    "kanban_request_review",
];

fn statusy_kart(s: &Sr) {
    s.zwrotny("status_karty", |a: Value| match a[0].as_str() {
        Some("t_w_toku") => json!("running"),
        Some("t_ocena") => json!("review"),
        Some("t_stoi") => json!("blocked"),
        Some("t_gotowa") => json!("ready"),
        _ => Value::Null,
    });
}

#[test]
fn rozmowa_nie_ocenia_karty_w_toku() {
    for narzedzie in WERDYKTY_KART {
        scenariusz(narzedzie, |s| {
            statusy_kart(s);
            for tid in ["t_w_toku", "t_ocena"] {
                let args = json!({"task_id": tid, "summary": "Zaakceptowane"});
                if narzedzie == "kanban_block" && tid == "t_w_toku" {
                    // zatrzymanie karty w pracy (16.11: odmowa skończyła się kill pracownika)
                    przechodzi(narzedzie, args);
                    continue;
                }
                let w = decyzja("block", narzedzie, args);
                zawiera(&w, &[tid, "[SILENT]", "kanban_block z powodem"]);
            }
            // przeniesienie zablokowanej karty
            let args = json!({"task_id": "t_stoi", "summary": "Przeniesione do t_9"});
            przechodzi(narzedzie, args);
            przechodzi(narzedzie, json!({"task_id": "t_gotowa"}));
            // brak statusu: bez blokady
            przechodzi(narzedzie, json!({"task_id": "t_nieznana"}));
        });
        // pracownik karty (tor review)
        let kontekst = format!("{narzedzie}_pracownik");
        z_env(&kontekst, &[("HERMES_KANBAN_TASK", "t_ocena")], |s| {
            statusy_kart(s);
            let args = json!({"task_id": "t_ocena", "summary": "Zaakceptowane"});
            przechodzi(narzedzie, args);
        });
    }
}

/// Przegląd 323 (Neon 3): cyfry spoza ASCII nie wywracają strażnika i nie zasłaniają numeru karty.
#[test]
fn cyfry_spoza_ascii_w_skrypcie_przegladarki() {
    scenariusz("", |s| {
        s.tryb("auto");
        for cyfry in [
            "１２３４５６７８９０１２３４５６",
            "١٢٣٤٥٦٧٨٩٠١٢٣٤٥٦",
            "４２４２ ４２４２ ４２４２ ４２４２",
        ] {
            for kod in [
                format!("print('{cyfry}')"),
                format!("fill_input('#cardNumber', '{cyfry}')"),
            ] {
                przechodzi("browser_exec", json!({"code": kod}));
            }
            for kod in [
                format!("fill_input('#cardNumber', '{cyfry}4242 4242 4242 4242{cyfry}')"),
                format!("js(\"znajdz('Zapłać teraz').click()\")  # {cyfry}"),
            ] {
                decyzja("approve", "browser_exec", json!({"code": kod}));
            }
            // pole karty obcego narzędzia ma osobny odczyt cyfr
            decyzja(
                "approve",
                KASA,
                json!({"card_number": cyfry, "cvv": "١٢٣", "kwota_zl": 5}),
            );
        }
    });
}
