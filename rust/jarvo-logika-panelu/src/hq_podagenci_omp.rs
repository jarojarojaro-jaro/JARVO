//! Podagenci sesji omp na żywo w panelu (docs/HQ.md „Podagenci omp”).

use std::collections::{BTreeSet, HashMap};
use std::ffi::OsStr;
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom};
use std::path::PathBuf;
use std::sync::{Arc, Mutex, MutexGuard};

use chrono::{DateTime, NaiveDateTime};
use serde_json::{Map, Number, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::zaokraglij;
use jarvo_fundament::system;

use crate::hq_konce_prac::{KoniecPracy, PONOW_S, StanKoncow, ZAPAS_S, ZWLOKA_S, tekst_odpowiedzi};
use crate::hq_opis_zlecenia::{opis_dalszy, opis_w_trakcie, opis_zlecenia};
use crate::hq_prace_w_tle::{Ochrona, Prace, Zrodlo};

/// Wspólny stan podagenta: rdzeń i obiekt Pythona widzą tę samą wartość.
pub(crate) type WspolnyPodagent = Arc<Mutex<Podagent>>;
/// Wspólny deskryptor inotify: zamknięcie z Pythona zamyka obserwację katalogu.
pub(crate) type WspolnyInotify = Arc<Mutex<Inotify>>;
/// Wspólny katalog podagentów: czujnik i obiekt Pythona widzą ten sam stan.
pub(crate) type WspolnyKatalog = Arc<Mutex<Katalog>>;

fn zablokuj<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

pub(crate) const GORACE_S: f64 = 600.0;
pub(crate) const ZIMNE_OBIEG_S: f64 = 1.0;
pub(crate) const PO_KONCU_S: f64 = 20.0;
pub(crate) const STARY_S: f64 = 6.0 * 3600.0;
pub(crate) const CISZA_S: f64 = 120.0;
pub(crate) const SPRAWDZ_S: f64 = 60.0;
pub(crate) const BEZ_PROC_S: f64 = 3.0 * 3600.0;
pub(crate) const ZIARNO_S: f64 = 2.0;
pub(crate) const OKNO_START: usize = 64 * 1024;
pub(crate) const OKNO_MAKS: usize = 4 * 1024 * 1024;
pub(crate) const GLOWA: usize = 4096;
pub(crate) const PRZOD: usize = 1024;
pub(crate) const TYL: usize = 4096;
/// Tyle razy pod rząd to samo polecenie z tymi samymi argumentami: podagent kręci się w kółko.
const POWTORZEN: u32 = 8;

pub(crate) const POMIN: [&str; 1] = ["changes"];
pub(crate) const KONIEC: [&str; 3] = ["gotowe", "przerwany", "blad"];

#[cfg(target_os = "linux")]
use libc::{
    IN_CREATE, IN_DELETE, IN_DELETE_SELF, IN_IGNORED, IN_MODIFY, IN_MOVE_SELF, IN_MOVED_FROM, IN_MOVED_TO,
    IN_Q_OVERFLOW,
};

/// `(i-węzeł, rozmiar, mtime_ns)` z `stat` transkryptu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Syg {
    pub ino: u64,
    pub rozmiar: i64,
    pub mtime_ns: i64,
}

pub(crate) fn liczba(v: f64) -> Value {
    Number::from_f64(v).map_or(Value::Null, Value::Number)
}

/// Tokeny i koszt (ceny API) zsumowane z wpisów `usage` transkryptu.
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub struct Zuzycie {
    pub wejscie: u64,
    pub wyjscie: u64,
    pub pamiec: u64,
    pub koszt: f64,
}

impl Zuzycie {
    /// Pole `usage` stoi na końcu wpisu asystenta; ostatnie wystąpienie, bo treść wiadomości może mieć własne.
    fn dodaj(&mut self, tyl: &[u8]) {
        let pole = b"\"usage\":";
        let Some(i) = memchr::memmem::rfind(tyl, pole) else {
            return;
        };
        let dane = &tyl[i + pole.len()..];
        let Some(Ok(u)) = serde_json::Deserializer::from_slice(dane).into_iter::<Value>().next() else {
            return;
        };
        let ile = |klucz: &str| u[klucz].as_u64().unwrap_or(0);
        self.wejscie += ile("input") + ile("cacheWrite");
        self.wyjscie += ile("output");
        self.pamiec += ile("cacheRead");
        self.koszt += u["cost"]["total"].as_f64().unwrap_or(0.0);
    }

    fn bez(&self, wczesniejsze: &Zuzycie) -> Zuzycie {
        Zuzycie {
            wejscie: self.wejscie.saturating_sub(wczesniejsze.wejscie),
            wyjscie: self.wyjscie.saturating_sub(wczesniejsze.wyjscie),
            pamiec: self.pamiec.saturating_sub(wczesniejsze.pamiec),
            koszt: (self.koszt - wczesniejsze.koszt).max(0.0),
        }
    }

    fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("wejscie".to_owned(), Value::from(self.wejscie));
        mapa.insert("wyjscie".to_owned(), Value::from(self.wyjscie));
        mapa.insert("pamiec".to_owned(), Value::from(self.pamiec));
        mapa.insert("koszt".to_owned(), liczba(zaokraglij(self.koszt, 4)));
        Value::Object(mapa)
    }
}

/// Widok podagenta do panelu: pola w kolejności słownika z Pythona.
#[derive(Debug, Clone, PartialEq)]
pub struct Widok {
    pub nazwa: String,
    pub stan: Option<String>,
    pub faza: String,
    pub narzedzie: String,
    /// Początek bieżącego zlecenia, a nie podagenta.
    pub od: Option<f64>,
    pub koniec: Option<f64>,
    pub model: Option<String>,
    pub poziom: Option<String>,
    /// Co robi, jednym zdaniem ze zlecenia.
    pub opis: String,
    /// Liczba kroków i zużycie bieżącego zlecenia; brak, gdy transkrypt nie był policzony od początku.
    pub licznik: Option<(u32, Zuzycie)>,
    /// Od powstania podagenta: start, kroki i zużycie; tylko gdy dostał dalsze zlecenie.
    pub razem: Option<(Option<f64>, u32, Zuzycie)>,
    /// Ostatni krok bieżącego zlecenia; samo czekanie (`wait`) nim nie jest.
    pub krok_at: Option<f64>,
    pub powtarza: bool,
}

impl Widok {
    pub(crate) fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("nazwa".to_owned(), Value::String(self.nazwa.clone()));
        mapa.insert(
            "stan".to_owned(),
            self.stan.as_ref().map_or(Value::Null, |s| Value::String(s.clone())),
        );
        mapa.insert("faza".to_owned(), Value::String(self.faza.clone()));
        mapa.insert("narzedzie".to_owned(), Value::String(self.narzedzie.clone()));
        mapa.insert("od".to_owned(), self.od.map_or(Value::Null, liczba));
        mapa.insert("koniec".to_owned(), self.koniec.map_or(Value::Null, liczba));
        if let Some(model) = &self.model {
            mapa.insert("model".to_owned(), Value::String(model.clone()));
            if let Some(poziom) = &self.poziom {
                mapa.insert("poziom".to_owned(), Value::String(poziom.clone()));
            }
        }
        if !self.opis.is_empty() {
            mapa.insert("opis".to_owned(), Value::String(self.opis.clone()));
        }
        if let Some((kroki, zuzycie)) = &self.licznik {
            mapa.insert("kroki".to_owned(), Value::from(*kroki));
            mapa.insert("zuzycie".to_owned(), zuzycie.json());
        }
        if let Some((od, kroki, zuzycie)) = &self.razem {
            mapa.insert(
                "razem".to_owned(),
                json!({"od": od.map_or(Value::Null, liczba), "kroki": kroki, "zuzycie": zuzycie.json()}),
            );
        }
        if let Some(krok_at) = self.krok_at {
            mapa.insert("krok_at".to_owned(), liczba(krok_at));
        }
        if self.powtarza {
            mapa.insert("powtarza".to_owned(), Value::Bool(true));
        }
        Value::Object(mapa)
    }
}

/// Koniec jednego biegu podagenta; wznowiony podagent ma następny bieg i następny koniec.
#[derive(Debug, Clone, PartialEq)]
pub struct KoniecBiegu {
    pub stan: &'static str,
    pub od: Option<f64>,
    pub kiedy: f64,
    pub wynik: String,
}

/// Dalsze zlecenie: kiedy przyszło i ile podagent miał już za sobą.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Dalsze {
    od: f64,
    kroki: u32,
    zuzycie: Zuzycie,
}

/// Stan jednego podagenta z ogona transkryptu.
#[derive(Debug, Clone, PartialEq)]
pub struct Podagent {
    pub nazwa: String,
    pub sciezka: String,
    pub syg: Option<Syg>,
    pub bajt: i64,
    pub stan: Option<String>,
    pub faza: String,
    pub narzedzie: String,
    pub od: Option<f64>,
    pub koniec: Option<f64>,
    pub ruch: f64,
    pub glowa: bool,
    pub zauwazony: f64,
    pub model: String,
    pub poziom: String,
    pub opis: String,
    pub kroki: u32,
    pub zuzycie: Zuzycie,
    pub dalsze: Option<Dalsze>,
    pub krok_at: Option<f64>,
    /// Ostatnie polecenie (skrót) i ile razy przyszło pod rząd.
    pub polecenie: (u64, u32),
    /// Skończył i jeszcze nic nie zrobił: następna wiadomość go budzi.
    pub po_koncu: bool,
    /// Licznik obejmuje cały transkrypt do `bajt`.
    pub policzone: bool,
    /// Zbierane są końce biegów po tej chwili; nieskończoność wyłącza zbieranie.
    pub konce_od: f64,
    pub konce: Vec<KoniecBiegu>,
    pub bieg_od: Option<f64>,
    /// Wznowiony bieg coś zrobił: sama wiadomość dopisana do uśpionego podagenta to jeszcze nie praca.
    pub bieg_ruszyl: bool,
}

impl Podagent {
    pub(crate) fn nowy(nazwa: String, sciezka: String) -> Self {
        Podagent {
            nazwa,
            sciezka,
            syg: None,
            bajt: 0,
            stan: None,
            faza: String::new(),
            narzedzie: String::new(),
            od: None,
            koniec: None,
            ruch: 0.0,
            glowa: false,
            zauwazony: 0.0,
            model: String::new(),
            poziom: String::new(),
            opis: String::new(),
            kroki: 0,
            zuzycie: Zuzycie::default(),
            dalsze: None,
            krok_at: None,
            polecenie: (0, 0),
            po_koncu: false,
            policzone: true,
            konce_od: f64::INFINITY,
            konce: Vec::new(),
            bieg_od: None,
            bieg_ruszyl: false,
        }
    }

    fn licz(&mut self, rola: &[u8], ln: &[u8]) {
        if rola == b"toolResult" {
            self.kroki += 1;
        } else if rola == b"assistant" {
            self.zuzycie.dodaj(ln);
        }
    }

    /// Ostatnia odpowiedź może się zaczynać przed oknem odczytu, nawet gdy mieści się w nim wyjście z sesji.
    fn policz_od_poczatku(&mut self, plik: &mut fs::File, rozmiar: i64) -> io::Result<()> {
        plik.rewind()?;
        let mut calosc = Podagent::nowy(String::new(), String::new());
        calosc.konce_od = self.konce_od;
        let mut dane = BufReader::with_capacity(1 << 16, plik.take(rozmiar as u64));
        let mut ln = Vec::new();
        while dane.read_until(b'\n', &mut ln)? > 0 {
            let Some(wpis) = ln.strip_suffix(b"\n") else { break };
            calosc.linia(wpis, self.ruch);
            calosc.bajt += ln.len() as i64;
            ln.clear();
        }
        if dane.get_ref().limit() != 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        calosc.ruch = self.ruch;
        *self = calosc;
        Ok(())
    }

    /// Jeden wpis transkryptu (pełna linia, bez `\n`) do stanu i do końców biegów.
    pub(crate) fn linia(&mut self, ln: &[u8], ruch: f64) {
        let pracowal = self.stan.as_deref() == Some("pracuje");
        let po_koncu = self.po_koncu;
        self.wpis(ln, ruch);
        let przod = &ln[..ln.len().min(PRZOD)];
        let Some((typ, rodzaj)) = dopasuj_typ(przod) else {
            return;
        };
        let wiadomosc = typ == b"custom_message" || (typ == b"message" && szukaj_rola(przod) == Some(b"user"));
        let dalsze = wiadomosc && self.dalsze_zlecenie(ln, po_koncu, ruch);
        if self.konce_od == f64::INFINITY {
            return;
        }
        let asystent = typ == b"message" && szukaj_rola(przod) == Some(b"assistant");
        let ruszyl = asystent || typ == b"session" || rodzaj == Some(b"tool_execution_start");
        if self.stan.as_deref() == Some("pracuje") {
            if !pracowal {
                self.nowy_bieg(szukaj_czas(przod).and_then(epoka).unwrap_or(ruch), asystent);
                self.bieg_ruszyl = false;
            }
            if dalsze {
                self.bieg_od = self.dalsze.map(|d| d.od);
            }
            self.bieg_ruszyl |= ruszyl;
            return;
        }
        // koniec biegu to odpowiedź asystenta albo zamknięcie sesji w trakcie pracy
        if !asystent && !pracowal {
            return;
        }
        if !pracowal {
            self.nowy_bieg(self.koniec.unwrap_or(ruch), true);
        }
        if asystent || self.bieg_ruszyl {
            let wynik = if asystent { tekst_odpowiedzi(ln) } else { String::new() };
            self.zapisz_koniec(self.koniec.unwrap_or(ruch), wynik);
        }
    }

    /// Bieg po końcu. Tura przerwana albo z błędem, która od razu rusza dalej (`ponowienie`: bez nowej wiadomości),
    /// to ciąg dalszy tego samego biegu.
    fn nowy_bieg(&mut self, kiedy: f64, ponowienie: bool) {
        if self
            .konce
            .last()
            .is_some_and(|k| k.stan != "gotowe" && kiedy - k.kiedy < ZWLOKA_S)
        {
            self.konce.pop();
        } else if !ponowienie {
            self.bieg_od = Some(kiedy);
        }
    }

    fn zapisz_koniec(&mut self, kiedy: f64, wynik: String) {
        let stan = match self.stan.as_deref() {
            Some("gotowe") => "gotowe",
            Some("blad") => "blad",
            _ => "przerwany",
        };
        if kiedy > self.konce_od {
            self.konce.push(KoniecBiegu {
                stan,
                od: self.bieg_od,
                kiedy,
                wynik,
            });
        }
    }

