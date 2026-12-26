//! Testy jednostkowe indeksu przeniesione z `tests/test_wiedza.py` (punkty 3:7 raportu `testy-indeks-1.md`).
//!
//! Wyrocznia: `wiedza/wiedza.py` z `c69cbc2b`. Testy podmieniały w Pythonie `sk.wczytaj`, czego cienki styk nie
//! woła po stronie Rusta; tutaj odczyt notatki wchodzi do `Indeks::odswiez_z` przez parametr `FnMut`, a próby na
//! dysku przenoszą albo usuwają plik deterministycznie między dwoma odczytami.

use std::cell::RefCell;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};

use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::dumps;
use jarvo_fundament::przenosne;

use super::Indeks;
use crate::skarbiec::{LUSTRO_REPO, Notatka, PLIK_KLUCZY, SUROWE, Skarbiec, WERSJA_INDEKSU, sklej};
use crate::wektory::Osadzacz;

const MUZYKA: &str = "podmioty/serwer muzyki navidrome";

struct Katalog(PathBuf);

impl Katalog {
    fn nowy() -> Self {
        static LICZNIK: AtomicU32 = AtomicU32::new(0);
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let sciezka = std::env::temp_dir().join(format!("jarvo-skarbiec-indeks-{}-{numer}", std::process::id()));
        let _ = fs::remove_dir_all(&sciezka);
        fs::create_dir_all(&sciezka).expect("katalog testu");
        Katalog(sciezka)
    }

    fn sciezka(&self) -> &Path {
        &self.0
    }
}

impl Drop for Katalog {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn skarbiec_testowy() -> (Katalog, Skarbiec) {
    let katalog = Katalog::nowy();
    let root = katalog.sciezka().join("knowledge");
    let stan = katalog.sciezka().join("state");
    fs::create_dir_all(&root).expect("katalog skarbca");
    fs::create_dir_all(&stan).expect("katalog stanu");
    let sk = Skarbiec::nowy(&root, &stan).expect("skarbiec");
    (katalog, sk)
}

fn notatka(sk: &Skarbiec, rel: &str, tytul: &str, tresc: &str, typ: &str, aliasy: &[&str]) {
    let mut fm = Map::new();
    fm.insert("typ".to_owned(), Value::String(typ.to_owned()));
    fm.insert("tagi".to_owned(), json!(["test"]));
    fm.insert("utworzono".to_owned(), json!("2026-09-30"));
    fm.insert("zmieniono".to_owned(), json!("2026-09-30"));
    fm.insert("status".to_owned(), json!("aktualna"));
    fm.insert("zrodlo".to_owned(), json!("karta t_1"));
    if !aliasy.is_empty() {
        fm.insert("aliasy".to_owned(), json!(aliasy));
    }
    let body = format!("# {tytul}\n\n**{tresc}**\n\n## Powiązane\n\n");
    let tekst = sklej(&fm, &body);
    sk.zapisz_plik(rel, &tekst).expect("zapis notatki");
}

fn muzyka(sk: &Skarbiec) {
    notatka(
        sk,
        MUZYKA,
        "Serwer muzyki Navidrome",
        "Navidrome na serwerze domowym gra bibliotekę FLAC przez przeglądarkę, port 4533.",
        "podmiot",
        &[],
    );
}

fn zapisz_klucze_test(sk: &Skarbiec, wpisy: &[(&str, &[&str], &[&str])]) {
    let mut mapa = Map::new();
    for (rel, pytania, slowa) in wpisy {
        let mut wpis = Map::new();
        wpis.insert("pytania".to_owned(), json!(pytania));
        wpis.insert("slowa".to_owned(), json!(slowa));
        mapa.insert((*rel).to_owned(), Value::Object(wpis));
    }
    let tekst = format!("{}\n", dumps(&Value::Object(mapa), false, true, Some(1)));
    przenosne::zapisz_tekst(&sk.root.join(PLIK_KLUCZY), &tekst, None).expect("zapis kluczy");
}

fn odswiez(ix: &mut Indeks, pelny: bool) -> Value {
    ix.odswiez(pelny, &mut |_: &str| {}).expect("odświeżenie indeksu")
}

fn odswiez_z_test<F>(ix: &mut Indeks, pelny: bool, wczytaj: F) -> Result<Value, Blad>
where
    F: FnMut(&str) -> Result<Notatka, Blad>,
{
    let db = ix.db.take().expect("baza indeksu jest zamknięta");
    let mut ostrzezenia = |_: &str| {};
    let wynik = ix.odswiez_z(&db, pelny, true, &mut ostrzezenia, wczytaj);
    ix.db = Some(db);
    wynik
}

fn graf_ids(ix: &Indeks) -> Vec<String> {
    ix.notatki()
        .expect("wpisy indeksu")
        .into_iter()
        .map(|r| r.sciezka)
        .filter(|s| {
            !SUROWE.iter().any(|p| s.starts_with(*p))
                || s.strip_prefix(LUSTRO_REPO)
                    .is_some_and(|reszta| reszta.starts_with('/'))
        })
        .collect()
}

fn wyniki(ix: &Indeks, q: &str) -> Vec<String> {
    let db = ix.baza().expect("baza indeksu");
    let zap = format!("\"{q}\"*");
    let mut stmt = db
        .prepare("SELECT sciezka FROM fts WHERE fts MATCH ? ORDER BY rowid")
        .expect("zapytanie FTS");
    let mut rows = stmt.query(params![zap]).expect("wyniki FTS");
    let mut out = Vec::new();
    while let Some(row) = rows.next().expect("wiersz FTS") {
        let sciezka: String = row.get(0).expect("sciezka");
        if !out.contains(&sciezka) {
            out.push(sciezka);
        }
        if out.len() >= 5 {
            break;
        }
    }
    out
}

type WierszWektora = (String, String, String, Vec<u8>, f64, i64);

fn wektory_wiersze(db: &Connection) -> Vec<WierszWektora> {
    let mut stmt = db
        .prepare("SELECT sciezka, hash, model, wektor, mtime, rozmiar FROM wektory ORDER BY sciezka")
        .expect("zapytanie wektorów");
    let mut rows = stmt.query([]).expect("wiersze wektorów");
    let mut out = Vec::new();
    while let Some(row) = rows.next().expect("wiersz wektorów") {
        out.push((
            row.get::<_, String>(0).expect("sciezka"),
            row.get::<_, String>(1).expect("hash"),
            row.get::<_, String>(2).expect("model"),
            row.get::<_, Vec<u8>>(3).expect("wektor"),
            row.get::<_, f64>(4).expect("mtime"),
            row.get::<_, i64>(5).expect("rozmiar"),
        ));
    }
    out
}

#[derive(Debug)]
struct AtrapaWektorow {
    model: String,
    wywolania: RefCell<Vec<Vec<String>>>,
}

impl AtrapaWektorow {
    fn nowy() -> Self {
        Self {
            model: "atrapa-e5@test".to_owned(),
            wywolania: RefCell::new(Vec::new()),
        }
    }
}

impl Osadzacz for AtrapaWektorow {
    fn model(&self) -> String {
        self.model.clone()
    }

