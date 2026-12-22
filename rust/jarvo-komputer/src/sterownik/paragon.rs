use super::*;

use indexmap::IndexMap;

/// Klucz elementu do porównania stanów (jak krotka z `Sterownik._klucz`): rola, napis, wartość, stany paragonu
/// i trzech przodków (rola, napis).
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) struct KluczParagonu {
    pub(crate) rola: String,
    pub(crate) napis: String,
    pub(crate) wartosc: String,
    pub(crate) stany: Vec<String>,
    pub(crate) przodkowie: Vec<(String, String)>,
}

fn nr_indeksu(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() && f.fract() == 0.0 && f >= i64::MIN as f64 && f <= i64::MAX as f64 {
                    Some(f as i64)
                } else {
                    None
                }
            } else {
                None
            }
        }
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

fn tekst_pola(v: &Value, klucz: &str) -> String {
    match v.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(other) if !other.is_null() => tekst_py(Some(other)),
        _ => String::new(),
    }
}

fn str_wartosci(v: Option<&Value>) -> String {
    match v {
        None => String::new(),
        Some(v) => tekst_py(Some(v)),
    }
}

pub(crate) fn ma_stan_elementu(el: &Value, stan: &str) -> bool {
    match el.get("states") {
        Some(Value::Array(a)) => a
            .iter()
            .any(|s| matches!(s, Value::String(t) if t == stan)),
        Some(Value::String(s)) => s.contains(stan),
        _ => false,
    }
}

fn stany_wartosc(el: &Value) -> Value {
    match el.get("states") {
        Some(v @ Value::Array(_)) | Some(v @ Value::String(_)) => v.clone(),
        _ => Value::Array(Vec::new()),
    }
}

fn czy_offscreen(states: &Value) -> bool {
    match states {
        Value::Array(a) => a
            .iter()
            .any(|s| matches!(s, Value::String(t) if t == "offscreen")),
        Value::String(s) => s.contains("offscreen"),
        _ => false,
    }
}

/// Element do porównania stanów: rola, napis, wartość, stany paragonu i trzech przodków (rola, napis).
/// Bez numeru, fokusu i `offscreen`: samo przewinięcie ani przejście fokusu na przycisk nie są zmianą.
pub(crate) fn klucz(el: &Value, po_nr: &HashMap<i64, &Value>) -> KluczParagonu {
    let mut przodkowie: Vec<(String, String)> = Vec::new();
    let mut p_opt: Option<&Value> = el.get("parent_index").filter(|v| !v.is_null());
    while let Some(p_val) = p_opt {
        if przodkowie.len() >= 3 {
            break;
        }
        let Some(p) = nr_indeksu(p_val) else {
            break;
        };
        let Some(a) = po_nr.get(&p).copied() else {
            break;
        };
        przodkowie.push((
            tekst_pola(a, "role"),
            przyciety(&tekst_pola(a, "label"), 60),
        ));
        p_opt = a.get("parent_index").filter(|v| !v.is_null());
    }
    let mut stany: Vec<String> = Vec::new();
    if let Some(Value::Array(arr)) = el.get("states") {
        for s in arr {
            if let Value::String(t) = s {
                if STANY_PARAGONU.iter().any(|x| *x == t.as_str()) {
                    stany.push(t.clone());
                }
            }
        }
    }
    KluczParagonu {
        rola: tekst_pola(el, "role"),
        napis: przyciety(&tekst_pola(el, "label"), 120),
        wartosc: przyciety(&str_wartosci(el.get("value")), 120),
        stany,
        przodkowie,
    }
}

fn klucz_do_value(k: &KluczParagonu) -> Value {
    let stany = Value::Array(k.stany.iter().map(|s| Value::String(s.clone())).collect());
    let przodkowie = Value::Array(
        k.przodkowie
            .iter()
            .map(|(r, n)| Value::Array(vec![Value::String(r.clone()), Value::String(n.clone())]))
            .collect(),
    );
    Value::Array(vec![
        Value::String(k.rola.clone()),
        Value::String(k.napis.clone()),
        Value::String(k.wartosc.clone()),
        stany,
        przodkowie,
    ])
}

