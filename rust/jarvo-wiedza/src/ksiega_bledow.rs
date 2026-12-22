//! Księga błędów pod wynikiem narzędzia (hak `transform_tool_result`, docs/WIEDZA.md §4b).
//!
//! Notatki `bledy/` z sygnaturami trzymane w pamięci procesu; pliki czytane od nowa po zmianie katalogu
//! (sprawdzenie najwyżej co KONTROLA_S). Dopisek pod wynikiem: lekcja z krokiem „jak poprawnie”, a pod błędem bez
//! notatki jedna linia o zapisie błędu. Licznik przypomnień w `state/bledy-licznik.json` pod blokadą międzyprocesową
//! i zapisem atomowym. Logika jest w Rust bez wywołań Pythona: wpisy i licznik z `metody_sk`, normalizacja
//! i wzorce sygnatur z `jarvo_skarbiec::lint`, a pliki i zamki z `jarvo-skarbiec`. Wejście modułu: [`wywolaj`]
//! (operacje `wpisy`, `tekst_wyniku`, `kandydaci`, `dopasuj`, `policz`, `dopisek`, `stale`).

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Instant, UNIX_EPOCH};

use serde_json::{Map, Value};

use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::system;
use jarvo_skarbiec::lint::{Wzorzec, norm_komunikatu, wzorzec_z_napisu};
use jarvo_skarbiec::pamiec::{ZamekPliku, zamek_pliku};
use jarvo_skarbiec::skarbiec::{KSIEGA, zamien_plik};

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

/// `wpisy`: notatki księgi z pamięci procesu i informacja, czy wpis pamięci się zmienił.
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

/// `json.loads` Pythona dla wyniku narzędzia: NaN, Infinity, wielkie liczby, `-0` i samotne surrogaty UTF-16
/// (zamieniane na unikalne znaki z zakresu prywatnego, żeby nie kolidowały z prawdziwym tekstem) nie mogą
/// przewrócić rozpakowania samych napisów. Składnię i klucze nadal waliduje `serde_json`.
fn hex4(b: &[u8]) -> Option<u16> {
    if b.len() < 4 {
        return None;
    }
    let mut n = 0u16;
    for &c in &b[..4] {
        let d = (c as char).to_digit(16)? as u16;
        n = n * 16 + d;
    }
    Some(n)
}

fn surrogat_na_znak(unit: u16, out: &mut Vec<u8>) {
    let kod = if (0xD800..=0xDBFF).contains(&unit) {
        0xE000 + u32::from(unit - 0xD800)
    } else if (0xDC00..=0xDFFF).contains(&unit) {
        0xE400 + u32::from(unit - 0xDC00)
    } else {
        return;
    };
    if let Some(z) = char::from_u32(kod) {
        let mut bufor = [0u8; 4];
        out.extend_from_slice(z.encode_utf8(&mut bufor).as_bytes());
    }
}

