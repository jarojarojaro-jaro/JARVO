//! Wykonanie `telefon::Operacje` i `android::Sasiad` na systemie, plikach, procesach i kanale nadzorcy.

use std::cell::RefCell;
use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::OpenOptions;
use std::io::{self, BufRead, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::rc::Rc;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use chrono::Local;
use rusqlite::types::Value as SqlValue;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezki::{self, Uklad, WINDOWS};
use jarvo_fundament::sqlite;
use jarvo_fundament::system;
use jarvo_logika_instalacji::android as rdzen_android;
use jarvo_logika_instalacji::flota as rdzen_flota;
use jarvo_logika_instalacji::instalator::{self, CZAS_TUR, USTAWIENIA};
use jarvo_logika_instalacji::nadzorca;
use jarvo_logika_instalacji::pobieracz;
use jarvo_logika_instalacji::przy_uzyciu;
use jarvo_logika_instalacji::stan;
use jarvo_logika_instalacji::telefon as rdzen_telefon;
use jarvo_logika_instalacji::venvy;
use jarvo_logika_instalacji::zmiany_hosta;

/// Katalog kodu Jarva, z którego działa ta binarka (jak `instalator.APP`): najbliższy katalog nad nią z
/// `jarvo/start.py`, ścieżką z argv[0] bez rozwiązywania dowiązań.
pub(crate) fn katalog_kodu() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| system::abspath(&p).ok())
        .or_else(|| std::env::current_exe().ok())
        .unwrap_or_default();
    program
        .ancestors()
        .skip(1)
        .find(|k| k.join("jarvo").join("start.py").is_file())
        .or_else(|| program.parent())
        .map(Path::to_path_buf)
        .unwrap_or_default()
}

/// Wyjście polecenia: zwykłe strumienie procesu albo wspólny bufor (dla `status`).
#[derive(Debug, Clone)]
pub(crate) struct WyjscieStan(Rc<RefCell<WyjscieDane>>);

#[derive(Debug)]
struct WyjscieDane {
    bufor: Option<String>,
}

impl WyjscieStan {
    pub(crate) fn normal() -> Self {
        WyjscieStan(Rc::new(RefCell::new(WyjscieDane { bufor: None })))
    }

    pub(crate) fn bufor() -> Self {
        WyjscieStan(Rc::new(RefCell::new(WyjscieDane {
            bufor: Some(String::new()),
        })))
    }

    pub(crate) fn tekst(&self) -> String {
        self.0.borrow().bufor.clone().unwrap_or_default()
    }

    pub(crate) fn pisz(&self, blad: bool, tekst: &str, koniec: &str, flush: bool) -> Result<(), Blad> {
        let mut dane = self.0.borrow_mut();
        if let Some(bufor) = dane.bufor.as_mut() {
            bufor.push_str(tekst);
            bufor.push_str(koniec);
            return Ok(());
        }
        drop(dane);
        if blad {
            let mut wyjscie = io::stderr().lock();
            wyjscie.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            wyjscie.write_all(koniec.as_bytes()).map_err(Blad::bez_sciezki)?;
            if flush {
                wyjscie.flush().map_err(Blad::bez_sciezki)?;
            }
        } else {
            let mut wyjscie = io::stdout().lock();
            wyjscie.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
            wyjscie.write_all(koniec.as_bytes()).map_err(Blad::bez_sciezki)?;
            if flush {
                wyjscie.flush().map_err(Blad::bez_sciezki)?;
            }
        }
        Ok(())
    }
}

/// Wykonawca cech `telefon::Operacje<Blad>` i `android::Sasiad` dla CLI.
#[derive(Debug)]
pub(crate) struct Cli {
    u: Uklad,
    env: HashMap<String, String>,
    app: PathBuf,
    wy: WyjscieStan,
}

impl Cli {
    pub(crate) fn nowy(u: Uklad, env: HashMap<String, String>, wy: WyjscieStan) -> Self {
        Cli {
            u,
            env,
            app: katalog_kodu(),
            wy,
        }
    }

    pub(crate) fn wyjscie_tekst(&self) -> String {
        self.wy.tekst()
    }

    fn env_pary(&self) -> Vec<(String, String)> {
        self.env.iter().map(|(k, v)| (k.clone(), v.clone())).collect()
    }

    fn env_wartosc(&self, klucz: &str) -> Option<&str> {
        if WINDOWS {
            self.env
                .iter()
                .find(|(k, _)| k.eq_ignore_ascii_case(klucz))
                .map(|(_, v)| v.as_str())
        } else {
            self.env.get(klucz).map(String::as_str)
        }
    }

