//! Komputer Jarva od bramki agenta do sterownika: twarde zasady, pauzy, okna zadań i dziennik na prawdziwych kanałach
//! usługi, z atrapą przeglądarki.

use super::*;
use crate::bramka::{GRUPA_ENV, KARTA_ENV};
use scena::*;
use std::time::Duration;

mod hermes;
mod platnosci;
mod scena;

/// Z `CZASOWNIK` w otoczeniu ten test jest programem `jarvo-komputer`, z którym rozmawiają pozostałe.
#[test]
fn manifest_natywny_wskazuje_natywna_bramke() {
    if let Ok(czasownik) = std::env::var(CZASOWNIK) {
        // program testów mógł zacząć wiersz („test … ... ”), a odpowiedzi mają własne
        println!();
        std::process::exit(match czasownik.as_str() {
            "wtyczka" => crate::wtyczka::main(),
            _ => crate::bramka::main(&[czasownik]),
        });
    }
    let m = Program::nowy(&mut program("manifest")).nastepna();
    assert_eq!((&m["backend"], &m["binary_version"]), (&json!("cdp"), &json!("0.21.0")));
    let wywolanie = &m["mcp_invocation"];
    assert_eq!(
        std::fs::canonicalize(wywolanie["command"].as_str().unwrap()).unwrap(),
        std::fs::canonicalize(std::env::current_exe().unwrap()).unwrap()
    );
    assert_eq!(wywolanie["args"], json!(["mcp"]));
}

fn pole(rola: &str, nazwa: &str) -> Value {
    json!({"rola": rola, "nazwa": nazwa, "atrybuty": {}, "przodkowie": [], "w_formularzu": false, "formularz": []})
}

#[test]
fn rozmowa_mcp_przez_brame_z_twardymi_zasadami() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    let mut k = usluga.klient(&[]);
    let init = k.rpc(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "test", "version": "1"}}),
    );
    let instrukcje = init["result"]["instructions"].as_str().unwrap();
    assert!(instrukcje.contains("Komputer Jarva"), "{instrukcje}");
    let lista = k.rpc("tools/list", Value::Null);
    let narzedzia: Vec<&str> = lista["result"]["tools"]
        .as_array()
        .unwrap()
        .iter()
        .map(|t| t["name"].as_str().unwrap())
        .collect();
    for jest in ["click", "type_text", "get_window_state"] {
        assert!(narzedzia.contains(&jest), "{narzedzia:?}");
    }
    for brak in ["page", "clipboard_read", "mouse_button_down"] {
        assert!(!narzedzia.contains(&brak), "{narzedzia:?}");
    }
    odmowa(&k.narzedzie("page", json!({})), "zablokowane");

    let stan = k.narzedzie("get_window_state", json!({"pid": PID, "window_id": 3}));
    let calosc = stan.to_string();
    assert!(!calosc.contains(KLUCZ), "{calosc}");
    assert!(calosc.contains("[ukryte przez Komputer Jarva]"), "{calosc}");
    assert!(!calosc.contains("\"tajne\""), "{calosc}");
    let klik = |napis: &str| json!({"pid": PID, "window_id": 3, "element_token": token(&stan, napis)});
    let przed = st.ile_wywolan();
    odmowa(&k.narzedzie("click", klik("Zapłać 129 zł")), "wymaga_czlowieka");
    assert_eq!(st.ile_wywolan(), przed, "odmowa dotarła do sterownika");
    udane(&k.narzedzie("click", klik("Dodaj do koszyka")));
    {
        // świeża migawka przed działaniem na element
        let s = st.stan();
        let [.., migawka, dzialanie] = s.wywolania.as_slice() else {
            panic!("{:?}", s.wywolania);
        };
        assert_eq!(
            (migawka.0.as_str(), dzialanie.0.as_str()),
            ("get_window_state", "click")
        );
        let swiezy = dzialanie.1["element_token"].as_str().unwrap();
        assert!(swiezy.starts_with(&format!("s{}:", s.migawki.len())), "{swiezy}");
    }

    let pisz = |klucz: &str, wartosc: Value| {
        let mut args = json!({"pid": PID, "window_id": 3, "delivery_mode": "foreground"});
        args[klucz] = wartosc;
        args
    };
    let w = k.narzedzie("type_text", pisz("text", json!("abc")));
    assert_eq!(w["structuredContent"]["rule"], "brak_fokusu", "{w}");
    st.stan().fokus = json!({"rola": "entry", "nazwa": "Numer karty", "atrybuty": {}, "przodkowie": []});
    odmowa(
        &k.narzedzie("type_text", pisz("text", json!("abc"))),
        "wymaga_czlowieka",
    );
    st.stan().fokus = pole("password text", "Hasło");
    udane(&k.narzedzie("type_text", pisz("text", json!("Lato2026!")))); // hasło wpisuje agent
    st.stan().fokus = pole("entry", "Uwagi");
    for (litera, zasada) in [("v", "schowek"), ("l", "skrot_przegladarki")] {
        let w = k.narzedzie("hotkey", pisz("keys", json!(["ctrl", litera])));
        assert_eq!(w["structuredContent"]["rule"], zasada, "{w}");
    }
    udane(&k.narzedzie("type_text", pisz("text", json!("Proszę o fakturę"))));

    // baner nad „Dodaj do koszyka” przesunął go o jeden numer: klik idzie w ten sam przycisk pod nowym numerem
    st.stan().zmiana = true;
    udane(&k.narzedzie("click", klik("Dodaj do koszyka")));
    let (_, args) = st.stan().wywolania.last().unwrap().clone();
    assert!(args["element_token"].as_str().unwrap().ends_with(":4"), "{args}");
    drop(k);

    let dziennik = json!(usluga.dziennik()).to_string();
    for tajne in ["Proszę o fakturę", "Lato2026!"] {
        assert!(!dziennik.contains(tajne), "{dziennik}");
    }
    assert!(dziennik.contains("czlowiek"), "{dziennik}");
}

