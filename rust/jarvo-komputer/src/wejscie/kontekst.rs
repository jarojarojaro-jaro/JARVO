use super::*;
use std::cmp::Ordering;

pub(crate) struct MigawkaSesji {
    pub(crate) pid: Option<Value>,
    pub(crate) wid: Option<Value>,
    pub(crate) elementy: HashMap<i64, Value>,
    pub(crate) czas: f64,
}

/// `zasady.Kontekst` jednej sesji MCP: migawki tej sesji (rdzeń) + opis celu, punktu i fokusu na żywo z CDP.
pub(crate) struct KontekstCDP {
    wejscie: Arc<Wejscie>,
    karta: Mutex<Option<(String, String)>>,
    sesja: u64,
    proba_weryfikacji: Mutex<Option<String>>,
    zadanie: OnceLock<Weak<SesjaNatywna>>,
    adres_dzialania: Mutex<String>,
    zgoda_kliku: Mutex<Option<Map<String, Value>>>,
    polecenie: Mutex<Option<String>>,
    okno_dzialania: Mutex<Option<u64>>,
    migawki: Mutex<IndexMap<String, Arc<MigawkaSesji>>>,
    zakres: Mutex<String>,
}

fn znak_elementu(e: Option<&Value>) -> (Value, Value) {
    let mapa = e.and_then(|v| if prawda(v) { v.as_object() } else { None });
    let rola = mapa
        .and_then(|m| m.get("role"))
        .cloned()
        .unwrap_or(Value::Null);
    let etykieta = match mapa.and_then(|m| m.get("label")) {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::String(String::new()),
    };
    (rola, etykieta)
}

