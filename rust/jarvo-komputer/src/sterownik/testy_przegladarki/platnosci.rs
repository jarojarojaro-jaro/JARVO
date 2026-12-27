//! Zakupy na lokalnych stronach testowych: polecenie właściciela, zgoda, karta z sejfu, 3-D Secure i pętla kroków.
//! Numer karty to publiczny numer testowy, a sklep, ramka płatności i bank są stronami z `komputer/strona_testowa`.

use super::*;
use crate::sterownik::{RADA_3DS, UKRYTA_KARTA, czas_epoch};
use crate::zgoda;
use serde_json::Map;
use std::collections::BTreeSet;

const KASA: &str = "https://sklep.jarvo.test/checkout.html";
const ZAPLAC: &str = "Zapłać 14,76 USD";
const WYNIK: &str = "document.getElementById('wynik').textContent";

fn blad(w: &Value) -> bool {
    w["isError"].as_bool().unwrap_or_else(|| panic!("brak isError: {w}"))
}

fn tekst(w: &Value) -> &str {
    w["content"][0]["text"]
        .as_str()
        .unwrap_or_else(|| panic!("brak treści: {w}"))
}

fn krok(k: &Mcp, nr: u64, krok: Value) -> Value {
    k.narzedzie("run_steps", json!({"window_id": nr, "steps": [krok]}))
}

fn klik(k: &Mcp, nr: u64, napis: &str) -> Value {
    krok(k, nr, json!({"click": {"text": napis}}))
}

/// Strona kasy przerysowuje przycisk: po „strona zmieniła się” agent klika ponownie.
fn klik_ponawiany(k: &Mcp, nr: u64, napis: &str) -> Value {
    let mut w = klik(k, nr, napis);
    for _ in 0..2 {
        if !(blad(&w) && tekst(&w).contains("strona zmieniła się")) {
            break;
        }
        w = klik(k, nr, napis);
    }
    w
}

fn wpisz_karte(k: &Mcp, nr: u64, karta: &str) -> Value {
    krok(k, nr, json!({"fill_card": {"card": karta}}))
}

fn zapisz_karte(t: &Proba, nazwa: &str, dane: Value) {
    fs::write(t.karty.join(format!("{nazwa}.json")), dane.to_string()).unwrap();
}

