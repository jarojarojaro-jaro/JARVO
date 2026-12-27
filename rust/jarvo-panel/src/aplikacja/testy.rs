//! Pierwsze spotkanie i opowieść właściciela: trasy na `Router::oneshot` w katalogu tymczasowym. Osoby są zmyślone.

use std::collections::HashSet;

use super::*;
use axum::body::to_bytes;
use jarvo_skarbiec::skarbiec::zawiera_sekret;
use serde_json::json;
use tempfile::TempDir;
use tower::ServiceExt;

const DZIS: &str = "2026-12-23";

struct Proba {
    dom: TempDir,
    router: axum::Router,
}

impl Proba {
    fn nowa() -> Self {
        let dom = tempfile::tempdir().expect("katalog próby");
        let home = dom.path().to_path_buf();
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let router = router(crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne));
        Self { dom, router }
    }

    fn plik(&self, nazwa: &str) -> PathBuf {
        self.dom.path().join("jarvo/knowledge/user").join(nazwa)
    }

    fn tekst(&self, nazwa: &str) -> String {
        fs::read_to_string(self.plik(nazwa)).unwrap_or_default()
    }

    async fn popros(&self, metoda: &str, sciezka: &str, cialo: Option<Value>) -> (u16, Value) {
        let mut b = Request::builder().method(metoda).uri(sciezka);
        if cialo.is_some() {
            b = b.header("content-type", "application/json");
        }
        let cialo = cialo.map_or_else(Body::empty, |c| Body::from(c.to_string()));
        let odp = self.router.clone().oneshot(b.body(cialo).unwrap()).await.unwrap();
        let status = odp.status().as_u16();
        let dane = to_bytes(odp.into_body(), 1 << 20).await.unwrap();
        (status, serde_json::from_slice(&dane).unwrap_or(Value::Null))
    }

    async fn zapisz(&self, cialo: Value) -> (u16, Value) {
        self.popros("POST", "/app/poznanie", Some(cialo)).await
    }

    async fn odczyt(&self) -> Value {
        let (status, dane) = self.popros("GET", "/app/poznanie", None).await;
        assert_eq!(status, 200);
        dane
    }
}

#[test]
fn szablon_jest_ten_sam_co_w_skillu() {
    let szablon =
        include_str!("../../../../profiles/jarvo/skills/fleet/onboarding-interview/references/USER.template.md");
    assert_eq!(SZABLON_USER, przenosne::nowe_linie(szablon));
}

#[tokio::test]
async fn opowiesc_wraca_slowo_w_slowo_i_nie_dubluje_sie_przy_poprawce() {
    let p = Proba::nowa();
    let puste = p.odczyt().await;
    assert_eq!(
        puste,
        json!({"imie": "", "firma": "", "jezyk": "pl", "zajecie": "", "linki": [], "cele": [], "historia": ""})
    );
    let historia = "Mam pizzerię „Kometa” na Kazimierzu.\n\n## Słowo w słowo\n\n- piec z Neapolu\n- *dowóz* do 5 km, tel. +48 600 700 800";
    let dane = json!({"imie": "Ania", "firma": "Kometa", "zajecie": "pizzeria", "jezyk": "pl",
        "linki": [{"rodzaj": "strona", "wartosc": "kometapizza.pl"}, {"rodzaj": "instagram", "wartosc": "@kometa"}],
        "cele": ["Więcej klientów", "Mniej papierów"], "historia": format!("  {}\r\n", historia.replace('\n', "\r\n"))});
    assert_eq!(p.zapisz(dane.clone()).await.0, 200);
    let mut oczekiwane = dane.clone();
    oczekiwane["historia"] = json!(historia);
    assert_eq!(p.odczyt().await, oczekiwane);
    let notatka = p.tekst("opowieść właściciela.md");
    assert!(notatka.starts_with("---\ntyp: zrodlo\nutworzono: "));
    assert!(notatka.ends_with(&format!("{historia}\n")));
    assert_eq!(p.tekst("USER.md").matches(opowiesc::ODESLANIE).count(), 1);
    assert!(!p.tekst("USER.md").contains("Kazimierzu"));

    // druga wersja zastępuje pierwszą, cel i konto usunięte na ekranie znikają też z pliku
    let mut nowe = json!({"imie": "Ania", "firma": "Kometa", "zajecie": "pizzeria", "jezyk": "pl",
        "linki": [{"rodzaj": "strona", "wartosc": "kometa.pl"}], "cele": ["Mniej papierów"], "historia": "Sprzedałam piec."});
    assert_eq!(p.zapisz(nowe.clone()).await.0, 200);
    assert_eq!(p.odczyt().await, nowe);
    assert!(!p.tekst("opowieść właściciela.md").contains("Neapolu"));
    let user = p.tekst("USER.md");
    assert_eq!(user.matches(opowiesc::ODESLANIE).count(), 1);
    assert!(user.contains("Kometa → kometa.pl") && !user.contains("kometapizza.pl"));

    // nie ma już firmy ani celów: puste pola czyszczą zapisane, brak pól niczego nie zmienia
    nowe["firma"] = json!("");
    nowe["linki"] = json!([]);
    nowe["cele"] = json!([]);
    assert_eq!(p.zapisz(nowe.clone()).await.0, 200);
    assert_eq!(p.odczyt().await, nowe);
    assert!(
        p.tekst("USER.md")
            .contains("- Firma / marki (nazwa → strona → brand kit):\n")
    );
    assert_eq!(p.zapisz(json!({"imie": "Ania"})).await.0, 200);
    assert_eq!(p.odczyt().await, nowe);
}

