use std::collections::{HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{prawdziwa, typ_pythona};
use jarvo_fundament::sciezka::{tekst, tekst_sciezki, zlacz_wiele};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{limit_czasu, sprawdz_przerwanie, system};
use jarvo_logika_instalacji::flota::{
    self, MiejsceInstalacji, OpcjeFloty, WynikBuildu, ZaleznosciFloty, ZaleznosciProfili,
};
use jarvo_logika_instalacji::lekki_profil;
use jarvo_logika_instalacji::local_ai::{self, BrakModeli, ListaArg, PlanWynik};
use jarvo_logika_instalacji::srodowisko;

use crate::pomoc::{app_domyslny, env_z_wartosci, losowy_hex, pisz_linie};

/// `flota.zainstaluj_flote(u, env, bez_zrodel=...)`: build profili i instalacja floty, z domyślnym `log=print`.
pub fn instaluj(u: &Uklad, env: &Value, bez_zrodel: &[String]) -> Result<Value, Blad> {
    let pary = env_z_wartosci(env)?;
    let mut log = |linia: &str| -> Result<(), Blad> { pisz_linie(linia) };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let opcje = OpcjeFloty {
        pierwsza: None,
        wznow_rutyny: false,
        bez_zrodel: bez_zrodel.to_vec(),
    };
    let mut z = Floty;
    flota::zainstaluj_flote::<Blad, _>(u, &pary, &mut log, &opcje, &mut z, &mut przerwanie)
}

/// `flota.potwierdz_restart_panelu(u, odcisk)`: zapis odcisku wtyczek po restarcie panelu (wynik `bool` jak w
/// `Swiat::flota_potwierdz_restart_panelu` jest ignorowany).
pub fn potwierdz_restart_panelu(u: &Uklad, odcisk: &str) -> Result<(), Blad> {
    flota::potwierdz_restart_panelu(u, odcisk).map(|_| ())
}

/// Opcje, które zna natywny build (`jarvo_build`): wszystkie z `jarvo skrypt build` c69cbc2b.
const OPCJE_BUILDU_NATYWNE: [&str; 18] = [
    "--out",
    "--hermes-src",
    "--cache",
    "--local-src",
    "--env-file",
    "--wybor-modelu",
    "--uklad",
    "--system",
    "--dane",
    "--repo-dir",
    "--runtime-build-dir",
    "--bin-dir",
    "--tools-dir",
    "--py",
    "--node-modules",
    "--chrome",
    "--agent",
    "--bez-zrodla",
];

/// `argv_buildu` i `argv_instalacji` zaczynają się od `[python, "-P", <app>/scripts/<skrypt>]`; skrzynie natywne
/// biorą argumenty po nazwie skryptu.
fn argumenty_po_skrypcie<'a>(app: &Path, argv: &'a [String], skrypt: &str) -> &'a [String] {
    let sciezka = tekst(&zlacz_wiele(app, &["scripts", skrypt]));
    if argv.len() >= 3 && argv[2] == sciezka {
        &argv[3..]
    } else {
        argv
    }
}

/// Log, który przed pracą i przy każdej linii sprawdza limit i przerwanie. Skrzynie pracują w tym procesie, więc nie da
/// się ich zabić jak dawnego skryptu; programy, które uruchamiają, mają własne limity.
fn z_limitem<'a>(
    log: &'a mut dyn FnMut(&str) -> Result<(), Blad>,
    co: &'static str,
    czas: f64,
    przerwanie: &'a mut dyn FnMut() -> io::Result<()>,
) -> Result<impl FnMut(&str) -> Result<(), Blad> + 'a, Blad> {
    let start = Instant::now();
    let limit = limit_czasu(czas);
    let mut sprawdz = move || {
        sprawdz_przerwanie(przerwanie)?;
        if start.elapsed() < limit {
            return Ok(());
        }
        let minuty = limit.as_secs() / 60;
        Err(Blad::komunikat(
            Rodzaj::Timeout,
            format!("{co}: brak końca po {minuty} min"),
        ))
    };
    sprawdz()?;
    Ok(move |linia: &str| {
        sprawdz()?;
        log(linia)
    })
}