fn karta_floty(t: &Proba) {
    zapisz_karte(
        t,
        "floty",
        json!({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123", "imie": ""}),
    );
}

fn zapisz_zgode(t: &Proba, kwota: &str, odbiorca: &str, zrodlo: &str) -> Map<String, Value> {
    zgoda::zapisz_zgode_platnosci(&t.kanban, kwota, odbiorca, zrodlo, None, None, "", false).unwrap()
}

fn zgoda_ze_zrodla(t: &Proba, zrodlo: &str) -> Map<String, Value> {
    zgoda::zgoda_ze_zrodla(&t.kanban, zrodlo)
        .unwrap()
        .unwrap_or_else(|| panic!("nie ma zgody ze źródła {zrodlo}"))
}

fn platnosci(t: &Proba) -> Vec<Map<String, Value>> {
    t.wej._platnosci().unwrap()
}

/// Wartość pola wprost ze strony (także w ramce innej witryny), bez maski, którą migawka zakłada na dane karty.
fn wartosc_pola(t: &Proba, nr: u64, el: &Value) -> Value {
    let (sid, _) = el["element_token"].as_str().unwrap().rsplit_once(':').unwrap();
    let migawka = t.st.migawka(sid).unwrap();
    let (sesja, wezel, ramka) = &migawka.mapa[&el["element_index"].as_i64().unwrap()];
    let obiekt = t.st.obiekt(&t.okno(nr), sesja, *wezel, ramka.as_deref()).unwrap();
    t.st.js(sesja, &obiekt, "function(){ return this.value; }", &[], true)
        .unwrap()
}

fn ramki(t: &Proba, nr: u64) -> usize {
    let okno = t.okno(nr);
    okno.stan().ramki.len()
}

fn zaznaczony(el: &Value) -> bool {
    el["states"]
        .as_array()
        .is_some_and(|stany| stany.iter().any(|s| s == "checked"))
}

/// Migawka przez wejście z zasadami: cały wynik i elementy po etykiecie.
fn patrz(k: &Mcp, nr: u64) -> (Value, Value) {
    let w = k.narzedzie(
        "get_window_state",
        json!({"window_id": nr, "include_screenshot": false}),
    );
    assert!(!blad(&w), "{w}");
    let po: Map<String, Value> = w["structuredContent"]["elements"]
        .as_array()
        .unwrap()
        .iter()
        .filter_map(|e| {
            let etykieta = e["label"].as_str().filter(|s| !s.is_empty())?;
            Some((etykieta.to_owned(), e.clone()))
        })
        .collect();
    (w, Value::Object(po))
}

chrome!(nieoplacony_zakup_wymaga_sprawdzenia_stanu, t, {
    let nr = t.otworz(KASA);
    t.js(
        nr,
        "document.body.innerHTML='<h1>Nieopłacony zakup</h1><p>Masz 20 minut na płatność</p>'",
    );
    let (sc, _) = t.migawka(nr);
    assert!(sc["warning"].as_str().unwrap_or("").is_empty(), "{}", sc["warning"]);
    t.js(
        nr,
        "document.querySelector('p').textContent='Zamówienie jest ponownie dostępne do zakupu.'",
    );
    let (sc, _) = t.migawka(nr);
    let rada = sc["warning"].as_str().unwrap();
    assert!(rada.contains("Nie używaj starego linku"), "{rada}");
    let opis = crate::wtyczka::migawka::opis_migawki(&sc).unwrap();
    assert!(opis.join(" ").contains("blokady środków"));
});

/// Klik „Zapłać” idzie bez pytania tylko przy włączonym trybie i w turze, którą zaczął właściciel w tej rozmowie:
/// nie w innej, zatrzymanej, systemowej ani skończonej.
fn zakup_na_polecenie(t: &Proba, potwierdzenie: bool) {
    let stan = t.kanban.join("jarvo/state");
    fs::create_dir_all(&stan).unwrap();
    let db = rusqlite::Connection::open(stan.join("rozmowy.db")).unwrap(); // kolumny, które czyta zgoda.rs
    db.execute_batch(
        "CREATE TABLE wpisy(id, watek_id, rodzaj, klucz, utworzony_at);
         CREATE TABLE przebiegi(id, watek_id, wpis_id, agent, rola, zrodlo, lancuch_zrodlo, sesja_id, stan,
                                stop_lokalny, odlaczony);
         INSERT INTO przebiegi VALUES ('p_1', 'w_1', 'm_1', 'jarvo', 'rozmowa', 'wlasciciel', 'wpis', 'zakup',
                                       'pracuje', 0, 0);",
    )
    .unwrap();
    let klucz = potwierdzenie.then(|| {
        let z = zgoda::zapisz_zgode_platnosci(
            &t.kanban,
            "14,76 USD",
            "sklep.jarvo.test",
            "w_1:zakup",
            None,
            None,
            "jarvo",
            false,
        )
        .unwrap();
        z["id"].as_str().unwrap().to_owned()
    });
    db.execute(
        "INSERT INTO wpisy VALUES ('m_1', 'w_1', 'wlasciciel', ?1, ?2)",
        rusqlite::params![klucz, czas_epoch()],
    )
    .unwrap();
    let rozmowa_sesji = |sesja: &str| crate::wtyczka::ekran::rozmowa_sesji(Some(&json!(sesja)));
    let rozmowa = rozmowa_sesji("zakup");
    let polecenie = |rozmowa: &str| zgoda::polecenie_rozmowy(Some(t.kanban.as_path()), Some(rozmowa));
    let k = t.klient(
        Some(json!({"grupa": "test-zakup-0123456789", "rozmowa": rozmowa})),
        None,
    );

    let nr = t.otworz(KASA);
    let wybor = "DOKOŃCZ PŁATNOŚĆ";
    t.js(
        nr,
        &format!(
            r#"document.querySelector('#zaplac').textContent='Zapłać';
            document.querySelector('h1').insertAdjacentHTML('afterend',
            '<button onclick="this.textContent=123">{wybor}</button><button>Kup teraz</button><button>BLIK</button>')"#
        ),
    );
    let klik = |napis: &str| klik_ponawiany(&k, nr, napis);

    let w = klik("Zapłać");
    assert!(blad(&w), "tryb wyłączony: {w}");
    let tryb = t.kanban.join("jarvo/konfig/platnosci-na-polecenie");
    fs::create_dir_all(tryb.parent().unwrap()).unwrap();
    fs::write(&tryb, "").unwrap();
    let odp = t
        .wej
        .polecenie(&json!({"polecenie": "stan", "rozmowa": rozmowa}), None)
        .unwrap();
    assert_eq!(
        crate::wtyczka::obsluz::stan_odp(&odp).get("platnosci_na_polecenie"),
        Some(&json!(true)),
        "{odp}"
    );
    assert_eq!(polecenie(&rozmowa_sesji("inna")), None);
    db.execute("UPDATE przebiegi SET stop_lokalny=1", []).unwrap();
    assert_eq!(polecenie(&rozmowa), None);
    db.execute("UPDATE przebiegi SET stop_lokalny=0, zrodlo='system'", [])
        .unwrap();
    assert_eq!(polecenie(&rozmowa), None);
    db.execute("UPDATE przebiegi SET zrodlo='wlasciciel'", []).unwrap();
    let w = klik("Kup teraz");
    assert!(!blad(&w), "{w}");
    let w = klik(wybor);
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, "document.querySelector('button').textContent"), "123");
    assert!(platnosci(t).is_empty(), "wybór płatności to jeszcze nie próba");

    // Kasa jarvo-platnosci.test nie jest sklepem ze zgody: płatność idzie na polecenie właściciela.
    t.wej
        .zapisz_platnosc(
            "jarvo-platnosci.test",
            "Inne zamówienie",
            "",
            false,
            "",
            None,
            Some("poprzednie"),
            || Ok(()),
        )
        .unwrap();
    t.js(
        nr,
        "document.querySelectorAll('button')[2].onclick=()=>{
            location.href='https://jarvo-platnosci.test/checkout.html'}; true",
    );
    let w = klik("BLIK");
    assert!(!blad(&w), "{w}");
    let w = t.wywolaj("wait_for", json!({"window_id": nr, "text": "14,76 USD"}));
    assert_eq!(w["structuredContent"]["ok"], true, "{w}");
    assert_eq!(t.okno(nr).stan().url, "https://jarvo-platnosci.test/checkout.html");
    t.js(nr, "document.querySelector('#zaplac').textContent='Zapłać'");
    let w = klik("Zapłać");
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, WYNIK), "Płatność wysłana");

    // Decyzja JARO 19.12: na jego polecenie żadnej blokady, tylko zapis; po zużyciu klikniętej zgody dalsze kroki tej
    // samej tury (kod 3-D Secure, ponowienie, CVV) idą jak zwykłe polecenie.
    t.js(
        nr,
        r#"document.body.insertAdjacentHTML('afterbegin',
            '<input autocomplete="one-time-code" aria-label="Potwierdź płatność">')"#,
    );
    let w = klik("Potwierdź płatność");
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, "document.activeElement.autocomplete"), "one-time-code");
    let w = klik("Zapłać");
    assert!(!blad(&w), "{w}");

    // Po 3-D Secure Allegro pyta o samo CVV i „Potwierdź płatność”.
    karta_floty(t);
    t.js(
        nr,
        r#"document.body.innerHTML='<form onsubmit="document.title=\'wyslane\';return false">'
            + '<label>CVV (trzycyfrowy kod na odwrocie karty)<input id="c"></label>'
            + '<button type="button" onclick="this.textContent=1">Potwierdź płatność</button>'
            + '<button>Zapłać</button></form>'"#,
    );
    let w = wpisz_karte(&k, nr, "floty");
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, "document.getElementById('c').value"), "123", "{w}");
    let w = klik("Potwierdź płatność");
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, "document.querySelector('button').textContent"), "1", "{w}");
    t.js(nr, "document.getElementById('c').focus()");
    let w = krok(&k, nr, json!({"press_key": {"key": "Return"}}));
    assert!(!blad(&w), "{w}");
    assert_eq!(t.js(nr, "document.title"), "wyslane", "Enter w kasie: {w}");

    let wpisy = platnosci(t);
    let polecenia: Vec<&str> = wpisy.iter().map(|x| x["polecenie"].as_str().unwrap()).collect();
    assert_eq!(polecenia.len(), 6, "Enter w kasie też jest w historii: {polecenia:?}");
    assert_eq!(polecenia[0], "poprzednie");
    let nowe: BTreeSet<&str> = polecenia[1..].iter().copied().collect();
    let oczekiwane: BTreeSet<&str> = klucz.as_deref().into_iter().chain(["p_1"]).collect();
    assert_eq!(nowe, oczekiwane);
    if klucz.is_some() {
        assert!(!zgoda_ze_zrodla(t, "w_1:zakup")["uzyta_at"].is_null());
    }
    db.execute("UPDATE przebiegi SET stan='gotowe'", []).unwrap();
    let w = klik("Zapłać");
    assert_eq!(w["structuredContent"]["decision"], "czlowiek", "tura skończona: {w}");
}

