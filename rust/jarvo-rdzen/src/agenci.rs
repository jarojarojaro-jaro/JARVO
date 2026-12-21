//! Agenci właściciela: `jarvo agent nowy|lista|wdroz` i ta sama droga z panelu i z rozmowy z Jarvem.
//!
//! Logika bez Pythona: wpisy `fleet.yaml` w `<dane>/jarvo/agenci`, `SOUL.md` agenta, stan wdrożenia
//! (`<dane>/jarvo/state/agenci-wdrozenie.json`), prośba o wdrożenie (`<dane>/jarvo/state/agenci-request`) oraz
//! wdrożenie floty z czekaniem na koniec pracy agentów. Zależności z innych modułów Jarva (`aktualizacja`,
//! `wiedza_cli`, `instalator`, `odinstalowanie`) przychodzą przez interfejs zwrotny: wiązanie Pythona woła
//! prawdziwych sąsiadów z umowy.

use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};

use chrono::{Local, TimeZone};
use serde_json::{Map, Number, Value};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::przenosne::{self, Kodowanie};
use crate::sciezki::Uklad;
use crate::srodowisko;
use crate::system;

/// Katalog agentów właściciela w `<dane>/jarvo`.
pub const KATALOG: &str = "agenci";
/// Prośba o wdrożenie dla pomocnika aktualizacji, względem `<dane>/jarvo`.
pub const PROSBA: [&str; 2] = ["state", "agenci-request"];
/// Ostatnie wdrożenie agentów właściciela, względem `<dane>/jarvo`.
pub const STAN: [&str; 2] = ["state", "agenci-wdrozenie.json"];
/// Wyjście wdrożenia uruchomionego przez pomocnika, względem `<logi>`.
pub const LOG: &str = "agenci-wdrozenie.log";
/// Najdłuższa nazwa agenta.
pub const NAZWA_MAKS: usize = 40;
/// Najdłuższy opis roli.
pub const ROLA_MAKS: usize = 200;
/// Najdłuższa instrukcja agenta.
pub const INSTRUKCJA_MAKS: usize = 60_000;
/// Odstęp między sprawdzeniami, czy agenci skończyli pracę.
pub const CZEKAJ_S: f64 = 30.0;
/// Najdłuższe czekanie na koniec pracy agentów.
pub const CZEKAJ_MAKS_S: f64 = 6.0 * 3600.0;
/// Znacznik protokołu floty w `SOUL.md`.
pub const ZNACZNIK: &str = "<!-- Jarvo:PROTOCOL -->";
/// Nagłówek pliku `fleet.yaml` z komentarzem i opisem formatu.
pub const NAGLOWEK: &str = "# Agenci właściciela (jarvo agent nowy, panel: Ustawienia › Zespół › Nowy agent). Plik pisze Jarvo:\n# JSON, który jest też poprawnym YAML (scripts/fleetlib.py wlasni_agenci). Usunięcie wpisu = agent znika\n# przy następnym wdrożeniu (jego dane w <dane>/profiles zostają).\n";
/// Słowa zajęte w rozmowie poza nazwami floty z buildu.
pub const ZAREZERWOWANE: [&str; 8] = ["jarvo", "wszyscy", "all", "ja", "ty", "agent", "agenci", "flota"];

/// Zły wpis nowego agenta: komunikat po polsku (`pl`) i angielsku (`en`) dla panelu i terminala.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladAgenta {
    pub pl: String,
    pub en: String,
    pub kod: String,
}

impl BladAgenta {
    /// Błąd z domyślnym kodem `zle_dane`.
    pub fn nowy(pl: impl Into<String>, en: impl Into<String>) -> Self {
        Self::z_kodem(pl, en, "zle_dane")
    }

    /// Błąd z podanym kodem (`zajete` dla zajętej nazwy).
    pub fn z_kodem(pl: impl Into<String>, en: impl Into<String>, kod: impl Into<String>) -> Self {
        BladAgenta {
            pl: pl.into(),
            en: en.into(),
            kod: kod.into(),
        }
    }
}

impl fmt::Display for BladAgenta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.pl)
    }
}

impl std::error::Error for BladAgenta {}

/// Rodzaje wyjątków z sąsiadów Pythona potrzebne w logice wdrożenia i poleceń.
pub trait BladWywolania {
    /// Czy wyjątek jest `aktualizacja.BladAktualizacji` (łapany w pętli czekania).
    fn czy_blad_aktualizacji(&self) -> bool;
    /// Czy wyjątek jest `Exception` (łapany przez `except Exception`), a nie `BaseException`.
    fn czy_wyjatek(&self) -> bool;
    /// Czy wyjątek jest `OSError` (łapany przez `except OSError`).
    fn czy_oserror(&self) -> bool;
    /// `str(e)`.
    fn tekst(&self) -> String;
    /// `e.strerror or e` dla `OSError`.
    fn oserror_tekst(&self) -> String;
    /// `f"{type(e).__name__}: {str(e)[-400:]}"`.
    fn opis_wyjatku(&self) -> String;
}

/// Błąd wywołania `wiedza_cli.wdroz_flote` rozdzielony na łapany wyjątek i przerwanie.
#[derive(Debug)]
pub enum BladFlote<E> {
    Wyjatek(E),
    Przerwanie(E),
}

/// Wynik `wiedza_cli.wdroz_flote`: zainstalowani agenci i zrestartowane usługi.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WynikWdrozenia {
    pub agenci: Vec<String>,
    pub zrestartowane: Vec<String>,
}

/// Zależności `wdroz` (aktualizacja i wiedza_cli) dostarczane przez wiązanie.
pub trait ZaleznosciWdrozenia {
    type Blad: From<Blad> + BladWywolania;
    fn karty_w_toku(&mut self, u: &Uklad) -> Result<Vec<String>, Self::Blad>;
    fn wdroz_flote(&mut self, u: &Uklad) -> Result<WynikWdrozenia, BladFlote<Self::Blad>>;
    fn log(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn czekaj(&mut self, sekundy: f64) -> Result<(), Self::Blad>;
    fn zegar(&mut self) -> Result<f64, Self::Blad>;
    fn teraz(&mut self) -> Result<f64, Self::Blad>;
    fn zamek(&mut self) -> Result<String, Self::Blad>;
    /// `_zapisz_stan`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn zapisz_stan(&mut self, u: &Uklad, pola: &[(&str, Value)]) -> Result<Value, Self::Blad> {
        let teraz = self.teraz()?;
        crate::agenci::zapisz_stan(u, pola, teraz).map_err(Self::Blad::from)
    }
    /// `lista`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn lista(&mut self, u: &Uklad) -> Result<Vec<Value>, Self::Blad> {
        crate::agenci::lista(u).map_err(Self::Blad::from)
    }
    /// `prosba`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn prosba(&mut self, u: &Uklad) -> Result<bool, Self::Blad> {
        Ok(crate::agenci::prosba(u))
    }
}

/// Błąd uruchomienia procesu w tle rozdzielony na `OSError` i inne wyjątki.
#[derive(Debug)]
pub enum BladTla<E> {
    OsError(String),
    Inne(E),
}

/// Zależności `uruchom_w_tle` (aktualizacja, instalator, odinstalowanie i `ot`).
pub trait Tlo {
    type Blad: From<Blad> + BladWywolania;
    fn uruchom(&mut self, u: &Uklad, log: &Path) -> Result<Option<i32>, BladTla<Self::Blad>>;
    fn teraz(&mut self) -> Result<f64, Self::Blad>;
    /// `_zapisz_stan`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn zapisz_stan(&mut self, u: &Uklad, pola: &[(&str, Value)]) -> Result<Value, Self::Blad> {
        let teraz = self.teraz()?;
        crate::agenci::zapisz_stan(u, pola, teraz).map_err(Self::Blad::from)
    }
}

/// Błąd `_instrukcja` rozdzielony na `OSError` i inne wyjątki.
#[derive(Debug)]
pub enum BladInstrukcji<E> {
    OsError(String),
    Inne(E),
}

/// Zależności poleceń `jarvo agent nowy|lista`: wejście, wyjście, zegar i wdrożenie.
pub trait SrodowiskoPolecenia {
    type Blad: From<Blad> + BladWywolania;
    fn instrukcja(&mut self, zrodlo: Option<&str>) -> Result<String, BladInstrukcji<Self::Blad>>;
    fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn wypisz_blad(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    fn hermes_home(&mut self) -> Result<Option<String>, Self::Blad>;
    fn teraz(&mut self) -> Result<f64, Self::Blad>;
    fn wdroz(&mut self, u: &Uklad) -> Result<i32, Self::Blad>;
    /// `nowy`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn nowy(
        &mut self,
        u: &Uklad,
        nazwa: &str,
        rola: &str,
        instrukcja: &str,
    ) -> Result<Value, BladNowego<Self::Blad>> {
        let mut zegar = || self.teraz();
        crate::agenci::nowy(u, nazwa, rola, instrukcja, &mut zegar)
    }
    /// `zlec_wdrozenie`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn zlec_wdrozenie(&mut self, u: &Uklad) -> Result<(), Self::Blad> {
        let mut czas = || self.teraz();
        crate::agenci::zlec_wdrozenie(u, &mut czas).map(|_| ())
    }
    /// `str(katalog(u))`: domyślnie rdzeń, wiązanie Pythona woła atrybut modułu `jarvo.agenci`.
    fn katalog_tekst(&mut self, u: &Uklad) -> Result<String, Self::Blad> {
        Ok(tekst_sciezki(&crate::agenci::katalog(u)))
    }
}

