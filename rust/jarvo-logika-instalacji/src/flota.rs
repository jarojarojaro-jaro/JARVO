//! Flota natywnie: build profili i instalacja floty w układzie instalacji (docs/NATYWNIE.md: S05, S06, S07, E4).
//!
//! `zainstaluj_flote` buduje profile jak `jarvo skrypt build` do `<root>/build`, potem instaluje flotę jak
//! `jarvo skrypt install_fleet` w `<dane>` i zwraca podsumowanie z polem `build`. Środowisko obu kroków to otoczenie
//! bez zmiennych obcych (srodowisko.OBCE) z HERMES_HOME Jarva, Pythonem Hermesa dla budowy crona i wyjściem w UTF-8.
//!
//! Restartu nie robimy: robi go nadzorca. `uslugi_do_restartu` daje nazwy usług nadzorcy ("brama", "panel"),
//! a `potwierdz_restart_panelu` zapisuje odcisk wtyczek po restarcie panelu.

use crate::lokalny_instalator::ustaw_env;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Instant;

use serde_json::{Map, Number, Value};

use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona, wczytaj_json, zaokraglij};
use jarvo_fundament::limit_czasu;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{tekst, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::{self, MACOS, Uklad, WINDOWS};
use jarvo_fundament::system as sys;
use jarvo_fundament::tekst::linie as linie_pythona;

/// Nazwa profilu Jarva: jego profil jest znakiem, że flota już zainstalowana.
pub(crate) const ORKIESTRATOR: &str = "jarvo";
/// `<dane>/plugins`: odcisk wtyczek panelu po jego restarcie.
pub(crate) const ZNACZNIK_PANELU: &str = ".odcisk-panelu";
/// `<stan>`: klucze configu profili zależne od instalacji.
pub(crate) const USTAWIENIA_PROFILI: &str = "flota-ustawienia.json";
/// Pierwszy build klonuje rzadko 34 repo skilli, kolejne biorą je z cache.
pub(crate) const CZAS_BUILDU: f64 = 3600.0;
/// Profile update kopiuje skille 10 profili, zasiew skarbca i lint.
pub(crate) const CZAS_INSTALACJI: f64 = 3600.0;
/// Zmienna nakładki prywatnej, jak rust/jarvo-build/src/fleet.rs.
pub(crate) const NAKLADKA_ENV: &str = "JARVO_NAKLADKA";
/// Zmienna agentów właściciela, jak rust/jarvo-build/src/fleet.rs.
pub(crate) const AGENCI_ENV: &str = "JARVO_AGENCI";
/// Git pull nakładki: dłużej nie czekamy, aktualizacja idzie dalej.
pub const CZAS_PULL: f64 = 120.0;
/// Lekka instalacja: bez skilli z tych źródeł.
pub(crate) const OPCJA_BEZ_ZRODLA: &str = "--bez-zrodla";

/// Tokeny ścieżek E4 i opcje jarvo skrypt build, które je ustawiają.
pub(crate) const OPCJE_BUILDU: [(&str, &str); 5] = [
    ("DATA_DIR", "--dane"),
    ("REPO_DIR", "--repo-dir"),
    ("TOOLS_DIR", "--tools-dir"),
    ("BIN_DIR", "--bin-dir"),
    ("PY", "--py"),
];

/// Mózg wybrany w panelu, w `<dane>/jarvo`; czyta go budowa (`--wybor-modelu`).
const WYBOR_MOZGU: [&str; 2] = ["state", "dostawca-modeli.json"];

/// Modele z obrazem dla dostawców floty (27.11): DeepSeek V4 Pro gubi obraz bez błędu.
pub(crate) const MODELE_Z_OBRAZEM: [(&str, &[(&str, bool)]); 1] = [(
    "commandcode",
    &[
        ("deepseek/deepseek-v4.1-flash", true),
        ("deepseek/deepseek-v4-flash", true),
        ("moonshotai/Kimi-K2.6", true),
        ("deepseek/deepseek-v4-pro", false),
    ],
)];

/// Opcje instalacji floty.
#[derive(Debug, Clone, Default)]
pub struct OpcjeFloty {
    /// Pierwsza instalacja albo None: rozpoznaje `pierwsza_instalacja`.
    pub pierwsza: Option<bool>,
    /// `--resume-cron` po wznowieniu rutyn.
    pub wznow_rutyny: bool,
    /// Źródła skilli pomijane przez lekką instalację.
    pub bez_zrodel: Vec<String>,
}

/// Klucze wszystkich profili zależne od instalacji (MODELE_Z_OBRAZEM, kompresja, oczy, zgody).
pub fn klucze_wszystkich() -> Value {
    let mut mapa = Map::new();
    mapa.insert("updates.check".to_owned(), Value::Bool(false));
    mapa.insert("compression.model_thresholds.deepseek".to_owned(), liczba_f64(0.7));
    mapa.insert("compression.threshold_tokens".to_owned(), Value::Number(700000.into()));
    mapa.insert(
        "compression.idle_compact_after_seconds".to_owned(),
        Value::Number(0.into()),
    );
    mapa.insert("compression.proactive_prune_tokens".to_owned(), Value::Number(0.into()));
    for (dostawca, modele) in MODELE_Z_OBRAZEM {
        let mut mapa_modeli = Map::new();
        for (model, vision) in modele {
            let mut wpis = Map::new();
            wpis.insert("supports_vision".to_owned(), Value::Bool(*vision));
            mapa_modeli.insert((*model).to_owned(), Value::Object(wpis));
        }
        mapa.insert(format!("providers.{dostawca}.models"), Value::Object(mapa_modeli));
    }
    mapa.insert("auxiliary.vision.timeout".to_owned(), Value::Number(45.into()));
    mapa.insert(
        "auxiliary.vision.reasoning_effort".to_owned(),
        Value::String("low".to_owned()),
    );
    mapa.insert("tools.tool_search.enabled".to_owned(), Value::String("off".to_owned()));
    mapa.insert("approvals.timeout".to_owned(), Value::Number(86400.into()));
    Value::Object(mapa)
}

/// Zależności nieobecnych w bazie modułów i wywołań modułu przy `ustawienia_profili`.
pub trait ZaleznosciProfili<E> {
    /// `KLUCZE_WSZYSTKICH` (moduł może być podmieniony w testach).
    fn klucze_wszystkich(&mut self) -> Result<Value, E>;
    /// `telefon.klucze_profili(u, agenci)`.
    fn telefon_klucze_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, E>;
    /// `local_ai.klucze(u)`.
    fn local_ai_klucze(&mut self, u: &Uklad) -> Result<Value, E>;
}

/// Zależności `zainstaluj_flote`.
pub trait ZaleznosciFloty<E: From<Blad>> {
    fn katalog_kodu(&mut self, u: &Uklad) -> Result<PathBuf, E>;
    fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), E>;
    fn python_floty(&mut self, u: &Uklad, hermes_py: &Path) -> Result<PathBuf, E>;
    fn pierwsza_instalacja(&mut self, u: &Uklad) -> Result<bool, E>;
    fn agenci_buildu(&mut self, u: &Uklad) -> Result<Vec<String>, E>;
    fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, E>;
    fn argv_instalacji(
        &mut self,
        u: &Uklad,
        app: &Path,
        python: &Path,
        pierwsza: bool,
        wznow_rutyny: bool,
        ustawienia: Option<&Path>,
    ) -> Result<Vec<String>, E>;
    fn przygotuj_powloki(&mut self, u: &Uklad, agenci: &[String]) -> Result<(), E>;
    fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, E>;
    fn lekki_profil_zapewnij(&mut self, u: &Uklad) -> Result<Value, E>;
    /// Komunikat, gdy `app` nie jest katalogiem kodu Jarva.
    fn brak_kodu(&mut self, app: &Path) -> Result<Option<String>, E>;
    /// Wykonuje build floty (`argv_buildu`) w `app`; zwraca kod i ostatnie linie wyjścia.
    fn wykonaj_build(
        &mut self,
        app: &Path,
        argv: &[String],
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, Vec<String>), E>;
    /// Wykonuje instalację floty (`argv_instalacji`) w `<dane>`; zwraca kod i ostatnie linie wyjścia.
    fn wykonaj_instalacje(
        &mut self,
        app: &Path,
        argv: &[String],
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, Vec<String>), E>;
    fn czas_buildu(&mut self) -> f64 {
        CZAS_BUILDU
    }
    fn czas_instalacji(&mut self) -> f64 {
        CZAS_INSTALACJI
    }
    /// `nakladka_floty(u, e, log)` z modułu (monkeypatch działa jak w Pythonie); zwraca `str(n)` albo None.
    fn nakladka_floty(
        &mut self,
        u: &Uklad,
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<String>, E>;
}

fn as_posix(p: &Path) -> String {
    let t = tekst(p);
    if WINDOWS { t.replace('\\', "/") } else { t }
}

fn jarvo_dane(u: &Uklad) -> PathBuf {
    zlacz(&u.dane, "jarvo")
}

fn liczba_f64(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn blad_sciezki_pythona(v: &Value) -> String {
    format!(
        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
        typ_pythona(v)
    )
}

fn komunikat_timeout(argv: &[String], czas: &str) -> String {
    let lista: Vec<String> = argv.iter().map(|a| sys::repr_napisu(a)).collect();
    format!("Command '[{}]' timed out after {czas} seconds", lista.join(", "))
}

fn slowo_polecenia(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|z| {
            z.is_ascii_alphanumeric() || matches!(z, '_' | '.' | '/' | ':' | '@' | '%' | '+' | '=' | ',' | '-')
        })
}

fn waliduj_odcisk(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn ostatnie_linie(ogon: &[String]) -> String {
    let start = ogon.len().saturating_sub(6);
    ogon[start..]
        .iter()
        .map(|x| format!("    {x}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn lista_tekstow_json(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(lista) => Some(lista.iter().map(tekst_pythona).collect()),
        Value::String(s) => Some(s.chars().map(|c| c.to_string()).collect()),
        Value::Object(mapa) => Some(mapa.keys().cloned().collect()),
        _ => None,
    }
}

/// `env` bez zmiennych obcych (srodowisko.OBCE) + HERMES_HOME Jarva, Python Hermesa dla budowy crona i wyjście
/// w UTF-8. Na Windows nazwy zmiennych nie rozróżniają wielkości liter.
pub(crate) fn _env(u: &Uklad, env: &[(String, String)], python: &Path) -> Vec<(String, String)> {
    let obce: HashSet<String> = srodowisko::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let mut wynik: Vec<(String, String)> = Vec::new();
    for (klucz, wartosc) in env {
        if !obce.contains(&klucz.to_uppercase()) {
            wynik.push((klucz.clone(), wartosc.clone()));
        }
    }
    let dane = tekst(&sys::pathlib(u.dane.as_os_str()));
    let python_tekst = tekst(&sys::pathlib(python.as_os_str()));
    let stan_pm = tekst(&srodowisko::stan_pm(u));
    let nadpisz = [
        ("HERMES_HOME", dane),
        ("JARVO_HERMES_PYTHON", python_tekst),
        ("HERMES_INSTALL_STATE_DIR", stan_pm),
        ("PYTHONUTF8", "1".to_owned()),
        ("PYTHONIOENCODING", "utf-8".to_owned()),
        ("NO_COLOR", "1".to_owned()),
    ];
    for (klucz, wartosc) in nadpisz {
        let duzy = klucz.to_uppercase();
        wynik.retain(|(k, _)| k.to_uppercase() != duzy);
        wynik.push((klucz.to_owned(), wartosc));
    }
    wynik
}

/// (checkout Hermesa, Python jego venvu) z current.json; BladFloty, gdy Hermesa nie ma.
pub fn python_hermesa(u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
    let biez = srodowisko::biezace(u);
    let hermes = match biez.get("hermes") {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => return Err(Blad::komunikat(Rodzaj::ZlyTyp, blad_sciezki_pythona(inne))),
        },
        _ => {
            let current = tekst(&zlacz(&u.program, "current.json"));
            return Err(Blad::komunikat(
                Rodzaj::Flota,
                format!(
                    "Nie ma zainstalowanego Hermesa: {current} nie wskazuje checkoutu. Uruchom najpierw \
                     instalację Jarva (`jarvo instaluj`)."
                ),
            ));
        }
    };
    let checkout = sys::pathlib(PathBuf::from(hermes).as_os_str());
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Err(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "Brak Pythona Hermesa ({}): instalacja jest niepełna. Uruchom `jarvo instaluj` jeszcze raz.",
                tekst(&python)
            ),
        ));
    }
    Ok((checkout, python))
}