#[test]
fn ster_pauza_i_wznowienie_tylko_z_tokenem() {
    let usluga = Usluga::nowa();
    assert_eq!(usluga.ster(json!({"polecenie": "stan"}))["ok"], true);
    let odp = usluga.ster(json!({"polecenie": "pauza", "powod": "Zaloguj się do panelu sklepu"}));
    assert_eq!(
        (&odp["wstrzymane"], &odp["pauza"]["kto"]),
        (&json!(true), &json!("flota"))
    );
    for bez_prawa in [
        json!({"polecenie": "wznow"}),
        json!({"polecenie": "wznow", "token": "zly"}),
    ] {
        let odp = usluga.ster(bez_prawa);
        assert_eq!((&odp["ok"], &odp["wstrzymane"]), (&json!(false), &json!(true)), "{odp}");
    }
    let odp = usluga.ster(json!({"polecenie": "pauza", "token": TOKEN, "powod": "przerwa"}));
    assert_eq!(odp["pauza"]["kto"], "wlasciciel");
    // prośba floty nie nadpisuje pauzy właściciela
    let odp = usluga.ster(json!({"polecenie": "pauza", "powod": "prośba floty"}));
    assert_eq!(odp["pauza"]["kto"], "wlasciciel");
    let odp = usluga.ster(json!({"polecenie": "wznow", "token": TOKEN}));
    assert_eq!(odp["wstrzymane"], false);
    for co in ["stop", "okno", "wyczysc"] {
        assert_eq!(usluga.ster(json!({"polecenie": co}))["ok"], false, "{co}");
    }
    assert_eq!(usluga.ster(json!({"polecenie": "stop", "token": TOKEN}))["co"], "stop");
    let mut polecenia = zamek(&usluga.polecenia).clone();
    polecenia.retain(|co| co != "stan");
    assert_eq!(polecenia, ["stop"]);
    let wpisy = usluga.ster(json!({"polecenie": "dziennik", "n": 50}))["wpisy"].take();
    let bez_tokenu = |w: &Value| w["zasada"] == "wznow_bez_tokenu";
    assert!(wpisy.as_array().unwrap().iter().any(bez_tokenu), "{wpisy}");
    assert!(!wpisy.to_string().contains("panelu sklepu"), "{wpisy}");
}

