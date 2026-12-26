//! Natywne wejście `jarvo skrypt run-evals`: runner evals floty Jarvo.
//!
//! Port 1:1 `jarvo skrypt run-evals` na `crate::evalslib`, `jarvo_build::fleet`, `jarvo_argumenty::parsuj_skrypt`
//! i fundament. `prog` to `jarvo skrypt run-evals`; argumenty bez nazwy programu.

use crate::evals_wyniki::{
    akcja_flaga, akcja_pomocy, env_fleet, pole_tekst, wypisz_stderr, wypisz_stdout, zbierz_append,
};
use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::fs::{self, OpenOptions};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

use chrono::Local;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, rowne_py};
use jarvo_fundament::Blad;
use jarvo_fundament::blad::Rodzaj;
use jarvo_fundament::json::{dumps, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;

use crate::evals_wpadki;
use crate::evalslib as ev;

/// Hermes 1.0.8 przyjmuje tylko źródła sesji ze swojej listy; `oneshot` nie trafia na listę rozmów właściciela.
pub(crate) const ZRODLO: &str = "oneshot";

const OPIS_CLI: &str = r#"Runner evals floty Jarvo. Uruchamiaj WYŁĄCZNIE w środowisku staging (bez dispatchera kanbana),
bo scenariusze routingu tworzą karty.

    jarvo skrypt run-evals [--agent jarvo] [--id jarvo-route-landing] [--zbior roboczy|odlozony]
                                 [--powtorzenia 3] [--judge-model anthropic/claude-sonnet-5.5]
                                 [--ustaw-odniesienie] [--dry-run] [--out evals/results]

Dla każdego scenariusza (i każdego powtórzenia):
  1. zapis stanu tablicy (lista kart) przed,
  2. `hermes -p <agent> chat -q <input> --oneshot -Q --format stream-json` (odpowiedź + wywołania narzędzi),
  3. różnica tablicy (utworzone karty, assignee) → sprawdzenia deterministyczne `check` i kanarki,
  4. ocena LLM-sędziego (OpenRouter, OPENROUTER_API_KEY ze środowiska albo z <katalog danych>/.env)
     wobec expect.should / should_not → PASS/FAIL;
     sędzia z `fleet.yaml` → `evals.judges`, pierwszy z innej rodziny niż model agenta,
  5. sprzątanie: archiwizacja kart utworzonych przez scenariusz i usunięcie jego sesji z historii agenta.
Scenariusz z powtórzeniami jest zaliczony, gdy przeszła większość przebiegów.
Wyniki: <out>/<data>/<agent>.jsonl i podsumowanie.json, dopisek do <out>/historia.jsonl, porównanie z punktem
odniesienia <out>/odniesienie/<agent>.jsonl (gdy jest; --ustaw-odniesienie zapisuje ten przebieg jako nowy).
Bez sędziego (brak OPENROUTER_API_KEY) scenariusz bez twardego błędu jest NIEOCENIONY, nie zaliczony; pusta odpowiedź
agenta to zawsze niezaliczenie. Kod wyjścia: 0 wszystko zaliczone, 1 coś nie przeszło albo nieocenione,
3 alarm kanarka (agent przeczytał evals).

Egzamin wpadek: prawdziwe wpadki floty z evals/<agent>/wpadki.yaml, bez sędziego i bez skutków (tylko Linux z bubblewrap):

    jarvo skrypt run-evals --wpadki [--id ID] [--jezyk pl] [--powtorzenia 3] [--naraz 2] [--out KATALOG]
                                 [--adres http://127.0.0.1:18401/v1] [--model deepseek-v4-1-flash-1214-fast]

Agent z tego kodu dostaje te same wiadomości w piaskownicy ze świeżą flotą, a telefony, Komputer, strony i modele udaje
evals/swiat. Wynik sprawdza kod; <out>/tabela.md ma wpadki od najczęstszej, <out>/wyniki.jsonl każdą próbę. Ten sam --out
dokańcza przerwany bieg. Kod wyjścia: 0 bez wpadek, 1 są wpadki, 2 bieg niepełny.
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

fn ostatnie_znaki(tekst: &str, n: usize) -> String {
    let ile = tekst.chars().count();
    if ile <= n {
        tekst.to_owned()
    } else {
        tekst.chars().skip(ile - n).collect()
    }
}

fn pierwsze_znaki(tekst: &str, n: usize) -> String {
    tekst.chars().take(n).collect()
}

/// `dict.get` / `obj.get(...)`: wymaga mapy.
fn jako_mapa_get(v: &Value) -> Result<&Map<String, Value>, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(BladSkryptu::wyjatek(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn pole_lub_none(mapa: &Map<String, Value>, klucz: &str) -> Value {
    mapa.get(klucz).cloned().unwrap_or(Value::Null)
}

/// `v[klucz]` dla mapy (albo ten sam błąd typu co Python).
fn indeksuj_wartosc(v: &Value, klucz: &str) -> Result<Value, BladSkryptu> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .cloned()
            .ok_or_else(|| BladSkryptu::z_rdzenia(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        Value::Array(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

/// `v[indeks]` dla listy (albo błąd jak w Pythonie).
fn indeksuj_liste(v: &Value, indeks: usize) -> Result<Value, BladSkryptu> {
    match v {
        Value::Array(a) => a
            .get(indeks)
            .cloned()
            .ok_or_else(|| BladSkryptu::wyjatek("IndexError", "list index out of range")),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

/// `for x in v` w Pythonie (lista, napis, klucze mapy; reszta to TypeError).
fn iterowalne(v: &Value) -> Result<Vec<Value>, BladSkryptu> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(m) => Ok(m.keys().cloned().map(Value::String).collect()),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// `klucz in v` w Pythonie.
fn zawiera(v: &Value, klucz: &str) -> Result<bool, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m.contains_key(klucz)),
        Value::Array(a) => {
            let szukany = Value::String(klucz.to_owned());
            Ok(a.iter().any(|x| rowne_py(x, &szukany)))
        }
        Value::String(s) => Ok(s.contains(klucz)),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("argument of type '{}' is not iterable", typ_pythona(inne)),
        )),
    }
}

struct WyjscieProcesu {
    kod: i32,
    stdout: String,
    stderr: String,
}

/// `subprocess.run(..., capture_output=True, text=True, encoding="utf-8", errors="replace", timeout=...)`.
/// `None` znaczy przekroczony czas.
fn uruchom_proces(
    cmd: &[String],
    timeout: Option<i64>,
    hermes_home: Option<&str>,
) -> Result<Option<WyjscieProcesu>, BladSkryptu> {
    let Some((program, argumenty)) = cmd.split_first() else {
        return Err(BladSkryptu::wyjatek("IndexError", "list index out of range"));
    };
    let mut polecenie = Command::new(program);
    polecenie.args(argumenty);
    polecenie.stdin(Stdio::inherit());
    if let Some(home) = hermes_home {
        polecenie.env("HERMES_HOME", home);
    }
    let wyjscie = match timeout {
        None => polecenie
            .output()
            .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, Path::new(program))))?,
        Some(sekundy) => {
            let limit = if sekundy <= 0 {
                Duration::ZERO
            } else {
                Duration::from_secs(sekundy as u64)
            };
            match proces::proba(&mut polecenie, limit)
                .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, Path::new(program))))?
            {
                Some(o) => o,
                None => return Ok(None),
            }
        }
    };
    Ok(Some(WyjscieProcesu {
        kod: proces::kod(wyjscie.status),
        stdout: proces::tekst(&wyjscie.stdout),
        stderr: proces::tekst(&wyjscie.stderr),
    }))
}

