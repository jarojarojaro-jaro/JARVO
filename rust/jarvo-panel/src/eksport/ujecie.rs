//! Natywna logika `/edit/ujecie` z `jarvo skrypt projekt popraw-ujecie --bez-renderu --postep`: wczytanie projektu,
//! walidacja klipu, render `jarvo skrypt html_wideo` (program profilu Wideografa), podmiana źródła w `<film>-sciezki/`,
//! zapis projektu i wpis recenzji zmiany.

use crate::media::MAX_ZMIAN;
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

use jarvo_fundament::json::{dumps, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_wideo::edytor::project_path;
use serde_json::{Map, Value};

use super::edytor::normalize;
use super::util::{
    czas_teraz, float_py, fnum, int_py, losowy_hex, prawda, py_eq, py_g, py_round, py_strip, stem_py, str_py,
    sufiks_py, tekst_sciezki, with_name_py,
};

#[derive(Debug)]
pub struct Przygotowanie {
    pub cmd: Vec<String>,
    pub tmp: PathBuf,
    pub proj: Value,
    pub od: f64,
}

fn sciezki_dir(film: &Path) -> PathBuf {
    with_name_py(film, &format!("{}-sciezki", stem_py(film)))
}

fn float_req(v: Option<&Value>) -> Result<f64, String> {
    match v {
        Some(x) => float_py(x).ok_or_else(|| "float()".to_owned()),
        None => Err("float()".to_owned()),
    }
}

fn float_truthy(v: Option<&Value>) -> Result<Option<f64>, String> {
    match v {
        Some(x) if prawda(x) => float_py(x).map(Some).ok_or_else(|| "float()".to_owned()),
        _ => Ok(None),
    }
}

fn projekt_z_pliku(film: &Path) -> Option<Value> {
    let tekst = fs::read_to_string(project_path(film)).ok()?;
    let v: Value = serde_json::from_str(&tekst).ok()?;
    v.is_object().then_some(v)
}

fn zaladuj_projekt(film: &Path) -> Result<Value, String> {
    let pp = project_path(film);
    let tekst = fs::read_to_string(&pp).map_err(|e| e.to_string())?;
    let proj: Value = serde_json::from_str(&tekst).map_err(|e| e.to_string())?;
    if !proj.is_object() {
        return Err("projekt nie jest obiektem".to_owned());
    }
    Ok(proj)
}

fn klip_po_id(proj: &Value, id_: &str) -> Result<usize, String> {
    let Some(clips) = proj.get("clips").and_then(Value::as_array) else {
        return Err(format!("nie ma klipu o id {id_} (lista: jarvo skrypt projekt pokaz)"));
    };
    let Some(i) = clips.iter().position(|x| {
        x.as_object()
            .is_some_and(|obj| matches!(obj.get("id"), Some(Value::String(s)) if s == id_))
    }) else {
        return Err(format!("nie ma klipu o id {id_} (lista: jarvo skrypt projekt pokaz)"));
    };
    let c = clips.get(i).and_then(Value::as_object).unwrap();
    let kind_ok = matches!(c.get("kind"), Some(Value::String(s)) if s == "video");
    let speed = match c.get("speed") {
        Some(v) if prawda(v) => float_py(v).ok_or_else(|| "float()".to_owned())?,
        _ => 1.0,
    };
    if !kind_ok || speed != 1.0 {
        return Err(format!(
            "klip {id_}: podmienić da się ujęcie wideo w zwykłym tempie (speed 1)"
        ));
    }
    Ok(i)
}

fn shlex_split(s: &str) -> Result<Vec<String>, String> {
    let znaki: Vec<char> = s.chars().collect();
    let mut out: Vec<String> = Vec::new();
    let mut cur = String::new();
    let mut ma_arg = false;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if matches!(c, ' ' | '\t' | '\r' | '\n') {
            if ma_arg {
                out.push(std::mem::take(&mut cur));
                ma_arg = false;
            }
            i += 1;
            continue;
        }
        ma_arg = true;
        match c {
            '\'' => {
                i += 1;
                let mut zamkniete = false;
                while i < znaki.len() {
                    if znaki[i] == '\'' {
                        zamkniete = true;
                        i += 1;
                        break;
                    }
                    cur.push(znaki[i]);
                    i += 1;
                }
                if !zamkniete {
                    return Err("No closing quotation".to_owned());
                }
            }
            '"' => {
                i += 1;
                let mut zamkniete = false;
                while i < znaki.len() {
                    let d = znaki[i];
                    if d == '"' {
                        zamkniete = true;
                        i += 1;
                        break;
                    }
                    if d == '\\' {
                        i += 1;
                        if i >= znaki.len() {
                            return Err("No escaped character".to_owned());
                        }
                        let e = znaki[i];
                        if matches!(e, '"' | '\\' | '$' | '`') {
                            cur.push(e);
                        } else if e != '\n' {
                            cur.push('\\');
                            cur.push(e);
                        }
                        i += 1;
                    } else {
                        cur.push(d);
                        i += 1;
                    }
                }
                if !zamkniete {
                    return Err("No closing quotation".to_owned());
                }
            }
            '\\' => {
                i += 1;
                if i >= znaki.len() {
                    return Err("No escaped character".to_owned());
                }
                cur.push(znaki[i]);
                i += 1;
            }
            _ => {
                cur.push(c);
                i += 1;
            }
        }
    }
    if ma_arg {
        out.push(cur);
    }
    Ok(out)
}