    fn osadz(&self, teksty: &[String], _czas_s: Option<f64>) -> Result<Option<Vec<Vec<f32>>>, Blad> {
        self.wywolania.borrow_mut().push(teksty.to_vec());
        Ok(Some(teksty.iter().map(|_| vec![1.0f32, 0.0, 0.0, 0.0]).collect()))
    }
}

#[test]
fn test_notatka_znika_miedzy_lista_a_odczytem() {
    let (_katalog, sk) = skarbiec_testowy();
    notatka(&sk, "pojecia/znika", "Znika", "Krótka notatka.", "fakt", &[]);
    notatka(&sk, "pojecia/zostaje", "Zostaje", "Druga notatka.", "fakt", &[]);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    let znikajaca = sk.pliki()[0].clone();
    let sk_w = sk.clone();
    let wynik = odswiez_z_test(&mut ix, true, |rel| {
        if rel == znikajaca.as_str() {
            return Err(Blad::systemu(
                io::Error::from(io::ErrorKind::NotFound),
                &sk_w.root.join(format!("{rel}.md")),
            ));
        }
        sk_w.wczytaj(rel)
    })
    .expect("odświeżenie z znikającą notatką");
    assert_eq!(wynik["pliki"].as_i64(), Some((sk.pliki().len() - 1) as i64));
    assert_eq!(wynik["usuniete"].as_i64(), Some(1));
    assert!(!graf_ids(&ix).iter().any(|id| id == &znikajaca));
    ix.zamknij();
}

#[test]
fn test_notatka_znika_w_drugim_przebiegu_indeksu_zostaje_spojny() {
    let (_katalog, sk) = skarbiec_testowy();
    let tresc_a = "Opis celu A.\n\n## Sekcja A\nTreść sekcji A dłuższa niż trochę słów.\n".repeat(15);
    notatka(&sk, "pojecia/cel a", "Cel A", &tresc_a, "pojecie", &["celik-a"]);
    notatka(
        &sk,
        "pojecia/zrodlo b",
        "Źródło B",
        "Odwołuje się do [[pojecia/cel a]].",
        "pojecie",
        &[],
    );
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    {
        let db = ix.baza().expect("baza indeksu");
        db.execute(
            "INSERT OR REPLACE INTO wektory VALUES ('pojecia/cel a', 'h', 'm', X'0000803f', 0.0, 0)",
            [],
        )
        .expect("wektor celu");
    }
    notatka(
        &sk,
        "pojecia/zrodlo b",
        "Źródło B",
        "Zmieniona treść z linkiem [[pojecia/cel a]].",
        "pojecie",
        &[],
    );
    let sk_w = sk.clone();
    let wynik = odswiez_z_test(&mut ix, false, move |rel| {
        if rel == "pojecia/cel a" {
            return Err(Blad::systemu(
                io::Error::from(io::ErrorKind::NotFound),
                &sk_w.root.join("pojecia/cel a.md"),
            ));
        }
        sk_w.wczytaj(rel)
    })
    .expect("drugi przebieg indeksu");
    assert_eq!(wynik["usuniete"].as_i64(), Some(1));
    {
        let db = ix.baza().expect("baza indeksu");
        for (tabela, kol) in [
            ("pliki", "sciezka"),
            ("fts", "sciezka"),
            ("aliasy", "sciezka"),
            ("sekcje", "rodzic"),
            ("wektory", "sciezka"),
        ] {
            let sql = format!("SELECT COUNT(*) FROM {tabela} WHERE {kol} = ?");
            let ile: i64 = db
                .query_row(&sql, params!["pojecia/cel a"], |r| r.get(0))
                .expect("licznik wierszy");
            assert_eq!(ile, 0, "{tabela} nadal zawiera znikniętą notatkę");
        }
        let link: Option<i64> = db
            .query_row(
                "SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                params!["pojecia/zrodlo b", "pojecia/cel a"],
                |r| r.get(0),
            )
            .optional()
            .expect("link");
        assert_eq!(link, Some(0));
    }
    ix.zamknij();
}

#[test]
fn test_odswiezenie_przed_tura_ma_nowa_tresc_a_linki_liczy_nastepne() {
    let (_katalog, sk) = skarbiec_testowy();
    notatka(&sk, "pojecia/cel", "Cel", "Cel linku.", "fakt", &[]);
    notatka(&sk, "pojecia/skad", "Skąd", "Bez linku.", "fakt", &[]);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    notatka(
        &sk,
        "pojecia/skad",
        "Skąd",
        "Prowadzi do [[pojecia/cel]] dzisiaj.",
        "fakt",
        &[],
    );
    let wynik = ix
        .odswiez_bez_linkow(&mut |_: &str| {})
        .expect("odświeżenie przed turą");
    assert_eq!(wynik["zmienione"], json!(1));
    let trafienia: i64 = ix
        .baza()
        .expect("baza")
        .query_row("SELECT count(*) FROM fts WHERE fts MATCH 'dzisiaj'", [], |r| r.get(0))
        .expect("fts");
    assert_eq!(trafienia, 1);
    let do_celu = |ix: &Indeks| {
        ix.linki()
            .expect("linki")
            .iter()
            .filter(|l| l.do_ == "pojecia/cel")
            .count()
    };
    assert_eq!(do_celu(&ix), 0);
    // żaden plik się już nie zmienił, a linki i tak się przeliczają
    assert_eq!(odswiez(&mut ix, false)["zmienione"], json!(0));
    assert_eq!(do_celu(&ix), 1);
}

#[test]
fn test_archiwizacja_i_brak_ogonkow_w_trakcie_indeksowania_jak_usuniecie() {
    let (_katalog, sk) = skarbiec_testowy();
    let tresc_arch = "Opis celu.\n\n## Sekcja arch\nTreść sekcji dłuższa niż kilka słów.\n".repeat(15);
    notatka(
        &sk,
        "projekty/cel arch",
        "Cel arch",
        &tresc_arch,
        "projekt",
        &["cel-arch"],
    );
    notatka(
        &sk,
        "projekty/linkujaca",
        "Linkująca",
        "Wskazuje na [[projekty/cel arch]].",
        "projekt",
        &[],
    );
    notatka(&sk, "pojecia/łódź", "Łódź", "Miasto z ogonkami.", "pojecie", &[]);
    notatka(&sk, "pojecia/lodz", "Lodz", "Inna notatka bez ogonków.", "pojecie", &[]);
    notatka(&sk, "pojecia/inna", "Inna", "Link do [[pojecia/łódź]].", "pojecie", &[]);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);

