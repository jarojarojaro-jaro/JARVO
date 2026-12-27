//! Strażnicy urządzeń zgód: nagrywanie ekranu, telefony, pulpit, prywatne numery,
//! niszczące polecenia adb, surowe adb ekranu, sterownik ciała PhoneUse z terminala.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), wiersze 3218-3576. Bez Pythona i PyO3.

use crate::decyzje::tekst_pola;
use jarvo_fundament::wspolne::czas_unix;
use std::collections::{HashMap, HashSet};
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use fancy_regex::Regex as FancyRegex;
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_fundament::przenosne::{Blokada, Kodowanie, Zamek, czytaj_tekst, zapisz_atomowo};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz_wiele};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::system;

use crate::powloka::{KONTEKSTY, MAX_POLECENIA, NAGRAJ, NAGRYWANIE_EKRANU, NIE, PLATNOSC, POLE_KODU, TELEFON};
use crate::sciezki::{korzen_danych, miejsca, poczatek, profil};

// ------------------------------------------------------------------------------------------------ nagrywanie ekranu

pub(crate) fn nagrywanie_ekranu(narzedzie: &str, tekst: &str) -> Option<Value> {
    if !NAGRYWANIE_EKRANU.is_match(pierwsze_znaki(tekst, MAX_POLECENIA)) {
        return None;
    }
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowane surowe nagrywanie ekranu ({narzedzie})"
        )]),
    );
    let tresc = format!(
        "surowe nagrywanie ekranu ({narzedzie}: ffmpeg x11grab, gdigrab, avfoundation albo inny program nagrywający) jest wyłączone w każdym trybie: nagrywa pulpit bez końca, także pętlę nieudanych kroków. Nagrywaj tylko przez `python3 \"{NAGRAJ}\"` (skill praca-na-ekranie): `start \"<krok>\"` przed krokiem, który ma się udać, `stop` po jego potwierdzeniu, `film` na końcu. Skrypt nagrywa krótkie odcinki, sam kończy przy odmowie Komputera albo bez ruchu na ekranie, a film skleja tylko z udanych kroków. Przy pierwszej blokadzie przestań nagrywać."
    );
    Some(crate::blok(&tresc))
}

// ------------------------------------------------------------------------------------------------ telefony i pulpit

pub(crate) const TELEFON_DOMYSLNY: &str = "first";
pub(crate) const TELEFON_AKCJE: [&str; 4] = [
    "mcp__phone__act",
    "mcp__phone__batch",
    "mcp__phone__run_recipe",
    "mcp__phone__task",
];
static PREFIX_TELEFONU: LazyLock<String> = LazyLock::new(|| format!("mcp__{TELEFON}__"));

pub(crate) static ADB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\badb\b|ANDROID_SERIAL").expect("wzór adb"));
pub(crate) static ADB_AKCJA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)\binput\s|\bam\s+(?:start|broadcast|force-stop|kill|startservice)\b|\bmonkey\b|\bsendevent\b|\bsettings\s+put\b|\bcontent\s+(?:insert|update|delete|call)\b|\bpm\s+(?:install|grant|enable)\b|\s(?:push|install|install-multiple)\s|\bsvc\s|\bcmd\s+(?:connectivity|wifi|statusbar|notification)\b",
    )
    .expect("wzór akcji adb")
});
pub(crate) static IP: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<![\d.])\d{1,3}\.\d{1,3}\.\d{1,3}\.\d{1,3}(?![\d.])").expect("wzór IP"));
pub(crate) const MAPA_TTL: f64 = 60.0;
pub(crate) const ZAJETY_S: f64 = 600.0;
pub(crate) const PO_TURZE_S: f64 = 60.0;

#[derive(Clone, Debug, Default)]
pub(crate) struct StanTelefonow {
    pub t: f64,
    pub ip: Vec<(String, String)>,
    pub wlaczony: bool,
    pub przydzialy: Vec<(String, String)>,
}

static MAPA: LazyLock<Mutex<StanTelefonow>> = LazyLock::new(|| Mutex::new(StanTelefonow::default()));
static POCZATEK: LazyLock<Instant> = LazyLock::new(Instant::now);

fn monotonic() -> f64 {
    POCZATEK.elapsed().as_secs_f64()
}

fn pierwsze_znaki(s: &str, n: usize) -> &str {
    if s.len() <= n {
        return s;
    }
    match s.char_indices().nth(n) {
        Some((idx, _)) => &s[..idx],
        None => s,
    }
}

fn wstaw(mapa: &mut Vec<(String, String)>, klucz: String, wartosc: String) {
    if let Some((_, stara)) = mapa.iter_mut().find(|(k, _)| *k == klucz) {
        *stara = wartosc;
    } else {
        mapa.push((klucz, wartosc));
    }
}

fn plik_stanu(nazwa: &str) -> PathBuf {
    let home = crate::kontekst::hermes_home();
    let korzen = korzen_danych(&home);
    let rodzic = rodzic_pathlib(&korzen);
    zlacz_wiele(&rodzic, &["stan", nazwa])
}

fn pasuje_fancy(re: &FancyRegex, tekst: &str) -> bool {
    re.is_match(tekst).unwrap_or(true)
}

fn repr_listy(lista: &[String]) -> String {
    let s = lista
        .iter()
        .map(|x| system::repr_napisu(x))
        .collect::<Vec<_>>()
        .join(", ");
    format!("[{s}]")
}

