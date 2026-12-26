//! Natywne wejście `jarvo skrypt check-pins`: sprawdzenie przypiętych pakietów npm i Python.
//!
//! Port `jarvo skrypt check-pins` (wyrocznia 0a30e08f): argumenty parsuje `jarvo_argumenty::parsuj_skrypt`,
//! JSON `serde_json`, HTTP `jarvo_fundament::siec::Klient`, daty `chrono`. Moduł wypisuje identyczny
//! stdout i stderr oraz zwraca kod wyjścia.

use crate::evals_wyniki::{akcja_pomocy, wypisz_stderr, wypisz_stdout};
use std::cmp::Ordering;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, NaiveDate, NaiveDateTime, Utc};
use regex::{Captures, Regex};

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::Blad;
use jarvo_fundament::json::{
    prawdziwa, repr_wartosci, tekst_pythona, typ_pythona, wartosc_cyfry,
};
use jarvo_fundament::sciezka::{nazwa_path, zlacz_wiele};
use jarvo_fundament::siec::Klient;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;

const OPIS_CLI: &str = r#"Sprawdza przypięte pakiety narzędzi obrazu (npm i Python) względem zasad obrazu Hermesa.

    jarvo skrypt check-pins [--node 26.5.1] [--python 3.12]

Piny Pythona: `infra/python/requirements-*.txt` i wejścia pozostałych locków `infra/python/natywne/wejscia/*.in`.
Czy przypięte wersje istnieją i pasują do obrazu: npm `engines.node` względem Node obrazu (`engine-strict` wywraca
budowę), Python `requires_python` względem venv narzędzi (ManimGX: venv na 3.13). Wiek wersji to tylko informacja: o dodaniu decyduje
przegląd źródła (docs/SOURCES.md, „Przegląd przed dodaniem”), nie liczba dni od wydania.
Kod wyjścia 1 przy problemie. Wymaga dostępu do registry.npmjs.org i pypi.org.
"#;

static RE_ZAKRES: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"(>=|!=|\^|~|>|<=|<)?\s*v?(\d+)(?:\.(\d+))?(?:\.(\d+))?"))
        .expect("wzorzec zakresu wersji")
});
static RE_REQ: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"^\s*([A-Za-z0-9_.-]+)(\[[^\]]+\])?==(\S+)"))
        .expect("wzorzec przypiętej paczki")
});

#[derive(Debug)]
enum BladSkryptu {
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn z_rdzenia(blad: Blad) -> Self {
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }
}

fn wypisz_blad(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
        }
    }
    1
}

fn akcja_opcji(flagi: &[&str], dest: &str, domyslna: &str, pomoc: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": domyslna
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt check-pins",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [{
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(
                    &["--node"],
                    "node",
                    "26.5.1",
                    "wersja Node w obrazie Hermesa (node --version)"
                ),
                akcja_opcji(&["--python"], "python", "3.12", "Python venv narzędzi")
            ]
        }]
    })
}

fn korzen_repo() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return system::pathlib(&v);
    }
    let wyglada = |p: &Path| {
        p.join("fleet.yaml").is_file()
            || p.join("vendor").join("skills.lock.yaml").is_file()
    };
    if let Ok(exe) = std::env::current_exe() {
        for przodek in exe.ancestors().skip(1) {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for przodek in cwd.ancestors() {
            if wyglada(przodek) {
                return system::pathlib(przodek.as_os_str());
            }
        }
        return system::pathlib(cwd.as_os_str());
    }
    PathBuf::from(".")
}

fn attr_error(v: &Value, atrybut: &str) -> BladSkryptu {
    BladSkryptu::wyjatek(
        "AttributeError",
        format!("'{}' object has no attribute '{}'", typ_pythona(v), atrybut),
    )
}

fn jako_obiekt<'a>(v: &'a Value, atrybut: &str) -> Result<&'a Map<String, Value>, BladSkryptu> {
    v.as_object().ok_or_else(|| attr_error(v, atrybut))
}

