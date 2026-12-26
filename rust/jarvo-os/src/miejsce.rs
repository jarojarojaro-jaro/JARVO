//! „Czy jest miejsce?”: ciężka praca pyta oś, zanim ruszy (docs/HQ.md „Miejsce na ciężką pracę”).
//!
//! `jarvo flota miejsce` i funkcja `zapytaj` odpowiadają tym samym: wolne (i od razu rezerwacja), zajęte przez kogo
//! i do kiedy mniej więcej, albo idź na maszynę, która jest wolna. Stan bierze się z obrazu, który panel zapisuje co
//! kilka sekund (`flota-teraz.json`); bez świeżego obrazu maszyna mierzy się sama. Rezerwacja zajmuje miejsce od razu,
//! więc dwie prace pytające w tej samej sekundzie nie dostaną tego samego rdzenia.
//!
//! Pierwszeństwo ma to, na co czeka właściciel: jego pracy nie zatrzymuje praca w tle (system i tak oddaje jej
//! procesor), a praca w tle zostawia jej zapas.

use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value, json};

use jarvo_fundament::json::dumps;
use jarvo_fundament::{Blad, przenosne};

use crate::zuzycie::{Obraz, Pomiar, Reguly, Zdalna};

pub const PLIK_OBRAZU: &str = "flota-teraz.json";
pub(crate) const PLIK_REZERWACJI: &str = "flota-rezerwacje.json";
pub(crate) const PLIK_MASZYN: &str = "flota-maszyny.json";
pub(crate) const PLIK_ZDALNYCH: &str = "flota-zdalne.json";
pub const SERWER: &str = "serwer";
/// Kod wyjścia `jarvo flota miejsce`, gdy nie ma miejsca (jak EX_TEMPFAIL: spróbuj później albo gdzie indziej).
pub(crate) const KOD_ZAJETE: i32 = 75;
/// Ile maszyny wolno zająć pracom floty, gdy konfiguracja nie mówi inaczej.
pub(crate) const LIMIT: f64 = 0.8;
/// Od takiej części czasu spędzonej na czekaniu na procesor Jarvo odpowiada wolniej (na co dzień 0,01 do 0,03).
const JARVO_CZEKA: f64 = 0.15;
const SWIEZY_S: f64 = 20.0;
/// Tyle praca się rozpędza: do tej chwili liczy się jej rezerwacja, potem prawdziwe zużycie.
const ROZPED_S: f64 = 60.0;
/// Rezerwacja bez procesu, który by ją trzymał.
const BEZ_PROCESU_S: f64 = 90.0;
/// Zapas dla pracy, na którą czeka właściciel, i od ilu rdzeni taka praca się liczy.
const ZAPAS_WLASCICIELA: f64 = 1.0;
const POMIAR_ZDALNYCH_S: f64 = 240.0;
/// Świeżość, przy której pytanie o wolną maszynę nie mierzy jeszcze raz.
const ZDALNE_CO_S: f64 = 45.0;
const LIMIT_POMIARU_S: u64 = 60;

#[derive(Debug, Clone, PartialEq)]
pub struct Maszyna {
    pub id: String,
    pub nazwa: String,
    pub wzory: Vec<String>,
    pub rdzenie: f64,
    /// Przyjmuje ciężką pracę zamiast serwera.
    pub ciezka: bool,
    /// Jak tam pójść: polecenie albo zdanie dla agenta.
    pub jak: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Konfiguracja {
    pub limit: f64,
    pub maszyny: Vec<Maszyna>,
    /// Polecenie, które podaje obciążenie maszyn: `{"flota-01": {"stan", "cpu", "rdzenie", "pamiec", "pamiec_razem", "at"}}`.
    pub pomiar: Vec<String>,
}

impl Konfiguracja {
    pub fn wczytaj(konfig: &Path) -> Self {
        Self::z_json(&czytaj(&konfig.join(PLIK_MASZYN)))
    }

    fn z_json(d: &Value) -> Self {
        let napis = |v: &Value, k: &str| v[k].as_str().unwrap_or("").to_owned();
        let lista = |v: &Value| -> Vec<String> {
            v.as_array()
                .into_iter()
                .flatten()
                .filter_map(|x| x.as_str().map(str::to_owned))
                .collect()
        };
        let maszyny = d["maszyny"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|m| {
                let id = napis(m, "id");
                let nazwa = napis(m, "nazwa");
                (!id.is_empty() && id != SERWER).then(|| Maszyna {
                    nazwa: if nazwa.is_empty() { id.clone() } else { nazwa },
                    wzory: lista(&m["wzory"]),
                    rdzenie: m["rdzenie"].as_f64().unwrap_or(0.0),
                    ciezka: m["ciezka"].as_bool().unwrap_or(false),
                    jak: napis(m, "jak"),
                    id,
                })
            })
            .collect();
        Konfiguracja {
            limit: d["limit"].as_f64().filter(|l| *l > 0.0 && *l <= 1.0).unwrap_or(LIMIT),
            maszyny,
            pomiar: lista(&d["pomiar"]),
        }
    }