fn klucz_z_value(v: &Value) -> Option<KluczParagonu> {
    let a = v.as_array()?;
    if a.len() != 5 {
        return None;
    }
    let rola = a[0].as_str()?.to_owned();
    let napis = a[1].as_str()?.to_owned();
    let wartosc = a[2].as_str()?.to_owned();
    let stany = a[3]
        .as_array()?
        .iter()
        .filter_map(|x| x.as_str().map(str::to_owned))
        .collect();
    let mut przodkowie = Vec::new();
    for p in a[4].as_array()? {
        let par = p.as_array()?;
        if par.len() != 2 {
            return None;
        }
        przodkowie.push((par[0].as_str()?.to_owned(), par[1].as_str()?.to_owned()));
    }
    Some(KluczParagonu {
        rola,
        napis,
        wartosc,
        stany,
        przodkowie,
    })
}

pub(crate) fn klucze_z_value(v: &Value) -> IndexMap<KluczParagonu, usize> {
    let mut out: IndexMap<KluczParagonu, usize> = IndexMap::new();
    if let Some(arr) = v.as_array() {
        for para in arr {
            let Some(p) = para.as_array() else {
                continue;
            };
            if p.len() != 2 {
                continue;
            }
            let Some(k) = klucz_z_value(&p[0]) else {
                continue;
            };
            let count = match &p[1] {
                Value::Number(n) => n
                    .as_u64()
                    .map(|x| x as usize)
                    .or_else(|| n.as_i64().filter(|x| *x >= 0).map(|x| x as usize))
                    .or_else(|| n.as_f64().filter(|x| *x >= 0.0).map(|x| x as usize))
                    .unwrap_or(0),
                _ => 0,
            };
            out.insert(k, count);
        }
    }
    out
}

pub(crate) fn stan_klucze(st: &Value) -> IndexMap<KluczParagonu, usize> {
    st.get("klucze").map(klucze_z_value).unwrap_or_default()
}

fn klucze_do_value(klucze: &IndexMap<KluczParagonu, usize>) -> Value {
    Value::Array(
        klucze
            .iter()
            .map(|(k, c)| {
                Value::Array(vec![
                    klucz_do_value(k),
                    Value::from(*c as u64),
                ])
            })
            .collect(),
    )
}

fn wiersze_do_value(wiersze: &IndexMap<KluczParagonu, Value>) -> Value {
    Value::Array(
        wiersze
            .iter()
            .map(|(k, states)| {
                Value::Array(vec![klucz_do_value(k), states.clone()])
            })
            .collect(),
    )
}

fn wiersze_z_value(v: &Value) -> HashMap<KluczParagonu, Value> {
    let mut out: HashMap<KluczParagonu, Value> = HashMap::new();
    if let Some(arr) = v.as_array() {
        for para in arr {
            let Some(p) = para.as_array() else {
                continue;
            };
            if p.len() != 2 {
                continue;
            }
            if let Some(k) = klucz_z_value(&p[0]) {
                out.insert(k, p[1].clone());
            }
        }
    }
    out
}

fn stan_wiersze(st: &Value) -> HashMap<KluczParagonu, Value> {
    st.get("wiersze").map(wiersze_z_value).unwrap_or_default()
}

fn stan_fokus(st: &Value) -> Option<KluczParagonu> {
    st.get("fokus").and_then(klucz_z_value)
}

fn stan_url(st: &Value) -> String {
    st.get("url")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

fn stan_przewiniecie(st: &Value) -> Vec<f64> {
    st.get("przewiniecie")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .map(|v| match v {
                    Value::Number(n) => n.as_f64().unwrap_or(0.0),
                    Value::Bool(b) => {
                        if *b {
                            1.0
                        } else {
                            0.0
                        }
                    }
                    Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
                    _ => 0.0,
                })
                .collect()
        })
        .unwrap_or_default()
}

