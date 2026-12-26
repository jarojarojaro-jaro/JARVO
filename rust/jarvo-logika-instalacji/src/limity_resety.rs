//! Reset limitu konta poza terminem (24.12: właściciel użył zapisanego resetu o 02:12, a sesje i panel o nim nie
//! wiedziały). Każdy odczyt `omp usage --json` jest porównywany z poprzednim: zużycie okna, które spadło przed swoją
//! odnową, to wykorzystany reset. Pierwszy odczyt nadrabia przeszłość z godzinowej historii `omp usage --history`.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use jarvo_fundament::przenosne;
use jarvo_fundament::skrot::sha256_hex;

/// Okna, które liczy konto; okno jednego modelu (`anthropic:7d:fable`) odpada.
const OKNA: [&str; 2] = ["5h", "7d"];
/// Mniejszy spadek to zaokrąglenie po stronie dostawcy.
const SPADEK: f64 = 5.0;
/// Odnowa bywa zaokrąglona, więc tuż przed terminem spadek jest zwykłą odnową.
const LUZ_S: f64 = 60.0;
/// Dwa spadki tak blisko siebie to jeden reset widziany dwa razy.
const TEN_SAM_S: f64 = 3600.0;
/// Przy rzadszych odczytach chwilę resetu wyznacza początek nowego okna 5 h.
const DOKLADNY_S: f64 = 300.0;
const OKNO_5H_S: f64 = 5.0 * 3600.0;
const PAMIETAJ_S: f64 = 30.0 * 86400.0;

/// `<dane>/jarvo/state/limity-resety.json`: ostatnie odczyty i rozpoznane resety, wspólne dla panelu i sesji omp.
pub fn plik(dane: &Path) -> PathBuf {
    dane.join("jarvo").join("state").join("limity-resety.json")
}

struct Odczyt {
    t: f64,
    dostawca: String,
    konto: String,
    /// (okno, procent, odnowa)
    okna: Vec<(String, f64, f64)>,
}

fn sekundy(v: Option<&Value>) -> Option<f64> {
    v.and_then(Value::as_f64).map(|x| x / 1000.0)
}

/// Chwila odnowy okna; nieużyte okno bywa bez niej (`null` albo brak pola).
fn odnowa(v: Option<&Value>, zuzyte: f64) -> Option<f64> {
    if v.is_none_or(Value::is_null) && zuzyte == 0.0 {
        Some(0.0)
    } else {
        sekundy(v)
    }
}

/// Konto bez adresu: skrót, bo plik nie ma nosić danych właściciela.
pub fn konto(email: Option<&Value>) -> String {
    match email.and_then(Value::as_str) {
        Some(e) if !e.is_empty() => sha256_hex(e.to_lowercase().as_bytes())[..12].to_owned(),
        _ => String::new(),
    }
}

fn z_raportow(dane: &Value) -> Vec<Odczyt> {
    let raporty = dane.get("reports").and_then(Value::as_array);
    raporty
        .into_iter()
        .flatten()
        .filter_map(|r| {
            let limity = r.get("limits").and_then(Value::as_array)?;
            let okna = limity
                .iter()
                .filter(|l| l.pointer("/scope/tier").is_none_or(Value::is_null))
                .filter_map(|l| {
                    let id = l.pointer("/window/id").and_then(Value::as_str)?;
                    let zuzyte = l.pointer("/amount/usedFraction").and_then(Value::as_f64)?;
                    let reset = odnowa(l.pointer("/window/resetsAt"), zuzyte)?;
                    OKNA.contains(&id).then(|| (id.to_owned(), zuzyte * 100.0, reset))
                })
                .collect();
            Some(Odczyt {
                t: sekundy(r.get("fetchedAt"))?,
                dostawca: r.get("provider").and_then(Value::as_str)?.to_owned(),
                konto: konto(r.pointer("/metadata/email")),
                okna,
            })
        })
        .collect()
}

