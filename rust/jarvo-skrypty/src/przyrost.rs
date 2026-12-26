//! `jarvo skrypt przyrost`: co przybyło w danych Jarva między dwiema chwilami. Dowód, że test nie zostawił śladu.
//!
//! Czyta tylko nazwy, identyfikatory, liczby i odciski; niczego nie zapisuje w danych. Treści rozmów, notatek
//! i kart nie trafiają ani do migawki, ani na ekran (poza tytułami kart i rozmów).

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::{proces, przenosne, sciezki, sqlite};
use rusqlite::Connection;
use serde_json::{Map, Value, json};

const POMOC: &str =
    "Co przybyło w danych Jarva: sesje, rozmowy, notatki, szkice, wyciągi, pamięć, karty, rutyny, skille, oś floty.

    jarvo skrypt przyrost zapisz PRZED.json       migawka przed testem
    jarvo skrypt przyrost porownaj PRZED.json     co przybyło do teraz (albo do drugiej migawki: PRZED.json PO.json)
    jarvo skrypt przyrost -- polecenie …          migawka, polecenie, porównanie

  --dane KATALOG   inne dane niż tej instalacji
  --json           wynik porównania jako JSON

Kod wyjścia porównania: 0 nic nie przybyło, 3 coś przybyło (przy `-- polecenie`: najpierw kod polecenia, gdy nie 0).
Na żywym Jarvie w tym samym czasie pracują też inni: lista nazywa każdą pozycję, więc widać, co jest z testu.
";
const PRZYROST: i32 = 3;
const CZAS_BAZY: Duration = Duration::from_secs(10);

/// Pozycja migawki: odcisk (zmiana = dopisane) i opis dla człowieka.
type Pozycje = BTreeMap<String, (String, String)>;
pub(crate) type Migawka = BTreeMap<String, Pozycje>;

fn zle(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst.into())
}

/// Dokłada wiersze zapytania `klucz, odcisk, opis`. Brak bazy albo tabeli to brak pozycji; baza nieczytelna to błąd,
/// bo pominięte źródło udawałoby zero przyrostu.
fn z_bazy(wynik: &mut Pozycje, baza: &Path, przedrostek: &str, sql: &str) -> Result<(), Blad> {
    if !baza.is_file() {
        return Ok(());
    }
    let blad = |e: rusqlite::Error| zle(format!("{}: {e}", baza.display()));
    let db = sqlite::otworz_ro(baza, CZAS_BAZY).map_err(blad)?;
    czytaj(&db, wynik, przedrostek, sql).or_else(|e| match e {
        e if e.to_string().contains("no such table") => Ok(()),
        e => Err(blad(e)),
    })
}

fn czytaj(db: &Connection, wynik: &mut Pozycje, przedrostek: &str, sql: &str) -> rusqlite::Result<()> {
    let mut zapytanie = db.prepare(sql)?;
    let mut wiersze = zapytanie.query([])?;
    while let Some(w) = wiersze.next()? {
        let klucz: String = w.get(0)?;
        wynik.insert(format!("{przedrostek}{klucz}"), (w.get(1)?, w.get(2)?));
    }
    Ok(())
}

fn katalogi(p: &Path) -> Vec<PathBuf> {
    let mut lista: Vec<PathBuf> = fs::read_dir(p)
        .into_iter()
        .flatten()
        .flatten()
        .map(|w| w.path())
        .filter(|p| p.is_dir())
        .collect();
    lista.sort();
    lista
}

fn odcisk_pliku(p: &Path) -> String {
    fs::read(p).map_or_else(
        |_| "nieczytelny".to_owned(),
        |b| sha256_hex(&b).chars().take(16).collect(),
    )
}