#[tokio::test]
async fn stary_klient_bez_pola_nie_rusza_opowiesci_a_pusta_ja_usuwa() {
    let p = Proba::nowa();
    assert_eq!(p.zapisz(json!({"imie": "Ola"})).await.0, 200);
    assert!(!p.plik("opowieść właściciela.md").exists());
    assert!(!p.tekst("USER.md").contains(opowiesc::ODESLANIE));
    p.zapisz(json!({"imie": "Ola", "historia": "Uczę się w technikum."}))
        .await;
    for bez_pola in [json!({"imie": "Ola"}), json!({"imie": "Ola", "historia": null})] {
        assert_eq!(p.zapisz(bez_pola).await.0, 200);
        assert_eq!(p.odczyt().await["historia"], "Uczę się w technikum.");
    }
    assert_eq!(p.zapisz(json!({"imie": "Ola", "historia": " \n "})).await.0, 200);
    assert!(!p.plik("opowieść właściciela.md").exists());
    assert!(!p.tekst("USER.md").contains(opowiesc::ODESLANIE));
}

#[tokio::test]
async fn dlugosc_opowiesci_w_znakach() {
    let p = Proba::nowa();
    // ciało większe niż 64 000 B: 20 000 znaków spoza ASCII
    let calosc = "🍕".repeat(20_000);
    assert_eq!(p.zapisz(json!({"imie": "Ola", "historia": calosc})).await.0, 200);
    assert_eq!(p.odczyt().await["historia"], calosc);
    let (status, blad) = p.zapisz(json!({"imie": "Ola", "historia": format!("{calosc}!")})).await;
    assert_eq!((status, &blad["blad"]["pole"]), (422, &json!("historia")));
    let (status, _) = p.zapisz(json!({"imie": "Ola", "historia": ["a"]})).await;
    assert_eq!(status, 422);
    assert_eq!(p.odczyt().await["historia"], calosc);
}

#[test]
fn pierwszy_zapis_z_pustymi_polami_nie_rusza_tego_co_w_pliku() {
    let dom = tempfile::tempdir().unwrap();
    let user = dom.path().join("USER.md");
    let tekst = SZABLON_USER
        .replace("zajmuję:", "zajmuję: uczę gry na wiolonczeli")
        .replace("miesiące)\n-", "miesiące)\n- trasa wiosną");
    fs::write(&user, tekst).unwrap();
    let dane = json!({"imie": "Kaja", "firma": "", "zajecie": "", "linki": [], "cele": []});
    zapisz_poznanie_sciezka(&user, &waliduj_poznanie(&dane).unwrap(), DZIS).unwrap();
    let po = poznanie_zapisane(&user);
    assert_eq!(
        (&po["imie"], &po["zajecie"]),
        (&json!("Kaja"), &json!("uczę gry na wiolonczeli"))
    );
    assert_eq!(po["cele"], json!(["trasa wiosną"]));
}

