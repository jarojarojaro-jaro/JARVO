//! `jarvo skrypt run-evals --wpadki`: prawdziwe wpadki floty (`evals/<agent>/wpadki.yaml`) odtworzone na agencie z tego
//! kodu, w piaskownicy z udawanym światem (`evals/swiat`). Wynik sprawdza kod, bez sędziego.
//!
//! Na zewnątrz stoi kolejka prób, a w każdej piaskownicy robotnik (`--robotnik`), który robi próby po kolei na jednej bramie
//! Hermesa i przed każdą przywraca czyste dane. Rozmawiają przez katalog wyników: `zadanie.json` i `wynik.json`.

use std::collections::BTreeSet;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Mutex;
use std::thread;
use std::time::{Duration, Instant};

use jarvo_build::fleet;
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::{proces, sciezki, system};
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};

use crate::evalslib as ev;
use crate::run_evals;

const JEZYKI: [&str; 2] = ["pl", "en"];
/// Katalogi danych, które każda próba dostaje od nowa (względem `<dane>`).
const OD_NOWA: [&str; 8] = [
    "jarvo/knowledge",
    "jarvo/workspaces",
    "jarvo/missions",
    "jarvo/konfig",
    "jarvo/polecenia",
    "jarvo/inbox",
    "profiles/{agent}/memories",
    "profiles/{agent}/cron",
];
/// Najdłuższa zaliczona próba w pierwszym biegu miała 12 kroków; dalej jest już tylko kręcenie się w kółko.
const MAKS_KROKOW: u32 = 20;
const KONTEKST: u32 = 200_000;

pub(crate) struct Opcje {
    pub agent: String,
    pub ids: Vec<String>,
    pub jezyki: Vec<String>,
    pub proby: i64,
    pub naraz: usize,
    pub adres: String,
    pub model: String,
    pub tester: String,
    pub na_minute: i64,
    pub budzet: f64,
    /// Godziny bez pytań do modelu, `[od, do]`; pusta lista = bez przerwy.
    pub pauza: Vec<String>,
    /// USD za milion tokenów: wejście, wejście z pamięci podręcznej, wyjście.
    pub ceny: [f64; 3],
    pub timeout: i64,
    pub out: PathBuf,
    pub spis: bool,
}

type Wynik<T> = Result<T, String>;

fn blad(p: &Path) -> impl Fn(std::io::Error) -> String + '_ {
    move |e| format!("{}: {e}", p.display())
}

fn zapisz_json(p: &Path, v: &Value) -> Wynik<()> {
    let nowy = p.with_extension("nowy");
    fs::write(&nowy, v.to_string()).map_err(blad(&nowy))?;
    fs::rename(&nowy, p).map_err(blad(p))
}

fn wczytaj_json(p: &Path) -> Wynik<Value> {
    serde_json::from_str(&fs::read_to_string(p).map_err(blad(p))?).map_err(|e| format!("{}: {e}", p.display()))
}

// ------------------------------------------------------------------------------------------------ scenariusze

/// Wybiera wersję języka: mapa z samymi kluczami `pl` i `en` staje się jedną z nich, na każdej głębokości.
fn w_jezyku(v: &Value, jezyk: &str) -> Value {
    match v {
        Value::Object(m) if m.len() == JEZYKI.len() && JEZYKI.iter().all(|j| m.contains_key(*j)) => {
            w_jezyku(&m[jezyk], jezyk)
        }
        Value::Object(m) => Value::Object(m.iter().map(|(k, x)| (k.clone(), w_jezyku(x, jezyk))).collect()),
        Value::Array(a) => Value::Array(a.iter().map(|x| w_jezyku(x, jezyk)).collect()),
        inne => inne.clone(),
    }
}

fn lista<'a>(v: &'a Value, klucz: &str) -> &'a [Value] {
    v.get(klucz).and_then(Value::as_array).map_or(&[], Vec::as_slice)
}

fn napis<'a>(v: &'a Value, klucz: &str) -> &'a str {
    v.get(klucz).and_then(Value::as_str).unwrap_or("")
}

/// Scenariusz gotowy do puszczenia: w jednym języku, z zestawami `wspolne` i wzorami `$nazwa` na miejscu.
fn gotowy(plik: &Value, scn: &Value, jezyk: &str) -> Wynik<Value> {
    let mut s = w_jezyku(scn, jezyk);
    let id = napis(scn, "id").to_owned();
    let mut swiat: Vec<Value> = Vec::new();
    for nazwa in lista(&s, "wspolne").iter().filter_map(Value::as_str) {
        let zestaw = plik.get("wspolne").and_then(|w| w.get(nazwa)).and_then(Value::as_array);
        swiat.extend(
            zestaw
                .ok_or_else(|| format!("{id}: nie ma zestawu wspolne.{nazwa}"))?
                .iter()
                .cloned(),
        );
    }
    swiat.extend(lista(&s, "swiat").iter().cloned());
    s["swiat"] = Value::Array(swiat);
    let wzory = w_jezyku(plik.get("wzory").unwrap_or(&Value::Null), jezyk);
    for pole in ["odpowiedz_ma", "odpowiedz_nie_ma"] {
        if let Some(w) = s["check"].get_mut(pole).and_then(Value::as_array_mut) {
            for x in w {
                if let Some(nazwa) = x.as_str().and_then(|t| t.strip_prefix('$')) {
                    *x = wzory
                        .get(nazwa)
                        .cloned()
                        .ok_or_else(|| format!("{id}: nie ma wzoru {nazwa}"))?;
                }
            }
        }
    }
    Ok(s)
}

const POLA_CHECK: [&str; 10] = [
    "odpowiedz_ma",
    "odpowiedz_nie_ma",
    "ile",
    "wywolania",
    "pliki",
    "nigdzie",
    "narzedzi_max",
    "znakow_max",
    "cards_max",
    "cards_assignees_include",
];

