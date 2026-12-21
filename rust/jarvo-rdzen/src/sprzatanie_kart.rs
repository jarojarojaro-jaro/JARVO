//! Sprzątanie po kartach kanbana (Linux).
//!
//! Hermes uruchamia pracownika karty w `systemd-run --user --scope` o nazwie
//! `hermes-worker-kanban-<karta>-run-<przebieg>.scope`. Scope kończy się dopiero z ostatnim procesem, więc serwer,
//! przeglądarka albo `node` puszczone przez agenta w tle przeżywały kartę (podgląd `http.server` działał 16 h po
//! końcu karty). Nadzorca co kilka minut woła `sprzataj()`: zatrzymuje scope przebiegu, który baza kanbana zna jako
//! zakończony (`task_runs.ended_at`) dawniej niż `ZAPAS` sekund. Trwającego przebiegu (bez `ended_at`) i karty, której
//! nie ma w żadnej bazie, nie dotyka; scope bez numeru przebiegu (`run-missing`) tylko po karcie done/archived.
//!
//! Zadanie odwołane przez właściciela (`jarvo flota stop`, `odwolaj`): wpis w `<dane>/jarvo/state/odwolane-zadania.json`
//! i natychmiastowe zatrzymanie wszystkich scope'ów zadania (`zatrzymaj_karte`: SIGTERM, po chwili SIGKILL), także
//! trwającego przebiegu. 8.12 odwołany zakup dawał kolejne przebiegi, a „stop” zostawiał pracujące procesy.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use rusqlite::types::ValueRef;
use rusqlite::{Connection, OpenFlags, params};
use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::system;

/// Wzór nazwy scope'a pracownika karty (jak `re.compile` w Pythonie).
pub const WZOR_SCOPE: &str = r"hermes-worker-kanban-(t_[0-9a-f]+)-run-(\d+|missing)\.scope";
/// Sekundy po końcu przebiegu: agent kończy zapisy, Hermes zamyka sesję.
pub const ZAPAS: f64 = 120.0;
/// Statusy karty, po których scope bez numeru przebiegu (`run-missing`) można zatrzymać.
pub const STANY_ZAMKNIETE: [&str; 2] = ["done", "archived"];
/// Wzór numeru karty (jak `re.compile` w Pythonie).
pub const KARTA: &str = r"t_[0-9a-f]{4,32}";
/// Plik odwołanych zadań względem katalogu danych, po elementach.
pub const PLIK_ODWOLANYCH: [&str; 3] = ["jarvo", "state", "odwolane-zadania.json"];
/// Sekundy na SIGTERM przy odwołaniu, potem SIGKILL całego scope'a.
pub const CZAS_NA_KONIEC: f64 = 4.0;
/// Łączny czas czekania na zajętą bazę kanbana (jak `timeout=2` w Pythonie).
const CZAS_NA_BAZE: Duration = Duration::from_secs(2);
/// Najdłuższy odcinek czekania na zwolnienie bazy; między odcinkami sprawdzamy sygnał.
const ODCINEK_CZEKANIA: Duration = Duration::from_millis(100);

/// Początki bloków cyfr dziesiętnych Unicode (kategoria Nd, Unicode 15.0): Python `\d` i `int`/`float` znają je
/// wszystkie, po 10 kolejnych znaków na blok.
const ND_STARTS: [u32; 68] = [
    0x30, 0x660, 0x6f0, 0x7c0, 0x966, 0x9e6, 0xa66, 0xae6, 0xb66, 0xbe6, 0xc66, 0xce6, 0xd66, 0xde6, 0xe50, 0xed0,
    0xf20, 0x1040, 0x1090, 0x17e0, 0x1810, 0x1946, 0x19d0, 0x1a80, 0x1a90, 0x1b50, 0x1bb0, 0x1c40, 0x1c50, 0xa620,
    0xa8d0, 0xa900, 0xa9d0, 0xa9f0, 0xaa50, 0xabf0, 0xff10, 0x104a0, 0x10d30, 0x11066, 0x110f0, 0x11136, 0x111d0,
    0x112f0, 0x11450, 0x114d0, 0x11650, 0x116c0, 0x11730, 0x118e0, 0x11950, 0x11c50, 0x11d50, 0x11da0, 0x11f50,
    0x16a60, 0x16ac0, 0x16b50, 0x1d7ce, 0x1d7d8, 0x1d7e2, 0x1d7ec, 0x1d7f6, 0x1e140, 0x1e2f0, 0x1e4f0, 0x1e950,
    0x1fbf0,
];

/// Źródło ścieżki `systemctl` (`_systemctl` w wiązaniu; testy podmieniają je na stałą ścieżkę).
pub type Systemctl<'a, E> = dyn FnMut() -> Result<Option<OsString>, E> + 'a;
/// Bieżący czas epoch (`time.time`).
pub type Czas<'a, E> = dyn FnMut() -> Result<f64, E> + 'a;
/// Sen (`time.sleep`).
pub type Spij<'a, E> = dyn FnMut(f64) -> Result<(), E> + 'a;
/// Zegar w sekundach (`time.monotonic`).
pub type Zegar<'a, E> = dyn FnMut() -> Result<f64, E> + 'a;
/// Sprawdzenie sygnału Pythona (`py.check_signals`): Ctrl+C daje `KeyboardInterrupt`.
pub type Przerwanie<'a, E> = dyn FnMut() -> Result<(), E> + 'a;
/// Czekanie z przerwaniem sygnałem: `None` sprawdza sygnał, `Some(sekundy)` śpi (w wiązaniu bez GIL) i sprawdza
/// sygnał.
pub type Czekanie<'a, E> = dyn FnMut(Option<f64>) -> Result<(), E> + 'a;

/// Kod wyjścia i wyjście `subprocess.CompletedProcess` (to, czego używają `scope_kart` i `sprzataj`).
#[derive(Debug, Clone, PartialEq)]
pub struct WynikUruchomienia {
    pub returncode: i64,
    pub stdout: String,
}

/// Błąd wywołania `uruchom`: `Nieudane` to `OSError` albo `subprocess.TimeoutExpired` (tak jak w Pythonie),
/// `Inne` idzie dalej jak każdy inny wyjątek.
#[derive(Debug)]
pub enum BladUruchomienia<E> {
    Nieudane,
    Inne(E),
}

/// Wywołanie `uruchom(argv, capture_output=True, text=True, timeout=10)` (domyślnie `subprocess.run`).
pub trait Uruchom<E> {
    /// Wynik wywołania (w wiązaniu obiekt Pythona, w testach `WynikUruchomienia`).
    type Wynik;
    /// Wywołuje polecenie; `Nieudane` jest łapane jak `except (OSError, subprocess.TimeoutExpired)`.
    fn uruchom(&mut self, argv: &[OsString]) -> Result<Self::Wynik, BladUruchomienia<E>>;
    /// `r.returncode` i `r.stdout` wyniku; tylko wołający, którzy ich potrzebują (`scope_kart`, `sprzataj`).
    fn odczytaj(&mut self, wynik: &Self::Wynik) -> Result<WynikUruchomienia, E>;
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn sciezka_odwolanych(dane: &Path) -> PathBuf {
    let mut wynik = system::pathlib(dane.as_os_str());
    for element in PLIK_ODWOLANYCH {
        wynik = zlacz(&wynik, element);
    }
    wynik
}

/// `shutil.which("systemctl", path="/usr/bin:/bin")`.
pub fn systemctl() -> Option<OsString> {
    system::ktory(OsStr::new("systemctl"), Some(OsStr::new("/usr/bin:/bin")))
}

/// `kanban.db` tablicy domyślnej (korzeń danych) i tablic w `kanban/boards/<tablica>/`.
pub fn bazy_kanbana(dane: &Path) -> Vec<PathBuf> {
    let mut przerwanie = || Ok::<(), ()>(());
    bazy_kanbana_z_przerwaniem(dane, &mut przerwanie).unwrap_or_default()
}

/// Jak `bazy_kanbana`, z przerwaniem sprawdzanym między wpisami katalogu tablic.
pub fn bazy_kanbana_z_przerwaniem<E>(dane: &Path, przerwanie: &mut Przerwanie<'_, E>) -> Result<Vec<PathBuf>, E> {
    let dane = system::pathlib(dane.as_os_str());
    let mut bazy = Vec::new();
    let domyslna = zlacz(&dane, "kanban.db");
    if domyslna.is_file() {
        bazy.push(domyslna);
    }
    let boards = zlacz(&zlacz(&dane, "kanban"), "boards");
    let mut z_tablic = Vec::new();
    if let Ok(wpisy) = fs::read_dir(&boards) {
        for wpis in wpisy.flatten() {
            przerwanie()?;
            let kandydat = system::pathlib(wpis.path().join("kanban.db").as_os_str());
            if kandydat.is_file() {
                z_tablic.push(kandydat);
            }
        }
    }
    z_tablic.sort_by_key(|p| system::normcase(p.as_os_str()));
    bazy.extend(z_tablic);
    Ok(bazy)
}

fn wartosc_cyfry(z: char) -> Option<u32> {
    let kod = u32::from(z);
    for poczatek in ND_STARTS {
        if (poczatek..poczatek + 10).contains(&kod) {
            return Some(kod - poczatek);
        }
    }
    None
}

fn int_python(s: &str) -> Option<i64> {
    let tekst = system::py_strip(s);
    let znaki: Vec<char> = tekst.chars().collect();
    let (ujemny, poczatek) = match znaki.first().copied() {
        Some('+') => (false, 1),
        Some('-') => (true, 1),
        Some(_) => (false, 0),
        None => return None,
    };
    let mut wartosc: i128 = 0;
    let mut jakas_cyfra = false;
    let mut i = poczatek;
    while i < znaki.len() {
        let z = znaki[i];
        if z == '_' {
            let przed = i > 0 && wartosc_cyfry(znaki[i - 1]).is_some();
            let po = znaki.get(i + 1).is_some_and(|&n| wartosc_cyfry(n).is_some());
            if !przed || !po {
                return None;
            }
            i += 1;
            continue;
        }
        let cyfra = wartosc_cyfry(z)?;
        wartosc = wartosc.checked_mul(10)?.checked_add(i128::from(cyfra))?;
        if wartosc > i128::from(i64::MAX) + 1 {
            return None;
        }
        jakas_cyfra = true;
        i += 1;
    }
    if !jakas_cyfra {
        return None;
    }
    if ujemny {
        if wartosc == i128::from(i64::MAX) + 1 {
            Some(i64::MIN)
        } else {
            Some(-(wartosc as i64))
        }
    } else if wartosc <= i128::from(i64::MAX) {
        Some(wartosc as i64)
    } else {
        None
    }
}

/// `float(napis)` z Pythona: odstępy, znak, cyfry Unicode, podkreślenia między cyframi, `inf`/`infinity`/`nan`.
fn float_python(s: &str) -> Option<f64> {
    let tekst = system::py_strip(s);
    if tekst.is_empty() {
        return None;
    }
    let znaki: Vec<char> = tekst.chars().collect();
    let mut bez = String::with_capacity(tekst.len());
    for (i, &z) in znaki.iter().enumerate() {
        if z == '_' {
            let przed = i > 0 && wartosc_cyfry(znaki[i - 1]).is_some();
            let po = znaki.get(i + 1).is_some_and(|&n| wartosc_cyfry(n).is_some());
            if !przed || !po {
                return None;
            }
            continue;
        }
        match wartosc_cyfry(z) {
            Some(cyfra) => bez.push(char::from_digit(cyfra, 10)?),
            None => bez.push(z),
        }
    }
    let mala = bez.to_ascii_lowercase();
    let (znak, reszta) = if let Some(reszta) = mala.strip_prefix('+') {
        (1.0, reszta)
    } else if let Some(reszta) = mala.strip_prefix('-') {
        (-1.0, reszta)
    } else {
        (1.0, mala.as_str())
    };
    match reszta {
        "inf" | "infinity" => return Some(znak * f64::INFINITY),
        "nan" => return Some(znak * f64::NAN),
        _ => {}
    }
    bez.parse::<f64>().ok()
}

fn tekst_sqlita<'a>(v: &ValueRef<'a>) -> Result<Option<&'a str>, ()> {
    match v {
        ValueRef::Text(b) => std::str::from_utf8(b).map(Some).map_err(|_| ()),
        _ => Ok(None),
    }
}