/// Wiadomości wysłane jedna za drugą bez czekania: zasady oceniają pisanie dopiero po kliknięciu, które jeszcze było
/// w kolejce sterownika (fokus po kliknięciu, a nie przed nim).
#[test]
fn dzialanie_oceniane_po_poprzednim() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    st.stan().wolny_klik = Duration::from_millis(600);
    st.stan().fokus = pole("entry", "Uwagi");
    let mut k = usluga.klient(&[]);
    k.rpc(
        "initialize",
        json!({"protocolVersion": "2025-06-18", "capabilities": {}, "clientInfo": {"name": "t", "version": "1"}}),
    );
    let stan = k.narzedzie("get_window_state", json!({"pid": PID, "window_id": 3}));
    let przed = st.stan().czasy_fokusu.len();
    let klik = json!({"pid": PID, "window_id": 3, "element_token": token(&stan, "E-mail")});
    let wpis = json!({"pid": PID, "window_id": 3, "delivery_mode": "foreground", "text": "abc"});
    for (id, nazwa, args) in [(101, "click", klik), (102, "type_text", wpis)] {
        k.program
            .wyslij(&json!({"jsonrpc": "2.0", "id": id, "method": "tools/call",
            "params": {"name": nazwa, "arguments": args}}));
    }
    let mut odp = HashMap::new();
    while odp.len() < 2 {
        let mut m = k.program.nastepna();
        odp.insert(m["id"].as_u64().unwrap(), m["result"].take());
    }
    udane(&odp[&101]);
    udane(&odp[&102]);
    let s = st.stan();
    assert!(s.czasy_fokusu.len() > przed && s.koniec_kliku > 0.0);
    assert!(*s.czasy_fokusu.last().unwrap() >= s.koniec_kliku);
}

#[test]
fn pauza_trwa_po_restarcie_wejscia() {
    let usluga = Usluga::nowa();
    usluga.ster(json!({"polecenie": "pauza", "token": TOKEN, "powod": "test"}));
    let nowe = Wejscie::nowe(
        usluga.dane().join("jarvo/komputer"),
        "inny".to_owned(),
        Arc::new(|_, _| json!({})),
        None,
    );
    assert!(nowe.wstrzymane());
    assert_eq!(nowe.ekran.pauza_snapshot().unwrap()["kto"], "wlasciciel");
}

#[test]
fn powod_pauzy_bez_sekretow_i_w_jednej_linii() {
    let usluga = Usluga::nowa();
    usluga.ster(json!({"polecenie": "pauza", "powod": format!("wklej klucz {KLUCZ} tutaj\nnowa linia")}));
    let pauza = usluga.ster(json!({"polecenie": "stan"}))["pauza"].take();
    assert!(!pauza.to_string().contains(KLUCZ), "{pauza}");
    let powod = pauza["powod"].as_str().unwrap();
    assert!(powod.contains("tutaj nowa linia"), "{powod}");
    assert!(!powod.contains('\n'), "{powod}");
}

/// Dwie sesje naraz nie czekają na siebie: każda ma własne okno przeglądarki, patrzy i działa tylko na nim, klawisz bez
/// `window_id` idzie do jej okna, a okno drugiej sesji to odmowa, która nie dochodzi do przeglądarki. Koniec sesji
/// zwalnia jej okno.
#[test]
fn sesje_rownolegle_kazda_we_wlasnym_oknie() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    let (mut k1, mut k2) = (usluga.klient(&[]), usluga.klient(&[]));
    udane(&k1.klik());
    let (o1, o2) = (k1.okno(), k2.okno());
    assert_ne!(o1, o2);
    udane(&k2.klik());
    let przed = st.ile_wywolan();
    for (nazwa, args) in [
        ("get_window_state", json!({"pid": PID, "window_id": o1})),
        ("hotkey", json!({"pid": PID, "window_id": o1, "keys": ["ctrl", "z"]})),
        (
            "navigate",
            json!({"pid": PID, "window_id": o1, "url": "https://www.olx.pl/"}),
        ),
        ("click", json!({"pid": PID, "window_id": o1, "x": 10, "y": 10})),
    ] {
        cudze(&k2.narzedzie(nazwa, args));
    }
    assert_eq!(st.ile_wywolan(), przed);
    udane(&k2.narzedzie("hotkey", json!({"pid": PID, "keys": ["ctrl", "z"]})));
    let ostatnie = st.stan().wywolania.last().unwrap().clone();
    assert_eq!(
        ostatnie,
        (
            "hotkey".to_owned(),
            json!({"pid": PID, "keys": ["ctrl", "z"], "window_id": o2})
        )
    );
    drop(k1);
    usluga.czekaj_na_sesje(1);
    czekaj_az("zwolnienie okna", || !st.stan().zwolnione.is_empty());
    {
        let s = st.stan();
        assert_eq!((s.zwolnione.len(), &s.okna[&o1]), (1, &None));
    }
    assert_eq!(k2.okno(), o2);
    drop(k2);
    usluga.czekaj_na_sesje(0);
}

