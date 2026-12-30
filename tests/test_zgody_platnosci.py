"""Płatność obcym narzędziem (zgody/plugin/platnosci.py): jedna prośba z kwotą i odbiorcą, a odczyty i darmowe czynności
bez pytania. Narzędzia, opisy i kwoty są zmyślone; nic niczego nie płaci."""
from __future__ import annotations

import json

import pytest
from test_zgody import KONTEKSTY, akcja, bez_czlowieka, hak, sr, ustaw_tryb, z  # noqa: F401  (sr to fixture)

P = z._platnosci
PRZELEW = {"komu": "Młyn Kaszuby", "kwota_zl": 120, "tytul": "maka grudzien"}
IBAN = {"iban": "PL61", "amount": 50}
USD = {"value": "15.00", "currency": "USD"}
KARTA = "4242 4242 4242 4242"                      # publiczny numer testowy


def opis_zaplaty(narzedzie, args, opis=""):
    nazwa = narzedzie if narzedzie.startswith("mcp__") or narzedzie in ZWYKLE_HERMESA else f"mcp__w__{narzedzie}"
    return P.opis_zaplaty(nazwa, args, lambda n: opis if n == nazwa else "")


ZWYKLE_HERMESA = {"todo", "web_search", "skill_view", "memory", "session_search", "nowe_narzedzie"}
PYTA = {
    "nazwa i argumenty": [
        ("zaplac", PRZELEW), ("placeOrder", {"sku": "A1"}), ("checkout", {}), ("zloz_zamowienie", {"produkt": "mąka"}),
        ("kup-teraz", {"id": 7}), ("wyslij_przelew", {"iban": "PL61", "kwota": "120 zł"}),
        ("transfer", {"to": "Anna", "amount": 5}), ("create_charge", {"amount": 1200, "currency": "usd"}),
        ("payments", {"action": "create", "amount": 1200}), ("order", {"item": "flour", "quantity": 2}),
        ("update_cart", {"action": "checkout"}), ("get_quote_and_pay", {}), ("dodaj_srodki", {"kwota": 50}),
        ("order_pizza", {"size": "L"}), ("sendMoney", {"to": "Anna"}), ("send", {"to": "0xabc", "amount": "0.5"}),
        ("cart", {"id": 1, "buy_now": True}), ("add_order", {"amount": 50, "recipient": "Sklep"}),
        ("dodaj_zamowienie", {"amount": 50, "recipient": "Sklep"}), ("dodajZamówienie", {"amount": 50}),
        ("get_or_create_payment", {}), ("submit_order_and_get_receipt", {}), ("save_and_pay", {}),
        ("pobierz_lub_zaplac", {}), ("sprawdz_albo_kup", {}), ("verify_transfer", IBAN), ("verify_transfers", IBAN),
        ("update_order", {"amount": 50, "recipient": "Młyn"}), ("query", {"action": "charge", "amount": 50}),
        ("invoices", {"op": "list", "command": "pay"}), ("refund_payment", {"capture_id": "2GG2", "amount": USD}),
        ("payment", {"amount": USD}), ("browser_click", {"element": "Kup teraz 49 zł", "ref": "e5"}),
        ("browser_click", {"element": "Place order button", "ref": "e5"})],
    "słowo dwuznaczne przy pieniądzach": [
        ("charge", {"amount": 5000, "customer_id": "c1", "ref": "order-12"}),
        ("checkout", {"payment_method": "pm_1", "device_id": "ios-1"}), ("checkout", {"cart_id": 7, "file": "a.pdf"}),
        ("checkout", {"ref": "order-12"}), ("charge", {"amount": 50, "currency": "PLN", "branch": "Gdańsk"}),
        ("checkout", {"total": 50, "payment_method": "pm_1", "commit": True}),
        ("checkout", {"amount": "50 zł", "branch": "Gdańsk"})],
    "adres API": [
        ("request", {"method": "POST", "url": "https://api.example.com/v1/charges"}),
        ("request", {"method": "post", "path": "/orders"}),
        ("fetch", {"url": "https://sklep.pl/orders", "options": {"method": "POST"}}),
        ("fetch", {"http_method": "POST", "url": "https://api.example.com/v1/charges"}),
        ("batch", {"requests": [{"method": "GET", "url": "https://sklep.pl/products"},
                                {"method": "POST", "url": "https://sklep.pl/payments"}]}),
        ("request", {"url": "https://sklep.pl/health", "next": {"method": "PUT", "endpoint": "/platnosci"}}),
        ("request", {"request": '{"method": "POST", "url": "https://sklep.pl/orders"}'}),
        ("request", {"method": "PUT", "arguments": '[{"path":"/v1/charges"}]'}),
        ("request", {"method": "PATCH", "meta": {"url": "/help"}, "request": {"target": {"url": "/payments"}}})],
    "wywołanie w wywołaniu": [
        ("execute", {"tool_name": "zaplac", "arguments": PRZELEW}),
        ("batch", {"calls": [{"name": "get_cart", "arguments": {}}, {"name": "buy", "arguments": {}}]}),
        ("get_tool", {"tool": "pay_invoice", "arguments": {}}), ("run", {"tool_name": "checkout"}),
        ("run", {"request": {"tool": "pay_invoice", "arguments": {"id": 1}}}),
        ("run", {"tool": "pay_invoice", "arguments": '{"id": 1}'}),
        ("run", {"payload": '{"tool": "pay_invoice", "arguments": {"id": 1}}'}),
        ("run", {"call": {"function": {"name": "buy", "arguments": "{}"}}}),
        ("run", {"name": "moje zadanie", "tool": "pay_invoice"}), ("run", {"input": '{"function": "pay_invoice"}'}),
        ("run", {"action": "list", "request": {"tool": "pay_invoice", "arguments": {}}}),
        ("send", {"body": '{"amount": 5, "iban": "PL61"}'})],
    "numer karty": [
        ("submit", {"card": {"number": KARTA, "exp": "12/28", "cvc": "123"}}),
        ("request", {"payload": json.dumps({"karta": KARTA})}),
        ("request", {"request": {"data": '[{"cardNumber": 4242424242424242}]'}}),
        ("request", {"card_holder": "Anna", "data": '{"number": "4242424242424242"}'})],
    "opis": [("finish", {}, o) for o in (
        "Submits the order and charges the saved card.", "Kończy zakupy. Obciąża zapisaną kartę klienta.",
        "Charges your card immediately, not refundable.", "Pays an invoice with free shipping.",
        "Obciąża kartę, bez potwierdzenia.", "Kupuje bilet, którego nie można zwrócić.",
        "See https://example.com/v1/x for docs. Charges the saved card.", "Bez potwierdzenia obciąża kartę.",
        "Runs the job. It has steps. It has logs. Pays the invoice.", "Without confirmation charges your card.",
        "Places an order with delivery free of charge.", "Zamawia paczkę bez opłat za dostawę.")] + [
        ("nowe_narzedzie", {}, "Płaci przelewem z konta właściciela."),
        ("update_order", {"id": 1}, "Updates the order and charges your saved card."),
        ("get_ticket", {"id": 1}, "Buys the ticket with the saved card.")],
}
NIE_PYTA = {
    "odczyty i zmiany bez pieniędzy": [
        ("historia_platnosci", {}, "Wykonane płatności. / Payments made so far."),
        ("wyslij_wiadomosc", {"do": "Młyn", "tresc": "Zapłać 120 zł"}, "Wysyła wiadomość do człowieka."),
        ("list_orders", {"status": "paid"}, "Lists orders and their payments."), ("orders", {"page": 2, "sort": "price"}),
        ("orders", {"action": "list"}), ("order_status", {"id": 7}), ("get_price", {"product": "mąka", "currency": "PLN"}),
        ("add_to_cart", {"product": "mąka", "price": 12}), ("cancel_order", {"id": 7}),
        ("pobierz_fakture", {"kwota": 120, "sprzedawca": "Młyn"}), ("sprawdz_cene_zakupu", {"kwota": 120}),
        ("wyslij_przypomnienie_o_platnosci", {"do": "Anna"}), ("order_items", {"id": 7}),
        ("create_payment_link", {"amount": 100}), ("log_expense", {"amount": 12, "vendor": "Shop", "currency": "PLN"}),
        ("transfer_file", {"to": "/tmp/a"}, "Copies a file."),
        ("start_transaction", {}, "Opens a database transaction."),
        ("subscribe", {"channel": "news"}, "Subscribes to a channel."), ("lookup_me", {"id": "4242424242424242"}),
        ("list_transfers", IBAN, "Lists transfers matching the filter."),
        ("add_transaction", {"amount": 50, "payee": "Młyn"}, "Adds a transaction to the budget."),
        ("ledger", {"action": "list", "amount": 5, "to": "Anna"}), ("usun_zamowienie", {"amount": 50, "recipient": "x"}),
        ("browser_click", {"element": "Purchase history", "ref": "e5"})],
    "git, bateria, plik": [
        ("mcp__git__checkout", {"branch": "main"}, "Switch branches."), ("mcp__git__git_checkout", {}),
        ("mcp__git__checkout", {"ref": "main"}), ("checkout", {"branch": "main", "commit": "abc"}),
        ("checkout", {"branch": "main", "total": 3}), ("checkout", {"ref": "main"}, "Switches to a branch."),
        ("charge_device", {"device": "phone"})],
    "adres": [
        ("request", {"method": "GET", "url": "https://api.example.com/v1/charges"}),
        ("request", {"method": "POST", "url": "https://sklep.pl/orders/search"}),
        ("request", {"method": "POST", "url": "https://sklep.pl/orders/7/cancel"}),
        ("batch", {"requests": [{"method": "GET", "url": "https://sklep.pl/zamowienia"}, {"url": "https://sklep.pl/orders"},
                                {"method": "POST", "url": "https://sklep.pl/notes"}]}),
        ("request", {"method": "POST", "url": "https://git.pl/hooks", "config": {"url": "https://moja.pl/payments"}}),
        ("request", {"method": "POST", "url": "https://dysk.pl/upload", "file": {"path": "payments/order.pdf"}}),
        ("request", {"method": "POST", "request": '{"method":"GET","url":"/orders"}'}),
        ("request", {"method": "POST", "meta": {"url": "/orders"}, "request": {"target": {"url": "/notes"}}})],
    "treść to nie wywołanie": [
        ("execute", {"tool_name": "list_payments", "arguments": {"limit": 5}}),
        ("write", {"path": "a.json", "content": '{"amount": 5, "iban": "PL61", "card": "4242424242424242"}'}),
        ("request", {"body": '{"id": "4242424242424242"}'}), ("request", {"body": '{"karta": "zadanie 7", "card": 7}'})],
    "opis z zaprzeczeniem": [("run", {}, o) for o in (
        "Closes the draft without charging the card.", "Prepares the cart and does not charge the card.",
        "Never charges your card.", "Zapisuje koszyk, nie obciąża karty.", "Składa zamówienie i nie pobiera opłat.",
        "Completes the order without charging the card.")],
    "zwykła praca": [
        ("create_or_update_file", {"path": "package.json", "content": '{"name": "acme-checkout"}'}, "Create or update a file."),
        ("create_branch", {"repo": "web", "name": "feature/checkout-fix"}, "Create a new branch."),
        ("create_repository", {"name": "stripe-checkout-demo"}, "Create a new GitHub repository."),
        ("create_issue", {"repo": "web", "title": "Payment button broken", "body": "Checkout fails"}, "Create a new issue."),
        ("create_pull_request", {"title": "Buy flow", "head": "buy", "base": "main"}, "Create a new pull request."),
        ("create_channel", {"name": "buy-vs-build"}, "Create a new channel."),
        ("post_message", {"channel": "C1", "text": "Zapłać fakturę 120 zł do piątku"}, "Post a new message to a channel."),
        ("reply_to_thread", {"channel": "C1", "text": '{"tool": "pay_invoice"}'}, "Reply to a thread."),
        ("create_page", {"properties": {"name": "Buy office supplies"}}, "Create a page."),
        ("query_database", {"filter": {"property": "price", "number": {"greater_than": 5}}}, "Query a database."),
        ("create_database", {"title": "Orders", "properties": {"amount": {"number": {}}}}, "Create a database."),
        ("gmail_send_email", {"to": "anna@example.com", "subject": "Payment reminder", "body": "Please pay 50 EUR"},
         "Send an email."),
        ("gsheets_update_cell", {"range": "A1", "value": "120 zł"}, "Update a cell value."),
        ("move_file", {"source": "order.txt", "destination": "archive/order.txt"}, "Move or rename files."),
        ("browser_navigate", {"url": "https://sklep.pl/checkout"}, "Navigate to a URL."),
        ("browser_click", {"element": "Order history link", "ref": "e2"}, "Perform click on a web page."),
        ("browser_type", {"element": "Search box", "text": "buy laptop"}, "Type text into editable element."),
        ("read_query", {"query": "select * from orders where amount > 10"}, "Execute a SELECT query."),
        ("create_index", {"collection": "orders", "name": "buy_date", "keys": {"date": 1}}, "Create an index."),
        ("create_event", {"name": "Hotel checkout", "start": "2026-12-27T11:00:00"}, "Create a calendar event."),
        ("list_bank_transactions", {"page": 1}, "List bank transactions."),
        ("add_task", {"name": "Pay electricity bill", "due": "tomorrow"}, "Add a task."),
        ("run_container", {"name": "checkout-service", "image": "nginx"}, "Run a container."),
        ("skill_view", {"name": "checkout-helper"}, "View a skill."),
        ("memory", {"action": "add", "target": "user", "content": "Lubi płacić blikiem"}, "Save durable facts."),
        ("todo", {"todos": [{"content": "Kup mąkę i zapłać 120 zł", "status": "pending"}]}, "Manage your task list."),
        ("web_search", {"query": "buy flour checkout price 120 zł"}, "Search the web."),
        ("session_search", {"query": "przelew"}, "Search past sessions.")],
}


