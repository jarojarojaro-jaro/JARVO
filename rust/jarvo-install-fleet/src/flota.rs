//! Przebieg instalacji floty: te same kroki, komunikaty i podsumowanie co `scripts/install_fleet.py` z c69cbc2b.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::io::{BufReader, Read};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, tekst_pythona};
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::WINDOWS;
use jarvo_rdzen::system;

use crate::drzewo;
use crate::envfile;
use crate::json_python;
use crate::operacje;
use crate::wiedza;
use crate::yaml;

pub const ORKIESTRATOR: &str = "jarvo";
pub const WTYCZKI: [&str; 9] = [
    "jarvo-hq",
    "jarvo-wiedza",
    "jarvo-komputer",
    "jarvo-przegladarka",
    "jarvo-zgody",
    "jarvo-sesje",
    "jarvo-pulpit",
    "jarvo-dostawcy",
    "jarvo-styl",
];
pub const W_HOSCIE: [&str; 2] = ["jarvo-hq", "jarvo-wiedza"];
pub const WE_WSZYSTKICH: [&str; 2] = ["jarvo-wiedza", "jarvo-dostawcy"];
pub const TYLKO_PANEL: [&str; 1] = ["jarvo-hq"];
pub const PANEL: [&str; 2] = ["jarvo-hq", "jarvo-wiedza"];
pub const USUNIETE_PROFILE: [&str; 2] = ["jarvo-operator", "jarvo-reka"];
pub const USUNIETE: &str = ".usuniete";
pub const RUTYNY: [&str; 5] = [
    "jarvo-patrol",
    "jarvo-daily-brief",
    "jarvo-weekly-review",
    "jarvo-knowledge-freshness",
    "jarvo-new-versions",
];
pub const ZNACZNIK_PANELU: &str = ".odcisk-panelu";
pub const PLIKI_PROFILU: [&str; 6] = [
    "config.yaml",
    "SOUL.md",
    "KRYTYCZNE.md",
    "profile.yaml",
    "mcp.json",
    ".env",
];
pub const BEZ_HERMESA: [&str; 6] = [
    "HERMES_HOME",
    "PYTHONHOME",
    "PYTHONPATH",
    "PYTHONSTARTUP",
    "VIRTUAL_ENV",
    "HERMES_YOLO_MODE",
];
pub const BLOKADA_STARA_S: f64 = 2.0 * 3600.0;
pub const CZAS_HERMESA: f64 = 900.0;
pub const ODCISKI_SOUL: &str = "odciski-soul.json";

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;?]*[A-Za-z]").expect("ANSI"));
static KLUCZ_API: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^API_SERVER_KEY=.{16,}").expect("KLUCZ_API"));
static CZAS_INSTALACJI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^installed_at:.*$").expect("CZAS_INSTALACJI"));
static RE_NIEDRUKOWALNY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\A[\p{C}\p{Z}]\z").expect("znak niedrukowalny"));

fn flota_err(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Flota, tekst.into())
}

fn rstrip_py(s: &str) -> &str {
    s.trim_end_matches(system::py_isspace)
}

fn jest_symlinkiem(p: &Path) -> bool {
    fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink())
}

fn as_posix(p: &Path) -> String {
    let t = p.to_string_lossy().into_owned();
    if WINDOWS { t.replace('\\', "/") } else { t }
}

fn czas_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn env_get(env: &[(String, String)], nazwa: &str) -> Option<String> {
    env.iter().find_map(|(k, v)| {
        let pasuje = if WINDOWS {
            k.eq_ignore_ascii_case(nazwa)
        } else {
            k == nazwa
        };
        pasuje.then(|| v.clone())
    })
}

fn drukowalny(c: char) -> bool {
    if c.is_ascii() {
        return !c.is_control();
    }
    let mut bufor = [0u8; 4];
    let tekst: &str = c.encode_utf8(&mut bufor);
    !RE_NIEDRUKOWALNY.is_match(tekst)
}

fn bez_sterujacych(x: &Value, n: usize) -> String {
    tekst_pythona(x).chars().filter(|c| drukowalny(*c)).take(n).collect()
}

fn liczba_u64(v: &Value) -> Option<i64> {
    match v {
        Value::Null => Some(0),
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::String(s) => s.trim().parse::<i64>().ok(),
        _ => None,
    }
}

fn liczba_f64(v: &Value) -> Option<f64> {
    match v {
        Value::Null => Some(0.0),
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) => s.trim().parse::<f64>().ok(),
        _ => None,
    }
}

/// Log instalatora z maskowaniem znanych sekretów.
pub struct Log<'a> {
    wypisz: &'a mut dyn FnMut(&str) -> Result<(), Blad>,
    pub sekrety: Vec<String>,
}

impl<'a> Log<'a> {
    pub fn nowy(wypisz: &'a mut dyn FnMut(&str) -> Result<(), Blad>) -> Self {
        Log {
            wypisz,
            sekrety: Vec::new(),
        }
    }

    pub fn maskuj(&self, tekst: &str) -> String {
        let mut wynik = tekst.to_owned();
        let mut posortowane = self.sekrety.clone();
        posortowane.sort_by(|a, b| b.chars().count().cmp(&a.chars().count()));
        for s in posortowane {
            if !s.is_empty() {
                wynik = wynik.replace(&s, "***");
            }
        }
        wynik
    }

    pub fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        let zamaskowany = self.maskuj(tekst);
        (self.wypisz)(&zamaskowany)
    }

    pub fn z_pliku(&mut self, plik: &Path) {
        for (nazwa, wartosc) in envfile::czytaj_env(plik) {
            if envfile::nazwa_sekretu(&nazwa) && wartosc.chars().count() >= 8 {
                if !self.sekrety.contains(&wartosc) {
                    self.sekrety.push(wartosc);
                }
            }
        }
    }

    pub fn dodaj_sekret(&mut self, wartosc: &str) {
        if !self.sekrety.iter().any(|s| s == wartosc) {
            self.sekrety.push(wartosc.to_owned());
        }
    }
}

#[derive(Debug, Clone)]
struct Zmiana {
    co: String,
    brama: bool,
    panel: bool,
}

/// Opcje przebiegu instalacji floty.
#[derive(Debug, Clone)]
pub struct Opcje {
    pub dane: String,
    pub build: String,
    pub repo: String,
    pub sekrety: Option<String>,
    pub bez_sekretow: bool,
    pub narzedzia: String,
    pub hermes_python: Option<String>,
    pub pierwsza: bool,
    pub wznow_rutyny: bool,
    pub no_restart: bool,
    pub podsumowanie: Option<String>,
    pub czekaj_skarbiec: f64,
    pub ustawienia_profili: Option<String>,
}

pub struct Flota<'a> {
    dane: PathBuf,
    build: PathBuf,
    repo: PathBuf,
    app: PathBuf,
    sekrety: Option<PathBuf>,
    narzedzia: PathBuf,
    hermes_python: String,
    pierwsza: bool,
    wznow: bool,
    czekaj_skarbiec: f64,
    plik_ustawien: Option<PathBuf>,
    ustawienia_cache: Option<Map<String, Value>>,
    log: Log<'a>,
    env: Vec<(String, String)>,
    jd: PathBuf,
    agenci: Vec<String>,
    klucze_dostawcow: Map<String, Value>,
    zmiany: Vec<Zmiana>,
    ostrzezenia: Vec<String>,
    wtyczki: Map<String, Value>,
    dowiazania: Map<String, Value>,
    klucze_nowe: Vec<String>,
    rutyny: Map<String, Value>,
    skarbiec: Value,
    lint: Map<String, Value>,
    w_buildzie_cache: HashMap<String, Vec<String>>,
}

