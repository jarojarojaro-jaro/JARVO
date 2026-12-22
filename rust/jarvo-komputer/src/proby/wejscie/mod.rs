//! Testowy styk starego wejścia Komputera (feature `proby`, tryb `proba-wejscie`).
//! Prawdziwe zasady (`jarvo_rdzen::infra_zasady`), ekran (`crate::wejscie::EkranNatywny`), dziennik,
//! porównania elementów (`KontekstCDP`) i X11 (`jarvo_rdzen::infra_okna`); Python tylko przekazuje dane
//! i atrapy testowe przez protokół JSON na stdin/stdout.

mod dostepnosc;
mod dziennik;
mod ekran;
mod kontekst;
mod most;
mod pomoc;
mod sesja;
#[path = "../../wejscie/x11.rs"]
mod x11;

use std::collections::HashMap;
use std::io::BufRead;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use base64::Engine as _;
use jarvo_rdzen::infra_zasady::{self, Werdykt};
use serde_json::{Map, Value, json};

use crate::wejscie::KontekstCDP;

use dostepnosc::DostepnoscProb;
use dziennik::DziennikProb;
use ekran::EkranProb;
use kontekst::KontekstProb;
use most::Most;
use pomoc::{
    Blad, klucz_json, klucz_z_value, liczba_f64, liczba_i64, liczba_i64_opcjonalna, liczba_u64,
    liczba_u64_opcjonalna, logiczna, mapa_elementow, tekst, tekst_opcjonalny, werdykt_json, werdykt_z_json,
};
use sesja::SesjaProb;

pub(crate) struct Stan {
    next: AtomicU64,
    next_sesja: AtomicU64,
    dzienniki: Mutex<HashMap<u64, Arc<DziennikProb>>>,
    ekrany: Mutex<HashMap<u64, Arc<EkranProb>>>,
    dostepnosci: Mutex<HashMap<u64, Arc<DostepnoscProb>>>,
    konteksty: Mutex<HashMap<u64, Arc<KontekstProb>>>,
    sesje: Mutex<HashMap<u64, Arc<SesjaProb>>>,
}

impl Stan {
    fn nowy() -> Self {
        Self {
            next: AtomicU64::new(0),
            next_sesja: AtomicU64::new(0),
            dzienniki: Mutex::new(HashMap::new()),
            ekrany: Mutex::new(HashMap::new()),
            dostepnosci: Mutex::new(HashMap::new()),
            konteksty: Mutex::new(HashMap::new()),
            sesje: Mutex::new(HashMap::new()),
        }
    }

    fn next_id(&self) -> u64 {
        self.next.fetch_add(1, Ordering::SeqCst) + 1
    }

    fn dziennik(&self, id: u64) -> Result<Arc<DziennikProb>, Blad> {
        self.dzienniki
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
            .ok_or_else(|| ("KeyError".to_owned(), format!("nie ma dziennika {id}")))
    }

    fn ekran(&self, id: u64) -> Result<Arc<EkranProb>, Blad> {
        self.ekrany
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
            .ok_or_else(|| ("KeyError".to_owned(), format!("nie ma ekranu {id}")))
    }

    fn dostepnosc(&self, id: u64) -> Result<Arc<DostepnoscProb>, Blad> {
        self.dostepnosci
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
            .ok_or_else(|| ("KeyError".to_owned(), format!("nie ma dostępności {id}")))
    }

    fn kontekst(&self, id: u64) -> Result<Arc<KontekstProb>, Blad> {
        self.konteksty
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
            .ok_or_else(|| ("KeyError".to_owned(), format!("nie ma kontekstu {id}")))
    }

    fn sesja(&self, id: u64) -> Result<Arc<SesjaProb>, Blad> {
        self.sesje
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(&id)
            .cloned()
            .ok_or_else(|| ("KeyError".to_owned(), format!("nie ma sesji {id}")))
    }

