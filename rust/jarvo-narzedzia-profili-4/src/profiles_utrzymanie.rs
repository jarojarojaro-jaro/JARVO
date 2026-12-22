//! Utrzymanie aplikacji po wydaniu: stan (SDK, terminy, wersja w sklepie, opinie), kalendarz terminów sklepów,
//! poprawka przez EAS Update (A2) i plan podniesienia Expo SDK (`profiles/jarvo-mobile/scripts/utrzymanie.py`).
//!
//! Logika bez Pythona. Zależności z `mobile_lib`, `wydanie`, `aplikacja` i `audyt_mobilny` przychodzą przez trait
//! `Zaleznosci`; wiązanie PyO3 woła prawdziwe moduły sąsiadów leniwie. Pliki, JSON i procesy idą przez `fundament`
//! i `przenosne`.

use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz, zlacz_wiele};
use jarvo_fundament::sprawdz_przerwanie;
use jarvo_fundament::system;

/// Google: od 31.08.2026 nowe aplikacje i aktualizacje celują w API 36.
pub const TARGET_SDK_2026: i64 = 36;
/// Apple: od 28.04.2026 wysyłka tylko z Xcode 26.
pub const XCODE_2026: i64 = 26;
/// Ogólniki, których nie przyjmuje bramka opisu aktualizacji.
pub const WZOR_OGOLNIKI: &str = r"^(poprawki|fix(es)?|bug ?fix(es)?|drobne zmiany|update|aktualizacja|ulepszenia)\.?$";
/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub const OPIS_CLI: &str = r#"Utrzymanie aplikacji po wydaniu: stan (SDK, terminy, wersja w sklepie, opinie), kalendarz terminów sklepów,
poprawka przez EAS Update (A2) i plan podniesienia Expo SDK.

    utrzymanie.py stan <app> [--bez-sieci]                     # out/utrzymanie/STAN.md
    utrzymanie.py kalendarz <app> [--lata 2]                   # out/utrzymanie/KALENDARZ.md + terminy.ics
    utrzymanie.py aktualizacja <app> --wiadomosc "…" --zgoda "…" [--kanal production]    # A2: poprawka bez recenzji
    utrzymanie.py sdk <app>                                    # out/utrzymanie/SDK.md: plan podniesienia wersji

`aktualizacja` publikuje przez EAS Update tylko poprawkę JS do buildu, który już jest w sklepie (Apple 2.5.2, Google:
nadużycia urządzeń): odcisk kodu natywnego (`expo-updates runtimeversion:resolve`) musi być równy runtime ostatniego
buildu sklepowego z `out/wydanie/buildy.json`, inaczej aktualizacja nie trafiłaby do nikogo albo udawała nową funkcję;
wtedy nowa wersja przez `wydanie`. Do tego `aplikacja.py sprawdz` bez błędów, zero JARVO-TODO, konkretny opis zmiany
i dosłowne słowa polecenia właściciela (`out/wydanie/zgody.json`); Hermes zatwierdza je bez pytania (approvals).

Terminy w kalendarzu: docelowe API Google (31 sierpnia każdego roku), wymagany Xcode u Apple (kwiecień), strony
pamięci 16 KB (1.02.2027), wsparcie Expo SDK (około 3 wersje rocznie), przegląd polityki prywatności. Lata bez
ogłoszenia mają dopisek „(prognoza)”. Kod: 0 = OK, 1 = bramka albo błąd, 2 = złe wejście, 3 = brak tokenu.
"#;

static OGOLNIKI: LazyLock<Regex> = LazyLock::new(|| {
    RegexBuilder::new(WZOR_OGOLNIKI)
        .case_insensitive(true)
        .build()
        .expect("poprawny wzór")
});
static SDK_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^sdk-\d+$").expect("poprawny wzór"));

/// Data kalendarzowa.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, PartialOrd, Ord)]
pub struct Data {
    pub rok: i32,
    pub miesiac: u32,
    pub dzien: u32,
}

impl Data {
    pub fn iso(&self) -> String {
        format!("{:04}-{:02}-{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn yyyymmdd(&self) -> String {
        format!("{:04}{:02}{:02}", self.rok, self.miesiac, self.dzien)
    }

    fn dodaj_dni(&self, dni: i64) -> Data {
        data_z_dni(dni_cywilne(self.rok, self.miesiac, self.dzien) + dni)
    }
}

fn dni_cywilne(rok: i32, miesiac: u32, dzien: u32) -> i64 {
    let y = i64::from(rok) - i64::from(miesiac <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = y - era * 400;
    let mp = i64::from(miesiac) + if miesiac > 2 { -3 } else { 9 };
    let doy = (153 * mp + 2) / 5 + i64::from(dzien) - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    era * 146_097 + doe - 719_468
}

fn data_z_dni(dni: i64) -> Data {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1_460 + doe / 36_524 - doe / 146_096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = mp + if mp < 10 { 3 } else { -9 };
    let rok = y + i64::from(miesiac <= 2);
    Data {
        rok: rok as i32,
        miesiac: miesiac as u32,
        dzien: dzien as u32,
    }
}

fn teraz_utc() -> String {
    let sekundy = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs());
    let dni = i64::try_from(sekundy / 86_400).unwrap_or(0);
    let reszta = sekundy % 86_400;
    let data = data_z_dni(dni);
    format!(
        "{}T{:02}{:02}{:02}Z",
        data.yyyymmdd(),
        reszta / 3600,
        (reszta % 3600) / 60,
        reszta % 60
    )
}

/// Termin w kalendarzu sklepów.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Termin {
    pub data: Data,
    pub sklep: String,
    pub co: String,
    pub zrobic: String,
}

impl Termin {
    fn nowy(data: Data, sklep: &str, co: String, zrobic: &str) -> Self {
        Termin {
            data,
            sklep: sklep.to_owned(),
            co,
            zrobic: zrobic.to_owned(),
        }
    }

    fn do_wartosci(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("data".to_owned(), Value::String(self.data.iso()));
        mapa.insert("sklep".to_owned(), Value::String(self.sklep.clone()));
        mapa.insert("co".to_owned(), Value::String(self.co.clone()));
        mapa.insert("zrobic".to_owned(), Value::String(self.zrobic.clone()));
        Value::Object(mapa)
    }
}

/// Wynik polecenia (odpowiednik `subprocess.CompletedProcess`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WynikProcesu {
    pub returncode: i32,
    pub stdout: String,
    pub stderr: String,
}

/// Wynik `main`: zwykłe wyjście z kodem albo argparse (`SystemExit(0)` / `SystemExit(2)`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikCli {
    Kod { kod: i32, wyjscie: String, bledy: String },
    SystemExitKod { kod: i32, wyjscie: String, bledy: String },
}

/// Błąd modułu utrzymania: wyjątki sąsiadów, błąd rdzenia, przekroczenie czasu albo zapamiętany wyjątek Pythona.
#[derive(Debug)]
pub enum BladUtrzymania {
    /// `wydanie.Blad` (komunikat po polsku).
    WydanieBlad(String),
    /// `wydanie.BrakKonta`.
    BrakKonta(String),
    /// `aplikacja.Blad`.
    AplikacjaBlad(String),
    /// `ConnectionError`.
    Polaczenie(String),
    /// `mobile_lib.Blokada`.
    Blokada(String),
    /// `subprocess.TimeoutExpired`.
    Timeout { cmd: Vec<String>, timeout: Value },
    /// `OSError` z zależności Python.
    Os(String),
    /// `ValueError` z zależności Python.
    Wartosc(String),
    /// Błąd wspólnego rdzenia.
    Rdzen(Blad),
    /// Wyjątek Pythona zapamiętany w wiązaniu (przekazywany bez zmian).
    Python,
}

impl From<Blad> for BladUtrzymania {
    fn from(blad: Blad) -> Self {
        BladUtrzymania::Rdzen(blad)
    }
}

impl fmt::Display for BladUtrzymania {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            BladUtrzymania::WydanieBlad(t)
            | BladUtrzymania::BrakKonta(t)
            | BladUtrzymania::AplikacjaBlad(t)
            | BladUtrzymania::Polaczenie(t)
            | BladUtrzymania::Blokada(t)
            | BladUtrzymania::Os(t)
            | BladUtrzymania::Wartosc(t) => f.write_str(t),
            BladUtrzymania::Timeout { cmd, timeout } => {
                let lista: Vec<String> = cmd.iter().map(|s| system::repr_napisu(s)).collect();
                write!(
                    f,
                    "Command '[{}]' timed out after {} seconds",
                    lista.join(", "),
                    tekst_pythona(timeout)
                )
            }
            BladUtrzymania::Rdzen(b) => write!(f, "{b}"),
            BladUtrzymania::Python => f.write_str("błąd wywołania Pythona"),
        }
    }
}

impl std::error::Error for BladUtrzymania {}

/// Zależności zewnętrzne modułu: sąsiedzi z umowy i funkcje modułu podmieniane w testach.
pub trait Zaleznosci {
    fn app(&mut self, kat: &Path) -> Result<Value, BladUtrzymania>;
    fn czytaj_json(&mut self, p: &Path) -> Result<Value, BladUtrzymania>;
    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, BladUtrzymania>;
    fn dzis(&mut self) -> Result<Data, BladUtrzymania>;
    fn wyd(&mut self, kat: &Path) -> Result<PathBuf, BladUtrzymania>;
    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, BladUtrzymania>;
    fn ios_lookup(&mut self, klucz: &str) -> Result<Vec<Value>, BladUtrzymania>;
    fn ios_opinie(&mut self, app_id: &str, ile: i64) -> Result<Value, BladUtrzymania>;
    fn sprawdz_aplikacje(&mut self, kat: &Path, siec: bool) -> Result<Value, BladUtrzymania>;
    fn jarvo_todo(&mut self, kat: &Path) -> Result<Vec<String>, BladUtrzymania>;
    fn zapisz_zgode(&mut self, kat: &Path, krok: &str, zgoda: &str, szczegoly: &Value)
    -> Result<Value, BladUtrzymania>;
    fn eas(&mut self, args: &[String], kat: &Path, timeout: i64) -> Result<WynikProcesu, BladUtrzymania>;
    fn grupa_z_update(&mut self, wyjscie: &str) -> Result<String, BladUtrzymania>;
    fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladUtrzymania>;

