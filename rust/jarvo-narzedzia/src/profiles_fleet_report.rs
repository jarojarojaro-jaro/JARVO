//! Dane do porannego briefu (`--mode daily`) i przeglądu tygodnia (`--mode weekly`) z tablicy kanban, archiwum
//! briefów, kopalni pomysłów, liczb floty, lekcji i poczekalni.
//!
//! Logika bez Pythona. `_sciezki`, `briefy`, `kopalnia`, `liczby`, `prosty` i `raport_strona` są wołane
//! bezpośrednio z modułów rdzenia (`profiles__sciezki`, `profiles_briefy`, `profiles_kopalnia`, `profiles_liczby`,
//! `profiles_prosty`, `profiles_raport_strona`). `lekcje` i `poczekalnia` wiązanie PyO3 przekazuje do rzeczywistych
//! modułów Pythona leniwie. Czekanie na `hermes kanban` i operacje sąsiadów są przerywalne sygnałem Pythona.

use std::cell::RefCell;
use std::collections::HashSet;
use std::ffi::OsString;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, float_json, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz};
use jarvo_fundament::system;

pub const DAY: i64 = 86400;

const CZAS_HERMESA: Duration = Duration::from_secs(120);

/// Rodzaj błędu wywołania modułu sąsiada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KategoriaZaleznosci {
    OSError,
    Sqlite,
    Inne,
    /// `KeyboardInterrupt` albo `SystemExit`: `except Exception` ich nie łapie.
    Przerwanie,
}

/// Błąd wywołania modułu sąsiada: wyjątek Pythona zachowany w wiązaniu albo błąd sąsiedniego modułu rdzenia.
#[derive(Debug)]
pub enum BladZaleznosci {
    Python {
        kategoria: KategoriaZaleznosci,
        komunikat: String,
        id: usize,
    },
    Rdzen {
        kategoria: KategoriaZaleznosci,
        blad: Blad,
    },
}

impl BladZaleznosci {
    pub fn python(kategoria: KategoriaZaleznosci, komunikat: String, id: usize) -> Self {
        Self::Python {
            kategoria,
            komunikat,
            id,
        }
    }

    pub fn kategoria(&self) -> KategoriaZaleznosci {
        match self {
            Self::Python { kategoria, .. } | Self::Rdzen { kategoria, .. } => *kategoria,
        }
    }

    pub fn komunikat(&self) -> String {
        match self {
            Self::Python { komunikat, .. } => komunikat.clone(),
            Self::Rdzen { blad, .. } => blad.to_string(),
        }
    }

    pub fn python_id(&self) -> Option<usize> {
        match self {
            Self::Python { id, .. } => Some(*id),
            Self::Rdzen { .. } => None,
        }
    }
}

impl From<Blad> for BladZaleznosci {
    fn from(blad: Blad) -> Self {
        let kategoria = match &blad {
            Blad::System { .. } => KategoriaZaleznosci::OSError,
            Blad::Komunikat { rodzaj, .. } => match rodzaj {
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety => {
                    KategoriaZaleznosci::OSError
                }
                Rodzaj::Sqlite => KategoriaZaleznosci::Sqlite,
                _ => KategoriaZaleznosci::Inne,
            },
            Blad::Utf8 { .. } | Blad::Json { .. } => KategoriaZaleznosci::Inne,
        };
        Self::Rdzen { kategoria, blad }
    }
}

/// Błąd modułu raportu: błąd rdzenia, wyjątek `RuntimeError` z `hermes`, przekroczenie czasu albo błąd sąsiada.
#[derive(Debug)]
pub enum BladRaportu {
    Rdzen(Blad),
    Runtime(String),
    PrzekroczonyCzas { argv: Vec<String>, sekundy: u64 },
    Zaleznosc(BladZaleznosci),
}

impl From<Blad> for BladRaportu {
    fn from(blad: Blad) -> Self {
        BladRaportu::Rdzen(blad)
    }
}

impl From<BladZaleznosci> for BladRaportu {
    fn from(blad: BladZaleznosci) -> Self {
        BladRaportu::Zaleznosc(blad)
    }
}

impl fmt::Display for BladRaportu {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladRaportu::Rdzen(blad) => write!(f, "{blad}"),
            BladRaportu::Runtime(tekst) => f.write_str(tekst),
            BladRaportu::PrzekroczonyCzas { argv, sekundy } => {
                let lista = Value::Array(argv.iter().cloned().map(Value::String).collect());
                write!(
                    f,
                    "Command '{}' timed out after {sekundy} seconds",
                    tekst_pythona(&lista)
                )
            }
            BladRaportu::Zaleznosc(blad) => f.write_str(&blad.komunikat()),
        }
    }
}

impl std::error::Error for BladRaportu {}

/// Data bez strefy czasowej (kalendarz gregoriański, lata 1..9999 jak `datetime.date`).
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    pub fn nowy(rok: i32, miesiac: u32, dzien: u32) -> Option<Self> {
        if !(1..=9999).contains(&rok) || !(1..=12).contains(&miesiac) {
            return None;
        }
        if dzien == 0 || dzien > dni_w_miesiacu(rok, miesiac) {
            return None;
        }
        Some(Data { rok, miesiac, dzien })
    }

    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    pub fn dodaj_dni(&self, dni: i64) -> Data {
        let (rok, miesiac, dzien) = cywil_z_dni(dni_z_cywilu(self.rok, self.miesiac, self.dzien) + dni);
        Data { rok, miesiac, dzien }
    }
}

/// Czas lokalny bez strefy czasowej.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Czas {
    pub data: Data,
    pub godzina: u32,
    pub minuta: u32,
    pub sekunda: u32,
    pub mikrosekunda: u32,
}

impl Czas {
    pub fn now_lokalny() -> Czas {
        Czas::z_epoch_lokalny(teraz_zegara()).unwrap_or(Czas {
            data: Data {
                rok: 1970,
                miesiac: 1,
                dzien: 1,
            },
            godzina: 0,
            minuta: 0,
            sekunda: 0,
            mikrosekunda: 0,
        })
    }

    pub fn dodaj_dni(&self, dni: i64) -> Czas {
        Czas {
            data: self.data.dodaj_dni(dni),
            ..*self
        }
    }

    /// `datetime.fromtimestamp(ts)` w czasie lokalnym.
    pub fn z_epoch_lokalny(ts: f64) -> Result<Czas, Blad> {
        if !ts.is_finite() {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Invalid value NaN or infinity"));
        }
        let zaokr = (ts * 1_000_000.0).round_ties_even();
        if !zaokr.is_finite() || zaokr.abs() > 9.0e18 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "timestamp out of range for platform time_t",
            ));
        }
        let total = zaokr as i128;
        let sek = total.div_euclid(1_000_000);
        let mikrosekunda = total.rem_euclid(1_000_000) as u32;
        if sek < i64::MIN as i128 || sek > i64::MAX as i128 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "timestamp out of range for platform time_t",
            ));
        }
        let (data, godzina, minuta, sekunda) = lokalny_z_sekund(sek as i64)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "timestamp out of range for platform time_t"))?;
        Ok(Czas {
            data,
            godzina,
            minuta,
            sekunda,
            mikrosekunda,
        })
    }

    /// `datetime.fromisoformat(str(tekst)).replace(tzinfo=None)` dla typowych formatów ISO.
    pub fn z_isoformat(tekst: &str) -> Option<Czas> {
        let bajty = tekst.as_bytes();
        let (data, reszta) = parsuj_date_iso(bajty)?;
        if reszta.is_empty() {
            return Some(Czas {
                data,
                godzina: 0,
                minuta: 0,
                sekunda: 0,
                mikrosekunda: 0,
            });
        }
        let separator = reszta[0];
        if !matches!(separator, b'T' | b't' | b' ') {
            return None;
        }
        let (godzina, minuta, sekunda, mikrosekunda) = parsuj_czas_iso(&reszta[1..])?;
        Some(Czas {
            data,
            godzina,
            minuta,
            sekunda,
            mikrosekunda,
        })
    }

    fn format_minuty(&self) -> String {
        format!(
            "{:04}-{:02}-{:02} {:02}:{:02}",
            self.data.rok, self.data.miesiac, self.data.dzien, self.godzina, self.minuta
        )
    }
}

/// Katalogi z sąsiada `_sciezki` (moduł rdzenia `profiles__sciezki`).
pub trait Sciezki {
    fn dane(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::dane(&Proces)
    }

    fn jarvo(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::jarvo(&Proces)
    }

    fn stan(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::stan(&Proces)
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::skarbiec(&Proces)
    }

    fn hermes(&self) -> Result<OsString, Blad> {
        Ok(crate::profiles__sciezki::hermes(&Proces))
    }

    /// Ścieżka `stan.json` zewnętrznej sesji Kernel (`JARVO_KERNEL_STAN` albo `~/kernel/stan.json`).
    fn kernel_stan(&self) -> Result<PathBuf, Blad> {
        if let Some(plik) = std::env::var_os("JARVO_KERNEL_STAN").filter(|v| !v.is_empty()) {
            return Ok(system::pathlib(&plik));
        }
        let dom = system::dom()?;
        Ok(zlacz(&zlacz(&dom, "kernel"), "stan.json"))
    }

    /// Plik skryptu opakowującego (do ścieżek słownika i `jarvo_link.py` sąsiadów).
    fn plik_skryptu(&self) -> Option<PathBuf> {
        None
    }

    /// Interpreter Pythona (`sys.executable`) do `jarvo_link.py`; `None`, gdy go nie ma.
    fn python(&self) -> Option<PathBuf> {
        None
    }
}

/// Implementor z domyślnymi ścieżkami i poleceniem Hermesa z `profiles__sciezki`.
#[derive(Debug)]
pub struct SciezkiRust;

impl Sciezki for SciezkiRust {}

/// Katalog misji z sąsiada `_sciezki` (stała `MISSIONS_DIR` wiązania).
pub fn misje() -> Result<PathBuf, Blad> {
    crate::profiles__sciezki::misje(&Proces)
}

/// Moduły sąsiadów: gotowe w rdzeniu (`profiles_briefy`, `profiles_kopalnia`, `profiles_liczby`, `profiles_prosty`
/// i `profiles_raport_strona`) mają domyślne wywołania bezpośrednie, a `lekcje` i `poczekalnia` wiązanie PyO3
/// przekazuje do modułów Pythona.
pub trait Zaleznosci {
    fn liczby_jakosc(&self, karty: &[Value], zdarzenia: &Map<String, Value>) -> Result<Value, BladZaleznosci> {
        crate::profiles_liczby::jakosc(karty, zdarzenia).map_err(BladZaleznosci::from)
    }

    fn liczby_dane_domyslne(&self) -> Result<PathBuf, BladZaleznosci> {
        liczby_dane_domyslne_rust()
    }

    fn liczby_policz(
        &self,
        dane: &Path,
        teraz: f64,
        dni: i64,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        liczby_policz_rust(dane, teraz, dni, przerwanie)
    }

    fn liczby_evals(
        &self,
        path: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        crate::profiles_liczby::evals(path, 6, przerwanie).map_err(BladZaleznosci::from)
    }