fn z_historii(dane: &Value) -> Vec<Odczyt> {
    let mut odczyty: Vec<Odczyt> = Vec::new();
    for w in dane.get("entries").and_then(Value::as_array).into_iter().flatten() {
        let (Some(t), Some(dostawca), Some(id), Some(zuzyte)) = (
            sekundy(w.get("recordedAt")),
            w.get("provider").and_then(Value::as_str),
            w.get("limitId").and_then(Value::as_str),
            w.get("usedFraction").and_then(Value::as_f64),
        ) else {
            continue;
        };
        let Some(reset) = odnowa(w.get("resetsAt"), zuzyte) else {
            continue;
        };
        let Some(okno) = id.strip_prefix(dostawca).and_then(|x| x.strip_prefix(':')) else {
            continue;
        };
        if !OKNA.contains(&okno) {
            continue;
        }
        let konto = konto(w.get("email"));
        let okno = (okno.to_owned(), zuzyte * 100.0, reset);
        match odczyty
            .iter_mut()
            .find(|o| o.t == t && o.dostawca == dostawca && o.konto == konto)
        {
            Some(o) => o.okna.push(okno),
            None => odczyty.push(Odczyt {
                t,
                dostawca: dostawca.to_owned(),
                konto,
                okna: vec![okno],
            }),
        }
    }
    odczyty.sort_by(|a, b| a.t.total_cmp(&b.t));
    odczyty
}

fn liczba(v: &Value, pole: &str) -> f64 {
    v.get(pole).and_then(Value::as_f64).unwrap_or(0.0)
}

fn dopisz(ostatnie: &mut Map<String, Value>, resety: &mut Vec<Value>, o: &Odczyt) {
    let mut od = 0.0;
    let mut wazny_do: f64 = 0.0;
    let mut spadki = Vec::new();
    for (okno, procent, reset) in &o.okna {
        let klucz = format!("{}/{}/{okno}", o.dostawca, o.konto);
        if let Some(p) = ostatnie.get(&klucz) {
            if o.t <= liczba(p, "t") {
                continue;
            }
            let przed = liczba(p, "procent");
            if o.t < liczba(p, "reset") - LUZ_S && przed - procent >= SPADEK {
                od = liczba(p, "t");
                let koniec = if *reset > 0.0 { *reset } else { liczba(p, "reset") };
                wazny_do = wazny_do.max(koniec);
                spadki.push(json!({"id": okno, "przed": przed.round(), "po": procent.round()}));
            }
        }
        ostatnie.insert(klucz, json!({"t": o.t, "procent": procent, "reset": reset}));
    }
    let ten_sam =
        |r: &Value| r["dostawca"] == o.dostawca && r["konto"] == o.konto && o.t - liczba(r, "kiedy") < TEN_SAM_S;
    if spadki.is_empty() || resety.iter().any(ten_sam) {
        return;
    }
    let rzadko = o.t - od > DOKLADNY_S;
    // początek okna 5 h jest zaokrąglony w dół, więc może wypaść chwilę przed poprzednim odczytem
    let poczatek = o.okna.iter().find(|x| x.0 == "5h").map(|x| x.2 - OKNO_5H_S);
    let kiedy = match poczatek {
        Some(p) if rzadko && p > od - 600.0 && p <= o.t => p.max(od),
        _ => o.t,
    };
    resety.push(
        json!({"dostawca": o.dostawca, "konto": o.konto, "kiedy": kiedy, "okolo": rzadko, "do": wazny_do,
        "okna": spadki}),
    );
}