fn shlex_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".to_owned();
    }
    let bezpieczne = s.chars().all(|c| c.is_ascii_alphanumeric() || "_@%+=:,./-".contains(c));
    if bezpieczne {
        return s.to_owned();
    }
    format!("'{}'", s.replace('\'', "'\"'\"'"))
}

fn zapisz_atomowo(cel: &Path, tekst: &str) -> Result<(), String> {
    let nazwa = jarvo_fundament::sciezka::nazwa_path(cel);
    let tmp = cel.with_file_name(format!(".{nazwa}.{}.{}.part", std::process::id(), losowy_hex(4)));
    let wynik = fs::write(&tmp, tekst.as_bytes())
        .map_err(|e| e.to_string())
        .and_then(|_| jarvo_wideo::edytor::zamien(&tmp, cel).map_err(|e| e.to_string()));
    if wynik.is_ok() {
        crate::media::ustaw_czas_proby(cel);
    }
    let _ = fs::remove_file(&tmp);
    wynik
}

fn wartosci_strony(strona: &Path) -> Option<Value> {
    let rodzic = strona.parent()?;
    let p = rodzic.join(super::anim::PARAMETRY);
    let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1).ok()?;
    let v: Value = serde_json::from_str(&tekst).ok()?;
    let obj = v.as_object()?;
    let pola = match obj.get("pola") {
        Some(v) if prawda(v) => v,
        _ => return None,
    };
    let arr = pola.as_array()?;
    let mut out = Map::new();
    for p in arr {
        let Some(p) = p.as_object() else {
            continue;
        };
        let Some(k) = p.get("klucz") else {
            continue;
        };
        if !prawda(k) {
            continue;
        }
        let klucz = match k {
            Value::String(s) => s.clone(),
            other => tekst_pythona(other),
        };
        let wart = p.get("wartosc").cloned().unwrap_or(Value::Null);
        out.insert(klucz, wart);
    }
    if out.is_empty() { None } else { Some(Value::Object(out)) }
}

fn zakres_el(k: &str, x: &Value, lay: &HashMap<String, (f64, f64)>) -> Option<(f64, f64)> {
    let obj = x.as_object()?;
    if k == "clips" {
        let id = match obj.get("id")? {
            Value::String(s) => s.clone(),
            other => tekst_pythona(other),
        };
        return lay.get(&id).copied();
    }
    let start = match obj.get("start") {
        Some(v) if prawda(v) => float_py(v)?,
        _ => 0.0,
    };
    let end = if obj.contains_key("end") {
        float_py(obj.get("end")?)?
    } else {
        let out = match obj.get("out") {
            Some(v) if prawda(v) => float_py(v)?,
            _ => 0.0,
        };
        let inp = match obj.get("in") {
            Some(v) if prawda(v) => float_py(v)?,
            _ => 0.0,
        };
        start + 0.0f64.max(out - inp)
    };
    Some((start, start.max(end)))
}

fn layout_mapa(p: &Value) -> HashMap<String, (f64, f64)> {
    let mut mapa = HashMap::new();
    let Some(clips) = p.get("clips").and_then(Value::as_array) else {
        return mapa;
    };
    let mut t = 0.0f64;
    for c in clips {
        let Some(obj) = c.as_object() else {
            continue;
        };
        let out = obj.get("out").and_then(float_py).unwrap_or(0.0);
        let inp = obj.get("in").and_then(float_py).unwrap_or(0.0);
        let speed = match obj.get("speed") {
            Some(v) if prawda(v) => float_py(v).unwrap_or(1.0),
            _ => 1.0,
        };
        let d = (out - inp) / speed;
        if let Some(id) = obj.get("id") {
            let key = match id {
                Value::String(s) => s.clone(),
                other => tekst_pythona(other),
            };
            mapa.insert(key, (t, t + d));
        }
        t += d;
    }
    mapa
}