    pub fn zdalne(&self) -> Vec<Zdalna> {
        self.maszyny
            .iter()
            .map(|m| Zdalna {
                id: m.id.clone(),
                wzory: m.wzory.clone(),
            })
            .collect()
    }
}

pub fn czytaj(plik: &Path) -> Value {
    std::fs::read(plik)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or(Value::Null)
}

/// Stan maszyny jednym słowem: `pelna` (praca na całym limicie floty), `zajeta`, `wolna`.
pub(crate) fn stan_maszyny(zajete: f64, rdzenie: f64, limit: f64) -> &'static str {
    let udzial = zajete / (rdzenie * limit).max(0.1);
    if udzial >= 0.9 {
        "pelna"
    } else if udzial >= 0.6 {
        "zajeta"
    } else {
        "wolna"
    }
}

/// O co pyta ciężka praca.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Prosba {
    /// Właściciel w obrazie (`s:op/Nazwa`, `karta:t_…`, `sesja:…`), pusty = nieznany.
    pub kto: String,
    pub nazwa: String,
    pub opis: String,
    pub rdzenie: f64,
    pub minuty: Option<f64>,
    /// Czeka na to właściciel; bez wskazania rozstrzyga obraz.
    pub wlasciciel: Option<bool>,
    /// Proces, który trzyma rezerwację.
    pub pid: Option<i32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Odpowiedz {
    /// Rusza tutaj; tyle rdzeni jest wolnych.
    Wolne { wolne: f64 },
    /// Idź na wolną maszynę; tutaj zajęte przez tych.
    Idz { maszyna: Maszyna, zajete: Zajete },
    /// Nigdzie nie ma miejsca.
    Czekaj { zajete: Zajete },
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Zajete {
    pub kto: String,
    pub opis: String,
    pub rdzenie: f64,
    pub od: Option<f64>,
    pub do_: Option<f64>,
}

fn lista<'a>(d: &'a Value, k: &str) -> &'a [Value] {
    d[k].as_array().map_or(&[], Vec::as_slice)
}

fn nazwana(p: &Value) -> bool {
    !matches!(p["rodzaj"].as_str(), Some("tlo" | "system"))
}

/// Czyste rozstrzygnięcie: obraz floty, żywe rezerwacje i pytanie → odpowiedź.
pub(crate) fn rozstrzygnij(
    obraz: &Value,
    rezerwacje: &[Value],
    p: &Prosba,
    konf: &Konfiguracja,
    teraz: f64,
) -> Odpowiedz {
    let serwer = lista(obraz, "maszyny")
        .iter()
        .find(|m| m["id"] == SERWER)
        .unwrap_or(&Value::Null);
    // pomiar jest tylko na Linuksie z cgroup v2; bez niego liczą się rdzenie komputera i rezerwacje
    let rdzenie = serwer["rdzenie"]
        .as_f64()
        .unwrap_or_else(|| std::thread::available_parallelism().map_or(1.0, |n| n.get() as f64));
    let pojemnosc = rdzenie * konf.limit;
    // cały limit nigdy nie jest wolny, więc prośba o tyle albo więcej rusza na pustym komputerze
    let potrzeba = p.rdzenie.min(pojemnosc * 0.9);
    let prace = lista(obraz, "prace");
    let cpu = |x: &Value| x["cpu"].as_f64().unwrap_or(0.0);
    let ma = |x: &Value| x["wlasciciel"].as_bool().unwrap_or(false);
    let moje = |x: &Value| !p.kto.is_empty() && x["id"] == p.kto.as_str();
    let wlasciciela = p.wlasciciel.unwrap_or_else(|| prace.iter().any(|x| moje(x) && ma(x)));
    // świeża rezerwacja zajmuje swoje rdzenie, zanim widać ją w pomiarze
    let zarezerwowane = |r: &Value, maszyna: &str| -> f64 {
        if r["maszyna"] != maszyna || teraz - r["od"].as_f64().unwrap_or(0.0) > ROZPED_S {
            return 0.0;
        }
        let ile = r["rdzenie"].as_f64().unwrap_or(1.0);
        let widac = prace.iter().find(|x| x["id"] == r["kto"]).map_or(0.0, cpu);
        if maszyna == SERWER { (ile - widac).max(0.0) } else { ile }
    };
    let wszystko = serwer["zajete"].as_f64().unwrap_or(0.0);
    let zabrane = serwer["zabrane"].as_f64().unwrap_or(0.0);
    let ustapi: f64 = prace.iter().filter(|x| nazwana(x) && !ma(x)).map(cpu).sum();
    let zajete = if wlasciciela {
        // praca w tle ustępuje: licznikiem jest to, co zostanie, gdy odda procesor
        (wszystko - ustapi).max(0.0)
            + rezerwacje
                .iter()
                .filter(|r| r["wlasciciel"] == true)
                .map(|r| zarezerwowane(r, SERWER))
                .sum::<f64>()
    } else {
        let czeka = prace.iter().any(|x| ma(x) && !moje(x) && nazwana(x));
        wszystko
            + zabrane
            + rezerwacje.iter().map(|r| zarezerwowane(r, SERWER)).sum::<f64>()
            + if czeka { ZAPAS_WLASCICIELA } else { 0.0 }
    };
    let wolne = pojemnosc - zajete;
    let miesci_sie = wolne >= potrzeba;
    if miesci_sie && p.rdzenie <= pojemnosc {
        return Odpowiedz::Wolne { wolne };
    }
    let zajete = najciezsza(prace, rezerwacje, p);
    let wolna = konf.maszyny.iter().filter(|m| m.ciezka).find(|m| {
        let Some(s) = lista(obraz, "maszyny").iter().find(|x| x["id"] == m.id.as_str()) else {
            return false;
        };
        let rdzenie = if m.rdzenie > 0.0 { m.rdzenie } else { 4.0 };
        let swiezy = teraz - s["pomiar_at"].as_f64().unwrap_or(0.0) < POMIAR_ZDALNYCH_S;
        let zmierzone = s["zajete"].as_f64().filter(|_| swiezy);
        // bez pomiaru maszyna, na której ktoś pracuje, jest zajęta
        let obciazenie = zmierzone.unwrap_or(if lista(s, "kto").is_empty() { 0.0 } else { rdzenie });
        let obiecane: f64 = rezerwacje.iter().map(|r| zarezerwowane(r, &m.id)).sum();
        s["stan"] != "niedostepna" && rdzenie * konf.limit - obciazenie - obiecane >= p.rdzenie
    });
    match wolna {
        Some(m) => Odpowiedz::Idz {
            maszyna: m.clone(),
            zajete,
        },
        // większa niż ten komputer i żadna maszyna floty jej nie weźmie: bierze to, co jest tutaj
        None if miesci_sie => Odpowiedz::Wolne { wolne },
        None => Odpowiedz::Czekaj { zajete },
    }
}