    fn briefy_synchronizuj(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladZaleznosci> {
        briefy_synchronizuj_rust(przerwanie)
    }

    fn briefy_otwarte(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladZaleznosci> {
        briefy_otwarte_rust(przerwanie)
    }

    fn briefy_identyfikator(&self, zadanie: &str, teraz: &Czas) -> Result<String, BladZaleznosci> {
        briefy_identyfikator_rust(zadanie, teraz)
    }

    fn briefy_tydzien(
        &self,
        dzis: &Data,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        briefy_tydzien_rust(dzis, przerwanie)
    }

    fn kopalnia_zbierz(
        &self,
        dane: &Path,
        teraz: &Czas,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        kopalnia_zbierz_rust(dane, teraz, przerwanie)
    }

    fn prosty_tydzien(
        &self,
        dane: &Path,
        teraz: f64,
        dni: i64,
        plik_skryptu: &Path,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        prosty_tydzien_rust(dane, teraz, dni, plik_skryptu, przerwanie)
    }

    fn lekcje_domyslne(&self) -> Result<(PathBuf, PathBuf), BladZaleznosci>;
    fn lekcje_podsumuj(&self, plik: &Path, evals: &Path) -> Result<Value, BladZaleznosci>;
    fn poczekalnia_podsumuj(&self, dane: &Path) -> Result<Value, BladZaleznosci>;

    fn raport_strona_zapisz(
        &self,
        summary: &Value,
        teraz: f64,
        plik_skryptu: &Path,
        python: Option<&Path>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Value, BladZaleznosci> {
        raport_strona_zapisz_rust(summary, teraz, plik_skryptu, python, przerwanie)
    }

    /// Podmieniony `load_live` (testy), gdy wiązanie dostało moduł opakowujący.
    fn load_live_nadpisany(&self, _window_s: i64) -> Option<Result<Value, BladZaleznosci>> {
        None
    }
}

struct SciezkiBriefy;

impl crate::profiles_briefy::Sciezki for SciezkiBriefy {
    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::skarbiec(&Proces)
    }

    fn dane(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::dane(&Proces)
    }
}

struct SciezkiLiczb;

impl crate::profiles_liczby::Sciezki for SciezkiLiczb {
    fn dane(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::dane(&Proces)
    }
}

fn liczby_dane_domyslne_rust() -> Result<PathBuf, BladZaleznosci> {
    crate::profiles_liczby::dane_domyslne(&SciezkiLiczb).map_err(BladZaleznosci::from)
}

pub fn liczby_policz_rust(
    dane: &Path,
    teraz: f64,
    dni: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladZaleznosci> {
    let cisza = std::env::var_os("JARVO_CISZA_MIN");
    let cisza_min = crate::profiles_liczby::cisza_min(cisza.as_deref()).map_err(BladZaleznosci::from)?;
    crate::profiles_liczby::policz(dane, teraz, dni, cisza_min, przerwanie).map_err(BladZaleznosci::from)
}

pub fn prosty_tydzien_rust(
    dane: &Path,
    teraz: f64,
    dni: i64,
    plik_skryptu: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladZaleznosci> {
    crate::profiles_prosty::tydzien(dane, teraz, dni, &Proces, plik_skryptu, przerwanie).map_err(BladZaleznosci::from)
}

pub fn raport_strona_zapisz_rust(
    summary: &Value,
    teraz: f64,
    plik_skryptu: &Path,
    python: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladZaleznosci> {
    let wynik = crate::profiles_raport_strona::zapisz_z_przerwaniem(
        summary,
        teraz,
        None,
        python,
        &Proces,
        plik_skryptu,
        przerwanie,
    );
    wynik.map_err(|blad| match blad {
        crate::profiles_raport_strona::BladStrony::Rdzen(blad) => BladZaleznosci::from(blad),
        crate::profiles_raport_strona::BladStrony::Przerwanie(e) => BladZaleznosci::Rdzen {
            kategoria: KategoriaZaleznosci::Przerwanie,
            blad: Blad::bez_sciezki(e),
        },
    })
}

fn data_briefy(data: &Data) -> crate::profiles_briefy::Data {
    crate::profiles_briefy::Data {
        rok: data.rok,
        miesiac: data.miesiac,
        dzien: data.dzien,
    }
}

pub fn briefy_synchronizuj_rust(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladZaleznosci> {
    crate::profiles_briefy::synchronizuj(&SciezkiBriefy, None, None, przerwanie)
        .map(|_| ())
        .map_err(BladZaleznosci::from)
}

pub fn briefy_otwarte_rust(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladZaleznosci> {
    crate::profiles_briefy::otwarte(&SciezkiBriefy, None, None, przerwanie).map_err(BladZaleznosci::from)
}

fn briefy_identyfikator_rust(zadanie: &str, teraz: &Czas) -> Result<String, BladZaleznosci> {
    let data = data_briefy(&teraz.data);
    crate::profiles_briefy::identyfikator(zadanie, &data).map_err(BladZaleznosci::from)
}

pub fn briefy_tydzien_rust(
    dzis: &Data,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladZaleznosci> {
    let data = data_briefy(dzis);
    crate::profiles_briefy::tydzien(&SciezkiBriefy, Some(&data), None, przerwanie).map_err(BladZaleznosci::from)
}

struct PrzerwanieRef<'a> {
    f: RefCell<&'a mut dyn FnMut() -> io::Result<()>>,
}

impl PrzerwanieRef<'_> {
    fn sprawdz(&self) -> io::Result<()> {
        let mut f = self.f.borrow_mut();
        let g: &mut dyn FnMut() -> io::Result<()> = &mut **f;
        g()
    }
}

struct SciezkiKopalni<'a, 'b> {
    przerwanie: &'a PrzerwanieRef<'b>,
}

impl crate::profiles_kopalnia::Sciezki for SciezkiKopalni<'_, '_> {
    fn dane(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::dane(&Proces)
    }

    fn skarbiec(&self) -> Result<PathBuf, Blad> {
        crate::profiles__sciezki::skarbiec(&Proces)
    }

    fn sesje_zwyklej_rozmowy(
        &self,
        dane: &Path,
        baza: &crate::profiles_kopalnia::Baza,
    ) -> Result<HashSet<String>, Blad> {
        let mut przerw = || self.przerwanie.sprawdz().map_err(Blad::bez_sciezki);
        let mut dzieci = DzieciBazy {
            baza,
            przerwanie: self.przerwanie,
        };
        let conn: Option<&mut dyn crate::profiles__sciezki::DzieciSesji<Blad>> = Some(&mut dzieci);
        crate::profiles__sciezki::sesje_zwyklej_rozmowy::<Blad>(dane, &Proces, conn, &mut przerw)
    }
}

struct DzieciBazy<'a, 'b, 'c> {
    baza: &'a crate::profiles_kopalnia::Baza,
    przerwanie: &'b PrzerwanieRef<'c>,
}

impl crate::profiles__sciezki::DzieciSesji<Blad> for DzieciBazy<'_, '_, '_> {
    fn dzieci(&mut self, ids: &[String]) -> Result<Vec<String>, crate::profiles__sciezki::BladDzieci<Blad>> {
        if ids.is_empty() {
            return Ok(Vec::new());
        }
        let znaki = vec!["?"; ids.len()].join(",");
        let sql = format!("SELECT id FROM sessions WHERE parent_session_id IN ({znaki})");
        let parametry: Vec<crate::profiles_kopalnia::Parametr> = ids
            .iter()
            .map(|id| crate::profiles_kopalnia::Parametr::Tekst(id.clone()))
            .collect();
        let mut przerw = || self.przerwanie.sprawdz();
        match self.baza.zapytanie_z_przerwaniem(&sql, &parametry, &mut przerw) {
            Ok(wiersze) => Ok(wiersze
                .into_iter()
                .filter_map(|wiersz| wiersz.into_iter().next())
                .map(|v| tekst_pythona(&v))
                .collect()),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Sqlite, ..
            }) => Err(crate::profiles__sciezki::BladDzieci::Sqlite),
            Err(e) => Err(crate::profiles__sciezki::BladDzieci::Inne(e)),
        }
    }
}

static WIERSZ_BRIEFU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(crate::profiles_briefy::WZOR_WIERSZ).expect("wzór wiersza briefu"));

struct BriefyRust;

impl crate::profiles_kopalnia::Briefy for BriefyRust {
    fn folder(&self) -> Result<String, Blad> {
        Ok(crate::profiles_briefy::FOLDER.to_owned())
    }

    fn wiersz(&self, linia: &str) -> Result<Option<crate::profiles_kopalnia::WierszBriefu>, Blad> {
        let Some(m) = WIERSZ_BRIEFU_RE.captures(linia) else {
            return Ok(None);
        };
        let grupa = |i: usize| m.get(i).map_or_else(String::new, |g| g.as_str().to_owned());
        Ok(Some(crate::profiles_kopalnia::WierszBriefu {
            numer: grupa(1),
            decyzja: grupa(2),
            odpowiedz: grupa(3),
            co_zrobione: grupa(5),
        }))
    }
}

fn kopalnia_zbierz_rust(
    dane: &Path,
    teraz: &Czas,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladZaleznosci> {
    let p = PrzerwanieRef {
        f: RefCell::new(przerwanie),
    };
    let sciezki = SciezkiKopalni { przerwanie: &p };
    let mut przerw = || p.sprawdz();
    let czas = crate::profiles_kopalnia::Czas {
        data: crate::profiles_kopalnia::Data {
            rok: teraz.data.rok,
            miesiac: teraz.data.miesiac,
            dzien: teraz.data.dzien,
        },
        godzina: teraz.godzina,
        minuta: teraz.minuta,
        sekunda: teraz.sekunda,
        mikrosekunda: teraz.mikrosekunda,
    };
    crate::profiles_kopalnia::zbierz(Some(dane), None, Some(&czas), &sciezki, &BriefyRust, &mut przerw)
        .map_err(BladZaleznosci::from)
}

/// Wynik `main`: kod wyjścia i tekst na wyjściu albo wyjście argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Zakonczony { kod: i32, wyjscie: String },
    Pomoc { tekst: String },
    Blad { tekst: String },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Tryb {
    Daily,
    Weekly,
}

impl Tryb {
    fn nazwa(self) -> &'static str {
        match self {
            Tryb::Daily => "daily",
            Tryb::Weekly => "weekly",
        }
    }
}

#[derive(Debug)]
struct Argumenty {
    tryb: Tryb,
    fixture: Option<String>,
    now: Option<f64>,
}

enum Parsowanie {
    Uruchom(Argumenty),
    Pomoc,
    Blad(String),
}

const UZYCIE: &str = "[-h] [--mode {daily,weekly}] [--fixture FIXTURE] [--now NOW]";
const CZESCI_UZYCIA: [&str; 4] = ["[-h]", "[--mode {daily,weekly}]", "[--fixture FIXTURE]", "[--now NOW]"];
const POMOC_OPCJE: &str = "options:\n  -h, --help            show this help message and exit\n  --mode {daily,weekly}\n  --fixture FIXTURE\n  --now NOW\n";

/// Linia `usage:` zawijana jak argparse (domyślne 80 kolumn terminala minus 2, wcięcie pod nazwą programu).
fn linia_uzycia(prog: &str) -> String {
    const SZEROKOSC: usize = 78;
    const PREFIKS: &str = "usage: ";
    let pelne = format!("{PREFIKS}{prog} {UZYCIE}");
    if pelne.chars().count() <= SZEROKOSC {
        return pelne;
    }
    let wciecie = PREFIKS.len() + prog.chars().count() + 1;
    let szerokosc = SZEROKOSC.saturating_sub(wciecie).max(1);
    let mut linie: Vec<String> = Vec::new();
    let mut biezaca = String::new();
    for czesc in CZESCI_UZYCIA {
        if biezaca.is_empty() {
            biezaca.push_str(czesc);
        } else if biezaca.chars().count() + 1 + czesc.chars().count() <= szerokosc {
            biezaca.push(' ');
            biezaca.push_str(czesc);
        } else {
            linie.push(std::mem::take(&mut biezaca));
            biezaca.push_str(czesc);
        }
    }
    if !biezaca.is_empty() {
        linie.push(biezaca);
    }
    let separator = format!("\n{}", " ".repeat(wciecie));
    format!("{PREFIKS}{prog} {}", linie.join(&separator))
}

fn tekst_pomocy(prog: &str) -> String {
    format!("{}\n\n{POMOC_OPCJE}", linia_uzycia(prog))
}

fn tekst_bledu(prog: &str, komunikat: String) -> String {
    format!("{}\n{prog}: error: {komunikat}\n", linia_uzycia(prog))
}

fn liczba_ujemna(s: &str) -> bool {
    let Some(reszta) = s.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.bytes().all(|b| b.is_ascii_digit()) {
        return true;
    }
    let mut czesci = reszta.split('.');
    match (czesci.next(), czesci.next(), czesci.next()) {
        (Some(a), Some(b), None) => {
            !b.is_empty() && a.bytes().all(|x| x.is_ascii_digit()) && b.bytes().all(|x| x.is_ascii_digit())
        }
        _ => false,
    }
}

fn wyglada_na_opcje(s: &str) -> bool {
    s.len() > 1 && s.starts_with('-') && !liczba_ujemna(s)
}

fn parsuj_argumenty(argv: &[String]) -> Parsowanie {
    let mut tryb = Tryb::Daily;
    let mut fixture: Option<String> = None;
    let mut now: Option<f64> = None;
    let mut nieznane: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            nieznane.push(arg.clone());
            nieznane.extend(argv[i + 1..].iter().cloned());
            break;
        }
        if let Some(dlugi) = arg.strip_prefix("--") {
            let (nazwa, wartosc) = match dlugi.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (dlugi, None),
            };
            const OPCJE: [&str; 4] = ["help", "mode", "fixture", "now"];
            let pasujace: Vec<&str> = OPCJE.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
            let opcja = if pasujace.len() == 1 {
                Some(pasujace[0])
            } else if pasujace.len() > 1 {
                let mozliwe = pasujace.iter().map(|o| format!("--{o}")).collect::<Vec<_>>().join(", ");
                return Parsowanie::Blad(format!("ambiguous option: {arg} could match {mozliwe}"));
            } else {
                None
            };
            let wartosc_opcji = |kanoniczna: &str, i: &mut usize| -> Result<String, String> {
                if let Some(v) = wartosc {
                    return Ok(v.to_owned());
                }
                match argv.get(*i + 1) {
                    Some(n) if !wyglada_na_opcje(n) => {
                        *i += 1;
                        Ok(n.clone())
                    }
                    _ => Err(format!("argument --{kanoniczna}: expected one argument")),
                }
            };
            match opcja {
                None => nieznane.push(arg.clone()),
                Some("help") => {
                    if let Some(v) = wartosc {
                        return Parsowanie::Blad(format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ));
                    }
                    return Parsowanie::Pomoc;
                }
                Some("mode") => {
                    let w = match wartosc_opcji("mode", &mut i) {
                        Ok(w) => w,
                        Err(e) => return Parsowanie::Blad(e),
                    };
                    tryb = match w.as_str() {
                        "daily" => Tryb::Daily,
                        "weekly" => Tryb::Weekly,
                        _ => {
                            return Parsowanie::Blad(format!(
                                "argument --mode: invalid choice: {} (choose from 'daily', 'weekly')",
                                system::repr_napisu(&w)
                            ));
                        }
                    };
                }
                Some("fixture") => {
                    let w = match wartosc_opcji("fixture", &mut i) {
                        Ok(w) => w,
                        Err(e) => return Parsowanie::Blad(e),
                    };
                    fixture = Some(w);
                }
                Some("now") => {
                    let w = match wartosc_opcji("now", &mut i) {
                        Ok(w) => w,
                        Err(e) => return Parsowanie::Blad(e),
                    };
                    match parsuj::<f64>(&w) {
                        Some(v) => now = Some(v),
                        None => {
                            return Parsowanie::Blad(format!(
                                "argument --now: invalid float value: {}",
                                system::repr_napisu(&w)
                            ));
                        }
                    }
                }
                _ => unreachable!(),
            }
        } else if arg.starts_with("-h") && !arg.starts_with("-h=") {
            return Parsowanie::Pomoc;
        } else if let Some(v) = arg.strip_prefix("-h=") {
            return Parsowanie::Blad(format!(
                "argument -h/--help: ignored explicit argument {}",
                system::repr_napisu(v)
            ));
        } else {
            nieznane.push(arg.clone());
        }
        i += 1;
    }
    if !nieznane.is_empty() {
        return Parsowanie::Blad(format!("unrecognized arguments: {}", nieznane.join(" ")));
    }
    Parsowanie::Uruchom(Argumenty { tryb, fixture, now })
}

