//! Skarbiec wiedzy z `scripts/build.py`: `fleet.json`, kopia repo do skarbca, tożsamość agentów i wtyczka wiedzy.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::tekst::linie as linie_pythona;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

use crate::fleet::{self, Agent, Fleet, UkladBudowy};
use crate::util::{self, BladBudowy, Env, Wynik, czytaj_tekst, prawda, zapisz};
use crate::zrodla::{pliki_md, COPY_IGNORE};

const SKRYPT_EXT: [&str; 5] = [".py", ".sh", ".js", ".mjs", ".cjs"];

static RE_MENTION: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`([a-z][a-z0-9-]{2,40})`").expect("wzorzec wzmianki"));
static RE_SEKCJA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^## (.+)$").expect("wzorzec sekcji"));
static RE_DATA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("wzorzec daty"));

fn puste_linie(tekst: &str) -> String {
    tekst
        .split(system::py_isspace)
        .filter(|x| !x.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

fn tekst_lub_pusto(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawda(x) => util::jako_tekst(x),
        _ => String::new(),
    }
}

fn tekst_z_default(v: &Value, klucz: &str, domyslny: &str) -> String {
    match v.get(klucz) {
        Some(x) => util::jako_tekst(x),
        None => domyslny.to_owned(),
    }
}

fn bez_rozszerzenia(p: &Path) -> PathBuf {
    let Some(nazwa) = p.file_name().and_then(|n| n.to_str()) else {
        return p.to_path_buf();
    };
    let nowa = match nazwa.rsplit_once('.') {
        Some((baza, _)) => baza.to_owned(),
        None => nazwa.to_owned(),
    };
    match p.parent() {
        Some(rodzic) => rodzic.join(nowa),
        None => PathBuf::from(nowa),
    }
}

fn rozszerzenie_skryptu(p: &Path) -> Option<String> {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| format!(".{e}"))
        .filter(|e| SKRYPT_EXT.contains(&e.as_str()))
}

pub fn punkty_listy(tresc: &str) -> Vec<String> {
    let mut punkty: Vec<String> = Vec::new();
    let mut otwarty = false;
    for ln in linie_pythona(tresc) {
        if let Some(reszta) = ln.strip_prefix("- ") {
            punkty.push(reszta.to_owned());
            otwarty = true;
        } else if otwarty
            && matches!(ln.chars().next(), Some(' ' | '\t'))
            && !system::py_strip(ln).is_empty()
        {
            if let Some(last) = punkty.last_mut() {
                last.push(' ');
                last.push_str(system::py_strip(ln));
            }
        } else if !system::py_strip(ln).is_empty() {
            otwarty = false;
        }
    }
    punkty
        .into_iter()
        .filter(|p| !system::py_strip(p).is_empty())
        .map(|p| puste_linie(&p))
        .collect()
}

pub fn ostatnie_zmiany(changelog: &Path) -> Wynik<(String, Vec<String>)> {
    if !changelog.is_file() {
        return Ok((String::new(), Vec::new()));
    }
    let tekst = czytaj_tekst(changelog)?;
    for sekcja in tekst.split("\n## ").skip(1) {
        let (tytul, tresc) = match sekcja.split_once('\n') {
            Some((t, reszta)) => (t, reszta),
            None => (sekcja, ""),
        };
        let punkty = punkty_listy(tresc);
        if !punkty.is_empty() {
            let lista: Vec<String> = punkty
                .into_iter()
                .take(6)
                .map(|p| {
                    if p.chars().count() <= 280 {
                        p
                    } else {
                        let krotki: String = p.chars().take(279).collect();
                        format!("{}…", krotki.trim_end_matches(system::py_isspace))
                    }
                })
                .collect();
            return Ok((system::py_strip(tytul).to_owned(), lista));
        }
    }
    Ok((String::new(), Vec::new()))
}

pub fn skrypty_skilla(katalog: &Path) -> Vec<String> {
    let d = katalog.join("scripts");
    if !d.is_dir() {
        return Vec::new();
    }
    let mut out: Vec<String> = Vec::new();
    let Ok(wpisy) = fs::read_dir(&d) else {
        return out;
    };
    for w in wpisy.flatten() {
        let p = w.path();
        let nazwa = w.file_name().to_string_lossy().into_owned();
        if p.is_file() && rozszerzenie_skryptu(&p).is_some() && !nazwa.starts_with('_') {
            out.push(nazwa);
        }
    }
    out.sort();
    out
}

