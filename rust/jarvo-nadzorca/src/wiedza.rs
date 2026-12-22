//! Zadania skarbca i rutyn, które nadzorca wykonuje w tle: archiwum briefów, kompilacja skarbca i automatyczne
//! włączanie rutyn po podłączeniu mózgu.

use std::fs;
use std::path::{Path, PathBuf};

use chrono::{Local, LocalResult, TimeZone};
use serde_json::Value;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, prawdziwa, wczytaj_json};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::nadzorca::{self, WynikPoleceniaKompilacji};
use jarvo_logika_instalacji::srodowisko;
use jarvo_logika_wiedzy::wiedza_cli;

const KOMPILACJA_NOC: (u32, u32) = (3, 10);
const SZKIC_SPOKOJ_S: i64 = 5 * 60;
const SZKIC_NAJSTARSZY_S: i64 = 15 * 60;
const KOMPILACJA_PO_AWARII_S: f64 = 15.0 * 60.0;

fn python_hermesa(u: &Uklad) -> Option<PathBuf> {
    let checkout = wiedza_cli::checkout(u)?;
    let python = srodowisko::hermes_python(&checkout);
    python.is_file().then_some(python)
}

fn stan_rutyn(u: &Uklad) -> Result<Value, Blad> {
    let plik = wiedza_cli::profil(u).join("cron").join("jobs.json");
    let app = crate::katalog_aplikacji(u);
    let ids = wiedza_cli::rutyny_ids(&app)?;
    wiedza_cli::stan_rutyn_z_danych(&plik, &ids)
}

pub(crate) fn rutyny_czekaja(u: &Uklad) -> Result<bool, Blad> {
    let r = stan_rutyn(u)?;
    let lista = r.get("lista").and_then(Value::as_array).cloned().unwrap_or_default();
    let mut jest = Vec::new();
    for x in lista {
        if x.get("jest").is_some_and(prawdziwa) {
            let wlaczona = x.get("wlaczona").is_some_and(prawdziwa);
            let biegla = x.get("biegla").is_some_and(prawdziwa);
            if wlaczona || biegla {
                return Ok(false);
            }
            jest.push(x);
        }
    }
    if jest.is_empty() {
        return Ok(false);
    }
    let zapis = wczytaj_json(&wiedza_cli::stan_skarbca(u).join("rutyny.json"));
    Ok(match &zapis {
        Value::Object(mapa) => !mapa.contains_key("wlaczone"),
        _ => true,
    })
}

fn mtime_f64(meta: &fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(std::time::UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => 0.0,
    }
}

fn stan_kompilacji(stan: &Path) -> (f64, bool) {
    let p = stan.join("wiedza-kompilacja.json");
    let dane = match przenosne::czytaj_tekst(&p, przenosne::Kodowanie::Utf8, 1)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        Some(Value::Object(m)) => m,
        _ => return (0.0, false),
    };
    let ostatnia = match dane.get("ostatnia") {
        Some(v) if prawdziwa(v) => float_json(v).unwrap_or(0.0),
        _ => 0.0,
    };
    let przerwana = match dane.get("raport") {
        Some(Value::Object(r)) => r.get("przerwana").is_some_and(prawdziwa),
        _ => false,
    };
    (ostatnia, przerwana)
}

fn ostatnia_noc(teraz: f64) -> f64 {
    let sek = teraz.floor() as i64;
    let nanos = ((teraz - teraz.floor()) * 1_000_000_000.0)
        .round()
        .clamp(0.0, 999_999_999.0) as u32;
    let chwila = match Local.timestamp_opt(sek, nanos) {
        LocalResult::Single(c) => c,
        LocalResult::Ambiguous(c, _) => c,
        LocalResult::None => return 0.0,
    };
    let mut noc = chwila
        .date_naive()
        .and_hms_opt(KOMPILACJA_NOC.0, KOMPILACJA_NOC.1, 0)
        .unwrap_or_else(|| chwila.naive_local());
    if noc > chwila.naive_local() {
        noc -= chrono::Duration::days(1);
    }
    match Local.from_local_datetime(&noc) {
        LocalResult::Single(t) => t.timestamp() as f64,
        LocalResult::Ambiguous(a, _) => a.timestamp() as f64,
        LocalResult::None => noc.and_utc().timestamp() as f64,
    }
}

