//! Wykonanie `sesje_omp::Swiat` w czystym Ruście: wpisy z `hq_omp_sesje`, skrzynka, silniki, straż, paczka i mózg.

use std::collections::HashMap;
use std::ffi::OsStr;
use std::fs::{File, OpenOptions};
use std::io::{self, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::limity_resety;
use jarvo_logika_instalacji::paczka::{self, ObcaTura, Sasiad};
use jarvo_logika_instalacji::sesje_omp::{
    self as rdzen, Arg, KategoriaBledu, RpcRdzen, SesjaRdzen, Swiat, TuraRdzen, WynikPolecenia, Zrodlo,
};
use jarvo_logika_panelu::{hq_czytnik_omp, hq_omp_sesje};
use jarvo_logika_wiedzy::mozg_sesji::{self, Konfig, OpcjePrzypomnienia};
use jarvo_narzedzia::straz_omp;

use crate::limity;
use crate::ochrona;
use crate::silnik::SilnikRpc;
use crate::wiedza::WiedzaNatywna;

static PRZERWANO: AtomicBool = AtomicBool::new(false);

#[cfg(unix)]
extern "C" fn sigterm_handler(_sig: i32) {
    PRZERWANO.store(true, Ordering::SeqCst);
}

/// Błąd `Interrupted` po SIGTERM. Czekanie na zdarzenie tury kończy się nim od razu; zamykanie omp ma własne krótkie
/// limity i go nie sprawdza, bo inaczej zostawiłoby żywy proces.
pub(crate) fn sprawdz_sigterm() -> io::Result<()> {
    if PRZERWANO.load(Ordering::SeqCst) {
        Err(io::ErrorKind::Interrupted.into())
    } else {
        Ok(())
    }
}

#[derive(Clone)]
#[allow(clippy::large_enum_variant)] // obiekt Pythona: każdy wariant trzyma własny stan uchwytu
pub enum Obiekt {
    Wpis(Arc<Mutex<hq_omp_sesje::Wpis>>),
    Rpc(Arc<RpcRdzen<SwiatNatywny>>),
    Tura(Arc<TuraRdzen<SwiatNatywny>>),
    Sesja(Arc<SesjaRdzen<SwiatNatywny>>),
    Plik(Arc<Mutex<File>>),
    Proces(Arc<Mutex<Child>>),
    Mozg(Konfig),
    Silnik(Arc<SilnikRpc>),
    SilnikKlasa(String),
}

impl std::fmt::Debug for Obiekt {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Obiekt::Wpis(_) => f.write_str("Obiekt::Wpis"),
            Obiekt::Rpc(_) => f.write_str("Obiekt::Rpc"),
            Obiekt::Tura(_) => f.write_str("Obiekt::Tura"),
            Obiekt::Sesja(_) => f.write_str("Obiekt::Sesja"),
            Obiekt::Plik(_) => f.write_str("Obiekt::Plik"),
            Obiekt::Proces(_) => f.write_str("Obiekt::Proces"),
            Obiekt::Mozg(_) => f.write_str("Obiekt::Mozg"),
            Obiekt::Silnik(_) => f.write_str("Obiekt::Silnik"),
            Obiekt::SilnikKlasa(n) => f.debug_tuple("Obiekt::SilnikKlasa").field(n).finish(),
        }
    }
}

impl Obiekt {
    fn wpis_arc(&self) -> Option<Arc<Mutex<hq_omp_sesje::Wpis>>> {
        match self {
            Obiekt::Wpis(w) => Some(w.clone()),
            _ => None,
        }
    }
}

#[derive(Clone)]
pub struct SwiatNatywny {
    pub u: Uklad,
    pub env: Arc<HashMap<String, String>>,
    pub czytnik: Arc<Mutex<hq_czytnik_omp::Czytnik>>,
}

impl std::fmt::Debug for SwiatNatywny {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SwiatNatywny")
            .field("u", &self.u)
            .finish_non_exhaustive()
    }
}

impl SwiatNatywny {
    pub fn nowy(u: Uklad, env: HashMap<String, String>) -> Self {
        PRZERWANO.store(false, Ordering::SeqCst);
        SwiatNatywny {
            u,
            env: Arc::new(env),
            czytnik: Arc::new(Mutex::new(hq_czytnik_omp::Czytnik::new())),
        }
    }

    fn wiedza(&self) -> WiedzaNatywna {
        WiedzaNatywna {
            u: self.u.clone(),
            _env: self.env.clone(),
        }
    }

    fn zaleznosci(&self) -> Zaleznosci {
        Zaleznosci {
            env: self.env.clone(),
            home: self.home().unwrap_or_else(|_| PathBuf::from("/")),
        }
    }

    pub fn wg_wpisu(&self, o: &Obiekt) -> Result<Arc<Mutex<hq_omp_sesje::Wpis>>, Blad> {
        o.wpis_arc()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano wpisu sesji"))
    }
}

fn program_omp_z_env(env: &HashMap<String, String>, home: &Path) -> Option<String> {
    if let Some(v) = env.get("JARVO_OMP").filter(|v| !v.is_empty()) {
        return Some(v.clone());
    }
    let path = env.get("PATH").map(|s| OsStr::new(s.as_str()));
    if let Some(p) = system::ktory(OsStr::new("omp"), path) {
        return Some(p.to_string_lossy().into_owned());
    }
    let zapas = home.join(".local").join("bin").join("omp");
    if zapas.is_file() {
        Some(zapas.to_string_lossy().into_owned())
    } else {
        None
    }
}

/// Zależności `hq_omp_sesje` z `JARVO_OMP`/`PATH` z przekazanego słownika środowiska.
#[derive(Clone)]
struct Zaleznosci {
    env: Arc<HashMap<String, String>>,
    home: PathBuf,
}

impl std::fmt::Debug for Zaleznosci {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Zaleznosci").finish_non_exhaustive()
    }
}