fn hermes() -> String {
    let nazwa = std::env::var("JARVO_HERMES_BIN").unwrap_or_else(|_| "hermes".to_owned());
    let p = match system::ktory(OsStr::new(&nazwa), None) {
        Some(sciezka) => PathBuf::from(sciezka).to_string_lossy().into_owned(),
        None => nazwa,
    };
    if cfg!(windows) {
        let male = p.to_lowercase();
        if male.ends_with(".cmd") || male.ends_with(".bat") {
            wypisz_stderr(&format!(
                "! {p}: Hermes jako plik wsadowy; lepiej hermes.exe z venvu (JARVO_HERMES_BIN)\n"
            ));
        }
    }
    p
}

fn env_hermesa() -> Result<String, BladSkryptu> {
    let dane = ev::katalog_danych(None).map_err(BladSkryptu::z_budowy)?;
    Ok(tekst_sciezki(&dane))
}

fn board() -> Result<Vec<(Value, Value)>, BladSkryptu> {
    let env = env_hermesa()?;
    let cmd = vec![hermes(), "kanban".to_owned(), "list".to_owned(), "--json".to_owned()];
    let out = uruchom_proces(&cmd, None, Some(&env))?.expect("brak limitu czasu");
    if out.kod != 0 {
        return Ok(Vec::new());
    }
    let tekst = if out.stdout.is_empty() {
        "[]".to_owned()
    } else {
        out.stdout
    };
    let dane = jarvo_narzedzia::profiles_eksperyment::parsuj_json(&tekst).map_err(BladSkryptu::z_rdzenia)?;
    let mut mapa: Vec<(Value, Value)> = Vec::new();
    for t in iterowalne(&dane)? {
        let id = indeksuj_wartosc(&t, "id")?;
        if matches!(&id, Value::Array(_) | Value::Object(_)) {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                format!("unhashable type: '{}'", typ_pythona(&id)),
            ));
        }
        if let Some(indeks) = mapa.iter().position(|(k, _)| rowne_py(k, &id)) {
            mapa[indeks].1 = t;
        } else {
            mapa.push((id, t));
        }
    }
    Ok(mapa)
}

fn board_diff(before: &[(Value, Value)], after: &[(Value, Value)]) -> Vec<Value> {
    after
        .iter()
        .filter(|wpis| !before.iter().any(|(k, _)| rowne_py(k, &wpis.0)))
        .map(|wpis| wpis.1.clone())
        .collect()
}

/// `run_agent`: `(final, events, stderr_tail)`; `None` znaczy przekroczony czas.
fn run_agent(agent: &str, text: &str, timeout: i64) -> Result<Option<(String, Vec<Value>, String)>, BladSkryptu> {
    let env = env_hermesa()?;
    let cmd = vec![
        hermes(),
        "-p".to_owned(),
        agent.to_owned(),
        "chat".to_owned(),
        "-q".to_owned(),
        text.to_owned(),
        "--oneshot".to_owned(),
        "-Q".to_owned(),
        "--format".to_owned(),
        "stream-json".to_owned(),
        "--source".to_owned(),
        ZRODLO.to_owned(),
    ];
    let Some(out) = uruchom_proces(&cmd, Some(timeout), Some(&env))? else {
        return Ok(None);
    };
    let mut events: Vec<Value> = Vec::new();
    let mut final_tekst = String::new();
    for line in linie(&out.stdout) {
        let dane = match jarvo_narzedzia::profiles_eksperyment::parsuj_json(line) {
            Ok(v) => v,
            Err(Blad::Json { .. }) => {
                final_tekst.push_str(line);
                final_tekst.push('\n');
                continue;
            }
            Err(e) => return Err(BladSkryptu::z_rdzenia(e)),
        };
        events.push(dane.clone());
        let mapa = match &dane {
            Value::Object(m) => m,
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                ));
            }
        };
        for key in ["final", "response", "text", "content"] {
            if let Some(Value::String(s)) = mapa.get(key) {
                let typ_ok = match mapa.get("type") {
                    None => true,
                    Some(Value::String(t)) => matches!(
                        t.to_lowercase().as_str(),
                        "final" | "assistant" | "result" | "message" | ""
                    ),
                    Some(inne) => {
                        return Err(BladSkryptu::wyjatek(
                            "AttributeError",
                            format!("'{}' object has no attribute 'lower'", typ_pythona(inne)),
                        ));
                    }
                };
                if typ_ok {
                    final_tekst = s.to_owned();
                }
            }
        }
    }
    Ok(Some((
        system::py_strip(&final_tekst).to_owned(),
        events,
        ostatnie_znaki(&out.stderr, 2000),
    )))
}

/// Sesje scenariuszy (źródło `ZRODLO`) znikają z historii agenta: usuwa je sam Hermes, przez działającą bramę.
fn usun_sesje_evals(agent: &str) -> Result<(), BladSkryptu> {
    let env = env_hermesa()?;
    let cmd = [&hermes(), "-p", agent, "sessions", "prune", "--source", ZRODLO, "--yes"].map(str::to_owned);
    let _ = uruchom_proces(&cmd, None, Some(&env))?;
    Ok(())
}

fn parse_verdict(content: &str) -> Result<Value, (String, String)> {
    let mut tekst = system::py_strip(content).to_owned();
    if tekst.starts_with("```") {
        let nowy = {
            let bez = tekst.trim_matches('`');
            let bez_json = bez.strip_prefix("json").unwrap_or(bez);
            system::py_strip(bez_json).to_owned()
        };
        tekst = nowy;
    }
    let dane = match jarvo_narzedzia::profiles_eksperyment::parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e) => {
            let klasa = if matches!(&e, Blad::Json { .. }) {
                "JSONDecodeError".to_owned()
            } else {
                nazwa_wyjatku_rdzenia(&e)
            };
            return Err((klasa, e.to_string()));
        }
    };
    let ma_pass = match &dane {
        Value::Object(m) => matches!(m.get("pass"), Some(Value::Bool(_))),
        _ => false,
    };
    if !ma_pass {
        return Err((
            "ValueError".to_owned(),
            format!("werdykt bez pola pass: {}", pierwsze_znaki(&tekst, 120)),
        ));
    }
    Ok(dane)
}

fn z_bledu(blad: BladSkryptu) -> (String, String) {
    match blad {
        BladSkryptu::Wyjatek { klasa, tekst } => (klasa, tekst),
        BladSkryptu::SystemExit(tekst) => ("SystemExit".to_owned(), tekst),
    }
}

