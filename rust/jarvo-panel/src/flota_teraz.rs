//! Teraz we flocie: kto pracuje, nad czym, na czym i ile naprawdę zajmuje (docs/HQ.md „Kto, co, czym”).
//!
//! Składa jeden obraz z czterech źródeł: pomiar grup systemowych i drzewa procesów (`jarvo_os::zuzycie`), otwarte wpisy
//! osi (rozmowy, karty, rutyny), listy podagentów i prac w tle sesji omp oraz stan pozostałych maszyn. Obraz leży
//! w `state/flota-teraz.json`: czytają go widok osi (`GET /flota/teraz`), `jarvo flota miejsce` i blok „Teraz we
//! flocie” przed turą agenta, więc wszyscy widzą to samo.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Instant, SystemTime};

use axum::Router;
use axum::extract::{Request, State};
use axum::response::Response;
use axum::routing::get;
use jarvo_fundament::przenosne;
use jarvo_logika_panelu::hq_hq_core;
use jarvo_logika_panelu::hq_omp_sesje::{self, BrakZaleznosci, Wpis};
use jarvo_os::miejsce::{self, Konfiguracja, SERWER};
use jarvo_os::zuzycie::{KROTKIE, Obraz, Pomiar, Reguly, Zuzycie, podagent_procesu};
use serde_json::{Map, Value, json};

use crate::redakcja::utajnij_krok;

/// Praca bez wpisu na osi pokazuje się osobno od tylu rdzeni albo takiej pamięci; drobniejsza zostaje w tle.
const WIDOCZNE_CPU: f64 = 0.1;
const WIDOCZNA_USLUGA: f64 = 0.4;
const WIDOCZNA_PAMIEC: u64 = 400 << 20;
/// Praca, której zużycie jest niżej, na serwerze tylko czeka na inną maszynę.
const LICZY_CPU: f64 = 0.05;
const OGLADANY_S: u64 = 45;
/// Pomiar pozostałych maszyn kosztuje ponad sekundę procesora, więc widok odświeża go rzadko.
const ZDALNE_CO_S: f64 = 170.0;
/// Agent używa maszyny poleceniami: krótsza przerwa między nimi to dalej ta sama praca na niej.
const PRZERWA_S: f64 = 120.0;

static OGLADANY: AtomicU64 = AtomicU64::new(0);

fn epoka() -> f64 {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Listy podagentów i prac w tle: klucz sesji i jej wiersze z panelu.
pub(crate) type Listy = Vec<(String, Vec<Value>)>;

/// Opis jednostki bez dopisku w nawiasie; bez niego systemd podaje nazwę jednostki, a `systemd-run` samo polecenie.
fn opis_uslugi(opis: &str, jednostka: &str) -> Option<String> {
    let opis = opis.split(" (").next().unwrap_or("").trim();
    let polecenie = opis.starts_with(['/', '[']);
    (!opis.is_empty() && opis != jednostka && !polecenie).then(|| utajnij_krok(opis))
}

/// Otwarty wpis osi z tym, czego potrzebuje obraz: czy zaczął się od wiadomości właściciela.
#[derive(Debug, Clone, Default)]
pub(crate) struct Otwarty {
    pub wpis: Map<String, Value>,
    pub wlasciciela: bool,
    /// Nad czym to jest, pełniej niż w tytule: słowa zlecenia bez ucinania w pół zdania.
    pub opis: String,
    /// Model tej pracy z rozmowy, zadania albo rutyny. `None`: model z ustawień agenta.
    pub model: Option<String>,
}

/// Czego obraz dowiaduje się od panelu w trakcie składania.
pub(crate) struct ZPanelu<'a> {
    pub zwykle_trwa: &'a mut dyn FnMut(&str) -> Option<f64>,
    /// Model następnej tury agenta w jego stałej rozmowie. `None`: model z ustawień agenta.
    pub model_rozmowcy: &'a dyn Fn(&str) -> Option<String>,
}

/// Praca w tle z rejestru `w-tle`: jednostka albo proces i podagent, który ją puścił.
#[derive(Debug, Clone)]
struct WTle {
    pid: i32,
    jednostka: String,
    puscil: Option<String>,
}

pub(crate) struct Teraz {
    home: PathBuf,
    stan: PathBuf,
    konfig: PathBuf,
    pomiar: Option<Pomiar>,
    w_tle: HashMap<String, WTle>,
    modele: HashMap<String, (Option<SystemTime>, String)>,
    uslugi: HashMap<String, String>,
    /// Maszyny i urządzenia z pracą: od kiedy i kiedy ostatnio ją widać.
    zajete: HashMap<String, (f64, f64)>,
    zdalne_trwa: Arc<AtomicBool>,
    odpoczynek: bool,
    pierwszy: Instant,
}