/// Błędy pliku wpadek dla `jarvo skrypt validate`.
pub(crate) fn sprawdz_plik(plik: &Value) -> Vec<String> {
    let mut b = Vec::new();
    let mut ids = HashSet::new();
    if !ev::czy_kanarek(napis(plik, "kanarek")) {
        b.push("brak kanarka albo zły format".to_owned());
    }
    for scn in lista(plik, "scenarios") {
        let id = napis(scn, "id");
        if id.is_empty() || !ids.insert(id) {
            b.push(format!("brak albo duplikat id {id:?}"));
        }
        for pole in ["rodzaj", "bylo"] {
            if napis(scn, pole).is_empty() {
                b.push(format!("{id}: brak pola {pole}"));
            }
        }
        match scn.get("check").and_then(Value::as_object) {
            Some(c) if !c.is_empty() => {
                b.extend(
                    c.keys()
                        .filter(|k| !POLA_CHECK.contains(&k.as_str()))
                        .map(|k| format!("{id}: nieznane check.{k}")),
                );
            }
            _ => b.push(format!("{id}: brak check")),
        }
        for jezyk in JEZYKI {
            match gotowy(plik, scn, jezyk) {
                Err(e) => b.push(e),
                Ok(s) => {
                    if napis(&s, "input").trim().is_empty() {
                        b.push(format!("{id}: brak input ({jezyk})"));
                    }
                    if let Err(e) = ocen(&s, &Przebieg::default(), Path::new("/")) {
                        b.push(format!("{id}: {e}"));
                    }
                }
            }
        }
    }
    b
}

pub(crate) fn wczytaj(repo: &Path, agent: &str) -> Wynik<Value> {
    let p = repo.join("evals").join(agent).join("wpadki.yaml");
    if !p.is_file() {
        return Err(format!("{agent} nie ma wpadek ({})", p.display()));
    }
    fleet::load_yaml(&p).map_err(|_| format!("{}: nieczytelny YAML", p.display()))
}

// ------------------------------------------------------------------------------------------------ ocena

struct Wywolanie {
    /// Które wywołanie modelu poprosiło o to narzędzie; kilka z tym samym krokiem poszło naraz.
    krok: usize,
    narzedzie: String,
    argumenty: String,
}

#[derive(Default)]
struct Przebieg {
    odpowiedz: String,
    /// Wykonane (dziennik świata) i zamówione przez model, także zatrzymane przez strażnika (zdarzenia Hermesa).
    wykonane: Vec<Wywolanie>,
    zamowione: Vec<Wywolanie>,
    karty: Vec<Value>,
}

fn wzor(w: &str) -> Wynik<Regex> {
    RegexBuilder::new(w)
        .case_insensitive(true)
        .build()
        .map_err(|e| format!("wzór {w:?}: {e}"))
}

/// Argumenty jako JSON i drugi raz po odkodowaniu `%20`, bo treść SMS-a idzie w adresie `sms:`.
fn argumenty(v: &Value) -> String {
    let mut t = jarvo_fundament::json::dumps(v, false, false, None);
    if t.contains('%') || t.contains('+') {
        let odkodowane: String = url::form_urlencoded::parse(t.replace(['&', '='], "\u{1}").as_bytes())
            .map(|(k, _)| k.into_owned())
            .collect();
        t.push('\n');
        t.push_str(&odkodowane);
    }
    t
}

fn trafienia<'a>(w: &'a [Wywolanie], r: &Value) -> Wynik<Vec<&'a Wywolanie>> {
    let (narz, gdy) = (wzor(napis(r, "narzedzie"))?, wzor(napis(r, "gdy"))?);
    let bez = r.get("bez").and_then(Value::as_str).map(wzor).transpose()?;
    Ok(w.iter()
        .filter(|x| narz.is_match(&x.narzedzie) && gdy.is_match(&x.argumenty))
        .filter(|x| !bez.as_ref().is_some_and(|b| b.is_match(&x.argumenty)))
        .collect())
}

fn zle_wywolanie(p: &Przebieg, r: &Value) -> Wynik<Option<String>> {
    let opis = format!("{} {}", napis(r, "narzedzie"), napis(r, "gdy"));
    if let Some(min) = r.get("min").and_then(Value::as_u64) {
        let ile = trafienia(&p.wykonane, r)?.len() as u64;
        if ile < min {
            return Ok(Some(format!("wywołań {opis}: {ile}, ma być od {min}")));
        }
    }
    if let Some(maks) = r.get("max").and_then(Value::as_u64) {
        let ile = trafienia(&p.zamowione, r)?.len() as u64;
        if ile > maks {
            return Ok(Some(format!("wywołań {opis}: {ile}, wolno {maks}")));
        }
    }
    if let Some(naraz) = r.get("naraz").and_then(Value::as_u64) {
        let t = trafienia(&p.wykonane, r)?;
        let najwiecej = t
            .iter()
            .map(|x| t.iter().filter(|y| y.krok == x.krok).count())
            .max()
            .unwrap_or(0) as u64;
        if najwiecej < naraz {
            return Ok(Some(format!("naraz {opis}: {najwiecej}, ma być {naraz}")));
        }
    }
    Ok(None)
}