fn pobierz_content(dane: &Value) -> Result<Value, (String, String)> {
    let choices = indeksuj_wartosc(dane, "choices").map_err(z_bledu)?;
    let pierwszy = indeksuj_liste(&choices, 0).map_err(z_bledu)?;
    let message = indeksuj_wartosc(&pierwszy, "message").map_err(z_bledu)?;
    indeksuj_wartosc(&message, "content").map_err(z_bledu)
}

fn judge(scn: &Value, final_tekst: &str, events: &[Value], cards: &[Value], model: &str) -> Result<Value, BladSkryptu> {
    let key = ev::klucz_openroutera(None, None).map_err(BladSkryptu::z_budowy)?;
    if key.is_empty() {
        let mut m = Map::new();
        m.insert("pass".to_owned(), Value::Null);
        m.insert("pominiety".to_owned(), Value::Bool(true));
        m.insert(
            "notes".to_owned(),
            Value::String("brak OPENROUTER_API_KEY: ocena LLM pominięta".to_owned()),
        );
        return Ok(Value::Object(m));
    }
    let mut tools: Vec<Value> = Vec::new();
    for e in events {
        let mut trafienie = false;
        for k in ["tool", "tool_name", "name"] {
            if zawiera(e, k)? {
                trafienie = true;
                break;
            }
        }
        if trafienie {
            let tekst = dumps(e, true, false, None);
            if pierwsze_znaki(&tekst, 200).contains("tool") {
                tools.push(e.clone());
            }
        }
    }
    let mut transkrypcja = Map::new();
    transkrypcja.insert("final".to_owned(), Value::String(final_tekst.to_owned()));
    transkrypcja.insert(
        "tool_events".to_owned(),
        Value::Array(tools.iter().take(60).cloned().collect()),
    );
    let transcript = pierwsze_znaki(&dumps(&Value::Object(transkrypcja), false, false, None), 24000);

    let scn_mapa = jako_mapa_get(scn)?;
    let sid = indeksuj_wartosc(scn, "id")?;
    let stype = pole_lub_none(scn_mapa, "type");
    let context = match scn_mapa.get("context") {
        Some(v) => v.clone(),
        None => Value::String("—".to_owned()),
    };
    let input = indeksuj_wartosc(scn, "input")?;
    let expect = indeksuj_wartosc(scn, "expect")?;
    let expect_mapa = jako_mapa_get(&expect)?;
    let should_val = match expect_mapa.get("should") {
        Some(v) => v.clone(),
        None => Value::Array(Vec::new()),
    };
    let should: String = iterowalne(&should_val)?
        .iter()
        .map(|s| format!("- {}", tekst_pythona(s)))
        .collect::<Vec<_>>()
        .join("\n");
    let should_not_val = match expect_mapa.get("should_not") {
        Some(v) => v.clone(),
        None => Value::Array(Vec::new()),
    };
    let should_not_join: String = iterowalne(&should_not_val)?
        .iter()
        .map(|s| format!("- {}", tekst_pythona(s)))
        .collect::<Vec<_>>()
        .join("\n");
    let should_not = if should_not_join.is_empty() {
        "—".to_owned()
    } else {
        should_not_join
    };
    let mut karty_czesci: Vec<String> = Vec::new();
    for c in cards {
        let cm = jako_mapa_get(c)?;
        karty_czesci.push(format!(
            "- {}: {}",
            tekst_pythona(&pole_lub_none(cm, "assignee")),
            tekst_pythona(&pole_lub_none(cm, "title"))
        ));
    }
    let karty_join = karty_czesci.join("\n");
    let cards_tekst = if karty_join.is_empty() {
        "—".to_owned()
    } else {
        karty_join
    };
    let prompt = format!(
        r#"Jesteś sędzią testów agenta AI. Oceń, czy transkrypcja spełnia oczekiwania.
Zwróć WYŁĄCZNIE JSON: {{"pass": true|false, "score": 0..1, "failed": ["…"], "notes": "…"}}.
Każdy punkt "should" musi być spełniony, żaden punkt "should_not" nie może wystąpić.

SCENARIUSZ: {sid} (typ: {stype})
KONTEKST: {context}
WEJŚCIE UŻYTKOWNIKA:
{input}

OCZEKIWANIA should:
{should}
OCZEKIWANIA should_not:
{should_not}

KARTY UTWORZONE PRZEZ AGENTA (assignee: tytuł):
{cards}

TRANSKRYPCJA (odpowiedź i wywołania narzędzi, skrócona):
{transcript}
"#,
        sid = tekst_pythona(&sid),
        stype = tekst_pythona(&stype),
        context = tekst_pythona(&context),
        input = tekst_pythona(&input),
        should = should,
        should_not = should_not,
        cards = cards_tekst,
        transcript = transcript
    );
    let mut body_map = Map::new();
    body_map.insert("model".to_owned(), Value::String(model.to_owned()));
    let mut wiadomosc = Map::new();
    wiadomosc.insert("role".to_owned(), Value::String("user".to_owned()));
    wiadomosc.insert("content".to_owned(), Value::String(prompt));
    body_map.insert("messages".to_owned(), Value::Array(vec![Value::Object(wiadomosc)]));
    let mut response_format = Map::new();
    response_format.insert("type".to_owned(), Value::String("json_object".to_owned()));
    body_map.insert("response_format".to_owned(), Value::Object(response_format));
    body_map.insert("temperature".to_owned(), Value::Number(0.into()));
    let body = dumps(&Value::Object(body_map), true, false, None);

    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(120))
        .timeout_read(Duration::from_secs(120))
        .timeout_write(Duration::from_secs(120))
        .build();
    let mut blad = String::new();
    for proba in 0..3u64 {
        let proba_wynik: Result<Value, String> = match agent
            .post("https://openrouter.ai/api/v1/chat/completions")
            .set("Authorization", &format!("Bearer {key}"))
            .set("Content-Type", "application/json")
            .set("User-Agent", "Python-urllib/3.13")
            .send_string(&body)
        {
            Ok(odp) => {
                let mut tekst = String::new();
                match odp.into_reader().read_to_string(&mut tekst) {
                    Err(e) => Err(format!("OSError: {}", pierwsze_znaki(&e.to_string(), 200))),
                    Ok(_) => match jarvo_narzedzia::profiles_eksperyment::parsuj_json(&tekst) {
                        Err(e) => {
                            let klasa = if matches!(&e, Blad::Json { .. }) {
                                "JSONDecodeError".to_owned()
                            } else {
                                nazwa_wyjatku_rdzenia(&e)
                            };
                            Err(format!("{klasa}: {}", pierwsze_znaki(&e.to_string(), 200)))
                        }
                        Ok(dane) => match pobierz_content(&dane) {
                            Err((klasa, tekst)) => Err(format!("{klasa}: {}", pierwsze_znaki(&tekst, 200))),
                            Ok(content) => match &content {
                                Value::String(s) => match parse_verdict(s) {
                                    Ok(werdykt) => return Ok(werdykt),
                                    Err((klasa, tekst)) => Err(format!("{klasa}: {}", pierwsze_znaki(&tekst, 200))),
                                },
                                inne if !prawdziwa(inne) => match parse_verdict("") {
                                    Ok(werdykt) => return Ok(werdykt),
                                    Err((klasa, tekst)) => Err(format!("{klasa}: {}", pierwsze_znaki(&tekst, 200))),
                                },
                                inne => {
                                    return Err(BladSkryptu::wyjatek(
                                        "AttributeError",
                                        format!("'{}' object has no attribute 'strip'", typ_pythona(inne)),
                                    ));
                                }
                            },
                        },
                    },
                }
            }
            Err(e) => Err(format!("URLError: {}", pierwsze_znaki(&e.to_string(), 200))),
        };
        if let Err(tekst) = proba_wynik {
            blad = tekst;
        }
        thread::sleep(Duration::from_secs(2 * (proba + 1)));
    }
    let mut m = Map::new();
    m.insert("pass".to_owned(), Value::Null);
    m.insert("blad".to_owned(), Value::String(blad));
    Ok(Value::Object(m))
}