/// Klucz migawki jak w Pythonie: `dict.get(parent_index)` trafia w numer (także `2.0` i `True`),
/// ale nie w napis `"2"`.
fn indeks_klucza(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite()
                    && f.fract() == 0.0
                    && f >= i64::MIN as f64
                    && f <= i64::MAX as f64
                {
                    Some(f as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        _ => None,
    }
}

fn znak_ten_sam(e: Option<&Value>) -> (Value, Value, Value, Value) {
    let mapa = e.and_then(Value::as_object);
    let pole = |k: &str| mapa.and_then(|m| m.get(k)).cloned().unwrap_or(Value::Null);
    let rola = pole("role");
    let etykieta = match mapa.and_then(|m| m.get("label")) {
        Some(v) if prawda(v) => v.clone(),
        _ => Value::String(String::new()),
    };
    (rola, etykieta, pole("depth"), pole("parent_index"))
}

fn nazwa_elementu(e: Option<&Value>) -> String {
    let Some(ev) = e else {
        return "nic".to_owned();
    };
    if !prawda(ev) {
        return "nic".to_owned();
    }
    let mapa = ev.as_object();
    let rola = match mapa.and_then(|m| m.get("role")) {
        Some(v) if prawda(v) => tekst_py(Some(v)),
        _ => "?".to_owned(),
    };
    let etykieta = match mapa.and_then(|m| m.get("label")) {
        Some(v) if prawda(v) => tekst_py(Some(v)),
        _ => String::new(),
    };
    let etykieta = przyciety(&etykieta, 60);
    let tekst = format!("{rola} „{etykieta}”");
    jarvo_rdzen::infra_zasady::ukryj_sekrety(&tekst).0
}

fn lancuch(m: &HashMap<i64, Value>, indeks: i64) -> Vec<(Value, Value)> {
    let mut wynik = Vec::new();
    let mut e = m.get(&indeks);
    while let Some(ev) = e {
        if wynik.len() >= MAKS_PRZODKOWIE {
            break;
        }
        wynik.push(znak_elementu(Some(ev)));
        let p = ev.as_object().and_then(|mapa| mapa.get("parent_index"));
        match p {
            Some(v) if !v.is_null() => {
                let Some(pi) = indeks_klucza(v) else {
                    break;
                };
                e = m.get(&pi);
            }
            _ => break,
        }
    }
    wynik
}

fn pole_sc_lub_args(sc: &Value, args: &Value, klucz: &str) -> Option<Value> {
    if let Some(mapa) = sc.as_object() {
        if let Some(v) = mapa.get(klucz) {
            return Some(v.clone());
        }
    }
    args.get(klucz).cloned()
}

impl KontekstCDP {
    pub(crate) fn nowy(sesja: u64, wejscie: Arc<Wejscie>) -> Self {
        Self {
            wejscie,
            karta: Mutex::new(None),
            sesja,
            proba_weryfikacji: Mutex::new(None),
            zadanie: OnceLock::new(),
            adres_dzialania: Mutex::new(String::new()),
            zgoda_kliku: Mutex::new(None),
            polecenie: Mutex::new(None),
            okno_dzialania: Mutex::new(None),
            migawki: Mutex::new(IndexMap::new()),
            zakres: Mutex::new("window".to_owned()),
        }
    }

    pub(crate) fn ustaw_zadanie(&self, zadanie: Weak<SesjaNatywna>) {
        let _ = self.zadanie.set(zadanie);
    }

    pub(crate) fn zadanie(&self) -> Option<KluczEkranu> {
        self.zadanie
            .get()
            .and_then(Weak::upgrade)
            .map(|s| s.klucz_ekranu())
    }

    pub(crate) fn karta_wartosc(&self) -> Option<(String, String)> {
        zamek(&self.karta).clone()
    }

    pub(crate) fn ustaw_karte(&self, karta: Option<(String, String)>) {
        *zamek(&self.karta) = karta;
    }

    pub(crate) fn karta_pierwsza(&self) -> Option<String> {
        zamek(&self.karta).as_ref().map(|(k, _)| k.clone())
    }

    pub(crate) fn klucz_weryfikacji(&self) -> KluczWeryfikacji {
        match self.karta_wartosc() {
            Some((karta, tablica)) => KluczWeryfikacji::Karta(karta, tablica),
            None => KluczWeryfikacji::Sesja(self.sesja),
        }
    }

    pub(crate) fn proba_weryfikacji_take(&self) -> Option<String> {
        zamek(&self.proba_weryfikacji).take()
    }

    pub(crate) fn adres_dzialania(&self) -> String {
        zamek(&self.adres_dzialania).clone()
    }

    pub(crate) fn ustaw_adres_dzialania(&self, adres: &str) {
        *zamek(&self.adres_dzialania) = adres.to_owned();
    }

    pub(crate) fn zgoda_kliku(&self) -> Option<Map<String, Value>> {
        zamek(&self.zgoda_kliku).clone()
    }

    pub(crate) fn ustaw_zgoda_kliku(&self, zgoda: Option<Map<String, Value>>) {
        *zamek(&self.zgoda_kliku) = zgoda;
    }

    pub(crate) fn polecenie_wartosc(&self) -> Option<String> {
        zamek(&self.polecenie).clone()
    }

    pub(crate) fn polecenie_aktywne(&self) -> Option<String> {
        self.polecenie_wartosc().filter(|s| !s.is_empty())
    }

    pub(crate) fn ustaw_polecenie(&self, polecenie: Option<String>) {
        *zamek(&self.polecenie) = polecenie;
    }

    pub(crate) fn okno_dzialania(&self) -> Option<u64> {
        *zamek(&self.okno_dzialania)
    }

    pub(crate) fn ustaw_okno_dzialania(&self, nr: Option<u64>) {
        *zamek(&self.okno_dzialania) = nr;
    }

    pub(crate) fn ustaw_probe(&self, strona: Option<&str>) {
        *zamek(&self.proba_weryfikacji) = strona.map(str::to_owned);
    }

    /// Migawka tej sesji: okno, elementy i czas; najwyżej 8 ostatnich.
    pub(crate) fn zapamietaj(&self, nazwa: &str, args: &Value, sc: &Value) {
        if nazwa == "set_config" {
            let zakres_val = if args.get("key").and_then(Value::as_str) == Some("capture_scope") {
                args.get("value")
            } else {
                args.get("capture_scope")
            };
            if let Some(Value::String(z)) = zakres_val {
                if z == "window" || z == "desktop" {
                    *zamek(&self.zakres) = z.clone();
                }
            }
        }
        let sid = sc.get("snapshot_id");
        let elementy = sc.get("elements");
        let (Some(Value::String(sid)), Some(Value::Array(elementy))) = (sid, elementy) else {
            return;
        };
        let mut po_indeksie: HashMap<i64, Value> = HashMap::new();
        for e in elementy {
            if let Some(obj) = e.as_object() {
                if let Some(idx) = obj.get("element_index").and_then(jako_i64_val) {
                    po_indeksie.insert(idx, e.clone());
                }
            }
        }
        let pid = pole_sc_lub_args(sc, args, "pid");
        let wid = pole_sc_lub_args(sc, args, "window_id");
        let m = Arc::new(MigawkaSesji {
            pid,
            wid,
            elementy: po_indeksie,
            czas: czas(),
        });
        let mut mapa = zamek(&self.migawki);
        mapa.insert(sid.clone(), m);
        if mapa.len() > 8 {
            let mut wpisy: Vec<(String, f64)> =
                mapa.iter().map(|(k, v)| (k.clone(), v.czas)).collect();
            wpisy.sort_by(|a, b| a.1.partial_cmp(&b.1).unwrap_or(Ordering::Equal));
            let do_usuniecia = wpisy.len() - 8;
            for (k, _) in wpisy.into_iter().take(do_usuniecia) {
                mapa.shift_remove(&k);
            }
        }
    }

    /// Migawka tej sesji i numer elementu, w który celuje działanie.
    pub(crate) fn element_celu(&self, args: &Value) -> Option<(Arc<MigawkaSesji>, i64)> {
        let puste = json!({});
        let target = match args.get("target") {
            Some(v) if v.is_object() => v,
            _ => &puste,
        };
        let token = match args.get("element_token") {
            Some(v) if prawda(v) => Some(v),
            _ => target.get("element_token").filter(|v| prawda(v)),
        };
        let (sid_val, indeks_val): (Option<Value>, Option<Value>) = if let Some(token) = token {
            let tekst = tekst_py(Some(token));
            let (sid, indeks) = rpartition(&tekst, ':');
            (Some(Value::String(sid)), Some(Value::String(indeks)))
        } else {
            let sid = match args.get("snapshot_id") {
                Some(v) if prawda(v) => Some(v.clone()),
                _ => target.get("snapshot_id").cloned(),
            };
            let indeks =
                pole_z_domyslna(args, "element_index", target.get("element_index")).cloned();
            (sid, indeks)
        };
        let sid = sid_val.as_ref().and_then(Value::as_str)?;
        let m = { zamek(&self.migawki).get(sid).cloned() }?;
        let indeks = indeks_val.as_ref().and_then(jako_i64_val)?;
        if m.elementy.contains_key(&indeks) {
            Some((m, indeks))
        } else {
            None
        }
    }

    /// Czy pod numerem `indeks` świeżej migawki leży ten sam element co w migawce agenta.
    pub(crate) fn ten_sam(
        stare: &HashMap<i64, Value>,
        nowe: &HashMap<i64, Value>,
        indeks: i64,
    ) -> bool {
        let mut a = stare.get(&indeks);
        let mut b = nowe.get(&indeks);
        for _ in 0..MAKS_PRZODKOWIE {
            let Some(av) = a else {
                return true;
            };
            let Some(bv) = b else {
                return false;
            };
            if znak_ten_sam(Some(av)) != znak_ten_sam(Some(bv)) {
                return false;
            }
            let Some(parent) = av.as_object().and_then(|m| m.get("parent_index")) else {
                return true;
            };
            if parent.is_null() {
                return true;
            }
            match indeks_klucza(parent) {
                Some(pi) => {
                    a = stare.get(&pi);
                    b = nowe.get(&pi);
                }
                None => {
                    a = None;
                    b = None;
                }
            }
        }
        false
    }

    /// Numer w świeżej migawce jedynego elementu, który jest tym samym co `indeks` mimo przesuniętych numerów.
    pub(crate) fn jedyny_taki(
        stare: &HashMap<i64, Value>,
        nowe: &HashMap<i64, Value>,
        indeks: i64,
    ) -> Option<i64> {
        let a = stare.get(&indeks)?;
        if !prawda(a) {
            return None;
        }
        let etykieta = match a.as_object().and_then(|m| m.get("label")) {
            Some(v) if prawda(v) => tekst_py(Some(v)),
            _ => String::new(),
        };
        if etykieta.trim().is_empty() {
            return None;
        }
        let wzor = lancuch(stare, indeks);
        if wzor.is_empty() {
            return None;
        }
        let mut tacy: Vec<i64> = Vec::new();
        for (i, e) in nowe.iter() {
            if znak_elementu(Some(e)) == wzor[0] {
                let l = lancuch(nowe, *i);
                if l.len() >= wzor.len() && l[..wzor.len()] == wzor[..] {
                    tacy.push(*i);
                }
            }
        }
        if tacy.len() == 1 {
            Some(tacy[0])
        } else {
            None
        }
    }

    /// Zdanie dla agenta, czym element pod numerem `indeks` świeżej migawki różni się od tego z jego migawki.
    pub(crate) fn opis_zmiany(
        stare: &HashMap<i64, Value>,
        nowe: &HashMap<i64, Value>,
        indeks: i64,
    ) -> String {
        let a = stare.get(&indeks);
        let b = nowe.get(&indeks);
        let mut zdanie = if b.is_none() {
            format!(
                "elementu numer {indeks} już nie ma (był {})",
                nazwa_elementu(a)
            )
        } else if znak_elementu(a) != znak_elementu(b) {
            format!(
                "pod numerem {indeks} jest teraz {}, a był {}",
                nazwa_elementu(b),
                nazwa_elementu(a)
            )
        } else {
            let Some(av) = a else {
                return format!(
                    "pod numerem {indeks} jest teraz {}, a był nic",
                    nazwa_elementu(b)
                );
            };
            let bv = b.unwrap();
            let parent_a = av
                .as_object()
                .and_then(|m| m.get("parent_index"))
                .and_then(indeks_klucza);
            let parent_b = bv
                .as_object()
                .and_then(|m| m.get("parent_index"))
                .and_then(indeks_klucza);
            let ra = parent_a.and_then(|i| stare.get(&i));
            let rb = parent_b.and_then(|i| nowe.get(&i));
            let gdzie = if znak_elementu(ra) != znak_elementu(rb) {
                format!("w {}, a był w {}", nazwa_elementu(rb), nazwa_elementu(ra))
            } else {
                let da = av
                    .as_object()
                    .and_then(|m| m.get("depth"))
                    .filter(|v| !v.is_null());
                let db = bv
                    .as_object()
                    .and_then(|m| m.get("depth"))
                    .filter(|v| !v.is_null());
                if da != db {
                    let da_tekst = da.map(|v| tekst_py(Some(v))).unwrap_or_else(|| "None".to_owned());
                    let db_tekst = db.map(|v| tekst_py(Some(v))).unwrap_or_else(|| "None".to_owned());
                    format!("na innym poziomie drzewa ({db_tekst} zamiast {da_tekst})")
                } else {
                    "pod innym elementem nadrzędnym (strona przesunęła elementy wyżej w drzewie)"
                        .to_owned()
                }
            };
            format!(
                "pod numerem {indeks} jest {} o tym samym napisie, ale w innym miejscu strony: {gdzie}",
                nazwa_elementu(b)
            )
        };
        if let Some(av) = a {
            let znak_a = znak_elementu(Some(av));
            let mut tacy: Vec<i64> = Vec::new();
            for (i, e) in nowe.iter() {
                if *i != indeks && znak_elementu(Some(e)) == znak_a {
                    tacy.push(*i);
                }
            }
            if tacy.len() == 1 {
                zdanie.push_str(&format!(
                    "; {} jest teraz pod numerem {}",
                    nazwa_elementu(a),
                    tacy[0]
                ));
            } else if !tacy.is_empty() {
                let mut posortowane = tacy.clone();
                posortowane.sort_unstable();
                let numery: Vec<String> = posortowane
                    .iter()
                    .take(5)
                    .map(|i| i.to_string())
                    .collect();
                zdanie.push_str(&format!(
                    "; takich elementów jest teraz {} (numery {})",
                    tacy.len(),
                    numery.join(", ")
                ));
            }
        }
        zdanie
    }

    pub(crate) fn nr_okna(&self, args: &Value) -> Option<u64> {
        if let Some(v) = args.get("window_id") {
            if !v.is_null() {
                return jako_nr(v);
            }
        }
        let Some(s) = self.wejscie.sterownik() else {
            return None;
        };
        let Some(zadanie) = self.zadanie() else {
            return s.aktywne_okno(None);
        };
        match s.okno_dla(&zadanie.to_wl()) {
            Ok(nr) => Some(nr),
            Err(e) => {
                log(&format!("sesja {}: karta zadania: {:?}", self.sesja, e));
                None
            }
        }
    }

    pub(crate) fn wstrzymane_wynik(&self) -> Result<bool, Blad> {
        let rozmowa = match self.zadanie() {
            Some(KluczEkranu::Grupa { rozmowa, .. }) => rozmowa,
            _ => None,
        };
        if !self
            .wejscie
            .ekran
            .wstrzymane_dla(rozmowa.as_deref())
        {
            return Ok(false);
        }
        let wznow = self
            .wejscie
            .wznow_po_wiadomosci(rozmowa.as_deref())
            .map_err(|e| Blad::nowy("system", e.to_string()))?;
        Ok(!wznow)
    }

    pub(crate) fn wstrzymane(&self) -> bool {
        match self.wstrzymane_wynik() {
            Ok(v) => v,
            Err(_) => true,
        }
    }

    pub(crate) fn powod_pauzy_str(&self) -> String {
        self.wejscie.ekran.powod_pauzy()
    }

    pub(crate) fn tura_wlasciciela(&self) -> Option<String> {
        if self.karta_wartosc().is_some() {
            return None;
        }
        let klucz = self.zadanie()?;
        match klucz {
            KluczEkranu::Grupa {
                karta, rozmowa, ..
            } => {
                if karta.as_deref().is_some_and(|s| !s.is_empty()) {
                    return None;
                }
                zgoda::polecenie_rozmowy(self.wejscie.kanban.as_deref(), rozmowa.as_deref())
            }
            KluczEkranu::Sesja(_) => None,
        }
    }

    pub(crate) fn zgody_ctx(&self) -> Result<Vec<String>, Blad> {
        let adres = self.adres_dzialania();
        if adres.starts_with("https://") {
            let polecenie = self.tura_wlasciciela();
            let aktywne = polecenie.as_deref().is_some_and(|s| !s.is_empty());
            self.ustaw_polecenie(polecenie);
            if aktywne {
                return Ok(vec!["platnosc".to_owned()]);
            }
        }
        let zgoda = if !adres.is_empty() {
            self.wejscie.zgoda_platnosci(Some(adres.as_str()))
        } else {
            None
        };
        self.ustaw_zgoda_kliku(zgoda.clone());
        if zgoda.is_some()
            || self.wejscie.karta_bez_klikania(
                self.zadanie().as_ref(),
                self.okno_dzialania(),
                &adres,
            )
        {
            return Ok(vec!["platnosc".to_owned()]);
        }
        Ok(Vec::new())
    }

    pub(crate) fn weryfikacja_ctx(&self, args: &Value) -> Option<(String, i64, bool)> {
        let cel = self.element_celu(args);
        let nr_json: Option<Value> = match &cel {
            Some((m, _)) => Some(m.wid.clone().unwrap_or(Value::Null)),
            None => self.nr_okna(args).map(|n| json!(n)),
        };
        let nr = nr_json.as_ref().and_then(jako_nr);
        let s = self.wejscie.sterownik();
        let okno = match (&s, nr) {
            (Some(s), Some(n)) => s.okno(n),
            _ => None,
        };
        let adres = match &okno {
            Some(o) => {
                let url = {
                    let dane = o.stan();
                    dane.url.clone()
                };
                crate::zasady::strona(&url)
            }
            None => String::new(),
        };
        let mut nieudana = false;
        let migawki: Vec<Arc<MigawkaSesji>> = {
            let mapa = zamek(&self.migawki);
            mapa.values()
                .filter(|m| {
                    let wid_json = m.wid.clone().unwrap_or(Value::Null);
                    match &nr_json {
                        Some(v) => &wid_json == v,
                        None => wid_json.is_null(),
                    }
                })
                .cloned()
                .collect()
        };
        if !migawki.is_empty() {
            let mut ostatnia: Option<&Arc<MigawkaSesji>> = None;
            for m in &migawki {
                if ostatnia.map(|o| m.czas > o.czas).unwrap_or(true) {
                    ostatnia = Some(m);
                }
            }
            if let Some(ostatnia) = ostatnia {
                nieudana = ostatnia.elementy.values().any(|e| {
                    let etykieta = match e.get("label") {
                        Some(v) if prawda(v) => tekst_py(Some(v)),
                        _ => String::new(),
                    };
                    crate::zasady::nieudana_weryfikacja(&etykieta)
                });
            }
        }
        if !nieudana {
            if let (Some(s), Some(n)) = (&s, nr) {
                if okno.is_some() {
                    nieudana = s.jest_wzorzec(n, crate::zasady::WERYFIKACJA_NIEUDANA);
                }
            }
        }
        let klucz = self.klucz_weryfikacji();
        if nieudana {
            self.wejscie.zapisz_weryfikacje(&klucz, &adres);
        }
        let proby = self.wejscie.proby_weryfikacji(&klucz, &adres);
        Some((adres, proby, nieudana))
    }

    pub(crate) fn cel_opis(&self, args: &Value) -> Option<Value> {
        let Some(s) = self.wejscie.sterownik() else {
            return Some(jarvo_rdzen::infra_zasady::nieznany());
        };
        let puste = json!({});
        let target = match args.get("target") {
            Some(v) if v.is_object() => v,
            _ => &puste,
        };
        let token = match args.get("element_token") {
            Some(v) if prawda(v) => Some(v.clone()),
            _ => target.get("element_token").filter(|v| prawda(v)).cloned(),
        };
        if let Some(token) = token {
            let tekst = tekst_py(Some(&token));
            let (sid, indeks) = rpartition(&tekst, ':');
            let opis = jako_i64_val(&Value::String(indeks))
                .and_then(|i| s.opis_elementu(&sid, i));
            return Some(opis.unwrap_or_else(jarvo_rdzen::infra_zasady::nieznany));
        }
        let indeks_val = pole_z_domyslna(args, "element_index", target.get("element_index"));
        if let Some(iv) = indeks_val.filter(|v| !v.is_null()) {
            let sid_val = match args.get("snapshot_id") {
                Some(v) if prawda(v) => v.clone(),
                _ => target.get("snapshot_id").cloned().unwrap_or(Value::Null),
            };
            let sid_tekst = if prawda(&sid_val) {
                tekst_py(Some(&sid_val))
            } else {
                String::new()
            };
            let opis = jako_i64_val(iv).and_then(|i| s.opis_elementu(&sid_tekst, i));
            return Some(opis.unwrap_or_else(jarvo_rdzen::infra_zasady::nieznany));
        }
        let x = pole_z_domyslna(args, "x", target.get("x"));
        let y = pole_z_domyslna(args, "y", target.get("y"));
        if x.is_some_and(|v| !v.is_null()) && y.is_some_and(|v| !v.is_null()) {
            if args.get("scope").and_then(Value::as_str) == Some("desktop") {
                return Some(jarvo_rdzen::infra_zasady::nieznany());
            }
            if let Some(pid_v) = args.get("pid").filter(|v| !v.is_null()) {
                if !pid_rowny(pid_v, s.pid()) {
                    return Some(jarvo_rdzen::infra_zasady::nieznany());
                }
            }
            let nr = self.nr_okna(args);
            let opis = match (nr, x.and_then(float_py), y.and_then(float_py)) {
                (Some(nr), Some(xf), Some(yf)) => s.opis_w_punkcie(nr, xf, yf),
                _ => None,
            };
            return Some(opis.unwrap_or_else(jarvo_rdzen::infra_zasady::nieznany));
        }
        None
    }

    pub(crate) fn fokus_opis(&self, args: &Value) -> Option<Value> {
        let Some(s) = self.wejscie.sterownik() else {
            return Some(jarvo_rdzen::infra_zasady::nieznany());
        };
        let jawne_okno = args
            .get("window_id")
            .map(|v| !v.is_null())
            .unwrap_or(false);
        let nr = match self.nr_okna(args) {
            Some(n) => Some(n),
            None if jawne_okno => None,
            None => s.aktywne_okno(None),
        };
        let wynik = match nr {
            Some(n) => s.fokus(n),
            None => Value::Bool(false),
        };
        match wynik {
            Value::Bool(false) => Some(jarvo_rdzen::infra_zasady::nieznany()),
            Value::Null => None,
            inne => Some(inne),
        }
    }

    pub(crate) fn program_pid(&self, pid: i64) -> String {
        match self.wejscie.sterownik() {
            Some(s) if s.pid().map(|p| p as i64 == pid).unwrap_or(false) => {
                jarvo_rdzen::infra_zasady::PROGRAM_PRZEGLADARKI.to_owned()
            }
            _ => String::new(),
        }
    }

    pub(crate) fn aktywne_okno_ctx(&self) -> Option<i64> {
        let s = self.wejscie.sterownik()?;
        let wl = self.zadanie().map(|k| k.to_wl());
        s.aktywne_okno(wl.as_deref())
            .and_then(|n| i64::try_from(n).ok())
    }

    pub(crate) fn pid_okna_ctx(&self, okno: i64) -> Option<i64> {
        let s = self.wejscie.sterownik()?;
        let klucz = self.zadanie()?;
        let nr = u64::try_from(okno).ok()?;
        if s.nalezy(nr, &klucz.to_wl()) {
            s.pid().map(|p| p as i64)
        } else {
            None
        }
    }
}

impl jarvo_rdzen::infra_zasady::Kontekst for KontekstCDP {
    type Blad = Blad;

    fn wstrzymane(&self) -> Result<bool, Self::Blad> {
        self.wstrzymane_wynik()
    }

    fn powod_pauzy(&self) -> Result<String, Self::Blad> {
        Ok(self.powod_pauzy_str())
    }

    fn cel(&self, _nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad> {
        Ok(self.cel_opis(args))
    }

    fn fokus(&self, args: &Value) -> Result<Option<Value>, Self::Blad> {
        Ok(self.fokus_opis(args))
    }

    fn program(&self, pid: i64) -> Result<String, Self::Blad> {
        Ok(self.program_pid(pid))
    }

    fn aktywne_okno(&self) -> Result<Option<i64>, Self::Blad> {
        Ok(self.aktywne_okno_ctx())
    }

    fn pid_okna(&self, okno: i64) -> Result<Option<i64>, Self::Blad> {
        Ok(self.pid_okna_ctx(okno))
    }

    fn zgody(&self) -> Result<Vec<String>, Self::Blad> {
        self.zgody_ctx()
    }

    fn z_bledu(blad: jarvo_rdzen::Blad) -> Self::Blad {
        Blad::nowy("zasady", blad.to_string())
    }
}

impl crate::zasady::KontekstNatywny for KontekstCDP {
    fn weryfikacja(&self, args: &Value) -> Result<Option<(String, i64, bool)>, Self::Blad> {
        Ok(self.weryfikacja_ctx(args))
    }

    fn ustaw_probe_weryfikacji(&self, strona: Option<&str>) {
        self.ustaw_probe(strona);
    }
}