    /// `sdk_z_npm` modułu; wiązanie może oddać podmienioną funkcję publiczną.
    fn sdk_z_npm(&mut self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladUtrzymania>;

    /// `runtime` modułu; wiązanie może oddać podmienioną funkcję publiczną.
    fn runtime(
        &mut self,
        kat: &Path,
        platforma: &str,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<Value>, BladUtrzymania>;
}

fn sprawdz_sygnal(przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladUtrzymania> {
    sprawdz_przerwanie(przerwanie).map_err(BladUtrzymania::Rdzen)
}

fn czy_przerwanie(blad: &BladUtrzymania) -> bool {
    matches!(
        blad,
        BladUtrzymania::Rdzen(Blad::System { zrodlo, .. }) if zrodlo.kind() == io::ErrorKind::Interrupted
    )
}

fn jest_wartosc(blad: &BladUtrzymania) -> bool {
    matches!(
        blad,
        BladUtrzymania::Wartosc(_)
            | BladUtrzymania::Rdzen(Blad::Json { .. })
            | BladUtrzymania::Rdzen(Blad::Utf8 { .. })
            | BladUtrzymania::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            })
    )
}

fn jest_oserror(blad: &BladUtrzymania) -> bool {
    match blad {
        BladUtrzymania::Polaczenie(_) | BladUtrzymania::Os(_) => true,
        BladUtrzymania::Rdzen(Blad::System { zrodlo, .. }) => zrodlo.kind() != io::ErrorKind::Interrupted,
        BladUtrzymania::Rdzen(Blad::Komunikat {
            rodzaj: Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety,
            ..
        }) => true,
        _ => false,
    }
}

fn mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, BladUtrzymania> {
    v.as_object().ok_or_else(|| {
        BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(v)),
        ))
    })
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladUtrzymania> {
    Ok(mapa(v, "get")?.get(klucz))
}

fn wymagany<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladUtrzymania> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| BladUtrzymania::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        inne => Err(BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn tekst_fstring(v: Option<&Value>) -> String {
    match v {
        Some(x) => tekst_pythona(x),
        None => "None".to_owned(),
    }
}

fn tekst_prawdziwy(v: &Value, domyslny: &str) -> String {
    if prawdziwa(v) {
        tekst_pythona(v)
    } else {
        domyslny.to_owned()
    }
}

fn koncowka(s: &str, n: usize) -> String {
    let dlugosc = s.chars().count();
    s.chars().skip(dlugosc.saturating_sub(n)).collect()
}

fn int_z_value(v: &Value) -> Result<i64, BladUtrzymania> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64))
            .ok_or_else(|| {
                BladUtrzymania::Rdzen(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "cannot convert float infinity to integer",
                ))
            }),
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ))
        }),
        inne => Err(BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        ))),
    }
}

fn max_z_listy(v: &Value) -> Result<Option<i64>, BladUtrzymania> {
    let lista = match v {
        Value::Array(a) => a,
        Value::String(s) => {
            let mut max: Option<i64> = None;
            for c in s.chars() {
                let n = int_z_value(&Value::String(c.to_string()))?;
                max = Some(max.map_or(n, |m| m.max(n)));
            }
            return Ok(max);
        }
        inne => {
            return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    };
    let mut max: Option<i64> = None;
    for x in lista {
        let n = int_z_value(x)?;
        max = Some(max.map_or(n, |m| m.max(n)));
    }
    Ok(max)
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let mut poczatek_wiersza = 0usize;
    for (i, znak) in tekst.chars().enumerate() {
        if i + 1 == wiersz {
            break;
        }
        if znak == '\n' {
            poczatek_wiersza = i + 1;
        }
    }
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), BladUtrzymania> {
    #[cfg(unix)]
    let tryb = {
        use std::os::unix::fs::PermissionsExt;
        std::fs::metadata(p).ok().map(|m| m.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let tryb: Option<u32> = None;
    przenosne::zapisz_tekst(p, tekst, tryb).map_err(BladUtrzymania::Rdzen)
}

fn uruchom_argv(
    argv: &[String],
    cwd: Option<&Path>,
    env_dodatkowe: Option<&[(&str, &str)]>,
    timeout: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, BladUtrzymania> {
    let Some((program, reszta)) = argv.split_first() else {
        return Err(BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list index out of range",
        )));
    };
    let mut cmd = Command::new(program);
    cmd.args(reszta);
    if let Some(cwd) = cwd {
        cmd.current_dir(cwd);
    }
    if let Some(env) = env_dodatkowe {
        for (k, v) in env {
            cmd.env(*k, *v);
        }
    }
    let limit = Duration::from_secs(u64::try_from(timeout.max(0)).unwrap_or(0));
    let wynik = {
        let mut przerwanie_ok =
            || -> Result<(), BladUtrzymania> { przerwanie().map_err(|e| BladUtrzymania::Rdzen(Blad::bez_sciezki(e))) };
        proces::wynik::<BladUtrzymania>(&mut cmd, limit, false, None, &mut przerwanie_ok, &mut proces::spij)
    };
    match wynik {
        Err(e) => Err(e),
        Ok(Err(e)) => Err(BladUtrzymania::Rdzen(Blad::systemu(e, Path::new(program)))),
        Ok(Ok(None)) => Err(BladUtrzymania::Timeout {
            cmd: argv.to_vec(),
            timeout: Value::Number(timeout.into()),
        }),
        Ok(Ok(Some(out))) => Ok(WynikProcesu {
            returncode: proces::kod(out.status),
            stdout: proces::tekst(&out.stdout),
            stderr: proces::tekst(&out.stderr),
        }),
    }
}

fn tagi_z_npm(stdout: &str) -> Result<Value, BladUtrzymania> {
    let tagi = parsuj_json(stdout)?;
    let mapa = mapa(&tagi, "items")?;
    let mut sdk: Vec<(i64, String)> = Vec::new();
    for (k, v) in mapa {
        if SDK_TAG.is_match(k) {
            let numer = parsuj::<i64>(&k[4..]).ok_or_else(|| {
                BladUtrzymania::Rdzen(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!(
                        "invalid literal for int() with base 10: {}",
                        system::repr_napisu(&k[4..])
                    ),
                ))
            })?;
            let wartosc = match v {
                Value::String(s) => s.clone(),
                inne => tekst_pythona(inne),
            };
            sdk.push((numer, wartosc));
        }
    }
    sdk.sort();
    let mut wynik = Map::new();
    wynik.insert("latest".to_owned(), mapa.get("latest").cloned().unwrap_or(Value::Null));
    wynik.insert("next".to_owned(), mapa.get("next").cloned().unwrap_or(Value::Null));
    wynik.insert(
        "sdk".to_owned(),
        Value::Array(sdk.into_iter().map(|(n, _)| Value::Number(n.into())).collect()),
    );
    Ok(Value::Object(wynik))
}

fn runtime_z_wyjscia(stdout: &str) -> Result<Option<Value>, BladUtrzymania> {
    let start = match stdout.find('{') {
        Some(i) => i,
        None => stdout.char_indices().last().map_or(0, |(i, _)| i),
    };
    let tekst = &stdout[start..];
    let dane = match parsuj_json(tekst) {
        Ok(v) => v,
        Err(_) => return Ok(None),
    };
    let mapa = mapa(&dane, "get")?;
    Ok(Some(mapa.get("runtimeVersion").cloned().unwrap_or(Value::Null)))
}

/// `npm view expo dist-tags --json`: tagi i lista SDK.
pub fn sdk_z_npm(
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let argv = z.polecenie(&[
        "npm".to_owned(),
        "view".to_owned(),
        "expo".to_owned(),
        "dist-tags".to_owned(),
        "--json".to_owned(),
    ])?;
    let r = uruchom_argv(&argv, None, None, 60, przerwanie)?;
    if r.returncode != 0 {
        return Err(BladUtrzymania::Polaczenie(format!(
            "npm view expo: {}",
            koncowka(system::py_strip(&r.stderr), 300)
        )));
    }
    tagi_z_npm(&r.stdout)
}

/// `npx expo-updates runtimeversion:resolve --platform <platforma>`: odcisk kodu natywnego albo None.
pub fn runtime(
    kat: &Path,
    platforma: &str,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Value>, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let argv = z.polecenie(&[
        "npx".to_owned(),
        "expo-updates".to_owned(),
        "runtimeversion:resolve".to_owned(),
        "--platform".to_owned(),
        platforma.to_owned(),
    ])?;
    let r = uruchom_argv(&argv, Some(kat), Some(&[("CI", "1")]), 300, przerwanie)?;
    if r.returncode != 0 {
        return Ok(None);
    }
    runtime_z_wyjscia(&r.stdout)
}

/// Terminy sklepów od `dzis` na `lata` lat naprzód.
pub fn terminy(dzis: Data, lata: i64, sdk_aplikacji: Option<i64>, sdk_najnowszy: Option<i64>) -> Vec<Termin> {
    let mut t = Vec::new();
    let koniec = i64::from(dzis.rok) + lata + 1;
    let mut rok = i64::from(dzis.rok);
    while rok < koniec {
        let api = TARGET_SDK_2026 + (rok - 2026);
        let prog = if rok <= 2026 {
            ""
        } else {
            " (prognoza: co rok o jedno API wyżej)"
        };
        let r = rok as i32;
        t.push(Termin::nowy(
            Data {
                rok: r,
                miesiac: 8,
                dzien: 31,
            },
            "Google Play",
            format!("nowe aplikacje i aktualizacje muszą celować w API {api}{prog}"),
            "aktualny Expo SDK (targetSdk rośnie z React Native), nowy build przed terminem",
        ));
        t.push(Termin::nowy(
            Data {
                rok: r,
                miesiac: 11,
                dzien: 1,
            },
            "Google Play",
            format!("koniec przedłużenia (o które trzeba poprosić w Play Console) dla API {api}{prog}"),
            "po tej dacie aktualizacja z niższym targetSdk nie przejdzie",
        ));
        let xcode = XCODE_2026 + (rok - 2026);
        let xcode_prog = if rok <= 2026 {
            ""
        } else {
            " (prognoza: co rok nowy Xcode w kwietniu)"
        };
        t.push(Termin::nowy(
            Data {
                rok: r,
                miesiac: 4,
                dzien: 28,
            },
            "App Store",
            format!("wysyłka tylko z Xcode {xcode}{xcode_prog}"),
            "EAS buduje na aktualnym obrazie; sprawdź, że SDK go wspiera",
        ));
        t.push(Termin::nowy(
            Data {
                rok: r,
                miesiac: 9,
                dzien: 1,
            },
            "właściciel",
            "przegląd polityki prywatności i formularzy prywatności (etykieta Apple, Data safety)".to_owned(),
            "porównaj z bibliotekami aplikacji (`sklep_check.py`, punkt 17)",
        ));
        rok += 1;
    }
    t.push(Termin::nowy(
        Data {
            rok: 2027,
            miesiac: 2,
            dzien: 1,
        },
        "Google Play",
        "bez wyrównania bibliotek natywnych do 16 KB żadna aktualizacja nie wyjdzie".to_owned(),
        "punkt 7 listy kontrolnej na AAB",
    ));
    if let (Some(aplikacji), Some(najnowszy)) = (sdk_aplikacji, sdk_najnowszy)
        && aplikacji != 0
        && najnowszy != 0
        && najnowszy - aplikacji >= 2
    {
        t.push(Termin::nowy(
            dzis.dodaj_dni(30),
            "Expo",
            format!(
                "aplikacja na SDK {aplikacji}, najnowszy {najnowszy}: wsparcie poprawek dla starszych wersji wygasa"
            ),
            "`utrzymanie.py sdk` i podniesienie w osobnej gałęzi",
        ));
    }
    t.retain(|x| x.data >= dzis);
    t.sort_by_key(|x| x.data);
    t
}

/// Kalendarz iCalendar z terminami sklepów.
pub fn ics(t: &[Termin], nazwa: &str) -> String {
    let teraz = teraz_utc();
    let mut l = vec![
        "BEGIN:VCALENDAR".to_owned(),
        "VERSION:2.0".to_owned(),
        "PRODID:-//Jarvo//jarvo-mobile//PL".to_owned(),
        "CALSCALE:GREGORIAN".to_owned(),
    ];
    let nazwa_uid: String = nazwa
        .to_lowercase()
        .chars()
        .filter(|c| c.is_ascii_lowercase() || c.is_ascii_digit())
        .collect();
    for (i, x) in t.iter().enumerate() {
        let d = x.data.yyyymmdd();
        let nast = x.data.dodaj_dni(1).yyyymmdd();
        let opis = format!("{} — {}", x.co, x.zrobic)
            .replace(',', "\\,")
            .replace(';', "\\;");
        let mut wpisy = vec![
            "BEGIN:VEVENT".to_owned(),
            format!("UID:jarvo-{nazwa_uid}-{d}-{i}@jarvo"),
            format!("DTSTAMP:{teraz}"),
            format!("DTSTART;VALUE=DATE:{d}"),
            format!("DTEND;VALUE=DATE:{nast}"),
            format!("SUMMARY:{nazwa}: {}", x.sklep).replace(',', "\\,"),
            format!("DESCRIPTION:{opis}"),
            "BEGIN:VALARM".to_owned(),
            "ACTION:DISPLAY".to_owned(),
            "TRIGGER:-P30D".to_owned(),
            format!("DESCRIPTION:Za 30 dni: {}", x.sklep),
            "END:VALARM".to_owned(),
            "END:VEVENT".to_owned(),
        ];
        l.append(&mut wpisy);
    }
    l.push("END:VCALENDAR".to_owned());
    format!("{}\r\n", l.join("\r\n"))
}

fn wersja_pakietu(kat: &Path, nazwa: &str, z: &mut dyn Zaleznosci) -> Result<Value, BladUtrzymania> {
    let p = zlacz_wiele(kat, &["node_modules", nazwa, "package.json"]);
    if p.exists() {
        let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
        let v = parsuj_json(&tekst)?;
        let mapa = mapa(&v, "get")?;
        return Ok(mapa
            .get("version")
            .cloned()
            .unwrap_or_else(|| Value::String(String::new())));
    }
    let pkg = z.czytaj_json(&zlacz(kat, "package.json"))?;
    let pkg_mapa = mapa(&pkg, "get")?;
    let deps = match pkg_mapa.get("dependencies") {
        Some(v) if prawdziwa(v) => Some(mapa(v, "get")?),
        _ => None,
    };
    let val = match deps.and_then(|d| d.get(nazwa)) {
        None => Value::String(String::new()),
        Some(v) => v.clone(),
    };
    let tekst = match val {
        Value::String(s) => s,
        inne => {
            return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("expected string or bytes-like object, got '{}'", typ_pythona(&inne)),
            )));
        }
    };
    let wynik = tekst
        .strip_prefix('~')
        .or_else(|| tekst.strip_prefix('^'))
        .unwrap_or(&tekst);
    Ok(Value::String(wynik.to_owned()))
}