/// Zależności `polecenie_lista`: lista agentów, stan wdrożenia, prośba i wyjście.
pub trait ZaleznosciListy {
    type Blad: From<Blad>;
    fn lista(&mut self, u: &Uklad) -> Result<Vec<Value>, Self::Blad> {
        crate::agenci::lista(u).map_err(Self::Blad::from)
    }
    fn stan(&mut self, u: &Uklad) -> Result<Value, Self::Blad> {
        Ok(crate::agenci::stan(u))
    }
    fn prosba(&mut self, u: &Uklad) -> Result<Value, Self::Blad> {
        Ok(Value::Bool(crate::agenci::prosba(u)))
    }
    fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad>;
}

/// Błąd `nowy`: zły wpis, błąd rdzenia albo błąd zegara.
#[derive(Debug)]
pub enum BladNowego<E> {
    Agenta(BladAgenta),
    Rdzen(Blad),
    Wywolanie(E),
}

/// Wynik wewnętrzny bloku wdrożenia.
enum BladTry<E> {
    Wyjatek(E),
    Przerwanie(E),
}

fn wartosc_str(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn sciezka_w(u: &Uklad, elementy: &[&str]) -> PathBuf {
    let mut p = u.jarvo_dane();
    for element in elementy {
        p.push(element);
    }
    system::pathlib(p.as_os_str())
}

fn tekst_sciezki(p: &Path) -> String {
    system::pathlib(p.as_os_str()).to_string_lossy().into_owned()
}

/// „Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków).
pub fn zloz(s: &str) -> String {
    let bez_znakow: String = s
        .nfkd()
        .filter(|z| {
            !matches!(
                get_general_category(*z),
                GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::EnclosingMark
            )
        })
        .collect();
    bez_znakow.replace('ł', "l").replace('Ł', "L").to_lowercase()
}

/// „Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków).
pub fn slug(nazwa: &str) -> String {
    let z = zloz(nazwa);
    let mut wynik = String::new();
    let mut separator = false;
    for c in z.chars() {
        if c.is_ascii_lowercase() || c.is_ascii_digit() {
            if separator && !wynik.is_empty() {
                wynik.push('-');
            }
            separator = false;
            wynik.push(c);
        } else {
            separator = true;
        }
    }
    let bez = wynik.trim_matches('-');
    let przyciete: String = bez.chars().take(30).collect();
    przyciete.trim_matches('-').to_owned()
}

/// `<dane>/jarvo/agenci`.
pub fn katalog(u: &Uklad) -> PathBuf {
    sciezka_w(u, &[KATALOG])
}

/// Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml` (pusta lista bez pliku albo przy złej treści).
pub fn lista(u: &Uklad) -> Result<Vec<Value>, Blad> {
    let plik = sciezka_w(u, &[KATALOG, "fleet.yaml"]);
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Ok(Vec::new()),
    };
    let linie: Vec<&str> = splitlines_py(&tekst)
        .into_iter()
        .filter(|x| !x.trim_start_matches(system::py_isspace).starts_with('#'))
        .collect();
    let tresc = if linie.is_empty() {
        "{}".to_owned()
    } else {
        linie.join("\n")
    };
    let dane: Value = match serde_json::from_str(&tresc) {
        Ok(dane) => dane,
        Err(_) => return Ok(Vec::new()),
    };
    let Value::Object(mapa) = dane else {
        return Ok(Vec::new());
    };
    let Some(agenci) = mapa.get("agents") else {
        return Ok(Vec::new());
    };
    if !prawdziwa(agenci) {
        return Ok(Vec::new());
    }
    match agenci {
        Value::Array(lista) => Ok(lista.iter().filter(|a| a.is_object()).cloned().collect()),
        Value::String(_) | Value::Object(_) => Ok(Vec::new()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn dodaj_zlozona(slowa: &mut HashSet<String>, wartosc: &Value) {
    if prawdziwa(wartosc) {
        slowa.insert(zloz(&tekst_pythona(wartosc)));
    }
}

fn dodaj_aliasy(slowa: &mut HashSet<String>, aliasy: &Value) -> Result<(), Blad> {
    if !prawdziwa(aliasy) {
        return Ok(());
    }
    match aliasy {
        Value::Array(lista) => {
            for x in lista {
                dodaj_zlozona(slowa, x);
            }
        }
        Value::String(s) => {
            for z in s.chars() {
                slowa.insert(zloz(&z.to_string()));
            }
        }
        Value::Object(mapa) => {
            for k in mapa.keys() {
                slowa.insert(zloz(k));
            }
        }
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("Value after * must be an iterable, not {}", typ_pythona(inne)),
            ));
        }
    }
    Ok(())
}

/// Nazwy, uchwyty i aliasy floty z ostatniego buildu (fleet.json panelu) i agentów właściciela, złożone (zloz).
pub fn zajete(u: &Uklad) -> Result<HashSet<String>, Blad> {
    let flota_plik = system::pathlib(
        u.build
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json")
            .as_os_str(),
    );
    let flota = srodowisko::wczytaj_json(&flota_plik);
    let mut slowa: HashSet<String> = ZAREZERWOWANE.iter().map(|s| (*s).to_owned()).collect();
    if let Value::Object(mapa) = &flota
        && let Some(agenci) = mapa.get("agents")
        && prawdziwa(agenci)
    {
        match agenci {
            Value::Array(lista) => {
                for a in lista {
                    let Value::Object(wpis) = a else {
                        continue;
                    };
                    for klucz in ["name", "handle", "short"] {
                        if let Some(v) = wpis.get(klucz) {
                            dodaj_zlozona(&mut slowa, v);
                        }
                    }
                    if let Some(aliasy) = wpis.get("aliasy") {
                        dodaj_aliasy(&mut slowa, aliasy)?;
                    }
                }
            }
            Value::String(_) | Value::Object(_) => {}
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        }
    }
    for a in lista(u)? {
        if let Value::Object(wpis) = a {
            for klucz in ["name", "handle", "hq_short"] {
                if let Some(v) = wpis.get(klucz) {
                    dodaj_zlozona(&mut slowa, v);
                }
            }
        }
    }
    Ok(slowa)
}