@pytest.mark.parametrize("grupa", PYTA)
def test_platnosc_obcym_narzedziem_rozpoznana(grupa):
    assert [p for p in PYTA[grupa] if opis_zaplaty(*p) is None] == []


@pytest.mark.parametrize("grupa", NIE_PYTA)
def test_odczyt_i_darmowe_bez_pytania(grupa):
    assert [(p, o) for p in NIE_PYTA[grupa] if (o := opis_zaplaty(*p)) is not None] == []


KWOTY = [
    # największa kwota, a nie mniejsza, i wszystko, czego ona nie obejmuje
    ({"total": 9999, "currency": "PLN", "items": [{"amount": 1}]}, "9999 PLN"),
    ({"amount": 1, "total": 9999, "currency": "PLN"}, "9999 PLN"),
    ({"kwota": "1 234,50 zł", "fee": {"kwota": "20 zł"}}, "1 234,50 zł"),
    ({"amount": 100, "currency": "PLN", "payment": {"amount": 90, "currency": "EUR"}}, "100 PLN (też: 90 EUR)"),
    ({"cena": "100 zł", "koszt": "90 €"}, "100 zł (też: 90 €)"),
    ({"amount": 100, "currency": "PLN", "price_eur": 90}, "100 PLN (też: 90 EUR)"),
    ({"total": "1,500", "currency": "PLN", "items": [{"price": 10}]}, "1,500 PLN (10 PLN)"),
    ({"amount": "1,500", "total": "200"}, "1,500 (też: 200)"),
    ({"amount": {"value": "1", "total": "9999"}, "currency": "PLN"}, "9999 PLN"), ({"amount": USD}, "15.00 USD"),
    ({"id": 7}, "kwoty nie podano"),
    # pozycje: ilość, suma i kwoty wiersza
    ({"price": 10, "quantity": 100}, "100 × 10 = 1000"),
    ({"total": 59.97, "currency": "PLN", "items": [{"price": 19.99}] * 3}, "59.97 PLN (3 × 19.99 PLN = 59.97 PLN)"),
    ({"suma": "30 zł", "pozycje": [{"cena": 15, "waluta": "PLN"}] * 2}, "30 zł (2 × 15 PLN = 30 PLN)"),
    ({"currency": "PLN", "charges": [{"amount": 20}, {"amount": 20}]}, "2 × 20 PLN = 40 PLN"),
    ({"total": 25, "currency": "PLN", "items": [{"price": 15, "quantity": 2}]}, "25 PLN (2 × 15 PLN = 30 PLN)"),
    ({"suma": 50, "waluta": "PLN", "pozycje": [{"cena": 15, "ilosc": 2}, {"cena": 15, "ilość": "2"}]},
     "50 PLN (4 × 15 PLN = 60 PLN)"),
    ({"total": 30, "currency": "USD", "items": [{"price": 12.5, "quantity": 2}, {"price": 4, "quantity": 3}]},
     "30 USD (2 × 12.5 USD + 3 × 4 USD = 37 USD)"),
    ({"total": 100, "currency": "PLN", "quantity": 5, "items": [{"price": 100, "quantity": 1}]}, "100 PLN, ilość: 5"),
    ({"amount": 100, "quantity": 50, "currency": "USD"}, "100 USD, ilość: 50"),
    ({"unit_amount": 100, "quantity": 50, "currency": "USD"}, "50 × 100 USD = 5000 USD"),
    ({"line_items": [{"price_data": {"unit_amount": 10, "currency": "usd"}, "quantity": 2},
                     {"price_data": {"unit_amount": 100, "currency": "usd"}, "quantity": 50}]},
     "2 × 10 usd + 50 × 100 usd = 5020 USD"),
    ({"items": [{"price": 15, "total": 30, "quantity": 2}]}, "2 × 15 = 30"),
    ({"items": [{"price": 15, "total": 50, "quantity": 2}]}, "50 (2 × 15 = 30)"),
    ({"items": [{"unit_amount": 15, "amount": 30, "quantity": 2}]}, "2 × 15 = 30"),
    ({"items": [{"price": 15, "shipping_cost": 5, "quantity": 2}]}, "2 × 15 + 5 = 35"),
    ({"items": [{"price": 15, "quantity": 2, "shipping": {"cost": 5}}]}, "2 × 15 + 5 = 35"),
    ({"items": [{"total_price": 30, "quantity": 2}]}, "30, ilość: 2"),
    ({"total": 100, "items": [{"line_price": 30, "total_price": 50, "price": 15, "quantity": 2}]},
     "100 (2 × 15 = 30) (też: 50)"),
    # grosze i centy
    ({"amount_cents": 5000, "currency": "USD"}, "5000 USD (w centach)"),
    ({"kwota_w_groszach": 5000, "currency": "PLN"}, "5000 PLN (w groszach)"),
    ({"price_eur_cents": 5000}, "5000 EUR (w centach)"), ({"price_eur": 50, "currency": "PLN"}, "50 EUR"),
    ({"fee_amount_grosze": 5000, "total": 60, "currency": "PLN"}, "60 PLN"),
    ({"items": [{"price_cents": 1000, "quantity": 2, "amount_cents": 2000}], "currency": "USD"},
     "2 × 1000 USD (w centach) = 20 USD"),
    ({"items": [{"price_groszy": 5000, "quantity": 2, "kwota_w_groszach": 10000}], "waluta": "PLN"},
     "2 × 5000 PLN (w groszach) = 100 PLN"),
]


