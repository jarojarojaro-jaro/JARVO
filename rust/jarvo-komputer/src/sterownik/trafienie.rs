use super::*;

const BRAK_WEZLA: i64 = -1;

fn prawda(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64().map(|x| x != 0.0).unwrap_or(false),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn tekst_pythona(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(true) => "True".to_owned(),
        Value::Bool(false) => "False".to_owned(),
        Value::String(s) => s.clone(),
        Value::Number(n) => n.to_string(),
        Value::Array(_) | Value::Object(_) => v.to_string(),
    }
}

fn str_or_empty(v: Option<&Value>) -> String {
    match v {
        Some(v) if prawda(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn napis_z(v: Option<&Value>) -> String {
    napis(&str_or_empty(v))
}

fn rola_ax(n: &Value) -> String {
    str_or_empty(n.get("role").and_then(|r| r.get("value")))
}

fn pole<'a>(args: &'a Value, klucz: &str) -> Option<&'a Value> {
    args.get(klucz).filter(|v| !v.is_null())
}

fn rpartition(t: &str, sep: char) -> (String, String) {
    match t.rsplit_once(sep) {
        Some((a, b)) => (a.to_owned(), b.to_owned()),
        None => (String::new(), t.to_owned()),
    }
}

fn bez_podkreslen(t: &str) -> Option<String> {
    let chars: Vec<char> = t.chars().collect();
    if chars.is_empty() {
        return None;
    }
    let mut out = String::with_capacity(t.len());
    let mut poprzednia_cyfra = false;
    for (i, &c) in chars.iter().enumerate() {
        if c == '_' {
            if !poprzednia_cyfra
                || i + 1 >= chars.len()
                || !chars[i + 1].is_ascii_digit()
            {
                return None;
            }
            poprzednia_cyfra = false;
        } else {
            out.push(c);
            poprzednia_cyfra = c.is_ascii_digit();
        }
    }
    Some(out)
}

fn int_pythona(v: &Value) -> Option<Option<i64>> {
    match v {
        Value::Bool(b) => Some(Some(if *b { 1 } else { 0 })),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(Some(i))
            } else if let Some(u) = n.as_u64() {
                Some(i64::try_from(u).ok())
            } else if let Some(f) = n.as_f64() {
                if !f.is_finite() {
                    None
                } else {
                    let t = f.trunc();
                    if t >= -9223372036854775808.0 && t < 9223372036854775808.0 {
                        Some(Some(t as i64))
                    } else {
                        Some(None)
                    }
                }
            } else {
                None
            }
        }
        Value::String(s) => {
            let t = s.trim();
            let chars: Vec<char> = t.chars().collect();
            if chars.is_empty() {
                return None;
            }
            let mut out = String::with_capacity(t.len());
            let mut i = 0;
            if chars[0] == '+' || chars[0] == '-' {
                out.push(chars[0]);
                i = 1;
            }
            if i >= chars.len() {
                return None;
            }
            let mut poprz_cyfra = false;
            while i < chars.len() {
                let c = chars[i];
                if c.is_ascii_digit() {
                    out.push(c);
                    poprz_cyfra = true;
                } else if c == '_' {
                    if !poprz_cyfra
                        || i + 1 >= chars.len()
                        || !chars[i + 1].is_ascii_digit()
                    {
                        return None;
                    }
                    poprz_cyfra = false;
                } else {
                    return None;
                }
                i += 1;
            }
            if !poprz_cyfra {
                return None;
            }
            match out.parse::<i64>() {
                Ok(i) => Some(Some(i)),
                Err(e) => match e.kind() {
                    std::num::IntErrorKind::PosOverflow
                    | std::num::IntErrorKind::NegOverflow => Some(None),
                    _ => None,
                },
            }
        }
        _ => None,
    }
}

fn float_pythona(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => {
            let t = bez_podkreslen(s.trim())?;
            t.parse::<f64>().ok()
        }
        _ => None,
    }
}

fn zaokraglij(x: f64) -> i64 {
    x.round_ties_even() as i64
}

