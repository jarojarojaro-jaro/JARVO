//! Natywne wejście `jarvo skrypt audit` (profil `jarvo-web`): audyt strony (Lighthouse, axe-core, linkinator,
//! seo_check, security_check, zrzuty).
//!
//! Wspólne funkcje z `jarvo skrypt brand_extract` (Chrome z systemu, piaskownica, narzędzia npm) są tutaj; polecenia
//! zależne (`seo_check`, `security_check`) wołamy tą samą binarką (`std::env::current_exe` + `skrypt NAZWA`),
//! bez Pythona. Wypisujemy te same teksty na stdout i stderr oraz zwracamy kod wyjścia jak `sys.exit(main())`.

pub(crate) use jarvo_fundament::wspolne::{jako_posix};
use crate::sources::{wypisz_stderr, wypisz_stdout};
use crate::wydanie::{wypisz_blad};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz};
use jarvo_narzedzia::profiles_eksperyment::parsuj_json_bajtow;
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_fundament::przenosne;

const KODY_CHWILOWE: [i64; 8] = [0, 408, 425, 429, 500, 502, 503, 504];
const PONOWNIE_MAKS: usize = 60;
const PONOWNIE_CZAS_S: f64 = 150.0;
const UA: &str = "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/131.0 Safari/537.36 Jarvo-audyt";
const BRAK_CHROME: &str = "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.";

/// `utf8()` z oryginału: w Ruście strumienie są zawsze UTF-8.
pub(crate) fn utf8() {}

/// Katalog `profiles/jarvo-web/scripts` (HERE skryptu): `JARVO_REPO`, obok programu albo w katalogu bieżącym.
pub(crate) fn katalog_skryptow_web() -> PathBuf {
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
        let p = zlacz(korzen, "profiles/jarvo-web/scripts");
        if p.is_dir() {
            if let Ok(real) = jarvo_fundament::system::realpath(p.as_os_str()) {
                return jarvo_fundament::system::pathlib(real.as_os_str());
            }
            return p;
        }
    }
    PathBuf::from("profiles/jarvo-web/scripts")
}

/// `chrome_path()`: Chrome skryptów z `CHROME_PATH`.
pub(crate) fn chrome_path() -> Option<String> {
    std::env::var_os("CHROME_PATH")
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().into_owned())
}

/// `brak_chrome()`: zdanie z `JARVO_CHROME_BRAK` albo komunikat domyślny.
pub(crate) fn brak_chrome() -> String {
    std::env::var_os("JARVO_CHROME_BRAK")
        .filter(|v| !v.is_empty())
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_else(|| BRAK_CHROME.to_owned())
}

/// `bez_piaskownicy(platforma)`: `--no-sandbox` tylko na Linuksie jako root, w kontenerze albo z zakazem
/// przestrzeni nazw użytkownika bez profilu AppArmor.
pub(crate) fn bez_piaskownicy(platforma: Option<&str>) -> bool {
    let domyslna = if cfg!(windows) {
        "win32"
    } else if cfg!(target_os = "macos") {
        "darwin"
    } else {
        std::env::consts::OS
    };
    let platforma = platforma.filter(|p| !p.is_empty()).unwrap_or(domyslna);
    if !platforma.starts_with("linux") {
        return false;
    }
    if jarvo_logika_instalacji::autostart::uid() == 0 || Path::new("/.dockerenv").exists() {
        return true;
    }
    if let Ok(dane) = fs::read("/proc/1/cgroup")
        && String::from_utf8_lossy(&dane).contains("docker")
    {
        return true;
    }
    if let Ok(dane) = fs::read("/proc/sys/kernel/apparmor_restrict_unprivileged_userns") {
        let tekst = String::from_utf8_lossy(&dane);
        return jarvo_fundament::system::py_strip(&tekst) == "1";
    }
    false
}

/// `flagi_chrome()`: wspólne flagi Chrome dla Lighthouse.
pub(crate) fn flagi_chrome() -> String {
    let mut flagi = vec!["--headless=new"];
    if bez_piaskownicy(None) {
        flagi.push("--no-sandbox");
    }
    flagi.push("--disable-gpu");
    flagi.join(" ")
}

/// `katalog_paczki(pakiet)`: katalog paczki npm z `NODE_PATH`.
fn katalog_paczki(pakiet: &str) -> Option<PathBuf> {
    let node_path = std::env::var_os("NODE_PATH")?;
    let tekst = node_path.to_string_lossy();
    let separator = if cfg!(windows) { ';' } else { ':' };
    for katalog in tekst.split(separator).filter(|k| !k.is_empty()) {
        let p = zlacz(Path::new(katalog), pakiet);
        if zlacz(&p, "package.json").is_file() {
            return Some(p);
        }
    }
    None
}

