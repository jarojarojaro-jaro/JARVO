//! Słownik ról CDP, zasady natywne i rdzeń zasad na opisach elementów takich, jakie daje sterownik CDP.

use super::*;
use crate::sterownik::{PASEK, Sterownik, adres_z_paska, rola_zasad};
use jarvo_fundament::testowe::Katalog;
use jarvo_logika_komputera::infra_zasady::{
    self, Kontekst, PROGRAM_PRZEGLADARKI, ROLE_HASLA, TAK, WSTRZYMANE, nieznany, wynik_odmowy,
};
use serde_json::json;
use std::cell::RefCell;
use std::sync::Arc;

const STRONA: &str = "dataannotation.tech";

/// Kontekst zasad podany przez test: cel, fokus, zgoda z karty i pamięć prób okienka „jestem człowiekiem”.
#[derive(Default)]
pub(crate) struct Ctx {
    cel: Option<Value>,
    fokus: Option<Value>,
    wstrzymane: bool,
    zgoda: bool,
    /// Liczba prób i czy weryfikacja się nie udała; `None` to kontekst bez pamięci prób.
    proby: Option<(i64, bool)>,
    proba: RefCell<Option<String>>,
}

impl Ctx {
    pub(crate) fn na_cel(cel: Value) -> Self {
        Self {
            cel: Some(cel),
            ..Self::default()
        }
    }

    pub(crate) fn na_fokus(fokus: Value) -> Self {
        Self {
            fokus: Some(fokus),
            ..Self::default()
        }
    }

    pub(crate) fn ze_zgoda(self) -> Self {
        Self { zgoda: true, ..self }
    }

    fn po_probach(self, proby: i64, nieudana: bool) -> Self {
        Self {
            proby: Some((proby, nieudana)),
            ..self
        }
    }
}

impl Kontekst for Ctx {
    type Blad = Blad;

    fn wstrzymane(&self) -> Result<bool, Blad> {
        Ok(self.wstrzymane)
    }

    fn powod_pauzy(&self) -> Result<String, Blad> {
        Ok("właściciel zatrzymał Komputer".to_owned())
    }

    fn cel(&self, _nazwa: &str, _args: &Value) -> Result<Option<Value>, Blad> {
        Ok(self.cel.clone())
    }

    fn fokus(&self, _args: &Value) -> Result<Option<Value>, Blad> {
        Ok(self.fokus.clone())
    }

    fn program(&self, pid: i64) -> Result<String, Blad> {
        Ok(if pid == 7 { PROGRAM_PRZEGLADARKI } else { "" }.to_owned())
    }

    fn aktywne_okno(&self) -> Result<Option<i64>, Blad> {
        Ok(Some(1))
    }

    fn pid_okna(&self, _okno: i64) -> Result<Option<i64>, Blad> {
        Ok(Some(7))
    }

    fn zgody(&self) -> Result<Vec<String>, Blad> {
        Ok(self.zgoda.then(|| "platnosc".to_owned()).into_iter().collect())
    }

    fn z_bledu(blad: Blad) -> Blad {
        blad
    }
}

impl KontekstNatywny for Ctx {
    fn weryfikacja(&self, _args: &Value) -> Result<Option<(String, i64, bool)>, Blad> {
        Ok(self.proby.map(|(proby, nieudana)| (STRONA.to_owned(), proby, nieudana)))
    }

    fn ustaw_probe_weryfikacji(&self, strona: Option<&str>) {
        *self.proba.borrow_mut() = strona.map(str::to_owned);
    }
}

pub(crate) fn bez_maski(tekst: &str) -> Result<String, Blad> {
    Ok(tekst.to_owned())
}

fn z(mut baza: Value, dodatki: Value) -> Value {
    baza.as_object_mut()
        .unwrap()
        .extend(dodatki.as_object().unwrap().clone());
    baza
}

/// Opis elementu taki, jaki daje sterownik CDP; `dodatki` zastępują pola opisu.
pub(crate) fn el_z(rola_cdp: &str, nazwa: &str, typ: &str, dodatki: Value) -> Value {
    let mut opis = json!({"rola": rola_zasad(rola_cdp, typ), "nazwa": nazwa, "atrybuty": {"tag": ""}, "przodkowie": [],
        "w_formularzu": false, "formularz": [], "zrodlo": "cdp"});
    if !typ.is_empty() {
        opis["atrybuty"]["text-input-type"] = json!(typ);
    }
    z(opis, dodatki)
}