fn tekst_narzedzia(args: &Value, tool_name: &str) -> String {
    match POLE_KODU.get(tool_name).copied() {
        Some(pole) => {
            let s = tekst_pola(args, pole);
            pierwsze_znaki(&s, MAX_POLECENIA).to_owned()
        }
        None => String::new(),
    }
}

fn ip_w_tekscie(tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    for m in IP.find_iter(tekst).flatten() {
        wynik.push(m.as_str().to_owned());
    }
    wynik
}

fn blad_oceny(tool_name: &str, typ: &str) -> Value {
    crate::wywolaj(
        "warning",
        serde_json::json!([format!("jarvo-zgody: błąd oceny {tool_name} ({typ}); blokuję")]),
    );
    let skrocone: String = tool_name.chars().take(40).collect();
    let tresc = format!(
        "wtyczka zgód nie mogła sprawdzić wywołania {skrocone} (błąd {typ}), więc je zatrzymała. Spróbuj prościej (np. jawna ścieżka w folderze projektu) albo powiedz o tym właścicielowi."
    );
    crate::blok(&tresc)
}

fn parsuj_float(s: &str) -> Option<f64> {
    let t = system::py_strip(s);
    if t.is_empty() {
        return None;
    }
    let normalne: String = t
        .chars()
        .map(|c| match wartosc_cyfry(c) {
            Some(d) if d <= 9 => char::from(b'0' + d as u8),
            _ => c,
        })
        .collect();
    if let Ok(x) = normalne.parse::<f64>() {
        return Some(x);
    }
    if normalne.contains('_') {
        let znaki: Vec<char> = normalne.chars().collect();
        let mut czysty = String::with_capacity(normalne.len());
        for (i, &c) in znaki.iter().enumerate() {
            if c == '_' {
                let poprz = i > 0 && znaki[i - 1].is_ascii_digit();
                let nast = i + 1 < znaki.len() && znaki[i + 1].is_ascii_digit();
                if !(poprz && nast) {
                    return None;
                }
            } else {
                czysty.push(c);
            }
        }
        return czysty.parse::<f64>().ok();
    }
    None
}

fn float_lub_zero(v: &Value) -> Result<f64, ()> {
    if !prawdziwa(v) {
        return Ok(0.0);
    }
    match v {
        Value::Bool(true) => Ok(1.0),
        Value::Number(n) => n.as_f64().ok_or(()),
        Value::String(s) => parsuj_float(s).ok_or(()),
        _ => Err(()),
    }
}

pub(crate) fn stan_telefonow() -> StanTelefonow {
    let teraz = monotonic();
    {
        let mapa = MAPA.lock().unwrap_or_else(|e| e.into_inner());
        if !mapa.ip.is_empty() && teraz - mapa.t < MAPA_TTL {
            return mapa.clone();
        }
    }
    let mut mapa: Vec<(String, String)> = Vec::new();
    let mut wlaczony = false;
    let mut przydzialy: Vec<(String, String)> = Vec::new();
    let wynik: Result<(), ()> = (|| {
        let plik = plik_stanu("telefon.json");
        let tekst = czytaj_tekst(&plik, Kodowanie::Utf8, 10).map_err(|_| ())?;
        let dane: Value = serde_json::from_str(&tekst).map_err(|_| ())?;
        let obj = dane.as_object().ok_or(())?;
        if let Some(adresy) = obj.get("adresy").filter(|v| prawdziwa(v)) {
            let mapa_adr = adresy.as_object().ok_or(())?;
            for (nazwa, adres) in mapa_adr {
                let adres_tekst = tekst_pythona(adres);
                let ip = match adres_tekst.rsplit_once(':') {
                    Some((przed, _)) => przed,
                    None => adres_tekst.as_str(),
                };
                let ip = system::py_strip(ip);
                if !ip.is_empty() {
                    wstaw(&mut mapa, ip.to_owned(), nazwa.clone());
                }
            }
        }
        wlaczony = matches!(obj.get("wlaczony"), Some(Value::Bool(true)));
        if let Some(profile) = obj.get("profile").filter(|v| prawdziwa(v)) {
            let mapa_prof = profile.as_object().ok_or(())?;
            for (p, t) in mapa_prof {
                wstaw(&mut przydzialy, p.clone(), tekst_pythona(t));
            }
        }
        Ok(())
    })();
    let _ = wynik;
    let nowy = StanTelefonow {
        t: teraz,
        ip: mapa,
        wlaczony,
        przydzialy,
    };
    {
        let mut stan = MAPA.lock().unwrap_or_else(|e| e.into_inner());
        *stan = nowy.clone();
    }
    nowy
}

pub(crate) fn mapa_ip() -> Vec<(String, String)> {
    stan_telefonow().ip
}

pub(crate) fn telefony_wywolania(tool_name: &str, args: &Value) -> Vec<String> {
    if tool_name.starts_with(PREFIX_TELEFONU.as_str()) {
        if !TELEFON_AKCJE.contains(&tool_name) {
            return Vec::new();
        }
        let p = system::py_strip(&tekst_pola(args, "phone")).to_owned();
        if !p.is_empty() {
            return vec![p];
        }
        let env = system::py_strip(&std::env::var("PHONEUSE_ONLY").unwrap_or_default()).to_owned();
        if !env.is_empty() {
            return vec![env];
        }
        return vec![TELEFON_DOMYSLNY.to_owned()];
    }
    let tekst = tekst_narzedzia(args, tool_name);
    if !ADB.is_match(&tekst) || !ADB_AKCJA.is_match(&tekst) {
        return Vec::new();
    }
    let mapa = mapa_ip();
    let mut wynik: Vec<String> = Vec::new();
    for ip in ip_w_tekscie(&tekst) {
        if let Some((_, nazwa)) = mapa.iter().find(|(k, _)| *k == ip)
            && !wynik.contains(nazwa)
        {
            wynik.push(nazwa.clone());
        }
    }
    wynik
}

