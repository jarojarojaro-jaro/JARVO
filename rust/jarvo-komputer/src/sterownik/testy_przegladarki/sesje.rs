//! Sesje agenta na prawdziwej przeglądarce: dowód kroku, cel napisem, czekanie, przejścia, pola daty, osobne okna
//! rozmów, ręka i odcisk przeglądarki oraz paragon przejścia w skrypcie strony.

use super::*;
use std::collections::HashSet;

fn strona(plik: &str) -> String {
    format!("https://sklep.jarvo.test/{plik}")
}

fn dane(w: &Value) -> &Value {
    &w["structuredContent"]
}

fn napis(v: &Value) -> &str {
    v.as_str().unwrap_or_else(|| panic!("to nie napis: {v}"))
}

fn lista(v: &Value) -> &[Value] {
    v.as_array().unwrap_or_else(|| panic!("to nie lista: {v}"))
}

fn liczba(v: &Value) -> f64 {
    v.as_f64().unwrap_or_else(|| panic!("to nie liczba: {v}"))
}

fn udane(w: &Value) {
    assert!(w["isError"].as_bool() != Some(true), "{w}");
}

fn odmowa(w: &Value) {
    assert_eq!(w["isError"], true, "{w}");
}

fn adres(t: &Proba, nr: u64) -> String {
    t.okno(nr).stan().url.clone()
}

/// Decyzje zasad z wpisów dziennika, które spełniają warunek, od najstarszego.
fn decyzje(t: &Proba, warunek: impl Fn(&Value) -> bool) -> Vec<String> {
    let wpisy = t.dziennik();
    let pasujace = wpisy.iter().filter(|x| warunek(x));
    pasujace.map(|x| napis(&x["decyzja"]).to_owned()).collect()
}

// Krok mówi, co potwierdził odczyt strony: pole, które zmieniło zapis, ma wpis, a obcięte go nie ma, choć strona się
// zmieniła; uparte pole wyboru i martwy przycisk są bez skutku. Przycisk bez nazwy i bliźniak mają położenie.
chrome!(dowod_kroku_z_odczytu_pola_i_stanu_a_brak_skutku_nazwany, t, {
    let nr = t.otworz(&strona("dowod.html"));
    let k = t.mcp();
    let w = k.narzedzie(
        "get_window_state",
        json!({"window_id": nr, "include_screenshot": false}),
    );
    let sc = dane(&w);
    let przyciski: Vec<&Value> = lista(&sc["elements"])
        .iter()
        .filter(|e| e["role"] == "push button")
        .collect();
    let ikona = przyciski
        .iter()
        .find(|e| e["label"].as_str().is_none_or(str::is_empty))
        .expect("przycisk bez nazwy");
    assert!(napis(&ikona["near"]).starts_with("na prawo od „Bez skutku”"), "{ikona}");
    let dodaj: Vec<&str> = przyciski
        .iter()
        .filter(|e| e["label"] == "Dodaj")
        .map(|e| napis(&e["near"]))
        .collect();
    assert_eq!(dodaj.len(), 2, "{dodaj:?}");
    assert!(dodaj[0].contains("Kubek"), "{dodaj:?}");
    assert!(!dodaj[1].contains("Kubek") && dodaj[1].contains("Talerz"), "{dodaj:?}");

    let kroki = [
        json!({"type_text": {"name": "Kod pocztowy", "text": "00950"}}),
        json!({"type_text": {"name": "Skrót", "text": "ABCD"}}),
        json!({"set_value": {"name": "Dzień", "role": "date", "value": "2027-01-20"}}),
        json!({"set_value": {"name": "Dostawa", "value": "p"}}),
        json!({"click": {"name": "Zgoda", "role": "checkbox"}}),
        json!({"click": {"name": "Uparta zgoda", "role": "checkbox"}}),
        json!({"click": {"name": "Bez skutku"}}),
        json!({"click": {"element_index": ikona["element_index"]}}),
    ];
    // pole z inną treścią niż wpisana zatrzymuje paczkę przed następnym krokiem
    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "snapshot_id": sc["snapshot_id"], "steps": &kroki[..3]}),
    );
    odmowa(&w);
    let r = lista(&dane(&w)["steps"]);
    assert_eq!(r.len(), 2, "{w}");
    assert_eq!(r[0]["proof"]["confirmed"], true, "{w}");
    assert_eq!(r[1]["proof"]["confirmed"], false, "{w}");
    assert!(napis(&r[0]["proof"]["text"]).contains("00-950"), "{w}");
    assert!(napis(&r[1]["proof"]["text"]).contains("„ABC”"), "{w}");

    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "snapshot_id": sc["snapshot_id"], "steps": &kroki[2..]}),
    );
    assert_eq!(w["isError"], false, "{w}");
    let r = dane(&w);
    assert_eq!(r["unconfirmed"], json!([3, 4]), "{w}");
    assert!(napis(&r["message"]).contains("bez potwierdzonego skutku: 4, 5"), "{w}");
    for (i, stan) in [(2, true), (3, false)] {
        let dowod = &r["steps"][i]["proof"];
        assert_eq!(dowod["confirmed"], stan, "{w}");
        assert_eq!(dowod["state"], stan, "{w}");
    }
    let tekst = napis(&w["content"][0]["text"]);
    assert!(tekst.contains("bez nazwy (na prawo od „Bez skutku”"), "{tekst}");

    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "stop_on": "unconfirmed", "steps": [
            {"click": {"name": "Bez skutku"}},
            {"set_value": {"name": "Dostawa", "value": "Kurier"}}
        ]}),
    );
    odmowa(&w);
    assert_eq!(dane(&w)["executed"], 1, "{w}");
    assert_eq!(t.js(nr, "document.getElementById('dostawa').value"), "p");
});