fn odejmij_counter(
    a: &IndexMap<KluczParagonu, usize>,
    b: &IndexMap<KluczParagonu, usize>,
) -> IndexMap<KluczParagonu, usize> {
    let mut out = IndexMap::new();
    for (k, ca) in a.iter() {
        let cb = b.get(k).copied().unwrap_or(0);
        if *ca > cb {
            out.insert(k.clone(), *ca - cb);
        }
    }
    out
}

/// Stan okna do paragonu: klucze wszystkich elementów drzewa (także przykrytych i poza widokiem, więc samo
/// przewinięcie strony ich nie zmienia; bez paska adresu), element z fokusem, adres, przewinięcie.
/// `klucze` to lista par `[klucz, liczba]` w kolejności pierwszego wystąpienia (jak `Counter`), a `wiersze`
/// lista par `[klucz, stany]` w kolejności pierwszego wystąpienia (jak `dict.setdefault`).
pub(crate) fn stan_z(okno: &Okno, info: &Value) -> Value {
    let elementy: &[Value] = info
        .get("wszystkie")
        .and_then(Value::as_array)
        .map(|v| v.as_slice())
        .unwrap_or(&[]);
    let mut po_nr: HashMap<i64, &Value> = HashMap::new();
    for el in elementy {
        if let Some(idx) = el.get("element_index").and_then(nr_indeksu) {
            po_nr.insert(idx, el);
        }
    }
    let mut klucze: IndexMap<KluczParagonu, usize> = IndexMap::new();
    let mut wiersze: IndexMap<KluczParagonu, Value> = IndexMap::new();
    let mut fokus: Option<KluczParagonu> = None;
    for el in elementy.iter().skip(1) {
        let k = klucz(el, &po_nr);
        *klucze.entry(k.clone()).or_insert(0) += 1;
        wiersze
            .entry(k.clone())
            .or_insert_with(|| stany_wartosc(el));
        if ma_stan_elementu(el, "focused") {
            fokus = Some(k);
        }
    }
    let url = { okno.stan().url.clone() };
    let przew = match info.get("przewiniecie") {
        Some(Value::Array(a)) if !a.is_empty() => Value::Array(a.clone()),
        _ => json!([0, 0]),
    };
    let mut out = Map::new();
    out.insert("klucze".to_owned(), klucze_do_value(&klucze));
    out.insert("wiersze".to_owned(), wiersze_do_value(&wiersze));
    out.insert(
        "fokus".to_owned(),
        fokus
            .as_ref()
            .map(klucz_do_value)
            .unwrap_or(Value::Null),
    );
    out.insert("url".to_owned(), Value::String(url));
    out.insert("przewiniecie".to_owned(), przew);
    out.insert("czas".to_owned(), json!(czas()));
    Value::Object(out)
}

fn float_lub_zero(v: Option<&Value>) -> f64 {
    match v {
        Some(x) if prawda(x) => match x {
            Value::Number(n) => n.as_f64().unwrap_or(0.0),
            Value::Bool(b) => {
                if *b {
                    1.0
                } else {
                    0.0
                }
            }
            Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
            _ => 0.0,
        },
        _ => 0.0,
    }
}

fn mapa_wyniku(tekst: &str, delivery: &str, efekt: &str, sc: &Map<String, Value>) -> Value {
    let mut extra = Map::new();
    extra.insert("path".to_owned(), Value::String("cdp".to_owned()));
    extra.insert("delivery".to_owned(), Value::String(delivery.to_owned()));
    let effect_val = sc
        .get("effect")
        .cloned()
        .unwrap_or_else(|| Value::String(efekt.to_owned()));
    extra.insert("effect".to_owned(), effect_val);
    for (k, v) in sc.iter() {
        if k != "effect" {
            extra.insert(k.clone(), v.clone());
        }
    }
    wynik(tekst, Value::Object(extra))
}

impl Sterownik {
    pub(crate) fn stan_z(&self, okno: &Okno, info: &Value) -> Value {
        self::stan_z(okno, info)
    }

