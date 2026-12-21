//! Wzmianki w rozmowie aplikacji Jarvo: `@uchwyt` na początku wiadomości wysyła ją wprost do agenta.
//!
//! Zasady (docs/HQ.md „Rozmowy”, bliźniak przeglądarki: hq/web/src/12-wzmianki.js, wspólne wektory testów
//! w tests/data/wzmianki.json):
//! - tylko wzmianki na początku wiadomości wybierają adresata; bez nich wiadomość idzie do koordynatora wątku
//!   (Jarvo); nic nie przechodzi na następną wiadomość (brak „przyklejonego” adresata);
//! - uchwyt i aliasy porównujemy po złożeniu (bez polskich znaków, małe litery): `@Łowca` = `@lowca`;
//! - słowa zarezerwowane (`@file:…`, `@all`) i nieznane uchwyty zostawiają tekst bez zmian;
//! - `@agent` w środku zdania nie wysyła, tylko daje ostrzeżenie (`srodek:<agent>`), a `@agent:x` w treści dostaje
//!   spację po dwukropku, żeby żadna platforma nie wzięła go za odwołanie do kontekstu;
//! - koordynator razem z innymi (`@jarvo @web …`): pracę dostaje tylko koordynator, a pozostali trafiają do treści
//!   jako dopisek (Jarvo rozdzieli pracę kartami).
//!
//! Rdzeń bez Pythona: tekst jest ciągiem punktów kodowych (także samotnych surogatów), a wiązanie `jarvo-py`
//! tłumaczy mapy, listy, wartości i wyjątki Pythona na proste typy tego modułu.

use std::fmt;
use std::marker::PhantomData;

use unicode_normalization::UnicodeNormalization;
use unicode_normalization::char::is_combining_mark;

/// Znaki uchwytu w wyrażeniu `_SLOWO`: litery i cyfry Unicode, `_` i `-`.
pub const ZNAK_UCHWYTU: &str = r"[\w-]";
/// Wzór uchwytu profilu (`UCHWYT_RE`): mała litera, potem od 1 do 15 małych liter lub cyfr.
pub const WZOR_UCHWYTU: &str = r"^[a-z][a-z0-9]{1,15}$";
/// Wzór słowa uchwytu (`_SLOWO`): co najmniej jeden znak z `ZNAK_UCHWYTU`.
pub const WZOR_SLOWA: &str = r"[\w-]+";
/// Rodzaje odwołań Hermesa do kontekstu (`@file:…`, `@url:…`) i słowa „do wszystkich”: nigdy nie są wzmianką.
pub const ZAREZERWOWANE: [&str; 10] = [
    "all", "everyone", "wszyscy", "here", "diff", "staged", "file", "folder", "git", "url",
];
/// Koordynator wątku domyślnie.
pub const KOORDYNATOR: &str = "jarvo";
/// Powyżej tylu adresatów aplikacja pyta o potwierdzenie (ostrzeżenie `wielu:<n>`).
pub const WIELU: usize = 3;

/// Tekst Pythona: ciąg punktów kodowych Unicode, także samotnych surogatów (U+D800..U+DFFF).
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Tekst {
    kody: Vec<u32>,
}

impl Tekst {
    /// Pusty tekst.
    pub fn nowy() -> Self {
        Tekst { kody: Vec::new() }
    }

    /// Tekst z napisu Rusta (same prawidłowe znaki Unicode).
    pub fn z_str(s: &str) -> Self {
        Tekst {
            kody: s.chars().map(u32::from).collect(),
        }
    }

    /// Tekst z listy punktów kodowych, także surogatów.
    pub fn z_kodow(kody: Vec<u32>) -> Self {
        Tekst { kody }
    }

    /// Punkty kodowe tekstu.
    pub fn kody(&self) -> &[u32] {
        &self.kody
    }

    /// Liczba punktów kodowych jak `len(str)` w Pythonie.
    pub fn len(&self) -> usize {
        self.kody.len()
    }

    /// Czy tekst jest pusty.
    pub fn is_empty(&self) -> bool {
        self.kody.is_empty()
    }

    /// Napis Rusta, gdy w tekście nie ma surogatów; `None` inaczej.
    pub fn do_string(&self) -> Option<String> {
        let mut wynik = String::with_capacity(self.kody.len());
        for &kod in &self.kody {
            wynik.push(char::from_u32(kod)?);
        }
        Some(wynik)
    }

    /// `tekst.removeprefix("jarvo-").capitalize()` z Pythona.
    pub fn kapitalizuj_po_prefiksie(&self) -> Tekst {
        let prefiks: Vec<u32> = "jarvo-".chars().map(u32::from).collect();
        let bez = if self.kody.starts_with(&prefiks) {
            Tekst::z_kodow(self.kody[prefiks.len()..].to_vec())
        } else {
            self.clone()
        };
        kapitalizuj(&bez)
    }

    fn push_kod(&mut self, kod: u32) {
        self.kody.push(kod);
    }

    fn push_kody(&mut self, kody: &[u32]) {
        self.kody.extend_from_slice(kody);
    }

    fn push_tekst(&mut self, inny: &Tekst) {
        self.kody.extend_from_slice(&inny.kody);
    }

    fn push_str(&mut self, s: &str) {
        self.kody.extend(s.chars().map(u32::from));
    }

    fn trim_spacje(&self) -> Tekst {
        let mut pocz = 0usize;
        let mut kon = self.kody.len();
        while pocz < kon && czy_spacja_kod(self.kody[pocz]) {
            pocz += 1;
        }
        while kon > pocz && czy_spacja_kod(self.kody[kon - 1]) {
            kon -= 1;
        }
        Tekst::z_kodow(self.kody[pocz..kon].to_vec())
    }
}

impl From<&str> for Tekst {
    fn from(s: &str) -> Self {
        Tekst::z_str(s)
    }
}

impl From<String> for Tekst {
    fn from(s: String) -> Self {
        Tekst::z_str(&s)
    }
}

impl PartialEq<str> for Tekst {
    fn eq(&self, other: &str) -> bool {
        *self == Tekst::z_str(other)
    }
}

impl PartialEq<&str> for Tekst {
    fn eq(&self, other: &&str) -> bool {
        *self == Tekst::z_str(other)
    }
}

impl fmt::Display for Tekst {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        for &kod in &self.kody {
            write!(f, "{}", char::from_u32(kod).unwrap_or('\u{FFFD}'))?;
        }
        Ok(())
    }
}

/// `str.isspace()` z Pythona: Unicode White_Space plus separatory U+001C do U+001F.
pub fn czy_spacja(c: char) -> bool {
    c.is_whitespace() || ('\u{1c}'..='\u{1f}').contains(&c)
}

fn czy_spacja_kod(kod: u32) -> bool {
    char::from_u32(kod).is_some_and(czy_spacja)
}

fn znak_slowa_kod(kod: u32) -> bool {
    if kod == u32::from('_') || kod == u32::from('-') {
        return true;
    }
    char::from_u32(kod).is_some_and(|c| c.is_alphanumeric())
}

