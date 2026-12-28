//! Kawałki wiadomości właściciela, które są kopią wcześniejszych słów z panelu (`jarvo_fundament::wklejka`): skąd wziąć
//! te słowa i co z rozpoznania zapisać. Teksty z ostatnich dni leżą w pamięci panelu, a każda wiadomość dokłada nowe.

use std::collections::HashMap;
use std::fs::File;
use std::io::{BufRead, BufReader, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock, Mutex};

use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::wklejka::{self, Cytat, Zrodlo};
use jarvo_logika_panelu::hq_czytnik_omp::teksty_oddania;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci};
use jarvo_logika_panelu::hq_rozmowy::{Baza, BazaSqlite, BladSqlite, Rozmowy, Wartosc};
use serde_json::{Value, json};

const OKNO_S: f64 = 7.0 * 86_400.0;
/// Przy pierwszym czytaniu sesji omp tyle jej końca: ok. tygodnia pracy najdłuższej.
const OGON_SESJI: u64 = 128 << 20;
/// Rola stoi na początku linii sesji; wyniki narzędzi bywają megabajtowe i ich nie trzeba parsować.
const POCZATEK_LINII: usize = 600;
const ROLA: &[u8] = br#""role":"assistant""#;

#[derive(Default)]
struct Pamiec {
    // Porównanie trzyma poprzedni widok. Przy dopisywaniu kopiujemy tylko wskaźniki.
    teksty: Arc<Vec<Arc<Zrodlo>>>,
    /// Ostatni przeczytany wiersz `messages` agenta.
    hermes: HashMap<String, i64>,
    /// Miejsce, do którego przeczytana jest sesja omp.
    omp: HashMap<PathBuf, u64>,
    /// Najnowszy przeczytany wpis panelu.
    wpisy: f64,
}

static PAMIEC: LazyLock<Mutex<Pamiec>> = LazyLock::new(Mutex::default);

impl Pamiec {
    /// Dokłada to, co przybyło od ostatniego razu. Niedostępne źródło nic nie dokłada: wiadomość idzie wtedy bez cytatu.
    fn odswiez(&mut self, home: &Path, db: &Rozmowy<BazaSqlite>, teraz: f64) -> Vec<String> {
        let od = teraz - OKNO_S;
        let ile = self.teksty.len();
        let rozmowcy = db.rozmowcy(db.polaczenie(), false).unwrap_or_default();
        let pole =
            |r: &serde_json::Map<String, Value>, k: &str| r.get(k).and_then(Value::as_str).unwrap_or("").to_owned();
        let nazwy = rozmowcy
            .iter()
            .flat_map(|r| [pole(r, "nazwa"), pole(r, "nazwa_en")])
            .filter(|n| !n.is_empty())
            .collect();
        let sesje: HashMap<String, hq_omp_sesje::Wpis> = hq_omp_sesje::wpisy(home, None, &BrakZaleznosci)
            .unwrap_or_default()
            .into_iter()
            .collect();
        for r in &rozmowcy {
            let (nazwa, cel) = (pole(r, "nazwa"), pole(r, "cel"));
            if pole(r, "zaplecze") == "omp" {
                if let Some(plik) = sesje.get(&cel).and_then(|w| hq_omp_sesje::plik_sesji(w).ok()?) {
                    self.sesja_omp(&plik, &nazwa, od);
                }
            } else {
                let po = self.hermes.get(&cel).copied();
                if let Ok((ostatni, nowe)) = crate::czytnik::teksty_agenta(home, &cel, po, od) {
                    self.hermes.insert(cel, ostatni);
                    if !nowe.is_empty() {
                        Arc::make_mut(&mut self.teksty).extend(
                            nowe.iter()
                                .map(|(kiedy, t)| Arc::new(Zrodlo::nowe(Some(nazwa.clone()), *kiedy, t))),
                        );
                    }
                }
            }
        }
        for (kiedy, agenta, tekst) in teksty_wpisow(db.polaczenie(), self.wpisy.max(od)).unwrap_or_default() {
            self.wpisy = self.wpisy.max(kiedy);
            let z = Zrodlo::nowe(agenta.then(|| "Jarvo".to_owned()), kiedy, &tekst);
            Arc::make_mut(&mut self.teksty).push(Arc::new(z));
        }
        if self.teksty.len() != ile {
            let teksty = Arc::make_mut(&mut self.teksty);
            teksty.retain(|z| z.kiedy >= od);
            teksty.sort_by(|a, b| a.kiedy.total_cmp(&b.kiedy));
        }
        nazwy
    }

