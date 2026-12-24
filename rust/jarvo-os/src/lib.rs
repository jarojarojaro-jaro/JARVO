//! `jarvo flota os` i `jarvo flota stop` bez Pythona: wykonanie cech `jarvo_logika_instalacji::os_floty_cli`.
//!
//! Odczyt osi floty (`os-floty.db`, tylko do odczytu) jest portem `lista`, `szukaj`, `wpis`, `normuj`,
//! `slowa_frazy` i `fragment` z `hq/plugin/os_floty.py` (c69cbc2b). `flota stop` zapisuje odwołanie, woła Hermesa
//! jako proces (`kanban comment`, `kanban archive`) i zatrzymuje scope'y zadania przez `sprzatanie_kart`.

mod czas;
mod czytanie;
pub mod miejsce;
mod miejsce_polecenie;
pub mod zuzycie;

use std::collections::HashMap;
use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::hermes;
use jarvo_logika_instalacji::os_floty_cli as rdzen;
use jarvo_logika_instalacji::os_floty_cli::{
    ArgumentyFlota, ArgumentyStop, TrybFloty, Wyjscie, ZaleznosciFlota, ZaleznosciOdwolania, ZaleznosciStop, Zegar,
};
use jarvo_narzedzia::sprzatanie_kart;

/// `jarvo flota os` i `jarvo flota stop`: `pola` to namespace argparse (`flota_polecenie`, `pelne`, `szukaj`,
/// `dzien`, `agent`, `json`, a dla stop `zadanie` i `powod`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &serde_json::Value) -> Result<i32, Blad> {
    if pola.get("flota_polecenie").and_then(Value::as_str) == Some("miejsce") {
        return miejsce_polecenie::polecenie(u, env, pola);
    }
    let argumenty = argumenty_flota(pola)?;
    let mut zaleznosci = ZaleznosciFlotaImpl { u, env, pola };
    let mut wyjscie = WyjscieStandardowe;
    let mut zegar = ZegarSystemowy;
    let kod = rdzen::polecenie_flota(&argumenty, &mut zaleznosci, &mut wyjscie, &mut zegar)?;
    Ok(i32::try_from(kod).unwrap_or(1))
}

fn blad_zlego_typu(nazwa: &str, v: &Value) -> Blad {
    let typ = typ_pythona(v);
    Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!("argument {nazwa}: oczekiwano napisu, jest {typ}"),
    )
}

fn tekst_prawdziwy(pola: &Value, nazwa: &str) -> Result<Option<String>, Blad> {
    match pola.get(nazwa) {
        None | Some(Value::Null) => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(v) => Err(blad_zlego_typu(nazwa, v)),
    }
}

fn tekst_obecny(pola: &Value, nazwa: &str) -> Result<Option<String>, Blad> {
    match pola.get(nazwa) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(v) => Err(blad_zlego_typu(nazwa, v)),
    }
}

fn wymagany_tekst(pola: &Value, nazwa: &str) -> Result<String, Blad> {
    match pola.get(nazwa) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(v) => Err(blad_zlego_typu(nazwa, v)),
        None => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'dict' object has no attribute '{nazwa}'"),
        )),
    }
}

fn powod_z_pola(pola: &Value) -> Result<Vec<String>, Blad> {
    match pola.get("powod") {
        Some(Value::Array(lista)) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for v in lista {
                match v {
                    Value::String(s) => wynik.push(s.clone()),
                    inne => {
                        let typ = typ_pythona(inne);
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("powod: element nie jest napisem ({typ})"),
                        ));
                    }
                }
            }
            Ok(wynik)
        }
        Some(Value::String(s)) => Ok(s.chars().map(|z| z.to_string()).collect()),
        Some(v) => Err(blad_zlego_typu("powod", v)),
        None => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "'dict' object has no attribute 'powod'",
        )),
    }
}

