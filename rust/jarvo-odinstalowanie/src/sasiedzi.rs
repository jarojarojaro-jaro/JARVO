//! Sąsiedzi odinstalowania w Ruście: instalator (`korzen_domyslny`, `bezwzgledny`), kanał nadzorcy,
//! autostart, dziennik zmian hosta, wpis w „Aplikacje” i skan śladów.

use std::collections::HashMap;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj, sygnaly, system};
use jarvo_logika_instalacji::instalator;
use jarvo_logika_instalacji::odinstalowanie::{self as rdzen, BladOd, Otoczenie, Sasiedzi, Wywolanie, Zaplecze};
use jarvo_logika_instalacji::{autostart, nadzorca, zmiany_hosta};

use crate::{blad_i_do_od, env_tekst};

/// Rejestr HKCU dla `zmiany_hosta` i autostartu (tylko Windows; poza nim metody nie są wołane).
#[derive(Debug, Clone, Copy)]
struct RejestrNatywny;

impl<E: From<Blad>> zmiany_hosta::Rejestr<E> for RejestrNatywny {
    fn czytaj(&self, klucz: &str, nazwa: &str) -> Result<Option<(String, i64)>, E> {
        zmiany_hosta::rejestr_czytaj(klucz, nazwa).map_err(E::from)
    }

    fn zapisz(&self, klucz: &str, nazwa: &str, wartosc: &str, typ: i64) -> Result<(), E> {
        zmiany_hosta::rejestr_zapisz(klucz, nazwa, wartosc, typ).map_err(E::from)
    }

    fn usun(&self, klucz: &str, nazwa: &str) -> Result<(), E> {
        zmiany_hosta::rejestr_usun(klucz, nazwa).map_err(E::from)
    }

    fn oglos(&self) -> Result<(), E> {
        zmiany_hosta::oglos_srodowisko().map_err(E::from)
    }
}

fn env_do_os(env: &Map<String, Value>) -> HashMap<String, OsString> {
    let mut mapa = HashMap::new();
    for (klucz, wartosc) in env {
        let tekst = match wartosc {
            Value::String(s) => s.clone(),
            Value::Null => continue,
            inne => jarvo_fundament::json::tekst_pythona(inne),
        };
        mapa.insert(klucz.clone(), OsString::from(tekst));
    }
    mapa
}

fn autostart_stan_natywny<E: From<Blad>>(
    u: &Uklad,
    env: &Map<String, Value>,
    wykonaj: &mut autostart::Wykonaj<'_, E>,
) -> Result<Value, E> {
    let system_auto = autostart::system_wybierz(None).map_err(E::from)?;
    let kto_windows = if system_auto == "windows" {
        autostart::uzytkownik_windows().map_err(E::from)?
    } else {
        String::new()
    };
    let kto_posix = if system_auto == "linux" {
        autostart::uzytkownik_posix().map_err(E::from)?
    } else {
        String::new()
    };
    let uid = if system_auto == "macos" { autostart::uid() } else { 0 };
    let env_os = env_do_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_ref: &dyn zmiany_hosta::Rejestr<E> = &rejestr;
    let rejestr_op = if system_auto == "windows" {
        Some(rejestr_ref)
    } else {
        None
    };
    autostart::stan::<E>(
        u,
        wykonaj,
        Some(system_auto.as_str()),
        None,
        rejestr_op,
        &env_os,
        &kto_windows,
        &kto_posix,
        uid,
    )
}

fn autostart_wylacz_natywny<E: From<Blad>>(
    u: &Uklad,
    env: &Map<String, Value>,
    wykonaj: &mut autostart::Wykonaj<'_, E>,
) -> Result<Value, E> {
    let system_auto = autostart::system_wybierz(None).map_err(E::from)?;
    let kto_windows = if system_auto == "windows" {
        autostart::uzytkownik_windows().map_err(E::from)?
    } else {
        String::new()
    };
    let uid = if system_auto == "macos" { autostart::uid() } else { 0 };
    let env_os = env_do_os(env);
    let rejestr = RejestrNatywny;
    let rejestr_ref: &dyn zmiany_hosta::Rejestr<E> = &rejestr;
    let rejestr_op = if system_auto == "windows" {
        Some(rejestr_ref)
    } else {
        None
    };
    autostart::wylacz::<E>(
        u,
        wykonaj,
        Some(system_auto.as_str()),
        None,
        rejestr_op,
        &env_os,
        None,
        &kto_windows,
        uid,
    )
}

fn sen_przerwanie(sekundy: f64) -> Result<(), BladOd> {
    let mut pozostalo = Duration::try_from_secs_f64(sekundy.max(0.0)).unwrap_or(Duration::ZERO);
    while !pozostalo.is_zero() {
        sygnaly::sprawdz().map_err(|_| BladOd::Przerwanie)?;
        let krok = pozostalo.min(Duration::from_millis(100));
        thread::sleep(krok);
        pozostalo -= krok;
    }
    sygnaly::sprawdz().map_err(|_| BladOd::Przerwanie)
}

