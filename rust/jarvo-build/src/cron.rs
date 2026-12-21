//! `build_cron` z `scripts/build.py`: `cron/jobs.yaml` → `cron/jobs.json` przez prawdziwe API crona Hermesa
//! w środowisku Hermesa (proces Pythona Hermesa z `--hermes-src`), jak w oryginale.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use serde_json::Value;

use jarvo_rdzen::blad::Blad;
use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::proces::tekst as tekst_procesu;
use jarvo_rdzen::srodowisko;

use crate::fleet::render_tokens;
use crate::util::{self, BladBudowy, Wynik, czytaj_tekst, parsuj_yaml, prawda, wyjscie};

const CRON_SNIPPET: &str = r#"
import json, os, shutil
from pathlib import Path
from cron import jobs as cj

specs = json.loads(os.environ["JARVO_CRON_JOBS"])
home = Path(os.environ["HERMES_HOME"])
with cj.use_cron_store(home):
    for s in specs:
        job = cj.create_job(
            prompt=s.get("prompt"), schedule=s["schedule"], name=s.get("name"),
            deliver=s.get("deliver"), skills=s.get("skills"), script=s.get("script"),
            enabled_toolsets=s.get("enabled_toolsets"), no_agent=bool(s.get("no_agent", False)),
            reasoning_effort=s.get("reasoning_effort"), paused=bool(s.get("paused", False)),
            paused_reason=s.get("paused_reason"), model=s.get("model"), provider=s.get("provider"),
            attach_to_session=s.get("attach_to_session"),
        )
        stable = s["id"]
        records = cj.load_jobs()
        for rec in records:
            if rec.get("id") == job["id"]:
                rec["id"] = stable
        cj.save_jobs(records, replace=True)
store = home / "cron" / "jobs.json"
out = Path(os.environ["JARVO_CRON_OUT"])
out.parent.mkdir(parents=True, exist_ok=True)
shutil.copy2(store, out)
"#;

static LICZNIK_TMP: AtomicU64 = AtomicU64::new(0);

struct KatalogTymczasowy(PathBuf);

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

fn utworz_katalog_tymczasowy() -> Wynik<KatalogTymczasowy> {
    let baza = std::env::temp_dir();
    let pid = std::process::id();
    let czas = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let mut ostatni = baza.clone();
    for _ in 0..100 {
        let n = LICZNIK_TMP.fetch_add(1, Ordering::Relaxed);
        let kandydat = baza.join(format!("jarvo_cron_{pid}_{czas:x}_{n}"));
        match fs::create_dir(&kandydat) {
            Ok(()) => return Ok(KatalogTymczasowy(kandydat)),
            Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => ostatni = kandydat,
            Err(e) => return Err(BladBudowy::Rdzen(Blad::systemu(e, &kandydat))),
        }
    }
    Err(BladBudowy::Rdzen(Blad::systemu(
        std::io::Error::new(std::io::ErrorKind::AlreadyExists, "zajęty katalog tymczasowy"),
        &ostatni,
    )))
}

/// Python środowiska Hermesa: `JARVO_HERMES_PYTHON` z otoczenia (jak w oryginale), a bez niego Python
/// z checkoutu Hermesa (`srodowisko::hermes_python`), na końcu `python3`/`python` z PATH.
fn python_hermesa(hermes_src: &Path) -> PathBuf {
    if let Some(py) = std::env::var_os("JARVO_HERMES_PYTHON").filter(|v| !v.is_empty()) {
        return PathBuf::from(py);
    }
    let venv = srodowisko::hermes_python(hermes_src);
    if venv.is_file() {
        return venv;
    }
    PathBuf::from(if cfg!(windows) { "python" } else { "python3" })
}

/// `os.pathsep.join([str(hermes_src), os.environ.get("PYTHONPATH", "")])`.
fn pythonpath_hermesa(hermes_src: &Path) -> String {
    let separator = if cfg!(windows) { ';' } else { ':' };
    let stare = std::env::var("PYTHONPATH").unwrap_or_default();
    format!("{}{separator}{stare}", hermes_src.to_string_lossy())
}

/// `build_cron(agent_dir, out_dir, tokens, hermes_src)`: liczba zadań albo błąd (SystemExit po polsku).
pub fn zbuduj_cron(
    agent_dir: &Path,
    out_dir: &Path,
    tokeny: &[(String, String)],
    hermes_src: Option<&Path>,
) -> Wynik<i64> {
    let src = agent_dir.join("cron").join("jobs.yaml");
    if !src.exists() {
        return Ok(0);
    }
    let tekst = czytaj_tekst(&src)?;
    let spec = parsuj_yaml(&render_tokens(&tekst, tokeny))?;
    let jobs = util::pole(&spec, "jobs")
        .filter(|v| prawda(v))
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    if !prawda(&jobs) {
        return Ok(0);
    }
    let Some(hermes_src) = hermes_src else {
        return wyjscie("Budowa crona wymaga --hermes-src (API crona Hermesa waliduje harmonogramy).");
    };
    let payload = dumps(&jobs, false, false, None);
    let katalog = utworz_katalog_tymczasowy()?;
    let out_path = out_dir.join("cron").join("jobs.json");
    let out_tekst = out_path.to_string_lossy().into_owned();
    let python = python_hermesa(hermes_src);
    let mut cmd = Command::new(&python);
    cmd.arg("-c")
        .arg(CRON_SNIPPET)
        .env("HERMES_HOME", &katalog.0)
        .env("JARVO_CRON_JOBS", &payload)
        .env("JARVO_CRON_OUT", &out_tekst)
        .env("PYTHONPATH", pythonpath_hermesa(hermes_src));
    let wynik = cmd
        .output()
        .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &python)))?;
    if !wynik.status.success() {
        let stdout = tekst_procesu(&wynik.stdout);
        let stderr = tekst_procesu(&wynik.stderr);
        let nazwa_agenta = agent_dir
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_default();
        return wyjscie(format!(
            "Budowa crona dla {nazwa_agenta} nie powiodła się:\n{stdout}\n{stderr}"
        ));
    }
    let liczba = match &jobs {
        Value::Array(a) => a.len(),
        Value::Object(o) => o.len(),
        Value::String(s) => s.chars().count(),
        _ => 0,
    };
    Ok(liczba as i64)
}
