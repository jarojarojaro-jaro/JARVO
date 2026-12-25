//! Natywny adapter polecenia `jarvo local-ai status|on|off|zainstaluj` (jarvo-logika-instalacji `local_ai` i
//! `lokalny_instalator`) bez PyO3.
//!
//! Logika ustawienia, wpisu `providers.local-ai`, listy zapasowych i instalacji lokalnego modelu jest w rdzeniu;
//! ta skrzynia wykonuje cechę `local_ai::Interfejs` oraz `lokalny_instalator::Swiat` (procesy, sieć, pliki,
//! venvy i sąsiedzi) i woła kanał nadzorcy (`jarvo-kanal`).

mod http;
mod swiat;

use std::collections::HashMap;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, tekst_pythona, typ_pythona, wczytaj_json};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_install_fleet::envfile::klucz_local_ai;
use jarvo_logika_instalacji::ekran::Jezyk;
use jarvo_logika_instalacji::instalator::{self, BladI};
use jarvo_logika_instalacji::local_ai::{self, BrakModeli, ListaArg, PlanWynik};
use jarvo_logika_instalacji::lokalny_instalator::{self, BladL};
use jarvo_logika_instalacji::nadzorca::{self, RestartZaleznosci};
use jarvo_logika_instalacji::telefon;

use crate::swiat::{SasiadLekki, SwiatLokalny};

/// Błąd instalatora jako błąd rdzenia.
fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(b) => b,
        BladI::Instalator(t) | BladI::BrakMiejsca(t) | BladI::DyskBezOchrony(t) => Blad::komunikat(Rodzaj::System, t),
        BladI::Autostart(t) => Blad::komunikat(Rodzaj::Autostart, t),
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

fn pisz_stdout(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stdout().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pisz_stderr(tekst: &str) -> Result<(), Blad> {
    let mut wyjscie = io::stderr().lock();
    wyjscie
        .write_all(tekst.as_bytes())
        .and_then(|()| wyjscie.write_all(b"\n"))
        .and_then(|()| wyjscie.flush())
        .map_err(Blad::bez_sciezki)
}

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

fn pole_tekst_truthy(pola: &Value, klucz: &str) -> Option<String> {
    match pole(pola, klucz) {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => Some(s.clone()),
            inne => Some(tekst_pythona(inne)),
        },
        _ => None,
    }
}

/// Katalog kodu Jarva, z którego działa ta binarka (jak `Path(__file__).resolve().parent.parent` w oryginale).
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