    fn zamknij(&self) {
        let sesje: Vec<Arc<SesjaProb>> = self
            .sesje
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .values()
            .cloned()
            .collect();
        for s in sesje {
            s.zamknij();
        }
    }
}

fn stale_json() -> Value {
    json!({
        "TAK": infra_zasady::TAK,
        "ODMOWA": infra_zasady::ODMOWA,
        "CZLOWIEK": infra_zasady::CZLOWIEK,
        "WSTRZYMANE": infra_zasady::WSTRZYMANE,
        "ZNACZNIK": infra_zasady::ZNACZNIK,
        "NIEZNANY": infra_zasady::nieznany(),
        "PROGRAM_PRZEGLADARKI": infra_zasady::PROGRAM_PRZEGLADARKI,
        "DOSTEPNE": infra_zasady::dostepne(),
        "DZIALANIA": infra_zasady::DZIALANIA,
        "ODCZYT": infra_zasady::ODCZYT,
        "WIDOK": infra_zasady::widok(),
        "EKRAN_SESJI": infra_zasady::ekran_sesji(),
        "INSTRUKCJE": infra_zasady::INSTRUKCJE,
        "WEWNETRZNE": crate::wejscie::WEWNETRZNE,
        "GRUPA": crate::wejscie::GRUPA,
        "METODY": crate::wejscie::METODY,
        "MAKS_ZADANIE": crate::wejscie::MAKS_ZADANIE,
        "LIMIT_DZIALAN": crate::wejscie::LIMIT_DZIALAN,
        "CZAS_MIGAWKI": crate::wejscie::CZAS_MIGAWKI,
        "ZAJETE_S": crate::wejscie::ZAJETE_S,
        "KOLEJKA_S": crate::wejscie::KOLEJKA_S,
        "MAKS_KOLEJKA": crate::wejscie::MAKS_KOLEJKA,
        "MAKS_STRACONYCH": crate::wejscie::MAKS_STRACONYCH,
        "MAKS_POWOD": crate::wejscie::MAKS_POWOD,
        "MAKS_PRZODKOWIE": crate::wejscie::MAKS_PRZODKOWIE,
    })
}

fn dekoduj(tekst: &str) -> Result<Vec<u8>, Blad> {
    base64::engine::general_purpose::STANDARD
        .decode(tekst.as_bytes())
        .map_err(|e| ("ValueError".to_owned(), e.to_string()))
}

fn ustaw_stale_sesji(s: &SesjaProb, msg: &Value) {
    let stale = msg.get("stale").and_then(Value::as_object);
    let limit = stale
        .and_then(|m| m.get("limit_dzialan"))
        .and_then(Value::as_u64)
        .map(|x| x as usize)
        .or_else(|| msg.get("limit_dzialan").and_then(Value::as_u64).map(|x| x as usize));
    let zajete = stale
        .and_then(|m| m.get("zajete_s"))
        .and_then(Value::as_f64)
        .or_else(|| msg.get("zajete_s").and_then(Value::as_f64));
    let czas = stale
        .and_then(|m| m.get("czas_migawki"))
        .and_then(Value::as_f64)
        .or_else(|| msg.get("czas_migawki").and_then(Value::as_f64));
    if limit.is_some() || zajete.is_some() || czas.is_some() {
        s.ustaw_stale(limit, zajete, czas);
    }
}

fn args_slownik(wiadomosc: &Value) -> Value {
    match wiadomosc.get("args") {
        Some(v) if v.is_object() => v.clone(),
        _ => json!({}),
    }
}

fn limity(wiadomosc: &Value) -> (usize, usize, usize) {
    let maks_przodkow = wiadomosc
        .get("maks_przodkow")
        .and_then(Value::as_u64)
        .map(|x| x as usize)
        .unwrap_or(crate::wejscie::MAKS_PRZODKOWIE);
    let maks_formularz = wiadomosc
        .get("maks_formularz")
        .and_then(Value::as_u64)
        .map(|x| x as usize)
        .unwrap_or(3000);
    let maks_dzieci = wiadomosc
        .get("maks_dzieci")
        .and_then(Value::as_u64)
        .map(|x| x as usize)
        .unwrap_or(500);
    (maks_przodkow, maks_formularz, maks_dzieci)
}

