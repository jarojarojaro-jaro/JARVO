//! Wykonanie `jarvo_logika_wiedzy::wiedza_cli::Operacje` natywnie: strumienie, procesy, `jarvo-kanal`, SQLite (przez
//! `indeks`), skarbiec i klient usługi wektorów. Operacje zapisu nieużywane przez te polecenia są w `Zapisy`.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, IsTerminal, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{Uklad, WINDOWS};
use jarvo_fundament::system;
use jarvo_logika_instalacji::flota;
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::srodowisko;
use jarvo_logika_wiedzy::wiedza_cli::{Operacje, Wynik};
use jarvo_skarbiec::indeks::{self, Indeks as IndeksW};
use jarvo_skarbiec::skarbiec::{self, Blokada as BlokadaW, MAX_SCIEZKI, POZA_WYSZUKIWANIEM, Skarbiec as Skarb};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::zapisy::{Zapisy, ZapisyWiedzy};

/// Środowisko polecenia (jak `instalator.Otoczenie.env`).
#[derive(Debug, Clone, Default)]
pub(crate) struct OtoczenieWiedzy {
    pub env: HashMap<String, String>,
}

/// Dokąd `op.wypisz` pisze: normalnie na stdout/stderr, dla `status(u)` przechwytuje oba strumienie do jednego bufora,
/// dla sprawdzeń nic.
#[derive(Debug)]
pub(crate) enum Wyjscie {
    Standard,
    Przechwyc { bufor: Vec<u8> },
    Cisza,
}

/// Wykonanie operacji jednego polecenia.
#[derive(Debug)]
pub(crate) struct Wykonanie<Z = ZapisyWiedzy> {
    env: HashMap<String, String>,
    wyjscie: Wyjscie,
    zapisy: Z,
    python_zastepczy: Option<PathBuf>,
}

impl<Z> Wykonanie<Z> {
    pub fn nowe(env: HashMap<String, String>, wyjscie: Wyjscie, zapisy: Z, python_zastepczy: Option<PathBuf>) -> Self {
        Self {
            env,
            wyjscie,
            zapisy,
            python_zastepczy,
        }
    }

    pub fn przechwycone(&self) -> String {
        match &self.wyjscie {
            Wyjscie::Przechwyc { bufor } => String::from_utf8_lossy(bufor).into_owned(),
            _ => String::new(),
        }
    }

    fn pisz(&mut self, tekst: &str, blad: bool, _flush: bool) -> Result<(), Blad> {
        match &mut self.wyjscie {
            Wyjscie::Standard => {
                if blad {
                    pisz_stderr(tekst)
                } else {
                    pisz_stdout(tekst)
                }
            }
            Wyjscie::Przechwyc { bufor } => {
                bufor.extend_from_slice(tekst.as_bytes());
                bufor.push(b'\n');
                Ok(())
            }
            Wyjscie::Cisza => Ok(()),
        }
    }
}

fn pisz_do(strumien: &mut dyn Write, tekst: &str) -> Result<(), Blad> {
    strumien
        .write_all(tekst.as_bytes())
        .and_then(|()| strumien.write_all(b"\n"))
        .and_then(|()| strumien.flush())
        .map_err(Blad::bez_sciezki)
}

fn pisz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stdout().lock();
    pisz_do(&mut out, tekst)
}

fn pisz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut out = io::stderr().lock();
    pisz_do(&mut out, tekst)
}

fn env_efektywne(env: &HashMap<String, String>) -> HashMap<String, String> {
    let mut mapa: HashMap<String, String> = std::env::vars().collect();
    for (k, v) in env {
        mapa.insert(k.clone(), v.clone());
    }
    mapa
}

fn katalog_kodu() -> PathBuf {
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
    let ma_kod =
        |k: &Path| k.join("jarvo").join("start.py").is_file() || k.join("vendor").join("natywne.lock.json").is_file();
    if let Some(k) = program.ancestors().skip(1).find(|k| ma_kod(k)) {
        return k.to_path_buf();
    }
    if let Ok(cwd) = std::env::current_dir()
        && let Some(k) = cwd.ancestors().find(|k| ma_kod(k))
    {
        return k.to_path_buf();
    }
    program.parent().map(Path::to_path_buf).unwrap_or_default()
}

fn katalog_aplikacji_impl(u: &Uklad) -> PathBuf {
    let biez = srodowisko::biezace(u);
    if let Some(Value::String(app)) = biez.get("app")
        && !app.is_empty()
    {
        let p = system::pathlib(OsStr::new(app.as_str()));
        if p.join("vendor").join("natywne.lock.json").is_file() || p.join("jarvo").join("start.py").is_file() {
            return p;
        }
    }
    katalog_kodu()
}