/// `program_npm(pakiet, nazwa)`: `[node, skrypt bin z package.json]` paczki z `NODE_PATH`; zapas: program z PATH.
pub(crate) fn program_npm(pakiet: &str, nazwa: Option<&str>) -> Option<Vec<String>> {
    let nazwa = nazwa.unwrap_or(pakiet);
    let node = jarvo_fundament::system::ktory(OsStr::new("node"), None);
    let katalog = katalog_paczki(pakiet);
    if let (Some(node), Some(katalog)) = (node, katalog) {
        let package_json = zlacz(&katalog, "package.json");
        let bin = przenosne::czytaj_tekst(&package_json, przenosne::Kodowanie::Utf8, 10)
            .ok()
            .and_then(|tekst| serde_json::from_str::<serde_json::Value>(&tekst).ok())
            .and_then(|dane| dane.get("bin").cloned());
        let skrypt = match bin {
            Some(serde_json::Value::String(s)) => Some(s),
            Some(serde_json::Value::Object(mapa)) => {
                mapa.get(nazwa).and_then(serde_json::Value::as_str).map(str::to_owned)
            }
            _ => None,
        };
        if let Some(skrypt) = skrypt.filter(|s| !s.is_empty()) {
            let plik = zlacz(&katalog, &skrypt);
            if plik.is_file() {
                return Some(vec![
                    node.to_string_lossy().into_owned(),
                    tekst_sciezki(&plik),
                ]);
            }
        }
    }
    jarvo_fundament::system::ktory(OsStr::new(nazwa), None)
        .map(|sciezka| vec![sciezka.to_string_lossy().into_owned()])
}

/// `urllib.parse.urlsplit(url).hostname`: nazwa hosta bez portu i danych logowania, małymi literami.
fn urlsplit_hostname(url: &str) -> Option<String> {
    let tekst: String = url
        .chars()
        .skip_while(|c| u32::from(*c) <= 0x20)
        .filter(|c| !matches!(c, '\t' | '\r' | '\n'))
        .collect();
    let mut reszta = tekst.as_str();
    if let Some(i) = reszta.find(':')
        && i > 0 {
            let kandydat = &reszta[..i];
            if kandydat.chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && kandydat
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.'))
            {
                reszta = &reszta[i + 1..];
            }
        }
    let po = reszta.strip_prefix("//")?;
    let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
    let netloc = &po[..koniec];
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let host = if let Some(rest) = hostinfo.strip_prefix('[') {
        rest.split_once(']').map_or(rest, |(h, _)| h)
    } else {
        hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
    };
    Some(host.to_lowercase())
}

/// `tryb_bezpieczenstwa(url)`: `url` tylko na podglądzie (localhost/127.0.0.1/::1), produkcja: `naglowki`.
fn tryb_bezpieczenstwa(url: &str) -> &'static str {
    match urlsplit_hostname(url).as_deref() {
        Some("localhost" | "127.0.0.1" | "::1") => "url",
        _ => "naglowki",
    }
}

fn parsuj_float(tekst: &str) -> Option<f64> {
    let tekst = jarvo_fundament::system::py_strip(tekst);
    if tekst.is_empty() {
        return None;
    }
    tekst.parse::<f64>().ok()
}

/// `_kod_http(url, timeout)`: `(kod HTTP, Retry-After w sekundach)`; `0` = brak odpowiedzi.
fn kod_http(url: &str, timeout: f64) -> (i64, f64) {
    let limit = Duration::from_secs_f64(if timeout.is_finite() && timeout > 0.0 {
        timeout
    } else {
        0.0
    });
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(limit)
        .timeout_read(limit)
        .timeout_write(limit)
        .redirects(10)
        .build();
    match agent
        .get(url)
        .set("User-Agent", UA)
        .set("Accept", "text/html,*/*;q=0.8")
        .call()
    {
        Ok(odpowiedz) => (i64::from(odpowiedz.status()), 0.0),
        Err(ureq::Error::Status(kod, odpowiedz)) => {
            let po = odpowiedz
                .header("Retry-After")
                .and_then(parsuj_float)
                .unwrap_or(0.0);
            (i64::from(kod), po)
        }
        Err(_) => (0, 0.0),
    }
}

fn kod_chwilowy(x: &serde_json::Value) -> bool {
    let Some(status) = x.get("status") else {
        return true;
    };
    if !prawdziwa(status) {
        return true;
    }
    match status {
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return KODY_CHWILOWE.contains(&i);
            }
            n.as_f64()
                .is_some_and(|f| KODY_CHWILOWE.iter().any(|&k| f == k as f64))
        }
        serde_json::Value::Bool(true) => KODY_CHWILOWE.contains(&1),
        _ => false,
    }
}