/// Python skryptów floty (token @@PY@@, F12): venv narzędzi z narzedzia.json przez stałą ścieżkę, a do czasu jego
/// instalacji Python Hermesa.
pub fn python_floty(u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
    let narz = srodowisko::narzedzia(u);
    let wpis = narz.get("venv-narzedzia");
    let py = match wpis {
        Some(Value::Object(mapa)) => mapa.get("python"),
        _ => None,
    };
    let py = match py {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::String(_) => None,
            inne => return Err(Blad::komunikat(Rodzaj::ZlyTyp, blad_sciezki_pythona(inne))),
        },
        _ => None,
    };
    if let Some(py) = py {
        let sciezka = sys::pathlib(PathBuf::from(py).as_os_str());
        if sciezka.is_file() {
            return srodowisko::stala_sciezka(u, &sciezka);
        }
    }
    Ok(hermes_py.to_path_buf())
}

/// Kod Jarva widziany przez flotę (token @@REPO_DIR@@): `<program>/app/current`, gdy wskazuje `app`, inaczej sam
/// `app` (M5: prompty i skille bez skrótu wersji).
pub(crate) fn kod_floty(u: &Uklad, app: &Path) -> Result<PathBuf, Blad> {
    srodowisko::stala_sciezka(u, app)
}

/// Wartości tokenów ścieżek tej instalacji, zawsze z `/` (Path.as_posix()). @@PY@@ to słowo polecenia w skillach:
/// w cudzysłowie, gdy ścieżka ma spację albo inny znak spoza bezpiecznych; opcji jarvo skrypt build idzie ścieżka bez
/// cudzysłowu.
pub fn wartosci_tokenow(u: &Uklad, app: &Path, py: &Path) -> Result<Vec<(String, String)>, Blad> {
    let jd = jarvo_dane(u);
    let py_tekst = as_posix(py);
    let repo_dir = as_posix(&kod_floty(u, app)?);
    let py_wartosc = if slowo_polecenia(&py_tekst) {
        py_tekst
    } else {
        format!("\"{py_tekst}\"")
    };
    Ok(vec![
        ("DATA_DIR".to_owned(), as_posix(&u.dane)),
        ("JARVO_DIR".to_owned(), as_posix(&jd)),
        ("KNOWLEDGE_DIR".to_owned(), as_posix(&zlacz(&jd, "knowledge"))),
        ("MISSIONS_DIR".to_owned(), as_posix(&zlacz(&jd, "missions"))),
        ("WORKSPACES_DIR".to_owned(), as_posix(&zlacz(&jd, "workspaces"))),
        ("INBOX_DIR".to_owned(), as_posix(&zlacz(&jd, "inbox"))),
        ("REPO_DIR".to_owned(), repo_dir),
        ("BUILD_DIR".to_owned(), as_posix(&u.build)),
        ("TOOLS_DIR".to_owned(), as_posix(&zlacz(&u.program, "narzedzia-floty"))),
        ("BIN_DIR".to_owned(), as_posix(&zlacz(&u.program, "bin-floty"))),
        ("PY".to_owned(), py_wartosc),
    ])
}

/// Argumenty jarvo skrypt build.
pub(crate) fn argv_buildu(u: &Uklad, app: &Path, checkout: &Path, py_floty: &Path) -> Result<Vec<String>, Blad> {
    let jd = jarvo_dane(u);
    let mut argv = vec![
        "--hermes-src".to_owned(),
        tekst(checkout),
        "--out".to_owned(),
        tekst(&u.build),
        "--cache".to_owned(),
        tekst(&zlacz(&u.cache, "build")),
        "--runtime-build-dir".to_owned(),
        as_posix(&u.build),
        "--wybor-modelu".to_owned(),
        tekst(&zlacz_wiele(&jd, &WYBOR_MOZGU)),
    ];
    let konfig = zlacz_wiele(&jd, &["konfig", "jarvo.env"]);
    if konfig.is_file() {
        argv.push("--env-file".to_owned());
        argv.push(tekst(&konfig));
    }
    argv.extend(["--uklad", "natywny", "--system", system()].map(str::to_owned));
    let repo_dir = as_posix(&kod_floty(u, app)?);
    let wartosc_opcji = |token: &str| -> String {
        match token {
            "DATA_DIR" => as_posix(&u.dane),
            "REPO_DIR" => repo_dir.clone(),
            "TOOLS_DIR" => as_posix(&zlacz(&u.program, "narzedzia-floty")),
            "BIN_DIR" => as_posix(&zlacz(&u.program, "bin-floty")),
            "PY" => as_posix(py_floty),
            _ => String::new(),
        }
    };
    for (token, opcja) in OPCJE_BUILDU {
        argv.push(opcja.to_owned());
        argv.push(wartosc_opcji(token));
    }
    Ok(argv)
}

/// System tej instalacji w nazwach jarvo skrypt build (`--system`): windows, macos albo linux.
pub(crate) fn system() -> &'static str {
    if WINDOWS {
        "windows"
    } else if MACOS {
        "macos"
    } else {
        "linux"
    }
}