chrome!(zakup_na_polecenie_w_rozmowie_bez_zgody_z_panelu, t, {
    zakup_na_polecenie(&t, false);
});

chrome!(zakup_na_polecenie_w_rozmowie_ze_zgoda_z_panelu, t, {
    zakup_na_polecenie(&t, true);
});

// fill_card: karta z sejfu po nazwie wpisu w polach karty w ramce z innej witryny (jak Stripe), bez numeru w wyniku;
// bez zgody `platnosc` krok właściciela i pola puste. Klik płatności po wpisaniu karty zostaje zapisany, a drugi na tej
// samej stronie robi właściciel (8.12: kolejne karty kanbana kupowały plan już opłacony).
chrome!(
    karta_z_sejfu_w_ramce_tylko_ze_zgoda_i_druga_platnosc_robi_wlasciciel,
    t,
    {
        zapisz_karte(
            &t,
            "testowa",
            json!({"numer": "4242 4242 4242 4242", "waznosc": "12/2031", "cvc": "123", "imie": "Jarvo Agent",
                   "bez_zgody": false}),
        );
        let nr = t.otworz(KASA);
        let k = t.klient(None, Some(("t_test", "default")));
        let numer_pusty = || {
            let (_, el) = t.migawka(nr);
            assert!(el["Card number"].is_object(), "{el}");
            el["Card number"]["value"].as_str().unwrap_or("").is_empty()
        };

        let w = wpisz_karte(&k, nr, "testowa");
        assert_eq!(w["structuredContent"]["decision"], "czlowiek", "{w}");
        assert!(numer_pusty(), "bez zgody nic nie wpisane");

        // Zgoda kliknięta przez właściciela w panelu, ale na inny sklep: karta dalej zostaje w sejfie.
        let inna = zapisz_zgode(&t, "14,76 USD", "inny-sklep.example", "w_1:m_1");
        let w = wpisz_karte(&k, nr, "testowa");
        assert_eq!(w["structuredContent"]["decision"], "czlowiek", "{w}");
        assert!(
            w.to_string()
                .contains("płatność w inny-sklep.example, a ta strona to jarvo.test"),
            "{w}"
        );
        assert!(numer_pusty(), "zgoda na inny sklep: nic nie wpisane");

        zgoda::zuzyj_zgode_platnosci(&t.kanban, inna["id"].as_str().unwrap(), None, "", Some(1.0)).unwrap();
        let zgoda = zapisz_zgode(&t, "14,76 USD", "jarvo.test", "w_1:m_2");
        let wybor = "WYBIERZ DOSTAWĘ I PŁATNOŚĆ";
        t.js(
            nr,
            &format!("document.querySelector('h1').insertAdjacentHTML('afterend','<button>{wybor}</button>')"),
        );
        let w = klik(&k, nr, wybor);
        assert!(!blad(&w) && platnosci(&t).is_empty(), "{w}");
        assert!(zgoda_ze_zrodla(&t, "w_1:m_2")["uzyta_at"].is_null());

        let w = wpisz_karte(&k, nr, "testowa");
        let calosc = w.to_string();
        assert!(!blad(&w), "{}", w["structuredContent"]["steps"]);
        assert!(
            calosc.contains("końcówka 4242") && calosc.contains("numer, ważność, CVC, imię i nazwisko"),
            "{calosc}"
        );
        assert!(!calosc.contains("4242 4242 4242 4242") && !calosc.contains("4242424242424242"));

        let (_, el) = t.migawka(nr); // migawka dla agenta: wartości karty ukryte (12.12 przegląd)
        for pole in ["Card number", "Expiration", "CVC"] {
            assert_eq!(el[pole]["value"], UKRYTA_KARTA, "{pole}");
        }
        assert_eq!(el["Cardholder name"]["value"], "Jarvo Agent");
        for (pole, wartosc) in [
            ("Card number", "4242 4242 4242 4242"),
            ("Expiration", "12/31"),
            ("CVC", "123"),
        ] {
            assert_eq!(wartosc_pola(&t, nr, &el[pole]), wartosc, "{pole} na stronie");
        }
        let wpisy = Value::Array(t.dziennik()).to_string();
        assert!(!wpisy.contains("4242"), "{wpisy}");
        assert!(wpisy.contains("karta z sejfu „testowa”"), "{wpisy}");

        for klawisz in ["Return", "space", " "] {
            t.js(
                nr,
                "Array.from(document.querySelectorAll('button')).find(b => b.textContent.includes('Zapłać')).focus()",
            );
            let w = k.narzedzie(
                "press_key",
                json!({"pid": t.pid, "window_id": nr, "key": klawisz, "delivery_mode": "foreground"}),
            );
            assert_eq!(w["structuredContent"]["rule"], "platnosc_klik", "„{klawisz}”: {w}");
            assert_eq!(t.js(nr, WYNIK), "", "„{klawisz}”");
        }
        assert!(zgoda_ze_zrodla(&t, "w_1:m_2")["uzyta_at"].is_null());

        let w = klik(&k, nr, ZAPLAC);
        assert!(!blad(&w) && w.to_string().contains("Zapisano próbę płatności"), "{w}");
        assert_eq!(t.js(nr, WYNIK), "Płatność wysłana");
        let uzyta = zgoda_ze_zrodla(&t, "w_1:m_2"); // jedna płatność na zgodę
        assert_eq!(uzyta["id"], zgoda["id"]);
        assert_eq!(uzyta["uzyta_przez"], "t_test");
        assert!(
            uzyta["wazna_do"].as_f64().unwrap()
                <= uzyta["uzyta_at"].as_f64().unwrap() + jarvo_fundament::zgody_platnosci::DOKONCZENIE_PLATNOSCI_S,
            "{uzyta:?}"
        );

        t.js(nr, "document.getElementById('wynik').textContent = ''");
        let w = klik(&k, nr, ZAPLAC);
        let sc = &w["structuredContent"];
        assert_eq!(sc["decision"], "czlowiek", "{sc}");
        assert_eq!(sc["rule"], "platnosc_byla", "{sc}");
        let komunikat = sc["steps"][0]["message"].as_str().unwrap();
        for fragment in ["historię karty", "Wynik nieznany", "Nie ponawiaj"] {
            assert!(komunikat.contains(fragment), "{komunikat}");
        }
        assert_eq!(t.js(nr, WYNIK), "");
    }
);