pub(crate) fn klucz_zadania(task_id: &str, session_id: &str) -> String {
    let karta = system::py_strip(&std::env::var("HERMES_KANBAN_TASK").unwrap_or_default()).to_owned();
    if !karta.is_empty() {
        return format!("karta:{karta}");
    }
    let wybor = if !session_id.is_empty() {
        session_id
    } else if !task_id.is_empty() {
        task_id
    } else {
        "default"
    };
    format!("sesja:{wybor}")
}

/// Odczyt, zmiana i zapis rezerwacji idą pod jednym zamkiem: bez niego dwa zadania brały ten sam telefon.
fn zamek_rezerwacji(plik: &Path) -> Result<Blokada, Blad> {
    Zamek::new(&plik.with_extension("lock"), true).zajmij(&mut || Ok(()))
}

fn zapisz_rezerwacje(plik: &Path, dane: Map<String, Value>) -> Result<(), Blad> {
    let tekst = dumps(&Value::Object(dane), true, false, None);
    zapisz_atomowo(plik, tekst.as_bytes(), None, 20)
}

/// Sekundy od ostatniego zapisu pliku: żadna rezerwacja w nim nie jest młodsza.
fn wiek_pliku(plik: &Path) -> f64 {
    std::fs::metadata(plik)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.elapsed().ok())
        .map_or(0.0, |d| d.as_secs_f64())
}

/// Rezerwacje z pliku. Uszkodzony plik jest błędem, dopóki któraś z jego rezerwacji może jeszcze trwać.
fn czytaj_rezerwacje(plik: &Path) -> Result<Map<String, Value>, Blad> {
    let tekst = match czytaj_tekst(plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(Blad::System { zrodlo, .. }) if zrodlo.kind() == std::io::ErrorKind::NotFound => return Ok(Map::new()),
        Err(e @ Blad::System { .. }) => return Err(e),
        Err(_) => String::new(),
    };
    match serde_json::from_str(&tekst) {
        Ok(dane) => Ok(dane),
        Err(_) if wiek_pliku(plik) >= ZAJETY_S => Ok(Map::new()),
        Err(_) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "plik rezerwacji jest uszkodzony, najdalej za 10 minut zacznie się od nowa",
        )),
    }
}

struct Zajety {
    zasob: String,
    klucz: String,
    temu: i64,
}

/// `None`: wszystkie zasoby są zarezerwowane dla `klucz`; inaczej pierwszy zajęty, a rezerwacje zostają bez zmian.
/// Błąd: rezerwacji nie ma na dysku, więc zasobów nie wolno używać.
fn zajmij_zasoby(zasoby: &[String], klucz: &str) -> Result<Option<Zajety>, Blad> {
    let plik = plik_stanu("telefon-zadania.json");
    let _zamek = zamek_rezerwacji(&plik)?;
    let mut dane = czytaj_rezerwacje(&plik)?;
    let teraz = czas_unix();
    for zasob in zasoby {
        if let Some(Value::Object(jest)) = dane.get(zasob)
            && jest.get("klucz").and_then(Value::as_str) != Some(klucz)
        {
            let temu = float_lub_zero(jest.get("t").unwrap_or(&Value::Null))
                .map_or_else(|()| wiek_pliku(&plik), |t| teraz - t);
            if (0.0..ZAJETY_S).contains(&temu) {
                return Ok(Some(Zajety {
                    zasob: zasob.clone(),
                    klucz: tekst_pythona(jest.get("klucz").unwrap_or(&Value::Null)),
                    temu: temu as i64,
                }));
            }
        }
    }
    let nowy = serde_json::json!({"klucz": klucz, "t": teraz});
    for zasob in zasoby {
        dane.insert(zasob.clone(), nowy.clone());
    }
    zapisz_rezerwacje(&plik, dane)?;
    Ok(None)
}

/// `None`: zasób jest zarezerwowany dla `klucz`; inaczej kto go trzyma i od ilu sekund. Błąd jak w `zajmij_zasoby`.
pub(crate) fn zajmij_zasob(zasob: &str, klucz: &str) -> Result<Option<(String, i64)>, Blad> {
    let zajety = zajmij_zasoby(&[zasob.to_owned()], klucz)?;
    Ok(zajety.map(|z| (z.klucz, z.temu)))
}