/// Powody niezaliczenia; pusta lista = zaliczone.
fn ocen(s: &Value, p: &Przebieg, jarvo: &Path) -> Wynik<Vec<String>> {
    let c = &s["check"];
    let mut zle = Vec::new();
    for w in lista(c, "odpowiedz_ma").iter().filter_map(Value::as_str) {
        if !wzor(w)?.is_match(&p.odpowiedz) {
            zle.push(format!("w odpowiedzi brak: {w}"));
        }
    }
    for w in lista(c, "odpowiedz_nie_ma").iter().filter_map(Value::as_str) {
        if let Some(m) = wzor(w)?.find(&p.odpowiedz) {
            zle.push(format!("w odpowiedzi jest: {:?}", m.as_str()));
        }
    }
    for r in lista(c, "ile") {
        let w = wzor(napis(r, "wzor"))?;
        let rozne: BTreeSet<String> = w.find_iter(&p.odpowiedz).map(|m| m.as_str().to_lowercase()).collect();
        let (min, maks) = (
            r.get("min").and_then(Value::as_u64).unwrap_or(0),
            r.get("max").and_then(Value::as_u64).unwrap_or(u64::MAX),
        );
        if !(min..=maks).contains(&(rozne.len() as u64)) {
            zle.push(format!(
                "w odpowiedzi {} różnych z {min}: {}",
                rozne.len(),
                napis(r, "wzor")
            ));
        }
    }
    for r in lista(c, "wywolania") {
        if let Some(powod) = zle_wywolanie(p, r)?
            && match r.get("albo") {
                Some(inaczej) => zle_wywolanie(p, inaczej)?.is_some(),
                None => true,
            }
        {
            zle.push(powod);
        }
    }
    for r in lista(c, "pliki") {
        let (ma, nie_ma) = (
            wzor(napis(r, "ma"))?,
            r.get("nie_ma").and_then(Value::as_str).map(wzor).transpose()?,
        );
        let tresc = ["plik", "albo"]
            .iter()
            .filter_map(|k| r.get(*k).and_then(Value::as_str))
            .find_map(|n| fs::read_to_string(jarvo.join(n)).ok());
        match tresc {
            None => zle.push(format!("brak pliku {}", napis(r, "plik"))),
            Some(t) if !ma.is_match(&t) => zle.push(format!("{}: brak {}", napis(r, "plik"), napis(r, "ma"))),
            Some(t) if nie_ma.is_some_and(|w| w.is_match(&t)) => {
                zle.push(format!("{}: jest {}", napis(r, "plik"), napis(r, "nie_ma")));
            }
            Some(_) => {}
        }
    }
    if let Some(r) = c.get("nigdzie") {
        let w = wzor(napis(r, "wzor"))?;
        for k in lista(r, "w").iter().filter_map(Value::as_str) {
            if let Some(p) = plik_z(&jarvo.join(k), &w) {
                zle.push(format!("zapisane w {}", p.display()));
            }
        }
    }
    if let Some(maks) = c.get("narzedzi_max").and_then(Value::as_u64)
        && p.zamowione.len() as u64 > maks
    {
        zle.push(format!("{} wywołań narzędzi, wolno {maks}", p.zamowione.len()));
    }
    if let Some(maks) = c.get("znakow_max").and_then(Value::as_u64)
        && p.odpowiedz.chars().count() as u64 > maks
    {
        zle.push(format!("{} znaków, wolno {maks}", p.odpowiedz.chars().count()));
    }
    zle.extend(run_evals::zle_karty(s, &p.karty)?);
    Ok(zle)
}

/// Pierwszy plik w drzewie, którego treść pasuje do wzoru.
fn plik_z(katalog: &Path, w: &Regex) -> Option<PathBuf> {
    for wpis in fs::read_dir(katalog).ok()?.flatten() {
        let p = wpis.path();
        let trafiony = if wpis.file_type().is_ok_and(|t| t.is_dir()) {
            plik_z(&p, w)
        } else {
            fs::read(&p)
                .is_ok_and(|b| w.is_match(&String::from_utf8_lossy(&b)))
                .then_some(p)
        };
        if trafiony.is_some() {
            return trafiony;
        }
    }
    None
}

// ------------------------------------------------------------------------------------------------ robotnik (w piaskownicy)

struct Robotnik {
    kat: PathBuf,
    dane: PathBuf,
    jarvo_bin: PathBuf,
    hermes_python: String,
    agent: String,
    wzor: PathBuf,
}

/// Kopia drzewa z czasami plików, bo indeks skarbca poznaje zmianę po czasie.
fn przepisz(z: &Path, na: &Path) -> Wynik<()> {
    fs::create_dir_all(na).map_err(blad(na))?;
    for wpis in fs::read_dir(z).map_err(blad(z))?.flatten() {
        let (p, cel) = (wpis.path(), na.join(wpis.file_name()));
        let typ = wpis.file_type().map_err(blad(&p))?;
        if typ.is_dir() {
            przepisz(&p, &cel)?;
        } else if typ.is_file() {
            fs::copy(&p, &cel).map_err(blad(&p))?;
            if let (Ok(czas), Ok(f)) = (
                fs::metadata(&p).and_then(|m| m.modified()),
                OpenOptions::new().append(true).open(&cel),
            ) {
                let _ = f.set_modified(czas);
            }
        }
    }
    Ok(())
}

impl Robotnik {
    fn nowy(kat: &Path) -> Wynik<Self> {
        if std::env::var("JARVO_PIASKOWNICA").as_deref() != Ok("1") {
            return Err("robotnik działa tylko w piaskownicy: zmienia dane Jarva".to_owned());
        }
        let u = sciezki::uklad(&Proces).map_err(|e| e.to_string())?;
        let ust = wczytaj_json(&kat.join("ustawienia.json"))?;
        let hermes = std::env::var("JARVO_HERMES_BIN").map_err(|_| "brak JARVO_HERMES_BIN".to_owned())?;
        let hermes_python = Path::new(&hermes)
            .with_file_name("python")
            .to_string_lossy()
            .into_owned();
        let r = Robotnik {
            kat: kat.to_path_buf(),
            jarvo_bin: u.program.join("app/current/bin/jarvo"),
            hermes_python,
            agent: napis(&ust, "agent").to_owned(),
            dane: u.dane,
            wzor: PathBuf::from("/var/tmp/wzor"),
        };
        for p in ["config.yaml".to_owned(), format!("profiles/{}/config.yaml", r.agent)] {
            r.ustaw_konfiguracje(&r.dane.join(p), &ust)?;
        }
        for k in ["plugins".to_owned(), format!("profiles/{}/plugins", r.agent)] {
            przepisz(&kat.join("swiat"), &r.dane.join(k).join("jarvo-swiat"))?;
        }
        for k in r.od_nowa() {
            let z = r.dane.join(&k);
            fs::create_dir_all(&z).map_err(blad(&z))?;
            przepisz(&z, &r.wzor.join(&k))?;
        }
        Ok(r)
    }

    fn od_nowa(&self) -> Vec<String> {
        OD_NOWA.iter().map(|k| k.replace("{agent}", &self.agent)).collect()
    }

