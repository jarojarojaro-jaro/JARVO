//! Natywny serwer nadzorcy Jarva (`jarvo serwis`) na `jarvo_logika_instalacji::nadzorca`.
//!
//! Ta skrzynia daje wykonanie zależności nadzorcy: prawdziwe procesy (`Procesy`, `Proces`), sygnały (`Przerwanie`),
//! dziennik plikowy z rdzenia, kanał z `jarvo-kanal`, parser `jarvo_argumenty::delegowane::parsuj_serwis` i adaptery
//! do modułów rdzenia (`Sasiedzi`, `GlowneZaleznosci`, `RestartZaleznosci`). W argv usług Jarva z `jarvo/start.py`
//! (pomocnik aktualizacji) jest natywna binarka `std::env::current_exe()`; Python zostaje dla Hermesa, Komputera,
//! usługi wektorów, serwera MLX i kompilacji skarbca.

use jarvo_fundament::wspolne::Akcja;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::prawdziwa;
use jarvo_fundament::sciezki::Uklad;
use jarvo_logika_instalacji::cli::WynikParsowania;
use jarvo_logika_instalacji::nadzorca::{self, GlowneZaleznosci, Przerwanie};

mod briefy;
mod glowne;
mod http;
mod komputer;
mod procesy;
mod sasiedzi;
mod swiat;
mod sygnaly;
mod wiedza;

use glowne::Zaleznosci;

/// Polecenie `jarvo serwis`: argumenty po nazwie `serwis` (bez `serwis`).
///
/// Parsuje argumenty parserem `jarvo_argumenty::delegowane::parsuj_serwis` i wykonuje akcję nadzorcy: start na
/// pierwszym planie, `--status`, `--restart USLUGA`, `--stop` albo `--wznow`. Pomoc i błędy argumentów wypisuje
/// parser i zwraca kod 0 albo 2.
pub fn polecenie(argv: &[String]) -> Result<i32, Blad> {
    let (argumenty, reszta) = match jarvo_argumenty::delegowane::parsuj_serwis(argv)? {
        WynikParsowania::SystemExit(kod) => return Ok(kod.unwrap_or(0)),
        WynikParsowania::Ok { argumenty, reszta } => (argumenty, reszta),
    };
    if !reszta.is_empty() {
        let mut pelne = Vec::with_capacity(argv.len() + 1);
        pelne.push("serwis".to_owned());
        pelne.extend(argv.iter().cloned());
        if let Some(kod) = jarvo_argumenty::delegowane::pomoc(&pelne) {
            return Ok(kod);
        }
        wypisz(
            &format!("jarvo serwis: error: nieznane argumenty: {}", reszta.join(" ")),
            true,
        );
        return Ok(2);
    }
    let pola = match argumenty.jako_any().downcast_ref::<jarvo_argumenty::Argumenty>() {
        Some(a) => a.pola.clone(),
        None => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "parser serwisu zwrócił nieznany typ argumentów",
            ));
        }
    };
    let akcja = if pole_bool(&pola, "status") {
        Akcja::Status
    } else if let Some(nazwa) = pole_tekst(&pola, "restart") {
        Akcja::Restart(nazwa)
    } else if pole_bool(&pola, "stop") {
        Akcja::Stop
    } else if pole_bool(&pola, "wznow") {
        Akcja::Wznow
    } else {
        Akcja::Serwis
    };
    let sygnaly = Arc::new(sygnaly::Sygnaly::nowy());
    let z = Zaleznosci::nowy(sygnaly.clone());
    Ok(wykonaj_main(akcja, &z, sygnaly.as_ref()))
}