impl<'a> Flota<'a> {
    pub fn nowy(app: &Path, opcje: Opcje, env: Vec<(String, String)>, log: Log<'a>) -> Result<Self, Blad> {
        let abs =
            |s: &str| -> Result<PathBuf, Blad> { system::abspath(Path::new(s).as_os_str()).map_err(Blad::bez_sciezki) };
        let dane = abs(&opcje.dane)?;
        let build = abs(&opcje.build)?;
        let repo = abs(&opcje.repo)?;
        let narzedzia = abs(&opcje.narzedzia)?;
        let app = system::abspath(app.as_os_str()).map_err(Blad::bez_sciezki)?;
        let hermes_python = opcje
            .hermes_python
            .clone()
            .or_else(|| env_get(&env, "JARVO_HERMES_PYTHON"))
            .unwrap_or_else(|| {
                if WINDOWS {
                    "python".to_owned()
                } else {
                    "python3".to_owned()
                }
            });
        let sekrety = if opcje.bez_sekretow {
            None
        } else {
            opcje
                .sekrety
                .as_ref()
                .filter(|s| !s.is_empty())
                .map(|s| PathBuf::from(s.as_str()))
        };
        let jd = dane.join("jarvo");
        Ok(Flota {
            dane,
            build,
            repo,
            app,
            sekrety,
            narzedzia,
            hermes_python,
            pierwsza: opcje.pierwsza,
            wznow: opcje.wznow_rutyny,
            czekaj_skarbiec: opcje.czekaj_skarbiec,
            plik_ustawien: opcje
                .ustawienia_profili
                .as_ref()
                .map(|s| PathBuf::from(s.as_str())),
            ustawienia_cache: None,
            log,
            env,
            jd,
            agenci: Vec::new(),
            klucze_dostawcow: Map::new(),
            zmiany: Vec::new(),
            ostrzezenia: Vec::new(),
            wtyczki: Map::new(),
            dowiazania: Map::new(),
            klucze_nowe: Vec::new(),
            rutyny: Map::new(),
            skarbiec: Value::Object(Map::new()),
            lint: Map::new(),
            w_buildzie_cache: HashMap::new(),
        })
    }

