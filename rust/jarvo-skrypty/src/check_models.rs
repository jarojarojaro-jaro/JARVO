//! Natywne wejście skryptu `check-models.py`: sprawdzenie modeli floty i sędziów evals u dostawcy.
//!
//! Logika jest portem `scripts/check-models.py` (wyrocznia 0a30e08f) na `jarvo_build::fleet`
//! i `jarvo_rdzen::fundament::siec`. Moduł wypisuje identyczny stdout i stderr oraz zwraca kod wyjścia.

use std::collections::HashMap;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, Env};
use jarvo_rdzen::Blad;
use jarvo_rdzen::fundament::json::{
    dumps, float_json, prawdziwa, repr_float, tekst_pythona, typ_pythona, zaokraglij,
};
use jarvo_rdzen::fundament::siec::Klient;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::system;

const URL_OPENROUTER: &str = "https://openrouter.ai/api/v1/models";
const URL_COMMANDCODE: &str = "https://api.commandcode.ai/provider/v1/models";

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Wyjatek { klasa: String, tekst: String },
    WyjatekZKontekstem {
        kontekst_klasa: String,
        kontekst_tekst: String,
        klasa: String,
        tekst: String,
    },
}

impl BladSkryptu {
    fn z_rdzenia(blad: Blad) -> Self {
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

    fn z_budowy(blad: BladBudowy) -> Self {
        match blad {
            BladBudowy::SystemExit(komunikat) => BladSkryptu::SystemExit(komunikat),
            BladBudowy::Rdzen(blad) => BladSkryptu::z_rdzenia(blad),
        }
    }

    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(komunikat) => {
            wypisz_stderr(&format!("{komunikat}\n"));
        }
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
        }
        BladSkryptu::WyjatekZKontekstem {
            kontekst_klasa,
            kontekst_tekst,
            klasa,
            tekst,
        } => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {kontekst_klasa}: {kontekst_tekst}\nTraceback (most recent call last):\n  {klasa}: {tekst}\n"
            ));
        }
    }
    1
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return system::pathlib(&v);
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("vendor").join("skills.lock.yaml").is_file()
            || p.join("scripts").join("check-models.py").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
    }
    PathBuf::from(".")
}

fn env_procesu() -> Env {
    let pary: Vec<(String, String)> = std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Env::z_par(&pary)
}

fn url_dostawcy(provider: &str) -> Option<&'static str> {
    match provider {
        "openrouter" => Some(URL_OPENROUTER),
        "commandcode" | "commandcode-anthropic" => Some(URL_COMMANDCODE),
        _ => None,
    }
}

fn prefiks_errno() -> &'static str {
    if cfg!(windows) { "WinError" } else { "Errno" }
}

/// Błąd `urllib.request.urlopen` z łańcuchem wyjątku, jak Python: `socket.gaierror`/`OSError` → `URLError`.
fn blad_urlopen(tekst: &str) -> BladSkryptu {
    let mala = tekst.to_lowercase();
    let (kontekst_klasa, kontekst_tekst, urlopen) =
        if mala.contains("name or service not known")
            || mala.contains("failed to lookup address information")
            || mala.contains("no address associated")
        {
            let (kod, opis) = if cfg!(windows) {
                (11001, "getaddrinfo failed")
            } else if mala.contains("no address associated") {
                (-5, "No address associated with hostname")
            } else {
                (-2, "Name or service not known")
            };
            (
                "socket.gaierror".to_owned(),
                format!("[{} {kod}] {opis}", prefiks_errno()),
                format!("<urlopen error [{} {kod}] {opis}>", prefiks_errno()),
            )
        } else if mala.contains("temporary failure in name resolution") {
            let (kod, opis) = if cfg!(windows) {
                (11002, "getaddrinfo failed")
            } else {
                (-3, "Temporary failure in name resolution")
            };
            (
                "socket.gaierror".to_owned(),
                format!("[{} {kod}] {opis}", prefiks_errno()),
                format!("<urlopen error [{} {kod}] {opis}>", prefiks_errno()),
            )
        } else if mala.contains("connection refused") {
            let kod = if cfg!(windows) { 10061 } else { 111 };
            let opis = if cfg!(windows) {
                "No connection could be made because the target machine actively refused it"
            } else {
                "Connection refused"
            };
            (
                "ConnectionRefusedError".to_owned(),
                format!("[{} {kod}] {opis}", prefiks_errno()),
                format!("<urlopen error [{} {kod}] {opis}>", prefiks_errno()),
            )
        } else if mala.contains("timed out") || mala.contains("timeout") {
            (
                "TimeoutError".to_owned(),
                "timed out".to_owned(),
                "<urlopen error timed out>".to_owned(),
            )
        } else {
            return BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {tekst}>"));
        };
    BladSkryptu::WyjatekZKontekstem {
        kontekst_klasa,
        kontekst_tekst,
        klasa: "urllib.error.URLError".to_owned(),
        tekst: urlopen,
    }
}