fn lista_id(v: &Value) -> bool {
    let Some(a) = v.as_array() else {
        return false;
    };
    let mut ids: HashSet<&str> = HashSet::new();
    for x in a {
        let Some(obj) = x.as_object() else {
            return false;
        };
        let Some(Value::String(id)) = obj.get("id") else {
            return false;
        };
        if id.is_empty() || !ids.insert(id.as_str()) {
            return false;
        }
    }
    true
}

#[allow(clippy::too_many_arguments)]
fn fragment(
    k: &str,
    d0: &Map<String, Value>,
    d1: &Map<String, Value>,
    s: &str,
    lista: bool,
    przed: &mut Map<String, Value>,
    po: &mut Map<String, Value>,
) {
    let a = d0.get(s);
    let b = d1.get(s);
    let ma_klucz = d0.contains_key(s);
    let mb_klucz = d1.contains_key(s);
    let rowne = match (a, b) {
        (Some(x), Some(y)) => py_eq(x, y),
        (None, None) => true,
        _ => false,
    };
    if rowne && ma_klucz == mb_klucz {
        return;
    }
    let a_lista = match a {
        Some(x) if prawda(x) => x.clone(),
        _ => Value::Array(Vec::new()),
    };
    let b_lista = match b {
        Some(x) if prawda(x) => x.clone(),
        _ => Value::Array(Vec::new()),
    };
    if lista && lista_id(&a_lista) && lista_id(&b_lista) {
        let al = a_lista.as_array().unwrap();
        let bl = b_lista.as_array().unwrap();
        let mut ma: Vec<(String, Value)> = Vec::new();
        for x in al {
            if let Some(id) = x.get("id").and_then(Value::as_str) {
                ma.push((id.to_owned(), x.clone()));
            }
        }
        let mut mb: Vec<(String, Value)> = Vec::new();
        for x in bl {
            if let Some(id) = x.get("id").and_then(Value::as_str) {
                mb.push((id.to_owned(), x.clone()));
            }
        }
        let mut ids: Vec<String> = Vec::new();
        let mut widziane: HashSet<String> = HashSet::new();
        for (id, _) in ma.iter().chain(mb.iter()) {
            if !widziane.insert(id.clone()) {
                continue;
            }
            let a_val = ma.iter().find(|(x, _)| x.as_str() == id.as_str()).map(|(_, v)| v);
            let b_val = mb.iter().find(|(x, _)| x.as_str() == id.as_str()).map(|(_, v)| v);
            let rozne = match (a_val, b_val) {
                (Some(x), Some(y)) => !py_eq(x, y),
                _ => true,
            };
            if rozne {
                ids.push(id.clone());
            }
        }
        let mut el_przed = Map::new();
        let mut el_po = Map::new();
        for id in &ids {
            let av = ma
                .iter()
                .find(|(x, _)| x.as_str() == id.as_str())
                .map(|(_, v)| v.clone())
                .unwrap_or(Value::Null);
            let bv = mb
                .iter()
                .find(|(x, _)| x.as_str() == id.as_str())
                .map(|(_, v)| v.clone())
                .unwrap_or(Value::Null);
            el_przed.insert(id.clone(), av);
            el_po.insert(id.clone(), bv);
        }
        let ids_przed: Vec<Value> = ma.iter().map(|(x, _)| Value::String(x.clone())).collect();
        let ids_po: Vec<Value> = mb.iter().map(|(x, _)| Value::String(x.clone())).collect();
        let mut fp = Map::new();
        fp.insert("el".to_owned(), Value::Object(el_przed));
        fp.insert("ids".to_owned(), Value::Array(ids_przed));
        let mut fpo = Map::new();
        fpo.insert("el".to_owned(), Value::Object(el_po));
        fpo.insert("ids".to_owned(), Value::Array(ids_po));
        let wspolne_przed: Vec<&str> = ma
            .iter()
            .filter(|(x, _)| mb.iter().any(|(y, _)| y.as_str() == x.as_str()))
            .map(|(x, _)| x.as_str())
            .collect();
        let wspolne_po: Vec<&str> = mb
            .iter()
            .filter(|(x, _)| ma.iter().any(|(y, _)| y.as_str() == x.as_str()))
            .map(|(x, _)| x.as_str())
            .collect();
        if wspolne_przed != wspolne_po {
            fp.insert("przestaw".to_owned(), Value::Bool(true));
            fpo.insert("przestaw".to_owned(), Value::Bool(true));
            przed.insert(k.to_owned(), Value::Object(fp));
            po.insert(k.to_owned(), Value::Object(fpo));
        } else if !ids.is_empty() {
            przed.insert(k.to_owned(), Value::Object(fp));
            po.insert(k.to_owned(), Value::Object(fpo));
        }
    } else {
        let mut fp = Map::new();
        if ma_klucz {
            fp.insert("v".to_owned(), a.cloned().unwrap_or(Value::Null));
        } else {
            fp.insert("brak".to_owned(), Value::Bool(true));
        }
        let mut fpo = Map::new();
        if mb_klucz {
            fpo.insert("v".to_owned(), b.cloned().unwrap_or(Value::Null));
        } else {
            fpo.insert("brak".to_owned(), Value::Bool(true));
        }
        przed.insert(k.to_owned(), Value::Object(fp));
        po.insert(k.to_owned(), Value::Object(fpo));
    }
}