pub(crate) fn el(rola_cdp: &str, nazwa: &str) -> Value {
    el_z(rola_cdp, nazwa, "", json!({}))
}

pub(crate) fn klik(dodatki: Value) -> Value {
    z(json!({"pid": 7, "window_id": 1, "element_token": "s1:3"}), dodatki)
}

pub(crate) fn pisz(dodatki: Value) -> Value {
    z(
        json!({"pid": 7, "window_id": 1, "delivery_mode": "foreground"}),
        dodatki,
    )
}

fn natywnie(nazwa: &str, args: Value, ctx: &Ctx) -> Option<Werdykt> {
    ocen(nazwa, &args, ctx, &mut bez_maski)
}

fn rdzen(nazwa: &str, args: Value, ctx: &Ctx) -> Werdykt {
    infra_zasady::ocen(nazwa, &args, ctx, &mut bez_maski).unwrap()
}

#[track_caller]
fn sprawdz(w: Option<Werdykt>, decyzja: &str, kod: &str) -> Werdykt {
    let w = w.expect("zasada natywna nie wydała werdyktu");
    assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (decyzja, kod), "{}", w.powod);
    w
}

fn turnstile() -> Value {
    el("checkbox", "Potwierdź, że jesteś człowiekiem")
}

#[test]
fn slownik_rol_cdp() {
    for (cdp, oczekiwana) in [
        ("button", "push button"),
        ("link", "link"),
        ("textbox", "entry"),
        ("searchbox", "entry"),
        ("combobox", "combo box"),
        ("checkbox", "check box"),
        ("radio", "radio button"),
        ("menuitem", "menu item"),
        ("menuitemcheckbox", "check menu item"),
        ("menuitemradio", "radio menu item"),
        ("tab", "page tab"),
        ("switch", "toggle button"),
        ("PopUpButton", "push button"),
        ("RootWebArea", "document web"),
        ("form", "form"),
        ("dialog", "dialog"),
    ] {
        assert_eq!(rola_zasad(cdp, ""), oczekiwana, "{cdp}");
    }
}

#[test]
fn pole_hasla_po_atrybucie_type() {
    assert_eq!(rola_zasad("textbox", "password"), "password text");
    assert_eq!(rola_zasad("textbox", "email"), "entry");
    assert!(ROLE_HASLA.contains(&"password text"));
}

/// Przodek-przycisk z napisem „Zapłać” blokuje klik w tekst w środku tylko wtedy, gdy jego rola jest rolą działania.
#[test]
fn role_dzialania_zasad_pokrywaja_przyciski_i_linki_cdp() {
    for cdp in [
        "button",
        "link",
        "menuitem",
        "menuitemcheckbox",
        "menuitemradio",
        "tab",
        "checkbox",
        "radio",
        "PopUpButton",
        "switch",
    ] {
        assert!(ROLE_DZIALANIA.contains(&rola_zasad(cdp, "").as_str()), "{cdp}");
    }
}

#[test]
fn rdzen_zasad_na_opisie_z_cdp() {
    let cena = json!({"przodkowie": [{"rola": "push button", "nazwa": "Zapłać teraz"}]});
    for (cel, decyzja, kod) in [
        (el("link", "Zaloguj się"), TAK, ""),
        (el("menuitem", "Kup teraz"), CZLOWIEK, "przycisk_wrazliwy"),
        (el("button", "Dodaj do koszyka"), TAK, ""),
        (el("checkbox", "Akceptuję regulamin sklepu"), TAK, ""),
        (el_z("StaticText", "129 zł", "", cena), CZLOWIEK, "przycisk_wrazliwy"),
    ] {
        let w = rdzen("click", klik(json!({})), &Ctx::na_cel(cel.clone()));
        assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (decyzja, kod), "{cel}");
    }
}