    /// Końce, których nic już nie cofnie: odpowiedź od razu, przerwanie i błąd po chwili bez dalszej pracy.
    fn wez_konce(&mut self, teraz: f64) -> Vec<KoniecBiegu> {
        let ile = self
            .konce
            .iter()
            .take_while(|k| k.stan == "gotowe" || teraz - k.kiedy >= ZWLOKA_S)
            .count();
        self.konce.drain(..ile).collect()
    }

    /// Tylko początek i koniec linii: pełny JSON czyta się dopiero na końcu biegu.
    fn wpis(&mut self, ln: &[u8], ruch: f64) {
        let przod = if ln.len() > PRZOD { &ln[..PRZOD] } else { ln };
        let Some((typ, rodzaj)) = dopasuj_typ(przod) else {
            return;
        };
        if typ == b"custom" {
            if rodzaj == Some(b"tool_execution_start".as_slice()) {
                let nazwa = szukaj_pola(przod, b"\"toolName\":", Some(64), dozwolone_narz, false)
                    .map(|b| String::from_utf8_lossy(b).into_owned());
                self.pracuje("narzedzie", nazwa);
                self.po_koncu = false;
                self.krok(ln, ruch);
                self.powtorka(ln);
            } else if rodzaj == Some(b"session_exit".as_slice()) && self.stan.as_deref() == Some("pracuje") {
                let zrodlo = if ln.len() <= TYL { ln } else { przod };
                let kiedy = match szukaj_czas(zrodlo) {
                    Some(g) => epoka(g),
                    None => Some(ruch),
                };
                self.koniec("przerwany", kiedy);
            }
            return;
        }
        if typ == b"custom_message" {
            self.pracuje("model", None);
            return;
        }
        if typ == b"model_change" {
            self.ustaw_model(ln);
            return;
        }
        if typ == b"thinking_level_change" {
            let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
            if let Some(m) = szukaj_pola(tyl, b"\"thinkingLevel\":", Some(12), |b| b.is_ascii_lowercase(), false) {
                self.poziom = String::from_utf8_lossy(m).into_owned();
            }
            return;
        }
        if typ == b"session_init" {
            self.zlecenie(ln);
            return;
        }
        if typ == b"session" {
            if self.od.is_none() {
                self.od = match szukaj_czas(przod) {
                    Some(g) => epoka(g),
                    None => None,
                };
            }
            self.glowa = true;
            if self.stan.is_none() {
                self.pracuje("model", None);
            }
            return;
        }
        if typ != b"message" {
            return;
        }
        let rola = szukaj_rola(przod).unwrap_or(b"");
        self.licz(rola, ln);
        if rola == b"toolResult" {
            self.krok(ln, ruch);
        }
        if rola != b"assistant" {
            if rola == b"toolResult" || rola == b"user" || rola == b"developer" || rola == b"bashExecution" {
                self.pracuje("model", None);
            }
            return;
        }
        // w całej linii: po `stopReason` model potrafi dopisać kilka tysięcy bajtów (Astra: zaszyfrowane myśli), a tekst
        // odpowiedzi nie podrobi pola, bo cudzysłowy w nim są poprzedzone ukośnikiem
        let stop = szukaj_pola(ln, b"\"stopReason\":", None, |b| b.is_ascii_alphabetic(), true).unwrap_or(b"");
        if stop == b"stop" || stop == b"aborted" || stop == b"error" {
            let kiedy = match szukaj_czas(przod) {
                Some(g) => epoka(g),
                None => Some(ruch),
            };
            let stan = if stop == b"stop" {
                "gotowe"
            } else if stop == b"aborted" {
                "przerwany"
            } else {
                "blad"
            };
            self.koniec(stan, kiedy);
        } else {
            self.po_koncu = false;
            self.pracuje("model", None);
        }
    }

    /// Początek albo wynik narzędzia; `wait` czeka tylko na własne prace w tle.
    fn krok(&mut self, ln: &[u8], ruch: f64) {
        let przod = &ln[..ln.len().min(PRZOD)];
        if szukaj_pola(przod, b"\"toolName\":", Some(64), dozwolone_narz, false) != Some(b"wait") {
            self.krok_at = Some(szukaj_czas(przod).and_then(epoka).unwrap_or(ruch));
        }
    }

    /// Liczy to samo polecenie pod rząd. Długie argumenty transkrypt ucina („…”), więc ich nie da się porównać.
    fn powtorka(&mut self, ln: &[u8]) {
        if self.narzedzie == "wait" {
            return;
        }
        let args = memchr::memmem::find(ln, b"\"args\":").and_then(|od| {
            let koniec = memchr::memmem::rfind(ln, b"},\"id\":")?;
            ln.get(od..koniec)
        });
        let Some(args) = args.filter(|a| memchr::memmem::find(a, "…".as_bytes()).is_none()) else {
            self.polecenie = (0, 0);
            return;
        };
        let mut skrot = DefaultHasher::new();
        (&self.narzedzie, args).hash(&mut skrot);
        let skrot = skrot.finish();
        let ile = if self.polecenie.0 == skrot { self.polecenie.1 } else { 0 };
        self.polecenie = (skrot, ile + 1);
    }

    /// Opis i model ze zlecenia; model tylko, gdy transkrypt nie podał go wcześniej.
    fn zlecenie(&mut self, ln: &[u8]) {
        let Ok(v) = serde_json::from_slice::<Value>(ln) else {
            return;
        };
        let pole = |k: &str| v[k].as_str().unwrap_or("");
        self.opis = opis_zlecenia(pole("task"), pole("context"));
        if self.model.is_empty() {
            let (model, poziom) = pole("resolvedModel")
                .split_once(':')
                .unwrap_or((pole("resolvedModel"), ""));
            self.model = model.to_owned();
            self.poziom = poziom.to_owned();
        }
    }

    /// Wiadomość, od której liczy się bieżące zlecenie: każda, która budzi podagenta po końcu, a w trakcie pracy
    /// tylko nowa robota od zlecającego. Krótka odpowiedź, pytanie o postęp i ogłoszenie do wszystkich nią nie są.
    fn dalsze_zlecenie(&mut self, ln: &[u8], po_koncu: bool, ruch: f64) -> bool {
        const OD_AGENTA: &str = "Incoming IRC message from agent `Main`:";
        const OD_RODZICA: &str = "<irc from=\"parent\"";
        let przod = &ln[..ln.len().min(PRZOD)];
        let ma = |znak: &[u8]| memchr::memmem::find(przod, znak).is_some();
        let zlecajacy = ma(OD_AGENTA.as_bytes()) || ma(b"<irc from=\\\"parent\\\"");
        if !zlecajacy && !(po_koncu && ma(b"Incoming IRC message from agent `")) {
            return false;
        }
        let Ok(v) = serde_json::from_slice::<Value>(ln) else {
            return false;
        };
        let tresc = if v["message"].is_object() {
            &v["message"]["content"]
        } else {
            &v["content"]
        };
        let tekst = match tresc {
            Value::String(s) => s.clone(),
            _ => tresc
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect::<Vec<_>>()
                .join("\n"),
        };
        let po = [OD_AGENTA, OD_RODZICA]
            .iter()
            .find_map(|z| tekst.split_once(z))
            .map_or("", |(_, r)| r);
        let po = po.split_once('\n').map_or(po, |(_, r)| r);
        let po = ["If response expected", "Sent while waiting", "</irc>"]
            .iter()
            .fold(po, |t, stopka| t.split(stopka).next().unwrap_or(t))
            .trim();
        let opis = if !zlecajacy || v["details"]["broadcast"] == true {
            String::new()
        } else {
            let z_polecenia = if po_koncu { opis_dalszy(po) } else { String::new() };
            if z_polecenia.is_empty() {
                opis_w_trakcie(po)
            } else {
                z_polecenia
            }
        };
        if opis.is_empty() && !po_koncu {
            return false;
        }
        if !opis.is_empty() {
            self.opis = opis;
        }
        // przy długiej treści czas stoi dopiero za nią
        let od = v["timestamp"]
            .as_str()
            .and_then(|c| epoka(c.as_bytes()))
            .unwrap_or(ruch);
        self.dalsze = Some(Dalsze {
            od,
            kroki: self.kroki,
            zuzycie: self.zuzycie,
        });
        self.krok_at = Some(od);
        true
    }

    pub(crate) fn ustaw_model(&mut self, ln: &[u8]) {
        let tyl = if ln.len() > TYL { &ln[ln.len() - TYL..] } else { ln };
        if let Some(m) = szukaj_pola(tyl, b"\"model\":", Some(80), dozwolone_model, false) {
            self.model = String::from_utf8_lossy(m).into_owned();
        }
    }

    pub(crate) fn pracuje(&mut self, faza: &str, narzedzie: Option<String>) {
        self.stan = Some("pracuje".to_string());
        self.faza = faza.to_string();
        self.koniec = None;
        self.zauwazony = 0.0;
        if let Some(n) = narzedzie {
            self.narzedzie = n;
        }
    }

    pub(crate) fn koniec(&mut self, stan: &str, kiedy: Option<f64>) {
        self.stan = Some(stan.to_string());
        self.faza.clear();
        self.koniec = kiedy;
        self.po_koncu = true;
    }

    pub(crate) fn widok(&self) -> Widok {
        let od = opcjonalne_round(self.dalsze.map(|d| d.od).or(self.od));
        let koniec = opcjonalne_round(self.koniec);
        let model = if self.model.is_empty() {
            None
        } else {
            Some(self.model.clone())
        };
        let poziom = if model.is_some() && !self.poziom.is_empty() {
            Some(self.poziom.clone())
        } else {
            None
        };
        Widok {
            nazwa: self.nazwa.clone(),
            stan: self.stan.clone(),
            faza: self.faza.clone(),
            narzedzie: self.narzedzie.clone(),
            od,
            koniec,
            model,
            poziom,
            opis: self.opis.clone(),
            licznik: self.policzone.then(|| match self.dalsze {
                Some(d) => (self.kroki - d.kroki, self.zuzycie.bez(&d.zuzycie)),
                None => (self.kroki, self.zuzycie),
            }),
            razem: self
                .dalsze
                .filter(|_| self.policzone)
                .map(|_| (opcjonalne_round(self.od), self.kroki, self.zuzycie)),
            krok_at: opcjonalne_round(self.krok_at),
            powtarza: self.polecenie.1 >= POWTORZEN,
        }
    }
}

fn opcjonalne_round(v: Option<f64>) -> Option<f64> {
    match v {
        Some(x) if x != 0.0 => Some(zaokraglij(x, 3)),
        _ => None,
    }
}

/// Pełne linie z kawałka i liczba bajtów do nich (z `\n`); `z_przodu` = kawałek zaczyna się w środku linii.
pub(crate) fn linie(dane: &[u8], z_przodu: bool) -> (Vec<Vec<u8>>, usize) {
    let Some(koniec) = dane.iter().rposition(|&b| b == b'\n') else {
        return (Vec::new(), 0);
    };
    let poczatek = if z_przodu {
        dane.iter().position(|&b| b == b'\n').map_or(0, |i| i + 1)
    } else {
        0
    };
    if poczatek > koniec {
        return (Vec::new(), koniec + 1);
    }
    let linie = dane[poczatek..koniec]
        .split(|&b| b == b'\n')
        .filter(|x| !x.is_empty())
        .map(|x| x.to_vec())
        .collect();
    (linie, koniec + 1)
}

/// Czas z wpisu omp (ISO 8601 z `Z` albo strefą; czas naiwny jako UTC).
pub(crate) fn epoka(surowy: &[u8]) -> Option<f64> {
    let tekst = std::str::from_utf8(surowy).ok()?;
    let czas = match DateTime::parse_from_rfc3339(tekst) {
        Ok(czas) => czas,
        Err(_) => NaiveDateTime::parse_from_str(tekst, "%Y-%m-%dT%H:%M:%S%.f")
            .or_else(|_| NaiveDateTime::parse_from_str(tekst, "%Y-%m-%dT%H:%M:%S"))
            .ok()?
            .and_utc()
            .fixed_offset(),
    };
    Some(czas.timestamp() as f64 + f64::from(czas.timestamp_subsec_nanos()) / 1_000_000_000.0)
}

fn znajdz_literal(dane: &[u8], od: usize, literal: &[u8]) -> Option<usize> {
    if literal.is_empty() {
        return Some(od.min(dane.len()));
    }
    if od >= dane.len() || dane.len() - od < literal.len() {
        return None;
    }
    dane[od..]
        .windows(literal.len())
        .position(|w| w == literal)
        .map(|i| i + od)
}

fn dopasuj_typ(przod: &[u8]) -> Option<(&[u8], Option<&[u8]>)> {
    let prefiks = b"{\"type\":";
    if !przod.starts_with(prefiks) {
        return None;
    }
    let mut i = prefiks.len();
    if przod.get(i) == Some(&b' ') {
        i += 1;
    }
    if przod.get(i) != Some(&b'"') {
        return None;
    }
    i += 1;
    let start = i;
    while i < przod.len() && (przod[i].is_ascii_lowercase() || przod[i] == b'_') {
        i += 1;
    }
    if i == start || przod.get(i) != Some(&b'"') {
        return None;
    }
    let typ = &przod[start..i];
    i += 1;
    let mut rodzaj = None;
    if przod.get(i) == Some(&b',') {
        let mut j = i + 1;
        if przod.get(j) == Some(&b' ') {
            j += 1;
        }
        let klucz = b"\"customType\":";
        if przod.get(j..).is_some_and(|r| r.starts_with(klucz)) {
            j += klucz.len();
            if przod.get(j) == Some(&b' ') {
                j += 1;
            }
            if przod.get(j) == Some(&b'"') {
                j += 1;
                let rstart = j;
                while j < przod.len() && (przod[j].is_ascii_alphabetic() || przod[j] == b'_') {
                    j += 1;
                }
                if j > rstart && przod.get(j) == Some(&b'"') {
                    rodzaj = Some(&przod[rstart..j]);
                }
            }
        }
    }
    Some((typ, rodzaj))
}

fn szukaj_rola(dane: &[u8]) -> Option<&[u8]> {
    let litera = b"\"message\":";
    let mut od = 0;
    while let Some(i) = znajdz_literal(dane, od, litera) {
        let mut j = i + litera.len();
        if dane.get(j) == Some(&b' ') {
            j += 1;
        }
        let rola_lit = b"{\"role\":";
        if dane.get(j..).is_some_and(|r| r.starts_with(rola_lit)) {
            j += rola_lit.len();
            if dane.get(j) == Some(&b' ') {
                j += 1;
            }
            if dane.get(j) == Some(&b'"') {
                j += 1;
                let start = j;
                while j < dane.len() && dane[j].is_ascii_alphabetic() {
                    j += 1;
                }
                if j > start && dane.get(j) == Some(&b'"') {
                    return Some(&dane[start..j]);
                }
            }
        }
        od = i + 1;
    }
    None
}

