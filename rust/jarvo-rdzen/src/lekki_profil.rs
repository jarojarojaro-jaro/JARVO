//! Lekki profil Jarva (`profiles/jarvo-lekki`) dla małych modeli lokalnych (odpowiedź w sekundach).
//!
//! Jedna brama Hermesa (`gateway.multiplex_profiles: true`) obsługuje każdy profil w `<dane>/profiles/<nazwa>` pod
//! prefiksem `/p/<nazwa>/…` (w tym `jarvo-lekki`), o ile ma `config.yaml` i własny `API_SERVER_KEY` w `.env`.
//! Profil lekki nie jest agentem floty (nie ma go w `fleet.yaml` ani na tablicy zadań):
//! - krótki `SOUL.md` (ok. 120 tokenów);
//! - zero zestawów narzędzi (`platform_toolsets.api_server: []`);
//! - wyłączona pamięć, profil użytkownika, sonda środowiska, protokół bota i wytyczne narzędziowe;
//! - brak `memory.provider`; z wtyczek tylko `jarvo-styl` (dowiązana w `plugins/`): styl odpowiedzi (bez myślników),
//!   bez pamięci, przypomnień i zgód;
//! - `terminal.cwd` w katalogu profilu (brak `AGENTS.md`);
//! - `providers.local-ai.extra_body` ogranicza długość odpowiedzi (`max_tokens: 1024`) i wyłącza myślenie
//!   (`chat_template_kwargs.enable_thinking: false`, `reasoning_budget: 0`), obok `agent.reasoning_effort: none`.
//!
//! Sąsiad z umowy (`jarvo.local_ai`) nie jest jeszcze w rdzeniu: wiązanie Pythona woła jego prawdziwy moduł przez
//! interfejs zwrotny `Sasiad`. Pliki, token i `os` też idą przez ten interfejs, żeby monkeypatch w testach działał.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::przenosne::nowe_linie;
use crate::sciezki::Uklad;
use crate::system;

/// Nazwa profilu lekkiego.
pub const PROFIL: &str = "jarvo-lekki";
/// Wtyczka stylu odpowiedzi (bez myślników), jedyna ładowana w profilu lekkim.
pub const WTYCZKA_STYLU: &str = "jarvo-styl";
/// Hermes daje wtyczce 10 s na import i register(), a spóźnioną pomija do restartu bramy; 120 s mieści start pod
/// obciążeniem.
pub const CZAS_LADOWANIA_WTYCZKI_S: i64 = 120;
/// Limit długości odpowiedzi małego modelu.
pub const MAKS_TOKENOW_ODPOWIEDZI: i64 = 1024;

/// Krótka instrukcja profilu lekkiego (SOUL.md).
pub const SOUL: &str = "\
# Jarvo (tryb lekki)

Jesteś Jarvo, osobistym asystentem właściciela w aplikacji Jarvo.
Odpowiadasz po polsku (albo w języku wiadomości właściciela), krótko, rzeczowo i naturalnie.
Działasz w trybie lekkim na lokalnym modelu: odpowiadasz bezpośrednio na pytania, pomagasz myśleć,
redagować i planować, bez uruchamiania narzędzi i bez delegowania zadań do innych agentów floty.
Gdy właściciel prosi o pracę floty, operacje na plikach, terminalu, ekranie lub w internecie,
napisz wprost jednym zdaniem, że wymaga to przełączenia na tryb pełny (`/tryb pelny`) albo modelu w chmurze.
";

/// Podpowiedź platformy `api_server` (Markdown działa).
pub const WSKAZOWKA_PLATFORMY: &str = "Rozmawiasz z właścicielem w aplikacji Jarvo (Markdown działa).";

/// Wzór linii z własnym `API_SERVER_KEY` (co najmniej 16 znaków wartości).
pub const WZOR_KLUCZA_API: &str = r"^API_SERVER_KEY=.{16,}";
/// Wzór linii z kluczem serwera lokalnego w `.env`.
pub const WZOR_KLUCZA_LOKALNEGO: &str = r"^LOCAL_AI_API_KEY=(.+)$";
/// Wzór klucza YAML, którego nie trzeba cytować.
pub const WZOR_PROSTEGO_KLUCZA: &str = r"^[A-Za-z0-9_.-]+$";

/// Błąd wartości w wiązaniu: błąd rdzenia albo wyjątek Pythona. `czy_oserror` odpowiada `except OSError`.
pub trait BladWartosci: From<Blad> {
    /// Czy to wyjątek `OSError` (w Pythonie `OSError` i jego podklasy).
    fn czy_oserror(&self) -> bool;
}

impl BladWartosci for Blad {
    fn czy_oserror(&self) -> bool {
        match self {
            Blad::System { .. } => true,
            Blad::Komunikat { rodzaj, .. } => matches!(
                rodzaj,
                Rodzaj::System | Rodzaj::BrakPliku | Rodzaj::PlikIstnieje | Rodzaj::Zajety
            ),
            _ => false,
        }
    }
}

/// Napis Pythona jako kod punkty Unicode; dopuszcza samotne surogaty, których nie ma `String` w Ruście.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Napis(Vec<u32>);

impl Napis {
    /// Pusty napis.
    pub fn pusty() -> Self {
        Napis(Vec::new())
    }

    /// Napis z `&str`.
    pub fn ze(s: &str) -> Self {
        Napis(s.chars().map(u32::from).collect())
    }

    /// Napis z kodów Unicode (także surogatów).
    pub fn z_kodow(kody: impl IntoIterator<Item = u32>) -> Self {
        Napis(kody.into_iter().collect())
    }

    /// Napis z kodowania WTF-8 (UTF-8 z surogatami, jak `utf-8` z `surrogatepass` w Pythonie).
    pub fn z_wtf8(bajty: &[u8]) -> Option<Self> {
        let mut kody = Vec::with_capacity(bajty.len());
        let mut i = 0;
        while i < bajty.len() {
            let b0 = bajty[i];
            let (kod, dlugosc) = if b0 < 0x80 {
                (u32::from(b0), 1)
            } else if (0xC2..=0xDF).contains(&b0) {
                if i + 1 >= bajty.len() || bajty[i + 1] & 0xC0 != 0x80 {
                    return None;
                }
                (((u32::from(b0) & 0x1F) << 6) | (u32::from(bajty[i + 1]) & 0x3F), 2)
            } else if (0xE0..=0xEF).contains(&b0) {
                if i + 2 >= bajty.len() || bajty[i + 1] & 0xC0 != 0x80 || bajty[i + 2] & 0xC0 != 0x80 {
                    return None;
                }
                let kod = ((u32::from(b0) & 0x0F) << 12)
                    | ((u32::from(bajty[i + 1]) & 0x3F) << 6)
                    | (u32::from(bajty[i + 2]) & 0x3F);
                if kod < 0x800 {
                    return None;
                }
                (kod, 3)
            } else if (0xF0..=0xF4).contains(&b0) {
                if i + 3 >= bajty.len()
                    || bajty[i + 1] & 0xC0 != 0x80
                    || bajty[i + 2] & 0xC0 != 0x80
                    || bajty[i + 3] & 0xC0 != 0x80
                {
                    return None;
                }
                let kod = ((u32::from(b0) & 0x07) << 18)
                    | ((u32::from(bajty[i + 1]) & 0x3F) << 12)
                    | ((u32::from(bajty[i + 2]) & 0x3F) << 6)
                    | (u32::from(bajty[i + 3]) & 0x3F);
                if !(0x10000..=0x10FFFF).contains(&kod) {
                    return None;
                }
                (kod, 4)
            } else {
                return None;
            };
            kody.push(kod);
            i += dlugosc;
        }
        Some(Napis(kody))
    }

    /// Kodowanie WTF-8; kody spoza zakresu Unicode zamienia na U+FFFD.
    pub fn wtf8(&self) -> Vec<u8> {
        let mut wynik = Vec::with_capacity(self.0.len());
        for &kod in &self.0 {
            let kod = if kod <= 0x10FFFF { kod } else { 0xFFFD };
            if kod < 0x80 {
                wynik.push(kod as u8);
            } else if kod < 0x800 {
                wynik.push(0xC0 | (kod >> 6) as u8);
                wynik.push(0x80 | (kod & 0x3F) as u8);
            } else if kod < 0x10000 {
                wynik.push(0xE0 | (kod >> 12) as u8);
                wynik.push(0x80 | ((kod >> 6) & 0x3F) as u8);
                wynik.push(0x80 | (kod & 0x3F) as u8);
            } else {
                wynik.push(0xF0 | (kod >> 18) as u8);
                wynik.push(0x80 | ((kod >> 12) & 0x3F) as u8);
                wynik.push(0x80 | ((kod >> 6) & 0x3F) as u8);
                wynik.push(0x80 | (kod & 0x3F) as u8);
            }
        }
        wynik
    }

    /// Kody Unicode napisu.
    pub fn kody(&self) -> &[u32] {
        &self.0
    }

    /// Liczba znaków Pythona.
    pub fn dlugosc(&self) -> usize {
        self.0.len()
    }

    /// Czy napis jest pusty.
    pub fn jest_pusty(&self) -> bool {
        self.0.is_empty()
    }

    /// Dopisuje kod Unicode.
    pub fn dopisz_kod(&mut self, kod: u32) {
        self.0.push(kod);
    }