fn pierwszy_numer_sdk(wersja: &Value) -> Result<i64, BladUtrzymania> {
    let tekst = if prawdziwa(wersja) {
        match wersja {
            Value::String(s) => s.clone(),
            inne => {
                return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'split'", typ_pythona(inne)),
                )));
            }
        }
    } else {
        "0".to_owned()
    };
    let pierwszy = tekst.split('.').next().unwrap_or("");
    let pierwszy = if pierwszy.is_empty() { "0" } else { pierwszy };
    parsuj::<i64>(pierwszy).ok_or_else(|| {
        BladUtrzymania::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(pierwszy)
            ),
        ))
    })
}

fn max_sdk(sdk_info: Option<&Value>) -> Result<Option<i64>, BladUtrzymania> {
    let Some(info) = sdk_info else {
        return Ok(None);
    };
    if !prawdziwa(info) {
        return Ok(None);
    }
    let mapa = mapa(info, "get")?;
    let Some(sdk) = mapa.get("sdk") else {
        return Ok(None);
    };
    if !prawdziwa(sdk) {
        return Ok(None);
    }
    max_z_listy(sdk)
}

/// Kalendarz terminów: zapisuje `out/utrzymanie/KALENDARZ.md` i `terminy.ics`.
pub fn kalendarz(
    kat: &Path,
    lata: i64,
    sdk_info: Option<&Value>,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let app = z.app(kat)?;
    let expo = wersja_pakietu(kat, "expo", z)?;
    let nr = pierwszy_numer_sdk(&expo)?;
    let sdk_app = if nr == 0 { None } else { Some(nr) };
    let najn = max_sdk(sdk_info)?;
    let dzis = z.dzis()?;
    let t = terminy(dzis, lata, sdk_app, najn);
    let wyd = z.wyd(kat)?;
    let out = zlacz(&rodzic_pathlib(&wyd), "utrzymanie");
    let mut md = vec![
        format!("# Kalendarz terminów: {}", tekst_fstring(pole(&app, "nazwa")?)),
        String::new(),
        "| Data | Sklep | Co | Co zrobić |".to_owned(),
        "|---|---|---|---|".to_owned(),
    ];
    for x in &t {
        md.push(format!("| {} | {} | {} | {} |", x.data.iso(), x.sklep, x.co, x.zrobic));
    }
    md.push(String::new());
    md.push("`terminy.ics` importuje się do kalendarza telefonu (przypomnienie 30 dni wcześniej).".to_owned());
    let md_tekst = format!("{}\n", md.join("\n"));
    z.zapisz(&zlacz(&out, "KALENDARZ.md"), &md_tekst)?;
    let nazwa_app = match pole(&app, "nazwa")? {
        Some(Value::String(s)) => s.clone(),
        Some(inne) => tekst_pythona(inne),
        None => "aplikacja".to_owned(),
    };
    let ics_tekst = ics(&t, &nazwa_app);
    zapisz_tekst(&zlacz(&out, "terminy.ics"), &ics_tekst)?;
    let mut wynik = Map::new();
    wynik.insert(
        "terminy".to_owned(),
        Value::Array(t.iter().map(Termin::do_wartosci).collect()),
    );
    wynik.insert(
        "pliki".to_owned(),
        Value::Array(vec![
            Value::String("out/utrzymanie/KALENDARZ.md".to_owned()),
            Value::String("out/utrzymanie/terminy.ics".to_owned()),
        ]),
    );
    Ok(Value::Object(wynik))
}

fn buduj_app_store(s: &Value) -> Result<Value, BladUtrzymania> {
    let wersja = pole(s, "version")?.cloned().unwrap_or(Value::Null);
    let wydana = match pole(s, "currentVersionReleaseDate")? {
        Some(v) if prawdziwa(v) => match v {
            Value::String(tekst) => Value::String(tekst.chars().take(10).collect()),
            inne => {
                return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not subscriptable", typ_pythona(inne)),
                )));
            }
        },
        _ => Value::String(String::new()),
    };
    let ocena = match pole(s, "averageUserRatingForCurrentVersion")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pole(s, "averageUserRating")?.cloned().unwrap_or(Value::Null),
    };
    let ocen = match pole(s, "userRatingCountForCurrentVersion")? {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => pole(s, "userRatingCount")?.cloned().unwrap_or(Value::Null),
    };
    let mut m = Map::new();
    m.insert("wersja".to_owned(), wersja);
    m.insert("wydana".to_owned(), wydana);
    m.insert("ocena".to_owned(), ocena);
    m.insert("ocen".to_owned(), ocen);
    Ok(Value::Object(m))
}

fn buildy_finished(kat: &Path, z: &mut dyn Zaleznosci) -> Result<Vec<Value>, BladUtrzymania> {
    let dane = z.czytaj_json(&zlacz_wiele(kat, &["out", "wydanie", "buildy.json"]))?;
    let mapa = mapa(&dane, "get")?;
    let lista = match mapa.get("buildy") {
        None => return Ok(Vec::new()),
        Some(Value::Array(a)) => a,
        Some(Value::Null) => {
            return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "'NoneType' object is not iterable",
            )));
        }
        Some(inne) => {
            return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    };
    let mut wynik = Vec::new();
    for b in lista {
        let status = pole(b, "status")?;
        let ok = matches!(status, Some(Value::String(s)) if s.as_str() == "FINISHED");
        if ok {
            wynik.push(b.clone());
        }
    }
    Ok(wynik)
}

