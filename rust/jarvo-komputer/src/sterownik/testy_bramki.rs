//! Hasła i karty z sejfu nie wychodzą ze sterownika do modelu: w tekście, w adresach i na zrzutach.
//! Przeglądarkę udaje ten sam program testów uruchomiony jako proces potomny (`atrapa_cdp`).

use super::*;

use std::fs::File;
use std::io::{BufRead, BufReader, Read, Write};

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use flate2::Compression;
use flate2::read::ZlibDecoder;
use flate2::write::ZlibEncoder;

const HASLO: &str = "Ab1!Cd2@Ef3#Gh4$Ij5%";
const HASLO_W_ADRESIE: &str = "Ab1%21Cd2%40Ef3%23Gh4%24Ij5%25";

const ATRAPA: &str = "sterownik::testy_bramki::atrapa_cdp";
const ODPOWIEDZI_ENV: &str = "JARVO_TEST_ATRAPA_CDP";

/// Przeglądarka, która na każdą metodę CDP daje stałą odpowiedź z mapy, a na inne pusty wynik. `opoznienie_ms`: po ilu ms
/// odpowiada dana metoda.
struct Atrapa {
    przegladarka: Arc<Przegladarka>,
    #[cfg(windows)]
    _katalog: jarvo_fundament::testowe::Katalog,
}

impl Atrapa {
    fn nowa(odpowiedzi: &Value) -> Self {
        let exe = std::env::current_exe().unwrap();
        let mut env: Vec<(String, String)> = std::env::vars().collect();
        env.push((ODPOWIEDZI_ENV.to_owned(), odpowiedzi.to_string()));
        let przegladarka = Arc::new(Przegladarka::new());
        #[cfg(unix)]
        {
            let argumenty = ["--ignored", "--exact", ATRAPA].map(str::to_owned);
            przegladarka
                .start(exe.to_str().unwrap(), &argumenty, &[], &env, None, &mut || Ok(()))
                .unwrap();
            Self { przegladarka }
        }
        // Windows podaje uchwyty potoków w argumencie, którego program testów nie zna: plik .cmd przenosi go za `--`.
        #[cfg(windows)]
        {
            let katalog = jarvo_fundament::testowe::Katalog::nowy();
            let cmd = katalog.sciezka().join("atrapa.cmd");
            let tresc = format!("@\"{}\" --ignored --exact {ATRAPA} -- %*\r\n", exe.display());
            std::fs::write(&cmd, tresc).unwrap();
            przegladarka
                .start(cmd.to_str().unwrap(), &[], &[], &env, None, &mut || Ok(()))
                .unwrap();
            Self {
                przegladarka,
                _katalog: katalog,
            }
        }
    }
}

impl Drop for Atrapa {
    fn drop(&mut self) {
        let _ = self.przegladarka.zamknij(5.0, &mut || Ok(()));
    }
}

#[cfg(unix)]
fn potoki() -> (File, File) {
    use std::os::fd::FromRawFd;
    // SAFETY: `Przegladarka::start` daje procesowi potomnemu potoki CDP na deskryptorach 3 i 4, nikt inny ich nie ma.
    unsafe { (File::from_raw_fd(3), File::from_raw_fd(4)) }
}

#[cfg(windows)]
fn potoki() -> (File, File) {
    use std::os::windows::io::{FromRawHandle, RawHandle};
    let uchwyty = std::env::args()
        .find_map(|a| a.strip_prefix("--remote-debugging-io-pipes=").map(str::to_owned))
        .unwrap();
    let (czyt, pisz) = uchwyty.split_once(',').unwrap();
    let uchwyt = |s: &str| s.parse::<usize>().unwrap() as RawHandle;
    // SAFETY: uchwyty odziedziczone po `Przegladarka::start`, w tym procesie nikt inny ich nie używa.
    unsafe { (File::from_raw_handle(uchwyt(czyt)), File::from_raw_handle(uchwyt(pisz))) }
}

