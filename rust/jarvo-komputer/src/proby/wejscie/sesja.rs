//! Sesja MCP starego wejścia w próbie: protokół, zasady z produkcji (`jarvo_logika_komputera::infra_zasady`),
//! świeży element, dziennik, ekran i ukrywanie sekretów na atrapie sterownika Pythona.

use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

use jarvo_fundament::json::prawdziwa as prawda;
use jarvo_logika_komputera::infra_zasady::Werdykt;
use serde_json::{Map, Value, json};

use super::dziennik::DziennikProb;
use super::ekran::EkranProb;
use super::kontekst::KontekstProb;
use super::most::Most;
use crate::sterownik::{przyciety, tekst_py};
use crate::wejscie::{
    CZAS_MIGAWKI, GRUPA, KluczEkranu, KontekstCDP, LIMIT_DZIALAN, METODY, WEWNETRZNE, WZOR_GRUPY, WZOR_KARTY,
    jako_i64_val, log, zamek,
};

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
enum IdKlucz {
    Null,
    Int(i64),
    Str(String),
}

impl IdKlucz {
    fn z_value(v: &Value) -> Self {
        match v {
            Value::Null => IdKlucz::Null,
            Value::Bool(b) => IdKlucz::Int(if *b { 1 } else { 0 }),
            Value::String(s) => IdKlucz::Str(s.clone()),
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    IdKlucz::Int(i)
                } else if let Some(u) = n.as_u64() {
                    IdKlucz::Str(format!("u:{u}"))
                } else if let Some(f) = n.as_f64() {
                    if f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                        IdKlucz::Int(f as i64)
                    } else {
                        IdKlucz::Str(format!("f:{f:?}"))
                    }
                } else {
                    IdKlucz::Str(n.to_string())
                }
            }
            other => IdKlucz::Str(jarvo_fundament::json::dumps_zwiezly(other)),
        }
    }
}

struct Pending {
    odpowiedz: Mutex<Option<Value>>,
    cv: Condvar,
}

#[derive(Default)]
struct Grupa {
    grupa: Option<String>,
    karta: Option<String>,
    rozmowa: Option<String>,
}

pub(crate) struct SesjaProb {
    pub(crate) id: u64,
    pub(crate) nr: u64,
    most: Arc<Most>,
    ctx: Arc<KontekstProb>,
    ekran: Option<Arc<EkranProb>>,
    dziennik: Option<Arc<DziennikProb>>,
    grupa: Mutex<Grupa>,
    wywolania: Mutex<HashMap<IdKlucz, (String, Value)>>,
    wewn: Mutex<HashMap<String, Arc<Pending>>>,
    wewn_n: AtomicU64,
    koniec: AtomicBool,
    czas_migawki: Mutex<f64>,
    limit_dzialan: Mutex<usize>,
    zajete_s: Mutex<f64>,
}

impl SesjaProb {
    pub(crate) fn nowy(
        id: u64,
        nr: u64,
        most: Arc<Most>,
        ctx: Arc<KontekstProb>,
        ekran: Option<Arc<EkranProb>>,
        dziennik: Option<Arc<DziennikProb>>,
    ) -> Self {
        Self {
            id,
            nr,
            most,
            ctx,
            ekran,
            dziennik: dziennik,
            grupa: Mutex::new(Grupa::default()),
            wywolania: Mutex::new(HashMap::new()),
            wewn: Mutex::new(HashMap::new()),
            wewn_n: AtomicU64::new(0),
            koniec: AtomicBool::new(false),
            czas_migawki: Mutex::new(CZAS_MIGAWKI),
            limit_dzialan: Mutex::new(LIMIT_DZIALAN),
            zajete_s: Mutex::new(crate::wejscie::ZAJETE_S),
        }
    }

    pub(crate) fn ustaw_stale(&self, limit_dzialan: Option<usize>, zajete_s: Option<f64>, czas_migawki: Option<f64>) {
        if let Some(limit) = limit_dzialan {
            *zamek(&self.limit_dzialan) = limit;
            if let Some(ekran) = &self.ekran {
                ekran.ustaw_stale(*zamek(&self.zajete_s), limit);
            }
        }
        if let Some(zajete) = zajete_s {
            *zamek(&self.zajete_s) = zajete;
            let limit = *zamek(&self.limit_dzialan);
            if let Some(ekran) = &self.ekran {
                ekran.ustaw_stale(zajete, limit);
            }
        }
        if let Some(czas) = czas_migawki {
            *zamek(&self.czas_migawki) = czas;
        }
    }