    /// Dopisuje `&str`.
    pub fn dopisz_str(&mut self, s: &str) {
        self.0.extend(s.chars().map(u32::from));
    }

    /// Dopisuje inny napis.
    pub fn dopisz(&mut self, inny: &Napis) {
        self.0.extend_from_slice(&inny.0);
    }

    /// `str(v)` dla napisu z samotnymi surogatami zamienionymi na U+FFFD (tylko do testów i komunikatów).
    pub fn do_stringa(&self) -> String {
        self.0
            .iter()
            .map(|&k| char::from_u32(k).unwrap_or('\u{FFFD}'))
            .collect()
    }

    /// Czy napis zaczyna się od `prefiks`.
    pub fn zaczyna_sie(&self, prefiks: &str) -> bool {
        let p: Vec<u32> = prefiks.chars().map(u32::from).collect();
        self.0.starts_with(&p)
    }

    /// Czy napis kończy się na `sufiks`.
    pub fn konczy_sie(&self, sufiks: &str) -> bool {
        let s: Vec<u32> = sufiks.chars().map(u32::from).collect();
        self.0.ends_with(&s)
    }

    /// Czy napis zawiera `fragment`.
    pub fn zawiera(&self, fragment: &str) -> bool {
        let f: Vec<u32> = fragment.chars().map(u32::from).collect();
        if f.is_empty() {
            return true;
        }
        self.0.windows(f.len()).any(|okno| okno == f.as_slice())
    }
}

impl From<&str> for Napis {
    fn from(s: &str) -> Self {
        Napis::ze(s)
    }
}

impl From<String> for Napis {
    fn from(s: String) -> Self {
        Napis::ze(&s)
    }
}

impl PartialEq<str> for Napis {
    fn eq(&self, other: &str) -> bool {
        self.0.iter().copied().eq(other.chars().map(u32::from))
    }
}

impl PartialEq<&str> for Napis {
    fn eq(&self, other: &&str) -> bool {
        self == *other
    }
}

impl PartialEq<String> for Napis {
    fn eq(&self, other: &String) -> bool {
        self == other.as_str()
    }
}

/// Treść zapisu: napis Pythona (także z surogatami) albo bajty z protokołu bufora.
#[derive(Debug, Clone, PartialEq)]
pub enum Tresc {
    /// Napis.
    Napis(Napis),
    /// Bajty.
    Bajty(Vec<u8>),
}

impl Tresc {
    /// Treść z `&str`.
    pub fn ze_str(s: &str) -> Self {
        Tresc::Napis(Napis::ze(s))
    }
}

/// Wartość YAML w kolejności kluczy Pythona; `Liczba` trzyma już `str(v)` z Pythona (int i float).
/// `opis` to dokładny `str(v)` kontenera z Pythona (dla `_yaml_skalar`), a `prawda` to `bool(v)`.
#[derive(Debug, Clone, PartialEq)]
pub enum WartoscYaml {
    /// `None`.
    Null,
    /// `True` albo `False`.
    Logiczna(bool),
    /// `str(int)` albo `str(float)`, bez cudzysłowów.
    Liczba(Napis),
    /// `str(v)` dla napisu albo innego obiektu, w YAML cytowany przez `json.dumps`.
    Tekst(Napis),
    /// Lista Pythona.
    Lista {
        /// Elementy w kolejności.
        elementy: Vec<WartoscYaml>,
        /// `bool(lista)`.
        prawda: bool,
        /// `str(lista)` z Pythona, gdy jest potrzebne.
        opis: Option<Napis>,
    },
    /// Słownik Pythona z kluczami `str(k)` w kolejności wejścia.
    Slownik {
        /// Pary klucz i wartość.
        pary: Vec<(Napis, WartoscYaml)>,
        /// `bool(slownik)`.
        prawda: bool,
        /// `str(slownik)` z Pythona, gdy jest potrzebne.
        opis: Option<Napis>,
    },
}

/// Dynamiczna wartość konfiguracji: `serde_json::Value` w testach rdzenia albo obiekt Pythona w wiązaniu.
pub trait Wartosc: Sized + Clone {
    /// Błąd operacji na wartości.
    type Blad: BladWartosci;

    /// `bool(x)`.
    fn prawdziwa(&self) -> Result<bool, Self::Blad>;
    /// `isinstance(x, dict)`.
    fn jest_slownikiem(&self) -> Result<bool, Self::Blad>;
    /// `x.get(klucz)`; `None`, gdy klucza nie ma albo wartość to `None`.
    fn pobierz(&self, klucz: &str) -> Result<Option<Self>, Self::Blad>;
    /// `x[klucz] = wartosc`.
    fn ustaw(&mut self, klucz: &str, wartosc: Self) -> Result<(), Self::Blad>;
    /// `x[klucz] = wartosc` dla dowolnego klucza Pythona.
    fn ustaw_klucz(&mut self, klucz: Self, wartosc: Self) -> Result<(), Self::Blad>;
    /// `dict(x)`.
    fn skopiuj_slownik(&self) -> Result<Self, Self::Blad>;
    /// Wartość jako drzewo YAML (z `str(k)` kluczy).
    fn yaml(&self) -> Result<WartoscYaml, Self::Blad>;
    /// `None`.
    fn null() -> Result<Self, Self::Blad>;
    /// `bool`.
    fn logiczna(v: bool) -> Result<Self, Self::Blad>;
    /// `int`.
    fn calkowita(v: i64) -> Result<Self, Self::Blad>;
    /// `str`.
    fn napis(v: &str) -> Result<Self, Self::Blad>;
    /// `list`.
    fn lista(v: Vec<Self>) -> Result<Self, Self::Blad>;
    /// pusty `dict`.
    fn slownik() -> Result<Self, Self::Blad>;
}

/// Prawda Pythona dla wartości z JSON.
fn prawdziwa_value(v: &Value) -> bool {
    match v {
        Value::Null => false,
        Value::Bool(b) => *b,
        Value::Number(n) => n.as_f64() != Some(0.0),
        Value::String(s) => !s.is_empty(),
        Value::Array(a) => !a.is_empty(),
        Value::Object(o) => !o.is_empty(),
    }
}

fn yaml_value(v: &Value) -> WartoscYaml {
    match v {
        Value::Null => WartoscYaml::Null,
        Value::Bool(b) => WartoscYaml::Logiczna(*b),
        Value::Number(_) => WartoscYaml::Liczba(Napis::ze(&crate::manifest::tekst_pythona(v))),
        Value::String(s) => WartoscYaml::Tekst(Napis::ze(s)),
        Value::Array(lista) => {
            let prawda = !lista.is_empty();
            let elementy = lista.iter().map(yaml_value).collect();
            WartoscYaml::Lista {
                elementy,
                prawda,
                opis: None,
            }
        }
        Value::Object(mapa) => {
            let prawda = !mapa.is_empty();
            let pary = mapa.iter().map(|(k, v)| (Napis::ze(k), yaml_value(v))).collect();
            WartoscYaml::Slownik {
                pary,
                prawda,
                opis: None,
            }
        }
    }
}

impl Wartosc for Value {
    type Blad = Blad;

    fn prawdziwa(&self) -> Result<bool, Blad> {
        Ok(prawdziwa_value(self))
    }

    fn jest_slownikiem(&self) -> Result<bool, Blad> {
        Ok(matches!(self, Value::Object(_)))
    }

    fn pobierz(&self, klucz: &str) -> Result<Option<Value>, Blad> {
        match self {
            Value::Object(mapa) => Ok(mapa.get(klucz).filter(|v| !v.is_null()).cloned()),
            inne => Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", crate::manifest::typ_pythona(inne)),
            )),
        }
    }

    fn ustaw(&mut self, klucz: &str, wartosc: Self) -> Result<(), Blad> {
        match self {
            Value::Object(mapa) => {
                mapa.insert(klucz.to_owned(), wartosc);
                Ok(())
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "'{}' object does not support item assignment",
                    crate::manifest::typ_pythona(inne)
                ),
            )),
        }
    }

    fn ustaw_klucz(&mut self, klucz: Self, wartosc: Self) -> Result<(), Blad> {
        let klucz = match klucz {
            Value::String(s) => s,
            inne => crate::manifest::tekst_pythona(&inne),
        };
        match self {
            Value::Object(mapa) => {
                mapa.insert(klucz, wartosc);
                Ok(())
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!(
                    "'{}' object does not support item assignment",
                    crate::manifest::typ_pythona(inne)
                ),
            )),
        }
    }

    fn skopiuj_slownik(&self) -> Result<Self, Blad> {
        match self {
            Value::Object(_) => Ok(self.clone()),
            Value::Array(elementy) => {
                let mut mapa = Map::new();
                for element in elementy {
                    match element {
                        Value::Array(para) if para.len() == 2 => {
                            let klucz = match &para[0] {
                                Value::String(s) => s.clone(),
                                inne => crate::manifest::tekst_pythona(inne),
                            };
                            mapa.insert(klucz, para[1].clone());
                        }
                        _ => {
                            return Err(Blad::komunikat(
                                Rodzaj::ZlyTyp,
                                "cannot convert dictionary update sequence element to a sequence",
                            ));
                        }
                    }
                }
                Ok(Value::Object(mapa))
            }
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", crate::manifest::typ_pythona(inne)),
            )),
        }
    }

    fn yaml(&self) -> Result<WartoscYaml, Blad> {
        Ok(yaml_value(self))
    }

    fn null() -> Result<Self, Blad> {
        Ok(Value::Null)
    }

    fn logiczna(v: bool) -> Result<Self, Blad> {
        Ok(Value::Bool(v))
    }

    fn calkowita(v: i64) -> Result<Self, Blad> {
        Ok(Value::Number(v.into()))
    }

    fn napis(v: &str) -> Result<Self, Blad> {
        Ok(Value::String(v.to_owned()))
    }

    fn lista(v: Vec<Self>) -> Result<Self, Blad> {
        Ok(Value::Array(v))
    }

    fn slownik() -> Result<Self, Blad> {
        Ok(Value::Object(Map::new()))
    }
}

