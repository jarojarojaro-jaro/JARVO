use super::*;
use std::sync::LazyLock;

/// Rola z drzewa dostępności Chromium w słowniku zasad; pole typu password to `password text`.
pub(crate) fn rola_zasad(rola_cdp: &str, typ: &str) -> String {
    let r = rola_cdp.trim().to_lowercase();
    if matches!(r.as_str(), "textbox" | "searchbox" | "textfield") && typ == "password" {
        return "password text".to_owned();
    }
    for (cdp, rola) in ROLE {
        if *cdp == r.as_str() {
            return (*rola).to_owned();
        }
    }
    r
}

pub(crate) fn prawda(v: &Value) -> bool {
    jarvo_rdzen::fundament::json::prawdziwa(v)
}

pub(crate) fn tablica<'a>(v: Option<&'a Value>) -> &'a [Value] {
    match v {
        Some(Value::Array(a)) => a.as_slice(),
        _ => &[],
    }
}

/// `str(v or "")` dla wartości z JSON.
pub(crate) fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        None | Some(Value::Null) => String::new(),
        Some(x) if !prawda(x) => String::new(),
        Some(x) => jarvo_rdzen::fundament::json::tekst_pythona(x),
    }
}

pub(crate) fn liczba(v: Option<&Value>) -> f64 {
    match v {
        Some(Value::Number(n)) => n.as_f64().unwrap_or(0.0),
        Some(Value::Bool(b)) => {
            if *b {
                1.0
            } else {
                0.0
            }
        }
        _ => 0.0,
    }
}

/// `v or 0`: wartość z CDP albo liczba 0 (int), gdy brak lub fałszywa.
fn liczba_albo_zero(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawda(x) => x.clone(),
        _ => Value::from(0_i64),
    }
}

/// `(sx, sy)` z pary `przewiniecie` w snapshotcie.
pub(crate) fn przewiniecie_xy(p: Option<&Value>) -> (f64, f64) {
    match p.and_then(Value::as_array) {
        Some(a) if a.len() == 2 => (liczba(Some(&a[0])), liczba(Some(&a[1]))),
        _ => (0.0, 0.0),
    }
}

pub(crate) fn bounds_ok(w: &Value) -> bool {
    w.get("bounds").is_some_and(prawda)
}

pub(crate) fn bounds_f64(w: &Value) -> Option<(f64, f64, f64, f64)> {
    let a = w.get("bounds")?.as_array()?;
    if a.len() != 4 {
        return None;
    }
    let x = a[0].as_f64()?;
    let y = a[1].as_f64()?;
    let sz = a[2].as_f64()?;
    let wy = a[3].as_f64()?;
    Some((x, y, sz, wy))
}

fn px(tekst: &str) -> f64 {
    let t = tekst.strip_suffix("px").unwrap_or(tekst);
    t.trim().parse::<f64>().unwrap_or(0.0)
}

pub(crate) fn style_wartosci(w: &Value) -> Vec<f64> {
    tablica(w.get("style"))
        .iter()
        .map(|x| px(&tekst_lub_pusty(Some(x))))
        .collect()
}

pub(crate) fn pole_tekst(v: &Value, klucz: &str) -> String {
    v.get(klucz)
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned()
}