fn pobierz_klucz<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladSkryptu> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| BladSkryptu::wyjatek("KeyError", format!("'{klucz}'"))),
        Value::Array(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, BladSkryptu> {
    if tekst.starts_with('\u{feff}') {
        return Err(BladSkryptu::wyjatek(
            "JSONDecodeError",
            "Unexpected UTF-8 BOM (decode using utf-8-sig): line 1 column 1 (char 0)",
        ));
    }
    serde_json::from_str::<Value>(tekst).map_err(|e| {
        let pelny = e.to_string();
        let sufiks = format!(" at line {} column {}", e.line(), e.column());
        let komunikat = pelny.strip_suffix(&sufiks).unwrap_or(&pelny);
        BladSkryptu::wyjatek(
            "JSONDecodeError",
            format!("{komunikat}: line {} column {} (char 0)", e.line(), e.column()),
        )
    })
}

fn parsuj_json_bajty(dane: &[u8]) -> Result<Value, BladSkryptu> {
    let dane = dane.strip_prefix(b"\xef\xbb\xbf").unwrap_or(dane);
    serde_json::from_slice::<Value>(dane)
        .map_err(|e| BladSkryptu::wyjatek("JSONDecodeError", e.to_string()))
}

fn pobierz_json(url: &str) -> Result<Value, BladSkryptu> {
    let klient = Klient::z_limitem(Duration::from_secs(30))
        .map_err(|e| BladSkryptu::wyjatek("URLError", format!("<urlopen error {e}>")))?;
    let odp = klient
        .odpowiedz(url, "Python-urllib/3.13", &[], 0)
        .map_err(|tekst| BladSkryptu::wyjatek("URLError", format!("<urlopen error {tekst}>")))?;
    let status = odp.status();
    if status >= 400 {
        let powod = odp.status_text().to_owned();
        return Err(BladSkryptu::wyjatek(
            "HTTPError",
            format!("HTTP Error {status}: {powod}"),
        ));
    }
    let mut dane = Vec::new();
    odp.into_reader()
        .read_to_end(&mut dane)
        .map_err(|e| BladSkryptu::wyjatek("URLError", format!("<urlopen error {e}>")))?;
    parsuj_json_bajty(&dane)
}

fn parsuj_int_py(tekst: &str) -> Option<Liczba> {
    let s = system::py_strip(tekst);
    if s.is_empty() {
        return None;
    }
    let mut znak = 1i8;
    let mut iter = s.chars().peekable();
    match iter.peek().copied() {
        Some('+') => {
            iter.next();
        }
        Some('-') => {
            iter.next();
            znak = -1;
        }
        _ => {}
    }
    let mut cyfry = String::new();
    let mut poprzednia_cyfra = false;
    for c in iter {
        if c == '_' {
            if !poprzednia_cyfra {
                return None;
            }
            poprzednia_cyfra = false;
            continue;
        }
        let cyfra = wartosc_cyfry(c)?;
        cyfry.push(char::from_digit(cyfra, 10)?);
        poprzednia_cyfra = true;
    }
    if cyfry.is_empty() || !poprzednia_cyfra {
        return None;
    }
    let bez = cyfry.trim_start_matches('0');
    if bez.is_empty() {
        return Some(Liczba::zero());
    }
    Some(Liczba {
        znak,
        cyfry: bez.to_owned(),
    })
}

#[derive(Clone, PartialEq, Eq)]
struct Liczba {
    znak: i8,
    cyfry: String,
}

impl Liczba {
    fn zero() -> Self {
        Liczba {
            znak: 0,
            cyfry: "0".to_owned(),
        }
    }

    fn cmp_num(&self, other: &Self) -> Ordering {
        if self.znak != other.znak {
            return self.znak.cmp(&other.znak);
        }
        match self.znak {
            0 => Ordering::Equal,
            1 => {
                let dl = self.cyfry.len().cmp(&other.cyfry.len());
                if dl != Ordering::Equal {
                    dl
                } else {
                    self.cyfry.cmp(&other.cyfry)
                }
            }
            _ => {
                let dl = self.cyfry.len().cmp(&other.cyfry.len());
                let ord = if dl != Ordering::Equal {
                    dl
                } else {
                    self.cyfry.cmp(&other.cyfry)
                };
                ord.reverse()
            }
        }
    }
}

fn porownaj_krotki(a: &[Liczba], b: &[Liczba]) -> Ordering {
    for (x, y) in a.iter().zip(b.iter()) {
        let o = x.cmp_num(y);
        if o != Ordering::Equal {
            return o;
        }
    }
    a.len().cmp(&b.len())
}

fn parsuj_cyfry(caps: &Captures<'_>, grupa: usize) -> Result<Liczba, BladSkryptu> {
    let tekst = caps.get(grupa).map(|m| m.as_str()).unwrap_or("0");
    parsuj_int_py(tekst).ok_or_else(|| {
        BladSkryptu::wyjatek(
            "ValueError",
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(tekst)),
        )
    })
}