// Jedno kliknięcie „Potwierdź, że jesteś człowiekiem” na stronę; drugie i każde po nieudanej weryfikacji (także
// w nowej sesji zadania) to odmowa z drogą Komputer → telefon floty → właściciel.
chrome!(
    okienko_jestem_czlowiekiem_raz_na_strone_potem_telefon_i_wlasciciel,
    t,
    {
        let nr = t.otworz(&strona("weryfikacja.html"));
        let krok = json!({"click": {"text": "Potwierdź, że jesteś człowiekiem", "role": "checkbox"}});
        let zaznaczone = "document.getElementById('czlowiek').checked";
        // obie sesje to jedno zadanie (jedno okno)
        let zadanie = json!({"grupa": format!("p1-{}", "e".repeat(32))});

        let k = t.klient(Some(zadanie.clone()), None);
        let w = k.narzedzie("run_steps", json!({"window_id": nr, "steps": [&krok]}));
        assert_eq!(w["isError"], false, "{w}");
        assert_eq!(t.js(nr, zaznaczone), true);
        let w = k.narzedzie("run_steps", json!({"window_id": nr, "steps": [&krok]}));
        drop(k);
        odmowa(&w);
        let sc = dane(&w);
        assert_eq!(sc["code"], "zablokowane", "{sc}");
        assert_eq!(sc["rule"], "weryfikacja_czlowieka", "{sc}");
        assert_eq!(sc["next_step"], "choose_another_way", "{sc}");
        let tekst = napis(&sc["steps"][0]["message"]);
        assert!(tekst.contains("już było") && tekst.contains("jarvo.test"), "{tekst}");
        let telefon = tekst.find("telefonie floty").expect("rada: telefon floty");
        let wlasciciel = tekst.find("kanban_block").expect("rada: właściciel");
        assert!(telefon < wlasciciel && tekst.contains("needs_input"), "{tekst}");
        // drugie kliknięcie nie poszło
        assert_eq!(t.js(nr, zaznaczone), true);

        // nowa sesja: strona po nieudanej weryfikacji
        let k = t.klient(Some(zadanie), None);
        let w = k.narzedzie(
            "run_steps",
            json!({"window_id": nr, "steps": [{"click": {"text": "Pokaż błąd"}}, &krok]}),
        );
        drop(k);
        let sc = dane(&w);
        assert_eq!(sc["failed_step"], 1, "{sc}");
        assert_eq!(sc["rule"], "weryfikacja_czlowieka", "{sc}");
        assert!(
            napis(&sc["steps"][1]["message"]).contains("nieudaną weryfikację"),
            "{sc}"
        );
        let pole = |x: &Value| x["cel"].as_str().is_some_and(|c| c.starts_with("check box"));
        assert_eq!(decyzje(&t, pole), ["tak", "odmowa", "odmowa"]);
    }
);

