//! Przywracanie ustawień telefonu z dziennika `android-przywroc.json` (logika `urzadzenie.py` z c69cbc2b).

use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::Path;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::android::{self, UrzadzenieFloty};
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

const CZAS_PRZYWROCENIA: f64 = 20.0;
const NOCNE: [&str; 6] = ["yes", "no", "auto", "custom", "custom_schedule", "custom_bedtime"];
const OPISY: [(&str, &str); 10] = [
    ("font_scale", "rozmiar czcionki"),
    ("wm_size", "rozmiar ekranu"),
    ("wm_density", "gęstość ekranu"),
    ("noc", "tryb ciemny"),
    ("samolot", "tryb samolotowy"),
    ("wifi", "Wi-Fi"),
    ("dane", "dane komórkowe"),
    ("demo_zgoda", "zgoda na tryb demo paska stanu"),
    ("demo", "tryb demo paska stanu"),
    ("uprawnienie", "uprawnienie aplikacji"),
];

static LICZBA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{1,2}(?:\.\d{1,6})?$").unwrap());
static ROZMIAR_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{2,5}x\d{2,5}$").unwrap());
static GESTOSC_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{2,4}$").unwrap());
static PAKIET_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)+$").unwrap());
static UPRAWNIENIE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z0-9_]+)*\.permission\.[A-Za-z0-9_]+$").unwrap());
static ZNIKNAL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)not found|offline|no devices|unauthorized|brak odpowiedzi|nie uruchomię").unwrap()
});
static RUNTIME_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"runtime permissions:\s*\n((?:[ \t]+\S.*\n?)*)").unwrap());
static GRANTED_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"([A-Za-z0-9_.]+\.permission\.[A-Za-z0-9_]+): granted=true").unwrap());

/// Wykonanie `UrzadzenieFloty` bez Pythona: te same wpisy dziennika, polecenia adb i sprawdzenia.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct UrzadzenieCli;

impl UrzadzenieCli {
    pub(crate) fn nowy() -> Self {
        UrzadzenieCli
    }
}

struct Adb {
    serial: String,
    program: String,
    env: Vec<(String, String)>,
}

impl Adb {
    fn sh(&mut self, polecenie: &str, czas: f64) -> Result<String, Blad> {
        let argv = vec![
            "-s".to_owned(),
            self.serial.clone(),
            "shell".to_owned(),
            polecenie.to_owned(),
        ];
        let (kod, tekst) = android::uruchom_adb(&self.program, &argv, &self.env, czas, &mut || Ok(()))?;
        if kod == 0 {
            return Ok(tekst);
        }
        if kod == 124 {
            return Err(Blad::komunikat(
                Rodzaj::System,
                format!("adb shell {polecenie}: brak odpowiedzi po {czas} s (telefon odłączony?)"),
            ));
        }
        let opis = system::py_strip(&tekst);
        let tresc = if opis.is_empty() {
            format!("adb shell {polecenie}: kod {kod}")
        } else {
            let skrot: String = opis.chars().take(300).collect();
            format!("adb shell {polecenie}: {skrot}")
        };
        Err(Blad::komunikat(Rodzaj::System, tresc))
    }
}

fn ostatnia(tekst: &str) -> String {
    let mut ostatni = String::new();
    for linia in linie(tekst) {
        let przycieta = system::py_strip(linia);
        if !przycieta.is_empty() {
            ostatni = przycieta.to_owned();
        }
    }
    ostatni
}

fn pole_tekst(wpis: &Value, klucz: &str) -> String {
    tekst_pythona(wpis.get(klucz).unwrap_or(&Value::Null))
}

fn opis_ustawienia(ustawienie: &str) -> &str {
    OPISY
        .iter()
        .find(|(k, _)| *k == ustawienie)
        .map(|(_, v)| *v)
        .unwrap_or(ustawienie)
}

fn opis_wpisu(wpis: &Value) -> String {
    let u = pole_tekst(wpis, "ustawienie");
    let v = pole_tekst(wpis, "wartosc");
    if u == "uprawnienie" {
        let upr = match v.split_once(' ') {
            Some((_, reszta)) => reszta,
            None => "",
        };
        return format!("{} {upr}", opis_ustawienia("uprawnienie"));
    }
    if u == "demo" {
        return opis_ustawienia("demo").to_owned();
    }
    let nazwa = opis_ustawienia(&u);
    let bylo = if v == "-" || v == "null" {
        "domyślne".to_owned()
    } else {
        v
    };
    format!("{nazwa} (było: {bylo})")
}