// 12.12 JARO: „każę mu użyć karty, to ma użyć karty”, „ma działać wszędzie i zawsze”: karta z sejfu (także stary wpis
// bez pola `bez_zgody`) idzie bez kliknięcia zgody, numer dalej nie wychodzi w wyniku; wpis `bez_zgody: false` czeka
// na właściciela.
chrome!(karta_z_sejfu_wpisana_bez_klikniecia_zgody, t, {
    karta_floty(&t);
    zapisz_karte(
        &t,
        "zwykla",
        json!({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "123", "bez_zgody": false}),
    );
    let nr = t.otworz(KASA);
    let k = t.mcp();

    let w = wpisz_karte(&k, nr, "zwykla");
    assert_eq!(
        w["structuredContent"]["decision"], "czlowiek",
        "wpis z kliknięciem: {w}"
    );
    let w = wpisz_karte(&k, nr, "floty");
    let calosc = w.to_string();
    assert!(!blad(&w) && calosc.contains("końcówka 4242"), "{calosc}");
    assert!(!calosc.contains("4242424242424242"), "{calosc}");
    let (_, el) = t.migawka(nr);
    assert_eq!(wartosc_pola(&t, nr, &el["Card number"]), "4242 4242 4242 4242");
    assert_eq!(wartosc_pola(&t, nr, &el["CVC"]), "123");
    let wpisy = Value::Array(t.dziennik()).to_string();
    assert!(
        wpisy.contains("karta z sejfu „floty” na polecenie właściciela"),
        "{wpisy}"
    );

    // Karta wpisana tu nie płaci bez kliknięcia w innym oknie, pod innym adresem ani w innym serwisie.
    let klucz = k.sesja.klucz_ekranu();
    assert!(t.wej.karta_bez_klikania(Some(&klucz), Some(nr), KASA));
    assert!(!t.wej.karta_bez_klikania(Some(&klucz), Some(nr + 1), KASA));
    for adres in [
        "https://sklep.jarvo.test/checkout.html?inne",
        "https://pay.jarvo.test/x",
        "https://inny-sklep.example/pay",
        "https://checkout.stripe.com/c/pay/drugi",
    ] {
        assert!(!t.wej.karta_bez_klikania(Some(&klucz), Some(nr), adres), "{adres}");
    }
    assert!(!t.wej.karta_bez_klikania(None, Some(nr), KASA));

    // Przycisk płatności po karcie z sejfu też bez kliknięcia (12.12 Docker: „Subscribe” czekał na właściciela).
    let w = klik(&k, nr, ZAPLAC);
    assert!(!blad(&w) && w.to_string().contains("Zapisano próbę płatności"), "{w}");
    assert_eq!(platnosci(&t).last().unwrap()["z_sejfu"], true);
    t.js(nr, "document.getElementById('wynik').textContent = ''");
    // Samo powtórzenie w tej samej pracy nie jest dowodem odrzucenia próby.
    let w = klik(&k, nr, ZAPLAC);
    assert_eq!(w["structuredContent"]["rule"], "platnosc_byla", "{w}");

    zapisz_zgode(&t, "0 USD", "jarvo.test", "w_9:m_9");
    let w = klik(&k, nr, ZAPLAC);
    assert_eq!(w["structuredContent"]["rule"], "platnosc_kwota", "{w}");
    assert_eq!(t.js(nr, WYNIK), "");
    zapisz_zgode(&t, "14,77 USD", "jarvo.test", "w_9:inna");
    let w = klik(&k, nr, ZAPLAC);
    assert_eq!(w["structuredContent"]["rule"], "platnosc_kwota", "{w}");
    assert_eq!(t.js(nr, WYNIK), "");
    assert!(zgoda_ze_zrodla(&t, "w_9:inna")["uzyta_at"].is_null());
    zapisz_zgode(&t, "14,76 USD", "jarvo.test", "w_9:m_10");
    let w = klik(&k, nr, ZAPLAC);
    assert!(!blad(&w) && w.to_string().contains("Zapisano próbę płatności"), "{w}");
});