fn szukaj_pola<'a>(
    dane: &'a [u8],
    prefiks: &[u8],
    maks: Option<usize>,
    dozwolone: impl Fn(u8) -> bool,
    ostatnie: bool,
) -> Option<&'a [u8]> {
    let mut od = 0;
    let mut wynik = None;
    while let Some(i) = znajdz_literal(dane, od, prefiks) {
        let mut j = i + prefiks.len();
        if dane.get(j) == Some(&b' ') {
            j += 1;
        }
        if dane.get(j) == Some(&b'"') {
            j += 1;
            let start = j;
            let mut ile = 0usize;
            while j < dane.len() && dozwolone(dane[j]) {
                j += 1;
                ile += 1;
                if maks.is_some_and(|m| ile == m) {
                    break;
                }
            }
            if ile > 0 && dane.get(j) == Some(&b'"') {
                if ostatnie {
                    wynik = Some(&dane[start..j]);
                    od = j + 1;
                    continue;
                }
                return Some(&dane[start..j]);
            }
        }
        od = i + 1;
    }
    wynik
}

fn szukaj_czas(dane: &[u8]) -> Option<&[u8]> {
    let prefiksy: [&[u8]; 2] = [b"\"timestamp\":", b"\"recordedAt\":"];
    let mut od = 0;
    while od < dane.len() {
        let mut plen = None;
        for p in prefiksy {
            if dane[od..].starts_with(p) {
                plen = Some(p.len());
                break;
            }
        }
        if let Some(plen) = plen {
            let mut j = od + plen;
            if dane.get(j) == Some(&b' ') {
                j += 1;
            }
            if dane.get(j) == Some(&b'"') {
                j += 1;
                let start = j;
                if j + 11 <= dane.len()
                    && dane[j..j + 4].iter().all(u8::is_ascii_digit)
                    && dane[j + 4] == b'-'
                    && dane[j + 5].is_ascii_digit()
                    && dane[j + 6].is_ascii_digit()
                    && dane[j + 7] == b'-'
                    && dane[j + 8].is_ascii_digit()
                    && dane[j + 9].is_ascii_digit()
                    && dane[j + 10] == b'T'
                {
                    j += 11;
                    let tstart = j;
                    while j < dane.len() && matches!(dane[j], b'0'..=b'9' | b':' | b'.') {
                        j += 1;
                    }
                    if j > tstart {
                        if dane.get(j) == Some(&b'Z') {
                            j += 1;
                        }
                        if dane.get(j) == Some(&b'"') {
                            return Some(&dane[start..j]);
                        }
                    }
                }
            }
        }
        od += 1;
    }
    None
}

fn dozwolone_narz(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b':' | b'-')
}

fn dozwolone_model(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'/' | b':' | b'@' | b'-')
}

fn nazwa_ok(nazwa: &str) -> bool {
    let mut iter = nazwa.chars();
    let Some(pierwszy) = iter.next() else {
        return false;
    };
    if !pierwszy.is_ascii_alphabetic() {
        return false;
    }
    let mut ile = 1;
    for z in iter {
        if !(z.is_ascii_alphanumeric() || z == '_' || z == '-') {
            return false;
        }
        ile += 1;
        if ile > 64 {
            return false;
        }
    }
    true
}

pub(crate) struct InfoPliku {
    pub(crate) syg: Syg,
    pub(crate) ruch: f64,
}

#[cfg(unix)]
pub(crate) fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    let mtime_ns = meta.mtime() * 1_000_000_000 + meta.mtime_nsec();
    Ok(InfoPliku {
        syg: Syg {
            ino: meta.ino(),
            rozmiar: meta.size() as i64,
            mtime_ns,
        },
        ruch: meta.mtime() as f64 + meta.mtime_nsec() as f64 / 1e9,
    })
}

#[cfg(windows)]
pub(crate) fn stat_plik(sciezka: &str) -> io::Result<InfoPliku> {
    use system::windows::{informacje_pliku, zloz_u64};
    let info = informacje_pliku(std::path::Path::new(sciezka), true)?;
    let czas = info.ftLastWriteTime;
    let ft = i128::from(zloz_u64(czas.dwHighDateTime, czas.dwLowDateTime));
    let mtime_ns = ((ft - 116_444_736_000_000_000) * 100) as i64;
    Ok(InfoPliku {
        syg: Syg {
            ino: zloz_u64(info.nFileIndexHigh, info.nFileIndexLow),
            rozmiar: zloz_u64(info.nFileSizeHigh, info.nFileSizeLow) as i64,
            mtime_ns,
        },
        ruch: mtime_ns as f64 / 1e9,
    })
}

#[cfg(unix)]
pub(crate) fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::unix::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    Ok(meta.mtime() * 1_000_000_000 + meta.mtime_nsec())
}

#[cfg(windows)]
pub(crate) fn stat_mtime_ns(sciezka: &str) -> io::Result<i64> {
    use std::os::windows::fs::MetadataExt;
    let meta = fs::metadata(sciezka)?;
    let ft = meta.last_write_time() as i128;
    Ok(((ft - 116_444_736_000_000_000i128) * 100) as i64)
}

fn sciezka_transkryptu(katalog: &str, nazwa: &str) -> String {
    let plik = format!("{nazwa}.jsonl");
    system::join(OsStr::new(katalog), OsStr::new(&plik))
        .to_string_lossy()
        .into_owned()
}

fn nazwy_katalogu(katalog: &str) -> Option<Vec<String>> {
    let wejscie = fs::read_dir(katalog).ok()?;
    let mut nazwy = Vec::new();
    for element in wejscie {
        nazwy.push(element.ok()?.file_name().to_string_lossy().into_owned());
    }
    Some(nazwy)
}

fn czytaj_bajty(plik: &mut fs::File, start: usize, ile: usize) -> io::Result<Vec<u8>> {
    plik.seek(SeekFrom::Start(start as u64))?;
    let mut dane = vec![0; ile];
    plik.read_exact(&mut dane)?;
    Ok(dane)
}

/// Nowe linie transkryptu, gdy plik się zmienił: `Some(czy zmienił się widok)`, bez zmiany pliku `None`.
pub(crate) fn odswiez(p: &mut Podagent) -> io::Result<Option<bool>> {
    odswiez_plik(p, stat_plik(&p.sciezka)?)
}

fn odswiez_plik(p: &mut Podagent, info: InfoPliku) -> io::Result<Option<bool>> {
    let syg = info.syg;
    if p.syg == Some(syg) {
        return Ok(None);
    }
    let mut plik = fs::File::open(&p.sciezka)?;
    let od_nowa = p.syg.is_none_or(|s| s.ino != syg.ino) || syg.rozmiar < p.bajt;
    let przed = p.widok();
    if od_nowa || syg.rozmiar - p.bajt > OKNO_MAKS as i64 || !p.policzone {
        let mut nowy = Podagent::nowy(String::new(), String::new());
        nowy.bajt = -1;
        nowy.konce_od = p.konce_od;
        czytaj_podagenta(&mut nowy, &mut plik, info)?;
        if !nowy.policzone && (matches!(nowy.stan.as_deref(), None | Some("pracuje")) || nowy.ruch > nowy.konce_od) {
            nowy.policz_od_poczatku(&mut plik, syg.rozmiar)?;
        }
        if !nowy.glowa && nowy.stan.is_some() {
            glowa_podagenta(&mut nowy, &mut plik)?;
        }
        nowy.nazwa = std::mem::take(&mut p.nazwa);
        nowy.sciezka = std::mem::take(&mut p.sciezka);
        nowy.zauwazony = p.zauwazony;
        *p = nowy;
    } else {
        czytaj_podagenta(p, &mut plik, info)?;
    }
    p.syg = Some(syg);
    Ok(Some(p.widok() != przed))
}

fn czytaj_podagenta(p: &mut Podagent, plik: &mut fs::File, info: InfoPliku) -> io::Result<()> {
    let rozmiar = info.syg.rozmiar as usize;
    let mut start = usize::try_from(p.bajt).unwrap_or_else(|_| rozmiar.saturating_sub(OKNO_START));
    let dane = czytaj_bajty(plik, start, rozmiar - start)?;
    let (mut wpisy, mut ile) = linie(&dane, p.bajt < 0 && start > 0);
    if p.bajt < 0 {
        if wpisy.is_empty() && start > 0 {
            start = rozmiar.saturating_sub(OKNO_MAKS);
            let dane = czytaj_bajty(plik, start, rozmiar - start)?;
            (wpisy, ile) = linie(&dane, start > 0);
        }
        p.policzone = start == 0;
    }
    p.ruch = info.ruch;
    for ln in wpisy {
        p.linia(&ln, p.ruch);
    }
    p.bajt = (start + ile) as i64;
    Ok(())
}

fn glowa_podagenta(p: &mut Podagent, plik: &mut fs::File) -> io::Result<()> {
    plik.rewind()?;
    let mut dane = Vec::new();
    plik.take((p.bajt as u64).min(GLOWA as u64)).read_to_end(&mut dane)?;
    p.glowa = true;
    let czesci: Vec<&[u8]> = if dane.len() == GLOWA {
        let mut podzielone: Vec<&[u8]> = dane.split(|&b| b == b'\n').collect();
        podzielone.pop();
        podzielone
    } else {
        dane.split(|&b| b == b'\n').collect()
    };
    for ln in czesci {
        let przod = if ln.len() > PRZOD { &ln[..PRZOD] } else { ln };
        let typ = dopasuj_typ(przod).map_or(b"".as_slice(), |(t, _)| t);
        if typ == b"session"
            && let Some(c) = szukaj_czas(przod)
        {
            p.od = epoka(c);
        } else if typ == b"model_change" && p.model.is_empty() {
            p.ustaw_model(ln);
        }
    }
    Ok(())
}

fn sprawdz_jednego(
    uchwyt: &WspolnyPodagent,
    gorace: &mut Vec<(String, WspolnyPodagent)>,
    zimne: &mut Vec<String>,
) -> io::Result<bool> {
    let mut p = zablokuj(uchwyt);
    let Some(zmiana) = odswiez(&mut p)? else {
        return Ok(false);
    };
    if !gorace.iter().any(|(n, _)| n == &p.nazwa) {
        gorace.push((p.nazwa.clone(), Arc::clone(uchwyt)));
        zimne.retain(|n| n != &p.nazwa);
    }
    Ok(zmiana)
}

/// Zmiany plików jednego katalogu przez inotify (Linux, libc).
#[derive(Debug)]
pub struct Inotify {
    fd: i32,
}

