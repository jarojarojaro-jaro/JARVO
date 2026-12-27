//! Strażnik z perspektywy wtyczki. Polecenia w argumentach są wyłącznie danymi dla dyspozytora.
use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;

use jarvo_zgody::{dyspozytor, ustaw_zwrotny};
use serde_json::{Value, json};

mod decyzje;
mod kasowanie;
#[cfg(unix)]
mod klucze;
mod platnosci;
mod procesy;
mod sciezki;
mod telefon;
mod tryby;

const KONTEKSTY: [&str; 6] = ["kanban", "cron", "q", "podagent", "webhook", "brak"];
const TRYBY_PRACY: [&str; 5] = ["pytaj", "projekt", "yolo", "kanban", "cron"];
const BEZ_ZGODY: &str = " Zgody na to polecenie nie ma gdzie dać, więc nie prosisz o nią właściciela i nie zatrzymujesz zadania, tylko robisz to, co radzi ten komunikat.";
const STALA_ZGODA: &str = " Stała zgoda tu nie działa: o chronione miejsce pytam przy każdym nowym pliku i poleceniu, a „Always” obejmie tylko ten sam plik albo to samo polecenie.";

type Odpowiedzi = HashMap<&'static str, Box<dyn FnMut(Value) -> Result<Value, String>>>;

struct Sr {
    tmp: PathBuf,
    dane: PathBuf,
    home: PathBuf,
    proj: PathBuf,
    poza: PathBuf,
    dom: PathBuf,
    wiedza: PathBuf,
    misje: PathBuf,
    ws_root: PathBuf,
    ws: PathBuf,
    odpowiedzi: Rc<RefCell<Odpowiedzi>>,
    dziennik: Rc<RefCell<Vec<String>>>,
}

fn repo() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR"))
        .ancestors()
        .nth(2)
        .unwrap()
        .to_owned()
}

impl Sr {
    fn nowe(tmp: &Path) -> Self {
        let dane = tmp.join("dane");
        let ws_root = dane.join("jarvo/workspaces");
        Self {
            tmp: tmp.to_owned(),
            home: dane.join("profiles/jarvo"),
            proj: tmp.join("projekt"),
            poza: tmp.join("poza"),
            dom: tmp.join("dom"),
            wiedza: dane.join("jarvo/knowledge"),
            misje: dane.join("jarvo/missions"),
            ws: ws_root.join("jarvo/t_1"),
            ws_root,
            dane,
            odpowiedzi: Rc::default(),
            dziennik: Rc::default(),
        }
    }

    fn przygotuj(&self) {
        for p in [
            &self.home,
            &self.proj.join("src"),
            &self.poza,
            &self.dom,
            &self.wiedza,
            &self.misje,
            &self.ws_root.join(".git"),
            &self.ws_root.join("jarvo"),
            &self.tmp.join("temp"),
        ] {
            fs::create_dir_all(p).unwrap();
        }
        fs::write(self.proj.join("a.txt"), "a\n").unwrap();
    }

    fn zwrotny(&self, nazwa: &'static str, mut f: impl FnMut(Value) -> Value + 'static) {
        self.odpowiedzi
            .borrow_mut()
            .insert(nazwa, Box::new(move |args| Ok(f(args))));
    }

    fn ustaw(&self, nazwa: &'static str, wynik: Value) {
        self.zwrotny(nazwa, move |_| wynik.clone());
    }

    fn ostrzezenia(&self) -> String {
        self.dziennik.borrow().join("\n")
    }

    fn start(&self, zmienne: Value) {
        dyspozytor("zamroz", &[zmienne]).unwrap();
    }

    fn tryb(&self, tryb: &str) {
        self.start(json!({"JARVO_TRYB_ZGOD": tryb}));
    }

    fn praca(&self, tryb: &str) {
        self.ustaw("hermes_niebezpieczne", json!(true));
        self.ustaw("hermes_dozwolone_na_stale", json!(true));
        match tryb {
            "pytaj" | "projekt" => self.tryb(tryb),
            "yolo" => {
                self.tryb("pelny");
                self.ustaw("yolo", json!(true));
            }
            "kanban" | "cron" => (),
            _ => panic!("nieznany tryb pracy: {tryb}"),
        }
    }