pub(crate) fn zwolnij_po_turze(session_id: &str, task_id: &str) {
    let klucz = klucz_zadania(task_id, session_id);
    let plik = plik_stanu("telefon-zadania.json");
    if !plik.is_file() {
        return;
    }
    // bez zamka zapis mógłby skasować cudzą rezerwację, a własna i tak wygaśnie po `ZAJETY_S`
    let Ok(_zamek) = zamek_rezerwacji(&plik) else {
        return;
    };
    let tekst = match czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) => return,
    };
    let dane_val: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return,
    };
    let mut dane = match dane_val {
        Value::Object(m) => m,
        _ => return,
    };
    let t = czas_unix() - ZAJETY_S + PO_TURZE_S;
    let mut zmienione: Vec<(String, Map<String, Value>)> = Vec::new();
    for (z, v) in dane.iter() {
        let Value::Object(vobj) = v else {
            continue;
        };
        if vobj.get("klucz").and_then(Value::as_str) != Some(klucz.as_str()) {
            continue;
        }
        let t_val = vobj.get("t").cloned().unwrap_or(Value::Null);
        let pierwsza = match float_lub_zero(&t_val) {
            Ok(x) => x,
            Err(_) => return,
        };
        let nowe_t = if t < pierwsza { t } else { pierwsza };
        let mut kopia = vobj.clone();
        kopia.insert(
            "t".to_owned(),
            serde_json::Number::from_f64(nowe_t)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
        zmienione.push((z.clone(), kopia));
    }
    if zmienione.is_empty() {
        return;
    }
    for (z, v) in zmienione {
        dane.insert(z, Value::Object(v));
    }
    let _ = zapisz_rezerwacje(&plik, dane);
}

fn bez_rezerwacji(zasob: &str, blad: &Blad) -> Value {
    crate::wywolaj(
        "warning",
        serde_json::json!([format!("jarvo-zgody: rezerwacja {zasob} nie powiodła się: {blad}")]),
    );
    crate::blok(&format!(
        "nie udało się zarezerwować urządzenia {zasob} ({blad}), więc inne zadanie mogłoby robić na nim coś w tej samej chwili. Nic na nim nie rób: ponów za chwilę, a gdy to się powtarza, powiedz właścicielowi."
    ))
}

pub(crate) fn telefon_wolny(tool_name: &str, args: &Value, task_id: &str, session_id: &str) -> Option<Value> {
    let telefony = telefony_wywolania(tool_name, args);
    if telefony.is_empty() {
        return None;
    }
    let Zajety { zasob: x, klucz, temu } = match zajmij_zasoby(&telefony, &klucz_zadania(task_id, session_id)) {
        Ok(zajety) => zajety?,
        Err(e) => return Some(bez_rezerwacji(&telefony.join(", "), &e)),
    };
    crate::wywolaj(
        "warning",
        serde_json::json!([format!("jarvo-zgody: telefon {x} zajęty przez {klucz} ({temu} s temu)")]),
    );
    let tresc = format!(
        "Telefon {x} prowadzi teraz inne zadanie ({klucz}, ostatni krok {temu} s temu), a dwa zadania na jednym telefonie przestawiają sobie ekran, więc nic na nim nie rób: ponów za kilka minut, a gdy sprawa jest pilna, napisz JARO jednym zdaniem, że {x} jest zajęty."
    );
    Some(crate::blok(&tresc))
}

pub(crate) const PULPIT_ODCZYT: [&str; 3] = ["zobacz", "okna", "czekaj"];

pub(crate) fn jeden_pulpit(tool_name: &str, args: &Value, task_id: &str, session_id: &str) -> Option<Value> {
    if tool_name != "pulpit" {
        return None;
    }
    let mut akcje: HashSet<String> = HashSet::new();
    if let Some(kroki) = args.get("kroki")
        && prawdziwa(kroki)
    {
        match kroki {
            Value::Array(lista) => {
                for k in lista {
                    if let Some(obj) = k.as_object() {
                        let akcja = match obj.get("akcja") {
                            Some(v) => tekst_pythona(v),
                            None => "None".to_owned(),
                        };
                        akcje.insert(akcja);
                    }
                }
            }
            Value::String(_) | Value::Object(_) => {}
            Value::Number(_) | Value::Bool(true) => {
                return Some(blad_oceny(tool_name, "TypeError"));
            }
            _ => {}
        }
    }
    if akcje.is_empty() {
        let akcja = match args.get("akcja") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => "zobacz".to_owned(),
        };
        akcje.insert(akcja);
    }
    if akcje.iter().all(|a| PULPIT_ODCZYT.contains(&a.as_str())) {
        return None;
    }
    let klucz = klucz_zadania(task_id, session_id);
    let (zajety_klucz, temu) = match zajmij_zasob("pulpit", &klucz) {
        Ok(zajety) => zajety?,
        Err(e) => return Some(bez_rezerwacji("pulpit", &e)),
    };
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: pulpit zajęty przez {zajety_klucz} ({temu} s temu)"
        )]),
    );
    let tresc = format!(
        "Pulpit prowadzi teraz inne zadanie ({zajety_klucz}, ostatni krok {temu} s temu), a dwa zadania na jednym ekranie przestawiają sobie okna i kursor, więc nic na nim nie klikaj: ponów za kilka minut, a gdy sprawa jest pilna, napisz JARO jednym zdaniem, że pulpit jest zajęty."
    );
    Some(crate::blok(&tresc))
}

// ------------------------------------------------------------------------------------------------ prywatne numery

pub(crate) const PRYWATNE_NUMERY: [&str; 3] = ["jarvo", "konfig", "prywatne-numery.json"];
pub(crate) static PROFILE_NUMERU: LazyLock<PathBuf> =
    LazyLock::new(|| crate::kontekst::here().join("prywatny-numer.json"));
