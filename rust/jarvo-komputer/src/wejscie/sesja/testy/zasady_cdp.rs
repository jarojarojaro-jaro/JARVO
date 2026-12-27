//! Końcowy werdykt zasad w sesji Komputera i pamięć prób okienka „jestem człowiekiem” na kartę.

use super::*;
use crate::zasady::testy_cdp::{Ctx, bez_maski, el, el_z, klik, pisz};
use jarvo_logika_komputera::infra_zasady::{ODMOWA, TAK};

const STRONA: &str = "dataannotation.tech";
const ADRES: &str = "https://app.dataannotation.tech/signup";
const KARTA_ZADANIA: &str = "t_87d11e3a";

fn werdykt(nazwa: &str, args: Value, ctx: &Ctx) -> Werdykt {
    ocen_zasad(1, nazwa, &args, ctx, || false, &mut bez_maski)
}

fn ustaw_karte(sesja: &SesjaNatywna, karta: &str) {
    sesja._karta(Some(&json!({"karta": karta, "tablica": "default"})));
}

/// Kolejna sesja tego samego wejścia, na własnym gnieździe `numer`.
fn nastepna_sesja(s: &Scena, numer: u32, karta: Option<&str>) -> Arc<SesjaNatywna> {
    let gniazdo_sesji = s.katalog.sciezka().join(format!("g{numer}")).join("cua.sock");
    let adres = gniazdo_sesji.to_str().unwrap();
    let gniazdo = Gniazdo::utworz(adres).unwrap();
    let _klient = UnixStream::connect(adres).unwrap();
    let strumien = gniazdo.przyjmij(&mut || Ok(())).unwrap().unwrap();
    let sesja = SesjaNatywna::nowa(strumien, Arc::clone(&s.wejscie));
    if let Some(karta) = karta {
        ustaw_karte(&sesja, karta);
    }
    sesja
}

/// Scena z formularzem rejestracji zamiast kasy, w sesji karty zadania.
fn rejestracja() -> Scena {
    let s = Scena::nowa();
    s.atrapa.okno.stan().url = ADRES.to_owned();
    ustaw_karte(&s.sesja, KARTA_ZADANIA);
    s
}

fn weryfikacja(sesja: &SesjaNatywna) -> (String, i64, bool) {
    sesja.ctx.weryfikacja_ctx(&json!({"window_id": 3})).unwrap()
}

/// Zapis kliknięcia w okienko „jestem człowiekiem”, które zasady dopuściły jako pierwszą próbę.
fn zapisz_klik(sesja: &SesjaNatywna, mut w: Werdykt) {
    let ocena = Ocena::nowa(&sesja.ctx);
    *ocena.proba_weryfikacji.borrow_mut() = Some(STRONA.to_owned());
    sesja._zapisz(&ocena, "click", &json!({"window_id": 3}), &mut w);
}

#[test]
fn zgoda_nie_wysyla_formularza_skrotem() {
    let formularz = json!({"w_formularzu": true, "formularz": [el("button", "Zapłać 5 PLN")]});
    let pole = Ctx::na_fokus(el_z("textbox", "E-mail", "", formularz)).ze_zgoda();
    for (nazwa, dodatki) in [
        ("press_key", json!({"key": "Return"})),
        ("press_key", json!({"key": "\r"})),
        ("hotkey", json!({"keys": ["ctrl", "Enter"]})),
        ("type_text", json!({"text": "adres\n"})),
    ] {
        let w = werdykt(nazwa, pisz(dodatki.clone()), &pole);
        assert_eq!(
            (w.kod.as_str(), w.wolno()),
            ("platnosc_klik", false),
            "{nazwa} {dodatki}"
        );
    }
    assert!(werdykt("type_text", pisz(json!({"text": "kontakt@example.org"})), &pole).wolno());

    let przycisk = Ctx::na_fokus(el("button", "Zapłać 5 PLN")).ze_zgoda();
    let w = werdykt("type_text", pisz(json!({"text": " "})), &przycisk);
    assert_eq!(w.kod, "platnosc_klik");
    let przodkowie = json!({"przodkowie": [el("button", "Zapłać")]});
    let cena = Ctx::na_cel(el_z("StaticText", "5 PLN", "", przodkowie)).ze_zgoda();
    let w = werdykt("type_text", klik(json!({"text": " "})), &cena);
    assert_eq!(w.kod, "platnosc_klik");
    let blik = Ctx::na_cel(el("textbox", "Kod BLIK")).ze_zgoda();
    assert!(werdykt("type_text", klik(json!({"text": "123456"})), &blik).wolno());
}