/// Jedna linia tekstu: `str(tekst or "")` z odstępami złożonymi do jednej spacji.
pub fn jedna_linia(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

/// `SOUL.md` agenta: kim jest, rola, instrukcja właściciela i znacznik protokołu floty.
pub fn soul(nazwa: &str, rola: &str, instrukcja: &str) -> String {
    let instrukcja = system::py_strip(&instrukcja.replace(ZNACZNIK, "")).to_owned();
    let mut czesci: Vec<String> = vec![
        format!("# {nazwa}"),
        String::new(),
        format!(
            "Jestem {nazwa}, agent we flocie Jarva. Moja rola: {rola}. Szefem jest @@WLASCICIEL@@: daje cel i ma \
             ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania, a pracę innych agentów zamawiam przez niego."
        ),
        String::new(),
        "## Głos".to_owned(),
        "Piszę w języku rozmówcy, krótko i konkretnie: najpierw wynik, potem szczegóły. Nie zgaduję faktów; czego \
         nie wiem, sprawdzam albo mówię wprost."
            .to_owned(),
        String::new(),
    ];
    if !instrukcja.is_empty() {
        czesci.push("## Instrukcja od @@WLASCICIEL_D@@".to_owned());
        czesci.push(String::new());
        czesci.push(instrukcja);
        czesci.push(String::new());
    }
    czesci.push(ZNACZNIK.to_owned());
    czesci.push(String::new());
    czesci.join("\n")
}

fn format_czas(sekundy: f64) -> String {
    let sekundy = sekundy.floor() as i64;
    if let Some(czas) = Local.timestamp_opt(sekundy, 0).single() {
        return czas.format("%Y-%m-%d %H:%M").to_string();
    }
    if let Some(czas) = Local.timestamp_opt(sekundy, 0).earliest() {
        return czas.format("%Y-%m-%d %H:%M").to_string();
    }
    chrono::Utc
        .timestamp_opt(sekundy, 0)
        .single()
        .map(|czas| czas.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Zapis nowego agenta właściciela (`SOUL.md`, potem wpis w `fleet.yaml`); zwraca wpis.
pub fn nowy<E>(
    u: &Uklad,
    nazwa: &str,
    rola: &str,
    instrukcja: &str,
    zegar: &mut dyn FnMut() -> Result<f64, E>,
) -> Result<Value, BladNowego<E>> {
    let nazwa = jedna_linia(nazwa);
    let rola = jedna_linia(rola);
    let instrukcja = system::py_strip(&instrukcja.replace("\r\n", "\n")).to_owned();
    let s = slug(&nazwa);
    if !(2..=NAZWA_MAKS).contains(&nazwa.chars().count()) || s.chars().count() < 2 {
        return Err(BladNowego::Agenta(BladAgenta::nowy(
            format!("Nazwa agenta: od 2 do {NAZWA_MAKS} znaków, w tym co najmniej dwie litery albo cyfry."),
            format!("Agent name: 2 to {NAZWA_MAKS} characters, with at least two letters or digits."),
        )));
    }
    if !(3..=ROLA_MAKS).contains(&rola.chars().count()) {
        return Err(BladNowego::Agenta(BladAgenta::nowy(
            format!("Opis roli: od 3 do {ROLA_MAKS} znaków, jednym zdaniem."),
            format!("Role: 3 to {ROLA_MAKS} characters, one sentence."),
        )));
    }
    if instrukcja.chars().count() > INSTRUKCJA_MAKS {
        let tys = INSTRUKCJA_MAKS / 1000;
        return Err(BladNowego::Agenta(BladAgenta::nowy(
            format!("Instrukcja jest za długa (najwyżej {tys} tys. znaków)."),
            format!("The instructions are too long (at most {tys}k characters)."),
        )));
    }
    let imie = format!("jarvo-{s}");
    let uchwyt: String = s.replace('-', "").chars().take(20).collect();
    let zajete = zajete(u).map_err(BladNowego::Rdzen)?;
    let moje = [imie.clone(), s.clone(), uchwyt.clone(), zloz(&nazwa)];
    if moje.iter().any(|x| zajete.contains(x)) {
        return Err(BladNowego::Agenta(BladAgenta::z_kodem(
            format!("Agent o nazwie „{nazwa}” już jest we flocie. Wybierz inną nazwę."),
            format!("An agent named “{nazwa}” is already in the fleet. Pick another name."),
            "zajete",
        )));
    }
    let czas = zegar().map_err(BladNowego::Wywolanie)?;
    let utworzony = format_czas(czas);
    let mut en = Map::new();
    en.insert("title".into(), wartosc_str(&nazwa));
    en.insert("rola".into(), wartosc_str(&rola));
    en.insert("description".into(), wartosc_str(&rola));
    let mut wpis = Map::new();
    wpis.insert("name".into(), wartosc_str(&imie));
    wpis.insert("title".into(), wartosc_str(&nazwa));
    wpis.insert("hq_short".into(), wartosc_str(&nazwa));
    wpis.insert("hq_label".into(), wartosc_str(&nazwa));
    wpis.insert("handle".into(), wartosc_str(&uchwyt));
    wpis.insert("rola".into(), wartosc_str(&rola));
    wpis.insert("description".into(), wartosc_str(&rola));
    wpis.insert("oddaj_gdy".into(), wartosc_str(&rola));
    wpis.insert("model_tier".into(), wartosc_str("strong"));
    wpis.insert("delegation_tier".into(), wartosc_str("fast"));
    wpis.insert("autonomy_max".into(), wartosc_str("A1"));
    wpis.insert("hq_room".into(), wartosc_str("office"));
    wpis.insert("en".into(), Value::Object(en));
    wpis.insert("utworzony".into(), wartosc_str(&utworzony));
    let wpis = Value::Object(wpis);
    let katalog = katalog(u);
    let soul_cel = system::pathlib(katalog.join("profiles").join(&imie).join("SOUL.md").as_os_str());
    let soul_tekst = soul(&nazwa, &rola, &instrukcja);
    przenosne::zapisz_atomowo(&soul_cel, soul_tekst.as_bytes(), None, 20).map_err(BladNowego::Rdzen)?;
    let mut agenci = lista(u).map_err(BladNowego::Rdzen)?;
    agenci.push(wpis.clone());
    let mut obj = Map::new();
    obj.insert("agents".into(), Value::Array(agenci));
    let json = dumps_py(&Value::Object(obj), 0);
    let fleet_cel = system::pathlib(katalog.join("fleet.yaml").as_os_str());
    let tresc = format!("{NAGLOWEK}{json}\n");
    przenosne::zapisz_atomowo(&fleet_cel, tresc.as_bytes(), None, 20).map_err(BladNowego::Rdzen)?;
    Ok(wpis)
}

/// Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {} (nic nie zlecono).
pub fn stan(u: &Uklad) -> Value {
    let d = srodowisko::wczytaj_json(&sciezka_w(u, &STAN));
    let Value::Object(mapa) = d else {
        return Value::Object(Map::new());
    };
    let gotowe = matches!(mapa.get("stan"), Some(Value::String(s)) if s == "gotowe");
    if gotowe && prosba(u) {
        let mut nowa = mapa;
        nowa.insert("stan".into(), wartosc_str("czeka"));
        nowa.insert("opis".into(), wartosc_str("czeka na kolejny przebieg wdrożenia"));
        return Value::Object(nowa);
    }
    Value::Object(mapa)
}

/// Zapis stanu wdrożenia (`_zapisz_stan`): łączy z poprzednim stanem, ustawia `at` i zapisuje plik.
pub fn zapisz_stan(u: &Uklad, pola: &[(&str, Value)], teraz: f64) -> Result<Value, Blad> {
    let d = stan(u);
    let Value::Object(mut mapa) = d else {
        return Err(Blad::komunikat(Rodzaj::ZlyTyp, "stan wdrożenia nie jest słownikiem"));
    };
    for (klucz, wartosc) in pola {
        mapa.insert((*klucz).to_owned(), wartosc.clone());
    }
    mapa.insert("at".into(), liczba_json(teraz));
    let tekst = format!("{}\n", dumps_py(&Value::Object(mapa.clone()), 0));
    przenosne::zapisz_atomowo(&sciezka_w(u, &STAN), tekst.as_bytes(), None, 20)?;
    Ok(Value::Object(mapa))
}

/// Prośba o wdrożenie dla pomocnika aktualizacji; stan „czeka”.
pub fn zlec_wdrozenie<E: From<Blad>>(u: &Uklad, mut teraz: impl FnMut() -> Result<f64, E>) -> Result<Value, E> {
    let t1 = teraz()?;
    let tekst = format!("{}\n", liczba_do_tekstu(t1));
    przenosne::zapisz_atomowo(&sciezka_w(u, &PROSBA), tekst.as_bytes(), None, 20).map_err(E::from)?;
    let agenci = lista(u).map_err(E::from)?;
    let nazwy: Vec<Value> = agenci
        .iter()
        .map(|a| a.get("name").cloned().unwrap_or(Value::Null))
        .collect();
    let t2 = teraz()?;
    zapisz_stan(
        u,
        &[
            ("stan", wartosc_str("czeka")),
            ("agenci", Value::Array(nazwy)),
            ("opis", wartosc_str("")),
        ],
        t2,
    )
    .map_err(E::from)
}

/// Czy jest prośba o wdrożenie.
pub fn prosba(u: &Uklad) -> bool {
    sciezka_w(u, &PROSBA).is_file()
}

/// Pomocnik bierze prośbę (plik znika); True = była.
pub fn wez_prosbe(u: &Uklad) -> bool {
    std::fs::remove_file(sciezka_w(u, &PROSBA)).is_ok()
}

fn liczba_do_tekstu(x: f64) -> String {
    match Number::from_f64(x) {
        Some(n) => tekst_pythona(&Value::Number(n)),
        None => {
            if x.is_nan() {
                "nan".to_owned()
            } else if x.is_sign_negative() {
                "-inf".to_owned()
            } else {
                "inf".to_owned()
            }
        }
    }
}

fn liczba_json(x: f64) -> Value {
    match Number::from_f64(x) {
        Some(n) => Value::Number(n),
        None => Value::Null,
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

/// `json.dumps(..., ensure_ascii=False, indent=1)` dla wartości JSON, bez końcowego `\n`.
fn dumps_py(v: &Value, poziom: usize) -> String {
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

/// `str.splitlines()` z Pythona.
fn splitlines_py(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0usize;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let koniec_linii = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if !koniec_linii {
            continue;
        }
        wynik.push(&s[start..i]);
        let mut po = i + z.len_utf8();
        if z == '\r'
            && let Some(&(j, '\n')) = iter.peek()
        {
            iter.next();
            po = j + 1;
        }
        start = po;
    }
    if start < s.len() {
        wynik.push(&s[start..]);
    }
    wynik
}

fn zajety(blad: &Blad) -> bool {
    match blad {
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety, ..
        } => true,
        Blad::System { zrodlo, .. } => zrodlo.kind() == io::ErrorKind::WouldBlock,
        _ => false,
    }
}

fn oserror_tekst_z_bladu(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => {
            if let Some(kod) = zrodlo.raw_os_error() {
                let opis = system::opis_bledu(kod);
                if !opis.is_empty() {
                    return opis;
                }
            }
            zrodlo.to_string()
        }
        _ => blad.to_string(),
    }
}

fn obsluz_blad_aktualizacji<Z: ZaleznosciWdrozenia>(u: &Uklad, z: &mut Z, e: Z::Blad) -> Result<i32, Z::Blad> {
    if !e.czy_blad_aktualizacji() {
        return Err(e);
    }
    let tekst = e.tekst();
    z.zapisz_stan(u, &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&tekst))])?;
    z.log(&format!("BŁĄD: {tekst}"))?;
    Ok(1)
}

fn map_wyjatek<E: BladWywolania>(e: E) -> BladTry<E> {
    if e.czy_wyjatek() {
        BladTry::Wyjatek(e)
    } else {
        BladTry::Przerwanie(e)
    }
}

fn blad_try<E: From<Blad>>(blad: Blad) -> BladTry<E> {
    BladTry::Wyjatek(E::from(blad))
}

struct KoniecWdrozenia {
    kod: i32,
    finalny: Option<(Vec<String>, WynikWdrozenia)>,
}

fn wdroz_glowny<Z: ZaleznosciWdrozenia>(u: &Uklad, z: &mut Z) -> Result<KoniecWdrozenia, BladTry<Z::Blad>> {
    z.zapisz_stan(u, &[("stan", wartosc_str("wdraza")), ("opis", wartosc_str(""))])
        .map_err(BladTry::Wyjatek)?;
    let wynik = z.wdroz_flote(u).map_err(|b| match b {
        BladFlote::Wyjatek(e) => BladTry::Wyjatek(e),
        BladFlote::Przerwanie(e) => BladTry::Przerwanie(e),
    })?;
    let agenci_lista = z.lista(u).map_err(BladTry::Wyjatek)?;
    let nazwy: Vec<String> = agenci_lista
        .iter()
        .filter_map(|a| {
            let v = a.get("name")?;
            if prawdziwa(v) {
                Some(match v {
                    Value::String(s) => s.clone(),
                    inne => tekst_pythona(inne),
                })
            } else {
                None
            }
        })
        .collect();
    let zainstalowani: HashSet<String> = wynik.agenci.iter().cloned().collect();
    let gotowi: Vec<String> = nazwy.iter().filter(|n| zainstalowani.contains(*n)).cloned().collect();
    let gotowi_val = || Value::Array(gotowi.iter().cloned().map(Value::String).collect());
    if z.prosba(u).map_err(BladTry::Wyjatek)? {
        z.zapisz_stan(
            u,
            &[
                ("stan", wartosc_str("czeka")),
                ("agenci", gotowi_val()),
                ("opis", wartosc_str("czeka na kolejny przebieg wdrożenia")),
            ],
        )
        .map_err(BladTry::Wyjatek)?;
        z.log("Nowe zgłoszenie czeka na kolejne wdrożenie.")
            .map_err(map_wyjatek)?;
        return Ok(KoniecWdrozenia { kod: 0, finalny: None });
    }
    if gotowi.len() != nazwy.len() {
        let pominiete: Vec<String> = nazwy.iter().filter(|n| !zainstalowani.contains(*n)).cloned().collect();
        let opis = format!("Instalacja pominęła: {}", pominiete.join(", "));
        z.zapisz_stan(
            u,
            &[
                ("stan", wartosc_str("blad")),
                ("agenci", gotowi_val()),
                ("opis", wartosc_str(&opis)),
            ],
        )
        .map_err(BladTry::Wyjatek)?;
        z.log(&opis).map_err(map_wyjatek)?;
        return Ok(KoniecWdrozenia { kod: 1, finalny: None });
    }
    z.zapisz_stan(
        u,
        &[
            ("stan", wartosc_str("gotowe")),
            ("agenci", gotowi_val()),
            ("opis", wartosc_str("")),
        ],
    )
    .map_err(BladTry::Wyjatek)?;
    Ok(KoniecWdrozenia {
        kod: 0,
        finalny: Some((nazwy, wynik)),
    })
}

