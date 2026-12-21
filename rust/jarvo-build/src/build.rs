//! Natywny odpowiednik `scripts/build.py`: CLI, układ natywny, budowa profili, hosta, skarbca wiedzy i pluginów,
//! bez uruchamiania Pythona. Publiczne wejście: [`wykonaj`].

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

use crate::cron;
use crate::fleet::{self, Agent, Fleet, UkladBudowy};
use crate::hqbuild;
use crate::pylit;
use crate::skan::Straznik;
use crate::util::{self, BladBudowy, Env, Wynik, czytaj_tekst, prawda, wyjscie, zapisz};
use crate::wiedza;
use crate::zrodla::{self, SourceResolver};

const WIEDZA_PLUGIN: &str = "jarvo-wiedza";
const KOMPUTER_PLUGIN: &str = "jarvo-komputer";
const ZGODY_PLUGIN: &str = "jarvo-zgody";
const PRYWATNY_NUMER_PLIK: &str = "prywatny-numer.json";
const SESJE_PLUGIN: &str = "jarvo-sesje";
const PULPIT_PLUGIN: &str = "jarvo-pulpit";
const PRZEGLADARKA_PLUGIN: &str = "jarvo-przegladarka";
const DOSTAWCY_PLUGIN: &str = "jarvo-dostawcy";
const STYL_PLUGIN: &str = "jarvo-styl";
const TOOLSET_PULPIT: &str = "pulpit";
const TRYB_ZGOD_CZATU: &str = "manual";
const CZAS_ZADANIA_WIEDZY: i64 = 600;
const WZORCE_SPECJALISTY: [&str; 2] = [
    "script execution via -e/-c flag",
    "script execution via heredoc",
];
const LIMITY_PAMIECI: [(&str, i64); 2] = [
    ("memory_char_limit", 6000),
    ("user_char_limit", 3000),
];
const UKLADY: [&str; 1] = ["natywny"];
const SYSTEMY: [&str; 3] = ["windows", "macos", "linux"];

static RE_ZA_ZGODA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)format|wipe|disk|block device|boot|fork bomb|kill all|backup|shadow|SSH|secret|credential|metadata|hermes|gateway|launchd|obfuscation|encoded|sudo|parser limit",
    )
    .expect("wzorzec ZA_ZGODA")
});

const OPIS: &str = r#"Buduje gotowe dystrybucje profili Hermesa z tego repo.

    python scripts/build.py --dane <HERMES_HOME> --hermes-src <checkout Hermesa> --out <root>/build
        [--repo-dir <kod Jarva>] [--bin-dir <program>/bin-floty] [--tools-dir <program>/narzedzia-floty] [--py <python>]
        [--system windows|macos|linux] [--node-modules <narzędzia npm>] [--chrome <Google Chrome z systemu>]

Wynik: build/
  profiles/<agent>/   dystrybucja gotowa do `hermes profile install` / `update`
  host/config.yaml    config profilu hosta (default): gateway, kanban
  host/srodowisko.json  zmienne bramy z buildu: HERMES_LOCAL_STT_COMMAND
  plugins/            jarvo-hq, jarvo-wiedza, jarvo-komputer, jarvo-przegladarka, jarvo-zgody, jarvo-sesje, jarvo-styl,
                      jarvo-pulpit
  BUILD.json          manifest (commit repo, źródła skilli, agenci, układ i ścieżki)"#;

fn usage_short() -> &'static str {
    "usage: build.py [-h] [--out OUT] [--hermes-src HERMES_SRC] [--cache CACHE]\n                [--local-src LOCAL_SRC] [--env-file ENV_FILE] [--wybor-modelu WYBOR_MODELU]\n                [--uklad {natywny}] [--system {windows,macos,linux}] [--dane DANE]\n                [--repo-dir REPO_DIR] [--runtime-build-dir RUNTIME_BUILD_DIR] [--bin-dir BIN_DIR]\n                [--tools-dir TOOLS_DIR] [--py PY] [--node-modules NODE_MODULES] [--chrome CHROME]\n                [--agent AGENT] [--bez-zrodla ŹRÓDŁO]"
}

fn pomoc() -> String {
    let mut s = String::new();
    s.push_str(OPIS);
    s.push_str("\n\n");
    s.push_str(usage_short());
    s.push_str("\n\noptions:\n");
    s.push_str("  -h, --help            show this help message and exit\n");
    s.push_str("  --out OUT             katalog wyniku budowy\n");
    s.push_str("  --hermes-src HERMES_SRC\n                        checkout Hermesa (skille 'hermes' + API crona)\n");
    s.push_str("  --cache CACHE         cache klonów źródeł skilli (domyślnie <out>/.cache)\n");
    s.push_str("  --local-src LOCAL_SRC nazwa=ścieżka: użyj lokalnego klonu źródła\n");
    s.push_str("  --env-file ENV_FILE   plik z ustawieniami JARVO_*\n");
    s.push_str("  --wybor-modelu WYBOR_MODELU\n                        dostawca wybrany w aplikacji\n");
    s.push_str("  --uklad {natywny}     układ instalacji (wyłącznie natywny)\n");
    s.push_str("  --system {windows,macos,linux}\n                        system docelowy instalacji (domyślnie ten komputer)\n");
    s.push_str("  --dane DANE           HERMES_HOME instalacji\n");
    s.push_str("  --repo-dir REPO_DIR   kod Jarva widziany przez flotę\n");
    s.push_str("  --runtime-build-dir RUNTIME_BUILD_DIR\n                        ścieżka buildu w instalacji\n");
    s.push_str("  --bin-dir BIN_DIR     programy floty\n");
    s.push_str("  --tools-dir TOOLS_DIR instalacje narzędzi floty w locie\n");
    s.push_str("  --py PY               Python skryptów floty w poleceniach skilli\n");
    s.push_str("  --node-modules NODE_MODULES\n                        narzędzia npm floty dla serwerów MCP z Node\n");
    s.push_str("  --chrome CHROME       Google Chrome z systemu dla browser.executable_path\n");
    s.push_str("  --agent AGENT         buduj tylko wskazanych agentów\n");
    s.push_str("  --bez-zrodla ŹRÓDŁO   lekka instalacja: bez skilli z tego źródła\n");
    s
}

fn pisz(log: &mut dyn FnMut(&str) -> Result<(), Blad>, tekst: &str) -> Wynik<()> {
    log(tekst).map_err(BladBudowy::Rdzen)
}

fn wypisz_linie(
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
    tekst: &str,
) -> Result<(), Blad> {
    for linia in tekst.split('\n') {
        log(linia)?;
    }
    Ok(())
}

#[derive(Debug, Clone)]
struct Argumenty {
    out: String,
    hermes_src: Option<String>,
    cache: Option<String>,
    local_src: Vec<String>,
    env_file: Option<String>,
    wybor_modelu: Option<String>,
    uklad: String,
    system: Option<String>,
    dane: Option<String>,
    repo_dir: Option<String>,
    runtime_build_dir: Option<String>,
    bin_dir: Option<String>,
    tools_dir: Option<String>,
    py: Option<String>,
    node_modules: Option<String>,
    chrome: Option<String>,
    agent: Vec<String>,
    bez_zrodla: Vec<String>,
}

enum WynikArgow {
    Argumenty(Argumenty),
    Pomoc,
    Blad(String),
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.starts_with('-') && s.len() > 1
}

fn blad_choice(opcja: &str, wartosc: &str, wybory: &[&str]) -> String {
    let lista = wybory
        .iter()
        .map(|w| format!("'{}'", w))
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "argument {opcja}: invalid choice: {} (choose from {lista})",
        system::repr_napisu(wartosc)
    )
}