impl Inotify {
    #[cfg(target_os = "linux")]
    pub(crate) fn nowy(katalog: &str) -> Result<Self, Blad> {
        // SAFETY: wywołanie systemowe inotify_init1 bez wskaźników.
        let fd = unsafe { libc::inotify_init1(libc::O_NONBLOCK | libc::O_CLOEXEC) };
        if fd < 0 {
            let e = io::Error::last_os_error();
            let kod = e.raw_os_error().unwrap_or(0);
            return Err(Blad::komunikat(Rodzaj::System, format!("[Errno {kod}] inotify_init1")));
        }
        let maska = IN_MODIFY | IN_MOVED_FROM | IN_MOVED_TO | IN_CREATE | IN_DELETE | IN_DELETE_SELF | IN_MOVE_SELF;
        let sciezka = match std::ffi::CString::new(katalog) {
            Ok(s) => s,
            Err(_) => {
                // SAFETY: deskryptor otwartego inotify.
                unsafe { libc::close(fd) };
                return Err(Blad::komunikat(Rodzaj::System, "[Errno 22] inotify_add_watch"));
            }
        };
        // SAFETY: fd i wskaźnik do napisu z NUL są poprawne.
        if unsafe { libc::inotify_add_watch(fd, sciezka.as_ptr(), maska) } < 0 {
            let e = io::Error::last_os_error();
            let kod = e.raw_os_error().unwrap_or(0);
            // SAFETY: deskryptor otwartego inotify.
            unsafe { libc::close(fd) };
            return Err(Blad::komunikat(
                Rodzaj::System,
                format!("[Errno {kod}] inotify_add_watch"),
            ));
        }
        Ok(Inotify { fd })
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn nowy(_katalog: &str) -> Result<Self, Blad> {
        Err(Blad::komunikat(Rodzaj::BrakAtrybutu, "inotify_init1"))
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn czytaj(&mut self) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>, String) {
        let mut zm = BTreeSet::new();
        let mut nowe = BTreeSet::new();
        let mut usun = BTreeSet::new();
        let mut tryb = String::new();
        if self.fd < 0 {
            return (zm, nowe, usun, "koniec".to_string());
        }
        let mut bufor = [0u8; 65536];
        loop {
            // SAFETY: bufor ma poprawny rozmiar, fd jest otwartym inotify.
            let n = unsafe { libc::read(self.fd, bufor.as_mut_ptr().cast(), bufor.len()) };
            if n < 0 {
                let e = io::Error::last_os_error();
                match e.raw_os_error() {
                    Some(libc::EAGAIN) => break,
                    Some(libc::EINTR) => continue,
                    _ => return (zm, nowe, usun, "koniec".to_string()),
                }
            }
            if n == 0 {
                break;
            }
            let dane = &bufor[..n as usize];
            let mut i = 0usize;
            while i + 16 <= dane.len() {
                let maska = u32::from_ne_bytes(dane[i + 4..i + 8].try_into().unwrap_or([0; 4]));
                let nlen = u32::from_ne_bytes(dane[i + 12..i + 16].try_into().unwrap_or([0; 4]));
                let od = i + 16;
                let do_ = od.saturating_add(nlen as usize).min(dane.len());
                let mut nazwa = &dane[od..do_];
                while nazwa.last() == Some(&0) {
                    nazwa = &nazwa[..nazwa.len() - 1];
                }
                i = od.saturating_add(nlen as usize);
                if maska & (IN_DELETE_SELF | IN_MOVE_SELF | IN_IGNORED) != 0 {
                    tryb = "koniec".to_string();
                } else if maska & IN_Q_OVERFLOW != 0 && tryb.is_empty() {
                    tryb = "przeglad".to_string();
                } else if let Some(baza) = nazwa.strip_suffix(b".jsonl") {
                    let s = String::from_utf8_lossy(baza).into_owned();
                    if maska & (IN_DELETE | IN_MOVED_FROM) != 0 {
                        usun.insert(s.clone());
                        nowe.remove(&s);
                    } else if maska & (IN_CREATE | IN_MOVED_TO) != 0 {
                        nowe.insert(s.clone());
                        usun.remove(&s);
                    } else {
                        zm.insert(s);
                    }
                }
            }
        }
        (zm, nowe, usun, tryb)
    }

    #[cfg(target_os = "linux")]
    pub(crate) fn zamknij(&mut self) {
        if self.fd >= 0 {
            // SAFETY: fd jest otwartym deskryptorem inotify.
            unsafe { libc::close(self.fd) };
            self.fd = -1;
        }
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn czytaj(&mut self) -> (BTreeSet<String>, BTreeSet<String>, BTreeSet<String>, String) {
        (BTreeSet::new(), BTreeSet::new(), BTreeSet::new(), "koniec".to_string())
    }

    #[cfg(not(target_os = "linux"))]
    pub(crate) fn zamknij(&mut self) {
        self.fd = -1;
    }
}

impl Drop for Inotify {
    fn drop(&mut self) {
        self.zamknij();
    }
}

/// Podagenci jednej sesji omp: katalog `<plik sesji bez .jsonl>/`.
#[derive(Debug)]
pub struct Katalog {
    pub katalog: String,
    pub proc: Option<PathBuf>,
    pub inotify: bool,
    pub in_: Option<WspolnyInotify>,
    ponow: BTreeSet<String>,
    pub jest: bool,
    pub mtime: Option<i64>,
    pub przeglad_t: f64,
    pub podagenci: Vec<(String, WspolnyPodagent)>,
    pub gorace: Vec<(String, WspolnyPodagent)>,
    pub zimne: Vec<String>,
    pub zimne_i: usize,
    pub zimne_t: Option<f64>,
    pub lista: Vec<Widok>,
    pub wygasa: Option<f64>,
    pub sprawdzone: f64,
    pub pid: Option<i64>,
    /// Końce biegów po tej chwili trafiają do rozmowy.
    pub konce_od: f64,
}

impl Katalog {
    pub(crate) fn nowy(katalog: String, proc: Option<PathBuf>, inotify: bool) -> Self {
        Katalog {
            katalog,
            proc: proc.filter(|p| p.is_dir()),
            inotify: inotify && cfg!(target_os = "linux"),
            in_: None,
            ponow: BTreeSet::new(),
            jest: false,
            mtime: None,
            przeglad_t: 0.0,
            podagenci: Vec::new(),
            gorace: Vec::new(),
            zimne: Vec::new(),
            zimne_i: 0,
            zimne_t: None,
            lista: Vec::new(),
            wygasa: None,
            sprawdzone: -SPRAWDZ_S,
            pid: None,
            konce_od: f64::INFINITY,
        }
    }

    /// Podagenci sesji, której końce biegów po `od` trafiają do rozmowy.
    pub(crate) fn z_koncami(katalog: String, proc: Option<PathBuf>, inotify: bool, od: f64) -> Self {
        let mut k = Self::nowy(katalog, proc, inotify);
        k.konce_od = od;
        k
    }

    fn nowy_podagent(&self, nazwa: &str) -> Podagent {
        let mut p = Podagent::nowy(nazwa.to_owned(), sciezka_transkryptu(&self.katalog, nazwa));
        p.konce_od = self.konce_od;
        p
    }

    /// Nowe końce biegów bezpośrednich podagentów.
    pub(crate) fn wez_konce(&mut self, teraz: f64) -> Vec<KoniecPracy> {
        let sesja = self.katalog.rsplit(['/', '\\']).next().unwrap_or("");
        let mut out = Vec::new();
        for (nazwa, uchwyt) in &self.podagenci {
            let mut p = zablokuj(uchwyt);
            if p.konce.is_empty() {
                continue;
            }
            for k in p.wez_konce(teraz) {
                let wynik = if k.wynik.trim().is_empty() && k.stan == "gotowe" {
                    fs::read_to_string(format!("{}.md", p.sciezka.trim_end_matches(".jsonl"))).unwrap_or_default()
                } else {
                    k.wynik
                };
                out.push(KoniecPracy {
                    klucz: format!("koniec:{sesja}:{nazwa}:{}", (k.kiedy * 1000.0) as i64),
                    nazwa: nazwa.clone(),
                    opis: p.opis.clone(),
                    stan: k.stan.to_owned(),
                    od: k.od,
                    kiedy: k.kiedy,
                    kod: None,
                    wynik,
                });
            }
        }
        out
    }

    /// Ostatni zapis najdłużej milczącego podagenta, który jeszcze pracuje.
    fn najstarszy_ruch(&self) -> f64 {
        self.gorace
            .iter()
            .filter_map(|(_, u)| {
                let p = zablokuj(u);
                (p.stan.as_deref() == Some("pracuje")).then_some(p.ruch)
            })
            .fold(f64::INFINITY, f64::min)
    }

    /// Końce z sesji, której proces już nie obserwuje: kto w niej pracował, został zatrzymany.
    fn konce_dawnej_sesji(katalog: String, od: f64, teraz: f64) -> Vec<KoniecPracy> {
        let mut k = Self::z_koncami(katalog, None, false, od);
        k.odpytaj(teraz);
        for (_, uchwyt) in &k.gorace {
            let mut p = zablokuj(uchwyt);
            if p.stan.as_deref() == Some("pracuje") && p.bieg_ruszyl {
                let ruch = p.ruch;
                p.koniec("przerwany", Some(ruch));
                p.zapisz_koniec(ruch, String::new());
            }
        }
        k.wez_konce(f64::INFINITY)
    }

    /// Procesu, który prowadził podagenta, już nie ma.
    fn padl(p: &mut Podagent, teraz: f64) {
        let ruch = p.ruch;
        p.koniec("przerwany", Some(ruch));
        p.zauwazony = teraz;
        if p.bieg_ruszyl && ruch > p.konce_od {
            p.konce.push(KoniecBiegu {
                stan: "blad",
                od: p.bieg_od,
                kiedy: ruch,
                wynik: String::new(),
            });
        }
    }

    #[cfg(test)]
    pub(crate) fn lista(&self) -> &[Widok] {
        &self.lista
    }

    pub(crate) fn zamknij(&mut self) {
        if let Some(i) = self.in_.take() {
            zablokuj(&i).zamknij();
        }
    }

    fn znajdz_idx(&self, nazwa: &str) -> Option<usize> {
        self.podagenci.iter().position(|(n, _)| n == nazwa)
    }

    fn znajdz_uchwyt(&self, nazwa: &str) -> Option<WspolnyPodagent> {
        self.znajdz_idx(nazwa).map(|i| Arc::clone(&self.podagenci[i].1))
    }

    fn wstaw_podagenta(&mut self, nazwa: String, p: WspolnyPodagent) {
        if let Some(i) = self.znajdz_idx(&nazwa) {
            self.podagenci[i].1 = p;
        } else {
            self.podagenci.push((nazwa, p));
        }
    }

    fn usun_podagenta(&mut self, nazwa: &str) -> bool {
        if let Some(i) = self.znajdz_idx(nazwa) {
            self.podagenci.remove(i);
            true
        } else {
            false
        }
    }

    fn wstaw_goracego(&mut self, nazwa: String, p: WspolnyPodagent) {
        if let Some((_, stary)) = self.gorace.iter_mut().find(|(n, _)| n == &nazwa) {
            *stary = p;
        } else {
            self.gorace.push((nazwa, p));
        }
    }

    fn usun_goracego(&mut self, nazwa: &str) -> bool {
        if let Some(i) = self.gorace.iter().position(|(n, _)| n == nazwa) {
            self.gorace.remove(i);
            true
        } else {
            false
        }
    }

    fn sprawdz_nazwa(&mut self, nazwa: &str, _teraz: f64) -> bool {
        let Some(p) = self.znajdz_uchwyt(nazwa) else {
            return false;
        };
        sprawdz_jednego(&p, &mut self.gorace, &mut self.zimne).unwrap_or_else(|_| {
            if self.in_.is_some() {
                self.ponow.insert(nazwa.to_owned());
            }
            false
        })
    }
    pub(crate) fn tik(&mut self, teraz: f64) -> bool {
        let zmiana = if self.in_.is_some() {
            self.zdarzenia(teraz)
        } else {
            self.odpytaj(teraz)
        };
        self.ochlodz(teraz);
        let zmiana = zmiana | self.martwi(teraz);
        if !zmiana && (self.wygasa.is_none() || self.wygasa.is_some_and(|w| teraz < w)) && self.jest {
            return false;
        }
        self.ustaw_liste(teraz)
    }

    pub(crate) fn zdarzenia(&mut self, teraz: f64) -> bool {
        let (mut zm, nowe, usun, tryb) = match self.in_.as_ref() {
            Some(i) => zablokuj(i).czytaj(),
            None => return self.odpytaj(teraz),
        };
        // Po błędzie odczytu kolejnego zdarzenia dla skończonej pracy może już nie być.
        zm.append(&mut self.ponow);
        if tryb == "koniec" {
            self.zamknij();
            return self.odpytaj(teraz);
        }
        if tryb == "przeglad" {
            let a = self.przeglad(teraz);
            let b = self.wszystkie(teraz);
            return a | b;
        }
        let mut zmiana = false;
        for n in usun {
            if self.usun_podagenta(&n) {
                zmiana |= self.usun_goracego(&n);
                self.zimne.retain(|x| x != &n);
            }
        }
        for n in nowe {
            if !nazwa_ok(&n) || n == POMIN[0] {
                continue;
            }
            if let Some(p) = self.znajdz_uchwyt(&n) {
                // Nowy plik może dostać ten sam numer i-węzła po usuniętym.
                zablokuj(&p).syg = None;
            } else {
                let p = Arc::new(Mutex::new(self.nowy_podagent(&n)));
                self.wstaw_podagenta(n.clone(), Arc::clone(&p));
                self.wstaw_goracego(n.clone(), p);
            }
            zm.insert(n);
        }
        for n in zm {
            if self.znajdz_uchwyt(&n).is_some() {
                zmiana |= self.sprawdz_nazwa(&n, teraz);
            }
        }
        zmiana
    }

    pub(crate) fn wszystkie(&mut self, teraz: f64) -> bool {
        let nazwy: Vec<String> = self.podagenci.iter().map(|(n, _)| n.clone()).collect();
        let mut zmiana = false;
        for n in nazwy {
            zmiana |= self.sprawdz_nazwa(&n, teraz);
        }
        zmiana
    }

    pub(crate) fn odpytaj(&mut self, teraz: f64) -> bool {
        let mt = match stat_mtime_ns(&self.katalog) {
            Ok(mt) => mt,
            Err(_) => {
                let byl = self.jest;
                self.podagenci.clear();
                self.gorace.clear();
                self.zimne.clear();
                self.mtime = None;
                self.jest = false;
                return byl;
            }
        };
        self.jest = true;
        if self.inotify {
            match Inotify::nowy(&self.katalog) {
                Ok(i) => self.in_ = Some(Arc::new(Mutex::new(i))),
                Err(_) => self.inotify = false,
            }
            if self.in_.is_some() {
                let a = self.przeglad(teraz);
                let b = self.wszystkie(teraz);
                return a | b;
            }
        }
        let mut zmiana = false;
        if self.mtime != Some(mt) || self.przeglad_t - (mt as f64) / 1e9 < ZIARNO_S {
            self.mtime = Some(mt);
            self.przeglad_t = teraz;
            zmiana = self.przeglad(teraz);
        }
        let gorace = self.gorace.clone();
        for (_, p) in gorace {
            zmiana |= sprawdz_jednego(&p, &mut self.gorace, &mut self.zimne).unwrap_or(false);
        }
        if !self.zimne.is_empty() {
            let n = self.zimne.len();
            let ile = match self.zimne_t {
                None => n,
                Some(t) => {
                    let wartosc = n as f64 * (teraz - t).max(0.0) / ZIMNE_OBIEG_S;
                    let c = wartosc.ceil() as i64;
                    (n as i64).min(c).max(0) as usize
                }
            };
            self.zimne_t = Some(teraz);
            for _ in 0..ile {
                if self.zimne.is_empty() {
                    break;
                }
                let len = self.zimne.len();
                self.zimne_i %= len;
                let nazwa = self.zimne[self.zimne_i].clone();
                self.zimne_i += 1;
                if self.znajdz_uchwyt(&nazwa).is_some() && !self.gorace.iter().any(|(g, _)| g == &nazwa) {
                    zmiana |= self.sprawdz_nazwa(&nazwa, teraz);
                }
                if self.zimne.is_empty() {
                    break;
                }
            }
        }
        zmiana
    }

    pub(crate) fn przeglad(&mut self, teraz: f64) -> bool {
        let Some(wejsciowe) = nazwy_katalogu(&self.katalog) else {
            return false;
        };
        let mut nazwy = BTreeSet::new();
        for n in wejsciowe {
            if let Some(baza) = n.strip_suffix(".jsonl")
                && nazwa_ok(baza)
                && baza != POMIN[0]
            {
                nazwy.insert(baza.to_string());
            }
        }
        let mut zmiana = false;
        let stare: Vec<String> = self
            .podagenci
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| !nazwy.contains(n))
            .collect();
        for n in stare {
            self.usun_podagenta(&n);
            zmiana |= self.usun_goracego(&n);
        }
        let nowe: Vec<String> = nazwy.into_iter().filter(|n| self.znajdz_uchwyt(n).is_none()).collect();
        for n in nowe {
            let sciezka = sciezka_transkryptu(&self.katalog, &n);
            let p = Arc::new(Mutex::new(self.nowy_podagent(&n)));
            self.wstaw_podagenta(n.clone(), Arc::clone(&p));
            match stat_plik(&sciezka) {
                Ok(info) => {
                    if teraz - info.ruch > STARY_S && info.ruch <= self.konce_od {
                        let mut p = zablokuj(&p);
                        p.syg = Some(info.syg);
                        p.bajt = info.syg.rozmiar;
                        p.policzone = false;
                        p.ruch = info.ruch;
                    } else {
                        self.wstaw_goracego(n.clone(), p);
                    }
                }
                Err(_) => continue,
            }
        }
        self.zimne = self
            .podagenci
            .iter()
            .map(|(n, _)| n.clone())
            .filter(|n| !self.gorace.iter().any(|(g, _)| g == n))
            .collect();
        self.zimne.sort();
        zmiana
    }

    pub(crate) fn ochlodz(&mut self, teraz: f64) {
        let do_przeniesienia: Vec<String> = self
            .gorace
            .iter()
            .filter_map(|(n, uchwyt)| {
                let p = zablokuj(uchwyt);
                if p.stan.as_deref() != Some("pracuje") && teraz - p.ruch > GORACE_S {
                    Some(n.clone())
                } else {
                    None
                }
            })
            .collect();
        for n in do_przeniesienia {
            if self.usun_goracego(&n) {
                self.zimne.push(n);
            }
        }
    }

    /// Podagent bez procesu nie dopisze już nic do transkryptu. Proces sesji trzyma transkrypty otwarte: jego koniec
    /// widać od razu, a gdy nie jest znany, po ciszy.
    pub(crate) fn martwi(&mut self, teraz: f64) -> bool {
        let proces_padl = match (&self.proc, self.pid) {
            (Some(proc), Some(pid)) => !proc.join(pid.to_string()).exists(),
            _ => false,
        };
        let szukaj = self.proc.is_some() && self.pid.is_none();
        let mut pracuja = Vec::new();
        let mut cisi = Vec::new();
        for (_, uchwyt) in &self.gorace {
            let p = zablokuj(uchwyt);
            if p.stan.as_deref() != Some("pracuje") {
                continue;
            }
            if szukaj {
                pracuja.push(p.sciezka.clone());
            }
            if proces_padl || teraz - p.ruch > CISZA_S {
                cisi.push(Arc::clone(uchwyt));
            }
        }
        if proces_padl {
            self.pid = None;
        } else if teraz - self.sprawdzone < SPRAWDZ_S {
            return false;
        }
        if !pracuja.is_empty() {
            self.sprawdzone = teraz;
            self.trzymane(&pracuja.into_iter().collect());
        }
        if cisi.is_empty() {
            return false;
        }
        self.sprawdzone = teraz;
        let mut zmiana = false;
        if self.proc.is_none() {
            for uchwyt in cisi {
                let mut p = zablokuj(&uchwyt);
                if teraz - p.ruch > BEZ_PROC_S {
                    Self::padl(&mut p, teraz);
                    zmiana = true;
                }
            }
            return zmiana;
        }
        let sciezki: BTreeSet<String> = cisi.iter().map(|p| zablokuj(p).sciezka.clone()).collect();
        let trzymane = self.trzymane(&sciezki);
        for uchwyt in cisi {
            let mut p = zablokuj(&uchwyt);
            if !trzymane.contains(&p.sciezka) {
                Self::padl(&mut p, teraz);
                zmiana = true;
            }
        }
        zmiana
    }

    pub(crate) fn fd(&self, pid: &str, sciezki: &BTreeSet<String>) -> BTreeSet<String> {
        let mut out = BTreeSet::new();
        let Some(proc_dir) = &self.proc else {
            return out;
        };
        let baza = proc_dir.join(pid).join("fd");
        let Ok(fds) = fs::read_dir(&baza) else {
            return out;
        };
        for fd in fds.flatten() {
            let Ok(cel) = fs::read_link(fd.path()) else {
                continue;
            };
            let cel = cel.to_string_lossy().into_owned();
            if sciezki.contains(&cel) {
                out.insert(cel);
            }
        }
        out
    }

    /// Transkrypty otwarte przez jakiś proces. Jądro podaje prawdziwą ścieżkę, a katalog sesji może być dowiązaniem.
    pub(crate) fn trzymane(&mut self, sciezki: &BTreeSet<String>) -> BTreeSet<String> {
        let prawdziwa =
            |s: &String| fs::canonicalize(s).map_or_else(|_| s.clone(), |p| p.to_string_lossy().into_owned());
        let otwarte = self.otwarte(&sciezki.iter().map(prawdziwa).collect());
        sciezki
            .iter()
            .filter(|s| otwarte.contains(&prawdziwa(s)))
            .cloned()
            .collect()
    }

    fn otwarte(&mut self, sciezki: &BTreeSet<String>) -> BTreeSet<String> {
        if let Some(pid) = self.pid {
            let out = self.fd(&pid.to_string(), sciezki);
            if out == *sciezki {
                return out;
            }
        }
        let mut out = BTreeSet::new();
        let Some(proc_dir) = &self.proc else {
            return sciezki.clone();
        };
        let pidy: Vec<String> = match fs::read_dir(proc_dir) {
            Ok(rd) => rd
                .filter_map(|e| e.ok())
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .filter(|x| !x.is_empty() && x.chars().all(|c| c.is_ascii_digit()))
                .collect(),
            Err(_) => return sciezki.clone(),
        };
        for pid in pidy {
            let jest = self.fd(&pid, sciezki);
            if !jest.is_empty() {
                if let Ok(p) = pid.parse::<i64>() {
                    self.pid = Some(p);
                }
                out.extend(jest);
                if out == *sciezki {
                    break;
                }
            }
        }
        out
    }

    pub(crate) fn ustaw_liste(&mut self, teraz: f64) -> bool {
        let mut lista = Vec::new();
        let mut wygasa: Option<f64> = None;
        let gorace = self.gorace.clone();
        for (_, uchwyt) in gorace {
            let p = zablokuj(&uchwyt);
            let Some(stan) = p.stan.as_deref() else {
                continue;
            };
            if KONIEC.contains(&stan) {
                let baza = match p.koniec {
                    Some(k) if k != 0.0 => k,
                    _ => p.ruch,
                };
                let kiedy = max_py(baza, p.zauwazony) + PO_KONCU_S;
                if kiedy <= teraz {
                    continue;
                }
                wygasa = Some(match wygasa {
                    None => kiedy,
                    Some(w) => min_py(w, kiedy),
                });
            }
            lista.push(p.widok());
        }
        lista.sort_by(|a, b| {
            let oa = a.od.filter(|v| *v != 0.0).unwrap_or(0.0);
            let ob = b.od.filter(|v| *v != 0.0).unwrap_or(0.0);
            oa.partial_cmp(&ob)
                .unwrap_or(std::cmp::Ordering::Equal)
                .then_with(|| a.nazwa.cmp(&b.nazwa))
        });
        self.wygasa = wygasa;
        if lista == self.lista {
            return false;
        }
        self.lista = lista;
        true
    }
}

fn max_py(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn min_py(a: f64, b: f64) -> f64 {
    if b < a { b } else { a }
}

/// Sygnatura katalogu sesji wpisu: ścieżka, id sesji, i-węzeł i mtime katalogu.
#[derive(Debug, Clone, PartialEq)]
pub struct SygKatalogu {
    pub sesje: String,
    pub sesja: String,
    pub ino: u64,
    pub mtime_ns: i64,
}

/// Stan rozmówcy dla panelu: lista podagentów i czas ostatniej zmiany.
#[derive(Debug, Clone, PartialEq)]
pub struct StanCzujnika {
    pub podagenci: Vec<Value>,
    pub podagenci_at: f64,
}

impl StanCzujnika {
    pub fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("podagenci".to_owned(), Value::Array(self.podagenci.clone()));
        mapa.insert("podagenci_at".to_owned(), liczba(self.podagenci_at));
        Value::Object(mapa)
    }
}

/// Zdarzenie `rozmowca.podagenci`.
#[derive(Debug, Clone, PartialEq)]
pub struct Zdarzenie {
    pub klucz: String,
    pub podagenci: Vec<Value>,
    pub at: f64,
}

impl Zdarzenie {
    pub fn json(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("klucz".to_owned(), Value::String(self.klucz.clone()));
        mapa.insert("podagenci".to_owned(), Value::Array(self.podagenci.clone()));
        mapa.insert("at".to_owned(), liczba(self.at));
        Value::Object(mapa)
    }
}

/// Błąd wywołania zwrotnego otoczenia czujnika z nazwą wyjątku Pythona.
pub trait BladOtoczenia {
    fn nazwa_wyjatku(&self) -> String;
}

/// Operacje otoczenia czujnika (panel albo atrapa w testach).
pub trait OtoczenieCzujnika: Ochrona {
    type Wpis;
    type Blad: BladOtoczenia;

    fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad>;
    fn czy_pominac(&mut self, w: &Self::Wpis) -> Result<bool, Self::Blad>;
    fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad>;
    fn sygnatura_katalogu(&mut self, w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad>;
    fn plik_sesji(&mut self, w: &Self::Wpis) -> Result<Option<String>, Self::Blad>;
    /// Rejestr prac w tle sesji (`<skrzynka>/w-tle`).
    fn katalog_prac(&mut self, w: &Self::Wpis) -> Option<PathBuf>;
    fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad>;
    fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    /// Stan końców rozmówcy z poprzedniego startu.
    fn stan_koncow(&mut self, klucz: &str) -> Result<Option<Value>, Self::Blad>;
    fn zapisz_stan_koncow(&mut self, klucz: &str, stan: &Value) -> Result<(), Self::Blad>;
    /// Wpis w rozmowie; `false`, gdy rozmówca nie ma jeszcze rozmowy. Powtórzony klucz niczego nie dodaje.
    fn dodaj_koniec(&mut self, klucz: &str, koniec: &KoniecPracy) -> Result<bool, Self::Blad>;
}

/// Podagenci sesji wszystkich rozmówców omp.
#[derive(Debug)]
pub struct Czujnik {
    pub prace: HashMap<String, Prace>,
    pub katalogi: HashMap<String, WspolnyKatalog>,
    pub pliki: HashMap<String, (Option<SygKatalogu>, Option<String>)>,
    pub stan: HashMap<String, StanCzujnika>,
    pub konce: HashMap<String, StanKoncow>,
}

impl Czujnik {
    pub fn nowy() -> Self {
        Czujnik {
            prace: HashMap::new(),
            katalogi: HashMap::new(),
            pliki: HashMap::new(),
            stan: HashMap::new(),
            konce: HashMap::new(),
        }
    }

    pub fn tik<O: OtoczenieCzujnika>(&mut self, teraz: f64, ot: &mut O) -> Result<Vec<Zdarzenie>, O::Blad> {
        let wpisy = ot.wpisy()?;
        let mut zdarzenia = Vec::new();
        let mut widziane = BTreeSet::new();
        for w in &wpisy {
            if ot.czy_pominac(w)? {
                continue;
            }
            let klucz = ot.klucz(w)?;
            widziane.insert(klucz.clone());
            let syg = ot.sygnatura_katalogu(w)?;
            let katalog = self.katalog_sesji(&klucz, syg, w, ot)?;
            if !self.konce.contains_key(&klucz) {
                let zapis = ot.stan_koncow(&klucz)?;
                self.konce.insert(klucz.clone(), StanKoncow::z_zapisu(zapis, teraz));
            }
            match self.krok(&klucz, w, teraz, katalog, ot) {
                Ok(nowe) => zdarzenia.extend(nowe),
                Err(e) => {
                    let tekst = format!("jarvo-hq: podagenci omp: {}", e.nazwa_wyjatku());
                    ot.log(&tekst)?;
                }
            }
            if let Err(e) = self.oddaj_konce(&klucz, teraz, ot) {
                ot.log(&format!("jarvo-hq: końce prac omp: {}", e.nazwa_wyjatku()))?;
            }
        }
        let mut klucze = BTreeSet::new();
        klucze.extend(self.katalogi.keys().cloned());
        klucze.extend(self.prace.keys().cloned());
        for klucz in klucze {
            if widziane.contains(&klucz) {
                continue;
            }
            if let Some(k) = self.katalogi.remove(&klucz) {
                zablokuj(&k).zamknij();
            }
            self.prace.remove(&klucz);
            self.konce.remove(&klucz);
            if let Some(z) = self.nadaj(&klucz, Vec::new(), teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
        }
        Ok(zdarzenia)
    }

    pub(crate) fn katalog_sesji<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        syg: Option<SygKatalogu>,
        w: &O::Wpis,
        ot: &mut O,
    ) -> Result<Option<String>, O::Blad> {
        if let Some((stary_syg, stary_katalog)) = self.pliki.get(klucz)
            && syg.is_some()
            && *stary_syg == syg
        {
            return Ok(stary_katalog.clone());
        }
        let plik = ot.plik_sesji(w)?;
        let katalog = match plik {
            Some(s) if s.ends_with(".jsonl") => Some(s[..s.len() - 6].to_string()),
            _ => None,
        };
        self.pliki.insert(klucz.to_string(), (syg, katalog.clone()));
        Ok(katalog)
    }

