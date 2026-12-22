use super::*;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::{JoinHandle, ThreadId};
use std::time::{Duration, Instant};

static LICZNIK_SESJI: AtomicU64 = AtomicU64::new(0);

#[derive(Default)]
struct GrupaSesji {
    grupa: Option<String>,
    karta: Option<String>,
    rozmowa: Option<String>,
}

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
                        IdKlucz::Str(format!("f:{:?}", f))
                    }
                } else {
                    IdKlucz::Str(n.to_string())
                }
            }
            other => IdKlucz::Str(jarvo_rdzen::fundament::json::dumps_zwiezly(other)),
        }
    }
}

struct Wewn {
    odpowiedz: Mutex<Option<Value>>,
    gotowe: Condvar,
}

enum BladRezerwacji {
    KoniecTury,
    Zgoda(zgoda::BladZgody),
}

impl BladRezerwacji {
    fn nazwa_typu(&self) -> &'static str {
        match self {
            BladRezerwacji::KoniecTury => "_KoniecTury",
            BladRezerwacji::Zgoda(zgoda::BladZgody::Io(_)) => "OSError",
            BladRezerwacji::Zgoda(_) => "ValueError",
        }
    }

    fn jest_koniec_tury(&self) -> bool {
        matches!(self, BladRezerwacji::KoniecTury)
    }
}

/// Jedno połączenie z kanałem `cua`: agent ↔ zasady (rdzeń z kontenera) ↔ sterownik CDP w tym procesie.
pub(crate) struct SesjaNatywna {
    nr: u64,
    wejscie: Arc<Wejscie>,
    ctx: KontekstCDP,
    strumien: Arc<jarvo_rdzen::komputer_kanal::Strumien>,
    pisz: Mutex<()>,
    wywolania: Mutex<HashMap<IdKlucz, (String, Value)>>,
    koniec: AtomicBool,
    wewn: Mutex<HashMap<String, Arc<Wewn>>>,
    wewn_n: AtomicU64,
    grupa: Mutex<GrupaSesji>,
    kolejka: Mutex<VecDeque<Option<Value>>>,
    kolejka_cv: Condvar,
    pracownik: Mutex<Option<JoinHandle<()>>>,
    pracownik_id: Mutex<Option<ThreadId>>,
    w_toku: Mutex<usize>,
    bezczynny: Condvar,
    konfig: Mutex<Value>,
    pierwsza: AtomicBool,
    ostatnio: Mutex<f64>,
    uwagi: Mutex<Vec<String>>,
    platnosc: Mutex<Option<(String, String)>>,
    bank_po_kliku: Mutex<Option<u64>>,
    wpis_sejfu: Mutex<Option<(u64, String)>>,
    ja: OnceLock<Weak<SesjaNatywna>>,
}

impl SesjaNatywna {
    pub(crate) fn nowa(
        strumien: jarvo_rdzen::komputer_kanal::Strumien,
        wejscie: Arc<Wejscie>,
    ) -> Arc<Self> {
        let nr = LICZNIK_SESJI.fetch_add(1, Ordering::SeqCst) + 1;
        let ctx = KontekstCDP::nowy(nr, Arc::clone(&wejscie));
        let sesja = Arc::new(Self {
            nr,
            wejscie,
            ctx,
            strumien: Arc::new(strumien),
            pisz: Mutex::new(()),
            wywolania: Mutex::new(HashMap::new()),
            koniec: AtomicBool::new(false),
            wewn: Mutex::new(HashMap::new()),
            wewn_n: AtomicU64::new(0),
            grupa: Mutex::new(GrupaSesji::default()),
            kolejka: Mutex::new(VecDeque::new()),
            kolejka_cv: Condvar::new(),
            pracownik: Mutex::new(None),
            pracownik_id: Mutex::new(None),
            w_toku: Mutex::new(0),
            bezczynny: Condvar::new(),
            konfig: Mutex::new(json!({
                "capture_scope": "window",
                "capture_mode": "som",
                "max_image_dimension": null
            })),
            pierwsza: AtomicBool::new(true),
            ostatnio: Mutex::new(czas()),
            uwagi: Mutex::new(Vec::new()),
            platnosc: Mutex::new(None),
            bank_po_kliku: Mutex::new(None),
            wpis_sejfu: Mutex::new(None),
            ja: OnceLock::new(),
        });
        let _ = sesja.ja.set(Arc::downgrade(&sesja));
        sesja.ctx.ustaw_zadanie(Arc::downgrade(&sesja));
        sesja
    }

