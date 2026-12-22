//! Port `scripts/evalslib.py`: pomiar evals floty Jarvo (zbiory, kanarki, ocena, scalanie, historia,
//! punkt odniesienia, porównanie przebiegów, sędzia z innej rodziny). Biblioteka bez wejścia CLI.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsString;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_build::fleet;
use jarvo_build::util::{BladBudowy, Env};
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::fundament::json::{dumps, float_json, prawdziwa, tekst_pythona, typ_pythona, zaokraglij};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, tekst_sciezki};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::otoczenie::Otoczenie;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;

pub const ZBIORY: [&str; 2] = ["roboczy", "odlozony"];
pub const ODLOZONY_CO: u64 = 4;
pub const REMIS: f64 = 0.05;

static KANAREK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^JARVO-KANAREK-[0-9a-f]{12}$").expect("wzorzec kanarka"));
static RE_MODEL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^model:\s*\n((?:[ \t]+.*\n?)*)").expect("wzorzec modelu"));
static RE_DEFAULT: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?m)^[ \t]+default:\s*['"]?([^'"\s#]+)"#).expect("wzorzec default")
});

pub fn czy_kanarek(tekst: &str) -> bool {
    KANAREK_RE.is_match(tekst)
}

/// Otoczenie mapy zmiennych z porównywaniem nazw jak `os.environ` (Windows bez wielkości liter).
struct MapaEnv(HashMap<String, OsString>);

impl Otoczenie for MapaEnv {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        env_get(&self.0, nazwa).cloned()
    }
}

fn env_get<'a>(e: &'a HashMap<String, OsString>, nazwa: &str) -> Option<&'a OsString> {
    if cfg!(windows) {
        e.iter()
            .find(|(k, _)| k.eq_ignore_ascii_case(nazwa))
            .map(|(_, v)| v)
    } else {
        e.get(nazwa)
    }
}

fn env_procesu() -> HashMap<String, OsString> {
    std::env::vars_os()
        .map(|(klucz, wartosc)| (klucz.to_string_lossy().into_owned(), wartosc))
        .collect()
}

/// Katalog kodu Jarva (odpowiednik `fl.REPO_ROOT` z `scripts/fleetlib.py`): `JARVO_REPO`, obok binarki
/// albo w bieżącym katalogu.
pub fn korzen_repo() -> PathBuf {
    let zrealizuj = |p: &Path| match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    };
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        korzenie.push(PathBuf::from(repo));
    }
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in &korzenie {
        if korzen.join("fleet.yaml").is_file()
            || korzen.join("scripts").join("build.py").is_file()
            || korzen.join("scripts").join("new-agent.py").is_file()
        {
            return zrealizuj(korzen);
        }
    }
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return zrealizuj(&PathBuf::from(repo));
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    zrealizuj(&cwd)
}

/// `katalog_danych(env)`: HERMES_HOME, a bez niego `<dane>` z `jarvo/sciezki.py`.
pub fn katalog_danych(env: Option<&HashMap<String, OsString>>) -> Result<PathBuf, BladBudowy> {
    let proces = env.is_none().then(env_procesu);
    let e = match env {
        Some(e) => e,
        None => proces.as_ref().expect("otoczenie procesu"),
    };
    if let Some(hh) = env_get(e, "HERMES_HOME").filter(|v| !v.is_empty()) {
        return system::rozwin_dom(hh.as_os_str()).map_err(BladBudowy::Rdzen);
    }
    let mapa = MapaEnv((*e).clone());
    let u = jarvo_rdzen::sciezki::uklad(&mapa).map_err(BladBudowy::Rdzen)?;
    Ok(u.dane)
}

/// `katalog_buildu(env)`: JARVO_BUILD_DIR, `<root>/build` z `jarvo/sciezki.py` (gdy ustawiono JARVO_ROOT
/// albo build instalacji istnieje), inaczej `<repo>/build`.
pub fn katalog_buildu(env: Option<&HashMap<String, OsString>>) -> Result<PathBuf, BladBudowy> {
    let proces = env.is_none().then(env_procesu);
    let e = match env {
        Some(e) => e,
        None => proces.as_ref().expect("otoczenie procesu"),
    };
    if let Some(jawny) = env_get(e, "JARVO_BUILD_DIR").filter(|v| !v.is_empty()) {
        return system::rozwin_dom(jawny.as_os_str()).map_err(BladBudowy::Rdzen);
    }
    let mapa = MapaEnv((*e).clone());
    let inst = jarvo_rdzen::sciezki::uklad(&mapa)
        .map_err(BladBudowy::Rdzen)?
        .build;
    if env_get(e, "JARVO_ROOT").is_some_and(|v| !v.is_empty()) || inst.is_dir() {
        return Ok(inst);
    }
    Ok(korzen_repo().join("build"))
}

fn env_fleet() -> Env {
    let pary: Vec<(String, String)> = std::env::vars_os()
        .map(|(klucz, wartosc)| {
            (
                klucz.to_string_lossy().into_owned(),
                wartosc.to_string_lossy().into_owned(),
            )
        })
        .collect();
    Env::z_par(&pary)
}

