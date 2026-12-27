//! Podgląd pracy Wideografa na żywo, 45-nazywo.js: bieżący etap, wybór filmu, oś planu cięcia i tekst „Mowa”.

#[path = "edytor/mod.rs"]
mod js;

use js::w_node;
use serde_json::{Value, json};

const PLIKI: [&str; 2] = ["47-ciecie.js", "45-nazywo.js"];

fn etap(id: &str, czas: i64, ile: usize) -> Value {
    json!({"id": id, "czas": czas, "pliki": vec![id; ile]})
}

/// Plan cięcia (edl.json): wycięte „yyy” i cisza, którą użytkownik przywrócił.
fn plan_ciecia() -> Value {
    json!({
        "zrodlo": "/s.mp4",
        "dlugosc": 10,
        "slowa": [[0, 1, "raz"], [2, 3, "yyy"], [4, 5, "dwa"]],
        "segmenty": [[0, 1.5], [3.5, 10]],
        "decyzje": [
            {"id": 1, "rodzaj": "wypelniacz", "slowa": [1, 1], "od": 1.5, "do": 3.5, "aktywna": true},
            {"id": 2, "rodzaj": "cisza", "od": 6, "do": 7, "aktywna": false}
        ]
    })
}

#[test]
fn biezacy_etap_ma_najnowszy_plik_i_znika_po_pracy() {
    let etapy = [
        etap("stabilizacja", 10, 1),
        etap("ciecie", 30, 1),
        etap("kolor", 20, 1),
        etap("kadr", 0, 0),
    ];
    let bez_plikow = [etap("kadr", 0, 0)];
    let dane = json!([[etapy, true], [etapy, false], [bez_plikow, true]]);
    let Some(w) = w_node(&PLIKI, "return dane.map((a) => nzBiezacy(...a));", dane) else {
        return;
    };
    assert_eq!(w, json!([1, -1, -1]));
}

#[test]
fn nowszy_film_nie_przerywa_odtwarzania() {
    let a = json!({"path": "/a.mp4", "mtime": 1});
    let b = json!({"path": "/b.mp4", "mtime": 2});
    let b2 = json!({"path": "/b.mp4", "mtime": 3});
    // film w odtwarzaczu, najnowszy gotowy film, czy odtwarzacz gra
    let dane = json!([
        [null, a, false],
        [a, b, false],
        [a, b, true],
        [b, b, true],
        [b, b2, true],
        [a, null, false]
    ]);
    let Some(w) = w_node(&PLIKI, "return dane.map((a) => nzWybierzFilm(...a));", dane) else {
        return;
    };
    let wybor = json!([
        {"pokaz": a, "nowszy": null},
        {"pokaz": b, "nowszy": null},
        {"pokaz": a, "nowszy": b},
        {"pokaz": b, "nowszy": null},
        // ten sam plik zapisany od nowa
        {"pokaz": b, "nowszy": b2},
        {"pokaz": a, "nowszy": null}
    ]);
    assert_eq!(w, wybor);
}

#[test]
fn os_planu_ciecia_w_procentach_bez_przywroconej_ciszy() {
    let Some(w) = w_node(&PLIKI, "return nzOs(dane);", plan_ciecia()) else {
        return;
    };
    assert_eq!(w["zostaje"], json!([{"x": 0, "w": 15}, {"x": 35, "w": 65}]));
    assert_eq!(w["wyciete"], json!([{"x": 15, "w": 20, "rodzaj": "wypelniacz"}]));
}

#[test]
fn mowa_z_planu_ciecia_albo_z_samej_analizy() {
    let kod = "const m = nzMowa(dane.edl);
const os = dane.os.map(([start, end], i) => ({ c: m.clips[i], start, end }));
return { klipy: m.clips, slowa: slowaTekstu(os, m.mowy, m.lista).map((x) => [x.text, x.t, x.dec]),
  tylko_mowa: nzMowa(null, dane.mowa).clips, nic: nzMowa(null, null) };";
    let dane = json!({
        "edl": plan_ciecia(),
        // początek i koniec obu segmentów w filmie po cięciu
        "os": [[0, 1.5], [1.5, 8]],
        "mowa": {"duration": 5, "words": [[0, 1, "x"]]}
    });
    let Some(w) = w_node(&PLIKI, kod, dane) else { return };

    let klipy = json!([
        {"id": "s0", "src": "/s.mp4", "in": 0, "out": 1.5, "speed": 1},
        {"id": "s1", "src": "/s.mp4", "in": 3.5, "out": 10, "speed": 1}
    ]);
    assert_eq!(w["klipy"], klipy);
    // słowo, chwila w filmie po cięciu, decyzja, która je wycięła
    let slowa = json!([["raz", 0, null], ["yyy", null, 1], ["dwa", 2, null]]);
    assert_eq!(w["slowa"], slowa);
    let caly = json!([{"id": "s0", "src": "m", "in": 0, "out": 5, "speed": 1}]);
    assert_eq!(w["tylko_mowa"], caly);
    assert_eq!(w.get("nic"), Some(&Value::Null));
}