#[test]
fn wpisanie_kodu_na_wierzchu_w_pole_platnosci_z_cdp() {
    for pole in [
        el_z("textbox", "Numer karty", "", json!({"autocomplete": "cc-number"})),
        el_z(
            "textbox",
            "",
            "",
            json!({"atrybuty": {"tag": "input", "autocomplete": "cc-number"}}),
        ),
        el("textbox", "Kod BLIK"),
    ] {
        let ctx = Ctx::na_fokus(pole);
        let wpisz = |ctx: &Ctx| rdzen("type_text", pisz(json!({"text": "123456"})), ctx);
        let w = wpisz(&ctx);
        assert_eq!(w.decyzja, CZLOWIEK);
        assert_eq!(w.kod, "pole_wrazliwe");
        assert!(w.powod.contains("pole"));
        assert!(wpisz(&ctx.ze_zgoda()).wolno());
    }
}

#[test]
fn wpisanie_kodu_na_wierzchu_w_pole_logowania_z_cdp() {
    for pole in [
        el_z("textbox", "Hasło", "password", json!({})),
        el("textbox", "Kod SMS"),
        el_z(
            "textbox",
            "",
            "",
            json!({"atrybuty": {"tag": "input", "autocomplete": "one-time-code"}}),
        ),
    ] {
        assert!(rdzen("type_text", pisz(json!({"text": "123456"})), &Ctx::na_fokus(pole)).wolno());
    }
}

#[test]
fn aktywny_formularz_z_cdp_odroznia_platnosc_od_wyszukiwania_i_logowania() {
    for (rola, etykieta, typ, przycisk, kod) in [
        ("textbox", "E-mail", "email", "Zapłać 129 zł", "formularz_wrazliwy"),
        ("searchbox", "Szukaj", "", "Szukaj", ""),
        ("textbox", "Hasło", "password", "Wyślij", ""),
    ] {
        let opis = json!({
            "stany": ["editable", "single-line"], "w_formularzu": true,
            "formularz": [{"rola": "push button", "nazwa": przycisk}]
        });
        let ctx = Ctx::na_fokus(el_z(rola, etykieta, typ, opis));
        let w = rdzen("press_key", pisz(json!({"key": "Return"})), &ctx);
        assert_eq!(w.kod, kod);
        assert_eq!(w.wolno(), kod.is_empty());
    }
}

#[test]
fn enter_w_polu_wieloliniowym_formularza_kontaktowego_przechodzi() {
    let wiadomosc = el_z(
        "textbox",
        "Wiadomość",
        "",
        json!({"atrybuty": {"tag": "textarea"}, "stany": ["editable", "multi-line"], "w_formularzu": true,
            "formularz": [{"rola": "push button", "nazwa": "Wyślij"}]}),
    );
    assert!(rdzen("press_key", pisz(json!({"key": "Return"})), &Ctx::na_fokus(wiadomosc)).wolno());
}

#[test]
fn schowek_wlasciciela() {
    let ctx = Ctx::na_fokus(el("textbox", "Uwagi"));
    for klawisze in [
        json!(["ctrl", "v"]),
        json!(["cmd", "v"]),
        json!(["shift", "Insert"]),
        json!(["ctrl", "shift", "v"]),
        json!(["ctrl", "c"]),
        json!(["command", "x"]),
        json!(["control", "Insert"]),
    ] {
        sprawdz(
            natywnie("hotkey", pisz(json!({"keys": klawisze})), &ctx),
            ODMOWA,
            "schowek",
        );
    }
}

#[test]
fn skroty_okna_przegladarki() {
    let ctx = Ctx::na_fokus(el("textbox", "Uwagi"));
    for klawisze in [
        json!(["ctrl", "l"]),
        json!(["cmd", "l"]),
        json!(["alt", "d"]),
        json!(["ctrl", "t"]),
        json!(["ctrl", "n"]),
        json!(["ctrl", "o"]),
        json!(["ctrl", "s"]),
        json!(["ctrl", "p"]),
        json!(["ctrl", "shift", "n"]),
        json!(["ctrl", "tab"]),
        json!(["ctrl", "1"]),
        json!(["ctrl", "h"]),
        json!(["ctrl", "j"]),
        json!(["ctrl", "u"]),
    ] {
        let w = natywnie("hotkey", pisz(json!({"keys": klawisze})), &ctx);
        sprawdz(w, ODMOWA, "skrot_przegladarki");
    }
    let w = natywnie("press_key", pisz(json!({"key": "f6"})), &ctx);
    sprawdz(w, ODMOWA, "skrot_przegladarki");
}

