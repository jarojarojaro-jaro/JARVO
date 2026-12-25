//! Antigravity CLI przez nakładkę `agyr` (próby 10.12): polecenie jednej tury i tłumacz stream-json na słownik omp.
//!
//! `wynik_polecenia` zdejmuje nagłówek `run_command` i rozpoznaje kod wyjścia. Tłumacz Agy rozszerza bazowy tłumacz
//! Groka: tekst idzie deltami `agent_response`, a `result.response` bierze tylko wtedy, gdy w turze nie było żadnej
//! delty. Ustawienia i polecenie Agy liczą to samo, co wcześniej robił adapter w Pythonie. Blokada konta czeka na
//! plik `~/.jarvo/silniki/agy.lock` z przerwalnym czekaniem.

use crate::grok::{self, wartosc_tekstu};
use std::collections::HashSet;
use std::ffi::OsStr;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::przenosne::Blokada;
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_fundament::wzor_py::wzor_py;
use jarvo_fundament::{Blad, system};

/// Domyślny model Agy, gdy konfiguracja skrzynki go nie podaje.
pub const MODEL: &str = "gemini-4-neon-medium";
/// Bajty UTF-8 promptu w argumencie (limit jednego argumentu: 131072).
pub const PROMPT_MAKS: usize = 100_000;
/// Ile sekund czeka blokada konta na zwolnienie poprzedniej tury.
pub const CZEKAJ_BLOKADY_S: f64 = 60.0;
/// Przerwa między próbami blokady konta.
pub const KROK_BLOKADY_S: f64 = 0.2;
/// Komunikat `Odmowa` po zajętej blokadzie konta.
pub const ZAJETE: &str = "agy zajęte przez inną rozmowę";
/// Elementy ścieżki blokady konta względem katalogu domowego.
pub const BLOKADA_DOMYSLNA: [&str; 3] = [".jarvo", "silniki", "agy.lock"];
/// Wzór nagłówka `run_command` z kodem wyjścia i opcjonalnym wyjściem.
pub const WZOR_WYNIKU: &str =
    r"(?s)\ACommand exited with code (-?\d+)\.\n\n(?:Command output:\n(.*)|No output from the command\.\s*)\z";

static WYNIK: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(WZOR_WYNIKU)).unwrap());

/// `int(s)` dla napisu z wzoru: czy liczba jest różna od zera i jej dziesiętna postać jak `str(int(s))`.
fn int_python(s: &str) -> (bool, String) {
    let (znak, cyfry) = match s.strip_prefix('-') {
        Some(reszta) => ("-", reszta),
        None => ("", s),
    };
    let cyfry = cyfry.trim_start_matches('0');
    if cyfry.is_empty() {
        return (false, "0".to_owned());
    }
    (true, format!("{znak}{cyfry}"))
}

/// Wyjście `run_command` bez nagłówka agy i czy to błąd (kod różny od zera); nieznany kształt zostaje bez zmian.
pub fn wynik_polecenia(surowy: &str) -> (String, bool) {
    let t = surowy.replace("\r\n", "\n");
    let Some(m) = WYNIK.captures(&t) else {
        return (t, false);
    };
    let kod_tekst = m.get(1).map_or("", |x| x.as_str());
    let (blad, kod) = int_python(kod_tekst);
    let mut tekst = m.get(2).map_or("", |x| x.as_str()).to_owned();
    if blad {
        if !tekst.is_empty() {
            tekst.push('\n');
        }
        tekst.push_str("kod wyjścia ");
        tekst.push_str(&kod);
    }
    (tekst, blad)
}

/// `Path.home() / ".jarvo" / "silniki" / "agy.lock"`.
pub fn blokada_domyslna() -> Result<PathBuf, Blad> {
    Ok(zlacz_wiele(&system::dom()?, &BLOKADA_DOMYSLNA))
}

/// Tłumacz zdarzeń agy na bazowym tłumaczu Groka: pamięta, czy w turze była delta i które narzędzia są w toku.
#[derive(Debug, Default)]
pub struct Tlumacz {
    pub base: grok::Tlumacz,
    byl_tekst: bool,
    otwarte: HashSet<String>,
}