    fn czekaj_na_tury(&mut self) -> Result<i64, Blad> {
        let wlasna: i64 = if self.env_wartosc("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
            1
        } else {
            0
        };
        let koniec = Instant::now() + Duration::from_secs_f64(CZAS_TUR);
        let mut zglosil = false;
        loop {
            let n = instalator::aktywne_tury(&self.u) - wlasna;
            if n <= 0 {
                return Ok(0);
            }
            if Instant::now() >= koniec {
                let minuty = (CZAS_TUR / 60.0).floor() as i64;
                self.wy.pisz(
                    false,
                    &format!("Restart bramy przerwie {n} odpowiedź w toku po {minuty} min czekania (brama wznowi ją)."),
                    "\n",
                    false,
                )?;
                return Ok(n);
            }
            if !zglosil {
                let minuty = (CZAS_TUR / 60.0).floor() as i64;
                self.wy.pisz(
                    false,
                    &format!(
                        "Brama ma {n} odpowiedź agenta w toku: czekam na jej koniec przed restartem (najdłużej \
                         {minuty} min)."
                    ),
                    "\n",
                    false,
                )?;
                zglosil = true;
            }
            std::thread::sleep(Duration::from_secs_f64(5.0));
        }
    }

    fn zrestartuj_brame_cli(&mut self) -> Result<String, Blad> {
        let stan = if self.u.stan.is_dir() {
            match jarvo_kanal::status(&self.u) {
                Ok(v) if v.is_object() => Some(v),
                Ok(v) => {
                    let mut mapa = Map::new();
                    mapa.insert("stan".to_owned(), v);
                    Some(Value::Object(mapa))
                }
                Err(_) => None,
            }
        } else {
            None
        };
        if let Some(stan) = stan {
            let brama = instalator::usluga_nadzorcy(Some(&stan), "brama");
            let mapa = brama.as_object();
            let b_stan = mapa.and_then(|m| m.get("stan")).and_then(Value::as_str);
            let ma_pid = mapa.and_then(|m| m.get("pid")).is_some_and(prawdziwa);
            if (b_stan.is_none() || b_stan == Some("zatrzymana")) && !ma_pid {
                return Ok("nie_dziala".to_owned());
            }
            let wynik = (|| -> Result<(), Blad> {
                self.czekaj_na_tury()?;
                jarvo_kanal::restart(&self.u, "brama")
            })();
            return match wynik {
                Ok(()) => Ok("zrestartowana".to_owned()),
                Err(e) if nadzorca::czy_blad_nadzorcy(&e) => Ok(format!("blad: {}", nadzorca::tekst_bledu(&e))),
                Err(e) => Err(e),
            };
        }
        Ok(if nadzorca::brama_gotowa(&self.u.dane) {
            "bez_nadzorcy"
        } else {
            "nie_dziala"
        }
        .to_owned())
    }
}

fn sql_na_json(v: SqlValue) -> Value {
    match v {
        SqlValue::Null => Value::Null,
        SqlValue::Integer(i) => Value::Number(i.into()),
        SqlValue::Real(f) => serde_json::Number::from_f64(f)
            .map(Value::Number)
            .unwrap_or(Value::Null),
        SqlValue::Text(s) => Value::String(s),
        SqlValue::Blob(b) => Value::String(String::from_utf8_lossy(&b).into_owned()),
    }
}

fn sql_albo_pusty(v: SqlValue) -> Value {
    let wartosc = sql_na_json(v);
    if prawdziwa(&wartosc) {
        wartosc
    } else {
        Value::String(String::new())
    }
}

/// `prace.karty_w_toku(baza)` z `hq/plugin/prace.py`: karty `running` albo pusta lista przy braku/błędzie bazy.
fn prace_karty_w_toku(baza: &Path) -> Result<Vec<Value>, Blad> {
    if !baza.is_file() {
        return Ok(Vec::new());
    }
    let Ok(db) = sqlite::otworz_ro(baza, Duration::from_secs(2)) else {
        return Ok(Vec::new());
    };
    let wynik = (|| -> Result<Vec<Value>, rusqlite::Error> {
        let mut stmt =
            db.prepare("SELECT id, title, assignee FROM tasks WHERE status = 'running' ORDER BY started_at, id")?;
        let mut rows = stmt.query([])?;
        let mut lista = Vec::new();
        while let Some(row) = rows.next()? {
            let id: SqlValue = row.get(0)?;
            let tytul: SqlValue = row.get(1)?;
            let wykonawca: SqlValue = row.get(2)?;
            let mut mapa = Map::new();
            mapa.insert("task_id".to_owned(), sql_na_json(id));
            mapa.insert("tytul".to_owned(), sql_albo_pusty(tytul));
            mapa.insert("wykonawca".to_owned(), sql_albo_pusty(wykonawca));
            lista.push(Value::Object(mapa));
        }
        Ok(lista)
    })();
    Ok(wynik.unwrap_or_default())
}