pub fn opis_skilla(
    app: &Path,
    env: &Env,
    path: &Path,
    skrypty: &HashSet<String>,
) -> Wynik<Value> {
    let (fm, body) = fleet::read_skill(path)?;
    let meta = fm
        .get("metadata")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let plik = fleet::sciezka_w_repo(app, env, path)?;
    let rodzic = path.parent().unwrap_or_else(|| Path::new(""));
    let name = rodzic
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let description = puste_linie(&tekst_z_default(
        &Value::Object(fm.clone()),
        "description",
        "",
    ));
    let version = tekst_lub_pusto(fm.get("version"));
    let reviewed = meta
        .get("jarvo")
        .and_then(Value::as_object)
        .and_then(|j| j.get("reviewed"))
        .map(|v| tekst_lub_pusto(Some(v)))
        .unwrap_or_default();
    let related: Vec<Value> = meta
        .get("hermes")
        .and_then(Value::as_object)
        .and_then(|h| h.get("related_skills"))
        .and_then(Value::as_array)
        .map(|a| a.iter().map(|s| Value::String(util::jako_tekst(s))).collect())
        .unwrap_or_default();
    let mut mentions: BTreeSet<String> = BTreeSet::new();
    for m in RE_MENTION.captures_iter(&body) {
        if let Some(g) = m.get(1) {
            mentions.insert(g.as_str().to_owned());
        }
    }
    mentions.remove(&name);
    let mut scripts: BTreeSet<String> = BTreeSet::new();
    for s in skrypty {
        if s.is_empty() {
            continue;
        }
        let wzor = format!(r"{}\b", regex::escape(s));
        if let Ok(re) = Regex::new(&wzor) {
            for m in re.find_iter(&body) {
                let przed = body[..m.start()].chars().next_back();
                let zabroniony = przed.is_some_and(|c| {
                    c.is_alphanumeric() || c == '_' || c == '.' || c == '-'
                });
                if !zabroniony {
                    scripts.insert(s.clone());
                    break;
                }
            }
        }
    }
    for s in skrypty_skilla(rodzic) {
        scripts.insert(s);
    }
    let sections: Vec<Value> = RE_SEKCJA
        .captures_iter(&body)
        .filter_map(|m| m.get(1))
        .map(|g| Value::String(system::py_strip(g.as_str()).to_owned()))
        .take(10)
        .collect();
    let mut references: Vec<String> = Vec::new();
    let ref_dir = rodzic.join("references");
    if ref_dir.is_dir() {
        for r in pliki_md(&ref_dir) {
            let rel = r.strip_prefix(&ref_dir).map(bez_rozszerzenia).unwrap_or(r);
            references.push(util::as_posix(&rel));
        }
    }
    references.sort();
    let mut out = Map::new();
    out.insert("name".to_owned(), Value::String(name));
    out.insert("description".to_owned(), Value::String(description));
    out.insert("path".to_owned(), Value::String(plik));
    out.insert("version".to_owned(), Value::String(version));
    out.insert("reviewed".to_owned(), Value::String(reviewed));
    out.insert("related".to_owned(), Value::Array(related));
    out.insert(
        "mentions".to_owned(),
        Value::Array(mentions.into_iter().map(Value::String).collect()),
    );
    out.insert(
        "scripts".to_owned(),
        Value::Array(scripts.into_iter().map(Value::String).collect()),
    );
    out.insert("sections".to_owned(), Value::Array(sections));
    out.insert(
        "references".to_owned(),
        Value::Array(references.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(out))
}

pub fn serwery_mcp(config: &Path) -> Wynik<Vec<Value>> {
    let cfg = if config.is_file() {
        util::wczytaj_yaml(config)?
    } else {
        Value::Object(Map::new())
    };
    let serwery = cfg
        .get("mcp_servers")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut pary: Vec<(String, Value)> =
        serwery.into_iter().map(|(k, v)| (k, v)).collect();
    pary.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (n, s) in pary {
        let obj = s.as_object().cloned().unwrap_or_default();
        let tools_map = obj.get("tools").and_then(Value::as_object);
        let include: Vec<Value> = tools_map
            .and_then(|t| t.get("include"))
            .and_then(Value::as_array)
            .map(|a| a.iter().map(|t| Value::String(util::jako_tekst(t))).collect())
            .unwrap_or_default();
        let mut wpis = Map::new();
        wpis.insert("name".to_owned(), Value::String(n));
        wpis.insert("tools".to_owned(), Value::Array(include));
        if obj.get("trust").is_some_and(prawda) {
            wpis.insert(
                "trust".to_owned(),
                Value::String(util::jako_tekst(obj.get("trust").unwrap())),
            );
        }
        out.push(Value::Object(wpis));
    }
    Ok(out)
}

pub fn zmienne_srodowiska(agent_dir: &Path) -> Wynik<Vec<String>> {
    let dist_p = agent_dir.join("distribution.yaml");
    let dist = if dist_p.is_file() {
        util::wczytaj_yaml(&dist_p)?
    } else {
        Value::Object(Map::new())
    };
    let cfg_p = agent_dir.join("config.yaml");
    let cfg = if cfg_p.is_file() {
        util::wczytaj_yaml(&cfg_p)?
    } else {
        Value::Object(Map::new())
    };
    let mut nazwy: Vec<String> = Vec::new();
    if let Some(Value::Array(env_req)) = dist.get("env_requires") {
        for e in env_req {
            if let Some(obj) = e.as_object() {
                if let Some(name) = obj.get("name").filter(|v| prawda(v)) {
                    nazwy.push(util::jako_tekst(name));
                }
            }
        }
    }
    if let Some(Value::Array(passthrough)) = cfg
        .get("terminal")
        .and_then(|t| t.get("env_passthrough"))
    {
        for n in passthrough {
            nazwy.push(util::jako_tekst(n));
        }
    }
    let mut out: Vec<String> = Vec::new();
    for n in nazwy {
        if !out.contains(&n) {
            out.push(n);
        }
    }
    Ok(out)
}

pub fn evale_agenta(agent: &Agent) -> Wynik<Vec<Value>> {
    let plik = agent.evals_file();
    let dane = if plik.is_file() {
        util::wczytaj_yaml(&plik)?
    } else {
        Value::Object(Map::new())
    };
    let mut out = Vec::new();
    if let Some(Value::Array(scenariusze)) = dane.get("scenarios") {
        for s in scenariusze {
            let Some(obj) = s.as_object() else {
                continue;
            };
            if let Some(id) = obj.get("id").filter(|v| prawda(v)) {
                let mut wpis = Map::new();
                wpis.insert("id".to_owned(), Value::String(util::jako_tekst(id)));
                let typ = obj
                    .get("type")
                    .map(util::jako_tekst)
                    .unwrap_or_default();
                wpis.insert("type".to_owned(), Value::String(typ));
                out.push(Value::Object(wpis));
            }
        }
    }
    Ok(out)
}

pub fn narzedzia_agenta(agent_dir: &Path) -> Wynik<Vec<String>> {
    let p = agent_dir.join("toolbox.yaml");
    let dane = if p.is_file() {
        util::wczytaj_yaml(&p)?
    } else {
        Value::Object(Map::new())
    };
    let mut out = Vec::new();
    if let Some(Value::Array(tools)) = dane.get("tools") {
        for x in tools {
            if let Some(obj) = x.as_object() {
                if let Some(name) = obj.get("name").filter(|v| prawda(v)) {
                    out.push(util::jako_tekst(name));
                }
            }
        }
    }
    Ok(out)
}

pub fn zrodla_zewnetrzne(app: &Path) -> Wynik<Vec<Value>> {
    let dane = util::wczytaj_yaml(&app.join("vendor").join("zrodla.yaml"))?;
    let zrodla = dane
        .get("zrodla")
        .and_then(Value::as_object)
        .cloned()
        .unwrap_or_default();
    let mut pary: Vec<(String, Value)> =
        zrodla.into_iter().map(|(k, v)| (k, v)).collect();
    pary.sort_by(|a, b| a.0.cmp(&b.0));
    let mut out = Vec::new();
    for (n, z) in pary {
        let repo = tekst_z_default(&z, "repo", "");
        let status = tekst_z_default(&z, "status", "");
        let przejrzane: String = tekst_z_default(&z, "przejrzane", "").chars().take(7).collect();
        let notatka = puste_linie(&tekst_z_default(&z, "notatka", ""));
        let mut wpis = Map::new();
        wpis.insert("name".to_owned(), Value::String(n));
        wpis.insert("repo".to_owned(), Value::String(repo));
        wpis.insert("status".to_owned(), Value::String(status));
        wpis.insert("przejrzane".to_owned(), Value::String(przejrzane));
        wpis.insert("notatka".to_owned(), Value::String(notatka));
        out.push(Value::Object(wpis));
    }
    Ok(out)
}

fn kopiuj_do_skarbca(
    out: &Path,
    pliki: &mut i64,
    src: &Path,
    rel: &str,
    tekst: Option<String>,
) -> Wynik<()> {
    if tekst.is_none() && !src.is_file() {
        return Ok(());
    }
    let cel = out.join(rel);
    if let Some(rodzic) = cel.parent() {
        fs::create_dir_all(rodzic)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, rodzic)))?;
    }
    let tresc = match tekst {
        Some(t) => t,
        None => czytaj_tekst(src)?,
    };
    zapisz(&cel, &tresc)?;
    *pliki += 1;
    Ok(())
}