fn url_linku(x: &serde_json::Value) -> String {
    match x.get("url") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

fn czeka(sekundy: f64) {
    if sekundy.is_finite() && sekundy > 0.0 {
        std::thread::sleep(Duration::from_secs_f64(sekundy));
    }
}

/// `sprawdz_ponownie(linki)`: linki BROKEN z kodem chwilowym pytane drugi raz po kolei; zwraca liczbę zmienionych.
fn sprawdz_ponownie(linki: &mut [serde_json::Value]) -> usize {
    let start = Instant::now();
    let koniec = Duration::from_secs_f64(PONOWNIE_CZAS_S);
    let do_sprawdzenia: Vec<usize> = linki
        .iter()
        .enumerate()
        .filter(|(_, x)| {
            if x.get("state").and_then(serde_json::Value::as_str) != Some("BROKEN") || !kod_chwilowy(x) {
                return false;
            }
            let url = url_linku(x);
            url.starts_with("http://") || url.starts_with("https://")
        })
        .map(|(i, _)| i)
        .take(PONOWNIE_MAKS)
        .collect();
    let liczba = do_sprawdzenia.len();
    for idx in do_sprawdzenia {
        let pierwszy = match linki[idx].get("status") {
            Some(v) if prawdziwa(v) => v.clone(),
            _ => serde_json::Value::from(0),
        };
        if let Some(serde_json::Value::Object(mapa)) = linki.get_mut(idx) {
            mapa.insert("pierwszy_status".to_owned(), pierwszy);
        }
        if start.elapsed() >= koniec {
            if let Some(serde_json::Value::Object(mapa)) = linki.get_mut(idx) {
                mapa.insert("state".to_owned(), serde_json::Value::String("NIESPRAWDZONY".to_owned()));
            }
            continue;
        }
        let url = url_linku(&linki[idx]);
        let mut kod = 0i64;
        for proba in 0..3 {
            let (nowy, po) = kod_http(&url, 20.0);
            kod = nowy;
            if !KODY_CHWILOWE.contains(&kod) || start.elapsed() >= koniec {
                break;
            }
            let pauza = po.max(1.5 * (proba as f64 + 2.0)).min(10.0);
            czeka(pauza);
        }
        let stan = if kod > 0 && kod < 400 {
            "OK"
        } else if KODY_CHWILOWE.contains(&kod) {
            "NIESPRAWDZONY"
        } else {
            "BROKEN"
        };
        if let Some(serde_json::Value::Object(mapa)) = linki.get_mut(idx) {
            mapa.insert("status".to_owned(), serde_json::Value::from(kod));
            mapa.insert("state".to_owned(), serde_json::Value::String(stan.to_owned()));
        }
        czeka(1.5);
    }
    liczba
}

fn czytaj_json_plik(p: &Path) -> Result<serde_json::Value, Blad> {
    let dane = przenosne::czytaj(p, 10)?;
    parsuj_json_bajtow(&dane)
}

fn czytaj_json_opcjonalnie(p: &Path) -> Option<serde_json::Value> {
    match czytaj_json_plik(p) {
        Ok(serde_json::Value::Null) | Err(_) => None,
        Ok(v) => Some(v),
    }
}

struct Audyt {
    out: PathBuf,
    status: Vec<(String, String)>,
}

impl Audyt {
    fn nowy(out: PathBuf) -> Self {
        Self {
            out,
            status: Vec::new(),
        }
    }

    fn ustaw(&mut self, nazwa: &str, wartosc: String) {
        if let Some((_, stary)) = self.status.iter_mut().find(|(n, _)| n == nazwa) {
            *stary = wartosc;
        } else {
            self.status.push((nazwa.to_owned(), wartosc));
        }
    }

    fn start(&mut self, nazwa: &str, jest: bool) -> bool {
        wypisz_stderr(&format!("▶ {nazwa}\n"));
        if !jest {
            self.ustaw(
                nazwa,
                "brak programu (NODE_PATH bez paczki npm albo brak node)".to_owned(),
            );
        }
        jest
    }

    fn run(&mut self, nazwa: &str, argv: Option<Vec<String>>) -> Result<(), Blad> {
        let Some(argv) = argv else {
            self.start(nazwa, false);
            return Ok(());
        };
        self.start(nazwa, true);
        let log = zlacz(&self.out, &format!("{nazwa}.log"));
        let wynik = (|| -> Result<i32, Blad> {
            let plik = File::create(&log).map_err(|e| Blad::systemu(e, &log))?;
            let blad_pliku = plik.try_clone().map_err(|e| Blad::systemu(e, &log))?;
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::from(blad_pliku))
                .stderr(Stdio::from(plik));
            let status = cmd
                .status()
                .map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
            Ok(proces::kod(status))
        })();
        let kod = match wynik {
            Ok(k) => k,
            Err(blad) => {
                let tekst = format!("{}: {blad}\n", argv[0]);
                let _ = profiles_mobile_lib::zapisz(&log, &tekst);
                127
            }
        };
        let status = if kod == 0 {
            "ok".to_owned()
        } else {
            format!("błąd (zob. {})", jako_posix(&log))
        };
        self.ustaw(nazwa, status);
        Ok(())
    }

    fn run_findings(
        &mut self,
        nazwa: &str,
        argv: Option<Vec<String>>,
        kopia: Option<&str>,
    ) -> Result<(), Blad> {
        let Some(argv) = argv else {
            self.start(nazwa, false);
            return Ok(());
        };
        self.start(nazwa, true);
        let log = zlacz(&self.out, &format!("{nazwa}.log"));
        let err = zlacz(&self.out, &format!("{nazwa}.err"));
        let wynik = (|| -> Result<i32, Blad> {
            let f_out = File::create(&log).map_err(|e| Blad::systemu(e, &log))?;
            let f_err = File::create(&err).map_err(|e| Blad::systemu(e, &err))?;
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..])
                .stdin(Stdio::null())
                .stdout(Stdio::from(f_out))
                .stderr(Stdio::from(f_err));
            let status = cmd
                .status()
                .map_err(|e| Blad::systemu(e, Path::new(&argv[0])))?;
            Ok(proces::kod(status))
        })();
        let kod = match wynik {
            Ok(k) => k,
            Err(blad) => {
                let tekst = format!("{}: {blad}\n", argv[0]);
                let _ = profiles_mobile_lib::zapisz(&err, &tekst);
                127
            }
        };
        if kod == 0 {
            self.ustaw(nazwa, "ok".to_owned());
        } else if kod == 1 && czytaj_json_opcjonalnie(&log).is_some() {
            self.ustaw(nazwa, "ok (są znaleziska)".to_owned());
        } else {
            self.ustaw(
                nazwa,
                format!("błąd (zob. {}, {})", jako_posix(&log), jako_posix(&err)),
            );
        }
        if let Some(kopia) = kopia
            && log.is_file()
        {
            let cel = zlacz(&self.out, kopia);
            let dane = przenosne::czytaj(&log, 10)?;
            fs::write(&cel, &dane).map_err(|e| Blad::systemu(e, &cel))?;
        }
        Ok(())
    }
}