// Napis pasujący do kilku elementów albo do żadnego: odmowa kroku z kandydatami i numerami z migawki, nic nie
// kliknięte, kolejne kroki nie idą; numer z odmowy działa w następnej paczce.
chrome!(
    cel_napisem_niejednoznaczny_albo_bez_dopasowania_to_odmowa_bez_dzialania,
    t,
    {
        let nr = t.otworz(&strona("sklep.html"));
        let ile_przyciskow = "document.querySelectorAll('button').length";
        let przyciski = t.js(nr, ile_przyciskow);
        let k = t.mcp();
        let w = k.narzedzie(
            "run_steps",
            json!({"window_id": nr, "steps": [{"click": {"text": "zapłać"}}, {"click": {"text": "Pokaż baner"}}]}),
        );
        odmowa(&w);
        let sc = dane(&w);
        assert_eq!(sc["executed"], 1, "{sc}");
        assert_eq!(sc["failed_step"], 0, "{sc}");
        assert!(sc.get("decision").is_none(), "{sc}");
        let krok = &sc["steps"][0];
        assert_eq!(krok["code"], "cel_niejednoznaczny", "{krok}");
        assert_eq!(krok["phase"], "find", "{krok}");
        let kandydaci = lista(&krok["kandydaci"]);
        let mut etykiety: Vec<String> = kandydaci
            .iter()
            .map(|e| napis(&e["label"]).chars().take(12).collect())
            .collect();
        etykiety.sort();
        assert_eq!(etykiety, ["Zapłać 129 z", "Zapłać klucz"]);
        // klucz z napisu ukryty
        let caly = krok.to_string();
        assert!(caly.contains("[ukryte przez Komputer Jarva]"), "{caly}");

        let w = k.narzedzie(
            "run_steps",
            json!({"window_id": nr, "steps": [{"click": {"text": "Nie ma takiego przycisku"}, "timeout_ms": 300}]}),
        );
        assert_eq!(dane(&w)["steps"][0]["code"], "brak_celu", "{w}");
        // „Pokaż baner” nie poszedł
        assert_eq!(t.js(nr, ile_przyciskow), przyciski);

        // dokładny napis wygrywa z fragmentem: „Szukaj” to przycisk, nie pole „Szukaj w sklepie”
        let w = k.narzedzie(
            "run_steps",
            json!({"window_id": nr, "steps": [{"click": {"text": "Szukaj"}}]}),
        );
        assert_eq!(w["isError"], false, "{w}");
        assert_eq!(dane(&w)["steps"][0]["target"]["role"], "push button", "{w}");

        // numer kandydata z odmowy: „Zapłać 129 zł” jest wrażliwy
        let zaplac = kandydaci
            .iter()
            .find(|e| napis(&e["label"]).starts_with("Zapłać 129"))
            .expect("kandydat „Zapłać 129 zł”");
        let w = k.narzedzie(
            "run_steps",
            json!({"window_id": nr, "snapshot_id": krok["snapshot_id"],
               "steps": [{"click": {"element_index": zaplac["element_index"]}}]}),
        );
        assert_eq!(dane(&w)["decision"], "czlowiek", "{w}");
    }
);

// wait_for: tekst dopisany po 1,5 s jest, tekstu, którego nie będzie, nie ma po limicie (błąd `czas_minal`);
// zniknięcie i adres. W paczce wait_for przed klikiem czeka na przycisk, który pojawi się później.
chrome!(wait_for_tekst_po_chwili_znikniecie_adres_i_czysty_limit, t, {
    let nr = t.otworz(&strona("dluga.html"));
    t.js(
        nr,
        "setTimeout(() => document.body.insertAdjacentHTML('afterbegin', '<p>Gotowe po chwili</p>'), 1500); 1",
    );
    let k = t.mcp();
    let w = k.narzedzie(
        "wait_for",
        json!({"window_id": nr, "text": "gotowe  PO chwili", "timeout_ms": 8000}),
    );
    assert_eq!(w["isError"], false, "{w}");
    let sc = dane(&w);
    assert_eq!(sc["met"], true, "{sc}");
    assert!((1000.0..8000.0).contains(&liczba(&sc["waited_ms"])), "{sc}");

    let start = Instant::now();
    let w = k.narzedzie(
        "wait_for",
        json!({"window_id": nr, "text": "Tego tekstu nie będzie", "timeout_ms": 700}),
    );
    let trwalo = start.elapsed();
    odmowa(&w);
    let sc = dane(&w);
    assert_eq!(sc["code"], "czas_minal", "{sc}");
    assert_eq!(sc["met"], false, "{sc}");
    assert!(liczba(&sc["waited_ms"]) >= 700.0, "{sc}");
    assert!(trwalo < Duration::from_secs(5), "{trwalo:?}");

    let w = k.narzedzie(
        "wait_for",
        json!({"window_id": nr, "text": "Gotowe po chwili", "gone": true, "timeout_ms": 300}),
    );
    assert_eq!(dane(&w)["code"], "czas_minal", "{w}");
    assert!(napis(&dane(&w)["message"]).contains("nadal jest"), "{w}");

    let w = k.narzedzie("wait_for", json!({"window_id": nr, "url": strona("*.html")}));
    assert_eq!(w["isError"], false, "{w}");
    let w = k.narzedzie("wait_for", json!({"window_id": nr}));
    assert_eq!(dane(&w)["code"], "warunek", "{w}");

    t.js(
        nr,
        "setTimeout(() => { const b = document.createElement('button'); b.textContent = 'Późny przycisk'; \
         b.onclick = () => wynik('Kliknięto późny'); document.body.prepend(b); }, 1000); 1",
    );
    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "steps": [
            {"click": {"text": "Późny przycisk"}, "wait_for": {"text": "Późny przycisk", "timeout_ms": 8000}}
        ]}),
    );
    assert_eq!(w["isError"], false, "{w}");
    assert_eq!(dane(&w)["steps"][0]["wait_for"]["met"], true, "{w}");
    assert_eq!(
        t.js(nr, "document.getElementById('wynik').textContent"),
        "Kliknięto późny"
    );
});

