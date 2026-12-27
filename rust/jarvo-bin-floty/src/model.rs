//! `jarvo-model`: pytanie do innego modelu z kont podłączonych w Jarvie, bez zmiany modelu agenta.
//!
//! Jedno wywołanie modelu przez klienta pomocniczego Hermesa w profilu agenta: bez narzędzi, zasad, pamięci i sesji
//! w historii. `--zapisz` zamiast tego prowadzi zwykłą turę (`hermes chat -Q --oneshot`), która zostaje w historii.
//! Pytanie idzie plikiem, więc nie uderza w limit długości polecenia. Logowanie i klucze bierze Hermes.

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::time::Duration;

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::wczytaj_json;
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::WINDOWS;
use serde_json::{Map, Value};

use crate::argumenty::{Argumenty, Opis, blad};

const WYSILKI: [&str; 8] = ["none", "minimal", "low", "medium", "high", "xhigh", "max", "ultra"];
/// Znaków jednego pliku dołączonego do pytania.
const MAKS_PLIK: usize = 200_000;
/// Najmniejszy zestaw narzędzi Hermesa (sama lista kroków).
const BEZ_NARZEDZI: &str = "todo";
/// Zmienne sesji i kanbana rodzica, których pomocnicze zapytanie nie dziedziczy.
const ZMIENNE_SESJI: [&str; 9] = [
    "HERMES_KANBAN_TASK",
    "HERMES_KANBAN_GOAL_MODE",
    "HERMES_QUIET_TURN_REPORT_FILE",
    "HERMES_SESSION_KEY",
    "HERMES_SESSION_SOURCE",
    "HERMES_SESSION_SOURCE_EXPLICIT",
    "HERMES_TUI",
    "FORCE_COLOR",
    "CLICOLOR_FORCE",
];
/// Lista modeli kont z API Hermesa; argument: także konta wylogowane albo na limicie.
const LISTA_PY: &str = r#"
import json, sys
from hermes_cli.inventory import build_model_options_payload, load_picker_context
d = build_model_options_payload(load_picker_context(), include_unconfigured=len(sys.argv) > 1)
out = {}
for p in d.get("providers") or []:
    modele = [(m.get("id") or m.get("model")) if isinstance(m, dict) else m for m in p.get("models") or []]
    modele = [m for m in modele if isinstance(m, str) and m]
    if modele:
        out[p.get("slug") or p.get("id") or p.get("name")] = modele
print(json.dumps(out))
"#;

/// Pytanie bez sesji: plik pytania, model, dostawca, wysiłek (może być pusty), limit czasu w sekundach. Klient sam
/// ponawia i odświeża logowanie; odpowiedzi innego modelu (dostawca zapasowy) nie podajemy za tę, o którą proszono.
const PYTANIE_PY: &str = r#"
import sys
from pathlib import Path
plik, model, dostawca, wysilek, czas = sys.argv[1:6]
from hermes_cli.env_loader import load_hermes_dotenv
load_hermes_dotenv()
from agent.auxiliary_client import aux_progress_hook, call_llm, extract_content_or_reasoning
from hermes_constants import parse_reasoning_effort
trasa = {}
try:
    with aux_progress_hook(lambda: None):
        odpowiedz = call_llm(
            provider=dostawca, model=model, timeout=float(czas), route_info=trasa,
            messages=[{"role": "user", "content": Path(plik).read_text(encoding="utf-8")}],
            reasoning_config=parse_reasoning_effort(wysilek))
except Exception as e:
    sys.exit(f"{type(e).__name__}: {e}")
if (uzyty := str(trasa.get("model") or model)).rsplit("/", 1)[-1] != model.rsplit("/", 1)[-1]:
    sys.exit(f"zamiast {model} odpowiedział {uzyty}")
print(extract_content_or_reasoning(odpowiedz))
"#;