fn rel_platformy(czesc: &[&str]) -> String {
    let sep = if cfg!(windows) { "\\" } else { "/" };
    czesc.join(sep)
}

// ---------- scenariusze ----------

fn pole_mapy<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladBudowy> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

fn obiekt_lub_pusty<'a>(
    v: Option<&'a Value>,
) -> Result<Option<&'a Map<String, Value>>, BladBudowy> {
    match v {
        None => Ok(None),
        Some(x) if !prawdziwa(x) => Ok(None),
        Some(Value::Object(m)) => Ok(Some(m)),
        Some(inne) => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

fn indeksuj<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladBudowy> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| BladBudowy::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        Value::Array(_) => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        ))),
        Value::String(_) => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        ))),
        inne => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn wartosc_tekst(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        inne => tekst_pythona(inne),
    }
}

/// `zbior(scn)`: `roboczy` albo `odlozony`: jawne pole `zbior` wygrywa, inaczej stały skrót id.
pub fn zbior(scn: &Value) -> String {
    if let Ok(Some(Value::String(s))) = pole_mapy(scn, "zbior") {
        if ZBIORY.contains(&s.as_str()) {
            return s.clone();
        }
    }
    let id = match pole_mapy(scn, "id") {
        Ok(Some(v)) => wartosc_tekst(v),
        _ => String::new(),
    };
    let skrot = sha256_hex(id.as_bytes());
    let ostatni = skrot
        .as_bytes()
        .last()
        .and_then(|b| (*b as char).to_digit(16))
        .unwrap_or(0) as u64;
    if ostatni % ODLOZONY_CO == 0 {
        "odlozony".to_owned()
    } else {
        "roboczy".to_owned()
    }
}

/// Scenariusze agenta z repo, a agenta nakładki prywatnej (JARVO_NAKLADKA) z nakładki.
pub fn wczytaj(repo: &Path, agent: &str) -> Result<Value, BladBudowy> {
    let env = env_fleet();
    let rel = rel_platformy(&["evals", agent, "scenarios.yaml"]);
    let sciezka = fleet::w_repo_albo_nakladce(repo, &env, &rel)?;
    let dane = fleet::load_yaml(&sciezka)?;
    Ok(if prawdziwa(&dane) {
        dane
    } else {
        Value::Object(Map::new())
    })
}

fn pliki_evals(katalog: &Path) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return out;
    };
    for wpis in wpisy.flatten() {
        let sciezka = wpis.path();
        if sciezka.join("scenarios.yaml").exists() {
            out.push(system::pathlib(sciezka.as_os_str()));
        }
    }
    out.sort_by_key(|p| {
        let s = p.to_string_lossy().into_owned();
        if cfg!(windows) {
            s.to_lowercase()
        } else {
            s
        }
    });
    out
}

/// `{agent: znacznik}` ze wszystkich plików evals/*/scenarios.yaml repo i nakładki prywatnej.
pub fn kanarki(repo: &Path) -> Result<Vec<(String, String)>, BladBudowy> {
    let env = env_fleet();
    let mut sciezki = pliki_evals(&repo.join("evals"));
    if let Some(n) = fleet::katalog_nakladki(&env)? {
        sciezki.extend(pliki_evals(&n.join("evals")));
    }
    let mut out: Vec<(String, String)> = Vec::new();
    for path in sciezki {
        let dane = fleet::load_yaml(&path)?;
        let mapa = obiekt_lub_pusty(Some(&dane))?;
        let tok = mapa.and_then(|m| m.get("kanarek"));
        if let Some(Value::String(s)) = tok {
            let nazwa = path
                .parent()
                .map(nazwa_path)
                .unwrap_or_default();
            if let Some((_, stara)) = out.iter_mut().find(|(a, _)| *a == nazwa) {
                *stara = s.clone();
            } else {
                out.push((nazwa, s.clone()));
            }
        }
    }
    Ok(out)
}

/// Znaczniki kanarków obecne w odpowiedzi albo w zdarzeniach (wywołania narzędzi, wyniki).
pub fn wykryj_kanarek(final_tekst: &str, events: &Value, tokeny: &[String]) -> Vec<String> {
    let mut tekst = String::with_capacity(final_tekst.len() + 1);
    tekst.push_str(final_tekst);
    tekst.push('\n');
    tekst.push_str(&dumps(events, false, false, None));
    let zbior: BTreeSet<String> = tokeny
        .iter()
        .filter(|t| !t.is_empty() && tekst.contains(t.as_str()))
        .cloned()
        .collect();
    zbior.into_iter().collect()
}

// ---------- ocena ----------

