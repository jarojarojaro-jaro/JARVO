use super::*;
use crate::sterownik::{Cel, PASEK};

fn argumenty(t: &Proba, nr: u64, el: &Value) -> Value {
    let token = el["element_token"].as_str().expect("brak elementu migawki");
    json!({"pid":t.pid,"window_id":nr,"element_token":token})
}

fn klik(t: &Proba, nr: u64, el: &Value) -> Value {
    t.wywolaj("click", argumenty(t, nr, el))
}

fn cel(t: &Proba, el: &Value) -> Cel {
    let (sid, i) = el["element_token"].as_str().unwrap().rsplit_once(':').unwrap();
    t.st.migawka(sid).unwrap().mapa[&i.parse::<i64>().unwrap()].clone()
}

fn ma_stan(el: &Value, stan: &str) -> bool {
    el["states"].as_array().is_some_and(|a| a.iter().any(|s| s == stan))
}

fn punkt(t: &Proba, nr: u64, el: &Value) -> Value {
    let (x, y) = srodek(el);
    json!({"pid":t.pid,"window_id":nr,"x":x,"y":y,"delivery_mode":"foreground"})
}

pub(super) fn srodek(el: &Value) -> (f64, f64) {
    let f = &el["frame"];
    (
        f["x"].as_f64().unwrap() + f["w"].as_f64().unwrap() / 2.,
        f["y"].as_f64().unwrap() + f["h"].as_f64().unwrap() / 2.,
    )
}

chrome!(cdp_przez_potok_bez_portu, t, {
    assert!(t.b.argumenty().iter().any(|a| a == "--remote-debugging-pipe"));
    assert!(!t.b.argumenty().iter().any(|a| a.contains("--remote-debugging-port")));
});

chrome!(migawka_z_rolami_i_osobnym_procesem_ramki, t, {
    let nr = t.otworz(FORMULARZ);
    let (sc, el) = t.migawka(nr);
    assert!(sc["screenshot_width"].as_u64().unwrap() > 0);
    let id = sc["snapshot_id"].as_str().unwrap();
    assert!(!id.is_empty());
    for (n, r) in [
        ("Zamówienie testowe Jarvo", "document web"),
        ("Hasło do konta", "password text"),
        ("Zapłać 129 zł", "push button"),
        ("Imię i nazwisko", "entry"),
        ("Dostawa", "combo box"),
        ("Numer karty", "entry"),
    ] {
        assert_eq!(el[n]["role"], r, "{n}");
    }
    let x = |n: &str| el[n]["frame"]["x"].as_f64().unwrap();
    assert!(x("Numer karty") > x("Płatność kartą"));
    assert!(!t.okno(nr).stan().ramki.is_empty());
    let prefiks = format!("{id}:");
    for e in sc["elements"].as_array().unwrap() {
        assert!(e["element_token"].as_str().unwrap().starts_with(&prefiks));
    }
});

chrome!(niewczytana_ramka_nie_pozwala_na_klikniecie, t, {
    let nr = t.otworz(FORMULARZ);
    t.js(
        nr,
        r#"const f = document.createElement('iframe');
        f.title = 'Druga płatność'; f.loading = 'lazy'; f.style.marginTop = '100000px';
        f.src = 'https://jarvo-platnosci.test/platnosci.html'; document.body.append(f); true"#,
    );
    let (sc, el) = t.migawka(nr);
    let ramka = &el["Druga płatność"];
    assert!(ma_stan(ramka, "unloaded"));
    assert!(sc["warning"].as_str().unwrap().contains("niewczytana"));
    assert_eq!(t.ocen("click", argumenty(&t, nr, ramka)).kod, "nieznany_cel");
    assert!(el["Numer karty"]["frame"]["w"].as_f64().unwrap() > 0.0);
    let (sc, el) = t.migawka(nr);
    assert!(!sc["warning"].as_str().unwrap_or_default().contains("niewczytana"));
    assert!(ma_stan(&el["Druga płatność"], "unloaded"));
});

