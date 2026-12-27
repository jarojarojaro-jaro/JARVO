//! Skrypty jarvo-ads uruchamiane jak przez agenta: kod wyjścia z `jarvo skrypt <nazwa>`, treść wyniku z rdzenia.

use std::fs;
use std::path::Path;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_narzedzia::{profiles_eksperyment, profiles_eksport, profiles_paczka, profiles_planer};
use serde_json::{Value, json};

fn argumenty(argv: &[&str]) -> Vec<String> {
    argv.iter().map(|a| (*a).to_owned()).collect()
}

/// Kod wyjścia `jarvo skrypt ...`.
fn skrypt(argv: &[&str]) -> i32 {
    jarvo_skrypty::uruchom(&argumenty(argv))
}

fn napisy(lista: &Value) -> Vec<&str> {
    lista.as_array().unwrap().iter().map(|x| x.as_str().unwrap()).collect()
}

// ------------------------------------------------------------------ eksperyment

fn policz(dane: &Value) -> Value {
    let katalog = tempfile::tempdir().unwrap();
    let plik = katalog.path().join("dane.json");
    let tekst = dane.to_string();
    fs::write(&plik, &tekst).unwrap();
    assert_eq!(skrypt(&["eksperyment", plik.to_str().unwrap(), "--json"]), 0);

    let mut przerwanie = || Ok(());
    let mut wejscie = profiles_eksperyment::wczytaj_strumien(&mut tekst.as_bytes(), &mut przerwanie).unwrap();
    let wynik = profiles_eksperyment::wynik_cli(&mut wejscie, None, &mut przerwanie).unwrap();
    serde_json::from_str(&profiles_eksperyment::formatuj_wynik(&wynik, true).unwrap()).unwrap()
}

#[test]
fn eksperyment_wyrazny_zwyciezca() {
    let r = policz(&json!({"metryka": "hook", "dni": 5, "warianty": [
        {"nazwa": "A", "obejrzenia3s": 250, "wyswietlenia": 1500},
        {"nazwa": "B", "obejrzenia3s": 480, "wyswietlenia": 1500},
    ]}));
    assert_eq!(r["stan"], "zwyciezca");
    assert_eq!(r["lider"], "B");
    assert_eq!(r["werdykt"], "zwycięzca: B (P=100%)");
    assert_eq!(napisy(&r["do_wylaczenia"]), ["A"]);
}

#[test]
fn eksperyment_remis_i_za_wczesnie() {
    let po_dniach = |dni: i64| {
        policz(&json!({"metryka": "ctr", "dni": dni, "warianty": [
            {"nazwa": "A", "klikniecia": 15, "wyswietlenia": 1500},
            {"nazwa": "B", "klikniecia": 16, "wyswietlenia": 1500},
        ]}))
    };
    let remis = po_dniach(7);
    assert_eq!(remis["stan"], "remis");
    let werdykt = remis["werdykt"].as_str().unwrap();
    assert!(werdykt.ends_with("za mało danych na rozstrzygnięcie"), "{werdykt}");
    assert!(napisy(&remis["do_wylaczenia"]).is_empty());

    let wczesnie = po_dniach(2);
    assert_eq!(wczesnie["stan"], "za_wczesnie");
    assert_eq!(
        wczesnie["werdykt"],
        "za wcześnie: minimum 4 dni i 1000 (wyswietlenia) na wariant"
    );
}

#[test]
fn eksperyment_cpa_spalony_budzet_i_powtarzalnosc() {
    let dane = |dni: i64, wydatek_a: i64| {
        json!({"metryka": "cpa", "dni": dni, "cel_cpa": 30, "warianty": [
            {"nazwa": "A", "konwersje": 0, "wydatek": wydatek_a},
            {"nazwa": "B", "konwersje": 4, "wydatek": 70},
        ]})
    };
    let r = policz(&dane(5, 70));
    assert_eq!(napisy(&r["do_wylaczenia"]), ["A"]);
    assert_eq!(r, policz(&dane(5, 70)));

    // Przed minimum dni wyłącza już tylko reguła spalonego budżetu: wydatek od 2x cel CPA bez wyników.
    let spalony = policz(&dane(2, 60));
    assert_eq!(spalony["stan"], "za_wczesnie");
    assert_eq!(napisy(&spalony["do_wylaczenia"]), ["A"]);
    assert!(napisy(&policz(&dane(2, 59))["do_wylaczenia"]).is_empty());
}