impl hq_omp_sesje::Wywolania for Zaleznosci {
    fn bezpieczna(&self, surowa: &str, dom: Option<&Path>) -> Result<Option<PathBuf>, Blad> {
        hq_omp_sesje::bezpieczna(surowa, dom)
    }
    fn wpis_z(&self, klucz: &str, surowy: &Value, dom: Option<&Path>) -> Result<Option<hq_omp_sesje::Wpis>, Blad> {
        hq_omp_sesje::wpis_z(klucz, surowy, dom, self)
    }
    fn wpisy(&self, dane: &Path, dom: Option<&Path>) -> Result<Vec<(String, hq_omp_sesje::Wpis)>, Blad> {
        hq_omp_sesje::wpisy(dane, dom, self)
    }
    fn program_omp(&self) -> Result<Option<String>, Blad> {
        Ok(program_omp_z_env(&self.env, &self.home))
    }
    fn plik_sesji(&self, w: &hq_omp_sesje::Wpis) -> Result<Option<PathBuf>, Blad> {
        hq_omp_sesje::plik_sesji(w)
    }
    fn czytaj_stan(&self, w: &hq_omp_sesje::Wpis) -> Result<Value, Blad> {
        hq_omp_sesje::czytaj_stan(w)
    }
    fn zapisz_atomowo(&self, plik: &Path, dane: &Value) -> Result<(), Blad> {
        hq_omp_sesje::zapisz_atomowo(plik, dane)
    }
    fn zyje(&self, pid: &Value) -> bool {
        hq_omp_sesje::zyje(pid)
    }
    fn log(&self, w: &hq_omp_sesje::Wpis, tekst: &str) -> Result<(), Blad> {
        hq_omp_sesje::log(w, tekst)
    }
    fn czekajace(&self, w: &hq_omp_sesje::Wpis) -> Result<Vec<PathBuf>, Blad> {
        hq_omp_sesje::czekajace(w)
    }
    fn ostatni_ruch_s(&self, w: &hq_omp_sesje::Wpis) -> Result<f64, Blad> {
        hq_omp_sesje::ostatni_ruch_s(w, self)
    }
    fn terminal_w_tle(&self, pid: &Value, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<bool, Blad> {
        hq_omp_sesje::terminal_w_tle(pid, przerwanie)
    }
    fn dzierzawa(
        &self,
        w: &hq_omp_sesje::Wpis,
        pamiec: f64,
        teraz_monotonic: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<bool>, Blad> {
        hq_omp_sesje::dzierzawa(w, pamiec, teraz_monotonic, przerwanie, self)
    }
    fn blokada_zajeta(&self, w: &hq_omp_sesje::Wpis) -> Result<bool, Blad> {
        hq_omp_sesje::blokada_zajeta(w)
    }
    fn proces_skrzynki(&self, w: &hq_omp_sesje::Wpis, s: Option<&Value>) -> Result<Option<Value>, Blad> {
        hq_omp_sesje::proces_skrzynki(w, s, self)
    }
    fn w_tle(&self, w: &hq_omp_sesje::Wpis) -> Result<Vec<Value>, Blad> {
        hq_omp_sesje::w_tle(w, self)
    }
    fn proces_tury(
        &self,
        w: &hq_omp_sesje::Wpis,
        pid: &Value,
        silnik: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<bool, Blad> {
        hq_omp_sesje::proces_tury(w, pid, silnik, przerwanie)
    }
    fn stan(
        &self,
        w: &hq_omp_sesje::Wpis,
        teraz_monotonic: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, Blad> {
        hq_omp_sesje::stan(w, teraz_monotonic, przerwanie, self)
    }
    fn sygnal(
        &self,
        w: &hq_omp_sesje::Wpis,
        pid: &Value,
        sig: i64,
        kto: &str,
        dlaczego: &str,
        grupa: bool,
    ) -> Result<bool, Blad> {
        hq_omp_sesje::sygnal(w, pid, sig, kto, dlaczego, grupa)
    }
    fn podsumowanie_sesji(&self, w: &hq_omp_sesje::Wpis) -> Result<Value, Blad> {
        hq_omp_sesje::podsumowanie_sesji(w, self)
    }
    fn silnik_skrzynki(&self, w: &hq_omp_sesje::Wpis) -> Result<Value, Blad> {
        hq_omp_sesje::silnik_skrzynki(w)
    }
    fn zapisz_silnik(&self, w: &hq_omp_sesje::Wpis, zmiany: &Value) -> Result<Value, Blad> {
        hq_omp_sesje::zapisz_silnik(w, zmiany, self)
    }
    fn obudz(&self, w: &hq_omp_sesje::Wpis) -> Result<(), Blad> {
        hq_omp_sesje::obudz(w)
    }
    fn opcje_skrzynki(&self, w: &hq_omp_sesje::Wpis) -> Result<Value, Blad> {
        hq_omp_sesje::opcje_skrzynki(w)
    }
    fn model_skrzynki(&self, w: &hq_omp_sesje::Wpis) -> Result<String, Blad> {
        hq_omp_sesje::model_skrzynki(w)
    }
    fn myslenie_z_argumentow(&self, arg: &[String]) -> String {
        hq_omp_sesje::myslenie_z_argumentow(arg)
    }
    fn nazwa_komendy(&self, nazwa: &str, w: Option<&hq_omp_sesje::Wpis>) -> Result<String, Blad> {
        hq_omp_sesje::nazwa_komendy(nazwa, w)
    }
    fn wyslij(
        &self,
        w: &hq_omp_sesje::Wpis,
        tekst: &str,
        klucz: &str,
        media: &[String],
        dodatki: &Map<String, Value>,
    ) -> Result<Value, Blad> {
        hq_omp_sesje::wyslij(w, tekst, klucz, media, dodatki, self)
    }
}

fn arg_wartosc<O>(arg: &Arg<O>) -> Result<Value, Blad> {
    match arg {
        Arg::Value(v) => Ok(v.clone()),
        Arg::Sciezka(p) => Ok(Value::String(p.to_string_lossy().into_owned())),
        Arg::Obiekt(_) => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano wartości")),
    }
}

fn arg_tekst<O>(arg: &Arg<O>) -> Result<String, Blad> {
    let v = arg_wartosc(arg)?;
    Ok(if v.is_null() { String::new() } else { tekst_pythona(&v) })
}

fn arg_liczba<O>(arg: &Arg<O>) -> Result<i64, Blad> {
    let v = arg_wartosc(arg)?;
    Ok(match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::Bool(b) => i64::from(b),
        Value::String(s) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    })
}

fn arg_f64<O>(arg: &Arg<O>) -> Result<f64, Blad> {
    let v = arg_wartosc(arg)?;
    Ok(match v {
        Value::Number(n) => n.as_f64().unwrap_or(0.0),
        Value::Bool(b) => {
            if b {
                1.0
            } else {
                0.0
            }
        }
        Value::String(s) => s.trim().parse::<f64>().unwrap_or(0.0),
        _ => 0.0,
    })
}

fn arg_sciezka<O>(arg: &Arg<O>) -> Result<PathBuf, Blad> {
    match arg {
        Arg::Sciezka(p) => Ok(p.clone()),
        Arg::Value(Value::String(s)) => Ok(PathBuf::from(s.as_str())),
        Arg::Value(Value::Null) => Ok(PathBuf::new()),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano ścieżki")),
    }
}

fn arg_obiekt(arg: &Arg<Obiekt>) -> Result<Obiekt, Blad> {
    match arg {
        Arg::Obiekt(o) => Ok(o.clone()),
        _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano obiektu")),
    }
}

fn arg_opcjonalna_sciezka<O>(arg: &Arg<O>) -> Result<Option<PathBuf>, Blad> {
    let v = arg_wartosc(arg)?;
    if v.is_null() {
        return Ok(None);
    }
    let s = tekst_pythona(&v);
    if s.is_empty() {
        Ok(None)
    } else {
        Ok(Some(PathBuf::from(s)))
    }
}

fn wpis_pole(w: &hq_omp_sesje::Wpis, nazwa: &str) -> Value {
    match nazwa {
        "klucz" => Value::String(w.klucz.clone()),
        "nazwa" => Value::String(w.nazwa.clone()),
        "skrzynka" => w
            .skrzynka
            .as_ref()
            .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
        "sesje" => w
            .sesje
            .as_ref()
            .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
        "sesja" => Value::String(w.sesja.clone()),
        "cwd" => w
            .cwd
            .as_ref()
            .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())),
        "omp_arg" => Value::Array(w.omp_arg.iter().cloned().map(Value::String).collect()),
        "czat" => Value::String(w.czat.clone()),
        "watek" => Value::String(w.watek.clone()),
        "opis" => Value::String(w.opis.clone()),
        "kolejnosc" => Value::from(w.kolejnosc),
        "potwierdzenia" => Value::Bool(w.potwierdzenia),
        "zamykaj_bezczynna_min" => Value::from(w.zamykaj_bezczynna_min),
        "pobierz_linki" => Value::Array(w.pobierz_linki.iter().cloned().map(Value::String).collect()),
        "przed_tura" => Value::Array(w.przed_tura.iter().cloned().map(Value::String).collect()),
        "na_start" => Value::Array(w.na_start.iter().cloned().map(Value::String).collect()),
        "wiedza" => w.wiedza.clone(),
        "tozsamosc" => w.tozsamosc.clone(),
        "silniki" => w.silniki.clone(),
        "blad" => Value::String(w.blad.clone()),
        "nowe" | "zrobione" | "bledy" | "wycofane" | "tura" | "komendy" | "blokada" | "plik_stanu" => {
            let Some(sk) = &w.skrzynka else {
                return Value::Null;
            };
            let nazwa_pliku = match nazwa {
                "blokada" => "sesja.lock",
                "plik_stanu" => "stan.json",
                inne => inne,
            };
            Value::String(sk.join(nazwa_pliku).to_string_lossy().into_owned())
        }
        _ => Value::Null,
    }
}

impl Swiat for SwiatNatywny {
    type Blad = Blad;
    type Obiekt = Obiekt;

    fn wywolaj(
        &self,
        zrodlo: Zrodlo,
        funkcja: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Value, Blad> {
        match zrodlo {
            Zrodlo::Rdzen => self.rdzen_wywolaj(funkcja, &argumenty, kwargs.as_ref()),
            Zrodlo::Czytnik => self.czytnik_wywolaj(funkcja, &argumenty),
            Zrodlo::Ochrona => match funkcja {
                "utajnij_krok" => {
                    let tekst = arg_tekst(&argumenty[0])?;
                    Ok(Value::String(ochrona::utajnij_krok(&tekst)))
                }
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
            },
            Zrodlo::Limity => match funkcja {
                "_procent" => {
                    let amount = arg_wartosc(&argumenty[0])?;
                    Ok(limity::procent(&amount).map(Value::from).unwrap_or(Value::Null))
                }
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
            },
            Zrodlo::Silniki => match funkcja {
                "wybierz" => {
                    let w = arg_obiekt(&argumenty[0])?;
                    let nazwa = if argumenty.len() > 1 {
                        arg_tekst(&argumenty[1])?
                    } else {
                        String::new()
                    };
                    let nazwa = if nazwa.is_empty() {
                        let wpis = self.wg_wpisu(&w)?;
                        let wpis = wpis.lock().unwrap_or_else(|e| e.into_inner());
                        hq_omp_sesje::silnik_skrzynki(&wpis)?
                            .get("silnik")
                            .and_then(Value::as_str)
                            .unwrap_or("omp")
                            .to_owned()
                    } else {
                        nazwa
                    };
                    if hq_omp_sesje::SILNIKI.contains(&nazwa.as_str()) && nazwa != "omp" {
                        Ok(Value::String(nazwa))
                    } else {
                        Ok(Value::String("omp".to_owned()))
                    }
                }
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
            },
            Zrodlo::Mozg => self.mozg_wywolaj(funkcja, &argumenty, kwargs.as_ref()),
            Zrodlo::Straz => self.straz_wywolaj(funkcja, &argumenty),
            Zrodlo::Paczka => self.paczka_wywolaj(funkcja, &argumenty),
            Zrodlo::So => self.so_wywolaj(funkcja, &argumenty),
        }
    }

    fn wywolaj_obiekt(
        &self,
        zrodlo: Zrodlo,
        funkcja: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        _kwargs: Option<Value>,
    ) -> Result<Option<Self::Obiekt>, Blad> {
        match (zrodlo, funkcja) {
            (Zrodlo::Mozg, "konfig") => {
                let w = arg_obiekt(&argumenty[0])?;
                let wpis = self.wg_wpisu(&w)?;
                let wpis = wpis.lock().unwrap_or_else(|e| e.into_inner());
                let cfg = mozg_sesji::konfig(Some(&wpis.wiedza), wpis.skrzynka.as_deref(), &wpis.klucz)?;
                Ok(cfg.map(Obiekt::Mozg))
            }
            (Zrodlo::Silniki, "wybierz") => {
                let w = arg_obiekt(&argumenty[0])?;
                let nazwa = if argumenty.len() > 1 {
                    arg_tekst(&argumenty[1])?
                } else {
                    String::new()
                };
                let nazwa = if nazwa.is_empty() {
                    let wpis = self.wg_wpisu(&w)?;
                    let wpis = wpis.lock().unwrap_or_else(|e| e.into_inner());
                    hq_omp_sesje::silnik_skrzynki(&wpis)?
                        .get("silnik")
                        .and_then(Value::as_str)
                        .unwrap_or("omp")
                        .to_owned()
                } else {
                    nazwa
                };
                let klasa = if nazwa == "grok" || nazwa == "agy" {
                    nazwa
                } else {
                    "omp".to_owned()
                };
                Ok(Some(Obiekt::SilnikKlasa(klasa)))
            }
            _ => Ok(None),
        }
    }

    fn atrybut(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Value, Blad> {
        match obiekt {
            Obiekt::Wpis(w) => {
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(wpis_pole(&w, nazwa))
            }
            Obiekt::Rpc(r) => match nazwa {
                "argumenty" => Ok(Value::Array(r.argumenty().into_iter().map(Value::String).collect())),
                "odcisk" => Ok(r.odcisk()),
                "sekrety" => Ok(r.sekrety()),
                "myslenie" => Ok(Value::String(r.myslenie())),
                "fast" => Ok(r.fast().map_or(Value::Null, Value::Bool)),
                "pid" => Ok(r.pid().map_or(Value::Null, Value::from)),
                "od" => Ok(Value::from(r.od())),
                "nazwa" => Ok(Value::String("omp".to_owned())),
                "dopiski" => Ok(Value::Bool(true)),
                "straz_limitu" => Ok(Value::Bool(true)),
                "w" => Ok(Value::Null),
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            },
            Obiekt::Silnik(s) => s.atrybut(nazwa),
            Obiekt::Tura(t) => t_atrybut(t, nazwa),
            Obiekt::Sesja(s) => {
                let st = s.stan.lock().unwrap_or_else(|e| e.into_inner());
                match nazwa {
                    "model" => Ok(Value::String(st.model.clone())),
                    "okno" => Ok(Value::from(st.okno)),
                    "myslenie" => Ok(Value::String(st.myslenie.clone())),
                    "fast" => Ok(st.fast.map_or(Value::Null, Value::Bool)),
                    "ruch" => Ok(Value::from(st.ruch)),
                    "bezczynna_s" => Ok(Value::from(st.bezczynna_s)),
                    _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
                }
            }
            Obiekt::Mozg(_) => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            Obiekt::Plik(_) | Obiekt::Proces(_) | Obiekt::SilnikKlasa(_) => {
                Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa))
            }
        }
    }