// Styk ma (f64, String, i64), a Python trzyma też frameId; dla tego wariantu
// pakujemy frameId do Stringa po \u{1f} (identyfikatory sesji go nie zawierają).
trait WpisTrafienia: Sized {
    fn z_celu(czas: f64, cel: &Cel) -> Self;
    fn czas(&self) -> f64;
    fn pasuje(&self, teraz: &Option<Cel>) -> bool;
}

impl WpisTrafienia for (f64, String, i64) {
    fn z_celu(czas: f64, cel: &Cel) -> Self {
        let mut sesja = cel.0.clone();
        if let Some(ramka) = cel.2.as_ref() {
            sesja.push('\u{1f}');
            sesja.push_str(ramka);
        }
        (czas, sesja, cel.1)
    }

    fn czas(&self) -> f64 {
        self.0
    }

    fn pasuje(&self, teraz: &Option<Cel>) -> bool {
        let Some(cel) = teraz.as_ref() else {
            return false;
        };
        let (sesja, ramka) = match self.1.split_once('\u{1f}') {
            Some((s, r)) => (s, Some(r)),
            None => (self.1.as_str(), None),
        };
        cel.0.as_str() == sesja && cel.1 == self.2 && cel.2.as_deref() == ramka
    }
}

impl WpisTrafienia for (f64, String, i64, Option<String>) {
    fn z_celu(czas: f64, cel: &Cel) -> Self {
        (czas, cel.0.clone(), cel.1, cel.2.clone())
    }

    fn czas(&self) -> f64 {
        self.0
    }

    fn pasuje(&self, teraz: &Option<Cel>) -> bool {
        match teraz.as_ref() {
            Some(cel) => {
                cel.0.as_str() == self.1.as_str()
                    && cel.1 == self.2
                    && cel.2.as_deref() == self.3.as_deref()
            }
            None => false,
        }
    }
}

fn zapisz_trafienie<T: WpisTrafienia>(
    mapa: &mut HashMap<(i64, i64), T>,
    klucz: (i64, i64),
    teraz: f64,
    cel: &Cel,
) {
    mapa.insert(klucz, T::z_celu(teraz, cel));
}

impl Sterownik {
    pub(crate) fn opis_w_punkcie(&self, nr: u64, x: f64, y: f64) -> Option<Value> {
        let okno = self.okno(nr)?;
        let (skala, ma_dialog) = {
            let dane = okno.stan();
            (
                dane.skala,
                dane.dialog.as_ref().map(prawda).unwrap_or(false),
            )
        };
        let cx = x / skala;
        let cy = y / skala;
        if ma_dialog {
            return None;
        }
        let cel = self.trafienie(&okno, cx, cy)?;
        let teraz = czas();
        {
            let mut dane = okno.stan();
            dane.trafienia
                .retain(|_, v| !(teraz - v.czas() > 10.0));
            zapisz_trafienie(
                &mut dane.trafienia,
                (zaokraglij(cx), zaokraglij(cy)),
                teraz,
                &cel,
            );
        }
        self.opis_wezla(&okno, &cel.0, cel.1, cel.2.as_deref())
    }

