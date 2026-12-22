//! Testy Rusta wtyczki zgód: przypadki z tests/test_zgody_telefon.py, które w oryginale wołały funkcje wewnętrzne
//! wtyczki (`_cialo_odpowiada`), a w Ruście nie są wystawione przez cienki styk Pythona.

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use jarvo_zgody::{urzadzenia, ustaw_zwrotny};
use serde_json::{Value, json};

static LICZNIK: AtomicU32 = AtomicU32::new(0);

struct Temp(PathBuf);

impl Temp {
    fn nowy() -> Self {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("jarvo-zgody-test-{}-{numer}", std::process::id()));
        fs::create_dir_all(&p).unwrap();
        Temp(p)
    }

    fn p(&self) -> &Path {
        &self.0
    }
}

impl Drop for Temp {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn sonda_ciala_bez_serwera_falsz() {
    let t = Temp::nowy();
    let home = t.p().join("dane").join("profiles").join("jarvo");
    fs::create_dir_all(&home).unwrap();
    let stan = t.p().join("stan");
    fs::create_dir_all(&stan).unwrap();
    fs::write(
        stan.join("telefon.json"),
        json!({"adresy": {"third": "127.0.0.2:5555"}}).to_string(),
    )
    .unwrap();
    let home_tekst = home.to_string_lossy().into_owned();
    let here_tekst = t.p().join("wtyczka").to_string_lossy().into_owned();
    let _kontekst = ustaw_zwrotny(Box::new(move |nazwa: &str, _argumenty: Value| match nazwa {
        "hermes_home" => Ok(Value::String(home_tekst.clone())),
        "here" => Ok(Value::String(here_tekst.clone())),
        _ => Ok(Value::Null),
    }));
    assert!(!urzadzenia::cialo_odpowiada("third"));
    assert!(!urzadzenia::cialo_odpowiada("nieznany"));
}