fn float_pythona(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem")),
        Value::String(s) => s.trim().parse::<f64>().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn elementy_iterowalne(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().map(Value::String).collect()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

struct RestartZaleznosciNatywne {
    env: HashMap<String, String>,
}

impl RestartZaleznosci for RestartZaleznosciNatywne {
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad> {
        if !u.stan.is_dir() {
            return Ok((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned()));
        }
        match jarvo_kanal::status(u) {
            Ok(stan) => {
                let stan = if stan.is_object() {
                    stan
                } else {
                    let mut mapa = Map::new();
                    mapa.insert("stan".to_owned(), stan);
                    Value::Object(mapa)
                };
                Ok((Some(stan), String::new()))
            }
            Err(e) => {
                let tekst = system::py_strip(&e.to_string()).chars().take(160).collect::<String>();
                let opis = if tekst.is_empty() {
                    jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(&e)
                } else {
                    tekst
                };
                Ok((None, opis))
            }
        }
    }

    fn usluga_nadzorcy(&self, stan: &Value, nazwa: &str) -> Result<Value, Blad> {
        Ok(instalator::usluga_nadzorcy(Some(stan), nazwa))
    }

    fn czekaj_na_tury(&self, u: &Uklad) -> Result<(), Blad> {
        let wlasna = if self.env.get("HERMES_HOME").is_some_and(|v| !v.is_empty()) {
            1
        } else {
            0
        };
        let mut aktywne = || Ok::<i64, BladI>(instalator::aktywne_tury(u));
        let mut log = |tekst: &str| -> Result<(), BladI> {
            pisz_stdout(&Jezyk::procesu().przetlumacz(tekst)).map_err(BladI::from)
        };
        let mut czekaj = |sekundy: f64| -> Result<(), BladI> {
            if sekundy > 0.0 && sekundy.is_finite() {
                std::thread::sleep(Duration::from_secs_f64(sekundy));
            }
            Ok(())
        };
        let mut zegar = || Ok::<f64, BladI>(nadzorca::teraz_mono());
        let mut przerwanie = || Ok::<(), io::Error>(());
        instalator_czekaj(&mut aktywne, &mut log, &mut czekaj, &mut zegar, wlasna, &mut przerwanie)
    }

    fn polacz_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), Blad> {
        jarvo_kanal::restart(u, nazwa)
    }

    fn brama_gotowa(&self, dane: &Path) -> Result<bool, Blad> {
        Ok(nadzorca::brama_gotowa(dane))
    }
}

fn instalator_czekaj(
    aktywne: &mut dyn FnMut() -> Result<i64, BladI>,
    log: &mut dyn FnMut(&str) -> Result<(), BladI>,
    czekaj: &mut dyn FnMut(f64) -> Result<(), BladI>,
    zegar: &mut dyn FnMut() -> Result<f64, BladI>,
    wlasna: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    instalator::czekaj_na_tury(aktywne, log, instalator::CZAS_TUR, czekaj, zegar, wlasna, przerwanie)
        .map(|_| ())
        .map_err(blad_z_blad_i)
}

fn zrestartuj_brame(u: &Uklad, env: &HashMap<String, String>) -> Result<String, Blad> {
    let z = RestartZaleznosciNatywne { env: env.clone() };
    nadzorca::zrestartuj_brame_z(u, &z)
}

/// `telefon.restart_bramy_gdy_wolno(u)`: restart bramy przez nadzorcę, tylko bez kart i pracy agentów.
fn restart_bramy_gdy_wolno(u: &Uklad, env: &HashMap<String, String>) -> Result<(String, String), Blad> {
    let karty = match telefon::karty_w_toku(u) {
        Ok(k) => k,
        Err(e) => return Ok(("nie_sprawdze".to_owned(), e.to_string())),
    };
    if !karty.is_empty() {
        let opis = karty
            .iter()
            .take(3)
            .map(|k| {
                let tytul = k.get("tytul").map(tekst_pythona).unwrap_or_default();
                let wykonawca = k
                    .get("wykonawca")
                    .map(tekst_pythona)
                    .filter(|s| !s.is_empty())
                    .unwrap_or_else(|| "?".to_owned());
                format!("„{tytul}” ({wykonawca})")
            })
            .collect::<Vec<_>>()
            .join(", ");
        let kart = Jezyk::procesu().wybierz("kart(y) kanbana", "kanban card(s)");
        return Ok(("karty".to_owned(), format!("{} {kart} ({opis})", karty.len())));
    }
    let praca = wczytaj_json(&u.dane.join("jarvo").join("state").join("praca.json"));
    let trwa: Vec<String> = match praca.get("opis") {
        Some(v) if prawdziwa(v) => elementy_iterowalne(v)?
            .iter()
            .map(tekst_pythona)
            .filter(|x| !x.starts_with("s:"))
            .collect(),
        _ => Vec::new(),
    };
    if !trwa.is_empty() {
        let at = match praca.get("at") {
            Some(v) if prawdziwa(v) => float_pythona(v)?,
            _ => 0.0,
        };
        if nadzorca::teraz_epoch() - at < 120.0 {
            let opis: String = trwa.join(", ").chars().take(200).collect();
            return Ok(("praca".to_owned(), opis));
        }
    }
    let wynik = zrestartuj_brame(u, env)?;
    if matches!(wynik.as_str(), "zrestartowana" | "nie_dziala" | "bez_nadzorcy") {
        return Ok((wynik, String::new()));
    }
    let reszta: String = wynik.chars().skip(5).collect();
    Ok(("blad".to_owned(), system::py_strip(&reszta).to_owned()))
}

/// `telefon.restart_gdy_wolno(u, co)` z komunikatem w terminalu; 1 tylko wtedy, gdy restart się nie udał.
fn restart_gdy_wolno(u: &Uklad, co: &str, env: &HashMap<String, String>) -> Result<i64, Blad> {
    let (wynik, opis) = restart_bramy_gdy_wolno(u, env)?;
    let jezyk = Jezyk::procesu();
    let nieudany = wynik == "blad";
    // przyczynę błędu pisze program, a karty i pracę agentów nazwał właściciel
    let opis = if nieudany || wynik == "nie_sprawdze" {
        jezyk.przetlumacz(&opis)
    } else {
        opis
    };
    let tekst = telefon::komunikat_restartu(jezyk, &wynik, &opis, co);
    if nieudany {
        pisz_stderr(&tekst)?
    } else {
        pisz_stdout(&tekst)?
    }
    Ok(i64::from(nieudany))
}

fn lista_opt(lista: ListaArg<'_>) -> Option<&Value> {
    match lista {
        ListaArg::Domyslna => None,
        ListaArg::Wartosc(v) if v.is_null() => None,
        ListaArg::Wartosc(v) => Some(v),
    }
}

fn plan_wynik(wynik: Result<Value, BladL>) -> Result<PlanWynik, Blad> {
    match wynik {
        Ok(v) => Ok(PlanWynik::Plan(v)),
        Err(BladL::Instalacji(b)) => Ok(PlanWynik::BladInstalacji(b.pl)),
        Err(BladL::Rdzen(b)) => Err(b),
        Err(BladL::Zewnetrzny(t)) => Err(Blad::komunikat(Rodzaj::LokalnyInstalator, t)),
        Err(BladL::Przerwane) => Err(Blad::komunikat(Rodzaj::SystemExit, "przerwano")),
    }
}

#[derive(Debug)]
pub(crate) struct InterfejsLocalAi {
    /// Układ instalacji: ustawienie i klucz podłączonego serwera (brak przy samym składaniu wpisu).
    u: Option<Uklad>,
    env: HashMap<String, String>,
    pola: Value,
    app: PathBuf,
}

impl InterfejsLocalAi {
    pub(crate) fn nowy(u: &Uklad, env: &HashMap<String, String>, pola: &Value, app: PathBuf) -> Self {
        InterfejsLocalAi {
            u: Some(u.clone()),
            env: env.clone(),
            pola: pola.clone(),
            app,
        }
    }

    pub(crate) fn z_ustawien(u: &Uklad, env: &[(String, String)]) -> Self {
        InterfejsLocalAi {
            u: Some(u.clone()),
            env: env.iter().cloned().collect(),
            pola: Value::Null,
            app: PathBuf::new(),
        }
    }

    pub(crate) fn pusty() -> Self {
        InterfejsLocalAi {
            u: None,
            env: HashMap::new(),
            pola: Value::Null,
            app: PathBuf::new(),
        }
    }

    fn env_pary(&self) -> Vec<(String, String)> {
        let mut klucze: Vec<&String> = self.env.keys().collect();
        klucze.sort();
        klucze
            .into_iter()
            .filter_map(|k| self.env.get(k.as_str()).map(|v| (k.clone(), v.clone())))
            .collect()
    }
}

impl local_ai::Interfejs for InterfejsLocalAi {
    type Blad = Blad;
    type Restart = (String, String);

    fn pobierz_http(&mut self, url: &str, czas: f64, klucz: &str) -> Result<Result<Vec<u8>, BrakModeli>, Blad> {
        let limit = if czas.is_finite() && czas > 0.0 {
            Duration::try_from_secs_f64(czas).unwrap_or(Duration::from_secs(60))
        } else {
            return Ok(Err(BrakModeli::Cisza));
        };
        let agent = ureq::AgentBuilder::new()
            .timeout_connect(limit)
            .timeout_read(limit)
            .timeout_write(limit)
            .build();
        let mut zapytanie = agent.get(url);
        if !klucz.is_empty() {
            zapytanie = zapytanie.set("Authorization", &format!("Bearer {klucz}"));
        }
        let odpowiedz = match zapytanie.call() {
            Ok(odpowiedz) => odpowiedz,
            Err(ureq::Error::Status(401 | 403, _)) => return Ok(Err(BrakModeli::Klucz)),
            Err(_) => return Ok(Err(BrakModeli::Cisza)),
        };
        let mut dane = Vec::new();
        Ok(match odpowiedz.into_reader().read_to_end(&mut dane) {
            Ok(_) => Ok(dane),
            Err(_) => Err(BrakModeli::Cisza),
        })
    }

    fn wywolaj_modele(&mut self, adres: &str) -> Result<Result<Value, BrakModeli>, Blad> {
        let klucz = self
            .u
            .as_ref()
            .map(|u| klucz_local_ai(&local_ai::ustawienie(u), &u.dane, adres))
            .unwrap_or_default();
        local_ai::modele(adres, local_ai::CZAS_S, &klucz, self)
    }

    fn wywolaj_ustawienie(&mut self, u: &Uklad) -> Result<Value, Blad> {
        Ok(local_ai::ustawienie(u))
    }

    fn wywolaj_wpis(&mut self, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
        local_ai::wpis(d, lista_opt(lista), self)
    }

    fn wywolaj_model_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<String, Blad> {
        local_ai::model_zapasowy(u, d, lista_opt(lista))
    }

    fn wywolaj_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
        local_ai::zapasowy(u, d, lista_opt(lista), self)
    }

    fn wywolaj_zapisz(&mut self, u: &Uklad, d: &Value, lista: &Value, domyslny: Option<bool>) -> Result<Value, Blad> {
        let lista_opt = if lista.is_null() { None } else { Some(lista) };
        local_ai::zapisz_ustawienie(u, d, lista_opt, domyslny.unwrap_or(false), self)
    }

    fn wywolaj_zapisz_i_ustaw(&mut self, u: &Uklad, d: &Value, co: &str, lista: ListaArg<'_>) -> Result<i64, Blad> {
        local_ai::zapisz_i_ustaw(u, d, co, lista_opt(lista), self)
    }

    fn wywolaj_ustaw_w_profilach(&mut self, u: &Uklad, klucze: &Value) -> Result<Vec<String>, Blad> {
        jarvo_install_fleet::klucze::w_profilach(&u.dane, klucze)
    }

    fn wywolaj_restart_bramy_gdy_wolno(&mut self, u: &Uklad) -> Result<Self::Restart, Blad> {
        restart_bramy_gdy_wolno(u, &self.env)
    }

    fn wywolaj_restart_gdy_wolno(&mut self, u: &Uklad, co: &str) -> Result<i64, Blad> {
        restart_gdy_wolno(u, co, &self.env)
    }

    fn wywolaj_profil_lekkiego(&mut self) -> Result<String, Blad> {
        Ok(jarvo_logika_instalacji::lekki_profil::PROFIL.to_owned())
    }

    fn wywolaj_lekki_zapewnij(&mut self, u: &Uklad, d: &Value, lista: &Value) -> Result<Value, Blad> {
        let mut sasiad = SasiadLekki;
        jarvo_logika_instalacji::lekki_profil::zapewnij(&mut sasiad, u, Some(d), Some(lista))
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        pisz_stdout(tekst)
    }

    #[allow(clippy::type_complexity)] // typ callbacku pobierania JSON z lokalnego instalatora
    fn plan_hf(&mut self, app: &Path, hf: &str, u: &Uklad) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>> = None;
        let wynik = lokalny_instalator::plan_hf(&mut swiat, app, hf, None, "", Some(u), pobierz_json, &mut przerwanie);
        plan_wynik(wynik)
    }

    fn plan_instalacji(&mut self, app: &Path, model_id: &str, u: &Uklad) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let wynik = lokalny_instalator::plan_instalacji(&mut swiat, app, None, model_id, Some(u), &mut przerwanie);
        plan_wynik(wynik)
    }

    #[allow(clippy::type_complexity)] // typ callbacków postępu i pobierania JSON z lokalnego instalatora
    fn zainstaluj_lokalny(
        &mut self,
        u: &Uklad,
        app: &Path,
        model_id: &str,
        hf: &str,
        domyslny: bool,
    ) -> Result<PlanWynik, Blad> {
        let mut swiat = SwiatLokalny::nowy(u, self.env_pary());
        let mut przerwanie = || Ok::<(), BladL>(());
        let postep: Option<&mut dyn FnMut(Value) -> Result<(), BladL>> = None;
        let pobierz_json: Option<&mut dyn FnMut(&str) -> Result<Value, BladL>> = None;
        let wynik = lokalny_instalator::zainstaluj(
            &mut swiat,
            u,
            app,
            None,
            model_id,
            hf,
            "",
            domyslny,
            true,
            postep,
            true,
            pobierz_json,
            &mut przerwanie,
        );
        plan_wynik(wynik)
    }

    fn format_rozmiar(&mut self, bajty: i64) -> Result<String, Blad> {
        Ok(lokalny_instalator::format_rozmiar(bajty).0)
    }

    fn a_nazwa(&mut self) -> Result<Option<String>, Blad> {
        Ok(pole_tekst_truthy(&self.pola, "nazwa"))
    }

    fn a_adres(&mut self) -> Result<Option<String>, Blad> {
        Ok(pole_tekst_truthy(&self.pola, "adres"))
    }

    fn a_hf(&mut self) -> Result<String, Blad> {
        match pole(&self.pola, "hf") {
            Some(Value::String(s)) => Ok(system::py_strip(s).to_owned()),
            Some(v) if prawdziwa(v) => Ok(system::py_strip(&tekst_pythona(v)).to_owned()),
            _ => Ok(String::new()),
        }
    }

    fn a_model(&mut self) -> Result<String, Blad> {
        match pole(&self.pola, "model") {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(v) if prawdziwa(v) => Ok(tekst_pythona(v)),
            _ => Ok(String::new()),
        }
    }

    fn a_plan(&mut self) -> Result<bool, Blad> {
        Ok(pole_bool(&self.pola, "plan"))
    }

    fn a_domyslny(&mut self) -> Result<bool, Blad> {
        Ok(pole_bool(&self.pola, "domyslny"))
    }
}