#[test]
fn poprawka_zostawia_to_co_dopisal_agent() {
    let dom = tempfile::tempdir().unwrap();
    let user = dom.path().join("USER.md");
    let tekst = SZABLON_USER
        .replace("zwracać:", "zwracać: Kuba (wołacz: Kubo)")
        .replace("brand kit):", "brand kit): Kometa → kometapizza.pl → brand kit gotowy")
        .replace(
            "## Narzędzia i konta\n-",
            "## Narzędzia i konta\n- Strona: kometapizza.pl\n- Notion: menu",
        );
    fs::write(&user, tekst).unwrap();
    let dane = waliduj_poznanie(&json!({"imie": "Kuba", "firma": "Kometa",
        "linki": [{"rodzaj": "instagram", "wartosc": "@kometa"}]}))
    .unwrap();
    zapisz_poznanie_sciezka(&user, &dane, DZIS).unwrap();
    let po = fs::read_to_string(&user).unwrap();
    assert!(po.contains("Kuba (wołacz: Kubo)") && po.contains("→ brand kit gotowy") && po.contains("- Notion: menu"));
    assert!(po.contains("- Instagram: @kometa") && !po.contains("- Strona:"));
}

#[test]
fn sekrety_z_opowiesci_nie_trafiaja_do_pliku() {
    let dom = tempfile::tempdir().unwrap();
    let user = dom.path().join("USER.md");
    // klucze sklejane w teście, żeby skan sekretów repo ich nie zgłaszał
    let sekrety = [
        ["sk-", "proj-abcdefghij0123456789ABCDEFGH"].concat(),
        ["ghp", "_abcdefghijklmnopqrstuvwxyz0123456789"].concat(),
        "Kotek!2024".to_owned(),
        "zielonysloniczek".to_owned(),
        "sezam77".to_owned(),
        "4111 1111 1111 1111".to_owned(),
        "abcd1234efgh5678ijkl".to_owned(),
        "Dzialka1975".to_owned(),
        "8472".to_owned(),
    ];
    let tekst = format!(
        "Klucz do OpenAI {}, a GitHub {}.\nHasło do poczty: {}\nhasło: {}\nHasło do wifi to {}. Karta {}\napi key: {}\n\
         Hasło do poczty mam zapisane na kartce: {}, jakby było potrzebne. Pin do bramy to {}. W 2024 roku otworzyliśmy.\n\
         Nasze hasło reklamowe to smak z pieca. Token wdzięczności to uśmiech. Zamówienia: +48 600 700 800, www.kometa.pl/menu",
        sekrety[0], sekrety[1], sekrety[2], sekrety[3], sekrety[4], sekrety[5], sekrety[6], sekrety[7], sekrety[8]
    );
    assert!(opowiesc::zapisz(&user, &tekst, DZIS).unwrap());
    let plik = fs::read_to_string(user.with_file_name("opowieść właściciela.md")).unwrap();
    for s in &sekrety {
        assert!(!plik.contains(s.as_str()), "{s} został w pliku:\n{plik}");
    }
    assert_eq!(zawiera_sekret(&plik), None, "{plik}");
    for zostaje in [
        "Nasze hasło reklamowe to smak z pieca.",
        "jakby było potrzebne.",
        "W 2024 roku otworzyliśmy.",
        "Token wdzięczności to uśmiech.",
        "+48 600 700 800, www.kometa.pl/menu",
    ] {
        assert!(plik.contains(zostaje), "brak „{zostaje}”:\n{plik}");
    }
    // zapis tego, co oddał odczyt, niczego już nie zmienia
    opowiesc::zapisz(&user, &opowiesc::czytaj(&user), DZIS).unwrap();
    assert_eq!(
        fs::read_to_string(user.with_file_name("opowieść właściciela.md")).unwrap(),
        plik
    );
}

#[tokio::test]
async fn blad_zapisu_profilu_cofa_opowiesc_takze_bez_zmiany_jezyka() {
    let p = Proba::nowa();
    assert_eq!(p.zapisz(json!({"imie": "Ola", "historia": "Moja firma"})).await.0, 200);
    let historia = p.tekst("opowieść właściciela.md");
    let profil = p.tekst("USER.md");
    // Tylko zapis profilu kończy się błędem, katalog opowieści pozostaje zapisywalny.
    fs::create_dir(p.plik(&format!(".USER.md.{}.tmp", std::process::id()))).unwrap();
    for jezyk in [json!("en"), json!("pl"), Value::Null] {
        for tekst in ["", "Inna firma"] {
            let mut dane = json!({"imie": "Ola", "historia": tekst});
            if !jezyk.is_null() {
                dane["jezyk"] = jezyk.clone();
            }
            assert_eq!(p.zapisz(dane).await.0, 500);
            assert_eq!(p.tekst("opowieść właściciela.md"), historia);
            assert_eq!(p.tekst("USER.md"), profil);
        }
    }
}