pub(crate) const NARZEDZIA_TEKSTU: [&str; 10] = [
    "terminal",
    "execute_code",
    "process_manage",
    "browser_exec",
    "send_message",
    "computer_use",
    "komputer",
    "pulpit",
    "write_file",
    "patch",
];
pub(crate) static CIAG_CYFR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d[\d\s().-]{7,}\d").expect("wzór ciągu cyfr"));
static NIE_CYFRA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\D").expect("wzór nie-cyfry"));
type SygnaturaPliku = (i64, u64);
type WpisNumerow = (SygnaturaPliku, HashSet<String>);
type PamiecNumerow = Mutex<HashMap<String, WpisNumerow>>;
static NUMERY_CACHE: LazyLock<PamiecNumerow> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn mtime_ns(meta: &std::fs::Metadata) -> i64 {
    #[cfg(unix)]
    {
        use std::os::unix::fs::MetadataExt;
        meta.mtime()
            .saturating_mul(1_000_000_000)
            .saturating_add(meta.mtime_nsec())
    }
    #[cfg(not(unix))]
    {
        meta.modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0)
    }
}

pub(crate) fn lista_z_pliku(plik: &Path, klucz: &str) -> HashSet<String> {
    let sygn = match crate::kontekst::metadane(plik) {
        Ok(Some(meta)) => Some((mtime_ns(&meta), meta.len())),
        Ok(None) => return HashSet::new(),
        Err(_) => None,
    };
    let klucz_cache = tekst_sciezki(plik);
    let znane = NUMERY_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&klucz_cache)
        .cloned();
    if let Some((stara, zbior)) = &znane
        && Some(*stara) == sygn
    {
        return zbior.clone();
    }
    let odczyt = sygn.and_then(|s| czytaj_tekst(plik, Kodowanie::Utf8, 10).ok().map(|tekst| (s, tekst)));
    let Some((sygn, tekst)) = odczyt else {
        // nieudany odczyt powtórzy następne wywołanie, a do tego czasu działa poprzednia lista
        return znane.map(|(_, zbior)| zbior).unwrap_or_default();
    };
    let wynik = (|| -> Result<HashSet<String>, ()> {
        let dane: Value = serde_json::from_str(&tekst).map_err(|_| ())?;
        let obj = dane.as_object().ok_or(())?;
        let wartosc = match obj.get(klucz) {
            Some(v) if prawdziwa(v) => v,
            _ => return Ok(HashSet::new()),
        };
        let mut wynik: HashSet<String> = HashSet::new();
        match wartosc {
            Value::Array(lista) => {
                for h in lista {
                    let s = tekst_pythona(h);
                    let t = system::py_strip(&s);
                    if !t.is_empty() {
                        wynik.insert(t.to_owned());
                    }
                }
            }
            Value::String(s) => {
                for c in s.chars() {
                    let mut buf = [0u8; 4];
                    let t = system::py_strip(c.encode_utf8(&mut buf));
                    if !t.is_empty() {
                        wynik.insert(t.to_owned());
                    }
                }
            }
            Value::Object(mapa) => {
                for k in mapa.keys() {
                    let t = system::py_strip(k);
                    if !t.is_empty() {
                        wynik.insert(t.to_owned());
                    }
                }
            }
            Value::Number(_) | Value::Bool(true) => return Err(()),
            _ => {}
        }
        Ok(wynik)
    })()
    .unwrap_or_default();
    {
        let mut cache = NUMERY_CACHE.lock().unwrap_or_else(|e| e.into_inner());
        cache.insert(klucz_cache, (sygn, wynik.clone()));
    }
    wynik
}

pub(crate) fn hashe_prywatnych() -> HashSet<String> {
    let home = crate::kontekst::hermes_home();
    let korzen = korzen_danych(&home);
    let plik = zlacz_wiele(&korzen, &PRYWATNE_NUMERY);
    lista_z_pliku(&plik, "sha256_9")
        .into_iter()
        .map(|h| h.to_lowercase())
        .collect()
}

pub(crate) fn prywatny_numer(tool_name: &str, args: &Value) -> Option<Value> {
    if !NARZEDZIA_TEKSTU.contains(&tool_name) && !tool_name.starts_with(PREFIX_TELEFONU.as_str()) {
        return None;
    }
    let home = crate::kontekst::hermes_home();
    let profil_txt = profil(&home);
    if lista_z_pliku(PROFILE_NUMERU.as_path(), "profile").contains(profil_txt.as_str()) {
        return None;
    }
    if (profil_txt == "jarvo" || profil_txt == "host") && crate::decyzje::bez_czlowieka().is_none() {
        return None;
    }
    let hashe = hashe_prywatnych();
    if hashe.is_empty() {
        return None;
    }
    let pelny = dumps(args, false, false, None);
    let tekst = pierwsze_znaki(&pelny, MAX_POLECENIA);
    for mm in CIAG_CYFR.find_iter(tekst) {
        let cyfry: Vec<char> = NIE_CYFRA.replace_all(mm.as_str(), "").chars().collect();
        // za numerem albo przed nim mogą stać godzina, data i drugi numer
        let prywatny = cyfry
            .windows(9)
            .any(|numer| hashe.contains(&sha256_hex(numer.iter().collect::<String>().as_bytes())));
        if prywatny {
            crate::wywolaj(
                "warning",
                serde_json::json!([format!("jarvo-zgody: zablokowany prywatny numer JARO ({tool_name})")]),
            );
            return Some(crate::blok(
                "To prywatny numer JARO: podają go tylko agenci, którym JARO na to pozwolił (fleet.yaml `prywatny_numer`); numer telefonu floty bierzesz ze spisu fleet/telefony.md.",
            ));
        }
    }
    None
}