fn pole<'a>(v: &'a serde_json::Value, klucz: &str) -> Result<Option<&'a serde_json::Value>, Blad> {
    match v {
        serde_json::Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn wartosc_liczbowa(v: &serde_json::Value) -> Option<f64> {
    match v {
        serde_json::Value::Number(n) => n.as_f64(),
        serde_json::Value::Bool(true) => Some(1.0),
        serde_json::Value::Bool(false) => Some(0.0),
        _ => None,
    }
}

fn round_python_wartosc(v: &serde_json::Value) -> i64 {
    if !prawdziwa(v) {
        return 0;
    }
    match v {
        serde_json::Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else {
                n.as_f64().map_or(0, |f| f.round_ties_even() as i64)
            }
        }
        serde_json::Value::Bool(true) => 1,
        _ => 0,
    }
}

fn blad_attr(v: &serde_json::Value, atrybut: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{atrybut}'", typ_pythona(v)),
    )
}

fn podsumowanie(out: &Path) -> Result<serde_json::Value, Blad> {
    use serde_json::{Map, Value};
    let mut summary = Map::new();
    summary.insert("lighthouse".to_owned(), Value::Object(Map::new()));
    summary.insert("axe".to_owned(), Value::Null);
    summary.insert("links".to_owned(), Value::Null);
    summary.insert("seo".to_owned(), Value::Null);
    summary.insert("security".to_owned(), Value::Null);
    summary.insert("screenshots".to_owned(), Value::Null);
    let puste = Value::Object(Map::new());
    let mut lighthouse = Map::new();
    for ff in ["mobile", "desktop"] {
        let plik = zlacz(out, &format!("lighthouse-{ff}.report.json"));
        let Some(d) = czytaj_json_opcjonalnie(&plik) else {
            continue;
        };
        let Some(d_obj) = d.as_object() else {
            continue;
        };
        let categories_val = d_obj.get("categories").unwrap_or(&puste);
        let Some(categories_obj) = categories_val.as_object() else {
            return Err(blad_attr(categories_val, "items"));
        };
        let mut cats = Map::new();
        for (k, v) in categories_obj {
            let score = v
                .get("score")
                .and_then(wartosc_liczbowa)
                .unwrap_or(0.0);
            cats.insert(k.clone(), Value::from((score * 100.0).round_ties_even() as i64));
        }
        let audits_val = d_obj.get("audits").unwrap_or(&puste);
        let Some(audits_obj) = audits_val.as_object() else {
            return Err(blad_attr(audits_val, "get"));
        };
        let mut vit = Map::new();
        for k in [
            "largest-contentful-paint",
            "cumulative-layout-shift",
            "total-blocking-time",
            "first-contentful-paint",
        ] {
            let val = audits_obj
                .get(k)
                .and_then(Value::as_object)
                .and_then(|m| m.get("displayValue"))
                .cloned()
                .unwrap_or(Value::Null);
            vit.insert(k.to_owned(), val);
        }
        let mut tpa_val = Value::Object(Map::new());
        for k in ["third-parties-insight", "third-party-summary"] {
            if let Some(v) = audits_obj.get(k)
                && prawdziwa(v)
            {
                tpa_val = v.clone();
                break;
            }
        }
        let Some(tpa_obj) = tpa_val.as_object() else {
            return Err(blad_attr(&tpa_val, "get"));
        };
        let details_val = tpa_obj
            .get("details")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Object(Map::new()));
        let Some(details_obj) = details_val.as_object() else {
            return Err(blad_attr(&details_val, "get"));
        };
        let items_val = details_obj
            .get("items")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::Array(Vec::new()));
        let Some(items) = items_val.as_array() else {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(&items_val)),
            ));
        };
        let mut firmy: Vec<(Value, i64, i64)> = Vec::new();
        for i in items {
            let Some(i_obj) = i.as_object() else {
                return Err(blad_attr(i, "get"));
            };
            let firma = match i_obj.get("entity") {
                Some(Value::Object(mapa)) => mapa.get("text").cloned().unwrap_or(Value::Null),
                Some(v) => v.clone(),
                None => Value::Null,
            };
            let transfer = i_obj
                .get("transferSize")
                .and_then(wartosc_liczbowa)
                .unwrap_or(0.0);
            let kb = (transfer / 1024.0).round_ties_even() as i64;
            let watek = match i_obj.get("mainThreadTime").or_else(|| i_obj.get("blockingTime")) {
                Some(v) => round_python_wartosc(v),
                None => 0,
            };
            firmy.push((firma, kb, watek));
        }
        firmy.sort_by(|a, b| b.2.cmp(&a.2).then(b.1.cmp(&a.1)));
        let kb_sum: i64 = firmy.iter().map(|x| x.1).sum();
        let watek_sum: i64 = firmy.iter().map(|x| x.2).sum();
        let firmy_val: Vec<Value> = firmy
            .iter()
            .take(5)
            .map(|(firma, kb, watek)| {
                let mut m = Map::new();
                m.insert("firma".to_owned(), firma.clone());
                m.insert("kb".to_owned(), Value::from(*kb));
                m.insert("watek_ms".to_owned(), Value::from(*watek));
                Value::Object(m)
            })
            .collect();
        let mut trzecie = Map::new();
        trzecie.insert("kb".to_owned(), Value::from(kb_sum));
        trzecie.insert("watek_ms".to_owned(), Value::from(watek_sum));
        trzecie.insert("firmy".to_owned(), Value::Array(firmy_val));
        let tbw_val = audits_obj.get("total-byte-weight").unwrap_or(&puste);
        let Some(tbw_obj) = tbw_val.as_object() else {
            return Err(blad_attr(tbw_val, "get"));
        };
        let bajty = tbw_obj
            .get("numericValue")
            .and_then(wartosc_liczbowa)
            .unwrap_or(0.0);
        let strona_kb = (bajty / 1024.0).round_ties_even() as i64;
        let mut sekcja = Map::new();
        sekcja.insert("scores".to_owned(), Value::Object(cats));
        sekcja.insert("vitals".to_owned(), Value::Object(vit));
        sekcja.insert("strona_kb".to_owned(), Value::from(strona_kb));
        sekcja.insert("firmy_trzecie".to_owned(), Value::Object(trzecie));
        lighthouse.insert(ff.to_owned(), Value::Object(sekcja));
    }
    summary.insert("lighthouse".to_owned(), Value::Object(lighthouse));

    for (klucz, plik) in [
        ("axe", "axe.json"),
        ("seo", "seo.json"),
        ("security", "security.json"),
        ("screenshots", "screenshots/screenshots.json"),
    ] {
        let f = zlacz(out, plik);
        if !f.exists() {
            continue;
        }
        let wynik = (|| -> Result<Value, String> {
            let d = czytaj_json_plik(&f).map_err(|e| e.to_string())?;
            match klucz {
                "axe" => Ok(pole(&d, "by_impact").map_err(|e| e.to_string())?.cloned().unwrap_or(Value::Null)),
                "seo" => Ok(pole(&d, "summary").map_err(|e| e.to_string())?.cloned().unwrap_or(Value::Null)),
                "security" => Ok(pole(&d, "podsumowanie")
                    .map_err(|e| e.to_string())?
                    .cloned()
                    .unwrap_or(Value::Null)),
                _ => {
                    let results_val = pole(&d, "results")
                        .map_err(|e| e.to_string())?
                        .cloned()
                        .unwrap_or_else(|| Value::Array(Vec::new()));
                    let Some(results) = results_val.as_array() else {
                        return Err(format!(
                            "'{}' object is not iterable",
                            typ_pythona(&results_val)
                        ));
                    };
                    let mut lista = Vec::new();
                    for r in results {
                        let Some(obj) = r.as_object() else {
                            return Err(format!(
                                "'{}' object is not subscriptable",
                                typ_pythona(r)
                            ));
                        };
                        let width = obj
                            .get("width")
                            .cloned()
                            .ok_or_else(|| "'width'".to_owned())?;
                        let horizontal = obj
                            .get("horizontal_scroll")
                            .cloned()
                            .ok_or_else(|| "'horizontal_scroll'".to_owned())?;
                        let mut m = Map::new();
                        m.insert("width".to_owned(), width);
                        m.insert("horizontal_scroll".to_owned(), horizontal);
                        lista.push(Value::Object(m));
                    }
                    Ok(Value::Array(lista))
                }
            }
        })();
        match wynik {
            Ok(v) => {
                summary.insert(klucz.to_owned(), v);
            }
            Err(msg) => {
                summary.insert(klucz.to_owned(), Value::String(format!("nieczytelne: {msg}")));
            }
        }
    }

    let f = zlacz(out, "links.json");
    if f.exists() {
        let wynik = (|| -> Result<Value, String> {
            let d = czytaj_json_plik(&f).map_err(|e| e.to_string())?;
            let linki_val = pole(&d, "links")
                .map_err(|e| e.to_string())?
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new()));
            let Some(linki) = linki_val.as_array() else {
                return Err(format!(
                    "'{}' object is not iterable",
                    typ_pythona(&linki_val)
                ));
            };
            let mut broken: Vec<&Value> = Vec::new();
            let mut niesprawdzone: Vec<&Value> = Vec::new();
            for link in linki {
                let state = pole(link, "state").map_err(|e| e.to_string())?;
                if state.and_then(Value::as_str) == Some("BROKEN") {
                    broken.push(link);
                }
                if state.and_then(Value::as_str) == Some("NIESPRAWDZONY") {
                    niesprawdzone.push(link);
                }
            }
            let mut examples = Vec::new();
            for b in broken.iter().take(10) {
                let url = pole(b, "url")
                    .map_err(|e| e.to_string())?
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                let status = pole(b, "status")
                    .map_err(|e| e.to_string())?
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                examples.push(Value::String(format!("{url} ({status})")));
            }
            let mut m = Map::new();
            m.insert("checked".to_owned(), Value::from(linki.len() as u64));
            m.insert("broken".to_owned(), Value::from(broken.len() as u64));
            m.insert("examples".to_owned(), Value::Array(examples));
            if !niesprawdzone.is_empty() {
                m.insert(
                    "niesprawdzone".to_owned(),
                    Value::from(niesprawdzone.len() as u64),
                );
                m.insert(
                    "uwaga".to_owned(),
                    Value::String(
                        "serwer ogranicza liczbę żądań (np. 429) także przy wolnej drugiej próbie: to nie są martwe linki, sprawdź je w przeglądarce, zanim cokolwiek zgłosisz"
                            .to_owned(),
                    ),
                );
                let mut przyklady = Vec::new();
                for n in niesprawdzone.iter().take(5) {
                    przyklady.push(
                        pole(n, "url")
                            .map_err(|e| e.to_string())?
                            .cloned()
                            .unwrap_or(Value::Null),
                    );
                }
                m.insert("niesprawdzone_przyklady".to_owned(), Value::Array(przyklady));
            }
            Ok(Value::Object(m))
        })();
        match wynik {
            Ok(v) => {
                summary.insert("links".to_owned(), v);
            }
            Err(msg) => {
                summary.insert("links".to_owned(), Value::String(format!("nieczytelne: {msg}")));
            }
        }
    }
    Ok(Value::Object(summary))
}