/// Kto trzyma serwer: praca z największym zużyciem poza pytającą, a przy pustym pomiarze świeża rezerwacja.
fn najciezsza(prace: &[Value], rezerwacje: &[Value], p: &Prosba) -> Zajete {
    let napis = |v: &Value| v.as_str().unwrap_or("").to_owned();
    let rez = |kto: &str| rezerwacje.iter().find(|r| !kto.is_empty() && r["kto"] == kto);
    let cpu = |x: &Value| x["cpu"].as_f64().unwrap_or(0.0);
    // praca w tle puszczona przez podagenta liczy się razem z nim
    let razem = |x: &Value| {
        cpu(x)
            + prace
                .iter()
                .filter(|y| y["rodzic"] == x["id"] && y["rodzaj"] == "praca")
                .map(cpu)
                .sum::<f64>()
    };
    let praca = prace
        .iter()
        .filter(|x| nazwana(x) && x["id"] != p.kto.as_str())
        .map(|x| (x, if x["rodzaj"] == "podagent" { razem(x) } else { cpu(x) }))
        .filter(|(_, c)| *c >= 0.2)
        .max_by(|a, b| a.1.total_cmp(&b.1));
    if let Some((x, ile)) = praca {
        let r = rez(x["id"].as_str().unwrap_or(""));
        return Zajete {
            kto: napis(&x["nazwa"]),
            opis: r.map_or_else(|| napis(&x["opis"]), |r| napis(&r["opis"])),
            rdzenie: ile,
            od: x["od"].as_f64(),
            do_: r.and_then(|r| r["do"].as_f64()).or_else(|| x["do"].as_f64()),
        };
    }
    rezerwacje
        .iter()
        .filter(|r| r["maszyna"] == SERWER && r["kto"] != p.kto.as_str())
        .max_by(|a, b| {
            let c = |x: &Value| x["rdzenie"].as_f64().unwrap_or(0.0);
            c(a).total_cmp(&c(b))
        })
        .map_or_else(Zajete::default, |r| Zajete {
            kto: napis(&r["nazwa"]),
            opis: napis(&r["opis"]),
            rdzenie: r["rdzenie"].as_f64().unwrap_or(0.0),
            od: r["od"].as_f64(),
            do_: r["do"].as_f64(),
        })
}

/// Start procesu z `/proc`, żeby numer użyty ponownie nie trzymał cudzej rezerwacji.
#[cfg(target_os = "linux")]
fn start_procesu(pid: i32) -> Option<u64> {
    let t = std::fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let mut pola = t.get(t.rfind(')')? + 2..)?.split(' ');
    (pola.next()? != "Z").then_some(())?;
    pola.nth(18)?.parse().ok()
}

#[cfg(not(target_os = "linux"))]
fn start_procesu(_pid: i32) -> Option<u64> {
    None
}