    pub(crate) fn punkt_celu(
        &self,
        okno: &Okno,
        args: &Value,
        nazwa: &str,
        przed: bool,
    ) -> Wynik<(f64, f64, Option<Cel>)> {
        let token = pole(args, "element_token");
        let token_prawda = token.map(prawda).unwrap_or(false);
        let (sid_tekst, indeks_wart) = if token_prawda {
            let t = tekst_pythona(token.unwrap());
            let (a, b) = rpartition(&t, ':');
            (a, Some(Value::String(b)))
        } else {
            let sid = pole(args, "snapshot_id");
            (str_or_empty(sid), pole(args, "element_index").cloned())
        };
        if token_prawda || indeks_wart.is_some() {
            let m = self.migawka(&sid_tekst).ok_or_else(|| {
                Blad::nowy(
                    "stale",
                    "elementu nie ma w żadnej migawce; zrób get_window_state",
                )
            })?;
            let indeks = match indeks_wart.as_ref().and_then(|v| int_pythona(v)) {
                Some(Some(i)) => i,
                Some(None) => {
                    return Err(Blad::nowy(
                        "stale",
                        "element z innego okna albo spoza migawki; zrób get_window_state",
                    ));
                }
                None => return Err(Blad::nowy("stale", "zły numer elementu")),
            };
            if m.nr != okno.nr {
                return Err(Blad::nowy(
                    "stale",
                    "element z innego okna albo spoza migawki; zrób get_window_state",
                ));
            }
            let Some(cel) = m.mapa.get(&indeks) else {
                return Err(Blad::nowy(
                    "stale",
                    "element z innego okna albo spoza migawki; zrób get_window_state",
                ));
            };
            let sesja = cel.0.clone();
            let bid = cel.1;
            let ramka = cel.2.clone();
            if sesja.as_str() == "dialog" {
                let ma_dialog = {
                    let dane = okno.stan();
                    dane.dialog.as_ref().map(prawda).unwrap_or(false)
                };
                if !ma_dialog {
                    return Err(Blad::nowy(
                        "stale",
                        "okna JavaScript już nie ma; zrób get_window_state",
                    ));
                }
                return Ok((
                    -1.0,
                    indeks as f64,
                    Some(("dialog".to_owned(), indeks, None)),
                ));
            }
            if sesja.as_str() == "pasek" {
                return Ok((
                    -1.0,
                    -1.0,
                    Some(("pasek".to_owned(), BRAK_WEZLA, None)),
                ));
            }
            if bid <= 0 {
                return Err(Blad::nowy("cel", "ten element nie ma węzła strony"));
            }
            if nazwa == "set_value" {
                return Ok((-1.0, -1.0, Some((sesja, bid, ramka))));
            }
            if przed {
                self.przed(okno);
            }
            let punkt = self.srodek(okno, sesja.as_str(), bid, ramka.as_deref())?;
            if przed {
                self.przewiniecie_stanu(okno);
            }
            return Ok((punkt.0, punkt.1, Some((sesja, bid, ramka))));
        }
        let x = pole(args, "x");
        let y = pole(args, "y");
        let (Some(xv), Some(yv)) = (x, y) else {
            return Err(Blad::nowy(
                "cel",
                format!("{nazwa} wymaga elementu (element_token) albo punktu (x, y)"),
            ));
        };
        let Some(xf) = float_pythona(xv) else {
            return Err(Blad::nowy("cel", "x i y muszą być liczbami"));
        };
        let Some(yf) = float_pythona(yv) else {
            return Err(Blad::nowy("cel", "x i y muszą być liczbami"));
        };
        let skala = {
            let dane = okno.stan();
            dane.skala
        };
        let cx = xf / skala;
        let cy = yf / skala;
        if przed {
            self.przed(okno);
        }
        let klucz = (zaokraglij(cx), zaokraglij(cy));
        let trafienie = {
            let mut dane = okno.stan();
            dane.trafienia.remove(&klucz)
        };
        if let Some(t) = trafienie {
            if czas() - t.czas() < 10.0 {
                let teraz = self.trafienie(okno, cx, cy);
                if !t.pasuje(&teraz) {
                    return Err(Blad::nowy(
                        "cel_zmieniony",
                        "w tym punkcie leży już inny element niż przy sprawdzeniu; zrób get_window_state",
                    ));
                }
            }
        }
        Ok((cx, cy, None))
    }