/// Delta tekstu trafia do `delty` bazowego tłumacza i jako `text_delta`.
fn delta(tl: &mut Tlumacz, d: &str) -> Vec<Value> {
    if d.is_empty() {
        return Vec::new();
    }
    tl.base.delty.push_str(d);
    tl.byl_tekst = true;
    let mut pola = Map::new();
    pola.insert("delta".to_owned(), Value::String(d.to_owned()));
    vec![grok::aktualizacja("text_delta", pola)]
}

/// Jedno zdarzenie agy na listę zdarzeń wspólnego słownika.
pub fn zdarzenie(tl: &mut Tlumacz, e: &Value) -> Vec<Value> {
    let puste = Map::new();
    let mapa = e.as_object().unwrap_or(&puste);
    match mapa.get("event").and_then(Value::as_str) {
        Some("init") => {
            let i = mapa.get("init").and_then(Value::as_object).unwrap_or(&puste);
            tl.base.sesja = wartosc_tekstu(mapa.get("conversation_id"), "");
            tl.base.model = wartosc_tekstu(i.get("model"), "");
        }
        Some("step_update") => {
            let s_wartosc = mapa.get("step_update");
            let s = s_wartosc.and_then(Value::as_object).unwrap_or(&puste);
            match s.get("step_type").and_then(Value::as_str) {
                Some("agent_response") => {
                    let out = delta(tl, &wartosc_tekstu(s.get("text_delta"), ""));
                    if s.get("state").and_then(Value::as_str) == Some("DONE") {
                        tl.base.granica();
                    }
                    return out;
                }
                Some("tool") => return krok(tl, s),
                _ => {}
            }
        }
        Some("result") => {
            let r = mapa.get("result").and_then(Value::as_object).unwrap_or(&puste);
            return wynik(tl, r);
        }
        _ => {}
    }
    Vec::new()
}

/// Start narzędzia przy pierwszym zdarzeniu kroku, koniec przy `DONE`.
fn krok(tl: &mut Tlumacz, s: &Map<String, Value>) -> Vec<Value> {
    let puste = Map::new();
    let info = s.get("tool_info").and_then(Value::as_object).unwrap_or(&puste);
    let p = info.get("parameters").and_then(Value::as_object).unwrap_or(&puste);
    let obca_wartosc = s
        .get("tool_name")
        .filter(|v| prawdziwa(v))
        .or_else(|| info.get("name").filter(|v| prawdziwa(v)));
    let obca = match obca_wartosc {
        Some(v) => tekst_pythona(v),
        None => "narzedzie".to_owned(),
    };
    let polecenie = obca == "run_command";
    let nazwa = if polecenie { "bash".to_owned() } else { obca };
    let args = if polecenie {
        let mut mapa = Map::new();
        let command = p
            .get("CommandLine")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_default();
        mapa.insert("command".to_owned(), Value::String(command));
        Value::Object(mapa)
    } else {
        Value::Object(p.clone())
    };
    let ident = format!(
        "k{}",
        s.get("step_index").map_or_else(|| "None".to_owned(), tekst_pythona)
    );
    let mut out = Vec::new();
    if tl.otwarte.insert(ident.clone()) {
        let tekst = tl.base.tekst();
        let mut tresc = Vec::new();
        if !tekst.is_empty() {
            let mut czesc = Map::new();
            czesc.insert("type".to_owned(), Value::String("text".to_owned()));
            czesc.insert("text".to_owned(), Value::String(tekst));
            tresc.push(Value::Object(czesc));
        }
        let mut tool_call = Map::new();
        tool_call.insert("type".to_owned(), Value::String("toolCall".to_owned()));
        tool_call.insert("id".to_owned(), Value::String(ident.clone()));
        tool_call.insert("name".to_owned(), Value::String(nazwa.clone()));
        tool_call.insert("arguments".to_owned(), args.clone());
        tresc.push(Value::Object(tool_call));
        let mut message = Map::new();
        message.insert("role".to_owned(), Value::String("assistant".to_owned()));
        message.insert("content".to_owned(), Value::Array(tresc));
        let mut message_end = Map::new();
        message_end.insert("type".to_owned(), Value::String("message_end".to_owned()));
        message_end.insert("message".to_owned(), Value::Object(message));
        let mut start = Map::new();
        start.insert("type".to_owned(), Value::String("tool_execution_start".to_owned()));
        start.insert("toolCallId".to_owned(), Value::String(ident.clone()));
        start.insert("toolName".to_owned(), Value::String(nazwa.clone()));
        start.insert("args".to_owned(), args);
        start.insert("intent".to_owned(), Value::String(String::new()));
        out.push(Value::Object(message_end));
        out.push(Value::Object(start));
    }
    if s.get("state").and_then(Value::as_str) != Some("DONE") {
        return out;
    }
    tl.otwarte.remove(&ident);
    let surowy = match info.get("output") {
        Some(Value::String(tekst)) => tekst.clone(),
        _ => String::new(),
    };
    let (tekst, blad) = if polecenie {
        wynik_polecenia(&surowy)
    } else {
        (surowy, false)
    };
    let mut koniec = Map::new();
    koniec.insert("type".to_owned(), Value::String("tool_execution_end".to_owned()));
    koniec.insert("toolCallId".to_owned(), Value::String(ident));
    koniec.insert("toolName".to_owned(), Value::String(nazwa));
    koniec.insert("result".to_owned(), Value::String(tekst));
    koniec.insert("isError".to_owned(), Value::Bool(blad));
    out.push(Value::Object(koniec));
    out
}