pub(crate) fn obetnij(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

/// `round(x)` z Pythona: zaokrąglenie połów do parzystej liczby całkowitej.
pub(crate) fn zaokraglij_py(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    let podloga = x.floor();
    if x - podloga == 0.5 {
        let p = podloga as i64;
        if p % 2 == 0 {
            p
        } else {
            p + 1
        }
    } else {
        x.round() as i64
    }
}

/// `str.casefold()` z Pythona.
pub(crate) fn casefold(s: &str) -> String {
    jarvo_rdzen::zmiany_hosta::casefold(s)
}

pub(crate) fn pusty_adres(url: &str) -> bool {
    url.is_empty() || url == "about:blank"
}

static CIAG_KARTY: LazyLock<fancy_regex::Regex> = LazyLock::new(|| {
    fancy_regex::Regex::new(r"(?<!\d)\d(?:[ -]?\d){12,18}(?!\d)").expect("wzór numeru karty")
});

fn luhn(cyfry: &str) -> bool {
    let mut suma: i64 = 0;
    for (i, c) in cyfry.chars().rev().enumerate() {
        let Some(cyfra) = c.to_digit(10) else {
            return false;
        };
        let mut d = i64::from(cyfra);
        if i % 2 == 1 {
            d *= 2;
        }
        if d > 9 {
            d -= 9;
        }
        suma += d;
    }
    suma % 10 == 0
}

/// Tekst migawki bez numerów kart (13 do 19 cyfr z sumą Luhna, także w grupach).
pub(crate) fn bez_numeru_karty(tekst: &str) -> String {
    if tekst.chars().count() < 13 || !tekst.chars().any(|c| c.is_numeric()) {
        return tekst.to_owned();
    }
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    for dopasowanie in CIAG_KARTY.find_iter(tekst) {
        let Ok(m) = dopasowanie else {
            continue;
        };
        let fragment = &tekst[m.start()..m.end()];
        let cyfry: String = fragment.chars().filter(|c| c.is_numeric()).collect();
        if luhn(&cyfry) {
            wynik.push_str(&tekst[ostatni..m.start()]);
            wynik.push_str(UKRYTA_KARTA);
        } else {
            wynik.push_str(&tekst[ostatni..m.end()]);
        }
        ostatni = m.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}

/// Węzeł snapshotu (`wezly` w `snapshot`) po `backendNodeId` (klucze w JSON są napisami).
pub(crate) fn wezel_snapshot<'a>(
    snapy: &'a HashMap<String, Value>,
    sesja: &str,
    bid: Option<i64>,
) -> Option<&'a Value> {
    let bid = bid?;
    let klucz = bid.to_string();
    snapy
        .get(sesja)?
        .get("wezly")?
        .as_object()?
        .get(klucz.as_str())
}

fn zbierz_ramki(
    wezel: &Value,
    sesja: &str,
    glebokosc: usize,
    wynik: &mut Vec<Value>,
) -> Wynik<()> {
    let ramka_id = wezel
        .get("frame")
        .and_then(|f| f.get("id"))
        .and_then(Value::as_str)
        .ok_or_else(|| Blad::nowy("cdp", "brak identyfikatora ramki"))?;
    for dziecko in tablica(wezel.get("childFrames")) {
        if wynik.len() >= MAKS_RAMEK || glebokosc > 6 {
            return Ok(());
        }
        let fid = dziecko
            .get("frame")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::nowy("cdp", "brak identyfikatora ramki"))?;
        let mut r = Map::new();
        r.insert("sesja".to_owned(), Value::String(sesja.to_owned()));
        r.insert("ramka".to_owned(), Value::String(fid.to_owned()));
        r.insert("rodzic".to_owned(), Value::String(ramka_id.to_owned()));
        r.insert("korzen".to_owned(), Value::Bool(false));
        wynik.push(Value::Object(r));
        zbierz_ramki(dziecko, sesja, glebokosc + 1, wynik)?;
    }
    Ok(())
}