/// Nowy odczyt (`omp usage --json`) do pliku; wynik: znane resety. `historia` jest pytana tylko raz, gdy pliku nie ma.
pub fn zapisz(plik: &Path, raporty: &Value, historia: impl FnOnce() -> Option<Value>) -> Vec<Value> {
    let nowe = z_raportow(raporty);
    let czytaj_stan = || {
        fs::read(plik)
            .ok()
            .and_then(|b| jarvo_fundament::json::z_bajtow(&b).ok())
    };
    if nowe.is_empty() && !plik.exists() {
        return Vec::new();
    }
    // historia() potrafi trwać do 45 s, więc idzie przed wzięciem blokady pliku
    let dane_historii = if !nowe.is_empty() && czytaj_stan().is_none() {
        historia().as_ref().map(z_historii).unwrap_or_default()
    } else {
        Vec::new()
    };
    let zamek = przenosne::Zamek::new(&plik.with_extension("lock"), true);
    let _blokada = zamek.zajmij(&mut || Ok(())).ok();
    let stan = czytaj_stan();
    let mut ostatnie = Map::new();
    let mut resety = Vec::new();
    match &stan {
        Some(s) => {
            ostatnie = s
                .get("ostatnie")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            resety = s.get("resety").and_then(Value::as_array).cloned().unwrap_or_default();
        }
        None if nowe.is_empty() => return resety,
        None => {
            for o in &dane_historii {
                dopisz(&mut ostatnie, &mut resety, o);
            }
        }
    }
    let przed = ostatnie.clone();
    for o in &nowe {
        dopisz(&mut ostatnie, &mut resety, o);
    }
    if stan.is_none() || ostatnie != przed {
        let teraz = nowe.iter().map(|o| o.t).fold(0.0, f64::max);
        resety.retain(|r| teraz - liczba(r, "kiedy") < PAMIETAJ_S);
        ostatnie.retain(|_, p| teraz - liczba(p, "t") < PAMIETAJ_S);
        let tresc = json!({"ostatnie": ostatnie, "resety": resety}).to_string();
        // nieudany zapis znaczy tylko tyle, że następny odczyt porówna się ze starszym
        let _ = plik.parent().map(fs::create_dir_all);
        let _ = przenosne::zapisz_atomowo(plik, tresc.as_bytes(), Some(0o600), 3);
    }
    resety
}

/// Resety zapisane w pliku, bez pytania dostawcy.
pub(crate) fn wczytaj(plik: &Path) -> Vec<Value> {
    let stan = fs::read(plik)
        .ok()
        .and_then(|b| jarvo_fundament::json::z_bajtow(&b).ok());
    stan.and_then(|s| s.get("resety").and_then(Value::as_array).cloned())
        .unwrap_or_default()
}

/// Ostatni reset konta, dopóki trwa okno, które zaczął; `konto` puste = dowolne konto dostawcy.
pub fn aktualny<'a>(resety: &'a [Value], dostawca: &str, konto: &str, teraz: f64) -> Option<&'a Value> {
    resety
        .iter()
        .filter(|r| r["dostawca"] == dostawca && (konto.is_empty() || r["konto"] == konto) && teraz < liczba(r, "do"))
        .max_by(|a, b| liczba(a, "kiedy").total_cmp(&liczba(b, "kiedy")))
}

/// „reset wykorzystany ok. 24.12 02:10” do linii modelu i `jarvo stan`.
pub(crate) fn opis(reset: &Value, teraz: f64) -> String {
    let okolo = if reset["okolo"] == true { "ok. " } else { "" };
    format!(
        "reset wykorzystany {okolo}{}",
        crate::paczka::format_kiedy(liczba(reset, "kiedy"), teraz)
    )
}

#[cfg(test)]
mod testy {
    use super::*;

    const T: f64 = 1_798_070_000.0;

    fn raport(t: f64, okna: &[(&str, f64, f64)]) -> Value {
        let limity: Vec<Value> = okna
            .iter()
            .map(|(id, p, r)| json!({"scope": {}, "window": {"id": id, "resetsAt": r * 1000.0}, "amount": {"usedFraction": p / 100.0}}))
            .collect();
        json!({"reports": [{"provider": "anthropic", "fetchedAt": t * 1000.0, "metadata": {"email": "a@b.pl"}, "limits": limity}]})
    }

    fn wpis(t: f64, id: &str, p: f64, r: f64) -> Value {
        json!({"recordedAt": t * 1000.0, "provider": "anthropic", "email": "a@b.pl", "limitId": id,
            "usedFraction": p / 100.0, "resetsAt": r * 1000.0})
    }