fn node_satisfies(spec: Option<&str>, node: &str) -> Result<bool, BladSkryptu> {
    let Some(spec) = spec else {
        return Ok(true);
    };
    if spec.is_empty() {
        return Ok(true);
    }
    let mut have: Vec<Liczba> = Vec::new();
    for czesc in node.split('.') {
        let liczba = parsuj_int_py(czesc).ok_or_else(|| {
            BladSkryptu::wyjatek(
                "ValueError",
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(czesc)),
            )
        })?;
        have.push(liczba);
    }
    for alt in spec.split("||") {
        let alt = system::py_strip(alt);
        let mut ok = true;
        for caps in RE_ZAKRES.captures_iter(alt) {
            let op = caps.get(1).map(|m| m.as_str()).unwrap_or("=");
            let mut parts = Vec::with_capacity(3);
            for grupa in (2..=4).take_while(|&g| caps.get(g).is_some()) {
                parts.push(parsuj_cyfry(&caps, grupa)?);
            }
            // części, których zakres nie podaje, mogą być dowolne: „22” to każde 22.x
            let have = &have[..have.len().min(parts.len())];
            let porzadek = porownaj_krotki(have, &parts);
            let wynik = match op {
                ">=" => porzadek != Ordering::Less,
                ">" => porzadek == Ordering::Greater,
                "<" => porzadek == Ordering::Less,
                "<=" => porzadek != Ordering::Greater,
                "!=" => porzadek != Ordering::Equal,
                "^" => porzadek != Ordering::Less && have[0] == parts[0],
                "~" => {
                    let n = parts.len().min(2);
                    porzadek != Ordering::Less && have.get(..n) == Some(&parts[..n])
                }
                _ => porzadek == Ordering::Equal,
            };
            ok &= wynik;
        }
        if ok {
            return Ok(true);
        }
    }
    Ok(false)
}

fn node_satisfies_value(spec: Option<&Value>, node: &str) -> Result<bool, BladSkryptu> {
    match spec {
        None => Ok(true),
        Some(v) if !prawdziwa(v) => Ok(true),
        Some(Value::String(s)) => node_satisfies(Some(s), node),
        Some(inne) => Err(attr_error(inne, "split")),
    }
}

fn parse_ts(ts: &str) -> Result<DateTime<Utc>, BladSkryptu> {
    let s = ts.replace('Z', "+00:00");
    if let Ok(dt) = DateTime::parse_from_rfc3339(&s) {
        return Ok(dt.with_timezone(&Utc));
    }
    const ZE_STREFA: [&str; 6] = [
        "%Y-%m-%dT%H:%M:%S%.f%:z",
        "%Y-%m-%d %H:%M:%S%.f%:z",
        "%Y-%m-%dT%H:%M:%S%.f%z",
        "%Y-%m-%d %H:%M:%S%.f%z",
        "%Y-%m-%dT%H:%M%:z",
        "%Y-%m-%d %H:%M%:z",
    ];
    for fmt in ZE_STREFA {
        if let Ok(dt) = DateTime::parse_from_str(&s, fmt) {
            return Ok(dt.with_timezone(&Utc));
        }
    }
    const NAIWNE: [&str; 4] = [
        "%Y-%m-%dT%H:%M:%S%.f",
        "%Y-%m-%d %H:%M:%S%.f",
        "%Y-%m-%dT%H:%M",
        "%Y-%m-%d",
    ];
    for fmt in NAIWNE {
        if NaiveDateTime::parse_from_str(&s, fmt).is_ok() || NaiveDate::parse_from_str(&s, fmt).is_ok() {
            return Err(BladSkryptu::wyjatek(
                "TypeError",
                "can't subtract offset-naive and offset-aware datetimes",
            ));
        }
    }
    Err(BladSkryptu::wyjatek(
        "ValueError",
        format!("Invalid isoformat string: {}", system::repr_napisu(&s)),
    ))
}