/// Restart bramy Jarva przez nadzorczę, gdy brama działa pod nim (`jarvo_logika_instalacji::nadzorca::zrestartuj_brame_z`).
pub fn zrestartuj_brame(u: &Uklad) -> Result<String, Blad> {
    let z = Zaleznosci::nowy(Arc::new(nadzorca::BezPrzerwania));
    nadzorca::zrestartuj_brame_z(u, &z)
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pola.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn pole_tekst(pola: &Value, klucz: &str) -> Option<String> {
    pola.get(klucz).and_then(Value::as_str).map(str::to_owned)
}

fn wykonaj_main(akcja: Akcja, z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> i32 {
    let u = match z.uklad() {
        Ok(u) => u,
        Err(e) => {
            z.wypisz(&nadzorca::tekst_bledu(&e), true);
            return 1;
        }
    };
    match &akcja {
        Akcja::Status | Akcja::Restart(_) => {
            let klient = match z.polacz(&u, 15.0) {
                Ok(k) => k,
                Err(e) => {
                    z.wypisz(&nadzorca::tekst_bledu(&e), true);
                    if nadzorca::czy_nie_dziala(&e) && nadzorca::zatrzymany(&u) {
                        z.wypisz(&nadzorca::komunikat_zatrzymany(&u), true);
                    }
                    return 1;
                }
            };
            match &akcja {
                Akcja::Status => match klient.status() {
                    Ok(stan) => {
                        let tekst = serde_json::to_string_pretty(&stan).unwrap_or_else(|_| "null".to_owned());
                        z.wypisz(&tekst, false);
                        0
                    }
                    Err(e) => {
                        z.wypisz(&nadzorca::tekst_bledu(&e), true);
                        if nadzorca::czy_nie_dziala(&e) && nadzorca::zatrzymany(&u) {
                            z.wypisz(&nadzorca::komunikat_zatrzymany(&u), true);
                        }
                        1
                    }
                },
                Akcja::Restart(nazwa) => match klient.restart(nazwa) {
                    Ok(_) => {
                        z.wypisz(&format!("{nazwa}: restart zlecony."), false);
                        0
                    }
                    Err(e) => {
                        z.wypisz(&nadzorca::tekst_bledu(&e), true);
                        if nadzorca::czy_nie_dziala(&e) && nadzorca::zatrzymany(&u) {
                            z.wypisz(&nadzorca::komunikat_zatrzymany(&u), true);
                        }
                        1
                    }
                },
                _ => 0,
            }
        }
        Akcja::Stop => stop_z_polecenia(&u, z, przerwanie),
        Akcja::Wznow | Akcja::Serwis => {
            let wznow = matches!(&akcja, Akcja::Wznow);
            if wznow {
                if let Err(e) = nadzorca::zdejmij_zatrzymanie(&u, przerwanie) {
                    z.wypisz(
                        &format!(
                            "Nie zdjąłem znacznika zatrzymania {}: {}",
                            nadzorca::plik_zatrzymania(&u).display(),
                            nadzorca::blad_py_string(&e)
                        ),
                        true,
                    );
                    return 1;
                }
            } else if nadzorca::zatrzymany(&u) {
                z.wypisz(&nadzorca::komunikat_zatrzymany(&u), false);
                return 0;
            }
            match nadzorca::zajety(&u, przerwanie) {
                Ok(true) => {
                    z.wypisz(&nadzorca::komunikat_juz_dziala(&u), true);
                    return 1;
                }
                Ok(false) => {}
                Err(e) => {
                    z.wypisz(&nadzorca::tekst_bledu(&e), true);
                    return 1;
                }
            }
            let env = match z.srodowisko(&u) {
                Ok(e) => e,
                Err(e) => {
                    z.wypisz(&nadzorca::tekst_bledu(&e), true);
                    return 1;
                }
            };
            let uslugi = match z.uslugi_jarva(&u, &env) {
                Ok(u) => u,
                Err(e) => {
                    z.wypisz(&nadzorca::tekst_bledu(&e), true);
                    return 1;
                }
            };
            match z.uruchom_serwis(&u, &env, uslugi) {
                Ok(kod) => kod,
                Err(e) => {
                    z.wypisz(&nadzorca::tekst_bledu(&e), true);
                    1
                }
            }
        }
    }
}

fn stop_z_polecenia(u: &Uklad, z: &dyn GlowneZaleznosci, przerwanie: &dyn Przerwanie) -> i32 {
    let powod = "jarvo serwis --stop";
    let klient = match z.polacz(u, 15.0) {
        Ok(k) => Some(k),
        Err(e) if nadzorca::czy_nie_dziala(&e) => None,
        Err(e) if nadzorca::czy_blad_nadzorcy(&e) => {
            z.wypisz(&nadzorca::tekst_bledu(&e), true);
            return 1;
        }
        Err(e) => {
            z.wypisz(&nadzorca::blad_py_string(&e), true);
            return 1;
        }
    };
    let odp = match klient {
        Some(k) => match k.stop(nadzorca::CZAS_ZATRZYMANIA + 10.0, powod) {
            Ok(odp) => Some(odp),
            Err(e) if nadzorca::czy_nie_dziala(&e) => None,
            Err(e) if nadzorca::czy_blad_nadzorcy(&e) => {
                z.wypisz(&nadzorca::tekst_bledu(&e), true);
                return 1;
            }
            Err(e) => {
                z.wypisz(&nadzorca::blad_py_string(&e), true);
                return 1;
            }
        },
        None => None,
    };
    let trwale = odp.as_ref().and_then(|o| o.get("trwale")).is_some_and(prawdziwa);
    if (odp.is_none() || !trwale)
        && let Err(e) = nadzorca::oznacz_zatrzymanie(u, powod)
    {
        z.wypisz(
            &format!(
                "Nie zapisałem znacznika zatrzymania ({}): autostart może uruchomić serwis znowu.",
                nadzorca::blad_py_string(&e)
            ),
            true,
        );
        return 1;
    }
    let _ = przerwanie;
    z.wypisz(
        &format!(
            "{} Autostart go nie uruchomi, aż do `jarvo up` albo `jarvo serwis --wznow`.",
            if odp.is_none() {
                "Nadzorca Jarva nie działał."
            } else {
                "Nadzorca Jarva zatrzymany."
            }
        ),
        false,
    );
    0
}

pub(crate) fn wypisz(tekst: &str, blad: bool) {
    let mut dane = Vec::with_capacity(tekst.len() + 1);
    dane.extend_from_slice(tekst.as_bytes());
    dane.push(b'\n');
    if blad {
        let mut err = io::stderr().lock();
        let _ = err.write_all(&dane);
        let _ = err.flush();
    } else {
        let mut out = io::stdout().lock();
        let _ = out.write_all(&dane);
        let _ = out.flush();
    }
}

pub(crate) fn blad_z_blad_i(blad: jarvo_logika_instalacji::instalator::BladI) -> Blad {
    use jarvo_logika_instalacji::instalator::BladI;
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
            Blad::komunikat(rodzaj, if tekst.is_empty() { typ } else { tekst })
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

pub(crate) fn blad_z_blad_l(blad: jarvo_logika_instalacji::lokalny_instalator::BladL) -> Blad {
    use jarvo_logika_instalacji::lokalny_instalator::BladL;
    match blad {
        BladL::Rdzen(b) => b,
        BladL::Instalacji(e) => e.do_blada(),
        BladL::Zewnetrzny(t) => Blad::komunikat(Rodzaj::Nadzorca, t),
        BladL::Przerwane => Blad::bez_sciezki(io::Error::new(io::ErrorKind::Interrupted, "przerwano")),
    }
}

pub(crate) fn normalizuj_blad_l(
    blad: jarvo_logika_instalacji::lokalny_instalator::BladL,
) -> jarvo_logika_instalacji::lokalny_instalator::BladL {
    use jarvo_logika_instalacji::lokalny_instalator::BladL;
    match blad {
        BladL::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::Model | Rodzaj::Pobieranie,
            tekst,
        }) => BladL::Zewnetrzny(tekst),
        inne => inne,
    }
}

pub(crate) fn pary_z_value(v: &Value) -> Vec<(String, String)> {
    match v {
        Value::Object(mapa) => mapa
            .iter()
            .map(|(k, v)| {
                let tekst = match v {
                    Value::String(s) => s.clone(),
                    inne => jarvo_fundament::json::tekst_pythona(inne),
                };
                (k.clone(), tekst)
            })
            .collect(),
        _ => Vec::new(),
    }
}

pub(crate) fn env_value_z_par(env: &[(String, String)]) -> Value {
    let mut mapa = Map::new();
    for (k, v) in env {
        mapa.insert(k.clone(), Value::String(v.clone()));
    }
    Value::Object(mapa)
}

pub(crate) fn srodowisko_parzyste(u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
    let mut baza = Map::new();
    for (k, v) in std::env::vars_os() {
        baza.insert(
            k.to_string_lossy().into_owned(),
            Value::String(v.to_string_lossy().into_owned()),
        );
    }
    let env = jarvo_logika_instalacji::srodowisko::srodowisko(u, &Value::Object(baza), None, None, None)?;
    Ok(pary_z_value(&env))
}

pub(crate) fn katalog_kodu() -> PathBuf {
    let argv0 = std::env::args_os().next().unwrap_or_default();
    let z_argv = if Path::new(&argv0).components().count() > 1 {
        Some(argv0)
    } else {
        jarvo_fundament::system::ktory(&argv0, None)
    };
    let program = z_argv
        .and_then(|p| jarvo_fundament::system::abspath(&p).ok())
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

pub(crate) fn katalog_aplikacji(u: &Uklad) -> PathBuf {
    let biez = jarvo_logika_instalacji::srodowisko::biezace(u);
    if let Some(Value::String(app)) = biez.get("app")
        && !app.is_empty()
    {
        let p = jarvo_fundament::system::pathlib(std::ffi::OsStr::new(app.as_str()));
        if p.join("vendor").join("natywne.lock.json").is_file() || p.join("jarvo").join("start.py").is_file() {
            return p;
        }
    }
    katalog_kodu()
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use jarvo_logika_instalacji::nadzorca::{
        BezPrzerwania, KlientApi, Usluga, blad_nie_dziala, oznacz_zatrzymanie, zatrzymany,
    };
    use std::collections::HashMap;
    use std::ffi::OsString;
    use std::sync::Mutex;

    struct KlientTest;

    impl KlientApi for KlientTest {
        fn status(&self) -> Result<Value, Blad> {
            Ok(serde_json::json!({"nadzorca": {"pid": 1}}))
        }

        fn restart(&self, _nazwa: &str) -> Result<Value, Blad> {
            Ok(serde_json::json!({"ok": true}))
        }

        fn stop(&self, _czekaj: f64, _powod: &str) -> Result<Value, Blad> {
            Ok(serde_json::json!({"ok": true, "trwale": true}))
        }
    }

    struct GlowneTest {
        u: Uklad,
        dziala: bool,
        wypisane: Mutex<Vec<(bool, String)>>,
    }

    impl GlowneTest {
        fn nowy(t: &Katalog, dziala: bool) -> Self {
            let env = HashMap::from([("JARVO_ROOT".to_owned(), OsString::from(t.sciezka()))]);
            GlowneTest {
                u: jarvo_fundament::sciezki::uklad(&env).unwrap(),
                dziala,
                wypisane: Mutex::new(Vec::new()),
            }
        }

        fn wykonaj(&self, akcja: Akcja) -> i32 {
            self.wypisane.lock().unwrap().clear();
            wykonaj_main(akcja, self, &BezPrzerwania)
        }

        fn wypisal(&self, blad: bool, tekst: &str) -> bool {
            self.wypisane
                .lock()
                .unwrap()
                .iter()
                .any(|(b, t)| *b == blad && t.contains(tekst))
        }
    }

    impl GlowneZaleznosci for GlowneTest {
        fn uklad(&self) -> Result<Uklad, Blad> {
            Ok(self.u.clone())
        }

        fn wypisz(&self, tekst: &str, blad: bool) {
            self.wypisane.lock().unwrap().push((blad, tekst.to_owned()));
        }

        fn polacz(&self, _u: &Uklad, _limit: f64) -> Result<Box<dyn KlientApi>, Blad> {
            if self.dziala {
                Ok(Box::new(KlientTest))
            } else {
                Err(blad_nie_dziala("Nadzorca Jarva nie działa"))
            }
        }

        fn srodowisko(&self, _u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
            Ok(Vec::new())
        }

        fn uslugi_jarva(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<Vec<Usluga>, Blad> {
            Ok(Vec::new())
        }

        fn uruchom_serwis(&self, _u: &Uklad, _env: &[(String, String)], _uslugi: Vec<Usluga>) -> Result<i32, Blad> {
            Ok(0)
        }
    }

    #[test]
    fn znacznik_zatrzymania_wstrzymuje_start_az_do_wznowienia() {
        let t = Katalog::nowy();
        let z = GlowneTest::nowy(&t, false);
        oznacz_zatrzymanie(&z.u, "jarvo down").unwrap();
        assert_eq!(z.wykonaj(Akcja::Serwis), 0);
        assert!(z.wypisal(false, "zatrzymany (jarvo down"));
        assert_eq!(z.wykonaj(Akcja::Status), 1);
        assert!(z.wypisal(true, "Nadzorca Jarva nie działa"));
        assert!(z.wypisal(true, "jarvo up"));
        assert_eq!(z.wykonaj(Akcja::Wznow), 0);
        assert!(!zatrzymany(&z.u));
        assert_eq!(z.wykonaj(Akcja::Stop), 0);
        assert!(z.wypisal(false, "nie działał"));
        assert!(zatrzymany(&z.u));
    }

    #[test]
    fn status_restart_i_stop_dzialajacego_nadzorcy() {
        let t = Katalog::nowy();
        let z = GlowneTest::nowy(&t, true);
        assert_eq!(z.wykonaj(Akcja::Status), 0);
        assert!(z.wypisal(false, "\"pid\": 1"));
        assert_eq!(z.wykonaj(Akcja::Restart("a".to_owned())), 0);
        assert!(z.wypisal(false, "a: restart zlecony."));
        assert_eq!(z.wykonaj(Akcja::Stop), 0);
        assert!(z.wypisal(false, "Nadzorca Jarva zatrzymany."));
    }
}
