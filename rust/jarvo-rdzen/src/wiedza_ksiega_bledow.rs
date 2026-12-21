//! Księga błędów pod wynikiem narzędzia (hak `transform_tool_result`, docs/WIEDZA.md §4b).
//!
//! Notatki `bledy/` z sygnaturami trzymane w pamięci procesu; pliki czytane od nowa po zmianie katalogu
//! (sprawdzenie najwyżej co KONTROLA_S). Dopisek pod wynikiem: lekcja z krokiem „jak poprawnie”, a pod błędem bez
//! notatki jedna linia o zapisie błędu. Licznik przypomnień w `state/bledy-licznik.json` pod blokadą międzyprocesową
//! i zapisem atomowym. Logika bez Pythona: wywołania Pythona i wzorce przechodzą przez cechy implementowane w
//! wiązaniu `jarvo-py` (rust/jarvo-py/src/wiedza_ksiega_bledow.rs).

use std::collections::{HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{prawdziwa, tekst_pythona};
use crate::system;

/// Najwyżej tyle notatek w dopisku pod wynikiem.
pub const MAX_TRAFIEN: usize = 2;
/// Długość kroku „jak poprawnie” w bloku.
pub const MAX_ZNAKOW_KROKU: usize = 360;
/// Długość całego bloku dopisku (bez nagłówka).
pub const MAX_ZNAKOW_BLOKU: usize = 1000;
/// Tyle początku wyniku sprawdzamy.
pub const MAX_SKAN: usize = 60_000;
/// Tyle końca wyniku sprawdzamy.
pub const KONIEC_SKAN: usize = 8_000;
/// Wynik JSON do tej długości rozpakowany przed sprawdzeniem.
pub const MAX_JSON: usize = 400_000;
/// Najwyżej tak często sprawdzamy, czy pliki księgi się zmieniły.
pub const KONTROLA_S: f64 = 5.0;
/// Sesji pamiętanych w procesie (pełny blok raz na sesję).
pub const MAX_SESJI: usize = 256;
/// Plik zamka licznika przypomnień w `state/`.
pub const PLIK_ZAMKA: &str = "bledy-licznik.lock";
/// Narzędzia skarbca nigdy nie dostają dopisku.
pub const WLASNE: &str = "wiedza_";
/// Nagłówek dopisku pod wynikiem narzędzia.
pub const NAGLOWEK: &str = "\n\n[księga błędów] ";
/// Narzędzia, które oddają cudzy tekst: sygnatura w ich wyniku to treść, a nie stan narzędzia.
pub const CZYTAJACE: [&str; 15] = [
    "read_file",
    "search_files",
    "terminal",
    "execute_code",
    "process",
    "skill_view",
    "skills_list",
    "skill_manage",
    "session_search",
    "memory",
    "todo",
    "write_file",
    "patch",
    "delegate_task",
    "clarify",
];

const NOWY_BLAD: &str = "Tego błędu nie ma w księdze błędów (`bledy/`). Gdy go rozwiążesz, a może wrócić (nie \
                         literówka ani zły argument), zapisz go: wiedza_zapisz z typ=blad, sygnatury = dosłowny \
                         fragment tego komunikatu, treść w akapitach „Objaw: …”, „Przyczyna: …”, „Jak poprawnie: …”.";

/// Odpowiednik `_stempel`: posortowane `(nazwa, mtime_ns, rozmiar)` plików `.md` w katalogu.
pub type Stempel = Vec<(String, i64, i64)>;

/// Wpis pamięci procesu: czas sprawdzenia, stempel katalogu i lista notatek.
#[derive(Debug, Clone)]
pub struct WpisCache<W> {
    /// Czas ostatniego sprawdzenia (`time.monotonic()`).
    pub spr: f64,
    /// Stempel katalogu `bledy/` w chwili wczytania.
    pub stempel: Stempel,
    /// Notatki zwrócone przez `lib.wpisy_ksiegi`.
    pub wpisy: W,
}

fn czas_mtime_ns(meta: &fs::Metadata) -> Option<i64> {
    let zmodyfikowany = meta.modified().ok()?;
    match zmodyfikowany.duration_since(UNIX_EPOCH) {
        Ok(czas) => i64::try_from(czas.as_nanos()).ok(),
        Err(blad) => i64::try_from(blad.duration().as_nanos()).ok().map(|ns| -ns),
    }
}

/// `_stempel(katalog)`: posortowane `(nazwa, st_mtime_ns, st_size)` plików `.md`; błąd odczytu to pusta lista.
pub fn stempel(katalog: &Path) -> Stempel {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return Vec::new();
    };
    let mut wynik = Vec::new();
    for wpis in wpisy {
        let Ok(wpis) = wpis else {
            return Vec::new();
        };
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !nazwa.ends_with(".md") {
            continue;
        }
        let Ok(meta) = fs::metadata(wpis.path()) else {
            return Vec::new();
        };
        let Some(mtime) = czas_mtime_ns(&meta) else {
            return Vec::new();
        };
        let rozmiar = i64::try_from(meta.len()).unwrap_or(i64::MAX);
        wynik.push((nazwa, mtime, rozmiar));
    }
    wynik.sort();
    wynik
}

/// Co zrobił `wpisy_ze_zmiana`: nic (pamięć wystarczyła), tylko czas (ten sam stempel) albo przeładowanie.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ZmianaWpisow {
    /// Wynik z pamięci, wpis bez zmian.
    Brak,
    /// Ten sam stempel, wpis dostał nowy czas sprawdzenia.
    Stempel,
    /// Nowy stempel, wpis podmieniony na nowy.
    Przeladowano,
}

/// `wpisy_ze_zmiana`: notatki księgi z pamięci procesu i informacja, czy wpis pamięci się zmienił.
pub fn wpisy_ze_zmiana<W: Clone, E: From<Blad>>(
    cache: Option<WpisCache<W>>,
    teraz: f64,
    kontrola_s: f64,
    policz_stempel: impl FnOnce() -> Result<Stempel, E>,
    zaladuj: impl FnOnce(bool) -> Result<W, E>,
) -> Result<(W, WpisCache<W>, ZmianaWpisow), E> {
    if let Some(k) = cache.as_ref()
        && teraz - k.spr < kontrola_s
    {
        return Ok((k.wpisy.clone(), k.clone(), ZmianaWpisow::Brak));
    }
    let stempel = policz_stempel()?;
    if let Some(mut k) = cache
        && k.stempel == stempel
    {
        k.spr = teraz;
        return Ok((k.wpisy.clone(), k, ZmianaWpisow::Stempel));
    }
    let lista = zaladuj(!stempel.is_empty())?;
    let cache = WpisCache {
        spr: teraz,
        stempel,
        wpisy: lista.clone(),
    };
    Ok((lista, cache, ZmianaWpisow::Przeladowano))
}

/// `wpisy`: notatki księgi z pamięci procesu, pliki czytane od nowa tylko po zmianie katalogu.
pub fn wpisy<W: Clone, E: From<Blad>>(
    cache: Option<WpisCache<W>>,
    teraz: f64,
    kontrola_s: f64,
    policz_stempel: impl FnOnce() -> Result<Stempel, E>,
    zaladuj: impl FnOnce(bool) -> Result<W, E>,
) -> Result<(W, WpisCache<W>), E> {
    wpisy_ze_zmiana(cache, teraz, kontrola_s, policz_stempel, zaladuj).map(|(wpisy, cache, _)| (wpisy, cache))
}

fn napisy_json(dane: &Value, out: &mut Vec<String>, glebokosc: usize) {
    match dane {
        Value::String(napis) => out.push(napis.clone()),
        Value::Object(mapa) if glebokosc < 8 => {
            for wartosc in mapa.values() {
                napisy_json(wartosc, out, glebokosc + 1);
            }
        }
        Value::Array(lista) if glebokosc < 8 => {
            for wartosc in lista {
                napisy_json(wartosc, out, glebokosc + 1);
            }
        }
        _ => {}
    }
}

/// Przycina tekst do początku i końca, jak `t[:MAX_SKAN] + "\n" + t[-KONIEC_SKAN:]` w Pythonie.
fn przytnij_tekst(t: &str, max_skan: usize, koniec_skan: usize) -> String {
    let dlugosc = t.chars().count();
    if dlugosc <= max_skan + koniec_skan {
        return t.to_owned();
    }
    let poczatek: String = t.chars().take(max_skan).collect();
    let koniec: String = if koniec_skan == 0 {
        t.to_owned()
    } else {
        let mut znaki: Vec<char> = t.chars().rev().take(koniec_skan).collect();
        znaki.reverse();
        znaki.into_iter().collect()
    };
    format!("{poczatek}\n{koniec}")
}