/// Raporty poprzedniego biegu w tym samym katalogu: `podsumowanie` wzięłoby je za wynik narzędzia, które teraz padło.
fn usun_stare_raporty(out: &Path) -> Result<(), Blad> {
    for plik in [
        "lighthouse-mobile.report.json",
        "lighthouse-mobile.report.html",
        "lighthouse-desktop.report.json",
        "lighthouse-desktop.report.html",
        "axe.json",
        "links.json",
        "seo.json",
        "security.json",
        "screenshots/screenshots.json",
        "summary.json",
    ] {
        let p = zlacz(out, plik);
        match przenosne::usun_plik(&p) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(Blad::systemu(e, &p)),
            _ => {}
        }
    }
    Ok(())
}

/// Uruchamia `jarvo skrypt audit` z argumentami bez nazwy programu; kod 1, gdy któreś narzędzie nie oddało wyniku.
pub(crate) fn uruchom(argv: &[String]) -> i32 {
    utf8();
    if argv.is_empty() || argv[0] == "-h" || argv[0] == "--help" {
        wypisz_stderr("Użycie: jarvo skrypt audit <url> [outdir]\n");
        return 2;
    }
    let url = argv[0].clone();
    let out_arg = argv
        .get(1)
        .cloned()
        .unwrap_or_else(|| "out/audyt".to_owned());
    let out = jarvo_fundament::system::pathlib(OsStr::new(&out_arg));
    if let Err(e) = fs::create_dir_all(&out) {
        wypisz_blad(&Blad::systemu(e, &out));
        return 1;
    }
    if let Err(blad) = usun_stare_raporty(&out) {
        wypisz_blad(&blad);
        return 1;
    }
    if chrome_path().is_none() {
        wypisz_stderr(&format!("{}\n", brak_chrome()));
    }
    let node = jarvo_fundament::system::ktory(OsStr::new("node"), None)
        .map(|s| s.to_string_lossy().into_owned());
    let here = katalog_skryptow_web();
    let mut audyt = Audyt::nowy(out.clone());
    let lh = program_npm("lighthouse", None);
    let wspolne = [
        url.clone(),
        "--quiet".to_owned(),
        format!("--chrome-flags={}", flagi_chrome()),
    ];
    let raporty = ["--output=json", "--output=html"];
    let mut lh_mobile = lh.clone();
    if let Some(cmd) = &mut lh_mobile {
        cmd.extend(wspolne.iter().cloned());
        cmd.extend(raporty.iter().map(|s| (*s).to_owned()));
        cmd.push(format!(
            "--output-path={}",
            tekst_sciezki(&zlacz(&out, "lighthouse-mobile"))
        ));
        cmd.push("--form-factor=mobile".to_owned());
    }
    if let Err(blad) = audyt.run("lighthouse-mobile", lh_mobile) {
        wypisz_blad(&blad);
        return 1;
    }
    let mut lh_desktop = lh;
    if let Some(cmd) = &mut lh_desktop {
        cmd.extend(wspolne.iter().cloned());
        cmd.push("--preset=desktop".to_owned());
        cmd.extend(raporty.iter().map(|s| (*s).to_owned()));
        cmd.push(format!(
            "--output-path={}",
            tekst_sciezki(&zlacz(&out, "lighthouse-desktop"))
        ));
    }
    if let Err(blad) = audyt.run("lighthouse-desktop", lh_desktop) {
        wypisz_blad(&blad);
        return 1;
    }
    let axe = node.as_ref().map(|n| {
        vec![
            n.clone(),
            tekst_sciezki(&zlacz(&here, "a11y.cjs")),
            url.clone(),
            tekst_sciezki(&zlacz(&out, "axe.json")),
        ]
    });
    if let Err(blad) = audyt.run("axe", axe) {
        wypisz_blad(&blad);
        return 1;
    }
    let linkinator = program_npm("linkinator", None);
    let poczatek = url.strip_suffix('/').unwrap_or(&url);
    let mut links = linkinator;
    if let Some(cmd) = &mut links {
        cmd.extend([
            url.clone(),
            "--recurse".to_owned(),
            "--format".to_owned(),
            "JSON".to_owned(),
            "--timeout".to_owned(),
            "15000".to_owned(),
            "--concurrency".to_owned(),
            "10".to_owned(),
            "--skip".to_owned(),
            format!("^(?!{poczatek})"),
        ]);
    }
    if let Err(blad) = audyt.run_findings("links", links, Some("links.json")) {
        wypisz_blad(&blad);
        return 1;
    }
    if let Ok(serde_json::Value::Object(mut mapa)) = czytaj_json_plik(&zlacz(&out, "links.json"))
        && let Some(serde_json::Value::Array(mut lista)) = mapa.get("links").cloned()
        && sprawdz_ponownie(&mut lista) > 0
    {
        mapa.insert("links".to_owned(), serde_json::Value::Array(lista));
        let tekst = dumps(&serde_json::Value::Object(mapa), false, false, Some(1));
        if let Err(blad) = profiles_mobile_lib::zapisz(&zlacz(&out, "links.json"), &tekst) {
            wypisz_blad(&blad);
            return 1;
        }
    }
    let exe = match std::env::current_exe() {
        Ok(exe) => exe,
        Err(e) => {
            wypisz_blad(&Blad::bez_sciezki(e));
            return 1;
        }
    };
    let exe_tekst = tekst_sciezki(&exe);
    let seo = vec![
        exe_tekst.clone(),
        "skrypt".to_owned(),
        "seo_check".to_owned(),
        url.clone(),
        "--json".to_owned(),
    ];
    if let Err(blad) = audyt.run_findings("seo", Some(seo), Some("seo.json")) {
        wypisz_blad(&blad);
        return 1;
    }
    let security = vec![
        exe_tekst,
        "skrypt".to_owned(),
        "security_check".to_owned(),
        tryb_bezpieczenstwa(&url).to_owned(),
        url.clone(),
        "--json".to_owned(),
    ];
    if let Err(blad) = audyt.run_findings("security", Some(security), Some("security.json")) {
        wypisz_blad(&blad);
        return 1;
    }
    let screenshots = node.as_ref().map(|n| {
        vec![
            n.clone(),
            tekst_sciezki(&zlacz(&here, "screenshots.cjs")),
            url,
            tekst_sciezki(&zlacz(&out, "screenshots")),
        ]
    });
    if let Err(blad) = audyt.run("screenshots", screenshots) {
        wypisz_blad(&blad);
        return 1;
    }
    let summary = match podsumowanie(&out) {
        Ok(v) => v,
        Err(blad) => {
            wypisz_blad(&blad);
            return 1;
        }
    };
    let tekst_summary = dumps(&summary, false, false, Some(1));
    if let Err(blad) = profiles_mobile_lib::zapisz(&zlacz(&out, "summary.json"), &tekst_summary) {
        wypisz_blad(&blad);
        return 1;
    }
    wypisz_stdout(&format!("{tekst_summary}\n"));
    let mut status_tekst = String::from("Status narzędzi:\n");
    for (k, v) in &audyt.status {
        status_tekst.push_str(&format!("  {k}: {v}\n"));
    }
    wypisz_stderr(&status_tekst);
    i32::from(audyt.status.iter().any(|(_, v)| !v.starts_with("ok")))
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::{Value, json};

    #[test]
    fn stare_raporty_nie_udaja_wyniku_nieudanego_biegu() {
        let k = tempfile::tempdir().unwrap();
        let out = k.path().join("audyt");
        fs::create_dir_all(out.join("screenshots")).unwrap();
        let lighthouse = json!({"categories": {"seo": {"score": 1.0}}, "audits": {}}).to_string();
        for (plik, tresc) in [
            ("lighthouse-mobile.report.json", lighthouse.as_str()),
            ("lighthouse-desktop.report.json", &lighthouse),
            ("axe.json", r#"{"by_impact": {}}"#),
            ("links.json", r#"{"links": [{"url": "x", "status": 200, "state": "OK"}]}"#),
            ("screenshots/screenshots.json", r#"{"results": []}"#),
            ("notatki.md", "moje"),
        ] {
            fs::write(out.join(plik), tresc).unwrap();
        }
        // pod tym adresem nic nie działa, więc żadne narzędzie nie odda wyniku
        let kod = uruchom(&["http://127.0.0.1:9/".to_owned(), tekst_sciezki(&out)]);
        let wynik = czytaj_json_plik(&out.join("summary.json")).unwrap();
        for pole in ["axe", "links", "screenshots"] {
            assert_eq!(wynik[pole], Value::Null, "{pole}: {wynik}");
        }
        assert_eq!(wynik["lighthouse"], json!({}));
        assert_eq!(kod, 1);
        assert_eq!(fs::read_to_string(out.join("notatki.md")).unwrap(), "moje");
    }
}