fn obsluz_zadanie(op: &str, msg: &Value, stan: &Arc<Stan>, most: &Arc<Most>) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(stale_json()),
        "werdykt" => {
            let decyzja = tekst(msg, "decyzja")?.to_owned();
            let kod = tekst_opcjonalny(msg, "kod");
            let powod = tekst_opcjonalny(msg, "powod");
            let cel = tekst_opcjonalny(msg, "cel");
            let dane = match msg.get("dane") {
                Some(v) if v.is_object() => v.clone(),
                _ => Value::Object(Map::new()),
            };
            Ok(werdykt_json(&Werdykt::nowy(decyzja, kod, powod, cel, dane)))
        }
        "wynik_odmowy" => {
            let w = werdykt_z_json(msg.get("werdykt"))?;
            Ok(infra_zasady::wynik_odmowy(&w))
        }
        "zasady_ocen" => {
            let ctx_id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(ctx_id)?;
            let nazwa = tekst(msg, "nazwa")?.to_owned();
            let args = args_slownik(msg);
            let mut maska = |t: &str| -> Result<String, crate::sterownik::Blad> { Ok(t.to_owned()) };
            match infra_zasady::ocen(&nazwa, &args, &*ctx, &mut maska) {
                Ok(w) => Ok(json!({"werdykt": werdykt_json(&w)})),
                Err(e) => Err(("RuntimeError".to_owned(), e.tekst)),
            }
        }
        "dziennik_nowy" => {
            let sciezka = PathBuf::from(tekst(msg, "sciezka")?);
            let id = stan.next_id();
            stan.dzienniki
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(DziennikProb::nowy(sciezka)));
            Ok(json!(id))
        }
        "dziennik_zapisz" => {
            let id = liczba_u64(msg, "dziennik_id")?;
            let d = stan.dziennik(id)?;
            d.zapisz(msg.get("wpis").cloned().unwrap_or(Value::Null));
            Ok(Value::Null)
        }
        "dziennik_ostatnie" => {
            let id = liczba_u64(msg, "dziennik_id")?;
            let d = stan.dziennik(id)?;
            Ok(Value::Array(d.ostatnie()))
        }
        "ekran_nowy" => {
            let plik = PathBuf::from(tekst(msg, "plik_pauzy")?);
            let zajete_s = liczba_f64(msg, "zajete_s", crate::wejscie::ZAJETE_S);
            let limit_dzialan = liczba_u64_opcjonalna(msg, "limit_dzialan")
                .map(|x| x as usize)
                .unwrap_or(crate::wejscie::LIMIT_DZIALAN);
            let czytaj = logiczna(msg, "czytaj_pauze", true);
            let id = stan.next_id();
            stan.ekrany
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(EkranProb::nowy(plik, zajete_s, limit_dzialan, czytaj)));
            Ok(json!(id))
        }
        "ekran_ustaw_stale" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            let zajete = liczba_f64(msg, "zajete_s", crate::wejscie::ZAJETE_S);
            let limit = liczba_u64_opcjonalna(msg, "limit_dzialan")
                .map(|x| x as usize)
                .unwrap_or(crate::wejscie::LIMIT_DZIALAN);
            e.ustaw_stale(zajete, limit);
            Ok(Value::Null)
        }
        "ekran_pauza" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            Ok(e.pauza_snapshot().unwrap_or(Value::Null))
        }
        "ekran_wstrzymane" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            Ok(Value::Bool(e.wstrzymane()))
        }
        "ekran_powod_pauzy" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            Ok(Value::String(e.powod_pauzy()))
        }
        "ekran_ustaw_pauze" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            let tak = logiczna(msg, "tak", false);
            let powod = msg.get("powod").cloned().unwrap_or(Value::Null);
            let kto = {
                let k = tekst_opcjonalny(msg, "kto");
                if k.is_empty() { "wlasciciel".to_owned() } else { k }
            };
            let rozmowa = msg.get("rozmowa").and_then(Value::as_str);
            e.ustaw_pauze(tak, Some(&powod), &kto, rozmowa)
                .map_err(|e| ("OSError".to_owned(), e))?;
            Ok(Value::Null)
        }
        "ekran_zajmij" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            let klucz = msg
                .get("klucz")
                .and_then(klucz_z_value)
                .ok_or_else(|| ("ValueError".to_owned(), "zły klucz ekranu".to_owned()))?;
            let opis = tekst_opcjonalny(msg, "opis");
            let widok = logiczna(msg, "widok", true);
            if let (Some(zajete), Some(limit)) = (
                msg.get("zajete_s").and_then(Value::as_f64),
                msg.get("limit_dzialan").and_then(Value::as_u64),
            ) {
                e.ustaw_stale(zajete, limit as usize);
            }
            Ok(e.zajmij(&klucz, &opis, widok).unwrap_or(Value::Null))
        }
        "ekran_zwolnij" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            let klucz = msg
                .get("klucz")
                .and_then(klucz_z_value)
                .ok_or_else(|| ("ValueError".to_owned(), "zły klucz ekranu".to_owned()))?;
            e.zwolnij(&klucz);
            Ok(Value::Null)
        }
        "ekran_limit" => {
            let id = liczba_u64(msg, "ekran_id")?;
            let e = stan.ekran(id)?;
            if let (Some(zajete), Some(limit)) = (
                msg.get("zajete_s").and_then(Value::as_f64),
                msg.get("limit_dzialan").and_then(Value::as_u64),
            ) {
                e.ustaw_stale(zajete, limit as usize);
            }
            Ok(Value::Bool(e.limit()))
        }
        "okna_x11_ekran" => match x11::x11_ekran() {
            Ok(Some((w, h))) => Ok(json!([w, h])),
            Ok(None) => Ok(Value::Null),
            Err(e) => Err(("RuntimeError".to_owned(), e)),
        },
        "okna_x11_geometria" => {
            let okno = liczba_u64(msg, "okno")?;
            match x11::x11_geometria(okno) {
                Ok(Some((x, y, w, h))) => Ok(json!([x, y, w, h])),
                Ok(None) => Ok(Value::Null),
                Err(e) => Err(("RuntimeError".to_owned(), e)),
            }
        }
        "okna_x11_na_wierzchu" => {
            let x = liczba_f64(msg, "x", 0.0);
            let y = liczba_f64(msg, "y", 0.0);
            let okno = liczba_u64(msg, "okno")?;
            match x11::x11_na_wierzchu(x, y, okno) {
                Ok(Some(v)) => Ok(Value::Bool(v)),
                Ok(None) => Ok(Value::Null),
                Err(e) => Err(("RuntimeError".to_owned(), e)),
            }
        }
        "kontekst_nowy" => {
            let ekran_id = liczba_u64_opcjonalna(msg, "ekran_id");
            let ekran = match ekran_id {
                Some(id) => Some(stan.ekran(id)?),
                None => None,
            };
            let ekran_token = liczba_u64_opcjonalna(msg, "ekran_token");
            let id = stan.next_id();
            let ctx = Arc::new(KontekstProb::nowy(
                Arc::clone(most),
                Some(id),
                ekran,
                ekran_token,
            ));
            stan.konteksty
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, ctx);
            Ok(json!(id))
        }
        "kontekst_zapamietaj" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let nazwa = tekst(msg, "nazwa")?;
            let args = args_slownik(msg);
            let sc = msg.get("sc").cloned().unwrap_or_else(|| json!({}));
            ctx.zapamietaj(nazwa, &args, &sc);
            Ok(Value::Null)
        }
        "kontekst_cel" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let nazwa = tekst(msg, "nazwa")?;
            let args = args_slownik(msg);
            let wynik = ctx.cel_teraz(nazwa, &args);
            Ok(pomoc::oznacz_opcjonalny(wynik))
        }
        "kontekst_fokus" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let args = args_slownik(msg);
            let wynik = ctx.fokus_teraz(&args);
            Ok(pomoc::oznacz_opcjonalny(wynik))
        }
        "kontekst_wstrzymane" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            Ok(Value::Bool(ctx.wstrzymane_teraz()))
        }
        "kontekst_powod_pauzy" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            Ok(Value::String(ctx.powod_pauzy_teraz()))
        }
        "kontekst_pid_okna" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let okno = liczba_i64(msg, "okno")?;
            Ok(json!(ctx.pid_okna_teraz(okno)))
        }
        "kontekst_tytul" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let okno = liczba_i64(msg, "okno")?;
            Ok(Value::String(ctx.tytul_teraz(okno)))
        }
        "kontekst_aktywne_okno" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            Ok(json!(ctx.aktywne_okno_teraz()))
        }
        "kontekst_program" => {
            let id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(id)?;
            let pid = liczba_i64(msg, "pid")?;
            Ok(Value::String(ctx.program_teraz(pid)))
        }
        "kontekst_ten_sam" => {
            let stare = mapa_elementow(msg.get("stare").unwrap_or(&Value::Null));
            let nowe = mapa_elementow(msg.get("nowe").unwrap_or(&Value::Null));
            let indeks = liczba_i64(msg, "indeks")?;
            Ok(Value::Bool(KontekstCDP::ten_sam(&stare, &nowe, indeks)))
        }
        "kontekst_jedyny_taki" => {
            let stare = mapa_elementow(msg.get("stare").unwrap_or(&Value::Null));
            let nowe = mapa_elementow(msg.get("nowe").unwrap_or(&Value::Null));
            let indeks = liczba_i64(msg, "indeks")?;
            Ok(json!(KontekstCDP::jedyny_taki(&stare, &nowe, indeks)))
        }
        "kontekst_opis_zmiany" => {
            let stare = mapa_elementow(msg.get("stare").unwrap_or(&Value::Null));
            let nowe = mapa_elementow(msg.get("nowe").unwrap_or(&Value::Null));
            let indeks = liczba_i64(msg, "indeks")?;
            Ok(Value::String(KontekstCDP::opis_zmiany(&stare, &nowe, indeks)))
        }
        "dostepnosc_nowy" => {
            let id = stan.next_id();
            let d = Arc::new(DostepnoscProb::nowy(Arc::clone(most), id));
            stan.dostepnosci
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, d);
            Ok(json!(id))
        }
        "dostepnosc_ustaw_fokus" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let pid = liczba_i64(msg, "pid")?;
            let opis = msg.get("opis").cloned().unwrap_or(Value::Null);
            let acc = liczba_u64(msg, "acc")?;
            d.ustaw_fokus(pid, opis, acc);
            Ok(Value::Null)
        }
        "dostepnosc_usun_fokus" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let pid = liczba_i64(msg, "pid")?;
            d.usun_fokus(pid);
            Ok(Value::Null)
        }
        "dostepnosc_wyczysc_fokus" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            d.wyczysc_fokus();
            Ok(Value::Null)
        }
        "dostepnosc_opis" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let obj = liczba_u64(msg, "obj")?;
            d.opis(obj).map_err(|e| ("RuntimeError".to_owned(), e))
        }
        "dostepnosc_formularz" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let obj = liczba_u64(msg, "obj")?;
            let (maks_przodkow, maks_formularz, maks_dzieci) = limity(msg);
            match d.formularz(obj, maks_przodkow, maks_formularz, maks_dzieci) {
                Ok(wynik) => Ok(wynik.unwrap_or(Value::Null)),
                Err(e) => Err(("RuntimeError".to_owned(), e)),
            }
        }
        "dostepnosc_fokus" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let pid = liczba_i64_opcjonalna(msg, "pid");
            let (maks_przodkow, maks_formularz, maks_dzieci) = limity(msg);
            match d.fokus(pid, maks_przodkow, maks_formularz, maks_dzieci) {
                Ok(wynik) => Ok(pomoc::oznacz_opcjonalny(wynik)),
                Err(e) => Err(("RuntimeError".to_owned(), e)),
            }
        }
        "dostepnosc_w_glib" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let fn_token = liczba_u64(msg, "fn")?;
            let czas = liczba_f64(msg, "czas", 3.0);
            Ok(d.w_glib_fn(fn_token, czas))
        }
        "dostepnosc_zdarzenie" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let detail1 = liczba_i64(msg, "detail1")?;
            let source = liczba_u64(msg, "source")?;
            d.zdarzenie(detail1, source)
                .map_err(|e| ("RuntimeError".to_owned(), e))?;
            Ok(Value::Null)
        }
        "dostepnosc_w_punkcie" => {
            let id = liczba_u64(msg, "dostepnosc_id")?;
            let d = stan.dostepnosc(id)?;
            let pid = liczba_i64(msg, "pid")?;
            let x = liczba_f64(msg, "x", 0.0);
            let y = liczba_f64(msg, "y", 0.0);
            let ramka_v = msg.get("ramka").and_then(Value::as_array).ok_or_else(|| {
                ("TypeError".to_owned(), "brak ramki".to_owned())
            })?;
            if ramka_v.len() < 4 {
                return Err(("ValueError".to_owned(), "zła ramka".to_owned()));
            }
            let mut ramka = [0.0f64; 4];
            for (i, v) in ramka_v.iter().take(4).enumerate() {
                ramka[i] = v
                    .as_f64()
                    .ok_or_else(|| ("TypeError".to_owned(), "zła ramka".to_owned()))?;
            }
            let tytul = tekst_opcjonalny(msg, "tytul");
            let formularz = logiczna(msg, "formularz", false);
            let (maks_przodkow, maks_formularz, maks_dzieci) = limity(msg);
            Ok(d.w_punkcie(
                pid,
                x,
                y,
                &ramka,
                &tytul,
                formularz,
                maks_przodkow,
                maks_formularz,
                maks_dzieci,
            )
            .unwrap_or(Value::Null))
        }
        "sesja_nowy" => {
            let ctx_id = liczba_u64(msg, "ctx_id")?;
            let ctx = stan.kontekst(ctx_id)?;
            let ekran = match liczba_u64_opcjonalna(msg, "ekran_id") {
                Some(id) => Some(stan.ekran(id)?),
                None => None,
            };
            let dziennik = match liczba_u64_opcjonalna(msg, "dziennik_id") {
                Some(id) => Some(stan.dziennik(id)?),
                None => None,
            };
            let id = stan.next_id();
            let nr = stan.next_sesja.fetch_add(1, Ordering::SeqCst) + 1;
            let sesja = Arc::new(SesjaProb::nowy(
                id,
                nr,
                Arc::clone(most),
                ctx,
                ekran,
                dziennik,
            ));
            stan.sesje
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, sesja);
            Ok(json!({"sesja_id": id, "nr": nr}))
        }
        "sesja_od_agenta" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            ustaw_stale_sesji(&s, msg);
            let linia = dekoduj(tekst(msg, "linia")?)?;
            s.od_agenta(&linia);
            Ok(Value::Null)
        }
        "sesja_od_agenta_wiele" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            ustaw_stale_sesji(&s, msg);
            let linie_v = msg.get("linie").and_then(Value::as_array).ok_or_else(|| {
                ("TypeError".to_owned(), "brak linii".to_owned())
            })?;
            let mut linie = Vec::with_capacity(linie_v.len());
            for l in linie_v {
                let tekst_l = l
                    .as_str()
                    .ok_or_else(|| ("TypeError".to_owned(), "zła linia".to_owned()))?;
                linie.push(dekoduj(tekst_l)?);
            }
            s.od_agenta_wiele(&linie);
            Ok(Value::Null)
        }
        "sesja_od_sterownika" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            let linia = dekoduj(tekst(msg, "linia")?)?;
            s.od_sterownika(&linia);
            Ok(Value::Null)
        }
        "sesja_klucz" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            Ok(klucz_json(&s.klucz_ekranu()))
        }
        "sesja_opis_ekranu" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            Ok(Value::String(s.opis_ekranu()))
        }
        "sesja_ekran_sesji" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            ustaw_stale_sesji(&s, msg);
            let nazwa = tekst(msg, "nazwa")?;
            Ok(match s.ekran_sesji(nazwa) {
                Some(w) => werdykt_json(&w),
                None => Value::Null,
            })
        }
        "sesja_zamknij" => {
            let id = liczba_u64(msg, "sesja_id")?;
            let s = stan.sesja(id)?;
            s.zamknij();
            Ok(Value::Null)
        }
        "swiezy_element" => {
            let nazwa = tekst(msg, "nazwa")?;
            let args = args_slownik(msg);
            let w = werdykt_z_json(msg.get("werdykt"))?;
            let czas = liczba_f64(msg, "czas_migawki", crate::wejscie::CZAS_MIGAWKI);
            let sesja_id = liczba_u64_opcjonalna(msg, "sesja_id");
            let s = match sesja_id {
                Some(id) => {
                    let s = stan.sesja(id)?;
                    s.ustaw_stale(None, None, Some(czas));
                    s
                }
                None => {
                    let ctx_id = liczba_u64(msg, "ctx_id")?;
                    let ctx = stan.kontekst(ctx_id)?;
                    let s = Arc::new(SesjaProb::nowy(
                        0,
                        0,
                        Arc::clone(most),
                        ctx,
                        None,
                        None,
                    ));
                    s.ustaw_stale(None, None, Some(czas));
                    s
                }
            };
            let (bez_zmian, w2, args2) = s.swiezy_element(nazwa, &args, w);
            Ok(json!({
                "bez_zmian": bez_zmian,
                "werdykt": werdykt_json(&w2),
                "args": args2,
            }))
        }
        _ => Err(("ValueError".to_owned(), format!("nieznana operacja {op}"))),
    }
}