fn argumenty_flota(pola: &Value) -> Result<ArgumentyFlota, Blad> {
    let tryb = match pola.get("flota_polecenie").and_then(Value::as_str) {
        Some("stop") => TrybFloty::Stop,
        Some("os") => TrybFloty::Os,
        _ => TrybFloty::Inny,
    };
    Ok(ArgumentyFlota {
        tryb,
        pelne: tekst_prawdziwy(pola, "pelne")?,
        szukaj: tekst_obecny(pola, "szukaj")?,
        dzien: tekst_prawdziwy(pola, "dzien")?,
        agent: tekst_prawdziwy(pola, "agent")?,
        json: pola.get("json").is_some_and(prawdziwa),
    })
}

fn argumenty_stop(pola: &Value) -> Result<ArgumentyStop, Blad> {
    let zadanie = wymagany_tekst(pola, "zadanie")?;
    let powod = powod_z_pola(pola)?;
    let json = pola.get("json").is_some_and(prawdziwa);
    Ok(ArgumentyStop { zadanie, powod, json })
}

fn karta_ok(karta: &str) -> bool {
    let Some(hex) = karta.strip_prefix("t_") else {
        return false;
    };
    (4..=32).contains(&hex.len()) && hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

#[derive(Debug, Default)]
struct ZegarSystemowy;

impl Zegar<Blad> for ZegarSystemowy {
    fn strftime(&mut self, format: &str, ts: Option<f64>) -> Result<String, Blad> {
        czas::strftime(format, ts)
    }

    fn monotonic(&mut self) -> Result<f64, Blad> {
        Ok(czas::monotonic())
    }
}

#[derive(Debug, Default)]
struct WyjscieStandardowe;

fn pisz(wyjscie: &mut impl Write, tekst: &str) -> Result<(), Blad> {
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

impl Wyjscie<Blad> for WyjscieStandardowe {
    fn stdout(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut wyjscie = std::io::stdout().lock();
        pisz(&mut wyjscie, tekst)
    }

    fn stderr(&mut self, tekst: &str) -> Result<(), Blad> {
        let mut wyjscie = std::io::stderr().lock();
        pisz(&mut wyjscie, tekst)
    }
}

#[derive(Debug)]
struct ZaleznosciStopImpl<'a> {
    u: &'a Uklad,
    env: &'a HashMap<String, String>,
}

impl ZaleznosciStop<Blad> for ZaleznosciStopImpl<'_> {
    fn karta_ok(&mut self, karta: &str) -> Result<bool, Blad> {
        Ok(karta_ok(karta))
    }

    fn odwolaj(&mut self, karta: &str, powod: &str) -> Result<Value, Blad> {
        let mut zaleznosci = ZaleznosciOdwolaniaImpl {
            u: self.u,
            env: self.env,
        };
        let mut zegar = ZegarSystemowy;
        rdzen::odwolaj(karta, powod, &mut zaleznosci, &mut zegar)
    }
}

#[derive(Debug)]
struct ZaleznosciOdwolaniaImpl<'a> {
    u: &'a Uklad,
    env: &'a HashMap<String, String>,
}