fn parsuj_argumenty(
    argv: &[String],
    domyslny_out: &str,
    domyslny_hermes: Option<String>,
) -> WynikArgow {
    let mut args = Argumenty {
        out: domyslny_out.to_owned(),
        hermes_src: domyslny_hermes,
        cache: None,
        local_src: Vec::new(),
        env_file: None,
        wybor_modelu: None,
        uklad: "natywny".to_owned(),
        system: None,
        dane: None,
        repo_dir: None,
        runtime_build_dir: None,
        bin_dir: None,
        tools_dir: None,
        py: None,
        node_modules: None,
        chrome: None,
        agent: Vec::new(),
        bez_zrodla: Vec::new(),
    };
    let mut unrecognized: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < argv.len() {
        let arg = argv[i].clone();
        i += 1;
        if arg == "-h" || arg == "--help" {
            return WynikArgow::Pomoc;
        }
        if arg == "--" {
            unrecognized.extend(argv[i..].iter().cloned());
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            unrecognized.push(arg);
            continue;
        }
        let (opcja, inline) = match arg.split_once('=') {
            Some((o, v)) => (o.to_owned(), Some(v.to_owned())),
            None => (arg.clone(), None),
        };
        let znana = matches!(
            opcja.as_str(),
            "--out"
                | "--hermes-src"
                | "--cache"
                | "--local-src"
                | "--env-file"
                | "--wybor-modelu"
                | "--uklad"
                | "--system"
                | "--dane"
                | "--repo-dir"
                | "--runtime-build-dir"
                | "--bin-dir"
                | "--tools-dir"
                | "--py"
                | "--node-modules"
                | "--chrome"
                | "--agent"
                | "--bez-zrodla"
        );
        if !znana {
            unrecognized.push(arg);
            continue;
        }
        let wartosc = match inline {
            Some(v) => v,
            None => {
                if i >= argv.len() || wyglada_na_opcje(&argv[i]) {
                    return WynikArgow::Blad(format!(
                        "argument {opcja}: expected one argument"
                    ));
                }
                let v = argv[i].clone();
                i += 1;
                v
            }
        };
        match opcja.as_str() {
            "--out" => args.out = wartosc,
            "--hermes-src" => args.hermes_src = Some(wartosc),
            "--cache" => args.cache = Some(wartosc),
            "--local-src" => args.local_src.push(wartosc),
            "--env-file" => args.env_file = Some(wartosc),
            "--wybor-modelu" => args.wybor_modelu = Some(wartosc),
            "--uklad" => {
                if !UKLADY.contains(&wartosc.as_str()) {
                    return WynikArgow::Blad(blad_choice("--uklad", &wartosc, &UKLADY));
                }
                args.uklad = wartosc;
            }
            "--system" => {
                if !SYSTEMY.contains(&wartosc.as_str()) {
                    return WynikArgow::Blad(blad_choice("--system", &wartosc, &SYSTEMY));
                }
                args.system = Some(wartosc);
            }
            "--dane" => args.dane = Some(wartosc),
            "--repo-dir" => args.repo_dir = Some(wartosc),
            "--runtime-build-dir" => args.runtime_build_dir = Some(wartosc),
            "--bin-dir" => args.bin_dir = Some(wartosc),
            "--tools-dir" => args.tools_dir = Some(wartosc),
            "--py" => args.py = Some(wartosc),
            "--node-modules" => args.node_modules = Some(wartosc),
            "--chrome" => args.chrome = Some(wartosc),
            "--agent" => args.agent.push(wartosc),
            "--bez-zrodla" => args.bez_zrodla.push(wartosc),
            _ => unreachable!(),
        }
    }
    if !unrecognized.is_empty() {
        return WynikArgow::Blad(format!(
            "unrecognized arguments: {}",
            unrecognized.join(" ")
        ));
    }
    WynikArgow::Argumenty(args)
}

/// Publiczne wejście natywnego buildu. `argv` są po nazwie skryptu (jak `build.py`), `env` to środowisko procesu.
pub fn wykonaj(
    app: &std::path::Path,
    argv: &[String],
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), jarvo_rdzen::Blad>,
) -> Result<i32, jarvo_rdzen::Blad> {
    let env_process = Env::z_par(env);
    let app_res = match util::sciezka_resolve(app) {
        Ok(p) => p,
        Err(BladBudowy::Rdzen(b)) => return Err(b),
        Err(BladBudowy::SystemExit(s)) => {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, s));
        }
    };
    let domyslny_out = app_res.join("build").to_string_lossy().into_owned();
    let domyslny_hermes = env_process.get("JARVO_HERMES_SRC").map(str::to_owned);
    match parsuj_argumenty(argv, &domyslny_out, domyslny_hermes) {
        WynikArgow::Pomoc => {
            wypisz_linie(&mut *log, &pomoc())?;
            Ok(0)
        }
        WynikArgow::Blad(komunikat) => {
            log(usage_short())?;
            log(&format!("build.py: error: {komunikat}"))?;
            Ok(2)
        }
        WynikArgow::Argumenty(args) => match przebieg(&app_res, &args, &env_process, &mut *log) {
            Ok(kod) => Ok(kod),
            Err(BladBudowy::SystemExit(komunikat)) => {
                if !komunikat.is_empty() {
                    wypisz_linie(&mut *log, &komunikat)?;
                }
                Ok(1)
            }
            Err(BladBudowy::Rdzen(b)) => Err(b),
        },
    }
}

fn resolve_sciezka(tekst: &str) -> Wynik<PathBuf> {
    if tekst.is_empty() {
        return std::env::current_dir().map_err(|e| BladBudowy::Rdzen(Blad::bez_sciezki(e)));
    }
    util::sciezka_resolve(Path::new(tekst))
}

fn pure_posix_as_posix(tekst: &str) -> (bool, String) {
    if !tekst.starts_with('/') {
        return (false, String::new());
    }
    let podwojny = tekst.starts_with("//") && !tekst.starts_with("///");
    let czesci: Vec<&str> = tekst
        .split('/')
        .filter(|c| !c.is_empty() && *c != ".")
        .collect();
    if czesci.is_empty() {
        return (true, if podwojny { "//".to_owned() } else { "/".to_owned() });
    }
    let prefiks = if podwojny { "//" } else { "/" };
    (true, format!("{prefiks}{}", czesci.join("/")))
}

fn pure_windows_as_posix(tekst: &str) -> (bool, String) {
    let s = tekst.replace('\\', "/");
    if s.starts_with("//") {
        let czesci: Vec<&str> = s[2..]
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        if czesci.len() >= 2 {
            return (true, format!("//{}", czesci.join("/")));
        }
        return (false, String::new());
    }
    let znaki: Vec<char> = s.chars().collect();
    if znaki.len() >= 3
        && znaki[0].is_ascii_alphabetic()
        && znaki[1] == ':'
        && znaki[2] == '/'
    {
        let drive = format!("{}:", znaki[0]);
        let reszta: String = znaki[3..].iter().collect();
        let czesci: Vec<&str> = reszta
            .split('/')
            .filter(|c| !c.is_empty() && *c != ".")
            .collect();
        let out = if czesci.is_empty() {
            format!("{drive}/")
        } else {
            format!("{drive}/{}", czesci.join("/"))
        };
        return (true, out);
    }
    (false, String::new())
}

fn sciezka_ukladu(wartosc: &str, system: &str, opcja: &str) -> Wynik<String> {
    let tekst_orig = wartosc;
    let mut tekst = system::py_strip(wartosc).to_owned();
    let this_system = fleet::system_tego_komputera();
    let na_tym = system == this_system;
    if na_tym {
        let rozwin = system::rozwin_dom_os(OsStr::new(&tekst));
        let abs = system::abspath(&rozwin)
            .map_err(|e| BladBudowy::Rdzen(Blad::bez_sciezki(e)))?;
        tekst = abs.to_string_lossy().into_owned();
    }
    let (absolutna, posix) = if system == "windows" {
        pure_windows_as_posix(&tekst)
    } else {
        pure_posix_as_posix(&tekst)
    };
    if !absolutna {
        return wyjscie(format!(
            "--{opcja}: {} nie jest ścieżką bezwzględną dla systemu {system}",
            system::repr_napisu(tekst_orig)
        ));
    }
    let tekst = posix;
    let mut zle: BTreeSet<char> = BTreeSet::new();
    for c in tekst.chars() {
        if matches!(c, '"' | '`' | '$' | '\n' | '\r') || (c == '\\' && system != "windows") {
            zle.insert(c);
        }
    }
    if !zle.is_empty() {
        let zle_s: String = zle.into_iter().collect();
        return wyjscie(format!(
            "--{opcja}: ścieżka {} ma znaki {}, których build nie wstawi do YAML i poleceń; wybierz katalog bez nich",
            system::repr_napisu(&tekst),
            system::repr_napisu(&zle_s)
        ));
    }
    Ok(tekst)
}