fn pora_kompilacji_skarbca(skarbiec: &Path, stan: &Path, teraz: f64) -> Result<bool, Blad> {
    let skrzynka = skarbiec.join("skrzynka");
    let mut czasy = Vec::new();
    if skrzynka.is_dir()
        && let Ok(wpisy) = fs::read_dir(&skrzynka)
    {
        for w in wpisy.flatten() {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            if !nazwa.ends_with(".md") {
                continue;
            }
            let Ok(meta) = fs::metadata(w.path()) else {
                continue;
            };
            if meta.is_file() {
                czasy.push(mtime_f64(&meta));
            }
        }
    }
    if czasy.is_empty() {
        return Ok(false);
    }
    let (ostatnia, przerwana) = stan_kompilacji(stan);
    if ostatnia < ostatnia_noc(teraz) {
        return Ok(true);
    }
    if przerwana && teraz - ostatnia < KOMPILACJA_PO_AWARII_S {
        return Ok(false);
    }
    let najnowszy = czasy.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let najstarszy = czasy.iter().copied().fold(f64::INFINITY, f64::min);
    Ok(teraz - najnowszy >= SZKIC_SPOKOJ_S as f64 || teraz - najstarszy >= SZKIC_NAJSTARSZY_S as f64)
}

pub(crate) fn pora_kompilacji(u: &Uklad) -> Result<bool, Blad> {
    if !(wiedza_cli::skarbiec(u).is_dir()
        && wiedza_cli::profil(u).is_dir()
        && srodowisko::biezace(u).get("app").is_some_and(prawdziwa)
        && python_hermesa(u).is_some())
    {
        return Ok(false);
    }
    pora_kompilacji_skarbca(
        &wiedza_cli::skarbiec(u),
        &wiedza_cli::stan_skarbca(u),
        nadzorca::teraz_epoch(),
    )
}

pub(crate) fn polecenie_kompilacji(u: &Uklad, env: &[(String, String)]) -> Result<WynikPoleceniaKompilacji, Blad> {
    let app = crate::katalog_aplikacji(u);
    let Some(python) = python_hermesa(u) else {
        return Err(Blad::komunikat(
            Rodzaj::BrakDomu,
            "brak środowiska Hermesa: uruchom instalację ponownie",
        ));
    };
    let argumenty = vec!["--profil".to_owned(), wiedza_cli::PROFIL.to_owned()];
    let argv = jarvo_logika_instalacji::wywolania::kompilacja(
        &python,
        &app,
        &wiedza_cli::skarbiec(u),
        &wiedza_cli::stan_skarbca(u),
        &argumenty,
    );
    let env_val = wiedza_cli::srodowisko_z_modelem(u, &crate::env_value_z_par(env))?;
    let env_pary = crate::pary_z_value(&env_val);
    let cwd = wiedza_cli::checkout(u).filter(|c| c.is_dir());
    Ok((argv, env_pary, cwd))
}

pub(crate) fn opis_kompilacji(u: &Uklad, kod: i32) -> Result<String, Blad> {
    Ok(wiedza_cli::opis_kompilacji(u, i64::from(kod)))
}

fn env_dla_hermesa(u: &Uklad, env: &[(String, String)]) -> Result<Value, Blad> {
    let mut wartosc = srodowisko::srodowisko(u, &crate::env_value_z_par(env), None, None, None)?;
    if let Value::Object(mapa) = &mut wartosc {
        mapa.remove("HERMES_YOLO_MODE");
    }
    Ok(wartosc)
}

fn oauth_provider(provider: &str) -> bool {
    matches!(
        provider,
        "openai-codex" | "nous" | "xai-oauth" | "qwen-oauth" | "google-gemini-cli" | "copilot" | "spotify"
    ) || provider.ends_with("-oauth")
}

fn klucze_dostawcy(provider: &str) -> Vec<String> {
    let znane: &[&str] = match provider {
        "openrouter" => &["OPENROUTER_API_KEY"],
        "commandcode" | "commandcode-anthropic" => &["COMMANDCODE_API_KEY"],
        "anthropic" => &["ANTHROPIC_API_KEY", "ANTHROPIC_TOKEN"],
        "openai" => &["OPENAI_API_KEY"],
        "gemini" => &["GEMINI_API_KEY", "GOOGLE_API_KEY"],
        "deepseek" => &["DEEPSEEK_API_KEY"],
        "xai" => &["XAI_API_KEY"],
        _ => &[],
    };
    if !znane.is_empty() {
        return znane.iter().map(|s| (*s).to_owned()).collect();
    }
    vec![format!("{}_API_KEY", provider.to_uppercase().replace('-', "_"))]
}

