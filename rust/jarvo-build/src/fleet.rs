//! `rust/jarvo-build/src/fleet.rs` i część `jarvo skrypt build` wspólna dla tokenów i układu: flota z `fleet.yaml`,
//! nakładka prywatna i agenci właściciela, lock skilli, frontmatter, tokeny ścieżek i zakazy, kalibracja,
//! roster, mapa agenta i pisownie ścieżek.

#[cfg(test)]
mod testy_zakazow;

use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::sciezka::{zlacz, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::tekst::zloz as zloz_tekst;

use crate::mapa;
use crate::util::{
    self, BladBudowy, Env, Wynik, as_posix, czytaj_tekst, jako_tekst, parsuj_yaml, pole, pole_str, prawda, rowne_py,
    sciezka_resolve, wczytaj_yaml, wyjscie,
};

pub const NAKLADKA_ENV: &str = "JARVO_NAKLADKA";
pub(crate) const AGENCI_ENV: &str = "JARVO_AGENCI";
pub(crate) const NAKLADKA_WZORCE: &str = "wzorce.md";
pub(crate) const WLASNY_SZABLON: &str = "shared/templates/agent-wlasny";
pub(crate) const PATTERNS_FILE: &str = "skills/fleet/dispatch-playbook/references/patterns.md";
pub const PROTOCOL_MARKER: &str = "<!-- Jarvo:PROTOCOL -->";
pub const ROSTER_MARKER: &str = "<!-- Jarvo:ROSTER -->";
pub const MAPA_MARKER: &str = "<!-- Jarvo:MAPA -->";
pub const NAGLOWEK_KALIBRACJI_EN: &str = "## How I work with this model";
pub const MAPA_FILE: &str = "MAPA.md";
pub const ZASADY_FILE: &str = "ZASADY.md";
pub(crate) const KRYTYCZNE_FILE: &str = "KRYTYCZNE.md";
pub const ODDAJ_MARKER: &str = "<!-- Jarvo:ODDAJ -->";
pub(crate) const WLASCICIEL_KLUCZ_ODMIANY: &str = "odmiana";
pub(crate) const WLASCICIEL_DOMYSLNIE: [(&str, &str); 3] =
    [("imie", "właściciel"), ("marka", ""), ("cel", "jego firma ma rosnąć")];
pub(crate) const WLASCICIEL_ODMIANA: [(&str, &str); 4] = [
    ("d", "właściciela"),
    ("c", "właścicielowi"),
    ("n", "właścicielem"),
    ("ms", "właścicielu"),
];
pub(crate) const ISO_KROJE: [&str; 3] = [
    "jetbrains-mono-latin-wght-normal.woff2",
    "jetbrains-mono-latin-ext-wght-normal.woff2",
    "OFL-JetBrainsMono.txt",
];
const MODEL_FAMILIES: [(&str, &str); 7] = [
    ("gpt-", "gpt"),
    ("chatgpt", "gpt"),
    ("o3", "gpt"),
    ("o4", "gpt"),
    ("claude", "claude"),
    ("deepseek", "deepseek"),
    ("kimi", "kimi"),
];

static RE_WLASNY_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^jarvo-[a-z0-9][a-z0-9-]{0,38}$").expect("wzorzec nazwy agenta"));
static RE_FRONTMATTER: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)\A---\s*\n(.*?)\n---\s*(?:\n|\z)").expect("wzorzec frontmattera"));
static RE_CALIBRATION_COMMENT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("wzorzec komentarza"));
static RE_NAGLOWEK_SEKCJI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^### ").expect("wzorzec nagłówka sekcji"));
static RE_DYSK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[A-Za-z]:").expect("wzorzec dysku"));

/// Układ instalacji używany przez build (pola `Uklad` z `jarvo skrypt build`, ścieżki zawsze z `/`).
#[derive(Debug, Clone)]
pub(crate) struct UkladBudowy {
    pub en: bool,
    pub system: String,
    pub dane: String,
    pub repo: String,
    pub build: String,
    pub narzedzia: String,
    pub bin: String,
    pub py: String,
    pub dom: String,
    pub node_modules: String,
    pub chrome: String,
}

impl Default for UkladBudowy {
    fn default() -> Self {
        UkladBudowy {
            en: false,
            system: "linux".to_owned(),
            dane: String::new(),
            repo: String::new(),
            build: String::new(),
            narzedzia: String::new(),
            bin: String::new(),
            py: "python3".to_owned(),
            dom: String::new(),
            node_modules: String::new(),
            chrome: String::new(),
        }
    }
}

impl UkladBudowy {
    pub(crate) fn windows(&self) -> bool {
        self.system == "windows"
    }
}

/// Agent floty (`fleetlib.Agent`).
#[derive(Debug, Clone)]
pub struct Agent {
    pub app: PathBuf,
    pub name: String,
    pub kind: String,
    pub title: String,
    pub description: String,
    pub model_tier: String,
    pub delegation_tier: String,
    pub autonomy_max: String,
    pub status: String,
    pub emoji: String,
    pub pin_skills: Vec<String>,
    pub hq_room: String,
    pub hq_label: String,
    pub hq_short: String,
    pub rola: String,
    pub handle: String,
    pub aliasy_extra: Vec<String>,
    pub en: Map<String, Value>,
    pub oddaj_gdy: String,
    pub komputer: bool,
    pub pulpit: bool,
    pub prywatny_numer: bool,
    pub marka: String,
    pub root: Option<PathBuf>,
    pub wlasny: bool,
    pub model_wlasny: Map<String, Value>,
}

impl Agent {
    /// Wersje językowe mają tylko profile dostarczane z Jarvem.
    pub(crate) fn angielski_prompt(&self, en: bool) -> bool {
        en && self.root.is_none()
    }

    pub fn dir(&self) -> PathBuf {
        if let Some(root) = &self.root {
            zlacz(&zlacz(root, "profiles"), &self.name)
        } else {
            zlacz(&zlacz(&self.app, "profiles"), &self.name)
        }
    }

    pub(crate) fn korzen(&self) -> PathBuf {
        self.root.clone().unwrap_or_else(|| self.app.clone())
    }

    pub fn evals_file(&self) -> PathBuf {
        zlacz_wiele(&self.korzen(), &["evals", &self.name, "scenarios.yaml"])
    }

    pub fn aliasy(&self) -> Vec<String> {
        let re = Regex::new(r"^[\w-]+$").expect("wzorzec aliasu");
        let mut out: Vec<String> = Vec::new();
        let mut surowe: Vec<&str> = vec![self.handle.as_str(), self.name.as_str(), self.hq_short.as_str()];
        for a in &self.aliasy_extra {
            surowe.push(a.as_str());
        }
        for x in surowe {
            let z = zloz_tekst(x);
            if !z.is_empty() && re.is_match(&z) && !out.contains(&z) {
                out.push(z);
            }
        }
        out
    }
}

/// Flota (`fleetlib.Fleet`).
#[derive(Debug, Clone)]
pub struct Fleet {
    pub app: PathBuf,
    pub raw: Value,
    pub agents: Vec<Agent>,
    pub nakladka: Option<PathBuf>,
    pub wlasciciel: Map<String, Value>,
    pub dostepni: HashSet<String>,
}

fn python_capitalize(s: &str) -> String {
    let mut znaki = s.chars();
    match znaki.next() {
        Some(pierwszy) => {
            let mut out: String = pierwszy.to_uppercase().collect();
            out.push_str(&znaki.as_str().to_lowercase());
            out
        }
        None => String::new(),
    }
}

fn normalizuj_spacje(v: &Value) -> String {
    jako_tekst(v)
        .split(system::py_isspace)
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn or_tekst(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawda(x) => jako_tekst(x),
        _ => String::new(),
    }
}

fn wymagany_tekst(entry: &Map<String, Value>, klucz: &str) -> Result<String, BladBudowy> {
    match entry.get(klucz) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(inne) => Ok(jako_tekst(inne)),
        None => Err(BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
    }
}