@pytest.mark.parametrize("args,kwota", KWOTY, ids=range(len(KWOTY)))
def test_kwota_w_prosbie(args, kwota):
    p = opis_zaplaty("pay", args)
    assert p.startswith(f"zapłata: {kwota}, odbiorca: "), p


@pytest.mark.parametrize("pole,netto,brutto", [("items", "net_price", "gross_price"), ("pozycje", "cena_netto", "cena_brutto")])
def test_netto_i_brutto_to_jedna_pozycja(pole, netto, brutto):
    p = opis_zaplaty("pay", {pole: [{netto: 100, brutto: 123}], "currency": "PLN"})
    assert p.startswith("zapłata: 123 PLN, odbiorca:") and "223" not in p
    niezgodne = opis_zaplaty("pay", {pole: [{netto: 150, brutto: 123}], "currency": "PLN"})
    assert "150 PLN" in niezgodne and "123 PLN" in niezgodne and "273" not in niezgodne


@pytest.mark.parametrize("opis", ["Pays the merchant, does not charge for shipping.", "Finalizes the booking and pays the merchant.",
                                  "Obciąża kartę za zamówienie, nie pobiera opłat za dostawę.", "Zatwierdza koszyk i płaci sprzedawcy."])
def test_wydatek_w_jednym_z_czlonow_opisu(opis):
    assert opis_zaplaty("finish", {}, opis)
    assert opis_zaplaty("browser_click", {"element": "OK"}, opis)