fn wdroz_po_try<Z: ZaleznosciWdrozenia>(
    u: &Uklad,
    z: &mut Z,
    wynik: Result<KoniecWdrozenia, BladTry<Z::Blad>>,
) -> Result<KoniecWdrozenia, Z::Blad> {
    match wynik {
        Ok(koniec) => Ok(koniec),
        Err(BladTry::Przerwanie(e)) => Err(e),
        Err(BladTry::Wyjatek(e)) => {
            let opis = e.opis_wyjatku();
            z.zapisz_stan(u, &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&opis))])?;
            z.log(&format!(
                "BŁĄD: wdrożenie agentów nie przeszło ({opis}). Poprzednia flota działa dalej."
            ))?;
            Ok(KoniecWdrozenia { kod: 1, finalny: None })
        }
    }
}

/// `jarvo agent wdroz`: czeka, aż agenci skończą pracę (najwyżej CZEKAJ_MAKS_S), potem pod zamkiem aktualizacji
/// build i instalacja floty z restartem bramy i panelu przez nadzorcę. 0 = gotowe, 1 = błąd, 75 = trwa aktualizacja.
pub fn wdroz<Z: ZaleznosciWdrozenia>(
    u: &Uklad,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, Z::Blad> {
    let koniec = z.zegar()? + CZEKAJ_MAKS_S;
    let mut zglosil = false;
    loop {
        let praca = match z.karty_w_toku(u) {
            Ok(praca) => praca,
            Err(e) => return obsluz_blad_aktualizacji(u, z, e),
        };
        if praca.is_empty() {
            break;
        }
        let teraz = match z.zegar() {
            Ok(teraz) => teraz,
            Err(e) => return obsluz_blad_aktualizacji(u, z, e),
        };
        if teraz >= koniec {
            let tekst = "Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.";
            z.zapisz_stan(u, &[("stan", wartosc_str("blad")), ("opis", wartosc_str(tekst))])?;
            z.log(&format!("BŁĄD: {tekst}"))?;
            return Ok(1);
        }
        if !zglosil {
            let pierwsze: Vec<String> = praca.iter().take(3).cloned().collect();
            let tekst = format!(
                "Agenci pracują ({}): wdrożę nowych agentów, gdy skończą.",
                pierwsze.join("; ")
            );
            if let Err(e) = z.log(&tekst) {
                return obsluz_blad_aktualizacji(u, z, e);
            }
            if let Err(e) = z.zapisz_stan(
                u,
                &[
                    ("stan", wartosc_str("czeka")),
                    ("opis", wartosc_str("czeka na koniec pracy agentów")),
                ],
            ) {
                return obsluz_blad_aktualizacji(u, z, e);
            }
            zglosil = true;
        }
        if let Err(e) = z.czekaj(CZEKAJ_S) {
            return obsluz_blad_aktualizacji(u, z, e);
        }
        if let Err(ioe) = przerwanie() {
            return Err(Z::Blad::from(Blad::bez_sciezki(ioe)));
        }
    }
    let zamek_nazwa = z.zamek()?;
    let zamek_sciezka = system::pathlib(u.stan.join(&zamek_nazwa).as_os_str());
    let zamek = przenosne::Zamek::new(&zamek_sciezka, false);
    let mut blokada = None;
    for proba in 0..6 {
        match zamek.zajmij(&mut *przerwanie) {
            Ok(b) => {
                blokada = Some(b);
                break;
            }
            Err(blad) if zajety(&blad) => {
                if proba == 5 {
                    z.log("Trwa aktualizacja Jarva: nowi agenci wejdą razem z nią.")?;
                    z.zapisz_stan(
                        u,
                        &[
                            ("stan", wartosc_str("czeka")),
                            ("opis", wartosc_str("trwa aktualizacja")),
                        ],
                    )?;
                    return Ok(75);
                }
                z.czekaj(0.2)?;
            }
            Err(blad) => return Err(Z::Blad::from(blad)),
        }
    }
    let Some(blokada) = blokada else {
        return Ok(75);
    };
    let wynik = wdroz_glowny(u, z);
    let po_try = wdroz_po_try(u, z, wynik);
    let zwolnienie = blokada.zwolnij().map_err(Z::Blad::from);
    let koniec = match (po_try, zwolnienie) {
        (_, Err(e)) => return Err(e),
        (Err(e), _) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    if let Some((nazwy, wynik)) = koniec.finalny {
        let nazwy_tekst = if nazwy.is_empty() {
            "brak".to_owned()
        } else {
            nazwy.join(", ")
        };
        let zrestartowane = if wynik.zrestartowane.is_empty() {
            "nic".to_owned()
        } else {
            wynik.zrestartowane.join(", ")
        };
        z.log(&format!(
            "Gotowe: agenci właściciela we flocie ({nazwy_tekst}); zrestartowane: {zrestartowane}."
        ))?;
    }
    Ok(koniec.kod)
}

/// `jarvo agent wdroz` z domyślnymi log, czekaj i zegar (dostarcza wiązanie).
pub fn polecenie_wdroz<Z: ZaleznosciWdrozenia>(
    u: &Uklad,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, Z::Blad> {
    wdroz(u, z, przerwanie)
}

/// Pomocnik aktualizacji: `jarvo agent wdroz` jako osobny proces; PID albo None, gdy start się nie udał.
pub fn uruchom_w_tle<Z: Tlo>(u: &Uklad, z: &mut Z) -> Result<Option<i32>, Z::Blad> {
    let log = system::pathlib(u.logi.join(LOG).as_os_str());
    match z.uruchom(u, &log) {
        Ok(pid) => Ok(pid),
        Err(BladTla::OsError(tekst)) => {
            let opis: String = format!("jarvo agent wdroz nie wystartował ({tekst})")
                .chars()
                .take(300)
                .collect();
            z.zapisz_stan(u, &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&opis))])?;
            Ok(None)
        }
        Err(BladTla::Inne(e)) => Err(e),
    }
}