    /// Świeży stan okna (drzewo bez zrzutu); None, gdy strony nie da się odczytać.
    pub(crate) fn ustal_stan(&self, okno: &Okno) -> Option<Value> {
        let ma_dialog = {
            okno.stan()
                .dialog
                .as_ref()
                .map(prawda)
                .unwrap_or(false)
        };
        if ma_dialog {
            return None;
        }
        self.odswiez_tytul(okno);
        let (_, _, info) = self.elementy(okno, false).ok()?;
        Some(self::stan_z(okno, &info))
    }

    /// Tuż przed wejściem: obserwator zmian DOM, liczniki okien i pobrań oraz stan strony do paragonu (świeży
    /// stan z ostatnich STAN_WAZNY s, np. migawka wejścia sprzed kliknięcia elementem, zostaje).
    pub(crate) fn przed(&self, okno: &Okno) {
        let (okna_ile, pobrania) = {
            let stan = self.stan();
            (stan.okna.len(), stan.pobrania_start)
        };
        let teraz = czas();
        {
            let mut d = okno.stan();
            let mut przed = Map::new();
            przed.insert("okna".to_owned(), json!(okna_ile));
            przed.insert("pobrania".to_owned(), json!(pobrania));
            przed.insert("czas".to_owned(), json!(teraz));
            d.przed = Value::Object(przed);
        }
        let ma_dialog = {
            okno.stan()
                .dialog
                .as_ref()
                .map(prawda)
                .unwrap_or(false)
        };
        if ma_dialog {
            return;
        }
        self.cisza(okno, true);
        let trzeba_nowy = {
            let d = okno.stan();
            match d.stan.as_ref() {
                None | Some(Value::Null) => true,
                Some(st) => {
                    let czas_stanu = st
                        .get("czas")
                        .and_then(Value::as_f64)
                        .unwrap_or(f64::NEG_INFINITY);
                    let url_stanu = st.get("url").and_then(Value::as_str);
                    czas() - czas_stanu > STAN_WAZNY || url_stanu != Some(d.url.as_str())
                }
            }
        };
        if trzeba_nowy {
            let nowy = self.ustal_stan(okno);
            {
                let mut d = okno.stan();
                d.stan = nowy;
            }
        } else {
            self.przewiniecie_stanu(okno);
        }
    }

    /// Przewinięcie w stanie sprzed działania na bieżące: przewinięcie, które zrobił sam sterownik (klik
    /// elementem poza widokiem), to nie efekt działania.
    pub(crate) fn przewiniecie_stanu(&self, okno: &Okno) {
        let ma_stan = { okno.stan().stan.is_some() };
        if !ma_stan {
            return;
        }
        let odp = match self.cdp_czas(&okno.sesja, "Page.getLayoutMetrics", json!({}), 5.0) {
            Ok(v) => v,
            Err(_) => return,
        };
        let v = odp
            .get("cssLayoutViewport")
            .filter(|v| prawda(*v))
            .and_then(Value::as_object);
        let px = v
            .and_then(|m| m.get("pageX"))
            .map(|x| float_lub_zero(Some(x)))
            .unwrap_or(0.0);
        let py = v
            .and_then(|m| m.get("pageY"))
            .map(|x| float_lub_zero(Some(x)))
            .unwrap_or(0.0);
        let mut d = okno.stan();
        if let Some(st) = d.stan.as_mut() {
            if let Some(obj) = st.as_object_mut() {
                obj.insert("przewiniecie".to_owned(), json!([px, py]));
            }
        }
    }