const RECENZJA_POMIN: [&str; 4] = ["rev", "zmienil", "notes", "version"];
const RECENZJA_LISTY: [&str; 3] = ["clips", "texts", "audio"];
const RECENZJA_SLOWNIKI: [&str; 1] = ["typo"];
fn zmiana_fragmenty(p0: &Map<String, Value>, p1: &Map<String, Value>) -> (Map<String, Value>, Map<String, Value>) {
    let mut przed = Map::new();
    let mut po = Map::new();
    let mut klucze: Vec<String> = Vec::new();
    for k in p0.keys().chain(p1.keys()) {
        if !RECENZJA_POMIN.contains(&k.as_str()) && !klucze.contains(k) {
            klucze.push(k.clone());
        }
    }
    klucze.sort();
    for k in klucze {
        if RECENZJA_SLOWNIKI.contains(&k.as_str())
            && let (Some(Value::Object(ma)), Some(Value::Object(mb))) = (p0.get(&k), p1.get(&k))
        {
            let mut pod: Vec<String> = Vec::new();
            for s in ma.keys().chain(mb.keys()) {
                if !pod.contains(s) {
                    pod.push(s.clone());
                }
            }
            pod.sort();
            for s in pod {
                fragment(&format!("{k}.{s}"), ma, mb, &s, true, &mut przed, &mut po);
            }
        } else {
            fragment(
                &k,
                p0,
                p1,
                &k,
                RECENZJA_LISTY.contains(&k.as_str()),
                &mut przed,
                &mut po,
            );
        }
    }
    (przed, po)
}

fn zmiana_zakres(p0: &Value, p1: &Value, przed: &Map<String, Value>, po: &Map<String, Value>) -> (f64, f64) {
    let l0 = layout_mapa(p0);
    let l1 = layout_mapa(p1);
    let mut span: Vec<f64> = Vec::new();
    for (k, frag) in przed {
        let Some(fd) = frag.as_object() else {
            continue;
        };
        if !fd.contains_key("el") {
            let dl = if l1.is_empty() {
                0.0
            } else {
                l1.values().map(|(_, e)| *e).fold(f64::NEG_INFINITY, f64::max)
            };
            return (0.0, py_round(dl, 3));
        }
        for (fr, ly) in [(Some(frag), &l0), (po.get(k), &l1)] {
            let Some(fr) = fr else {
                continue;
            };
            let Some(el) = fr.get("el").and_then(Value::as_object) else {
                continue;
            };
            for x in el.values() {
                if x.as_object().is_some()
                    && let Some((a, b)) = zakres_el(k, x, ly)
                {
                    span.push(a);
                    span.push(b);
                }
            }
        }
    }
    if span.is_empty() {
        (0.0, 0.0)
    } else {
        let min = span.iter().copied().fold(f64::INFINITY, f64::min);
        let max = span.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (py_round(min, 3), py_round(max, 3))
    }
}

fn zmiany_wczytaj(film: &Path) -> Vec<Value> {
    let p = with_name_py(film, &format!("{}.zmiany.json", stem_py(film)));
    let Ok(tekst) = fs::read_to_string(&p) else {
        return Vec::new();
    };
    let Ok(v) = serde_json::from_str::<Value>(&tekst) else {
        return Vec::new();
    };
    let Some(zmiany) = v
        .as_object()
        .and_then(|m| m.get("zmiany"))
        .filter(|x| prawda(x))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    zmiany
        .iter()
        .filter(|z| z.as_object().is_some_and(|m| m.get("id").is_some_and(prawda)))
        .cloned()
        .collect()
}

fn zmiany_zapisz(film: &Path, zmiany: &[Value]) -> Result<(), String> {
    let start = zmiany.len().saturating_sub(MAX_ZMIAN);
    let ostatnie = zmiany[start..].to_vec();
    let mut d = Map::new();
    d.insert("wersja".to_owned(), Value::from(1));
    d.insert("zmiany".to_owned(), Value::Array(ostatnie));
    let tekst = dumps(&Value::Object(d), false, false, Some(1));
    let p = with_name_py(film, &format!("{}.zmiany.json", stem_py(film)));
    zapisz_atomowo(&p, &tekst)
}