#[test]
#[ignore = "proces potomny testów sterownika: atrapa przeglądarki"]
fn atrapa_cdp() {
    let Ok(odpowiedzi) = std::env::var(ODPOWIEDZI_ENV) else {
        return;
    };
    let odpowiedzi: Value = serde_json::from_str(&odpowiedzi).unwrap();
    let (czyt, mut pisz) = potoki();
    for wiadomosc in BufReader::new(czyt).split(0) {
        let wiadomosc: Value = serde_json::from_slice(&wiadomosc.unwrap()).unwrap();
        let metoda = wiadomosc["method"].as_str().unwrap();
        if let Some(ms) = odpowiedzi["opoznienie_ms"][metoda].as_u64() {
            std::thread::sleep(Duration::from_millis(ms));
        }
        let wynik = odpowiedzi.get(metoda).cloned().unwrap_or_else(|| json!({}));
        let mut odpowiedz = json!({"id": wiadomosc["id"], "result": wynik}).to_string().into_bytes();
        odpowiedz.push(0);
        pisz.write_all(&odpowiedz).unwrap();
        if metoda == "Browser.close" {
            break;
        }
    }
}

/// Sterownik po wpisaniu haseł i kart z sejfu, z jedną aktywną kartą przeglądarki.
fn sterownik(przegladarka: Arc<Przegladarka>, hasla: &[&str], karty: &[&str], okno: &Okno) -> Arc<Sterownik> {
    let pobrane = std::env::temp_dir().join("jarvo-test-bramki");
    let st = Sterownik::nowy(przegladarka, pobrane, true, None, None, None, None, None);
    {
        let mut maski = zamek(&st.maski);
        for haslo in hasla {
            maski.dodaj(haslo, UKRYTE_HASLO);
        }
        for karta in karty {
            maski.dodaj(karta, UKRYTA_KARTA);
        }
    }
    {
        let mut stan = st.stan();
        stan.okna.insert(okno.nr, okno.clone());
        stan.aktywne = Some(okno.nr);
    }
    st
}

fn bez_przegladarki() -> Arc<Przegladarka> {
    Arc::new(Przegladarka::new())
}

fn wywolaj(st: &Sterownik, nazwa: &str, args: Value) -> Value {
    st.wywolaj(nazwa, &args, &mut json!({}), None, None)
}

/// Ani hasła, ani jego początku, ani postaci z adresu.
fn bez_sladu_hasla(tekst: &str) {
    for slad in [HASLO, &HASLO[..8], HASLO_W_ADRESIE] {
        assert!(!tekst.contains(slad), "{slad}: {tekst}");
    }
}

#[test]
fn numery_kart_i_wpisane_dane_sa_ukryte_w_kazdym_zapisie() {
    // 12.12 przegląd: pole bez etykiety karty nie wyda wpisanych wartości ani numeru z sumą Luhna
    assert_eq!(
        bez_numeru_karty("Karta 4242 4242 4242 4242, zamówienie 1234567890123"),
        format!("Karta {UKRYTA_KARTA}, zamówienie 1234567890123")
    );
    let st = sterownik(
        bez_przegladarki(),
        &["dH=gb+nH##qJ"],
        &["4242424242424242", "1231", "091"],
        &Okno::nowy(1, "t1", "s1"),
    );
    for (wartosc, widac) in [
        ("091", UKRYTA_KARTA),
        ("12/31", UKRYTA_KARTA),
        ("4242-4242-4242-4242", UKRYTA_KARTA),
        ("2 szt.", "2 szt."),
        // 13.12: hasło jest ukryte także w polu, które strona zmieniła na zwykły tekst
        ("dH=gb+nH##qJ", UKRYTE_HASLO),
    ] {
        assert_eq!(st.bez_karty(wartosc), widac, "{wartosc}");
    }
    assert_eq!(st.bez_hasla("Hasło: dH=gb+nH##qJ"), format!("Hasło: {UKRYTE_HASLO}"));
}

