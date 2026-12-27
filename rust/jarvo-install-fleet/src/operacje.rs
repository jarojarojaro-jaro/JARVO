//! Pomocnicze kroki instalacji floty: scalanie configu hosta i sekretów, model wybrany w panelu, włączanie
//! wtyczki, ustawienia profili i motywy „Fosfor”.

use jarvo_build::fleet::{NAGLOWEK_KALIBRACJI_EN, calibration_section, model_family};
use jarvo_build::util::Wynik;
use std::fs;
use std::path::Path;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

use crate::yaml;

fn blad_wartosci(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst.into())
}

fn json_rowne(a: &Value, b: &Value) -> bool {
    dumps(a, true, true, None) == dumps(b, true, true, None)
}

fn lista_str(v: Option<&Value>) -> Vec<String> {
    match v {
        None | Some(Value::Null) => Vec::new(),
        Some(Value::Array(a)) => a.iter().map(tekst_pythona).collect(),
        Some(Value::String(s)) => s.chars().map(|c| c.to_string()).collect(),
        Some(Value::Object(m)) => m.keys().cloned().collect(),
        Some(Value::Bool(_)) | Some(Value::Number(_)) => Vec::new(),
    }
}

/// Włączone i wyłączone wtyczki z `config.yaml` (`plugins.enabled`, `plugins.disabled`).
pub(crate) fn wlaczone(config: &Path) -> Result<(Vec<String>, Vec<String>), Blad> {
    let mapa = yaml::wczytaj_mape(config)?;
    let lista = |klucz: &str| lista_str(mapa.get("plugins").and_then(|w| w.get(klucz)));
    Ok((lista("enabled"), lista("disabled")))
}

fn wezel_mut<'a>(mapa: &'a mut Map<String, Value>, sciezka: &[&str]) -> &'a mut Map<String, Value> {
    if sciezka.is_empty() {
        return mapa;
    }
    let czesc = sciezka[0];
    if !matches!(mapa.get(czesc), Some(Value::Object(_))) {
        mapa.insert(czesc.to_owned(), Value::Object(Map::new()));
    }
    let dziecko = mapa
        .get_mut(czesc)
        .and_then(Value::as_object_mut)
        .expect("obiekt po wstawieniu");
    wezel_mut(dziecko, &sciezka[1..])
}

/// `ustaw_klucze`: wpisuje klucze ze ścieżkami z kropkami do configu; `+`/`-` na końcu dopisuje/usuwa wpisy listy
/// według `provider`. Zwraca `true`, gdy coś się zmieniło.
pub(crate) fn ustaw_klucze(cfg: &mut Map<String, Value>, klucze: &Map<String, Value>) -> bool {
    let mut pary: Vec<(&String, &Value)> = klucze.iter().collect();
    pary.sort_by(|a, b| a.0.cmp(b.0));
    let mut zmiana = false;
    for (klucz, wartosc) in pary {
        let czesci: Vec<&str> = klucz.split('.').collect();
        if czesci.is_empty() {
            continue;
        }
        let (sciezka, ostatni) = czesci.split_at(czesci.len() - 1);
        let mut ostatni = ostatni[0].to_owned();
        let wezel = wezel_mut(cfg, sciezka);
        let nowa = if ostatni.ends_with('+') || ostatni.ends_with('-') {
            let usun = ostatni.ends_with('-');
            ostatni.pop();
            let stara: Vec<Value> = match wezel.get(&ostatni) {
                Some(Value::Array(a)) => a.clone(),
                Some(Value::Object(m)) => m.keys().cloned().map(Value::String).collect(),
                Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
                Some(Value::Null) | None => Vec::new(),
                Some(inne) => vec![inne.clone()],
            };
            let kogo: Vec<Value> = if usun {
                match wartosc {
                    Value::Array(a) => a.clone(),
                    Value::String(s) => vec![Value::String(s.clone())],
                    _ => Vec::new(),
                }
            } else {
                match wartosc {
                    Value::Array(a) => a
                        .iter()
                        .filter_map(Value::as_object)
                        .map(|m| m.get("provider").cloned().unwrap_or(Value::Null))
                        .collect(),
                    _ => Vec::new(),
                }
            };
            let mut wynik: Vec<Value> = stara
                .iter()
                .filter(|e| {
                    !(e.as_object().is_some_and(|m| {
                        let provider = m.get("provider").cloned().unwrap_or(Value::Null);
                        kogo.contains(&provider)
                    }))
                })
                .cloned()
                .collect();
            if !usun && let Value::Array(a) = wartosc {
                wynik.extend(a.iter().cloned());
            }
            if wynik.is_empty() && stara.is_empty() {
                continue;
            }
            Value::Array(wynik)
        } else {
            wartosc.clone()
        };
        let obecna = wezel.get(&ostatni).cloned().unwrap_or(Value::Null);
        if !json_rowne(&obecna, &nowa) {
            wezel.insert(ostatni, nowa);
            zmiana = true;
        }
    }
    zmiana
}