/// `tekst_wyniku` z jawnymi limitami i parserem JSON: wynik JSON rozpakowany (same napisy), długi przycięty.
pub fn tekst_wyniku_z<E>(
    result: &str,
    max_json: usize,
    max_skan: usize,
    koniec_skan: usize,
    parsuj: impl FnOnce(&str) -> Result<Option<String>, E>,
) -> Result<String, E> {
    let mut t = result.to_owned();
    if (result.starts_with('{') || result.starts_with('['))
        && result.chars().count() <= max_json
        && let Some(tekst) = parsuj(result)?
    {
        t = tekst;
    }
    Ok(przytnij_tekst(&t, max_skan, koniec_skan))
}

/// `tekst_wyniku`: wynik JSON rozpakowany (same napisy, bez ucieczek), długi przycięty do początku i końca.
pub fn tekst_wyniku(result: &str) -> String {
    tekst_wyniku_z(result, MAX_JSON, MAX_SKAN, KONIEC_SKAN, |tekst| {
        Ok::<_, ()>(serde_json::from_str::<Value>(tekst).ok().map(|dane| {
            let mut napisy = Vec::new();
            napisy_json(&dane, &mut napisy, 0);
            napisy.join("\n")
        }))
    })
    .expect("parser bez bledu")
}

/// `_narzedzie_pasuje`: równość albo wzór z końcowym `*` (przedrostek).
pub fn narzedzie_pasuje(wzory: &[String], narzedzie: &str) -> bool {
    wzory
        .iter()
        .any(|w| narzedzie == w || w.strip_suffix('*').is_some_and(|p| narzedzie.starts_with(p)))
}

/// Notatka księgi widziana z rdzenia: dostęp do pól i dopasowanie wzorców (w wiązaniu przez `re.Pattern.search`).
pub trait Wpis: Clone {
    /// Błąd wywołania Pythona albo rdzenia.
    type Blad;
    /// Pole `narzedzia` (lista wzorów nazw narzędzi).
    fn narzedzia(&self) -> Result<Vec<String>, Self::Blad>;
    /// Czy któryś wzorzec notatki pasuje do znormalizowanego tekstu.
    fn pasuje_tekst(&self, tekst: &str) -> Result<bool, Self::Blad>;
    /// Pole `sciezka`.
    fn sciezka(&self) -> Result<String, Self::Blad>;
    /// Pole `tytul`.
    fn tytul(&self) -> Result<String, Self::Blad>;
    /// Pole `jak`.
    fn jak(&self) -> Result<String, Self::Blad>;
    /// Pole `wystapienia`.
    fn wystapienia(&self) -> Result<i64, Self::Blad>;
}

/// `kandydaci`: notatki, które w ogóle patrzą w wynik tego narzędzia przy tym statusie.
pub fn kandydaci<W: Wpis>(lista: &[W], narzedzie: &str, blad: bool) -> Result<Vec<W>, W::Blad> {
    let czytajace: Vec<String> = CZYTAJACE.iter().map(|s| (*s).to_owned()).collect();
    kandydaci_z(lista, narzedzie, blad, &czytajace, |wzory, nazwa| {
        Ok(narzedzie_pasuje(wzory, nazwa))
    })
}

/// `kandydaci` z jawnym zbiorem narzędzi czytających i własnym dopasowaniem wzorców nazwy.
pub fn kandydaci_z<W: Wpis, F>(
    lista: &[W],
    narzedzie: &str,
    blad: bool,
    czytajace: &[String],
    mut pasuje_narzedzie: F,
) -> Result<Vec<W>, W::Blad>
where
    F: FnMut(&[String], &str) -> Result<bool, W::Blad>,
{
    let mut wynik = Vec::new();
    for w in lista {
        let narzedzia = w.narzedzia()?;
        let pasuje = if !narzedzia.is_empty() {
            pasuje_narzedzie(&narzedzia, narzedzie)?
        } else {
            blad || !czytajace.iter().any(|nazwa| nazwa == narzedzie)
        };
        if pasuje {
            wynik.push(w.clone());
        }
    }
    Ok(wynik)
}

/// `dopasuj`: notatki z listy, których sygnatura jest w tekście, najwyżej MAX_TRAFIEN.
pub fn dopasuj<W: Wpis>(lista: &[W], tekst: &str) -> Result<Vec<W>, W::Blad> {
    dopasuj_z(lista, tekst, MAX_TRAFIEN)
}

/// `dopasuj` z jawnym limitem trafień.
pub fn dopasuj_z<W: Wpis>(lista: &[W], tekst: &str, max_trafien: usize) -> Result<Vec<W>, W::Blad> {
    let mut wynik = Vec::new();
    for w in lista {
        if w.pasuje_tekst(tekst)? {
            wynik.push(w.clone());
            if wynik.len() == max_trafien {
                break;
            }
        }
    }
    Ok(wynik)
}

/// Węzeł dla `_napisy`: napis albo dzieci słownika (wartości) lub listy.
pub trait WezelNapisy: Sized {
    /// Błąd wywołania Pythona albo rdzenia.
    type Blad;
    /// Napis, gdy węzeł jest napisem.
    fn jako_napis(&self) -> Option<String>;
    /// Dzieci słownika albo listy; `None` dla innych typów.
    fn dzieci(&self) -> Result<Option<Vec<Self>>, Self::Blad>;
}

/// `_napisy`: zbiera napisy z wartości słowników i list do głębokości 8.
pub fn zbierz_napisy<W: WezelNapisy, F>(dane: &W, glebokosc: i64, zapisz: &mut F) -> Result<(), W::Blad>
where
    F: FnMut(&str) -> Result<(), W::Blad>,
{
    if let Some(napis) = dane.jako_napis() {
        zapisz(&napis)?;
        return Ok(());
    }
    if glebokosc < 8
        && let Some(dzieci) = dane.dzieci()?
    {
        for dziecko in dzieci {
            zbierz_napisy(&dziecko, glebokosc + 1, zapisz)?;
        }
    }
    Ok(())
}

/// `_pierwszy_raz`: czy klucz pada w tej sesji pierwszy raz; sesje w kolejności wejścia, najwyżej MAX_SESJI.
pub fn pierwszy_raz(sesje: &mut VecDeque<(String, HashSet<String>)>, sesja: &str, klucz: &str) -> bool {
    let indeks = sesje.iter().position(|(nazwa, _)| nazwa == sesja);
    let zbior = match indeks {
        Some(i) => &mut sesje[i].1,
        None => {
            if sesje.len() >= MAX_SESJI {
                sesje.pop_front();
            }
            sesje.push_back((sesja.to_owned(), HashSet::new()));
            &mut sesje.back_mut().expect("wstawiona sesja").1
        }
    };
    if zbior.contains(klucz) {
        false
    } else {
        zbior.insert(klucz.to_owned());
        true
    }
}

/// `_skroc`: białe znaki pojedynczo, przycięcie do `n` znaków z końcowym wielokropkiem.
pub fn skroc(s: &str, n: isize) -> String {
    let oczyszczony = system::py_split(s).collect::<Vec<_>>().join(" ");
    let znaki: Vec<char> = oczyszczony.chars().collect();
    if znaki.len() as isize <= n {
        return oczyszczony;
    }
    let limit = n - 1;
    let dlugosc = if limit >= 0 {
        (limit as usize).min(znaki.len())
    } else {
        znaki.len().saturating_sub((-limit) as usize)
    };
    let mut wynik: String = znaki[..dlugosc].iter().collect();
    while wynik.chars().last().is_some_and(system::py_isspace) {
        wynik.pop();
    }
    wynik.push('…');
    wynik
}

/// Błąd `zamien` w `policz`: `OSError` (log i wynik 0) albo inny błąd, który idzie dalej.
#[derive(Debug)]
pub enum BladPolicz<E> {
    /// `OSError` z komunikatem `str(e)`.
    Oserror(String),
    /// Inny wyjątek (np. `ValueError` z podmienionego `zamien`).
    Inny(E),
}

/// Blokada `with zamek(...)`: `wyjdz` woła `__exit__` i mówi, czy wyjątek został wyciszony.
pub trait BlokadaPolicz<E> {
    /// Kończy blok `with`; `blad` to wyjątek z bloku, jeśli był.
    fn wyjdz(&mut self, blad: Option<&E>) -> Result<bool, E>;
}