fn slowo_pelne_tekst(s: &Tekst) -> bool {
    !s.is_empty() && s.kody().iter().all(|&kod| znak_slowa_kod(kod))
}

fn dopasuj_slowo_kody(kody: &[u32], od: usize) -> Option<(Tekst, usize)> {
    let mut koniec = od;
    while koniec < kody.len() && znak_slowa_kod(kody[koniec]) {
        koniec += 1;
    }
    if koniec == od {
        None
    } else {
        Some((Tekst::z_kodow(kody[od..koniec].to_vec()), koniec))
    }
}

/// Postać do porównań: NFKD bez znaków łączących, ł→l, małe litery („Łowca” → „lowca”, „Wideograf” → „wideograf”).
pub fn zloz(s: &Tekst) -> Tekst {
    let mut wynik = Tekst::nowy();
    let mut bufor = String::new();
    for &kod in s.kody() {
        if let Some(c) = char::from_u32(kod) {
            bufor.push(c);
        } else {
            zloz_bufor(&mut bufor, &mut wynik);
            wynik.push_kod(kod);
        }
    }
    zloz_bufor(&mut bufor, &mut wynik);
    wynik
}

fn zloz_bufor(bufor: &mut String, wynik: &mut Tekst) {
    if bufor.is_empty() {
        return;
    }
    let nfkd: String = bufor.nfkd().filter(|c| !is_combining_mark(*c)).collect();
    let podmienione = nfkd.replace('ł', "l").replace('Ł', "L");
    wynik.push_str(&podmienione.to_lowercase());
    bufor.clear();
}

/// Wyjątki Unicode, w których tytuł znaku różni się od wielkiej litery (Python `str.capitalize`).
fn tytul_wyjatek(kod: u32) -> Option<&'static str> {
    match kod {
        0x00DF => Some("Ss"),
        0x01C4..=0x01C6 => Some("\u{1c5}"),
        0x01C7..=0x01C9 => Some("\u{1c8}"),
        0x01CA..=0x01CC => Some("\u{1cb}"),
        0x01F1..=0x01F3 => Some("\u{1f2}"),
        0x0587 => Some("\u{535}\u{582}"),
        0x1F80 => Some("\u{1f88}"),
        0x1F81 => Some("\u{1f89}"),
        0x1F82 => Some("\u{1f8a}"),
        0x1F83 => Some("\u{1f8b}"),
        0x1F84 => Some("\u{1f8c}"),
        0x1F85 => Some("\u{1f8d}"),
        0x1F86 => Some("\u{1f8e}"),
        0x1F87 => Some("\u{1f8f}"),
        0x1F88 => Some("\u{1f88}"),
        0x1F89 => Some("\u{1f89}"),
        0x1F8A => Some("\u{1f8a}"),
        0x1F8B => Some("\u{1f8b}"),
        0x1F8C => Some("\u{1f8c}"),
        0x1F8D => Some("\u{1f8d}"),
        0x1F8E => Some("\u{1f8e}"),
        0x1F8F => Some("\u{1f8f}"),
        0x1F90 => Some("\u{1f98}"),
        0x1F91 => Some("\u{1f99}"),
        0x1F92 => Some("\u{1f9a}"),
        0x1F93 => Some("\u{1f9b}"),
        0x1F94 => Some("\u{1f9c}"),
        0x1F95 => Some("\u{1f9d}"),
        0x1F96 => Some("\u{1f9e}"),
        0x1F97 => Some("\u{1f9f}"),
        0x1F98 => Some("\u{1f98}"),
        0x1F99 => Some("\u{1f99}"),
        0x1F9A => Some("\u{1f9a}"),
        0x1F9B => Some("\u{1f9b}"),
        0x1F9C => Some("\u{1f9c}"),
        0x1F9D => Some("\u{1f9d}"),
        0x1F9E => Some("\u{1f9e}"),
        0x1F9F => Some("\u{1f9f}"),
        0x1FA0 => Some("\u{1fa8}"),
        0x1FA1 => Some("\u{1fa9}"),
        0x1FA2 => Some("\u{1faa}"),
        0x1FA3 => Some("\u{1fab}"),
        0x1FA4 => Some("\u{1fac}"),
        0x1FA5 => Some("\u{1fad}"),
        0x1FA6 => Some("\u{1fae}"),
        0x1FA7 => Some("\u{1faf}"),
        0x1FA8 => Some("\u{1fa8}"),
        0x1FA9 => Some("\u{1fa9}"),
        0x1FAA => Some("\u{1faa}"),
        0x1FAB => Some("\u{1fab}"),
        0x1FAC => Some("\u{1fac}"),
        0x1FAD => Some("\u{1fad}"),
        0x1FAE => Some("\u{1fae}"),
        0x1FAF => Some("\u{1faf}"),
        0x1FB2 => Some("\u{1fba}\u{345}"),
        0x1FB3 => Some("\u{1fbc}"),
        0x1FB4 => Some("\u{386}\u{345}"),
        0x1FB7 => Some("\u{391}\u{342}\u{345}"),
        0x1FBC => Some("\u{1fbc}"),
        0x1FC2 => Some("\u{1fca}\u{345}"),
        0x1FC3 => Some("\u{1fcc}"),
        0x1FC4 => Some("\u{389}\u{345}"),
        0x1FC7 => Some("\u{397}\u{342}\u{345}"),
        0x1FCC => Some("\u{1fcc}"),
        0x1FF2 => Some("\u{1ffa}\u{345}"),
        0x1FF3 => Some("\u{1ffc}"),
        0x1FF4 => Some("\u{38f}\u{345}"),
        0x1FF7 => Some("\u{3a9}\u{342}\u{345}"),
        0x1FFC => Some("\u{1ffc}"),
        0xFB00 => Some("Ff"),
        0xFB01 => Some("Fi"),
        0xFB02 => Some("Fl"),
        0xFB03 => Some("Ffi"),
        0xFB04 => Some("Ffl"),
        0xFB05 => Some("St"),
        0xFB06 => Some("St"),
        0xFB13 => Some("\u{544}\u{576}"),
        0xFB14 => Some("\u{544}\u{565}"),
        0xFB15 => Some("\u{544}\u{56b}"),
        0xFB16 => Some("\u{54e}\u{576}"),
        0xFB17 => Some("\u{544}\u{56d}"),
        _ => None,
    }
}

fn push_tytul(wynik: &mut Tekst, kod: u32) {
    if matches!(kod, 0x10D0..=0x10FA | 0x10FD..=0x10FF) {
        wynik.push_kod(kod);
        return;
    }
    if let Some(wyjatek) = tytul_wyjatek(kod) {
        wynik.push_str(wyjatek);
        return;
    }
    if let Some(c) = char::from_u32(kod) {
        for znak in c.to_uppercase() {
            wynik.push_kod(u32::from(znak));
        }
    } else {
        wynik.push_kod(kod);
    }
}

