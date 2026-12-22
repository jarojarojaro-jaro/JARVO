//! Testowy styk zasad Komputera (feature `proby`): protokół JSON na stdin/stdout dla testów pytest.
//! Cała logika zasad jest w `crate::zasady`, `jarvo_rdzen::infra_zasady`, `crate::sterownik` i `crate::wejscie`;
//! ten plik tylko przekazuje wywołania i dane wstrzyknięte w teście.

use std::collections::HashMap;
use std::io::{self, BufRead, Write};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, SyncSender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

use jarvo_rdzen::fundament::json::prawdziwa;
use jarvo_rdzen::infra_zasady::{self, Werdykt};
use serde_json::{json, Map, Value};

use crate::sterownik::{adres_z_paska, rola_zasad, Sterownik, PASEK};
use crate::zasady;

type Blad = (String, String);

struct Most {
    zapis: Mutex<()>,
    pytania: Mutex<HashMap<u64, SyncSender<Option<Value>>>>,
    nastepne_pytanie: AtomicU64,
    zamkniete: AtomicBool,
}

impl Most {
    fn nowy() -> Self {
        Self {
            zapis: Mutex::new(()),
            pytania: Mutex::new(HashMap::new()),
            nastepne_pytanie: AtomicU64::new(1),
            zamkniete: AtomicBool::new(false),
        }
    }

    fn wyslij(&self, wiadomosc: &Value) {
        let Ok(tekst) = serde_json::to_string(wiadomosc) else {
            return;
        };
        let _blokada = self.zapis.lock().unwrap_or_else(|e| e.into_inner());
        let stdout = io::stdout();
        let mut out = stdout.lock();
        let _ = out.write_all(tekst.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }

    fn odpowiedz(&self, id: u64, wynik: Value) {
        self.wyslij(&json!({"typ": "odpowiedz", "id": id, "wynik": wynik}));
    }

    fn blad(&self, id: u64, rodzaj: &str, tekst: &str) {
        self.wyslij(&json!({"typ": "blad", "id": id, "rodzaj": rodzaj, "tekst": tekst}));
    }

    fn pytanie(&self, op: &str, dane: Value) -> Option<Value> {
        let id = self.nastepne_pytanie.fetch_add(1, Ordering::SeqCst);
        let (nadawca, odbiorca) = mpsc::sync_channel(1);
        {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            if self.zamkniete.load(Ordering::SeqCst) {
                return None;
            }
            mapa.insert(id, nadawca);
        }
        let mut dane_mapy = match dane {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        dane_mapy.insert("typ".to_owned(), Value::String("pytanie".to_owned()));
        dane_mapy.insert("id".to_owned(), json!(id));
        dane_mapy.insert("op".to_owned(), Value::String(op.to_owned()));
        self.wyslij(&Value::Object(dane_mapy));
        match odbiorca.recv_timeout(Duration::from_secs(30)) {
            Ok(wynik) => wynik,
            Err(_) => {
                let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
                mapa.remove(&id);
                None
            }
        }
    }

    fn przyjmij_odpowiedz(&self, wiadomosc: &Value) {
        let Some(id) = wiadomosc.get("id").and_then(Value::as_u64) else {
            return;
        };
        let nadawca = {
            let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
            mapa.remove(&id)
        };
        if let Some(nadawca) = nadawca {
            if wiadomosc.get("blad").is_some() {
                let _ = nadawca.send(None);
            } else {
                let wynik = wiadomosc.get("wynik").cloned().unwrap_or(Value::Null);
                let _ = nadawca.send(Some(wynik));
            }
        }
    }

    fn zamknij_pytania(&self) {
        self.zamkniete.store(true, Ordering::SeqCst);
        let mut mapa = self.pytania.lock().unwrap_or_else(|e| e.into_inner());
        for (_, nadawca) in mapa.drain() {
            let _ = nadawca.send(None);
        }
    }
}

struct Stan {
    sterownik: Arc<Sterownik>,
}

impl Stan {
    fn nowy() -> Self {
        let sterownik = Sterownik::nowy(
            Arc::new(jarvo_rdzen::komputer_cdp::Przegladarka::new()),
            std::env::temp_dir().join("jarvo-komputer-proba-zasady"),
            true,
            None,
            None,
            None,
            None,
            None,
        );
        Self { sterownik }
    }
}

fn tekst<'a>(wiadomosc: &'a Value, klucz: &str) -> Result<&'a str, Blad> {
    wiadomosc
        .get(klucz)
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), format!("brak tekstu {klucz}")))
}