    fn atrybut_opcjonalny(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Option<Value>, Blad> {
        match self.atrybut(obiekt, nazwa) {
            Ok(v) => Ok(Some(v)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            }) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn atrybut_obiekt(&self, obiekt: &Self::Obiekt, nazwa: &str) -> Result<Option<Self::Obiekt>, Blad> {
        match obiekt {
            Obiekt::Sesja(s) => match nazwa {
                "w" => Ok(Some(s.w.clone())),
                "rpc" => Ok(s.stan.lock().unwrap_or_else(|e| e.into_inner()).rpc.clone()),
                "tura" => Ok(s.stan.lock().unwrap_or_else(|e| e.into_inner()).tura.clone()),
                _ => Ok(None),
            },
            Obiekt::Tura(t) => {
                let st = t.stan.lock().unwrap_or_else(|e| e.into_inner());
                match nazwa {
                    "rpc_tury" => Ok(st.rpc_tury.clone()),
                    "s" => Ok(Some(st.s.clone())),
                    "w" => Ok(Some(st.w.clone())),
                    "f" => Ok(st.f.clone()),
                    _ => Ok(None),
                }
            }
            Obiekt::Rpc(r) => match nazwa {
                "w" => Ok(Some(r.w_obiekt().clone())),
                _ => Ok(None),
            },
            _ => Ok(None),
        }
    }

    fn atrybut_zrodla(&self, zrodlo: Zrodlo, nazwa: &str) -> Result<Value, Blad> {
        match (zrodlo, nazwa) {
            (Zrodlo::So, "LIMIT_ZAPAS_S") => Ok(Value::from(rdzen::LIMIT_ZAPAS_S)),
            (Zrodlo::So, "BEZCZYNNA_S") => Ok(Value::from(rdzen::BEZCZYNNA_S)),
            (Zrodlo::So, "PODAGENCI_SPRAWDZ_S") => Ok(Value::from(rdzen::PODAGENCI_SPRAWDZ_S)),
            (Zrodlo::So, "PODAGENCI_RUCH_S") => Ok(Value::from(rdzen::PODAGENCI_RUCH_S)),
            (Zrodlo::Rdzen, "W_TLE_S") => Ok(Value::from(hq_omp_sesje::W_TLE_S)),
            (Zrodlo::Limity, "OKNA") => Ok(Value::Array(
                limity::OKNA.iter().map(|s| Value::String((*s).to_owned())).collect(),
            )),
            (Zrodlo::Limity, "NAZWY") => Ok(limity::nazwy_json()),
            (Zrodlo::Silniki, "REJESTR") => {
                let mut m = Map::new();
                m.insert("grok".to_owned(), Value::Bool(true));
                m.insert("agy".to_owned(), Value::Bool(true));
                Ok(Value::Object(m))
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }

    fn ustaw_atrybut(&self, obiekt: &Self::Obiekt, nazwa: &str, wartosc: Arg<Self::Obiekt>) -> Result<(), Blad> {
        match obiekt {
            Obiekt::Rpc(r) => match nazwa {
                "myslenie" => {
                    r.ustaw_myslenie(&arg_tekst(&wartosc)?);
                    Ok(())
                }
                "fast" => {
                    let v = arg_wartosc(&wartosc)?;
                    r.ustaw_fast(if v.is_null() { None } else { Some(prawdziwa(&v)) });
                    Ok(())
                }
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            },
            Obiekt::Silnik(s) => s.ustaw_atrybut(nazwa, wartosc),
            Obiekt::Tura(t) => {
                let mut st = t.stan.lock().unwrap_or_else(|e| e.into_inner());
                match nazwa {
                    "obce_do" => st.obce_do = arg_liczba(&wartosc)?,
                    "prompt_id" => {
                        let v = arg_wartosc(&wartosc)?;
                        st.prompt_id = if v.is_null() { None } else { Some(tekst_pythona(&v)) };
                    }
                    "blad" => st.blad = arg_tekst(&wartosc)?,
                    "odpowiedz" => st.odpowiedz = arg_tekst(&wartosc)?,
                    "limit_do" => {
                        let v = arg_wartosc(&wartosc)?;
                        st.limit_do = if v.is_null() {
                            None
                        } else {
                            Some(arg_f64(&Arg::<Obiekt>::Value(v))?)
                        };
                    }
                    _ => return Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
                }
                Ok(())
            }
            Obiekt::Sesja(s) => {
                let mut st = s.stan.lock().unwrap_or_else(|e| e.into_inner());
                match nazwa {
                    "rpc" => {
                        let _ = arg_wartosc(&wartosc)?;
                        st.rpc = None;
                    }
                    "model" => st.model = arg_tekst(&wartosc)?,
                    "myslenie" => st.myslenie = arg_tekst(&wartosc)?,
                    "fast" => {
                        let v = arg_wartosc(&wartosc)?;
                        st.fast = if v.is_null() { None } else { Some(prawdziwa(&v)) };
                    }
                    _ => return Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
                }
                Ok(())
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }

    fn wywolaj_metode(
        &self,
        obiekt: &Self::Obiekt,
        nazwa: &str,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Value, Blad> {
        match obiekt {
            Obiekt::Wpis(w) => match nazwa {
                "katalogi" => {
                    let w = w.lock().unwrap_or_else(|e| e.into_inner());
                    if let Some(sk) = &w.skrzynka {
                        for k in ["nowe", "zrobione", "bledy", "tura", "komendy"] {
                            let p = sk.join(k);
                            std::fs::create_dir_all(&p).map_err(|e| Blad::systemu(e, &p))?;
                        }
                        let p = sk.join("komendy").join("zrobione");
                        std::fs::create_dir_all(&p).map_err(|e| Blad::systemu(e, &p))?;
                    }
                    Ok(Value::Null)
                }
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            },
            Obiekt::Rpc(r) => match nazwa {
                "wyslij" => {
                    let typ = arg_tekst(&argumenty[0])?;
                    let pola = kwargs.unwrap_or(Value::Null);
                    Ok(Value::String(r.wyslij(&typ, pola)?))
                }
                "nastepne" => {
                    let czas = arg_f64(&argumenty[0])?;
                    let e = r.nastepne(czas, &mut sprawdz_sigterm)?;
                    Ok(e.unwrap_or(Value::Null))
                }
                "bledy" => Ok(Value::String(r.bledy(self, &mut || Ok(()))?)),
                "sygnal" => {
                    let sig = arg_liczba(&argumenty[0])? as i32;
                    let kto = arg_tekst(&argumenty[1])?;
                    let dlaczego = arg_tekst(&argumenty[2])?;
                    r.sygnal(self, sig, &kto, &dlaczego)?;
                    Ok(Value::Null)
                }
                "kod" => Ok(Value::from(r.kod(self, &mut || Ok(()))?)),
                "zamknij" => {
                    let szybko = argumenty.first().map(prawdziwa_arg).unwrap_or(false);
                    let dlaczego = argumenty
                        .get(1)
                        .map(arg_tekst)
                        .transpose()?
                        .unwrap_or_else(|| "koniec pracy skrzynki".to_owned());
                    r.zamknij(self, szybko, &dlaczego, &mut || Ok(()))?;
                    Ok(Value::Null)
                }
                "ramka" => {
                    let d = arg_wartosc(&argumenty[0])?;
                    r.ramka(&d)?;
                    Ok(Value::Null)
                }
                "linia_modelu" => Ok(Value::String(String::new())),
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            },
            Obiekt::Silnik(s) => s.wywolaj_metode(self, nazwa, &argumenty, kwargs),
            Obiekt::Tura(t) => self.tura_metoda(t, nazwa, &argumenty, kwargs),
            Obiekt::Sesja(s) => match nazwa {
                "petla" => Ok(Value::from(s.petla(self, obiekt)?)),
                _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
            },
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }

    fn wywolaj_metode_obiekt(
        &self,
        _obiekt: &Self::Obiekt,
        _nazwa: &str,
        _argumenty: Vec<Arg<Self::Obiekt>>,
        _kwargs: Option<Value>,
    ) -> Result<Option<Self::Obiekt>, Blad> {
        Ok(None)
    }

    fn wywolaj_callable(
        &self,
        _callable: &Self::Obiekt,
        _argumenty: Vec<Arg<Self::Obiekt>>,
        _kwargs: Option<Value>,
    ) -> Result<Value, Blad> {
        Ok(Value::Null)
    }

    fn wywolaj_callable_obiekt(
        &self,
        callable: &Self::Obiekt,
        argumenty: Vec<Arg<Self::Obiekt>>,
        kwargs: Option<Value>,
    ) -> Result<Self::Obiekt, Blad> {
        match callable {
            Obiekt::SilnikKlasa(nazwa) => {
                let w = arg_obiekt(&argumenty[0])?;
                let wznow = kwargs
                    .as_ref()
                    .and_then(|v| v.get("wznow"))
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                if nazwa.as_str() == "omp" {
                    let r = RpcRdzen::nowy(self, &w)?;
                    Ok(Obiekt::Rpc(Arc::new(r)))
                } else {
                    let s = SilnikRpc::nowy(self, w, nazwa.as_str(), wznow)?;
                    Ok(Obiekt::Silnik(Arc::new(s)))
                }
            }
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "obiekt nie jest wywoływalny")),
        }
    }

    fn regex_fullmatch_zrodla(&self, zrodlo: Zrodlo, nazwa: &str, tekst: &str) -> Result<bool, Blad> {
        let wzor = match (zrodlo, nazwa) {
            (Zrodlo::Rdzen, "KLUCZ_RE") => hq_omp_sesje::KLUCZ_WZOR,
            (Zrodlo::Rdzen, "TURA_RE") => hq_omp_sesje::TURA_WZOR,
            _ => return Ok(false),
        };
        let re = regex::Regex::new(&format!(r"\A(?:{wzor})\z"))
            .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
        Ok(re.is_match(tekst))
    }

    fn wpisy_obiekty(&self, dane: &Path) -> Result<Vec<(String, Self::Obiekt)>, Blad> {
        let home = self.home()?;
        let z = self.zaleznosci();
        let wpisy = hq_omp_sesje::wpisy(dane, Some(&home), &z)?;
        Ok(wpisy
            .into_iter()
            .map(|(k, w)| (k, Obiekt::Wpis(Arc::new(Mutex::new(w)))))
            .collect())
    }

    fn rpc_nowy(&self, w: &Self::Obiekt) -> Result<Self::Obiekt, Blad> {
        Ok(Obiekt::Rpc(Arc::new(RpcRdzen::nowy(self, w)?)))
    }

    fn tura_nowa(
        &self,
        sesja: &Self::Obiekt,
        partia: &[(PathBuf, Value)],
        gdzie: Option<(String, String)>,
    ) -> Result<Self::Obiekt, Blad> {
        Ok(Obiekt::Tura(Arc::new(TuraRdzen::nowy(
            self,
            sesja,
            partia.to_vec(),
            gdzie,
        )?)))
    }

    fn sesja_nowa(&self, w: &Self::Obiekt) -> Result<Self::Obiekt, Blad> {
        Ok(Obiekt::Sesja(Arc::new(SesjaRdzen::nowy(self, w)?)))
    }

    fn sesja_czekaj_na_limit(&self, sesja: &Self::Obiekt) -> Result<Option<f64>, Blad> {
        match sesja {
            Obiekt::Sesja(s) => s.czekaj_na_limit(self),
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano sesji")),
        }
    }

    fn sesja_oddaj(&self, sesja: &Self::Obiekt, tura: &Self::Obiekt, tekst: &str) -> Result<(), Blad> {
        match sesja {
            Obiekt::Sesja(s) => s.oddaj(self, tura, tekst),
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano sesji")),
        }
    }

    fn tura_otworz_plik(&self, tura: &Self::Obiekt, sciezka: &Path) -> Result<(), Blad> {
        let Obiekt::Tura(t) = tura else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano tury"));
        };
        let plik = OpenOptions::new()
            .create(true)
            .append(true)
            .open(sciezka)
            .map_err(|e| Blad::systemu(e, sciezka))?;
        let mut st = t.stan.lock().unwrap_or_else(|e| e.into_inner());
        st.f = Some(Obiekt::Plik(Arc::new(Mutex::new(plik))));
        Ok(())
    }

    fn tura_zamknij_plik(&self, tura: &Self::Obiekt) -> Result<(), Blad> {
        if let Obiekt::Tura(t) = tura {
            let mut st = t.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.f = None;
        }
        Ok(())
    }

    fn tura_zwolnij_blokady(&self, tura: &Self::Obiekt) -> Result<(), Blad> {
        if let Obiekt::Tura(t) = tura {
            t.zwolnij_blokady();
        }
        Ok(())
    }

    fn pisarz_zapisz(&self, plik: &Self::Obiekt, tekst: &str) -> Result<(), Blad> {
        let Obiekt::Plik(p) = plik else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano pliku"));
        };
        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
        p.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        p.flush().map_err(Blad::bez_sciezki)
    }

    fn uruchom_w_tle_przygotuj(&self, tura: &Self::Obiekt, nazwa: &str, m: &Value) -> Result<(), Blad> {
        let Obiekt::Tura(t) = tura else {
            return Ok(());
        };
        let t = t.clone();
        let sw = self.clone();
        let nazwa = nazwa.to_owned();
        let m = m.clone();
        thread::spawn(move || {
            let _ = t.przygotuj(&sw, &nazwa, &m);
        });
        Ok(())
    }

    fn uruchom_w_tle_po_kompresji(&self, tura: &Self::Obiekt) -> Result<(), Blad> {
        let Obiekt::Tura(t) = tura else {
            return Ok(());
        };
        let t = t.clone();
        let sw = self.clone();
        thread::spawn(move || {
            let _ = t.po_kompresji_start(&sw);
        });
        Ok(())
    }

    fn uruchom_w_tle_odswiez(&self, plik: &Path) -> Result<(), Blad> {
        let sw = self.clone();
        let plik = plik.to_path_buf();
        thread::spawn(move || {
            let _ = rdzen::odswiez_uzycie(&sw, &plik);
        });
        Ok(())
    }

    fn resety_limitow(&self, raporty: &Value) -> Vec<Value> {
        limity_resety::zapisz(&limity_resety::plik(&self.u.dane), raporty, || {
            let program = program_omp_z_env(&self.env, &self.home().ok()?)?;
            let argv = [program.as_str(), "usage", "--history", "--json", "--days", "7"].map(str::to_owned);
            let r = self.uruchom_polecenie(&argv, Some(45.0), true, &[]).ok()?;
            jarvo_fundament::json::loads(&r.stdout).ok()
        })
    }

    fn uruchom_polecenie(
        &self,
        argv: &[String],
        timeout: Option<f64>,
        stdin_devnull: bool,
        env_dodatki: &[(String, String)],
    ) -> Result<WynikPolecenia, Blad> {
        let Some(program) = argv.first() else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"));
        };
        let mut cmd = Command::new(program.as_str());
        cmd.args(&argv[1..]);
        for (k, v) in self.env.iter() {
            cmd.env(k, v);
        }
        for (k, v) in env_dodatki {
            cmd.env(k, v);
        }
        if stdin_devnull {
            cmd.stdin(Stdio::null());
        }
        let limit = match timeout {
            None => Duration::MAX,
            Some(s) if s.is_finite() && s > 0.0 => Duration::try_from_secs_f64(s).unwrap_or(Duration::MAX),
            Some(_) => Duration::ZERO,
        };
        let mut przerwanie = || sprawdz_sigterm().map_err(Blad::bez_sciezki);
        let mut sen = |s: f64| proces::spij::<Blad>(s);
        let wynik = proces::wynik::<Blad>(&mut cmd, limit, false, None, &mut przerwanie, &mut sen)?;
        match wynik {
            Ok(Some(output)) => Ok(WynikPolecenia {
                kod: proces::kod(output.status),
                stdout: proces::tekst(&output.stdout),
                stderr: proces::tekst(&output.stderr),
            }),
            Ok(None) => Err(Blad::komunikat(
                Rodzaj::Timeout,
                format!(
                    "Command '{}' timed out after {} seconds",
                    argv.join(" "),
                    timeout.unwrap_or(0.0)
                ),
            )),
            Err(e) => Err(Blad::systemu(e, Path::new(program.as_str()))),
        }
    }

    fn popen_terminal(&self, argv: &[String], cwd: &Path, dodatki: &[(String, String)]) -> Result<Self::Obiekt, Blad> {
        let Some(program) = argv.first() else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"));
        };
        let mut cmd = Command::new(program.as_str());
        cmd.args(&argv[1..]).current_dir(cwd);
        for (k, v) in self.env.iter() {
            cmd.env(k, v);
        }
        for (k, v) in dodatki {
            cmd.env(k, v);
        }
        let child = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(program.as_str())))?;
        Ok(Obiekt::Proces(Arc::new(Mutex::new(child))))
    }