fn polecenia_przywrocenia(ustawienie: &str, wartosc: &str) -> Option<Vec<String>> {
    let v = wartosc;
    match ustawienie {
        "font_scale" if v == "null" || LICZBA_RE.is_match(v) => Some(vec![if v == "null" {
            "settings delete system font_scale".to_owned()
        } else {
            format!("settings put system font_scale {v}")
        }]),
        "wm_size" if v == "-" || ROZMIAR_RE.is_match(v) => Some(vec![if v == "-" {
            "wm size reset".to_owned()
        } else {
            format!("wm size {v}")
        }]),
        "wm_density" if v == "-" || GESTOSC_RE.is_match(v) => Some(vec![if v == "-" {
            "wm density reset".to_owned()
        } else {
            format!("wm density {v}")
        }]),
        "noc" if NOCNE.iter().any(|x| *x == v) => Some(vec![format!("cmd uimode night {v}")]),
        "samolot" if v == "0" || v == "1" => Some(vec![format!(
            "cmd connectivity airplane-mode {}",
            if v == "1" { "enable" } else { "disable" }
        )]),
        "wifi" if v == "0" || v == "1" => Some(vec![format!(
            "svc wifi {}",
            if v == "1" { "enable" } else { "disable" }
        )]),
        "dane" if v == "0" || v == "1" => Some(vec![format!(
            "svc data {}",
            if v == "1" { "enable" } else { "disable" }
        )]),
        "demo_zgoda" if v == "0" || v == "1" || v == "null" => Some(vec![if v == "null" {
            "settings delete global sysui_demo_allowed".to_owned()
        } else {
            format!("settings put global sysui_demo_allowed {v}")
        }]),
        "demo" => Some(vec![
            "am broadcast -a com.android.systemui.demo -e command exit".to_owned(),
        ]),
        "uprawnienie" => {
            let (pakiet, upr) = match v.split_once(' ') {
                Some((a, b)) => (a, b),
                None => (v, ""),
            };
            if PAKIET_RE.is_match(pakiet) && UPRAWNIENIE_RE.is_match(upr) {
                Some(vec![format!("pm grant {pakiet} {upr}")])
            } else {
                None
            }
        }
        _ => None,
    }
}

fn znany_wpis(wpis: &Value) -> bool {
    let u = pole_tekst(wpis, "ustawienie");
    let v = pole_tekst(wpis, "wartosc");
    polecenia_przywrocenia(&u, &v).is_some()
}

fn ustawienie_wartosc(adb: &mut Adb, polecenie: &str, dozwolone: Option<&[&str]>) -> Result<Option<String>, Blad> {
    let v = ostatnia(&adb.sh(polecenie, 60.0)?);
    Ok(match dozwolone {
        None => (v == "null" || LICZBA_RE.is_match(&v)).then_some(v),
        Some(lista) => lista.iter().any(|x| *x == v.as_str()).then_some(v),
    })
}

fn wm(adb: &mut Adb, co: &str) -> Result<Option<String>, Blad> {
    let out = adb.sh(&format!("wm {co}"), 60.0)?;
    let Ok(fizyczne) = Regex::new(&format!(r"Physical {co}:\s*\S+")) else {
        return Ok(None);
    };
    if !fizyczne.is_match(&out) {
        return Ok(None);
    }
    let Ok(nadpisane) = Regex::new(&format!(r"Override {co}:\s*(\S+)")) else {
        return Ok(None);
    };
    let Some(caps) = nadpisane.captures(&out) else {
        return Ok(Some("-".to_owned()));
    };
    let wartosc = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let ok = if co == "size" {
        ROZMIAR_RE.is_match(wartosc)
    } else {
        GESTOSC_RE.is_match(wartosc)
    };
    Ok(if ok { Some(wartosc.to_owned()) } else { None })
}

fn noc(adb: &mut Adb) -> Result<Option<String>, Blad> {
    let out = adb.sh("cmd uimode night", 60.0)?;
    let Ok(re) = Regex::new(r"Night mode:\s*(\S+)") else {
        return Ok(None);
    };
    let Some(caps) = re.captures(&out) else {
        return Ok(None);
    };
    let wartosc = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    Ok(NOCNE.iter().any(|x| *x == wartosc).then(|| wartosc.to_owned()))
}