// ------------------------------------------------------------------------------------------------ adb i ciało PhoneUse

pub(crate) static ADB_KONTEKST: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\badb\b|ANDROID_SERIAL|-s\s+\S+\s+shell\b").expect("wzór kontekstu adb"));
pub(crate) static ADB_NISZCZACE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(
        r"(?i)\bpm\s+(?:clear|uninstall|disable(?:-user)?|hide|suspend|reset-permissions|revoke)\b|\bcmd\s+package\s+(?:clear|uninstall|disable(?:-user)?|hide|suspend)\b|\badb\b[^;&|\n]*?\buninstall\b|\bshell\b[^;&|\n]*?(?<![\w.-])rm(?![\w.-])|\bwipe\b|\brecovery\b|\bsettings\s+delete\b|\bcmd\s+appops\s+reset\b|\bcmd\s+connectivity\s+airplane-mode\s+enable\b|\bsettings\s+put\s+global\s+airplane_mode_on\s+1\b|\bsvc\s+wifi\s+disable\b|\bcmd\s+wifi\s+set-wifi-enabled\s+disabled\b",
    )
    .expect("wzór niszczącego adb")
});

pub(crate) fn adb_niszczace(tool_name: &str, args: &Value) -> Option<Value> {
    let tekst = tekst_narzedzia(args, tool_name);
    if !(ADB_KONTEKST.is_match(&tekst) && pasuje_fancy(&ADB_NISZCZACE, &tekst)) {
        return None;
    }
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: zablokowane niszczące polecenie adb ({tool_name})"
        )]),
    );
    Some(crate::blok(
        "Czyszczenie danych, odinstalowanie, wyłączenie aplikacji i kasowanie plików na telefonie floty albo to, co odcina telefon od sieci, tylko na wyraźne polecenie JARO: zapytaj go jednym zdaniem.",
    ))
}

pub(crate) const ODST: &str = r#"['"]?(?:\s*,\s*|\s+)['"]?"#;
pub(crate) static ADB_EKRAN: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = format!(
        r#"(?i)\binput{ODST}(?:-d{ODST}\S+?{ODST})?(?:tap|swipe|text|keyevent|press|roll|draganddrop|motionevent|keycombination|touchscreen|touchpad|touchnavigation|mouse|keyboard|stylus|gamepad|dpad|trackball|joystick)\b|\buiautomator{ODST}dump\b|\bscreencap\b|\bam{ODST}start(?:-activity)?\b|\bmonkey\b"#
    );
    Regex::new(&wzor).expect("wzór adb ekranu")
});
pub(crate) static SERIAL_ADB: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)\badb\b[^;&|\n]*?\s-s\s*['"]?([^\s'";&|)]+)|\bANDROID_SERIAL\s*=\s*['"]?([^\s'";&|)]+)"#)
        .expect("wzór serialu adb")
});
pub(crate) const PORT_CIALA: u16 = 18888;
pub(crate) const CIALO_TIMEOUT: f64 = 0.8;
pub(crate) const CIALO_ZYWE_TTL: f64 = 60.0;
pub(crate) const CIALO_MARTWE_TTL: f64 = 15.0;
static CIALA: LazyLock<Mutex<HashMap<String, (bool, f64)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub(crate) fn telefony_adb(tekst: &str) -> Vec<String> {
    let mapa = mapa_ip();
    let mut trafione: Vec<String> = Vec::new();
    for ip in ip_w_tekscie(tekst) {
        if let Some((_, nazwa)) = mapa.iter().find(|(k, _)| *k == ip)
            && !trafione.contains(nazwa)
        {
            trafione.push(nazwa.clone());
        }
    }
    if !trafione.is_empty() {
        return trafione;
    }
    for caps in SERIAL_ADB.captures_iter(tekst) {
        for idx in [1usize, 2] {
            if let Some(m) = caps.get(idx) {
                let s = m.as_str();
                if !s.is_empty() && !s.contains('$') {
                    return Vec::new();
                }
            }
        }
    }
    let mut wynik: Vec<String> = Vec::new();
    for (_, nazwa) in mapa {
        if !wynik.contains(&nazwa) {
            wynik.push(nazwa);
        }
    }
    wynik
}

pub(crate) fn telefony_profilu() -> HashSet<String> {
    let st = stan_telefonow();
    if !st.wlaczony {
        return HashSet::new();
    }
    let home = crate::kontekst::hermes_home();
    let profil_txt = profil(&home);
    if profil_txt == "jarvo" {
        return st.ip.into_iter().map(|(_, nazwa)| nazwa).collect();
    }
    match st.przydzialy.iter().find(|(p, _)| *p == profil_txt) {
        Some((_, t)) if !t.is_empty() => {
            let mut wynik = HashSet::new();
            wynik.insert(t.clone());
            wynik
        }
        _ => HashSet::new(),
    }
}