/// Argumenty jarvo skrypt install_fleet: sekrety z konfiguracji, ustawienia profili, first-run i resume-cron.
pub fn argv_instalacji(
    u: &Uklad,
    app: &Path,
    python: &Path,
    pierwsza: bool,
    wznow_rutyny: bool,
    ustawienia: Option<&Path>,
) -> Vec<String> {
    let jd = jarvo_dane(u);
    let konfig = zlacz(&jd, "konfig");
    let sekrety = if zlacz(&konfig, "host.env").is_file() {
        vec!["--sekrety".to_owned(), tekst(&konfig)]
    } else {
        vec!["--bez-sekretow".to_owned()]
    };
    let mut argv = vec![
        "--dane".to_owned(),
        tekst(&u.dane),
        "--build".to_owned(),
        tekst(&u.build),
        "--repo".to_owned(),
        tekst(app),
        "--narzedzia".to_owned(),
        tekst(&zlacz(&u.program, "narzedzia-floty")),
        "--hermes-python".to_owned(),
        tekst(python),
        "--podsumowanie".to_owned(),
        tekst(&zlacz(&u.stan, "flota.json")),
    ];
    argv.extend(sekrety);
    if let Some(ustawienia) = ustawienia {
        argv.push("--ustawienia-profili".to_owned());
        argv.push(tekst(ustawienia));
    }
    if pierwsza {
        argv.push("--first-run".to_owned());
    }
    if wznow_rutyny {
        argv.push("--resume-cron".to_owned());
    }
    argv
}

/// Flota jeszcze niezainstalowana: profil Jarva bez distribution.yaml.
pub fn pierwsza_instalacja(u: &Uklad) -> bool {
    !zlacz_wiele(&u.dane, &["profiles", ORKIESTRATOR, "distribution.yaml"]).is_file()
}

/// Agenci z `<root>/build/BUILD.json` (pusta lista, gdy plik nieczytelny).
pub fn agenci_buildu(u: &Uklad) -> Result<Vec<String>, Blad> {
    let dane = wczytaj_json(&zlacz(&u.build, "BUILD.json"));
    let agents = match dane.get("agents") {
        Some(v) if prawdziwa(v) => v,
        _ => return Ok(Vec::new()),
    };
    let lista = match agents {
        Value::Array(lista) => lista,
        Value::String(_) | Value::Object(_) => return Ok(Vec::new()),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut wynik = Vec::new();
    for a in lista {
        let Value::Object(mapa) = a else { continue };
        if let Some(agent) = mapa.get("agent")
            && prawdziwa(agent)
        {
            wynik.push(tekst_pythona(agent));
        }
    }
    Ok(wynik)
}

/// `<stan>/powloka/<agent>.sh`: plik terminal.shell_init_files profilu na Windows.
pub(crate) fn plik_powloki(u: &Uklad, agent: &str) -> PathBuf {
    let nazwa = format!("{agent}.sh");
    zlacz_wiele(&u.stan, &["powloka", &nazwa])
}

fn dodaj_klucze_profilu(wpis: &mut Map<String, Value>, klucze: Value) -> Result<(), Blad> {
    match klucze {
        Value::Object(mapa) => {
            for (k, v) in mapa {
                wpis.insert(k, v);
            }
            Ok(())
        }
        Value::Array(lista) => {
            for (i, element) in lista.into_iter().enumerate() {
                let para: Vec<Value> = match element {
                    Value::Array(para) => para,
                    Value::String(s) => s.chars().map(|z| Value::String(z.to_string())).collect(),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("'{}' object is not iterable", typ_pythona(&inne)),
                        ));
                    }
                };
                if para.len() != 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "dictionary update sequence element #{i} has length {}; 2 is required",
                            para.len()
                        ),
                    ));
                }
                let mut iter = para.into_iter();
                let klucz = match iter.next().unwrap_or(Value::Null) {
                    Value::String(s) => s,
                    inne => tekst_pythona(&inne),
                };
                let wartosc = iter.next().unwrap_or(Value::Null);
                wpis.insert(klucz, wartosc);
            }
            Ok(())
        }
        Value::String(s) if s.is_empty() => Ok(()),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "dictionary update sequence element #0 has length 1; 2 is required",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

/// Klucze configu profili zależne od instalacji (dla jarvo skrypt install_fleet --ustawienia-profili).
pub fn ustawienia_profili<E: From<Blad>, Z: ZaleznosciProfili<E>>(
    u: &Uklad,
    agenci: &[String],
    z: &mut Z,
) -> Result<Value, E> {
    let mut profile = Map::new();
    if WINDOWS {
        for agent in agenci {
            let mut wpis = Map::new();
            wpis.insert(
                "terminal.shell_init_files".to_owned(),
                Value::Array(vec![Value::String(tekst(&plik_powloki(u, agent)))]),
            );
            profile.insert(agent.clone(), Value::Object(wpis));
        }
    }
    let telefon = z.telefon_klucze_profili(u, agenci)?;
    let telefon_mapa = match telefon {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'items'", typ_pythona(&inne)),
            )));
        }
    };
    for (agent, klucze) in telefon_mapa {
        if !profile.contains_key(&agent) {
            profile.insert(agent.clone(), Value::Object(Map::new()));
        }
        if let Some(Value::Object(wpis)) = profile.get_mut(&agent) {
            dodaj_klucze_profilu(wpis, klucze).map_err(E::from)?;
        }
    }
    let mut wszystkie = match z.klucze_wszystkich()? {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(&inne)),
            )));
        }
    };
    let local = z.local_ai_klucze(u)?;
    let local_mapa = match local {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(&inne)),
            )));
        }
    };
    for (k, v) in local_mapa {
        wszystkie.insert(k, v);
    }
    let mut wynik = Map::new();
    wynik.insert("wersja".to_owned(), Value::Number(1.into()));
    wynik.insert("wszystkie".to_owned(), Value::Object(wszystkie));
    wynik.insert("profile".to_owned(), Value::Object(profile));
    Ok(Value::Object(wynik))
}

/// Windows: pliki powłoki profili i katalogi, na które wskazują (Codex CLI wymaga CODEX_HOME).
pub fn przygotuj_powloki(u: &Uklad, agenci: &[String]) -> Result<(), Blad> {
    if !WINDOWS {
        return Ok(());
    }
    for agent in agenci {
        let home = zlacz_wiele(&u.dane, &["profiles", agent.as_str()]);
        if home.is_dir() {
            let dom = zlacz(&home, "home");
            crate::hermes::przygotuj_powloke(u, agent, &dom)?;
        }
    }
    Ok(())
}

fn git_ze_sciezki(env: &[(String, String)]) -> Option<PathBuf> {
    let path_env = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| OsString::from(v));
    sys::ktory(OsStr::new("git"), path_env.as_deref()).map(PathBuf::from)
}

/// Git w katalogu nakładki, bez pytania o hasło.
fn polecenie_gita(git: &Path, n: &Path, argumenty: &[&str], env: &[(String, String)]) -> (Vec<String>, Command) {
    let mut argv = vec![git.to_string_lossy().into_owned(), "-C".to_owned(), tekst(n)];
    argv.extend(argumenty.iter().map(|a| (*a).to_owned()));
    let mut env_git = env.to_vec();
    ustaw_env(&mut env_git, "GIT_TERMINAL_PROMPT", "0");
    let mut polecenie = Command::new(&argv[0]);
    polecenie
        .args(&argv[1..])
        .env_clear()
        .envs(env_git.iter().map(|(k, v)| (k.as_str(), v.as_str())))
        .stdin(Stdio::null());
    (argv, polecenie)
}