    // 1. Pierwszy przebieg: przeniesienie do archiwum między listą plików a odczytem.
    let mut przeniesiono = false;
    let sk_w = sk.clone();
    let wynik = odswiez_z_test(&mut ix, true, move |rel| {
        if rel == "projekty/cel arch" && !przeniesiono {
            przeniesiono = true;
            let cel = sk_w.root.join("archiwum").join("projekty").join("cel arch.md");
            fs::create_dir_all(cel.parent().expect("katalog archiwum")).expect("katalog archiwum");
            fs::rename(sk_w.root.join("projekty").join("cel arch.md"), &cel).expect("przeniesienie do archiwum");
        }
        sk_w.wczytaj(rel)
    })
    .expect("pierwszy przebieg");
    assert_eq!(wynik["usuniete"].as_i64(), Some(1));
    {
        let db = ix.baza().expect("baza indeksu");
        let ile: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM pliki WHERE sciezka = ?",
                params!["projekty/cel arch"],
                |r| r.get(0),
            )
            .expect("licznik plików");
        assert_eq!(ile, 0);
        let ile_sekcji: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM sekcje WHERE rodzic IN (?, ?)",
                params!["projekty/cel arch", "archiwum/projekty/cel arch"],
                |r| r.get(0),
            )
            .expect("licznik sekcji");
        assert_eq!(ile_sekcji, 0);
        let link: Option<i64> = db
            .query_row(
                "SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                params!["projekty/linkujaca", "projekty/cel arch"],
                |r| r.get(0),
            )
            .optional()
            .expect("link");
        assert_eq!(link, Some(0));
    }

    // 2. Drugi przebieg: pojecia/łódź znika, a wczytaj dopasowuje bez ogonków pojecia/lodz (n.sciezka != rel).
    odswiez(&mut ix, false);
    notatka(
        &sk,
        "pojecia/inna",
        "Inna",
        "Zmieniona treść z linkiem [[pojecia/łódź]].",
        "pojecie",
        &[],
    );
    let mut usunieto = false;
    let sk_w = sk.clone();
    let wynik2 = odswiez_z_test(&mut ix, false, move |rel| {
        if rel == "pojecia/łódź" && !usunieto {
            usunieto = true;
            fs::remove_file(sk_w.root.join("pojecia").join("łódź.md")).expect("usunięcie łódź");
        }
        sk_w.wczytaj(rel)
    })
    .expect("drugi przebieg");
    assert_eq!(wynik2["usuniete"].as_i64(), Some(1));
    {
        let db = ix.baza().expect("baza indeksu");
        let ile: i64 = db
            .query_row(
                "SELECT COUNT(*) FROM pliki WHERE sciezka = ?",
                params!["pojecia/łódź"],
                |r| r.get(0),
            )
            .expect("licznik plików");
        assert_eq!(ile, 0);
        let link: Option<i64> = db
            .query_row(
                "SELECT rozwiazany FROM linki WHERE z = ? AND do_ = ?",
                params!["pojecia/inna", "pojecia/łódź"],
                |r| r.get(0),
            )
            .optional()
            .expect("link");
        assert_eq!(link, Some(0));
    }
    ix.zamknij();
}