fn tekst_opcjonalny(wiadomosc: &Value, klucz: &str) -> String {
    match wiadomosc.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(v) if !v.is_null() => jarvo_rdzen::fundament::json::tekst_pythona(v),
        _ => String::new(),
    }
}

fn args_slownik(wiadomosc: &Value) -> Value {
    match wiadomosc.get("args") {
        Some(v) if v.is_object() => v.clone(),
        _ => Value::Object(Map::new()),
    }
}

fn werdykt_json(w: &Werdykt) -> Value {
    json!({
        "decyzja": w.decyzja,
        "kod": w.kod,
        "powod": w.powod,
        "cel": w.cel,
        "dane": w.dane,
        "wolno": w.wolno(),
    })
}

fn werdykt_z_json(v: Option<&Value>) -> Result<Werdykt, Blad> {
    let v = v.ok_or_else(|| ("TypeError".to_owned(), "brak werdyktu".to_owned()))?;
    let decyzja = v
        .get("decyzja")
        .and_then(Value::as_str)
        .ok_or_else(|| ("TypeError".to_owned(), "brak decyzji".to_owned()))?
        .to_owned();
    let kod = v.get("kod").and_then(Value::as_str).unwrap_or("").to_owned();
    let powod = v.get("powod").and_then(Value::as_str).unwrap_or("").to_owned();
    let cel = v.get("cel").and_then(Value::as_str).unwrap_or("").to_owned();
    let dane = match v.get("dane") {
        Some(d) if !d.is_null() => d.clone(),
        _ => Value::Object(Map::new()),
    };
    Ok(Werdykt::nowy(decyzja, kod, powod, cel, dane))
}

fn blad_kontekstu(tekst: impl Into<String>) -> jarvo_rdzen::Blad {
    jarvo_rdzen::Blad::komunikat(jarvo_rdzen::Rodzaj::ZlaWartosc, tekst)
}

struct KontekstPy {
    most: Arc<Most>,
    ctx_id: u64,
    proba: Mutex<Option<String>>,
}

impl KontekstPy {
    fn pytanie(&self, metoda: &str, dane: Map<String, Value>) -> Option<Value> {
        let mut dane_mapy = dane;
        dane_mapy.insert("ctx_id".to_owned(), json!(self.ctx_id));
        dane_mapy.insert("metoda".to_owned(), Value::String(metoda.to_owned()));
        self.most.pytanie("ctx", Value::Object(dane_mapy))
    }

    fn proba(&self) -> Option<String> {
        self.proba.lock().unwrap_or_else(|e| e.into_inner()).clone()
    }
}

impl infra_zasady::Kontekst for KontekstPy {
    type Blad = jarvo_rdzen::Blad;

    fn wstrzymane(&self) -> Result<bool, Self::Blad> {
        match self.pytanie("wstrzymane", Map::new()) {
            Some(v) => Ok(prawdziwa(&v)),
            None => Err(blad_kontekstu("brak odpowiedzi kontekstu: wstrzymane")),
        }
    }

    fn powod_pauzy(&self) -> Result<String, Self::Blad> {
        match self.pytanie("powod_pauzy", Map::new()) {
            Some(Value::String(s)) => Ok(s),
            Some(v) if !v.is_null() => Ok(jarvo_rdzen::fundament::json::tekst_pythona(&v)),
            _ => Ok(String::new()),
        }
    }