/// CVC i data ważności to trzy albo cztery cyfry: ceny, adresy, daty i numery elementów, które je zawierają, zostają
/// czytelne, a sama wartość pola i napis, który ją nazywa, dalej są ukryte.
#[test]
fn krotkie_dane_karty_nie_psuja_cen_dat_i_adresow() {
    let st = sterownik(
        bez_przegladarki(),
        &[],
        &["4242424242424242", "05/27", "123"],
        &Okno::nowy(1, "t1", "s1"),
    );
    for zwykly in [
        "Razem 123,00 zł",
        "https://sklep.test/order/12345?str=123",
        "- [123] push button „Dalej”",
        "entry „CVC”\n- [123] push button „Dalej”",
        "Zamówienie z 2026-05-27",
        "Wizyta 05/27, pokój 123",
        "Ekspres 123 zł, express 123 zł",
        "ważne do 05/27/2026",
        "Kod CVC to 3 cyfry",
        "exp 1234",
    ] {
        assert_eq!(st.bez_hasla(zwykly), zwykly);
        assert_eq!(st.bez_karty(zwykly), zwykly);
    }
    for (tekst, ukryty) in [
        ("CVC: 123.", "CVC: ••."),
        (
            "entry „Kod bezpieczeństwa” = „123”",
            "entry „Kod bezpieczeństwa” = „••”",
        ),
        ("Ważna do 05 / 27, CVV 123", "Ważna do ••, CVV ••"),
        (
            "https://sklep.test/p?exp_date=05%2F27&cvc=123&id=123",
            "https://sklep.test/p?exp_date=••&cvc=••&id=123",
        ),
        ("Karta 4242 4242 4242 4242, exp 0527", "Karta ••, exp ••"),
    ] {
        assert_eq!(st.bez_hasla(tekst), ukryty.replace("••", UKRYTA_KARTA), "{tekst}");
    }
    for pole in ["123", " 123 ", "05/27", "05 / 27", "0527"] {
        assert_eq!(st.bez_karty(pole), UKRYTA_KARTA, "{pole}");
    }
}

#[test]
fn dluzsze_haslo_jest_maskowane_przed_krotszym() {
    // krótsze hasło wpisane wcześniej jest początkiem dłuższego
    let st = sterownik(
        bez_przegladarki(),
        &["tajneHaslo", "tajneHasloDluzsze99!"],
        &[],
        &Okno::nowy(1, "t1", "s1"),
    );
    assert_eq!(
        st.bez_hasla("Hasło: tajneHasloDluzsze99!"),
        format!("Hasło: {UKRYTE_HASLO}")
    );
}

#[test]
fn etykieta_jest_maskowana_przed_obcieciem() {
    // 290 znaków i hasło: obcięcie do 300 znaków przed maską zostawiłoby początek hasła
    let okno = Okno::nowy(1, "t1", "s1");
    {
        let mut d = okno.stan();
        d.url = "https://sklep.jarvo.test/".to_owned();
        d.tytul = "Sklep".to_owned();
        d.zmierzone = true;
    }
    let poczatek = "a".repeat(290);
    let atrapa = Atrapa::nowa(&json!({
        "Page.getFrameTree": {"frameTree": {"frame": {"id": "f1"}}},
        "DOMSnapshot.captureSnapshot": {"strings": [], "documents": []},
        "Accessibility.getFullAXTree": {"nodes": [
            {"nodeId": "1", "role": {"value": "RootWebArea"}, "name": {"value": "Sklep"}, "childIds": ["2"]},
            {"nodeId": "2", "parentId": "1", "backendDOMNodeId": 2, "role": {"value": "button"},
             "name": {"value": format!("{poczatek}{HASLO}")}}
        ]}
    }));
    let st = sterownik(Arc::clone(&atrapa.przegladarka), &[HASLO], &[], &okno);
    let (elementy, _, _) = st.elementy(&okno, true).unwrap();
    let przycisk = elementy.iter().find(|e| e["role"] == "push button").unwrap();
    let etykieta = przycisk["label"].as_str().unwrap();
    assert!(etykieta.starts_with(&poczatek), "{etykieta}");
    bez_sladu_hasla(etykieta);
}

/// Karta, której tytuł i adres zawierają hasło z sejfu, wprost i w zapisie adresu.
fn okno_z_haslem() -> Okno {
    let okno = Okno::nowy(1, "t1", "s1");
    {
        let mut d = okno.stan();
        d.tytul = format!("Panel {HASLO}");
        d.url = format!(
            "https://sklep.jarvo.test/{}?h={HASLO}&e={HASLO_W_ADRESIE}",
            "p".repeat(165)
        );
        d.zmierzone = true;
        d.stan = Some(json!({
            "klucze": {}, "url": "https://sklep.jarvo.test/", "przewiniecie": [0, 0], "fokus": null, "wiersze": {}
        }));
        d.przed = json!({"okna": 1, "pobrania": 0});
    }
    okno
}

