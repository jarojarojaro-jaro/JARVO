//! Forma paczki `run_steps` sprawdzana przed pierwszym krokiem.

use super::*;
use jarvo_fundament::testowe::Katalog;

fn sterownik(k: &Katalog) -> Arc<Sterownik> {
    Sterownik::nowy(
        Arc::new(Przegladarka::new()),
        k.sciezka().to_owned(),
        true,
        None,
        None,
        None,
        None,
        None,
    )
}

/// Zły krok 2 nic nie zmienia, a bez wejścia (bez `wykonaj`, czyli bez oceny każdego kroku twardymi zasadami) sterownik
/// paczki nie wykona wcale.
#[test]
fn paczka_zla_forma_odrzucona_przed_pierwszym_krokiem() {
    let k = Katalog::nowy();
    let st = sterownik(&k);
    let ok = json!({"click": {"text": "OK"}});
    let mut wykonane: Vec<String> = Vec::new();
    let mut wykonaj = |nazwa: &str, _: Value| {
        wykonane.push(nazwa.to_owned());
        json!({})
    };
    for (args, tekst) in [
        (json!({"steps": []}), "od 1 do 20"),
        (json!({"steps": vec![ok.clone(); 21]}), "od 1 do 20"),
        (
            json!({"steps": [ok, {"get_window_state": {}}]}),
            "krok 2: get_window_state",
        ),
        (
            json!({"steps": [{"click": {"text": "OK", "element_index": 3}}]}),
            "nie oba",
        ),
        (json!({"steps": [{"click": {}, "type_text": {}}]}), "jedno działanie"),
        (json!({"steps": [{"run_steps": {"steps": []}}]}), "nie może być krokiem"),
        (
            json!({"steps": [{"wait_for": {"text": "x", "url": "y"}}]}),
            "albo `url`",
        ),
        (
            json!({"steps": [{"navigate": {"url": "https://x.pl", "text": "Szukaj"}}]}),
            "nie ma celu napisem",
        ),
        (json!({"steps": [ok], "stop_on": "nigdy"}), "stop_on"),
    ] {
        let w = st.wywolaj("run_steps", &args, &mut json!({}), Some(&mut wykonaj), None);
        let sc = &w["structuredContent"];
        assert_eq!(w["isError"], true, "{args}: {w}");
        assert_eq!(
            (&sc["code"], &sc["executed"]),
            (&json!("invalid_batch"), &json!(0)),
            "{args}: {w}"
        );
        assert!(sc["message"].as_str().unwrap().contains(tekst), "{args}: {w}");
    }
    assert!(wykonane.is_empty(), "{wykonane:?}");
    let w = st.wywolaj("run_steps", &json!({"steps": [ok]}), &mut json!({}), None, None);
    assert_eq!(w["structuredContent"]["code"], "narzedzie", "{w}");
}

#[test]
fn plan_paczki_z_aliasami_celem_i_warunkiem() {
    let k = Katalog::nowy();
    let paczka = json!({"window_id": 4, "snapshot_id": "s1", "observe": true, "steps": [
        {"type": {"name": "Szukaj", "text": "ekspres\n"}},
        {"key": {"key": "Return"}},
        {"click": {"element_index": 7}, "wait_for": {"text": "Wyniki", "timeout_ms": 99999}}
    ]});
    let (plan, obserwacja, stop) = sterownik(&k).plan_paczki(&paczka).unwrap();
    let [wpis, klawisz, klik] = plan.as_slice() else {
        panic!("{} kroków", plan.len());
    };
    let narzedzia = [wpis, klawisz, klik].map(|k| k.tool.as_deref());
    assert_eq!(narzedzia, [Some("type_text"), Some("press_key"), Some("click")]);
    assert_eq!(obserwacja, Some(Map::new()));
    assert_eq!(stop, StopPaczki::Blad);
    let (napis, rola, _) = wpis.szukaj.as_ref().unwrap();
    assert_eq!((napis.as_str(), rola.as_str()), ("Szukaj", ""));
    assert_eq!(wpis.args["text"], "ekspres\n");
    assert_eq!(
        json!(klik.args),
        json!({"window_id": 4, "element_index": 7, "snapshot_id": "s1"})
    );
    // limit czekania przycięty do 30 s
    let warunek = ("Wyniki".to_owned(), false, String::new(), CZEKANIE_WARUNKU_MAKS);
    assert_eq!(klik.czekaj, Some(warunek));
}
