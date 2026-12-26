//! Natywne wejście `jarvo skrypt evals-wyniki`: trend, punkt odniesienia i porównanie dwóch przebiegów.
//!
//! Port 1:1 `jarvo skrypt evals-wyniki` na `crate::evalslib`, `jarvo_build::fleet`, `jarvo_argumenty::parsuj_skrypt`
//! i fundament. `prog` to `jarvo skrypt evals-wyniki`; argumenty bez nazwy programu.

use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, Env};
use jarvo_fundament::Blad;
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::system;

use crate::evalslib as ev;

const OPIS_CLI: &str = r#"Wyniki evals floty: trend, punkt odniesienia i porównanie dwóch przebiegów (docs/RSI.md §R0).

    jarvo skrypt evals-wyniki trend [--agent jarvo-web] [--n 8] [--json]
    jarvo skrypt evals-wyniki odniesienie --agent jarvo-web --przebieg 20261013-2210
    jarvo skrypt evals-wyniki porownaj <przebieg A> <przebieg B> --agent jarvo-web [--json]
    jarvo skrypt evals-wyniki porownaj odniesienie <przebieg B> --agent jarvo-web

Katalog wyników (--wyniki): domyślnie <dane>/jarvo/evals (JARVO_EVAL_RESULTS albo JARVO_DATA_DIR/evals),
inaczej evals/results w repo. Przebieg to nazwa katalogu <data> albo ścieżka do niego.
"#;

enum BladSkryptu {
    SystemExit(String),
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn z_rdzenia(blad: Blad) -> Self {
        let klasa = match &blad {
            Blad::Json { .. } => "json.decoder.JSONDecodeError".to_owned(),
            _ => nazwa_wyjatku_rdzenia(&blad),
        };
        BladSkryptu::Wyjatek {
            klasa,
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

    fn system_exit(komunikat: impl Into<String>) -> Self {
        BladSkryptu::SystemExit(komunikat.into())
    }
}

pub(crate) fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

pub(crate) fn wypisz_stderr(tekst: &str) {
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
    }
    1
}

pub(crate) fn env_fleet() -> Env {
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

/// `domyslne_wyniki()`: JARVO_EVAL_RESULTS, inaczej `<dane>/jarvo/evals` gdy istnieje, inaczej `<repo>/evals/results`.
fn domyslne_wyniki() -> Result<PathBuf, BladSkryptu> {
    if let Some(env) = std::env::var_os("JARVO_EVAL_RESULTS").filter(|v| !v.is_empty()) {
        return Ok(system::pathlib(env.as_os_str()));
    }
    let baza = if let Some(dane) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        system::pathlib(dane.as_os_str())
    } else {
        let katalog = ev::katalog_danych(None).map_err(BladSkryptu::z_budowy)?;
        zlacz(&katalog, "jarvo")
    };
    let prod = zlacz(&baza, "evals");
    if prod.is_dir() {
        return Ok(prod);
    }
    Ok(zlacz(&zlacz(&ev::korzen_repo(), "evals"), "results"))
}

/// `przebieg(wyniki, nazwa)`: istniejący katalog o tej nazwie albo `<wyniki>/<nazwa>`.
fn przebieg(wyniki: &Path, nazwa: &str) -> PathBuf {
    let p = system::pathlib(OsStr::new(nazwa));
    if p.is_dir() {
        p
    } else {
        zlacz(wyniki, nazwa)
    }
}

/// `rekordy(wyniki, nazwa, agent)`: rekordy scenariuszy z pliku albo wyjście `SystemExit`.
fn rekordy(wyniki: &Path, nazwa: &str, agent: &str) -> Result<Vec<Value>, BladSkryptu> {
    let path = if nazwa == "odniesienie" {
        system::pathlib(ev::odniesienie_path(wyniki, agent).as_os_str())
    } else {
        zlacz(&przebieg(wyniki, nazwa), &format!("{agent}.jsonl"))
    };
    if !path.is_file() {
        return Err(BladSkryptu::system_exit(format!(
            "Brak wyników: {}",
            tekst_sciezki(&path)
        )));
    }
    ev::wczytaj_przebieg(&path).map_err(BladSkryptu::z_budowy)
}

/// `fmt(x)`: `—` dla `None`, inaczej `f"{x:.2f}"` (błędy typu jak w Pythonie).
fn fmt_wartosci(v: &Value) -> Result<String, BladSkryptu> {
    match v {
        Value::Null => Ok("—".to_owned()),
        Value::Bool(b) => Ok(format!("{:.2}", if *b { 1.0 } else { 0.0 })),
        Value::Number(n) => {
            let f = n.as_f64().ok_or_else(|| {
                BladSkryptu::wyjatek("OverflowError", "int too large to convert to float")
            })?;
            let zapis = n.to_string();
            let zmiennoprzecinkowa = zapis.bytes().any(|b| matches!(b, b'.' | b'e' | b'E'));
            if f.is_infinite() && !zmiennoprzecinkowa {
                return Err(BladSkryptu::wyjatek(
                    "OverflowError",
                    "int too large to convert to float",
                ));
            }
            Ok(format!("{f:.2}"))
        }
        Value::String(_) => Err(BladSkryptu::wyjatek(
            "ValueError",
            "Unknown format code 'f' for object of type 'str'",
        )),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!(
                "unsupported format string passed to {}.__format__",
                typ_pythona(inne)
            ),
        )),
    }
}