impl Sterownik {
    /// Kontekst odizolowanego świata `jarvo` w ramce (strona go nie widzi i nie podmieni funkcji DOM).
    pub(crate) fn swiat(&self, okno: &Okno, sesja: &str, ramka: Option<&str>) -> Wynik<i64> {
        let ramka: String = match ramka {
            Some(r) => r.to_owned(),
            None => {
                let drzewo = self.cdp(sesja, "Page.getFrameTree", json!({}))?;
                let id = drzewo
                    .get("frameTree")
                    .and_then(|v| v.get("frame"))
                    .and_then(|v| v.get("id"))
                    .and_then(Value::as_str)
                    .ok_or_else(|| Blad::nowy("cdp", "brak identyfikatora ramki"))?;
                id.to_owned()
            }
        };
        let klucz = (sesja.to_owned(), ramka.clone());
        let ctx = {
            let dane = okno.stan();
            dane.swiaty.get(&klucz).copied()
        };
        if let Some(ctx) = ctx {
            return Ok(ctx);
        }
        let params = json!({
            "frameId": ramka,
            "worldName": "jarvo-komputer",
            "grantUniveralAccess": false
        });
        let odp = self.cdp(sesja, "Page.createIsolatedWorld", params)?;
        let ctx = odp
            .get("executionContextId")
            .and_then(Value::as_i64)
            .ok_or_else(|| Blad::nowy("cdp", "brak kontekstu odizolowanego świata"))?;
        {
            let mut dane = okno.stan();
            dane.swiaty.insert(klucz, ctx);
        }
        Ok(ctx)
    }

    /// `objectId` węzła DOM w odizolowanym świecie jego ramki (`ramka`: frameId dokumentu węzła,
    /// None = główna ramka sesji).
    pub(crate) fn obiekt(
        &self,
        okno: &Okno,
        sesja: &str,
        wezel: i64,
        ramka: Option<&str>,
    ) -> Wynik<String> {
        for _ in 0..2 {
            let ctx = self.swiat(okno, sesja, ramka)?;
            let odp = self.cdp(
                sesja,
                "DOM.resolveNode",
                json!({"backendNodeId": wezel, "executionContextId": ctx}),
            );
            if let Ok(odp) = odp {
                if let Some(obj_id) = odp
                    .get("object")
                    .and_then(|v| v.get("objectId"))
                    .and_then(Value::as_str)
                {
                    if !obj_id.is_empty() {
                        return Ok(obj_id.to_owned());
                    }
                }
            }
            {
                let mut dane = okno.stan();
                match ramka {
                    Some(r) if !r.is_empty() => {
                        dane.swiaty.remove(&(sesja.to_owned(), r.to_owned()));
                    }
                    _ => {
                        let klucz = dane
                            .swiaty
                            .keys()
                            .find(|(s, _)| s.as_str() == sesja)
                            .cloned();
                        if let Some(klucz) = klucz {
                            dane.swiaty.remove(&klucz);
                        }
                    }
                }
            }
        }
        Err(Blad::nowy(
            "wezel",
            "nie da się odczytać elementu (strona się zmieniła)",
        ))
    }

    pub(crate) fn js(
        &self,
        sesja: &str,
        obiekt: &str,
        funkcja: &str,
        argumenty: &[Value],
        wartosc: bool,
    ) -> Wynik<Value> {
        let args: Vec<Value> = argumenty
            .iter()
            .map(|a| {
                if a.is_object() {
                    a.clone()
                } else {
                    json!({"value": a.clone()})
                }
            })
            .collect();
        let params = json!({
            "objectId": obiekt,
            "functionDeclaration": funkcja,
            "returnByValue": wartosc,
            "arguments": args
        });
        let wynik = self.cdp(sesja, "Runtime.callFunctionOn", params)?;
        if wynik.get("exceptionDetails").is_some_and(prawda) {
            return Err(Blad::nowy("js", "błąd odczytu strony"));
        }
        let result = wynik
            .get("result")
            .ok_or_else(|| Blad::nowy("js", "błąd odczytu strony"))?;
        if wartosc {
            Ok(result.get("value").cloned().unwrap_or(Value::Null))
        } else {
            Ok(result.clone())
        }
    }