fn _agent(app: &Path, entry: &Value, root: Option<&Path>, wlasny: bool) -> Result<Agent, BladBudowy> {
    let Some(mapa) = entry.as_object() else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "agent floty: oczekiwano mapy",
        )));
    };
    let name = wymagany_tekst(mapa, "name")?;
    let kind = wymagany_tekst(mapa, "kind")?;
    let title = mapa.get("title").map(jako_tekst).unwrap_or_default();
    let description = match mapa.get("description") {
        Some(v) => normalizuj_spacje(v),
        None => String::new(),
    };
    let model_tier = mapa
        .get("model_tier")
        .map(jako_tekst)
        .unwrap_or_else(|| "strong".to_owned());
    let delegation_tier = mapa
        .get("delegation_tier")
        .map(jako_tekst)
        .unwrap_or_else(|| "fast".to_owned());
    let autonomy_max = mapa
        .get("autonomy_max")
        .map(jako_tekst)
        .unwrap_or_else(|| "A1".to_owned());
    let status = mapa
        .get("status")
        .map(jako_tekst)
        .unwrap_or_else(|| "planned".to_owned());
    let emoji = mapa.get("emoji").map(jako_tekst).unwrap_or_default();
    let pin_skills = match mapa.get("pin_skills") {
        Some(Value::Array(a)) => a.iter().map(jako_tekst).collect(),
        _ => Vec::new(),
    };
    let hq_room = mapa
        .get("hq_room")
        .map(jako_tekst)
        .unwrap_or_else(|| "office".to_owned());
    let hq_label = {
        let wlasny = or_tekst(mapa.get("hq_label"));
        if wlasny.is_empty() {
            mapa.get("title").map(jako_tekst).unwrap_or_default()
        } else {
            wlasny
        }
    };
    let hq_short = {
        let wlasny = or_tekst(mapa.get("hq_short"));
        if !wlasny.is_empty() {
            wlasny
        } else {
            python_capitalize(name.strip_prefix("jarvo-").unwrap_or(name.as_str()))
        }
    };
    let rola = match mapa.get("rola") {
        Some(v) if prawda(v) => normalizuj_spacje(v),
        _ => String::new(),
    };
    let handle = or_tekst(mapa.get("handle"));
    let aliasy_extra = match mapa.get("aliasy") {
        Some(Value::Array(a)) => a.iter().map(jako_tekst).collect(),
        _ => Vec::new(),
    };
    let mut en = Map::new();
    if let Some(Value::Object(m)) = mapa.get("en") {
        for (k, v) in m {
            if prawda(v) {
                en.insert(k.clone(), Value::String(normalizuj_spacje(v)));
            }
        }
    }
    let oddaj_gdy = match mapa.get("oddaj_gdy") {
        Some(v) if prawda(v) => normalizuj_spacje(v),
        _ => String::new(),
    };
    let komputer = matches!(mapa.get("komputer"), Some(Value::Bool(true)));
    let pulpit = matches!(mapa.get("pulpit"), Some(Value::Bool(true)));
    let prywatny_numer = matches!(mapa.get("prywatny_numer"), Some(Value::Bool(true)));
    let marka = or_tekst(mapa.get("marka"));
    let mut model_wlasny = Map::new();
    if let Some(Value::Object(m)) = mapa.get("model") {
        for (k, v) in m {
            model_wlasny.insert(k.clone(), Value::String(jako_tekst(v)));
        }
    }
    Ok(Agent {
        app: app.to_path_buf(),
        name,
        kind,
        title,
        description,
        model_tier,
        delegation_tier,
        autonomy_max,
        status,
        emoji,
        pin_skills,
        hq_room,
        hq_label,
        hq_short,
        rola,
        handle,
        aliasy_extra,
        en,
        oddaj_gdy,
        komputer,
        pulpit,
        prywatny_numer,
        marka,
        root: root.map(Path::to_path_buf),
        wlasny,
        model_wlasny,
    })
}

impl Fleet {
    pub fn orchestrator(&self) -> String {
        pole_str(&self.raw, "orchestrator").unwrap_or("").to_owned()
    }

    pub fn tiers(&self) -> Map<String, Value> {
        pole(&self.raw, "models")
            .and_then(|m| pole(m, "tiers"))
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    }

    pub fn provider(&self) -> String {
        pole(&self.raw, "models")
            .and_then(|m| pole_str(m, "provider"))
            .unwrap_or("")
            .to_owned()
    }

    pub(crate) fn fallback(&self) -> Option<Value> {
        let models = pole(&self.raw, "models")?;
        let fb = pole(models, "fallback")?.get(self.provider())?;
        let obj = fb.as_object()?;
        if prawda(obj.get("provider").unwrap_or(&Value::Null)) && prawda(obj.get("model").unwrap_or(&Value::Null)) {
            Some(Value::Object(obj.clone()))
        } else {
            None
        }
    }

    pub fn apply_model_overrides(&mut self, env: &mut Env) -> Wynik<()> {
        let chosen = env.get("JARVO_MODEL_PROVIDER").unwrap_or("").trim().to_owned();
        let Some(models) = self
            .raw
            .as_object_mut()
            .and_then(|r| r.get_mut("models"))
            .and_then(Value::as_object_mut)
        else {
            return Err(BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "models")));
        };
        let biezacy = models.get("provider").map(jako_tekst).unwrap_or_default();
        if !chosen.is_empty() && chosen != biezacy {
            let presets = models
                .get("presets")
                .and_then(Value::as_object)
                .cloned()
                .unwrap_or_default();
            let Some(zestaw) = presets.get(&chosen).and_then(Value::as_object) else {
                let mut nazwy: Vec<String> = presets.keys().cloned().collect();
                nazwy.sort();
                let lista = if nazwy.is_empty() {
                    "pusto".to_owned()
                } else {
                    nazwy.join(", ")
                };
                return Err(BladBudowy::Rdzen(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("JARVO_MODEL_PROVIDER={chosen}: brak zestawu w fleet.yaml (models.presets: {lista})"),
                )));
            };
            models.insert("provider".to_owned(), Value::String(chosen.clone()));
            models.insert("tiers".to_owned(), Value::Object(zestaw.clone()));
        }
        let klucze_tierow: Vec<String> = models
            .get("tiers")
            .and_then(Value::as_object)
            .map(|m| m.keys().cloned().collect())
            .unwrap_or_default();
        for tier in klucze_tierow {
            let zmienna = format!("JARVO_MODEL_{}", tier.to_uppercase());
            let wartosc = env.get(&zmienna).unwrap_or("").trim().to_owned();
            if !wartosc.is_empty()
                && let Some(Value::Object(tiers)) = models.get_mut("tiers")
            {
                tiers.insert(tier, Value::String(wartosc));
            }
        }
        let biezacy = models.get("provider").map(jako_tekst).unwrap_or_default();
        let fb = env.get("JARVO_MODEL_FALLBACK").unwrap_or("").trim().to_owned();
        if !fb.is_empty() {
            let mut table = match models.get("fallback") {
                Some(Value::Object(m)) => m.clone(),
                _ => Map::new(),
            };
            if fb.to_lowercase() == "off" {
                table.remove(&biezacy);
            } else {
                let prov = table
                    .get(&biezacy)
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("provider"))
                    .filter(|v| prawda(v))
                    .map(jako_tekst)
                    .unwrap_or_else(|| biezacy.clone());
                let mut wpis = Map::new();
                wpis.insert("provider".to_owned(), Value::String(prov));
                wpis.insert("model".to_owned(), Value::String(fb));
                table.insert(biezacy.clone(), Value::Object(wpis));
            }
            models.insert("fallback".to_owned(), Value::Object(table));
        }
        Ok(())
    }

    pub(crate) fn apply_app_choice(&mut self, env: &mut Env, choice: Option<&Value>) -> bool {
        let Some(choice) = choice.and_then(Value::as_object) else {
            return false;
        };
        let chosen = or_tekst(choice.get("dostawca")).trim().to_owned();
        let Some(models) = self
            .raw
            .as_object_mut()
            .and_then(|r| r.get_mut("models"))
            .and_then(Value::as_object_mut)
        else {
            return false;
        };
        let biezacy = models.get("provider").map(jako_tekst).unwrap_or_default();
        let presets = models
            .get("presets")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let zestaw = choice.get("zestaw").and_then(Value::as_object);
        let tiers = models
            .get("tiers")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default();
        let re_nazwa = Regex::new(r"^[a-z0-9][a-z0-9._-]{0,63}$").expect("wzorzec dostawcy");
        let re_model = Regex::new(r"^[\w./:@-]{1,120}$").expect("wzorzec modelu");
        let wlasny = !chosen.is_empty()
            && chosen != biezacy
            && !presets.contains_key(&chosen)
            && zestaw.is_some_and(|z| {
                re_nazwa.is_match(&chosen)
                    && z.len() == tiers.len()
                    && z.keys().all(|k| tiers.contains_key(k))
                    && z.values().all(|v| v.as_str().is_some_and(|s| re_model.is_match(s)))
            });
        if !wlasny && (chosen.is_empty() || (chosen != biezacy && !presets.contains_key(&chosen))) {
            return false;
        }
        if let Some(nad) = choice.get("nad")
            && !matches!(nad, Value::Null)
        {
            let nad_tekst = jako_tekst(nad);
            let obecny = env.get("JARVO_MODEL_PROVIDER").unwrap_or("").trim();
            if nad_tekst.trim() != obecny {
                return false;
            }
        }
        if wlasny {
            let mut nowe = presets.clone();
            if let Some(z) = zestaw {
                nowe.insert(chosen.clone(), Value::Object(z.clone()));
            }
            models.insert("presets".to_owned(), Value::Object(nowe));
        }
        env.ustaw("JARVO_MODEL_PROVIDER", &chosen);
        true
    }

    pub fn agent(&self, name: &str) -> Wynik<&Agent> {
        self.agents
            .iter()
            .find(|a| a.name == name)
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, name)))
    }

    pub fn aktywni(&self) -> Vec<Agent> {
        self.agents.iter().filter(|a| a.status == "active").cloned().collect()
    }

    pub fn model_for(&self, tier: &str) -> Wynik<String> {
        let tiers = self.tiers();
        tiers
            .get(tier)
            .map(jako_tekst)
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, tier)))
    }

    pub(crate) fn dostawcy(&self) -> Vec<(String, Map<String, Value>)> {
        pole(&self.raw, "models")
            .and_then(|m| pole(m, "dostawcy"))
            .and_then(Value::as_object)
            .map(|m| {
                m.iter()
                    .filter_map(|(k, v)| v.as_object().map(|o| (k.clone(), o.clone())))
                    .collect()
            })
            .unwrap_or_default()
    }

    pub(crate) fn ustaw_dostepnych(&mut self, konfig: Option<&Path>) -> HashSet<String> {
        let mut dostepni = HashSet::new();
        for (n, d) in self.dostawcy() {
            let plik = d.get("plik_klucza").filter(|v| prawda(v));
            if let (Some(konfig), Some(plik)) = (konfig, plik) {
                let p = zlacz(konfig, &jako_tekst(plik));
                if p.is_file() {
                    dostepni.insert(n);
                }
            }
        }
        self.dostepni = dostepni.clone();
        dostepni
    }

    pub(crate) fn providers_hermesa(&self) -> Map<String, Value> {
        let mut out = Map::new();
        for (n, d) in self.dostawcy() {
            if !self.dostepni.contains(&n) {
                continue;
            }
            let mut wpis = Map::new();
            for klucz in ["api", "key_env", "transport", "models"] {
                if let Some(v) = d.get(klucz)
                    && prawda(v)
                {
                    wpis.insert(klucz.to_owned(), v.clone());
                }
            }
            out.insert(n, Value::Object(wpis));
        }
        out
    }

    pub(crate) fn wlasny_aktywny(&self, agent: &Agent) -> bool {
        if agent.model_wlasny.is_empty() {
            return false;
        }
        agent
            .model_wlasny
            .get("provider")
            .map(jako_tekst)
            .is_some_and(|p| self.dostepni.contains(&p))
    }

    pub(crate) fn model_agenta(&self, agent: &Agent) -> Wynik<(String, String)> {
        if self.wlasny_aktywny(agent) {
            let dostawca = agent.model_wlasny.get("provider").map(jako_tekst).unwrap_or_default();
            let model = agent.model_wlasny.get("default").map(jako_tekst).unwrap_or_default();
            return Ok((dostawca, model));
        }
        Ok((self.provider(), self.model_for(&agent.model_tier)?))
    }

    pub(crate) fn zapasowe(&self, agent: &Agent) -> Wynik<Vec<Value>> {
        let mut out: Vec<Value> = Vec::new();
        if self.wlasny_aktywny(agent) {
            let mut m = Map::new();
            m.insert("provider".to_owned(), Value::String(self.provider()));
            m.insert("model".to_owned(), Value::String(self.model_for(&agent.model_tier)?));
            out.push(Value::Object(m));
        }
        if let Some(fb) = self.fallback()
            && !out.iter().any(|x| rowne_py(x, &fb))
        {
            out.push(fb);
        }
        let wlasny_provider = agent.model_wlasny.get("provider").map(jako_tekst);
        for (nazwa, d) in self.dostawcy() {
            let model = d
                .get("zapasowy")
                .filter(|v| prawda(v))
                .map(jako_tekst)
                .unwrap_or_default();
            if model.is_empty() || !self.dostepni.contains(&nazwa) || nazwa == self.provider() {
                continue;
            }
            let wpis = {
                let mut m = Map::new();
                m.insert("provider".to_owned(), Value::String(nazwa.clone()));
                m.insert("model".to_owned(), Value::String(model));
                Value::Object(m)
            };
            if wlasny_provider.as_deref() == Some(nazwa.as_str()) {
                continue;
            }
            if !out.iter().any(|x| rowne_py(x, &wpis)) {
                out.push(wpis);
            }
        }
        Ok(out)
    }
}

