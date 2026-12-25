//! Wiedza i mapa dla `mozg_sesji`: graf Mózgu, tożsamość sesji i wykonanie cechy `mozg_sesji::Wiedza`.
//!
//! Szukanie i linie przypomnienia to ten sam silnik co u Jarva (`jarvo-wiedza`), na własnej bazie sesji.

use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

use rusqlite::{OptionalExtension, params};
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::skrot::sha256_hex;
use jarvo_logika_instalacji::nadzorca;
use jarvo_logika_wiedzy::mozg_sesji::{Wiedza, WierszPliku, ZeSzkicu, Znalezione};
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::skarbiec::{Skarbiec, podsumowanie_huba};
use jarvo_skarbiec::wektory::{KlientWektorow, Osadzacz, zapytaj_lokalnie};
use jarvo_wiedza::{dopytanie, sesja_omp, szkic};

use crate::mapa;

const ARCHIWUM: &str = "archiwum";
const SUROWE: [&str; 2] = ["zrodla/", "skrzynka/"];
const LUSTRO_REPO: &str = "zrodla/jarvo-repo";
const TOZSAMOSC: &str = "jarvo";
const KSIEGA: &str = "bledy";
const MAX_STRESZCZENIA_HUBA: usize = 1500;
/// Tyle najdłużej czekamy na gotowy wybór ze szkicu. Brama ma go w pamięci i oddaje w kilka ms; zapas jest na chwilę
/// obciążonego procesora (przy 0,3 s pod obciążeniem przepadało 15 z 40 gotowych wyborów).
const CZAS_BRAMY_S: f64 = 1.0;

fn blad_sqlite(e: rusqlite::Error) -> Blad {
    Blad::komunikat(Rodzaj::Sqlite, e.to_string())
}

fn row_str(row: &rusqlite::Row<'_>, idx: usize) -> String {
    row.get::<_, Option<String>>(idx).ok().flatten().unwrap_or_default()
}

fn w_grafie(s: &str) -> bool {
    !SUROWE.iter().any(|p| s.starts_with(*p)) || s.starts_with(&format!("{LUSTRO_REPO}/")[..])
}

fn wbudowana(ix: &Indeks, rel: &str, status: &str, hub: bool, zasiane: &HashMap<String, String>) -> bool {
    if rel.starts_with(&format!("{LUSTRO_REPO}/")[..]) {
        return true;
    }
    if status == "generowane" {
        return !hub && !rel.starts_with(&format!("{TOZSAMOSC}/")[..]) && !rel.starts_with("agenci/");
    }
    if !rel.starts_with(&format!("{KSIEGA}/")[..]) {
        return false;
    }
    let Some(skrot) = zasiane.get(rel) else { return false };
    let Ok(p) = ix.sk.plik(rel) else { return false };
    let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) else {
        return false;
    };
    sha256_hex(tekst.as_bytes()).as_str() == skrot.as_str()
}