    pub(crate) fn klucz_ekranu(&self) -> KluczEkranu {
        let g = zamek(&self.grupa);
        if let Some(grupa) = g.grupa.clone() {
            KluczEkranu::Grupa {
                grupa,
                karta: g.karta.clone(),
                rozmowa: g.rozmowa.clone(),
            }
        } else {
            KluczEkranu::Sesja(self.nr)
        }
    }

    pub(crate) fn opis_ekranu(&self) -> String {
        let g = zamek(&self.grupa);
        if let Some(karta) = g.karta.clone().filter(|s| !s.is_empty()) {
            return format!("karta {karta}");
        }
        if let Some(rozmowa) = g.rozmowa.clone().filter(|s| !s.is_empty()) {
            let skrot: String = rozmowa.chars().take(8).collect();
            return format!("rozmowa Jarva {skrot} bez karty kanbana");
        }
        format!("rozmowa Jarva bez karty kanbana, sesja {}", self.nr)
    }

    fn do_agenta_callback(&self, msg: Value) {
        let _ = self
            .most
            .pytanie("sesja_do_agenta", json!({"sesja_id": self.id, "msg": msg}));
    }

    fn do_sterownika_callback(&self, msg: Value) {
        let _ = self
            .most
            .pytanie("sesja_do_sterownika", json!({"sesja_id": self.id, "msg": msg}));
    }

    pub(crate) fn od_agenta(&self, linia: &[u8]) {
        let mut kolejka: Vec<Value> = Vec::new();
        self._od_agenta(linia, &mut kolejka);
        self.wyslij_kolejke(kolejka);
    }

    pub(crate) fn od_agenta_wiele(&self, linie: &[Vec<u8>]) {
        let mut kolejka: Vec<Value> = Vec::new();
        for linia in linie {
            self._od_agenta(linia, &mut kolejka);
        }
        self.wyslij_kolejke(kolejka);
    }

    fn wyslij_kolejke(&self, kolejka: Vec<Value>) {
        for msg in kolejka {
            self.do_sterownika_callback(msg);
        }
    }

    fn blad_rpc(&self, ident: Option<&Value>, kod: i32, tekst: &str) {
        let Some(idv) = ident else {
            return;
        };
        self.do_agenta_callback(json!({
            "jsonrpc": "2.0",
            "id": idv,
            "error": {"code": kod, "message": tekst}
        }));
    }