    #[test]
    fn spadek_przed_odnowa_to_reset_a_zwykla_odnowa_nie() {
        let kat = jarvo_fundament::testowe::Katalog::nowy();
        let p = plik(kat.sciezka());
        let tydzien = T + 3.0 * 86400.0;
        let bez = || None;
        assert!(zapisz(&p, &raport(T, &[("5h", 80.0, T + 100.0), ("7d", 97.0, tydzien)]), bez).is_empty());
        // okno 5 h odnowiło się w terminie, tydzień drgnął o zaokrąglenie
        let r = zapisz(
            &p,
            &raport(T + 200.0, &[("5h", 0.0, T + 18200.0), ("7d", 96.0, tydzien)]),
            bez,
        );
        assert!(r.is_empty());
        let r = zapisz(
            &p,
            &raport(T + 260.0, &[("5h", 0.0, T + 18200.0), ("7d", 2.0, tydzien)]),
            bez,
        );
        assert_eq!(
            (r.len(), &r[0]["kiedy"], &r[0]["okolo"]),
            (1, &json!(T + 260.0), &json!(false))
        );
        assert_eq!(r[0]["okna"], json!([{"id": "7d", "przed": 96.0, "po": 2.0}]));
        // spóźniona stara odpowiedź i ten sam odczyt niczego nie dokładają
        zapisz(&p, &raport(T + 210.0, &[("7d", 97.0, tydzien)]), bez);
        assert_eq!(zapisz(&p, &raport(T + 260.0, &[("7d", 2.0, tydzien)]), bez).len(), 1);
        assert!(aktualny(&wczytaj(&p), "anthropic", "", T + 300.0).is_some());
        assert!(
            aktualny(&wczytaj(&p), "anthropic", "", tydzien + 1.0).is_none(),
            "po odnowie tygodnia nieaktualny"
        );
        assert!(!fs::read_to_string(&p).unwrap().contains("a@b.pl"));
    }

    #[test]
    fn historia_nadrabia_reset_i_jego_godzine() {
        let kat = jarvo_fundament::testowe::Katalog::nowy();
        let p = plik(kat.sciezka());
        let (przed, po, tydzien) = (T, T + 3560.0, T + 3.0 * 86400.0);
        let klik = T + 720.0;
        let historia = json!({"entries": [
            wpis(przed, "anthropic:5h", 24.0, T + 8000.0), wpis(przed, "anthropic:7d", 97.0, tydzien),
            wpis(przed, "anthropic:7d:fable", 50.0, tydzien), wpis(po, "anthropic:7d:fable", 0.0, tydzien),
            wpis(po, "anthropic:5h", 9.0, klik + OKNO_5H_S), wpis(po, "anthropic:7d", 2.0, tydzien)]});
        let teraz = raport(T + 9000.0, &[("5h", 12.0, klik + OKNO_5H_S), ("7d", 3.0, tydzien)]);
        let r = zapisz(&p, &teraz, || Some(historia));
        assert_eq!(r.len(), 1);
        assert_eq!((&r[0]["kiedy"], &r[0]["okolo"]), (&json!(klik), &json!(true)));
        assert!(opis(&r[0], T).starts_with("reset wykorzystany ok. "));
        zapisz(&p, &teraz, || panic!("historia tylko raz"));
    }

    #[test]
    fn reset_z_pustym_resets_at_przy_zerowym_zuzyciu() {
        let bez = || None;
        let raport_null = |t: f64, p: f64| {
            json!({"reports": [{"provider": "anthropic", "fetchedAt": t * 1000.0, "metadata": {"email": "a@b.pl"},
                "limits": [{"scope": {}, "window": {"id": "5h", "resetsAt": Value::Null}, "amount": {"usedFraction": p / 100.0}}]}]})
        };
        // reset przed odnową: 0% i resetsAt: null
        let kat = jarvo_fundament::testowe::Katalog::nowy();
        let p = plik(kat.sciezka());
        assert!(zapisz(&p, &raport(T, &[("5h", 80.0, T + 1000.0)]), bez).is_empty());
        let r = zapisz(&p, &raport_null(T + 100.0, 0.0), bez);
        assert_eq!(r.len(), 1, "resetsAt: null przy 0% przed końcem okna to reset");
        assert_eq!(r[0]["okna"], json!([{"id": "5h", "przed": 80.0, "po": 0.0}]));
        assert!(aktualny(&wczytaj(&p), "anthropic", "", T + 200.0).is_some());
        assert!(aktualny(&wczytaj(&p), "anthropic", "", T + 1001.0).is_none());

        // zwykła odnowa w terminie dalej nie jest resetem
        let kat2 = jarvo_fundament::testowe::Katalog::nowy();
        let p2 = plik(kat2.sciezka());
        assert!(zapisz(&p2, &raport(T, &[("5h", 80.0, T + 100.0)]), bez).is_empty());
        assert!(zapisz(&p2, &raport_null(T + 200.0, 0.0), bez).is_empty());
        // resetsAt: null przy niezerowym zużyciu dalej odpada
        let kat3 = jarvo_fundament::testowe::Katalog::nowy();
        let p3 = plik(kat3.sciezka());
        assert!(zapisz(&p3, &raport(T, &[("5h", 80.0, T + 1000.0)]), bez).is_empty());
        assert!(zapisz(&p3, &raport_null(T + 100.0, 50.0), bez).is_empty());
    }