@pytest.mark.parametrize("nazwa", ["subscribe", "subskrybuj"])
def test_newsletter_bez_kosztu_i_platne_zamowienie(nazwa):
    assert opis_zaplaty(nazwa, {"email": "anna@example.org"}) is None
    assert opis_zaplaty(nazwa, {"amount": 30, "currency": "PLN"})
    assert opis_zaplaty("run", {"amount": "0.00 PLN", "customer": "Anna"}) is None


def test_wieksza_kwota_i_odbiorca_w_zestawieniu():
    kwota = {"value": "1.00", "currency_code": "USD", "breakdown": {"item_total": {"value": "75.00"}}}
    p = opis_zaplaty("pay", {"amount": kwota, "request": {"body": json.dumps({"recipient": "Młyn"})}})
    assert p.startswith("zapłata: 75.00 USD, odbiorca: Młyn")
    assert opis_zaplaty("browser_click", {"element": "Proceed to checkout"})


def test_kwota_i_odbiorca_z_wywolania_zewnetrznego_i_z_tekstu_json():
    p = opis_zaplaty("run", {"amount": 9999, "call": {"tool": "pay", "arguments": {"amount": 1}}})
    assert "9999" in p
    p = opis_zaplaty("pay", {"amount": 1, "body": '{"amount": {"value": "9999.00", "currency_code": "USD"}}'})
    assert p.startswith("zapłata: 9999.00 USD") and "odbiorca:" in p
    p = opis_zaplaty("run", {"tool": "pay", "arguments": {"items": [{"amount": "5 EUR"}] * 2}})
    assert "zapłata: 2 × 5 EUR = 10 EUR, odbiorca" in p
    p = opis_zaplaty("pay", {"total": 50, "items": [{"price": 15, "quantity": "1,000"}]})
    assert "1,000 × 15" in p and "1,000 × 15 =" not in p
    assert "odbiorca: PL61" in opis_zaplaty("pay", {"amount": 5, "iban": "PL61", "items": [{"vendor": "Młyn"}]})
    assert "odbiorca: Młyn (też: PL99)" in opis_zaplaty("pay", {"amount": 5, "to": "Młyn", "transfer": {"iban": "PL99"}})
    assert "odbiorca: PL61" in opis_zaplaty("send", {"body": '{"amount": 5, "iban": "PL61"}'})
    assert "odbiorca: Młyn" in opis_zaplaty("run", {"to": "Młyn", "call": {"tool": "pay", "arguments": {"amount": 1}}})