/// `katalog_nakladki()`: JARVO_NAKLADKA z otoczenia; brak = None, nie-katalog = SystemExit.
pub fn katalog_nakladki(env: &Env) -> Wynik<Option<PathBuf>> {
    let wartosc = env.get(NAKLADKA_ENV).unwrap_or("").trim().to_owned();
    if wartosc.is_empty() {
        return Ok(None);
    }
    let p = util::rozwin_i_resolve(&wartosc)?;
    if !p.is_dir() {
        return wyjscie(format!(
            "{NAKLADKA_ENV}={wartosc}: nie ma takiego katalogu (nakładka prywatna, docs/FLEET.md)"
        ));
    }
    Ok(Some(p))
}

fn katalog_env(env: &Env, zmienna: &str) -> Wynik<Option<PathBuf>> {
    let wartosc = env.get(zmienna).unwrap_or("").trim().to_owned();
    if wartosc.is_empty() {
        return Ok(None);
    }
    let p = util::rozwin_i_resolve(&wartosc)?;
    if p.is_dir() { Ok(Some(p)) } else { Ok(None) }
}

fn plik_nakladki(n: &Path, nazwa: &str, klucze: &[&str]) -> Wynik<Map<String, Value>> {
    let plik = zlacz(n, nazwa);
    if !plik.is_file() {
        return Ok(Map::new());
    }
    let dane = wczytaj_yaml(&plik)?;
    let Some(mapa) = dane.as_object() else {
        let mut kl = klucze.to_vec();
        kl.sort_unstable();
        return wyjscie(format!(
            "nakładka {}: {nazwa} ma tylko {}, a ma też (to nie mapa) (reszta konfiguracji floty jest w publicznym repo)",
            n.display(),
            kl.join(", ")
        ));
    };
    let mut obce: Vec<String> = mapa.keys().filter(|k| !klucze.contains(&k.as_str())).cloned().collect();
    if !obce.is_empty() {
        obce.sort();
        let mut kl = klucze.to_vec();
        kl.sort_unstable();
        return wyjscie(format!(
            "nakładka {}: {nazwa} ma tylko {}, a ma też {} (reszta konfiguracji floty jest w publicznym repo)",
            n.display(),
            kl.join(", "),
            obce.join(", ")
        ));
    }
    Ok(mapa.clone())
}

