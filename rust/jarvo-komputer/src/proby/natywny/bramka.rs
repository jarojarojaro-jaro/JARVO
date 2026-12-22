//! Operacje bramki, wtyczki i flag przeglądarki w styku `proba-natywny`.

use std::path::Path;
use std::sync::Arc;

use serde_json::{json, Value};

use super::{logiczna, tekst, Blad, Stan};

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    stan: &Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "bramka_obudz" => {
            let root = tekst(w, "root")?.to_owned();
            let most_d = Arc::clone(&stan.most);
            let mut dostepny = || -> bool {
                most_d
                    .pytanie("bramka_dostepny", json!({}))
                    .map(|v| v.as_bool().unwrap_or(false))
                    .unwrap_or(false)
            };
            let most_u = Arc::clone(&stan.most);
            let mut uruchom = |root: &Path, _ust: Value| -> bool {
                most_u
                    .pytanie(
                        "bramka_uruchom",
                        json!({"root": root.to_string_lossy().into_owned()}),
                    )
                    .map(|v| v.as_bool().unwrap_or(false))
                    .unwrap_or(false)
            };
            let ok = crate::bramka::obudz_z(&root, &mut dostepny, &mut uruchom);
            Ok(Value::Bool(ok))
        }
        "wtyczka_proba_stan" => {
            let args = w.get("args").cloned().unwrap_or_else(|| json!({}));
            let most_s = Arc::clone(&stan.most);
            let mut ster = |polecenie: &Value, czas: f64| -> Value {
                most_s
                    .pytanie(
                        "wtyczka_ster",
                        json!({"polecenie": polecenie, "czas": czas}),
                    )
                    .unwrap_or_else(|| json!({"ok": false, "blad": "brak odpowiedzi"}))
            };
            let most_o = Arc::clone(&stan.most);
            let mut obudz = || -> String {
                match most_o.pytanie("wtyczka_obudz", json!({})) {
                    Some(Value::String(s)) => s,
                    _ => String::new(),
                }
            };
            let env_obj = w.get("env").and_then(Value::as_object);
            let env = crate::wtyczka::ekran::Env::z_zadania(env_obj);
            let root = env.get("JARVO_ROOT").is_some_and(|s| !s.is_empty());
            let wynik = crate::wtyczka::obsluz::stan(Some(&args), root, |p, czas| Ok(ster(p, czas)), &mut obudz)
                .map_err(|e| super::blad_typu(e.to_string()))?;
            Ok(wynik)
        }
        "przegladarka_flagi" => {
            let profil = tekst(w, "profil")?;
            let port = w
                .get("port_proxy")
                .and_then(Value::as_u64)
                .and_then(|v| u16::try_from(v).ok());
            let okno = logiczna(w, "okno", false);
            let opcje = crate::przegladarka::OpcjeFlag {
                profil: Path::new(profil), port_proxy: port, okno, ekran: crate::przegladarka::EKRAN,
                bez_piaskownicy: false, jezyk: "pl", emulacja: false, program: None,
            };
            let flagi = crate::przegladarka::flagi(&opcje);
            Ok(Value::Array(
                flagi.into_iter().map(Value::String).collect(),
            ))
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) => Err(e),
    }
}
