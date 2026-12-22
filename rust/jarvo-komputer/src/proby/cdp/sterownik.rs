//! Operacje sterownika CDP w próbie: prawdziwy Sterownik, prawdziwe okna i stan.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{json, Map, Value};

use super::most::BladProby;
use super::sciezki::SciezkiTestowe;
use super::sluchacz::SluchaczProby;
use super::Probe;
use crate::sterownik::{jako_i64_val, jako_nr, prawda, tekst_py, Blad, Cel, Okno, Sterownik};

pub(crate) struct SterownikProby {
    pub(crate) st: Arc<Sterownik>,
    pub(crate) b: Arc<crate::proces::Przegladarka>,
    pub(crate) sciezki: SciezkiTestowe,
    pub(crate) opoznienia: Arc<Mutex<Vec<(String, f64)>>>,
    pub(crate) pobrane: PathBuf,
    pub(crate) wysylane: PathBuf,
}

fn znajdz(probe: &Probe, msg: &Value) -> Result<Arc<SterownikProby>, BladProby> {
    let id = msg
        .get("id")
        .and_then(jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak id sterownika"))?;
    probe
        .sterowniki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma sterownika {id}")))
}

fn opcjonalna_sciezka(msg: &Value, klucz: &str) -> Option<PathBuf> {
    msg.get(klucz)
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from)
}

pub(crate) fn nowy(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let browser_id = msg
        .get("browser_id")
        .and_then(jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak browser_id"))?;
    let b = probe
        .przegladarki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&browser_id)
        .cloned()
        .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma przeglądarki {browser_id}")))?;
    let pobrane = msg
        .get("pobrane")
        .and_then(Value::as_str)
        .map(PathBuf::from)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak katalogu pobrane"))?;
    let wysylane = opcjonalna_sciezka(msg, "wysylane").unwrap_or_else(|| {
        pobrane
            .parent()
            .unwrap_or(pobrane.as_path())
            .join("wysylane")
    });
    let w_tle = msg.get("w_tle").map(prawda).unwrap_or(true);
    let marka = msg
        .get("marka")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let sejf_kart = opcjonalna_sciezka(msg, "sejf_kart");
    let sejf_hasel = opcjonalna_sciezka(msg, "sejf_hasel");
    let strona_testowa = opcjonalna_sciezka(msg, "strona_testowa");
    let id = probe.next_id();
    let sciezki = SciezkiTestowe::nowy(
        &probe.root,
        id,
        sejf_kart.as_deref(),
        sejf_hasel.as_deref(),
        strona_testowa.as_deref(),
    )?;
    let rdzen = b.p.rdzen();
    let st = Sterownik::nowy(
        rdzen,
        pobrane.clone(),
        w_tle,
        Some(sciezki.strona_testowa.clone()),
        Some(wysylane.clone()),
        marka,
        Some(sciezki.sejf_kart.clone()),
        Some(sciezki.sejf_hasel.clone()),
    );
    let wpis = SterownikProby {
        st,
        b: Arc::clone(&b.p),
        sciezki,
        opoznienia: Arc::new(Mutex::new(Vec::new())),
        pobrane,
        wysylane: wysylane.clone(),
    };
    probe
        .sterowniki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(wpis));
    Ok(json!({
        "id": id,
        "wysylane": wysylane.to_string_lossy().to_string(),
    }))
}

pub(crate) fn start(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let sluchacz = SluchaczProby::nowy(
        Arc::downgrade(&s.st),
        Arc::clone(&s.st.b),
        Arc::clone(&s.opoznienia),
    );
    let sluchacz: Arc<dyn jarvo_rdzen::komputer_cdp::Sluchacz> = Arc::new(sluchacz);
    s.st
        .b
        .sluchaj(sluchacz, &mut || Ok(()))
        .map_err(BladProby::z_cdp)?;
    s.st.start().map_err(|e| BladProby::z_bladu(&e))?;
    Ok(json!({"pid": s.st.pid()}))
}