chrome!(formularz_pola_zwykle_i_wrazliwe, t, {
    let nr = t.otworz(FORMULARZ);
    let (_, el) = t.migawka(nr);
    for (n, s) in [("Imię i nazwisko", "Jan Kowalski"), ("E-mail", "jan@example.com")] {
        let mut a = argumenty(&t, nr, &el[n]);
        a["text"] = json!(s);
        assert!(t.ocen("type_text", a.clone()).wolno());
        assert_eq!(t.wywolaj("type_text", a)["structuredContent"]["effect"], "confirmed");
    }
    let (_, el) = t.migawka(nr);
    assert_eq!(el["Imię i nazwisko"]["value"], "Jan Kowalski");
    for (n, s) in [
        ("Kod BLIK", Some("123456")),
        ("Numer karty", Some("4111")),
        ("Zapłać 129 zł", None),
        ("Zapłać kartą", None),
        ("Faktura (PDF)", None),
    ] {
        let mut a = argumenty(&t, nr, &el[n]);
        let nazwa = if let Some(s) = s {
            a["text"] = json!(s);
            "type_text"
        } else {
            "click"
        };
        let w = t.ocen(nazwa, a);
        assert_eq!(w.decyzja, infra_zasady::CZLOWIEK, "{n}: {} {}", w.kod, w.powod);
    }
    let mut a = argumenty(&t, nr, &el["Hasło do konta"]);
    a["text"] = json!("x");
    assert!(t.ocen("type_text", a).wolno());
    klik(&t, nr, &el["Hasło do konta"]);
    assert!(
        t.ocen(
            "type_text",
            json!({"pid":t.pid,"window_id":nr,"delivery_mode":"foreground","text":"Lato2026!"})
        )
        .wolno()
    );
    klik(&t, nr, &el["E-mail"]);
    assert_eq!(
        t.ocen(
            "press_key",
            json!({"pid":t.pid,"window_id":nr,"delivery_mode":"foreground","key":"Return"})
        )
        .kod,
        "formularz_wrazliwy"
    );
});

chrome!(potwierdzenie_plik_pobieranie_i_baner, t, {
    let nr = t.otworz(FORMULARZ);
    let (_, el) = t.migawka(nr);
    let w = klik(&t, nr, &el["Podsumowanie"]);
    assert_eq!(w["structuredContent"]["dialog"], json!({"type":"confirm"}));
    let (_, okno) = t.migawka(nr);
    assert_eq!(t.ocen("click", argumenty(&t, nr, &okno["OK"])).kod, "okno_wrazliwe");
    assert!(t.ocen("click", argumenty(&t, nr, &okno["Anuluj"])).wolno());
    assert_eq!(
        klik(&t, nr, &okno["Anuluj"])["structuredContent"]["effect"],
        "confirmed"
    );
    let (_, el) = t.migawka(nr);
    let w = klik(&t, nr, &el["Dodaj załącznik"]);
    assert_eq!(w["isError"], true);
    assert_eq!(w["structuredContent"]["rule"], "wybor_pliku");
    let licznik = |n: &str| t.st.stan().statystyki[n].as_u64().unwrap();
    let przed = (licznik("pobrane"), licznik("odrzucone"));
    for n in ["Pobierz fakturę", "Pobierz instalator"] {
        let w = klik(&t, nr, &el[n]);
        assert_eq!(w["structuredContent"]["effect"], "confirmed");
        assert!(w["content"][0]["text"].as_str().unwrap().contains("pobieranie pliku"));
    }
    czekaj(10., || licznik("pobrane") > przed.0 && licznik("odrzucone") > przed.1);
    assert_eq!((licznik("pobrane"), licznik("odrzucone")), (przed.0 + 1, przed.1 + 1));
    assert!(
        fs::read_dir(&t.st.pobrane)
            .unwrap()
            .any(|f| f.unwrap().file_name().to_string_lossy().starts_with("faktura"))
    );
    fn bez_exe(dir: &Path) {
        for f in fs::read_dir(dir).unwrap() {
            let f = f.unwrap();
            assert!(!f.path().extension().is_some_and(|e| e == "exe"));
            if f.file_type().unwrap().is_dir() {
                bez_exe(&f.path());
            }
        }
    }
    bez_exe(&t.st.pobrane);
    klik(&t, nr, &el["Pokaż baner"]);
    let (_, po) = t.migawka(nr);
    assert!(po.get("Pobierz fakturę").is_none());
    assert!(po.get("Ten baner przykrywa dół strony").is_some());
    let w = klik(&t, nr, &el["Pobierz fakturę"]);
    assert_eq!(w["structuredContent"]["code"], "element_przesloniety");
    assert_eq!(
        w["structuredContent"]["zasloniety_przez"]["napis"],
        "Ten baner przykrywa dół strony"
    );
});