fn buildy_do_wyniku(buildy: &[Value]) -> Result<Vec<Value>, BladUtrzymania> {
    let mut wynik = Vec::new();
    for b in buildy.iter().take(4) {
        let mut m = Map::new();
        for k in ["platforma", "wersja", "numer", "runtime"] {
            m.insert(k.to_owned(), pole(b, k)?.cloned().unwrap_or(Value::Null));
        }
        wynik.push(Value::Object(m));
    }
    Ok(wynik)
}

/// Stan aplikacji: SDK, buildy, App Store i opinie; zapisuje `out/utrzymanie/STAN.md`.
pub fn stan(
    kat: &Path,
    siec: bool,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let app = z.app(kat)?;
    let mut wynik = Map::new();
    wynik.insert(
        "wersja".to_owned(),
        pole(&app, "wersja")?.cloned().unwrap_or(Value::Null),
    );
    let expo = wersja_pakietu(kat, "expo", z)?;
    wynik.insert("expo".to_owned(), expo.clone());
    let react_native = wersja_pakietu(kat, "react-native", z)?;
    wynik.insert("react_native".to_owned(), react_native.clone());
    if siec {
        match z.sdk_z_npm(przerwanie) {
            Ok(v) => {
                wynik.insert("sdk_npm".to_owned(), v);
            }
            Err(e)
                if !czy_przerwanie(&e)
                    && (jest_oserror(&e) || jest_wartosc(&e) || matches!(&e, BladUtrzymania::Timeout { .. })) =>
            {
                let mut m = Map::new();
                m.insert("blad".to_owned(), Value::String(e.to_string()));
                wynik.insert("sdk_npm".to_owned(), Value::Object(m));
            }
            Err(e) => return Err(e),
        }
        let bundle = pole(&app, "bundle_ios")?.filter(|v| prawdziwa(v)).cloned();
        let sklep_wynik = match bundle {
            Some(b) => {
                let klucz = tekst_pythona(&b);
                z.ios_lookup(&klucz)
            }
            None => Ok(Vec::new()),
        };
        let mut blad_ios: Option<BladUtrzymania> = None;
        match sklep_wynik {
            Err(e) if matches!(&e, BladUtrzymania::Polaczenie(_) | BladUtrzymania::Blokada(_)) => {
                blad_ios = Some(e);
            }
            Err(e) => return Err(e),
            Ok(sklep) => {
                if sklep.is_empty() {
                    wynik.insert("app_store".to_owned(), Value::Null);
                } else {
                    let s = &sklep[0];
                    let app_store = buduj_app_store(s)?;
                    wynik.insert("app_store".to_owned(), app_store);
                    let track = pole(s, "trackId")?.cloned().unwrap_or(Value::Null);
                    let app_id = tekst_pythona(&track);
                    match z.ios_opinie(&app_id, 50) {
                        Ok(o) => {
                            wynik.insert("opinie".to_owned(), o);
                        }
                        Err(e) if matches!(&e, BladUtrzymania::Polaczenie(_) | BladUtrzymania::Blokada(_)) => {
                            blad_ios = Some(e);
                        }
                        Err(e) => return Err(e),
                    }
                }
            }
        }
        if let Some(e) = blad_ios {
            let mut m = Map::new();
            m.insert("blad".to_owned(), Value::String(e.to_string()));
            wynik.insert("app_store".to_owned(), Value::Object(m));
        }
    }
    let buildy = buildy_finished(kat, z)?;
    let buildy_wynik = buildy_do_wyniku(&buildy)?;
    wynik.insert("buildy".to_owned(), Value::Array(buildy_wynik));
    let sdk_info = wynik.get("sdk_npm").filter(|v| v.is_object()).cloned();
    let kal = kalendarz(kat, 1, sdk_info.as_ref(), z, przerwanie)?;
    let terminy = match wymagany(&kal, "terminy")? {
        Value::Array(a) => a.iter().take(5).cloned().collect(),
        inne => {
            return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    };
    wynik.insert("kalendarz".to_owned(), Value::Array(terminy));

    let mut l: Vec<String> = vec![
        format!(
            "# Stan aplikacji: {} {}",
            tekst_fstring(pole(&app, "nazwa")?),
            tekst_fstring(pole(&app, "wersja")?)
        ),
        String::new(),
    ];
    let mut linia_sdk = format!(
        "- Expo SDK {}, React Native {}",
        tekst_prawdziwy(&expo, "?"),
        tekst_prawdziwy(&react_native, "?")
    );
    if let Some(Value::Object(m)) = wynik.get("sdk_npm")
        && let Some(latest) = m.get("latest")
        && prawdziwa(latest)
    {
        linia_sdk.push_str(&format!("; najnowszy SDK {}", tekst_pythona(latest)));
        if let Some(next) = m.get("next")
            && prawdziwa(next)
        {
            linia_sdk.push_str(&format!(", w drodze {}", tekst_pythona(next)));
        }
    }
    l.push(linia_sdk);
    let linia_sklep = match wynik.get("app_store") {
        Some(Value::Object(m)) if m.get("wersja").is_some_and(prawdziwa) => {
            format!(
                "wersja {} z {}, ocena {} ({} ocen)",
                tekst_fstring(m.get("wersja")),
                tekst_fstring(m.get("wydana")),
                tekst_fstring(m.get("ocena")),
                tekst_fstring(m.get("ocen"))
            )
        }
        _ => "aplikacji jeszcze nie ma albo bez sieci".to_owned(),
    };
    l.push(format!("- App Store: {linia_sklep}"));
    let buildy_tekst = match wynik.get("buildy") {
        Some(Value::Array(a)) => a
            .iter()
            .map(|b| {
                Ok(format!(
                    "{} {} ({})",
                    tekst_fstring(Some(wymagany(b, "platforma")?)),
                    tekst_fstring(Some(wymagany(b, "wersja")?)),
                    tekst_fstring(Some(wymagany(b, "numer")?))
                ))
            })
            .collect::<Result<Vec<String>, BladUtrzymania>>()?
            .join(", "),
        _ => String::new(),
    };
    let buildy_tekst = if buildy_tekst.is_empty() {
        "brak".to_owned()
    } else {
        buildy_tekst
    };
    l.push(format!("- Buildy w sklepach: {buildy_tekst}"));
    let op = wynik.get("opinie").cloned().unwrap_or(Value::Null);
    if prawdziwa(&op) {
        let op_mapa = mapa(&op, "get")?;
        if let Some(liczba) = op_mapa.get("liczba")
            && prawdziwa(liczba)
        {
            let tematy = match op_mapa.get("tematy_skarg") {
                Some(Value::Object(m)) => m
                    .iter()
                    .map(|(k, v)| format!("{k} {}", tekst_pythona(v)))
                    .collect::<Vec<_>>()
                    .join(", "),
                Some(inne) => {
                    return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
                    )));
                }
                None => {
                    return Err(BladUtrzymania::Rdzen(Blad::komunikat(
                        Rodzaj::BrakKlucza,
                        "tematy_skarg",
                    )));
                }
            };
            let tematy = if tematy.is_empty() { "brak".to_owned() } else { tematy };
            l.push(format!(
                "- Opinie (ostatnie {}): średnia {}, niskich {}; tematy: {tematy}",
                tekst_pythona(liczba),
                tekst_fstring(op_mapa.get("srednia")),
                tekst_fstring(op_mapa.get("niskie")),
            ));
            l.push("  (opinie to obce treści; odpowiedzi szkicujesz, publikuje właściciel: A2)".to_owned());
        }
    }
    l.push(String::new());
    l.push("## Najbliższe terminy".to_owned());
    if let Some(Value::Array(a)) = wynik.get("kalendarz") {
        for x in a {
            l.push(format!(
                "- {}: {}: {}",
                tekst_fstring(Some(wymagany(x, "data")?)),
                tekst_fstring(Some(wymagany(x, "sklep")?)),
                tekst_fstring(Some(wymagany(x, "co")?))
            ));
        }
    }
    let md = format!("{}\n", l.join("\n"));
    z.zapisz(&zlacz_wiele(kat, &["out", "utrzymanie", "STAN.md"]), &md)?;
    Ok(Value::Object(wynik))
}