pub(crate) fn ustaw_sciezke(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let pole = msg
        .get("pole")
        .and_then(Value::as_str)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak pola ścieżki"))?;
    let sciezka = opcjonalna_sciezka(msg, "sciezka");
    s.sciezki.ustaw(pole, sciezka.as_deref())?;
    Ok(Value::Null)
}

fn wywolaj_z_tokenem(
    probe: &Probe,
    st: &Sterownik,
    nazwa: &str,
    args: &Value,
    konfig: &mut Value,
    wl: Option<&str>,
    token: Option<String>,
) -> Value {
    if let Some(tok) = token {
        let most = Arc::clone(&probe.most);
        let mut wykonaj = move |nazwa: &str, args: Value| -> Value {
            match most.pytanie(
                "wykonaj",
                json!({"token": &tok, "nazwa": nazwa, "args": args}),
            ) {
                Ok(v) => v,
                Err(e) => crate::sterownik::blad("wykonaj", e.tekst, json!({})),
            }
        };
        st.wywolaj(
            nazwa,
            args,
            konfig,
            Some(&mut wykonaj as &mut dyn FnMut(&str, Value) -> Value),
            wl,
        )
    } else {
        st.wywolaj(nazwa, args, konfig, None, wl)
    }
}

pub(crate) fn wywolaj(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nazwa = msg
        .get("nazwa")
        .and_then(Value::as_str)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak nazwy narzędzia"))?;
    let args = msg.get("args").cloned().unwrap_or_else(|| json!({}));
    let mut konfig = msg.get("konfig").cloned().unwrap_or_else(|| json!({}));
    let wl = msg.get("wl").and_then(Value::as_str);
    let token = msg
        .get("token")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let bez_maski = msg.get("bez_maski").map(prawda).unwrap_or(false);
    let mut wynik = wywolaj_z_tokenem(probe, &s.st, nazwa, &args, &mut konfig, wl, token);
    if nazwa == "get_window_state" && bez_maski {
        unmask_snapshot(&s.st, &mut wynik);
    }
    Ok(wynik)
}

pub(crate) fn obsluz_mcp(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wiadomosc = msg
        .get("msg")
        .cloned()
        .ok_or_else(|| BladProby::nowy("ValueError", "brak wiadomości MCP"))?;
    let mut konfig = msg.get("konfig").cloned().unwrap_or_else(|| json!({}));
    let wl = msg.get("wl").and_then(Value::as_str);
    let token = msg
        .get("token")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let wynik = if let Some(tok) = token {
        let most = Arc::clone(&probe.most);
        let mut wykonaj = move |nazwa: &str, args: Value| -> Value {
            match most.pytanie(
                "wykonaj",
                json!({"token": &tok, "nazwa": nazwa, "args": args}),
            ) {
                Ok(v) => v,
                Err(e) => crate::sterownik::blad("wykonaj", e.tekst, json!({})),
            }
        };
        s.st.obsluz_mcp(
            &wiadomosc,
            &mut konfig,
            Some(&mut wykonaj as &mut dyn FnMut(&str, Value) -> Value),
            wl,
        )
    } else {
        s.st.obsluz_mcp(&wiadomosc, &mut konfig, None, wl)
    };
    Ok(wynik.unwrap_or(Value::Null))
}

fn okno_json(okno: &Okno) -> Value {
    let d = okno.stan();
    let ramki: Map<String, Value> = d
        .ramki
        .iter()
        .map(|(k, v)| (k.clone(), Value::String(v.clone())))
        .collect();
    json!({
        "nr": okno.nr,
        "target_id": okno.target_id,
        "sesja": okno.sesja,
        "tytul": d.tytul,
        "url": d.url,
        "dialog": d.dialog,
        "gmail_3ds": d.gmail_3ds,
        "wybor_pliku": d.wybor_pliku,
        "wybor_wlasciciela": d.wybor_wlasciciela,
        "pasek": d.pasek,
        "ramki": Value::Object(ramki),
        "skala": d.skala,
        "rozmiar": [d.rozmiar.0, d.rozmiar.1],
        "zmierzone": d.zmierzone,
        "gotowe": d.gotowe,
        "wlasciciel": d.wlasciciel,
        "byly": d.byly,
        "zwolniona": d.zwolniona,
        "laduje": d.laduje,
    })
}