fn teraz_zegara() -> f64 {
    match SystemTime::now().duration_since(UNIX_EPOCH) {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    }
}

fn bajt_z_serde(tekst: &str, linia: usize, kolumna: usize) -> usize {
    let bajty = tekst.as_bytes();
    let mut b = 0usize;
    let mut l = 1usize;
    while l < linia && b < bajty.len() {
        if bajty[b] == b'\n' {
            l += 1;
        }
        b += 1;
    }
    if kolumna == 0 && linia > 1 {
        return b.saturating_sub(1).min(bajty.len());
    }
    (b + kolumna.saturating_sub(1)).min(bajty.len())
}

fn znak_z_bajtu(tekst: &str, bajt: usize) -> usize {
    let mut b = bajt.min(tekst.len());
    while !tekst.is_char_boundary(b) {
        b -= 1;
    }
    tekst[..b].chars().count()
}

fn czy_odstep(c: char) -> bool {
    matches!(c, ' ' | '\t' | '\n' | '\r')
}

fn poprzedni_niews(znaki: &[char], od: usize) -> Option<(usize, char)> {
    let mut i = od.min(znaki.len());
    while i > 0 {
        i -= 1;
        if !czy_odstep(znaki[i]) {
            return Some((i, znaki[i]));
        }
    }
    None
}

fn kontekst_kontenera(znaki: &[char], koniec: usize) -> Option<char> {
    let mut stos = Vec::new();
    let mut w_napisie = false;
    let mut i = 0;
    while i < koniec && i < znaki.len() {
        let c = znaki[i];
        if w_napisie {
            if c == '\\' {
                i += 2;
                continue;
            }
            if c == '"' {
                w_napisie = false;
            }
        } else {
            match c {
                '"' => w_napisie = true,
                '{' | '[' => stos.push(c),
                '}' if stos.last() == Some(&'{') => {
                    stos.pop();
                }
                ']' if stos.last() == Some(&'[') => {
                    stos.pop();
                }
                _ => {}
            }
        }
        i += 1;
    }
    stos.last().copied()
}

fn ostatni_nieescaped_cudzyslow(znaki: &[char], przed: usize) -> Option<usize> {
    let mut i = przed.min(znaki.len());
    while i > 0 {
        i -= 1;
        if znaki[i] != '"' {
            continue;
        }
        let mut ukosnikow = 0;
        let mut j = i;
        while j > 0 && znaki[j - 1] == '\\' {
            ukosnikow += 1;
            j -= 1;
        }
        if ukosnikow % 2 == 0 {
            return Some(i);
        }
    }
    None
}

fn ostatni_aktywny_ukosnik(znaki: &[char], koniec: usize) -> Option<usize> {
    let mut w_napisie = false;
    let mut ostatni = None;
    let mut i = 0;
    while i < koniec && i < znaki.len() {
        let c = znaki[i];
        if w_napisie {
            if c == '\\' {
                ostatni = Some(i);
                i += 2;
                continue;
            }
            if c == '"' {
                w_napisie = false;
            }
        } else if c == '"' {
            w_napisie = true;
        }
        i += 1;
    }
    ostatni
}

fn poczatek_liczby(znaki: &[char], od: usize) -> usize {
    let mut start = od.min(znaki.len());
    while start > 0 && (znaki[start - 1].is_ascii_digit() || matches!(znaki[start - 1], '.' | 'e' | 'E' | '+' | '-')) {
        start -= 1;
    }
    start
}

fn dopasuj_liczbe_pythona(znaki: &[char], start: usize) -> usize {
    let len = znaki.len();
    let mut i = start;
    if i < len && znaki[i] == '-' {
        i += 1;
    }
    if i >= len {
        return 0;
    }
    if znaki[i] == '0' {
        i += 1;
    } else if znaki[i].is_ascii_digit() {
        i += 1;
        while i < len && znaki[i].is_ascii_digit() {
            i += 1;
        }
    } else {
        return 0;
    }
    if i < len && znaki[i] == '.' {
        let mut j = i + 1;
        if j < len && znaki[j].is_ascii_digit() {
            j += 1;
            while j < len && znaki[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    if i < len && matches!(znaki[i], 'e' | 'E') {
        let mut j = i + 1;
        if j < len && matches!(znaki[j], '+' | '-') {
            j += 1;
        }
        if j < len && znaki[j].is_ascii_digit() {
            j += 1;
            while j < len && znaki[j].is_ascii_digit() {
                j += 1;
            }
            i = j;
        }
    }
    i - start
}

fn blad_liczby(znaki: &[char], od: usize) -> (String, usize) {
    let start = poczatek_liczby(znaki, od);
    if start < znaki.len() && (znaki[start] == '-' || znaki[start].is_ascii_digit()) {
        let dlugosc = dopasuj_liczbe_pythona(znaki, start);
        if dlugosc == 0 {
            return ("Expecting value".to_owned(), start);
        }
        let koniec = start + dlugosc;
        if koniec < znaki.len() {
            let komunikat = if kontekst_kontenera(znaki, start).is_none() {
                "Extra data"
            } else {
                "Expecting ',' delimiter"
            };
            return (komunikat.to_owned(), koniec);
        }
    }
    ("Expecting value".to_owned(), start)
}

fn eof_napisu(znaki: &[char]) -> (String, usize) {
    let koniec = znaki.len();
    if let Some(b) = ostatni_aktywny_ukosnik(znaki, koniec)
        && b + 1 < koniec
        && znaki[b + 1] == 'u'
        && koniec.saturating_sub(b + 2) < 4
    {
        return ("Invalid \\uXXXX escape".to_owned(), b + 1);
    }
    let otwarcie = ostatni_nieescaped_cudzyslow(znaki, koniec).unwrap_or(0);
    ("Unterminated string starting at".to_owned(), otwarcie)
}

fn eof_obiektu(znaki: &[char]) -> (String, usize) {
    let koniec = znaki.len();
    match poprzedni_niews(znaki, koniec) {
        Some((_, '{')) => ("Expecting property name enclosed in double quotes".to_owned(), koniec),
        Some((cudzyslow, '"')) => {
            let komunikat = match ostatni_nieescaped_cudzyslow(znaki, cudzyslow)
                .and_then(|otwarcie| poprzedni_niews(znaki, otwarcie))
                .map(|(_, c)| c)
            {
                Some('{') | Some(',') => "Expecting ':' delimiter",
                _ => "Expecting ',' delimiter",
            };
            (komunikat.to_owned(), koniec)
        }
        _ => ("Expecting ',' delimiter".to_owned(), koniec),
    }
}

fn eof_listy(znaki: &[char]) -> (String, usize) {
    let koniec = znaki.len();
    match poprzedni_niews(znaki, koniec) {
        Some((_, '[')) => ("Expecting value".to_owned(), koniec),
        _ => ("Expecting ',' delimiter".to_owned(), koniec),
    }
}

fn eof_wartosci(znaki: &[char]) -> (String, usize) {
    let koniec = znaki.len();
    let mut ident_start = koniec;
    while ident_start > 0 && znaki[ident_start - 1].is_ascii_alphabetic() {
        ident_start -= 1;
    }
    if ident_start < koniec && matches!(znaki[ident_start], 't' | 'f' | 'n') {
        return ("Expecting value".to_owned(), ident_start);
    }
    let start = poczatek_liczby(znaki, koniec);
    if start < koniec && (znaki[start] == '-' || znaki[start].is_ascii_digit()) {
        let dlugosc = dopasuj_liczbe_pythona(znaki, start);
        if dlugosc == 0 {
            return ("Expecting value".to_owned(), start);
        }
        let liczba_koniec = start + dlugosc;
        if liczba_koniec < koniec {
            let komunikat = if kontekst_kontenera(znaki, start).is_none() {
                "Extra data"
            } else {
                "Expecting ',' delimiter"
            };
            return (komunikat.to_owned(), liczba_koniec);
        }
    }
    if let Some((_, ',')) = poprzedni_niews(znaki, koniec)
        && kontekst_kontenera(znaki, koniec) == Some('{')
    {
        return ("Expecting property name enclosed in double quotes".to_owned(), koniec);
    }
    ("Expecting value".to_owned(), koniec)
}

fn tlumacz_blad_json(tekst: &str, e: &serde_json::Error) -> (String, usize) {
    let pelny = e.to_string();
    let sufiks = format!(" at line {} column {}", e.line(), e.column());
    let kod = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
    let znaki: Vec<char> = tekst.chars().collect();
    if kod.starts_with("EOF while parsing") {
        return match kod {
            "EOF while parsing a string" => eof_napisu(&znaki),
            "EOF while parsing an object" => eof_obiektu(&znaki),
            "EOF while parsing a list" => eof_listy(&znaki),
            _ => eof_wartosci(&znaki),
        };
    }
    let bajt = bajt_z_serde(tekst, e.line(), e.column());
    let znak = znak_z_bajtu(tekst, bajt);
    match kod {
        "expected value" => ("Expecting value".to_owned(), znak),
        "key must be a string" => ("Expecting property name enclosed in double quotes".to_owned(), znak),
        "expected `:`" => ("Expecting ':' delimiter".to_owned(), znak),
        "expected `,` or `]`" | "expected `,` or `}`" => ("Expecting ',' delimiter".to_owned(), znak),
        "trailing characters" => ("Extra data".to_owned(), znak),
        "trailing comma" => {
            let znak_konca = znaki.get(znak).copied();
            let mut przecinek = znak;
            while przecinek > 0 && czy_odstep(znaki[przecinek - 1]) {
                przecinek -= 1;
            }
            if przecinek > 0 && znaki[przecinek - 1] == ',' {
                przecinek -= 1;
            } else {
                przecinek = znak;
            }
            let komunikat = if znak_konca == Some(']') {
                "Illegal trailing comma before end of array"
            } else {
                "Illegal trailing comma before end of object"
            };
            (komunikat.to_owned(), przecinek)
        }
        "invalid escape" => {
            let do_ = (znak + 1).min(znaki.len());
            if let Some(b) = ostatni_aktywny_ukosnik(&znaki, do_) {
                if b + 1 < znaki.len() && znaki[b + 1] == 'u' {
                    return ("Invalid \\uXXXX escape".to_owned(), b + 1);
                }
                return ("Invalid \\escape".to_owned(), b);
            }
            ("Invalid \\escape".to_owned(), znak)
        }
        "control character (\\u0000-\\u001F) found while parsing a string" => {
            ("Invalid control character at".to_owned(), znak)
        }
        "invalid number" => blad_liczby(&znaki, znak),
        "expected ident" => {
            let mut start = znak.min(znaki.len());
            while start > 0 && znaki[start - 1].is_ascii_alphabetic() {
                start -= 1;
            }
            ("Expecting value".to_owned(), start)
        }
        _ => (kod.to_owned(), znak),
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, BladRaportu> {
    if tekst.starts_with('\u{feff}') {
        return Err(BladRaportu::Rdzen(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        }));
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let (komunikat, pozycja) = tlumacz_blad_json(tekst, &e);
        BladRaportu::Rdzen(Blad::Json {
            komunikat,
            pozycja,
            dokument: tekst.to_owned(),
        })
    })
}

fn wczytaj_json_opcjonalnie(plik: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10).ok()?;
    match jarvo_fundament::json::loads(&tekst).ok()? {
        Value::Null => None,
        wartosc => Some(wartosc),
    }
}

fn przyciety(tekst: &str, ile: usize) -> String {
    tekst.chars().take(ile).collect()
}

fn pole<'a>(mapa: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, BladRaportu> {
    mapa.get(klucz)
        .ok_or_else(|| BladRaportu::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz)))
}

fn obiekt<'a>(v: &'a Value, opis: &str) -> Result<&'a Map<String, Value>, BladRaportu> {
    v.as_object().ok_or_else(|| {
        BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("{opis}: oczekiwano słownika, a jest {}", typ_pythona(v)),
        ))
    })
}

fn klucz_json(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => "null".to_owned(),
        Value::Bool(true) => "true".to_owned(),
        Value::Bool(false) => "false".to_owned(),
        inne => tekst_pythona(inne),
    }
}

fn liczba_lub_zero(v: Option<&Value>) -> Result<f64, BladRaportu> {
    let Some(v) = v else {
        return Ok(0.0);
    };
    if !prawdziwa(v) {
        return Ok(0.0);
    }
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| BladRaportu::Rdzen(Blad::komunikat(Rodzaj::ZlyTyp, "liczba spoza zakresu float"))),
        inne => Err(BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("nie można porównać {} z float", typ_pythona(inne)),
        ))),
    }
}