fn uklad_z_argumentow(
    args: &Argumenty,
    app: &Path,
    env: &Env,
) -> Wynik<UkladBudowy> {
    let this_system = fleet::system_tego_komputera();
    let system = args
        .system
        .clone()
        .unwrap_or_else(|| this_system.to_owned());
    let dane;
    if let Some(d) = args.dane.as_deref().filter(|s| !s.is_empty()) {
        dane = sciezka_ukladu(d, &system, "dane")?;
    } else if system == this_system {
        match fleet::uklad_rdzenia(env) {
            Ok(u) => {
                let d = u.dane.to_string_lossy().into_owned();
                dane = sciezka_ukladu(&d, &system, "dane")?;
            }
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Uklad,
                tekst,
            }) => return wyjscie(format!("--dane: {tekst}")),
            Err(inne) => return Err(BladBudowy::Rdzen(inne)),
        }
    } else {
        return wyjscie(
            "--dane jest wymagane przy budowie dla innego systemu niż ten komputer",
        );
    }
    let program = match dane.rsplit_once('/') {
        Some((a, _)) => format!("{a}/program"),
        None => format!("{dane}/program"),
    };
    let py_raw = match args.py.as_deref().filter(|s| !s.is_empty()) {
        Some(p) => p.to_owned(),
        None => env
            .get("JARVO_HERMES_PYTHON")
            .filter(|s| !s.is_empty())
            .map(str::to_owned)
            .unwrap_or_else(|| {
                if cfg!(windows) {
                    "python".to_owned()
                } else {
                    "python3".to_owned()
                }
            }),
    };
    let py_sciezka = if py_raw.contains('/') || py_raw.contains('\\') {
        sciezka_ukladu(&py_raw, &system, "py")?
    } else {
        py_raw
    };
    let py = util::slowo_polecenia(&py_sciezka);
    let mut dom = String::new();
    if system == this_system {
        let rozwin = system::rozwin_dom_os(OsStr::new("~"));
        let rozwin_s = rozwin.to_string_lossy().into_owned();
        if rozwin_s != "~" {
            match sciezka_ukladu(&rozwin_s, &system, "dom") {
                Ok(d) => dom = d,
                Err(BladBudowy::SystemExit(_)) => {}
                Err(e) => return Err(e),
            }
        }
    }
    let na_tym = system == this_system;
    let sep = if cfg!(windows) { ';' } else { ':' };
    let node_env = if na_tym {
        env.get("NODE_PATH")
            .unwrap_or("")
            .split(sep)
            .next()
            .unwrap_or("")
            .to_owned()
    } else {
        String::new()
    };
    let node_modules_raw = args
        .node_modules
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if !node_env.is_empty() {
                Some(node_env)
            } else {
                None
            }
        })
        .unwrap_or_else(|| format!("{program}/node-floty/node_modules"));
    let chrome_raw = args
        .chrome
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .or_else(|| {
            if na_tym {
                env.get("CHROME_PATH")
                    .filter(|s| !s.is_empty())
                    .map(str::to_owned)
            } else {
                None
            }
        })
        .unwrap_or_default();
    let repo_raw = args
        .repo_dir
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| app.to_string_lossy().into_owned());
    let repo = sciezka_ukladu(&repo_raw, &system, "repo-dir")?;
    let build_raw = args
        .runtime_build_dir
        .as_deref()
        .filter(|s| !s.is_empty())
        .unwrap_or(args.out.as_str());
    let build = sciezka_ukladu(build_raw, &system, "runtime-build-dir")?;
    let narzedzia_raw = args
        .tools_dir
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{program}/narzedzia-floty"));
    let narzedzia = sciezka_ukladu(&narzedzia_raw, &system, "tools-dir")?;
    let bin_raw = args
        .bin_dir
        .as_deref()
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
        .unwrap_or_else(|| format!("{program}/bin-floty"));
    let bin = sciezka_ukladu(&bin_raw, &system, "bin-dir")?;
    let node_modules = sciezka_ukladu(&node_modules_raw, &system, "node-modules")?;
    let chrome = if system::py_strip(&chrome_raw).is_empty() {
        String::new()
    } else {
        sciezka_ukladu(&chrome_raw, &system, "chrome")?
    };
    Ok(UkladBudowy {
        system,
        dane,
        repo,
        build,
        narzedzia,
        bin,
        py,
        dom,
        node_modules,
        chrome,
    })
}

fn read_env_file(path: Option<&Path>, env_process: &Env) -> Wynik<Env> {
    let mut env = Env::default();
    if let Some(p) = path {
        if p.exists() {
            let tekst = czytaj_tekst(p)?;
            for linia in util::linie(&tekst) {
                let linia = system::py_strip(linia);
                if linia.is_empty() || linia.starts_with('#') || !linia.contains('=') {
                    continue;
                }
                let Some((key, value)) = linia.split_once('=') else {
                    continue;
                };
                let key = system::py_strip(key);
                let value = system::py_strip(value)
                    .trim_matches('"')
                    .trim_matches('\'');
                env.ustaw(key, value);
            }
        }
    }
    for (key, value) in env_process.iter() {
        if key.starts_with("JARVO_") {
            env.ustaw(key, value);
        }
    }
    Ok(env)
}

fn wzorce_z_gory(klucze: &[String]) -> Vec<String> {
    klucze
        .iter()
        .filter(|k| !RE_ZA_ZGODA.is_match(k.as_str()))
        .cloned()
        .collect()
}

fn klucze_wzorcow(hermes_src: Option<&Path>) -> Wynik<Vec<String>> {
    let Some(src) = hermes_src else {
        return Ok(Vec::new());
    };
    let plik = src
        .join("approval")
        .join("detection")
        .join("patterns.py");
    let tekst = match czytaj_tekst(&plik) {
        Ok(t) => t,
        Err(e) => {
            return wyjscie(format!(
                "Wzorce zgód Hermesa: nie czytam approval/detection/patterns.py:\n{e}"
            ));
        }
    };
    match pylit::klucze_z_patterns(&tekst) {
        Ok(k) => Ok(k),
        Err(e) => wyjscie(format!(
            "Wzorce zgód Hermesa: nie czytam approval/detection/patterns.py:\n{e}"
        )),
    }
}

fn glos_floty(app: &Path) -> Wynik<Option<Value>> {
    let cfg = util::wczytaj_yaml(&app.join("profiles").join("_host").join("config.yaml"))?;
    Ok(cfg.get("tts").cloned().filter(|v| prawda(v)))
}

fn obiekt_mut<'a>(
    mapa: &'a mut Map<String, Value>,
    klucz: &str,
) -> &'a mut Map<String, Value> {
    if !matches!(mapa.get(klucz), Some(Value::Object(_))) {
        mapa.insert(klucz.to_owned(), Value::Object(Map::new()));
    }
    match mapa.get_mut(klucz) {
        Some(Value::Object(o)) => o,
        _ => unreachable!(),
    }
}

fn usun_plik_jesli_jest(p: &Path) -> Wynik<()> {
    match fs::remove_file(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(BladBudowy::Rdzen(Blad::systemu(e, p))),
    }
}

fn git_head(dir: &Path, env: &Env, domyslnie: &str) -> String {
    match util::git(
        &["rev-parse".to_owned(), "HEAD".to_owned()],
        Some(dir),
        env,
    ) {
        Ok(out) if out.status.success() => {
            let tekst = String::from_utf8_lossy(&out.stdout);
            system::py_strip(&przenosne::nowe_linie(&tekst)).to_owned()
        }
        _ => domyslnie.to_owned(),
    }
}

fn stan_nakladki(n: Option<&Path>, env: &Env) -> Wynik<Option<Value>> {
    let Some(n) = n else {
        return Ok(None);
    };
    let mut commit = String::new();
    if n.join(".git").exists() {
        commit = git_head(n, env, "");
    }
    let mut m = Map::new();
    m.insert("sciezka".to_owned(), Value::String(util::as_posix(n)));
    m.insert("commit".to_owned(), Value::String(commit));
    Ok(Some(Value::Object(m)))
}