    pub(crate) fn srodek(
        &self,
        okno: &Okno,
        sesja: &str,
        bid: i64,
        ramka: Option<&str>,
    ) -> Wynik<(f64, f64)> {
        let cel: Cel = (sesja.to_owned(), bid, ramka.map(|s| s.to_owned()));
        let _ = self.cdp_czas(
            sesja,
            "DOM.scrollIntoViewIfNeeded",
            json!({"backendNodeId": bid}),
            5.0,
        );
        let (mut punkt, mut widoczny, mut zaslona) =
            self.punkt_elementu(okno, &cel, false)?;
        if punkt.is_none() && widoczny {
            let _ = (|| -> Wynik<Value> {
                let obiekt = self.obiekt(okno, sesja, bid, ramka)?;
                self.js(sesja, &obiekt, JS_NA_SRODEK, &[], true)
            })();
            let (p2, w2, z2) = self.punkt_elementu(okno, &cel, true)?;
            punkt = p2;
            widoczny = w2;
            zaslona = z2;
        }
        if let Some(p) = punkt {
            return Ok(p);
        }
        if !widoczny {
            return Err(Blad::nowy(
                "niewidoczny",
                "element jest poza widokiem albo nie ma wymiarów; przewiń stronę",
            ));
        }
        let opis = self.opis_zaslony(okno, zaslona.as_ref());
        let rola = opis.get("rola").and_then(Value::as_str).unwrap_or("");
        let napis_wart = opis.get("napis").and_then(Value::as_str).unwrap_or("");
        let mut kto = if !napis_wart.is_empty() {
            let bez = self.bez_hasla(napis_wart);
            let skrot: String = bez.chars().take(80).collect();
            format!(
                "{} „{}”",
                if rola.is_empty() { "element" } else { rola },
                skrot
            )
        } else if !rola.is_empty() {
            rola.to_owned()
        } else {
            "inny element".to_owned()
        };
        if let Some(idx) = opis.get("element_index").filter(|v| !v.is_null()) {
            let idx_tekst = match idx {
                Value::String(s) => s.clone(),
                _ => idx.to_string(),
            };
            kto.push_str(&format!(" (element {idx_tekst})"));
        }
        Err(Blad::nowy(
            "element_przesloniety",
            format!(
                "w miejscu tego elementu leży {kto}: baner, okienko albo nakładka strony; zamknij je albo zrób get_window_state"
            ),
        )
        .z(json!({"zasloniety_przez": opis})))
    }

    pub(crate) fn poczatek_ramki(&self, okno: &Okno, sesja: &str) -> Wynik<(f64, f64)> {
        let mut dx = 0.0;
        let mut dy = 0.0;
        let mut sesja = sesja.to_owned();
        for _ in 0..MAKS_RAMEK {
            if sesja.as_str() == okno.sesja.as_str() {
                return Ok((dx, dy));
            }
            let fid = {
                let dane = okno.stan();
                dane.ramki
                    .iter()
                    .find(|(_, s)| s.as_str() == sesja.as_str())
                    .map(|(fid, _)| fid.to_string())
            };
            let rodzic = self.rodzic(&sesja);
            let (Some(fid), Some(rodzic)) = (fid, rodzic) else {
                break;
            };
            let wl = match self.cdp_czas(
                rodzic.as_str(),
                "DOM.getFrameOwner",
                json!({"frameId": fid}),
                5.0,
            ) {
                Ok(v) => v,
                Err(_) => break,
            };
            let Some(backend) = wl.get("backendNodeId").and_then(Value::as_i64) else {
                break;
            };
            let pud = match self.cdp_czas(
                rodzic.as_str(),
                "DOM.getBoxModel",
                json!({"backendNodeId": backend}),
                5.0,
            ) {
                Ok(v) => v,
                Err(_) => break,
            };
            let Some(content) = pud.get("model").and_then(|m| m.get("content")) else {
                break;
            };
            let Some(arr) = content.as_array() else {
                break;
            };
            let (Some(px), Some(py)) = (
                arr.first().and_then(Value::as_f64),
                arr.get(1).and_then(Value::as_f64),
            ) else {
                break;
            };
            dx += px;
            dy += py;
            sesja = rodzic;
        }
        Err(Blad::nowy(
            "cel",
            "nie da się ustalić położenia ramki elementu",
        ))
    }