const OPIS: Opis = Opis {
    opcje: &[
        (&["--model", "-m"], true),
        (&["--provider"], true),
        (&["--effort"], true),
        (&["--plik"], true),
        (&["--timeout"], true),
        (&["--lista"], false),
        (&["--zapisz"], false),
    ],
    pomoc: "Pytanie do innego modelu z kont Jarva; na stdout sama odpowiedź. Nic nie zostaje w historii sesji.

    jarvo-model -m gpt-6.3-astra --effort high \"Wymyśl 5 pomysłów na …\"
    jarvo-model -m gpt-6.3-astra --plik notatki.md \"Oceń ten plan\"
    jarvo-model --lista

  -m, --model MODEL   nazwa modelu (pełna lista: --lista)
  --provider NAZWA    dostawca, np. openai-codex; bez niego pierwszy podłączony z tym modelem
  --effort POZIOM     wysiłek myślenia: none, minimal, low, medium, high, xhigh, max, ultra
  --plik PLIK         plik tekstowy dołączony do pytania (można kilka)
  --timeout SEKUNDY   limit czasu odpowiedzi (domyślnie 1800)
  --zapisz            zostaw pytanie i odpowiedź w historii sesji (domyślnie nie)
  --lista             modele kont podłączonych w tym profilu
",
};

struct Hermes<'a> {
    program: PathBuf,
    python: PathBuf,
    srodowisko: &'a [(std::ffi::OsString, std::ffi::OsString)],
}

/// Program i Python środowiska Hermesa aktywnej wersji (`<hermes>/venv`).
fn hermes(program: &Path) -> Option<(PathBuf, PathBuf)> {
    let biezace = wczytaj_json(&program.join("current.json"));
    let katalog = Path::new(biezace.get("hermes")?.as_str()?);
    if !katalog.is_absolute() {
        return None; // pusty wpis wskazałby cudze venv w katalogu roboczym
    }
    let (bin, exe) = if WINDOWS { ("Scripts", ".exe") } else { ("bin", "") };
    ["venv", ".venv"].iter().find_map(|venv| {
        let bin = katalog.join(venv).join(bin);
        let hermes = bin.join(format!("hermes{exe}"));
        let python = bin.join(format!("python{exe}"));
        (hermes.is_file() && python.is_file()).then_some((hermes, python))
    })
}

impl Hermes<'_> {
    fn wykonaj(&self, program: &Path, argumenty: &[&str], czas: u64) -> Result<Option<Output>, Blad> {
        let mut cmd = Command::new(program);
        cmd.args(argumenty)
            .stdin(Stdio::null())
            .env_clear()
            .envs(self.srodowisko.iter().map(|(k, v)| (k, v)))
            .env("PYTHONUTF8", "1")
            .env("PYTHONIOENCODING", "utf-8")
            .env("NO_COLOR", "1");
        for nazwa in ZMIENNE_SESJI {
            cmd.env_remove(nazwa);
        }
        proces::proba(&mut cmd, Duration::from_secs(czas)).map_err(|e| blad(format!("nie uruchomiłem Hermesa: {e}")))
    }

    fn modele(&self, wszystkie: bool) -> Result<Map<String, Value>, Blad> {
        let mut argumenty = vec!["-c", LISTA_PY];
        if wszystkie {
            argumenty.push("wszystkie");
        }
        let wynik = self
            .wykonaj(&self.python, &argumenty, 120)?
            .ok_or_else(|| blad("lista modeli przekroczyła czas (120 s)"))?;
        let stdout = String::from_utf8_lossy(&wynik.stdout);
        stdout
            .lines()
            .rev()
            .find(|l| !l.trim().is_empty())
            .filter(|_| wynik.status.success())
            .and_then(|l| serde_json::from_str(l).ok())
            .ok_or_else(|| blad(format!("lista modeli nie wyszła ({})", koniec(&wynik, 300))))
    }
}

fn koniec(wynik: &Output, znakow: usize) -> String {
    let zrodlo = if wynik.stderr.trim_ascii().is_empty() {
        &wynik.stdout
    } else {
        &wynik.stderr
    };
    let tekst = String::from_utf8_lossy(zrodlo);
    let tekst = tekst.trim();
    let od = tekst.char_indices().rev().nth(znakow - 1).map_or(0, |(i, _)| i);
    tekst[od..].to_owned()
}