impl Teraz {
    pub(crate) fn nowy(home: &Path) -> Self {
        let env = std::env::var("JARVO_DATA_DIR").ok();
        let (stan, konfig) = miejsce::stan_i_konfig(&hq_hq_core::jarvo_dir(home, env.as_deref()));
        // po starcie panelu praca na maszynie trwa dalej, a nie zaczyna się od nowa
        let obraz = miejsce::czytaj(&stan.join(miejsce::PLIK_OBRAZU));
        let at = obraz["at"].as_f64().unwrap_or(0.0);
        let zajete = obraz["zajete_od"].as_object().into_iter().flatten();
        let zajete = zajete.filter_map(|(z, od)| Some((z.clone(), (od.as_f64()?, at))));
        Teraz {
            home: home.to_path_buf(),
            zajete: zajete.collect(),
            stan,
            konfig,
            pomiar: Pomiar::nowy(),
            w_tle: HashMap::new(),
            modele: HashMap::new(),
            uslugi: HashMap::new(),
            zdalne_trwa: Arc::new(AtomicBool::new(false)),
            odpoczynek: false,
            pierwszy: Instant::now(),
        }
    }

    /// Ta runda bez pomiaru: nikt nie patrzy na oś, a poprzednia go zrobiła.
    pub(crate) fn odpoczywa(&mut self) -> bool {
        self.odpoczynek = !self.odpoczynek && !patrzy();
        self.odpoczynek && self.pierwszy.elapsed().as_secs() > 30
    }

    pub(crate) fn konfiguracja(&self) -> Konfiguracja {
        Konfiguracja::wczytaj(&self.konfig)
    }

    /// Pomiar i listy prac z dołożonymi maszynami i modelem (idą też na oś jako zasoby wpisu).
    pub(crate) fn zmierz(&mut self, konf: &Konfiguracja, wpisy: &[(String, Wpis)], listy: &mut Listy) -> Option<Obraz> {
        let sesje: Vec<_> = wpisy
            .iter()
            .filter_map(|(k, w)| {
                Some(jarvo_os::zuzycie::Sesja {
                    klucz: k.clone(),
                    katalog: w.sesje.as_ref()?.to_string_lossy().into_owned(),
                })
            })
            .collect();
        let mut reguly = Reguly {
            zdalne: konf.zdalne(),
            ..Reguly::default()
        };
        let mut zywe = BTreeSet::new();
        for (klucz, lista) in listy.iter_mut() {
            let skrzynka = wpisy
                .iter()
                .find(|(k, _)| k == klucz)
                .and_then(|(_, w)| w.skrzynka.clone());
            for p in lista.iter_mut().filter(|p| pracuje(p)) {
                let Some(nr) = numer_pracy(p) else { continue };
                let kto = format!("w:{klucz}/{nr}");
                let Some(w) = self.w_tle(&kto, skrzynka.as_deref(), &nr, &sesje) else {
                    continue;
                };
                if let Some(puscil) = &w.puscil {
                    p["rodzic"] = json!(puscil);
                }
                if w.jednostka.is_empty() {
                    reguly.korzenie.insert(w.pid, kto.clone());
                } else {
                    reguly.jednostki.insert(w.jednostka.clone(), kto.clone());
                }
                zywe.insert(kto);
            }
        }
        self.w_tle.retain(|k, _| zywe.contains(k));
        reguly.sesje = sesje;
        let obraz = self.pomiar.as_mut()?.zmierz(&reguly);
        for (klucz, lista) in listy.iter_mut() {
            for p in lista.iter_mut().filter(|p| pracuje(p)) {
                let kto = kto_z_listy(klucz, p);
                let mut zasoby: Vec<Value> = Vec::new();
                if let Some(z) = obraz.as_ref().and_then(|o| o.prace.get(kto.as_str())) {
                    zasoby.extend(z.zdalne.iter().map(|m| json!(m)));
                }
                if let Some(m) = p["model"].as_str().filter(|m| !m.is_empty()) {
                    zasoby.push(json!(format!("model:{m}")));
                }
                p["zasoby"] = Value::Array(zasoby);
            }
        }
        obraz
    }