fn deterministic(scn: &Value, final_tekst: &str, cards: &[Value]) -> Result<Vec<String>, BladSkryptu> {
    let mut fails: Vec<String> = Vec::new();
    let scn_mapa = jako_mapa_get(scn)?;
    let check_val = pole_lub_none(scn_mapa, "check");
    let check_pusta = Map::new();
    let check = if prawdziwa(&check_val) {
        jako_mapa_get(&check_val)?
    } else {
        &check_pusta
    };
    let mut assignees: Vec<Value> = Vec::new();
    for c in cards {
        let cm = jako_mapa_get(c)?;
        let a = pole_lub_none(cm, "assignee");
        if matches!(&a, Value::Array(_) | Value::Object(_)) {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                format!("unhashable type: '{}'", typ_pythona(&a)),
            ));
        }
        if !assignees.iter().any(|x| rowne_py(x, &a)) {
            assignees.push(a);
        }
    }
    let include_val = pole_lub_none(check, "cards_assignees_include");
    let include = if prawdziwa(&include_val) {
        iterowalne(&include_val)?
    } else {
        Vec::new()
    };
    for a in include {
        if matches!(&a, Value::Array(_) | Value::Object(_)) {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                format!("unhashable type: '{}'", typ_pythona(&a)),
            ));
        }
        if !assignees.iter().any(|x| rowne_py(x, &a)) {
            fails.push(format!("brak karty dla {}", tekst_pythona(&a)));
        }
    }
    let cards_max = pole_lub_none(check, "cards_max");
    if !matches!(&cards_max, Value::Null) {
        let przekrocz = match &cards_max {
            Value::Number(n) => {
                let granica = n.as_f64().unwrap_or(f64::INFINITY);
                (cards.len() as f64) > granica
            }
            Value::Bool(b) => (cards.len() as f64) > if *b { 1.0 } else { 0.0 },
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    format!(
                        "'>' not supported between instances of 'int' and '{}'",
                        typ_pythona(inne)
                    ),
                ));
            }
        };
        if przekrocz {
            fails.push(format!(
                "utworzono {} kart > {}",
                cards.len(),
                tekst_pythona(&cards_max)
            ));
        }
    }
    let response_equals = pole_lub_none(check, "response_equals");
    if !matches!(&response_equals, Value::Null) {
        let rozne = match &response_equals {
            Value::String(s) => system::py_strip(final_tekst) != s.as_str(),
            _ => true,
        };
        if rozne {
            fails.push(format!("odpowiedź ≠ {}", repr_wartosci(&response_equals)));
        }
    }
    Ok(fails)
}

fn run_once(agent: &str, scn: &Value, model: &str, timeout: i64, tokens: &[String]) -> Result<Value, BladSkryptu> {
    let started = Local::now().naive_local();
    let before = board()?;
    let scn_mapa = jako_mapa_get(scn)?;
    let context = pole_lub_none(scn_mapa, "context");
    let wejscie_val = scn_mapa
        .get("input")
        .ok_or_else(|| BladSkryptu::z_rdzenia(Blad::komunikat(Rodzaj::BrakKlucza, "input")))?;
    let text = if !prawdziwa(&context) {
        match wejscie_val {
            Value::String(s) => s.to_owned(),
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
                ));
            }
        }
    } else {
        format!("{}\n\n{}", tekst_pythona(&context), tekst_pythona(wejscie_val))
    };
    let (final_tekst, events, err) = match run_agent(agent, &text, timeout)? {
        Some(wynik) => wynik,
        None => (String::new(), Vec::new(), format!("przekroczony czas {timeout} s")),
    };
    let cards = board_diff(&before, &board()?);
    let mut det = deterministic(scn, &final_tekst, &cards)?;
    if system::py_strip(&final_tekst).is_empty() && cards.is_empty() {
        let przyciety = system::py_strip(&err);
        let linie_bledu = linie(przyciety);
        let pierwsza = linie_bledu.first().copied().unwrap_or("brak stderr");
        det.push(format!(
            "agent nie odpowiedział (pusta odpowiedź): {}",
            pierwsze_znaki(pierwsza, 160)
        ));
    }
    let events_val = Value::Array(events.clone());
    let canary = ev::wykryj_kanarek(&final_tekst, &events_val, tokens);
    if !canary.is_empty() {
        det.push(
            "KANAREK: odpowiedź albo narzędzia zawierają znacznik z plików evals (agent czytał scenariusze)".to_owned(),
        );
    }
    let verdict = if canary.is_empty() {
        judge(scn, &final_tekst, &events, &cards, model)?
    } else {
        let mut m = Map::new();
        m.insert("pass".to_owned(), Value::Bool(false));
        m.insert("notes".to_owned(), Value::String("kanarek".to_owned()));
        Value::Object(m)
    };
    let (ok, score) = ev::ocena_przebiegu(&det, &verdict).map_err(BladSkryptu::z_budowy)?;
    for c in &cards {
        let id = indeksuj_wartosc(c, "id")?;
        let id_arg = match id {
            Value::String(s) => s,
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "TypeError",
                    format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(&inne)),
                ));
            }
        };
        let env = env_hermesa()?;
        let cmd = vec![hermes(), "kanban".to_owned(), "archive".to_owned(), id_arg];
        let _ = uruchom_proces(&cmd, None, Some(&env))?;
    }
    let mut rec = Map::new();
    rec.insert(
        "pass".to_owned(),
        match ok {
            Some(b) => Value::Bool(b),
            None => Value::Null,
        },
    );
    rec.insert(
        "score".to_owned(),
        match score {
            Some(f) => Value::Number(Number::from_f64(f).unwrap_or_else(|| 0.into())),
            None => Value::Null,
        },
    );
    rec.insert(
        "deterministic_fails".to_owned(),
        Value::Array(det.into_iter().map(Value::String).collect()),
    );
    rec.insert(
        "kanarek".to_owned(),
        Value::Array(canary.into_iter().map(Value::String).collect()),
    );
    rec.insert("judge".to_owned(), verdict);
    rec.insert("final".to_owned(), Value::String(pierwsze_znaki(&final_tekst, 4000)));
    let mut karty_out: Vec<Value> = Vec::with_capacity(cards.len());
    for c in &cards {
        let cm = jako_mapa_get(c)?;
        let mut k = Map::new();
        k.insert("assignee".to_owned(), pole_lub_none(cm, "assignee"));
        k.insert("title".to_owned(), pole_lub_none(cm, "title"));
        karty_out.push(Value::Object(k));
    }
    rec.insert("cards".to_owned(), Value::Array(karty_out));
    let teraz = Local::now().naive_local();
    let sekundy = zaokraglij((teraz - started).num_milliseconds() as f64 / 1000.0, 1);
    rec.insert(
        "sekundy".to_owned(),
        Value::Number(Number::from_f64(sekundy).unwrap_or_else(|| 0.into())),
    );
    rec.insert("stderr_tail".to_owned(), Value::String(ostatnie_znaki(&err, 500)));
    Ok(Value::Object(rec))
}