/// Pliki drzewa, które przechodzą `wybor(ścieżka względna)`, z odciskiem treści. Ukryte katalogi (`.git`) pomija.
fn z_plikow(korzen: &Path, wybor: &mut dyn FnMut(&str, &Path)) {
    fn wejdz(korzen: &Path, p: &Path, wybor: &mut dyn FnMut(&str, &Path)) {
        for w in fs::read_dir(p).into_iter().flatten().flatten() {
            if w.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            let Ok(typ) = w.file_type() else { continue };
            let sciezka = w.path();
            if typ.is_dir() {
                wejdz(korzen, &sciezka, wybor);
            } else if typ.is_file()
                && let Ok(rel) = sciezka.strip_prefix(korzen)
            {
                wybor(&rel.to_string_lossy().replace('\\', "/"), &sciezka);
            }
        }
    }
    wejdz(korzen, korzen, wybor);
}

/// Migawka katalogu danych (`<dane>`, HERMES_HOME Jarva).
pub(crate) fn migawka(dane: &Path) -> Result<Migawka, Blad> {
    if !dane.join("jarvo").is_dir() {
        return Err(zle(format!("{} to nie są dane Jarva", dane.display())));
    }
    let mut m = Migawka::new();
    let mut profile = vec![(String::new(), dane.to_path_buf())];
    profile.extend(katalogi(&dane.join("profiles")).into_iter().map(|p| {
        let nazwa = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
        (nazwa + "/", p)
    }));
    let [mut sesje, mut pamiec, mut rutyny, mut skille, mut czeka] = [const { Pozycje::new() }; 5];
    for (nazwa, p) in &profile {
        z_bazy(
            &mut sesje,
            &p.join("state.db"),
            nazwa,
            "SELECT id, CAST(COALESCE(message_count, 0) AS TEXT), \
             source || ', ' || strftime('%d.%m %H:%M', started_at, 'unixepoch', 'localtime') FROM sessions",
        )?;
        z_plikow(&p.join("memories"), &mut |rel, plik| {
            if rel.ends_with(".md") {
                pamiec.insert(format!("{nazwa}{rel}"), (odcisk_pliku(plik), String::new()));
            }
        });
        z_plikow(&p.join("skills"), &mut |rel, plik| {
            if rel.ends_with("SKILL.md") {
                skille.insert(format!("{nazwa}{rel}"), (odcisk_pliku(plik), String::new()));
            }
        });
        z_plikow(&p.join("pending"), &mut |rel, plik| {
            czeka.insert(format!("{nazwa}{rel}"), (odcisk_pliku(plik), String::new()));
        });
        let zadania = fs::read(p.join("cron").join("jobs.json"))
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok());
        for z in zadania.iter().filter_map(|z| z.get("jobs")?.as_array()).flatten() {
            let pole = |k: &str| z.get(k).and_then(Value::as_str).unwrap_or_default().to_owned();
            rutyny.insert(format!("{nazwa}{}", pole("id")), (String::new(), pole("name")));
        }
    }
    let mut karty = Pozycje::new();
    let sql_kart = "SELECT id, status, COALESCE(assignee, '') || ': ' || title FROM tasks";
    z_bazy(&mut karty, &dane.join("kanban.db"), "", sql_kart)?;
    for tablica in katalogi(&dane.join("kanban").join("boards")) {
        let slug = tablica.file_name().unwrap_or_default().to_string_lossy().into_owned() + "/";
        z_bazy(&mut karty, &tablica.join("kanban.db"), &slug, sql_kart)?;
    }
    let stan = dane.join("jarvo").join("state");
    let [mut rozmowy, mut os, mut raporty, mut bufor, mut przypomnienia] = [const { Pozycje::new() }; 5];
    z_bazy(
        &mut rozmowy,
        &stan.join("rozmowy.db"),
        "",
        "SELECT w.id, (SELECT count(*) FROM wpisy e WHERE e.watek_id = w.id) || '/' || \
         (SELECT count(*) FROM przebiegi p WHERE p.watek_id = w.id), w.tytul FROM watki w \
         UNION ALL SELECT 'sesja ' || agent || ' ' || sesja_id, '', 'po usuniętej rozmowie' FROM sesje \
         WHERE watek_id IS NULL",
    )?;
    z_bazy(
        &mut os,
        &stan.join("os-floty.db"),
        "",
        "SELECT id, stan, tytul FROM zadania",
    )?;
    z_bazy(
        &mut raporty,
        &stan.join("raporty.db"),
        "",
        "SELECT id, '', nazwa FROM raporty",
    )?;
    z_plikow(&stan.join("wiedza-bufor"), &mut |rel, plik| {
        if rel.ends_with(".json") {
            bufor.insert(rel.to_owned(), (odcisk_pliku(plik), String::new()));
        }
    });
    if let Ok(tekst) = fs::read(stan.join("wiedza-przypomnienia.jsonl")) {
        let ile = tekst.iter().filter(|b| **b == b'\n').count();
        przypomnienia.insert(
            "wiedza-przypomnienia.jsonl".to_owned(),
            (ile.to_string(), String::new()),
        );
    }
    let [mut szkice, mut wyciagi, mut notatki, mut pliki] = [const { Pozycje::new() }; 4];
    z_plikow(&dane.join("jarvo").join("knowledge"), &mut |rel, plik| {
        let cel = if rel.starts_with("skrzynka/") {
            &mut szkice
        } else if rel.starts_with("zrodla/rozmowy/") || rel.starts_with("zrodla/karty/") {
            &mut wyciagi
        } else {
            &mut notatki
        };
        cel.insert(rel.to_owned(), (odcisk_pliku(plik), String::new()));
    });
    z_plikow(&dane.join("jarvo").join("inbox"), &mut |rel, _| {
        pliki.insert(rel.to_owned(), (String::new(), String::new()));
    });
    for (nazwa, pozycje) in [
        ("sesje Hermesa", sesje),
        ("rozmowy panelu", rozmowy),
        ("notatki", notatki),
        ("szkice", szkice),
        ("wyciągi", wyciagi),
        ("bufor wyciągów", bufor),
        ("pamięć agentów", pamiec),
        ("czeka na zgodę", czeka),
        ("skille", skille),
        ("karty", karty),
        ("rutyny", rutyny),
        ("aktualizacje", raporty),
        ("oś floty", os),
        ("dziennik przypomnień", przypomnienia),
        ("pliki w inboxie", pliki),
    ] {
        m.insert(nazwa.to_owned(), pozycje);
    }
    Ok(m)
}

