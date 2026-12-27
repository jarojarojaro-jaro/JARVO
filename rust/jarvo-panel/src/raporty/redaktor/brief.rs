//! Poranny brief: karty z listy ułożone w ekrany po jednym na agenta, na końcu główny brief Jarva.
//!
//! Ułożony brief od razu stoi w tabeli `briefy` (dzień to klucz) i czeka, aż właściciel go przejdzie: nowy dzień dokłada
//! wiersz, a starego nie rusza. Do „Zaczynamy” dzisiejszy skład idzie za nowymi raportami, potem jest zamrożony razem
//! z treścią kart. Odpowiedzi właściciela stoją w `briefy_odpowiedzi`, a wyniki prac w `prace`, więc archiwum mówi prawdę
//! o tamtym dniu także po zamknięciu kart.

use std::cell::RefCell;
use std::collections::{HashMap, HashSet};

use jarvo_logika_panelu::hq_redaktor::{self as red, Karta, Los, LosZlecenia, Miejsce, Sprawa, Stan, Tekst, Wpis};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::super::{
    Archiwum, BEZ_PRAC, BladArchiwum, dzien_iso, granice_dnia, grupa_raportu, lokalny_poczatek, streszczenie,
};
use super::{DZIEN_S, PAMIEC_SPRAW_S, do_odczytu, dopiski, los, sprawy, zapisz_sprawe};

pub(super) const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS briefy (
  dzien TEXT PRIMARY KEY, od REAL NOT NULL, ekrany TEXT NOT NULL, glowny TEXT NOT NULL, cisi TEXT NOT NULL,
  brakuje TEXT NOT NULL, krok INTEGER, koniec REAL);
CREATE TABLE IF NOT EXISTS briefy_odpowiedzi (
  dzien TEXT NOT NULL, sprawa INTEGER NOT NULL, pytanie TEXT NOT NULL, tresc TEXT NOT NULL, odp TEXT NOT NULL,
  at REAL NOT NULL, klucz TEXT, PRIMARY KEY (dzien, sprawa, pytanie));
CREATE TABLE IF NOT EXISTS pytania_kart (
  wpis TEXT NOT NULL, pytanie TEXT NOT NULL, sprawa INTEGER NOT NULL, at REAL NOT NULL, PRIMARY KEY (wpis, pytanie));
CREATE TABLE IF NOT EXISTS prace (klucz TEXT PRIMARY KEY, stan TEXT NOT NULL);
"#;

/// Najpóźniej o tej godzinie brief rusza, także bez raportów, których brakuje.
const GOTOWY_O_S: f64 = 8.0 * 3600.0;
const GLOWNY: &str = "jarvo-daily-brief";
/// Źródło, które w tygodniu oddało od 4 do 8 raportów, jest codzienne; co 15 minut albo raz w tygodniu to nie poranny raport.
const CODZIENNIE: std::ops::RangeInclusive<i64> = 4..=8;

fn stan(db: &Connection, klucz: &str) -> Result<Option<Value>, BladArchiwum> {
    let t: Option<String> = db
        .query_row("SELECT wartosc FROM stan WHERE klucz = ?", [klucz], |r| r.get(0))
        .optional()?;
    Ok(t.and_then(|t| serde_json::from_str(&t).ok()))
}

fn zapisz_stan(db: &Connection, klucz: &str, v: &Value) -> Result<(), BladArchiwum> {
    db.execute(
        "INSERT INTO stan (klucz, wartosc) VALUES (?, ?) ON CONFLICT(klucz) DO UPDATE SET wartosc = excluded.wartosc",
        params![klucz, v.to_string()],
    )?;
    Ok(())
}

/// Karta z chwili po ostatnim briefie czeka na następny, chyba że do rana będzie za późno.
fn do_rana(s: &Sprawa, od: f64, teraz: f64) -> bool {
    let rano = granice_dnia(teraz).0 + DZIEN_S + GOTOWY_O_S;
    s.od > od && s.karta.rodzaj != "zepsute" && s.karta.termin(teraz).is_none_or(|t| t >= rano)
}

struct Raport {
    wpis: Wpis,
    rodzaj: String,
}

/// Wiersz `briefy`.
#[derive(Clone, PartialEq)]
struct Brief {
    dzien: String,
    /// Kiedy został ułożony, a po „Zaczynamy” kiedy właściciel go otworzył.
    od: f64,
    /// `[{profil, karty: [treść karty z tamtej chwili], niepewne, raporty: [id]}]`.
    ekrany: Vec<Value>,
    glowny: Value,
    /// `[{profil, raporty: [id]}]`: agenci bez niczego ważnego.
    cisi: Value,
    brakuje: Value,
    krok: Option<i64>,
    koniec: Option<f64>,
}

impl Brief {
    /// Najnowszy brief do dnia `najwyzej`, a przy `dokladnie` tylko z tego dnia.
    fn z_bazy(db: &Connection, najwyzej: &str, dokladnie: bool) -> Result<Option<Self>, BladArchiwum> {
        let json = |t: String| serde_json::from_str::<Value>(&t).unwrap_or_default();
        let brief = db
            .query_row(
                "SELECT dzien, od, ekrany, glowny, cisi, brakuje, krok, koniec FROM briefy \
                 WHERE dzien = ?1 OR (dzien < ?1 AND NOT ?2) ORDER BY dzien DESC LIMIT 1",
                params![najwyzej, dokladnie],
                |r| {
                    Ok(Self {
                        dzien: r.get(0)?,
                        od: r.get(1)?,
                        ekrany: serde_json::from_str(&r.get::<_, String>(2)?).unwrap_or_default(),
                        glowny: json(r.get(3)?),
                        cisi: json(r.get(4)?),
                        brakuje: json(r.get(5)?),
                        krok: r.get(6)?,
                        koniec: r.get(7)?,
                    })
                },
            )
            .optional()?;
        brief.map(|b| b.bez_pozniejszych(db)).transpose()
    }

    /// Tylko to, co istniało, gdy brief powstał. Brief przeniesiony ze starego zapisu dostał karty z chwili przenosin, więc
    /// także zdania, pytania i raporty z następnego dnia; karta, z której nic nie zostaje, schodzi, a jej raporty stoją.
    fn bez_pozniejszych(mut self, db: &Connection) -> Result<Self, BladArchiwum> {
        let mut stmt = db.prepare("SELECT 1 FROM raporty WHERE id = ? AND ts > ?")?;
        let mut pozniejszy = |id: &Value| -> Result<bool, BladArchiwum> {
            let Some(id) = id.as_str() else { return Ok(false) };
            Ok(stmt.query_row(params![id, self.od], |_| Ok(())).optional()?.is_some())
        };
        let mut odsiej = |v: &mut Value| -> Result<(), BladArchiwum> {
            let Some(l) = v.as_array_mut() else { return Ok(()) };
            let mut zostaje = Vec::with_capacity(l.len());
            for id in l.drain(..) {
                if !pozniejszy(&id)? {
                    zostaje.push(id);
                }
            }
            *l = zostaje;
            Ok(())
        };
        for e in self
            .ekrany
            .iter_mut()
            .chain(self.cisi.as_array_mut().into_iter().flatten())
        {
            odsiej(&mut e["raporty"])?;
            let Some(karty) = e.get_mut("karty").and_then(Value::as_array_mut) else {
                continue;
            };
            let mut zostaja = Vec::with_capacity(karty.len());
            for mut k in karty.drain(..) {
                let mut bylo = 0;
                let mut jest = 0;
                for pole in ["zdania", "pytania"] {
                    let Some(l) = k.get_mut(pole).and_then(Value::as_array_mut) else {
                        continue;
                    };
                    bylo += l.len();
                    let mut nowe = Vec::with_capacity(l.len());
                    for mut x in l.drain(..) {
                        let mial = x["z"].as_array().is_some_and(|z| !z.is_empty());
                        if mial {
                            odsiej(&mut x["z"])?;
                        }
                        if !mial || x["z"].as_array().is_some_and(|z| !z.is_empty()) {
                            nowe.push(x);
                        }
                    }
                    jest += nowe.len();
                    *l = nowe;
                }
                if k.get("zrodla").is_some() {
                    odsiej(&mut k["zrodla"])?;
                }
                if bylo == 0 || jest > 0 {
                    zostaja.push(k);
                }
            }
            *karty = zostaja;
        }
        Ok(self)
    }

    /// Nowy wiersz albo nowszy skład tego, którego właściciel jeszcze nie zaczął.
    fn zapisz(&self, db: &Connection) -> Result<bool, BladArchiwum> {
        let ile = db.execute(
            "INSERT INTO briefy (dzien, od, ekrany, glowny, cisi, brakuje, krok, koniec) VALUES (?, ?, ?, ?, ?, ?, ?, ?) \
             ON CONFLICT(dzien) DO UPDATE SET od = excluded.od, ekrany = excluded.ekrany, glowny = excluded.glowny, \
             cisi = excluded.cisi, brakuje = excluded.brakuje WHERE krok IS NULL",
            params![
                self.dzien,
                self.od,
                Value::from(self.ekrany.clone()).to_string(),
                self.glowny.to_string(),
                self.cisi.to_string(),
                self.brakuje.to_string(),
                self.krok,
                self.koniec
            ],
        )?;
        Ok(ile > 0)
    }

    fn karty(&self) -> impl Iterator<Item = &Value> {
        self.ekrany.iter().filter_map(|e| e["karty"].as_array()).flatten()
    }
}

/// Karta tak, jak wyglądała w chwili `teraz`.
fn migawka(s: &Sprawa, teraz: f64) -> Value {
    let zmieniona = if s.zmieniona <= teraz { s.zmieniona } else { s.od };
    let k = red::aktualna(&s.karta, teraz).unwrap_or_else(|| s.karta.clone());
    json!({"id": s.id, "od": s.od, "zmieniona": zmieniona, "rodzaj": k.rodzaj, "tytul": k.tytul, "zdania": k.zdania,
        "pytania": k.pytania, "link": k.link, "profil": k.profil, "zrodla": k.zrodla})
}

/// Polecenie, które agent dostał zamiast pytać właściciela.
struct Zlecone {
    id: i64,
    profil: String,
    pytanie: String,
    zasada: String,
    at: f64,
    wyslane: f64,
    klucz: String,
    /// Numer pytania w wiadomości do agenta i to, czy było w niej jedyne: jedna odpowiedź rozlicza kilka pytań.
    nr: (usize, bool),
}

fn zlecone(db: &Connection, od: f64, do_: f64) -> Result<Vec<Zlecone>, BladArchiwum> {
    Ok(db
        .prepare(
            "SELECT profil, pytanie, zasada, at, klucz, \
             (SELECT COUNT(*) FROM zlecenia x WHERE x.klucz = z.klucz AND x.id <= z.id), \
             (SELECT COUNT(*) FROM zlecenia x WHERE x.klucz = z.klucz), id, wyslane \
             FROM zlecenia z WHERE at > ? AND at <= ? AND wyslane IS NOT NULL \
             AND pytanie NOT LIKE 'Fakty o właścicielu%' ORDER BY id",
        )?
        .query_map([od, do_], |r| {
            Ok(Zlecone {
                profil: r.get(0)?,
                pytanie: r.get(1)?,
                zasada: r.get(2)?,
                at: r.get(3)?,
                klucz: r.get(4)?,
                nr: (r.get::<_, i64>(5)? as usize, r.get::<_, i64>(6)? == 1),
                id: r.get(7)?,
                wyslane: r.get(8)?,
            })
        })?
        .collect::<Result<_, _>>()?)
}

/// Ostatnie polecenie w tej samej sprawie co `z`: jego odpowiedź mówi, jak jest teraz.
fn ostatnie<'a>(polecenia: &'a [Zlecone], z: &'a Zlecone, imiona: &[String]) -> &'a Zlecone {
    let to_samo = |n: &&Zlecone| {
        n.profil == z.profil
            && n.id > z.id
            && n.klucz != z.klucz
            && red::ta_sama_sprawa(&n.pytanie, &z.pytanie, &z.profil, imiona)
    };
    polecenia.iter().rev().find(to_samo).unwrap_or(z)
}

/// Skończone zadania i prace: każde jest o czym innym, więc nowsze nie zastępuje starszego jak raport z rutyny.
fn osobny(rodzaj: &str) -> bool {
    matches!(rodzaj, "karta" | "praca")
}

/// Pytania z sekcji decyzji raportu, słowami agenta.
fn pytania_raportu(tekst: &str) -> Vec<String> {
    let s: Value = serde_json::from_str(&streszczenie::zapis(tekst, false)).unwrap_or_default();
    serde_json::from_value(s["pytania"].clone()).unwrap_or_default()
}

/// Karta, której nie ma już na wierzchu, zostaje w nieprzejrzanym briefie, gdy właściciel coś z nią zrobił albo dalej jest
/// aktualna. Schodzi tylko to, co zamknął redaktor, i pytania po terminie.
fn zostaje(s: &Sprawa, teraz: f64) -> bool {
    let k = &s.karta;
    let ruszona = k.odebrana || !k.praca.is_empty() || k.pytania.iter().any(|p| p.odp.is_some());
    ruszona || (s.stan != Stan::Zalatwiona && red::aktualna(k, teraz).is_some())
}

/// Pytanie z raportu, które ma się stać kartą.
struct PytanieRaportu {
    wpis: String,
    pytanie: String,
    /// Dalsze pytania z tego samego polecenia o tej samej sprawie: wskazują tę samą kartę.
    tez: Vec<String>,
    karta: Karta,
    karta_z_raportu: bool,
}

/// Zapisuje karty z pytań. Pytanie zapisane już przez równoległy odczyt albo przy dawniejszym briefie nie dostaje drugiej.
fn zapisz_pytania(
    db: &Connection,
    nowe: Vec<PytanieRaportu>,
    od: f64,
    teraz: f64,
) -> Result<Vec<Sprawa>, BladArchiwum> {
    let mut karty = Vec::with_capacity(nowe.len());
    for n in nowe {
        let klucz = params![n.wpis, n.pytanie, teraz];
        if db.execute(
            "INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, 0, ?)",
            klucz,
        )? == 0
        {
            continue;
        }
        let mut s = Sprawa {
            id: 0,
            stan: Stan::Otwarta,
            karta: n.karta,
            od,
            zmieniona: od,
            odlozona_do: None,
        };
        s.id = zapisz_sprawe(db, &s)?;
        db.execute(
            "UPDATE pytania_kart SET sprawa = ? WHERE wpis = ? AND pytanie = ?",
            params![s.id, n.wpis, n.pytanie],
        )?;
        for pytanie in &n.tez {
            db.execute(
                "INSERT OR IGNORE INTO pytania_kart (wpis, pytanie, sprawa, at) VALUES (?, ?, ?, ?)",
                params![n.wpis, pytanie, s.id, teraz],
            )?;
        }
        // karta z odpowiedzi na polecenie ma zamiast wpisu klucz wiadomości
        if n.karta_z_raportu {
            los(db, &n.wpis, "sprawa", Some(s.id), teraz)?;
        }
        karty.push(s);
    }
    Ok(karty)
}

/// Zapisuje przy briefach odpowiedzi, które karta dostała w chwili `teraz`: przy każdym, który o to pytał, a gdy redaktor zdążył
/// przepisać pytanie, przy najnowszym z tą kartą. Odpowiedź, która poszła do agenta (`klucz`), zostaje przy swoim briefie, choćby karta zapytała
/// potem znowu; cofnięta przed wysłaniem znika.
pub(super) fn zapisz_odpowiedzi(
    db: &Connection,
    s: &Sprawa,
    klucz: Option<&str>,
    teraz: f64,
) -> Result<(), BladArchiwum> {
    let mut stmt = db.prepare("SELECT dzien, ekrany FROM briefy WHERE dzien >= ? ORDER BY dzien DESC")?;
    let briefy: Vec<(String, Vec<String>)> = stmt
        .query_map([dzien_iso(teraz - 2.0 * PAMIEC_SPRAW_S)], |r| {
            Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
        })?
        .filter_map(Result::ok)
        .filter_map(|(dzien, ekrany)| {
            let ekrany: Vec<Value> = serde_json::from_str(&ekrany).ok()?;
            let karta = ekrany
                .iter()
                .filter_map(|e| e["karty"].as_array())
                .flatten()
                .find(|k| k["id"] == json!(s.id))?;
            let pytania = karta["pytania"].as_array().into_iter().flatten();
            Some((
                dzien,
                pytania.filter_map(|p| Some(p["pl"].as_str()?.to_owned())).collect(),
            ))
        })
        .collect();
    for p in &s.karta.pytania {
        let Some(odp) = &p.odp else {
            db.execute(
                "DELETE FROM briefy_odpowiedzi WHERE sprawa = ? AND pytanie = ? AND klucz IS NULL",
                params![s.id, p.t.pl],
            )?;
            continue;
        };
        if p.odp_at != Some(teraz) {
            continue;
        }
        for (i, (dzien, pytania)) in briefy.iter().enumerate() {
            if i == 0 || pytania.contains(&p.t.pl) {
                db.execute(
                    "INSERT INTO briefy_odpowiedzi (dzien, sprawa, pytanie, tresc, odp, at, klucz) VALUES (?, ?, ?, ?, ?, ?, ?) \
                     ON CONFLICT DO UPDATE SET odp = excluded.odp, at = excluded.at, klucz = excluded.klucz \
                     WHERE briefy_odpowiedzi.klucz IS NULL OR ?",
                    params![dzien, s.id, p.t.pl, json!(p.t).to_string(), odp, teraz, klucz, i == 0],
                )?;
            }
        }
    }
    Ok(())
}

impl Archiwum {
    /// Raporty od `od` do teraz, od najnowszego, bez źródeł, które piszą co kilkanaście minut.
    fn raporty_od(&self, db: &Connection, od: f64, teraz: f64) -> Result<Vec<Raport>, BladArchiwum> {
        let mut stmt = db.prepare(
            "SELECT id, profil, nazwa, ts, tekst, jednorazowa, rodzaj FROM raporty r WHERE ts > ?2 AND ts <= ?1 \
             AND (SELECT COUNT(*) FROM raporty x WHERE x.profil = r.profil AND x.rodzaj = r.rodzaj \
                  AND x.ts > ?1 - 86400 AND x.ts <= ?1) <= 8 ORDER BY ts DESC",
        )?;
        let wiersze = stmt.query_map([teraz, od], |r| {
            Ok(Raport {
                wpis: Wpis {
                    id: r.get(0)?,
                    profil: r.get(1)?,
                    nazwa: r.get(2)?,
                    ts: r.get(3)?,
                    tekst: r.get(4)?,
                    przypomnienie: r.get(5)?,
                },
                rodzaj: r.get(6)?,
            })
        })?;
        let mut raporty: Vec<Raport> = wiersze.collect::<Result<_, _>>()?;
        let omp = self.profile_omp();
        raporty.retain(|r| r.rodzaj != "praca" || !omp.contains(&r.wpis.profil));
        Ok(raporty)
    }