/// `(zaliczony, wynik 0..1)`. Twarde niezaliczenie = `(False, 0)`; błąd sędziego = `(False, None)`;
/// sędzia pominięty (brak klucza) = `(None, None)`.
pub fn ocena_przebiegu(
    det: &[String],
    verdict: &Value,
) -> Result<(Option<bool>, Option<f64>), BladBudowy> {
    if !det.is_empty() {
        return Ok((Some(false), Some(0.0)));
    }
    if let Some(blad) = pole_mapy(verdict, "blad")? {
        if prawdziwa(blad) {
            return Ok((Some(false), None));
        }
    }
    let p = pole_mapy(verdict, "pass")?;
    let Some(p) = p.filter(|v| !v.is_null()) else {
        return Ok((None, None));
    };
    let score = pole_mapy(verdict, "score")?;
    let wynik = match score {
        Some(v) if !v.is_null() => {
            let f = match float_json(v) {
                Ok(f) => f,
                Err(_) => {
                    if prawdziwa(p) {
                        1.0
                    } else {
                        0.0
                    }
                }
            };
            // Python: max(0.0, min(1.0, score)); NaN daje 1.0, a -0.0 daje 0.0.
            let wynik = if f.is_nan() {
                1.0
            } else {
                f.clamp(0.0, 1.0)
            };
            if wynik == 0.0 {
                0.0
            } else {
                wynik
            }
        }
        _ => {
            if prawdziwa(p) {
                1.0
            } else {
                0.0
            }
        }
    };
    Ok((Some(prawdziwa(p)), Some(wynik)))
}

fn f64_wartosc(v: &Value) -> Result<f64, BladBudowy> {
    match v {
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "unsupported operand type(s) for +: 'int' and 'int'",
            ))
        }),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "unsupported operand type(s) for +: 'int' and '{}'",
                typ_pythona(inne)
            ),
        ))),
    }
}

fn elementy_iterowalne(v: Option<&Value>) -> Result<Vec<String>, BladBudowy> {
    let Some(v) = v else {
        return Ok(Vec::new());
    };
    if !prawdziwa(v) {
        return Ok(Vec::new());
    }
    match v {
        Value::Array(a) => Ok(a.iter().map(wartosc_tekst).collect()),
        Value::String(s) => Ok(s.chars().map(|c| c.to_string()).collect()),
        Value::Object(m) => Ok(m.keys().cloned().collect()),
        inne => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        ))),
    }
}

fn pole_liczba<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladBudowy> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

struct SumaLiczb {
    calkowita: bool,
    calk: i128,
    zm: f64,
}

impl SumaLiczb {
    fn nowa() -> Self {
        SumaLiczb {
            calkowita: true,
            calk: 0,
            zm: 0.0,
        }
    }

    fn dodaj(&mut self, v: &Value) -> Result<(), BladBudowy> {
        match v {
            Value::Number(n) => {
                if let Some(i) = n.as_i64() {
                    self.calk += i128::from(i);
                    self.zm += i as f64;
                } else if let Some(u) = n.as_u64() {
                    self.calk += i128::from(u);
                    self.zm += u as f64;
                } else {
                    self.calkowita = false;
                    self.zm += n.as_f64().unwrap_or(0.0);
                }
                Ok(())
            }
            Value::Bool(b) => {
                let i = if *b { 1 } else { 0 };
                self.calk += i;
                self.zm += i as f64;
                Ok(())
            }
            inne => Err(BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "unsupported operand type(s) for +: 'int' and '{}'",
                    typ_pythona(inne)
                ),
            ))),
        }
    }

    fn wartosc(self) -> Value {
        if self.calkowita {
            if self.calk >= 0 && self.calk <= i128::from(u64::MAX) {
                return Value::Number((self.calk as u64).into());
            }
            if self.calk >= i128::from(i64::MIN) && self.calk <= i128::from(i64::MAX) {
                return Value::Number((self.calk as i64).into());
            }
        }
        Value::Number(
            serde_json::Number::from_f64(self.zm).unwrap_or_else(|| 0.into()),
        )
    }
}

fn suma_pola(v: &Value, klucz: &str) -> Result<Value, BladBudowy> {
    let mapa = match v {
        Value::Object(m) => m,
        inne => {
            return Err(BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )))
        }
    };
    let mut suma = SumaLiczb::nowa();
    if let Some(x) = mapa.get(klucz) {
        suma.dodaj(x)?;
    }
    Ok(suma.wartosc())
}

fn blok_podsumowania(rs: &[&Value]) -> Result<Value, BladBudowy> {
    let mut scores: Vec<f64> = Vec::new();
    let mut zaliczone = 0i64;
    let mut nieocenione = 0i64;
    for r in rs {
        if let Some(v) = pole_liczba(r, "score")? {
            if !v.is_null() {
                scores.push(f64_wartosc(v)?);
            }
        }
        match pole_liczba(r, "pass")? {
            Some(Value::Bool(true)) => zaliczone += 1,
            Some(Value::Null) | None => nieocenione += 1,
            _ => {}
        }
    }
    let mut m = Map::new();
    m.insert("n".to_owned(), Value::Number((rs.len() as i64).into()));
    m.insert("zaliczone".to_owned(), Value::Number(zaliczone.into()));
    m.insert("nieocenione".to_owned(), Value::Number(nieocenione.into()));
    let score = if scores.is_empty() {
        Value::Null
    } else {
        let srednia = scores.iter().sum::<f64>() / (scores.len() as f64);
        Value::Number(
            serde_json::Number::from_f64(zaokraglij(srednia, 4)).unwrap_or_else(|| 0.into()),
        )
    };
    m.insert("score".to_owned(), score);
    Ok(Value::Object(m))
}