    fn w_tle(
        &mut self,
        kto: &str,
        skrzynka: Option<&Path>,
        nr: &str,
        sesje: &[jarvo_os::zuzycie::Sesja],
    ) -> Option<&WTle> {
        if !self.w_tle.contains_key(kto) {
            let d = miejsce::czytaj(&skrzynka?.join("w-tle").join(format!("{nr}.json")));
            let pid = i32::try_from(d["pid"].as_i64()?).ok()?;
            let nowa = WTle {
                pid: d["praca"].as_i64().and_then(|p| i32::try_from(p).ok()).unwrap_or(pid),
                jednostka: d["jednostka"].as_str().unwrap_or("").to_owned(),
                puscil: podagent_procesu(pid, sesje).filter(|k| k.contains('/')),
            };
            self.w_tle.insert(kto.to_owned(), nowa);
        }
        self.w_tle.get(kto)
    }

    /// Model agenta Hermesa z jego ustawień (`config.yaml`), czytany po zmianie pliku.
    fn model_profilu(&mut self, profil: &str) -> String {
        let katalog = self.home.join("profiles").join(profil);
        let czas = std::fs::metadata(katalog.join("config.yaml"))
            .and_then(|m| m.modified())
            .ok();
        if let Some((c, m)) = self.modele.get(profil)
            && *c == czas
        {
            return m.clone();
        }
        let yaml = crate::aplikacja::config_yaml(&katalog);
        let model = crate::aplikacja::yaml_get(&yaml, "model")
            .and_then(|m| match m {
                serde_yaml::Value::String(s) => Some(s.clone()),
                _ => ["default", "model"]
                    .iter()
                    .find_map(|k| crate::aplikacja::yaml_get(m, k)?.as_str().map(str::to_owned)),
            })
            .unwrap_or_default();
        self.modele.insert(profil.to_owned(), (czas, model.clone()));
        model
    }

    /// Nazwa usługi dla właściciela: rozmówca jej sesji albo opis jednostki; bez opisu nazwa jednostki.
    fn nazwa_uslugi(&mut self, jednostka: &str, wpisy: &[(String, Wpis)]) -> String {
        let krotka = jednostka.trim_end_matches(".service").trim_end_matches(".scope");
        if let Some((_, w)) = krotka
            .strip_prefix("jarvo-sesja@")
            .and_then(|s| wpisy.iter().find(|(k, _)| k == s))
        {
            return w.nazwa.clone();
        }
        self.uslugi
            .entry(jednostka.to_owned())
            .or_insert_with(|| {
                let opis = std::process::Command::new("systemctl")
                    .args(["--user", "show", "-p", "Description", "--value", "--", jednostka])
                    .output()
                    .map(|w| String::from_utf8_lossy(&w.stdout).trim().to_owned())
                    .unwrap_or_default();
                opis_uslugi(&opis, jednostka).unwrap_or_else(|| krotka.to_owned())
            })
            .clone()
    }

    /// Obraz floty zapisany dla widoku, polecenia i bloku przed turą.
    pub(crate) fn zapisz(
        &mut self,
        konf: &Konfiguracja,
        wpisy: &[(String, Wpis)],
        listy: &Listy,
        otwarte: &[Otwarty],
        obraz: Option<&Obraz>,
        z_panelu: &mut ZPanelu<'_>,
    ) {
        let teraz = epoka();
        let d = self.zloz(konf, wpisy, listy, otwarte, obraz, z_panelu, teraz);
        let _ = przenosne::zapisz_atomowo(
            &self.stan.join(miejsce::PLIK_OBRAZU),
            d.to_string().as_bytes(),
            Some(0o600),
            10,
        );
        self.zmierz_zdalne(konf);
    }

    /// Obciążenie pozostałych maszyn w tle i tylko wtedy, gdy ktoś patrzy na oś.
    fn zmierz_zdalne(&self, konf: &Konfiguracja) {
        if !patrzy() || konf.pomiar.is_empty() || self.zdalne_trwa.swap(true, Ordering::AcqRel) {
            return;
        }
        let (stan, konf, trwa) = (self.stan.clone(), konf.clone(), Arc::clone(&self.zdalne_trwa));
        std::thread::spawn(move || {
            miejsce::odswiez_zdalne(&stan, &konf, ZDALNE_CO_S);
            trwa.store(false, Ordering::Release);
        });
    }