fn swiat_procesu(u: &Uklad) -> swiat::SwiatLokalny {
    swiat::SwiatLokalny::nowy(u, std::env::vars().collect())
}

/// Uruchamia model zapisany w `<stan>/llama-server.json` (nadzorca, systemd albo proces) i sprawdza jego odpowiedź.
pub fn uruchom_zainstalowany(u: &Uklad) -> Result<Value, BladL> {
    lokalny_instalator::uruchom_zainstalowany(&mut swiat_procesu(u), u, 90.0, 60.0, &mut || Ok(()))
}

/// Plan instalacji modelu dobranego do sprzętu.
pub fn plan_instalacji(u: &Uklad, app: &Path) -> Result<Value, BladL> {
    lokalny_instalator::plan_instalacji(&mut swiat_procesu(u), app, None, "", Some(u), &mut || Ok(()))
}

/// Warianty modelu z linku Hugging Face ocenione dla tego sprzętu.
pub fn sprawdz_hf(u: &Uklad, link: &str) -> Result<Value, BladL> {
    lokalny_instalator::sprawdz_hf(&mut swiat_procesu(u), link, None, None)
}

/// Pobiera silnik i model (`model_id` z katalogu albo link `hf`), uruchamia serwer i podpina go do Jarva. `postep`
/// dostaje `{etap, opis, opis_en, pobrano, razem, procent}` przy każdej porcji danych.
pub fn zainstaluj(
    u: &Uklad,
    app: &Path,
    model_id: &str,
    hf: &str,
    kwantyzacja: &str,
    domyslny: bool,
    postep: &mut dyn FnMut(Value) -> Result<(), BladL>,
) -> Result<Value, BladL> {
    lokalny_instalator::zainstaluj(
        &mut swiat_procesu(u),
        u,
        app,
        None,
        model_id,
        hf,
        kwantyzacja,
        domyslny,
        false,
        Some(postep),
        true,
        None,
        &mut || Ok(()),
    )
}

