//! Grok Build (1.0.106, próby 10.12): polecenie jednej tury i tłumacz strumienia stream-json na słownik omp.
//!
//! `Tlumacz` zbiera delty tekstu w bloki, skleja odpowiedź przed `result` i zamienia `tool_call` na zdarzenia
//! `tool_execution_start`/`tool_execution_end`. `ustawienia`, `polecenie` i `srodowisko` liczą to samo, co
//! wcześniej robił adapter w Pythonie: katalog domowy Groka, program, model i argumenty procesu.

use std::ffi::OsStr;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_fundament::system;

pub(crate) fn wartosc_tekstu(v: Option<&Value>, domyslna: &str) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => domyslna.to_owned(),
    }
}

/// `_aktualizacja(typ, **pola)`: zdarzenie `message_update` ze słownikiem `assistantMessageEvent`.
pub(crate) fn aktualizacja(typ: &str, pola: Map<String, Value>) -> Value {
    let mut zdarzenie = Map::new();
    zdarzenie.insert("type".to_owned(), Value::String(typ.to_owned()));
    for (klucz, wartosc) in pola {
        zdarzenie.insert(klucz, wartosc);
    }
    let mut wynik = Map::new();
    wynik.insert("type".to_owned(), Value::String("message_update".to_owned()));
    wynik.insert("assistantMessageEvent".to_owned(), Value::Object(zdarzenie));
    Value::Object(wynik)
}

/// `_tekst_wiadomosci(m)`: tekst z części `type == "text"` wiadomości `assistant`.
fn tekst_wiadomosci(m: Option<&Value>) -> String {
    let tresc = match m {
        Some(Value::Object(mapa)) => mapa.get("content"),
        _ => None,
    };
    let Some(Value::Array(elementy)) = tresc else {
        return String::new();
    };
    let mut wynik = String::new();
    for element in elementy {
        let Value::Object(element) = element else {
            continue;
        };
        if element.get("type").and_then(Value::as_str) != Some("text") {
            continue;
        }
        if let Some(tekst) = element.get("text").filter(|v| prawdziwa(v)) {
            wynik.push_str(&tekst_pythona(tekst));
        }
    }
    wynik
}

/// Stan tłumacza jednej tury Groka.
#[derive(Debug)]
pub struct Tlumacz {
    pub sesja: String,
    pub model: String,
    pub usage: Value,
    pub delty: String,
    pub bloki: Vec<String>,
}

impl Default for Tlumacz {
    fn default() -> Self {
        Self::new()
    }
}

impl Tlumacz {
    pub fn new() -> Self {
        Self {
            sesja: String::new(),
            model: String::new(),
            usage: Value::Object(Map::new()),
            delty: String::new(),
            bloki: Vec::new(),
        }
    }

    /// Koniec bloku tekstu: bieżące delty trafiają do `bloki`.
    pub(crate) fn granica(&mut self) {
        if !self.delty.is_empty() {
            self.bloki.push(std::mem::take(&mut self.delty));
        }
    }

    /// Skleja oczekujące bloki tekstu, oddzielając je pustą linią i pomijając puste po `strip`.
    pub(crate) fn tekst(&mut self) -> String {
        self.granica();
        let bloki = std::mem::take(&mut self.bloki);
        bloki
            .iter()
            .filter_map(|blok| {
                let tekst = system::py_strip(blok);
                if tekst.is_empty() { None } else { Some(tekst) }
            })
            .collect::<Vec<_>>()
            .join("\n\n")
    }