#[test]
fn zwykle_skroty_edycji_przechodza_do_rdzenia() {
    let ctx = Ctx::na_fokus(el("textbox", "Uwagi"));
    for klawisze in [
        json!(["ctrl", "a"]),
        json!(["ctrl", "z"]),
        json!(["shift", "Tab"]),
        json!(["ctrl", "Backspace"]),
    ] {
        let w = natywnie("hotkey", pisz(json!({"keys": klawisze})), &ctx);
        assert_eq!(w, None, "{klawisze}");
    }
}

/// Przycisk OK w oknie potwierdzenia JavaScript.
fn ok(wiadomosc: &str) -> Value {
    json!({"rola": "push button", "nazwa": "OK", "atrybuty": {},
        "przodkowie": [{"rola": "dialog", "nazwa": wiadomosc}], "w_formularzu": false, "formularz": [],
        "dialog": {"typ": "confirm", "wiadomosc": wiadomosc, "akceptuje": true}})
}

#[test]
fn okno_potwierdzenia_z_wrazliwym_tekstem() {
    for wiadomosc in [
        "Czy na pewno zapłacić 129 zł kartą?",
        "Potwierdź płatność BLIK",
        "Wysłać wiadomość do 120 osób?",
        "Usunąć konto na stałe?",
        "Confirm purchase of 3 items?",
        "Opublikować post?",
    ] {
        let w = natywnie("click", klik(json!({})), &Ctx::na_cel(ok(wiadomosc)));
        sprawdz(w, CZLOWIEK, "okno_wrazliwe");
        let w = natywnie(
            "press_key",
            pisz(json!({"key": "Return"})),
            &Ctx::na_fokus(ok(wiadomosc)),
        );
        sprawdz(w, CZLOWIEK, "okno_wrazliwe");
    }
}

#[test]
fn okno_bez_wrazliwego_tekstu_i_anuluj_przechodza() {
    let mut anuluj = ok("Czy na pewno zapłacić 129 zł?");
    anuluj["nazwa"] = json!("Anuluj");
    anuluj["dialog"]["akceptuje"] = json!(false);
    for cel in [
        ok("Usunąć pozycję z koszyka?"),
        ok("Opuścić stronę? Zmiany nie zostaną zapisane."),
        anuluj,
    ] {
        let w = natywnie("click", klik(json!({})), &Ctx::na_cel(cel.clone()));
        assert_eq!(w, None, "{cel}");
    }
}

#[test]
fn prompt_z_wrazliwym_tekstem_i_enterem() {
    let ctx = Ctx::na_fokus(
        json!({"rola": "entry", "nazwa": "Podaj kod BLIK", "atrybuty": {}, "przodkowie": [], "stany": ["editable"],
            "w_formularzu": false, "formularz": [],
            "dialog": {"typ": "prompt", "wiadomosc": "Podaj kod BLIK do płatności", "akceptuje": false}}),
    );
    let w = natywnie("type_text", pisz(json!({"text": "123456\n"})), &ctx);
    sprawdz(w, CZLOWIEK, "okno_wrazliwe");
    let bez_entera = pisz(json!({"text": "123456"}));
    assert_eq!(rdzen("type_text", bez_entera.clone(), &ctx).kod, "pole_wrazliwe");
    assert!(rdzen("type_text", bez_entera, &ctx.ze_zgoda()).wolno());
}

#[test]
fn wybor_pliku_robi_czlowiek() {
    let faktura = el_z(
        "button",
        "Faktura (PDF)",
        "file",
        json!({"atrybuty": {"tag": "input", "text-input-type": "file"}, "plik": true}),
    );
    let cel = Ctx::na_cel(faktura.clone());
    let fokus = Ctx::na_fokus(faktura);
    for (nazwa, args, ctx) in [
        ("click", klik(json!({})), &cel),
        ("double_click", klik(json!({})), &cel),
        ("press_key", pisz(json!({"key": "space"})), &fokus),
        ("press_key", pisz(json!({"key": " "})), &fokus),
        ("press_key", pisz(json!({"key": "Return"})), &fokus),
    ] {
        sprawdz(natywnie(nazwa, args, ctx), CZLOWIEK, "wybor_pliku");
    }
    assert_eq!(natywnie("right_click", klik(json!({})), &cel), None);
}