/// Samonaprawa serwera modelu: lżejsze okno albo KV i restart, najwyżej raz na 10 min.
pub fn samonapraw_serwer(u: &Uklad, powod: &str) -> Result<Option<Value>, BladL> {
    lokalny_instalator::samonapraw_serwer(&mut swiat_procesu(u), u, powod, None, None, 600.0, &mut || Ok(()))
}

/// Po Stopie tury: restart serwera MLX, który dalej czyta prompt.
pub fn przerwij_czytanie_mlx(u: &Uklad) -> Result<bool, BladL> {
    lokalny_instalator::przerwij_czytanie_mlx(&mut swiat_procesu(u), u)
}

/// Local AI pod `adres` we wszystkich profilach, bez restartu bramy: `{profile, agenci}` (zmienione i wszystkie).
pub fn wlacz(u: &Uklad, adres: &str, lista: &Value, z_kluczem: bool, domyslny: bool) -> Result<Value, Blad> {
    let mut d = serde_json::json!({"wlaczony": true, "nazwa": local_ai::NAZWA, "adres": adres});
    if z_kluczem {
        d["z_kluczem"] = Value::Bool(true);
    }
    local_ai::zapisz_ustawienie(u, &d, Some(lista), domyslny, &mut InterfejsLocalAi::pusty())
}