fn rodzic_posix(path: &str) -> String {
    let p = Path::new(path);
    match p.parent() {
        Some(rodzic) if !rodzic.as_os_str().is_empty() => util::as_posix(rodzic),
        _ => ".".to_owned(),
    }
}

pub fn repo_do_skarbca(
    app: &Path,
    env: &Env,
    fleet: &Fleet,
    out: &Path,
    dane: &Value,
) -> Wynik<i64> {
    if out.exists() {
        util::usun_drzewo(out).map_err(BladBudowy::Rdzen)?;
    }
    let mut pliki: i64 = 0;
    let wlasciciel = fleet::tokeny_wlasciciela(fleet);
    for a in fleet.aktywni() {
        let baza = format!("profiles/{}", a.name);
        for nazwa in ["SOUL.md", fleet::ZASADY_FILE] {
            let plik = a.dir().join(nazwa);
            if plik.is_file() {
                let tekst = czytaj_tekst(&plik)?;
                let tekst = fleet::render_tokens(&tekst, &wlasciciel)
                    .replace(&format!("{}\n\n", fleet::PROTOCOL_MARKER), "")
                    .replace(fleet::PROTOCOL_MARKER, "");
                kopiuj_do_skarbca(
                    out,
                    &mut pliki,
                    &plik,
                    &format!("{baza}/{nazwa}"),
                    Some(tekst),
                )?;
            }
        }
        for rel in ["README.md", "CHANGELOG.md", "quality/rubric.md"] {
            kopiuj_do_skarbca(
                out,
                &mut pliki,
                &a.dir().join(rel),
                &format!("{baza}/{rel}"),
                None,
            )?;
        }
    }
    if let Some(Value::Array(agenci)) = dane.get("agents") {
        for a in agenci {
            for klucz in ["skills", "shared_skills"] {
                if let Some(Value::Array(skille)) = a.get(klucz) {
                    for s in skille {
                        let path = match s.get("path") {
                            Some(p) => util::jako_tekst(p),
                            None => "None".to_owned(),
                        };
                        let katalog = fleet::w_repo_albo_nakladce(app, env, &path)?
                            .parent()
                            .map(Path::to_path_buf)
                            .unwrap_or_else(|| PathBuf::from(""));
                        let parent_posix = rodzic_posix(&path);
                        if let Some(Value::Array(refs)) = s.get("references") {
                            for r in refs {
                                let r = util::jako_tekst(r);
                                kopiuj_do_skarbca(
                                    out,
                                    &mut pliki,
                                    &katalog.join("references").join(format!("{r}.md")),
                                    &format!("{parent_posix}/references/{r}.md"),
                                    None,
                                )?;
                            }
                        }
                    }
                }
            }
        }
    }
    let mut wiersze: Vec<String> = vec![
        "# Źródła zewnętrzne (vendor/zrodla.yaml)".to_owned(),
        String::new(),
        "Każde repo, z którego Jarvo bierze kod, skille albo wzorce, i te, które obserwujemy. Licencje i co dokładnie".to_owned(),
        "wzięte: `SOURCES.md`. Status: uzywane, do-wdrozenia, czeka (na decyzję właściciela), odlozone.".to_owned(),
        String::new(),
        "| Źródło | Status | Przejrzane | Notatka |".to_owned(),
        "|---|---|---|---|".to_owned(),
    ];
    if let Some(Value::Array(zrodla)) = dane.get("zrodla") {
        for z in zrodla {
            let name = tekst_z_default(z, "name", "");
            let repo = tekst_z_default(z, "repo", "");
            let status = tekst_z_default(z, "status", "");
            let przejrzane = tekst_z_default(z, "przejrzane", "");
            let notatka = tekst_z_default(z, "notatka", "").replace('|', "/");
            wiersze.push(format!(
                "| [{name}]({repo}) | {status} | `{przejrzane}` | {notatka} |"
            ));
        }
    }
    kopiuj_do_skarbca(
        out,
        &mut pliki,
        Path::new(""),
        "vendor/zrodla.md",
        Some(format!("{}\n", wiersze.join("\n"))),
    )?;
    Ok(pliki)
}