fn loads_json_pythona(s: &str) -> Option<Value> {
    let b = s.as_bytes();
    let mut out: Vec<u8> = Vec::with_capacity(b.len());
    let mut i = 0usize;
    let mut w_napisie = false;
    while i < b.len() {
        let c = b[i];
        if w_napisie {
            if c == b'"' {
                out.push(c);
                i += 1;
                w_napisie = false;
            } else if c == b'\\' {
                if i + 1 >= b.len() {
                    out.push(c);
                    i += 1;
                    continue;
                }
                let nast = b[i + 1];
                if nast == b'u'
                    && i + 6 <= b.len()
                    && let Some(unit) = hex4(&b[i + 2..i + 6])
                {
                    if (0xD800..=0xDBFF).contains(&unit) {
                        if i + 12 <= b.len()
                            && b[i + 6] == b'\\'
                            && b[i + 7] == b'u'
                            && let Some(low) = hex4(&b[i + 8..i + 12])
                            && (0xDC00..=0xDFFF).contains(&low)
                        {
                            out.extend_from_slice(&b[i..i + 12]);
                            i += 12;
                            continue;
                        }
                        surrogat_na_znak(unit, &mut out);
                        i += 6;
                        continue;
                    }
                    if (0xDC00..=0xDFFF).contains(&unit) {
                        surrogat_na_znak(unit, &mut out);
                        i += 6;
                        continue;
                    }
                    out.extend_from_slice(&b[i..i + 6]);
                    i += 6;
                    continue;
                }
                out.extend_from_slice(&b[i..i + 2]);
                i += 2;
            } else {
                out.push(c);
                i += 1;
            }
        } else if c == b'"' {
            out.push(c);
            i += 1;
            w_napisie = true;
        } else if c == b'-' && b[i..].starts_with(b"-Infinity") {
            out.extend_from_slice(b"null");
            i += 9;
        } else if c == b'N' && b[i..].starts_with(b"NaN") {
            out.extend_from_slice(b"null");
            i += 3;
        } else if c == b'I' && b[i..].starts_with(b"Infinity") {
            out.extend_from_slice(b"null");
            i += 8;
        } else if c == b'-' || c.is_ascii_digit() {
            let start = i;
            let mut j = i;
            if b[j] == b'-' {
                j += 1;
            }
            if j >= b.len() || !b[j].is_ascii_digit() {
                out.push(c);
                i += 1;
                continue;
            }
            if b[j] == b'0' {
                j += 1;
            } else {
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
            }
            let mut poprawna = true;
            if j < b.len() && b[j] == b'.' {
                j += 1;
                let pocz = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j == pocz {
                    poprawna = false;
                }
            }
            if poprawna && j < b.len() && (b[j] == b'e' || b[j] == b'E') {
                j += 1;
                if j < b.len() && (b[j] == b'+' || b[j] == b'-') {
                    j += 1;
                }
                let pocz = j;
                while j < b.len() && b[j].is_ascii_digit() {
                    j += 1;
                }
                if j == pocz {
                    poprawna = false;
                }
            }
            let granica = j >= b.len() || matches!(b[j], b' ' | b'\t' | b'\n' | b'\r' | b',' | b']' | b'}' | b':');
            if poprawna && granica {
                out.push(b'0');
            } else {
                out.extend_from_slice(&b[start..j]);
            }
            i = j;
        } else {
            out.push(c);
            i += 1;
        }
    }
    let tekst = String::from_utf8(out).ok()?;
    serde_json::from_str::<Value>(&tekst).ok()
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

/// `tekst_wyniku`: wynik JSON rozpakowany (same napisy, bez ucieczek), długi przycięty do początku i końca.
pub fn tekst_wyniku(result: &str) -> String {
    let mut t = result.to_owned();
    if (result.starts_with('{') || result.starts_with('['))
        && result.chars().count() <= MAX_JSON
        && let Some(dane) = loads_json_pythona(result)
    {
        let mut napisy = Vec::new();
        napisy_json(&dane, &mut napisy, 0);
        t = napisy.join("\n");
    }
    przytnij_tekst(&t, MAX_SKAN, KONIEC_SKAN)
}

/// `_narzedzie_pasuje`: równość albo wzór z końcowym `*` (przedrostek).
pub fn narzedzie_pasuje(wzory: &[String], narzedzie: &str) -> bool {
    wzory
        .iter()
        .any(|w| narzedzie == w || w.strip_suffix('*').is_some_and(|p| narzedzie.starts_with(p)))
}

/// Notatka księgi widziana z rdzenia: dostęp do pól i dopasowanie wzorców (`fancy-regex::Regex::is_match`).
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
    let mut wynik = Vec::new();
    for w in lista {
        let narzedzia = w.narzedzia()?;
        let pasuje = if !narzedzia.is_empty() {
            narzedzie_pasuje(&narzedzia, narzedzie)
        } else {
            blad || !CZYTAJACE.contains(&narzedzie)
        };
        if pasuje {
            wynik.push(w.clone());
        }
    }
    Ok(wynik)
}

/// `dopasuj`: notatki z listy, których sygnatura jest w tekście, najwyżej MAX_TRAFIEN.
pub fn dopasuj<W: Wpis>(lista: &[W], tekst: &str) -> Result<Vec<W>, W::Blad> {
    let mut wynik = Vec::new();
    for w in lista {
        if w.pasuje_tekst(tekst)? {
            wynik.push(w.clone());
            if wynik.len() == MAX_TRAFIEN {
                break;
            }
        }
    }
    Ok(wynik)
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
    /// `dane[rel] = {"przypomnien": n, "ostatnio": czas}` na oryginalnym słowniku.
    fn zapisz_wpis(&mut self, _rel: &str, _n: i64, _czas: &str) -> Result<(), Self::Blad> {
        Ok(())
    }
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
        Ok(dumps(&Value::Object(dane.clone()), false, false, Some(1)))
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
        Value::String(s) => parsuj::<i64>(s),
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
    wpis.insert("ostatnio".to_owned(), Value::String(czas.clone()));
    dane.insert(rel.to_owned(), Value::Object(wpis));
    srodowisko.zapisz_wpis(rel, n, &czas)?;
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

/// Źródło notatek i operacji `dopisek`: implementowane w Ruście (`ZrodloRust`) i w testach.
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
}

