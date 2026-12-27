//! Edytor filmów HQ, 46-uwagi.js: kadr jak w podglądzie, zaznaczenie kadru i prośba do Wideografa z uwagami.

#[path = "edytor/mod.rs"]
mod js;

use js::w_node;
use serde_json::json;

const PLIKI: [&str; 1] = ["46-uwagi.js"];

/// Zrzut kadru trafia tam, gdzie widzi go użytkownik (object-fit, object-position i scale podglądu).
#[test]
fn kadr_rysowany_jak_podglad() {
    let kod = "return Object.fromEntries(Object.entries(dane).map(([nazwa, a]) => [nazwa, fitBox(...a)]));";
    let dane = json!({
        "contain": [1920, 1080, 1080, 1920, {"fit": "contain"}],
        "rozmyte": [1920, 1080, 1080, 1920, {"fit": "blur", "zoom": 2}],
        "cover": [1920, 1080, 1080, 1920, {"fit": "cover", "fx": 0.5, "fy": 0.5}],
        "lewo": [1920, 1080, 1080, 1920, {"fit": "cover", "fx": 0, "fy": 0.5}],
        "zoom": [1920, 1080, 1920, 1080, {"fit": "cover", "fx": 0.25, "fy": 0.5, "zoom": 2}],
        "zly": [1920, 1080, 1920, 1080, {"fit": "cover", "fx": 7, "zoom": 99}]
    });
    let Some(w) = w_node(&PLIKI, kod, dane) else { return };

    // pasy u góry i u dołu
    assert_eq!(w["contain"], json!({"x": 0, "y": 656.25, "w": 1080, "h": 607.5}));
    // ujęcie całe, tło rysuje blurBg
    assert_eq!(w["rozmyte"], w["contain"]);
    assert_eq!(w["cover"]["h"], json!(1920));
    let x = w["cover"]["x"].as_f64().unwrap();
    assert!((x + 1166.6667).abs() < 5e-4, "{x}");
    // punkt skupienia: lewa krawędź
    assert_eq!(w["lewo"]["x"], json!(0));
    // scale(2) wokół (25%, 50%)
    assert_eq!(w["zoom"], json!({"x": -480, "y": -540, "w": 3840, "h": 2160}));
    // wartości spoza zakresu przycięte: fx do 1, zoom do 3
    assert_eq!(w["zly"], json!({"x": -3840, "y": -1080, "w": 5760, "h": 3240}));
}

#[test]
fn zaznaczenie_kadru_i_rozmiar() {
    let kod = "return { kadry: dane.kadry.map((a) => shotRect(...a)),
  rozmiary: dane.rozmiary.map((a) => shotSize(...a)), zegar: dane.czasy.map((s) => edClock(s)) };";
    let dane = json!({
        "kadry": [
            [{"x": 0.5, "y": 0.5}, {"x": 0.51, "y": 0.5}, 1080, 1920],
            [{"x": 0.8, "y": 0.9}, {"x": 0.2, "y": 0.5}, 1080, 1920],
            [{"x": -1, "y": -1}, {"x": 2, "y": 0.5}, 1000, 1000]
        ],
        "rozmiary": [[800, 600], [1080, 1920]],
        "czasy": [4.24, 65, -3]
    });
    let Some(w) = w_node(&PLIKI, kod, dane) else { return };

    let kadry = json!([
        // kliknięcie = cały kadr
        {"x": 0, "y": 0, "w": 1080, "h": 1920, "full": true},
        // zaznaczenie od prawego dolnego rogu
        {"x": 216, "y": 960, "w": 648, "h": 768, "full": false},
        // punkty poza podglądem
        {"x": 0, "y": 0, "w": 1000, "h": 500, "full": false}
    ]);
    assert_eq!(w["kadry"], kadry);
    assert_eq!(w["rozmiary"], json!([[800, 600], [720, 1280]]));
    assert_eq!(w["zegar"], json!(["0:04.2", "1:05.0", "0:00.0"]));
}