/// Operacje spoza rdzenia: `jarvo.local_ai`, `jarvo.przenosne`, `secrets.token_hex`, `os.name` i `os.chmod`.
/// Wiązanie Pythona woła prawdziwe moduły (z monkeypatchem), testy rdzenia podstawiają własną atrapę.
pub trait Sasiad<W: Wartosc> {
    /// `secrets.token_hex(n)`.
    fn token_hex(&mut self, n: usize) -> Result<String, W::Blad>;
    /// `os.name`.
    fn nazwa_os(&mut self) -> Result<String, W::Blad>;
    /// `os.chmod(plik, tryb)`.
    fn chmod(&mut self, plik: &Path, tryb: i64) -> Result<(), W::Blad>;
    /// `przenosne.zapisz_atomowo(plik, tresc)`.
    fn zapisz_atomowo(&mut self, plik: &Path, tresc: &Tresc) -> Result<(), W::Blad>;
    /// `przenosne.chron(plik, katalog=...)`.
    fn chron(&mut self, plik: &Path, katalog: Option<bool>) -> Result<(), W::Blad>;
    /// `przenosne.ustaw_dowiazanie(link, cel)`.
    fn ustaw_dowiazanie(&mut self, link: &Path, cel: &Path) -> Result<bool, W::Blad>;
    /// `przenosne.jest_dowiazaniem(p)`.
    fn jest_dowiazaniem(&mut self, p: &Path) -> Result<bool, W::Blad>;
    /// `przenosne._usun_dowiazanie(p)`.
    fn usun_dowiazanie(&mut self, p: &Path) -> Result<(), W::Blad>;
    /// `local_ai.NAZWA`.
    fn nazwa_local_ai(&mut self) -> Result<W, W::Blad>;
    /// `local_ai.ADRES`.
    fn adres_local_ai(&mut self) -> Result<W, W::Blad>;
    /// `local_ai.KLUCZ`.
    fn klucz_local_ai(&mut self) -> Result<W, W::Blad>;
    /// `local_ai.ustawienie(u)`.
    fn ustawienie_local_ai(&mut self, u: &Uklad) -> Result<W, W::Blad>;
    /// `local_ai.model_zapasowy(u, d, lista)`.
    fn model_zapasowy_local_ai(&mut self, u: &Uklad, d: &W, lista: Option<&W>) -> Result<W, W::Blad>;
    /// `local_ai.wpis(d, lista)`.
    fn wpis_local_ai(&mut self, d: &W, lista: Option<&W>) -> Result<W, W::Blad>;
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    system::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik = wynik.join(element);
    }
    system::pathlib(wynik.as_os_str())
}

fn rodzic(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => p.to_path_buf(),
    }
}

/// `Path(p).mkdir(parents=True, exist_ok=True)` z tą samą ścieżką błędu co pathlib: gdy brakuje rodzica
/// (`FileNotFoundError`), tworzy najpierw rodzica; pozostałe błędy (np. katalog pośredni jest plikiem) zgłasza
/// z bieżącą ścieżką, a istniejący katalog zostawia bez błędu.
fn utworz_katalogi(p: &Path) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let r = rodzic(p);
            if r == p {
                return Err(Blad::systemu(e, p));
            }
            utworz_katalogi(&r)?;
            match fs::create_dir(p) {
                Ok(()) => Ok(()),
                Err(e2) => {
                    if jest_katalogiem(p) {
                        Ok(())
                    } else {
                        Err(Blad::systemu(e2, p))
                    }
                }
            }
        }
        Err(e) => {
            if jest_katalogiem(p) {
                Ok(())
            } else {
                Err(Blad::systemu(e, p))
            }
        }
    }
}

fn jest_plikiem(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_file())
}

fn jest_katalogiem(p: &Path) -> bool {
    fs::metadata(p).is_ok_and(|m| m.is_dir())
}

fn czytaj_tekst_jesli_plik(p: &Path) -> Result<Option<String>, Blad> {
    if !jest_plikiem(p) {
        return Ok(None);
    }
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    Ok(Some(nowe_linie(tekst).into_owned()))
}

fn czytaj_katalog(p: &Path) -> Result<Vec<PathBuf>, Blad> {
    let wpisy = fs::read_dir(p).map_err(|e| Blad::systemu(e, p))?;
    let mut wynik = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, p))?;
        wynik.push(system::pathlib(wpis.path().as_os_str()));
    }
    Ok(wynik)
}