fn zywa_bez_startu(pid: i32, r: &Value, teraz: f64) -> bool {
    r["do"].as_f64().is_none_or(|d| teraz < d)
        && jarvo_logika_instalacji::odinstalowanie::zyje_z(pid, &mut || Ok(())).unwrap_or(false)
}

fn zywa(r: &Value, teraz: f64) -> bool {
    if r["pid"].is_null() {
        return teraz - r["od"].as_f64().unwrap_or(0.0) < BEZ_PROCESU_S;
    }
    let Some(pid) = r["pid"].as_i64().and_then(|p| i32::try_from(p).ok()).filter(|p| *p > 0) else {
        return false;
    };
    if cfg!(target_os = "linux") {
        r["start"].as_u64().is_some_and(|s| start_procesu(pid) == Some(s))
    } else {
        zywa_bez_startu(pid, r, teraz)
    }
}

/// Żywe rezerwacje; do odczytu bez blokady (zapis jest atomowy).
pub fn rezerwacje(stan: &Path, teraz: f64) -> Vec<Value> {
    let d = czytaj(&stan.join(PLIK_REZERWACJI));
    lista(&d, "lista").iter().filter(|r| zywa(r, teraz)).cloned().collect()
}

/// Jedna funkcja dla programów Jarva: zapytaj o miejsce i od razu je zajmij. Odczyt i zapis rezerwacji idą pod
/// jedną blokadą, więc dwa pytania naraz nie dostaną tego samego miejsca.
pub(crate) fn zapytaj(stan: &Path, konf: &Konfiguracja, p: &Prosba) -> Result<Odpowiedz, Blad> {
    let blokada = stan.join("flota-rezerwacje.lock");
    let zamek = File::options()
        .create(true)
        .write(true)
        .truncate(false)
        .open(&blokada)
        .map_err(|e| Blad::systemu(e, &blokada))?;
    let mut obraz = swiezy_obraz(stan, konf);
    if !matches!(
        rozstrzygnij(
            &obraz,
            &rezerwacje(stan, crate::czas::epoch()),
            p,
            konf,
            crate::czas::epoch()
        ),
        Odpowiedz::Wolne { .. }
    ) {
        // tutaj nie ma miejsca: dokąd iść, mówi świeży stan pozostałych maszyn
        odswiez_zdalne(stan, konf, ZDALNE_CO_S);
        doloz_zdalne(stan, konf, &mut obraz);
    }
    zamek.lock().map_err(|e| Blad::systemu(e, &blokada))?;
    let teraz = crate::czas::epoch();
    let mut zajete = rezerwacje(stan, teraz);
    // to samo zadanie pyta drugi raz (kolejny etap): nowa rezerwacja zastępuje starą
    zajete.retain(|r| match p.pid {
        Some(pid) => r["pid"].as_i64() != Some(i64::from(pid)),
        None => !(r["pid"].is_null() && r["kto"] == p.kto.as_str() && r["opis"] == p.opis.as_str()),
    });
    let odp = rozstrzygnij(&obraz, &zajete, p, konf, teraz);
    let maszyna = match &odp {
        Odpowiedz::Wolne { .. } => Some(SERWER),
        Odpowiedz::Idz { maszyna, .. } => Some(maszyna.id.as_str()),
        Odpowiedz::Czekaj { .. } => None,
    };
    if let Some(maszyna) = maszyna {
        // na zdalną maszynę praca dopiero pojedzie: rezerwacja trzyma jej miejsce przez chwilę, potem widać pomiar
        let pid = p.pid.filter(|_| maszyna == SERWER);
        zajete.push(json!({
            "kto": p.kto, "nazwa": p.nazwa, "opis": p.opis, "maszyna": maszyna, "rdzenie": p.rdzenie,
            "od": teraz, "do": p.minuty.map(|m| teraz + m * 60.0), "pid": pid,
            "start": pid.and_then(start_procesu), "wlasciciel": wlasciciela(&obraz, p),
        }));
    }
    przenosne::zapisz_atomowo(
        &stan.join(PLIK_REZERWACJI),
        dumps(&json!({"lista": zajete}), false, false, None).as_bytes(),
        Some(0o600),
        10,
    )?;
    Ok(odp)
}

fn wlasciciela(obraz: &Value, p: &Prosba) -> bool {
    p.wlasciciel.unwrap_or_else(|| {
        !p.kto.is_empty()
            && lista(obraz, "prace")
                .iter()
                .any(|x| x["id"] == p.kto.as_str() && x["wlasciciel"] == true)
    })
}

/// Obraz z panelu, a gdy panel nie działa, własny pomiar jednej sekundy (bez nazw prac).
fn swiezy_obraz(stan: &Path, konf: &Konfiguracja) -> Value {
    let d = czytaj(&stan.join(PLIK_OBRAZU));
    if crate::czas::epoch() - d["at"].as_f64().unwrap_or(0.0) < SWIEZY_S {
        return d;
    }
    let mut maszyny = Vec::new();
    if let Some(o) = zmierz_teraz(konf) {
        maszyny.push(serwer_json(&o, konf.limit));
    }
    json!({"maszyny": maszyny, "prace": []})
}