#[test]
fn haslo_jest_ukryte_w_pasku_dialogu_i_liscie_okien() {
    let okno = okno_z_haslem();
    let st = sterownik(bez_przegladarki(), &[HASLO], &[], &okno);

    let pasek = st.element_paska(&okno);
    let adres = pasek["value"].as_str().unwrap();
    assert!(adres.starts_with("https://sklep.jarvo.test/ppp"), "{adres}");
    bez_sladu_hasla(adres);

    let okna = wywolaj(&st, "list_windows", json!({}));
    assert_eq!(
        okna["structuredContent"]["windows"][0]["title"],
        format!("Panel {UKRYTE_HASLO}")
    );
    bez_sladu_hasla(&okna.to_string());

    okno.stan().dialog = Some(json!({
        "typ": "prompt", "wiadomosc": format!("{}{HASLO}", "d".repeat(290)), "domyslny": HASLO, "tekst": null
    }));
    let dialog = wywolaj(
        &st,
        "get_window_state",
        json!({"window_id": 1, "include_screenshot": false}),
    );
    let elementy = dialog["structuredContent"]["elements"].as_array().unwrap();
    let pole = elementy.iter().find(|e| e["role"] == "entry").unwrap();
    assert_eq!(pole["value"], UKRYTE_HASLO);
    bez_sladu_hasla(&dialog.to_string());
}

#[test]
fn haslo_jest_ukryte_w_paragonie() {
    let okno = okno_z_haslem();
    let nowy_adres = format!("https://sklep.jarvo.test/{}?p={HASLO}", "a".repeat(150));
    let atrapa = Atrapa::nowa(&json!({
        "Page.getFrameTree": {"frameTree": {"frame": {"id": "f1"}}},
        "Page.createIsolatedWorld": {"executionContextId": 1},
        "Runtime.evaluate": {"result": {"value": ["Sklep", nowy_adres]}},
        "DOMSnapshot.captureSnapshot": {"strings": [], "documents": []},
        "Accessibility.getFullAXTree": {"nodes": []}
    }));
    let st = sterownik(Arc::clone(&atrapa.przegladarka), &[HASLO], &[], &okno);
    let (_, paragon) = st.paragon(&okno, "klik");
    assert!(paragon.contains("adres: sklep.jarvo.test/aaa"), "{paragon}");
    bez_sladu_hasla(&paragon);
}

#[test]
fn haslo_jest_ukryte_w_wyniku_paczki_krokow() {
    let st = sterownik(bez_przegladarki(), &[HASLO], &[], &okno_z_haslem());
    let mut wywolane = Vec::new();
    let mut wykonaj = |nazwa: &str, _args: Value| -> Value {
        wywolane.push(nazwa.to_owned());
        if nazwa == "get_window_state" {
            return json!({
                "content": [{"type": "text", "text": format!("okno 1 {HASLO}")}],
                "structuredContent": {"snapshot_id": "s1", "window_id": 1, "title": format!("T {HASLO}"),
                                      "url": format!("https://sklep.jarvo.test/?x={HASLO}"), "elements": []},
                "isError": false
            });
        }
        blad("blad_kroku", format!("nie udało się przy {HASLO}"), json!({}))
    };
    let args = json!({
        "window_id": 1, "steps": [{"click": {"element_index": 1}}], "observe": {"include_screenshot": false}
    });
    let wynik = st.wywolaj("run_steps", &args, &mut json!({}), Some(&mut wykonaj), None);
    assert_eq!(wywolane, ["click", "get_window_state"]);
    let sc = &wynik["structuredContent"];
    assert_eq!(sc["steps"][0]["message"], format!("nie udało się przy {UKRYTE_HASLO}"));
    assert_eq!(sc["observation"]["title"], format!("T {UKRYTE_HASLO}"));
    bez_sladu_hasla(&wynik.to_string());
}