pub fn data_zmiany_w_repo(plik: &Path, env: &Env) -> String {
    let rodzic = plik
        .parent()
        .map(|p| {
            if p.as_os_str().is_empty() {
                PathBuf::from(".")
            } else {
                p.to_path_buf()
            }
        })
        .unwrap_or_else(|| PathBuf::from("."));
    let nazwa = plik
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(rodzic.to_string_lossy().into_owned())
        .arg("log")
        .arg("-1")
        .arg("--format=%cs")
        .arg("--")
        .arg(nazwa);
    cmd.env_clear();
    for (k, v) in env.iter() {
        cmd.env(k, v);
    }
    let mut przerwanie = || Ok::<(), Blad>(());
    let mut sen = |s: f64| -> Result<(), Blad> { proces::spij::<Blad>(s) };
    let wynik = proces::wynik::<Blad>(
        &mut cmd,
        Duration::from_secs(10),
        false,
        None,
        &mut przerwanie,
        &mut sen,
    );
    let out = match wynik {
        Ok(Ok(Some(out))) => out,
        _ => return String::new(),
    };
    if !out.status.success() {
        return String::new();
    }
    let strata = String::from_utf8_lossy(&out.stdout);
    let tekst = przenosne::nowe_linie(&strata).into_owned();
    let data = system::py_strip(&tekst);
    if RE_DATA.is_match(data) {
        data.to_owned()
    } else {
        String::new()
    }
}

