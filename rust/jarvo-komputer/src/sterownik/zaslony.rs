use super::dom::{przewiniecie_xy, zaokraglij_py};
use super::migawka::SurowyElement;
use super::*;

use std::fmt::Write as _;

fn przodkowie(wezly: Option<&Map<String, Value>>, bid: Option<i64>) -> HashSet<i64> {
    let mut wynik = HashSet::new();
    let mut b = bid;
    let mut klucz = String::new();
    while let Some(bv) = b {
        if wynik.contains(&bv) || wynik.len() >= 512 {
            break;
        }
        wynik.insert(bv);
        let Some(m) = wezly else {
            break;
        };
        klucz.clear();
        let _ = write!(klucz, "{bv}");
        b = m
            .get(klucz.as_str())
            .and_then(|w| w.get("rodzic"))
            .and_then(Value::as_i64);
    }
    wynik
}

fn etykieta_wyboru(
    wezly: Option<&Map<String, Value>>,
    bid: Option<i64>,
    pod: &HashSet<i64>,
    nad: &HashSet<i64>,
) -> bool {
    let mut klucz = String::new();
    let w = if let (Some(m), Some(b)) = (wezly, bid) {
        klucz.clear();
        let _ = write!(klucz, "{b}");
        m.get(klucz.as_str())
    } else {
        None
    };
    let tag = w.and_then(|w| w.get("tag")).and_then(Value::as_str);
    if tag != Some("input") {
        return false;
    }
    let atr = w.and_then(|w| w.get("atr")).and_then(Value::as_object);
    let typ_raw = atr
        .and_then(|m| m.get("type"))
        .map(|v| tekst_lub_pusty(Some(v)))
        .unwrap_or_default();
    let typ = typ_raw.to_lowercase();
    if typ != "radio" && typ != "checkbox" {
        return false;
    }
    let atr_id = atr.and_then(|m| m.get("id"));
    let atr_id_truthy = atr_id.is_some_and(prawda);
    let w_doc = w.and_then(|w| w.get("doc"));
    for &p in nad {
        klucz.clear();
        let _ = write!(klucz, "{p}");
        let e = wezly.and_then(|m| m.get(klucz.as_str()));
        let e_tag = e.and_then(|e| e.get("tag")).and_then(Value::as_str);
        if e_tag != Some("label") {
            continue;
        }
        if pod.contains(&p) {
            return true;
        }
        if atr_id_truthy {
            let e_doc = e.and_then(|e| e.get("doc"));
            let e_for = e
                .and_then(|e| e.get("atr"))
                .and_then(Value::as_object)
                .and_then(|m| m.get("for"));
            if e_doc == w_doc && e_for == atr_id {
                return true;
            }
        }
    }
    false
}

fn przykryty(wezly: Option<&Map<String, Value>>, bid: Option<i64>, tbid: Option<i64>) -> bool {
    let Some(tb) = tbid else {
        return false;
    };
    let Some(m) = wezly else {
        return false;
    };
    let klucz_t = tb.to_string();
    if !m.contains_key(klucz_t.as_str()) {
        return false;
    }
    let pod = przodkowie(Some(m), bid);
    let nad = przodkowie(Some(m), Some(tb));
    let bid_w_nad = bid.is_some_and(|b| nad.contains(&b));
    let tbid_w_pod = pod.contains(&tb);
    !bid_w_nad && !tbid_w_pod && !etykieta_wyboru(Some(m), bid, &pod, &nad)
}

fn trafiony(o: &jarvo_logika_komputera::komputer_cdp::Oczekiwanie) -> Option<i64> {
    let mut bez = || -> std::io::Result<()> { Ok(()) };
    o.wynik(5.0, &mut bez)
        .ok()
        .and_then(|v| v.get("backendNodeId").and_then(Value::as_i64))
}