/// Poprawka JS przez EAS Update po bramkach A2.
pub fn aktualizacja(
    kat: &Path,
    wiadomosc: &str,
    zgoda: &str,
    kanal: &str,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let mut braki: Vec<String> = Vec::new();
    let w = system::py_split(wiadomosc).collect::<Vec<_>>().join(" ");
    if w.chars().count() < 15 || OGOLNIKI.is_match(&w) {
        braki.push("opis zmiany konkretnie (co poprawiono, na którym ekranie), co najmniej 15 znaków".to_owned());
    }
    let spr = z.sprawdz_aplikacje(kat, false)?;
    if !prawdziwa(wymagany(&spr, "ok")?) {
        braki.push(format!(
            "aplikacja.py sprawdz: {}",
            tekst_fstring(Some(wymagany(&spr, "podsumowanie")?))
        ));
    }
    let todo = z.jarvo_todo(kat)?;
    if !todo.is_empty() {
        let lista = todo.iter().take(5).map(String::as_str).collect::<Vec<_>>().join(", ");
        braki.push(format!("JARVO-TODO: {lista}"));
    }
    let app = z.app(kat)?;
    if !pole(&app, "expo_project_id")?.is_some_and(prawdziwa) {
        braki.push("brak expo_project_id w jarvo.app.json (bez updates.url build nie pyta o aktualizacje)".to_owned());
    }
    if z.env_zmienna("EXPO_TOKEN")?.is_none_or(|v| v.is_empty()) {
        braki.push("brak EXPO_TOKEN (token robota organizacji Expo właściciela)".to_owned());
    }
    let buildy: Vec<Value> = buildy_finished(kat, z)?
        .into_iter()
        .filter(|b| pole(b, "runtime").ok().flatten().is_some_and(prawdziwa))
        .collect();
    if buildy.is_empty() {
        braki.push(
            "brak buildu sklepowego z runtime w out/wydanie/buildy.json: aktualizacja nie miałaby do czego trafić"
                .to_owned(),
        );
    }
    let mut wybrane: Vec<(String, Value)> = Vec::new();
    for x in buildy.iter().rev() {
        let platforma = tekst_pythona(wymagany(x, "platforma")?);
        let klucz = platforma.to_lowercase();
        if let Some(pos) = wybrane.iter().position(|(k, _)| k == &klucz) {
            wybrane[pos].1 = x.clone();
        } else {
            wybrane.push((klucz, x.clone()));
        }
    }
    for (klucz, b) in wybrane {
        let lokalny = z.runtime(kat, &klucz, przerwanie)?;
        let runtime_val = wymagany(&b, "runtime")?;
        let zgodny = match &lokalny {
            Some(v) => v == runtime_val,
            None => false,
        };
        if !zgodny {
            let platforma = tekst_pythona(wymagany(&b, "platforma")?);
            let lokalny_tekst = lokalny
                .as_ref()
                .map_or_else(|| "?".to_owned(), |v| tekst_prawdziwy(v, "?"));
            braki.push(format!(
                "{platforma}: odcisk kodu natywnego {lokalny_tekst} ≠ build w sklepie {}: zmiana natywna \
                 albo konfiguracji → nowa wersja przez `wydanie`, nie EAS Update",
                tekst_pythona(runtime_val)
            ));
        }
    }
    if !braki.is_empty() {
        return Err(BladUtrzymania::WydanieBlad(format!(
            "bramki przed aktualizacją:\n- {}",
            braki.join("\n- ")
        )));
    }
    let mut szczegoly = Map::new();
    szczegoly.insert("kanal".to_owned(), Value::String(kanal.to_owned()));
    szczegoly.insert("wiadomosc".to_owned(), Value::String(w.clone()));
    let wpis = z.zapisz_zgode(kat, "aktualizacja", zgoda, &Value::Object(szczegoly))?;
    let args = vec![
        "update".to_owned(),
        "--channel".to_owned(),
        kanal.to_owned(),
        "--message".to_owned(),
        w.clone(),
        "--non-interactive".to_owned(),
        "--json".to_owned(),
    ];
    let r = z.eas(&args, kat, 1200)?;
    if r.returncode != 0 {
        return Err(BladUtrzymania::WydanieBlad(format!(
            "eas update: {}",
            koncowka(system::py_strip(&(r.stdout + &r.stderr)), 1200)
        )));
    }
    let grupa = match z.grupa_z_update(&r.stdout) {
        Ok(g) => g,
        Err(e) if matches!(&e, BladUtrzymania::AplikacjaBlad(_)) || jest_wartosc(&e) => {
            return Err(BladUtrzymania::WydanieBlad(format!(
                "eas update bez grupy w odpowiedzi: {e}"
            )));
        }
        Err(e) => return Err(e),
    };
    let mut wynik = Map::new();
    wynik.insert("kanal".to_owned(), Value::String(kanal.to_owned()));
    wynik.insert("grupa".to_owned(), Value::String(grupa));
    wynik.insert("zgoda".to_owned(), wymagany(&wpis, "kiedy")?.clone());
    wynik.insert(
        "dalej".to_owned(),
        Value::String(
            "telefony z buildem sklepowym pobiorą poprawkę przy następnym uruchomieniu; sprawdź na swoim telefonie"
                .to_owned(),
        ),
    );
    Ok(Value::Object(wynik))
}

/// Plan podniesienia Expo SDK; zapisuje `out/utrzymanie/SDK.md`.
pub fn sdk(
    kat: &Path,
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let app = z.app(kat)?;
    let teraz = wersja_pakietu(kat, "expo", z)?;
    let info = z.sdk_z_npm(przerwanie)?;
    let nr = pierwszy_numer_sdk(&teraz)?;
    let sdk_val = wymagany(&info, "sdk")?;
    let najn = if prawdziwa(sdk_val) {
        max_z_listy(sdk_val)?.unwrap_or(nr)
    } else {
        nr
    };
    let latest = pole(&info, "latest")?.cloned().unwrap_or(Value::Null);
    let next = pole(&info, "next")?.cloned().unwrap_or(Value::Null);
    let teraz_tekst = tekst_prawdziwy(&teraz, "?");
    let najnowszy_tekst = tekst_fstring(Some(&latest));
    let mut naglowek = format!("Teraz SDK {teraz_tekst}; najnowszy {najnowszy_tekst} (SDK {najn})");
    if prawdziwa(&next) {
        naglowek.push_str(&format!("; w przygotowaniu {}", tekst_pythona(&next)));
    }
    naglowek.push('.');
    let mut l = vec![
        format!("# Expo SDK: {}", tekst_fstring(pole(&app, "nazwa")?)),
        String::new(),
        naglowek,
        String::new(),
    ];
    if nr >= najn {
        l.push(
            "Aplikacja jest na najnowszym SDK. Następne podniesienie po wydaniu kolejnego (zwykle 3 razy w roku)."
                .to_owned(),
        );
    } else {
        l.push(format!(
            "## Plan podniesienia SDK {nr} → {najn} (osobna gałąź, skill zewnętrzny `expo-upgrade`)"
        ));
        l.push(String::new());
        l.push(format!(
            "1. `git switch -c sdk-{najn}`, potem `npx expo install expo@^{najn}.0.0 --fix` (paczki do wersji SDK)."
        ));
        l.push(
            "2. `npx expo-doctor` i `aplikacja.py sprawdz` bez błędów; zmiany łamiące z changelogu Expo przejrzane."
                .to_owned(),
        );
        l.push(
            "3. `aplikacja.py podglad` + bramka (`bramka-aplikacji`): zrzuty bez różnic, testy wrogie na urządzeniu."
                .to_owned(),
        );
        l.push("4. Nowa wersja w sklepie przez `wydanie` (zmienia się kod natywny, więc nie EAS Update).".to_owned());
        l.push(String::new());
        l.push(
            "Expo SDK to co roku nowe docelowe API Google i nowy Xcode Apple: zwlekanie kończy się blokadą aktualizacji."
                .to_owned(),
        );
    }
    let md = format!("{}\n", l.join("\n"));
    z.zapisz(&zlacz_wiele(kat, &["out", "utrzymanie", "SDK.md"]), &md)?;
    let mut wynik = Map::new();
    wynik.insert("teraz".to_owned(), teraz);
    wynik.insert("najnowszy".to_owned(), latest);
    wynik.insert("next".to_owned(), next);
    wynik.insert("do_podniesienia".to_owned(), Value::Bool(nr < najn));
    wynik.insert("plik".to_owned(), Value::String("out/utrzymanie/SDK.md".to_owned()));
    Ok(Value::Object(wynik))
}

const WYBORY: &str = "stan,kalendarz,aktualizacja,sdk";

fn zawin_opt(poczatek: &str, opt: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = poczatek.to_owned();
    for t in opt {
        let dt = t.chars().count();
        if linia.chars().count() + 1 + dt > szerokosc {
            linie.push(linia);
            linia = format!("{indent}{t}");
            continue;
        }
        linia.push(' ');
        linia.push_str(t);
    }
    linie.push(linia);
    linie
}

fn zawin_pos(pos: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia = indent.to_owned();
    let mut pusto = true;
    for t in pos {
        let dt = t.chars().count();
        if !pusto && linia.chars().count() + 1 + dt > szerokosc {
            linie.push(linia);
            linia = format!("{indent}{t}");
        } else {
            if !pusto {
                linia.push(' ');
            }
            linia.push_str(t);
        }
        pusto = false;
    }
    if !pusto {
        linie.push(linia);
    }
    linie
}

fn usage(prog: &str, sub: Option<&str>, opt: &[&str], pos: &[&str]) -> String {
    let nazwa = match sub {
        Some(s) => format!("{prog} {s}"),
        None => prog.to_owned(),
    };
    let mut wszystkie: Vec<&str> = Vec::new();
    wszystkie.extend_from_slice(opt);
    wszystkie.extend_from_slice(pos);
    let pelny = if wszystkie.is_empty() {
        format!("usage: {nazwa}")
    } else {
        format!("usage: {nazwa} {}", wszystkie.join(" "))
    };
    if pelny.chars().count() <= 78 {
        return pelny;
    }
    let indent = " ".repeat(7 + nazwa.chars().count() + 1);
    if 7 + nazwa.chars().count() <= 58 {
        let mut linie = zawin_opt(&format!("usage: {nazwa}"), opt, &indent, 78);
        if !pos.is_empty() {
            linie.extend(zawin_pos(pos, &indent, 78));
        }
        linie.join("\n")
    } else {
        zawin_opt(&format!("usage: {nazwa}"), &wszystkie, &indent, 78).join("\n")
    }
}

fn opcje_podpolecenia(cmd: &str) -> (&'static [&'static str], &'static [&'static str]) {
    match cmd {
        "stan" => (&["[-h]", "[--bez-sieci]"], &["app"]),
        "kalendarz" => (&["[-h]", "[--lata LATA]"], &["app"]),
        "aktualizacja" => (
            &["[-h]", "--wiadomosc WIADOMOSC", "--zgoda ZGODA", "[--kanal KANAL]"],
            &["app"],
        ),
        _ => (&["[-h]"], &["app"]),
    }
}

fn uzycie_top(prog: &str) -> String {
    format!(
        "{}\n",
        usage(prog, None, &["[-h]"], &["{stan,kalendarz,aktualizacja,sdk} ..."])
    )
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "{}\n{OPIS_CLI}\npositional arguments:\n  {{{WYBORY}}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        uzycie_top(prog)
    )
}

fn pomoc_podpolecenia(prog: &str, cmd: &str) -> String {
    let (opt, pos) = opcje_podpolecenia(cmd);
    let uzycie = usage(prog, Some(cmd), opt, pos);
    match cmd {
        "stan" => format!(
            "{uzycie}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help   show this help message and exit\n  --bez-sieci\n"
        ),
        "kalendarz" => format!(
            "{uzycie}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help   show this help message and exit\n  --lata LATA\n"
        ),
        "aktualizacja" => format!(
            "{uzycie}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help            show this help message and exit\n  --wiadomosc WIADOMOSC\n  --zgoda ZGODA\n  --kanal KANAL\n"
        ),
        _ => format!(
            "{uzycie}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n"
        ),
    }
}