fn events_z_shows(shows: Option<&Value>, id: &str) -> Result<Value, BladRaportu> {
    let Some(shows_val) = shows else {
        return Ok(Value::Array(Vec::new()));
    };
    let shows = shows_val.as_object().ok_or_else(|| {
        BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(shows_val)),
        ))
    })?;
    let wpis = match shows.get(id) {
        Some(v) if prawdziwa(v) => v,
        _ => return Ok(Value::Array(Vec::new())),
    };
    let mapa = wpis.as_object().ok_or_else(|| {
        BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(wpis)),
        ))
    })?;
    Ok(mapa.get("events").cloned().unwrap_or_else(|| Value::Array(Vec::new())))
}

fn brief_map(t: &Map<String, Value>) -> Result<Map<String, Value>, BladRaportu> {
    let id = pole(t, "id")?;
    let mut wynik = Map::new();
    wynik.insert("id".to_owned(), id.clone());
    wynik.insert("title".to_owned(), t.get("title").cloned().unwrap_or(Value::Null));
    wynik.insert("assignee".to_owned(), t.get("assignee").cloned().unwrap_or(Value::Null));
    wynik.insert("status".to_owned(), t.get("status").cloned().unwrap_or(Value::Null));
    Ok(wynik)
}

/// `_hermes(*args)`: uruchamia program Hermesa z limitem 120 s i przerwaniem sygnałem.
fn hermes<S: Sciezki>(
    sciezki: &S,
    args: &[&str],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<String, BladRaportu> {
    let program = sciezki.hermes().map_err(BladRaportu::Rdzen)?;
    let mut argv = Vec::with_capacity(args.len() + 1);
    argv.push(program.to_string_lossy().into_owned());
    argv.extend(args.iter().map(|a| (*a).to_owned()));
    let mut cmd = Command::new(&program);
    cmd.args(args);
    let mut przerw = || przerwanie().map_err(|e| BladRaportu::Rdzen(Blad::bez_sciezki(e)));
    let mut sen = |s: f64| -> Result<(), BladRaportu> {
        std::thread::sleep(Duration::from_secs_f64(s));
        Ok(())
    };
    let wynik = proces::wynik::<BladRaportu>(&mut cmd, CZAS_HERMESA, false, None, &mut przerw, &mut sen)?;
    match wynik {
        Ok(Some(output)) => {
            if proces::kod(output.status) != 0 {
                let stderr = proces::tekst(&output.stderr);
                let oczyszczony = system::py_strip(&stderr);
                return Err(BladRaportu::Runtime(przyciety(oczyszczony, 300)));
            }
            Ok(proces::tekst(&output.stdout))
        }
        Ok(None) => Err(BladRaportu::PrzekroczonyCzas {
            argv,
            sekundy: CZAS_HERMESA.as_secs(),
        }),
        Err(e) => Err(BladRaportu::Rdzen(Blad::systemu(e, Path::new(program.as_os_str())))),
    }
}

/// `load_live(window_s)`: tablica, karty w oknie i dziennik misji.
pub fn load_live<S: Sciezki>(
    misje: &Path,
    window_s: i64,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladRaportu> {
    let lista = hermes(sciezki, &["kanban", "list", "--json", "--archived"], przerwanie)?;
    let tekst_listy = if lista.is_empty() { "[]" } else { lista.as_str() };
    let tasks = parsuj_json(tekst_listy)?;
    let now = teraz_zegara();
    let tasks_arr = tasks.as_array().ok_or_else(|| {
        BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("oczekiwano listy zadań, a jest {}", typ_pythona(&tasks)),
        ))
    })?;
    let mut shows = Map::new();
    for t in tasks_arr {
        przerwanie().map_err(|e| BladRaportu::Rdzen(Blad::bez_sciezki(e)))?;
        let mapa = obiekt(t, "zadanie")?;
        let completed = liczba_lub_zero(mapa.get("completed_at"))?;
        let status = mapa.get("status").cloned().unwrap_or(Value::Null);
        let recent = completed > now - window_s as f64 || !matches!(status.as_str(), Some("done" | "archived"));
        if recent {
            let id = pole(mapa, "id")?;
            let id_tekst = match id {
                Value::String(s) => s.clone(),
                inne => {
                    return Err(BladRaportu::Rdzen(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("identyfikator karty musi być napisem, a jest {}", typ_pythona(inne)),
                    )));
                }
            };
            let pokaz = hermes(sciezki, &["kanban", "show", &id_tekst, "--json"], przerwanie)?;
            shows.insert(id_tekst, parsuj_json(&pokaz)?);
        }
    }
    let index_plik = zlacz(misje, "INDEX.md");
    let index = if index_plik.exists() {
        przenosne::czytaj_tekst(&index_plik, Kodowanie::Utf8, 10).map_err(BladRaportu::Rdzen)?
    } else {
        String::new()
    };
    let mut wynik = Map::new();
    wynik.insert("tasks".to_owned(), tasks);
    wynik.insert("shows".to_owned(), Value::Object(shows));
    wynik.insert("index".to_owned(), Value::String(index));
    Ok(Value::Object(wynik))
}

/// `summarize(data, now, window_s)`: liczniki, karty w oknie, blokady i jakość wykonawców.
pub fn summarize<Z: Zaleznosci>(data: &Value, now: f64, window_s: i64, zaleznosci: &Z) -> Result<Value, BladRaportu> {
    let dane = obiekt(data, "data")?;
    let tasks_val = pole(dane, "tasks")?;
    let tasks = tasks_val.as_array().ok_or_else(|| {
        BladRaportu::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("tasks: oczekiwano listy, a jest {}", typ_pythona(tasks_val)),
        ))
    })?;
    let shows = dane.get("shows");
    let mut statusy: Vec<(String, i64)> = Vec::new();
    let mut finished_vals: Vec<Value> = Vec::new();
    let mut finished_maps: Vec<&Map<String, Value>> = Vec::new();
    let mut blocked: Vec<&Map<String, Value>> = Vec::new();
    let mut in_flight: Vec<&Map<String, Value>> = Vec::new();
    for t in tasks {
        let mapa = obiekt(t, "zadanie")?;
        let status = mapa.get("status").cloned().unwrap_or(Value::Null);
        let status_str = status.as_str();
        if status_str != Some("archived") {
            let klucz = klucz_json(&status);
            if let Some((_, n)) = statusy.iter_mut().find(|(k, _)| *k == klucz) {
                *n += 1;
            } else {
                statusy.push((klucz, 1));
            }
        }
        if status_str == Some("done") {
            let completed = liczba_lub_zero(mapa.get("completed_at"))?;
            if completed > now - window_s as f64 {
                finished_vals.push(t.clone());
                finished_maps.push(mapa);
            }
        }
        if status_str == Some("blocked") {
            blocked.push(mapa);
        }
        if matches!(status_str, Some("ready" | "running" | "review" | "todo" | "triage")) {
            in_flight.push(mapa);
        }
    }
    let mut zdarzenia = Map::new();
    for mapa in &finished_maps {
        let id = pole(mapa, "id")?;
        let klucz = klucz_json(id);
        let ev = events_z_shows(shows, &klucz)?;
        zdarzenia.insert(klucz, ev);
    }
    let quality = zaleznosci
        .liczby_jakosc(&finished_vals, &zdarzenia)
        .map_err(BladRaportu::Zaleznosc)?;
    let mut counts = Map::new();
    for (status, ile) in statusy {
        counts.insert(status, Value::from(ile));
    }
    let mut finished_out = Vec::with_capacity(finished_maps.len());
    for mapa in &finished_maps {
        finished_out.push(Value::Object(brief_map(mapa)?));
    }
    let mut blocked_out = Vec::with_capacity(blocked.len());
    for mapa in blocked {
        let id = pole(mapa, "id")?;
        let klucz = klucz_json(id);
        let evs = events_z_shows(shows, &klucz)?;
        let mut reason = Value::Null;
        match &evs {
            Value::Array(lista) => {
                for e in lista.iter().rev() {
                    let em = obiekt(e, "zdarzenie")?;
                    if em.get("kind").and_then(Value::as_str) == Some("blocked") {
                        let payload = em.get("payload").cloned().unwrap_or_else(|| Value::Object(Map::new()));
                        let pm = payload.as_object().ok_or_else(|| {
                            BladRaportu::Rdzen(Blad::komunikat(
                                Rodzaj::BrakAtrybutu,
                                format!("'{}' object has no attribute 'get'", typ_pythona(&payload)),
                            ))
                        })?;
                        reason = pm.get("reason").cloned().unwrap_or(Value::Null);
                        break;
                    }
                }
            }
            Value::Null => {
                return Err(BladRaportu::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    "events nie jest listą",
                )));
            }
            inne => {
                return Err(BladRaportu::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("events nie jest listą: {}", typ_pythona(inne)),
                )));
            }
        }
        let mut wpis = brief_map(mapa)?;
        wpis.insert("reason".to_owned(), reason);
        blocked_out.push(Value::Object(wpis));
    }
    let mut in_flight_out = Vec::with_capacity(in_flight.len());
    for mapa in in_flight {
        in_flight_out.push(Value::Object(brief_map(mapa)?));
    }
    let index = match dane.get("index") {
        None => "",
        Some(Value::String(s)) => s.as_str(),
        Some(inne) => {
            return Err(BladRaportu::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("index: oczekiwano napisu, a jest {}", typ_pythona(inne)),
            )));
        }
    };
    let active_missions: Vec<Value> = jarvo_fundament::tekst::linie(index)
        .into_iter()
        .filter(|ln| ln.starts_with("| M-") || ln.starts_with("| Z-"))
        .take(20)
        .map(|ln| Value::String(ln.to_owned()))
        .collect();
    let mut wynik = Map::new();
    wynik.insert(
        "window_hours".to_owned(),
        Value::from((window_s as f64 / 3600.0) as i64),
    );
    wynik.insert("counts".to_owned(), Value::Object(counts));
    wynik.insert("finished".to_owned(), Value::Array(finished_out));
    wynik.insert("blocked".to_owned(), Value::Array(blocked_out));
    wynik.insert("in_flight".to_owned(), Value::Array(in_flight_out));
    wynik.insert("quality".to_owned(), quality);
    wynik.insert("active_missions".to_owned(), Value::Array(active_missions));
    Ok(Value::Object(wynik))
}

fn lejek(plik: &Path, teraz: &Czas) -> Result<(String, Vec<String>), BladRaportu> {
    if !plik.is_file() {
        return Ok(("lejek: nie założony".to_owned(), Vec::new()));
    }
    let dane = wczytaj_json_opcjonalnie(plik);
    let wpisy_val = dane.as_ref().and_then(Value::as_object).and_then(|m| m.get("wpisy"));
    let Some(Value::Array(wpisy)) = wpisy_val else {
        return Ok(("lejek: plik nieczytelny".to_owned(), Vec::new()));
    };
    let wpisy: Vec<&Map<String, Value>> = wpisy.iter().filter_map(Value::as_object).collect();
    let mut statusy: Vec<(String, i64)> = Vec::new();
    for w in &wpisy {
        let status = tekst_pythona(w.get("status").unwrap_or(&Value::Null));
        if let Some((_, n)) = statusy.iter_mut().find(|(k, _)| *k == status) {
            *n += 1;
        } else {
            statusy.push((status, 1));
        }
    }
    statusy.sort_by_key(|a| std::cmp::Reverse(a.1));
    let granica_doba = teraz.dodaj_dni(-1);
    let granica_tydzien = teraz.dodaj_dni(-7);
    let mut doba = 0i64;
    let mut tydzien = 0i64;
    for w in &wpisy {
        let tekst = tekst_pythona(w.get("utworzono").unwrap_or(&Value::Null));
        if let Some(k) = Czas::z_isoformat(&tekst) {
            if k > granica_doba {
                doba += 1;
            }
            if k > granica_tydzien {
                tydzien += 1;
            }
        }
    }
    let szkice: Vec<String> = wpisy
        .iter()
        .filter(|w| w.get("status").and_then(Value::as_str) == Some("szkic"))
        .map(|w| tekst_pythona(w.get("id").unwrap_or(&Value::Null)))
        .collect();
    let po = if statusy.is_empty() {
        "pusty".to_owned()
    } else {
        statusy
            .iter()
            .map(|(s, n)| format!("{s} {n}"))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let zgoda = if szkice.is_empty() {
        "czeka na zgodę: 0".to_owned()
    } else {
        let pierwsze = szkice.iter().take(5).cloned().collect::<Vec<_>>().join(", ");
        let wielokropek = if szkice.len() > 5 { ", …" } else { "" };
        format!("czeka na zgodę: {} ({pierwsze}{wielokropek})", szkice.len())
    };
    Ok((
        format!(
            "lejek {} ({po}); nowe 24 h: {doba}, 7 dni: {tydzien}; {zgoda}",
            wpisy.len()
        ),
        szkice,
    ))
}

fn rutyny(plik: &Path) -> Result<String, BladRaportu> {
    let dane = wczytaj_json_opcjonalnie(plik);
    let Some(dane) = dane else {
        return Ok("rutyny: brak cron/jobs.json".to_owned());
    };
    let zrodlo = match &dane {
        Value::Object(mapa) => mapa.get("jobs"),
        inne => Some(inne),
    };
    let jobs: Vec<&Map<String, Value>> = match zrodlo {
        Some(Value::Array(lista)) => lista.iter().filter_map(Value::as_object).collect(),
        Some(v) if prawdziwa(v) => match v {
            Value::String(_) | Value::Object(_) => Vec::new(),
            inne => {
                return Err(BladRaportu::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("jobs: nie da się iterować {}", typ_pythona(inne)),
                )));
            }
        },
        _ => Vec::new(),
    };
    if jobs.is_empty() {
        return Ok("rutyny: brak".to_owned());
    }
    let stoi: Vec<String> = jobs
        .iter()
        .filter(|j| {
            j.get("state").and_then(Value::as_str) == Some("paused")
                || matches!(j.get("enabled"), Some(Value::Bool(false)))
        })
        .map(|j| tekst_pythona(j.get("id").unwrap_or(&Value::Null)))
        .collect();
    if stoi.is_empty() {
        Ok(format!("rutyny: działają ({})", jobs.len()))
    } else {
        Ok(format!(
            "rutyny: wstrzymane {}/{} ({})",
            stoi.len(),
            jobs.len(),
            stoi.join(", ")
        ))
    }
}