    pub(crate) fn numer(&self) -> u64 {
        self.nr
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

    pub(crate) fn karta_grupy(&self) -> Option<String> {
        zamek(&self.grupa).karta.clone().filter(|s| !s.is_empty())
    }

    pub(crate) fn rozmowa(&self) -> Option<String> {
        zamek(&self.grupa).rozmowa.clone().filter(|s| !s.is_empty())
    }

    pub(crate) fn ostatnio(&self) -> f64 {
        *zamek(&self.ostatnio)
    }

    pub(crate) fn pid_klienta(&self) -> Option<i32> {
        self.strumien.pid_drugiej_strony(false)
    }

    pub(crate) fn opis_ekranu(&self) -> String {
        let karta_grupy = self.karta_grupy();
        if karta_grupy.is_none() {
            if let Some((karta, _)) = self.ctx.karta_wartosc() {
                return format!("karta {karta}");
            }
        }
        if let Some(karta) = karta_grupy {
            return format!("karta {karta}");
        }
        if let Some(rozmowa) = self.rozmowa() {
            let skrot: String = rozmowa.chars().take(8).collect();
            return format!("rozmowa Jarva {skrot} bez karty kanbana");
        }
        format!("rozmowa Jarva bez karty kanbana, sesja {}", self.nr)
    }

    pub(crate) fn obsluz(&self) {
        let mut bufor: Vec<u8> = Vec::new();
        loop {
            if self.koniec.load(Ordering::SeqCst) {
                break;
            }
            let kawalek = match self
                .strumien
                .recv(65536, &mut || Ok::<(), std::io::Error>(()))
            {
                Ok(k) => k,
                Err(_) => break,
            };
            if kawalek.is_empty() {
                break;
            }
            bufor.extend_from_slice(&kawalek);
            while let Some(pos) = bufor.iter().position(|&b| b == b'\n') {
                let linia: Vec<u8> = bufor[..pos].to_vec();
                bufor.drain(..=pos);
                if linia_niepusta(&linia) {
                    self._od_agenta(&linia);
                }
            }
            if bufor.len() > MAKS_ZADANIE {
                log(&format!(
                    "sesja {}: wiadomość ponad {MAKS_ZADANIE} bajtów, koniec sesji",
                    self.nr
                ));
                break;
            }
        }
        self.zamknij();
    }

    fn _od_agenta(&self, linia: &[u8]) {
        *zamek(&self.ostatnio) = czas();
        let pierwsza = self.pierwsza.swap(false, Ordering::SeqCst);
        if zawiera_bajty(linia, KARTA.as_bytes()) {
            if let Ok(Value::Object(obj)) = serde_json::from_slice::<Value>(linia) {
                if obj.get("method").and_then(Value::as_str) == Some(KARTA)
                    && obj.get("id").map(|v| v.is_null()).unwrap_or(true)
                {
                    if pierwsza {
                        self._karta(obj.get("params"));
                    }
                    return;
                }
            }
        }
        self._od_agenta_bazowy(linia);
    }

    fn _karta(&self, params: Option<&Value>) {
        let puste = json!({});
        let params = match params {
            Some(v) if v.is_object() => v,
            _ => &puste,
        };
        let karta = params.get("karta").and_then(Value::as_str);
        let tablica_val = match params.get("tablica") {
            Some(v) if prawda(v) => v.clone(),
            _ => Value::String("default".to_owned()),
        };
        let tablica = tablica_val.as_str();
        if let (Some(karta), Some(tablica)) = (karta, tablica) {
            if zgoda::KARTA.is_match(karta) && zgoda::TABLICA.is_match(tablica) {
                self.ctx
                    .ustaw_karte(Some((karta.to_owned(), tablica.to_owned())));
                log(&format!(
                    "sesja {}: karta {karta} (tablica {tablica})",
                    self.nr
                ));
            }
        }
    }

    fn _od_agenta_bazowy(&self, linia: &[u8]) {
        let msg = match serde_json::from_slice::<Value>(linia) {
            Ok(v) => v,
            Err(_) => {
                self.do_agenta(json!({
                    "jsonrpc": "2.0",
                    "id": null,
                    "error": {"code": -32700, "message": "parse error"}
                }));
                return;
            }
        };
        if !msg.is_object() {
            self.do_agenta(json!({
                "jsonrpc": "2.0",
                "id": null,
                "error": {"code": -32600, "message": "batch wyłączony w Komputerze Jarva"}
            }));
            return;
        }
        let mut msg = msg;
        let metoda = msg.get("method").cloned();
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
            if stan.grupa.is_none()
                && grupa.is_some_and(|g| WZOR_GRUPY.is_match(g))
            {
                stan.grupa = grupa.map(str::to_owned);
                if stan.karta.is_none() && karta.is_some_and(|k| WZOR_KARTY.is_match(k)) {
                    stan.karta = karta.map(str::to_owned);
                }
                if stan.rozmowa.is_none()
                    && rozmowa.is_some_and(|r| WZOR_KARTY.is_match(r))
                {
                    stan.rozmowa = rozmowa.map(str::to_owned);
                }
            }
            return;
        }
        if metoda.as_ref().map(|v| v.is_null()).unwrap_or(true) {
            self.do_sterownika(msg);
            return;
        }
        let metoda_tekst = tekst_py(metoda.as_ref());
        let metoda_s = metoda.as_ref().and_then(Value::as_str);
        let znana = metoda_s.is_some_and(|m| METODY.contains(&m));
        if !znana {
            self._blad_rpc(
                ident.as_ref(),
                -32601,
                &format!("metoda {metoda_tekst} wyłączona w Komputerze Jarva"),
            );
            return;
        }
        if let Some(idv) = &ident {
            if zamek(&self.wywolania).contains_key(&IdKlucz::z_value(idv)) {
                self._blad_rpc(ident.as_ref(), -32600, "id żądania jest już w toku");
                return;
            }
        }
        if let Some(Value::String(s)) = &ident {
            if s.starts_with(WEWNETRZNE) {
                self._blad_rpc(
                    ident.as_ref(),
                    -32600,
                    "id zastrzeżone dla wejścia Komputera",
                );
                return;
            }
        }
        let metoda_str = metoda_s.unwrap_or("");
        if metoda_str == "tools/call" {
            let puste = json!({});
            let params = match msg.get("params") {
                Some(v) if v.is_object() => v,
                _ => &puste,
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
                self._blad_rpc(ident.as_ref(), -32602, "arguments musi być obiektem");
                return;
            }
            let mut w = self._ocen(&nazwa, &args_val);
            if w.wolno() && jarvo_rdzen::infra_zasady::DZIALANIA.contains(&nazwa.as_str()) {
                let (w2, swieze) = self._swiezy_element(&nazwa, &args_val, w);
                w = w2;
                if swieze != args_val {
                    let nowe_params = {
                        let mut mapa = match msg.get("params").and_then(Value::as_object) {
                            Some(m) => m.clone(),
                            None => Map::new(),
                        };
                        mapa.insert("arguments".to_owned(), swieze.clone());
                        Value::Object(mapa)
                    };
                    if let Some(obj) = msg.as_object_mut() {
                        obj.insert("params".to_owned(), nowe_params);
                    }
                    args_val = swieze;
                }
            }
            self._zapisz(&nazwa, &args_val, &mut w);
            if !w.wolno() {
                if let Some(idv) = &ident {
                    self.do_agenta(json!({
                        "jsonrpc": "2.0",
                        "id": idv.clone(),
                        "result": jarvo_rdzen::infra_zasady::wynik_odmowy(&w)
                    }));
                }
                return;
            }
            if let Some(idv) = &ident {
                zamek(&self.wywolania).insert(
                    IdKlucz::z_value(idv),
                    (nazwa.clone(), args_val.clone()),
                );
            }
        } else if let Some(idv) = &ident {
            zamek(&self.wywolania).insert(
                IdKlucz::z_value(idv),
                (metoda_str.to_owned(), json!({})),
            );
        }
        self.do_sterownika(msg);
    }

    fn do_sterownika(&self, wiadomosc: Value) {
        let ma_pracownika = zamek(&self.pracownik).is_some();
        if !ma_pracownika {
            let mut p = zamek(&self.pracownik);
            if p.is_none() {
                if let Some(ja) = self.ja.get().and_then(Weak::upgrade) {
                    match std::thread::Builder::new()
                        .name(format!("sterownik-{}", self.nr))
                        .spawn(move || ja._pracuj())
                    {
                        Ok(handle) => *p = Some(handle),
                        Err(e) => log(&format!("sesja {}: wątek sterownika: {e}", self.nr)),
                    }
                }
            }
        }
        {
            let mut w = zamek(&self.w_toku);
            *w += 1;
        }
        {
            let mut k = zamek(&self.kolejka);
            k.push_back(Some(wiadomosc));
        }
        self.kolejka_cv.notify_all();
    }

    fn _pracuj(self: Arc<Self>) {
        *zamek(&self.pracownik_id) = Some(std::thread::current().id());
        loop {
            let msg = {
                let mut k = zamek(&self.kolejka);
                loop {
                    if let Some(m) = k.pop_front() {
                        break m;
                    }
                    k = self
                        .kolejka_cv
                        .wait(k)
                        .unwrap_or_else(|e| e.into_inner());
                }
            };
            let Some(msg) = msg else {
                return;
            };
            let odp = self.przetworz_wiadomosc(&msg);
            if let Some(odp) = odp {
                self._z_sterownika(odp);
            }
            {
                let mut w = zamek(&self.w_toku);
                if *w > 0 {
                    *w -= 1;
                }
                self.bezczynny.notify_all();
            }
        }
    }

    fn przetworz_wiadomosc(&self, msg: &Value) -> Option<Value> {
        let Some(sterownik) = self.wejscie.sterownik() else {
            let id = msg.get("id").filter(|v| !v.is_null())?;
            return Some(json!({
                "jsonrpc": "2.0",
                "id": id.clone(),
                "error": {
                    "code": -32603,
                    "message": "sterownik Komputera: RuntimeError: przeglądarka Jarva właśnie startuje"
                }
            }));
        };
        let snapshot = { zamek(&self.konfig).clone() };
        let mut lokalny = snapshot.clone();
        let wl = self.klucz_ekranu().to_wl();
        let wynik = {
            let mut wykonaj = |nazwa: &str, args: Value| self._krok(nazwa, args);
            let wykonaj_ref: &mut dyn FnMut(&str, Value) -> Value = &mut wykonaj;
            sterownik.obsluz_mcp(msg, &mut lokalny, Some(wykonaj_ref), Some(wl.as_str()))
        };
        if lokalny != snapshot {
            *zamek(&self.konfig) = lokalny;
        }
        wynik
    }