/// `Indeks.graf`: węzły i rozwiązane linki skarbca dla Mózgu.
pub(crate) fn graf_indeksu(ix: &Indeks) -> Result<Value, Blad> {
    let db = ix.baza()?;
    let mut we: HashMap<String, i64> = HashMap::new();
    let mut wy: HashMap<String, i64> = HashMap::new();
    let mut linki: Vec<Value> = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT z, do_, auto FROM linki WHERE rozwiazany = 1")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((row_str(r, 0), row_str(r, 1), r.get::<_, i64>(2).unwrap_or(0)))
            })
            .map_err(blad_sqlite)?;
        for row in rows.flatten() {
            let (z, do_, auto) = row;
            *we.entry(do_.clone()).or_insert(0) += 1;
            *wy.entry(z.clone()).or_insert(0) += 1;
            let mut m = Map::new();
            m.insert("z".to_owned(), Value::String(z));
            m.insert("do".to_owned(), Value::String(do_));
            m.insert("auto".to_owned(), Value::Bool(auto != 0));
            linki.push(Value::Object(m));
        }
    }
    let zasiane: HashMap<String, String> = {
        let p = ix.sk.stan.join("bledy-zasiane.json");
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
            .and_then(|v| v.as_object().cloned())
            .map(|m| {
                m.into_iter()
                    .filter_map(|(k, v)| v.as_str().filter(|s| !s.is_empty()).map(|s| (k, s.to_owned())))
                    .collect()
            })
            .unwrap_or_default()
    };
    let mut wezly: Vec<Value> = Vec::new();
    {
        let mut stmt = db
            .prepare("SELECT sciezka, tytul, folder, typ, status, hub, agent, zmieniono FROM pliki ORDER BY sciezka")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| {
                Ok((
                    row_str(r, 0),
                    row_str(r, 1),
                    row_str(r, 2),
                    row_str(r, 3),
                    row_str(r, 4),
                    r.get::<_, i64>(5).unwrap_or(0),
                    row_str(r, 6),
                    row_str(r, 7),
                ))
            })
            .map_err(blad_sqlite)?;
        for row in rows.flatten() {
            let (sciezka, tytul, folder, typ, status, hub_i, agent, zmieniono) = row;
            if !w_grafie(&sciezka) {
                continue;
            }
            let hub = hub_i != 0;
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String(sciezka.clone()));
            m.insert("tytul".to_owned(), Value::String(tytul));
            m.insert("folder".to_owned(), Value::String(folder));
            m.insert("typ".to_owned(), Value::String(typ.clone()));
            m.insert("status".to_owned(), Value::String(status.clone()));
            m.insert("hub".to_owned(), Value::Bool(hub));
            m.insert("agent".to_owned(), Value::String(agent));
            m.insert("zmieniono".to_owned(), Value::String(zmieniono));
            m.insert("we".to_owned(), Value::from(*we.get(&sciezka).unwrap_or(&0)));
            m.insert("wy".to_owned(), Value::from(*wy.get(&sciezka).unwrap_or(&0)));
            if (hub || typ == "tozsamosc" || sciezka.starts_with(&format!("{ARCHIWUM}/")[..]))
                && let Ok(n) = ix.sk.wczytaj(&sciezka)
            {
                for k in [
                    "edycja",
                    "pamiec",
                    "profil",
                    "plik",
                    "zastapiona_przez",
                    "wycofano",
                    "streszczono",
                ] {
                    if let Some(v) = n.fm.get(k).filter(|v| prawdziwa(v)) {
                        m.insert(k.to_owned(), Value::String(tekst_pythona(v)));
                    }
                }
                if hub {
                    let p = podsumowanie_huba(&n.tresc);
                    if !p.is_empty() {
                        m.insert(
                            "podsumowanie".to_owned(),
                            Value::String(p.chars().take(MAX_STRESZCZENIA_HUBA).collect()),
                        );
                    }
                }
            }
            if wbudowana(ix, &sciezka, &status, hub, &zasiane) {
                m.insert("wbudowana".to_owned(), Value::Bool(true));
            }
            wezly.push(Value::Object(m));
        }
    }
    let mut wynik = Map::new();
    wynik.insert("wezly".to_owned(), Value::Array(wezly));
    wynik.insert(
        "linki".to_owned(),
        Value::Array(
            linki
                .into_iter()
                .filter(|l| l.get("z").and_then(Value::as_str).is_some_and(w_grafie))
                .collect(),
        ),
    );
    Ok(Value::Object(wynik))
}

/// Silnik `Wiedza` w czystym Ruście: `Skarbiec`, `Indeks` FTS5 i `KlientWektorow` z tego pakietu.
#[derive(Clone)]
pub(crate) struct WiedzaNatywna {
    pub u: Uklad,
    pub _env: Arc<HashMap<String, String>>,
}

impl Wiedza for WiedzaNatywna {
    type Blad = Blad;
    type Skarbiec = Skarbiec;
    type Indeks = Indeks;
    type Klient = KlientWektorow;