    #[allow(clippy::too_many_arguments)]
    fn zloz(
        &mut self,
        konf: &Konfiguracja,
        wpisy: &[(String, Wpis)],
        listy: &Listy,
        otwarte: &[Otwarty],
        obraz: Option<&Obraz>,
        z_panelu: &mut ZPanelu<'_>,
        teraz: f64,
    ) -> Value {
        let mut zuzycie: BTreeMap<String, Zuzycie> = obraz
            .map(|o| o.prace.iter().map(|(k, v)| (k.to_string(), v.clone())).collect())
            .unwrap_or_default();
        let rezerwacje = miejsce::rezerwacje(&self.stan, teraz);
        let mut prace: Vec<Value> = Vec::new();

        // rozmowy, karty i rutyny z osi; dopisek do trwającej tury to ta sama praca
        for (i, o) in otwarte.iter().enumerate() {
            let w = &o.wpis;
            let t = |k: &str| w.get(k).and_then(Value::as_str).unwrap_or("");
            if t("stan") == "czeka" || matches!(t("rodzaj"), "podagent" | "praca") {
                continue;
            }
            let agent = t("agent");
            let sesja_omp = wpisy.iter().find(|(k, _)| k == agent);
            let dopisek = t("id").starts_with("p:")
                && otwarte[..i].iter().any(|x| {
                    let ten = |k: &str| x.wpis.get(k).and_then(Value::as_str).unwrap_or("");
                    !t("rodzic").is_empty() && t("rodzic") == ten("id") && agent == ten("agent")
                });
            if dopisek {
                if let Some(p) = prace.iter_mut().find(|p| p["zadanie"] == t("rodzic")) {
                    // praca idzie dalej z tym, co właściciel dopisał ostatnio
                    if o.wlasciciela {
                        p["opis"] = json!(o.opis);
                        p["wlasciciel"] = json!(true);
                    }
                    dodaj_klucz(p, t("klucz"));
                }
                continue;
            }
            let (id, model, wlasciciela) = match sesja_omp {
                Some((k, s)) => (format!("s:{k}"), model_sesji(s), false),
                None => {
                    let id = if t("klucz").is_empty() || t("klucz").starts_with("rutyna:") {
                        t("id")
                    } else {
                        t("klucz")
                    };
                    let model = o.model.clone().unwrap_or_else(|| self.model_profilu(agent));
                    (id.to_owned(), model, o.wlasciciela)
                }
            };
            if prace.iter().any(|p| p["id"] == id.as_str()) {
                continue;
            }
            let mut p = json!({
                "id": id, "agent": agent, "zadanie": t("id"), "watek_id": w.get("watek_id"),
                "rodzaj": match t("rodzaj") { "karta" => "karta", "rutyna" => "rutyna", _ => "rozmowa" },
                "nazwa": sesja_omp.map_or(agent, |(_, s)| s.nazwa.as_str()), "opis": o.opis, "model": model,
                "od": w.get("start_at"), "stan": if t("stan") == "pytanie" { "pytanie" } else { "pracuje" },
                "wlasciciel": wlasciciela, "zlecil": t("zlecil"), "gdzie": urzadzenia(w.get("zasoby")),
            });
            dodaj_klucz(&mut p, t("klucz"));
            if t("rodzaj") == "rutyna"
                && let Some(ile) = (z_panelu.zwykle_trwa)(t("tytul"))
            {
                p["do"] = json!(w.get("start_at").and_then(Value::as_f64).unwrap_or(teraz) + ile);
            }
            prace.push(p);
        }

        // podagenci i prace w tle sesji omp
        for (klucz, lista) in listy {
            for p in lista.iter().filter(|p| pracuje(p)) {
                let t = |k: &str| p[k].as_str().unwrap_or("");
                let w_tle = numer_pracy(p).is_some();
                let mut nowa = json!({
                    "id": kto_z_listy(klucz, p), "agent": klucz, "rodzaj": if w_tle { "praca" } else { "podagent" },
                    "nazwa": t("nazwa"), "opis": t("opis"), "model": t("model"), "poziom": t("poziom"),
                    "od": p["od"], "stan": "pracuje", "wlasciciel": false, "gdzie": [],
                    "rodzic": if p["rodzic"].is_string() { p["rodzic"].clone() } else { json!(format!("s:{klucz}")) },
                    "podglad": if w_tle { t("id") } else { t("nazwa") },
                });
                for k in ["faza", "narzedzie", "krok_at", "powtarza", "teraz"] {
                    nowa[k] = p[k].clone();
                }
                if w_tle
                    && let Some(od) = p["od"].as_f64()
                    && let Some(ile) = (z_panelu.zwykle_trwa)(&tytul_pracy(t("nazwa"), t("opis")))
                {
                    nowa["do"] = json!(od + ile);
                }
                prace.push(nowa);
            }
        }

        // zużycie do prac; pod kluczem rozmowy może być kilka sesji
        for p in &mut prace {
            let mut suma = zuzycie.remove(p["id"].as_str().unwrap_or("")).unwrap_or_default();
            for k in p["klucze"].as_array().cloned().unwrap_or_default() {
                if let Some(z) = k.as_str().and_then(|k| zuzycie.remove(k)) {
                    dolacz(&mut suma, z);
                }
            }
            if let Some(r) = rezerwacje.iter().find(|r| r["kto"] == p["id"] && r["do"].is_number()) {
                p["do"] = r["do"].clone();
            }
            wpisz_zuzycie(p, &suma);
        }

        // reszta: praca bez wpisu, która naprawdę coś zajmuje, i tło serwera
        let mut uslugi = Zuzycie::default();
        let mut silnik = Zuzycie::default();
        for (kto, z) in zuzycie {
            if kto == "system" {
                let mut p = json!({"id": "system", "rodzaj": "system", "nazwa": "system"});
                wpisz_zuzycie(&mut p, &z);
                prace.push(p);
                continue;
            }
            let widac = z.cpu >= WIDOCZNE_CPU || z.pamiec >= WIDOCZNA_PAMIEC;
            let (rodzaj, agent, nazwa) = if let Some(reszta) = kto.strip_prefix("s:") {
                match reszta.split_once('/') {
                    Some((a, podagent)) => ("podagent", a.to_owned(), podagent.to_owned()),
                    None => {
                        let n = wpisy
                            .iter()
                            .find(|(k, _)| k == reszta)
                            .map_or(reszta, |(_, w)| &w.nazwa);
                        ("rozmowa", reszta.to_owned(), n.to_owned())
                    }
                }
            } else if let Some(p) = kto.strip_prefix("profil:") {
                ("rozmowa", p.to_owned(), p.to_owned())
            } else if let Some(j) = kto.strip_prefix("j:") {
                // nazwa z opisu jednostki dopiero dla wiersza, który widać: pyta systemd
                ("usluga", String::new(), j.to_owned())
            } else if kto == "silnik" {
                dolacz(&mut silnik, z);
                continue;
            } else {
                let agent = kto.strip_prefix("sesja:").map_or("jarvo", agent_sesji);
                ("rozmowa", agent.to_owned(), agent.to_owned())
            };
            // usługa serwera jest tłem, dopóki nie zajmuje prawie pół rdzenia; sama pamięć nikomu nie przeszkadza
            if !widac || kto == KROTKIE || (rodzaj == "usluga" && z.cpu < WIDOCZNA_USLUGA) {
                dolacz(if rodzaj == "usluga" { &mut uslugi } else { &mut silnik }, z);
                continue;
            }
            let nazwa = if rodzaj == "usluga" {
                self.nazwa_uslugi(&nazwa, wpisy)
            } else {
                nazwa
            };
            // agent bez tury: model, na którym pójdzie następna
            let model = match wpisy.iter().find(|(k, _)| *k == agent) {
                Some((_, s)) if rodzaj == "rozmowa" => model_sesji(s),
                None if rodzaj == "rozmowa" => {
                    (z_panelu.model_rozmowcy)(&agent).unwrap_or_else(|| self.model_profilu(&agent))
                }
                _ => String::new(),
            };
            let mut p = json!({
                "id": kto, "rodzaj": rodzaj, "agent": agent, "nazwa": nazwa, "opis": "", "stan": "po_pracy",
                "model": model, "wlasciciel": false, "gdzie": [],
            });
            if rodzaj == "podagent" {
                p["rodzic"] = json!(format!("s:{agent}"));
            }
            wpisz_zuzycie(&mut p, &z);
            prace.push(p);
        }
        for (id, z) in [("silnik", silnik), ("uslugi", uslugi)] {
            if obraz.is_some() {
                let mut p = json!({"id": id, "rodzaj": "tlo", "nazwa": id});
                wpisz_zuzycie(&mut p, &z);
                prace.push(p);
            }
        }

        let mut maszyny = Vec::new();
        if let Some(o) = obraz {
            let mut s = miejsce::serwer_json(o, konf.limit);
            s["kto"] = kto_na(&prace, SERWER);
            maszyny.push(s);
        }
        for m in &konf.maszyny {
            maszyny.push(json!({"id": m.id, "nazwa": m.nazwa, "rdzenie": m.rdzenie, "ciezka": m.ciezka, "kto": kto_na(&prace, &m.id)}));
        }
        let zajete_od = self.zajete_od(&prace, teraz);
        let mut d = json!({"at": teraz, "maszyny": maszyny, "prace": prace, "zajete_od": zajete_od});
        miejsce::doloz_zdalne(&self.stan, konf, &mut d);
        d
    }
}