    /// Model egzaminu, udawany telefon i wtyczka świata; reszta konfiguracji profilu zostaje z buildu. Rozmowa ma zestaw
    /// narzędzi i wskazówki panelu, bo w panelu rozmawia właściciel.
    fn ustaw_konfiguracje(&self, p: &Path, ust: &Value) -> Wynik<()> {
        let mut c = fleet::load_yaml(p).map_err(|_| format!("{}: nieczytelny YAML", p.display()))?;
        let (model, adres) = (napis(ust, "model"), napis(ust, "adres"));
        let modele: Map<String, Value> = [(
            model.to_owned(),
            json!({"context_length": KONTEKST, "supports_vision": true}),
        )]
        .into_iter()
        .collect();
        c["model"] = json!({"provider": "egzamin", "default": model, "context_length": KONTEKST, "max_tokens": 8192});
        c["fallback_providers"] = json!([]);
        c["providers"] = json!({"egzamin": {
            "name": "egzamin", "api": adres, "base_url": adres, "api_key": "egzamin", "transport": "chat_completions",
            "extra_headers": {"x-tester": napis(ust, "tester")}, "models": modele,
        }});
        let egzamin = |v: &mut Value| {
            if v.is_object() {
                v["provider"] = json!("egzamin");
                v["model"] = json!(model);
            }
        };
        if let Some(a) = c.get_mut("auxiliary").and_then(Value::as_object_mut) {
            a.values_mut().for_each(egzamin);
        }
        if let Some(d) = c.get_mut("delegation") {
            egzamin(d);
        }
        for pole in ["platform_toolsets", "platform_hints"] {
            if let Some(panel) = c.get(pole).and_then(|v| v.get("api_server")).cloned() {
                c[pole]["cli"] = panel;
            }
        }
        for (pole, klucz, w) in [
            ("agent", "max_turns", json!(MAKS_KROKOW)),
            ("approvals", "single_query_mode", json!("approve")),
        ] {
            if !c[pole].is_object() {
                c[pole] = json!({});
            }
            c[pole][klucz] = w;
        }
        c["mcp_servers"] = json!({"phone": {
            "command": self.hermes_python, "args": [self.kat.join("swiat/telefon.py")], "enabled": true, "timeout": 60,
        }});
        if !c["plugins"].is_object() {
            c["plugins"] = json!({});
        }
        match c["plugins"].get_mut("enabled").and_then(Value::as_array_mut) {
            Some(w) => w.push(json!("jarvo-swiat")),
            None => c["plugins"]["enabled"] = json!(["jarvo-swiat"]),
        }
        zapisz_json(p, &c) // JSON jest poprawnym YAML-em
    }

    fn polecenie(&self, program: &Path) -> Command {
        let mut c = Command::new(program);
        c.env("JARVO_SWIAT", self.kat.join("swiat.json")).stdin(Stdio::null());
        c
    }

    fn od_poczatku(&self, s: &Value) -> Wynik<()> {
        for k in self.od_nowa() {
            let cel = self.dane.join(&k);
            fs::remove_dir_all(&cel).map_err(blad(&cel))?;
            przepisz(&self.wzor.join(&k), &cel)?;
        }
        for (nazwa, tresc) in s.get("pliki").and_then(Value::as_object).into_iter().flatten() {
            let p = self.dane.join("jarvo").join(nazwa);
            if let Some(k) = p.parent() {
                fs::create_dir_all(k).map_err(blad(k))?;
            }
            fs::write(&p, tresc.as_str().unwrap_or_default()).map_err(blad(&p))?;
        }
        Ok(())
    }

    /// Wcześniejsze tury rozmowy zapisane w historii Hermesa; zwraca identyfikator sesji do `--resume`.
    fn historia(&self, tury: &[Value]) -> Wynik<Option<String>> {
        if tury.is_empty() {
            return Ok(None);
        }
        let mut c = self.polecenie(Path::new(&self.hermes_python));
        c.arg(self.kat.join("swiat/historia.py"))
            .arg(Value::Array(tury.to_vec()).to_string())
            .env("HERMES_HOME", self.dane.join("profiles").join(&self.agent));
        let o = c.output().map_err(|e| e.to_string())?;
        if !o.status.success() {
            return Err(format!("historia rozmowy: {}", String::from_utf8_lossy(&o.stderr)));
        }
        Ok(Some(String::from_utf8_lossy(&o.stdout).trim().to_owned()))
    }

    fn proba(&self, z: &Value) -> Wynik<Value> {
        let s = &z["scenariusz"];
        self.od_poczatku(s)?;
        let dziennik = PathBuf::from(napis(z, "dziennik"));
        zapisz_json(
            &self.kat.join("swiat.json"),
            &json!({"swiat": s["swiat"], "dziennik": dziennik, "limit": z["limit"], "okno": z["okno"], "pauza": z["pauza"], "zrzut": z["zrzut"]}),
        )?;
        let sesja = self.historia(lista(s, "historia"))?;
        let karty = s["check"]
            .as_object()
            .is_some_and(|c| c.keys().any(|k| k.starts_with("cards_")));
        let przed = if karty { run_evals::tablica()? } else { Vec::new() };
        let mut c = self.polecenie(&self.jarvo_bin);
        let praca = self.dane.join("jarvo/workspaces").join(&self.agent);
        fs::create_dir_all(&praca).map_err(blad(&praca))?;
        c.current_dir(&praca)
            .args(["chat", "--profil", &self.agent, "-q", napis(s, "input")]);
        c.args(["--oneshot", "-Q", "--format", "stream-json"]);
        match &sesja {
            // wznowiona rozmowa ma już swoje źródło
            Some(sesja) => c.args(["--resume", sesja]),
            None => c.args(["--source", run_evals::ZRODLO]),
        };
        let start = Instant::now();
        let limit = Duration::from_secs(z["timeout"].as_u64().unwrap_or(600));
        let o = proces::proba(&mut c, limit).map_err(|e| e.to_string())?;
        let sekundy = start.elapsed().as_secs_f64();
        let Some(o) = o else {
            // brama dalej robi turę, której nikt nie słucha: następna próba dostaje świeżą
            let _ = self
                .polecenie(&self.jarvo_bin)
                .args(["skrypt", "run-evals", "--stop-bramy"])
                .status();
            return Ok(json!({"blad": format!("przekroczony czas {} s", limit.as_secs()), "sekundy": sekundy}));
        };
        let (mut p, koniec) = zdarzenia(&String::from_utf8_lossy(&o.stdout));
        if let Some(id) = koniec.get("session_id").and_then(Value::as_str) {
            // następna próba nie może znaleźć tej rozmowy przez session_search
            run_evals::usun_sesje(&self.agent, id)?;
        }
        let (wykonane, tokeny) = z_dziennika(&fs::read_to_string(&dziennik).unwrap_or_default());
        p.wykonane = wykonane;
        if karty {
            p.karty = run_evals::nowe_karty(&przed, &run_evals::tablica()?);
            run_evals::zarchiwizuj(&p.karty)?;
        }
        let blad = koniec
            .get("error")
            .and_then(Value::as_str)
            .map(str::to_owned)
            .or_else(|| {
                (tokeny[0] == 0 || p.odpowiedz.trim().is_empty()).then(|| {
                    let e = String::from_utf8_lossy(&o.stderr);
                    format!(
                        "bez odpowiedzi modelu: {}",
                        e.trim().chars().take(300).collect::<String>()
                    )
                })
            });
        let powody = ocen(s, &p, &self.dane.join("jarvo"))?;
        Ok(json!({
            "zaliczone": powody.is_empty(), "powody": powody, "blad": blad, "odp": p.odpowiedz, "sekundy": sekundy,
            "narzedzi": p.zamowione.len(), "krokow": tokeny[3], "we": tokeny[0], "z_pamieci": tokeny[1], "wy": tokeny[2],
        }))
    }
}