/// Commity nakładki prywatnej, których nie ma w ostatniej budowie floty: (skrót, temat), od najnowszego. Pobiera je
/// (`git fetch`), ale nie zmienia plików; bez sieci porównuje to, co jest na dysku. Pusto także bez gita i bez budowy.
pub(crate) fn zmiany_nakladki(
    u: &Uklad,
    env: &[(String, String)],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<(String, String)>, Blad> {
    let env_mapa: HashMap<String, OsString> = env.iter().map(|(k, v)| (k.clone(), OsString::from(v))).collect();
    let budowa = wczytaj_json(&zlacz(&u.build, "BUILD.json"));
    let (Some(n), Some(git)) = (sciezki::nakladka(u, &env_mapa)?, git_ze_sciezki(env)) else {
        return Ok(Vec::new());
    };
    if budowa.as_object().is_none_or(Map::is_empty) || !n.join(".git").exists() {
        return Ok(Vec::new());
    }
    let mut git = |argumenty: &[&str]| -> Result<Option<String>, Blad> {
        let (_, mut polecenie) = polecenie_gita(&git, &n, argumenty, env);
        let mut przerwij = || przerwanie().map_err(Blad::bez_sciezki);
        let wynik = proces::wynik::<Blad>(
            &mut polecenie,
            limit_czasu(CZAS_PULL),
            false,
            None,
            &mut przerwij,
            &mut proces::spij,
        )?;
        Ok(match wynik {
            Ok(Some(w)) if w.status.success() => Some(sys::py_strip(&proces::tekst(&w.stdout)).to_owned()),
            _ => None,
        })
    };
    git(&["fetch", "--quiet"])?;
    // instalacja robi `pull --ff-only`: zdalna gałąź wchodzi tylko wtedy, gdy jest dalszym ciągiem tej na dysku
    let z_sieci = git(&["merge-base", "--is-ancestor", "HEAD", "@{upstream}"])?.is_some();
    let cel = if z_sieci { "@{upstream}" } else { "HEAD" };
    let zbudowany = budowa["nakladka"]["commit"].as_str().unwrap_or("");
    let Some(nowy) = git(&["rev-parse", cel])?.filter(|c| c != zbudowany) else {
        return Ok(Vec::new());
    };
    let zakres = format!("{zbudowany}..{nowy}");
    let zmiany = match git(&["log", "--format=%h %s", &zakres])? {
        Some(z) if !zbudowany.is_empty() && !z.is_empty() => z,
        // pierwsza budowa z nakładką, cofnięta albo przepisana historia: sam commit, który wejdzie
        _ => git(&["log", "-1", "--format=%h %s", &nowy])?.unwrap_or_default(),
    };
    Ok(linie_pythona(&zmiany)
        .into_iter()
        .filter_map(|l| l.split_once(' '))
        .map(|(sha, temat)| (sha.to_owned(), temat.to_owned()))
        .collect())
}

/// Nakładka prywatna tej instalacji: JARVO_NAKLADKA albo `<root>/nakladka`. Gdy jest repo git, najpierw
/// `git pull --ff-only`, najlepiej jak się da: błąd idzie do logu i nie zatrzymuje instalacji.
pub fn nakladka_floty<E: From<Blad>>(
    u: &Uklad,
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    czas_pull: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<PathBuf>, E> {
    let env_mapa: HashMap<String, OsString> = env.iter().map(|(k, v)| (k.clone(), OsString::from(v))).collect();
    let n = sciezki::nakladka(u, &env_mapa).map_err(E::from)?;
    let Some(n) = n else {
        return Ok(None);
    };
    log(&format!("Nakładka prywatna: {}", tekst(&n)))?;
    if n.join(".git").exists() {
        let Some(git) = git_ze_sciezki(env) else {
            log("  ! bez gita: nakładka bez git pull")?;
            return Ok(Some(n));
        };
        let (argv, mut polecenie) = polecenie_gita(&git, &n, &["pull", "--ff-only", "--quiet"], env);
        let mut przerwanie_blad = || przerwanie().map_err(Blad::bez_sciezki);
        let mut sen = |s: f64| proces::spij::<Blad>(s);
        let wynik = proces::wynik::<Blad>(
            &mut polecenie,
            limit_czasu(czas_pull),
            false,
            None,
            &mut przerwanie_blad,
            &mut sen,
        );
        match wynik {
            Ok(Ok(Some(w))) => {
                let kod = proces::kod(w.status);
                if kod != 0 {
                    let stderr = proces::tekst(&w.stderr);
                    let stdout = proces::tekst(&w.stdout);
                    let wyjscie = if !stderr.is_empty() { stderr } else { stdout };
                    let przyciete = sys::py_strip(&wyjscie);
                    let znaki: Vec<char> = przyciete.chars().collect();
                    let start = znaki.len().saturating_sub(300);
                    let koncowka: String = znaki[start..].iter().collect();
                    log(&format!(
                        "  ! git pull nakładki (kod {kod}): {koncowka}; buduję to, co jest"
                    ))?;
                }
            }
            Ok(Ok(None)) => {
                let czas_tekst = repr_float(czas_pull);
                let komunikat = komunikat_timeout(&argv, &czas_tekst);
                log(&format!("  ! git pull nakładki: {komunikat}; buduję to, co jest"))?;
            }
            Ok(Err(e)) => {
                let sciezka = PathBuf::from(&argv[0]);
                let blad = Blad::systemu(e, &sciezka);
                if blad
                    .zrodlo_systemu()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
                {
                    return Err(E::from(blad));
                }
                log(&format!("  ! git pull nakładki: {blad}; buduję to, co jest"))?;
            }
            Err(blad) => {
                if blad
                    .zrodlo_systemu()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
                {
                    return Err(E::from(blad));
                }
                log(&format!("  ! git pull nakładki: {blad}; buduję to, co jest"))?;
            }
        }
    }
    Ok(Some(n))
}

/// Build profili do `<root>/build` i instalacja floty w `<dane>`. Zwraca podsumowanie jarvo skrypt install_fleet z polem
/// `build`; BladFloty, gdy któryś krok się nie uda.
pub fn zainstaluj_flote<E: From<Blad>, Z: ZaleznosciFloty<E>>(
    u: &Uklad,
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    opcje: &OpcjeFloty,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let app = z.katalog_kodu(u)?;
    let (checkout, python) = z.python_hermesa(u)?;
    for k in [&u.build, &u.cache, &u.stan, &u.dane] {
        fs::create_dir_all(sys::pathlib(k.as_os_str())).map_err(|e| E::from(Blad::systemu(e, k)))?;
    }
    let mut e = _env(u, env, &python);
    let n = z.nakladka_floty(u, &e, log, przerwanie)?;
    if let Some(n) = n {
        ustaw_env(&mut e, NAKLADKA_ENV, &n);
    }
    let jd = jarvo_dane(u);
    let agenci_dir = zlacz(&jd, "agenci");
    if zlacz(&agenci_dir, "fleet.yaml").is_file() {
        ustaw_env(&mut e, AGENCI_ENV, &tekst(&agenci_dir));
    }
    let py_floty = z.python_floty(u, &python)?;
    if let Some(blad) = z.brak_kodu(&app)? {
        return Err(E::from(Blad::komunikat(Rodzaj::Flota, blad)));
    }
    let pierwsza = match opcje.pierwsza {
        Some(p) => p,
        None => z.pierwsza_instalacja(u)?,
    };
    // Przy aktualizacji bez profilu nie zgadujemy języka z otoczenia usługi.
    let en = pierwsza && crate::ekran::Jezyk::procesu() == crate::ekran::Jezyk::En;
    ustaw_env(&mut e, "JARVO_PIERWSZY_JEZYK", if en { "en" } else { "pl" });
    log(&format!("Build floty: {}", tekst(&u.build)))?;
    let wybor_mozgu = || fs::read(zlacz_wiele(&jd, &WYBOR_MOZGU)).ok();
    let mozg_budowy = wybor_mozgu();
    let mut argv = argv_buildu(u, &app, &checkout, &py_floty)?;
    for zrodlo in &opcje.bez_zrodel {
        argv.push(OPCJA_BEZ_ZRODLA.to_owned());
        argv.push(zrodlo.clone());
    }
    let start = Instant::now();
    let czas_buildu_limit = z.czas_buildu();
    let (kod_buildu, ogon) = z.wykonaj_build(&app, &argv, &e, log, czas_buildu_limit, przerwanie)?;
    let czas_buildu = zaokraglij(start.elapsed().as_secs_f64(), 1);
    if kod_buildu != 0 || !zlacz(&u.build, "BUILD.json").is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "build floty nie przeszedł (kod {kod_buildu}):\n{}",
                ostatnie_linie(&ogon)
            ),
        )));
    }
    log(&format!(
        "Instalacja floty{}",
        if pierwsza { " (pierwsza)" } else { "" }
    ))?;
    let podsumowanie = zlacz(&u.stan, "flota.json");
    match fs::remove_file(&podsumowanie) {
        Ok(()) => {}
        Err(blad) if blad.kind() == io::ErrorKind::NotFound => {}
        Err(blad) => return Err(E::from(Blad::systemu(blad, &podsumowanie))),
    }
    let agenci = z.agenci_buildu(u)?;
    let ustawienia = zlacz(&u.stan, USTAWIENIA_PROFILI);
    let wartosc_ustawien = z.ustawienia_profili(u, &agenci)?;
    let tresc = format!("{}\n", dumps(&wartosc_ustawien, false, true, Some(2)));
    let obecna = if ustawienia.is_file() {
        Some(przenosne::czytaj_tekst(&ustawienia, Kodowanie::Utf8, 10).map_err(E::from)?)
    } else {
        None
    };
    if obecna.as_deref() != Some(tresc.as_str()) {
        przenosne::zapisz_atomowo(&ustawienia, tresc.as_bytes(), None, 20).map_err(E::from)?;
    }
    let start_instalacji = Instant::now();
    let argv_instalacji = z.argv_instalacji(u, &app, &python, pierwsza, opcje.wznow_rutyny, Some(&ustawienia))?;
    let czas_instalacji_limit = z.czas_instalacji();
    let (kod_instalacji, ogon_instalacji) =
        z.wykonaj_instalacje(&app, &argv_instalacji, &e, log, czas_instalacji_limit, przerwanie)?;
    let wynik = wczytaj_json(&podsumowanie);
    let pusty = match &wynik {
        Value::Object(mapa) => mapa.is_empty(),
        _ => true,
    };
    if kod_instalacji != 0 || pusty {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "instalacja floty nie przeszła (kod {kod_instalacji}):\n{}",
                ostatnie_linie(&ogon_instalacji)
            ),
        )));
    }
    let agenci_wynik = match wynik.get("agenci") {
        Some(v) if prawdziwa(v) => match lista_tekstow_json(v) {
            Some(lista) => lista,
            None => {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(v)),
                )));
            }
        },
        _ => agenci.clone(),
    };
    // Profile są z budowy sprzed zmiany mózgu: delegację, wiedzę i zapas z nowego wyboru zakłada dopiero następna.
    if wybor_mozgu() != mozg_budowy {
        crate::agenci::zlec_przebudowe(&jd).map_err(E::from)?;
        log("  mózg zmienił się w trakcie wdrożenia: flota przebuduje się jeszcze raz")?;
    }
    z.przygotuj_powloki(u, &agenci_wynik)?;
    let lekki = z.lekki_profil_zapewnij(u)?;
    let lekki_mapa = match &lekki {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )));
        }
    };
    let zmieniony = lekki_mapa.get("zmieniony").is_some_and(prawdziwa);
    if zmieniony {
        let profil = match lekki_mapa.get("profil") {
            Some(v) => tekst_pythona(v),
            None => {
                return Err(E::from(Blad::komunikat(Rodzaj::BrakKlucza, "profil")));
            }
        };
        log(&format!("  + profil lekki: {profil}"))?;
    }
    let tokeny = z.wartosci_tokenow(u, &app, &py_floty)?;
    let mut mapa_buildu = Map::new();
    mapa_buildu.insert("katalog".to_owned(), Value::String(as_posix(&u.build)));
    let opcje_tokenow = OPCJE_BUILDU
        .iter()
        .map(|(token, opcja)| ((*token).to_owned(), Value::String((*opcja).to_owned())))
        .collect();
    mapa_buildu.insert("opcje".to_owned(), Value::Object(opcje_tokenow));
    mapa_buildu.insert("bez_opcji".to_owned(), Value::Array(Vec::new()));
    mapa_buildu.insert("czas_s".to_owned(), liczba_f64(czas_buildu));
    mapa_buildu.insert("tokeny".to_owned(), tokeny);
    let Value::Object(mut wynik_mapa) = wynik else {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "podsumowanie floty: oczekiwano słownika",
        )));
    };
    wynik_mapa.insert("build".to_owned(), Value::Object(mapa_buildu));
    wynik_mapa.insert(
        "czas_instalacji_s".to_owned(),
        liczba_f64(zaokraglij(start_instalacji.elapsed().as_secs_f64(), 1)),
    );
    wynik_mapa.insert("pierwsza".to_owned(), Value::Bool(pierwsza));
    Ok(Value::Object(wynik_mapa))
}

