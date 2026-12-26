//! Poranny brief: karty z listy ułożone w ekrany po jednym na agenta, na końcu główny brief Jarva.
//!
//! Ułożony brief od razu stoi w tabeli `briefy` (dzień to klucz) i czeka, aż właściciel go przejdzie: nowy dzień dokłada
//! wiersz, a starego nie rusza. Do „Zaczynamy” dzisiejszy skład idzie za nowymi raportami, potem jest zamrożony razem
//! z treścią kart. Odpowiedzi właściciela stoją w `briefy_odpowiedzi`, a wyniki prac w `prace`, więc archiwum mówi prawdę
//! o tamtym dniu także po zamknięciu kart.

use std::collections::HashSet;

use jarvo_logika_panelu::hq_redaktor::{self as red, Karta, Miejsce, Sprawa, Stan, Tekst, Wpis};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::super::{Archiwum, BEZ_PRAC, BladArchiwum, dzien_iso, granice_dnia, grupa_raportu, streszczenie};
use super::{DZIEN_S, PAMIEC_SPRAW_S, dopiski, sprawy, zapisz_sprawe};

pub(super) const SCHEMAT: &str = r#"
CREATE TABLE IF NOT EXISTS briefy (
  dzien TEXT PRIMARY KEY, od REAL NOT NULL, ekrany TEXT NOT NULL, glowny TEXT NOT NULL, cisi TEXT NOT NULL,
  brakuje TEXT NOT NULL, krok INTEGER, koniec REAL);
CREATE TABLE IF NOT EXISTS briefy_odpowiedzi (
  dzien TEXT NOT NULL, sprawa INTEGER NOT NULL, pytanie TEXT NOT NULL, tresc TEXT NOT NULL, odp TEXT NOT NULL,
  at REAL NOT NULL, klucz TEXT, PRIMARY KEY (dzien, sprawa, pytanie));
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
        Ok(db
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
            .optional()?)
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
        "pytania": k.pytania, "link": k.link, "profil": k.profil})
}

/// Karta, której nie ma już na wierzchu, zostaje w nieprzejrzanym briefie, gdy właściciel coś z nią zrobił albo dalej jest
/// aktualna. Schodzi tylko to, co zamknął redaktor, i pytania po terminie.
fn zostaje(s: &Sprawa, teraz: f64) -> bool {
    let k = &s.karta;
    let ruszona = k.odebrana || !k.praca.is_empty() || k.pytania.iter().any(|p| p.odp.is_some());
    ruszona || (s.stan != Stan::Zalatwiona && red::aktualna(k, teraz).is_some())
}