#[test]
fn test_zmiana_kluczy_bez_czytania_notatek_i_bez_wektorow() {
    let (_katalog, sk) = skarbiec_testowy();
    muzyka(&sk);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    let a = AtrapaWektorow::nowy();
    let wektor = ix.odswiez_wektory(&a, None, 0.0).expect("wektory");
    assert!(wektor["nowe"].as_i64().unwrap_or(0) > 0);
    let wektory = {
        let db = ix.baza().expect("baza indeksu");
        wektory_wiersze(db)
    };
    zapisz_klucze_test(
        &sk,
        &[(MUZYKA, &["czemu nutki nie grają"][..], &["odtwarzacz", "głośnik"][..])],
    );
    odswiez_z_test(&mut ix, false, |rel| -> Result<Notatka, Blad> {
        panic!("wczytaj({rel}) przy zmianie samych kluczy")
    })
    .expect("odświeżenie kluczy");
    // nowe słowo kluczowe z „ł” znajduje się też bez ogonków, a słowa z treści dalej
    assert_eq!(wyniki(&ix, "glosnik"), vec![MUZYKA.to_owned()]);
    assert!(wyniki(&ix, "przegladarke").contains(&MUZYKA.to_owned()));
    assert_eq!(
        wyniki(&ix, "nutki").into_iter().take(1).collect::<Vec<_>>(),
        vec![MUZYKA.to_owned()]
    );
    zapisz_klucze_test(&sk, &[(MUZYKA, &["gdzie leci muzyka"][..], &["grajek"][..])]);
    odswiez_z_test(&mut ix, false, |rel| -> Result<Notatka, Blad> {
        panic!("wczytaj({rel}) przy zmianie samych kluczy")
    })
    .expect("odświeżenie kluczy");
    assert!(!wyniki(&ix, "nutki").contains(&MUZYKA.to_owned()));
    assert_eq!(wyniki(&ix, "grajek"), vec![MUZYKA.to_owned()]);
    fs::remove_file(sk.root.join(PLIK_KLUCZY)).expect("usunięcie pliku kluczy");
    odswiez_z_test(&mut ix, false, |rel| -> Result<Notatka, Blad> {
        panic!("wczytaj({rel}) przy zmianie samych kluczy")
    })
    .expect("odświeżenie bez kluczy");
    assert!(wyniki(&ix, "grajek").is_empty());
    a.wywolania.borrow_mut().clear();
    let bez_wektorow = ix.odswiez_wektory(&a, None, 0.0).expect("wektory bez zmian");
    assert_eq!(bez_wektorow["nowe"].as_i64(), Some(0));
    assert!(a.wywolania.borrow().is_empty());
    let po = {
        let db = ix.baza().expect("baza indeksu");
        wektory_wiersze(db)
    };
    assert_eq!(po, wektory);
    ix.zamknij();
}