    /// Raporty dzisiejszego briefu: od poprzedniego, który właściciel otworzył, ale nie dalej niż doba, więc ten sam
    /// raport nie wchodzi do dwóch briefów.
    fn raporty_briefu(&self, db: &Connection, teraz: f64) -> Result<Vec<Raport>, BladArchiwum> {
        let poprzedni: Option<f64> = db
            .query_row(
                "SELECT od FROM briefy WHERE krok IS NOT NULL AND dzien < ? ORDER BY dzien DESC LIMIT 1",
                [dzien_iso(teraz)],
                |r| r.get(0),
            )
            .optional()?;
        let doba = teraz - DZIEN_S;
        self.raporty_od(db, poprzedni.map_or(doba, |od| od.max(doba)), teraz)
    }

    /// Pytania z raportów, których redaktor nie zabrał na listę, a nikt ich nie rozstrzygnął: każde staje się kartą ze
    /// zwykłymi przyciskami, więc liczy się na liście i w briefie. Tylko czyta. `od`: chwila briefu, który je pokazuje.
    fn pytania_na_karty(
        &self,
        db: &Connection,
        raporty: &[Raport],
        od: f64,
    ) -> Result<Vec<PytanieRaportu>, BladArchiwum> {
        let teraz = self.zegar();
        let imiona = self.imiona();
        let mut znane: Vec<Karta> = sprawy(db, teraz - PAMIEC_SPRAW_S)?
            .into_iter()
            .map(|(s, _)| s.karta)
            .collect();
        // redaktor mógł przepisać kartę własnymi słowami, więc liczy się też pytanie, z którego powstała
        znane.extend(
            db.prepare("SELECT wpis, pytanie FROM pytania_kart WHERE at >= ?")?
                .query_map([teraz - PAMIEC_SPRAW_S], |r| {
                    let wpis = Wpis {
                        id: r.get(0)?,
                        ..Wpis::default()
                    };
                    Ok(red::karta_z_pytania(&wpis, &r.get::<_, String>(1)?, od))
                })?
                .collect::<Result<Vec<_>, _>>()?,
        );
        let polecenia = zlecone(db, teraz - PAMIEC_SPRAW_S, teraz)?;
        let mut slowa: Option<Vec<red::Dopisek>> = None;
        let mut rutyny: HashSet<(&str, &str)> = HashSet::new();
        let mut nowe = Vec::new();
        // Jarvo powtarza w głównym briefie pytania agentów, więc jego raport jest ostatni
        let kolej = raporty.iter().filter(|r| r.rodzaj != GLOWNY);
        for r in kolej.chain(raporty.iter().filter(|r| r.rodzaj == GLOWNY)) {
            let przejrzany = || {
                db.query_row("SELECT 1 FROM losy WHERE raport_id = ?", [&r.wpis.id], |_| Ok(()))
                    .optional()
            };
            // z rutyny liczy się najnowszy raport, a skończone zadania i prace to każde co innego
            let starszy = !osobny(&r.rodzaj) && !rutyny.insert((&r.wpis.profil, &r.rodzaj));
            if starszy || przejrzany()?.is_none() {
                continue;
            }
            for p in pytania_raportu(&r.wpis.tekst) {
                let rozstrzygniete = || {
                    polecenia
                        .iter()
                        .any(|z| z.profil == r.wpis.profil && red::rozstrzyga(&z.pytanie, &z.profil, &p, &imiona))
                };
                let na_karcie = || znane.iter().any(|k| red::na_karcie(k, &p, &imiona).is_some());
                if !red::prosi(&p) || na_karcie() || rozstrzygniete() {
                    continue;
                }
                let slowa = slowa.get_or_insert_with(|| self.odpuszcza(teraz));
                let sam = Wpis {
                    tekst: String::new(),
                    ..r.wpis.clone()
                };
                if red::moze_wazne(&sam, std::slice::from_ref(&p), &[], &[], slowa, teraz).is_empty() {
                    continue;
                }
                let karta = red::karta_z_pytania(&r.wpis, &p, od);
                znane.push(karta.clone());
                nowe.push(PytanieRaportu {
                    wpis: r.wpis.id.clone(),
                    pytanie: p,
                    karta,
                    tez: Vec::new(),
                    karta_z_raportu: true,
                });
            }
        }
        Ok(nowe)
    }

    /// Imiona agentów tej instalacji: rozmówcy panelu i profile na dysku.
    fn imiona(&self) -> Vec<String> {
        let rozmowcy = || -> rusqlite::Result<Vec<String>> {
            let db = do_odczytu(&self.plik.with_file_name("rozmowy.db"))?;
            let mut stmt = db.prepare("SELECT cel, nazwa FROM rozmowcy WHERE zaplecze = 'hermes'")?;
            let pary: Vec<[String; 2]> = stmt
                .query_map([], |r| Ok([r.get(0)?, r.get(1)?]))?
                .collect::<Result<_, _>>()?;
            Ok(pary.into_iter().flatten().collect())
        };
        let profile = std::fs::read_dir(self.dane.join("profiles")).into_iter().flatten();
        red::imiona_agentow(
            rozmowcy()
                .unwrap_or_default()
                .into_iter()
                .chain(profile.filter_map(|p| p.ok()?.file_name().into_string().ok())),
        )
    }

    /// Wiadomości, w których właściciel mógł odpuścić sprawę.
    fn odpuszcza(&self, teraz: f64) -> Vec<red::Dopisek> {
        let mut slowa = dopiski(&self.plik.with_file_name("rozmowy.db"), teraz - PAMIEC_SPRAW_S);
        slowa.retain(red::cos_odpuszcza);
        slowa
    }

    /// Agenci z codziennym raportem, od których nic nie przyszło w ostatniej dobie.
    fn brakuje(&self, db: &Connection, teraz: f64) -> Result<Vec<String>, BladArchiwum> {
        // skończone zadania i prace przychodzą, kiedy chcą: to nie rutyna, na którą się czeka
        let mut stmt = db.prepare(&format!(
            "SELECT profil, COUNT(*), MAX(ts) FROM raporty WHERE ts > ?1 - 604800 AND ts <= ?1 AND {BEZ_PRAC} \
             AND (profil != 'jarvo' OR rodzaj = ?2) GROUP BY profil, rodzaj",
        ))?;
        let wiersze: Vec<(String, i64, f64)> = stmt
            .query_map(params![teraz, GLOWNY], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        let mut brak: Vec<String> = Vec::new();
        for (profil, ile, ostatni) in wiersze {
            // rutyna rusza co dzień o tej samej porze, a pisze kilkanaście minut raz krócej, raz dłużej
            if CODZIENNIE.contains(&ile) && ostatni < teraz - DZIEN_S - 3600.0 && !brak.contains(&profil) {
                brak.push(profil);
            }
        }
        Ok(brak)
    }

    /// Układa dzisiejszy brief i od razu go zapisuje. Do „Zaczynamy” skład idzie za nowymi raportami; rozpoczęty jest
    /// zamrożony i dostaje już tylko główny brief, który może przyjść później. `true`, gdy coś się zmieniło.
    pub(super) fn zapisz_brief(&self) -> Result<bool, BladArchiwum> {
        let teraz = self.zegar();
        let (mut byl, mut nowy) = self.przelicz_brief(teraz)?;
        if nowy.as_ref().is_some_and(|b| b.krok.is_none()) {
            let nowe = {
                let polaczenie = self.do_czytania()?;
                let db = &*polaczenie.unchecked_transaction()?;
                self.pytania_na_karty(db, &self.raporty_briefu(db, teraz)?, teraz)?
            };
            if !nowe.is_empty() {
                {
                    let mut wewn = self.blokada();
                    let tx = self.baza(&mut wewn.db)?.unchecked_transaction()?;
                    zapisz_pytania(&tx, nowe, teraz, teraz)?;
                    tx.commit()?;
                }
                (byl, nowy) = self.przelicz_brief(teraz)?;
            }
        }
        let Some(nowy) = nowy else { return Ok(false) };
        let bez_zmian = byl.as_ref().is_some_and(|b| {
            *b == Brief {
                od: b.od,
                ..nowy.clone()
            }
        });
        if bez_zmian {
            return Ok(false);
        }
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        if nowy.krok.is_some() {
            db.execute(
                "UPDATE briefy SET glowny = ? WHERE dzien = ?",
                params![nowy.glowny.to_string(), nowy.dzien],
            )?;
            return Ok(true);
        }
        nowy.zapisz(db)
    }

    /// Zapisany dzisiejszy brief i to, jak powinien wyglądać teraz (`None`, gdy jeszcze nie jest gotowy).
    fn przelicz_brief(&self, teraz: f64) -> Result<(Option<Brief>, Option<Brief>), BladArchiwum> {
        let polaczenie = self.do_czytania()?;
        let db = &*polaczenie.unchecked_transaction()?;
        let byl = Brief::z_bazy(db, &dzien_iso(teraz), true)?;
        let nowy = match &byl {
            Some(b) if b.krok.is_some() => {
                let glowny = dzisiejszy_glowny(db, teraz)?.map(|w| self.glowny(db, &w)).transpose()?;
                glowny.map(|glowny| Brief { glowny, ..b.clone() })
            }
            _ => self.uloz_brief(db, byl.as_ref(), teraz)?,
        };
        Ok((byl, nowy))
    }

    pub(super) fn jest_dzisiejszy_brief(&self) -> bool {
        let mut wewn = self.blokada();
        let dzis = dzien_iso(self.zegar());
        self.baza(&mut wewn.db).is_ok_and(|db| {
            db.query_row("SELECT 1 FROM briefy WHERE dzien = ?", [dzis], |_| Ok(()))
                .is_ok()
        })
    }

    /// Briefy dla widoku: najnowszy ułożony (`null`, gdy nie było jeszcze żadnego) i dni starszych, których nie przeszedł.
    pub(super) fn briefy(&self, db: &Connection, teraz: f64) -> Result<(Value, Vec<String>), BladArchiwum> {
        let Some(b) = Brief::z_bazy(db, &dzien_iso(teraz), false)? else {
            return Ok((Value::Null, Vec::new()));
        };
        let nieprzejrzane = db
            .prepare("SELECT dzien FROM briefy WHERE koniec IS NULL AND dzien < ? ORDER BY dzien DESC")?
            .query_map([&b.dzien], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        Ok((self.skrot_briefu(db, &b)?, nieprzejrzane))
    }

    /// Brief z tego dnia; dzień sprzed zapisywania briefów dostaje go z archiwum raportów. `None`, gdy nie było żadnego.
    pub(in crate::raporty) fn brief_z_dnia(&self, dzien: &str) -> Result<Option<Value>, BladArchiwum> {
        let polaczenie = self.do_czytania()?;
        let db = &*polaczenie.unchecked_transaction()?;
        if let Some(b) = Brief::z_bazy(db, dzien, true)? {
            return self.widok_briefu(db, b).map(Some);
        }
        let Some(b) = self.z_archiwum(db, dzien)? else {
            return Ok(None);
        };
        let mut v = self.widok_briefu(db, b)?;
        v["archiwum"] = json!(true);
        Ok(Some(v))
    }

    /// To, co zostało po porannym briefie sprzed tabeli `briefy`: główny raport Jarva i raporty rutyn z tego dnia. Kart,
    /// kroków i odpowiedzi nikt wtedy nie zapisał, więc ich tu nie ma.
    fn z_archiwum(&self, db: &Connection, dzien: &str) -> Result<Option<Brief>, BladArchiwum> {
        let Ok(data) = chrono::NaiveDate::parse_from_str(dzien, "%Y-%m-%d") else {
            return Ok(None);
        };
        let (polnoc, koniec) = granice_dnia(lokalny_poczatek(data));
        let koniec = koniec - 1.0;
        let Some(w) = dzisiejszy_glowny(db, koniec)? else {
            return Ok(None);
        };
        let raporty = self.raporty_od(db, polnoc, koniec)?;
        let mut kolej: Vec<&str> = Vec::new();
        for r in raporty.iter().filter(|r| r.rodzaj != GLOWNY) {
            if !kolej.contains(&r.wpis.profil.as_str()) {
                kolej.push(&r.wpis.profil);
            }
        }
        kolej.sort_by_key(|p| *p == "jarvo");
        let ekrany = kolej
            .into_iter()
            .map(
                |p| json!({"profil": p, "karty": [], "niepewne": [], "raporty": raporty_agenta(&raporty, p, &[], &[])}),
            )
            .collect();
        Ok(Some(Brief {
            dzien: dzien.to_owned(),
            od: koniec,
            ekrany,
            glowny: json!({"wpis": w.id, "ts": w.ts, "zdania": [], "plan": []}),
            cisi: json!([]),
            brakuje: json!([]),
            krok: None,
            koniec: None,
        }))
    }

    /// Dni z briefem od `od` do `do_` (bez tej chwili, jak wpisy) dla kalendarza; `przejrzany: null` to dzień z archiwum raportów.
    pub(in crate::raporty) fn dni_briefow(db: &Connection, od: f64, do_: f64) -> Result<Vec<Value>, BladArchiwum> {
        let mut dni: std::collections::BTreeMap<String, Option<bool>> = db
            .prepare("SELECT ts FROM raporty WHERE rodzaj = ? AND ts >= ? AND ts < ?")?
            .query_map(params![GLOWNY, od, do_], |r| r.get(0))?
            .map(|ts| Ok::<_, rusqlite::Error>((dzien_iso(ts?), None)))
            .collect::<Result<_, _>>()?;
        let mut stmt = db.prepare("SELECT dzien, koniec IS NOT NULL FROM briefy WHERE dzien BETWEEN ? AND ?")?;
        for d in stmt.query_map([dzien_iso(od), dzien_iso(do_ - 1.0)], |r| Ok((r.get(0)?, r.get(1)?)))? {
            let (dzien, przejrzany) = d?;
            dni.insert(dzien, Some(przejrzany));
        }
        Ok(dni
            .into_iter()
            .map(|(dzien, przejrzany)| json!({"dzien": dzien, "przejrzany": przejrzany}))
            .collect())
    }

    /// Ostatni dzień z briefem: na nim otwiera się Historia.
    pub(in crate::raporty) fn ostatni_brief(db: &Connection) -> Result<Option<String>, BladArchiwum> {
        let zapisany: Option<String> = db.query_row("SELECT MAX(dzien) FROM briefy", [], |r| r.get(0))?;
        let raport: Option<f64> =
            db.query_row("SELECT MAX(ts) FROM raporty WHERE rodzaj = ?", [GLOWNY], |r| r.get(0))?;
        Ok(zapisany.max(raport.map(dzien_iso)))
    }

    /// Co i kiedy właściciel odpowiedział na pytania briefu z tego dnia, z pracą, która po tym ruszyła.
    fn odpowiedzi_briefu(&self, db: &Connection, dzien: &str) -> Result<Vec<Value>, BladArchiwum> {
        let odpowiedzi: Vec<(i64, String, String, f64, Option<String>)> = db
            .prepare("SELECT sprawa, tresc, odp, at, klucz FROM briefy_odpowiedzi WHERE dzien = ? ORDER BY at, rowid")?
            .query_map([dzien], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?)))?
            .collect::<Result<_, _>>()?;
        let mut widok_odp = Vec::with_capacity(odpowiedzi.len());
        for (sprawa, tresc, odp, at, klucz) in odpowiedzi {
            let pytanie: Value = serde_json::from_str(&tresc).unwrap_or_default();
            let praca = klucz.map(|k| self.praca(db, &k)).transpose()?;
            widok_odp.push(json!({"sprawa": sprawa, "pytanie": pytanie, "odp": odp, "at": at, "praca": praca}));
        }
        Ok(widok_odp)
    }

    /// Tyle briefu, ile trzeba liście i powitaniu: miejsce, karty z pytaniami i odpowiedzi. Lista odświeża się co chwilę,
    /// a raporty do czytania i losy pytań daje `brief_z_dnia`, gdy właściciel brief otworzy.
    fn skrot_briefu(&self, db: &Connection, b: &Brief) -> Result<Value, BladArchiwum> {
        let ekrany: Vec<Value> = b
            .ekrany
            .iter()
            .map(|e| {
                let karty = e["karty"].as_array().into_iter().flatten();
                let karty: Vec<Value> = karty.map(|k| json!({"id": k["id"], "pytania": k["pytania"]})).collect();
                json!({"profil": e["profil"], "karty": karty})
            })
            .collect();
        Ok(
            json!({"dzien": b.dzien, "od": b.od, "krok": b.krok, "koniec": b.koniec, "ekrany": ekrany,
            "brakuje": b.brakuje, "odpowiedzi": self.odpowiedzi_briefu(db, &b.dzien)?}),
        )
    }