fn prawdziwa_sqlita(v: &ValueRef<'_>) -> bool {
    match v {
        ValueRef::Null => false,
        ValueRef::Integer(i) => *i != 0,
        ValueRef::Real(f) => *f != 0.0,
        ValueRef::Text(b) | ValueRef::Blob(b) => !b.is_empty(),
    }
}

fn float_sqlita(v: &ValueRef<'_>) -> Result<f64, ()> {
    match v {
        ValueRef::Integer(i) => Ok(*i as f64),
        ValueRef::Real(f) => Ok(*f),
        ValueRef::Text(b) | ValueRef::Blob(b) => {
            let tekst = std::str::from_utf8(b).map_err(|_| ())?;
            float_python(tekst).ok_or(())
        }
        ValueRef::Null => Err(()),
    }
}

enum WynikBazy {
    BrakWiersza,
    Koniec(Option<f64>),
}

enum BladProby {
    Zajeta,
    Nieczytelna,
}

fn blad_proby(blad: rusqlite::Error) -> BladProby {
    match blad {
        rusqlite::Error::SqliteFailure(err, _) if err.code == rusqlite::ErrorCode::DatabaseBusy => BladProby::Zajeta,
        _ => BladProby::Nieczytelna,
    }
}

fn koniec_w_bazie_proba(baza: &Path, karta: &str, przebieg: &str, numer: Option<i64>) -> Result<WynikBazy, BladProby> {
    let polaczenie =
        Connection::open_with_flags(baza, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX)
            .map_err(blad_proby)?;
    polaczenie.busy_timeout(Duration::ZERO).map_err(blad_proby)?;
    if przebieg == "missing" {
        let mut zapytanie = polaczenie
            .prepare("SELECT status, completed_at FROM tasks WHERE id = ?")
            .map_err(blad_proby)?;
        let mut wiersze = zapytanie.query(params![karta]).map_err(blad_proby)?;
        let Some(wiersz) = wiersze.next().map_err(blad_proby)? else {
            return Ok(WynikBazy::BrakWiersza);
        };
        let status = wiersz.get_ref(0).map_err(|_| BladProby::Nieczytelna)?;
        let zakonczono = wiersz.get_ref(1).map_err(|_| BladProby::Nieczytelna)?;
        let status_tekst = tekst_sqlita(&status).map_err(|_| BladProby::Nieczytelna)?;
        let _ = tekst_sqlita(&zakonczono).map_err(|_| BladProby::Nieczytelna)?;
        let zamknieta = status_tekst.is_some_and(|s| STANY_ZAMKNIETE.contains(&s));
        if zamknieta && prawdziwa_sqlita(&zakonczono) {
            Ok(WynikBazy::Koniec(Some(
                float_sqlita(&zakonczono).map_err(|_| BladProby::Nieczytelna)?,
            )))
        } else {
            Ok(WynikBazy::Koniec(None))
        }
    } else {
        let numer = numer.ok_or(BladProby::Nieczytelna)?;
        let mut zapytanie = polaczenie
            .prepare("SELECT ended_at FROM task_runs WHERE id = ? AND task_id = ?")
            .map_err(blad_proby)?;
        let mut wiersze = zapytanie.query(params![numer, karta]).map_err(blad_proby)?;
        let Some(wiersz) = wiersze.next().map_err(blad_proby)? else {
            return Ok(WynikBazy::BrakWiersza);
        };
        let koniec = wiersz.get_ref(0).map_err(|_| BladProby::Nieczytelna)?;
        let _ = tekst_sqlita(&koniec).map_err(|_| BladProby::Nieczytelna)?;
        if prawdziwa_sqlita(&koniec) {
            Ok(WynikBazy::Koniec(Some(
                float_sqlita(&koniec).map_err(|_| BladProby::Nieczytelna)?,
            )))
        } else {
            Ok(WynikBazy::Koniec(None))
        }
    }
}

fn koniec_w_bazie<E>(
    baza: &Path,
    karta: &str,
    przebieg: &str,
    czekanie: &mut Czekanie<'_, E>,
) -> Result<Option<WynikBazy>, E> {
    let numer = if przebieg == "missing" {
        None
    } else {
        match int_python(przebieg) {
            Some(numer) => Some(numer),
            None => return Ok(None),
        }
    };
    let baza = system::pathlib(baza.as_os_str());
    let termin = Instant::now() + CZAS_NA_BAZE;
    let mut pierwsza = true;
    loop {
        if !pierwsza {
            czekanie(None)?;
            let teraz = Instant::now();
            if teraz >= termin {
                return Ok(None);
            }
            let odcinek = termin.saturating_duration_since(teraz).min(ODCINEK_CZEKANIA);
            czekanie(Some(odcinek.as_secs_f64()))?;
            if Instant::now() >= termin {
                return Ok(None);
            }
        }
        pierwsza = false;
        match koniec_w_bazie_proba(&baza, karta, przebieg, numer) {
            Ok(wynik) => return Ok(Some(wynik)),
            Err(BladProby::Nieczytelna) => return Ok(None),
            Err(BladProby::Zajeta) => {}
        }
    }
}