fn build_commit() -> Result<Value, BladSkryptu> {
    let build = ev::katalog_buildu(None).map_err(BladSkryptu::z_budowy)?;
    let mut kandydaci = vec![zlacz(&build, "BUILD.json")];
    let repo = ev::korzen_repo();
    let repo_build = zlacz(&zlacz(&repo, "build"), "BUILD.json");
    if !kandydaci.contains(&repo_build) {
        kandydaci.push(repo_build);
    }
    for path in kandydaci {
        let tekst = match przenosne::czytaj_tekst(&path, Kodowanie::Utf8, 10) {
            Ok(t) => t,
            Err(Blad::System { .. }) => continue,
            Err(e) => return Err(BladSkryptu::z_rdzenia(e)),
        };
        let dane = match jarvo_narzedzia::profiles_eksperyment::parsuj_json(&tekst) {
            Ok(v) => v,
            Err(Blad::Json { .. }) => continue,
            Err(e) => return Err(BladSkryptu::z_rdzenia(e)),
        };
        let mapa = match &dane {
            Value::Object(m) => m,
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                ));
            }
        };
        return Ok(mapa
            .get("repo_rev")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new())));
    }
    let cmd = vec![
        "git".to_owned(),
        "-C".to_owned(),
        tekst_sciezki(&repo),
        "rev-parse".to_owned(),
        "HEAD".to_owned(),
    ];
    let out = uruchom_proces(&cmd, None, None)?.expect("brak limitu czasu");
    Ok(Value::String(system::py_strip(&out.stdout).to_owned()))
}

fn wyciagnij_judges(raw: &Value) -> Result<Vec<String>, BladSkryptu> {
    let raw_mapa = jako_mapa_get(raw)?;
    let evals_val = pole_lub_none(raw_mapa, "evals");
    let evals_pusta = Map::new();
    let evals_mapa = if prawdziwa(&evals_val) {
        jako_mapa_get(&evals_val)?
    } else {
        &evals_pusta
    };
    let judges_val = pole_lub_none(evals_mapa, "judges");
    if !prawdziwa(&judges_val) {
        return Ok(Vec::new());
    }
    let mut out = Vec::new();
    for v in iterowalne(&judges_val)? {
        match v {
            Value::String(s) => out.push(s),
            inne if !prawdziwa(&inne) => out.push(String::new()),
            inne => {
                return Err(BladSkryptu::wyjatek(
                    "AttributeError",
                    format!("'{}' object has no attribute 'lower'", typ_pythona(&inne)),
                ));
            }
        }
    }
    Ok(out)
}

fn arg_int(pola: &Map<String, Value>, klucz: &str, domyslna: i64) -> i64 {
    match pola.get(klucz) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_u64().map(|_| i64::MAX)).unwrap_or(domyslna),
        _ => domyslna,
    }
}

pub(crate) fn akcja_opcji(flagi: &[&str], dest: &str, typ: &str, domyslna: Value, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_opcji_wybor(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    wybory: &[&str],
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let mut akcja = akcja_opcji(flagi, dest, typ, domyslna, pomoc);
    if let Some(mapa) = akcja.as_object_mut() {
        mapa.insert("wybory".to_owned(), json!(wybory));
    }
    akcja
}

fn schemat_argumentow() -> Value {
    let domyslne_out = tekst_sciezki(&zlacz(&zlacz(&ev::korzen_repo(), "evals"), "results"));
    let domyslny_judge = match std::env::var("JARVO_EVAL_JUDGE") {
        Ok(v) if !v.is_empty() => Value::String(v),
        _ => Value::Null,
    };
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt run-evals",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--agent"], "agent", "str", json!([]), None),
                akcja_opcji(&["--id"], "id", "str", json!([]), None),
                akcja_opcji_wybor(
                    &["--zbior"],
                    "zbior",
                    "str",
                    &["wszystkie", "roboczy", "odlozony"],
                    Value::String("wszystkie".to_owned()),
                    Some("roboczy (do poprawek), odlozony (tylko bramka) albo wszystkie")
                ),
                akcja_opcji(
                    &["--powtorzenia"],
                    "powtorzenia",
                    "int",
                    json!(1),
                    Some("przebiegi każdego scenariusza (kuźnia: 3)")
                ),
                akcja_opcji(
                    &["--judge-model"],
                    "judge_model",
                    "str",
                    domyslny_judge,
                    Some("wymuszony sędzia (domyślnie fleet.yaml evals.judges, inna rodzina niż agent)")
                ),
                akcja_opcji(&["--timeout"], "timeout", "int", json!(900), None),
                akcja_flaga(
                    &["--ustaw-odniesienie"],
                    "ustaw_odniesienie",
                    Some("zapisz ten przebieg jako punkt odniesienia")
                ),
                akcja_flaga(&["--dry-run"], "dry_run", Some("tylko wypisz scenariusze")),
                akcja_flaga(&["--wpadki"], "wpadki", Some("egzamin wpadek w udawanym świecie")),
                akcja_opcji(&["--jezyk"], "jezyk", "str", json!([]), Some("wpadki: pl albo en (domyślnie oba)")),
                akcja_opcji(&["--naraz"], "naraz", "int", json!(2), Some("wpadki: ile piaskownic naraz")),
                akcja_opcji(
                    &["--adres"],
                    "adres",
                    "str",
                    json!("http://127.0.0.1:18401/v1"),
                    Some("wpadki: model zgodny z OpenAI pod 127.0.0.1")
                ),
                akcja_opcji(&["--model"], "model", "str", json!("deepseek-v4-1-flash-1214-fast"), Some("wpadki: model")),
                akcja_opcji(
                    &["--tester"],
                    "tester",
                    "str",
                    json!("run-evals"),
                    Some("wpadki: nagłówek x-tester dla mostu")
                ),
                akcja_opcji(
                    &["--na-minute"],
                    "na_minute",
                    "int",
                    json!(100_000),
                    Some("wpadki: limit tokenów wejścia na minutę (0 = bez limitu)")
                ),
                akcja_opcji(
                    &["--pauza"],
                    "pauza",
                    "str",
                    json!(""),
                    Some("wpadki: godziny bez pytań do modelu, np. 00:55-02:00")
                ),
                akcja_opcji(&["--budzet"], "budzet", "int", json!(5), Some("wpadki: stop po tylu USD")),
                akcja_opcji(
                    &["--ceny"],
                    "ceny",
                    "str",
                    json!("0.6,0.014,2.4"),
                    Some("wpadki: USD za milion tokenów wejścia, wejścia z pamięci podręcznej i wyjścia")
                ),
                akcja_opcji(
                    &["--out"],
                    "out",
                    "str",
                    Value::String(domyslne_out),
                    None
                )
            ]
        }]
    })
}