fn blad_wpisania_nie_uprawnia(t: &Proba, paczka: bool) {
    karta_floty(t);
    let nr = t.otworz(KASA);
    let k = t.mcp();
    t.js(nr, "document.querySelectorAll('iframe,input').forEach(e=>e.remove())");
    let w = if paczka {
        wpisz_karte(&k, nr, "floty")
    } else {
        k.narzedzie("fill_card", json!({"window_id": nr, "card": "floty"}))
    };
    assert!(blad(&w) && w.to_string().contains("pola numeru"), "{w}");
    assert!(!t.wej.karta_bez_klikania(Some(&k.sesja.klucz_ekranu()), Some(nr), KASA));
    let w = klik(&k, nr, ZAPLAC);
    assert_eq!(w["structuredContent"]["decision"], "czlowiek", "{w}");
    assert!(platnosci(t).is_empty());
}

chrome!(blad_wpisania_z_sejfu_w_paczce_nie_uprawnia_do_klikniecia, t, {
    blad_wpisania_nie_uprawnia(&t, true);
});

chrome!(
    blad_wpisania_z_sejfu_osobnym_narzedziem_nie_uprawnia_do_klikniecia,
    t,
    {
        blad_wpisania_nie_uprawnia(&t, false);
    }
);

chrome!(odmowa_po_wpisaniu_danych_blokuje_sejf_i_klik, t, {
    karta_floty(&t);
    let nr = t.otworz(KASA);
    let k = t.mcp();
    let w = wpisz_karte(&k, nr, "floty");
    assert!(!blad(&w), "{w}");
    zgoda::zapisz_zgode_platnosci(&t.kanban, "14,76 USD", "jarvo.test", "w:p", None, None, "", true).unwrap();
    let w = klik(&k, nr, ZAPLAC);
    assert!(blad(&w) && platnosci(&t).is_empty(), "{w}");
    assert_eq!(t.js(nr, WYNIK), "");
    let w = wpisz_karte(&k, nr, "floty");
    assert_eq!(w["structuredContent"]["rule"], "platnosc_wstrzymana", "{w}");
});