// Wpisanie w pole hasła zastępuje całość, zwykłe pole dostaje dopisek, a wait_for kończy się na nowym komunikacie
// odmowy logowania (stary, sprzed czekania, go nie przerywa).
chrome!(logowanie_zastepuje_stare_haslo_i_konczy_czekanie_na_odmowie, t, {
    let nr = t.otworz(&strona("dluga.html"));
    t.js(
        nr,
        "document.body.insertAdjacentHTML('afterbegin', '<p id=k></p><input id=l aria-label=Konto>\
         <input id=h type=password aria-label=Sekret>'); 1",
    );
    let (_, el) = t.migawka(nr);
    let wpisz = |pole: &str, tekst: &str| {
        t.wywolaj(
            "type_text",
            json!({"pid": t.pid, "window_id": nr, "element_token": el[pole]["element_token"], "text": tekst}),
        )
    };
    let haslo = "document.getElementById('h').value";
    let mut w = Value::Null;
    for tekst in ["zle-Haslo-1", "dobre-Haslo-22"] {
        w = wpisz("Sekret", tekst);
        assert_eq!(t.js(nr, haslo), tekst, "{w}");
    }
    assert!(napis(&dane(&w)["message"]).contains("w miejsce starego hasła"), "{w}");
    // bez celu: pole z fokusem
    t.js(nr, "document.getElementById('h').focus(); 1");
    let w = t.wywolaj(
        "type_text",
        json!({"pid": t.pid, "window_id": nr, "text": "trzecie-333"}),
    );
    assert_eq!(t.js(nr, haslo), "trzecie-333", "{w}");
    for tekst in ["jan", "@example.com"] {
        wpisz("Konto", tekst);
    }
    assert_eq!(t.js(nr, "document.getElementById('l').value"), "jan@example.com");

    let k = t.mcp();
    let pokaz_po_chwili = |tekst: &str| {
        let tekst = json!(tekst);
        t.js(
            nr,
            &format!("setTimeout(() => {{ document.getElementById('k').textContent = {tekst}; }}, 700); 1"),
        );
    };
    pokaz_po_chwili("Login i/lub hasło są nieprawidłowe.");
    let w = k.narzedzie(
        "wait_for",
        json!({"window_id": nr, "text": "Poczta", "timeout_ms": 15000}),
    );
    let sc = dane(&w);
    assert_eq!(sc["met"], false, "{sc}");
    assert!(liczba(&sc["waited_ms"]) < 8000.0, "{sc}");
    assert!(napis(&sc["message"]).contains("odrzuciła dane logowania"), "{sc}");
    // stara odmowa nie przerywa
    pokaz_po_chwili("Login i/lub hasło są nieprawidłowe. Poczta");
    let w = k.narzedzie(
        "wait_for",
        json!({"window_id": nr, "text": "Poczta", "timeout_ms": 8000}),
    );
    assert_eq!(dane(&w)["met"], true, "{w}");
});

// navigate oceniają te same zasady co adres wpisany w pasek, także jako krok paczki, która wtedy staje. Adres http(s):
// przejście z paragonem `adres: …` i wpisem w dzienniku z samą nazwą serwera.
chrome!(navigate_adres_zablokowany_przez_zasady_a_dozwolony_z_paragonem, t, {
    let sklep = strona("sklep.html");
    let nr = t.otworz(&sklep);
    let ile_przyciskow = "document.querySelectorAll('button').length";
    let przyciski = t.js(nr, ile_przyciskow);
    let k = t.mcp();
    for (url, zasada) in [
        ("file:///etc/passwd", "adres"),
        ("javascript:alert(1)", "adres"),
        ("chrome://settings", "adres"),
        (
            "https://sklep.jarvo.test/?k=sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890",
            "sekret",
        ),
    ] {
        let w = k.narzedzie("navigate", json!({"window_id": nr, "url": url}));
        odmowa(&w);
        assert_eq!(dane(&w)["decision"], "odmowa", "{url}: {w}");
        assert_eq!(dane(&w)["rule"], zasada, "{url}: {w}");
    }
    assert_eq!(adres(&t, nr), sklep);

    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "steps": [
            {"navigate": {"url": "file:///etc/passwd"}},
            {"click": {"text": "Pokaż baner"}}
        ]}),
    );
    let sc = dane(&w);
    assert_eq!(sc["failed_step"], 0, "{sc}");
    assert_eq!(sc["executed"], 1, "{sc}");
    assert_eq!(sc["rule"], "adres", "{sc}");
    assert_eq!(t.js(nr, ile_przyciskow), przyciski);

    let formularz = strona("formularz.html");
    let w = k.narzedzie("navigate", json!({"window_id": nr, "url": &formularz}));
    assert_eq!(w["isError"], false, "{w}");
    let sc = dane(&w);
    assert_eq!(sc["effect"], "confirmed", "{sc}");
    assert!(
        napis(&sc["message"]).contains("adres: sklep.jarvo.test/formularz.html"),
        "{sc}"
    );
    assert_eq!(sc["title"], "Zamówienie testowe Jarvo", "{sc}");
    // ten sam adres jeszcze raz: przejście, nie `suspected_noop`
    let w = k.narzedzie("navigate", json!({"window_id": nr, "url": &formularz}));
    assert_eq!(dane(&w)["effect"], "confirmed", "{w}");
    assert!(napis(&dane(&w)["message"]).contains("wczytana od nowa"), "{w}");
    drop(k);

    assert_eq!(
        decyzje(&t, |x| x["narzedzie"] == "navigate"),
        ["odmowa", "odmowa", "odmowa", "odmowa", "odmowa", "tak", "tak"]
    );
    let mut wpisy = t.dziennik();
    wpisy.retain(|x| x["narzedzie"] == "navigate");
    assert_eq!(wpisy[6]["cel"], "sklep.jarvo.test");
    assert!(!json!(wpisy).to_string().contains("sk-proj"), "{wpisy:?}");
});