fn nadzorca_zyje(u: &Uklad) -> bool {
    jarvo_kanal::stan_z_pliku(u)
        .ok()
        .and_then(|v| v.get("dziala").and_then(Value::as_bool))
        .unwrap_or(false)
}

fn typ_bledu_od(e: &BladOd) -> String {
    match e {
        BladOd::Blad(b) => instalator::nazwa_wyjatku_rdzenia(b),
        _ => e.typ(),
    }
}

fn blad_autostartu_do_wywolania(e: BladOd) -> BladOd {
    let (typ, oserror, blad_autostartu) = match &e {
        BladOd::Blad(Blad::Komunikat {
            rodzaj: Rodzaj::Autostart,
            ..
        }) => ("BladAutostartu".to_owned(), false, true),
        BladOd::Blad(Blad::Komunikat {
            rodzaj: Rodzaj::ZlaWartosc,
            ..
        }) => ("ValueError".to_owned(), false, true),
        BladOd::Blad(Blad::System { .. }) => (typ_bledu_od(&e), true, true),
        BladOd::Blad(Blad::Komunikat {
            rodzaj: Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
            ..
        }) => (typ_bledu_od(&e), true, true),
        _ => (typ_bledu_od(&e), false, false),
    };
    BladOd::Wywolanie(Wywolanie {
        typ,
        tekst: e.tekst(),
        import_error: false,
        blad_instalacji: false,
        blad_autostartu,
        oserror,
    })
}

/// Sąsiedzi odinstalowania: instalator, nadzorca, autostart, dziennik zmian hosta i skan śladów.
#[derive(Debug, Clone, Copy)]
pub(crate) struct SasiedziNatywni;

impl Sasiedzi for SasiedziNatywni {
    fn korzen_domyslny(&self, u: &Uklad, env: &Map<String, Value>) -> Result<bool, BladOd> {
        let h = env_tekst(env);
        instalator::korzen_domyslny(u, Some(&h)).map_err(blad_i_do_od)
    }

    fn bezwzgledny(&self, u: &Uklad) -> Result<Uklad, BladOd> {
        instalator::bezwzgledny(u).map_err(blad_i_do_od)
    }

    fn z_katalogiem_biezacym(&self, katalog: &Path, f: &mut dyn FnMut() -> Result<i32, BladOd>) -> Result<i32, BladOd> {
        let Ok(stary) = std::env::current_dir() else {
            return f();
        };
        if std::env::set_current_dir(katalog).is_err() {
            return f();
        }
        struct Przywroc(PathBuf);
        impl Drop for Przywroc {
            fn drop(&mut self) {
                let _ = std::env::set_current_dir(&self.0);
            }
        }
        let _przywroc = Przywroc(stary);
        f()
    }

    fn oznacz_zatrzymanie(&self, u: &Uklad, _ot: &mut dyn Otoczenie, powod: &str) -> Result<(), BladOd> {
        match nadzorca::oznacz_zatrzymanie(u, powod) {
            Ok(()) => Ok(()),
            Err(e) => {
                let opis = match &e {
                    Blad::System { zrodlo, .. } => zrodlo
                        .raw_os_error()
                        .map(system::opis_bledu)
                        .unwrap_or_else(|| zrodlo.to_string()),
                    _ => e.to_string(),
                };
                let sciezka = rdzen::tekst_sciezki(&nadzorca::plik_zatrzymania(u));
                Err(BladOd::Wywolanie(Wywolanie {
                    typ: "BladInstalacji".to_owned(),
                    tekst: format!(
                        "nie zapisałem znacznika zatrzymania {sciezka} ({opis}): autostart może uruchomić serwis \
                         znowu"
                    ),
                    import_error: false,
                    blad_instalacji: true,
                    blad_autostartu: false,
                    oserror: false,
                }))
            }
        }
    }

    fn stan_serwisu(&self, u: &Uklad, _ot: &mut dyn Otoczenie) -> Result<(Option<Value>, String), BladOd> {
        if !u.stan.is_dir() {
            return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
        }
        match jarvo_kanal::status(u) {
            Ok(stan) => {
                let wartosc = if stan.is_object() {
                    stan
                } else {
                    let mut mapa = Map::new();
                    mapa.insert("stan".to_owned(), stan);
                    Value::Object(mapa)
                };
                Ok((Some(wartosc), String::new()))
            }
            Err(e) => {
                let opis: String = system::py_strip(&e.to_string()).chars().take(160).collect();
                let opis = if opis.is_empty() {
                    instalator::nazwa_wyjatku_rdzenia(&e)
                } else {
                    opis
                };
                Ok((None, opis))
            }
        }
    }

