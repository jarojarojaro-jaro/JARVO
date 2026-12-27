//! Akcja `stan` narzędzia `komputer`, gdy usługa nie działa.

use super::*;
use jarvo_fundament::testowe::Katalog;
use serde_json::json;

#[test]
fn stan_bez_uslugi_mowi_jak_ja_wlaczyc() {
    let k = Katalog::nowy();
    let mut env = Env::z_zadania(json!({"JARVO_ROOT": k.sciezka().to_str().unwrap()}).as_object());
    let args = json!({"akcja": "stan"});
    let odp = obsluz(&args, None, &mut env, std::process::id(), &mut EnvZmiany::default()).unwrap();
    let odp: Value = serde_json::from_str(&odp).unwrap();
    assert_eq!(odp["ok"], false, "{odp}");
    assert!(odp["blad"].as_str().unwrap().contains("jarvo komputer on"), "{odp}");
}

/// Na świeżej instalacji `stan` budzi Komputer i po udanym budzeniu pyta drugi raz; gdy budzenie się nie uda (np. brak
/// Chrome), agent dostaje jego powód.
#[test]
fn stan_budzi_komputer_i_zwraca_powod_braku() {
    let wylaczony = json!({"ok": false, "dziala": false, "blad": WYLACZONY});
    let mut pytania = 0;
    let odp = stan(
        None,
        true,
        |_, _| {
            pytania += 1;
            Ok(if pytania == 1 {
                wylaczony.clone()
            } else {
                json!({"ok": true, "wstrzymane": false, "sesje": 0, "atspi": true})
            })
        },
        String::new,
    )
    .unwrap();
    assert_eq!((&odp["ok"], &odp["dziala"]), (&json!(true), &json!(true)), "{odp}");
    assert_eq!(pytania, 2);

    let brak_chrome = || "Zainstaluj Google Chrome".to_owned();
    let odp = stan(None, true, |_, _| Ok(wylaczony.clone()), brak_chrome).unwrap();
    assert_eq!(odp["ok"], false, "{odp}");
    assert!(odp["blad"].as_str().unwrap().contains("Google Chrome"), "{odp}");
}