fn deep_merge(dst: &mut Map<String, Value>, src: &Map<String, Value>) {
    for (k, v) in src {
        if let Value::Object(src_m) = v
            && let Some(Value::Object(dst_m)) = dst.get_mut(k)
        {
            deep_merge(dst_m, src_m);
            continue;
        }
        dst.insert(k.clone(), v.clone());
    }
}

/// `jarvo skrypt merge_host_config`: scalenie configu hosta z buildu z istniejącym; zwraca linie wyjścia.
pub fn merge_host_config(fleet_path: &Path, target_path: &Path, force_model: bool) -> Result<Vec<String>, Blad> {
    let fleet_val = yaml::wczytaj_plik(fleet_path)?;
    let fleet = match fleet_val {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        _ => return Err(blad_wartosci("config floty nie jest mapą YAML")),
    };
    let target_val = yaml::wczytaj_plik(target_path)?;
    let mut target = match target_val {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        _ => return Err(blad_wartosci("config hosta nie jest mapą YAML")),
    };
    for key in ["platform_toolsets", "timezone"] {
        if let Some(v) = fleet.get(key) {
            target.insert(key.to_owned(), v.clone());
        }
    }
    for key in ["gateway", "kanban", "approvals", "memory", "stt", "tts", "display"] {
        if let Some(v) = fleet.get(key) {
            if !matches!(target.get(key), Some(Value::Object(_))) {
                target.insert(key.to_owned(), Value::Object(Map::new()));
            }
            if let Value::Object(fleet_m) = v {
                if let Some(Value::Object(target_m)) = target.get_mut(key) {
                    deep_merge(target_m, fleet_m);
                }
                if key == "gateway" {
                    let trasy = fleet_m
                        .get("profile_routes")
                        .cloned()
                        .unwrap_or(Value::Array(Vec::new()));
                    if let Some(Value::Object(gw)) = target.get_mut("gateway") {
                        gw.insert("profile_routes".to_owned(), trasy);
                    }
                }
            }
        }
    }
    if let Some(Value::Object(platforms)) = fleet.get("platforms")
        && let Some(Value::Object(telegram)) = platforms.get("telegram")
    {
        if !matches!(target.get("platforms"), Some(Value::Object(_))) {
            target.insert("platforms".to_owned(), Value::Object(Map::new()));
        }
        if let Some(Value::Object(target_platforms)) = target.get_mut("platforms") {
            if !matches!(target_platforms.get("telegram"), Some(Value::Object(_))) {
                target_platforms.insert("telegram".to_owned(), Value::Object(Map::new()));
            }
            if let Some(Value::Object(target_telegram)) = target_platforms.get_mut("telegram") {
                deep_merge(target_telegram, telegram);
            }
        }
    }
    if let Some(Value::Object(fleet_plugins)) = fleet.get("plugins") {
        for klucz in ["stream_reasoning_deltas", "load_timeout_seconds"] {
            if let Some(v) = fleet_plugins.get(klucz) {
                if !matches!(target.get("plugins"), Some(Value::Object(_))) {
                    target.insert("plugins".to_owned(), Value::Object(Map::new()));
                }
                if let Some(Value::Object(target_plugins)) = target.get_mut("plugins") {
                    target_plugins.insert(klucz.to_owned(), v.clone());
                }
            }
        }
    }
    let marker = target_path
        .parent()
        .unwrap_or_else(|| Path::new(""))
        .join(".jarvo-host-model.json");
    let last: Option<Value> = fs::read_to_string(&marker)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .filter(|v| !v.is_null());
    let current = target.get("model").cloned();
    let untouched = last.as_ref().is_some_and(|last| {
        current
            .as_ref()
            .is_some_and(|c| matches!(c, Value::Object(_)) && json_rowne(c, last))
    });
    if let Some(v) = fleet.get("model") {
        let puste = current.as_ref().is_none_or(|c| !prawdziwa(c));
        if force_model || puste || untouched {
            target.insert("model".to_owned(), v.clone());
        }
    }
    yaml::zapisz_lf(target_path, &Value::Object(target.clone()))?;
    let fleet_model = fleet
        .get("model")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    if let Some(target_model) = target.get("model").and_then(Value::as_object)
        && json_rowne(&Value::Object(target_model.clone()), &Value::Object(fleet_model))
    {
        let tekst = dumps(&Value::Object(target_model.clone()), true, false, None);
        fs::write(&marker, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &marker))?;
    }
    let routes = target
        .get("gateway")
        .and_then(Value::as_object)
        .and_then(|g| g.get("profile_routes"));
    let ile = match routes {
        Some(Value::Array(a)) => a.len(),
        Some(Value::String(s)) => s.chars().count(),
        Some(Value::Object(m)) => m.len(),
        _ => 0,
    };
    Ok(vec![format!("config hosta: {} (tras: {ile})", target_path.display())])
}

