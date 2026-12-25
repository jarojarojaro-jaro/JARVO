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

#[test]
fn jeden_telefon_dostaje_tylko_jedno_z_zadan_naraz() {
    const ZADAN: usize = 12;
    let t = Temp::nowy();
    let home = t.p().join("dane").join("profiles").join("jarvo");
    fs::create_dir_all(&home).unwrap();
    let home = home.to_string_lossy().into_owned();
    let start = std::sync::Barrier::new(ZADAN);
    let wolne: usize = std::thread::scope(|s| {
        let watki: Vec<_> = (0..ZADAN)
            .map(|i| {
                let (home, start) = (home.clone(), &start);
                s.spawn(move || {
                    let _kontekst = ustaw_zwrotny(Box::new(move |nazwa: &str, _: Value| match nazwa {
                        "hermes_home" => Ok(Value::String(home.clone())),
                        _ => Ok(Value::Null),
                    }));
                    start.wait();
                    urzadzenia::zajmij_zasob(&format!("tablet-{i}"), &format!("sesja:{i}")).unwrap();
                    let zajety = urzadzenia::zajmij_zasob("telefon", &format!("sesja:{i}")).unwrap();
                    usize::from(zajety.is_none())
                })
            })
            .collect();
        watki.into_iter().map(|w| w.join().unwrap()).sum()
    });
    assert_eq!(wolne, 1);
    let zapis = fs::read_to_string(t.p().join("stan").join("telefon-zadania.json")).unwrap();
    let dane: Value = serde_json::from_str(&zapis).unwrap();
    assert_eq!(
        dane.as_object().unwrap().len(),
        ZADAN + 1,
        "zgubiona rezerwacja: {dane}"
    );
}

#[test]
fn bez_zapisu_albo_zamka_rezerwacji_urzadzenie_nie_jest_wolne() {
    for zepsuty in ["telefon-zadania.json", "telefon-zadania.lock"] {
        let t = Temp::nowy();
        let home = t.p().join("dane").join("profiles").join("jarvo");
        fs::create_dir_all(&home).unwrap();
        // katalog w miejscu pliku: zapis (albo zamek) nie może się udać
        fs::create_dir_all(t.p().join("stan").join(zepsuty)).unwrap();
        let home = home.to_string_lossy().into_owned();
        let _kontekst = ustaw_zwrotny(Box::new(move |nazwa: &str, _: Value| match nazwa {
            "hermes_home" => Ok(Value::String(home.clone())),
            _ => Ok(Value::Null),
        }));
        let telefon = urzadzenia::telefon_wolny("mcp__phone__act", &json!({"phone": "third"}), "", "s1");
        assert_eq!(telefon.expect("telefon bez rezerwacji")["action"], "block", "{zepsuty}");
        let pulpit = urzadzenia::jeden_pulpit("pulpit", &json!({"akcja": "klik"}), "", "s1");
        assert_eq!(pulpit.expect("pulpit bez rezerwacji")["action"], "block", "{zepsuty}");
    }
}
