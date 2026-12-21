//! Silniki jednej tury (`grok`, `agy`) o powierzchni RPC procesu omp.
//!
//! Logika procesu i tłumaczy pochodzi z `jarvo_rdzen::{jedna_tura, grok, agy}`; tutaj jest adapter
//! `SilnikRpc` dla `SwiatNatywny` i `Swiat::Obiekt`.

use std::collections::HashSet;
use std::ffi::OsString;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona};
use jarvo_rdzen::przenosne;
use jarvo_rdzen::sesje_omp::{Arg, Swiat as _};
use jarvo_rdzen::{agy, grok, hq_omp_sesje, jedna_tura};

use crate::swiat::{Obiekt, SwiatNatywny};

struct TlumaczAgy {
    base: grok::Tlumacz,
    byl_tekst: bool,
    otwarte: HashSet<String>,
}

impl agy::TlumaczBaza for TlumaczAgy {
    type Blad = Blad;

    fn ustaw_sesje(&mut self, wartosc: String) -> Result<(), Self::Blad> {
        self.base.sesja = wartosc;
        Ok(())
    }
    fn ustaw_model(&mut self, wartosc: String) -> Result<(), Self::Blad> {
        self.base.model = wartosc;
        Ok(())
    }
    fn ustaw_usage(&mut self, wartosc: Value) -> Result<(), Self::Blad> {
        self.base.usage = wartosc;
        Ok(())
    }
    fn dopisz_delty(&mut self, delta: &str) -> Result<(), Self::Blad> {
        self.base.delty.push_str(delta);
        Ok(())
    }
    fn granica(&mut self) -> Result<(), Self::Blad> {
        self.base.granica();
        Ok(())
    }
    fn tekst(&mut self) -> Result<String, Self::Blad> {
        Ok(self.base.tekst())
    }
    fn byl_tekst(&self) -> Result<bool, Self::Blad> {
        Ok(self.byl_tekst)
    }
    fn ustaw_byl_tekst(&mut self, wartosc: bool) -> Result<(), Self::Blad> {
        self.byl_tekst = wartosc;
        Ok(())
    }
    fn ma_otwarte(&self, ident: &str) -> Result<bool, Self::Blad> {
        Ok(self.otwarte.contains(ident))
    }
    fn dodaj_otwarte(&mut self, ident: &str) -> Result<(), Self::Blad> {
        self.otwarte.insert(ident.to_owned());
        Ok(())
    }
    fn usun_otwarte(&mut self, ident: &str) -> Result<(), Self::Blad> {
        self.otwarte.remove(ident);
        Ok(())
    }
    fn aktualizacja(&self, typ: &str, pola: Map<String, Value>) -> Result<Value, Self::Blad> {
        Ok(grok::aktualizacja(typ, pola))
    }
}

enum TlumaczRpc {
    Grok(grok::Tlumacz),
    Agy(TlumaczAgy),
}

impl TlumaczRpc {
    fn zdarzenie(&mut self, e: &Value) -> Option<Vec<Value>> {
        match self {
            TlumaczRpc::Grok(t) => Some(t.zdarzenie(e)),
            TlumaczRpc::Agy(t) => agy::zdarzenie(t, e).ok(),
        }
    }
    fn model(&self) -> String {
        match self {
            TlumaczRpc::Grok(t) => t.model.clone(),
            TlumaczRpc::Agy(t) => t.base.model.clone(),
        }
    }
    fn sesja(&self) -> String {
        match self {
            TlumaczRpc::Grok(t) => t.sesja.clone(),
            TlumaczRpc::Agy(t) => t.base.sesja.clone(),
        }
    }
    fn usage(&self) -> Value {
        match self {
            TlumaczRpc::Grok(t) => t.usage.clone(),
            TlumaczRpc::Agy(t) => t.base.usage.clone(),
        }
    }
}

struct TlumaczWspolny(Arc<Mutex<TlumaczRpc>>);

impl jedna_tura::Tlumacz for TlumaczWspolny {
    fn zdarzenie(&mut self, e: &Value) -> Option<Vec<Value>> {
        self.0
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .zdarzenie(e)
    }
    fn model(&mut self) -> String {
        self.0.lock().unwrap_or_else(|e| e.into_inner()).model()
    }
}