fn tekst_sciezki(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn as_posix(p: &Path) -> String {
    #[cfg(windows)]
    {
        p.to_string_lossy().replace('\\', "/")
    }
    #[cfg(not(windows))]
    {
        p.to_string_lossy().into_owned()
    }
}

fn slownik_z<W: Wartosc>(pary: Vec<(&str, W)>) -> Result<W, W::Blad> {
    let mut slownik = W::slownik()?;
    for (klucz, wartosc) in pary {
        slownik.ustaw(klucz, wartosc)?;
    }
    Ok(slownik)
}

/// `json.dumps(s, ensure_ascii=False)` dla napisu Pythona.
fn json_napis(s: &Napis) -> Napis {
    let mut wynik = Napis::pusty();
    wynik.dopisz_kod(u32::from('"'));
    for &kod in s.kody() {
        match kod {
            0x22 => wynik.dopisz_str("\\\""),
            0x5C => wynik.dopisz_str("\\\\"),
            0x08 => wynik.dopisz_str("\\b"),
            0x0C => wynik.dopisz_str("\\f"),
            0x0A => wynik.dopisz_str("\\n"),
            0x0D => wynik.dopisz_str("\\r"),
            0x09 => wynik.dopisz_str("\\t"),
            k if k < 0x20 => wynik.dopisz_str(&format!("\\u{k:04x}")),
            k => wynik.dopisz_kod(k),
        }
    }
    wynik.dopisz_kod(u32::from('"'));
    wynik
}

/// `repr(napis)` z Pythona; surogaty zapisuje jako `\uXXXX`.
fn repr_napis(s: &Napis) -> Napis {
    let ma_apostrof = s.kody().contains(&0x27);
    let ma_cudzyslow = s.kody().contains(&0x22);
    let cudzyslow = if ma_apostrof && !ma_cudzyslow { '"' } else { '\'' };
    let mut wynik = Napis::pusty();
    wynik.dopisz_kod(u32::from(cudzyslow));
    for &kod in s.kody() {
        match kod {
            0x5C => wynik.dopisz_str("\\\\"),
            0x0A => wynik.dopisz_str("\\n"),
            0x0D => wynik.dopisz_str("\\r"),
            0x09 => wynik.dopisz_str("\\t"),
            _ if kod == u32::from(cudzyslow) => {
                wynik.dopisz_kod(u32::from('\\'));
                wynik.dopisz_kod(kod);
            }
            _ if (0xD800..=0xDFFF).contains(&kod) => wynik.dopisz_str(&format!("\\u{kod:04x}")),
            _ => {
                let Some(znak) = char::from_u32(kod) else {
                    wynik.dopisz_str(&format!("\\U{kod:08x}"));
                    continue;
                };
                if znak.is_control()
                    || znak == '\u{2028}'
                    || znak == '\u{2029}'
                    || (znak != ' ' && system::py_isspace(znak) && !znak.is_ascii())
                {
                    if kod < 0x100 {
                        wynik.dopisz_str(&format!("\\x{kod:02x}"));
                    } else if kod < 0x10000 {
                        wynik.dopisz_str(&format!("\\u{kod:04x}"));
                    } else {
                        wynik.dopisz_str(&format!("\\U{kod:08x}"));
                    }
                } else {
                    wynik.dopisz_kod(kod);
                }
            }
        }
    }
    wynik.dopisz_kod(u32::from(cudzyslow));
    wynik
}

fn repr_python(w: &WartoscYaml) -> Napis {
    match w {
        WartoscYaml::Null => Napis::ze("None"),
        WartoscYaml::Logiczna(true) => Napis::ze("True"),
        WartoscYaml::Logiczna(false) => Napis::ze("False"),
        WartoscYaml::Liczba(s) => s.clone(),
        WartoscYaml::Tekst(s) => repr_napis(s),
        WartoscYaml::Lista { elementy, .. } => {
            let mut wynik = Napis::ze("[");
            for (i, element) in elementy.iter().enumerate() {
                if i > 0 {
                    wynik.dopisz_str(", ");
                }
                wynik.dopisz(&repr_python(element));
            }
            wynik.dopisz_str("]");
            wynik
        }
        WartoscYaml::Slownik { pary, .. } => {
            let mut wynik = Napis::ze("{");
            for (i, (klucz, wartosc)) in pary.iter().enumerate() {
                if i > 0 {
                    wynik.dopisz_str(", ");
                }
                wynik.dopisz(&repr_napis(klucz));
                wynik.dopisz_str(": ");
                wynik.dopisz(&repr_python(wartosc));
            }
            wynik.dopisz_str("}");
            wynik
        }
    }
}

fn str_python(w: &WartoscYaml) -> Napis {
    match w {
        WartoscYaml::Null => Napis::ze("None"),
        WartoscYaml::Logiczna(true) => Napis::ze("True"),
        WartoscYaml::Logiczna(false) => Napis::ze("False"),
        WartoscYaml::Liczba(s) => s.clone(),
        WartoscYaml::Tekst(s) => s.clone(),
        WartoscYaml::Lista { opis: Some(opis), .. } | WartoscYaml::Slownik { opis: Some(opis), .. } => opis.clone(),
        WartoscYaml::Lista { .. } | WartoscYaml::Slownik { .. } => repr_python(w),
    }
}

/// `_yaml_skalar(v)` z Pythona: `null`, `true`/`false`, `str(liczba)`, inaczej `json.dumps(str(v))`.
pub fn yaml_skalar(v: &WartoscYaml) -> Napis {
    match v {
        WartoscYaml::Null => Napis::ze("null"),
        WartoscYaml::Logiczna(true) => Napis::ze("true"),
        WartoscYaml::Logiczna(false) => Napis::ze("false"),
        WartoscYaml::Liczba(s) => s.clone(),
        WartoscYaml::Tekst(s) => json_napis(s),
        WartoscYaml::Lista { .. } | WartoscYaml::Slownik { .. } => json_napis(&str_python(v)),
    }
}

fn prosty_klucz(k: &Napis) -> bool {
    !k.jest_pusty()
        && k.kody().iter().all(|&kod| {
            kod < 0x80 && {
                let b = kod as u8;
                b.is_ascii_alphanumeric() || matches!(b, b'_' | b'.' | b'-')
            }
        })
}

/// `_yaml_klucz(k)` z Pythona: prosty klucz bez zmian, inaczej `json.dumps(k, ensure_ascii=False)`.
pub fn yaml_klucz(k: &Napis) -> Napis {
    if prosty_klucz(k) { k.clone() } else { json_napis(k) }
}

/// `_yaml_linie(val, wciecie)` z Pythona.
pub fn yaml_linie(val: &WartoscYaml, wciecie: i64) -> Vec<Napis> {
    let pref = "  ".repeat(usize::try_from(wciecie).unwrap_or(0));
    match val {
        WartoscYaml::Slownik { pary, prawda, .. } => {
            if !prawda {
                return vec![Napis::ze(&format!("{pref}{{}}"))];
            }
            let mut wynik = Vec::new();
            for (klucz, wartosc) in pary {
                let kk = yaml_klucz(klucz);
                match wartosc {
                    WartoscYaml::Slownik { prawda: true, .. } | WartoscYaml::Lista { prawda: true, .. } => {
                        let mut linia = Napis::ze(&pref);
                        linia.dopisz(&kk);
                        linia.dopisz_str(":");
                        wynik.push(linia);
                        wynik.extend(yaml_linie(wartosc, wciecie + 1));
                    }
                    WartoscYaml::Slownik { .. } => {
                        let mut linia = Napis::ze(&pref);
                        linia.dopisz(&kk);
                        linia.dopisz_str(": {}");
                        wynik.push(linia);
                    }
                    WartoscYaml::Lista { .. } => {
                        let mut linia = Napis::ze(&pref);
                        linia.dopisz(&kk);
                        linia.dopisz_str(": []");
                        wynik.push(linia);
                    }
                    _ => {
                        let mut linia = Napis::ze(&pref);
                        linia.dopisz(&kk);
                        linia.dopisz_str(": ");
                        linia.dopisz(&yaml_skalar(wartosc));
                        wynik.push(linia);
                    }
                }
            }
            wynik
        }
        WartoscYaml::Lista { elementy, prawda, .. } => {
            if !prawda {
                return vec![Napis::ze(&format!("{pref}[]"))];
            }
            let mut wynik = Vec::new();
            for element in elementy {
                let zlozony = matches!(
                    element,
                    WartoscYaml::Slownik { prawda: true, .. } | WartoscYaml::Lista { prawda: true, .. }
                );
                if zlozony {
                    let mut linia = Napis::ze(&pref);
                    linia.dopisz_str("-");
                    wynik.push(linia);
                    wynik.extend(yaml_linie(element, wciecie + 1));
                } else {
                    let mut linia = Napis::ze(&pref);
                    linia.dopisz_str("- ");
                    linia.dopisz(&yaml_skalar(element));
                    wynik.push(linia);
                }
            }
            wynik
        }
        _ => {
            let mut linia = Napis::ze(&pref);
            linia.dopisz(&yaml_skalar(val));
            vec![linia]
        }
    }
}

/// `katalog(u)`: `<dane>/profiles/jarvo-lekki`.
pub fn katalog(u: &Uklad) -> PathBuf {
    zlacz_wiele(&u.dane, &["profiles", PROFIL])
}

/// `wpis_local_ai(d, lista)`: wpis `providers.local-ai` z `extra_body` ograniczającym odpowiedź i wyłączającym
/// myślenie.
pub fn wpis_local_ai<W: Wartosc, S: Sasiad<W>>(sasiad: &mut S, d: &W, lista: Option<&W>) -> Result<W, W::Blad> {
    let mut baza = if d.prawdziwa()? {
        sasiad.wpis_local_ai(d, lista)?
    } else {
        let nazwa = sasiad.nazwa_local_ai()?;
        let adres = sasiad.adres_local_ai()?;
        let mut domyslny = W::slownik()?;
        domyslny.ustaw("name", nazwa)?;
        domyslny.ustaw("base_url", adres)?;
        domyslny.ustaw("api_mode", W::napis("chat_completions")?)?;
        domyslny.ustaw("discover_models", W::logiczna(true)?)?;
        domyslny.ustaw("enabled", W::logiczna(false)?)?;
        domyslny
    };
    let szablon = slownik_z(vec![("enable_thinking", W::logiczna(false)?)])?;
    let extra = slownik_z(vec![
        ("max_tokens", W::calkowita(MAKS_TOKENOW_ODPOWIEDZI)?),
        ("chat_template_kwargs", szablon),
        ("reasoning_budget", W::calkowita(0)?),
    ])?;
    baza.ustaw("extra_body", extra)?;
    Ok(baza)
}

/// `konfig_dict(u, *, d_local_ai=None, lista=None)`: pełna struktura `config.yaml` profilu lekkiego.
pub fn konfig_dict<W: Wartosc, S: Sasiad<W>>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&W>,
    lista: Option<&W>,
) -> Result<W, W::Blad> {
    let d = match d_local_ai {
        Some(d) => d.skopiuj_slownik()?,
        None => sasiad.ustawienie_local_ai(u)?,
    };
    let wlaczony = match d.pobierz("wlaczony")? {
        Some(v) => v.prawdziwa()?,
        None => false,
    };
    let lista_ = match lista {
        Some(l) => Some(l.clone()),
        None => {
            if wlaczony {
                None
            } else {
                Some(W::slownik()?)
            }
        }
    };
    let lista_dla_modelu = match &lista_ {
        Some(l) if l.jest_slownikiem()? => Some(l),
        _ => None,
    };
    let lista_dla_wpisu = match &lista_ {
        Some(l) if l.jest_slownikiem()? => l.clone(),
        _ => W::slownik()?,
    };
    let model_surowy = sasiad.model_zapasowy_local_ai(u, &d, lista_dla_modelu)?;
    let model = if model_surowy.prawdziwa()? {
        model_surowy
    } else {
        W::napis("local-model")?
    };
    let kat = as_posix(&katalog(u));
    let klucz_modelu = sasiad.klucz_local_ai()?;
    let model_wartosc = slownik_z(vec![("provider", klucz_modelu), ("default", model)])?;
    let klucz_dostawcy = sasiad.klucz_local_ai()?;
    let wpis = wpis_local_ai(sasiad, &d, Some(&lista_dla_wpisu))?;
    let mut providers = W::slownik()?;
    providers.ustaw_klucz(klucz_dostawcy, wpis)?;
    let agent = slownik_z(vec![
        ("reasoning_effort", W::napis("none")?),
        ("max_turns", W::calkowita(4)?),
        ("execution_guidance", W::logiczna(false)?),
        ("task_completion_guidance", W::logiczna(false)?),
        ("parallel_tool_call_guidance", W::logiczna(false)?),
        ("tool_use_enforcement", W::logiczna(false)?),
        ("environment_probe", W::logiczna(false)?),
        ("bot_mode_protocol", W::logiczna(false)?),
        ("stall_guards", W::logiczna(false)?),
    ])?;
    let pamiec = slownik_z(vec![
        ("memory_enabled", W::logiczna(false)?),
        ("user_profile_enabled", W::logiczna(false)?),
    ])?;
    let skills = slownik_z(vec![("creation_nudge_interval", W::calkowita(0)?)])?;
    let platform_toolsets = slownik_z(vec![("api_server", W::lista(Vec::new())?)])?;
    let podpowiedz = slownik_z(vec![("replace", W::napis(WSKAZOWKA_PLATFORMY)?)])?;
    let platform_hints = slownik_z(vec![("api_server", podpowiedz)])?;
    let terminal = slownik_z(vec![("backend", W::napis("local")?), ("cwd", W::napis(&kat)?)])?;
    let security = slownik_z(vec![("protected_instruction_files", W::logiczna(false)?)])?;
    let updates = slownik_z(vec![("check", W::logiczna(false)?)])?;
    let plugins = slownik_z(vec![
        ("enabled", W::lista(vec![W::napis(WTYCZKA_STYLU)?])?),
        ("load_timeout_seconds", W::calkowita(CZAS_LADOWANIA_WTYCZKI_S)?),
    ])?;
    slownik_z(vec![
        ("model", model_wartosc),
        ("providers", providers),
        ("agent", agent),
        ("memory", pamiec),
        ("skills", skills),
        ("platform_toolsets", platform_toolsets),
        ("platform_hints", platform_hints),
        ("terminal", terminal),
        ("security", security),
        ("updates", updates),
        ("plugins", plugins),
    ])
}