    /// Brief z raportami do przeczytania, odpowiedziami właściciela i tym, co agenci zrobili po nich albo rozstrzygnęli
    /// sami.
    fn widok_briefu(&self, db: &Connection, mut b: Brief) -> Result<Value, BladArchiwum> {
        let teraz = self.zegar();
        let znane: Vec<Sprawa> = sprawy(db, 0.0)?.into_iter().map(|(s, _)| s).collect();
        let w_briefie: Vec<(i64, Karta)> = b
            .karty()
            .filter_map(|k| Some((k["id"].as_i64()?, serde_json::from_value(k.clone()).ok()?)))
            .collect();
        let polecenia = zlecone(db, b.od - PAMIEC_SPRAW_S, f64::MAX)?;
        // co się stało z pytaniem z raportu: stoi na karcie, rozstrzygnął je agent, minął termin albo to tylko notatka
        let imiona = self.imiona();
        let z_raportow: HashMap<(String, String), i64> = db
            .prepare("SELECT wpis, pytanie, sprawa FROM pytania_kart")?
            .query_map([], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
            .collect::<Result<_, _>>()?;
        // polecenia, które stoją już przy pytaniach raportów
        let uzyte: RefCell<HashSet<i64>> = RefCell::default();
        let przy_raporcie: RefCell<HashMap<(String, String), String>> = RefCell::default();
        let pytanie = |raport: &str, profil: &str, ts: f64, tresc: &str| -> Result<Value, BladArchiwum> {
            let wpis = Wpis {
                profil: profil.to_owned(),
                ts,
                ..Wpis::default()
            };
            let p = &red::karta_z_pytania(&wpis, tresc, ts).pytania[0];
            let mut v = json!({"tresc": p.t, "calosc": tresc, "stan": "bez"});
            if !red::prosi(tresc) {
                v["stan"] = json!("notatka");
                return Ok(v);
            }
            // karta z tego pytania, choćby redaktor ją potem przepisał, a dopiero potem podobna
            let swoja = z_raportow.get(&(raport.to_owned(), tresc.to_owned())).and_then(|id| {
                let k = w_briefie.iter().find(|(i, _)| i == id).map(|(_, k)| k);
                let k = k.or_else(|| znane.iter().find(|s| s.id == *id).map(|s| &s.karta))?;
                Some((*id, k, red::najblizsze(k, tresc)))
            });
            let na_karcie = swoja.or_else(|| {
                w_briefie
                    .iter()
                    .find_map(|(id, k)| Some((*id, k, red::na_karcie(k, tresc, &imiona)?)))
            });
            let polecenie = polecenia
                .iter()
                .rev()
                .find(|z| z.profil == profil && red::rozstrzyga(&z.pytanie, profil, tresc, &imiona));
            let poza = || {
                znane
                    .iter()
                    .rev()
                    .filter(|s| s.od < b.od + PAMIEC_SPRAW_S && s.zmieniona > b.od - PAMIEC_SPRAW_S)
                    .find_map(|s| Some((s.id, &s.karta, red::na_karcie(&s.karta, tresc, &imiona)?)))
            };
            // z karty bez tego pytania wynika najwyżej, że sprawa jest zamknięta, więc pierwsze jest to, co zrobił agent
            let zamknieta = |id: i64| znane.iter().any(|s| s.id == id && s.stan == Stan::Zalatwiona);
            let z_pytaniem = na_karcie.filter(|(id, k, nr)| {
                let q = nr.and_then(|i| k.pytania.iter().chain(&k.dawne).nth(i));
                q.is_some_and(|q| q.odp.is_some() || !zamknieta(*id))
            });
            // karta z odpowiedzi na to polecenie już mówi, co wyszło; przy innej karcie polecenie zostaje na swojej liście
            if let Some(z) = polecenie {
                let klucz = (z.klucz.clone(), z.pytanie.clone());
                if z_pytaniem.is_none_or(|(id, ..)| z_raportow.get(&klucz) == Some(&id)) {
                    uzyte.borrow_mut().insert(z.id);
                }
            }
            if z_pytaniem.is_none()
                && let Some(pierwsze) = polecenie
            {
                let z = ostatnie(&polecenia, pierwsze, &imiona);
                let (praca, los) = self.los_polecenia(db, z, &imiona)?;
                uzyte.borrow_mut().insert(z.id);
                // starszy raport tego agenta pyta o to samo: los stoi przy nowszym
                let mut przy_raporcie = przy_raporcie.borrow_mut();
                let pierwszy = przy_raporcie.entry((z.klucz.clone(), z.pytanie.clone()));
                if pierwszy.or_insert_with(|| raport.to_owned()) != raport {
                    v["powtorka"] = json!(true);
                }
                let stan = match los.stan {
                    LosZlecenia::Zamkniete => "agent",
                    LosZlecenia::BezWyniku => "oddane",
                    _ => "otwarte",
                };
                (v["stan"], v["los"]) = (json!(stan), json!(los));
                (v["at"], v["zasada"], v["praca"]) = (json!(z.at), json!(z.zasada), praca);
                v["klucz"] = json!(z.klucz);
                v["sprawa"] = json!(z_raportow.get(&(z.klucz.clone(), z.pytanie.clone())));
                if stan != "oddane" {
                    return Ok(v);
                }
            }
            if let Some((id, k, nr)) = na_karcie.or_else(poza) {
                let zywa = znane.iter().find(|s| s.id == id);
                let q = nr.and_then(|i| k.pytania.iter().chain(&k.dawne).nth(i));
                let bez_odpowiedzi = q.is_none_or(|q| q.odp.is_none());
                // los bierze się z karty, więc odpowiedź na polecenie, z której nic nie wynika, przy nim nie stoi
                let bez_polecenia = |v: &mut Value, stan: &str| {
                    for pole in ["klucz", "praca", "los", "zasada", "at", "sprawa", "powtorka"] {
                        v.as_object_mut().map(|v| v.remove(pole));
                    }
                    v["stan"] = json!(stan);
                };
                if let Some(s) = zywa.filter(|s| s.stan == Stan::Zalatwiona && bez_odpowiedzi) {
                    bez_polecenia(&mut v, "zamkniete");
                    v["at"] = json!(s.zmieniona);
                    v["wynik"] = json!(s.karta.zdania.first().map_or(&s.karta.tytul, |z| &z.t));
                } else if q.is_some() || v["stan"] == "bez" {
                    bez_polecenia(&mut v, "karta");
                    v["sprawa"] = json!(id);
                    if let Some(q) = q {
                        (v["pytanie"], v["odp"], v["at"]) = (json!(q.t), json!(q.odp), json!(q.odp_at));
                    }
                }
            } else if v["stan"] == "bez"
                && let Some(t) = red::termin_pytania(tresc, ts).filter(|t| *t < teraz)
            {
                (v["stan"], v["at"]) = (json!("termin"), json!(t));
            }
            Ok(v)
        };
        let mut stmt =
            db.prepare("SELECT id, profil, rodzaj, nazwa, ts, tekst, streszczenie, blad FROM raporty WHERE id = ?")?;
        let mut raport = |id: &str| -> Result<Option<Value>, BladArchiwum> {
            let Some(mut v) = stmt
                .query_row([id], |r| {
                    let s: Value =
                        serde_json::from_str(&r.get::<_, Option<String>>(6)?.unwrap_or_default()).unwrap_or_default();
                    Ok(json!({"id": r.get::<_, String>(0)?, "profil": r.get::<_, String>(1)?, "rodzaj": r.get::<_, String>(2)?,
                        "nazwa": r.get::<_, String>(3)?, "ts": r.get::<_, f64>(4)?, "tekst": r.get::<_, String>(5)?,
                        "sedno": s["sedno"].as_str().unwrap_or_default(), "blad": r.get::<_, bool>(7)?}))
                })
                .optional()?
            else {
                return Ok(None);
            };
            let tekst = v["tekst"].as_str().unwrap_or_default().to_owned();
            if let Some(skrot) = streszczenie::skrot_wyniku(&tekst) {
                v["sedno"] = json!(skrot);
            }
            let (profil, ts) = (
                v["profil"].as_str().unwrap_or_default().to_owned(),
                v["ts"].as_f64().unwrap_or(0.0),
            );
            let (bez, tresci) = streszczenie::bez_pytan(&tekst);
            v["tekst"] = json!(bez);
            v["pytania"] = tresci
                .iter()
                .map(|t| pytanie(id, &profil, ts, t))
                .collect::<Result<_, _>>()?;
            Ok(Some(v))
        };
        let glowny = b.glowny["wpis"].as_str().map(&mut raport).transpose()?.flatten();
        for e in b.ekrany.iter_mut().chain(b.cisi.as_array_mut().into_iter().flatten()) {
            let ids: Vec<String> = serde_json::from_value(e["raporty"].take()).unwrap_or_default();
            let mut pelne = Vec::with_capacity(ids.len());
            for id in ids {
                pelne.extend(raport(&id)?);
            }
            e["raporty"] = Value::Array(pelne);
        }
        if let Some(mut r) = glowny {
            // zdanie o pytaniu, które agent już rozstrzygnął, mówiłoby, że ono dalej czeka
            let zamkniete: Vec<&str> = r["pytania"]
                .as_array()
                .into_iter()
                .flatten()
                .filter(|p| p["stan"] == "agent")
                .filter_map(|p| p["calosc"].as_str())
                .collect();
            if let Some(zdania) = b.glowny["zdania"].as_array_mut() {
                zdania.retain(|z| {
                    let z = z["pl"].as_str().unwrap_or_default();
                    !zamkniete.iter().any(|p| red::zdanie_o_pytaniu(z, p, &imiona))
                });
            }
            (b.glowny["tekst"], b.glowny["pytania"]) = (r["tekst"].take(), r["pytania"].take());
        }
        let odpowiedzi = self.odpowiedzi_briefu(db, &b.dzien)?;
        let mut uzyte = uzyte.into_inner();
        let mut sami = Vec::new();
        for z in polecenia.iter().rev().filter(|z| z.at > b.od - DZIEN_S && z.at <= b.od) {
            let ost = ostatnie(&polecenia, z, &imiona);
            if uzyte.contains(&z.id) || !uzyte.insert(ost.id) {
                continue;
            }
            // W Historii pytanie zostaje z tamtego dnia, tylko wynik może być późniejszy.
            let (praca, los) = self.los_polecenia(db, ost, &imiona)?;
            sami.push(
                json!({"profil": z.profil, "pytanie": z.pytanie, "zasada": z.zasada, "at": ost.at, "klucz": ost.klucz,
                "praca": praca, "los": los}),
            );
        }
        // karta, którą redaktor albo agent zamknął bez odpowiedzi właściciela: przy pytaniu stoi, co wyszło
        for k in b.ekrany.iter_mut().filter_map(|e| e["karty"].as_array_mut()).flatten() {
            let zywa = znane
                .iter()
                .find(|s| k["id"] == json!(s.id) && s.stan == Stan::Zalatwiona);
            if let Some(s) = zywa.filter(|s| !s.karta.pytania.iter().chain(&s.karta.dawne).any(|p| p.odp.is_some())) {
                let wynik = s.karta.zdania.first().map_or(&s.karta.tytul, |z| &z.t);
                k["zamknieta"] = json!({"at": s.zmieniona, "wynik": wynik});
            }
        }
        // odpowiedź agenta na kilka pytań stoi na stronie raz, przy pierwszym z nich
        let mut pokazane: HashSet<String> = HashSet::new();
        let mut raz = |p: &mut Value| {
            if let Some(klucz) = p["klucz"].as_str()
                && !pokazane.insert(klucz.to_owned())
            {
                p["praca"]["wynik"] = json!("");
            }
        };
        let raporty = |l: &mut Value, raz: &mut dyn FnMut(&mut Value)| {
            let raporty = l
                .as_array_mut()
                .into_iter()
                .flatten()
                .filter_map(|e| e["raporty"].as_array_mut());
            let pytania = raporty.flatten().filter_map(|r| r["pytania"].as_array_mut());
            pytania.flatten().for_each(raz);
        };
        if let Some(l) = b.glowny.get_mut("pytania").and_then(Value::as_array_mut) {
            l.iter_mut().for_each(&mut raz);
        }
        let mut ekrany = Value::Array(std::mem::take(&mut b.ekrany));
        raporty(&mut ekrany, &mut raz);
        raporty(&mut b.cisi, &mut raz);
        sami.iter_mut().for_each(&mut raz);
        b.ekrany = serde_json::from_value(ekrany).unwrap_or_default();
        // zdanie redaktora „nic nie czeka” obok sprawy, która czeka, jest nieprawdą; surowy tekst Jarva zostaje z dopiskiem
        let otwarta = |p: &Value| p["stan"] == "otwarte";
        let pytania = |r: &Value| r["pytania"].as_array().is_some_and(|l| l.iter().any(otwarta));
        let czeka_karta = |k: &Value| {
            znane
                .iter()
                .filter(|s| k["id"] == json!(s.id) && s.stan != Stan::Zalatwiona)
                .any(|s| match k["rodzaj"].as_str() {
                    Some("decyzja") => s.karta.pytania.iter().any(|p| p.odp.is_none()),
                    Some("zepsute") => !s.karta.odebrana && s.karta.praca.is_empty(),
                    _ => false,
                })
        };
        let czeka = b.karty().any(czeka_karta)
            || pytania(&b.glowny)
            || b.ekrany
                .iter()
                .chain(b.cisi.as_array().into_iter().flatten())
                .any(|e| e["raporty"].as_array().is_some_and(|l| l.iter().any(pytania)));
        if czeka && b.glowny.is_object() {
            if let Some(zdania) = b.glowny["zdania"].as_array_mut() {
                zdania.retain(|z| {
                    !["pl", "en"]
                        .iter()
                        .any(|j| z[j].as_str().is_some_and(red::nic_nie_czeka))
                });
            }
            let mowi = b.glowny["tekst"].as_str().is_some_and(red::nic_nie_czeka);
            b.glowny["mimo_to_czeka"] = json!(mowi);
        }
        Ok(
            json!({"dzien": b.dzien, "od": b.od, "krok": b.krok, "koniec": b.koniec, "ekrany": b.ekrany, "glowny": b.glowny,
            "cisi": b.cisi, "brakuje": b.brakuje, "odpowiedzi": odpowiedzi, "sami": sami}),
        )
    }

    /// Praca po poleceniu i to, co z niej wyszło dla tego pytania. Stan tury („gotowe”) mówi tylko, że agent skończył
    /// odpowiadać.
    fn los_polecenia(&self, db: &Connection, z: &Zlecone, imiona: &[String]) -> Result<(Value, Los), BladArchiwum> {
        let mut praca = self.praca(db, &z.klucz)?;
        let wynik = praca["wynik"].as_str().unwrap_or_default().to_owned();
        let los = match praca["stan"].as_str() {
            Some("gotowe") => {
                let ts = praca["do"].as_f64().or_else(|| praca["od"].as_f64()).unwrap_or(z.at);
                red::los_zlecenia(&wynik, z.nr, &z.pytanie, &z.profil, imiona, ts)
            }
            Some("blad") => Los {
                stan: LosZlecenia::NieWyszlo,
                ..Los::default()
            },
            _ if self.zegar() - z.at < DZIEN_S => Los {
                stan: LosZlecenia::RobiDalej,
                ..Los::default()
            },
            _ => Los::default(),
        };
        praca["wynik"] = json!(red::bez_linii_wyniku(&wynik));
        Ok((praca, los))
    }

    /// Lista poleceń z ostatnich dwóch dni, od najnowszego, z tym, co z nich wyszło.
    pub(super) fn zlecone_na_liste(&self, db: &Connection, teraz: f64) -> Result<Value, BladArchiwum> {
        let imiona = self.imiona();
        // polecenie wychodzi najpóźniej dobę po ułożeniu (`do_wyslania`), a kolejność idzie za chwilą, którą widać na liście
        let polecenia = zlecone(db, teraz - 3.0 * DZIEN_S, teraz)?;
        let od = teraz - 2.0 * DZIEN_S;
        let mut najnowsze: Vec<&Zlecone> = polecenia.iter().filter(|z| z.wyslane >= od).collect();
        najnowsze.sort_by(|a, b| b.at.total_cmp(&a.at).then(b.id.cmp(&a.id)));
        let mut lista = Vec::with_capacity(polecenia.len());
        for z in najnowsze.into_iter().take(12) {
            let ost = ostatnie(&polecenia, z, &imiona);
            let (mut praca, los) = self.los_polecenia(db, ost, &imiona)?;
            if ost.id != z.id {
                praca = self.praca(db, &z.klucz)?;
            }
            // lista pokazuje stan, a odpowiedź agenta stoi w briefie i w rozmowie
            praca["wynik"] = json!("");
            lista.push(json!({"profil": z.profil, "pytanie": z.pytanie, "at": z.at, "praca": praca, "los": {"stan": los.stan, "termin": los.termin}}));
        }
        Ok(Value::Array(lista))
    }

    /// Sprawa oddana agentowi, której nie skończył, wraca na listę jako karta: krok właściciela z przyciskami, a reszta jako
    /// „nie działa”. Odległy termin stoi tylko w briefie. Gdy nowsza odpowiedź ją zamknie, karta schodzi. `true`, gdy coś
    /// się zmieniło.
    pub(super) fn karty_z_wynikow(&self) -> Result<bool, BladArchiwum> {
        let teraz = self.zegar();
        let imiona = self.imiona();
        let mut gotowe: Vec<PytanieRaportu> = Vec::new();
        // karta schodzi dopiero wtedy, gdy zamknięte są wszystkie pytania, które na niej stoją
        let mut zamkniete: HashMap<i64, bool> = HashMap::new();
        {
            let polaczenie = self.do_czytania()?;
            let db = &*polaczenie.unchecked_transaction()?;
            let polecenia = zlecone(db, teraz - PAMIEC_SPRAW_S, teraz)?;
            let karty: HashMap<(String, String), i64> = db
                .prepare("SELECT wpis, pytanie, sprawa FROM pytania_kart WHERE at >= ?")?
                .query_map([teraz - PAMIEC_SPRAW_S], |r| Ok(((r.get(0)?, r.get(1)?), r.get(2)?)))?
                .collect::<Result<_, _>>()?;
            let znane = sprawy(db, teraz - PAMIEC_SPRAW_S)?;
            // pytania z jednego polecenia o tej samej sprawie razem
            let mut nowe: Vec<(&Zlecone, Vec<(String, Karta)>)> = Vec::new();
            for z in &polecenia {
                let ostatnie = ostatnie(&polecenia, z, &imiona);
                let karta = karty.get(&(z.klucz.clone(), z.pytanie.clone()));
                if karta.is_none() && !std::ptr::eq(ostatnie, z) {
                    continue;
                }
                let (praca, los) = self.los_polecenia(db, ostatnie, &imiona)?;
                if let Some(id) = karta {
                    if znane.iter().any(|(s, _)| s.id == *id && s.stan != Stan::Zalatwiona) {
                        *zamkniete.entry(*id).or_insert(true) &= los.stan == LosZlecenia::Zamkniete;
                    }
                    continue;
                }
                let pilne = match los.termin {
                    Some(t) => t > teraz && t - teraz < 7.0 * DZIEN_S,
                    None => teraz - z.at < 3.0 * DZIEN_S,
                };
                if !matches!(los.stan, LosZlecenia::Wlasciciel | LosZlecenia::NieWyszlo)
                    || !pilne
                    || praca["stan"] != "gotowe"
                    || znane.iter().any(|(s, _)| {
                        s.karta.profil == z.profil
                            && (s.karta.rodzaj == "decyzja"
                                || (s.karta.rodzaj == "zepsute" && los.stan == LosZlecenia::NieWyszlo))
                            && (s.zmieniona >= z.wyslane
                                || matches!(red::miejsce(s, teraz), Miejsce::Wierzch | Miejsce::Dawno | Miejsce::Odlozone))
                            // Inny krok tego polecenia mógł wejść w okno siedmiu dni wcześniej.
                            && !karty.iter().any(|((klucz, _), id)| *id == s.id && *klucz == z.klucz)
                            && red::na_karcie(&s.karta, &z.pytanie, &imiona).is_some()
                    })
                {
                    continue;
                }
                let raporty: Vec<Wpis> = db
                    .prepare("SELECT id, tekst FROM raporty WHERE profil = ? AND ts <= ? ORDER BY ts DESC LIMIT 6")?
                    .query_map(params![z.profil, z.at], |r| {
                        Ok(Wpis {
                            id: r.get(0)?,
                            tekst: r.get(1)?,
                            ..Wpis::default()
                        })
                    })?
                    .collect::<Result<_, _>>()?;
                let pyta = |w: &&Wpis| {
                    pytania_raportu(&w.tekst)
                        .iter()
                        .any(|p| red::rozstrzyga(&z.pytanie, &z.profil, p, &imiona))
                };
                let wynik = praca["wynik"].as_str().unwrap_or_default();
                let w = raporty.iter().find(pyta);
                let karta = red::karta_z_wyniku(w, wynik, &los, &z.pytanie, &z.profil, &imiona, teraz);
                let ta_sama = |(n, _): &&mut (&Zlecone, Vec<(String, Karta)>)| {
                    n.klucz == z.klucz && red::ta_sama_sprawa(&n.pytanie, &z.pytanie, &z.profil, &imiona)
                };
                match nowe.iter_mut().find(ta_sama) {
                    Some((_, karty)) => karty.push((z.pytanie.clone(), karta)),
                    None => nowe.push((z, vec![(z.pytanie.clone(), karta)])),
                }
            }
            for (z, karty) in nowe {
                let (mut pytania, karty): (Vec<String>, Vec<Karta>) = karty.into_iter().unzip();
                gotowe.push(PytanieRaportu {
                    wpis: z.klucz.clone(),
                    pytanie: pytania.remove(0),
                    tez: pytania,
                    karta: red::jedna_karta(karty),
                    karta_z_raportu: false,
                });
            }
        }
        zamkniete.retain(|_, wszystkie| *wszystkie);
        if gotowe.is_empty() && zamkniete.is_empty() {
            return Ok(false);
        }
        let mut wewn = self.blokada();
        let tx = self.baza(&mut wewn.db)?.unchecked_transaction()?;
        let mut zmiana = !zapisz_pytania(&tx, gotowe, teraz, teraz)?.is_empty();
        if !zamkniete.is_empty() {
            for (mut s, _) in sprawy(&tx, teraz)? {
                if s.stan == Stan::Zalatwiona || !zamkniete.contains_key(&s.id) {
                    continue;
                }
                let krok = |p: &red::Pytanie| p.od == s.od && p.krok_z_polecenia();
                if s.karta.pytania.iter().any(|p| p.odp.is_none() && !krok(p)) {
                    let przed = s.karta.pytania.len();
                    s.karta.pytania.retain(|p| p.odp.is_some() || !krok(p));
                    if s.karta.pytania.len() == przed {
                        continue;
                    }
                } else {
                    s.stan = Stan::Zalatwiona;
                }
                s.zmieniona = teraz;
                zapisz_sprawe(&tx, &s)?;
                zmiana = true;
            }
        }
        tx.commit()?;
        Ok(zmiana)
    }

    /// Stan pracy po wiadomości o tym kluczu: skończona z `prace`, trwająca z rozmów.
    fn praca(&self, db: &Connection, klucz: &str) -> Result<Value, BladArchiwum> {
        let zapisana: Option<String> = db
            .query_row("SELECT stan FROM prace WHERE klucz = ?", [klucz], |r| r.get(0))
            .optional()?;
        Ok(zapisana
            .and_then(|t| serde_json::from_str(&t).ok())
            .unwrap_or_else(|| self.stan_pracy(klucz)))
    }

    /// Wyniki skończonych prac po odpowiedziach z briefów i po poleceniach: sesje agentów kiedyś znikną, archiwum nie.
    pub(super) fn zapisz_prace(&self) -> Result<(), BladArchiwum> {
        let od = self.zegar() - PAMIEC_SPRAW_S;
        let klucze: Vec<String> = {
            let mut wewn = self.blokada();
            let db = self.baza(&mut wewn.db)?;
            db.prepare(
                "SELECT klucz FROM briefy_odpowiedzi WHERE at >= ?1 AND klucz IS NOT NULL \
                 UNION SELECT klucz FROM zlecenia WHERE wyslane >= ?1 EXCEPT SELECT klucz FROM prace",
            )?
            .query_map([od], |r| r.get(0))?
            .collect::<Result<_, _>>()?
        };
        for klucz in klucze {
            let p = self.stan_pracy(&klucz);
            let koniec = p["stan"] == "blad" || p["wynik"].as_str().is_some_and(|w| !w.is_empty());
            if koniec {
                let mut wewn = self.blokada();
                self.baza(&mut wewn.db)?.execute(
                    "INSERT OR IGNORE INTO prace (klucz, stan) VALUES (?, ?)",
                    params![klucz, p.to_string()],
                )?;
            }
        }
        Ok(())
    }

    /// Jedyny brief sprzed tabeli `briefy` (`stan.brief`, karty samymi numerami) staje się jej pierwszym wierszem.
    pub(in crate::raporty) fn przenies_brief(&self, db: &Connection) -> Result<(), BladArchiwum> {
        let Some(b) = stan(db, "brief")? else { return Ok(()) };
        let tx = db.unchecked_transaction()?;
        if let (Some(dzien), Some(od)) = (b["dzien"].as_str(), b["od"].as_f64()) {
            let raporty = self.raporty_od(&tx, od - DZIEN_S, od)?;
            let mut nowe = zapisz_pytania(&tx, self.pytania_na_karty(&tx, &raporty, od)?, od, self.zegar())?;
            let imiona = self.imiona();
            let mut wszystkie = sprawy(&tx, 0.0)?;
            let polecenia = zlecone(&tx, od - PAMIEC_SPRAW_S, self.zegar())?;
            for (s, _) in &mut wszystkie {
                let zrodla: Vec<&str> = raporty
                    .iter()
                    .filter(|r| s.karta.zrodla.contains(&r.wpis.id))
                    .map(|r| r.wpis.tekst.as_str())
                    .collect();
                red::popraw_jednostki(&mut s.karta, &zrodla);
            }
            let mut stare = b["ekrany"].as_array().cloned().unwrap_or_default();
            for s in &nowe {
                if !stare.iter().any(|e| e["profil"] == json!(s.karta.profil)) {
                    let przed_jarvem = stare.iter().position(|e| e["profil"] == "jarvo").unwrap_or(stare.len());
                    stare.insert(
                        przed_jarvem,
                        json!({"profil": s.karta.profil, "karty": [], "niepewne": []}),
                    );
                }
            }
            let ekrany: Vec<Value> = stare
                .into_iter()
                .map(|mut e| {
                    let profil = e["profil"].as_str().unwrap_or_default().to_owned();
                    let mut karty: Vec<Value> = e["karty"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| wszystkie.iter().find(|(s, _)| json!(s.id) == *id))
                        .map(|(s, _)| migawka(s, od))
                        .collect();
                    karty.extend(
                        nowe.extract_if(.., |s| s.karta.profil == profil)
                            .map(|s| migawka(&s, od)),
                    );
                    // z „nie wiem, czy to ważne” schodzą pytania, które mają kartę, rozstrzygnął je agent albo minął ich termin
                    let mut niepewne = e["niepewne"].as_array().cloned().unwrap_or_default();
                    niepewne.retain(|n| {
                        let t = n["tekst"].as_str().unwrap_or_default();
                        let zamkniete = wszystkie
                            .iter()
                            .any(|(s, _)| red::na_karcie(&s.karta, t, &imiona).is_some())
                            || polecenia
                                .iter()
                                .any(|z| z.profil == profil && red::rozstrzyga(&z.pytanie, &profil, t, &imiona))
                            || red::termin_pytania(t, n["ts"].as_f64().unwrap_or(od)).is_some_and(|t| t < od);
                        !(red::prosi(t) && zamkniete)
                    });
                    e["raporty"] = json!(raporty_agenta(&raporty, &profil, &niepewne, &karty));
                    e["niepewne"] = Value::Array(niepewne);
                    e["karty"] = Value::Array(karty);
                    e
                })
                .collect();
            let cisi: Vec<Value> = b["cisi"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|p| json!({"profil": p, "raporty": raporty_agenta(&raporty, p, &[], &[])}))
                .collect();
            let koniec_dnia = (granice_dnia(od).1 - 1.0).min(self.zegar());
            let glowny = dzisiejszy_glowny(&tx, koniec_dnia)?
                .map(|w| self.glowny(&tx, &w))
                .transpose()?;
            let brief = Brief {
                dzien: dzien.to_owned(),
                od,
                ekrany,
                glowny: glowny.unwrap_or_default(),
                cisi: Value::Array(cisi),
                brakuje: json!(b["brakuje"].as_array().map_or(&[][..], Vec::as_slice)),
                krok: b["krok"].as_i64(),
                koniec: b["koniec"].as_f64(),
            };
            brief.zapisz(&tx)?;
            for (s, _) in wszystkie
                .iter()
                .filter(|(s, _)| brief.karty().any(|k| k["id"] == json!(s.id)))
            {
                for at in s.karta.pytania.iter().filter_map(|p| p.odp_at).filter(|at| *at >= od) {
                    let klucz = s.karta.praca.iter().find(|p| p.at == at).map(|p| p.klucz.as_str());
                    zapisz_odpowiedzi(&tx, s, klucz, at)?;
                }
            }
        }
        tx.execute("DELETE FROM stan WHERE klucz = 'brief'", [])?;
        tx.commit()?;
        Ok(())
    }

    /// Skład dzisiejszego briefu; `None`, gdy jeszcze nie jest gotowy. `byl`: zapisany wcześniej, nierozpoczęty.
    fn uloz_brief(&self, db: &Connection, byl: Option<&Brief>, teraz: f64) -> Result<Option<Brief>, BladArchiwum> {
        let dzis = dzien_iso(teraz);
        let polnoc = granice_dnia(teraz).0;
        let glowny = dzisiejszy_glowny(db, teraz)?;
        // przed 8:00 bez głównego briefu nie ma czego układać, a pętla pyta co 20 sekund
        if byl.is_none() && glowny.is_none() && teraz < polnoc + GOTOWY_O_S {
            return Ok(None);
        }
        let mut wszystkie = sprawy(db, teraz - PAMIEC_SPRAW_S)?;
        self.bez_prac_omp(&mut wszystkie);
        let wszystkie = &wszystkie;
        let raporty = self.raporty_briefu(db, teraz)?;
        let brakuje = self.brakuje(db, teraz)?;
        let komplet = glowny.is_some() && brakuje.is_empty() && {
            let czekaja: i64 = db.query_row(
                "SELECT COUNT(*) FROM raporty r WHERE ts > ?1 - 86400 AND ts <= ?1 \
                 AND NOT EXISTS (SELECT 1 FROM losy l WHERE l.raport_id = r.id)",
                [teraz],
                |r| r.get(0),
            )?;
            czekaja == 0
        };
        // raz ułożony zostaje, choćby raporty zdążyły się zestarzeć
        if byl.is_none() && (raporty.is_empty() || (teraz < polnoc + GOTOWY_O_S && !komplet)) {
            return Ok(None);
        }
        let mut karty: Vec<&Sprawa> = wszystkie
            .iter()
            .map(|(s, _)| s)
            .filter(|s| red::miejsce(s, teraz) == Miejsce::Wierzch)
            .collect();
        red::kolejnosc(&mut karty, teraz);
        // pilne pytanie prowadzi swojego agenta na początek
        karty.sort_by_key(|s| s.karta.termin(teraz).is_none_or(|t| t - teraz > DZIEN_S));
        let na_wierzchu: HashSet<i64> = karty.iter().map(|s| s.id).collect();
        let mut migawki: Vec<Value> = karty.iter().map(|s| migawka(s, teraz)).collect();
        migawki.extend(
            byl.into_iter()
                .flat_map(Brief::karty)
                .filter(|k| {
                    let s = wszystkie.iter().map(|(s, _)| s).find(|s| k["id"] == json!(s.id));
                    s.is_none_or(|s| !na_wierzchu.contains(&s.id) && zostaje(s, teraz))
                })
                .cloned(),
        );
        let niepewne = self.niepewne(db, &raporty, wszystkie, &self.odpuszcza(teraz), teraz)?;
        let mut kolej: Vec<&str> = Vec::new();
        for p in migawki
            .iter()
            .filter_map(|k| k["profil"].as_str())
            .chain(niepewne.iter().map(|(p, _)| p.as_str()))
        {
            if !kolej.contains(&p) {
                kolej.push(p);
            }
        }
        // Jarvo mówi za całość, więc jego karty stoją tuż przed głównym briefem
        kolej.sort_by_key(|p| *p == "jarvo");
        let ekrany: Vec<Value> = kolej
            .iter()
            .map(|p| {
                let ich = |x: &str| x == *p;
                let niepewne: Vec<Value> = niepewne
                    .iter()
                    .filter(|(x, _)| ich(x))
                    .map(|(_, v)| v.clone())
                    .collect();
                let karty: Vec<Value> = migawki
                    .iter()
                    .filter(|k| k["profil"].as_str().is_some_and(ich))
                    .cloned()
                    .collect();
                let raporty = raporty_agenta(&raporty, p, &niepewne, &karty);
                json!({"profil": p, "karty": karty, "raporty": raporty, "niepewne": niepewne})
            })
            .collect();
        // „nic ważnego” wolno powiedzieć dopiero o tym, co redaktor przejrzał
        let nieprzejrzane: Vec<String> = db
            .prepare(
                "SELECT DISTINCT profil FROM raporty r WHERE ts > ?1 - 86400 AND ts <= ?1 \
                      AND NOT EXISTS (SELECT 1 FROM losy l WHERE l.raport_id = r.id)",
            )?
            .query_map([teraz], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let mut cisi: Vec<&str> = Vec::new();
        for r in &raporty {
            let p = r.wpis.profil.as_str();
            if nieprzejrzane.iter().any(|n| n == p) {
                continue;
            }
            if !kolej.contains(&p) && !cisi.contains(&p) && p != "jarvo" {
                cisi.push(p);
            }
        }
        let cisi: Vec<Value> = cisi
            .into_iter()
            .map(|p| json!({"profil": p, "raporty": raporty_agenta(&raporty, p, &[], &[])}))
            .collect();
        Ok(Some(Brief {
            dzien: dzis,
            od: teraz,
            ekrany,
            glowny: glowny.map(|w| self.glowny(db, &w)).transpose()?.unwrap_or_default(),
            cisi: Value::Array(cisi),
            brakuje: json!(brakuje),
            krok: None,
            koniec: None,
        }))
    }

    /// Zdania z raportów doby, których nie ma na żadnej karcie ani w poleceniu dla agenta, z profilem agenta.
    fn niepewne(
        &self,
        db: &Connection,
        raporty: &[Raport],
        wszystkie: &[(Sprawa, f64)],
        slowa: &[red::Dopisek],
        teraz: f64,
    ) -> Result<Vec<(String, Value)>, BladArchiwum> {
        let mut znane: Vec<String> = wszystkie.iter().map(|(s, _)| opis(&s.karta)).collect();
        let mut stmt = db.prepare("SELECT pytanie FROM zlecenia WHERE at >= ?")?;
        for p in stmt.query_map([teraz - PAMIEC_SPRAW_S], |r| r.get(0))? {
            znane.push(p?);
        }
        let mut wynik: Vec<(String, Value)> = Vec::new();
        for r in raporty {
            let mut stmt = db.prepare(
                "SELECT tekst FROM raporty WHERE profil = ? AND rodzaj = ? AND ts < ? ORDER BY ts DESC LIMIT 6",
            )?;
            let dawne: Vec<String> = stmt
                .query_map(params![r.wpis.profil, r.rodzaj, r.wpis.ts], |x| x.get(0))?
                .collect::<Result<_, _>>()?;
            // pytania mają własne karty (`pytania_na_karty`)
            let bez = Wpis {
                tekst: streszczenie::bez_pytan(&r.wpis.tekst).0,
                ..r.wpis.clone()
            };
            for t in red::moze_wazne(&bez, &[], &dawne, &znane, slowa, teraz) {
                wynik.push((
                    r.wpis.profil.clone(),
                    json!({"rodzaj": grupa_raportu(&r.wpis.profil, &r.rodzaj), "ts": r.wpis.ts, "tekst": t}),
                ));
            }
        }
        Ok(wynik)
    }

    /// Główny brief zwykłymi słowami, a gdy modelu jeszcze nie było, sedno i punkty słowami Jarva.
    fn glowny(&self, db: &Connection, w: &Wpis) -> Result<Value, BladArchiwum> {
        if let Some(g) = stan(db, "brief_glowny")?.filter(|g| g["wpis"] == json!(w.id)) {
            return Ok(g);
        }
        let s: Value = serde_json::from_str(&streszczenie::zapis(&w.tekst, false)).unwrap_or_default();
        let zdania: Vec<Tekst> = std::iter::once(&s["sedno"])
            .chain(s["punkty"].as_array().into_iter().flatten())
            .filter_map(Value::as_str)
            .take(4)
            .map(|t| Tekst {
                pl: t.to_owned(),
                en: t.to_owned(),
            })
            .collect();
        Ok(json!({"wpis": w.id, "ts": w.ts, "zdania": zdania, "plan": []}))
    }

    /// Zapisuje, gdzie właściciel jest w briefie z tego dnia (`None`: najnowszym); pierwszy krok zamraża skład. Na ekranach,
    /// które minął, wiadomości bez pytania są przeczytane. `false`, gdy takiego briefu nie ma.
    pub(in crate::raporty) fn krok_briefu(
        &self,
        dzien: Option<&str>,
        krok: i64,
        koniec: bool,
    ) -> Result<bool, BladArchiwum> {
        self.zapisz_brief()?;
        let teraz = self.zegar();
        let dzis = dzien_iso(teraz);
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        let tx = db.unchecked_transaction()?;
        let Some(b) = Brief::z_bazy(&tx, dzien.unwrap_or(&dzis), dzien.is_some())? else {
            return Ok(false);
        };
        let krok = krok.max(0);
        // „od” dzisiejszego briefu oddziela to, co właściciel w nim widział, od spraw na jutro
        let od = if b.krok.is_none() && b.dzien == dzis {
            teraz
        } else {
            b.od
        };
        tx.execute(
            "UPDATE briefy SET krok = ?, od = ?, koniec = COALESCE(koniec, ?) WHERE dzien = ?",
            params![krok, od, koniec.then_some(teraz), b.dzien],
        )?;
        let mijane = usize::try_from(b.krok.unwrap_or(0)).unwrap_or(0)..if koniec {
            b.ekrany.len()
        } else {
            b.ekrany.len().min(usize::try_from(krok).unwrap_or(0))
        };
        let minione: HashSet<i64> = b
            .ekrany
            .get(mijane)
            .into_iter()
            .flatten()
            .filter_map(|e| e["karty"].as_array())
            .flatten()
            .filter_map(|k| k["id"].as_i64())
            .collect();
        for (mut s, _) in sprawy(&tx, f64::MAX)? {
            let wiadomosc = matches!(s.karta.rodzaj.as_str(), "gotowe" | "wiedz") && s.karta.pytania.is_empty();
            if minione.contains(&s.id) && s.stan == Stan::Otwarta && wiadomosc {
                (s.stan, s.karta.odebrana, s.zmieniona) = (Stan::Zalatwiona, true, teraz);
                zapisz_sprawe(&tx, &s)?;
                tx.execute("UPDATE sprawy SET obejrzana = ? WHERE id = ?", params![teraz, s.id])?;
            }
        }
        tx.commit()?;
        Ok(true)
    }

    /// Sprawy, które czekają na jutrzejszy brief: przyszły po dzisiejszym i do rana nic im nie grozi.
    pub(super) fn na_rano(
        &self,
        db: &Connection,
        teraz: f64,
    ) -> Result<impl Fn(&Sprawa) -> bool + use<>, BladArchiwum> {
        // liczy się tylko dzisiejszy, rozpoczęty brief: od północy do nowego na liście i w liczniku stoi wszystko
        let od: Option<f64> = db
            .query_row(
                "SELECT od FROM briefy WHERE dzien = ? AND krok IS NOT NULL",
                [dzien_iso(teraz)],
                |r| r.get(0),
            )
            .optional()?;
        Ok(move |s: &Sprawa| s.stan == Stan::Otwarta && od.is_some_and(|od| do_rana(s, od, teraz)))
    }

    /// Prosi model o główny brief, gdy dzisiejszy raport Jarva przeszedł już przez redaktora, a jeszcze go nie ma.
    pub(super) fn uloz_glowny(
        &self,
        pytaj: &mut dyn FnMut(&str, &str) -> Result<String, String>,
    ) -> Result<bool, String> {
        let teraz = self.zegar();
        let blad = |e: BladArchiwum| e.to_string();
        let dane = {
            let mut wewn = self.blokada();
            let db = self.baza(&mut wewn.db).map_err(blad)?;
            let gotowy = stan(db, "brief_glowny").map_err(blad)?;
            let przejrzany = |w: &Wpis| {
                db.query_row("SELECT 1 FROM losy WHERE raport_id = ?", [&w.id], |_| Ok(()))
                    .is_ok()
            };
            dzisiejszy_glowny(db, teraz)
                .map_err(blad)?
                .filter(|w| gotowy.is_none_or(|g| g["wpis"] != json!(w.id)) && przejrzany(w))
                .map(|w| Ok::<_, BladArchiwum>((w, sprawy(db, teraz)?)))
                .transpose()
                .map_err(blad)?
        };
        let Some((w, karty)) = dane else {
            return Ok(false);
        };
        let slowa = dopiski(&self.plik.with_file_name("rozmowy.db"), teraz - PAMIEC_SPRAW_S);
        let opisy: Vec<String> = karty
            .iter()
            .filter(|(s, _)| red::miejsce(s, teraz) == Miejsce::Wierzch)
            .map(|(s, _)| format!("- {}: {}", s.karta.profil, opis(&s.karta)))
            .collect();
        let tresc = format!(
            "{}\nPORANNY RAPORT JARVA:\n{}\n\nKARTY, KTÓRE JUŻ WIDZIAŁ:\n{}\n",
            red::naglowek_dnia(teraz),
            w.tekst,
            opisy.join("\n")
        );
        let zrodlo = format!("{}\n{}", w.tekst, opisy.join("\n"));
        let (zdania, plan) = red::glowny(&pytaj(red::SYSTEM_BRIEFU, &tresc)?, &zrodlo, &slowa)
            .ok_or("główny brief: odpowiedź bez zdań")?;
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db).map_err(blad)?;
        zapisz_stan(
            db,
            "brief_glowny",
            &json!({"wpis": w.id, "ts": w.ts, "zdania": zdania, "plan": plan}),
        )
        .map_err(blad)?;
        Ok(true)
    }
}

/// Dzisiejszy główny brief Jarva.
fn dzisiejszy_glowny(db: &Connection, teraz: f64) -> Result<Option<Wpis>, BladArchiwum> {
    Ok(db
        .query_row(
            "SELECT id, profil, nazwa, ts, tekst, jednorazowa FROM raporty WHERE rodzaj = ? AND ts >= ? AND ts <= ? \
             ORDER BY ts DESC LIMIT 1",
            params![GLOWNY, granice_dnia(teraz).0, teraz],
            |r| {
                Ok(Wpis {
                    id: r.get(0)?,
                    profil: r.get(1)?,
                    nazwa: r.get(2)?,
                    ts: r.get(3)?,
                    tekst: r.get(4)?,
                    przypomnienie: r.get(5)?,
                })
            },
        )
        .optional()?)
}

/// Numery raportów agenta, od najnowszego: ostatni z każdej rutyny, ten, z którego pochodzi zdanie z `niepewne`, i po dwa
/// ostatnie wpisy, z których powstały `karty`, więc pełny tekst jest w jednym miejscu. Skończone zadania i prace to każde co
/// innego, więc zostają wszystkie, a główny brief ma swój ekran.
fn raporty_agenta(raporty: &[Raport], profil: &str, niepewne: &[Value], karty: &[Value]) -> Vec<String> {
    let mut rutyny: HashSet<&str> = HashSet::new();
    let mut ids: Vec<String> = raporty
        .iter()
        .filter(|r| r.wpis.profil == profil && r.rodzaj != GLOWNY)
        .filter(|r| {
            rutyny.insert(&r.rodzaj) || osobny(&r.rodzaj) || niepewne.iter().any(|n| n["ts"] == json!(r.wpis.ts))
        })
        .map(|r| r.wpis.id.clone())
        .collect();
    for id in karty
        .iter()
        .filter_map(|k| k["zrodla"].as_array())
        .flat_map(|z| z.iter().rev().take(2))
    {
        if let Some(id) = id
            .as_str()
            .filter(|i| !ids.iter().any(|x| x == i) && !i.contains(&format!("/{GLOWNY}/")))
        {
            ids.push(id.to_owned());
        }
    }
    ids
}

fn opis(k: &Karta) -> String {
    let pytania = k.pytania.iter().chain(&k.dawne).map(|p| p.t.pl.as_str());
    std::iter::once(k.tytul.pl.as_str())
        .chain(k.zdania.iter().map(|z| z.t.pl.as_str()))
        .chain(pytania)
        .collect::<Vec<_>>()
        .join(" ")
}

#[cfg(test)]
mod testy {
    use super::super::testy::{Proba, TERAZ, decyzja, model};
    use super::*;