#[derive(Default)]
struct Roznica {
    nowe: Vec<(String, String)>,
    dopisane: Vec<(String, String)>,
    zniklo: usize,
}

fn roznice(przed: &Migawka, po: &Migawka) -> BTreeMap<String, Roznica> {
    let puste = Pozycje::new();
    po.iter()
        .map(|(kategoria, teraz)| {
            let dawniej = przed.get(kategoria).unwrap_or(&puste);
            let mut r = Roznica {
                zniklo: dawniej.keys().filter(|k| !teraz.contains_key(*k)).count(),
                ..Roznica::default()
            };
            for (klucz, (odcisk, opis)) in teraz {
                match dawniej.get(klucz) {
                    None => r.nowe.push((klucz.clone(), opis.clone())),
                    Some((dawny, _)) if dawny != odcisk => r.dopisane.push((klucz.clone(), opis.clone())),
                    Some(_) => {}
                }
            }
            (kategoria.clone(), r)
        })
        .collect()
}

fn przybylo(r: &BTreeMap<String, Roznica>) -> usize {
    r.values().map(|r| r.nowe.len() + r.dopisane.len()).sum()
}

/// Różnica dwóch migawek dla człowieka.
#[cfg(target_os = "linux")]
pub(crate) fn pokaz(przed: &Migawka, po: &Migawka) {
    wypisz(&roznice(przed, po), po);
}

fn wypisz(r: &BTreeMap<String, Roznica>, po: &Migawka) {
    for (kategoria, d) in r {
        println!(
            "{kategoria:<22} nowe {:>4}  dopisane {:>4}  usunięte {:>4}  razem teraz {}",
            d.nowe.len(),
            d.dopisane.len(),
            d.zniklo,
            po[kategoria].len()
        );
        for (znak, lista) in [("+", &d.nowe), ("~", &d.dopisane)] {
            for (klucz, opis) in lista {
                println!("    {znak} {klucz}{}{opis}", if opis.is_empty() { "" } else { "  " });
            }
        }
    }
    match przybylo(r) {
        0 => println!("ZERO PRZYROSTU"),
        n => println!("PRZYBYŁO: {n}"),
    }
}