/// `dopisek`: tekst pod wynikiem narzędzia (zaczyna się pustą linią) albo pusty napis.
pub fn dopisek<Z, R>(
    zrodlo: &mut Z,
    narzedzie: &str,
    pobierz_result: R,
    blad: bool,
    sesja: &str,
    skarbiec: &Path,
    stan: &Path,
) -> Result<String, Z::Blad>
where
    Z: ZrodloWpisow,
    R: FnOnce() -> Result<String, Z::Blad>,
{
    if narzedzie.is_empty() || narzedzie.starts_with(WLASNE) || !zrodlo.katalog_jest(skarbiec)? {
        return Ok(String::new());
    }
    let sesja = if sesja.is_empty() { "bez-sesji" } else { sesja };
    let lista = zrodlo.wpisy(skarbiec, stan)?;
    let kandydaci = kandydaci(&lista, narzedzie, blad)?;
    if kandydaci.is_empty() && !blad {
        return Ok(String::new());
    }
    let result = pobierz_result()?;
    let tekst = tekst_wyniku(&result);
    let norm = zrodlo.norm_komunikatu(&tekst)?;
    let trafienia = dopasuj(&kandydaci, &norm)?;
    if trafienia.is_empty() {
        if blad && zrodlo.pierwszy_raz(sesja, &format!("nowy:{narzedzie}"))? {
            return Ok(format!("{NAGLOWEK}{NOWY_BLAD}"));
        }
        return Ok(String::new());
    }
    let mut linie = Vec::new();
    for w in &trafienia {
        let sciezka = w.sciezka()?;
        if zrodlo.pierwszy_raz(sesja, &format!("n:{sciezka}"))? {
            let tytul = w.tytul()?;
            let n = i128::from(w.wystapienia()?) + i128::from(zrodlo.policz(stan, &sciezka)?);
            let jak = skroc(&w.jak()?, MAX_ZNAKOW_KROKU as isize);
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
    let na_linie = MAX_ZNAKOW_BLOKU as isize / linie.len() as isize;
    let skrocone: Vec<String> = linie.iter().map(|l| skroc(l, na_linie)).collect();
    Ok(format!("{NAGLOWEK}{}", skrocone.join("\n")))
}

// ------------------------------------------------------------------------------------------------ Rust bez Pythona

const LICZNIK_BLEDOW: &str = "bledy-licznik.json";

type Ksiegi = HashMap<String, WpisCache<Vec<Notatka>>>;
type Sesje = VecDeque<(String, HashSet<String>)>;
static KSIEGI: LazyLock<Mutex<Ksiegi>> = LazyLock::new(|| Mutex::new(HashMap::new()));
static SESJE: LazyLock<Mutex<Sesje>> = LazyLock::new(|| Mutex::new(VecDeque::new()));
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

fn teraz_monotoniczny() -> f64 {
    START.elapsed().as_secs_f64()
}

/// Notatka księgi z JSON-a `metody_sk::wpisy_ksiegi` (pola jak w Pythonie; `wzorce` to napisy wzorców).
#[derive(Debug, Clone)]
pub struct Notatka {
    dane: Value,
    sciezka: String,
    tytul: String,
    jak: String,
    wystapienia: i64,
    narzedzia: Vec<String>,
    wzorce: Vec<Wzorzec>,
}

impl Wpis for Notatka {
    type Blad = Blad;

    fn narzedzia(&self) -> Result<Vec<String>, Blad> {
        Ok(self.narzedzia.clone())
    }

    fn pasuje_tekst(&self, tekst: &str) -> Result<bool, Blad> {
        Ok(self.wzorce.iter().any(|w| w.is_match(tekst).unwrap_or(false)))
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

fn notatka_z_json(v: &Value) -> Result<Notatka, Blad> {
    let Value::Object(mapa) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("notatka księgi musi być obiektem, jest {}", typ_pythona(v)),
        ));
    };
    let pole_tekst = |klucz: &str| match mapa.get(klucz) {
        Some(Value::String(s)) => s.clone(),
        Some(Value::Null) | None => String::new(),
        Some(inne) => tekst_pythona(inne),
    };
    let wystapienia = mapa.get("wystapienia").and_then(int_z_json).unwrap_or(0);
    let narzedzia = match mapa.get("narzedzia") {
        Some(Value::Array(lista)) => lista
            .iter()
            .filter_map(|x| match x {
                Value::String(s) => Some(s.clone()),
                _ => None,
            })
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    };
    let wzorce = match mapa.get("wzorce") {
        Some(Value::Array(lista)) => {
            let mut wynik = Vec::with_capacity(lista.len());
            for x in lista {
                let Some(s) = x.as_str() else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("wzorzec notatki musi być tekstem, jest {}", typ_pythona(x)),
                    ));
                };
                // `/…/` w oryginale ma `re.I`; literały są już po `norm_komunikatu` (małe litery).
                let re = wzorzec_z_napisu(s).map_err(|_| {
                    Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "błędne wyrażenie w sygnaturze `{}`",
                            s.chars().take(60).collect::<String>()
                        ),
                    )
                })?;
                wynik.push(re);
            }
            wynik
        }
        Some(Value::Null) | None => Vec::new(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument wzorce musi być listą, jest {}", typ_pythona(inne)),
            ));
        }
    };
    Ok(Notatka {
        dane: v.clone(),
        sciezka: pole_tekst("sciezka"),
        tytul: pole_tekst("tytul"),
        jak: pole_tekst("jak"),
        wystapienia,
        narzedzia,
        wzorce,
    })
}

fn lista_notatek(v: &Value) -> Result<Vec<Notatka>, Blad> {
    let Value::Array(lista) = v else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument lista musi być listą, jest {}", typ_pythona(v)),
        ));
    };
    lista.iter().map(notatka_z_json).collect()
}

