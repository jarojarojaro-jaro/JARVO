//! Operacje prawdziwego `crate::wejscie` w styku `proba-natywny`.

use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::mpsc;
use std::sync::Arc;
use std::thread;
use std::time::{Duration, Instant};

use jarvo_rdzen::komputer_kanal as kanal;
use serde_json::{json, Value};

use crate::wejscie::{KluczEkranu, SesjaNatywna, SterownikWejscia, Wejscie};

use super::{liczba_f64, liczba_f64_opcjonalna, liczba_u64, logiczna, tekst, tekst_opcjonalny, Blad, Stan};

pub(crate) struct WejscieTest {
    pub(crate) wejscie: Arc<Wejscie>,
}

pub(crate) struct SesjaTest {
    pub(crate) sesja: Arc<SesjaNatywna>,
    pub(crate) wejscie_id: u64,
    pub(crate) client: Strumien,
    pub(crate) root: PathBuf,
}

type Strumien = kanal::Strumien;

fn wejscie_z_id(stan: &Stan, id: u64) -> Result<Arc<WejscieTest>, Blad> {
    stan
        .wejscia
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&id)
        .cloned()
        .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiego wejscia".to_owned()))
}

fn blad_zgody(blad: crate::zgoda::BladZgody) -> Blad {
    match blad {
        crate::zgoda::BladZgody::RozstrzygnietaProsba => {
            ("RozstrzygnietaProsba".to_owned(), String::new())
        }
        crate::zgoda::BladZgody::NieaktualnaProsba => {
            ("NieaktualnaProsba".to_owned(), String::new())
        }
        crate::zgoda::BladZgody::Wartosc(tekst) => ("ValueError".to_owned(), tekst),
        crate::zgoda::BladZgody::Io(tekst) => ("OSError".to_owned(), tekst),
    }
}

fn klucz_z_tekstu(wej: &Wejscie, key: &str) -> Option<KluczEkranu> {
    if let Ok(n) = key.parse::<u64>() {
        return Some(KluczEkranu::Sesja(n));
    }
    for s in wej.sesje() {
        let k = s.klucz_ekranu();
        if k.to_python_string() == key {
            return Some(k);
        }
    }
    None
}

fn info_sesji(s: &SesjaNatywna) -> Value {
    json!({
        "id": s.numer(),
        "klucz": s.klucz_ekranu().to_python_string(),
        "karta": s.karta_grupy(),
        "rozmowa": s.rozmowa(),
    })
}