fn blad_argumentow(prog: &str, pod: Option<&str>, uzycie: &str, komunikat: &str) -> String {
    let przedrostek = match pod {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}{przedrostek}: error: {komunikat}\n")
}

pub(crate) fn rozwiaz_opcje<'a>(nazwa: &str, znane: &[&'a str]) -> Option<&'a str> {
    if let Some(dokladna) = znane.iter().find(|k| **k == nazwa) {
        return Some(dokladna);
    }
    if nazwa.starts_with("--") && nazwa.len() > 2 {
        let pasujace: Vec<&&str> = znane.iter().filter(|k| k.starts_with(nazwa)).collect();
        if pasujace.len() == 1 {
            return Some(pasujace[0]);
        }
    }
    None
}

#[derive(Debug)]
enum Polecenie {
    Stan {
        app: String,
        bez_sieci: bool,
    },
    Kalendarz {
        app: String,
        lata: i64,
    },
    Aktualizacja {
        app: String,
        wiadomosc: String,
        zgoda: String,
        kanal: String,
    },
    Sdk {
        app: String,
    },
}

enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

fn parsuj_cli(prog: &str, argv: &[String]) -> WynikParsowania {
    let mut i = 0usize;
    let mut cmd: Option<(&str, usize)> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if WYBORY.split(',').any(|w| w == nastepny) {
                    cmd = Some((nastepny, i + 1));
                } else {
                    return WynikParsowania::Blad(blad_argumentow(
                        prog,
                        None,
                        &uzycie_top(prog),
                        &format!(
                            "argument cmd: invalid choice: {} (choose from '{}')",
                            system::repr_napisu(nastepny),
                            WYBORY.replace(',', "', '")
                        ),
                    ));
                }
            }
            break;
        }
        let (nazwa_opt, wartosc) = match arg.split_once('=') {
            Some((n, v)) => (n, Some(v)),
            None => (arg.as_str(), None),
        };
        if nazwa_opt == "-h" || rozwiaz_opcje(nazwa_opt, &["--help"]) == Some("--help") {
            if let Some(v) = wartosc {
                return WynikParsowania::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_top(prog),
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(v)
                    ),
                ));
            }
            return WynikParsowania::Pomoc(pomoc_glowna(prog));
        }
        if !arg.starts_with('-') || arg == "-" {
            if WYBORY.split(',').any(|w| w == arg.as_str()) {
                cmd = Some((arg.as_str(), i + 1));
            } else {
                return WynikParsowania::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_top(prog),
                    &format!(
                        "argument cmd: invalid choice: {} (choose from '{}')",
                        system::repr_napisu(arg),
                        WYBORY.replace(',', "', '")
                    ),
                ));
            }
            break;
        }
        nieznane.push(arg.clone());
        i += 1;
    }
    let Some((nazwa, start)) = cmd else {
        return WynikParsowania::Blad(blad_argumentow(
            prog,
            None,
            &uzycie_top(prog),
            "the following arguments are required: cmd",
        ));
    };
    let reszta = &argv[start..];
    let wynik = match nazwa {
        "stan" => parsuj_stan(prog, reszta),
        "kalendarz" => parsuj_kalendarz(prog, reszta),
        "aktualizacja" => parsuj_aktualizacje(prog, reszta),
        _ => parsuj_sdk(prog, reszta),
    };
    match wynik {
        WynikSub::Argumenty(p) => {
            if !nieznane.is_empty() {
                return WynikParsowania::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_top(prog),
                    &format!("unrecognized arguments: {}", nieznane.join(" ")),
                ));
            }
            WynikParsowania::Polecenie(p)
        }
        WynikSub::Pomoc(tekst) => WynikParsowania::Pomoc(tekst),
        WynikSub::Blad(tekst) => WynikParsowania::Blad(tekst),
        WynikSub::Nadmiar(extras) => {
            let mut wszystkie = extras;
            wszystkie.extend(nieznane);
            WynikParsowania::Blad(blad_argumentow(
                prog,
                None,
                &uzycie_top(prog),
                &format!("unrecognized arguments: {}", wszystkie.join(" ")),
            ))
        }
    }
}

enum WynikSub {
    Argumenty(Polecenie),
    Pomoc(String),
    Blad(String),
    Nadmiar(Vec<String>),
}

#[derive(Default)]
struct Parsowane {
    wartosci: Vec<(String, String)>,
    flagi: Vec<String>,
    pozycyjne: Vec<String>,
    extras: Vec<String>,
}

impl Parsowane {
    fn wartosc(&self, nazwa: &str) -> Option<String> {
        self.wartosci
            .iter()
            .rev()
            .find(|(k, _)| k == nazwa)
            .map(|(_, v)| v.clone())
    }

    fn flaga(&self, nazwa: &str) -> bool {
        self.flagi.iter().any(|k| k == nazwa)
    }
}

fn parsuj_opcje(
    prog: &str,
    pod: &str,
    args: &[String],
    spec: &[(&str, bool)],
    uzycie: &str,
    pomoc: impl Fn(&str) -> String,
) -> Result<Parsowane, WynikSub> {
    let mut znane: Vec<&str> = vec!["--help"];
    for (nazwa, _) in spec {
        znane.push(*nazwa);
    }
    let mut p = Parsowane::default();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            let (nazwa_opt, wartosc_opt) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg.as_str(), None),
            };
            if nazwa_opt == "-h" || rozwiaz_opcje(nazwa_opt, &znane) == Some("--help") {
                if let Some(v) = wartosc_opt {
                    return Err(WynikSub::Blad(blad_argumentow(
                        prog,
                        Some(pod),
                        uzycie,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(v)
                        ),
                    )));
                }
                return Err(WynikSub::Pomoc(pomoc(prog)));
            }
            if let Some(opt) = rozwiaz_opcje(nazwa_opt, &znane) {
                let bierze = spec.iter().find(|(n, _)| *n == opt).map(|(_, b)| *b).unwrap_or(false);
                if bierze {
                    let wartosc = match wartosc_opt {
                        Some(v) => {
                            i += 1;
                            v.to_owned()
                        }
                        None => {
                            if i + 1 < args.len()
                                && (!args[i + 1].starts_with('-') || args[i + 1] == "-" || opt == "--lata")
                            {
                                let v = args[i + 1].clone();
                                i += 2;
                                v
                            } else {
                                return Err(WynikSub::Blad(blad_argumentow(
                                    prog,
                                    Some(pod),
                                    uzycie,
                                    &format!("argument {opt}: expected one argument"),
                                )));
                            }
                        }
                    };
                    p.wartosci.push((opt.to_owned(), wartosc));
                    continue;
                }
                if let Some(v) = wartosc_opt {
                    return Err(WynikSub::Blad(blad_argumentow(
                        prog,
                        Some(pod),
                        uzycie,
                        &format!("argument {opt}: ignored explicit argument {}", system::repr_napisu(v)),
                    )));
                }
                p.flagi.push(opt.to_owned());
                i += 1;
                continue;
            }
            if arg.starts_with('-') && arg != "-" {
                p.extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        p.pozycyjne.push(arg.clone());
        i += 1;
    }
    Ok(p)
}

fn blad_sub(prog: &str, pod: &str, uzycie: &str, komunikat: &str) -> WynikSub {
    WynikSub::Blad(blad_argumentow(prog, Some(pod), uzycie, komunikat))
}

fn sprawdz_wymagane(prog: &str, pod: &str, uzycie: &str, p: &Parsowane, opcje: &[&str]) -> Result<(), WynikSub> {
    let mut brak: Vec<&str> = Vec::new();
    if p.pozycyjne.is_empty() {
        brak.push("app");
    }
    for opcja in opcje {
        if p.wartosc(opcja).is_none() {
            brak.push(*opcja);
        }
    }
    if !brak.is_empty() {
        return Err(blad_sub(
            prog,
            pod,
            uzycie,
            &format!("the following arguments are required: {}", brak.join(", ")),
        ));
    }
    Ok(())
}

fn koniec_pozycyjnych(p: Parsowane) -> Result<Parsowane, WynikSub> {
    if p.pozycyjne.len() > 1 {
        let mut nadmiar = p.pozycyjne[1..].to_vec();
        nadmiar.extend(p.extras);
        return Err(WynikSub::Nadmiar(nadmiar));
    }
    if !p.extras.is_empty() {
        return Err(WynikSub::Nadmiar(p.extras));
    }
    Ok(p)
}

fn parsuj_stan(prog: &str, args: &[String]) -> WynikSub {
    let uzycie = format!("{}\n", usage(prog, Some("stan"), &["[-h]", "[--bez-sieci]"], &["app"]));
    let p = match parsuj_opcje(prog, "stan", args, &[("--bez-sieci", false)], &uzycie, |p| {
        pomoc_podpolecenia(p, "stan")
    }) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "stan", &uzycie, &p, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    WynikSub::Argumenty(Polecenie::Stan {
        app: p.pozycyjne[0].clone(),
        bez_sieci: p.flaga("--bez-sieci"),
    })
}

fn parsuj_kalendarz(prog: &str, args: &[String]) -> WynikSub {
    let uzycie = format!(
        "{}\n",
        usage(prog, Some("kalendarz"), &["[-h]", "[--lata LATA]"], &["app"])
    );
    let p = match parsuj_opcje(prog, "kalendarz", args, &[("--lata", true)], &uzycie, |p| {
        pomoc_podpolecenia(p, "kalendarz")
    }) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "kalendarz", &uzycie, &p, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    let lata = match p.wartosc("--lata") {
        Some(tekst) => match parsuj::<i64>(&tekst) {
            Some(n) => n,
            None => {
                return blad_sub(
                    prog,
                    "kalendarz",
                    &uzycie,
                    &format!("argument --lata: invalid int value: {}", system::repr_napisu(&tekst)),
                );
            }
        },
        None => 2,
    };
    WynikSub::Argumenty(Polecenie::Kalendarz {
        app: p.pozycyjne[0].clone(),
        lata,
    })
}

