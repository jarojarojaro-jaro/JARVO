use super::dom::{
    bez_numeru_karty, bounds_f64, bounds_ok, casefold, obetnij, pole_tekst, prawda, pusty_adres,
    rola_zasad, tablica, tekst_lub_pusty, wezel_snapshot, zaokraglij_py,
};
use super::*;

pub(crate) struct SurowyElement {
    pub(crate) el: Value,
    pub(crate) rodzic: Option<usize>,
    pub(crate) cel: (String, Option<i64>, Option<String>),
    pub(crate) nakladka: bool,
    pub(crate) prost: Option<(f64, f64, f64, f64)>,
}

pub(crate) struct OdczytElementow {
    pub(crate) elementy: Vec<Value>,
    pub(crate) mapa: Mapa,
    pub(crate) info: Value,
    pub(crate) niewczytane: HashSet<(String, i64)>,
}

struct Drzewo<'a> {
    wezly: &'a [Value],
    po: HashMap<String, usize>,
}

impl<'a> Drzewo<'a> {
    fn nowe(wezly: &'a [Value]) -> Self {
        let mut po = HashMap::new();
        for (i, n) in wezly.iter().enumerate() {
            if let Some(id) = n.get("nodeId").and_then(Value::as_str) {
                po.insert(id.to_owned(), i);
            }
        }
        Drzewo { wezly, po }
    }

    fn po_id(&self, id: &str) -> Option<&'a Value> {
        let i = *self.po.get(id)?;
        self.wezly.get(i)
    }

    fn korzen(&self) -> Option<&'a Value> {
        self.wezly
            .iter()
            .find(|n| n.get("parentId").map(|v| !prawda(v)).unwrap_or(true))
            .or_else(|| self.wezly.first())
    }
}

fn wezly_drzewa<'a>(drzewa: &'a HashMap<String, Vec<Value>>, ramka: &str) -> Option<&'a [Value]> {
    drzewa.get(ramka).map(|v| v.as_slice())
}

fn w_widoku(p: Option<(f64, f64, f64, f64)>, sz: f64, wy: f64) -> bool {
    match p {
        None => true,
        Some((x, y, w, h)) => {
            x + w >= 0.0 && x <= sz && y + h >= 0.0 && y <= wy
        }
    }
}

fn dodaj_stan(el: &mut Value, stan: &str) {
    let Some(obj) = el.as_object_mut() else {
        return;
    };
    if !obj.contains_key("states") {
        obj.insert("states".to_owned(), Value::Array(Vec::new()));
    }
    if let Some(Value::Array(stany)) = obj.get_mut("states") {
        stany.push(Value::String(stan.to_owned()));
    }
}

struct Budowa<'a> {
    st: &'a Sterownik,
    okno: &'a Okno,
    snapy: &'a HashMap<String, Value>,
    przes: &'a HashMap<String, (f64, f64)>,
    wlasciciele: &'a HashMap<(String, Option<i64>), String>,
    sesja_ramki: &'a HashMap<String, String>,
    puste: &'a HashSet<String>,
    glowna: String,
    surowe: Vec<SurowyElement>,
    odwiedzone_ramki: HashSet<String>,
    przyklejone: HashMap<(String, i64), bool>,
    nazwy_pol: HashMap<String, Vec<String>>,
    niewczytane: HashSet<(String, i64)>,
}

impl<'a> Budowa<'a> {
    fn prostokat(&self, sesja: &str, bid: Option<i64>) -> Option<(f64, f64, f64, f64)> {
        let w = wezel_snapshot(self.snapy, sesja, bid)?;
        if !bounds_ok(w) {
            return None;
        }
        let doc_idx = w.get("doc")?.as_i64()?;
        if doc_idx < 0 {
            return None;
        }
        let dokumenty = tablica(
            self.snapy
                .get(sesja)
                .and_then(|s| s.get("dokumenty")),
        );
        let d = dokumenty.get(doc_idx as usize)?;
        let ramka = d.get("ramka")?.as_str()?;
        let (dx, dy) = *self.przes.get(ramka)?;
        let (x, y, sz, wy) = bounds_f64(w)?;
        Some((x + dx, y + dy, sz, wy))
    }