fn usun_koniec_z_tekstu(tekst: &str, koniec: &str) -> String {
    let przyciete = tekst.trim_end_matches(system::py_isspace);
    let ile = koniec.trim_matches(system::py_isspace).chars().count();
    let znaki: Vec<char> = przyciete.chars().collect();
    let start = znaki.len().saturating_sub(ile);
    let bez: String = znaki[start..].iter().collect();
    format!("{}\n", bez.trim_end_matches(system::py_isspace))
}

fn tozsamosc_agenta(
    env: &Env,
    fleet: &Fleet,
    a: &Agent,
    out: &Path,
    tokens: &[(String, String)],
) -> Wynik<i64> {
    fs::create_dir_all(out).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, out)))?;
    let soul_p = a.dir().join("SOUL.md");
    let zasady_p = a.dir().join(fleet::ZASADY_FILE);
    let mut soul = if soul_p.is_file() {
        czytaj_tekst(&soul_p)?
    } else {
        String::new()
    };
    let mut zasady = if zasady_p.is_file() {
        czytaj_tekst(&zasady_p)?
    } else {
        String::new()
    };
    let (_bez, koniec) = fleet::wydziel_koniec(&fleet::soul_zrodlo(&a.dir())?);
    let zrodlo_konca = if !zasady.is_empty()
        && zasady
            .trim_end_matches(system::py_isspace)
            .ends_with(koniec.trim_matches(system::py_isspace))
    {
        zasady_p.clone()
    } else {
        soul_p.clone()
    };
    if !koniec.is_empty() && zrodlo_konca == zasady_p {
        zasady = usun_koniec_z_tekstu(&zasady, &koniec);
    } else if !koniec.is_empty() {
        soul = usun_koniec_z_tekstu(&soul, &koniec);
    }
    let mapa = if a.name == fleet.orchestrator() {
        "„Jarvo od A do Z” (`jarvo/jak działa jarvo`)".to_owned()
    } else {
        format!(
            "„{} od A do Z” w moim katalogu skarbca (`agenci/{}/`)",
            a.hq_short, a.name
        )
    };
    let zastepcze: Vec<(&str, String)> = vec![
        (
            fleet::PROTOCOL_MARKER,
            "_W prompcie stoi tu protokół floty (`shared/`) i kalibracja pod model._".to_owned(),
        ),
        (
            fleet::MAPA_MARKER,
            format!("_W prompcie stoi tu rdzeń mapy; całość: notatka {mapa}._"),
        ),
        (fleet::ROSTER_MARKER, fleet::render_roster_summary(fleet)),
    ];
    let mut pliki: Vec<(String, String)> = vec![
        ("SOUL.md".to_owned(), soul),
        ("ZASADY.md".to_owned(), zasady),
        ("KRYTYCZNE.md".to_owned(), koniec),
    ];
    for nazwa in ["SOUL.md", "ZASADY.md"] {
        if let Some((_, tekst)) = pliki.iter_mut().find(|(n, _)| n.as_str() == nazwa) {
            for (znacznik, zastepca) in &zastepcze {
                *tekst = tekst.replace(*znacznik, zastepca.as_str());
            }
        }
    }
    let (repo_mapy, nakl_mapy) = fleet::mapa_zrodla(fleet, &a.name)?;
    pliki.push(("MAPA.md".to_owned(), repo_mapy));
    pliki.push(("MAPA-nakladka.md".to_owned(), nakl_mapy));
    let nakladka = fleet.nakladka.as_ref();
    let zrodla: Vec<(String, Option<PathBuf>)> = vec![
        ("SOUL.md".to_owned(), Some(soul_p)),
        ("ZASADY.md".to_owned(), Some(zasady_p)),
        ("KRYTYCZNE.md".to_owned(), Some(zrodlo_konca)),
        ("MAPA.md".to_owned(), Some(a.dir().join(fleet::MAPA_FILE))),
        (
            "MAPA-nakladka.md".to_owned(),
            match nakladka {
                Some(n) if a.root.is_none() => Some(
                    n.join("profiles")
                        .join(&a.name)
                        .join(fleet::MAPA_FILE),
                ),
                _ => None,
            },
        ),
    ];
    let mut spis = Map::new();
    for (nazwa, tekst) in &pliki {
        if system::py_strip(tekst).is_empty() {
            continue;
        }
        let nowy = fleet::render_tokens(tekst, tokens);
        zapisz_w_skarbcu(out, nazwa, &nowy)?;
        let src = zrodla
            .iter()
            .find(|(n, _)| n.as_str() == nazwa.as_str())
            .and_then(|(_, s)| s.clone());
        let plik = match &src {
            Some(s) => format!(
                "profiles/{}/{}",
                a.name,
                s.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            ),
            None => String::new(),
        };
        let zmieniono = match &src {
            Some(s) => data_zmiany_w_repo(s, env),
            None => String::new(),
        };
        let mut wpis = Map::new();
        wpis.insert("plik".to_owned(), Value::String(plik));
        wpis.insert("zmieniono".to_owned(), Value::String(zmieniono));
        spis.insert(nazwa.clone(), Value::Object(wpis));
    }
    let liczba = spis.len() as i64;
    util::write_json(&out.join("zrodla.json"), &Value::Object(spis))?;
    Ok(liczba)
}

