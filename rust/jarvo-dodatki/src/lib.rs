#![allow(clippy::type_complexity)]

//! Natywny adapter polecenia `jarvo dodatki` (jarvo-rdzen `dodatki`) bez PyO3.
//!
//! Logika lekkiej instalacji i dodatków jest w `jarvo_rdzen::dodatki`; ta skrzynia wykonuje jej cechę `Zaleznosci`:
//! instalator z `jarvo_instalacja::instaluj`, kanał nadzorcy z `jarvo-kanal`, autostart, venvy, modele i narzędzia
//! npm floty z rdzenia. `stan` i `sprawdzenie` są pełnym adapterem dla `jarvo status` i `jarvo doctor`.

mod swiat;

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};

use serde_json::Value;

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::dodatki::{self as rdzen, Zaleznosci};
use jarvo_rdzen::fundament::json::{float_json, prawdziwa, tekst_pythona};
use jarvo_rdzen::instalator::{self, BladI, Profil};
use jarvo_rdzen::sciezki::{Uklad, WINDOWS};
use jarvo_rdzen::system;

use crate::swiat::SwiatDodatkow;

/// Błąd instalatora jako błąd rdzenia CLI z zachowaniem komunikatu.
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

/// Katalog kodu Jarva, z którego działa ta binarka (jak `instalator.APP` w oryginale).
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

#[derive(Debug)]
struct ZaleznosciDodatkow {
    app: PathBuf,
    env: HashMap<String, String>,
}

impl ZaleznosciDodatkow {
    fn nowe(env: HashMap<String, String>) -> Self {
        ZaleznosciDodatkow {
            app: katalog_kodu(),
            env,
        }
    }

    fn swiat(&self) -> SwiatDodatkow {
        let mut klucze: Vec<&String> = self.env.keys().collect();
        klucze.sort();
        let env = klucze
            .into_iter()
            .filter_map(|k| self.env.get(k.as_str()).map(|v| (k.clone(), v.clone())))
            .collect();
        SwiatDodatkow::nowy(self.app.clone(), env)
    }
}

fn pisz(tekst: &str, blad: bool, flush: bool) -> Result<(), Blad> {
    let zapis = if blad {
        let mut wyjscie = io::stderr().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| if flush { wyjscie.flush() } else { Ok(()) })
    } else {
        let mut wyjscie = io::stdout().lock();
        wyjscie
            .write_all(tekst.as_bytes())
            .and_then(|()| wyjscie.write_all(b"\n"))
            .and_then(|()| if flush { wyjscie.flush() } else { Ok(()) })
    };
    zapis.map_err(Blad::bez_sciezki)
}

impl Zaleznosci for ZaleznosciDodatkow {
    type Blad = Blad;

    fn sekcje_czesci(&mut self) -> Result<Vec<String>, Blad> {
        Ok(instalator::SEKCJE_CZESCI.iter().map(|s| (*s).to_owned()).collect())
    }

    fn potrzebne_miejsce(
        &mut self,
        u: &Uklad,
        app: &Path,
        platforma: &str,
        czesci: &[(String, Vec<String>)],
    ) -> Result<Vec<i64>, Blad> {
        let mut mapa = BTreeMap::new();
        for (sekcja, nazwy) in czesci {
            let zbior: BTreeSet<String> = nazwy.iter().cloned().collect();
            mapa.insert(sekcja.clone(), zbior);
        }
        let profil = Profil {
            lekka: true,
            dodatki: Vec::new(),
            czesci: Some(mapa),
            wszystkie: false,
            nieznane: Vec::new(),
            bez_zrodel: Vec::new(),
        };
        let swiat = self.swiat();
        let potrzeby = instalator::potrzebne_miejsce(u, app, platforma, false, Some(&profil), false, &swiat)
            .map_err(blad_z_blad_i)?;
        Ok(potrzeby.into_iter().map(|p| p.zostaje).collect())
    }

    fn katalog_aplikacji(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
        let swiat = self.swiat();
        instalator::katalog_aplikacji_z(u, &swiat).map_err(blad_z_blad_i)
    }

    fn jest_lekka(&mut self, u: &Uklad) -> Result<bool, Blad> {
        instalator::jest_lekka(u).map_err(blad_z_blad_i)
    }

    fn braki_dodatkow(&mut self, u: &Uklad, app: &Path, platforma: &str) -> Result<Vec<(String, Vec<String>)>, Blad> {
        let swiat = self.swiat();
        instalator::braki_dodatkow(u, app, platforma, None, &swiat).map_err(blad_z_blad_i)
    }

    fn gb(&mut self, bajty: &Value) -> Result<String, Blad> {
        let wartosc = float_json(bajty)?;
        Ok(instalator::gb(wartosc))
    }

    fn lista_dodatkow(&mut self, tekst: &str) -> Result<Vec<String>, Blad> {
        Ok(instalator::lista_dodatkow(tekst))
    }

    fn ustawienia(&mut self, u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
        instalator::ustawienia(u).map_err(blad_z_blad_i)
    }

    fn zmienna_lekka(&mut self) -> Result<String, Blad> {
        Ok(instalator::ZMIENNA_LEKKA.to_owned())
    }

    fn zmienna_dodatkow(&mut self) -> Result<String, Blad> {
        Ok(instalator::ZMIENNA_DODATKOW.to_owned())
    }