/// Obciążenie pozostałych maszyn poleceniem z konfiguracji, gdy ostatnie ma więcej niż `co_s` sekund.
pub fn odswiez_zdalne(stan: &Path, konf: &Konfiguracja, co_s: f64) -> bool {
    odswiez_zdalne_z_limitem(stan, konf, co_s, Duration::from_secs(LIMIT_POMIARU_S))
}

fn odswiez_zdalne_z_limitem(stan: &Path, konf: &Konfiguracja, co_s: f64, limit: Duration) -> bool {
    let plik = stan.join(PLIK_ZDALNYCH);
    let Some((program, argi)) = konf.pomiar.split_first() else {
        return false;
    };
    if crate::czas::epoch() - czytaj(&plik)["at"].as_f64().unwrap_or(0.0) < co_s {
        return false;
    }
    let mut cmd = std::process::Command::new(program);
    cmd.args(argi).stdin(std::process::Stdio::null());
    let maszyny = jarvo_fundament::proces::proba(&mut cmd, limit)
        .ok()
        .flatten()
        .and_then(|o| serde_json::from_slice::<Value>(&o.stdout).ok())
        .filter(Value::is_object)
        .unwrap_or_else(|| json!({}));
    let d = json!({"at": crate::czas::epoch(), "maszyny": maszyny});
    przenosne::zapisz_atomowo(&plik, d.to_string().as_bytes(), Some(0o600), 10).is_ok()
}

/// Ostatni pomiar maszyn dołożony do obrazu; maszyna spoza obrazu dostaje swój wiersz.
pub fn doloz_zdalne(stan: &Path, konf: &Konfiguracja, obraz: &mut Value) {
    let d = czytaj(&stan.join(PLIK_ZDALNYCH));
    let Some(maszyny) = obraz["maszyny"].as_array_mut() else {
        return;
    };
    for m in &konf.maszyny {
        let nr = maszyny
            .iter()
            .position(|x| x["id"] == m.id.as_str())
            .unwrap_or_else(|| {
                maszyny
                    .push(json!({"id": m.id, "nazwa": m.nazwa, "rdzenie": m.rdzenie, "ciezka": m.ciezka, "kto": []}));
                maszyny.len() - 1
            });
        let (wiersz, z) = (&mut maszyny[nr], &d["maszyny"][&m.id]);
        if !z.is_object() {
            continue;
        }
        let rdzenie = z["rdzenie"].as_f64().filter(|r| *r > 0.0).unwrap_or(m.rdzenie);
        let zajete = z["cpu"].as_f64().map(|c| zaokr(c / 100.0 * rdzenie));
        wiersz["rdzenie"] = json!(rdzenie);
        wiersz["zajete"] = json!(zajete);
        wiersz["pomiar_at"] = if zajete.is_some() { z["at"].clone() } else { Value::Null };
        wiersz["pamiec_razem"] = z["pamiec_razem"].clone();
        wiersz["pamiec_zajeta"] = z["pamiec"].clone();
        wiersz["stan"] = match z["stan"].as_str() {
            Some("running") => json!(stan_maszyny(zajete.unwrap_or(0.0), rdzenie, konf.limit)),
            Some("suspended" | "paused" | "stopped") => json!("spi"),
            _ => json!("niedostepna"),
        };
    }
}

fn zmierz_teraz(konf: &Konfiguracja) -> Option<Obraz> {
    let reguly = Reguly {
        zdalne: konf.zdalne(),
        ..Reguly::default()
    };
    let mut p = Pomiar::nowy()?;
    p.zmierz(&reguly);
    std::thread::sleep(Duration::from_secs(1));
    p.zmierz(&reguly)
}

/// Wiersz serwera w obrazie. Pełna para to jeszcze nie przeciążenie: prace w tle ustępują Jarvowi, więc przeciążony
/// jest dopiero serwer, na którym żywy Jarvo naprawdę czeka na procesor.
pub fn serwer_json(o: &Obraz, limit: f64) -> Value {
    let stan = match stan_maszyny(o.zajete + o.zabrane, o.rdzenie as f64, limit) {
        "wolna" => "wolna",
        _ if o.jarvo_czeka.is_some_and(|c| c >= JARVO_CZEKA) => "przeciazona",
        inny => inny,
    };
    json!({
        "id": SERWER,
        "rdzenie": o.rdzenie,
        "limit": limit,
        "zajete": zaokr(o.zajete),
        "zabrane": zaokr(o.zabrane),
        "pamiec_razem": o.pamiec_razem,
        "pamiec_zajeta": o.pamiec_zajeta,
        "jarvo_czeka": o.jarvo_czeka,
        "stan": stan,
    })
}

pub fn zaokr(x: f64) -> f64 {
    (x * 100.0).round() / 100.0
}