    pub(crate) fn punkt_elementu(
        &self,
        okno: &Okno,
        cel: &Cel,
        wiecej: bool,
    ) -> Wynik<(Option<(f64, f64)>, bool, Option<Cel>)> {
        let sesja = cel.0.as_str();
        let bid = cel.1;
        let ramka = cel.2.as_deref();
        let odp = match self.cdp(
            sesja,
            "DOM.getContentQuads",
            json!({"backendNodeId": bid}),
        ) {
            Ok(v) => v,
            Err(_) => {
                return Err(Blad::nowy(
                    "stale",
                    "element zniknął ze strony; zrób get_window_state",
                ));
            }
        };
        let (dx, dy) = self.poczatek_ramki(okno, sesja)?;
        let quady = odp
            .get("quads")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        let wynik = self.punkt_w_quadach(okno, cel, quady, dx, dy, wiecej);
        if wynik.1 {
            return Ok(wynik);
        }
        let drugi = (|| -> Option<Value> {
            let obiekt = self.obiekt(okno, sesja, bid, ramka).ok()?;
            let etykieta = self.js(sesja, &obiekt, JS_ETYKIETA, &[], false).ok()?;
            let oid = etykieta.get("objectId")?;
            if !prawda(oid) {
                return None;
            }
            let opis = self
                .cdp(sesja, "DOM.describeNode", json!({"objectId": oid}))
                .ok()?;
            let ebid = opis
                .get("node")?
                .get("backendNodeId")?
                .as_i64()?;
            self.cdp(
                sesja,
                "DOM.getContentQuads",
                json!({"backendNodeId": ebid}),
            )
            .ok()
        })();
        let Some(odp2) = drugi else {
            return Ok(wynik);
        };
        let quady2 = odp2
            .get("quads")
            .and_then(Value::as_array)
            .map(Vec::as_slice)
            .unwrap_or(&[]);
        Ok(self.punkt_w_quadach(okno, cel, quady2, dx, dy, wiecej))
    }