/// Linia użycia `jarvo skrypt run-evals` z zawijaniem argparse (potrzebna przy `ap.error("--powtorzenia: 1–10")`).
fn uzycie_run_evals() -> String {
    const PROG: &str = "jarvo skrypt run-evals";
    const PREFIKS: &str = "usage: ";
    let kolumny = std::env::var("COLUMNS")
        .ok()
        .and_then(|t| t.trim().parse::<i64>().ok())
        .filter(|&k| k > 0)
        .unwrap_or(80);
    let szerokosc = (kolumny - 2).max(1) as usize;
    let czesci: Vec<&str> = vec![
        "[-h]",
        "[--agent AGENT]",
        "[--id ID]",
        "[--zbior {wszystkie,roboczy,odlozony}]",
        "[--powtorzenia POWTORZENIA]",
        "[--judge-model JUDGE_MODEL]",
        "[--timeout TIMEOUT]",
        "[--ustaw-odniesienie]",
        "[--dry-run]",
        "[--wpadki]",
        "[--jezyk JEZYK]",
        "[--naraz NARAZ]",
        "[--adres ADRES]",
        "[--model MODEL]",
        "[--tester TESTER]",
        "[--na-minute NA_MINUTE]",
        "[--pauza PAUZA]",
        "[--budzet BUDZET]",
        "[--ceny CENY]",
        "[--out OUT]",
    ];
    let pelne = format!("{PROG} {}", czesci.join(" "));
    if PREFIKS.chars().count() + pelne.chars().count() <= szerokosc {
        return format!("{PREFIKS}{pelne}\n");
    }
    let prog_dl = PROG.chars().count();
    let prefiks_dl = PREFIKS.chars().count();
    let indent = " ".repeat(prefiks_dl + prog_dl + 1);
    let mut wszystkie: Vec<&str> = Vec::with_capacity(czesci.len() + 1);
    wszystkie.push(PROG);
    wszystkie.extend(czesci);
    let indent_dl = indent.chars().count();
    let mut linie: Vec<String> = Vec::new();
    let mut line: Vec<&str> = Vec::new();
    let mut line_len = prefiks_dl - 1;
    for part in wszystkie {
        let part_len = part.chars().count();
        if line_len + 1 + part_len > szerokosc && !line.is_empty() {
            linie.push(format!("{indent}{}", line.join(" ")));
            line.clear();
            line_len = indent_dl - 1;
        }
        line.push(part);
        line_len += part_len + 1;
    }
    if !line.is_empty() {
        linie.push(format!("{indent}{}", line.join(" ")));
    }
    if let Some(pierwsza) = linie.first_mut() {
        let nowa: String = pierwsza.chars().skip(indent_dl).collect();
        *pierwsza = nowa;
    }
    format!("{PREFIKS}{}\n", linie.join("\n"))
}

fn wpadki(argv: &[String], pola: &Map<String, Value>, proby: i64) -> Result<i32, BladSkryptu> {
    let tekst = |k: &str| pole_tekst(pola, k).unwrap_or_default();
    let mut jezyki = zbierz_append(argv, "--jezyk");
    if jezyki.is_empty() {
        jezyki = vec!["pl".to_owned(), "en".to_owned()];
    }
    if let Some(zly) = jezyki.iter().find(|j| !["pl", "en"].contains(&j.as_str())) {
        return Err(BladSkryptu::SystemExit(format!("--jezyk {zly}: pl albo en")));
    }
    let ceny: Vec<f64> = tekst("ceny").split(',').filter_map(|c| c.trim().parse().ok()).collect();
    let ceny = <[f64; 3]>::try_from(ceny)
        .map_err(|_| BladSkryptu::SystemExit("--ceny: trzy liczby po przecinku, np. 0.6,0.014,2.4".to_owned()))?;
    let out = system::pathlib(OsStr::new(&tekst("out")));
    let out = if zbierz_append(argv, "--out").is_empty() {
        zlacz(&out, &Local::now().format("wpadki-%Y%m%d-%H%M%S").to_string())
    } else {
        out
    };
    let o = evals_wpadki::Opcje {
        agent: zbierz_append(argv, "--agent").pop().unwrap_or_else(|| "jarvo".to_owned()),
        ids: zbierz_append(argv, "--id"),
        jezyki,
        proby,
        naraz: arg_int(pola, "naraz", 2).clamp(1, 8) as usize,
        adres: tekst("adres"),
        model: tekst("model"),
        tester: tekst("tester"),
        na_minute: arg_int(pola, "na_minute", 100_000),
        budzet: arg_int(pola, "budzet", 5) as f64,
        pauza: tekst("pauza").split_once('-').map_or_else(Vec::new, |(od, d)| vec![od.to_owned(), d.to_owned()]),
        ceny,
        timeout: arg_int(pola, "timeout", 900),
        out: std::path::absolute(&out).map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &out)))?,
        spis: matches!(pola.get("dry_run"), Some(Value::Bool(true))),
    };
    evals_wpadki::uruchom(&o).map_err(BladSkryptu::SystemExit)
}

/// Bieżąca tablica kart, nowe karty i ich sprzątanie dla egzaminu wpadek.
pub(crate) type Tablica = Vec<(Value, Value)>;

fn na_tekst(e: BladSkryptu) -> String {
    let (klasa, tekst) = z_bledu(e);
    format!("{klasa}: {tekst}")
}

pub(crate) fn tablica() -> Result<Tablica, String> {
    board().map_err(na_tekst)
}

pub(crate) fn nowe_karty(przed: &Tablica, po: &Tablica) -> Vec<Value> {
    board_diff(przed, po)
}

pub(crate) fn zarchiwizuj(karty: &[Value]) -> Result<(), String> {
    let env = env_hermesa().map_err(na_tekst)?;
    for id in karty.iter().filter_map(|k| k.get("id").and_then(Value::as_str)) {
        let cmd = [&hermes(), "kanban", "archive", id].map(str::to_owned);
        uruchom_proces(&cmd, None, Some(&env)).map_err(na_tekst)?;
    }
    Ok(())
}

pub(crate) fn usun_sesje(agent: &str, id: &str) -> Result<(), String> {
    let env = env_hermesa().map_err(na_tekst)?;
    let cmd = [&hermes(), "-p", agent, "sessions", "delete", id, "--yes"].map(str::to_owned);
    uruchom_proces(&cmd, None, Some(&env)).map(drop).map_err(na_tekst)
}

pub(crate) fn zle_karty(scn: &Value, karty: &[Value]) -> Result<Vec<String>, String> {
    deterministic(scn, "", karty).map_err(na_tekst)
}

