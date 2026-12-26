//! Poranny brief: karty z listy ułożone w ekrany po jednym na agenta, na końcu główny brief Jarva.
//!
//! Skład powstaje przy pierwszym „Zaczynamy” i zostaje do końca dnia (`stan.brief`), więc przerwany brief wraca w to samo
//! miejsce na każdym urządzeniu, a karty dalej żyją na zwykłej liście.

use jarvo_logika_panelu::hq_redaktor::{self as red, Karta, Miejsce, Sprawa, Stan, Tekst, Wpis};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::{Value, json};

use super::super::{Archiwum, BEZ_PRAC, BladArchiwum, dzien_iso, granice_dnia, grupa_raportu, streszczenie};
use super::{DZIEN_S, PAMIEC_SPRAW_S, dopiski, sprawy};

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

    /// Brief dla widoku. Zanim ułoży się dzisiejszy, czeka wczorajszy: właściciel, który wchodzi po północy, nie traci
    /// o 00:00 briefu, którego nie przeszedł. `null` dopiero wtedy, gdy nie ma ani dzisiejszego, ani wczorajszego.
    pub(super) fn brief(
        &self,
        db: &Connection,
        wszystkie: &[(Sprawa, f64)],
        teraz: f64,
    ) -> Result<Value, BladArchiwum> {
        let dzisiejszy = self.brief_dnia(db, wszystkie, teraz)?;
        if !dzisiejszy.is_null() {
            return Ok(dzisiejszy);
        }
        self.brief_dnia(db, wszystkie, granice_dnia(teraz).0 - 1.0)
    }

    /// Brief dnia, w którym leży `teraz`: `null`, gdy na ten dzień jeszcze nie jest gotowy. Rozpoczęty wraca taki, jaki był.
    fn brief_dnia(&self, db: &Connection, wszystkie: &[(Sprawa, f64)], teraz: f64) -> Result<Value, BladArchiwum> {
        let dzis = dzien_iso(teraz);
        if let Some(mut b) = stan(db, "brief")?.filter(|b| b["dzien"] == json!(dzis)) {
            // skład jest stały, ale główny brief mógł przyjść albo dostać lepsze słowa po „Zaczynamy”
            if let Some(w) = dzisiejszy_glowny(db, teraz)? {
                b["glowny"] = self.glowny(db, &w)?;
            }
            return Ok(b);
        }
        // od poprzedniego briefu, ale nie dalej niż doba: ten sam raport nie wchodzi do dwóch briefów
        let poprzedni = stan(db, "brief")?.and_then(|b| b["od"].as_f64());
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
        if raporty.is_empty() || (teraz < polnoc + GOTOWY_O_S && !komplet) {
            return Ok(Value::Null);
        }
        let mut karty: Vec<&Sprawa> = wszystkie
            .iter()
            .map(|(s, _)| s)
            .filter(|s| red::miejsce(s, teraz) == Miejsce::Wierzch)
            .collect();
        red::kolejnosc(&mut karty, teraz);
        // pilne pytanie prowadzi swojego agenta na początek
        karty.sort_by_key(|s| s.karta.termin(teraz).is_none_or(|t| t - teraz > DZIEN_S));
        let mut slowa = dopiski(&self.plik.with_file_name("rozmowy.db"), teraz - PAMIEC_SPRAW_S);
        slowa.retain(red::cos_odpuszcza);
        let niepewne = self.niepewne(db, &raporty, wszystkie, &slowa, teraz)?;
        let mut kolej: Vec<&str> = Vec::new();
        for p in karty
            .iter()
            .map(|s| s.karta.profil.as_str())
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
                json!({
                    "profil": p,
                    "karty": karty.iter().filter(|s| ich(&s.karta.profil)).map(|s| s.id).collect::<Vec<_>>(),
                    "niepewne": niepewne.iter().filter(|(x, _)| ich(x)).map(|(_, v)| v).collect::<Vec<_>>(),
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
        Ok(json!({
            "dzien": dzis, "od": teraz, "krok": null, "koniec": null, "ekrany": ekrany, "cisi": cisi, "brakuje": brakuje,
            "glowny": glowny.map(|w| self.glowny(db, &w)).transpose()?,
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

    /// Zapisuje, gdzie właściciel jest w briefie; pierwszy krok utrwala jego skład. `false`, gdy brief nie jest gotowy.
    pub(in crate::raporty) fn krok_briefu(&self, krok: i64, koniec: bool) -> Result<bool, BladArchiwum> {
        let teraz = self.zegar();
        let mut b = {
            let polaczenie = self.do_czytania()?;
            let db = &*polaczenie.unchecked_transaction()?;
            self.brief(db, &sprawy(db, teraz - PAMIEC_SPRAW_S)?, teraz)?
        };
        if b.is_null() {
            return Ok(false);
        }
        let mut wewn = self.blokada();
        let db = self.baza(&mut wewn.db)?;
        // drugie urządzenie mogło w tej chwili zacząć ten sam brief: jego skład zostaje
        if let Some(zaczety) = stan(db, "brief")?.filter(|z| z["dzien"] == b["dzien"]) {
            b = zaczety;
        }
        b["krok"] = json!(krok.max(0));
        if koniec {
            b["koniec"] = json!(teraz);
        }
        zapisz_stan(db, "brief", &b)?;
        Ok(true)
    }

    /// Sprawy, które czekają na jutrzejszy brief: przyszły po dzisiejszym i do rana nic im nie grozi.
    pub(super) fn na_rano(
        &self,
        db: &Connection,
        teraz: f64,
    ) -> Result<impl Fn(&Sprawa) -> bool + use<>, BladArchiwum> {
        // liczy się tylko dzisiejszy brief: od północy do nowego na liście i w liczniku stoi wszystko
        let dzis = dzien_iso(teraz);
        let od = stan(db, "brief")?
            .filter(|b| b["dzien"] == json!(dzis))
            .and_then(|b| b["od"].as_f64());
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
        assert!(!p.a.krok_briefu(0, false).unwrap());
        o(&p, 8.5);
        let b = p.a.aktualizacje().unwrap()["brief"].clone();
        assert_eq!(
            (b["ekrany"][0]["profil"].as_str(), b["krok"].is_null()),
            (Some("jarvo-hacker"), true)
        );
        p.a.krok_briefu(1, false).unwrap();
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
        assert_eq!(brief()["cisi"], json!(["jarvo-hacker"]));
    }

    #[test]
    fn glowny_brief_dochodzi_po_starcie_i_po_bledzie_modelu() {
        let p = Proba::nowa();
        let t = o(&p, 8.1);
        p.wpis("w0", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        p.a.krok_briefu(0, false).unwrap();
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
            (&noca["dzien"], noca["ekrany"][0]["profil"].as_str(), noca["koniec"].is_null()),
            (&wczoraj, Some("jarvo-hacker"), true),
            "o 1:00 czeka wczorajszy, nieprzejrzany"
        );
        assert!(p.a.krok_briefu(0, true).unwrap(), "da się go przejść po północy");
        assert_eq!((&brief()["dzien"], brief()["koniec"].is_null()), (&wczoraj, false));
        let t = o(&p, 32.5);
        p.wpis("w2", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        let rano = brief();
        assert_ne!(rano["dzien"], wczoraj, "o 8:30 jest już dzisiejszy");
        assert!(rano["koniec"].is_null());
    }

    #[test]
    fn rano_przed_briefem_wczorajsze_karty_stoja_na_liscie_i_w_liczniku() {
        let p = Proba::nowa();
        let t = o(&p, 8.1);
        p.wpis("w0", t - 60.0, "Wszystko działa.", false);
        p.a.redaguj(t, false, &mut model(r#"{"karty":[]}"#.to_owned())).unwrap();
        assert!(p.a.krok_briefu(0, true).unwrap());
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
        let widac = || p.a.aktualizacje().unwrap()["brief"].to_string();
        o(&p, 32.5);
        let b = widac();
        assert!(b.contains("Fireworks"), "{b}");
        assert!(!b.contains("OOBE") && !b.contains("Terminal"), "{b}");
        // brief obejrzany o 9:00 pokazał już ten raport, więc jutro o 8:30 nie pokaże go drugi raz
        o(&p, 9.0);
        assert!(p.a.krok_briefu(0, true).unwrap());
        let t = o(&p, 32.5);
        p.wpis_zrodla("w2", "jarvo-web", "przeglad", t - 60.0, "Wszystko działa.");
        let b = widac();
        assert!(
            b.contains("\"dzien\":\"2026-12-25\"") && !b.contains("Fireworks"),
            "{b}"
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
            println!("BRIEF {}", a.aktualizacje().unwrap());
        }
    }
}