fn ma_model(modele: &Value, model: &str) -> bool {
    modele.as_array().is_some_and(|m| m.iter().any(|x| x == model))
}

fn dostawca(hermes: &Hermes<'_>, model: &str) -> Result<String, Blad> {
    let konta = hermes.modele(false)?;
    if konta.is_empty() {
        return Err(blad("w tym profilu nie ma podłączonych kont modeli"));
    }
    if let Some((nazwa, _)) = konta.iter().find(|(_, m)| ma_model(m, model)) {
        return Ok(nazwa.clone());
    }
    let uspione: Vec<String> = hermes
        .modele(true)?
        .into_iter()
        .filter(|(_, m)| ma_model(m, model))
        .map(|(n, _)| n)
        .collect();
    Err(blad(if uspione.is_empty() {
        format!("modelu {model} nie ma na kontach tego profilu; lista: jarvo-model --lista")
    } else {
        format!(
            "{model} jest w katalogu: {}, ale żadne z tych kont nie daje go teraz (limit zapytań albo wylogowanie); \
             weź inny model z jarvo-model --lista albo spróbuj później",
            uspione.join(", ")
        )
    }))
}

/// Odpowiedź bez wierszy technicznych Hermesa.
fn odpowiedz(stdout: &str) -> String {
    let szum = |linia: &str| {
        let linia = linia.trim();
        linia
            .strip_prefix("session_id:")
            .is_some_and(|id| id.split_whitespace().count() == 1)
            || linia.starts_with(&format!("Warning: Unknown toolsets: {BEZ_NARZEDZI}"))
    };
    proces::bez_ansi(stdout)
        .lines()
        .filter(|l| !szum(l))
        .collect::<Vec<_>>()
        .join("\n")
        .trim()
        .to_owned()
}

/// Plik pytania czyta tylko właściciel; znika razem z wartością.
struct PlikPytania(PathBuf);