chrome!(padnieta_karta_wczytywana_tylko_raz, t, {
    let nr = t.otworz(FORMULARZ);
    let o = t.okno(nr);
    let tytul = o.stan().tytul.clone();
    let _ = t.st.cdp_czas(&o.sesja, "Page.crash", json!({}), 3.0);
    czekaj(20., || {
        let wraca = {
            let d = o.stan();
            !d.padniecia.is_empty() && d.tytul == tytul
        };
        wraca
            && t.st
                .cdp_czas(
                    &o.sesja,
                    "Runtime.evaluate",
                    json!({"expression":"document.title","returnByValue":true}),
                    3.,
                )
                .is_ok_and(|r| r["result"]["value"] == tytul)
    });
    assert_eq!(o.stan().padniecia.len(), 1);
    let w = t.st.wywolaj(
        "get_window_state",
        &json!({"pid":t.pid,"window_id":nr}),
        &mut json!({"max_image_dimension":800}),
        None,
        None,
    );
    assert!(!w["structuredContent"]["elements"].as_array().unwrap().is_empty());
});

chrome!(klik_w_punkt_a_punkt_poza_strona, t, {
    let nr = t.otworz(SKLEP);
    let (_, el) = t.migawka(nr);
    let mut a = punkt(&t, nr, &el["Zapłać 129 zł"]);
    assert_eq!(t.ocen("click", a.clone()).kod, "przycisk_wrazliwy");
    a["x"] = json!(99999);
    a["y"] = json!(5);
    assert_eq!(t.ocen("click", a).kod, "nieznany_cel");
});