#[test]
fn test_stary_indeks_bez_kolumny_kluczy_przebudowuje_sie_raz() {
    let (_katalog, sk) = skarbiec_testowy();
    muzyka(&sk);
    zapisz_klucze_test(&sk, &[(MUZYKA, &["czemu nutki nie grają"][..], &["odtwarzacz"][..])]);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    ix.zamknij();
    {
        let db = Connection::open(sk.stan.join("wiedza.db")).expect("baza indeksu");
        db.execute_batch(
            "
            CREATE TABLE stare AS SELECT sciezka, tytul, streszczenie, tresc, tagi FROM fts;
            DROP TABLE fts;
            CREATE VIRTUAL TABLE fts USING fts5(sciezka UNINDEXED, tytul, streszczenie, tresc, tagi,
                tokenize='unicode61 remove_diacritics 2');
            INSERT INTO fts(sciezka, tytul, streszczenie, tresc, tagi) SELECT * FROM stare;
            DROP TABLE stare;
            DROP TABLE klucze;
            DELETE FROM meta WHERE klucz = 'klucze';
            UPDATE meta SET wartosc = '4' WHERE klucz = 'wersja';
        ",
        )
        .expect("stary indeks");
    }
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    assert_eq!(
        wyniki(&ix, "navidrome").into_iter().take(1).collect::<Vec<_>>(),
        vec![MUZYKA.to_owned()]
    );
    assert!(wyniki(&ix, "odtwarzacz").is_empty());
    odswiez(&mut ix, false);
    assert_eq!(wyniki(&ix, "odtwarzacz"), vec![MUZYKA.to_owned()]);
    {
        let db = ix.baza().expect("baza indeksu");
        let wersja: String = db
            .query_row("SELECT wartosc FROM meta WHERE klucz = 'wersja'", [], |r| r.get(0))
            .expect("wersja");
        assert_eq!(wersja, WERSJA_INDEKSU);
    }
    ix.zamknij();
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    let wynik = odswiez_z_test(&mut ix, false, |rel| -> Result<Notatka, Blad> {
        panic!("druga przebudowa: wczytaj({rel})")
    })
    .expect("odświeżenie bez przebudowy");
    assert_eq!(wynik["zmienione"].as_i64(), Some(0));
    assert_eq!(wyniki(&ix, "odtwarzacz"), vec![MUZYKA.to_owned()]);
    ix.zamknij();
}