    fn wszystkie_dodatki(&mut self) -> Result<String, Blad> {
        Ok(instalator::WSZYSTKIE_DODATKI.to_owned())
    }

    fn instaluj(&mut self, u: &Uklad, app: &Path, autostart: bool, start: bool, bez_path: bool) -> Result<i32, Blad> {
        jarvo_instalacja::instaluj(u, app, autostart, false, start, bez_path)
    }

    fn opcje_instalacji(&mut self, u: &Uklad) -> Result<Vec<String>, Blad> {
        let wpisy = jarvo_rdzen::zmiany_hosta::wpisy(u)?;
        let w_path = if WINDOWS {
            wpisy
                .iter()
                .any(|w| w.get("rodzaj").and_then(Value::as_str) == Some("path-uzytkownika"))
        } else {
            let dom = system::dom()?;
            let cel = dom.join(".local").join("bin").join("jarvo");
            let cel = system::normcase(cel.as_os_str()).to_string_lossy().into_owned();
            wpisy.iter().any(|w| {
                let rodzaj = w.get("rodzaj").and_then(Value::as_str) == Some("plik");
                if !rodzaj {
                    return false;
                }
                let sciezka = w
                    .get("szczegoly")
                    .and_then(Value::as_object)
                    .and_then(|m| m.get("sciezka"))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let sciezka = system::normcase(OsStr::new(&sciezka)).to_string_lossy().into_owned();
                sciezka == cel
            })
        };
        let swiat = self.swiat();
        let auto = instalator::stan_autostartu(u, &swiat).map_err(blad_z_blad_i)?;
        let (serwis, _) = instalator::stan_serwisu(u, &swiat).map_err(blad_z_blad_i)?;
        let dzialal = serwis.is_some();
        let mut opcje = Vec::new();
        if !w_path {
            opcje.push("--bez-path".to_owned());
        }
        let wlaczony = auto.get("wlaczony").is_some_and(prawdziwa);
        let nasz = auto.get("nasz").is_some_and(prawdziwa);
        if !(wlaczony && nasz) {
            opcje.push("--bez-autostartu".to_owned());
        }
        if !dzialal {
            opcje.push("--bez-startu".to_owned());
        }
        Ok(opcje)
    }

    fn ustaw_env(&mut self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
        if klucz.is_empty() || klucz.contains('=') || klucz.contains('\0') {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "illegal environment variable name"));
        }
        if wartosc.contains('\0') {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "embedded null byte"));
        }
        self.env.insert(klucz.to_owned(), wartosc.to_owned());
        // SAFETY: polecenie CLI jest jednowątkowe; odpowiednik `os.environ[nazwa] = wartosc` z oryginału, a
        // `jarvo_instalacja::instaluj` czyta zmienne procesu.
        unsafe {
            std::env::set_var(klucz, wartosc);
        }
        Ok(())
    }

    fn wypisz(&mut self, tekst: &str, blad: bool, flush: bool) -> Result<(), Blad> {
        pisz(tekst, blad, flush)
    }
}

fn pole<'a>(pola: &'a Value, klucz: &str) -> Option<&'a Value> {
    pola.as_object().and_then(|mapa| mapa.get(klucz))
}

fn pole_bool(pola: &Value, klucz: &str) -> bool {
    pole(pola, klucz).is_some_and(prawdziwa)
}

fn lista_napisow(v: Option<&Value>) -> Result<Vec<String>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(Vec::new()),
        Some(Value::Array(lista)) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for el in lista {
                match el {
                    Value::String(s) => wynik.push(s.clone()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!(
                                "sequence item: expected str, {} found",
                                jarvo_rdzen::fundament::json::typ_pythona(inne)
                            ),
                        ));
                    }
                }
            }
            Ok(wynik)
        }
        Some(Value::String(s)) => Ok(s.chars().map(|c| c.to_string()).collect()),
        Some(v) if prawdziwa(v) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'{}' object is not iterable",
                jarvo_rdzen::fundament::json::typ_pythona(v)
            ),
        )),
        Some(_) => Ok(Vec::new()),
    }
}

/// Profil instalacji i dodatki aktywnej wersji z wpisami w `narzedzia.json`; tylko odczyt.
pub fn stan(u: &Uklad) -> Result<Value, Blad> {
    let mut z = ZaleznosciDodatkow::nowe(std::env::vars().collect());
    rdzen::stan(u, None, None, false, &mut z)
}

/// Wynik `jarvo doctor`: profil i dodatki, których nie ma, zawsze jako informacja („ok”).
pub fn sprawdzenie(u: &Uklad) -> Result<Value, Blad> {
    let mut z = ZaleznosciDodatkow::nowe(std::env::vars().collect());
    rdzen::sprawdzenie(u, &mut z)
}

/// `jarvo dodatki [nazwa…|--wszystkie]` z pól argparse (`nazwy`, `wszystkie`).
pub fn polecenie(u: &Uklad, env: &HashMap<String, String>, pola: &serde_json::Value) -> Result<i32, Blad> {
    let nazwy = lista_napisow(pole(pola, "nazwy"))?;
    let wszystkie = pole_bool(pola, "wszystkie");
    let mut z = ZaleznosciDodatkow::nowe(env.clone());
    rdzen::polecenie(u, &nazwy, wszystkie, &mut z)
}