    fn proc_pid(&self, proc: &Self::Obiekt) -> Result<i64, Blad> {
        let Obiekt::Proces(p) = proc else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano procesu"));
        };
        let p = p.lock().unwrap_or_else(|e| e.into_inner());
        Ok(i64::from(p.id()))
    }

    fn proc_czekaj_terminal(&self, proc: &Self::Obiekt) -> Result<i32, Blad> {
        let Obiekt::Proces(p) = proc else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano procesu"));
        };
        let mut p = p.lock().unwrap_or_else(|e| e.into_inner());
        #[cfg(unix)]
        let stary = {
            // SAFETY: ustawiamy ignorowanie SIGINT na czas czekania i przywracamy poprzedni uchwyt.
            unsafe { libc::signal(libc::SIGINT, libc::SIG_IGN) }
        };
        #[cfg(not(unix))]
        let _ = &p;
        let status = loop {
            match p.wait() {
                Ok(s) => break s,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => {
                    #[cfg(unix)]
                    // SAFETY: przywracamy zapisany poprzedni uchwyt SIGINT.
                    unsafe {
                        libc::signal(libc::SIGINT, stary);
                    }
                    return Err(Blad::bez_sciezki(e));
                }
            }
        };
        #[cfg(unix)]
        // SAFETY: przywracamy zapisany poprzedni uchwyt SIGINT.
        unsafe {
            libc::signal(libc::SIGINT, stary);
        }
        Ok(proces::kod(status))
    }

    fn uruchom_skrzynke_tlo(&self, argv: &[String], cwd: &Path) -> Result<(), Blad> {
        let Some(program) = argv.first() else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"));
        };
        let mut cmd = Command::new(program.as_str());
        cmd.args(&argv[1..])
            .current_dir(cwd)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        for (k, v) in self.env.iter() {
            cmd.env(k, v);
        }
        #[cfg(unix)]
        {
            use std::os::unix::process::CommandExt;
            // SAFETY: w procesie potomnym wołamy setsid, żeby skrzynka miała własną sesję (jak start_new_session).
            unsafe {
                cmd.pre_exec(|| {
                    if libc::setsid() == -1 {
                        return Err(io::Error::last_os_error());
                    }
                    Ok(())
                });
            }
        }
        cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(program.as_str())))?;
        Ok(())
    }

    fn pisz(&self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stdout().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)
    }

    fn pisz_linie(&self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stdout().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.write_all(b"\n").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)
    }

    fn pisz_bledy(&self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stderr().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)
    }

    fn pisz_bledy_linie(&self, tekst: &str) -> Result<(), Blad> {
        let mut out = io::stderr().lock();
        out.write_all(tekst.as_bytes()).map_err(Blad::bez_sciezki)?;
        out.write_all(b"\n").map_err(Blad::bez_sciezki)?;
        out.flush().map_err(Blad::bez_sciezki)
    }

    fn stdin_read(&self) -> Result<String, Blad> {
        let mut s = String::new();
        io::stdin().read_to_string(&mut s).map_err(Blad::bez_sciezki)?;
        Ok(s)
    }

    fn stdin_isatty(&self) -> Result<bool, Blad> {
        Ok(io::stdin().is_terminal())
    }

    fn pid_procesu(&self) -> i64 {
        i64::from(std::process::id())
    }

    fn python_executable(&self) -> Result<PathBuf, Blad> {
        std::env::current_exe().map_err(Blad::bez_sciezki)
    }

    fn repo_root(&self) -> Result<PathBuf, Blad> {
        if let Ok(exe) = std::env::current_exe() {
            for p in exe.ancestors() {
                if p.join("jarvo").join("omp").join("mozg_sesji.ts").is_file()
                    || p.join("vendor").join("natywne.lock.json").is_file()
                    || p.join("jarvo").join("start.py").is_file()
                {
                    return Ok(p.to_path_buf());
                }
            }
        }
        if let Ok(cwd) = std::env::current_dir() {
            for p in cwd.ancestors() {
                if p.join("jarvo").join("omp").join("mozg_sesji.ts").is_file()
                    || p.join("vendor").join("natywne.lock.json").is_file()
                    || p.join("jarvo").join("start.py").is_file()
                {
                    return Ok(p.to_path_buf());
                }
            }
        }
        Ok(self.u.root.clone())
    }

    fn jarvo_argv(&self, korzen: Option<&Path>, reszta: &[String]) -> Result<Vec<String>, Blad> {
        let mut argv = vec![self.python_executable()?.to_string_lossy().into_owned()];
        if let Some(k) = korzen {
            argv.push("--korzen".into());
            argv.push(k.to_string_lossy().into_owned());
        }
        argv.extend(reszta.iter().cloned());
        Ok(argv)
    }

    fn jarvo_wiedza_argv(&self, korzen: Option<&Path>, klucz: &str) -> Result<Vec<String>, Blad> {
        let mut argv = vec![self.python_executable()?.to_string_lossy().into_owned()];
        if let Some(k) = korzen {
            argv.push("--korzen".into());
            argv.push(k.to_string_lossy().into_owned());
        }
        argv.extend(["sesja".into(), klucz.to_owned(), "wiedza".into()]);
        Ok(argv)
    }

    fn home(&self) -> Result<PathBuf, Blad> {
        if let Some(h) = self.env.get("HOME").filter(|h| !h.is_empty()) {
            return Ok(PathBuf::from(h.as_str()));
        }
        if let Some(h) = self.env.get("USERPROFILE").filter(|h| !h.is_empty()) {
            return Ok(PathBuf::from(h.as_str()));
        }
        system::dom()
    }

    fn ustaw_handler_sigterm(&self) -> Result<(), Blad> {
        PRZERWANO.store(false, Ordering::SeqCst);
        #[cfg(unix)]
        {
            // SAFETY: instalujemy prosty uchwyt ustawiający atomową flagę; nie woła on funkcji niebezpiecznych.
            unsafe {
                libc::signal(libc::SIGTERM, sigterm_handler as *const () as libc::sighandler_t);
            }
        }
        Ok(())
    }

    fn straz_zamknij_straz(
        &self,
        w: &Self::Obiekt,
        pidy: &[i64],
        powody: &[(i64, String)],
    ) -> Result<Vec<i64>, Self::Blad> {
        let wpis = self.wg_wpisu(w)?;
        let powody: HashMap<i64, String> = powody.iter().cloned().collect();
        let mut wyslij = |pid: i64, sygnal: straz_omp::Sygnal| -> Result<(), Blad> {
            let sig = match sygnal {
                straz_omp::Sygnal::Term => 15,
                straz_omp::Sygnal::Kill => 9,
            };
            let powod = powody.get(&pid).cloned().unwrap_or_default();
            let wg = wpis.lock().unwrap_or_else(|e| e.into_inner());
            let _ = hq_omp_sesje::sygnal(&wg, &Value::from(pid), sig, "sesje_omp.straz", &powod, false);
            Ok(())
        };
        straz_omp::zamknij(pidy, straz_omp::ZAMKNIJ_S, &mut wyslij, &mut || Ok::<(), Blad>(()))
    }

    fn straz_zamknij_restart(&self, pidy: &[i64], wpisy_pidu: &[(i64, Self::Obiekt)]) -> Result<Vec<i64>, Self::Blad> {
        let mapa: HashMap<i64, Obiekt> = wpisy_pidu.iter().cloned().collect();
        let mut wyslij = |pid: i64, sygnal: straz_omp::Sygnal| -> Result<(), Blad> {
            let sig = match sygnal {
                straz_omp::Sygnal::Term => 15,
                straz_omp::Sygnal::Kill => 9,
            };
            if let Some(w) = mapa.get(&pid) {
                if let Some(arc) = w.wpis_arc() {
                    let wg = arc.lock().unwrap_or_else(|e| e.into_inner());
                    let _ = hq_omp_sesje::sygnal(
                        &wg,
                        &Value::from(pid),
                        sig,
                        "sesje_omp.przed_restartem",
                        "jarvo przed-restartem: każdy omp zamknięty przed restartem serwera",
                        false,
                    );
                }
            } else {
                #[cfg(unix)]
                // SAFETY: wysyłamy sygnał do wskazanego pid; błąd kill jest ignorowany jak w oryginale.
                unsafe {
                    libc::kill(pid as libc::pid_t, sig as libc::c_int);
                }
            }
            Ok(())
        };
        straz_omp::zamknij(pidy, straz_omp::ZAMKNIJ_S, &mut wyslij, &mut || Ok::<(), Blad>(()))
    }

    fn teraz(&self) -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    fn monotonic(&self) -> f64 {
        static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);
        POCZATEK.elapsed().as_secs_f64()
    }

    fn spanie(&self, czas: f64) -> Result<(), Blad> {
        if !czas.is_finite() || czas <= 0.0 {
            return Ok(());
        }
        let mut pozostalo = Duration::try_from_secs_f64(czas).unwrap_or(Duration::MAX);
        loop {
            sprawdz_sigterm().map_err(Blad::bez_sciezki)?;
            if pozostalo.is_zero() {
                return Ok(());
            }
            let krok = pozostalo.min(Duration::from_millis(50));
            thread::sleep(krok);
            pozostalo = pozostalo.saturating_sub(krok);
        }
    }

    fn blad_opis(&self, blad: &Self::Blad) -> (String, String) {
        let typ = match blad {
            Blad::System { .. } => "OSError".to_owned(),
            Blad::Utf8 { .. } => "UnicodeDecodeError".to_owned(),
            Blad::Json { .. } => "JSONDecodeError".to_owned(),
            Blad::Komunikat { rodzaj, .. } => rodzaj.nazwa().to_owned(),
        };
        (typ, blad.to_string())
    }

    fn blad_value_error(&self, blad: &Self::Blad) -> Option<String> {
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            } => Some(tekst.clone()),
            _ => None,
        }
    }

    fn blad_kategoria(&self, blad: &Self::Blad) -> KategoriaBledu {
        match blad {
            Blad::System { .. } => KategoriaBledu::OSError,
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => KategoriaBledu::OSError,
                Rodzaj::Timeout => KategoriaBledu::Timeout,
                _ => KategoriaBledu::Inne,
            },
            _ => KategoriaBledu::Inne,
        }
    }
}