impl PlikPytania {
    fn nowy(tresc: &str) -> Result<Self, Blad> {
        let sciezka = std::env::temp_dir().join(format!("jarvo-model-{}.txt", std::process::id()));
        let mut opcje = fs::OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        std::os::unix::fs::OpenOptionsExt::mode(&mut opcje, 0o600);
        let _ = fs::remove_file(&sciezka);
        let mut plik = opcje.open(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
        let wynik = Self(sciezka);
        plik.write_all(tresc.as_bytes())
            .map_err(|e| Blad::systemu(e, &wynik.0))?;
        Ok(wynik)
    }
}

impl Drop for PlikPytania {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

pub(crate) fn uruchom(
    argv: &[String],
    program: &Path,
    srodowisko: &[(std::ffi::OsString, std::ffi::OsString)],
) -> Result<i32, Blad> {
    let Some(a) = Argumenty::czytaj(&OPIS, argv)? else {
        print!("{}", OPIS.pomoc);
        return Ok(0);
    };
    let czas: u64 = a.liczba("--timeout", 1800)?;
    if czas == 0 {
        return Err(blad("--timeout musi być większy od zera"));
    }
    let (hermes_program, python) =
        hermes(program).ok_or_else(|| blad("nie znalazłem Hermesa tej instalacji (current.json)"))?;
    let hermes = Hermes {
        program: hermes_program,
        python,
        srodowisko,
    };
    if a.jest("--lista") {
        let konta = hermes.modele(false)?;
        if konta.is_empty() {
            return Err(blad("w tym profilu nie ma podłączonych kont modeli"));
        }
        for (nazwa, modele) in &konta {
            let modele: Vec<&str> = modele
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(Value::as_str)
                .collect();
            println!("{nazwa}: {}", modele.join(", "));
        }
        return Ok(0);
    }
    let pytanie = a.pozycyjne.join(" ");
    let Some(model) = a.opcja("--model").filter(|_| !pytanie.trim().is_empty()) else {
        return Err(blad("podaj -m MODEL i pytanie (albo --lista)"));
    };
    let wysilek = a.opcja("--effort");
    if let Some(w) = wysilek
        && !WYSILKI.contains(&w)
    {
        return Err(blad(format!("--effort: jedno z {}", WYSILKI.join(", "))));
    }
    let mut tresc = pytanie;
    for plik in a.wszystkie("--plik") {
        let bajty = fs::read(plik).map_err(|e| blad(format!("nie czytam pliku {plik}: {e}")))?;
        let tekst: String = String::from_utf8_lossy(&bajty).chars().take(MAKS_PLIK).collect();
        let nazwa = Path::new(plik).file_name().unwrap_or_default().to_string_lossy();
        tresc.push_str(&format!("\n\n--- plik {nazwa} ---\n{tekst}"));
    }
    let dostawca = match a.opcja("--provider") {
        Some(d) => d.to_owned(),
        None => dostawca(&hermes, model)?,
    };
    let plik = PlikPytania::nowy(&tresc)?;
    let sciezka = plik.0.to_string_lossy();
    let budzet = czas.to_string();
    let wynik = if a.jest("--zapisz") {
        let mut polecenie = vec![
            "chat",
            "-Q",
            "--oneshot",
            "--query-file",
            &sciezka,
            "-m",
            model,
            "--provider",
            &dostawca,
            "-t",
            BEZ_NARZEDZI,
            "--ignore-rules",
            "--source",
            "tool",
            "--max-turns",
            "12",
            "--run-budget",
            &budzet,
        ];
        if let Some(w) = wysilek {
            polecenie.extend(["--reasoning", w]);
        }
        hermes.wykonaj(&hermes.program, &polecenie, czas)?
    } else {
        let polecenie = [
            "-c",
            PYTANIE_PY,
            &sciezka,
            model,
            &dostawca,
            wysilek.unwrap_or_default(),
            &budzet,
        ];
        hermes.wykonaj(&hermes.python, &polecenie, czas)?
    };
    let wynik = wynik.ok_or_else(|| blad(format!("{model} nie odpowiedział w {czas} s")))?;
    let tekst = odpowiedz(&String::from_utf8_lossy(&wynik.stdout));
    if !wynik.status.success() || tekst.is_empty() {
        let szczegoly = koniec(&wynik, 500);
        return Err(blad(format!(
            "{model} ({dostawca}) bez odpowiedzi (kod {}): {szczegoly}",
            proces::kod(wynik.status)
        )));
    }
    println!("{tekst}");
    Ok(0)
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn odpowiedz_bez_wierszy_technicznych() {
        assert_eq!(
            odpowiedz("Warning: Unknown toolsets: todo\nsession_id: abc\nPierwsza\n\nsession_id: to jest treść\n"),
            "Pierwsza\n\nsession_id: to jest treść"
        );
    }

    /// Zapis w osobnym procesie: równoległy test, który rozwidla ten proces, nie trzyma pliku otwartego (ETXTBSY).
    #[cfg(unix)]
    fn zapisz_skrypt(sciezka: &Path, kod: &str) {
        let zapis = Command::new("sh")
            .args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "-", kod])
            .arg(sciezka)
            .status()
            .unwrap();
        assert!(zapis.success());
    }

    #[cfg(unix)]
    #[test]
    fn pytanie_przechodzi_przez_hermesa() {
        let t = tempfile::tempdir().unwrap();
        let bin = t.path().join("hermes/venv/bin");
        fs::create_dir_all(&bin).unwrap();
        for (nazwa, kod) in [
            ("python", "#!/bin/sh\necho '{\"inny\": [\"a\"], \"konto\": [\"b\"]}'\n"),
            (
                "hermes",
                "#!/bin/sh\necho \"session_id: x1\"\ncat \"$5\"\necho \"$9 ${HERMES_KANBAN_TASK:-brak}\"\n",
            ),
        ] {
            zapisz_skrypt(&bin.join(nazwa), kod);
        }
        fs::write(
            t.path().join("current.json"),
            serde_json::json!({"hermes": t.path().join("hermes")}).to_string(),
        )
        .unwrap();
        let (program, python) = hermes(t.path()).unwrap();
        let srodowisko = [
            ("PATH".into(), "/usr/bin:/bin".into()),
            ("HERMES_KANBAN_TASK".into(), "t1".into()),
        ];
        let h = Hermes {
            program,
            python,
            srodowisko: &srodowisko,
        };
        assert_eq!(dostawca(&h, "b").unwrap(), "konto");
        assert!(dostawca(&h, "c").unwrap_err().to_string().contains("nie ma na kontach"));
        let plik = PlikPytania::nowy("Ile to 2+2?\n").unwrap();
        let sciezka = plik.0.clone();
        let argumenty = [
            "chat",
            "-Q",
            "--oneshot",
            "--query-file",
            sciezka.to_str().unwrap(),
            "-m",
            "b",
            "-p",
            "konto",
        ];
        let wynik = h.wykonaj(&h.program, &argumenty, 10).unwrap().unwrap();
        assert_eq!(
            odpowiedz(&String::from_utf8_lossy(&wynik.stdout)),
            "Ile to 2+2?\nkonto brak"
        );
        drop(plik);
        assert!(!sciezka.exists());
    }