/// Karta zadania `wl` (albo wolna, gdy `wl` to `None`) po zadaniu `byly`.
fn karta_zadania(st: &Sterownik, nr: u64, wl: Option<&str>, byly: &str, zwolniona: f64) -> Okno {
    let okno = Okno::nowy(nr, format!("t{nr}"), format!("s{nr}"));
    {
        let mut d = okno.stan();
        d.url = format!("https://sklep.jarvo.test/{byly}?saldo=1");
        d.gotowe = true;
        d.okno_przegl = Some(nr as i64);
        d.wlasciciel = wl.map(str::to_owned);
        d.byly = Some(byly.to_owned());
        d.zwolniona = zwolniona;
    }
    st.stan().okna.insert(nr, okno.clone());
    okno
}

#[test]
fn czekanie_w_kroku_paczki_nie_czyta_karty_innego_zadania() {
    let st = sterownik(bez_przegladarki(), &[], &[], &Okno::nowy(1, "t1", "s1"));
    karta_zadania(&st, 1, Some("bank"), "bank", 0.0);
    karta_zadania(&st, 2, Some("sklep"), "sklep", 0.0);
    let paczka = |krok: Value| {
        let mut wykonaj =
            |_: &str, _: Value| json!({"content": [], "structuredContent": {"ok": true}, "isError": false});
        let args = json!({"window_id": 2, "steps": [krok]});
        st.wywolaj("run_steps", &args, &mut json!({}), Some(&mut wykonaj), Some("sklep"))
    };
    let w = paczka(
        json!({"click": {"window_id": 1, "element_index": 1}, "wait_for": {"url": "__proba__", "timeout_ms": 0}}),
    );
    let r = &w["structuredContent"]["steps"][0];
    assert_eq!(
        (&r["code"], &r["next_step"]),
        (&json!("cudze_okno"), &json!("fresh_state")),
        "{w}"
    );
    assert!(!w.to_string().contains("saldo"), "adres cudzej karty: {w}");
    let w = paczka(json!({"click": {"element_index": 1}, "wait_for": {"url": "sklep.jarvo.test", "timeout_ms": 0}}));
    let r = &w["structuredContent"]["steps"][0];
    assert_eq!((&r["ok"], &r["wait_for"]["met"]), (&json!(true), &json!(true)), "{w}");
}

/// Koniec trzeciego zadania zamyka najstarszą wolną kartę. Zadanie, które w tej chwili do niej wraca, nie dostaje karty,
/// która zaraz zniknie, a swoją niezamykaną kartę bierze jak dotąd.
#[test]
fn zamykana_wolna_karta_nie_przechodzi_do_wracajacego_zadania() {
    let atrapa = Atrapa::nowa(&json!({"opoznienie_ms": {"Target.closeTarget": 600}}));
    let st = sterownik(Arc::clone(&atrapa.przegladarka), &[], &[], &Okno::nowy(1, "t1", "s1"));
    let pierwsza = karta_zadania(&st, 1, None, "wl1", -2.0);
    let druga = karta_zadania(&st, 2, None, "wl2", -1.0);
    let trzecia = karta_zadania(&st, 3, Some("wl3"), "wl3", 0.0);
    std::thread::scope(|s| {
        let koniec = s.spawn(|| st.zwolnij_okna("wl3", &|| true));
        std::thread::sleep(Duration::from_millis(200));
        assert!(!st.nalezy(1, "wl1"), "zadanie dostało kartę w trakcie zamykania");
        koniec.join().unwrap();
    });
    assert_eq!(pierwsza.stan().wlasciciel, None);
    assert!(st.nalezy(2, "wl2"));
    assert_eq!(druga.stan().wlasciciel.as_deref(), Some("wl2"));
    assert_eq!(trzecia.stan().wlasciciel, None);

    // zadanie wznowione w trakcie sprzątania zachowuje swoje karty
    st.zwolnij_okna("wl2", &|| false);
    assert_eq!(druga.stan().wlasciciel.as_deref(), Some("wl2"));
    assert_eq!(st.aktywne_okno(Some("wl2")), Some(2));
}

/// Wiersze pikseli po 3 (RGB) albo 4 (RGBA) bajty.
type Piksele = Vec<Vec<Vec<u8>>>;

const PODPIS_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

fn czesc_png(typ: &[u8], dane: &[u8]) -> Vec<u8> {
    let tresc = [typ, dane].concat();
    [
        &(dane.len() as u32).to_be_bytes()[..],
        &tresc,
        &crc32fast::hash(&tresc).to_be_bytes(),
    ]
    .concat()
}