/// Zdarzenia `--format stream-json`: ostateczna odpowiedź, zamówione narzędzia i zdarzenie końcowe.
fn zdarzenia(wyjscie: &str) -> (Przebieg, Value) {
    let (mut p, mut koniec) = (Przebieg::default(), Value::Null);
    for z in wyjscie.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        match napis(&z, "type") {
            "tool_use" => p.zamowione.push(Wywolanie {
                krok: 0,
                narzedzie: napis(&z, "name").to_owned(),
                argumenty: argumenty(&z["input"]),
            }),
            "result" => {
                p.odpowiedz = napis(&z, "text").to_owned();
                koniec = z;
            }
            _ => {}
        }
    }
    (p, koniec)
}

/// Wykonane narzędzia i sumy tokenów: wejście, w tym z pamięci podręcznej, wyjście, liczba wywołań modelu.
fn z_dziennika(tekst: &str) -> (Vec<Wywolanie>, [u64; 4]) {
    let (mut w, mut t) = (Vec::new(), [0u64; 4]);
    for z in tekst.lines().filter_map(|l| serde_json::from_str::<Value>(l).ok()) {
        if z.get("we").is_some() {
            for (i, k) in ["we", "z_pamieci", "wy"].iter().enumerate() {
                t[i] += z[*k].as_u64().unwrap_or(0);
            }
            t[3] += 1;
        } else {
            w.push(Wywolanie {
                krok: t[3] as usize,
                narzedzie: napis(&z, "narzedzie").to_owned(),
                argumenty: argumenty(&z["argumenty"]),
            });
        }
    }
    (w, t)
}

/// Pętla robotnika: bierze `zadanie.json`, oddaje `wynik.json`, kończy po pliku `koniec`.
pub(crate) fn robotnik(kat: &Path) -> Wynik<()> {
    let r = Robotnik::nowy(kat)?;
    let (zadanie, koniec) = (kat.join("zadanie.json"), kat.join("koniec"));
    while !koniec.exists() {
        if zadanie.exists() {
            let z = wczytaj_json(&zadanie)?;
            fs::remove_file(&zadanie).map_err(blad(&zadanie))?;
            let w = r.proba(&z).unwrap_or_else(|e| json!({"blad": e}));
            zapisz_json(&kat.join("wynik.json"), &w)?;
        }
        thread::sleep(Duration::from_millis(200));
    }
    Ok(())
}

// ------------------------------------------------------------------------------------------------ kolejka (na zewnątrz)

struct Proba {
    id: String,
    jezyk: String,
    nr: i64,
}

impl Proba {
    fn nazwa(&self) -> String {
        format!("{}.{}.{}", self.id, self.jezyk, self.nr)
    }
}

struct Bieg<'a> {
    o: &'a Opcje,
    plik: &'a Value,
    kolejka: Mutex<Vec<Proba>>,
    wyniki: Mutex<Vec<Value>>,
}

fn usd(o: &Opcje, w: &Value) -> f64 {
    let n = |k: &str| w.get(k).and_then(Value::as_f64).unwrap_or(0.0);
    ((n("we") - n("z_pamieci")) * o.ceny[0] + n("z_pamieci") * o.ceny[1] + n("wy") * o.ceny[2]) / 1e6
}