    pub(crate) fn ramki_okna_wynik(&self, okno: &Okno) -> Wynik<Vec<Value>> {
        let odp = self.cdp(&okno.sesja, "Page.getFrameTree", json!({}))?;
        let drzewo = odp
            .get("frameTree")
            .ok_or_else(|| Blad::nowy("cdp", "brak drzewa ramek"))?;
        let root_id = drzewo
            .get("frame")
            .and_then(|f| f.get("id"))
            .and_then(Value::as_str)
            .ok_or_else(|| Blad::nowy("cdp", "brak identyfikatora ramki"))?;
        let mut wynik = Vec::new();
        let mut root = Map::new();
        root.insert("sesja".to_owned(), Value::String(okno.sesja.clone()));
        root.insert("ramka".to_owned(), Value::String(root_id.to_owned()));
        root.insert("rodzic".to_owned(), Value::Null);
        root.insert("korzen".to_owned(), Value::Bool(true));
        wynik.push(Value::Object(root));
        zbierz_ramki(drzewo, &okno.sesja, 0, &mut wynik)?;

        let mut oopif: Vec<(String, String)> = {
            let dane = okno.stan();
            dane.ramki
                .iter()
                .map(|(fid, sesja)| (fid.clone(), sesja.clone()))
                .collect()
        };
        let z_stanu: Vec<(String, String)> = {
            let stan = self.stan();
            let mut lista = Vec::new();
            for (sesja, wpis) in stan.sesje_ramek.iter() {
                if wpis.0 == okno.nr {
                    lista.push((wpis.1.clone(), sesja.clone()));
                }
            }
            lista
        };
        for (fid, sesja) in z_stanu {
            let mut znaleziony = false;
            for (f, s) in oopif.iter_mut() {
                if f.as_str() == fid.as_str() {
                    *s = sesja.clone();
                    znaleziony = true;
                    break;
                }
            }
            if !znaleziony {
                oopif.push((fid, sesja));
            }
        }
        for (fid, sesja) in oopif {
            if wynik.len() >= MAKS_RAMEK {
                break;
            }
            let istnieje = wynik
                .iter()
                .any(|r| r.get("ramka").and_then(Value::as_str) == Some(fid.as_str()));
            if !istnieje {
                let mut r = Map::new();
                r.insert("sesja".to_owned(), Value::String(sesja));
                r.insert("ramka".to_owned(), Value::String(fid));
                r.insert("rodzic".to_owned(), Value::Null);
                r.insert("korzen".to_owned(), Value::Bool(true));
                r.insert("oopif".to_owned(), Value::Bool(true));
                wynik.push(Value::Object(r));
            } else {
                for r in wynik.iter_mut() {
                    if r.get("ramka").and_then(Value::as_str) == Some(fid.as_str()) {
                        if let Some(obj) = r.as_object_mut() {
                            obj.insert("sesja".to_owned(), Value::String(sesja.clone()));
                            obj.insert("korzen".to_owned(), Value::Bool(true));
                            obj.insert("oopif".to_owned(), Value::Bool(true));
                        }
                    }
                }
            }
        }
        Ok(wynik)
    }

    pub(crate) fn ramki_okna(&self, okno: &Okno) -> Vec<Value> {
        self.ramki_okna_wynik(okno).unwrap_or_default()
    }