fn male_litery(tekst: &Tekst) -> Tekst {
    let mut wynik = Tekst::nowy();
    let mut bufor = String::new();
    for &kod in tekst.kody() {
        if let Some(c) = char::from_u32(kod) {
            bufor.push(c);
        } else {
            if !bufor.is_empty() {
                wynik.push_str(&bufor.to_lowercase());
                bufor.clear();
            }
            wynik.push_kod(kod);
        }
    }
    if !bufor.is_empty() {
        wynik.push_str(&bufor.to_lowercase());
    }
    wynik
}

fn kapitalizuj(tekst: &Tekst) -> Tekst {
    let mut wynik = Tekst::nowy();
    let mut iter = tekst.kody().iter().copied();
    let Some(pierwszy) = iter.next() else {
        return wynik;
    };
    push_tytul(&mut wynik, pierwszy);
    let reszta = Tekst::z_kodow(iter.collect());
    wynik.push_tekst(&male_litery(&reszta));
    wynik
}

/// Wynik parsowania jednej wiadomości (w Pythonie dataclass `Wynik`, zamrożony).
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct Wynik<V> {
    /// Nazwy profili w kolejności, bez powtórzeń.
    pub adresaci: Vec<V>,
    /// Adresaci bez koordynatora (tryb „bezpośrednio”, bez karty).
    pub bezposrednio: Vec<V>,
    /// Tekst do wysłania (bez wiodących wzmianek, oczyszczony, przycięty).
    pub tresc: Tekst,
    /// Były wiodące wzmianki (UI: „Do: Web · tylko ta wiadomość”).
    pub wiodace: bool,
    /// pusta_tresc | nieznany:<w> | zarezerwowane:<w> | srodek:<agent> | wielu:<n> | koordynuje:<a,b>.
    pub ostrzezenia: Vec<Tekst>,
}

/// Wartość mapy albo agenta: napis rdzenia lub dowolny obiekt Pythona w wiązaniu.
pub trait Wartosc: Clone {
    /// Błąd operacji (w wiązaniu `PyErr`).
    type Blad;

    /// `a == b` z Pythona (z szybkim sprawdzeniem tożsamości jak list/set w Pythonie).
    fn rowna(&self, inna: &Self) -> Result<bool, Self::Blad>;

    /// `a != b` z Pythona.
    fn rozne(&self, inna: &Self) -> Result<bool, Self::Blad> {
        Ok(!self.rowna(inna)?)
    }

    /// Tekst do ostrzeżeń (`f"...{a}"` z Pythona).
    fn tekst(&self) -> Result<Tekst, Self::Blad>;

    /// Wartość jako napis do `",".join(...)`; dla obiektu spoza str w Pythonie błąd `TypeError`.
    fn napis_do_join(&self) -> Result<Tekst, Self::Blad>;

    /// `agent.removeprefix("jarvo-").capitalize()` z Pythona.
    fn kapitalizuj_po_prefiksie(&self) -> Result<Self, Self::Blad>;

    /// `zloz(x)` dla wartości: `str(x or "")`, NFKD, bez znaków łączących, ł→l, małe litery.
    fn domyslne_zloz(&self) -> Result<Tekst, Self::Blad>;
}

impl Wartosc for Tekst {
    type Blad = ();

    fn rowna(&self, inna: &Self) -> Result<bool, ()> {
        Ok(self == inna)
    }

    fn tekst(&self) -> Result<Tekst, ()> {
        Ok(self.clone())
    }

    fn napis_do_join(&self) -> Result<Tekst, ()> {
        Ok(self.clone())
    }

    fn kapitalizuj_po_prefiksie(&self) -> Result<Self, ()> {
        Ok(Tekst::kapitalizuj_po_prefiksie(self))
    }

    fn domyslne_zloz(&self) -> Result<Tekst, ()> {
        Ok(zloz(self))
    }
}

/// Agent (mapa z Pythona) dla `aliasy_agenta` i `mapa_aliasow`.
pub trait Agent {
    /// Błąd pobrania pola (w wiązaniu `PyErr`).
    type Blad;
    /// Typ wartości pól i map (w wiązaniu obiekt Pythona).
    type Wartosc: Wartosc<Blad = Self::Blad>;

    /// `list(agent.get("aliasy") or []) or [agent.get("handle") or "", agent.get("name") or ""]`.
    fn aliasy_surowe(&self) -> Result<Vec<Self::Wartosc>, Self::Blad>;

    /// `str(agent["name"])`.
    fn nazwa_profilu(&self) -> Result<Tekst, Self::Blad>;

    /// Oryginalny obiekt Pythona do wywołania podmienionej `aliasy_agenta` (None w testach rdzenia).
    fn obiekt(&self) -> Option<Self::Wartosc> {
        None
    }
}

/// Mapa aliasów: `aliasy.get(klucz)` z Pythona; wartość fałszywa jak brak.
pub trait Aliasy {
    /// Błąd pobrania wartości (w wiązaniu `PyErr`).
    type Blad;
    /// Typ wartości mapy (w wiązaniu obiekt Pythona).
    type Wartosc: Wartosc<Blad = Self::Blad>;

    /// `aliasy.get(klucz)`, `None` dla braku albo wartości fałszywej.
    fn pobierz(&self, klucz: &Tekst) -> Result<Option<Self::Wartosc>, Self::Blad>;
}

/// Mapa nazw wyświetlanych agentów: `if nazwy and nazwy.get(agent): return nazwy[agent]`.
pub trait Nazwy {
    /// Błąd pobrania wartości (w wiązaniu `PyErr`).
    type Blad;
    /// Typ wartości mapy (w wiązaniu obiekt Pythona).
    type Wartosc: Wartosc<Blad = Self::Blad>;

    /// `bool(nazwy)`.
    fn prawdziwe(&self) -> Result<bool, Self::Blad>;

    /// `bool(nazwy.get(agent))`.
    fn czy_ma(&self, agent: &Self::Wartosc) -> Result<bool, Self::Blad>;

    /// `nazwy[agent]`.
    fn element(&self, agent: &Self::Wartosc) -> Result<Self::Wartosc, Self::Blad>;
}