/// Operacje zewnętrzne `policz`: licznik z `lib`, czas lokalny, zamek, `zamien` i log.
pub trait SrodowiskoPolicz {
    /// Błąd wywołania Pythona albo rdzenia.
    type Blad: From<Blad>;
    /// Uchwyt blokady `with zamek(...)`.
    type Blokada: BlokadaPolicz<Self::Blad>;
    /// `lib.licznik_bledow(stan)` jako słownik JSON.
    fn licznik_bledow(&mut self, stan: &Path) -> Result<Map<String, Value>, Self::Blad>;
    /// `time.strftime("%Y-%m-%d %H:%M")`.
    fn czas_lokalny(&mut self) -> Result<String, Self::Blad>;
    /// `zamien(tmp, plik)` z rozróżnieniem `OSError`.
    fn zamien(&mut self, tmp: &Path, plik: &Path) -> Result<(), BladPolicz<Self::Blad>>;
    /// `logger.debug(...)`.
    fn log_debug(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    /// Wejście w `with zamek(plik, czekaj)`.
    fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<Self::Blokada, Self::Blad>;
    /// `stan / PLIK_ZAMKA`.
    fn plik_zamka(&mut self, stan: &Path) -> Result<PathBuf, Self::Blad> {
        Ok(system::pathlib(stan.join(PLIK_ZAMKA).as_os_str()))
    }
    /// `os.getpid()` jako napis do nazwy pliku tymczasowego.
    fn pid(&mut self) -> Result<String, Self::Blad> {
        Ok(std::process::id().to_string())
    }
    /// `plik.with_name(f"{plik.name}.{pid}.tmp")`.
    fn tmp_licznika(&mut self, plik: &Path, pid: &str) -> Result<PathBuf, BladPolicz<Self::Blad>> {
        plik_tymczasowy(plik, pid).map_err(|blad| BladPolicz::Inny(blad.into()))
    }
    /// `json.dumps(dane, ensure_ascii=False, indent=1)`.
    fn json_dumps(&mut self, dane: &Map<String, Value>) -> Result<String, BladPolicz<Self::Blad>> {
        Ok(dumps_json(&Value::Object(dane.clone()), 0))
    }
    /// `tmp.write_text(tresc, encoding="utf-8", newline="\n")`.
    fn zapisz_tymczasowy(&mut self, tmp: &Path, tresc: &str) -> Result<(), BladPolicz<Self::Blad>> {
        fs::write(tmp, tresc.as_bytes()).map_err(|blad| BladPolicz::Oserror(Blad::systemu(blad, tmp).to_string()))
    }
    /// `logger.debug("jarvo-wiedza: licznik księgi błędów: %s", e)`.
    fn log_licznik_blad(&mut self, tekst: &str) -> Result<(), Self::Blad> {
        self.log_debug(&format!("jarvo-wiedza: licznik księgi błędów: {tekst}"))
    }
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

fn dumps_json(v: &Value, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = " ".repeat(poziom + 1);
            let koncowe = " ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_json(x, poziom + 1)))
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
                .map(|(k, v)| format!("{wciecie}{}: {}", napis_json(k), dumps_json(v, poziom + 1)))
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

fn int_z_json(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).ok()
            } else {
                let f = n.as_f64()?;
                if f.is_finite() { Some(f.trunc() as i64) } else { None }
            }
        }
        Value::String(s) => {
            let t = system::py_strip(s);
            let (znak, reszta) = if let Some(r) = t.strip_prefix('+') {
                (1i64, r)
            } else if let Some(r) = t.strip_prefix('-') {
                (-1i64, r)
            } else {
                (1i64, t)
            };
            if reszta.is_empty() {
                return None;
            }
            let mut wynik: i64 = 0;
            let mut poprzednia_cyfra = false;
            let mut byla_cyfra = false;
            for z in reszta.chars() {
                if z == '_' {
                    if !poprzednia_cyfra {
                        return None;
                    }
                    poprzednia_cyfra = false;
                    continue;
                }
                let cyfra = z.to_digit(10)?;
                wynik = wynik.checked_mul(10)?.checked_add(i64::from(cyfra))?;
                poprzednia_cyfra = true;
                byla_cyfra = true;
            }
            if !poprzednia_cyfra || !byla_cyfra {
                return None;
            }
            Some(znak * wynik)
        }
        _ => None,
    }
}

fn plik_tymczasowy(plik: &Path, pid: &str) -> Result<PathBuf, Blad> {
    let Some(nazwa) = plik.file_name() else {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "ścieżka bez nazwy pliku"));
    };
    let nowa = format!("{}.{pid}.tmp", nazwa.to_string_lossy());
    Ok(plik.with_file_name(nowa))
}

fn policz_licznik<S: SrodowiskoPolicz>(
    srodowisko: &mut S,
    stan: &Path,
    plik: &Path,
    rel: &str,
) -> Result<i64, S::Blad> {
    let mut dane = srodowisko.licznik_bledow(stan)?;
    let poprzedni = match dane.get(rel) {
        Some(Value::Object(mapa)) => mapa.get("przypomnien"),
        _ => None,
    };
    let n = match poprzedni {
        None => 1,
        Some(v) if !prawdziwa(v) => 1,
        Some(v) => int_z_json(v).map_or(1, |i| i.saturating_add(1)),
    };
    let czas = srodowisko.czas_lokalny()?;
    let mut wpis = Map::new();
    wpis.insert("przypomnien".to_owned(), Value::Number(n.into()));
    wpis.insert("ostatnio".to_owned(), Value::String(czas));
    dane.insert(rel.to_owned(), Value::Object(wpis));
    let pid = srodowisko.pid()?;
    let tmp = match srodowisko.tmp_licznika(plik, &pid) {
        Ok(tmp) => tmp,
        Err(BladPolicz::Oserror(tekst)) => {
            srodowisko.log_licznik_blad(&tekst)?;
            return Ok(0);
        }
        Err(BladPolicz::Inny(blad)) => return Err(blad),
    };
    let tresc = match srodowisko.json_dumps(&dane) {
        Ok(tekst) => format!("{tekst}\n"),
        Err(BladPolicz::Oserror(tekst)) => {
            srodowisko.log_licznik_blad(&tekst)?;
            return Ok(0);
        }
        Err(BladPolicz::Inny(blad)) => return Err(blad),
    };
    match srodowisko.zapisz_tymczasowy(&tmp, &tresc) {
        Err(BladPolicz::Oserror(tekst)) => {
            srodowisko.log_licznik_blad(&tekst)?;
            Ok(0)
        }
        Err(BladPolicz::Inny(blad)) => Err(blad),
        Ok(()) => match srodowisko.zamien(&tmp, plik) {
            Ok(()) => Ok(n),
            Err(BladPolicz::Oserror(tekst)) => {
                srodowisko.log_licznik_blad(&tekst)?;
                Ok(0)
            }
            Err(BladPolicz::Inny(blad)) => Err(blad),
        },
    }
}

/// `policz`: przypomnienie notatki +1 w `state/bledy-licznik.json` pod blokadą i zapisem atomowym.
pub fn policz<S: SrodowiskoPolicz>(
    srodowisko: &mut S,
    stan: &Path,
    plik: &Path,
    rel: &str,
) -> Result<Option<i64>, S::Blad> {
    let plik_zamka = srodowisko.plik_zamka(stan)?;
    let mut blokada = srodowisko.zajmij(&plik_zamka, 0.5)?;
    let wynik = policz_licznik(srodowisko, stan, plik, rel);
    match wynik {
        Ok(n) => {
            blokada.wyjdz(None)?;
            Ok(Some(n))
        }
        Err(blad) => {
            if blokada.wyjdz(Some(&blad))? {
                Ok(None)
            } else {
                Err(blad)
            }
        }
    }
}