    /// Jedno zdarzenie Groka na listę zdarzeń wspólnego słownika.
    pub fn zdarzenie(&mut self, e: &Value) -> Vec<Value> {
        let puste = Map::new();
        let mapa = match e {
            Value::Object(mapa) => mapa,
            _ => &puste,
        };
        let typ = mapa.get("type").and_then(Value::as_str);
        let pod = mapa.get("subtype").and_then(Value::as_str);
        match typ {
            Some("system") if pod == Some("init") => {
                self.sesja = wartosc_tekstu(mapa.get("session_id"), "");
                self.model = wartosc_tekstu(mapa.get("model"), "");
            }
            Some("thinking") => {
                self.granica();
                if pod == Some("delta")
                    && let Some(tekst) = mapa.get("text").filter(|v| prawdziwa(v))
                {
                    let mut pola = Map::new();
                    pola.insert("delta".to_owned(), Value::String(tekst_pythona(tekst)));
                    return vec![aktualizacja("thinking_delta", pola)];
                }
                if pod == Some("completed") {
                    return vec![aktualizacja("thinking_end", Map::new())];
                }
            }
            Some("assistant") => {
                let tekst = tekst_wiadomosci(mapa.get("message"));
                if !tekst.is_empty() && !self.delty.is_empty() && tekst == self.delty {
                    self.granica();
                } else if !tekst.is_empty() {
                    self.delty.push_str(&tekst);
                    let mut pola = Map::new();
                    pola.insert("delta".to_owned(), Value::String(tekst));
                    return vec![aktualizacja("text_delta", pola)];
                }
            }
            Some("tool_call") => return self.narzedzie(e, pod),
            Some("result") => {
                self.usage = match mapa.get("usage") {
                    Some(Value::Object(usage)) => Value::Object(usage.clone()),
                    _ => Value::Object(Map::new()),
                };
                let tekst = self.tekst();
                let mut wynik = Vec::new();
                if !tekst.is_empty() {
                    let mut tresc = Map::new();
                    tresc.insert("type".to_owned(), Value::String("text".to_owned()));
                    tresc.insert("text".to_owned(), Value::String(tekst));
                    let mut message = Map::new();
                    message.insert("role".to_owned(), Value::String("assistant".to_owned()));
                    message.insert("content".to_owned(), Value::Array(vec![Value::Object(tresc)]));
                    let mut zdarzenie = Map::new();
                    zdarzenie.insert("type".to_owned(), Value::String("message_end".to_owned()));
                    zdarzenie.insert("message".to_owned(), Value::Object(message));
                    wynik.push(Value::Object(zdarzenie));
                }
                let blad = mapa.get("is_error").is_some_and(prawdziwa);
                let mut koniec = Map::new();
                koniec.insert("type".to_owned(), Value::String("prompt_result".to_owned()));
                koniec.insert(
                    "status".to_owned(),
                    Value::String(if blad { "error" } else { "completed" }.to_owned()),
                );
                koniec.insert("sessionSettled".to_owned(), Value::Bool(true));
                if blad {
                    let opis = wartosc_tekstu(mapa.get("subtype"), "bez opisu");
                    let mut blad_map = Map::new();
                    blad_map.insert(
                        "message".to_owned(),
                        Value::String(format!("grok: tura z błędem ({opis})")),
                    );
                    koniec.insert("error".to_owned(), Value::Object(blad_map));
                }
                wynik.push(Value::Object(koniec));
                return wynik;
            }
            _ => {}
        }
        Vec::new()
    }