impl rdzen_telefon::Operacje<Blad> for Cli {
    fn env_procesu(&mut self) -> Result<Value, Blad> {
        let mut mapa = Map::new();
        for (k, v) in &self.env {
            mapa.insert(k.clone(), Value::String(v.clone()));
        }
        Ok(Value::Object(mapa))
    }

    fn natywnie(&mut self) -> Result<bool, Blad> {
        Ok(przy_uzyciu::natywnie(&self.u))
    }

    fn adb(&mut self) -> Result<Option<PathBuf>, Blad> {
        let u = self.u.clone();
        rdzen_android::adb(self, &u)
    }

    fn python_hermesa(&mut self) -> Result<PathBuf, Blad> {
        rdzen_flota::python_hermesa(&self.u).map(|(_, python)| python)
    }

    fn katalog_kodu(&mut self) -> Result<PathBuf, Blad> {
        rdzen_flota::katalog_kodu(&self.u, &self.app)
    }

    fn env_floty(&mut self, python: &Path) -> Result<Vec<(String, String)>, Blad> {
        Ok(rdzen_flota::_env(&self.u, &self.env_pary(), python))
    }

    fn z_yaml(&mut self, p: &Path, sekcja: &str, klucz: &str) -> Result<String, Blad> {
        stan::z_yaml(p, sekcja, klucz)
    }

    fn zrestartuj_brame(&mut self) -> Result<String, Blad> {
        self.zrestartuj_brame_cli()
    }

    fn prace_karty_w_toku(&mut self, baza: &Path) -> Result<Vec<Value>, Blad> {
        prace_karty_w_toku(baza)
    }

    fn strftime(&mut self, fmt: &str) -> Result<String, Blad> {
        Ok(Local::now().format(fmt).to_string())
    }

    fn czas_epoch(&mut self) -> Result<f64, Blad> {
        Ok(match SystemTime::now().duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -(e.duration().as_secs_f64()),
        })
    }

    fn wypisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
        self.wy.pisz(blad, tekst, "\n", false)
    }

    fn modul_karty_w_toku(&mut self) -> Result<Vec<Value>, Blad> {
        let u = self.u.clone();
        match rdzen_telefon::karty_w_toku(self, &u)? {
            Value::Array(lista) => Ok(lista),
            _ => Ok(Vec::new()),
        }
    }

    fn modul_ustaw_w_profilach(&mut self, klucze: Value) -> Result<Vec<String>, Blad> {
        let u = self.u.clone();
        rdzen_telefon::ustaw_w_profilach(self, &u, &klucze, &mut || Ok(()))
    }

    fn modul_klucze_profili(&mut self, agenci: Option<Vec<String>>) -> Result<Value, Blad> {
        let u = self.u.clone();
        rdzen_telefon::klucze_profili(self, &u, agenci.as_deref())
    }

    fn modul_wpisy_w_profilach(&mut self, agenci: Option<Vec<String>>) -> Result<Value, Blad> {
        let u = self.u.clone();
        rdzen_telefon::wpisy_w_profilach(self, &u, agenci, &mut || Ok(()))
    }

    fn modul_restart_bramy_gdy_wolno(&mut self) -> Result<(String, String), Blad> {
        let u = self.u.clone();
        rdzen_telefon::restart_bramy_gdy_wolno(self, &u)
    }

    fn modul_restart_gdy_wolno(&mut self, co: &str) -> Result<i32, Blad> {
        let u = self.u.clone();
        rdzen_telefon::restart_gdy_wolno(self, &u, co)
    }
}

fn blad_przy_uzyciu(e: przy_uzyciu::BladOperacji) -> Blad {
    match e {
        przy_uzyciu::BladOperacji::Rdzen(b) => b,
        przy_uzyciu::BladOperacji::PrzyUzyciu(b) => Blad::komunikat(Rodzaj::Programy, b.komunikat),
    }
}

fn opis_oserror(e: &io::Error) -> String {
    match e.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => e.to_string(),
    }
}