fn epoch_nanos(dt: &DateTime<Utc>) -> i128 {
    i128::from(dt.timestamp()) * 1_000_000_000 + i128::from(dt.timestamp_subsec_nanos())
}

fn dni_od(now: &DateTime<Utc>, ts: &DateTime<Utc>) -> i64 {
    let roznica = epoch_nanos(now) - epoch_nanos(ts);
    roznica.div_euclid(86_400_000_000_000) as i64
}

/// Pliki z pinami paczek Pythona: locki `requirements-*.txt` i wejścia pozostałych locków z `natywne/wejscia`.
fn pliki_wymagan(repo: &Path) -> Vec<PathBuf> {
    let katalog = zlacz_wiele(repo, &["infra", "python"]);
    let mut out = pliki_wzorca(&katalog, "requirements-", ".txt");
    out.extend(
        pliki_wzorca(&zlacz_wiele(&katalog, &["natywne", "wejscia"]), "", ".in")
            .into_iter()
            .filter(|p| !katalog.join(format!("requirements-{}.txt", nazwa_path(&p.with_extension("")))).is_file()),
    );
    out
}

fn pliki_wzorca(katalog: &Path, poczatek: &str, koniec: &str) -> Vec<PathBuf> {
    let mut out = Vec::new();
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return out;
    };
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name();
        let mut nazwa = nazwa.to_string_lossy();
        if cfg!(windows) {
            nazwa = nazwa.to_lowercase().into();
        }
        if nazwa.strip_prefix(poczatek).is_some_and(|reszta| reszta.ends_with(koniec)) {
            out.push(system::pathlib(wpis.path().as_os_str()));
        }
    }
    out.sort_by_cached_key(|p| system::normcase(p.file_name().unwrap_or_default()));
    out
}