    fn krok<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        w: &O::Wpis,
        teraz: f64,
        katalog: Option<String>,
        ot: &mut O,
    ) -> Result<Vec<Zdarzenie>, O::Blad> {
        let mut zdarzenia = Vec::new();
        let (inni, mut zmiana) = self.prace_w_tle(klucz, w, teraz, ot)?;
        let Some(katalog) = katalog else {
            if self.katalogi.contains_key(klucz) {
                if let Some(k) = self.katalogi.remove(klucz) {
                    zablokuj(&k).zamknij();
                }
                zmiana = true;
            }
            if zmiana && let Some(z) = self.nadaj(klucz, inni, teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
            return Ok(zdarzenia);
        };
        let trzeba_nowy = match self.katalogi.get(klucz) {
            None => true,
            Some(k) => zablokuj(k).katalog != katalog,
        };
        if trzeba_nowy {
            if let Some(k) = self.katalogi.remove(klucz) {
                zablokuj(&k).zamknij();
            }
            let proc = ot.proc_katalogu()?;
            let konce = self.konce.entry(klucz.to_string()).or_default();
            if konce.katalog.as_deref() != Some(katalog.as_str()) {
                if let Some(dawny) = konce.katalog.replace(katalog.clone()) {
                    konce.dodaj(Katalog::konce_dawnej_sesji(dawny, konce.od, teraz));
                }
                konce.do_zapisu = true;
            }
            let nowy = Arc::new(Mutex::new(Katalog::z_koncami(katalog, proc, true, konce.od)));
            self.katalogi.insert(klucz.to_string(), nowy);
        }
        let zmiana_tik = {
            let Some(k) = self.katalogi.get(klucz) else {
                return Ok(zdarzenia);
            };
            let mut k = zablokuj(k);
            k.tik(teraz)
        };
        if zmiana_tik || zmiana || !self.stan.contains_key(klucz) {
            let mut podagenci: Vec<Value> = match self.katalogi.get(klucz) {
                Some(k) => zablokuj(k).lista.iter().map(Widok::json).collect(),
                None => Vec::new(),
            };
            for p in &mut podagenci {
                if let Some(Value::String(opis)) = p.get_mut("opis") {
                    *opis = ot.utajnij(opis);
                }
            }
            podagenci.extend(inni);
            if let Some(z) = self.nadaj(klucz, podagenci, teraz) {
                ot.nadaj("rozmowca.podagenci", &z)?;
                zdarzenia.push(z);
            }
        }
        Ok(zdarzenia)
    }

    /// Prace puszczone poza listą podagentów (osobne programy) w tym samym kształcie co podagenci.
    fn prace_w_tle<O: OtoczenieCzujnika>(
        &mut self,
        klucz: &str,
        w: &O::Wpis,
        teraz: f64,
        ot: &mut O,
    ) -> Result<(Vec<Value>, bool), O::Blad> {
        let Some(katalog) = ot.katalog_prac(w) else {
            let bylo = self.prace.remove(klucz).is_some_and(|p| !p.lista().is_empty());
            return Ok((Vec::new(), bylo));
        };
        if self.prace.get(klucz).is_none_or(|p| p.katalog() != katalog) {
            let proc = ot.proc_katalogu()?;
            let znane = self.konce.get(klucz).map_or_else(Vec::new, |k| k.prace.clone());
            let prace = Prace::nowe(katalog, proc, znane);
            self.prace.insert(klucz.to_string(), prace);
        }
        let Some(prace) = self.prace.get_mut(klucz) else {
            return Ok((Vec::new(), false));
        };
        let zmiana = prace.tik(teraz, ot);
        Ok((prace.lista().to_vec(), zmiana))
    }

    /// Nowe końce prac do rozmowy i zapis stanu. Koniec, którego nie udało się zapisać, czeka na następną próbę.
    fn oddaj_konce<O: OtoczenieCzujnika>(&mut self, klucz: &str, teraz: f64, ot: &mut O) -> Result<(), O::Blad> {
        let Some(stan) = self.konce.get_mut(klucz) else {
            return Ok(());
        };
        let mut najstarszy = f64::INFINITY;
        if let Some(k) = self.katalogi.get(klucz) {
            let mut k = zablokuj(k);
            stan.dodaj(k.wez_konce(teraz));
            if !stan.kolejka.is_empty() {
                najstarszy = k.najstarszy_ruch();
            }
        }
        if let Some(p) = self.prace.get_mut(klucz) {
            stan.dodaj(p.wez_konce());
            if let Some(zapis) = p.zapis() {
                stan.prace = zapis;
                stan.do_zapisu = true;
            }
        }
        if teraz < stan.ponow || (stan.kolejka.is_empty() && !stan.do_zapisu) {
            return Ok(());
        }
        stan.ponow = teraz + PONOW_S;
        while let Some(k) = stan.kolejka.first() {
            if !ot.dodaj_koniec(klucz, k)? {
                return Ok(());
            }
            let k = stan.kolejka.remove(0);
            let reszta = stan
                .kolejka
                .iter()
                .map(|x| x.kiedy)
                .fold(k.kiedy.min(najstarszy), f64::min);
            stan.od = stan.od.max(reszta - ZAPAS_S);
            stan.do_zapisu = true;
        }
        ot.zapisz_stan_koncow(klucz, &stan.zapis())?;
        stan.do_zapisu = false;
        stan.ponow = 0.0;
        Ok(())
    }

    /// Skąd czytać podgląd wiersza listy: `p.<nazwa>` to podagent, reszta to praca w tle.
    pub fn zrodlo(&self, klucz: &str, id: &str) -> Option<Zrodlo> {
        if let Some(nazwa) = id.strip_prefix("p.") {
            let k = zablokuj(self.katalogi.get(klucz)?);
            let p = k.znajdz_uchwyt(nazwa)?;
            let sciezka = PathBuf::from(&zablokuj(&p).sciezka);
            return Some(Zrodlo::Sesja(sciezka));
        }
        self.prace.get(klucz)?.zrodlo(id)
    }

    pub(crate) fn nadaj(&mut self, klucz: &str, lista: Vec<Value>, teraz: f64) -> Option<Zdarzenie> {
        let stary = self.stan.get(klucz).cloned();
        self.stan.insert(
            klucz.to_string(),
            StanCzujnika {
                podagenci: lista.clone(),
                podagenci_at: teraz,
            },
        );
        if stary.is_none() && lista.is_empty() {
            return None;
        }
        if stary.as_ref().is_some_and(|s| s.podagenci == lista) {
            return None;
        }
        Some(Zdarzenie {
            klucz: klucz.to_string(),
            podagenci: lista,
            at: teraz,
        })
    }

    pub fn stan(&self, klucz: &str) -> StanCzujnika {
        self.stan.get(klucz).cloned().unwrap_or(StanCzujnika {
            podagenci: Vec::new(),
            podagenci_at: 0.0,
        })
    }

    pub fn zamknij(&mut self) {
        for (_, k) in self.katalogi.drain() {
            zablokuj(&k).zamknij();
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use std::fs::{self, File, OpenOptions};
    use std::io::Write;
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};
    use std::time::{SystemTime, UNIX_EPOCH};

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct TempKatalog {
        sciezka: PathBuf,
    }

    impl TempKatalog {
        fn nowy(nazwa: &str) -> Self {
            let id = LICZNIK.fetch_add(1, Ordering::SeqCst);
            let sciezka =
                std::env::temp_dir().join(format!("jarvo-hq-podagenci-{}-{}-{}", std::process::id(), nazwa, id));
            let _ = fs::remove_dir_all(&sciezka);
            fs::create_dir_all(&sciezka).unwrap();
            TempKatalog { sciezka }
        }

        fn str(&self) -> String {
            self.sciezka.to_string_lossy().into_owned()
        }
    }

    impl Drop for TempKatalog {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.sciezka);
        }
    }

    fn teraz() -> f64 {
        SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
    }

    fn nowy_plik(katalog: &TempKatalog, nazwa: &str) -> PathBuf {
        let p = katalog.sciezka.join(format!("{nazwa}.jsonl"));
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"2026-11-28T21:06:40.000Z\",\"cwd\":\"/tmp\"}}"
        )
        .unwrap();
        p
    }

    fn dopisz(p: &Path, linia: &str) {
        let mut f = OpenOptions::new().append(true).open(p).unwrap();
        f.write_all(linia.as_bytes()).unwrap();
        f.write_all(b"\n").unwrap();
    }

    #[test]
    fn epoka_czyta_czas_omp_i_odrzuca_zle_formy() {
        let t = 1_795_900_000.0;
        assert!((epoka(b"2026-11-28T21:06:40.000Z").unwrap() - t).abs() < 1e-6);
        assert!((epoka(b"2026-11-28T22:06:40+01:00").unwrap() - t).abs() < 1e-6);
        assert!((epoka(b"2026-11-28T21:06:40.123").unwrap() - (t + 0.123)).abs() < 1e-6);
        assert_eq!(epoka(b"2026-W47-6"), None);
        assert_eq!(epoka(b"2026-11-28T21.5"), None);
        assert_eq!(epoka(b"2026-02-30T00:00:00Z"), None);
        assert_eq!(epoka(b""), None);
        assert_eq!(epoka(b"\xff"), None);
    }

    #[test]
    fn linie_dzieli_kawalek_na_pelne_linie() {
        assert_eq!(linie(b"", false), (Vec::new(), 0));
        assert_eq!(linie(b"abc", false), (Vec::new(), 0));
        let (l, ile) = linie(b"a\nb\nc", false);
        assert_eq!(l, vec![b"a".to_vec(), b"b".to_vec()]);
        assert_eq!(ile, 4);
        let (l, ile) = linie(b"ogon\n\nx\ny\n", true);
        assert_eq!(l, vec![b"x".to_vec(), b"y".to_vec()]);
        assert_eq!(ile, 10);
    }