    pub(crate) fn punkt_w_quadach(
        &self,
        okno: &Okno,
        cel: &Cel,
        quady: &[Value],
        dx: f64,
        dy: f64,
        wiecej: bool,
    ) -> (Option<(f64, f64)>, bool, Option<Cel>) {
        let (sz, wy) = {
            let dane = okno.stan();
            dane.rozmiar
        };
        for q in quady {
            let Some(arr) = q.as_array() else {
                continue;
            };
            let liczba = |i: usize| arr.get(i).and_then(Value::as_f64);
            let (Some(q0), Some(q1), Some(q2), Some(q3), Some(q4), Some(q5), Some(q6), Some(q7)) = (
                liczba(0),
                liczba(1),
                liczba(2),
                liczba(3),
                liczba(4),
                liczba(5),
                liczba(6),
                liczba(7),
            ) else {
                continue;
            };
            let xs = [q0 + dx, q2 + dx, q4 + dx, q6 + dx];
            let ys = [q1 + dy, q3 + dy, q5 + dy, q7 + dy];
            let min_x = xs.iter().copied().fold(f64::INFINITY, f64::min);
            let max_x = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let min_y = ys.iter().copied().fold(f64::INFINITY, f64::min);
            let max_y = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
            let x0 = min_x.max(0.0);
            let x1 = max_x.min(sz - 1.0);
            let y0 = min_y.max(0.0);
            let y1 = max_y.min(wy - 1.0);
            if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
                continue;
            }
            let mut punkty: [(f64, f64); 5] = [(0.0, 0.0); 5];
            punkty[0] = ((x0 + x1) / 2.0, (y0 + y1) / 2.0);
            let mut ile = 1;
            if wiecej {
                for (i, (a, b)) in [
                    (0.25, 0.25),
                    (0.75, 0.25),
                    (0.25, 0.75),
                    (0.75, 0.75),
                ]
                .into_iter()
                .enumerate()
                {
                    punkty[i + 1] = (x0 + (x1 - x0) * a, y0 + (y1 - y0) * b);
                }
                ile = 5;
            }
            let mut zaslona: Option<Cel> = None;
            for (i, (x, y)) in punkty[..ile].iter().enumerate() {
                let trafienie = self.trafienie(okno, *x, *y);
                if let Some(t) = trafienie.as_ref() {
                    if self.zawiera(okno, cel, t, true) {
                        return (Some((*x, *y)), true, None);
                    }
                }
                if i == 0 {
                    zaslona = trafienie;
                }
            }
            return (None, true, zaslona);
        }
        (None, false, None)
    }

    pub(crate) fn opis_zaslony(&self, okno: &Okno, trafienie: Option<&Cel>) -> Value {
        let mut opis = Map::new();
        opis.insert("rola".to_owned(), Value::String(String::new()));
        opis.insert("napis".to_owned(), Value::String(String::new()));
        let Some(traf) = trafienie else {
            return Value::Object(opis);
        };
        let ts = traf.0.as_str();
        let tbid = traf.1;
        let tramka = traf.2.as_deref();
        let m = self.ostatnia_migawka(okno.nr);
        let mut w_migawce: HashMap<i64, i64> = HashMap::new();
        if let Some(m) = m.as_ref() {
            for (nr, c) in m.mapa.iter() {
                if c.0.as_str() == ts {
                    w_migawce.insert(c.1, *nr);
                }
            }
        }
        let ax = self.cdp_czas(
            ts,
            "Accessibility.getPartialAXTree",
            json!({"backendNodeId": tbid, "fetchRelatives": true}),
            5.0,
        );
        if let Ok(odp) = ax {
            let puste: Vec<Value> = Vec::new();
            let wezly: &[Value] = odp
                .get("nodes")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&puste);
            let mut po_id: HashMap<&str, &Value> = HashMap::new();
            for n in wezly {
                if let Some(id) = n.get("nodeId").and_then(Value::as_str) {
                    po_id.insert(id, n);
                }
            }
            let mut n = wezly
                .iter()
                .find(|n| n.get("backendDOMNodeId").and_then(Value::as_i64) == Some(tbid));
            for _ in 0..64 {
                let Some(node) = n else {
                    break;
                };
                let r = rola_ax(node).to_lowercase();
                if r == "rootwebarea" || r == "webarea" {
                    break;
                }
                let nr = node
                    .get("backendDOMNodeId")
                    .and_then(Value::as_i64)
                    .and_then(|b| w_migawce.get(&b).copied());
                if let Some(nr) = nr {
                    opis.insert("element_index".to_owned(), json!(nr));
                    let (rola, napis_wart) = match m.as_ref().and_then(|m| {
                        m.elementy.iter().find(|el| {
                            el.get("element_index").and_then(Value::as_i64) == Some(nr)
                        })
                    }) {
                        Some(el) => (
                            el.get("role")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                            el.get("label")
                                .and_then(Value::as_str)
                                .unwrap_or("")
                                .to_owned(),
                        ),
                        None => (String::new(), String::new()),
                    };
                    opis.insert("rola".to_owned(), Value::String(rola));
                    opis.insert("napis".to_owned(), Value::String(napis_wart));
                    break;
                }
                let rola_pusta = opis
                    .get("rola")
                    .and_then(Value::as_str)
                    .map(|s| s.is_empty())
                    .unwrap_or(true);
                let ignored = node.get("ignored").map(prawda).unwrap_or(false);
                if rola_pusta && !ignored && !POMIJANE.contains(&r.as_str()) {
                    opis.insert(
                        "rola".to_owned(),
                        Value::String(dom::rola_zasad(&r, "")),
                    );
                    opis.insert(
                        "napis".to_owned(),
                        Value::String(napis_z(node.get("name").and_then(|x| x.get("value")))),
                    );
                }
                n = node
                    .get("parentId")
                    .and_then(Value::as_str)
                    .and_then(|id| po_id.get(id).copied());
            }
        }
        let rola_pusta = opis
            .get("rola")
            .and_then(Value::as_str)
            .map(|s| s.is_empty())
            .unwrap_or(true);
        let napis_pusty = opis
            .get("napis")
            .and_then(Value::as_str)
            .map(|s| s.is_empty())
            .unwrap_or(true);
        if rola_pusta || napis_pusty {
            let dom = (|| -> Wynik<Value> {
                let obiekt = self.obiekt(okno, ts, tbid, tramka)?;
                self.js(ts, &obiekt, JS_ZASLONA, &[], true)
            })();
            if let Ok(dom) = dom {
                if rola_pusta {
                    opis.insert(
                        "rola".to_owned(),
                        Value::String(str_or_empty(dom.get("tag"))),
                    );
                }
                if napis_pusty {
                    let tekst = str_or_empty(dom.get("tekst"));
                    let bez = self.bez_hasla(&napis(&tekst));
                    let skrot: String = bez.chars().take(MAKS_NAPIS).collect();
                    opis.insert("napis".to_owned(), Value::String(skrot));
                }
            }
        }
        Value::Object(opis)
    }
}
