mod mowa;

use mowa::*;
use regex::Regex;
use serde_json::{Value, json};
use std::fs;
use std::io::{BufRead, BufReader};
use std::process::Stdio;
use std::sync::mpsc;
use std::time::Duration;
use tempfile::tempdir;

fn segment(start: f64, end: f64, tokens: &[&str], timestamps: &[f64]) -> Value {
    json!({"start":start,"end":end,"tokens":tokens,"timestamps":timestamps,"text":tokens.concat().trim()})
}

#[test]
fn slowa_z_tokenow_maja_czas_bezwzgledny() {
    let dane = segment(
        10.0,
        12.0,
        &[" Dzie", "ń", " dob", "ry", "."],
        &[0.0, 0.2, 0.5, 0.7, 0.9],
    );
    let v = wynik(&mut modul("jarvo-stt", "wynik(m.words(SimpleNamespace(**x)))", dane));
    assert_eq!(v, json!([[10.0, 10.5, "Dzień"], [10.5, 12.0, "dobry."]]));
}

#[test]
fn napisy_nie_przekraczaja_limitu_ani_segmentu() {
    let a = segment(
        0.0,
        3.0,
        &[" Proszę", " przygotować", " raport", " o", " konkurencji"],
        &[0.0, 0.5, 1.2, 1.8, 2.0],
    );
    let b = segment(5.0, 6.0, &[" Dzięki"], &[0.1]);
    let kod = "wynik(m.srt_lines([SimpleNamespace(**s) for s in x[0]], x[1]))";
    let v = wynik(&mut modul("jarvo-stt", kod, json!([[a, b], 20])));
    let linie = v.as_array().unwrap();
    let teksty: Vec<_> = linie.iter().map(|w| w[2].as_str().unwrap()).collect();
    assert_eq!(teksty, ["Proszę przygotować", "raport o konkurencji", "Dzięki"]);
    assert!(teksty.iter().all(|w| w.chars().count() <= 20));
    assert!((linie[1][0].as_f64().unwrap() - 1.2).abs() < 1e-6);
    assert!((linie[2][0].as_f64().unwrap() - 5.1).abs() < 1e-6);
}

#[test]
fn pauzy_wewnatrz_segmentu() {
    let dane = segment(10.0, 12.5, &[" Dzie", "ń", " dob", "ry"], &[0.0, 0.2, 1.5, 1.7]);
    let v = wynik(&mut modul("jarvo-stt", "wynik(m.spoken(SimpleNamespace(**x)))", dane));
    assert_eq!(v.as_array().unwrap().len(), 2);
    assert_eq!((&v[0][2], &v[1][2]), (&json!("Dzień"), &json!("dobry")));
    assert_eq!(v[0][0], 10.0);
    assert_eq!(v[1][0], 11.5);
    assert!(v[0][1].as_f64().unwrap() < 10.8 && v[1][1].as_f64().unwrap() <= 12.5);
}

#[test]
fn bez_tokenow_caly_segment_i_zaokraglenie_czasu() {
    let s = json!({"start":1.0,"end":2.5,"text":" Tak. ","tokens":null,"timestamps":null});
    let kod = "wynik([m.words(SimpleNamespace(**x[0])), m.srt_time(x[1])])";
    let v = wynik(&mut modul("jarvo-stt", kod, json!([s, 3723.4567])));
    assert_eq!(v, json!([[[1.0, 2.5, "Tak."]], "01:02:03,457"]));
}

#[test]
fn jedna_transkrypcja_naraz() {
    let t = tempdir().unwrap();
    let plik = t.path().join("jarvo-stt.lock");
    let blokada = fs::File::create(&plik).unwrap();
    blokada.lock().unwrap();
    let kod = "print('start', flush=True)\nwith m.jedna_naraz(x): print('druga', flush=True)";
    let mut proces = modul("jarvo-stt", kod, json!(plik))
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut linie = BufReader::new(proces.stdout.take().unwrap()).lines();
    assert_eq!(linie.next().unwrap().unwrap(), "start");
    let (tx, rx) = mpsc::channel();
    let odczyt = std::thread::spawn(move || tx.send(linie.next()).unwrap());
    let czeka = matches!(
        rx.recv_timeout(Duration::from_millis(500)),
        Err(mpsc::RecvTimeoutError::Timeout)
    );
    blokada.unlock().unwrap();
    if !czeka || !matches!(rx.recv_timeout(Duration::from_secs(30)), Ok(Some(Ok(w))) if w == "druga") {
        let _ = proces.kill();
        let _ = proces.wait();
        panic!("druga transkrypcja nie czekała na zwolnienie blokady lub nie ruszyła po nim");
    }
    odczyt.join().unwrap();
    assert!(proces.wait().unwrap().success());
    blokada.try_lock().unwrap();
}

#[test]
#[cfg(windows)]
fn msvcrt_ponawia_tylko_zajeta_blokade() {
    let t = tempdir().unwrap();
    let kod = r#"import errno, msvcrt
from unittest.mock import patch
lock = msvcrt.locking
calls = []
def locking(fd, mode, n):
    if mode == msvcrt.LK_LOCK and len(calls) < 2:
        calls.append(mode)
        raise OSError(getattr(errno, x[1]), 'zajęte')
    return lock(fd, mode, n)
with patch('msvcrt.locking', locking):
    try:
        with m.jedna_naraz(x[0]): wynik([len(calls), None])
    except OSError as e: wynik([len(calls), errno.errorcode[e.errno]])"#;
    let plik = t.path().join("jarvo-stt.lock");
    for (blad, oczekiwane) in [("EDEADLK", json!([2, null])), ("EBADF", json!([1, "EBADF"]))] {
        assert_eq!(wynik(&mut modul("jarvo-stt", kod, json!([plik, blad]))), oczekiwane);
    }
}