/// Zapisuje przy briefach odpowiedzi, które karta dostała w chwili `teraz`: przy każdym, który o to pytał, a gdy redaktor zdążył
/// przepisać pytanie, przy najnowszym z tą kartą. Cofnięta odpowiedź znika. `klucz`: wiadomość, którą poszła do agenta.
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
                "DELETE FROM briefy_odpowiedzi WHERE sprawa = ? AND pytanie = ?",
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
                     ON CONFLICT DO UPDATE SET odp = excluded.odp, at = excluded.at, klucz = excluded.klucz",
                    params![dzien, s.id, p.t.pl, json!(p.t).to_string(), odp, teraz, klucz],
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
        Ok(wiersze.collect::<Result<_, _>>()?)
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
        let (byl, nowy) = {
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
            (byl, nowy)
        };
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

    pub(super) fn jest_dzisiejszy_brief(&self) -> bool {
        let mut wewn = self.blokada();
        let dzis = dzien_iso(self.zegar());
        self.baza(&mut wewn.db)
            .and_then(|db| Brief::z_bazy(db, &dzis, true))
            .is_ok_and(|b| b.is_some())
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
        Ok((self.widok_briefu(db, b)?, nieprzejrzane))
    }

    /// Brief z tego dnia, `None`, gdy go nie było.
    pub(in crate::raporty) fn brief_z_dnia(&self, dzien: &str) -> Result<Option<Value>, BladArchiwum> {
        let polaczenie = self.do_czytania()?;
        let db = &*polaczenie.unchecked_transaction()?;
        Brief::z_bazy(db, dzien, true)?
            .map(|b| self.widok_briefu(db, b))
            .transpose()
    }

    /// Dni z briefem od `od` do `do_` dla kalendarza.
    pub(in crate::raporty) fn dni_briefow(db: &Connection, od: f64, do_: f64) -> Result<Vec<Value>, BladArchiwum> {
        let mut stmt =
            db.prepare("SELECT dzien, koniec IS NOT NULL FROM briefy WHERE dzien BETWEEN ? AND ? ORDER BY dzien")?;
        let dni = stmt.query_map([dzien_iso(od), dzien_iso(do_)], |r| {
            Ok(json!({"dzien": r.get::<_, String>(0)?, "przejrzany": r.get::<_, bool>(1)?}))
        })?;
        Ok(dni.collect::<Result<_, _>>()?)
    }

    /// Brief z pełnymi raportami, odpowiedziami właściciela i tym, co agenci zrobili po nich albo rozstrzygnęli sami.
    fn widok_briefu(&self, db: &Connection, mut b: Brief) -> Result<Value, BladArchiwum> {
        let mut stmt =
            db.prepare("SELECT id, profil, rodzaj, nazwa, ts, tekst, streszczenie, blad FROM raporty WHERE id = ?")?;
        let mut raport = |id: &str| -> Result<Option<Value>, BladArchiwum> {
            Ok(stmt
                .query_row([id], |r| {
                    let s: Value =
                        serde_json::from_str(&r.get::<_, Option<String>>(6)?.unwrap_or_default()).unwrap_or_default();
                    Ok(json!({"id": r.get::<_, String>(0)?, "profil": r.get::<_, String>(1)?, "rodzaj": r.get::<_, String>(2)?,
                        "nazwa": r.get::<_, String>(3)?, "ts": r.get::<_, f64>(4)?, "tekst": r.get::<_, String>(5)?,
                        "sedno": s["sedno"].as_str().unwrap_or_default(), "blad": r.get::<_, bool>(7)?}))
                })
                .optional()?)
        };
        for e in b.ekrany.iter_mut().chain(b.cisi.as_array_mut().into_iter().flatten()) {
            let ids: Vec<String> = serde_json::from_value(e["raporty"].take()).unwrap_or_default();
            let mut pelne = Vec::with_capacity(ids.len());
            for id in ids {
                pelne.extend(raport(&id)?);
            }
            e["raporty"] = Value::Array(pelne);
        }
        if let Some(r) = b.glowny["wpis"].as_str().map(&mut raport).transpose()?.flatten() {
            b.glowny["tekst"] = r["tekst"].clone();
        }
        let odpowiedzi: Vec<(i64, String, String, f64, Option<String>)> = db
            .prepare("SELECT sprawa, tresc, odp, at, klucz FROM briefy_odpowiedzi WHERE dzien = ? ORDER BY at, rowid")?
            .query_map([&b.dzien], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut widok_odp = Vec::with_capacity(odpowiedzi.len());
        for (sprawa, tresc, odp, at, klucz) in odpowiedzi {
            let pytanie: Value = serde_json::from_str(&tresc).unwrap_or_default();
            let praca = klucz.map(|k| self.praca(db, &k)).transpose()?;
            widok_odp.push(json!({"sprawa": sprawa, "pytanie": pytanie, "odp": odp, "at": at, "praca": praca}));
        }
        let zlecenia: Vec<(String, String, String, f64, String)> = db
            .prepare(
                "SELECT profil, pytanie, zasada, at, klucz FROM zlecenia WHERE at > ? AND at <= ? AND wyslane IS NOT NULL \
                 AND pytanie NOT LIKE 'Fakty o właścicielu%' ORDER BY id",
            )?
            .query_map([b.od - DZIEN_S, b.od], |r| {
                Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?))
            })?
            .collect::<Result<_, _>>()?;
        let mut sami = Vec::with_capacity(zlecenia.len());
        for (profil, pytanie, zasada, at, klucz) in zlecenia {
            let praca = self.praca(db, &klucz)?;
            sami.push(json!({"profil": profil, "pytanie": pytanie, "zasada": zasada, "at": at, "praca": praca}));
        }
        Ok(
            json!({"dzien": b.dzien, "od": b.od, "krok": b.krok, "koniec": b.koniec, "ekrany": b.ekrany, "glowny": b.glowny,
            "cisi": b.cisi, "brakuje": b.brakuje, "odpowiedzi": widok_odp, "sami": sami}),
        )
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
            let wszystkie = sprawy(&tx, 0.0)?;
            let raporty = self.raporty_od(&tx, od - DZIEN_S, od)?;
            let ekrany: Vec<Value> = b["ekrany"]
                .as_array()
                .into_iter()
                .flatten()
                .cloned()
                .map(|mut e| {
                    let karty: Vec<Value> = e["karty"]
                        .as_array()
                        .into_iter()
                        .flatten()
                        .filter_map(|id| wszystkie.iter().find(|(s, _)| json!(s.id) == *id))
                        .map(|(s, _)| migawka(s, od))
                        .collect();
                    let niepewne = e["niepewne"].as_array().map_or(&[][..], Vec::as_slice);
                    let ich = raporty_agenta(&raporty, e["profil"].as_str().unwrap_or_default(), niepewne);
                    e["raporty"] = json!(ich);
                    e["karty"] = Value::Array(karty);
                    e
                })
                .collect();
            let cisi: Vec<Value> = b["cisi"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(|p| json!({"profil": p, "raporty": raporty_agenta(&raporty, p, &[])}))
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
                brakuje: b["brakuje"].clone(),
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
        let wszystkie = &sprawy(db, teraz - PAMIEC_SPRAW_S)?;
        // od poprzedniego briefu, ale nie dalej niż doba: ten sam raport nie wchodzi do dwóch briefów
        let poprzedni: Option<f64> = db
            .query_row(
                "SELECT od FROM briefy WHERE krok IS NOT NULL AND dzien < ? ORDER BY dzien DESC LIMIT 1",
                [&dzis],
                |r| r.get(0),
            )
            .optional()?;
        let doba = teraz - DZIEN_S;
        let raporty = self.raporty_od(db, poprzedni.map_or(doba, |od| od.max(doba)), teraz)?;
        let polnoc = granice_dnia(teraz).0;
        let glowny = dzisiejszy_glowny(db, teraz)?;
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
        let mut slowa = dopiski(&self.plik.with_file_name("rozmowy.db"), teraz - PAMIEC_SPRAW_S);
        slowa.retain(red::cos_odpuszcza);
        let niepewne = self.niepewne(db, &raporty, wszystkie, &slowa, teraz)?;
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
                json!({
                    "profil": p,
                    "karty": migawki.iter().filter(|k| k["profil"].as_str().is_some_and(ich)).collect::<Vec<_>>(),
                    "raporty": raporty_agenta(&raporty, p, &niepewne),
                    "niepewne": niepewne,
                })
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
            .map(|p| json!({"profil": p, "raporty": raporty_agenta(&raporty, p, &[])}))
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
            let s: Value = serde_json::from_str(&streszczenie::zapis(&r.wpis.tekst, false)).unwrap_or_default();
            let pytania: Vec<String> = s["pytania"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect();
            for t in red::moze_wazne(&r.wpis, &pytania, &dawne, &znane, slowa, teraz) {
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

/// Numery raportów agenta, od najnowszego: ostatni z każdej rutyny i ten, z którego pochodzi zdanie z `niepewne`. Skończone
/// zadania i prace to każde co innego, więc zostają wszystkie, a główny brief ma swój ekran.
fn raporty_agenta<'a>(raporty: &'a [Raport], profil: &str, niepewne: &[Value]) -> Vec<&'a str> {
    let mut rutyny: HashSet<&str> = HashSet::new();
    raporty
        .iter()
        .filter(|r| r.wpis.profil == profil && r.rodzaj != GLOWNY)
        .filter(|r| {
            rutyny.insert(&r.rodzaj)
                || matches!(r.rodzaj.as_str(), "karta" | "praca")
                || niepewne.iter().any(|n| n["ts"] == json!(r.wpis.ts))
        })
        .map(|r| r.wpis.id.as_str())
        .collect()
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
        assert!(
            p.a.aktualizacje().unwrap()["brief"].is_null(),
            "przed ósmą brakuje głównego briefu"
        );
        assert!(!p.a.krok_briefu(None, 0, false).unwrap());
        o(&p, 8.5);
        let b = p.a.aktualizacje().unwrap()["brief"].clone();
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
        let l = p.a.aktualizacje().unwrap();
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
        let brief = || p.a.aktualizacje().unwrap()["brief"].clone();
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
        let glowny = || p.a.aktualizacje().unwrap()["brief"]["glowny"].clone();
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
        let brief = || p.a.aktualizacje().unwrap()["brief"].clone();
        let wczoraj = brief()["dzien"].clone();
        assert!(wczoraj.is_string());
        o(&p, 25.0);
        let noca = brief();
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
            assert_eq!(p.a.aktualizacje().unwrap()["brief"]["dzien"], dzien);
        }
        let l = p.a.aktualizacje().unwrap();
        assert_eq!(l["nieprzejrzane"], json!(["2026-12-25", "2026-12-24"]));
        assert_eq!(p.a.brief_z_dnia("2026-12-24").unwrap().unwrap(), pierwszy);
        assert!(p.a.krok_briefu(Some("2026-12-24"), 1, true).unwrap());
        assert_eq!(p.a.aktualizacje().unwrap()["nieprzejrzane"], json!(["2026-12-25"]));
        let doba = |g: f64| granice_dnia(TERAZ).0 + g * 3600.0;
        assert_eq!(
            p.a.kalendarz(doba(0.0), doba(72.0)).unwrap()["briefy"],
            json!([{"dzien": "2026-12-24", "przejrzany": true}, {"dzien": "2026-12-25", "przejrzany": false},
                {"dzien": "2026-12-26", "przejrzany": false}])
        );
        assert!(
            !p.a.krok_briefu(Some("2026-12-23"), 0, false).unwrap(),
            "takiego nie było"
        );
    }

    #[test]
    fn do_zaczynamy_brief_dostaje_nowe_karty_i_nie_gubi_zalatwionych_z_listy() {
        let (p, t) = z_karta();
        let id = p.a.aktualizacje().unwrap()["wierzch"][0]["id"].as_i64().unwrap();
        p.czas(t + 600.0);
        p.odpowiedz(id, 0, "nie", Value::Null);
        p.zapisz(&wiadomosc(50, "gotowe", t + 800.0));
        p.czas(t + 900.0);
        let b = p.a.aktualizacje().unwrap()["brief"].clone();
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
        let id = p.a.aktualizacje().unwrap()["wierzch"][0]["id"].as_i64().unwrap();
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
        let id = p.a.aktualizacje().unwrap()["wierzch"][0]["id"].as_i64().unwrap();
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
            let l = p.a.aktualizacje().unwrap();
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
        let id = p.a.aktualizacje().unwrap()["wierzch"][0]["id"].as_i64().unwrap();
        p.odpowiedz(id, 0, "tak", json!("klucz-0001"));
        let plik = p.kat.path().join("raporty.db");
        let db = Connection::open(&plik).unwrap();
        db.execute_batch("DROP TABLE briefy; DROP TABLE briefy_odpowiedzi;")
            .unwrap();
        let stary = json!({"dzien": "2026-12-24", "od": t, "krok": 0, "koniec": null, "cisi": ["jarvo-trader"], "brakuje": [],
            "ekrany": [{"profil": "jarvo-hacker", "karty": [id], "niepewne": []}], "glowny": null});
        zapisz_stan(&db, "brief", &stary).unwrap();
        for _ in 0..2 {
            let a = Archiwum::z_parametrami(p.kat.path().to_path_buf(), plik.clone(), str::to_owned, move || {
                t + 90_000.0
            });
            let l = a.aktualizacje().unwrap();
            let b = &l["brief"];
            assert_eq!(
                (&b["dzien"], &b["krok"], b["koniec"].is_null()),
                (&json!("2026-12-24"), &json!(0), true)
            );
            assert_eq!(b["ekrany"][0]["karty"][0]["pytania"][0]["pl"], PYTANIE);
            assert_eq!(b["ekrany"][0]["raporty"][0]["id"], "w1");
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
            let l = p.a.aktualizacje().unwrap();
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

    #[test]
    fn zgubione_pytanie_stoi_na_ekranie_agenta() {
        let p = Proba::nowa();
        let t = o(&p, 9.0);
        p.wpis("w1", t - 60.0, "SEDNO: jeden konkurs dziś.\n\nDo decyzji:\n1. Terminal 3 (submisja 16:59): budujemy dziś agenta czy odpuszczamy?", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let b = p.a.aktualizacje().unwrap()["brief"].clone();
        let n = &b["ekrany"][0]["niepewne"][0];
        assert!(n["tekst"].as_str().unwrap().starts_with("Terminal 3"), "{b}");
        assert_eq!(n["rodzaj"], "jarvo-hacker", "„Źródło” otwiera Historię tego agenta");
    }

    #[test]
    fn pytanie_po_terminie_i_raport_z_poprzedniego_briefu_nie_wracaja() {
        let p = Proba::nowa();
        let t = o(&p, 8.8);
        p.wpis("w1", t, "Do decyzji:\n1. OOBE (submisja 23:59 CET): fundujemy portfel agenta Steve Capital czy odpuszczamy?\n2. Terminal 3 (submission by 5pm): do we build the agent or drop the contest?\n3. Fireworks: kto ma przejść test na stronie i kliknąć formularz?", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        // raport można dalej przeczytać w całości, ale brief o to nie pyta
        let widac = || {
            let b = p.a.aktualizacje().unwrap()["brief"].clone();
            let ekrany = b["ekrany"].as_array().unwrap().iter();
            (
                b["dzien"].clone(),
                ekrany.map(|e| e["niepewne"].to_string()).collect::<String>(),
            )
        };
        o(&p, 32.5);
        let (_, b) = widac();
        assert!(b.contains("Fireworks"), "{b}");
        assert!(!b.contains("OOBE") && !b.contains("Terminal"), "{b}");
        // brief obejrzany o 9:00 pokazał już ten raport, więc jutro o 8:30 nie pokaże go drugi raz
        o(&p, 9.0);
        assert!(p.a.krok_briefu(None, 0, true).unwrap());
        let t = o(&p, 32.5);
        p.wpis_zrodla("w2", "jarvo-web", "przeglad", t - 60.0, "Wszystko działa.");
        assert_eq!(widac(), (json!("2026-12-25"), String::new()));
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
            println!("BRIEF {}", a.aktualizacje().unwrap());
        }
    }
}