pub(crate) struct SilnikRpc {
    sw: SwiatNatywny,
    w: Obiekt,
    nazwa: String,
    etykieta: String,
    wznow: String,
    cfg: Value,
    program: String,
    dom: Option<std::path::PathBuf>,
    model_wpisu: String,
    skrzynka: std::path::PathBuf,
    stan: Arc<Mutex<jedna_tura::Stan>>,
    kolejka: Arc<jedna_tura::Kolejka>,
    ogon: Arc<jedna_tura::OgonBledow>,
    tl: Arc<Mutex<TlumaczRpc>>,
    proces: Mutex<Option<Arc<jedna_tura::Proces>>>,
    watek_bledow: Mutex<Option<JoinHandle<()>>>,
    blokada: Arc<Mutex<Option<przenosne::Blokada>>>,
    myslenie: Mutex<String>,
    fast: Mutex<Option<bool>>,
}

impl std::fmt::Debug for SilnikRpc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("SilnikRpc")
            .field("nazwa", &self.nazwa)
            .field("program", &self.program)
            .finish_non_exhaustive()
    }
}

fn arg_wartosc(arg: &Arg<Obiekt>) -> Value {
    match arg {
        Arg::Value(v) => v.clone(),
        Arg::Sciezka(p) => Value::String(p.to_string_lossy().into_owned()),
        Arg::Obiekt(_) => Value::Null,
    }
}

fn arg_tekst(arg: &Arg<Obiekt>) -> String {
    let v = arg_wartosc(arg);
    if v.is_null() {
        String::new()
    } else {
        tekst_pythona(&v)
    }
}

fn arg_f64(arg: &Arg<Obiekt>) -> f64 {
    let v = arg_wartosc(arg);
    match v {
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
    }
}

fn arg_liczba(arg: &Arg<Obiekt>) -> i64 {
    let v = arg_wartosc(arg);
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().map(|u| u as i64))
            .or_else(|| n.as_f64().map(|f| f as i64))
            .unwrap_or(0),
        Value::Bool(b) => i64::from(b),
        Value::String(s) => s.trim().parse::<i64>().unwrap_or(0),
        _ => 0,
    }
}

fn prawda_arg(arg: &Arg<Obiekt>) -> bool {
    match arg {
        Arg::Value(v) => prawdziwa(v),
        Arg::Obiekt(_) | Arg::Sciezka(_) => true,
    }
}

fn dobij_grupe(
    sw: &SwiatNatywny,
    w: &Obiekt,
    pid: Option<u32>,
    nazwa: &str,
    dlaczego: &str,
) -> Result<(), Blad> {
    let wpis = sw.wg_wpisu(w)?;
    let mut log = |tekst: &str| -> Result<(), Blad> {
        let wg = wpis.lock().unwrap_or_else(|e| e.into_inner());
        hq_omp_sesje::log(&wg, tekst)
    };
    jedna_tura::dobij_grupe::<Blad>(
        pid,
        jedna_tura::NOWA_GRUPA,
        nazwa,
        dlaczego,
        &mut log,
        &mut || Ok(()),
    )
}