fn prawdziwa_arg(arg: &Arg<Obiekt>) -> bool {
    match arg {
        Arg::Value(v) => prawdziwa(v),
        Arg::Obiekt(_) | Arg::Sciezka(_) => true,
    }
}

fn t_atrybut(t: &Arc<TuraRdzen<SwiatNatywny>>, nazwa: &str) -> Result<Value, Blad> {
    let st = t.stan.lock().unwrap_or_else(|e| e.into_inner());
    let wartosc = match nazwa {
        "id" => Value::String(st.id.clone()),
        "plik" => Value::String(st.plik.to_string_lossy().into_owned()),
        "silnik" => Value::String(st.silnik.clone()),
        "obce_do" => Value::from(st.obce_do),
        "partia" => Value::Array(
            st.partia
                .iter()
                .map(|(p, m)| Value::Array(vec![Value::String(p.to_string_lossy().into_owned()), m.clone()]))
                .collect(),
        ),
        "dopiski" => {
            let mut mapa = Map::new();
            for d in &st.dopiski {
                let mut dm = Map::new();
                dm.insert("p".into(), Value::String(d.p.to_string_lossy().into_owned()));
                dm.insert("m".into(), d.m.clone());
                dm.insert("tekst".into(), Value::String(d.tekst.clone()));
                dm.insert("stan".into(), Value::String(d.stan.clone()));
                mapa.insert(d.nazwa.clone(), Value::Object(dm));
            }
            Value::Object(mapa)
        }
        "pominiete" => Value::Array(st.pominiete.iter().cloned().map(Value::String).collect()),
        "odpowiedz" => Value::String(st.odpowiedz.clone()),
        "prompt_id" => st.prompt_id.clone().map_or(Value::Null, Value::String),
        "sama" => Value::Bool(st.sama),
        "wynik" => st.wynik.clone().unwrap_or(Value::Null),
        "cisza" => Value::Bool(st.cisza),
        "zatrzymana" => st.zatrzymana.map_or(Value::Null, Value::from),
        "blad_modelu" => Value::String(st.blad_modelu.clone()),
        "oddane" => Value::Array(st.oddane.iter().cloned().map(Value::String).collect()),
        "od_dopisku" => Value::from(st.od_dopisku as i64),
        "limit_do" => st.limit_do.map_or(Value::Null, Value::from),
        "sygnal_stop" => st.sygnal_stop.map_or(Value::Null, Value::from),
        "przerwanie" => st.przerwanie.clone().map_or(Value::Null, Value::String),
        "blad" => Value::String(st.blad.clone()),
        "kod" => Value::from(st.kod),
        "koniec" => Value::Bool(st.koniec),
        "pelna" => Value::String({
            let mut czesci = st.oddane.clone();
            if !st.odpowiedz.is_empty() {
                czesci.push(st.odpowiedz.clone());
            }
            czesci.join("\n\n")
        }),
        _ => return Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
    };
    Ok(wartosc)
}

