//! Redaktor Aktualizacji po stronie panelu: sprawy w `raporty.db`, wywołanie modelu w tle i trasy `/aktualizacje`.
//! Sito, prompt i sprawdzanie odpowiedzi: `jarvo_logika_panelu::hq_redaktor`.

use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::path::Path;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jarvo_logika_panelu::hq_redaktor::{
    self as red, Dopisek, Karta, Miejsce, Praca as PracaPoOdpowiedzi, Pytanie, Sprawa, Stan, Tekst, Tlo, Wpis,
};
use jarvo_logika_panelu::hq_sedzia as sedzia;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};

use super::{Archiwum, BladArchiwum, streszczenie};

mod brief;

pub(super) const SCHEMAT_BRIEFOW: &str = brief::SCHEMAT;
pub(super) const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS sprawy (
  id INTEGER PRIMARY KEY, stan TEXT NOT NULL, karta TEXT NOT NULL, od REAL NOT NULL, zmieniona REAL NOT NULL,
  odlozona_do REAL, obejrzana REAL NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS losy (raport_id TEXT PRIMARY KEY, los TEXT NOT NULL, sprawa INTEGER, at REAL NOT NULL);
CREATE INDEX IF NOT EXISTS losy_sprawa ON losy (sprawa);
CREATE TABLE IF NOT EXISTS zlecenia (
  id INTEGER PRIMARY KEY, profil TEXT NOT NULL, pytanie TEXT NOT NULL, zasada TEXT NOT NULL, at REAL NOT NULL,
  klucz TEXT NOT NULL, wyslane REAL);
CREATE TABLE IF NOT EXISTS wyciszone (id INTEGER PRIMARY KEY, tekst TEXT NOT NULL, at REAL NOT NULL);
"#;

const DZIEN_S: f64 = 86400.0;
/// Pierwszy bieg po wgraniu układa tylko świeże wpisy, starsze idą od razu do Historii.
const SWIEZE_S: f64 = 1.5 * DZIEN_S;
/// Załatwione i wygasłe sprawy zostają w pytaniu do modelu tyle, żeby powtórka nie wróciła jako nowa.
const PAMIEC_SPRAW_S: f64 = 14.0 * DZIEN_S;
/// Zwykle 10 do 40 sekund; dłużej tylko wtedy, gdy dostawca milczy i pytanie przechodzi do następnego.
const CZAS_MODELU: Duration = Duration::from_secs(180);
const TOKENY: i64 = 12_000;
/// Cisza po ostatnim wpisie, po której redaktor rusza (poranne raporty przychodzą seriami), i najdłuższe czekanie.
const CISZA_S: f64 = 180.0;
const CZEKA_MAKS_S: f64 = 1200.0;
const PONOW_S: f64 = 600.0;
/// Tyle razy najwyżej model poprawia odpowiedź po uwagach kodu.
const POPRAWEK: usize = 2;
/// Tyle poleceń najwyżej w dobie idzie do agentów bez właściciela.
const ZLECEN_DZIENNIE: i64 = 6;

pub(super) struct Wejscie {
    wpisy: Vec<Wpis>,
    /// Identyfikatory wpisów z nieudanych biegów.
    bledy: HashSet<String>,
    pelne: HashMap<String, String>,
    sprawy: Vec<Sprawa>,
    dopiski: Vec<Dopisek>,
    wyciszone: Vec<String>,
    tlo: Tlo,
    /// Wpisy, z których pochodzą zdania i pytania otwartych spraw: sędzia sprawdza stare karty razem z nowymi.
    dawne: Vec<Wpis>,
}

fn sprawy(db: &Connection, od: f64) -> Result<Vec<(Sprawa, f64)>, BladArchiwum> {
    let mut stmt = db.prepare(
        "SELECT id, stan, karta, od, zmieniona, odlozona_do, obejrzana FROM sprawy \
         WHERE stan != 'zalatwiona' OR zmieniona >= ? ORDER BY id",
    )?;
    let wiersze = stmt.query_map([od], |r| {
        Ok((
            Sprawa {
                id: r.get(0)?,
                stan: Stan::z_nazwy(&r.get::<_, String>(1)?),
                karta: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                od: r.get(3)?,
                zmieniona: r.get(4)?,
                odlozona_do: r.get(5)?,
            },
            r.get(6)?,
        ))
    })?;
    Ok(wiersze.collect::<Result<_, _>>()?)
}

/// Kiedy redaktor ostatnio ułożył listę.
fn ulozone_at(db: &Connection) -> Result<Option<f64>, BladArchiwum> {
    let t: Option<String> = db
        .query_row("SELECT wartosc FROM stan WHERE klucz = 'ulozone_at'", [], |r| r.get(0))
        .optional()?;
    Ok(t.and_then(|t| t.parse().ok()))
}

fn los(db: &Connection, id: &str, los: &str, sprawa: Option<i64>, at: f64) -> Result<(), BladArchiwum> {
    db.execute(
        "INSERT INTO losy (raport_id, los, sprawa, at) VALUES (?, ?, ?, ?) \
         ON CONFLICT(raport_id) DO UPDATE SET los = excluded.los, sprawa = excluded.sprawa, at = excluded.at",
        params![id, los, sprawa, at],
    )?;
    Ok(())
}

fn zapisz_sprawe(db: &Connection, s: &Sprawa) -> Result<i64, BladArchiwum> {
    let karta = serde_json::to_string(&s.karta).map_err(|e| BladArchiwum::Inne(e.to_string()))?;
    let id = (s.id > 0).then_some(s.id);
    db.execute(
        "INSERT INTO sprawy (id, stan, karta, od, zmieniona, odlozona_do) VALUES (?, ?, ?, ?, ?, ?) \
         ON CONFLICT(id) DO UPDATE SET stan = excluded.stan, karta = excluded.karta, zmieniona = excluded.zmieniona, \
         odlozona_do = excluded.odlozona_do",
        params![id, s.stan.nazwa(), karta, s.od, s.zmieniona, s.odlozona_do],
    )?;
    Ok(id.unwrap_or_else(|| db.last_insert_rowid()))
}

/// Wiadomości właściciela z rozmów panelu od podanej chwili i jego decyzje, które przekazał Operator (bez wiadomości
/// automatów w nawiasie kwadratowym). Same jego słowa: cytat pytania nad odpowiedzią „Nie” napisał agent, a wklejony mail
/// ktoś obcy.
fn dopiski(rozmowy: &Path, od: f64) -> Vec<Dopisek> {
    let odczyt = || -> rusqlite::Result<Vec<Dopisek>> {
        let db = do_odczytu(rozmowy)?;
        let mut stmt = db.prepare(
            "SELECT w.utworzony_at, t.koordynator, COALESCE(json_extract(w.dane, '$.wlasne'), w.tekst) FROM wpisy w JOIN watki t ON t.id = w.watek_id \
             WHERE w.rodzaj = 'wlasciciel' AND w.utworzony_at >= ? AND (w.tekst NOT LIKE '[%' OR w.tekst LIKE '[Operator%') \
             ORDER BY w.utworzony_at DESC LIMIT 4000",
        )?;
        let wiersze = stmt.query_map([od], |r| {
            Ok(Dopisek {
                ts: r.get(0)?,
                do_kogo: r.get::<_, Option<String>>(1)?.unwrap_or_default(),
                tekst: jego_slowa(&r.get::<_, String>(2)?),
            })
        })?;
        let mut slowa: Vec<Dopisek> = wiersze.collect::<Result<_, _>>()?;
        slowa.retain(|d| !d.tekst.is_empty());
        Ok(slowa)
    };
    odczyt().unwrap_or_default()
}

fn jego_slowa(tekst: &str) -> String {
    let bez_cytatu: Vec<&str> = tekst.lines().filter(|l| !l.trim_start().starts_with('>')).collect();
    let tekst = bez_cytatu.join("\n");
    // decyzję przekazaną przez Operatora pisze Operator, pełnymi zdaniami
    if tekst.starts_with("[Operator") {
        return tekst.trim().to_owned();
    }
    jarvo_wiedza::doslownie::bez_bloku(&tekst).trim().to_owned()
}

type Pytaj<'a> = &'a mut dyn FnMut(&str, &str) -> Result<String, String>;

/// Karty z nowych wpisów, po sprawdzeniu przez kod i najwyżej dwóch poprawkach modelu.
fn uloz(w: &Wejscie, teraz: f64, pytaj: Pytaj<'_>) -> Result<red::Wynik, String> {
    let pytanie = red::pytanie(teraz, &w.wpisy, &w.sprawy, &w.dopiski, &w.wyciszone, &w.tlo);
    let przyjmij = |o: &str| {
        let mut wynik = red::przyjmij(
            o,
            teraz,
            &w.wpisy,
            &w.pelne,
            &w.sprawy,
            &w.dopiski,
            w.tlo.zasada_ogolna(),
        )?;
        for (_, k) in &mut wynik.karty {
            let zrodla: Vec<&str> = k
                .zrodla
                .iter()
                .filter_map(|z| w.pelne.get(z))
                .map(String::as_str)
                .collect();
            red::popraw_jednostki(k, &zrodla);
        }
        // straty na papierze to nie jego pieniądze
        wynik
            .karty
            .retain(|(_, k)| k.rodzaj == "decyzja" || !w.tlo.na_papierze.contains(&k.profil));
        let uwagi = red::uwagi(o, teraz, &wynik, &w.sprawy, &w.wpisy);
        Ok::<_, String>((wynik, uwagi))
    };
    let mut o = pytaj(red::SYSTEM, &pytanie)?;
    // zepsuty JSON zdarza się raz na kilkadziesiąt odpowiedzi
    let (mut wynik, mut uwagi) = match przyjmij(&o) {
        Ok(p) => p,
        Err(_) => {
            o = pytaj(red::SYSTEM, &pytanie)?;
            przyjmij(&o)?
        }
    };
    let zgubione = |x: &red::Wynik| red::nie_do_pominiecia(x, &w.sprawy, &w.wpisy).len();
    for runda in 0..POPRAWEK {
        let mut do_modelu = uwagi.clone();
        do_modelu.extend(red::oddane(&wynik));
        do_modelu.extend(red::juz_podane(&wynik, &w.dopiski));
        if runda > 0 {
            do_modelu.extend(red::nie_do_pominiecia(&wynik, &w.sprawy, &w.wpisy));
        } else {
            do_modelu.extend(red::pominiete(&pytania_agentow(&w.wpisy), &wynik, &w.sprawy, &w.wpisy));
        }
        if do_modelu.is_empty() {
            break;
        }
        // poprawka, która się nie udała albo łamie więcej zasad, nie psuje poprzedniej odpowiedzi
        let poprawiona =
            pytaj(red::SYSTEM, &red::poprawka(&pytanie, &o, &do_modelu)).and_then(|p| Ok((przyjmij(&p)?, p)));
        match poprawiona {
            Ok(((nowy, zostalo), p)) if zostalo.len() + zgubione(&nowy) <= uwagi.len() + zgubione(&wynik) => {
                (wynik, uwagi, o) = (nowy, zostalo, p);
            }
            // model nie odpowiedział albo oddał zepsuty JSON: druga próba, bo bez poprawki ginie na przykład przypomnienie
            Err(_) => {}
            Ok(_) => break,
        }
    }
    Ok(wynik)
}

/// Sędzia nad nowymi kartami i tymi, które już stoją. Zwraca stare karty, z których coś zdjął.
fn osadz(w: &Wejscie, wynik: &mut red::Wynik, teraz: f64, pytaj: Pytaj<'_>) -> Result<Vec<(i64, Karta)>, String> {
    let nowe = std::mem::take(&mut wynik.karty);
    let zamkniete: Vec<i64> = wynik.zamkniete.iter().map(|(id, _)| *id).collect();
    let stare: Vec<(i64, Karta)> = w
        .sprawy
        .iter()
        .filter(|s| matches!(red::miejsce(s, teraz), Miejsce::Wierzch | Miejsce::Dawno))
        .filter(|s| !zamkniete.contains(&s.id) && !nowe.iter().any(|(id, _)| *id == Some(s.id)))
        .filter_map(|s| Some((s.id, red::aktualna(&s.karta, teraz)?)))
        .collect();
    // zadanie, które po awarii oddało normalny raport, działa: bez pytania modelu
    let (minely, stare): (Vec<_>, Vec<_>) = stare.into_iter().partition(|(_, k)| {
        let zrodla: Vec<&Wpis> = w.dawne.iter().filter(|x| k.zrodla.contains(&x.id)).collect();
        red::awaria_minela(k, &zrodla, &w.wpisy)
    });
    wynik
        .zamkniete
        .extend(minely.iter().map(|(id, _)| (*id, Stan::Zalatwiona)));
    let nowe: Vec<(Option<i64>, Karta)> = nowe
        .into_iter()
        .filter_map(|(id, k)| {
            let aktualna = red::aktualna(&k, teraz);
            if aktualna.is_none() {
                wynik.odrzucone.push(format!("po terminie: {}", k.tytul.pl));
            }
            Some((id, aktualna?))
        })
        .collect();
    // pytanie, na które już odpowiedział, za chwilę zejdzie z karty, a agent ma dostać tę odpowiedź
    for k in nowe.iter().map(|(_, k)| k).chain(stare.iter().map(|(_, k)| k)) {
        wynik.zlecenia.extend(red::znane_fakty(k, &w.dopiski));
    }
    let bez_odpuszczonych = |k: &Karta| {
        let zrodla: Vec<&str> = k
            .zrodla
            .iter()
            .filter_map(|id| w.pelne.get(id))
            .map(String::as_str)
            .collect();
        red::bez_odpuszczonych(k, &w.dopiski, &zrodla)
    };
    // sprawa, którą właściciel odpuścił po imieniu, nie czeka na zdanie modelu
    let stare: Vec<(i64, Karta, Karta)> = stare
        .into_iter()
        .filter_map(|(id, k)| match bez_odpuszczonych(&k) {
            Some(po) => Some((id, k, po)),
            None => {
                wynik.zamkniete.push((id, Stan::Zalatwiona));
                None
            }
        })
        .collect();
    let mut nowe: Vec<(Option<i64>, Karta)> = nowe
        .into_iter()
        .filter_map(|(id, k)| {
            let po = bez_odpuszczonych(&k);
            if po.is_none() {
                wynik.odrzucone.push(format!("odpuścił to: {}", k.tytul.pl));
                wynik.zamkniete.extend(id.map(|id| (id, Stan::Zalatwiona)));
            }
            Some((id, po?))
        })
        .collect();
    wynik.zlecenia.retain(|z| !red::odpuszczone(&z.pytanie, &w.dopiski));
    if nowe.is_empty() && stare.is_empty() {
        return Ok(Vec::new());
    }
    let wpisy: Vec<Wpis> = w
        .wpisy
        .iter()
        .chain(&w.dawne)
        .map(|x| Wpis {
            tekst: w.pelne.get(&x.id).cloned().unwrap_or_default(),
            ..x.clone()
        })
        .collect();
    let zamowiona = |k: &Karta| {
        k.zrodla
            .iter()
            .any(|z| wpisy.iter().any(|x| x.id == *z && x.przypomnienie))
    };
    let karty: Vec<sedzia::DoOceny<'_>> = nowe
        .iter()
        .map(|(_, k)| k)
        .chain(stare.iter().map(|(.., k)| k))
        .map(|k| sedzia::DoOceny {
            karta: k,
            przypomnienie: zamowiona(k),
        })
        .collect();
    let pytanie = sedzia::pytanie(teraz, &karty, &wpisy, &w.dopiski, &w.tlo);
    let zastosuj = |o: &str, utrzymane: &HashSet<(usize, usize)>| {
        sedzia::zastosuj(o, &karty, &wpisy, &w.dopiski, &w.tlo, utrzymane)
    };
    let mut raz = || pytaj(sedzia::SYSTEM, &pytanie).and_then(|o| Ok((zastosuj(&o, &HashSet::new())?, o)));
    let (mut oceny, odpowiedz) = raz().or_else(|_| raz())?;
    // zdjęcie to możliwa zgubiona sprawa, więc schodzi dopiero, gdy drugi sędzia zdejmie to samo
    if oceny.iter().any(|o| !o.zdjete.is_empty()) {
        let (drugie, _) = raz().or_else(|_| raz())?;
        let utrzymane = sedzia::niezgodne(&oceny, &drugie);
        if !utrzymane.is_empty() {
            wynik
                .odrzucone
                .push(format!("sędziowie niezgodni, zostaje: {utrzymane:?}"));
            oceny = zastosuj(&odpowiedz, &utrzymane)?;
        }
    }
    let stare_oceny = oceny.split_off(nowe.len());
    for ((id, _), o) in nowe.drain(..).zip(oceny) {
        match (o.karta, id) {
            (Some(k), id) => wynik.karty.push((id, k)),
            (None, Some(id)) => wynik.zamkniete.push((id, Stan::Zalatwiona)),
            (None, None) => {}
        }
        wynik.zlecenia.extend(o.zlecenia);
        wynik
            .odrzucone
            .extend(o.powody.into_iter().map(|p| format!("sędzia: {p}")));
    }
    let mut poprawione = Vec::new();
    for ((id, stara, _), o) in stare.iter().zip(stare_oceny) {
        match o.karta {
            None => wynik.zamkniete.push((*id, Stan::Zalatwiona)),
            Some(k) if k != *stara => poprawione.push((*id, k)),
            Some(_) => {}
        }
        wynik.zlecenia.extend(o.zlecenia);
        wynik
            .odrzucone
            .extend(o.powody.into_iter().map(|p| format!("sędzia (stara karta): {p}")));
    }
    Ok(poprawione)
}

fn dane_zlecenia(db: &Connection, profil: &str, od: f64) -> Result<Vec<String>, BladArchiwum> {
    let mut stmt = db.prepare("SELECT pytanie FROM zlecenia WHERE profil = ? AND at >= ?")?;
    let wiersze = stmt.query_map(params![profil, od], |r| r.get(0))?;
    Ok(wiersze.collect::<Result<_, _>>()?)
}

/// Klucz wiadomości: po nim panel znajduje pracę agenta, a powtórne wysłanie nie robi drugiej wiadomości.
fn klucz_wiadomosci() -> String {
    let mut b = [0u8; 16];
    // bez źródła losowości nie ruszyłby cały panel (klucze sesji), więc błędu tu nie ma
    let _ = getrandom::getrandom(&mut b);
    format!("akt-{}", b.iter().map(|x| format!("{x:02x}")).collect::<String>())
}

/// Nazwy agentów z panelu dla tych, o których są wpisy.
fn nazwy_agentow(rozmowy: &Path, agenci: &[&str]) -> Vec<String> {
    let odczyt = || -> rusqlite::Result<Vec<(String, String)>> {
        let db = do_odczytu(rozmowy)?;
        let mut stmt = db.prepare("SELECT cel, nazwa FROM rozmowcy WHERE usuniety_at IS NULL ORDER BY cel")?;
        let wiersze = stmt.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?;
        wiersze.collect()
    };
    let nazwy = odczyt().unwrap_or_default();
    nazwy
        .into_iter()
        .filter(|(cel, _)| agenci.contains(&cel.as_str()))
        .map(|(cel, nazwa)| format!("{cel} to {nazwa}"))
        .collect()
}

/// Zadania z tablicy, które istniały o tej porze: stan, agent i tytuł.
fn zadania(kanban: &Path, teraz: f64) -> Vec<String> {
    let odczyt = || -> rusqlite::Result<Vec<String>> {
        let db = do_odczytu(kanban)?;
        let mut stmt = db.prepare(
            "SELECT title, COALESCE(assignee, ''), status, created_at, completed_at FROM tasks \
             WHERE created_at <= ? AND created_at >= ? ORDER BY created_at DESC LIMIT 400",
        )?;
        let wiersze = stmt.query_map([teraz, teraz - 3.0 * PAMIEC_SPRAW_S], |r| {
            let (tytul, kto, stan, koniec): (String, String, String, Option<f64>) =
                (r.get(0)?, r.get(1)?, r.get(2)?, r.get(4)?);
            let stan = match koniec {
                Some(t) if t <= teraz => format!("zrobione {}", super::dzien_iso(t)),
                _ if stan == "archived" => "zarchiwizowane".to_owned(),
                _ if stan == "scheduled" => "odłożone".to_owned(),
                _ => "w toku".to_owned(),
            };
            Ok(format!("{stan} · {kto} · {tytul}"))
        })?;
        wiersze.collect()
    };
    odczyt().unwrap_or_default()
}

/// Pytania do właściciela z sekcji decyzji raportów, z numerem wpisu od 1.
fn pytania_agentow(wpisy: &[Wpis]) -> Vec<(usize, String)> {
    let mut pytania = Vec::new();
    for (i, w) in wpisy.iter().enumerate() {
        let s: Value = serde_json::from_str(&streszczenie::zapis(&w.tekst, false)).unwrap_or_default();
        let lista = s.get("pytania").and_then(Value::as_array).into_iter().flatten();
        pytania.extend(lista.filter_map(Value::as_str).map(|p| (i + 1, p.to_owned())));
    }
    pytania
}

/// Kolejność identyfikatorów nie zmienia treści. Nowy identyfikator może być kopią
/// ostatniego źródła z drugiej rutyny, ale nie wystarczy do tego ten sam tytuł karty.
fn te_same_zrodla(db: &Connection, stara: &Karta, nowa: &Karta) -> rusqlite::Result<bool> {
    for id in nowa.zrodla.iter().filter(|z| !stara.zrodla.contains(z)) {
        let Some(ostatni) = stara.zrodla.last() else {
            return Ok(false);
        };
        let kopia = db
            .query_row(
                "SELECT a.tekst, b.tekst FROM raporty a JOIN raporty b ON a.profil = b.profil \
                 AND a.sesja IS b.sesja AND a.blad = b.blad WHERE a.id = ? AND b.id = ? AND NOT b.jednorazowa",
                params![ostatni, id],
                |r| {
                    Ok(streszczenie::ten_sam_wynik(
                        &r.get::<_, String>(0)?,
                        &r.get::<_, String>(1)?,
                    ))
                },
            )
            .optional()?;
        if kopia != Some(true) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// Bez nowego źródła samo ponowne zredagowanie tych samych zdań nie zmienia widoku.
fn ten_sam_widok(a: &Karta, b: &Karta) -> bool {
    a.rodzaj == b.rodzaj
        && a.profil == b.profil
        && a.tytul == b.tytul
        && a.link == b.link
        && a.zdania.iter().map(|z| &z.t).eq(b.zdania.iter().map(|z| &z.t))
        && a.pytania.len() == b.pytania.len()
        && a.pytania.iter().zip(&b.pytania).all(|(p, q)| {
            p.t == q.t
                && p.termin == q.termin
                && p.odp == q.odp
                && p.po_tak == q.po_tak
                && p.powod == q.powod
                && p.dane == q.dane
                && p.radzi == q.radzi
        })
}

/// Karta bez modelu: pytania i sedno raportu słowami agenta, żeby decyzja, awaria albo przypomnienie nie zniknęły
/// z wierzchu. `blad`: bieg się nie udał, choćby treść tego nie mówiła.
fn surowa_karta(w: &Wpis, blad: bool) -> Option<Karta> {
    let s: Value = serde_json::from_str(&streszczenie::zapis(&w.tekst, blad)).ok()?;
    let stan = s.get("stan").and_then(Value::as_str)?;
    let sam = |t: &str| Tekst {
        pl: t.to_owned(),
        en: t.to_owned(),
    };
    let pytania: Vec<Pytanie> = s
        .get("pytania")
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(Value::as_str)
        .filter(|p| red::prosi(p))
        .take(3)
        .map(|p| Pytanie {
            t: sam(p),
            z: vec![w.id.clone()],
            ..Pytanie::default()
        })
        .collect();
    let rodzaj = match stan {
        _ if !pytania.is_empty() => "decyzja",
        "problem" => "zepsute",
        "decyzja" => return None,
        _ if w.przypomnienie => "wiedz",
        _ => return None,
    };
    let sedno = sam(s.get("sedno").and_then(Value::as_str)?);
    Some(Karta {
        rodzaj: rodzaj.to_owned(),
        tytul: sedno,
        pytania,
        profil: w.profil.clone(),
        zrodla: vec![w.id.clone()],
        ..Karta::default()
    })
}

impl Archiwum {
    /// Wpisy bez rozstrzygnięcia: (najstarszy, najnowszy) czas albo `None`.
    /// Nowe wpisy, których redaktor jeszcze nie widział: najstarszy i najnowszy.
    fn czekajace(&self) -> Result<Option<(f64, f64)>, BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let (a, b): (Option<f64>, Option<f64>) = db.query_row(
            "SELECT MIN(ts), MAX(ts) FROM raporty r WHERE NOT EXISTS (SELECT 1 FROM losy l WHERE l.raport_id = r.id)",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(a.zip(b))
    }

    /// Wiadomości właściciela po ostatnim ułożeniu, które mogą rozstrzygać sprawę z listy: najstarsza i najnowsza.
    fn slowa_czekaja(&self) -> Result<Option<(f64, f64)>, BladArchiwum> {
        let (otwarte, ulozone) = {
            let mut wewn = self.blokada();
            let db = self.baza(&mut wewn.db)?;
            let otwarte: Vec<Sprawa> = sprawy(db, f64::MAX)?.into_iter().map(|(s, _)| s).collect();
            (otwarte, ulozone_at(db)?.unwrap_or(0.0))
        };
        if otwarte.is_empty() {
            return Ok(None);
        }
        let nowe = red::pasujace_dopiski(
            dopiski(&self.plik.with_file_name("rozmowy.db"), ulozone.next_up()),
            &[],
            &otwarte,
        );
        Ok(nowe.first().zip(nowe.last()).map(|(a, b)| (a.ts, b.ts)))
    }

    fn imie_wlasciciela(&self) -> String {
        let skarbiec = self.plik.parent().and_then(Path::parent).map(|j| j.join("knowledge"));
        jarvo_wiedza::przed::pola_wlasciciela(skarbiec.as_deref())
            .get("imie")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_owned()
    }

    /// Stałe zasady właściciela: orzeczenia całej floty, Jarva i agentów, o których są wpisy albo sprawy.
    fn zasady(&self, agenci: &[&str], teraz: f64) -> Vec<String> {
        let Some(jarvo) = self.plik.parent().and_then(Path::parent) else {
            return Vec::new();
        };
        let Ok(sk) = jarvo_skarbiec::skarbiec::Skarbiec::nowy(&jarvo.join("knowledge"), &jarvo.join("state")) else {
            return Vec::new();
        };
        let mut pliki: Vec<(String, usize)> = Vec::new();
        for a in ["wszyscy", "jarvo"].iter().chain(agenci) {
            let rel = format!("orzeczenia/{}.md", a.strip_prefix("jarvo-").unwrap_or(a));
            if sk.istnieje(&rel).unwrap_or(false) && !pliki.iter().any(|(r, _)| *r == rel) {
                pliki.push((rel, 200));
            }
        }
        let dzis = super::dzien_iso(teraz);
        let (linie, _) = jarvo_wiedza::przed::orzeczenia_obowiazujace(&sk, &pliki).unwrap_or_default();
        linie
            .into_iter()
            .map(|l| l.trim_start_matches("- ").to_owned())
            .filter(|l| l.get(..10).is_none_or(|d| d <= dzis.as_str()))
            .collect()
    }

    /// Sito: powtórki i stare wpisy dostają los od razu, reszta wraca jako wejście dla modelu.
    fn przesiej(&self, teraz: f64) -> Result<Option<Wejscie>, BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let tx = db.unchecked_transaction()?;
        tx.execute(
            "INSERT INTO losy (raport_id, los, at) SELECT id, 'reszta', ? FROM raporty WHERE ts < ? \
             ON CONFLICT(raport_id) DO NOTHING",
            params![teraz, teraz - SWIEZE_S],
        )?;
        let nowe = {
            let mut stmt = tx.prepare(
                "SELECT r.id, r.profil, r.rodzaj, r.nazwa, r.ts, r.tekst, r.jednorazowa, r.sesja, r.blad FROM raporty r \
                 WHERE r.ts <= ? AND NOT EXISTS (SELECT 1 FROM losy l WHERE l.raport_id = r.id) ORDER BY r.ts",
            )?;
            let wiersze = stmt.query_map([teraz], |r| {
                Ok((
                    Wpis {
                        id: r.get(0)?,
                        profil: r.get(1)?,
                        nazwa: r.get(3)?,
                        ts: r.get(4)?,
                        tekst: red::oczysc(&r.get::<_, String>(5)?),
                        przypomnienie: r.get(6)?,
                    },
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(7)?,
                    r.get::<_, bool>(8)?,
                ))
            })?;
            wiersze.collect::<Result<Vec<_>, _>>()?
        };
        let mut wpisy = Vec::new();
        let mut bledy = HashSet::new();
        let mut pelne = HashMap::new();
        for (mut w, rodzaj, sesja, blad) in nowe {
            if rodzaj == "karta"
                && let Some((zadanie, _)) = w.id.rsplit_once('/')
                && let Some(tekst) = tx
                    .query_row(
                        "SELECT tekst FROM raporty WHERE rodzaj = 'karta' AND ts < ? AND instr(id, ? || '/') = 1 \
                         ORDER BY ts DESC LIMIT 1",
                        params![w.ts, zadanie],
                        |r| r.get::<_, String>(0),
                    )
                    .optional()?
                && red::oczysc(&tekst) == w.tekst
            {
                los(&tx, &w.id, "powtorka", None, teraz)?;
                continue;
            }
            if w.tekst.is_empty() {
                los(&tx, &w.id, "powtorka", None, teraz)?;
                continue;
            }
            let mut poprzednie = Vec::new();
            if !w.przypomnienie && !matches!(rodzaj.as_str(), "karta" | "praca" | super::RODZAJ_GLOWNY) {
                let mut stmt = tx.prepare(
                    "SELECT tekst, blad FROM raporty WHERE profil = ? AND rodzaj = ? AND sesja IS ? \
                     AND (ts, id) < (?, ?) ORDER BY ts DESC, id DESC LIMIT ?",
                )?;
                let mut rows = stmt.query(params![w.profil, rodzaj, sesja, w.ts, w.id, red::POPRZEDNICH as i64])?;
                if let Some(r) = rows.next()? {
                    let ostatni = red::oczysc(&r.get::<_, String>(0)?);
                    if blad == r.get::<_, bool>(1)? && streszczenie::ten_sam_wynik(&ostatni, &w.tekst) {
                        los(&tx, &w.id, "powtorka", None, teraz)?;
                        continue;
                    }
                    if red::za_dlugi_wpis(&w.tekst) {
                        poprzednie.push(ostatni);
                        while let Some(r) = rows.next()? {
                            poprzednie.push(red::oczysc(&r.get::<_, String>(0)?));
                        }
                    }
                }
            }
            pelne.insert(w.id.clone(), red::z_data(w.ts, &w.tekst));
            // Brak skrótu nie jest dowodem powtórki: mogło np. zniknąć ostrzeżenie.
            if !poprzednie.is_empty()
                && let Some(nowe) = red::nowe_linie(&w.tekst, &poprzednie)
            {
                w.tekst = nowe;
            }
            if blad {
                bledy.insert(w.id.clone());
            }
            wpisy.push(w);
        }
        // Kartę z polecenia zdejmuje wynik, więc redaktor nie może dopisać do niej cudzych pytań. Karta, na której
        // po zdjęciu kroku zostało już tylko pytanie redaktora (płatność), jest znowu jego.
        let z_polecen = tx
            .prepare("SELECT sprawa FROM pytania_kart WHERE wpis IN (SELECT klucz FROM zlecenia)")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<HashSet<i64>, _>>()?;
        let sprawy: Vec<Sprawa> = sprawy(&tx, teraz - PAMIEC_SPRAW_S)?
            .into_iter()
            .map(|(s, _)| s)
            .filter(|s| !z_polecen.contains(&s.id) || tylko_pytania_redaktora(s))
            .collect();
        for id in sprawy.iter().flat_map(|s| &s.karta.zrodla) {
            if !pelne.contains_key(id)
                && let Some(t) = tx
                    .query_row("SELECT ts, tekst FROM raporty WHERE id = ?", [id], |r| {
                        Ok(red::z_data(r.get(0)?, &r.get::<_, String>(1)?))
                    })
                    .optional()?
            {
                pelne.insert(id.clone(), t);
            }
        }
        let wyciszone = {
            let mut stmt = tx.prepare("SELECT tekst FROM wyciszone ORDER BY at DESC LIMIT 30")?;
            let wiersze = stmt.query_map([], |r| r.get(0))?;
            wiersze.collect::<Result<_, _>>()?
        };
        let ulozone = ulozone_at(&tx)?.unwrap_or(0.0);
        let otwarte: Vec<&Sprawa> = sprawy.iter().filter(|s| s.stan != Stan::Zalatwiona).collect();
        let dawne: Vec<Wpis> = {
            let mut widziane = std::collections::HashSet::new();
            otwarte
                .iter()
                .flat_map(|s| {
                    let zdania = s.karta.zdania.iter().map(|z| &z.z);
                    let pytania = s.karta.pytania.iter().filter(|p| p.odp.is_none()).map(|p| &p.z);
                    zdania.chain(pytania).flat_map(|z| z.iter().rev().take(2))
                })
                .filter(|id| widziane.insert(id.as_str()) && !wpisy.iter().any(|w| w.id == **id))
                .filter_map(|id| {
                    tx.query_row(
                        "SELECT profil, nazwa, ts, jednorazowa FROM raporty WHERE id = ?",
                        [id],
                        |r| {
                            Ok(Wpis {
                                id: id.clone(),
                                profil: r.get(0)?,
                                nazwa: r.get(1)?,
                                ts: r.get(2)?,
                                tekst: String::new(),
                                przypomnienie: r.get(3)?,
                            })
                        },
                    )
                    .ok()
                })
                .collect()
        };
        // jeden raport „PIENIĄDZE: tryb PAPIER” na dobę, a alarmy tego samego agenta w ciągu dnia już tego nie mówią
        let na_papierze: Vec<String> = tx
            .prepare("SELECT profil, tekst FROM raporty WHERE ts BETWEEN ? AND ? AND profil <> 'jarvo' AND tekst LIKE '%papier%'")?
            .query_map([teraz - 3.0 * 86400.0, teraz], |r| Ok((r.get(0)?, r.get(1)?)))?
            .filter_map(Result::ok)
            .filter(|(_, t): &(String, String)| red::TRYB_PAPIER.is_match(t))
            .map(|(p, _)| p)
            .collect();
        tx.commit()?;
        // reszta czyta inne pliki i trwa dłużej: lista w panelu nie czeka na to
        drop(wewn);
        let mut wszystkie = dopiski(&self.plik.with_file_name("rozmowy.db"), teraz - PAMIEC_SPRAW_S);
        wszystkie.retain(|d| d.ts <= teraz);
        if wpisy.is_empty() && !self.nowe_slowa(&wszystkie, &sprawy, ulozone) {
            return Ok(None);
        }
        let dopiski = red::pasujace_dopiski(wszystkie, &wpisy, &sprawy);
        let agenci: Vec<&str> = wpisy
            .iter()
            .map(|w| w.profil.as_str())
            .chain(otwarte.iter().map(|s| s.karta.profil.as_str()))
            .collect();
        let tlo = Tlo {
            wlasciciel: self.imie_wlasciciela(),
            agenci: nazwy_agentow(&self.plik.with_file_name("rozmowy.db"), &agenci),
            zasady: red::pasujace_zasady(self.zasady(&agenci, teraz), &wpisy, &sprawy),
            na_papierze,
            zadania: red::pasujace_zadania(zadania(&self.dane.join("kanban.db"), teraz), &wpisy, &sprawy),
        };
        Ok(Some(Wejscie {
            wpisy,
            bledy,
            pelne,
            sprawy,
            dopiski,
            wyciszone,
            tlo,
            dawne,
        }))
    }

    /// Właściciel napisał po ostatnim ułożeniu coś, co może rozstrzygać sprawę z listy.
    fn nowe_slowa(&self, dopiski: &[Dopisek], sprawy: &[Sprawa], ulozone: f64) -> bool {
        let nowe: Vec<Dopisek> = dopiski.iter().filter(|d| d.ts > ulozone).cloned().collect();
        !red::pasujace_dopiski(nowe, &[], sprawy).is_empty()
    }

    /// `poprawione`: karty, z których sędzia zdjął część; nie wracają przez to na górę jako nowe.
    fn zapisz_wynik(
        &self,
        w: &Wejscie,
        wynik: red::Wynik,
        poprawione: Vec<(i64, Karta)>,
        teraz: f64,
    ) -> Result<(), BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let tx = db.unchecked_transaction()?;
        for x in &w.wpisy {
            los(&tx, &x.id, "reszta", None, teraz)?;
        }
        let teraz_w_bazie: HashMap<i64, Sprawa> = sprawy(&tx, teraz - PAMIEC_SPRAW_S)?
            .into_iter()
            .map(|(s, _)| (s.id, s))
            .collect();
        // Sprawa, którą właściciel zmienił w czasie pracy modelu (odpowiedział, zlecił naprawę, odłożył, wyciszył): model
        // jej nowego stanu nie widział, więc zostaje tak, jak ją zostawił, a jej wpisy czekają na następny bieg.
        let ruszone: HashSet<i64> = w
            .sprawy
            .iter()
            .filter(|s| {
                teraz_w_bazie
                    .get(&s.id)
                    .is_some_and(|b| b.zmieniona != s.zmieniona || b.stan != s.stan || b.karta != s.karta)
            })
            .map(|s| s.id)
            .collect();
        let nazwy: Vec<String> = w
            .tlo
            .agenci
            .iter()
            .filter_map(|a| Some(a.split_once(" to ")?.1.to_owned()))
            .collect();
        let mut jeszcze_raz: Vec<&str> = Vec::new();
        for (nr, mut karta) in wynik.karty {
            if nr.is_some_and(|n| ruszone.contains(&n)) {
                let nowe = w.wpisy.iter().filter(|x| karta.zrodla.contains(&x.id));
                jeszcze_raz.extend(nowe.map(|x| x.id.as_str()));
                continue;
            }
            red::wygladz(&mut karta, &nazwy);
            let sprawa = match nr.and_then(|n| teraz_w_bazie.get(&n)) {
                Some(s) if ten_sam_widok(&s.karta, &karta) && te_same_zrodla(&tx, &s.karta, &karta)? => {
                    for z in karta.zrodla.iter().filter(|z| w.wpisy.iter().any(|x| x.id == **z)) {
                        tx.execute(
                            "UPDATE losy SET los = 'powtorka', sprawa = ? WHERE raport_id = ? AND los = 'reszta'",
                            params![s.id, z],
                        )?;
                    }
                    continue;
                }
                Some(s) => {
                    let stan = red::stan_po_karcie(s, &karta);
                    let wrocila = stan == Stan::Otwarta && s.stan != Stan::Otwarta;
                    Sprawa {
                        stan,
                        karta,
                        od: if wrocila { teraz } else { s.od },
                        zmieniona: teraz,
                        ..s.clone()
                    }
                }
                None => Sprawa {
                    id: 0,
                    stan: Stan::Otwarta,
                    karta,
                    od: teraz,
                    zmieniona: teraz,
                    odlozona_do: None,
                },
            };
            let id = zapisz_sprawe(&tx, &sprawa)?;
            for z in sprawa
                .karta
                .zrodla
                .iter()
                .filter(|z| w.wpisy.iter().any(|x| x.id == **z))
            {
                los(&tx, z, "sprawa", Some(id), teraz)?;
            }
        }
        for (id, karta) in poprawione {
            if let Some(s) = teraz_w_bazie.get(&id).filter(|_| !ruszone.contains(&id)) {
                zapisz_sprawe(&tx, &Sprawa { karta, ..s.clone() })?;
            }
        }
        for z in wynik.zlecenia {
            // na pytanie z ruszonej sprawy właściciel mógł właśnie odpowiedzieć „Nie”
            if ruszone
                .iter()
                .any(|id| z.zrodla.iter().any(|r| teraz_w_bazie[id].karta.zrodla.contains(r)))
            {
                continue;
            }
            let zasada = match z.slowa.and_then(|n| w.dopiski.get(n.checked_sub(1)?)) {
                Some(d) => Some(format!(
                    "Już odpowiedział {}: „{}”",
                    super::dzien_iso(d.ts),
                    d.tekst.chars().take(400).collect::<String>().trim()
                )),
                None => z
                    .zasada
                    .checked_sub(1)
                    .and_then(|n| w.tlo.zasady.get(n))
                    .map(|z| format!("Zasada właściciela: „{z}”")),
            };
            for id in &z.zrodla {
                tx.execute(
                    "UPDATE losy SET los = 'zlecenie', at = ? WHERE raport_id = ? AND los = 'reszta'",
                    params![teraz, id],
                )?;
            }
            if let Some(zasada) = zasada
                && !red::juz_zlecone(&z.pytanie, &dane_zlecenia(&tx, &z.profil, teraz - PAMIEC_SPRAW_S)?)
            {
                tx.execute(
                    "INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz) VALUES (?, ?, ?, ?, ?)",
                    params![z.profil, z.pytanie, zasada, teraz, klucz_wiadomosci()],
                )?;
            }
        }
        // na końcu: raport zbiorczy mógł wejść też na inną, nieruszoną kartę
        for id in jeszcze_raz {
            tx.execute("DELETE FROM losy WHERE raport_id = ?", [id])?;
        }
        for (id, stan) in wynik.zamkniete.into_iter().filter(|(id, _)| !ruszone.contains(id)) {
            tx.execute(
                "UPDATE sprawy SET stan = ?, zmieniona = ?, odlozona_do = NULL WHERE id = ? AND stan = 'otwarta'",
                params![stan.nazwa(), teraz, id],
            )?;
        }
        tx.execute(
            "INSERT INTO stan (klucz, wartosc) VALUES ('ulozone_at', ?) \
             ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
            [teraz.to_string()],
        )?;
        tx.commit()?;
        Ok(())
    }

    /// Jeden bieg redaktora. `pytaj(system, treść)` woła model; blokada bazy nie trwa w czasie jego pracy.
    /// 1. Model układa karty z nowych wpisów, a gdy odpowiedź łamie zasady, które umie sprawdzić kod, poprawia ją raz.
    /// 2. Sędzia (osobne pytanie) sprawdza nowe karty i wszystkie, które już stoją: po sprawie rozstrzygniętej,
    ///    nieaktualnej albo takiej, którą agent robi sam, karta znika.
    ///
    /// Błąd modelu odkłada bieg. Dwa nieudane pod rząd (`ostatnia_proba`) zostawiają karty słowami agentów.
    pub(super) fn redaguj(
        &self,
        teraz: f64,
        ostatnia_proba: bool,
        pytaj: &mut dyn FnMut(&str, &str) -> Result<String, String>,
    ) -> Result<Option<String>, BladArchiwum> {
        let Some(w) = self.przesiej(teraz)? else {
            return Ok(None);
        };
        let surowa = |x: &Wpis| surowa_karta(x, w.bledy.contains(&x.id));
        let mut blad = None;
        let mut wynik = red::Wynik::default();
        if !w.wpisy.is_empty() {
            match uloz(&w, teraz, pytaj) {
                Ok(u) => wynik = u,
                Err(e) if ostatnia_proba => {
                    for karta in w.wpisy.iter().filter(|x| !x.przypomnienie).filter_map(surowa) {
                        wynik.dodaj_karte(karta, None, &w.sprawy, teraz);
                    }
                    blad = Some(e);
                }
                Err(e) => return Ok(Some(e)),
            }
        }
        for x in w.wpisy.iter().filter(|x| x.przypomnienie) {
            if !wynik.karty.iter().any(|(_, k)| k.zrodla.contains(&x.id)) {
                wynik.karty.extend(surowa(x).map(|k| (None, k)));
            }
        }
        let mut poprawione = Vec::new();
        if blad.is_none() {
            match osadz(&w, &mut wynik, teraz, pytaj) {
                Ok(p) => {
                    poprawione = p;
                    wynik.zlecenia.retain(|z| {
                        let tak = red::zlecenie_dozwolone(z, &w.pelne);
                        if !tak {
                            wynik
                                .odrzucone
                                .push(format!("zlecenie bez pytania agenta: {}", z.pytanie));
                        }
                        tak
                    });
                }
                Err(e) if ostatnia_proba => blad = Some(e),
                Err(e) => return Ok(Some(e)),
            }
        }
        for o in &wynik.odrzucone {
            log_hq!("jarvo-hq: redaktor odrzucił: {o}");
        }
        self.zapisz_wynik(&w, wynik, poprawione, teraz)?;
        Ok(blad)
    }

    /// Rozmówcy, którymi są sesje omp (Operator, Kernel): ich pomocnicy kończą dziesiątki prac dziennie.
    pub(super) fn profile_omp(&self) -> Vec<String> {
        let odczyt = || -> rusqlite::Result<Vec<String>> {
            let db = do_odczytu(&self.plik.with_file_name("rozmowy.db"))?;
            let mut stmt = db.prepare("SELECT cel FROM rozmowcy WHERE zaplecze = 'omp'")?;
            stmt.query_map([], |r| r.get(0))?.collect()
        };
        odczyt().unwrap_or_default()
    }

    /// Bez kart, które powstały z samych końców prac pomocników, zanim te przestały być wpisami.
    fn bez_prac_omp(&self, wszystkie: &mut Vec<(Sprawa, f64)>) {
        if wszystkie.iter().any(|(s, _)| techniczna(&s.karta)) {
            let omp = self.profile_omp();
            wszystkie.retain(|(s, _)| !(techniczna(&s.karta) && omp.contains(&s.karta.profil)));
        }
    }

    /// Lista i brief czytają też rozmowy i stan prac, a te potrafią czekać na zapis. Mają więc własne połączenie, żeby
    /// reszta panelu nie stała za ich blokadą; ta służy tylko założeniu bazy.
    fn do_czytania(&self) -> Result<Connection, BladArchiwum> {
        self.baza(&mut self.blokada().db)?;
        Ok(do_odczytu(&self.plik)?)
    }

    /// Lista dla widoku: sprawy według miejsca, od najważniejszej. Wszystko z jednej migawki, bez zapisu: brief układa pętla
    /// redaktora i pierwszy krok właściciela.
    pub(super) fn aktualizacje(&self) -> Result<Value, BladArchiwum> {
        let teraz = self.zegar();
        let polaczenie = self.do_czytania()?;
        let db = &*polaczenie.unchecked_transaction()?;
        let mut wszystkie = sprawy(db, teraz - PAMIEC_SPRAW_S)?;
        self.bez_prac_omp(&mut wszystkie);
        let (brief, nieprzejrzane) = self.briefy(db, teraz)?;
        let na_rano = self.na_rano(db, teraz)?;
        let bylo = wszystkie.len();
        wszystkie.retain(|(s, _)| !na_rano(s));
        let ile_na_rano = bylo - wszystkie.len();
        let obejrzane: HashMap<i64, f64> = wszystkie.iter().map(|(s, o)| (s.id, *o)).collect();
        let mut wpisy = db.prepare("SELECT id, profil, rodzaj, nazwa, ts FROM raporty WHERE id = ?")?;
        let mut widok = |s: &Sprawa| -> Result<Value, BladArchiwum> {
            let mut zrodla = Vec::with_capacity(s.karta.zrodla.len());
            for id in &s.karta.zrodla {
                let z = wpisy
                    .query_row([id], |r| {
                        Ok(json!({"id": r.get::<_, String>(0)?, "profil": r.get::<_, String>(1)?,
                            "rodzaj": r.get::<_, String>(2)?, "nazwa": r.get::<_, String>(3)?, "ts": r.get::<_, f64>(4)?}))
                    })
                    .optional()?;
                zrodla.extend(z);
            }
            // numer pytania to jego miejsce w zapisanej karcie, więc widok ukrywa tylko zdania po terminie
            let mut karta = s.karta.clone();
            if s.stan == Stan::Otwarta
                && let Some(a) = red::aktualna(&karta, teraz)
            {
                (karta.tytul, karta.zdania) = (a.tytul, a.zdania);
            }
            let teksty = karta
                .zrodla
                .iter()
                .filter_map(|id| {
                    db.query_row("SELECT tekst FROM raporty WHERE id = ?", [id], |r| r.get(0))
                        .ok()
                })
                .collect::<Vec<String>>();
            let teksty: Vec<&str> = teksty.iter().map(String::as_str).collect();
            let linki: Vec<Option<String>> = karta.pytania.iter().map(|p| red::link_pytania(p, &teksty)).collect();
            let mut v = serde_json::to_value(&karta).map_err(|e| BladArchiwum::Inne(e.to_string()))?;
            if red::miejsce(s, teraz) == Miejsce::WToku {
                v["prace"] = karta.praca.iter().map(|p| self.stan_pracy(&p.klucz)).collect();
            }
            for (i, l) in linki.into_iter().enumerate().filter(|(_, l)| l.is_some()) {
                v["pytania"][i]["link"] = json!(l);
            }
            v["id"] = json!(s.id);
            v["stan"] = json!(s.stan.nazwa());
            v["od"] = json!(s.od);
            v["zmieniona"] = json!(s.zmieniona);
            v["odlozona_do"] = json!(s.odlozona_do);
            v["nowa"] = json!(s.zmieniona > obejrzane[&s.id]);
            v["wraca"] = json!(red::przywrocona(s, teraz).is_some());
            v["wpisy"] = Value::Array(zrodla);
            Ok(v)
        };
        let mut wynik = json!({});
        // ponad limit wierzchu: na początek starszych
        let mut nadmiar = Vec::new();
        for (nazwa, m) in [
            ("w_toku", Miejsce::WToku),
            ("wierzch", Miejsce::Wierzch),
            ("dawno", Miejsce::Dawno),
            ("odlozone", Miejsce::Odlozone),
            ("zalatwione", Miejsce::Historia),
        ] {
            let mut lista: Vec<&Sprawa> = wszystkie
                .iter()
                .map(|(s, _)| s)
                .filter(|s| red::miejsce(s, teraz) == m)
                .collect();
            if m == Miejsce::Historia {
                lista.sort_by(|a, b| b.zmieniona.total_cmp(&a.zmieniona));
                lista.truncate(30);
            } else {
                red::kolejnosc(&mut lista, teraz);
            }
            match m {
                Miejsce::Wierzch => nadmiar = red::nadmiar(&mut lista, teraz),
                Miejsce::Dawno => {
                    lista.splice(0..0, nadmiar.drain(..));
                }
                _ => {}
            }
            wynik[nazwa] = Value::Array(lista.into_iter().map(&mut widok).collect::<Result<_, _>>()?);
        }
        wynik["zlecone"] = self.zlecone_na_liste(db, teraz)?;
        wynik["ulozone_at"] = json!(ulozone_at(db)?);
        let (razem, powtorki): (i64, i64) = db.query_row(
            "SELECT COUNT(*), COALESCE(SUM(l.los = 'powtorka'), 0) FROM raporty r LEFT JOIN losy l ON l.raport_id = r.id \
             WHERE r.ts >= ? AND r.ts <= ? AND NOT (r.rodzaj = 'praca' AND r.profil IN (SELECT value FROM json_each(?)))",
            params![super::granice_dnia(teraz).0, teraz, json!(self.profile_omp()).to_string()],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        wynik["brief"] = brief;
        wynik["nieprzejrzane"] = json!(nieprzejrzane);
        wynik["na_rano"] = json!(ile_na_rano);
        wynik["dzis"] = json!({"wpisy": razem, "powtorki": powtorki});
        Ok(wynik)
    }
}

/// Odpowiedź właściciela na kartę z widoku.
pub(super) enum Akcja {
    /// Treść pytań, na które odpowiada naraz (miejsce na karcie zmienia się, gdy redaktor ją przepisze), odpowiedź
    /// (`None` cofa) i klucz wiadomości, którą poszła do agenta.
    Odpowiedz(Vec<String>, Option<String>, Option<String>),
    /// Do tej chwili albo (`None`) do nowego wpisu w tej sprawie.
    Odloz(Option<f64>),
    /// „Napraw to”: polecenie poszło do agenta wiadomością o tym kluczu.
    Zlecone(String),
    /// Przeczytane, także wynik pracy po jego odpowiedzi.
    Zalatwione,
    Przywroc,
    /// Załatwione i żadnych podobnych na wierzchu.
    Wycisz,
}

/// Karta z samych końców prac.
fn techniczna(k: &Karta) -> bool {
    !k.zrodla.is_empty() && k.zrodla.iter().all(|z| z.starts_with("praca/"))
}

/// Temat z „Nie pokazuj takich spraw” słowami dla modelu.
fn temat_wyciszony(k: &Karta) -> String {
    format!("{}: {}", k.profil, k.tytul.pl)
}

/// Klucz wiadomości z panelu (16 bajtów zapisane tekstem) albo automatu.
fn klucz(v: &Value) -> Option<String> {
    v.get("klucz")
        .and_then(Value::as_str)
        .filter(|k| (8..=80).contains(&k.len()) && k.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'))
        .map(str::to_owned)
}

impl Akcja {
    pub(super) fn z_json(v: &Value) -> Option<Self> {
        match v.get("akcja")?.as_str()? {
            "odpowiedz" => {
                let odp = match v.get("odp")? {
                    Value::Null => None,
                    Value::String(s) if !s.trim().is_empty() && s.chars().count() <= 4000 => Some(s.trim().to_owned()),
                    _ => return None,
                };
                let pytania = v.get("pytanie")?.as_array().filter(|l| !l.is_empty())?;
                let pytania: Option<Vec<String>> = pytania.iter().map(|p| p.as_str().map(str::to_owned)).collect();
                Some(Self::Odpowiedz(pytania?, odp, klucz(v)))
            }
            "odloz" => match v.get("do")? {
                Value::Null => Some(Self::Odloz(None)),
                t => t.as_f64().map(|t| Self::Odloz(Some(t))),
            },
            "zalatwione" => Some(klucz(v).map_or(Self::Zalatwione, Self::Zlecone)),
            "przywroc" => Some(Self::Przywroc),
            "wycisz" => Some(Self::Wycisz),
            _ => None,
        }
    }
}

/// Odpowiedź z karty jako wiadomość do rozmowy agenta.
pub(super) struct Wiadomosc {
    pub(super) watek: String,
    pub(super) tekst: String,
    pub(super) klucz: String,
}

impl Wiadomosc {
    /// `Ok(None)`: zmiana bez wiadomości, np. odłożenie.
    pub(super) fn z_json(v: &Value) -> Result<Option<Self>, ()> {
        let Some(w) = v.get("wiadomosc") else {
            return Ok(None);
        };
        let pole = |n: &str| w.get(n).and_then(Value::as_str).map(str::to_owned).ok_or(());
        Ok(Some(Self {
            watek: pole("watek")?,
            tekst: pole("tekst")?,
            klucz: klucz(v).ok_or(())?,
        }))
    }
}

#[derive(Debug, PartialEq, Eq)]
pub(super) enum Zmiana {
    Zapisana,
    BrakSprawy,
    /// Karta nie ma już pytania, które widział: redaktor zmienił je w międzyczasie.
    InnePytanie,
}

impl Archiwum {
    /// Czy karta przyjmie tę zmianę; niczego nie zapisuje.
    pub(super) fn sprawdz_sprawe(&self, id: i64, akcja: &Akcja) -> Result<Zmiana, BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let Some((s, _)) = sprawy(db, 0.0)?.into_iter().find(|(s, _)| s.id == id) else {
            return Ok(Zmiana::BrakSprawy);
        };
        let ma = |tresc: &String| s.karta.pytania.iter().any(|p| p.t.pl == *tresc);
        Ok(match akcja {
            Akcja::Odpowiedz(pytania, ..) if !pytania.iter().all(ma) => Zmiana::InnePytanie,
            _ => Zmiana::Zapisana,
        })
    }

    pub(super) fn zmien_sprawe(&self, id: i64, akcja: Akcja) -> Result<Zmiana, BladArchiwum> {
        let teraz = self.zegar();
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let tx = db.unchecked_transaction()?;
        let Some((mut s, _)) = sprawy(&tx, 0.0)?.into_iter().find(|(s, _)| s.id == id) else {
            return Ok(Zmiana::BrakSprawy);
        };
        s.odlozona_do = None;
        let mut wyslana = None;
        match akcja {
            Akcja::Odpowiedz(pytania, odp, klucz) => {
                for tresc in pytania {
                    let Some(p) = s.karta.pytania.iter_mut().find(|p| p.t.pl == tresc) else {
                        return Ok(Zmiana::InnePytanie);
                    };
                    p.odp_at = odp.is_some().then_some(teraz);
                    p.odp.clone_from(&odp);
                }
                wyslana.clone_from(&klucz);
                s.karta
                    .praca
                    .extend(klucz.map(|klucz| PracaPoOdpowiedzi { klucz, at: teraz }));
                s.karta.odebrana = false;
                // pytania po terminie widok nie pokazuje, więc nie czeka na nie też sprawa
                let pytania = &s.karta.pytania;
                let wszystkie = pytania.iter().any(|p| p.odp.is_some())
                    && pytania
                        .iter()
                        .all(|p| p.odp.is_some() || p.termin.is_some_and(|t| t < teraz));
                s.stan = if wszystkie { Stan::Zalatwiona } else { Stan::Otwarta };
            }
            Akcja::Odloz(kiedy) => {
                s.stan = Stan::Odlozona;
                s.odlozona_do = kiedy;
            }
            Akcja::Zlecone(klucz) => {
                s.stan = Stan::Zalatwiona;
                s.karta.praca.push(PracaPoOdpowiedzi { klucz, at: teraz });
                s.karta.odebrana = false;
            }
            Akcja::Zalatwione => {
                s.stan = Stan::Zalatwiona;
                s.karta.odebrana = true;
            }
            Akcja::Przywroc => {
                s = red::przywrocona(&s, teraz).unwrap_or(s);
                tx.execute("DELETE FROM wyciszone WHERE tekst = ?", [temat_wyciszony(&s.karta)])?;
            }
            Akcja::Wycisz => {
                s.stan = Stan::Zalatwiona;
                s.karta.odebrana = true;
                tx.execute(
                    "INSERT INTO wyciszone (tekst, at) VALUES (?, ?)",
                    params![temat_wyciszony(&s.karta), teraz],
                )?;
            }
        }
        s.zmieniona = teraz;
        zapisz_sprawe(&tx, &s)?;
        brief::zapisz_odpowiedzi(&tx, &s, wyslana.as_deref(), teraz)?;
        tx.execute("UPDATE sprawy SET obejrzana = ? WHERE id = ?", params![teraz, id])?;
        tx.commit()?;
        Ok(Zmiana::Zapisana)
    }

    /// Co dzieje się po wiadomości o tym kluczu: `{stan: czeka | pracuje | gotowe | blad, kto, od, do, wynik}`.
    fn stan_pracy(&self, klucz: &str) -> Value {
        let odczyt = || -> rusqlite::Result<Option<Value>> {
            let db = do_odczytu(&self.plik.with_file_name("rozmowy.db"))?;
            const POLA: &str = "SELECT p.id, p.agent, p.stan, p.sesja_id, p.user_msg_id, p.utworzony_at, p.zakonczony_at, \
                                p.dopisany_do FROM przebiegi p";
            let wiersz = |r: &rusqlite::Row<'_>| -> rusqlite::Result<_> {
                Ok((
                    r.get::<_, String>(1)?,
                    r.get::<_, String>(2)?,
                    r.get::<_, Option<String>>(3)?,
                    r.get::<_, Option<i64>>(4)?,
                    r.get::<_, f64>(5)?,
                    r.get::<_, Option<f64>>(6)?,
                    r.get::<_, Option<String>>(7)?,
                ))
            };
            let Some(mut p) = db
                .query_row(
                    &format!(
                        "{POLA} JOIN wpisy w ON w.id = p.wpis_id WHERE w.klucz = ? ORDER BY p.utworzony_at DESC LIMIT 1"
                    ),
                    [klucz],
                    wiersz,
                )
                .optional()?
            else {
                return Ok(None);
            };
            let od = p.4;
            // wiadomość dopisana do trwającej pracy: liczy się tamta
            if let Some(cel) = &p.6
                && let Some(q) = db
                    .query_row(&format!("{POLA} WHERE p.id = ?"), [cel], wiersz)
                    .optional()?
            {
                p = q;
            }
            let (agent, stan, sesja, wiersz_id, _, koniec, _) = p;
            let stan = match stan.as_str() {
                "gotowe" | "wlaczony" => "gotowe",
                "blad" | "przerwane" | "zgubione" | "zatrzymane" | "anulowane" => "blad",
                "kolejka" => "czeka",
                _ => "pracuje",
            };
            let wynik = match (stan, sesja, wiersz_id) {
                ("gotowe", Some(s), Some(id)) => {
                    crate::czytnik::odpowiedz_tury(&self.dane, &agent, &[s], id).unwrap_or_default()
                }
                _ => String::new(),
            };
            Ok(Some(
                json!({"stan": stan, "kto": agent, "od": od, "do": koniec, "wynik": wynik}),
            ))
        };
        odczyt().ok().flatten().unwrap_or_else(|| json!({"stan": "czeka"}))
    }

    /// Polecenia dla agentów, których panel jeszcze nie wysłał, po jednym na agenta.
    pub(super) fn do_wyslania(&self) -> Result<Vec<Polecenie>, BladArchiwum> {
        let teraz = self.zegar();
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let dzis: i64 = db.query_row(
            "SELECT COUNT(DISTINCT klucz) FROM zlecenia WHERE wyslane >= ?",
            [teraz - DZIEN_S],
            |r| r.get(0),
        )?;
        let mut stmt = db.prepare(
            "SELECT id, profil, pytanie, zasada, klucz FROM zlecenia WHERE wyslane IS NULL AND at >= ? ORDER BY id",
        )?;
        let wiersze: Vec<(i64, String, String, String, String)> = stmt
            .query_map([teraz - DZIEN_S], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut wynik: Vec<Polecenie> = Vec::new();
        for (id, profil, pytanie, zasada, klucz) in wiersze {
            let agenta = wynik.iter_mut().find(|p| p.agent == profil);
            // po tym numerze panel czyta linię „WYNIK n: …”
            let nr = agenta.as_ref().map_or(1, |p| p.zlecenia.len() + 1);
            let linia = format!("\n{nr}. Pytanie: „{pytanie}”\n   {zasada}");
            match agenta {
                Some(p) => {
                    p.zlecenia.push(id);
                    p.tekst.push_str(&linia);
                }
                None => wynik.push(Polecenie {
                    zlecenia: vec![id],
                    agent: profil,
                    tekst: linia,
                    klucz,
                }),
            }
        }
        wynik.truncate((ZLECEN_DZIENNIE - dzis).max(0) as usize);
        for p in &mut wynik {
            let tekst = &p.tekst;
            p.tekst = format!(
                "[Aktualizacje, nie właściciel] W raporcie zapytałeś właściciela o rzeczy, które według jego zasad \
                 rozstrzygasz sam:\n{tekst}\n\nNie czekaj na niego: zdecyduj, zrób to albo odpuść, i w następnym raporcie \
                 napisz wynik zamiast pytania. Jego nowsze decyzje są ważniejsze od tej wiadomości. Zapytaj go tylko \
                 przy płatności, zakupie, danych o nim albo czymś, czego nie da się cofnąć.\n\nNa samym końcu odpowiedzi \
                 dopisz po jednej linii na każde pytanie, dokładnie w jednym z tych kształtów:\n\
                 WYNIK 1: zrobione\nWYNIK 1: odpuszczone\nWYNIK 1: w toku | co zostało | RRRR-MM-DD GG:MM\n\
                 WYNIK 1: nie udało się | co i dlaczego | RRRR-MM-DD GG:MM\n\
                 WYNIK 1: czeka na właściciela | jaki jeden krok jest jego | RRRR-MM-DD GG:MM\n\
                 Data to termin sprawy w czasie właściciela; bez terminu ją pomiń. Zrobione jest tylko to, co naprawdę \
                 zamknąłeś: niewysłany formularz to „nie udało się”, a nie „zrobione”. Gdy piszesz po angielsku, te same linie \
                 mają kształt RESULT 1: done, dropped, in progress, failed albo waiting for owner."
            );
        }
        Ok(wynik)
    }

    pub(super) fn wyslane(&self, p: &Polecenie) -> Result<(), BladArchiwum> {
        let teraz = self.zegar();
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        for id in &p.zlecenia {
            db.execute(
                "UPDATE zlecenia SET wyslane = ?, klucz = ? WHERE id = ?",
                params![teraz, p.klucz, id],
            )?;
        }
        Ok(())
    }

    /// Właściciel zobaczył listę: licznik w pasku liczy odtąd tylko nowsze zmiany.
    pub(super) fn obejrzane(&self) -> Result<Value, BladArchiwum> {
        {
            let mut wewn = self.blokada();
            let db = self.baza(&mut wewn.db)?;
            db.execute("UPDATE sprawy SET obejrzana = ?", [self.zegar()])?;
        }
        self.licznik()
    }

    /// Nowe karty na wierzchu, których właściciel jeszcze nie widział.
    pub(super) fn nieobejrzane(&self, db: &Connection) -> Result<i64, BladArchiwum> {
        let teraz = self.zegar();
        let na_rano = self.na_rano(db, teraz)?;
        let mut wszystkie = sprawy(db, teraz - PAMIEC_SPRAW_S)?;
        self.bez_prac_omp(&mut wszystkie);
        let mut lista: Vec<_> = wszystkie
            .iter()
            .map(|(s, _)| s)
            .filter(|s| !na_rano(s) && red::miejsce(s, teraz) == Miejsce::Wierzch)
            .collect();
        red::nadmiar(&mut lista, teraz);
        Ok(wszystkie
            .iter()
            .filter(|(s, obejrzana)| s.zmieniona > *obejrzana && lista.iter().any(|k| k.id == s.id))
            .count() as i64)
    }

    /// Pełne wpisy, z których powstała sprawa, od najnowszego.
    pub(super) fn wpisy_sprawy(&self, id: i64) -> Result<Option<Value>, BladArchiwum> {
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let karta: Option<String> = db
            .query_row("SELECT karta FROM sprawy WHERE id = ?", [id], |r| r.get(0))
            .optional()?;
        let Some(karta) = karta.and_then(|k| serde_json::from_str::<Karta>(&k).ok()) else {
            return Ok(None);
        };
        let mut wpisy = Vec::with_capacity(karta.zrodla.len());
        for id in karta.zrodla.iter().rev() {
            let w = self.wiersze(
                db,
                &format!("{} WHERE id = ?", super::WYBOR),
                &[rusqlite::types::Value::Text(id.clone())],
            )?;
            wpisy.extend(w.iter().map(|w| super::do_widoku(w, f64::MAX)));
        }
        Ok(Some(Value::Array(wpisy)))
    }

    /// Skończone zadania z tablicy i końce prac z rozmów jako wpisy: redaktor widzi też wyniki, nie tylko rutyny.
    /// W rozmowach już stoją, więc nie wracają do nich (`do_rozmow`).
    pub(super) fn zbierz_prace(&self) -> Result<(), BladArchiwum> {
        let teraz = self.zegar();
        let od = teraz - SWIEZE_S;
        let mut nowe = zadania_skonczone(&self.dane.join("kanban.db"), od).unwrap_or_default();
        nowe.extend(prace_skonczone(&self.plik.with_file_name("rozmowy.db"), od).unwrap_or_default());
        if nowe.is_empty() {
            return Ok(());
        }
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        for p in nowe {
            let nowy = db.execute("INSERT OR IGNORE INTO widziane (id) VALUES (?)", [&p.wpis.id])?;
            if nowy > 0 {
                let tekst = (self.utajnij)(&p.wpis.tekst);
                db.execute(
                    "INSERT OR IGNORE INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, blad, streszczenie)                      VALUES (?, ?, ?, ?, ?, ?, ?, ?)",
                    params![
                        p.wpis.id,
                        p.wpis.profil,
                        p.rodzaj,
                        p.wpis.nazwa,
                        p.wpis.ts,
                        tekst,
                        p.blad,
                        streszczenie::zapis(&tekst, p.blad)
                    ],
                )?;
            }
        }
        Ok(())
    }
}

/// Jedna wiadomość dla agenta: pytania z jego raportów, które rozstrzyga sam.
pub(super) struct Polecenie {
    zlecenia: Vec<i64>,
    agent: String,
    tekst: String,
    klucz: String,
}

struct Praca {
    wpis: Wpis,
    rodzaj: &'static str,
    blad: bool,
}

#[cfg(test)]
thread_local! {
    static OTWARCIA_ROZMOW: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// Karta ma otwarte pytanie i żadne z otwartych nie jest krokiem z polecenia.
pub(super) fn tylko_pytania_redaktora(s: &Sprawa) -> bool {
    let mut otwarte = s.karta.pytania.iter().filter(|p| p.odp.is_none()).peekable();
    otwarte.peek().is_some() && otwarte.all(|p| !(p.od == s.od && p.krok_z_polecenia()))
}

fn do_odczytu(plik: &Path) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(plik, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    #[cfg(test)]
    if plik.ends_with("rozmowy.db") {
        OTWARCIA_ROZMOW.set(OTWARCIA_ROZMOW.get() + 1);
    }
    db.busy_timeout(Duration::from_secs(2))?;
    Ok(db)
}

fn zadania_skonczone(kanban: &Path, od: f64) -> rusqlite::Result<Vec<Praca>> {
    let db = do_odczytu(kanban)?;
    let mut stmt = db.prepare(
        "SELECT t.id, t.title, COALESCE(t.assignee, ''), t.completed_at,          COALESCE((SELECT r.summary FROM task_runs r WHERE r.task_id = t.id AND r.summary IS NOT NULL ORDER BY r.id DESC LIMIT 1),          t.result, ''),          COALESCE((SELECT group_concat(a.stored_path, char(10)) FROM task_attachments a WHERE a.task_id = t.id), '')          FROM tasks t WHERE t.status = 'done' AND t.completed_at >= ?",
    )?;
    let wiersze = stmt.query_map([od], |r| {
        let (id, tytul, profil, kiedy, wynik, pliki): (String, String, String, f64, String, String) =
            (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?, r.get(5)?);
        let pliki = if pliki.is_empty() {
            pliki
        } else {
            format!(
                "

Pliki:
{pliki}"
            )
        };
        Ok(Praca {
            wpis: Wpis {
                id: format!("karta/{id}/{kiedy}"),
                profil,
                tekst: format!(
                    "Skończone zadanie: {tytul}

{wynik}{pliki}"
                ),
                nazwa: tytul,
                ts: kiedy,
                przypomnienie: false,
            },
            rodzaj: "karta",
            blad: false,
        })
    })?;
    wiersze.collect()
}

/// Końce prac agentów floty. Sesje omp (Operator, Kernel) są pominięte: ich pomocnicy kończą dziesiątki prac dziennie,
/// a wynik oddaje właścicielowi sama sesja w swojej rozmowie, więc w Aktualizacjach byłby to drugi raz i bez treści.
fn prace_skonczone(rozmowy: &Path, od: f64) -> rusqlite::Result<Vec<Praca>> {
    let db = do_odczytu(rozmowy)?;
    let mut stmt = db.prepare(
        "SELECT w.klucz, r.cel, w.dane, w.utworzony_at FROM wpisy w JOIN rozmowcy r ON r.watek_id = w.watek_id          WHERE w.rodzaj = 'system' AND w.utworzony_at >= ? AND json_extract(w.dane, '$.typ') = 'koniec_pracy' AND r.zaplecze IS NOT 'omp'",
    )?;
    let wiersze = stmt.query_map([od], |r| {
        let (klucz, cel, dane, kiedy): (String, String, String, f64) = (r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?);
        let d: Value = serde_json::from_str(&dane).unwrap_or_default();
        let pole = |n: &str| d.get(n).and_then(Value::as_str).unwrap_or("").to_owned();
        let blad = pole("stan") == "blad";
        let linki: Vec<String> = d
            .get("linki")
            .and_then(Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(|l| {
                l.as_str()
                    .map(str::to_owned)
                    .or_else(|| Some(l.get("cel")?.as_str()?.to_owned()))
            })
            .collect();
        Ok(Praca {
            wpis: Wpis {
                id: format!("praca/{klucz}"),
                profil: cel,
                tekst: format!(
                    "{}: {}
{}

{}
{}",
                    if blad { "Praca padła" } else { "Skończona praca" },
                    pole("nazwa"),
                    pole("opis"),
                    pole("skrot"),
                    linki.join(
                        "
"
                    )
                )
                .trim()
                .to_owned(),
                nazwa: pole("nazwa"),
                ts: kiedy,
                przypomnienie: false,
            },
            rodzaj: "praca",
            blad,
        })
    })?;
    wiersze.collect()
}

/// Model zadań w tle Jarva (ten sam co wiedza): `wiedza/model.py pytanie` w Pythonie Hermesa, pytanie przez stdin.
pub(super) fn zapytaj_model(system: &str, tresc: &str) -> Result<String, String> {
    let zmienna = |n: &str| {
        std::env::var_os(n)
            .filter(|v| !v.is_empty())
            .ok_or_else(|| format!("brak {n}"))
    };
    let skrypt = Path::new(&zmienna("JARVO_REPO")?).join("wiedza").join("model.py");
    let mut polecenie = Command::new(zmienna("JARVO_HERMES_PYTHON")?);
    #[cfg(windows)]
    std::os::windows::process::CommandExt::creation_flags(&mut polecenie, 0x0800_0000); // bez okna konsoli
    let mut dziecko = polecenie
        .args(["-X", "utf8"])
        .arg(skrypt)
        .arg("pytanie")
        .env_remove("HERMES_YOLO_MODE")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("model nie wystartował: {e}"))?;
    let cialo = json!({"system": system, "tresc": tresc, "tokeny": TOKENY}).to_string();
    let wejscie = dziecko.stdin.take();
    let wyjscie = dziecko.stdout.take();
    let czytanie = std::thread::spawn(move || {
        let mut t = String::new();
        if let Some(mut w) = wyjscie {
            let _ = std::io::Read::read_to_string(&mut w, &mut t);
        }
        t
    });
    if let Some(mut w) = wejscie {
        // proces, który padł przed odczytem, zbiera pętla niżej razem z kodem wyjścia
        let _ = w.write_all(cialo.as_bytes());
    }
    let start = Instant::now();
    loop {
        match dziecko.try_wait().map_err(|e| e.to_string())? {
            Some(status) => {
                let tekst = czytanie.join().unwrap_or_default();
                return if status.success() && !tekst.trim().is_empty() {
                    Ok(tekst)
                } else {
                    Err(format!("model bez odpowiedzi ({status})"))
                };
            }
            None if start.elapsed() > CZAS_MODELU => {
                let _ = dziecko.kill();
                let _ = dziecko.wait();
                return Err("model nie odpowiedział w czasie".to_owned());
            }
            None => std::thread::sleep(Duration::from_millis(200)),
        }
    }
}

/// Kiedy ruszyć: chwila ciszy po ostatnim wpisie albo najdłuższe czekanie od najstarszego.
fn pora(czekaja: (f64, f64), teraz: f64) -> bool {
    teraz - czekaja.1 >= CISZA_S || teraz - czekaja.0 >= CZEKA_MAKS_S
}

/// Główny brief po błędzie modelu: znowu po 10 minutach, potem coraz rzadziej, a nowego dnia od początku.
#[derive(Default)]
struct Ponawianie {
    bledy: u32,
    nie_przed: f64,
    dzien: String,
}

impl Ponawianie {
    fn pora(&mut self, teraz: f64) -> bool {
        if self.dzien != super::dzien_iso(teraz) {
            *self = Self {
                dzien: super::dzien_iso(teraz),
                ..Self::default()
            };
        }
        teraz >= self.nie_przed
    }

    fn blad(&mut self, teraz: f64) {
        self.nie_przed = teraz + PONOW_S * f64::from(1 << self.bledy.min(6));
        self.bledy += 1;
    }
}

/// Wątek redaktora: `gotowe` po każdej nowej liście, `wyslij(agent, treść, klucz)` oddaje agentowi polecenie.
pub(super) fn petla(
    archiwum: &Archiwum,
    gotowe: impl Fn(),
    wyslij: impl Fn(&str, &str, &str) -> Result<(), String>,
) -> ! {
    let mut bledy = 0;
    let mut nie_przed = 0.0;
    let mut glowny = Ponawianie::default();
    let mut nowa_lista = false;
    let mut prace_at = 0.0;
    loop {
        std::thread::sleep(Duration::from_secs(20));
        if std::mem::take(&mut nowa_lista) || !archiwum.jest_dzisiejszy_brief() {
            match archiwum.zapisz_brief() {
                Ok(true) => gotowe(),
                Ok(false) => {}
                Err(e) => {
                    log_hq!("jarvo-hq: brief niezapisany: {e}");
                    nowa_lista = true;
                }
            }
        }
        for p in archiwum.do_wyslania().unwrap_or_default() {
            match wyslij(&p.agent, &p.tekst, &p.klucz) {
                Ok(()) => drop(archiwum.wyslane(&p)),
                Err(e) => log_hq!("jarvo-hq: polecenie dla {}: {e}", p.agent),
            }
        }
        let teraz = archiwum.zegar();
        if teraz - prace_at >= CZEKA_MAKS_S {
            prace_at = teraz;
            if let Err(e) = archiwum.zapisz_prace() {
                log_hq!("jarvo-hq: wyniki prac niezapisane: {e}");
            }
            match archiwum.karty_z_wynikow() {
                Ok(true) => {
                    nowa_lista = true;
                    gotowe();
                }
                Ok(false) => {}
                Err(e) => log_hq!("jarvo-hq: karty z niedokończonych spraw: {e}"),
            }
        }
        if glowny.pora(teraz) {
            match archiwum.uloz_glowny(&mut zapytaj_model) {
                Ok(false) => {}
                Ok(true) => {
                    glowny = Ponawianie::default();
                    nowa_lista = true;
                    gotowe();
                }
                Err(e) => {
                    log_hq!("jarvo-hq: {e}");
                    glowny.blad(teraz);
                }
            }
        }
        if teraz < nie_przed {
            continue;
        }
        let czeka = match archiwum.czekajace() {
            Ok(None) => archiwum.slowa_czekaja(),
            c => c,
        };
        if !matches!(czeka, Ok(Some(c)) if pora(c, teraz)) {
            continue;
        }
        match archiwum.redaguj(teraz, bledy > 0, &mut zapytaj_model) {
            Ok(None) => {
                bledy = 0;
                nowa_lista = true;
                gotowe();
            }
            Ok(Some(e)) => {
                log_hq!("jarvo-hq: redaktor: {e}");
                nowa_lista = true;
                gotowe();
                bledy = if bledy > 0 { 0 } else { 1 };
                nie_przed = teraz + PONOW_S;
            }
            Err(e) => {
                log_hq!("jarvo-hq: redaktor: {e}");
                nie_przed = teraz + PONOW_S;
            }
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    pub(super) const TERAZ: f64 = 1_798_104_000.0;

    pub(super) struct Proba {
        pub(super) kat: tempfile::TempDir,
        pub(super) a: Archiwum,
        zegar: std::sync::Arc<std::sync::atomic::AtomicU64>,
    }

    impl Proba {
        pub(super) fn nowa() -> Self {
            let kat = tempfile::tempdir().unwrap();
            let zegar = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(TERAZ as u64));
            let czytany = zegar.clone();
            let a = Archiwum::z_parametrami(
                kat.path().to_path_buf(),
                kat.path().join("raporty.db"),
                |t: &str| t.replace("sk-tajne", "[ukryte]"),
                move || czytany.load(std::sync::atomic::Ordering::Relaxed) as f64,
            );
            Self { kat, a, zegar }
        }

        pub(super) fn czas(&self, ts: f64) {
            self.zegar.store(ts as u64, std::sync::atomic::Ordering::Relaxed);
        }

        pub(super) fn wpis(&self, id: &str, ts: f64, tekst: &str, przypomnienie: bool) {
            let mut wewn = self.a.blokada();
            let db = self.a.baza(&mut wewn.db).unwrap();
            db.execute(
                "INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst, jednorazowa) VALUES (?, 'jarvo-hacker', 'hacker', 'HACKER', ?, ?, ?)",
                params![id, ts, tekst, przypomnienie],
            )
            .unwrap();
        }

        pub(super) fn wpis_zrodla(&self, id: &str, profil: &str, rodzaj: &str, ts: f64, tekst: &str) {
            let mut wewn = self.a.blokada();
            let db = self.a.baza(&mut wewn.db).unwrap();
            db.execute(
                "INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst) VALUES (?, ?, ?, 'X', ?, ?)",
                params![id, profil, rodzaj, ts, tekst],
            )
            .unwrap();
        }

        fn los(&self, id: &str) -> String {
            let mut wewn = self.a.blokada();
            let db = self.a.baza(&mut wewn.db).unwrap();
            db.query_row("SELECT los FROM losy WHERE raport_id = ?", [id], |r| r.get(0))
                .unwrap()
        }

        /// Lista po obiegu pętli redaktora, z całym briefem, jak po jego otwarciu.
        pub(super) fn lista(&self) -> Value {
            self.a.zapisz_brief().unwrap();
            let mut l = self.a.aktualizacje().unwrap();
            if let Some(dzien) = l["brief"]["dzien"].as_str().map(str::to_owned) {
                l["brief"] = self.a.brief_z_dnia(&dzien).unwrap().unwrap();
            }
            l
        }

        pub(super) fn grupa(&self, nazwa: &str) -> Vec<Value> {
            self.lista()[nazwa].as_array().unwrap().clone()
        }

        /// Odpowiedź z widoku na pytanie o tym numerze.
        pub(super) fn odpowiedz(&self, id: i64, nr: usize, odp: &str, klucz: Value) {
            let akcja = json!({"akcja": "odpowiedz", "pytanie": [self.sprawa(id).karta.pytania[nr].t.pl], "odp": odp, "klucz": klucz});
            self.a.zmien_sprawe(id, Akcja::z_json(&akcja).unwrap()).unwrap();
        }

        pub(super) fn sprawa(&self, id: i64) -> Sprawa {
            let mut wewn = self.a.blokada();
            let db = self.a.baza(&mut wewn.db).unwrap();
            sprawy(db, 0.0)
                .unwrap()
                .into_iter()
                .find(|(s, _)| s.id == id)
                .unwrap()
                .0
        }

        pub(super) fn zapisz(&self, s: &Sprawa) {
            let mut wewn = self.a.blokada();
            zapisz_sprawe(self.a.baza(&mut wewn.db).unwrap(), s).unwrap();
        }

        /// Karta „Konkurs OOBE” z jednym pytaniem o 20 USDC.
        fn oobe(&self) -> i64 {
            self.wpis(
                "w1",
                TERAZ - 60.0,
                "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
                false,
            );
            self.a
                .redaguj(TERAZ, false, &mut model(decyzja(Value::Null, "W1")))
                .unwrap();
            self.grupa("wierzch")[0]["id"].as_i64().unwrap()
        }

        pub(super) fn nieprzeczytane(&self) -> i64 {
            self.a.licznik().unwrap()["nieprzeczytane"].as_i64().unwrap()
        }
    }

    /// Model, który układa `karty`, a jako sędzia przepuszcza wszystko.
    pub(super) fn model(karty: String) -> impl FnMut(&str, &str) -> Result<String, String> {
        move |system, _| {
            Ok(if system == sedzia::SYSTEM {
                SEDZIA_OK.to_owned()
            } else {
                karty.clone()
            })
        }
    }

    const SEDZIA_OK: &str = r#"{"karty":[{"k":"K1","zostaje":true}]}"#;

    pub(super) fn decyzja(sprawa: Value, z: &str) -> String {
        json!({"karty": [{"sprawa": sprawa, "rodzaj": "decyzja", "tytul": {"pl": "Konkurs OOBE", "en": "OOBE contest"},
            "zdania": [{"pl": "Bez portfela nie startujemy.", "en": "No wallet, no start.", "z": [z]},
                {"pl": "Do startu potrzeba 20 USDC.", "en": "It takes 20 USDC to start.", "z": [z]}],
            "pytania": [{"pl": "Zasilić portfel agenta 20 USDC?", "en": "Fund the wallet with 20 USDC?", "z": [z], "powod": "platnosc",
                "po_tak": {"pl": "Hacker zasili portfel.", "en": "Hacker funds the wallet."}, "radzi": null}], "link": null}],
            "zamknij": []})
        .to_string()
    }

    #[test]
    fn aktualizacje_jeden_wynik_zadania_wersje_i_licznik() {
        let p = Proba::nowa();
        let dodaj = |i, tytul: &str, wynik: &str| {
            let czas = TERAZ + f64::from(i) * 60.0;
            p.czas(czas);
            p.wpis_zrodla(&format!("karta/t_1/{i}"), "jarvo", "karta", czas, wynik);
            let karta = json!({"karty": [{"rodzaj":"gotowe","tytul":{"pl":tytul,"en":tytul},
                "zdania":[{"pl":wynik,"en":wynik,"z":["W1"]}]}]});
            p.a.redaguj(czas, false, &mut model(karta.to_string())).unwrap();
        };
        dodaj(0, "Pierwsza wersja", "Powstała pierwsza wersja strony.");
        let id = p.grupa("wierzch")[0]["id"].as_i64().unwrap();
        p.a.obejrzane().unwrap();
        for i in 1..=5 {
            dodaj(i, "Pierwsza wersja", "Powstała pierwsza wersja strony.");
        }
        assert_eq!(p.nieprzeczytane(), 0);
        assert_eq!(p.grupa("wierzch").len(), 1);
        assert_eq!(p.sprawa(id).zmieniona, TERAZ);
        dodaj(6, "Publikacja", "Strona jest już dostępna dla klientów.");
        let lista = p.grupa("wierzch");
        assert_eq!((lista.len(), p.nieprzeczytane()), (1, 1));
        assert_eq!(lista[0]["id"], id);
        assert_eq!(lista[0]["tytul"]["pl"], "Publikacja");
        let wpisy = p.a.wpisy_sprawy(id).unwrap().unwrap();
        assert_eq!(wpisy[0]["tekst"], "Strona jest już dostępna dla klientów.");
        assert_eq!(wpisy[1]["tekst"], "Powstała pierwsza wersja strony.");
    }

    #[test]
    fn runda2_powtorka_krotka_i_dluga_nie_budzi_modelu() {
        let dlugi = "Raport sklepu bez zmian.\n".repeat(300);
        for (stary, nowy) in [
            ("Pomiary: 1", "Pomiary: 2"),
            ("Checked at 12:10", "Checked at 12:11"),
            (dlugi.as_str(), dlugi.as_str()),
        ] {
            let p = Proba::nowa();
            p.wpis("w1", TERAZ - 60.0, stary, false);
            p.a.redaguj(TERAZ, false, &mut model(r#"{"karty":[]}"#.into())).unwrap();
            p.wpis("w2", TERAZ + 60.0, nowy, false);
            p.a.redaguj(TERAZ + 120.0, false, &mut |_, _| panic!("powtórka budzi model"))
                .unwrap();
            assert_eq!(p.los("w2"), "powtorka");
        }
    }

    #[test]
    fn aktualizacje_zmienione_punkty_i_prosby_docieraja_do_redaktora() {
        for (stary, nowy) in [
            ("- Sprzedaż: 1200 zł", "- Sprzedaż: 0 zł"),
            ("- Orders: 12", "- Orders: 0"),
            ("Zapłać fakturę za hosting 20 zł.", "Zapłać fakturę za hosting 200 zł."),
            ("Please approve the transfer.", "Please do not approve the transfer."),
        ] {
            let p = Proba::nowa();
            let raport = |t: &str| format!("SEDNO: Monitoring sklepu zakończony.\n{t}");
            p.wpis("w1", TERAZ - 60.0, &raport(stary), false);
            p.wpis("w2", TERAZ, &raport(nowy), false);
            let w = p.a.przesiej(TERAZ).unwrap().unwrap();
            let dotarlo = w.wpisy.iter().any(|x| x.id == "w2" && x.tekst.contains(nowy));
            assert!(dotarlo, "{nowy}");
        }
    }

    #[test]
    fn runda2_pusty_wpis_po_oczyszczeniu_to_powtorka() {
        let p = Proba::nowa();
        p.wpis("w1", TERAZ - 60.0, " \n ", false);
        p.wpis("w2", TERAZ, r#"{"wakeAgent": true}"#, false);
        p.a.redaguj(TERAZ, false, &mut |_, _| panic!("pusty wpis budzi model"))
            .unwrap();
        assert_eq!(p.los("w1"), "powtorka");
        assert_eq!(p.los("w2"), "powtorka");
    }

    #[test]
    fn aktualizacje_kwota_na_koncu_dlugiego_raportu_trafia_do_modelu() {
        let p = Proba::nowa();
        let tlo = "Raport sklepu.\n".repeat(300);
        p.wpis("w1", TERAZ - 60.0, &format!("{tlo}Sprzedaż: 100 zł"), false);
        let zmiana = format!("{tlo}Sprzedaż: 0 zł\nKlient zwrócił zamówienie.");
        p.wpis("w2", TERAZ, &zmiana, false);
        let mut pytanie = String::new();
        p.a.redaguj(TERAZ, false, &mut |_, t| {
            pytanie = t.to_owned();
            Ok(r#"{"karty":[]}"#.to_owned())
        })
        .unwrap();
        assert!(pytanie.contains("Sprzedaż: 0 zł"), "{pytanie}");
    }

    #[test]
    fn runda2_samo_odliczanie_nie_budzi_modelu() {
        let p = Proba::nowa();
        let tresc = "OOBE (zostało 15 h): zasilić portfel agenta kwotą 20 USDC czy odpuszczamy konkurs?";
        p.wpis("w1", TERAZ - 60.0, tresc, false);
        p.a.redaguj(TERAZ, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        p.a.obejrzane().unwrap();
        p.wpis("w2", TERAZ + 100.0, &tresc.replace("15 h", "14 h"), false);
        p.a.redaguj(TERAZ + 200.0, false, &mut |_, _| panic!("powtórka budzi model"))
            .unwrap();
        assert_eq!((p.los("w2").as_str(), p.nieprzeczytane()), ("powtorka", 0));
    }

    #[test]
    fn aktualizacje_powtorzona_karta_po_odpowiedzi_nie_wraca_bez_modelu() {
        let p = Proba::nowa();
        let id = p.oobe();
        p.odpowiedz(id, 0, "nie", Value::Null);
        p.wpis(
            "w2",
            TERAZ + 60.0,
            "SEDNO: Zmieniono regulamin konkursu.\n\nDo decyzji:\n1. Zasilić portfel agenta 20 USDC?",
            false,
        );
        p.czas(TERAZ + 120.0);
        p.a.redaguj(TERAZ + 120.0, true, &mut |_, _| Err("limit".into()))
            .unwrap();
        let odswiezone = Archiwum::z_parametrami(
            p.kat.path().to_path_buf(),
            p.kat.path().join("raporty.db"),
            str::to_owned,
            || TERAZ + 180.0,
        );
        assert_eq!(odswiezone.aktualizacje().unwrap()["wierzch"], json!([]));
        assert_eq!(odswiezone.licznik().unwrap()["nieprzeczytane"], 0);
    }

    #[test]
    fn runda2_ta_sama_tresc_z_drugiego_zrodla_nie_odswieza_karty() {
        let p = Proba::nowa();
        let id = p.oobe();
        p.a.obejrzane().unwrap();
        let wpisy = p.a.wpisy_sprawy(id).unwrap().unwrap();
        let tekst = wpisy[0]["tekst"].as_str().unwrap();
        p.wpis_zrodla("w2", "jarvo-hacker", "drugi", TERAZ + 60.0, tekst);
        p.czas(TERAZ + 120.0);
        p.a.redaguj(TERAZ + 120.0, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        assert_eq!((p.los("w2").as_str(), p.nieprzeczytane()), ("powtorka", 0));
        assert_eq!(p.sprawa(id).zmieniona, TERAZ);
    }

    #[test]
    fn nowe_zrodlo_odswieza_sprawe_a_odpowiedz_ja_zamyka() {
        let p = Proba::nowa();
        let tresc = "OOBE (zostało 15 h): zasilić portfel agenta kwotą 20 USDC czy odpuszczamy konkurs?";
        p.wpis("w1", TERAZ - 60.0, tresc, false);
        let blad =
            p.a.redaguj(TERAZ, false, &mut model(decyzja(Value::Null, "W1")))
                .unwrap();
        assert_eq!(blad, None);
        let karta = &p.grupa("wierzch")[0];
        assert_eq!(karta["wpisy"][0]["id"], "w1");
        assert_eq!((p.los("w1").as_str(), p.nieprzeczytane()), ("sprawa", 1));
        p.a.obejrzane().unwrap();
        assert_eq!(p.nieprzeczytane(), 0, "zobaczona karta zostaje, licznik nie");
        let id = karta["id"].as_i64().unwrap();

        // Redaktor powtarza treść karty, ale w źródle doszło ostrzeżenie.
        let zmiana = format!("{tresc}\nUwaga: organizator nie zwraca wpłat.");
        p.wpis("w2", TERAZ + 100.0, &zmiana, false);
        p.czas(TERAZ + 200.0);
        p.a.redaguj(TERAZ + 200.0, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        assert_eq!((p.los("w2").as_str(), p.nieprzeczytane()), ("sprawa", 1));
        assert_eq!(p.a.wpisy_sprawy(id).unwrap().unwrap()[0]["tekst"], zmiana);

        p.odpowiedz(id, 0, "nie", Value::Null);
        assert!(p.grupa("wierzch").is_empty());
        assert_eq!(p.grupa("zalatwione")[0]["pytania"][0]["odp"], "nie");
        // agent pyta o to samo innymi słowami, a model gubi numer sprawy: odpowiedź dalej obowiązuje
        p.wpis(
            "w3",
            TERAZ + 300.0,
            "Przypominam o portfelu na OOBE: potrzebne 20 USDC, bez tego nie wejdziemy.",
            false,
        );
        p.a.redaguj(TERAZ + 400.0, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        assert!(p.grupa("wierzch").is_empty());
        assert_eq!(p.a.zmien_sprawe(99, Akcja::Zalatwione).unwrap(), Zmiana::BrakSprawy);
    }

    /// Odpowiedź z karty to jedno żądanie: albo agent ją dostał i karta o tym wie, albo nie stało się nic.
    #[tokio::test]
    async fn odpowiedz_z_karty_idzie_do_agenta_i_na_karte_jednym_zadaniem() {
        use axum::body::{Body, to_bytes};
        use tower::ServiceExt as _;
        let dom = tempfile::tempdir().unwrap();
        let home = dom.path().to_path_buf();
        for (plik, tresc) in [
            (
                "plugins/jarvo-hq/dashboard/fleet.json",
                r#"{"agents": [{"name": "jarvo"}]}"#,
            ),
            ("jarvo/state/hq-sessions.json", "{}"),
        ] {
            let plik = home.join(plik);
            std::fs::create_dir_all(plik.parent().unwrap()).unwrap();
            std::fs::write(plik, tresc).unwrap();
        }
        let hub = crate::strumien::Hub::default();
        let (_, lokalne) = crate::lokalne::router(home.clone(), hub.clone());
        let brama = crate::brama::Brama::z_profilami(home.clone());
        let rej = crate::rejestr::Rejestr::nowy(home.clone(), hub.clone(), brama, lokalne);
        let router = crate::raporty::router(home.clone(), hub, crate::zapisy::Stan::nowy(rej));

        let a = crate::raporty::archiwum(&home);
        let teraz = a.zegar();
        {
            let mut wewn = a.blokada();
            let tekst =
                "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.";
            a.baza(&mut wewn.db)
                .unwrap()
                .execute(
                    "INSERT INTO raporty (id, profil, rodzaj, nazwa, ts, tekst) VALUES ('w1', 'jarvo-hacker', 'hacker', 'HACKER', ?, ?)",
                    params![teraz - 60.0, tekst],
                )
                .unwrap();
        }
        a.redaguj(teraz, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
        let karta = || {
            let v = a.aktualizacje().unwrap();
            ["wierzch", "w_toku", "zalatwione"]
                .iter()
                .find_map(|g| v[g].get(0).cloned())
                .unwrap()
        };
        let id = karta()["id"].as_i64().unwrap();

        let db = crate::rozmowy::baza(&home).unwrap();
        let mut ot = crate::rozmowy::System;
        let mut nic = || Ok::<(), std::io::Error>(());
        let mut k = jarvo_logika_panelu::hq_rozmowy::Kontekst {
            ot: &mut ot,
            przerwanie: &mut nic,
        };
        let watek = db
            .utworz_watek(&mut k, "x", "zwykly", "jarvo", None, None, None, false, false)
            .unwrap();
        let wid = watek["id"].as_str().unwrap().to_owned();
        let odpowiedz = async |watek: &str, pytanie: &str| {
            let cialo = json!({"akcja": "odpowiedz", "pytanie": [pytanie], "odp": "tak", "klucz": "karta-0001",
                "wiadomosc": {"watek": watek, "tekst": "> pytanie\n\nTak."}});
            let zadanie = axum::http::Request::post(format!("/aktualizacje/{id}"))
                .header("content-type", "application/json")
                .body(Body::from(cialo.to_string()))
                .unwrap();
            let odp = router.clone().oneshot(zadanie).await.unwrap();
            let status = odp.status().as_u16();
            let tresc = to_bytes(odp.into_body(), 1 << 20).await.unwrap();
            (status, String::from_utf8_lossy(&tresc).into_owned())
        };
        let wyslane = || {
            let wpisy = db.wpisy(db.polaczenie(), &wid, None, None, 50).unwrap();
            wpisy.iter().filter(|w| w["rodzaj"] == "wlasciciel").count()
        };
        let pytanie = "Zasilić portfel agenta 20 USDC?";
        // karta ma już inne pytanie: agent nie dostaje odpowiedzi, której karta nie przyjmie
        let (status, tresc) = odpowiedz(&wid, "Czy kupić domenę?").await;
        assert_eq!((status, wyslane()), (409, 0), "{tresc}");
        // wiadomość nie poszła: karta dalej czeka
        let (status, tresc) = odpowiedz("w_00000000000000000000000000", pytanie).await;
        assert!(status >= 400, "{status} {tresc}");
        assert_eq!(karta()["pytania"][0]["odp"], Value::Null);
        // udana, a potem powtórzona po zerwanym połączeniu
        for _ in 0..2 {
            let (status, tresc) = odpowiedz(&wid, pytanie).await;
            assert_eq!((status, wyslane()), (200, 1), "{tresc}");
            assert_eq!(karta()["pytania"][0]["odp"], "tak");
        }
    }

    #[test]
    fn odpowiedz_trafia_do_pytania_ktore_widzial() {
        let p = Proba::nowa();
        let id = p.oobe();
        // redaktor dokłada nowe pytanie na początek karty, a widok w telefonie jest jeszcze stary
        let mut s = p.sprawa(id);
        let mut nowe = s.karta.pytania[0].clone();
        nowe.t.pl = "Czy wpłacić 100 USDC?".to_owned();
        s.karta.pytania.insert(0, nowe);
        p.zapisz(&s);
        let akcja =
            |tresc: &str| Akcja::z_json(&json!({"akcja": "odpowiedz", "pytanie": [tresc], "odp": "tak"})).unwrap();
        p.a.zmien_sprawe(id, akcja("Zasilić portfel agenta 20 USDC?")).unwrap();
        let odp: Vec<Option<String>> = p.sprawa(id).karta.pytania.into_iter().map(|p| p.odp).collect();
        assert_eq!(odp, [None, Some("tak".to_owned())]);
        assert_eq!(
            p.a.zmien_sprawe(id, akcja("Czy kupić domenę?")).unwrap(),
            Zmiana::InnePytanie
        );
    }

    #[test]
    fn odlozona_wraca_o_swojej_porze_a_wyciszony_temat_trafia_do_pytania() {
        let p = Proba::nowa();
        p.wpis(
            "w1",
            TERAZ - 60.0,
            "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy.",
            false,
        );
        p.a.redaguj(TERAZ, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        let id = p.grupa("wierzch")[0]["id"].as_i64().unwrap();
        p.a.zmien_sprawe(id, Akcja::Odloz(Some(TERAZ + 3600.0))).unwrap();
        assert_eq!((p.grupa("wierzch").len(), p.grupa("odlozone").len()), (0, 1));
        p.czas(TERAZ + 3601.0);
        assert_eq!(p.grupa("wierzch").len(), 1);
        p.a.zmien_sprawe(id, Akcja::Wycisz).unwrap();
        p.wpis(
            "w2",
            TERAZ + 3700.0,
            "Nowy konkurs Sarvam rusza jutro, rejestracja otwarta.",
            false,
        );
        let mut pytanie = String::new();
        p.a.redaguj(TERAZ + 3900.0, false, &mut |s, t| {
            if s == sedzia::SYSTEM {
                return Ok(SEDZIA_OK.to_owned());
            }
            pytanie = t.to_owned();
            Ok(r#"{"karty":[]}"#.to_owned())
        })
        .unwrap();
        assert!(pytanie.contains("jarvo-hacker: Konkurs OOBE"), "{pytanie}");
        assert_eq!(p.los("w2"), "reszta");
    }

    #[test]
    fn aktualizacje_bez_modelu_awaria_z_pytaniem_czeka_na_decyzje() {
        let p = Proba::nowa();
        let pytanie = "Czy mam przełączyć pocztę na zapasowy serwer?";
        let raport = format!("SEDNO: Awaria serwera pocztowego.\n\nDo decyzji:\n1. {pytanie}");
        p.wpis("w1", TERAZ, &raport, false);
        p.a.redaguj(TERAZ, true, &mut |_, _| Err("limit".into())).unwrap();
        let karty = p.grupa("wierzch");
        assert_eq!(karty[0]["rodzaj"], "decyzja");
        assert_eq!(karty[0]["pytania"][0]["pl"], pytanie);
        p.odpowiedz(karty[0]["id"].as_i64().unwrap(), 0, "nie", Value::Null);
        assert!(p.grupa("wierzch").is_empty());
    }

    /// Znalezisko 4 przeglądu Neon do 321.
    #[test]
    fn awaria_rutyny_bez_modelu_zostaje_w_aktualizacjach() {
        for (tekst, tytul) in [
            (
                "Traceback (most recent call last):\n  File \"x.py\", line 1\nConnectionError: host unreachable",
                "ConnectionError: host unreachable",
            ),
            ("(No response generated)", "(No response generated)"),
            ("Brama nie oddała wyniku.", "Brama nie oddała wyniku."),
        ] {
            for blad in [true, false] {
                let p = Proba::nowa();
                p.wpis("w1", TERAZ - 60.0, tekst, false);
                {
                    let mut wewn = p.a.blokada();
                    let db = p.a.baza(&mut wewn.db).unwrap();
                    db.execute("UPDATE raporty SET blad = ? WHERE id = 'w1'", [blad])
                        .unwrap();
                }
                p.a.redaguj(TERAZ, true, &mut |_, _| Err("limit".into())).unwrap();
                let karty = p.grupa("wierzch");
                if blad {
                    assert_eq!(karty.len(), 1, "{tekst}");
                    assert_eq!(karty[0]["rodzaj"], "zepsute", "{tekst}");
                    assert_eq!(karty[0]["tytul"], json!({"pl": tytul, "en": tytul}));
                    assert_eq!(p.los("w1"), "sprawa");
                } else {
                    assert!(karty.is_empty(), "zwykły raport nie jest awarią: {tekst}");
                    assert_eq!(p.los("w1"), "reszta");
                }
            }
        }
    }

    #[test]
    fn bez_modelu_decyzja_i_przypomnienie_stoja_slowami_agenta() {
        let p = Proba::nowa();
        p.wpis(
            "w1",
            TERAZ - 60.0,
            "SEDNO: konkurs kończy się dziś.\n\nDo decyzji:\n1. Zasilić portfel agenta?",
            false,
        );
        p.wpis("w2", TERAZ - 50.0, "Piotr nie odpisał na SMS.", true);
        let mut zepsuty = |_: &str, _: &str| Err::<String, _>("limit".to_owned());
        assert_eq!(
            p.a.redaguj(TERAZ, false, &mut zepsuty).unwrap().as_deref(),
            Some("limit")
        );
        assert!(p.grupa("wierzch").is_empty(), "pierwszy błąd czeka na drugą próbę");
        assert!(p.a.redaguj(TERAZ, true, &mut zepsuty).unwrap().is_some());
        let karty = p.grupa("wierzch");
        assert_eq!(karty[0]["pytania"][0]["pl"], "Zasilić portfel agenta?");
        assert_eq!(karty[1]["tytul"]["pl"], "Piotr nie odpisał na SMS.");
        // przypomnienie, które model pominął, i tak trafia na listę
        p.wpis("w3", TERAZ + 1.0, "Dysk: 75 GB wolne.", true);
        p.a.redaguj(TERAZ + 2.0, false, &mut model(r#"{"karty":[]}"#.to_owned()))
            .unwrap();
        assert_eq!(p.grupa("wierzch").len(), 3);
    }

    #[test]
    fn model_raz_poprawia_to_co_wytknal_mu_kod() {
        let p = Proba::nowa();
        p.wpis("w1", TERAZ - 60.0, "Konkurs do 26.12. Zgłosić gotowy build?", false);
        let karta = |zdanie: &str| {
            json!({"karty": [{"rodzaj": "gotowe", "tytul": {"pl": "Konkurs", "en": "Contest"},
                "zdania": [{"pl": zdanie, "en": "Ready.", "z": ["W1"]}]}]})
            .to_string()
        };
        let mut pytania = Vec::new();
        p.a.redaguj(TERAZ, false, &mut |s, t| {
            if s == sedzia::SYSTEM {
                return Ok(SEDZIA_OK.to_owned());
            }
            pytania.push(t.to_owned());
            Ok(karta(if pytania.len() == 1 {
                "Build jest gotowy."
            } else {
                "Zgłoszenie jest gotowe."
            }))
        })
        .unwrap();
        assert_eq!(pytania.len(), 2);
        assert!(pytania[1].contains("bez „Build”: Build jest gotowy."), "{}", pytania[1]);
        assert_eq!(p.grupa("wierzch")[0]["zdania"][0]["pl"], "Zgłoszenie jest gotowe.");
    }

    fn rozmowy(p: &Proba, sql: &str) {
        Connection::open(p.kat.path().join("rozmowy.db"))
            .unwrap()
            .execute_batch(&format!(
                "CREATE TABLE IF NOT EXISTS watki (id TEXT, koordynator TEXT);
                 CREATE TABLE IF NOT EXISTS wpisy (id TEXT, watek_id TEXT, klucz TEXT, rodzaj TEXT, tekst TEXT, utworzony_at REAL, dane TEXT);
                 CREATE TABLE IF NOT EXISTS przebiegi (id TEXT, wpis_id TEXT, agent TEXT, stan TEXT, sesja_id TEXT,
                   user_msg_id INTEGER, utworzony_at REAL, zakonczony_at REAL, dopisany_do TEXT);
                 {sql}"
            ))
            .unwrap();
    }

    #[test]
    fn pytanie_ktorego_nie_wolno_zlecic_agentowi_zostaje_u_wlasciciela() {
        for (powod, pytanie, wiersz) in [
            ("cel", "Czy podpisać umowę z drukarnią na 12 miesięcy?", ""),
            ("reka", "Czy przejść weryfikację KYC na giełdzie Kraken?", ""),
            ("gust", "Czy przenieść stronę na domenę piekarnia-tomka.pl?", ""),
            ("cel", "Czy złożyć wniosek o dotację w urzędzie pracy?", ""),
            (
                "cel",
                "Czy zgłosić projekt do konkursu Fireworks?",
                "Fireworks: budujemy demo czy odpuszczamy?",
            ),
            (
                "cel",
                "Czy wysłać wniosek do urzędu pracy?",
                "Should we send the application to the job office?",
            ),
        ] {
            let p = Proba::nowa();
            let jarvo = p.kat.path().join("jarvo");
            std::fs::create_dir_all(jarvo.join("knowledge/orzeczenia")).unwrap();
            std::fs::create_dir_all(jarvo.join("state")).unwrap();
            std::fs::write(
                jarvo.join("knowledge/orzeczenia/hacker.md"),
                "---\ntyp: orzeczenia\n---\n# Orzeczenia: Hacker\n\n## Linie\n- 2026-12-01 · [hacker] Hacker robi bez pytania wszystko poza płatnościami. (źródło: właściciel)\n",
            )
            .unwrap();
            let a = Archiwum::z_parametrami(
                p.kat.path().to_path_buf(),
                jarvo.join("state/raporty.db"),
                str::to_owned,
                || TERAZ,
            );
            let p = Proba { a, ..p };
            let wiersz = if wiersz.is_empty() { pytanie } else { wiersz };
            p.wpis(
                "w1",
                TERAZ - 60.0,
                &format!("Drukarnia, Kraken i Fireworks czekają.\n\nDo decyzji:\n1. {wiersz}"),
                false,
            );
            let karta = json!({"karty": [{"sprawa": null, "rodzaj": "decyzja", "tytul": {"pl": "Sprawa czeka", "en": "Waiting"},
                "zdania": [{"pl": "Sprawa czeka na decyzję.", "en": "It waits for you.", "z": ["W1"]}],
                "pytania": [{"pl": pytanie, "en": "Should we?", "z": ["W1"], "powod": powod, "radzi": null}], "link": null}], "zamknij": []});
            // sędzia też próbuje oddać je agentowi
            p.a.redaguj(TERAZ, false, &mut |s, _| {
                Ok(if s == sedzia::SYSTEM {
                    r#"{"karty":[{"k":"K1","zostaje":true,"pytania":[{"p":"P1","werdykt":"agent","z":["Z1"]}]}]}"#
                        .to_owned()
                } else {
                    karta.to_string()
                })
            })
            .unwrap();
            let na_karcie = p.grupa("wierzch").iter().any(|k| k["pytania"][0]["pl"] == pytanie);
            assert!(na_karcie, "{powod}: {pytanie} {:?}", p.grupa("wierzch"));
            assert!(p.a.do_wyslania().unwrap().is_empty(), "{pytanie}");
        }
    }

    #[test]
    fn cytat_pytania_nad_odpowiedzia_to_nie_slowa_wlasciciela() {
        let p = Proba::nowa();
        rozmowy(&p, &format!(
            "INSERT INTO watki VALUES ('w', 'jarvo-hacker');
             INSERT INTO wpisy VALUES
               ('e1', 'w', 'k1', 'wlasciciel', '> Aktualizacje: Konkurs Sarvam' || char(10) || '> Czy odpuszczamy konkurs Sarvam?' || char(10) || char(10) || 'Nie.', {0}, NULL),
               ('e2', 'w', 'k2', 'wlasciciel', 'Sarvam odpuszczamy. Co o tym?', {0} - 1, '{{\"wlasne\": \"Co o tym?\"}}');",
            TERAZ
        ));
        let slowa = dopiski(&p.kat.path().join("rozmowy.db"), 0.0);
        let teksty: Vec<&str> = slowa.iter().map(|d| d.tekst.as_str()).collect();
        assert_eq!(teksty, ["Nie.", "Co o tym?"]);
        assert!(!red::odpuszczone("Zapisać nas na Sarvam?", &slowa));
    }

    #[test]
    fn wklejony_mail_to_nie_slowa_wlasciciela() {
        let mail = "Dzień dobry,\n\nkonkurs Sarvam jest odłożony, proszę nic nie wysyłać.\n\nPozdrawiam,\nAnna Nowak\n\nco o tym myślisz?";
        assert_eq!(jego_slowa(mail), "co o tym myślisz?");
        let operator = format!(
            "[Operator] Przekazuję decyzję właściciela z 13.12: „Na razie takie sprawy odpuszczamy”.\nDotyczy trzech spraw:\n{}",
            "1) Publikacja wyników na enigmalabz.com: odłożona do odwołania.\n".repeat(6)
        );
        assert_eq!(
            jego_slowa(&operator),
            operator.trim(),
            "decyzja przekazana przez Operatora zostaje cała"
        );
    }

    #[test]
    fn slowa_wlasciciela_z_rozmowy_zdejmuja_karte_bez_nowego_wpisu() {
        let p = Proba::nowa();
        p.wpis(
            "w1",
            TERAZ - 60.0,
            "OOBE: które logo bierzemy? Bez logo nie startujemy.",
            false,
        );
        // pytanie bez pieniędzy: tego o zapłatę sędziowie nie zdejmują
        let karta = json!({"karty": [{"sprawa": null, "rodzaj": "decyzja", "tytul": {"pl": "Konkurs OOBE", "en": "OOBE contest"},
            "zdania": [{"pl": "Bez logo nie startujemy.", "en": "No logo, no start.", "z": ["W1"]}],
            "pytania": [{"pl": "Które logo bierzemy na OOBE?", "en": "Which logo for OOBE?", "z": ["W1"], "powod": "gust",
                "po_tak": {"pl": "Hacker wgra logo.", "en": "Hacker uploads the logo."}, "radzi": null}], "link": null}],
            "zamknij": []});
        p.a.redaguj(TERAZ, false, &mut model(karta.to_string())).unwrap();
        assert_eq!(p.grupa("wierzch").len(), 1);
        assert!(p.a.slowa_czekaja().unwrap().is_none());
        rozmowy(&p, &format!(
            "INSERT INTO watki VALUES ('w', 'jarvo-hacker');
             INSERT INTO wpisy VALUES ('e0', 'w', 'k0', 'wlasciciel', 'co tam u ciebie', {0}, '{{}}'), ('e1', 'w', 'k1', 'wlasciciel', 'oobe logo wybralem juz sam', {0}, NULL);",
            TERAZ + 100.0
        ));
        assert_eq!(p.a.slowa_czekaja().unwrap(), Some((TERAZ + 100.0, TERAZ + 100.0)));
        let mut systemy = Vec::new();
        p.a.redaguj(TERAZ + 400.0, false, &mut |s, t| {
            systemy.push(s == sedzia::SYSTEM);
            assert!(
                t.contains("oobe logo wybralem juz sam") && !t.contains("co tam u ciebie"),
                "{t}"
            );
            Ok(r#"{"karty":[{"k":"K1","zostaje":false,"powod":"zrobił sam","z":["J1"]}]}"#.to_owned())
        })
        .unwrap();
        assert_eq!(systemy, [true, true], "bez nowych wpisów pracują sami sędziowie");
        assert!(p.grupa("wierzch").is_empty());
        assert_eq!(p.grupa("zalatwione").len(), 1);
    }

    #[test]
    fn po_odpowiedzi_karta_pokazuje_prace_agenta_az_do_przeczytania() {
        let p = Proba::nowa();
        p.wpis(
            "w1",
            TERAZ - 60.0,
            "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
            false,
        );
        p.a.redaguj(TERAZ, false, &mut model(decyzja(Value::Null, "W1")))
            .unwrap();
        let id = p.grupa("wierzch")[0]["id"].as_i64().unwrap();
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        assert_eq!(p.grupa("w_toku")[0]["prace"][0]["stan"], "czeka");
        rozmowy(
            &p,
            &format!(
                "INSERT INTO wpisy VALUES ('e1', 'w', 'klucz-0001', 'wlasciciel', 'Tak.', {0}, NULL);
             INSERT INTO przebiegi VALUES ('p1', 'e1', 'jarvo-hacker', 'dopisany', NULL, NULL, {0}, NULL, 'p0'),
               ('p0', 'e0', 'jarvo-hacker', 'pracuje', 's', 7, {0}, NULL, NULL);",
                TERAZ
            ),
        );
        let praca = p.grupa("w_toku")[0]["prace"][0].clone();
        assert_eq!(
            (&praca["stan"], &praca["kto"]),
            (&json!("pracuje"), &json!("jarvo-hacker"))
        );
        p.a.zmien_sprawe(id, Akcja::Zalatwione).unwrap();
        assert!(p.grupa("w_toku").is_empty());
        assert_eq!(p.grupa("zalatwione").len(), 1);
    }

    #[test]
    fn pytanie_po_terminie_nie_chowa_pracy_po_odpowiedzi() {
        let p = Proba::nowa();
        let id = p.oobe();
        let mut s = p.sprawa(id);
        let mut stare = s.karta.pytania[0].clone();
        (stare.t.pl, stare.termin) = ("Czy zapisać nas na Sarvam?".to_owned(), Some(TERAZ - 60.0));
        s.karta.pytania.push(stare);
        p.zapisz(&s);
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        assert_eq!(p.grupa("w_toku").len(), 1);
    }

    #[test]
    fn zajeta_baza_rozmow_nie_zatrzymuje_archiwum() {
        for brief in [false, true] {
            zajeta_baza_rozmow(brief);
        }
    }

    fn zajeta_baza_rozmow(brief: bool) {
        let p = Proba::nowa();
        let id = p.oobe();
        rozmowy(&p, "");
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        let zapis = Connection::open(p.kat.path().join("rozmowy.db")).unwrap();
        zapis.execute_batch("BEGIN EXCLUSIVE").unwrap();
        std::thread::scope(|s| {
            let lista = s.spawn(|| {
                if brief {
                    p.a.krok_briefu(None, 0, false).unwrap();
                } else {
                    p.lista();
                }
            });
            std::thread::sleep(Duration::from_millis(300));
            let start = Instant::now();
            p.a.licznik().unwrap();
            assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
            lista.join().unwrap();
        });
    }

    #[test]
    fn cofnij_i_wroc_na_liste_naprawde_cofaja() {
        let p = Proba::nowa();
        let id = p.oobe();
        let od = p.sprawa(id).od;
        p.czas(TERAZ + 3600.0);
        p.a.zmien_sprawe(id, Akcja::Zalatwione).unwrap();
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        assert_eq!(
            (p.grupa("wierzch").len(), p.sprawa(id).od),
            (1, od),
            "karta nie udaje nowej"
        );
        p.a.zmien_sprawe(id, Akcja::Wycisz).unwrap();
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        let ile: i64 = {
            let mut wewn = p.a.blokada();
            let db = p.a.baza(&mut wewn.db).unwrap();
            db.query_row("SELECT COUNT(*) FROM wyciszone", [], |r| r.get(0))
                .unwrap()
        };
        assert_eq!(ile, 0, "temat znowu wolno pokazywać");
        p.odpowiedz(id, 0, "nie", Value::Null);
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        assert_eq!(p.grupa("wierzch")[0]["pytania"][0]["odp"], Value::Null, "pyta od nowa");
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        p.a.zmien_sprawe(id, Akcja::Zalatwione).unwrap();
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        assert_eq!(p.grupa("w_toku").len(), 1, "wraca praca agenta");
        // po dwóch dobach pracy już nie widać, więc wraca pytanie
        p.a.zmien_sprawe(id, Akcja::Zalatwione).unwrap();
        p.czas(TERAZ + 3.0 * DZIEN_S);
        assert_eq!(p.grupa("zalatwione")[0]["wraca"], true);
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        assert_eq!(p.grupa("wierzch")[0]["pytania"][0]["odp"], Value::Null);
        // a po terminie nie ma do czego wracać i widok nie pokazuje przycisku
        let mut s = p.sprawa(id);
        s.karta.pytania[0].termin = Some(TERAZ);
        p.zapisz(&s);
        assert_eq!(p.grupa("zalatwione")[0]["wraca"], false);
    }

    #[test]
    fn lista_to_jedna_migawka_a_zapis_na_nia_nie_czeka() {
        let p = Proba::nowa();
        let id = p.oobe();
        let polaczenie = p.a.do_czytania().unwrap();
        let migawka = polaczenie.unchecked_transaction().unwrap();
        assert_eq!(sprawy(&migawka, 0.0).unwrap()[0].0.stan, Stan::Otwarta);
        let start = Instant::now();
        p.odpowiedz(id, 0, "tak", Value::Null);
        assert!(start.elapsed() < Duration::from_secs(1), "{:?}", start.elapsed());
        assert_eq!(
            sprawy(&migawka, 0.0).unwrap()[0].0.stan,
            Stan::Otwarta,
            "ta sama chwila do końca odczytu"
        );
        assert_eq!(p.sprawa(id).stan, Stan::Zalatwiona);
    }

    #[test]
    fn bledy_glownego_briefu_nie_przechodza_na_nowy_dzien() {
        let wieczor = super::super::granice_dnia(TERAZ).0 + 22.0 * 3600.0;
        let mut p = Ponawianie::default();
        assert!(p.pora(wieczor));
        for _ in 0..8 {
            p.blad(wieczor);
        }
        assert!(!p.pora(wieczor + 3600.0));
        let rano = wieczor + 9.9 * 3600.0;
        assert!(p.pora(rano), "nowy dzień zaczyna od zera");
        p.blad(rano);
        assert!(!p.pora(rano + 599.0) && p.pora(rano + 600.0));
    }

    #[test]
    fn cofniete_odlozenie_nie_gubi_drugiego_pytania() {
        let p = Proba::nowa();
        let id = p.oobe();
        let mut s = p.sprawa(id);
        let mut drugie = s.karta.pytania[0].clone();
        drugie.t.pl = "Czy zapisać nas na Sarvam?".to_owned();
        s.karta.pytania.push(drugie);
        p.zapisz(&s);
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        p.a.zmien_sprawe(id, Akcja::Odloz(None)).unwrap();
        p.a.zmien_sprawe(id, Akcja::Przywroc).unwrap();
        let karta = p.grupa("wierzch").remove(0);
        assert_eq!(
            (&karta["pytania"][0]["odp"], &karta["pytania"][1]["odp"]),
            (&json!("tak"), &Value::Null)
        );
    }

    #[test]
    fn odpowiedz_w_czasie_pracy_modelu_zostaje() {
        let p = Proba::nowa();
        let id = p.oobe();
        p.wpis(
            "w2",
            TERAZ + 100.0,
            "OOBE: do wieczora trzeba zasilić portfel agenta kwotą 20 USDC, regulamin się zmienił.",
            false,
        );
        p.czas(TERAZ + 200.0);
        let przepisana = decyzja(json!(format!("S{id}")), "W1")
            .replace("Zasilić portfel agenta", "Czy Hacker ma wpłacić na portfel");
        p.a.redaguj(TERAZ + 200.0, false, &mut |s, _| {
            if s == sedzia::SYSTEM {
                return Ok(SEDZIA_OK.to_owned());
            }
            if p.sprawa(id).karta.praca.is_empty() {
                p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
            }
            Ok(przepisana.clone())
        })
        .unwrap();
        let karta = p.grupa("w_toku").remove(0);
        assert_eq!(
            (&karta["pytania"][0]["odp"], &karta["praca"][0]["klucz"]),
            (&json!("tak"), &json!("klucz-0001"))
        );
        assert!(p.grupa("wierzch").is_empty());
        assert!(p.a.czekajace().unwrap().is_some(), "nowy wpis czeka na następny bieg");
    }

    #[test]
    fn raport_zbiorczy_wraca_dla_ruszonej_karty_choc_wszedl_na_inna() {
        let p = Proba::nowa();
        let id = p.oobe();
        p.wpis(
            "w2",
            TERAZ + 100.0,
            "OOBE: do wieczora trzeba zasilić portfel kwotą 20 USDC.\nStarlight: zgłoszenie jest wysłane.",
            false,
        );
        p.czas(TERAZ + 200.0);
        let mut karty: Value = serde_json::from_str(&decyzja(json!(format!("S{id}")), "W1")).unwrap();
        karty["karty"].as_array_mut().unwrap().push(
            json!({"rodzaj": "gotowe", "tytul": {"pl": "Starlight wysłany", "en": "Starlight sent"},
            "zdania": [{"pl": "Zgłoszenie jest wysłane.", "en": "The entry is sent.", "z": ["W1"]}]}),
        );
        let sedzia_ok = r#"{"karty":[{"k":"K1","zostaje":true},{"k":"K2","zostaje":true}]}"#;
        p.a.redaguj(TERAZ + 200.0, false, &mut |s, _| {
            if s == sedzia::SYSTEM {
                return Ok(sedzia_ok.to_owned());
            }
            if p.sprawa(id).karta.praca.is_empty() {
                p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
            }
            Ok(karty.to_string())
        })
        .unwrap();
        assert_eq!(p.grupa("wierzch")[0]["tytul"]["pl"], "Starlight wysłany");
        assert!(p.a.czekajace().unwrap().is_some(), "raport czeka na następny bieg");
    }

    #[test]
    fn pytanie_dla_agenta_wraca_do_niego_raz_z_zasada_wlasciciela() {
        let p = Proba::nowa();
        let jarvo = p.kat.path().join("jarvo");
        std::fs::create_dir_all(jarvo.join("knowledge/orzeczenia")).unwrap();
        std::fs::create_dir_all(jarvo.join("state")).unwrap();
        std::fs::write(
            jarvo.join("knowledge/orzeczenia/hacker.md"),
            "---\ntyp: orzeczenia\n---\n# Orzeczenia: Hacker\n\n## Linie\n- 2026-12-01 · [hacker] Zapisujemy się bez pytania na każdy hackathon. (źródło: JARO)\n",
        )
        .unwrap();
        let a = Archiwum::z_parametrami(
            p.kat.path().to_path_buf(),
            jarvo.join("state/raporty.db"),
            str::to_owned,
            || TERAZ,
        );
        let p = Proba { a, ..p };
        for (id, ts) in [("w1", TERAZ - 60.0), ("w2", TERAZ - 50.0)] {
            p.wpis(
                id,
                ts,
                &format!("Sarvam ma otwartą rejestrację ({id}).\n\nDo decyzji:\n1. Zapisać nas na Sarvam?"),
                true,
            );
        }
        let odp = r#"{"karty":[],"zlecenia":[{"pytanie":"Czy zapisać nas na Sarvam?","z":["W1"],"zasada":"Z1"},{"pytanie":"Czy zapisać nas na Sarvam teraz?","z":["W2"],"zasada":"Z1"}]}"#;
        p.a.redaguj(TERAZ, false, &mut model(odp.to_owned())).unwrap();
        let polecenie = p.a.do_wyslania().unwrap().remove(0);
        assert_eq!(
            (polecenie.zlecenia.len(), polecenie.agent.as_str()),
            (1, "jarvo-hacker")
        );
        let tekst = &polecenie.tekst;
        assert!(
            tekst.contains("Zapisujemy się bez pytania")
                && tekst.starts_with("[Aktualizacje")
                && tekst.contains("1. Pytanie: „Czy zapisać nas na Sarvam?”")
                && tekst.contains("WYNIK 1: nie udało się |")
                && tekst.contains("RESULT 1: done"),
            "{tekst}"
        );
        p.a.wyslane(&polecenie).unwrap();
        assert!(p.a.do_wyslania().unwrap().is_empty());
        assert_eq!(p.grupa("zlecone")[0]["pytanie"], "Czy zapisać nas na Sarvam?");
    }

    #[test]
    fn skonczone_zadania_i_prace_sa_wpisami_raz_i_nie_wracaja_do_rozmow() {
        let p = Proba::nowa();
        let kanban = Connection::open(p.kat.path().join("kanban.db")).unwrap();
        kanban
            .execute_batch(&format!(
                "CREATE TABLE tasks (id TEXT, title TEXT, assignee TEXT, status TEXT, completed_at INTEGER, result TEXT);
                 CREATE TABLE task_runs (id INTEGER, task_id TEXT, summary TEXT);
                 CREATE TABLE task_attachments (task_id TEXT, stored_path TEXT);
                 INSERT INTO tasks VALUES ('t1', 'Plan przeprowadzki', 'jarvo-web', 'done', {0}, NULL), ('t2', 'W toku', 'jarvo', 'running', NULL, NULL),
                   ('t3', 'Dawne', 'jarvo', 'done', {0} - 400000, NULL);
                 INSERT INTO task_runs VALUES (1, 't1', 'Pakiet gotowy, klucz sk-tajne.');
                 INSERT INTO task_attachments VALUES ('t1', '/dane/INDEX.md');",
                TERAZ as i64 - 100
            ))
            .unwrap();
        let rozmowy = Connection::open(p.kat.path().join("rozmowy.db")).unwrap();
        let dane = json!({"typ": "koniec_pracy", "nazwa": "Silnik 3D", "opis": "", "stan": "blad", "skrot": "Zabrakło pamięci.", "linki": []});
        rozmowy
            .execute_batch("CREATE TABLE rozmowcy (cel TEXT, watek_id TEXT, zaplecze TEXT); CREATE TABLE wpisy (watek_id TEXT, klucz TEXT, rodzaj TEXT, dane TEXT, utworzony_at REAL);
                INSERT INTO rozmowcy VALUES ('jarvo-wideo', 'w', 'hermes'), ('op', 'o', 'omp');")
            .unwrap();
        // praca agenta floty jest wpisem, a koniec pracy pomocnika sesji omp (Operator) nie
        for (watek, klucz) in [("w", "k1"), ("o", "k2")] {
            rozmowy
                .execute(
                    "INSERT INTO wpisy VALUES (?, ?, 'system', ?, ?)",
                    params![watek, klucz, dane.to_string(), TERAZ - 50.0],
                )
                .unwrap();
        }
        p.a.zbierz_prace().unwrap();
        p.a.zbierz_prace().unwrap();
        let v = p.a.lista(None, None, None, 10).unwrap();
        let teksty: Vec<(&str, &str)> = v["raporty"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| (r["profil"].as_str().unwrap(), r["tekst"].as_str().unwrap()))
            .collect();
        assert_eq!(
            teksty,
            [
                ("jarvo-wideo", "Praca padła: Silnik 3D\n\n\nZabrakło pamięci."),
                (
                    "jarvo-web",
                    "Skończone zadanie: Plan przeprowadzki\n\nPakiet gotowy, klucz [ukryte].\n\nPliki:\n/dane/INDEX.md"
                )
            ]
        );
        assert!(p.a.dla_rozmow_od(0.0).unwrap().is_empty());
    }

    /// Próba na prawdziwych wpisach: `JARVO_PROBA_RAPORTY` (kopia raporty.db, obok rozmowy.db), `JARVO_PROBA_OD` i
    /// `JARVO_PROBA_DO` (sekundy), `JARVO_PROBA_WYJSCIE` (jsonl). Dwa biegi dziennie: 10:00 i 23:59.
    #[test]
    #[ignore = "woła prawdziwy model na kopii danych"]
    fn powtorka_na_prawdziwych_wpisach() {
        let z = |n: &str| std::env::var(n).unwrap();
        let plik = std::path::PathBuf::from(z("JARVO_PROBA_RAPORTY"));
        let (mut t, koniec): (f64, f64) = (
            z("JARVO_PROBA_OD").parse().unwrap(),
            z("JARVO_PROBA_DO").parse().unwrap(),
        );
        let mut wyjscie = std::fs::File::create(z("JARVO_PROBA_WYJSCIE")).unwrap();
        let zegar = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
        let czytany = zegar.clone();
        let a = Archiwum::z_parametrami(plik.parent().unwrap().to_path_buf(), plik, str::to_owned, move || {
            czytany.load(std::sync::atomic::Ordering::Relaxed) as f64
        });
        let mut rano = true;
        while t < koniec {
            let teraz = t + if rano { 36_000.0 } else { 86_340.0 };
            zegar.store(teraz as u64, std::sync::atomic::Ordering::Relaxed);
            let mut rozmowa = Value::Null;
            let start = Instant::now();
            let mut pytaj = |s: &str, tresc: &str| {
                let o = zapytaj_model(s, tresc);
                rozmowa = json!({"pytanie": tresc, "odpowiedz": o.as_ref().ok(), "wczesniej": rozmowa.take()});
                o
            };
            // jak w panelu: po błędzie druga próba
            let blad = match a.redaguj(teraz, false, &mut pytaj).unwrap() {
                Some(_) => a.redaguj(teraz, false, &mut pytaj).unwrap(),
                None => None,
            };
            let zlecenia: Vec<String> = a
                .do_wyslania()
                .unwrap()
                .iter()
                .map(|p| {
                    a.wyslane(p).unwrap();
                    format!("{}: {}", p.agent, p.tekst)
                })
                .collect();
            let lista = a.aktualizacje().unwrap();
            writeln!(
                wyjscie,
                "{}",
                json!({"at": teraz, "blad": blad, "ms": start.elapsed().as_millis() as u64, "lista": lista, "zlecenia": zlecenia, "rozmowa": rozmowa})
            )
            .unwrap();
            if rano {
                // jak właściciel, który nic nie klika: obejrzał rano
                rano = false;
            } else {
                rano = true;
                t += DZIEN_S;
            }
        }
    }
}