// ------------------------------------------------------------------ planer

fn planer(polecenie: &str, kod: i32) -> Value {
    let argv: Vec<&str> = polecenie.split(' ').collect();
    assert_eq!(skrypt(&[&["planer"][..], &argv].concat()), kod);
    let Ok(WynikSkryptu::Pola(pola)) = parsuj_skrypt(&profiles_planer::schemat_cli(), &argumenty(&argv)) else {
        panic!("argumenty planera odrzucone: {argv:?}");
    };
    let parametry = profiles_planer::parametry_testu_z_pol(&pola).unwrap();
    let wynik = profiles_planer::uruchom_test(&parametry, pola["json"].as_bool().unwrap()).unwrap();
    assert_eq!((wynik.kod, wynik.bledy.as_str()), (kod, ""));
    serde_json::from_str(&wynik.wyjscie).unwrap()
}

#[test]
fn planer_drabina_metryk() {
    let hook = planer(
        "test --json --metryka hook --warianty 5 --budzet-dzienny 100 --dni 7 --bazowa 0.25",
        0,
    );
    assert_eq!(hook["wykonalny"], true);
    assert!(napisy(&hook["rekomendacje"]).is_empty());

    let cpa = planer(
        "test --json --metryka cpa --warianty 4 --budzet-dzienny 30 --dni 5 --cpa 40",
        1,
    );
    assert_eq!(cpa["wykonalny"], false);
    let rekomendacje = napisy(&cpa["rekomendacje"]);
    assert!(
        rekomendacje.contains(&"tańsza metryka: cvr/ctr, a cpa potwierdzić tylko na zwycięzcy"),
        "{rekomendacje:?}"
    );
}

// ------------------------------------------------------------------ eksport

fn eksport(csv: &str) -> Value {
    let katalog = tempfile::tempdir().unwrap();
    let plik = katalog.path().join("raport.csv");
    fs::write(&plik, csv).unwrap();
    let plik = plik.to_str().unwrap();
    assert_eq!(skrypt(&["eksport", plik, "--json"]), 0);

    let liczbowe = argumenty(&profiles_eksport::LICZBOWE);
    match profiles_eksport::main(&argumenty(&[plik, "--json"]), "jarvo skrypt eksport", &liczbowe).unwrap() {
        profiles_eksport::WynikMain::Powrot { kod: 0, stdout, stderr } if stderr.is_empty() => {
            serde_json::from_str(&stdout).unwrap()
        }
        inne => panic!("zły wynik eksportu: {inne:?}"),
    }
}

#[test]
fn eksport_meta_po_polsku() {
    let wynik = eksport(concat!(
        "Nazwa reklamy,Wydana kwota (PLN),Wyświetlenia,Kliknięcia linku,Wyniki,3-sekundowe odtworzenia filmu\n",
        "T01_a,\"1 234,50\",10000,120,6,2500\n",
        "T01_b,99.5,8000,--,0,1200\n",
    ));
    let wiersze = wynik["warianty"].as_array().unwrap();
    assert_eq!(wiersze.len(), 2);
    assert_eq!(wiersze[0]["wydatek"].as_f64(), Some(1234.5));
    assert_eq!(wiersze[0]["obejrzenia3s"].as_f64(), Some(2500.0));
    assert_eq!(wiersze[1]["wydatek"].as_f64(), Some(99.5));
    assert_eq!(wiersze[1]["klikniecia"].as_f64(), Some(0.0));
    for (pole, kolumna) in [
        ("wydatek", "Wydana kwota (PLN)"),
        ("wyswietlenia", "Wyświetlenia"),
        ("klikniecia", "Kliknięcia linku"),
        ("konwersje", "Wyniki"),
    ] {
        assert_eq!(wynik["kolumny"][pole], kolumna);
    }
}