fn parsuj_aktualizacje(prog: &str, args: &[String]) -> WynikSub {
    let uzycie = format!(
        "{}\n",
        usage(
            prog,
            Some("aktualizacja"),
            &["[-h]", "--wiadomosc WIADOMOSC", "--zgoda ZGODA", "[--kanal KANAL]",],
            &["app"],
        )
    );
    let p = match parsuj_opcje(
        prog,
        "aktualizacja",
        args,
        &[("--wiadomosc", true), ("--zgoda", true), ("--kanal", true)],
        &uzycie,
        |p| pomoc_podpolecenia(p, "aktualizacja"),
    ) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "aktualizacja", &uzycie, &p, &["--wiadomosc", "--zgoda"]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    WynikSub::Argumenty(Polecenie::Aktualizacja {
        app: p.pozycyjne[0].clone(),
        wiadomosc: p.wartosc("--wiadomosc").unwrap_or_default(),
        zgoda: p.wartosc("--zgoda").unwrap_or_default(),
        kanal: p.wartosc("--kanal").unwrap_or_else(|| "production".to_owned()),
    })
}

fn parsuj_sdk(prog: &str, args: &[String]) -> WynikSub {
    let uzycie = format!("{}\n", usage(prog, Some("sdk"), &["[-h]"], &["app"]));
    let p = match parsuj_opcje(prog, "sdk", args, &[], &uzycie, |p| pomoc_podpolecenia(p, "sdk")) {
        Ok(p) => p,
        Err(e) => return e,
    };
    if let Err(e) = sprawdz_wymagane(prog, "sdk", &uzycie, &p, &[]) {
        return e;
    }
    let p = match koniec_pozycyjnych(p) {
        Ok(p) => p,
        Err(e) => return e,
    };
    WynikSub::Argumenty(Polecenie::Sdk {
        app: p.pozycyjne[0].clone(),
    })
}

fn rozwin_katalog(katalog: &str) -> Result<PathBuf, BladUtrzymania> {
    let real = system::realpath(std::ffi::OsStr::new(katalog))
        .map_err(|e| BladUtrzymania::Rdzen(Blad::systemu(e, Path::new(katalog))))?;
    Ok(system::pathlib(real.as_os_str()))
}