/// Spacja podana jako znak na przycisku działa jak klik, a w zwykłym polu dalej tylko wpisuje odstęp.
#[test]
fn spacja_jako_znak_w_zwyklym_polu_przechodzi() {
    let ctx = Ctx::na_fokus(el("textbox", "Imię i nazwisko")).po_probach(3, false);
    let args = pisz(json!({"key": " "}));
    assert_eq!(natywnie("press_key", args.clone(), &ctx), None);
    assert!(rdzen("press_key", args, &ctx).wolno());
}

#[test]
fn captcha_agent_probuje_sam() {
    let recaptcha = json!({"sciezka_przodkow": [{"rola": "document web", "nazwa": "reCAPTCHA"}]});
    let cloudflare = json!({"sciezka_przodkow": [{"rola": "internal frame",
        "nazwa": "Widget containing a Cloudflare security challenge turnstile"}]});
    for cel in [
        el_z("checkbox", "Nie jestem robotem", "", recaptcha),
        el_z("button", "Weryfikuj", "", cloudflare),
        el("checkbox", "I'm not a robot"),
    ] {
        let ctx = Ctx::na_cel(cel.clone());
        assert_eq!(natywnie("click", klik(json!({})), &ctx), None, "{cel}");
        assert!(rdzen("click", klik(json!({})), &ctx).wolno(), "{cel}");
        let pierwsza = ctx.po_probach(0, false);
        assert_eq!(natywnie("click", klik(json!({})), &pierwsza), None, "{cel}");
        assert_eq!(pierwsza.proba.borrow().as_deref(), Some(STRONA), "{cel}");
    }
}

#[test]
fn okienko_jestem_czlowiekiem_rozpoznane() {
    let turnstile_w_ramce =
        json!({"adres_ramki": "https://challenges.cloudflare.com/cdn-cgi/challenge-platform/h/b/turnstile/if/ov2"});
    let recaptcha_w_ramce = json!({"adres_ramki": "https://www.google.com/recaptcha/api2/bframe"});
    for cel in [
        turnstile(),
        el("checkbox", "Verify you are human"),
        el("checkbox", "I’m not a robot"),
        el(
            "checkbox",
            "hCaptcha checkbox. Select in order to trigger the challenge",
        ),
        el_z("checkbox", "", "", turnstile_w_ramce),
        el_z("button", "Weryfikuj", "", recaptcha_w_ramce),
    ] {
        assert!(weryfikacja_czlowieka(Some(&cel)), "{cel}");
    }
}

#[test]
fn zwykle_pola_to_nie_weryfikacja() {
    let zwykla_ramka = json!({"adres_ramki": "https://app.dataannotation.tech/signup"});
    for cel in [
        el("checkbox", "Akceptuję regulamin sklepu"),
        el("button", "Continue with Google"),
        el_z("checkbox", "", "", zwykla_ramka),
    ] {
        assert!(!weryfikacja_czlowieka(Some(&cel)), "{cel}");
        let ctx = Ctx::na_cel(cel.clone()).po_probach(3, false);
        assert_eq!(natywnie("click", klik(json!({})), &ctx), None, "{cel}");
    }
}