    /// (effect, tekst wyniku): porównanie stanu sprzed działania ze świeżym. Zmiana drzewa, adresu, przewinięcia,
    /// fokus w nowym polu, nowe okno albo pobieranie = `confirmed` z paragonem; brak zmiany = `suspected_noop`;
    /// bez stanu sprzed działania albo bez odczytu strony = `unverifiable`.
    pub(crate) fn paragon(&self, okno: &Okno, tekst: &str) -> (String, String) {
        let stary = { okno.stan().stan.clone() };
        let nowy = self.ustal_stan(okno);
        {
            let mut d = okno.stan();
            d.stan = nowy.clone();
        }
        let (stary, nowy) = match (stary, nowy) {
            (Some(s), Some(n)) if !s.is_null() && !n.is_null() => (s, n),
            _ => return ("unverifiable".to_owned(), tekst.to_owned()),
        };
        let stary_klucze = stan_klucze(&stary);
        let nowy_klucze = stan_klucze(&nowy);
        let dodane = odejmij_counter(&nowy_klucze, &stary_klucze);
        let usuniete = odejmij_counter(&stary_klucze, &nowy_klucze);
        let stary_url = stan_url(&stary);
        let nowy_url = stan_url(&nowy);
        let mut czesci: Vec<String> = Vec::new();
        if nowy_url != stary_url {
            let po = nowy_url
                .split_once("://")
                .map(|(_, r)| r)
                .unwrap_or(nowy_url.as_str());
            let bez = self.bez_hasla(po);
            czesci.push(przyciety(&format!("adres: {}", bez), 160));
        }
        let nowe_p = stan_przewiniecie(&nowy);
        let stare_p = stan_przewiniecie(&stary);
        if nowe_p
            .iter()
            .zip(stare_p.iter())
            .any(|(a, b)| (*a - *b).abs() >= 1.0)
        {
            let y_stare = stare_p.get(1).copied().unwrap_or(0.0);
            let y_nowe = nowe_p.get(1).copied().unwrap_or(0.0);
            czesci.push(format!(
                "przewinięcie: y {}→{}",
                round_py(y_stare),
                round_py(y_nowe)
            ));
        }
        let stary_fokus = stan_fokus(&stary);
        let nowy_fokus = stan_fokus(&nowy);
        if let Some(nf) = nowy_fokus.as_ref() {
            if Some(nf) != stary_fokus.as_ref()
                && EDYTOWALNE.iter().any(|x| *x == nf.rola.as_str())
            {
                let bez = self.bez_hasla(&nf.napis);
                czesci.push(format!(
                    "fokus: {} „{}”",
                    nf.rola,
                    przyciety(&bez, 60)
                ));
            }
        }
        let okna_teraz = {
            let stan = self.stan();
            stan.okna.len() as f64
        };
        let przed_okna = {
            let d = okno.stan();
            d.przed.get("okna").and_then(Value::as_f64)
        };
        if okna_teraz > przed_okna.unwrap_or(okna_teraz) {
            czesci.push("nowe okno (list_windows)".to_owned());
        }
        let pobrania_teraz = {
            let stan = self.stan();
            stan.pobrania_start as f64
        };
        let przed_pobrania = {
            let d = okno.stan();
            d.przed.get("pobrania").and_then(Value::as_f64)
        };
        if pobrania_teraz > przed_pobrania.unwrap_or(pobrania_teraz) {
            czesci.push("pobieranie pliku".to_owned());
        }
        let a: usize = dodane.values().sum();
        let r: usize = usuniete.values().sum();
        if a == 0 && r == 0 && czesci.is_empty() {
            return (
                "suspected_noop".to_owned(),
                format!(
                    "{}; brak widocznej zmiany na stronie: zrób capture, zanim powtórzysz; działania nieodwracalnego nie powtarzaj",
                    tekst
                ),
            );
        }
        let nowy_wiersze = stan_wiersze(&nowy);
        let opis = |k: &KluczParagonu| -> String {
            if !k.napis.is_empty() {
                let bez = self.bez_hasla(&k.napis);
                format!("{} „{}”", k.rola, przyciety(&bez, 60))
            } else {
                k.rola.clone()
            }
        };
        let mut nowe_vec: Vec<KluczParagonu> = dodane.keys().cloned().collect();
        nowe_vec.sort_by_key(|k| {
            nowy_wiersze
                .get(k)
                .map(czy_offscreen)
                .unwrap_or(false)
        });
        czesci.insert(0, format!("zmiana +{} -{}", a, r));
        if !nowe_vec.is_empty() {
            let pierwsze: Vec<String> = nowe_vec
                .iter()
                .take(PARAGON_WIERSZE)
                .map(|k| opis(k))
                .collect();
            let mut linia = format!("nowe: {}", pierwsze.join(", "));
            if nowe_vec.len() > PARAGON_WIERSZE {
                linia.push_str(&format!(" (+{})", nowe_vec.len() - PARAGON_WIERSZE));
            }
            czesci.push(linia);
        }
        if !usuniete.is_empty() {
            let pierwsze: Vec<String> = usuniete
                .keys()
                .take(3)
                .map(|k| opis(k))
                .collect();
            let mut linia = format!("zniknęło: {}", pierwsze.join(", "));
            if usuniete.len() > 3 {
                linia.push_str(&format!(" (+{})", usuniete.len() - 3));
            }
            czesci.push(linia);
        }
        (
            "confirmed".to_owned(),
            format!("{}; {}", tekst, czesci.join("; ")),
        )
    }