pub(crate) fn pole_tekst(pola: &Map<String, Value>, klucz: &str) -> Option<String> {
    match pola.get(klucz) {
        Some(Value::String(s)) => Some(s.clone()),
        _ => None,
    }
}

/// Wartości opcji `action="append"`: `parsuj_skrypt` pilnuje składni i błędów, a tu zbieramy wszystkie wystąpienia
/// (także skrócone `--ag` i `--agent=…`) w kolejności.
pub(crate) fn zbierz_append(argv: &[String], flaga: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            break;
        }
        if arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, wartosc) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            if flaga.starts_with(nazwa) {
                if let Some(w) = wartosc {
                    out.push(w);
                } else if i + 1 < argv.len() {
                    out.push(argv[i + 1].clone());
                    i += 1;
                }
            }
        }
        i += 1;
    }
    out
}

pub(crate) fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

pub(crate) fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    domyslna: Value,
    wymagane: bool,
    pomoc: Option<&str>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

pub(crate) fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

pub(crate) fn podparser(prog: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn schemat_argumentow() -> Value {
    let trend = podparser(
        "jarvo skrypt evals-wyniki trend",
        vec![json!({
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--agent"], "agent", "str", json!([]), false, None),
                akcja_opcji(&["--n"], "n", "int", json!(8), false, None),
                akcja_flaga(&["--json"], "json", None)
            ]
        })],
    );
    let odniesienie = podparser(
        "jarvo skrypt evals-wyniki odniesienie",
        vec![json!({
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--agent"], "agent", "str", Value::Null, true, None),
                akcja_opcji(&["--przebieg"], "przebieg", "str", Value::Null, true, None)
            ]
        })],
    );
    let porownaj = podparser(
        "jarvo skrypt evals-wyniki porownaj",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("a"),
                    akcja_pozycyjna("b")
                ]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--agent"], "agent", "str", Value::Null, true, None),
                    akcja_flaga(&["--json"], "json", None)
                ]
            }),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt evals-wyniki",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "trend", "aliasy": [], "pomoc": null, "parser": trend},
                        {"nazwa": "odniesienie", "aliasy": [], "pomoc": null, "parser": odniesienie},
                        {"nazwa": "porownaj", "aliasy": [], "pomoc": null, "parser": porownaj}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--wyniki"], "wyniki", "str", Value::Null, false, None)
                ]
            }
        ]
    })
}