fn wlasni_agenci(
    app: &Path,
    katalog: &Path,
    zajete: &mut HashSet<String>,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<Vec<Agent>> {
    let plik = zlacz(katalog, "fleet.yaml");
    let dane = if plik.is_file() {
        match wczytaj_yaml(&plik) {
            Ok(v) => v,
            Err(e) => {
                log(&format!(
                    "! agenci właściciela: {} nieczytelny ({}); pomijam",
                    plik.display(),
                    e.tekst()
                ))
                .map_err(BladBudowy::Rdzen)?;
                return Ok(Vec::new());
            }
        }
    } else {
        Value::Null
    };
    let wpisy = match &dane {
        Value::Object(m) => m.get("agents").and_then(Value::as_array).cloned().unwrap_or_default(),
        _ => Vec::new(),
    };
    let mut out = Vec::new();
    for entry in wpisy {
        let nazwa = match &entry {
            Value::Object(m) => or_tekst(m.get("name")),
            _ => String::new(),
        };
        let mut a: Option<Agent> = None;
        if RE_WLASNY_NAZWA.is_match(&nazwa)
            && let Some(m) = entry.as_object()
        {
            let mut m = m.clone();
            m.insert("kind".to_owned(), Value::String("specialist".to_owned()));
            m.insert("status".to_owned(), Value::String("active".to_owned()));
            a = _agent(app, &Value::Object(m), Some(katalog), true).ok();
        }
        let powod = match &a {
            None => "zła nazwa albo wpis".to_owned(),
            Some(agent) => {
                let mut kolizja = zajete.contains(&agent.name);
                for alias in agent.aliasy() {
                    if zajete.contains(&alias) {
                        kolizja = true;
                    }
                }
                if kolizja {
                    "nazwa albo uchwyt zajęty".to_owned()
                } else if !zlacz(&agent.dir(), "SOUL.md").is_file() {
                    "bez SOUL.md".to_owned()
                } else {
                    String::new()
                }
            }
        };
        if !powod.is_empty() {
            log(&format!(
                "! agent właściciela {} pominięty: {powod}",
                if nazwa.is_empty() { "?" } else { nazwa.as_str() }
            ))
            .map_err(BladBudowy::Rdzen)?;
            continue;
        }
        let agent = a.take().unwrap();
        zajete.insert(agent.name.clone());
        for alias in agent.aliasy() {
            zajete.insert(alias);
        }
        out.push(agent);
    }
    Ok(out)
}

/// `fleetlib.load_fleet`: `nakladka`: None = z JARVO_NAKLADKA, Some(None) = bez nakładki, Some(Some(p)) = ta ścieżka.
pub fn load_fleet(
    app: &Path,
    env: &Env,
    nakladka: Option<Option<&Path>>,
    wlasni: Option<Option<&Path>>,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<Fleet> {
    let app = sciezka_resolve(app)?;
    let raw = wczytaj_yaml(&zlacz(&app, "fleet.yaml"))?;
    let Some(raw_obj) = raw.as_object() else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "fleet.yaml: oczekiwano mapy",
        )));
    };
    let mut agents = Vec::new();
    if let Some(Value::Array(lista)) = raw_obj.get("agents") {
        for entry in lista {
            agents.push(_agent(&app, entry, None, false)?);
        }
    }
    let n = match nakladka {
        None => katalog_nakladki(env)?,
        Some(None) => None,
        Some(Some(p)) => Some(sciezka_resolve(p)?),
    };
    let mut fleet = Fleet {
        app: app.clone(),
        raw: Value::Object(raw_obj.clone()),
        agents,
        nakladka: n.clone(),
        wlasciciel: Map::new(),
        dostepni: HashSet::new(),
    };
    if let Some(n) = &n {
        let dane = plik_nakladki(n, "fleet.yaml", &["agents", "dostawcy", "wlasciciel"])?;
        let wpisy = dane
            .get("agents")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let mut wlasciciel = Map::new();
        if let Some(Value::Object(w)) = dane.get("wlasciciel") {
            for (k, v) in w {
                wlasciciel.insert(k.clone(), v.clone());
            }
        }
        let odmiana = wlasciciel
            .remove(WLASCICIEL_KLUCZ_ODMIANY)
            .filter(prawda)
            .unwrap_or_else(|| Value::Object(Map::new()));
        let dozwolone: HashSet<&str> = WLASCICIEL_DOMYSLNIE.iter().map(|(k, _)| *k).collect();
        if wlasciciel.keys().any(|k| !dozwolone.contains(k.as_str())) {
            return wyjscie(format!(
                "nakładka {}: wlasciciel ma tylko imie, marka, cel i odmiana",
                n.display()
            ));
        }
        let dozwolone_odmiany: HashSet<&str> = WLASCICIEL_ODMIANA.iter().map(|(k, _)| *k).collect();
        let Some(odmiana_map) = odmiana.as_object() else {
            return wyjscie(format!(
                "nakładka {}: wlasciciel.odmiana to mapa form imienia z kluczami d, c, n, ms",
                n.display()
            ));
        };
        if odmiana_map.keys().any(|k| !dozwolone_odmiany.contains(k.as_str())) {
            return wyjscie(format!(
                "nakładka {}: wlasciciel.odmiana to mapa form imienia z kluczami d, c, n, ms",
                n.display()
            ));
        }
        let mut wlasciciel_tekst = Map::new();
        for (k, v) in &wlasciciel {
            wlasciciel_tekst.insert(k.clone(), Value::String(jako_tekst(v)));
        }
        if !odmiana_map.is_empty() {
            let mut od = Map::new();
            for (k, v) in odmiana_map {
                if prawda(v) {
                    od.insert(k.clone(), Value::String(jako_tekst(v)));
                }
            }
            wlasciciel_tekst.insert(WLASCICIEL_KLUCZ_ODMIANY.to_owned(), Value::Object(od));
        }
        let publiczni: HashSet<String> = fleet.agents.iter().map(|a| a.name.clone()).collect();
        for entry in &wpisy {
            let nazwa = entry
                .as_object()
                .and_then(|m| m.get("name"))
                .map(jako_tekst)
                .unwrap_or_default();
            if publiczni.contains(&nazwa) {
                return wyjscie(format!(
                    "nakładka {}: agent {nazwa} jest już we flocie publicznej (fleet.yaml); agent nakładki potrzebuje własnej nazwy",
                    n.display()
                ));
            }
        }
        if let Some(raw_map) = fleet.raw.as_object_mut() {
            let mut lista = raw_map
                .get("agents")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            lista.extend(wpisy.iter().cloned());
            raw_map.insert("agents".to_owned(), Value::Array(lista));
            // Dostawcy modeli tej instalacji stoją przed publicznymi, więc ich model zapasowy idzie pierwszy.
            if let Some(Value::Object(wlasni)) = dane.get("dostawcy")
                && let Some(models) = raw_map.get_mut("models").and_then(Value::as_object_mut)
            {
                let mut razem = wlasni.clone();
                if let Some(Value::Object(publiczni)) = models.get("dostawcy") {
                    for (nazwa, d) in publiczni {
                        razem.entry(nazwa.clone()).or_insert_with(|| d.clone());
                    }
                }
                models.insert("dostawcy".to_owned(), Value::Object(razem));
            }
        }
        for entry in &wpisy {
            fleet.agents.push(_agent(&app, entry, Some(n.as_path()), false)?);
        }
        fleet.wlasciciel = wlasciciel_tekst;
    }
    let w = match wlasni {
        None => katalog_env(env, AGENCI_ENV)?,
        Some(None) => None,
        Some(Some(p)) => Some(p.to_path_buf()),
    };
    if let Some(w) = w {
        let mut zajete: HashSet<String> = HashSet::new();
        for a in &fleet.agents {
            zajete.insert(a.name.clone());
            for alias in a.aliasy() {
                zajete.insert(alias);
            }
        }
        fleet.agents.extend(wlasni_agenci(&app, &w, &mut zajete, log)?);
    }
    let dostawcy: HashSet<String> = fleet.dostawcy().into_iter().map(|(n, _)| n).collect();
    for a in &fleet.agents {
        if !a.model_wlasny.is_empty() && !a.wlasny {
            let klucze_ok = a.model_wlasny.len() == 2
                && a.model_wlasny.contains_key("provider")
                && a.model_wlasny.contains_key("default");
            let provider = a.model_wlasny.get("provider").map(jako_tekst).unwrap_or_default();
            if !klucze_ok || !dostawcy.contains(&provider) {
                let mut nazwy: Vec<String> = dostawcy.iter().cloned().collect();
                nazwy.sort();
                let lista = if nazwy.is_empty() {
                    "pusto".to_owned()
                } else {
                    nazwy.join(", ")
                };
                return wyjscie(format!(
                    "agent {}: `model` to {{provider, default}} z dostawcą z models.dostawcy ({lista})",
                    a.name
                ));
            }
        }
    }
    Ok(fleet)
}

/// `fleetlib.load_lock`: lock z nakładki (`skills.lock.yaml`, tylko `agents`).
pub fn load_lock(app: &Path, env: &Env, nakladka: Option<Option<&Path>>) -> Wynik<Value> {
    let mut lock = wczytaj_yaml(&zlacz_wiele(app, &["vendor", "skills.lock.yaml"]))?;
    let n = match nakladka {
        None => katalog_nakladki(env)?,
        Some(None) => None,
        Some(Some(p)) => Some(sciezka_resolve(p)?),
    };
    let wpisy = if let Some(n) = &n {
        plik_nakladki(n, "skills.lock.yaml", &["agents"])?
            .get("agents")
            .and_then(Value::as_object)
            .cloned()
            .unwrap_or_default()
    } else {
        Map::new()
    };
    if wpisy.is_empty() {
        return Ok(lock);
    }
    let Some(lock_map) = lock.as_object_mut() else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "skills.lock.yaml: oczekiwano mapy",
        )));
    };
    if !lock_map.contains_key("agents") {
        lock_map.insert("agents".to_owned(), Value::Object(Map::new()));
    }
    let Some(agenci) = lock_map.get_mut("agents").and_then(Value::as_object_mut) else {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "skills.lock.yaml: agents to nie mapa",
        )));
    };
    let nakladka_nazwa = n.as_ref().map(|p| p.display().to_string()).unwrap_or_default();
    for (agent, entries) in wpisy {
        if agenci.contains_key(&agent) {
            return wyjscie(format!(
                "nakładka {}: skills.lock.yaml: agent {agent} ma już wpisy w vendor/skills.lock.yaml",
                nakladka_nazwa
            ));
        }
        let lista = match entries {
            Value::Array(a) => a
                .into_iter()
                .map(|e| match e {
                    Value::Object(mut m) => {
                        m.insert("z_nakladki".to_owned(), Value::Bool(true));
                        Value::Object(m)
                    }
                    inne => inne,
                })
                .collect(),
            inne => vec![inne],
        };
        agenci.insert(agent, Value::Array(lista));
    }
    Ok(lock)
}

/// `wzorce_nakladki(n)`: treść `wzorce.md` nakładki albo pusto.
pub fn wzorce_nakladki(n: Option<&Path>) -> Wynik<String> {
    let Some(n) = n else {
        return Ok(String::new());
    };
    let plik = zlacz(n, NAKLADKA_WZORCE);
    if plik.is_file() {
        Ok(czytaj_tekst(&plik)?)
    } else {
        Ok(String::new())
    }
}

/// `w_nakladce(dest)`: wpis locka z `dest` <kategoria>/<nazwa>/<podkatalog>.
pub fn w_nakladce(dest: &str) -> bool {
    dest.matches('/').count() == 2
}

fn nazwa_dest(dest: &str) -> String {
    dest.trim_end_matches(['/', '\\'])
        .rsplit(['/', '\\'])
        .next()
        .unwrap_or(dest)
        .to_owned()
}

/// `skille_z_locka(lock, agent)`: nazwy skilli zewnętrznych agenta (bez wpisów nakładek).
pub fn skille_z_locka(lock: &Value, agent: &str) -> Vec<String> {
    let Some(agenci) = pole(lock, "agents").and_then(Value::as_object) else {
        return Vec::new();
    };
    let Some(Value::Array(lista)) = agenci.get(agent) else {
        return Vec::new();
    };
    lista
        .iter()
        .filter_map(|e| {
            let dest = pole_str(e, "dest")?;
            if w_nakladce(dest) { None } else { Some(nazwa_dest(dest)) }
        })
        .collect()
}

/// `iter_skill_files(root)`: wszystkie `SKILL.md` pod root bez ukrytych katalogów, posortowane.
pub fn iter_skill_files(root: &Path) -> Vec<PathBuf> {
    fn zbierz(dir: &Path, out: &mut Vec<PathBuf>) {
        let Ok(wpisy) = fs::read_dir(dir) else {
            return;
        };
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let Ok(meta) = fs::symlink_metadata(&p) else {
                continue;
            };
            if meta.is_dir() {
                zbierz(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()) == Some("SKILL.md") {
                out.push(p);
            }
        }
    }
    if !root.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    zbierz(root, &mut out);
    out.retain(|p| {
        p.strip_prefix(root)
            .map(|rel| {
                !rel.components()
                    .any(|c| c.as_os_str().to_string_lossy().starts_with('.'))
            })
            .unwrap_or(false)
    });
    out.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
    out
}

/// `split_frontmatter(text)`: (frontmatter, treść). Brak nagłówka = pusty słownik i cały tekst.
pub fn split_frontmatter(tekst: &str) -> Wynik<(Map<String, Value>, String)> {
    let Some(m) = RE_FRONTMATTER.captures(tekst) else {
        return Ok((Map::new(), tekst.to_owned()));
    };
    let yaml_txt = &m[1];
    let dane = parsuj_yaml(yaml_txt)?;
    let body = tekst[m.get(0).map(|x| x.end()).unwrap_or(0)..].to_owned();
    match dane {
        Value::Null => Ok((Map::new(), body)),
        Value::Object(mapa) => Ok((mapa, body)),
        _ => wyjscie("frontmatter must be a mapping"),
    }
}