    fn przyklejony(&mut self, sesja: &str, bid: Option<i64>) -> bool {
        let mut bid = bid;
        let mut droga: Vec<i64> = Vec::new();
        let mut wynik = false;
        while let Some(b) = bid {
            if droga.len() >= 512 {
                break;
            }
            if let Some(&w) = self.przyklejone.get(&(sesja.to_owned(), b)) {
                wynik = w;
                break;
            }
            let Some(w) = wezel_snapshot(self.snapy, sesja, Some(b)) else {
                break;
            };
            droga.push(b);
            let fixed = w
                .get("style")
                .and_then(Value::as_array)
                .and_then(|a| a.get(4))
                .and_then(Value::as_str)
                .is_some_and(|s| s == "fixed" || s == "sticky");
            if fixed {
                wynik = true;
                break;
            }
            bid = w.get("rodzic").and_then(Value::as_i64);
        }
        for b in droga {
            self.przyklejone.insert((sesja.to_owned(), b), wynik);
        }
        wynik
    }

    fn nazwa_pola(&mut self, ramka: &str, drzewo: &Drzewo<'_>, tekst: &str) -> bool {
        if !self.nazwy_pol.contains_key(ramka) {
            let mut lista = Vec::new();
            for n in drzewo.wezly {
                let ignored = n.get("ignored").map(prawda).unwrap_or(false);
                if ignored {
                    continue;
                }
                let rola_cdp = tekst_lub_pusty(n.get("role").and_then(|r| r.get("value")));
                let rola = rola_zasad(&rola_cdp, "");
                if !INTERAKTYWNE.contains(&rola.as_str()) {
                    continue;
                }
                let nazwa = napis(&tekst_lub_pusty(n.get("name").and_then(|r| r.get("value"))));
                lista.push(casefold(&nazwa));
            }
            self.nazwy_pol.insert(ramka.to_owned(), lista);
        }
        let szukany = casefold(tekst);
        self.nazwy_pol
            .get(ramka)
            .is_some_and(|lista| lista.iter().any(|n| n.contains(szukany.as_str())))
    }

    fn etykieta_zaznaczona(&self, sesja: &str, bid: Option<i64>) -> bool {
        let s = self.snapy.get(sesja);
        let wezly = s
            .and_then(|s| s.get("wezly"))
            .and_then(Value::as_object);
        let klucz_bid = bid.map(|b| b.to_string());
        let w = match wezly {
            Some(m) => match &klucz_bid {
                Some(k) => m.get(k.as_str()),
                None => None,
            },
            None => None,
        };
        let atr_w = w.and_then(|w| w.get("atr")).and_then(Value::as_object);
        let dla = atr_w.and_then(|m| m.get("for"));
        let doc_w = w.and_then(|w| w.get("doc"));
        let Some(zaznaczone) = s
            .and_then(|s| s.get("zaznaczone"))
            .and_then(Value::as_array)
        else {
            return false;
        };
        for z_val in zaznaczone {
            let Some(z) = z_val.as_i64() else {
                continue;
            };
            let klucz_z = z.to_string();
            let wz = wezly.and_then(|m| m.get(klucz_z.as_str()));
            if let Some(dla_val) = dla {
                if prawda(dla_val) {
                    let doc_wz = wz.and_then(|n| n.get("doc"));
                    let id_wz = wz
                        .and_then(|n| n.get("atr"))
                        .and_then(Value::as_object)
                        .and_then(|m| m.get("id"));
                    if doc_wz == doc_w && id_wz == Some(dla_val) {
                        return true;
                    }
                    continue;
                }
            }
            let mut p = wz
                .and_then(|n| n.get("rodzic"))
                .and_then(Value::as_i64);
            for _ in 0..64 {
                let Some(pv) = p else {
                    break;
                };
                if Some(pv) == bid {
                    return true;
                }
                let klucz_p = pv.to_string();
                p = wezly
                    .and_then(|m| m.get(klucz_p.as_str()))
                    .and_then(|n| n.get("rodzic"))
                    .and_then(Value::as_i64);
            }
        }
        false
    }