    fn sesja_omp(&mut self, plik: &Path, nazwa: &str, od: f64) {
        let Ok(mut f) = File::open(plik) else { return };
        let rozmiar = f.metadata().map_or(0, |m| m.len());
        let start = match self.omp.get(plik) {
            Some(od) if *od <= rozmiar => *od,
            _ => rozmiar.saturating_sub(OGON_SESJI),
        };
        if start == rozmiar || f.seek(SeekFrom::Start(start)).is_err() {
            return;
        }
        let mut f = BufReader::with_capacity(1 << 20, f);
        let (mut linia, mut przeczytane) = (Vec::new(), start);
        while let Ok(n) = f.read_until(b'\n', &mut linia) {
            if linia.last() != Some(&b'\n') {
                break; // linia jeszcze się pisze
            }
            przeczytane += n as u64;
            let poczatek = &linia[..linia.len().min(POCZATEK_LINII)];
            if poczatek.windows(ROLA.len()).any(|w| w == ROLA)
                && let Ok(w) = serde_json::from_slice::<Value>(&linia)
                && let Some(kiedy) = w["timestamp"]
                    .as_str()
                    .and_then(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
            {
                let kiedy = kiedy.timestamp_millis() as f64 / 1000.0;
                let czesci = w["message"]["content"]
                    .as_array()
                    .filter(|_| kiedy >= od)
                    .into_iter()
                    .flatten();
                for c in czesci {
                    let teksty = match c["type"].as_str() {
                        Some("text") => vec![c["text"].as_str().unwrap_or("").to_owned()],
                        Some("toolCall") => teksty_oddania(c["name"].as_str().unwrap_or(""), &c["arguments"]),
                        _ => continue,
                    };
                    if !teksty.is_empty() {
                        Arc::make_mut(&mut self.teksty).extend(
                            teksty
                                .iter()
                                .map(|t| Arc::new(Zrodlo::nowe(Some(nazwa.to_owned()), kiedy, t))),
                        );
                    }
                }
            }
            linia.clear();
        }
        self.omp.insert(plik.to_owned(), przeczytane);
    }
}

/// (chwila, czy agenta, tekst) wpisów panelu nowszych niż `po`: wiadomości właściciela bez wklejek, raporty i komunikaty.
fn teksty_wpisow(baza: &BazaSqlite, po: f64) -> Result<Vec<(f64, bool, String)>, BladSqlite> {
    let wynik = baza.zapytanie(
        "SELECT utworzony_at, rodzaj = 'system', COALESCE(json_extract(dane, '$.wlasne'), tekst) FROM wpisy \
         WHERE utworzony_at > ? ORDER BY utworzony_at",
        &[Wartosc::Real(po)],
    )?;
    let wiersze = wynik.wiersze.into_iter().filter_map(|w| match w.as_slice() {
        [Wartosc::Real(kiedy), Wartosc::Int(agenta), Wartosc::Text(t)] => Some((*kiedy, *agenta != 0, t.clone())),
        _ => None,
    });
    Ok(wiersze.collect())
}

/// Czyta teksty z ostatnich dni po starcie panelu, żeby pierwsza wiadomość na to nie czekała.
pub(crate) fn rozgrzej(home: &Path, db: &Rozmowy<BazaSqlite>) {
    PAMIEC
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .odswiez(home, db, chwila_teraz());
}

fn chwila_teraz() -> f64 {
    crate::teraz()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Wklejone kawałki tekstu, który właściciel właśnie pisze albo wysyła. `adresat`: nazwa rozmówcy, do którego idzie
/// wiadomość; sama krótka wklejka jego słów to wybór właściciela, a nie cytat.
pub(crate) fn rozpoznaj(home: &Path, db: &Rozmowy<BazaSqlite>, tekst: &str, adresat: Option<&str>) -> Vec<Cytat> {
    if !wklejka::moze_miec_cytat(tekst) {
        return Vec::new();
    }
    #[cfg(test)]
    testy::przed_porownaniem(home);
    let mut p = PAMIEC.lock().unwrap_or_else(|e| e.into_inner());
    let nazwy = p.odswiez(home, db, chwila_teraz());
    let teksty = p.teksty.clone();
    drop(p);
    wklejka::bez_wyboru(tekst, wklejka::rozpoznaj(tekst, &teksty, &nazwy), adresat)
}

/// Pola `dane` wpisu: cytaty z miejscem w jednostkach JavaScriptu (dla panelu) i same słowa właściciela (dla pamięci).
pub(crate) fn do_danych(tekst: &str, cytaty: &[Cytat]) -> [(String, Value); 2] {
    let utf16 = |i: usize| tekst[..i].encode_utf16().count();
    let lista = cytaty
        .iter()
        .map(|c| json!({"od": utf16(c.gdzie.start), "do": utf16(c.gdzie.end), "kto": c.kto, "kiedy": c.kiedy}))
        .collect();
    [
        ("cytaty".to_owned(), Value::Array(lista)),
        ("wlasne".to_owned(), Value::String(wklejka::bez_cytatow(tekst, cytaty))),
    ]
}

/// Nazwa rozmówcy wątku: agent dostaje swoje wklejone słowa jako „Twoje”.
pub(crate) fn nazwa_rozmowcy(db: &Rozmowy<BazaSqlite>, wid: &str) -> Option<String> {
    let r = db.rozmowca_watku(db.polaczenie(), wid).ok()??;
    r.get("nazwa")
        .filter(|n| prawdziwa(n))
        .and_then(Value::as_str)
        .map(str::to_owned)
}

/// Tekst dla agenta: cytaty z autorem i godziną, pod nimi słowa właściciela.
pub(crate) fn dla_agenta(home: &Path, tekst: &str, cytaty: &[Cytat], adresat: &str) -> String {
    let angielski = crate::aplikacja::wlasciciel_po_angielsku(home);
    wklejka::dla_agenta(tekst, cytaty, adresat, angielski, |kiedy| {
        let lokalna = |ts: f64| chrono::DateTime::from_timestamp(ts as i64, 0).map(|d| d.with_timezone(&chrono::Local));
        let (Some(d), Some(dzis)) = (lokalna(kiedy), lokalna(chwila_teraz())) else {
            return String::new();
        };
        let wzor = if d.date_naive() == dzis.date_naive() {
            "%H:%M"
        } else {
            "%d.%m, %H:%M"
        };
        d.format(wzor).to_string()
    })
}

#[cfg(test)]
pub(crate) mod testy {
    use super::*;
    use std::io::Write as _;

    type Wznow = std::sync::mpsc::Sender<()>;
    static PAUZY: LazyLock<Mutex<HashMap<PathBuf, tokio::sync::oneshot::Sender<Wznow>>>> =
        LazyLock::new(Mutex::default);

    pub(crate) fn zatrzymaj_porownanie(home: &Path) -> tokio::sync::oneshot::Receiver<Wznow> {
        let (tx, rx) = tokio::sync::oneshot::channel();
        PAUZY.lock().unwrap().insert(home.to_owned(), tx);
        rx
    }

    pub(super) fn przed_porownaniem(home: &Path) {
        let pauza = PAUZY.lock().unwrap().remove(home);
        if let Some(pauza) = pauza {
            let (tx, rx) = std::sync::mpsc::channel();
            pauza.send(tx).unwrap();
            let _ = rx.recv();
        }
    }

    fn linia(rola: &str, tekst: &str) -> String {
        let tresc = json!([{"type": "text", "text": tekst}]);
        let kiedy = chrono::DateTime::<chrono::Utc>::from(crate::teraz()).to_rfc3339();
        format!(
            "{{\"type\":\"message\",\"timestamp\":\"{kiedy}\",\"message\":{{\"role\":\"{rola}\",\"content\":{tresc}}}}}\n"
        )
    }

    #[test]
    fn sesja_omp_czyta_tylko_nowe_cale_linie_agenta() {
        let dom = tempfile::tempdir().unwrap();
        let plik = dom.path().join("s.jsonl");
        let (pierwsza, druga) = (
            linia("assistant", "Cennik gotowy."),
            linia("assistant", "Druga odpowiedź."),
        );
        std::fs::write(
            &plik,
            format!("{}{pierwsza}{}", linia("user", "zrób cennik"), &druga[..40]),
        )
        .unwrap();
        let mut p = Pamiec::default();
        p.sesja_omp(&plik, "Operator", 0.0);
        assert_eq!(p.teksty.len(), 1);
        let w_porownaniu = p.teksty.clone();
        let mut f = std::fs::OpenOptions::new().append(true).open(&plik).unwrap();
        f.write_all(&druga.as_bytes()[40..]).unwrap();
        p.sesja_omp(&plik, "Operator", 0.0);
        p.sesja_omp(&plik, "Operator", 0.0);
        assert_eq!(p.teksty.len(), 2);
        assert_eq!(w_porownaniu.len(), 1);
        assert!(Arc::ptr_eq(&w_porownaniu[0], &p.teksty[0]));
        assert!(
            p.teksty
                .iter()
                .all(|z| z.kto.as_deref() == Some("Operator") && z.kiedy > 1e9)
        );
    }

    #[test]
    fn miejsca_cytatow_liczone_jak_w_przegladarce() {
        let tekst = "zażółć 🎂 Tort bezowy z malinami czeka na zdjęcia do sklepu. ok";
        let zrodla = [Zrodlo::nowe(
            Some("Web".into()),
            5.0,
            "Tort bezowy z malinami czeka na zdjęcia do sklepu.",
        )];
        let [(_, cytaty), (_, wlasne)] = do_danych(tekst, &wklejka::rozpoznaj(tekst, &zrodla, &[]));
        assert_eq!(cytaty, json!([{"od": 10, "do": 60, "kto": "Web", "kiedy": 5.0}]));
        assert_eq!(wlasne, json!("zażółć 🎂\nok"));
    }
}