// 17.12 płatność ElevenLabs przez Stripe kartą SolCard: okno 3-D Secure banku (UQPAY) to ramka z trzeciej witryny
// w ramce płatności z innej witryny, a tryby to własne kółka wyboru nad ukrytymi <input type=radio>. Migawka
// pokazywała przy wyborze trybu samo `list item „”`, klik każdym elementem ramki banku kończył się „nie da się ustalić
// położenia ramki elementu”, a martwe sesje ramek z ramek zostawały w karcie. Pole wyboru 0×0 i przykryte swoją
// etykietą zaznacza klik w etykietę, także na samej stronie banku; zwykły checkout jest bez rady.
chrome!(okno_3ds_banku_w_ramce_ramki_platnosci_czytelne_i_klikalne, t, {
    let email = "Get One-Time Passcode sent to my email: ***xyz@gmail.com";
    let nr = t.otworz("https://sklep.jarvo.test/platnosc_3ds.html");
    let k = t.mcp();
    let przejdz = |adres: &str| {
        let w = k.narzedzie("navigate", json!({"window_id": nr, "url": adres}));
        assert!(!blad(&w), "{adres}: {w}");
    };
    let okno_banku = || {
        let w = t.wywolaj(
            "wait_for",
            json!({"window_id": nr, "text": "Select an authentication mode"}),
        );
        assert_eq!(w["structuredContent"]["ok"], true, "{w}");
    };
    let kliknij = |el: &Value| k.narzedzie("click", json!({"window_id": nr, "element_token": el["element_token"]}));

    okno_banku();
    assert_eq!(
        ramki(&t, nr),
        2,
        "ramka płatności i okno banku w niej to dwa osobne procesy"
    );
    let (w, el) = patrz(&k, nr);
    assert_eq!(el[email]["role"], "label", "{el}");
    assert_eq!(
        el["Get One-Time Passcode sent to my phone: ***789"]["role"], "label",
        "{el}"
    );
    assert_eq!(el["Next"]["role"], "link", "{el}");
    assert_eq!(el["Cancel"]["role"], "link", "{el}");
    assert_eq!(w["structuredContent"]["warning"], RADA_3DS);
    assert_eq!(w["content"].as_array().unwrap().last().unwrap()["text"], RADA_3DS);
    let opis = crate::wtyczka::migawka::opis_migawki(&w["structuredContent"]).unwrap();
    assert!(opis.iter().any(|wiersz| wiersz == RADA_3DS));

    let w = kliknij(&el[email]);
    assert_eq!(w["structuredContent"]["effect"], "confirmed", "{w}");
    let cele: Vec<Value> = t
        .dziennik()
        .into_iter()
        .filter(|x| x["narzedzie"] == "click")
        .map(|x| x["cel"].clone())
        .collect();
    assert_eq!(cele, [json!(format!("label „{email}”"))]);
    let (_, el) = patrz(&k, nr);
    assert!(zaznaczony(&el[email]), "{}", el[email]);

    let w = kliknij(&el["Next"]);
    assert_eq!(w["structuredContent"]["effect"], "confirmed", "{w}");
    assert!(tekst(&w).contains("entry „One-Time Passcode”"), "{w}");
    let (_, el) = patrz(&k, nr);
    assert!(
        el.get("We sent a One-Time Passcode to your email ***xyz@gmail.com.")
            .is_some(),
        "{el}"
    );
    assert_eq!(el["Submit"]["role"], "push button", "{el}");
    let w = k.narzedzie(
        "type_text",
        json!({"window_id": nr, "element_token": el["One-Time Passcode"]["element_token"], "text": "123456"}),
    );
    assert_eq!(w["structuredContent"]["effect"], "confirmed", "{w}");
    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "steps": [{"click": {"element_token": el["Submit"]["element_token"]}}],
               "observe": true}),
    );
    let sc = &w["structuredContent"];
    assert!(!blad(&w), "{sc}");
    assert!(
        sc["steps"][0]["message"]
            .as_str()
            .unwrap()
            .contains("status bar „Transaction verified”"),
        "{sc}"
    );
    assert_eq!(sc["observation"]["warning"], RADA_3DS);
    assert!(tekst(&w).contains(RADA_3DS), "{w}");

    for adres in [
        "https://sklep.jarvo.test/platnosc_3ds.html?wybor=zero",
        "https://sklep.jarvo.test/platnosc_3ds.html?wybor=pod",
        "https://jarvo-bank.test/3ds_bank.html?wybor=pod",
    ] {
        przejdz(adres);
        okno_banku();
        let (_, el) = patrz(&k, nr);
        assert_eq!(el[email]["role"], "radio button", "{adres}: {el}");
        let w = kliknij(&el[email]);
        assert_eq!(w["structuredContent"]["effect"], "confirmed", "{adres}: {w}");
        let (_, el) = patrz(&k, nr);
        assert!(zaznaczony(&el[email]), "{adres}: {}", el[email]);
    }

    przejdz(KASA);
    czekaj(5.0, || ramki(&t, nr) == 1); // martwa sesja okna banku nie zostaje w karcie
    let (w, el) = patrz(&k, nr);
    assert!(el.get("Card number").is_some(), "{el}");
    let sc = &w["structuredContent"];
    assert!(sc.get("warning").is_none(), "{}", sc["warning"]);
});