impl SilnikRpc {
    pub(crate) fn nowy(
        sw: &SwiatNatywny,
        w: Obiekt,
        nazwa: &str,
        wznow: String,
    ) -> Result<Self, Blad> {
        let wpis_arc = sw.wg_wpisu(&w)?;
        let (skrzynka, cfg, program, dom, etykieta, model_wpisu) = {
            let wg = wpis_arc.lock().unwrap_or_else(|e| e.into_inner());
            let skrzynka = wg
                .skrzynka
                .clone()
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakAtrybutu, "skrzynka"))?;
            let cfg = hq_omp_sesje::konfig_silnika(&wg, nazwa);
            match nazwa {
                "grok" => {
                    let env = sw.env.get("JARVO_GROK").map(|s| std::ffi::OsStr::new(s.as_str()));
                    let u = grok::ustawienia(&cfg, env);
                    (
                        skrzynka,
                        cfg,
                        u.program,
                        Some(u.dom),
                        "Grok Build".to_owned(),
                        u.model_wpisu,
                    )
                }
                "agy" => {
                    let env = sw.env.get("JARVO_AGY").map(|s| std::ffi::OsStr::new(s.as_str()));
                    let u = agy::ustawienia(&cfg, env)?;
                    let mut cfg2 = cfg.clone();
                    if let Value::Object(m) = &mut cfg2 {
                        m.insert("model".into(), Value::String(u.model_wpisu.clone()));
                    }
                    (skrzynka, cfg2, u.program, None, "Antigravity".to_owned(), u.model_wpisu)
                }
                _ => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!("nieznany silnik: {nazwa}"),
                    ));
                }
            }
        };
        let stan = jedna_tura::Stan::nowy(wznow.clone(), &cfg, &skrzynka, nazwa);
        let tl = match nazwa {
            "grok" => TlumaczRpc::Grok(grok::Tlumacz::new()),
            "agy" => TlumaczRpc::Agy(TlumaczAgy {
                base: grok::Tlumacz::new(),
                byl_tekst: false,
                otwarte: HashSet::new(),
            }),
            _ => unreachable!(),
        };
        Ok(SilnikRpc {
            sw: sw.clone(),
            w,
            nazwa: nazwa.to_owned(),
            etykieta,
            wznow,
            cfg,
            program,
            dom,
            model_wpisu,
            skrzynka,
            stan: Arc::new(Mutex::new(stan)),
            kolejka: Arc::new(jedna_tura::Kolejka::nowa()),
            ogon: Arc::new(jedna_tura::OgonBledow::nowy()),
            tl: Arc::new(Mutex::new(tl)),
            proces: Mutex::new(None),
            watek_bledow: Mutex::new(None),
            blokada: Arc::new(Mutex::new(None)),
            myslenie: Mutex::new(String::new()),
            fast: Mutex::new(None),
        })
    }

    fn po_procesie(&self) {
        let mut b = self.blokada.lock().unwrap_or_else(|e| e.into_inner());
        b.take();
    }

    fn sygnal(&self, sig: i32, kto: &str, dlaczego: &str) -> Result<(), Blad> {
        let pid = self
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .pid;
        let zywy = self
            .proces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .as_ref()
            .is_some_and(|p| p.poll().is_none());
        if let (Some(pid), true) = (pid, zywy) {
            let wpis = self.sw.wg_wpisu(&self.w)?;
            let wg = wpis.lock().unwrap_or_else(|e| e.into_inner());
            hq_omp_sesje::sygnal(
                &wg,
                &Value::from(i64::from(pid)),
                i64::from(sig),
                kto,
                dlaczego,
                jedna_tura::NOWA_GRUPA,
            )?;
        }
        Ok(())
    }

    fn start_process(&self, id: &str, tresc: &str) -> Result<(), Blad> {
        let przygotowane = (|| -> Result<(Vec<String>, Vec<(OsString, OsString)>, std::path::PathBuf), Blad> {
            if self.nazwa == "agy" {
                let blokada = self
                    .sw
                    .home()?
                    .join(".jarvo")
                    .join("silniki")
                    .join("agy.lock");
                match agy::zajmij_blokade(&blokada, agy::CZEKAJ_BLOKADY_S, &mut || Ok(())) {
                    Ok(Some(b)) => *self.blokada.lock().unwrap_or_else(|e| e.into_inner()) = Some(b),
                    Ok(None) => {}
                    Err(agy::BladBlokady::Zajete) => {
                        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, agy::ZAJETE));
                    }
                    Err(agy::BladBlokady::Rdzen(e)) => return Err(e),
                }
            }
            let wpis = self.sw.wg_wpisu(&self.w)?;
            let wg = wpis.lock().unwrap_or_else(|e| e.into_inner());
            let sekrety: Vec<(OsString, OsString)> = if jedna_tura::sekrety_wlaczone(&self.cfg) {
                hq_omp_sesje::env_sekretow(&wg)
                    .into_iter()
                    .map(|(k, v)| (OsString::from(k), OsString::from(v)))
                    .collect()
            } else {
                Vec::new()
            };
            let cwd = match wg.cwd.as_deref() {
                Some(p) if p.is_dir() => p.to_path_buf(),
                _ => self.sw.home()?,
            };
            drop(wg);
            let srodowisko_val = match self.nazwa.as_str() {
                "grok" => match &self.dom {
                    Some(dom) => grok::srodowisko(dom),
                    None => Value::Object(Map::new()),
                },
                _ => Value::Object(Map::new()),
            };
            let srodowisko: Vec<(OsString, OsString)> = match srodowisko_val {
                Value::Object(m) => m
                    .into_iter()
                    .map(|(k, v)| (OsString::from(k), OsString::from(tekst_pythona(&v))))
                    .collect(),
                _ => Vec::new(),
            };
            let baza: Vec<(OsString, OsString)> = {
                let mut b: Vec<(OsString, OsString)> = std::env::vars_os().collect();
                for (k, v) in self.sw.env.iter() {
                    if let Some((_, stara)) = b
                        .iter_mut()
                        .find(|(kk, _)| kk.as_os_str() == std::ffi::OsStr::new(k.as_str()))
                    {
                        *stara = OsString::from(v);
                    } else {
                        b.push((OsString::from(k), OsString::from(v)));
                    }
                }
                b
            };
            let skrzynka_str = self.skrzynka.to_string_lossy().into_owned();
            let env = jedna_tura::scal_srodowisko(
                &baza,
                &sekrety,
                hq_omp_sesje::ZMIENNA_SKRZYNKI,
                &skrzynka_str,
                &srodowisko,
            );
            let argv: Vec<String> = match self.nazwa.as_str() {
                "grok" => {
                    jedna_tura::zapisz_prompt(&self.stan.lock().unwrap_or_else(|e| e.into_inner()).plik, tresc)?;
                    let plik = self
                        .stan
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .plik
                        .clone();
                    grok::polecenie(&self.program, &plik, &self.model_wpisu, &self.wznow)
                }
                "agy" => {
                    let plik = self
                        .stan
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .plik
                        .clone();
                    let plik_txt = plik.to_string_lossy().into_owned();
                    let p = agy::przygotuj(
                        &self.program,
                        &self.model_wpisu,
                        &self.wznow,
                        &plik_txt,
                        tresc,
                    );
                    if p.do_pliku {
                        jedna_tura::zapisz_prompt(&plik, &p.tresc)?;
                    }
                    p.polecenie
                }
                _ => Vec::new(),
            };
            Ok((argv, env, cwd))
        })();

        let (argv, env, cwd) = match przygotowane {
            Ok(v) => v,
            Err(e) => {
                self.po_procesie();
                let _ = jedna_tura::usun_prompt(
                    &self
                        .stan
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .plik,
                );
                let odmowa = match &e {
                    Blad::Komunikat {
                        rodzaj: Rodzaj::ZlaWartosc,
                        tekst,
                    } => tekst.as_str() == agy::ZAJETE,
                    _ => false,
                };
                let blad = if odmowa {
                    e.to_string()
                } else {
                    jedna_tura::komunikat_startu(&self.nazwa, false, &e.to_string())
                };
                let mut reszta = Map::new();
                reszta.insert("error".into(), Value::String(blad));
                self.kolejka
                    .wstaw(jedna_tura::odpowiedz(id, "prompt", false, reszta));
                self.kolejka.wstaw(jedna_tura::zdarzenie_koniec_procesu());
                return Ok(());
            }
        };

        let argv_os: Vec<OsString> = argv.into_iter().map(OsString::from).collect();
        let start = jedna_tura::Proces::start(&argv_os, &cwd, &env, jedna_tura::NOWA_GRUPA);
        let (proces, stdout, stderr) = match start {
            Ok(v) => v,
            Err(e) => {
                self.po_procesie();
                let _ = jedna_tura::usun_prompt(
                    &self
                        .stan
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .plik,
                );
                let blad = jedna_tura::komunikat_startu(&self.nazwa, false, &e.to_string());
                let mut reszta = Map::new();
                reszta.insert("error".into(), Value::String(blad));
                self.kolejka
                    .wstaw(jedna_tura::odpowiedz(id, "prompt", false, reszta));
                self.kolejka.wstaw(jedna_tura::zdarzenie_koniec_procesu());
                return Ok(());
            }
        };
        let pid = proces.pid();
        {
            let mut st = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            st.pid = Some(pid);
            st.od = jedna_tura::teraz_epoch();
        }
        let proces = Arc::new(proces);
        *self.proces.lock().unwrap_or_else(|e| e.into_inner()) = Some(proces.clone());

        {
            let stan = self.stan.clone();
            let kolejka = self.kolejka.clone();
            let tl = self.tl.clone();
            thread::spawn(move || {
                let czytnik = jedna_tura::CzytnikLinii::nowy(stdout);
                let mut wspolny = TlumaczWspolny(tl);
                let _ = jedna_tura::czytaj_stdout(
                    czytnik,
                    &stan,
                    &kolejka,
                    &mut wspolny,
                    &mut || Ok(()),
                );
            });
        }
        {
            let ogon = self.ogon.clone();
            let czytnik = jedna_tura::CzytnikLinii::nowy(stderr);
            let watek = thread::spawn(move || {
                let _ = jedna_tura::czytaj_stderr(czytnik, &ogon, &mut || Ok(()));
            });
            *self.watek_bledow.lock().unwrap_or_else(|e| e.into_inner()) = Some(watek);
        }
        {
            let proces = proces.clone();
            let stan = self.stan.clone();
            let blokada = self.blokada.clone();
            let sw = self.sw.clone();
            let w = self.w.clone();
            let nazwa = self.nazwa.clone();
            thread::spawn(move || {
                let _ = proces.czekaj(None, &mut || Ok(()));
                let przerwana = stan.lock().unwrap_or_else(|e| e.into_inner()).przerwana;
                if przerwana {
                    let _ = dobij_grupe(&sw, &w, Some(pid), &nazwa, "Stop tury");
                }
                blokada.lock().unwrap_or_else(|e| e.into_inner()).take();
            });
        }
        Ok(())
    }

    fn wyslij(&self, typ: &str, pola: Option<&Map<String, Value>>) -> Result<String, Blad> {
        let (id, akcja) = {
            let mut stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
            let tl = self.tl.clone();
            let mut uzycie = || -> Result<Value, Blad> {
                let tl = tl.lock().unwrap_or_else(|e| e.into_inner());
                Ok(tl.usage())
            };
            jedna_tura::wyslij(&mut stan, &self.cfg, typ, pola, &self.nazwa, &mut uzycie)?
        };
        match akcja {
            jedna_tura::Akcja::Prompt { tresc } => self.start_process(&id, &tresc)?,
            jedna_tura::Akcja::Sygnal {
                sig,
                kto,
                dlaczego,
                odpowiedz,
            } => {
                self.sygnal(sig, kto, &dlaczego)?;
                self.kolejka.wstaw(odpowiedz);
            }
            jedna_tura::Akcja::Odpowiedz(v) => self.kolejka.wstaw(v),
        }
        Ok(id)
    }

    fn nastepne(&self, czas: f64) -> Result<Option<Value>, Blad> {
        self.kolejka.odbierz(czas, &mut || Ok(()))
    }

    fn bledy(&self) -> Result<String, Blad> {
        let proces = self
            .proces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(p) = proces {
            if p.poll().is_some() {
                let _ = jedna_tura::czekaj_na_watek(
                    &self.watek_bledow,
                    Duration::from_secs_f64(jedna_tura::CZAS_BLEDY_S),
                    &mut || Ok(()),
                );
            }
        }
        Ok(self.ogon.tekst())
    }

    fn kod(&self) -> Result<i32, Blad> {
        let proces = self
            .proces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let Some(p) = proces else {
            return Ok(127);
        };
        if let Some(k) = p.czekaj(
            Some(Duration::from_secs_f64(jedna_tura::CZAS_KOD_S)),
            &mut || Ok(()),
        )? {
            return Ok(k);
        }
        self.sygnal(
            jedna_tura::SIGKILL,
            "silniki.JednaTura.kod",
            "stdout zamknięty, a proces żyje jeszcze 10 s",
        )?;
        Ok(p.czekaj(None, &mut || Ok(()))?.unwrap_or(127))
    }

    fn zamknij(&self, szybko: bool, dlaczego: &str) -> Result<(), Blad> {
        let proces = self
            .proces
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        if let Some(p) = proces {
            let mut powod = dlaczego.to_owned();
            if p.poll().is_none() && !szybko {
                if p.czekaj(
                    Some(Duration::from_secs_f64(jedna_tura::CZAS_ZAMKNIJ_S)),
                    &mut || Ok(()),
                )?
                .is_none()
                {
                    powod.push_str(&format!("; {} nie skończył się 15 s po turze", self.nazwa));
                }
            }
            if p.poll().is_none() {
                self.sygnal(jedna_tura::SIGTERM, "silniki.JednaTura.zamknij", &powod)?;
                if p.czekaj(
                    Some(Duration::from_secs_f64(jedna_tura::CZAS_TERM_S)),
                    &mut || Ok(()),
                )?
                .is_none()
                {
                    let drugi = format!("{powod}; SIGTERM bez skutku przez 10 s");
                    self.sygnal(jedna_tura::SIGKILL, "silniki.JednaTura.zamknij", &drugi)?;
                    let _ = p.czekaj(None, &mut || Ok(()))?;
                }
                let pid = self.stan.lock().unwrap_or_else(|e| e.into_inner()).pid;
                let _ = dobij_grupe(&self.sw, &self.w, pid, &self.nazwa, "zamknięcie");
            }
        }
        self.po_procesie();
        let plik = self
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .plik
            .clone();
        let _ = jedna_tura::usun_prompt(&plik);
        Ok(())
    }

    fn linia_modelu(&self) -> String {
        let model = self
            .stan
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .model
            .clone();
        jedna_tura::linia_modelu(&self.etykieta, &model)
    }

    pub(crate) fn atrybut(&self, nazwa: &str) -> Result<Value, Blad> {
        let stan = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        Ok(match nazwa {
            "nazwa" => Value::String(self.nazwa.clone()),
            "etykieta" => Value::String(self.etykieta.clone()),
            "dopiski" => Value::Bool(false),
            "straz_limitu" => Value::Bool(false),
            "pid" => stan.pid.map_or(Value::Null, |p| Value::from(i64::from(p))),
            "od" => Value::from(stan.od),
            "model" => Value::String(stan.model.clone()),
            "plik" => Value::String(stan.plik.to_string_lossy().into_owned()),
            "sesja_obca" => {
                let tl = self.tl.lock().unwrap_or_else(|e| e.into_inner());
                Value::String(tl.sesja())
            }
            "myslenie" => Value::String(
                self.myslenie
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .clone(),
            ),
            "fast" => self
                .fast
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .map_or(Value::Null, Value::Bool),
            "argumenty" => Value::Array(Vec::new()),
            "odcisk" => Value::Array(Vec::new()),
            "sekrety" => Value::Array(Vec::new()),
            "w" => Value::Null,
            _ => return Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        })
    }

    pub(crate) fn ustaw_atrybut(&self, nazwa: &str, wartosc: Arg<Obiekt>) -> Result<(), Blad> {
        match nazwa {
            "myslenie" => {
                *self.myslenie.lock().unwrap_or_else(|e| e.into_inner()) = arg_tekst(&wartosc);
                Ok(())
            }
            "fast" => {
                let v = arg_wartosc(&wartosc);
                *self.fast.lock().unwrap_or_else(|e| e.into_inner()) =
                    if v.is_null() { None } else { Some(prawdziwa(&v)) };
                Ok(())
            }
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }

    pub(crate) fn wywolaj_metode(
        &self,
        _sw: &SwiatNatywny,
        nazwa: &str,
        argumenty: &[Arg<Obiekt>],
        kwargs: Option<Value>,
    ) -> Result<Value, Blad> {
        match nazwa {
            "wyslij" => {
                let typ = arg_tekst(&argumenty[0]);
                let pola = kwargs.unwrap_or(Value::Null);
                Ok(Value::String(self.wyslij(&typ, pola.as_object())?))
            }
            "nastepne" => {
                let czas = arg_f64(&argumenty[0]);
                Ok(self.nastepne(czas)?.unwrap_or(Value::Null))
            }
            "bledy" => Ok(Value::String(self.bledy()?)),
            "sygnal" => {
                let sig = arg_liczba(&argumenty[0]) as i32;
                let kto = arg_tekst(&argumenty[1]);
                let dlaczego = arg_tekst(&argumenty[2]);
                self.sygnal(sig, &kto, &dlaczego)?;
                Ok(Value::Null)
            }
            "kod" => Ok(Value::from(self.kod()?)),
            "zamknij" => {
                let szybko = argumenty.first().is_some_and(prawda_arg);
                let dlaczego = argumenty
                    .get(1)
                    .map(arg_tekst)
                    .unwrap_or_else(|| "koniec pracy skrzynki".to_owned());
                self.zamknij(szybko, &dlaczego)?;
                Ok(Value::Null)
            }
            "linia_modelu" => Ok(Value::String(self.linia_modelu())),
            "ramka" => Ok(Value::Null),
            "limit" => Ok(Value::Null),
            _ => Err(Blad::komunikat(Rodzaj::BrakAtrybutu, nazwa)),
        }
    }
}