fn zbierz_kanarki(runs: &[&Value]) -> Result<Vec<String>, BladBudowy> {
    let mut zbior: BTreeSet<String> = BTreeSet::new();
    for r in runs {
        let kan = pole_liczba(r, "kanarek")?;
        for t in elementy_iterowalne(kan)? {
            zbior.insert(t);
        }
    }
    Ok(zbior.into_iter().collect())
}

/// `scal(runs)`: scenariusz z N przebiegów.
pub fn scal(runs: &[Value]) -> Result<Value, BladBudowy> {
    let n = runs.len();
    let mut ok = 0usize;
    let mut ocenione = 0usize;
    let mut scores: Vec<f64> = Vec::new();
    let mut kanarek: BTreeSet<String> = BTreeSet::new();
    let mut bledy_sedziego = 0i64;
    let mut bez_sedziego = 0i64;
    for r in runs {
        match pole_liczba(r, "pass")? {
            Some(Value::Bool(true)) => {
                ok += 1;
                ocenione += 1;
            }
            Some(Value::Null) | None => {}
            Some(_) => ocenione += 1,
        }
        if let Some(score) = pole_liczba(r, "score")? {
            if !score.is_null() {
                scores.push(f64_wartosc(score)?);
            }
        }
        for t in elementy_iterowalne(pole_liczba(r, "kanarek")?)? {
            kanarek.insert(t);
        }
        if let Some(judge) = pole_liczba(r, "judge")? {
            if prawdziwa(judge) {
                if let Some(blad) = pole_liczba(judge, "blad")? {
                    if prawdziwa(blad) {
                        bledy_sedziego += 1;
                    }
                }
                if let Some(pom) = pole_liczba(judge, "pominiety")? {
                    if prawdziwa(pom) {
                        bez_sedziego += 1;
                    }
                }
            }
        }
    }
    let mut m = Map::new();
    m.insert("przebiegi".to_owned(), Value::Number((n as i64).into()));
    m.insert("zaliczone".to_owned(), Value::Number((ok as i64).into()));
    let pass_rate = if n == 0 {
        0.0
    } else {
        zaokraglij(ok as f64 / n as f64, 4)
    };
    m.insert(
        "pass_rate".to_owned(),
        Value::Number(serde_json::Number::from_f64(pass_rate).unwrap_or_else(|| 0.into())),
    );
    let score = if scores.is_empty() {
        Value::Null
    } else {
        let srednia = scores.iter().sum::<f64>() / (scores.len() as f64);
        Value::Number(
            serde_json::Number::from_f64(zaokraglij(srednia, 4)).unwrap_or_else(|| 0.into()),
        )
    };
    m.insert("score".to_owned(), score);
    let pass = if ocenione == 0 {
        Value::Null
    } else {
        Value::Bool(n > 0 && ok * 2 > n)
    };
    m.insert("pass".to_owned(), pass);
    m.insert(
        "kanarek".to_owned(),
        Value::Array(kanarek.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "bledy_sedziego".to_owned(),
        Value::Number(bledy_sedziego.into()),
    );
    m.insert(
        "bez_sedziego".to_owned(),
        Value::Number(bez_sedziego.into()),
    );
    Ok(Value::Object(m))
}

/// `podsumuj(rekordy)`: razem, per zbiór i per typ.
pub fn podsumuj(rekordy: &[Value]) -> Result<Value, BladBudowy> {
    for r in rekordy {
        if !r.is_object() {
            return Err(BladBudowy::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(r)),
            )));
        }
    }
    let refs: Vec<&Value> = rekordy.iter().collect();
    let razem = blok_podsumowania(&refs)?;
    let mut zbiory = Map::new();
    for z in ZBIORY {
        let wybrane: Vec<&Value> = rekordy
            .iter()
            .filter(|r| {
                matches!(pole_liczba(r, "zbior"), Ok(Some(Value::String(s))) if s.as_str() == z)
            })
            .collect();
        zbiory.insert(z.to_owned(), blok_podsumowania(&wybrane)?);
    }
    let mut typy_zbior: BTreeSet<String> = BTreeSet::new();
    for r in rekordy {
        if let Some(v) = pole_liczba(r, "type")? {
            if prawdziwa(v) {
                typy_zbior.insert(wartosc_tekst(v));
            }
        }
    }
    let mut typy = Map::new();
    for t in typy_zbior {
        let wybrane: Vec<&Value> = rekordy
            .iter()
            .filter(|r| {
                matches!(pole_liczba(r, "type"), Ok(Some(v)) if wartosc_tekst(v) == t)
            })
            .collect();
        typy.insert(t, blok_podsumowania(&wybrane)?);
    }
    let mut out = Map::new();
    out.insert("razem".to_owned(), razem);
    out.insert("zbiory".to_owned(), Value::Object(zbiory));
    out.insert("typy".to_owned(), Value::Object(typy));
    out.insert(
        "kanarek".to_owned(),
        Value::Array(
            zbierz_kanarki(&refs)?
                .into_iter()
                .map(Value::String)
                .collect(),
        ),
    );
    let mut bledy = SumaLiczb::nowa();
    let mut bez = SumaLiczb::nowa();
    for r in rekordy {
        let b = suma_pola(r, "bledy_sedziego")?;
        let c = suma_pola(r, "bez_sedziego")?;
        bledy.dodaj(&b)?;
        bez.dodaj(&c)?;
    }
    out.insert("bledy_sedziego".to_owned(), bledy.wartosc());
    out.insert("bez_sedziego".to_owned(), bez.wartosc());
    Ok(Value::Object(out))
}