// 8.12 pracownik 3 razy z rzędu: navigate higgsfield.ai → klik „Account menu” → navigate…, bez sygnału od Komputera.
// Trzecie powtórzenie ciągu z przejściem pod adres dostaje „to już było”, piąte odmowę `petla`.
chrome!(ten_sam_ciag_z_przejsciem_to_juz_bylo_a_potem_odmowa, t, {
    let adres = "https://sklep.jarvo.test/sklep.html";
    let nr = t.otworz(adres);
    let k = t.mcp();
    let wyniki: Vec<Value> = (0..5)
        .map(|_| {
            k.narzedzie(
                "run_steps",
                json!({"window_id": nr, "steps": [{"navigate": {"url": adres}}, {"click": {"text": "Pokaż baner"}}]}),
            )
        })
        .collect();
    assert!(!wyniki[1].to_string().contains("To już było"), "{}", wyniki[1]);
    assert!(wyniki[2].to_string().contains("To już było"), "{}", wyniki[2]);
    let sc = &wyniki[4]["structuredContent"];
    assert_eq!(sc["rule"], "petla", "{sc}");
    assert_eq!(sc["failed_step"], 1, "{sc}");
    assert!(t.dziennik().iter().any(|x| x["zasada"] == "petla"));
});

// Karta w ramce innej domeny (jak u pośrednika): jawne pola są na zrzucie zamazane tam, gdzie leżą w oknie, a reszta
// strony zostaje widoczna.
chrome!(zrzut_zamazuje_pola_karty_w_ramce_innej_domeny, t, {
    karta_floty(&t);
    let nr = t.otworz(KASA);
    let k = t.mcp();
    let w = wpisz_karte(&k, nr, "floty");
    assert!(!blad(&w), "{w}");
    let (_, el) = t.migawka(nr);
    for narzedzie in ["get_window_state", "get_desktop_state"] {
        let w = k.narzedzie(narzedzie, json!({"window_id": nr}));
        let px = hasla::Obraz::z_base64(hasla::obraz_z_odpowiedzi(&w).expect("zrzut ekranu"));
        for pole in ["Card number", "Expiration", "CVC"] {
            let (x, y) = formularz::srodek(&el[pole]);
            assert_eq!(px.piksel(x as usize, y as usize), px.maska(), "{narzedzie}: {pole}");
        }
        assert_ne!(px.piksel(3, 3), px.maska(), "{narzedzie}: róg strony bez pola karty");
        let (x, y) = formularz::srodek(&el["Cardholder name"]);
        assert_ne!(
            px.piksel(x as usize, y as usize),
            px.maska(),
            "{narzedzie}: pole bez danych karty"
        );
    }
});