    fn cel(&self, nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad> {
        let mut dane = Map::new();
        dane.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
        dane.insert("args".to_owned(), args.clone());
        match self.pytanie("cel", dane) {
            Some(Value::Null) | None => Ok(None),
            Some(v) => Ok(Some(v)),
        }
    }

    fn fokus(&self, args: &Value) -> Result<Option<Value>, Self::Blad> {
        let mut dane = Map::new();
        dane.insert("args".to_owned(), args.clone());
        match self.pytanie("fokus", dane) {
            Some(Value::Null) | None => Ok(None),
            Some(v) => Ok(Some(v)),
        }
    }

    fn program(&self, pid: i64) -> Result<String, Self::Blad> {
        let mut dane = Map::new();
        dane.insert("pid".to_owned(), json!(pid));
        match self.pytanie("program", dane) {
            Some(Value::String(s)) => Ok(s),
            Some(v) if !v.is_null() => Ok(jarvo_rdzen::fundament::json::tekst_pythona(&v)),
            _ => Ok(String::new()),
        }
    }

    fn aktywne_okno(&self) -> Result<Option<i64>, Self::Blad> {
        match self.pytanie("aktywne_okno", Map::new()) {
            Some(Value::Number(n)) => Ok(n.as_i64()),
            _ => Ok(None),
        }
    }

    fn pid_okna(&self, okno: i64) -> Result<Option<i64>, Self::Blad> {
        let mut dane = Map::new();
        dane.insert("okno".to_owned(), json!(okno));
        match self.pytanie("pid_okna", dane) {
            Some(Value::Number(n)) => Ok(n.as_i64()),
            _ => Ok(None),
        }
    }

    fn zgody(&self) -> Result<Vec<String>, Self::Blad> {
        match self.pytanie("zgody", Map::new()) {
            Some(Value::Array(lista)) => Ok(lista
                .iter()
                .filter_map(|v| v.as_str().map(str::to_owned))
                .collect()),
            _ => Ok(Vec::new()),
        }
    }

    fn z_bledu(blad: jarvo_rdzen::Blad) -> Self::Blad {
        blad
    }
}

impl zasady::KontekstNatywny for KontekstPy {
    fn weryfikacja(&self, args: &Value) -> Result<Option<(String, i64, bool)>, Self::Blad> {
        let mut dane = Map::new();
        dane.insert("args".to_owned(), args.clone());
        match self.pytanie("weryfikacja", dane) {
            None | Some(Value::Null) => Ok(None),
            Some(Value::Array(lista)) if lista.len() == 3 => {
                let strona = lista[0].as_str().unwrap_or("").to_owned();
                let proby = lista[1].as_i64().unwrap_or(0);
                let nieudana = prawdziwa(&lista[2]);
                Ok(Some((strona, proby, nieudana)))
            }
            Some(_) => Err(blad_kontekstu("zły wynik weryfikacji kontekstu")),
        }
    }