    pub fn log_pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        self.log.pisz(tekst)
    }

    pub fn krok(&mut self, tekst: &str) -> Result<(), Blad> {
        self.log.pisz(&format!("▶ {tekst}"))
    }

    pub fn uwaga(&mut self, tekst: &str) -> Result<(), Blad> {
        self.ostrzezenia.push(self.log.maskuj(tekst));
        self.log.pisz(&format!("  ! {tekst}"))
    }

    fn zmiana(&mut self, co: impl Into<String>, brama: bool, panel: bool) {
        self.zmiany.push(Zmiana {
            co: co.into(),
            brama,
            panel,
        });
    }

    fn profil(&self, agent: &str) -> PathBuf {
        self.dane.join("profiles").join(agent)
    }

    fn env_hermesa(&self, dodatki: &[(&str, &str)]) -> Vec<(String, String)> {
        let obce: HashSet<String> = BEZ_HERMESA.iter().map(|s| (*s).to_uppercase()).collect();
        let mut wynik: Vec<(String, String)> = Vec::new();
        for (k, v) in &self.env {
            if !obce.contains(&k.to_uppercase()) {
                wynik.push((k.clone(), v.clone()));
            }
        }
        let mut nadpisz: Vec<(String, String)> = vec![
            ("HERMES_HOME".to_owned(), self.dane.to_string_lossy().into_owned()),
            ("PYTHONUTF8".to_owned(), "1".to_owned()),
            ("PYTHONIOENCODING".to_owned(), "utf-8".to_owned()),
            ("NO_COLOR".to_owned(), "1".to_owned()),
        ];
        for (k, v) in dodatki {
            nadpisz.push(((*k).to_owned(), (*v).to_owned()));
        }
        for (klucz, wartosc) in nadpisz {
            let gora = klucz.to_uppercase();
            wynik.retain(|(k, _)| k.to_uppercase() != gora);
            wynik.push((klucz, wartosc));
        }
        wynik
    }

    fn wypisz_pomocnika(&mut self, linie: &[String]) -> Result<(), Blad> {
        for linia in linie {
            if system::py_strip(linia).is_empty() {
                continue;
            }
            let przycieta = rstrip_py(linia);
            self.log.pisz(&format!("  {przycieta}"))?;
        }
        Ok(())
    }

    fn pomocnik_merge_env(&mut self, src: &Path, dst: &Path, tylko: &[String]) -> Result<(), Blad> {
        let linie = envfile::merge_env(src, dst, tylko)?;
        self.wypisz_pomocnika(&linie)
    }

    fn hermes(&mut self, argumenty: &[String], pokaz: bool) -> Result<(i32, Vec<String>), Blad> {
        let mut argv = vec![
            self.hermes_python.clone(),
            "-P".to_owned(),
            "-m".to_owned(),
            "hermes_cli.main".to_owned(),
        ];
        argv.extend(argumenty.iter().cloned());
        self.uruchom(&argv, None, pokaz, CZAS_HERMESA, "    ", Some(60))
    }

    fn uruchom(
        &mut self,
        argv: &[String],
        env: Option<&[(String, String)]>,
        pokaz: bool,
        czas: f64,
        wciecie: &str,
        linie: Option<usize>,
    ) -> Result<(i32, Vec<String>), Blad> {
        if argv.is_empty() {
            return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
        }
        let cwd = self.dane.clone();
        let srodowisko = env.map(|e| e.to_vec()).unwrap_or_else(|| self.env_hermesa(&[]));
        let nazwa = Path::new(&argv[0])
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| argv[0].clone());
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..])
            .current_dir(&cwd)
            .env_clear()
            .envs(srodowisko.iter().map(|(k, v)| (k.as_str(), v.as_str())))
            .stdin(Stdio::null())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        let mut dziecko = match cmd.spawn() {
            Ok(d) => d,
            Err(e) => {
                let opis = Blad::systemu(e, Path::new(&argv[0])).to_string();
                return Err(flota_err(format!("Nie uruchomię {nazwa}: {opis}")));
            }
        };
        let (tx, rx) = mpsc::channel::<String>();
        let stdout = dziecko.stdout.take();
        let stderr = dziecko.stderr.take();
        let mut watki = Vec::new();
        if let Some(out) = stdout {
            let tx = tx.clone();
            watki.push(thread::spawn(move || czytaj_strumien(out, tx)));
        }
        if let Some(err) = stderr {
            let tx = tx.clone();
            watki.push(thread::spawn(move || czytaj_strumien(err, tx)));
        }
        drop(tx);
        let start = Instant::now();
        let deadline = Duration::try_from_secs_f64(czas.max(0.0)).ok();
        let mut zabity = false;
        let mut ogon: VecDeque<String> = VecDeque::new();
        let mut zamkniete = false;
        while !zamkniete {
            if !zabity && deadline.is_some_and(|d| start.elapsed() >= d) {
                zabity = true;
                let _ = dziecko.kill();
            }
            match rx.recv_timeout(Duration::from_millis(50)) {
                Ok(surowa) => {
                    let czysta = ANSI.replace_all(&surowa, "");
                    let linia = rstrip_py(&czysta).to_owned();
                    if system::py_strip(&linia).is_empty() {
                        continue;
                    }
                    if let Some(ile) = linie {
                        if ile == 0 {
                            // pusty ogon
                        } else if ogon.len() == ile {
                            ogon.pop_front();
                        }
                        if ile > 0 {
                            ogon.push_back(linia.clone());
                        }
                    } else {
                        ogon.push_back(linia.clone());
                    }
                    if pokaz {
                        let wiadomosc = format!("{wciecie}{linia}");
                        if let Err(e) = self.log.pisz(&wiadomosc) {
                            let _ = dziecko.kill();
                            let _ = dziecko.wait();
                            return Err(e);
                        }
                    }
                }
                Err(mpsc::RecvTimeoutError::Timeout) => {
                    if !zabity && deadline.is_some_and(|d| start.elapsed() >= d) {
                        zabity = true;
                        let _ = dziecko.kill();
                    }
                }
                Err(mpsc::RecvTimeoutError::Disconnected) => {
                    zamkniete = true;
                }
            }
        }
        for w in watki {
            let _ = w.join();
        }
        let status = dziecko.wait().map_err(Blad::bez_sciezki)?;
        Ok((jarvo_rdzen::fundament::proces::kod(status), ogon.into_iter().collect()))
    }

    pub fn sprawdz(&mut self) -> Result<(), Blad> {
        let build_json = self.build.join("BUILD.json");
        if !build_json.is_file() {
            return Err(flota_err(format!(
                "Brak {}: najpierw scripts/build.py",
                build_json.display()
            )));
        }
        if let Some(sekrety) = self.sekrety.clone()
            && sekrety.is_dir()
        {
            let czytanie = fs::read_dir(&sekrety).map_err(|_| {
                flota_err(format!(
                    "{} jest nieczytelny dla tego użytkownika (sprawdź uprawnienia katalogu i plików .env).",
                    sekrety.display()
                ))
            })?;
            let mut pliki: Vec<PathBuf> = Vec::new();
            for wpis in czytanie {
                let wpis = wpis.map_err(|e| Blad::systemu(e, &sekrety))?;
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                if nazwa.ends_with(".env") {
                    pliki.push(wpis.path());
                }
            }
            pliki.sort();
            for f in pliki {
                if File::open(&f).is_err() {
                    return Err(flota_err(format!(
                        "{} nieczytelny (sprawdź uprawnienia pliku).",
                        f.display()
                    )));
                }
            }
        }
        let katalog = system::dirname(std::ffi::OsStr::new(&self.hermes_python));
        if !katalog.is_empty() && !Path::new(&self.hermes_python).is_file() {
            return Err(flota_err(format!(
                "Brak Pythona Hermesa {} (opcja --hermes-python).",
                self.hermes_python
            )));
        }
        let tekst = przenosne::czytaj_tekst(&build_json, Kodowanie::Utf8, 10).map_err(|e| {
            flota_err(format!(
                "{}: nie rozumiem listy agentów ({e}); zbuduj flotę ponownie.",
                build_json.display()
            ))
        })?;
        let dane: Value = match json_python::parsuj(&tekst) {
            Ok(v) => v,
            Err(e) => {
                return Err(flota_err(format!(
                    "{}: nie rozumiem listy agentów ({e}); zbuduj flotę ponownie.",
                    build_json.display()
                )));
            }
        };
        let Some(mapa) = dane.as_object() else {
            return Err(flota_err(format!(
                "{}: nie rozumiem listy agentów ('agents'); zbuduj flotę ponownie.",
                build_json.display()
            )));
        };
        let Some(Value::Array(agenci_val)) = mapa.get("agents") else {
            return Err(flota_err(format!(
                "{}: nie rozumiem listy agentów ('agents'); zbuduj flotę ponownie.",
                build_json.display()
            )));
        };
        let mut agenci = Vec::new();
        for a in agenci_val {
            let Some(obj) = a.as_object() else {
                return Err(flota_err(format!(
                    "{}: nie rozumiem listy agentów; zbuduj flotę ponownie.",
                    build_json.display()
                )));
            };
            let Some(agent) = obj.get("agent") else {
                return Err(flota_err(format!(
                    "{}: nie rozumiem listy agentów ('agent'); zbuduj flotę ponownie.",
                    build_json.display()
                )));
            };
            agenci.push(tekst_pythona(agent));
        }
        self.agenci = agenci;
        self.klucze_dostawcow = match mapa.get("klucze_dostawcow") {
            Some(Value::Object(m)) => m.clone(),
            Some(Value::Null) | None => Map::new(),
            Some(_) => {
                return Err(flota_err(format!(
                    "{}: nie rozumiem listy agentów ('klucze_dostawcow'); zbuduj flotę ponownie.",
                    build_json.display()
                )));
            }
        };
        fs::create_dir_all(&self.dane).map_err(|e| Blad::systemu(e, &self.dane))?;
        Ok(())
    }

    fn usun_stare_profile(&mut self) -> Result<(), Blad> {
        let dzis = Local::now().format("%Y-%m-%d").to_string();
        let agenci = self.agenci.clone();
        for agent in USUNIETE_PROFILE {
            let stary = self.profil(agent);
            if agenci.iter().any(|a| a == agent) || !stary.is_dir() || jest_symlinkiem(&stary) {
                continue;
            }
            let kosz = self.dane.join("profiles").join(USUNIETE);
            fs::create_dir_all(&kosz).map_err(|e| Blad::systemu(e, &kosz))?;
            let mut cel = kosz.join(format!("{agent}-{dzis}"));
            let mut n = 2;
            while cel.exists() {
                cel = kosz.join(format!("{agent}-{dzis}-{n}"));
                n += 1;
            }
            drzewo::zmien_nazwe(&stary, &cel)?;
            let nazwa_celu = cel
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            self.log.pisz(&format!(
                "  ✓ profil usuniętego agenta {agent} przeniesiony do {}",
                cel.display()
            ))?;
            self.zmiana(
                format!("profil {agent} → profiles/{USUNIETE}/{nazwa_celu}"),
                true,
                false,
            );
        }
        Ok(())
    }

    fn katalogi(&mut self) -> Result<(), Blad> {
        self.krok("Katalogi floty")?;
        let mut katalogi = vec![
            self.jd.join("missions"),
            self.jd.join("state"),
            self.jd.join("knowledge").join("brands"),
            self.jd.join("knowledge").join("user"),
        ];
        for a in &self.agenci {
            katalogi.push(self.jd.join("workspaces").join(a));
        }
        for d in katalogi {
            fs::create_dir_all(&d).map_err(|e| Blad::systemu(e, &d))?;
        }
        let szablony = self
            .build
            .join("profiles")
            .join(ORKIESTRATOR)
            .join("skills")
            .join("fleet");
        let szablony_lista = [
            (
                self.jd.join("missions").join("INDEX.md"),
                szablony
                    .join("mission-ledger")
                    .join("references")
                    .join("INDEX.template.md"),
            ),
            (
                self.jd.join("knowledge").join("user").join("USER.md"),
                szablony
                    .join("onboarding-interview")
                    .join("references")
                    .join("USER.template.md"),
            ),
        ];
        for (cel, wzor) in szablony_lista {
            if !cel.exists() {
                if !wzor.is_file() {
                    return Err(flota_err(format!("Brak szablonu {} w buildzie.", wzor.display())));
                }
                drzewo::kopiuj_plik(&wzor, &cel)?;
                let nazwa = cel
                    .file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default();
                self.zmiana(format!("szablon {nazwa}"), false, false);
            }
        }
        let wzor = self.repo.join("knowledge").join("brands").join("_szablon");
        let cel = self.jd.join("knowledge").join("brands").join("_szablon");
        if wzor.is_dir() && drzewo::spis(&wzor)? != drzewo::spis(&cel)? {
            drzewo::podmien_katalog(&wzor, &cel)?;
            self.zmiana("szablon marki", false, false);
        }
        Ok(())
    }

    fn odswiez_prompty(&mut self, nazwa: &str, home: &Path, przed: Option<String>) -> Result<(), Blad> {
        let wynik = (|| -> Result<(), Blad> {
            let plik = self.jd.join("state").join(ODCISKI_SOUL);
            let mut stan: Map<String, Value> = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
                Ok(t) => match serde_json::from_str::<Value>(&t) {
                    Ok(Value::Object(m)) => m,
                    _ => Map::new(),
                },
                Err(_) => Map::new(),
            };
            let po = drzewo::skrot_albo_none(&home.join("SOUL.md"));
            let znany = stan
                .get(nazwa)
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(str::to_owned)
                .or_else(|| przed.clone());
            let mut nowy = po.clone();
            if po.is_some() && znany.is_some() && po != znany && home.join("state.db").is_file() {
                match jarvo_rdzen::scripts_odswiez_prompt::odswiez(&home.join("state.db")) {
                    Ok(rozmowy) => {
                        self.log
                            .pisz(&format!("  prompt odświeżony: {nazwa} ({rozmowy} rozmów)"))?;
                    }
                    Err(e) => {
                        self.uwaga(&format!(
                            "prompt nieodświeżony: {nazwa} (kod 1: {e}); ponowi go następne wdrożenie"
                        ))?;
                        nowy = znany.clone();
                    }
                }
            }
            if let Some(nowy) = nowy
                && stan.get(nazwa).and_then(Value::as_str) != Some(nowy.as_str())
            {
                stan.insert(nazwa.to_owned(), Value::String(nowy));
                if let Some(rodzic) = plik.parent() {
                    fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
                }
                let tekst = format!("{}\n", dumps(&Value::Object(stan), true, true, Some(1)));
                przenosne::zapisz_atomowo(&plik, tekst.as_bytes(), None, 20)?;
            }
            Ok(())
        })();
        if let Err(e) = wynik {
            self.uwaga(&format!("prompt nieodświeżony: {nazwa} ({e})"))?;
        }
        Ok(())
    }

    fn profil_hosta(&mut self) -> Result<(), Blad> {
        self.krok("Profil hosta")?;
        let pliki = [
            self.dane.join("config.yaml"),
            self.dane.join("SOUL.md"),
            self.dane.join(".env"),
        ];
        let soul = drzewo::skrot_albo_none(&self.dane.join("SOUL.md"));
        let mut przed: Vec<(String, std::collections::BTreeMap<String, String>)> = Vec::new();
        for p in &pliki {
            przed.push((p.to_string_lossy().into_owned(), drzewo::spis(p)?));
        }
        let linie = operacje::merge_host_config(
            &self.build.join("host").join("config.yaml"),
            &self.dane.join("config.yaml"),
            self.pierwsza,
        )?;
        self.wypisz_pomocnika(&linie)?;
        drzewo::kopiuj_plik(&self.build.join("host").join("SOUL.md"), &self.dane.join("SOUL.md"))?;
        if let Some(sekrety) = self.sekrety.clone() {
            let host_env = sekrety.join("host.env");
            if host_env.is_file() {
                self.log.z_pliku(&host_env);
                self.pomocnik_merge_env(&host_env, &self.dane.join(".env"), &[])?;
            }
        }
        let dostawcy: Vec<Map<String, Value>> = self
            .klucze_dostawcow
            .values()
            .filter_map(Value::as_object)
            .cloned()
            .collect();
        for dostawca in dostawcy {
            if let Some(sekrety) = self.sekrety.clone() {
                let plik_klucza = dostawca.get("plik_klucza").and_then(Value::as_str).unwrap_or("");
                let plik = sekrety.join(plik_klucza);
                let key_env = dostawca.get("key_env").and_then(Value::as_str).unwrap_or("");
                if !key_env.is_empty() && plik.is_file() {
                    self.log.z_pliku(&plik);
                    self.pomocnik_merge_env(
                        &plik,
                        &self.dane.join(".env"),
                        &["--klucz".to_owned(), key_env.to_owned()],
                    )?;
                }
            }
        }
        let mut po: Vec<(String, std::collections::BTreeMap<String, String>)> = Vec::new();
        for p in &pliki {
            po.push((p.to_string_lossy().into_owned(), drzewo::spis(p)?));
        }
        if po != przed {
            self.zmiana("profil hosta", true, false);
        }
        let dane_home = self.dane.clone();
        self.odswiez_prompty("host", &dane_home, soul)?;
        Ok(())
    }

    fn odcisk_profilu(&self, home: &Path) -> Result<String, Blad> {
        let mut skille = Map::new();
        for (k, v) in drzewo::spis(&home.join("skills"))? {
            if !k.starts_with('.') {
                skille.insert(k, Value::String(v));
            }
        }
        let mut pliki = Map::new();
        for n in PLIKI_PROFILU {
            let mapa = drzewo::spis(&home.join(n))?;
            let mut m = Map::new();
            for (k, v) in mapa {
                m.insert(k, Value::String(v));
            }
            pliki.insert(n.to_owned(), Value::Object(m));
        }
        let manifest = match przenosne::czytaj_tekst(&home.join("distribution.yaml"), Kodowanie::Utf8, 10) {
            Ok(t) => Value::String(CZAS_INSTALACJI.replace_all(&t, "").into_owned()),
            Err(_) => Value::Null,
        };
        let mut plugins = Map::new();
        for (k, v) in drzewo::spis(&home.join("plugins"))? {
            plugins.insert(k, Value::String(v));
        }
        let mut dane = Map::new();
        dane.insert("pliki".to_owned(), Value::Object(pliki));
        dane.insert("manifest".to_owned(), manifest);
        dane.insert("skills".to_owned(), Value::Object(skille));
        dane.insert("plugins".to_owned(), Value::Object(plugins));
        dane.insert("home".to_owned(), Value::Bool(home.join("home").is_dir()));
        let tekst = dumps(&Value::Object(dane), false, true, None);
        Ok(jarvo_rdzen::fundament::skrot::sha256_hex(tekst.as_bytes()))
    }

    fn ustaw_zrodlo(&self, manifest: &Path, zrodlo: &Path) -> Result<(), Blad> {
        let tekst = przenosne::czytaj_tekst(manifest, Kodowanie::Utf8, 10)?;
        let wzor = Regex::new(r"(?m)^source:[ \t]*(.*?)[ \t]*$").expect("source");
        let nowy;
        if let Some(m) = wzor.find(&tekst) {
            let mut obecne = m.as_str()["source:".len()..].trim().to_owned();
            let znaki: Vec<char> = obecne.chars().collect();
            if znaki.len() >= 2 && znaki[0] == znaki[znaki.len() - 1] && (znaki[0] == '\'' || znaki[0] == '"') {
                let s: String = znaki[1..znaki.len() - 1].iter().collect();
                obecne = if znaki[0] == '\'' { s.replace("''", "'") } else { s };
            }
            if !obecne.is_empty() && drzewo::klucz(Path::new(&obecne)) == drzewo::klucz(zrodlo) {
                return Ok(());
            }
            let linia = format!("source: '{}'", as_posix(zrodlo).replace('\'', "''"));
            nowy = format!("{}{}{}", &tekst[..m.start()], linia, &tekst[m.end()..]);
        } else {
            let linia = format!("source: '{}'", as_posix(zrodlo).replace('\'', "''"));
            nowy = format!("{}\n{linia}\n", tekst.trim_end_matches('\n'));
        }
        przenosne::zapisz_atomowo(manifest, nowy.as_bytes(), None, 20)?;
        Ok(())
    }

    fn zasiej_pamiec(home: &Path) -> Result<Vec<String>, Blad> {
        let katalog = home.join("memories");
        fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
        let mut nowe = Vec::new();
        for nazwa in ["MEMORY.md", "USER.md"] {
            let plik = katalog.join(nazwa);
            if !plik.exists() {
                fs::write(&plik, b"").map_err(|e| Blad::systemu(e, &plik))?;
                nowe.push(nazwa.to_owned());
            }
        }
        Ok(nowe)
    }

    fn ustawienia_profili(&mut self) -> Result<Map<String, Value>, Blad> {
        if self.ustawienia_cache.is_none() {
            let mut mapa = Map::new();
            if let Some(plik) = self.plik_ustawien.clone() {
                let tekst = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 10)
                    .map_err(|e| flota_err(format!("{}: nie czytam ustawień profili ({e})", plik.display())))?;
                let dane: Value = json_python::parsuj(&tekst)
                    .map_err(|e| flota_err(format!("{}: nie czytam ustawień profili ({e})", plik.display())))?;
                if let Value::Object(m) = dane {
                    mapa = m;
                }
            }
            self.ustawienia_cache = Some(mapa);
        }
        Ok(self.ustawienia_cache.clone().unwrap_or_default())
    }

    fn ustaw_klucze_profilu(&mut self, agent: &str, config: &Path) -> Result<(), Blad> {
        let u = self.ustawienia_profili()?;
        let mut klucze = Map::new();
        if let Some(Value::Object(w)) = u.get("wszystkie") {
            for (k, v) in w {
                klucze.insert(k.clone(), v.clone());
            }
        }
        if let Some(Value::Object(profile)) = u.get("profile")
            && let Some(Value::Object(ag)) = profile.get(agent)
        {
            for (k, v) in ag {
                klucze.insert(k.clone(), v.clone());
            }
        }
        if klucze.is_empty() || !config.is_file() {
            return Ok(());
        }
        let val = yaml::wczytaj_plik(config)?.unwrap_or(Value::Object(Map::new()));
        let mut cfg = match val {
            Value::Object(m) => m,
            _ => Map::new(),
        };
        if operacje::ustaw_klucze(&mut cfg, &klucze) {
            yaml::zapisz_lf(config, &Value::Object(cfg))?;
            let mut nazwy: Vec<String> = klucze.keys().cloned().collect();
            nazwy.sort();
            self.log.pisz(&format!(
                "  ustawienia instalacji w profilu {agent}: {}",
                nazwy.join(", ")
            ))?;
        }
        Ok(())
    }

    fn profil_agenta(&mut self, agent: &str) -> Result<(), Blad> {
        let src = self.build.join("profiles").join(agent);
        let home = self.profil(agent);
        let przed = self.odcisk_profilu(&home)?;
        let soul = drzewo::skrot_albo_none(&home.join("SOUL.md"));
        if home.join("distribution.yaml").is_file() {
            self.krok(&format!("Aktualizacja profilu {agent}"))?;
            let linie = operacje::profile_model("snapshot", &home, &self.app)?;
            self.wypisz_pomocnika(&linie)?;
            self.ustaw_zrodlo(&home.join("distribution.yaml"), &src)?;
            let (kod, _) = self.hermes(
                &[
                    "-p".to_owned(),
                    "default".to_owned(),
                    "profile".to_owned(),
                    "update".to_owned(),
                    agent.to_owned(),
                    "--force-config".to_owned(),
                    "--yes".to_owned(),
                ],
                true,
            )?;
            if kod != 0 {
                return Err(flota_err(format!(
                    "hermes profile update {agent}: kod {kod} (wyjście wyżej)"
                )));
            }
        } else {
            self.krok(&format!("Instalacja profilu {agent}"))?;
            let mut dodatki: Vec<String> = Vec::new();
            if home.is_dir() {
                self.log.pisz(&format!(
                    "  ! {} nie ma distribution.yaml: instaluję z --force (sesje, pamięć i .env zostają)",
                    home.display()
                ))?;
                dodatki.push("--force".to_owned());
            }
            let mut argumenty = vec![
                "-p".to_owned(),
                "default".to_owned(),
                "profile".to_owned(),
                "install".to_owned(),
                src.to_string_lossy().into_owned(),
                "--yes".to_owned(),
            ];
            argumenty.extend(dodatki);
            let (kod, _) = self.hermes(&argumenty, true)?;
            if kod != 0 {
                return Err(flota_err(format!(
                    "hermes profile install {agent}: kod {kod} (wyjście wyżej)"
                )));
            }
        }
        let linie = operacje::profile_model("restore", &home, &self.app)?;
        self.wypisz_pomocnika(&linie)?;
        let mut wypisz_prune = |linia: &str, _blad: bool| -> Result<(), Blad> {
            if !system::py_strip(linia).is_empty() {
                self.log.pisz(&format!("  {}", rstrip_py(linia)))?;
            }
            Ok(())
        };
        let mut przerwanie = || Ok::<(), Blad>(());
        let argv_prune = vec![
            src.join("skills").to_string_lossy().into_owned(),
            home.join("skills").to_string_lossy().into_owned(),
        ];
        let _ = jarvo_rdzen::scripts_prune_skills::main_z_przerwaniem::<Blad>(
            &argv_prune,
            &mut wypisz_prune,
            &mut przerwanie,
        )?;
        drop(wypisz_prune);
        if let Some(sekrety) = self.sekrety.clone() {
            let plik = sekrety.join(format!("{agent}.env"));
            if plik.is_file() {
                self.log.z_pliku(&plik);
                self.pomocnik_merge_env(&plik, &home.join(".env"), &[])?;
            } else {
                self.log
                    .pisz(&format!("  ! brak {} (agent nie ma klucza OpenRouter)", plik.display()))?;
            }
        }
        fs::create_dir_all(home.join("home")).map_err(|e| Blad::systemu(e, &home))?;
        Self::zasiej_pamiec(&home)?;
        self.ustaw_klucze_profilu(agent, &home.join("config.yaml"))?;
        self.odswiez_prompty(agent, &home, soul)?;
        if self.odcisk_profilu(&home)? != przed {
            self.zmiana(format!("profil {agent}"), true, false);
        }
        Ok(())
    }

    fn blokada_skarbca(&mut self) -> Result<Option<BlokadaSkarbca>, Blad> {
        let plik = self.jd.join("state").join("wiedza.lock");
        let koniec =
            Instant::now() + Duration::try_from_secs_f64(self.czekaj_skarbiec.max(0.0)).unwrap_or(Duration::ZERO);
        let mut ostatni = Instant::now()
            .checked_sub(Duration::from_secs(31))
            .unwrap_or_else(Instant::now);
        loop {
            let (tresc, wiek) = match (przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 1), fs::metadata(&plik)) {
                (Ok(t), Ok(meta)) => {
                    let zmodyfikowano = meta
                        .modified()
                        .ok()
                        .and_then(|m| m.duration_since(UNIX_EPOCH).ok())
                        .map(|d| d.as_secs_f64())
                        .unwrap_or(0.0);
                    (t, czas_epoch() - zmodyfikowano)
                }
                _ => break,
            };
            let slowa: Vec<&str> = system::py_split(&tresc).collect();
            let pid: i64 = slowa.first().and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
            if wiek >= BLOKADA_STARA_S || !pid_zyje(pid) {
                break;
            }
            if Instant::now() >= koniec {
                return Ok(None);
            }
            if ostatni.elapsed() >= Duration::from_secs(30) {
                self.log
                    .pisz("  czekam, aż skończy się kompilacja skarbca (state/wiedza.lock)…")?;
                ostatni = Instant::now();
            }
            thread::sleep(Duration::from_secs(2));
        }
        let moja = format!("{} {}\n", std::process::id(), czas_epoch() as i64);
        if let Some(rodzic) = plik.parent() {
            fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
        }
        fs::write(&plik, moja.as_bytes()).map_err(|e| Blad::systemu(e, &plik))?;
        Ok(Some(BlokadaSkarbca { plik, tresc: moja }))
    }

    fn zasiej_skarbiec(&mut self) -> Result<(), Blad> {
        self.krok("Skarbiec wiedzy")?;
        let blokada = self.blokada_skarbca()?;
        let Some(_blokada) = blokada else {
            let mut m = Map::new();
            m.insert("zasiany".to_owned(), Value::Bool(false));
            m.insert(
                "powod".to_owned(),
                Value::String("trwa kompilacja skarbca (state/wiedza.lock)".to_owned()),
            );
            self.skarbiec = Value::Object(m);
            self.uwaga("kompilacja skarbca trwa dłużej niż limit: zasiew pominięty, zrobi go następne wdrożenie")?;
            return Ok(());
        };
        let wynik = wiedza::zasiej(&self.jd, &self.build, &self.repo, &self.dane);
        let linie = match wynik {
            Ok(l) => l,
            Err(e) => {
                return Err(flota_err(format!("zasiew skarbca nie przeszedł (kod 1): {e}")));
            }
        };
        for linia in &linie {
            if !system::py_strip(linia).is_empty() {
                self.log.pisz(&format!("  {}", rstrip_py(linia)))?;
            }
        }
        let wynik_linia = linie
            .iter()
            .rev()
            .find(|x| x.contains("zasiew"))
            .map(|x| system::py_strip(x).to_owned())
            .unwrap_or_default();
        let mut m = Map::new();
        m.insert("zasiany".to_owned(), Value::Bool(true));
        m.insert("wynik".to_owned(), Value::String(self.log.maskuj(&wynik_linia)));
        self.skarbiec = Value::Object(m);
        let raport = match wiedza::lint_json(&self.jd, &self.dane) {
            Ok(Some(r)) => r,
            Ok(None) => {
                self.uwaga("lint skarbca nie odpowiedział (kod 0)")?;
                return Ok(());
            }
            Err(_) => {
                self.uwaga("lint skarbca nie odpowiedział (kod 1)")?;
                return Ok(());
            }
        };
        let notatek = raport.get("notatek").cloned().unwrap_or(Value::from(0i64));
        let bledy = raport
            .get("bledy")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let ostrz = raport
            .get("ostrzezenia")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        let info = raport
            .get("informacje")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        self.lint.insert("notatek".to_owned(), notatek.clone());
        self.lint.insert("bledy".to_owned(), Value::from(bledy.len() as i64));
        self.lint
            .insert("ostrzezenia".to_owned(), Value::from(ostrz.len() as i64));
        self.lint
            .insert("informacje".to_owned(), Value::from(info.len() as i64));
        self.log.pisz(&format!(
            "  lint skarbca: {} notatek · błędy: {} · ostrzeżenia: {} · informacje: {} (LINT.md)",
            tekst_pythona(&notatek),
            bledy.len(),
            ostrz.len(),
            info.len()
        ))?;
        for b in bledy.iter().take(10) {
            self.log.pisz(&format!("    ✗ {}", bez_sterujacych(b, 200)))?;
        }
        Ok(())
    }

    fn klucze_api(&mut self) -> Result<(), Blad> {
        self.krok("Klucze API")?;
        let mut cele: Vec<(String, PathBuf)> = vec![("host".to_owned(), self.dane.clone())];
        for a in self.agenci.clone() {
            cele.push((a.clone(), self.profil(&a)));
        }
        let env_api = env_get(&self.env, "API_SERVER_KEY").unwrap_or_default();
        for (nazwa, home) in cele {
            let plik = home.join(".env");
            let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8Sig, 10) {
                Ok(t) => t,
                Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == std::io::ErrorKind::NotFound => String::new(),
                Err(e) => return Err(e),
            };
            if KLUCZ_API.is_match(&tekst) || (nazwa == "host" && !env_api.is_empty()) {
                continue;
            }
            let mut bufor = [0u8; 32];
            getrandom::getrandom(&mut bufor).map_err(|e| flota_err(format!("brak losowych bajtów: {e}")))?;
            let klucz: String = bufor.iter().map(|b| format!("{b:02x}")).collect();
            self.log.dodaj_sekret(&klucz);
            let mut nowy = tekst;
            if !nowy.is_empty() && !nowy.ends_with('\n') {
                nowy.push('\n');
            }
            nowy.push_str(&format!("API_SERVER_KEY={klucz}\n"));
            fs::create_dir_all(&home).map_err(|e| Blad::systemu(e, &home))?;
            envfile::zapisz_env(&plik, &nowy)?;
            self.klucze_nowe.push(nazwa.clone());
            self.log.pisz(&format!("  + API_SERVER_KEY dla {nazwa}"))?;
            self.zmiana(format!("klucz API {nazwa}"), true, false);
        }
        Ok(())
    }

    fn impeccable(&mut self) -> Result<(), Blad> {
        let dom = self.narzedzia.join("impeccable");
        let mut powiedziane = false;
        for agent in self.agenci.clone() {
            let home = self.profil(&agent);
            let imp = home
                .join("skills")
                .join("design")
                .join("impeccable")
                .join("scripts")
                .join("impeccable");
            if !imp.is_file() {
                continue;
            }
            if envfile::ustaw_w_env(&home.join(".env"), "IMPECCABLE_HOME", &as_posix(&dom))? {
                self.zmiana(format!("IMPECCABLE_HOME dla {agent}"), true, false);
            }
            fs::create_dir_all(&dom).map_err(|e| Blad::systemu(e, &dom))?;
            let sh = if WINDOWS {
                None
            } else {
                let path = env_get(&self.env, "PATH");
                let path_os = path.as_deref().map(std::ffi::OsStr::new);
                system::ktory(std::ffi::OsStr::new("sh"), path_os)
            };
            let Some(sh) = sh else {
                if !powiedziane {
                    self.log.pisz(
                        "  ! impeccable: program pobierze się przy pierwszym użyciu (na Windows w Git Bash agenta)",
                    )?;
                    powiedziane = true;
                }
                continue;
            };
            let argv = vec![
                sh.to_string_lossy().into_owned(),
                imp.to_string_lossy().into_owned(),
                "--version".to_owned(),
            ];
            let env = self.env_hermesa(&[("IMPECCABLE_HOME", &as_posix(&dom))]);
            let (kod, _) = self.uruchom(&argv, Some(env.as_slice()), false, 300.0, "    ", Some(60))?;
            if kod == 0 {
                self.log.pisz(&format!("  ✓ impeccable ({agent})"))?;
            } else {
                self.log
                    .pisz("  ! impeccable: nie pobrano programu (sieć?); pobierze się przy pierwszym użyciu")?;
            }
        }
        Ok(())
    }

    fn wtyczka(&mut self, nazwa: &str) -> Result<String, Blad> {
        let src = self.build.join("plugins").join(nazwa);
        let dst = self.dane.join("plugins").join(nazwa);
        if let Some(rodzic) = dst.parent() {
            fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
        }
        for koncowka in [".new", ".old"] {
            let resztka = dst.with_file_name(format!("{nazwa}{koncowka}"));
            if resztka.exists() || drzewo::link(&resztka) {
                drzewo::usun(&resztka)?;
            }
        }
        if dst.is_dir() && !drzewo::link(&dst) && drzewo::spis(&src)? == drzewo::spis(&dst)? {
            self.log.pisz(&format!("  = {nazwa} bez zmian"))?;
            return Ok("bez zmian".to_owned());
        }
        let stan = if dst.exists() || drzewo::link(&dst) {
            "podmieniona"
        } else {
            "nowa"
        };
        drzewo::podmien_katalog(&src, &dst)?;
        self.log.pisz(&format!("  ✓ {nazwa}: {stan}"))?;
        Ok(stan.to_owned())
    }

    fn dowiaz(&mut self, nazwa: &str, agent: &str) -> Result<String, Blad> {
        let cel = self.dane.join("plugins").join(nazwa);
        let link = self.profil(agent).join("plugins").join(nazwa);
        if let Some(rodzic) = link.parent() {
            fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
        }
        let rodzaj = if WINDOWS { "junction" } else { "symlink" };
        let tmp = link.with_file_name(format!(".{nazwa}.jarvo-link"));
        let stary = link.with_file_name(format!(".{nazwa}.jarvo-old"));
        let resztki = [
            tmp.clone(),
            stary.clone(),
            link.with_file_name(format!("{nazwa}.new")),
            link.with_file_name(format!("{nazwa}.old")),
        ];
        for resztka in resztki {
            if resztka.exists() || drzewo::link(&resztka) {
                drzewo::usun(&resztka)?;
            }
        }
        if drzewo::link(&link) && drzewo::cel_linku(&link) == drzewo::klucz(&cel) {
            return Ok(rodzaj.to_owned());
        }
        let utworzone = przenosne::ustaw_dowiazanie(&tmp, &cel);
        if let Err(e) = utworzone {
            if link.is_dir() && !drzewo::link(&link) && drzewo::spis(&link)? == drzewo::spis(&cel)? {
                return Ok("kopia".to_owned());
            }
            self.log
                .pisz(&format!("  ! {agent}: dowiązanie {nazwa} niemożliwe ({e}); kopia"))?;
            drzewo::podmien_katalog(&cel, &link)?;
            self.zmiana(format!("wtyczka {nazwa} w {agent} (kopia)"), true, false);
            return Ok("kopia".to_owned());
        }
        if link.exists() || drzewo::link(&link) {
            if WINDOWS || (link.is_dir() && !drzewo::link(&link)) {
                drzewo::zmien_nazwe(&link, &stary)?;
                drzewo::zmien_nazwe(&tmp, &link)?;
                drzewo::usun(&stary)?;
            } else {
                przenosne::zamien(&tmp, &link).map_err(|e| Blad::systemu2(e, &tmp, &link))?;
            }
        } else {
            drzewo::zmien_nazwe(&tmp, &link)?;
        }
        self.zmiana(format!("wtyczka {nazwa} w {agent}"), true, false);
        Ok(rodzaj.to_owned())
    }

    fn odwiaz(&mut self, nazwa: &str, agent: &str) -> Result<(), Blad> {
        let link = self.profil(agent).join("plugins").join(nazwa);
        if link.exists() || drzewo::link(&link) {
            drzewo::usun(&link)?;
            self.zmiana(format!("wtyczka {nazwa} poza {agent}"), true, false);
        }
        Ok(())
    }

    fn wlacz_w_hoscie(&mut self, nazwa: &str) -> Result<(), Blad> {
        let config = self.dane.join("config.yaml");
        let (wlaczone, wylaczone) = operacje::wlaczone(&config);
        if wlaczone.iter().any(|x| x == nazwa) && !wylaczone.iter().any(|x| x == nazwa) {
            return Ok(());
        }
        let (kod, _) = self.hermes(
            &[
                "-p".to_owned(),
                "default".to_owned(),
                "plugins".to_owned(),
                "enable".to_owned(),
                nazwa.to_owned(),
            ],
            false,
        )?;
        let (wlaczone, wylaczone) = operacje::wlaczone(&config);
        if kod != 0 || !wlaczone.iter().any(|x| x == nazwa) || wylaczone.iter().any(|x| x == nazwa) {
            let linie = operacje::enable_plugin(&config, nazwa)?;
            self.wypisz_pomocnika(&linie)?;
        } else {
            self.log
                .pisz(&format!("  plugin {nazwa}: włączony w {}", config.display()))?;
        }
        self.zmiana(
            format!("wtyczka {nazwa} włączona"),
            !TYLKO_PANEL.contains(&nazwa),
            PANEL.contains(&nazwa),
        );
        Ok(())
    }

    fn w_buildzie(&mut self, agent: &str) -> Vec<String> {
        if let Some(v) = self.w_buildzie_cache.get(agent) {
            return v.clone();
        }
        let (wlaczone, _) = operacje::wlaczone(&self.build.join("profiles").join(agent).join("config.yaml"));
        self.w_buildzie_cache.insert(agent.to_owned(), wlaczone.clone());
        wlaczone
    }

    fn wszystkie_wtyczki(&mut self) -> Result<(), Blad> {
        let host_build = operacje::wlaczone(&self.build.join("host").join("config.yaml")).0;
        for nazwa in WTYCZKI {
            if !self.build.join("plugins").join(nazwa).is_dir() {
                continue;
            }
            self.krok(&format!("Wtyczka {nazwa}"))?;
            let stan = self.wtyczka(nazwa)?;
            self.wtyczki.insert(nazwa.to_owned(), Value::String(stan.clone()));
            if stan != "bez zmian" {
                self.zmiana(format!("wtyczka {nazwa}"), !TYLKO_PANEL.contains(&nazwa), false);
            }
            if !TYLKO_PANEL.contains(&nazwa) {
                for agent in self.agenci.clone() {
                    let w_buildzie = self.w_buildzie(&agent);
                    if WE_WSZYSTKICH.contains(&nazwa) || w_buildzie.iter().any(|x| x.as_str() == nazwa) {
                        let rodzaj = self.dowiaz(nazwa, &agent)?;
                        if !matches!(self.dowiazania.get(&agent), Some(Value::Object(_))) {
                            self.dowiazania.insert(agent.clone(), Value::Object(Map::new()));
                        }
                        if let Some(Value::Object(m)) = self.dowiazania.get_mut(&agent) {
                            m.insert(nazwa.to_owned(), Value::String(rodzaj));
                        }
                    } else {
                        self.odwiaz(nazwa, &agent)?;
                    }
                }
            }
            if W_HOSCIE.contains(&nazwa) || host_build.iter().any(|x| x.as_str() == nazwa) {
                self.wlacz_w_hoscie(nazwa)?;
            }
        }
        Ok(())
    }

    fn skorka(&mut self) -> Result<(), Blad> {
        let wzor = self.repo.join("branding").join("skin-jarvo.yaml");
        if !wzor.is_file() {
            return Ok(());
        }
        let mut domy = vec![self.dane.clone()];
        let mut profile = Vec::new();
        if let Ok(czy) = fs::read_dir(self.dane.join("profiles")) {
            for wpis in czy.flatten() {
                let p = wpis.path();
                let nazwa = wpis.file_name().to_string_lossy().into_owned();
                if p.is_dir() && p.join("config.yaml").is_file() && nazwa != "jarvo-lekki" {
                    profile.push(p);
                }
            }
        }
        profile.sort();
        domy.extend(profile);
        let mut zmieniona = false;
        for home in domy {
            if drzewo::kopiuj_plik(&wzor, &home.join("skins").join("jarvo.yaml"))? {
                zmieniona = true;
            }
        }
        if zmieniona {
            self.zmiana("skórka terminala", false, false);
        }
        Ok(())
    }

    fn motywy(&mut self) -> Result<(), Blad> {
        if !self
            .repo
            .join("branding")
            .join("fosfor")
            .join("palettes.yaml")
            .is_file()
        {
            return Ok(());
        }
        let przed = (
            drzewo::spis(&self.dane.join("dashboard-themes"))?,
            drzewo::spis(&self.dane.join("config.yaml"))?,
        );
        let linie = operacje::install_themes(&self.repo, &self.dane)?;
        self.wypisz_pomocnika(&linie)?;
        let po = (
            drzewo::spis(&self.dane.join("dashboard-themes"))?,
            drzewo::spis(&self.dane.join("config.yaml"))?,
        );
        if po != przed {
            self.zmiana("motywy panelu", false, false);
        }
        Ok(())
    }

    fn pliki_env_profili(&self) -> Result<Vec<PathBuf>, Blad> {
        let mut pliki = Vec::new();
        let katalog = self.dane.join("profiles");
        if let Ok(czy) = fs::read_dir(&katalog) {
            for wpis in czy.flatten() {
                let p = wpis.path();
                let env = p.join(".env");
                if p.is_dir() && env.exists() {
                    pliki.push(env);
                }
            }
        }
        pliki.sort();
        Ok(pliki)
    }

    fn wspolne_klucze(&mut self) -> Result<(), Blad> {
        let pliki = self.pliki_env_profili()?;
        let mut przed = Vec::new();
        for p in &pliki {
            przed.push((p.to_string_lossy().into_owned(), drzewo::spis(p)?));
        }
        let ile = envfile::share_keys(&self.dane, &HashSet::new())?;
        self.wypisz_pomocnika(&[format!("wspólne klucze: {ile} agentów")])?;
        let pliki2 = self.pliki_env_profili()?;
        let mut po = Vec::new();
        for p in &pliki2 {
            po.push((p.to_string_lossy().into_owned(), drzewo::spis(p)?));
        }
        if po != przed {
            self.zmiana("wspólne klucze", true, false);
        }
        Ok(())
    }

    fn kanban(&mut self) -> Result<(), Blad> {
        if self.pierwsza || !self.dane.join("kanban.db").exists() {
            self.krok("Tablica kanban")?;
            let istniala = self.dane.join("kanban.db").exists();
            let (kod, _) = self.hermes(
                &[
                    "-p".to_owned(),
                    "default".to_owned(),
                    "kanban".to_owned(),
                    "init".to_owned(),
                ],
                true,
            )?;
            if kod != 0 {
                return Err(flota_err(format!("hermes kanban init: kod {kod} (wyjście wyżej)")));
            }
            if !istniala {
                self.zmiana("tablica kanban", true, false);
            }
        }
        Ok(())
    }

    fn wznow_rutyny(&mut self) -> Result<(), Blad> {
        if !self.wznow {
            return Ok(());
        }
        self.krok("Wznawiam rutyny Jarva")?;
        for job in RUTYNY {
            let (kod, _) = self.hermes(
                &[
                    "-p".to_owned(),
                    ORKIESTRATOR.to_owned(),
                    "cron".to_owned(),
                    "resume".to_owned(),
                    job.to_owned(),
                ],
                true,
            )?;
            self.rutyny.insert(
                job.to_owned(),
                Value::String(if kod == 0 { "wznowiona" } else { "błąd" }.to_owned()),
            );
            if kod != 0 {
                self.uwaga(&format!("nie udało się wznowić {job}"))?;
            }
        }
        Ok(())
    }

    fn praca_w_toku(&mut self) -> Result<Vec<String>, Blad> {
        let plik = self.jd.join("state").join("praca.json");
        let Ok(tekst) = przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) else {
            return Ok(Vec::new());
        };
        let Ok(Value::Object(p)) = serde_json::from_str::<Value>(&tekst) else {
            return Ok(Vec::new());
        };
        let aktywne = match p.get("aktywne") {
            None | Some(Value::Null) => 0,
            Some(v) => match liczba_u64(v) {
                Some(n) => n,
                None => return Ok(Vec::new()),
            },
        };
        if aktywne <= 0 {
            return Ok(Vec::new());
        }
        let at = match p.get("at") {
            None | Some(Value::Null) => 0.0,
            Some(v) => match liczba_f64(v) {
                Some(x) => x,
                None => return Ok(Vec::new()),
            },
        };
        if czas_epoch() - at >= 120.0 {
            return Ok(Vec::new());
        }
        let Some(aktywne_v) = p.get("aktywne") else {
            return Ok(Vec::new());
        };
        let mut wynik = vec![self.log.maskuj(&bez_sterujacych(aktywne_v, 120))];
        let opis = match p.get("opis") {
            Some(Value::Array(a)) => a.clone(),
            Some(Value::String(s)) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            Some(Value::Null) | None => Vec::new(),
            Some(_) => return Ok(Vec::new()),
        };
        for x in opis.iter().take(12) {
            wynik.push(self.log.maskuj(&bez_sterujacych(x, 120)));
        }
        Ok(wynik)
    }

    fn odcisk_wtyczek_panelu(&self) -> Result<String, Blad> {
        let mut linie: Vec<(String, String)> = Vec::new();
        for nazwa in PANEL {
            let d = self.dane.join("plugins").join(nazwa);
            if d.is_dir() && !drzewo::link(&d) {
                for (rel, w) in drzewo::spis(&d)? {
                    if let Some(hash) = w.strip_prefix("f:") {
                        linie.push((format!("{nazwa}/{rel}"), hash.to_owned()));
                    }
                }
            }
        }
        if linie.is_empty() {
            return Ok(String::new());
        }
        linie.sort();
        let sklejone: String = linie.iter().map(|(p, h)| format!("{h}  {p}\n")).collect();
        Ok(jarvo_rdzen::fundament::skrot::sha256_hex(sklejone.as_bytes())
            .chars()
            .take(16)
            .collect())
    }

    fn podsumowanie(&mut self) -> Result<Value, Blad> {
        let odcisk = self.odcisk_wtyczek_panelu()?;
        let ostatni = przenosne::czytaj_tekst(&self.dane.join("plugins").join(ZNACZNIK_PANELU), Kodowanie::Utf8, 10)
            .map(|t| system::py_strip(&t).to_owned())
            .unwrap_or_default();
        let restart_bramy = self.zmiany.iter().any(|z| z.brama);
        let restart_panelu = (!odcisk.is_empty() && odcisk != ostatni) || self.zmiany.iter().any(|z| z.panel);
        let praca = if restart_bramy {
            self.praca_w_toku()?
        } else {
            Vec::new()
        };
        if !praca.is_empty() {
            self.uwaga(&format!(
                "trwa praca agentów ({}); restart bramy ją przerwie (w aplikacji: Ponów)",
                praca[0]
            ))?;
            for linia in &praca[1..] {
                self.log.pisz(&format!("    - {linia}"))?;
            }
        }
        let powody: Vec<String> = self.zmiany.iter().filter(|z| z.brama).map(|z| z.co.clone()).collect();
        if restart_bramy || restart_panelu {
            let co = [("brama", restart_bramy), ("panel", restart_panelu)]
                .into_iter()
                .filter(|x| x.1)
                .map(|x| x.0)
                .collect::<Vec<_>>()
                .join(" i ");
            let dopisek = if powody.is_empty() {
                String::new()
            } else {
                format!(
                    "; zmiany: {}{}",
                    powody.iter().take(8).cloned().collect::<Vec<_>>().join(", "),
                    if powody.len() > 8 { "…" } else { "" }
                )
            };
            self.log
                .pisz(&format!("↻ potrzebny restart: {co} (robi go nadzorca){dopisek}"))?;
        } else {
            self.log
                .pisz("= restart niepotrzebny: brama i panel mają aktualną flotę")?;
        }
        self.log
            .pisz(&format!("✅ Flota zainstalowana: {}", self.agenci.join(" ")))?;
        let mut m = Map::new();
        m.insert("wersja".to_owned(), Value::from(1i64));
        m.insert(
            "agenci".to_owned(),
            Value::Array(self.agenci.iter().cloned().map(Value::String).collect()),
        );
        m.insert("wtyczki".to_owned(), Value::Object(self.wtyczki.clone()));
        m.insert("dowiazania".to_owned(), Value::Object(self.dowiazania.clone()));
        m.insert(
            "zmiany".to_owned(),
            Value::Array(self.zmiany.iter().map(|z| Value::String(z.co.clone())).collect()),
        );
        m.insert("restart_bramy".to_owned(), Value::Bool(restart_bramy));
        m.insert("restart_panelu".to_owned(), Value::Bool(restart_panelu));
        m.insert("restart".to_owned(), Value::Bool(restart_bramy || restart_panelu));
        m.insert("odcisk_panelu".to_owned(), Value::String(odcisk));
        m.insert(
            "praca_w_toku".to_owned(),
            Value::Array(praca.into_iter().map(Value::String).collect()),
        );
        m.insert(
            "klucze_nowe".to_owned(),
            Value::Array(self.klucze_nowe.iter().cloned().map(Value::String).collect()),
        );
        m.insert("rutyny".to_owned(), Value::Object(self.rutyny.clone()));
        m.insert("skarbiec".to_owned(), self.skarbiec.clone());
        m.insert("lint".to_owned(), Value::Object(self.lint.clone()));
        m.insert(
            "ostrzezenia".to_owned(),
            Value::Array(self.ostrzezenia.iter().cloned().map(Value::String).collect()),
        );
        Ok(Value::Object(m))
    }

    pub fn uruchom_wszystko(&mut self) -> Result<Value, Blad> {
        self.sprawdz()?;
        let mut pliki = vec![self.dane.join(".env")];
        pliki.extend(self.pliki_env_profili()?);
        for plik in pliki {
            self.log.z_pliku(&plik);
        }
        self.usun_stare_profile()?;
        self.katalogi()?;
        self.profil_hosta()?;
        for agent in self.agenci.clone() {
            self.profil_agenta(&agent)?;
        }
        self.zasiej_skarbiec()?;
        self.klucze_api()?;
        self.impeccable()?;
        self.wszystkie_wtyczki()?;
        self.skorka()?;
        self.motywy()?;
        self.wspolne_klucze()?;
        self.kanban()?;
        self.wznow_rutyny()?;
        self.podsumowanie()
    }
}