fn zapisz_w_skarbcu(out: &Path, nazwa: &str, tekst: &str) -> Wynik<()> {
    zapisz(
        &out.join(nazwa),
        &format!("{}\n", system::py_strip(tekst)),
    )
}

pub fn tozsamosc_do_skarbca(
    env: &Env,
    fleet: &Fleet,
    out: &Path,
    uklad: &UkladBudowy,
    env_plik: &Env,
) -> Wynik<i64> {
    if out.exists() {
        util::usun_drzewo(out).map_err(BladBudowy::Rdzen)?;
    }
    let mut suma = 0i64;
    let orchestrator = fleet.orchestrator();
    for a in fleet.aktywni() {
        let cel = if a.name == orchestrator {
            out.to_path_buf()
        } else {
            out.join("agenci").join(&a.name)
        };
        let tokens = fleet::base_tokens(fleet, &a, &uklad.build, env_plik, Some(uklad))?;
        suma += tozsamosc_agenta(env, fleet, &a, &cel, &tokens)?;
    }
    Ok(suma)
}

pub fn wiedza_fleet(
    app: &Path,
    env: &Env,
    fleet: &Fleet,
    profiles_out: &Path,
) -> Wynik<Value> {
    let mut skrypty_repo: BTreeSet<String> = BTreeSet::new();
    if let Ok(wpisy) = fs::read_dir(app.join("scripts")) {
        for w in wpisy.flatten() {
            let p = w.path();
            if rozszerzenie_skryptu(&p).is_some() {
                skrypty_repo.insert(w.file_name().to_string_lossy().into_owned());
            }
        }
    }
    if let Ok(wpisy) = fs::read_dir(app.join("shared").join("skills")) {
        for w in wpisy.flatten() {
            for n in skrypty_skilla(&w.path()) {
                skrypty_repo.insert(n);
            }
        }
    }
    let mut agenci_out: Vec<Value> = Vec::new();
    for a in fleet.aktywni() {
        let mut wlasne = fleet::skill_names(&a.dir().join("skills"))?;
        wlasne.sort_by(|x, y| x.0.cmp(&y.0));
        let mut skrypty: Vec<String> = Vec::new();
        let dir_skryptow = a.dir().join("scripts");
        if dir_skryptow.is_dir() {
            if let Ok(wpisy) = fs::read_dir(&dir_skryptow) {
                for w in wpisy.flatten() {
                    let p = w.path();
                    let nazwa = w.file_name().to_string_lossy().into_owned();
                    if p.is_file()
                        && !nazwa.starts_with('_')
                        && !nazwa.ends_with("_lib.py")
                    {
                        skrypty.push(nazwa);
                    }
                }
            }
        }
        skrypty.sort();
        let mut znane: HashSet<String> = skrypty.iter().cloned().collect();
        znane.extend(skrypty_repo.iter().cloned());
        let mut skills: Vec<Value> = Vec::new();
        for (_, path) in &wlasne {
            skills.push(opis_skilla(app, env, path, &znane)?);
        }
        let katalog = profiles_out.join(&a.name).join("skills");
        let mut wszystkie: HashSet<String> = HashSet::new();
        if katalog.is_dir() {
            for p in fleet::iter_skill_files(&katalog) {
                if let Some(parent) = p.parent().and_then(|x| x.file_name()) {
                    wszystkie.insert(parent.to_string_lossy().into_owned());
                }
            }
        }
        let wlasne_nazwy: HashSet<String> = wlasne
            .iter()
            .filter_map(|(_, p)| {
                p.parent()
                    .and_then(|x| x.file_name())
                    .map(|n| n.to_string_lossy().into_owned())
            })
            .collect();
        let mut obce: Vec<String> = wszystkie
            .into_iter()
            .filter(|n| !wlasne_nazwy.contains(n))
            .collect();
        obce.sort();
        let shared_root = app.join("shared").join("skills");
        let wspolne: Vec<String> = obce
            .iter()
            .filter(|n| shared_root.join(n.as_str()).join("SKILL.md").is_file())
            .cloned()
            .collect();
        let mut shared_skills: Vec<Value> = Vec::new();
        for n in &wspolne {
            shared_skills.push(opis_skilla(
                app,
                env,
                &shared_root.join(n.as_str()).join("SKILL.md"),
                &znane,
            )?);
        }
        let external_skills: Vec<Value> = obce
            .iter()
            .filter(|n| !wspolne.contains(*n))
            .map(|n| Value::String(n.as_str().to_owned()))
            .collect();
        let (sekcja, zmiany) = ostatnie_zmiany(&a.dir().join("CHANGELOG.md"))?;
        let mut wpis = Map::new();
        wpis.insert("name".to_owned(), Value::String(a.name.clone()));
        wpis.insert(
            "short".to_owned(),
            Value::String(if a.hq_short.is_empty() {
                a.title.clone()
            } else {
                a.hq_short.clone()
            }),
        );
        wpis.insert("handle".to_owned(), Value::String(a.handle.clone()));
        wpis.insert("title".to_owned(), Value::String(a.title.clone()));
        wpis.insert("emoji".to_owned(), Value::String(a.emoji.clone()));
        wpis.insert("kind".to_owned(), Value::String(a.kind.clone()));
        wpis.insert("description".to_owned(), Value::String(a.description.clone()));
        wpis.insert("room".to_owned(), Value::String(a.hq_room.clone()));
        wpis.insert(
            "label".to_owned(),
            Value::String(if a.hq_label.is_empty() {
                a.title.clone()
            } else {
                a.hq_label.clone()
            }),
        );
        wpis.insert(
            "autonomy_max".to_owned(),
            Value::String(a.autonomy_max.clone()),
        );
        wpis.insert("komputer".to_owned(), Value::Bool(a.komputer));
        wpis.insert("wlasny".to_owned(), Value::Bool(a.wlasny));
        wpis.insert("marka".to_owned(), Value::String(a.marka.clone()));
        wpis.insert("skills".to_owned(), Value::Array(skills));
        wpis.insert("shared_skills".to_owned(), Value::Array(shared_skills));
        wpis.insert("external_skills".to_owned(), Value::Array(external_skills));
        wpis.insert(
            "scripts".to_owned(),
            Value::Array(skrypty.into_iter().map(Value::String).collect()),
        );
        wpis.insert(
            "mcp".to_owned(),
            Value::Array(serwery_mcp(&a.dir().join("config.yaml"))?),
        );
        wpis.insert(
            "env".to_owned(),
            Value::Array(
                zmienne_srodowiska(&a.dir())?
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
        wpis.insert(
            "tools".to_owned(),
            Value::Array(
                narzedzia_agenta(&a.dir())?
                    .into_iter()
                    .map(Value::String)
                    .collect(),
            ),
        );
        wpis.insert("evals".to_owned(), Value::Array(evale_agenta(&a)?));
        wpis.insert("changes_section".to_owned(), Value::String(sekcja));
        wpis.insert(
            "changes".to_owned(),
            Value::Array(zmiany.into_iter().map(Value::String).collect()),
        );
        agenci_out.push(Value::Object(wpis));
    }
    let mut out = Map::new();
    out.insert(
        "orchestrator".to_owned(),
        Value::String(fleet.orchestrator()),
    );
    out.insert("agents".to_owned(), Value::Array(agenci_out));
    out.insert(
        "repo_scripts".to_owned(),
        Value::Array(skrypty_repo.into_iter().map(Value::String).collect()),
    );
    out.insert("zrodla".to_owned(), Value::Array(zrodla_zewnetrzne(app)?));
    Ok(Value::Object(out))
}

pub fn build_wiedza_plugin(
    app: &Path,
    out: &Path,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<PathBuf> {
    if out.exists() {
        util::remove_tree(out, log)?;
    }
    let wzorce: Vec<String> = COPY_IGNORE.iter().map(|s| (*s).to_owned()).collect();
    let ignoruj = |nazwa: &str| wzorce.iter().any(|w| util::fnmatchcase(nazwa, w));
    util::kopiuj_drzewo(&app.join("wiedza").join("plugin"), out, &ignoruj, false)?;
    util::kopiuj_plik(&app.join("wiedza").join("wiedza.py"), &out.join("wiedza.py"))?;
    util::kopiuj_plik(
        &app.join("wiedza").join("kompilacja.py"),
        &out.join("kompilacja.py"),
    )?;
    let dash = out.join("dashboard");
    fs::create_dir_all(&dash).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &dash)))?;
    util::kopiuj_plik(
        &app.join("hq").join("plugin").join("ochrona.py"),
        &dash.join("ochrona.py"),
    )?;
    Ok(out.to_path_buf())
}