pub(crate) fn obsluz(
    op: &str,
    w: &Value,
    stan: &Arc<Stan>,
) -> Result<Option<Value>, Blad> {
    let wynik = match op {
        "wejscie_nowy" => {
            let katalog = PathBuf::from(tekst(w, "katalog")?);
            let token = tekst(w, "token")?.to_owned();
            let kanban = tekst_opcjonalny(w, "kanban")?.map(PathBuf::from);
            let id = stan.nastepne_wejscie.fetch_add(1, Ordering::SeqCst);
            let most_k = Arc::clone(&stan.most);
            let polecenie: Arc<dyn Fn(&str, &Value) -> Value + Send + Sync> =
                Arc::new(move |co, p| {
                    match most_k.pytanie(
                        "polecenie_uslugi",
                        json!({"wejscie_id": id, "co": co, "p": p}),
                    ) {
                        Some(v) => v,
                        None => json!({"ok": false, "blad": "brak usługi"}),
                    }
                });
            let wejscie = Wejscie::nowe(katalog, token, polecenie, kanban);
            stan
                .wejscia
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(id, Arc::new(WejscieTest { wejscie }));
            Ok(json!(id))
        }
        "wejscie_ustaw_sterownik" => {
            let id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, id)?;
            let ster_id = w.get("sterownik_id").and_then(Value::as_u64);
            match ster_id {
                None => wej.wejscie.ustaw_sterownik(None),
                Some(sid) => {
                    let s = stan
                        .sterowniki
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .get(&sid)
                        .cloned()
                        .ok_or_else(|| {
                            ("RuntimeError".to_owned(), "nie ma takiego sterownika".to_owned())
                        })?;
                    let dyn_s: Arc<dyn SterownikWejscia> = s;
                    wej.wejscie.ustaw_sterownik(Some(dyn_s));
                }
            }
            Ok(json!(null))
        }
        "wejscie_dziennik" => {
            let id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, id)?;
            Ok(Value::Array(wej.wejscie.dziennik_ostatnie()))
        }
        "wejscie_ekran" => {
            let id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, id)?;
            let pauza = wej
                .wejscie
                .ekran()
                .pauza_snapshot()
                .map(Value::Object)
                .unwrap_or(Value::Null);
            Ok(json!({
                "pauza": pauza,
                "wstrzymane": wej.wejscie.ekran().wstrzymane(),
            }))
        }
        "wejscie_ekran_ustaw_pauze" => {
            let id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, id)?;
            let tak = logiczna(w, "tak", false);
            let powod = tekst_opcjonalny(w, "powod")?.unwrap_or("").to_owned();
            let kto = tekst_opcjonalny(w, "kto")?.unwrap_or("wlasciciel");
            let rozmowa = tekst_opcjonalny(w, "rozmowa")?;
            let powod_val = Value::String(powod);
            let rozmowa_opt = rozmowa.filter(|s| !s.is_empty());
            wej.wejscie
                .ekran()
                .ustaw_pauze(tak, Some(&powod_val), kto, rozmowa_opt)
                .map_err(|e| ("OSError".to_owned(), e.to_string()))?;
            Ok(json!(null))
        }
        "wejscie_sesje" => {
            let id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, id)?;
            let lista: Vec<Value> = wej
                .wejscie
                .sesje()
                .iter()
                .map(|s| info_sesji(s.as_ref()))
                .collect();
            Ok(Value::Array(lista))
        }
        "sesja_test_nowa" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let przed: std::collections::HashSet<u64> =
                wej.wejscie.sesje().iter().map(|s| s.numer()).collect();
            let tmp_id = stan.nastepne_sesja_tmp.fetch_add(1, Ordering::SeqCst);
            let root = std::env::temp_dir().join(format!(
                "jk-proba-sesja-{}-{tmp_id}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&root);
            std::fs::create_dir_all(&root).map_err(|e| ("OSError".to_owned(), e.to_string()))?;
            let adres = kanal::adres(&root, "cua")
                .map_err(|e| ("RuntimeError".to_owned(), e.to_string()))?;
            let (tx, rx) = mpsc::channel::<Strumien>();
            let tx = Arc::new(std::sync::Mutex::new(tx));
            let serwer = crate::kanaly::Serwer::nowy(
                adres.clone(),
                Arc::new(move |s| {
                    if let Ok(t) = tx.lock() {
                        let _ = t.send(s);
                    }
                }),
                "cua",
            );
            serwer
                .start()
                .map_err(|e| ("RuntimeError".to_owned(), e.to_string()))?;
            let mut przerwanie = || Ok::<(), std::io::Error>(());
            let client = kanal::polacz(&adres, 5.0, None, &mut przerwanie)
                .map_err(|e| ("RuntimeError".to_owned(), e.to_string()))?;
            let server = rx
                .recv_timeout(Duration::from_secs(5))
                .map_err(|_| ("RuntimeError".to_owned(), "brak połączenia kanału".to_owned()))?;
            serwer.zamknij();
            let wej_k = Arc::clone(&wej.wejscie);
            thread::spawn(move || {
                crate::wejscie::Wejscie::obsluz_cua(&wej_k, server);
            });
            let mut nowa: Option<Arc<SesjaNatywna>> = None;
            let deadline = Instant::now() + Duration::from_secs(5);
            while Instant::now() < deadline {
                if let Some(s) = wej
                    .wejscie
                    .sesje()
                    .into_iter()
                    .find(|s| !przed.contains(&s.numer()))
                {
                    nowa = Some(s);
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            let sesja = nowa.ok_or_else(|| {
                ("RuntimeError".to_owned(), "sesja się nie otworzyła".to_owned())
            })?;
            let info = info_sesji(sesja.as_ref());
            let nr = sesja.numer();
            stan
                .sesje_test
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(
                    nr,
                    SesjaTest {
                        sesja,
                        wejscie_id,
                        client,
                        root,
                    },
                );
            Ok(info)
        }
        "sesja_od_agenta" => {
            let sesja_id = liczba_u64(w, "sesja_id")?;
            let linia = tekst(w, "linia")?;
            let (sesja, przed) = {
                let mapa = stan.sesje_test.lock().unwrap_or_else(|e| e.into_inner());
                let st = mapa.get(&sesja_id).ok_or_else(|| {
                    ("RuntimeError".to_owned(), "nie ma takiej sesji".to_owned())
                })?;
                let przed = st.sesja.klucz_ekranu().to_python_string();
                let mut dane = linia.as_bytes().to_vec();
                dane.push(b'\n');
                let mut przerwanie = || Ok::<(), std::io::Error>(());
                st.client
                    .sendall(&dane, &mut przerwanie)
                    .map_err(|e| ("OSError".to_owned(), e.to_string()))?;
                (Arc::clone(&st.sesja), przed)
            };
            let deadline = Instant::now() + Duration::from_secs(2);
            while Instant::now() < deadline {
                if sesja.klucz_ekranu().to_python_string() != przed {
                    break;
                }
                thread::sleep(Duration::from_millis(5));
            }
            Ok(info_sesji(sesja.as_ref()))
        }
        "sesja_info" => {
            let sesja_id = liczba_u64(w, "sesja_id")?;
            let mapa = stan.sesje_test.lock().unwrap_or_else(|e| e.into_inner());
            let st = mapa
                .get(&sesja_id)
                .ok_or_else(|| ("RuntimeError".to_owned(), "nie ma takiej sesji".to_owned()))?;
            Ok(info_sesji(st.sesja.as_ref()))
        }
        "wejscie_koniec_sesji" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let sesja_id = liczba_u64(w, "sesja_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let sesja = {
                let mapa = stan.sesje_test.lock().unwrap_or_else(|e| e.into_inner());
                mapa.get(&sesja_id).map(|s| Arc::clone(&s.sesja))
            };
            let sesja = match sesja {
                Some(s) => s,
                None => wej
                    .wejscie
                    .sesje()
                    .into_iter()
                    .find(|s| s.numer() == sesja_id)
                    .ok_or_else(|| {
                        ("RuntimeError".to_owned(), "nie ma takiej sesji".to_owned())
                    })?,
            };
            wej.wejscie.koniec_sesji(sesja.as_ref());
            Ok(json!(null))
        }
        "wejscie_serwery_start" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let root = PathBuf::from(tekst(w, "root")?);
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let mut nowe = Vec::new();
            for nazwa in ["ster", "cua"] {
                let adres = kanal::adres(&root, nazwa)
                    .map_err(|e| ("RuntimeError".to_owned(), e.to_string()))?;
                let wej_k = Arc::clone(&wej.wejscie);
                let obsluga: Arc<dyn Fn(Strumien) + Send + Sync> = if nazwa == "ster" {
                    Arc::new(move |s| {
                        crate::wejscie::Wejscie::obsluz_ster(&wej_k, s);
                    })
                } else {
                    Arc::new(move |s| {
                        crate::wejscie::Wejscie::obsluz_cua(&wej_k, s);
                    })
                };
                let serwer = crate::kanaly::Serwer::nowy(adres, obsluga, nazwa);
                serwer
                    .start()
                    .map_err(|e| ("RuntimeError".to_owned(), e.to_string()))?;
                nowe.push(serwer);
            }
            stan
                .serwery
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .insert(wejscie_id, nowe);
            Ok(json!(null))
        }
        "wejscie_serwery_stop" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let lista = stan
                .serwery
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&wejscie_id)
                .unwrap_or_default();
            for s in lista {
                s.zamknij();
            }
            Ok(json!(null))
        }
        "wejscie_oznacz_bez_klikania" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let key = tekst_opcjonalny(w, "klucz")?;
            let nr = w.get("nr").and_then(Value::as_u64);
            let adres = tekst_opcjonalny(w, "adres")?.unwrap_or("");
            let klucz = key.and_then(|k| klucz_z_tekstu(&wej.wejscie, k));
            wej.wejscie
                .oznacz_bez_klikania(klucz.as_ref(), nr, adres);
            Ok(json!(null))
        }
        "wejscie_karta_bez_klikania" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let key = tekst_opcjonalny(w, "klucz")?;
            let nr = w.get("nr").and_then(Value::as_u64);
            let adres = tekst_opcjonalny(w, "adres")?.unwrap_or("");
            let klucz = key.and_then(|k| klucz_z_tekstu(&wej.wejscie, k));
            Ok(Value::Bool(
                wej.wejscie.karta_bez_klikania(klucz.as_ref(), nr, adres),
            ))
        }
        "wejscie_platnosci" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            match wej.wejscie._platnosci() {
                Ok(lista) => Ok(Value::Array(
                    lista.into_iter().map(Value::Object).collect(),
                )),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "wejscie_poprzednia_platnosc" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let strona = tekst(w, "strona")?;
            let tytul = tekst(w, "tytul")?;
            match wej.wejscie.poprzednia_platnosc(strona, tytul) {
                Ok(Some(m)) => Ok(Value::Object(m)),
                Ok(None) => Ok(Value::Null),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "wejscie_zapisz_platnosc" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let strona = tekst(w, "strona")?;
            let tytul = tekst(w, "tytul")?;
            let karta = tekst_opcjonalny(w, "karta")?.unwrap_or("");
            let z_sejfu = logiczna(w, "z_sejfu", false);
            let zadanie = tekst_opcjonalny(w, "zadanie")?.unwrap_or("");
            let zgoda = match w.get("zgoda") {
                Some(Value::Object(m)) => Some(m.clone()),
                _ => None,
            };
            let polecenie = tekst_opcjonalny(w, "polecenie")?;
            if let Some(aw) = w.get("awaria_utrwal").and_then(Value::as_bool) {
                crate::zgoda::AWARIA_UTRWAL_KATALOGU.store(aw, Ordering::SeqCst);
            }
            let wynik = wej.wejscie.zapisz_platnosc(
                strona,
                tytul,
                karta,
                z_sejfu,
                zadanie,
                zgoda.as_ref(),
                polecenie,
            );
            crate::zgoda::AWARIA_UTRWAL_KATALOGU.store(false, Ordering::SeqCst);
            match wynik {
                Ok(()) => Ok(json!(null)),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "wejscie_zgoda_platnosci" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let strona = tekst_opcjonalny(w, "strona")?;
            Ok(match wej.wejscie.zgoda_platnosci(strona) {
                Some(m) => Value::Object(m),
                None => Value::Null,
            })
        }
        "wejscie_polecenie" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let p = w.get("p").cloned().unwrap_or_else(|| json!({}));
            let pid = w.get("pid").and_then(Value::as_i64).map(|v| v as i32);
            match wej.wejscie.polecenie(&p, pid) {
                Ok(v) => Ok(v),
                Err(e) => Err(("OSError".to_owned(), e.to_string())),
            }
        }
        "wejscie_w_uzyciu" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let cisza = liczba_f64(w, "cisza")?;
            let teraz = liczba_f64_opcjonalna(w, "teraz")?
                .unwrap_or_else(crate::sterownik::czas);
            Ok(Value::Bool(wej.wejscie.w_uzyciu(cisza, teraz)))
        }
        "wejscie_platnosc_w_toku" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let nr = liczba_u64(w, "nr")?;
            Ok(Value::Bool(wej.wejscie.platnosc_w_toku(nr)))
        }
        "wejscie_platnosci_strony" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            let strona = tekst(w, "strona")?;
            let tytul = tekst(w, "tytul")?;
            match wej.wejscie.platnosci_strony(strona, tytul) {
                Ok(lista) => Ok(Value::Array(
                    lista.into_iter().map(Value::Object).collect(),
                )),
                Err(e) => Err(blad_zgody(e)),
            }
        }
        "wejscie_stan" => {
            let wejscie_id = liczba_u64(w, "wejscie_id")?;
            let wej = wejscie_z_id(stan, wejscie_id)?;
            Ok(wej.wejscie.stan())
        }
        _ => return Ok(None),
    };
    match wynik {
        Ok(v) => Ok(Some(v)),
        Err(e) => Err(e),
    }
}