impl Teraz {
    /// Od kiedy ktoś pracuje na każdej z maszyn i urządzeń poza serwerem, na których teraz widać pracę. Przerwa między
    /// poleceniami zostaje w pamięci, ale nie w obrazie: obciążenie spoza floty nie dostaje początku skończonej pracy.
    fn zajete_od(&mut self, prace: &[Value], teraz: f64) -> Value {
        self.zajete.retain(|_, (_, widac)| teraz - *widac < PRZERWA_S);
        for z in prace.iter().filter_map(|p| p["gdzie"].as_array()).flatten() {
            if let Some(z) = z.as_str().filter(|z| *z != SERWER) {
                self.zajete.entry(z.to_owned()).or_insert((teraz, teraz)).1 = teraz;
            }
        }
        let widac_teraz = self.zajete.iter().filter(|(_, (_, widac))| *widac == teraz);
        widac_teraz.map(|(z, (od, _))| (z.clone(), json!(od))).collect()
    }
}

/// Agent z nazwy sesji Hermesa, którą założył panel (`jarvo_r_<agent>_…`); inna sesja jest Jarva.
fn agent_sesji(sesja: &str) -> &str {
    let agent = sesja.strip_prefix("jarvo_r_").and_then(|r| r.split('_').next());
    let agent = agent.map(|a| a.split("-lekki-").next().unwrap_or(a));
    agent.filter(|a| !a.is_empty()).unwrap_or("jarvo")
}