    /// DOMSnapshot sesji: backendNodeId -> {"bounds", "doc", "tag", "atr", "style", "zawartosc", "rodzic"};
    /// dokumenty z przewinięciem i `zaznaczone` (zaznaczone pola radio i checkbox).
    pub(crate) fn snapshot(&self, sesja: &str) -> Wynik<Value> {
        let s = self.cdp(
            sesja,
            "DOMSnapshot.captureSnapshot",
            json!({
                "computedStyles": [
                    "border-left-width",
                    "border-top-width",
                    "padding-left",
                    "padding-top",
                    "position"
                ],
                "includeDOMRects": true
            }),
        )?;
        let napisy: &[Value] = tablica(s.get("strings"));
        let napis_idx = |v: Option<&Value>| -> String {
            let Some(i) = v.and_then(Value::as_i64) else {
                return String::new();
            };
            if i < 0 || (i as usize) >= napisy.len() {
                return String::new();
            }
            match &napisy[i as usize] {
                Value::String(t) => t.clone(),
                other => jarvo_rdzen::fundament::json::tekst_pythona(other),
            }
        };
        let mut wezly: Map<String, Value> = Map::new();
        let mut dokumenty: Vec<Value> = Vec::new();
        let mut korzenie: Vec<Option<i64>> = Vec::new();
        let mut zaznaczone: Vec<i64> = Vec::new();
        let mut zaznaczone_set: HashSet<i64> = HashSet::new();
        for (di, d) in tablica(s.get("documents")).iter().enumerate() {
            let n = d.get("nodes");
            let backend = tablica(n.and_then(|v| v.get("backendNodeId")));
            let rodzice = tablica(n.and_then(|v| v.get("parentIndex")));
            korzenie.push(backend.first().and_then(Value::as_i64));
            if let Some(indexy) = n
                .and_then(|v| v.get("inputChecked"))
                .and_then(|v| v.get("index"))
                .and_then(Value::as_array)
            {
                for idx_val in indexy {
                    if let Some(i) = idx_val.as_i64() {
                        if i >= 0 && (i as usize) < backend.len() {
                            if let Some(bid) = backend[i as usize].as_i64() {
                                if zaznaczone_set.insert(bid) {
                                    zaznaczone.push(bid);
                                }
                            }
                        }
                    }
                }
            }
            let nazwy = tablica(n.and_then(|v| v.get("nodeName")));
            let atrybuty = tablica(n.and_then(|v| v.get("attributes")));
            let mut zawartosc: HashMap<i64, i64> = HashMap::new();
            if let Some(cdi) = n.and_then(|v| v.get("contentDocumentIndex")) {
                let indeksy = tablica(cdi.get("index"));
                let wartosci = tablica(cdi.get("value"));
                for (k, v) in indeksy.iter().zip(wartosci.iter()) {
                    if let (Some(k), Some(v)) = (k.as_i64(), v.as_i64()) {
                        zawartosc.insert(k, v);
                    }
                }
            }
            let mut granice: HashMap<i64, Value> = HashMap::new();
            let mut style: HashMap<i64, Vec<String>> = HashMap::new();
            if let Some(uklad) = d.get("layout").and_then(Value::as_object) {
                let node_index = tablica(uklad.get("nodeIndex"));
                let bounds = tablica(uklad.get("bounds"));
                let styles = tablica(uklad.get("styles"));
                for (li, ni_val) in node_index.iter().enumerate() {
                    let Some(ni) = ni_val.as_i64() else {
                        continue;
                    };
                    if granice.contains_key(&ni) {
                        continue;
                    }
                    if let Some(b) = bounds.get(li) {
                        granice.insert(ni, b.clone());
                    }
                    let st = styles
                        .get(li)
                        .and_then(Value::as_array)
                        .map(Vec::as_slice)
                        .unwrap_or(&[]);
                    let lista: Vec<String> = st.iter().map(|x| napis_idx(Some(x))).collect();
                    style.insert(ni, lista);
                }
            }
            let mut dok = Map::new();
            dok.insert("ramka".to_owned(), Value::String(napis_idx(d.get("frameId"))));
            dok.insert(
                "przewiniecie".to_owned(),
                Value::Array(vec![
                    liczba_albo_zero(d.get("scrollOffsetX")),
                    liczba_albo_zero(d.get("scrollOffsetY")),
                ]),
            );
            dok.insert(
                "url".to_owned(),
                Value::String(napis_idx(d.get("documentURL"))),
            );
            dokumenty.push(Value::Object(dok));
            for (ni, bid_val) in backend.iter().enumerate() {
                let Some(bid) = bid_val.as_i64() else {
                    continue;
                };
                let mut atr = Map::new();
                let lista = atrybuty
                    .get(ni)
                    .and_then(Value::as_array)
                    .map(Vec::as_slice)
                    .unwrap_or(&[]);
                let mut k = 0usize;
                while k + 1 < lista.len() {
                    let klucz = napis_idx(Some(&lista[k])).to_lowercase();
                    let wart = napis_idx(Some(&lista[k + 1]));
                    atr.insert(klucz, Value::String(wart));
                    k += 2;
                }
                let pi = rodzice.get(ni).and_then(Value::as_i64).unwrap_or(-1);
                let rodzic_val = if pi >= 0 && (pi as usize) < backend.len() {
                    backend[pi as usize].clone()
                } else {
                    Value::Null
                };
                let tag = if ni < nazwy.len() {
                    napis_idx(Some(&nazwy[ni])).to_lowercase()
                } else {
                    String::new()
                };
                let bounds_val = granice
                    .get(&(ni as i64))
                    .cloned()
                    .unwrap_or(Value::Null);
                let style_val = match style.get(&(ni as i64)) {
                    Some(lista) => Value::Array(
                        lista
                            .iter()
                            .map(|x| Value::String(x.clone()))
                            .collect(),
                    ),
                    None => Value::Null,
                };
                let zaw_val = zawartosc
                    .get(&(ni as i64))
                    .map(|j| Value::from(*j))
                    .unwrap_or(Value::Null);
                let mut w = Map::new();
                w.insert("doc".to_owned(), Value::from(di as i64));
                w.insert("tag".to_owned(), Value::String(tag));
                w.insert("atr".to_owned(), Value::Object(atr));
                w.insert("bounds".to_owned(), bounds_val);
                w.insert("style".to_owned(), style_val);
                w.insert("zawartosc".to_owned(), zaw_val);
                w.insert("rodzic".to_owned(), rodzic_val);
                wezly.insert(bid.to_string(), Value::Object(w));
            }
        }
        let pary: Vec<(i64, i64)> = wezly
            .iter()
            .filter_map(|(k, w)| {
                let bid = k.parse::<i64>().ok()?;
                let j = w.get("zawartosc").and_then(Value::as_i64)?;
                Some((bid, j))
            })
            .collect();
        for (bid, j) in pary {
            let idx = if j < 0 {
                korzenie.len() as i64 + j
            } else {
                j
            };
            if idx < 0 || (idx as usize) >= korzenie.len() {
                continue;
            }
            let Some(opt_root) = korzenie.get(idx as usize) else {
                continue;
            };
            let Some(root_bid) = *opt_root else {
                continue;
            };
            let root_key = root_bid.to_string();
            if !wezly.contains_key(root_key.as_str()) {
                continue;
            }
            if let Some(root) = wezly
                .get_mut(root_key.as_str())
                .and_then(Value::as_object_mut)
            {
                root.insert("rodzic".to_owned(), Value::from(bid));
            }
        }
        let mut wynik = Map::new();
        wynik.insert("wezly".to_owned(), Value::Object(wezly));
        wynik.insert("dokumenty".to_owned(), Value::Array(dokumenty));
        let zaznaczone_val: Vec<Value> = zaznaczone.into_iter().map(|x| Value::from(x)).collect();
        wynik.insert("zaznaczone".to_owned(), Value::Array(zaznaczone_val));
        Ok(Value::Object(wynik))
    }

