use super::*;

use std::collections::HashSet;
use std::io::Read;
use std::sync::Barrier;

use base64::Engine as _;

use crate::sterownik::{DLUGOSC_HASLA, KOLOR_MASKI_HASLA, POWOD_ZRZUTU_HASLA, Wynik, ZNAKI_HASLA};

const WPIS_SKLEPU: &str = "sklep.jarvo.test.json";
const WYNIK_STRONY: &str = "document.getElementById('wynik').textContent";
const POLE_HASLO: &str = "document.forms[0].haslo.value";
const POLE_POWTORZ: &str = "document.forms[0].powtorz.value";

fn z_sejfu(st: &Sterownik, domena: &str, login: &str) -> Wynik<(String, bool, String)> {
    st.haslo_z_sejfu(domena, Some(&json!(login)), DLUGOSC_HASLA, ZNAKI_HASLA)
}

fn wpis(sejf: &Path, plik: &str) -> Value {
    serde_json::from_str(&fs::read_to_string(sejf.join(plik)).unwrap()).unwrap()
}

fn haslo_wpisu(sejf: &Path, plik: &str) -> String {
    wpis(sejf, plik)["haslo"].as_str().unwrap().to_owned()
}

fn kroki(k: &Mcp, nr: u64, kroki: Value) -> Value {
    k.narzedzie("run_steps", json!({"window_id": nr, "steps": kroki}))
}

/// Kroki, które mają się udać; zwraca wynik i cały jego zapis JSON.
fn udane_kroki(k: &Mcp, nr: u64, lista: Value) -> (Value, String) {
    let w = kroki(k, nr, lista);
    let calosc = w.to_string();
    assert_eq!(w["isError"], json!(false), "{calosc}");
    (w, calosc)
}

fn odmowa_z_kodem(w: &Value, kod: &str) {
    assert_eq!(w["isError"], json!(true), "{w}");
    assert_eq!(w["structuredContent"]["code"], kod, "{w}");
}

fn stan_bez_zrzutu(k: &Mcp, nr: u64) -> Value {
    k.narzedzie(
        "get_window_state",
        json!({"window_id": nr, "include_screenshot": false}),
    )
}

fn dziennik(wpisy: Vec<Value>) -> String {
    Value::Array(wpisy).to_string()
}

/// Strona rejestracji z hasłem nowego konta wpisanym z sejfu: `(karta, agent, hasło)`.
fn rejestracja_z_haslem(t: &Proba, login: &str) -> (u64, Mcp, String) {
    let nr = t.otworz("https://sklep.jarvo.test/rejestracja.html");
    let k = t.mcp();
    udane_kroki(&k, nr, json!([{"fill_password": {"login": login}}]));
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    (nr, k, haslo)
}