/// `konfig_yaml(u, *, d_local_ai=None, lista=None)`: pełna treść `config.yaml` z nagłówkiem.
pub fn konfig_yaml<W: Wartosc, S: Sasiad<W>>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&W>,
    lista: Option<&W>,
) -> Result<Napis, W::Blad> {
    const NAGLOWEK: &str = "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n# Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n";
    let cfg = konfig_dict(sasiad, u, d_local_ai, lista)?;
    let wartosc = cfg.yaml()?;
    let linie = yaml_linie(&wartosc, 0);
    let mut wynik = Napis::ze(NAGLOWEK);
    for (i, linia) in linie.iter().enumerate() {
        if i > 0 {
            wynik.dopisz_kod(u32::from('\n'));
        }
        wynik.dopisz(linia);
    }
    wynik.dopisz_kod(u32::from('\n'));
    Ok(wynik)
}

/// `_zapisz_jesli_inny(plik, tresc, *, tryb=None)`: zapis atomowy tylko przy innej treści.
pub fn zapisz_jesli_inny<W: Wartosc, S: Sasiad<W>>(
    sasiad: &mut S,
    plik: &Path,
    tresc: &Tresc,
    tryb: Option<i64>,
) -> Result<bool, W::Blad> {
    match czytaj_tekst_jesli_plik(plik) {
        Ok(Some(tekst)) => {
            if let Tresc::Napis(napis) = tresc
                && *napis == Napis::ze(&tekst)
            {
                return Ok(false);
            }
        }
        Ok(None) => {}
        Err(e) if e.czy_oserror() => {}
        Err(e) => return Err(e.into()),
    }
    let rodzic = rodzic(plik);
    utworz_katalogi(&rodzic)?;
    sasiad.zapisz_atomowo(plik, tresc)?;
    if let Some(tryb) = tryb {
        let wynik = if tryb == 0o600 {
            sasiad.chron(plik, Some(false))
        } else {
            match sasiad.nazwa_os() {
                Ok(nazwa) if nazwa != "nt" => sasiad.chmod(plik, tryb),
                Ok(_) => Ok(()),
                Err(e) => Err(e),
            }
        };
        match wynik {
            Ok(()) => {}
            Err(e) if e.czy_oserror() => {}
            Err(e) => return Err(e),
        }
    }
    Ok(true)
}

fn znajdz_linie<'a>(tekst: &'a str, prefiks: &str, wymagaj_reszty: bool) -> Option<(usize, usize, &'a str)> {
    let mut start = 0;
    loop {
        let koniec = tekst[start..].find('\n').map(|i| start + i).unwrap_or(tekst.len());
        let linia = &tekst[start..koniec];
        if let Some(reszta) = linia.strip_prefix(prefiks)
            && (!wymagaj_reszty || !reszta.is_empty())
        {
            return Some((start, koniec, reszta));
        }
        if koniec == tekst.len() {
            return None;
        }
        start = koniec + 1;
    }
}

fn klucz_api_obecny(tekst: &str) -> bool {
    let mut start = 0;
    loop {
        let koniec = tekst[start..].find('\n').map(|i| start + i).unwrap_or(tekst.len());
        let linia = &tekst[start..koniec];
        if let Some(reszta) = linia.strip_prefix("API_SERVER_KEY=")
            && reszta.chars().count() >= 16
        {
            return true;
        }
        if koniec == tekst.len() {
            return false;
        }
        start = koniec + 1;
    }
}

fn zamien_pierwsza_linie(tekst: &str, prefiks: &str, nowa: &str) -> Option<String> {
    let (start, koniec, _) = znajdz_linie(tekst, prefiks, true)?;
    let mut wynik = String::with_capacity(tekst.len() + nowa.len());
    wynik.push_str(&tekst[..start]);
    wynik.push_str(nowa);
    wynik.push_str(&tekst[koniec..]);
    Some(wynik)
}

/// `_zapewnij_env(u, kat, d)`: własny `API_SERVER_KEY` w `.env` profilu i synchronizacja `LOCAL_AI_API_KEY` z
/// `<dane>/.env`, gdy serwer lokalny wymaga klucza.
pub fn zapewnij_env<W: Wartosc, S: Sasiad<W>>(sasiad: &mut S, u: &Uklad, kat: &Path, d: &W) -> Result<bool, W::Blad> {
    let plik = zlacz(kat, ".env");
    let tekst = match czytaj_tekst_jesli_plik(&plik) {
        Ok(Some(t)) => t,
        Ok(None) => String::new(),
        Err(e) if e.czy_oserror() => String::new(),
        Err(e) => return Err(e.into()),
    };
    let mut nowy = tekst.clone();
    if !klucz_api_obecny(&nowy) {
        if !nowy.is_empty() && !nowy.ends_with('\n') {
            nowy.push('\n');
        }
        nowy.push_str("API_SERVER_KEY=");
        nowy.push_str(&sasiad.token_hex(32)?);
        nowy.push('\n');
    }
    let z_kluczem = match d.pobierz("z_kluczem")? {
        Some(v) => v.prawdziwa()?,
        None => false,
    };
    if z_kluczem {
        let glowny = zlacz(&u.dane, ".env");
        let g_tekst = match czytaj_tekst_jesli_plik(&glowny) {
            Ok(Some(t)) => t,
            Ok(None) => String::new(),
            Err(e) if e.czy_oserror() => String::new(),
            Err(e) => return Err(e.into()),
        };
        if let Some((_, _, grupa)) = znajdz_linie_lokalny(&g_tekst) {
            let linia = format!("LOCAL_AI_API_KEY={grupa}");
            if znajdz_linie_lokalny(&nowy).is_some() {
                if let Some(zmieniony) = zamien_pierwsza_linie(&nowy, "LOCAL_AI_API_KEY=", &linia) {
                    nowy = zmieniony;
                }
            } else {
                if !nowy.is_empty() && !nowy.ends_with('\n') {
                    nowy.push('\n');
                }
                nowy.push_str(&linia);
                nowy.push('\n');
            }
        }
    }
    if nowy == tekst {
        return Ok(false);
    }
    let tresc = Tresc::Napis(Napis::ze(&nowy));
    zapisz_jesli_inny(sasiad, &plik, &tresc, Some(0o600))
}

fn znajdz_linie_lokalny(tekst: &str) -> Option<(usize, usize, String)> {
    znajdz_linie(tekst, "LOCAL_AI_API_KEY=", true).map(|(start, koniec, reszta)| (start, koniec, reszta.to_owned()))
}