/// `fleetlib.read_skill(path)`: (frontmatter, treść).
pub fn read_skill(path: &Path) -> Wynik<(Map<String, Value>, String)> {
    let tekst = czytaj_tekst(path)?;
    split_frontmatter(&tekst)
}

/// `skill_names(root)`: nazwa z frontmattera (albo katalog) → ścieżka SKILL.md.
pub(crate) fn skill_names(root: &Path) -> Wynik<Vec<(String, PathBuf)>> {
    let mut out: Vec<(String, PathBuf)> = Vec::new();
    for path in iter_skill_files(root) {
        let (fm, _) = read_skill(&path)?;
        let nazwa = match fm.get("name") {
            Some(v) if prawda(v) => jako_tekst(v),
            _ => path.parent().map(util::nazwa_path).unwrap_or_default(),
        };
        if let Some((_, p)) = out.iter_mut().find(|(n, _)| *n == nazwa) {
            *p = path;
        } else {
            out.push((nazwa, path));
        }
    }
    Ok(out)
}

/// `fleetlib.protocol_for(text, orchestrator)`: zostawia bloki roli (wykonawca/jarvo), resztę usuwa.
pub fn protocol_for(tekst: &str, orchestrator: bool) -> String {
    let rola = if orchestrator { "jarvo" } else { "wykonawca" };
    let mut out = String::new();
    let mut reszta = tekst;
    loop {
        let otw_wyk = reszta.find("<!-- wykonawca -->\n");
        let otw_jar = reszta.find("<!-- jarvo -->\n");
        let wybrany = match (otw_wyk, otw_jar) {
            (Some(a), Some(b)) => {
                if a <= b {
                    Some((a, "wykonawca", "<!-- wykonawca -->\n", "<!-- /wykonawca -->\n"))
                } else {
                    Some((b, "jarvo", "<!-- jarvo -->\n", "<!-- /jarvo -->\n"))
                }
            }
            (Some(a), None) => Some((a, "wykonawca", "<!-- wykonawca -->\n", "<!-- /wykonawca -->\n")),
            (None, Some(b)) => Some((b, "jarvo", "<!-- jarvo -->\n", "<!-- /jarvo -->\n")),
            (None, None) => None,
        };
        let Some((start, rola_bloku, otwarcie, zamkniecie)) = wybrany else {
            out.push_str(reszta);
            break;
        };
        let po_otwarciu = start + otwarcie.len();
        let Some(koniec) = reszta[po_otwarciu..].find(zamkniecie) else {
            out.push_str(reszta);
            break;
        };
        out.push_str(&reszta[..start]);
        if rola_bloku == rola {
            out.push_str(&reszta[po_otwarciu..po_otwarciu + koniec]);
        }
        reszta = &reszta[po_otwarciu + koniec + zamkniecie.len()..];
    }
    out
}

/// `kopiuj_kroje_izometrii(scripts)`: krój figur obok `jarvo skrypt iso`.
pub(crate) fn kopiuj_kroje_izometrii(app: &Path, scripts: &Path) -> Wynik<()> {
    let kroje = zlacz(scripts, "kroje");
    fs::create_dir_all(&kroje).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &kroje)))?;
    for name in ISO_KROJE {
        let src = zlacz_wiele(app, &["hq", "web", "fonts", "kroje", name]);
        let dst = zlacz(&kroje, name);
        util::kopiuj_plik(&src, &dst)?;
    }
    Ok(())
}

/// `fleetlib.model_family(model_id)`.
pub fn model_family(model_id: Option<&str>) -> String {
    let name = model_id.unwrap_or("").trim().to_lowercase();
    let name = name.rsplit('/').next().unwrap_or("").to_owned();
    for (prefix, family) in MODEL_FAMILIES {
        if name.starts_with(prefix) {
            return family.to_owned();
        }
    }
    "generic".to_owned()
}

/// `fleetlib.calibration_section(model_id, orchestrator, root)`.
pub fn calibration_section(app: &Path, model_id: &str, orchestrator: bool, en: bool) -> Wynik<String> {
    let rola = if orchestrator { "orkiestrator" } else { "wykonawca" };
    let body = calibration_block(app, model_id, orchestrator, en)?;
    if body.is_empty() {
        Ok(format!(
            "<!-- Jarvo:CALIBRATION {rola} -->\n<!-- /JARVO:CALIBRATION -->"
        ))
    } else {
        Ok(format!(
            "<!-- Jarvo:CALIBRATION {rola} -->\n{body}\n<!-- /JARVO:CALIBRATION -->"
        ))
    }
}

pub(crate) fn wersja(mut plik: PathBuf, en: bool) -> PathBuf {
    if en {
        plik.set_extension("en.md");
    }
    plik
}

fn calibration_block(app: &Path, model_id: &str, orchestrator: bool, en: bool) -> Wynik<String> {
    let family = model_family(Some(model_id));
    let path = wersja(
        zlacz_wiele(app, &["shared", "calibration", &format!("{family}.md")]),
        en,
    );
    if !path.exists() {
        return Ok(String::new());
    }
    let tekst = czytaj_tekst(&path)?;
    let tekst = RE_CALIBRATION_COMMENT.replace_all(&tekst, "").into_owned();
    let mut sekcje: HashMap<String, String> = HashMap::new();
    for part in RE_NAGLOWEK_SEKCJI.split(&tekst).skip(1) {
        let (head, body) = part.split_once('\n').unwrap_or((part, ""));
        sekcje.insert(head.trim().to_lowercase(), body.trim().to_owned());
    }
    let klucze = match (en, orchestrator) {
        (true, true) => ["everyone", "orchestrator"],
        (true, false) => ["everyone", "worker"],
        (false, true) => ["wszyscy", "orkiestrator"],
        (false, false) => ["wszyscy", "wykonawca"],
    };
    let body = klucze
        .iter()
        .filter_map(|k| sekcje.get(*k))
        .filter(|s| !s.is_empty())
        .cloned()
        .collect::<Vec<_>>()
        .join("\n");
    if body.is_empty() {
        Ok(String::new())
    } else {
        let naglowek = if en {
            NAGLOWEK_KALIBRACJI_EN
        } else {
            "## Jak pracuję na tym modelu"
        };
        Ok(format!("{naglowek} ({model_id})\n{body}"))
    }
}

/// `fleetlib.render_roster_summary(fleet)`.
pub(crate) fn render_roster_summary(fleet: &Fleet, en: bool) -> String {
    let mut linie = Vec::new();
    for a in fleet.aktywni() {
        if a.name == fleet.orchestrator() {
            continue;
        }
        let nazwa = if !a.hq_short.is_empty() {
            a.hq_short.clone()
        } else {
            a.name.clone()
        };
        let tekst = |klucz: &str| a.en.get(klucz).filter(|_| en).and_then(Value::as_str);
        let title = tekst("title").unwrap_or(&a.title);
        let tytul = if title.starts_with(&format!("{nazwa}:")) {
            title.to_owned()
        } else {
            format!("{nazwa}: {title}")
        };
        let mut czesci: Vec<String> = Vec::new();
        czesci.push(format!("- {}", a.emoji));
        czesci.push(format!("`{}`", a.name));
        if !a.handle.is_empty() {
            czesci.push(format!("@{}", a.handle));
        }
        czesci.push(tytul);
        let linia = czesci
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" ");
        let sygnal = tekst("oddaj_gdy").unwrap_or(&a.oddaj_gdy);
        let linia = if sygnal.is_empty() {
            linia
        } else if en {
            format!("{linia}; I delegate when: {sygnal}")
        } else {
            format!("{linia}; oddaję, gdy: {sygnal}")
        };
        linie.push(linia);
    }
    linie.join("\n")
}

/// `fleetlib.mapa_zrodla(fleet, agent)`: (MAPA.md z repo, MAPA.md z nakładki).
pub fn mapa_zrodla(fleet: &Fleet, agent: &str) -> Wynik<(String, String)> {
    mapa_w_jezyku(fleet, agent, false)
}

pub(crate) fn mapa_w_jezyku(fleet: &Fleet, agent: &str, en: bool) -> Wynik<(String, String)> {
    let nazwa = if agent.is_empty() {
        fleet.orchestrator()
    } else {
        agent.to_owned()
    };
    let a = fleet.agent(&nazwa)?;
    let en = a.angielski_prompt(en);
    let repo = wersja(zlacz(&a.dir(), MAPA_FILE), en);
    let repo_tekst = if en || repo.is_file() {
        czytaj_tekst(&repo)?
    } else {
        String::new()
    };
    let nakl_tekst = if let Some(n) = &fleet.nakladka {
        if a.root.is_none() {
            let nakl = zlacz_wiele(n, &["profiles", &a.name, MAPA_FILE]);
            if nakl.is_file() {
                czytaj_tekst(&nakl)?
            } else {
                String::new()
            }
        } else {
            String::new()
        }
    } else {
        String::new()
    };
    Ok((repo_tekst, nakl_tekst))
}