    fn narzedzie(&mut self, e: &Value, pod: Option<&str>) -> Vec<Value> {
        let puste = Map::new();
        let mapa = match e {
            Value::Object(mapa) => mapa,
            _ => &puste,
        };
        let tc = match mapa.get("tool_call") {
            Some(Value::Object(tc)) => tc,
            _ => &puste,
        };
        let klucz = tc
            .iter()
            .find_map(|(kandydat, wartosc)| {
                (kandydat.ends_with("ToolCall") && matches!(wartosc, Value::Object(_))).then_some(kandydat.as_str())
            })
            .unwrap_or("");
        let d = match tc.get(klucz) {
            Some(Value::Object(d)) if !d.is_empty() => d,
            _ => &puste,
        };
        let a = match d.get("args") {
            Some(Value::Object(a)) => a,
            _ => &puste,
        };
        let nazwa = if klucz == "shellToolCall" {
            "bash"
        } else {
            let bez = klucz.strip_suffix("ToolCall").unwrap_or(klucz);
            if bez.is_empty() { "narzedzie" } else { bez }
        };
        let ident = wartosc_tekstu(mapa.get("call_id"), "");

        if pod == Some("started") {
            let args = if nazwa == "bash" {
                let mut args = Map::new();
                args.insert(
                    "command".to_owned(),
                    Value::String(wartosc_tekstu(a.get("command"), "")),
                );
                Value::Object(args)
            } else {
                Value::Object(a.clone())
            };
            let tekst = self.tekst();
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
            tool_call.insert("name".to_owned(), Value::String(nazwa.to_owned()));
            tool_call.insert("arguments".to_owned(), args.clone());
            tresc.push(Value::Object(tool_call));
            let mut message = Map::new();
            message.insert("role".to_owned(), Value::String("assistant".to_owned()));
            message.insert("content".to_owned(), Value::Array(tresc));
            let mut koniec = Map::new();
            koniec.insert("type".to_owned(), Value::String("message_end".to_owned()));
            koniec.insert("message".to_owned(), Value::Object(message));
            let mut start = Map::new();
            start.insert("type".to_owned(), Value::String("tool_execution_start".to_owned()));
            start.insert("toolCallId".to_owned(), Value::String(ident));
            start.insert("toolName".to_owned(), Value::String(nazwa.to_owned()));
            start.insert("args".to_owned(), args);
            start.insert(
                "intent".to_owned(),
                Value::String(wartosc_tekstu(a.get("description"), "")),
            );
            return vec![Value::Object(koniec), Value::Object(start)];
        }
        if pod != Some("completed") {
            return Vec::new();
        }

        let r = match d.get("result") {
            Some(Value::Object(r)) => r,
            _ => &puste,
        };
        let ok = r.get("success");
        let (tekst, is_error) = match ok {
            Some(Value::Object(ok_map)) => {
                let tekst = ok_map
                    .get("stdout")
                    .and_then(Value::as_str)
                    .or_else(|| ok_map.get("content").and_then(Value::as_str))
                    .unwrap_or("")
                    .to_owned();
                (tekst, false)
            }
            _ => {
                let f = match r.get("failure") {
                    Some(Value::Object(f)) => f,
                    _ => &puste,
                };
                let mut tekst = String::new();
                if let Some(stdout) = f.get("stdout").and_then(Value::as_str) {
                    tekst.push_str(stdout);
                }
                if let Some(stderr) = f.get("stderr").and_then(Value::as_str) {
                    tekst.push_str(stderr);
                }
                if let Some(kod) = f.get("exitCode").filter(|v| !v.is_null()) {
                    if !tekst.is_empty() {
                        tekst.push('\n');
                    }
                    tekst.push_str("kod wyjścia ");
                    tekst.push_str(&tekst_pythona(kod));
                }
                (tekst, true)
            }
        };
        let mut koniec = Map::new();
        koniec.insert("type".to_owned(), Value::String("tool_execution_end".to_owned()));
        koniec.insert("toolCallId".to_owned(), Value::String(ident));
        koniec.insert("toolName".to_owned(), Value::String(nazwa.to_owned()));
        koniec.insert("result".to_owned(), Value::String(tekst));
        koniec.insert("isError".to_owned(), Value::Bool(is_error));
        vec![Value::Object(koniec)]
    }
}

/// Ustawienia Groka z konfiguracji skrzynki i otoczenia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Ustawienia {
    pub dom: PathBuf,
    pub program: String,
    pub model_wpisu: String,
}

/// `Grok.__init__`: `dom`, `program` i `model_wpisu` z `cfg` oraz `JARVO_GROK`.
pub fn ustawienia(cfg: &Value, env_grok: Option<&OsStr>) -> Ustawienia {
    let mapa = cfg.as_object();
    let dom_tekst = wartosc_tekstu(mapa.and_then(|m| m.get("dom")), "~/.grok");
    let dom = system::pathlib(system::rozwin_dom_os(OsStr::new(&dom_tekst)).as_os_str());
    let program = match env_grok {
        Some(wartosc) if !wartosc.is_empty() => wartosc.to_string_lossy().into_owned(),
        _ => {
            let program_tekst = wartosc_tekstu(mapa.and_then(|m| m.get("program")), "");
            let rozwin = system::rozwin_dom_os(OsStr::new(&program_tekst));
            if !rozwin.is_empty() {
                rozwin.to_string_lossy().into_owned()
            } else {
                tekst_sciezki(&zlacz_wiele(&dom, &["bin", "grok"]))
            }
        }
    };
    let model_wpisu = wartosc_tekstu(mapa.and_then(|m| m.get("model")), "");
    Ustawienia {
        dom,
        program,
        model_wpisu,
    }
}