fn zmiana_dodaj(
    film: &Path,
    p0: &Value,
    p1: &Value,
    op: &str,
    powod: &str,
    kto: &str,
    polecenie: &str,
) -> Result<Option<Value>, String> {
    let p0_obj = p0.as_object().ok_or_else(|| "projekt".to_owned())?;
    let p1_obj = p1.as_object().ok_or_else(|| "projekt".to_owned())?;
    let (przed, po) = zmiana_fragmenty(p0_obj, p1_obj);
    if przed.is_empty() {
        return Ok(None);
    }
    let (od, do_) = zmiana_zakres(p0, p1, &przed, &po);
    let powod_tekst = system::py_split(powod).collect::<Vec<_>>().join(" ");
    let powod_tekst: String = powod_tekst.chars().take(400).collect();
    let powod_final = if powod_tekst.is_empty() {
        op.to_owned()
    } else {
        powod_tekst
    };
    let mut z = Map::new();
    z.insert("id".to_owned(), Value::String(format!("z{}", losowy_hex(5))));
    z.insert("op".to_owned(), Value::String(op.to_owned()));
    z.insert("powod".to_owned(), Value::String(powod_final));
    z.insert("od".to_owned(), fnum(od));
    z.insert("do".to_owned(), fnum(do_));
    z.insert("przed".to_owned(), Value::Object(przed));
    z.insert("po".to_owned(), Value::Object(po));
    z.insert("status".to_owned(), Value::String("czeka".to_owned()));
    z.insert("kto".to_owned(), Value::String(kto.to_owned()));
    z.insert("kiedy".to_owned(), fnum(czas_teraz()));
    if !polecenie.is_empty() {
        z.insert(
            "polecenie".to_owned(),
            Value::String(polecenie.chars().take(400).collect()),
        );
    }
    let z_val = Value::Object(z);
    let lock_path = with_name_py(film, &format!(".{}.zmiany.lock", stem_py(film)));
    let zamek = przenosne::Zamek::new(&lock_path, true);
    let mut przerwanie = || -> std::io::Result<()> { Ok(()) };
    let blokada = zamek.zajmij(&mut przerwanie).map_err(|e| e.to_string())?;
    let mut zmiany = zmiany_wczytaj(film);
    zmiany.push(z_val.clone());
    let wynik = zmiany_zapisz(film, &zmiany);
    drop(blokada);
    wynik?;
    Ok(Some(z_val))
}

