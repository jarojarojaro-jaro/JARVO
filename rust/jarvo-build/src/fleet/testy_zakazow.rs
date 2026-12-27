//! Wspólne zakazy floty z `shared/security/deny.yaml` tak, jak trafiają do `approvals.deny` każdego profilu.

use super::*;

#[test]
fn zakazy_blokuja_instalacje_sterownika_i_gniazda_komputera() {
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    let plik = wczytaj_yaml(&app.join("shared/security/deny.yaml")).unwrap();
    let wspolne: Vec<String> = plik["deny"].as_array().unwrap().iter().map(jako_tekst).collect();
    let fleet = Fleet {
        app,
        raw: serde_json::json!({}),
        agents: Vec::new(),
        nakladka: None,
        wlasciciel: Map::new(),
        dostepni: HashSet::new(),
    };
    let uklad = UkladBudowy {
        dane: "/home/jan/dane".to_owned(),
        dom: "/home/jan".to_owned(),
        ..UkladBudowy::default()
    };
    let deny = zakazy(&wspolne, &fleet, &uklad).unwrap();
    for wzor in [
        "*computer-use install*",
        "*trycua/cua*",
        "*cua-driver*",
        "*/home/jan/dane/jarvo/komputer*",
        "*~/dane/jarvo/komputer*",
        "*$HERMES_HOME/jarvo/komputer*",
    ] {
        assert!(deny.iter().any(|d| d == wzor), "{wzor}: {deny:#?}");
    }
}