fn kernel_z_pliku(plik: &Path) -> Result<Option<String>, BladRaportu> {
    if !plik.is_file() {
        return Ok(None);
    }
    let Some(st) = wczytaj_json_opcjonalnie(plik) else {
        return Ok(Some("Kernel: stan.json nieczytelny".to_owned()));
    };
    let Value::Object(mapa) = st else {
        return Ok(Some("Kernel: stan.json nieczytelny".to_owned()));
    };
    let puste = Value::Null;
    let ostatni = mapa.get("zwiad_ostatni").unwrap_or(&puste);
    let dzien = mapa.get("zwiad_dzien").unwrap_or(&puste);
    if !prawdziwa(ostatni) && !prawdziwa(dzien) {
        return Ok(Some("Kernel: brak zapisanego zwiadu".to_owned()));
    }
    let kiedy = match mapa.get("zwiad_ostatni") {
        Some(v) => match float_json(v) {
            Ok(ts) => match Czas::z_epoch_lokalny(ts) {
                Ok(c) => c.format_minuty(),
                Err(_) => tekst_pythona(dzien),
            },
            Err(_) => tekst_pythona(dzien),
        },
        None => tekst_pythona(dzien),
    };
    let poz = match mapa.get("zwiad_pozycje") {
        Some(Value::Null) | None => "?".to_owned(),
        Some(v) => tekst_pythona(v),
    };
    Ok(Some(format!("Kernel: ostatni zwiad {kiedy}, {poz} pozycji")))
}

/// `agenci_biznesowi(teraz)`: linie o agentach z marką i szkice czekające na zgodę.
pub fn agenci_biznesowi<S: Sciezki>(teraz: Option<&Czas>, sciezki: &S) -> Result<Value, BladRaportu> {
    let teraz = teraz.copied().unwrap_or_else(Czas::now_lokalny);
    let mut szkice = Map::new();
    let mut linie: Vec<String> = Vec::new();
    let stan = sciezki.stan()?;
    let agenci = wczytaj_json_opcjonalnie(&zlacz(&stan, "wiedza-agenci.json"));
    match agenci.as_ref().and_then(Value::as_object) {
        None => linie.push(
            "brak state/wiedza-agenci.json (zasiew wiedzy po buildzie): nie wiem, którzy agenci są biznesowi"
                .to_owned(),
        ),
        Some(agenci_map) => {
            let dane = sciezki.dane()?;
            let stan_instalacji = zlacz(&rodzic_pathlib(&dane), "stan");
            let telefon = wczytaj_json_opcjonalnie(&zlacz(&stan_instalacji, "telefon.json"));
            let przydzialy = telefon
                .as_ref()
                .and_then(Value::as_object)
                .and_then(|m| m.get("profile"))
                .and_then(Value::as_object);
            let mut pary: Vec<(&String, &Value)> = agenci_map.iter().collect();
            pary.sort_by(|a, b| a.0.cmp(b.0));
            for (nazwa, a) in pary {
                let marka = a.as_object().and_then(|m| m.get("marka"));
                let Some(marka) = marka.filter(|v| prawdziwa(v)) else {
                    continue;
                };
                let marka_str = tekst_pythona(marka);
                let skarbiec = sciezki.skarbiec()?;
                let brand_plik = zlacz(&zlacz(&zlacz(&skarbiec, "brands"), marka_str.as_str()), "BRAND.md");
                let brand = if brand_plik.is_file() {
                    "brand kit: jest".to_owned()
                } else {
                    format!("brand kit: brak brands/{marka_str}/BRAND.md")
                };
                let tel = match przydzialy.and_then(|m| m.get(nazwa.as_str())) {
                    Some(v) => format!("telefon: {}", tekst_pythona(v)),
                    None => "telefon: brak przydziału".to_owned(),
                };
                let jarvo = sciezki.jarvo()?;
                let lejek_plik = zlacz(
                    &zlacz(&zlacz(&zlacz(&jarvo, "workspaces"), nazwa.as_str()), "lejek"),
                    "lejek.json",
                );
                let (lejek_opis, szkice_agenta) = lejek(&lejek_plik, &teraz)?;
                if !szkice_agenta.is_empty() {
                    szkice.insert(
                        nazwa.clone(),
                        Value::Array(szkice_agenta.into_iter().map(Value::String).collect()),
                    );
                }
                let rutyny_plik = zlacz(
                    &zlacz(&zlacz(&zlacz(&dane, "profiles"), nazwa.as_str()), "cron"),
                    "jobs.json",
                );
                let rutyny_opis = rutyny(&rutyny_plik)?;
                linie.push(format!(
                    "{nazwa} ({marka_str}): {lejek_opis}; {rutyny_opis}; {tel}; {brand}"
                ));
            }
            if linie.is_empty() {
                linie.push("brak aktywnych agentów z marką".to_owned());
            }
        }
    }
    let kernel_plik = sciezki.kernel_stan()?;
    if let Some(k) = kernel_z_pliku(&kernel_plik)?
        && !k.is_empty()
    {
        linie.push(k);
    }
    let mut wynik = Map::new();
    wynik.insert(
        "linie".to_owned(),
        Value::Array(linie.into_iter().map(Value::String).collect()),
    );
    wynik.insert("szkice".to_owned(), Value::Object(szkice));
    Ok(Value::Object(wynik))
}

fn pusto_map(mapa: &Map<String, Value>) -> Result<bool, BladRaportu> {
    if prawdziwa(pole(mapa, "finished")?) {
        return Ok(false);
    }
    if prawdziwa(pole(mapa, "blocked")?) {
        return Ok(false);
    }
    if prawdziwa(pole(mapa, "in_flight")?) {
        return Ok(false);
    }
    if mapa.get("otwarte_decyzje").is_some_and(prawdziwa) {
        return Ok(false);
    }
    if let Some(kopalnia) = mapa.get("kopalnia") {
        let k_mapa = kopalnia.as_object().ok_or_else(|| {
            BladRaportu::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(kopalnia)),
            ))
        })?;
        if k_mapa.get("wiadomosci_wlasciciela").is_some_and(prawdziwa) {
            return Ok(false);
        }
    }
    Ok(!mapa.get("szkice_do_zgody").is_some_and(prawdziwa))
}

/// `pusto(summary)`: nic do powiedzenia, gdy nie ma kart, decyzji, wiadomości i szkiców.
pub fn pusto(summary: &Value) -> Result<bool, BladRaportu> {
    let mapa = obiekt(summary, "summary")?;
    pusto_map(mapa)
}

fn wczytaj_dane<S: Sciezki + Zaleznosci>(
    fixture: Option<&str>,
    window_s: i64,
    misje: &Path,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladRaportu> {
    if let Some(f) = fixture
        && !f.is_empty()
    {
        let sciezka = system::pathlib(Path::new(f).as_os_str());
        let tekst = przenosne::czytaj_tekst(&sciezka, Kodowanie::Utf8, 10).map_err(BladRaportu::Rdzen)?;
        return parsuj_json(&tekst);
    }
    if let Some(wynik) = sciezki.load_live_nadpisany(window_s) {
        return wynik.map_err(BladRaportu::Zaleznosc);
    }
    load_live(misje, window_s, sciezki, przerwanie)
}

/// `main(argv)`: argparse, odczyt danych, sekcje raportu i linia JSON dla schedulera.
pub fn main<S: Sciezki + Zaleznosci>(
    argv: &[String],
    prog: &str,
    misje: &Path,
    sciezki: &S,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladRaportu> {
    let argumenty = match parsuj_argumenty(argv) {
        Parsowanie::Pomoc => {
            return Ok(WynikMain::Pomoc {
                tekst: tekst_pomocy(prog),
            });
        }
        Parsowanie::Blad(komunikat) => {
            return Ok(WynikMain::Blad {
                tekst: tekst_bledu(prog, komunikat),
            });
        }
        Parsowanie::Uruchom(a) => a,
    };
    let tryb = argumenty.tryb;
    let window_s = if tryb == Tryb::Daily { DAY } else { 7 * DAY };
    let now = match argumenty.now {
        Some(v) if v != 0.0 => v,
        _ => teraz_zegara(),
    };
    let ma_fixture = argumenty.fixture.as_deref().is_some_and(|f| !f.is_empty());
    let data = match wczytaj_dane(argumenty.fixture.as_deref(), window_s, misje, sciezki, przerwanie) {
        Ok(d) => d,
        Err(BladRaportu::Zaleznosc(z)) if z.kategoria() == KategoriaZaleznosci::Przerwanie => {
            return Err(BladRaportu::Zaleznosc(z));
        }
        Err(e) => {
            let tekst = e.to_string();
            let mut context = Map::new();
            context.insert("report_error".to_owned(), Value::String(przyciety(&tekst, 300)));
            let mut root = Map::new();
            root.insert("wakeAgent".to_owned(), Value::Bool(true));
            root.insert("context".to_owned(), Value::Object(context));
            let wyjscie = format!(
                "RAPORT: błąd odczytu tablicy: {tekst}\n{}\n",
                dumps(&Value::Object(root), true, false, None)
            );
            return Ok(WynikMain::Zakonczony { kod: 0, wyjscie });
        }
    };
    let mut summary = match summarize(&data, now, window_s, sciezki)? {
        Value::Object(mapa) => mapa,
        _ => {
            return Err(BladRaportu::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "summarize nie zwróciło słownika",
            )));
        }
    };
    if !ma_fixture {
        let wynik = (|| -> Result<Value, BladZaleznosci> {
            sciezki.briefy_synchronizuj(przerwanie)?;
            sciezki.briefy_otwarte(przerwanie)
        })();
        match wynik {
            Ok(v) => {
                summary.insert("otwarte_decyzje".to_owned(), v);
            }
            Err(z) if z.kategoria() == KategoriaZaleznosci::OSError => {
                summary.insert(
                    "otwarte_decyzje_blad".to_owned(),
                    Value::String(przyciety(&z.komunikat(), 200)),
                );
            }
            Err(z) => return Err(BladRaportu::Zaleznosc(z)),
        }
    }
    let teraz = Czas::z_epoch_lokalny(now).map_err(BladRaportu::Rdzen)?;
    let zadanie = match tryb {
        Tryb::Daily => "jarvo-daily-brief",
        Tryb::Weekly => "jarvo-weekly-review",
    };
    let numer = sciezki
        .briefy_identyfikator(zadanie, &teraz)
        .map_err(BladRaportu::Zaleznosc)?;
    summary.insert("numer".to_owned(), Value::String(numer));
    if tryb == Tryb::Daily && !ma_fixture {
        let wynik = (|| -> Result<Value, BladZaleznosci> {
            let dane = sciezki.liczby_dane_domyslne()?;
            sciezki.kopalnia_zbierz(&dane, &teraz, przerwanie)
        })();
        match wynik {
            Ok(v) => {
                summary.insert("kopalnia".to_owned(), v);
            }
            Err(z)
                if matches!(
                    z.kategoria(),
                    KategoriaZaleznosci::OSError | KategoriaZaleznosci::Sqlite
                ) =>
            {
                let mut blad = Map::new();
                blad.insert("blad".to_owned(), Value::String(przyciety(&z.komunikat(), 200)));
                summary.insert("kopalnia".to_owned(), Value::Object(blad));
            }
            Err(z) => return Err(BladRaportu::Zaleznosc(z)),
        }
    }
    if tryb == Tryb::Weekly && !ma_fixture {
        let tydzien = sciezki
            .briefy_tydzien(&teraz.data, przerwanie)
            .map_err(BladRaportu::Zaleznosc)?;
        summary.insert("briefy_tygodnia".to_owned(), tydzien);
    }
    if tryb == Tryb::Weekly && !ma_fixture {
        let plik_skryptu = sciezki
            .plik_skryptu()
            .unwrap_or_else(|| PathBuf::from("fleet_report.py"));
        let dane = sciezki.liczby_dane_domyslne()?;
        let liczby = sciezki.liczby_policz(&dane, now, 7, przerwanie)?;
        summary.insert("liczby".to_owned(), liczby);
        let dane = sciezki.liczby_dane_domyslne()?;
        let prosty = sciezki.prosty_tydzien(&dane, now, 7, &plik_skryptu, przerwanie)?;
        summary.insert("prosty_polski".to_owned(), prosty);
        let dane = sciezki.liczby_dane_domyslne()?;
        let evals_plik = zlacz(&zlacz(&zlacz(&dane, "jarvo"), "evals"), "historia.jsonl");
        let evals = sciezki.liczby_evals(&evals_plik, przerwanie)?;
        summary.insert("evals".to_owned(), evals);
        let (plik, evals_domyslne) = sciezki.lekcje_domyslne()?;
        let lekcje = sciezki.lekcje_podsumuj(&plik, &evals_domyslne)?;
        summary.insert("lekcje".to_owned(), lekcje);
        let dane = sciezki.liczby_dane_domyslne()?;
        let poczekalnia = sciezki.poczekalnia_podsumuj(&dane)?;
        summary.insert("poczekalnia".to_owned(), poczekalnia);
    }
    if !ma_fixture {
        let sekcja = agenci_biznesowi(Some(&teraz), sciezki)?;
        let sekcja_mapa = obiekt(&sekcja, "agenci_biznesowi")?;
        let linie = pole(sekcja_mapa, "linie")?.clone();
        summary.insert("agenci_biznesowi".to_owned(), linie);
        if let Some(szkice) = sekcja_mapa.get("szkice")
            && prawdziwa(szkice)
        {
            summary.insert("szkice_do_zgody".to_owned(), szkice.clone());
        }
    }
    let puste = pusto_map(&summary)?;
    if tryb == Tryb::Weekly && !ma_fixture && !puste {
        let plik_skryptu = sciezki
            .plik_skryptu()
            .unwrap_or_else(|| PathBuf::from("fleet_report.py"));
        let python = sciezki.python();
        let wynik = sciezki.raport_strona_zapisz(
            &Value::Object(summary.clone()),
            now,
            &plik_skryptu,
            python.as_deref(),
            przerwanie,
        );
        match wynik {
            Ok(v) => {
                summary.insert("strona".to_owned(), v);
            }
            Err(z) if z.kategoria() == KategoriaZaleznosci::OSError => {
                let mut blad = Map::new();
                blad.insert("blad".to_owned(), Value::String(przyciety(&z.komunikat(), 200)));
                summary.insert("strona".to_owned(), Value::Object(blad));
            }
            Err(z) => return Err(BladRaportu::Zaleznosc(z)),
        }
    }
    if tryb == Tryb::Daily && puste {
        let mut root = Map::new();
        root.insert("wakeAgent".to_owned(), Value::Bool(false));
        let mut wyjscie = dumps(&Value::Object(root), true, false, None);
        wyjscie.push('\n');
        return Ok(WynikMain::Zakonczony { kod: 0, wyjscie });
    }
    let window_hours = (window_s as f64 / 3600.0) as i64;
    let mut wyjscie = format!("DANE DO RAPORTU ({}, ostatnie {window_hours} h):\n", tryb.nazwa());
    wyjscie.push_str(&dumps(&Value::Object(summary), false, false, Some(1)));
    wyjscie.push('\n');
    let mut root = Map::new();
    root.insert("wakeAgent".to_owned(), Value::Bool(true));
    wyjscie.push_str(&dumps(&Value::Object(root), true, false, None));
    wyjscie.push('\n');
    Ok(WynikMain::Zakonczony { kod: 0, wyjscie })
}