    fn _czekaj_na_sterownik(&self) -> bool {
        let mut w = zamek(&self.w_toku);
        let deadline = Instant::now() + Duration::from_secs_f64(CZAS_KOLEJKI);
        loop {
            if *w <= 0 {
                return true;
            }
            let teraz = Instant::now();
            if teraz >= deadline {
                return false;
            }
            let pozostalo = deadline.saturating_duration_since(teraz);
            let (ng, _) = self
                .bezczynny
                .wait_timeout(w, pozostalo)
                .unwrap_or_else(|e| e.into_inner());
            w = ng;
        }
    }

    fn _z_sterownika(&self, msg: Value) {
        if let Some(Value::String(id)) = msg.get("id").cloned() {
            if id.starts_with(WEWNETRZNE)
                && (msg.get("result").is_some() || msg.get("error").is_some())
            {
                let mapa = zamek(&self.wewn);
                if let Some(czeka) = mapa.get(&id) {
                    *zamek(&czeka.odpowiedz) = Some(msg);
                    czeka.gotowe.notify_all();
                }
                return;
            }
        }
        let mut msg = msg;
        if msg.get("id").is_some()
            && (msg.get("result").is_some() || msg.get("error").is_some())
        {
            msg = self._po_odpowiedzi(msg);
        }
        self.do_agenta(msg);
    }

    fn _w_pracowniku(&self) -> bool {
        *zamek(&self.pracownik_id) == Some(std::thread::current().id())
    }