/// Kto pyta: podagent i sesja omp z `PI_SESSION_FILE`, karta i sesja Hermesa z otoczenia; nazwa z obrazu.
pub(crate) fn pytajacy(
    env: &std::collections::HashMap<String, String>,
    sesje: &Value,
    obraz: &Value,
) -> (String, String) {
    let jest = |k: &str| env.get(k).map(String::as_str).filter(|v| !v.is_empty());
    let dom = jest("HOME").unwrap_or("");
    let kto = jest("PI_SESSION_FILE")
        .and_then(|plik| crate::zuzycie::z_pliku_sesji(plik, &sesje_omp(sesje, dom)))
        .or_else(|| jest("HERMES_KANBAN_TASK").map(|k| format!("karta:{k}")))
        .or_else(|| jest("HERMES_SESSION_ID").map(|s| format!("sesja:{s}")))
        .unwrap_or_default();
    let praca = lista(obraz, "prace")
        .iter()
        .find(|x| x["id"] == kto.as_str() || lista(x, "klucze").iter().any(|k| *k == kto.as_str()));
    let nazwa = praca
        .and_then(|x| x["nazwa"].as_str())
        .map(str::to_owned)
        .or_else(|| kto.rsplit_once(['/', ':']).map(|(_, n)| n.to_owned()))
        .unwrap_or_default();
    let kto = praca.and_then(|x| x["id"].as_str()).map_or(kto, str::to_owned);
    (kto, nazwa)
}

/// Sesje omp z `sesje.json`: klucz i katalog transkryptów z rozwiniętym `~`.
pub(crate) fn sesje_omp(d: &Value, dom: &str) -> Vec<crate::zuzycie::Sesja> {
    let puste = Map::new();
    d.as_object()
        .unwrap_or(&puste)
        .iter()
        .filter_map(|(klucz, s)| {
            let k = s["panel"]["sesje"].as_str().filter(|k| !k.is_empty())?;
            Some(crate::zuzycie::Sesja {
                klucz: klucz.clone(),
                katalog: k
                    .strip_prefix('~')
                    .map_or_else(|| k.to_owned(), |r| format!("{dom}{r}")),
            })
        })
        .collect()
}

pub fn stan_i_konfig(jarvo_dane: &Path) -> (PathBuf, PathBuf) {
    (jarvo_dane.join("state"), jarvo_dane.join("konfig"))
}

#[cfg(test)]
mod testy {
    use super::*;

    const T: f64 = 1_798_120_200.0;

    fn konf() -> Konfiguracja {
        Konfiguracja::z_json(&json!({"maszyny": [
            {"id": "flota-01", "rdzenie": 4, "ciezka": true, "jak": "zapas-mocy 01"},
            {"id": "flota-03", "rdzenie": 4, "ciezka": true, "jak": "zapas-mocy 03"},
            {"id": "gpu", "wzory": ["jaroserverai"]}
        ]}))
    }

    /// 24.12 14:49: render Jarva dla właściciela i trzy ciężkie testy podagentów naraz.
    fn obraz() -> Value {
        json!({"at": T, "maszyny": [
            {"id": "serwer", "rdzenie": 4, "zajete": 3.7, "zabrane": 0.3},
            {"id": "flota-01", "zajete": 3.4, "pomiar_at": T - 20.0, "kto": ["HarnessGoose"]},
            {"id": "flota-03", "stan": "spi", "kto": []}
        ], "prace": [
            {"id": "sesja:x", "nazwa": "Jarvo", "opis": "film świąteczny", "rodzaj": "rozmowa", "cpu": 0.9, "wlasciciel": true},
            {"id": "s:op/HarnessPi", "nazwa": "HarnessPi", "opis": "egzamin", "rodzaj": "podagent", "cpu": 1.3, "od": T - 600.0},
            {"id": "s:op/Goose", "nazwa": "Goose", "opis": "egzamin", "rodzaj": "podagent", "cpu": 0.8},
            {"id": "s:op/Mem0", "nazwa": "Mem0", "opis": "pomiar", "rodzaj": "podagent", "cpu": 0.5},
            {"id": "silnik", "nazwa": "Jarvo", "rodzaj": "tlo", "cpu": 0.2}
        ]})
    }

    fn prosba(kto: &str, rdzenie: f64) -> Prosba {
        Prosba {
            kto: kto.into(),
            nazwa: kto.into(),
            opis: "test".into(),
            rdzenie,
            minuty: None,
            wlasciciel: None,
            pid: None,
        }
    }

    #[test]
    fn kolejny_ciezki_test_idzie_na_wolna_maszyne_a_render_wlasciciela_rusza() {
        let odp = rozstrzygnij(&obraz(), &[], &prosba("s:op/Nowy", 2.0), &konf(), T);
        let Odpowiedz::Idz { maszyna, zajete } = odp else {
            panic!("{odp:?}")
        };
        assert_eq!((maszyna.id.as_str(), zajete.kto.as_str()), ("flota-03", "HarnessPi"));
        let odp = rozstrzygnij(&obraz(), &[], &prosba("sesja:x", 1.5), &konf(), T);
        assert!(matches!(odp, Odpowiedz::Wolne { .. }), "{odp:?}");
    }