/// Tylko otwarte uwagi w kolejności osi, kadry jako ścieżki, najwyżej 4 obrazy dla modelu.
#[test]
fn prosba_z_uwagami_i_kadrami() {
    const OBRAZ: &str = "data:image/jpeg;base64,";
    let kod = "const urls = (p) => (p === dane.bez_obrazu ? null : dane.obraz + p);
return dane.prosby.map((p) => askMessage({ ...p, urls }));";
    let dane = json!({
        "obraz": OBRAZ,
        "bez_obrazu": "/inbox/k5.jpg",
        "prosby": [
            {
                "path": "/opt/data/jarvo/workspaces/x/film.mp4", "cursor": 3.3, "where": "nic", "text": "",
                "shot": {"path": "/inbox/ogolny.jpg"},
                "notes": [
                    {"id": "n2", "t": 9.5, "text": "literówka w napisie", "img": "/inbox/k2.jpg"},
                    {"id": "n1", "t": 4.24, "text": "  za szybko  ", "img": "/inbox/k1.jpg"},
                    {"id": "n0", "t": 1, "text": "zrobione wcześniej", "done": true, "odp": "ok"},
                    {"id": "n3", "t": 12, "text": "", "img": "/inbox/k3.jpg"},
                    {"id": "n4", "t": 13, "text": "x", "img": "/inbox/k4.jpg"},
                    {"id": "n5", "t": 14, "text": "y", "img": "/inbox/k5.jpg"}
                ]
            },
            {"path": "/f/film.mov", "cursor": 0, "text": "dodaj lektora", "notes": []}
        ]
    });
    let Some(w) = w_node(&PLIKI, kod, dane) else { return };

    let m = w[0]["message"].as_str().unwrap();
    for fragment in [
        "Projekt montażu: `/opt/data/jarvo/workspaces/x/film.edycja.json` · kursor 0:03.3",
        "Prośba: zajmij się uwagami z osi",
        "Kadr do prośby: `/inbox/ogolny.jpg` (obraz 1)",
        "Uwagi na osi",
        "[n3] 0:12.0: „zobacz kadr”",
        "jarvo skrypt projekt uwaga <film> <id> --zrobione",
        "(obraz 4)",
    ] {
        assert!(m.contains(fragment), "brak {fragment:?}:\n{m}");
    }
    let n1 = m.find("[n1] 0:04.2: „za szybko”").unwrap();
    let n2 = m.find("[n2] 0:09.5").unwrap();
    assert!(n1 < n2, "uwagi nie w kolejności osi:\n{m}");
    assert!(!m.contains("n0"), "zamknięta uwaga w prośbie:\n{m}");
    assert!(!m.contains("(obraz 5)"), "za dużo obrazów:\n{m}");
    // limit obrazów, reszta jako ścieżki
    let nazwy = ["ogolny", "k1", "k2", "k3", "k4", "k5"];
    let kadry = nazwy.map(|k| format!("/inbox/{k}.jpg"));
    assert_eq!(w[0]["attachments"], json!(kadry));
    let obrazy: Vec<_> = kadry[..4].iter().map(|k| format!("{OBRAZ}{k}")).collect();
    assert_eq!(w[0]["images"], json!(obrazy));

    let m = w[1]["message"].as_str().unwrap();
    for fragment in [
        "Prośba: dodaj lektora",
        "film.edycja.json",
        "skill `typografia-edit`",
        "jarvo skrypt typografia pokaz / popraw / paleta / style / sylwetki <film>",
    ] {
        assert!(m.contains(fragment), "brak {fragment:?}:\n{m}");
    }
    for fragment in ["Uwagi na osi", "uwaga <film>"] {
        assert!(!m.contains(fragment), "{fragment:?} bez uwag:\n{m}");
    }
    assert_eq!(w[1]["attachments"], json!([]));
    assert_eq!(w[1]["images"], json!([]));
}