impl ZaleznosciOdwolania<Blad> for ZaleznosciOdwolaniaImpl<'_> {
    type Env = Value;

    fn zapisz_odwolanie(&mut self, karta: &str, powod: &str) -> Result<(), Blad> {
        let mut czas = || Ok::<f64, Blad>(czas::epoch());
        sprzatanie_kart::zapisz_odwolanie(&self.u.dane, karta, powod, None, &mut czas)
    }

    fn checkout(&mut self) -> Result<Option<String>, Blad> {
        let biezace = jarvo_logika_instalacji::srodowisko::biezace(self.u);
        match biezace.get("hermes") {
            Some(Value::String(s)) if !s.is_empty() => Ok(Some(s.clone())),
            Some(v) if prawdziwa(v) => Err(blad_zlego_typu("hermes", v)),
            _ => Ok(None),
        }
    }

    fn srodowisko(&mut self) -> Result<Self::Env, Blad> {
        let mut klucze: Vec<&String> = self.env.keys().collect();
        klucze.sort();
        let mut mapa = Map::new();
        for k in klucze {
            if let Some(v) = self.env.get(k.as_str()) {
                mapa.insert(k.clone(), Value::String(v.clone()));
            }
        }
        jarvo_logika_instalacji::srodowisko::srodowisko(self.u, &Value::Object(mapa), None, None, None)
    }

    fn uruchom_hermes(&mut self, checkout: &str, argumenty: &[String], env: &Self::Env) -> Result<i64, Blad> {
        let argv = hermes::argv_hermesa(Path::new(checkout), argumenty);
        let Some((program, reszta)) = argv.split_first() else {
            return Ok(-1);
        };
        let mut polecenie = Command::new(program);
        polecenie.args(reszta);
        polecenie.current_dir(checkout);
        polecenie.env_clear();
        let mapa = match env {
            Value::Object(mapa) => mapa,
            inne => {
                let typ = typ_pythona(inne);
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("env: oczekiwano słownika, jest {typ}"),
                ));
            }
        };
        for (k, v) in mapa {
            let wartosc = match v {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
            polecenie.env(k.as_str(), wartosc.as_str());
        }
        let mut przerwanie = || Ok::<(), Blad>(());
        let mut sen = |sekundy: f64| proces::spij::<Blad>(sekundy);
        let wynik = proces::wynik::<Blad>(
            &mut polecenie,
            Duration::from_secs(60),
            false,
            None,
            &mut przerwanie,
            &mut sen,
        );
        match wynik {
            Ok(Ok(Some(wyjscie))) => Ok(i64::from(proces::kod(wyjscie.status))),
            Ok(Ok(None)) | Ok(Err(_)) => Ok(-1),
            Err(blad) => Err(blad),
        }
    }

    fn zatrzymaj_karte(&mut self, karta: &str) -> Result<(Vec<String>, Vec<String>), Blad> {
        let mut uruchom = UruchomReal;
        let mut spij = |sekundy: f64| proces::spij::<Blad>(sekundy);
        let mut zegar = || Ok::<f64, Blad>(czas::monotonic());
        let mut przerwanie = || Ok::<(), Blad>(());
        let mut systemctl = || Ok::<Option<OsString>, Blad>(sprzatanie_kart::systemctl());
        sprzatanie_kart::zatrzymaj_karte(
            karta,
            sprzatanie_kart::CZAS_NA_KONIEC,
            &mut systemctl,
            &mut uruchom,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
    }
}

struct UruchomReal;

impl sprzatanie_kart::Uruchom<Blad> for UruchomReal {
    type Wynik = Output;

    fn uruchom(&mut self, argv: &[OsString]) -> Result<Output, sprzatanie_kart::BladUruchomienia<Blad>> {
        let Some((program, reszta)) = argv.split_first() else {
            return Err(sprzatanie_kart::BladUruchomienia::Nieudane);
        };
        let mut polecenie = Command::new(program);
        polecenie.args(reszta);
        let mut przerwanie = || Ok::<(), Blad>(());
        let mut sen = |sekundy: f64| proces::spij::<Blad>(sekundy);
        let wynik = proces::wynik::<Blad>(
            &mut polecenie,
            Duration::from_secs(10),
            false,
            None,
            &mut przerwanie,
            &mut sen,
        );
        match wynik {
            Ok(Ok(Some(wyjscie))) => Ok(wyjscie),
            Ok(Ok(None)) | Ok(Err(_)) => Err(sprzatanie_kart::BladUruchomienia::Nieudane),
            Err(blad) => Err(sprzatanie_kart::BladUruchomienia::Inne(blad)),
        }
    }

    fn odczytaj(&mut self, wynik: &Output) -> Result<sprzatanie_kart::WynikUruchomienia, Blad> {
        Ok(sprzatanie_kart::WynikUruchomienia {
            returncode: i64::from(proces::kod(wynik.status)),
            stdout: proces::tekst(&wynik.stdout),
        })
    }
}

#[derive(Debug)]
struct ZaleznosciFlotaImpl<'a> {
    u: &'a Uklad,
    env: &'a HashMap<String, String>,
    pola: &'a Value,
}