    /// 24.12.2026 o podanej godzinie.
    fn o(p: &Proba, godzina: f64) -> f64 {
        let t = granice_dnia(TERAZ).0 + godzina * 3600.0;
        p.czas(t);
        t
    }

    #[test]
    fn brief_rusza_o_osmej_pamieta_miejsce_a_nowa_karta_czeka_do_rana() {
        let p = Proba::nowa();
        let t = o(&p, 7.0);
        p.wpis(
            "w1",
            t - 60.0,
            "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
            false,
        );
        p.a.redaguj(t, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
        assert!(p.lista()["brief"].is_null(), "przed ósmą brakuje głównego briefu");
        assert!(!p.a.krok_briefu(None, 0, false).unwrap());
        o(&p, 8.5);
        let b = p.lista()["brief"].clone();
        assert_eq!(
            (b["ekrany"][0]["profil"].as_str(), b["krok"].is_null()),
            (Some("jarvo-hacker"), true)
        );
        p.a.krok_briefu(None, 1, false).unwrap();
        let t = o(&p, 12.0);
        p.wpis(
            "w2",
            t - 60.0,
            "Sarvam: zasilić portfel kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
            false,
        );
        p.a.redaguj(
            t,
            false,
            &mut model(
                decyzja(Value::Null, "W1")
                    .replace("OOBE", "Sarvam")
                    .replace("Zasilić portfel agenta", "Czy opłacić start Sarvam za"),
            ),
        )
        .unwrap();
        let l = p.lista();
        assert_eq!(l["brief"]["krok"], 1, "to samo miejsce na każdym urządzeniu");
        assert_eq!(
            l["brief"]["ekrany"].as_array().unwrap().len(),
            1,
            "skład nie zmienia się w trakcie"
        );
    }

    #[test]
    fn brief_nie_czeka_na_skonczone_zadania_i_nie_zgaduje_ze_ktos_nie_mial_nic() {
        let p = Proba::nowa();
        let t = o(&p, 8.1);
        for i in 1..6 {
            p.wpis_zrodla(
                &format!("z{i}"),
                "jarvo-web",
                "karta",
                t - 86400.0 * (1.0 + f64::from(i)),
                "Gotowe.",
            );
        }
        p.wpis("w1", t - 60.0, "Wszystko działa.", false);
        let brief = || p.lista()["brief"].clone();
        assert_eq!(
            (&brief()["brakuje"], &brief()["cisi"]),
            (&json!([]), &json!([])),
            "redaktor jeszcze nie czytał"
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let cisi = brief()["cisi"].clone();
        assert_eq!(
            (
                cisi.as_array().unwrap().len(),
                &cisi[0]["profil"],
                &cisi[0]["raporty"][0]["tekst"]
            ),
            (1, &json!("jarvo-hacker"), &json!("Wszystko działa.")),
            "cichy agent dalej ma raport do przeczytania"
        );
    }

    #[test]
    fn glowny_brief_dochodzi_po_starcie_i_po_bledzie_modelu() {
        let p = Proba::nowa();
        let t = o(&p, 8.1);
        p.wpis("w0", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        p.a.krok_briefu(None, 0, false).unwrap();
        let glowny = || p.lista()["brief"]["glowny"].clone();
        assert!(glowny().is_null());
        let t = o(&p, 8.2);
        p.wpis_zrodla(
            "g",
            "jarvo",
            GLOWNY,
            t - 60.0,
            "SEDNO: flota zamknęła 74 zadania i nic nie stoi.",
        );
        assert_eq!(glowny()["wpis"], "g", "przyszedł po „Zaczynamy”");
        let mut dobry = |_: &str, _: &str| {
            Ok(r#"{"zdania":[{"z":"flota zamknęła 74 zadania","pl":"Agenci skończyli 74 zadania.","en":"Agents finished 74 tasks."}],"plan":[]}"#.to_owned())
        };
        assert!(!p.a.uloz_glowny(&mut dobry).unwrap(), "najpierw przegląda go redaktor");
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert!(p.a.uloz_glowny(&mut |_, _| Err("limit".to_owned())).is_err());
        assert!(p.a.uloz_glowny(&mut dobry).unwrap());
        assert_eq!(glowny()["zdania"][0]["en"], "Agents finished 74 tasks.");
        assert!(!p.a.uloz_glowny(&mut dobry).unwrap(), "raz na raport");
    }

    /// JARO 26.12 00:56 („nie ma tej gazety”): o północy brief znikał do ósmej, także nieprzejrzany.
    #[test]
    fn po_polnocy_czeka_wczorajszy_brief_az_ulozy_sie_dzisiejszy() {
        let p = Proba::nowa();
        let t = o(&p, 8.5);
        p.wpis(
            "w1",
            t - 60.0,
            "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
            false,
        );
        p.a.redaguj(t, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
        let brief = || p.lista()["brief"].clone();
        let wczoraj = brief()["dzien"].clone();
        assert!(wczoraj.is_string());
        assert!(p.a.jest_dzisiejszy_brief());
        o(&p, 25.0);
        let noca = brief();
        assert!(!p.a.jest_dzisiejszy_brief());
        assert_eq!(
            (
                &noca["dzien"],
                noca["ekrany"][0]["profil"].as_str(),
                noca["koniec"].is_null()
            ),
            (&wczoraj, Some("jarvo-hacker"), true),
            "o 1:00 czeka wczorajszy, nieprzejrzany"
        );
        assert!(p.a.krok_briefu(None, 0, true).unwrap(), "da się go przejść po północy");
        assert_eq!((&brief()["dzien"], brief()["koniec"].is_null()), (&wczoraj, false));
        let t = o(&p, 32.5);
        p.wpis("w2", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let rano = brief();
        assert_ne!(rano["dzien"], wczoraj, "o 8:30 jest już dzisiejszy");
        assert!(rano["koniec"].is_null());
    }

    const OOBE: &str =
        "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.";
    const PYTANIE: &str = "Zasilić portfel agenta 20 USDC?";

    /// Dzień z kartą OOBE o 8:30, brief jeszcze nieotwarty.
    fn z_karta() -> (Proba, f64) {
        let p = Proba::nowa();
        let t = o(&p, 8.5);
        p.wpis("w1", t - 60.0, OOBE, false);
        p.a.redaguj(t, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
        (p, t)
    }

    /// Karta Hackera bez pytania, zatytułowana swoim rodzajem.
    fn wiadomosc(id: i64, rodzaj: &str, od: f64) -> Sprawa {
        Sprawa {
            id,
            stan: Stan::Otwarta,
            od,
            zmieniona: od,
            odlozona_do: None,
            karta: Karta {
                rodzaj: rodzaj.to_owned(),
                tytul: Tekst {
                    pl: rodzaj.to_owned(),
                    en: rodzaj.to_owned(),
                },
                profil: "jarvo-hacker".to_owned(),
                ..Karta::default()
            },
        }
    }

    /// JARO 26.12 01:04: „jak ktoś nie przejrzy, to nie usuwa się i są zapisywane briefy”.
    #[test]
    fn brief_zapisuje_sie_od_razu_a_nowy_dzien_go_nie_rusza() {
        let (p, t) = z_karta();
        p.wpis("w0", t - 7200.0, "Wszystko działa.", false);
        assert!(p.a.zapisz_brief().unwrap(), "bez wejścia w Aktualizacje");
        assert!(!p.a.zapisz_brief().unwrap(), "drugi raz nie ma czego zapisać");
        let pierwszy = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        assert_eq!(
            (&pierwszy["krok"], &pierwszy["ekrany"][0]["karty"][0]["tytul"]["pl"]),
            (&Value::Null, &json!("Konkurs OOBE"))
        );
        let raporty = pierwszy["ekrany"][0]["raporty"].as_array().unwrap();
        assert_eq!(
            (raporty.len(), &raporty[0]["tekst"]),
            (1, &json!(OOBE)),
            "sam najnowszy z rutyny"
        );
        for (dzien, godzina) in [("2026-12-25", 32.5), ("2026-12-26", 56.5)] {
            let t = o(&p, godzina);
            p.wpis(dzien, t - 60.0, "Wszystko działa.", false);
            p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
            assert_eq!(p.lista()["brief"]["dzien"], dzien);
        }
        let l = p.lista();
        assert_eq!(l["nieprzejrzane"], json!(["2026-12-25", "2026-12-24"]));
        assert_eq!(p.a.brief_z_dnia("2026-12-24").unwrap().unwrap(), pierwszy);
        assert!(p.a.krok_briefu(Some("2026-12-24"), 1, true).unwrap());
        assert_eq!(p.lista()["nieprzejrzane"], json!(["2026-12-25"]));
        let doba = |g: f64| granice_dnia(TERAZ).0 + g * 3600.0;
        assert_eq!(
            p.a.kalendarz(doba(0.0), doba(72.0)).unwrap()["briefy"],
            json!([{"dzien": "2026-12-24", "przejrzany": true}, {"dzien": "2026-12-25", "przejrzany": false},
                {"dzien": "2026-12-26", "przejrzany": false}])
        );
        assert_eq!(
            p.a.kalendarz(doba(0.0), doba(48.0)).unwrap()["briefy"],
            json!([{"dzien": "2026-12-24", "przejrzany": true}, {"dzien": "2026-12-25", "przejrzany": false}]),
            "dzień, który zaczyna się na końcu okna, do niego nie należy"
        );
        assert!(
            !p.a.krok_briefu(Some("2026-12-23"), 0, false).unwrap(),
            "takiego nie było"
        );
    }

    #[test]
    fn do_zaczynamy_brief_dostaje_nowe_karty_i_nie_gubi_zalatwionych_z_listy() {
        let (p, t) = z_karta();
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        p.czas(t + 600.0);
        p.odpowiedz(id, 0, "nie", Value::Null);
        p.zapisz(&wiadomosc(50, "gotowe", t + 800.0));
        p.czas(t + 900.0);
        let b = p.lista()["brief"].clone();
        let tytuly: Vec<&str> = b["ekrany"][0]["karty"]
            .as_array()
            .unwrap()
            .iter()
            .map(|k| k["tytul"]["pl"].as_str().unwrap())
            .collect();
        assert_eq!(tytuly, ["gotowe", "Konkurs OOBE"]);
        assert_eq!(
            (&b["odpowiedzi"][0]["odp"], &b["odpowiedzi"][0]["at"]),
            (&json!("nie"), &json!(t + 600.0))
        );
    }

    #[test]
    fn archiwum_ma_tresc_i_odpowiedzi_z_tamtego_dnia_po_zmianie_i_zamknieciu_karty() {
        let (p, t) = z_karta();
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        p.czas(t + 100.0);
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        let mut s = p.sprawa(id);
        s.karta.tytul.pl = "Zupełnie inna sprawa".to_owned();
        s.karta.dawne = std::mem::take(&mut s.karta.pytania);
        s.stan = Stan::Zalatwiona;
        p.zapisz(&s);
        let db = Connection::open(p.kat.path().join("rozmowy.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE wpisy (id TEXT, klucz TEXT, watek_id TEXT, rodzaj TEXT, dane TEXT, tekst TEXT, utworzony_at REAL);
             CREATE TABLE przebiegi (id TEXT, agent TEXT, stan TEXT, sesja_id TEXT, user_msg_id INTEGER, utworzony_at REAL,
               zakonczony_at REAL, dopisany_do TEXT, wpis_id TEXT);
             INSERT INTO wpisy (id, klucz) VALUES ('a', 'klucz-0001');
             INSERT INTO przebiegi (id, agent, stan, utworzony_at, wpis_id) VALUES ('p', 'jarvo-hacker', 'pracuje', 5, 'a');",
        )
        .unwrap();
        let praca = || p.a.brief_z_dnia("2026-12-24").unwrap().unwrap()["odpowiedzi"][0]["praca"]["stan"].clone();
        p.a.zapisz_prace().unwrap();
        assert_eq!(praca(), "pracuje");
        db.execute("UPDATE przebiegi SET stan = 'blad'", []).unwrap();
        p.a.zapisz_prace().unwrap();
        db.execute("DELETE FROM przebiegi", []).unwrap();
        assert_eq!(praca(), "blad", "wynik zostaje, choć rozmowy już go nie mają");
        o(&p, 80.0);
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        assert_eq!(b["ekrany"][0]["karty"][0]["tytul"]["pl"], "Konkurs OOBE");
        let odp = &b["odpowiedzi"][0];
        assert_eq!(
            (&odp["sprawa"], &odp["pytanie"]["pl"], &odp["odp"], &odp["at"]),
            (&json!(id), &json!(PYTANIE), &json!("tak"), &json!(t + 100.0))
        );
    }

    #[test]
    fn cofnieta_odpowiedz_znika_z_briefu() {
        let (p, _) = z_karta();
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        p.odpowiedz(id, 0, "nie", Value::Null);
        let ile = || {
            let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
            b["odpowiedzi"].as_array().unwrap().len()
        };
        assert_eq!(ile(), 1);
        p.a.zmien_sprawe(id, super::super::Akcja::Przywroc).unwrap();
        assert_eq!(ile(), 0);
    }

    #[test]
    fn przejscie_dalej_znaczy_przeczytane_ale_pytanie_i_awaria_czekaja() {
        let (p, t) = z_karta();
        for (id, rodzaj) in [(50, "gotowe"), (51, "wiedz"), (52, "zepsute")] {
            p.zapisz(&wiadomosc(id, rodzaj, t));
        }
        let wierzch = || {
            let l = p.lista();
            let mut r: Vec<String> = l["wierzch"]
                .as_array()
                .unwrap()
                .iter()
                .map(|k| k["rodzaj"].as_str().unwrap().to_owned())
                .collect();
            r.sort();
            r
        };
        p.a.krok_briefu(None, 0, false).unwrap();
        assert_eq!(
            wierzch(),
            ["decyzja", "gotowe", "wiedz", "zepsute"],
            "na ekranie, jeszcze nie minięte"
        );
        p.a.krok_briefu(None, 1, false).unwrap();
        assert_eq!(wierzch(), ["decyzja", "zepsute"]);
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        assert_eq!(
            b["ekrany"][0]["karty"].as_array().unwrap().len(),
            4,
            "w briefie zostają"
        );
    }

    #[test]
    fn brief_sprzed_tabeli_staje_sie_jej_pierwszym_wierszem() {
        let (p, t) = z_karta();
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        let plik = p.kat.path().join("raporty.db");
        let db = Connection::open(&plik).unwrap();
        db.execute_batch("DROP TABLE briefy; DROP TABLE briefy_odpowiedzi;")
            .unwrap();
        let stary = json!({"dzien": "2026-12-24", "od": t, "krok": 0, "koniec": null, "cisi": ["jarvo-trader"],
            "ekrany": [{"profil": "jarvo-hacker", "karty": [id], "niepewne": [{"ts": t - 60.0, "tekst": "Kit: zatwierdzić?"},
                {"ts": t - 60.0, "tekst": "OOBE: zasilić portfel agenta kwotą 20 USDC?"}]}], "glowny": null});
        zapisz_stan(&db, "brief", &stary).unwrap();
        for _ in 0..2 {
            let a = Archiwum::z_parametrami(p.kat.path().to_path_buf(), plik.clone(), str::to_owned, move || {
                t + 90_000.0
            });
            assert_eq!(a.aktualizacje().unwrap()["brief"]["dzien"], "2026-12-24");
            let b = &a.brief_z_dnia("2026-12-24").unwrap().unwrap();
            assert_eq!(
                (&b["dzien"], &b["krok"], b["koniec"].is_null()),
                (&json!("2026-12-24"), &json!(0), true)
            );
            assert_eq!(b["ekrany"][0]["karty"][0]["pytania"][0]["pl"], PYTANIE);
            assert_eq!(b["ekrany"][0]["raporty"][0]["id"], "w1");
            assert_eq!(b["brakuje"], json!([]), "najstarszy zapis nie miał tego pola");
            let niepewne = b["ekrany"][0]["niepewne"].as_array().unwrap();
            assert_eq!(
                niepewne.iter().map(|n| &n["tekst"]).collect::<Vec<_>>(),
                ["Kit: zatwierdzić?"],
                "schodzi tylko pytanie, które ma kartę"
            );
            assert_eq!(
                (&b["cisi"][0]["profil"], &b["odpowiedzi"][0]["odp"]),
                (&json!("jarvo-trader"), &json!("tak"))
            );
            assert!(stan(&db, "brief").unwrap().is_none());
        }
    }

    #[test]
    fn rano_przed_briefem_wczorajsze_karty_stoja_na_liscie_i_w_liczniku() {
        let p = Proba::nowa();
        let t = o(&p, 8.1);
        p.wpis("w0", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        let t = o(&p, 10.0);
        p.wpis(
            "w1",
            t - 60.0,
            "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
            false,
        );
        p.a.redaguj(t, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
        let widac = || {
            let l = p.lista();
            (
                l["wierzch"].as_array().unwrap().len(),
                l["na_rano"].clone(),
                p.nieprzeczytane(),
            )
        };
        assert_eq!(widac(), (0, json!(1), 0), "dziś czeka na jutrzejszy brief");
        o(&p, 31.0);
        assert_eq!(widac(), (1, json!(0), 1), "o 7:00 następnego dnia");
        o(&p, 32.2);
        assert_eq!(widac(), (1, json!(0), 1), "brief gotowy, ale nierozpoczęty");
    }

    #[test]
    fn karta_po_briefie_czeka_do_rana_chyba_ze_pilna() {
        let t = granice_dnia(TERAZ).0 + 12.0 * 3600.0;
        let s = |rodzaj: &str, termin: Option<f64>| Sprawa {
            id: 1,
            stan: Stan::Otwarta,
            od: t,
            zmieniona: t,
            odlozona_do: None,
            karta: Karta {
                rodzaj: rodzaj.to_owned(),
                pytania: vec![red::Pytanie {
                    termin,
                    ..red::Pytanie::default()
                }],
                ..Karta::default()
            },
        };
        let od = t - 3600.0;
        assert!(do_rana(&s("decyzja", None), od, t));
        assert!(do_rana(&s("decyzja", Some(t + 30.0 * 3600.0)), od, t));
        assert!(!do_rana(&s("decyzja", Some(t + 6.0 * 3600.0)), od, t));
        assert!(!do_rana(&s("zepsute", None), od, t));
        assert!(!do_rana(&s("decyzja", None), t + 1.0, t), "była już w briefie");
    }

    /// Tytuły kart na ekranach briefu.
    fn tytuly(b: &Value) -> Vec<String> {
        let ekrany = b["ekrany"].as_array().unwrap().iter();
        ekrany
            .flat_map(|e| e["karty"].as_array().unwrap())
            .map(|k| k["tytul"]["pl"].as_str().unwrap().to_owned())
            .collect()
    }

    /// Recenzent 26.12: „pytania bez przycisków” i „brief pyta o sprawy, które agenci już rozstrzygnęli”.
    #[test]
    fn otwarte_pytanie_z_raportu_jest_karta_a_rozstrzygniete_ma_wynik() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let raport = "SEDNO: dwa konkursy.\n\nDo decyzji:\n1. Terminal 3 (submisja 16:59): budujemy dziś agenta czy odpuszczamy?\n\
            2. FrontierOR Challenge (rejestracja do 30.12): zarejestrować w turze z przeglądarką?\n3. Nic więcej.\n\nOdpowiedz np. „1 tak”.";
        p.wpis("w1", t - 60.0, raport, false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        {
            let mut wewn = p.a.blokada();
            let db = p.a.baza(&mut wewn.db).unwrap();
            db.execute(
                "INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz, wyslane) VALUES \
                 ('jarvo-hacker', 'Czy Hacker ma zarejestrować się w FrontierOR?', 'Zapisujemy się.', ?1, 'akt-1', ?1)",
                [t - 30.0],
            )
            .unwrap();
        }
        let l = p.lista();
        let b = &l["brief"];
        assert_eq!(tytuly(b), ["Terminal 3 (submisja 16:59)"]);
        let k = &l["wierzch"][0];
        assert_eq!(
            (&k["rodzaj"], &k["pytania"][0]["odp"]),
            (&json!("decyzja"), &Value::Null),
            "czeka też na liście"
        );
        let r = &b["ekrany"][0]["raporty"][0];
        assert_eq!(r["tekst"], "SEDNO: dwa konkursy.", "pytania stoją osobno");
        let stany: Vec<&str> = r["pytania"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["stan"].as_str().unwrap())
            .collect();
        assert_eq!(stany, ["karta", "otwarte", "notatka"], "agent dopiero zaczyna");
        assert_eq!(
            (&r["pytania"][0]["sprawa"], &r["pytania"][1]["zasada"]),
            (&k["id"], &json!("Zapisujemy się."))
        );
        assert_eq!(
            p.lista()["wierzch"].as_array().unwrap().len(),
            1,
            "drugi odczyt nie dokłada karty"
        );
        p.odpowiedz(k["id"].as_i64().unwrap(), 0, "nie", Value::Null);
        let b = p.lista()["brief"].clone();
        assert_eq!(b["odpowiedzi"][0]["odp"], "nie");
        assert_eq!(
            tytuly(&b).len(),
            1,
            "odpowiedziane zostaje w briefie i nie wraca jako nowe"
        );
    }

    #[test]
    fn pytanie_po_terminie_nie_staje_sie_karta_a_otwarte_nie_wraca_drugi_raz() {
        let p = Proba::nowa();
        let t = o(&p, 8.8);
        p.wpis("w1", t, "Do decyzji:\n1. OOBE (submisja 23:59 CET): fundujemy portfel agenta Steve Capital czy odpuszczamy?\n2. Terminal 3 (submission by 5pm): do we build the agent or drop the contest?\n3. Fireworks: kto ma przejść test na stronie i kliknąć formularz?", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        o(&p, 32.5);
        let b = p.lista()["brief"].clone();
        assert_eq!(tytuly(&b), ["Fireworks"]);
        assert_eq!(b["ekrany"][0]["raporty"][0]["pytania"][0]["stan"], "termin");
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        let t = o(&p, 56.5);
        p.wpis(
            "w2",
            t - 60.0,
            "Do decyzji:\n1. Fireworks: kto ma dziś przejść test na stronie i kliknąć formularz?",
            false,
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert_eq!(
            tytuly(&p.lista()["brief"]),
            ["Fireworks"],
            "to samo pytanie, ta sama karta"
        );
    }

    #[test]
    fn raport_z_rozpoczetego_briefu_nie_wraca_nastepnego_dnia() {
        let p = Proba::nowa();
        let t = o(&p, 8.8);
        p.wpis("w1", t, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        o(&p, 9.0);
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        // o 8:30 raport z 8:48 ma mniej niż dobę
        let t = o(&p, 32.5);
        p.wpis_zrodla("w2", "jarvo-web", "przeglad", t - 60.0, "Strona działa.");
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let b = p.lista()["brief"].clone();
        let raporty = |co: &str| -> Vec<Value> {
            let ekrany = b[co].as_array().unwrap().iter();
            ekrany
                .flat_map(|e| e["raporty"].as_array().unwrap())
                .map(|r| r["id"].clone())
                .collect()
        };
        assert_eq!(b["dzien"], "2026-12-25");
        assert_eq!([raporty("ekrany"), raporty("cisi")].concat(), ["w2"]);
    }

    #[test]
    fn kazde_skonczone_zadanie_dostaje_karte_na_swoje_pytanie() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        for (id, ts, pytanie) in [
            ("k1", t - 120.0, "Strona Tradera: opublikować pod nową domeną?"),
            ("k2", t - 60.0, "Film o Qwen4: wysłać do redakcji Antyweb?"),
        ] {
            let tekst = format!("Skończone zadanie: praca\n\nGotowe.\n\nDo decyzji:\n1. {pytanie}");
            p.wpis_zrodla(id, "jarvo-studio", "karta", ts, &tekst);
        }
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let mut karty = tytuly(&p.lista()["brief"]);
        karty.sort();
        assert_eq!(karty, ["Film o Qwen4", "Strona Tradera"]);
    }

    /// Panel pyta o listę po każdym sygnale: odczyt niczego nie układa, a raporty przychodzą dopiero z otwartym briefem.
    #[test]
    fn odczyt_listy_nie_uklada_briefu_i_nie_niesie_raportow() {
        let (p, t) = z_karta();
        p.wpis("w0", t - 7200.0, "Wszystko działa.", false);
        assert_eq!(p.a.aktualizacje().unwrap()["brief"], Value::Null);
        assert!(
            p.a.brief_z_dnia("2026-12-24").unwrap().is_none(),
            "odczyt go nie zapisał"
        );
        assert!(p.a.zapisz_brief().unwrap());
        let b = p.a.aktualizacje().unwrap()["brief"].clone();
        assert_eq!(b["ekrany"][0]["karty"][0]["pytania"][0]["pl"], PYTANIE);
        assert!(!b.to_string().contains("raporty") && b.get("glowny").is_none(), "{b}");
        let caly = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        assert_eq!(caly["ekrany"][0]["raporty"][0]["tekst"], OOBE);
    }

    #[test]
    fn przepisana_karta_z_pytania_nie_dostaje_blizniaczki() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let pytanie = "Do decyzji:\n1. Fireworks: kto ma przejść test na stronie i kliknąć formularz?";
        p.wpis("w1", t - 60.0, pytanie, false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        // redaktor powiedział to po swojemu, bez żadnego słowa z raportu
        let mut s = p.sprawa(id);
        let nowe = |t: &str| red::Tekst {
            pl: t.to_owned(),
            en: t.to_owned(),
        };
        s.karta.tytul = nowe("Zapis na konkurs");
        s.karta.zdania.clear();
        s.karta.pytania[0].t = nowe("Dasz radę zrobić captchę dziś wieczorem?");
        p.zapisz(&s);
        let l = p.lista();
        assert_eq!(l["wierzch"].as_array().unwrap().len(), 1);
        let q = &l["brief"]["ekrany"][0]["raporty"][0]["pytania"][0];
        assert_eq!(
            (&q["stan"], &q["sprawa"], &q["pytanie"]["pl"]),
            (
                &json!("karta"),
                &json!(id),
                &json!("Dasz radę zrobić captchę dziś wieczorem?")
            )
        );
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        let t = o(&p, 32.5);
        p.wpis("w2", t - 60.0, pytanie, false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert_eq!(
            tytuly(&p.lista()["brief"]),
            ["Zapis na konkurs"],
            "nowy raport z tym samym pytaniem też nie"
        );
    }

    #[test]
    fn wyslana_odpowiedz_zostaje_w_archiwum_gdy_karta_pyta_znowu() {
        let (p, t) = z_karta();
        p.lista();
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        let id = p.lista()["wierzch"][0]["id"].as_i64().unwrap();
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        // karta wraca po dniach z tym samym pytaniem, już bez odpowiedzi
        let mut s = p.sprawa(id);
        (s.stan, s.karta.pytania[0].odp, s.karta.pytania[0].odp_at) = (Stan::Otwarta, None, None);
        s.karta.praca.clear();
        p.zapisz(&s);
        p.czas(t + 90_000.0);
        p.a.zmien_sprawe(id, super::super::Akcja::Odloz(None)).unwrap();
        let odp = || p.a.brief_z_dnia("2026-12-24").unwrap().unwrap()["odpowiedzi"][0]["odp"].clone();
        assert_eq!(odp(), "tak");
    }

    #[test]
    fn migawka_z_pierwszych_briefow_bez_zrodel_dalej_pasuje_do_pytania() {
        let (p, _) = z_karta();
        p.wpis_zrodla(
            "w9",
            "jarvo-hacker",
            "inna",
            o(&p, 9.0) - 60.0,
            "Do decyzji:\n1. OOBE: zasilić portfel agenta kwotą 20 USDC?",
        );
        p.lista();
        let db = Connection::open(p.kat.path().join("raporty.db")).unwrap();
        db.execute(
            "UPDATE briefy SET ekrany = json_remove(ekrany, '$[0].karty[0].zrodla')",
            [],
        )
        .unwrap();
        db.execute("UPDATE sprawy SET karta = json_set(karta, '$.tytul.pl', 'X', '$.pytania', json('[]'), '$.zdania', json('[]'))", []).unwrap();
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        let raporty = b["ekrany"][0]["raporty"].as_array().unwrap();
        let r = raporty.iter().find(|r| r["id"] == "w9").unwrap();
        assert_eq!(
            (&r["pytania"][0]["stan"], &r["pytania"][0]["pytanie"]["pl"]),
            (&json!("karta"), &json!(PYTANIE))
        );
    }

    /// Polecenie do agenta z odpowiedzią, którą na nie dał.
    fn polecenie(p: &Proba, klucz: &str, profil: &str, pytania: &[&str], at: f64, wynik: &str) {
        let mut wewn = p.a.blokada();
        let db = p.a.baza(&mut wewn.db).unwrap();
        for q in pytania {
            db.execute(
                "INSERT INTO zlecenia (profil, pytanie, zasada, at, klucz, wyslane) VALUES (?, ?, 'Robisz sam.', ?, ?, ?)",
                params![profil, q, at, klucz, at],
            )
            .unwrap();
        }
        db.execute(
            "INSERT INTO prace (klucz, stan) VALUES (?, ?)",
            params![
                klucz,
                json!({"stan": "gotowe", "kto": profil, "od": at, "do": at + 60.0, "wynik": wynik}).to_string()
            ],
        )
        .unwrap();
    }

    const AI4LIFE: &str = "AI4Life: wypełniłem formularz, ale wysłanie zatrzymała reCAPTCHA, termin 26.12 17:59.\n\n\
        To jedyny krok, który wymaga Twojego kliknięcia.";

    #[test]
    fn stara_sprawa_nie_zaslania_nowego_kroku_wlasciciela() {
        for (rodzaj, profil, kiedy, nowa) in [
            ("gotowe", "jarvo-hacker", -3.0 * DZIEN_S, true),
            ("decyzja", "jarvo-hacker", -3.0 * DZIEN_S, true),
            ("wiedz", "jarvo-hacker", -30.0, true),
            ("decyzja", "jarvo-web", -30.0, true),
            ("decyzja", "jarvo-hacker", -30.0, false),
        ] {
            let p = Proba::nowa();
            let t = o(&p, 9.0);
            let q = "Czy wysłać formularz AI4Life?";
            let mut s = wiadomosc(1, rodzaj, t + kiedy);
            s.karta.profil = profil.into();
            s.karta.tytul.pl = "Wysyłka formularza AI4Life".into();
            if rodzaj == "decyzja" {
                s.karta.pytania.push(red::Pytanie {
                    t: Tekst {
                        pl: q.into(),
                        en: "Submit AI4Life?".into(),
                    },
                    odp: Some("tak".into()),
                    ..Default::default()
                });
            }
            s.stan = Stan::Zalatwiona;
            p.zapisz(&s);
            polecenie(
                &p,
                "akt-1",
                "jarvo-hacker",
                &[q],
                t - 600.0,
                "WYNIK 1: czeka na właściciela | kliknij obrazki | 2026-12-27 16:59",
            );
            assert_eq!(p.a.karty_z_wynikow().unwrap(), nowa, "{rodzaj} {profil} {kiedy}");
            if nowa {
                let k = &p.grupa("wierzch")[0];
                assert_eq!(k["rodzaj"], "decyzja");
                p.odpowiedz(k["id"].as_i64().unwrap(), 0, "nie", json!("karta-0001"));
                assert!(!p.a.karty_z_wynikow().unwrap());
            }
        }
    }

    #[test]
    fn drugie_pytanie_wraca_gdy_zbliza_sie_jego_termin() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy zrobić plan AI4Life?", "Czy wysłać plan AI4Life?"],
            t - 600.0,
            "AI4Life: dwa kroki.\nWYNIK 1: czeka na właściciela | potwierdź konto | 2026-12-29 12:00\n\
             WYNIK 2: czeka na właściciela | kliknij obrazki | 2027-01-01 08:00",
        );
        assert!(p.a.karty_z_wynikow().unwrap());
        assert_eq!(p.sprawa(1).karta.pytania.len(), 1);
        assert!(!p.a.karty_z_wynikow().unwrap());
        o(&p, 57.0);
        assert!(p.a.karty_z_wynikow().unwrap());
        let karty = p.grupa("wierzch");
        let pytania = karty.iter().flat_map(|k| k["pytania"].as_array().unwrap());
        assert_eq!(pytania.count(), 2);
        assert!(!p.a.karty_z_wynikow().unwrap());
    }

    #[test]
    fn sprawa_ktorej_agent_nie_skonczyl_wraca_jako_karta_z_terminem() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "SEDNO: jeden konkurs, nic nie stoi zablokowane.\n\nDo decyzji:\n1. AI4Life: robimy plan czy odpuszczamy?",
            false,
        );
        p.wpis_zrodla(
            "g",
            "jarvo",
            GLOWNY,
            t - 300.0,
            "SEDNO: Zamknęliśmy 5 zadań i nic nie stoi zablokowane.",
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy Hacker ma zrobić plan do AI4Life?"],
            t - 600.0,
            AI4LIFE,
        );
        assert!(p.a.karty_z_wynikow().unwrap());
        assert!(!p.a.karty_z_wynikow().unwrap(), "drugi obieg nie dokłada karty");
        let l = p.lista();
        let k = &l["wierzch"][0];
        assert_eq!(
            (&k["rodzaj"], &k["tytul"]["pl"]),
            (&json!("decyzja"), &json!("AI4Life: jeszcze nieskończone"))
        );
        assert_eq!(
            k["pytania"][0]["termin"],
            json!(granice_dnia(t).1 + DZIEN_S + 17.0 * 3600.0 + 59.0 * 60.0)
        );
        assert_eq!(
            (&l["zlecone"][0]["los"]["stan"], &l["zlecone"][0]["praca"]["stan"]),
            (&json!("wlasciciel"), &json!("gotowe"))
        );
        let b = &l["brief"];
        assert_eq!(
            (&b["ekrany"][0]["profil"], b["cisi"].as_array().unwrap().len()),
            (&json!("jarvo-hacker"), 0),
            "nie „nic ważnego”"
        );
        let q = &b["ekrany"][0]["raporty"][0]["pytania"][0];
        assert_eq!(
            (&q["stan"], &q["los"]["stan"], &q["sprawa"]),
            (&json!("karta"), &Value::Null, &k["id"]),
            "ma przyciski karty"
        );
        assert_eq!(
            (&b["glowny"]["zdania"], &b["glowny"]["mimo_to_czeka"]),
            (&json!([]), &json!(true))
        );
        // nowsza odpowiedź zamyka sprawę, więc karta schodzi, a brief, który już ją miał, mówi, co wyszło
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        polecenie(
            &p,
            "akt-2",
            "jarvo-hacker",
            &["Czy Hacker ma wysłać plan AI4Life?"],
            t - 100.0,
            "Wysłane.\nWYNIK 1: zrobione",
        );
        assert!(p.a.karty_z_wynikow().unwrap());
        assert!(p.grupa("wierzch").is_empty());
        let b = p.lista()["brief"].clone();
        let r = b["cisi"]
            .as_array()
            .unwrap()
            .iter()
            .chain(b["ekrany"].as_array().unwrap())
            .find(|e| e["profil"] == "jarvo-hacker");
        assert_eq!(r.unwrap()["raporty"][0]["pytania"][0]["stan"], "agent");
    }

    #[test]
    fn zamkniecie_polecenia_nie_zdejmuje_pytania_o_platnosc() {
        for wspolna in [false, true] {
            let p = Proba::nowa();
            let t = o(&p, 9.0);
            polecenie(
                &p,
                "akt-1",
                "jarvo-hacker",
                &["Czy Hacker ma zrobić plan AI4Life?"],
                t - 600.0,
                "WYNIK 1: czeka na właściciela | kliknij obrazki",
            );
            assert!(p.a.karty_z_wynikow().unwrap());
            let mut s = p.sprawa(1);
            assert!(
                !super::super::tylko_pytania_redaktora(&s),
                "karta z otwartym krokiem polecenia"
            );
            if wspolna {
                // Już scalona karta ze starszej wersji panelu.
                s.karta.pytania.push(red::Pytanie {
                    t: Tekst {
                        pl: "Zasilić portfel agenta 20 USDC?".into(),
                        en: "Fund the wallet with 20 USDC?".into(),
                    },
                    powod: "platnosc".into(),
                    od: t,
                    ..Default::default()
                });
                p.zapisz(&s);
            } else {
                p.wpis(
                    "w1",
                    t,
                    "OOBE: zasilić portfel agenta kwotą 20 USDC? Bez portfela nie startujemy. Do startu potrzeba 20 USDC.",
                    false,
                );
                p.a.redaguj(t, false, &mut model(decyzja(Value::Null, "W1"))).unwrap();
            }
            polecenie(
                &p,
                "akt-2",
                "jarvo-hacker",
                &["Czy Hacker ma wysłać plan AI4Life?"],
                t - 100.0,
                "WYNIK 1: zrobione",
            );
            assert!(p.a.karty_z_wynikow().unwrap());
            assert!(!p.a.karty_z_wynikow().unwrap());
            let lista = p.grupa("wierzch");
            assert_eq!(lista.len(), 1, "wspólna: {wspolna}");
            let id = lista[0]["id"].as_i64().unwrap();
            let pytania = p.sprawa(id).karta.pytania;
            assert_eq!(pytania.len(), 1);
            assert!(pytania[0].t.pl.contains("20 USDC") && pytania[0].odp.is_none());
            // Neon 318.9: po zdjęciu kroku redaktor znowu widzi kartę, więc nie założy drugiej o tej samej płatności
            assert!(super::super::tylko_pytania_redaktora(&p.sprawa(id)));
            p.odpowiedz(id, 0, "nie", json!("karta-0001"));
            assert_eq!(p.sprawa(id).karta.pytania[0].odp.as_deref(), Some("nie"));
        }
    }

    #[test]
    fn sedzia_nie_zdejmuje_sprawy_ktorej_agent_nie_skonczyl() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. AI4Life: robimy plan czy odpuszczamy?",
            false,
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy Hacker ma zrobić plan do AI4Life?"],
            t - 600.0,
            AI4LIFE,
        );
        assert!(p.a.karty_z_wynikow().unwrap());
        p.wpis_zrodla(
            "w2",
            "jarvo-web",
            "przeglad",
            t,
            "Strona działa, a sprzedaż wzrosła do 5 zamówień.",
        );
        let mut pytan = 0;
        let mut m = |_: &str, _: &str| {
            pytan += 1;
            Ok(r#"{"karty":[]}"#.to_owned())
        };
        p.a.redaguj(t + 60.0, false, &mut m).unwrap();
        assert_eq!((pytan, p.grupa("wierzch").len()), (1, 1), "sędzia o nią nie pyta");
    }

    /// Na żywo 26.12: przeniesiony brief z 25.12 dostał karty i raport z następnego dnia.
    #[test]
    fn brief_ma_tylko_to_co_istnialo_gdy_powstal() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis("w1", t - 60.0, "Wszystko działa.", false);
        p.wpis("w2", t + 80_000.0, "Raport z następnego dnia.", false);
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let zd = |pl: &str, z: &str| json!({"pl": pl, "en": pl, "z": [z]});
        let karta = |id: i64, zdania: Value, pytania: Value| {
            json!({"id": id, "od": t, "zmieniona": t, "rodzaj": "decyzja", "profil": "jarvo-hacker",
            "tytul": {"pl": "K", "en": "K"}, "link": null, "zdania": zdania, "pytania": pytania, "zrodla": ["w1", "w2"]})
        };
        let ekrany = json!([{"profil": "jarvo-hacker", "niepewne": [], "raporty": ["w2", "w1"], "karty": [
            karta(1, json!([zd("dawne", "w1"), zd("jutrzejsze", "w2")]), json!([zd("Dawne?", "w1"), zd("Jutrzejsze?", "w2")])),
            karta(2, json!([zd("jutrzejsze", "w2")]), json!([]))]}]);
        let db = Connection::open(p.kat.path().join("raporty.db")).unwrap();
        db.execute("UPDATE briefy SET ekrany = ?", [ekrany.to_string()])
            .unwrap();
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        let e = &b["ekrany"][0];
        assert_eq!(
            (e["raporty"].as_array().unwrap().len(), &e["raporty"][0]["id"]),
            (1, &json!("w1"))
        );
        assert_eq!(e["karty"].as_array().unwrap().len(), 1, "z drugiej nic nie zostało");
        let k = &e["karty"][0];
        assert_eq!(
            (
                k["zdania"].as_array().unwrap().len(),
                &k["pytania"][0]["pl"],
                &k["zrodla"]
            ),
            (1, &json!("Dawne?"), &json!(["w1"]))
        );
        assert_eq!(
            p.a.aktualizacje().unwrap()["brief"]["ekrany"][0]["karty"][0]["pytania"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn pytanie_zamkniete_gdzie_indziej_ma_wynik_a_polecenie_stoi_raz() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. Brand kit Zoltara: zatwierdzić jako wiążący?\n2. Zoo Winter: budujemy w święta?",
            false,
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &[
                "Czy zatwierdzić brand kit Zoltara?",
                "Czy budować Zoo Winter w święta?",
                "Czy zapisać się na Sarvam?",
            ],
            t - 600.0,
            "Zoo Winter: zrobione, projekt oddany.\n\nSarvam: zapisałem nas.",
        );
        let mut s = wiadomosc(70, "gotowe", t);
        s.stan = Stan::Zalatwiona;
        s.zmieniona = t + 90_000.0;
        s.karta.tytul.pl = "Brand kit Zoltara zatwierdzony".to_owned();
        s.karta.zdania = vec![red::Zdanie {
            t: Tekst {
                pl: "Jarvo zatwierdził brand kit Zoltara.".to_owned(),
                en: String::new(),
            },
            z: Vec::new(),
        }];
        p.zapisz(&s);
        p.lista();
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        p.czas(t + 100_000.0);
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        let r = b["cisi"]
            .as_array()
            .unwrap()
            .iter()
            .chain(b["ekrany"].as_array().unwrap())
            .next()
            .unwrap()["raporty"][0]
            .clone();
        let (kit, zoo) = (&r["pytania"][0], &r["pytania"][1]);
        assert_eq!(
            (&kit["stan"], &kit["at"], &kit["wynik"]["pl"]),
            (
                &json!("zamkniete"),
                &json!(t + 90_000.0),
                &json!("Jarvo zatwierdził brand kit Zoltara.")
            )
        );
        assert_eq!((&zoo["stan"], &zoo["klucz"]), (&json!("agent"), &json!("akt-1")));
        assert!(kit.get("powtorka").is_none());
        for pole in ["klucz", "praca", "los", "zasada"] {
            assert!(
                kit.get(pole).is_none(),
                "o kicie mówi karta, a nie odpowiedź o czym innym: {pole}"
            );
        }
        assert_eq!(
            (&zoo["praca"]["wynik"], &b["sami"][0]["praca"]["wynik"]),
            (
                &json!("Zoo Winter: zrobione, projekt oddany.\n\nSarvam: zapisałem nas."),
                &json!("")
            ),
            "odpowiedź na trzy pytania stoi raz, przy tym, o którym mówi"
        );
        let sami: Vec<&Value> = b["sami"].as_array().unwrap().iter().map(|z| &z["pytanie"]).collect();
        assert_eq!(
            sami,
            ["Czy zapisać się na Sarvam?"],
            "bez tych, które stoją przy raporcie"
        );
    }

    /// Dwa pytania z jednego polecenia o AI4Life dostawały dwie karty z tym samym tytułem.
    #[test]
    fn dwa_pytania_o_jedna_sprawe_maja_jedna_karte_ktora_schodzi_po_obu() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let pytania = [
            "Czy Hacker ma zrobić plan do AI4Life?",
            "Czy Hacker ma założyć konto Vecura do AI4Life?",
        ];
        polecenie(&p, "akt-1", "jarvo-hacker", &pytania, t - 600.0, AI4LIFE);
        assert!(p.a.karty_z_wynikow().unwrap());
        assert!(!p.a.karty_z_wynikow().unwrap(), "drugi obieg nic nie zmienia");
        assert_eq!(p.grupa("wierzch").len(), 1);
        let odpisal = |wynik: &str| {
            let db = Connection::open(p.kat.path().join("raporty.db")).unwrap();
            let praca = json!({"stan": "gotowe", "kto": "jarvo-hacker", "od": t, "do": t, "wynik": wynik});
            db.execute("UPDATE prace SET stan = ?", [praca.to_string()]).unwrap();
        };
        odpisal("WYNIK 1: zrobione\nWYNIK 2: czeka na właściciela | potwierdź konto");
        assert!(!p.a.karty_z_wynikow().unwrap());
        assert_eq!(p.grupa("wierzch").len(), 1, "drugie pytanie dalej czeka");
        odpisal("WYNIK 1: zrobione\nWYNIK 2: odpuszczone");
        assert!(p.a.karty_z_wynikow().unwrap());
        assert!(p.grupa("wierzch").is_empty());
    }

    #[test]
    fn dwa_rozne_kroki_wlasciciela_maja_osobne_przyciski() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        // raport pyta tylko o wysyłkę, więc źródło i adres ma ostatnie z pytań
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. AI4Life: ponowić wysyłkę (https://ai4life.org/x)?",
            false,
        );
        let pytania = [
            "Czy zatwierdzić plan AI4Life?",
            "Czy potwierdzić konto Vecura do AI4Life?",
            "Czy ponowić wysyłkę AI4Life?",
        ];
        let wynik = "AI4Life: zrobiłem, co się dało.\n\nWYNIK 1: nie udało się | formularz odrzucił plan\n\
            WYNIK 2: czeka na właściciela | potwierdź konto w mailu | 2026-12-26 12:00\n\
            WYNIK 3: czeka na właściciela | kliknij obrazki.";
        polecenie(&p, "akt-1", "jarvo-hacker", &pytania, t - 600.0, wynik);
        assert!(p.a.karty_z_wynikow().unwrap());
        let l = p.grupa("wierzch");
        assert_eq!((l.len(), &l[0]["rodzaj"]), (1, &json!("decyzja")));
        let k = p.sprawa(l[0]["id"].as_i64().unwrap()).karta;
        let kroki: Vec<(&str, bool)> = k
            .pytania
            .iter()
            .map(|q| (q.t.pl.as_str(), q.termin.is_some()))
            .collect();
        assert_eq!(
            kroki,
            [
                ("AI4Life: potwierdź konto w mailu. Zrobisz to sam?", true),
                ("AI4Life: kliknij obrazki. Zrobisz to sam?", false)
            ]
        );
        assert!(k.pytania[1].t.en.ends_with("Will you do it yourself?"));
        let zdania: Vec<&str> = k.zdania.iter().map(|z| z.t.pl.as_str()).collect();
        assert_eq!(
            (zdania, k.zrodla, k.link.as_deref()),
            (
                vec!["formularz odrzucił plan"],
                vec!["w1".to_owned()],
                Some("https://ai4life.org/x")
            )
        );
        p.odpowiedz(l[0]["id"].as_i64().unwrap(), 0, "tak", json!("karta-0001"));
        let k = p.sprawa(l[0]["id"].as_i64().unwrap()).karta;
        assert_eq!(
            (k.pytania[0].odp.is_some(), k.pytania[1].odp.is_some()),
            (true, false),
            "drugi krok dalej czeka"
        );
    }

    #[test]
    fn karta_z_odpowiedzi_nie_bierze_zrodla_z_raportu_o_czym_innym() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. Sarvam: zapisać nas (https://sarvam.ai)?",
            false,
        );
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy Hacker ma zrobić plan do AI4Life?"],
            t - 600.0,
            AI4LIFE,
        );
        assert!(p.a.karty_z_wynikow().unwrap());
        let (s, _) = sprawy(&Connection::open(p.kat.path().join("raporty.db")).unwrap(), 0.0)
            .unwrap()
            .remove(0);
        assert_eq!((s.karta.zrodla, s.karta.link), (Vec::new(), None));
    }

    /// Pytanie stoi na karcie właściciela, a obok poszło polecenie do agenta: wynik agenta znikał z briefu.
    #[test]
    fn polecenie_do_pytania_z_wlasna_karta_zostaje_w_briefie() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. Sarvam: zapisać nas na konkurs?",
            false,
        );
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let stoi = &p.lista()["brief"]["ekrany"][0]["raporty"][0]["pytania"][0];
        assert_eq!(stoi["stan"], "karta");
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy zapisać nas na konkurs Sarvam?"],
            t - 600.0,
            "Sarvam: zapisałem nas.",
        );
        let b = p.lista()["brief"].clone();
        assert_eq!(b["ekrany"][0]["raporty"][0]["pytania"][0]["stan"], "karta");
        assert_eq!(
            (&b["sami"][0]["los"]["stan"], &b["sami"][0]["praca"]["wynik"]),
            (&json!("zamkniete"), &json!("Sarvam: zapisałem nas."))
        );
    }

    #[test]
    fn powtorka_to_pytanie_ze_starszego_raportu_a_nie_drugie_z_tego_samego() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let raport = "Do decyzji:\n1. AI4Life: zrobić plan?\n2. AI4Life: zrobić plan i konto?";
        p.wpis("w1", t - 90_000.0, raport, false);
        p.wpis("w2", t - 900.0, raport, false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy Hacker ma zrobić plan AI4Life?"],
            t - 600.0,
            "Plan AI4Life wysłany.",
        );
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let mut db = p.a.blokada();
        let db = p.a.baza(&mut db.db).unwrap();
        db.execute(
            "UPDATE briefy SET cisi = '[]', ekrany = ?",
            [json!([{"profil": "jarvo-hacker", "niepewne": [], "karty": [], "raporty": ["w2", "w1"]}]).to_string()],
        )
        .unwrap();
        let b =
            p.a.widok_briefu(db, Brief::z_bazy(db, "9999", false).unwrap().unwrap())
                .unwrap();
        let powtorki = |r: usize| [0, 1].map(|q| b["ekrany"][0]["raporty"][r]["pytania"][q]["powtorka"] == json!(true));
        assert_eq!((powtorki(0), powtorki(1)), ([false, false], [true, true]));
    }