fn czytaj_wifi(adb: &mut Adb) -> Result<Option<String>, Blad> {
    let v = ostatnia(&adb.sh("settings get global wifi_on", 60.0)?);
    Ok(match v.as_str() {
        "0" | "3" => Some("0".to_owned()),
        "1" | "2" => Some("1".to_owned()),
        _ => None,
    })
}

enum Odczyt {
    Nieznane,
    Wartosc(Option<String>),
}

fn czytaj_ustawienie(adb: &mut Adb, ustawienie: &str) -> Result<Odczyt, Blad> {
    let wartosc = match ustawienie {
        "font_scale" => ustawienie_wartosc(adb, "settings get system font_scale", None)?,
        "wm_size" => wm(adb, "size")?,
        "wm_density" => wm(adb, "density")?,
        "noc" => noc(adb)?,
        "samolot" => ustawienie_wartosc(adb, "settings get global airplane_mode_on", Some(&["0", "1"][..]))?,
        "wifi" => czytaj_wifi(adb)?,
        "dane" => ustawienie_wartosc(adb, "settings get global mobile_data", Some(&["0", "1"][..]))?,
        "demo_zgoda" => ustawienie_wartosc(
            adb,
            "settings get global sysui_demo_allowed",
            Some(&["0", "1", "null"][..]),
        )?,
        _ => return Ok(Odczyt::Nieznane),
    };
    Ok(Odczyt::Wartosc(wartosc))
}

fn rowne(ustawienie: &str, teraz: Option<&str>, ma_byc: &str) -> bool {
    let Some(teraz) = teraz else {
        return false;
    };
    if ustawienie == "font_scale" && teraz != "null" && ma_byc != "null" {
        return match (teraz.parse::<f64>(), ma_byc.parse::<f64>()) {
            (Ok(a), Ok(b)) => (a - b).abs() < 1e-6,
            _ => false,
        };
    }
    teraz == ma_byc
}

fn przyznane(adb: &mut Adb, pakiet: &str) -> Result<Vec<String>, Blad> {
    let out = adb.sh(&format!("dumpsys package {pakiet}"), 60.0)?;
    let zakres = RUNTIME_RE
        .captures(&out)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str())
        .unwrap_or(&out);
    let mut zbior = BTreeSet::new();
    for caps in GRANTED_RE.captures_iter(zakres) {
        if let Some(m) = caps.get(1) {
            zbior.insert(m.as_str().to_owned());
        }
    }
    Ok(zbior.into_iter().collect())
}

fn przywrocone(adb: &mut Adb, ustawienie: &str, wartosc: &str) -> Result<bool, Blad> {
    if ustawienie == "uprawnienie" {
        let (pakiet, upr) = match wartosc.split_once(' ') {
            Some((a, b)) => (a, b),
            None => (wartosc, ""),
        };
        return Ok(przyznane(adb, pakiet)?.iter().any(|x| x.as_str() == upr));
    }
    match czytaj_ustawienie(adb, ustawienie)? {
        Odczyt::Nieznane => Ok(true),
        Odczyt::Wartosc(teraz) => Ok(rowne(ustawienie, teraz.as_deref(), wartosc)),
    }
}

fn wczytaj_przywrocenia(plik: &Path) -> Map<String, Value> {
    let dane = wczytaj_json(plik);
    let mut wynik = Map::new();
    if let Value::Object(mapa) = dane {
        for (k, v) in mapa {
            if let Value::Array(lista) = v {
                let przefiltrowane: Vec<Value> = lista.into_iter().filter(|w| w.is_object()).collect();
                wynik.insert(k, Value::Array(przefiltrowane));
            }
        }
    }
    wynik
}

fn zapisz_przywrocenia(plik: &Path, dane: &Map<String, Value>) -> Result<(), Blad> {
    let mut wynik = Map::new();
    for (k, v) in dane {
        if prawdziwa(v) {
            wynik.insert(k.clone(), v.clone());
        }
    }
    if wynik.is_empty() {
        return match fs::remove_file(plik) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            Err(e) => Err(Blad::systemu(e, plik)),
        };
    }
    let tekst = format!("{}\n", dumps(&Value::Object(wynik), false, false, Some(2)));
    przenosne::zapisz_tekst(plik, &tekst, None)
}