/// PNG z każdym wierszem zapisanym podanym filtrem (0 bez filtra, 1 Sub, 2 Up, 3 Average, 4 Paeth).
fn png(piksele: &[Vec<Vec<u8>>], filtr: u8) -> Vec<u8> {
    let bpp = piksele[0][0].len();
    let mut surowe = Vec::new();
    let mut poprzedni = vec![0u8; piksele[0].len() * bpp];
    for wiersz in piksele {
        let wiersz = wiersz.concat();
        surowe.push(filtr);
        for i in 0..wiersz.len() {
            let (lewy, skos) = if i >= bpp {
                (wiersz[i - bpp], poprzedni[i - bpp])
            } else {
                (0, 0)
            };
            let gora = poprzedni[i];
            let przewidziany = match filtr {
                0 => 0,
                1 => lewy,
                2 => gora,
                3 => ((u16::from(lewy) + u16::from(gora)) / 2) as u8,
                _ => {
                    let p = i32::from(lewy) + i32::from(gora) - i32::from(skos);
                    // przy równej odległości wygrywa pierwszy z listy, jak w PNG
                    [lewy, gora, skos]
                        .into_iter()
                        .min_by_key(|x| (p - i32::from(*x)).abs())
                        .unwrap()
                }
            };
            surowe.push(wiersz[i].wrapping_sub(przewidziany));
        }
        poprzedni = wiersz;
    }
    let mut koder = ZlibEncoder::new(Vec::new(), Compression::default());
    koder.write_all(&surowe).unwrap();
    let mut ihdr = Vec::new();
    ihdr.extend((piksele[0].len() as u32).to_be_bytes());
    ihdr.extend((piksele.len() as u32).to_be_bytes());
    ihdr.extend([8, if bpp == 3 { 2 } else { 6 }, 0, 0, 0]);
    [
        PODPIS_PNG,
        &czesc_png(b"IHDR", &ihdr),
        &czesc_png(b"IDAT", &koder.finish().unwrap()),
        &czesc_png(b"IEND", b""),
    ]
    .concat()
}

/// Piksele obrazu zapisanego bez filtrów, czyli tak, jak zapisuje go sterownik.
fn piksele(png: &[u8]) -> Piksele {
    assert!(png.starts_with(PODPIS_PNG));
    let (mut i, mut ihdr, mut idat) = (PODPIS_PNG.len(), &png[..0], Vec::new());
    while i < png.len() {
        let dl = u32::from_be_bytes(png[i..i + 4].try_into().unwrap()) as usize;
        let (tresc, reszta) = png[i + 4..].split_at(4 + dl);
        assert!(reszta.starts_with(&crc32fast::hash(tresc).to_be_bytes()), "suma części");
        match &tresc[..4] {
            b"IHDR" => ihdr = &tresc[4..],
            b"IDAT" => idat.extend_from_slice(&tresc[4..]),
            _ => {}
        }
        i += 12 + dl;
    }
    let szer = u32::from_be_bytes(ihdr[..4].try_into().unwrap()) as usize;
    let wys = u32::from_be_bytes(ihdr[4..8].try_into().unwrap()) as usize;
    let bpp = if ihdr[9] == 6 { 4 } else { 3 };
    let mut surowe = Vec::new();
    ZlibDecoder::new(&idat[..]).read_to_end(&mut surowe).unwrap();
    assert_eq!(surowe.len(), wys * (1 + szer * bpp));
    surowe
        .chunks(1 + szer * bpp)
        .map(|wiersz| {
            assert_eq!(wiersz[0], 0, "wiersz z filtrem");
            wiersz[1..].chunks(bpp).map(<[u8]>::to_vec).collect()
        })
        .collect()
}

/// Kolejne piksele dwóch obrazów tego samego rozmiaru: x, y, piksel pierwszego i drugiego.
fn pary<'a>(
    po: &'a [Vec<Vec<u8>>],
    przed: &'a [Vec<Vec<u8>>],
) -> impl Iterator<Item = (usize, usize, &'a [u8], &'a [u8])> {
    assert_eq!((po.len(), po[0].len()), (przed.len(), przed[0].len()));
    po.iter().zip(przed).enumerate().flat_map(|(y, (po, przed))| {
        po.iter()
            .zip(przed)
            .enumerate()
            .map(move |(x, (po, przed))| (x, y, po.as_slice(), przed.as_slice()))
    })
}