/// `zapewnij(u, *, d_local_ai=None, lista=None)`: tworzy albo aktualizuje katalog profilu lekkiego (SOUL.md,
/// config.yaml, .env, dowiązanie wtyczki stylu, sprzątanie obcych dowiązań wtyczek).
pub fn zapewnij<W: Wartosc, S: Sasiad<W>>(
    sasiad: &mut S,
    u: &Uklad,
    d_local_ai: Option<&W>,
    lista: Option<&W>,
) -> Result<W, W::Blad> {
    let kat = katalog(u);
    let plik_config = zlacz(&kat, "config.yaml");
    let utworzony = !jest_plikiem(&plik_config);
    utworz_katalogi(&kat)?;
    let d = match d_local_ai {
        Some(d) => d.skopiuj_slownik()?,
        None => sasiad.ustawienie_local_ai(u)?,
    };
    let mut zmieniony = false;
    let tresc_soul = Tresc::ze_str(SOUL);
    zmieniony |= zapisz_jesli_inny(sasiad, &zlacz(&kat, "SOUL.md"), &tresc_soul, None)?;
    let konfig = konfig_yaml(sasiad, u, Some(&d), lista)?;
    let tresc_config = Tresc::Napis(konfig);
    zmieniony |= zapisz_jesli_inny(sasiad, &plik_config, &tresc_config, None)?;
    zmieniony |= zapewnij_env(sasiad, u, &kat, &d)?;
    let wtyczka = zlacz_wiele(&u.dane, &["plugins", WTYCZKA_STYLU]);
    if jest_katalogiem(&wtyczka) {
        let link = zlacz_wiele(&kat, &["plugins", WTYCZKA_STYLU]);
        match sasiad.ustaw_dowiazanie(&link, &wtyczka) {
            Ok(zmiana) => zmieniony |= zmiana,
            Err(e) if e.czy_oserror() => {}
            Err(e) => return Err(e),
        }
    }
    let wtyczki = zlacz(&kat, "plugins");
    if jest_katalogiem(&wtyczki) {
        let wpisy = czytaj_katalog(&wtyczki)?;
        for p in wpisy {
            let nazwa = system::nazwa(&p).to_string_lossy().into_owned();
            if nazwa != WTYCZKA_STYLU && sasiad.jest_dowiazaniem(&p)? {
                match sasiad.usun_dowiazanie(&p) {
                    Ok(()) => zmieniony = true,
                    Err(e) if e.czy_oserror() => {}
                    Err(e) => return Err(e),
                }
            }
        }
    }
    let mut wynik = W::slownik()?;
    wynik.ustaw("profil", W::napis(PROFIL)?)?;
    wynik.ustaw("katalog", W::napis(&tekst_sciezki(&kat))?)?;
    wynik.ustaw("utworzony", W::logiczna(utworzony)?)?;
    wynik.ustaw("zmieniony", W::logiczna(zmieniony)?)?;
    Ok(wynik)
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::io;

    use serde_json::{Value, json};

    use super::*;
    use crate::przenosne as przenosne_rdzen;
    use crate::testowe::Katalog;

    struct SasiadTestowy {
        nazwa: String,
        adres: String,
        klucz: String,
        ustawienie: Value,
        model: Value,
        wpis: Value,
        token: String,
        os_name: String,
        chron_blad: Option<bool>,
        ustaw_dowiazanie_blad_oserror: bool,
        zapisane: Vec<(PathBuf, Tresc)>,
        chronione: Vec<(PathBuf, Option<bool>)>,
        chmodowane: Vec<(PathBuf, i64)>,
        tokeny: usize,
        ustawienia_ai: usize,
        wpis_wywolania: Vec<(Value, Option<Value>)>,
        model_wywolania: Vec<(Value, Option<Value>)>,
        usuniete_dowiazania: Vec<PathBuf>,
    }

    impl SasiadTestowy {
        fn nowy() -> Self {
            SasiadTestowy {
                nazwa: "Local AI".to_owned(),
                adres: "http://127.0.0.1:18080/v1".to_owned(),
                klucz: "local-ai".to_owned(),
                ustawienie: json!({}),
                model: json!("qwen3-1-7b"),
                wpis: json!({
                    "name": "Local AI",
                    "base_url": "http://127.0.0.1:18080/v1",
                    "api_mode": "chat_completions",
                    "discover_models": true,
                    "enabled": true,
                }),
                token: "0123456789abcdef".repeat(4),
                os_name: "posix".to_owned(),
                chron_blad: None,
                ustaw_dowiazanie_blad_oserror: false,
                zapisane: Vec::new(),
                chronione: Vec::new(),
                chmodowane: Vec::new(),
                tokeny: 0,
                ustawienia_ai: 0,
                wpis_wywolania: Vec::new(),
                model_wywolania: Vec::new(),
                usuniete_dowiazania: Vec::new(),
            }
        }
    }

    fn blad_oserror() -> Blad {
        Blad::systemu(io::Error::from_raw_os_error(2), Path::new("test"))
    }

    fn blad_inny() -> Blad {
        Blad::komunikat(Rodzaj::ZlaWartosc, "inny błąd")
    }

    impl Sasiad<Value> for SasiadTestowy {
        fn token_hex(&mut self, n: usize) -> Result<String, Blad> {
            assert_eq!(n, 32);
            self.tokeny += 1;
            Ok(self.token.clone())
        }

        fn nazwa_os(&mut self) -> Result<String, Blad> {
            Ok(self.os_name.clone())
        }

        fn chmod(&mut self, plik: &Path, tryb: i64) -> Result<(), Blad> {
            self.chmodowane.push((plik.to_path_buf(), tryb));
            Ok(())
        }

        fn zapisz_atomowo(&mut self, plik: &Path, tresc: &Tresc) -> Result<(), Blad> {
            self.zapisane.push((plik.to_path_buf(), tresc.clone()));
            match tresc {
                Tresc::Napis(napis) => przenosne_rdzen::zapisz_atomowo(plik, &napis.wtf8(), None, 20),
                Tresc::Bajty(bajty) => przenosne_rdzen::zapisz_atomowo(plik, bajty, None, 20),
            }
        }

        fn chron(&mut self, plik: &Path, katalog: Option<bool>) -> Result<(), Blad> {
            self.chronione.push((plik.to_path_buf(), katalog));
            match self.chron_blad {
                Some(true) => Err(blad_oserror()),
                Some(false) => Err(blad_inny()),
                None => Ok(()),
            }
        }

        fn ustaw_dowiazanie(&mut self, link: &Path, cel: &Path) -> Result<bool, Blad> {
            if self.ustaw_dowiazanie_blad_oserror {
                return Err(blad_oserror());
            }
            przenosne_rdzen::ustaw_dowiazanie(link, cel)
        }

        fn jest_dowiazaniem(&mut self, p: &Path) -> Result<bool, Blad> {
            Ok(przenosne_rdzen::jest_dowiazaniem(p))
        }

        fn usun_dowiazanie(&mut self, p: &Path) -> Result<(), Blad> {
            self.usuniete_dowiazania.push(p.to_path_buf());
            przenosne_rdzen::usun_dowiazanie(p)
        }

        fn nazwa_local_ai(&mut self) -> Result<Value, Blad> {
            Ok(Value::String(self.nazwa.clone()))
        }

        fn adres_local_ai(&mut self) -> Result<Value, Blad> {
            Ok(Value::String(self.adres.clone()))
        }

        fn klucz_local_ai(&mut self) -> Result<Value, Blad> {
            Ok(Value::String(self.klucz.clone()))
        }

        fn ustawienie_local_ai(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            self.ustawienia_ai += 1;
            Ok(self.ustawienie.clone())
        }

        fn model_zapasowy_local_ai(&mut self, _u: &Uklad, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
            self.model_wywolania.push((d.clone(), lista.cloned()));
            Ok(self.model.clone())
        }

        fn wpis_local_ai(&mut self, d: &Value, lista: Option<&Value>) -> Result<Value, Blad> {
            self.wpis_wywolania.push((d.clone(), lista.cloned()));
            Ok(self.wpis.clone())
        }
    }

    fn napis(s: &str) -> Napis {
        Napis::ze(s)
    }

    fn liczba(s: &str) -> WartoscYaml {
        WartoscYaml::Liczba(napis(s))
    }

    fn tekst(s: &str) -> WartoscYaml {
        WartoscYaml::Tekst(napis(s))
    }

    fn lista(elementy: Vec<WartoscYaml>) -> WartoscYaml {
        let prawda = !elementy.is_empty();
        WartoscYaml::Lista {
            elementy,
            prawda,
            opis: None,
        }
    }

    fn slownik(pary: Vec<(&str, WartoscYaml)>) -> WartoscYaml {
        let prawda = !pary.is_empty();
        WartoscYaml::Slownik {
            pary: pary.into_iter().map(|(k, v)| (napis(k), v)).collect(),
            prawda,
            opis: None,
        }
    }

    fn uklad(root: &Path) -> Uklad {
        Uklad::z_pol([
            root.to_path_buf(),
            root.join("program"),
            root.join("dane"),
            root.join("stan"),
            root.join("logi"),
            root.join("cache"),
            root.join("build"),
        ])
    }

    #[test]
    fn katalog_profilu_lekkiego() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        assert_eq!(katalog(&u), k.sciezka().join("dane").join("profiles").join(PROFIL));
    }

    #[test]
    fn wpis_local_ai_z_local_ai_i_extra_body() {
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "z_kluczem": true});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let w = wpis_local_ai(&mut s, &d, Some(&lista)).unwrap();
        assert_eq!(w["name"], json!("Local AI"));
        assert_eq!(w["base_url"], json!("http://127.0.0.1:18080/v1"));
        assert_eq!(w["enabled"], json!(true));
        assert_eq!(w["extra_body"]["max_tokens"], json!(MAKS_TOKENOW_ODPOWIEDZI));
        assert_eq!(
            w["extra_body"]["chat_template_kwargs"],
            json!({"enable_thinking": false})
        );
        assert_eq!(w["extra_body"]["reasoning_budget"], json!(0));
        assert_eq!(s.wpis_wywolania.len(), 1);
        assert_eq!(s.wpis_wywolania[0].0, d);
        assert_eq!(s.wpis_wywolania[0].1, Some(lista));
    }

    #[test]
    fn wpis_local_ai_bez_ustawienia_domyslny() {
        let mut s = SasiadTestowy::nowy();
        s.nazwa = "Inna nazwa".to_owned();
        s.adres = "http://127.0.0.1:9000/v1".to_owned();
        for d in [json!({}), Value::Null] {
            let w = wpis_local_ai(&mut s, &d, None).unwrap();
            assert_eq!(w["name"], json!("Inna nazwa"));
            assert_eq!(w["base_url"], json!("http://127.0.0.1:9000/v1"));
            assert_eq!(w["api_mode"], json!("chat_completions"));
            assert_eq!(w["discover_models"], json!(true));
            assert_eq!(w["enabled"], json!(false));
            assert_eq!(w["extra_body"]["max_tokens"], json!(1024));
        }
        assert!(s.wpis_wywolania.is_empty());
    }

    #[test]
    fn konfig_dict_pelna_struktura_i_limit_wtyczki() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "nazwa": "Local AI", "adres": "http://127.0.0.1:8080/v1"});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let cfg = konfig_dict(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(cfg["model"], json!({"provider": "local-ai", "default": "qwen3-1-7b"}));
        assert_eq!(cfg["providers"]["local-ai"]["extra_body"]["max_tokens"], json!(1024));
        assert_eq!(cfg["platform_toolsets"]["api_server"], json!([]));
        assert_eq!(
            cfg["memory"],
            json!({"memory_enabled": false, "user_profile_enabled": false})
        );
        assert!(cfg["memory"].get("provider").is_none());
        assert_eq!(
            cfg["plugins"],
            json!({"enabled": ["jarvo-styl"], "load_timeout_seconds": CZAS_LADOWANIA_WTYCZKI_S})
        );
        assert_eq!(cfg["agent"]["reasoning_effort"], json!("none"));
        assert_eq!(cfg["agent"]["max_turns"], json!(4));
        assert_eq!(cfg["agent"]["environment_probe"], json!(false));
        assert_eq!(cfg["agent"]["bot_mode_protocol"], json!(false));
        assert_eq!(
            cfg["platform_hints"]["api_server"]["replace"],
            json!(WSKAZOWKA_PLATFORMY)
        );
        assert_eq!(cfg["terminal"]["backend"], json!("local"));
        assert_eq!(cfg["terminal"]["cwd"], json!(as_posix(&katalog(&u))));
        assert_eq!(cfg["security"], json!({"protected_instruction_files": false}));
        assert_eq!(cfg["updates"], json!({"check": false}));
        assert_eq!(s.model_wywolania[0].1, Some(lista.clone()));
        assert_eq!(s.wpis_wywolania[0].1, Some(lista));
    }

    #[test]
    fn konfig_dict_ustawienie_z_local_ai_i_domyslny_model() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": true});
        s.model = json!("");
        let cfg = konfig_dict(&mut s, &u, None, None).unwrap();
        assert_eq!(s.ustawienia_ai, 1);
        assert_eq!(cfg["model"]["default"], json!("local-model"));
        assert_eq!(s.model_wywolania[0].0, json!({"wlaczony": true}));
        assert_eq!(s.model_wywolania[0].1, None);
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
    }

    #[test]
    fn konfig_dict_wylaczony_i_lista_nie_slownik() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": false});
        let _ = konfig_dict(&mut s, &u, None, None).unwrap();
        assert_eq!(s.model_wywolania[0].1, Some(json!({})));
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
        let d = json!({"wlaczony": true});
        let lista = json!(["nie", "slownik"]);
        let _ = konfig_dict(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(s.model_wywolania[1].1, None);
        assert_eq!(s.wpis_wywolania[1].1, Some(json!({})));
    }

    #[test]
    fn konfig_yaml_naglowek_i_tresc() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});
        let yaml = konfig_yaml(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert!(yaml.zaczyna_sie(
            "# Profil pomocniczy trybu lekkiego (jarvo/lekki_profil.py): nie jest agentem floty.\n\
             # Krótka instrukcja, zero narzędzi, bez pamięci i skilli, wyłączone myślenie i limit max_tokens.\n"
        ));
        assert!(yaml.konczy_sie("\n"));
        assert!(yaml.zawiera("model:\n  provider: \"local-ai\"\n  default: \"qwen3-1-7b\"\n"));
        assert!(yaml.zawiera("platform_toolsets:\n  api_server: []\n"));
        assert!(yaml.zawiera("plugins:\n  enabled:\n    - \"jarvo-styl\"\n  load_timeout_seconds: 120\n"));
        assert!(yaml.zawiera(&format!(
            "terminal:\n  backend: \"local\"\n  cwd: \"{}\"\n",
            as_posix(&katalog(&u))
        )));
    }

    #[test]
    fn yaml_skalar_i_klucz_przypadki() {
        assert_eq!(yaml_skalar(&WartoscYaml::Null), "null");
        assert_eq!(yaml_skalar(&WartoscYaml::Logiczna(true)), "true");
        assert_eq!(yaml_skalar(&WartoscYaml::Logiczna(false)), "false");
        assert_eq!(yaml_skalar(&liczba("1024")), "1024");
        assert_eq!(yaml_skalar(&liczba("3.0")), "3.0");
        assert_eq!(yaml_skalar(&tekst("abc")), "\"abc\"");
        assert_eq!(yaml_skalar(&tekst("a\"b")), "\"a\\\"b\"");
        assert_eq!(yaml_skalar(&tekst("a\\b")), "\"a\\\\b\"");
        assert_eq!(yaml_skalar(&tekst("a\nb")), "\"a\\nb\"");
        assert_eq!(yaml_skalar(&tekst("\u{1}")), "\"\\u0001\"");
        assert_eq!(yaml_skalar(&tekst("ą")), "\"ą\"");
        assert_eq!(yaml_skalar(&lista(Vec::new())), "\"[]\"");
        assert_eq!(yaml_skalar(&slownik(Vec::new())), "\"{}\"");

        assert_eq!(yaml_klucz(&napis("model")), "model");
        assert_eq!(yaml_klucz(&napis("a.b-c_1")), "a.b-c_1");
        assert_eq!(yaml_klucz(&napis("a b")), "\"a b\"");
        assert_eq!(yaml_klucz(&napis("")), "\"\"");
        assert_eq!(yaml_klucz(&napis("ą")), "\"ą\"");
    }

    #[test]
    fn yaml_linie_slowniki_listy_i_puste() {
        let w = slownik(vec![
            ("pusty_slownik", slownik(Vec::new())),
            ("pusta_lista", lista(Vec::new())),
            ("lista", lista(vec![tekst("x"), WartoscYaml::Logiczna(true)])),
            ("zagniezdzony", slownik(vec![("klucz", liczba("1"))])),
            ("lista_slownikow", lista(vec![slownik(vec![("a", liczba("1"))])])),
        ]);
        assert_eq!(
            yaml_linie(&w, 0),
            vec![
                "pusty_slownik: {}",
                "pusta_lista: []",
                "lista:",
                "  - \"x\"",
                "  - true",
                "zagniezdzony:",
                "  klucz: 1",
                "lista_slownikow:",
                "  -",
                "    a: 1",
            ]
        );
        assert_eq!(yaml_linie(&slownik(Vec::new()), 2), vec!["    {}"]);
        assert_eq!(yaml_linie(&lista(Vec::new()), 1), vec!["  []"]);
        assert_eq!(yaml_linie(&tekst("x"), 1), vec!["  \"x\""]);
        assert_eq!(
            yaml_linie(&lista(vec![slownik(Vec::new()), lista(Vec::new())]), 0),
            vec!["- \"{}\"", "- \"[]\""]
        );
    }

    #[test]
    fn yaml_skalar_i_linie_nietypowe_dane_i_surogaty() {
        let z_opisem = WartoscYaml::Lista {
            elementy: Vec::new(),
            prawda: false,
            opis: Some(napis("[PosixPath('/a')]")),
        };
        assert_eq!(yaml_skalar(&z_opisem), "\"[PosixPath('/a')]\"");

        let surogat = Napis::z_kodow([0xD800]);
        let tekst_surogatu = WartoscYaml::Tekst(surogat.clone());
        assert_eq!(yaml_skalar(&tekst_surogatu).kody(), &[0x22, 0xD800, 0x22]);
        assert_eq!(yaml_klucz(&surogat).kody(), &[0x22, 0xD800, 0x22]);
        assert_eq!(
            yaml_linie(&tekst_surogatu, 1)[0].kody(),
            &[0x20, 0x20, 0x22, 0xD800, 0x22]
        );
        let falszywy = WartoscYaml::Slownik {
            pary: Vec::new(),
            prawda: false,
            opis: Some(napis("{'a': 1}")),
        };
        assert_eq!(yaml_linie(&lista(vec![falszywy]), 0), vec!["- \"{'a': 1}\""]);

        let pelny = Napis::z_kodow([0x61, 0xD800, 0x1F600]);
        assert_eq!(Napis::z_wtf8(&pelny.wtf8()).unwrap(), pelny);
    }

    #[test]
    fn zapisz_jesli_inny_nowy_plik_idempotencja_i_tryby() {
        let k = Katalog::nowy();
        let plik = k.sciezka().join("a").join("b").join("plik.txt");
        let mut s = SasiadTestowy::nowy();
        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("abc\n"), None).unwrap());
        assert_eq!(fs::read_to_string(&plik).unwrap(), "abc\n");
        assert_eq!(s.zapisane.len(), 1);
        assert!(!zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("abc\n"), None).unwrap());
        assert_eq!(s.zapisane.len(), 1);
        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("inna\n"), None).unwrap());
        assert_eq!(fs::read_to_string(&plik).unwrap(), "inna\n");

        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("0600\n"), Some(0o600)).unwrap());
        assert_eq!(s.chronione, vec![(plik.clone(), Some(false))]);
        assert!(s.chmodowane.is_empty());

        s.os_name = "posix".to_owned();
        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("0644\n"), Some(0o644)).unwrap());
        assert_eq!(s.chmodowane, vec![(plik.clone(), 0o644)]);

        s.os_name = "nt".to_owned();
        s.chmodowane.clear();
        s.chronione.clear();
        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("nt\n"), Some(0o644)).unwrap());
        assert!(s.chronione.is_empty());
        assert!(s.chmodowane.is_empty());
    }

    #[test]
    fn zapisz_jesli_inny_blad_katalogu_posredniego() {
        let k = Katalog::nowy();
        let plik_rodzica = k.sciezka().join("a");
        fs::write(&plik_rodzica, "x").unwrap();
        let plik = plik_rodzica.join("b").join("c.txt");
        let mut s = SasiadTestowy::nowy();
        let wynik = zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("abc\n"), None);
        match wynik {
            Err(Blad::System { sciezka, zrodlo, .. }) => {
                #[cfg(unix)]
                {
                    assert_eq!(sciezka, Some(plik_rodzica.join("b")));
                    assert_eq!(zrodlo.raw_os_error(), Some(libc::ENOTDIR));
                }
                #[cfg(windows)]
                {
                    assert_eq!(sciezka, Some(plik_rodzica));
                }
            }
            inne => panic!("oczekiwano błędu systemu: {inne:?}"),
        }
        assert!(s.zapisane.is_empty());
    }

    #[test]
    fn zapisz_jesli_inny_oserror_chronu_i_blad_inny() {
        let k = Katalog::nowy();
        let plik = k.sciezka().join("plik.txt");
        let mut s = SasiadTestowy::nowy();
        s.chron_blad = Some(true);
        assert!(zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("abc\n"), Some(0o600)).unwrap());
        s.chron_blad = Some(false);
        let wynik = zapisz_jesli_inny(&mut s, &plik, &Tresc::ze_str("def\n"), Some(0o600));
        assert!(matches!(wynik, Err(Blad::Komunikat { .. })));
        assert_eq!(fs::read_to_string(&plik).unwrap(), "def\n");

        let zly = k.sciezka().join("zly.txt");
        fs::write(&zly, [0xffu8]).unwrap();
        let wynik = zapisz_jesli_inny(&mut s, &zly, &Tresc::ze_str("abc\n"), None);
        assert!(matches!(wynik, Err(Blad::Utf8 { .. })));
        assert_eq!(fs::read(&zly).unwrap(), vec![0xff]);
    }

    #[test]
    fn zapewnij_env_klucz_api_i_synchronizacja_lokalnego() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::create_dir_all(&u.dane).unwrap();
        let mut s = SasiadTestowy::nowy();
        let d = json!({"wlaczony": true, "z_kluczem": true});
        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=tajny-klucz-123456\n").unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert_eq!(
            env,
            format!("API_SERVER_KEY={}\nLOCAL_AI_API_KEY=tajny-klucz-123456\n", s.token)
        );
        assert_eq!(s.chronione, vec![(kat.join(".env"), Some(false))]);
        assert!(!zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        assert_eq!(s.tokeny, 1);
        assert_eq!(s.zapisane.len(), 1);

        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=nowy-klucz\n").unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.contains("API_SERVER_KEY="));
        assert_eq!(env.matches("LOCAL_AI_API_KEY=").count(), 1);
        assert!(env.contains("LOCAL_AI_API_KEY=nowy-klucz\n"));

        fs::write(kat.join(".env"), "API_SERVER_KEY=short").unwrap();
        assert!(zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.starts_with("API_SERVER_KEY=short\nAPI_SERVER_KEY="));
        assert!(env.contains("LOCAL_AI_API_KEY=nowy-klucz\n"));

        fs::write(kat.join(".env"), "API_SERVER_KEY=abcdefghijklmnop").unwrap();
        let bez_klucza = json!({});
        assert!(!zapewnij_env(&mut s, &u, &kat, &bez_klucza).unwrap());
        assert_eq!(
            fs::read_to_string(kat.join(".env")).unwrap(),
            "API_SERVER_KEY=abcdefghijklmnop"
        );

        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=\n").unwrap();
        fs::write(kat.join(".env"), "API_SERVER_KEY=abcdefghijklmnop\n").unwrap();
        assert!(!zapewnij_env(&mut s, &u, &kat, &d).unwrap());
        assert!(
            !fs::read_to_string(kat.join(".env"))
                .unwrap()
                .contains("LOCAL_AI_API_KEY")
        );

        fs::write(u.dane.join(".env"), [0xffu8]).unwrap();
        let wynik = zapewnij_env(&mut s, &u, &kat, &d);
        assert!(matches!(wynik, Err(Blad::Utf8 { .. })));
    }

    #[test]
    fn zapewnij_tworzy_profil_idempotentnie_i_sprzata_dowiazania() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        fs::create_dir_all(u.dane.join("plugins").join("jarvo-styl")).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(u.dane.join(".env"), "LOCAL_AI_API_KEY=tajny-klucz-123456\n").unwrap();
        let mut s = SasiadTestowy::nowy();
        s.wpis = json!({
            "name": "Local AI",
            "base_url": "http://127.0.0.1:8080/v1",
            "api_mode": "chat_completions",
            "discover_models": true,
            "enabled": true,
            "key_env": "LOCAL_AI_API_KEY",
            "models": {"qwen3-1-7b": {"context_length": 65536}},
        });
        s.model = json!("qwen3-1-7b");
        let d = json!({"wlaczony": true, "nazwa": "Local AI", "adres": "http://127.0.0.1:8080/v1", "z_kluczem": true});
        let lista = json!({"qwen3-1-7b": {"context_length": 65536}});

        let w1 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        let kat = katalog(&u);
        assert_eq!(w1["profil"], json!(PROFIL));
        assert_eq!(w1["katalog"], json!(kat.to_string_lossy().into_owned()));
        assert_eq!(w1["utworzony"], json!(true));
        assert_eq!(w1["zmieniony"], json!(true));
        assert_eq!(fs::read_to_string(kat.join("SOUL.md")).unwrap(), SOUL);
        let cfg = fs::read_to_string(kat.join("config.yaml")).unwrap();
        assert!(cfg.contains("provider: \"local-ai\""));
        assert!(cfg.contains("default: \"qwen3-1-7b\""));
        assert!(cfg.contains("max_tokens: 1024"));
        assert!(cfg.contains("enable_thinking: false"));
        assert!(cfg.contains("reasoning_budget: 0"));
        assert!(cfg.contains("load_timeout_seconds: 120"));
        let env = fs::read_to_string(kat.join(".env")).unwrap();
        assert!(env.contains("API_SERVER_KEY="));
        assert!(env.contains("LOCAL_AI_API_KEY=tajny-klucz-123456"));
        let klucz1 = env
            .lines()
            .find(|l| l.starts_with("API_SERVER_KEY="))
            .unwrap()
            .to_owned();
        let link = kat.join("plugins").join(WTYCZKA_STYLU);
        let wtyczka = u.dane.join("plugins").join(WTYCZKA_STYLU);
        assert!(przenosne_rdzen::jest_dowiazaniem(&link));
        assert_eq!(fs::canonicalize(&link).unwrap(), fs::canonicalize(&wtyczka).unwrap());

        let zapisane_przed = s.zapisane.len();
        let tokeny_przed = s.tokeny;
        let w2 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(w2["utworzony"], json!(false));
        assert_eq!(w2["zmieniony"], json!(false));
        assert_eq!(s.zapisane.len(), zapisane_przed);
        assert_eq!(s.tokeny, tokeny_przed);
        assert!(fs::read_to_string(kat.join(".env")).unwrap().contains(&klucz1));

        let cel_wiedza = u.dane.join("plugins").join("jarvo-wiedza");
        fs::create_dir_all(&cel_wiedza).unwrap();
        let stary = kat.join("plugins").join("jarvo-wiedza");
        przenosne_rdzen::ustaw_dowiazanie(&stary, &cel_wiedza).unwrap();
        let w3 = zapewnij(&mut s, &u, Some(&d), Some(&lista)).unwrap();
        assert_eq!(w3["zmieniony"], json!(true));
        assert!(!przenosne_rdzen::jest_dowiazaniem(&stary));
        assert_eq!(s.usuniete_dowiazania, vec![stary]);
        assert!(cel_wiedza.is_dir());
        let mut nazwy: Vec<String> = fs::read_dir(kat.join("plugins"))
            .unwrap()
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .collect();
        nazwy.sort();
        assert_eq!(nazwy, vec![WTYCZKA_STYLU.to_owned()]);
    }

    #[test]
    fn zapewnij_bez_wtyczki_i_z_ustawieniem_local_ai() {
        let k = Katalog::nowy();
        let u = uklad(k.sciezka());
        fs::create_dir_all(&u.dane).unwrap();
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::write(kat.join("config.yaml"), "stara tresc\n").unwrap();
        let mut s = SasiadTestowy::nowy();
        s.ustawienie = json!({"wlaczony": false});
        let w = zapewnij(&mut s, &u, None, None).unwrap();
        assert_eq!(s.ustawienia_ai, 1);
        assert_eq!(w["utworzony"], json!(false));
        assert_eq!(w["zmieniony"], json!(true));
        assert!(!kat.join("plugins").exists());
        assert_eq!(fs::read_to_string(kat.join("SOUL.md")).unwrap(), SOUL);
        assert_ne!(fs::read_to_string(kat.join("config.yaml")).unwrap(), "stara tresc\n");
        assert_eq!(s.model_wywolania[0].1, Some(json!({})));
        assert_eq!(s.wpis_wywolania[0].1, Some(json!({})));
    }
}
