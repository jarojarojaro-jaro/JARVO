//! Operacje prawdziwej `crate::usluga` w styku `proba-natywny`.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex};

use jarvo_rdzen::komputer_kanal as kanal;
use jarvo_rdzen::sciezki::Uklad;
use serde_json::{json, Map, Value};

use crate::sterownik::{Okno, Sterownik};
use crate::usluga::Usluga;

use super::{liczba_f64, liczba_u64, logiczna, tekst, Blad, Stan, OTOCZENIE};

pub(crate) struct UslugaTest {
    pub(crate) usluga: Arc<Usluga>,
    pub(crate) realny: Mutex<Option<Arc<Sterownik>>>,
    pub(crate) fokus_path: PathBuf,
    pub(crate) przeglarka: Mutex<Option<Arc<jarvo_rdzen::komputer_cdp::Przegladarka>>>,
    pub(crate) proces_cdp: Mutex<Option<Arc<jarvo_rdzen::komputer_cdp::Proces>>>,
}

fn katalogi_mapa(u: &Uklad) -> HashMap<String, String> {
    let jarvo_dane = u.jarvo_dane();
    let dane = jarvo_dane.join("komputer");
    let stan = kanal::katalog_stanu(&u.root);
    let mut mapa = HashMap::new();
    for (klucz, sciezka) in [
        ("dane", dane.clone()),
        ("profil", dane.join("profil")),
        ("pobrane", dane.join("pobrane")),
        ("wysylane", dane.join("wysylane")),
        ("stan", stan.clone()),
        ("karty", stan.join("karty.json")),
        ("sejf_kart", jarvo_dane.join("konfig").join("karty")),
        ("sejf_hasel", jarvo_dane.join("konfig").join("hasla")),
        ("ustawienia", stan.join("ustawienia.json")),
        ("usluga", stan.join("usluga.json")),
        ("token", stan.join("wlasciciel.klucz")),
        ("blokada", stan.join("usluga.lock")),
        ("log_przegladarki", u.logi.join("komputer-przegladarka.log")),
    ] {
        mapa.insert(klucz.to_owned(), sciezka.to_string_lossy().into_owned());
    }
    mapa
}

fn usluga_z_id(stan: &Stan, id: u64) -> Result<Arc<UslugaTest>, Blad> {
    stan
        .uslugi
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiej usługi".to_owned()))
}

fn uklad_z(w: &Value) -> Result<Uklad, Blad> {
    let u = w
        .get("u")
        .and_then(Value::as_object)
        .ok_or_else(|| super::blad_typu("brak u"))?;
    let pole = |k: &str| -> Result<PathBuf, Blad> {
        u.get(k)
            .and_then(Value::as_str)
            .map(PathBuf::from)
            .ok_or_else(|| super::blad_typu(format!("brak u.{k}")))
    };
    Ok(Uklad::z_pol([
        pole("root")?,
        pole("program")?,
        pole("dane")?,
        pole("stan")?,
        pole("logi")?,
        pole("cache")?,
        pole("build")?,
    ]))
}