fn ustaw_parametry(proj: &mut Value, cel: &Path, wart: Value) -> Result<(), String> {
    let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
    let zk = obj
        .entry("zKodu".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let zk_map = zk.as_object_mut().ok_or_else(|| "zKodu".to_owned())?;
    let par = zk_map
        .entry("parametry".to_owned())
        .or_insert_with(|| Value::Object(Map::new()));
    let par_map = par.as_object_mut().ok_or_else(|| "parametry".to_owned())?;
    par_map.insert(tekst_sciezki(cel), wart);
    Ok(())
}

fn wstaw_ujecie(
    film: &Path,
    proj: &mut Value,
    clip_idx: usize,
    clip_id: &str,
    plik: &Path,
    od_strony: Option<f64>,
) -> Result<PathBuf, String> {
    let c = proj
        .get("clips")
        .and_then(Value::as_array)
        .and_then(|a| a.get(clip_idx))
        .cloned()
        .ok_or_else(|| "klip".to_owned())?;
    let dl = py_round(float_req(c.get("out"))? - float_req(c.get("in"))?, 3);
    let clip_src = PathBuf::from(str_py(c.get("src")));
    let nowy = crate::media::probe(plik);
    let stary = crate::media::probe(&clip_src);
    if !nowy.get("ok").is_some_and(prawda) || !nowy.get("duration").is_some_and(prawda) {
        return Err(format!("nie mogę odczytać {}", tekst_sciezki(plik)));
    }
    let fps = match float_truthy(stary.get("fps"))? {
        Some(v) => v,
        None => float_truthy(nowy.get("fps"))?.unwrap_or(30.0),
    };
    if fps == 0.0 {
        return Err("float division by zero".to_owned());
    }
    let klatka = 1.0 / fps;
    let jest = float_req(nowy.get("duration"))?;
    if !(dl - klatka / 2.0 <= jest && jest <= dl + 2.0 * klatka + 0.02) {
        return Err(format!(
            "ujęcie {clip_id} trwa {dl:.3} s, a {} {jest:.3} s: zrób plik tej samej długości \
             (render tego zakresu strony: jarvo skrypt projekt popraw-ujecie); inną długość ujęcia ustawiasz \
             w edytorze albo `tnij`/`wytnij`, potem podmiana",
            jarvo_fundament::sciezka::nazwa_path(plik)
        ));
    }
    let rowne = |a: Option<&Value>, b: Option<&Value>| -> bool {
        match (a, b) {
            (Some(x), Some(y)) => py_eq(x, y),
            (None, None) => true,
            _ => false,
        }
    };
    if !rowne(nowy.get("w"), stary.get("w")) || !rowne(nowy.get("h"), stary.get("h")) {
        return Err(format!(
            "{} ma {}×{}, ujęcie {}×{}: ten sam rozmiar kadru (np. ten sam --preset i --rozmiar co pierwszy render)",
            jarvo_fundament::sciezka::nazwa_path(plik),
            str_py(nowy.get("w")),
            str_py(nowy.get("h")),
            str_py(stary.get("w")),
            str_py(stary.get("h"))
        ));
    }
    let kat = sciezki_dir(film);
    fs::create_dir_all(&kat).map_err(|e| e.to_string())?;
    let suffix = sufiks_py(plik).to_lowercase();
    let mut k = 1u64;
    let cel = loop {
        let cel = kat.join(format!("ujecie-{clip_id}-{k}{suffix}"));
        if !cel.exists() {
            break cel;
        }
        k += 1;
    };
    let ff = crate::media::tools().ffmpeg.unwrap_or_else(|| "ffmpeg".to_owned());
    let mut args: Vec<String> = vec![
        ff,
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(plik),
        "-map".to_owned(),
        "0:v:0".to_owned(),
        "-c:v".to_owned(),
        "copy".to_owned(),
        "-an".to_owned(),
    ];
    let cel_suf = sufiks_py(&cel).to_lowercase();
    if matches!(cel_suf.as_str(), ".mp4" | ".mov" | ".m4v") {
        args.push("-movflags".to_owned());
        args.push("+faststart".to_owned());
    }
    args.push(tekst_sciezki(&cel));
    let (code, _out, err) = super::proces::uruchom_capture(&args, None)?;
    if code != 0 {
        let err_tekst = String::from_utf8_lossy(&err);
        let s = py_strip(&err_tekst);
        let k = s.char_indices().rev().nth(299).map_or(s, |(od, _)| &s[od..]);
        return Err(format!("nie umiem skopiować ujęcia: {k}"));
    }
    {
        let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
        let zk = obj
            .entry("zKodu".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let zk_map = zk.as_object_mut().ok_or_else(|| "zKodu".to_owned())?;
        let uj = zk_map
            .entry("ujecia".to_owned())
            .or_insert_with(|| Value::Object(Map::new()));
        let uj_map = uj.as_object_mut().ok_or_else(|| "ujecia".to_owned())?;
        if let Some(od) = od_strony {
            uj_map.insert(tekst_sciezki(&cel), fnum(py_round(od, 3)));
        }
    }
    {
        let c_mut = proj
            .get_mut("clips")
            .and_then(Value::as_array_mut)
            .and_then(|a| a.get_mut(clip_idx))
            .and_then(Value::as_object_mut)
            .ok_or_else(|| "klip".to_owned())?;
        c_mut.insert("src".to_owned(), Value::String(tekst_sciezki(&cel)));
        c_mut.insert("in".to_owned(), fnum(0.0));
        c_mut.insert("out".to_owned(), fnum(py_round(dl.min(jest), 3)));
    }
    Ok(cel)
}

pub fn przygotuj(
    film: &Path,
    clip_id: &str,
    strona: &Path,
    home: &Path,
    plugin_dir: &Path,
) -> Result<Przygotowanie, String> {
    let proj = zaladuj_projekt(film)?;
    let idx = klip_po_id(&proj, clip_id)?;
    let (cmd, tmp, od) = {
        let c = proj
            .get("clips")
            .and_then(Value::as_array)
            .and_then(|a| a.get(idx))
            .ok_or_else(|| "klip".to_owned())?;
        let puste = Map::new();
        let zk = match proj.get("zKodu") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "zKodu".to_owned())?,
            _ => &puste,
        };
        let zs = match zk.get("strona") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "strona".to_owned())?,
            _ => &puste,
        };
        if !zs.get("plik").is_some_and(prawda) {
            return Err("podaj --strona anim.html (projekt nie zna strony: zbudowany bez z-kodu --strona)".to_owned());
        }
        let src_str = str_py(c.get("src"));
        let ujecia = match zk.get("ujecia") {
            Some(v) if prawda(v) => v.as_object().ok_or_else(|| "ujecia".to_owned())?,
            _ => &puste,
        };
        if !ujecia.contains_key(&src_str) {
            return Err(format!(
                "klip {clip_id}: jego obraz nie pochodzi ze strony animacji (np. klip dodany w edytorze)"
            ));
        }
        let strona = system::realpath(strona.as_os_str()).unwrap_or_else(|_| strona.to_path_buf());
        if !strona.is_file() {
            return Err(format!("nie ma strony: {}", tekst_sciezki(&strona)));
        }
        let preset = match zs.get("preset") {
            Some(Value::String(s)) if !s.is_empty() => s.clone(),
            _ => "jarvo".to_owned(),
        };
        let opcje = match zs.get("opcje") {
            Some(Value::String(s)) => s.clone(),
            _ => String::new(),
        };
        let html = shlex_split(&opcje)?;
        let clip_src = PathBuf::from(&src_str);
        let info = crate::media::probe(&clip_src);
        let fps_val = info
            .get("fps")
            .filter(|v| prawda(v))
            .and_then(float_py)
            .or_else(|| {
                proj.get("canvas")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("fps"))
                    .filter(|v| prawda(v))
                    .and_then(float_py)
            })
            .unwrap_or(30.0);
        let od_strony = match ujecia.get(&src_str) {
            Some(v) => float_py(v).ok_or_else(|| "float()".to_owned())?,
            None => 0.0,
        };
        let c_in = float_req(c.get("in"))?;
        let od = py_round(od_strony + c_in, 4);
        let c_out = float_req(c.get("out"))?;
        let dl = py_round(c_out - c_in + 1.0 / fps_val, 4);
        let kat = sciezki_dir(film);
        fs::create_dir_all(&kat).map_err(|e| e.to_string())?;
        let tmp = kat.join(format!(".render-{clip_id}.mp4"));
        let _ = (home, plugin_dir);
        let mut reszta = vec![
            std::ffi::OsString::from("wideo"),
            std::ffi::OsString::from(tekst_sciezki(&strona)),
            std::ffi::OsString::from("--preset"),
            std::ffi::OsString::from(preset),
            std::ffi::OsString::from("--od"),
            std::ffi::OsString::from(py_g(od)),
            std::ffi::OsString::from("--dlugosc"),
            std::ffi::OsString::from(py_g(dl)),
            std::ffi::OsString::from("--fps"),
            std::ffi::OsString::from(py_g(fps_val)),
            std::ffi::OsString::from("-o"),
            std::ffi::OsString::from(tekst_sciezki(&tmp)),
        ];
        reszta.extend(html.into_iter().map(std::ffi::OsString::from));
        let cmd: Vec<String> = crate::jarvo_bin::skrypt_argv("html_wideo", &reszta)
            .ok_or_else(|| "Brak jarvo skrypt html_wideo (profil Wideografa nie jest zainstalowany)".to_owned())?
            .into_iter()
            .map(|a| a.to_string_lossy().into_owned())
            .collect();
        (cmd, tmp, od)
    };
    Ok(Przygotowanie { cmd, tmp, proj, od })
}