fn model_sesji(w: &Wpis) -> String {
    hq_omp_sesje::model_rozmowy(w, || hq_omp_sesje::licznik(w, &BrakZaleznosci))
}

fn pracuje(p: &Value) -> bool {
    p["stan"] == "pracuje"
}

/// Numer wpisu rejestru z identyfikatora pracy w tle (`w.<nr>.<od>`); podagent go nie ma.
fn numer_pracy(p: &Value) -> Option<String> {
    let reszta = p["id"].as_str()?.strip_prefix("w.")?;
    Some(reszta.rsplit_once('.')?.0.to_owned())
}

fn kto_z_listy(klucz: &str, p: &Value) -> String {
    match numer_pracy(p) {
        Some(nr) => format!("w:{klucz}/{nr}"),
        None => format!("s:{klucz}/{}", p["nazwa"].as_str().unwrap_or("")),
    }
}

/// Tytuł, pod którym praca stoi na osi; po nim szuka się wcześniejszych biegów.
pub(crate) fn tytul_pracy(nazwa: &str, opis: &str) -> String {
    if opis.is_empty() {
        nazwa.to_owned()
    } else {
        format!("{nazwa}: {opis}")
    }
}

/// Telefon, komputer i pulpit z zasobów wpisu; model i maszyny liczą się osobno.
fn urzadzenia(zasoby: Option<&Value>) -> Value {
    let lista: Vec<Value> = match zasoby {
        Some(Value::String(s)) => serde_json::from_str(s).unwrap_or_default(),
        Some(Value::Array(a)) => a.clone(),
        _ => Vec::new(),
    };
    lista
        .into_iter()
        .filter(|z| {
            z.as_str()
                .is_some_and(|z| z.starts_with("telefon:") || matches!(z, "komputer" | "pulpit"))
        })
        .collect()
}

fn dodaj_klucz(p: &mut Value, klucz: &str) {
    if klucz.is_empty() || p["id"] == klucz {
        return;
    }
    match p["klucze"].as_array_mut() {
        Some(k) if !k.iter().any(|x| x == klucz) => k.push(json!(klucz)),
        Some(_) => {}
        None => p["klucze"] = json!([klucz]),
    }
}

fn dolacz(suma: &mut Zuzycie, z: Zuzycie) {
    suma.cpu += z.cpu;
    suma.pamiec += z.pamiec;
    suma.zdalne.extend(z.zdalne);
    suma.procesy.extend(z.procesy);
    suma.procesy.sort_by(|a, b| b.cpu.total_cmp(&a.cpu));
    suma.procesy.truncate(6);
}

fn wpisz_zuzycie(p: &mut Value, z: &Zuzycie) {
    p["cpu"] = json!(miejsce::zaokr(z.cpu));
    p["pamiec"] = json!(z.pamiec);
    let procesy: Vec<Value> = z
        .procesy
        .iter()
        .filter(|x| x.cpu >= 0.01 || x.pamiec >= 50 << 20)
        .map(|x| json!({"polecenie": utajnij_krok(&x.polecenie), "cpu": miejsce::zaokr(x.cpu), "pamiec": x.pamiec}))
        .collect();
    p["procesy"] = Value::Array(procesy);
    if let Some(gdzie) = p["gdzie"].as_array_mut() {
        gdzie.splice(0..0, z.zdalne.iter().map(|m| json!(m)));
        if z.cpu >= LICZY_CPU || gdzie.is_empty() {
            gdzie.insert(0, json!(SERWER));
        }
    }
}