// ------------------------------------------------------------------------------------------------ config_profilu

const MARK: &str = ".jarvo-fleet-model.json";

fn recalibrate_soul(soul: &str, model_id: &str, app: &Path) -> Wynik<Option<String>> {
    let wzor = Regex::new(r"(?s)<!-- Jarvo:CALIBRATION (orkiestrator|wykonawca) -->.*?<!-- /JARVO:CALIBRATION -->")
        .expect("CALIBRATION_RE");
    let Some(m) = wzor.find(soul) else {
        return Ok(None);
    };
    let orkiestrator = wzor
        .captures(soul)
        .and_then(|c| c.get(1))
        .is_some_and(|x| x.as_str() == "orkiestrator");
    // Przywrócenie modelu nie zmienia języka już zbudowanego profilu. Może to być
    // agent prywatny albo pierwsza instalacja bez zapisanego jeszcze USER.md.
    let en = m
        .as_str()
        .lines()
        .nth(1)
        .is_some_and(|l| l.starts_with(NAGLOWEK_KALIBRACJI_EN));
    let nowa = calibration_section(app, model_id, orkiestrator, en)?;
    Ok(Some(format!("{}{}{}", &soul[..m.start()], nowa, &soul[m.end()..])))
}

fn model_of(cfg: &Map<String, Value>) -> Option<Value> {
    let model = cfg.get("model")?.as_object()?;
    let mut out = Map::new();
    for k in ["provider", "default"] {
        if let Some(v) = model.get(k) {
            out.insert(k.to_owned(), v.clone());
        }
    }
    Some(Value::Object(out))
}

fn wczytaj_json_opt(p: &Path) -> Option<Value> {
    let tekst = fs::read_to_string(p).ok()?;
    serde_json::from_str::<Value>(&tekst).ok().filter(|v| !v.is_null())
}

fn recalibrate(prof: &Path, model_id: Option<&str>, app: &Path, linie: &mut Vec<String>) {
    let Some(model_id) = model_id.filter(|m| !m.is_empty()) else {
        return;
    };
    let soul_path = prof.join("SOUL.md");
    if !soul_path.exists() {
        return;
    }
    let wynik = (|| -> Wynik<Option<String>> {
        let soul = przenosne::czytaj_tekst(&soul_path, Kodowanie::Utf8, 10)?;
        recalibrate_soul(&soul, model_id, app)
    })();
    match wynik {
        Ok(Some(nowy)) => {
            if let Err(e) = fs::write(&soul_path, nowy.as_bytes()) {
                linie.push(format!("  ! kalibracja SOUL pominięta: {e}"));
                return;
            }
            linie.push(format!(
                "  kalibracja SOUL pod {model_id}: {}",
                model_family(Some(model_id))
            ));
        }
        Ok(None) => {}
        Err(e) => linie.push(format!("  ! kalibracja SOUL pominięta: {}", e.tekst())),
    }
}

/// Ścieżki zgód właściciela w configu, te same, które Hermes przenosi przy `profile update --force-config`.
fn sciezki_zgod(cfg: &Map<String, Value>) -> Vec<Vec<String>> {
    let mut out: Vec<Vec<String>> = ["hooks_auto_accept", "HERMES_ACCEPT_HOOKS", "command_allowlist"]
        .map(|k| vec![k.to_owned()])
        .to_vec();
    let wtyczki = cfg
        .get("plugins")
        .and_then(|p| p.get("entries"))
        .and_then(Value::as_object);
    for (id, wpis) in wtyczki.into_iter().flatten() {
        let baza = ["plugins", "entries", id].map(str::to_owned).to_vec();
        for (sekcja, mapa) in [(None, Some(wpis)), (Some("llm"), wpis.get("llm"))] {
            for k in mapa.and_then(Value::as_object).into_iter().flat_map(Map::keys) {
                let zapis = sekcja.is_none() && ["granted_capabilities", "capabilities_consent"].contains(&k.as_str());
                if zapis || k.starts_with("allow_") {
                    let mut sciezka = baza.clone();
                    sciezka.extend(sekcja.map(str::to_owned));
                    sciezka.push(k.clone());
                    out.push(sciezka);
                }
            }
        }
    }
    out
}