pub(crate) fn cialo_odpowiada(nazwa: &str) -> bool {
    let ip = mapa_ip()
        .into_iter()
        .find(|(_, n)| n == nazwa)
        .map(|(i, _)| i)
        .filter(|i| !i.is_empty());
    let Some(ip) = ip else {
        return false;
    };
    let teraz = monotonic();
    {
        let ciala = CIALA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(&(zywe, czas)) = ciala.get(nazwa) {
            let ttl = if zywe { CIALO_ZYWE_TTL } else { CIALO_MARTWE_TTL };
            if teraz - czas < ttl {
                return zywe;
            }
        }
    }
    let mut zywe = false;
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs_f64(CIALO_TIMEOUT))
        .timeout_read(Duration::from_secs_f64(CIALO_TIMEOUT))
        .timeout_write(Duration::from_secs_f64(CIALO_TIMEOUT))
        .build();
    let url = format!("http://{ip}:{PORT_CIALA}/ping");
    if let Ok(odp) = agent.get(&url).call() {
        let mut bufor = Vec::new();
        let mut czytnik = odp.into_reader().take(8192);
        if czytnik.read_to_end(&mut bufor).is_ok() {
            let tekst = String::from_utf8_lossy(&bufor);
            if let Ok(Value::Object(ping)) = serde_json::from_str::<Value>(tekst.as_ref()) {
                let usluga = ping.get("service").and_then(Value::as_str) == Some("PhoneUseBody");
                let token_ok = !matches!(ping.get("token_set"), Some(Value::Bool(false)));
                zywe = usluga && token_ok;
            }
        }
    }
    {
        let mut ciala = CIALA.lock().unwrap_or_else(|e| e.into_inner());
        ciala.insert(nazwa.to_owned(), (zywe, teraz));
    }
    zywe
}

pub(crate) fn adb_ekranu(tool_name: &str, args: &Value) -> Option<Value> {
    let tekst = tekst_narzedzia(args, tool_name);
    if !(ADB.is_match(&tekst) && ADB_EKRAN.is_match(&tekst)) {
        return None;
    }
    let wolno = telefony_profilu();
    let mut zywe: Vec<String> = Vec::new();
    for t in telefony_adb(&tekst) {
        if wolno.contains(&t) && cialo_odpowiada(&t) {
            zywe.push(t);
        }
    }
    if zywe.is_empty() {
        return None;
    }
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: surowe adb ekranu przy działającym ciele PhoneUse {} ({tool_name})",
            repr_listy(&zywe)
        )]),
    );
    let t = &zywe[0];
    let tresc = format!(
        "Ciało PhoneUse telefonu {t} działa, więc ekran czytasz i sterujesz nim narzędziem telefonu z phone=\"{t}\" (`mcp__phone__screen`, `act`, `batch`, `wait`, `shot`; `am start` to `act` `open` z `url` albo `package`, pętla w skillu `telefon`), a nie surowym adb (input, uiautomator dump, screencap, am start, monkey), bo ono omija bramkę, paragon i cały ekran z flagami; instalacja APK, `pm list`, `dumpsys`, `getprop` i `logcat` przez adb są wolne."
    );
    Some(crate::blok(&tresc))
}

pub(crate) static CIALO_Z_TERMINALA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?i)(?:^|[\s/'"=])body\.py['"]?\s+[a-z]"#).expect("wzór body.py"));
pub(crate) static CIALO_TELEFON: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"PHONEUSE_PHONE=['"]?([A-Za-z0-9_-]+)"#).expect("wzór PHONEUSE_PHONE"));

pub(crate) fn cialo_z_terminala(tool_name: &str, args: &Value) -> Option<Value> {
    let tekst = tekst_narzedzia(args, tool_name);
    if !CIALO_Z_TERMINALA.is_match(&tekst) {
        return None;
    }
    let wolno = telefony_profilu();
    if wolno.is_empty() {
        return None;
    }
    let t = match CIALO_TELEFON
        .captures(&tekst)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
    {
        Some(kandydat) if wolno.contains(&kandydat) => kandydat,
        _ => {
            let mut posortowane: Vec<&String> = wolno.iter().collect();
            posortowane.sort();
            posortowane[0].to_string()
        }
    };
    crate::wywolaj(
        "warning",
        serde_json::json!([format!(
            "jarvo-zgody: sterownik ciała PhoneUse z terminala zamiast narzędzi telefonu ({tool_name})"
        )]),
    );
    let tresc = format!(
        "Telefonem sterujesz narzędziami telefonu z phone=\"{t}\", które masz w zestawie (`mcp__phone__task` z `goal` i `done_when` do krótkiego zadania, `mcp__phone__screen`, `act`, `batch`, `wait`, `find`, `shot`; pętla w skillu `telefon`), a nie skryptem `body.py` w terminalu, bo terminal omija bramkę zgód, paragon i podgląd telefonu w panelu."
    );
    Some(crate::blok(&tresc))
}

// ------------------------------------------------------------------------------------------------ potwierdzenie telefonu

pub(crate) fn potwierdza(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(false) => false,
        Value::Bool(true) => true,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => {
            let t = system::py_strip(s).to_lowercase();
            !NIE.contains(&t.as_str())
        }
        Value::Array(_) | Value::Object(_) => true,
    }
}

pub(crate) fn z_potwierdzeniem(x: &Value) -> bool {
    z_potwierdzeniem_w(x, 0)
}