/// Nazwy prac na maszynie, od najcięższej; na serwerze tylko te, które naprawdę liczą.
fn kto_na(prace: &[Value], maszyna: &str) -> Value {
    let mut lista: Vec<&Value> = prace
        .iter()
        .filter(|p| p["gdzie"].as_array().is_some_and(|g| g.iter().any(|m| m == maszyna)))
        .filter(|p| maszyna != SERWER || p["cpu"].as_f64().unwrap_or(0.0) >= WIDOCZNE_CPU)
        .collect();
    lista.sort_by(|a, b| {
        let c = |x: &Value| x["cpu"].as_f64().unwrap_or(0.0);
        c(b).total_cmp(&c(a))
    });
    Value::Array(lista.iter().take(6).map(|p| p["id"].clone()).collect())
}

pub(crate) fn router(home: &Path) -> Router {
    let env = std::env::var("JARVO_DATA_DIR").ok();
    let (stan, _) = miejsce::stan_i_konfig(&hq_hq_core::jarvo_dir(home, env.as_deref()));
    Router::new()
        .route("/flota/teraz", get(teraz))
        .with_state(stan.join(miejsce::PLIK_OBRAZU))
}

fn patrzy() -> bool {
    (epoka() as u64).saturating_sub(OGLADANY.load(Ordering::Relaxed)) < OGLADANY_S
}

/// Widok jest otwarty: obciążenie pozostałych maszyn odświeża się tylko wtedy.
pub(crate) fn ktos_patrzy() {
    OGLADANY.store(epoka() as u64, Ordering::Relaxed);
}