/// Usage, końcowy tekst (gdy nie było delt) i `prompt_result`.
fn wynik(tl: &mut Tlumacz, r: &Map<String, Value>) -> Vec<Value> {
    let puste = Map::new();
    let u = r.get("usage").and_then(Value::as_object).unwrap_or(&puste);
    let mut usage = Map::new();
    usage.insert(
        "inputTokens".to_owned(),
        u.get("input_tokens").cloned().unwrap_or(Value::Null),
    );
    usage.insert(
        "outputTokens".to_owned(),
        u.get("output_tokens").cloned().unwrap_or(Value::Null),
    );
    usage.insert(
        "cacheReadTokens".to_owned(),
        u.get("cache_read_tokens").cloned().unwrap_or(Value::Null),
    );
    tl.base.usage = Value::Object(usage);
    let mut out = if tl.byl_tekst {
        Vec::new()
    } else {
        delta(tl, &wartosc_tekstu(r.get("response"), ""))
    };
    let tekst = tl.base.tekst();
    if !tekst.is_empty() {
        let mut czesc = Map::new();
        czesc.insert("type".to_owned(), Value::String("text".to_owned()));
        czesc.insert("text".to_owned(), Value::String(tekst));
        let mut message = Map::new();
        message.insert("role".to_owned(), Value::String("assistant".to_owned()));
        message.insert("content".to_owned(), Value::Array(vec![Value::Object(czesc)]));
        let mut zdarzenie = Map::new();
        zdarzenie.insert("type".to_owned(), Value::String("message_end".to_owned()));
        zdarzenie.insert("message".to_owned(), Value::Object(message));
        out.push(Value::Object(zdarzenie));
    }
    let status = wartosc_tekstu(r.get("status"), "");
    let blad = wartosc_tekstu(r.get("error"), "");
    let mut wynik = Map::new();
    wynik.insert("type".to_owned(), Value::String("prompt_result".to_owned()));
    wynik.insert("status".to_owned(), Value::String("completed".to_owned()));
    wynik.insert("sessionSettled".to_owned(), Value::Bool(true));
    if status != "SUCCESS" && blad == "interrupted" {
        wynik.insert("status".to_owned(), Value::String("aborted".to_owned()));
    } else if status != "SUCCESS" {
        wynik.insert("status".to_owned(), Value::String("error".to_owned()));
        let opis = if !blad.is_empty() {
            blad
        } else if !status.is_empty() {
            status
        } else {
            "tura z błędem".to_owned()
        };
        let mut error = Map::new();
        error.insert("message".to_owned(), Value::String(format!("agy: {opis}")));
        wynik.insert("error".to_owned(), Value::Object(error));
    }
    out.push(Value::Object(wynik));
    out
}

/// Ustawienia Agy z konfiguracji skrzynki i otoczenia: program i model wpisu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ustawienia {
    pub program: String,
    pub model_wpisu: String,
}

