//! `jarvo stan [temat…]` natywnie: stan tej instalacji jednym poleceniem, tylko odczyt i bez modelu.
//!
//! Logika części i raportu jest w `jarvo_logika_instalacji::stan`; ta skrzynia wykonuje cechy `Czesci` i `Zaleznosci`
//! na systemie (procesy systemowe i pliki) oraz polecenie `stan` z nazwą przestrzeni argparse.

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::io::{self, Write};
use std::process::Command;
use std::time::Duration;

use serde_json::Value;

use jarvo_fundament::json::typ_pythona;
use jarvo_fundament::proces;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::stan::{self, BladModulu, BladStan, Czesci, OpisCzesci, ProgiWiedzy, Zaleznosci};
use jarvo_logika_instalacji::zmiany_hosta;

/// Limit czasu jednego programu systemowego w `wolaj` (jak `wolaj(argv, czas=6.0)` w oryginale).
const CZAS_POLECENIA: f64 = 6.0;

/// Działania sąsiednich modułów Jarva, których `jarvo stan` używa w częściach `serwis`, `wiedza` i `telefony`.
pub trait Zrodla {
    /// Wynik `cli.opis_statusu(cli.zbierz_status(u, ot))` dla części `serwis`.
    fn serwis_status(&self, u: &Uklad) -> Result<String, Blad>;
    /// `(kod, tekst)` z `wiedza_cli.polecenie_wiedza_status(u, SimpleNamespace(json=False), [], ot)`.
    fn wiedza_status(&self, u: &Uklad) -> Result<(i64, String), Blad>;
    /// Progi kompilacji skarbca z `wiedza_cli.wiedza_lib(...)`.
    fn wiedza_progi(&self, u: &Uklad) -> Result<ProgiWiedzy, Blad>;
    /// Tekst z `telefon.polecenie_status(u, SimpleNamespace(json=False), (), ot)` dla części `telefony`.
    fn telefony_status(&self, u: &Uklad) -> Result<String, Blad>;
}

struct ZaleznosciZrodel<'a> {
    z: &'a dyn Zrodla,
}

impl Zaleznosci<BladStan> for ZaleznosciZrodel<'_> {
    type Ot = ();

    fn serwis_status(&mut self, u: &Uklad, _ot: &()) -> Result<String, BladStan> {
        self.z.serwis_status(u).map_err(BladStan::from)
    }

    fn wiedza_status(&mut self, u: &Uklad, _ot: &()) -> Result<(i64, String), BladStan> {
        self.z.wiedza_status(u).map_err(BladStan::from)
    }

    fn wiedza_progi(&mut self, u: &Uklad) -> Result<ProgiWiedzy, BladStan> {
        self.z.wiedza_progi(u).map_err(BladStan::from)
    }

    fn telefony_status(&mut self, u: &Uklad, _ot: &()) -> Result<String, BladStan> {
        self.z.telefony_status(u).map_err(BladStan::from)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Funkcja {
    Serwis,
    Rutyny,
    Raporty,
    Wiedza,
    Flota,
    Poczekalnia,
    Telefony,
    Sprzet,
    Porty,
    Polecenia,
}

fn funkcja_tematu(temat: &str) -> Option<Funkcja> {
    Some(match temat {
        "serwis" => Funkcja::Serwis,
        "rutyny" => Funkcja::Rutyny,
        "raporty" => Funkcja::Raporty,
        "wiedza" => Funkcja::Wiedza,
        "flota" => Funkcja::Flota,
        "poczekalnia" => Funkcja::Poczekalnia,
        "telefony" => Funkcja::Telefony,
        "sprzet" => Funkcja::Sprzet,
        "porty" => Funkcja::Porty,
        "polecenia" => Funkcja::Polecenia,
        _ => return None,
    })
}

struct CzesciStanu<'a> {
    u: &'a Uklad,
    env: &'a HashMap<String, String>,
    z: &'a dyn Zrodla,
    teraz: f64,
}

