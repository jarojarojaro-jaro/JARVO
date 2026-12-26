//! Skarbiec wiedzy pod wskazaną ścieżką: `jarvo skrypt wiedza --skarbiec KATALOG szukaj|czytaj|indeksuj|lint …`.

use jarvo_fundament::blad::{Blad, Rodzaj};
use serde_json::{Value, json};

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let bez_modelu = |nazwa: &str, _: Value| -> Result<Value, Blad> {
        Err(Blad::komunikat(
            Rodzaj::Runtime,
            format!("{nazwa}: to polecenie z modelem uruchamia `jarvo wiedza`"),
        ))
    };
    match jarvo_wiedza::dyspozytor("wiedza.main", &json!({"argv": argv}), &bez_modelu) {
        Ok(kod) => kod.as_i64().and_then(|k| i32::try_from(k).ok()).unwrap_or(1),
        Err(e) => {
            eprintln!("wiedza: {e}");
            1
        }
    }
}