/// `Agy.__init__`: `program` i `model_wpisu` z `cfg` oraz `JARVO_AGY`.
pub fn ustawienia(cfg: &Value, env_agy: Option<&OsStr>) -> Result<Ustawienia, Blad> {
    let dom = system::dom()?;
    let zapas = zlacz_wiele(&dom, &[".local", "bin", "agyr"]);
    let mapa = cfg.as_object();
    let model_wpisu = wartosc_tekstu(mapa.and_then(|m| m.get("model")), MODEL);
    let program = match env_agy {
        Some(wartosc) if !wartosc.is_empty() => wartosc.to_string_lossy().into_owned(),
        _ => {
            let program_tekst = wartosc_tekstu(mapa.and_then(|m| m.get("program")), "");
            let rozwin = system::rozwin_dom_os(OsStr::new(&program_tekst));
            if !rozwin.is_empty() {
                rozwin.to_string_lossy().into_owned()
            } else {
                match jarvo_fundament::przenosne::program(OsStr::new("agyr"), None) {
                    Some(sciezka) => sciezka.to_string_lossy().into_owned(),
                    None => tekst_sciezki(&zapas),
                }
            }
        }
    };
    Ok(Ustawienia { program, model_wpisu })
}

/// Wynik `Agy.przygotuj`: oczyszczona treść do zapisania (gdy duży prompt), flaga pliku i polecenie procesu.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Przygotowanie {
    pub tresc: String,
    pub do_pliku: bool,
    pub polecenie: Vec<String>,
}

/// `Agy.przygotuj`: usuwa NUL, duży prompt kieruje do pliku i buduje argumenty `agyr`.
pub fn przygotuj(program: &str, model_wpisu: &str, wznow: &str, plik: &str, tresc: &str) -> Przygotowanie {
    let tresc = tresc.replace('\0', "");
    let do_pliku = tresc.len() > PROMPT_MAKS;
    let tresc_polecenia = if do_pliku {
        format!("Twoje zadanie i cały kontekst są w pliku {plik}. Przeczytaj go w całości i wykonaj.")
    } else {
        tresc.clone()
    };
    let mut cmd = vec![
        program.to_owned(),
        "--model".to_owned(),
        model_wpisu.to_owned(),
        "--disable-slash-commands".to_owned(),
        "--dangerously-skip-permissions".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
    ];
    if !wznow.is_empty() {
        cmd.push("--conversation".to_owned());
        cmd.push(wznow.to_owned());
    }
    cmd.push("-p".to_owned());
    cmd.push(tresc_polecenia);
    Przygotowanie {
        tresc,
        do_pliku,
        polecenie: cmd,
    }
}

/// Błąd zajęcia blokady konta: minął czas czekania albo błąd pliku lub przerwanie.
#[derive(Debug)]
pub enum BladBlokady {
    /// Blokada zajęta dłużej niż czas czekania: `Odmowa(ZAJETE)`.
    Zajete,
    /// Błąd systemu albo przerwanie sygnałem.
    Rdzen(Blad),
}

impl From<Blad> for BladBlokady {
    fn from(blad: Blad) -> Self {
        BladBlokady::Rdzen(blad)
    }
}