    /// `(sesja, frameId)` -> (dx, dy) w oryginale; tutaj klucz mapy to frameId (unikalny w przeglądarce).
    pub(crate) fn przesuniecia(
        &self,
        okno: &Okno,
        ramki: &[Value],
        snapy: &HashMap<String, Value>,
    ) -> HashMap<String, (f64, f64)> {
        let mut kopie = ramki.to_vec();
        self.przesuniecia_wew(okno, &mut kopie, snapy)
    }

    pub(crate) fn przesuniecia_wew(
        &self,
        okno: &Okno,
        ramki: &mut [Value],
        snapy: &HashMap<String, Value>,
    ) -> HashMap<String, (f64, f64)> {
        let mut wynik: HashMap<String, (f64, f64)> = HashMap::new();
        let Some(glowny) = snapy.get(okno.sesja.as_str()) else {
            return wynik;
        };
        let dokumenty = tablica(glowny.get("dokumenty"));
        if let Some(d) = dokumenty.first() {
            let (sx, sy) = przewiniecie_xy(d.get("przewiniecie"));
            let ramka = pole_tekst(d, "ramka");
            wynik.insert(ramka, (-sx, -sy));
        }
        let wezly = glowny.get("wezly").and_then(Value::as_object);
        for _ in 0..4 {
            let Some(wezly) = wezly else {
                break;
            };
            for (_, w) in wezly.iter() {
                let Some(j_val) = w.get("zawartosc") else {
                    continue;
                };
                if j_val.is_null() {
                    continue;
                }
                let Some(j) = j_val.as_i64() else {
                    continue;
                };
                if j < 0 || (j as usize) >= dokumenty.len() {
                    continue;
                }
                let Some(doc_w) = w.get("doc").and_then(Value::as_i64) else {
                    continue;
                };
                if doc_w < 0 || (doc_w as usize) >= dokumenty.len() {
                    continue;
                }
                let rodzic = pole_tekst(&dokumenty[doc_w as usize], "ramka");
                let dziecko = pole_tekst(&dokumenty[j as usize], "ramka");
                if !wynik.contains_key(rodzic.as_str())
                    || wynik.contains_key(dziecko.as_str())
                    || !bounds_ok(w)
                {
                    continue;
                }
                let Some((px, py)) = wynik.get(rodzic.as_str()).copied() else {
                    continue;
                };
                let st = style_wartosci(w);
                let st0 = st.first().copied().unwrap_or(0.0);
                let st1 = st.get(1).copied().unwrap_or(0.0);
                let st2 = st.get(2).copied().unwrap_or(0.0);
                let st3 = st.get(3).copied().unwrap_or(0.0);
                let (sx, sy) = przewiniecie_xy(dokumenty[j as usize].get("przewiniecie"));
                let Some((bx, by, _, _)) = bounds_f64(w) else {
                    continue;
                };
                wynik.insert(
                    dziecko,
                    (px + bx + st0 + st2 - sx, py + by + st1 + st3 - sy),
                );
            }
        }
        for idx_r in 0..ramki.len() {
            let oopif = ramki[idx_r].get("oopif").is_some_and(prawda);
            let sesja_r = pole_tekst(&ramki[idx_r], "sesja");
            let ramka_r = pole_tekst(&ramki[idx_r], "ramka");
            if !oopif || !snapy.contains_key(sesja_r.as_str()) {
                continue;
            }
            for (sesja_rodzica, s) in snapy.iter() {
                if sesja_rodzica.as_str() == sesja_r.as_str() {
                    continue;
                }
                let wl = match self.cdp_czas(
                    sesja_rodzica.as_str(),
                    "DOM.getFrameOwner",
                    json!({"frameId": ramka_r.clone()}),
                    5.0,
                ) {
                    Ok(wl) => wl,
                    Err(_) => continue,
                };
                let backend_val = wl.get("backendNodeId").cloned().unwrap_or(Value::Null);
                let backend_id = backend_val.as_i64();
                if let Some(obj) = ramki[idx_r].as_object_mut() {
                    obj.insert(
                        "wlasciciel".to_owned(),
                        Value::Array(vec![
                            Value::String(sesja_rodzica.clone()),
                            backend_val,
                        ]),
                    );
                }
                let w = match backend_id {
                    Some(bid) => {
                        let klucz = bid.to_string();
                        s.get("wezly")
                            .and_then(Value::as_object)
                            .and_then(|m| m.get(klucz.as_str()))
                    }
                    None => None,
                };
                let Some(w) = w else {
                    continue;
                };
                if !bounds_ok(w) {
                    continue;
                }
                let Some(doc_w) = w.get("doc").and_then(Value::as_i64) else {
                    continue;
                };
                let dokumenty_s = tablica(s.get("dokumenty"));
                if doc_w < 0 || (doc_w as usize) >= dokumenty_s.len() {
                    continue;
                }
                let rodzic = pole_tekst(&dokumenty_s[doc_w as usize], "ramka");
                let Some((px, py)) = wynik.get(rodzic.as_str()).copied() else {
                    continue;
                };
                let st = style_wartosci(w);
                let st0 = st.first().copied().unwrap_or(0.0);
                let st1 = st.get(1).copied().unwrap_or(0.0);
                let st2 = st.get(2).copied().unwrap_or(0.0);
                let st3 = st.get(3).copied().unwrap_or(0.0);
                let dokumenty_dziecka = snapy
                    .get(sesja_r.as_str())
                    .map(|sd| tablica(sd.get("dokumenty")))
                    .unwrap_or(&[]);
                let (sx, sy) = dokumenty_dziecka
                    .first()
                    .map(|d0| przewiniecie_xy(d0.get("przewiniecie")))
                    .unwrap_or((0.0, 0.0));
                let ramka_d0 = dokumenty_dziecka
                    .first()
                    .and_then(|d0| d0.get("ramka"))
                    .and_then(Value::as_str)
                    .filter(|x| !x.is_empty())
                    .map(|x| x.to_owned())
                    .unwrap_or_else(|| ramka_r.clone());
                let Some((bx, by, _, _)) = bounds_f64(w) else {
                    continue;
                };
                wynik.insert(
                    ramka_d0,
                    (px + bx + st0 + st2 - sx, py + by + st1 + st3 - sy),
                );
                break;
            }
        }
        wynik
    }