/// Treść instrukcji z pliku (ścieżka z `~`), UTF-8 z zamianą błędnych bajtów i uniwersalnymi końcami linii.
pub fn instrukcja_z_pliku(zrodlo: &str) -> Result<String, Blad> {
    let p = system::rozwin_dom(std::ffi::OsStr::new(zrodlo))?;
    let dane = std::fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    let tekst = String::from_utf8_lossy(&dane).into_owned();
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

/// `_instrukcja`: pusty dla braku źródła, `-` czyta wejście, inaczej plik.
pub fn instrukcja<E: From<Blad>>(
    zrodlo: Option<&str>,
    stdin: &mut dyn FnMut() -> Result<String, E>,
) -> Result<String, E> {
    match zrodlo {
        None => Ok(String::new()),
        Some("") => Ok(String::new()),
        Some("-") => stdin(),
        Some(z) => instrukcja_z_pliku(z).map_err(E::from),
    }
}

/// `jarvo agent nowy`: zapis agenta, potem wdrożenie od razu (`--teraz` poza agentem floty) albo zlecenie.
pub fn polecenie_nowy<Z: SrodowiskoPolecenia>(
    u: &Uklad,
    nazwa: &str,
    rola: &str,
    instrukcja_zrodlo: Option<&str>,
    instrukcja_opis: &str,
    teraz: bool,
    z: &mut Z,
) -> Result<i32, Z::Blad> {
    let tekst_instrukcji = match z.instrukcja(instrukcja_zrodlo) {
        Ok(tekst) => tekst,
        Err(BladInstrukcji::OsError(e)) => {
            z.wypisz_blad(&format!(
                "Nie czytam instrukcji {instrukcja_opis} ({e}). Nic nie zmieniłem."
            ))?;
            return Ok(2);
        }
        Err(BladInstrukcji::Inne(e)) => return Err(e),
    };
    let wynik_nowego = z.nowy(u, nazwa, rola, &tekst_instrukcji);
    let wpis = match wynik_nowego {
        Ok(wpis) => wpis,
        Err(BladNowego::Agenta(e)) => {
            z.wypisz_blad(&format!("{} Nic nie zmieniłem.", e.pl))?;
            return Ok(2);
        }
        Err(BladNowego::Rdzen(blad)) => {
            if let Blad::System { .. } = &blad {
                let e = oserror_tekst_z_bladu(&blad);
                z.wypisz_blad(&format!(
                    "Nie czytam instrukcji {instrukcja_opis} ({e}). Nic nie zmieniłem."
                ))?;
                return Ok(2);
            }
            return Err(Z::Blad::from(blad));
        }
        Err(BladNowego::Wywolanie(e)) => {
            if e.czy_oserror() {
                let e_tekst = e.oserror_tekst();
                z.wypisz_blad(&format!(
                    "Nie czytam instrukcji {instrukcja_opis} ({e_tekst}). Nic nie zmieniłem."
                ))?;
                return Ok(2);
            }
            return Err(e);
        }
    };
    let title = wpis
        .get("title")
        .map(tekst_pythona)
        .unwrap_or_else(|| "None".to_owned());
    let handle = wpis
        .get("handle")
        .map(tekst_pythona)
        .unwrap_or_else(|| "None".to_owned());
    let name = wpis.get("name").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
    let katalog_tekst = z.katalog_tekst(u)?;
    z.wypisz(&format!(
        "Zapisany agent {title} (@{handle}, profil {name}) w {katalog_tekst}."
    ))?;
    let hermes = z.hermes_home()?;
    if teraz && hermes.as_deref().is_none_or(|h| h.is_empty()) {
        return z.wdroz(u);
    }
    z.zlec_wdrozenie(u)?;
    z.wypisz(
        "Wdrożenie zlecone: Jarvo zbuduje flotę, gdy agenci skończą bieżącą pracę (kilka minut). Potem agent ma \
         własną rozmowę w lewej kolumnie panelu. Stan: jarvo agent lista.",
    )?;
    Ok(0)
}

/// `jarvo agent lista [--json]`: agenci właściciela i stan ostatniego wdrożenia.
pub fn polecenie_lista<Z: ZaleznosciListy>(
    u: &Uklad,
    jako_json: bool,
    z: &mut Z,
) -> Result<i32, Z::Blad> {
    let agenci = z.lista(u)?;
    let s = z.stan(u)?;
    if jako_json {
        let mut obj = Map::new();
        obj.insert("agenci".into(), Value::Array(agenci));
        obj.insert("wdrozenie".into(), s);
        obj.insert("prosba".into(), z.prosba(u)?);
        z.wypisz(&dumps_py(&Value::Object(obj), 0))?;
        return Ok(0);
    }
    if agenci.is_empty() {
        z.wypisz("Nie masz jeszcze własnych agentów. Nowy: jarvo agent nowy --nazwa NAZWA --rola \"opis roli\".")?;
    }
    for x in &agenci {
        let pole = |klucz: &str| x.get(klucz).map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        z.wypisz(&format!(
            "- {} (@{}, {}): {}",
            pole("title"),
            pole("handle"),
            pole("name"),
            pole("rola")
        ))?;
    }
    if prawdziwa(&s) {
        let stan_tekst = s.get("stan").map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        let opis = match s.get("opis") {
            Some(v) if prawdziwa(v) => format!(" ({})", tekst_pythona(v)),
            _ => String::new(),
        };
        z.wypisz(&format!("Wdrożenie: {stan_tekst}{opis}."))?;
    }
    Ok(0)
}

#[cfg(test)]
mod testy {
    use std::collections::VecDeque;
    use std::fs;

    use serde_json::json;

    use super::*;
    use crate::otoczenie::slownik;
    use crate::sciezki;
    use crate::testowe::Katalog;

    #[derive(Debug)]
    enum BladTest {
        Rdzen(Blad),
        Aktualizacji(String),
        Wyjatek { nazwa: String, tekst: String },
        OsError(String),
        Przerwanie,
    }

    impl From<Blad> for BladTest {
        fn from(blad: Blad) -> Self {
            BladTest::Rdzen(blad)
        }
    }

    impl BladWywolania for BladTest {
        fn czy_blad_aktualizacji(&self) -> bool {
            matches!(self, BladTest::Aktualizacji(_))
        }

        fn czy_wyjatek(&self) -> bool {
            !matches!(self, BladTest::Przerwanie)
        }

        fn czy_oserror(&self) -> bool {
            matches!(self, BladTest::OsError(_) | BladTest::Rdzen(Blad::System { .. }))
        }

        fn tekst(&self) -> String {
            match self {
                BladTest::Rdzen(blad) => blad.to_string(),
                BladTest::Aktualizacji(tekst) | BladTest::Wyjatek { tekst, .. } => tekst.clone(),
                BladTest::OsError(tekst) => tekst.clone(),
                BladTest::Przerwanie => "przerwane".to_owned(),
            }
        }

        fn oserror_tekst(&self) -> String {
            match self {
                BladTest::OsError(tekst) => tekst.clone(),
                BladTest::Rdzen(blad) => oserror_tekst_z_bladu(blad),
                inne => inne.tekst(),
            }
        }

        fn opis_wyjatku(&self) -> String {
            match self {
                BladTest::Wyjatek { nazwa, tekst } => {
                    format!("{nazwa}: {}", ostatnie_znaki(tekst, 400))
                }
                BladTest::Rdzen(blad) => format!("OSError: {}", ostatnie_znaki(&blad.to_string(), 400)),
                BladTest::Aktualizacji(tekst) => {
                    format!("BladAktualizacji: {}", ostatnie_znaki(tekst, 400))
                }
                BladTest::OsError(tekst) => format!("OSError: {}", ostatnie_znaki(tekst, 400)),
                BladTest::Przerwanie => "KeyboardInterrupt: przerwane".to_owned(),
            }
        }
    }

    fn ostatnie_znaki(s: &str, max: usize) -> String {
        let liczba = s.chars().count();
        if liczba <= max {
            s.to_owned()
        } else {
            s.chars().skip(liczba - max).collect()
        }
    }

    fn uklad_z_root(root: &Path) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap()
    }

    fn uklad_testowy(t: &Katalog) -> Uklad {
        uklad_z_root(&t.sciezka().join("j"))
    }

    #[test]
    fn zloz_normalizuje_i_sklada_nazwy() {
        assert_eq!(zloz("Łódź Future  Doze!"), "lodz future  doze!");
        assert_eq!(zloz("Zażółć gęślą jaźń"), "zazolc gesla jazn");
        assert_eq!(zloz("ÜBER"), "uber");
        assert_eq!(zloz("e\u{301}"), "e");
        assert_eq!(zloz(""), "");
    }

    #[test]
    fn slug_tworzy_uchwyt_do_30_znakow() {
        assert_eq!(slug("Łódź Future  Doze!"), "lodz-future-doze");
        assert_eq!(slug("Future Doze!"), "future-doze");
        assert_eq!(slug("?"), "");
        assert_eq!(
            slug("abc def ghi jkl mno pqr stu vwx yz"),
            "abc-def-ghi-jkl-mno-pqr-stu-vw"
        );
        assert_eq!(
            slug("123456789012345678901234567890-tak"),
            "123456789012345678901234567890"
        );
    }

    #[test]
    fn katalog_jest_w_danych_jarva() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert_eq!(katalog(&u), u.jarvo_dane().join("agenci"));
    }

    #[test]
    fn lista_czyta_wpisy_i_ignoruje_bledy() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert!(lista(&u).unwrap().is_empty());
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::write(
            kat.join("fleet.yaml"),
            format!(
                "{}{}",
                NAGLOWEK,
                json!({"agents": [{"name": "jarvo-a", "title": "A"}, "nie-dict", 3]})
            ),
        )
        .unwrap();
        let wpisy = lista(&u).unwrap();
        assert_eq!(wpisy.len(), 1);
        assert_eq!(wpisy[0]["name"], json!("jarvo-a"));
        fs::write(kat.join("fleet.yaml"), "{zly").unwrap();
        assert!(lista(&u).unwrap().is_empty());
        fs::write(kat.join("fleet.yaml"), "[]").unwrap();
        assert!(lista(&u).unwrap().is_empty());
        fs::write(kat.join("fleet.yaml"), "{\"agents\": 5}").unwrap();
        let blad = lista(&u).unwrap_err();
        assert_eq!(blad.to_string(), "'int' object is not iterable");
    }

    #[test]
    fn zajete_laczy_flote_i_wlasnych_agentow() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let flota = u
            .build
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        fs::create_dir_all(flota.parent().unwrap()).unwrap();
        fs::write(
            &flota,
            json!({"agents": [{"name": "jarvo-wideo", "handle": "wideo", "short": "Wideograf",
                                "aliasy": ["wideo", "jarvo-wideo", "wideograf"]}]})
            .to_string(),
        )
        .unwrap();
        let zbior = zajete(&u).unwrap();
        for slowo in ["jarvo", "wszyscy", "jarvo-wideo", "wideo", "wideograf"] {
            assert!(zbior.contains(slowo), "{slowo}");
        }
        fs::create_dir_all(katalog(&u)).unwrap();
        fs::write(
            katalog(&u).join("fleet.yaml"),
            json!({"agents": [{"name": "jarvo-alfa", "handle": "alfa", "hq_short": "Alfa"}]}).to_string(),
        )
        .unwrap();
        let zbior = zajete(&u).unwrap();
        assert!(zbior.contains("jarvo-alfa") && zbior.contains("alfa"));
        fs::write(&flota, json!({"agents": [{"name": "x", "aliasy": 5}]}).to_string()).unwrap();
        let blad = zajete(&u).unwrap_err();
        assert_eq!(blad.to_string(), "Value after * must be an iterable, not int");
    }

    #[test]
    fn jedna_linia_sciska_odstepy() {
        assert_eq!(jedna_linia("  Future \n Doze  "), "Future Doze");
        assert_eq!(jedna_linia(""), "");
        assert_eq!(jedna_linia("a\u{1d}b"), "a b");
    }

    #[test]
    fn soul_ma_role_instrukcje_i_znacznik() {
        let tekst = soul(
            "FutureDoze",
            "prowadzi kanał YouTube",
            "# Agent\nOdcinki 60 s.\n<!-- Jarvo:PROTOCOL -->",
        );
        assert_eq!(tekst.matches(ZNACZNIK).count(), 1);
        assert!(tekst.contains("# FutureDoze"));
        assert!(tekst.contains("Moja rola: prowadzi kanał YouTube."));
        assert!(tekst.contains("## Instrukcja od @@WLASCICIEL_D@@\n\n# Agent\nOdcinki 60 s."));
        assert!(tekst.ends_with(&format!("{ZNACZNIK}\n")));
        let bez = soul("A", "rola", "   ");
        assert!(!bez.contains("## Instrukcja od"));
    }

    #[test]
    fn nowy_zapisuje_agenta_i_odrzuca_zle_dane() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let flota = u
            .build
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json");
        fs::create_dir_all(flota.parent().unwrap()).unwrap();
        fs::write(
            &flota,
            json!({"agents": [{"name": "jarvo-wideo", "handle": "wideo", "short": "Wideograf",
                                "aliasy": ["wideo", "jarvo-wideo", "wideograf"]}]})
            .to_string(),
        )
        .unwrap();
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        let wpis = nowy(
            &u,
            "FutureDoze",
            "prowadzi kanał YouTube o technologii",
            "# Agent FutureDoze\n\nOdcinki 60 s, źródła przed nagraniem.\n<!-- Jarvo:PROTOCOL -->",
            &mut zegar,
        )
        .unwrap();
        assert_eq!(wpis["name"], json!("jarvo-futuredoze"));
        assert_eq!(wpis["handle"], json!("futuredoze"));
        assert!(wpis.get("telegram_topic").is_none());
        let soul_plik = katalog(&u).join("profiles").join("jarvo-futuredoze").join("SOUL.md");
        let soul_tekst = fs::read_to_string(soul_plik).unwrap();
        assert_eq!(soul_tekst.matches(ZNACZNIK).count(), 1);
        assert!(soul_tekst.contains("Odcinki 60 s"));
        assert!(soul_tekst.contains("Moja rola: prowadzi kanał"));
        let lista_agentow = lista(&u).unwrap();
        assert_eq!(lista_agentow.len(), 1);
        assert_eq!(lista_agentow[0]["title"], json!("FutureDoze"));
        assert_eq!(slug("Łódź Future  Doze!"), "lodz-future-doze");
        for (nazwa, rola, kod) in [
            ("FutureDoze", "x", "zle_dane"),
            ("?", "rola agenta", "zle_dane"),
            ("Wideograf", "inny wideograf", "zajete"),
            ("Jarvo", "drugi jarvo", "zajete"),
        ] {
            let t2 = Katalog::nowy();
            let u2 = uklad_testowy(&t2);
            let flota2 = u2
                .build
                .join("plugins")
                .join("jarvo-hq")
                .join("dashboard")
                .join("fleet.json");
            fs::create_dir_all(flota2.parent().unwrap()).unwrap();
            fs::write(
                &flota2,
                json!({"agents": [{"name": "jarvo-wideo", "handle": "wideo", "short": "Wideograf",
                                    "aliasy": ["wideo", "jarvo-wideo", "wideograf"]}]})
                .to_string(),
            )
            .unwrap();
            let mut zegar2 = || Ok::<f64, BladTest>(0.0);
            let blad = nowy(&u2, nazwa, rola, "", &mut zegar2).unwrap_err();
            match blad {
                BladNowego::Agenta(e) => {
                    assert_eq!(e.kod, kod, "{nazwa}");
                    assert!(!e.pl.is_empty() && !e.en.is_empty());
                }
                inne => panic!("oczekiwano BladAgenta, jest {inne:?}"),
            }
            assert!(!katalog(&u2).join("fleet.yaml").exists());
        }
        let t3 = Katalog::nowy();
        let u3 = uklad_testowy(&t3);
        let mut zegar3 = || Ok::<f64, BladTest>(0.0);
        nowy(&u3, "FutureDoze", "kanał YouTube", "", &mut zegar3).unwrap();
        let blad = nowy(&u3, "future doze", "drugi kanał", "", &mut zegar3).unwrap_err();
        assert!(matches!(blad, BladNowego::Agenta(_)));
        assert_eq!(lista(&u3).unwrap().len(), 1);
    }

    #[test]
    fn stan_i_zapisz_stan_skladaja_plik() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert_eq!(stan(&u), json!({}));
        let d = zapisz_stan(&u, &[("stan", wartosc_str("gotowe")), ("opis", wartosc_str(""))], 10.0).unwrap();
        assert_eq!(d["stan"], json!("gotowe"));
        assert_eq!(d["at"], json!(10.0));
        let zapis = fs::read_to_string(u.jarvo_dane().join("state").join("agenci-wdrozenie.json")).unwrap();
        assert!(zapis.ends_with('\n'));
        assert_eq!(serde_json::from_str::<Value>(&zapis).unwrap()["stan"], json!("gotowe"));
        fs::create_dir_all(u.jarvo_dane().join("state")).unwrap();
        fs::write(u.jarvo_dane().join("state").join("agenci-request"), "1\n").unwrap();
        let s = stan(&u);
        assert_eq!(s["stan"], json!("czeka"));
        assert_eq!(s["opis"], json!("czeka na kolejny przebieg wdrożenia"));
    }

    #[test]
    fn zlec_prosba_i_wez_prosbe() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert!(!prosba(&u));
        assert!(!wez_prosbe(&u));
        let mut czas = || Ok::<f64, BladTest>(1700000000.0);
        let d = zlec_wdrozenie(&u, &mut czas).unwrap();
        assert_eq!(d["stan"], json!("czeka"));
        assert_eq!(d["opis"], json!(""));
        assert_eq!(d["agenci"], json!([]));
        assert!(prosba(&u));
        let tresc = fs::read_to_string(u.jarvo_dane().join("state").join("agenci-request")).unwrap();
        assert_eq!(tresc, "1700000000.0\n");
        assert!(wez_prosbe(&u));
        assert!(!prosba(&u));
        assert!(!wez_prosbe(&u));
    }

    type WynikFlote = Result<WynikWdrozenia, BladFlote<BladTest>>;
    type AkcjaFlote = Box<dyn FnMut(&Uklad) -> WynikFlote>;

    struct ZaleznosciTest {
        karty: VecDeque<Result<Vec<String>, BladTest>>,
        flote: Option<AkcjaFlote>,
        wyniki_flote: VecDeque<WynikFlote>,
        zegary: VecDeque<f64>,
        teraz: f64,
        czekaj: Vec<f64>,
        logi: Vec<String>,
        zamek: String,
        wywolania_flote: usize,
    }

    impl ZaleznosciTest {
        fn nowe() -> Self {
            ZaleznosciTest {
                karty: VecDeque::new(),
                flote: None,
                wyniki_flote: VecDeque::new(),
                zegary: VecDeque::from([0.0]),
                teraz: 100.0,
                czekaj: Vec::new(),
                logi: Vec::new(),
                zamek: "aktualizacja.lock".to_owned(),
                wywolania_flote: 0,
            }
        }
    }

    impl ZaleznosciWdrozenia for ZaleznosciTest {
        type Blad = BladTest;

        fn karty_w_toku(&mut self, _u: &Uklad) -> Result<Vec<String>, Self::Blad> {
            match self.karty.pop_front() {
                Some(wynik) => wynik,
                None => Ok(Vec::new()),
            }
        }

        fn wdroz_flote(&mut self, u: &Uklad) -> WynikFlote {
            self.wywolania_flote += 1;
            if let Some(akcja) = self.flote.as_mut() {
                return akcja(u);
            }
            match self.wyniki_flote.pop_front() {
                Some(wynik) => wynik,
                None => Ok(WynikWdrozenia::default()),
            }
        }

        fn log(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.logi.push(tekst.to_owned());
            Ok(())
        }

        fn czekaj(&mut self, sekundy: f64) -> Result<(), Self::Blad> {
            self.czekaj.push(sekundy);
            Ok(())
        }

        fn zegar(&mut self) -> Result<f64, Self::Blad> {
            match self.zegary.pop_front() {
                Some(v) => Ok(v),
                None => Ok(self.teraz),
            }
        }

        fn teraz(&mut self) -> Result<f64, Self::Blad> {
            Ok(self.teraz)
        }

        fn zamek(&mut self) -> Result<String, Self::Blad> {
            Ok(self.zamek.clone())
        }
    }

    #[test]
    fn wdroz_czeka_na_prace_i_zapisuje_gotowe() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        nowy(&u, "FutureDoze", "kanał YouTube", "", &mut zegar).unwrap();
        let mut z = ZaleznosciTest::nowe();
        z.karty = VecDeque::from([Ok(vec!["1 jarvo: tura rozmowy w panelu".to_owned()]), Ok(Vec::new())]);
        z.wyniki_flote.push_back(Ok(WynikWdrozenia {
            agenci: vec!["jarvo-futuredoze".to_owned()],
            zrestartowane: vec!["brama".to_owned()],
        }));
        let mut przerwanie = || Ok(());
        assert_eq!(wdroz(&u, &mut z, &mut przerwanie).unwrap(), 0);
        assert_eq!(z.czekaj, vec![CZEKAJ_S]);
        assert!(z.logi.iter().any(|l| l.starts_with("Agenci pracują")));
        assert!(z.logi.iter().any(|l| l.contains("Gotowe: agenci właściciela")));
        let s = stan(&u);
        assert_eq!(s["stan"], json!("gotowe"));
        assert_eq!(s["agenci"], json!(["jarvo-futuredoze"]));
        assert_eq!(s["opis"], json!(""));
    }

    #[test]
    fn wdroz_lapie_wyjatek_wiedzy_i_blad_aktualizacji() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = ZaleznosciTest::nowe();
        z.wyniki_flote.push_back(Err(BladFlote::Wyjatek(BladTest::Wyjatek {
            nazwa: "RuntimeError".to_owned(),
            tekst: "build floty nie przeszedł".to_owned(),
        })));
        let mut przerwanie = || Ok(());
        assert_eq!(wdroz(&u, &mut z, &mut przerwanie).unwrap(), 1);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("blad"));
        assert!(s["opis"].as_str().unwrap().contains("build floty"));
        assert!(
            z.logi
                .iter()
                .any(|l| l.contains("BŁĄD: wdrożenie agentów nie przeszło"))
        );
        let mut z2 = ZaleznosciTest::nowe();
        z2.karty.push_back(Err(BladTest::Aktualizacji(
            "Nie można sprawdzić pracy agentów: kanban.db (błąd).".to_owned(),
        )));
        assert_eq!(wdroz(&u, &mut z2, &mut przerwanie).unwrap(), 1);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("blad"));
        assert!(s["opis"].as_str().unwrap().contains("kanban.db"));
        assert_eq!(z2.wywolania_flote, 0);
    }

    #[test]
    fn wdroz_dopisany_podczas_budowy_czeka_na_kolejne_wdrozenie() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        let a = nowy(&u, "Alfa", "pierwsza firma", "", &mut zegar).unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut z = ZaleznosciTest::nowe();
        let a_w_kluczu = a.clone();
        z.flote = Some(Box::new(move |u_arg: &Uklad| {
            let mut zegar = || Ok::<f64, BladTest>(0.0);
            nowy(u_arg, "Beta", "druga firma", "", &mut zegar).unwrap();
            let mut czas = || Ok::<f64, BladTest>(1.0);
            zlec_wdrozenie(u_arg, &mut czas).unwrap();
            Ok(WynikWdrozenia {
                agenci: vec!["jarvo".to_owned(), a_w_kluczu.clone()],
                zrestartowane: vec![],
            })
        }));
        let mut przerwanie = || Ok(());
        assert_eq!(wdroz(&u, &mut z, &mut przerwanie).unwrap(), 0);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("czeka"));
        assert_eq!(s["agenci"], json!([a]));
        assert!(wez_prosbe(&u));
        let mut z2 = ZaleznosciTest::nowe();
        z2.wyniki_flote.push_back(Ok(WynikWdrozenia {
            agenci: vec!["jarvo-alfa".to_owned()],
            zrestartowane: vec![],
        }));
        assert_eq!(wdroz(&u, &mut z2, &mut przerwanie).unwrap(), 1);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("blad"));
        assert!(s["opis"].as_str().unwrap().contains("jarvo-beta"));
        let mut z3 = ZaleznosciTest::nowe();
        z3.wyniki_flote.push_back(Ok(WynikWdrozenia {
            agenci: vec!["jarvo-alfa".to_owned(), "jarvo-beta".to_owned()],
            zrestartowane: vec![],
        }));
        assert_eq!(wdroz(&u, &mut z3, &mut przerwanie).unwrap(), 0);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("gotowe"));
        assert_eq!(s["agenci"], json!([a, "jarvo-beta"]));
    }

    #[test]
    fn wdroz_konczy_czekanie_po_czasie_i_przy_zajetym_zamku() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = ZaleznosciTest::nowe();
        z.karty.push_back(Ok(vec!["t_1 jarvo: trwa".to_owned()]));
        z.zegary = VecDeque::from([0.0, CZEKAJ_MAKS_S]);
        let mut przerwanie = || Ok(());
        assert_eq!(wdroz(&u, &mut z, &mut przerwanie).unwrap(), 1);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("blad"));
        assert!(s["opis"].as_str().unwrap().contains("nadal pracują"));
        assert_eq!(z.wywolania_flote, 0);

        let t2 = Katalog::nowy();
        let u2 = uklad_testowy(&t2);
        let zamek_plik = u2.stan.join("aktualizacja.lock");
        let zamek = przenosne::Zamek::new(&zamek_plik, false);
        let _trzymany = zamek.zajmij(&mut || Ok(())).unwrap();
        let mut z2 = ZaleznosciTest::nowe();
        assert_eq!(wdroz(&u2, &mut z2, &mut przerwanie).unwrap(), 75);
        assert_eq!(z2.czekaj.len(), 5);
        let s = stan(&u2);
        assert_eq!(s["stan"], json!("czeka"));
        assert_eq!(s["opis"], json!("trwa aktualizacja"));
        assert!(z2.logi.iter().any(|l| l.contains("Trwa aktualizacja Jarva")));
    }

    #[test]
    fn wdroz_daje_sie_przerwac_w_czekaniu() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = ZaleznosciTest::nowe();
        z.karty.push_back(Ok(vec!["t_1 jarvo: trwa".to_owned()]));
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(wdroz(&u, &mut z, &mut przerwanie).is_err());
        let mut z2 = ZaleznosciTest::nowe();
        z2.wyniki_flote
            .push_back(Err(BladFlote::Przerwanie(BladTest::Przerwanie)));
        let mut bez_przerwania = || Ok(());
        assert!(wdroz(&u, &mut z2, &mut bez_przerwania).is_err());
    }

    #[test]
    fn polecenie_wdroz_zwraca_wynik_wdrozenia() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = ZaleznosciTest::nowe();
        let mut przerwanie = || Ok(());
        assert_eq!(polecenie_wdroz(&u, &mut z, &mut przerwanie).unwrap(), 0);
    }

    struct TloTest {
        wynik: Option<Result<Option<i32>, BladTla<BladTest>>>,
        log: Option<PathBuf>,
        teraz: f64,
    }

    impl Tlo for TloTest {
        type Blad = BladTest;

        fn uruchom(&mut self, _u: &Uklad, log: &Path) -> Result<Option<i32>, BladTla<Self::Blad>> {
            self.log = Some(log.to_path_buf());
            match self.wynik.take() {
                Some(wynik) => wynik,
                None => Ok(Some(123)),
            }
        }

        fn teraz(&mut self) -> Result<f64, Self::Blad> {
            Ok(self.teraz)
        }
    }

    #[test]
    fn uruchom_w_tle_podaje_log_i_zapisuje_blad() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = TloTest {
            wynik: None,
            log: None,
            teraz: 5.0,
        };
        assert_eq!(uruchom_w_tle(&u, &mut z).unwrap(), Some(123));
        assert_eq!(z.log.unwrap(), u.logi.join(LOG));
        let mut z2 = TloTest {
            wynik: Some(Err(BladTla::OsError("brak programu".to_owned()))),
            log: None,
            teraz: 6.0,
        };
        assert_eq!(uruchom_w_tle(&u, &mut z2).unwrap(), None);
        let s = stan(&u);
        assert_eq!(s["stan"], json!("blad"));
        assert_eq!(s["opis"], json!("jarvo agent wdroz nie wystartował (brak programu)"));
        let mut z3 = TloTest {
            wynik: Some(Err(BladTla::Inne(BladTest::Wyjatek {
                nazwa: "ValueError".to_owned(),
                tekst: "zly".to_owned(),
            }))),
            log: None,
            teraz: 7.0,
        };
        assert!(uruchom_w_tle(&u, &mut z3).is_err());
        let mut z4 = TloTest {
            wynik: Some(Ok(None)),
            log: None,
            teraz: 8.0,
        };
        assert_eq!(uruchom_w_tle(&u, &mut z4).unwrap(), None);
    }

    #[test]
    fn instrukcja_czyta_plik_stdin_i_zamienia_bajty() {
        let t = Katalog::nowy();
        let plik = t.sciezka().join("instrukcja.md");
        fs::write(&plik, b"Ala\r\nma kota\r\xff").unwrap();
        let tekst = instrukcja_z_pliku(plik.to_str().unwrap()).unwrap();
        assert_eq!(tekst, "Ala\nma kota\n\u{fffd}");
        let mut stdin = || Ok::<String, BladTest>("z wejscia".to_owned());
        assert_eq!(instrukcja(None, &mut stdin).unwrap(), "");
        assert_eq!(instrukcja(Some(""), &mut stdin).unwrap(), "");
        assert_eq!(instrukcja(Some("-"), &mut stdin).unwrap(), "z wejscia");
        let blad = instrukcja_z_pliku(t.sciezka().join("nie-ma").to_str().unwrap()).unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));
    }

    struct PolecenieTest {
        stdin: String,
        wyjscie: Vec<String>,
        bledy: Vec<String>,
        hermes_home: Option<String>,
        teraz: f64,
        teraz_bled: Option<String>,
        wdroz_wynik: i32,
        wdroz_licznik: usize,
    }

    impl PolecenieTest {
        fn nowe() -> Self {
            PolecenieTest {
                stdin: "z wejscia".to_owned(),
                wyjscie: Vec::new(),
                bledy: Vec::new(),
                hermes_home: None,
                teraz: 0.0,
                teraz_bled: None,
                wdroz_wynik: 0,
                wdroz_licznik: 0,
            }
        }
    }

    impl SrodowiskoPolecenia for PolecenieTest {
        type Blad = BladTest;

        fn instrukcja(&mut self, zrodlo: Option<&str>) -> Result<String, BladInstrukcji<Self::Blad>> {
            match zrodlo {
                None | Some("") => Ok(String::new()),
                Some("-") => Ok(self.stdin.clone()),
                Some(z) => match instrukcja_z_pliku(z) {
                    Ok(tekst) => Ok(tekst),
                    Err(blad) if matches!(blad, Blad::System { .. }) => {
                        Err(BladInstrukcji::OsError(oserror_tekst_z_bladu(&blad)))
                    }
                    Err(blad) => Err(BladInstrukcji::Inne(BladTest::from(blad))),
                },
            }
        }

        fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.wyjscie.push(tekst.to_owned());
            Ok(())
        }

        fn wypisz_blad(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.bledy.push(tekst.to_owned());
            Ok(())
        }

        fn hermes_home(&mut self) -> Result<Option<String>, Self::Blad> {
            Ok(self.hermes_home.clone())
        }

        fn teraz(&mut self) -> Result<f64, Self::Blad> {
            match &self.teraz_bled {
                Some(tekst) => Err(BladTest::OsError(tekst.clone())),
                None => Ok(self.teraz),
            }
        }

        fn wdroz(&mut self, _u: &Uklad) -> Result<i32, Self::Blad> {
            self.wdroz_licznik += 1;
            Ok(self.wdroz_wynik)
        }
    }

    #[test]
    fn polecenie_nowy_zapisuje_agenta_i_zleca_wdrozenie() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let plik = t.sciezka().join("instrukcja.md");
        fs::write(&plik, "Odcinki po 60 s.\n").unwrap();
        let mut z = PolecenieTest::nowe();
        let kod = polecenie_nowy(
            &u,
            "FutureDoze",
            "prowadzi kanał YouTube",
            plik.to_str(),
            plik.to_str().unwrap(),
            false,
            &mut z,
        )
        .unwrap();
        assert_eq!(kod, 0);
        assert!(z.bledy.is_empty());
        assert_eq!(z.wdroz_licznik, 0);
        assert!(prosba(&u));
        assert!(z.wyjscie[0].starts_with("Zapisany agent FutureDoze (@futuredoze, profil jarvo-futuredoze) w "));
        assert!(z.wyjscie[1].starts_with("Wdrożenie zlecone:"));
        assert_eq!(lista(&u).unwrap().len(), 1);

        let mut z_teraz = PolecenieTest::nowe();
        z_teraz.wdroz_wynik = 3;
        let kod = polecenie_nowy(&u, "Beta", "druga firma", None, "None", true, &mut z_teraz).unwrap();
        assert_eq!(kod, 3);
        assert_eq!(z_teraz.wdroz_licznik, 1);

        let mut z_hermes = PolecenieTest::nowe();
        z_hermes.hermes_home = Some("/profil".to_owned());
        let kod = polecenie_nowy(&u, "Gamma", "trzecia firma", None, "None", true, &mut z_hermes).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(z_hermes.wdroz_licznik, 0);
        assert!(prosba(&u));
    }

    #[test]
    fn polecenie_nowy_zwraca_kody_bledow() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = PolecenieTest::nowe();
        let brak = t.sciezka().join("nie-ma.md");
        let kod = polecenie_nowy(
            &u,
            "FutureDoze",
            "prowadzi kanał",
            brak.to_str(),
            brak.to_str().unwrap(),
            false,
            &mut z,
        )
        .unwrap();
        assert_eq!(kod, 2);
        assert!(z.bledy[0].starts_with("Nie czytam instrukcji "));
        assert!(z.bledy[0].ends_with(". Nic nie zmieniłem."));
        let mut z2 = PolecenieTest::nowe();
        let kod = polecenie_nowy(&u, "X", "rola", None, "None", false, &mut z2).unwrap();
        assert_eq!(kod, 2);
        assert!(z2.bledy[0].ends_with(" Nic nie zmieniłem."));
        assert!(!katalog(&u).join("fleet.yaml").exists());
        let mut z3 = PolecenieTest::nowe();
        z3.teraz_bled = Some("zegar".to_owned());
        let kod = polecenie_nowy(&u, "Delta", "czwarta firma", None, "None", false, &mut z3).unwrap();
        assert_eq!(kod, 2);
        assert_eq!(z3.bledy[0], "Nie czytam instrukcji None (zegar). Nic nie zmieniłem.");
    }

    struct ListaTest {
        wyjscie: Vec<String>,
        agenci: Option<Vec<Value>>,
        stan_wynik: Option<Value>,
        prosba_wynik: Option<Value>,
    }

    impl ListaTest {
        fn nowe() -> Self {
            ListaTest {
                wyjscie: Vec::new(),
                agenci: None,
                stan_wynik: None,
                prosba_wynik: None,
            }
        }
    }

    impl ZaleznosciListy for ListaTest {
        type Blad = BladTest;

        fn lista(&mut self, u: &Uklad) -> Result<Vec<Value>, Self::Blad> {
            match self.agenci.clone() {
                Some(agenci) => Ok(agenci),
                None => Ok(super::lista(u)?),
            }
        }

        fn stan(&mut self, u: &Uklad) -> Result<Value, Self::Blad> {
            match self.stan_wynik.clone() {
                Some(stan) => Ok(stan),
                None => Ok(super::stan(u)),
            }
        }

        fn prosba(&mut self, u: &Uklad) -> Result<Value, Self::Blad> {
            match self.prosba_wynik.clone() {
                Some(prosba) => Ok(prosba),
                None => Ok(Value::Bool(super::prosba(u))),
            }
        }

        fn wypisz(&mut self, tekst: &str) -> Result<(), Self::Blad> {
            self.wyjscie.push(tekst.to_owned());
            Ok(())
        }
    }

    fn uruchom_liste(u: &Uklad, jako_json: bool) -> (i32, Vec<String>) {
        let mut z = ListaTest::nowe();
        let kod = polecenie_lista(u, jako_json, &mut z).unwrap();
        (kod, z.wyjscie)
    }

    #[test]
    fn polecenie_lista_wypisuje_agentow_i_json() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let (kod, linie) = uruchom_liste(&u, false);
        assert_eq!(kod, 0);
        assert!(linie[0].starts_with("Nie masz jeszcze własnych agentów."));
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        nowy(&u, "FutureDoze", "kanał YouTube", "", &mut zegar).unwrap();
        let (kod, linie) = uruchom_liste(&u, false);
        assert_eq!(kod, 0);
        assert_eq!(linie[0], "- FutureDoze (@futuredoze, jarvo-futuredoze): kanał YouTube");
        let (kod, linie) = uruchom_liste(&u, true);
        assert_eq!(kod, 0);
        let dane: Value = serde_json::from_str(&linie[0]).unwrap();
        assert_eq!(dane["agenci"][0]["name"], json!("jarvo-futuredoze"));
        assert_eq!(dane["prosba"], json!(false));
    }

    #[test]
    fn polecenie_lista_uzywa_funkcji_modulu() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut z = ListaTest::nowe();
        z.agenci = Some(vec![json!({"name": "jarvo-x"})]);
        z.stan_wynik = Some(json!({"stan": "czeka", "opis": "test"}));
        z.prosba_wynik = Some(json!(true));
        let kod = polecenie_lista(&u, true, &mut z).unwrap();
        assert_eq!(kod, 0);
        let dane: Value = serde_json::from_str(&z.wyjscie[0]).unwrap();
        assert_eq!(dane["agenci"], json!([{"name": "jarvo-x"}]));
        assert_eq!(dane["prosba"], json!(true));
    }

    #[test]
    fn lista_zachowuje_kolejnosc_kluczy() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::write(
            kat.join("fleet.yaml"),
            r#"{"agents": [{"zeta": 1, "name": "jarvo-a", "title": "A", "alfa": 2}]}"#,
        )
        .unwrap();
        let wpisy = lista(&u).unwrap();
        let klucze: Vec<&str> = wpisy[0].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["zeta", "name", "title", "alfa"]);
    }

    #[test]
    fn nowy_zachowuje_kolejnosc_kluczy_wpisu_i_pliku() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        let wpis = nowy(&u, "FutureDoze", "prowadzi kanał", "", &mut zegar).unwrap();
        let klucze: Vec<&str> = wpis.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "name",
                "title",
                "hq_short",
                "hq_label",
                "handle",
                "rola",
                "description",
                "oddaj_gdy",
                "model_tier",
                "delegation_tier",
                "autonomy_max",
                "hq_room",
                "en",
                "utworzony",
            ]
        );
        let en_klucze: Vec<&str> = wpis["en"].as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(en_klucze, ["title", "rola", "description"]);
        let tekst = fs::read_to_string(katalog(&u).join("fleet.yaml")).unwrap();
        let tresc: String = tekst
            .lines()
            .filter(|linia| !linia.trim_start().starts_with('#'))
            .collect::<Vec<_>>()
            .join("\n");
        let dane: Value = serde_json::from_str(&tresc).unwrap();
        let plik_klucze: Vec<&str> = dane["agents"][0]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(plik_klucze, klucze);
    }

    #[test]
    fn stan_zachowuje_kolejnosc_kluczy_i_dopisuje_na_koncu() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let stan_plik = u.jarvo_dane().join("state").join("agenci-wdrozenie.json");
        fs::create_dir_all(stan_plik.parent().unwrap()).unwrap();
        fs::write(
            &stan_plik,
            r#"{"opis": "", "agenci": [], "stan": "gotowe", "at": 1.0}"#,
        )
        .unwrap();
        let s = stan(&u);
        let klucze: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["opis", "agenci", "stan", "at"]);
        fs::write(u.jarvo_dane().join("state").join("agenci-request"), "1\n").unwrap();
        let s = stan(&u);
        let klucze: Vec<&str> = s.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["opis", "agenci", "stan", "at"]);
        let d = zapisz_stan(&u, &[("nowy", wartosc_str("x")), ("stan", wartosc_str("czeka"))], 2.0).unwrap();
        let klucze: Vec<&str> = d.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["opis", "agenci", "stan", "at", "nowy"]);
    }

    #[test]
    fn polecenie_lista_json_zachowuje_kolejnosc_kluczy() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        nowy(&u, "FutureDoze", "kanał YouTube", "", &mut zegar).unwrap();
        let (kod, linie) = uruchom_liste(&u, true);
        assert_eq!(kod, 0);
        let dane: Value = serde_json::from_str(&linie[0]).unwrap();
        let klucze: Vec<&str> = dane.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(klucze, ["agenci", "wdrozenie", "prosba"]);
        assert!(linie[0].starts_with("{\n \"agenci\": ["));
    }
}