/// Zajmuje blokadę konta Agy: próbuje bez czekania co `KROK_BLOKADY_S` do `czekaj_s`, z przerwalnym czekaniem.
/// Na Windows (brak `fcntl` w Pythonie) blokada nie działa, jak w oryginale.
pub fn zajmij_blokade(
    sciezka: &Path,
    czekaj_s: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Blokada>, BladBlokady> {
    #[cfg(windows)]
    {
        let _ = (sciezka, czekaj_s, przerwanie);
        Ok(None)
    }
    #[cfg(unix)]
    {
        use std::time::Instant;

        use jarvo_fundament::przenosne::{Zamek, zajety};
        use jarvo_fundament::{limit_czasu, sen_z_przerwaniem, sprawdz_przerwanie};

        let limit = limit_czasu(czekaj_s);
        let start = Instant::now();
        loop {
            sprawdz_przerwanie(przerwanie)?;
            let zamek = Zamek::new(sciezka, false);
            match zamek.zajmij(przerwanie) {
                Ok(blokada) => return Ok(Some(blokada)),
                Err(blad) if zajety(&blad) => {
                    if start.elapsed() >= limit {
                        return Err(BladBlokady::Zajete);
                    }
                    sen_z_przerwaniem(KROK_BLOKADY_S, przerwanie)?;
                }
                Err(blad) => return Err(BladBlokady::Rdzen(blad)),
            }
        }
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    #[cfg(unix)]
    use jarvo_fundament::testowe::Katalog;

    #[cfg(unix)]
    fn bez_przerwania() -> io::Result<()> {
        Ok(())
    }

    #[test]
    fn wynik_polecenia_rozpoznaje_kody_i_brak_wyjscia() {
        assert_eq!(
            wynik_polecenia("Command exited with code 0.\n\nCommand output:\r\nlinia\r\n"),
            ("linia\n".to_owned(), false)
        );
        assert_eq!(
            wynik_polecenia("Command exited with code 1.\n\nNo output from the command.\n"),
            ("kod wyjścia 1".to_owned(), true)
        );
        assert_eq!(
            wynik_polecenia("Command exited with code -7.\n\nCommand output:\nBłąd\n"),
            ("Błąd\n\nkod wyjścia -7".to_owned(), true)
        );
        assert_eq!(
            wynik_polecenia("Command exited with code -0.\n\nNo output from the command."),
            (String::new(), false)
        );
        assert_eq!(
            wynik_polecenia("zwykłe\r\ntekst\r"),
            ("zwykłe\ntekst\r".to_owned(), false)
        );
    }

    #[test]
    fn zdarzenia_tury_na_wspolny_slownik() {
        let krok = |stan: &str, wyjscie: &str| {
            serde_json::json!({"event": "step_update", "step_update": {"step_type": "tool", "step_index": 3,
                "tool_name": "run_command", "state": stan,
                "tool_info": {"parameters": {"CommandLine": "ls"}, "output": wyjscie}}})
        };
        let mut t = Tlumacz::default();
        for (e, oczekiwane) in [
            (
                serde_json::json!({"event": "init", "conversation_id": "c1", "init": {"model": "gemini"}}),
                serde_json::json!([]),
            ),
            (
                serde_json::json!({"event": "step_update",
                    "step_update": {"step_type": "agent_response", "text_delta": "Sprawdzam", "state": "DONE"}}),
                serde_json::json!([{"type": "message_update",
                    "assistantMessageEvent": {"type": "text_delta", "delta": "Sprawdzam"}}]),
            ),
            (
                krok("RUNNING", ""),
                serde_json::json!([
                    {"type": "message_end", "message": {"role": "assistant", "content": [
                        {"type": "text", "text": "Sprawdzam"},
                        {"type": "toolCall", "id": "k3", "name": "bash", "arguments": {"command": "ls"}}]}},
                    {"type": "tool_execution_start", "toolCallId": "k3", "toolName": "bash",
                        "args": {"command": "ls"}, "intent": ""}]),
            ),
            (
                krok("DONE", "Command exited with code 2.\n\nCommand output:\nbrak"),
                serde_json::json!([{"type": "tool_execution_end", "toolCallId": "k3", "toolName": "bash",
                    "result": "brak\nkod wyjścia 2", "isError": true}]),
            ),
            (
                serde_json::json!({"event": "result", "result": {"status": "ERROR", "error": "limit",
                    "response": "pomijane po delcie", "usage": {"input_tokens": 5}}}),
                serde_json::json!([{"type": "prompt_result", "status": "error", "sessionSettled": true,
                    "error": {"message": "agy: limit"}}]),
            ),
        ] {
            assert_eq!(Value::Array(zdarzenie(&mut t, &e)), oczekiwane);
        }
        assert_eq!((t.base.model.as_str(), t.base.sesja.as_str()), ("gemini", "c1"));
        assert_eq!(t.base.usage["inputTokens"], 5);

        let bez_delt = serde_json::json!({"event": "result", "result": {"status": "SUCCESS", "response": "Gotowe"}});
        assert_eq!(
            Value::Array(zdarzenie(&mut Tlumacz::default(), &bez_delt)),
            serde_json::json!([
                {"type": "message_update", "assistantMessageEvent": {"type": "text_delta", "delta": "Gotowe"}},
                {"type": "message_end",
                    "message": {"role": "assistant", "content": [{"type": "text", "text": "Gotowe"}]}},
                {"type": "prompt_result", "status": "completed", "sessionSettled": true}])
        );
    }

    #[test]
    fn przygotuj_usuwa_nul_i_przelacza_duzy_prompt_na_plik() {
        let maly = format!("a\0b{}", "x".repeat(PROMPT_MAKS - 3));
        let wynik = przygotuj("agyr", "model", "", "/tmp/p.md", &maly);
        assert!(!wynik.do_pliku);
        assert_eq!(wynik.tresc, format!("ab{}", "x".repeat(PROMPT_MAKS - 3)));
        assert_eq!(wynik.polecenie.last().unwrap().as_str(), wynik.tresc.as_str());

        let dokladnie = "a".repeat(PROMPT_MAKS);
        let wynik = przygotuj("agyr", "model", "cid", "/tmp/p.md", &dokladnie);
        assert!(!wynik.do_pliku);
        assert!(wynik.polecenie.ends_with(&[
            "--conversation".to_owned(),
            "cid".to_owned(),
            "-p".to_owned(),
            dokladnie,
        ]));

        let za_duzy = format!("{}ż", "a".repeat(PROMPT_MAKS - 1));
        let wynik = przygotuj("agyr", "model", "", "/tmp/p.md", &za_duzy);
        assert!(wynik.do_pliku);
        assert_eq!(wynik.tresc, za_duzy);
        assert_eq!(
            wynik.polecenie.last().unwrap().as_str(),
            "Twoje zadanie i cały kontekst są w pliku /tmp/p.md. Przeczytaj go w całości i wykonaj."
        );
    }

    #[test]
    fn ustawienia_env_wygrywa_i_rozwin_dom() {
        let cfg = serde_json::json!({"model": "", "program": "~/bin/agyr"});
        let ust = ustawienia(&cfg, Some(OsStr::new("/x/agyr"))).unwrap();
        assert_eq!(ust.program, "/x/agyr");
        assert_eq!(ust.model_wpisu, MODEL);

        let ust = ustawienia(&cfg, Some(OsStr::new(""))).unwrap();
        let rozwin = system::rozwin_dom_os(OsStr::new("~/bin/agyr"));
        assert_eq!(ust.program, rozwin.to_string_lossy().into_owned());

        let dom = system::dom().unwrap();
        let cfg = serde_json::json!({"model": 7, "program": ""});
        let ust = ustawienia(&cfg, None).unwrap();
        assert_eq!(ust.model_wpisu, "7");
        let zapas = tekst_sciezki(&zlacz_wiele(&dom, &[".local", "bin", "agyr"]));
        let oczekiwany = jarvo_fundament::przenosne::program(OsStr::new("agyr"), None)
            .map(|p| p.to_string_lossy().into_owned())
            .unwrap_or(zapas);
        assert_eq!(ust.program, oczekiwany);
        assert_eq!(blokada_domyslna().unwrap(), zlacz_wiele(&dom, &BLOKADA_DOMYSLNA));
    }

    #[cfg(unix)]
    #[test]
    fn blokada_zajeta_po_czasie_i_przerywalna() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("silniki").join("agy.lock");
        let pierwsza = zajmij_blokade(&p, 0.0, &mut bez_przerwania).unwrap().unwrap();
        let blad = zajmij_blokade(&p, 0.05, &mut bez_przerwania).unwrap_err();
        assert!(matches!(blad, BladBlokady::Zajete));

        let mut przerwano = false;
        let blad = zajmij_blokade(&p, 10.0, &mut || {
            przerwano = true;
            Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
        })
        .unwrap_err();
        assert!(przerwano);
        match blad {
            BladBlokady::Rdzen(blad) => {
                assert_eq!(
                    blad.zrodlo_systemu().map(io::Error::kind),
                    Some(io::ErrorKind::Interrupted)
                );
            }
            BladBlokady::Zajete => panic!("oczekiwano przerwania"),
        }

        drop(pierwsza);
        // proces utworzony właśnie przez inny test trzyma jeszcze przez chwilę odziedziczony deskryptor
        assert!(zajmij_blokade(&p, 10.0, &mut bez_przerwania).unwrap().is_some());
    }
}