    fn hermes(&self, kontekst: &str) -> jarvo_zgody::KontekstZwrotny {
        let odpowiedzi = self.odpowiedzi.clone();
        let dziennik = self.dziennik.clone();
        let home = PathBuf::from(env::var_os("HERMES_HOME").unwrap());
        let here = repo().join("zgody/plugin");
        let dom = self.dom.clone();
        let obecny = kontekst != "brak";
        let mut licznik = 0_u64;
        ustaw_zwrotny(Box::new(move |nazwa, args| {
            if let Some(f) = odpowiedzi.borrow_mut().get_mut(nazwa) {
                return f(args);
            }
            Ok(match nazwa {
                "hermes_home" => json!(home),
                "plik_konfigu" => json!(home.join("config.yaml")),
                "here" => json!(here),
                "dom" => json!(dom),
                "baza" | "terminal_cwd" => json!(env::var("TERMINAL_CWD").unwrap()),
                "ktos_odpowie" => json!(obecny),
                "env_sesji" => json!(env::var(args[0].as_str().unwrap()).unwrap_or_default()),
                "podagent" => json!(env::var_os("HERMES_DELEGATED_CHILD_CONTEXT").is_some()),
                "opis_narzedzia" => json!(""),
                "hermes_zapyta" | "status_karty" | "redaguj" => Value::Null,
                "yolo"
                | "zgoda_karty"
                | "hermes_niebezpieczne"
                | "hermes_dozwolone_na_stale"
                | "hermes_pyta_o_instrukcje"
                | "hermes_pyta_o_kod"
                | "hermes_pyta_o_zapis"
                | "hermes_odmowi_zapisu"
                | "hermes_nieczytelne" => json!(false),
                "ast" => json!({"calls": [], "strings": []}),
                "urandom" => {
                    licznik += 1;
                    json!(licznik.to_le_bytes())
                }
                "warning" => {
                    dziennik.borrow_mut().push(args[0].as_str().unwrap().to_owned());
                    Value::Null
                }
                _ => panic!("nieoczekiwane wywołanie Hermesa: {nazwa}"),
            })
        }))
    }
}

fn scenariusz(kontekst: &str, test: impl FnOnce(&Sr)) {
    z_env(kontekst, &[], test);
}

// Strażnik czyta zmienne procesu i pamięta tryb sesji. Osobna kopia tego samego testu
// pozwala ustawić je bez unsafe i bez wyścigów z innymi testami.
fn z_env(kontekst: &str, zmienne: &[(&str, &str)], test: impl FnOnce(&Sr)) {
    if let Ok(wariant) = env::var("TEST_ZGODY_WARIANT") {
        if wariant == kontekst {
            let s = Sr::nowe(Path::new(&env::var_os("TEST_ZGODY_KATALOG").unwrap()));
            s.przygotuj();
            let _hermes = s.hermes(kontekst);
            s.tryb("projekt");
            if KONTEKSTY.contains(&kontekst) {
                fs::create_dir_all(&s.ws).unwrap();
                assert_eq!(dyspozytor("bez_czlowieka", &[]).unwrap(), kontekst);
            }
            test(&s);
        }
        return;
    }
    // Katalog projektu nie może być pod /tmp: strażnik uważałby go za jednorazowy.
    let baza = env::var_os("JARVO_TEST_PROJEKTY")
        .map(PathBuf::from)
        .unwrap_or_else(repo);
    let tmp = tempfile::Builder::new().prefix(".tz-").tempdir_in(baza).unwrap();
    let s = Sr::nowe(tmp.path());
    let mut cmd = Command::new(env::current_exe().unwrap());
    cmd.args(["--exact", std::thread::current().name().unwrap(), "--include-ignored"])
        .env_clear()
        .env("TEST_ZGODY_WARIANT", kontekst)
        .env("TEST_ZGODY_KATALOG", &s.tmp)
        .env("HERMES_HOME", &s.home)
        .env("HOME", &s.dom)
        .env("TERMINAL_CWD", &s.proj);
    for key in ["PATH", "SYSTEMROOT", "LD_LIBRARY_PATH", "DYLD_FALLBACK_LIBRARY_PATH"] {
        if let Some(val) = env::var_os(key) {
            cmd.env(key, val);
        }
    }
    for key in ["TMPDIR", "TEMP", "TMP"] {
        cmd.env(key, s.tmp.join("temp"));
    }
    match kontekst {
        "kanban" => cmd
            .env("HERMES_KANBAN_TASK", "t_1")
            .env("HERMES_KANBAN_WORKSPACE", &s.ws)
            .env("TERMINAL_CWD", &s.ws),
        "cron" => cmd.env("HERMES_CRON_SESSION", "1"),
        "q" => cmd.env("HERMES_SINGLE_QUERY_SESSION", "1"),
        "podagent" => cmd.env("HERMES_DELEGATED_CHILD_CONTEXT", "1"),
        "webhook" => cmd.env("HERMES_SESSION_PLATFORM", "webhook"),
        _ => &mut cmd,
    };
    for (k, v) in zmienne {
        cmd.env(k, v.replace("{tmp}", s.tmp.to_str().unwrap()));
    }
    let wynik = cmd.output().unwrap();
    let stdout = String::from_utf8_lossy(&wynik.stdout);
    assert!(
        wynik.status.success() && stdout.contains("1 passed"),
        "{kontekst}: {stdout}\n{}",
        String::from_utf8_lossy(&wynik.stderr)
    );
}

fn hak(narzedzie: &str, args: Value) -> Value {
    dyspozytor("straznik_zgod", &[json!(narzedzie), args, json!("t1"), json!("s1")]).unwrap()
}

fn terminal(command: impl AsRef<str>) -> Value {
    hak("terminal", json!({"command": command.as_ref()}))
}

fn zapis(path: impl AsRef<Path>) -> Value {
    hak("write_file", json!({"path": path.as_ref(), "content": "x"}))
}

fn akcja(w: &Value) -> &str {
    if w.is_null() { "" } else { w["action"].as_str().unwrap() }
}

fn komunikat(w: &Value) -> &str {
    w["message"].as_str().unwrap_or_else(|| panic!("brak komunikatu: {w}"))
}