/// Profil trybu lekkiego dla zapisanego ustawienia Local AI; `zmieniony` mówi, czy doszło do zapisu.
pub fn zapewnij_lekki(u: &Uklad) -> Result<Value, Blad> {
    jarvo_logika_instalacji::lekki_profil::zapewnij(&mut SasiadLekki, u, None, Some(&Value::Object(Map::new())))
}

/// `jarvo local-ai status|on|off|zainstaluj` z pól argparse (`local_ai_polecenie`, `adres`, `nazwa`, `model`, `hf`,
/// `plan`, `domyslny`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &serde_json::Value) -> Result<i32, Blad> {
    let app = katalog_kodu();
    let mut i = InterfejsLocalAi::nowy(u, env, pola, app);
    let podpolecenie = pole(pola, "local_ai_polecenie").and_then(Value::as_str).unwrap_or("");
    let kod = match podpolecenie {
        "status" | "" => local_ai::polecenie_status(u, &mut i)?,
        "on" => local_ai::polecenie_on(u, &mut i)?,
        "off" => local_ai::polecenie_off(u, &mut i)?,
        "zainstaluj" => {
            let app = i.app.clone();
            local_ai::polecenie_zainstaluj(u, &app, &mut i)?
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznane polecenie local-ai: {inne}"),
            ));
        }
    };
    Ok(i32::try_from(kod).unwrap_or(1))
}