    /// Odpowiedź bez wyniku ustępuje zamkniętej karcie razem ze wszystkim, co po niej zostało.
    #[test]
    fn zamkniete_karta_nie_ma_nic_po_poleceniu_a_wynik_stoi_raz_takze_w_dwoch_czesciach() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let raport = "Do decyzji:\n1. Brand kit Zoltara: zatwierdzić jako wiążący?\n2. Zoo Winter: budujemy?\n3. Sarvam: zapisać nas?";
        p.wpis("w1", t - 90_000.0, raport, false);
        p.wpis("w2", t - 900.0, raport, false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy zatwierdzić brand kit Zoltara?"],
            t - 700.0,
            "Dobra.",
        );
        let dwa = ["Czy budować Zoo Winter?", "Czy zapisać nas na Sarvam?"];
        polecenie(
            &p,
            "akt-2",
            "jarvo-hacker",
            &dwa,
            t - 600.0,
            "Odpisuję.\nWYNIK 1: zrobione\nWYNIK 2: w toku",
        );
        let mut s = wiadomosc(70, "gotowe", t);
        s.stan = Stan::Zalatwiona;
        s.karta.tytul.pl = "Brand kit Zoltara zatwierdzony".to_owned();
        p.zapisz(&s);
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let mut db = p.a.blokada();
        let db = p.a.baza(&mut db.db).unwrap();
        let ekrany = json!([{"profil": "jarvo-hacker", "niepewne": [], "karty": [], "raporty": ["w2", "w1"]}]);
        db.execute("UPDATE briefy SET cisi = '[]', ekrany = ?", [ekrany.to_string()])
            .unwrap();
        let b =
            p.a.widok_briefu(db, Brief::z_bazy(db, "9999", false).unwrap().unwrap())
                .unwrap();
        let pytania = |r: usize| b["ekrany"][0]["raporty"][r]["pytania"].as_array().unwrap().clone();
        for r in [0, 1] {
            let kit = &pytania(r)[0];
            assert_eq!(kit["stan"], "zamkniete");
            for pole in ["klucz", "praca", "los", "zasada", "sprawa", "powtorka"] {
                assert!(kit.get(pole).is_none(), "{pole}");
            }
        }
        let nowszy = pytania(0);
        assert_eq!(
            (&nowszy[1]["stan"], &nowszy[2]["stan"]),
            (&json!("agent"), &json!("otwarte"))
        );
        let wyniki = [0, 1]
            .into_iter()
            .flat_map(pytania)
            .filter(|q| q["praca"]["wynik"] == "Odpisuję.");
        assert_eq!(wyniki.count(), 1);
    }