    fn wczytaj_wiedze(&self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn wczytaj_mape(&self) -> Result<(), Self::Blad> {
        Ok(())
    }

    fn nowy_skarbiec(&self, katalog: &Path, stan: &Path, pomin: &[String]) -> Result<Self::Skarbiec, Self::Blad> {
        Skarbiec::nowy_z_pominem(katalog, stan, pomin.to_vec())
    }

    fn nowy_indeks(&self, sk: Self::Skarbiec) -> Result<Self::Indeks, Self::Blad> {
        Indeks::nowy(sk)
    }

    fn odswiez(&self, ix: &mut Self::Indeks) -> Result<Value, Self::Blad> {
        ix.odswiez(false, &mut |_| {})
    }

    fn zamknij(&self, ix: &mut Self::Indeks) -> Result<(), Self::Blad> {
        ix.zamknij();
        Ok(())
    }

    fn nowy_klient(&self, stan: &Path, czas_s: f64) -> Result<Self::Klient, Self::Blad> {
        Ok(KlientWektorow::nowy(stan, Some(czas_s)))
    }

    fn klient_dostepny(&self, klient: &Self::Klient) -> Result<bool, Self::Blad> {
        Ok(klient.dostepny())
    }

    fn drobna(&self, tekst: &str) -> bool {
        dopytanie::drobna(tekst)
    }

    fn szukaj_przed_tura(
        &self,
        ix: &mut Self::Indeks,
        q: &str,
        poprzednie: &[String],
        limit: usize,
        wektory: Option<&Self::Klient>,
    ) -> Result<Znalezione, Self::Blad> {
        let jarvo = sesja_omp::skarbiec_jarva(&self.u.jarvo_dane());
        let wektory = wektory.map(|k| k as &dyn Osadzacz);
        sesja_omp::szukaj(ix, q, poprzednie, limit, wektory, jarvo.as_ref())
    }

    fn linie_notatek(
        &self,
        ix: &mut Self::Indeks,
        notatki: &[Value],
        q: &str,
        poprzednie: &[String],
        dokladnych: usize,
        znakow: usize,
    ) -> Result<Vec<String>, Self::Blad> {
        let jarvo = sesja_omp::skarbiec_jarva(&self.u.jarvo_dane());
        sesja_omp::linie_notatek(ix, notatki, q, poprzednie, dokladnych, znakow, jarvo.as_ref())
    }

    fn slowa_wlasciciela(
        &self,
        ix: &mut Self::Indeks,
        klucz: &str,
        q: &str,
        poprzednie: &[String],
        notatki: &[Value],
    ) -> Result<Vec<String>, Self::Blad> {
        match sesja_omp::skarbiec_jarva(&self.u.jarvo_dane()) {
            Some(jarvo) => sesja_omp::slowa_wlasciciela(ix, klucz, q, poprzednie, notatki, &jarvo),
            None => Ok(Vec::new()),
        }
    }

    fn ze_szkicu(&self, klucz: &str, tekst: &str) -> ZeSzkicu {
        let odpowiedz = nadzorca::api_bramy(&self.u.dane).and_then(|(port, haslo)| {
            zapytaj_lokalnie(
                u16::try_from(port).ok()?,
                &haslo,
                "POST",
                "/jarvo/szkic/wez",
                Some(&json!({"sesja": klucz, "tekst": tekst})),
                CZAS_BRAMY_S,
            )
            .ok()
        });
        let Some(Value::Object(mut o)) = odpowiedz else {
            return ZeSzkicu::default();
        };
        ZeSzkicu {
            stan: o.get("stan").and_then(Value::as_str).map(str::to_owned),
            notatki: match o.remove("notatki") {
                Some(Value::Array(n)) => n,
                _ => Vec::new(),
            },
        }
    }

    fn uloz(&self, silnik: &[Value], wybrane: &[Value], limit: usize) -> Vec<Value> {
        szkic::uloz(silnik, wybrane, limit)
    }

    fn trafia(&self, sciezka: &str, wzor: &[String]) -> Result<bool, Self::Blad> {
        Ok(wzor
            .iter()
            .any(|w| sciezka == w.as_str() || sciezka.split_once('#').is_some_and(|(baza, _)| baza == w.as_str())))
    }

    fn wiersz_pliku(&self, ix: &mut Self::Indeks, sciezka: &str) -> Result<Option<WierszPliku>, Self::Blad> {
        let db = ix.baza()?;
        let row = db
            .query_row(
                "SELECT sciezka, tytul, streszczenie, typ, status FROM pliki WHERE sciezka = ?",
                params![sciezka],
                |r| {
                    Ok(WierszPliku {
                        sciezka: Value::String(row_str(r, 0)),
                        tytul: Value::String(row_str(r, 1)),
                        streszczenie: Value::String(row_str(r, 2)),
                        typ: Value::String(row_str(r, 3)),
                        status: Value::String(row_str(r, 4)),
                    })
                },
            )
            .optional()
            .map_err(blad_sqlite)?;
        Ok(row)
    }

    fn streszczenia(&self, ix: &mut Self::Indeks) -> Result<Vec<(Value, Value)>, Self::Blad> {
        let db = ix.baza()?;
        let mut stmt = db
            .prepare("SELECT sciezka, streszczenie FROM pliki")
            .map_err(blad_sqlite)?;
        let rows = stmt
            .query_map([], |r| Ok((Value::String(row_str(r, 0)), Value::String(row_str(r, 1)))))
            .map_err(blad_sqlite)?;
        Ok(rows.filter_map(Result::ok).collect())
    }

    fn policz(&self, ix: &mut Self::Indeks, tabela: &str) -> Result<i64, Self::Blad> {
        if !matches!(
            tabela,
            "pliki" | "wektory" | "wpisy" | "sekcje" | "linki" | "aliasy" | "klucze"
        ) {
            return Err(Blad::komunikat(Rodzaj::Sqlite, format!("nieznana tabela: {tabela}")));
        }
        let db = ix.baza()?;
        db.query_row(&format!("SELECT count(*) FROM {tabela}"), [], |r| r.get(0))
            .map_err(blad_sqlite)
    }

    fn silnik(&self, ix: &Self::Indeks) -> Result<String, Self::Blad> {
        Ok(ix.silnik.clone())
    }

    fn odswiez_wektory(&self, ix: &mut Self::Indeks, klient: &Self::Klient, czas_s: f64) -> Result<Value, Self::Blad> {
        ix.odswiez_wektory(klient, Some(czas_s), 0.0)
    }

    fn graf(&self, ix: &mut Self::Indeks) -> Result<Value, Self::Blad> {
        graf_indeksu(ix)
    }

    fn render_arsenal(&self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(mapa::render_arsenal(tekst))
    }

    fn rdzen_mapy(&self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(mapa::rdzen(tekst))
    }

    fn notatka_mapy(&self, tekst: &str, tytul: &str) -> Result<String, Self::Blad> {
        Ok(mapa::notatka(tekst, tytul))
    }

    fn stan_wektorow_instalacji(&self) -> Result<std::path::PathBuf, Self::Blad> {
        Ok(self.u.jarvo_dane().join("state"))
    }
}
