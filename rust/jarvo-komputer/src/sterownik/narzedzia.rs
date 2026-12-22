//! Opis narzędzi MCP sterownika CDP (`tools/list`): przekład 1:1 z `komputer/sterownik_cdp.py` (wyrocznia
//! `c69cbc2b`, linie 4628-4718). Schematy zapisane wprost w Ruście, bez Pythona.

use super::*;

fn int() -> Value {
    json!({"type": "integer"})
}

fn num() -> Value {
    json!({"type": "number"})
}

fn tekst() -> Value {
    json!({"type": "string"})
}

fn bool_() -> Value {
    json!({"type": "boolean"})
}

fn tryb() -> Value {
    json!({"type": "string", "enum": ["background", "foreground"]})
}

fn mody() -> Value {
    json!({"type": "array", "items": tekst()})
}

/// `_schemat(**wlasnosci)`: obiekt z `type`, `properties` (w kolejności pól) i `additionalProperties: true`.
fn schemat(pary: Vec<(&'static str, Value)>) -> Value {
    let mut wlasnosci = Map::new();
    for (klucz, wartosc) in pary {
        wlasnosci.insert(klucz.to_owned(), wartosc);
    }
    let mut mapa = Map::new();
    mapa.insert("type".to_owned(), json!("object"));
    mapa.insert("properties".to_owned(), Value::Object(wlasnosci));
    mapa.insert("additionalProperties".to_owned(), json!(true));
    Value::Object(mapa)
}

/// `_CEL`: wspólne pola celu (pid, window_id, element_index, element_token, snapshot_id, x, y, session,
/// delivery_mode) w kolejności z Pythona.
fn cel_pola() -> Vec<(&'static str, Value)> {
    vec![
        ("pid", int()),
        ("window_id", int()),
        ("element_index", int()),
        ("element_token", tekst()),
        ("snapshot_id", tekst()),
        ("x", num()),
        ("y", num()),
        ("session", tekst()),
        ("delivery_mode", tryb()),
    ]
}

/// `_schemat(**_CEL, ...)`: wspólne pola celu, potem pola narzędzia.
fn schemat_cel(dodatki: Vec<(&'static str, Value)>) -> Value {
    let mut pary = cel_pola();
    pary.extend(dodatki);
    schemat(pary)
}

fn narzedzie(nazwa: &str, opis: &str, wejscie: Value, mozliwosci: Option<&[&str]>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("name".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("description".to_owned(), Value::String(opis.to_owned()));
    mapa.insert("inputSchema".to_owned(), wejscie);
    if let Some(mozliwosci) = mozliwosci {
        mapa.insert(
            "capabilities".to_owned(),
            Value::Array(
                mozliwosci
                    .iter()
                    .map(|m| Value::String((*m).to_owned()))
                    .collect(),
            ),
        );
    }
    Value::Object(mapa)
}

/// `NARZEDZIA` z Pythona: pełna lista narzędzi w kolejności i z opisami 1:1.
pub(crate) static NARZEDZIA: LazyLock<Vec<Value>> = LazyLock::new(|| {
    let mut navigate_schemat = schemat(vec![
        ("url", tekst()),
        ("pid", int()),
        ("window_id", int()),
        ("session", tekst()),
    ]);
    if let Some(mapa) = navigate_schemat.as_object_mut() {
        mapa.insert("required".to_owned(), json!(["url"]));
    }

    let mut run_steps_wlasnosci = Map::new();
    run_steps_wlasnosci.insert(
        "steps".to_owned(),
        json!({
            "type": "array",
            "minItems": 1,
            "maxItems": MAKS_KROKOW,
            "items": {"type": "object"}
        }),
    );
    run_steps_wlasnosci.insert(
        "stop_on".to_owned(),
        json!({"type": "string", "enum": ["error", "refusal"]}),
    );
    run_steps_wlasnosci.insert(
        "observe".to_owned(),
        json!({"type": ["boolean", "object"]}),
    );
    run_steps_wlasnosci.insert("pid".to_owned(), int());
    run_steps_wlasnosci.insert("window_id".to_owned(), int());
    run_steps_wlasnosci.insert("snapshot_id".to_owned(), tekst());
    run_steps_wlasnosci.insert("delivery_mode".to_owned(), tryb());
    run_steps_wlasnosci.insert("session".to_owned(), tekst());
    let mut run_steps_schemat = Map::new();
    run_steps_schemat.insert("type".to_owned(), json!("object"));
    run_steps_schemat.insert("required".to_owned(), json!(["steps"]));
    run_steps_schemat.insert("additionalProperties".to_owned(), json!(true));
    run_steps_schemat.insert("properties".to_owned(), Value::Object(run_steps_wlasnosci));

    vec![
        narzedzie(
            "list_apps",
            "Uruchomione aplikacje (przeglądarka Jarva).",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "list_windows",
            "Okna (karty) przeglądarki Jarva.",
            schemat(vec![
                ("on_screen_only", bool_()),
                ("pid", int()),
                ("session", tekst()),
            ]),
            None,
        ),
        narzedzie(
            "get_window_state",
            "Drzewo elementów okna i zrzut.",
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("session", tekst()),
                ("max_elements", int()),
                ("include_screenshot", bool_()),
                ("query", tekst()),
            ]),
            Some(&["accessibility.element_tokens"]),
        ),
        narzedzie(
            "get_desktop_state",
            "Zrzut aktywnego okna.",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "get_screen_size",
            "Rozmiar obszaru strony.",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "get_config",
            "Ustawienia sesji.",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "set_config",
            "capture_scope, capture_mode, max_image_dimension.",
            schemat(vec![
                ("key", tekst()),
                ("value", json!({})),
                ("session", tekst()),
                ("capture_scope", tekst()),
                ("capture_mode", tekst()),
                ("max_image_dimension", int()),
            ]),
            None,
        ),
        narzedzie(
            "start_session",
            "Początek sesji.",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "end_session",
            "Koniec sesji.",
            schemat(vec![("session", tekst())]),
            None,
        ),
        narzedzie(
            "set_agent_cursor_enabled",
            "Kursor agenta (bez znaczenia w przeglądarce).",
            schemat(vec![
                ("enabled", bool_()),
                ("cursor_id", tekst()),
                ("session", tekst()),
            ]),
            None,
        ),
        narzedzie(
            "bring_to_front",
            "Okno na wierzch.",
            schemat(vec![("pid", int()), ("window_id", int())]),
            None,
        ),
        narzedzie(
            "click",
            "Klik elementem albo w punkt.",
            schemat_cel(vec![
                (
                    "button",
                    json!({"type": "string", "enum": ["left", "right", "middle"]}),
                ),
                ("count", int()),
                ("modifier", mody()),
            ]),
            Some(&["accessibility.element_tokens", "input.delivery_mode"]),
        ),
        narzedzie(
            "double_click",
            "Podwójny klik.",
            schemat_cel(vec![("modifier", mody())]),
            Some(&["accessibility.element_tokens", "input.delivery_mode"]),
        ),
        narzedzie(
            "right_click",
            "Prawy klik.",
            schemat_cel(vec![("modifier", mody())]),
            Some(&["accessibility.element_tokens", "input.delivery_mode"]),
        ),
        narzedzie(
            "drag",
            "Przeciągnięcie.",
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("from_x", num()),
                ("from_y", num()),
                ("to_x", num()),
                ("to_y", num()),
                ("from_element", int()),
                ("to_element", int()),
                ("snapshot_id", tekst()),
                ("button", tekst()),
                ("modifier", mody()),
                ("session", tekst()),
                ("delivery_mode", tryb()),
            ]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "scroll",
            "Przewijanie.",
            schemat_cel(vec![
                (
                    "direction",
                    json!({"type": "string", "enum": ["up", "down", "left", "right"]}),
                ),
                ("amount", int()),
                ("modifier", mody()),
            ]),
            Some(&["input.scroll.coordinates", "input.delivery_mode"]),
        ),
        narzedzie(
            "type_text",
            "Pisanie w pole z fokusem albo we wskazany element.",
            schemat_cel(vec![("text", tekst())]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "fill_card",
            concat!(
                "Karta płatnicza z sejfu konfiguracji (`card`: nazwa wpisu) wpisana w pola ",
                "karty strony, także w ramce płatności; numer, ważność i CVC nie wracają ",
                "w wyniku. Tylko po zgodzie na płatność klikniętej przez właściciela w panelu dla tego sklepu."
            ),
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("card", tekst()),
                ("session", tekst()),
                ("delivery_mode", tryb()),
            ]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "fill_password",
            concat!(
                "Hasło konta w polach hasła strony (rejestracja: hasło i jego powtórzenie, ",
                "logowanie: jedno pole): z sejfu dla domeny tej karty albo nowe, losowe ",
                "i zapisane w sejfie; hasło nie wraca w wyniku. `login`: e-mail albo ",
                "dokładna nazwa konta, wymagana przy kilku kontach lub zmianie subdomeny."
            ),
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("login", tekst()),
                ("session", tekst()),
                ("delivery_mode", tryb()),
            ]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "press_key",
            "Klawisz z modyfikatorami.",
            schemat_cel(vec![("key", tekst()), ("modifiers", mody())]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "hotkey",
            "Skrót klawiszowy.",
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("keys", mody()),
                ("session", tekst()),
                ("delivery_mode", tryb()),
            ]),
            Some(&["input.delivery_mode"]),
        ),
        narzedzie(
            "set_value",
            "Wartość pola albo listy wyboru.",
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("element_index", int()),
                ("element_token", tekst()),
                ("snapshot_id", tekst()),
                ("value", tekst()),
                ("session", tekst()),
            ]),
            Some(&["accessibility.element_tokens"]),
        ),
        narzedzie(
            "launch_app",
            "Chromium z adresami http(s) w nowych kartach.",
            schemat(vec![
                ("name", tekst()),
                ("bundle_id", tekst()),
                ("urls", mody()),
                ("session", tekst()),
                ("launch_path", tekst()),
                ("additional_arguments", mody()),
                ("creates_new_application_instance", bool_()),
            ]),
            None,
        ),
        narzedzie(
            "kill_app",
            "Zamyka karty przeglądarki Jarva.",
            schemat(vec![("pid", int())]),
            None,
        ),
        narzedzie(
            "navigate",
            "Karta pod adres http(s) przez proxy filtrujące; paragon po wczytaniu strony.",
            navigate_schemat,
            None,
        ),
        narzedzie(
            "wait_for",
            concat!(
                "Czeka w sterowniku, aż tekst będzie na stronie (`gone: true`: aż zniknie) albo adres karty będzie pasował ",
                "(`url`: fragment albo wzór z *); timeout_ms domyślnie 10000, najwyżej 30000."
            ),
            schemat(vec![
                ("pid", int()),
                ("window_id", int()),
                ("text", tekst()),
                ("gone", bool_()),
                ("url", tekst()),
                (
                    "timeout_ms",
                    json!({
                        "type": "integer",
                        "minimum": 0,
                        "maximum": (CZEKANIE_WARUNKU_MAKS * 1000.0) as i64
                    }),
                ),
                ("session", tekst()),
            ]),
            None,
        ),
        narzedzie(
            "run_steps",
            &format!(
                concat!(
                    "Do {} kroków w jednym wywołaniu, po kolei; każdy krok oceniają twarde zasady wejścia przed nim, ",
                    "na stronie po poprzednim kroku. Krok: {{tool, args}} albo {{<narzędzie>: args}} (click, double_click, ",
                    "right_click, type_text, press_key, hotkey, set_value, scroll, drag, navigate), opcjonalnie wait_for ",
                    "(warunek przed działaniem) i timeout_ms (szukanie celu napisem, najwyżej 10000); sam {{wait_for: {{...}}}} to ",
                    "krok czekania. Cel: element_index (z snapshot_id paczki albo kroku), element_token albo napis: name ",
                    "(albo text poza type_text) i opcjonalnie role; kilka pasujących albo żaden = odmowa kroku z kandydatami. ",
                    "Odmowa zasad zatrzymuje paczkę zawsze (kolejne kroki nie idą), zwykły błąd przy stop_on=error. observe: ",
                    "migawka na końcu z * przy nowych elementach."
                ),
                MAKS_KROKOW
            ),
            Value::Object(run_steps_schemat),
            None,
        ),
    ]
});