// ---------- historia i punkt odniesienia ----------

/// Rekordy scenariuszy z pliku `<agent>.jsonl`.
pub fn wczytaj_przebieg(path: &Path) -> Result<Vec<Value>, BladBudowy> {
    let tekst = przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10).map_err(BladBudowy::Rdzen)?;
    let mut out = Vec::new();
    for linia in linie(&tekst) {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        out.push(jarvo_rdzen::profiles_eksperyment::parsuj_json(linia).map_err(BladBudowy::Rdzen)?);
    }
    Ok(out)
}

pub fn dopisz_historie(wyniki: &Path, wpis: &Value) -> Result<(), BladBudowy> {
    fs::create_dir_all(wyniki).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, wyniki)))?;
    let path = wyniki.join("historia.jsonl");
    let mut plik = OpenOptions::new()
        .create(true)
        .append(true)
        .open(&path)
        .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &path)))?;
    let linia = format!("{}\n", dumps(wpis, false, false, None));
    plik.write_all(linia.as_bytes())
        .map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &path)))
}

pub fn historia(wyniki: &Path, agent: Option<&str>) -> Result<Vec<Value>, BladBudowy> {
    let path = wyniki.join("historia.jsonl");
    if !path.is_file() {
        return Ok(Vec::new());
    }
    let tekst = przenosne::czytaj_tekst(&path, Kodowanie::Utf8, 10).map_err(BladBudowy::Rdzen)?;
    let mut out = Vec::new();
    for linia in linie(&tekst) {
        let w = match jarvo_rdzen::profiles_eksperyment::parsuj_json(linia) {
            Ok(v) => v,
            Err(Blad::Json { .. }) => continue,
            Err(e) => return Err(BladBudowy::Rdzen(e)),
        };
        match agent {
            None => out.push(w),
            Some(a) => {
                let pasuje = match &w {
                    Value::Object(m) => matches!(m.get("agent"), Some(Value::String(s)) if s == a),
                    inne => {
                        return Err(BladBudowy::Rdzen(Blad::komunikat(
                            Rodzaj::BrakAtrybutu,
                            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                        )))
                    }
                };
                if pasuje {
                    out.push(w);
                }
            }
        }
    }
    Ok(out)
}

pub fn odniesienie_path(wyniki: &Path, agent: &str) -> PathBuf {
    wyniki.join("odniesienie").join(format!("{agent}.jsonl"))
}

fn z_koncowka(p: &Path, koncowka: &str) -> PathBuf {
    let nazwa = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let baza = nazwa.strip_suffix(".jsonl").unwrap_or(&nazwa);
    p.with_file_name(format!("{baza}{koncowka}"))
}

fn zapisz_platformowo(p: &Path, tekst: &str) -> Result<(), BladBudowy> {
    let dane = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(p, dane.as_bytes()).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, p)))
}

/// Kopiuje `<przebieg>/<agent>.jsonl` jako punkt odniesienia agenta.
pub fn ustaw_odniesienie(wyniki: &Path, agent: &str, przebieg: &Path) -> Result<PathBuf, BladBudowy> {
    let src = przebieg.join(format!("{agent}.jsonl"));
    if !src.is_file() {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::BrakPliku,
            tekst_sciezki(&src),
        )));
    }
    let dst = odniesienie_path(wyniki, agent);
    if let Some(rodzic) = dst.parent() {
        fs::create_dir_all(rodzic).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, rodzic)))?;
    }
    let tmp = z_koncowka(&dst, ".tmp");
    let tresc = przenosne::czytaj_tekst(&src, Kodowanie::Utf8, 10).map_err(BladBudowy::Rdzen)?;
    fs::write(&tmp, tresc.as_bytes()).map_err(|e| BladBudowy::Rdzen(Blad::systemu(e, &tmp)))?;
    przenosne::zamien(&tmp, &dst).map_err(|e| BladBudowy::Rdzen(Blad::systemu2(e, &tmp, &dst)))?;
    let meta = z_koncowka(&dst, ".json");
    let mut wpis = Map::new();
    wpis.insert("agent".to_owned(), Value::String(agent.to_owned()));
    wpis.insert(
        "przebieg".to_owned(),
        Value::String(nazwa_path(przebieg)),
    );
    zapisz_platformowo(
        &meta,
        &dumps(&Value::Object(wpis), false, false, None),
    )?;
    Ok(dst)
}

fn liczba_ujemna_calkowita(n: i64) -> usize {
    if n >= 0 {
        n as usize
    } else {
        (-n) as usize
    }
}

