//! Odmowy modelu zwykłym zdaniem. Teksty błędów mają kształt z klienta Hermesa (`Error code: … - {…}`).

use super::*;

fn odmowa(surowy: &str, powod: &str, dostawca: &str) -> (String, String, String) {
    let b = blad_modelu(surowy, powod, dostawca, "", "").unwrap_or_else(|| panic!("brak komunikatu: {surowy}"));
    let pole = |nazwa: &str| b[nazwa].as_str().unwrap_or("").to_owned();
    (pole("kod"), pole("komunikat"), pole("komunikat_en"))
}

#[test]
fn odmowa_dostawcy_mowi_co_sie_stalo_i_co_zrobic() {
    for (surowy, powod, dostawca, kod, pl, en) in [
        (
            "Error code: 429 - {'error': {'message': 'Rate limit reached'}}",
            "",
            "openrouter",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "",
            "rate_limited",
            "deepseek",
            "limit_modelu",
            "za dużo zapytań",
            "too many requests",
        ),
        (
            "Error code: 429 - {'error': {'code': 'insufficient_quota'}}",
            "",
            "openai-api",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 402 - {'error': {'message': 'Payment Required'}}",
            "",
            "openrouter",
            "model",
            "skończyły się środki",
            "run out of credits",
        ),
        (
            "Error code: 412 - {'error': {'message': 'Account x is suspended, possibly due to reaching the monthly spending limit'}}",
            "",
            "custom",
            "model",
            "Dostawca modelu",
            "The model provider",
        ),
        (
            "Error code: 401 - {'error': {'message': 'Incorrect API key provided'}}",
            "",
            "anthropic-api",
            "klucz",
            "klucz API jest zły",
            "API key is wrong",
        ),
        (
            "Error code: 503 - overloaded",
            "",
            "gemini",
            "awaria_modelu",
            "awaria po stronie dostawcy",
            "outage",
        ),
        (
            "Connection error.",
            "",
            "openrouter",
            "siec_modelu",
            "Sprawdź internet",
            "internet connection",
        ),
    ] {
        let (k, p, e) = odmowa(surowy, powod, dostawca);
        assert_eq!(k, kod, "{surowy}");
        assert!(p.contains(pl) && p.contains("Ponów"), "{surowy}: {p}");
        assert!(e.contains(en) && e.contains("Retry"), "{surowy}: {e}");
    }
}

#[test]
fn model_na_tym_komputerze_i_konto_z_logowaniem_maja_swoje_komunikaty() {
    assert_eq!(odmowa("Connection refused", "", "local-ai").0, "lokalny_serwer");
    assert_eq!(
        odmowa("Error code: 401 - not authenticated", "", "openai-codex").0,
        "brak_logowania"
    );
    assert!(blad_modelu("list index out of range", "", "openrouter", "", "").is_none());
}

/// Rozmówca omp z jednym podagentem w katalogu sesji. Każdy `start` to panel uruchomiony od nowa na tych samych danych.
struct SesjaOmp(tempfile::TempDir);

impl SesjaOmp {
    fn nowa() -> Self {
        let dom = tempfile::tempdir_in(std::env::var("HOME").unwrap()).unwrap();
        let s = SesjaOmp(dom);
        let konfig = s.0.path().join("jarvo/konfig");
        std::fs::create_dir_all(&konfig).unwrap();
        std::fs::create_dir_all(s.0.path().join("op/skrzynka")).unwrap();
        std::fs::create_dir_all(s.0.path().join("op/sesje/1_01a13b13-14db")).unwrap();
        std::fs::write(s.0.path().join("op/sesje/1_01a13b13-14db.jsonl"), "").unwrap();
        let wpis = serde_json::json!({"op": {"nazwa": "Operator", "skrzynka": s.0.path().join("op/skrzynka"),
            "panel": {"zaplecze": "omp", "sesje": s.0.path().join("op/sesje"), "sesja": "01a13b13-14db"}}});
        std::fs::write(konfig.join("sesje.json"), wpis.to_string()).unwrap();
        s
    }