pub(crate) fn main() -> i32 {
    let most = Most::nowy();
    let stan = Arc::new(Stan::nowy());
    let stdin = std::io::stdin();
    let mut reader = std::io::BufReader::new(stdin.lock());
    let mut linia = String::new();
    loop {
        linia.clear();
        match reader.read_line(&mut linia) {
            Ok(0) => break,
            Ok(_) => {}
            Err(_) => break,
        }
        let tekst = linia.trim();
        if tekst.is_empty() {
            continue;
        }
        let msg: Value = match serde_json::from_str(tekst) {
            Ok(v) => v,
            Err(_) => continue,
        };
        let typ = msg.get("typ").and_then(Value::as_str).unwrap_or("");
        if typ == "odpowiedz" || typ == "blad" {
            most.przyjmij_odpowiedz(&msg);
            continue;
        }
        if typ != "zadanie" {
            continue;
        }
        let op = msg.get("op").and_then(Value::as_str).unwrap_or("").to_owned();
        let id = msg.get("id").and_then(Value::as_u64).unwrap_or(0);
        if op == "koniec" {
            most.zamknij_pytania();
            stan.zamknij();
            most.odpowiedz(id, Value::Null);
            break;
        }
        let most2 = Arc::clone(&most);
        let stan2 = Arc::clone(&stan);
        let msg2 = msg.clone();
        let op2 = op.clone();
        let _ = std::thread::Builder::new()
            .name(format!("proba-wejscie-{op}"))
            .spawn(move || {
                let wynik = obsluz_zadanie(&op2, &msg2, &stan2, &most2);
                match wynik {
                    Ok(v) => most2.odpowiedz(id, v),
                    Err((rodzaj, tekst)) => most2.blad(id, &rodzaj, &tekst),
                }
            });
    }
    0
}