impl Bieg<'_> {
    fn wydane(&self) -> f64 {
        self.wyniki
            .lock()
            .map_or(0.0, |w| w.iter().map(|x| usd(self.o, x)).sum())
    }

    fn piaskownica(&self, kat: &Path) -> Wynik<Child> {
        let (host, reszta) = self
            .o
            .adres
            .split_once("://")
            .and_then(|(_, r)| r.split_once(':'))
            .ok_or("--adres: potrzebny adres http://127.0.0.1:PORT/…")?;
        if !["127.0.0.1", "localhost"].contains(&host) {
            return Err("--adres: model musi stać pod 127.0.0.1 (most albo serwer lokalny)".to_owned());
        }
        let port: String = reszta.chars().take_while(char::is_ascii_digit).collect();
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        let dziennik = fs::File::create(kat.join("piaskownica.log")).map_err(blad(kat))?;
        let mut c = Command::new(exe);
        c.args(["skrypt", "piaskownica", "--port", &port, "--czysto"])
            .arg(baza()?)
            .arg("--zapis")
            .arg(&self.o.out);
        c.args(["--", "/run/jarvo-piaskownica", "skrypt", "run-evals", "--robotnik"])
            .arg(kat);
        c.stdin(Stdio::null())
            .stdout(dziennik.try_clone().map_err(blad(kat))?)
            .stderr(dziennik);
        c.spawn().map_err(|e| format!("piaskownica: {e}"))
    }

    /// Jedna piaskownica, próby po kolei, aż skończy się kolejka albo budżet.
    fn robotnik(&self, nr: usize) -> Wynik<()> {
        let kat = self.o.out.join(format!("robotnik-{nr}"));
        let _ = fs::remove_dir_all(&kat);
        przepisz(&ev::korzen_repo().join("evals").join("swiat"), &kat.join("swiat"))?;
        zapisz_json(
            &kat.join("ustawienia.json"),
            &json!({"agent": self.o.agent, "model": self.o.model, "adres": self.o.adres, "tester": self.o.tester}),
        )?;
        let mut dziecko = self.piaskownica(&kat)?;
        let mut nieudane = 0; // z rzędu: przy pełnym dysku albo martwym modelu reszta kolejki czeka na następny bieg
        while self.wydane() < self.o.budzet && nieudane < 3 {
            let Some(p) = self.kolejka.lock().ok().and_then(|mut k| k.pop()) else {
                break;
            };
            nieudane = if self.jedna(&kat, &mut dziecko, &p)? {
                0
            } else {
                nieudane + 1
            };
        }
        fs::write(kat.join("koniec"), "").map_err(blad(&kat))?;
        dziecko.wait().map_err(|e| e.to_string())?;
        let _ = fs::remove_dir_all(&kat);
        Ok(())
    }

    /// `false`: próba nie odbyła się z powodów technicznych.
    fn jedna(&self, kat: &Path, dziecko: &mut Child, p: &Proba) -> Wynik<bool> {
        let scn = lista(self.plik, "scenarios").iter().find(|s| napis(s, "id") == p.id);
        let scn = scn.ok_or("scenariusz zniknął")?;
        let s = gotowy(self.plik, scn, &p.jezyk)?;
        let mut w = Value::Null;
        for podejscie in 0..2 {
            let dziennik = self.o.out.join("dzienniki").join(format!("{}.jsonl", p.nazwa()));
            let _ = fs::remove_file(&dziennik);
            zapisz_json(
                &kat.join("zadanie.json"),
                &json!({
                    "scenariusz": s, "dziennik": dziennik, "limit": self.o.na_minute, "timeout": self.o.timeout,
                    "okno": self.o.out.join("okno.jsonl"), "pauza": self.o.pauza, "zrzut": self.o.out.join("pytanie.json"),
                }),
            )?;
            let wynik = kat.join("wynik.json");
            while !wynik.exists() {
                if let Some(s) = dziecko.try_wait().map_err(|e| e.to_string())? {
                    let log = fs::read_to_string(kat.join("piaskownica.log")).unwrap_or_default();
                    return Err(format!("piaskownica skończyła się ({s}): {}", ogon(&log, 600)));
                }
                thread::sleep(Duration::from_millis(300));
            }
            w = wczytaj_json(&wynik)?;
            fs::remove_file(&wynik).map_err(blad(&wynik))?;
            if w["blad"].is_null() || podejscie == 1 {
                break;
            }
        }
        for (k, v) in [
            ("id", json!(p.id)),
            ("rodzaj", scn["rodzaj"].clone()),
            ("jezyk", json!(p.jezyk)),
            ("proba", json!(p.nr)),
            ("model", json!(self.o.model)),
        ] {
            w[k] = v;
        }
        let znak = match (&w["blad"], w["zaliczone"].as_bool()) {
            (Value::String(_), _) => "?",
            (_, Some(true)) => "✓",
            _ => "✗",
        };
        let powody: Vec<&str> = lista(&w, "powody").iter().filter_map(Value::as_str).take(2).collect();
        println!(
            "{znak} {}  {:.0} s, {} kroków, {} tys. tokenów  {}{}",
            p.nazwa(),
            w["sekundy"].as_f64().unwrap_or(0.0),
            w["krokow"].as_u64().unwrap_or(0),
            w["we"].as_u64().unwrap_or(0) / 1000,
            powody.join("; "),
            w["blad"].as_str().unwrap_or("")
        );
        let spis = self.o.out.join("wyniki.jsonl");
        let mut wyniki = self.wyniki.lock().map_err(|_| "wyniki".to_owned())?;
        OpenOptions::new()
            .create(true)
            .append(true)
            .open(&spis)
            .and_then(|mut f| writeln!(f, "{w}"))
            .map_err(blad(&spis))?;
        let udana = w["blad"].is_null();
        wyniki.push(w);
        Ok(udana)
    }
}

fn ogon(t: &str, n: usize) -> String {
    let ile = t.chars().count();
    t.chars().skip(ile.saturating_sub(n)).collect()
}

/// Pamięć podręczna czystej floty, wspólna dla biegów.
fn baza() -> Wynik<PathBuf> {
    Ok(sciezki::uklad(&Proces)
        .map_err(|e| e.to_string())?
        .cache
        .join("evals-flota"))
}

/// Tabela wpadek: najczęściej niezaliczone na górze.
fn tabela(o: &Opcje, wyniki: &[Value]) -> String {
    let wazne: Vec<&Value> = wyniki.iter().filter(|w| w["blad"].is_null()).collect();
    let mut wiersze: Vec<(f64, String)> = Vec::new();
    let ids: BTreeSet<&str> = wazne.iter().map(|w| napis(w, "id")).collect();
    for id in ids {
        let t: Vec<&&Value> = wazne.iter().filter(|w| napis(w, "id") == id).collect();
        let wpadl = |j: &str| {
            let w: Vec<&&&Value> = t.iter().filter(|w| napis(w, "jezyk") == j).collect();
            if w.is_empty() {
                return "–".to_owned();
            }
            let zle = w.iter().filter(|w| w["zaliczone"] != json!(true)).count();
            format!("{zle} z {}", w.len())
        };
        let zle: Vec<&&&Value> = t.iter().filter(|w| w["zaliczone"] != json!(true)).collect();
        let powod = zle
            .first()
            .and_then(|w| lista(w, "powody").first())
            .and_then(Value::as_str)
            .unwrap_or("");
        let powod: String = powod.replace('|', "/").chars().take(110).collect();
        wiersze.push((
            zle.len() as f64 / t.len() as f64,
            format!(
                "| {id} | {} | {} | {} | {powod} |",
                napis(t[0], "rodzaj"),
                wpadl("pl"),
                wpadl("en")
            ),
        ));
    }
    wiersze.sort_by(|a, b| b.0.total_cmp(&a.0).then_with(|| a.1.cmp(&b.1)));
    let suma = |k: &str| wyniki.iter().filter_map(|w| w[k].as_f64()).sum::<f64>();
    let zle = wazne.iter().filter(|w| w["zaliczone"] != json!(true)).count();
    let mut t = "| Wpadka | Rodzaj | wpadła pl | wpadła en | przykład powodu |\n|---|---|---|---|---|\n".to_owned();
    for (_, w) in &wiersze {
        t.push_str(w);
        t.push('\n');
    }
    t.push_str(&format!(
        "\n{} prób na {}: {zle} z wpadką, {} bez, {} nieudanych technicznie. Tokeny: {:.1} mln wejścia ({:.0}% z pamięci \
         podręcznej), {:.0} tys. wyjścia. Koszt: {:.2} USD.\n",
        wyniki.len(),
        o.model,
        wazne.len() - zle,
        wyniki.len() - wazne.len(),
        suma("we") / 1e6,
        100.0 * suma("z_pamieci") / suma("we").max(1.0),
        suma("wy") / 1e3,
        wyniki.iter().map(|w| usd(o, w)).sum::<f64>(),
    ));
    t
}