fn stan_serwisu_impl(u: &Uklad) -> (Option<Value>, String) {
    if !u.stan.is_dir() {
        return (None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned());
    }
    match jarvo_kanal::status(u) {
        Ok(stan) => {
            let stan = if stan.is_object() {
                stan
            } else {
                let mut m = Map::new();
                m.insert("stan".to_owned(), stan);
                Value::Object(m)
            };
            (Some(stan), String::new())
        }
        Err(e) => {
            let tekst = e.to_string();
            let przyciety: String = tekst.trim().chars().take(160).collect();
            let powod = if przyciety.is_empty() {
                instalator::nazwa_wyjatku_rdzenia(&e)
            } else {
                przyciety
            };
            (None, powod)
        }
    }
}

fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) | BladI::Autostart(t) => {
            Blad::komunikat(Rodzaj::System, t)
        }
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            let tekst = if tekst.is_empty() { typ } else { tekst };
            Blad::komunikat(rodzaj, tekst)
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

fn uzytkownik_systemu_impl(env: &HashMap<String, String>) -> Result<String, Blad> {
    for k in ["LOGNAME", "USER", "LNAME", "USERNAME"] {
        if let Some(v) = env.get(k)
            && !v.is_empty()
        {
            return Ok(v.clone());
        }
    }
    #[cfg(unix)]
    {
        use std::ffi::CStr;
        // SAFETY: getuid nie przyjmuje argumentów i nie modyfikuje pamięci.
        let uid = unsafe { libc::getuid() };
        // SAFETY: zerowana struktura passwd na czas wywołania getpwuid_r.
        let mut pwd: libc::passwd = unsafe { std::mem::zeroed() };
        let mut buf = vec![0u8; 4096];
        let mut wynik: *mut libc::passwd = std::ptr::null_mut();
        // SAFETY: wskaźniki na lokalne struktury i bufor o podanym rozmiarze.
        let kod = unsafe {
            libc::getpwuid_r(
                uid,
                &mut pwd,
                buf.as_mut_ptr().cast::<libc::c_char>(),
                buf.len(),
                &mut wynik,
            )
        };
        if kod == 0 && !wynik.is_null() && !pwd.pw_name.is_null() {
            // SAFETY: pw_name wskazuje napis zakończony zerem w buforze `buf`.
            let nazwa = unsafe { CStr::from_ptr(pwd.pw_name) };
            return Ok(nazwa.to_string_lossy().into_owned());
        }
        Err(Blad::komunikat(Rodzaj::BrakKlucza, "getpwuid(): uid not found"))
    }
    #[cfg(windows)]
    {
        Ok(env.get("USERNAME").cloned().unwrap_or_default())
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = env;
        Ok(String::new())
    }
}

fn uruchom_instalatora_impl(env: &HashMap<String, String>, argv: &[String]) -> Result<Wynik, Blad> {
    let Some(program) = argv.first() else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"));
    };
    let mut cmd = Command::new(program.as_str());
    cmd.args(&argv[1..]);
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let limit = jarvo_fundament::limit_czasu(20.0);
    let mut przerwanie = || Ok::<(), Blad>(());
    let mut sen = |s: f64| {
        if s.is_finite() && s > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(s));
        }
        Ok(())
    };
    let wynik = proces::wynik(&mut cmd, limit, false, None, &mut przerwanie, &mut sen)?;
    match wynik {
        Ok(Some(out)) => Ok(Wynik {
            returncode: proces::kod(out.status),
            stdout: proces::tekst(&out.stdout),
            stderr: proces::tekst(&out.stderr),
        }),
        Ok(None) => {
            let lista = format!(
                "[{}]",
                argv.iter()
                    .map(|x| system::repr_napisu(x))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            Err(Blad::komunikat(
                Rodzaj::System,
                format!("Command '{lista}' timed out after 20 seconds"),
            ))
        }
        Err(e) => Err(Blad::systemu(e, Path::new(program.as_str()))),
    }
}

fn program_bezwzgledny_impl(env: &HashMap<String, String>, nazwa: &str) -> Option<String> {
    let e = env_efektywne(env);
    let sciezka: Option<OsString> = e.get("PATH").map(|s| OsString::from(s.as_str()));
    let p = system::ktory(OsStr::new(nazwa), sciezka.as_deref())?;
    if system::isabs(p.as_os_str()) {
        Some(p.to_string_lossy().into_owned())
    } else {
        None
    }
}

fn systemowy_impl(env: &HashMap<String, String>, nazwa: &str) -> Option<String> {
    instalator::systemowy_core(nazwa, WINDOWS, &env_efektywne(env))
}