fn przygotuj_realny(test: &Arc<UslugaTest>, id: u64) -> Result<Arc<Sterownik>, Blad> {
    {
        let g = test.realny.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(st) = g.as_ref() {
            return Ok(Arc::clone(st));
        }
    }
    let _ = std::fs::write(&test.fokus_path, b"0");
    let exe = std::env::current_exe()
        .map_err(|e| ("OSError".to_owned(), e.to_string()))?
        .to_string_lossy()
        .into_owned();
    let b = Arc::new(jarvo_rdzen::komputer_cdp::Przegladarka::new());
    let env = vec![
        ("JARVO_PROBA_NATYWNY_CDP".to_owned(), "1".to_owned()),
        (
            "JARVO_PROBA_NATYWNY_CDP_FOKUS".to_owned(),
            test.fokus_path.to_string_lossy().into_owned(),
        ),
    ];
    let mut przerwanie = || Ok::<(), std::io::Error>(());
    let proces = b
        .start(
            &exe,
            &["proba-natywny".to_owned()],
            &[],
            &env,
            None,
            &mut przerwanie,
        )
        .map_err(|e| ("OSError".to_owned(), e.to_string()))?;
    let st = Sterownik::nowy(
        Arc::clone(&b),
        std::env::temp_dir().join(format!("jk-proba-usluga-{id}")),
        false,
        None,
        None,
        None,
        None,
        None,
    );
    let okno = Okno::nowy(3, "t3", "s3");
    {
        let mut d = okno.stan();
        d.url = "https://example.test/".to_owned();
        d.gotowe = true;
        d.okno_przegl = Some(1);
    }
    st.stan().okna.insert(3, okno);
    *test.przeglarka.lock().unwrap_or_else(|e| e.into_inner()) = Some(b);
    *test.proces_cdp.lock().unwrap_or_else(|e| e.into_inner()) = Some(proces);
    *test.usluga.sterownik.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&st));
    *test.realny.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::clone(&st));
    Ok(st)
}

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    stan: &Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "usluga_nowy" => {
            let u = uklad_z(w)?;
            let program = tekst(w, "program")?.to_owned();
            let okno = logiczna(w, "okno", false);
            let id = stan.nastepne_usluga.fetch_add(1, Ordering::SeqCst);
            let usluga = crate::usluga::Usluga::nowy(
                u.clone(),
                program,
                okno,
                None,
                crate::usluga::PORT_PANELU,
                0,
                false,
            );
            let katalogi = katalogi_mapa(&u);
            let fokus_path =
                std::env::temp_dir().join(format!("jk-proba-fokus-{}-{id}", std::process::id()));
            let test = Arc::new(UslugaTest {
                usluga,
                realny: Mutex::new(None),
                fokus_path,
                przeglarka: Mutex::new(None),
                proces_cdp: Mutex::new(None),
            });
            stan
                .uslugi
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, test);
            let mut kat = Map::new();
            for (k, v) in katalogi {
                kat.insert(k, Value::String(v));
            }
            Ok(json!({
                "id": id,
                "katalogi": Value::Object(kat),
                "czas": crate::sterownik::czas(),
            }))
        }
        "usluga_env_przegladarki" => {
            let id = liczba_u64(w, "id")?;
            let test = usluga_z_id(stan, id)?;
            let env = w.get("env").and_then(Value::as_object);
            let _blokada = OTOCZENIE.lock().unwrap_or_else(|e| e.into_inner());
            let mapa = super::z_otoczeniem(env, || test.usluga.env_przegladarki_mapa());
            let mut obj = Map::new();
            for (k, v) in mapa {
                obj.insert(k, Value::String(v));
            }
            Ok(Value::Object(obj))
        }
        "usluga_slad_raportow" => {
            let id = liczba_u64(w, "id")?;
            let test = usluga_z_id(stan, id)?;
            let dom = tekst(w, "dom")?.to_owned();
            let mut env: Map<String, Value> = w
                .get("env")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            env.insert("HOME".to_owned(), Value::String(dom.clone()));
            env.insert("USERPROFILE".to_owned(), Value::String(dom));
            let _blokada = OTOCZENIE.lock().unwrap_or_else(|e| e.into_inner());
            let wynik = super::z_otoczeniem(Some(&env), || test.usluga.slad_raportow_awarii());
            match wynik {
                Ok(()) => Ok(json!(null)),
                Err(e) => Err(("OSError".to_owned(), e.to_string())),
            }
        }
        "usluga_pole" => {
            let id = liczba_u64(w, "id")?;
            let pole = tekst(w, "pole")?;
            let test = usluga_z_id(stan, id)?;
            match pole {
                "postoj" => {
                    let g = test.usluga.postoj.lock().unwrap_or_else(|e| e.into_inner());
                    Ok(match g.as_ref() {
                        Some(s) => Value::String(s.clone()),
                        None => Value::Null,
                    })
                }
                _ => Err(super::blad_typu(format!("nieznane pole {pole}"))),
            }
        }
        "usluga_postoj" => {
            let id = liczba_u64(w, "id")?;
            let test = usluga_z_id(stan, id)?;
            let teraz = liczba_f64(w, "teraz")?;
            let podglad = logiczna(w, "podglad_wlaczony", false);
            let przy_oknie = logiczna(w, "przy_oknie", false);
            if let Some(wid) = w.get("wejscie_id").and_then(Value::as_u64) {
                let wej_arc = stan
                    .wejscia
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .get(&wid)
                    .cloned();
                if let Some(wej) = wej_arc {
                    *test.usluga.wejscie.lock().unwrap_or_else(|e| e.into_inner()) =
                        Some(Arc::clone(&wej.wejscie));
                }
            }
            let st = przygotuj_realny(&test, id)?;
            let _ = std::fs::write(&test.fokus_path, if przy_oknie { b"1" } else { b"0" });
            {
                let mut p = st.podglad.lock().unwrap_or_else(|e| e.into_inner());
                if let Some(mapa) = p.as_object_mut() {
                    mapa.insert(
                        "okno".to_owned(),
                        if podglad { json!(3) } else { Value::Null },
                    );
                }
            }
            if let Some(okno) = st.okno(3) {
                let mut d = okno.stan();
                d.url = "https://example.test/".to_owned();
                d.tytul.clear();
            }
            test.usluga.postoj(teraz);
            let zaparkowane = st
                .okno(3)
                .map(|o| o.stan().url == "about:blank")
                .unwrap_or(false);
            Ok(json!({"ile": if zaparkowane { 1 } else { 0 }}))
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) => Err(e),
    }
}