/// Wstawia wyrenderowane ujęcie do projektu takiego, jaki leży na dysku po renderze: render trwa minuty i w tym
/// czasie projekt mógł zmienić edytor. `przed` to projekt, z którego zakresu powstał render.
pub fn po_renderze(film: &Path, clip_id: &str, strona: &Path, tmp: &Path, od: f64, przed: Value) -> Result<(), String> {
    let wynik = (|| {
        let mut proj = zaladuj_projekt(film)?;
        let idx = klip_po_id(&proj, clip_id)?;
        let (stary, nowy) = (&przed["clips"][klip_po_id(&przed, clip_id)?], &proj["clips"][idx]);
        if ["src", "in", "out"].iter().any(|k| !py_eq(&stary[*k], &nowy[*k])) {
            return Err(
                "Ujęcie zmieniło się w edytorze w czasie renderu, więc zostaje bez podmiany. Popraw je jeszcze raz. / \
                 The shot changed in the editor during the render, so it was not replaced. Try again."
                    .to_owned(),
            );
        }
        let cel = wstaw_ujecie(film, &mut proj, idx, clip_id, tmp, Some(od))?;
        Ok((proj, cel))
    })();
    let _ = fs::remove_file(tmp);
    let (mut proj, cel) = wynik?;
    let strona = system::realpath(strona.as_os_str()).unwrap_or_else(|_| strona.to_path_buf());
    if let Some(wart) = wartosci_strony(&strona)
        && prawda(&wart)
    {
        ustaw_parametry(&mut proj, &cel, wart)?;
    }
    let mut resolve = |raw: &str| -> Option<PathBuf> {
        let p = PathBuf::from(raw);
        if p.is_file() {
            Some(match system::realpath(p.as_os_str()) {
                Ok(r) => r,
                Err(_) => p,
            })
        } else {
            None
        }
    };
    if let Err(b) = normalize(&proj, &mut resolve) {
        return Err(format!(
            "projekt po podmianie nie przechodzi walidacji: {}",
            b.komunikat()
        ));
    }
    let p0 = projekt_z_pliku(film);
    {
        let obj = proj.as_object_mut().ok_or_else(|| "projekt".to_owned())?;
        let rev = obj.get("rev").and_then(int_py).unwrap_or(0) + 1;
        obj.insert("rev".to_owned(), Value::from(rev as i64));
        let mut zmienil = Map::new();
        zmienil.insert("kto".to_owned(), Value::String("jarvo-wideo".to_owned()));
        zmienil.insert("kiedy".to_owned(), fnum(czas_teraz()));
        obj.insert("zmienil".to_owned(), Value::Object(zmienil));
    }
    let tekst = dumps(&proj, false, false, Some(1));
    zapisz_atomowo(&project_path(film), &tekst)?;
    let p1 = projekt_z_pliku(film);
    if let (Some(p0), Some(p1)) = (p0, p1) {
        let argv = [
            "popraw-ujecie".to_owned(),
            tekst_sciezki(film),
            clip_id.to_owned(),
            "--bez-renderu".to_owned(),
            "--postep".to_owned(),
        ];
        let polecenie = format!(
            "jarvo skrypt projekt {}",
            argv.iter()
                .map(|x| shlex_quote(x.as_str()))
                .collect::<Vec<_>>()
                .join(" ")
        );
        let _ = zmiana_dodaj(film, &p0, &p1, "popraw-ujecie", &polecenie, "jarvo-wideo", &polecenie)?;
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn render_ujecia_nie_cofa_zmian_z_edytora() {
        let narzedzia = crate::media::tools();
        let (Some(ffmpeg), Some(_)) = (narzedzia.ffmpeg, narzedzia.ffprobe) else {
            eprintln!("pominięte: brak ffmpeg");
            return;
        };
        let t = tempfile::tempdir().unwrap();
        let film_ffmpeg = |nazwa: &str| {
            let p = t.path().join(nazwa);
            let ok = std::process::Command::new(&ffmpeg)
                .args([
                    "-nostdin",
                    "-v",
                    "error",
                    "-f",
                    "lavfi",
                    "-i",
                    "testsrc=s=64x64:r=10:d=2",
                ])
                .arg(&p)
                .status()
                .unwrap();
            assert!(ok.success());
            p
        };
        let (film, ujecie) = (film_ffmpeg("film.mp4"), film_ffmpeg("ujecie.mp4"));
        let zapisz = |teksty: Value, koniec: f64| {
            let projekt = json!({
                "rev": 3,
                "canvas": {"w": 64, "h": 64, "fps": 24},
                "clips": [{"id": "c1", "src": ujecie, "kind": "video", "in": 0, "out": koniec, "speed": 1}],
                "texts": teksty,
            });
            fs::write(project_path(&film), projekt.to_string()).unwrap();
        };
        zapisz(json!([]), 2.0);
        let przed = zaladuj_projekt(&film).unwrap();
        let strona = t.path().join("anim.html");

        // W czasie renderu właściciel dopisuje napis w edytorze.
        zapisz(json!([{"id": "t1", "text": "Nowy napis", "start": 0, "end": 1}]), 2.0);
        po_renderze(&film, "c1", &strona, &film_ffmpeg("render.mp4"), 0.0, przed.clone()).unwrap();
        let proj = zaladuj_projekt(&film).unwrap();
        assert_eq!(proj["texts"][0]["text"], "Nowy napis", "{proj}");
        assert!(str_py(proj["clips"][0].get("src")).contains("ujecie-c1-1"), "{proj}");
        assert_eq!(proj["rev"], 4);

        // Skrócony w tym czasie klip nie dostaje obrazu ze starego zakresu.
        zapisz(json!([]), 1.9);
        let render = film_ffmpeg("render.mp4");
        let blad = po_renderze(&film, "c1", &strona, &render, 0.0, przed).unwrap_err();
        assert!(
            blad.contains("czasie renderu") && blad.contains("during the render"),
            "{blad}"
        );
        assert_eq!(zaladuj_projekt(&film).unwrap()["clips"][0]["out"], 1.9);
        assert!(!render.exists());
    }
}