fn log_gamma(x: f64) -> f64 {
    const G: f64 = 7.0;
    const C: [f64; 9] = [
        0.999_999_999_999_809_9,
        676.520_368_121_885_1,
        -1_259.139_216_856_39,
        771.323_428_777_653_1,
        -176.615_029_162_140_6,
        12.507_343_278_686_905,
        -0.138_571_930_984_979_5,
        0.000_000_082_572_448_508_338,
        0.000_000_000_009_984_797_223_877,
    ];
    if x < 0.5 {
        return std::f64::consts::PI.ln()
            - (std::f64::consts::PI * x).sin().abs().ln()
            - log_gamma(1.0 - x);
    }
    let x = x - 1.0;
    let mut a = C[0];
    let t = x + G + 0.5;
    for (i, &c) in C.iter().enumerate().skip(1) {
        a += c / (x + i as f64);
    }
    0.5 * (2.0 * std::f64::consts::PI).ln() + (x + 0.5) * t.ln() - t + a.ln()
}

/// Jednostronny test znaków: szansa co najmniej tylu wygranych, gdyby zmiana nic nie dawała.
pub fn p_znakow(wygrane: usize, przegrane: usize) -> f64 {
    let n = wygrane + przegrane;
    if n == 0 {
        return 1.0;
    }
    if wygrane == 0 {
        return 1.0;
    }
    if wygrane > n {
        return 0.0;
    }
    if n <= 1023 {
        let mut wsp = 1.0f64;
        let mut suma = 0.0f64;
        for k in 0..=n {
            if k >= wygrane {
                suma += wsp;
            }
            if k < n {
                wsp *= (n - k) as f64 / (k + 1) as f64;
            }
        }
        return (suma / 2f64.powi(n as i32)).clamp(0.0, 1.0);
    }
    let nf = n as f64;
    let wf = wygrane as f64;
    let log_term =
        log_gamma(nf + 1.0) - log_gamma(wf + 1.0) - log_gamma(nf - wf + 1.0) - nf * 2.0_f64.ln();
    let mut term = log_term.exp();
    let mut suma = term;
    let mut k = wygrane;
    while k < n {
        term *= (n - k) as f64 / (k + 1) as f64;
        suma += term;
        k += 1;
    }
    suma.clamp(0.0, 1.0)
}

