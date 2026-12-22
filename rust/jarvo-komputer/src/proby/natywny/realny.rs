//! Operacje prawdziwego `crate::sterownik::Sterownik` w styku `proba-natywny`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;

use serde_json::{json, Value};

use super::{liczba_u64, logiczna, tekst, Blad, Stan};

fn realny_z_id(stan: &Stan, id: u64) -> Result<Arc<crate::sterownik::Sterownik>, Blad> {
    stan
        .realne
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego sterownika".to_owned()))
}

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    stan: &Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "sterownik_realny_nowy" => {
            let pobrane = tekst(w, "pobrane")?;
            let id = stan.nastepne_realny.fetch_add(1, Ordering::SeqCst);
            let st = crate::sterownik::Sterownik::nowy(
                Arc::new(jarvo_rdzen::komputer_cdp::Przegladarka::new()),
                PathBuf::from(pobrane),
                true,
                None,
                None,
                None,
                None,
                None,
            );
            stan
                .realne
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, st);
            Ok(json!(id))
        }
        "sterownik_realny_wywolaj" => {
            let id = liczba_u64(w, "id")?;
            let st = realny_z_id(stan, id)?;
            let nazwa = tekst(w, "nazwa")?;
            let args = w.get("args").cloned().unwrap_or_else(|| json!({}));
            let mut konfig = w.get("konfig").cloned().unwrap_or_else(|| json!({}));
            let ma_wykonaj = logiczna(w, "ma_wykonaj", false);
            let most = Arc::clone(&stan.most);
            let mut cb = |n: &str, a: Value| -> Value {
                match most.pytanie(
                    "sterownik_wykonaj",
                    json!({"sterownik_id": id, "nazwa": n, "args": a}),
                ) {
                    Some(v) => v,
                    None => json!({}),
                }
            };
            let opt: Option<&mut dyn FnMut(&str, Value) -> Value> = if ma_wykonaj {
                Some(&mut cb)
            } else {
                None
            };
            Ok(st.wywolaj(nazwa, &args, &mut konfig, opt, None))
        }
        "sterownik_plan_paczki" => {
            let id = liczba_u64(w, "id")?;
            let st = realny_z_id(stan, id)?;
            let args = w.get("args").cloned().unwrap_or_else(|| json!({}));
            match st.plan_paczki(&args) {
                Ok((plan, obserwacja, stop)) => {
                    let plan_val: Vec<Value> = plan
                        .into_iter()
                        .map(|k| {
                            json!({
                                "tool": k.tool,
                                "args": Value::Object(k.args),
                                "czekaj": k.czekaj.map(|(a, b, c, d)| json!([a, b, c, d])),
                                "szukaj": k.szukaj.map(|(a, b, c)| json!([a, b, c])),
                            })
                        })
                        .collect();
                    Ok(json!({
                        "plan": plan_val,
                        "obserwacja": obserwacja.map(Value::Object).unwrap_or(Value::Null),
                        "stop": stop,
                    }))
                }
                Err(e) => Err(("ValueError".to_owned(), e.tekst)),
            }
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) => Err(e),
    }
}