    fn _ocen(&self, nazwa: &str, args: &Value) -> Werdykt {
        self.ctx.ustaw_probe(None);
        *zamek(&self.platnosc) = None;
        if let Some(odmowa) = self._cudze_okno(nazwa, args) {
            return odmowa;
        }
        if nazwa == "run_steps" {
            return self._ocen_paczke(args);
        }
        self.ctx.ustaw_adres_dzialania("");
        self.ctx.ustaw_zgoda_kliku(None);
        self.ctx.ustaw_polecenie(None);
        let jest_dzialaniem =
            jarvo_rdzen::infra_zasady::DZIALANIA.contains(&nazwa) || WLASNE.contains(&nazwa);
        if jest_dzialaniem && !self._w_pracowniku() && !self._czekaj_na_sterownik() {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "zajete",
                "poprzednie działanie jeszcze trwa; poczekaj na jego wynik i spróbuj znowu",
                "",
                json!({}),
            );
        }
        let w = if WLASNE.contains(&nazwa) {
            let w = if nazwa == WYPELNIJ_KARTE {
                self._ocen_karty(args)
            } else {
                self._ocen_hasla()
            };
            if w.wolno() && self.wejscie.ekran.limit() {
                return Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "limit",
                    format!("ponad {LIMIT_DZIALAN} działań na minutę; zwolnij"),
                    "",
                    json!({}),
                );
            }
            w
        } else {
            let s = self.wejscie.sterownik();
            if matches!(
                nazwa,
                "click" | "double_click" | "type_text" | "set_value" | "press_key"
            ) {
                if let Some(s) = &s {
                    let nr = self._okno_dzialania(args);
                    self.ctx.ustaw_okno_dzialania(nr);
                    let adres = match nr.and_then(|n| s.okno(n)) {
                        Some(okno) => {
                            let d = okno.stan();
                            d.url.clone()
                        }
                        None => String::new(),
                    };
                    self.ctx.ustaw_adres_dzialania(&adres);
                }
            }
            self._ocen_bazowy(nazwa, args)
        };
        if !w.wolno() || !jest_dzialaniem {
            return w;
        }
        let klucz = self.klucz_ekranu();
        let znak = (nazwa.to_owned(), w.cel.clone());
        if self.wejscie.powtorki.gdyby(&klucz, &znak) >= PETLA_ODMOWA {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "petla",
                format!(
                    "to już było: ten ciąg działań (ostatnie: {} {}) powtarzasz pod rząd {}. raz, a strona prowadzi w to samo miejsce. Nie powtarzaj go: sprawdź stan sprawy inną drogą (np. czy usługa nie jest już opłacona: konto w serwisie, historia karty płatniczej), zmień sposób albo zakończ z opisem tego, co widzisz",
                    nazwa, w.cel, PETLA_ODMOWA
                ),
                w.cel.clone(),
                json!({}),
            );
        }
        match self._druga_platnosc(nazwa, args) {
            Some(w2) => w2,
            None => w,
        }
    }

    fn _ocen_bazowy(&self, nazwa: &str, args: &Value) -> Werdykt {
        let w = self._ocen_zasad(nazwa, args);
        if w.wolno() && jarvo_rdzen::infra_zasady::ekran_sesji().contains(&nazwa) {
            if let Some(odmowa) = self._ekran_sesji(nazwa) {
                return odmowa;
            }
        }
        if w.wolno()
            && jarvo_rdzen::infra_zasady::DZIALANIA.contains(&nazwa)
            && self.wejscie.ekran.limit()
        {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "limit",
                format!("ponad {LIMIT_DZIALAN} działań na minutę; zwolnij"),
                "",
                json!({}),
            );
        }
        w
    }

    fn _ocen_zasad(&self, nazwa: &str, args: &Value) -> Werdykt {
        let sterownik = self.wejscie.sterownik();
        let mut maska = |t: &str| -> Result<String, Blad> {
            Ok(match &sterownik {
                Some(s) => s.bez_hasla(t),
                None => t.to_owned(),
            })
        };
        let natywne = match crate::zasady::ocen_wynik(nazwa, args, &self.ctx, &mut maska) {
            Ok(w) => w,
            Err(e) => {
                log(&format!(
                    "sesja {}: błąd zasady natywnej dla {}: {:?}",
                    self.nr, nazwa, e
                ));
                return Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "blad_zasady",
                    "wewnętrzny błąd zasad; działanie wstrzymane",
                    "",
                    json!({}),
                );
            }
        };
        if let Some(w) = natywne {
            return w;
        }
        let w = match jarvo_rdzen::infra_zasady::ocen(nazwa, args, &self.ctx, &mut maska) {
            Ok(w) => w,
            Err(e) => {
                log(&format!(
                    "sesja {}: błąd zasady dla {}: {:?}",
                    self.nr, nazwa, e
                ));
                return Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "blad_zasady",
                    "wewnętrzny błąd zasad; działanie wstrzymane",
                    "",
                    json!({}),
                );
            }
        };
        if w.wolno()
            && w.dane.get("zgoda").and_then(Value::as_str) == Some("platnosc")
            && self.ctx.polecenie_aktywne().is_none()
            && !matches!(nazwa, "click" | "double_click" | "set_value")
        {
            let tekst = match args.get("text") {
                Some(v) if prawda(v) => tekst_py(Some(v)),
                _ => String::new(),
            };
            if nazwa != "type_text" || tekst.contains('\r') || tekst.contains('\n') {
                return crate::zasady::odmowa_skrotu_platnosci();
            }
        }
        w
    }

    fn _ocen_hasla(&self) -> Werdykt {
        if self.ctx.wstrzymane() {
            let powod = self.ctx.powod_pauzy_str();
            let powod = if powod.is_empty() {
                "właściciel zatrzymał Komputer".to_owned()
            } else {
                powod
            };
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::WSTRZYMANE,
                "wstrzymane",
                format!("{powod}; patrzeć wolno, działać nie"),
                "",
                json!({}),
            );
        }
        Werdykt::nowy(
            jarvo_rdzen::infra_zasady::TAK,
            "",
            "",
            "hasło z sejfu",
            json!({}),
        )
    }

    fn _ocen_karty(&self, args: &Value) -> Werdykt {
        if self.ctx.wstrzymane() {
            let powod = self.ctx.powod_pauzy_str();
            let powod = if powod.is_empty() {
                "właściciel zatrzymał Komputer".to_owned()
            } else {
                powod
            };
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::WSTRZYMANE,
                "wstrzymane",
                format!("{powod}; patrzeć wolno, działać nie"),
                "",
                json!({}),
            );
        }
        let Some(Value::String(nazwa)) = args.get("card") else {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "karta",
                "card: nazwa wpisu karty w sejfie (małe litery, cyfry, - i _)",
                "",
                json!({}),
            );
        };
        let nazwa_ok = NAZWA_KARTY
            .find(nazwa)
            .map(|m| m.start() == 0 && m.end() == nazwa.len())
            .unwrap_or(false);
        if !nazwa_ok {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "karta",
                "card: nazwa wpisu karty w sejfie (małe litery, cyfry, - i _)",
                "",
                json!({}),
            );
        }
        let cel = format!("karta z sejfu „{nazwa}”");
        let s = self.wejscie.sterownik();
        if let Some(s) = &s {
            if !s.karta_w_sejfie(nazwa) {
                return Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "karta",
                    format!("w sejfie nie ma karty „{nazwa}”: zapisz ją z pliku sejfu konfiguracji z jej danymi poleceniem `jarvo komputer karta {nazwa} --z-pliku <plik>` albo czterema liniami na wejście tego polecenia"),
                    "",
                    json!({}),
                );
            }
        }
        let okno = s
            .as_ref()
            .and_then(|s| self._okno_dzialania(args).and_then(|nr| s.okno(nr)));
        let adres = match &okno {
            Some(okno) => {
                let d = okno.stan();
                d.url.clone()
            }
            None => String::new(),
        };
        if adres.starts_with("https://") {
            if let Some(s) = &s {
                if s.karta_floty(nazwa)
                    && self
                        .ctx
                        .tura_wlasciciela()
                        .is_some_and(|p| !p.is_empty())
                {
                    return Werdykt::nowy(
                        jarvo_rdzen::infra_zasady::TAK,
                        "",
                        "",
                        cel,
                        json!({}),
                    );
                }
            }
        }
        if adres.is_empty()
            || !zgoda::obejmuje(&crate::zasady::strona(&adres), Some(adres.as_str()))
        {
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "platnosc_odbiorca",
                "Nie potwierdzono sklepu. Sam adres pośrednika nie wystarcza. Nie wpisano danych.",
                cel,
                json!({}),
            );
        }
        if let Some(s) = &s {
            if s.karta_floty(nazwa) {
                if let Some(kanban) = self.wejscie.kanban.as_deref() {
                    if zgoda::blokada_sejfu(kanban, &adres) {
                        return Werdykt::nowy(
                            jarvo_rdzen::infra_zasady::ODMOWA,
                            "platnosc_wstrzymana",
                            "Decyzja nie pozwala na kolejną płatność albo nie można jej odczytać. Nie wpisano danych.",
                            cel,
                            json!({}),
                        );
                    }
                }
                return Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::TAK,
                    "",
                    "",
                    format!("karta z sejfu „{nazwa}” na polecenie właściciela"),
                    json!({}),
                );
            }
        }
        if self.wejscie.zgoda_platnosci(Some(adres.as_str())).is_none() {
            let inna = self.wejscie.zgoda_platnosci(None);
            let powod = if let Some(inna) = inna {
                let odbiorca = inna
                    .get("odbiorca")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let strona = if okno.is_some() {
                    crate::zasady::strona(&adres)
                } else {
                    "?".to_owned()
                };
                format!("zgoda właściciela jest na płatność w {odbiorca}, a ta strona to {strona}")
            } else {
                jarvo_rdzen::infra_zasady::bez_zgody("platnosc").unwrap_or_default()
            };
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::CZLOWIEK,
                "pole_wrazliwe",
                format!("wpisanie karty płatniczej ({powod})"),
                cel,
                json!({"kategoria": "platnosc"}),
            );
        }
        Werdykt::nowy(
            jarvo_rdzen::infra_zasady::TAK,
            "",
            "",
            cel,
            json!({}),
        )
    }

    fn _okno_dzialania(&self, args: &Value) -> Option<u64> {
        match self.ctx.element_celu(args) {
            Some((m, _)) => m.wid.as_ref().and_then(jako_nr),
            None => self.ctx.nr_okna(args),
        }
    }

    fn _druga_platnosc(&self, nazwa: &str, args: &Value) -> Option<Werdykt> {
        let s = self.wejscie.sterownik()?;
        if !matches!(nazwa, "click" | "double_click")
            || !jarvo_rdzen::infra_zasady::celowane(args)
        {
            return None;
        }
        let nr = self._okno_dzialania(args);
        let polecenie = self.ctx.polecenie_aktywne();
        if polecenie.is_none()
            && !nr.map(|n| self.wejscie.platnosc_w_toku(n)).unwrap_or(false)
            && self.ctx.zgoda_kliku().is_none()
        {
            return None;
        }
        let cel = self.ctx.cel_opis(args);
        let przycisk = jarvo_rdzen::infra_zasady::przycisk_wrazliwy(cel.as_ref());
        let okno = nr.and_then(|n| s.okno(n));
        let Some((etykieta_przycisku, kategoria)) = przycisk else {
            return None;
        };
        if kategoria.as_str() != "platnosc" {
            return None;
        }
        if polecenie.is_some() {
            if let Some(okno) = &okno {
                let etykieta_cf = jarvo_rdzen::zmiany_hosta::casefold(&etykieta_przycisku);
                let wybor = WYBOR.is_match(&etykieta_przycisku)
                    || matches!(
                        etykieta_cf.as_str(),
                        "kup" | "kup teraz" | "buy now" | "checkout" | "blik" | "przelew"
                    );
                if !wybor {
                    let (url, tytul) = {
                        let d = okno.stan();
                        (d.url.clone(), d.tytul.clone())
                    };
                    *zamek(&self.platnosc) = Some((crate::zasady::strona(&url), tytul));
                }
                return None;
            }
        }
        let (url, tytul_okna) = match &okno {
            Some(o) => {
                let d = o.stan();
                (d.url.clone(), d.tytul.clone())
            }
            None => (String::new(), String::new()),
        };
        let adres_dzialania = self.ctx.adres_dzialania();
        if okno.is_none() || url.is_empty() || url != adres_dzialania {
            return Some(Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "platnosc_odbiorca",
                "Strona płatności uległa zmianie. Nie kliknięto.",
                "",
                json!({}),
            ));
        }
        let rola_celu = cel
            .as_ref()
            .and_then(|c| c.get("rola"))
            .and_then(Value::as_str);
        let autocomplete = cel
            .as_ref()
            .and_then(|c| c.get("atrybuty"))
            .and_then(Value::as_object)
            .and_then(|m| m.get("autocomplete"))
            .and_then(Value::as_str);
        let ma_role_dzialania = cel
            .as_ref()
            .and_then(|c| c.get("przodkowie"))
            .and_then(Value::as_array)
            .map(|lista| {
                lista.iter().any(|p| {
                    p.get("rola")
                        .and_then(Value::as_str)
                        .is_some_and(|r| jarvo_rdzen::infra_zasady::ROLE_DZIALANIA.contains(&r))
                })
            })
            .unwrap_or(false);
        if matches!(rola_celu, Some("entry") | Some("password text"))
            && autocomplete == Some("one-time-code")
            && !ma_role_dzialania
        {
            return None;
        }
        if nazwa == "double_click" {
            return Some(Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "platnosc_podwojna",
                "Płatność wymaga pojedynczego kliknięcia.",
                "",
                json!({}),
            ));
        }
        let etykieta_cf = jarvo_rdzen::zmiany_hosta::casefold(&etykieta_przycisku);
        if WYBOR.is_match(&etykieta_przycisku)
            || (polecenie.is_some()
                && matches!(
                    etykieta_cf.as_str(),
                    "kup" | "kup teraz" | "buy now" | "checkout" | "blik" | "przelew"
                ))
        {
            return None;
        }
        let swieza = self.ctx.zgoda_kliku();
        if let Some(swieza) = &swieza {
            let kwota = swieza.get("kwota").and_then(Value::as_str).unwrap_or("");
            if zgoda::niezgodna_platnosc(kwota, &etykieta_przycisku) {
                return Some(Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "platnosc_kwota",
                    "Nie potwierdzono kwoty, waluty lub okresu płatności na przycisku. Nie kliknięto.",
                    "",
                    json!({}),
                ));
            }
        }
        let strona = crate::zasady::strona(&url);
        let tytul = s.bez_hasla(&tytul_okna);
        let mut byla = match self.wejscie.poprzednia_platnosc(&strona, &tytul) {
            Ok(b) => b,
            Err(_) => {
                return Some(Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "platnosc_odczyt",
                    "Nie można odczytać historii prób płatności.",
                    "",
                    json!({}),
                ));
            }
        };
        let wyczysc_polecenie = match (&byla, &polecenie) {
            (Some(b), Some(p)) => {
                b.get("polecenie").and_then(Value::as_str) != Some(p.as_str())
            }
            _ => false,
        };
        if wyczysc_polecenie {
            byla = None;
        }
        let wyczysc_swieza = match (&byla, &swieza) {
            (Some(b), Some(sw)) => {
                let utworzona = sw.get("utworzona").and_then(Value::as_f64);
                let t_b = b.get("t").and_then(Value::as_f64);
                let uzyta_none = matches!(sw.get("uzyta_at"), Some(Value::Null));
                matches!((utworzona, t_b), (Some(u), Some(t)) if u > t && uzyta_none)
            }
            _ => false,
        };
        if wyczysc_swieza {
            byla = None;
        }
        if let Some(b) = &byla {
            if let Some(p) = &polecenie {
                if b.get("polecenie").and_then(Value::as_str) == Some(p.as_str())
                    && POTWIERDZENIE.is_match(etykieta_przycisku.trim())
                {
                    return None;
                }
            }
        }
        if let Some(b) = &byla {
            let Some(t) = b.get("t").and_then(Value::as_f64) else {
                return Some(Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "platnosc_odczyt",
                    "Nieprawidłowa data poprzedniej próby płatności.",
                    "",
                    json!({}),
                ));
            };
            let sek = t.trunc() as i64;
            let nanos = ((t - t.floor()) * 1_000_000_000.0) as u32;
            let Some(utc) = chrono::DateTime::from_timestamp(sek, nanos.min(999_999_999)) else {
                return Some(Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "platnosc_odczyt",
                    "Nieprawidłowa data poprzedniej próby płatności.",
                    "",
                    json!({}),
                ));
            };
            let lokalny = utc.with_timezone(&chrono::Local);
            if {
                use chrono::Datelike;
                lokalny.year() > 9999
            } {
                return Some(Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "platnosc_odczyt",
                    "Nieprawidłowa data poprzedniej próby płatności.",
                    "",
                    json!({}),
                ));
            }
            let kiedy = lokalny.format("%d.%m.%Y %H:%M").to_string();
            let etykieta = s.bez_hasla(&etykieta_przycisku);
            let etykieta_krotka = przyciety(&etykieta, 60);
            return Some(Werdykt::nowy(
                jarvo_rdzen::infra_zasady::CZLOWIEK,
                "platnosc_byla",
                format!(
                    "Zapisano próbę płatności w {strona} ({kiedy}). Wynik nieznany. Sprawdź historię karty płatniczej i zamówienie w serwisie. Nie ponawiaj przy braku potwierdzenia lub oczekiwaniu na bank. Dopiero po potwierdzonej odmowie poproś właściciela o nową zgodę `[[zgoda-platnosc: <kwota> | <domena>]]`."
                ),
                format!("„{etykieta_krotka}”"),
                json!({"kategoria": "platnosc"}),
            ));
        }
        *zamek(&self.platnosc) = Some((strona, tytul));
        None
    }

    fn _zapisz(&self, nazwa: &str, args: &Value, w: &mut Werdykt) {
        let adres = self.ctx.proba_weryfikacji_take();
        if let Some(adres) = &adres {
            if w.wolno() {
                let klucz = self.ctx.klucz_weryfikacji();
                self.wejscie.zapisz_weryfikacje(&klucz, adres);
            }
        }
        let platnosc = zamek(&self.platnosc).take();
        if w.wolno() {
            if let Some((strona, tytul)) = &platnosc {
                match self._zarezerwuj_platnosc(strona, tytul) {
                    Ok(()) => {}
                    Err(e) => {
                        log(&format!(
                            "Nie zapisano próby płatności: {}",
                            e.nazwa_typu()
                        ));
                        if self.ctx.polecenie_aktywne().is_none() || e.jest_koniec_tury() {
                            w.decyzja = jarvo_rdzen::infra_zasady::ODMOWA.to_owned();
                            w.kod = "platnosc_zapis".to_owned();
                            w.powod = "Nie można zarezerwować tej płatności. Nie kliknięto. Sprawdź zgodę i historię prób.".to_owned();
                        }
                    }
                }
            }
        }
        let s_opt = self.wejscie.sterownik();
        let w_log = if let Some(s) = &s_opt {
            Werdykt::nowy(
                w.decyzja.clone(),
                w.kod.clone(),
                s.bez_hasla(&w.powod),
                s.bez_hasla(&w.cel),
                s.bez_hasla_w_strukturze(w.dane.clone()),
            )
        } else {
            w.clone()
        };
        self._zapisz_bazowy(nazwa, args, &w_log);
        let jest_dzialaniem =
            jarvo_rdzen::infra_zasady::DZIALANIA.contains(&nazwa) || WLASNE.contains(&nazwa);
        if !w_log.wolno() || !jest_dzialaniem || !args.is_object() {
            return;
        }
        let klucz = self.klucz_ekranu();
        let n = self
            .wejscie
            .powtorki
            .dodaj(&klucz, (nazwa.to_owned(), w_log.cel.clone()));
        if n >= PETLA_OSTRZEZENIE {
            zamek(&self.uwagi).push(format!(
                "To już było: ten sam ciąg działań z przejściem pod adres powtarzasz pod rząd {n}. raz, a strona prowadzi w to samo miejsce. Zatrzymaj się i sprawdź stan sprawy inną drogą (np. czy usługa nie jest już opłacona: konto w serwisie, historia karty), zmień sposób albo zakończ z opisem tego, co widzisz; {PETLA_ODMOWA}. powtórzenie Komputer odrzuci."
            ));
        }
        if nazwa == WYPELNIJ_KARTE {
            let nr = self._okno_dzialania(args);
            let s = self.wejscie.sterownik();
            let okno = match (&s, nr) {
                (Some(s), Some(n)) => s.okno(n),
                _ => None,
            };
            let karta_ok = args
                .get("card")
                .and_then(Value::as_str)
                .map(|k| {
                    s.as_ref()
                        .map(|s| s.karta_floty(k))
                        .unwrap_or(false)
                })
                .unwrap_or(false);
            *zamek(&self.wpis_sejfu) = match (okno, nr) {
                (Some(okno), Some(nr)) if karta_ok => {
                    let url = {
                        let d = okno.stan();
                        d.url.clone()
                    };
                    Some((nr, url))
                }
                _ => None,
            };
            self.wejscie
                .oznacz_bez_klikania(Some(&self.klucz_ekranu()), None, "");
        } else if matches!(nazwa, "type_text" | "set_value" | "press_key") {
            let pole = if jarvo_rdzen::infra_zasady::celowane(args) {
                self.ctx.cel_opis(args)
            } else {
                self.ctx.fokus_opis(args)
            };
            let pole_platnosci = match pole.as_ref() {
                Some(p) => {
                    let mut maska = |t: &str| Ok::<String, Blad>(t.to_owned());
                    jarvo_rdzen::infra_zasady::pole_platnosci_z_maska(Some(p), &mut maska)
                        .ok()
                        .flatten()
                        .is_some()
                }
                None => false,
            };
            let nieznany = pole
                .as_ref()
                .and_then(|p| p.get("nieznany"))
                .map(prawda)
                .unwrap_or(false);
            if pole_platnosci && !nieznany {
                self.wejscie
                    .oznacz_platnosc(self._okno_dzialania(args));
            }
        }
        if platnosc.is_some() {
            let s = self.wejscie.sterownik();
            let okno = match (&s, self.ctx.okno_dzialania()) {
                (Some(s), Some(nr)) => s.okno(nr),
                _ => None,
            };
            if let Some(okno) = okno {
                let gmail = {
                    let d = okno.stan();
                    d.gmail_3ds
                };
                if gmail.is_some_and(|x| x != 0) {
                    *zamek(&self.bank_po_kliku) = Some(okno.nr);
                }
            }
            zamek(&self.uwagi).push(
                "Zapisano próbę płatności. Wynik nieznany. Sprawdź historię płatności i konto w serwisie."
                    .to_owned(),
            );
        }
    }

    fn _zapisz_bazowy(&self, nazwa: &str, _args: &Value, w: &Werdykt) {
        if jarvo_rdzen::infra_zasady::ODCZYT.contains(&nazwa) && w.wolno() {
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
            wpis.insert(
                "cel".to_owned(),
                Value::String(przyciety(&w.cel, 100)),
            );
        }
        if let Value::Object(dane) = &w.dane {
            for (k, v) in dane {
                wpis.insert(k.clone(), v.clone());
            }
        }
        if w.decyzja != jarvo_rdzen::infra_zasady::TAK
            && w.decyzja != jarvo_rdzen::infra_zasady::WSTRZYMANE
        {
            wpis.insert(
                "powod".to_owned(),
                Value::String(przyciety(&w.powod, 200)),
            );
        }
        self.wejscie.dziennik.zapisz(Value::Object(wpis));
    }

    fn _zarezerwuj_platnosc(&self, strona: &str, tytul: &str) -> Result<(), BladRezerwacji> {
        let zgoda_kliku = self.ctx.zgoda_kliku();
        let karta = self.ctx.karta_pierwsza().unwrap_or_default();
        let adres = self.ctx.adres_dzialania();
        let z_sejfu = self.wejscie.karta_bez_klikania(
            Some(&self.klucz_ekranu()),
            self.ctx.okno_dzialania(),
            &adres,
        );
        let polecenie = self.ctx.polecenie_aktywne();
        if polecenie.is_some()
            && !self
                .ctx
                .tura_wlasciciela()
                .is_some_and(|p| !p.is_empty())
        {
            return Err(BladRezerwacji::KoniecTury);
        }
        let kto = if karta.is_empty() {
            format!("sesja {}", self.nr)
        } else {
            karta.clone()
        };
        if let Some(p) = &polecenie {
            if p.starts_with("zp_") {
                let Some(dane) = self.wejscie.kanban.as_deref() else {
                    return Err(BladRezerwacji::Zgoda(zgoda::BladZgody::Wartosc(
                        "Zgoda użyta lub wygasła".to_owned(),
                    )));
                };
                let ok = zgoda::zuzyj_zgode_platnosci(dane, p, None, &kto, None)
                    .map_err(BladRezerwacji::Zgoda)?;
                if !ok {
                    return Err(BladRezerwacji::Zgoda(zgoda::BladZgody::Wartosc(
                        "Zgoda użyta lub wygasła".to_owned(),
                    )));
                }
            }
        }
        if zgoda_kliku.is_none() && !z_sejfu && polecenie.is_none() {
            return Err(BladRezerwacji::Zgoda(zgoda::BladZgody::Wartosc(
                "Brak uprawnienia do płatności".to_owned(),
            )));
        }
        if let Some(z) = &zgoda_kliku {
            let id = z.get("id").and_then(Value::as_str).unwrap_or("");
            let Some(dane) = self.wejscie.kanban.as_deref() else {
                return Err(BladRezerwacji::Zgoda(zgoda::BladZgody::Wartosc(
                    "Zgoda użyta lub wygasła".to_owned(),
                )));
            };
            let ok = zgoda::zuzyj_zgode_platnosci(dane, id, Some(adres.as_str()), &kto, None)
                .map_err(BladRezerwacji::Zgoda)?;
            if !ok {
                return Err(BladRezerwacji::Zgoda(zgoda::BladZgody::Wartosc(
                    "Zgoda użyta lub wygasła".to_owned(),
                )));
            }
        }
        let zadanie = self.klucz_ekranu().to_python_string();
        self.wejscie
            .zapisz_platnosc(
                strona,
                tytul,
                &karta,
                z_sejfu,
                &zadanie,
                zgoda_kliku.as_ref(),
                polecenie.as_deref(),
            )
            .map_err(BladRezerwacji::Zgoda)
    }

    pub(crate) fn do_agenta(&self, wiadomosc: Value) {
        let mut wiadomosc = wiadomosc;
        if let Some(s) = self.wejscie.sterownik() {
            if let Some(obj) = wiadomosc.as_object_mut() {
                if matches!(obj.get("result"), Some(Value::Object(_))) {
                    let stare = obj.get("result").cloned().unwrap_or(Value::Null);
                    obj.insert("result".to_owned(), s.bez_hasla_w_odpowiedzi(stare));
                }
                if let Some(Value::Object(blad)) = obj.get_mut("error") {
                    let tekst = match blad.get("message") {
                        Some(Value::String(t)) => Some(t.clone()),
                        _ => None,
                    };
                    if let Some(tekst) = tekst {
                        let nowy = s.bez_hasla(&tekst);
                        blad.insert("message".to_owned(), Value::String(nowy));
                    }
                }
            }
        }
        let dane = format!(
            "{}\n",
            jarvo_rdzen::fundament::json::dumps(&wiadomosc, false, false, None)
        );
        let _guard = zamek(&self.pisz);
        if self
            .strumien
            .sendall(dane.as_bytes(), &mut || Ok::<(), std::io::Error>(()))
            .is_err()
        {
            self.koniec.store(true, Ordering::SeqCst);
        }
    }

    fn _po_wyniku(&self, nazwa: Option<&str>, args: &Value, wynik: Value) -> Value {
        let mut wynik = wynik;
        if nazwa == Some(WYPELNIJ_KARTE) {
            let wpis = zamek(&self.wpis_sejfu).take();
            let ok = !wynik
                .get("isError")
                .map(prawda)
                .unwrap_or(false)
                && wynik
                    .get("structuredContent")
                    .and_then(|sc| sc.get("ok"))
                    .map(prawda)
                    .unwrap_or(false);
            if ok {
                let nr = self._okno_dzialania(args);
                self.wejscie.oznacz_platnosc(nr);
                if let Some(w) = wpis {
                    if Some(w.0) == nr {
                        self.wejscie.oznacz_bez_klikania(
                            Some(&self.klucz_ekranu()),
                            nr,
                            &w.1,
                        );
                    }
                }
            }
        }
        wynik = self._po_wyniku_bazowy(nazwa, args, wynik);
        if nazwa == Some("click") {
            let bank = zamek(&self.bank_po_kliku).take();
            if let Some(bank) = bank {
                if !wynik
                    .get("isError")
                    .map(prawda)
                    .unwrap_or(false)
                {
                    if let Some(obj) = wynik.as_object_mut() {
                        if let Some(Value::Object(sc)) = obj.get_mut("structuredContent") {
                            sc.insert("bank_po_kliku".to_owned(), json!(bank));
                        }
                    }
                }
            }
        }
        let uwagi: Vec<String> = {
            let mut guard = zamek(&self.uwagi);
            std::mem::take(&mut *guard)
        };
        if !uwagi.is_empty() {
            if let Some(obj) = wynik.as_object_mut() {
                let tekst = uwagi.join(" ");
                match obj.get_mut("content") {
                    Some(Value::Array(lista)) => {
                        lista.push(json!({"type": "text", "text": tekst.clone()}));
                    }
                    None => {
                        obj.insert(
                            "content".to_owned(),
                            json!([{"type": "text", "text": tekst.clone()}]),
                        );
                    }
                    Some(_) => {}
                }
                if let Some(Value::Object(sc)) = obj.get_mut("structuredContent") {
                    sc.insert("warning".to_owned(), Value::String(tekst.clone()));
                    let ma_wiadomosc = matches!(sc.get("message"), Some(Value::String(_)));
                    if ma_wiadomosc {
                        if let Some(Value::String(wiadomosc)) = sc.get_mut("message") {
                            wiadomosc.push(' ');
                            wiadomosc.push_str(&tekst);
                        }
                    }
                }
            }
        }
        match self.wejscie.sterownik() {
            Some(s) => s.bez_hasla_w_odpowiedzi(wynik),
            None => wynik,
        }
    }

    fn _po_wyniku_bazowy(
        &self,
        nazwa: Option<&str>,
        args: &Value,
        mut wynik: Value,
    ) -> Value {
        let sc = wynik.get("structuredContent").cloned();
        let dost = nazwa.is_some_and(|n| dostepne().iter().any(|d| *d == n));
        if dost && !wynik.get("isError").map(prawda).unwrap_or(false) {
            if let Some(n) = nazwa {
                let sc_val = match &sc {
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
                        let tekst = match obj.get("text") {
                            Some(Value::String(s)) => Some(s.clone()),
                            _ => None,
                        };
                        if let Some(tekst) = tekst {
                            let (nowy, n) =
                                jarvo_rdzen::infra_zasady::ukryj_sekrety(&tekst);
                            obj.insert("text".to_owned(), Value::String(nowy));
                            ukryte += n;
                        }
                    }
                }
            }
        }
        if let Some(sc_val) = sc {
            if !sc_val.is_null() {
                let (nowy, n) = jarvo_rdzen::infra_zasady::ukryj_w_strukturze(&sc_val);
                ukryte += n;
                if let Some(obj) = wynik.as_object_mut() {
                    obj.insert("structuredContent".to_owned(), nowy);
                }
            }
        }
        if ukryte > 0 {
            self.wejscie.dziennik.zapisz(json!({
                "sesja": self.nr,
                "narzedzie": nazwa,
                "decyzja": "ukryte",
                "sekrety": ukryte
            }));
        }
        wynik
    }

    fn _ekran_sesji(&self, _nazwa: &str) -> Option<Werdykt> {
        None
    }

    fn _cudze_okno(&self, nazwa: &str, args: &Value) -> Option<Werdykt> {
        let s = self.wejscie.sterownik()?;
        let nr_val = if args.is_object() {
            args.get("window_id").filter(|v| !v.is_null())
        } else {
            None
        }?;
        if !OKNOWE.contains(&nazwa) {
            return None;
        }
        let nr = jako_nr(nr_val)?;
        if s.okno(nr).is_none() {
            return None;
        }
        let klucz = self.klucz_ekranu();
        if s.nalezy(nr, &klucz.to_wl()) {
            return None;
        }
        Some(Werdykt::nowy(
            jarvo_rdzen::infra_zasady::ODMOWA,
            "cudze_okno",
            CUDZE_OKNO,
            format!("okno {}", tekst_py(Some(nr_val))),
            json!({}),
        ))
    }

    fn _ocen_paczke(&self, args: &Value) -> Werdykt {
        if self.ctx.wstrzymane() {
            let powod = self.ctx.powod_pauzy_str();
            let powod = if powod.is_empty() {
                "właściciel zatrzymał Komputer".to_owned()
            } else {
                powod
            };
            return Werdykt::nowy(
                jarvo_rdzen::infra_zasady::WSTRZYMANE,
                "wstrzymane",
                format!("{powod}; patrzeć wolno, działać nie"),
                "",
                json!({}),
            );
        }
        let kroki = args
            .get("steps")
            .and_then(Value::as_array)
            .map(|a| a.len())
            .unwrap_or(0);
        Werdykt::nowy(
            jarvo_rdzen::infra_zasady::TAK,
            "",
            "",
            format!("{kroki} kroków"),
            json!({}),
        )
    }

    fn _krok(&self, nazwa: &str, args: Value) -> Value {
        let mut args = args;
        let mut w;
        if !dostepne().iter().any(|d| *d == nazwa) || nazwa == "run_steps" {
            w = Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "narzedzie",
                format!("{nazwa} nie może być krokiem paczki"),
                "",
                json!({}),
            );
        } else {
            w = self._ocen(nazwa, &args);
            if w.wolno() && jarvo_rdzen::infra_zasady::DZIALANIA.contains(&nazwa) {
                let (w2, swieze) = self._swiezy_element(nazwa, &args, w);
                w = w2;
                args = swieze;
            }
        }
        self._zapisz(nazwa, &args, &mut w);
        if !w.wolno() {
            return jarvo_rdzen::infra_zasady::wynik_odmowy(&w);
        }
        let Some(sterownik) = self.wejscie.sterownik() else {
            return jarvo_rdzen::infra_zasady::wynik_odmowy(&Werdykt::nowy(
                jarvo_rdzen::infra_zasady::ODMOWA,
                "przegladarka",
                "przeglądarka Jarva właśnie startuje",
                "",
                json!({}),
            ));
        };
        let wl = self.klucz_ekranu().to_wl();
        let wynik = {
            let mut konfig = zamek(&self.konfig);
            sterownik.wywolaj(nazwa, &args, &mut *konfig, None, Some(wl.as_str()))
        };
        self._po_wyniku(Some(nazwa), &args, wynik)
    }

    fn _zapytaj_sterownik(&self, nazwa: &str, args: &Value) -> Option<Value> {
        if self._w_pracowniku() {
            let sterownik = self.wejscie.sterownik()?;
            let wl = self.klucz_ekranu().to_wl();
            let mut konfig = zamek(&self.konfig);
            let wynik = sterownik.wywolaj(nazwa, args, &mut *konfig, None, Some(wl.as_str()));
            return Some(json!({"result": wynik}));
        }
        let ident = format!(
            "{}{}",
            WEWNETRZNE,
            self.wewn_n.fetch_add(1, Ordering::SeqCst) + 1
        );
        let czeka = Arc::new(Wewn {
            odpowiedz: Mutex::new(None),
            gotowe: Condvar::new(),
        });
        zamek(&self.wewn).insert(ident.clone(), Arc::clone(&czeka));
        self.do_sterownika(json!({
            "jsonrpc": "2.0",
            "id": ident.clone(),
            "method": "tools/call",
            "params": {"name": nazwa, "arguments": args}
        }));
        let deadline = Instant::now() + Duration::from_secs_f64(CZAS_MIGAWKI);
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
            let (ng, _) = czeka
                .gotowe
                .wait_timeout(g, czekaj)
                .unwrap_or_else(|e| e.into_inner());
            g = ng;
        }
        drop(g);
        let _ = zamek(&self.wewn).remove(&ident);
        zamek(&czeka.odpowiedz).clone()
    }

    fn _blad_rpc(&self, ident: Option<&Value>, kod: i32, tekst: &str) {
        let Some(idv) = ident else {
            return;
        };
        self.do_agenta(json!({
            "jsonrpc": "2.0",
            "id": idv.clone(),
            "error": {"code": kod, "message": tekst}
        }));
    }

    fn _po_odpowiedzi(&self, mut msg: Value) -> Value {
        let (nazwa, args): (Option<String>, Value) = if let Some(idv) = msg.get("id") {
            let klucz = IdKlucz::z_value(idv);
            match zamek(&self.wywolania).remove(&klucz) {
                Some((n, a)) => (Some(n), a),
                None => (None, json!({})),
            }
        } else {
            (None, json!({}))
        };
        if let Some(Value::Object(obj)) = msg.as_object_mut() {
            if let Some(Value::Object(blad)) = obj.get_mut("error") {
                let tekst = match blad.get("message") {
                    Some(Value::String(s)) => Some(s.clone()),
                    _ => None,
                };
                if let Some(tekst) = tekst {
                    let (nowy, _) = jarvo_rdzen::infra_zasady::ukryj_sekrety(&tekst);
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
                    Value::String(format!(
                        "{stare}{}",
                        jarvo_rdzen::infra_zasady::INSTRUKCJE
                    )),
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
                            .is_some_and(|n| dostepne().iter().any(|d| *d == n))
                    })
                    .collect();
                wynik.insert("tools".to_owned(), Value::Array(przefiltrowane));
            }
        } else {
            let wynik = msg.get("result").cloned().unwrap_or(Value::Null);
            let nowy = self._po_wyniku(nazwa.as_deref(), &args, wynik);
            if let Some(obj) = msg.as_object_mut() {
                obj.insert("result".to_owned(), nowy);
            }
        }
        msg
    }

    fn _swiezy_element(&self, nazwa: &str, args: &Value, w: Werdykt) -> (Werdykt, Value) {
        let cel = self.ctx.element_celu(args);
        let Some((m, mut indeks)) = cel else {
            let ma_cel = |d: Option<&Value>| -> bool {
                d.and_then(|v| v.as_object())
                    .map(|m| {
                        m.get("element_token").map(prawda).unwrap_or(false)
                            || m.get("element_index")
                                .map(|v| !v.is_null())
                                .unwrap_or(false)
                    })
                    .unwrap_or(false)
            };
            if !ma_cel(Some(args)) && !ma_cel(args.get("target")) {
                return (w, args.clone());
            }
            return (
                Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
                    "nieznany_cel",
                    "elementu nie ma w migawkach tej sesji; zrób get_window_state i wybierz element z niej",
                    w.cel.clone(),
                    json!({}),
                ),
                args.clone(),
            );
        };
        let mut zapytanie = Map::new();
        zapytanie.insert("pid".to_owned(), m.pid.clone().unwrap_or(Value::Null));
        zapytanie.insert(
            "window_id".to_owned(),
            m.wid.clone().unwrap_or(Value::Null),
        );
        zapytanie.insert("include_screenshot".to_owned(), Value::Bool(false));
        if let Some(Value::String(sesja)) = args.get("session") {
            zapytanie.insert("session".to_owned(), Value::String(sesja.clone()));
        }
        let zapytanie = Value::Object(zapytanie);
        let odpowiedz = self._zapytaj_sterownik("get_window_state", &zapytanie);
        let wynik = odpowiedz.as_ref().and_then(|r| r.get("result"));
        let sc = match wynik {
            Some(w_val)
                if w_val.is_object()
                    && !w_val.get("isError").map(prawda).unwrap_or(false) =>
            {
                w_val.get("structuredContent")
            }
            _ => None,
        };
        let sid_val = sc.and_then(|s| {
            if s.is_object() {
                s.get("snapshot_id")
            } else {
                None
            }
        });
        let elementy_val = sc.and_then(|s| {
            if s.is_object() {
                s.get("elements")
            } else {
                None
            }
        });
        let (Some(Value::String(sid)), Some(Value::Array(elementy_lista))) =
            (sid_val, elementy_val)
        else {
            return (
                Werdykt::nowy(
                    jarvo_rdzen::infra_zasady::ODMOWA,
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
                        Werdykt::nowy(
                            jarvo_rdzen::infra_zasady::ODMOWA,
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
            if let Some(m) = d.as_object_mut() {
                if m.get("element_token").map(prawda).unwrap_or(false) {
                    m.insert("element_token".to_owned(), Value::String(token.to_owned()));
                }
                if m.get("snapshot_id").map(prawda).unwrap_or(false) {
                    m.insert("snapshot_id".to_owned(), Value::String(sid.to_owned()));
                    if przeniesiony.is_some()
                        && m.get("element_index")
                            .map(|v| !v.is_null())
                            .unwrap_or(false)
                    {
                        if let Some(pi) = przeniesiony {
                            m.insert("element_index".to_owned(), json!(pi));
                        }
                    }
                }
            }
        }
        podmien(&mut swieze, &token, sid, przeniesiony);
        if let Some(Value::Object(obj)) = swieze.as_object_mut() {
            if let Some(target) = obj.get_mut("target") {
                podmien(target, &token, sid, przeniesiony);
            }
        }
        let mut w = w;
        if przeniesiony.is_some() {
            let sc_val = sc.cloned().unwrap_or_else(|| json!({}));
            self.ctx.zapamietaj("get_window_state", &zapytanie, &sc_val);
            w = self._ocen_zasad(nazwa, &swieze);
        }
        (w, swieze)
    }

    pub(crate) fn zamknij(&self) {
        {
            let mut k = zamek(&self.kolejka);
            k.push_back(None);
        }
        self.kolejka_cv.notify_all();
        let current = std::thread::current().id();
        let pracownik_id = *zamek(&self.pracownik_id);
        if pracownik_id != Some(current) {
            let handle = zamek(&self.pracownik).take();
            if let Some(handle) = handle {
                let deadline = Instant::now() + Duration::from_secs(30);
                while !handle.is_finished() && Instant::now() < deadline {
                    std::thread::sleep(Duration::from_millis(20));
                }
                if handle.is_finished() {
                    let _ = handle.join();
                }
            }
        }
        self.koniec.store(true, Ordering::SeqCst);
        self.strumien.zamknij();
        self.wejscie.koniec_sesji(self);
    }
}