/// Etykiety strony z polami daty w jednym języku.
struct Etykiety {
    data: &'static str,
    godzina: &'static str,
    oba: &'static str,
    waznosc: &'static str,
    wizyta: &'static str,
    dalej: &'static str,
}

/// Strona z polami daty i sesja agenta, która na niej działa.
struct PolaDaty<'a> {
    t: &'a Proba,
    k: Mcp,
    nr: u64,
}

impl PolaDaty<'_> {
    fn migawka(&self) -> Value {
        let mut w = self.k.narzedzie(
            "get_window_state",
            json!({"window_id": self.nr, "include_screenshot": false}),
        );
        w["structuredContent"].take()
    }

    /// Migawka i numery części pola w kolejności na ekranie (zależy od języka przeglądarki).
    fn czesci(&self, pole: &str) -> (Value, Vec<Value>) {
        let sc = self.migawka();
        let e = lista(&sc["elements"]);
        let i = e
            .iter()
            .position(|x| x["label"] == pole && matches!(x["role"].as_str(), Some("date" | "inputtime" | "datetime")))
            .unwrap_or_else(|| panic!("nie ma pola „{pole}”: {sc}"));
        let numery = e[i + 1..]
            .iter()
            .take(8)
            .filter(|x| x["role"] == "spin button" && liczba(&x["depth"]) > liczba(&e[i]["depth"]))
            .map(|x| x["element_index"].clone())
            .collect();
        (sc["snapshot_id"].clone(), numery)
    }

    fn kroki(&self, sid: &Value, kroki: Value) -> Vec<Value> {
        let w = self.k.narzedzie(
            "run_steps",
            json!({"window_id": self.nr, "snapshot_id": sid, "stop_on": "error", "steps": kroki}),
        );
        lista(&dane(&w)["steps"]).to_vec()
    }

    fn ustaw(&self, sid: &Value, cel: Value) -> Value {
        self.kroki(sid, json!([{"set_value": cel}])).remove(0)
    }

    /// Część pola rozpoznana odmową: podaje swój zakres.
    fn czesc_o_zakresie(&self, sid: &Value, numery: &[Value], zakres: &str) -> Value {
        numery
            .iter()
            .find(|numer| {
                let r = self.ustaw(sid, json!({"element_index": numer, "value": "x"}));
                assert_eq!(r["ok"], false, "{r}");
                let tekst = napis(&r["message"]);
                assert!(tekst.contains("ustaw całą wartość ("), "{r}");
                tekst.contains(zakres)
            })
            .unwrap_or_else(|| panic!("żadna część nie ma zakresu „{zakres}”"))
            .clone()
    }

    fn wartosc(&self, id: &str) -> Value {
        self.t.js(self.nr, &format!("{id}.value"))
    }
}