impl Czesci<BladStan> for CzesciStanu<'_> {
    type Funkcja = Funkcja;

    fn pobierz(&mut self, temat: &str) -> Result<(OpisCzesci, Funkcja), BladStan> {
        let Some((_, tytul, zrodlo)) = stan::OPISY_CZESCI.iter().find(|(t, _, _)| *t == temat) else {
            return Err(BladStan::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, temat)));
        };
        let Some(funkcja) = funkcja_tematu(temat) else {
            return Err(BladStan::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, temat)));
        };
        Ok((
            OpisCzesci {
                tytul: (*tytul).to_owned(),
                zrodlo: (*zrodlo).to_owned(),
            },
            funkcja,
        ))
    }

    fn uruchom(&mut self, funkcja: Funkcja) -> Result<Vec<String>, BladStan> {
        let u = self.u;
        let teraz = self.teraz;
        match funkcja {
            Funkcja::Serwis => {
                let mut z = ZaleznosciZrodel { z: self.z };
                stan::czesc_serwis::<BladStan, _>(u, &(), &mut z)
            }
            Funkcja::Rutyny => {
                let env = self.env;
                let mut wolaj = |argv: &[String]| wolaj(argv, env);
                stan::czesc_rutyny::<BladStan>(u, &mut wolaj, teraz)
            }
            Funkcja::Raporty => {
                let mut przerwanie = || Ok::<(), BladStan>(());
                stan::czesc_raporty::<BladStan>(u, teraz, &mut przerwanie)
            }
            Funkcja::Wiedza => {
                let mut z = ZaleznosciZrodel { z: self.z };
                stan::czesc_wiedza::<BladStan, _>(u, &(), &mut z)
            }
            Funkcja::Flota => {
                let mut przerwanie = || Ok::<(), BladStan>(());
                stan::czesc_flota::<BladStan>(u, &mut przerwanie)
            }
            Funkcja::Poczekalnia => stan::czesc_poczekalnia(u, teraz),
            Funkcja::Telefony => {
                let mut z = ZaleznosciZrodel { z: self.z };
                stan::czesc_telefony::<BladStan, _>(u, &(), &mut z)
            }
            Funkcja::Sprzet => {
                let env = self.env;
                let mut wolaj = |argv: &[String]| wolaj(argv, env);
                stan::czesc_sprzet::<BladStan>(u, &mut wolaj)
            }
            Funkcja::Porty => {
                let env = self.env;
                let mut wolaj = |argv: &[String]| wolaj(argv, env);
                stan::czesc_porty::<BladStan>(&mut wolaj)
            }
            Funkcja::Polecenia => Ok(stan::czesc_polecenia(u)),
        }
    }

    fn opis_bledu(&self, blad: &BladStan) -> String {
        format!("{}: {}", blad.nazwa_typu(), blad.komunikat())
    }

    fn lapac(&self, blad: &BladStan) -> bool {
        !matches!(
            blad,
            BladStan::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::SystemExit | Rodzaj::WyjscieKod,
                ..
            })
        )
    }
}

fn program_z_env(nazwa: &str, env: &HashMap<String, String>) -> Option<OsString> {
    if nazwa.contains('/') || (cfg!(windows) && nazwa.contains('\\')) {
        return Some(OsString::from(nazwa));
    }
    let sciezka = env.get("PATH").map(|p| OsStr::new(p.as_str()));
    match system::ktory(OsStr::new(nazwa), sciezka) {
        Some(program) => Some(program),
        None if env.contains_key("PATH") => None,
        None => Some(OsString::from(nazwa)),
    }
}

fn wolaj(argv: &[String], env: &HashMap<String, String>) -> Result<String, BladStan> {
    if argv.is_empty() {
        return Ok(String::new());
    }
    let Some(program) = program_z_env(&argv[0], env) else {
        return Ok(String::new());
    };
    let mut cmd = Command::new(program);
    cmd.args(&argv[1..]);
    cmd.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    let limit = jarvo_fundament::limit_czasu(CZAS_POLECENIA);
    let mut przerwanie = || Ok::<(), BladStan>(());
    let mut sen = |sekundy: f64| -> Result<(), BladStan> {
        if sekundy.is_finite() && sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    let wynik = proces::wynik(&mut cmd, limit, false, None, &mut przerwanie, &mut sen)?;
    Ok(match wynik {
        Ok(Some(out)) => proces::tekst(&out.stdout),
        Ok(None) | Err(_) => String::new(),
    })
}

fn casefold_tematow(pola: &Value) -> Result<Vec<String>, Blad> {
    let Some(mapa) = pola.as_object() else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'tematy'", typ_pythona(pola)),
        ));
    };
    let Some(wartosc) = mapa.get("tematy") else {
        return Ok(Vec::new());
    };
    if wartosc.is_null() {
        return Ok(Vec::new());
    }
    let mut wynik = Vec::new();
    match wartosc {
        Value::Array(lista) => {
            for element in lista {
                let Value::String(tekst) = element else {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'casefold'", typ_pythona(element)),
                    ));
                };
                wynik.push(zmiany_hosta::casefold(tekst));
            }
        }
        Value::String(tekst) => {
            for znak in tekst.chars() {
                wynik.push(zmiany_hosta::casefold(&znak.to_string()));
            }
        }
        Value::Object(elementy) => {
            for klucz in elementy.keys() {
                wynik.push(zmiany_hosta::casefold(klucz));
            }
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    }
    Ok(wynik)
}

fn blad_z_stanu(blad: BladStan) -> Blad {
    match blad {
        BladStan::Rdzen(blad) => blad,
        BladStan::Sqlite { klasa, tekst } => {
            let rodzaj = match klasa {
                "sqlite3.IntegrityError" => Rodzaj::SqliteIntegralnosc,
                "sqlite3.DatabaseError" => Rodzaj::SqliteBaza,
                _ => Rodzaj::Sqlite,
            };
            Blad::komunikat(rodzaj, tekst)
        }
    }
}

fn wypisz(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

/// `jarvo stan [temat…]`: wypisuje raport i zwraca 0. Nieznany temat nie kończy się błędem, tylko komunikatem
/// i całym stanem, jak `polecenie_stan` w oryginale.
pub fn polecenie(
    u: &Uklad,
    env: &HashMap<String, String>,
    pola: &serde_json::Value,
    z: &dyn Zrodla,
) -> Result<i32, Blad> {
    let casefold = casefold_tematow(pola)?;
    let wybor = stan::wybierz_tematy(&casefold);
    if !wybor.zle.is_empty() {
        wypisz(&stan::komunikat_tematow(&wybor.zle))?;
    }
    let teraz = stan::teraz();
    let mut czesci = CzesciStanu { u, env, z, teraz };
    let raport = stan::raport::<BladStan, _>(u, &wybor.tematy, teraz, &mut czesci).map_err(blad_z_stanu)?;
    wypisz(&raport)?;
    Ok(0)
}