/// computer_use i narzędzie `komputer` jednego zadania (ta sama grupa w otoczeniu bramek) pracują w jednym oknie; sesja
/// innego procesu ma własne. Zły klucz grupy jest pomijany (sesja sama dla siebie).
#[test]
fn grupa_ekranu_jednego_procesu_jedno_okno() {
    let usluga = Usluga::nowa();
    let (a, b) = ("a".repeat(32), "b".repeat(32));
    let mut klienci = [a.as_str(), a.as_str(), b.as_str(), "za krótki"].map(|g| usluga.klient(&[(GRUPA_ENV, g)]));
    udane(&klienci[0].klik());
    udane(&klienci[1].klik());
    let okna = klienci.each_mut().map(Klient::okno);
    assert_eq!(okna[0], okna[1]);
    assert_eq!(HashSet::from(okna).len(), 3, "{okna:?}");
    cudze(&klienci[2].narzedzie("get_window_state", json!({"pid": PID, "window_id": okna[0]})));
}

/// 16.11 22:23–22:35: karty t_87d11e3a i t_8a2f5f5e w osobnych pracownikach miały ten sam klucz grupy ekranu
/// (odziedziczony po bramie Hermesa) i działały na jednej karcie przeglądarki: paczka kroków jednej poszła w rejestrację
/// otwartą przez drugą. Klucz ma kartę, więc każde zadanie ma własne okno, a okno karty zwalnia koniec jej ostatniej
/// sesji.
#[test]
fn dwie_karty_z_kluczem_bramy_w_osobnych_oknach() {
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    let brama = format!("p1-{}", "b".repeat(32));
    let klient = |karta: &str| usluga.klient(&[(GRUPA_ENV, &brama), (KARTA_ENV, karta)]);
    let (mut a, mut a2, mut b) = (klient("t_87d11e3a"), klient("t_87d11e3a"), klient("t_8a2f5f5e"));
    udane(&a.narzedzie("navigate", json!({"url": "https://accounts.google.com/signup"})));
    let okno_a = st.ostatnie_okno();
    assert_eq!(a2.okno(), okno_a, "computer_use tej samej karty");
    udane(&b.narzedzie("navigate", json!({"url": "https://gotranscript.com/register"})));
    let okno_b = st.ostatnie_okno();
    assert_ne!(okno_b, okno_a);
    udane(&b.narzedzie("run_steps", json!({"steps": [{"click": {"text": "Dalej"}}]})));
    assert_eq!(st.ostatnie_okno(), okno_b);
    let przed = st.ile_wywolan();
    for (nazwa, args) in [
        ("get_window_state", json!({"window_id": okno_a})),
        (
            "run_steps",
            json!({"steps": [{"click": {"text": "Dalej"}}], "window_id": okno_a}),
        ),
        ("wait_for", json!({"text": "Utwórz konto", "window_id": okno_a})),
    ] {
        cudze(&b.narzedzie(nazwa, args));
    }
    assert_eq!(st.ile_wywolan(), przed);
    drop(a); // computer_use karty A dalej otwarte
    usluga.czekaj_na_sesje(2);
    assert_eq!(a2.okno(), okno_a);
    assert!(st.stan().zwolnione.is_empty());
    drop(a2);
    usluga.czekaj_na_sesje(1);
    czekaj_az("zwolnienie okna", || !st.stan().zwolnione.is_empty());
    let klucz_a = KluczEkranu::Grupa {
        grupa: brama.clone(),
        karta: Some("t_87d11e3a".to_owned()),
        rozmowa: None,
    };
    assert_eq!(st.stan().zwolnione, [klucz_a.to_wl()]);
    drop(b);
    assert_eq!((usluga.odmowy("zajete"), usluga.odmowy("cudze_okno")), (0, 3));
}