#[test]
fn wspolna_blokada_niezalezna_od_tmpdir() {
    let v = wynik(modul("jarvo-stt", "wynik(m.LOCK)", Value::Null).env("TMPDIR", "/gdzie/indziej"));
    if cfg!(windows) {
        assert_eq!(v, json!(std::env::temp_dir().join("jarvo-stt.lock")));
    } else {
        assert_eq!(v, "/tmp/jarvo-stt.lock");
    }
}

#[test]
fn blad_braku_nagrania_w_utf8() {
    let t = tempdir().unwrap();
    let nazwa = "nagranie_październik.ogg";
    let w = cli("jarvo-stt").arg(t.path().join(nazwa)).output().unwrap();
    assert_eq!(w.status.code(), Some(2));
    let err = std::str::from_utf8(&w.stderr).unwrap();
    assert!(err.contains("Brak pliku") && err.contains(nazwa));
}

fn yaml(plik: &str) -> Value {
    jarvo_build::yaml::parsuj(&fs::read_to_string(repo().join(plik)).unwrap()).unwrap()
}

#[test]
fn camoufox_zgodny_z_playwright_i_lokalne_asr() {
    let dane = fs::read_to_string(repo().join("infra/python/natywne/wejscia/narzedzia.in")).unwrap();
    assert!(Regex::new(r"(?m)^camoufox==[\d.]+$").unwrap().is_match(&dane));
    let pw = Regex::new(r"(?m)^playwright==1\.(\d+)\.\d+$").unwrap();
    assert!(pw.captures(&dane).unwrap()[1].parse::<u32>().unwrap() < 63);
    assert!(!dane.contains("faster-whisper") && dane.contains("onnx-asr"));
}

#[test]
fn manimgx_z_sumami_bez_manim_ce() {
    let kat = repo().join("infra/python");
    let lock = fs::read_to_string(kat.join("requirements-manimgx.txt")).unwrap();
    let lock = lock.replace("\r\n", "\n");
    let pin = Regex::new(r"(?m)^([a-z0-9-]+)==(\S+)(?: ;[^\\]*)? \\\n((?:    --hash=sha256:[0-9a-f]{64}(?: \\)?\n)+)")
        .unwrap();
    let paczki: Vec<_> = pin.captures_iter(&lock).collect();
    assert_eq!(
        paczki.len(),
        Regex::new(r"(?m)^[a-z0-9-]+==").unwrap().find_iter(&lock).count()
    );
    for nazwa in ["manimgx", "manimgx-fonts", "manimgx-fonts-cjk", "numpy", "pillow"] {
        assert!(paczki.iter().any(|p| &p[1] == nazwa), "{nazwa}");
    }
    let mg = paczki.iter().find(|p| &p[1] == "manimgx").unwrap();
    assert_eq!(&mg[2], "0.1.1");
    for suma in [
        "1afbccb6f5f27fa8e2ce27eb2c46d364afbbd559f35ae93d10b06f4f2db747a7",
        "26ecbdbaf99d35aa62e4a363fc64689c8b40383cc98b6e31bbfac05bdb74957c",
    ] {
        assert!(mg[3].contains(suma));
    }
    assert!(!paczki.iter().any(|p| &p[1] == "manim"));
    for wpis in fs::read_dir(kat.join("natywne/wejscia")).unwrap() {
        let p = wpis.unwrap().path();
        if p.extension().is_some_and(|e| e == "in") {
            assert!(!fs::read_to_string(p).unwrap().lines().any(|w| w.starts_with("manim==")));
        }
    }
    let tb = yaml("profiles/jarvo-wideo/toolbox.yaml");
    let mg = tb["tools"]
        .as_array()
        .unwrap()
        .iter()
        .find(|t| t["name"] == "manimgx")
        .unwrap();
    assert_eq!(mg["optional"], true);
    assert_eq!(mg["version"], "0.1.1");
    assert_eq!(mg["healthcheck"], "manimgx --version");
}

#[test]
fn node_wspolny_chromium_bez_ciezkich_paczek() {
    let pkg: Value = serde_json::from_slice(&fs::read(repo().join("infra/node/package.json")).unwrap()).unwrap();
    let deps = pkg["dependencies"].as_object().unwrap();
    for nazwa in ["@unlighthouse/cli", "critical", "agent-browser"] {
        assert!(!deps.contains_key(nazwa));
    }
    assert_eq!(pkg["overrides"]["dembrandt"]["playwright-core"], "$playwright-core");
}

#[test]
fn lokalne_chrome_i_stt_oraz_limity_zadan() {
    for agent in ["jarvo", "jarvo-sherlock", "jarvo-web", "jarvo-studio", "jarvo-wideo"] {
        let cfg = yaml(&format!("profiles/{agent}/config.yaml"));
        assert_eq!(cfg["browser"]["engine"], "auto", "{agent}");
        assert!(cfg["browser"].get("backend").is_none());
        assert_eq!(cfg["stt"]["provider"], "local_command", "{agent}");
        assert!(cfg["delegation"]["max_concurrent_children"].as_u64().unwrap() <= 3);
    }
    let host = yaml("profiles/_host/config.yaml");
    let max = host["kanban"]["max_in_progress"].as_u64().unwrap();
    assert!((1..=3).contains(&max));
    assert!(host["kanban"]["max_in_progress_per_profile"].as_u64().unwrap() <= max);
    assert_eq!(host["stt"]["provider"], "local_command");
}