fn check_python(python: &str, now: DateTime<Utc>, repo: &Path) -> Result<i64, BladSkryptu> {
    let mut bad = 0i64;
    for req in pliki_wymagan(repo) {
        let req_nazwa = nazwa_path(&req);
        let tekst = przenosne::czytaj_tekst(&req, Kodowanie::Utf8, 10).map_err(BladSkryptu::z_rdzenia)?;
        for linia in linie(&tekst) {
            let Some(caps) = RE_REQ.captures(linia) else {
                continue;
            };
            let name = caps.get(1).map(|m| m.as_str()).unwrap_or("");
            let ver = caps.get(3).map(|m| m.as_str()).unwrap_or("");
            let url = format!("https://pypi.org/pypi/{name}/json");
            let data = pobierz_json(&url)?;
            let releases = pobierz_klucz(&data, "releases")?;
            let releases_obj = jako_obiekt(releases, "get")?;
            let files: Vec<&Value> = match releases_obj.get(ver) {
                None => Vec::new(),
                Some(v) if !prawdziwa(v) => Vec::new(),
                Some(Value::Array(lista)) => lista.iter().collect(),
                Some(inne) => {
                    return Err(BladSkryptu::wyjatek(
                        "TypeError",
                        format!("'{}' object is not subscriptable", typ_pythona(inne)),
                    ));
                }
            };
            if files.is_empty() {
                let info = pobierz_klucz(&data, "info")?;
                let wersja = pobierz_klucz(info, "version")?;
                wypisz_stdout(&format!(
                    "✗ {req_nazwa}: {name}=={ver} nie istnieje (najnowsza {})\n",
                    tekst_pythona(wersja)
                ));
                bad += 1;
                continue;
            }
            let mut min_ts: Option<DateTime<Utc>> = None;
            let mut req_py: Option<&Value> = None;
            for f in files.iter().copied() {
                let obj = jako_obiekt(f, "get")?;
                let ts_val = pobierz_klucz(f, "upload_time_iso_8601")?;
                let ts_tekst = match ts_val {
                    Value::String(s) => s.as_str(),
                    inne => return Err(attr_error(inne, "replace")),
                };
                let dt = parse_ts(ts_tekst)?;
                if min_ts.as_ref().is_none_or(|m| epoch_nanos(&dt) < epoch_nanos(m)) {
                    min_ts = Some(dt);
                }
                if req_py.is_none()
                    && let Some(v) = obj.get("requires_python")
                        && prawdziwa(v) {
                            req_py = Some(v);
                        }
            }
            let min_ts = min_ts.ok_or_else(|| BladSkryptu::wyjatek("ValueError", "min() arg is an empty sequence"))?;
            let age = dni_od(&now, &min_ts);
            let py = if req_nazwa == "requirements-manimgx.txt" {
                "3.13"
            } else {
                python
            };
            let py_ok = match req_py {
                None => true,
                Some(Value::String(s)) => {
                    let zamienione = s.replace(',', " ");
                    node_satisfies(Some(&zamienione), &format!("{py}.0"))?
                }
                Some(inne) => return Err(attr_error(inne, "replace")),
            };
            let mut uwagi: Vec<String> = Vec::new();
            if !py_ok {
                let req_py_repr = req_py.map(repr_wartosci).unwrap_or_else(|| "None".to_owned());
                uwagi.push(format!("requires_python {req_py_repr} nie obejmuje {py}"));
                bad += 1;
            }
            let mark = if py_ok { "✓" } else { "✗" };
            let mut linia_out = format!("{mark} {req_nazwa}: {name}=={ver}: {age} dni");
            if !uwagi.is_empty() {
                linia_out.push_str(&format!("  → {}", uwagi.join("; ")));
            }
            wypisz_stdout(&format!("{linia_out}\n"));
        }
    }
    Ok(bad)
}

fn uruchom_wewnetrznie(node: &str, python: &str) -> Result<i32, BladSkryptu> {
    let repo = korzen_repo();
    let pkg = zlacz_wiele(&repo, &["infra", "node", "package.json"]);
    let tekst = przenosne::czytaj_tekst(&pkg, Kodowanie::Utf8, 10).map_err(BladSkryptu::z_rdzenia)?;
    let wartosc = parsuj_json(&tekst)?;
    let deps_val = pobierz_klucz(&wartosc, "dependencies")?;
    let deps = jako_obiekt(deps_val, "items")?;
    let now = Utc::now();
    let mut bad = 0i64;
    for (name, ver_val) in deps {
        let ver_tekst = tekst_pythona(ver_val);
        let ver_klucz = ver_val.as_str();
        let url = format!("https://registry.npmjs.org/{}", name.replace('/', "%2F"));
        let data = pobierz_json(&url)?;
        let data_obj = jako_obiekt(&data, "get")?;
        let published = match data_obj.get("time") {
            None => None,
            Some(Value::Object(czas)) => ver_klucz.and_then(|v| czas.get(v)),
            Some(inne) => return Err(attr_error(inne, "get")),
        };
        let published = match published {
            Some(v) if prawdziwa(v) => v,
            _ => {
                wypisz_stdout(&format!("✗ {name}@{ver_tekst}: brak takiej wersji\n"));
                bad += 1;
                continue;
            }
        };
        let ts_tekst = match published {
            Value::String(s) => s.as_str(),
            inne => return Err(attr_error(inne, "replace")),
        };
        let published_dt = parse_ts(ts_tekst)?;
        let age = dni_od(&now, &published_dt);
        let versions = pobierz_klucz(&data, "versions")?;
        let versions_obj = jako_obiekt(versions, "get")?;
        let wpis_wersji = ver_klucz.and_then(|v| versions_obj.get(v));
        let engines_wpis = match wpis_wersji {
            None => None,
            Some(Value::Object(mapa)) => mapa.get("engines").cloned(),
            Some(inne) => return Err(attr_error(inne, "get")),
        };
        let engines_val: Option<&Value> = match &engines_wpis {
            None => None,
            Some(v) if !prawdziwa(v) => None,
            Some(Value::Object(mapa)) => mapa.get("node"),
            Some(inne) => return Err(attr_error(inne, "get")),
        };
        let eng_ok = node_satisfies_value(engines_val, node)?;
        let mut problems: Vec<String> = Vec::new();
        if !eng_ok {
            let engines_repr = engines_val.map(repr_wartosci).unwrap_or_else(|| "None".to_owned());
            problems.push(format!("engines.node {engines_repr} nie obejmuje Node {node}"));
        }
        let mark = if problems.is_empty() { "✓" } else { "✗" };
        if !problems.is_empty() {
            bad += 1;
        }
        let mut linia = format!("{mark} {name}@{ver_tekst}: {age} dni");
        if !problems.is_empty() {
            linia.push_str(&format!("  → {}", problems.join("; ")));
        }
        wypisz_stdout(&format!("{linia}\n"));
    }
    wypisz_stdout(&format!(
        "Piny npm: {}/{} OK\n",
        deps.len() as i64 - bad,
        deps.len()
    ));
    let bad_py = check_python(python, now, &repo)?;
    Ok(if bad + bad_py != 0 { 1 } else { 0 })
}