/// Nazwy usług nadzorcy do restartu po instalacji floty (kolejność startu nadzorcy: brama, potem panel).
pub fn uslugi_do_restartu(wynik: &Value) -> Vec<String> {
    let mapa = match wynik {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    };
    let mut lista = Vec::new();
    for (nazwa, pole) in [("brama", "restart_bramy"), ("panel", "restart_panelu")] {
        if mapa.and_then(|m| m.get(pole)).is_some_and(prawdziwa) {
            lista.push(nazwa.to_owned());
        }
    }
    lista
}

/// Po restarcie panelu: zapis odcisku wtyczek, z którymi wstał (`<dane>/plugins/.odcisk-panelu`). True = zapisano;
/// pusty odcisk niczego nie zapisuje.
pub fn potwierdz_restart_panelu(u: &Uklad, odcisk: &str) -> Result<bool, Blad> {
    let odcisk = sys::py_strip(odcisk);
    if !waliduj_odcisk(odcisk) {
        return Ok(false);
    }
    let cel = zlacz_wiele(&u.dane, &["plugins", ZNACZNIK_PANELU]);
    match przenosne::czytaj_tekst(&cel, Kodowanie::Utf8, 10) {
        Ok(obecny) => {
            if sys::py_strip(&obecny) == odcisk {
                return Ok(false);
            }
        }
        Err(Blad::System { .. }) => {}
        Err(blad) => return Err(blad),
    }
    let tresc = format!("{odcisk}\n");
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 20)?;
    Ok(true)
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::path::Path;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn uklad(t: &Katalog, nazwa: &str) -> Uklad {
        let root = t.sciezka().join(nazwa);
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    fn pisz(p: &Path, tresc: &str) {
        if let Some(r) = p.parent() {
            fs::create_dir_all(r).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    fn pary(env: &[(&str, &str)]) -> Vec<(String, String)> {
        env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    /// Wartość po opcji w argumentach.
    fn po_opcji(argv: &[String], opcja: &str) -> String {
        argv[argv.iter().position(|x| x == opcja).unwrap() + 1].clone()
    }

    struct ProfiliTest {
        telefon: Value,
        local: Value,
    }

    impl ZaleznosciProfili<Blad> for ProfiliTest {
        fn klucze_wszystkich(&mut self) -> Result<Value, Blad> {
            Ok(klucze_wszystkich())
        }

        fn telefon_klucze_profili(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<Value, Blad> {
            Ok(self.telefon.clone())
        }

        fn local_ai_klucze(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.local.clone())
        }
    }

    /// Build i instalacja zapisują to, co dostały, i zostawiają pliki, które czyta `zainstaluj_flote`.
    struct FlotyTest {
        app: PathBuf,
        lekki: Value,
        kod_buildu: i32,
        argv_buildu: Vec<String>,
        env_buildu: Vec<(String, String)>,
    }

    impl FlotyTest {
        fn nowe(app: &Path, zmieniony: bool) -> Self {
            Self {
                app: app.to_path_buf(),
                lekki: json!({"zmieniony": zmieniony, "profil": "jarvo-lekki"}),
                kod_buildu: 0,
                argv_buildu: Vec::new(),
                env_buildu: Vec::new(),
            }
        }
    }

    impl ZaleznosciFloty<Blad> for FlotyTest {
        fn katalog_kodu(&mut self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.app.clone())
        }

        fn brak_kodu(&mut self, _app: &Path) -> Result<Option<String>, Blad> {
            Ok(None)
        }

        fn wykonaj_build(
            &mut self,
            _app: &Path,
            argv: &[String],
            env: &[(String, String)],
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _czas: f64,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(i32, Vec<String>), Blad> {
            self.argv_buildu = argv.to_vec();
            self.env_buildu = env.to_vec();
            pisz(
                &Path::new(&po_opcji(argv, "--out")).join("BUILD.json"),
                r#"{"agents":[{"agent":"jarvo"}]}"#,
            );
            log("    Build gotowy")?;
            Ok((self.kod_buildu, vec!["Build gotowy".to_owned()]))
        }

        fn wykonaj_instalacje(
            &mut self,
            _app: &Path,
            argv: &[String],
            _env: &[(String, String)],
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _czas: f64,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(i32, Vec<String>), Blad> {
            pisz(
                Path::new(&po_opcji(argv, "--podsumowanie")),
                r#"{"agenci":["jarvo"],"restart_bramy":true,"restart_panelu":false,"odcisk_panelu":"0123456789abcdef"}"#,
            );
            log("  ▶ Katalogi floty")?;
            Ok((0, Vec::new()))
        }

        fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
            python_hermesa(u)
        }

        fn python_floty(&mut self, u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
            python_floty(u, hermes_py)
        }

        fn pierwsza_instalacja(&mut self, u: &Uklad) -> Result<bool, Blad> {
            Ok(pierwsza_instalacja(u))
        }

        fn agenci_buildu(&mut self, u: &Uklad) -> Result<Vec<String>, Blad> {
            agenci_buildu(u)
        }

        fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
            let mut z = ProfiliTest {
                telefon: Value::Object(Map::new()),
                local: Value::Object(Map::new()),
            };
            ustawienia_profili(u, agenci, &mut z)
        }

        fn argv_instalacji(
            &mut self,
            u: &Uklad,
            app: &Path,
            python: &Path,
            pierwsza: bool,
            wznow_rutyny: bool,
            ustawienia: Option<&Path>,
        ) -> Result<Vec<String>, Blad> {
            Ok(argv_instalacji(u, app, python, pierwsza, wznow_rutyny, ustawienia))
        }

        fn przygotuj_powloki(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<(), Blad> {
            Ok(())
        }

        fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, Blad> {
            let pary = wartosci_tokenow(u, app, py)?;
            let mut mapa = Map::new();
            for (k, v) in pary {
                mapa.insert(k, Value::String(v));
            }
            Ok(Value::Object(mapa))
        }

        fn lekki_profil_zapewnij(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.lekki.clone())
        }

        fn nakladka_floty(
            &mut self,
            u: &Uklad,
            env: &[(String, String)],
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Option<String>, Blad> {
            Ok(nakladka_floty(u, env, log, CZAS_PULL, przerwanie)?.map(|p| tekst(&p)))
        }
    }

    #[test]
    fn klucze_wszystkich_i_modele_z_obrazem() {
        let k = klucze_wszystkich();
        assert_eq!(k["updates.check"], json!(false));
        assert_eq!(k["compression.model_thresholds.deepseek"], json!(0.7));
        assert_eq!(k["compression.threshold_tokens"], json!(700000));
        assert_eq!(k["compression.idle_compact_after_seconds"], json!(0));
        assert_eq!(k["compression.proactive_prune_tokens"], json!(0));
        assert_eq!(k["auxiliary.vision.timeout"], json!(45));
        assert_eq!(k["auxiliary.vision.reasoning_effort"], json!("low"));
        assert_eq!(k["tools.tool_search.enabled"], json!("off"));
        assert_eq!(k["approvals.timeout"], json!(86400));
        let modele = &k["providers.commandcode.models"];
        assert_eq!(modele["deepseek/deepseek-v4.1-flash"], json!({"supports_vision": true}));
        assert_eq!(modele["deepseek/deepseek-v4-flash"], json!({"supports_vision": true}));
        assert_eq!(modele["moonshotai/Kimi-K2.6"], json!({"supports_vision": true}));
        assert_eq!(modele["deepseek/deepseek-v4-pro"], json!({"supports_vision": false}));
        let klucze: Vec<&str> = k.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "updates.check",
                "compression.model_thresholds.deepseek",
                "compression.threshold_tokens",
                "compression.idle_compact_after_seconds",
                "compression.proactive_prune_tokens",
                "providers.commandcode.models",
                "auxiliary.vision.timeout",
                "auxiliary.vision.reasoning_effort",
                "tools.tool_search.enabled",
                "approvals.timeout",
            ]
        );
    }

    #[test]
    fn env_bez_obcych_i_z_nadpisaniami() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let env = pary(&[
            ("PYTHONPATH", "obcy"),
            ("pythonpath", "obcy2"),
            ("HERMES_YOLO_MODE", "1"),
            ("Inne", "zostaje"),
            ("HERMES_HOME", "zly"),
            ("PATH", "/bin"),
        ]);
        let python = u.program.join(if WINDOWS { "python.exe" } else { "python3" });
        let wynik = _env(&u, &env, &python);
        let mapa: HashMap<String, String> = wynik.iter().cloned().collect();
        assert_eq!(mapa.get("Inne").map(String::as_str), Some("zostaje"));
        assert_eq!(mapa.get("PATH").map(String::as_str), Some("/bin"));
        assert!(!mapa.contains_key("PYTHONPATH"));
        assert!(!mapa.contains_key("pythonpath"));
        assert!(!mapa.contains_key("HERMES_YOLO_MODE"));
        assert_eq!(
            mapa.get("HERMES_HOME").map(String::as_str),
            Some(tekst(&sys::pathlib(u.dane.as_os_str())).as_str())
        );
        assert_eq!(
            mapa.get("JARVO_HERMES_PYTHON").map(String::as_str),
            Some(tekst(&python).as_str())
        );
        assert_eq!(
            mapa.get("HERMES_INSTALL_STATE_DIR").map(String::as_str),
            Some(tekst(&srodowisko::stan_pm(&u)).as_str())
        );
        assert_eq!(mapa.get("PYTHONUTF8").map(String::as_str), Some("1"));
        assert_eq!(mapa.get("PYTHONIOENCODING").map(String::as_str), Some("utf-8"));
        assert_eq!(mapa.get("NO_COLOR").map(String::as_str), Some("1"));
        let hermes_home: Vec<&String> = wynik
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("HERMES_HOME"))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(hermes_home.len(), 1);
        let ostatnie: Vec<&str> = wynik.iter().rev().take(6).map(|(k, _)| k.as_str()).rev().collect();
        assert_eq!(
            ostatnie,
            [
                "HERMES_HOME",
                "JARVO_HERMES_PYTHON",
                "HERMES_INSTALL_STATE_DIR",
                "PYTHONUTF8",
                "PYTHONIOENCODING",
                "NO_COLOR",
            ]
        );
    }

    #[test]
    fn python_hermesa_i_braki() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let blad = python_hermesa(&u).unwrap_err();
        let tekst_bledu = blad.to_string();
        assert!(tekst_bledu.contains("Nie ma zainstalowanego Hermesa"));
        assert!(tekst_bledu.contains("current.json") && tekst_bledu.contains("jarvo instaluj"));
        let checkout = t.sciezka().join("hermes");
        pisz(&u.program.join("current.json"), &json!({"hermes": 5}).to_string());
        let blad = python_hermesa(&u).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'int'")
        ));
        pisz(
            &u.program.join("current.json"),
            &json!({"hermes": checkout.to_string_lossy()}).to_string(),
        );
        let blad = python_hermesa(&u).unwrap_err();
        assert!(blad.to_string().contains("Brak Pythona Hermesa"));
        let python = srodowisko::hermes_python(&checkout);
        pisz(&python, "atrapa");
        let (zwrot_checkout, zwrot_python) = python_hermesa(&u).unwrap();
        assert_eq!(zwrot_checkout, checkout);
        assert_eq!(zwrot_python, python);
    }

    #[test]
    fn python_floty_i_kod_floty_ze_stalymi_sciezkami() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let hermes_py = t.sciezka().join("hermes-python");
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), hermes_py);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": 5}}).to_string(),
        );
        let blad = python_floty(&u, &hermes_py).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'int'")
        ));
        let venv = u.program.join("venvs").join("narzedzia-aaaaaaaaaaaa");
        let python = if WINDOWS {
            venv.join("Scripts").join("python.exe")
        } else {
            venv.join("bin").join("python")
        };
        pisz(&python, "atrapa");
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), python);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": t.sciezka().join("nie-ma").to_string_lossy()}}).to_string(),
        );
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), hermes_py);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        let link = u.program.join("venvs").join("narzedzia");
        przenosne::ustaw_dowiazanie(&link, &venv).unwrap();
        let rel = if WINDOWS {
            link.join("Scripts").join("python.exe")
        } else {
            link.join("bin").join("python")
        };
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), rel);
        let app = t.sciezka().join("app");
        fs::create_dir_all(&app).unwrap();
        assert_eq!(kod_floty(&u, &app).unwrap(), app);
        let kod_link = u.program.join("app").join("current");
        przenosne_ustaw(&kod_link, &app);
        assert_eq!(kod_floty(&u, &app).unwrap(), kod_link);
    }

    fn przenosne_ustaw(link: &Path, cel: &Path) {
        if let Some(r) = link.parent() {
            fs::create_dir_all(r).unwrap();
        }
        przenosne::ustaw_dowiazanie(link, cel).unwrap();
    }

    #[test]
    fn wartosci_tokenow_i_cudzyslow_py() {
        let t = Katalog::nowy();
        let u = uklad(&t, "Jarvo Ż");
        let app = sys::pathlib(t.sciezka().join("app").as_os_str());
        let py_zwykle = t.sciezka().join("py").join("python3");
        let pary = wartosci_tokenow(&u, &app, &py_zwykle).unwrap();
        let mapa: HashMap<String, String> = pary.iter().cloned().collect();
        assert!(mapa.values().all(|v| !v.contains('\\')));
        assert_eq!(
            mapa.get("DATA_DIR").map(String::as_str),
            Some(as_posix(&u.dane).as_str())
        );
        assert_eq!(
            mapa.get("JARVO_DIR").map(String::as_str),
            Some(as_posix(&jarvo_dane(&u)).as_str())
        );
        assert!(mapa["INBOX_DIR"].ends_with("/dane/jarvo/inbox"));
        assert!(mapa["BIN_DIR"].ends_with("/program/bin-floty"));
        assert!(mapa["TOOLS_DIR"].ends_with("/program/narzedzia-floty"));
        assert_eq!(
            mapa.get("BUILD_DIR").map(String::as_str),
            Some(as_posix(&u.build).as_str())
        );
        assert_eq!(mapa.get("PY").map(String::as_str), Some(as_posix(&py_zwykle).as_str()));
        let py_polski = t.sciezka().join("Michał Żółć").join("python.exe");
        let pary2 = wartosci_tokenow(&u, &app, &py_polski).unwrap();
        let mapa2: HashMap<String, String> = pary2.iter().cloned().collect();
        assert_eq!(
            mapa2.get("PY").map(String::as_str),
            Some(format!("\"{}\"", as_posix(&py_polski)).as_str())
        );
        let klucze: Vec<&str> = pary.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            klucze,
            [
                "DATA_DIR",
                "JARVO_DIR",
                "KNOWLEDGE_DIR",
                "MISSIONS_DIR",
                "WORKSPACES_DIR",
                "INBOX_DIR",
                "REPO_DIR",
                "BUILD_DIR",
                "TOOLS_DIR",
                "BIN_DIR",
                "PY",
            ]
        );
    }

    #[test]
    fn argv_buildu_wszystkie_opcje() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = sys::pathlib(t.sciezka().join("app").as_os_str());
        let checkout = t.sciezka().join("hermes");
        let py_floty = t.sciezka().join("py-floty");
        let konfig = jarvo_dane(&u).join("konfig").join("jarvo.env");
        let wspolne = |env: Vec<String>| {
            let mut lista = vec![
                "--hermes-src".to_owned(),
                tekst(&checkout),
                "--out".to_owned(),
                tekst(&u.build),
                "--cache".to_owned(),
                tekst(&u.cache.join("build")),
                "--runtime-build-dir".to_owned(),
                as_posix(&u.build),
                "--wybor-modelu".to_owned(),
                tekst(&jarvo_dane(&u).join("state").join("dostawca-modeli.json")),
            ];
            lista.extend(env);
            lista.extend([
                "--uklad".to_owned(),
                "natywny".to_owned(),
                "--system".to_owned(),
                system().to_owned(),
                "--dane".to_owned(),
                as_posix(&u.dane),
                "--repo-dir".to_owned(),
                as_posix(&app),
                "--tools-dir".to_owned(),
                as_posix(&u.program.join("narzedzia-floty")),
                "--bin-dir".to_owned(),
                as_posix(&u.program.join("bin-floty")),
                "--py".to_owned(),
                as_posix(&py_floty),
            ]);
            lista
        };
        assert_eq!(
            argv_buildu(&u, &app, &checkout, &py_floty).unwrap(),
            wspolne(Vec::new())
        );
        pisz(&konfig, "TELEGRAM_OWNER_ID=1\n");
        assert_eq!(
            argv_buildu(&u, &app, &checkout, &py_floty).unwrap(),
            wspolne(vec!["--env-file".to_owned(), tekst(&konfig)])
        );
    }

    #[test]
    fn tokeny_i_argv_przez_stale_sciezki() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app").join("aaaaaaaaaaaa");
        fs::create_dir_all(&app).unwrap();
        let venv = u.program.join("venvs").join("narzedzia-aaaaaaaaaaaa");
        let python = if WINDOWS {
            venv.join("Scripts").join("python.exe")
        } else {
            venv.join("bin").join("python")
        };
        pisz(&python, "atrapa");
        let link_kodu = u.program.join("app").join("current");
        let link_venv = u.program.join("venvs").join("narzedzia");
        przenosne_ustaw(&link_kodu, &app);
        przenosne_ustaw(&link_venv, &venv);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        let hermes_py = t.sciezka().join("hermes-python");
        let py = python_floty(&u, &hermes_py).unwrap();
        assert_eq!(
            py,
            if WINDOWS {
                link_venv.join("Scripts").join("python.exe")
            } else {
                link_venv.join("bin").join("python")
            }
        );
        let tokeny = wartosci_tokenow(&u, &app, &py).unwrap();
        let mapa: HashMap<String, String> = tokeny.iter().cloned().collect();
        assert_eq!(
            mapa.get("REPO_DIR").map(String::as_str),
            Some(as_posix(&link_kodu).as_str())
        );
        assert_eq!(mapa.get("PY").map(String::as_str), Some(as_posix(&py).as_str()));
        let argv = argv_buildu(&u, &app, t.sciezka(), &py).unwrap();
        assert_eq!(po_opcji(&argv, "--repo-dir"), as_posix(&link_kodu));
        assert_eq!(po_opcji(&argv, "--py"), as_posix(&py));
        assert!(tokeny.iter().all(|(_, v)| !v.contains("aaaaaaaaaaaa")));
        assert!(argv.iter().all(|x| !x.contains("aaaaaaaaaaaa")));
    }

    #[test]
    fn argv_instalacji_sekrety_i_opcje() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app");
        let python = t.sciezka().join("python");
        let ustawienia = u.stan.join("x.json");
        let argv = argv_instalacji(&u, &app, &python, false, false, None);
        let wartosc = |opcja: &str| po_opcji(&argv, opcja);
        assert_eq!(wartosc("--dane"), tekst(&u.dane));
        assert_eq!(wartosc("--build"), tekst(&u.build));
        assert_eq!(wartosc("--repo"), tekst(&app));
        assert_eq!(wartosc("--narzedzia"), tekst(&u.program.join("narzedzia-floty")));
        assert_eq!(wartosc("--hermes-python"), tekst(&python));
        assert_eq!(wartosc("--podsumowanie"), tekst(&u.stan.join("flota.json")));
        assert!(argv.contains(&"--bez-sekretow".to_owned()));
        assert!(!argv.contains(&"--first-run".to_owned()));
        assert!(!argv.contains(&"--resume-cron".to_owned()));
        assert!(!argv.contains(&"--ustawienia-profili".to_owned()));
        let argv2 = argv_instalacji(&u, &app, &python, true, true, Some(&ustawienia));
        assert!(argv2.contains(&"--first-run".to_owned()));
        assert!(argv2.contains(&"--resume-cron".to_owned()));
        assert_eq!(
            argv2[argv2.iter().position(|x| x == "--ustawienia-profili").unwrap() + 1],
            tekst(&ustawienia)
        );
        let konfig = jarvo_dane(&u).join("konfig");
        pisz(&konfig.join("host.env"), "X=1\n");
        let argv3 = argv_instalacji(&u, &app, &python, false, false, None);
        assert_eq!(
            argv3[argv3.iter().position(|x| x == "--sekrety").unwrap() + 1],
            tekst(&konfig)
        );
        assert!(!argv3.contains(&"--bez-sekretow".to_owned()));
    }

    #[test]
    fn pierwsza_instalacja_i_agenci_buildu() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert!(pierwsza_instalacja(&u));
        pisz(
            &u.dane.join("profiles").join(ORKIESTRATOR).join("distribution.yaml"),
            "name: jarvo\n",
        );
        assert!(!pierwsza_instalacja(&u));
        assert!(agenci_buildu(&u).unwrap().is_empty());
        pisz(&u.build.join("BUILD.json"), "zly json");
        assert!(agenci_buildu(&u).unwrap().is_empty());
        pisz(
            &u.build.join("BUILD.json"),
            &json!({"agents": [{"agent": "jarvo"}, {"agent": "jarvo-web"}, {"brak": "x"}, "zly", {"agent": ""}, {"agent": 5}]})
                .to_string(),
        );
        assert_eq!(agenci_buildu(&u).unwrap(), ["jarvo", "jarvo-web", "5"]);
        pisz(&u.build.join("BUILD.json"), &json!({"agents": 5}).to_string());
        let blad = agenci_buildu(&u).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst == "'int' object is not iterable"
        ));
    }

    #[test]
    fn plik_powloki_i_ustawienia_profili() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert_eq!(plik_powloki(&u, "jarvo"), u.stan.join("powloka").join("jarvo.sh"));
        let agenci = vec!["jarvo".to_owned()];
        let mut z = ProfiliTest {
            telefon: Value::Object(Map::new()),
            local: Value::Object(Map::new()),
        };
        let ust = ustawienia_profili(&u, &agenci, &mut z).unwrap();
        assert_eq!(ust["wersja"], json!(1));
        assert_eq!(ust["wszystkie"], klucze_wszystkich());
        if WINDOWS {
            assert_eq!(
                ust["profile"]["jarvo"]["terminal.shell_init_files"],
                json!([tekst(&plik_powloki(&u, "jarvo"))])
            );
        } else {
            assert_eq!(ust["profile"], json!({}));
        }
        let mut z2 = ProfiliTest {
            telefon: json!({"jarvo": {"mcp_servers.phone": {"enabled": true}}}),
            local: json!({"providers.local-ai": {"enabled": false}}),
        };
        let ust2 = ustawienia_profili(&u, &agenci, &mut z2).unwrap();
        assert_eq!(ust2["wszystkie"]["providers.local-ai"], json!({"enabled": false}));
        assert_eq!(ust2["profile"]["jarvo"]["mcp_servers.phone"], json!({"enabled": true}));
        if WINDOWS {
            assert!(ust2["profile"]["jarvo"]["terminal.shell_init_files"].is_array());
        }
        let klucze: Vec<&str> = ust2["wszystkie"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(klucze.last().copied(), Some("providers.local-ai"));
    }

    #[test]
    fn przygotuj_powloki_na_systemie() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let dom = u.dane.join("profiles").join("jarvo").join("home");
        fs::create_dir_all(&dom).unwrap();
        let agenci = vec!["jarvo".to_owned(), "brak".to_owned()];
        przygotuj_powloki(&u, &agenci).unwrap();
        let plik = plik_powloki(&u, "jarvo");
        if WINDOWS {
            assert!(plik.is_file());
        } else {
            assert!(!plik.exists());
        }
    }

    #[test]
    fn nakladka_floty_bez_nakladki_i_bez_gita() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &pary(&[]), &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), None);
        assert!(logi.is_empty());
        let inna = t.sciezka().join("inna-nakladka");
        let inna_tekst = inna.to_string_lossy().into_owned();
        let env = pary(&[("JARVO_NAKLADKA", inna_tekst.as_str())]);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &env, &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), Some(sys::pathlib(inna.as_os_str())));
        assert_eq!(
            logi,
            [format!("Nakładka prywatna: {}", tekst(&sys::pathlib(inna.as_os_str())))]
        );
        let nakladka = u.nakladka_domyslna();
        fs::create_dir_all(nakladka.join(".git")).unwrap();
        let env = pary(&[("PATH", "")]);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &env, &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), Some(sys::pathlib(nakladka.as_os_str())));
        assert_eq!(logi[1], "  ! bez gita: nakładka bez git pull");
    }

    #[test]
    fn zmiany_nakladki_od_ostatniej_budowy() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let sciezka = std::env::var("PATH").unwrap_or_default();
        let dom = tekst(t.sciezka());
        let env = pary(&[
            ("PATH", sciezka.as_str()),
            ("HOME", dom.as_str()),
            ("GIT_CONFIG_NOSYSTEM", "1"),
        ]);
        let zmiany = || {
            let lista = zmiany_nakladki(&u, &env, &mut || Ok(())).unwrap();
            lista.into_iter().map(|(_, temat)| temat).collect::<Vec<_>>()
        };
        let n = u.nakladka_domyslna();
        let zdalne = t.sciezka().join("zdalne");
        fs::create_dir_all(&zdalne).unwrap();
        fs::create_dir_all(n.parent().unwrap()).unwrap();
        let git = |katalog: &Path, argumenty: &[&str]| {
            let w = Command::new("git")
                .args(["-c", "user.name=t", "-c", "user.email=t@t", "-C"])
                .arg(katalog)
                .args(argumenty)
                .env("GIT_CONFIG_NOSYSTEM", "1")
                .output()
                .unwrap();
            assert!(w.status.success(), "{argumenty:?}: {}", proces::tekst(&w.stderr));
            sys::py_strip(&proces::tekst(&w.stdout)).to_owned()
        };
        git(&zdalne, &["init", "-q"]);
        git(&zdalne, &["commit", "-q", "--allow-empty", "-m", "Pierwszy agent"]);
        git(t.sciezka(), &["clone", "-q", &tekst(&zdalne), &tekst(&n)]);
        let budowa = |commit: &str| {
            pisz(
                &u.build.join("BUILD.json"),
                &json!({"nakladka": {"sciezka": tekst(&n), "commit": commit}}).to_string(),
            );
        };
        // bez budowy nie ma czego porównać
        assert!(zmiany().is_empty());
        budowa("");
        assert_eq!(zmiany(), ["Pierwszy agent"]);
        budowa(&git(&n, &["rev-parse", "HEAD"]));
        assert!(zmiany().is_empty());

        // nowe commity na serwerze: widać je, a pliki nakładki zostają do instalacji
        git(&zdalne, &["commit", "-q", "--allow-empty", "-m", "Nowy cennik"]);
        git(&zdalne, &["commit", "-q", "--allow-empty", "-m", "Nowy dostawca"]);
        let na_dysku = git(&n, &["rev-parse", "HEAD"]);
        assert_eq!(zmiany(), ["Nowy dostawca", "Nowy cennik"]);
        assert_eq!(git(&n, &["rev-parse", "HEAD"]), na_dysku);

        // nakładka na dysku już nowsza niż budowa, a serwera nie ma
        git(&n, &["pull", "-q", "--ff-only"]);
        fs::rename(&zdalne, t.sciezka().join("znikly")).unwrap();
        assert_eq!(zmiany(), ["Nowy dostawca", "Nowy cennik"]);
    }

    #[test]
    fn potwierdz_restart_panelu_i_uslugi() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert!(potwierdz_restart_panelu(&u, "0123456789abcdef").unwrap());
        let cel = u.dane.join("plugins").join(ZNACZNIK_PANELU);
        assert_eq!(fs::read_to_string(&cel).unwrap(), "0123456789abcdef\n");
        assert!(!potwierdz_restart_panelu(&u, "0123456789abcdef").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "../../x").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "0123456789ABCDEF").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "0123456789abcde").unwrap());
        assert_eq!(
            uslugi_do_restartu(&json!({"restart_bramy": true, "restart_panelu": true})),
            ["brama", "panel"]
        );
        assert!(uslugi_do_restartu(&json!({})).is_empty());
        assert_eq!(
            uslugi_do_restartu(&json!({"restart_bramy": 1, "restart_panelu": 0})),
            ["brama"]
        );
        assert!(uslugi_do_restartu(&json!([])).is_empty());
    }

    /// Instalacja z Hermesem w `current.json`: układ i katalog kodu.
    fn z_hermesem(t: &Katalog) -> (Uklad, PathBuf) {
        let u = uklad(t, "j");
        let checkout = t.sciezka().join("hermes");
        pisz(&srodowisko::hermes_python(&checkout), "atrapa");
        pisz(
            &u.program.join("current.json"),
            &json!({"hermes": checkout.to_string_lossy()}).to_string(),
        );
        (u, t.sciezka().join("app"))
    }

    #[test]
    fn zainstaluj_flote_build_i_instalacja() {
        let t = Katalog::nowy();
        let (u, app) = z_hermesem(&t);
        let env = pary(&[
            ("PYTHONPATH", "obcy"),
            ("HERMES_YOLO_MODE", "1"),
            ("HERMES_HOME", "zly"),
            ("PATH", ""),
        ]);
        let mut z = FlotyTest::nowe(&app, false);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let opcje = OpcjeFloty::default();
        let wynik = zainstaluj_flote::<Blad, _>(&u, &env, &mut log, &opcje, &mut z, &mut || Ok(())).unwrap();
        assert_eq!(wynik["agenci"], json!(["jarvo"]));
        assert_eq!(wynik["pierwsza"], json!(true));
        assert_eq!(wynik["restart_bramy"], json!(true));
        let build = &wynik["build"];
        assert_eq!(build["katalog"], json!(as_posix(&u.build)));
        assert_eq!(
            build["opcje"],
            json!({
                "DATA_DIR": "--dane",
                "REPO_DIR": "--repo-dir",
                "TOOLS_DIR": "--tools-dir",
                "BIN_DIR": "--bin-dir",
                "PY": "--py",
            })
        );
        assert_eq!(build["bez_opcji"], json!([]));
        assert_eq!(
            build["tokeny"]["KNOWLEDGE_DIR"],
            json!(as_posix(&jarvo_dane(&u).join("knowledge")))
        );
        let python = srodowisko::hermes_python(&t.sciezka().join("hermes"));
        assert_eq!(po_opcji(&z.argv_buildu, "--py"), as_posix(&python));
        assert!(!z.argv_buildu.contains(&OPCJA_BEZ_ZRODLA.to_owned()));
        let env_buildu: HashMap<String, String> = z.env_buildu.into_iter().collect();
        assert_eq!(env_buildu["HERMES_HOME"], tekst(&sys::pathlib(u.dane.as_os_str())));
        assert_eq!(env_buildu["PYTHONUTF8"], "1");
        assert!(!env_buildu.contains_key("PYTHONPATH"));
        for linia in [
            format!("Build floty: {}", tekst(&u.build)),
            "    Build gotowy".to_owned(),
            "Instalacja floty (pierwsza)".to_owned(),
            "  ▶ Katalogi floty".to_owned(),
        ] {
            assert!(logi.contains(&linia), "{linia}: {logi:?}");
        }
        let ust: Value = serde_json::from_slice(&fs::read(u.stan.join(USTAWIENIA_PROFILI)).unwrap()).unwrap();
        assert_eq!(ust["wersja"], json!(1));
        assert_eq!(ust["wszystkie"], klucze_wszystkich());

        let opcje = OpcjeFloty {
            pierwsza: Some(false),
            wznow_rutyny: true,
            bez_zrodel: vec!["hyperframes".to_owned(), "claude-seo".to_owned()],
        };
        let mut z = FlotyTest::nowe(&app, true);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = zainstaluj_flote::<Blad, _>(&u, &env, &mut log, &opcje, &mut z, &mut || Ok(())).unwrap();
        assert_eq!(wynik["pierwsza"], json!(false));
        assert!(logi.contains(&"  + profil lekki: jarvo-lekki".to_owned()));
        assert_eq!(
            z.argv_buildu[z.argv_buildu.len() - 4..],
            ["--bez-zrodla", "hyperframes", "--bez-zrodla", "claude-seo"]
        );
    }

    #[test]
    fn zainstaluj_flote_blad_buildu_i_brak_hermesa() {
        let t = Katalog::nowy();
        let (u, app) = z_hermesem(&t);
        let mut z = FlotyTest::nowe(&app, false);
        z.kod_buildu = 3;
        let mut log = |_t: &str| -> Result<(), Blad> { Ok(()) };
        let mut instaluj = |u: &Uklad| {
            zainstaluj_flote::<Blad, _>(u, &[], &mut log, &OpcjeFloty::default(), &mut z, &mut || Ok(()))
                .unwrap_err()
                .to_string()
        };
        assert_eq!(instaluj(&u), "build floty nie przeszedł (kod 3):\n    Build gotowy");
        assert!(instaluj(&uklad(&t, "pusta")).contains("jarvo instaluj"));
    }
}