    fn tekst_dzieci(
        &self,
        wezel: &Value,
        drzewo: &Drzewo<'_>,
        sesja: &str,
        glebokosc: usize,
    ) -> String {
        let mut czesci: Vec<String> = Vec::new();
        for cid_val in tablica(wezel.get("childIds")) {
            let Some(cid) = cid_val.as_str() else {
                continue;
            };
            let Some(d) = drzewo.po_id(cid) else {
                continue;
            };
            let r = tekst_lub_pusty(d.get("role").and_then(|x| x.get("value"))).to_lowercase();
            if r == "statictext" {
                czesci.push(tekst_lub_pusty(d.get("name").and_then(|x| x.get("value"))));
            } else if glebokosc < 3 && POMIJANE.contains(&r.as_str()) && r != "labeltext" {
                let ignored = d.get("ignored").map(prawda).unwrap_or(false);
                let tag_label = if ignored {
                    let bid = d.get("backendDOMNodeId").and_then(Value::as_i64);
                    wezel_snapshot(self.snapy, sesja, bid)
                        .and_then(|w| w.get("tag"))
                        .and_then(Value::as_str)
                        == Some("label")
                } else {
                    false
                };
                if !(ignored && tag_label) {
                    czesci.push(self.tekst_dzieci(d, drzewo, sesja, glebokosc + 1));
                }
            }
        }
        czesci
            .into_iter()
            .filter(|c| !c.trim().is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[allow(clippy::too_many_arguments)]
    fn przejdz<'d>(
        &mut self,
        sesja: &str,
        ramka: &str,
        drzewa: &'d HashMap<String, Vec<Value>>,
        drzewo: &Drzewo<'d>,
        wezel: &'d Value,
        rodzic: Option<usize>,
        mut glebokosc: usize,
        rola_rodzica: &str,
        surowy_rodzic: &str,
        nakladka: bool,
    ) {
        if self.surowe.len() >= MAKS_PRZEJSCIE || glebokosc > 60 {
            return;
        }
        let r_cdp = tekst_lub_pusty(wezel.get("role").and_then(|r| r.get("value")));
        let r_low = r_cdp.to_lowercase();
        let bid = wezel.get("backendDOMNodeId").and_then(Value::as_i64);
        let w_snap = wezel_snapshot(self.snapy, sesja, bid);
        let typ = w_snap
            .and_then(|w| w.get("atr"))
            .and_then(Value::as_object)
            .and_then(|m| m.get("type"))
            .map(|v| tekst_lub_pusty(Some(v)).to_lowercase())
            .unwrap_or_default();
        let mut rola = rola_zasad(&r_cdp, &typ);
        let mut fid = self
            .wlasciciele
            .get(&(sesja.to_owned(), bid))
            .cloned();
        if rola == "document web" && rodzic.is_some() {
            rola = "document frame".to_owned();
        }
        let mut nazwa = napis(&tekst_lub_pusty(
            wezel.get("name").and_then(|n| n.get("value")),
        ));
        let mut wlasnosci: HashMap<String, Value> = HashMap::new();
        for p in tablica(wezel.get("properties")) {
            if let Some(nazwa_p) = p.get("name").and_then(Value::as_str) {
                let wartosc = p
                    .get("value")
                    .and_then(|v| v.get("value"))
                    .cloned()
                    .unwrap_or(Value::Null);
                wlasnosci.insert(nazwa_p.to_owned(), wartosc);
            }
        }
        let ignored = wezel.get("ignored").map(prawda).unwrap_or(false);
        let nakladka = nakladka
            || matches!(r_low.as_str(), "dialog" | "alertdialog")
            || wlasnosci
                .get("modal")
                .is_some_and(|v| matches!(v, Value::Bool(true)))
            || self.przyklejony(sesja, bid);
        let mut pominiety = ignored || POMIJANE.contains(&r_low.as_str());
        let mut etykieta = false;
        if r_low == "labeltext" && !ignored && nazwa.is_empty() {
            let tekst = napis(&self.tekst_dzieci(wezel, drzewo, sesja, 0));
            if !tekst.is_empty() && !self.nazwa_pola(ramka, drzewo, &tekst) {
                pominiety = false;
                nazwa = tekst;
                etykieta = true;
            }
        }
        if r_low == "statictext" {
            pominiety = INTERAKTYWNE.contains(&rola_rodzica)
                || TEKSTOWE.contains(&rola_rodzica)
                || nazwa.is_empty()
                || surowy_rodzic == "labeltext";
        }
        if !pominiety && nazwa.is_empty() && TEKSTOWE.contains(&rola.as_str()) {
            nazwa = napis(&self.tekst_dzieci(wezel, drzewo, sesja, 0));
            let ma_dzieci = wezel.get("childIds").map(prawda).unwrap_or(false);
            if nazwa.is_empty() && !ma_dzieci {
                pominiety = true;
            }
        }
        if !pominiety
            && !INTERAKTYWNE.contains(&rola.as_str())
            && !TEKSTOWE.contains(&rola.as_str())
            && !matches!(
                rola.as_str(),
                "document web"
                    | "document frame"
                    | "form"
                    | "dialog"
                    | "alert"
                    | "internal frame"
                    | "image"
                    | "table"
                    | "table row"
                    | "list"
                    | "menu"
                    | "menu bar"
                    | "page tab list"
                    | "tree"
                    | "landmark"
                    | "static"
                    | "panel"
                    | "tool bar"
            )
            && nazwa.is_empty()
        {
            pominiety = true;
        }
        let mut nr = rodzic;
        if !pominiety {
            let pozycja = self.surowe.len();
            nr = Some(pozycja);
            let label = {
                let bez_numeru = bez_numeru_karty(&nazwa);
                let bez_hasla = self.st.bez_hasla(&bez_numeru);
                obetnij(&bez_hasla, MAKS_NAPIS)
            };
            let mut el = Map::new();
            el.insert("element_index".to_owned(), Value::from(0_i64));
            el.insert("depth".to_owned(), Value::from(glebokosc as i64));
            el.insert("role".to_owned(), Value::String(rola.clone()));
            el.insert("label".to_owned(), Value::String(label));
            el.insert(
                "in_web_content".to_owned(),
                Value::Bool(rola != "document web" || rodzic.is_some()),
            );
            if let Some(r) = rodzic {
                el.insert("parent_index".to_owned(), Value::from(r as i64));
            }
            let prost = self.prostokat(sesja, bid);
            if rola == "internal frame" {
                let src = w_snap
                    .and_then(|w| w.get("atr"))
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("src"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let fid_ma_drzewo = fid
                    .as_ref()
                    .and_then(|f| drzewa.get(f.as_str()))
                    .is_some_and(|v| !v.is_empty());
                let fid_puste = fid
                    .as_ref()
                    .is_some_and(|f| self.puste.contains(f.as_str()));
                if !fid_ma_drzewo || (fid_puste && !pusty_adres(src)) {
                    if let Some(b) = bid {
                        self.niewczytane.insert((sesja.to_owned(), b));
                    }
                    fid = None;
                }
            } else if ramka != self.glowna.as_str()
                && INTERAKTYWNE.contains(&rola.as_str())
                && prost.is_none()
            {
                if let Some(b) = bid {
                    self.niewczytane.insert((sesja.to_owned(), b));
                }
            }
            if let Some((x, y, w, h)) = prost {
                let k = {
                    let dane = self.okno.stan();
                    dane.skala
                };
                let frame = json!({
                    "x": zaokraglij_py(x * k),
                    "y": zaokraglij_py(y * k),
                    "w": zaokraglij_py(w * k),
                    "h": zaokraglij_py(h * k)
                });
                el.insert("frame".to_owned(), frame);
            }
            let wartosc = wezel.get("value").and_then(|v| v.get("value"));
            if let Some(w) = wartosc {
                if !w.is_null()
                    && w.as_str() != Some("")
                    && rola != "password text"
                    && INTERAKTYWNE.contains(&rola.as_str())
                {
                    let tekst = jarvo_rdzen::fundament::json::tekst_pythona(w);
                    let maska = self.st.bez_karty(&tekst);
                    el.insert("value".to_owned(), Value::String(obetnij(&maska, 200)));
                }
            }
            let mut stany: Vec<Value> = Vec::new();
            for k in [
                "focused",
                "disabled",
                "required",
                "readonly",
                "expanded",
                "selected",
                "modal",
            ] {
                if wlasnosci
                    .get(k)
                    .is_some_and(|v| matches!(v, Value::Bool(true)))
                {
                    stany.push(Value::String(k.to_owned()));
                }
            }
            let checked = wlasnosci.get("checked").is_some_and(|v| match v {
                Value::Bool(b) => *b,
                Value::String(s) => s.as_str() == "true" || s.as_str() == "mixed",
                Value::Number(n) => n.as_f64() == Some(1.0),
                _ => false,
            });
            if checked || (etykieta && self.etykieta_zaznaczona(sesja, bid)) {
                stany.push(Value::String("checked".to_owned()));
            }
            if wlasnosci
                .get("multiline")
                .is_some_and(|v| matches!(v, Value::Bool(true)))
            {
                stany.push(Value::String("multi-line".to_owned()));
            }
            if !stany.is_empty() {
                el.insert("states".to_owned(), Value::Array(stany));
            }
            el.insert("element_token".to_owned(), Value::String(String::new()));
            self.surowe.push(SurowyElement {
                el: Value::Object(el),
                rodzic,
                cel: (sesja.to_owned(), bid, Some(ramka.to_owned())),
                nakladka,
                prost,
            });
            glebokosc += 1;
        }
        if let Some(fid_val) = fid {
            if !fid_val.is_empty() && !self.odwiedzone_ramki.contains(fid_val.as_str()) {
                if let Some(wezly_dziecka) = wezly_drzewa(drzewa, fid_val.as_str()) {
                    if !wezly_dziecka.is_empty() {
                        self.odwiedzone_ramki.insert(fid_val.clone());
                        let drzewo_dziecka = Drzewo::nowe(wezly_dziecka);
                        if let Some(korzen) = drzewo_dziecka.korzen() {
                            let sesja_dziecka = self
                                .sesja_ramki
                                .get(fid_val.as_str())
                                .cloned()
                                .unwrap_or_else(|| sesja.to_owned());
                            self.przejdz(
                                &sesja_dziecka,
                                fid_val.as_str(),
                                drzewa,
                                &drzewo_dziecka,
                                korzen,
                                nr,
                                glebokosc,
                                &rola,
                                "",
                                nakladka,
                            );
                        }
                        return;
                    }
                }
            }
        }
        for cid_val in tablica(wezel.get("childIds")) {
            let Some(cid) = cid_val.as_str() else {
                continue;
            };
            let Some(d) = drzewo.po_id(cid) else {
                continue;
            };
            let rola_dla_dzieci = if pominiety {
                rola_rodzica
            } else {
                rola.as_str()
            };
            self.przejdz(
                sesja,
                ramka,
                drzewa,
                drzewo,
                d,
                nr,
                glebokosc,
                rola_dla_dzieci,
                &r_low,
                nakladka,
            );
        }
    }
}

impl Sterownik {
    /// DOM i dostępność ramki mogą pochodzić z dwóch kolejnych dokumentów. Ponawiamy tylko niespójny odczyt.
    /// Ramka, która nie wczytała się mimo czekania (loading=lazy, zablokowana reklama), nie wstrzymuje
    /// następnych odczytów, dopóki się nie wczyta: zostaje oznaczona i bez celu (poprawka 28ae79c3).
    pub(crate) fn elementy(
        &self,
        okno: &Okno,
        zasloniete: bool,
    ) -> Wynik<(Vec<Value>, Mapa, Value)> {
        let koniec = czas() + 1.0;
        loop {
            let OdczytElementow {
                elementy,
                mapa,
                mut info,
                niewczytane,
            } = self.odczytaj_elementy(okno, zasloniete)?;
            let nowe = {
                let dane = okno.stan();
                niewczytane.iter().any(|x| !dane.niewczytane.contains(x))
            };
            if !nowe || czas() >= koniec {
                {
                    let mut dane = okno.stan();
                    dane.niewczytane = niewczytane.clone();
                }
                if let Some(obj) = info.as_object_mut() {
                    obj.insert("nowe_niewczytane".to_owned(), Value::Bool(nowe));
                }
                return Ok((elementy, mapa, info));
            }
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    pub(crate) fn odczytaj_elementy(
        &self,
        okno: &Okno,
        zasloniete: bool,
    ) -> Wynik<OdczytElementow> {
        let mut ramki = self.ramki_okna_wynik(okno)?;
        let mut snapy: HashMap<String, Value> = HashMap::new();
        for r in &ramki {
            let sesja = pole_tekst(r, "sesja");
            if snapy.contains_key(sesja.as_str()) {
                continue;
            }
            let snap = match self.snapshot(&sesja) {
                Ok(s) => s,
                Err(_) => json!({"wezly": {}, "dokumenty": []}),
            };
            snapy.insert(sesja, snap);
        }
        let przes = self.przesuniecia_wew(okno, &mut ramki, &snapy);
        let mut drzewa: HashMap<String, Vec<Value>> = HashMap::new();
        for r in &ramki {
            let sesja = pole_tekst(r, "sesja");
            let ramka = pole_tekst(r, "ramka");
            let korzen = r.get("korzen").map(prawda).unwrap_or(false);
            let params = if korzen {
                json!({})
            } else {
                json!({"frameId": ramka.clone()})
            };
            let nodes = match self.cdp(&sesja, "Accessibility.getFullAXTree", params) {
                Ok(v) => v
                    .get("nodes")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default(),
                Err(_) => Vec::new(),
            };
            drzewa.insert(ramka, nodes);
        }
        let mut sesja_ramki: HashMap<String, String> = HashMap::new();
        for r in &ramki {
            sesja_ramki.insert(pole_tekst(r, "ramka"), pole_tekst(r, "sesja"));
        }
        let mut wlasciciele: HashMap<(String, Option<i64>), String> = HashMap::new();
        for (sesja, s) in snapy.iter() {
            let dokumenty = tablica(s.get("dokumenty"));
            let Some(wezly) = s.get("wezly").and_then(Value::as_object) else {
                continue;
            };
            for (bid_str, w) in wezly {
                let Some(j) = w.get("zawartosc").and_then(Value::as_i64) else {
                    continue;
                };
                if j < 0 || (j as usize) >= dokumenty.len() {
                    continue;
                }
                let Some(bid) = bid_str.parse::<i64>().ok() else {
                    continue;
                };
                let fid = dokumenty[j as usize]
                    .get("ramka")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                wlasciciele.insert((sesja.clone(), Some(bid)), fid.to_owned());
            }
        }
        for r in &ramki {
            if let Some(wl) = r.get("wlasciciel").and_then(Value::as_array) {
                if wl.len() >= 2 {
                    if let Some(s) = wl[0].as_str() {
                        let bid = wl[1].as_i64();
                        let fid = r.get("ramka").and_then(Value::as_str).unwrap_or("");
                        wlasciciele.insert((s.to_owned(), bid), fid.to_owned());
                    }
                }
            }
        }
        let mut puste: HashSet<String> = HashSet::new();
        for s in snapy.values() {
            for d in tablica(s.get("dokumenty")) {
                let url = d.get("url").and_then(Value::as_str);
                if url.is_some_and(pusty_adres) {
                    if let Some(fid) = d.get("ramka").and_then(Value::as_str) {
                        puste.insert(fid.to_owned());
                    }
                }
            }
        }
        let mut sesja_wlasciciela: HashMap<String, (String, Option<i64>)> = HashMap::new();
        for (klucz, fid) in &wlasciciele {
            let (sesja_rodzica, wbid) = klucz;
            if let Some(sesja_fid) = sesja_ramki.get(fid.as_str()) {
                if sesja_fid.as_str() != sesja_rodzica.as_str() {
                    sesja_wlasciciela
                        .insert(sesja_fid.clone(), (sesja_rodzica.clone(), *wbid));
                }
            }
        }
        let glowna = ramki
            .first()
            .and_then(|r| r.get("ramka"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let mut budowa = Budowa {
            st: self,
            okno,
            snapy: &snapy,
            przes: &przes,
            wlasciciele: &wlasciciele,
            sesja_ramki: &sesja_ramki,
            puste: &puste,
            glowna: glowna.clone(),
            surowe: Vec::new(),
            odwiedzone_ramki: HashSet::new(),
            przyklejone: HashMap::new(),
            nazwy_pol: HashMap::new(),
            niewczytane: HashSet::new(),
        };
        let wezly_glowne = wezly_drzewa(&drzewa, glowna.as_str()).unwrap_or(&[]);
        if !wezly_glowne.is_empty() {
            let drzewo_glowne = Drzewo::nowe(wezly_glowne);
            if let Some(korzen) = drzewo_glowne.korzen() {
                budowa.odwiedzone_ramki.insert(glowna.clone());
                budowa.przejdz(
                    &okno.sesja,
                    glowna.as_str(),
                    &drzewa,
                    &drzewo_glowne,
                    korzen,
                    None,
                    0,
                    "",
                    "",
                    false,
                );
            }
        }
        let mut surowe = std::mem::take(&mut budowa.surowe);
        let niewczytane = std::mem::take(&mut budowa.niewczytane);
        drop(budowa);

        let mut kolejnosc: Vec<usize> = Vec::with_capacity(surowe.len());
        for (i, s) in surowe.iter().enumerate() {
            if s.nakladka {
                kolejnosc.push(i);
            }
        }
        for (i, s) in surowe.iter().enumerate() {
            if !s.nakladka {
                kolejnosc.push(i);
            }
        }
        let mut numer: Vec<usize> = vec![0; surowe.len()];
        for (n, &i) in kolejnosc.iter().enumerate() {
            numer[i] = n + 1;
        }
        for (i, s) in surowe.iter_mut().enumerate() {
            let rodzic = s.rodzic;
            if let Some(obj) = s.el.as_object_mut() {
                obj.insert(
                    "element_index".to_owned(),
                    Value::from(numer[i] as i64),
                );
                if let Some(p) = rodzic {
                    if let Some(&num) = numer.get(p) {
                        obj.insert("parent_index".to_owned(), Value::from(num as i64));
                    }
                }
            }
        }
        let (zmierzone, rozmiar) = {
            let dane = okno.stan();
            (dane.zmierzone, dane.rozmiar)
        };
        let (sz, wy) = if zmierzone {
            rozmiar
        } else {
            self.zmierz(okno)
        };
        let mut kandydaci: Vec<usize> = Vec::new();
        for (i, s) in surowe.iter().enumerate() {
            if s.nakladka || s.prost.is_none() || s.cel.1.is_none() {
                continue;
            }
            if !w_widoku(s.prost, sz, wy) {
                continue;
            }
            let rola = s.el.get("role").and_then(Value::as_str).unwrap_or("");
            if INTERAKTYWNE.contains(&rola)
                || TEKSTOWE.contains(&rola)
                || rola == "static"
                || rola == "image"
            {
                kandydaci.push(i);
            }
        }
        let pominiete = if zasloniete {
            self.zasloniete(
                okno,
                &snapy,
                &przes,
                &sesja_wlasciciela,
                &surowe,
                &kandydaci,
            )
        } else {
            HashSet::new()
        };
        let mut warstwy: Vec<usize> = Vec::new();
        let mut widok: Vec<usize> = Vec::new();
        let mut poza: Vec<usize> = Vec::new();
        for &i in &kolejnosc {
            if pominiete.contains(&i) {
                continue;
            }
            if !w_widoku(surowe[i].prost, sz, wy) {
                dodaj_stan(&mut surowe[i].el, "offscreen");
                poza.push(i);
            } else if surowe[i].nakladka {
                warstwy.push(i);
            } else {
                widok.push(i);
            }
        }
        let mut elementy: Vec<Value> =
            Vec::with_capacity(1 + warstwy.len() + widok.len() + poza.len());
        elementy.push(self.element_paska(okno));
        let mut mapa: Mapa = HashMap::new();
        mapa.insert(0, ("pasek".to_owned(), 0, None));
        for &i in warstwy.iter().chain(widok.iter()).chain(poza.iter()) {
            let s = &mut surowe[i];
            let mut cel = s.cel.clone();
            if !niewczytane.is_empty() {
                if let Some(bid) = cel.1 {
                    if niewczytane.contains(&(cel.0.clone(), bid)) {
                        dodaj_stan(&mut s.el, "unloaded");
                        cel.1 = None;
                    }
                }
            }
            let element_index = s
                .el
                .get("element_index")
                .and_then(Value::as_i64)
                .unwrap_or(0);
            elementy.push(s.el.clone());
            let (sesja_cel, bid_cel, ramka_cel) = cel;
            mapa.insert(
                element_index,
                (sesja_cel, bid_cel.unwrap_or(0), ramka_cel),
            );
        }
        let przewiniecie = snapy
            .get(okno.sesja.as_str())
            .and_then(|s| s.get("dokumenty"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .and_then(|d| d.get("przewiniecie"))
            .cloned()
            .unwrap_or_else(|| Value::Array(vec![Value::from(0_i64), Value::from(0_i64)]));
        let mut wszystkie: Vec<Value> = Vec::with_capacity(1 + kolejnosc.len());
        wszystkie.push(elementy[0].clone());
        for &i in &kolejnosc {
            wszystkie.push(surowe[i].el.clone());
        }
        let mut info_map = Map::new();
        info_map.insert("poza".to_owned(), Value::from(poza.len() as i64));
        info_map.insert(
            "zasloniete".to_owned(),
            Value::from(pominiete.len() as i64),
        );
        info_map.insert("przewiniecie".to_owned(), przewiniecie);
        info_map.insert("wszystkie".to_owned(), Value::Array(wszystkie));
        Ok(OdczytElementow {
            elementy,
            mapa,
            info: Value::Object(info_map),
            niewczytane,
        })
    }
}