    #[test]
    fn reset_bez_pola_resets_at_i_z_historii() {
        let kat = jarvo_fundament::testowe::Katalog::nowy();
        let p = plik(kat.sciezka());
        let mut po = wpis(T + 100.0, "anthropic:5h", 0.0, 0.0);
        po["resetsAt"] = Value::Null;
        let historia = json!({"entries": [wpis(T, "anthropic:5h", 80.0, T + 1000.0), po]});
        let teraz = raport(T + 9000.0, &[("7d", 3.0, T + 3.0 * 86400.0)]);
        assert_eq!(
            zapisz(&p, &teraz, || Some(historia)).len(),
            1,
            "historia z resetsAt: null"
        );

        let kat2 = jarvo_fundament::testowe::Katalog::nowy();
        let p2 = plik(kat2.sciezka());
        zapisz(&p2, &raport(T, &[("5h", 80.0, T + 1000.0)]), || None);
        let mut bez_pola = raport(T + 100.0, &[("5h", 0.0, 0.0)]);
        bez_pola["reports"][0]["limits"][0]["window"] = json!({"id": "5h"});
        assert_eq!(zapisz(&p2, &bez_pola, || None).len(), 1, "raport bez pola resetsAt");
    }

    #[test]
    fn zapisz_trzyma_zamek_i_pyta_historie_poza_blokada() {
        let kat = jarvo_fundament::testowe::Katalog::nowy();
        let p = plik(kat.sciezka());
        let zamek_sciezka = p.with_extension("lock");
        let zamek = przenosne::Zamek::new(&zamek_sciezka, false);
        let zamek_w_historii = zamek_sciezka.clone();
        let mut sprawdzono_historie = false;
        let _ = zapisz(&p, &raport(T, &[("5h", 80.0, T + 1000.0)]), || {
            let proba = przenosne::Zamek::new(&zamek_w_historii, false).zajmij(&mut || Ok(()));
            assert!(proba.is_ok(), "historia() musi działać poza blokadą pliku");
            sprawdzono_historie = true;
            None
        });
        assert!(sprawdzono_historie);

        let blokada = zamek.zajmij(&mut || Ok(())).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let p_watek = p.clone();
        let watek = std::thread::spawn(move || {
            let w = zapisz(&p_watek, &raport(T + 120.0, &[("5h", 90.0, T + 1000.0)]), || None);
            let _ = tx.send(w);
        });
        assert!(
            rx.recv_timeout(std::time::Duration::from_millis(150)).is_err(),
            "zapisz() musi czekać na zwolnienie zamka"
        );
        // pod blokadą dopisujemy reset; zapisz() w wątku musi poczekać i go zachować
        let mut stan: Value = jarvo_fundament::json::z_bajtow(&fs::read(&p).unwrap()).unwrap();
        stan["resety"] = json!([{"dostawca": "anthropic", "konto": konto(Some(&json!("a@b.pl"))),
            "kiedy": T + 60.0, "okolo": false, "do": T + 1000.0, "okna": []}]);
        przenosne::zapisz_atomowo(&p, stan.to_string().as_bytes(), Some(0o600), 3).unwrap();
        drop(blokada);
        watek.join().unwrap();
        assert_eq!(
            wczytaj(&p).len(),
            1,
            "zapisz() nie może nadpisać resetu zapisanego pod blokadą"
        );
    }
}