/// To samo w całej sesji: karta z sejfu daje zgodę na płatność w tym oknie, ale nie na wysłanie jej klawiszem.
#[test]
fn zgoda_karty_z_sejfu_nie_wysyla_platnosci_klawiszem() {
    let s = Scena::nowa();
    s.wejscie
        .oznacz_bez_klikania(Some(&s.sesja.klucz_ekranu()), Some(3), KASA);
    *zamek(&s.atrapa.fokus) = pole_kasy("E-mail", "Zapłać 5 PLN");
    for (nazwa, args) in [
        ("press_key", json!({"key": "Return", "window_id": 3})),
        ("press_key", json!({"key": "\r", "window_id": 3})),
        ("type_text", json!({"text": "adres\n", "window_id": 3})),
    ] {
        let w = s.sesja._krok(nazwa, args);
        assert_eq!(w["structuredContent"]["rule"], "platnosc_klik", "{w}");
    }
    let w = s
        .sesja
        ._krok("type_text", json!({"text": "kontakt@example.org", "window_id": 3}));
    assert_eq!(w["structuredContent"]["ok"], true, "{w}");
    assert_eq!(s.platnosci(), 0);
}

/// Odmowa po ocenie (`element_zmieniony`) nie zjada próby, a druga sesja tej samej karty nie dostaje drugiego kliknięcia.
#[test]
fn proba_liczona_na_karte_dopiero_po_ostatecznym_werdykcie() {
    let s = rejestracja();
    assert_eq!(weryfikacja(&s.sesja), (STRONA.to_owned(), 0, false));
    zapisz_klik(
        &s.sesja,
        Werdykt::nowy(ODMOWA, "element_zmieniony", "strona zmieniła się", "", json!({})),
    );
    assert_eq!(weryfikacja(&s.sesja).1, 0);
    zapisz_klik(
        &s.sesja,
        Werdykt::nowy(TAK, "", "", "check box „Potwierdź, że jesteś człowiekiem”", json!({})),
    );
    for (numer, karta, proby) in [(2, Some(KARTA_ZADANIA), 1), (3, Some("t_00000001"), 0), (4, None, 0)] {
        let sesja = nastepna_sesja(&s, numer, karta);
        assert_eq!(weryfikacja(&sesja).1, proby, "{karta:?}");
    }
    let dziennik = std::fs::read_to_string(s.katalog.sciezka().join("komputer/dziennik.jsonl")).unwrap();
    let wpis: Value = serde_json::from_str(dziennik.lines().last().unwrap()).unwrap();
    assert_eq!((&wpis["narzedzie"], &wpis["decyzja"]), (&json!("click"), &json!("tak")));
}

/// Napis o nieudanej weryfikacji znika, ale strona dalej odrzuca, więc próba zostaje w pamięci karty.
#[test]
fn nieudana_weryfikacja_zostaje_w_pamieci_karty() {
    let s = rejestracja();
    let z_napisem = s
        .sesja
        .ctx
        .weryfikacja_ctx_z(&json!({"window_id": 3}), &|_| Some(ADRES.to_owned()), &|_, _| true);
    assert_eq!(z_napisem, Some((STRONA.to_owned(), 1, true)));
    assert_eq!(weryfikacja(&s.sesja), (STRONA.to_owned(), 1, false));
}