    #[test]
    fn rezerwacja_zajmuje_miejsce_zanim_widac_ja_w_pomiarze() {
        let pusty = json!({"maszyny": [{"id": "serwer", "rdzenie": 4, "zajete": 0.3}], "prace": []});
        let p = prosba("s:op/B", 2.0);
        assert!(matches!(
            rozstrzygnij(&pusty, &[], &p, &konf(), T),
            Odpowiedz::Wolne { .. }
        ));
        let r = |od: f64| json!({"kto": "s:op/A", "nazwa": "A", "opis": "budowa", "maszyna": "serwer", "rdzenie": 2.0, "od": od, "do": T + 600.0});
        let odp = rozstrzygnij(&pusty, &[r(T - 1.0)], &p, &konf(), T);
        let Odpowiedz::Czekaj { zajete } = odp else {
            panic!("{odp:?}")
        };
        assert_eq!((zajete.kto.as_str(), zajete.do_), ("A", Some(T + 600.0)));
        // po rozpędzie mówi już sam pomiar
        assert!(matches!(
            rozstrzygnij(&pusty, &[r(T - 90.0)], &p, &konf(), T),
            Odpowiedz::Wolne { .. }
        ));
    }

    #[test]
    fn dwa_pytania_naraz_nie_dostana_tego_samego_miejsca() {
        let kat = std::env::temp_dir().join(format!("miejsce-{}", std::process::id()));
        std::fs::create_dir_all(&kat).unwrap();
        let obraz = json!({"at": crate::czas::epoch(), "maszyny": [{"id": "serwer", "rdzenie": 4, "zajete": 0.3}], "prace": []});
        std::fs::write(kat.join(PLIK_OBRAZU), obraz.to_string()).unwrap();
        let k = Konfiguracja::z_json(&Value::Null);
        let wolne: usize = std::thread::scope(|s| {
            let w: Vec<_> = (0..4)
                .map(|i| {
                    let (kat, k) = (&kat, &k);
                    s.spawn(move || zapytaj(kat, k, &prosba(&format!("s:op/P{i}"), 2.0)).unwrap())
                })
                .collect();
            w.into_iter()
                .map(|w| usize::from(matches!(w.join().unwrap(), Odpowiedz::Wolne { .. })))
                .sum()
        });
        std::fs::remove_dir_all(&kat).unwrap();
        assert_eq!(wolne, 1);
    }

    #[test]
    fn pelna_para_nie_jest_przeciazeniem_dopoki_jarvo_nie_czeka() {
        let stan = |zajete: f64, czeka: Option<f64>| {
            let o = Obraz {
                rdzenie: 4,
                zajete,
                jarvo_czeka: czeka,
                ..Obraz::default()
            };
            serwer_json(&o, 0.8)["stan"].as_str().unwrap().to_owned()
        };
        assert_eq!(stan(3.7, Some(0.02)), "pelna");
        assert_eq!(stan(3.7, Some(0.4)), "przeciazona");
        assert_eq!(stan(2.4, Some(0.4)), "przeciazona");
        assert_eq!(stan(0.5, Some(0.4)), "wolna");
        assert_eq!(stan(3.7, None), "pelna");
    }

    #[test]
    fn bez_pomiaru_i_na_jednym_rdzeniu_praca_rusza() {
        for obraz in [
            Value::Null,
            json!({"maszyny": [], "prace": []}),
            json!({"maszyny": [{"id": "serwer", "rdzenie": 1, "zajete": 0.05}], "prace": []}),
        ] {
            let odp = rozstrzygnij(&obraz, &[], &prosba("", 1.0), &konf(), T);
            assert!(matches!(odp, Odpowiedz::Wolne { .. }), "{odp:?}");
        }
        let zajety = json!({"maszyny": [{"id": "serwer", "rdzenie": 1, "zajete": 0.7}], "prace": []});
        let odp = rozstrzygnij(&zajety, &[], &prosba("", 1.0), &konf(), T);
        assert!(!matches!(odp, Odpowiedz::Wolne { .. }), "{odp:?}");
        // bez pomiaru liczą się świeże rezerwacje innych prac
        let zajete = [json!({"kto": "budowa", "maszyna": "serwer", "od": T, "rdzenie": 4096.0})];
        let odp = rozstrzygnij(&Value::Null, &zajete, &prosba("", 1.0), &konf(), T);
        assert!(!matches!(odp, Odpowiedz::Wolne { .. }), "{odp:?}");
    }