fn przywroc_wpisy(adb: &mut Adb, wpisy: &[Value], plik: &Path) -> Result<Vec<usize>, Blad> {
    let mut nieudane: Vec<usize> = Vec::new();
    let mut zniknal = false;
    let mut kolejnosc: Vec<usize> = (0..wpisy.len()).rev().collect();
    let samoloty: Vec<usize> = kolejnosc
        .iter()
        .copied()
        .filter(|&i| pole_tekst(&wpisy[i], "ustawienie") == "samolot")
        .collect();
    if !samoloty.is_empty() {
        let reszta: Vec<usize> = kolejnosc
            .iter()
            .copied()
            .filter(|&i| pole_tekst(&wpisy[i], "ustawienie") != "samolot")
            .collect();
        kolejnosc = samoloty;
        kolejnosc.extend(reszta);
    }
    for i in kolejnosc {
        if zniknal {
            nieudane.push(i);
            continue;
        }
        let w = &wpisy[i];
        let u = pole_tekst(w, "ustawienie");
        let v = pole_tekst(w, "wartosc");
        let Some(polecenia) = polecenia_przywrocenia(&u, &v) else {
            continue;
        };
        let sprawdz = match w.get("sprawdz") {
            None => true,
            Some(x) => prawdziwa(x),
        };
        let mut ok = true;
        for p in &polecenia {
            if let Err(e) = adb.sh(p, CZAS_PRZYWROCENIA) {
                ok = false;
                zniknal = ZNIKNAL_RE.is_match(&e.to_string());
                break;
            }
        }
        if ok && sprawdz {
            match przywrocone(adb, &u, &v) {
                Ok(wynik) => ok = wynik,
                Err(e) => {
                    ok = false;
                    zniknal = ZNIKNAL_RE.is_match(&e.to_string());
                }
            }
        }
        if !ok {
            nieudane.push(i);
        }
    }
    nieudane.reverse();
    let mut gotowe_ids: Vec<Value> = Vec::new();
    for (i, w) in wpisy.iter().enumerate() {
        if nieudane.contains(&i) {
            continue;
        }
        let id = match w.get("id") {
            Some(Value::Null) | None => Value::Null,
            Some(v) => v.clone(),
        };
        if !gotowe_ids.contains(&id) {
            gotowe_ids.push(id);
        }
    }
    let mut dane = wczytaj_przywrocenia(plik);
    if dane.contains_key(&adb.serial) {
        let zostaja: Vec<Value> = match dane.get(&adb.serial) {
            Some(Value::Array(lista)) => lista
                .iter()
                .filter(|w| {
                    let id = match w.get("id") {
                        Some(Value::Null) | None => Value::Null,
                        Some(v) => v.clone(),
                    };
                    !gotowe_ids.contains(&id)
                })
                .cloned()
                .collect(),
            _ => Vec::new(),
        };
        dane.insert(adb.serial.clone(), Value::Array(zostaja));
        zapisz_przywrocenia(plik, &dane)?;
    }
    Ok(nieudane)
}

impl UrzadzenieFloty<Blad> for UrzadzenieCli {
    fn znany(&mut self, wpis: &Value) -> Result<bool, Blad> {
        Ok(znany_wpis(wpis))
    }

    fn opis(&mut self, wpis: &Value) -> Result<String, Blad> {
        Ok(opis_wpisu(wpis))
    }

    fn przywroc_zalegle(
        &mut self,
        serial: &str,
        program: &str,
        korzen: &Path,
        env: &[(String, String)],
    ) -> Result<(Vec<String>, Vec<String>), Blad> {
        let plik = korzen.join("stan").join(android::PRZYWROCENIA);
        let dane = wczytaj_przywrocenia(&plik);
        let wpisy: Vec<Value> = match dane.get(serial) {
            Some(Value::Array(lista)) => lista.clone(),
            _ => Vec::new(),
        };
        if wpisy.is_empty() {
            return Ok((Vec::new(), Vec::new()));
        }
        let mut adb = Adb {
            serial: serial.to_owned(),
            program: program.to_owned(),
            env: env.to_vec(),
        };
        let nieudane = przywroc_wpisy(&mut adb, &wpisy, &plik)?;
        let nie_opisy: Vec<String> = nieudane.iter().map(|&i| opis_wpisu(&wpisy[i])).collect();
        let przywrocone: Vec<String> = wpisy
            .iter()
            .enumerate()
            .filter_map(|(i, w)| {
                if !nieudane.contains(&i) && znany_wpis(w) {
                    Some(opis_wpisu(w))
                } else {
                    None
                }
            })
            .collect();
        Ok((przywrocone, nie_opisy))
    }
}