/// Skill oddaj-ekran: karta prosi właściciela o krok (pauza od floty) i czeka. Przy pauzie żadne zadanie nie działa, ale
/// każde patrzy na swoje okno; po wznowieniu obie karty działają dalej, każda w swoim oknie.
#[test]
fn pauza_wstrzymuje_kazde_zadanie_a_patrzec_wolno() {
    let usluga = Usluga::nowa();
    let klient = |grupa: &str, karta: &str| usluga.klient(&[(GRUPA_ENV, &grupa.repeat(32)), (KARTA_ENV, karta)]);
    let (mut a, mut b) = (klient("a", "t_a"), klient("b", "t_b"));
    udane(&a.narzedzie("navigate", json!({"url": "https://sklep.example/logowanie"})));
    let odp = usluga.ster(json!({"polecenie": "pauza", "powod": "Zaloguj się do sklepu i daj znać"}));
    assert_eq!(odp["wstrzymane"], true);
    udane(&b.patrz());
    udane(&a.patrz());
    let olx = json!({"url": "https://www.olx.pl/"});
    odmowa(&b.narzedzie("navigate", olx.clone()), "wstrzymane");
    let odp = usluga.ster(json!({"polecenie": "wznow", "token": TOKEN}));
    assert_eq!(odp["wstrzymane"], false);
    udane(&b.narzedzie("navigate", olx));
    udane(&a.klik());
    assert_ne!(a.okno(), b.okno());
}

#[test]
fn paczka_przy_pauzie_nie_idzie_do_sterownika() {
    let usluga = Usluga::nowa();
    usluga.ster(json!({"polecenie": "pauza", "powod": "Zaloguj się do sklepu"}));
    let paczka = json!({"steps": [{"click": {"text": "Dodaj do koszyka"}}]});
    odmowa(&usluga.klient(&[]).narzedzie("run_steps", paczka), "wstrzymane");
    assert_eq!(usluga.sterownik.ile_wywolan(), 0);
}

#[test]
fn ster_odpowiada_na_wiele_klientow_naraz() {
    let usluga = Usluga::nowa();
    std::thread::scope(|s| {
        let watki: Vec<_> = (0..8)
            .map(|_| s.spawn(|| usluga.ster(json!({"polecenie": "stan"}))))
            .collect();
        for w in watki {
            let odp = w.join().unwrap();
            assert_eq!(odp["ok"], true, "{odp}");
        }
    });
}

/// Klik w przycisk z hasłem z sejfu w etykiecie nie zapisuje hasła w dzienniku (także przy długiej etykiecie, którą opis
/// przycina), a twarde zasady nadal oceniają surowe dane elementu.
#[test]
fn dziennik_maskuje_haslo_z_sejfu_a_zasady_widza_surowe_dane() {
    const HASLO: &str = "Ab1!Cd2@Ef3#Gh4$Ij5%";
    let usluga = Usluga::nowa();
    let st = &usluga.sterownik;
    st.wpisane_haslo(HASLO);
    st.stan().opisy = [
        (3, format!("{}{HASLO}", "P".repeat(48))),
        (4, format!("Zapłać za konto {HASLO}")),
    ]
    .into_iter()
    .map(|(nr, nazwa)| {
        let mut opis = pole("push button", &nazwa);
        opis["stany"] = json!([]);
        (nr, opis)
    })
    .collect();
    let mut k = usluga.klient(&[]);
    let migawka = k.narzedzie("get_window_state", json!({"window_id": 3}));
    let sid = migawka["structuredContent"]["snapshot_id"].as_str().unwrap();
    udane(&k.narzedzie("click", json!({"element_token": format!("{sid}:3"), "window_id": 3})));
    let w = k.narzedzie("click", json!({"element_token": format!("{sid}:4"), "window_id": 3}));
    assert_eq!(w["isError"], true, "{w}");
    assert_eq!(w["structuredContent"]["rule"], "przycisk_wrazliwy", "{w}");
    assert!(!w.to_string().contains(HASLO), "{w}");
    drop(k);

    let dziennik = std::fs::read_to_string(usluga.dane().join("jarvo/komputer/dziennik.jsonl")).unwrap();
    assert!(!dziennik.contains(&HASLO[..8]), "{dziennik}");
    for jest in ["\"przycisk_wrazliwy\"", "\"tak\""] {
        assert!(dziennik.contains(jest), "{dziennik}");
    }
}