struct BlokadaSkarbca {
    plik: PathBuf,
    tresc: String,
}

impl Drop for BlokadaSkarbca {
    fn drop(&mut self) {
        if let Ok(obecna) = fs::read_to_string(&self.plik)
            && obecna == self.tresc
        {
            let _ = fs::remove_file(&self.plik);
        }
    }
}

fn pid_zyje(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: kill(pid, 0) tylko sprawdza istnienie procesu i nie wysyła sygnału.
        let wynik = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if wynik == 0 {
            return true;
        }
        std::io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
        use windows_sys::Win32::System::Threading::{GetExitCodeProcess, OpenProcess};
        const PROCESS_QUERY_LIMITED_INFORMATION: u32 = 0x1000;
        const STILL_ACTIVE: u32 = 259;
        // SAFETY: OpenProcess zwraca uchwyt albo NULL; zamykamy go po sprawdzeniu.
        unsafe {
            let uchwyt: HANDLE = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32);
            if uchwyt.is_null() {
                return std::io::Error::last_os_error().raw_os_error() == Some(5);
            }
            let mut kod: u32 = 0;
            let ok = GetExitCodeProcess(uchwyt, &mut kod) != 0;
            CloseHandle(uchwyt);
            ok && kod == STILL_ACTIVE
        }
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

fn czytaj_strumien<R: Read + Send + 'static>(r: R, tx: mpsc::Sender<String>) {
    let mut bufor = BufReader::new(r);
    let mut linia: Vec<u8> = Vec::new();
    let mut cr = false;
    loop {
        let mut bajt = [0u8; 1];
        match bufor.read(&mut bajt) {
            Ok(0) => break,
            Ok(_) => {
                let b = bajt[0];
                if b == b'\r' || b == b'\n' {
                    if !(cr && b == b'\n') {
                        let s = String::from_utf8_lossy(&linia).into_owned();
                        if tx.send(s).is_err() {
                            return;
                        }
                        linia.clear();
                    }
                    cr = b == b'\r';
                } else {
                    linia.push(b);
                    cr = false;
                }
            }
            Err(_) => return,
        }
    }
    if !linia.is_empty() {
        let _ = tx.send(String::from_utf8_lossy(&linia).into_owned());
    }
}