    #[test]
    fn praca_wieksza_niz_komputer_rusza_gdy_jest_pusty() {
        let serwer = |rdzenie: u32, zajete: f64| json!({"maszyny": [{"id": "serwer", "rdzenie": rdzenie, "zajete": zajete}], "prace": []});
        let rusza = |obraz: &Value, ile: f64| {
            let odp = rozstrzygnij(obraz, &[], &prosba("", ile), &konf(), T);
            matches!(odp, Odpowiedz::Wolne { .. })
        };
        // rdzenie komputera, prośba: limit to 0,8 rdzeni
        for (rdzenie, ile) in [(2, 2.0), (2, 1.6), (4, 3.2), (4, 4.0), (4, 64.0), (1, 1.0), (4, 2.0)] {
            assert!(rusza(&serwer(rdzenie, 0.05), ile), "{rdzenie} rdzenie, prośba {ile}");
        }
        for (rdzenie, zajete, ile) in [(2, 0.5, 2.0), (4, 1.5, 4.0), (4, 1.5, 2.0)] {
            assert!(
                !rusza(&serwer(rdzenie, zajete), ile),
                "{rdzenie} rdzenie, zajęte {zajete}, prośba {ile}"
            );
        }
        // praca, którą w całości weźmie maszyna floty, idzie tam, a nie na za mały komputer
        let z_flota = json!({"maszyny": [
            {"id": "serwer", "rdzenie": 2, "zajete": 0.05},
            {"id": "flota-03", "stan": "spi", "kto": []}
        ], "prace": []});
        let odp = rozstrzygnij(&z_flota, &[], &prosba("", 2.0), &konf(), T);
        assert!(matches!(odp, Odpowiedz::Idz { .. }), "{odp:?}");
        assert!(rusza(&z_flota, 1.0));
        assert!(rusza(&z_flota, 8.0), "żadna maszyna floty nie ma 8 rdzeni");
    }

    #[test]
    fn stan_maszyny_liczy_sie_od_limitu() {
        assert_eq!(stan_maszyny(3.0, 4.0, 0.8), "pelna");
        assert_eq!(stan_maszyny(2.1, 4.0, 0.8), "zajeta");
        assert_eq!(stan_maszyny(1.0, 4.0, 0.8), "wolna");
    }

    #[test]
    fn rezerwacja_z_pid_bez_do_zyje_tak_dlugo_jak_proces() {
        let pid = std::process::id() as i32;
        assert!(zywa_bez_startu(pid, &json!({"pid": pid, "do": null}), T));
        assert!(!zywa_bez_startu(pid, &json!({"pid": pid, "do": T - 1.0}), T));
        assert!(zywa_bez_startu(pid, &json!({"pid": pid, "do": T + 1.0}), T));
        let mut cmd = if cfg!(windows) {
            let mut c = std::process::Command::new("cmd");
            c.args(["/C", "exit", "0"]);
            c
        } else {
            std::process::Command::new("true")
        };
        let mut zakonczony = cmd.spawn().unwrap();
        let martwy_pid = zakonczony.id() as i32;
        zakonczony.wait().unwrap();
        assert!(!zywa_bez_startu(martwy_pid, &json!({"pid": martwy_pid, "do": null}), T));
        assert!(!zywa_bez_startu(
            martwy_pid,
            &json!({"pid": martwy_pid, "do": T + 1.0}),
            T
        ));
        assert!(!zywa(&json!({"pid": 0, "od": T}), T));
        assert!(!zywa(&json!({"pid": -5, "od": T}), T));
        assert!(zywa(&json!({"pid": null, "od": T}), T));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn start_null_nie_trzyma_rezerwacji_na_zawsze() {
        assert!(!zywa(&json!({"pid": 999_999_999, "start": null}), T));
        assert!(!zywa(&json!({"pid": std::process::id(), "start": null}), T));
        assert!(!zywa(&json!({"pid": 0, "start": null}), T));
        let pid = std::process::id() as i32;
        assert!(zywa(&json!({"pid": pid, "start": start_procesu(pid)}), T));
        assert!(!zywa(&json!({"pid": pid, "start": 0}), T));
    }

    #[cfg(unix)]
    #[test]
    fn odswiez_zdalne_przerywa_zawieszony_pomiar() {
        let kat = std::env::temp_dir().join(format!("miejsce-timeout-{}", std::process::id()));
        std::fs::create_dir_all(&kat).unwrap();
        let k = Konfiguracja {
            limit: LIMIT,
            maszyny: Vec::new(),
            pomiar: vec!["sh".into(), "-c".into(), "sleep 5".into()],
        };
        let t0 = std::time::Instant::now();
        assert!(odswiez_zdalne_z_limitem(&kat, &k, 0.0, Duration::from_millis(150)));
        let czas = t0.elapsed();
        assert!(
            czas >= Duration::from_millis(100) && czas < Duration::from_secs(2),
            "zły czas przerwania: {czas:?}"
        );
        assert_eq!(czytaj(&kat.join(PLIK_ZDALNYCH))["maszyny"], json!({}));
        let _ = std::fs::remove_dir_all(&kat);
    }
}