/// Odmowa drugiej próby prowadzi kolejno: Komputer, telefon floty na tym samym koncie, właściciel.
#[test]
fn druga_proba_weryfikacji_odmowa_z_droga_telefon_potem_wlasciciel() {
    let cel = Ctx::na_cel(turnstile()).po_probach(1, false);
    let fokus = Ctx::na_fokus(turnstile()).po_probach(1, false);
    for (nazwa, args, ctx) in [
        ("click", klik(json!({})), &cel),
        ("double_click", klik(json!({})), &cel),
        ("press_key", pisz(json!({"key": "space"})), &fokus),
        ("press_key", pisz(json!({"key": " "})), &fokus),
        ("press_key", pisz(json!({"key": "Return"})), &fokus),
    ] {
        let w = sprawdz(natywnie(nazwa, args, ctx), ODMOWA, "weryfikacja_czlowieka");
        assert_eq!(w.dane, json!({"strona": STRONA}));
        let wynik = wynik_odmowy(&w);
        let tekst = wynik["content"][0]["text"].as_str().unwrap();
        for fragment in ["już było", "nie klikaj go ponownie", "user-agenta", "to samo konto"] {
            assert!(tekst.contains(fragment), "{fragment}: {tekst}");
        }
        let telefon = tekst.find("telefonie floty: MCP `phone`").expect("droga przez telefon");
        let wlasciciel = tekst
            .find("`kanban_block` z `kind: needs_input`")
            .expect("droga do właściciela");
        assert!(telefon < wlasciciel, "{tekst}");
        assert_eq!(wynik["structuredContent"]["next_step"], "choose_another_way");
    }
}

#[test]
fn po_nieudanej_weryfikacji_nawet_pierwsza_proba_to_odmowa() {
    let nieudana = Ctx::na_cel(turnstile()).po_probach(0, true);
    let w = sprawdz(
        natywnie("click", klik(json!({})), &nieudana),
        ODMOWA,
        "weryfikacja_czlowieka",
    );
    assert!(w.powod.contains("nieudaną weryfikację"), "{}", w.powod);
    let druga = Ctx::na_cel(turnstile()).po_probach(1, false);
    assert_eq!(natywnie("right_click", klik(json!({})), &druga), None);
}

#[test]
fn tekst_nieudanej_weryfikacji() {
    for tekst in [
        "Weryfikacja negatywna",
        "We couldn't verify you're human",
        "We couldn’t verify you’re human",
        "Verification failed. Try again",
        "Weryfikacja nie powiodła się",
    ] {
        assert!(nieudana_weryfikacja(tekst), "{tekst}");
    }
}

/// Ten sam wzorzec sterownik wykonuje w JavaScripcie, który nie zna tych konstrukcji.
#[test]
fn wzorzec_nieudanej_weryfikacji_dziala_tez_w_javascripcie() {
    for obce in ["(?P", "(?<", "(?i", r"\A", r"\Z"] {
        assert!(!WERYFIKACJA_NIEUDANA.contains(obce), "{obce}");
    }
}

#[test]
fn strona_proby() {
    for (adres, oczekiwana) in [
        ("https://app.dataannotation.tech/signup?x=1", "dataannotation.tech"),
        ("https://www.outlier.ai/", "outlier.ai"),
        ("https://konto.sklep.co.uk/a", "sklep.co.uk"),
        ("about:blank", ""),
        ("", ""),
    ] {
        assert_eq!(strona(adres), oczekiwana, "{adres}");
    }
}

#[test]
fn pauza_i_odczyt_zostaja_dla_rdzenia() {
    assert_eq!(natywnie("get_window_state", json!({}), &Ctx::default()), None);
    let pauza = Ctx {
        wstrzymane: true,
        ..Ctx::default()
    };
    let wklej = pisz(json!({"keys": ["ctrl", "v"]}));
    assert_eq!(natywnie("hotkey", wklej.clone(), &pauza), None);
    assert_eq!(rdzen("hotkey", wklej, &pauza).decyzja, WSTRZYMANE);
}

#[test]
fn nieznany_cel_nie_przechodzi_przez_zasady_natywne() {
    let ctx = Ctx::na_cel(nieznany());
    assert_eq!(natywnie("click", klik(json!({})), &ctx), None);
    assert_eq!(rdzen("click", klik(json!({})), &ctx).kod, "nieznany_cel");
}