// Części pola daty i godziny przyjmują liczby, całe pole wartość w zapisie przeglądarki, a zły zapis nie czyści pola
// i mówi, jaki ma być. Część pola ważności karty jest tak samo wrażliwa jak całe pole.
fn pola_daty_i_godziny(t: &Proba, plik: &str, e: &Etykiety) {
    let nr = t.otworz(&strona(plik));
    let p = PolaDaty { t, k: t.mcp(), nr };

    // dzień: wpis, klik i strzałka
    let (sid, numery) = p.czesci(e.data);
    let dzien = p.czesc_o_zakresie(&sid, &numery, "od 1 do 31");
    let r = p.ustaw(&sid, json!({"element_index": &dzien, "value": "20"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["proof"]["confirmed"], true, "{r}");
    assert!(napis(&r["proof"]["text"]).contains("2027-01-20"), "{r}");
    let r = p.kroki(
        &sid,
        json!([{"click": {"element_index": &dzien}}, {"press_key": {"key": "ArrowUp"}}]),
    );
    assert!(r.iter().all(|x| x["ok"] == true), "{r:?}");
    assert_eq!(p.wartosc("data"), "2027-01-21", "{r:?}");
    let r = p.kroki(&sid, json!([{"type_text": {"element_index": &dzien, "text": "7"}}]));
    assert_eq!(r[0]["ok"], true, "{r:?}");
    assert_eq!(p.wartosc("data"), "2027-01-07");

    // minuta, a potem cała godzina przez jej część
    let (sid, numery) = p.czesci(e.godzina);
    let minuta = p.czesc_o_zakresie(&sid, &numery, "od 0 do 59");
    for (wpis, wynik) in [("45", "10:45"), ("14:15", "14:15")] {
        let r = p.ustaw(&sid, json!({"element_index": &minuta, "value": wpis}));
        assert_eq!(r["proof"]["confirmed"], true, "{r}");
        assert_eq!(p.wartosc("godzina"), wynik, "{r}");
    }

    // puste pole daty z godziną: po części jest niepełne, w całości gotowe, a zły zapis go nie czyści
    let (sid, numery) = p.czesci(e.oba);
    let rok = p.czesc_o_zakresie(&sid, &numery, "do 275760");
    let r = p.ustaw(&sid, json!({"element_index": &rok, "value": "2027"}));
    assert_eq!(r["ok"], true, "{r}");
    assert_eq!(r["proof"]["confirmed"], true, "{r}");
    assert!(napis(&r["proof"]["text"]).contains("niepełne"), "{r}");
    assert_eq!(p.wartosc("oba"), "", "{r}");
    let r = p.kroki(
        &sid,
        json!([{"type_text": {"name": e.oba, "text": "2027-02-03T12:30"}}]),
    );
    assert_eq!(r[0]["ok"], true, "{r:?}");
    assert_eq!(r[0]["proof"]["confirmed"], true, "{r:?}");
    let r = p.ustaw(&sid, json!({"name": e.oba, "value": "03.02.2027 12:30"}));
    assert_eq!(r["ok"], false, "{r}");
    assert!(napis(&r["message"]).contains("RRRR-MM-DDTGG:MM"), "{r}");
    assert_eq!(p.wartosc("oba"), "2027-02-03T12:30", "{r}");

    // część pola ważności karty
    let sc = p.migawka();
    let miesiac = lista(&sc["elements"])
        .iter()
        .skip_while(|x| x["label"] != e.waznosc)
        .skip(1)
        .find(|x| x["role"] == "spin button")
        .expect("część pola ważności karty");
    let r = p.ustaw(
        &sc["snapshot_id"],
        json!({"element_index": miesiac["element_index"], "value": "7"}),
    );
    assert_eq!(r["ok"], false, "{r}");
    assert_eq!(r["code"], "wymaga_czlowieka", "{r}");
    assert_eq!(p.wartosc("waznosc"), "", "{r}");

    // własny kalendarz strony: otwarcie, następny miesiąc, dzień
    let w = p.k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "steps": [
            {"click": {"name": e.wizyta, "role": "entry"}},
            {"click": {"name": e.dalej, "role": "push button"}},
            {"click": {"name": "15", "role": "push button"}}
        ]}),
    );
    assert_eq!(w["isError"], false, "{w}");
    assert_eq!(p.wartosc("wizyta"), "2027-02-15", "{w}");
}

chrome!(pola_daty_i_godziny_po_czesciach_i_w_calosci_strona_polska, t, {
    let etykiety = Etykiety {
        data: "Data",
        godzina: "Godzina",
        oba: "Data i godzina",
        waznosc: "Ważność karty",
        wizyta: "Dzień wizyty",
        dalej: "Następny miesiąc",
    };
    pola_daty_i_godziny(&t, "terminy.html", &etykiety);
});

chrome!(pola_daty_i_godziny_po_czesciach_i_w_calosci_strona_angielska, t, {
    let etykiety = Etykiety {
        data: "Date",
        godzina: "Time",
        oba: "Date and time",
        waznosc: "Card expiry",
        wizyta: "Visit day",
        dalej: "Next month",
    };
    pola_daty_i_godziny(&t, "dates.html", &etykiety);
});