/// Źródło notatek i operacji `dopisek`: implementowane w wiązaniu (Python) i w testach rdzenia.
pub trait ZrodloWpisow {
    /// Błąd wywołania Pythona albo rdzenia.
    type Blad: From<Blad>;
    /// Typ notatki księgi.
    type Notatka: Wpis<Blad = Self::Blad>;
    /// Notatki z pamięci procesu (`wpisy`).
    fn wpisy(&mut self, skarbiec: &Path, stan: &Path) -> Result<Vec<Self::Notatka>, Self::Blad>;
    /// `lib.norm_komunikatu(tekst)`.
    fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, Self::Blad>;
    /// `_pierwszy_raz(sesja, klucz)`.
    fn pierwszy_raz(&mut self, sesja: &str, klucz: &str) -> Result<bool, Self::Blad>;
    /// `policz(lib, stan, rel, zamek, zamien)`.
    fn policz(&mut self, stan: &Path, rel: &str) -> Result<i64, Self::Blad>;
    /// `skarbiec.is_dir()`.
    fn katalog_jest(&mut self, skarbiec: &Path) -> Result<bool, Self::Blad> {
        Ok(skarbiec.is_dir())
    }
    /// `kandydaci(lista, narzedzie, blad)`.
    fn kandydaci(
        &mut self,
        lista: &[Self::Notatka],
        narzedzie: &str,
        blad: bool,
    ) -> Result<Vec<Self::Notatka>, Self::Blad> {
        kandydaci(lista, narzedzie, blad)
    }
    /// `dopasuj(lista, tekst)`.
    fn dopasuj(&mut self, lista: &[Self::Notatka], tekst: &str) -> Result<Vec<Self::Notatka>, Self::Blad> {
        dopasuj(lista, tekst)
    }
    /// `tekst_wyniku(result)`.
    fn tekst_wyniku(&mut self, result: &str) -> Result<String, Self::Blad> {
        Ok(tekst_wyniku(result))
    }
    /// `_skroc(s, n)`.
    fn skroc(&mut self, s: &str, n: isize) -> Result<String, Self::Blad> {
        Ok(skroc(s, n))
    }
    /// `w["wystapienia"] + przyrost` jako napis do komunikatu.
    fn suma_wystapien(&mut self, notatka: &Self::Notatka, przyrost: i64) -> Result<String, Self::Blad> {
        Ok((notatka.wystapienia()? + przyrost).to_string())
    }
    /// `w["wystapienia"] + policz(...)` jako napis do komunikatu.
    fn policz_i_suma(&mut self, notatka: &Self::Notatka, stan: &Path, rel: &str) -> Result<String, Self::Blad> {
        let przyrost = self.policz(stan, rel)?;
        self.suma_wystapien(notatka, przyrost)
    }
}

/// Limity i napisy `dopisek` brane z modułu wtyczki (monkeypatch na module działa).
#[derive(Debug, Clone)]
pub struct UstawieniaDopiska {
    /// `WLASNE`.
    pub wlasne: String,
    /// `NAGLOWEK`.
    pub naglowek: String,
    /// `MAX_ZNAKOW_KROKU`.
    pub max_znakow_kroku: isize,
    /// `MAX_ZNAKOW_BLOKU`.
    pub max_znakow_bloku: isize,
}

impl Default for UstawieniaDopiska {
    fn default() -> Self {
        UstawieniaDopiska {
            wlasne: WLASNE.to_owned(),
            naglowek: NAGLOWEK.to_owned(),
            max_znakow_kroku: MAX_ZNAKOW_KROKU as isize,
            max_znakow_bloku: MAX_ZNAKOW_BLOKU as isize,
        }
    }
}

/// `dopisek`: tekst pod wynikiem narzędzia (zaczyna się pustą linią) albo pusty napis.
pub fn dopisek<Z: ZrodloWpisow>(
    zrodlo: &mut Z,
    narzedzie: &str,
    result: &str,
    status: &str,
    sesja: &str,
    skarbiec: &Path,
    stan: &Path,
) -> Result<String, Z::Blad> {
    dopisek_z(
        zrodlo,
        ArgumentyDopiska {
            narzedzie,
            pobierz_result: || Ok(result.to_owned()),
            blad: status == "error",
            sesja,
            skarbiec,
            stan,
        },
        &UstawieniaDopiska::default(),
    )
}

/// Argumenty `dopisek_z` poza źródłem notatek.
pub struct ArgumentyDopiska<'a, R> {
    /// Narzędzie.
    pub narzedzie: &'a str,
    /// Leniwy odczyt wyniku.
    pub pobierz_result: R,
    /// Czy status to `error`.
    pub blad: bool,
    /// Sesja, pusta zostaje `bez-sesji`.
    pub sesja: &'a str,
    /// Katalog skarbca.
    pub skarbiec: &'a Path,
    /// Katalog stanu.
    pub stan: &'a Path,
}

impl<R> std::fmt::Debug for ArgumentyDopiska<'_, R> {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("ArgumentyDopiska")
            .field("narzedzie", &self.narzedzie)
            .field("blad", &self.blad)
            .field("sesja", &self.sesja)
            .field("skarbiec", &self.skarbiec)
            .field("stan", &self.stan)
            .finish_non_exhaustive()
    }
}