impl SwiatNatywny {
    fn tura_metoda(
        &self,
        t: &Arc<TuraRdzen<SwiatNatywny>>,
        nazwa: &str,
        argumenty: &[Arg<Obiekt>],
        _kwargs: Option<Value>,
    ) -> Result<Value, Blad> {
        match nazwa {
            "klucze" => Ok(Value::Array(t.klucze().into_iter().map(Value::String).collect())),
            "znak_silnika" => Ok(t.znak_silnika()),
            "termin" => {
                let maks = arg_f64(&argumenty[0])?;
                Ok(Value::from(t.termin(self, maks)))
            }
            "w_terminie" => {
                t.w_terminie(self)?;
                Ok(Value::Null)
            }
            "pilnuj" => {
                let ja = Obiekt::Tura(t.clone());
                t.pilnuj(self, &ja)?;
                Ok(Value::Null)
            }
            "zdarzenie" => {
                let e = arg_wartosc(&argumenty[0])?;
                let ja = Obiekt::Tura(t.clone());
                t.zdarzenie(self, &ja, e)?;
                Ok(Value::Null)
            }
            "zamknij" => {
                let ponowi = argumenty.first().is_some_and(prawdziwa_arg);
                Ok(Value::Bool(t.zamknij(self, ponowi)?))
            }
            "padl" => {
                let kod = arg_liczba(&argumenty[0])? as i32;
                let bledy = arg_tekst(&argumenty[1])?;
                let przerwanie_v = arg_wartosc(&argumenty[2])?;
                let przerwanie = if przerwanie_v.is_null() {
                    None
                } else {
                    Some(tekst_pythona(&przerwanie_v))
                };
                t.padl(self, kod, &bledy, przerwanie.as_deref())?;
                Ok(Value::Null)
            }
            "do_ponowienia" => {
                let lista = t.do_ponowienia(self)?;
                Ok(Value::Array(
                    lista
                        .into_iter()
                        .map(|(p, m)| Value::Array(vec![Value::String(p.to_string_lossy().into_owned()), m]))
                        .collect(),
                ))
            }
            "_zwolnij_blokady" => {
                t.zwolnij_blokady();
                Ok(Value::Null)
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }

    fn rdzen_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>], kwargs: Option<&Value>) -> Result<Value, Blad> {
        let z = self.zaleznosci();
        let home = self.home()?;
        match funkcja {
            "zapisz_stan" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let zmiany = kwargs.cloned().unwrap_or_else(|| Value::Object(Map::new()));
                hq_omp_sesje::zapisz_stan(&w, &zmiany, &z)
            }
            "czytaj_stan" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                hq_omp_sesje::czytaj_stan(&w)
            }
            "czekajace" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Array(
                    hq_omp_sesje::czekajace(&w)?
                        .into_iter()
                        .map(|p| Value::String(p.to_string_lossy().into_owned()))
                        .collect(),
                ))
            }
            "komendy_czekajace" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Array(
                    hq_omp_sesje::komendy_czekajace(&w)?
                        .into_iter()
                        .map(|p| Value::String(p.to_string_lossy().into_owned()))
                        .collect(),
                ))
            }
            "plik_sesji" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(hq_omp_sesje::plik_sesji(&w)?
                    .map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())))
            }
            "obce_tury" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Array(hq_omp_sesje::obce_tury(&w)?))
            }
            "argumenty_tury" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Array(
                    hq_omp_sesje::argumenty_tury(&w, &z)?
                        .into_iter()
                        .map(Value::String)
                        .collect(),
                ))
            }
            "env_sekretow" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let mut m = Map::new();
                for (k, v) in hq_omp_sesje::env_sekretow(&w) {
                    m.insert(k, Value::String(v));
                }
                Ok(Value::Object(m))
            }
            "odcisk_sekretow" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Array(
                    hq_omp_sesje::odcisk_sekretow(&w)
                        .into_iter()
                        .map(|(n, p, mtime, rozmiar)| {
                            Value::Array(vec![
                                Value::String(n),
                                Value::String(p),
                                Value::from(mtime),
                                Value::from(rozmiar),
                            ])
                        })
                        .collect(),
                ))
            }
            "program_omp" => Ok(program_omp_z_env(&self.env, &home).map_or(Value::Null, Value::String)),
            "opcje_skrzynki" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                hq_omp_sesje::opcje_skrzynki(&w)
            }
            "myslenie_z_argumentow" => {
                let v = arg_wartosc(&argumenty[0])?;
                let arg: Vec<String> = match v {
                    Value::Array(a) => a.iter().map(tekst_pythona).collect(),
                    other => vec![tekst_pythona(&other)],
                };
                Ok(Value::String(hq_omp_sesje::myslenie_z_argumentow(&arg)))
            }
            "silnik_skrzynki" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                hq_omp_sesje::silnik_skrzynki(&w)
            }
            "zapisz_silnik" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let zmiany = kwargs.cloned().unwrap_or_else(|| Value::Object(Map::new()));
                hq_omp_sesje::zapisz_silnik(&w, &zmiany, &z)
            }
            "ustaw_silnik" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let nazwa = arg_tekst(&argumenty[1])?;
                hq_omp_sesje::ustaw_silnik(&w, &nazwa, &z)
            }
            "nowa_tura" => Ok(Value::String(hq_omp_sesje::nowa_tura())),
            "nazwa_komendy" => {
                let v = arg_wartosc(&argumenty[0])?;
                let nazwa = if prawdziwa(&v) {
                    tekst_pythona(&v)
                } else {
                    String::new()
                };
                Ok(Value::String(hq_omp_sesje::nazwa_komendy(&nazwa, None)?))
            }
            "licznik" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(hq_omp_sesje::licznik(&w, &z))
            }
            "sygnal" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let pid = arg_wartosc(&argumenty[1])?;
                let sig = arg_liczba(&argumenty[2])?;
                let kto = arg_tekst(&argumenty[3])?;
                let dlaczego = arg_tekst(&argumenty[4])?;
                let grupa = kwargs.and_then(|k| k.get("grupa")).is_some_and(prawdziwa);
                Ok(Value::Bool(hq_omp_sesje::sygnal(
                    &w, &pid, sig, &kto, &dlaczego, grupa,
                )?))
            }
            "sygnal_konca" => {
                let kod = arg_liczba(&argumenty[0])?;
                Ok(hq_omp_sesje::sygnal_konca(Some(kod as f64)).map_or(Value::Null, Value::String))
            }
            "nadawca_sygnalu" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let pid = arg_liczba(&argumenty[1])?;
                let od = arg_f64(&argumenty[2])?;
                Ok(hq_omp_sesje::nadawca_sygnalu(&w, pid, od)?.map_or(Value::Null, Value::String))
            }
            "zyje" => {
                let pid = arg_wartosc(&argumenty[0])?;
                Ok(Value::Bool(hq_omp_sesje::zyje(&pid)))
            }
            "proces_tury" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let pid = arg_wartosc(&argumenty[1])?;
                let silnik = arg_tekst(&argumenty[2])?;
                Ok(Value::Bool(hq_omp_sesje::proces_tury(&w, &pid, &silnik, &mut || {
                    Ok(())
                })?))
            }
            "dzierzawa" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let v = hq_omp_sesje::dzierzawa(&w, 0.0, self.monotonic(), &mut || Ok(()), &z)?;
                Ok(v.map_or(Value::Null, Value::Bool))
            }
            "blokada_zajeta" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::Bool(hq_omp_sesje::blokada_zajeta(&w)?))
            }
            "proces_skrzynki" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(hq_omp_sesje::proces_skrzynki(&w, None, &z)?.unwrap_or(Value::Null))
            }
            "terminal_w_tle" => {
                let pid = arg_wartosc(&argumenty[0])?;
                Ok(Value::Bool(hq_omp_sesje::terminal_w_tle(&pid, &mut || Ok(()))?))
            }
            "ostatni_ruch_s" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::from(hq_omp_sesje::ostatni_ruch_s(&w, &z)?))
            }
            "stan" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                hq_omp_sesje::stan(&w, self.monotonic(), &mut || Ok(()), &z)
            }
            "odswiez_sekrety" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let mut w = w.lock().unwrap_or_else(|e| e.into_inner());
                hq_omp_sesje::odswiez_sekrety(&mut w, Some(&home), &z)?;
                Ok(Value::Null)
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }

    fn czytnik_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>]) -> Result<Value, Blad> {
        match funkcja {
            "tekst_oddania" => {
                let nazwa = arg_tekst(&argumenty[0])?;
                let args = arg_wartosc(&argumenty[1])?;
                Ok(hq_czytnik_omp::tekst_oddania(&nazwa, &args).map_or(Value::Null, Value::String))
            }
            "opis_kroku" => {
                let nazwa = arg_tekst(&argumenty[0])?;
                let args = arg_wartosc(&argumenty[1])?;
                let intent = arg_tekst(&argumenty[2])?;
                Ok(Value::String(hq_czytnik_omp::opis_kroku(&nazwa, &args, &intent)))
            }
            "argumenty_urzadzenia" => {
                let nazwa = arg_tekst(&argumenty[0])?;
                let args = arg_wartosc(&argumenty[1])?;
                Ok(hq_czytnik_omp::argumenty_urzadzenia(&nazwa, &args).unwrap_or(Value::Null))
            }
            "bez_powtorki" => {
                let tekst = arg_tekst(&argumenty[0])?;
                let v = arg_wartosc(&argumenty[1])?;
                let oddane: Vec<String> = match v {
                    Value::Array(a) => a.iter().map(tekst_pythona).collect(),
                    _ => Vec::new(),
                };
                Ok(Value::String(hq_czytnik_omp::bez_powtorki(&tekst, &oddane)))
            }
            "nr_liscia" => {
                let plik = arg_opcjonalna_sciezka(&argumenty[0])?;
                let mut c = self.czytnik.lock().unwrap_or_else(|e| e.into_inner());
                Ok(Value::from(c.nr_liscia(plik.as_deref())))
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }

    fn mozg_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>], kwargs: Option<&Value>) -> Result<Value, Blad> {
        let wiedza = self.wiedza();
        match funkcja {
            "przypomnienie" => {
                let cfg = match arg_obiekt(&argumenty[0])? {
                    Obiekt::Mozg(c) => c,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano konfiguracji wiedzy")),
                };
                let wiadomosci = match arg_wartosc(&argumenty[1])? {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                let linki: Option<Vec<Value>> = argumenty.get(2).and_then(|a| match arg_wartosc(a) {
                    Ok(Value::Array(a)) => Some(a),
                    _ => None,
                });
                let zapisz = kwargs.and_then(|k| k.get("zapisz")).is_none_or(prawdziwa);
                let rejestruj = kwargs.and_then(|k| k.get("rejestruj")).is_none_or(prawdziwa);
                let poprzednie = kwargs
                    .and_then(|k| k.get("poprzednie"))
                    .map(mozg_sesji::lista)
                    .transpose()?
                    .unwrap_or_default();
                let opcje = OpcjePrzypomnienia {
                    poprzednie: &poprzednie,
                    zapisz,
                    rejestruj,
                    wektory_stan: None,
                };
                let r = mozg_sesji::przypomnienie(&wiedza, &cfg, &wiadomosci, linki.as_deref(), opcje, &mut || Ok(()))?;
                Ok(Value::String(r))
            }
            "stan" => {
                let cfg = match arg_obiekt(&argumenty[0])? {
                    Obiekt::Mozg(c) => c,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano konfiguracji wiedzy")),
                };
                mozg_sesji::stan(&wiedza, &cfg)
            }
            "ocena" => {
                let cfg = match arg_obiekt(&argumenty[0])? {
                    Obiekt::Mozg(c) => c,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano konfiguracji wiedzy")),
                };
                let dane = match arg_wartosc(&argumenty[1])? {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                mozg_sesji::ocena(&wiedza, &cfg, &dane, None, &mut || Ok(()))
            }
            "po_turze" => {
                let cfg = match arg_obiekt(&argumenty[0])? {
                    Obiekt::Mozg(c) => c,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano konfiguracji wiedzy")),
                };
                let wiadomosci = match arg_wartosc(&argumenty[1])? {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                let odpowiedz = arg_tekst(&argumenty[2])?;
                mozg_sesji::po_turze(&wiedza, &cfg, &wiadomosci, &odpowiedz, None, &mut || Ok(()))
            }
            "odswiez_po_turze" => {
                let cfg = match arg_obiekt(&argumenty[0])? {
                    Obiekt::Mozg(c) => c,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlyTyp, "oczekiwano konfiguracji wiedzy")),
                };
                let czas_s = kwargs
                    .and_then(|k| k.get("czas_s"))
                    .and_then(Value::as_f64)
                    .unwrap_or(30.0);
                mozg_sesji::odswiez_po_turze(&wiedza, &cfg, None, czas_s)
            }
            "tozsamosc" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let cfg = mozg_sesji::konfig(Some(&w.wiedza), w.skrzynka.as_deref(), &w.klucz)?;
                let r = mozg_sesji::tozsamosc(&wiedza, Some(&w.tozsamosc), cfg.as_ref())?;
                Ok(r.map_or(Value::Null, |p| Value::String(p.to_string_lossy().into_owned())))
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }

    fn straz_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>]) -> Result<Value, Blad> {
        match funkcja {
            "procesy_sesji" => {
                let sesja = arg_tekst(&argumenty[0])?;
                let wszystkie_v = arg_wartosc(&argumenty[1])?;
                let procesy: Vec<straz_omp::Proces> = if wszystkie_v.is_null() {
                    let terminale = self.terminale_strazy()?;
                    straz_omp::procesy(&terminale)?
                } else {
                    let mut lista = Vec::new();
                    if let Value::Array(a) = wszystkie_v {
                        for p in a {
                            let mapa = p.as_object();
                            let pid = mapa.and_then(|m| m.get("pid")).and_then(Value::as_i64).unwrap_or(0);
                            let start = mapa.and_then(|m| m.get("start")).and_then(Value::as_i64).unwrap_or(0);
                            let stary = mapa.and_then(|m| m.get("stary")).is_some_and(prawdziwa);
                            let sesja_p = mapa
                                .and_then(|m| m.get("sesja"))
                                .filter(|v| prawdziwa(v))
                                .map(tekst_pythona);
                            let id = mapa
                                .and_then(|m| m.get("id"))
                                .filter(|v| prawdziwa(v))
                                .map(tekst_pythona);
                            let katalog = mapa
                                .and_then(|m| m.get("katalog"))
                                .filter(|v| prawdziwa(v))
                                .map(tekst_pythona);
                            lista.push(straz_omp::Proces {
                                pid,
                                start,
                                stary,
                                sesja: sesja_p,
                                id,
                                katalog,
                            });
                        }
                    }
                    lista
                };
                let katalog = arg_opcjonalna_sciezka(&argumenty[2])?;
                let wynik = straz_omp::procesy_sesji(&sesja, &procesy, katalog.as_deref())?;
                Ok(Value::Array(wynik.iter().map(proces_json).collect()))
            }
            "napraw" => {
                let plik = arg_sciezka(&argumenty[0])?;
                straz_omp::napraw(&plik)
            }
            "koniec" => {
                let plik = arg_sciezka(&argumenty[0])?;
                straz_omp::koniec(&plik)
            }
            "apt_pracuje" => Ok(Value::Array(
                straz_omp::apt_pracuje().into_iter().map(Value::String).collect(),
            )),
            "_stat" => {
                let pid = arg_liczba(&argumenty[0])?;
                Ok(Value::Array(
                    straz_omp::stat(pid).into_iter().map(Value::String).collect(),
                ))
            }
            "procesy" => {
                let terminale = self.terminale_strazy()?;
                let lista = straz_omp::procesy(&terminale)?;
                Ok(Value::Array(lista.iter().map(proces_json).collect()))
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }

    fn terminale_strazy(&self) -> Result<PathBuf, Blad> {
        let p = self.home()?.join(".omp").join("agent").join("terminal-sessions");
        Ok(system::pathlib(p.as_os_str()))
    }

    fn paczka_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>]) -> Result<Value, Blad> {
        match funkcja {
            "powrot" => {
                let w = arg_obiekt(&argumenty[0])?;
                Ok(Value::String(paczka::powrot(self, &w)?))
            }
            "przejecie" => {
                let w = arg_obiekt(&argumenty[0])?;
                Ok(Value::String(paczka::przejecie(self, &w, paczka::BUDZET_HISTORII)?))
            }
            "zapisz_ture" => {
                let plik = arg_sciezka(&argumenty[0])?;
                let tura = arg_tekst(&argumenty[1])?;
                let silnik = arg_tekst(&argumenty[2])?;
                let model = arg_tekst(&argumenty[3])?;
                let wiadomosci = match arg_wartosc(&argumenty[4])? {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                let plik_tury = arg_sciezka(&argumenty[5])?;
                let oddane = match arg_wartosc(&argumenty[6])? {
                    Value::Array(a) => a,
                    _ => Vec::new(),
                };
                let odpowiedz = arg_tekst(&argumenty[7])?;
                let kotwica = arg_liczba(&argumenty[8])?;
                let wynik = arg_tekst(&argumenty[9])?;
                let d = ObcaTura {
                    plik: plik.as_path(),
                    tura: &tura,
                    silnik: &silnik,
                    model: &model,
                    wiadomosci: wiadomosci.as_slice(),
                    plik_tury: plik_tury.as_path(),
                    oddane: oddane.as_slice(),
                    odpowiedz: &odpowiedz,
                    kotwica,
                    wynik: &wynik,
                };
                Ok(Value::from(paczka::zapisz_ture(&d)?))
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }

    fn so_wywolaj(&self, funkcja: &str, argumenty: &[Arg<Obiekt>]) -> Result<Value, Blad> {
        match funkcja {
            "log" => {
                let w = self.wg_wpisu(&arg_obiekt(&argumenty[0])?)?;
                let w = w.lock().unwrap_or_else(|e| e.into_inner());
                let tekst = arg_tekst(&argumenty[1])?;
                hq_omp_sesje::log(&w, &tekst)?;
                Ok(Value::Null)
            }
            "zamknij_bezczynna" => {
                let w = arg_obiekt(&argumenty[0])?;
                let dlaczego = arg_tekst(&argumenty[1])?;
                Ok(Value::Bool(rdzen::zamknij_bezczynna(self, &w, &dlaczego)?))
            }
            "uruchom_skrzynke_w_tle" => {
                let w = arg_obiekt(&argumenty[0])?;
                let korzen = arg_opcjonalna_sciezka(&argumenty[1])?;
                rdzen::uruchom_skrzynke_w_tle(self, &w, korzen.as_deref())?;
                Ok(Value::Null)
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, funkcja)),
        }
    }
}

fn proces_json(p: &straz_omp::Proces) -> Value {
    let mut m = Map::new();
    m.insert("pid".into(), Value::from(p.pid));
    m.insert("start".into(), Value::from(p.start));
    m.insert("stary".into(), Value::Bool(p.stary));
    m.insert("sesja".into(), p.sesja.clone().map_or(Value::Null, Value::String));
    m.insert("id".into(), p.id.clone().map_or(Value::Null, Value::String));
    m.insert("katalog".into(), p.katalog.clone().map_or(Value::Null, Value::String));
    Value::Object(m)
}

impl Sasiad for SwiatNatywny {
    type Blad = Blad;
    type Obiekt = Obiekt;

    fn plik_sesji(&self, w: &Self::Obiekt) -> Result<Option<PathBuf>, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        hq_omp_sesje::plik_sesji(&w)
    }

    fn obce_tury(&self, w: &Self::Obiekt) -> Result<Value, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Value::Array(hq_omp_sesje::obce_tury(&w)?))
    }

    fn silnik_skrzynki(&self, w: &Self::Obiekt) -> Result<Value, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        hq_omp_sesje::silnik_skrzynki(&w)
    }

    fn argumenty_tury(&self, w: &Self::Obiekt) -> Result<Vec<String>, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        let z = self.zaleznosci();
        hq_omp_sesje::argumenty_tury(&w, &z)
    }

    fn os_sesji(&self, plik: Option<&Path>, ostatnie: i64, obce: &Value) -> Result<Value, Self::Blad> {
        let prawda = prawdziwa(obce);
        let lista: Vec<Value> = match obce {
            Value::Array(a) if prawda => a.clone(),
            _ => Vec::new(),
        };
        let mut c = self.czytnik.lock().unwrap_or_else(|e| e.into_inner());
        Ok(Arc::unwrap_or_clone(c.os_sesji(plik, ostatnie, &lista, prawda)))
    }

    fn szczegoly(&self, plik: &Path, wpis: &str, id: &str) -> Result<Option<Value>, Self::Blad> {
        let mut c = self.czytnik.lock().unwrap_or_else(|e| e.into_inner());
        Ok(c.szczegoly(plik, wpis, id))
    }

    fn na_start_tekst(&self, w: &Self::Obiekt) -> Result<String, Self::Blad> {
        rdzen::na_start_tekst(self, w)
    }

    fn utajnij_krok(&self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(ochrona::utajnij_krok(tekst))
    }

    fn log(&self, w: &Self::Obiekt, tekst: &str) -> Result<(), Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        hq_omp_sesje::log(&w, tekst)
    }

    fn w_na_start(&self, w: &Self::Obiekt) -> Result<bool, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        Ok(!w.na_start.is_empty())
    }

    fn w_cwd(&self, w: &Self::Obiekt) -> Result<PathBuf, Self::Blad> {
        let w = self.wg_wpisu(w)?;
        let w = w.lock().unwrap_or_else(|e| e.into_inner());
        Ok(w.cwd
            .clone()
            .unwrap_or_else(|| self.home().unwrap_or_else(|_| PathBuf::from("/"))))
    }

    fn blad_opis(&self, blad: &Self::Blad) -> (String, String) {
        Swiat::blad_opis(self, blad)
    }
}