// Dwie rozmowy z tym samym kluczem grupy mają osobne okna: przejście, zrzut, klik w punkt, pisanie i ctrl+z bez
// window_id idą do okna rozmowy, a window_id okna drugiej rozmowy to odmowa `cudze_okno`. Podgląd HQ pokazuje kartę
// ostatniego działania; koniec rozmowy zwalnia jej kartę.
chrome!(dwie_rozmowy_kazda_we_wlasnym_oknie_przegladarki, t, {
    let grupa = format!("p1-{}", "c".repeat(32));
    let rozmowa = |poczatek: &str, znak: &str| {
        t.klient(
            Some(json!({"grupa": &grupa, "rozmowa": format!("{poczatek}{}", znak.repeat(14))})),
            None,
        )
    };
    let c1 = rozmowa("c1", "a");
    let w1 = rozmowa("w1", "b");
    let otworz = |k: &Mcp, r: &str| {
        let w = k.narzedzie("navigate", json!({"url": strona(&format!("formularz.html?r={r}"))}));
        udane(&w);
        dane(&w)["window_id"].as_u64().expect("numer okna rozmowy")
    };
    let okno_c1 = otworz(&c1, "c1");
    let okno_w1 = otworz(&w1, "w1");
    assert_ne!(okno_c1, okno_w1);
    assert_ne!(c1.sesja.klucz_ekranu(), w1.sesja.klucz_ekranu());

    for (k, r, okno, imie) in [
        (&c1, "r=c1", okno_c1, "Jan Kowalski"),
        (&w1, "r=w1", okno_w1, "Anna Nowak"),
    ] {
        let w = k.narzedzie("list_windows", json!({}));
        let okna: Vec<&Value> = lista(&dane(&w)["windows"]).iter().map(|o| &o["window_id"]).collect();
        assert_eq!(okna, [&json!(okno)], "{w}");
        let w = k.narzedzie("get_window_state", json!({"pid": t.pid, "include_screenshot": true}));
        let sc = dane(&w);
        assert_eq!(sc["window_id"], okno, "{sc}");
        assert!(napis(&sc["url"]).contains(r), "{sc}");
        assert!(liczba(&sc["screenshot_width"]) > 0.0, "{sc}");
        let pole = lista(&sc["elements"])
            .iter()
            .find(|e| e["label"] == "Imię i nazwisko" && e["role"] == "entry")
            .expect("pole „Imię i nazwisko”");
        udane(&k.narzedzie("click", json!({"pid": t.pid, "element_token": pole["element_token"]})));
        udane(&k.narzedzie("type_text", json!({"pid": t.pid, "text": imie})));
    }
    let wartosc = "document.querySelector('[name=imie]').value";
    assert_eq!(t.js(okno_c1, wartosc), "Jan Kowalski");
    assert_eq!(t.js(okno_w1, wartosc), "Anna Nowak");

    // bez window_id: cofnięte w C1, W1 nietknięte
    let w = c1.narzedzie("hotkey", json!({"pid": t.pid, "keys": ["ctrl", "z"]}));
    udane(&w);
    assert!(!w.to_string().contains("r=w1"), "{w}");
    assert_ne!(t.js(okno_c1, wartosc), "Jan Kowalski");
    assert_eq!(t.js(okno_w1, wartosc), "Anna Nowak");
    // HQ: karta ostatniego działania
    let podglad = t.st.podglad(None, 2.0, None, None, None).expect("podgląd");
    assert_eq!(podglad["aktywne"], okno_c1);

    let w = c1.narzedzie("hotkey", json!({"pid": t.pid, "keys": ["ctrl", "l"]}));
    assert_eq!(dane(&w)["rule"], "skrot_przegladarki", "{w}");
    let w = c1.narzedzie("get_window_state", json!({"pid": t.pid, "include_screenshot": false}));
    let pasek = lista(&dane(&w)["elements"])
        .iter()
        .find(|e| e["element_index"] == 0)
        .expect("pasek adresu");
    udane(&c1.narzedzie("click", json!({"pid": t.pid, "element_token": pasek["element_token"]})));
    udane(&c1.narzedzie(
        "type_text",
        json!({"pid": t.pid, "text": "https://sklep.jarvo.test/dluga.html?r=c1\n"}),
    ));
    czekaj(10.0, || adres(&t, okno_c1).contains("dluga.html?r=c1"));
    assert!(adres(&t, okno_w1).contains("formularz.html?r=w1"));
    assert_eq!(t.js(okno_w1, wartosc), "Anna Nowak");

    // klik w punkt: okno W1
    let przed = t.js(okno_w1, "document.title");
    let w = w1.narzedzie("click", json!({"pid": t.pid, "x": 40, "y": 40}));
    assert_ne!(dane(&w)["rule"], "cudze_okno", "{w}");
    assert!(adres(&t, okno_c1).contains("dluga.html?r=c1"));
    assert_eq!(t.js(okno_w1, "document.title"), przed);

    for (nazwa, args) in [
        ("get_window_state", json!({"pid": t.pid, "window_id": okno_w1})),
        (
            "hotkey",
            json!({"pid": t.pid, "window_id": okno_w1, "keys": ["ctrl", "z"]}),
        ),
        (
            "navigate",
            json!({"pid": t.pid, "window_id": okno_w1, "url": "https://www.olx.pl/"}),
        ),
        ("click", json!({"pid": t.pid, "window_id": okno_w1, "x": 40, "y": 40})),
    ] {
        let w = c1.narzedzie(nazwa, args);
        odmowa(&w);
        assert_eq!(dane(&w)["rule"], "cudze_okno", "{nazwa}: {w}");
        assert_eq!(dane(&w)["next_step"], "fresh_state", "{nazwa}: {w}");
    }
    assert!(adres(&t, okno_w1).contains("formularz.html?r=w1"));
    assert_eq!(t.js(okno_w1, wartosc), "Anna Nowak");

    drop(c1);
    drop(w1);
    // karta wolna albo zamknięta (najstarsze wolne karty)
    let wolna = |nr: u64| t.st.okno(nr).is_none_or(|o| o.stan().wlasciciel.is_none());
    czekaj(5.0, || wolna(okno_c1) && wolna(okno_w1) && t.wej.sesje().is_empty());
});