    fn _od_agenta(&self, linia: &[u8], kolejka: &mut Vec<Value>) {
        let msg = match serde_json::from_slice::<Value>(linia) {
            Ok(msg) => msg,
            Err(_) => {
                self.do_agenta_callback(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {"code": -32700, "message": "parse error"}
                }));
                return;
            }
        };
        if !msg.is_object() {
            self.do_agenta_callback(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {"code": -32600, "message": "batch wyłączony w Komputerze Jarva"}
            }));
            return;
        }
        let mut msg = msg;
        let metoda = msg.get("method").cloned();
        let metoda_null = metoda.is_none() || metoda.as_ref().is_some_and(Value::is_null);
        let ident = msg.get("id").filter(|v| !v.is_null()).cloned();

        if metoda.as_ref().and_then(Value::as_str) == Some(GRUPA) && ident.is_none() {
            let puste = json!({});
            let params = match msg.get("params") {
                Some(v) if v.is_object() => v,
                _ => &puste,
            };
            let grupa = params.get("grupa").and_then(Value::as_str);
            let karta = params.get("karta").and_then(Value::as_str);
            let rozmowa = params.get("rozmowa").and_then(Value::as_str);
            let mut stan = zamek(&self.grupa);
            if stan.grupa.is_none() && grupa.is_some_and(|g| WZOR_GRUPY.is_match(g)) {
                stan.grupa = grupa.map(str::to_owned);
                if stan.karta.is_none() && karta.is_some_and(|k| WZOR_KARTY.is_match(k)) {
                    stan.karta = karta.map(str::to_owned);
                }
                if stan.rozmowa.is_none() && rozmowa.is_some_and(|r| WZOR_KARTY.is_match(r)) {
                    stan.rozmowa = rozmowa.map(str::to_owned);
                }
            }
            return;
        }
        if metoda_null {
            kolejka.push(msg);
            return;
        }
        let metoda_tekst = metoda.as_ref().map(|v| tekst_py(Some(v))).unwrap_or_default();
        let metoda_str = metoda.as_ref().and_then(Value::as_str).unwrap_or("");
        if !METODY.contains(&metoda_str) {
            self.blad_rpc(
                ident.as_ref(),
                -32601,
                &format!("metoda {metoda_tekst} wyłączona w Komputerze Jarva"),
            );
            return;
        }
        if let Some(idv) = &ident {
            if zamek(&self.wywolania).contains_key(&IdKlucz::z_value(idv)) {
                self.blad_rpc(Some(idv), -32600, "id żądania jest już w toku");
                return;
            }
        }
        if let Some(Value::String(s)) = ident.as_ref() {
            if s.starts_with(WEWNETRZNE) {
                self.blad_rpc(ident.as_ref(), -32600, "id zastrzeżone dla wejścia Komputera");
                return;
            }
        }
        if metoda_str == "tools/call" {
            let puste = json!({});
            let params = match msg.get("params") {
                Some(v) if v.is_object() => v.clone(),
                _ => puste,
            };
            let nazwa = match params.get("name") {
                Some(v) => tekst_py(Some(v)),
                None => String::new(),
            };
            let mut args_val = match params.get("arguments") {
                Some(v) if prawda(v) => v.clone(),
                _ => json!({}),
            };
            if !args_val.is_object() {
                self.blad_rpc(ident.as_ref(), -32602, "arguments musi być obiektem");
                return;
            }
            let mut w = self.ocen(&nazwa, &args_val);
            if w.wolno() && jarvo_logika_komputera::infra_zasady::DZIALANIA.contains(&nazwa.as_str()) {
                let (bez_zmian, w2, swieze) = self.swiezy_element(&nazwa, &args_val, w);
                w = w2;
                if !bez_zmian {
                    let mut nowe_params = match msg.get("params").and_then(Value::as_object) {
                        Some(m) => m.clone(),
                        None => Map::new(),
                    };
                    nowe_params.insert("arguments".to_owned(), swieze.clone());
                    if let Some(obj) = msg.as_object_mut() {
                        obj.insert("params".to_owned(), Value::Object(nowe_params));
                    }
                    args_val = swieze;
                }
            }
            self.zapisz(&nazwa, &args_val, &w);
            if !w.wolno() {
                if let Some(idv) = &ident {
                    self.do_agenta_callback(json!({
                        "jsonrpc": "2.0",
                        "id": idv,
                        "result": jarvo_logika_komputera::infra_zasady::wynik_odmowy(&w)
                    }));
                }
                return;
            }
            if let Some(idv) = &ident {
                zamek(&self.wywolania).insert(IdKlucz::z_value(idv), (nazwa.clone(), args_val.clone()));
            }
        } else if let Some(idv) = &ident {
            zamek(&self.wywolania).insert(IdKlucz::z_value(idv), (metoda_str.to_owned(), json!({})));
        }
        kolejka.push(msg);
    }

    fn ocen_zasad(&self, nazwa: &str, args: &Value) -> Werdykt {
        let mut maska = |t: &str| -> Result<String, crate::sterownik::Blad> { Ok(t.to_owned()) };
        match jarvo_logika_komputera::infra_zasady::ocen(nazwa, args, &*self.ctx, &mut maska) {
            Ok(w) => w,
            Err(e) => {
                log(&format!("sesja {}: błąd zasady dla {nazwa}: {}", self.nr, e.tekst));
                Werdykt::nowy(
                    jarvo_logika_komputera::infra_zasady::ODMOWA,
                    "blad_zasady",
                    "wewnętrzny błąd zasad; działanie wstrzymane",
                    "",
                    json!({}),
                )
            }
        }
    }

    fn ocen(&self, nazwa: &str, args: &Value) -> Werdykt {
        let w = self.ocen_zasad(nazwa, args);
        if w.wolno() && jarvo_logika_komputera::infra_zasady::ekran_sesji().contains(&nazwa) {
            if let Some(odmowa) = self.ekran_sesji(nazwa) {
                return odmowa;
            }
        }
        if w.wolno()
            && jarvo_logika_komputera::infra_zasady::DZIALANIA.contains(&nazwa)
            && self.ekran.as_ref().map(|e| e.limit()).unwrap_or(false)
        {
            let limit = *zamek(&self.limit_dzialan);
            return Werdykt::nowy(
                jarvo_logika_komputera::infra_zasady::ODMOWA,
                "limit",
                format!("ponad {limit} działań na minutę; zwolnij"),
                "",
                json!({}),
            );
        }
        w
    }

    pub(crate) fn ekran_sesji(&self, nazwa: &str) -> Option<Werdykt> {
        let ekran = self.ekran.as_ref()?;
        let klucz = self.klucz_ekranu();
        let opis = self.opis_ekranu();
        let widok = jarvo_logika_komputera::infra_zasady::widok().contains(&nazwa);
        let z = ekran.zajmij(&klucz, &opis, widok)?;
        let mapa = z.as_object()?;
        if let Some(Value::String(zmieniony)) = mapa.get("zmieniony") {
            return Some(Werdykt::nowy(
                jarvo_logika_komputera::infra_zasady::ODMOWA,
                "ekran_zmieniony",
                format!(
                    "od Twojego ostatniego wywołania ekranem sterowała inna sesja Jarva ({zmieniony}), więc strona może być inna niż wtedy; najpierw get_window_state (narzędzie `komputer`: patrz) albo navigate (idz), potem działaj"
                ),
                "",
                json!({}),
            ));
        }
        let przez = mapa.get("przez").and_then(Value::as_str).unwrap_or("").to_owned();
        let temu = mapa.get("temu").and_then(Value::as_f64).unwrap_or(0.0);
        let za = mapa.get("za").and_then(Value::as_f64);
        let za_int = za.map(|x| x.ceil() as i64);
        let kolejka = mapa.get("kolejka").and_then(Value::as_i64).unwrap_or(0);
        let wolny = mapa.get("wolny").map(prawda).unwrap_or(false);
        let zajete_s = *zamek(&self.zajete_s);
        let kiedy = match za_int {
            Some(za) => format!("zwolni się najpóźniej za {za} s"),
            None => format!(
                "Komputer jest wstrzymany, a ekran czeka na tamtą sesję: zwolni się {zajete_s} s po wznowieniu bez jej wywołań"
            ),
        };
        let opis_tekst = if wolny {
            let za_tekst = za_int.map(|z| z.to_string()).unwrap_or_else(|| "None".to_owned());
            format!(
                "ekran właśnie się zwolnił, ale czeka na niego sesja Jarva odesłana przed Tobą; zwolni się dla Ciebie najpóźniej za {za_tekst} s, gdy tamta nie wróci"
            )
        } else {
            format!(
                "ekran ma teraz inna sesja Jarva ({przez}, ostatnie wywołanie {} s temu); {kiedy} albo wcześniej, gdy tamta sesja skończy",
                temu as i64
            )
        };
        let powod = format!(
            "{opis_tekst}. Jesteś {kolejka}. w kolejce do ekranu: spróbuj znowu po tym czasie, a ekran dostaniesz przed sesjami, które przyszły po Tobie. Do tego czasu nie patrz na stronę i nic na niej nie rób albo odłóż pracę na ekranie"
        );
        let mut dane = Map::new();
        dane.insert("przez".to_owned(), Value::String(przez));
        dane.insert("kolejka".to_owned(), json!(kolejka));
        if let Some(za) = za_int {
            dane.insert("za_s".to_owned(), json!(za));
        }
        Some(Werdykt::nowy(
            jarvo_logika_komputera::infra_zasady::ODMOWA,
            "zajete",
            powod,
            "",
            Value::Object(dane),
        ))
    }

    fn zapisz(&self, nazwa: &str, _args: &Value, w: &Werdykt) {
        if jarvo_logika_komputera::infra_zasady::ODCZYT.contains(&nazwa) && w.wolno() {
            return;
        }
        let mut wpis = Map::new();
        wpis.insert("sesja".to_owned(), json!(self.nr));
        wpis.insert("narzedzie".to_owned(), Value::String(nazwa.to_owned()));
        wpis.insert("decyzja".to_owned(), Value::String(w.decyzja.clone()));
        if !w.kod.is_empty() {
            wpis.insert("zasada".to_owned(), Value::String(w.kod.clone()));
        }
        if !w.cel.is_empty() {
            wpis.insert("cel".to_owned(), Value::String(przyciety(&w.cel, 100)));
        }
        if let Some(dane) = w.dane.as_object() {
            for (k, v) in dane {
                wpis.insert(k.clone(), v.clone());
            }
        }
        if !matches!(
            w.decyzja.as_str(),
            jarvo_logika_komputera::infra_zasady::TAK | jarvo_logika_komputera::infra_zasady::WSTRZYMANE
        ) {
            wpis.insert("powod".to_owned(), Value::String(przyciety(&w.powod, 200)));
        }
        if let Some(d) = &self.dziennik {
            d.zapisz(Value::Object(wpis));
        }
    }

    pub(crate) fn swiezy_element(&self, nazwa: &str, args: &Value, w: Werdykt) -> (bool, Werdykt, Value) {
        let cel = self.ctx.element_celu(args);
        let Some((m, mut indeks)) = cel else {
            let ma_cel = |d: Option<&Value>| -> bool {
                d.and_then(Value::as_object)
                    .map(|mapa| {
                        mapa.get("element_token").map(prawda).unwrap_or(false)
                            || mapa.get("element_index").map(|v| !v.is_null()).unwrap_or(false)
                    })
                    .unwrap_or(false)
            };
            if !ma_cel(Some(args)) && !ma_cel(args.get("target")) {
                return (true, w, args.clone());
            }
            return (
                false,
                Werdykt::nowy(
                    jarvo_logika_komputera::infra_zasady::ODMOWA,
                    "nieznany_cel",
                    "elementu nie ma w migawkach tej sesji; zrób get_window_state i wybierz element z niej",
                    w.cel.clone(),
                    json!({}),
                ),
                args.clone(),
            );
        };
        let mut zapytanie = Map::new();
        zapytanie.insert("pid".to_owned(), m.okno.0.clone());
        zapytanie.insert("window_id".to_owned(), m.okno.1.clone());
        zapytanie.insert("include_screenshot".to_owned(), Value::Bool(false));
        if let Some(Value::String(sesja)) = args.get("session") {
            zapytanie.insert("session".to_owned(), Value::String(sesja.clone()));
        }
        let zapytanie = Value::Object(zapytanie);
        let odpowiedz = self.zapytaj_sterownik("get_window_state", &zapytanie);
        let wynik = odpowiedz.as_ref().and_then(|r| r.get("result"));
        let sc = match wynik {
            Some(w_val) if w_val.is_object() && !w_val.get("isError").map(prawda).unwrap_or(false) => {
                w_val.get("structuredContent")
            }
            _ => None,
        };
        let sid_val = sc.and_then(|s| if s.is_object() { s.get("snapshot_id") } else { None });
        let elementy_val = sc.and_then(|s| if s.is_object() { s.get("elements") } else { None });
        let (Some(Value::String(sid)), Some(Value::Array(elementy_lista))) = (sid_val, elementy_val) else {
            return (
                false,
                Werdykt::nowy(
                    jarvo_logika_komputera::infra_zasady::ODMOWA,
                    "element_zmieniony",
                    "nie udało się sprawdzić elementu w świeżym drzewie okna (okno zniknęło albo sterownik nie odpowiedział); zrób get_window_state jeszcze raz",
                    w.cel.clone(),
                    json!({}),
                ),
                args.clone(),
            );
        };
        let mut nowe: HashMap<i64, Value> = HashMap::new();
        for e in elementy_lista {
            if let Some(obj) = e.as_object() {
                if let Some(idx) = obj.get("element_index").and_then(jako_i64_val) {
                    nowe.insert(idx, e.clone());
                }
            }
        }
        let mut przeniesiony: Option<i64> = None;
        if !KontekstCDP::ten_sam(&m.elementy, &nowe, indeks) {
            match KontekstCDP::jedyny_taki(&m.elementy, &nowe, indeks) {
                Some(nowy_indeks) => {
                    przeniesiony = Some(nowy_indeks);
                    indeks = nowy_indeks;
                }
                None => {
                    return (
                        false,
                        Werdykt::nowy(
                            jarvo_logika_komputera::infra_zasady::ODMOWA,
                            "element_zmieniony",
                            format!(
                                "strona zmieniła się od Twojego widoku, więc nic nie kliknąłem: {}. Odśwież widok (get_window_state, w narzędziu `komputer`: patrz) i działaj numerem z nowego widoku",
                                KontekstCDP::opis_zmiany(&m.elementy, &nowe, indeks)
                            ),
                            w.cel.clone(),
                            json!({}),
                        ),
                        args.clone(),
                    );
                }
            }
        }
        let token = match nowe
            .get(&indeks)
            .and_then(|e| e.get("element_token"))
            .and_then(Value::as_str)
        {
            Some(t) => t.to_owned(),
            None => format!("{sid}:{indeks}"),
        };
        let mut swieze = args.clone();
        fn podmien(d: &mut Value, token: &str, sid: &str, przeniesiony: Option<i64>) {
            if let Some(mapa) = d.as_object_mut() {
                if mapa.get("element_token").map(prawda).unwrap_or(false) {
                    mapa.insert("element_token".to_owned(), Value::String(token.to_owned()));
                }
                if mapa.get("snapshot_id").map(prawda).unwrap_or(false) {
                    mapa.insert("snapshot_id".to_owned(), Value::String(sid.to_owned()));
                    if przeniesiony.is_some() && mapa.get("element_index").map(|v| !v.is_null()).unwrap_or(false) {
                        if let Some(pi) = przeniesiony {
                            mapa.insert("element_index".to_owned(), json!(pi));
                        }
                    }
                }
            }
        }
        podmien(&mut swieze, &token, sid, przeniesiony);
        if let Some(target) = swieze.get_mut("target") {
            podmien(target, &token, sid, przeniesiony);
        }
        let mut w = w;
        if przeniesiony.is_some() {
            let sc_val = sc.cloned().unwrap_or_else(|| json!({}));
            self.ctx.zapamietaj("get_window_state", &zapytanie, &sc_val);
            w = self.ocen_zasad(nazwa, &swieze);
        }
        (false, w, swieze)
    }

    fn zapytaj_sterownik(&self, nazwa: &str, args: &Value) -> Option<Value> {
        if self.id == 0 {
            return None;
        }
        let numer = self.wewn_n.fetch_add(1, Ordering::SeqCst) + 1;
        let ident = format!("{WEWNETRZNE}{numer}");
        let czeka = Arc::new(Pending {
            odpowiedz: Mutex::new(None),
            cv: Condvar::new(),
        });
        zamek(&self.wewn).insert(ident.clone(), Arc::clone(&czeka));
        self.do_sterownika_callback(json!({
            "jsonrpc": "2.0",
            "id": ident.clone(),
            "method": "tools/call",
            "params": {"name": nazwa, "arguments": args}
        }));
        let czas = *zamek(&self.czas_migawki);
        let deadline = Instant::now() + Duration::from_secs_f64(czas.max(0.0));
        let mut g = zamek(&czeka.odpowiedz);
        loop {
            if g.is_some() {
                break;
            }
            if self.koniec.load(Ordering::SeqCst) || Instant::now() >= deadline {
                break;
            }
            let pozostalo = deadline.saturating_duration_since(Instant::now());
            let czekaj = pozostalo.min(Duration::from_secs_f64(0.2));
            let (ng, _) = czeka.cv.wait_timeout(g, czekaj).unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
        let wynik = (*g).clone();
        drop(g);
        zamek(&self.wewn).remove(&ident);
        wynik
    }

    pub(crate) fn od_sterownika(&self, linia: &[u8]) {
        let msg = match serde_json::from_slice::<Value>(linia) {
            Ok(msg) => msg,
            Err(_) => return,
        };
        let wewn_id = msg.as_object().and_then(|obj| {
            let id = obj.get("id").and_then(Value::as_str)?;
            if id.starts_with(WEWNETRZNE) && (obj.contains_key("result") || obj.contains_key("error")) {
                Some(id.to_owned())
            } else {
                None
            }
        });
        if let Some(id) = wewn_id {
            let czeka = { zamek(&self.wewn).get(&id).cloned() };
            if let Some(czeka) = czeka {
                *zamek(&czeka.odpowiedz) = Some(msg);
                czeka.cv.notify_all();
            }
            return;
        }
        let msg = if msg.as_object().is_some_and(|o| o.contains_key("id"))
            && (msg.get("result").is_some() || msg.get("error").is_some())
        {
            self.po_odpowiedzi(msg)
        } else {
            msg
        };
        self.do_agenta_callback(msg);
    }

    fn po_odpowiedzi(&self, mut msg: Value) -> Value {
        let (nazwa, args): (Option<String>, Value) = if let Some(idv) = msg.get("id") {
            let klucz = IdKlucz::z_value(idv);
            match zamek(&self.wywolania).remove(&klucz) {
                Some((n, a)) => (Some(n), a),
                None => (None, json!({})),
            }
        } else {
            (None, json!({}))
        };
        if let Some(obj) = msg.as_object_mut() {
            if let Some(Value::Object(blad)) = obj.get_mut("error") {
                if let Some(Value::String(tekst)) = blad.get("message").cloned() {
                    let (nowy, _) = jarvo_logika_komputera::infra_zasady::ukryj_sekrety(&tekst);
                    blad.insert("message".to_owned(), Value::String(nowy));
                }
            }
        }
        if !matches!(msg.get("result"), Some(Value::Object(_))) {
            return msg;
        }
        if nazwa.as_deref() == Some("initialize") {
            if let Some(Value::Object(wynik)) = msg.get_mut("result") {
                let stare = match wynik.get("instructions") {
                    Some(v) if prawda(v) => tekst_py(Some(v)),
                    _ => String::new(),
                };
                wynik.insert(
                    "instructions".to_owned(),
                    Value::String(format!("{stare}{}", jarvo_logika_komputera::infra_zasady::INSTRUKCJE)),
                );
            }
        } else if nazwa.as_deref() == Some("tools/list") {
            if let Some(Value::Object(wynik)) = msg.get_mut("result") {
                let narzedzia = wynik
                    .get("tools")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let przefiltrowane: Vec<Value> = narzedzia
                    .into_iter()
                    .filter(|t| {
                        t.get("name")
                            .and_then(Value::as_str)
                            .is_some_and(|n| jarvo_logika_komputera::infra_zasady::dostepne().contains(&n))
                    })
                    .collect();
                wynik.insert("tools".to_owned(), Value::Array(przefiltrowane));
            }
        } else {
            let wynik = msg.get("result").cloned().unwrap_or(Value::Null);
            let nowy = self.po_wyniku(nazwa.as_deref(), &args, wynik);
            if let Some(obj) = msg.as_object_mut() {
                obj.insert("result".to_owned(), nowy);
            }
        }
        msg
    }

    fn po_wyniku(&self, nazwa: Option<&str>, args: &Value, mut wynik: Value) -> Value {
        let sc_opt = wynik.get("structuredContent").cloned();
        let dost = nazwa.is_some_and(|n| jarvo_logika_komputera::infra_zasady::dostepne().contains(&n));
        let jest_blad = wynik.get("isError").map(prawda).unwrap_or(false);
        if dost && !jest_blad {
            if let Some(n) = nazwa {
                let sc_val = match &sc_opt {
                    Some(v) if v.is_object() => v.clone(),
                    _ => json!({}),
                };
                self.ctx.zapamietaj(n, args, &sc_val);
            }
        }
        let mut ukryte: i64 = 0;
        if let Some(Value::Array(content)) = wynik.get_mut("content") {
            for c in content.iter_mut() {
                if let Some(obj) = c.as_object_mut() {
                    if obj.get("type").and_then(Value::as_str) == Some("text") {
                        if let Some(Value::String(tekst)) = obj.get("text").cloned() {
                            let (nowy, n) = jarvo_logika_komputera::infra_zasady::ukryj_sekrety(&tekst);
                            obj.insert("text".to_owned(), Value::String(nowy));
                            ukryte += n;
                        }
                    }
                }
            }
        }
        if let Some(sc_val) = sc_opt {
            if !sc_val.is_null() {
                let (nowy, n) = jarvo_logika_komputera::infra_zasady::ukryj_w_strukturze(&sc_val);
                ukryte += n;
                if let Some(obj) = wynik.as_object_mut() {
                    obj.insert("structuredContent".to_owned(), nowy);
                }
            }
        }
        if ukryte > 0 {
            if let Some(d) = &self.dziennik {
                let narzedzie = match nazwa {
                    Some(n) => Value::String(n.to_owned()),
                    None => Value::Null,
                };
                d.zapisz(json!({
                    "sesja": self.nr,
                    "narzedzie": narzedzie,
                    "decyzja": "ukryte",
                    "sekrety": ukryte
                }));
            }
        }
        wynik
    }

    pub(crate) fn zamknij(&self) {
        self.koniec.store(true, Ordering::SeqCst);
        let mapa = zamek(&self.wewn);
        for czeka in mapa.values() {
            czeka.cv.notify_all();
        }
    }
}