#[cfg(test)]
mod testy {
    use super::*;

    fn uklad(root: &Path) -> Uklad {
        let p = |n: &str| root.join(n);
        let u = Uklad {
            root: root.to_path_buf(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        };
        std::fs::create_dir_all(&u.dane).unwrap();
        std::fs::create_dir_all(&u.stan).unwrap();
        u
    }

    #[test]
    fn uszkodzony_kanban_wstrzymuje_restart_bramy() {
        let t = jarvo_fundament::testowe::Katalog::nowy();
        let u = uklad(t.sciezka());
        std::fs::write(u.dane.join("kanban.db"), "uszkodzona baza ".repeat(100)).unwrap();
        let (wynik, opis) = restart_bramy_gdy_wolno(&u, &HashMap::new()).unwrap();
        assert_eq!(wynik, "nie_sprawdze", "{opis}");
        assert!(opis.contains("kanban.db"), "{opis}");
    }

    /// Serwer modeli, który wpuszcza tylko z kluczem `dobry`.
    fn serwer_z_kluczem() -> String {
        let gniazdo = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let adres = format!("http://{}/v1", gniazdo.local_addr().unwrap());
        std::thread::spawn(move || {
            for mut klient in gniazdo.incoming().flatten() {
                let mut dane = Vec::new();
                let mut porcja = [0u8; 4096];
                while !dane.windows(4).any(|w| w == b"\r\n\r\n") {
                    match io::Read::read(&mut klient, &mut porcja) {
                        Ok(n) if n > 0 => dane.extend_from_slice(&porcja[..n]),
                        _ => break,
                    }
                }
                let wpuszcza = String::from_utf8_lossy(&dane).contains("Bearer dobry\r\n");
                let (kod, tresc) = if wpuszcza {
                    ("200 OK", r#"{"data": [{"id": "qwen", "context_length": 4096}]}"#)
                } else {
                    ("401 Unauthorized", "{}")
                };
                let _ = write!(
                    klient,
                    "HTTP/1.1 {kod}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{tresc}",
                    tresc.len()
                );
            }
        });
        adres
    }

    #[test]
    fn status_podaje_klucz_a_odrzucony_nazywa_po_imieniu() {
        const NAZWA: &str = "testy::status_podaje_klucz_a_odrzucony_nazywa_po_imieniu";
        if let Some(root) = std::env::var_os("JARVO_PROBA_STATUS") {
            let u = uklad(Path::new(&root));
            polecenie(
                &u,
                &HashMap::new(),
                &serde_json::json!({"local_ai_polecenie": "status"}),
            )
            .unwrap();
            return;
        }
        let t = jarvo_fundament::testowe::Katalog::nowy();
        let u = uklad(t.sciezka());
        let adres = serwer_z_kluczem();
        let ust = serde_json::json!({"wlaczony": true, "adres": adres, "z_kluczem": true});
        std::fs::write(u.stan.join(local_ai::PLIK), ust.to_string()).unwrap();
        let status = |klucz: &str, jezyk: &str| {
            std::fs::write(u.dane.join(".env"), format!("LOCAL_AI_API_KEY={klucz}\n")).unwrap();
            let wynik = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAZWA, "--nocapture"])
                .env("JARVO_PROBA_STATUS", t.sciezka())
                .env("LC_ALL", jezyk)
                .output()
                .unwrap();
            String::from_utf8(wynik.stdout).unwrap()
        };
        for jezyk in ["pl_PL.UTF-8", "en_US.UTF-8"] {
            let (dobry, zly) = (status("dobry", jezyk), status("zly", jezyk));
            // Windows i macOS mają język z ustawień systemu, a nie z LC_ALL
            let polski = if jarvo_fundament::sciezki::LINUX {
                jezyk.starts_with("pl")
            } else {
                zly.contains("odrzucił")
            };
            let (modele, odrzucony, cisza) = if polski {
                ("modele: qwen (4096)", "odrzucił zapisany klucz", "nie odpowiada")
            } else {
                ("models: qwen (4096)", "rejected the saved key", "not responding")
            };
            assert!(dobry.contains(modele), "{dobry}");
            assert!(zly.contains(odrzucony) && !zly.contains(cisza), "{zly}");
        }
    }