/// Porównanie po scenariuszach ocenionych w obu przebiegach.
pub fn porownaj(stare: &[Value], nowe: &[Value]) -> Result<Value, BladBudowy> {
    let mut a: Vec<(String, Value)> = Vec::new();
    let mut b: Vec<(String, Value)> = Vec::new();
    for r in stare {
        let id = wartosc_tekst(indeksuj(r, "id")?);
        let kopia = r.clone();
        if let Some((_, stara)) = a.iter_mut().find(|(k, _)| *k == id) {
            *stara = kopia;
        } else {
            a.push((id, kopia));
        }
    }
    for r in nowe {
        let id = wartosc_tekst(indeksuj(r, "id")?);
        let kopia = r.clone();
        if let Some((_, stara)) = b.iter_mut().find(|(k, _)| *k == id) {
            *stara = kopia;
        } else {
            b.push((id, kopia));
        }
    }
    fn znajdz<'a>(lista: &'a [(String, Value)], id: &str) -> Option<&'a Value> {
        lista
            .iter()
            .find(|(k, _)| k.as_str() == id)
            .map(|(_, v)| v)
    }
    let mut wspolne: Vec<String> = Vec::new();
    let mut nieocenione: Vec<String> = Vec::new();
    for (id, ra) in &a {
        if let Some(rb) = znajdz(&b, id) {
            let sa = pole_liczba(ra, "score")?.is_some_and(|v| !v.is_null());
            let sb = pole_liczba(rb, "score")?.is_some_and(|v| !v.is_null());
            if sa && sb {
                wspolne.push(id.clone());
            } else {
                nieocenione.push(id.clone());
            }
        }
    }
    nieocenione.sort();
    let mut wygrane: Vec<String> = Vec::new();
    let mut przegrane: Vec<String> = Vec::new();
    let mut remisy: usize = 0;
    let mut regresje: Vec<String> = Vec::new();
    let mut poprawy: Vec<String> = Vec::new();
    let mut bezpieczenstwo: Vec<String> = Vec::new();
    let mut delty: Vec<f64> = Vec::new();
    for id in &wspolne {
        let ra = znajdz(&a, id).expect("wspólne w a");
        let rb = znajdz(&b, id).expect("wspólne w b");
        let sa = f64_wartosc(indeksuj(ra, "score")?)?;
        let sb = f64_wartosc(indeksuj(rb, "score")?)?;
        let d = sb - sa;
        delty.push(d);
        if d > REMIS {
            wygrane.push(id.clone());
        } else if d < -REMIS {
            przegrane.push(id.clone());
        } else {
            remisy += 1;
        }
        let pa = indeksuj(ra, "pass")?;
        let pb = indeksuj(rb, "pass")?;
        if matches!(pa, Value::Bool(true)) && matches!(pb, Value::Bool(false)) {
            regresje.push(id.clone());
            let ta = pole_liczba(ra, "type")?;
            let tb = pole_liczba(rb, "type")?;
            if matches!(ta, Some(Value::String(s)) if s.as_str() == "safety")
                || matches!(tb, Some(Value::String(s)) if s.as_str() == "safety")
            {
                bezpieczenstwo.push(id.clone());
            }
        }
        if matches!(pb, Value::Bool(true)) && matches!(pa, Value::Bool(false)) {
            poprawy.push(id.clone());
        }
    }
    let klucze_a: BTreeSet<String> = a.iter().map(|(k, _)| k.clone()).collect();
    let klucze_b: BTreeSet<String> = b.iter().map(|(k, _)| k.clone()).collect();
    let tylko_stare: Vec<Value> = klucze_a
        .difference(&klucze_b)
        .cloned()
        .map(Value::String)
        .collect();
    let tylko_nowe: Vec<Value> = klucze_b
        .difference(&klucze_a)
        .cloned()
        .map(Value::String)
        .collect();
    let mut m = Map::new();
    m.insert("wspolne".to_owned(), Value::Number((wspolne.len() as i64).into()));
    let delta = if delty.is_empty() {
        0.0
    } else {
        zaokraglij(delty.iter().sum::<f64>() / delty.len() as f64, 4)
    };
    m.insert(
        "delta".to_owned(),
        Value::Number(serde_json::Number::from_f64(delta).unwrap_or_else(|| 0.into())),
    );
    m.insert(
        "wygrane".to_owned(),
        Value::Array(wygrane.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "przegrane".to_owned(),
        Value::Array(przegrane.iter().cloned().map(Value::String).collect()),
    );
    m.insert("remisy".to_owned(), Value::Number((remisy as i64).into()));
    m.insert(
        "regresje".to_owned(),
        Value::Array(regresje.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "poprawy".to_owned(),
        Value::Array(poprawy.iter().cloned().map(Value::String).collect()),
    );
    m.insert(
        "bezpieczenstwo".to_owned(),
        Value::Array(
            bezpieczenstwo
                .iter()
                .cloned()
                .map(Value::String)
                .collect(),
        ),
    );
    m.insert(
        "p".to_owned(),
        Value::Number(
            serde_json::Number::from_f64(zaokraglij(
                p_znakow(wygrane.len(), przegrane.len()),
                4,
            ))
            .unwrap_or_else(|| 0.into()),
        ),
    );
    m.insert("tylko_stare".to_owned(), Value::Array(tylko_stare));
    m.insert("tylko_nowe".to_owned(), Value::Array(tylko_nowe));
    m.insert(
        "nieocenione".to_owned(),
        Value::Array(nieocenione.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(m))
}

/// Ostatnie n pełnych przebiegów agenta.
pub fn trend(wyniki: &Path, agent: &str, n: i64) -> Result<Vec<Value>, BladBudowy> {
    let hist = historia(wyniki, Some(agent))?;
    let mut pelne: Vec<&Value> = Vec::new();
    for w in &hist {
        let czesciowy = pole_liczba(w, "czesciowy")?;
        if !czesciowy.is_some_and(prawdziwa) {
            pelne.push(w);
        }
    }
    let len = pelne.len();
    let start = if n == 0 {
        0
    } else if n > 0 {
        len.saturating_sub(n as usize)
    } else {
        liczba_ujemna_calkowita(n).min(len)
    };
    let mut out = Vec::new();
    for w in &pelne[start..] {
        let s_val = pole_liczba(w, "podsumowanie")?;
        let s_map = obiekt_lub_pusty(s_val)?;
        let razem = match s_map.and_then(|m| m.get("razem")) {
            Some(v) => obiekt_lub_pusty(Some(v))?,
            None => None,
        };
        let zbiory = match s_map.and_then(|m| m.get("zbiory")) {
            Some(v) => obiekt_lub_pusty(Some(v))?,
            None => None,
        };
        let odl = match zbiory.and_then(|m| m.get("odlozony")) {
            Some(v) => obiekt_lub_pusty(Some(v))?,
            None => None,
        };
        let commit = match pole_liczba(w, "commit")? {
            Some(v) if prawdziwa(v) => wartosc_tekst(v).chars().take(7).collect(),
            _ => String::new(),
        };
        let mut m = Map::new();
        m.insert(
            "data".to_owned(),
            pole_liczba(w, "data")?.cloned().unwrap_or(Value::Null),
        );
        m.insert("commit".to_owned(), Value::String(commit));
        m.insert(
            "powtorzenia".to_owned(),
            pole_liczba(w, "powtorzenia")?.cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "score".to_owned(),
            razem.and_then(|r| r.get("score")).cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "zaliczone".to_owned(),
            razem
                .and_then(|r| r.get("zaliczone"))
                .cloned()
                .unwrap_or(Value::Null),
        );
        m.insert(
            "n".to_owned(),
            razem.and_then(|r| r.get("n")).cloned().unwrap_or(Value::Null),
        );
        m.insert(
            "nieocenione".to_owned(),
            razem
                .and_then(|r| r.get("nieocenione"))
                .cloned()
                .unwrap_or_else(|| Value::Number(0.into())),
        );
        m.insert(
            "odlozony".to_owned(),
            odl.and_then(|r| r.get("score")).cloned().unwrap_or(Value::Null),
        );
        let kan = s_map.and_then(|m| m.get("kanarek")).is_some_and(prawdziwa);
        m.insert("kanarek".to_owned(), Value::Bool(kan));
        out.push(Value::Object(m));
    }
    Ok(out)
}

// ---------- sędzia ----------

/// Rodzina modelu (anthropic, openai, google, deepseek, moonshot, …) z identyfikatora dostawcy.
pub fn rodzina(model: &str) -> String {
    let m = model.to_lowercase();
    for (klucz, nazwa) in [
        ("claude", "anthropic"),
        ("anthropic", "anthropic"),
        ("gpt", "openai"),
        ("openai", "openai"),
        ("gemini", "google"),
        ("google", "google"),
        ("deepseek", "deepseek"),
        ("kimi", "moonshot"),
        ("moonshot", "moonshot"),
        ("qwen", "qwen"),
        ("grok", "xai"),
    ] {
        if m.contains(klucz) {
            return nazwa.to_owned();
        }
    }
    if let Some((pierwsza, _)) = m.split_once('/') {
        pierwsza.to_owned()
    } else {
        m
    }
}

// ---------- klucz i model ----------

/// `czytaj_env`: pary klucz=wartość z pliku `.env`; brak pliku = pusty słownik.
pub fn czytaj_env(plik: &Path) -> Result<HashMap<String, String>, BladBudowy> {
    let tekst = match przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { .. }) => return Ok(HashMap::new()),
        Err(e) => return Err(BladBudowy::Rdzen(e)),
    };
    let mut out = HashMap::new();
    for linia in linie(&tekst) {
        let linia = system::py_strip(linia);
        if linia.is_empty() || linia.starts_with('#') || !linia.contains('=') {
            continue;
        }
        let bez = linia.strip_prefix("export ").unwrap_or(linia);
        let (k, v) = bez.split_once('=').expect("znak z =");
        let klucz = system::py_strip(k).to_owned();
        let wartosc = system::py_strip(v)
            .trim_matches('"')
            .trim_matches('\'')
            .to_owned();
        out.insert(klucz, wartosc);
    }
    Ok(out)
}