/// Wykonuje natywną skrzynię (`jarvo_build` albo `jarvo_install_fleet`) z wcięciem i ogonem ostatnich 12 linii,
/// jak `_strumien` w rdzeniu.
fn wykonaj_natywnie(
    app: &Path,
    argv: &[String],
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), Blad>,
    wciecie: &str,
    skrypt: &str,
    wykonaj: impl FnOnce(
        &Path,
        &[String],
        &[(String, String)],
        &mut dyn FnMut(&str) -> Result<(), Blad>,
    ) -> Result<i32, Blad>,
) -> Result<(i32, Vec<String>), Blad> {
    let argumenty = argumenty_po_skrypcie(app, argv, skrypt);
    let mut ogon: VecDeque<String> = VecDeque::new();
    let mut blad_logu: Option<Blad> = None;
    let wynik = {
        let mut log_skrzyni = |linia: &str| -> Result<(), Blad> {
            if ogon.len() == 12 {
                ogon.pop_front();
            }
            ogon.push_back(linia.to_owned());
            let pelna = format!("{wciecie}{linia}");
            match log(&pelna) {
                Ok(()) => Ok(()),
                Err(e) => {
                    blad_logu = Some(e);
                    Err(Blad::komunikat(Rodzaj::Flota, "__log__"))
                }
            }
        };
        wykonaj(app, argumenty, env, &mut log_skrzyni)
    };
    if let Some(e) = blad_logu {
        return Err(e);
    }
    let kod = wynik?;
    Ok((kod, ogon.into_iter().collect()))
}

struct Profili;

impl ZaleznosciProfili<Blad> for Profili {
    fn klucze_wszystkich(&mut self) -> Result<Value, Blad> {
        Ok(flota::klucze_wszystkich())
    }

    fn telefon_klucze_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
        jarvo_telefon::klucze_profili(u, Some(agenci))
    }

    fn local_ai_klucze(&mut self, u: &Uklad) -> Result<Value, Blad> {
        let mut op = LocalAiOp { u };
        local_ai::klucze(u, &mut op)
    }
}

/// Ustawienia, które aktualizacja floty wpisuje do profili agentów (`flota::ustawienia_profili`).
pub fn ustawienia_profili(u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
    flota::ustawienia_profili(u, agenci, &mut Profili)
}

struct Floty;