fn przestepny(rok: i32) -> bool {
    (rok % 4 == 0 && rok % 100 != 0) || rok % 400 == 0
}

fn dni_w_miesiacu(rok: i32, miesiac: u32) -> u32 {
    match miesiac {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => 31,
        4 | 6 | 9 | 11 => 30,
        2 => {
            if przestepny(rok) {
                29
            } else {
                28
            }
        }
        _ => 0,
    }
}

fn dni_z_cywilu(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = (if y >= 0 { y } else { y - 399 }).div_euclid(400);
    let yoe = (y - era * 400) as u64;
    let m = u64::from(miesiac);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + u64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe as i64 - 719_468
}

fn cywil_z_dni(dni: i64) -> (i32, u32, u32) {
    let z = dni + 719_468;
    let era = (if z >= 0 { z } else { z - 146_096 }).div_euclid(146_097);
    let doe = (z - era * 146_097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe as i64 + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = if mp < 10 { mp + 3 } else { mp - 9 };
    let rok = y + i64::from(miesiac <= 2);
    (rok as i32, miesiac as u32, dzien as u32)
}

#[cfg(unix)]
fn lokalny_z_sekund(sek: i64) -> Option<(Data, u32, u32, u32)> {
    let t = sek as libc::time_t;
    // SAFETY: wskaźniki na lokalną strukturę tm i localtime_r są bezpieczne dla lokalnego bufora.
    let (rok, miesiac, dzien, godzina, minuta, sekunda) = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        if libc::localtime_r(&t, &mut tm).is_null() {
            return None;
        }
        (
            tm.tm_year + 1900,
            (tm.tm_mon + 1) as u32,
            tm.tm_mday as u32,
            tm.tm_hour as u32,
            tm.tm_min as u32,
            tm.tm_sec as u32,
        )
    };
    let data = Data::nowy(rok, miesiac, dzien)?;
    Some((data, godzina, minuta, sekunda))
}

#[cfg(windows)]
fn lokalny_z_sekund(sek: i64) -> Option<(Data, u32, u32, u32)> {
    use windows_sys::Win32::Foundation::SYSTEMTIME;
    use windows_sys::Win32::System::Time::{
        DYNAMIC_TIME_ZONE_INFORMATION, GetDynamicTimeZoneInformation, GetTimeZoneInformationForYear,
        SystemTimeToTzSpecificLocalTime, TIME_ZONE_INFORMATION,
    };
    let dni = sek.div_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    if !(1..=9999).contains(&rok) {
        return None;
    }
    let reszta = sek.rem_euclid(86_400);
    let utc = SYSTEMTIME {
        wYear: rok as u16,
        wMonth: miesiac as u16,
        wDayOfWeek: 0,
        wDay: dzien as u16,
        wHour: (reszta / 3600) as u16,
        wMinute: ((reszta % 3600) / 60) as u16,
        wSecond: (reszta % 60) as u16,
        wMilliseconds: 0,
    };
    // SAFETY: zero jest poprawną wartością początkową struktur SYSTEMTIME i stref czasowych.
    let mut lokalny: SYSTEMTIME = unsafe { std::mem::zeroed() };
    // SAFETY: zero jest poprawną wartością początkową struktury strefy czasowej.
    let mut tzi: TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: zero jest poprawną wartością początkową dynamicznej strefy czasowej.
    let mut dtzi: DYNAMIC_TIME_ZONE_INFORMATION = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę dynamicznej strefy czasowej.
    let wynik_dtzi = unsafe { GetDynamicTimeZoneInformation(&mut dtzi) };
    let mut ok = 0;
    if wynik_dtzi != windows_sys::Win32::System::Time::TIME_ZONE_ID_INVALID {
        // SAFETY: dtzi wypełnione przez GetDynamicTimeZoneInformation, tzi jest lokalnym buforem wyniku.
        if unsafe { GetTimeZoneInformationForYear(utc.wYear, &dtzi, &mut tzi) } != 0 {
            // SAFETY: tzi i utc są poprawnymi strukturami, lokalny jest lokalnym buforem wyniku.
            ok = unsafe { SystemTimeToTzSpecificLocalTime(&tzi, &utc, &mut lokalny) };
        }
    }
    if ok == 0 {
        // SAFETY: NULL oznacza bieżącą strefę czasową, utc i lokalny to poprawne struktury.
        ok = unsafe { SystemTimeToTzSpecificLocalTime(std::ptr::null(), &utc, &mut lokalny) };
    }
    if ok == 0 {
        return None;
    }
    let data = Data::nowy(
        i32::from(lokalny.wYear),
        u32::from(lokalny.wMonth),
        u32::from(lokalny.wDay),
    )?;
    Some((
        data,
        u32::from(lokalny.wHour),
        u32::from(lokalny.wMinute),
        u32::from(lokalny.wSecond),
    ))
}

#[cfg(not(any(unix, windows)))]
fn lokalny_z_sekund(sek: i64) -> Option<(Data, u32, u32, u32)> {
    let dni = sek.div_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let data = Data::nowy(rok, miesiac, dzien)?;
    let reszta = sek.rem_euclid(86_400);
    Some((
        data,
        (reszta / 3600) as u32,
        ((reszta % 3600) / 60) as u32,
        (reszta % 60) as u32,
    ))
}

fn parsuj_date_iso(bajty: &[u8]) -> Option<(Data, &[u8])> {
    if bajty.len() >= 10
        && bajty[4] == b'-'
        && bajty[7] == b'-'
        && bajty[..4].iter().all(u8::is_ascii_digit)
        && bajty[5..7].iter().all(u8::is_ascii_digit)
        && bajty[8..10].iter().all(u8::is_ascii_digit)
    {
        let rok = std::str::from_utf8(&bajty[..4]).ok()?.parse().ok()?;
        let miesiac = std::str::from_utf8(&bajty[5..7]).ok()?.parse().ok()?;
        let dzien = std::str::from_utf8(&bajty[8..10]).ok()?.parse().ok()?;
        let data = Data::nowy(rok, miesiac, dzien)?;
        return Some((data, &bajty[10..]));
    }
    if bajty.len() >= 8 && bajty[..8].iter().all(u8::is_ascii_digit) {
        let rok = std::str::from_utf8(&bajty[..4]).ok()?.parse().ok()?;
        let miesiac = std::str::from_utf8(&bajty[4..6]).ok()?.parse().ok()?;
        let dzien = std::str::from_utf8(&bajty[6..8]).ok()?.parse().ok()?;
        let data = Data::nowy(rok, miesiac, dzien)?;
        return Some((data, &bajty[8..]));
    }
    None
}

fn parsuj_cyfry(bajty: &[u8]) -> Option<(u32, usize)> {
    let mut wartosc = 0u32;
    let mut i = 0;
    while i < bajty.len() && bajty[i].is_ascii_digit() {
        wartosc = wartosc.checked_mul(10)?.checked_add(u32::from(bajty[i] - b'0'))?;
        i += 1;
    }
    if i == 0 { None } else { Some((wartosc, i)) }
}

fn parsuj_ulamek(bajty: &[u8]) -> Option<(u32, usize)> {
    if bajty.is_empty() || !matches!(bajty[0], b'.' | b',') {
        return Some((0, 0));
    }
    let mut i = 1;
    let mut cyfry = Vec::new();
    while i < bajty.len() && bajty[i].is_ascii_digit() {
        cyfry.push(bajty[i]);
        i += 1;
    }
    if cyfry.is_empty() {
        return None;
    }
    let mut wartosc = 0u32;
    for c in cyfry.iter().take(6) {
        wartosc = wartosc * 10 + u32::from(*c - b'0');
    }
    let ile = cyfry.len().min(6);
    for _ in ile..6 {
        wartosc *= 10;
    }
    Some((wartosc, i))
}

fn parsuj_strefe(bajty: &[u8]) -> Option<usize> {
    if bajty.is_empty() {
        return Some(0);
    }
    if matches!(bajty[0], b'Z' | b'z') {
        return Some(1);
    }
    if !matches!(bajty[0], b'+' | b'-') {
        return Some(0);
    }
    let reszta = &bajty[1..];
    let (godzina, n1) = parsuj_cyfry(reszta)?;
    if n1 != 2 || godzina > 23 {
        return None;
    }
    let mut i = 1 + n1;
    if i < bajty.len() && bajty[i] == b':' {
        let (m, n) = parsuj_cyfry(&bajty[i + 1..])?;
        if n != 2 || m > 59 {
            return None;
        }
        i += 1 + n;
        if i < bajty.len() && bajty[i] == b':' {
            let (s, n) = parsuj_cyfry(&bajty[i + 1..])?;
            if n != 2 || s > 59 {
                return None;
            }
            i += 1 + n;
        }
    } else if i + 2 <= bajty.len() && bajty[i..i + 2].iter().all(u8::is_ascii_digit) {
        let m: u32 = std::str::from_utf8(&bajty[i..i + 2]).ok()?.parse().ok()?;
        if m > 59 {
            return None;
        }
        i += 2;
        if i + 2 <= bajty.len() && bajty[i..i + 2].iter().all(u8::is_ascii_digit) {
            let s: u32 = std::str::from_utf8(&bajty[i..i + 2]).ok()?.parse().ok()?;
            if s > 59 {
                return None;
            }
            i += 2;
        }
    }
    let (_, n) = parsuj_ulamek(&bajty[i..])?;
    i += n;
    Some(i)
}