/// Uruchamia `jarvo skrypt check-pins` z argumentami `argv` (bez nazwy skryptu); `prog` to `jarvo skrypt check-pins`.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {blad}\n",
                nazwa_wyjatku_rdzenia(&blad)
            ));
            return 1;
        }
    };
    let node = pola
        .get("node")
        .and_then(Value::as_str)
        .unwrap_or("26.5.1")
        .to_owned();
    let python = pola
        .get("python")
        .and_then(Value::as_str)
        .unwrap_or("3.12")
        .to_owned();
    match uruchom_wewnetrznie(&node, &python) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}

#[cfg(test)]
mod testy {
    use super::{node_satisfies, pliki_wymagan};
    use std::path::Path;

    /// Piny narzędzi Pythona żyją w wejściach locków; paczka z własnym `requirements-*.txt` jest sprawdzana raz.
    #[test]
    fn piny_pythona_z_lockow_i_ich_wejsc() {
        let repo = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
        let nazwy: Vec<String> = pliki_wymagan(&repo)
            .iter()
            .map(|p| p.file_name().unwrap().to_string_lossy().into_owned())
            .collect();
        for nazwa in ["requirements-manimgx.txt", "requirements-ocr.txt", "narzedzia.in", "rembg.in", "docling-cpu.in"] {
            assert!(nazwy.iter().any(|n| n == nazwa), "{nazwa}: {nazwy:?}");
        }
        for nazwa in ["manimgx.in", "ocr.in", "narzedzia.wyklucz"] {
            assert!(!nazwy.iter().any(|n| n == nazwa), "{nazwa}: {nazwy:?}");
        }
    }

    #[test]
    fn zakres_bez_minor_obejmuje_cala_wersje_glowna() {
        let pasuje = |zakres: &str, node: &str| node_satisfies(Some(zakres), node).unwrap_or(false);
        for (zakres, node, wynik) in [
            ("22 || 24 || 26", "26.5.1", true),
            ("22 || 24", "26.5.1", false),
            ("22", "22.0.0", true),
            ("~26", "26.5.1", true),
            ("26.5", "26.5.1", true),
            ("26.4", "26.5.1", false),
            ("<=26", "26.5.1", true),
            (">26", "26.5.1", false),
            (">=22 <26", "26.5.1", false),
            ("^20.19.0 || >=22.12.0", "26.5.1", true),
            ("^26.6", "26.5.1", false),
            ("~26.5.1", "26.5.9", true),
            ("~26.4.0", "26.5.1", false),
            ("!=26.5.1", "26.5.1", false),
        ] {
            assert_eq!(pasuje(zakres, node), wynik, "{node} wobec {zakres}");
        }
    }
}