    fn ustaw_probe_weryfikacji(&self, strona: Option<&str>) {
        *self.proba.lock().unwrap_or_else(|e| e.into_inner()) = strona.map(str::to_owned);
    }
}

fn stale_json() -> Value {
    json!({
        "TAK": infra_zasady::TAK,
        "ODMOWA": infra_zasady::ODMOWA,
        "CZLOWIEK": infra_zasady::CZLOWIEK,
        "WSTRZYMANE": infra_zasady::WSTRZYMANE,
        "PROGRAM_PRZEGLADARKI": infra_zasady::PROGRAM_PRZEGLADARKI,
        "ROLE_HASLA": infra_zasady::ROLE_HASLA,
        "ROLE_DZIALANIA": infra_zasady::ROLE_DZIALANIA,
        "NIEZNANY": infra_zasady::nieznany(),
        "PASEK": PASEK,
        "WERYFIKACJA_NIEUDANA": zasady::WERYFIKACJA_NIEUDANA,
    })
}

fn obsluz_zadanie(op: &str, wiadomosc: &Value, stan: &Stan, most: &Arc<Most>) -> Result<Value, Blad> {
    match op {
        "stale" => Ok(stale_json()),
        "rola_zasad" => {
            let rola = tekst_opcjonalny(wiadomosc, "rola");
            let typ = tekst_opcjonalny(wiadomosc, "typ");
            Ok(Value::String(rola_zasad(&rola, &typ)))
        }
        "adres_z_paska" => {
            let tekst_wartosc = tekst_opcjonalny(wiadomosc, "tekst");
            Ok(match adres_z_paska(&tekst_wartosc) {
                Some(adres) => Value::String(adres),
                None => Value::Null,
            })
        }
        "opis_paska" => Ok(stan.sterownik.opis_paska()),
        "weryfikacja_czlowieka" => Ok(Value::Bool(zasady::weryfikacja_czlowieka(
            wiadomosc.get("el"),
        ))),
        "nieudana_weryfikacja" => {
            let tekst_wartosc = tekst_opcjonalny(wiadomosc, "tekst");
            Ok(Value::Bool(zasady::nieudana_weryfikacja(&tekst_wartosc)))
        }
        "strona" => {
            let adres = tekst_opcjonalny(wiadomosc, "adres");
            Ok(Value::String(zasady::strona(&adres)))
        }
        "werdykt" => {
            let decyzja = tekst(wiadomosc, "decyzja")?.to_owned();
            let kod = tekst_opcjonalny(wiadomosc, "kod");
            let powod = tekst_opcjonalny(wiadomosc, "powod");
            let cel = tekst_opcjonalny(wiadomosc, "cel");
            let dane = match wiadomosc.get("dane") {
                Some(v) if !v.is_null() => v.clone(),
                _ => Value::Object(Map::new()),
            };
            let w = Werdykt::nowy(decyzja, kod, powod, cel, dane);
            Ok(werdykt_json(&w))
        }
        "wynik_odmowy" => {
            let w = werdykt_z_json(wiadomosc.get("werdykt"))?;
            Ok(infra_zasady::wynik_odmowy(&w))
        }
        "natywne_ocen" => {
            let nazwa = tekst(wiadomosc, "nazwa")?.to_owned();
            let args = args_slownik(wiadomosc);
            let ctx_id = wiadomosc
                .get("ctx_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| ("TypeError".to_owned(), "brak ctx_id".to_owned()))?;
            let proba = wiadomosc
                .get("proba_weryfikacji")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let ctx = KontekstPy {
                most: most.clone(),
                ctx_id,
                proba: Mutex::new(proba),
            };
            let mut maska =
                |tekst: &str| -> Result<String, jarvo_rdzen::Blad> { Ok(tekst.to_owned()) };
            let wynik = zasady::ocen(&nazwa, &args, &ctx, &mut maska);
            Ok(json!({
                "werdykt": wynik.as_ref().map(werdykt_json),
                "proba_weryfikacji": ctx.proba(),
            }))
        }
        "rdzen_ocen" => {
            let nazwa = tekst(wiadomosc, "nazwa")?.to_owned();
            let args = args_slownik(wiadomosc);
            let ctx_id = wiadomosc
                .get("ctx_id")
                .and_then(Value::as_u64)
                .ok_or_else(|| ("TypeError".to_owned(), "brak ctx_id".to_owned()))?;
            let proba = wiadomosc
                .get("proba_weryfikacji")
                .and_then(Value::as_str)
                .map(str::to_owned);
            let ctx = KontekstPy {
                most: most.clone(),
                ctx_id,
                proba: Mutex::new(proba),
            };
            let mut maska =
                |tekst: &str| -> Result<String, jarvo_rdzen::Blad> { Ok(tekst.to_owned()) };
            match infra_zasady::ocen(&nazwa, &args, &ctx, &mut maska) {
                Ok(w) => Ok(werdykt_json(&w)),
                Err(blad) => Err(("RuntimeError".to_owned(), blad.to_string())),
            }
        }
        _ => Err(("ValueError".to_owned(), format!("nieznana operacja {op}"))),
    }
}

pub(crate) fn main() -> i32 {
    let most = Arc::new(Most::nowy());
    let stan = Arc::new(Stan::nowy());
    let stdin = io::stdin();
    let mut linie = stdin.lock().lines();
    while let Some(linia) = linie.next() {
        let linia = match linia {
            Ok(linia) => linia,
            Err(_) => break,
        };
        if linia.trim().is_empty() {
            continue;
        }
        let wiadomosc: Value = match serde_json::from_str(&linia) {
            Ok(wiadomosc) => wiadomosc,
            Err(_) => continue,
        };
        let typ = wiadomosc
            .get("typ")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        match typ.as_str() {
            "odpowiedz" => most.przyjmij_odpowiedz(&wiadomosc),
            "zadanie" => {
                let id = wiadomosc.get("id").and_then(Value::as_u64).unwrap_or(0);
                let op = wiadomosc
                    .get("op")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                if op == "koniec" {
                    most.zamknij_pytania();
                    most.odpowiedz(id, Value::Null);
                    break;
                }
                let most_kopia = most.clone();
                let stan_kopia = stan.clone();
                thread::spawn(move || {
                    let wynik = obsluz_zadanie(&op, &wiadomosc, &stan_kopia, &most_kopia);
                    match wynik {
                        Ok(wynik) => most_kopia.odpowiedz(id, wynik),
                        Err((rodzaj, tekst)) => most_kopia.blad(id, &rodzaj, &tekst),
                    }
                });
            }
            _ => {}
        }
    }
    most.zamknij_pytania();
    0
}