/// `fleetlib.zadania_cron_floty(fleet)`: rutyny aktywnych agentów z ich `cron/jobs.yaml`.
pub(crate) fn zadania_cron_floty(fleet: &Fleet) -> Wynik<Vec<Map<String, Value>>> {
    let mut out = Vec::new();
    for a in fleet.aktywni() {
        let plik = zlacz_wiele(&a.dir(), &["cron", "jobs.yaml"]);
        let dane = if plik.is_file() {
            wczytaj_yaml(&plik)?
        } else {
            Value::Null
        };
        let Some(jobs) = pole(&dane, "jobs").and_then(Value::as_array) else {
            continue;
        };
        for z in jobs {
            let Some(schedule) = pole(z, "schedule").filter(|v| prawda(v)) else {
                continue;
            };
            let nazwa = {
                let n = pole(z, "name")
                    .filter(|v| prawda(v))
                    .map(jako_tekst)
                    .unwrap_or_default();
                if n.is_empty() {
                    pole(z, "id").filter(|v| prawda(v)).map(jako_tekst).unwrap_or_default()
                } else {
                    n
                }
            };
            let wlaczona = !matches!(pole(z, "enabled"), Some(Value::Bool(false))) && a.marka.is_empty();
            let mut m = Map::new();
            m.insert("nazwa".to_owned(), Value::String(nazwa));
            m.insert("kiedy".to_owned(), Value::String(jako_tekst(schedule)));
            m.insert("agent".to_owned(), Value::String(a.name.clone()));
            m.insert("wlaczona".to_owned(), Value::Bool(wlaczona));
            m.insert("dostarczanie".to_owned(), Value::String(String::new()));
            out.push(m);
        }
    }
    Ok(out)
}

/// `fleetlib.sciezki_mapy(tokeny, agent)`.
pub(crate) fn sciezki_mapy(tokeny: &[(String, String)], agent: &str, en: bool) -> Vec<(String, String)> {
    let tok = |k: &str| -> String {
        tokeny
            .iter()
            .find(|(n, _)| n.as_str() == k)
            .map(|(_, v)| v.clone())
            .unwrap_or_default()
    };
    let profil = format!("{}/profiles/{agent}", tok("DATA_DIR").trim_end_matches('/'));
    let nazwa = |pl: &str, ang: &str| if en { ang.to_owned() } else { pl.to_owned() };
    vec![
        (nazwa("dane Jarva", "Jarvo data"), tok("JARVO_DIR")),
        (nazwa("skarbiec", "knowledge base"), tok("KNOWLEDGE_DIR")),
        (nazwa("misje", "missions"), tok("MISSIONS_DIR")),
        (nazwa("robocze", "workspaces"), tok("WORKSPACES_DIR")),
        (nazwa("od właściciela", "from the owner"), tok("INBOX_DIR")),
        (nazwa("mój profil", "my profile"), profil.clone()),
        (
            nazwa("pamięć (MEMORY.md, USER.md)", "memory (MEMORY.md, USER.md)"),
            format!("{profil}/memories"),
        ),
        (nazwa("skrypty", "scripts"), format!("{profil}/scripts")),
    ]
}

/// `fleetlib.rdzen_mapy(fleet, sciezki, agent)`.
pub(crate) fn rdzen_mapy(fleet: &Fleet, sciezki: &[(String, String)], agent: &str, en: bool) -> Wynik<String> {
    let nazwa = if agent.is_empty() {
        fleet.orchestrator()
    } else {
        agent.to_owned()
    };
    let (repo, nakl) = mapa_w_jezyku(fleet, &nazwa, en)?;
    if nazwa != fleet.orchestrator() {
        return Ok(mapa::rdzen(&repo, Some(&nakl), &[], &[], en));
    }
    let cron = zadania_cron_floty(fleet)?;
    Ok(mapa::rdzen(&repo, Some(&nakl), &cron, sciezki, en))
}

/// `fleetlib.tokeny_wlasciciela(fleet)`.
pub fn tokeny_wlasciciela(fleet: &Fleet) -> Vec<(String, String)> {
    wlasciciel_w_jezyku(fleet, false)
}

pub(crate) fn wlasciciel_w_jezyku(fleet: &Fleet, en: bool) -> Vec<(String, String)> {
    let czysty = |v: &Value| -> String {
        jako_tekst(v)
            .split(system::py_isspace)
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(" ")
    };
    let mut w: Map<String, Value> = Map::new();
    let domyslne = if en {
        [("imie", "the owner"), ("marka", ""), ("cel", "his business must grow")]
    } else {
        WLASCICIEL_DOMYSLNIE
    };
    for (k, v) in domyslne {
        w.insert(k.to_owned(), Value::String(v.to_owned()));
    }
    for (k, v) in &fleet.wlasciciel {
        if k == WLASCICIEL_KLUCZ_ODMIANY {
            continue;
        }
        if prawda(v) {
            w.insert(k.clone(), Value::String(czysty(v)));
        }
    }
    let dane_imie = fleet.wlasciciel.get("imie").is_some_and(prawda);
    let podane = fleet
        .wlasciciel
        .get(WLASCICIEL_KLUCZ_ODMIANY)
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let imie = w.get("imie").map(jako_tekst).unwrap_or_default();
    let marka = w.get("marka").map(jako_tekst).unwrap_or_default();
    let cel = w.get("cel").map(jako_tekst).unwrap_or_default();
    let mut out = Vec::new();
    out.push(("WLASCICIEL".to_owned(), imie.clone()));
    for (k, domyslna) in WLASCICIEL_ODMIANA {
        let z_podanego = podane.get(k).filter(|v| prawda(v)).map(czysty).unwrap_or_default();
        let forma = if en {
            imie.clone()
        } else if !z_podanego.is_empty() {
            z_podanego
        } else if dane_imie {
            imie.clone()
        } else {
            domyslna.to_owned()
        };
        out.push((format!("WLASCICIEL_{}", k.to_uppercase()), forma));
    }
    out.push((
        "WLASCICIEL_ROLA".to_owned(),
        if dane_imie {
            if en { ", the owner" } else { ", właściciel" }.to_owned()
        } else {
            String::new()
        },
    ));
    out.push((
        "WLASCICIEL_MARKA".to_owned(),
        if marka.is_empty() {
            String::new()
        } else {
            let etykieta = if en { "brand" } else { "marka" };
            format!(" ({etykieta} {marka})")
        },
    ));
    out.push(("WLASCICIEL_CEL".to_owned(), cel));
    out
}

/// `fleetlib.soul_zrodlo(katalog)`: SOUL.md + ZASADY.md (gdy istnieje).
pub fn soul_zrodlo(katalog: &Path) -> Wynik<String> {
    soul_w_jezyku(katalog, false)
}

pub(crate) fn soul_w_jezyku(katalog: &Path, en: bool) -> Wynik<String> {
    let soul = wersja(zlacz(katalog, "SOUL.md"), en);
    let zasady = wersja(zlacz(katalog, ZASADY_FILE), en);
    let mut tekst = if en || soul.exists() {
        czytaj_tekst(&soul)?
    } else {
        String::new()
    };
    if en || zasady.exists() {
        tekst = format!(
            "{}\n\n{}",
            tekst.trim_end_matches(system::py_isspace),
            czytaj_tekst(&zasady)?.trim_start_matches(system::py_isspace)
        );
    }
    Ok(tekst)
}

/// `fleetlib.wydziel_koniec(soul)`: (SOUL bez zamykającego `<critical>`, ten blok).
pub(crate) fn wydziel_koniec(soul: &str) -> (String, String) {
    let tekst = soul.trim_end_matches(system::py_isspace);
    if !tekst.ends_with("</critical>") || tekst.matches("<critical>").count() < 2 {
        return (soul.to_owned(), String::new());
    }
    let start = tekst.rfind("<critical>").unwrap_or(0);
    (
        format!("{}\n", tekst[..start].trim_end_matches(system::py_isspace)),
        tekst[start..].to_owned(),
    )
}

/// `fleetlib.render_handoff_table(fleet, agent)`.
pub(crate) fn render_handoff_table(fleet: &Fleet, agent: &Agent) -> String {
    let mut rows = vec!["| Sygnał | Właściwy agent |".to_owned(), "|---|---|".to_owned()];
    for a in fleet.aktywni() {
        if a.name == agent.name || a.name == fleet.orchestrator() || a.kind != "specialist" {
            continue;
        }
        let sygnal = if !a.oddaj_gdy.is_empty() {
            a.oddaj_gdy.clone()
        } else {
            a.description.clone()
        };
        rows.push(format!("| {sygnal} | `{}` ({} {}) |", a.name, a.emoji, a.title));
    }
    rows.push(format!(
        "| kilka etapów, kilku agentów, decyzje po drodze | `{}` (misja) |",
        fleet.orchestrator()
    ));
    rows.join("\n")
}

/// `fleetlib.w_repo_albo_nakladce(rel)`: plik w repo albo w nakładce z JARVO_NAKLADKA.
pub fn w_repo_albo_nakladce(app: &Path, env: &Env, rel: &str) -> Wynik<PathBuf> {
    let p = app.join(rel);
    let n = katalog_nakladki(env)?;
    if !p.exists()
        && let Some(n) = n
    {
        let w_n = n.join(rel);
        if w_n.exists() {
            return Ok(w_n);
        }
    }
    Ok(p)
}

/// `fleetlib.sciezka_w_repo(path)`: ścieżka względem repo albo nakładki z `/`.
pub(crate) fn sciezka_w_repo(app: &Path, env: &Env, path: &Path) -> Wynik<String> {
    let pelna = sciezka_resolve(path)?;
    let app_res = sciezka_resolve(app)?;
    if let Some(rel) = util::wzgledna_posix(&pelna, &app_res) {
        return Ok(rel);
    }
    if let Some(n) = katalog_nakladki(env)? {
        let n_res = sciezka_resolve(&n)?;
        if let Some(rel) = util::wzgledna_posix(&pelna, &n_res) {
            return Ok(rel);
        }
    }
    Ok(as_posix(&pelna))
}