fn kolor_maski(bpp: usize) -> Vec<u8> {
    let (r, g, b) = KOLOR_MASKI_HASLA;
    [r, g, b, 255][..bpp].to_vec()
}

/// Zrzut karty, na której skrypt strony znalazł pola z jawnym hasłem w podanych miejscach.
fn zrzut_karty(obraz: &[u8], pola: Value) -> Value {
    let okno = Okno::nowy(1, "t1", "s1");
    {
        let mut d = okno.stan();
        d.rozmiar = (40.0, 20.0);
        d.zmierzone = true;
    }
    let atrapa = Atrapa::nowa(&json!({
        "Page.getFrameTree": {"frameTree": {"frame": {"id": "f1"}}},
        "Page.createIsolatedWorld": {"executionContextId": 1},
        "Runtime.evaluate": {"result": {"value": pola}},
        "Page.getLayoutMetrics": {
            "cssVisualViewport": {"clientWidth": 40, "clientHeight": 20, "pageX": 0, "pageY": 0}
        },
        "Page.captureScreenshot": {"data": STANDARD.encode(obraz)}
    }));
    let st = sterownik(Arc::clone(&atrapa.przegladarka), &[HASLO], &[], &okno);
    wywolaj(&st, "get_desktop_state", json!({"window_id": 1}))
}

#[test]
fn zrzut_zamazuje_pole_z_haslem_albo_pomija_obraz_bez_prostokata() {
    let przed: Piksele = (0..20u8)
        .map(|y| (0..40u8).map(|x| vec![x * 6, y * 12, x + y, 255]).collect())
        .collect();
    let obraz = png(&przed, 0);

    let odp = zrzut_karty(
        &obraz,
        json!({"prostokaty": [[10.0, 6.0, 12.0, 6.0]], "niepewne": false}),
    );
    let tresc = odp["content"].as_array().unwrap();
    let zrzut = tresc.iter().find(|c| c["type"] == "image").unwrap();
    let po = piksele(&STANDARD.decode(zrzut["data"].as_str().unwrap()).unwrap());
    for (x, y, po, przed) in pary(&po, &przed) {
        if (6..12).contains(&y) && (10..22).contains(&x) {
            assert_eq!(po, kolor_maski(4), "pole {x},{y}");
        } else if !(4..14).contains(&y) || !(8..24).contains(&x) {
            // poza polem i marginesem 2 px obraz jest bez zmian
            assert_eq!(po, przed, "tło {x},{y}");
        }
    }

    let odp = zrzut_karty(&obraz, json!({"prostokaty": [], "niepewne": true}));
    let tresc = odp["content"].as_array().unwrap();
    assert!(tresc.iter().all(|c| c["type"] != "image"));
    let powod = odp["structuredContent"]["screenshot_error"].as_str().unwrap();
    assert!(!powod.is_empty());
    assert_eq!(tresc[0]["text"], powod);
}

#[test]
fn zamazanie_czyta_kazdy_filtr_png_w_rgb_i_rgba() {
    for filtr in 1..=4 {
        for bpp in [3, 4] {
            let przed: Piksele = (0..8u32)
                .map(|y| {
                    (0..12u32)
                        .map(|x| {
                            let kolor = [x * 17 + y * 5, y * 29 + 3, x * 7 + 11, 255];
                            kolor[..bpp].iter().map(|k| (k % 256) as u8).collect()
                        })
                        .collect()
                })
                .collect();
            let po = piksele(&obraz::zamaz_prostokaty_png(&png(&przed, filtr), &[(3, 2, 4, 3)]).unwrap());
            let maska = kolor_maski(bpp);
            for (x, y, po, przed) in pary(&po, &przed) {
                let w_polu = (2..5).contains(&y) && (3..7).contains(&x);
                let oczekiwany = if w_polu { maska.as_slice() } else { przed };
                assert_eq!(po, oczekiwany, "filtr {filtr}, {bpp} bajty, piksel {x},{y}");
            }
        }
    }
}