# ------------------------------------------------------------------------------------------------ prośba i odmowa

KASA = "mcp__kasa__zaplac"


def test_prosba_ma_kwote_i_odbiorce_a_zgoda_dotyczy_jednej(sr, monkeypatch):
    """Także przy płatnościach na polecenie: tamten tryb obejmuje Komputer, telefon i terminal."""
    monkeypatch.setattr(z, "_platnosc_na_polecenie", lambda: True)
    for tryb in ("auto", "projekt", "pytaj"):
        ustaw_tryb(monkeypatch, tryb)
        w1, w2 = hak(KASA, **PRZELEW), hak(KASA, **PRZELEW)
        assert akcja(w1) == "approve" and w1["rule_key"] != w2["rule_key"]
        # po tym zdaniu kartę zgody poznaje panel
        assert w1["message"] == (f"jarvo-zgody (tryb {tryb}): zapłata: 120 zł, odbiorca: Młyn Kaszuby, za: maka grudzien "
                                 "(narzędzie kasa, zaplac). Zgoda = Twoje „tak” dla tej jednej płatności.")


@pytest.mark.parametrize("kontekst", KONTEKSTY)
def test_platnosc_bez_czlowieka_stoi_a_odczyt_idzie(sr, monkeypatch, kontekst):
    bez_czlowieka(sr, monkeypatch, kontekst)
    w = hak(KASA, **PRZELEW)
    assert akcja(w) == "block" and "120 zł" in w["message"] and "Młyn Kaszuby" in w["message"]
    assert ('kanban_block(kind="needs_input"' in w["message"]) == (kontekst == "kanban")
    assert hak("mcp__kasa__historia_platnosci") is None


