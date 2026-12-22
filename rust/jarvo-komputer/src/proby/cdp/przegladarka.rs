//! Przeglądarki próby: prawdziwy proces Chromium z potokiem CDP.

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{json, Value};

use super::most::BladProby;
use super::Probe;

pub(crate) struct PrzegladarkaProby {
    pub(crate) p: Arc<crate::proces::Przegladarka>,
}

fn lista_napisow(v: Option<&Value>) -> Vec<String> {
    match v {
        Some(Value::Array(a)) => a
            .iter()
            .map(|x| match x {
                Value::String(s) => s.clone(),
                other => crate::sterownik::tekst_py(Some(other)),
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn nowy(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let program = msg
        .get("program")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    if program.is_empty() {
        return Err(BladProby::nowy("ValueError", "brak programu przeglądarki"));
    }
    let argumenty = lista_napisow(msg.get("argumenty"));
    let opakowanie = lista_napisow(msg.get("opakowanie"));
    let log = msg
        .get("log")
        .and_then(Value::as_str)
        .filter(|s| !s.is_empty())
        .map(PathBuf::from);
    let env: Vec<(String, String)> = match msg.get("env") {
        Some(Value::Array(lista)) if !lista.is_empty() => lista
            .iter()
            .filter_map(|v| {
                let para = v.as_array()?;
                let k = para.first()?.as_str()?.to_owned();
                let w = para.get(1)?.as_str()?.to_owned();
                Some((k, w))
            })
            .collect(),
        _ => std::env::vars().collect(),
    };
    let p = crate::proces::Przegladarka::nowy(program, argumenty, env, log, opakowanie);
    let id = probe.next_id();
    let argumenty_pelne: Vec<Value> = p
        .argumenty()
        .iter()
        .map(|s| Value::String(s.clone()))
        .collect();
    probe
        .przegladarki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .insert(id, Arc::new(PrzegladarkaProby { p }));
    Ok(json!({"id": id, "argumenty": argumenty_pelne}))
}

fn znajdz(probe: &Probe, msg: &Value) -> Result<Arc<PrzegladarkaProby>, BladProby> {
    let id = msg
        .get("id")
        .and_then(crate::sterownik::jako_nr)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak id przeglądarki"))?;
    probe
        .przegladarki
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| BladProby::nowy("KeyError", format!("nie ma przeglądarki {id}")))
}

pub(crate) fn start(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    b.p.start()
        .map_err(|e| BladProby::nowy("OSError", e.to_string()))?;
    Ok(json!({"pid": b.p.pid()}))
}

pub(crate) fn wyslij(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    let metoda = msg
        .get("metoda")
        .and_then(Value::as_str)
        .ok_or_else(|| BladProby::nowy("ValueError", "brak metody CDP"))?;
    let params = msg.get("params").cloned().unwrap_or_else(|| json!({}));
    let sesja = msg.get("sesja").and_then(Value::as_str);
    let czas = msg.get("czas").and_then(Value::as_f64);
    b.p.wyslij(metoda, params, sesja, czas)
        .map_err(BladProby::z_cdp)
}

pub(crate) fn dziala(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    Ok(Value::Bool(b.p.dziala()))
}

pub(crate) fn poll(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    let Some(proces) = b.p.proces() else {
        return Ok(Value::Null);
    };
    match proces.poll() {
        Ok(Some(kod)) => Ok(json!(kod)),
        Ok(None) => Ok(Value::Null),
        Err(e) => Err(BladProby::nowy("OSError", format!("{e:?}"))),
    }
}

pub(crate) fn pid(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    Ok(match b.p.pid() {
        Some(pid) => json!(pid),
        None => Value::Null,
    })
}

pub(crate) fn argumenty(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    Ok(Value::Array(
        b.p.argumenty()
            .iter()
            .map(|s| Value::String(s.clone()))
            .collect(),
    ))
}

pub(crate) fn zamknij(probe: &Probe, msg: &Value) -> Result<Value, BladProby> {
    let b = znajdz(probe, msg)?;
    let czas = msg.get("czas").and_then(Value::as_f64).unwrap_or(5.0);
    match b.p.zamknij(czas) {
        Ok(kod) => Ok(match kod {
            Some(k) => json!(k),
            None => Value::Null,
        }),
        Err(e) => Err(BladProby::z_cdp(e)),
    }
}