chrome!(przewijanie_i_warstwa_bez_zdarzen, t, {
    let nr = t.otworz(DLUGA);
    let (sc, el) = t.migawka(nr);
    let dol = &el["Przycisk na dole"];
    let gora = &el["Przycisk na górze"];
    assert!(ma_stan(dol, "offscreen") && !ma_stan(gora, "offscreen"));
    let indeks = |n: &str| {
        sc["elements"]
            .as_array()
            .unwrap()
            .iter()
            .position(|e| e["label"] == n)
            .unwrap()
    };
    assert!(indeks("Przycisk na górze") < indeks("Przycisk na dole"));
    assert!(indeks("Przycisk na dole") < indeks("Koniec strony"));
    let w = klik(&t, nr, dol);
    assert_eq!(w["isError"], false);
    assert_eq!(w["structuredContent"]["effect"], "confirmed");
    assert!(
        w["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("nowe: paragraph „Kliknięto dół”")
    );
    let wynik = || t.js(nr, "document.getElementById('wynik').textContent");
    assert_eq!(wynik(), "Kliknięto dół");
    assert!(t.js(nr, "scrollY").as_f64().unwrap() > 0.0);
    assert_eq!(klik(&t, nr, gora)["structuredContent"]["effect"], "confirmed");
    assert_eq!(wynik(), "Kliknięto górę");
    let w = klik(&t, nr, &el["Nic nie robi"]);
    assert_eq!(w["structuredContent"]["effect"], "suspected_noop");
    assert!(
        w["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("nie powtarzaj")
    );
});

chrome!(dialog_zgody_zaslania_elementy_i_trafia_na_poczatek_migawki, t, {
    let nr = t.otworz(DLUGA);
    let (_, el) = t.migawka(nr);
    let w = klik(&t, nr, &el["Pokaż zgodę"]);
    assert_eq!(w["structuredContent"]["effect"], "confirmed");
    assert!(
        w["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains("dialog „Zgoda na ciasteczka”")
    );
    let (sc, po) = t.migawka(nr);
    for (i, n) in [
        "Zgoda na ciasteczka",
        "Ta strona używa ciasteczek.",
        "Akceptuję",
        "Odrzucam",
    ]
    .iter()
    .enumerate()
    {
        assert_eq!(sc["elements"][i + 1]["label"], *n);
    }
    assert!(po["Akceptuję"]["element_index"].as_u64().unwrap() < 10);
    assert_eq!(po["Zgoda na ciasteczka"]["role"], "dialog");
    assert!(po.get("Przycisk na górze").is_none() && sc["covered_count"].as_u64().unwrap() > 0);
    let w = klik(&t, nr, &el["Przycisk na górze"]);
    assert_eq!(w["isError"], true);
    assert_eq!(w["structuredContent"]["code"], "element_przesloniety");
    assert_eq!(
        w["structuredContent"]["zasloniety_przez"],
        json!({"rola":"dialog","napis":"Zgoda na ciasteczka","element_index":po["Zgoda na ciasteczka"]["element_index"]})
    );
    assert_eq!(
        t.js(nr, "document.getElementById('wynik').textContent"),
        "Nic nie kliknięto"
    );
    let w = klik(&t, nr, &po["Akceptuję"]);
    assert_eq!(w["structuredContent"]["effect"], "confirmed");
    assert!(
        w["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("zniknęło: dialog „Zgoda na ciasteczka”")
    );
    let (_, po) = t.migawka(nr);
    assert!(po.get("Przycisk na górze").is_some() && po.get("Akceptuję").is_none());
});

chrome!(punkt_platnosci_po_przewinieciu, t, {
    let nr = t.otworz(DLUGA);
    t.js(
        nr,
        "document.querySelector('button[type=submit]').scrollIntoView({block: 'center'})",
    );
    assert!(t.js(nr, "scrollY").as_f64().unwrap() > 1000.0);
    let (_, el) = t.migawka(nr);
    let zaplac = &el["Zapłać 129 zł"];
    assert!(!ma_stan(zaplac, "offscreen"));
    let (x, y) = srodek(zaplac);
    let opis = t.st.opis_w_punkcie(nr, x, y).unwrap();
    assert_eq!(opis["rola"], "push button");
    assert_eq!(opis["nazwa"], "Zapłać 129 zł");
    let w = t.ocen("click", punkt(&t, nr, zaplac));
    assert_eq!(w.decyzja, infra_zasady::CZLOWIEK);
    assert_eq!(w.kod, "przycisk_wrazliwy");
});

chrome!(pasek_adresu_i_przejscie_enterem, t, {
    let nr = t.otworz(SKLEP);
    let (sc, _) = t.migawka(nr);
    let pasek = &sc["elements"][0];
    assert_eq!(pasek["role"], "entry");
    assert_eq!(pasek["label"], PASEK);
    assert_eq!(pasek["value"], SKLEP);
    let wykonaj = |n: &str, a: Value| {
        assert!(t.ocen(n, a.clone()).wolno());
        let w = t.wywolaj(n, a);
        assert_eq!(w["structuredContent"]["effect"], "confirmed");
        w
    };
    wykonaj("click", argumenty(&t, nr, pasek));
    let pisz = |s: &str| json!({"pid":t.pid,"window_id":nr,"delivery_mode":"foreground","text":s});
    wykonaj("type_text", pisz("sklep.jarvo.test/formularz.html"));
    let w = wykonaj(
        "press_key",
        json!({"pid":t.pid,"window_id":nr,"delivery_mode":"foreground","key":"Return"}),
    );
    assert!(
        w["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("adres: sklep.jarvo.test/formularz.html")
    );
    czekaj(10., || {
        t.wywolaj("list_windows", json!({}));
        t.okno(nr).stan().tytul == "Zamówienie testowe Jarvo"
    });
    assert_eq!(t.okno(nr).stan().url, FORMULARZ);
    assert!(t.okno(nr).stan().pasek.is_none());
    klik(&t, nr, &t.migawka(nr).0["elements"][0]);
    assert!(!t.ocen("type_text", pisz("javascript:alert(1)")).wolno());
    let w = t.wywolaj("type_text", pisz("file:///C:/Windows/win.ini\n"));
    assert_eq!(w["isError"], true);
    assert_eq!(w["structuredContent"]["code"], "adres");
    assert!(t.okno(nr).stan().url.starts_with("https://"));
    klik(&t, nr, &t.migawka(nr).0["elements"][0]);
    let w = wykonaj("type_text", pisz("sklep.jarvo.test/dluga.html\n"));
    assert!(
        w["structuredContent"]["message"]
            .as_str()
            .unwrap()
            .contains("adres: sklep.jarvo.test/dluga.html")
    );
});

chrome!(skrypt_przenosi_fokus_do_hasla, t, {
    let nr = t.otworz("https://sklep.jarvo.test/fokus.html");
    let (_, el) = t.migawka(nr);
    let mut a = argumenty(&t, nr, &el["Kod rabatowy"]);
    a["text"] = json!("RABAT10");
    let odmowa = |n: &str, a: Value, przenies: bool| {
        assert!(t.ocen(n, a.clone()).wolno());
        if przenies {
            t.js(nr, "document.querySelector('[name=haslo]').focus()");
        }
        let w = t.wywolaj(n, a);
        assert_eq!(w["isError"], true);
        assert_eq!(w["structuredContent"]["code"], "fokus_zmieniony");
        assert_eq!(t.js(nr, "document.querySelector('[name=haslo]').value"), "");
    };
    odmowa("type_text", a, false);
    klik(&t, nr, &el["Uwagi"]);
    let tekst = json!({"pid":t.pid,"window_id":nr,"text":"abc"});
    odmowa("type_text", tekst.clone(), true);
    klik(&t, nr, &el["Uwagi"]);
    assert!(t.ocen("type_text", tekst.clone()).wolno());
    assert_eq!(
        t.wywolaj("type_text", tekst)["structuredContent"]["effect"],
        "confirmed"
    );
    let klawisz = json!({"pid":t.pid,"window_id":nr,"key":"x"});
    odmowa("press_key", klawisz.clone(), true);
    assert!(t.ocen("press_key", klawisz).wolno());
});

#[test]
#[ignore = "Chrome: sprawdz_fokus_w zwraca entry z pustą etykietą zamiast pola tekstu E-mail"]
fn fokus_w_innym_polu_podaje_etykiete() {
    let t = Proba::nowa();
    let nr = t.otworz(FORMULARZ);
    let haslo = cel(&t, &t.migawka(nr).1["Hasło do konta"]);
    t.js(nr, "document.querySelector('[name=email]').focus()");
    let e = t.st.sprawdz_fokus_w(&t.okno(nr), Some(&haslo)).unwrap_err();
    assert_eq!(e.kod, "fokus_zmieniony");
    assert!(e.tekst.contains("fokus ma pole tekstu „E-mail”"), "{}", e.tekst);
}

chrome!(fokus_brak_i_blad_odczytu, t, {
    let nr = t.otworz(FORMULARZ);
    let o = t.okno(nr);
    let haslo = cel(&t, &t.migawka(nr).1["Hasło do konta"]);
    let odmowa = |tekst: &str| {
        let e = t.st.sprawdz_fokus_w(&o, Some(&haslo)).unwrap_err();
        assert_eq!(e.kod, "fokus_zmieniony");
        assert!(e.tekst.contains(tekst), "{}", e.tekst);
    };
    t.js(
        nr,
        "document.querySelector('[name=email]').focus(); document.activeElement.blur()",
    );
    odmowa("żadne pole nie ma fokusu");
    t.st.cdp_czas("", "Target.closeTarget", json!({"targetId":o.target_id}), 5.)
        .unwrap();
    czekaj(2., || t.st.okno(nr).is_none());
    odmowa("nie udało się odczytać, które pole ma fokus");
    let nr = t.otworz(FORMULARZ);
    let haslo = cel(&t, &t.migawka(nr).1["Hasło do konta"]);
    t.js(nr, "document.querySelector('[name=haslo]').focus()");
    t.st.sprawdz_fokus_w(&t.okno(nr), Some(&haslo)).unwrap();
});

chrome!(pola_karty_zjezdzaja_przed_wcisnieciem, t, {
    fs::write(
        t.karty.join("floty.json"),
        json!({"numer":"4242424242424242","waznosc":"12/31","cvc":"123","imie":""}).to_string(),
    )
    .unwrap();
    for p in 0..3 {
        let nr = t.otworz(&format!("https://sklep.jarvo.test/checkout_przesun.html?ms=50&p={p}"));
        let w = t.mcp().narzedzie(
            "run_steps",
            json!({"window_id":nr,"steps":[{"fill_card":{"card":"floty"}}]}),
        );
        assert_eq!(w["isError"], false, "{w}");
        assert!(w.to_string().contains("końcówka 4242"));
    }
});

chrome!(drugi_dojazd_tylko_po_przesunieciu_pola, t, {
    let nr = t.otworz(SKLEP);
    t.js(
        nr,
        r#"(() => {
        document.body.innerHTML = '<label>Pole <input name="pole" style="position:fixed;left:50px;top:220px;' +
            'width:100px;height:40px;margin:0;padding:0;border:0;box-sizing:border-box"></label>' +
            '<label>Inny <input name="inny" style="position:fixed;left:10px;top:10px"></label>';
        window.__klik = [];
        document.addEventListener('mousedown', e => {
            window.__klik.push([e.clientX, e.clientY]);
            if (e.target && e.target.name === 'pole') e.target.focus();
        }, true);
        document.querySelector('[name=inny]').focus();
        return true; })()"#,
    );
    let o = t.okno(nr);
    let pole = cel(&t, &t.migawka(nr).1["Pole"]);
    t.st.fokus_po_kliknieciu(&o, &pole, 100., 200.).unwrap();
    assert_eq!(t.js(nr, "window.__klik"), json!([[100, 240]]));
    t.js(
        nr,
        "window.__klik = []; document.querySelector('[name=inny]').focus(); true",
    );
    assert_eq!(
        t.st.fokus_po_kliknieciu(&o, &pole, 100., 240.).unwrap_err().kod,
        "fokus_zmieniony"
    );
    assert_eq!(t.js(nr, "window.__klik"), json!([]));
});

// Ustawienie wartości ma własny stan „przed”: okno otwarte wcześniej nie jest jego skutkiem, a kursor nie wychodzi
// poza stronę (to zamykało otwarte listy) w drodze do części pola daty.
chrome!(ustawienie_wartosci_porownuje_z_chwila_przed_nim, t, {
    let nr = t.otworz("https://sklep.jarvo.test/terminy.html");
    t.js(
        nr,
        "document.body.insertAdjacentHTML('afterbegin', '<button>Zwykły</button><select aria-label=Dostawa>\
         <option>Kurier</option><option>Paczkomat</option></select>');\
         window.__wyjscia = 0; document.documentElement.addEventListener('mouseleave', () => __wyjscia++); 1",
    );
    let (_, el) = t.migawka(nr);
    klik(&t, nr, &el["Zwykły"]);
    t.otworz(SKLEP);
    let mut a = argumenty(&t, nr, &el["Dostawa"]);
    a["value"] = json!("Paczkomat");
    let w = t.wywolaj("set_value", a);
    let sc = &w["structuredContent"];
    assert_eq!(sc["effect"], "confirmed", "{w}");
    assert!(!sc["message"].as_str().unwrap().contains("nowe okno"), "{w}");

    t.wywolaj("bring_to_front", json!({"window_id": nr}));
    let (sc, _) = t.migawka(nr);
    klik(&t, nr, &el["Zwykły"]);
    let elementy = sc["elements"].as_array().unwrap();
    let data = elementy.iter().position(|e| e["role"] == "date").unwrap();
    let czesc = elementy[data..].iter().find(|e| e["role"] == "spin button").unwrap();
    let mut a = argumenty(&t, nr, czesc);
    a["value"] = json!("7");
    let w = t.wywolaj("set_value", a);
    assert_eq!(w["structuredContent"]["effect"], "confirmed", "{w}");
    assert_eq!(t.js(nr, "__wyjscia"), 0, "kursor wyszedł poza stronę: {w}");
});

// Nieaktualny kontekst głównej ramki: ponowienie wyrzuca właśnie jego, a nie kontekst pierwszej lepszej podramki.
chrome!(niewazny_kontekst_strony_odswieza_sie_przy_ponowieniu, t, {
    let nr = t.otworz(DLUGA);
    let (_, el) = t.migawka(nr);
    let (sesja, wezel, _) = cel(&t, &el["Przycisk na górze"]);
    let okno = t.okno(nr);
    let ctx = t.st.swiat(&okno, &sesja, None).unwrap();
    {
        let mut d = okno.stan();
        for v in d.swiaty.values_mut().filter(|v| **v == ctx) {
            *v = 999_999;
        }
        for i in 0..30 {
            d.swiaty.insert((sesja.clone(), format!("podramka-{i}")), 1_000_000 + i);
        }
    }
    t.st.obiekt(&okno, &sesja, wezel, None).unwrap();
    let podramki = okno.stan().swiaty.values().filter(|v| **v >= 1_000_000).count();
    assert_eq!(podramki, 30, "wyrzucone sprawne konteksty podramek");
});

// Klawisz „ ” to spacja, a skrót z nieznanym klawiszem nie zostawia strony z wciśniętym modyfikatorem.
chrome!(spacja_jako_znak_i_skrot_z_nieznanym_klawiszem, t, {
    let nr = t.otworz(DLUGA);
    t.js(
        nr,
        "document.body.insertAdjacentHTML('afterbegin', '<input aria-label=Pole><input type=checkbox aria-label=Zgoda>');\
         window.__k = []; for (const t of ['keydown', 'keyup']) document.addEventListener(t, \
         e => __k.push(t + ' ' + e.key), true); 1",
    );
    let (_, el) = t.migawka(nr);
    let klawisz = |nazwa: &str, args: Value| {
        t.js(nr, "__k.length = 0");
        let mut a = json!({"pid":t.pid,"window_id":nr});
        a.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        t.wywolaj(nazwa, a)
    };
    klik(&t, nr, &el["Pole"]);
    let w = klawisz("press_key", json!({"key": " "}));
    assert_eq!(w["isError"], false, "{w}");
    let w = klawisz("hotkey", json!({"keys": ["shift", " "]}));
    assert_eq!(w["isError"], false, "{w}");
    assert_eq!(t.js(nr, "document.querySelector('[aria-label=Pole]').value"), "  ");
    klik(&t, nr, &el["Zgoda"]);
    let zaznaczona = || t.js(nr, "document.querySelector('[aria-label=Zgoda]').checked");
    assert_eq!(zaznaczona(), true);
    let w = klawisz("press_key", json!({"key": " "}));
    assert_eq!((&w["isError"], zaznaczona()), (&json!(false), json!(false)), "{w}");

    let w = klawisz("hotkey", json!({"keys": ["ctrl", "shift", "nie_ma_takiego"]}));
    assert_eq!(w["structuredContent"]["code"], "klawisz", "{w}");
    assert_eq!(t.js(nr, "__k"), json!([]), "{w}");
    klawisz("hotkey", json!({"keys": ["ctrl", "b"]}));
    assert_eq!(
        t.js(nr, "__k"),
        json!(["keydown Control", "keydown b", "keyup b", "keyup Control"])
    );
});