/// `jarvo skrypt build: sciezki_floty(fleet, u)`: tokeny ścieżek w kolejności kontraktu E4.
pub(crate) fn sciezki_floty(fleet: &Fleet, u: &UkladBudowy) -> Wynik<Vec<(String, String)>> {
    const KATALOGI: [(&str, &str, &str); 5] = [
        ("JARVO_DIR", "jarvo_dir", "jarvo"),
        ("KNOWLEDGE_DIR", "knowledge_dir", "jarvo/knowledge"),
        ("MISSIONS_DIR", "missions_dir", "jarvo/missions"),
        ("WORKSPACES_DIR", "workspaces_dir", "jarvo/workspaces"),
        ("INBOX_DIR", "inbox_dir", "jarvo/inbox"),
    ];
    let shared = pole(&fleet.raw, "shared").and_then(Value::as_object);
    let mut out = Vec::new();
    out.push(("DATA_DIR".to_owned(), u.dane.clone()));
    for (token, klucz, domyslnie) in KATALOGI {
        let rel = shared
            .and_then(|m| m.get(klucz))
            .filter(|v| prawda(v))
            .map(jako_tekst)
            .unwrap_or_else(|| domyslnie.to_owned());
        let rel = rel.trim().to_owned();
        let czesci: Vec<&str> = rel.split('/').collect();
        let zle = rel.starts_with('/')
            || rel.starts_with('~')
            || RE_DYSK.is_match(&rel)
            || rel.contains('\\')
            || czesci.iter().any(|c| matches!(*c, "" | "." | ".."));
        if zle {
            return wyjscie(format!(
                "fleet.yaml shared.{klucz}: {} ma być ścieżką względną do katalogu danych (np. {domyslnie})",
                system::repr_napisu(&rel),
            ));
        }
        out.push((token.to_owned(), format!("{}/{rel}", u.dane.trim_end_matches('/'))));
    }
    out.push(("REPO_DIR".to_owned(), u.repo.clone()));
    out.push(("BUILD_DIR".to_owned(), u.build.clone()));
    out.push(("TOOLS_DIR".to_owned(), u.narzedzia.clone()));
    out.push(("BIN_DIR".to_owned(), u.bin.clone()));
    out.push(("PY".to_owned(), u.py.clone()));
    Ok(out)
}

/// `jarvo skrypt build: render_tokens(text, tokens)`.
pub(crate) fn render_tokens(tekst: &str, tokeny: &[(String, String)]) -> String {
    let mut out = tekst.to_owned();
    for (k, v) in tokeny {
        out = out.replace(&format!("@@{k}@@"), v);
    }
    out
}

/// `jarvo skrypt build: base_tokens(fleet, agent, runtime_build_dir, env, uklad)`.
pub(crate) fn base_tokens(
    fleet: &Fleet,
    agent: &Agent,
    runtime_build_dir: &str,
    _env: &Env,
    uklad: Option<&UkladBudowy>,
) -> Wynik<Vec<(String, String)>> {
    let domyslny = domyslny_uklad_budowy(fleet, runtime_build_dir);
    let u = uklad.unwrap_or(&domyslny);
    let shared = pole(&fleet.raw, "shared").and_then(Value::as_object);
    let (provider, model) = fleet.model_agenta(agent)?;
    let delegation_model = if fleet.wlasny_aktywny(agent) {
        model.clone()
    } else {
        fleet.model_for(&agent.delegation_tier)?
    };
    let mut out = vec![
        ("PROVIDER".to_owned(), provider),
        ("MODEL".to_owned(), model),
        ("DELEGATION_MODEL".to_owned(), delegation_model),
        ("MODEL_FRONTIER".to_owned(), fleet.model_for("frontier")?),
        ("MODEL_STRONG".to_owned(), fleet.model_for("strong")?),
        ("MODEL_FAST".to_owned(), fleet.model_for("fast")?),
    ];
    let tz = shared
        .and_then(|m| m.get("timezone"))
        .map(jako_tekst)
        .unwrap_or_else(|| "Europe/Warsaw".to_owned());
    out.push(("TIMEZONE".to_owned(), tz));
    out.extend(sciezki_floty(fleet, u)?);
    out.push(("AGENT".to_owned(), agent.name.clone()));
    out.extend(wlasciciel_w_jezyku(fleet, agent.angielski_prompt(u.en)));
    out.push(("ORCHESTRATOR".to_owned(), fleet.orchestrator()));
    for k in [
        "HOME_DELIVER",
        "ROUTINE_DELIVER",
        "AGENT_DELIVER",
        "AGENT_ROUTINE_DELIVER",
    ] {
        out.push((k.to_owned(), "local".to_owned()));
    }
    Ok(out)
}

/// `jarvo skrypt build: domyslny_uklad_budowy(runtime_build_dir)` (bez argumentów CLI).
pub(crate) fn domyslny_uklad_budowy(fleet: &Fleet, runtime_build_dir: &str) -> UkladBudowy {
    let baza = {
        let b = runtime_build_dir.trim_end_matches('/');
        if b.is_empty() { "." } else { b }
    };
    let korzen = baza.rsplit_once('/').map(|(a, _)| a).unwrap_or("");
    let korzen = if korzen.is_empty() { "." } else { korzen };
    let py = std::env::current_exe()
        .map(|p| as_posix(&p))
        .unwrap_or_else(|_| "python3".to_owned());
    UkladBudowy {
        en: false,
        system: system_tego_komputera().to_owned(),
        dane: format!("{korzen}/dane"),
        repo: as_posix(&fleet.app),
        build: runtime_build_dir.to_owned(),
        narzedzia: format!("{korzen}/program/narzedzia-floty"),
        bin: format!("{korzen}/program/bin-floty"),
        py: util::slowo_polecenia(&py),
        dom: String::new(),
        node_modules: format!("{korzen}/program/node-floty/node_modules"),
        chrome: String::new(),
    }
}

/// `system_tego_komputera()`: windows, macos albo linux.
pub(crate) fn system_tego_komputera() -> &'static str {
    if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "macos") {
        "macos"
    } else {
        "linux"
    }
}

/// `jarvo skrypt build: program(u, nazwa)`: program floty w cudzysłowie, z klamrami podwojonymi.
pub(crate) fn program(u: &UkladBudowy, nazwa: &str) -> String {
    let exe = if u.system == "windows" { ".exe" } else { "" };
    let sciezka = format!("{}/{nazwa}{exe}", u.bin);
    format!("\"{}\"", sciezka.replace('{', "{{").replace('}', "}}"))
}

pub(crate) const STT_ARGUMENTY: &str = "{input_path} --output-dir {output_dir} --language {language}";
pub(crate) const PROGRAMY_FLOTY: [&str; 2] = ["jarvo-tts", "jarvo-stt"];

/// `jarvo skrypt build: polecenie_stt(u)`.
pub(crate) fn polecenie_stt(u: &UkladBudowy) -> String {
    format!("{} {STT_ARGUMENTY}", program(u, "jarvo-stt"))
}

/// `jarvo skrypt build: polecenie_programu(polecenie, u)`.
pub(crate) fn polecenie_programu(polecenie: &str, u: &UkladBudowy) -> String {
    let (pierwsze, reszta) = polecenie.trim().split_once(' ').unwrap_or((polecenie.trim(), ""));
    if !PROGRAMY_FLOTY.contains(&pierwsze) {
        return polecenie.to_owned();
    }
    format!("{} {reszta}", program(u, pierwsze)).trim_end().to_owned()
}

/// `jarvo skrypt build: pisownie(sciezka, u)`.
pub(crate) fn pisownie(sciezka: &str, u: &UkladBudowy) -> Vec<String> {
    let mut out = vec![sciezka.to_owned()];
    if u.system == "windows" {
        out.push(sciezka.replace('/', "\\"));
        let re = Regex::new(r"^([A-Za-z]):/(.*)$").expect("wzorzec ścieżki Windows");
        if let Some(m) = re.captures(sciezka) {
            let litera = m[1].to_lowercase();
            out.push(format!("/{litera}/{}", &m[2]));
        }
    }
    let pod = |s: &str, baza: &str| -> bool {
        let (s, b) = if u.system == "windows" || u.system == "macos" {
            (s.to_lowercase(), baza.to_lowercase())
        } else {
            (s.to_owned(), baza.to_owned())
        };
        s == b || s.starts_with(&format!("{}/", b.trim_end_matches('/')))
    };
    for (baza, zamiennik) in [(&u.dom, "~"), (&u.dane, "$HERMES_HOME"), (&u.dane, "${HERMES_HOME}")] {
        if !baza.is_empty() && pod(sciezka, baza) {
            let b = baza.trim_end_matches('/');
            let ile = b.chars().count();
            let reszta: String = sciezka.chars().skip(ile).collect();
            out.push(format!("{zamiennik}{reszta}"));
        }
    }
    let mut wynik = Vec::new();
    for x in out {
        if !wynik.contains(&x) {
            wynik.push(x);
        }
    }
    wynik
}

fn glob_liter(tekst: &str) -> String {
    let mut out = String::new();
    for c in tekst.chars() {
        if matches!(c, '[' | '*' | '?') {
            out.push('[');
            out.push(c);
            out.push(']');
        } else {
            out.push(c);
        }
    }
    out
}