    /// Cały program `<program>/bin-floty/jarvo-model` w osobnym procesie, z atrapą Hermesa w katalogu tymczasowym.
    #[cfg(unix)]
    mod program {
        use std::collections::HashMap;
        use std::ffi::OsString;
        use std::os::unix::process::CommandExt;

        use super::*;

        /// Argumenty programu (JSON) dla `TEN_TEST` puszczonego w osobnym procesie.
        const ARGV: &str = "JARVO_PROBA_MODELU";
        const TEN_TEST: &str = "model::testy::program::brak_i_uszkodzony_current_json";
        /// Wiersz między nagłówkiem programu testów a wyjściem `jarvo-model`.
        const POCZATEK: &str = "--- wyjście jarvo-model ---";

        /// `hermes chat`: zapisuje argumenty, numer sesji podaje na stderr.
        const HERMES: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
printf "%s\n" "$@" > "$dir/chat"
echo "Warning: Unknown toolsets: todo"
echo "Z historii."
echo "session_id: 20261212_x" >&2
"#;
        /// Python Hermesa: lista modeli z pliku albo odpowiedź z `odpowiedz.sh`; zapisuje argumenty, treść pytania i
        /// środowisko.
        const PYTHON: &str = r#"#!/bin/sh
dir="$(dirname "$0")"
if [ $# -lt 7 ]; then cat "$dir/lista.json"; exit; fi
shift 2
printf "%s\n" "$@" > "$dir/argumenty"
env > "$dir/srodowisko"
cp "$1" "$dir/pytanie.txt"
. "$dir/odpowiedz.sh"
"#;

        struct Wynik {
            kod: Option<i32>,
            stdout: String,
            stderr: String,
        }

        struct Instalacja(tempfile::TempDir);

        impl Instalacja {
            /// Sam `<program>`, jeszcze bez `current.json`.
            fn pusta() -> Self {
                let instalacja = Self(tempfile::tempdir().unwrap());
                for katalog in ["program", "tmp"] {
                    fs::create_dir(instalacja.sciezka(katalog)).unwrap();
                }
                instalacja
            }

            fn z_hermesem() -> Self {
                let instalacja = Self::pusta();
                fs::create_dir_all(instalacja.sciezka("hermes/venv/bin")).unwrap();
                zapisz_skrypt(&instalacja.hermesa("hermes"), HERMES);
                zapisz_skrypt(&instalacja.hermesa("python"), PYTHON);
                let modele = serde_json::json!({
                    "openai-codex": ["gpt-6.3-astra", "gpt-6.2-sol"],
                    "commandcode": ["deepseek/deepseek-v4.1-flash"],
                });
                instalacja.lista(&modele.to_string());
                instalacja.odpowiedz(r#"echo "Pomysł 1. Pomysł 2.""#);
                instalacja.current_json(&instalacja.sciezka("hermes"));
                instalacja
            }

            fn sciezka(&self, wzgledna: &str) -> PathBuf {
                self.0.path().join(wzgledna)
            }

            fn hermesa(&self, nazwa: &str) -> PathBuf {
                self.sciezka("hermes/venv/bin").join(nazwa)
            }

            fn current_json(&self, hermes: &Path) {
                let tresc = serde_json::json!({ "hermes": hermes }).to_string();
                fs::write(self.sciezka("program/current.json"), tresc).unwrap();
            }

            fn lista(&self, modele: &str) {
                fs::write(self.hermesa("lista.json"), modele).unwrap();
            }

            /// Co robi Python Hermesa po dostaniu pytania (fragment sh).
            fn odpowiedz(&self, kod: &str) {
                fs::write(self.hermesa("odpowiedz.sh"), kod).unwrap();
            }

            /// Co zapisała atrapa Hermesa.
            fn zapisane(&self, nazwa: &str) -> String {
                fs::read_to_string(self.hermesa(nazwa)).unwrap()
            }

            /// Zmienne, które dostał Python Hermesa z pytaniem.
            fn srodowisko(&self) -> HashMap<String, String> {
                self.zapisane("srodowisko")
                    .lines()
                    .filter_map(|l| l.split_once('='))
                    .map(|(k, v)| (k.to_owned(), v.to_owned()))
                    .collect()
            }

            /// Plik pytania powstał w katalogu tymczasowym i już go nie ma.
            fn posprzatany(&self, plik_pytania: &str) -> bool {
                let plik = Path::new(plik_pytania);
                plik.starts_with(self.sciezka("tmp")) && !plik.exists()
            }

            fn uruchom(&self, argv: &[&str], zmienne: &[(&str, &str)]) -> Wynik {
                let wynik = Command::new(std::env::current_exe().unwrap())
                    .arg0(self.sciezka("program/bin-floty/jarvo-model"))
                    .args(["--exact", TEN_TEST, "--nocapture"])
                    .current_dir(self.0.path())
                    .env_clear()
                    .env("PATH", "/usr/bin:/bin")
                    .env("TMPDIR", self.sciezka("tmp"))
                    .env(ARGV, serde_json::to_string(argv).unwrap())
                    .envs(zmienne.iter().copied())
                    .output()
                    .unwrap();
                let stdout = String::from_utf8(wynik.stdout).unwrap();
                let stderr = String::from_utf8(wynik.stderr).unwrap();
                let Some((_, stdout)) = stdout.split_once(&format!("{POCZATEK}\n")) else {
                    panic!("program nie ruszył: {stdout}{stderr}");
                };
                Wynik {
                    kod: wynik.status.code(),
                    stdout: stdout.to_owned(),
                    stderr,
                }
            }

            /// Wyjście programu, który ma się udać.
            fn udane(&self, argv: &[&str], zmienne: &[(&str, &str)]) -> String {
                let wynik = self.uruchom(argv, zmienne);
                assert_eq!(wynik.kod, Some(0), "{argv:?}: {}", wynik.stderr);
                wynik.stdout
            }

            /// Program kończy się kodem 1, bez odpowiedzi na stdout i z `komunikat` na stderr.
            fn nieudane(&self, argv: &[&str], komunikat: &str) {
                let wynik = self.uruchom(argv, &[]);
                assert_eq!(wynik.kod, Some(1), "{argv:?}: {}", wynik.stderr);
                assert_eq!(wynik.stdout, "", "{argv:?}");
                assert!(wynik.stderr.contains(komunikat), "{argv:?}: {}", wynik.stderr);
            }
        }

        #[test]
        fn brak_i_uszkodzony_current_json() {
            if let Ok(argv) = std::env::var(ARGV) {
                let argv: Vec<String> = serde_json::from_str(&argv).unwrap();
                let argv: Vec<OsString> = argv.into_iter().map(OsString::from).collect();
                let nazwa = crate::nazwa_z_argv0(&std::env::args_os().next().unwrap()).unwrap();
                println!("\n{POCZATEK}");
                std::process::exit(crate::uruchom(nazwa, &argv).unwrap());
            }
            let instalacja = Instalacja::pusta();
            instalacja.nieudane(&["--lista"], "nie znalazłem <program>/current.json");
            // pusty wpis nie może złapać przypadkowego ./.venv z katalogu roboczego
            instalacja.current_json(Path::new(""));
            fs::create_dir_all(instalacja.sciezka(".venv/bin")).unwrap();
            zapisz_skrypt(&instalacja.sciezka(".venv/bin/hermes"), "#!/bin/sh\necho pulapka\n");
            zapisz_skrypt(&instalacja.sciezka(".venv/bin/python"), "#!/bin/sh\necho '{}'\n");
            instalacja.nieudane(&["--lista"], "nie znalazłem Hermesa tej instalacji (current.json)");
        }

        #[test]
        fn pytanie_z_plikiem_idzie_do_dostawcy_z_listy_bez_sesji() {
            let instalacja = Instalacja::z_hermesem();
            let plan = instalacja.sciezka("plan.md");
            fs::write(&plan, "aplikacja do nauki słówek").unwrap();
            let argv = [
                "-m",
                "gpt-6.3-astra",
                "--effort",
                "high",
                "--plik",
                plan.to_str().unwrap(),
                "Wymyśl pomysły",
            ];
            assert_eq!(instalacja.udane(&argv, &[]), "Pomysł 1. Pomysł 2.\n");
            let argumenty = instalacja.zapisane("argumenty");
            let (plik_pytania, reszta) = argumenty.split_once('\n').unwrap();
            assert_eq!(reszta, "gpt-6.3-astra\nopenai-codex\nhigh\n1800\n");
            assert!(instalacja.posprzatany(plik_pytania), "{plik_pytania}");
            assert_eq!(
                instalacja.zapisane("pytanie.txt"),
                "Wymyśl pomysły\n\n--- plik plan.md ---\naplikacja do nauki słówek"
            );
            assert!(!instalacja.hermesa("chat").exists(), "hermes chat założył sesję");
        }

        #[test]
        fn w_historii_zostaje_tylko_na_zyczenie() {
            let instalacja = Instalacja::z_hermesem();
            let argv = ["--zapisz", "-m", "gpt-6.3-astra", "--effort", "high", "Wymyśl pomysły"];
            assert_eq!(instalacja.udane(&argv, &[]), "Z historii.\n");
            let chat = instalacja.zapisane("chat");
            let chat: Vec<&str> = chat.lines().collect();
            assert_eq!(chat[..3], ["chat", "-Q", "--oneshot"]);
            assert!(chat.contains(&"--ignore-rules") && !chat.contains(&"-q"), "{chat:?}");
            let wartosc = |opcja: &str| chat[chat.iter().position(|a| *a == opcja).unwrap() + 1];
            for (opcja, oczekiwana) in [
                ("-m", "gpt-6.3-astra"),
                ("--provider", "openai-codex"),
                ("--reasoning", "high"),
                ("-t", "todo"),
                ("--source", "tool"),
            ] {
                assert_eq!(wartosc(opcja), oczekiwana, "{opcja}");
            }
            assert!(instalacja.posprzatany(wartosc("--query-file")), "{chat:?}");
            assert!(!instalacja.hermesa("argumenty").exists(), "drugie pytanie bez sesji");
        }

        /// Plik ponad limit długości polecenia (Windows 32 KB, Linux 128 KB na argument) dochodzi co do znaku,
        /// przycięty do 200 tys. znaków, a nie bajtów; cudze kodowanie Pythona nie psuje polskich znaków i emoji.
        #[test]
        fn dlugie_pytanie_nowe_linie_cudzyslowy_i_cp1252() {
            let instalacja = Instalacja::z_hermesem();
            instalacja.odpowiedz(r#"printf "\033[1;31mZażółć gęślą jaźń 🚀 ✅\033[0m\n""#);
            let duzy = instalacja.sciezka("duzy.txt");
            let naglowek = "linia 1 \"cudzysłów\" 'apostrof' $(echo nie) `backtick`\n";
            fs::write(&duzy, format!("{naglowek}{}", "X".repeat(210_000))).unwrap();
            let pytanie = "Oceń:\n\"plan A\" i `kod` z $(zmienna)";
            let argv = ["-m", "gpt-6.3-astra", "--plik", duzy.to_str().unwrap(), pytanie];
            assert_eq!(
                instalacja.udane(&argv, &[("PYTHONIOENCODING", "cp1252")]),
                "Zażółć gęślą jaźń 🚀 ✅\n"
            );
            let tresc = instalacja.zapisane("pytanie.txt");
            let ogon = tresc
                .strip_prefix(&format!("{pytanie}\n\n--- plik duzy.txt ---\n{naglowek}"))
                .expect("pytanie i początek pliku bez zmian");
            assert!(ogon.bytes().all(|b| b == b'X'));
            assert_eq!(naglowek.chars().count() + ogon.len(), 200_000);
            assert_eq!(instalacja.srodowisko()["PYTHONIOENCODING"], "utf-8");
        }

        #[test]
        fn lista_i_model_spoza_kont() {
            let instalacja = Instalacja::z_hermesem();
            assert_eq!(
                instalacja.udane(&["--lista"], &[]),
                "openai-codex: gpt-6.3-astra, gpt-6.2-sol\ncommandcode: deepseek/deepseek-v4.1-flash\n"
            );
            instalacja.nieudane(&["-m", "nie-ma-takiego", "x"], "jarvo-model --lista");
        }

        #[test]
        fn profil_bez_kont() {
            let instalacja = Instalacja::z_hermesem();
            instalacja.lista("{}");
            instalacja.nieudane(&["--lista"], "nie ma podłączonych kont");
            instalacja.nieudane(&["-m", "gpt-6.3-astra", "hej"], "nie ma podłączonych kont");
        }

        #[test]
        fn model_bez_odpowiedzi_i_blad_hermesa() {
            let instalacja = Instalacja::z_hermesem();
            let argv = ["-m", "gpt-6.3-astra", "pytanie"];
            instalacja.odpowiedz("echo\n");
            instalacja.nieudane(&argv, "bez odpowiedzi (kod 0)");
            instalacja.odpowiedz("echo \"HTTP 429 rate limit\" >&2\nexit 1\n");
            instalacja.nieudane(&argv, "bez odpowiedzi (kod 1): HTTP 429 rate limit");
        }

        #[test]
        fn przekroczony_czas_sprzata_plik_pytania() {
            let instalacja = Instalacja::z_hermesem();
            instalacja.odpowiedz("sleep 5\n");
            let argv = ["-m", "gpt-6.3-astra", "--timeout", "1", "pytanie"];
            instalacja.nieudane(&argv, "gpt-6.3-astra nie odpowiedział w 1 s");
            let argumenty = instalacja.zapisane("argumenty");
            let plik_pytania = argumenty.lines().next().unwrap();
            assert!(instalacja.posprzatany(plik_pytania), "{plik_pytania}");
        }

        /// `HERMES_HOME` agenta przechodzi do Hermesa, a zmienne sesji, kanbana i wymuszonych kolorów nie.
        #[test]
        fn hermes_home_przechodzi_a_zmienne_sesji_nie() {
            let instalacja = Instalacja::z_hermesem();
            let dom_agenta = instalacja.sciezka("profil-agenta");
            let dom_agenta = dom_agenta.to_str().unwrap();
            let raport = instalacja.sciezka("nie-nadpisuj.json");
            let sesji = [
                ("HERMES_KANBAN_TASK", "task-123"),
                ("HERMES_KANBAN_GOAL_MODE", "1"),
                ("HERMES_SESSION_SOURCE", "telegram"),
                ("HERMES_QUIET_TURN_REPORT_FILE", raport.to_str().unwrap()),
                ("FORCE_COLOR", "1"),
            ];
            let zmienne = [&[("HERMES_HOME", dom_agenta)], &sesji[..]].concat();
            instalacja.udane(&["-m", "gpt-6.3-astra", "pytanie"], &zmienne);
            let srodowisko = instalacja.srodowisko();
            for (nazwa, wartosc) in [
                ("HERMES_HOME", dom_agenta),
                ("PYTHONUTF8", "1"),
                ("PYTHONIOENCODING", "utf-8"),
                ("NO_COLOR", "1"),
            ] {
                assert_eq!(srodowisko.get(nazwa).map(String::as_str), Some(wartosc), "{nazwa}");
            }
            for (nazwa, _) in sesji {
                assert!(!srodowisko.contains_key(nazwa), "{nazwa}");
            }
        }
    }
}