fn fetch(url: &str) -> Result<HashMap<String, Value>, BladSkryptu> {
    let klient = Klient::z_limitem(Duration::from_secs(30))
        .map_err(|e| BladSkryptu::wyjatek("urllib.error.URLError", format!("<urlopen error {e}>")))?;
    let naglowki = [("Accept".to_owned(), "application/json".to_owned())];
    let odp = klient
        .odpowiedz(url, "jarvo-check-models/1.0", &naglowki, 0)
        .map_err(|tekst| blad_urlopen(&tekst))?;
    let status = odp.status();
    if status >= 400 {
        let powod = odp.status_text().to_owned();
        return Err(BladSkryptu::wyjatek(
            "urllib.error.HTTPError",
            format!("HTTP Error {status}: {powod}"),
        ));
    }
    let mut dane = Vec::new();
    odp.into_reader()
        .read_to_end(&mut dane)
        .map_err(|e| blad_urlopen(&e.to_string()))?;
    let dane = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&dane);
    let wartosc: Value = serde_json::from_slice(dane)
        .map_err(|e| BladSkryptu::wyjatek("json.decoder.JSONDecodeError", e.to_string()))?;
    let korzen = wartosc.as_object().ok_or_else(|| {
        BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(&wartosc)),
        )
    })?;
    let lista = korzen
        .get("data")
        .ok_or_else(|| BladSkryptu::wyjatek("KeyError", "'data'"))?;
    let lista = lista.as_array().ok_or_else(|| {
        BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(lista)),
        )
    })?;
    let mut modele = HashMap::new();
    for element in lista {
        let wpis = element.as_object().ok_or_else(|| {
            BladSkryptu::wyjatek(
                "TypeError",
                format!("'{}' object is not subscriptable", typ_pythona(element)),
            )
        })?;
        let id = wpis
            .get("id")
            .ok_or_else(|| BladSkryptu::wyjatek("KeyError", "'id'"))?;
        if let Some(id) = id.as_str() {
            modele.insert(id.to_owned(), element.clone());
        }
    }
    Ok(modele)
}

#[derive(Debug)]
struct WpisRaportu {
    tier: String,
    model: Value,
    exists: bool,
    context: Value,
    usd_in: Option<f64>,
    usd_out: Option<f64>,
}

fn przelicz_cene(wartosc: Option<&Value>) -> Result<Option<f64>, BladSkryptu> {
    let Some(wartosc) = wartosc else {
        return Ok(None);
    };
    if !prawdziwa(wartosc) {
        return Ok(None);
    }
    let liczba = float_json(wartosc).map_err(BladSkryptu::z_rdzenia)?;
    Ok(Some(zaokraglij(liczba * 1e6, 3)))
}