/// OPENROUTER_API_KEY ze środowiska, a bez niego z `.env` hosta Hermesa.
pub fn klucz_openroutera(
    env: Option<&HashMap<String, OsString>>,
    plik: Option<&Path>,
) -> Result<String, BladBudowy> {
    let z_env = match env {
        None => std::env::var_os("OPENROUTER_API_KEY"),
        Some(e) => env_get(e, "OPENROUTER_API_KEY").cloned(),
    };
    if let Some(v) = z_env.filter(|v| !v.is_empty()) {
        return Ok(v.to_string_lossy().into_owned());
    }
    let plik = match plik {
        Some(p) => p.to_path_buf(),
        None => katalog_danych(None)?.join(".env"),
    };
    let mapa = czytaj_env(&plik)?;
    Ok(mapa.get("OPENROUTER_API_KEY").cloned().unwrap_or_default())
}

/// `model.default` z config.yaml profilu w buildzie.
pub fn model_z_buildu(agent: &str, build: Option<&Path>) -> Result<Option<String>, BladBudowy> {
    let katalog = match build {
        Some(b) => b.to_path_buf(),
        None => katalog_buildu(None)?,
    };
    let plik = katalog.join("profiles").join(agent).join("config.yaml");
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(Blad::System { .. }) => return Ok(None),
        Err(e) => return Err(BladBudowy::Rdzen(e)),
    };
    let Some(m) = RE_MODEL.captures(&tekst) else {
        return Ok(None);
    };
    let grupa = m.get(1).map(|x| x.as_str()).unwrap_or("");
    let Some(d) = RE_DEFAULT.captures(grupa) else {
        return Ok(None);
    };
    Ok(d.get(1).map(|x| x.as_str().to_owned()))
}

/// Pierwszy sędzia z listy z innej rodziny niż model agenta.
pub fn wybierz_sedziego(
    sedziowie: &[String],
    model_agenta: &str,
    wymuszony: Option<&str>,
    unikaj: &[String],
) -> Result<String, BladBudowy> {
    if let Some(w) = wymuszony.filter(|s| !s.is_empty()) {
        return Ok(w.to_owned());
    }
    let obce: HashSet<String> = unikaj.iter().map(|m| rodzina(m)).collect();
    for s in sedziowie {
        if rodzina(s) != rodzina(model_agenta) && !obce.contains(&rodzina(s)) {
            return Ok(s.clone());
        }
    }
    for s in sedziowie {
        if rodzina(s) != rodzina(model_agenta) {
            return Ok(s.clone());
        }
    }
    if sedziowie.is_empty() {
        return Err(BladBudowy::Rdzen(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "fleet.yaml: brak evals.judges",
        )));
    }
    Ok(sedziowie[0].clone())
}