impl ZaleznosciFlota<Blad> for ZaleznosciFlotaImpl<'_> {
    fn polecenie_stop(&mut self) -> Result<i64, Blad> {
        let argumenty = argumenty_stop(self.pola)?;
        let mut zaleznosci = ZaleznosciStopImpl {
            u: self.u,
            env: self.env,
        };
        let mut wyjscie = WyjscieStandardowe;
        rdzen::polecenie_stop(&argumenty, &mut zaleznosci, &mut wyjscie)
    }

    fn os_floty(&mut self) -> Result<(), Blad> {
        Ok(())
    }

    fn plik_bazy(&mut self) -> Result<PathBuf, Blad> {
        let dane = self.u.jarvo_dane();
        Ok(rdzen::plik_bazy(&dane))
    }

    fn wpis(&mut self, plik: &Path, id: &str) -> Result<Option<Value>, Blad> {
        czytanie::wpis(plik, id)
    }

    fn slowa_frazy(&mut self, fraza: &str) -> Result<bool, Blad> {
        Ok(!czytanie::slowa_frazy(fraza).is_empty())
    }

    fn szukaj(&mut self, plik: &Path, q: &str, agent: Option<&str>) -> Result<Value, Blad> {
        czytanie::szukaj(plik, Some(q), agent, czytanie::SZUKAJ_MAKS)
    }

    fn dzien_ok(&mut self, dzien: &str) -> Result<bool, Blad> {
        Ok(czytanie::dzien_ok(dzien))
    }

    fn lista(&mut self, plik: &Path, dzien: Option<&str>, agent: Option<&str>) -> Result<Value, Blad> {
        czytanie::lista(plik, dzien, agent, None, None)
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    #[test]
    fn karta_ok_jak_fullmatch() {
        assert!(karta_ok("t_5b554892"));
        assert!(karta_ok("t_abcd"));
        assert!(karta_ok("t_0123456789abcdef0123456789abcdef"));
        assert!(!karta_ok("t_abc"));
        assert!(!karta_ok("t_ABCD"));
        assert!(!karta_ok("t_0123456789abcdef0123456789abcdef0"));
        assert!(!karta_ok("k:t_5b554892"));
        assert!(!karta_ok(" t_5b554892"));
    }

    #[test]
    fn namespace_argparse_jak_w_pythonie() {
        let a = argumenty_flota(&json!({"flota_polecenie": "os", "pelne": null, "szukaj": "",
            "dzien": "2026-11-28", "agent": "", "json": false}))
        .unwrap();
        assert_eq!(a.tryb, TrybFloty::Os);
        assert_eq!(a.pelne, None);
        assert_eq!(a.szukaj.as_deref(), Some(""));
        assert_eq!(a.dzien.as_deref(), Some("2026-11-28"));
        assert_eq!(a.agent, None);
        assert!(!a.json);

        let b = argumenty_flota(&json!({"flota_polecenie": "stop"})).unwrap();
        assert_eq!(b.tryb, TrybFloty::Stop);
        let c = argumenty_flota(&json!({"flota_polecenie": null})).unwrap();
        assert_eq!(c.tryb, TrybFloty::Inny);
        let d = argumenty_flota(&json!({"flota_polecenie": "os", "pelne": "", "dzien": "0", "json": 1})).unwrap();
        assert_eq!(d.pelne, None);
        assert_eq!(d.dzien.as_deref(), Some("0"));
        assert!(d.json);
    }

    #[test]
    fn stop_argumenty_jak_w_pythonie() {
        let a =
            argumenty_stop(&json!({"zadanie": " t_5b554892 ", "powod": ["Nie", "ponawiaj"], "json": true})).unwrap();
        assert_eq!(a.zadanie, " t_5b554892 ");
        assert_eq!(a.powod, vec!["Nie".to_owned(), "ponawiaj".to_owned()]);
        assert!(a.json);
        assert!(argumenty_stop(&json!({"powod": ["x"]})).is_err());
        assert!(argumenty_stop(&json!({"zadanie": "t_1", "powod": [1]})).is_err());
    }
}