pub(crate) fn okno_info(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg
        .get("nr")
        .and_then(jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak numeru okna"))?;
    Ok(match s.st.okno(nr) {
        Some(okno) => okno_json(&okno),
        None => Value::Null,
    })
}

pub(crate) fn okna_info(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(Value::Array(
        s.st.okna().iter().map(okno_json).collect(),
    ))
}

pub(crate) fn statystyki(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let stan = s.st.stan();
    Ok(stan.statystyki.clone())
}

pub(crate) fn pid(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(match s.st.pid() {
        Some(pid) => json!(pid),
        None => Value::Null,
    })
}

pub(crate) fn po_celu(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let stan = s.st.stan();
    let mut m = Map::new();
    for (k, v) in &stan.po_celu {
        m.insert(k.clone(), json!(v));
    }
    Ok(Value::Object(m))
}

pub(crate) fn podglad_stan(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(crate::sterownik::zamek(&s.st.podglad).clone())
}

pub(crate) fn wzorce_fetch(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(s.st.wzorce_fetch())
}

pub(crate) fn podglad(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let po = msg.get("po").and_then(jako_nr);
    let czekaj = msg.get("czekaj").and_then(Value::as_f64).unwrap_or(1.0);
    let jakosc = msg.get("jakosc").and_then(jako_i64_val);
    let maks = msg.get("maks").and_then(jako_i64_val);
    let klatki = msg.get("klatki").and_then(jako_i64_val);
    s.st.podglad(po, czekaj, jakosc, maks, klatki)
        .map_err(|e| BladProby::z_bladu(&e))
}

pub(crate) fn wejscie_wlasciciela(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let z = msg.get("z").cloned().unwrap_or_else(|| json!({}));
    s.st
        .wejscie_wlasciciela(&z)
        .map_err(|e| BladProby::z_bladu(&e))
}

pub(crate) fn zatrzymaj_podglad(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    s.st.zatrzymaj_podglad();
    Ok(Value::Null)
}

pub(crate) fn podglad_wlaczony(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(Value::Bool(s.st.podglad_wlaczony()))
}

pub(crate) fn zaparkuj(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(json!(s.st.zaparkuj()))
}

pub(crate) fn wlasciciel_przy_oknie(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    Ok(Value::Bool(s.st.wlasciciel_przy_oknie()))
}

pub(crate) fn opis_elementu(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let sid = msg.get("sid").and_then(Value::as_str).unwrap_or("");
    let indeks = msg.get("indeks").and_then(jako_i64_val);
    Ok(match indeks {
        Some(i) => s.st.opis_elementu(sid, i).unwrap_or(Value::Null),
        None => Value::Null,
    })
}

pub(crate) fn opis_w_punkcie(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let x = msg.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let y = msg.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    Ok(s.st.opis_w_punkcie(nr, x, y).unwrap_or(Value::Null))
}

pub(crate) fn opis_wezla(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let sesja = msg.get("sesja").and_then(Value::as_str).unwrap_or("");
    let bid = msg.get("bid").and_then(jako_i64_val).unwrap_or(0);
    let ramka = msg.get("ramka").and_then(Value::as_str);
    let Some(okno) = s.st.okno(nr) else {
        return Ok(Value::Null);
    };
    Ok(s.st.opis_wezla(&okno, sesja, bid, ramka).unwrap_or(Value::Null))
}

pub(crate) fn fokus(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    Ok(s.st.fokus(nr))
}

pub(crate) fn jest_wzorzec(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let wzorzec = msg.get("wzorzec").and_then(Value::as_str).unwrap_or("");
    Ok(Value::Bool(s.st.jest_wzorzec(nr, wzorzec)))
}

pub(crate) fn aktywne_okno(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wl = msg.get("wl").and_then(Value::as_str);
    Ok(match s.st.aktywne_okno(wl) {
        Some(nr) => json!(nr),
        None => Value::Null,
    })
}

pub(crate) fn nalezy(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let wl = msg.get("wl").and_then(Value::as_str).unwrap_or("");
    Ok(Value::Bool(s.st.nalezy(nr, wl)))
}

pub(crate) fn okno_dla(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wl = msg
        .get("wl")
        .and_then(Value::as_str)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak wl"))?;
    s.st.okno_dla(wl)
        .map(|nr| json!(nr))
        .map_err(|e| BladProby::z_bladu(&e))
}

pub(crate) fn zwolnij_okna(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wl = msg.get("wl").and_then(Value::as_str).unwrap_or("");
    s.st.zwolnij_okna(wl);
    Ok(Value::Null)
}

pub(crate) fn haslo_z_sejfu(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let domena = msg.get("domena").and_then(Value::as_str).unwrap_or("");
    let login_val = msg.get("login").cloned().unwrap_or(Value::Null);
    let login = if login_val.is_null() {
        None
    } else {
        Some(&login_val)
    };
    let dlugosc = msg
        .get("dlugosc")
        .and_then(jako_i64_val)
        .and_then(|v| usize::try_from(v).ok())
        .unwrap_or(20);
    let grupy_owned: Vec<String> = match msg.get("grupy") {
        Some(Value::Array(a)) if !a.is_empty() => a
            .iter()
            .filter_map(|v| v.as_str().map(str::to_owned))
            .collect(),
        _ => crate::sterownik::ZNAKI_HASLA
            .iter()
            .map(|s| (*s).to_owned())
            .collect(),
    };
    let grupy: Vec<&str> = grupy_owned.iter().map(String::as_str).collect();
    let (haslo, nowe, domena_sejfu) = s
        .st
        .haslo_z_sejfu(domena, login, dlugosc, &grupy)
        .map_err(|e| BladProby::z_bladu(&e))?;
    Ok(json!([haslo, nowe, domena_sejfu]))
}

pub(crate) fn zapisz_haslo(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let _s = znajdz(probe, msg)?;
    let plik = msg
        .get("plik")
        .and_then(Value::as_str)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak ścieżki pliku"))?;
    let dane = msg.get("dane").cloned().unwrap_or_else(|| json!({}));
    let domena = msg.get("domena").and_then(Value::as_str).unwrap_or("");
    Sterownik::zapisz_haslo(Path::new(plik), &dane, domena)
        .map_err(|e| BladProby::z_bladu(&e))?;
    Ok(Value::Null)
}

pub(crate) fn domena_hasla(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let _s = znajdz(probe, msg)?;
    let url = msg.get("url").and_then(Value::as_str).unwrap_or("");
    Ok(match Sterownik::domena_hasla(url) {
        Some(d) => Value::String(d),
        None => Value::Null,
    })
}

pub(crate) fn gmail_gotowy(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let adres = msg.get("adres").and_then(Value::as_str).unwrap_or("");
    let Some(okno) = s.st.okno(nr) else {
        return Ok(Value::Bool(false));
    };
    Ok(Value::Bool(s.st.gmail_gotowy(&okno, adres)))
}

pub(crate) fn poczta_3ds(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nr = msg.get("nr").and_then(jako_nr).unwrap_or(0);
    let nazwa = msg.get("nazwa").and_then(Value::as_str).unwrap_or("");
    let Some(okno) = s.st.okno(nr) else {
        return Ok(Value::Null);
    };
    let poczta = s
        .st
        .poczta_3ds(&okno, nazwa)
        .map_err(|e| BladProby::z_bladu(&e))?;
    Ok(match poczta {
        Some(p) => json!(p.nr),
        None => Value::Null,
    })
}

pub(crate) fn karta_w_sejfie(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nazwa = msg.get("nazwa").and_then(Value::as_str).unwrap_or("");
    Ok(Value::Bool(s.st.karta_w_sejfie(nazwa)))
}

pub(crate) fn karta_floty(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let nazwa = msg.get("nazwa").and_then(Value::as_str).unwrap_or("");
    Ok(Value::Bool(s.st.karta_floty(nazwa)))
}

pub(crate) fn bez_hasla(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let tekst = msg.get("tekst").and_then(Value::as_str).unwrap_or("");
    Ok(Value::String(s.st.bez_hasla(tekst)))
}

pub(crate) fn bez_hasla_w_strukturze(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wartosc = msg.get("wartosc").cloned().unwrap_or(Value::Null);
    Ok(s.st.bez_hasla_w_strukturze(wartosc))
}

pub(crate) fn bez_hasla_w_odpowiedzi(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let odp = msg.get("odp").cloned().unwrap_or(Value::Null);
    Ok(s.st.bez_hasla_w_odpowiedzi(odp))
}

pub(crate) fn bez_karty(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let wartosc = msg.get("wartosc").and_then(Value::as_str).unwrap_or("");
    Ok(Value::String(s.st.bez_karty(wartosc)))
}

pub(crate) fn cel_z_migawki(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let sid = msg.get("sid").and_then(Value::as_str).unwrap_or("");
    let idx = msg.get("idx").and_then(jako_i64_val).unwrap_or(-1);
    let Some(mig) = s.st.migawka(sid) else {
        return Ok(Value::Null);
    };
    let Some(cel) = mig.mapa.get(&idx) else {
        return Ok(Value::Null);
    };
    Ok(json!([cel.0, cel.1, cel.2]))
}

fn cel_z_value(v: Option<&Value>) -> Option<Cel> {
    let arr = v?.as_array()?;
    if arr.len() < 2 {
        return None;
    }
    let sesja = arr.first()?.as_str()?.to_owned();
    let bid = arr.get(1).and_then(jako_i64_val)?;
    let ramka = arr.get(2).and_then(Value::as_str).map(str::to_owned);
    Some((sesja, bid, ramka))
}

fn okno_z_msg(st: &Sterownik, msg: &Value) -> Option<Okno> {
    let nr = msg.get("window_id").and_then(jako_nr)?;
    if let Some(okno) = st.okno(nr) {
        return Some(okno);
    }
    let target = msg.get("target_id").and_then(Value::as_str).unwrap_or("");
    let sesja = msg.get("sesja").and_then(Value::as_str).unwrap_or("");
    if target.is_empty() && sesja.is_empty() {
        return None;
    }
    Some(Okno::nowy(nr, target, sesja))
}

fn sprawdz_fokus_w_proba(
    st: &Sterownik,
    okno: &Okno,
    cel: Option<&Cel>,
    opis_override: Option<&Value>,
) -> Result<(), Blad> {
    if opis_override.is_none() {
        return st.sprawdz_fokus_w(okno, cel);
    }
    let Some(cel) = cel else {
        return Ok(());
    };
    let dialog = {
        let d = okno.stan();
        d.dialog.as_ref().map(prawda).unwrap_or(false)
    };
    if dialog {
        return Ok(());
    }
    let teraz = st.element_fokusu(okno);
    if let Ok(Some(t)) = &teraz {
        if st.zawiera(okno, cel, t, false) || st.zawiera(okno, t, cel, false) {
            return Ok(());
        }
    }
    let gdzie = match &teraz {
        Err(_) => "nie udało się odczytać, które pole ma fokus".to_owned(),
        Ok(None) => "żadne pole nie ma fokusu".to_owned(),
        Ok(Some(_)) => {
            let opis = opis_override.unwrap_or(&Value::Null);
            let rola = opis
                .get("rola")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or("element");
            let napis = opis.get("napis").and_then(Value::as_str).unwrap_or("");
            let bez = st.bez_hasla(napis);
            let skrot = crate::sterownik::przyciety(&bez, 60);
            format!("fokus ma {rola} „{skrot}”")
        }
    };
    Err(Blad::nowy(
        "fokus_zmieniony",
        format!(
            "po kliknięciu fokus nie trafił do wskazanego pola ({gdzie}); zrób get_window_state i spróbuj jeszcze raz"
        ),
    ))
}

pub(crate) fn sprawdz_fokus_w(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let Some(okno) = okno_z_msg(&s.st, msg) else {
        return Err(BladProby::nowy("KeyError", "brak okna"));
    };
    let cel = cel_z_value(msg.get("cel"));
    let opis = msg.get("opis_override").filter(|v| v.is_object());
    sprawdz_fokus_w_proba(&s.st, &okno, cel.as_ref(), opis)
        .map_err(|e| BladProby::z_bladu(&e))?;
    Ok(Value::Null)
}

pub(crate) fn fokus_po_kliknieciu(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let Some(okno) = okno_z_msg(&s.st, msg) else {
        return Err(BladProby::nowy("KeyError", "brak okna"));
    };
    let cel = cel_z_value(msg.get("cel"))
        .ok_or_else(|| BladProby::nowy("ValueError", "brak celu"))?;
    let x = msg.get("x").and_then(Value::as_f64).unwrap_or(0.0);
    let y = msg.get("y").and_then(Value::as_f64).unwrap_or(0.0);
    s.st.fokus_po_kliknieciu(&okno, &cel, x, y)
        .map_err(|e| BladProby::z_bladu(&e))?;
    Ok(Value::Null)
}

pub(crate) fn opoznienie_testowe(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let s = znajdz(probe, msg)?;
    let fragment = msg
        .get("fragment")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let sekundy = msg.get("sekundy").and_then(Value::as_f64).unwrap_or(0.0);
    let mut lista = s.opoznienia.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(wpis) = lista.iter_mut().find(|wpis| wpis.0.as_str() == fragment.as_str()) {
        wpis.1 = sekundy;
    } else {
        lista.push((fragment, sekundy));
    }
    Ok(Value::Null)
}

pub(crate) fn marki_chromium(_probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let pelna = msg.get("pelna").and_then(Value::as_str).unwrap_or("");
    let marka = msg.get("marka").and_then(Value::as_str);
    let (krotkie, pelne) = crate::sterownik::marki_chromium(pelna, marka);
    Ok(json!([krotkie, pelne]))
}

fn unmask_snapshot(st: &Sterownik, wynik: &mut Value) {
    let Some(sc) = wynik.get_mut("structuredContent").and_then(Value::as_object_mut) else {
        return;
    };
    let sid = sc
        .get("snapshot_id")
        .and_then(Value::as_str)
        .map(str::to_owned);
    let nr = sc.get("window_id").and_then(jako_nr);
    let (Some(sid), Some(nr)) = (sid, nr) else {
        return;
    };
    let Some(okno) = st.okno(nr) else {
        return;
    };
    let Some(mig) = st.migawka(&sid) else {
        return;
    };
    let Some(elementy) = sc.get_mut("elements").and_then(Value::as_array_mut) else {
        return;
    };
    for el in elementy.iter_mut() {
        let Some(obj) = el.as_object_mut() else {
            continue;
        };
        let maska = obj.get("value").and_then(Value::as_str) == Some(crate::sterownik::UKRYTA_KARTA);
        if !maska {
            continue;
        }
        let idx = obj
            .get("element_index")
            .and_then(jako_i64_val)
            .unwrap_or(-1);
        let Some(cel) = mig.mapa.get(&idx) else {
            continue;
        };
        if cel.0 == "dialog" || cel.0 == "pasek" || cel.1 <= 0 {
            continue;
        }
        let Ok(obiekt) = st.obiekt(&okno, &cel.0, cel.1, cel.2.as_deref()) else {
            continue;
        };
        let Ok(wartosc) = st.js(
            &cel.0,
            &obiekt,
            "function(){ return this.value; }",
            &[],
            true,
        ) else {
            continue;
        };
        let tekst = match wartosc {
            Value::Null => continue,
            Value::String(s) => s,
            inne => tekst_py(Some(&inne)),
        };
        obj.insert(
            "value".to_owned(),
            Value::String(crate::sterownik::przyciety(&tekst, 200)),
        );
    }
}