fn do_json(m: &Migawka) -> Value {
    json!({"wersja": 1, "kategorie": m})
}

fn z_pliku(p: &Path) -> Result<Migawka, Blad> {
    let tekst = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    serde_json::from_slice::<Value>(&tekst)
        .ok()
        .and_then(|v| serde_json::from_value(v.get("kategorie")?.clone()).ok())
        .ok_or_else(|| zle(format!("{} to nie jest migawka przyrostu", p.display())))
}

fn wykonaj(argv: &[String]) -> Result<i32, Blad> {
    let (opcje, polecenie) = match argv.iter().position(|a| a == "--") {
        Some(i) => (&argv[..i], Some(&argv[i + 1..])),
        None => (argv, None),
    };
    let (mut dane, mut jako_json, mut reszta) = (None, false, Vec::new());
    let mut i = opcje.iter();
    while let Some(a) = i.next() {
        match a.as_str() {
            "-h" | "--help" => {
                print!("{POMOC}");
                return Ok(0);
            }
            "--dane" => dane = Some(PathBuf::from(i.next().ok_or_else(|| zle("--dane: podaj katalog"))?)),
            "--json" => jako_json = true,
            a if a.starts_with('-') => return Err(zle(format!("nieznana opcja {a}"))),
            a => reszta.push(PathBuf::from(a)),
        }
    }
    let dane = match dane {
        Some(d) => d,
        None => sciezki::uklad(&Proces)?.dane,
    };
    let (przed, po, kod) = match (reszta.split_first(), polecenie) {
        (Some((co, [cel])), None) if co == Path::new("zapisz") => {
            let m = migawka(&dane)?;
            przenosne::zapisz_tekst(cel, &do_json(&m).to_string(), Some(0o600))?;
            println!(
                "{}: {} pozycji",
                cel.display(),
                m.values().map(BTreeMap::len).sum::<usize>()
            );
            return Ok(0);
        }
        (Some((co, [przed])), None) if co == Path::new("porownaj") => (z_pliku(przed)?, migawka(&dane)?, 0),
        (Some((co, [przed, po])), None) if co == Path::new("porownaj") => (z_pliku(przed)?, z_pliku(po)?, 0),
        (None, Some([program, argumenty @ ..])) => {
            let przed = migawka(&dane)?;
            let status = Command::new(program)
                .args(argumenty)
                .status()
                .map_err(|e| Blad::systemu(e, Path::new(program)))?;
            (przed, migawka(&dane)?, proces::kod(status))
        }
        _ => {
            eprint!("{POMOC}");
            return Ok(2);
        }
    };
    let r = roznice(&przed, &po);
    if jako_json {
        let lista = |l: &[(String, String)]| l.iter().map(|(k, o)| json!([k, o])).collect::<Vec<_>>();
        let kategorie: Map<String, Value> = r
            .iter()
            .map(|(k, d)| {
                (
                    k.clone(),
                    json!({"nowe": lista(&d.nowe), "dopisane": lista(&d.dopisane), "usuniete": d.zniklo}),
                )
            })
            .collect();
        println!("{}", json!({"przybylo": przybylo(&r), "kategorie": kategorie}));
    } else {
        wypisz(&r, &po);
    }
    Ok(match (kod, przybylo(&r)) {
        (0, 0) => 0,
        (0, _) => PRZYROST,
        (kod, _) => kod,
    })
}

pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match wykonaj(argv) {
        Ok(kod) => kod,
        Err(e) => {
            eprintln!("przyrost: {e}");
            2
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn baza(p: &Path, sql: &str) {
        fs::create_dir_all(p.parent().unwrap()).unwrap();
        Connection::open(p).unwrap().execute_batch(sql).unwrap();
    }

    #[test]
    fn kazdy_slad_testu_jest_na_liscie() {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        let jarvo = dane.join("jarvo");
        let profil = dane.join("profiles/jarvo");
        baza(
            &profil.join("state.db"),
            "CREATE TABLE sessions (id TEXT, source TEXT, started_at REAL, message_count INTEGER);
             INSERT INTO sessions VALUES ('stara', 'cli', 1, 2);",
        );
        baza(
            &dane.join("kanban.db"),
            "CREATE TABLE tasks (id TEXT, status TEXT, assignee TEXT, title TEXT);",
        );
        baza(
            &jarvo.join("state/rozmowy.db"),
            "CREATE TABLE watki (id TEXT, tytul TEXT); CREATE TABLE wpisy (watek_id TEXT);
             CREATE TABLE przebiegi (watek_id TEXT); CREATE TABLE sesje (agent TEXT, sesja_id TEXT, watek_id TEXT);",
        );
        for (rel, tekst) in [
            ("knowledge/INDEX.md", "a"),
            ("knowledge/.git/HEAD", "x"),
            ("knowledge/skrzynka/stary.md", "s"),
        ] {
            let p = jarvo.join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, tekst).unwrap();
        }
        let przed = migawka(dane).unwrap();
        assert_eq!(przybylo(&roznice(&przed, &migawka(dane).unwrap())), 0);

        let wykonaj_sql = |p: PathBuf, sql: &str| Connection::open(p).unwrap().execute_batch(sql).unwrap();
        wykonaj_sql(
            profil.join("state.db"),
            "UPDATE sessions SET message_count = 4; INSERT INTO sessions VALUES ('nowa', 'tool', 2, 2);",
        );
        wykonaj_sql(
            dane.join("kanban.db"),
            "INSERT INTO tasks VALUES ('t_1', 'ready', 'jarvo-web', 'Test');",
        );
        wykonaj_sql(
            jarvo.join("state/rozmowy.db"),
            "INSERT INTO watki VALUES ('w_1', 'T'); INSERT INTO sesje VALUES ('jarvo', 's', NULL);",
        );
        fs::write(jarvo.join("knowledge/.git/HEAD"), "y").unwrap();
        fs::create_dir_all(profil.join("memories")).unwrap();
        fs::write(profil.join("memories/MEMORY.md"), "fakt").unwrap();
        fs::write(jarvo.join("knowledge/skrzynka/nowy.md"), "s").unwrap();
        fs::remove_file(jarvo.join("knowledge/skrzynka/stary.md")).unwrap();
        fs::create_dir_all(jarvo.join("knowledge/zrodla/rozmowy")).unwrap();
        fs::write(jarvo.join("knowledge/zrodla/rozmowy/w.md"), "s").unwrap();

        let r = roznice(&przed, &migawka(dane).unwrap());
        let klucze = |l: &[(String, String)]| l.iter().map(|(k, _)| k.clone()).collect::<Vec<_>>();
        assert_eq!(klucze(&r["sesje Hermesa"].nowe), ["jarvo/nowa"]);
        assert_eq!(klucze(&r["sesje Hermesa"].dopisane), ["jarvo/stara"]);
        assert_eq!(r["karty"].nowe, [("t_1".to_owned(), "jarvo-web: Test".to_owned())]);
        assert_eq!(klucze(&r["rozmowy panelu"].nowe), ["sesja jarvo s", "w_1"]);
        assert_eq!(klucze(&r["pamięć agentów"].nowe), ["jarvo/MEMORY.md"]);
        assert_eq!(
            (klucze(&r["szkice"].nowe), r["szkice"].zniklo),
            (vec!["skrzynka/nowy.md".to_owned()], 1)
        );
        assert_eq!(klucze(&r["wyciągi"].nowe), ["zrodla/rozmowy/w.md"]);
        assert_eq!(przybylo(&r), 8);
    }

    #[test]
    fn nieczytelna_baza_nie_udaje_zera() {
        let t = Katalog::nowy();
        fs::create_dir_all(t.sciezka().join("jarvo")).unwrap();
        fs::write(
            t.sciezka().join("state.db"),
            "to nie jest baza, tylko tekst dłuższy niż nagłówek".repeat(40),
        )
        .unwrap();
        assert!(migawka(t.sciezka()).is_err());
    }
}