// Po wpisaniu karty ceny, adresy i pola, które tylko zawierają cyfry CVC, zostają czytelne w migawce i na zrzucie,
// także w innym oknie, a CVC i data ważności nie wychodzą żadną drogą.
chrome!(cyfry_cvc_w_cenie_i_adresie_zostaja_czytelne_po_wpisaniu_karty, t, {
    zapisz_karte(
        &t,
        "floty",
        json!({"numer": "4242424242424242", "waznosc": "12/31", "cvc": "739", "imie": ""}),
    );
    let nr = t.otworz(KASA);
    let k = t.mcp();
    let w = wpisz_karte(&k, nr, "floty");
    assert!(!blad(&w), "{w}");
    let (kasa, el) = patrz(&k, nr);
    for pole in ["Card number", "Expiration", "CVC"] {
        assert_eq!(el[pole]["value"], UKRYTA_KARTA, "{pole}: {el}");
    }
    let pola = kasa["structuredContent"]["elements"].as_array().unwrap();
    let napisy = pola.iter().flat_map(|e| [&e["label"], &e["value"]]);
    for napis in napisy.filter_map(Value::as_str).chain([tekst(&w), tekst(&kasa)]) {
        for slad in ["739", "12/31", "4242 4242"] {
            assert!(!napis.contains(slad), "{slad}: {napis}");
        }
    }

    let nr = t.otworz("https://sklep.jarvo.test/dluga.html?zamowienie=17394");
    t.js(
        nr,
        "document.body.insertAdjacentHTML('afterbegin', '<input aria-label=Kwota value=\"1739,00\">\
         <button>Dodaj za 739,00 zł</button>'); 1",
    );
    let w = k.narzedzie("get_window_state", json!({"window_id": nr}));
    let sc = &w["structuredContent"];
    assert!(
        sc["url"].as_str().unwrap().ends_with("?zamowienie=17394"),
        "{}",
        sc["url"]
    );
    let elementy = sc["elements"].as_array().unwrap();
    let znajdz = |napis: &str| {
        elementy
            .iter()
            .find(|e| e["label"] == napis)
            .unwrap_or_else(|| panic!("{napis}: {sc}"))
    };
    znajdz("Dodaj za 739,00 zł");
    let kwota = znajdz("Kwota");
    assert_eq!(kwota["value"], "1739,00");
    assert!(hasla::obraz_z_odpowiedzi(&w).is_some(), "{sc}");
    assert_eq!(
        t.st.pola_z_jawnym_haslem(&t.okno(nr)),
        (Vec::new(), false),
        "pole kwoty zamazane"
    );
    t.js(nr, "document.querySelector('[aria-label=Kwota]').value = '739'");
    assert_eq!(
        t.st.pola_z_jawnym_haslem(&t.okno(nr)).0.len(),
        1,
        "samo CVC w polu dalej zamazane"
    );
});