fn zawiera<V: Wartosc>(lista: &[V], wartosc: &V) -> Result<bool, V::Blad> {
    for element in lista {
        if element.rowna(wartosc)? {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Otoczenie funkcji: domyślne implementacje w Ruście albo dynamiczne nazwy modułu Pythona w wiązaniu.
pub trait Otoczenie {
    /// Błąd operacji (w wiązaniu `PyErr`).
    type Blad;
    /// Typ wartości map i agentów.
    type Wartosc: Wartosc<Blad = Self::Blad>;
    /// Mapa aliasów.
    type Aliasy: Aliasy<Wartosc = Self::Wartosc, Blad = Self::Blad>;
    /// Mapa nazw wyświetlanych.
    type Nazwy: Nazwy<Wartosc = Self::Wartosc, Blad = Self::Blad>;

    /// `klucz in ZAREZERWOWANE`.
    fn zarezerwowane(&self, klucz: &Tekst) -> Result<bool, Self::Blad> {
        Ok(klucz.do_string().is_some_and(|s| ZAREZERWOWANE.contains(&s.as_str())))
    }

    /// `liczba > WIELU`.
    fn wielu(&self, liczba: usize) -> Result<bool, Self::Blad> {
        Ok(liczba > WIELU)
    }

    /// `zloz(x)` z wartością spoza napisu.
    fn zloz_wartosc(&self, wartosc: &Self::Wartosc) -> Result<Tekst, Self::Blad> {
        wartosc.domyslne_zloz()
    }

    /// `zloz(tekst)`.
    fn zloz_tekst(&self, tekst: &Tekst) -> Result<Tekst, Self::Blad> {
        Ok(zloz(tekst))
    }

    /// `_SLOWO.match(tekst, od)`.
    fn dopasuj_slowo(&self, tekst: &Tekst, od: usize) -> Result<Option<(Tekst, usize)>, Self::Blad> {
        Ok(dopasuj_slowo_kody(tekst.kody(), od))
    }

    /// `_SLOWO.fullmatch(tekst)`.
    fn slowo_pelne(&self, tekst: &Tekst) -> Result<bool, Self::Blad> {
        Ok(slowo_pelne_tekst(tekst))
    }

    /// `_granica_przed(tekst, i)`.
    fn granica_przed(&self, tekst: &Tekst, i: usize) -> Result<bool, Self::Blad> {
        Ok(granica_przed(tekst, i))
    }

    /// `_granica_po(tekst, j)`.
    fn granica_po(&self, tekst: &Tekst, j: usize) -> Result<bool, Self::Blad> {
        Ok(granica_po(tekst, j))
    }

    /// `_nazwa(agent, nazwy)`.
    fn nazwa(&self, agent: &Self::Wartosc, nazwy: Option<&Self::Nazwy>) -> Result<Self::Wartosc, Self::Blad> {
        nazwa(agent, nazwy)
    }

    /// `aliasy_agenta(agent)`.
    fn aliasy_agenta<AG>(&self, agent: &AG) -> Result<Vec<Tekst>, Self::Blad>
    where
        Self: Sized,
        AG: Agent<Wartosc = Self::Wartosc, Blad = Self::Blad>,
    {
        aliasy_agenta(agent, self)
    }

    /// `separator.join(elementy)` z Pythona.
    fn polacz(&self, elementy: &[Self::Wartosc], separator: &Tekst) -> Result<Tekst, Self::Blad> {
        let mut wynik = Tekst::nowy();
        for (indeks, element) in elementy.iter().enumerate() {
            if indeks > 0 {
                wynik.push_tekst(separator);
            }
            wynik.push_tekst(&element.napis_do_join()?);
        }
        Ok(wynik)
    }

    /// `_wzmianki_w_tresci(tresc, aliasy, set(adresaci))`.
    fn wzmianki_w_tresci(
        &self,
        tresc: &Tekst,
        aliasy: &Self::Aliasy,
        adresaci: &[Self::Wartosc],
    ) -> Result<(Tekst, Vec<Self::Wartosc>), Self::Blad>
    where
        Self: Sized,
    {
        wzmianki_w_tresci(tresc, aliasy, |agent| zawiera(adresaci, agent), self)
    }
}

/// Domyślne otoczenie rdzenia (testy i wołania bez Pythona).
pub struct OtoczenieDomyslne<V, A, N> {
    _znacznik: PhantomData<(V, A, N)>,
}

impl<V, A, N> OtoczenieDomyslne<V, A, N> {
    /// Nowe domyślne otoczenie.
    pub fn nowe() -> Self {
        OtoczenieDomyslne { _znacznik: PhantomData }
    }
}

impl<V, A, N> fmt::Debug for OtoczenieDomyslne<V, A, N> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("OtoczenieDomyslne").finish()
    }
}

impl<V, A, N> Otoczenie for OtoczenieDomyslne<V, A, N>
where
    V: Wartosc,
    A: Aliasy<Wartosc = V, Blad = V::Blad>,
    N: Nazwy<Wartosc = V, Blad = V::Blad>,
{
    type Blad = V::Blad;
    type Wartosc = V;
    type Aliasy = A;
    type Nazwy = N;
}

/// Złożone aliasy jednego agenta: pole `aliasy` (fleet.json z hqbuild), inaczej uchwyt i nazwa profilu.
pub fn aliasy_agenta<AG, E>(agent: &AG, env: &E) -> Result<Vec<Tekst>, E::Blad>
where
    AG: Agent<Wartosc = E::Wartosc, Blad = E::Blad>,
    E: Otoczenie,
{
    let surowe = agent.aliasy_surowe()?;
    let mut wynik: Vec<Tekst> = Vec::new();
    for x in surowe {
        let a = env.zloz_wartosc(&x)?;
        if !a.is_empty() && env.slowo_pelne(&a)? && !wynik.contains(&a) {
            wynik.push(a);
        }
    }
    Ok(wynik)
}

/// `{złożony alias: nazwa profilu}` z listy agentów: słowa zarezerwowane nie trafiają do mapy, przy powtórce
/// wygrywa pierwszy agent (walidator nie dopuszcza kolizji we flocie).
pub fn mapa_aliasow<AG, I, E>(agenci: I, env: &E) -> Result<Vec<(Tekst, Tekst)>, E::Blad>
where
    AG: Agent<Wartosc = E::Wartosc, Blad = E::Blad>,
    I: IntoIterator<Item = Result<AG, E::Blad>>,
    E: Otoczenie,
{
    let mut mapa: Vec<(Tekst, Tekst)> = Vec::new();
    for agent in agenci {
        let agent = agent?;
        for alias in env.aliasy_agenta(&agent)? {
            if env.zarezerwowane(&alias)? {
                continue;
            }
            let nazwa = agent.nazwa_profilu()?;
            if !mapa.iter().any(|(klucz, _)| klucz == &alias) {
                mapa.push((alias, nazwa));
            }
        }
    }
    Ok(mapa)
}

/// Nazwa wyświetlana agenta: `nazwy[agent]`, gdy mapa jest niepusta i ma prawdziwą wartość, inaczej
/// `agent.removeprefix("jarvo-").capitalize()`.
pub fn nazwa<V, N>(agent: &V, nazwy: Option<&N>) -> Result<V, V::Blad>
where
    V: Wartosc,
    N: Nazwy<Wartosc = V, Blad = V::Blad>,
{
    if let Some(nazwy) = nazwy
        && nazwy.prawdziwe()?
        && nazwy.czy_ma(agent)?
    {
        return nazwy.element(agent);
    }
    agent.kapitalizuj_po_prefiksie()
}

/// `_granica_przed(tekst, i)`: początek, spacja albo przecinek przed pozycją `i` (indeks znaku).
pub fn granica_przed(tekst: &Tekst, i: usize) -> bool {
    if i == 0 {
        return true;
    }
    let kody = tekst.kody();
    if i > kody.len() {
        return false;
    }
    czy_spacja_kod(kody[i - 1]) || kody[i - 1] == u32::from(',')
}

/// `_granica_po(tekst, j)`: koniec, spacja albo znak z `,:` po pozycji `j` (indeks znaku).
pub fn granica_po(tekst: &Tekst, j: usize) -> bool {
    let kody = tekst.kody();
    if j >= kody.len() {
        return true;
    }
    let kod = kody[j];
    czy_spacja_kod(kod) || kod == u32::from(',') || kod == u32::from(':')
}

/// Treść z `@alias:x` → `@alias: x` (znane aliasy) i lista agentów wspomnianych w środku (`srodek:`).
pub fn wzmianki_w_tresci<E, P>(
    tresc: &Tekst,
    aliasy: &E::Aliasy,
    pomin: P,
    env: &E,
) -> Result<(Tekst, Vec<E::Wartosc>), E::Blad>
where
    E: Otoczenie,
    P: Fn(&E::Wartosc) -> Result<bool, E::Blad>,
{
    let kody = tresc.kody();
    let n = kody.len();
    let mut wyjscie = Tekst::nowy();
    let mut srodek: Vec<E::Wartosc> = Vec::new();
    let mut i = 0usize;
    loop {
        let k = kody[i..].iter().position(|&c| c == u32::from('@')).map(|w| i + w);
        let Some(k) = k else {
            wyjscie.push_kody(&kody[i..]);
            break;
        };
        let dopasowanie = env.dopasuj_slowo(tresc, k + 1)?;
        if let Some((w, koniec)) = dopasowanie
            && env.granica_przed(tresc, k)?
            && env.granica_po(tresc, koniec)?
        {
            let klucz = env.zloz_tekst(&w)?;
            let agent = aliasy.pobierz(&klucz)?;
            let mut j = koniec;
            wyjscie.push_kody(&kody[i..j]);
            if let Some(agent) = agent {
                if !pomin(&agent)? && !zawiera(&srodek, &agent)? {
                    srodek.push(agent.clone());
                }
                if j < n && kody[j] == u32::from(':') && j + 1 < n && !czy_spacja_kod(kody[j + 1]) {
                    wyjscie.push_str(": ");
                    j += 1;
                }
            }
            i = j;
            continue;
        }
        wyjscie.push_kody(&kody[i..=k]);
        i = k + 1;
    }
    Ok((wyjscie, srodek))
}

/// Adresaci i treść jednej wiadomości. Bezstanowe: brak wiodących wzmianek = koordynator wątku.
pub fn parsuj<E>(
    tekst: &Tekst,
    aliasy: &E::Aliasy,
    koordynator: &E::Wartosc,
    nazwy: Option<&E::Nazwy>,
    env: &E,
) -> Result<Wynik<E::Wartosc>, E::Blad>
where
    E: Otoczenie,
{
    let kody = tekst.kody();
    let n = kody.len();
    let mut i = 0usize;
    while i < n && czy_spacja_kod(kody[i]) {
        i += 1;
    }
    let mut agenci: Vec<E::Wartosc> = Vec::new();
    let mut ostrzezenia: Vec<Tekst> = Vec::new();
    let mut reszta_od = 0usize;
    while i < n && kody[i] == u32::from('@') && env.granica_przed(tekst, i)? {
        let Some((w, koniec)) = env.dopasuj_slowo(tekst, i + 1)? else {
            break;
        };
        if !env.granica_po(tekst, koniec)? {
            break;
        }
        let klucz = env.zloz_tekst(&w)?;
        if env.zarezerwowane(&klucz)? {
            let mut ostrz = Tekst::z_str("zarezerwowane:");
            ostrz.push_tekst(&w);
            ostrzezenia.push(ostrz);
            break;
        }
        let Some(agent) = aliasy.pobierz(&klucz)? else {
            let mut ostrz = Tekst::z_str("nieznany:");
            ostrz.push_tekst(&w);
            ostrzezenia.push(ostrz);
            break;
        };
        if !zawiera(&agenci, &agent)? {
            agenci.push(agent);
        }
        let mut j = koniec;
        if j < n && kody[j] == u32::from(':') {
            j += 1;
        }
        while j < n && (kody[j] == u32::from(',') || czy_spacja_kod(kody[j])) {
            j += 1;
        }
        i = j;
        reszta_od = j;
    }
    let wiodace = !agenci.is_empty();
    let tresc_raw = if wiodace {
        Tekst::z_kodow(kody[reszta_od..].to_vec())
    } else {
        tekst.clone()
    };
    let tresc = tresc_raw.trim_spacje();
    let mut adresaci: Vec<E::Wartosc> = if wiodace { agenci } else { vec![koordynator.clone()] };
    let (mut tresc, srodek) = env.wzmianki_w_tresci(&tresc, aliasy, &adresaci)?;
    tresc = tresc.trim_spacje();
    if tresc.is_empty() {
        ostrzezenia.push(Tekst::z_str("pusta_tresc"));
    }
    let ma_koordynatora = zawiera(&adresaci, koordynator)?;
    if ma_koordynatora && adresaci.len() > 1 {
        let mut inni: Vec<E::Wartosc> = Vec::new();
        for a in &adresaci {
            if a.rozne(koordynator)? {
                inni.push(a.clone());
            }
        }
        adresaci = vec![koordynator.clone()];
        if !tresc.is_empty() {
            let mut nazwy_inni: Vec<E::Wartosc> = Vec::with_capacity(inni.len());
            for a in &inni {
                nazwy_inni.push(env.nazwa(a, nazwy)?);
            }
            let lista = env.polacz(&nazwy_inni, &Tekst::z_str(", "))?;
            tresc.push_str("\n\n(Właściciel chce w tym udziału: ");
            tresc.push_tekst(&lista);
            tresc.push_str(".)");
        }
        let lista = env.polacz(&inni, &Tekst::z_str(","))?;
        let mut ostrz = Tekst::z_str("koordynuje:");
        ostrz.push_tekst(&lista);
        ostrzezenia.push(ostrz);
    }
    for a in &srodek {
        if !zawiera(&adresaci, a)? {
            let mut ostrz = Tekst::z_str("srodek:");
            ostrz.push_tekst(&a.tekst()?);
            ostrzezenia.push(ostrz);
        }
    }
    if env.wielu(adresaci.len())? {
        let mut ostrz = Tekst::z_str("wielu:");
        ostrz.push_str(&adresaci.len().to_string());
        ostrzezenia.push(ostrz);
    }
    let mut bezposrednio: Vec<E::Wartosc> = Vec::new();
    for a in &adresaci {
        if a.rozne(koordynator)? {
            bezposrednio.push(a.clone());
        }
    }
    Ok(Wynik {
        adresaci,
        bezposrednio,
        tresc,
        wiodace,
        ostrzezenia,
    })
}

#[cfg(test)]
mod testy {
    use super::*;

    fn t(s: &str) -> Tekst {
        Tekst::z_str(s)
    }

    #[derive(Clone)]
    struct AgentTest {
        aliasy: Option<Vec<String>>,
        handle: String,
        name: String,
    }

    impl Agent for AgentTest {
        type Blad = ();
        type Wartosc = Tekst;

        fn aliasy_surowe(&self) -> Result<Vec<Tekst>, ()> {
            if let Some(aliasy) = &self.aliasy
                && !aliasy.is_empty()
            {
                return Ok(aliasy.iter().map(|x| t(x)).collect());
            }
            Ok(vec![t(&self.handle), t(&self.name)])
        }

        fn nazwa_profilu(&self) -> Result<Tekst, ()> {
            Ok(t(&self.name))
        }
    }

    fn agent(name: &str, handle: &str, aliasy: Option<&[&str]>) -> AgentTest {
        AgentTest {
            aliasy: aliasy.map(|a| a.iter().map(|s| (*s).to_owned()).collect()),
            handle: handle.to_owned(),
            name: name.to_owned(),
        }
    }

    fn agenci_floty() -> Vec<AgentTest> {
        vec![
            agent("jarvo", "jarvo", Some(&["jarvo"])),
            agent("jarvo-sherlock", "sherlock", Some(&["sherlock", "jarvo-sherlock"])),
            agent("jarvo-web", "web", Some(&["web", "jarvo-web"])),
            agent("jarvo-studio", "studio", Some(&["studio", "jarvo-studio"])),
            agent("jarvo-wideo", "wideo", Some(&["wideo", "jarvo-wideo", "wideograf"])),
            agent("jarvo-ads", "ads", Some(&["ads", "jarvo-ads"])),
            agent("jarvo-lowca", "lowca", Some(&["lowca", "jarvo-lowca"])),
            agent("jarvo-mobile", "mobile", Some(&["mobile", "jarvo-mobile", "aplikacje"])),
        ]
    }

    struct AliasyTest(Vec<(Tekst, Tekst)>);

    impl Aliasy for AliasyTest {
        type Blad = ();
        type Wartosc = Tekst;

        fn pobierz(&self, klucz: &Tekst) -> Result<Option<Tekst>, ()> {
            Ok(self
                .0
                .iter()
                .find(|(k, _)| k == klucz)
                .and_then(|(_, v)| if v.is_empty() { None } else { Some(v.clone()) }))
        }
    }

    struct NazwyTest(Vec<(Tekst, Tekst)>);

    impl Nazwy for NazwyTest {
        type Blad = ();
        type Wartosc = Tekst;

        fn prawdziwe(&self) -> Result<bool, ()> {
            Ok(!self.0.is_empty())
        }

        fn czy_ma(&self, agent: &Tekst) -> Result<bool, ()> {
            Ok(self.0.iter().any(|(k, v)| k == agent && !v.is_empty()))
        }

        fn element(&self, agent: &Tekst) -> Result<Tekst, ()> {
            self.0
                .iter()
                .find(|(k, _)| k == agent)
                .map(|(_, v)| v.clone())
                .ok_or(())
        }
    }

    type Env = OtoczenieDomyslne<Tekst, AliasyTest, NazwyTest>;

    fn nazwy(pary: &[(&str, &str)]) -> NazwyTest {
        NazwyTest(pary.iter().map(|(k, v)| (t(k), t(v))).collect())
    }

    fn mapa_floty() -> AliasyTest {
        let agenci = agenci_floty();
        let env = Env::nowe();
        AliasyTest(mapa_aliasow(agenci.iter().cloned().map(Ok), &env).unwrap())
    }

    fn nazwy_floty() -> NazwyTest {
        nazwy(&[
            ("jarvo", "Jarvo"),
            ("jarvo-sherlock", "Sherlock"),
            ("jarvo-web", "Web"),
            ("jarvo-studio", "Studio"),
            ("jarvo-wideo", "Wideograf"),
            ("jarvo-ads", "Ads"),
            ("jarvo-lowca", "Łowca"),
            ("jarvo-mobile", "Aplikacje"),
        ])
    }

    fn wynik(
        adresaci: &[&str],
        bezposrednio: &[&str],
        tresc: &str,
        wiodace: bool,
        ostrzezenia: &[&str],
    ) -> Wynik<Tekst> {
        Wynik {
            adresaci: adresaci.iter().map(|s| t(s)).collect(),
            bezposrednio: bezposrednio.iter().map(|s| t(s)).collect(),
            tresc: t(tresc),
            wiodace,
            ostrzezenia: ostrzezenia.iter().map(|s| t(s)).collect(),
        }
    }

    #[test]
    fn stale_modulu_jak_w_pythonie() {
        assert_eq!(ZNAK_UCHWYTU, r"[\w-]");
        assert_eq!(WZOR_UCHWYTU, r"^[a-z][a-z0-9]{1,15}$");
        assert_eq!(WZOR_SLOWA, r"[\w-]+");
        assert_eq!(KOORDYNATOR, "jarvo");
        assert_eq!(WIELU, 3);
        assert_eq!(
            ZAREZERWOWANE,
            [
                "all", "everyone", "wszyscy", "here", "diff", "staged", "file", "folder", "git", "url"
            ]
        );
    }

    #[test]
    fn zloz_jak_w_pytest() {
        assert_eq!(zloz(&t("ŁÓDŹ Gęś Żółw")), "lodz ges zolw");
        for (wejscie, oczekiwane) in [
            ("Łowca", "lowca"),
            ("Gęś", "ges"),
            ("ŻÓŁW", "zolw"),
            ("Wideograf", "wideograf"),
            ("ﬁ", "fi"),
            ("café", "cafe"),
            ("", ""),
            ("İ", "i"),
            ("Straße", "straße"),
            ("ǳeta", "dzeta"),
        ] {
            assert_eq!(zloz(&t(wejscie)), oczekiwane, "{wejscie}");
        }
        let z_surogatem = Tekst::z_kodow(vec![0x61, 0xD800, 0x62]);
        assert_eq!(zloz(&z_surogatem), z_surogatem);
    }

    #[test]
    fn aliasy_agenta_jak_w_pytest() {
        let env = Env::nowe();
        assert_eq!(
            aliasy_agenta(&agent("a", "", Some(&["all", "Ala"])), &env).unwrap(),
            vec![t("all"), t("ala")]
        );
        assert_eq!(
            aliasy_agenta(&agent("b", "", Some(&["ala", "bob"])), &env).unwrap(),
            vec![t("ala"), t("bob")]
        );
        assert_eq!(
            aliasy_agenta(&agent("c", "cecylia", None), &env).unwrap(),
            vec![t("cecylia"), t("c")]
        );
        assert_eq!(
            aliasy_agenta(&agent("d", "", Some(&["Zły Uchwyt", "Łowca", "", "--"])), &env).unwrap(),
            vec![t("lowca"), t("--")]
        );
        assert_eq!(
            aliasy_agenta(&agent("N", "H", Some(&[])), &env).unwrap(),
            vec![t("h"), t("n")]
        );
        assert_eq!(aliasy_agenta(&agent("", "", None), &env).unwrap(), Vec::<Tekst>::new());
        assert_eq!(
            aliasy_agenta(&agent("g", "", Some(&["a", "A", "á", "b"])), &env).unwrap(),
            vec![t("a"), t("b")]
        );
    }

    #[test]
    fn mapa_aliasow_jak_w_pytest() {
        let env = Env::nowe();
        let agenci = [
            agent("a", "", Some(&["all", "Ala"])),
            agent("b", "", Some(&["ala", "bob"])),
            agent("c", "cecylia", None),
        ];
        let mapa = mapa_aliasow(agenci.iter().cloned().map(Ok), &env).unwrap();
        assert_eq!(
            mapa,
            vec![
                (t("ala"), t("a")),
                (t("bob"), t("b")),
                (t("cecylia"), t("c")),
                (t("c"), t("c")),
            ]
        );
        let flota = agenci_floty();
        let mapa = mapa_aliasow(flota.iter().cloned().map(Ok), &env).unwrap();
        assert!(mapa.contains(&(t("wideograf"), t("jarvo-wideo"))));
        assert!(mapa.contains(&(t("lowca"), t("jarvo-lowca"))));
        assert!(mapa.contains(&(t("aplikacje"), t("jarvo-mobile"))));
        assert!(!mapa.iter().any(|(alias, _)| alias == "all"));
    }

    #[test]
    fn parsuj_jak_w_wektorach_pytest() {
        let env = Env::nowe();
        let mapa = mapa_floty();
        let nazwy_mapy = nazwy_floty();
        let puste = NazwyTest(Vec::new());
        let p = |tekst: &str| parsuj(&t(tekst), &mapa, &t(KOORDYNATOR), Some(&nazwy_mapy), &env).unwrap();
        let p_bez = |tekst: &str| parsuj(&t(tekst), &mapa, &t(KOORDYNATOR), Some(&puste), &env).unwrap();

        assert_eq!(p_bez("Zrób stronę"), wynik(&["jarvo"], &[], "Zrób stronę", false, &[]));
        assert_eq!(
            p_bez("@web popraw stopkę"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw stopkę", true, &[])
        );
        assert_eq!(
            p_bez("@Web, @studio: zróbcie baner"),
            wynik(
                &["jarvo-web", "jarvo-studio"],
                &["jarvo-web", "jarvo-studio"],
                "zróbcie baner",
                true,
                &[]
            )
        );
        assert_eq!(
            p_bez("@łowca znajdź 10 firm"),
            wynik(&["jarvo-lowca"], &["jarvo-lowca"], "znajdź 10 firm", true, &[])
        );
        assert_eq!(
            p_bez("@lowca @Łowca sprawdź"),
            wynik(&["jarvo-lowca"], &["jarvo-lowca"], "sprawdź", true, &[])
        );
        assert_eq!(
            p_bez("Napisz do jan@web.pl"),
            wynik(&["jarvo"], &[], "Napisz do jan@web.pl", false, &[])
        );
        assert_eq!(
            p_bez("Zapytaj @web o stopkę"),
            wynik(&["jarvo"], &[], "Zapytaj @web o stopkę", false, &["srodek:jarvo-web"])
        );
        assert_eq!(
            p_bez("@file:src/a.py co tu jest"),
            wynik(
                &["jarvo"],
                &[],
                "@file:src/a.py co tu jest",
                false,
                &["zarezerwowane:file"]
            )
        );
        assert_eq!(
            p_bez("@nieznany zrób"),
            wynik(&["jarvo"], &[], "@nieznany zrób", false, &["nieznany:nieznany"])
        );
        assert_eq!(
            p_bez("@web"),
            wynik(&["jarvo-web"], &["jarvo-web"], "", true, &["pusta_tresc"])
        );
        assert_eq!(
            p_bez("   @web   zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@jarvo-web zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@wideograf zmontuj"),
            wynik(&["jarvo-wideo"], &["jarvo-wideo"], "zmontuj", true, &[])
        );
        assert_eq!(
            p_bez("@aplikacje zbuduj"),
            wynik(&["jarvo-mobile"], &["jarvo-mobile"], "zbuduj", true, &[])
        );
        assert_eq!(
            p_bez("@web:popraw"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw", true, &[])
        );
        assert_eq!(p_bez("@jarvo zaplanuj"), wynik(&["jarvo"], &[], "zaplanuj", true, &[]));
        assert_eq!(
            p("@jarvo @web zróbcie"),
            wynik(
                &["jarvo"],
                &[],
                "zróbcie\n\n(Właściciel chce w tym udziału: Web.)",
                true,
                &["koordynuje:jarvo-web"]
            )
        );
        assert_eq!(
            p_bez("@all zrób"),
            wynik(&["jarvo"], &[], "@all zrób", false, &["zarezerwowane:all"])
        );
        assert_eq!(
            p_bez("@web\nzrób to"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób to", true, &[])
        );
        assert_eq!(
            p_bez("@WEB zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(
            p_bez("@web,zrób"),
            wynik(&["jarvo-web"], &["jarvo-web"], "zrób", true, &[])
        );
        assert_eq!(p_bez("(@web) zrób"), wynik(&["jarvo"], &[], "(@web) zrób", false, &[]));
        assert_eq!(
            p_bez("@web @nieznany zrób"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "@nieznany zrób",
                true,
                &["nieznany:nieznany"]
            )
        );
        assert_eq!(
            p_bez("@web.pl jest fajne"),
            wynik(&["jarvo"], &[], "@web.pl jest fajne", false, &[])
        );
        assert_eq!(
            p_bez("@web sprawdź @studio:baner"),
            wynik(
                &["jarvo-web"],
                &["jarvo-web"],
                "sprawdź @studio: baner",
                true,
                &["srodek:jarvo-studio"]
            )
        );
        assert_eq!(p_bez("＠web zrób"), wynik(&["jarvo"], &[], "＠web zrób", false, &[]));
        assert_eq!(
            p_bez("@web @studio @ads @lowca zróbcie"),
            wynik(
                &["jarvo-web", "jarvo-studio", "jarvo-ads", "jarvo-lowca"],
                &["jarvo-web", "jarvo-studio", "jarvo-ads", "jarvo-lowca"],
                "zróbcie",
                true,
                &["wielu:4"]
            )
        );
        assert_eq!(p_bez("@jarvo"), wynik(&["jarvo"], &[], "", true, &["pusta_tresc"]));
        assert_eq!(
            p_bez("@web popraw, @web:sprawdź"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw, @web: sprawdź", true, &[])
        );
        assert_eq!(
            p_bez("@file:x @web zrób"),
            wynik(
                &["jarvo"],
                &[],
                "@file:x @web zrób",
                false,
                &["zarezerwowane:file", "srodek:jarvo-web"]
            )
        );

        // W2: parser bez stanu, po @web następna wiadomość bez @ idzie do koordynatora.
        assert_eq!(
            p_bez("@web popraw"),
            wynik(&["jarvo-web"], &["jarvo-web"], "popraw", true, &[])
        );
        assert_eq!(p_bez("zrób"), wynik(&["jarvo"], &[], "zrób", false, &[]));
        assert_eq!(
            p_bez("@studio zrób"),
            wynik(&["jarvo-studio"], &["jarvo-studio"], "zrób", true, &[])
        );

        // Wektor 32: agent właściciela z agenci.json dochodzi do mapy aliasów.
        let mut agenci = agenci_floty();
        agenci.push(agent("wlasny-nowyagent", "nowyagent", None));
        let mapa2 = AliasyTest(mapa_aliasow(agenci.iter().cloned().map(Ok), &env).unwrap());
        assert_eq!(
            parsuj(&t("@nowyagent zrób"), &mapa2, &t(KOORDYNATOR), Some(&puste), &env).unwrap(),
            wynik(&["wlasny-nowyagent"], &["wlasny-nowyagent"], "zrób", true, &[])
        );

        // Wektor 33: koordynator wątku testowego E2E.
        let mut agenci = agenci_floty();
        agenci.push(agent("test-e2e-a", "teste2ea", None));
        agenci.push(agent("test-e2e-j", "teste2ej", None));
        let mapa_e2e = AliasyTest(mapa_aliasow(agenci.iter().cloned().map(Ok), &env).unwrap());
        let nazwy_e2e = nazwy(&[("jarvo", "Jarvo"), ("test-e2e-a", "Test A"), ("test-e2e-j", "Test J")]);
        assert_eq!(
            parsuj(&t("@teste2ea ala"), &mapa_e2e, &t("test-e2e-j"), Some(&nazwy_e2e), &env).unwrap(),
            wynik(&["test-e2e-a"], &["test-e2e-a"], "ala", true, &[])
        );
        assert_eq!(
            parsuj(&t("dalej"), &mapa_e2e, &t("test-e2e-j"), Some(&nazwy_e2e), &env).unwrap(),
            wynik(&["test-e2e-j"], &[], "dalej", false, &[])
        );
        assert_eq!(
            parsuj(
                &t("@teste2ej @teste2ea razem"),
                &mapa_e2e,
                &t("test-e2e-j"),
                Some(&nazwy_e2e),
                &env
            )
            .unwrap(),
            wynik(
                &["test-e2e-j"],
                &[],
                "razem\n\n(Właściciel chce w tym udziału: Test A.)",
                true,
                &["koordynuje:test-e2e-a"]
            )
        );

        let z_surogatem = Tekst::z_kodow(vec![
            u32::from('@'),
            u32::from('w'),
            u32::from('e'),
            u32::from('b'),
            u32::from(' '),
            0xD800,
        ]);
        assert_eq!(
            parsuj(&z_surogatem, &mapa, &t(KOORDYNATOR), Some(&puste), &env).unwrap(),
            Wynik {
                adresaci: vec![t("jarvo-web")],
                bezposrednio: vec![t("jarvo-web")],
                tresc: Tekst::z_kodow(vec![0xD800]),
                wiodace: true,
                ostrzezenia: Vec::new(),
            }
        );
    }

    #[test]
    fn granice_i_nazwa_jak_w_pythonie() {
        assert!(granica_przed(&t("abc"), 0));
        assert!(!granica_przed(&t("abc"), 1));
        assert!(!granica_przed(&t("abc"), 2));
        assert!(granica_przed(&t("a b"), 2));
        assert!(granica_przed(&t("a,b"), 2));
        assert!(granica_po(&t("abc"), 3));
        assert!(!granica_po(&t("abc"), 0));
        assert!(granica_po(&t("a b"), 1));
        assert!(granica_po(&t("a,b"), 1));
        assert!(granica_po(&t("a:b"), 1));

        let puste = NazwyTest(Vec::new());
        let mapa = nazwy(&[("jarvo-web", "Web"), ("test-e2e-a", "")]);
        assert_eq!(nazwa(&t("jarvo-web"), Some(&puste)).unwrap(), "Web");
        assert_eq!(nazwa(&t("jarvo-web"), None::<&NazwyTest>).unwrap(), "Web");
        assert_eq!(nazwa(&t("jarvo-web"), Some(&mapa)).unwrap(), "Web");
        assert_eq!(nazwa(&t("test-e2e-a"), Some(&mapa)).unwrap(), "Test-e2e-a");
        assert_eq!(nazwa(&t("JARVO-WEB"), None::<&NazwyTest>).unwrap(), "Jarvo-web");
        assert_eq!(nazwa(&t("jarvo-"), None::<&NazwyTest>).unwrap(), "");
        assert_eq!(nazwa(&t("Łowca"), None::<&NazwyTest>).unwrap(), "Łowca");
        assert_eq!(t("ßeta").kapitalizuj_po_prefiksie(), "Sseta");
        assert_eq!(t("jarvo-ßeta").kapitalizuj_po_prefiksie(), "Sseta");
        assert_eq!(t("ǳeta").kapitalizuj_po_prefiksie(), "ǲeta");
        assert_eq!(t("Ǆeta").kapitalizuj_po_prefiksie(), "ǅeta");
        assert_eq!(t("ǅeta").kapitalizuj_po_prefiksie(), "ǅeta");
        let z_surogatem = Tekst::z_kodow(vec![0xDF, 0xD800]);
        assert_eq!(
            Tekst::z_kodow(vec![u32::from('S'), u32::from('s'), 0xD800]),
            z_surogatem.kapitalizuj_po_prefiksie()
        );
    }

    #[test]
    fn wzmianki_w_tresci_poprawia_i_ostrzega() {
        let env = Env::nowe();
        let mapa = mapa_floty();
        let (tresc, srodek) = wzmianki_w_tresci(
            &t("sprawdź @studio:baner"),
            &mapa,
            |agent| Ok::<bool, ()>(agent == &t("jarvo-web")),
            &env,
        )
        .unwrap();
        assert_eq!(tresc, "sprawdź @studio: baner");
        assert_eq!(srodek, vec![t("jarvo-studio")]);

        let (tresc, srodek) = wzmianki_w_tresci(
            &t("@file:x @web zrób"),
            &mapa,
            |agent| Ok::<bool, ()>(agent == &t("jarvo")),
            &env,
        )
        .unwrap();
        assert_eq!(tresc, "@file:x @web zrób");
        assert_eq!(srodek, vec![t("jarvo-web")]);

        for (wejscie, oczekiwane, oczekiwany_srodek) in [
            ("jan@web.pl", "jan@web.pl", Vec::new()),
            ("(@web)", "(@web)", Vec::new()),
            ("@web:popraw", "@web: popraw", vec![t("jarvo-web")]),
            ("@web: @web", "@web: @web", vec![t("jarvo-web")]),
        ] {
            let (tresc, srodek) = wzmianki_w_tresci(&t(wejscie), &mapa, |_agent| Ok::<bool, ()>(false), &env).unwrap();
            assert_eq!(tresc, oczekiwane, "{wejscie}");
            assert_eq!(srodek, oczekiwany_srodek, "{wejscie}");
        }
    }
}