fn zmienna_obecna(profil: &Path, env_val: &Value, nazwy: &[String]) -> bool {
    if let Value::Object(mapa) = env_val {
        for nazwa in nazwy {
            if mapa
                .get(nazwa)
                .and_then(Value::as_str)
                .is_some_and(|v| !v.trim().is_empty())
            {
                return true;
            }
        }
    }
    let Ok(tekst) = fs::read_to_string(profil.join(".env")) else {
        return false;
    };
    for linia in tekst.lines() {
        let mut s = linia.trim();
        if let Some(reszta) = s.strip_prefix("export ") {
            s = reszta.trim_start();
        }
        if s.starts_with('#') {
            continue;
        }
        let Some((klucz, wartosc)) = s.split_once('=') else {
            continue;
        };
        let klucz = klucz.trim();
        if !nazwy.iter().any(|n| n.as_str() == klucz) {
            continue;
        }
        let wartosc = wartosc.trim().trim_matches(|c| c == '\'' || c == '"').trim();
        if !wartosc.is_empty() {
            return true;
        }
    }
    false
}

fn wciecie_yaml(linia: &str) -> usize {
    linia.chars().take_while(|c| *c == ' ' || *c == '\t').count()
}

fn wartosc_yaml(tekst: &str) -> String {
    tekst
        .split('#')
        .next()
        .unwrap_or("")
        .trim()
        .trim_matches(|c| c == '\'' || c == '"')
        .trim()
        .to_owned()
}

fn bool_yaml(tekst: &str) -> bool {
    let raw = tekst.split('#').next().unwrap_or("").trim();
    if raw.starts_with('\'') || raw.starts_with('"') {
        return !raw.trim_matches(|c| c == '\'' || c == '"').trim().is_empty();
    }
    let v = raw.to_lowercase();
    !matches!(v.as_str(), "false" | "no" | "off" | "0" | "null" | "~" | "")
}

fn lokalny_ai_z_configu(tekst: &str) -> Option<(bool, String)> {
    let linie: Vec<&str> = tekst.lines().collect();
    let mut i = 0usize;
    while i < linie.len() {
        let linia = linie[i];
        let bez = linia.trim();
        if bez.is_empty() || bez.starts_with('#') {
            i += 1;
            continue;
        }
        if wciecie_yaml(linia) != 0 || bez.split('#').next().unwrap_or("").trim() != "providers:" {
            i += 1;
            continue;
        }
        i += 1;
        while i < linie.len() {
            let linia = linie[i];
            let bez = linia.trim();
            if bez.is_empty() || bez.starts_with('#') {
                i += 1;
                continue;
            }
            let indent = wciecie_yaml(linia);
            if indent == 0 {
                return None;
            }
            let Some(wartosc) = bez.strip_prefix("local-ai:") else {
                i += 1;
                continue;
            };
            let inline = wartosc.trim();
            if inline.starts_with('{') && inline.ends_with('}') {
                let mut enabled = true;
                let mut base_url = String::new();
                for czesc in inline[1..inline.len() - 1].split(',') {
                    let Some((k, v)) = czesc.split_once(':') else {
                        continue;
                    };
                    match k.trim() {
                        "enabled" => enabled = bool_yaml(v),
                        "base_url" => base_url = wartosc_yaml(v),
                        _ => {}
                    }
                }
                return Some((enabled, base_url));
            }
            let lokalny_indent = indent;
            let mut enabled = true;
            let mut base_url = String::new();
            i += 1;
            while i < linie.len() {
                let linia = linie[i];
                let bez = linia.trim();
                if bez.is_empty() || bez.starts_with('#') {
                    i += 1;
                    continue;
                }
                if wciecie_yaml(linia) <= lokalny_indent {
                    break;
                }
                if let Some(wartosc) = bez.strip_prefix("enabled:") {
                    enabled = bool_yaml(wartosc);
                } else if let Some(wartosc) = bez.strip_prefix("base_url:") {
                    base_url = wartosc_yaml(wartosc);
                }
                i += 1;
            }
            return Some((enabled, base_url));
        }
        return None;
    }
    None
}

fn mozg_podlaczony(u: &Uklad, env_val: &Value) -> Result<bool, Blad> {
    let Some(checkout) = wiedza_checkout(u) else {
        return Ok(false);
    };
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Ok(false);
    }
    let app = crate::katalog_aplikacji(u);
    let plik = app.join("hq").join("plugin").join("aplikacja.py");
    let profil = wiedza_cli::profil(u);
    if !plik.is_file() || !profil.is_dir() {
        return Ok(false);
    }
    let config = profil.join("config.yaml");
    let provider = jarvo_logika_instalacji::stan::z_yaml(&config, "model", "provider")
        .unwrap_or_default()
        .trim()
        .to_lowercase();
    if provider.is_empty() {
        return Ok(false);
    }
    let base_url = jarvo_logika_instalacji::stan::z_yaml(&config, "model", "base_url")
        .unwrap_or_default()
        .trim()
        .to_owned();
    if provider == "custom" {
        return Ok(!base_url.is_empty());
    }
    if provider == "local-ai" || provider == "custom:local-ai" {
        if !base_url.is_empty() {
            return Ok(true);
        }
        let tekst = fs::read_to_string(&config).unwrap_or_default();
        let Some((enabled, lokalny_base_url)) = lokalny_ai_z_configu(&tekst) else {
            return Ok(false);
        };
        return Ok(enabled && !lokalny_base_url.is_empty());
    }
    if oauth_provider(&provider) {
        return Ok(profil.join("auth.json").is_file());
    }
    Ok(zmienna_obecna(&profil, env_val, &klucze_dostawcy(&provider)))
}