fn z_potwierdzeniem_w(x: &Value, glebokosc: usize) -> bool {
    if glebokosc > 8 {
        return true;
    }
    match x {
        Value::String(s) => {
            let przyciete = system::py_strip(s);
            if przyciete.starts_with('{') || przyciete.starts_with('[') {
                match serde_json::from_str::<Value>(s) {
                    Ok(v) => z_potwierdzeniem_w(&v, glebokosc + 1),
                    Err(_) => s.to_lowercase().contains("confirm"),
                }
            } else {
                false
            }
        }
        Value::Object(mapa) => mapa.iter().any(|(k, v)| {
            (system::py_strip(k).to_lowercase() == "confirm" && potwierdza(v)) || z_potwierdzeniem_w(v, glebokosc + 1)
        }),
        Value::Array(lista) => lista.iter().any(|v| z_potwierdzeniem_w(v, glebokosc + 1)),
        _ => false,
    }
}

pub(crate) fn zgoda_karty_kanbana() -> bool {
    let karta = system::py_strip(&std::env::var("HERMES_KANBAN_TASK").unwrap_or_default()).to_owned();
    if karta.is_empty() {
        return false;
    }
    let wynik = crate::kontekst::wywolaj("zgoda_karty", serde_json::json!([]));
    prawdziwa(&wynik)
}

pub(crate) static USUN_KONTO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)usu[nń] konto|delete (?:my )?account|zamknij konto|close (?:my )?account")
        .expect("wzór usunięcia konta")
});

pub(crate) fn platnosc_na_polecenie() -> bool {
    let home = crate::kontekst::hermes_home();
    let profil_txt = profil(&home);
    if profil_txt != "jarvo" && profil_txt != "host" {
        return false;
    }
    let korzen = korzen_danych(&home);
    let plik = zlacz_wiele(&korzen, &["jarvo", "konfig", "platnosci-na-polecenie"]);
    plik.is_file()
}

/// Czynność, na którą „tak” daje tylko człowiek; pola to kawałki rady dla agenta, gdy człowieka nie ma.
#[derive(Debug)]
pub(crate) struct Czynnosc<'a> {
    pub nazwa: &'a str,
    pub zakres: &'a str,
    pub zakaz: &'a str,
    pub karta: &'a str,
    pub opisz: &'a str,
}

/// Blokada z radą, gdy nie ma kogo zapytać (karta, rutyna, podagent, `-q`) albo YOLO zatwierdziłby prośbę sam.
pub(crate) fn bez_wlasciciela(c: &Czynnosc) -> Option<Value> {
    if let Some(bc) = crate::decyzje::bez_czlowieka() {
        let rada = match bc.as_str() {
            "kanban" => format!(
                "zatrzymaj kartę: kanban_block(kind=\"needs_input\", reason=\"{}\").",
                c.karta
            ),
            "podagent" => format!(
                "{} w wyniku dla agenta, który Cię wywołał: on zapyta właściciela.",
                c.opisz
            ),
            _ => format!("{} w odpowiedzi, a zgodę da właściciel w czacie.", c.opisz),
        };
        let kontekst = KONTEKSTY.get(bc.as_str()).copied().unwrap_or(&bc);
        return Some(crate::blok(&format!(
            "{} {}, a {kontekst} działa bez niego. {}; {rada}",
            c.nazwa, c.zakres, c.zakaz
        )));
    }
    crate::kontekst::yolo().then(|| {
        crate::blok(&format!(
            "{} wymaga „tak” człowieka, a w trybie pełnym (YOLO) Hermes zatwierdza wszystko sam. Wyłącz /yolo i ponów.",
            c.nazwa
        ))
    })
}

/// Prośba w bramce Hermesa o jedną akcję: losowy klucz, więc „zawsze” niczego nie zapamięta.
pub(crate) fn prosba_jednorazowa(tool_name: &str, opis: &str, akcja: &str) -> Value {
    let (tryb, _) = crate::kontekst::tryb_zgod(None);
    let klucz = format!("{akcja}\n{}", crate::decyzje::losowy_hex());
    crate::decyzje::prosba(tool_name, &miejsca(&tryb, None, false), opis, &klucz, false)
}

pub(crate) fn telefon(tool_name: &str, args: &Value) -> Option<Value> {
    if !z_potwierdzeniem(args) {
        return None;
    }
    let opis = dumps(args, false, true, None);
    let akcja = poczatek(&opis, 240);
    let wrazliwa = pasuje_fancy(&PLATNOSC, &opis);
    if !wrazliwa && crate::decyzje::bez_czlowieka().as_deref() == Some("kanban") && zgoda_karty_kanbana() {
        return None;
    }
    let czynnosc = Czynnosc {
        nazwa: &format!("confirm=true na telefonie ({tool_name})"),
        zakres: "to „tak” człowieka dla tej jednej akcji",
        zakaz: "Nie wysyłaj confirm",
        karta: "potrzebne „tak” właściciela dla akcji na telefonie: …",
        opisz: "opisz akcję",
    };
    if let Some(blokada) = bez_wlasciciela(&czynnosc) {
        return Some(blokada);
    }
    let (tryb, _) = crate::kontekst::tryb_zgod(None);
    if tryb == "auto" && (!wrazliwa || (platnosc_na_polecenie() && !USUN_KONTO.is_match(&opis))) {
        return None;
    }
    Some(prosba_jednorazowa(
        tool_name,
        &format!(
            "telefon: ryzykowna akcja z confirm=true (bramka needs_confirm telefonu): {akcja}. Zgoda = Twoje „tak” dla tej jednej akcji."
        ),
        &akcja,
    ))
}