/// Zgody w nowym configu są dokładnie takie, jak w obecnym: bez obecnej zgody nie ma jej też w nowym.
fn przenies_zgody(obecny: &Map<String, Value>, nowy: &mut Map<String, Value>) {
    let mut sciezki = sciezki_zgod(obecny);
    sciezki.extend(sciezki_zgod(nowy));
    for sciezka in sciezki {
        let czesci: Vec<&str> = sciezka.iter().map(String::as_str).collect();
        let (ostatni, rodzice) = czesci.split_last().expect("ścieżka zgody");
        let rodzic = |cfg: &Map<String, Value>| {
            rodzice
                .iter()
                .try_fold(cfg.clone(), |m, k| m.get(*k).and_then(Value::as_object).cloned())
        };
        if let Some(zgoda) = rodzic(obecny).and_then(|m| m.get(*ostatni).cloned()) {
            wezel_mut(nowy, rodzice).insert((*ostatni).to_owned(), zgoda);
        } else if rodzic(nowy).is_some_and(|m| m.contains_key(*ostatni)) {
            wezel_mut(nowy, rodzice).shift_remove(*ostatni);
        }
    }
}

/// Zamek pliku `config.yaml`, ten sam, który bierze Hermes przy każdym zapisie configu (`config.yaml.lock`).
pub(crate) fn zamek_configu(config: &Path) -> Result<przenosne::Blokada, Blad> {
    przenosne::Zamek::new(&config.with_file_name("config.yaml.lock"), true).zajmij(&mut || Ok(()))
}

/// Config profilu z nowej budowy floty (`zrodlo`), ze zgodami właściciela i z modelem, który wybrał poza flotą:
/// wtedy zostaje cała sekcja `model`, bo adres i klucz własnego dostawcy (`base_url`, `api_key`) należą do wyboru.
/// Obecny config czytamy i podmieniamy pod jednym zamkiem, więc zapis w trakcie wdrożenia nie ginie.
pub fn config_profilu(zrodlo: &Path, prof: &Path, app: &Path) -> Result<Vec<String>, Blad> {
    let mut linie: Vec<String> = Vec::new();
    let Some(Value::Object(mut nowy)) = yaml::wczytaj_plik(zrodlo)? else {
        return Ok(linie);
    };
    let cel = prof.join("config.yaml");
    let model_floty = model_of(&nowy);
    let ostatni_floty = wczytaj_json_opt(&prof.join(MARK));
    let mut wybrany = None;
    let blokada = zamek_configu(&cel)?;
    let obecny = yaml::wczytaj_mape(&cel)?;
    przenies_zgody(&obecny, &mut nowy);
    if let (Some(model), Some(ostatni)) = (model_of(&obecny).filter(prawdziwa), ostatni_floty)
        && !json_rowne(&model, &ostatni)
        && !model_floty.as_ref().is_some_and(|m| json_rowne(&model, m))
    {
        nowy.insert("model".to_owned(), obecny["model"].clone());
        wybrany = Some(model);
    }
    yaml::zapisz_lf(&cel, &Value::Object(nowy))?;
    blokada.zwolnij()?;
    if let Some(model) = wybrany {
        let pole = |k: &str| model.get(k).map(tekst_pythona);
        let opis = |k: &str| pole(k).unwrap_or_else(|| "None".to_owned());
        linie.push(format!(
            "  model wybrany w panelu zostaje: {} / {}",
            opis("provider"),
            opis("default")
        ));
        recalibrate(prof, pole("default").as_deref(), app, &mut linie);
    }
    if let Some(m) = model_floty {
        let znacznik = prof.join(MARK);
        fs::write(&znacznik, dumps(&m, true, false, None)).map_err(|e| Blad::systemu(e, &znacznik))?;
    }
    Ok(linie)
}

// ------------------------------------------------------------------------------------------------ enable_plugin

/// `jarvo skrypt enable_plugin`: dopisuje wtyczkę do `plugins.enabled` i usuwa z `plugins.disabled`.
pub fn enable_plugin(config: &Path, name: &str) -> Result<Vec<String>, Blad> {
    let val = yaml::wczytaj_plik(config)?;
    let mut cfg = match val {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        _ => return Err(blad_wartosci("config nie jest mapą YAML")),
    };
    if !matches!(cfg.get("plugins"), Some(Value::Object(_))) {
        cfg.insert("plugins".to_owned(), Value::Object(Map::new()));
    }
    if let Some(Value::Object(plugins)) = cfg.get_mut("plugins") {
        let mut enabled = lista_str(plugins.get("enabled"));
        if !enabled.iter().any(|x| x == name) {
            enabled.push(name.to_owned());
        }
        plugins.insert(
            "enabled".to_owned(),
            Value::Array(enabled.into_iter().map(Value::String).collect()),
        );
        if plugins.get("disabled").is_some_and(prawdziwa) {
            let disabled: Vec<Value> = match plugins.get("disabled") {
                Some(Value::Array(a)) => a.iter().filter(|p| p.as_str() != Some(name)).cloned().collect(),
                Some(Value::String(s)) => s
                    .chars()
                    .filter(|c| c.to_string() != name)
                    .map(|c| Value::String(c.to_string()))
                    .collect(),
                Some(Value::Object(m)) => m
                    .keys()
                    .filter(|k| k.as_str() != name)
                    .map(|k| Value::String(k.clone()))
                    .collect(),
                _ => Vec::new(),
            };
            plugins.insert("disabled".to_owned(), Value::Array(disabled));
        }
    }
    yaml::zapisz_lf(config, &Value::Object(cfg))?;
    Ok(vec![format!("plugin {name}: włączony w {}", config.display())])
}