fn zbuduj_wpis(tier: String, model: Value, m: Option<&Value>) -> Result<WpisRaportu, BladSkryptu> {
    let exists = m.is_some();
    let mapa = match m {
        None => None,
        Some(v) if !prawdziwa(v) => None,
        Some(Value::Object(mapa)) => Some(mapa),
        Some(inne) => {
            return Err(BladSkryptu::wyjatek(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let context = mapa
        .and_then(|m| m.get("context_length"))
        .cloned()
        .unwrap_or(Value::Null);
    let pricing = mapa
        .and_then(|m| m.get("pricing"))
        .cloned()
        .unwrap_or_else(|| Value::Object(Map::new()));
    let ceny = match &pricing {
        Value::Object(m) => m,
        inne => {
            return Err(BladSkryptu::wyjatek(
                "AttributeError",
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ));
        }
    };
    let usd_in = przelicz_cene(ceny.get("prompt"))?;
    let usd_out = przelicz_cene(ceny.get("completion"))?;
    Ok(WpisRaportu {
        tier,
        model,
        exists,
        context,
        usd_in,
        usd_out,
    })
}

fn json_napis(s: &str) -> String {
    dumps(&Value::String(s.to_owned()), true, false, None).replace('\u{7f}', "\\u007f")
}

fn json_wartosc(v: &Value) -> String {
    dumps(v, true, false, None).replace('\u{7f}', "\\u007f")
}

fn json_float(f: f64) -> String {
    if f.is_nan() {
        "NaN".to_owned()
    } else if f.is_infinite() {
        if f.is_sign_negative() {
            "-Infinity".to_owned()
        } else {
            "Infinity".to_owned()
        }
    } else {
        repr_float(f)
    }
}

fn str_float(f: f64) -> String {
    if f.is_nan() {
        "nan".to_owned()
    } else if f.is_infinite() {
        if f.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        }
    } else {
        repr_float(f)
    }
}

fn raport_json(report: &[WpisRaportu]) -> String {
    if report.is_empty() {
        return "[]".to_owned();
    }
    let mut out = String::from("[\n");
    for (i, r) in report.iter().enumerate() {
        out.push_str(" {\n");
        out.push_str(&format!("  \"tier\": {},\n", json_napis(&r.tier)));
        out.push_str(&format!("  \"model\": {},\n", json_wartosc(&r.model)));
        out.push_str(&format!(
            "  \"exists\": {},\n",
            if r.exists { "true" } else { "false" }
        ));
        out.push_str(&format!("  \"context\": {},\n", json_wartosc(&r.context)));
        let wej = r.usd_in.map(json_float).unwrap_or_else(|| "null".to_owned());
        let wyj = r.usd_out.map(json_float).unwrap_or_else(|| "null".to_owned());
        out.push_str(&format!("  \"usd_per_mtok_in\": {wej},\n"));
        out.push_str(&format!("  \"usd_per_mtok_out\": {wyj}\n"));
        out.push_str(" }");
        if i + 1 < report.len() {
            out.push(',');
        }
        out.push('\n');
    }
    out.push(']');
    out
}

fn raport_tekst(report: &[WpisRaportu]) -> String {
    let mut out = String::new();
    for r in report {
        let mark = if r.exists { "✓" } else { "✗ BRAK" };
        let extra = if r.exists {
            let mut tekst = format!("  ctx {}", tekst_pythona(&r.context));
            if let Some(wej) = r.usd_in {
                let wyj = match r.usd_out {
                    Some(wartosc) => str_float(wartosc),
                    None => "None".to_owned(),
                };
                tekst.push_str(&format!(", ${}/{wyj} za 1M tok", str_float(wej)));
            }
            tekst
        } else {
            String::new()
        };
        out.push_str(&format!(
            "{mark} {:<9} {}{}\n",
            r.tier,
            tekst_pythona(&r.model),
            extra
        ));
    }
    out
}

fn uruchom_wewnetrznie(argv: &[String]) -> Result<i32, BladSkryptu> {
    let repo = korzen_repo();
    let mut env = env_procesu();
    let mut log = |tekst: &str| -> Result<(), Blad> {
        wypisz_stderr(&format!("{tekst}\n"));
        Ok(())
    };
    let mut fleet = fleet::load_fleet(&repo, &env, None, None, &mut log).map_err(BladSkryptu::z_budowy)?;
    fleet
        .apply_model_overrides(&mut env)
        .map_err(BladSkryptu::z_budowy)?;
    let provider = fleet.provider();
    let url = url_dostawcy(&provider);
    let mut pobrane: Vec<HashMap<String, Value>> = Vec::new();
    let mut checks: Vec<(String, Value, usize)> = Vec::new();
    let mut indeks_dostawcy: Option<usize> = None;
    if let Some(url) = url {
        let idx = pobrane.len();
        pobrane.push(fetch(url)?);
        indeks_dostawcy = Some(idx);
        for (tier, model) in fleet.tiers() {
            checks.push((tier, model, idx));
        }
    } else {
        wypisz_stdout(&format!(
            "· {provider}: brak publicznej listy modeli, pomijam sprawdzanie poziomów\n"
        ));
    }

    let evals_val = fleet.raw.get("evals").cloned().unwrap_or(Value::Null);
    let evals_obj = if prawdziwa(&evals_val) {
        match evals_val {
            Value::Object(mapa) => Some(mapa),
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        None
    };
    let judges_val = evals_obj
        .as_ref()
        .and_then(|m| m.get("judges"))
        .cloned()
        .unwrap_or(Value::Null);
    let judges: Vec<Value> = if prawdziwa(&judges_val) {
        match judges_val {
            Value::Array(lista) => lista,
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    format!("'{}' object is not iterable", typ_pythona(&inne)),
                ));
            }
        }
    } else {
        Vec::new()
    };
    if !judges.is_empty() {
        let idx = if provider == "openrouter" {
            match indeks_dostawcy {
                Some(idx) => idx,
                None => return Err(BladSkryptu::wyjatek("RuntimeError", "brak listy modeli OpenRoutera")),
            }
        } else {
            let idx = pobrane.len();
            pobrane.push(fetch(URL_OPENROUTER)?);
            idx
        };
        for model in judges {
            checks.push(("sędzia".to_owned(), model, idx));
        }
        let proposer = evals_obj
            .as_ref()
            .and_then(|m| m.get("proposer"))
            .cloned()
            .unwrap_or(Value::Null);
        if prawdziwa(&proposer) {
            checks.push(("kuźnia".to_owned(), proposer, idx));
        }
    }

    let mut report: Vec<WpisRaportu> = Vec::with_capacity(checks.len());
    let mut missing = 0usize;
    for (tier, model, idx) in checks {
        let modele = &pobrane[idx];
        let m = match &model {
            Value::String(klucz) => modele.get(klucz),
            _ => None,
        };
        let wpis = zbuduj_wpis(tier, model, m)?;
        if !wpis.exists {
            missing += 1;
        }
        report.push(wpis);
    }
    if argv.iter().any(|a| a == "--json") {
        wypisz_stdout(&format!("{}\n", raport_json(&report)));
    } else {
        wypisz_stdout(&raport_tekst(&report));
    }
    Ok(if missing > 0 { 1 } else { 0 })
}

/// Uruchamia `check-models.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `check-models.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    match uruchom_wewnetrznie(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