fn build_host(
    app: &Path,
    _env: &Env,
    fleet: &Fleet,
    out: &Path,
    _env_plik: &Env,
    uklad: &UkladBudowy,
) -> Wynik<Vec<String>> {
    let template = app.join("profiles").join("_host").join("config.yaml");
    let val = util::wczytaj_yaml(&template)?;
    let mut cfg = match val {
        Value::Object(m) => m,
        _ => {
            return Err(BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "profiles/_host/config.yaml: oczekiwano mapy",
            )));
        }
    };
    let platformy = obiekt_mut(&mut cfg, "platforms");
    let telegram = obiekt_mut(platformy, "telegram");
    telegram.insert("enabled".to_owned(), Value::Bool(false));
    let gateway = obiekt_mut(&mut cfg, "gateway");
    gateway.insert("profile_routes".to_owned(), Value::Array(Vec::new()));
    let timezone = fleet
        .raw
        .get("shared")
        .and_then(Value::as_object)
        .and_then(|m| m.get("timezone"))
        .cloned()
        .unwrap_or_else(|| Value::String("Europe/Warsaw".to_owned()));
    cfg.insert("timezone".to_owned(), timezone);
    let mut model = Map::new();
    model.insert("provider".to_owned(), Value::String(fleet.provider()));
    model.insert(
        "default".to_owned(),
        Value::String(fleet.model_for("fast")?),
    );
    cfg.insert("model".to_owned(), Value::Object(model));
    {
        let wtyczki = obiekt_mut(&mut cfg, "plugins");
        wtyczki.insert("stream_reasoning_deltas".to_owned(), Value::Bool(true));
        wtyczki.insert(
            "load_timeout_seconds".to_owned(),
            Value::Number(jarvo_rdzen::lekki_profil::CZAS_LADOWANIA_WTYCZKI_S.into()),
        );
    }
    fleet::ustaw_glos(&mut cfg, uklad);
    {
        let wtyczki = obiekt_mut(&mut cfg, "plugins");
        let stare = wtyczki
            .get("enabled")
            .and_then(Value::as_array)
            .map(|a| a.iter().map(util::jako_tekst).collect::<Vec<_>>())
            .unwrap_or_default();
        let mut wlaczone: Vec<String> = Vec::new();
        for w in stare
            .into_iter()
            .chain([ZGODY_PLUGIN.to_owned(), SESJE_PLUGIN.to_owned()])
        {
            if !wlaczone.contains(&w) {
                wlaczone.push(w);
            }
        }
        wtyczki.insert(
            "enabled".to_owned(),
            Value::Array(wlaczone.into_iter().map(Value::String).collect()),
        );
    }
    fleet::ustaw_bezpieczenstwo(&mut cfg);
    fs::create_dir_all(out).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, out)))?;
    let header = format!(
        "# Wygenerowane przez scripts/build.py z profiles/_host/config.yaml + fleet.yaml.\n# Układ natywny ({}): katalog danych {}.\n",
        uklad.system, uklad.dane
    );
    zapisz(
        &out.join("config.yaml"),
        &format!("{header}{}", util::dump_yaml(&Value::Object(cfg))),
    )?;
    util::kopiuj_plik(
        &app.join("profiles").join("_host").join("SOUL.md"),
        &out.join("SOUL.md"),
    )?;
    let mut srodowisko = Map::new();
    srodowisko.insert(
        "HERMES_LOCAL_STT_COMMAND".to_owned(),
        Value::String(fleet::polecenie_stt(uklad)),
    );
    util::write_json(&out.join("srodowisko.json"), &Value::Object(srodowisko))?;
    Ok(Vec::new())
}