fn czytaj_linie_stdin() -> Result<String, Blad> {
    let mut bufor = Vec::new();
    let mut wejscie = io::stdin().lock();
    wejscie.read_until(b'\n', &mut bufor).map_err(Blad::bez_sciezki)?;
    let tekst = String::from_utf8_lossy(&bufor).into_owned();
    Ok(tekst.replace("\r\n", "\n"))
}

struct SasiedziCli;

impl przy_uzyciu::Sasiedzi<przy_uzyciu::BladOperacji> for SasiedziCli {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), przy_uzyciu::BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(przy_uzyciu::BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, przy_uzyciu::BladOperacji> {
        Ok(USTAWIENIA.iter().map(|x| (*x).to_owned()).collect())
    }

    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), przy_uzyciu::BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), przy_uzyciu::BladOperacji> {
        venvy::zainstaluj::<przy_uzyciu::BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

impl rdzen_android::Sasiad for Cli {
    type Blad = Blad;
    type Urzadzenie = crate::urzadzenie::UrzadzenieCli;

    fn natywnie(&mut self, u: &Uklad) -> Result<bool, Blad> {
        Ok(przy_uzyciu::natywnie(u))
    }

    fn app_instalacji(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
        przy_uzyciu::app_instalacji(u, &self.app)
    }

    fn gotowe_narzedzie(&mut self, u: &Uklad, nazwa: &str) -> Result<Option<Value>, Blad> {
        przy_uzyciu::gotowe_narzedzie(u, nazwa, None, None, &self.app).map_err(blad_przy_uzyciu)
    }

    fn program_narzedzia(&mut self, wpis: Option<&Value>, nazwa: &str) -> Result<Option<PathBuf>, Blad> {
        przy_uzyciu::program_narzedzia(wpis, nazwa)
    }

    fn narzedzie(&mut self, u: &Uklad, nazwa: &str) -> Result<Value, rdzen_android::BladNarzedzia<Blad>> {
        let wy = self.wy.clone();
        let mut log = |tekst: &str| -> Result<(), przy_uzyciu::BladOperacji> {
            wy.pisz(false, tekst, "\n", false)
                .map_err(przy_uzyciu::BladOperacji::Rdzen)
        };
        let mut wyjscie = pobieracz::Stderr;
        let mut sasiedzi = SasiedziCli;
        let zadanie = przy_uzyciu::Zadanie {
            u,
            nazwa,
            app: None,
            platforma: None,
            app_domyslny: &self.app,
            pasek: true,
        };
        let mut przerwanie = || Ok::<(), io::Error>(());
        match przy_uzyciu::narzedzie::<przy_uzyciu::BladOperacji, SasiedziCli>(
            &zadanie,
            &mut log,
            &mut wyjscie,
            &mut sasiedzi,
            &mut przerwanie,
        ) {
            Ok(v) => Ok(v),
            Err(przy_uzyciu::BladOperacji::PrzyUzyciu(b)) => Err(rdzen_android::BladNarzedzia::PrzyUzyciu(b.komunikat)),
            Err(przy_uzyciu::BladOperacji::Rdzen(b)) => Err(rdzen_android::BladNarzedzia::Inny(b)),
        }
    }

    fn rozmiar_mb(&mut self, app: &Path, nazwa: &str) -> Result<Option<f64>, Blad> {
        przy_uzyciu::rozmiar_mb(app, nazwa, None).map_err(blad_przy_uzyciu)
    }

    fn terminal_stdin(&mut self) -> Result<bool, Blad> {
        Ok(io::stdin().is_terminal())
    }

    fn terminal_wejscie(&mut self) -> Result<bool, Blad> {
        Ok(io::stdin().is_terminal())
    }

    fn czytaj_stdin(&mut self) -> Result<String, Blad> {
        czytaj_linie_stdin()
    }

    fn czytaj_wejscie(&mut self) -> Result<String, Blad> {
        czytaj_linie_stdin()
    }

    fn wypisz(&mut self, gdzie: rdzen_android::Wyjscie, tekst: &str, koniec: &str, flush: bool) -> Result<(), Blad> {
        let blad = matches!(gdzie, rdzen_android::Wyjscie::Stderr);
        self.wy.pisz(blad, tekst, koniec, flush)
    }

    fn uklad(&mut self) -> Result<Uklad, Blad> {
        Ok(self.u.clone())
    }

    fn urzadzenie_floty(&mut self, u: &Uklad) -> Result<Option<Self::Urzadzenie>, Blad> {
        let app = przy_uzyciu::app_instalacji(u, &self.app)?;
        let p = app
            .join("profiles")
            .join("jarvo-mobile")
            .join("scripts")
            .join("urzadzenie.py");
        if !p.is_absolute() || !p.is_file() {
            return Ok(None);
        }
        Ok(Some(crate::urzadzenie::UrzadzenieCli::nowy()))
    }

    fn env_os(&mut self) -> Result<Vec<(String, String)>, Blad> {
        Ok(self.env_pary())
    }

    fn rodzaje(&mut self) -> Result<Vec<String>, Blad> {
        Ok(zmiany_hosta::RODZAJE.iter().map(|x| (*x).to_owned()).collect())
    }

    fn dopisz(&mut self, u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<Value, Blad> {
        zmiany_hosta::dopisz::<Blad>(u, rodzaj, szczegoly.clone(), &mut || Ok(()))
    }

    fn wpisy(&mut self, u: &Uklad) -> Result<Vec<Value>, Blad> {
        zmiany_hosta::wpisy(u)
    }

    fn zapomnij(&mut self, u: &Uklad, rodzaj: &str, szczegoly: &Value) -> Result<i64, Blad> {
        zmiany_hosta::zapomnij::<Blad>(u, rodzaj, szczegoly.clone(), &mut || Ok(())).map(|n| n as i64)
    }

    fn platforma(&mut self) -> Result<String, Blad> {
        sciezki::platforma(None, None)
    }

    fn krotka_sciezka(&mut self, p: &Path) -> Result<PathBuf, Blad> {
        Ok(sciezki::krotka_sciezka(p).unwrap_or_else(|| p.to_path_buf()))
    }

    fn adb(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Blad> {
        rdzen_android::adb(self, u)
    }

    fn scrcpy(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Blad> {
        rdzen_android::scrcpy(self, u)
    }

    fn katalog_adb(&mut self) -> Result<Option<PathBuf>, Blad> {
        Ok(rdzen_android::katalog_adb())
    }

    fn katalog_klucza(&mut self, u: &Uklad) -> Result<Option<PathBuf>, Blad> {
        rdzen_android::katalog_klucza(self, u)
    }

    fn klucz_wlasciciela(&mut self) -> Result<Option<PathBuf>, Blad> {
        rdzen_android::klucz_wlasciciela(self)
    }

    fn uruchom_adb(
        &mut self,
        program: &str,
        argv: &[String],
        env: &[(String, String)],
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, String), Blad> {
        rdzen_android::uruchom_adb(program, argv, env, czas, przerwanie)
    }

    fn uruchom_okno(
        &mut self,
        argv: &[String],
        kw: &rdzen_android::OknoKw,
    ) -> Result<rdzen_android::WynikOkna, rdzen_android::BladOkna<Blad>> {
        if argv.is_empty() {
            return Err(rdzen_android::BladOkna::OSError("brak programu".to_owned()));
        }
        let mut cmd = Command::new(OsStr::new(&argv[0]));
        cmd.args(&argv[1..]);
        cmd.stdin(Stdio::null());
        let log = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&kw.log)
            .map_err(|e| rdzen_android::BladOkna::OSError(opis_oserror(&e)))?;
        let log2 = log
            .try_clone()
            .map_err(|e| rdzen_android::BladOkna::OSError(opis_oserror(&e)))?;
        cmd.stdout(Stdio::from(log));
        cmd.stderr(Stdio::from(log2));
        cmd.env_clear();
        cmd.envs(kw.env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
        cmd.current_dir(&kw.cwd);
        #[cfg(windows)]
        if let Some(flagi) = kw.creationflags {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(flagi);
        }
        #[cfg(unix)]
        if kw.start_new_session {
            use std::os::unix::process::CommandExt;
            // SAFETY: pre_exec wywołuje tylko async-signal-safe setsid po fork przed exec.
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        Err(io::Error::last_os_error())
                    } else {
                        Ok(())
                    }
                });
            }
        }
        let mut dziecko = cmd
            .spawn()
            .map_err(|e| rdzen_android::BladOkna::OSError(opis_oserror(&e)))?;
        let koniec = Instant::now() + Duration::from_secs(3);
        loop {
            match dziecko.try_wait() {
                Ok(Some(status)) => {
                    return Ok(rdzen_android::WynikOkna::Zakonczyl(proces::kod(status)));
                }
                Ok(None) => {
                    if Instant::now() >= koniec {
                        return Ok(rdzen_android::WynikOkna::Czeka);
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(rdzen_android::BladOkna::Inny(Blad::bez_sciezki(e))),
            }
        }
    }
}