    #[test]
    fn on_i_off_mowia_w_jednym_jezyku() {
        const NAZWA: &str = "testy::on_i_off_mowia_w_jednym_jezyku";
        if let Some(root) = std::env::var_os("JARVO_PROBA_ON_OFF") {
            let u = uklad(Path::new(&root));
            for co in ["on", "off", "status"] {
                let pola = serde_json::json!({"local_ai_polecenie": co, "adres": "http://127.0.0.1:9/v1"});
                polecenie(&u, &HashMap::new(), &pola).unwrap();
            }
            return;
        }
        for jezyk in ["pl_PL.UTF-8", "en_US.UTF-8"] {
            let t = jarvo_fundament::testowe::Katalog::nowy();
            let u = uklad(t.sciezka());
            let profil = u.dane.join("profiles").join("jarvo");
            std::fs::create_dir_all(&profil).unwrap();
            std::fs::write(profil.join("config.yaml"), "model: {}\n").unwrap();
            let wynik = std::process::Command::new(std::env::current_exe().unwrap())
                .args(["--exact", NAZWA, "--nocapture"])
                .env("JARVO_PROBA_ON_OFF", t.sciezka())
                .env("LC_ALL", jezyk)
                .output()
                .unwrap();
            let tekst = String::from_utf8(wynik.stdout).unwrap() + &String::from_utf8(wynik.stderr).unwrap();
            // Windows i macOS mają język z ustawień systemu, a nie z LC_ALL
            let polski = if jarvo_fundament::sciezki::LINUX {
                jezyk.starts_with("pl")
            } else {
                tekst.contains("wyłączone")
            };
            if polski {
                assert_eq!(tekst.matches("Brama Jarva nie działa").count(), 2, "{tekst}");
            } else {
                assert_eq!(tekst.matches("Jarvo gateway is not running").count(), 2, "{tekst}");
                assert!(tekst.is_ascii(), "{tekst}");
            }
        }
    }

    #[test]
    fn klucz_idzie_tylko_do_serwera_do_ktorego_go_podano() {
        let t = jarvo_fundament::testowe::Katalog::nowy();
        let u = uklad(t.sciezka());
        std::fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=k\n").unwrap();
        let ust = serde_json::json!({"adres": "https://moj.serwer/v1/", "z_kluczem": true});
        assert_eq!(klucz_local_ai(&ust, &u.dane, "https://moj.serwer/v1"), "k");
        assert_eq!(klucz_local_ai(&ust, &u.dane, "https://obcy.serwer/v1"), "");
        let bez = serde_json::json!({"adres": "https://moj.serwer/v1"});
        assert_eq!(klucz_local_ai(&bez, &u.dane, "https://moj.serwer/v1"), "");
    }
}