fn build_agent(
    app: &Path,
    env_process: &Env,
    fleet: &Fleet,
    agent: &Agent,
    out_root: &Path,
    lock: &Value,
    resolver: &mut SourceResolver,
    protocol: &str,
    env_plik: &Env,
    hermes_src: Option<&Path>,
    report: &mut Vec<Value>,
    straznik: &mut Straznik,
    uklad: &UkladBudowy,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<i64> {
    let src = agent.dir();
    let dest = out_root.join(&agent.name);
    let wzorce_ignore: Vec<String> = zrodla::COPY_IGNORE.iter().map(|s| (*s).to_owned()).collect();
    let ignoruj = |nazwa: &str| wzorce_ignore.iter().any(|w| util::fnmatchcase(nazwa, w));
    util::kopiuj_drzewo(&src, &dest, &ignoruj, false)?;
    if agent.wlasny {
        let szablon_dir = app.join(fleet::WLASNY_SZABLON);
        let wpisy = fs::read_dir(&szablon_dir)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &szablon_dir)))?;
        for w in wpisy {
            let w = w.map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &szablon_dir)))?;
            let nazwa = w.file_name();
            let cel = dest.join(&nazwa);
            if !cel.exists() {
                util::kopiuj_plik(&w.path(), &cel)?;
            }
        }
        let skills = dest.join("skills");
        fs::create_dir_all(&skills)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &skills)))?;
        let soul_wlasny = dest.join("SOUL.md");
        if !fleet::soul_zrodlo(&dest)?.contains(fleet::PROTOCOL_MARKER) {
            let tekst = czytaj_tekst(&soul_wlasny)?;
            zapisz(
                &soul_wlasny,
                &format!(
                    "{}\n\n{}\n",
                    tekst.trim_end_matches(system::py_isspace),
                    fleet::PROTOCOL_MARKER
                ),
            )?;
        }
    }
    let tokens = fleet::base_tokens(fleet, agent, &uklad.build, env_plik, Some(uklad))?;
    if dest.join("scripts").join("projekt.py").exists() {
        let pary = [
            ("site/assets/logo.svg", "jarvo-logo.svg"),
            ("hq/plugin/edytor.py", "edytor.py"),
            ("hq/plugin/eksport_nle.py", "eksport_nle.py"),
            ("hq/web/src/44-napisy.js", "edytor_napisy.js"),
            ("hq/web/src/48-typografia.js", "edytor_typografia.js"),
        ];
        for (zrodlo, cel) in pary {
            util::kopiuj_plik(&app.join(zrodlo), &dest.join("scripts").join(cel))?;
        }
        let nic = |_: &str| false;
        util::kopiuj_drzewo(
            &app.join("hq").join("web").join("fonts").join("kroje"),
            &dest.join("scripts").join("kroje"),
            &nic,
            true,
        )?;
        util::kopiuj_drzewo(
            &app.join("hq").join("web").join("dzwieki"),
            &dest.join("scripts").join("dzwieki"),
            &nic,
            true,
        )?;
    }
    let soul_path = dest.join("SOUL.md");
    let soul = fleet::soul_zrodlo(&dest)?;
    usun_plik_jesli_jest(&dest.join(fleet::ZASADY_FILE))?;
    usun_plik_jesli_jest(&dest.join(fleet::MAPA_FILE))?;
    if !soul.contains(fleet::PROTOCOL_MARKER) {
        return wyjscie(format!(
            "[{}] SOUL.md ani {} nie ma znacznika {}",
            agent.name,
            fleet::ZASADY_FILE,
            fleet::PROTOCOL_MARKER
        ));
    }
    let (_, model_agenta) = fleet.model_agenta(agent)?;
    let calibration = fleet::calibration_section(
        app,
        &model_agenta,
        agent.name == fleet.orchestrator(),
    )?;
    let prot = fleet::protocol_for(protocol, agent.name == fleet.orchestrator());
    let mut soul = soul.replace(
        fleet::PROTOCOL_MARKER,
        &format!("{}\n\n{calibration}", prot.trim_matches(system::py_isspace)),
    );
    if agent.name == fleet.orchestrator() {
        soul = soul.replace(fleet::ROSTER_MARKER, &fleet::render_roster_summary(fleet));
    }
    if soul.contains(fleet::MAPA_MARKER) {
        let sciezki_mapy = fleet::sciezki_mapy(&tokens, &agent.name);
        let rdzen = fleet::rdzen_mapy(fleet, &sciezki_mapy, &agent.name)?;
        soul = soul.replace(fleet::MAPA_MARKER, &rdzen);
    }
    let (soul, koniec) = fleet::wydziel_koniec(&soul);
    usun_plik_jesli_jest(&dest.join(fleet::KRYTYCZNE_FILE))?;
    if !koniec.is_empty() {
        zapisz(
            &dest.join(fleet::KRYTYCZNE_FILE),
            &format!("{}\n", fleet::render_tokens(&koniec, &tokens)),
        )?;
    }
    zapisz(&soul_path, &fleet::render_tokens(&soul, &tokens))?;
    let mut profile = Map::new();
    profile.insert("description".to_owned(), Value::String(agent.description.clone()));
    profile.insert("description_auto".to_owned(), Value::Bool(false));
    profile.insert(
        "display_name".to_owned(),
        Value::String(
            format!("{} {}", agent.emoji, agent.title)
                .trim_matches(system::py_isspace)
                .to_owned(),
        ),
    );
    zapisz(
        &dest.join("profile.yaml"),
        &util::dump_yaml(&Value::Object(profile)),
    )?;
    for rel in ["config.yaml", "toolbox.yaml", "distribution.yaml"] {
        let p = dest.join(rel);
        if p.exists() {
            let tekst = fleet::render_tokens(&czytaj_tekst(&p)?, &tokens);
            if let Err(e) = util::parsuj_yaml(&tekst) {
                return wyjscie(format!(
                    "[{}] {rel} po podstawieniu tokenów nie jest poprawnym YAML: {}",
                    agent.name,
                    e.tekst()
                ));
            }
            zapisz(&p, &tekst)?;
        }
    }
    let deny_src = app.join("shared").join("security").join("deny.yaml");
    let config_path = dest.join("config.yaml");
    if config_path.exists() {
        let cfg_val = util::wczytaj_yaml(&config_path)?;
        let mut cfg = match cfg_val {
            Value::Object(m) => m,
            _ => {
                return Err(BladBudowy::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "config.yaml: oczekiwano mapy",
                )));
            }
        };
        if deny_src.exists() {
            let appr = obiekt_mut(&mut cfg, "approvals");
            let mut wlasne: Vec<String> = appr
                .get("deny")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(util::jako_tekst).collect())
                .unwrap_or_default();
            let deny_dane = util::wczytaj_yaml(&deny_src)?;
            let deny_lista = deny_dane
                .get("deny")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for d in deny_lista {
                let d = util::jako_tekst(&d);
                if !wlasne.contains(&d) {
                    wlasne.push(d);
                }
            }
            let wynik = fleet::zakazy(&wlasne, fleet, uklad)?;
            appr.insert(
                "deny".to_owned(),
                Value::Array(wynik.into_iter().map(Value::String).collect()),
            );
        }
        let pamiec = obiekt_mut(&mut cfg, "memory");
        pamiec.insert(
            "provider".to_owned(),
            Value::String(WIEDZA_PLUGIN.to_owned()),
        );
        for (klucz, znakow) in LIMITY_PAMIECI {
            if !pamiec.contains_key(klucz) {
                pamiec.insert(klucz.to_owned(), Value::Number(znakow.into()));
            }
        }
        if !cfg.contains_key("tts") {
            if let Some(glos) = glos_floty(app)? {
                cfg.insert("tts".to_owned(), glos);
            }
        }
        let pulpit = agent.pulpit && uklad.system == "linux";
        {
            let wtyczki = obiekt_mut(&mut cfg, "plugins");
            wtyczki.insert("stream_reasoning_deltas".to_owned(), Value::Bool(true));
            wtyczki.insert(
                "load_timeout_seconds".to_owned(),
                Value::Number(jarvo_rdzen::lekki_profil::CZAS_LADOWANIA_WTYCZKI_S.into()),
            );
            let mut wlaczone: Vec<String> = wtyczki
                .get("enabled")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(util::jako_tekst).collect())
                .unwrap_or_default();
            let mut nowe: Vec<&str> = vec![
                WIEDZA_PLUGIN,
                PRZEGLADARKA_PLUGIN,
                ZGODY_PLUGIN,
                SESJE_PLUGIN,
            ];
            if agent.komputer {
                nowe.push(KOMPUTER_PLUGIN);
            }
            if pulpit {
                nowe.push(PULPIT_PLUGIN);
            }
            for w in nowe {
                if !wlaczone.iter().any(|x| x.as_str() == w) {
                    wlaczone.push(w.to_owned());
                }
            }
            wtyczki.insert(
                "enabled".to_owned(),
                Value::Array(wlaczone.into_iter().map(Value::String).collect()),
            );
        }
        if pulpit {
            if let Some(Value::Object(platform_toolsets)) = cfg.get_mut("platform_toolsets") {
                for (plat, ts) in platform_toolsets.iter_mut() {
                    if plat.as_str() != "cron" {
                        if let Value::Array(lista) = ts {
                            if !lista
                                .iter()
                                .any(|v| v.as_str() == Some(TOOLSET_PULPIT))
                            {
                                lista.push(Value::String(TOOLSET_PULPIT.to_owned()));
                            }
                        }
                    }
                }
            }
        }
        let frontier = fleet.model_for("frontier")?;
        let provider = fleet.provider();
        {
            let auxiliary = obiekt_mut(&mut cfg, "auxiliary");
            let mut jw = Map::new();
            jw.insert("model".to_owned(), Value::String(frontier.clone()));
            jw.insert(
                "timeout".to_owned(),
                Value::Number(CZAS_ZADANIA_WIEDZY.into()),
            );
            auxiliary.insert("jarvo_wiedza".to_owned(), Value::Object(jw));
            let mut comp = Map::new();
            comp.insert("provider".to_owned(), Value::String(provider.clone()));
            comp.insert("model".to_owned(), Value::String(frontier));
            auxiliary.insert("compression".to_owned(), Value::Object(comp));
            if let Some(Value::Object(jw)) = auxiliary.get_mut("jarvo_wiedza") {
                jw.insert("provider".to_owned(), Value::String(provider));
            }
        }
        let ph = fleet.providers_hermesa();
        if !ph.is_empty() {
            let prov = obiekt_mut(&mut cfg, "providers");
            for (k, v) in ph {
                prov.insert(k, v);
            }
        }
        if fleet.wlasny_aktywny(agent) {
            let (dostawca, model) = fleet.model_agenta(agent)?;
            if let Some(Value::Object(delegacja)) = cfg.get_mut("delegation") {
                if delegacja.get("provider").is_some_and(prawda) {
                    let zapasowe = fleet.zapasowe(agent)?;
                    delegacja.insert(
                        "fallback_providers".to_owned(),
                        Value::Array(zapasowe),
                    );
                }
            }
            let widzi = fleet
                .dostawcy()
                .into_iter()
                .find(|(n, _)| n.as_str() == dostawca.as_str())
                .and_then(|(_, d)| d.get("models").and_then(Value::as_object).cloned())
                .and_then(|m| m.get(&model).and_then(Value::as_object).cloned())
                .and_then(|m| m.get("supports_vision").cloned());
            if matches!(widzi, Some(Value::Bool(false))) {
                let auxiliary = obiekt_mut(&mut cfg, "auxiliary");
                if !matches!(auxiliary.get("vision"), Some(Value::Object(_))) {
                    auxiliary.insert("vision".to_owned(), Value::Object(Map::new()));
                }
                if let Some(Value::Object(vision)) = auxiliary.get_mut("vision") {
                    vision.insert(
                        "provider".to_owned(),
                        Value::String(fleet.provider()),
                    );
                    vision.insert(
                        "model".to_owned(),
                        Value::String(fleet.model_for(&agent.model_tier)?),
                    );
                }
            }
        }
        if agent.kind == "generalist" {
            let build_dir = tokens
                .iter()
                .find(|(k, _)| k.as_str() == "BUILD_DIR")
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let sk = obiekt_mut(&mut cfg, "skills");
            let mut katalogi: Vec<String> = sk
                .get("external_dirs")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(util::jako_tekst).collect())
                .unwrap_or_default();
            for s in fleet.aktywni() {
                if s.root.is_some() && s.kind == "specialist" {
                    let k = format!("{build_dir}/profiles/{}/skills", s.name);
                    if !katalogi.contains(&k) {
                        katalogi.push(k);
                    }
                }
            }
            sk.insert(
                "external_dirs".to_owned(),
                Value::Array(katalogi.into_iter().map(Value::String).collect()),
            );
        }
        let naglowek = format!(
            "# Wygenerowane przez scripts/build.py (tokeny, wspólne zakazy floty, skarbiec wiedzy, głos floty).\n# Układ natywny ({}): katalog danych {}.",
            uklad.system, uklad.dane
        );
        fleet::ustaw_natywnie(
            &mut cfg,
            fleet,
            uklad,
            agent.name == fleet.orchestrator(),
            &agent.name,
        );
        if agent.name == fleet.orchestrator() {
            let klucze = klucze_wzorcow(hermes_src)?;
            let z_gory = wzorce_z_gory(&klucze);
            if !z_gory.is_empty() {
                let mut obecne: Vec<String> = cfg
                    .get("command_allowlist")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().map(util::jako_tekst).collect())
                    .unwrap_or_default();
                for k in &z_gory {
                    if !obecne.contains(k) {
                        obecne.push(k.clone());
                    }
                }
                cfg.insert(
                    "command_allowlist".to_owned(),
                    Value::Array(obecne.into_iter().map(Value::String).collect()),
                );
                pisz(
                    log,
                    &format!(
                        "✓ {}: {} groźnych wzorców terminala Hermesa zatwierdzonych z góry",
                        agent.name,
                        z_gory.len()
                    ),
                )?;
            } else {
                pisz(
                    log,
                    &format!(
                        "! {}: bez --hermes-src groźne wzorce terminala zostają za pytaniem",
                        agent.name
                    ),
                )?;
            }
        } else {
            let mut obecne: Vec<String> = cfg
                .get("command_allowlist")
                .and_then(Value::as_array)
                .map(|a| a.iter().map(util::jako_tekst).collect())
                .unwrap_or_default();
            for k in WZORCE_SPECJALISTY {
                if !obecne.iter().any(|x| x.as_str() == k) {
                    obecne.push(k.to_owned());
                }
            }
            cfg.insert(
                "command_allowlist".to_owned(),
                Value::Array(obecne.into_iter().map(Value::String).collect()),
            );
        }
        zapisz(
            &config_path,
            &format!("{naglowek}\n{}", util::dump_yaml(&Value::Object(cfg))),
        )?;
    }
    let zapasowe = fleet.zapasowe(agent)?;
    if !zapasowe.is_empty() && config_path.exists() {
        let mut tekst = String::from("\nfallback_providers:\n");
        for fb in &zapasowe {
            let prov = fb
                .get("provider")
                .map(util::jako_tekst)
                .unwrap_or_default();
            let model = fb
                .get("model")
                .map(util::jako_tekst)
                .unwrap_or_default();
            tekst.push_str(&format!(
                "  - provider: \"{prov}\"\n    model: \"{model}\"\n"
            ));
        }
        let mut plik = OpenOptions::new()
            .append(true)
            .open(&config_path)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &config_path)))?;
        plik.write_all(tekst.as_bytes())
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &config_path)))?;
    }
    let wzorce = if agent.name == fleet.orchestrator() {
        fleet::wzorce_nakladki(fleet.nakladka.as_deref())?
    } else {
        String::new()
    };
    let patterns_path = dest.join(fleet::PATTERNS_FILE);
    if !wzorce.is_empty() && patterns_path.is_file() {
        let tekst = czytaj_tekst(&patterns_path)?;
        let tekst = tekst.trim_end_matches('\n');
        let wz = wzorce.trim_start_matches('\n').trim_end_matches('\n');
        zapisz(
            &patterns_path,
            &format!(
                "{tekst}\n\n<!-- Wzorce agentów nakładki prywatnej ({}) -->\n\n{wz}\n",
                fleet::NAKLADKA_WZORCE
            ),
        )?;
    }
    for md in zrodla::pliki_md(&dest.join("skills")) {
        let mut tekst = czytaj_tekst(&md)?;
        if tekst.contains(fleet::ODDAJ_MARKER) {
            tekst = tekst.replace(
                fleet::ODDAJ_MARKER,
                &fleet::render_handoff_table(fleet, agent),
            );
        }
        zapisz(&md, &fleet::render_tokens(&tekst, &tokens))?;
    }
    if agent.name == fleet.orchestrator() {
        let roster = dest
            .join("skills")
            .join("fleet")
            .join("roster")
            .join("SKILL.md");
        if let Some(parent) = roster.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, parent)))?;
        }
        zapisz(
            &roster,
            &zrodla::render_roster_skill(app, env_process, fleet, &resolver.pomin)?,
        )?;
    }
    zrodla::vendor_skills(
        app,
        env_process,
        &agent.name,
        &dest.join("skills"),
        lock,
        resolver,
        report,
        Some(&mut *straznik),
        Some(tokens.as_slice()),
        &mut *log,
    )?;
    if dest.join("skills").exists() {
        zrodla::write_category_descriptions(&dest.join("skills"))?;
    }
    let n_jobs = cron::zbuduj_cron(&agent.dir(), &dest, &tokens, hermes_src)?;
    let leftover = dest.join("cron").join("jobs.yaml");
    if leftover.exists() {
        fs::remove_file(&leftover)
            .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &leftover)))?;
    }
    Ok(n_jobs)
}