// ------------------------------------------------------------------------------------------------ motywy

const FONT_URL: &str = "/dashboard-plugins/jarvo-hq/dist/fonts/fosfor.css";

fn rgb(hex_color: &str) -> Result<(i64, i64, i64), Blad> {
    let mut h = system::py_strip(hex_color).trim_start_matches('#').to_owned();
    if h.chars().count() == 3 {
        h = h.chars().flat_map(|c| [c, c]).collect();
    }
    if h.chars().count() != 6 {
        return Err(blad_wartosci(format!(
            "zły kolor: {} (oczekiwany #rrggbb)",
            system::repr_napisu(hex_color)
        )));
    }
    let znaki: Vec<char> = h.chars().collect();
    let mut out = [0i64; 3];
    for (i, slot) in out.iter_mut().enumerate() {
        let para: String = znaki[i * 2..i * 2 + 2].iter().collect();
        *slot = i64::from_str_radix(&para, 16).map_err(|_| {
            blad_wartosci(format!(
                "invalid literal for int() with base 16: {}",
                system::repr_napisu(&para)
            ))
        })?;
    }
    Ok((out[0], out[1], out[2]))
}

fn shade(c: (i64, i64, i64), k: f64) -> String {
    let mut out = String::from("#");
    for v in [c.0, c.1, c.2] {
        let x = (v as f64 * k).round_ties_even() as i64;
        out.push_str(&format!("{x:02x}"));
    }
    out
}

fn extra_str<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Option<&'a str> {
    mapa.get(klucz).and_then(Value::as_str).filter(|s| !s.is_empty())
}

fn tokens(color: &str, extra: &Map<String, Value>) -> Result<Vec<(&'static str, String)>, Blad> {
    let c = rgb(color)?;
    let frame = extra_str(extra, "frame").map(rgb).transpose()?;
    let bg = extra_str(extra, "bg")
        .map(str::to_owned)
        .unwrap_or_else(|| shade(c, 0.05));
    let b = rgb(&bg)?;
    let fos = shade(c, 1.0);
    let fos_mid = extra_str(extra, "muted")
        .map(str::to_owned)
        .unwrap_or_else(|| shade(c, 0.82));
    let fos_lo = extra_str(extra, "line")
        .map(str::to_owned)
        .unwrap_or_else(|| shade(c, 0.45));
    let fos_bg = shade(b, 1.0);
    let fos_bg2 = if extra_str(extra, "bg").is_some() {
        let mut s = String::from("#");
        for v in [b.0, b.1, b.2] {
            s.push_str(&format!("{:02x}", (v + 7).min(255)));
        }
        s
    } else {
        shade(c, 0.08)
    };
    let fos_glow = format!(
        "rgba({}, {}, {}, {})",
        c.0,
        c.1,
        c.2,
        if frame.is_some() { "0.18" } else { "0.45" }
    );
    let fill = extra_str(extra, "fill").map(rgb).transpose()?.unwrap_or(c);
    let fos_line = match frame {
        Some(f) => shade(f, 1.0),
        None => fos_mid.clone(),
    };
    let fos_fill = shade(fill, 1.0);
    let fos_fill_ink = if extra_str(extra, "fill").is_some() {
        fos.clone()
    } else {
        fos_bg.clone()
    };
    let fos_neon = match frame {
        Some(f) => format!("rgba({}, {}, {}, 0.55)", f.0, f.1, f.2),
        None => "transparent".to_owned(),
    };
    Ok(vec![
        ("fos", fos),
        ("fos-mid", fos_mid),
        ("fos-lo", fos_lo),
        ("fos-bg", fos_bg),
        ("fos-bg2", fos_bg2),
        ("fos-glow", fos_glow),
        ("fos-line", fos_line),
        ("fos-fill", fos_fill),
        ("fos-fill-ink", fos_fill_ink),
        ("fos-neon", fos_neon),
    ])
}