/// `dopisek` z jawnymi ustawieniami, statusem błędu i leniwym odczytem wyniku.
pub fn dopisek_z<Z, R>(
    zrodlo: &mut Z,
    argumenty: ArgumentyDopiska<'_, R>,
    ustawienia: &UstawieniaDopiska,
) -> Result<String, Z::Blad>
where
    Z: ZrodloWpisow,
    R: FnOnce() -> Result<String, Z::Blad>,
{
    let ArgumentyDopiska {
        narzedzie,
        pobierz_result,
        blad,
        sesja,
        skarbiec,
        stan,
    } = argumenty;
    if narzedzie.is_empty() || narzedzie.starts_with(&ustawienia.wlasne) || !zrodlo.katalog_jest(skarbiec)? {
        return Ok(String::new());
    }
    let sesja = if sesja.is_empty() { "bez-sesji" } else { sesja };
    let lista = zrodlo.wpisy(skarbiec, stan)?;
    let kandydaci = zrodlo.kandydaci(&lista, narzedzie, blad)?;
    if kandydaci.is_empty() && !blad {
        return Ok(String::new());
    }
    let result = pobierz_result()?;
    let tekst = zrodlo.tekst_wyniku(&result)?;
    let norm = zrodlo.norm_komunikatu(&tekst)?;
    let trafienia = zrodlo.dopasuj(&kandydaci, &norm)?;
    if trafienia.is_empty() {
        if blad && zrodlo.pierwszy_raz(sesja, &format!("nowy:{narzedzie}"))? {
            return Ok(format!("{}{}", ustawienia.naglowek, NOWY_BLAD));
        }
        return Ok(String::new());
    }
    let mut linie = Vec::new();
    for w in &trafienia {
        let sciezka = w.sciezka()?;
        if zrodlo.pierwszy_raz(sesja, &format!("n:{sciezka}"))? {
            let tytul = w.tytul()?;
            let n = zrodlo.policz_i_suma(w, stan, &sciezka)?;
            let jak = zrodlo.skroc(&w.jak()?, ustawienia.max_znakow_kroku)?;
            linie.push(format!(
                "To już było: {tytul} (wystąpień: {n}) → jak poprawnie: {jak} Zrób to zamiast ponawiać; całość: \
                 wiedza_czytaj(\"{sciezka}\")."
            ));
        } else {
            let tytul = w.tytul()?;
            linie.push(format!(
                "To już było: {tytul}: krok „jak poprawnie” masz wyżej w tej rozmowie; zrób go, nie ponawiaj."
            ));
        }
    }
    let na_linie = ustawienia.max_znakow_bloku / linie.len() as isize;
    let skrocone: Vec<String> = linie
        .iter()
        .map(|l| zrodlo.skroc(l, na_linie))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(format!("{}{}", ustawienia.naglowek, skrocone.join("\n")))
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    #[derive(Clone, Debug)]
    struct NotatkaTest {
        sciezka: String,
        tytul: String,
        jak: String,
        wystapienia: i64,
        narzedzia: Vec<String>,
        wzorce: Vec<String>,
    }

    impl Wpis for NotatkaTest {
        type Blad = Blad;

        fn narzedzia(&self) -> Result<Vec<String>, Blad> {
            Ok(self.narzedzia.clone())
        }

        fn pasuje_tekst(&self, tekst: &str) -> Result<bool, Blad> {
            Ok(self.wzorce.iter().any(|w| tekst.contains(w)))
        }

        fn sciezka(&self) -> Result<String, Blad> {
            Ok(self.sciezka.clone())
        }

        fn tytul(&self) -> Result<String, Blad> {
            Ok(self.tytul.clone())
        }

        fn jak(&self) -> Result<String, Blad> {
            Ok(self.jak.clone())
        }

        fn wystapienia(&self) -> Result<i64, Blad> {
            Ok(self.wystapienia)
        }
    }

    fn notatka(nazwa: &str, wzorce: &[&str], narzedzia: &[&str], wystapienia: i64) -> NotatkaTest {
        NotatkaTest {
            sciezka: format!("bledy/{nazwa}"),
            tytul: nazwa.to_owned(),
            jak: format!("krok dla {nazwa}"),
            wystapienia,
            narzedzia: narzedzia.iter().map(|s| (*s).to_owned()).collect(),
            wzorce: wzorce.iter().map(|s| (*s).to_owned()).collect(),
        }
    }

    fn normalizuj(tekst: &str) -> String {
        let zamienione: String = tekst
            .chars()
            .map(|z| match z {
                '’' | '‘' | 'ʼ' => '\'',
                '“' | '”' | '„' | '«' | '»' => '"',
                inne => inne,
            })
            .collect();
        system::py_split(&zamienione.to_lowercase())
            .collect::<Vec<_>>()
            .join(" ")
    }

    struct ZrodloTest {
        notatki: Vec<NotatkaTest>,
        sesje: VecDeque<(String, HashSet<String>)>,
        przyrost: i64,
        wywolania_policz: usize,
    }

    impl ZrodloTest {
        fn nowy(notatki: Vec<NotatkaTest>) -> Self {
            ZrodloTest {
                notatki,
                sesje: VecDeque::new(),
                przyrost: 0,
                wywolania_policz: 0,
            }
        }
    }

    impl ZrodloWpisow for ZrodloTest {
        type Blad = Blad;
        type Notatka = NotatkaTest;

        fn wpisy(&mut self, _skarbiec: &Path, _stan: &Path) -> Result<Vec<NotatkaTest>, Blad> {
            Ok(self.notatki.clone())
        }

        fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, Blad> {
            Ok(normalizuj(tekst))
        }

        fn pierwszy_raz(&mut self, sesja: &str, klucz: &str) -> Result<bool, Blad> {
            Ok(pierwszy_raz(&mut self.sesje, sesja, klucz))
        }

        fn policz(&mut self, _stan: &Path, _rel: &str) -> Result<i64, Blad> {
            self.wywolania_policz += 1;
            self.przyrost += 1;
            Ok(self.przyrost)
        }
    }

    fn turnstile() -> NotatkaTest {
        let mut n = notatka(
            "cloudflare nie przepuszcza komputera, krok na telefonie floty",
            &[
                "weryfikacja_czlowieka",
                "weryfikacja negatywna",
                "we couldn't verify you're human",
                "sorry, you have been blocked",
                "challenges.cloudflare.com",
            ],
            &[],
            1,
        );
        n.tytul = "Cloudflare nie przepuszcza Komputera".to_owned();
        n
    }

    fn google() -> NotatkaTest {
        let mut n = notatka(
            "google nie loguje w przeglądarce komputera, konta google na telefonie",
            &[
                "ta przeglądarka lub aplikacja może nie być bezpieczna",
                "this browser or app may not be secure",
            ],
            &[],
            1,
        );
        n.tytul = "Google nie loguje w przeglądarce Komputera".to_owned();
        n
    }

    fn ekran() -> NotatkaTest {
        let mut n = notatka(
            "ekran komputera zajęty przez inną kartę",
            &["zajete", "ekran_zmieniony", "cudze_okno"],
            &["komputer", "computer_use"],
            2,
        );
        n.tytul = "Ekran Komputera zajęty przez inną kartę".to_owned();
        n
    }

    #[test]
    fn stempel_plikow_md() {
        let t = Katalog::nowy();
        assert_eq!(stempel(&t.sciezka().join("nie-ma")), Vec::new());
        let katalog = t.sciezka().join("bledy");
        fs::create_dir_all(&katalog).unwrap();
        assert_eq!(stempel(&katalog), Vec::new());
        fs::write(katalog.join("b.md"), b"dwa").unwrap();
        fs::write(katalog.join("a.md"), b"jeden").unwrap();
        fs::write(katalog.join("inny.txt"), b"x").unwrap();
        let wynik = stempel(&katalog);
        assert_eq!(wynik.len(), 2);
        assert_eq!(wynik[0].0, "a.md");
        assert_eq!(wynik[1].0, "b.md");
        assert_eq!(wynik[0].2, 5);
        assert_eq!(wynik[1].2, 3);
    }

    #[test]
    fn wpisy_pamiec_i_zmiana_stempla() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("bledy");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("a.md"), b"x").unwrap();
        let wywolania = Rc::new(RefCell::new(Vec::new()));
        let zaladuj = |niepusty: bool| -> Result<Vec<String>, Blad> {
            wywolania.borrow_mut().push(niepusty);
            Ok(vec!["notatka".to_owned()])
        };
        let policz = || Ok::<_, Blad>(stempel(&katalog));
        let (lista, cache) = wpisy(None, 10.0, 5.0, policz, zaladuj).unwrap();
        assert_eq!(lista, vec!["notatka".to_owned()]);
        assert_eq!(*wywolania.borrow(), vec![true]);
        assert_eq!(cache.spr, 10.0);
        assert!(!cache.stempel.is_empty());
        let policz2 = || -> Result<Stempel, Blad> {
            panic!("pamięć powinna wystarczyć");
        };
        let zaladuj2 = |_niepusty: bool| -> Result<Vec<String>, Blad> {
            panic!("pamięć powinna wystarczyć");
        };
        let (lista2, cache2) = wpisy(Some(cache.clone()), 14.0, 5.0, policz2, zaladuj2).unwrap();
        assert_eq!(lista2, lista);
        assert_eq!(cache2.spr, 10.0);
        let policz3 = || Ok::<_, Blad>(stempel(&katalog));
        let zaladuj3 = |_niepusty: bool| -> Result<Vec<String>, Blad> {
            panic!("ten sam stempel");
        };
        let (_, cache3) = wpisy(Some(cache.clone()), 11.0, 0.0, policz3, zaladuj3).unwrap();
        assert_eq!(cache3.spr, 11.0);
        fs::write(katalog.join("b.md"), b"y").unwrap();
        let policz4 = || Ok::<_, Blad>(stempel(&katalog));
        let zaladuj4 = |niepusty: bool| -> Result<Vec<String>, Blad> {
            assert!(niepusty);
            Ok(vec!["nowa".to_owned()])
        };
        let (lista4, _) = wpisy(Some(cache3), 12.0, 0.0, policz4, zaladuj4).unwrap();
        assert_eq!(lista4, vec!["nowa".to_owned()]);
    }

    #[test]
    fn wpisy_pusty_katalog_i_blad_zaladowania() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("pusty");
        fs::create_dir_all(&katalog).unwrap();
        let policz = || Ok::<_, Blad>(stempel(&katalog));
        let (lista, cache) = wpisy(None, 1.0, 5.0, policz, |niepusty| {
            assert!(!niepusty);
            Ok::<_, Blad>(Vec::<String>::new())
        })
        .unwrap();
        assert!(lista.is_empty());
        assert!(cache.stempel.is_empty());
        let policz2 = || Ok::<_, Blad>(stempel(&katalog));
        let blad = wpisy(None, 1.0, 5.0, policz2, |_| {
            Err::<Vec<String>, Blad>(Blad::komunikat(Rodzaj::ZlaWartosc, "zle"))
        });
        assert!(blad.is_err());
    }

    #[test]
    fn tekst_wyniku_rozpakowuje_json_i_ucieczki() {
        let wynik = r#"{"error": "Ta przegl\u0105darka lub aplikacja mo\u017ce nie by\u0107 bezpieczna"}"#;
        let tekst = tekst_wyniku(wynik);
        assert!(tekst.contains("Ta przeglądarka lub aplikacja może nie być bezpieczna"));
        assert!(!tekst.contains("\\u0105"));
        assert_eq!(tekst_wyniku(r#"{"a": "x", "b": ["y", {"c": "z"}], "d": 1}"#), "x\ny\nz");
        assert_eq!(tekst_wyniku("[]"), "");
        assert_eq!(tekst_wyniku("{zle"), "{zle");
        let gleboko = format!("{}\"x\"{}", "[".repeat(8), "]".repeat(8));
        assert_eq!(tekst_wyniku(&gleboko), "x");
        let za_gleboko = format!("{}\"x\"{}", "[".repeat(9), "]".repeat(9));
        assert_eq!(tekst_wyniku(&za_gleboko), "");
    }

    #[test]
    fn tekst_wyniku_przycina_dlugi_wynik() {
        let dlugi = format!("{}KONIEC", "x".repeat(200_000));
        let tekst = tekst_wyniku(&dlugi);
        assert_eq!(tekst.chars().count(), MAX_SKAN + 1 + KONIEC_SKAN);
        assert!(tekst.starts_with(&"x".repeat(MAX_SKAN)));
        assert!(tekst.ends_with("KONIEC"));
        let krotki = "x".repeat(MAX_SKAN + KONIEC_SKAN);
        assert_eq!(tekst_wyniku(&krotki), krotki);
        let za_duzy_json = format!("[{}]", "a".repeat(MAX_JSON));
        assert!(tekst_wyniku(&za_duzy_json).starts_with('['));
    }

    #[test]
    fn narzedzie_pasuje_wzory() {
        let wzory = vec!["komputer".to_owned(), "mcp__phone__*".to_owned()];
        assert!(narzedzie_pasuje(&wzory, "komputer"));
        assert!(narzedzie_pasuje(&wzory, "mcp__phone__act"));
        assert!(!narzedzie_pasuje(&wzory, "mcp__phone"));
        assert!(!narzedzie_pasuje(&wzory, "browser_exec"));
        assert!(narzedzie_pasuje(&["*".to_owned()], "cokolwiek"));
        assert!(!narzedzie_pasuje(&[], "komputer"));
    }

    #[test]
    fn kandydaci_wedlug_narzedzia_i_statusu() {
        let lista = vec![
            notatka("ogolna", &["x"], &[], 1),
            notatka("komputerowa", &["y"], &["komputer", "computer_use"], 1),
            notatka("telefon", &["z"], &["mcp__phone__*"], 1),
        ];
        let zwykle = kandydaci(&lista, "komputer", false).unwrap();
        assert_eq!(zwykle.len(), 2);
        assert_eq!(zwykle[0].tytul, "ogolna");
        assert_eq!(zwykle[1].tytul, "komputerowa");
        let czytanie = kandydaci(&lista, "read_file", false).unwrap();
        assert!(czytanie.is_empty());
        let blad = kandydaci(&lista, "read_file", true).unwrap();
        assert_eq!(blad.len(), 1);
        assert_eq!(blad[0].tytul, "ogolna");
        let telefon = kandydaci(&lista, "mcp__phone__act", false).unwrap();
        assert_eq!(telefon.len(), 2);
        assert_eq!(telefon[1].tytul, "telefon");
    }

    #[test]
    fn dopasuj_najwyzej_dwie_notatki() {
        let lista = vec![
            notatka("pierwsza", &["zajete"], &[], 1),
            notatka("druga", &["zajete"], &[], 1),
            notatka("trzecia", &["zajete"], &[], 1),
            notatka("czwarta", &["zajete"], &[], 1),
        ];
        let wynik = dopasuj(&lista, "ekran zajete teraz").unwrap();
        assert_eq!(wynik.len(), MAX_TRAFIEN);
        assert_eq!(wynik[0].tytul, "pierwsza");
        assert_eq!(wynik[1].tytul, "druga");
        assert!(dopasuj(&lista, "cos innego").unwrap().is_empty());
    }

    #[derive(Clone)]
    struct WezelTest {
        napis: Option<String>,
        dzieci: Option<Vec<WezelTest>>,
    }

    impl WezelNapisy for WezelTest {
        type Blad = Blad;

        fn jako_napis(&self) -> Option<String> {
            self.napis.clone()
        }

        fn dzieci(&self) -> Result<Option<Vec<WezelTest>>, Blad> {
            Ok(self.dzieci.clone())
        }
    }

    #[test]
    fn napisy_zbierane_do_glebokosci_8() {
        let wezel = WezelTest {
            napis: None,
            dzieci: Some(vec![
                WezelTest {
                    napis: Some("a".to_owned()),
                    dzieci: None,
                },
                WezelTest {
                    napis: None,
                    dzieci: Some(vec![WezelTest {
                        napis: Some("b".to_owned()),
                        dzieci: None,
                    }]),
                },
            ]),
        };
        let mut wynik = Vec::new();
        zbierz_napisy(&wezel, 0, &mut |s: &str| {
            wynik.push(s.to_owned());
            Ok::<(), Blad>(())
        })
        .unwrap();
        assert_eq!(wynik, vec!["a".to_owned(), "b".to_owned()]);
        let mut za_gleboko = WezelTest {
            napis: Some("x".to_owned()),
            dzieci: None,
        };
        for _ in 0..9 {
            za_gleboko = WezelTest {
                napis: None,
                dzieci: Some(vec![za_gleboko]),
            };
        }
        let mut pusto = Vec::new();
        zbierz_napisy(&za_gleboko, 0, &mut |s: &str| {
            pusto.push(s.to_owned());
            Ok::<(), Blad>(())
        })
        .unwrap();
        assert!(pusto.is_empty());
    }

    #[test]
    fn pierwszy_raz_sesje_i_ograniczenie() {
        let mut sesje = VecDeque::new();
        assert!(pierwszy_raz(&mut sesje, "s1", "n:a"));
        assert!(!pierwszy_raz(&mut sesje, "s1", "n:a"));
        assert!(pierwszy_raz(&mut sesje, "s1", "n:b"));
        assert!(pierwszy_raz(&mut sesje, "s2", "n:a"));
        sesje.clear();
        for i in 0..MAX_SESJI {
            assert!(pierwszy_raz(&mut sesje, &format!("s{i}"), "x"));
        }
        assert_eq!(sesje.len(), MAX_SESJI);
        assert!(sesje.iter().any(|(nazwa, _)| nazwa == "s0"));
        assert!(pierwszy_raz(&mut sesje, "nowa", "x"));
        assert_eq!(sesje.len(), MAX_SESJI);
        assert!(!sesje.iter().any(|(nazwa, _)| nazwa == "s0"));
        assert!(sesje.iter().any(|(nazwa, _)| nazwa == "nowa"));
    }

    #[test]
    fn skroc_biale_znaki_i_wielokropek() {
        assert_eq!(skroc("  a   b  ", 10), "a b");
        assert_eq!(skroc("abcdef", 4), "abc…");
        assert_eq!(skroc("ab cdef", 4), "ab…");
        assert_eq!(skroc("", 0), "");
        assert_eq!(skroc("abc", 3), "abc");
    }

    struct BlokadaTest {
        wyjscia: Rc<RefCell<Vec<Option<bool>>>>,
        blad_wyjscia: Rc<RefCell<Option<String>>>,
    }

    impl BlokadaPolicz<Blad> for BlokadaTest {
        fn wyjdz(&mut self, blad: Option<&Blad>) -> Result<bool, Blad> {
            self.wyjscia.borrow_mut().push(Some(blad.is_some()));
            if let Some(b) = blad {
                *self.blad_wyjscia.borrow_mut() = Some(b.to_string());
            }
            Ok(false)
        }
    }

    type ZamienTest = Box<dyn FnMut(&Path, &Path) -> Result<(), BladPolicz<Blad>>>;

    struct SrodowiskoTest {
        dane: Map<String, Value>,
        czas: String,
        logi: Vec<String>,
        zamien: ZamienTest,
        wejscia: Vec<(PathBuf, f64)>,
        wyjscia: Rc<RefCell<Vec<Option<bool>>>>,
        blad_wyjscia: Rc<RefCell<Option<String>>>,
    }

    impl SrodowiskoTest {
        fn nowy(dane: Value) -> Self {
            let dane = match dane {
                Value::Object(mapa) => mapa,
                _ => Map::new(),
            };
            SrodowiskoTest {
                dane,
                czas: "2026-11-17 12:00".to_owned(),
                logi: Vec::new(),
                zamien: Box::new(|tmp: &Path, plik: &Path| {
                    fs::rename(tmp, plik).map_err(|e| BladPolicz::Oserror(Blad::systemu(e, tmp).to_string()))
                }),
                wejscia: Vec::new(),
                wyjscia: Rc::new(RefCell::new(Vec::new())),
                blad_wyjscia: Rc::new(RefCell::new(None)),
            }
        }
    }

    impl SrodowiskoPolicz for SrodowiskoTest {
        type Blad = Blad;
        type Blokada = BlokadaTest;

        fn licznik_bledow(&mut self, _stan: &Path) -> Result<Map<String, Value>, Blad> {
            Ok(self.dane.clone())
        }

        fn czas_lokalny(&mut self) -> Result<String, Blad> {
            Ok(self.czas.clone())
        }

        fn zamien(&mut self, tmp: &Path, plik: &Path) -> Result<(), BladPolicz<Blad>> {
            (self.zamien)(tmp, plik)
        }

        fn log_debug(&mut self, tekst: &str) -> Result<(), Blad> {
            self.logi.push(tekst.to_owned());
            Ok(())
        }

        fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<BlokadaTest, Blad> {
            self.wejscia.push((plik.to_path_buf(), czekaj));
            Ok(BlokadaTest {
                wyjscia: self.wyjscia.clone(),
                blad_wyjscia: self.blad_wyjscia.clone(),
            })
        }
    }

    #[test]
    fn policz_liczy_i_zapisuje_json() {
        let t = Katalog::nowy();
        let stan = t.sciezka().join("stan");
        fs::create_dir_all(&stan).unwrap();
        let plik = stan.join("bledy-licznik.json");
        let mut srodowisko = SrodowiskoTest::nowy(json!({}));
        let n = policz(&mut srodowisko, &stan, &plik, "bledy/a").unwrap();
        assert_eq!(n, Some(1));
        assert_eq!(srodowisko.wejscia, vec![(stan.join(PLIK_ZAMKA), 0.5)]);
        assert_eq!(*srodowisko.wyjscia.borrow(), vec![Some(false)]);
        let zapis = fs::read_to_string(&plik).unwrap();
        assert_eq!(
            zapis,
            "{\n \"bledy/a\": {\n  \"przypomnien\": 1,\n  \"ostatnio\": \"2026-11-17 12:00\"\n }\n}\n"
        );
        let mut drugi = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": 1}}));
        assert_eq!(policz(&mut drugi, &stan, &plik, "bledy/a").unwrap(), Some(2));
        let mut trzeci = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": "2"}}));
        assert_eq!(policz(&mut trzeci, &stan, &plik, "bledy/a").unwrap(), Some(3));
        let mut czwarty = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": 0}}));
        assert_eq!(policz(&mut czwarty, &stan, &plik, "bledy/a").unwrap(), Some(1));
        let mut piaty = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": "zle"}}));
        assert_eq!(policz(&mut piaty, &stan, &plik, "bledy/a").unwrap(), Some(1));
        let mut szosty = SrodowiskoTest::nowy(json!({"bledy/a": "nie"}));
        assert_eq!(policz(&mut szosty, &stan, &plik, "bledy/a").unwrap(), Some(1));
        let mut siodmy = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": 2.9}}));
        assert_eq!(policz(&mut siodmy, &stan, &plik, "bledy/a").unwrap(), Some(3));
        let mut osmy = SrodowiskoTest::nowy(json!({"bledy/a": {"przypomnien": true}}));
        assert_eq!(policz(&mut osmy, &stan, &plik, "bledy/a").unwrap(), Some(2));
    }

    #[test]
    fn policz_oserror_zamien_i_zapis() {
        let t = Katalog::nowy();
        let stan = t.sciezka().join("stan");
        fs::create_dir_all(&stan).unwrap();
        let plik = stan.join("bledy-licznik.json");
        let mut srodowisko = SrodowiskoTest::nowy(json!({}));
        srodowisko.zamien = Box::new(|_tmp: &Path, _plik: &Path| Err(BladPolicz::Oserror("zablokowany".to_owned())));
        assert_eq!(policz(&mut srodowisko, &stan, &plik, "bledy/a").unwrap(), Some(0));
        assert_eq!(
            srodowisko.logi,
            vec!["jarvo-wiedza: licznik księgi błędów: zablokowany".to_owned()]
        );
        assert_eq!(*srodowisko.wyjscia.borrow(), vec![Some(false)]);
        let mut srodowisko2 = SrodowiskoTest::nowy(json!({}));
        let brak = stan.join("nie-ma").join("bledy-licznik.json");
        assert_eq!(policz(&mut srodowisko2, &stan, &brak, "bledy/a").unwrap(), Some(0));
        assert_eq!(srodowisko2.logi.len(), 1);
        assert!(srodowisko2.logi[0].contains("No such file or directory"));
        let mut srodowisko3 = SrodowiskoTest::nowy(json!({}));
        srodowisko3.zamien = Box::new(|_tmp: &Path, _plik: &Path| {
            Err(BladPolicz::Inny(Blad::komunikat(Rodzaj::ZlaWartosc, "inny blad")))
        });
        let blad = policz(&mut srodowisko3, &stan, &plik, "bledy/a").unwrap_err();
        assert_eq!(blad.to_string(), "inny blad");
        assert_eq!(*srodowisko3.wyjscia.borrow(), vec![Some(true)]);
        assert!(srodowisko3.blad_wyjscia.borrow().is_some());
    }

    #[test]
    fn dopisek_turnstile_raz_na_sesje_i_licznik() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile(), google(), ekran()]);
        let wynik = json!({
            "status": "zablokowane",
            "rule": "weryfikacja_czlowieka",
            "reason": "okienko „jestem człowiekiem” na dataannotation.tech: Weryfikacja negatywna"
        })
        .to_string();
        let d = dopisek(&mut zrodlo, "komputer", &wynik, "ok", "s1", &skarbiec, &skarbiec).unwrap();
        assert!(d.starts_with("\n\n[księga błędów] To już było: Cloudflare nie przepuszcza Komputera"));
        assert!(d.contains("jak poprawnie: krok dla cloudflare"));
        assert!(d.contains("(wystąpień: 2)"));
        assert!(d.contains("wiedza_czytaj(\"bledy/cloudflare nie przepuszcza komputera, krok na telefonie floty\")"));
        assert_eq!(zrodlo.wywolania_policz, 1);
        let d2 = dopisek(&mut zrodlo, "komputer", &wynik, "ok", "s1", &skarbiec, &skarbiec).unwrap();
        assert!(d2.contains("masz wyżej w tej rozmowie"));
        assert!(!d2.contains("jak poprawnie:"));
        assert_eq!(zrodlo.wywolania_policz, 1);
        let d3 = dopisek(
            &mut zrodlo,
            "mcp__phone__act",
            "We couldn’t verify you’re human",
            "ok",
            "s2",
            &skarbiec,
            &skarbiec,
        )
        .unwrap();
        assert!(d3.contains("(wystąpień: 3)"));
        assert_eq!(zrodlo.wywolania_policz, 2);
    }

    #[test]
    fn dopisek_sukces_bez_dopisku_a_czytanie_tresci_nie_przypomina() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile(), google(), ekran()]);
        let pusty = |z: &mut ZrodloTest, narzedzie: &str, wynik: &str, status: &str, sesja: &str| {
            dopisek(z, narzedzie, wynik, status, sesja, &skarbiec, &skarbiec).unwrap()
        };
        assert_eq!(
            pusty(
                &mut zrodlo,
                "komputer",
                r#"{"status": "ok", "url": "https://example.com"}"#,
                "ok",
                "s1"
            ),
            ""
        );
        assert_eq!(
            pusty(&mut zrodlo, "web_search", "Wyniki: 3 strony o kawie", "ok", "s1"),
            ""
        );
        assert_eq!(
            pusty(
                &mut zrodlo,
                "read_file",
                "notatka: We couldn't verify you're human",
                "ok",
                "s1"
            ),
            ""
        );
        assert_eq!(
            pusty(
                &mut zrodlo,
                "wiedza_czytaj",
                "We couldn't verify you're human",
                "error",
                "s1"
            ),
            ""
        );
        assert_eq!(
            pusty(&mut zrodlo, "browser_exec", r#"{"odmowa": "zajete"}"#, "ok", "s1"),
            ""
        );
        let d = pusty(
            &mut zrodlo,
            "komputer",
            r#"{"odmowa": "zajete", "powod": "ekran ma karta t_1"}"#,
            "ok",
            "s1",
        );
        assert!(d.contains("Ekran Komputera zajęty przez inną kartę"));
        assert_eq!(
            pusty(&mut zrodlo, "komputer", "Wszystkie miejsca zajęte", "ok", "s3"),
            ""
        );
    }

    #[test]
    fn dopisek_blad_bez_notatki_prosi_o_zapis_raz() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(Vec::new());
        let d = dopisek(
            &mut zrodlo,
            "terminal",
            r#"{"error": "ModuleNotFoundError: No module named foo"}"#,
            "error",
            "s1",
            &skarbiec,
            &skarbiec,
        )
        .unwrap();
        assert!(d.starts_with("\n\n[księga błędów] Tego błędu nie ma w księdze błędów"));
        assert!(d.contains("wiedza_zapisz z typ=blad"));
        assert_eq!(
            dopisek(
                &mut zrodlo,
                "terminal",
                r#"{"error": "inny błąd"}"#,
                "error",
                "s1",
                &skarbiec,
                &skarbiec
            )
            .unwrap(),
            ""
        );
        assert!(
            dopisek(
                &mut zrodlo,
                "terminal",
                r#"{"error": "x"}"#,
                "error",
                "s9",
                &skarbiec,
                &skarbiec
            )
            .unwrap()
            .contains("Tego błędu nie ma")
        );
        assert_eq!(
            dopisek(
                &mut zrodlo,
                "terminal",
                r#"{"output": "ok"}"#,
                "ok",
                "s10",
                &skarbiec,
                &skarbiec
            )
            .unwrap(),
            ""
        );
    }

    #[test]
    fn dopisek_najwyzej_dwie_notatki_i_dlugosc() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let notatki: Vec<NotatkaTest> = (0..4)
            .map(|i| {
                let mut n = notatka(&format!("notatka {i}"), &["x"], &[], 1);
                n.jak = "y".repeat(500);
                n
            })
            .collect();
        let mut zrodlo = ZrodloTest::nowy(notatki);
        let dlugi = format!(
            "{} We couldn't verify you're human · This browser or app may not be secure · \
             API rate limit exceeded · Iteration budget exhausted",
            "x".repeat(200_000)
        );
        let d = dopisek(&mut zrodlo, "browser_exec", &dlugi, "error", "s1", &skarbiec, &skarbiec).unwrap();
        assert_eq!(d.matches("To już było:").count(), MAX_TRAFIEN);
        assert!(d.chars().count() <= MAX_ZNAKOW_BLOKU + NAGLOWEK.chars().count() + MAX_TRAFIEN);
    }

    #[test]
    fn dopisek_pusty_narzedzie_wiedza_i_brak_katalogu() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile()]);
        assert_eq!(
            dopisek(&mut zrodlo, "", "x", "error", "s1", &skarbiec, &skarbiec).unwrap(),
            ""
        );
        assert_eq!(
            dopisek(&mut zrodlo, "wiedza_czytaj", "x", "error", "s1", &skarbiec, &skarbiec).unwrap(),
            ""
        );
        let brak = t.sciezka().join("nie-ma");
        assert_eq!(
            dopisek(&mut zrodlo, "komputer", "x", "error", "s1", &brak, &skarbiec).unwrap(),
            ""
        );
    }

    #[test]
    fn wpisy_ze_zmiana_wskazuje_zmiane() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("bledy");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("a.md"), b"x").unwrap();
        let (_, cache, zmiana) = wpisy_ze_zmiana(
            None,
            10.0,
            5.0,
            || Ok::<_, Blad>(stempel(&katalog)),
            |_niepusty| -> Result<Vec<String>, Blad> { Ok(vec!["notatka".to_owned()]) },
        )
        .unwrap();
        assert_eq!(zmiana, ZmianaWpisow::Przeladowano);
        let (_, cache2, zmiana2) = wpisy_ze_zmiana(
            Some(cache),
            14.0,
            5.0,
            || -> Result<Stempel, Blad> { panic!("pamiec powinna wystarczyc") },
            |_| -> Result<Vec<String>, Blad> { panic!("pamiec powinna wystarczyc") },
        )
        .unwrap();
        assert_eq!(zmiana2, ZmianaWpisow::Brak);
        assert_eq!(cache2.spr, 10.0);
        let (_, cache3, zmiana3) = wpisy_ze_zmiana(
            Some(cache2),
            11.0,
            0.0,
            || Ok::<_, Blad>(stempel(&katalog)),
            |_| -> Result<Vec<String>, Blad> { panic!("ten sam stempel") },
        )
        .unwrap();
        assert_eq!(zmiana3, ZmianaWpisow::Stempel);
        assert_eq!(cache3.spr, 11.0);
        fs::write(katalog.join("b.md"), b"y").unwrap();
        let (lista, _, zmiana4) = wpisy_ze_zmiana(
            Some(cache3),
            12.0,
            0.0,
            || Ok::<_, Blad>(stempel(&katalog)),
            |niepusty| -> Result<Vec<String>, Blad> {
                assert!(niepusty);
                Ok(vec!["nowa".to_owned()])
            },
        )
        .unwrap();
        assert_eq!(zmiana4, ZmianaWpisow::Przeladowano);
        assert_eq!(lista, vec!["nowa".to_owned()]);
    }

    #[test]
    fn tekst_wyniku_z_parser_i_limity() {
        let wynik = tekst_wyniku_z(r#"{"a": "x"}"#, 100, 100, 100, |tekst| {
            assert_eq!(tekst, r#"{"a": "x"}"#);
            Ok::<_, Blad>(Some("z parsera".to_owned()))
        })
        .unwrap();
        assert_eq!(wynik, "z parsera");
        let wynik2 = tekst_wyniku_z(r#"{"a":1}"#, 100, 100, 100, |_| Ok::<_, Blad>(None)).unwrap();
        assert_eq!(wynik2, r#"{"a":1}"#);
        let wynik3 = tekst_wyniku_z(r#"{"a":1}"#, 2, 100, 100, |_| -> Result<Option<String>, Blad> {
            panic!("za dlugi json nie powinien byc parsowany")
        })
        .unwrap();
        assert_eq!(wynik3, r#"{"a":1}"#);
        assert_eq!(
            tekst_wyniku_z("abcdefghij", 100, 4, 2, |_| Ok::<_, Blad>(None)).unwrap(),
            "abcd\nij"
        );
        assert_eq!(
            tekst_wyniku_z("abcdefghij", 100, 4, 0, |_| Ok::<_, Blad>(None)).unwrap(),
            "abcd\nabcdefghij"
        );
    }

    #[test]
    fn kandydaci_z_i_dopasuj_z_limity() {
        let lista = vec![
            notatka("ogolna", &["x"], &[], 1),
            notatka("komputerowa", &["y"], &["komputer"], 1),
            notatka("telefon", &["z"], &["mcp__phone__*"], 1),
        ];
        let czytajace = vec!["read_file".to_owned()];
        let wynik = kandydaci_z(&lista, "komputer", false, &czytajace, |wzory, nazwa| {
            Ok::<_, Blad>(
                wzory
                    .iter()
                    .any(|w| w == nazwa || w.strip_suffix('*').is_some_and(|p| nazwa.starts_with(p))),
            )
        })
        .unwrap();
        assert_eq!(wynik.len(), 2);
        assert_eq!(wynik[1].tytul, "komputerowa");
        let czytanie = kandydaci_z(&lista, "read_file", false, &czytajace, |_, _| Ok::<_, Blad>(false)).unwrap();
        assert!(czytanie.is_empty());
        let dopasowane = dopasuj_z(&lista, "x y z", 1).unwrap();
        assert_eq!(dopasowane.len(), 1);
        assert_eq!(dopasowane[0].tytul, "ogolna");
    }

    #[test]
    fn dopisek_z_leniwy_wynik_i_ustawienia() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile()]);
        let puste = dopisek_z(
            &mut zrodlo,
            ArgumentyDopiska {
                narzedzie: "",
                pobierz_result: || -> Result<String, Blad> { panic!("wynik nie powinien byc czytany") },
                blad: false,
                sesja: "s1",
                skarbiec: &skarbiec,
                stan: &skarbiec,
            },
            &UstawieniaDopiska::default(),
        )
        .unwrap();
        assert_eq!(puste, "");
        let ustawienia = UstawieniaDopiska {
            wlasne: "wiedza_".to_owned(),
            naglowek: "[test] ".to_owned(),
            max_znakow_kroku: 360,
            max_znakow_bloku: 1000,
        };
        let wynik = dopisek_z(
            &mut zrodlo,
            ArgumentyDopiska {
                narzedzie: "komputer",
                pobierz_result: || Ok::<_, Blad>("Weryfikacja negatywna".to_owned()),
                blad: false,
                sesja: "s2",
                skarbiec: &skarbiec,
                stan: &skarbiec,
            },
            &ustawienia,
        )
        .unwrap();
        assert!(wynik.starts_with("[test] To już było: Cloudflare"));
    }
}