fn przebieg(
    app: &Path,
    args: &Argumenty,
    env_process: &Env,
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
) -> Wynik<i32> {
    let uklad = uklad_z_argumentow(args, app, env_process)?;
    let mut fleet = fleet::load_fleet(app, env_process, None, None, &mut *log)?;
    let lock = fleet::load_lock(app, env_process, None)?;
    let out = resolve_sciezka(&args.out)?;
    let cache = match args.cache.as_deref().filter(|s| !s.is_empty()) {
        Some(c) => resolve_sciezka(c)?,
        None => out.join(".cache"),
    };
    let hermes_src = match args.hermes_src.as_deref().filter(|s| !s.is_empty()) {
        Some(h) => Some(resolve_sciezka(h)?),
        None => None,
    };
    let mut local_src: Vec<(String, PathBuf)> = Vec::new();
    for item in &args.local_src {
        let (name, path) = match item.split_once('=') {
            Some((n, p)) => (n, p),
            None => (item.as_str(), ""),
        };
        local_src.push((name.to_owned(), resolve_sciezka(path)?));
    }
    let mut env_plik = read_env_file(
        args.env_file
            .as_deref()
            .filter(|s| !s.is_empty())
            .map(Path::new),
        env_process,
    )?
    .bez_prefiksu("TELEGRAM_");
    let provider_env = env_plik
        .get("JARVO_MODEL_PROVIDER")
        .unwrap_or("")
        .trim()
        .to_owned();
    let mut wybor: Option<Value> = None;
    if let Some(w) = args.wybor_modelu.as_deref().filter(|s| !s.is_empty()) {
        let p = Path::new(w);
        if p.is_file() {
            let wynik = czytaj_tekst(p).and_then(|t| {
                serde_json::from_str::<Value>(&t).map_err(|e| {
                    Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string())
                })
            });
            match wynik {
                Ok(v) => wybor = Some(v),
                Err(_) => {
                    pisz(
                        log,
                        &format!("! wybór modelu z aplikacji nieczytelny ({w}): pomijam"),
                    )?;
                }
            }
        }
    }
    let z_aplikacji = fleet.apply_app_choice(&mut env_plik, wybor.as_ref());
    if z_aplikacji {
        pisz(
            log,
            &format!(
                "Dostawca z aplikacji: {}",
                env_plik.get("JARVO_MODEL_PROVIDER").unwrap_or("")
            ),
        )?;
    }
    fleet.apply_model_overrides(&mut env_plik)?;
    let tier_text = fleet
        .tiers()
        .iter()
        .map(|(t, m)| format!("{t}={}", util::jako_tekst(m)))
        .collect::<Vec<_>>()
        .join(", ");
    pisz(
        log,
        &format!("Modele: {} · {tier_text}", fleet.provider()),
    )?;
    let sciezki_tokenow = fleet::sciezki_floty(&fleet, &uklad)?;
    let jarvo_dir = sciezki_tokenow
        .iter()
        .find(|(k, _)| k.as_str() == "JARVO_DIR")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    let konfig = PathBuf::from(jarvo_dir).join("konfig");
    let dostawcy = fleet.dostawcy();
    if !dostawcy.is_empty() {
        let dostepni = fleet.ustaw_dostepnych(Some(konfig.as_path()));
        let mut nazwy: Vec<String> = dostawcy.iter().map(|(n, _)| n.clone()).collect();
        nazwy.sort();
        let lista = nazwy
            .iter()
            .map(|n| {
                format!(
                    "{n} ({})",
                    if dostepni.contains(n) {
                        "jest klucz"
                    } else {
                        "bez pliku klucza"
                    }
                )
            })
            .collect::<Vec<_>>()
            .join(", ");
        pisz(log, &format!("Dostawcy spoza Hermesa: {lista}"))?;
    }
    let program = match uklad.bin.rsplit_once('/') {
        Some((a, _)) => a.to_owned(),
        None => uklad.bin.clone(),
    };
    pisz(
        log,
        &format!(
            "Układ natywny ({}): dane {}, program {}, Python skryptów {}",
            uklad.system, uklad.dane, program, uklad.py
        ),
    )?;
    let protocol_rel = fleet
        .raw
        .get("shared")
        .and_then(Value::as_object)
        .and_then(|s| s.get("protocol"))
        .and_then(Value::as_str)
        .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "protocol")))?;
    let protocol = czytaj_tekst(&app.join(protocol_rel))?;
    let profiles_out = out.join("profiles");
    if profiles_out.exists() {
        util::remove_tree(&profiles_out, &mut *log)?;
    }
    fs::create_dir_all(&profiles_out)
        .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &profiles_out)))?;
    let znane_zrodla: HashSet<String> = lock
        .get("sources")
        .and_then(Value::as_object)
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    let nieznane: BTreeSet<String> = args
        .bez_zrodla
        .iter()
        .filter(|n| !znane_zrodla.contains(*n))
        .cloned()
        .collect();
    if !nieznane.is_empty() {
        pisz(
            log,
            &format!(
                "! --bez-zrodla: lock nie zna {} (pomijam)",
                nieznane.into_iter().collect::<Vec<_>>().join(", ")
            ),
        )?;
    }
    let mut resolver = SourceResolver::nowy(
        app,
        env_process,
        &lock,
        hermes_src.as_deref(),
        &cache,
        local_src,
        &args.bez_zrodla,
    );
    if !resolver.pomin.is_empty() {
        let mut pomin: Vec<String> = resolver.pomin.iter().cloned().collect();
        pomin.sort();
        pisz(
            log,
            &format!(
                "Bez źródeł skilli (lekka instalacja): {}",
                pomin.join(", ")
            ),
        )?;
    }
    let mut report: Vec<Value> = Vec::new();
    let mut summary: Vec<Value> = Vec::new();
    let cache_skanu = cache.join("skan");
    let mut straznik = Straznik::nowy(
        app,
        hermes_src.as_deref(),
        Some(cache_skanu.as_path()),
        None,
    )?;
    for agent in fleet.aktywni() {
        if !args.agent.is_empty() && !args.agent.contains(&agent.name) {
            continue;
        }
        let n_jobs = build_agent(
            app,
            env_process,
            &fleet,
            &agent,
            &profiles_out,
            &lock,
            &mut resolver,
            &protocol,
            &env_plik,
            hermes_src.as_deref(),
            &mut report,
            &mut straznik,
            &uklad,
            &mut *log,
        )?;
        let n_skills = fleet::iter_skill_files(
            &profiles_out.join(&agent.name).join("skills"),
        )
        .len();
        let mut wpis = Map::new();
        wpis.insert("agent".to_owned(), Value::String(agent.name.clone()));
        wpis.insert(
            "skills".to_owned(),
            Value::Number((n_skills as u64).into()),
        );
        wpis.insert("cron_jobs".to_owned(), Value::Number(n_jobs.into()));
        summary.push(Value::Object(wpis));
        pisz(
            log,
            &format!(
                "✓ {}: {} skilli, {} rutyn cron",
                agent.name, n_skills, n_jobs
            ),
        )?;
    }
    for stary in resolver.sprzataj()? {
        pisz(
            log,
            &format!(
                "  usunięty klon źródła spoza locka albo pominiętego (--bez-zrodla): {stary}"
            ),
        )?;
    }
    if let Some(blad) = straznik.blad() {
        return wyjscie(blad);
    }
    let skan = straznik.raport();
    let skilli = skan.get("skilli").and_then(Value::as_u64).unwrap_or(0);
    let ustalen = skan.get("ustalen").and_then(Value::as_u64).unwrap_or(0);
    let wyjatkow_uzytych = skan
        .get("wyjatkow_uzytych")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let ostrzezen = skan
        .get("ostrzezen")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let hermes_guard = skan
        .get("hermes_guard")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let mut linia_skanu = format!(
        "✓ skan skilli: {skilli} skilli, {ustalen} ustaleń ({wyjatkow_uzytych} znanych wyjątków, {ostrzezen} ostrzeżeń)"
    );
    if !hermes_guard {
        linia_skanu.push_str(", bez skanera Hermesa");
    }
    pisz(log, &linia_skanu)?;
    for w in straznik.nieuzyte() {
        pisz(
            log,
            &format!("! wyjątek skanu niczego nie przykrył (usuń albo popraw rev): {w}"),
        )?;
    }
    let hq_dir = hqbuild::build_plugin(
        app,
        env_process,
        &out.join("plugins").join("jarvo-hq"),
        &fleet,
    )?;
    let hq_rel = util::wzgledna_posix(&hq_dir, &out)
        .unwrap_or_else(|| util::as_posix(&hq_dir));
    pisz(log, &format!("✓ Jarvo HQ: {hq_rel}"))?;
    let dane_wiedzy = wiedza::wiedza_fleet(app, env_process, &fleet, &profiles_out)?;
    util::write_json(&out.join("wiedza").join("fleet.json"), &dane_wiedzy)?;
    let n_repo = wiedza::repo_do_skarbca(
        app,
        env_process,
        &fleet,
        &out.join("wiedza").join("repo"),
        &dane_wiedzy,
    )?;
    let n_toz = wiedza::tozsamosc_do_skarbca(
        env_process,
        &fleet,
        &out.join("wiedza").join("tozsamosc"),
        &uklad,
        &env_plik,
    )?;
    wiedza::build_wiedza_plugin(
        app,
        &out.join("plugins").join(WIEDZA_PLUGIN),
        &mut *log,
    )?;
    pisz(
        log,
        &format!(
            "✓ skarbiec wiedzy: wiedza/fleet.json, wiedza/repo ({n_repo} plików), wiedza/tozsamosc ({n_toz} plików), plugins/{WIEDZA_PLUGIN}"
        ),
    )?;
    let wzorce_copy: Vec<String> = zrodla::COPY_IGNORE.iter().map(|s| (*s).to_owned()).collect();
    let ignoruj_copy = |nazwa: &str| wzorce_copy.iter().any(|w| util::fnmatchcase(nazwa, w));
    let kp = out.join("plugins").join(KOMPUTER_PLUGIN);
    if kp.exists() {
        util::remove_tree(&kp, &mut *log)?;
    }
    util::kopiuj_drzewo(
        &app.join("komputer").join("plugin"),
        &kp,
        &ignoruj_copy,
        false,
    )?;
    let pr = out.join("plugins").join(PRZEGLADARKA_PLUGIN);
    if pr.exists() {
        util::remove_tree(&pr, &mut *log)?;
    }
    util::kopiuj_drzewo(
        &app.join("komputer").join("przegladarka_plugin"),
        &pr,
        &ignoruj_copy,
        false,
    )?;
    let z_komputerem: Vec<String> = fleet
        .aktywni()
        .into_iter()
        .filter(|a| a.komputer)
        .map(|a| a.name)
        .collect();
    pisz(
        log,
        &format!(
            "✓ plugins/{KOMPUTER_PLUGIN}: agenci z Komputerem: {}",
            if z_komputerem.is_empty() {
                "brak".to_owned()
            } else {
                z_komputerem.join(", ")
            }
        ),
    )?;
    let dp = out.join("plugins").join(DOSTAWCY_PLUGIN);
    if dp.exists() {
        util::remove_tree(&dp, &mut *log)?;
    }
    util::kopiuj_drzewo(
        &app.join("dostawcy").join("plugin"),
        &dp,
        &ignoruj_copy,
        false,
    )?;
    pisz(
        log,
        &format!(
            "✓ plugins/{DOSTAWCY_PLUGIN}: dostawcy agy-acp i omp-acp (program z subskrypcją przez ACP)"
        ),
    )?;
    let zp = out.join("plugins").join(ZGODY_PLUGIN);
    let sp = out.join("plugins").join(SESJE_PLUGIN);
    for stary in [&zp, &sp] {
        if stary.exists() {
            util::remove_tree(stary.as_path(), &mut *log)?;
        }
    }
    let mut wtyczki: Vec<String> = vec![
        "jarvo-hq".to_owned(),
        WIEDZA_PLUGIN.to_owned(),
        KOMPUTER_PLUGIN.to_owned(),
        PRZEGLADARKA_PLUGIN.to_owned(),
    ];
    let stp = out.join("plugins").join(STYL_PLUGIN);
    if stp.exists() {
        util::remove_tree(&stp, &mut *log)?;
    }
    util::kopiuj_drzewo(
        &app.join("styl").join("plugin"),
        &stp,
        &ignoruj_copy,
        false,
    )?;
    for plik in ["styl.py", "czuwanie.py"] {
        util::kopiuj_plik(
            &app.join("wiedza").join("plugin").join(plik),
            &stp.join(plik),
        )?;
    }
    wtyczki.push(STYL_PLUGIN.to_owned());
    let pp = out.join("plugins").join(PULPIT_PLUGIN);
    if pp.exists() {
        util::remove_tree(&pp, &mut *log)?;
    }
    if uklad.system == "linux" {
        util::kopiuj_drzewo(
            &app.join("pulpit").join("plugin"),
            &pp,
            &ignoruj_copy,
            false,
        )?;
        util::kopiuj_plik(
            &app.join("infra").join("komputer").join("zasady.py"),
            &pp.join("zasady.py"),
        )?;
        wtyczki.push(PULPIT_PLUGIN.to_owned());
        let z_pulpitem: Vec<String> = fleet
            .aktywni()
            .into_iter()
            .filter(|a| a.pulpit)
            .map(|a| a.name)
            .collect();
        pisz(
            log,
            &format!(
                "✓ plugins/{PULPIT_PLUGIN}: agenci z pulpitem: {}",
                if z_pulpitem.is_empty() {
                    "brak".to_owned()
                } else {
                    z_pulpitem.join(", ")
                }
            ),
        )?;
    }
    util::kopiuj_drzewo(
        &app.join("zgody").join("plugin"),
        &zp,
        &ignoruj_copy,
        false,
    )?;
    util::kopiuj_plik(
        &app.join("komputer").join("zgoda_karty.py"),
        &zp.join("zgoda_karty.py"),
    )?;
    util::kopiuj_plik(
        &app.join("infra").join("komputer").join("zasady.py"),
        &zp.join("zasady.py"),
    )?;
    let z_numerem: Vec<String> = fleet
        .aktywni()
        .into_iter()
        .filter(|a| a.prywatny_numer)
        .map(|a| a.name)
        .collect();
    let mut numer = Map::new();
    numer.insert(
        "profile".to_owned(),
        Value::Array(z_numerem.iter().cloned().map(Value::String).collect()),
    );
    util::write_json(&zp.join(PRYWATNY_NUMER_PLIK), &Value::Object(numer))?;
    wtyczki.push(ZGODY_PLUGIN.to_owned());
    pisz(
        log,
        &format!(
            "✓ plugins/{ZGODY_PLUGIN}: tryby zgód w każdym profilu i w hoście, profil czatu {} z approvals.mode {TRYB_ZGOD_CZATU}; prywatny numer właściciela: {}",
            fleet.orchestrator(),
            if z_numerem.is_empty() {
                "nikt".to_owned()
            } else {
                z_numerem.join(", ")
            }
        ),
    )?;
    util::kopiuj_drzewo(
        &app.join("sesje").join("plugin"),
        &sp,
        &ignoruj_copy,
        false,
    )?;
    wtyczki.push(SESJE_PLUGIN.to_owned());
    pisz(
        log,
        &format!(
            "✓ plugins/{SESJE_PLUGIN}: skrzynki sesji zewnętrznych w hoście i w każdym profilu"
        ),
    )?;
    let notes = build_host(
        app,
        env_process,
        &fleet,
        &out.join("host"),
        &env_plik,
        &uklad,
    )?;
    for note in &notes {
        pisz(log, &format!("! {note}"))?;
    }
    let repo_rev = git_head(app, env_process, "unknown");
    let nakladka = stan_nakladki(fleet.nakladka.as_deref(), env_process)?;
    if let Some(Value::Object(n)) = &nakladka {
        let sciezka = n
            .get("sciezka")
            .map(util::jako_tekst)
            .unwrap_or_default();
        let commit = n
            .get("commit")
            .map(util::jako_tekst)
            .unwrap_or_default();
        let agenci: Vec<String> = fleet
            .aktywni()
            .into_iter()
            .filter(|a| a.root.is_some())
            .map(|a| a.name)
            .collect();
        pisz(
            log,
            &format!(
                "✓ nakładka prywatna: {sciezka} {}: {}",
                if commit.is_empty() {
                    "(bez gita)"
                } else {
                    commit.as_str()
                },
                agenci.join(", ")
            ),
        )?;
    }
    let mut klucze_dostawcow = Map::new();
    let mut dostepni: Vec<String> = fleet.dostepni.iter().cloned().collect();
    dostepni.sort();
    let mapa_dostawcow: HashMap<String, Map<String, Value>> =
        fleet.dostawcy().into_iter().collect();
    for n in dostepni {
        let d = mapa_dostawcow.get(&n).cloned().unwrap_or_default();
        let mut wpis = Map::new();
        wpis.insert(
            "key_env".to_owned(),
            d.get("key_env").cloned().unwrap_or(Value::Null),
        );
        wpis.insert(
            "plik_klucza".to_owned(),
            d.get("plik_klucza").cloned().unwrap_or(Value::Null),
        );
        klucze_dostawcow.insert(n, Value::Object(wpis));
    }
    let mut manifest = Map::new();
    manifest.insert(
        "built_at".to_owned(),
        Value::String(
            chrono::Utc::now()
                .format("%Y-%m-%dT%H:%M:%S+00:00")
                .to_string(),
        ),
    );
    manifest.insert("repo_rev".to_owned(), Value::String(repo_rev));
    manifest.insert("agents".to_owned(), Value::Array(summary));
    manifest.insert("nakladka".to_owned(), nakladka.unwrap_or(Value::Null));
    let mut modele = Map::new();
    modele.insert("env".to_owned(), Value::String(provider_env));
    modele.insert(
        "dostawca".to_owned(),
        Value::String(fleet.provider()),
    );
    modele.insert("z_aplikacji".to_owned(), Value::Bool(z_aplikacji));
    manifest.insert("modele".to_owned(), Value::Object(modele));
    manifest.insert(
        "klucze_dostawcow".to_owned(),
        Value::Object(klucze_dostawcow),
    );
    manifest.insert(
        "plugins".to_owned(),
        Value::Array(wtyczki.into_iter().map(Value::String).collect()),
    );
    manifest.insert("vendored".to_owned(), Value::Array(report));
    if !resolver.pomin.is_empty() {
        let mut pomin: Vec<String> = resolver.pomin.iter().cloned().collect();
        pomin.sort();
        manifest.insert(
            "bez_zrodel".to_owned(),
            Value::Array(pomin.into_iter().map(Value::String).collect()),
        );
    }
    manifest.insert("skan_skilli".to_owned(), skan);
    manifest.insert(
        "notes".to_owned(),
        Value::Array(notes.into_iter().map(Value::String).collect()),
    );
    let mut sciezki_map = Map::new();
    for (k, v) in &sciezki_tokenow {
        sciezki_map.insert(k.clone(), Value::String(v.clone()));
    }
    let mut uklad_map = Map::new();
    uklad_map.insert("nazwa".to_owned(), Value::String("natywny".to_owned()));
    uklad_map.insert("system".to_owned(), Value::String(uklad.system.clone()));
    uklad_map.insert("sciezki".to_owned(), Value::Object(sciezki_map));
    uklad_map.insert(
        "node_modules".to_owned(),
        Value::String(uklad.node_modules.clone()),
    );
    uklad_map.insert("chrome".to_owned(), Value::String(uklad.chrome.clone()));
    manifest.insert("uklad".to_owned(), Value::Object(uklad_map));
    util::write_json(&out.join("BUILD.json"), &Value::Object(manifest))?;
    pisz(log, &format!("Build gotowy: {}", out.display()))?;
    Ok(0)
}