impl ZaleznosciFloty<Blad> for Floty {
    fn katalog_kodu(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
        let biez = srodowisko::biezace(u);
        if let Some(v) = biez.get("app")
            && prawdziwa(v)
        {
            return match v {
                Value::String(s) => {
                    let app = system::pathlib(Path::new(s.as_str()).as_os_str());
                    if app.is_dir() { Ok(app) } else { Ok(app_domyslny()) }
                }
                inne => Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!(
                        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
                        typ_pythona(inne)
                    ),
                )),
            };
        }
        Ok(app_domyslny())
    }

    fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
        flota::python_hermesa(u)
    }

    fn python_floty(&mut self, u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
        flota::python_floty(u, hermes_py)
    }

    fn opcje_buildu(
        &mut self,
        _python: &Path,
        _build_py: &Path,
        _env: &[(String, String)],
        _cwd: &Path,
    ) -> Result<HashSet<String>, Blad> {
        Ok(OPCJE_BUILDU_NATYWNE.iter().map(|s| (*s).to_owned()).collect())
    }

    fn argv_buildu(
        &mut self,
        u: &Uklad,
        app: &Path,
        checkout: &Path,
        python: &Path,
        py_floty: &Path,
        znane: &HashSet<String>,
    ) -> Result<WynikBuildu, Blad> {
        flota::argv_buildu(u, app, checkout, python, py_floty, znane)
    }

    fn pierwsza_instalacja(&mut self, u: &Uklad) -> Result<bool, Blad> {
        Ok(flota::pierwsza_instalacja(u))
    }

    fn agenci_buildu(&mut self, u: &Uklad) -> Result<Vec<String>, Blad> {
        flota::agenci_buildu(u)
    }

    fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
        ustawienia_profili(u, agenci)
    }

    fn argv_instalacji(
        &mut self,
        u: &Uklad,
        app: &Path,
        python: &Path,
        pierwsza: bool,
        wznow_rutyny: bool,
        ustawienia: Option<&Path>,
    ) -> Result<Vec<String>, Blad> {
        Ok(flota::argv_instalacji(
            u,
            app,
            python,
            pierwsza,
            wznow_rutyny,
            ustawienia,
        ))
    }

    fn brak_kodu(&mut self, app: &Path) -> Result<Option<String>, Blad> {
        if app.is_dir() {
            Ok(None)
        } else {
            Ok(Some(format!("{} nie jest katalogiem kodu Jarva.", tekst(app))))
        }
    }

    fn wykonaj_build(
        &mut self,
        app: &Path,
        argv: &[String],
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, Vec<String>), Blad> {
        let mut log = z_limitem(log, "budowa floty", czas, przerwanie)?;
        wykonaj_natywnie(app, argv, env, &mut log, "    ", "build.py", |app, argv, env, log| {
            jarvo_build::wykonaj(app, argv, env, log)
        })
    }

    fn wykonaj_instalacje(
        &mut self,
        miejsce: MiejsceInstalacji<'_>,
        argv: &[String],
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        czas: f64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, Vec<String>), Blad> {
        let mut log = z_limitem(log, "instalacja floty", czas, przerwanie)?;
        wykonaj_natywnie(
            miejsce.app,
            argv,
            env,
            &mut log,
            "  ",
            "install_fleet.py",
            |app, argv, env, log| jarvo_install_fleet::wykonaj(app, argv, env, log),
        )
    }

    fn przygotuj_powloki(&mut self, u: &Uklad, agenci: &[String]) -> Result<(), Blad> {
        flota::przygotuj_powloki(u, agenci)
    }

    fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, Blad> {
        let mut mapa = Map::new();
        for (klucz, wartosc) in flota::wartosci_tokenow(u, app, py)? {
            mapa.insert(klucz, Value::String(wartosc));
        }
        Ok(Value::Object(mapa))
    }

    fn lekki_profil_zapewnij(&mut self, u: &Uklad) -> Result<Value, Blad> {
        let mut sasiad = SasiadLocalAi { u };
        lekki_profil::zapewnij(&mut sasiad, u, None, None)
    }

    fn nakladka_floty(
        &mut self,
        u: &Uklad,
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<String>, Blad> {
        let wynik = flota::nakladka_floty::<Blad>(u, env, log, flota::CZAS_PULL, przerwanie)?;
        Ok(wynik.map(|p| tekst_sciezki(&p)))
    }
}

fn lista_opt(lista: ListaArg<'_>) -> Option<&Value> {
    match lista {
        ListaArg::Domyslna => None,
        ListaArg::Wartosc(v) if v.is_null() => None,
        ListaArg::Wartosc(v) => Some(v),
    }
}

struct LocalAiOp<'a> {
    u: &'a Uklad,
}