    pub(crate) fn element_paska(&self, okno: &Okno) -> Value {
        let (pasek, url) = {
            let dane = okno.stan();
            (dane.pasek.clone(), dane.url.clone())
        };
        let wartosc = pasek.as_deref().unwrap_or(url.as_str());
        let maska = self.bez_hasla(wartosc);
        let mut el = Map::new();
        el.insert("element_index".to_owned(), Value::from(0_i64));
        el.insert("depth".to_owned(), Value::from(0_i64));
        el.insert("role".to_owned(), Value::String("entry".to_owned()));
        el.insert("label".to_owned(), Value::String(PASEK.to_owned()));
        el.insert("in_web_content".to_owned(), Value::Bool(false));
        el.insert("value".to_owned(), Value::String(obetnij(&maska, 200)));
        el.insert("element_token".to_owned(), Value::String(String::new()));
        if pasek.is_some() {
            el.insert(
                "states".to_owned(),
                Value::Array(vec![Value::String("focused".to_owned())]),
            );
        }
        Value::Object(el)
    }

    pub(crate) fn opis_paska(&self) -> Value {
        let mut p = Map::new();
        p.insert("rola".to_owned(), Value::String("tool bar".to_owned()));
        p.insert("nazwa".to_owned(), Value::String(String::new()));
        let przodkowie = Value::Array(vec![Value::Object(p)]);
        let mut atrybuty = Map::new();
        atrybuty.insert("tag".to_owned(), Value::String("input".to_owned()));
        atrybuty.insert(
            "text-input-type".to_owned(),
            Value::String("url".to_owned()),
        );
        let mut wynik = Map::new();
        wynik.insert("rola".to_owned(), Value::String("entry".to_owned()));
        wynik.insert("nazwa".to_owned(), Value::String(PASEK.to_owned()));
        wynik.insert("atrybuty".to_owned(), Value::Object(atrybuty));
        wynik.insert("zrodlo".to_owned(), Value::String("pasek".to_owned()));
        wynik.insert("przodkowie".to_owned(), przodkowie.clone());
        wynik.insert("sciezka_przodkow".to_owned(), przodkowie);
        wynik.insert("plik".to_owned(), Value::Bool(false));
        wynik.insert(
            "stany".to_owned(),
            Value::Array(vec![
                Value::String("editable".to_owned()),
                Value::String("single-line".to_owned()),
            ]),
        );
        wynik.insert("w_formularzu".to_owned(), Value::Bool(false));
        wynik.insert("formularz".to_owned(), Value::Array(Vec::new()));
        Value::Object(wynik)
    }
}