fn token<'a>(lista: &'a [(&'static str, String)], klucz: &str) -> &'a str {
    lista
        .iter()
        .find(|(k, _)| *k == klucz)
        .map(|(_, v)| v.as_str())
        .unwrap_or("")
}

fn icon_svg(rows: &[String]) -> String {
    let w = rows.iter().map(|r| r.chars().count()).max().unwrap_or(0);
    let h = rows.len();
    let mut d = String::new();
    for (y, row) in rows.iter().enumerate() {
        let znaki: Vec<char> = row.chars().collect();
        let mut x = 0usize;
        while x < znaki.len() {
            if znaki[x] == '#' {
                let start = x;
                while x < znaki.len() && znaki[x] == '#' {
                    x += 1;
                }
                let dl = x - start;
                d.push_str(&format!("M{start} {y}h{dl}v1h-{dl}z"));
            } else {
                x += 1;
            }
        }
    }
    format!(
        "<svg xmlns='http://www.w3.org/2000/svg' viewBox='0 0 {w} {h}' shape-rendering='crispEdges'><path d='{d}'/></svg>"
    )
}

fn icons_css(text: &str) -> String {
    let mut icons: Map<String, Value> = Map::new();
    let mut klucz: Option<String> = None;
    for line in text.split('\n') {
        let line = line.strip_suffix('\r').unwrap_or(line);
        if line.starts_with('#') && !line.trim().chars().all(|c| c == '#' || c == '.') {
            continue;
        }
        if let Some(reszta) = line.strip_prefix("= ") {
            let k = reszta.trim().to_owned();
            icons.insert(k.clone(), Value::Array(Vec::new()));
            klucz = Some(k);
        } else if let Some(k) = &klucz
            && !line.trim().is_empty()
            && let Some(Value::Array(a)) = icons.get_mut(k)
        {
            a.push(Value::String(line.trim().to_owned()));
        }
    }
    let mut out: Vec<String> = Vec::new();
    for (href, rows_val) in &icons {
        let rows: Vec<String> = match rows_val {
            Value::Array(a) => a.iter().filter_map(|v| v.as_str().map(str::to_owned)).collect(),
            _ => Vec::new(),
        };
        let svg = icon_svg(&rows).replace('<', "%3C").replace('>', "%3E");
        let url = format!("url(\"data:image/svg+xml,{svg}\")");
        let sel = if href == "default" {
            "aside.fixed nav a".to_owned()
        } else {
            format!("aside.fixed nav a[href$=\"{href}\"]")
        };
        out.push(format!("{sel} {{ --fos-ic: {url}; }}"));
    }
    format!("{}\n", out.join("\n"))
}

fn theme(entry: &Map<String, Value>, css: &str) -> Result<Map<String, Value>, Blad> {
    let color = entry
        .get("color")
        .and_then(Value::as_str)
        .ok_or_else(|| blad_wartosci("motyw bez koloru"))?;
    let mut extra = Map::new();
    for k in ["frame", "fill", "bg", "muted", "line"] {
        if let Some(v) = extra_str(entry, k) {
            extra.insert(k.to_owned(), Value::String(v.to_owned()));
        }
    }
    let t = tokens(color, &extra)?;
    let root = format!(
        ":root {{ {} }}\n",
        t.iter()
            .map(|(k, v)| format!("--{k}: {v};"))
            .collect::<Vec<_>>()
            .join(" ")
    );
    let name = entry
        .get("name")
        .cloned()
        .unwrap_or_else(|| Value::String(String::new()));
    let label = entry
        .get("label")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| name.clone());
    let description = entry
        .get("description")
        .filter(|v| prawdziwa(v))
        .cloned()
        .unwrap_or_else(|| Value::String("Jarvo: terminal CRT, jeden kolor fosforu".to_owned()));
    let mut palette = Map::new();
    palette.insert("background".to_owned(), Value::String(token(&t, "fos-bg").to_owned()));
    palette.insert("midground".to_owned(), Value::String(token(&t, "fos").to_owned()));
    let mut foreground = Map::new();
    foreground.insert("hex".to_owned(), Value::String(token(&t, "fos").to_owned()));
    foreground.insert(
        "alpha".to_owned(),
        Value::Number(serde_json::Number::from_f64(0.0).expect("0.0")),
    );
    palette.insert("foreground".to_owned(), Value::Object(foreground));
    palette.insert("warmGlow".to_owned(), Value::String(token(&t, "fos-glow").to_owned()));
    palette.insert("noiseOpacity".to_owned(), Value::from(0i64));
    let mut typography = Map::new();
    typography.insert(
        "fontSans".to_owned(),
        Value::String("\"IBM Plex Mono\", ui-monospace, monospace".to_owned()),
    );
    typography.insert(
        "fontMono".to_owned(),
        Value::String("\"IBM Plex Mono\", ui-monospace, monospace".to_owned()),
    );
    typography.insert(
        "fontDisplay".to_owned(),
        Value::String("VT323, \"IBM Plex Mono\", monospace".to_owned()),
    );
    typography.insert("fontUrl".to_owned(), Value::String(FONT_URL.to_owned()));
    typography.insert("baseSize".to_owned(), Value::String("14px".to_owned()));
    typography.insert("letterSpacing".to_owned(), Value::String("0.01em".to_owned()));
    let mut layout = Map::new();
    layout.insert("radius".to_owned(), Value::String("0".to_owned()));
    layout.insert("density".to_owned(), Value::String("comfortable".to_owned()));
    let mut overrides = Map::new();
    for (k, zrodlo) in [
        ("card", "fos-bg2"),
        ("popover", "fos-bg2"),
        ("border", "fos-lo"),
        ("input", "fos-lo"),
        ("ring", "fos-line"),
        ("primary", "fos-fill"),
        ("primaryForeground", "fos-fill-ink"),
        ("mutedForeground", "fos-mid"),
        ("accent", "fos-lo"),
        ("accentForeground", "fos"),
    ] {
        overrides.insert(k.to_owned(), Value::String(token(&t, zrodlo).to_owned()));
    }
    let mut out = Map::new();
    out.insert("name".to_owned(), name);
    out.insert("label".to_owned(), label);
    out.insert("description".to_owned(), description);
    out.insert("palette".to_owned(), Value::Object(palette));
    out.insert("typography".to_owned(), Value::Object(typography));
    out.insert("layout".to_owned(), Value::Object(layout));
    out.insert("colorOverrides".to_owned(), Value::Object(overrides));
    out.insert(
        "terminalBackground".to_owned(),
        Value::String(token(&t, "fos-bg").to_owned()),
    );
    out.insert(
        "terminalForeground".to_owned(),
        Value::String(token(&t, "fos").to_owned()),
    );
    out.insert("customCSS".to_owned(), Value::String(format!("{root}{css}")));
    Ok(out)
}

fn set_default_theme(config: &Path, name: &str) -> Result<bool, Blad> {
    if !config.exists() {
        return Ok(false);
    }
    let val = yaml::wczytaj_plik(config)?;
    let mut data = match val {
        None | Some(Value::Null) => Map::new(),
        Some(Value::Object(m)) => m,
        _ => return Err(blad_wartosci("config nie jest mapą YAML")),
    };
    if !matches!(data.get("dashboard"), Some(Value::Object(_))) {
        data.insert("dashboard".to_owned(), Value::Object(Map::new()));
    }
    let Some(Value::Object(dash)) = data.get_mut("dashboard") else {
        return Ok(false);
    };
    let motyw = dash.get("theme");
    let dozwolony = match motyw {
        None | Some(Value::Null) => true,
        Some(Value::String(s)) => s.is_empty() || s == "default",
        _ => false,
    };
    if !dozwolony {
        return Ok(false);
    }
    dash.insert("theme".to_owned(), Value::String(name.to_owned()));
    let tekst = yaml::dump(&Value::Object(data));
    fs::write(config, tekst.as_bytes()).map_err(|e| Blad::systemu(e, config))?;
    Ok(true)
}

/// Krok instalacji floty: zapisuje motywy Fosfor w `<home>/dashboard-themes` i ustawia domyślny.
pub(crate) fn install_themes(repo: &Path, home: &Path) -> Result<Vec<String>, Blad> {
    let src = repo.join("branding").join("fosfor");
    let palety_path = src.join("palettes.yaml");
    let palety_tekst = przenosne::czytaj_tekst(&palety_path, Kodowanie::Utf8, 10)?;
    let spec = yaml::wczytaj(&palety_tekst)?;
    let spec_m = match &spec {
        Value::Object(m) => m.clone(),
        _ => return Err(blad_wartosci("palettes.yaml nie jest mapą")),
    };
    let themes = spec_m
        .get("themes")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let default = spec_m.get("default").and_then(Value::as_str).unwrap_or("").to_owned();
    let mut css = przenosne::czytaj_tekst(&src.join("theme.css"), Kodowanie::Utf8, 10)?;
    let icons_path = src.join("icons.txt");
    if icons_path.is_file() {
        let icons = przenosne::czytaj_tekst(&icons_path, Kodowanie::Utf8, 10)?;
        css.push_str("\n/* ikonki menu (z icons.txt) */\n");
        css.push_str(&icons_css(&icons));
    }
    let out = home.join("dashboard-themes");
    fs::create_dir_all(&out).map_err(|e| Blad::systemu(e, &out))?;
    for entry_val in &themes {
        let entry = match entry_val {
            Value::Object(m) => m,
            _ => continue,
        };
        let body = theme(entry, &css)?;
        let name = entry.get("name").and_then(Value::as_str).unwrap_or("");
        let tekst = yaml::dump(&Value::Object(body));
        let cel = out.join(format!("{name}.yaml"));
        fs::write(&cel, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &cel))?;
    }
    let changed = set_default_theme(&home.join("config.yaml"), &default)?;
    let mut linia = format!("motywy Fosfor: {}", themes.len());
    if changed {
        linia.push_str(&format!(", domyślny: {default}"));
    }
    Ok(vec![linia])
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn jezyk_kalibracji_bez_profilu_wlasciciela() {
        let katalog = tempfile::tempdir().unwrap();
        let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let prof = katalog.path().join("profiles/jarvo");
        fs::create_dir_all(&prof).unwrap();
        let soul = prof.join("SOUL.md");
        let poczatek = calibration_section(&app, "gpt-6-luna", true, true).unwrap();
        fs::write(&soul, format!("Jarvo\n{poczatek}\n")).unwrap();
        recalibrate(&prof, Some("claude-opus-5"), &app, &mut Vec::new());
        let wynik = fs::read_to_string(soul).unwrap();
        assert!(
            wynik.contains("## How I work with this model (claude-opus-5)"),
            "{wynik}"
        );
    }

    #[test]
    fn config_z_budowy_zostawia_wlasny_model_z_adresem_i_zgody() {
        let t = tempfile::tempdir().unwrap();
        let (zrodlo, cel) = (t.path().join("nowy.yaml"), t.path().join("config.yaml"));
        let budowa = "model:\n  provider: openai-codex\n  default: gpt-6-luna\nagent:\n  max_turns: 200\n\
                      command_allowlist: [z-floty]\nplugins:\n  entries:\n    x:\n      granted_capabilities: [a]\n";
        fs::write(&zrodlo, budowa).unwrap();
        let wdroz = || config_profilu(&zrodlo, t.path(), t.path()).unwrap();
        let config = || yaml::wczytaj_mape(&cel).unwrap();
        assert!(wdroz().is_empty());
        assert_eq!(config()["model"]["provider"], "openai-codex");
        assert!(
            !config().contains_key("command_allowlist"),
            "zgody floty nie są zgodami właściciela"
        );
        assert_eq!(config()["plugins"]["entries"]["x"], serde_json::json!({}));

        let wlasny = "model:\n  provider: custom\n  base_url: http://127.0.0.1:1/v1\n  default: moj\n\
                      agent:\n  max_turns: 5\ncommand_allowlist: [moja]\n\
                      plugins:\n  entries:\n    y:\n      llm:\n        allow_model_override: true\n";
        fs::write(&cel, wlasny).unwrap();
        assert_eq!(wdroz(), ["  model wybrany w panelu zostaje: custom / moj"]);
        let po = config();
        assert_eq!(
            po["model"]["base_url"], "http://127.0.0.1:1/v1",
            "adres własnego dostawcy"
        );
        assert_eq!(po["agent"]["max_turns"], 200, "reszta z budowy");
        assert_eq!(po["command_allowlist"], serde_json::json!(["moja"]));
        assert_eq!(po["plugins"]["entries"]["y"]["llm"]["allow_model_override"], true);
        let bajty = fs::read(&cel).unwrap();
        wdroz();
        assert_eq!(fs::read(&cel).unwrap(), bajty, "drugie wdrożenie nic nie zmienia");
    }

    #[test]
    fn config_czeka_na_zapis_hermesa_w_toku() {
        let t = tempfile::tempdir().unwrap();
        let (zrodlo, cel) = (t.path().join("nowy.yaml"), t.path().join("config.yaml"));
        fs::write(&zrodlo, "model:\n  provider: openai-codex\n  default: a\n").unwrap();
        config_profilu(&zrodlo, t.path(), t.path()).unwrap();
        let hermes = zamek_configu(&cel).unwrap();
        std::thread::scope(|s| {
            let wdrozenie = s.spawn(|| config_profilu(&zrodlo, t.path(), t.path()).unwrap());
            std::thread::sleep(std::time::Duration::from_millis(300));
            fs::write(&cel, "model:\n  provider: custom\n  default: b\n").unwrap();
            hermes.zwolnij().unwrap();
            wdrozenie.join().unwrap();
        });
        assert_eq!(yaml::wczytaj_mape(&cel).unwrap()["model"]["provider"], "custom");
    }

    #[test]
    fn wtyczki_z_uszkodzonego_configu_to_blad_a_nie_pusta_lista() {
        let kat = tempfile::tempdir().unwrap();
        let config = kat.path().join("config.yaml");
        let nic = (Vec::new(), Vec::new());
        assert_eq!(wlaczone(&config).unwrap(), nic, "brak pliku");
        fs::write(&config, "model: x\n").unwrap();
        assert_eq!(wlaczone(&config).unwrap(), nic, "bez wtyczek");
        fs::write(&config, "plugins:\n  enabled: [jarvo-hq]\n  disabled: [stara]\n").unwrap();
        assert_eq!(
            wlaczone(&config).unwrap(),
            (vec!["jarvo-hq".to_owned()], vec!["stara".to_owned()])
        );
        fs::write(&config, "plugins:\n  enabled: [jarvo-hq\n").unwrap();
        assert!(wlaczone(&config).is_err());
    }
}