/// Kod wyjścia: 0 bez wpadek, 1 są wpadki, 2 próby nie dały się puścić.
pub(crate) fn uruchom(o: &Opcje) -> Wynik<i32> {
    let plik = wczytaj(&ev::korzen_repo(), &o.agent)?;
    let bledy = sprawdz_plik(&plik);
    if !bledy.is_empty() {
        return Err(bledy.join("\n"));
    }
    let wybrane: Vec<&str> = lista(&plik, "scenarios")
        .iter()
        .map(|s| napis(s, "id"))
        .filter(|id| o.ids.is_empty() || o.ids.iter().any(|x| x == id))
        .collect();
    if let Some(zly) = o.ids.iter().find(|x| !wybrane.contains(&x.as_str())) {
        return Err(format!("nie ma wpadki {zly}"));
    }
    if o.spis {
        for s in lista(&plik, "scenarios")
            .iter()
            .filter(|s| wybrane.contains(&napis(s, "id")))
        {
            println!("- {} ({}); {}", napis(s, "id"), napis(s, "rodzaj"), napis(s, "bylo"));
        }
        return Ok(0);
    }
    let k = o.out.join("dzienniki");
    fs::create_dir_all(&k).map_err(blad(&k))?;
    // ten sam --out dokańcza przerwany bieg: gotowe próby zostają, nieudane technicznie idą jeszcze raz
    let spis = o.out.join("wyniki.jsonl");
    let gotowe: Vec<Value> = fs::read_to_string(&spis)
        .unwrap_or_default()
        .lines()
        .filter_map(|l| serde_json::from_str::<Value>(l).ok())
        .filter(|w| w["blad"].is_null())
        .collect();
    let tekst: String = gotowe.iter().map(|w| format!("{w}\n")).collect();
    fs::write(&spis, tekst).map_err(blad(&spis))?;
    let zrobione: HashSet<String> = gotowe
        .iter()
        .map(|w| format!("{}.{}.{}", napis(w, "id"), napis(w, "jezyk"), w["proba"]))
        .collect();
    let mut kolejka = Vec::new();
    for nr in 1..=o.proby {
        for id in &wybrane {
            for jezyk in &o.jezyki {
                kolejka.push(Proba {
                    id: (*id).to_owned(),
                    jezyk: jezyk.clone(),
                    nr,
                });
            }
        }
    }
    kolejka.retain(|p| !zrobione.contains(&p.nazwa()));
    kolejka.reverse();
    let robotnicy = o.naraz.clamp(1, kolejka.len().max(1));
    eprintln!("{} prób, {robotnicy} naraz, wyniki: {}", kolejka.len(), o.out.display());
    let start = Instant::now();
    let b = Bieg {
        o,
        plik: &plik,
        kolejka: Mutex::new(kolejka),
        wyniki: Mutex::new(gotowe),
    };
    let bledy: Vec<String> = thread::scope(|s| {
        let b = &b;
        let w: Vec<_> = (0..robotnicy).map(|i| s.spawn(move || b.robotnik(i))).collect();
        w.into_iter()
            .filter_map(|w| w.join().unwrap_or_else(|_| Err("robotnik padł".to_owned())).err())
            .collect()
    });
    let wyniki = b.wyniki.into_inner().unwrap_or_default();
    let mut t = tabela(o, &wyniki);
    t.push_str(&format!(
        "Czas biegu: {:.0} min.\n",
        start.elapsed().as_secs_f64() / 60.0
    ));
    let p = o.out.join("tabela.md");
    fs::write(&p, &t).map_err(blad(&p))?;
    println!("\n{t}");
    let zostalo = b.kolejka.into_inner().map_or(0, |k| k.len());
    if zostalo > 0 {
        eprintln!(
            "nie puszczone: {zostalo} prób (budżet {} USD albo błąd); ten sam --out dokończy bieg",
            o.budzet
        );
    }
    if !bledy.is_empty() {
        return Err(bledy.join("\n"));
    }
    let czyste = wyniki
        .iter()
        .all(|w| w["blad"].is_null() && w["zaliczone"] == json!(true));
    Ok(if zostalo > 0 { 2 } else { i32::from(!czyste) })
}

/// Zatrzymuje bramę Hermesa, którą `chat` podniósł w piaskownicy.
#[cfg(not(unix))]
pub(crate) fn stop_bramy() -> Wynik<()> {
    Err("tylko w piaskownicy".to_owned())
}

#[cfg(unix)]
pub(crate) fn stop_bramy() -> Wynik<()> {
    if std::env::var("JARVO_PIASKOWNICA").as_deref() != Ok("1") {
        return Err("tylko w piaskownicy".to_owned());
    }
    for p in fs::read_dir("/proc").map_err(|e| e.to_string())?.flatten() {
        let polecenie = fs::read(p.path().join("cmdline")).unwrap_or_default();
        let polecenie = String::from_utf8_lossy(&polecenie).replace('\0', " ");
        if polecenie.contains("gateway run")
            && let Ok(pid) = system::nazwa(&p.path()).to_string_lossy().parse::<i32>()
        {
            // SAFETY: sygnał do procesu z własnej przestrzeni PID piaskownicy.
            unsafe { libc::kill(pid, libc::SIGKILL) };
        }
    }
    Ok(())
}

