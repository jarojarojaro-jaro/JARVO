//! Testy wewnętrznych funkcji `wyciag.rs` przeniesione 1:1 z `tests/test_wiedza_plugin.py`
//! (wyrocznia `c69cbc2b`): `_zapis_rozmowy`, `_nadawca` i `_dosc_tresci`.
//!
//! Plik jest dołączany na końcu `wyciag.rs` przez:
//!
//! ```rust
//! #[cfg(test)]
//! #[path = "wyciag_testy.rs"]
//! mod testy;
//! ```

use serde_json::json;

use super::{dosc_tresci, nadawca, zapis_rozmowy};

#[test]
fn skrocony_zapis_zachowuje_autora_urwanej_wypowiedzi() {
    let dlugi = format!("{}blokada bywa wyborem.", "Moim zdaniem ".repeat(2000));
    let historia = json!([
        {"role": "user", "content": "Co sądzisz?"},
        {"role": "assistant", "content": dlugi},
        {"role": "user", "content": "Nie zgadzam się."}
    ]);
    let (czesci, tury, nowe) = zapis_rozmowy(&historia, "jarvo-web", 0, &[]).expect("zapis rozmowy");
    assert_eq!(czesci.len(), 2);
    let dluga = &czesci[0];
    let krotka = &czesci[1];
    let linie: Vec<&str> = dluga.zapis.splitlines().collect();
    assert_eq!(linie[0], "[…początek pominięty…]");
    assert!(linie[1].starts_with("AGENT jarvo-web: …"));
    assert!(dluga.zapis.ends_with("blokada bywa wyborem."));
    assert_eq!(krotka.zapis, "WŁAŚCICIEL: Nie zgadzam się.");
    assert_eq!((dluga.od, dluga.do_, krotka.od, krotka.do_, tury), (1, 1, 2, 2, 2));
    assert_eq!(nowe, vec!["Co sądzisz?".to_owned(), "Nie zgadzam się.".to_owned()]);
}

#[test]
fn etykieta_nadawcy_w_kanale_wlasciciela() {
    const PRZYPADKI: &[(&str, &str)] = &[
        ("[Automat] kopia zapasowa skończona", "AUTOMAT"),
        ("[Kontrola] dysk zajęty w 81%", "AUTOMAT"),
        ("[Ping] brama odpowiada", "AUTOMAT"),
        ("[Strażnik] zapis hasła w pamięci zablokowany", "AUTOMAT"),
        ("[System] restart bramy po aktualizacji", "AUTOMAT"),
        ("Kontrola stanu: wszystko działa", "AUTOMAT"),
        ("[Automat Operatora] raport nocny", "AUTOMAT"),
        ("Operator: wgraj poprawkę na serwer", "OPERATOR"),
        ("Operator prosi o raport z kart", "OPERATOR"),
        ("[Operator] każde ffmpeg puszczaj z nice -n 15", "OPERATOR"),
        ("(Operator) sprawdź konto Qogita", "OPERATOR"),
        ("Od Operatora: przenieś karty do archiwum", "OPERATOR"),
        ("Zlecenie od JARO: lista hackathonów na grudzień", "OPERATOR"),
        ("Polecenie właściciela (przez Operatora): publikuj tylko za zgodą", "OPERATOR"),
        ("[jaro] nie pisz do mnie w nocy", "WŁAŚCICIEL"),
        ("Operatorka z banku dzwoniła starszy", "WŁAŚCICIEL"),
        ("Pamiętaj: raport zawsze w piątek", "WŁAŚCICIEL"),
    ];
    for &(tekst, etykieta) in PRZYPADKI {
        for wariant in [
            tekst.to_owned(),
            format!(" \n\t{}", tekst.to_uppercase()),
            tekst.to_lowercase(),
        ] {
            assert_eq!(nadawca(&wariant), etykieta, "{wariant}");
        }
        let wiadomosci = json!([
            {"role": "user", "content": tekst},
            {"role": "assistant", "content": "Przyjąłem."}
        ]);
        let (czesci, tury, nowe) = zapis_rozmowy(&wiadomosci, "jarvo", 0, &[]).expect("zapis rozmowy");
        assert_eq!(czesci.len(), 1);
        let czesc = &czesci[0];
        assert_eq!(czesc.zapis, format!("{etykieta}: {tekst}\nAGENT jarvo: Przyjąłem."));
        assert_eq!(czesc.wiadomosci, vec![(etykieta.to_owned(), tekst.to_owned())]);
        let oczekiwane = if etykieta == "AUTOMAT" {
            Vec::<String>::new()
        } else {
            vec![tekst.to_owned()]
        };
        assert_eq!(nowe, oczekiwane);
        assert_eq!(tury, 1);
    }
}

#[test]
fn dosc_tresci_progi() {
    assert!(!dosc_tresci(&["gdzie jest kod strony?"]));
    assert!(dosc_tresci(&["a", "b"]));
    let dlugi = "x".repeat(300);
    assert!(dosc_tresci(&[dlugi.as_str()]));
}