/// `jarvo skrypt build: zakazy(deny, fleet, u)`: approvals.deny w układzie.
pub(crate) fn zakazy(deny: &[String], fleet: &Fleet, u: &UkladBudowy) -> Wynik<Vec<String>> {
    let tokeny = sciezki_floty(fleet, u)?;
    let re_token = Regex::new(r"@@(DATA_DIR|JARVO_DIR|KNOWLEDGE_DIR|MISSIONS_DIR|WORKSPACES_DIR|INBOX_DIR)@@")
        .expect("wzorzec tokenu zakazu");
    let mut out: Vec<String> = Vec::new();
    for d in deny {
        let Some(m) = re_token.captures(d) else {
            out.push(d.clone());
            continue;
        };
        let start = m.get(0).map(|x| x.start()).unwrap_or(0);
        let koniec = m.get(0).map(|x| x.end()).unwrap_or(0);
        let token = m[1].to_owned();
        let mut przed = d[..start].to_owned();
        let po = render_tokens(&d[koniec..], &tokeny);
        if przed.ends_with(' ') {
            przed.push('*');
        }
        let wartosc = tokeny
            .iter()
            .find(|(k, _)| k == &token)
            .map(|(_, v)| v.clone())
            .unwrap_or_default();
        for s in pisownie(&wartosc, u) {
            let g = format!("{przed}{}", glob_liter(&s));
            if po.is_empty() || po == "/" {
                out.push(g.clone());
                out.push(format!("{g}[/\\\"']"));
                out.push(format!("{g}[/\\][\"']"));
            } else {
                out.push(format!(
                    "{g}{}",
                    if s.contains('\\') {
                        po.replace('/', "\\")
                    } else {
                        po.clone()
                    }
                ));
            }
        }
    }
    if u.windows() {
        const USUWANIE: [&str; 8] = [
            "Remove-Item",
            "rmdir /s",
            "rd /s",
            "del /s",
            "erase /s",
            "rmdir -*r",
            "rd -*r",
            "del -*r",
        ];
        for s in pisownie(&u.dane, u) {
            for polecenie in USUWANIE {
                out.push(format!("*{polecenie}*{}*", glob_liter(&s)));
            }
        }
    }
    let mut wynik = Vec::new();
    for x in out {
        if !wynik.contains(&x) {
            wynik.push(x);
        }
    }
    Ok(wynik)
}

/// `jarvo skrypt build: ustaw_glos(cfg, u)`.
pub(crate) fn ustaw_glos(cfg: &mut Map<String, Value>, u: &UkladBudowy) {
    if let Some(Value::Object(tts)) = cfg.get_mut("tts")
        && let Some(Value::Object(providers)) = tts.get_mut("providers")
    {
        for dostawca in providers.values_mut() {
            if let Value::Object(m) = dostawca
                && let Some(Value::String(cmd)) = m.get("command")
            {
                let nowe = polecenie_programu(cmd, u);
                m.insert("command".to_owned(), Value::String(nowe));
            }
        }
    }
}

/// `jarvo skrypt build: ustaw_bezpieczenstwo(cfg)`.
pub(crate) fn ustaw_bezpieczenstwo(cfg: &mut Map<String, Value>) {
    fn sekcja<'a>(cfg: &'a mut Map<String, Value>, klucz: &str) -> &'a mut Map<String, Value> {
        if !matches!(cfg.get(klucz), Some(Value::Object(_))) {
            cfg.insert(klucz.to_owned(), Value::Object(Map::new()));
        }
        cfg.get_mut(klucz).and_then(Value::as_object_mut).unwrap()
    }
    let sec = sekcja(cfg, "security");
    sec.insert("tirith_enabled".to_owned(), Value::Bool(false));
    sec.insert("allow_lazy_installs".to_owned(), Value::Bool(false));
    let auth = sekcja(cfg, "auth");
    auth.insert("adopt_external_logins".to_owned(), Value::Bool(false));
    let term = sekcja(cfg, "terminal");
    term.insert("home_mode".to_owned(), Value::String("profile".to_owned()));
    term.insert("auto_source_bashrc".to_owned(), Value::Bool(false));
}

/// `jarvo skrypt build: ustaw_mcp(cfg, u)`.
pub(crate) fn ustaw_mcp(cfg: &mut Map<String, Value>, u: &UkladBudowy) {
    let Some(Value::Object(serwery)) = cfg.get_mut("mcp_servers") else {
        return;
    };
    for serwer in serwery.values_mut() {
        let Some(map) = serwer.as_object_mut() else {
            continue;
        };
        let polecenie = map.get("command").map(jako_tekst).unwrap_or_default();
        let skrypt = match polecenie.as_str() {
            "inspo-mcp" => "inspo-mcp/inspo-mcp.mjs",
            _ => continue,
        };
        map.insert("command".to_owned(), Value::String("node".to_owned()));
        let mut args = vec![Value::String(format!(
            "{}/{}",
            u.node_modules.trim_end_matches('/'),
            skrypt
        ))];
        if let Some(Value::Array(stare)) = map.get("args") {
            args.extend(stare.iter().cloned());
        }
        map.insert("args".to_owned(), Value::Array(args));
        let mut env = match map.get("env") {
            Some(Value::Object(m)) => m.clone(),
            _ => Map::new(),
        };
        let usun = env
            .get("NODE_EXTRA_CA_CERTS")
            .map(jako_tekst)
            .is_some_and(|x| x.starts_with("/etc/"));
        if usun {
            env.remove("NODE_EXTRA_CA_CERTS");
            env.insert("NODE_USE_SYSTEM_CA".to_owned(), Value::String("1".to_owned()));
        }
        if !env.is_empty() {
            map.insert("env".to_owned(), Value::Object(env));
        }
    }
}

/// `jarvo skrypt build: ustaw_natywnie(cfg, fleet, u, czat, agent)`.
pub(crate) fn ustaw_natywnie(cfg: &mut Map<String, Value>, _fleet: &Fleet, u: &UkladBudowy, czat: bool, agent: &str) {
    if let Some(Value::Object(browser)) = cfg.get_mut("browser") {
        browser.remove("backend");
        if browser.get("engine").map(jako_tekst).as_deref() == Some("lightpanda") {
            browser.insert("engine".to_owned(), Value::String("auto".to_owned()));
        }
        if !u.chrome.is_empty() {
            browser.insert("executable_path".to_owned(), Value::String(u.chrome.clone()));
        }
        let dir = if agent.is_empty() {
            "przegladarka/profil".to_owned()
        } else {
            format!("{}/profiles/{agent}/przegladarka/profil", u.dane.trim_end_matches('/'))
        };
        browser.insert("user_data_dir".to_owned(), Value::String(dir));
    }
    ustaw_mcp(cfg, u);
    ustaw_glos(cfg, u);
    if !matches!(cfg.get("approvals"), Some(Value::Object(_))) {
        cfg.insert("approvals".to_owned(), Value::Object(Map::new()));
    }
    if czat && let Some(Value::Object(appr)) = cfg.get_mut("approvals") {
        appr.insert("mode".to_owned(), Value::String("manual".to_owned()));
    }
    ustaw_bezpieczenstwo(cfg);
}

/// Pomocnicze: `Uklad` z rdzenia z otoczenia (do domyślnego `--dane`).
pub(crate) fn uklad_rdzenia(env: &Env) -> Result<jarvo_fundament::sciezki::Uklad, Blad> {
    let mut mapa: HashMap<String, std::ffi::OsString> = HashMap::new();
    for (k, v) in env.pary() {
        mapa.insert(k.clone(), std::ffi::OsString::from(v));
    }
    jarvo_fundament::sciezki::uklad(&mapa)
}

/// Pomocnicze: `fleetlib.load_yaml`.
pub fn load_yaml(p: &Path) -> Wynik<Value> {
    wczytaj_yaml(p)
}

/// Pomocnicze: `fleetlib.parsuj_yaml`.
pub fn parsuj_yaml_tekst(tekst: &str) -> Wynik<Value> {
    parsuj_yaml(tekst)
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn dostawca_nakladki_jest_pierwszym_zapasem_i_dziala_tylko_z_plikiem_klucza() {
        let t = std::env::temp_dir().join(format!("jarvo-naklad-{}", std::process::id()));
        let (app, nakl, konfig) = (t.join("app"), t.join("nakl"), t.join("konfig"));
        for k in [&app, &nakl, &konfig.join("a")] {
            std::fs::create_dir_all(k).unwrap();
        }
        std::fs::write(
            app.join("fleet.yaml"),
            "agents: []\nmodels:\n  dostawcy:\n    publiczny: {api: 'https://p', key_env: P, plik_klucza: p.env, zapasowy: mp}\n",
        )
        .unwrap();
        std::fs::write(
            nakl.join("fleet.yaml"),
            "agents: []\ndostawcy:\n  wlasny: {api: 'https://w', key_env: W, plik_klucza: a/w.env, zapasowy: mw}\n",
        )
        .unwrap();
        let mut fleet = load_fleet(&app, &Env::default(), Some(Some(&nakl)), Some(None), &mut |_| Ok(())).unwrap();
        let nazwy: Vec<String> = fleet.dostawcy().into_iter().map(|(n, _)| n).collect();
        assert_eq!(nazwy, ["wlasny", "publiczny"]);
        std::fs::write(konfig.join("p.env"), "").unwrap();
        assert_eq!(fleet.ustaw_dostepnych(Some(&konfig)).len(), 1);
        std::fs::write(konfig.join("a/w.env"), "").unwrap();
        fleet.ustaw_dostepnych(Some(&konfig));
        assert_eq!(
            fleet.providers_hermesa().keys().collect::<Vec<_>>(),
            ["wlasny", "publiczny"]
        );
        std::fs::remove_dir_all(&t).unwrap();
    }
}