#[test]
fn jeden_nieczytelny_plik_nie_zatrzymuje_indeksu() {
    let (_kat, sk) = skarbiec_testowy();
    notatka(
        &sk,
        "pojecia/zepsuta",
        "Zepsuta",
        "Stara treść gwiazda.",
        "pojecie",
        &[],
    );
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    notatka(
        &sk,
        "pojecia/zepsuta",
        "Zepsuta",
        "Nowa treść, której nie da się przeczytać.",
        "pojecie",
        &[],
    );
    notatka(&sk, "pojecia/zdrowa", "Zdrowa", "Nowa treść kometa.", "pojecie", &[]);
    let sk_w = sk.clone();
    odswiez_z_test(&mut ix, false, move |rel| {
        if rel == "pojecia/zepsuta" {
            return Err(Blad::systemu(
                io::Error::from(io::ErrorKind::PermissionDenied),
                Path::new(rel),
            ));
        }
        sk_w.wczytaj(rel)
    })
    .expect("reszta skarbca");
    assert_eq!(wyniki(&ix, "kometa"), ["pojecia/zdrowa"]);
    assert_eq!(wyniki(&ix, "gwiazda"), ["pojecia/zepsuta"]);
}

#[test]
fn notatka_nieczytelna_przy_pelnej_odbudowie_wraca_przy_nastepnym_odswiezeniu() {
    let (_kat, sk) = skarbiec_testowy();
    notatka(&sk, "pojecia/zajeta", "Zajęta", "Treść gwiazda.", "pojecie", &[]);
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    let sk_w = sk.clone();
    odswiez_z_test(&mut ix, true, move |rel| {
        if rel == "pojecia/zajeta" {
            return Err(Blad::systemu(
                io::Error::from(io::ErrorKind::PermissionDenied),
                Path::new(rel),
            ));
        }
        sk_w.wczytaj(rel)
    })
    .expect("reszta skarbca");
    assert!(wyniki(&ix, "gwiazda").is_empty());
    // plik się nie zmienił, tylko znowu daje się czytać
    odswiez(&mut ix, false);
    assert_eq!(wyniki(&ix, "gwiazda"), ["pojecia/zajeta"]);
}

#[test]
fn drugi_proces_czeka_na_odswiezenie_i_nie_dodaje_notatki_drugi_raz() {
    let (_kat, sk) = skarbiec_testowy();
    let mut ix = Indeks::nowy(sk.clone()).expect("indeks");
    odswiez(&mut ix, false);
    notatka(&sk, "pojecia/wspolna", "Wspólna", "Treść kometa.", "pojecie", &[]);
    let plik = ix.baza().expect("baza").path().expect("plik bazy").to_owned();
    let (sk_w, plik_w) = (sk.clone(), plik.clone());
    // w środku odświeżenia drugi proces nie zacznie własnego zapisu: czeka, zamiast wpisać tę samą notatkę obok
    odswiez_z_test(&mut ix, false, move |rel| {
        let drugi = Connection::open(&plik_w).expect("drugie połączenie");
        drugi
            .busy_timeout(std::time::Duration::from_millis(20))
            .expect("limit czekania");
        assert!(
            drugi.execute_batch("BEGIN IMMEDIATE").is_err(),
            "zapis obok trwającego odświeżenia"
        );
        sk_w.wczytaj(rel)
    })
    .expect("odświeżenie");
    let mut drugi = Indeks::nowy(sk).expect("drugi indeks");
    odswiez(&mut drugi, false);
    odswiez(&mut ix, false);
    let ile: i64 = Connection::open(plik)
        .expect("baza")
        .query_row("SELECT COUNT(*) FROM fts WHERE sciezka = 'pojecia/wspolna'", [], |r| {
            r.get(0)
        })
        .expect("liczba");
    assert_eq!(ile, 1);
}

#[test]
fn slowa_z_l_znajduja_sie_takze_bez_ogonkow() {
    let (_kat, sk) = skarbiec_testowy();
    notatka(
        &sk,
        "bledy/sklep",
        "Błąd płatności w sklepie",
        "Główny właściciel musi wyłączyć Łódź.",
        "blad",
        &[],
    );
    let mut ix = Indeks::nowy(sk).expect("indeks");
    odswiez(&mut ix, false);
    for pytanie in [
        "blad",
        "platnosci",
        "wylaczyc",
        "glowny",
        "wlasciciel",
        "lodz",
        "błąd",
        "płatności",
    ] {
        assert_eq!(wyniki(&ix, pytanie), ["bledy/sklep"], "{pytanie}");
    }
}