fn parsuj_czas_iso(bajty: &[u8]) -> Option<(u32, u32, u32, u32)> {
    let rozszerzony = bajty.len() >= 5 && bajty[2] == b':';
    let (godzina, minuta, mut i) = if rozszerzony {
        let (g, ng) = parsuj_cyfry(&bajty[..2])?;
        let (m, nm) = parsuj_cyfry(&bajty[3..5])?;
        if ng != 2 || nm != 2 {
            return None;
        }
        (g, m, 5)
    } else {
        if bajty.len() < 4 {
            return None;
        }
        let (g, ng) = parsuj_cyfry(&bajty[..2])?;
        let (m, nm) = parsuj_cyfry(&bajty[2..4])?;
        if ng != 2 || nm != 2 {
            return None;
        }
        (g, m, 4)
    };
    if godzina > 23 || minuta > 59 {
        return None;
    }
    let mut sekunda = 0u32;
    let ma_dwukropek = rozszerzony && bajty.get(i) == Some(&b':');
    if ma_dwukropek {
        let (s, n) = parsuj_cyfry(&bajty[i + 1..])?;
        if n != 2 || s > 59 {
            return None;
        }
        sekunda = s;
        i += 1 + n;
    } else if !rozszerzony && i + 2 <= bajty.len() && bajty[i..i + 2].iter().all(u8::is_ascii_digit) {
        let (s, n) = parsuj_cyfry(&bajty[i..])?;
        if n < 2 || s > 59 {
            return None;
        }
        sekunda = s;
        i += 2;
    }
    let (mikrosekunda, n) = parsuj_ulamek(&bajty[i..])?;
    i += n;
    let strefa = parsuj_strefe(&bajty[i..])?;
    if i + strefa != bajty.len() {
        return None;
    }
    Some((godzina, minuta, sekunda, mikrosekunda))
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::fs;
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    struct Atrapa {
        dane: PathBuf,
        jarvo: PathBuf,
        stan: PathBuf,
        skarbiec: PathBuf,
        hermes: String,
        kernel: PathBuf,
        wywolania: RefCell<Vec<String>>,
        jakosc: Value,
        otwarte: Value,
        tydzien: Value,
        identyfikator: String,
        kopalnia: Value,
        policz: Value,
        prosty: Value,
        evals: Value,
        lekcje: Value,
        poczekalnia: Value,
        raport: Value,
        blad: Option<(&'static str, KategoriaZaleznosci, String)>,
        load_live: Option<Value>,
    }

    impl Atrapa {
        fn nowa(katalog: &Path) -> Self {
            Self {
                dane: katalog.join("dane"),
                jarvo: katalog.join("dane").join("jarvo"),
                stan: katalog.join("dane").join("jarvo").join("state"),
                skarbiec: katalog.join("dane").join("jarvo").join("knowledge"),
                hermes: "brak-hermesa".to_owned(),
                kernel: katalog.join("brak-stanu.json"),
                wywolania: RefCell::new(Vec::new()),
                jakosc: json!({}),
                otwarte: json!([]),
                tydzien: json!([]),
                identyfikator: "B-2026-11-15".to_owned(),
                kopalnia: json!({"wiadomosci_wlasciciela": []}),
                policz: json!({}),
                prosty: json!({}),
                evals: json!({}),
                lekcje: json!({}),
                poczekalnia: json!({}),
                raport: json!({"plik": "/tmp/tydzien.html", "link": null}),
                blad: None,
                load_live: None,
            }
        }

        fn zapisz(&self, nazwa: &str) {
            self.wywolania.borrow_mut().push(nazwa.to_owned());
        }

        fn wynik<T>(&self, nazwa: &str, wartosc: T) -> Result<T, BladZaleznosci> {
            self.zapisz(nazwa);
            if let Some((kto, kategoria, komunikat)) = &self.blad
                && *kto == nazwa
            {
                return Err(BladZaleznosci::Rdzen {
                    kategoria: *kategoria,
                    blad: Blad::komunikat(Rodzaj::ZlaWartosc, komunikat.clone()),
                });
            }
            Ok(wartosc)
        }

        fn wynik_rdzen<T>(&self, nazwa: &str, wartosc: T) -> Result<T, Blad> {
            self.zapisz(nazwa);
            if let Some((kto, _, komunikat)) = &self.blad
                && *kto == nazwa
            {
                return Err(Blad::komunikat(Rodzaj::System, komunikat.clone()));
            }
            Ok(wartosc)
        }
    }

    impl Sciezki for Atrapa {
        fn dane(&self) -> Result<PathBuf, Blad> {
            self.wynik_rdzen("dane", self.dane.clone())
        }
        fn jarvo(&self) -> Result<PathBuf, Blad> {
            self.wynik_rdzen("jarvo", self.jarvo.clone())
        }
        fn stan(&self) -> Result<PathBuf, Blad> {
            self.wynik_rdzen("stan", self.stan.clone())
        }
        fn skarbiec(&self) -> Result<PathBuf, Blad> {
            self.wynik_rdzen("skarbiec", self.skarbiec.clone())
        }
        fn hermes(&self) -> Result<OsString, Blad> {
            self.wynik_rdzen("hermes", OsString::from(self.hermes.clone()))
        }
        fn kernel_stan(&self) -> Result<PathBuf, Blad> {
            self.wynik_rdzen("kernel_stan", self.kernel.clone())
        }
    }

    impl Zaleznosci for Atrapa {
        fn liczby_jakosc(&self, _karty: &[Value], _zdarzenia: &Map<String, Value>) -> Result<Value, BladZaleznosci> {
            self.wynik("liczby_jakosc", self.jakosc.clone())
        }
        fn liczby_dane_domyslne(&self) -> Result<PathBuf, BladZaleznosci> {
            self.wynik("liczby_dane_domyslne", self.dane.clone())
        }
        fn liczby_policz(
            &self,
            _dane: &Path,
            _teraz: f64,
            _dni: i64,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("liczby_policz", self.policz.clone())
        }
        fn liczby_evals(
            &self,
            _path: &Path,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("liczby_evals", self.evals.clone())
        }
        fn briefy_synchronizuj(&self, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladZaleznosci> {
            self.wynik("briefy_synchronizuj", ())
        }
        fn briefy_otwarte(&self, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladZaleznosci> {
            self.wynik("briefy_otwarte", self.otwarte.clone())
        }
        fn briefy_identyfikator(&self, _zadanie: &str, _teraz: &Czas) -> Result<String, BladZaleznosci> {
            self.wynik("briefy_identyfikator", self.identyfikator.clone())
        }
        fn briefy_tydzien(
            &self,
            _dzis: &Data,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("briefy_tydzien", self.tydzien.clone())
        }
        fn kopalnia_zbierz(
            &self,
            _dane: &Path,
            _teraz: &Czas,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("kopalnia_zbierz", self.kopalnia.clone())
        }
        fn prosty_tydzien(
            &self,
            _dane: &Path,
            _teraz: f64,
            _dni: i64,
            _plik_skryptu: &Path,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("prosty_tydzien", self.prosty.clone())
        }
        fn lekcje_domyslne(&self) -> Result<(PathBuf, PathBuf), BladZaleznosci> {
            self.wynik(
                "lekcje_domyslne",
                (
                    self.skarbiec.join("fleet").join("lekcje.md"),
                    self.jarvo.join("evals").join("historia.jsonl"),
                ),
            )
        }
        fn lekcje_podsumuj(&self, _plik: &Path, _evals: &Path) -> Result<Value, BladZaleznosci> {
            self.wynik("lekcje_podsumuj", self.lekcje.clone())
        }
        fn poczekalnia_podsumuj(&self, _dane: &Path) -> Result<Value, BladZaleznosci> {
            self.wynik("poczekalnia_podsumuj", self.poczekalnia.clone())
        }
        fn raport_strona_zapisz(
            &self,
            _summary: &Value,
            _teraz: f64,
            _plik_skryptu: &Path,
            _python: Option<&Path>,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Value, BladZaleznosci> {
            self.wynik("raport_strona_zapisz", self.raport.clone())
        }
        fn load_live_nadpisany(&self, _window_s: i64) -> Option<Result<Value, BladZaleznosci>> {
            self.load_live.clone().map(Ok)
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn summarize_granice_kolejnosc_i_brak_klucza() {
        let k = Katalog::nowy();
        let mut atrapa = Atrapa::nowa(k.sciezka());
        atrapa.jakosc = json!({"jarvo-web": {"done": 1}});
        let mut tasks = vec![
            json!({"id": "t1", "title": "A", "status": "done", "assignee": "jarvo-web", "completed_at": 1_800_000_000.0}),
            json!({"id": "t2", "status": "done", "completed_at": 1_799_000_000.0}),
            json!({"id": "t3", "status": "archived", "completed_at": 1_800_000_000.0}),
            json!({"id": "t4", "status": "blocked", "title": "Czeka"}),
            json!({"id": "t5", "status": "review"}),
        ];
        for i in 0..25 {
            tasks.push(json!({"id": format!("x{i}"), "status": "todo"}));
        }
        let index: String = (0..25)
            .map(|i| format!("| M-{i} | misja |\n"))
            .chain(std::iter::once("| Z-1 | inna |\n".to_owned()))
            .collect();
        let data = json!({
            "tasks": tasks,
            "shows": {
                "t1": {"events": [{"kind": "review_requested", "payload": {"implementer": "jarvo-web"}}]},
                "t4": {"events": [
                    {"kind": "blocked", "payload": {"reason": "stare"}},
                    {"kind": "blocked", "payload": {"reason": "nowe"}}
                ]}
            },
            "index": index,
        });
        let wynik = summarize(&data, 1_800_000_000.0, DAY, &atrapa).unwrap();
        assert_eq!(wynik["window_hours"], json!(24));
        assert_eq!(
            wynik["counts"].as_object().unwrap().keys().cloned().collect::<Vec<_>>(),
            vec![
                "done".to_owned(),
                "blocked".to_owned(),
                "review".to_owned(),
                "todo".to_owned()
            ]
        );
        assert_eq!(wynik["finished"][0]["id"], json!("t1"));
        assert_eq!(wynik["finished"].as_array().unwrap().len(), 1);
        assert_eq!(wynik["blocked"][0]["reason"], json!("nowe"));
        assert_eq!(wynik["in_flight"].as_array().unwrap().len(), 26);
        assert_eq!(wynik["quality"], json!({"jarvo-web": {"done": 1}}));
        assert_eq!(wynik["active_missions"].as_array().unwrap().len(), 20);
        assert!(atrapa.wywolania.borrow().iter().any(|w| w == "liczby_jakosc"));

        let blad = summarize(&json!({}), 1.0, DAY, &atrapa).unwrap_err();
        assert!(matches!(
            blad,
            BladRaportu::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            })
        ));
    }

    #[test]
    fn pusto_wartosci_graniczne_i_brak_klucza() {
        let cichy = json!({"finished": [], "blocked": [], "in_flight": [], "kopalnia": {}});
        assert!(pusto(&cichy).unwrap());
        for pole in ["finished", "blocked", "in_flight", "otwarte_decyzje", "szkice_do_zgody"] {
            let mut d = cichy.clone();
            d[pole] = json!([1]);
            assert!(!pusto(&d).unwrap());
        }
        let mut d = cichy.clone();
        d["kopalnia"] = json!({"wiadomosci_wlasciciela": [{"tekst": "x"}]});
        assert!(!pusto(&d).unwrap());
        d["kopalnia"] = json!(null);
        let blad = pusto(&d).unwrap_err();
        assert!(matches!(
            blad,
            BladRaportu::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                ..
            })
        ));
        assert!(matches!(
            pusto(&json!({"blocked": [], "in_flight": []})).unwrap_err(),
            BladRaportu::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ..
            })
        ));
    }

    #[test]
    fn agenci_biznesowi_lejek_rutyny_kernel_i_braki() {
        let k = Katalog::nowy();
        let mut atrapa = Atrapa::nowa(k.sciezka());
        let stan = atrapa.stan.clone();
        fs::create_dir_all(&stan).unwrap();
        let teraz = Czas {
            data: Data::nowy(2026, 11, 15).unwrap(),
            godzina: 7,
            minuta: 50,
            sekunda: 0,
            mikrosekunda: 0,
        };
        let wpisy: Vec<Value> = (0..6)
            .map(|i| {
                json!({
                    "id": format!("L-{i}"),
                    "status": if i < 2 { "nowy" } else { "szkic" },
                    "utworzono": if i == 0 { "2026-11-14T07:50:00" } else { "2026-11-15T06:00:00" }
                })
            })
            .chain(std::iter::once(
                json!({"id": "L-9", "status": "klient", "utworzono": "zła data"}),
            ))
            .collect();
        fs::write(
            stan.join("wiedza-agenci.json"),
            json!({
                "jarvo-x": {"marka": "xmarka"},
                "jarvo": {"title": "bez marki"},
                "jarvo-sklep": {"marka": "sklep"}
            })
            .to_string(),
        )
        .unwrap();
        let lejek_dir = atrapa.jarvo.join("workspaces").join("jarvo-sklep").join("lejek");
        fs::create_dir_all(&lejek_dir).unwrap();
        fs::write(lejek_dir.join("lejek.json"), json!({"wpisy": wpisy}).to_string()).unwrap();
        let rutyny_dir = atrapa.dane.join("profiles").join("jarvo-sklep").join("cron");
        fs::create_dir_all(&rutyny_dir).unwrap();
        fs::write(
            rutyny_dir.join("jobs.json"),
            json!({"jobs": [
                {"id": "sklep-dzien", "state": "paused", "enabled": true},
                {"id": "inna", "enabled": false},
                {"id": "trzecia", "enabled": 0}
            ]})
            .to_string(),
        )
        .unwrap();
        fs::create_dir_all(atrapa.skarbiec.join("brands").join("sklep")).unwrap();
        fs::write(atrapa.skarbiec.join("brands").join("sklep").join("BRAND.md"), "# Sklep").unwrap();
        fs::create_dir_all(k.sciezka().join("stan")).unwrap();
        fs::write(
            k.sciezka().join("stan").join("telefon.json"),
            json!({"profile": {"jarvo-sklep": "fb"}}).to_string(),
        )
        .unwrap();
        atrapa.kernel = k.sciezka().join("kernel").join("stan.json");
        fs::create_dir_all(atrapa.kernel.parent().unwrap()).unwrap();
        fs::write(
            &atrapa.kernel,
            json!({"zwiad_ostatni": "zła", "zwiad_dzien": "2026-11-14", "zwiad_pozycje": 0}).to_string(),
        )
        .unwrap();
        let wynik = agenci_biznesowi(Some(&teraz), &atrapa).unwrap();
        let linie = wynik["linie"].as_array().unwrap();
        assert_eq!(linie.len(), 3);
        assert!(linie[0].as_str().unwrap().starts_with(
            "jarvo-sklep (sklep): lejek 7 (szkic 4, nowy 2, klient 1); nowe 24 h: 5, 7 dni: 6; \
             czeka na zgodę: 4 (L-2, L-3, L-4, L-5); rutyny: wstrzymane 2/3 (sklep-dzien, inna); \
             telefon: fb; brand kit: jest"
        ));
        assert_eq!(
            linie[1],
            json!(
                "jarvo-x (xmarka): lejek: nie założony; rutyny: brak cron/jobs.json; telefon: brak przydziału; brand kit: brak brands/xmarka/BRAND.md"
            )
        );
        assert_eq!(linie[2], json!("Kernel: ostatni zwiad 2026-11-14, 0 pozycji"));
        assert_eq!(wynik["szkice"]["jarvo-sklep"].as_array().unwrap().len(), 4);

        let k2 = Katalog::nowy();
        let braki = Atrapa::nowa(k2.sciezka());
        let wynik = agenci_biznesowi(Some(&teraz), &braki).unwrap();
        assert_eq!(
            wynik["linie"],
            json!(["brak state/wiedza-agenci.json (zasiew wiedzy po buildzie): nie wiem, którzy agenci są biznesowi"])
        );
    }

    #[test]
    fn czas_iso_blad_i_epoch() {
        let c = Czas::z_isoformat("2024-02-29T23:59:59.123456+02:00").unwrap();
        assert_eq!(c.data.iso(), "2024-02-29");
        assert_eq!((c.godzina, c.minuta, c.sekunda, c.mikrosekunda), (23, 59, 59, 123456));
        assert_eq!(Czas::z_isoformat("2026-11-15").unwrap().data.iso(), "2026-11-15");
        assert!(Czas::z_isoformat("2025-02-29").is_none());
        assert!(Czas::z_isoformat("2026-13-01").is_none());
        assert!(Czas::z_isoformat("zła data").is_none());
        assert!(Czas::z_isoformat("2026-11-15T25:00").is_none());
        assert!(Czas::z_epoch_lokalny(f64::NAN).is_err());
        assert!(Czas::z_epoch_lokalny(f64::INFINITY).is_err());
        let epoch = Czas::z_epoch_lokalny(0.0).unwrap();
        assert_eq!(epoch.data.iso().len(), 10);
        assert_eq!(epoch.mikrosekunda, 0);
        assert_eq!(Data::nowy(2024, 2, 29).unwrap().dodaj_dni(1).iso(), "2024-03-01");
    }

    fn blad_json(tekst: &str) -> (String, usize) {
        match parsuj_json(tekst).unwrap_err() {
            BladRaportu::Rdzen(Blad::Json { komunikat, pozycja, .. }) => (komunikat, pozycja),
            inne => panic!("oczekiwano błędu JSON, a jest {inne:?}"),
        }
    }

    #[test]
    fn parsuj_json_bom_bledy_i_wczytaj_opcjonalnie() {
        assert_eq!(
            blad_json("\u{feff}{}"),
            ("Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(), 0)
        );
        assert_eq!(
            blad_json("{zle"),
            ("Expecting property name enclosed in double quotes".to_owned(), 1)
        );
        assert_eq!(blad_json("nie json"), ("Expecting value".to_owned(), 0));
        assert_eq!(blad_json(""), ("Expecting value".to_owned(), 0));
        assert_eq!(blad_json("   "), ("Expecting value".to_owned(), 3));
        assert_eq!(blad_json("\"abc"), ("Unterminated string starting at".to_owned(), 0));
        assert_eq!(blad_json("\"a\\q\""), ("Invalid \\escape".to_owned(), 2));
        assert_eq!(blad_json("\"a\\u12\""), ("Invalid \\uXXXX escape".to_owned(), 3));
        assert_eq!(blad_json("\"a\nb\""), ("Invalid control character at".to_owned(), 2));
        assert_eq!(blad_json("-\n"), ("Expecting value".to_owned(), 0));
        assert_eq!(blad_json("tru\n"), ("Expecting value".to_owned(), 0));
        assert_eq!(blad_json("1e\n"), ("Extra data".to_owned(), 1));
        assert_eq!(blad_json("[-\n]"), ("Expecting value".to_owned(), 1));
        assert_eq!(
            blad_json("{\"a\":1,}"),
            ("Illegal trailing comma before end of object".to_owned(), 6)
        );
        assert_eq!(
            blad_json("[1,]"),
            ("Illegal trailing comma before end of array".to_owned(), 2)
        );
        assert_eq!(blad_json("{\"a\":1} x"), ("Extra data".to_owned(), 8));
        assert_eq!(blad_json("{\"a\":1"), ("Expecting ',' delimiter".to_owned(), 6));
        assert_eq!(
            blad_json("{\"a\":1,"),
            ("Expecting property name enclosed in double quotes".to_owned(), 7)
        );
        assert_eq!(blad_json("{\"a\""), ("Expecting ':' delimiter".to_owned(), 4));
        assert_eq!(blad_json("{\"a\":"), ("Expecting value".to_owned(), 5));
        assert_eq!(blad_json("["), ("Expecting value".to_owned(), 1));
        assert_eq!(blad_json("[1"), ("Expecting ',' delimiter".to_owned(), 2));
        assert_eq!(blad_json("[1,"), ("Expecting value".to_owned(), 3));
        assert_eq!(blad_json("tru"), ("Expecting value".to_owned(), 0));
        assert_eq!(blad_json("01"), ("Extra data".to_owned(), 1));
        assert_eq!(blad_json("1."), ("Extra data".to_owned(), 1));
        assert_eq!(blad_json("[01]"), ("Expecting ',' delimiter".to_owned(), 2));
        assert_eq!(blad_json("[1.]"), ("Expecting ',' delimiter".to_owned(), 2));
        assert_eq!(blad_json("-"), ("Expecting value".to_owned(), 0));
        let k = Katalog::nowy();
        let plik = k.sciezka().join("dane.json");
        fs::write(&plik, "{zle").unwrap();
        assert!(wczytaj_json_opcjonalnie(&plik).is_none());
        fs::write(&plik, "null").unwrap();
        assert!(wczytaj_json_opcjonalnie(&plik).is_none());
        fs::write(&plik, "[1, 2]").unwrap();
        assert_eq!(wczytaj_json_opcjonalnie(&plik), Some(json!([1, 2])));
    }

    #[cfg(unix)]
    #[test]
    fn load_live_proces_przerwanie_i_bledy() {
        use std::os::unix::fs::PermissionsExt;

        let k = Katalog::nowy();
        let mut atrapa = Atrapa::nowa(k.sciezka());
        atrapa.hermes = "jarvo-nie-ma-programu-xyz".to_owned();
        let mut p = bez_przerwania();
        let blad = load_live(k.sciezka(), DAY, &atrapa, &mut p).unwrap_err();
        assert!(matches!(blad, BladRaportu::Rdzen(Blad::System { .. })));

        let skrypt = k.sciezka().join("hermes.sh");
        fs::write(&skrypt, "#!/bin/sh\nsleep 5\n").unwrap();
        let mut uprawnienia = fs::metadata(&skrypt).unwrap().permissions();
        uprawnienia.set_mode(0o755);
        fs::set_permissions(&skrypt, uprawnienia).unwrap();
        atrapa.hermes = skrypt.to_string_lossy().into_owned();
        let mut wolania = 0;
        let mut przerwanie = || {
            wolania += 1;
            if wolania >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"))
            } else {
                Ok(())
            }
        };
        let start = std::time::Instant::now();
        let blad = load_live(k.sciezka(), DAY, &atrapa, &mut przerwanie).unwrap_err();
        assert!(matches!(blad, BladRaportu::Rdzen(Blad::System { .. })));
        assert!(start.elapsed() < Duration::from_secs(2));

        let skrypt_json = k.sciezka().join("hermes-json.sh");
        fs::write(
            &skrypt_json,
            "#!/bin/sh\nif [ \"$1\" = kanban ] && [ \"$2\" = list ]; then printf '%s' '[{\"id\":\"t1\",\"status\":\"done\",\"completed_at\":1},{\"id\":\"t2\",\"status\":\"running\"}]'; else printf '%s' '{\"events\":[{\"kind\":\"blocked\"}]}'; fi\n",
        )
        .unwrap();
        let mut uprawnienia = fs::metadata(&skrypt_json).unwrap().permissions();
        uprawnienia.set_mode(0o755);
        fs::set_permissions(&skrypt_json, uprawnienia).unwrap();
        atrapa.hermes = skrypt_json.to_string_lossy().into_owned();
        fs::write(k.sciezka().join("INDEX.md"), "| M-1 | x |\n").unwrap();
        let mut p = bez_przerwania();
        let wynik = load_live(k.sciezka(), 10_000_000_000, &atrapa, &mut p).unwrap();
        assert_eq!(wynik["tasks"].as_array().unwrap().len(), 2);
        assert!(wynik["shows"]["t1"]["events"].is_array());
        assert_eq!(wynik["index"], json!("| M-1 | x |\n"));
    }

    #[test]
    fn main_cli_pomoc_bledy_fixture_i_tydzien() {
        let k = Katalog::nowy();
        let atrapa = Atrapa::nowa(k.sciezka());
        let mut p = bez_przerwania();
        let pomoc = main(&["--help".to_owned()], "fleet_report.py", k.sciezka(), &atrapa, &mut p).unwrap();
        let WynikMain::Pomoc { tekst } = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with(
            "usage: fleet_report.py [-h] [--mode {daily,weekly}] [--fixture FIXTURE]\n                       [--now NOW]\n\n"
        ));
        assert!(tekst.contains("--fixture FIXTURE") && !tekst.contains("Zbiera dane"));
        let blad = main(
            &["--mode".to_owned(), "zly".to_owned()],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        let WynikMain::Blad { tekst } = blad else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("invalid choice: 'zly' (choose from 'daily', 'weekly')"));
        let blad = main(
            &["--now".to_owned(), "x".to_owned()],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        assert!(matches!(blad, WynikMain::Blad { tekst } if tekst.contains("invalid float value: 'x'")));

        let fixture = k.sciezka().join("fixture.json");
        fs::write(&fixture, json!({"tasks": [], "shows": {}, "index": ""}).to_string()).unwrap();
        let f = fixture.to_string_lossy().into_owned();
        let wynik = main(
            &[
                "--mode".to_owned(),
                "daily".to_owned(),
                "--fixture".to_owned(),
                f.clone(),
                "--now".to_owned(),
                "1800000000".to_owned(),
            ],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        assert_eq!(
            wynik,
            WynikMain::Zakonczony {
                kod: 0,
                wyjscie: "{\"wakeAgent\": false}\n".to_owned()
            }
        );
        let wynik = main(
            &[
                "--mode".to_owned(),
                "weekly".to_owned(),
                "--fixture".to_owned(),
                f.clone(),
                "--now".to_owned(),
                "1800000000".to_owned(),
            ],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        let WynikMain::Zakonczony { kod, wyjscie } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(kod, 0);
        assert!(wyjscie.starts_with("DANE DO RAPORTU (weekly, ostatnie 168 h):\n"));
        assert!(wyjscie.ends_with("{\"wakeAgent\": true}\n"));
        assert!(wyjscie.contains("\"numer\": \"B-2026-11-15\""));

        fs::write(&fixture, "{zle").unwrap();
        let wynik = main(
            &["--fixture".to_owned(), f.clone()],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        let WynikMain::Zakonczony { wyjscie, .. } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert_eq!(
            wyjscie,
            "RAPORT: błąd odczytu tablicy: Expecting property name enclosed in double quotes: line 1 column 2 (char 1)\n\
             {\"wakeAgent\": true, \"context\": {\"report_error\": \"Expecting property name enclosed in double quotes: line 1 column 2 (char 1)\"}}\n"
        );
        let blad = main(&["--=x".to_owned()], "fleet_report.py", k.sciezka(), &atrapa, &mut p).unwrap();
        let WynikMain::Blad { tekst } = blad else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("ambiguous option: --=x could match --help, --mode, --fixture, --now"));
        let wynik = main(
            &[
                "--m".to_owned(),
                "weekly".to_owned(),
                "--f".to_owned(),
                f.clone(),
                "--n".to_owned(),
                "1800000000".to_owned(),
            ],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Zakonczony { kod: 0, .. }));
    }

    #[test]
    fn main_lapie_oserror_i_przepuszcza_inne_bledy() {
        let k = Katalog::nowy();
        let mut atrapa = Atrapa::nowa(k.sciezka());
        atrapa.load_live = Some(json!({"tasks": [{"id": "t1", "status": "running"}], "shows": {}, "index": ""}));
        atrapa.blad = Some(("kopalnia_zbierz", KategoriaZaleznosci::OSError, "dysk pełny".to_owned()));
        let mut p = bez_przerwania();
        let wynik = main(
            &[
                "--mode".to_owned(),
                "daily".to_owned(),
                "--now".to_owned(),
                "1800000000".to_owned(),
            ],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap();
        let WynikMain::Zakonczony { wyjscie, .. } = wynik else {
            panic!("oczekiwano wyniku");
        };
        assert!(wyjscie.contains("\"kopalnia\": {\n  \"blad\": \"dysk pełny\"\n }"));
        assert!(wyjscie.ends_with("{\"wakeAgent\": true}\n"));

        atrapa.blad = Some(("kopalnia_zbierz", KategoriaZaleznosci::Inne, "zły typ".to_owned()));
        let blad = main(
            &[
                "--mode".to_owned(),
                "daily".to_owned(),
                "--now".to_owned(),
                "1800000000".to_owned(),
            ],
            "fleet_report.py",
            k.sciezka(),
            &atrapa,
            &mut p,
        )
        .unwrap_err();
        assert!(matches!(blad, BladRaportu::Zaleznosc(_)));
    }
}