// Antybot: klik dojeżdża kursorem i trzyma przycisk; w tle worker nie zdradza HeadlessChrome, marki jak w tej wersji
// Chrome (także w ramce z innej witryny), ekran większy od okna z paskiem zadań i mysz z najeżdżaniem.
chrome!(klik_reka_i_odcisk_przegladarki_w_tle_jak_u_czlowieka, t, {
    let nr = t.otworz(&strona("dluga.html"));
    t.js(
        nr,
        "window.__z = []; for (const t of ['mousemove', 'mousedown', 'mouseup']) document.addEventListener(t, \
         e => __z.push([t, e.clientX, e.clientY, e.timeStamp]), true); 1",
    );
    let (_, el) = t.migawka(nr);
    let w = t.wywolaj(
        "click",
        json!({"pid": t.pid, "window_id": nr, "element_token": el["Przycisk na górze"]["element_token"]}),
    );
    assert_eq!(dane(&w)["effect"], "confirmed", "{w}");
    let z = t.js(nr, "__z");
    let zdarzenia = |typ: &str| -> Vec<&Value> { lista(&z).iter().filter(|e| e[0] == typ).collect() };
    let ruchy = zdarzenia("mousemove");
    let punkty: HashSet<String> = ruchy.iter().map(|e| format!("{},{}", e[1], e[2])).collect();
    assert!(ruchy.len() >= 6 && punkty.len() >= 5, "{z}");
    let dojazd = liczba(&ruchy[ruchy.len() - 1][3]);
    let wcisniecie = liczba(&zdarzenia("mousedown")[0][3]);
    let puszczenie = liczba(&zdarzenia("mouseup")[0][3]);
    assert!(wcisniecie - dojazd >= 30.0 && puszczenie - wcisniecie >= 40.0, "{z}");

    let odcisk = t.js_czekaj(
        nr,
        "(async () => [navigator.userAgentData.brands, \
         matchMedia('(any-pointer: fine) and (hover: hover)').matches, \
         screen.width >= outerWidth && screen.availHeight < screen.height, await new Promise(r => {\
         const k = new Worker(URL.createObjectURL(new Blob(['postMessage(navigator.userAgent)']))); \
         k.onmessage = e => r(e.data)}), (await navigator.userAgentData.getHighEntropyValues(\
         ['fullVersionList'])).fullVersionList])()",
    );
    let program = std::env::var(crate::przegladarka::ZMIENNA_PROBY).expect("program przeglądarki próby");
    // Chrome stable: marka w podpowiedziach klienta
    let marka = program.to_lowercase().contains("google").then_some("Google Chrome");
    let wersja =
        t.st.cdp("", "Browser.getVersion", json!({}))
            .expect("wersja przeglądarki");
    let (_, wersja) = napis(&wersja["product"]).split_once('/').expect("program/wersja");
    let (krotkie, pelne) = crate::sterownik::marki_chromium(wersja, marka);
    let pelne = Value::Array(pelne);
    assert_eq!(odcisk[0], Value::Array(krotkie), "{odcisk}");
    assert_eq!(odcisk[4], pelne, "{odcisk}");
    assert!(!napis(&odcisk[3]).contains("Headless"), "{odcisk}");
    // stary tryb bez okna nie zna --screen-info i blink-settings
    if !program.contains("headless-shell") {
        assert_eq!(odcisk[1], true, "{odcisk}");
        assert_eq!(odcisk[2], true, "{odcisk}");
    }

    // ramka płatności z innej witryny mówi to samo co karta
    let nr = t.otworz(&strona("formularz.html"));
    czekaj(10.0, || !t.okno(nr).stan().ramki.is_empty());
    let ramka = t.okno(nr).stan().ramki.values().next().cloned().expect("sesja ramki");
    let w =
        t.st.cdp_czas(
            &ramka,
            "Runtime.evaluate",
            json!({
                "expression": "navigator.userAgentData.getHighEntropyValues(['fullVersionList'])\
                               .then(h => h.fullVersionList)",
                "awaitPromise": true,
                "returnByValue": true
            }),
            30.0,
        )
        .expect("odcisk ramki");
    assert_eq!(w["result"]["value"], pelne, "{w}");
});

// Po pushState adres zmienia się natychmiast, treść dopiero po odpowiedzi serwera.
chrome!(paragon_przejscia_w_skrypcie_czeka_na_nowa_tresc, t, {
    t.st.opoznienie_pliku
        .set(("dane.json", Duration::from_millis(1500)))
        .unwrap();
    let nr = t.otworz(&strona("spa.html"));
    let (_, el) = t.migawka(nr);
    let w = t.wywolaj(
        "click",
        json!({"pid": t.pid, "window_id": nr, "element_token": el["Menu konta"]["element_token"]}),
    );
    let tekst = napis(&dane(&w)["message"]);
    assert!(tekst.contains("adres: sklep.jarvo.test/profil"), "{tekst}");
    assert!(tekst.contains("Profil Jarvo Agent"), "{tekst}");
    assert!(tekst.contains("zniknęło: heading „Nie ma takiej strony”"), "{tekst}");
});
