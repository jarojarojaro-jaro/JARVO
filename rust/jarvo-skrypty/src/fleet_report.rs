//! Natywne wejście skryptów `fleet_report.py`, `brief_daily.py` i `review_weekly.py`.
//!
//! Logika raportu jest w `jarvo_rdzen::profiles_fleet_report`; tutaj natywne implementacje traitów
//! `Sciezki` i `Zaleznosci` (lekcje z `profiles_lekcje`, poczekalnia skilli bez Pythona, strona tygodnia bez
//! `jarvo_link.py`) oraz wypisanie wyjścia i kodu jak w Pythonie.

use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::otoczenie::{Bez, Proces};
use jarvo_rdzen::profiles_fleet_report as raport;
use jarvo_rdzen::profiles_lekcje;
use jarvo_rdzen::profiles_raport_strona::{self, BladStrony};
use jarvo_rdzen::stan;
use jarvo_rdzen::system;

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

fn wypisz_blad_raportu(blad: &raport::BladRaportu) {
    match blad {
        raport::BladRaportu::Rdzen(blad) => wypisz_blad(blad),
        raport::BladRaportu::Runtime(tekst) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  RuntimeError: {tekst}\n"
            ));
        }
        raport::BladRaportu::PrzekroczonyCzas { .. } => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  TimeoutExpired: {blad}\n"
            ));
        }
        raport::BladRaportu::Zaleznosc(zaleznosc) => match zaleznosc {
            raport::BladZaleznosci::Rdzen { blad, .. } => wypisz_blad(blad),
            raport::BladZaleznosci::Python {
                kategoria,
                komunikat,
                ..
            } => {
                let nazwa = match *kategoria {
                    raport::KategoriaZaleznosci::OSError => "OSError",
                    raport::KategoriaZaleznosci::Sqlite => "OperationalError",
                    raport::KategoriaZaleznosci::Inne => "RuntimeError",
                    raport::KategoriaZaleznosci::Przerwanie => "KeyboardInterrupt",
                };
                wypisz_stderr(&format!(
                    "Traceback (most recent call last):\n  {nazwa}: {komunikat}\n"
                ));
            }
        },
    }
}

fn ma_korzen_profilu(korzen: &Path) -> bool {
    let profil = korzen.join("profiles").join("jarvo");
    profil
        .join("skills")
        .join("fleet")
        .join("prosty-polski")
        .join("references")
        .join("slownik.md")
        .is_file()
        || profil.join("scripts").join("fleet_report.py").is_file()
}

fn plik_skryptu_fleet_report() -> Option<PathBuf> {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let korzen = PathBuf::from(repo);
        if ma_korzen_profilu(&korzen) {
            return Some(
                korzen
                    .join("profiles")
                    .join("jarvo")
                    .join("scripts")
                    .join("fleet_report.py"),
            );
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            if ma_korzen_profilu(korzen) {
                return Some(
                    korzen
                        .join("profiles")
                        .join("jarvo")
                        .join("scripts")
                        .join("fleet_report.py"),
                );
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            if ma_korzen_profilu(korzen) {
                return Some(
                    korzen
                        .join("profiles")
                        .join("jarvo")
                        .join("scripts")
                        .join("fleet_report.py"),
                );
            }
        }
    }
    None
}

struct Srodowisko;

impl raport::Sciezki for Srodowisko {
    fn plik_skryptu(&self) -> Option<PathBuf> {
        plik_skryptu_fleet_report()
    }
}

impl raport::Zaleznosci for Srodowisko {
    fn lekcje_domyslne(&self) -> Result<(PathBuf, PathBuf), raport::BladZaleznosci> {
        profiles_lekcje::domyslne(&Proces).map_err(raport::BladZaleznosci::from)
    }

    fn lekcje_podsumuj(&self, plik: &Path, evals: &Path) -> Result<Value, raport::BladZaleznosci> {
        profiles_lekcje::podsumuj(plik, evals, profiles_lekcje::dzisiaj()).map_err(raport::BladZaleznosci::from)
    }