    fn zatrzymaj_serwis(&self, u: &Uklad, ot: &mut dyn Otoczenie, powod: &str) -> Result<bool, BladOd> {
        if self.stan_serwisu(u, ot)?.0.is_none() {
            return Ok(false);
        }
        let limit = instalator::CZAS_STOPU.max(nadzorca::CZAS_ZATRZYMANIA + 10.0);
        let koniec = Instant::now() + Duration::from_secs_f64(limit);
        let powod_stop = if powod.is_empty() {
            "zatrzymanie z polecenia jarvo"
        } else {
            powod
        };
        let _ = jarvo_kanal::stop(u, limit, powod_stop);
        loop {
            let stan = self.stan_serwisu(u, ot)?.0;
            if stan.is_none() && !nadzorca_zyje(u) {
                return Ok(true);
            }
            if Instant::now() >= koniec {
                return Err(BladOd::Wywolanie(Wywolanie {
                    typ: "BladInstalacji".to_owned(),
                    tekst: format!(
                        "serwis nie zatrzymał się w {} s; zobacz `jarvo logs nadzorca` i spróbuj jeszcze raz.",
                        limit as i64
                    ),
                    import_error: false,
                    blad_instalacji: true,
                    blad_autostartu: false,
                    oserror: false,
                }));
            }
            sen_przerwanie(1.0)?;
        }
    }

    fn stan_autostartu(
        &self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
    ) -> Result<Map<String, Value>, BladOd> {
        let env = ot.env()?;
        let mut wykonaj = |argv: &[String]| z.wykonaj(argv);
        let wynik = autostart_stan_natywny::<BladOd>(u, &env, &mut wykonaj)?;
        Ok(wynik.as_object().cloned().unwrap_or_default())
    }

    fn autostart_wylacz(
        &self,
        u: &Uklad,
        ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
    ) -> Result<Map<String, Value>, BladOd> {
        let env = ot.env()?;
        let mut wykonaj = |argv: &[String]| z.wykonaj(argv);
        match autostart_wylacz_natywny::<BladOd>(u, &env, &mut wykonaj) {
            Ok(v) => Ok(v.as_object().cloned().unwrap_or_default()),
            Err(BladOd::Przerwanie) => Err(BladOd::Przerwanie),
            Err(e) => Err(blad_autostartu_do_wywolania(e)),
        }
    }

    fn wpisy_zmian_hosta(&self, u: &Uklad) -> Result<Vec<Value>, BladOd> {
        zmiany_hosta::wpisy(u).map_err(BladOd::Blad)
    }

    fn zapomnij_plik(&self, u: &Uklad, szczegoly: &Map<String, Value>) -> Result<usize, BladOd> {
        let mut przerwanie = || sygnaly::sprawdz();
        zmiany_hosta::zapomnij::<BladOd>(u, "plik", Value::Object(szczegoly.clone()), &mut przerwanie)
    }

    fn cofnij_zmiany(
        &self,
        u: &Uklad,
        _ot: &mut dyn Otoczenie,
        z: &mut dyn Zaplecze,
        log: &mut dyn FnMut(&str) -> Result<(), BladOd>,
    ) -> Result<Vec<Value>, BladOd> {
        let mut wykonaj = |argv: &[String]| z.wykonaj(argv);
        let rejestr = RejestrNatywny;
        let rejestr_ref: &dyn zmiany_hosta::Rejestr<BladOd> = &rejestr;
        let rejestr_op = if cfg!(windows) { Some(rejestr_ref) } else { None };
        let mut na_opis = |e: &BladOd| Some(format!("{}: {}", typ_bledu_od(e), e.tekst()));
        let mut log_fn = |tekst: &str| log(tekst);
        let log_ref: &mut zmiany_hosta::Log<'_, BladOd> = &mut log_fn;
        let log_op = Some(log_ref);
        let mut przerwanie = || sygnaly::sprawdz();
        zmiany_hosta::cofnij::<BladOd>(u, &mut wykonaj, None, rejestr_op, log_op, &mut na_opis, &mut przerwanie)
    }

    fn korzen_polecenia(&self, tekst: &str) -> Result<Option<String>, BladOd> {
        Ok(instalator::korzen_polecenia(tekst))
    }

    fn znacznik(&self) -> Result<String, BladOd> {
        Ok(instalator::ZNACZNIK.to_owned())
    }

    fn czytaj_path_uzytkownika(&self, _ot: &mut dyn Otoczenie) -> Result<Option<String>, BladOd> {
        if !cfg!(windows) {
            return Ok(None);
        }
        match zmiany_hosta::rejestr_czytaj(zmiany_hosta::ENV, "Path") {
            Ok(Some((wartosc, _))) => Ok(Some(wartosc)),
            Ok(None) => Ok(None),
            Err(Blad::System { .. })
            | Err(Blad::Komunikat {
                rodzaj: Rodzaj::System, ..
            }) => Ok(None),
            Err(e) => Err(BladOd::Blad(e)),
        }
    }

    fn klucz_path(&self, wpis: &str) -> Result<String, BladOd> {
        Ok(zmiany_hosta::klucz_path(wpis))
    }

    fn python_w_korzeniu(&self, u: &Uklad) -> Result<Option<PathBuf>, BladOd> {
        let Ok(exe) = std::env::current_exe() else {
            return Ok(None);
        };
        let exe = rdzen::tekst_sciezki(&exe);
        rdzen::python_w_korzeniu_z(u, "", &exe)
    }

    fn dom(&self) -> Result<PathBuf, BladOd> {
        system::dom().map_err(BladOd::Blad)
    }
}