fn wiedza_checkout(u: &Uklad) -> Option<PathBuf> {
    wiedza_cli::checkout(u)
}

fn przywroc_rutyny(plik: &Path, oryginal: Option<&[u8]>) -> Result<(), Blad> {
    match oryginal {
        Some(dane) => przenosne::zapisz_atomowo(plik, dane, None, 20),
        None => match fs::remove_file(plik) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Blad::systemu(e, plik)),
        },
    }
}

fn komunikat_z_procesu(stdout: &str, stderr: &str, kod: i32) -> String {
    let tekst = if stderr.trim().is_empty() { stdout } else { stderr };
    let linia = tekst.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or("");
    let linia = linia.strip_prefix("BŁĄD: ").unwrap_or(linia);
    if linia.is_empty() {
        format!("rutyny: kod {kod}")
    } else {
        linia.to_owned()
    }
}

fn przelacz_rutyny(u: &Uklad, env_val: &Value) -> Result<Value, Blad> {
    let plik = wiedza_cli::stan_skarbca(u).join("rutyny.json");
    let oryginal = fs::read(&plik).ok();
    let exe = std::env::current_exe().map_err(Blad::bez_sciezki)?;
    let argv = vec![
        exe.to_string_lossy().into_owned(),
        "--korzen".to_owned(),
        u.root.to_string_lossy().into_owned(),
        "rutyny".to_owned(),
        "on".to_owned(),
    ];
    let cwd = wiedza_cli::checkout(u).filter(|c| c.is_dir());
    let przerwanie = || Ok::<(), Blad>(());
    let wynik = match wiedza_cli::uruchom_hermesa::<Blad>(&argv, env_val, cwd.as_deref(), &przerwanie) {
        Ok(w) => w,
        Err(e) => {
            let _ = przywroc_rutyny(&plik, oryginal.as_deref());
            return Err(e);
        }
    };
    let tekst = fs::read_to_string(&plik).ok();
    let stan = tekst.and_then(|t| serde_json::from_str::<Value>(&t).ok());
    let Some(Value::Object(mut mapa)) = stan else {
        let _ = przywroc_rutyny(&plik, oryginal.as_deref());
        return Err(Blad::komunikat(
            Rodzaj::System,
            komunikat_z_procesu(&wynik.stdout, &wynik.stderr, wynik.returncode),
        ));
    };
    if mapa.get("wyniki").and_then(Value::as_object).is_none() {
        let _ = przywroc_rutyny(&plik, oryginal.as_deref());
        return Err(Blad::komunikat(
            Rodzaj::System,
            komunikat_z_procesu(&wynik.stdout, &wynik.stderr, wynik.returncode),
        ));
    }
    mapa.insert("powod".to_owned(), Value::String(wiedza_cli::POWOD_MOZGU.to_owned()));
    mapa.insert("reczne".to_owned(), Value::Bool(false));
    let ma_ok = mapa
        .get("wyniki")
        .and_then(Value::as_object)
        .is_some_and(|m| m.values().any(|v| v.as_str() == Some("ok")));
    let stan = Value::Object(mapa);
    if ma_ok {
        let katalog = wiedza_cli::stan_skarbca(u);
        fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        let tresc = format!("{}\n", dumps(&stan, false, false, Some(1)));
        przenosne::zapisz_atomowo(&plik, tresc.as_bytes(), None, 20)?;
    } else {
        przywroc_rutyny(&plik, oryginal.as_deref())?;
    }
    Ok(stan)
}

pub(crate) fn wlacz_po_mozgu(u: &Uklad, env: &[(String, String)]) -> Result<Option<Value>, Blad> {
    if !rutyny_czekaja(u)? {
        return Ok(None);
    }
    let env_val = env_dla_hermesa(u, env)?;
    if !mozg_podlaczony(u, &env_val)? {
        return Ok(None);
    }
    Ok(Some(przelacz_rutyny(u, &env_val)?))
}