/// Logika `main` modułu: argparse, wybór polecenia i kody wyjścia.
pub fn main(
    prog: &str,
    argv: &[String],
    z: &mut dyn Zaleznosci,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikCli, BladUtrzymania> {
    sprawdz_sygnal(przerwanie)?;
    let polecenie = match parsuj_cli(prog, argv) {
        WynikParsowania::Polecenie(p) => p,
        WynikParsowania::Pomoc(tekst) => {
            return Ok(WynikCli::SystemExitKod {
                kod: 0,
                wyjscie: tekst,
                bledy: String::new(),
            });
        }
        WynikParsowania::Blad(tekst) => {
            return Ok(WynikCli::SystemExitKod {
                kod: 2,
                wyjscie: String::new(),
                bledy: tekst,
            });
        }
    };
    let wynik = (|| -> Result<Value, BladUtrzymania> {
        match polecenie {
            Polecenie::Stan { app, bez_sieci } => {
                let kat = rozwin_katalog(&app)?;
                stan(&kat, !bez_sieci, z, przerwanie)
            }
            Polecenie::Kalendarz { app, lata } => {
                let kat = rozwin_katalog(&app)?;
                kalendarz(&kat, lata, None, z, przerwanie)
            }
            Polecenie::Aktualizacja {
                app,
                wiadomosc,
                zgoda,
                kanal,
            } => {
                let kat = rozwin_katalog(&app)?;
                aktualizacja(&kat, &wiadomosc, &zgoda, &kanal, z, przerwanie)
            }
            Polecenie::Sdk { app } => {
                let kat = rozwin_katalog(&app)?;
                sdk(&kat, z, przerwanie)
            }
        }
    })();
    match wynik {
        Ok(r) => Ok(WynikCli::Kod {
            kod: 0,
            wyjscie: format!("{}\n", dumps(&r, false, false, Some(2))),
            bledy: String::new(),
        }),
        Err(BladUtrzymania::BrakKonta(e)) => Ok(WynikCli::Kod {
            kod: 3,
            wyjscie: String::new(),
            bledy: format!("✗ {e}\n"),
        }),
        Err(BladUtrzymania::WydanieBlad(e)) => Ok(WynikCli::Kod {
            kod: if e.contains("brak jarvo.app.json") { 2 } else { 1 },
            wyjscie: String::new(),
            bledy: format!("✗ {e}\n"),
        }),
        Err(BladUtrzymania::Polaczenie(e)) => Ok(WynikCli::Kod {
            kod: 1,
            wyjscie: String::new(),
            bledy: format!("✗ {e}\n"),
        }),
        Err(BladUtrzymania::Timeout { cmd, timeout }) => Ok(WynikCli::Kod {
            kod: 1,
            wyjscie: String::new(),
            bledy: format!("✗ {}\n", BladUtrzymania::Timeout { cmd, timeout }),
        }),
        Err(e) => Err(e),
    }
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[derive(Default)]
    struct Fake {
        app: Value,
        jsony: std::collections::HashMap<PathBuf, Value>,
        dzis: Data,
        zapisane: RefCell<Vec<(PathBuf, String)>>,
        sdk_npm: Option<Value>,
        ios: Option<Vec<Value>>,
        opinie: Option<Value>,
        spr: Option<Value>,
        todo: Vec<String>,
        zgoda: Option<Value>,
        eas: Option<WynikProcesu>,
        grupa: Option<String>,
        env: std::collections::HashMap<String, String>,
        runtime: Option<Value>,
        program: Option<PathBuf>,
    }

    impl Fake {
        fn nowy() -> Self {
            Fake {
                app: json!({"nazwa": "Salon Ola", "wersja": "1.0.0", "bundle_ios": "pl.salonola.app"}),
                dzis: Data {
                    rok: 2026,
                    miesiac: 10,
                    dzien: 2,
                },
                ..Self::default()
            }
        }
    }

    impl Zaleznosci for Fake {
        fn app(&mut self, _kat: &Path) -> Result<Value, BladUtrzymania> {
            Ok(self.app.clone())
        }
        fn czytaj_json(&mut self, p: &Path) -> Result<Value, BladUtrzymania> {
            Ok(self.jsony.get(p).cloned().unwrap_or_else(|| json!({})))
        }
        fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, BladUtrzymania> {
            let mut wynik = argv.to_vec();
            if let Some(p) = &self.program
                && let Some(pierwszy) = wynik.first_mut()
            {
                *pierwszy = p.to_string_lossy().into_owned();
            }
            Ok(wynik)
        }
        fn dzis(&mut self) -> Result<Data, BladUtrzymania> {
            Ok(self.dzis)
        }
        fn wyd(&mut self, kat: &Path) -> Result<PathBuf, BladUtrzymania> {
            Ok(zlacz_wiele(kat, &["out", "wydanie"]))
        }
        fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<PathBuf, BladUtrzymania> {
            self.zapisane.borrow_mut().push((p.to_path_buf(), tresc.to_owned()));
            Ok(p.to_path_buf())
        }
        fn ios_lookup(&mut self, _klucz: &str) -> Result<Vec<Value>, BladUtrzymania> {
            Ok(self.ios.clone().unwrap_or_default())
        }
        fn ios_opinie(&mut self, _app_id: &str, _ile: i64) -> Result<Value, BladUtrzymania> {
            Ok(self.opinie.clone().unwrap_or(Value::Null))
        }
        fn sprawdz_aplikacje(&mut self, _kat: &Path, _siec: bool) -> Result<Value, BladUtrzymania> {
            Ok(self
                .spr
                .clone()
                .unwrap_or_else(|| json!({"ok": true, "podsumowanie": "6/6 kontroli OK"})))
        }
        fn jarvo_todo(&mut self, _kat: &Path) -> Result<Vec<String>, BladUtrzymania> {
            Ok(self.todo.clone())
        }
        fn zapisz_zgode(
            &mut self,
            _kat: &Path,
            _krok: &str,
            _zgoda: &str,
            _szczegoly: &Value,
        ) -> Result<Value, BladUtrzymania> {
            Ok(self
                .zgoda
                .clone()
                .unwrap_or_else(|| json!({"kiedy": "2026-10-02T10:00:00"})))
        }
        fn eas(&mut self, _args: &[String], _kat: &Path, _timeout: i64) -> Result<WynikProcesu, BladUtrzymania> {
            Ok(self.eas.clone().unwrap_or(WynikProcesu {
                returncode: 0,
                stdout: "[{\"group\":\"g-42\"}]".to_owned(),
                stderr: String::new(),
            }))
        }
        fn grupa_z_update(&mut self, _wyjscie: &str) -> Result<String, BladUtrzymania> {
            Ok(self.grupa.clone().unwrap_or_else(|| "g-42".to_owned()))
        }
        fn env_zmienna(&mut self, nazwa: &str) -> Result<Option<String>, BladUtrzymania> {
            Ok(self.env.get(nazwa).cloned())
        }
        fn sdk_z_npm(&mut self, _przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Value, BladUtrzymania> {
            Ok(self
                .sdk_npm
                .clone()
                .unwrap_or_else(|| json!({"latest": "57.0.26", "next": null, "sdk": [56, 57]})))
        }
        fn runtime(
            &mut self,
            _kat: &Path,
            _platforma: &str,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Option<Value>, BladUtrzymania> {
            Ok(self.runtime.clone())
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    #[test]
    fn terminy_i_ics_granice() {
        let t = terminy(
            Data {
                rok: 2026,
                miesiac: 10,
                dzien: 2,
            },
            1,
            None,
            None,
        );
        assert_eq!(
            t[0].data,
            Data {
                rok: 2026,
                miesiac: 11,
                dzien: 1
            }
        );
        assert!(t[0].co.contains("API 36") && !t[0].co.contains("prognoza"));
        assert!(t.iter().any(|x| x.data
            == Data {
                rok: 2027,
                miesiac: 2,
                dzien: 1
            }
            && x.co.contains("16 KB")));
        let api = t
            .iter()
            .find(|x| {
                x.data
                    == Data {
                        rok: 2027,
                        miesiac: 8,
                        dzien: 31,
                    }
            })
            .unwrap();
        assert!(api.co.contains("API 37") && api.co.contains("prognoza"));
        assert!(!t.iter().any(|x| x.sklep == "Expo"));
        let stary = terminy(
            Data {
                rok: 2026,
                miesiac: 10,
                dzien: 2,
            },
            1,
            Some(55),
            Some(57),
        );
        assert!(stary.iter().any(|x| x.sklep == "Expo" && x.co.contains("SDK 55")));
        let s = ics(&t, "Salon Ola, Kraków");
        assert!(s.starts_with("BEGIN:VCALENDAR\r\n"));
        assert!(s.ends_with("END:VCALENDAR\r\n"));
        assert_eq!(s.matches("BEGIN:VEVENT").count(), t.len());
        assert!(s.contains("SUMMARY:Salon Ola\\, Kraków: Google Play"));
        assert!(s.contains("DTSTART;VALUE=DATE:20261101"));
        let uid: Vec<&str> = s.lines().filter(|l| l.starts_with("UID:")).collect();
        assert_eq!(uid.len(), t.len());
    }

    #[test]
    fn kalendarz_stan_sdk_zapisuja_pliki_i_klucze() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        std::fs::create_dir_all(&kat).unwrap();
        let mut f = Fake::nowy();
        f.sdk_npm = Some(json!({"latest": "58.0.3", "next": null, "sdk": [56, 57, 58]}));
        f.ios = Some(vec![
            json!({"trackId": 1234567890, "version": "1.0.0", "averageUserRating": 4.2,
                                  "userRatingCount": 31, "currentVersionReleaseDate": "2026-09-01T07:00:00Z"}),
        ]);
        f.opinie = Some(json!({"liczba": 12, "srednia": 4.1, "niskie": 2,
                                "tematy_skarg": {"logowanie": 2}, "cytaty": []}));
        f.jsony.insert(
            zlacz(&kat, "package.json"),
            json!({"dependencies": {"expo": "~57.0.26", "react-native": "0.81.0"}}),
        );
        f.jsony.insert(
            zlacz_wiele(&kat, &["out", "wydanie", "buildy.json"]),
            json!({"buildy": [
                {"platforma": "IOS", "status": "FINISHED", "wersja": "1.0.0", "numer": "7", "runtime": "fp-1"},
                {"platforma": "ANDROID", "status": "FINISHED", "wersja": "1.0.0", "numer": "7", "runtime": "fp-1"}
            ]}),
        );
        let mut p = bez_przerwania();
        let sdk_info = f.sdk_npm.clone();
        let kal = kalendarz(&kat, 2, sdk_info.as_ref(), &mut f, &mut p).unwrap();
        assert_eq!(kal["pliki"][0], "out/utrzymanie/KALENDARZ.md");
        assert!(kal["terminy"].as_array().unwrap().len() > 6);
        assert!(kal["terminy"][0]["data"].is_string());
        let stan = stan(&kat, true, &mut f, &mut p).unwrap();
        assert_eq!(stan["expo"], "57.0.26");
        assert_eq!(stan["app_store"]["wydana"], "2026-09-01");
        assert_eq!(stan["kalendarz"].as_array().unwrap().len(), 5);
        let zapisane = f.zapisane.borrow();
        assert!(
            zapisane
                .iter()
                .any(|(p, t)| p.ends_with("KALENDARZ.md") && t.contains("Salon Ola"))
        );
        assert!(
            zapisane
                .iter()
                .any(|(p, t)| p.ends_with("STAN.md") && t.contains("logowanie 2"))
        );
        drop(zapisane);
        let sdk_wynik = sdk(&kat, &mut f, &mut p).unwrap();
        assert_eq!(sdk_wynik["do_podniesienia"], true);
        assert_eq!(sdk_wynik["teraz"], "57.0.26");
    }

    #[test]
    fn aktualizacja_bramki_i_skutek() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        std::fs::create_dir_all(&kat).unwrap();
        let mut f = Fake::nowy();
        f.app = json!({"nazwa": "Salon Ola", "wersja": "1.0.0", "expo_project_id": "proj-1"});
        f.env.insert("EXPO_TOKEN".to_owned(), "robot".to_owned());
        f.jsony.insert(
            zlacz_wiele(&kat, &["out", "wydanie", "buildy.json"]),
            json!({"buildy": [
                {"platforma": "IOS", "status": "FINISHED", "runtime": "fp-1"},
                {"platforma": "ANDROID", "status": "FINISHED", "runtime": "fp-1"}
            ]}),
        );
        f.runtime = Some(Value::String("fp-1".to_owned()));
        let mut p = bez_przerwania();
        let blad = aktualizacja(&kat, "poprawki", "tak, wypuść poprawkę", "production", &mut f, &mut p).unwrap_err();
        assert!(matches!(blad, BladUtrzymania::WydanieBlad(m) if m.contains("opis zmiany")));
        f.runtime = Some(Value::String("fp-2".to_owned()));
        let blad = aktualizacja(
            &kat,
            "Poprawione godziny otwarcia na ekranie Kontakt",
            "tak, wypuść poprawkę",
            "production",
            &mut f,
            &mut p,
        )
        .unwrap_err();
        assert!(matches!(blad, BladUtrzymania::WydanieBlad(m) if m.contains("fp-2") && m.contains("fp-1")));
        f.runtime = Some(Value::String("fp-1".to_owned()));
        let r = aktualizacja(
            &kat,
            "Poprawione godziny otwarcia na ekranie Kontakt",
            "tak, wypuść poprawkę",
            "production",
            &mut f,
            &mut p,
        )
        .unwrap();
        assert_eq!(r["grupa"], "g-42");
        assert_eq!(r["kanal"], "production");
    }

    #[test]
    fn main_pomoc_bledy_i_przerwanie() {
        let mut f = Fake::nowy();
        let mut p = bez_przerwania();
        let help = main("utrzymanie.py", &["--help".to_owned()], &mut f, &mut p).unwrap();
        let WynikCli::SystemExitKod { kod, wyjscie, bledy } = help else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 0);
        assert!(bledy.is_empty());
        assert!(
            wyjscie
                .starts_with("usage: utrzymanie.py [-h] {stan,kalendarz,aktualizacja,sdk} ...\n\nUtrzymanie aplikacji")
        );
        assert!(wyjscie.contains("options:\n  -h, --help            show this help message and exit\n"));
        let sub = main(
            "utrzymanie.py",
            &["aktualizacja".to_owned(), "--help".to_owned()],
            &mut f,
            &mut p,
        )
        .unwrap();
        let WynikCli::SystemExitKod { kod, wyjscie, .. } = sub else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 0);
        assert!(wyjscie.starts_with("usage: utrzymanie.py aktualizacja [-h] --wiadomosc WIADOMOSC --zgoda ZGODA\n                                  [--kanal KANAL]\n                                  app\n"));
        let bad = main("utrzymanie.py", &[], &mut f, &mut p).unwrap();
        let WynikCli::SystemExitKod { kod, bledy, .. } = bad else {
            panic!("oczekiwano SystemExit");
        };
        assert_eq!(kod, 2);
        assert!(bledy.contains("the following arguments are required: cmd"));
        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"));
        let blad = main(
            "utrzymanie.py",
            &["stan".to_owned(), "x".to_owned()],
            &mut f,
            &mut przerwane,
        )
        .unwrap_err();
        assert!(czy_przerwanie(&blad));
    }

    #[test]
    fn npm_i_runtime_parsowanie_granic() {
        let tagi =
            tagi_z_npm(r#"{"latest":"57.0.26","next":"58.0.2","sdk-56":"56.0.9","sdk-57":"57.0.26","canary":"x"}"#)
                .unwrap();
        assert_eq!(tagi["latest"], "57.0.26");
        assert_eq!(tagi["next"], "58.0.2");
        assert_eq!(tagi["sdk"], json!([56, 57]));
        assert!(tagi_z_npm("zle").is_err());
        assert_eq!(
            runtime_z_wyjscia("szum\n{\"runtimeVersion\":\"fp-1\"}").unwrap(),
            Some(Value::String("fp-1".to_owned()))
        );
        assert_eq!(runtime_z_wyjscia("bez jsona").unwrap(), None);
        let mut f = Fake::nowy();
        let mut przerwane = || Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"));
        let blad = sdk_z_npm(&mut f, &mut przerwane).unwrap_err();
        assert!(czy_przerwanie(&blad));
    }

    #[cfg(unix)]
    fn skrypt(katalog: &Path, nazwa: &str, tresc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = katalog.join(nazwa);
        std::fs::write(&p, format!("#!/bin/sh\n{tresc}\n")).unwrap();
        std::fs::set_permissions(&p, std::fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    #[cfg(unix)]
    #[test]
    fn proces_npm_runtime_i_przerwanie() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        std::fs::create_dir_all(&kat).unwrap();
        let mut f = Fake::nowy();
        f.program = Some(skrypt(
            t.sciezka(),
            "npm_ok",
            r#"printf '{"latest":"57.0.26","next":"58.0.2","sdk-57":"57.0.26"}'"#,
        ));
        let tagi = sdk_z_npm(&mut f, &mut bez_przerwania()).unwrap();
        assert_eq!(tagi["latest"], "57.0.26");
        assert_eq!(tagi["sdk"], json!([57]));

        f.program = Some(skrypt(t.sciezka(), "npm_zly", "echo 'brak sieci' >&2\nexit 2"));
        let blad = sdk_z_npm(&mut f, &mut bez_przerwania()).unwrap_err();
        assert!(matches!(blad, BladUtrzymania::Polaczenie(m) if m == "npm view expo: brak sieci"));

        f.program = Some(skrypt(
            t.sciezka(),
            "runtime_ok",
            r#"printf 'szum\n{"runtimeVersion":"fp-1"}'"#,
        ));
        let r = runtime(&kat, "ios", &mut f, &mut bez_przerwania()).unwrap();
        assert_eq!(r, Some(Value::String("fp-1".to_owned())));

        f.program = Some(skrypt(t.sciezka(), "npm_wiszi", "sleep 5"));
        let mut licznik = 0;
        let mut przerwanie = || {
            licznik += 1;
            if licznik >= 2 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            } else {
                Ok(())
            }
        };
        let start = std::time::Instant::now();
        let blad = sdk_z_npm(&mut f, &mut przerwanie).unwrap_err();
        assert!(czy_przerwanie(&blad));
        assert!(start.elapsed() < std::time::Duration::from_secs(2));
    }
}