#[cfg(all(test, unix))]
mod testy {
    use std::os::unix::fs::PermissionsExt;

    use jarvo_fundament::testowe::Katalog;

    use super::*;

    /// Atrapa omp pracuje i nic nie pisze, jak długa tura.
    #[test]
    fn zatrzymanie_uslugi_nie_czeka_do_konca_tury() {
        let k = Katalog::nowy();
        let omp = k.sciezka().join("omp");
        std::fs::write(&omp, "#!/bin/sh\nexec sleep 60\n").unwrap();
        std::fs::set_permissions(&omp, std::fs::Permissions::from_mode(0o755)).unwrap();
        let mut w = hq_omp_sesje::Wpis::nowy("op", "Operator");
        w.skrzynka = Some(k.sciezka().join("skrzynka"));
        w.sesje = Some(k.sciezka().join("sesje"));
        w.sesja = "01a13b13-14db".to_owned();
        let w = Obiekt::Wpis(Arc::new(Mutex::new(w)));
        let env = [("JARVO_OMP", omp.as_path()), ("HOME", k.sciezka())];
        let env = env.map(|(n, p)| (n.to_owned(), p.to_string_lossy().into_owned()));
        let u = Uklad::z_pol(std::array::from_fn(|_| k.sciezka().to_owned()));
        let sw = SwiatNatywny::nowy(u, env.into());
        sw.wywolaj_metode(&w, "katalogi", Vec::new(), None).unwrap();
        let rpc = Obiekt::Rpc(Arc::new(RpcRdzen::nowy(&sw, &w).unwrap()));
        let nastepne = |czas: f64| sw.wywolaj_metode(&rpc, "nastepne", vec![Arg::Value(Value::from(czas))], None);
        assert_eq!(nastepne(0.1).unwrap(), Value::Null);

        let start = Instant::now();
        thread::scope(|s| {
            s.spawn(|| {
                thread::sleep(Duration::from_millis(200));
                sigterm_handler(libc::SIGTERM);
            });
            assert!(nastepne(8.0).is_err(), "SIGTERM nie przerwał tury");
        });
        assert!(start.elapsed() < Duration::from_secs(4));
        // omp kończy się, zanim skrzynka odda sesję: samo zamykanie nie ucieka przed sygnałem
        let szybko = vec![Arg::Value(Value::Bool(true))];
        sw.wywolaj_metode(&rpc, "zamknij", szybko, None).unwrap();
        let kod = sw.wywolaj_metode(&rpc, "kod", Vec::new(), None).unwrap();
        assert_eq!(kod, Value::from(-libc::SIGTERM));
    }
}