pub(crate) fn akcja_pozycyjna(dest: &str) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn uruchom_wewnetrznie(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(BladSkryptu::z_rdzenia(blad)),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("").to_owned();
    let wyniki = match pola.get("wyniki") {
        Some(Value::String(s)) => system::pathlib(OsStr::new(s)),
        _ => domyslne_wyniki()?,
    };

    if cmd == "trend" {
        let n = match pola.get("n") {
            Some(Value::Number(n)) => n
                .as_i64()
                .or_else(|| n.as_u64().map(|_| i64::MAX))
                .unwrap_or(8),
            _ => 8,
        };
        let mut agenci = zbierz_append(argv, "--agent");
        if agenci.is_empty() {
            let repo = ev::korzen_repo();
            let env = env_fleet();
            let mut log = |linia: &str| -> Result<(), Blad> {
                wypisz_stderr(&format!("{linia}\n"));
                Ok(())
            };
            let fleet = fleet::load_fleet(&repo, &env, None, None, &mut log)
                .map_err(BladSkryptu::z_budowy)?;
            agenci = fleet.aktywni().into_iter().map(|a| a.name).collect();
        }
        let mut dane = Map::new();
        for a in &agenci {
            let wpisy = ev::trend(&wyniki, a, n).map_err(BladSkryptu::z_budowy)?;
            dane.insert(a.clone(), Value::Array(wpisy));
        }
        if matches!(pola.get("json"), Some(Value::Bool(true))) {
            wypisz_stdout(&format!(
                "{}\n",
                dumps(&Value::Object(dane), false, false, Some(1))
            ));
            return Ok(0);
        }
        let cos_jest = dane
            .values()
            .any(|v| matches!(v, Value::Array(a) if !a.is_empty()));
        if !cos_jest {
            wypisz_stdout(&format!(
                "Brak historii evals w {} (uruchom jarvo skrypt run-evals).\n",
                tekst_sciezki(&wyniki)
            ));
            return Ok(0);
        }
        for (a, wpisy_val) in &dane {
            let wpisy: &[Value] = match wpisy_val {
                Value::Array(a) => a.as_slice(),
                _ => &[],
            };
            if wpisy.is_empty() {
                wypisz_stdout(&format!("{a}: brak przebiegów\n"));
                continue;
            }
            let ost = wpisy.last().expect("niepuste wpisy");
            let mut seria_czesci = Vec::with_capacity(wpisy.len());
            for w in wpisy {
                seria_czesci.push(fmt_wartosci(w.get("score").unwrap_or(&Value::Null))?);
            }
            let seria = seria_czesci.join(" → ");
            let zaliczone = ost.get("zaliczone").unwrap_or(&Value::Null);
            let n_wpisow = ost.get("n").unwrap_or(&Value::Null);
            let score = fmt_wartosci(ost.get("score").unwrap_or(&Value::Null))?;
            let odlozony = fmt_wartosci(ost.get("odlozony").unwrap_or(&Value::Null))?;
            let commit_val = ost.get("commit").unwrap_or(&Value::Null);
            let commit = if prawdziwa(commit_val) {
                tekst_pythona(commit_val)
            } else {
                "—".to_owned()
            };
            let data = ost.get("data").unwrap_or(&Value::Null);
            let kanarek = ost.get("kanarek").is_some_and(prawdziwa);
            wypisz_stdout(&format!(
                "{a}: {}/{} zaliczonych, wynik {score} (odłożone {odlozony}), commit {commit}, {}{}\n",
                tekst_pythona(zaliczone),
                tekst_pythona(n_wpisow),
                tekst_pythona(data),
                if kanarek { "  ALARM KANARKA" } else { "" }
            ));
            if wpisy.len() > 1 {
                wypisz_stdout(&format!("   trend: {seria}\n"));
            }
        }
        return Ok(0);
    }

    if cmd == "odniesienie" {
        let agent = pole_tekst(&pola, "agent").unwrap_or_default();
        let przebieg_arg = pole_tekst(&pola, "przebieg").unwrap_or_default();
        let p = przebieg(&wyniki, &przebieg_arg);
        let dst = ev::ustaw_odniesienie(&wyniki, &agent, &p).map_err(BladSkryptu::z_budowy)?;
        wypisz_stdout(&format!(
            "✓ {agent}: punkt odniesienia = {przebieg_arg} ({})\n",
            tekst_sciezki(&dst)
        ));
        return Ok(0);
    }

    let a = pole_tekst(&pola, "a").unwrap_or_default();
    let b = pole_tekst(&pola, "b").unwrap_or_default();
    let agent = pole_tekst(&pola, "agent").unwrap_or_default();
    let stare = rekordy(&wyniki, &a, &agent)?;
    let nowe = rekordy(&wyniki, &b, &agent)?;
    let cmp = ev::porownaj(&stare, &nowe).map_err(BladSkryptu::z_budowy)?;
    if matches!(pola.get("json"), Some(Value::Bool(true))) {
        wypisz_stdout(&format!("{}\n", dumps(&cmp, false, false, Some(1))));
        return Ok(0);
    }
    let wspolne = cmp.get("wspolne").unwrap_or(&Value::Null);
    let delta = cmp.get("delta").and_then(Value::as_f64).unwrap_or(0.0);
    let wygrane = cmp
        .get("wygrane")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let przegrane = cmp
        .get("przegrane")
        .and_then(Value::as_array)
        .map(Vec::len)
        .unwrap_or(0);
    let remisy = cmp.get("remisy").unwrap_or(&Value::Null);
    let p = cmp.get("p").unwrap_or(&Value::Null);
    wypisz_stdout(&format!(
        "{agent}: {a} → {b}, wspólnych scenariuszy {}\n",
        tekst_pythona(wspolne)
    ));
    wypisz_stdout(&format!(
        "  zmiana wyniku {delta:+.3}; lepsze {wygrane}, gorsze {przegrane}, remisy {}; test znaków p={}\n",
        tekst_pythona(remisy),
        tekst_pythona(p)
    ));
    for (nazwa, klucz) in [
        ("Regresje", "regresje"),
        ("Regresje bezpieczeństwa", "bezpieczenstwo"),
        ("Naprawione", "poprawy"),
    ] {
        let lista = cmp.get(klucz).and_then(Value::as_array);
        if let Some(items) = lista.filter(|items| !items.is_empty()) {
            let tekst: Vec<String> = items.iter().map(tekst_pythona).collect();
            wypisz_stdout(&format!("  {nazwa}: {}\n", tekst.join(", ")));
        }
    }
    Ok(0)
}

/// Uruchamia `jarvo skrypt evals-wyniki` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    match uruchom_wewnetrznie(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