/// `urllib.parse.quote`: niezależny od produktu zapis hasła w adresie.
fn zakoduj(tekst: &str, bez_zmian: &str) -> String {
    tekst
        .bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"_.-~".contains(&b) || bez_zmian.as_bytes().contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

pub(super) struct Obraz {
    szer: usize,
    wys: usize,
    bpp: usize,
    surowe: Vec<u8>,
}

impl Obraz {
    /// PNG zapisany po zamazaniu: 8 bitów na kanał, RGB albo RGBA, wiersze bez filtra.
    pub(super) fn z_base64(dane: &str) -> Self {
        let png = base64::engine::general_purpose::STANDARD.decode(dane).unwrap();
        let liczba = |od: usize| u32::from_be_bytes(png[od..od + 4].try_into().unwrap()) as usize;
        let (szer, wys) = (liczba(16), liczba(20));
        let bpp = if png[25] == 6 { 4 } else { 3 };
        let mut idat = Vec::new();
        let mut i = 8;
        while i < png.len() {
            let dl = liczba(i);
            if &png[i + 4..i + 8] == b"IDAT" {
                idat.extend_from_slice(&png[i + 8..i + 8 + dl]);
            }
            i += 12 + dl;
        }
        let mut surowe = Vec::new();
        flate2::read::ZlibDecoder::new(&idat[..])
            .read_to_end(&mut surowe)
            .unwrap();
        let obraz = Self { szer, wys, bpp, surowe };
        for y in 0..wys {
            assert_eq!(obraz.surowe[y * obraz.krok()], 0, "filtr wiersza {y}");
        }
        obraz
    }

    fn krok(&self) -> usize {
        1 + self.szer * self.bpp
    }

    pub(super) fn piksel(&self, x: usize, y: usize) -> &[u8] {
        assert!(x < self.szer && y < self.wys, "punkt {x},{y} poza obrazem");
        let od = y * self.krok() + 1 + x * self.bpp;
        &self.surowe[od..od + self.bpp]
    }

    pub(super) fn maska(&self) -> Vec<u8> {
        let (r, g, b) = KOLOR_MASKI_HASLA;
        let mut kolor = vec![r, g, b];
        if self.bpp == 4 {
            kolor.push(255);
        }
        kolor
    }
}

pub(super) fn obraz_z_odpowiedzi(w: &Value) -> Option<&str> {
    w["content"]
        .as_array()
        .unwrap()
        .iter()
        .find(|c| c["type"] == "image")
        .map(|c| c["data"].as_str().unwrap())
}

// Nowe konto dostaje losowe hasło zapisane w sejfie przed wpisaniem, w oba pola (hasło i powtórzenie), bez hasła
// w wyniku i dzienniku; kolejne logowanie bierze to samo hasło z sejfu.
chrome!(haslo_nowego_konta_z_sejfu_bez_wlasciciela, t, {
    let nr = t.otworz("https://sklep.jarvo.test/rejestracja.html");
    let k = t.mcp();
    let (_, calosc) = udane_kroki(
        &k,
        nr,
        json!([{"fill_password": {"login": "student@uczelnia.pl"}}, {"click": {"text": "Sign up"}}]),
    );
    let zapisany = wpis(&t.hasla, WPIS_SKLEPU);
    let haslo = zapisany["haslo"].as_str().unwrap();
    assert_eq!(haslo.chars().count(), 20);
    assert_eq!(zapisany["login"], "student@uczelnia.pl");
    assert!(haslo.chars().any(|c| c.is_ascii_digit()));
    assert!(haslo.chars().any(|c| c.is_ascii_uppercase()));
    assert!(haslo.chars().any(|c| c.is_ascii_lowercase()));
    assert!(calosc.contains("nowe, wygenerowane"), "{calosc}");
    assert!(calosc.contains("w 2 pola hasła"), "{calosc}");
    assert!(!calosc.contains(haslo));
    assert!(!dziennik(t.dziennik()).contains(haslo));
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    assert_eq!(t.js(nr, POLE_POWTORZ), haslo);
    assert_eq!(t.js(nr, WYNIK_STRONY), "Konto założone");

    t.js(nr, "document.forms[0].haslo.value = 'stare'");
    let w = kroki(&k, nr, json!([{"fill_password": {}}]));
    assert!(w.to_string().contains("z sejfu"), "{w}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    assert_eq!(w["structuredContent"]["steps"][0]["effect"], "confirmed", "{w}");
});

// Rejestracja wielokrokowa (najpierw e-mail, hasło dopiero na kroku 2) i ponowne logowanie tym samym hasłem z sejfu;
// hasła nie ma w wyniku, obserwacji, dzienniku ani metadanych podglądu.
chrome!(fill_password_wielokrokowa_i_logowanie_po_rejestracji, t, {
    let nr = t.otworz("https://sklep.jarvo.test/rejestracja_kroki.html");
    let k = t.mcp();
    // krok 1: pole hasła jest ukryte (display:none), więc nie ma czego wypełnić, a sejf zostaje pusty
    let w = kroki(&k, nr, json!([{"fill_password": {"login": "jan@firma.pl"}}]));
    odmowa_z_kodem(&w, "pola_hasla");
    let plik = t.hasla.join(WPIS_SKLEPU);
    assert!(!plik.exists());

    let w = k.narzedzie(
        "run_steps",
        json!({"window_id": nr, "observe": {"max_elements": 100}, "steps": [
            {"type_text": {"name": "E-mail", "text": "jan@firma.pl"}},
            {"click": {"text": "Dalej"}},
            {"wait_for": {"text": "Nowe hasło", "timeout_ms": 5000}},
            {"fill_password": {"login": "jan@firma.pl"}},
            {"click": {"text": "Utwórz konto"}},
        ]}),
    );
    let calosc = w.to_string();
    assert_eq!(w["isError"], json!(false), "{calosc}");
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let prawa = |p: &Path| fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(prawa(&plik), 0o600);
        assert_eq!(prawa(&t.hasla), 0o700);
    }
    assert_eq!(t.js(nr, WYNIK_STRONY), "Konto wielokrokowe założone");
    assert!(!calosc.contains(&haslo));
    assert!(!dziennik(t.dziennik()).contains(&haslo));
    assert!(!stan_bez_zrzutu(&k, nr).to_string().contains(&haslo));
    let mut klatka = t.st.podglad(None, 0.2, None, None, None).unwrap();
    if let Some(pola) = klatka.as_object_mut() {
        pola.remove("dane");
    }
    assert!(!klatka.to_string().contains(&haslo));

    // logowanie w tej samej domenie (pole z autofocus)
    let nr = t.otworz("https://sklep.jarvo.test/logowanie.html");
    let (w, calosc) = udane_kroki(&k, nr, json!([{"fill_password": {}}, {"click": {"text": "Sign in"}}]));
    assert!(calosc.contains("z sejfu"), "{calosc}");
    assert!(!calosc.contains(&haslo));
    assert_eq!(w["structuredContent"]["steps"][0]["effect"], "confirmed", "{w}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    assert_eq!(t.js(nr, WYNIK_STRONY), format!("Zalogowano ({})", haslo.len()));
});

// Pole hasła w ramce z innej domeny (OOPIF, jak widget logowania): hasło zapisane pod domeną strony głównej i wpisane
// w pole wewnątrz ramki, bez wycieku w wyniku ani dzienniku.
chrome!(fill_password_w_ramce_z_innej_domeny, t, {
    let nr = t.otworz("https://sklep.jarvo.test/haslo_w_ramce.html");
    let k = t.mcp();
    let (_, calosc) = udane_kroki(
        &k,
        nr,
        json!([
            {"wait_for": {"text": "Hasło w ramce", "timeout_ms": 8000}},
            {"fill_password": {"login": "ramka@uczelnia.pl"}},
            {"click": {"text": "Zatwierdź w ramce"}},
            {"wait_for": {"text": "Ramka przyjęła hasło", "timeout_ms": 5000}},
        ]),
    );
    assert!(t.hasla.join(WPIS_SKLEPU).is_file());
    assert!(!t.hasla.join("jarvo-platnosci.test.json").exists());
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    assert!(!calosc.contains(&haslo));
    assert!(!dziennik(t.dziennik()).contains(&haslo));
    let wynik = t.js(nr, WYNIK_STRONY);
    assert!(
        wynik
            .as_str()
            .unwrap()
            .contains(&format!("({} znaków)", haslo.chars().count())),
        "{wynik}"
    );
});

// Pole zasłonięte banerem daje element_przesloniety bez zapisu do sejfu; po zamknięciu banera hasło trafia wyłącznie
// w widoczne pole, z pominięciem ukrytych (display:none i 0x0 z opacity:0).
chrome!(fill_password_ukryte_i_zasloniete_pole, t, {
    let nr = t.otworz("https://sklep.jarvo.test/haslo_ukryte_zasloniete.html");
    let k = t.mcp();
    let w = kroki(&k, nr, json!([{"fill_password": {}}]));
    odmowa_z_kodem(&w, "element_przesloniety");
    assert!(!t.hasla.join(WPIS_SKLEPU).exists());

    let (_, calosc) = udane_kroki(
        &k,
        nr,
        json!([
            {"click": {"text": "Zamknij baner"}},
            {"fill_password": {"login": "baner@firma.pl"}},
            {"click": {"text": "Zaloguj"}},
        ]),
    );
    assert!(calosc.contains("w 1 pole hasła"), "{calosc}");
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    assert!(!calosc.contains(&haslo));
    assert_eq!(t.js(nr, "document.forms[0].widoczne.value"), haslo);
    assert_eq!(t.js(nr, "document.forms[0].ukryte_css.value"), "");
    assert_eq!(t.js(nr, "document.forms[0].ukryte_zero.value"), "");
    assert_eq!(t.js(nr, WYNIK_STRONY), "Wpisano tylko widoczne");
});

// Formularz zmiany hasła (obecne obok nowego i powtórzenia): odmowa zmiana_hasla, nic nie wpisane, sejf nietknięty.
chrome!(fill_password_zmiana_hasla_odmawia_ze_starym_obok_nowego, t, {
    let istniejacy = json!({"haslo": "StareHaslo123!xyz987", "login": "jan@firma.pl", "domena": "sklep.jarvo.test"});
    fs::write(t.hasla.join(WPIS_SKLEPU), istniejacy.to_string()).unwrap();
    let nr = t.otworz("https://sklep.jarvo.test/zmiana_hasla.html");
    let k = t.mcp();
    let w = kroki(&k, nr, json!([{"fill_password": {}}]));
    odmowa_z_kodem(&w, "zmiana_hasla");
    for pole in ["stare", "nowe", "powtorz"] {
        assert_eq!(t.js(nr, &format!("document.forms[0].{pole}.value")), "", "{pole}");
    }
    assert_eq!(wpis(&t.hasla, WPIS_SKLEPU), istniejacy);
});

// Rejestracja na subdomenie: domena główna i inna subdomena biorą to samo hasło, ale dopiero po podaniu loginu.
chrome!(fill_password_z_subdomeny_na_domenie_glownej_i_innej_subdomenie, t, {
    let k = t.mcp();
    let nr = t.otworz("https://accounts.jarvo.test/rejestracja.html");
    udane_kroki(
        &k,
        nr,
        json!([{"fill_password": {"login": "sub@firma.pl"}}, {"click": {"text": "Sign up"}}]),
    );
    let haslo = haslo_wpisu(&t.hasla, "accounts.jarvo.test.json");

    let nr = t.otworz("https://jarvo.test/logowanie.html");
    let bez_loginu = kroki(&k, nr, json!([{"fill_password": {}}]));
    assert_eq!(bez_loginu["isError"], json!(true), "{bez_loginu}");
    assert_eq!(t.js(nr, POLE_HASLO), "");
    let (_, calosc) = udane_kroki(&k, nr, json!([{"fill_password": {"login": "sub@firma.pl"}}]));
    assert!(calosc.contains("z sejfu"), "{calosc}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);

    let nr = t.otworz("https://app.jarvo.test/logowanie.html");
    let (_, calosc) = udane_kroki(&k, nr, json!([{"fill_password": {"login": "sub@firma.pl"}}]));
    assert!(calosc.contains("z sejfu"), "{calosc}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
});

// Kierunek odwrotny: rejestracja na domenie głównej, logowanie na subdomenie.
chrome!(fill_password_z_domeny_glownej_na_subdomenie, t, {
    let k = t.mcp();
    let nr = t.otworz("https://jarvo.test/rejestracja.html");
    udane_kroki(&k, nr, json!([{"fill_password": {"login": "a@b.pl"}}]));
    let haslo = haslo_wpisu(&t.hasla, "jarvo.test.json");

    let nr = t.otworz("https://accounts.jarvo.test/logowanie.html");
    let (_, calosc) = udane_kroki(&k, nr, json!([{"fill_password": {"login": "a@b.pl"}}]));
    assert!(calosc.contains("z sejfu"), "{calosc}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
});

// Strona z maxlength=16 dostaje 16-znakowe hasło, bez cichego obcięcia względem sejfu.
chrome!(fill_password_dlugosc_wedlug_maxlength, t, {
    let nr = t.otworz("https://sklep.jarvo.test/haslo_wymagania.html");
    udane_kroki(
        &t.mcp(),
        nr,
        json!([{"fill_password": {"login": "wym@firma.pl"}}, {"click": {"text": "Zarejestruj"}}]),
    );
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    assert_eq!(haslo.chars().count(), 16);
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    assert_eq!(t.js(nr, WYNIK_STRONY), "Wymagania spełnione (16)");
});

// Strona z pattern tylko alfanumerycznym dostaje hasło bez znaków specjalnych.
chrome!(fill_password_znaki_wedlug_pattern, t, {
    let nr = t.otworz("https://sklep.jarvo.test/haslo_wymagania_alnum.html");
    udane_kroki(
        &t.mcp(),
        nr,
        json!([{"fill_password": {"login": "alnum@firma.pl"}}, {"click": {"text": "Utwórz"}}]),
    );
    let haslo = haslo_wpisu(&t.hasla, WPIS_SKLEPU);
    assert_eq!(haslo.chars().count(), 14);
    assert!(haslo.chars().all(|c| c.is_ascii_alphanumeric()), "{haslo}");
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
    assert_eq!(t.js(nr, WYNIK_STRONY), "Alfanumeryczne ok (14)");
});

chrome!(haslo_z_sejfu_rozne_konta_i_brak_loginu, t, {
    let (a, _, _) = z_sejfu(&t.st, "firma.test", "a@firma.test").unwrap();
    let (b, nowe_b, _) = z_sejfu(&t.st, "firma.test", "b@firma.test").unwrap();
    let (c, nowe_c, _) = z_sejfu(&t.st, "login.firma.test", "c@firma.test").unwrap();
    assert!(nowe_b && nowe_c);
    assert_eq!(HashSet::from([&a, &b, &c]).len(), 3);
    for domena in ["firma.test", "login.firma.test", "app.firma.test"] {
        for (login, haslo) in [("a@firma.test", &a), ("b@firma.test", &b), ("c@firma.test", &c)] {
            let (odczytane, nowe, _) = z_sejfu(&t.st, domena, login).unwrap();
            assert_eq!((&odczytane, nowe), (haslo, false), "{login} w {domena}");
        }
        let blad = z_sejfu(&t.st, domena, "").unwrap_err();
        assert!(blad.tekst.contains("niejednoznaczne"), "{domena}: {blad:?}");
    }
    let blad = z_sejfu(&t.st, "firma.test", &"a".repeat(201)).unwrap_err();
    assert!(blad.tekst.contains("pełny login"), "{blad:?}");

    let (anonim, _, _) = z_sejfu(&t.st, "inna.test", "").unwrap();
    let (nazwany, nowy, _) = z_sejfu(&t.st, "inna.test", "jan").unwrap();
    assert!(nowy);
    assert_ne!(anonim, nazwany);

    // wielkość liter w loginie bez znaczenia; to samo konto na innej subdomenie nie dostaje nowego hasła
    let (odczytane, nowe, _) = z_sejfu(&t.st, "firma.test", "A@Firma.Test").unwrap();
    assert_eq!((&odczytane, nowe), (&a, false));
    assert_eq!(z_sejfu(&t.st, "app.firma.test", "a@firma.test").unwrap().0, a);

    // to samo konto zapisane na kilku subdomenach: wygrywa wpis domeny strony
    Sterownik::zapisz_haslo(
        &t.hasla.join("app.firma.test.json"),
        &json!({"haslo": "inne-haslo-app", "login": "a@firma.test", "domena": "app.firma.test"}),
        "",
    )
    .unwrap();
    let (odczytane, nowe, _) = z_sejfu(&t.st, "app.firma.test", "a@firma.test").unwrap();
    assert_eq!((odczytane.as_str(), nowe), ("inne-haslo-app", false));
});

// Dwa zadania naraz dla tej samej domeny dostają jedno hasło, wspólne hostingi nie dzielą haseł, a nieczytelny wpis
// daje błąd bez nadpisania pliku.
chrome!(haslo_z_sejfu_wyscig_wspolne_hostingi_i_nieczytelny_wpis, t, {
    let st: &Sterownik = &t.st;
    let bariera = Barrier::new(2);
    let zadanie = || {
        bariera.wait();
        z_sejfu(st, "wyscig.example", "r@firma.pl").unwrap()
    };
    let (pierwszy, drugi) = thread::scope(|s| {
        let (w1, w2) = (s.spawn(zadanie), s.spawn(zadanie));
        (w1.join().unwrap(), w2.join().unwrap())
    });
    assert_eq!(pierwszy.0, drugi.0);
    assert_ne!(pierwszy.1, drugi.1, "dokładnie jedno zadanie tworzy hasło");
    assert_eq!(haslo_wpisu(&t.hasla, "wyscig.example.json"), pierwszy.0);

    let (a, _, _) = z_sejfu(st, "projekt-a.github.io", "").unwrap();
    let (b, nowe_b, _) = z_sejfu(st, "projekt-b.github.io", "").unwrap();
    assert!(nowe_b);
    assert_ne!(a, b);

    for (domena, tresc) in [
        ("uszkodzona.example", "{nie-json"),
        ("pusta.example", r#"{"login": "a@b.pl"}"#),
    ] {
        let plik = t.hasla.join(format!("{domena}.json"));
        fs::write(&plik, tresc).unwrap();
        assert_eq!(z_sejfu(st, domena, "").unwrap_err().kod, "haslo", "{domena}");
        assert_eq!(fs::read_to_string(&plik).unwrap(), tresc, "{domena}");
    }
});

/// Domena bez przejścia ścieżką, nazw urządzeń Windows i schematów spoza http(s). Bez przeglądarki.
#[test]
fn domena_hasla_odrzuca_sciezki_urzadzenia_i_obce_schematy() {
    for zly in [
        "file://sklep.example/a",
        "ftp://sklep.example/a",
        "javascript:alert(1)",
        "about:blank",
        "https://a..b/x",
        "https://../etc/passwd",
        "https://con/login",
        "https://nul/login",
    ] {
        assert_eq!(Sterownik::domena_hasla(zly), None, "{zly}");
    }
    assert_eq!(
        Sterownik::domena_hasla("https://www.ElevenLabs.io:443/sign-up?a=1").as_deref(),
        Some("elevenlabs.io")
    );
}

// Po „pokaż hasło” pole hasła staje się zwykłym polem tekstowym: wartość z sejfu jest w migawce ukryta.
chrome!(haslo_nie_wychodzi_w_migawce_po_pokaz_haslo, t, {
    let (nr, k, haslo) = rejestracja_z_haslem(&t, "student@uczelnia.pl");
    t.js(
        nr,
        "document.forms[0].haslo.type = 'text'; document.forms[0].powtorz.type = 'text'",
    );
    let migawka = k.narzedzie("get_window_state", json!({"window_id": nr})).to_string();
    assert!(!migawka.contains(&haslo));
    assert_eq!(t.js(nr, POLE_HASLO), haslo);
});

// Etykieta z 290 znaków zakończona hasłem jest maskowana przed obcięciem do 300, więc nie zostaje początek hasła.
chrome!(haslo_w_dlugiej_etykiecie_maskowane_przed_obcieciem, t, {
    let (nr, k, haslo) = rejestracja_z_haslem(&t, "dluga@uczelnia.pl");
    t.js(
        nr,
        "var b=document.createElement('button'); b.textContent='x'.repeat(290)+document.forms[0].haslo.value;\
         document.body.appendChild(b)",
    );
    let migawka = stan_bez_zrzutu(&k, nr).to_string();
    assert!(migawka.contains(&"x".repeat(290)), "brak przycisku w migawce");
    assert!(!migawka.contains(&haslo[..8]));
});

// Hasło zamaskowane w tytule, adresie (także zakodowane), pasku, list_windows, paragonie, run_steps i dialogu.
chrome!(haslo_nie_wychodzi_tytulem_adresem_dialogiem_i_paczka, t, {
    let (nr, k, haslo) = rejestracja_z_haslem(&t, "drogi@uczelnia.pl");
    t.js(
        nr,
        r"(() => {
            const h = document.forms[0].haslo.value;
            document.title = 'Konto ' + h;
            history.replaceState(null, '', '/rejestracja.html?h=' + encodeURIComponent(h) + '#' + h);
            const b = document.createElement('button');
            b.id = 'btn-hash';
            b.type = 'button';
            b.textContent = 'Przejdz dalej';
            b.onclick = () => { location.hash = 'nowy=' + encodeURIComponent(h); };
            document.body.appendChild(b);
            const a = document.createElement('button');
            a.id = 'btn-alert';
            a.type = 'button';
            a.textContent = 'Pokaz komunikat';
            a.onclick = () => { setTimeout(() => alert('Haslo: ' + h), 0); };
            document.body.appendChild(a);
        })()",
    );
    assert_eq!(t.js(nr, "document.title"), format!("Konto {haslo}"));
    let stan = stan_bez_zrzutu(&k, nr);
    let okna = k.narzedzie("list_windows", json!({}));
    let paczka = k.narzedzie(
        "run_steps",
        json!({
            "window_id": nr,
            "steps": [{"click": {"text": "Przejdz dalej"}}],
            "observe": {"include_screenshot": false},
        }),
    );
    let hash = t.js(nr, "location.hash");
    assert!(hash.as_str().unwrap().starts_with("#nowy="), "przycisk nie zadziałał");

    kroki(&k, nr, json!([{"click": {"text": "Pokaz komunikat"}}]));
    czekaj(5.0, || t.okno(nr).stan().dialog.is_some());
    let dialog = stan_bez_zrzutu(&k, nr);
    assert_eq!(dialog["structuredContent"]["dialog"]["type"], "alert");
    kroki(&k, nr, json!([{"click": {"text": "OK"}}]));

    let warianty = [haslo.clone(), zakoduj(&haslo, ""), zakoduj(&haslo, "-_.!~*'()")];
    for (nazwa, odp) in [
        ("get_window_state", stan),
        ("list_windows", okna),
        ("run_steps", paczka),
        ("dialog", dialog),
    ] {
        let tekst = odp.to_string();
        for wariant in &warianty {
            assert!(!tekst.contains(wariant), "hasło wyciekło w {nazwa}");
        }
    }
});

// Kliknięcie przycisku z hasłem w etykiecie nie zapisuje hasła w dzienniku decyzji (także po obcięciu etykiety),
// a wrażliwy przycisk z hasłem w etykiecie nadal zatrzymują zasady.
chrome!(haslo_nie_trafia_do_dziennika_decyzji, t, {
    let (nr, k, haslo) = rejestracja_z_haslem(&t, "dziennik@uczelnia.pl");
    t.js(
        nr,
        r"(() => {
            const h = document.forms[0].haslo.value;
            const b1 = document.createElement('button');
            b1.type = 'button';
            b1.textContent = 'Kontynuuj '.repeat(5) + h;
            document.body.appendChild(b1);
            const b2 = document.createElement('button');
            b2.type = 'button';
            b2.textContent = 'Zapłać ' + h;
            document.body.appendChild(b2);
        })()",
    );
    let migawka = stan_bez_zrzutu(&k, nr);
    let sc = &migawka["structuredContent"];
    let token = |poczatek: &str| {
        let el = sc["elements"]
            .as_array()
            .unwrap()
            .iter()
            .find(|e| e["role"] == "push button" && e["label"].as_str().is_some_and(|l| l.starts_with(poczatek)))
            .unwrap_or_else(|| panic!("brak przycisku {poczatek}"));
        format!("{}:{}", sc["snapshot_id"].as_str().unwrap(), el["element_index"])
    };
    let zwykly = k.narzedzie("click", json!({"window_id": nr, "element_token": token("Kontynuuj")}));
    assert_eq!(zwykly["isError"], json!(false), "{zwykly}");
    let wrazliwy = k.narzedzie("click", json!({"window_id": nr, "element_token": token("Zapłać")}));
    assert_eq!(wrazliwy["isError"], json!(true), "{wrazliwy}");
    assert_eq!(wrazliwy["structuredContent"]["rule"], "przycisk_wrazliwy", "{wrazliwy}");
    assert!(!wrazliwy.to_string().contains(&haslo));

    // osiem pierwszych znaków obejmuje też całe hasło
    assert!(!dziennik(t.dziennik()).contains(&haslo[..8]));
    let plik = fs::read_to_string(t.dane.join("dziennik.jsonl")).unwrap();
    assert!(
        plik.contains("przycisk_wrazliwy"),
        "dziennik bez oceny kliknięcia: {plik}"
    );
    assert!(!plik.contains(&haslo[..8]));
});

// Po „pokaż hasło” prostokąt pola z hasłem z sejfu jest na zrzucie zamazany jednolitym kolorem (reszta obrazu bez
// zmian), a gdy prostokąta nie da się ustalić, odpowiedź nie zawiera obrazu.
chrome!(zrzut_ekranu_zamazuje_ujawnione_haslo, t, {
    let (nr, k, _) = rejestracja_z_haslem(&t, "zrzut@uczelnia.pl");
    let zrzut = || k.narzedzie("get_window_state", json!({"window_id": nr, "include_screenshot": true}));
    // type=password: zwykły zrzut
    let przed = zrzut();
    let obraz_przed = obraz_z_odpowiedzi(&przed).expect("zrzut przed pokazaniem hasła");

    t.js(
        nr,
        "document.forms[0].haslo.type = 'text'; document.forms[0].powtorz.type = 'text'",
    );
    let pole = t.js(
        nr,
        "(() => { const r = document.forms[0].haslo.getBoundingClientRect();\
         return [r.left, r.top, r.width, r.height]; })()",
    );
    let [x, y, w, h] = [0usize, 1, 2, 3].map(|i| pole[i].as_f64().unwrap());
    let po = zrzut();
    let obraz_po = obraz_z_odpowiedzi(&po).expect("zrzut po pokazaniu hasła");
    assert_ne!(obraz_po, obraz_przed);
    let skala = po["structuredContent"]["screenshot_scale"].as_f64().unwrap();
    let px = Obraz::z_base64(obraz_po);
    let maska = px.maska();
    // rzutowanie na usize obcina ujemne do zera
    let (x0, x1) = (((x + 2.0) * skala) as usize, ((x + w - 2.0) * skala) as usize);
    let (y0, y1) = (((y + 2.0) * skala) as usize, ((y + h - 2.0) * skala) as usize);
    let (x1, y1) = (x1.min(px.szer), y1.min(px.wys));
    assert!(x0 < x1 && y0 < y1, "pole hasła poza zrzutem: {pole}");
    for wiersz in y0..y1 {
        for kolumna in x0..x1 {
            assert_eq!(px.piksel(kolumna, wiersz), maska, "piksel {kolumna},{wiersz}");
        }
    }
    assert_ne!(px.piksel(1, 1), maska, "tło strony nie jest zamazane");

    let pulpit = k.narzedzie("get_desktop_state", json!({"window_id": nr}));
    let px = Obraz::z_base64(obraz_z_odpowiedzi(&pulpit).expect("zrzut get_desktop_state"));
    let srodek = (((x + w / 2.0) * skala) as usize, ((y + h / 2.0) * skala) as usize);
    assert_eq!(px.piksel(srodek.0, srodek.1), px.maska());

    // jawne hasło w polu o zerowym prostokącie: nie wiadomo, co zamazać
    t.js(
        nr,
        "document.forms[0].haslo.style.transform='scale(0)';\
         document.forms[0].powtorz.style.transform='scale(0)'; true",
    );
    let bez_obrazu = zrzut();
    assert_eq!(obraz_z_odpowiedzi(&bez_obrazu), None);
    assert_eq!(bez_obrazu["structuredContent"]["screenshot_error"], POWOD_ZRZUTU_HASLA);
    assert!(
        bez_obrazu["content"][0]["text"]
            .as_str()
            .unwrap()
            .contains(POWOD_ZRZUTU_HASLA)
    );
});