#[test]
fn eksport_google_z_wierszami_tytulu_i_suma() {
    let wynik = eksport(concat!(
        "Raport reklam\n",
        "\"1 wrz 2026 - 29 wrz 2026\"\n",
        "Ad group,Impr.,Clicks,Cost,Conversions\n",
        "Grupa A,5000,100,250.00,5.00\n",
        "Total: Account,5000,100,250.00,5.00\n",
    ));
    let wiersze = wynik["warianty"].as_array().unwrap();
    assert_eq!(wiersze.len(), 1);
    assert_eq!(wiersze[0]["nazwa"], "Grupa A");
    assert_eq!(wiersze[0]["konwersje"].as_f64(), Some(5.0));
}

// ------------------------------------------------------------------ paczka do ręcznej publikacji

fn kampania_meta(katalog: &Path) -> Value {
    fs::create_dir_all(katalog.join("kreacje")).unwrap();
    fs::write(katalog.join("kreacje/film1.mp4"), b"x").unwrap();
    json!({
        "platforma": "meta",
        "kampania": {
            "nazwa": "JARVO_meta_leady_261015", "cel": "OUTCOME_LEADS", "kategorie_specjalne": [],
            "budzet": {"typ": "dzienny", "kwota": 50}, "od": "2026-10-15", "do": "2026-10-28"
        },
        "zestawy": [{"nazwa": "szeroko_PL_auto", "odbiorcy": {"lokalizacje": ["Polska"], "wiek": [25, 55]}}],
        "reklamy": [{
            "nazwa": "T01_hook_9x16_v1", "zestaw": "szeroko_PL_auto", "pliki": ["kreacje/film1.mp4"],
            "tekst": "Ile klientów ucieka Ci w nocy?", "naglowek": "Zespół AI dla firmy", "cta": "SIGN_UP",
            "url": "https://jarvo.pl/start", "utm": {"utm_source": "meta", "utm_medium": "paid"}
        }]
    })
}

fn sprawdz(katalog: &Path, spec: &Value, opcje: &[&str], oczekiwany: i32) -> Value {
    let plik = katalog.join("kampania.json");
    fs::write(&plik, spec.to_string()).unwrap();
    let argv = [&[plik.to_str().unwrap(), "--sprawdz"][..], opcje].concat();
    assert_eq!(skrypt(&[&["paczka"][..], &argv].concat()), oczekiwany);

    match profiles_paczka::main(&argumenty(&argv), "jarvo skrypt paczka", &mut || Ok(())).unwrap() {
        profiles_paczka::WynikMain::Kod { stdout, kod } => {
            assert_eq!(kod, oczekiwany, "{stdout}");
            serde_json::from_str(&stdout).unwrap()
        }
        inne => panic!("zły wynik paczki: {inne:?}"),
    }
}

#[test]
fn paczka_budzet_ponad_zgode_i_bez_daty_konca() {
    let katalog = tempfile::tempdir().unwrap();
    let mut spec = kampania_meta(katalog.path());
    let w = sprawdz(katalog.path(), &spec, &["--limit", "600"], 1);
    assert_eq!(w["budzet"]["laczny"].as_i64(), Some(700));
    assert_eq!(
        napisy(&w["bledy"]),
        ["budżet łączny 700.00 PLN > zgoda właściciela 600.00: zmniejsz kwotę albo okres"]
    );

    let w = sprawdz(katalog.path(), &spec, &["--limit", "700"], 0);
    assert!(napisy(&w["bledy"]).is_empty());

    spec["kampania"]["do"] = Value::Null;
    let w = sprawdz(katalog.path(), &spec, &[], 1);
    assert_eq!(
        napisy(&w["bledy"]),
        ["brak daty `kampania.do`: kampania bez daty końca może wydawać bez końca"]
    );
}

