//! Testy komend mowy floty bez pobierania modeli. Przypadki i oczekiwania są po stronie Rusta.

use serde_json::Value;
use std::path::Path;
use std::process::{Command, Output};

pub(super) fn repo() -> &'static Path {
    Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap()
}

fn python() -> Command {
    let mut cmd = Command::new(if cfg!(windows) { "python" } else { "python3" });
    cmd.arg("-B")
        .env_remove("HERMES_HOME")
        .env_remove("JARVO_REPO")
        .env_remove("JARVO_STT_LOCK")
        .env_remove("PYTHONIOENCODING")
        .env("HF_HUB_OFFLINE", "1");
    cmd
}

pub(super) fn cli(nazwa: &str) -> Command {
    let mut cmd = python();
    cmd.env("PYTHONUTF8", "0").arg(repo().join("infra/bin").join(nazwa));
    cmd
}

// Adapter tylko dla funkcji skryptów bez osobnego wejścia CLI. Dane przechodzą jako JSON.
pub(super) fn modul(nazwa: &str, kod: &str, dane: Value) -> Command {
    let mut cmd = python();
    let wstep = r#"import importlib.machinery, importlib.util, json, os, sys
from pathlib import Path
from types import SimpleNamespace
loader = importlib.machinery.SourceFileLoader('mowa', sys.argv[1])
m = importlib.util.module_from_spec(importlib.util.spec_from_loader('mowa', loader))
sys.modules['mowa'] = m
loader.exec_module(m)
x = json.loads(sys.argv[2])
def wynik(v): print(json.dumps(v, default=str))"#;
    cmd.args(["-X", "utf8", "-c"])
        .arg(format!("{wstep}\n{kod}"))
        .arg(repo().join("infra/bin").join(nazwa))
        .arg(dane.to_string());
    cmd
}

pub(super) fn sukces(w: &Output) -> &str {
    assert!(w.status.success(), "{w:?}");
    std::str::from_utf8(&w.stdout).unwrap()
}

pub(super) fn wynik(cmd: &mut Command) -> Value {
    let w = cmd.output().unwrap();
    serde_json::from_str(sukces(&w)).unwrap()
}