impl Sterownik {
    /// Pozycje elementów, których środek widocznej części przykrywa inny element.
    #[allow(clippy::too_many_arguments)]
    pub(crate) fn zasloniete(
        &self,
        okno: &Okno,
        snapy: &HashMap<String, Value>,
        przes: &HashMap<String, (f64, f64)>,
        sesja_wlasciciela: &HashMap<String, (String, Option<i64>)>,
        surowe: &[SurowyElement],
        kandydaci: &[usize],
    ) -> HashSet<usize> {
        let (sz, wy) = {
            let dane = okno.stan();
            dane.rozmiar
        };
        let glowny = snapy.get(okno.sesja.as_str());
        let glowny_wezly = glowny.and_then(|s| s.get("wezly")).and_then(Value::as_object);
        let (sx, sy) = glowny
            .and_then(|s| s.get("dokumenty"))
            .and_then(Value::as_array)
            .and_then(|a| a.first())
            .map(|d| przewiniecie_xy(d.get("przewiniecie")))
            .unwrap_or((0.0, 0.0));
        let mut bez_przerwania = || -> std::io::Result<()> { Ok(()) };
        let mut pierwsze: Vec<(usize, f64, f64, jarvo_logika_komputera::komputer_cdp::Oczekiwanie)> = Vec::new();
        for &i in kandydaci {
            let Some((x, y, w, h)) = surowe[i].prost else {
                continue;
            };
            let x0 = x.max(0.0);
            let x1 = (x + w).min(sz - 1.0);
            let y0 = y.max(0.0);
            let y1 = (y + h).min(wy - 1.0);
            if x1 - x0 < 1.0 || y1 - y0 < 1.0 {
                continue;
            }
            let cx = (x0 + x1) / 2.0;
            let cy = (y0 + y1) / 2.0;
            let params = json!({
                "x": zaokraglij_py(cx + sx),
                "y": zaokraglij_py(cy + sy),
                "includeUserAgentShadowDOM": false,
                "ignorePointerEventsNone": false
            });
            match self.b.nadaj(
                "DOM.getNodeForLocation",
                params,
                Some(Value::String(okno.sesja.clone())),
                &mut bez_przerwania,
            ) {
                Ok(o) => pierwsze.push((i, cx, cy, o)),
                Err(_) => break,
            }
        }
        let mut drugie: Vec<(usize, Option<i64>, jarvo_logika_komputera::komputer_cdp::Oczekiwanie)> = Vec::new();
        let mut wynik: HashSet<usize> = HashSet::new();
        for (i, cx, cy, o) in &pierwsze {
            let tbid = trafiony(o);
            let cel = &surowe[*i].cel;
            let sesja = &cel.0;
            let bid = cel.1;
            if sesja.as_str() == okno.sesja.as_str() {
                if przykryty(glowny_wezly, bid, tbid) {
                    wynik.insert(*i);
                }
                continue;
            }
            let Some(wl) = sesja_wlasciciela.get(sesja.as_str()) else {
                continue;
            };
            let wl_sesja = &wl.0;
            let wl_bid = wl.1;
            if wl_sesja.as_str() != okno.sesja.as_str() {
                continue;
            }
            let Some(tb) = tbid else {
                continue;
            };
            if Some(tb) != wl_bid {
                if przykryty(glowny_wezly, wl_bid, tbid) {
                    wynik.insert(*i);
                }
                continue;
            }
            let w = if let Some(b) = bid {
                let klucz = b.to_string();
                snapy
                    .get(sesja.as_str())
                    .and_then(|s| s.get("wezly"))
                    .and_then(Value::as_object)
                    .and_then(|m| m.get(klucz.as_str()))
            } else {
                None
            };
            let d = w.and_then(|w| {
                let doc_idx = w.get("doc")?.as_i64()?;
                if doc_idx < 0 {
                    return None;
                }
                snapy
                    .get(sesja.as_str())?
                    .get("dokumenty")?
                    .as_array()?
                    .get(doc_idx as usize)
            });
            let dx_dy = d
                .and_then(|d| d.get("ramka"))
                .and_then(Value::as_str)
                .and_then(|r| przes.get(r))
                .copied();
            let Some((dx, dy)) = dx_dy else {
                continue;
            };
            let params = json!({
                "x": zaokraglij_py(*cx - dx),
                "y": zaokraglij_py(*cy - dy),
                "includeUserAgentShadowDOM": false,
                "ignorePointerEventsNone": false
            });
            match self.b.nadaj(
                "DOM.getNodeForLocation",
                params,
                Some(Value::String(sesja.clone())),
                &mut bez_przerwania,
            ) {
                Ok(o) => drugie.push((*i, bid, o)),
                Err(_) => continue,
            }
        }
        for (i, bid, o) in &drugie {
            let sesja = &surowe[*i].cel.0;
            let wezly = snapy
                .get(sesja.as_str())
                .and_then(|s| s.get("wezly"))
                .and_then(Value::as_object);
            if przykryty(wezly, *bid, trafiony(o)) {
                wynik.insert(*i);
            }
        }
        wynik
    }
}