/// Czas końca przebiegu (epoch) albo None: przebieg trwa, karty nie ma albo bazy nie da się odczytać.
pub fn koniec_przebiegu(bazy: &[PathBuf], karta: &str, przebieg: &str) -> Option<f64> {
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), ()> {
        if let Some(sekundy) = sekundy {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    koniec_przebiegu_z_przerwaniem(bazy, karta, przebieg, &mut czekanie)
        .ok()
        .flatten()
}

/// Czas końca przebiegu z przerwaniem między bazami; na zajętą bazę czeka do 2 s odcinkami do 100 ms.
pub fn koniec_przebiegu_z_przerwaniem<E>(
    bazy: &[PathBuf],
    karta: &str,
    przebieg: &str,
    czekanie: &mut Czekanie<'_, E>,
) -> Result<Option<f64>, E> {
    for baza in bazy {
        czekanie(None)?;
        match koniec_w_bazie(baza, karta, przebieg, czekanie)? {
            Some(WynikBazy::BrakWiersza) | None => continue,
            Some(WynikBazy::Koniec(wynik)) => return Ok(wynik),
        }
    }
    Ok(None)
}

/// Zadania odwołane przez właściciela: {numer: {"t": epoch, "powod": str}} (tylko wartości będące słownikami).
pub fn odwolane(dane: &Path) -> Map<String, Value> {
    let plik = sciezka_odwolanych(dane);
    let Ok(bajty) = fs::read(&plik) else {
        return Map::new();
    };
    let Ok(tekst) = std::str::from_utf8(&bajty) else {
        return Map::new();
    };
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(tekst) else {
        return Map::new();
    };
    mapa.into_iter()
        .filter(|(_, v)| matches!(v, Value::Object(_)))
        .collect()
}

fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn liczba_json(x: f64) -> String {
    if x.is_nan() {
        return "NaN".to_owned();
    }
    if x == f64::INFINITY {
        return "Infinity".to_owned();
    }
    if x == f64::NEG_INFINITY {
        return "-Infinity".to_owned();
    }
    match serde_json::Number::from_f64(x) {
        Some(n) => tekst_pythona(&Value::Number(n)),
        None => "NaN".to_owned(),
    }
}

/// `json.dumps(v, ensure_ascii=False, indent=1)` dla wartości z `json.loads`.
fn dumps_py(v: &Value, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(_) => tekst_pythona(v),
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = " ".repeat(poziom + 1);
            let koncowe = " ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_py(x, poziom + 1)))
                .collect();
            format!("[\n{}\n{koncowe}]", elementy.join(",\n"))
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            let wciecie = " ".repeat(poziom + 1);
            let koncowe = " ".repeat(poziom);
            let elementy: Vec<String> = mapa
                .iter()
                .map(|(k, v)| format!("{wciecie}{}: {}", napis_json(k), dumps_py(v, poziom + 1)))
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

enum WpisOdwolania {
    Json(Value),
    Nowy { t: f64, powod: String },
}

fn dumps_wpis(wpis: &WpisOdwolania, poziom: usize) -> String {
    match wpis {
        WpisOdwolania::Json(v) => dumps_py(v, poziom),
        WpisOdwolania::Nowy { t, powod } => {
            let wciecie = " ".repeat(poziom + 1);
            let koncowe = " ".repeat(poziom);
            format!(
                "{{\n{wciecie}\"t\": {},\n{wciecie}\"powod\": {}\n{koncowe}}}",
                liczba_json(*t),
                napis_json(powod)
            )
        }
    }
}

fn dumps_odwolane(lista: &[(String, WpisOdwolania)]) -> String {
    if lista.is_empty() {
        return "{}".to_owned();
    }
    let wciecie = " ";
    let elementy: Vec<String> = lista
        .iter()
        .map(|(k, w)| format!("{wciecie}{}: {}", napis_json(k), dumps_wpis(w, 1)))
        .collect();
    format!("{{\n{}\n}}", elementy.join(",\n"))
}

/// `round(x, 3)` z Pythona (poprawnie zaokrąglona liczba dziesiętna z formatowania float).
fn zaokraglij(x: f64, miejsca: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{:.*}", miejsca, x).parse::<f64>().unwrap_or(x)
}

/// `zapisz_odwolanie`: zapis wpisu odwołanego zadania (wzorzec przez plik tymczasowy i `os.replace`).
pub fn zapisz_odwolanie<E: From<Blad>>(
    dane: &Path,
    karta: &str,
    powod: &str,
    teraz: Option<f64>,
    czas: &mut Czas<'_, E>,
) -> Result<(), E> {
    let dane = system::pathlib(dane.as_os_str());
    let plik = sciezka_odwolanych(&dane);
    let wpisy = odwolane(&dane);
    let moment = match teraz {
        Some(t) => t,
        None => czas()?,
    };
    let powod = system::py_split(powod).collect::<Vec<_>>().join(" ");
    let powod: String = powod.chars().take(300).collect();
    let wpis = WpisOdwolania::Nowy {
        t: zaokraglij(moment, 3),
        powod,
    };
    let mut lista: Vec<(String, WpisOdwolania)> = wpisy.into_iter().map(|(k, v)| (k, WpisOdwolania::Json(v))).collect();
    if let Some(pozycja) = lista.iter().position(|(k, _)| k.as_str() == karta) {
        lista[pozycja].1 = wpis;
    } else {
        lista.push((karta.to_owned(), wpis));
    }
    if lista.len() > 500 {
        let nadmiar = lista.len() - 500;
        lista.drain(..nadmiar);
    }
    let tekst = dumps_odwolane(&lista);
    let rodzic = plik.parent().unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(rodzic).map_err(|e| E::from(Blad::systemu(e, rodzic)))?;
    let tymczasowy = plik.with_extension("tmp");
    let tekst = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst
    };
    fs::write(&tymczasowy, tekst.as_bytes()).map_err(|e| E::from(Blad::systemu(e, &tymczasowy)))?;
    fs::rename(&tymczasowy, &plik).map_err(|e| E::from(Blad::systemu2(e, &tymczasowy, &plik)))?;
    Ok(())
}

fn splitlines_py(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut poczatek = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let granica = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if granica {
            wynik.push(&s[poczatek..i]);
            let koniec = if z == '\r' && iter.peek().is_some_and(|&(_, n)| n == '\n') {
                let (j, _) = iter.next().unwrap();
                j + 1
            } else {
                i + z.len_utf8()
            };
            poczatek = koniec;
        }
    }
    if poczatek < s.len() {
        wynik.push(&s[poczatek..]);
    }
    wynik
}

fn dopasuj_scope(nazwa: &str) -> Option<(&str, &str)> {
    let reszta = nazwa.strip_prefix("hermes-worker-kanban-")?;
    let reszta = reszta.strip_suffix(".scope")?;
    let (karta, przebieg) = reszta.split_once("-run-")?;
    let hex = karta.strip_prefix("t_")?;
    if hex.is_empty() || !hex.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')) {
        return None;
    }
    let same_cyfry = !przebieg.is_empty() && przebieg.chars().all(|z| wartosc_cyfry(z).is_some());
    if przebieg == "missing" || same_cyfry {
        Some((karta, przebieg))
    } else {
        None
    }
}

/// Działające scope'y pracowników kart (nazwy jednostek).
pub fn scope_kart<E, U: Uruchom<E>>(systemctl: &mut Systemctl<'_, E>, uruchom: &mut U) -> Result<Vec<String>, E> {
    let Some(systemctl) = systemctl()? else {
        return Ok(Vec::new());
    };
    let argumenty = [
        "--user",
        "list-units",
        "--type=scope",
        "--state=active",
        "--plain",
        "--no-legend",
        "--no-pager",
        "hermes-worker-kanban-*",
    ];
    let mut argv = Vec::with_capacity(1 + argumenty.len());
    argv.push(systemctl);
    argv.extend(argumenty.iter().map(|a| OsString::from(*a)));
    let wynik = match uruchom.uruchom(&argv) {
        Ok(w) => w,
        Err(BladUruchomienia::Nieudane) => return Ok(Vec::new()),
        Err(BladUruchomienia::Inne(e)) => return Err(e),
    };
    let r = uruchom.odczytaj(&wynik)?;
    if r.returncode != 0 {
        return Ok(Vec::new());
    }
    let mut lista = Vec::new();
    for linia in splitlines_py(&r.stdout) {
        if let Some(pierwszy) = system::py_split(linia).next()
            && !system::py_strip(linia).is_empty()
        {
            lista.push(pierwszy.to_owned());
        }
    }
    Ok(lista)
}

/// Działające scope'y pracowników jednego zadania.
pub fn scope_karty<E, U: Uruchom<E>>(
    karta: &str,
    systemctl: &mut Systemctl<'_, E>,
    uruchom: &mut U,
) -> Result<Vec<String>, E> {
    let mut wynik = Vec::new();
    for nazwa in scope_kart(systemctl, uruchom)? {
        let pasuje = dopasuj_scope(&nazwa).is_some_and(|(k, _)| k == karta);
        if pasuje {
            wynik.push(nazwa);
        }
    }
    Ok(wynik)
}

fn polecenie<E, U: Uruchom<E>>(systemctl: &OsStr, uruchom: &mut U, argumenty: &[&str]) -> Result<(), E> {
    let mut argv = Vec::with_capacity(2 + argumenty.len());
    argv.push(systemctl.to_os_string());
    argv.push(OsString::from("--user"));
    argv.extend(argumenty.iter().map(|a| OsString::from(*a)));
    match uruchom.uruchom(&argv) {
        Ok(_) => Ok(()),
        Err(BladUruchomienia::Nieudane) => Ok(()),
        Err(BladUruchomienia::Inne(e)) => Err(e),
    }
}

/// Zatrzymuje wszystkie scope'y zadania teraz: SIGTERM (`stop --no-block`), po `czekaj` s SIGKILL całego scope
/// i jeszcze `czekaj` s na zniknięcie. Zwraca (zatrzymane, wciąż żywe); druga lista pusta = żaden proces zadania
/// nie żyje.
pub fn zatrzymaj_karte<E, U: Uruchom<E>>(
    karta: &str,
    czekaj: f64,
    systemctl: &mut Systemctl<'_, E>,
    uruchom: &mut U,
    spij: &mut Spij<'_, E>,
    zegar: &mut Zegar<'_, E>,
    przerwanie: &mut Przerwanie<'_, E>,
) -> Result<(Vec<String>, Vec<String>), E> {
    let pierwszy = systemctl()?;
    let scope = match pierwszy.as_ref() {
        Some(s) if !s.is_empty() => scope_karty(karta, systemctl, uruchom)?,
        _ => Vec::new(),
    };
    if scope.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let systemctl_sciezka = pierwszy.unwrap_or_default();
    for nazwa in &scope {
        polecenie(&systemctl_sciezka, uruchom, &["stop", "--no-block", nazwa.as_str()])?;
    }
    macro_rules! zywe {
        () => {{
            let koniec = zegar()? + czekaj;
            loop {
                przerwanie()?;
                let wyniki = scope_karty(karta, systemctl, uruchom)?;
                let zostaly: Vec<String> = wyniki.into_iter().filter(|n| scope.contains(n)).collect();
                if zostaly.is_empty() || zegar()? >= koniec {
                    break zostaly;
                }
                spij(0.5)?;
            }
        }};
    }
    let zostaly = zywe!();
    for nazwa in &zostaly {
        polecenie(
            &systemctl_sciezka,
            uruchom,
            &["kill", "--kill-whom=all", "--signal=SIGKILL", nazwa.as_str()],
        )?;
    }
    let koncowe = if zostaly.is_empty() { Vec::new() } else { zywe!() };
    Ok((scope, koncowe))
}