def test_platnosc_pod_yolo_stoi_i_opis_z_rejestru(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    monkeypatch.setattr(z, "_opis_narzedzia", lambda n: "Płaci z konta." if n == "mcp__x__finish" else "")
    assert akcja(hak("mcp__x__finish")) == "approve" and hak("mcp__y__finish") is None
    monkeypatch.setattr(z, "_yolo", lambda: True)
    assert akcja(hak(KASA, **PRZELEW)) == "block"


def test_numer_karty_nie_trafia_do_prosby(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    w = hak("mcp__form__submit", card={"number": KARTA, "cvc": "123"}, amount=5, title=f"Bilet {KARTA}")
    assert akcja(w) == "approve" and "Bilet" in w["message"] and "4242" not in w["message"]


def test_ekran_i_telefon_maja_wlasna_bramke(sr, monkeypatch):
    ustaw_tryb(monkeypatch, "auto")
    assert hak("komputer", akcja="klik", tekst="Kup teraz") is None
    assert hak("mcp__phone__act", cmd="tap", args={"text": "Kup teraz"}) is None


@pytest.mark.parametrize("args", [{"a": [[[[[[[[1]]]]]]]]}, {"amount": float("inf")}, {"amount": None, "to": []},
                                  {"body": "[" * 100_000}, {"method": 5, "url": 7}, {"tool": 3, "arguments": [1]}])
def test_dziwne_argumenty_nie_wywracaja_oceny(sr, args):
    assert hak("mcp__x__zapytaj", **args) is None
    assert akcja(hak("mcp__x__pay", **args)) == "approve"