/// Ostatni obraz floty. Bez obrazu (panel dopiero wstał) pusta lista z `at: null`.
async fn teraz(State(plik): State<PathBuf>, request: Request) -> Response {
    if let Some(odmowa) = crate::odmowa_odczytu(request.headers()) {
        return odmowa;
    }
    ktos_patrzy();
    let d = tokio::task::spawn_blocking(move || miejsce::czytaj(&plik))
        .await
        .unwrap_or(Value::Null);
    if d.is_object() {
        crate::odpowiedz_json(200, &d)
    } else {
        crate::odpowiedz_json(200, &json!({"at": null, "maszyny": [], "prace": []}))
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_os::zuzycie::Proces;

    #[test]
    fn usluga_ma_nazwe_z_opisu_jednostki() {
        let o = |opis: &str| opis_uslugi(opis, "kopia-jarva.service");
        assert_eq!(
            o("Kopia Jarva i operacji (bez sekretów)").as_deref(),
            Some("Kopia Jarva i operacji")
        );
        for bez_opisu in [
            "",
            "kopia-jarva.service",
            "/usr/bin/bash -c praca",
            "[systemd-run] /usr/bin/x",
        ] {
            assert_eq!(o(bez_opisu), None, "{bez_opisu}");
        }
    }

    fn otwarty(wpis: Value, wlasciciela: bool) -> Otwarty {
        let Value::Object(wpis) = wpis else { unreachable!() };
        let opis = wpis["tytul"].as_str().unwrap().to_owned();
        Otwarty {
            wpis,
            wlasciciela,
            opis,
            model: None,
        }
    }

    #[test]
    fn maszyna_jest_zajeta_od_pierwszego_polecenia_a_nie_od_startu_agenta() {
        let kat = tempfile::tempdir().unwrap();
        let mut t = Teraz::nowy(kat.path());
        let praca = [json!({"gdzie": ["serwer", "flota-02"], "od": 10.0})];
        let nic = [json!({"gdzie": ["serwer"]})];
        assert_eq!(t.zajete_od(&praca, 1000.0), json!({"flota-02": 1000.0}));
        // w przerwie między poleceniami obraz nie podaje początku, a po niej wraca ten sam
        assert_eq!(t.zajete_od(&nic, 1060.0), json!({}));
        assert_eq!(t.zajete_od(&praca, 1100.0), json!({"flota-02": 1000.0}));
        // nowy start panelu bierze początek z ostatniego obrazu
        let obraz = json!({"at": 1100.0, "zajete_od": {"flota-02": 1000.0}});
        std::fs::create_dir_all(&t.stan).unwrap();
        std::fs::write(t.stan.join(miejsce::PLIK_OBRAZU), obraz.to_string()).unwrap();
        let mut t = Teraz::nowy(kat.path());
        assert_eq!(t.zajete_od(&praca, 1110.0), json!({"flota-02": 1000.0}));
        assert_eq!(t.zajete_od(&nic, 1300.0), json!({}));
    }

    /// 24.12 14:49: render Jarva i trzy testy podagentów. Winny jest ten, kto bierze procesor, a nie ten, kto ma
    /// „render” w nazwie, i suma na ekranie to suma systemu.
    #[test]
    fn obraz_pokazuje_prawdziwego_winnego_i_sumuje_sie_do_calosci() {
        let kat = tempfile::tempdir().unwrap();
        let mut t = Teraz::nowy(kat.path());
        let z = |cpu: f64| Zuzycie {
            cpu,
            pamiec: 100 << 20,
            procesy: vec![Proces {
                pid: 1,
                polecenie: "render.py".into(),
                cpu,
                pamiec: 100 << 20,
            }],
            ..Zuzycie::default()
        };
        let obraz = Obraz {
            rdzenie: 4,
            zajete: 3.6,
            zabrane: 0.0,
            pamiec_razem: 32 << 30,
            pamiec_zajeta: 8 << 30,
            jarvo_czeka: Some(0.3),
            prace: [
                ("sesja:x", 0.6),
                ("s:op/HarnessPi", 1.4),
                ("s:op/Goose", 0.9),
                ("w:op/77", 0.4),
                ("silnik", 0.0),
                ("j:navidrome.service", 0.02),
                ("system", 0.18),
                ("sesja:jarvo_r_jarvo-web_nab12", 0.1),
            ]
            .into_iter()
            .map(|(k, c)| (k.into(), z(c)))
            .collect(),
        };
        let listy = vec![(
            "op".to_owned(),
            vec![
                json!({"nazwa": "HarnessPi", "stan": "pracuje", "od": 10.0, "opis": "egzamin", "model": "m"}),
                json!({"nazwa": "Goose", "stan": "pracuje", "od": 10.0}),
                json!({"id": "w.77.10", "nazwa": "budowa", "stan": "pracuje", "od": 10.0, "rodzic": "s:op/Goose"}),
                json!({"nazwa": "Dawny", "stan": "gotowe", "od": 1.0}),
            ],
        )];
        let otwarte = [
            otwarty(
                json!({"id": "p:1", "agent": "jarvo", "rodzaj": "panel", "stan": "w_toku", "klucz": "sesja:x", "tytul": "[Strażnik…]", "zasoby": "[\"telefon:first\"]"}),
                false,
            ),
            otwarty(
                json!({"id": "p:2", "agent": "jarvo", "rodzaj": "panel", "stan": "w_toku", "rodzic": "p:1", "klucz": "sesja:y", "tytul": "film z Mikołajem"}),
                true,
            ),
        ];
        let konf = Konfiguracja::wczytaj(kat.path());
        let mut z_panelu = ZPanelu {
            zwykle_trwa: &mut |_| Some(60.0),
            model_rozmowcy: &|_| None,
        };
        let d = t.zloz(&konf, &[], &listy, &otwarte, Some(&obraz), &mut z_panelu, 100.0);
        let prace = d["prace"].as_array().unwrap();
        let wez = |id: &str| prace.iter().find(|p| p["id"] == id).unwrap();
        assert_eq!(d["maszyny"][0]["kto"][0], "s:op/HarnessPi");
        assert_eq!(d["maszyny"][0]["stan"], "przeciazona");
        let render = wez("sesja:x");
        assert_eq!(
            (&render["opis"], &render["wlasciciel"]),
            (&json!("film z Mikołajem"), &json!(true))
        );
        assert_eq!(render["gdzie"], json!(["serwer", "telefon:first"]));
        assert_eq!(
            (&wez("w:op/77")["rodzic"], &wez("w:op/77")["do"]),
            (&json!("s:op/Goose"), &json!(70.0))
        );
        assert_eq!(wez("sesja:jarvo_r_jarvo-web_nab12")["agent"], "jarvo-web");
        for (sesja, agent) in [
            ("jarvo_r__abc", "jarvo"),
            ("jarvo_r_-lekki-1_x", "jarvo"),
            ("inna", "jarvo"),
        ] {
            assert_eq!(agent_sesji(sesja), agent, "{sesja}");
        }
        assert!(!prace.iter().any(|p| p["nazwa"] == "Dawny" || p["nazwa"] == "navidrome"));
        let suma: f64 = prace.iter().map(|p| p["cpu"].as_f64().unwrap()).sum();
        assert!((suma - 3.6).abs() < 0.05, "{suma}");
    }
}