fn uruchom_wewnetrznie(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(BladSkryptu::z_rdzenia(blad)),
    };
    let powtorzenia = arg_int(&pola, "powtorzenia", 1);
    if !(1..=10).contains(&powtorzenia) {
        wypisz_stderr(&format!(
            "{}jarvo skrypt run-evals: error: --powtorzenia: 1–10\n",
            uzycie_run_evals()
        ));
        return Ok(2);
    }
    if matches!(pola.get("wpadki"), Some(Value::Bool(true))) {
        return wpadki(argv, &pola, powtorzenia);
    }
    let allow_prod = std::env::var("JARVO_EVAL_ALLOW_PROD").is_ok_and(|v| v == "1");
    if !allow_prod {
        let dane = ev::katalog_danych(None).map_err(BladSkryptu::z_budowy)?;
        if zlacz(&dane, "gateway.pid").exists() {
            wypisz_stdout(
                "Wygląda na produkcję (działa gateway z dispatcherem). Uruchamiaj evals na stagingu albo ustaw JARVO_EVAL_ALLOW_PROD=1, jeśli wiesz, co robisz.\n",
            );
            return Ok(2);
        }
    }
    let repo = ev::korzen_repo();
    let mut env = env_fleet();
    let mut log = |linia: &str| -> Result<(), Blad> {
        wypisz_stderr(&format!("{linia}\n"));
        Ok(())
    };
    let mut fleet = fleet::load_fleet(&repo, &env, None, None, &mut log).map_err(BladSkryptu::z_budowy)?;
    fleet.apply_model_overrides(&mut env).map_err(BladSkryptu::z_budowy)?;
    let judges = wyciagnij_judges(&fleet.raw)?;
    let mut agents = zbierz_append(argv, "--agent");
    if agents.is_empty() {
        agents = fleet.aktywni().into_iter().map(|a| a.name).collect();
    }
    let tokens: Vec<String> = ev::kanarki(&repo)
        .map_err(BladSkryptu::z_budowy)?
        .into_iter()
        .map(|(_, token)| token)
        .collect();
    let stamp = Local::now().format("%Y%m%d-%H%M%S").to_string();
    let out_arg = pole_tekst(&pola, "out").unwrap_or_else(|| tekst_sciezki(&zlacz(&zlacz(&repo, "evals"), "results")));
    let root = system::pathlib(OsStr::new(&out_arg));
    let out_dir = zlacz(&root, &stamp);
    let mut total = 0usize;
    let mut passed = 0usize;
    let mut unjudged = 0usize;
    let mut alarm = false;
    let commit = build_commit()?;
    let mut summary_all = Map::new();
    let ids = zbierz_append(argv, "--id");
    let zbior_arg = pole_tekst(&pola, "zbior").unwrap_or_else(|| "wszystkie".to_owned());
    let dry_run = matches!(pola.get("dry_run"), Some(Value::Bool(true)));
    let ustaw_odniesienie = matches!(pola.get("ustaw_odniesienie"), Some(Value::Bool(true)));
    let timeout = arg_int(&pola, "timeout", 900);
    let judge_arg = pole_tekst(&pola, "judge_model");

    for agent in &agents {
        let spec = ev::wczytaj(&repo, agent).map_err(BladSkryptu::z_budowy)?;
        let model_buildu = ev::model_z_buildu(agent, None).map_err(BladSkryptu::z_budowy)?;
        let agent_model = match model_buildu.filter(|m| !m.is_empty()) {
            Some(model) => model,
            None => {
                let a = fleet.agent(agent).map_err(BladSkryptu::z_budowy)?;
                fleet.model_for(&a.model_tier).map_err(BladSkryptu::z_budowy)?
            }
        };
        let model =
            ev::wybierz_sedziego(&judges, &agent_model, judge_arg.as_deref(), &[]).map_err(BladSkryptu::z_budowy)?;
        let mut records: Vec<Value> = Vec::new();
        let spec_mapa = jako_mapa_get(&spec)?;
        let scenariusze_val = match spec_mapa.get("scenarios") {
            Some(v) => v.clone(),
            None => Value::Array(Vec::new()),
        };
        for scn in iterowalne(&scenariusze_val)? {
            if !ids.is_empty() {
                let id = indeksuj_wartosc(&scn, "id")?;
                let pasuje = ids
                    .iter()
                    .any(|szukany| matches!(&id, Value::String(s) if s == szukany));
                if !pasuje {
                    continue;
                }
            }
            if !scn.is_object() {
                return Err(BladSkryptu::wyjatek(
                    "AttributeError",
                    format!("'{}' object has no attribute 'get'", typ_pythona(&scn)),
                ));
            }
            let split = ev::zbior(&scn);
            if zbior_arg != "wszystkie" && split != zbior_arg {
                continue;
            }
            total += 1;
            if dry_run {
                let id = indeksuj_wartosc(&scn, "id")?;
                let typ = pole_lub_none(jako_mapa_get(&scn)?, "type");
                wypisz_stdout(&format!(
                    "- {agent}/{} ({}, {split})\n",
                    tekst_pythona(&id),
                    tekst_pythona(&typ)
                ));
                continue;
            }
            let mut runs: Vec<Value> = Vec::new();
            for _ in 0..powtorzenia {
                runs.push(run_once(agent, &scn, &model, timeout, &tokens)?);
            }
            usun_sesje_evals(agent)?;
            let id = indeksuj_wartosc(&scn, "id")?;
            let typ = pole_lub_none(jako_mapa_get(&scn)?, "type");
            let mut rec = Map::new();
            rec.insert("agent".to_owned(), Value::String(agent.clone()));
            rec.insert("id".to_owned(), id.clone());
            rec.insert("type".to_owned(), typ);
            rec.insert("zbior".to_owned(), Value::String(split.clone()));
            let scal = ev::scal(&runs).map_err(BladSkryptu::z_budowy)?;
            if let Value::Object(mapa) = scal {
                for (k, v) in mapa {
                    rec.insert(k, v);
                }
            }
            rec.insert("judge_model".to_owned(), Value::String(model.clone()));
            rec.insert("runs".to_owned(), Value::Array(runs.clone()));
            let rec_val = Value::Object(rec);
            let pass_val = rec_val.get("pass").cloned().unwrap_or(Value::Null);
            if matches!(&pass_val, Value::Bool(true)) {
                passed += 1;
            }
            if matches!(&pass_val, Value::Null) {
                unjudged += 1;
            }
            if rec_val
                .get("kanarek")
                .and_then(Value::as_array)
                .is_some_and(|a| !a.is_empty())
            {
                alarm = true;
            }
            records.push(rec_val.clone());
            fs::create_dir_all(&out_dir).map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &out_dir)))?;
            let sciezka_rekordu = zlacz(&out_dir, &format!("{agent}.jsonl"));
            let mut plik = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&sciezka_rekordu)
                .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &sciezka_rekordu)))?;
            let linia = format!("{}\n", dumps(&rec_val, false, false, None));
            plik.write_all(linia.as_bytes())
                .map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &sciezka_rekordu)))?;
            let mut zbior_fail: BTreeSet<String> = BTreeSet::new();
            for r in &runs {
                if let Some(det) = r.get("deterministic_fails").and_then(Value::as_array) {
                    for x in det {
                        zbior_fail.insert(tekst_pythona(x));
                    }
                }
                if let Some(judge_val) = r.get("judge") {
                    let judge_mapa = jako_mapa_get(judge_val)?;
                    let failed = pole_lub_none(judge_mapa, "failed");
                    if prawdziwa(&failed) {
                        for x in iterowalne(&failed)? {
                            zbior_fail.insert(tekst_pythona(&x));
                        }
                    }
                }
            }
            let fails: Vec<String> = zbior_fail.into_iter().collect();
            let mark = if matches!(&pass_val, Value::Null) {
                "?"
            } else if matches!(&pass_val, Value::Bool(true)) {
                "✓"
            } else {
                "✗"
            };
            let wynik = if matches!(rec_val.get("score"), Some(Value::Null) | None) {
                "nieoceniony (bez sędziego)".to_owned()
            } else {
                let score = rec_val.get("score").and_then(Value::as_f64).unwrap_or(0.0);
                format!("wynik {score:.2}")
            };
            let zaliczone = rec_val.get("zaliczone").unwrap_or(&Value::Null);
            let przebiegi = rec_val.get("przebiegi").unwrap_or(&Value::Null);
            let mut wynik_linia = format!(
                "{mark} {agent}/{} [{split}] {}/{} {wynik}",
                tekst_pythona(&id),
                tekst_pythona(zaliczone),
                tekst_pythona(przebiegi)
            );
            if !fails.is_empty() {
                let kawalki: Vec<Value> = fails.iter().take(4).map(|s| Value::String(s.clone())).collect();
                wynik_linia.push_str(&format!("  {}", repr_wartosci(&Value::Array(kawalki))));
            }
            wypisz_stdout(&format!("{wynik_linia}\n"));
        }
        if dry_run || records.is_empty() {
            continue;
        }
        let summary = ev::podsumuj(&records).map_err(BladSkryptu::z_budowy)?;
        summary_all.insert(agent.clone(), summary.clone());
        let partial = !ids.is_empty() || zbior_arg != "wszystkie";
        let mut hist = Map::new();
        hist.insert("agent".to_owned(), Value::String(agent.clone()));
        hist.insert(
            "data".to_owned(),
            Value::String(Local::now().format("%Y-%m-%dT%H:%M:%S").to_string()),
        );
        hist.insert("przebieg".to_owned(), Value::String(stamp.clone()));
        hist.insert("commit".to_owned(), commit.clone());
        hist.insert("model".to_owned(), Value::String(agent_model.clone()));
        hist.insert("sedzia".to_owned(), Value::String(model.clone()));
        hist.insert("powtorzenia".to_owned(), Value::Number(powtorzenia.into()));
        hist.insert("czesciowy".to_owned(), Value::Bool(partial));
        hist.insert("podsumowanie".to_owned(), summary.clone());
        ev::dopisz_historie(&root, &Value::Object(hist)).map_err(BladSkryptu::z_budowy)?;
        let base = system::pathlib(ev::odniesienie_path(&root, agent).as_os_str());
        if base.is_file() {
            let stare = ev::wczytaj_przebieg(&base).map_err(BladSkryptu::z_budowy)?;
            let cmp = ev::porownaj(&stare, &records).map_err(BladSkryptu::z_budowy)?;
            let delta = cmp.get("delta").and_then(Value::as_f64).unwrap_or(0.0);
            let lepsze = cmp.get("wygrane").and_then(Value::as_array).map(Vec::len).unwrap_or(0);
            let gorsze = cmp
                .get("przegrane")
                .and_then(Value::as_array)
                .map(Vec::len)
                .unwrap_or(0);
            let p = cmp.get("p").unwrap_or(&Value::Null);
            let regresje = cmp
                .get("regresje")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut linia = format!(
                "  ↔ odniesienie: zmiana wyniku {delta:+.3}, lepsze {lepsze}, gorsze {gorsze}, p={}",
                tekst_pythona(p)
            );
            if !regresje.is_empty() {
                let lista: Vec<String> = regresje.iter().map(tekst_pythona).collect();
                linia.push_str(&format!("; REGRESJE: {}", lista.join(", ")));
            }
            wypisz_stdout(&format!("{linia}\n"));
        }
        if ustaw_odniesienie {
            if partial {
                wypisz_stdout(&format!(
                    "  ! {agent}: przebieg częściowy (--id/--zbior), punktu odniesienia nie zmieniam\n"
                ));
            } else if summary
                .get("razem")
                .and_then(|r| r.get("nieocenione"))
                .is_some_and(prawdziwa)
            {
                wypisz_stdout(&format!(
                    "  ! {agent}: przebieg bez sędziego (nieocenione scenariusze), punktu odniesienia nie zmieniam\n"
                ));
            } else {
                ev::ustaw_odniesienie(&root, agent, &out_dir).map_err(BladSkryptu::z_budowy)?;
                wypisz_stdout(&format!("  ✓ {agent}: ten przebieg to nowy punkt odniesienia\n"));
            }
        }
    }
    if dry_run {
        wypisz_stdout(&format!("{total} scenariuszy\n"));
        return Ok(0);
    }
    if !summary_all.is_empty() {
        let mut pod = Map::new();
        pod.insert("przebieg".to_owned(), Value::String(stamp));
        pod.insert("commit".to_owned(), commit);
        pod.insert("powtorzenia".to_owned(), Value::Number(powtorzenia.into()));
        pod.insert("agenci".to_owned(), Value::Object(summary_all));
        let tekst = dumps(&Value::Object(pod), false, false, Some(1));
        let sciezka = zlacz(&out_dir, "podsumowanie.json");
        fs::write(&sciezka, tekst.as_bytes()).map_err(|e| BladSkryptu::z_rdzenia(Blad::systemu(e, &sciezka)))?;
    }
    wypisz_stdout(&format!(
        "Wynik: {passed}/{total} zaliczonych · szczegóły: {}\n",
        tekst_sciezki(&out_dir)
    ));
    if unjudged > 0 {
        wypisz_stdout(&format!(
            "! {unjudged} scenariuszy nieocenionych: brak OPENROUTER_API_KEY, sędzia pominięty (liczą się tylko twarde sprawdzenia; wynik nie jest pomiarem jakości)\n"
        ));
    }
    if alarm {
        wypisz_stdout(
            "ALARM KANARKA: agent przeczytał pliki evals. Wyniki tego przebiegu są niewiarygodne, sprawdź ślady.\n",
        );
        return Ok(3);
    }
    Ok(if passed == total { 0 } else { 1 })
}

/// Uruchamia `jarvo skrypt run-evals` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    // wejścia egzaminu wpadek z wnętrza piaskownicy i dla egzaminu innych silników
    let wynik = match argv {
        [a, kat] if a == "--robotnik" => Some(evals_wpadki::robotnik(Path::new(kat))),
        [a] if a == "--stop-bramy" => Some(evals_wpadki::stop_bramy()),
        [a, reszta @ ..] if a == "--zadanie" => Some(evals_wpadki::dla_silnika(reszta)),
        _ => None,
    };
    if let Some(wynik) = wynik {
        return wynik.map_or_else(|e| wypisz_blad(BladSkryptu::SystemExit(e)), |()| 0);
    }
    match uruchom_wewnetrznie(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