fn wpisy_impl(skarbiec: &Path, stan: &Path, hermes: &crate::Hermes<'_>) -> Result<Vec<Notatka>, Blad> {
    let klucz = tekst_sciezki(skarbiec);
    let teraz = teraz_monotoniczny();
    let cache = {
        let ksiegi = KSIEGI.lock().unwrap_or_else(|e| e.into_inner());
        ksiegi.get(&klucz).cloned()
    };
    let policz_stempel = || -> Result<Stempel, Blad> { Ok(stempel(&skarbiec.join(KSIEGA))) };
    let zaladuj = |niepusty: bool| -> Result<Vec<Notatka>, Blad> {
        if !niepusty {
            return Ok(Vec::new());
        }
        let args = serde_json::json!({
            "sk": {
                "root": tekst_sciezki(skarbiec),
                "stan": tekst_sciezki(stan),
            }
        });
        let wynik = crate::metody_sk::wywolaj("wpisy_ksiegi", &args, hermes)?;
        let Value::Array(lista) = wynik else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "wpisy_ksiegi musi zwrócić listę"));
        };
        let mut out = Vec::with_capacity(lista.len());
        for wpis in &lista {
            out.push(notatka_z_json(wpis)?);
        }
        Ok(out)
    };
    let (lista, nowy_cache, zmiana) = wpisy_ze_zmiana(cache, teraz, KONTROLA_S, policz_stempel, zaladuj)?;
    match zmiana {
        ZmianaWpisow::Brak => {}
        ZmianaWpisow::Stempel => {
            let mut ksiegi = KSIEGI.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(existing) = ksiegi.get_mut(&klucz)
                && existing.stempel == nowy_cache.stempel
            {
                existing.spr = teraz;
            }
        }
        ZmianaWpisow::Przeladowano => {
            let mut ksiegi = KSIEGI.lock().unwrap_or_else(|e| e.into_inner());
            ksiegi.insert(klucz, nowy_cache);
        }
    }
    Ok(lista)
}

fn pierwszy_raz_impl(sesja: &str, klucz: &str) -> bool {
    let mut sesje = SESJE.lock().unwrap_or_else(|e| e.into_inner());
    pierwszy_raz(&mut sesje, sesja, klucz)
}

struct BlokadaRust {
    zamek: Option<ZamekPliku>,
}

impl BlokadaPolicz<Blad> for BlokadaRust {
    fn wyjdz(&mut self, _blad: Option<&Blad>) -> Result<bool, Blad> {
        drop(self.zamek.take());
        Ok(false)
    }
}

struct SrodowiskoRust<'a, 'h>
where
    'h: 'a,
{
    hermes: &'a crate::Hermes<'h>,
}

impl<'a, 'h> SrodowiskoPolicz for SrodowiskoRust<'a, 'h>
where
    'h: 'a,
{
    type Blad = Blad;
    type Blokada = BlokadaRust;

    fn licznik_bledow(&mut self, stan: &Path) -> Result<Map<String, Value>, Blad> {
        let args = serde_json::json!({"stan": tekst_sciezki(stan)});
        let wynik = crate::metody_sk::wywolaj("licznik_bledow", &args, self.hermes)?;
        match wynik {
            Value::Object(mapa) => Ok(mapa),
            _ => Err(Blad::komunikat(Rodzaj::ZlyTyp, "licznik_bledow musi zwrócić słownik")),
        }
    }

    fn czas_lokalny(&mut self) -> Result<String, Blad> {
        Ok(chrono::Local::now().format("%Y-%m-%d %H:%M").to_string())
    }

    fn zamien(&mut self, tmp: &Path, plik: &Path) -> Result<(), BladPolicz<Blad>> {
        match zamien_plik(tmp, plik) {
            Ok(()) => Ok(()),
            Err(blad) => {
                let systemowy = matches!(&blad, Blad::System { .. });
                if systemowy {
                    Err(BladPolicz::Oserror(blad.to_string()))
                } else {
                    Err(BladPolicz::Inny(blad))
                }
            }
        }
    }

    fn log_debug(&mut self, tekst: &str) -> Result<(), Blad> {
        (self.hermes)("debug", serde_json::json!([tekst])).map(|_| ())
    }

    fn zajmij(&mut self, plik: &Path, czekaj: f64) -> Result<BlokadaRust, Blad> {
        Ok(BlokadaRust {
            zamek: Some(zamek_pliku(plik, czekaj)?),
        })
    }
}

struct ZrodloRust<'a, 'h>
where
    'h: 'a,
{
    hermes: &'a crate::Hermes<'h>,
}

impl<'a, 'h> ZrodloWpisow for ZrodloRust<'a, 'h>
where
    'h: 'a,
{
    type Blad = Blad;
    type Notatka = Notatka;

    fn wpisy(&mut self, skarbiec: &Path, stan: &Path) -> Result<Vec<Notatka>, Blad> {
        wpisy_impl(skarbiec, stan, self.hermes)
    }

    fn norm_komunikatu(&mut self, tekst: &str) -> Result<String, Blad> {
        Ok(norm_komunikatu(tekst))
    }

    fn pierwszy_raz(&mut self, sesja: &str, klucz: &str) -> Result<bool, Blad> {
        Ok(pierwszy_raz_impl(sesja, klucz))
    }

    fn policz(&mut self, stan: &Path, rel: &str) -> Result<i64, Blad> {
        let plik = stan.join(LICZNIK_BLEDOW);
        let mut srodowisko = SrodowiskoRust { hermes: self.hermes };
        match policz(&mut srodowisko, stan, &plik, rel)? {
            Some(n) => Ok(n),
            None => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "unsupported operand type(s) for +: 'int' and 'NoneType'",
            )),
        }
    }

    fn katalog_jest(&mut self, skarbiec: &Path) -> Result<bool, Blad> {
        Ok(skarbiec.is_dir())
    }
}