    fn start(&self) -> Rejestr {
        let home = self.0.path().to_path_buf();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = Rejestr::nowy(home, hub, brama, lokalne);
        rej.omp_synchronizuj();
        rej.omp_czujnik_tik_sync();
        rej
    }

    fn odpowiedz(&self, podagent: &str, tekst: &str) {
        use std::io::Write;
        let plik = self.0.path().join(format!("op/sesje/1_01a13b13-14db/{podagent}.jsonl"));
        let mut f = std::fs::File::options().append(true).create(true).open(plik).unwrap();
        writeln!(f, r#"{{"type":"custom_message","customType":"irc:incoming"}}"#).unwrap();
        writeln!(
            f,
            "{}",
            serde_json::json!({"type": "message", "message": {"role": "assistant", "stopReason": "stop",
                "content": [{"type": "text", "text": tekst}]}})
        )
        .unwrap();
    }
}

#[test]
fn koniec_podagenta_staje_na_osi_raz_i_nie_budzi_agenta() {
    let s = SesjaOmp::nowa();
    let rej = s.start();
    let wid = {
        let db = rej.db().unwrap();
        let r = db.rozmowca(db.polaczenie(), "s:op").unwrap().unwrap();
        r["watek_id"].as_str().unwrap().to_owned()
    };
    std::thread::sleep(std::time::Duration::from_millis(20));
    let klucz = ["sk-ant-", "api03-abcdefghijklmnopqrstuvwxyz0123456789"].concat();
    s.odpowiedz(
        "Astra",
        &format!("**Gotowe**: raport w `~/praca/x/RAPORT.md`, podgląd https://jarvo.dev/p. Klucz {klucz}"),
    );
    rej.omp_czujnik_tik_sync();
    rej.omp_czujnik_tik_sync();
    let ramki = rej.hub().ramki();
    let ile = |typ: &str| {
        ramki
            .iter()
            .filter(|(_, r)| r.contains(&format!("event: {typ}\n")))
            .count()
    };
    assert_eq!((ile("watek.wpis"), ile("rozmowca.koniec")), (1, 1));
    let wpis = ramki.iter().find(|(_, r)| r.contains("event: watek.wpis\n")).unwrap();
    assert_eq!(wpis.0.as_deref(), Some(wid.as_str()));

    // koniec przy zamkniętym panelu, potem dwa starty
    drop(rej);
    s.odpowiedz("Neon", "Druga praca skończona.");
    drop(s.start());
    let rej = s.start();
    let db = rej.db().unwrap();
    let wpisy = db.wpisy(db.polaczenie(), &wid, None, None, 50).unwrap();
    let nazwy: Vec<&str> = wpisy.iter().filter_map(|w| w["dane"]["nazwa"].as_str()).collect();
    assert_eq!(nazwy, ["Astra", "Neon"]);
    let dane = &wpisy[0]["dane"];
    assert_eq!(
        (dane["typ"].as_str(), dane["stan"].as_str()),
        (Some("koniec_pracy"), Some("gotowe"))
    );
    assert!(
        dane["skrot"]
            .as_str()
            .unwrap()
            .starts_with("Gotowe: raport w RAPORT.md, podgląd")
    );
    assert_eq!(dane["linki"], serde_json::json!(["https://jarvo.dev/p"]));
    assert!(dane["wynik"].as_str().unwrap().contains("**Gotowe**"));
    assert!(!wpisy[0].to_string().contains("abcdefghijklmnop"));
    let watek = db.watek(db.polaczenie(), &wid).unwrap().unwrap();
    assert_eq!(watek["nieprzeczytane"].as_i64(), Some(2));
    assert!(db.przebiegi_watku(db.polaczenie(), &wid, true).unwrap().is_empty());
}