impl<Z: Zapisy<Blad>> Operacje<Blad> for Wykonanie<Z> {
    type Otoczenie = OtoczenieWiedzy;
    type KlientNadzorcy = Uklad;
    type Skarbiec = Skarb;
    type Indeks = IndeksW;
    type Klient = KlientWektorow;
    type Blokada = BlokadaW;

    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), Blad> {
        self.pisz(tekst, blad, flush)
    }

    fn python_wykonywalny(&mut self) -> Result<String, Blad> {
        match &self.python_zastepczy {
            Some(p) => Ok(tekst_sciezki(p)),
            None => Err(Blad::komunikat(
                Rodzaj::BrakPliku,
                "brak Pythona instalacji (python313 albo Hermes)",
            )),
        }
    }

    fn stdout_isatty(&mut self) -> Result<bool, Blad> {
        Ok(std::io::stdout().is_terminal())
    }

    fn uzytkownik_systemu(&mut self) -> Result<String, Blad> {
        uzytkownik_systemu_impl(&env_efektywne(&self.env))
    }

    fn env_otoczenia(&mut self, ot: &Self::Otoczenie) -> Result<Value, Blad> {
        let mut klucze: Vec<&String> = ot.env.keys().collect();
        klucze.sort();
        let mut m = Map::new();
        for k in klucze {
            if let Some(v) = ot.env.get(k) {
                m.insert(k.clone(), Value::String(v.clone()));
            }
        }
        Ok(Value::Object(m))
    }

    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
        Ok(katalog_aplikacji_impl(u))
    }

    fn hermes_python(&mut self, checkout: &Path) -> Result<PathBuf, Blad> {
        Ok(srodowisko::hermes_python(checkout))
    }

    fn stan_serwisu(&mut self, u: &Uklad, _ot: &Self::Otoczenie) -> Result<(Option<Value>, String), Blad> {
        Ok(stan_serwisu_impl(u))
    }

    fn usluga_nadzorcy(&mut self, stan: Option<&Value>, nazwa: &str) -> Result<Value, Blad> {
        Ok(instalator::usluga_nadzorcy(stan, nazwa))
    }

    fn jest_lekka(&mut self, u: &Uklad) -> Result<bool, Blad> {
        instalator::jest_lekka(u).map_err(blad_z_blad_i)
    }

    fn program_bezwzgledny(&mut self, ot: &Self::Otoczenie, nazwa: &str) -> Result<Option<String>, Blad> {
        Ok(program_bezwzgledny_impl(&ot.env, nazwa))
    }

    fn systemowy(&mut self, nazwa: &str) -> Result<Option<String>, Blad> {
        Ok(systemowy_impl(&self.env, nazwa))
    }

    fn uruchom_instalatora(&mut self, argv: &[String]) -> Result<Wynik, Blad> {
        uruchom_instalatora_impl(&self.env, argv)
    }

    fn flota_zainstaluj(&mut self, u: &Uklad, ot: &Self::Otoczenie, env: &Value) -> Result<Value, Blad> {
        self.zapisy.flota_zainstaluj(u, ot, env)
    }

    fn flota_uslugi_do_restartu(&mut self, _ot: &Self::Otoczenie, wynik: &Value) -> Result<Vec<String>, Blad> {
        Ok(flota::uslugi_do_restartu(wynik))
    }

    fn flota_potwierdz_restart_panelu(&mut self, _ot: &Self::Otoczenie, u: &Uklad, odcisk: &str) -> Result<bool, Blad> {
        flota::potwierdz_restart_panelu(u, odcisk)
    }

    fn nadzorca_klient(&mut self, _ot: &Self::Otoczenie, u: &Uklad) -> Result<Self::KlientNadzorcy, Blad> {
        Ok(u.clone())
    }

    fn nadzorca_restart(&mut self, klient: &mut Self::KlientNadzorcy, nazwa: &str) -> Result<(), Blad> {
        jarvo_kanal::restart(&*klient, nazwa)
    }

    fn wczytaj_wiedze(&mut self, _app: &Path) -> Result<(), Blad> {
        Ok(())
    }

    fn pora_kompilacji(&mut self, skarbiec: &Path, stan: &Path, teraz: f64) -> Result<bool, Blad> {
        skarbiec::pora_kompilacji(skarbiec, stan, teraz)
    }

    fn znacznik_blokady(&mut self, stan: &Path) -> Result<Option<Value>, Blad> {
        skarbiec::znacznik_blokady(stan)
    }

    fn max_sciezki(&mut self) -> Result<usize, Blad> {
        Ok(MAX_SCIEZKI)
    }

    fn poza_wyszukiwaniem(&mut self) -> Result<Vec<String>, Blad> {
        Ok(POZA_WYSZUKIWANIEM.iter().map(|s| (*s).to_owned()).collect())
    }

    fn nowy_skarbiec(&mut self, katalog: &Path, stan: &Path) -> Result<Self::Skarbiec, Blad> {
        Skarb::nowy(katalog, stan)
    }

    fn nowy_indeks(&mut self, sk: &Self::Skarbiec) -> Result<Self::Indeks, Blad> {
        IndeksW::nowy(sk.clone())
    }

    fn zamknij_indeks(&mut self, ix: &mut Self::Indeks) -> Result<(), Blad> {
        ix.zamknij();
        Ok(())
    }

    fn odswiez(&mut self, ix: &mut Self::Indeks) -> Result<Value, Blad> {
        ix.odswiez(false, &mut |tekst| {
            let _ = self.pisz(tekst, true, false);
        })
    }

    fn odswiez_pelny(&mut self, ix: &mut Self::Indeks, pelny: bool) -> Result<Value, Blad> {
        ix.odswiez(pelny, &mut |tekst| {
            let _ = self.pisz(tekst, true, false);
        })
    }

    fn porzadkuj_fts(&mut self, ix: &mut Self::Indeks) -> Result<(), Blad> {
        if let Err(e) = ix.porzadkuj_fts() {
            self.pisz(&format!("wiedza: porządki indeksu FTS5 nieudane: {e}"), true, false)?;
        }
        Ok(())
    }

    fn lint(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, Blad> {
        self.zapisy.lint(sk, ix)
    }

    fn zbuduj_index(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, Blad> {
        self.zapisy.zbuduj_index(sk, ix)
    }

    fn odswiez_listy_hubow(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<i64, Blad> {
        self.zapisy.odswiez_listy_hubow(sk, ix)
    }

    fn status(&mut self, sk: &Self::Skarbiec, ix: &mut Self::Indeks) -> Result<Value, Blad> {
        indeks::status(sk, ix, &mut |tekst| {
            let _ = self.pisz(tekst, true, false);
        })
    }

    fn blokada(&mut self, stan: &Path, czekaj_s: f64) -> Result<Self::Blokada, Blad> {
        Ok(BlokadaW::nowa(stan, czekaj_s))
    }

    fn blokada_wez(&mut self, b: &mut Self::Blokada) -> Result<bool, Blad> {
        b.wez()
    }

    fn blokada_powod(&mut self, b: &Self::Blokada) -> Result<String, Blad> {
        Ok(b.powod())
    }

    fn blokada_zwolnij(&mut self, b: &mut Self::Blokada) -> Result<(), Blad> {
        b.zwolnij()
    }

    fn nowy_klient(&mut self, stan: &Path, czas_s: Option<f64>) -> Result<Self::Klient, Blad> {
        Ok(KlientWektorow::nowy(stan, czas_s))
    }

    fn klient_dostepny(&mut self, k: &Self::Klient) -> Result<bool, Blad> {
        Ok(k.dostepny())
    }

    fn klient_zdrowie(&mut self, k: &Self::Klient) -> Result<Option<Value>, Blad> {
        Ok(k.zdrowie(None))
    }

    fn klient_blad(&mut self, k: &Self::Klient) -> Result<String, Blad> {
        Ok(k.blad())
    }

    fn klient_model(&mut self, k: &Self::Klient) -> Result<String, Blad> {
        Ok(k.model())
    }

    fn odswiez_wektory(&mut self, ix: &mut Self::Indeks, stan: &Path) -> Result<Value, Blad> {
        self.zapisy.odswiez_wektory(ix, stan)
    }

    fn opis_wektorow(&mut self, w: &Value) -> Result<String, Blad> {
        Ok(indeks::opis_wektorow(w))
    }

    fn wiedza_main(&mut self, argv: &[String]) -> Result<i32, Blad> {
        self.zapisy.wiedza_main(argv)
    }

    fn skarbiec_root(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, Blad> {
        Ok(sk.root.clone())
    }

    fn skarbiec_stan(&mut self, sk: &Self::Skarbiec) -> Result<PathBuf, Blad> {
        Ok(sk.stan.clone())
    }

    fn synchronizuj_briefy(
        &mut self,
        plik: &Path,
        znacznik: &(String, i64),
        skarbiec: &Path,
        output: &Path,
    ) -> Result<Vec<String>, Blad> {
        self.zapisy.synchronizuj_briefy(plik, znacznik, skarbiec, output)
    }
}