#[tokio::test]
async fn jezyk_nie_zmienia_notatki_o_jezykach_obcych() {
    let p = Proba::nowa();
    let user = p.plik("USER.md");
    let notatka = "- Języki obce: niemiecki B2, angielski C1";
    fs::create_dir_all(user.parent().unwrap()).unwrap();
    for pole in ["  -  JĘZYK  : polski", ""] {
        fs::write(&user, format!("## Jak ze mną pracować\n{notatka}\n{pole}\n")).unwrap();
        for j in ["en", "pl"] {
            let (kod, wynik) = p.popros("POST", "/app/jezyk", Some(json!({"jezyk": j}))).await;
            assert_eq!(kod, 200);
            let tekst = p.tekst("USER.md");
            assert!(tekst.lines().any(|l| l == notatka));
            assert_eq!(wynik["jezyk"], j);
            assert_eq!(po_angielsku(&tekst), j == "en");
        }
    }
}

#[tokio::test]
async fn jezyk_po_awarii_wdrozenia_mozna_ponowic() {
    let p = Proba::nowa();
    let jarvo = p.dom.path().join("jarvo");
    let stan = jarvo.join("state");
    let prosba = stan.join("agenci-request");
    assert_eq!(p.zapisz(json!({"imie": "Ola", "jezyk": "en"})).await.0, 200);
    fs::remove_file(&prosba).unwrap();
    jarvo_logika_instalacji::agenci::potwierdz_jezyk(&jarvo, false).unwrap();
    fs::write(stan.join("agenci-wdrozenie.json"), r#"{"stan":"blad"}"#).unwrap();
    let ponow = || p.popros("POST", "/app/jezyk", Some(json!({"jezyk": "en"})));
    let odczyt = || p.popros("GET", "/app/jezyk", None);
    assert_eq!(odczyt().await.1["wdrozenie"], "blad");
    assert_eq!(ponow().await.0, 200);
    assert!(prosba.is_file());
    assert_eq!(odczyt().await.1["wdrozenie"], "czeka");
    fs::remove_file(&prosba).unwrap();
    jarvo_logika_instalacji::agenci::potwierdz_jezyk(&jarvo, true).unwrap();
    assert_eq!(ponow().await.0, 200);
    assert!(!prosba.exists());
    assert_eq!(odczyt().await.1["wdrozenie"], "gotowe");
}

#[tokio::test]
async fn jezyk_blad_kolejki_nie_zostawia_profilu_ani_opowiesci() {
    let p = Proba::nowa();
    let prosba = p.dom.path().join("jarvo/state/agenci-request");
    fs::create_dir_all(&prosba).unwrap();
    let user = p.plik("USER.md");
    let historia = p.plik("opowieść właściciela.md");
    assert_eq!(
        p.popros("POST", "/app/jezyk", Some(json!({"jezyk": "en"}))).await.0,
        500
    );
    assert!(!user.exists());
    let dane = json!({"imie": "Emma", "jezyk": "en", "historia": "My business"});
    assert_eq!(p.zapisz(dane.clone()).await.0, 500);
    assert!(!user.exists() && !historia.exists());

    assert_eq!(
        p.zapisz(json!({"imie": "Ewa", "jezyk": "pl", "historia": "Moja firma"}))
            .await
            .0,
        200
    );
    let profil = fs::read(&user).unwrap();
    let slowa = fs::read(&historia).unwrap();
    for tekst in ["My business", ""] {
        assert_eq!(
            p.zapisz(json!({"imie": "Emma", "jezyk": "en", "historia": tekst}))
                .await
                .0,
            500
        );
        assert_eq!(fs::read(&user).unwrap(), profil);
        assert_eq!(fs::read(&historia).unwrap(), slowa);
    }
    fs::remove_dir(&prosba).unwrap();
    assert_eq!(p.zapisz(dane).await.0, 200);
    assert!(prosba.is_file());
    assert_eq!(p.odczyt().await["historia"], "My business");
}

#[tokio::test]
async fn zmiana_jezyka_przebudowuje_flote_bez_nadpisywania_profilu() {
    let p = Proba::nowa();
    let prosba = p.dom.path().join("jarvo/state/agenci-request");
    let zmien = |j: &str| p.popros("POST", "/app/jezyk", Some(json!({"jezyk": j})));
    assert_eq!(
        p.zapisz(json!({"imie": "Ola", "jezyk": "en", "cele": ["Publish"]}))
            .await
            .0,
        200
    );
    fs::remove_file(&prosba).unwrap();
    jarvo_logika_instalacji::agenci::potwierdz_jezyk(&p.dom.path().join("jarvo"), true).unwrap();
    assert_eq!(zmien("en").await.0, 200);
    assert!(!prosba.exists());
    assert_eq!(zmien("de").await.0, 422);
    assert_eq!(zmien("pl").await.1["jezyk"], "pl");
    assert!(prosba.is_file());
    fs::remove_file(&prosba).unwrap();
    assert_eq!(zmien("en").await.1["jezyk"], "en");
    assert!(prosba.is_file());
    let profil = p.odczyt().await;
    assert_eq!(profil["imie"], "Ola");
    assert_eq!(profil["cele"], json!(["Publish"]));
}

#[tokio::test]
async fn jezyk_spotkania_zostaje_w_profilu_a_cudzy_wpis_zostaje() {
    let p = Proba::nowa();
    let user = p.plik("USER.md");
    assert_eq!(jezyk_logowania(&user), "nowy");
    assert_eq!(p.zapisz(json!({"imie": "Emma", "jezyk": "en"})).await.0, 200);
    assert_eq!(
        (p.odczyt().await["jezyk"].clone(), jezyk_logowania(&user)),
        (json!("en"), "en")
    );
    assert_eq!(p.tekst("USER.md").matches("- Język: ").count(), 1);
    assert!(p.tekst("USER.md").contains(&format!("- Język: {JEZYK_ANGIELSKI}\n")));
    // zapis bez języka (starszy panel) nic nie zmienia, a pierwsza sesja zapisuje ten, w którym rusza
    assert_eq!(p.zapisz(json!({"imie": "Emma"})).await.0, 200);
    assert_eq!(p.odczyt().await["jezyk"], "en");
    zapisz_jezyk(&user, "pl").unwrap();
    assert!(p.tekst("USER.md").contains("- Język: polski\n"));
    assert_eq!(jezyk_logowania(&user), "");
    assert_eq!(p.zapisz(json!({"imie": "Emma", "jezyk": "de"})).await.0, 422);
    // ktoś, kto wpisał język sam, zanim panel go pytał: panel zostaje po polsku, a jego słowa w pliku
    let wlasne = p
        .tekst("USER.md")
        .replace("- Język: polski", "- Język: angielski w pracy");
    fs::write(&user, wlasne).unwrap();
    zapisz_jezyk(&user, "pl").unwrap();
    assert!(p.tekst("USER.md").contains("- Język: angielski w pracy\n"));
    assert_eq!(
        (p.odczyt().await["jezyk"].clone(), jezyk_logowania(&user)),
        (json!("pl"), "")
    );
}

/// Koniec pierwszego spotkania: profil i język zapisują dwa żądania naraz.
#[test]
fn rownoczesne_zapisy_profilu_nie_gubia_sie_nawzajem() {
    let dom = tempfile::tempdir().unwrap();
    let user = dom.path().join("USER.md");
    fs::write(&user, SZABLON_USER).unwrap();
    for nr in 0..200 {
        let (zajecie, jezyk) = (format!("zajęcie {nr}"), ["en", "pl"][nr % 2]);
        let dane = waliduj_poznanie(&json!({"imie": "Ola", "zajecie": zajecie})).unwrap();
        std::thread::scope(|s| {
            s.spawn(|| zapisz_poznanie_sciezka(&user, &dane, DZIS).unwrap());
            s.spawn(|| zapisz_jezyk(&user, jezyk).unwrap());
        });
        let po = poznanie_zapisane(&user);
        assert_eq!((&po["zajecie"], &po["jezyk"]), (&json!(zajecie), &json!(jezyk)));
    }
}

#[test]
fn rownoczesne_zapisy_pierwszej_sesji_zostawiaja_caly_plik() {
    let dom = tempfile::tempdir().unwrap();
    let plik = dom.path().join("pierwsza-sesja.json");
    let proba = super::Proba {
        watek_id: "w_1".to_owned(),
        wpis_id: "m_1".to_owned(),
    };
    std::thread::scope(|s| {
        for _ in 0..4 {
            s.spawn(|| {
                for _ in 0..200 {
                    zapisz_probe(&plik, &proba).unwrap();
                    zapisz_pierwsza_sesja(&plik, "w_1", 1.0).unwrap();
                    let tekst = fs::read_to_string(&plik).unwrap();
                    assert!(serde_json::from_str::<Value>(&tekst).is_ok(), "{tekst}");
                }
            });
        }
    });
    assert_eq!(fs::read_dir(dom.path()).unwrap().count(), 1, "zostały pliki tymczasowe");
}

#[test]
fn prosba_pierwszej_sesji_zalezy_od_opowiesci_i_jezyka() {
    let z = pierwsza_prosba(true, "pl");
    let bez = pierwsza_prosba(false, "en");
    assert!(z.starts_with("[Pierwsza sesja] ") && bez.starts_with("[Pierwsza sesja] "));
    assert!(z.contains("user/opowieść właściciela.md") && !z.contains("angielsk"));
    assert!(!bez.contains("opowieść właściciela.md") && bez.contains("USER.md") && bez.contains("po angielsku"));
}

fn przebiegi_sesji(stan: &Stan, wid: &str) -> Vec<Map<String, Value>> {
    let db = crate::rozmowy::baza(&stan.home).expect("baza rozmów");
    let mut lista = db.przebiegi_watku(db.polaczenie(), wid, false).expect("przebiegi");
    let utworzony = |p: &Map<String, Value>| p["utworzony_at"].as_f64().unwrap();
    lista.sort_by(|a, b| utworzony(a).total_cmp(&utworzony(b)));
    lista
}

fn sesja_w_gotowosci(stan: &Stan) -> String {
    let db = crate::rozmowy::baza(&stan.home).ok();
    let (_, got) = gotowosc_calosc(&stan.gotowosc, true, db.as_ref());
    got["pierwsza_sesja"].as_str().unwrap_or("").to_owned()
}

/// Odmowa modelu nie kończy pierwszej sesji: przy 429 rusza sama, po złym kluczu na jeden ruch, a „była” dopiero po
/// odpowiedzi.
#[tokio::test]
async fn odmowa_modelu_nie_zuzywa_pierwszej_sesji() {
    let dom = tempfile::tempdir().unwrap();
    let home = dom.path().to_path_buf();
    let profil = home.join("profiles/jarvo");
    fs::create_dir_all(&profil).unwrap();
    fs::write(
        profil.join("config.yaml"),
        "model:\n  provider: custom\n  base_url: http://127.0.0.1:9/v1\n",
    )
    .unwrap();
    let hub = crate::strumien::Hub::default();
    let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
    let brama = crate::brama::Brama::z_profilami(home.clone());
    let rej = crate::rejestr::Rejestr::nowy(home, hub, brama, lokalne);
    let stan = nowy_stan(rej.clone());
    let dane = waliduj_poznanie(&json!({"imie": "Olek", "historia": "Uczę się w technikum."})).unwrap();
    zapisz_poznanie_sciezka(&stan.user_md, &dane, DZIS).unwrap();
    let zacznij = || pierwsza_sesja_start(&stan, "pl").ok().expect("start sesji");

    let w = zacznij();
    let wid = w["watek_id"].as_str().unwrap().to_owned();
    assert_eq!(w["nowa"], true);
    assert!(pierwsza_sesja(&stan.pierwsza).is_none());
    assert_eq!(sesja_w_gotowosci(&stan), wid);
    assert_eq!(zacznij()["watek_id"], wid.as_str());
    assert_eq!(przebiegi_sesji(&stan, &wid).len(), 1);

    let ostatni = || przebiegi_sesji(&stan, &wid).pop().unwrap();
    let odmow = |blad: &str| {
        let pid = ostatni()["id"].as_str().unwrap().to_owned();
        rej.zakoncz_w_tescie(&pid, &json!({"status": "failed", "error": blad}));
        let p = ostatni();
        assert_eq!(p["stan"], "blad");
        assert_eq!(sesja_w_gotowosci(&stan), "");
        assert!(pierwsza_sesja(&stan.pierwsza).is_none());
        p["blad"].clone()
    };
    let limit = "Error code: 429 - {'error': {'message': 'Too Many Requests'}}";
    for (nr, za) in [(2, "30 s"), (3, "60 s"), (4, "120 s")] {
        let b = odmow(limit);
        assert!(
            b["komunikat"]
                .as_str()
                .unwrap()
                .contains(&format!("sam jeszcze raz za {za}")),
            "{b}"
        );
        assert!(
            b["komunikat_en"]
                .as_str()
                .unwrap()
                .contains(&format!("by myself in {za}")),
            "{b}"
        );
        rej.po_czasie_w_tescie(1.0);
        assert_eq!(przebiegi_sesji(&stan, &wid).len(), nr - 1);
        rej.po_czasie_w_tescie(500.0);
        assert_eq!(przebiegi_sesji(&stan, &wid).len(), nr);
        assert!(ostatni()["payload"].to_string().contains("[Pierwsza sesja]"));
    }
    assert!(odmow(limit)["komunikat"].as_str().unwrap().contains("kliknij Ponów"));
    rej.po_czasie_w_tescie(5000.0);
    assert_eq!(przebiegi_sesji(&stan, &wid).len(), 4);

    // jeden ruch człowieka: ta sama prośba w tym samym wątku
    assert_eq!(zacznij(), json!({"watek_id": wid, "nowa": false}));
    assert_eq!(
        odmow("Error code: 401 - {'error': {'message': 'Invalid API key'}}")["kod"],
        "klucz"
    );
    rej.po_czasie_w_tescie(5000.0);
    assert_eq!(przebiegi_sesji(&stan, &wid).len(), 5);
    assert_eq!(zacznij()["watek_id"], wid.as_str());
    assert_eq!(przebiegi_sesji(&stan, &wid).len(), 6);

    // bez sieci Hermes czekałby godzinami, a człowiek dostaje komunikat od razu
    let pid = ostatni()["id"].as_str().unwrap().to_owned();
    rej.w_pracy_w_tescie(&pid);
    assert!(rej.zdarzenie(&pid, &json!({"event": "run.bez_sieci"})));
    assert_eq!(ostatni()["blad"]["kod"], "siec_modelu");
    assert_eq!(sesja_w_gotowosci(&stan), "");
    zacznij();
    let prosby: HashSet<String> = przebiegi_sesji(&stan, &wid)
        .iter()
        .map(|p| p["payload"]["prosba"].as_str().unwrap().to_owned())
        .collect();
    assert_eq!(prosby.len(), 7, "ta sama treść dwa razy dubluje odpowiedź na osi");

    let pid = ostatni()["id"].as_str().unwrap().to_owned();
    rej.zakoncz_w_tescie(
        &pid,
        &json!({"status": "completed", "output": "Olek, zaczynam od SQL.\nMEDIA:/dane/z-rozmowy.mp4"}),
    );
    let zlecone = crate::lekka::ZLECONE.lock().unwrap().contains("/dane/z-rozmowy.mp4");
    assert!(zlecone, "film z odpowiedzi idzie po lżejszą wersję");
    assert_eq!(ostatni()["stan"], "gotowe");
    assert!(pierwsza_sesja(&stan.pierwsza).is_some());
    assert_eq!(sesja_w_gotowosci(&stan), wid);
    assert_eq!(zacznij(), json!({"watek_id": wid, "nowa": false}));
    assert_eq!(przebiegi_sesji(&stan, &wid).len(), 7);
}

/// Drugi Hermes zajął 8642, więc instalator wpisał bramie inny port: panel pyta właśnie ten.
#[test]
fn panel_pyta_brame_na_porcie_z_instalacji() {
    let dom = tempfile::tempdir().expect("katalog próby");
    let adres = || {
        crate::brama::Brama::z_profilami(dom.path().to_path_buf())
            .api_base()
            .to_owned()
    };
    assert_eq!(adres(), "http://127.0.0.1:8642");
    fs::write(dom.path().join(".env"), "API_SERVER_KEY=probny\nAPI_SERVER_PORT=8742\n").unwrap();
    assert_eq!(adres(), "http://127.0.0.1:8742");
}