    /// Wynik działania: czekanie na uspokojenie strony (`uspokoj`) i paragon (`paragon`) z `effect`. Okno
    /// JavaScript (zdarzenie chwilę po kliknięciu) to efekt potwierdzony; wybór pliku robi właściciel.
    pub(crate) fn po_dzialaniu(
        &self,
        okno: &Okno,
        tekst: &str,
        delivery: &str,
        sc: Value,
    ) -> Wynik<Value> {
        self.uspokoj(okno);
        let (ma_wybor, ma_dialog) = {
            let d = okno.stan();
            (
                d.wybor_pliku.as_ref().map(prawda).unwrap_or(false),
                d.dialog.as_ref().map(prawda).unwrap_or(false),
            )
        };
        if ma_wybor && !ma_dialog {
            {
                let mut d = okno.stan();
                d.wybor_pliku = None;
            }
            let komunikat = "Strona otworzyła wybór pliku: plik wybiera właściciel (Komputer Jarva).";
            let mut sc_map = Map::new();
            sc_map.insert("ok".to_owned(), Value::Bool(false));
            sc_map.insert("code".to_owned(), Value::String("wymaga_czlowieka".to_owned()));
            sc_map.insert("rule".to_owned(), Value::String("wybor_pliku".to_owned()));
            sc_map.insert("decision".to_owned(), Value::String("czlowiek".to_owned()));
            sc_map.insert("next_step".to_owned(), Value::String("ask_owner".to_owned()));
            sc_map.insert("message".to_owned(), Value::String(komunikat.to_owned()));
            let mut root = Map::new();
            root.insert(
                "content".to_owned(),
                json!([{"type": "text", "text": komunikat}]),
            );
            root.insert("isError".to_owned(), Value::Bool(true));
            root.insert("structuredContent".to_owned(), Value::Object(sc_map));
            return Ok(Value::Object(root));
        }
        let mut sc_map: Map<String, Value> = match sc {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if ma_dialog {
            let dialog_val = { okno.stan().dialog.clone() };
            let typ = dialog_val
                .as_ref()
                .and_then(|d| d.get("typ"))
                .cloned()
                .unwrap_or(Value::Null);
            let mut dialog_map = Map::new();
            dialog_map.insert("type".to_owned(), typ);
            sc_map.insert("dialog".to_owned(), Value::Object(dialog_map));
            {
                let mut d = okno.stan();
                d.stan = None;
            }
            let tekst_wyn = format!(
                "{}; strona otworzyła okno JavaScript (zrób get_window_state)",
                tekst
            );
            let tekst_m = self.bez_hasla(&tekst_wyn);
            return Ok(mapa_wyniku(&tekst_m, delivery, "confirmed", &sc_map));
        }
        let (efekt, nowy_tekst) = self.paragon(okno, tekst);
        let tekst_m = self.bez_hasla(&nowy_tekst);
        Ok(mapa_wyniku(&tekst_m, delivery, &efekt, &sc_map))
    }
}