    #[test]
    fn podagent_zmienia_stan_i_json_zachowuje_kolejnosc() {
        let t = 1_795_900_000.0;
        let mut p = Podagent::nowy("P".to_owned(), "/tmp/P.jsonl".to_owned());
        p.linia(
            br#"{"type":"session","timestamp":"2026-11-28T21:06:10.000Z"}"#,
            t - 30.0,
        );
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        assert_eq!(p.od, Some(t - 30.0));
        p.linia(
            br#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"},"timestamp":"2026-11-28T21:06:35.000Z"}"#,
            t - 5.0,
        );
        assert_eq!(p.faza, "narzedzie");
        assert_eq!(p.narzedzie, "bash");
        p.linia(br#"{"type":"message","message":{"role":"toolResult"}}"#, t - 4.0);
        assert_eq!(p.faza, "model");
        p.linia(
            br#"{"type":"message","message":{"role":"assistant","stopReason":"stop"},"timestamp":"2026-11-28T21:06:38.000Z"}"#,
            t - 2.0,
        );
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        assert_eq!(p.koniec, Some(t - 2.0));
        p.linia(br#"{"type":"model_change","model":"openai/gpt-6"}"#, t);
        p.linia(br#"{"type":"thinking_level_change","thinkingLevel":"high"}"#, t);
        let widok = p.widok().json();
        let klucze: Vec<&str> = widok.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "nazwa",
                "stan",
                "faza",
                "narzedzie",
                "od",
                "koniec",
                "model",
                "poziom",
                "kroki",
                "zuzycie",
                "krok_at"
            ]
        );
        assert_eq!(widok["nazwa"].as_str(), Some("P"));
        assert!((widok["od"].as_f64().unwrap() - (t - 30.0)).abs() < 1e-3);
        assert_eq!(widok["model"].as_str(), Some("openai/gpt-6"));
        p.linia(br#"{"type":"custom_message","customType":"irc"}"#, t);
        p.linia(
            br#"{"type":"custom","customType":"session_exit","recordedAt":"2026-11-28T21:06:39.000Z"}"#,
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("przerwany"));
        assert_eq!(p.koniec, Some(t - 1.0));
        p.linia(
            br#"{"type":"message","message":{"role":"assistant","stopReason":"error"}}"#,
            t,
        );
        assert_eq!(p.stan.as_deref(), Some("blad"));
    }

    #[test]
    fn kroki_i_zuzycie_takie_same_z_calosci_i_z_ogona() {
        let katalog = TempKatalog::nowy("licznik");
        let plik = nowy_plik(&katalog, "Licznik");
        let odpowiedz = r#"{"type":"message","message":{"role":"assistant","content":[{"type":"text","text":"\"usage\":{\"input\":9}"}],"usage":{"input":2,"output":10,"cacheRead":100,"cacheWrite":5,"cost":{"total":0.25}},"stopReason":"toolUse"}}"#;
        let wynik = r#"{"type":"message","message":{"role":"toolResult","content":[]}}"#;
        for _ in 0..3 {
            dopisz(&plik, odpowiedz);
            dopisz(&plik, wynik);
        }
        let oczekiwane = Zuzycie {
            wejscie: 21,
            wyjscie: 30,
            pamiec: 300,
            koszt: 0.75,
        };
        let sciezka = plik.to_string_lossy().into_owned();
        let mut p = Podagent::nowy("Licznik".to_owned(), sciezka.clone());
        assert_eq!(odswiez(&mut p).unwrap(), Some(true));
        assert_eq!(p.widok().licznik, Some((3, oczekiwane)));
        assert_eq!(odswiez(&mut p).unwrap(), None);
        // plik większy niż okno ogona: stan z ogona, licznik z osobnego przejścia
        let dopisek = format!(r#"{{"type":"custom_message","content":"{}"}}"#, "x".repeat(OKNO_START));
        dopisz(&plik, &dopisek);
        dopisz(&plik, wynik);
        let mut z_ogona = Podagent::nowy("Licznik".to_owned(), sciezka);
        assert_eq!(odswiez(&mut z_ogona).unwrap(), Some(true));
        assert_eq!(z_ogona.widok().licznik, Some((4, oczekiwane)));
        odswiez(&mut p).unwrap();
        assert_eq!(p.widok().licznik, Some((4, oczekiwane)));
    }

    #[test]
    fn koniec_i_zuzycie_z_dlugiej_linii_z_danymi_dostawcy_po_stop_reason() {
        // Astra w trybie szybkim dopisuje po `stopReason` kilka tysięcy bajtów `providerPayload` (26.12: 6338 bajtów
        // od końca linii); taka tura stała w panelu jako „zatrzymany”, choć skończyła się zwykłym `stop`
        let mut p = Podagent::nowy("s".to_owned(), "x.jsonl".to_owned());
        let t = 1_798_300_000.0;
        p.linia(br#"{"type":"message","message":{"role":"user"}}"#, t - 9.0);
        let ogon = "x".repeat(3 * TYL);
        let linia = format!(
            r#"{{"type":"message","message":{{"role":"assistant","content":[{{"type":"text","text":"\"stopReason\":\"error\""}}],"usage":{{"input":7,"output":11,"cacheRead":0,"cacheWrite":0,"cost":{{"total":0.5}}}},"stopReason":"stop","providerPayload":{{"dane":"{ogon}"}}}}}}"#
        );
        p.linia(linia.as_bytes(), t - 2.0);
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        p.linia(br#"{"type":"custom","customType":"session_exit"}"#, t);
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        assert_eq!(p.zuzycie.wyjscie, 11);
    }

    #[test]
    fn dluga_odpowiedz_przed_wyjsciem_z_sesji_zachowuje_wynik() {
        let katalog = TempKatalog::nowy("dluga");
        for (rozmiar, stan, koniec) in [(OKNO_START, "stop", "gotowe"), (OKNO_MAKS, "error", "blad")] {
            let plik = nowy_plik(&katalog, "Raport");
            let mut na_zywo = Podagent::nowy("Raport".into(), plik.to_string_lossy().into_owned());
            odswiez(&mut na_zywo).unwrap();
            dopisz(
                &plik,
                &format!(
                    r#"{{"type":"message","message":{{"role":"assistant","usage":{{"output":11}},"stopReason":"{stan}","providerPayload":"{}"}}}}"#,
                    "x".repeat(rozmiar)
                ),
            );
            dopisz(&plik, r#"{"type":"custom","customType":"session_exit"}"#);
            for od in [f64::INFINITY, 0.0] {
                let mut p = Podagent::nowy("Raport".into(), na_zywo.sciezka.clone());
                p.konce_od = od;
                odswiez(&mut p).unwrap();
                assert_eq!(p.stan.as_deref(), Some(koniec));
                assert_eq!(p.zuzycie.wyjscie, 11);
                assert!(p.od.is_some() && p.koniec.is_some());
                if od == 0.0 {
                    assert_eq!(p.konce.len(), 1);
                    assert_eq!(p.konce[0].stan, koniec);
                }
            }
            odswiez(&mut na_zywo).unwrap();
            assert_eq!(na_zywo.stan.as_deref(), Some(koniec));
        }
    }

    #[test]
    fn po_bledzie_otwarcia_koniec_wraca_bez_kolejnego_zapisu() {
        let katalog = TempKatalog::nowy("blad-otwarcia");
        let plik = nowy_plik(&katalog, "Raport");
        let mut p = Podagent::nowy("Raport".into(), plik.to_string_lossy().into_owned());
        p.konce_od = 0.0;
        odswiez(&mut p).unwrap();
        dopisz(
            &plik,
            r#"{"type":"message","message":{"role":"assistant","stopReason":"stop"}}"#,
        );
        let info = stat_plik(&p.sciezka).unwrap();
        let ukryty = plik.with_extension("tmp");
        fs::rename(&plik, &ukryty).unwrap();
        assert!(odswiez_plik(&mut p, info).is_err());
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        fs::rename(ukryty, &plik).unwrap();
        odswiez(&mut p).unwrap();
        assert_eq!(p.stan.as_deref(), Some("gotowe"));
        assert_eq!(p.konce.len(), 1);
        assert_eq!(odswiez(&mut p).unwrap(), None);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inotify_ponawia_odczyt_bez_nowego_zdarzenia() {
        let katalog = TempKatalog::nowy("ponow");
        let cel = TempKatalog::nowy("cel");
        let mut k = Katalog::nowy(katalog.str(), None, true);
        let t = teraz();
        k.tik(t);
        assert!(k.in_.is_some());
        std::os::unix::fs::symlink(cel.sciezka.join("Raport.jsonl"), katalog.sciezka.join("Raport.jsonl")).unwrap();
        k.tik(t);
        let plik = nowy_plik(&cel, "Raport");
        dopisz(
            &plik,
            r#"{"type":"message","message":{"role":"assistant","stopReason":"stop"}}"#,
        );
        assert!(k.tik(t));
        assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
    }

    #[test]
    fn pierwszy_wpis_czeka_na_koniec_linii() {
        let katalog = TempKatalog::nowy("fragment");
        let plik = katalog.sciezka.join("Raport.jsonl");
        let mut p = Podagent::nowy("Raport".into(), plik.to_string_lossy().into_owned());
        p.konce_od = 0.0;
        let wpis = r#"{"type":"session","timestamp":"2026-11-28T21:06:40.000Z"}"#;
        fs::write(&plik, &wpis[..10]).unwrap();
        odswiez(&mut p).unwrap();
        assert!(p.stan.is_none());
        dopisz(&plik, &wpis[10..]);
        odswiez(&mut p).unwrap();
        assert_eq!(p.stan.as_deref(), Some("pracuje"));
        assert!(p.od.is_some());

        for rozmiar in [0, OKNO_START, OKNO_MAKS] {
            let nowy = katalog.sciezka.join("nowy");
            let wiersz = format!(
                r#"{{"type":"message","message":{{"role":"assistant","stopReason":"stop","usage":{{"output":7}},"dane":"{}"}}}}"#,
                "x".repeat(rozmiar)
            );
            fs::write(&nowy, wiersz).unwrap();
            fs::rename(nowy, &plik).unwrap();
            odswiez(&mut p).unwrap();
            assert!(p.konce.is_empty() && p.stan.is_none(), "{rozmiar}");
            dopisz(&plik, "");
            odswiez(&mut p).unwrap();
            assert_eq!(p.stan.as_deref(), Some("gotowe"), "{rozmiar}");
            assert_eq!(p.konce.len(), 1);
            assert_eq!(p.zuzycie.wyjscie, 7);
        }
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn inotify_widzi_podmiane_znanego_pliku_bez_dopisywania() {
        for przez_rename in [true, false] {
            let katalog = TempKatalog::nowy("podmiana");
            let plik = nowy_plik(&katalog, "Raport");
            let nowy = katalog.sciezka.join("nowy.tmp");
            fs::write(
                &nowy,
                "{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n",
            )
            .unwrap();
            let mut k = Katalog::z_koncami(katalog.str(), None, true, 0.0);
            let t = teraz();
            assert!(k.tik(t));
            assert!(k.in_.is_some());
            assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
            if przez_rename {
                fs::rename(nowy, &plik).unwrap();
            } else {
                fs::remove_file(&plik).unwrap();
                fs::hard_link(nowy, &plik).unwrap();
            }
            assert!(k.tik(t), "rename: {przez_rename}");
            assert_eq!(k.lista().len(), 1);
            assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
            assert_eq!(k.wez_konce(t).len(), 1);
            assert!(!k.tik(t));
            assert!(k.wez_konce(t).is_empty());
        }
    }

    #[test]
    fn katalog_czyta_przyrostowo_i_usuwa_podagenta() {
        let katalog = TempKatalog::nowy("przyrost");
        let t = teraz();
        let p = nowy_plik(&katalog, "NaZywo");
        dopisz(
            &p,
            r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"}}"#,
        );
        let mut k = Katalog::nowy(katalog.str(), None, false);
        assert!(k.tik(t));
        assert_eq!(k.lista().len(), 1);
        assert_eq!(k.lista()[0].stan.as_deref(), Some("pracuje"));
        let kawalek = r#"{"type":"message","message":{"role":"assistant","stopReason":"stop"}}"#;
        {
            let mut f = OpenOptions::new().append(true).open(&p).unwrap();
            f.write_all(&kawalek.as_bytes()[..20]).unwrap();
        }
        assert!(!k.tik(t));
        dopisz(&p, &kawalek[20..]);
        assert!(k.tik(t));
        assert_eq!(k.lista()[0].stan.as_deref(), Some("gotowe"));
        fs::remove_file(&p).unwrap();
        k.tik(t + 0.1);
        k.tik(t + 0.2);
        assert!(k.lista().is_empty());
        let mut brak = Katalog::nowy(katalog.str() + "/nie-ma", None, false);
        assert!(!brak.tik(t));
    }

    /// 24.12 21:21 właściciel: „ten jeden to już 21 godzin pracuje”. Wpisy mają kształt prawdziwych transkryptów omp.
    #[test]
    fn czas_kroki_i_koszt_licza_sie_od_biezacego_zlecenia() {
        const T: f64 = 1_798_100_000.0;
        let iso = |t: f64| {
            DateTime::from_timestamp((T + t) as i64, 0)
                .unwrap()
                .to_rfc3339_opts(chrono::SecondsFormat::Millis, true)
        };
        let mut p = Podagent::nowy("P".to_owned(), String::new());
        let podaj = |p: &mut Podagent, linia: Value| p.linia(linia.to_string().as_bytes(), T);
        let krok = |p: &mut Podagent, t: f64, narzedzie: &str, polecenie: &str| {
            p.linia(
                format!(
                    r#"{{"type":"custom","customType":"tool_execution_start","data":{{"toolCallId":"t{t}","toolName":"{narzedzie}","startedAt":"{0}","args":{{"command":"{polecenie}"}}}},"id":"{t}","timestamp":"{0}"}}"#,
                    iso(t)
                )
                .as_bytes(),
                T,
            );
            p.linia(
                format!(
                    r#"{{"type":"message","id":"w{t}","timestamp":"{}","message":{{"role":"toolResult","toolCallId":"t{t}","toolName":"{narzedzie}"}}}}"#,
                    iso(t + 1.0)
                )
                .as_bytes(),
                T,
            );
            p.linia(
                br#"{"type":"message","message":{"role":"assistant","usage":{"input":10,"output":1,"cost":{"total":0.5}},"stopReason":"toolUse"}}"#,
                T,
            );
        };
        let koniec = |p: &mut Podagent, t: f64| {
            p.linia(
                format!(
                    r#"{{"type":"message","timestamp":"{}","message":{{"role":"assistant","stopReason":"stop"}}}}"#,
                    iso(t)
                )
                .as_bytes(),
                T,
            );
        };
        // wiadomość w trakcie pracy i po końcu wygląda w transkrypcie inaczej
        let w_trakcie = |p: &mut Podagent, t: f64, tresc: &str| {
            let tresc = format!("[Wait interrupted by message]\n<irc from=\"parent\" agent=\"Main\">\n{tresc}\n</irc>");
            podaj(
                p,
                json!({"type": "message", "id": "m", "timestamp": iso(t), "message": {"role": "user", "content": [{"type": "text", "text": tresc}]}}),
            );
        };
        let budzi = |p: &mut Podagent, t: f64, od: &str, tresc: &str, wszyscy: bool| {
            let tresc = format!(
                "<irc>\nIncoming IRC message from agent `{od}`:\n\n{tresc}\n\nIf response expected, reply\n</irc>"
            );
            podaj(
                p,
                json!({"type": "custom_message", "customType": "irc:incoming", "content": tresc, "details": {"broadcast": wszyscy}, "timestamp": iso(t)}),
            );
        };
        let stan = |p: &Podagent| {
            let w = p.widok();
            (w.od.unwrap() - T, w.licznik.unwrap().0, w.licznik.unwrap().1.koszt)
        };
        let dlugie = |t: &str| format!("{t}{}", " Szczegóły i miary są w raporcie obok.".repeat(12));

        podaj(&mut p, json!({"type": "session", "id": "1", "timestamp": iso(0.0)}));
        krok(&mut p, 10.0, "bash", "a");
        krok(&mut p, 20.0, "bash", "b");
        assert_eq!((stan(&p), p.widok().razem), ((0.0, 2, 1.0), None));

        // krótka odpowiedź, pytanie o postęp i ogłoszenie do wszystkich nie są nowym zleceniem
        w_trakcie(&mut p, 30.0, "Zrób najpierw Jarva, resztę potem.");
        w_trakcie(
            &mut p,
            31.0,
            &dlugie("JARO pyta, jak idzie. Napisz do agent://Main?progress, ile zostało."),
        );
        budzi(
            &mut p,
            32.0,
            "Main",
            &dlugie("Zatrzymaj zapytania do mostu i sprawdź port."),
            true,
        );
        budzi(
            &mut p,
            33.0,
            "Goose",
            &dlugie("Sprawdź proszę, czy Twój egzamin działa."),
            false,
        );
        assert_eq!(stan(&p), (0.0, 2, 1.0));
        w_trakcie(&mut p, 40.0, &dlugie("Zrób teraz jedną wersję zamiast dwóch."));
        krok(&mut p, 50.0, "bash", "c");
        assert_eq!(stan(&p), (40.0, 1, 0.5));
        assert_eq!(p.opis, "Zrób teraz jedną wersję zamiast dwóch");

        // po końcu budzi każda wiadomość, choć przed nią omp dopisuje swoją; opis zmienia tylko zlecający
        koniec(&mut p, 60.0);
        podaj(
            &mut p,
            json!({"type": "custom_message", "customType": "eval-state-context", "timestamp": iso(1001.0)}),
        );
        budzi(
            &mut p,
            1000.0,
            "Goose",
            "Sprawdź proszę, czy Twój egzamin działa.",
            false,
        );
        krok(&mut p, 1010.0, "bash", "d");
        assert_eq!(stan(&p), (1000.0, 1, 0.5));
        assert_eq!(p.opis, "Zrób teraz jedną wersję zamiast dwóch");
        koniec(&mut p, 1020.0);
        budzi(
            &mut p,
            5000.0,
            "Main",
            "Sprawdź trzy silniki pamięci na jednym teście.",
            false,
        );
        assert_eq!(
            (stan(&p), p.opis.as_str()),
            ((5000.0, 0, 0.0), "Sprawdź trzy silniki pamięci na jednym teście")
        );
        let razem = p.widok().json()["razem"].clone();
        assert_eq!((razem["od"].as_f64(), razem["kroki"].as_u64()), (Some(T), Some(4)));

        // czekanie nie jest krokiem, a osiem takich samych poleceń pod rząd to kręcenie się w kółko
        krok(&mut p, 5100.0, "bash", "curl x");
        krok(&mut p, 6000.0, "wait", "");
        assert_eq!(p.widok().krok_at, Some(T + 5101.0));
        for i in 1..7 {
            krok(&mut p, 6000.0 + f64::from(i), "bash", "curl x");
        }
        assert!(!p.widok().powtarza);
        krok(&mut p, 6010.0, "bash", "curl x");
        assert!(p.widok().powtarza);
        krok(&mut p, 6020.0, "bash", "curl y");
        assert!(!p.widok().powtarza);
    }

    /// Ręczny przegląd prawdziwych transkryptów (`OSF_SESJE`: katalog podagentów): co lista pokaże o każdym z nich.
    #[test]
    #[ignore = "podgląd ręczny: OSF_SESJE"]
    fn zlecenia_z_prawdziwych_transkryptow() {
        let mut pliki: Vec<PathBuf> = fs::read_dir(std::env::var("OSF_SESJE").unwrap())
            .unwrap()
            .flatten()
            .map(|p| p.path())
            .filter(|p| p.extension().is_some_and(|r| r == "jsonl") && !p.ends_with("changes.jsonl"))
            .collect();
        pliki.sort();
        for plik in pliki {
            let mut p = Podagent::nowy(
                plik.file_stem().unwrap().to_string_lossy().into_owned(),
                plik.to_string_lossy().into_owned(),
            );
            let start = std::time::Instant::now();
            for ln in fs::read(&plik).unwrap().split(|b| *b == b'\n') {
                let bylo = p.dalsze;
                p.linia(ln, 0.0);
                if p.dalsze != bylo {
                    println!(
                        "    {} {}",
                        p.nazwa,
                        serde_json::json!([p.dalsze.map(|d| d.od), p.opis])
                    );
                }
            }
            println!("{} ms {}", start.elapsed().as_millis(), p.widok().json());
        }
    }

    struct AtrapaWpis {
        klucz: String,
    }

    #[derive(Default)]
    struct AtrapaOtoczenia {
        wpisy: Vec<AtrapaWpis>,
        plik: String,
        proc: Option<PathBuf>,
        zdarzenia: Vec<(String, Zdarzenie)>,
        logi: Vec<String>,
        blad_nadaj: Option<String>,
        zapis: Option<Value>,
        konce: Vec<KoniecPracy>,
        bez_rozmowy: bool,
    }

    #[derive(Debug)]
    struct BladAtrapy(String);

    impl BladOtoczenia for BladAtrapy {
        fn nazwa_wyjatku(&self) -> String {
            self.0.clone()
        }
    }

    impl Ochrona for AtrapaOtoczenia {
        fn utajnij(&mut self, tekst: &str) -> String {
            tekst.to_owned()
        }

        fn poufny(&mut self, _tekst: &str) -> bool {
            false
        }
    }

    impl OtoczenieCzujnika for AtrapaOtoczenia {
        type Wpis = AtrapaWpis;
        type Blad = BladAtrapy;

        fn wpisy(&mut self) -> Result<Vec<Self::Wpis>, Self::Blad> {
            Ok(self
                .wpisy
                .iter()
                .map(|w| AtrapaWpis { klucz: w.klucz.clone() })
                .collect())
        }

        fn czy_pominac(&mut self, _w: &Self::Wpis) -> Result<bool, Self::Blad> {
            Ok(false)
        }

        fn klucz(&mut self, w: &Self::Wpis) -> Result<String, Self::Blad> {
            Ok(format!("s:{}", w.klucz))
        }

        fn sygnatura_katalogu(&mut self, _w: &Self::Wpis) -> Result<Option<SygKatalogu>, Self::Blad> {
            Ok(None)
        }

        fn plik_sesji(&mut self, _w: &Self::Wpis) -> Result<Option<String>, Self::Blad> {
            Ok(Some(self.plik.clone()))
        }

        fn katalog_prac(&mut self, _w: &Self::Wpis) -> Option<PathBuf> {
            None
        }

        fn proc_katalogu(&mut self) -> Result<Option<PathBuf>, Self::Blad> {
            Ok(self.proc.clone())
        }

        fn stan_koncow(&mut self, _klucz: &str) -> Result<Option<Value>, Self::Blad> {
            Ok(self.zapis.clone())
        }

        fn zapisz_stan_koncow(&mut self, _klucz: &str, stan: &Value) -> Result<(), Self::Blad> {
            self.zapis = Some(stan.clone());
            Ok(())
        }

        fn dodaj_koniec(&mut self, _klucz: &str, koniec: &KoniecPracy) -> Result<bool, Self::Blad> {
            if !self.bez_rozmowy && !self.konce.iter().any(|k| k.klucz == koniec.klucz) {
                self.konce.push(koniec.clone());
            }
            Ok(!self.bez_rozmowy)
        }

        fn nadaj(&mut self, typ: &str, zdarzenie: &Zdarzenie) -> Result<(), Self::Blad> {
            if let Some(blad) = &self.blad_nadaj {
                return Err(BladAtrapy(blad.clone()));
            }
            self.zdarzenia.push((typ.to_owned(), zdarzenie.clone()));
            Ok(())
        }

        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_owned());
            Ok(())
        }
    }

    #[test]
    fn czujnik_nadaje_zdarzenie_i_loguje_blad() {
        let tmp = TempKatalog::nowy("czujnik");
        let sesje = tmp.sciezka.join("sesje");
        fs::create_dir_all(&sesje).unwrap();
        let plik = sesje.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b.jsonl");
        File::create(&plik).unwrap();
        let katalog_sesji = sesje.join("2026-11-15T13-42-44-107Z_01a1df72-2c8b");
        fs::create_dir_all(&katalog_sesji).unwrap();
        let p = katalog_sesji.join("Zaplecze.jsonl");
        let mut f = File::create(&p).unwrap();
        writeln!(
            f,
            "{{\"type\":\"session\",\"version\":3,\"id\":\"01a2\",\"timestamp\":\"2026-11-28T21:06:40.000Z\",\"cwd\":\"/tmp\"}}"
        )
        .unwrap();
        dopisz(
            &p,
            r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"wait"}}"#,
        );
        let t = teraz();
        let mut ot = AtrapaOtoczenia {
            wpisy: vec![AtrapaWpis { klucz: "op".to_owned() }],
            plik: plik.to_string_lossy().into_owned(),
            ..AtrapaOtoczenia::default()
        };
        let mut cz = Czujnik::nowy();
        let zdarzenia = cz.tik(t, &mut ot).unwrap();
        assert_eq!(zdarzenia.len(), 1);
        assert_eq!(ot.zdarzenia.len(), 1);
        assert_eq!(ot.zdarzenia[0].0, "rozmowca.podagenci");
        let json = zdarzenia[0].json();
        assert_eq!(json["klucz"].as_str(), Some("s:op"));
        assert_eq!(json["podagenci"][0]["nazwa"].as_str(), Some("Zaplecze"));
        assert_eq!(cz.stan("s:op").podagenci, zdarzenia[0].podagenci);
        assert!(cz.tik(t + 0.1, &mut ot).unwrap().is_empty());
        ot.blad_nadaj = Some("RuntimeError".to_owned());
        let mut f = OpenOptions::new().append(true).open(&p).unwrap();
        f.write_all(b"{\"type\":\"message\",\"message\":{\"role\":\"assistant\",\"stopReason\":\"stop\"}}\n")
            .unwrap();
        let wynik = cz.tik(t + 0.2, &mut ot);
        assert!(wynik.is_ok());
        assert!(wynik.unwrap().is_empty());
        assert!(ot.logi.iter().any(|l| l == "jarvo-hq: podagenci omp: RuntimeError"));
        cz.zamknij();
    }

    fn iso(t: f64) -> String {
        DateTime::from_timestamp_millis((t * 1000.0).round() as i64)
            .unwrap()
            .format("%Y-%m-%dT%H:%M:%S%.3fZ")
            .to_string()
    }

    /// Sesja omp z katalogiem podagentów i rozmowa, do której trafiają końce.
    struct Sesja {
        tmp: TempKatalog,
        ot: AtrapaOtoczenia,
    }

    impl Sesja {
        fn nowa(nazwa: &str) -> Self {
            let tmp = TempKatalog::nowy(nazwa);
            let mut s = Sesja {
                tmp,
                ot: AtrapaOtoczenia {
                    wpisy: vec![AtrapaWpis { klucz: "op".to_owned() }],
                    ..AtrapaOtoczenia::default()
                },
            };
            s.przelacz("pierwsza");
            s
        }

        fn przelacz(&mut self, sesja: &str) {
            fs::create_dir_all(self.tmp.sciezka.join(sesja)).unwrap();
            self.ot.plik = self
                .tmp
                .sciezka
                .join(format!("{sesja}.jsonl"))
                .to_string_lossy()
                .into_owned();
        }

        fn plik(&self, podagent: &str) -> PathBuf {
            PathBuf::from(self.ot.plik.trim_end_matches(".jsonl")).join(format!("{podagent}.jsonl"))
        }

        fn wpis(&self, podagent: &str, linia: String) {
            let mut f = OpenOptions::new()
                .append(true)
                .create(true)
                .open(self.plik(podagent))
                .unwrap();
            writeln!(f, "{linia}").unwrap();
        }

        fn start(&self, podagent: &str, t: f64) {
            self.wpis(
                podagent,
                format!(r#"{{"type":"session","id":"1","timestamp":"{}"}}"#, iso(t)),
            );
            self.narzedzie(podagent);
        }

        fn narzedzie(&self, podagent: &str) {
            self.wpis(
                podagent,
                r#"{"type":"custom","customType":"tool_execution_start","data":{"toolName":"bash"}}"#.to_owned(),
            );
        }

        fn odpowiedz(&self, podagent: &str, t: f64, stop: &str, tekst: &str) {
            self.wpis(podagent, format!(
                r#"{{"type":"message","id":"1","timestamp":"{}","message":{{"role":"assistant","content":[{{"type":"text","text":"{tekst}"}}],"stopReason":"{stop}"}}}}"#,
                iso(t)
            ));
        }

        fn wiadomosc(&self, podagent: &str, t: f64) {
            self.wpis(
                podagent,
                format!(
                    r#"{{"type":"custom_message","customType":"irc:incoming","timestamp":"{}"}}"#,
                    iso(t)
                ),
            );
        }

        fn zamkniecie(&self, podagent: &str, t: f64) {
            self.wpis(
                podagent,
                format!(
                    r#"{{"type":"custom","customType":"session_exit","timestamp":"{}"}}"#,
                    iso(t)
                ),
            );
        }

        /// `(nazwa, stan, wynik, czas pracy)` w kolejności wpisów.
        fn konce(&self) -> Vec<(&str, &str, &str, i64)> {
            self.ot
                .konce
                .iter()
                .map(|k| {
                    let czas = k.od.map_or(-1, |od| (k.kiedy - od).round() as i64);
                    (k.nazwa.as_str(), k.stan.as_str(), k.wynik.as_str(), czas)
                })
                .collect()
        }
    }

    #[test]
    fn koniec_podagenta_raz_takze_po_starcie_od_nowa_a_wznowienie_osobno() {
        let mut s = Sesja::nowa("konce");
        let t = teraz();
        s.start("Dawny", t - 900.0);
        s.odpowiedz("Dawny", t - 600.0, "stop", "sprzed włączenia");
        s.start("Astra", t - 60.0);
        let mut cz = Czujnik::nowy();
        cz.tik(t, &mut s.ot).unwrap();
        assert!(s.konce().is_empty());
        s.odpowiedz("Astra", t + 1.0, "stop", "Gotowe: sprawdzone.");
        cz.tik(t + 1.1, &mut s.ot).unwrap();
        assert_eq!(s.konce(), [("Astra", "gotowe", "Gotowe: sprawdzone.", 61)]);
        s.zamkniecie("Astra", t + 2.0);
        cz.tik(t + 2.1, &mut s.ot).unwrap();
        cz.zamknij();

        // panel nie działa: wznowiony Astra kończy dwa razy, a duży transkrypt Nowego i podagent podagenta czekają
        s.wiadomosc("Astra", t + 10.0);
        s.odpowiedz("Astra", t + 30.0, "stop", "Drugi raz.");
        s.wiadomosc("Astra", t + 40.0);
        s.odpowiedz("Astra", t + 45.0, "stop", "Trzeci raz.");
        s.start("Nowy", t + 5.0);
        s.wpis(
            "Nowy",
            format!(
                r#"{{"type":"custom_message","content":"{}"}}"#,
                "x".repeat(2 * OKNO_START)
            ),
        );
        s.odpowiedz("Nowy", t + 35.0, "stop", "Nowy skończył.");
        s.wpis(
            "Nowy",
            format!(r#"{{"type":"model_change","pad":"{}"}}"#, "x".repeat(2 * OKNO_START)),
        );
        fs::create_dir_all(s.plik("Astra").with_extension("")).unwrap();
        s.start("Astra/Astra.Pomoc", t + 5.0);
        s.odpowiedz("Astra/Astra.Pomoc", t + 6.0, "stop", "wewnętrzne");
        for start in 0..3 {
            let mut cz = Czujnik::nowy();
            cz.tik(t + 100.0 + f64::from(start), &mut s.ot).unwrap();
            cz.tik(t + 110.0 + f64::from(start), &mut s.ot).unwrap();
            cz.zamknij();
        }
        assert_eq!(
            s.konce()[1..],
            [
                ("Astra", "gotowe", "Drugi raz.", 20),
                ("Nowy", "gotowe", "Nowy skończył.", 30),
                ("Astra", "gotowe", "Trzeci raz.", 5),
            ]
        );
    }

    #[test]
    fn zatrzymany_i_blad_po_chwili_a_przerwa_w_biegu_nie_jest_koncem() {
        let mut s = Sesja::nowa("przerwane");
        let t = teraz();
        for p in ["Stop", "Dalej", "Limit", "Zamkniety", "Spi"] {
            s.start(p, t - 100.0);
        }
        let mut cz = Czujnik::nowy();
        cz.tik(t - 1.0, &mut s.ot).unwrap();
        s.odpowiedz("Stop", t, "aborted", "");
        s.odpowiedz("Dalej", t, "aborted", "");
        s.zamkniecie("Zamkniety", t);
        s.wpis("Limit", format!(
            r#"{{"type":"message","timestamp":"{}","message":{{"role":"assistant","content":[],"stopReason":"error","errorMessage":"429 {{\"error\":{{\"message\":\"Too many requests\"}}}}"}}}}"#,
            iso(t)
        ));
        s.odpowiedz("Spi", t, "stop", "Śpię.");
        cz.tik(t + 0.2, &mut s.ot).unwrap();
        assert_eq!(s.konce(), [("Spi", "gotowe", "Śpię.", 100)]);
        s.wiadomosc("Dalej", t + 1.0);
        s.narzedzie("Dalej");
        s.wiadomosc("Spi", t + 1.0);
        cz.tik(t + 1.2, &mut s.ot).unwrap();
        s.zamkniecie("Spi", t + 2.0);
        cz.tik(t + 3.5, &mut s.ot).unwrap();
        let mut konce = s.konce()[1..].to_vec();
        konce.sort_unstable();
        assert_eq!(
            konce,
            [
                ("Limit", "blad", "429 Too many requests", 100),
                ("Stop", "przerwany", "", 100),
                ("Zamkniety", "przerwany", "", 100),
            ]
        );
        s.odpowiedz("Dalej", t + 20.0, "stop", "Dokończone.");
        cz.tik(t + 20.2, &mut s.ot).unwrap();
        assert_eq!(s.konce().last(), Some(&("Dalej", "gotowe", "Dokończone.", 120)));
        cz.zamknij();
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn padniecie_procesu_sesji_widac_od_razu_i_raz() {
        let mut s = Sesja::nowa("padl");
        let t = teraz();
        s.start("Astra", t - 30.0);
        let fd = s.tmp.sciezka.join("proc/77/fd");
        fs::create_dir_all(&fd).unwrap();
        // jądro podaje prawdziwą ścieżkę, a panel zna katalog sesji przez dowiązanie
        let prawdziwy = s.tmp.sciezka.join("gdzie-indziej");
        let katalog = PathBuf::from(s.ot.plik.trim_end_matches(".jsonl"));
        fs::rename(&katalog, &prawdziwy).unwrap();
        std::os::unix::fs::symlink(&prawdziwy, &katalog).unwrap();
        std::os::unix::fs::symlink(prawdziwy.join("Astra.jsonl"), fd.join("5")).unwrap();
        s.ot.proc = Some(s.tmp.sciezka.join("proc"));
        let mut cz = Czujnik::nowy();
        cz.tik(t - 1.0, &mut s.ot).unwrap();
        s.narzedzie("Astra");
        cz.tik(t + 1.0, &mut s.ot).unwrap();
        // długa cisza przy żywym procesie to czekanie, a nie padnięcie
        cz.tik(t + 400.0, &mut s.ot).unwrap();
        assert!(s.konce().is_empty());
        fs::remove_dir_all(s.tmp.sciezka.join("proc/77")).unwrap();
        cz.tik(t + 401.0, &mut s.ot).unwrap();
        assert_eq!(s.konce().len(), 1);
        cz.zamknij();
        let mut cz = Czujnik::nowy();
        cz.tik(t + 600.0, &mut s.ot).unwrap();
        cz.tik(t + 610.0, &mut s.ot).unwrap();
        cz.zamknij();
        let konce = s.konce();
        assert_eq!((konce.len(), konce[0].0, konce[0].1), (1, "Astra", "blad"));
    }

    #[test]
    fn koniec_czeka_na_rozmowe_i_przechodzi_do_nowej_sesji() {
        let mut s = Sesja::nowa("czeka");
        let t = teraz();
        s.start("Astra", t - 30.0);
        s.start("Porzucony", t - 30.0);
        let mut cz = Czujnik::nowy();
        cz.tik(t - 1.0, &mut s.ot).unwrap();
        s.ot.bez_rozmowy = true;
        s.odpowiedz("Astra", t + 1.0, "stop", "Gotowe.");
        cz.tik(t + 1.1, &mut s.ot).unwrap();
        cz.zamknij();
        assert!(s.konce().is_empty());
        s.przelacz("druga");
        s.ot.bez_rozmowy = false;
        let mut cz = Czujnik::nowy();
        cz.tik(t + 20.0, &mut s.ot).unwrap();
        cz.zamknij();
        let mut konce: Vec<_> = s.konce().iter().map(|k| (k.0, k.1)).collect();
        konce.sort_unstable();
        assert_eq!(konce, [("Astra", "gotowe"), ("Porzucony", "przerwany")]);
    }
}