    #[test]
    fn dopisek_ze_sprawy_czekaja_znika_po_odpowiedzi() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis(
            "w1",
            t - 900.0,
            "Do decyzji:\n1. Sarvam: zapisać nas na konkurs?",
            false,
        );
        p.wpis_zrodla("g", "jarvo", GLOWNY, t - 300.0, "SEDNO: nic nie stoi zablokowane.");
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert!(p.a.krok_briefu(None, 0, false).unwrap());
        let l = p.lista();
        assert_eq!(l["brief"]["glowny"]["mimo_to_czeka"], true);
        p.odpowiedz(l["wierzch"][0]["id"].as_i64().unwrap(), 0, "tak", json!("karta-0001"));
        assert_eq!(p.lista()["brief"]["glowny"].get("mimo_to_czeka"), None);
    }

    #[test]
    fn wpis_ze_skroconym_punktem_ma_pelna_tresc() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let zdanie = "Trader działa na rutynach i nie ma przydzielonego telefonu, a Jarodev i Translator stoją bez lejka i ze wstrzymaną rutyną";
        let raport = format!("SEDNO: flota stoi.\n\n• Agenci: {zdanie}.\n\nCzeka na Ciebie:\n1. Kit: zatwierdzić?");
        p.wpis_zrodla("g", "jarvo", GLOWNY, t - 60.0, &raport);
        let l = p.a.lista(None, None, None, 10).unwrap();
        let r = &l["raporty"][0];
        assert!(r["punkty"][0]["wartosc"].as_str().unwrap().ends_with('…'), "{r}");
        let tresc = r["szczegoly"].as_str().unwrap();
        assert!(
            tresc.contains(zdanie) && !tresc.contains("SEDNO") && !tresc.contains("Kit"),
            "{tresc}"
        );
    }

    #[test]
    fn brief_pokazuje_ostatni_wynik_raz_takze_po_zamrozeniu() {
        for (raport, pozniej) in [(false, false), (false, true), (true, false)] {
            let p = Proba::nowa();
            let t = o(&p, 9.0);
            let pierwsze = "Czy zrobić plan AI4Life?";
            let drugie = "Czy wysłać plan AI4Life?";
            let tekst = if raport {
                "Do decyzji:\n1. AI4Life: wysłać plan?"
            } else {
                "Dzisiaj bez pytań."
            };
            p.wpis("w1", t - 900.0, tekst, false);
            p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
            polecenie(
                &p,
                "akt-1",
                "jarvo-hacker",
                &[pierwsze],
                t - 600.0,
                "WYNIK 1: nie udało się | reCAPTCHA",
            );
            if pozniej {
                assert!(p.a.krok_briefu(None, 0, false).unwrap());
                o(&p, 33.0);
            }
            polecenie(
                &p,
                "akt-2",
                "jarvo-hacker",
                &[drugie],
                p.a.zegar() - 100.0,
                "Wysłane.\nWYNIK 1: zrobione",
            );
            if !pozniej {
                assert!(p.a.krok_briefu(None, 0, false).unwrap());
            }
            let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
            let sami = b["sami"].as_array().unwrap();
            if raport {
                assert!(sami.is_empty(), "{sami:?}");
                let r = b["cisi"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .chain(b["ekrany"].as_array().unwrap())
                    .next()
                    .unwrap();
                assert_eq!(r["raporty"][0]["pytania"][0]["los"]["stan"], "zamkniete");
            } else {
                assert_eq!(sami.len(), 1);
                let z = &sami[0];
                assert_eq!(z["pytanie"], if pozniej { pierwsze } else { drugie });
                assert_eq!(
                    (&z["klucz"], &z["los"]["stan"], &z["praca"]["wynik"]),
                    (&json!("akt-2"), &json!("zamkniete"), &json!("Wysłane."))
                );
            }
        }
    }

    #[test]
    fn lista_czyta_prace_w_toku_tylko_raz() {
        use super::super::OTWARCIA_ROZMOW;
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        let db = Connection::open(p.kat.path().join("rozmowy.db")).unwrap();
        db.execute_batch("CREATE TABLE rozmowcy(cel, nazwa, zaplecze);
            CREATE TABLE wpisy(id INTEGER PRIMARY KEY, klucz TEXT);
            CREATE TABLE przebiegi(id, agent, stan, sesja_id, user_msg_id, utworzony_at, zakonczony_at, dopisany_do, wpis_id);").unwrap();
        for i in 0..12 {
            let profil = format!("jarvo-agent{i}");
            let klucz = format!("akt-{i}");
            polecenie(&p, &klucz, &profil, &["Czy wysłać?"], t - 60.0, "");
            db.execute("INSERT INTO wpisy VALUES (?, ?)", params![i, klucz])
                .unwrap();
            db.execute(
                "INSERT INTO przebiegi VALUES (?, ?, 'pracuje', NULL, NULL, ?, NULL, NULL, ?)",
                params![i, profil, t, i],
            )
            .unwrap();
        }
        let raporty = Connection::open(p.kat.path().join("raporty.db")).unwrap();
        raporty.execute("DELETE FROM prace", []).unwrap();
        OTWARCIA_ROZMOW.set(0);
        let lista = p.a.zlecone_na_liste(&raporty, t).unwrap();
        let otwarcia = OTWARCIA_ROZMOW.get();
        assert_eq!(lista.as_array().unwrap().len(), 12);
        for z in lista.as_array().unwrap() {
            assert_eq!(z["praca"]["stan"], "pracuje");
            assert_eq!(z["praca"]["kto"], z["profil"]);
            assert_eq!(z["praca"]["wynik"], "");
            assert_eq!(z["los"]["stan"], "robi_dalej");
        }
        // Jeden odczyt imion i najwyżej jeden odczyt na polecenie.
        assert!(otwarcia <= 13, "{otwarcia}");
    }

    #[test]
    fn polecenia_na_liscie_ida_od_najnowszego() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        polecenie(&p, "akt-1", "jarvo-web", &["Czy A?"], t - 100.0, "Zrobione.");
        polecenie(&p, "akt-2", "jarvo-hacker", &["Czy B?"], t - 90_000.0, "Zrobione.");
        let l = p.lista();
        let kto: Vec<&Value> = l["zlecone"].as_array().unwrap().iter().map(|z| &z["pytanie"]).collect();
        assert_eq!(kto, ["Czy A?", "Czy B?"]);
        // lista pokazuje chwilę ułożenia, więc po niej idzie, choć starsze wyszło później
        let db = Connection::open(p.kat.path().join("raporty.db")).unwrap();
        db.execute("UPDATE zlecenia SET wyslane = ? WHERE klucz = 'akt-2'", [t - 10.0])
            .unwrap();
        assert_eq!(p.grupa("zlecone")[0]["pytanie"], "Czy A?");
        // ułożone ponad dobę temu już nie wyjdzie, więc trzy doby po ułożeniu wystarczą
        db.execute("UPDATE zlecenia SET wyslane = NULL", []).unwrap();
        let czeka: Vec<String> = p.a.do_wyslania().unwrap().into_iter().map(|x| x.agent).collect();
        assert_eq!(czeka, ["jarvo-web"]);
    }

    #[test]
    fn na_liscie_jest_polecenie_wyslane_niedawno_a_o_sprawie_mowi_pozniejsze() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        // w jednej chwili ułożone dwa polecenia: późniejsze ma wyższy numer w bazie, choć niższy w swojej wiadomości
        polecenie(
            &p,
            "akt-1",
            "jarvo-hacker",
            &["Czy odpuścić Terminal 3?", "Czy zrobić plan AI4Life?"],
            t - 180_000.0,
            AI4LIFE,
        );
        polecenie(
            &p,
            "akt-2",
            "jarvo-hacker",
            &["Czy wysłać plan AI4Life?"],
            t - 180_000.0,
            "WYNIK 1: zrobione",
        );
        assert!(p.grupa("zlecone").is_empty(), "wysłane ponad dwa dni temu");
        let db = Connection::open(p.kat.path().join("raporty.db")).unwrap();
        db.execute("UPDATE zlecenia SET wyslane = ?", [t - 100_000.0]).unwrap();
        db.execute(
            "UPDATE prace SET stan = '{\"stan\":\"blad\"}' WHERE klucz = 'akt-1'",
            [],
        )
        .unwrap();
        let l = p.grupa("zlecone");
        assert_eq!(l[0]["praca"]["stan"], "gotowe");
        assert_eq!(l[1]["praca"]["stan"], "blad");
        let co: Vec<(&Value, &Value)> = l.iter().map(|z| (&z["pytanie"], &z["los"]["stan"])).collect();
        assert_eq!(
            co[..2],
            [
                (&json!("Czy wysłać plan AI4Life?"), &json!("zamkniete")),
                (&json!("Czy zrobić plan AI4Life?"), &json!("zamkniete"))
            ]
        );
    }

    #[test]
    fn kalendarz_bez_bazy_ma_te_same_pola() {
        let kal = Proba::nowa().a.kalendarz(0.0, 86400.0).unwrap();
        assert_eq!(kal.get("ostatni_brief"), Some(&Value::Null));
    }

    #[test]
    fn dzien_sprzed_zapisywania_ma_brief_z_archiwum_raportow() {
        let p = Proba::nowa();
        let t = o(&p, 8.0);
        p.wpis_zrodla("g", "jarvo", GLOWNY, t - 600.0, "SEDNO: flota stoi.");
        p.wpis_zrodla("r", "jarvo-web", "przeglad", t - 300.0, "Strona działa.");
        o(&p, 60.0);
        let b = p.a.brief_z_dnia("2026-12-24").unwrap().unwrap();
        assert_eq!(
            (
                &b["archiwum"],
                &b["glowny"]["tekst"],
                &b["ekrany"][0]["raporty"][0]["tekst"]
            ),
            (&json!(true), &json!("SEDNO: flota stoi."), &json!("Strona działa."))
        );
        assert_eq!(
            (&b["krok"], &b["odpowiedzi"], &b["ekrany"][0]["karty"]),
            (&Value::Null, &json!([]), &json!([]))
        );
        assert!(p.a.brief_z_dnia("2026-12-23").unwrap().is_none());
        assert!(p.a.brief_z_dnia("bzdura").unwrap().is_none());
        let kal = p.a.kalendarz(t - 86400.0, t + 86400.0).unwrap();
        assert_eq!(kal["briefy"], json!([{"dzien": "2026-12-24", "przejrzany": null}]));
        assert_eq!(kal["ostatni_brief"], "2026-12-24");
    }

    #[test]
    fn prace_pomocnikow_omp_widac_dopiero_po_wybraniu_ich_filtra() {
        let p = Proba::nowa();
        let t = o(&p, 12.0);
        let db = Connection::open(p.kat.path().join("rozmowy.db")).unwrap();
        db.execute_batch("CREATE TABLE rozmowcy (cel TEXT, zaplecze TEXT); INSERT INTO rozmowcy VALUES ('op', 'omp'), ('jarvo-web', 'hermes');")
            .unwrap();
        p.wpis_zrodla("praca/a", "op", "praca", t - 60.0, "Skończona praca: audyt");
        p.wpis_zrodla("praca/b", "jarvo-web", "praca", t - 50.0, "Skończona praca: strona");
        let mut s = wiadomosc(70, "gotowe", t);
        (s.karta.profil, s.karta.zrodla) = ("op".to_owned(), vec!["praca/a".to_owned()]);
        p.zapisz(&s);
        let ids = |rodzaj: Option<&str>| -> Vec<String> {
            let l = p.a.lista(rodzaj, None, Some(t - 3600.0), 50).unwrap();
            l["raporty"]
                .as_array()
                .unwrap()
                .iter()
                .map(|r| r["id"].as_str().unwrap().to_owned())
                .collect()
        };
        assert_eq!(
            (ids(None), ids(Some("op"))),
            (vec!["praca/b".to_owned()], vec!["praca/a".to_owned()])
        );
        let l = p.lista();
        assert_eq!(
            (l["wierzch"].as_array().unwrap().len(), &l["dzis"]["wpisy"]),
            (0, &json!(1))
        );
    }

    #[test]
    fn glowny_brief_bez_zmyslonych_liczb_cudzych_faktow_i_odpuszczonych_spraw() {
        let zrodlo = "SEDNO: flota skończyła 74 zadania.\n• Agenci: Jarodev i Translator stoją ze **wstrzymaną rutyną**, Trader nie ma telefonu.";
        let odp = r#"{"zdania":[
            {"z":"flota skończyła 74 zadania","pl":"Agenci skończyli 74 zadania.","en":"Agents finished 74 tasks."},
            {"z":"flota skończyła 74 zadania","pl":"Zarobili 900 USD.","en":"They made 900 USD."},
            {"z":"stoją ze wstrzymaną rutyną","pl":"Trader ma wstrzymane codzienne zadanie.","en":"Trader is paused."},
            {"z":"Jarodev i Translator stoją","pl":"Czeka start Jarodeva.","en":"Jarodev waits."},
            {"z":"flota skończyła 74 zadania","pl":"Czeka na Ciebie nowa decyzja.","en":"A decision waits for you."},
            {"z":"tego nie ma w raporcie","pl":"Wszystko idzie dobrze.","en":"All is well."},
            {"z":"Trader nie ma telefonu.","pl":"Trader nie ma telefonu.","en":"Trader has no phone."}],"plan":[]}"#;
        let slowa = [red::Dopisek {
            tekst: "start Jarodeva odpuszczamy".to_owned(),
            ..red::Dopisek::default()
        }];
        let (zdania, _) = red::glowny(odp, zrodlo, &slowa).unwrap();
        let en: Vec<&str> = zdania.iter().map(|z| z.en.as_str()).collect();
        assert_eq!(en, ["Agents finished 74 tasks.", "Trader has no phone."]);
    }

    /// Lista i brief z kopii danych: `JARVO_PROBA_RAPORTY` (katalog z raporty.db i rozmowy.db), `JARVO_PROBA_CHWILE`.
    #[test]
    #[ignore = "czyta kopię prawdziwych danych"]
    fn brief_na_kopii_danych() {
        let kat = std::path::PathBuf::from(std::env::var("JARVO_PROBA_RAPORTY").unwrap());
        for t in std::env::var("JARVO_PROBA_CHWILE").unwrap().split(',') {
            let t: f64 = t.parse().unwrap();
            let a = Archiwum::z_parametrami(kat.clone(), kat.join("raporty.db"), str::to_owned, move || t);
            a.karty_z_wynikow().unwrap();
            a.zapisz_brief().unwrap();
            let mut l = a.aktualizacje().unwrap();
            if let Some(dzien) = l["brief"]["dzien"].as_str().map(str::to_owned) {
                l["brief"] = a.brief_z_dnia(&dzien).unwrap().unwrap();
            }
            println!("BRIEF {l}");
        }
    }
}