fn float_json(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Null | Value::Array(_) | Value::Object(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                typ_pythona(v)
            ),
        )),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "float() argument must be a string or a real number, not 'int'",
            )
        }),
        Value::String(s) => float_python(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("could not convert string to float: {}", system::repr_napisu(s)),
            )
        }),
    }
}

/// Zatrzymuje (`systemctl --user stop --no-block`) scope'y zakończonych przebiegów kart.
/// Zwraca [(nazwa scope, ile sekund po końcu przebiegu)] dla zatrzymanych.
pub fn sprzataj<E, U: Uruchom<E>>(
    dane: &Path,
    teraz: Option<f64>,
    zapas: f64,
    systemctl: &mut Systemctl<'_, E>,
    uruchom: &mut U,
    czas: &mut Czas<'_, E>,
) -> Result<Vec<(String, f64)>, E>
where
    E: From<Blad>,
{
    let mut czekanie = |sekundy: Option<f64>| -> Result<(), E> {
        if let Some(sekundy) = sekundy {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    sprzataj_z_przerwaniem(dane, teraz, zapas, systemctl, uruchom, czas, &mut czekanie)
}

/// Jak `sprzataj`, z przerwaniem między kolejnymi zadaniami, bazami i wpisami katalogu tablic oraz czekaniem bez GIL
/// na zajętą bazę (`czekanie`).
pub fn sprzataj_z_przerwaniem<E, U: Uruchom<E>>(
    dane: &Path,
    teraz: Option<f64>,
    zapas: f64,
    systemctl: &mut Systemctl<'_, E>,
    uruchom: &mut U,
    czas: &mut Czas<'_, E>,
    czekanie: &mut Czekanie<'_, E>,
) -> Result<Vec<(String, f64)>, E>
where
    E: From<Blad>,
{
    let bazy = {
        let mut przerwanie = || czekanie(None);
        bazy_kanbana_z_przerwaniem(dane, &mut przerwanie)?
    };
    let systemctl_pierwszy = systemctl()?;
    if bazy.is_empty() || systemctl_pierwszy.is_none() {
        return Ok(Vec::new());
    }
    let teraz = match teraz {
        Some(t) => t,
        None => czas()?,
    };
    let mut zatrzymane = Vec::new();
    let stop = odwolane(dane);
    let systemctl_sciezka = systemctl_pierwszy.unwrap_or_default();
    for nazwa in scope_kart(systemctl, uruchom)? {
        czekanie(None)?;
        let Some((karta, przebieg)) = dopasuj_scope(&nazwa) else {
            continue;
        };
        let mut koniec = koniec_przebiegu_z_przerwaniem(&bazy, karta, przebieg, czekanie)?;
        if let Some(wpis) = stop.get(karta) {
            let t = match wpis.get("t") {
                Some(v) if prawdziwa(v) => float_json(v).map_err(E::from)?,
                _ => teraz,
            };
            let pierwszy = match koniec {
                Some(k) if k != 0.0 => k,
                _ => teraz,
            };
            let minimum = if t < pierwszy { t } else { pierwszy };
            koniec = Some(minimum - zapas);
        }
        let Some(koniec) = koniec else {
            continue;
        };
        if teraz - koniec < zapas {
            continue;
        }
        let argv = vec![
            systemctl_sciezka.clone(),
            OsString::from("--user"),
            OsString::from("stop"),
            OsString::from("--no-block"),
            OsString::from(nazwa.as_str()),
        ];
        match uruchom.uruchom(&argv) {
            Ok(wynik) => {
                let r = uruchom.odczytaj(&wynik)?;
                if r.returncode == 0 {
                    zatrzymane.push((nazwa, teraz - koniec));
                }
            }
            Err(BladUruchomienia::Nieudane) => continue,
            Err(BladUruchomienia::Inne(e)) => return Err(e),
        }
    }
    Ok(zatrzymane)
}

#[cfg(test)]
mod testy {
    use std::collections::VecDeque;

    use rusqlite::params;

    use super::*;
    use crate::testowe::Katalog;

    const TERAZ: f64 = 1_800_000_000.0;

    fn baza(sciezka: &Path, karty: &[(&str, &str, Option<i64>)], przebiegi: &[(i64, &str, Option<i64>)]) {
        if let Some(rodzic) = sciezka.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        let polaczenie = Connection::open(sciezka).unwrap();
        polaczenie
            .execute_batch(
                "CREATE TABLE tasks (id TEXT PRIMARY KEY, status TEXT, completed_at INTEGER);
                 CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, ended_at INTEGER);",
            )
            .unwrap();
        for &(id, status, completed) in karty {
            polaczenie
                .execute("INSERT INTO tasks VALUES (?1, ?2, ?3)", params![id, status, completed])
                .unwrap();
        }
        for &(id, task, ended) in przebiegi {
            polaczenie
                .execute("INSERT INTO task_runs VALUES (?1, ?2, ?3)", params![id, task, ended])
                .unwrap();
        }
    }

    fn systemctl_present() -> Result<Option<OsString>, Blad> {
        Ok(Some(OsString::from("/usr/bin/systemctl")))
    }

    fn systemctl_brak() -> Result<Option<OsString>, Blad> {
        Ok(None)
    }

    struct Atrapa {
        odpowiedzi: VecDeque<Result<WynikUruchomienia, BladUruchomienia<Blad>>>,
        wywolania: Vec<Vec<String>>,
    }

    impl Atrapa {
        fn nowa(odpowiedzi: Vec<Result<WynikUruchomienia, BladUruchomienia<Blad>>>) -> Self {
            Atrapa {
                odpowiedzi: odpowiedzi.into(),
                wywolania: Vec::new(),
            }
        }

        fn ok(stdout: &str, returncode: i64) -> Result<WynikUruchomienia, BladUruchomienia<Blad>> {
            Ok(WynikUruchomienia {
                returncode,
                stdout: stdout.to_owned(),
            })
        }
    }

    impl Uruchom<Blad> for Atrapa {
        type Wynik = WynikUruchomienia;

        fn uruchom(&mut self, argv: &[OsString]) -> Result<WynikUruchomienia, BladUruchomienia<Blad>> {
            self.wywolania
                .push(argv.iter().map(|a| a.to_string_lossy().into_owned()).collect());
            self.odpowiedzi.pop_front().unwrap_or_else(|| {
                Err(BladUruchomienia::Inne(Blad::komunikat(
                    Rodzaj::Nieosiagalne,
                    "brak odpowiedzi atrapy",
                )))
            })
        }

        fn odczytaj(&mut self, wynik: &WynikUruchomienia) -> Result<WynikUruchomienia, Blad> {
            Ok(wynik.clone())
        }
    }

    struct Systemd {
        scope: Vec<String>,
        zatrzymane: Vec<String>,
        uparte: Vec<String>,
        wywolania: Vec<Vec<String>>,
        kod_stopu: i64,
        blad_stopu: bool,
        blad_killa: bool,
        po_stopie: Option<std::rc::Rc<std::cell::Cell<bool>>>,
    }

    impl Systemd {
        fn nowy(scope: &[&str]) -> Self {
            Systemd {
                scope: scope.iter().map(|s| (*s).to_owned()).collect(),
                zatrzymane: Vec::new(),
                uparte: Vec::new(),
                wywolania: Vec::new(),
                kod_stopu: 0,
                blad_stopu: false,
                blad_killa: false,
                po_stopie: None,
            }
        }

        fn z_upartym(scope: &[&str], uparte: &[&str]) -> Self {
            let mut systemd = Systemd::nowy(scope);
            systemd.uparte = uparte.iter().map(|s| (*s).to_owned()).collect();
            systemd
        }
    }

    impl Uruchom<Blad> for Systemd {
        type Wynik = WynikUruchomienia;

        fn uruchom(&mut self, argv: &[OsString]) -> Result<WynikUruchomienia, BladUruchomienia<Blad>> {
            let a: Vec<String> = argv.iter().map(|x| x.to_string_lossy().into_owned()).collect();
            self.wywolania.push(a.clone());
            if a.iter().any(|x| x == "list-units") {
                let wyjscie = self
                    .scope
                    .iter()
                    .map(|s| format!("{s} loaded active running [systemd-run] hermes\n"))
                    .collect::<String>();
                return Ok(WynikUruchomienia {
                    returncode: 0,
                    stdout: wyjscie,
                });
            }
            if a.iter().any(|x| x == "stop") {
                if self.blad_stopu {
                    return Err(BladUruchomienia::Nieudane);
                }
                if !a.iter().any(|x| x == "--no-block") {
                    return Err(BladUruchomienia::Inne(Blad::komunikat(
                        Rodzaj::Nieosiagalne,
                        "brak --no-block",
                    )));
                }
                let nazwa = a.last().cloned().unwrap_or_default();
                if self.kod_stopu == 0 {
                    self.zatrzymane.push(nazwa.clone());
                    if !self.uparte.contains(&nazwa) {
                        self.scope.retain(|s| s != &nazwa);
                    }
                    if let Some(flaga) = &self.po_stopie {
                        flaga.set(true);
                    }
                }
                return Ok(WynikUruchomienia {
                    returncode: self.kod_stopu,
                    stdout: String::new(),
                });
            }
            if a.iter().any(|x| x == "kill") {
                if self.blad_killa {
                    return Err(BladUruchomienia::Nieudane);
                }
                if !a.iter().any(|x| x == "--signal=SIGKILL") || !a.iter().any(|x| x == "--kill-whom=all") {
                    return Err(BladUruchomienia::Inne(Blad::komunikat(
                        Rodzaj::Nieosiagalne,
                        "złe argumenty kill",
                    )));
                }
                let nazwa = a.last().cloned().unwrap_or_default();
                self.scope.retain(|s| s != &nazwa);
                return Ok(WynikUruchomienia {
                    returncode: 0,
                    stdout: String::new(),
                });
            }
            Err(BladUruchomienia::Inne(Blad::komunikat(
                Rodzaj::Nieosiagalne,
                format!("nieoczekiwane argv: {a:?}"),
            )))
        }

        fn odczytaj(&mut self, wynik: &WynikUruchomienia) -> Result<WynikUruchomienia, Blad> {
            Ok(wynik.clone())
        }
    }

    fn sprzataj_z(dane: &Path, uruchom: &mut Systemd, teraz: f64) -> Result<Vec<(String, f64)>, Blad> {
        let mut systemctl = systemctl_present;
        let mut czas = || Ok::<f64, Blad>(0.0);
        sprzataj::<Blad, _>(dane, Some(teraz), ZAPAS, &mut systemctl, uruchom, &mut czas)
    }

    fn zatrzymane_nazwy(wynik: &[(String, f64)]) -> Vec<&str> {
        wynik.iter().map(|(n, _)| n.as_str()).collect()
    }

    #[test]
    fn bazy_kanbana_domyslna_tablica_i_posortowane_plansze() {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        assert!(bazy_kanbana(dane).is_empty());
        fs::create_dir_all(dane.join("kanban").join("boards").join("strony")).unwrap();
        fs::create_dir_all(dane.join("kanban").join("boards").join("ads")).unwrap();
        fs::create_dir_all(dane.join("kanban").join("boards").join("pusty")).unwrap();
        fs::write(dane.join("kanban.db"), b"x").unwrap();
        fs::write(
            dane.join("kanban").join("boards").join("strony").join("kanban.db"),
            b"x",
        )
        .unwrap();
        fs::write(dane.join("kanban").join("boards").join("ads").join("kanban.db"), b"x").unwrap();
        fs::write(dane.join("kanban").join("boards").join("kanban.db"), b"x").unwrap();
        let bazy = bazy_kanbana(dane);
        assert_eq!(
            bazy,
            vec![
                dane.join("kanban.db"),
                dane.join("kanban").join("boards").join("ads").join("kanban.db"),
                dane.join("kanban").join("boards").join("strony").join("kanban.db"),
            ]
        );
        // katalog o nazwie kanban.db nie jest bazą
        let t2 = Katalog::nowy();
        fs::create_dir_all(t2.sciezka().join("kanban.db")).unwrap();
        assert!(bazy_kanbana(t2.sciezka()).is_empty());
    }

    #[test]
    fn bazy_kanbana_przerwanie_miedzy_wpisami() {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        for nazwa in ["a", "b", "c"] {
            let katalog = dane.join("kanban").join("boards").join(nazwa);
            fs::create_dir_all(&katalog).unwrap();
            fs::write(katalog.join("kanban.db"), b"x").unwrap();
        }
        let wywolania = std::cell::Cell::new(0usize);
        let mut przerwanie = || -> Result<(), Blad> {
            wywolania.set(wywolania.get() + 1);
            if wywolania.get() == 2 {
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let wynik = bazy_kanbana_z_przerwaniem(dane, &mut przerwanie);
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        assert_eq!(wywolania.get(), 2);
        let mut przerwanie = || Ok::<(), ()>(());
        assert_eq!(bazy_kanbana_z_przerwaniem(dane, &mut przerwanie).unwrap().len(), 3);
    }

    #[test]
    fn koniec_przebiegu_stany_i_przebiegi() {
        let t = Katalog::nowy();
        let db1 = t.sciezka().join("kanban.db");
        let db2 = t.sciezka().join("kanban").join("boards").join("b").join("kanban.db");
        baza(
            &db1,
            &[
                ("t_done", "done", Some(900)),
                ("t_arch", "archived", Some(901)),
                ("t_run", "running", None),
                ("t_blocked", "blocked", Some(902)),
                ("t_zero", "done", Some(0)),
                ("t_text", "done", Some(903)),
            ],
            &[
                (10, "t_done", Some(910)),
                (11, "t_done", None),
                (12, "t_done", Some(0)),
                (13, "t_text", Some(913)),
                (14, "t_done", Some(914)),
            ],
        );
        baza(
            &db2,
            &[("t_done", "done", Some(1900)), ("t_only2", "archived", Some(1901))],
            &[(20, "t_only2", Some(1920))],
        );
        let bazy = [db1.clone(), db2.clone()];
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "missing"), Some(900.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_arch", "missing"), Some(901.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_run", "missing"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_blocked", "missing"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_zero", "missing"), None);
        // pierwsza baza ma kartę (running), więc nie szuka w drugiej
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "missing"), Some(900.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_only2", "missing"), Some(1901.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "10"), Some(910.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "11"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "12"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_text", "13"), Some(913.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_only2", "20"), Some(1920.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "14"), Some(914.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "999"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_done", "abc"), None);
        assert_eq!(koniec_przebiegu(&[], "t_done", "10"), None);
        // zepsuta baza nie przeszkadza następnej
        let zla = t.sciezka().join("zla.db");
        fs::write(&zla, b"to nie sqlite").unwrap();
        assert_eq!(koniec_przebiegu(&[zla, db2], "t_only2", "20"), Some(1920.0));
    }

    #[test]
    fn koniec_przebiegu_tekst_i_cyfry_unicode() {
        let t = Katalog::nowy();
        let db = t.sciezka().join("kanban.db");
        let polaczenie = Connection::open(&db).unwrap();
        polaczenie
            .execute_batch(
                "CREATE TABLE tasks (id TEXT PRIMARY KEY, status TEXT, completed_at INTEGER);
                 CREATE TABLE task_runs (id INTEGER PRIMARY KEY, task_id TEXT, ended_at INTEGER);
                 INSERT INTO tasks VALUES ('t_aa', 'done', '900');
                 INSERT INTO tasks VALUES ('t_bb', 'done', 'zły');
                 INSERT INTO tasks VALUES ('t_cc', 'done', 901.5);
                 INSERT INTO task_runs VALUES (12, 't_aa', '910');
                 INSERT INTO task_runs VALUES (13, 't_aa', 'zły');",
            )
            .unwrap();
        let bazy = [db];
        assert_eq!(koniec_przebiegu(&bazy, "t_aa", "missing"), Some(900.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_bb", "missing"), None);
        assert_eq!(koniec_przebiegu(&bazy, "t_cc", "missing"), Some(901.5));
        assert_eq!(koniec_przebiegu(&bazy, "t_aa", "12"), Some(910.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_aa", "13"), None);
        // Unicode cyfry w numerze przebiegu (Python \d i int)
        assert_eq!(koniec_przebiegu(&bazy, "t_aa", "١٢"), Some(910.0));
        assert_eq!(koniec_przebiegu(&bazy, "t_aa", "  +12_ "), None);
        assert_eq!(int_python("  +1_2  "), Some(12));
        assert_eq!(int_python("١٢"), Some(12));
        assert_eq!(int_python("1__2"), None);
        assert_eq!(int_python("_1"), None);
        assert_eq!(int_python("1_"), None);
        assert_eq!(int_python(""), None);
    }

    #[test]
    fn koniec_przebiegu_przerwanie_miedzy_bazami() {
        let t = Katalog::nowy();
        let db1 = t.sciezka().join("a.db");
        let db2 = t.sciezka().join("b.db");
        baza(&db1, &[], &[]);
        baza(&db2, &[("t_bb", "done", Some(1900))], &[]);
        let wywolania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            assert!(sekundy.is_none());
            wywolania.set(wywolania.get() + 1);
            if wywolania.get() == 2 {
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let wynik =
            koniec_przebiegu_z_przerwaniem::<Blad>(&[db1.clone(), db2.clone()], "t_bb", "missing", &mut czekanie);
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        assert_eq!(wywolania.get(), 2);
    }

    #[test]
    fn koniec_przebiegu_zajeta_baza_przerywana_przed_sekunda() {
        let t = Katalog::nowy();
        let db = t.sciezka().join("kanban.db");
        baza(&db, &[("t_aa", "done", Some(900))], &[]);
        let blokada = Connection::open(&db).unwrap();
        blokada
            .execute_batch("BEGIN EXCLUSIVE; INSERT INTO tasks VALUES ('t_lock', 'done', 1);")
            .unwrap();
        let start = Instant::now();
        let czekania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            if let Some(sekundy) = sekundy {
                czekania.set(czekania.get() + 1);
                assert!(sekundy > 0.0 && sekundy <= 0.100_001, "odcinek {sekundy}");
                std::thread::sleep(Duration::from_secs_f64(sekundy));
            }
            if czekania.get() >= 1 && start.elapsed() >= Duration::from_millis(100) {
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let wynik = koniec_przebiegu_z_przerwaniem::<Blad>(std::slice::from_ref(&db), "t_aa", "missing", &mut czekanie);
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        let uplynelo = start.elapsed();
        assert!(uplynelo < Duration::from_secs(1), "czekanie trwało {uplynelo:?}");
        assert!(czekania.get() >= 1);
        drop(blokada);
    }

    #[test]
    fn koniec_przebiegu_nie_ponawia_innych_bledow() {
        let t = Katalog::nowy();
        let zla = t.sciezka().join("zla.db");
        fs::write(&zla, b"to nie sqlite").unwrap();
        let czekania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            if sekundy.is_some() {
                czekania.set(czekania.get() + 1);
            }
            Ok(())
        };
        let wynik = koniec_przebiegu_z_przerwaniem::<Blad>(&[zla], "t_aa", "missing", &mut czekanie);
        assert_eq!(wynik.unwrap(), None);
        assert_eq!(czekania.get(), 0);

        let db = t.sciezka().join("kanban.db");
        baza(&db, &[("t_aa", "done", Some(900))], &[]);
        let blokada = Connection::open(&db).unwrap();
        blokada.execute_batch("BEGIN EXCLUSIVE").unwrap();
        let czekania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            if sekundy.is_some() {
                czekania.set(czekania.get() + 1);
            }
            Ok(())
        };
        let wynik = koniec_przebiegu_z_przerwaniem::<Blad>(&[db], "t_aa", "abc", &mut czekanie);
        assert_eq!(wynik.unwrap(), None);
        assert_eq!(czekania.get(), 0);
        drop(blokada);
    }

    #[test]
    fn float_python_jak_w_pythonie() {
        assert_eq!(float_python(" 1.5 "), Some(1.5));
        assert_eq!(float_python("1_0"), Some(10.0));
        assert_eq!(float_python("١٢"), Some(12.0));
        assert_eq!(float_python("+inf"), Some(f64::INFINITY));
        assert_eq!(float_python("-Infinity"), Some(f64::NEG_INFINITY));
        assert!(float_python("nan").unwrap().is_nan());
        assert_eq!(float_python("1__0"), None);
        assert_eq!(float_python("1_.5"), None);
        assert_eq!(float_python(""), None);
        assert_eq!(float_python("abc"), None);
    }

    #[test]
    fn odwolane_czyta_tylko_slowniki_i_pomija_bledy() {
        let t = Katalog::nowy();
        let dane = t.sciezka();
        assert!(odwolane(dane).is_empty());
        let plik = dane.join("jarvo").join("state").join("odwolane-zadania.json");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(&plik, b"{zly json").unwrap();
        assert!(odwolane(dane).is_empty());
        fs::write(&plik, b"[\"t_aa\"]").unwrap();
        assert!(odwolane(dane).is_empty());
        fs::write(
            &plik,
            "{\"t_aa\": {\"t\": 1.5, \"powod\": \"x\"}, \"t_bb\": 7, \"t_cc\": null, \"t_dd\": {}}",
        )
        .unwrap();
        let wpisy = odwolane(dane);
        let klucze: Vec<&str> = wpisy.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["t_aa", "t_dd"]);
        assert_eq!(wpisy["t_aa"]["powod"], "x");
        // niepoprawne UTF-8 to {}
        fs::write(&plik, b"{\"t_aa\": \"\xff\"}").unwrap();
        assert!(odwolane(dane).is_empty());
    }

    #[test]
    fn zapisz_odwolanie_format_json_i_zaokraglenie() {
        let t = Katalog::nowy();
        let mut czas = || Ok::<f64, Blad>(123.0);
        zapisz_odwolanie::<Blad>(
            t.sciezka(),
            "t_aa",
            "  Nie\tponawiaj\nzakupu  ",
            Some(1_800_000_000.5),
            &mut czas,
        )
        .unwrap();
        let plik = t.sciezka().join("jarvo").join("state").join("odwolane-zadania.json");
        let tresc = fs::read_to_string(&plik).unwrap();
        assert_eq!(
            tresc,
            "{\n \"t_aa\": {\n  \"t\": 1800000000.5,\n  \"powod\": \"Nie ponawiaj zakupu\"\n }\n}"
        );
        assert!(!plik.with_extension("tmp").exists());
        // teraz=None bierze czas z zegara, round do 3 miejsc
        zapisz_odwolanie::<Blad>(t.sciezka(), "t_bb", "powód", None, &mut czas).unwrap();
        let wpisy = odwolane(t.sciezka());
        assert_eq!(wpisy["t_bb"]["t"].as_f64(), Some(123.0));
        // długi powód obcinany do 300 znaków (nie bajtów), polski znak zostaje
        let dlugi = format!("{}żx", "a".repeat(299));
        zapisz_odwolanie::<Blad>(t.sciezka(), "t_cc", &dlugi, Some(1.23456), &mut czas).unwrap();
        let wpisy = odwolane(t.sciezka());
        let powod = wpisy["t_cc"]["powod"].as_str().unwrap();
        assert_eq!(powod.chars().count(), 300);
        assert!(powod.ends_with('ż'));
        assert_eq!(wpisy["t_cc"]["t"].as_f64(), Some(1.235));
        let surowe = fs::read_to_string(&plik).unwrap();
        assert!(surowe.contains("\"t_cc\"") && surowe.contains("ż"));
    }

    #[test]
    fn zapisz_odwolanie_aktualizuje_kolejnosc_i_ostatnie_500() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("jarvo").join("state").join("odwolane-zadania.json");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(
            &plik,
            "{\"a\": {\"t\": 1, \"powod\": \"pierwszy\"}, \"b\": {\"t\": 2, \"powod\": \"drugi\"}}",
        )
        .unwrap();
        let mut czas = || Ok::<f64, Blad>(0.0);
        zapisz_odwolanie::<Blad>(t.sciezka(), "a", "nowy", Some(5.0), &mut czas).unwrap();
        let wpisy = odwolane(t.sciezka());
        let klucze: Vec<&str> = wpisy.keys().map(String::as_str).collect();
        assert_eq!(klucze, ["a", "b"]);
        assert_eq!(wpisy["a"]["powod"], "nowy");
        assert_eq!(wpisy["b"]["powod"], "drugi");

        let mut mapa = Map::new();
        for i in 0..505 {
            let mut wpis = Map::new();
            wpis.insert("t".to_owned(), Value::Number(i.into()));
            wpis.insert("powod".to_owned(), Value::String(format!("p{i}")));
            mapa.insert(format!("t_{i:04x}"), Value::Object(wpis));
        }
        fs::write(&plik, serde_json::to_string(&Value::Object(mapa)).unwrap()).unwrap();
        zapisz_odwolanie::<Blad>(t.sciezka(), "t_nowa", "ostatni", Some(9.0), &mut czas).unwrap();
        let wpisy = odwolane(t.sciezka());
        assert_eq!(wpisy.len(), 500);
        let klucze: Vec<&str> = wpisy.keys().map(String::as_str).collect();
        assert_eq!(klucze[0], "t_0006");
        assert_eq!(klucze[499], "t_nowa");
        // niepoprawny plik zastępuje się nowym wpisem
        fs::write(&plik, b"[]").unwrap();
        zapisz_odwolanie::<Blad>(t.sciezka(), "t_aa", "x", Some(1.0), &mut czas).unwrap();
        let wpisy = odwolane(t.sciezka());
        assert_eq!(wpisy.len(), 1);
        assert_eq!(wpisy["t_aa"]["powod"], "x");
    }

    #[test]
    fn scope_kart_czyta_list_units_i_lapie_bledy_wywolania() {
        let mut systemctl = systemctl_brak;
        let mut uruchom = Atrapa::nowa(vec![]);
        assert!(scope_kart(&mut systemctl, &mut uruchom).unwrap().is_empty());
        assert!(uruchom.wywolania.is_empty());

        let mut systemctl = systemctl_present;
        let wyjscie = "hermes-worker-kanban-t_aa-run-1.scope loaded active running [systemd-run] hermes\n\n  \nhermes-worker-cron-x.scope loaded active running x\n";
        let mut uruchom = Atrapa::nowa(vec![Atrapa::ok(wyjscie, 0)]);
        let lista = scope_kart(&mut systemctl, &mut uruchom).unwrap();
        assert_eq!(
            lista,
            ["hermes-worker-kanban-t_aa-run-1.scope", "hermes-worker-cron-x.scope"]
        );
        assert_eq!(
            uruchom.wywolania[0],
            [
                "/usr/bin/systemctl",
                "--user",
                "list-units",
                "--type=scope",
                "--state=active",
                "--plain",
                "--no-legend",
                "--no-pager",
                "hermes-worker-kanban-*"
            ]
        );
        // kod wyjścia różny od zera i oczekiwany błąd dają pustą listę
        let mut uruchom = Atrapa::nowa(vec![Atrapa::ok(wyjscie, 1)]);
        assert!(scope_kart(&mut systemctl, &mut uruchom).unwrap().is_empty());
        let mut uruchom = Atrapa::nowa(vec![Err(BladUruchomienia::Nieudane)]);
        assert!(scope_kart(&mut systemctl, &mut uruchom).unwrap().is_empty());
        // inny wyjątek idzie dalej
        let mut uruchom = Atrapa::nowa(vec![Err(BladUruchomienia::Inne(Blad::komunikat(
            Rodzaj::Nieosiagalne,
            "boom",
        )))]);
        assert_eq!(
            scope_kart(&mut systemctl, &mut uruchom).unwrap_err().to_string(),
            "boom"
        );
    }

    #[test]
    fn scope_karty_filtruje_po_karcie_i_regex() {
        let mut systemctl = systemctl_present;
        let wyjscie = concat!(
            "hermes-worker-kanban-t_aa-run-1.scope loaded active running x\n",
            "hermes-worker-kanban-t_bb-run-2.scope loaded active running x\n",
            "hermes-worker-kanban-t_aa-run-missing.scope loaded active running x\n",
            "hermes-worker-kanban-t_aa-run-x.scope loaded active running x\n",
            "hermes-worker-kanban-T_aa-run-3.scope loaded active running x\n"
        );
        let mut uruchom = Atrapa::nowa(vec![Atrapa::ok(wyjscie, 0)]);
        assert_eq!(
            scope_karty("t_aa", &mut systemctl, &mut uruchom).unwrap(),
            [
                "hermes-worker-kanban-t_aa-run-1.scope",
                "hermes-worker-kanban-t_aa-run-missing.scope"
            ]
        );
        assert!(dopasuj_scope("hermes-worker-kanban-t_aa-run-١٢.scope").is_some());
        assert!(dopasuj_scope("hermes-worker-kanban-t_aa-run-12.scope.x").is_none());
        assert!(dopasuj_scope("hermes-worker-kanban-t_aa-run-12.scope").is_some());
        assert!(dopasuj_scope("hermes-worker-kanban-t_-run-12.scope").is_none());
        assert!(dopasuj_scope("hermes-worker-kanban-t_AA-run-12.scope").is_none());
    }

    #[test]
    fn zatrzymaj_karte_bez_systemctl_i_bez_scope() {
        let mut systemctl = systemctl_brak;
        let mut uruchom = Atrapa::nowa(vec![]);
        let mut spij = |_: f64| Ok::<(), Blad>(());
        let mut zegar = || Ok::<f64, Blad>(0.0);
        let mut przerwanie = || Ok::<(), Blad>(());
        let (z, y) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut uruchom,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert!(z.is_empty() && y.is_empty());
        assert!(uruchom.wywolania.is_empty());

        let mut systemctl = || Ok::<Option<OsString>, Blad>(Some(OsString::from("")));
        let mut uruchom = Atrapa::nowa(vec![]);
        let (z, y) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut uruchom,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert!(z.is_empty() && y.is_empty());
        assert!(uruchom.wywolania.is_empty());

        let mut systemctl = systemctl_present;
        let mut systemd = Systemd::nowy(&["hermes-worker-kanban-t_bb-run-1.scope"]);
        let (z, y) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert!(z.is_empty() && y.is_empty());
        assert_eq!(systemd.wywolania.len(), 1);
    }

    #[test]
    fn zatrzymaj_karte_sigterm_potem_sigkill_upartego() {
        let mut systemctl = systemctl_present;
        let scope = [
            "hermes-worker-kanban-t_aa-run-270.scope",
            "hermes-worker-kanban-t_aa-run-271.scope",
            "hermes-worker-kanban-t_bb-run-300.scope",
        ];
        let mut systemd = Systemd::z_upartym(&scope, &["hermes-worker-kanban-t_aa-run-271.scope"]);
        let wartosci = [0.0, 3.0, 6.0, 9.0];
        let indeks = std::cell::Cell::new(0);
        let mut zegar = || -> Result<f64, Blad> {
            let i = indeks.get();
            indeks.set(i + 1);
            wartosci
                .get(i)
                .copied()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "za dużo odczytów zegara"))
        };
        let mut spania = Vec::new();
        let mut spij = |s: f64| -> Result<(), Blad> {
            spania.push(s);
            Ok(())
        };
        let mut przerwanie = || Ok::<(), Blad>(());
        let (zatrzymane, zywe) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(zatrzymane, [scope[0], scope[1]]);
        assert!(zywe.is_empty());
        assert_eq!(systemd.scope, [scope[2]]);
        assert_eq!(spania, [0.5]);
        assert_eq!(indeks.get(), 4);
        let kille: Vec<Vec<String>> = systemd
            .wywolania
            .iter()
            .filter(|a| a.get(2).is_some_and(|x| x == "kill"))
            .cloned()
            .collect();
        assert_eq!(
            kille,
            [vec![
                "/usr/bin/systemctl".to_owned(),
                "--user".to_owned(),
                "kill".to_owned(),
                "--kill-whom=all".to_owned(),
                "--signal=SIGKILL".to_owned(),
                scope[1].to_owned(),
            ]]
        );
        let stopy: Vec<Vec<String>> = systemd
            .wywolania
            .iter()
            .filter(|a| a.get(2).is_some_and(|x| x == "stop"))
            .cloned()
            .collect();
        assert_eq!(stopy.len(), 2);
        assert!(stopy.iter().all(|a| a.get(3).is_some_and(|x| x == "--no-block")));
    }

    #[test]
    fn zatrzymaj_karte_zostaje_zywy_i_bledy_przerywaja() {
        // proces, który przetrwa SIGKILL, zostaje w drugiej liście
        let mut systemctl = systemctl_present;
        let scope = ["hermes-worker-kanban-t_aa-run-1.scope"];
        let mut systemd = Systemd::nowy(&scope);
        // zatrzymany scope znika z listy i druga lista jest pusta
        let wartosci = [0.0, 5.0, 10.0, 15.0];
        let indeks = std::cell::Cell::new(0);
        let mut zegar = || -> Result<f64, Blad> {
            let i = indeks.get();
            indeks.set(i + 1);
            wartosci
                .get(i)
                .copied()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "koniec zegara"))
        };
        let mut spij = |_: f64| Ok::<(), Blad>(());
        let mut przerwanie = || Ok::<(), Blad>(());
        let (zatrzymane, zywe) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(zatrzymane, scope);
        assert!(zywe.is_empty());

        // błąd przerwania idzie dalej
        let mut systemctl = systemctl_present;
        let mut systemd = Systemd::nowy(&scope);
        let mut zegar = || Ok::<f64, Blad>(0.0);
        let mut przerwanie = || Err::<(), Blad>(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"));
        let wynik = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        );
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        // proces, który przetrwał kill, zostaje w drugiej liście
        let mut systemctl = systemctl_present;
        let mut systemd = Systemd::z_upartym(&scope, &scope);
        systemd.blad_killa = true;
        let wartosci = [0.0, 1.0, 5.0, 6.0, 7.0, 11.0];
        let indeks = std::cell::Cell::new(0);
        let mut zegar = || -> Result<f64, Blad> {
            let i = indeks.get();
            indeks.set(i + 1);
            wartosci
                .get(i)
                .copied()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "koniec zegara"))
        };
        let mut spij = |_: f64| Ok::<(), Blad>(());
        let mut przerwanie = || Ok::<(), Blad>(());
        let (zatrzymane, zywe) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(zatrzymane, scope);
        assert_eq!(zywe, scope);

        // błąd spij idzie dalej
        let mut systemctl = systemctl_present;
        let mut systemd = Systemd::z_upartym(&scope, &scope);
        let wartosci = [0.0, 1.0, 2.0, 3.0];
        let indeks = std::cell::Cell::new(0);
        let mut zegar = || -> Result<f64, Blad> {
            let i = indeks.get();
            indeks.set(i + 1);
            wartosci
                .get(i)
                .copied()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "koniec zegara"))
        };
        let mut spij = |_: f64| Err::<(), Blad>(Blad::komunikat(Rodzaj::Nieosiagalne, "sen"));
        let mut przerwanie = || Ok::<(), Blad>(());
        let wynik = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        );
        assert_eq!(wynik.unwrap_err().to_string(), "sen");
    }

    #[test]
    fn sprzataj_zatrzymuje_tylko_przebiegi_zakonczone_dawniej_niz_zapas() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[("t_aa", "running", None), ("t_bb", "done", Some(TERAZ as i64 - 3600))],
            &[
                (122, "t_aa", Some(TERAZ as i64 - 600)),
                (123, "t_aa", None),
                (130, "t_bb", Some(TERAZ as i64 - 60)),
                (131, "t_bb", Some(TERAZ as i64 - 121)),
            ],
        );
        let mut systemd = Systemd::nowy(&[
            "hermes-worker-kanban-t_aa-run-122.scope",
            "hermes-worker-kanban-t_aa-run-123.scope",
            "hermes-worker-kanban-t_bb-run-130.scope",
            "hermes-worker-kanban-t_bb-run-131.scope",
            "hermes-worker-kanban-t_cc-run-140.scope",
            "hermes-worker-cron-abc-exec-1.scope",
        ]);
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap();
        assert_eq!(
            zatrzymane_nazwy(&wynik),
            systemd.zatrzymane.iter().map(String::as_str).collect::<Vec<_>>()
        );
        assert_eq!(
            systemd.zatrzymane,
            [
                "hermes-worker-kanban-t_aa-run-122.scope",
                "hermes-worker-kanban-t_bb-run-131.scope"
            ]
        );
        assert_eq!(
            wynik,
            [
                ("hermes-worker-kanban-t_aa-run-122.scope".to_owned(), 600.0),
                ("hermes-worker-kanban-t_bb-run-131.scope".to_owned(), 121.0)
            ]
        );
    }

    #[test]
    fn sprzataj_przebieg_bez_numeru_tylko_po_zamknietej_karcie() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[
                ("t_aa", "archived", Some(TERAZ as i64 - 900)),
                ("t_bb", "running", None),
                ("t_cc", "blocked", Some(TERAZ as i64 - 900)),
            ],
            &[],
        );
        let mut systemd = Systemd::nowy(&[
            "hermes-worker-kanban-t_aa-run-missing.scope",
            "hermes-worker-kanban-t_bb-run-missing.scope",
            "hermes-worker-kanban-t_cc-run-missing.scope",
        ]);
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap();
        assert_eq!(
            zatrzymane_nazwy(&wynik),
            ["hermes-worker-kanban-t_aa-run-missing.scope"]
        );
    }

    #[test]
    fn sprzataj_karta_z_innej_tablicy_i_bez_bazy() {
        let t = Katalog::nowy();
        baza(&t.sciezka().join("kanban.db"), &[], &[]);
        baza(
            &t.sciezka()
                .join("kanban")
                .join("boards")
                .join("strony")
                .join("kanban.db"),
            &[("t_dd", "done", Some(TERAZ as i64 - 900))],
            &[(7, "t_dd", Some(TERAZ as i64 - 900))],
        );
        let mut systemd = Systemd::nowy(&["hermes-worker-kanban-t_dd-run-7.scope"]);
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap();
        assert_eq!(zatrzymane_nazwy(&wynik), ["hermes-worker-kanban-t_dd-run-7.scope"]);

        let pusty = Katalog::nowy();
        let mut systemd = Systemd::nowy(&["hermes-worker-kanban-t_aa-run-1.scope"]);
        let wynik = sprzataj_z(pusty.sciezka(), &mut systemd, TERAZ).unwrap();
        assert!(wynik.is_empty());
        assert!(systemd.wywolania.is_empty());
    }

    #[test]
    fn sprzataj_odwolane_zadanie_traci_wszystkie_procesy_takze_trwajacy_przebieg() {
        let t = Katalog::nowy();
        let mut systemd = Systemd::z_upartym(
            &[
                "hermes-worker-kanban-t_aa-run-270.scope",
                "hermes-worker-kanban-t_aa-run-271.scope",
                "hermes-worker-kanban-t_bb-run-300.scope",
            ],
            &["hermes-worker-kanban-t_aa-run-271.scope"],
        );
        let mut systemctl = systemctl_present;
        let wartosci = [0.0, 3.0, 6.0, 9.0];
        let indeks = std::cell::Cell::new(0);
        let mut zegar = || -> Result<f64, Blad> {
            let i = indeks.get();
            indeks.set(i + 1);
            wartosci
                .get(i)
                .copied()
                .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "koniec zegara"))
        };
        let mut spij = |_: f64| Ok::<(), Blad>(());
        let mut przerwanie = || Ok::<(), Blad>(());
        let (zatrzymane, zywe) = zatrzymaj_karte(
            "t_aa",
            CZAS_NA_KONIEC,
            &mut systemctl,
            &mut systemd,
            &mut spij,
            &mut zegar,
            &mut przerwanie,
        )
        .unwrap();
        assert_eq!(
            zatrzymane,
            [
                "hermes-worker-kanban-t_aa-run-270.scope",
                "hermes-worker-kanban-t_aa-run-271.scope"
            ]
        );
        assert!(zywe.is_empty());
        assert_eq!(systemd.scope, ["hermes-worker-kanban-t_bb-run-300.scope"]);

        baza(
            &t.sciezka().join("kanban.db"),
            &[("t_aa", "running", None), ("t_bb", "running", None)],
            &[(272, "t_aa", None), (300, "t_bb", None)],
        );
        let nowe = [
            "hermes-worker-kanban-t_aa-run-272.scope",
            "hermes-worker-kanban-t_bb-run-300.scope",
        ];
        let mut systemd = Systemd::nowy(&nowe);
        assert!(sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap().is_empty());
        let mut czas = || Ok::<f64, Blad>(0.0);
        zapisz_odwolanie::<Blad>(
            t.sciezka(),
            "t_aa",
            "Nie ponawiaj zakupu; JARO zapłaci sam",
            Some(TERAZ - 5.0),
            &mut czas,
        )
        .unwrap();
        assert!(
            odwolane(t.sciezka())["t_aa"]["powod"]
                .as_str()
                .unwrap()
                .starts_with("Nie ponawiaj zakupu")
        );
        let mut systemd = Systemd::nowy(&nowe);
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap();
        assert_eq!(zatrzymane_nazwy(&wynik), ["hermes-worker-kanban-t_aa-run-272.scope"]);
        assert_eq!(wynik[0].1, 125.0);
    }

    #[test]
    fn sprzataj_przerwanie_miedzy_zadaniami() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[],
            &[
                (1, "t_aa", Some(TERAZ as i64 - 900)),
                (2, "t_bb", Some(TERAZ as i64 - 900)),
            ],
        );
        let scope = [
            "hermes-worker-kanban-t_aa-run-1.scope",
            "hermes-worker-kanban-t_bb-run-2.scope",
        ];
        let flaga = std::rc::Rc::new(std::cell::Cell::new(false));
        let mut systemd = Systemd::nowy(&scope);
        systemd.po_stopie = Some(flaga.clone());
        let wywolania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            assert!(sekundy.is_none());
            wywolania.set(wywolania.get() + 1);
            if flaga.get() {
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let mut systemctl = systemctl_present;
        let mut czas = || Ok::<f64, Blad>(0.0);
        let wynik = sprzataj_z_przerwaniem::<Blad, _>(
            t.sciezka(),
            Some(TERAZ),
            ZAPAS,
            &mut systemctl,
            &mut systemd,
            &mut czas,
            &mut czekanie,
        );
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        assert_eq!(systemd.zatrzymane, [scope[0]]);
        assert_eq!(systemd.scope, [scope[1]]);
        assert_eq!(wywolania.get(), 3);
    }

    #[test]
    fn sprzataj_przerwanie_z_bazy_idzie_dalej() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[],
            &[(1, "t_aa", Some(TERAZ as i64 - 900))],
        );
        let mut systemd = Systemd::nowy(&["hermes-worker-kanban-t_aa-run-1.scope"]);
        let mut systemctl = systemctl_present;
        let mut czas = || Ok::<f64, Blad>(0.0);
        let wywolania = std::cell::Cell::new(0usize);
        let mut czekanie = |sekundy: Option<f64>| -> Result<(), Blad> {
            assert!(sekundy.is_none());
            wywolania.set(wywolania.get() + 1);
            if wywolania.get() == 2 {
                Err(Blad::komunikat(Rodzaj::Nieosiagalne, "ctrl-c"))
            } else {
                Ok(())
            }
        };
        let wynik = sprzataj_z_przerwaniem::<Blad, _>(
            t.sciezka(),
            Some(TERAZ),
            ZAPAS,
            &mut systemctl,
            &mut systemd,
            &mut czas,
            &mut czekanie,
        );
        assert_eq!(wynik.unwrap_err().to_string(), "ctrl-c");
        assert!(systemd.zatrzymane.is_empty());
    }

    #[test]
    fn sprzataj_bledy_stopu_i_zlego_wpisu() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[("t_aa", "done", Some(TERAZ as i64 - 900))],
            &[(1, "t_aa", Some(TERAZ as i64 - 900))],
        );
        let scope = ["hermes-worker-kanban-t_aa-run-1.scope"];
        // zły kod wyjścia stopu nie trafia do wyniku
        let mut systemd = Systemd::nowy(&scope);
        systemd.kod_stopu = 1;
        assert!(sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap().is_empty());
        // oczekiwany błąd stopu (OSError/TimeoutExpired) jest pomijany
        let mut systemd = Systemd::nowy(&scope);
        systemd.blad_stopu = true;
        assert!(sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap().is_empty());
        // inny błąd idzie dalej
        let mut systemctl = systemctl_present;
        let mut uruchom = Atrapa::nowa(vec![
            Atrapa::ok("hermes-worker-kanban-t_aa-run-1.scope loaded active running x\n", 0),
            Err(BladUruchomienia::Inne(Blad::komunikat(Rodzaj::Nieosiagalne, "wybuch"))),
        ]);
        let mut czas = || Ok::<f64, Blad>(0.0);
        let wynik = sprzataj::<Blad, _>(t.sciezka(), Some(TERAZ), ZAPAS, &mut systemctl, &mut uruchom, &mut czas);
        assert_eq!(wynik.unwrap_err().to_string(), "wybuch");
        // zły wpis "t" w odwołanych daje ValueError
        let plik = t.sciezka().join("jarvo").join("state").join("odwolane-zadania.json");
        fs::create_dir_all(plik.parent().unwrap()).unwrap();
        fs::write(&plik, "{\"t_aa\": {\"t\": \"zły\"}}").unwrap();
        let mut systemd = Systemd::nowy(&scope);
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ);
        assert_eq!(
            wynik.unwrap_err().to_string(),
            "could not convert string to float: 'zły'"
        );
        // brak t w odwołanym bierze teraz i zatrzymuje przy równym zapasie
        fs::write(&plik, "{\"t_bb\": {\"powod\": \"x\"}}").unwrap();
        let mut systemd = Systemd::nowy(&["hermes-worker-kanban-t_bb-run-2.scope"]);
        fs::remove_file(t.sciezka().join("kanban.db")).unwrap();
        baza(
            &t.sciezka().join("kanban.db"),
            &[("t_bb", "running", None)],
            &[(2, "t_bb", None)],
        );
        let wynik = sprzataj_z(t.sciezka(), &mut systemd, TERAZ).unwrap();
        assert_eq!(zatrzymane_nazwy(&wynik), ["hermes-worker-kanban-t_bb-run-2.scope"]);
        assert_eq!(wynik[0].1, ZAPAS);
    }

    #[test]
    fn sprzataj_brak_systemctl_i_czas_domyslny() {
        let t = Katalog::nowy();
        baza(
            &t.sciezka().join("kanban.db"),
            &[("t_aa", "done", Some(TERAZ as i64 - 900))],
            &[(1, "t_aa", Some(TERAZ as i64 - 900))],
        );
        let mut systemctl = systemctl_brak;
        let mut uruchom = Atrapa::nowa(vec![]);
        let mut czas = || -> Result<f64, Blad> { panic!("czas nie powinien być wołany") };
        let wynik = sprzataj::<Blad, _>(t.sciezka(), None, ZAPAS, &mut systemctl, &mut uruchom, &mut czas).unwrap();
        assert!(wynik.is_empty());
        assert!(uruchom.wywolania.is_empty());

        let mut systemctl = systemctl_present;
        let mut uruchom = Atrapa::nowa(vec![
            Atrapa::ok("hermes-worker-kanban-t_aa-run-1.scope loaded active running x\n", 0),
            Atrapa::ok("", 0),
        ]);
        let mut czas = || Ok::<f64, Blad>(TERAZ);
        let wynik = sprzataj::<Blad, _>(t.sciezka(), None, ZAPAS, &mut systemctl, &mut uruchom, &mut czas).unwrap();
        assert_eq!(zatrzymane_nazwy(&wynik), ["hermes-worker-kanban-t_aa-run-1.scope"]);
        assert_eq!(wynik[0].1, 900.0);
    }
}