impl local_ai::Interfejs for LocalAiOp<'_> {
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
        use std::io::Read;
        let mut dane = Vec::new();
        Ok(match odpowiedz.into_reader().read_to_end(&mut dane) {
            Ok(_) => Ok(dane),
            Err(_) => Err(BrakModeli::Cisza),
        })
    }

    fn wywolaj_modele(&mut self, adres: &str) -> Result<Result<Value, BrakModeli>, Blad> {
        let klucz = jarvo_install_fleet::envfile::klucz_local_ai(&local_ai::ustawienie(self.u), &self.u.dane, adres);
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
        let lista = if lista.is_null() { None } else { Some(lista) };
        local_ai::zapisz_ustawienie(u, d, lista, domyslny.unwrap_or(false), self)
    }

    fn wywolaj_zapisz_i_ustaw(&mut self, u: &Uklad, d: &Value, co: &str, lista: ListaArg<'_>) -> Result<i64, Blad> {
        local_ai::zapisz_i_ustaw(u, d, co, lista_opt(lista), self)
    }

    fn wywolaj_ustaw_w_profilach(&mut self, u: &Uklad, klucze: &Value) -> Result<Vec<String>, Blad> {
        jarvo_install_fleet::klucze::w_profilach(&u.dane, klucze)
    }

    fn wywolaj_restart_bramy_gdy_wolno(&mut self, u: &Uklad) -> Result<Self::Restart, Blad> {
        jarvo_telefon::restart_bramy_gdy_wolno(u)
    }

    fn wywolaj_restart_gdy_wolno(&mut self, u: &Uklad, co: &str) -> Result<i64, Blad> {
        jarvo_telefon::restart_gdy_wolno(u, co).map(i64::from)
    }

    fn wywolaj_profil_lekkiego(&mut self) -> Result<String, Blad> {
        Ok(lekki_profil::PROFIL.to_owned())
    }

    fn wywolaj_lekki_zapewnij(&mut self, u: &Uklad, d: &Value, lista: &Value) -> Result<Value, Blad> {
        let mut sasiad = SasiadLocalAi { u };
        lekki_profil::zapewnij(&mut sasiad, u, Some(d), Some(lista))
    }

    fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
        pisz_linie(tekst)
    }

    fn plan_hf(&mut self, _app: &Path, _hf: &str, _u: &Uklad) -> Result<PlanWynik, Blad> {
        Err(Blad::komunikat(
            Rodzaj::LokalnyInstalator,
            "planowanie instalacji lokalnej nie jest częścią adaptera floty",
        ))
    }

    fn plan_instalacji(&mut self, _app: &Path, _model_id: &str, _u: &Uklad) -> Result<PlanWynik, Blad> {
        Err(Blad::komunikat(
            Rodzaj::LokalnyInstalator,
            "planowanie instalacji lokalnej nie jest częścią adaptera floty",
        ))
    }

    fn zainstaluj_lokalny(
        &mut self,
        _u: &Uklad,
        _app: &Path,
        _model_id: &str,
        _hf: &str,
        _domyslny: bool,
    ) -> Result<PlanWynik, Blad> {
        Err(Blad::komunikat(
            Rodzaj::LokalnyInstalator,
            "instalacja modelu lokalnego nie jest częścią adaptera floty",
        ))
    }

    fn format_rozmiar(&mut self, bajty: i64) -> Result<String, Blad> {
        Ok(jarvo_logika_instalacji::lokalny_instalator::format_rozmiar(bajty).0)
    }

    fn a_nazwa(&mut self) -> Result<Option<String>, Blad> {
        Ok(None)
    }

    fn a_adres(&mut self) -> Result<Option<String>, Blad> {
        Ok(None)
    }

    fn a_hf(&mut self) -> Result<String, Blad> {
        Ok(String::new())
    }

    fn a_model(&mut self) -> Result<String, Blad> {
        Ok(String::new())
    }

    fn a_plan(&mut self) -> Result<bool, Blad> {
        Ok(false)
    }

    fn a_domyslny(&mut self) -> Result<bool, Blad> {
        Ok(false)
    }
}

struct SasiadLocalAi<'a> {
    u: &'a Uklad,
}

impl lekki_profil::Sasiad for SasiadLocalAi<'_> {
    type Blad = Blad;

    fn token_hex(&mut self, n: usize) -> Result<String, Blad> {
        losowy_hex(n)
    }

    fn nazwa_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::NAZWA.to_owned())
    }

    fn adres_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::ADRES.to_owned())
    }

    fn klucz_local_ai(&mut self) -> Result<String, Blad> {
        Ok(local_ai::KLUCZ.to_owned())
    }

    fn ustawienie_local_ai(&mut self, u: &Uklad) -> Result<Value, Blad> {
        Ok(local_ai::ustawienie(u))
    }

    fn model_zapasowy_local_ai(&mut self, u: &Uklad, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
        Ok(Value::String(local_ai::model_zapasowy(u, d, lista)?))
    }

    fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
        let mut op = LocalAiOp { u: self.u };
        local_ai::wpis(d, lista, &mut op)
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn budowa_floty_konczy_sie_po_limicie_i_po_przerwaniu() {
        let app = std::env::temp_dir();
        let mut log = |_: &str| Ok(());
        let mut buduj = |czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>| {
            Floty.wykonaj_build(&app, &["--help".to_owned()], &[], &mut log, czas, przerwanie)
        };
        assert_eq!(buduj(60.0, &mut || Ok(())).unwrap().0, 0);
        let blad = buduj(0.0, &mut || Ok(())).unwrap_err();
        assert!(blad.to_string().starts_with("budowa floty: brak końca po"), "{blad}");
        assert!(buduj(60.0, &mut || Err(io::ErrorKind::Interrupted.into())).is_err());
    }
}