#[test]
fn paczka_meta_bledy_tresci() {
    let katalog = tempfile::tempdir().unwrap();
    let mut spec = kampania_meta(katalog.path());
    let reklama = &mut spec["reklamy"][0];
    reklama["url"] = json!("http://jarvo.pl");
    reklama["cta"] = json!("KUP");
    reklama["naglowek"] = json!("");
    reklama["pliki"] = json!(["kreacje/brak.mp4"]);
    reklama["tekst"] = json!("x".repeat(200));

    let w = sprawdz(katalog.path(), &spec, &[], 1);
    let bledy = napisy(&w["bledy"]);
    assert_eq!(bledy.len(), 4, "{bledy:?}");
    for poczatek in [
        "T01_hook_9x16_v1: URL 'http://jarvo.pl' musi zaczynać się od https://",
        "T01_hook_9x16_v1: CTA 'KUP': jedno z ",
        "T01_hook_9x16_v1: pusty `naglowek`",
        "T01_hook_9x16_v1: brak pliku kreacje/brak.mp4",
    ] {
        assert!(bledy.iter().any(|b| b.starts_with(poczatek)), "{poczatek}: {bledy:?}");
    }
    // Długi tekst Meta to uwaga, nie błąd; długość liczona w znakach, nie w bajtach.
    let uwagi = napisy(&w["uwagi"]);
    assert!(uwagi.iter().any(|u| u.contains("`tekst` ma 200 znaków")), "{uwagi:?}");
}

#[test]
fn paczka_google_limity_twarde() {
    let katalog = tempfile::tempdir().unwrap();
    let za_dlugi = "x".repeat(31);
    let spec = json!({
        "platforma": "google",
        "kampania": {
            "nazwa": "JARVO_google_leady_261015", "budzet": {"typ": "dzienny", "kwota": 40},
            "od": "2026-10-15", "do": "2026-10-24"
        },
        "zestawy": [{
            "nazwa": "asystent", "slowa_kluczowe": ["[asystent ai]"],
            "reklama": {
                "naglowki": ["Asystent AI dla firmy", za_dlugi], "opisy": ["Opis jeden.", "Opis jeden."],
                "url": "https://jarvo.pl"
            }
        }]
    });
    let w = sprawdz(katalog.path(), &spec, &[], 1);
    let dlugosc = format!("asystent: „{za_dlugi}” ma 31 znaków > 30 (Google odrzuci)");
    assert_eq!(
        napisy(&w["bledy"]),
        [
            "asystent: `naglowki`: 2 (Google wymaga 3–15)",
            dlugosc.as_str(),
            "asystent: `opisy` się powtarzają",
        ]
    );
    assert_eq!(w["budzet"]["laczny"].as_i64(), Some(400));
    let uwagi = napisy(&w["uwagi"]);
    assert!(uwagi.iter().any(|u| u.contains("wykluczających słów")), "{uwagi:?}");
}

#[test]
fn paczka_buduje_publikacje() {
    let katalog = tempfile::tempdir().unwrap();
    let plik = katalog.path().join("kampania.json");
    fs::write(&plik, kampania_meta(katalog.path()).to_string()).unwrap();
    let zbuduj = |wyjscie: &Path, limit: &str| {
        skrypt(&[
            "paczka",
            plik.to_str().unwrap(),
            "-o",
            wyjscie.to_str().unwrap(),
            "--limit",
            limit,
        ])
    };

    let paczka = katalog.path().join("paczka");
    assert_eq!(zbuduj(&paczka, "700"), 0);
    let publikacja = fs::read_to_string(paczka.join("PUBLIKACJA.md")).unwrap();
    for fragment in [
        "**Kontakty** (Leads)",
        "Budżet dzienny 50 PLN",
        "2026-10-28",
        "**Opublikuj** (Publish)",
        "- [ ] limit wydatków konta",
    ] {
        assert!(publikacja.contains(fragment), "{fragment}: {publikacja}");
    }
    let teksty = fs::read_to_string(paczka.join("teksty.md")).unwrap();
    for linia in [
        "Ile klientów ucieka Ci w nocy?",
        "Zespół AI dla firmy",
        "https://jarvo.pl/start?utm_source=meta&utm_medium=paid",
    ] {
        assert!(teksty.lines().any(|l| l == linia), "{linia}: {teksty}");
    }
    assert_eq!(fs::read(paczka.join("kreacje/T01_hook_9x16_v1.mp4")).unwrap(), b"x");
    let opis: Value = serde_json::from_str(&fs::read_to_string(paczka.join("paczka.json")).unwrap()).unwrap();
    assert_eq!(opis["budzet"]["laczny"].as_i64(), Some(700));

    // Budżet ponad zgodę: błąd przed utworzeniem katalogu wyjściowego.
    let odrzucona = katalog.path().join("p2");
    assert_eq!(zbuduj(&odrzucona, "500"), 1);
    assert!(!odrzucona.exists());
}