/// Argumenty procesu Groka dla pliku z promptem.
pub fn polecenie(program: &str, plik: &Path, model_wpisu: &str, wznow: &str) -> Vec<String> {
    let mut cmd = vec![
        program.to_owned(),
        "--prompt-file".to_owned(),
        tekst_sciezki(plik),
        "--always-approve".to_owned(),
        "--no-memory".to_owned(),
        "--output-format".to_owned(),
        "stream-json".to_owned(),
        "--include-partial-messages".to_owned(),
    ];
    if !model_wpisu.is_empty() {
        cmd.push("-m".to_owned());
        cmd.push(model_wpisu.to_owned());
    }
    if !wznow.is_empty() {
        cmd.push("-r".to_owned());
        cmd.push(wznow.to_owned());
    }
    cmd
}

/// `Grok.srodowisko()`: `{"GROK_HOME": str(dom)}`.
pub fn srodowisko(dom: &Path) -> Value {
    let mut mapa = Map::new();
    mapa.insert("GROK_HOME".to_owned(), Value::String(tekst_sciezki(dom)));
    Value::Object(mapa)
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn aktualizacja_zachowuje_kolejnosc_i_nadpisuje_typ() {
        let mut pola = Map::new();
        pola.insert("delta".to_owned(), Value::String("x".to_owned()));
        pola.insert("type".to_owned(), Value::String("inny".to_owned()));
        let zdarzenie = aktualizacja("text_delta", pola);
        assert_eq!(zdarzenie["type"], "message_update");
        let event = zdarzenie["assistantMessageEvent"].as_object().unwrap();
        assert_eq!(
            event.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["type", "delta"]
        );
        assert_eq!(event["type"], "inny");
        assert_eq!(event["delta"], "x");
    }

    #[test]
    fn tekst_wiadomosci_pomija_zle_ksztalty() {
        assert_eq!(tekst_wiadomosci(None), "");
        assert_eq!(tekst_wiadomosci(Some(&json!("tekst"))), "");
        assert_eq!(tekst_wiadomosci(Some(&json!({"content": {"type": "text"}}))), "");
        let wiadomosc = json!({"content": [
            "nie slownik", {"type": "obraz", "text": "nie bierz"}, {"type": "text", "text": 0},
            {"type": "text", "text": "a"}, {"type": "text", "text": "b"}, {"type": "text"}
        ]});
        assert_eq!(tekst_wiadomosci(Some(&wiadomosc)), "ab");
    }

    #[test]
    fn tlumacz_bledny_wynik_i_nieznane_zdarzenia() {
        let mut tl = Tlumacz::new();
        assert!(tl.sesja.is_empty() && tl.model.is_empty() && tl.delty.is_empty() && tl.bloki.is_empty());
        assert_eq!(tl.usage, json!({}));
        assert!(tl.zdarzenie(&json!({"type": "user"})).is_empty());
        assert!(tl.zdarzenie(&json!("nie slownik")).is_empty());
        assert!(
            tl.zdarzenie(&json!({"type": "thinking", "subtype": "delta", "text": ""}))
                .is_empty()
        );
        let mysl = tl.zdarzenie(&json!({"type": "thinking", "subtype": "completed"}));
        assert_eq!(
            mysl,
            vec![json!({"type": "message_update", "assistantMessageEvent": {"type": "thinking_end"}})]
        );
        let bialy = json!({"type": "assistant", "message": {"content": [{"type": "text", "text": "   "}]}});
        assert_eq!(tl.zdarzenie(&bialy).len(), 1);
        let wynik = tl.zdarzenie(&json!({"type": "result", "subtype": "", "is_error": true}));
        assert_eq!(wynik.len(), 1);
        let wynik = wynik[0].as_object().unwrap();
        assert_eq!(
            wynik.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["type", "status", "sessionSettled", "error"]
        );
        assert_eq!(wynik["status"], "error");
        assert_eq!(wynik["error"]["message"], "grok: tura z błędem (bez opisu)");
        assert_eq!(tl.usage, json!({}));
    }

    #[test]
    fn tlumacz_narzedzie_granice() {
        let mut tl = Tlumacz::new();
        let bez_nazwy = tl.zdarzenie(&json!({
            "type": "tool_call", "subtype": "started", "tool_call": {}
        }));
        assert_eq!(bez_nazwy.len(), 2);
        assert_eq!(bez_nazwy[0]["message"]["content"].as_array().unwrap().len(), 1);
        assert_eq!(bez_nazwy[0]["message"]["content"][0]["name"], "narzedzie");
        assert_eq!(bez_nazwy[0]["message"]["content"][0]["id"], "");
        assert_eq!(bez_nazwy[1]["args"], json!({}));
        assert_eq!(bez_nazwy[1]["intent"], "");
        let pusty_stdout = tl.zdarzenie(&json!({
            "type": "tool_call", "subtype": "completed", "call_id": "c-2",
            "tool_call": {"ToolCall": {"result": {"success": {"stdout": "", "content": "zapas"}}}}
        }));
        assert_eq!(pusty_stdout[0]["result"], "");
        assert_eq!(pusty_stdout[0]["isError"].as_bool(), Some(false));
        assert_eq!(pusty_stdout[0]["toolName"], "narzedzie");
        let blad = tl.zdarzenie(&json!({
            "type": "tool_call", "subtype": "completed", "call_id": "c-3",
            "tool_call": {"shellToolCall": {"result": {"failure": {"stdout": "a", "stderr": "b", "exitCode": 0}}}}
        }));
        assert_eq!(blad[0]["result"], "ab\nkod wyjścia 0");
        assert_eq!(blad[0]["isError"].as_bool(), Some(true));
        let oczekujace = json!({
            "type": "tool_call", "subtype": "pending", "tool_call": {"shellToolCall": {}}
        });
        assert!(tl.zdarzenie(&oczekujace).is_empty());
    }

    #[test]
    fn ustawienia_i_polecenie_granice() {
        let dom = std::env::temp_dir().join("jarvo-grok-dom");
        let cfg = json!({"dom": dom.to_string_lossy(), "program": "", "model": ""});
        let ust = ustawienia(&cfg, Some(OsStr::new("")));
        assert_eq!(ust.dom, system::pathlib(dom.as_os_str()));
        assert_eq!(ust.program, tekst_sciezki(&zlacz_wiele(&dom, &["bin", "grok"])));
        assert_eq!(ust.model_wpisu, "");

        let cfg = json!({"dom": dom.to_string_lossy(), "program": "/opt/grok", "model": "grok-4"});
        let ust = ustawienia(&cfg, None);
        assert_eq!(ust.program, "/opt/grok");
        assert_eq!(ust.model_wpisu, "grok-4");
        let ust = ustawienia(&cfg, Some(OsStr::new("/env/grok")));
        assert_eq!(ust.program, "/env/grok");

        let plik = Path::new("katalog").join("plik.md");
        let bez = polecenie("/opt/grok", &plik, "", "");
        assert_eq!(bez.len(), 8);
        assert_eq!(bez[0], "/opt/grok");
        assert_eq!(bez[1], "--prompt-file");
        assert_eq!(bez[2], tekst_sciezki(&plik));
        assert!(!bez.contains(&"-m".to_owned()) && !bez.contains(&"-r".to_owned()));
        let z = polecenie("/opt/grok", &plik, "grok-4", "sesja");
        assert_eq!(
            z[z.len() - 4..].iter().map(String::as_str).collect::<Vec<_>>(),
            vec!["-m", "grok-4", "-r", "sesja"]
        );
        assert_eq!(srodowisko(&dom), json!({"GROK_HOME": tekst_sciezki(&dom)}));
    }
}