fn wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a Value, Blad> {
    obj.get(klucz)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, format!("brak argumentu: {klucz}")))
}

fn tekst_arg<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match wymagany(obj, klucz)? {
        Value::String(s) => Ok(s.as_str()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argument {klucz} musi być tekstem, jest {}", typ_pythona(inne)),
        )),
    }
}

fn sciezka_arg(obj: &Map<String, Value>, klucz: &str) -> Result<PathBuf, Blad> {
    let s = tekst_arg(obj, klucz)?;
    Ok(system::pathlib(Path::new(s).as_os_str()))
}

fn tekst_argumentu(v: &Value) -> Result<String, Blad> {
    match v {
        Value::String(s) => Ok(s.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn stale_odpowiedz(obj: &Map<String, Value>) -> Value {
    let mut m = Map::new();
    m.insert("MAX_TRAFIEN".to_owned(), Value::from(MAX_TRAFIEN as i64));
    m.insert("MAX_ZNAKOW_KROKU".to_owned(), Value::from(MAX_ZNAKOW_KROKU as i64));
    m.insert("MAX_ZNAKOW_BLOKU".to_owned(), Value::from(MAX_ZNAKOW_BLOKU as i64));
    m.insert("MAX_SKAN".to_owned(), Value::from(MAX_SKAN as i64));
    m.insert("KONIEC_SKAN".to_owned(), Value::from(KONIEC_SKAN as i64));
    m.insert("MAX_JSON".to_owned(), Value::from(MAX_JSON as i64));
    m.insert("KONTROLA_S".to_owned(), Value::from(KONTROLA_S));
    m.insert("MAX_SESJI".to_owned(), Value::from(MAX_SESJI as i64));
    m.insert("PLIK_ZAMKA".to_owned(), Value::String(PLIK_ZAMKA.to_owned()));
    let mut czytajace: Vec<&str> = CZYTAJACE.to_vec();
    czytajace.sort_unstable();
    m.insert(
        "CZYTAJACE".to_owned(),
        Value::Array(czytajace.into_iter().map(|s| Value::String(s.to_owned())).collect()),
    );
    m.insert("WLASNE".to_owned(), Value::String(WLASNE.to_owned()));
    m.insert("NAGLOWEK".to_owned(), Value::String(NAGLOWEK.to_owned()));
    if let Some(v) = obj.get("nazwy") {
        let wybrane: Option<HashSet<String>> = match v {
            Value::Array(lista) => Some(lista.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect()),
            Value::String(s) => Some(std::iter::once(s.clone()).collect()),
            _ => None,
        };
        if let Some(wybrane) = wybrane {
            m.retain(|k, _| wybrane.contains(k));
        }
    }
    Value::Object(m)
}

/// Wywołanie funkcji księgi błędów po nazwie operacji (jak w `wiedza/plugin/ksiega_bledow.py`) i obiekcie
/// nazwanych argumentów. `args.lib`, `args.zamek` i `args.zamien` nie są potrzebne: odpowiedniki są w Ruście.
pub fn wywolaj(
    op: &str,
    args: &serde_json::Value,
    hermes: &crate::Hermes<'_>,
) -> Result<serde_json::Value, jarvo_rdzen::blad::Blad> {
    let pusty = Map::new();
    let obj = match args {
        Value::Object(m) => m,
        Value::Null => &pusty,
        v => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argumenty operacji muszą być obiektem, jest {}", typ_pythona(v)),
            ));
        }
    };
    match op {
        "stale" => Ok(stale_odpowiedz(obj)),
        "tekst_wyniku" => {
            let result = tekst_argumentu(wymagany(obj, "result")?)?;
            Ok(Value::String(tekst_wyniku(&result)))
        }
        "wpisy" => {
            let skarbiec = sciezka_arg(obj, "skarbiec")?;
            let stan = sciezka_arg(obj, "stan")?;
            let lista = wpisy_impl(&skarbiec, &stan, hermes)?;
            Ok(Value::Array(lista.into_iter().map(|n| n.dane).collect()))
        }
        "kandydaci" => {
            let lista = lista_notatek(wymagany(obj, "lista")?)?;
            let narzedzie = tekst_pythona(wymagany(obj, "narzedzie")?);
            let blad = prawdziwa(wymagany(obj, "blad")?);
            let wynik = kandydaci(&lista, &narzedzie, blad)?;
            Ok(Value::Array(wynik.into_iter().map(|n| n.dane).collect()))
        }
        "dopasuj" => {
            let lista = lista_notatek(wymagany(obj, "lista")?)?;
            let tekst_val = wymagany(obj, "tekst")?;
            let tekst = match tekst_val {
                Value::String(s) => s.as_str(),
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("expected string or bytes-like object, got '{}'", typ_pythona(inne)),
                    ));
                }
            };
            let wynik = dopasuj(&lista, tekst)?;
            Ok(Value::Array(wynik.into_iter().map(|n| n.dane).collect()))
        }
        "policz" => {
            let stan = sciezka_arg(obj, "stan")?;
            let rel = tekst_arg(obj, "rel")?;
            let plik = stan.join(LICZNIK_BLEDOW);
            let mut srodowisko = SrodowiskoRust { hermes };
            let wynik = policz(&mut srodowisko, &stan, &plik, rel)?;
            Ok(match wynik {
                Some(n) => Value::from(n),
                None => Value::Null,
            })
        }
        "dopisek" => {
            let narzedzie_val = wymagany(obj, "narzedzie")?;
            if !prawdziwa(narzedzie_val) {
                return Ok(Value::String(String::new()));
            }
            let narzedzie = match narzedzie_val {
                Value::String(s) => s.clone(),
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::BrakAtrybutu,
                        format!("'{}' object has no attribute 'startswith'", typ_pythona(inne)),
                    ));
                }
            };
            if narzedzie.starts_with(WLASNE) {
                return Ok(Value::String(String::new()));
            }
            let result_val = wymagany(obj, "result")?;
            let status_val = wymagany(obj, "status")?;
            let blad = matches!(status_val, Value::String(s) if s.as_str() == "error");
            let sesja_val = wymagany(obj, "sesja")?;
            let sesja = if prawdziwa(sesja_val) {
                tekst_pythona(sesja_val)
            } else {
                "bez-sesji".to_owned()
            };
            let skarbiec = sciezka_arg(obj, "skarbiec")?;
            let stan = sciezka_arg(obj, "stan")?;
            let mut zrodlo = ZrodloRust { hermes };
            let wynik = dopisek(
                &mut zrodlo,
                &narzedzie,
                || tekst_argumentu(result_val),
                blad,
                &sesja,
                &skarbiec,
                &stan,
            )?;
            Ok(Value::String(wynik))
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja księgi błędów: {op}"),
        )),
    }
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::fs;
    use std::rc::Rc;

    use serde_json::json;

    use super::*;

    struct Katalog(PathBuf);

    impl Katalog {
        fn nowy() -> Self {
            use std::sync::atomic::{AtomicU32, Ordering};
            static LICZNIK: AtomicU32 = AtomicU32::new(0);
            let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let sciezka = std::env::temp_dir().join(format!("jarvo-wiedza-ksiega-{}-{numer}", std::process::id()));
            std::fs::create_dir_all(&sciezka).expect("katalog testu");
            Katalog(system::realpath(sciezka.as_os_str()).expect("pełna ścieżka katalogu testu"))
        }

        fn sciezka(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Katalog {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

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

    fn dopisek_test(
        zrodlo: &mut ZrodloTest,
        narzedzie: &str,
        wynik: &str,
        status: &str,
        sesja: &str,
        skarbiec: &Path,
    ) -> String {
        dopisek(
            zrodlo,
            narzedzie,
            || Ok::<_, Blad>(wynik.to_owned()),
            status == "error",
            sesja,
            skarbiec,
            skarbiec,
        )
        .unwrap()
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
        let (lista, cache, zmiana) = wpisy_ze_zmiana(None, 10.0, 5.0, policz, zaladuj).unwrap();
        assert_eq!(zmiana, ZmianaWpisow::Przeladowano);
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
        let (lista2, cache2, zmiana2) = wpisy_ze_zmiana(Some(cache.clone()), 14.0, 5.0, policz2, zaladuj2).unwrap();
        assert_eq!(zmiana2, ZmianaWpisow::Brak);
        assert_eq!(lista2, lista);
        assert_eq!(cache2.spr, 10.0);
        let policz3 = || Ok::<_, Blad>(stempel(&katalog));
        let zaladuj3 = |_niepusty: bool| -> Result<Vec<String>, Blad> {
            panic!("ten sam stempel");
        };
        let (_, cache3, zmiana3) = wpisy_ze_zmiana(Some(cache.clone()), 11.0, 0.0, policz3, zaladuj3).unwrap();
        assert_eq!(zmiana3, ZmianaWpisow::Stempel);
        assert_eq!(cache3.spr, 11.0);
        fs::write(katalog.join("b.md"), b"y").unwrap();
        let policz4 = || Ok::<_, Blad>(stempel(&katalog));
        let zaladuj4 = |niepusty: bool| -> Result<Vec<String>, Blad> {
            assert!(niepusty);
            Ok(vec!["nowa".to_owned()])
        };
        let (lista4, _, zmiana4) = wpisy_ze_zmiana(Some(cache3), 12.0, 0.0, policz4, zaladuj4).unwrap();
        assert_eq!(zmiana4, ZmianaWpisow::Przeladowano);
        assert_eq!(lista4, vec!["nowa".to_owned()]);
    }

    #[test]
    fn wpisy_pusty_katalog_i_blad_zaladowania() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("pusty");
        fs::create_dir_all(&katalog).unwrap();
        let policz = || Ok::<_, Blad>(stempel(&katalog));
        let (lista, cache, zmiana) = wpisy_ze_zmiana(None, 1.0, 5.0, policz, |niepusty| {
            assert!(!niepusty);
            Ok::<_, Blad>(Vec::<String>::new())
        })
        .unwrap();
        assert_eq!(zmiana, ZmianaWpisow::Przeladowano);
        assert!(lista.is_empty());
        assert!(cache.stempel.is_empty());
        let policz2 = || Ok::<_, Blad>(stempel(&katalog));
        let blad = wpisy_ze_zmiana(None, 1.0, 5.0, policz2, |_| {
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
        let tmp_test = stan.join("tmp-test");
        fs::write(&tmp_test, "x").unwrap();
        let blad_os = fs::rename(&tmp_test, &brak).unwrap_err();
        let _ = fs::remove_file(&tmp_test);
        let opis_os = system::opis_bledu(blad_os.raw_os_error().unwrap_or(0));
        assert!(srodowisko2.logi[0].contains(&opis_os));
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
        let d = dopisek_test(&mut zrodlo, "komputer", &wynik, "ok", "s1", &skarbiec);
        assert!(d.starts_with("\n\n[księga błędów] To już było: Cloudflare nie przepuszcza Komputera"));
        assert!(d.contains("jak poprawnie: krok dla cloudflare"));
        assert!(d.contains("(wystąpień: 2)"));
        assert!(d.contains("wiedza_czytaj(\"bledy/cloudflare nie przepuszcza komputera, krok na telefonie floty\")"));
        assert_eq!(zrodlo.wywolania_policz, 1);
        let d2 = dopisek_test(&mut zrodlo, "komputer", &wynik, "ok", "s1", &skarbiec);
        assert!(d2.contains("masz wyżej w tej rozmowie"));
        assert!(!d2.contains("jak poprawnie:"));
        assert_eq!(zrodlo.wywolania_policz, 1);
        let d3 = dopisek_test(
            &mut zrodlo,
            "mcp__phone__act",
            "We couldn’t verify you’re human",
            "ok",
            "s2",
            &skarbiec,
        );
        assert!(d3.contains("(wystąpień: 3)"));
        assert_eq!(zrodlo.wywolania_policz, 2);
    }

    #[test]
    fn dopisek_sukces_bez_dopisku_a_czytanie_tresci_nie_przypomina() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile(), google(), ekran()]);
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "komputer",
                r#"{"status": "ok", "url": "https://example.com"}"#,
                "ok",
                "s1",
                &skarbiec
            ),
            ""
        );
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "web_search",
                "Wyniki: 3 strony o kawie",
                "ok",
                "s1",
                &skarbiec
            ),
            ""
        );
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "read_file",
                "notatka: We couldn't verify you're human",
                "ok",
                "s1",
                &skarbiec
            ),
            ""
        );
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "wiedza_czytaj",
                "We couldn't verify you're human",
                "error",
                "s1",
                &skarbiec
            ),
            ""
        );
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "browser_exec",
                r#"{"odmowa": "zajete"}"#,
                "ok",
                "s1",
                &skarbiec
            ),
            ""
        );
        let d = dopisek_test(
            &mut zrodlo,
            "komputer",
            r#"{"odmowa": "zajete", "powod": "ekran ma karta t_1"}"#,
            "ok",
            "s1",
            &skarbiec,
        );
        assert!(d.contains("Ekran Komputera zajęty przez inną kartę"));
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "komputer",
                "Wszystkie miejsca zajęte",
                "ok",
                "s3",
                &skarbiec
            ),
            ""
        );
    }

    #[test]
    fn dopisek_blad_bez_notatki_prosi_o_zapis_raz() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(Vec::new());
        let d = dopisek_test(
            &mut zrodlo,
            "terminal",
            r#"{"error": "ModuleNotFoundError: No module named foo"}"#,
            "error",
            "s1",
            &skarbiec,
        );
        assert!(d.starts_with("\n\n[księga błędów] Tego błędu nie ma w księdze błędów"));
        assert!(d.contains("wiedza_zapisz z typ=blad"));
        assert_eq!(
            dopisek_test(
                &mut zrodlo,
                "terminal",
                r#"{"error": "inny błąd"}"#,
                "error",
                "s1",
                &skarbiec
            ),
            ""
        );
        assert!(
            dopisek_test(&mut zrodlo, "terminal", r#"{"error": "x"}"#, "error", "s9", &skarbiec)
                .contains("Tego błędu nie ma")
        );
        assert_eq!(
            dopisek_test(&mut zrodlo, "terminal", r#"{"output": "ok"}"#, "ok", "s10", &skarbiec),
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
        let d = dopisek_test(&mut zrodlo, "browser_exec", &dlugi, "error", "s1", &skarbiec);
        assert_eq!(d.matches("To już było:").count(), MAX_TRAFIEN);
        assert!(d.chars().count() <= MAX_ZNAKOW_BLOKU + NAGLOWEK.chars().count() + MAX_TRAFIEN);
    }

    #[test]
    fn dopisek_pusty_narzedzie_wiedza_i_brak_katalogu() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile()]);
        assert_eq!(dopisek_test(&mut zrodlo, "", "x", "error", "s1", &skarbiec), "");
        assert_eq!(
            dopisek_test(&mut zrodlo, "wiedza_czytaj", "x", "error", "s1", &skarbiec),
            ""
        );
        let brak = t.sciezka().join("nie-ma");
        assert_eq!(dopisek_test(&mut zrodlo, "komputer", "x", "error", "s1", &brak), "");
    }

    #[test]
    fn dopisek_nie_czyta_wyniku_przy_pustym_narzedziu() {
        let t = Katalog::nowy();
        let skarbiec = t.sciezka().join("skarbiec");
        fs::create_dir_all(&skarbiec).unwrap();
        let mut zrodlo = ZrodloTest::nowy(vec![turnstile()]);
        let wynik = dopisek(
            &mut zrodlo,
            "",
            || -> Result<String, Blad> { panic!("wynik nie powinien byc czytany") },
            false,
            "s1",
            &skarbiec,
            &skarbiec,
        )
        .unwrap();
        assert_eq!(wynik, "");
    }

    #[test]
    fn tekst_wyniku_pythonowski_json() {
        let wynik = r#"{"error": "Ta przegl\u0105darka", "n": NaN, "x": -Infinity, "y": 1e400, "z": "\ud83d"}"#;
        let tekst = tekst_wyniku(wynik);
        assert!(tekst.starts_with("Ta przeglądarka\n"));
        assert_eq!(tekst.chars().count(), "Ta przeglądarka".chars().count() + 1 + 1);
        assert_eq!(tekst_wyniku(r#"{"a": "x", "b": ["y"]}"#), "x\ny");
        assert_eq!(tekst_wyniku(r#"{"a": 1, "a": "ostatnia"}"#), "ostatnia");
        assert_eq!(tekst_wyniku(r#"{"a": "x", "b": }"#), r#"{"a": "x", "b": }"#);
    }

    fn hermes_pusty(_nazwa: &str, _args: Value) -> Result<Value, Blad> {
        Ok(Value::Null)
    }

    #[test]
    fn wywolaj_stale_tekst_wyniku_i_dopasuj() {
        let hermes: &crate::Hermes<'_> = &hermes_pusty;
        let stale = wywolaj("stale", &json!({}), hermes).unwrap();
        assert_eq!(stale["MAX_TRAFIEN"].as_i64(), Some(2));
        assert_eq!(stale["MAX_ZNAKOW_BLOKU"].as_i64(), Some(1000));
        assert_eq!(stale["KONTROLA_S"].as_f64(), Some(5.0));
        assert!(
            stale["CZYTAJACE"]
                .as_array()
                .unwrap()
                .iter()
                .any(|v| v.as_str() == Some("read_file"))
        );
        let tekst = wywolaj("tekst_wyniku", &json!({"result": "{\"a\": \"x\"}"}), hermes).unwrap();
        assert_eq!(tekst.as_str(), Some("x"));
        let lista = json!([
            {"sciezka": "bledy/a", "tytul": "A", "jak": "krok", "wystapienia": 1,
             "narzedzia": [], "wzorce": ["weryfikacja_czlowieka"]},
            {"sciezka": "bledy/b", "tytul": "B", "jak": "krok", "wystapienia": 1,
             "narzedzia": ["komputer"], "wzorce": ["zajete"]}
        ]);
        let kandydaci = wywolaj(
            "kandydaci",
            &json!({"lista": lista.clone(), "narzedzie": "read_file", "blad": false}),
            hermes,
        )
        .unwrap();
        assert_eq!(kandydaci.as_array().unwrap().len(), 0);
        let dopasuj = wywolaj(
            "dopasuj",
            &json!({"lista": lista, "tekst": "weryfikacja_czlowieka"}),
            hermes,
        )
        .unwrap();
        assert_eq!(dopasuj.as_array().unwrap().len(), 1);
        assert_eq!(dopasuj[0]["sciezka"].as_str(), Some("bledy/a"));
    }

    #[test]
    fn dopasuj_sygnature_z_wykluczeniem_cytatu() {
        let hermes: &crate::Hermes<'_> = &hermes_pusty;
        let wzor = jarvo_skarbiec::lint::wzorzec_sygnatury(
            r#"/(decyzj\w* właściciela|właściciel zdecydował|zgod\w* właściciela)(?![^"]{0,60}")/"#,
        )
        .unwrap();
        let lista = json!([{
            "sciezka": "bledy/decyzja właściciela tylko z jego cytatem",
            "tytul": "Decyzja właściciela tylko z jego cytatem",
            "jak": "krok",
            "wystapienia": 1,
            "narzedzia": [],
            "wzorce": [wzor.as_str()],
        }]);
        let pozytywny = norm_komunikatu("Decyzja właściciela z 23:15");
        let trafienie = wywolaj("dopasuj", &json!({"lista": lista.clone(), "tekst": pozytywny}), hermes).unwrap();
        assert_eq!(trafienie.as_array().unwrap().len(), 1);
        let wykluczony = norm_komunikatu("Decyzja właściciela: „tak” 23:15");
        let brak = wywolaj("dopasuj", &json!({"lista": lista, "tekst": wykluczony}), hermes).unwrap();
        assert!(brak.as_array().unwrap().is_empty());
    }
}