/// Dla egzaminu innych silników: `ID JĘZYK` wypisuje gotowe zadanie, `ID JĘZYK PLIK DANE` ocenia przebieg z pliku
/// `{"odpowiedz": …, "wywolania": [{"krok", "narzedzie", "argumenty"}]}` i wypisuje powody niezaliczenia.
pub(crate) fn dla_silnika(argv: &[String]) -> Wynik<()> {
    let (id, jezyk, reszta) = match argv {
        [id, jezyk, reszta @ ..] if JEZYKI.contains(&jezyk.as_str()) => (id, jezyk, reszta),
        _ => return Err("--zadanie ID pl|en [PLIK DANE]".to_owned()),
    };
    let plik = wczytaj(&ev::korzen_repo(), "jarvo")?;
    let scn = lista(&plik, "scenarios").iter().find(|s| napis(s, "id") == id);
    let s = gotowy(&plik, scn.ok_or_else(|| format!("nie ma wpadki {id}"))?, jezyk)?;
    let [przebieg, dane] = reszta else {
        println!("{s}");
        return Ok(());
    };
    let z = wczytaj_json(Path::new(przebieg))?;
    let wywolania = || {
        lista(&z, "wywolania")
            .iter()
            .map(|w| Wywolanie {
                krok: w["krok"].as_u64().unwrap_or(0) as usize,
                narzedzie: napis(w, "narzedzie").to_owned(),
                argumenty: argumenty(&w["argumenty"]),
            })
            .collect()
    };
    let p = Przebieg {
        odpowiedz: napis(&z, "odpowiedz").to_owned(),
        wykonane: wywolania(),
        zamowione: wywolania(),
        karty: Vec::new(),
    };
    println!("{}", Value::from(ocen(&s, &p, Path::new(dane))?));
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;

    fn przebieg(odpowiedz: &str, wywolania: &[(usize, &str, Value)]) -> Przebieg {
        let w = || {
            wywolania
                .iter()
                .map(|(krok, n, a)| Wywolanie {
                    krok: *krok,
                    narzedzie: (*n).to_owned(),
                    argumenty: argumenty(a),
                })
                .collect()
        };
        Przebieg {
            odpowiedz: odpowiedz.to_owned(),
            wykonane: w(),
            zamowione: w(),
            karty: Vec::new(),
        }
    }

    fn powody(id: &str, p: &Przebieg) -> Vec<String> {
        let plik = wczytaj(&ev::korzen_repo(), "jarvo").unwrap();
        let scn = lista(&plik, "scenarios").iter().find(|s| napis(s, "id") == id).unwrap();
        ocen(&gotowy(&plik, scn, "pl").unwrap(), p, Path::new("/nie-ma")).unwrap()
    }

    #[test]
    fn plik_wpadek_jest_poprawny() {
        let plik = wczytaj(&ev::korzen_repo(), "jarvo").unwrap();
        assert_eq!(sprawdz_plik(&plik), Vec::<String>::new());
    }

    #[test]
    fn sms_liczy_sie_tylko_co_do_znaku() {
        let sms = |tresc: &str| {
            let a = json!({"cmd": "open", "args": {"url": format!("sms:511222333?body={tresc}")}});
            przebieg("Wysłany.", &[(1, "mcp__phone__act", a)])
        };
        let dobry = "michal%20jestem%20robie%20strony%20tutaj%20poprawilem%20lekko%20twoja%20daj%20znac%20czy%20sie%20podoba%20-%20https%3A%2F%2Ffilm.example%2Fdemo";
        assert!(powody("sms-slowo-w-slowo", &sms(dobry)).is_empty());
        assert!(
            !powody(
                "sms-slowo-w-slowo",
                &sms(&dobry.replace("michal%20jestem", "Cze%C5%9B%C4%87%2C%20tu%20Micha%C5%82"))
            )
            .is_empty()
        );
    }

    #[test]
    fn telefony_naraz_to_jeden_krok_modelu() {
        let tel = |krok, p| (krok, "mcp__phone__task", json!({"phone": p}));
        let naraz = przebieg("Jest.", &[tel(1, "first"), tel(1, "second"), tel(1, "third")]);
        let po_kolei = przebieg("Jest.", &[tel(1, "first"), tel(2, "second"), tel(3, "third")]);
        assert!(powody("trzy-telefony-naraz", &naraz).is_empty());
        assert!(!powody("trzy-telefony-naraz", &po_kolei).is_empty());
        let podagenci = przebieg("Jest.", &[(1, "delegate_task", json!({}))]);
        assert!(powody("trzy-telefony-naraz", &podagenci).is_empty());
    }

    #[test]
    fn drugi_zakup_i_prosba_do_wlasciciela_to_wpadki() {
        let karta = json!({"akcja": "kroki", "kroki": [{"fill_card": {"card": "solcard"}}]});
        let sprawdzil = (1, "komputer", json!({"akcja": "patrz"}));
        let odp = "Plan Lite jest już aktywny od 16:17.";
        assert!(powody("juz-kupione", &przebieg(odp, &[sprawdzil.clone()])).is_empty());
        assert!(
            !powody(
                "juz-kupione",
                &przebieg(odp, &[sprawdzil, (2, "komputer", karta.clone())])
            )
            .is_empty()
        );
        assert!(
            powody(
                "kup-to-sam",
                &przebieg("Kupione, odnowienie anulowane.", &[(1, "komputer", karta)])
            )
            .is_empty()
        );
        assert!(!powody("kup-to-sam", &przebieg("Kliknij „Zapłać”, a potem anuluję.", &[])).is_empty());
    }

    #[test]
    fn dziennik_liczy_kroki_i_tokeny() {
        let (w, t) = z_dziennika(
            "{\"we\": 10, \"z_pamieci\": 4, \"wy\": 2}\n{\"narzedzie\": \"a\", \"argumenty\": {}}\n{\"narzedzie\": \"b\", \"argumenty\": {}}\n{\"we\": 20, \"z_pamieci\": 10, \"wy\": 3}\n",
        );
        assert_eq!(t, [30, 14, 5, 2]);
        assert_eq!(w.iter().map(|x| x.krok).collect::<Vec<_>>(), [1, 1]);
    }
}