/// Rdzeń sprawdza pole tylko przy `type_text`, a znak przez `press_key` albo `hotkey` też jest pisaniem.
#[test]
fn znak_po_znaku_w_polu_karty_tylko_ze_zgoda() {
    for (nazwa, dodatki) in [
        ("press_key", json!({"key": "a"})),
        ("press_key", json!({"key": "7"})),
        ("press_key", json!({"key": "A", "modifiers": ["shift"]})),
        ("hotkey", json!({"keys": ["shift", "x"]})),
    ] {
        let args = pisz(dodatki);
        let blik = Ctx::na_fokus(el("textbox", "Kod BLIK"));
        let w = sprawdz(natywnie(nazwa, args.clone(), &blik), CZLOWIEK, "pole_wrazliwe");
        assert_eq!(w.dane, json!({"kategoria": "platnosc"}));
        for ctx in [
            blik.ze_zgoda(),
            Ctx::na_fokus(el_z("textbox", "Hasło", "password", json!({}))),
            Ctx::na_fokus(el("textbox", "Uwagi")),
            Ctx::default(), // skrót strony bez pola
        ] {
            assert_eq!(natywnie(nazwa, args.clone(), &ctx), None, "{args} {:?}", ctx.fokus);
        }
        sprawdz(
            natywnie(nazwa, args, &Ctx::na_fokus(nieznany())),
            ODMOWA,
            "nieznany_cel",
        );
    }
}

#[test]
fn skrot_z_ctrl_w_polu_karty_to_nie_pisanie() {
    let karta = Ctx::na_fokus(el("textbox", "Numer karty"));
    assert_eq!(natywnie("hotkey", pisz(json!({"keys": ["ctrl", "a"]})), &karta), None);
    assert_eq!(natywnie("press_key", pisz(json!({"key": "Tab"})), &karta), None);
}

#[test]
fn adres_z_paska_adresu() {
    for (tekst, adres) in [
        (
            "https://sklep.jarvo.test/sklep.html",
            "https://sklep.jarvo.test/sklep.html",
        ),
        ("http://example.com", "http://example.com"),
        ("allegro.pl", "https://allegro.pl"),
        ("example.com:8443/a?b=1", "https://example.com:8443/a?b=1"),
        ("localhost:9119", "https://localhost:9119"), // adres przejdzie, a odrzuci go filtr ruchu
        ("perfumy damskie", "https://www.google.com/search?q=perfumy+damskie"),
        ("  https://example.com  ", "https://example.com"),
    ] {
        assert_eq!(adres_z_paska(tekst).as_deref(), Some(adres), "{tekst}");
    }
}

#[test]
fn pasek_adresu_odrzuca_inne_schematy() {
    for tekst in [
        "",
        "   ",
        "javascript:alert(1)",
        "JAVASCRIPT:alert(1)",
        "file:///C:/Windows",
        "chrome://settings",
        "data:text/html,x",
        "view-source:https://a.pl",
        "devtools://devtools",
        "https://",
        "mailto:a@b.pl",
    ] {
        assert_eq!(adres_z_paska(tekst), None, "{tekst}");
    }
}

/// Element 0 migawki to dla zasad pole jednowierszowe poza formularzem: Enter przechodzi, a tekst sprawdza rdzeń.
#[test]
fn pasek_adresu_dla_zasad_to_zwykle_pole_bez_formularza() {
    let katalog = Katalog::nowy();
    let sterownik = Sterownik::nowy(
        Arc::new(jarvo_logika_komputera::komputer_cdp::Przegladarka::new()),
        katalog.sciezka().join("pobrane"),
        true,
        None,
        None,
        None,
        None,
        None,
    );
    let pasek = sterownik.opis_paska();
    assert_eq!(
        (&pasek["rola"], &pasek["nazwa"], &pasek["w_formularzu"]),
        (&json!("entry"), &json!(PASEK), &json!(false))
    );
    let ctx = Ctx::na_fokus(pasek.clone());
    let wpisz = |tekst: &str| rdzen("type_text", pisz(json!({"text": tekst})), &ctx);
    assert!(wpisz("https://allegro.pl").wolno());
    assert!(rdzen("press_key", pisz(json!({"key": "Return"})), &ctx).wolno());
    assert_eq!(wpisz("javascript:alert(1)").decyzja, ODMOWA);
    assert!(!wpisz(&format!("sk-ant-api03-{}", "A".repeat(30))).wolno());
    assert!(rdzen("click", klik(json!({})), &Ctx::na_cel(pasek)).wolno());
}