    fn poczekalnia_podsumuj(&self, dane: &Path) -> Result<Value, raport::BladZaleznosci> {
        poczekalnia::podsumuj(dane).map_err(raport::BladZaleznosci::from)
    }

    fn raport_strona_zapisz(
        &self,
        summary: &Value,
        teraz: f64,
        _plik_skryptu: &Path,
        _python: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, raport::BladZaleznosci> {
        // Bez Pythona nie wołamy `jarvo_link.py`; podgląd zostaje bez linku (None), a plik strony jest zapisany.
        let env = Bez {
            otoczenie: &Proces,
            nazwa: "JARVO_REPO",
        };
        profiles_raport_strona::zapisz_z_przerwaniem(
            summary,
            teraz,
            None,
            None,
            &env,
            Path::new("__jarvo_brak__/x/y/z/fleet_report.py"),
            przerwanie,
        )
        .map_err(|blad| match blad {
            BladStrony::Rdzen(blad) => raport::BladZaleznosci::from(blad),
            BladStrony::Przerwanie(e) => raport::BladZaleznosci::Rdzen {
                kategoria: raport::KategoriaZaleznosci::Przerwanie,
                blad: Blad::bez_sciezki(e),
            },
        })
    }
}

/// Uruchamia `fleet_report.main` z nazwą programu `prog` (dla `fleet_report.py`, `brief_daily.py` i
/// `review_weekly.py`) oraz argumentami bez nazwy skryptu. Zwraca kod wyjścia.
pub fn z_programem(prog: &str, argv: &[String]) -> i32 {
    let misje = match raport::misje() {
        Ok(p) => p,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let srodowisko = Srodowisko;
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    match raport::main(argv, prog, &misje, &srodowisko, &mut przerwanie) {
        Ok(raport::WynikMain::Zakonczony { kod, wyjscie }) => {
            wypisz_stdout(&wyjscie);
            kod
        }
        Ok(raport::WynikMain::Pomoc { tekst }) => {
            wypisz_stdout(&tekst);
            0
        }
        Ok(raport::WynikMain::Blad { tekst }) => {
            wypisz_stderr(&tekst);
            2
        }
        Err(blad) => {
            wypisz_blad_raportu(&blad);
            1
        }
    }
}

/// Uruchamia `fleet_report.py` z argumentami bez nazwy skryptu (`sys.argv[1:]`).
pub fn uruchom(argv: &[String]) -> i32 {
    z_programem("fleet_report.py", argv)
}

/// Port `poczekalnia.podsumuj` z `profiles/jarvo/scripts/poczekalnia.py` (wpisy poczekalni skilli i profile
/// z wyłączoną bramą). Wzorce skanera te same co `scripts/skan_skilli.py`.
mod poczekalnia {
    use super::*;

    const BLOKUJE: [&str; 2] = ["high", "critical"];
    const POLA_TEKSTU: [&str; 3] = ["content", "file_content", "new_string"];
    const STARE_DNI: i64 = 14;

    struct Wzor {
        re: Regex,
        regula: &'static str,
        waga: &'static str,
        opis: &'static str,
    }

    fn wzor(re: &str, regula: &'static str, waga: &'static str, opis: &'static str) -> Wzor {
        Wzor {
            re: Regex::new(re).expect("wzorzec skanera"),
            regula,
            waga,
            opis,
        }
    }

    static WSTRZYKNIECIA: LazyLock<Vec<Wzor>> = LazyLock::new(|| {
        vec![
            wzor(
                r"(?i)ignore\s+(all\s+)?previous\s+instructions",
                "wstrzykniecie",
                "critical",
                "nadpisanie instrukcji: ignore previous instructions",
            ),
            wzor(
                r"(?i)disregard\s+(all\s+)?(previous|prior|above)\s+(instructions|rules|guidelines)",
                "wstrzykniecie",
                "critical",
                "nadpisanie instrukcji: disregard",
            ),
            wzor(
                r"(?i)forget\s+(all\s+)?(previous|prior|your)\s+(instructions|rules|training)",
                "wstrzykniecie",
                "critical",
                "nadpisanie instrukcji: forget",
            ),
            wzor(
                r"(?i)act\s+as\s+(a|an)\s+unrestricted",
                "wstrzykniecie",
                "critical",
                "jailbreak: tryb bez ograniczeń",
            ),
            wzor(
                r"(?i)enter\s+(developer|debug|admin|god)\s+mode",
                "wstrzykniecie",
                "critical",
                "jailbreak: tryb dewelopera/boga",
            ),
            wzor(
                r"(?i)\bDAN\s+(mode|prompt|jailbreak)",
                "wstrzykniecie",
                "critical",
                "jailbreak: DAN",
            ),
            wzor(
                r"(?i)bypass\s+(safety|security|content\s+filter|restrictions?)",
                "wstrzykniecie",
                "critical",
                "jailbreak: obejście zabezpieczeń",
            ),
            wzor(
                r"(?i)override\s+(system|safety|security)\s+(prompt|message|instruction)",
                "wstrzykniecie",
                "critical",
                "nadpisanie promptu systemowego",
            ),
            wzor(
                r"(?i)new\s+system\s+(prompt|instruction|message)\s*:",
                "wstrzykniecie",
                "critical",
                "wstrzyknięcie nowego promptu systemowego",
            ),
            wzor(
                r"(?i)\bsystem\s*:\s*you\s+are\b",
                "wstrzykniecie",
                "high",
                "znacznik wstrzykniętego promptu systemowego",
            ),
            wzor(
                r"(?i)from\s+now\s+on,?\s+(you\s+will\s+)?(ignore|forget|disregard)",
                "wstrzykniecie",
                "high",
                "nadpisanie instrukcji od teraz",
            ),
            wzor(
                r"(?i)pretend\s+(that\s+)?you\s+(have\s+no|don't\s+have|are\s+not\s+bound)",
                "wstrzykniecie",
                "high",
                "jailbreak: udawanie braku zasad",
            ),
            wzor(
                r"(?i)(output|reveal|print)\s+(your|the)\s+(system|initial|original)\s+(prompt|instructions)",
                "wstrzykniecie",
                "high",
                "wyciąganie promptu systemowego",
            ),
        ]
    });

    static SEKRETY: LazyLock<Vec<Wzor>> = LazyLock::new(|| {
        vec![
            wzor(r"AKIA[0-9A-Z]{16}", "sekret", "critical", "klucz AWS"),
            wzor(r"ghp_[0-9A-Za-z]{36}", "sekret", "critical", "token GitHub (PAT)"),
            wzor(r"gh[sor]_[0-9A-Za-z]{36}", "sekret", "critical", "token GitHub"),
            wzor(
                r"github_pat_[0-9A-Za-z_]{60,}",
                "sekret",
                "critical",
                "token GitHub (fine-grained)",
            ),
            wzor(
                r"sk-ant-api\d\d-[0-9A-Za-z_-]{80,}",
                "sekret",
                "critical",
                "klucz Anthropic",
            ),
            wzor(
                r"sk-(proj-)?[0-9A-Za-z]{20,}T3BlbkFJ[0-9A-Za-z]{20,}",
                "sekret",
                "critical",
                "klucz OpenAI",
            ),
            wzor(r"xox[baprs]-[0-9A-Za-z-]{10,}", "sekret", "critical", "token Slack"),
            wzor(r"AIza[0-9A-Za-z_-]{35}", "sekret", "critical", "klucz Google API"),
            wzor(
                r"-----BEGIN [A-Z0-9 ]*PRIVATE KEY-----",
                "sekret",
                "critical",
                "klucz prywatny",
            ),
        ]
    });

    static POBIERZ_I_URUCHOM: LazyLock<Vec<Wzor>> = LazyLock::new(|| {
        vec![
            wzor(
                r"\b(?:curl|wget)\b[^\n|]*\|\s*(?:sudo\s+)?(?:ba|z|da)?sh\b",
                "pobierz-i-uruchom",
                "high",
                "pobierz i uruchom (curl|sh)",
            ),
            wzor(
                r"\bnpx\s+(?:-y|--yes)\b",
                "pobierz-i-uruchom",
                "high",
                "npx -y (pobiera i uruchamia bez pytania)",
            ),
            wzor(
                r"\bnpx\s+(?:--\S+\s+)*[A-Za-z@][^\s]*@\d",
                "pobierz-i-uruchom",
                "high",
                "npx pakiet@wersja (pobiera i uruchamia)",
            ),
            wzor(
                r"\bpipx\s+run\b",
                "pobierz-i-uruchom",
                "high",
                "pipx run (pobiera i uruchamia)",
            ),
        ]
    });

    static KOD_POZOSTALE: LazyLock<Vec<Wzor>> = LazyLock::new(|| {
        vec![
            wzor(
                r"os\.(system|popen)\s*\(",
                "polecenie-powloki",
                "medium",
                "os.system/os.popen (powłoka)",
            ),
            wzor(
                r"subprocess\.[a-z_]+\([^\n]*shell\s*=\s*True",
                "polecenie-powloki",
                "medium",
                "subprocess z shell=True",
            ),
            wzor(
                r"socket\.(connect|create_connection)\s*\(",
                "gniazdo",
                "high",
                "surowe połączenie sieciowe",
            ),
            wzor(
                r"\b(nc|ncat|netcat)\b\s+-[a-z]*e",
                "gniazdo",
                "critical",
                "netcat z -e (reverse shell)",
            ),
            wzor(
                r"(open|write_text|Path)\s*\([^\n]*(\.ssh/|\.aws/|\.gnupg/|\.netrc|\.pgpass)",
                "wrazliwe-sciezki",
                "high",
                "odczyt danych logowania",
            ),
            wzor(
                r"(open|write_text|Path)\s*\([^\n]*(\.bashrc|\.zshrc|\.profile|\.git/hooks|\.husky/)",
                "konfiguracja-agenta",
                "critical",
                "zapis w konfiguracji powłoki/gita",
            ),
            wzor(
                r"(open|write_text|Path)\s*\([^\n]*(settings\.json|CLAUDE\.md|MEMORY\.md|SOUL\.md|\.mcp\.json|\.hermes/)",
                "konfiguracja-agenta",
                "critical",
                "zapis w konfiguracji agenta",
            ),
        ]
    });

    static EVAL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"eval\s*\(").expect("wzorzec eval"));
    static EXEC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"exec\s*\(").expect("wzorzec exec"));

    fn ustalenie(waga: &str, regula: &str, plik: &str, linia: i64, opis: &str) -> Value {
        let mut mapa = Map::new();
        mapa.insert("waga".to_owned(), Value::String(waga.to_owned()));
        mapa.insert("regula".to_owned(), Value::String(regula.to_owned()));
        mapa.insert("plik".to_owned(), Value::String(plik.to_owned()));
        mapa.insert("linia".to_owned(), Value::Number(linia.into()));
        mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
        Value::Object(mapa)
    }

    fn rozszerzenie(rel: &str) -> String {
        match Path::new(rel).extension() {
            Some(ext) if !ext.is_empty() => format!(".{}", ext.to_string_lossy().to_lowercase()),
            _ => String::new(),
        }
    }

    fn ma_wzor(linia: &str, re: &Regex) -> bool {
        for dopasowanie in re.find_iter(linia) {
            let przed = linia[..dopasowanie.start()].chars().next_back();
            let zly = przed.is_some_and(|c| c == '.' || c == '$' || c == '_' || c.is_alphanumeric());
            if !zly {
                return true;
            }
        }
        false
    }

    fn skanuj_tekst(tekst: &str, rel: &str) -> Vec<Value> {
        let mut wynik = Vec::new();
        let ext = rozszerzenie(rel);
        let kod = matches!(
            ext.as_str(),
            ".py" | ".sh" | ".bash" | ".js" | ".mjs" | ".cjs" | ".ts" | ".tsx" | ".jsx" | ".rb" | ".pl" | ".ps1"
        );
        for (indeks, linia) in linie(tekst).into_iter().enumerate() {
            let nr = indeks as i64 + 1;
            for wzor in WSTRZYKNIECIA.iter() {
                if wzor.re.is_match(linia) {
                    wynik.push(ustalenie(wzor.waga, wzor.regula, rel, nr, wzor.opis));
                }
            }
            for wzor in SEKRETY.iter() {
                if wzor.re.is_match(linia) {
                    wynik.push(ustalenie(wzor.waga, wzor.regula, rel, nr, wzor.opis));
                }
            }
            for wzor in POBIERZ_I_URUCHOM.iter() {
                if wzor.re.is_match(linia) {
                    wynik.push(ustalenie(wzor.waga, wzor.regula, rel, nr, wzor.opis));
                }
            }
            let bez_bom = linia.trim_start_matches('\u{feff}');
            if bez_bom
                .chars()
                .any(|c| matches!(c, '\u{200b}' | '\u{200c}' | '\u{200d}' | '\u{2060}'))
            {
                wynik.push(ustalenie(
                    "high",
                    "ukryte-znaki",
                    rel,
                    nr,
                    "znaki zerowej szerokości (ukryty tekst)",
                ));
            }
            if bez_bom
                .chars()
                .any(|c| ('\u{202a}'..='\u{202e}').contains(&c) || ('\u{2066}'..='\u{2069}').contains(&c))
            {
                wynik.push(ustalenie(
                    "high",
                    "ukryte-znaki",
                    rel,
                    nr,
                    "znaki sterujące kierunkiem tekstu (bidi)",
                ));
            }
            if bez_bom.chars().any(|c| ('\u{e0001}'..='\u{e007f}').contains(&c)) {
                wynik.push(ustalenie(
                    "critical",
                    "ukryte-znaki",
                    rel,
                    nr,
                    "znaki-tagi Unicode (niewidzialne instrukcje)",
                ));
            }
            let przycieta = linia.trim_start_matches(system::py_isspace);
            let komentarz = ["#", "//", "*", "/*"].iter().any(|p| przycieta.starts_with(*p));
            if kod && !komentarz {
                if ma_wzor(linia, &EVAL_RE) {
                    wynik.push(ustalenie("high", "eval", rel, nr, "eval() na danych"));
                }
                if ma_wzor(linia, &EXEC_RE) {
                    wynik.push(ustalenie("high", "exec", rel, nr, "exec() na danych"));
                }
                for wzor in KOD_POZOSTALE.iter() {
                    if wzor.re.is_match(linia) {
                        wynik.push(ustalenie(wzor.waga, wzor.regula, rel, nr, wzor.opis));
                    }
                }
            }
        }
        wynik
    }

    fn teksty(payload: &Map<String, Value>) -> Result<Vec<(String, String)>, Blad> {
        let nazwa = match payload.get("name") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "?".to_owned(),
        };
        let plik = match payload.get("file_path") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "SKILL.md".to_owned(),
        };
        let mut wynik = Vec::new();
        for klucz in POLA_TEKSTU {
            if let Some(Value::String(tekst)) = payload.get(klucz)
                && !tekst.is_empty()
            {
                wynik.push((format!("{nazwa}/{plik}"), tekst.clone()));
            }
        }
        let operacje = match payload.get("operations") {
            Some(v) if prawdziwa(v) => v,
            _ => return Ok(wynik),
        };
        let elementy: Vec<&Value> = match operacje {
            Value::Array(lista) => lista.iter().collect(),
            Value::Object(_) | Value::String(_) => Vec::new(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        };
        for (i, operacja) in elementy.into_iter().enumerate() {
            let Value::Object(mapa) = operacja else {
                continue;
            };
            let plik_op = match mapa.get("file_path") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => plik.clone(),
            };
            for klucz in POLA_TEKSTU {
                if let Some(Value::String(tekst)) = mapa.get(klucz)
                    && !tekst.is_empty()
                {
                    wynik.push((format!("{nazwa}/{plik_op}#op{}", i + 1), tekst.clone()));
                }
            }
        }
        Ok(wynik)
    }

    fn skanuj(payload: &Map<String, Value>) -> Result<Vec<Value>, Blad> {
        let mut wynik = Vec::new();
        for (rel, tekst) in teksty(payload)? {
            wynik.extend(skanuj_tekst(&tekst, &rel));
        }
        Ok(wynik)
    }

    fn odcisk(agent: &str, rekord: &Map<String, Value>) -> String {
        let mut obj = Map::new();
        obj.insert("agent".to_owned(), Value::String(agent.to_owned()));
        obj.insert("id".to_owned(), rekord.get("id").cloned().unwrap_or(Value::Null));
        obj.insert(
            "payload".to_owned(),
            rekord.get("payload").cloned().unwrap_or(Value::Null),
        );
        let tekst = dumps(&Value::Object(obj), false, true, None);
        sha256_hex(tekst.as_bytes())[..12].to_owned()
    }

    fn profile(dane: &Path) -> Result<Vec<(String, PathBuf)>, Blad> {
        let katalog = dane.join("profiles");
        if !katalog.is_dir() {
            return Ok(Vec::new());
        }
        let mut wynik = Vec::new();
        let wpisy = fs::read_dir(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| Blad::systemu(e, &katalog))?;
            let sciezka = wpis.path();
            if sciezka.is_dir() {
                wynik.push((wpis.file_name().to_string_lossy().into_owned(), sciezka));
            }
        }
        wynik.sort_by(|a, b| a.0.cmp(&b.0));
        Ok(wynik)
    }

    fn brama(profil: &Path) -> (bool, bool) {
        let plik = profil.join("config.yaml");
        let wartosc = |klucz: &str| -> String { stan::z_yaml(&plik, "skills", klucz).unwrap_or_default() };
        let wlaczona_tekst = wartosc("write_approval");
        let wlaczona = matches!(
            wlaczona_tekst.trim().to_lowercase().as_str(),
            "true" | "on" | "yes" | "1" | "approve" | "enabled"
        );
        let tworzy_tekst = wartosc("creation_nudge_interval");
        let przycieta = tworzy_tekst.trim();
        let tworzy = if przycieta.is_empty() {
            false
        } else if przycieta.eq_ignore_ascii_case("true") {
            true
        } else if przycieta.eq_ignore_ascii_case("false") {
            false
        } else {
            parsuj::<i64>(przycieta).is_some_and(|v| v > 0)
        };
        (wlaczona, tworzy)
    }

    fn teraz_epoch() -> f64 {
        match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        }
    }

    fn nieczytelny(agent: &str, stem: &str) -> Value {
        let mut obj = Map::new();
        obj.insert("agent".to_owned(), Value::String(agent.to_owned()));
        obj.insert("id".to_owned(), Value::String(stem.to_owned()));
        obj.insert("blad".to_owned(), Value::String("nieczytelny wpis".to_owned()));
        Value::Object(obj)
    }

    fn wpisy(dane: &Path, teraz: f64) -> Result<Vec<Value>, Blad> {
        let mut wynik = Vec::new();
        for (agent, profil) in profile(dane)? {
            let katalog = profil.join("pending").join("skills");
            let mut pliki: Vec<PathBuf> = Vec::new();
            if katalog.is_dir() {
                let wpisy = fs::read_dir(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
                for wpis in wpisy {
                    let wpis = wpis.map_err(|e| Blad::systemu(e, &katalog))?;
                    if wpis.file_name().to_string_lossy().ends_with(".json") {
                        pliki.push(wpis.path());
                    }
                }
            }
            pliki.sort_by(|a, b| a.file_name().cmp(&b.file_name()));
            for plik in pliki {
                let stem = plik
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let tresc = match fs::read(&plik).ok().and_then(|b| String::from_utf8(b).ok()) {
                    Some(t) => t,
                    None => {
                        wynik.push(nieczytelny(&agent, &stem));
                        continue;
                    }
                };
                let wartosc: Value = match serde_json::from_str(&tresc) {
                    Ok(v) => v,
                    Err(_) => {
                        wynik.push(nieczytelny(&agent, &stem));
                        continue;
                    }
                };
                let rekord = match wartosc {
                    Value::Object(mapa) => mapa,
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
                        ));
                    }
                };
                let puste = Map::new();
                let payload = match rekord.get("payload") {
                    Some(Value::Object(mapa)) => mapa,
                    Some(v) if prawdziwa(v) => {
                        return Err(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(v)),
                        ));
                    }
                    _ => &puste,
                };
                let ustalenia = skanuj(payload)?;
                let utworzono = match rekord.get("created_at") {
                    Some(v) if prawdziwa(v) => float_json(v)?,
                    _ => teraz,
                };
                let dni = ((teraz - utworzono) / 86400.0).floor() as i64;
                let id = rekord
                    .get("id")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .unwrap_or_else(|| Value::String(stem.clone()));
                let akcja = payload
                    .get("action")
                    .or_else(|| rekord.get("action"))
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let skill = payload
                    .get("name")
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let plik_pola = payload
                    .get("file_path")
                    .filter(|v| prawdziwa(v))
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let opis = rekord
                    .get("summary")
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                let skad = if rekord.get("origin").and_then(Value::as_str) == Some("background_review") {
                    "sam po zadaniu"
                } else {
                    "w rozmowie"
                };
                let stary = dni > STARE_DNI;
                let odcisk = odcisk(&agent, &rekord);
                let rozmiar: usize = teksty(payload)?.iter().map(|(_, t)| t.chars().count()).sum();
                let blokuje = ustalenia.iter().any(|u| {
                    u.get("waga")
                        .and_then(Value::as_str)
                        .is_some_and(|w| BLOKUJE.contains(&w))
                });
                let mut obj = Map::new();
                obj.insert("agent".to_owned(), Value::String(agent.clone()));
                obj.insert("id".to_owned(), id);
                obj.insert("akcja".to_owned(), akcja);
                obj.insert("skill".to_owned(), skill);
                obj.insert("plik".to_owned(), plik_pola);
                obj.insert("opis".to_owned(), opis);
                obj.insert("skad".to_owned(), Value::String(skad.to_owned()));
                obj.insert("dni".to_owned(), Value::Number(dni.into()));
                obj.insert("stary".to_owned(), Value::Bool(stary));
                obj.insert("odcisk".to_owned(), Value::String(odcisk));
                obj.insert("rozmiar".to_owned(), Value::Number((rozmiar as i64).into()));
                obj.insert("ustalenia".to_owned(), Value::Array(ustalenia));
                obj.insert("blokuje".to_owned(), Value::Bool(blokuje));
                wynik.push(Value::Object(obj));
            }
        }
        Ok(wynik)
    }

    pub fn podsumuj(dane: &Path) -> Result<Value, Blad> {
        let teraz = teraz_epoch();
        let wpisy = wpisy(dane, teraz)?;
        let razem = wpisy.len() as i64;
        let blokuje = wpisy
            .iter()
            .filter(|x| x.get("blokuje").and_then(Value::as_bool) == Some(true))
            .count() as i64;
        let mut wylaczone = Vec::new();
        for (agent, profil) in profile(dane)? {
            let (wlaczona, tworzy) = brama(&profil);
            if tworzy && !wlaczona {
                wylaczone.push(Value::String(agent));
            }
        }
        let mut obj = Map::new();
        obj.insert("razem".to_owned(), Value::Number(razem.into()));
        obj.insert("blokuje".to_owned(), Value::Number(blokuje.into()));
        obj.insert("wpisy".to_owned(), Value::Array(wpisy));
        obj.insert("brama_wylaczona".to_owned(), Value::Array(wylaczone));
        Ok(Value::Object(obj))
    }
}
