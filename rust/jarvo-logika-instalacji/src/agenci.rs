//! Agenci właściciela: `jarvo agent nowy|lista|wdroz` i ta sama droga z panelu i z rozmowy z Jarvem.
//!
//! Logika bez Pythona: wpisy `fleet.yaml` w `<dane>/jarvo/agenci`, `SOUL.md` agenta, stan wdrożenia
//! (`<dane>/jarvo/state/agenci-wdrozenie.json`), prośba o wdrożenie (`<dane>/jarvo/state/agenci-request`) oraz
//! wdrożenie floty z czekaniem na koniec pracy agentów. Zależności z innych modułów Jarva (`aktualizacja`,
//! `wiedza_cli`, `instalator`, `odinstalowanie`) przychodzą przez interfejs zwrotny ze skrzynki `jarvo-agenci`.

use jarvo_fundament::sciezka::tekst_sciezki;
use std::collections::HashSet;
use std::fmt;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use chrono::{Local, TimeZone};
use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, wczytaj_json};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;
pub(crate) use jarvo_fundament::tekst::zloz;

use crate::ekran::Jezyk;

/// Katalog agentów właściciela w `<dane>/jarvo`.
pub(crate) const KATALOG: &str = "agenci";
/// Prośba o wdrożenie dla pomocnika aktualizacji, względem `<dane>/jarvo`.
pub(crate) const PROSBA: [&str; 2] = ["state", "agenci-request"];
const PRZEJETE: [&str; 2] = ["state", "agenci-przejete"];
const JEZYK_PROMPTOW: &str = "state/jezyk-promptow";
/// Zamek trzymany przez cały bieg `jarvo agent wdroz`. System zwalnia go także po awarii i restarcie komputera.
const ZYWE: [&str; 2] = ["state", "agenci-wdrozenie-trwa.lock"];
/// Tyle od zapisu stanu czekamy na proces wdrożenia, który dopiero startuje.
const START_S: f64 = 120.0;
/// Ostatnie wdrożenie agentów właściciela, względem `<dane>/jarvo`.
pub(crate) const STAN: [&str; 2] = ["state", "agenci-wdrozenie.json"];
/// Wyjście wdrożenia uruchomionego przez pomocnika, względem `<logi>`.
pub(crate) const LOG: &str = "agenci-wdrozenie.log";
/// Najdłuższa nazwa agenta.
pub(crate) const NAZWA_MAKS: usize = 40;
/// Najdłuższy opis roli.
pub(crate) const ROLA_MAKS: usize = 200;
/// Najdłuższa instrukcja agenta.
pub(crate) const INSTRUKCJA_MAKS: usize = 60_000;
/// Odstęp między sprawdzeniami, czy agenci skończyli pracę.
pub(crate) const CZEKAJ_S: f64 = 30.0;
/// Najdłuższe czekanie na koniec pracy agentów.
pub(crate) const CZEKAJ_MAKS_S: f64 = 6.0 * 3600.0;
/// Znacznik protokołu floty w `SOUL.md`.
pub(crate) const ZNACZNIK: &str = "<!-- Jarvo:PROTOCOL -->";
/// Nagłówek pliku `fleet.yaml` z komentarzem i opisem formatu.
pub(crate) const NAGLOWEK: &str = "# Agenci właściciela (jarvo agent nowy, panel: Ustawienia › Zespół › Nowy agent). Plik pisze Jarvo:\n# JSON, który jest też poprawnym YAML (scripts/fleetlib.py wlasni_agenci). Usunięcie wpisu = agent znika\n# przy następnym wdrożeniu (jego dane w <dane>/profiles zostają).\n";
/// Słowa zajęte w rozmowie poza nazwami floty z buildu.
pub(crate) const ZAREZERWOWANE: [&str; 8] = ["jarvo", "wszyscy", "all", "ja", "ty", "agent", "agenci", "flota"];
const ZLECENIE: &str = "Wdrożenie zlecone: Jarvo zbuduje flotę, gdy agenci skończą bieżącą pracę (kilka minut). Potem agent ma własną rozmowę w lewej kolumnie panelu. Stan: jarvo agent lista.";

/// Zły wpis nowego agenta: komunikat po polsku (`pl`) i angielsku (`en`) dla panelu i terminala.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BladAgenta {
    pub pl: String,
    pub en: String,
    pub kod: String,
}

fn blad_agenta(pl: String, en: String, kod: &str) -> BladAgenta {
    BladAgenta {
        pl,
        en,
        kod: kod.to_owned(),
    }
}

impl BladAgenta {
    pub(crate) fn w_jezyku(&self, jezyk: Jezyk) -> &str {
        jezyk.wybierz(&self.pl, &self.en)
    }
}

impl fmt::Display for BladAgenta {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.w_jezyku(Jezyk::procesu()))
    }
}

impl std::error::Error for BladAgenta {}

impl From<BladAgenta> for Blad {
    fn from(b: BladAgenta) -> Self {
        Blad::komunikat(Rodzaj::ZlaWartosc, b.to_string())
    }
}

/// Błąd wywołania Pythona z opisem do panelu i logu.
#[derive(Debug)]
pub struct Wywolanie<E> {
    pub blad: E,
    pub tekst: String,
    pub opis: String,
    pub oserror: Option<String>,
}

impl<E> Wywolanie<E> {
    pub fn nowe(blad: E, nazwa: &str, tekst: String, oserror: Option<String>) -> Self {
        let n = tekst.chars().count();
        let koncowka: String = tekst.chars().skip(n.saturating_sub(400)).collect();
        Wywolanie {
            blad,
            tekst,
            opis: format!("{nazwa}: {koncowka}"),
            oserror,
        }
    }
}

impl<E: From<Blad>> Wywolanie<E> {
    pub(crate) fn z_bladu(blad: Blad) -> Self {
        let tekst = blad.to_string();
        let oserror = matches!(blad, Blad::System { .. }).then(|| oserror_tekst(&blad));
        Self::nowe(E::from(blad), "OSError", tekst, oserror)
    }
}

/// Wywołanie z sąsiada Pythona rozdzielone na wyjątek `BladAktualizacji`, inny wyjątek i przerwanie.
#[derive(Debug)]
pub enum BladWywolania<E> {
    Aktualizacji(Box<Wywolanie<E>>),
    Wyjatek(Box<Wywolanie<E>>),
    Przerwanie(Box<Wywolanie<E>>),
}

impl<E> BladWywolania<E> {
    fn wlasny(self) -> E {
        match self {
            BladWywolania::Aktualizacji(w) | BladWywolania::Wyjatek(w) | BladWywolania::Przerwanie(w) => w.blad,
        }
    }
}

/// Wynik wdrożenia floty: zainstalowani agenci i zrestartowane usługi.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct WynikWdrozenia {
    pub agenci: Vec<String>,
    pub zrestartowane: Vec<String>,
}

/// Błąd uruchomienia procesu w tle rozdzielony na `OSError` i inne wyjątki.
#[derive(Debug)]
pub enum BladTla<E> {
    OsError(String),
    Inne(E),
}

/// Błąd `_instrukcja` rozdzielony na `OSError` i inne wyjątki.
#[derive(Debug)]
pub enum BladInstrukcji<E> {
    OsError(String),
    Inne(E),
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
    Wyjatek(Wywolanie<E>),
    Przerwanie(E),
}

struct KoniecWdrozenia {
    kod: i32,
    finalny: Option<(Vec<String>, WynikWdrozenia)>,
}

type Karty<'a, E> = &'a mut dyn FnMut(&Uklad) -> Result<Vec<String>, BladWywolania<E>>;
type FloteW<'a, E> = &'a mut dyn FnMut(&Uklad) -> Result<WynikWdrozenia, BladWywolania<E>>;
type LogW<'a, E> = &'a mut dyn FnMut(&str) -> Result<(), BladWywolania<E>>;
type CzekajW<'a, E> = &'a mut dyn FnMut(f64) -> Result<(), BladWywolania<E>>;
type ZegarW<'a, E> = &'a mut dyn FnMut() -> Result<f64, BladWywolania<E>>;
type UruchomW<'a, E> = &'a mut dyn FnMut(&Uklad, &Path) -> Result<Option<i32>, BladTla<E>>;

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

fn teraz() -> f64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

fn nazwy_val(nazwy: &[String]) -> Value {
    Value::Array(nazwy.iter().cloned().map(Value::String).collect())
}

/// „Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków).
pub(crate) fn slug(nazwa: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    let zlozona = zloz(nazwa);
    let z = RE.replace_all(&zlozona, "-");
    let przyciete: String = z.trim_matches('-').chars().take(30).collect();
    przyciete.trim_matches('-').to_owned()
}

/// `<dane>/jarvo/agenci`.
pub(crate) fn katalog(u: &Uklad) -> PathBuf {
    sciezka_w(u, &[KATALOG])
}

/// Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml`; bez pliku lista jest pusta. Plik nieczytelny albo z błędem to
/// błąd, nie pusta lista: następny zapis skasowałby z niego wszystkich agentów (audyt 24.12).
pub fn lista(u: &Uklad) -> Result<Vec<Value>, BladAgenta> {
    let plik = sciezka_w(u, &[KATALOG, "fleet.yaml"]);
    let zly = |pl: &str, en: &str| {
        let p = tekst_sciezki(&plik);
        blad_agenta(
            format!("Nie czytam listy agentów {p} ({pl}). Popraw plik; do tego czasu nic w nim nie zmienię."),
            format!("Cannot read the agent list {p} ({en}). Fix the file; until then I will not change it."),
            "zly_plik",
        )
    };
    let zly_odczyt = |powod: String| zly(&powod, &powod);
    let tekst = match przenosne::czytaj_tekst(&plik, Kodowanie::Utf8, 10) {
        Ok(t) => t,
        Err(_) if !plik.exists() => return Ok(Vec::new()),
        Err(e) => return Err(zly_odczyt(e.to_string())),
    };
    // plik to JSON z liniami komentarza `#` (nagłówek pisany przez Jarva)
    let tresc = linie(&tekst)
        .into_iter()
        .filter(|x| !system::py_strip(x).starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let dane: Value = if system::py_strip(&tresc).is_empty() {
        Value::Null
    } else {
        serde_json::from_str(&tresc).map_err(|e| zly_odczyt(e.to_string()))?
    };
    match dane.get("agents") {
        Some(Value::Array(agenci)) if agenci.iter().all(Value::is_object) => Ok(agenci.clone()),
        None | Some(Value::Null) if dane.is_null() || dane.is_object() => Ok(Vec::new()),
        _ => Err(zly("agents: ma być listą wpisów", "agents: must be a list of entries")),
    }
}

fn dodaj_klucze(slowa: &mut HashSet<String>, wpis: &Map<String, Value>, klucze: &[&str]) {
    for klucz in klucze {
        if let Some(Value::String(s)) = wpis.get(*klucz)
            && !s.is_empty()
        {
            slowa.insert(zloz(s));
        }
    }
}

/// Nazwy, uchwyty i aliasy floty z ostatniego buildu (fleet.json panelu) i agentów właściciela, złożone (zloz).
fn zajete(agenci: &[Value], u: &Uklad) -> HashSet<String> {
    let flota = wczytaj_json(
        &u.build
            .join("plugins")
            .join("jarvo-hq")
            .join("dashboard")
            .join("fleet.json"),
    );
    let mut slowa: HashSet<String> = ZAREZERWOWANE.iter().map(|s| (*s).to_owned()).collect();
    if let Value::Object(mapa) = &flota
        && let Some(Value::Array(agenci)) = mapa.get("agents")
    {
        for wpis in agenci.iter().filter_map(Value::as_object) {
            dodaj_klucze(&mut slowa, wpis, &["name", "handle", "short"]);
            if let Some(Value::Array(aliasy)) = wpis.get("aliasy") {
                for s in aliasy.iter().filter_map(Value::as_str).filter(|s| !s.is_empty()) {
                    slowa.insert(zloz(s));
                }
            }
        }
    }
    for wpis in agenci.iter().filter_map(Value::as_object) {
        dodaj_klucze(&mut slowa, wpis, &["name", "handle", "hq_short"]);
    }
    slowa
}

/// Jedna linia tekstu: `str(tekst or "")` z odstępami złożonymi do jednej spacji.
pub(crate) fn jedna_linia(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

/// `SOUL.md` agenta: kim jest, rola, instrukcja właściciela i znacznik protokołu floty.
pub(crate) fn soul(nazwa: &str, rola: &str, instrukcja: &str) -> String {
    let bez = instrukcja.replace(ZNACZNIK, "");
    let instrukcja = system::py_strip(&bez);
    let mut wynik = format!(
        "# {nazwa}\n\nJestem {nazwa}, agent we flocie Jarva. Moja rola: {rola}. Szefem jest @@WLASCICIEL@@: daje cel i ma ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania, a pracę innych agentów zamawiam przez niego.\n\n## Głos\nPiszę w języku rozmówcy, krótko i konkretnie: najpierw wynik, potem szczegóły. Nie zgaduję faktów; czego nie wiem, sprawdzam albo mówię wprost.\n\n"
    );
    if !instrukcja.is_empty() {
        wynik.push_str(&format!("## Instrukcja od @@WLASCICIEL_D@@\n\n{instrukcja}\n\n"));
    }
    wynik.push_str(ZNACZNIK);
    wynik.push('\n');
    wynik
}

fn format_czas(sekundy: f64) -> String {
    Local
        .timestamp_opt(sekundy.floor() as i64, 0)
        .single()
        .map(|czas| czas.format("%Y-%m-%d %H:%M").to_string())
        .unwrap_or_default()
}

/// Odczyt, zmiana i zapis jednego pliku idą pod zamkiem: bez niego dwa równoczesne zapisy gubiły jeden z nich.
fn zamek_zapisu(u: &Uklad, nazwa: &str) -> Result<przenosne::Blokada, Blad> {
    przenosne::Zamek::new(&u.stan.join(nazwa), true).zajmij(&mut || Ok(()))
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
        return Err(BladNowego::Agenta(blad_agenta(
            format!("Nazwa agenta: od 2 do {NAZWA_MAKS} znaków, w tym co najmniej dwie litery albo cyfry."),
            format!("Agent name: 2 to {NAZWA_MAKS} characters, with at least two letters or digits."),
            "zle_dane",
        )));
    }
    if !(3..=ROLA_MAKS).contains(&rola.chars().count()) {
        return Err(BladNowego::Agenta(blad_agenta(
            format!("Opis roli: od 3 do {ROLA_MAKS} znaków, jednym zdaniem."),
            format!("Role: 3 to {ROLA_MAKS} characters, one sentence."),
            "zle_dane",
        )));
    }
    if instrukcja.chars().count() > INSTRUKCJA_MAKS {
        let tys = INSTRUKCJA_MAKS / 1000;
        return Err(BladNowego::Agenta(blad_agenta(
            format!("Instrukcja jest za długa (najwyżej {tys} tys. znaków)."),
            format!("The instructions are too long (at most {tys}k characters)."),
            "zle_dane",
        )));
    }
    let imie = format!("jarvo-{s}");
    let uchwyt: String = s.replace('-', "").chars().take(20).collect();
    let _zamek = zamek_zapisu(u, "agenci-lista.lock").map_err(BladNowego::Rdzen)?;
    let mut agenci = lista(u).map_err(BladNowego::Agenta)?;
    let zajete = zajete(&agenci, u);
    let moje = [imie.clone(), s.clone(), uchwyt.clone(), zloz(&nazwa)];
    if moje.iter().any(|x| zajete.contains(x)) {
        return Err(BladNowego::Agenta(blad_agenta(
            format!("Agent o nazwie „{nazwa}” już jest we flocie. Wybierz inną nazwę."),
            format!("An agent named “{nazwa}” is already in the fleet. Pick another name."),
            "zajete",
        )));
    }
    let czas = zegar().map_err(BladNowego::Wywolanie)?;
    let utworzony = format_czas(czas);
    let wpis = serde_json::json!({
        "name": imie.as_str(),
        "title": nazwa.as_str(),
        "hq_short": nazwa.as_str(),
        "hq_label": nazwa.as_str(),
        "handle": uchwyt.as_str(),
        "rola": rola.as_str(),
        "description": rola.as_str(),
        "oddaj_gdy": rola.as_str(),
        "model_tier": "strong",
        "delegation_tier": "fast",
        "autonomy_max": "A1",
        "hq_room": "office",
        "en": {"title": nazwa.as_str(), "rola": rola.as_str(), "description": rola.as_str()},
        "utworzony": utworzony.as_str(),
    });
    let kat = katalog(u);
    let soul_cel = kat.join("profiles").join(&imie).join("SOUL.md");
    przenosne::zapisz_atomowo(&soul_cel, soul(&nazwa, &rola, &instrukcja).as_bytes(), None, 20)
        .map_err(BladNowego::Rdzen)?;
    agenci.push(wpis.clone());
    let mut obj = Map::new();
    obj.insert("agents".into(), Value::Array(agenci));
    let tresc = format!("{NAGLOWEK}{}\n", dumps(&Value::Object(obj), false, false, Some(1)));
    przenosne::zapisz_atomowo(&kat.join("fleet.yaml"), tresc.as_bytes(), None, 20).map_err(BladNowego::Rdzen)?;
    Ok(wpis)
}

/// Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {} (nic nie zlecono).
pub fn stan(u: &Uklad) -> Value {
    let mut mapa = zapisany_stan(u);
    match mapa.get("stan").and_then(Value::as_str) {
        Some("gotowe") if prosba(u) => {
            mapa.insert("stan".into(), wartosc_str("czeka"));
            mapa.insert("opis".into(), wartosc_str("czeka na kolejny przebieg wdrożenia"));
        }
        Some("czeka" | "wdraza") if !prosba(u) && !trwa(&u.jarvo_dane(), mapa.get("at")) => {
            mapa.insert("stan".into(), wartosc_str("blad"));
            mapa.insert("opis".into(), wartosc_str(opis_przerwania(Jezyk::procesu())));
        }
        _ => {}
    }
    Value::Object(mapa)
}

fn zapisany_stan(u: &Uklad) -> Map<String, Value> {
    match wczytaj_json(&sciezka_w(u, &STAN)) {
        Value::Object(mapa) => mapa,
        _ => Map::new(),
    }
}

fn opis_przerwania(jezyk: Jezyk) -> &'static str {
    jezyk.wybierz("wdrożenie zostało przerwane", "the deployment was interrupted")
}

/// Czy zapisane „czeka” albo „wdraza” ma wykonawcę: proces właśnie startuje, działa, albo robi to aktualizacja Jarva.
fn trwa(jarvo_dir: &Path, zapisano: Option<&Value>) -> bool {
    let zajety_zamek = |plik: PathBuf| {
        plik.is_file()
            && przenosne::Zamek::new(&plik, false)
                .zajmij(&mut || Ok(()))
                .is_err_and(|e| zajety(&e))
    };
    zapisano
        .and_then(Value::as_f64)
        .is_some_and(|at| (teraz() - at).abs() < START_S)
        || zajety_zamek(jarvo_dir.join(ZYWE[0]).join(ZYWE[1]))
        // <root>/dane/jarvo i <root>/stan
        || jarvo_dir
            .ancestors()
            .nth(2)
            .is_some_and(|root| zajety_zamek(root.join("stan").join(crate::aktualizacja::ZAMEK)))
}

/// Znak życia wdrożenia. Zajęty przez panel, który właśnie sprawdza, zwalnia się od razu; trzymany dłużej należy do
/// drugiego wdrożenia i wtedy próbę powtarza następny obieg czekania.
fn znak_zycia(u: &Uklad) -> Option<przenosne::Blokada> {
    let zamek = przenosne::Zamek::new(&sciezka_w(u, &ZYWE), false);
    for proba in 0..5 {
        if proba > 0 {
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
        match zamek.zajmij(&mut || Ok(())) {
            Ok(blokada) => return Some(blokada),
            Err(e) if zajety(&e) => {}
            Err(_) => return None,
        }
    }
    None
}

/// Zapis stanu wdrożenia (`_zapisz_stan`): łączy z poprzednim stanem, ustawia `at` i zapisuje plik.
pub(crate) fn zapisz_stan(u: &Uklad, pola: &[(&str, Value)], teraz: f64) -> Result<Value, Blad> {
    let _zamek = zamek_zapisu(u, "agenci-wdrozenie.lock")?;
    let mut mapa = zapisany_stan(u);
    for (klucz, wartosc) in pola {
        mapa.insert((*klucz).to_owned(), wartosc.clone());
    }
    mapa.insert("at".into(), Value::from(teraz));
    let tekst = format!("{}\n", dumps(&Value::Object(mapa.clone()), false, false, Some(1)));
    przenosne::zapisz_atomowo(&sciezka_w(u, &STAN), tekst.as_bytes(), None, 20)?;
    Ok(Value::Object(mapa))
}

/// Potwierdzenie wykonania, nie ustawienie języka. Zapisuje je dopiero udana instalacja floty.
pub fn potwierdz_jezyk(jarvo_dir: &Path, en: bool) -> Result<(), Blad> {
    let kod = if en { b"en\n" } else { b"pl\n" };
    przenosne::zapisz_atomowo(&jarvo_dir.join(JEZYK_PROMPTOW), kod, None, 20)
}

/// Przed wprowadzeniem potwierdzeń flota miała wyłącznie polskie prompty.
pub fn stan_jezyka(jarvo_dir: &Path, jezyk: &str) -> &'static str {
    let zainstalowany = match std::fs::read_to_string(jarvo_dir.join(JEZYK_PROMPTOW)) {
        Ok(kod) => kod.trim() == jezyk,
        Err(e) => e.kind() == io::ErrorKind::NotFound && jezyk == "pl",
    };
    if zainstalowany {
        return "gotowe";
    }
    if jarvo_dir.join(PROSBA[0]).join(PROSBA[1]).is_file() {
        return "czeka";
    }
    let wdrozenie = wczytaj_json(&jarvo_dir.join(STAN[0]).join(STAN[1]));
    match wdrozenie["stan"].as_str() {
        Some("czeka" | "wdraza") if trwa(jarvo_dir, wdrozenie.get("at")) => "czeka",
        _ => "blad",
    }
}

/// Zleca jedną przebudowę po zakończeniu bieżącej pracy agentów.
pub fn zlec_przebudowe(jarvo_dir: &Path) -> Result<(), Blad> {
    let tresc = format!("{}\n", tekst_pythona(&Value::from(teraz())));
    let prosba = jarvo_dir.join(PROSBA[0]).join(PROSBA[1]);
    przenosne::zapisz_atomowo(&prosba, tresc.as_bytes(), None, 20)
}

/// Prośba o wdrożenie dla pomocnika aktualizacji; stan „czeka”.
pub fn zlec_wdrozenie(u: &Uklad) -> Result<Value, Blad> {
    zlec_przebudowe(&u.jarvo_dane())?;
    let agenci = lista(u)?;
    let nazwy: Vec<Value> = agenci
        .iter()
        .map(|a| a.get("name").cloned().unwrap_or(Value::Null))
        .collect();
    zapisz_stan(
        u,
        &[
            ("stan", wartosc_str("czeka")),
            ("agenci", Value::Array(nazwy)),
            ("opis", wartosc_str("")),
        ],
        teraz(),
    )
}

/// Czy jest prośba o wdrożenie.
pub fn prosba(u: &Uklad) -> bool {
    sciezka_w(u, &PROSBA).is_file()
}

/// Rezerwacja do startu wykonawcy. Kolejne zgłoszenie powstanie pod osobną ścieżką.
/// Stan „czeka” powstaje, zanim prośba zniknie: bez niego `stan_jezyka` do startu wdrożenia czytałby wynik poprzedniego.
pub fn wez_prosbe(u: &Uklad) -> bool {
    let pola = [("stan", wartosc_str("czeka")), ("opis", wartosc_str(""))];
    prosba(u)
        && zapisz_stan(u, &pola, teraz()).is_ok()
        && przenosne::zamien(&sciezka_w(u, &PROSBA), &sciezka_w(u, &PRZEJETE)).is_ok()
}

fn zajety(blad: &Blad) -> bool {
    matches!(
        blad,
        Blad::Komunikat {
            rodzaj: Rodzaj::Zajety,
            ..
        }
    ) || blad
        .zrodlo_systemu()
        .is_some_and(|e| e.kind() == io::ErrorKind::WouldBlock)
}

fn oserror_tekst(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => zrodlo
            .raw_os_error()
            .map(system::opis_bledu)
            .filter(|opis| !opis.is_empty())
            .unwrap_or_else(|| zrodlo.to_string()),
        _ => blad.to_string(),
    }
}

fn zlap<E>(e: BladWywolania<E>) -> BladTry<E> {
    match e {
        BladWywolania::Przerwanie(w) => BladTry::Przerwanie(w.blad),
        BladWywolania::Aktualizacji(w) | BladWywolania::Wyjatek(w) => BladTry::Wyjatek(*w),
    }
}

fn obsluz_blad_aktualizacji<E: From<Blad>>(u: &Uklad, e: BladWywolania<E>, log: LogW<'_, E>) -> Result<i32, E> {
    match e {
        BladWywolania::Aktualizacji(w) => {
            zapisz_stan(
                u,
                &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&w.tekst))],
                teraz(),
            )
            .map_err(E::from)?;
            log(&format!("BŁĄD: {}", w.tekst)).map_err(|e| e.wlasny())?;
            Ok(1)
        }
        inne => Err(inne.wlasny()),
    }
}

fn tekst_wartosci(v: &[String], brak: &str) -> String {
    if v.is_empty() { brak.to_owned() } else { v.join(", ") }
}

fn zapisz_agentow(u: &Uklad, stan: &str, agenci: &[String], opis: &str, teraz: f64) -> Result<Value, Blad> {
    zapisz_stan(
        u,
        &[
            ("stan", wartosc_str(stan)),
            ("agenci", nazwy_val(agenci)),
            ("opis", wartosc_str(opis)),
        ],
        teraz,
    )
}

fn wdroz_try<E: From<Blad>>(u: &Uklad, flote: FloteW<'_, E>, log: LogW<'_, E>) -> Result<KoniecWdrozenia, BladTry<E>> {
    zapisz_stan(
        u,
        &[("stan", wartosc_str("wdraza")), ("opis", wartosc_str(""))],
        teraz(),
    )
    .map_err(|b| zlap(BladWywolania::Wyjatek(Box::new(Wywolanie::z_bladu(b)))))?;
    let wynik = match flote(u) {
        Ok(wynik) => wynik,
        Err(BladWywolania::Przerwanie(w)) => return Err(BladTry::Przerwanie(w.blad)),
        Err(BladWywolania::Aktualizacji(w) | BladWywolania::Wyjatek(w)) => return Err(BladTry::Wyjatek(*w)),
    };
    let agenci = lista(u).map_err(|b| zlap(BladWywolania::Wyjatek(Box::new(Wywolanie::z_bladu(b.into())))))?;
    let nazwy: Vec<String> = agenci
        .iter()
        .filter_map(|a| a.get("name").and_then(Value::as_str))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    let zainstalowani: HashSet<String> = wynik.agenci.iter().cloned().collect();
    let gotowi: Vec<String> = nazwy.iter().filter(|n| zainstalowani.contains(*n)).cloned().collect();
    let zapisz = |stan: &str, agenci: &[String], opis: &str| {
        zapisz_agentow(u, stan, agenci, opis, teraz())
            .map_err(|b| zlap(BladWywolania::Wyjatek(Box::new(Wywolanie::z_bladu(b)))))
    };
    if prosba(u) {
        zapisz("czeka", &gotowi, "czeka na kolejny przebieg wdrożenia")?;
        log("Nowe zgłoszenie czeka na kolejne wdrożenie.").map_err(zlap)?;
        return Ok(KoniecWdrozenia { kod: 0, finalny: None });
    }
    if gotowi.len() != nazwy.len() {
        let pominiete: Vec<String> = nazwy.iter().filter(|n| !zainstalowani.contains(*n)).cloned().collect();
        let opis = format!("Instalacja pominęła: {}", pominiete.join(", "));
        zapisz("blad", &gotowi, &opis)?;
        log(&opis).map_err(zlap)?;
        return Ok(KoniecWdrozenia { kod: 1, finalny: None });
    }
    zapisz("gotowe", &gotowi, "")?;
    Ok(KoniecWdrozenia {
        kod: 0,
        finalny: Some((nazwy, wynik)),
    })
}

fn wdroz_pod_zamkiem<E: From<Blad>>(u: &Uklad, flote: FloteW<'_, E>, log: LogW<'_, E>) -> Result<KoniecWdrozenia, E> {
    match wdroz_try(u, flote, log) {
        Ok(koniec) => Ok(koniec),
        Err(BladTry::Przerwanie(e)) => Err(e),
        Err(BladTry::Wyjatek(w)) => {
            let opis = w.opis;
            zapisz_stan(
                u,
                &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&opis))],
                teraz(),
            )
            .map_err(E::from)?;
            log(&format!(
                "BŁĄD: wdrożenie agentów nie przeszło ({opis}). Poprzednia flota działa dalej."
            ))
            .map_err(|e| e.wlasny())?;
            Ok(KoniecWdrozenia { kod: 1, finalny: None })
        }
    }
}

/// `jarvo agent wdroz`: czeka, aż agenci skończą pracę (najwyżej CZEKAJ_MAKS_S), potem pod zamkiem aktualizacji
/// build i instalacja floty z restartem bramy i panelu przez nadzorcę. 0 = gotowe, 1 = błąd, 75 = trwa aktualizacja.
#[allow(clippy::too_many_arguments)] // sygnatura odwzorowuje wywołania Pythona: karty, flota, log, czekaj, zegar, zamek i przerwanie
pub fn wdroz<E: From<Blad>>(
    u: &Uklad,
    karty: Karty<'_, E>,
    flote: FloteW<'_, E>,
    log: LogW<'_, E>,
    czekaj: CzekajW<'_, E>,
    zegar: ZegarW<'_, E>,
    zamek: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let wynik = wdroz_i_czekaj(u, karty, flote, log, czekaj, zegar, zamek, przerwanie);
    // błąd po zapisanym wyniku (np. zamknięte wyjście) go nie zmienia
    let bez_wyniku = || {
        matches!(
            zapisany_stan(u).get("stan").and_then(Value::as_str),
            Some("czeka" | "wdraza")
        )
    };
    if wynik.is_err() && bez_wyniku() {
        let opis = opis_przerwania(Jezyk::procesu());
        let pola = [("stan", wartosc_str("blad")), ("opis", wartosc_str(opis))];
        // ważniejszy jest powód przerwania niż nieudany zapis stanu
        let _ = zapisz_stan(u, &pola, teraz());
    }
    wynik
}

#[allow(clippy::too_many_arguments)] // te same argumenty co `wdroz`
fn wdroz_i_czekaj<E: From<Blad>>(
    u: &Uklad,
    karty: Karty<'_, E>,
    flote: FloteW<'_, E>,
    log: LogW<'_, E>,
    czekaj: CzekajW<'_, E>,
    zegar: ZegarW<'_, E>,
    zamek: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let koniec = zegar().map_err(|e| e.wlasny())? + CZEKAJ_MAKS_S;
    let mut zglosil = false;
    let mut zycie = None;
    loop {
        zycie = zycie.or_else(|| znak_zycia(u));
        let praca = match karty(u) {
            Ok(praca) => praca,
            Err(e) => return obsluz_blad_aktualizacji(u, e, log),
        };
        if praca.is_empty() {
            break;
        }
        let teraz_w = match zegar() {
            Ok(teraz) => teraz,
            Err(e) => return obsluz_blad_aktualizacji(u, e, log),
        };
        if teraz_w >= koniec {
            let tekst = "Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.";
            let pola = [("stan", wartosc_str("blad")), ("opis", wartosc_str(tekst))];
            zapisz_stan(u, &pola, teraz()).map_err(E::from)?;
            log(&format!("BŁĄD: {tekst}")).map_err(|e| e.wlasny())?;
            return Ok(1);
        }
        if !zglosil {
            let pierwsze = praca.iter().take(3).cloned().collect::<Vec<_>>().join("; ");
            let tekst = format!("Agenci pracują ({pierwsze}): wdrożę nowych agentów, gdy skończą.");
            if let Err(e) = log(&tekst) {
                return obsluz_blad_aktualizacji(u, e, log);
            }
            let pola = [
                ("stan", wartosc_str("czeka")),
                ("opis", wartosc_str("czeka na koniec pracy agentów")),
            ];
            zapisz_stan(u, &pola, teraz()).map_err(E::from)?;
            zglosil = true;
        }
        if let Err(e) = czekaj(CZEKAJ_S) {
            return obsluz_blad_aktualizacji(u, e, log);
        }
        przerwanie().map_err(|e| E::from(Blad::bez_sciezki(e)))?;
    }
    let zamek_sciezka = system::pathlib(u.stan.join(zamek).as_os_str());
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
                    log("Trwa aktualizacja Jarva: nowi agenci wejdą razem z nią.").map_err(|e| e.wlasny())?;
                    let pola = [
                        ("stan", wartosc_str("czeka")),
                        ("opis", wartosc_str("trwa aktualizacja")),
                    ];
                    zapisz_stan(u, &pola, teraz()).map_err(E::from)?;
                    // aktualizacja nie zapisuje wyniku dla panelu: zrobi to wdrożenie, które pomocnik uruchomi po niej
                    zlec_przebudowe(&u.jarvo_dane()).map_err(E::from)?;
                    return Ok(75);
                }
                czekaj(0.2).map_err(|e| e.wlasny())?;
                przerwanie().map_err(|e| E::from(Blad::bez_sciezki(e)))?;
            }
            Err(blad) => return Err(E::from(blad)),
        }
    }
    let Some(blokada) = blokada else {
        return Ok(75);
    };
    let wynik = wdroz_pod_zamkiem(u, flote, log);
    let zwolnienie = blokada.zwolnij().map_err(E::from);
    let koniec = match (wynik, zwolnienie) {
        (_, Err(e)) => return Err(e),
        (Err(e), _) => return Err(e),
        (Ok(v), Ok(())) => v,
    };
    if let Some((nazwy, wynik)) = koniec.finalny {
        let nazwy_tekst = tekst_wartosci(&nazwy, "brak");
        let zrestartowane = tekst_wartosci(&wynik.zrestartowane, "nic");
        log(&format!(
            "Gotowe: agenci właściciela we flocie ({nazwy_tekst}); zrestartowane: {zrestartowane}."
        ))
        .map_err(|e| e.wlasny())?;
    }
    Ok(koniec.kod)
}

/// Pomocnik aktualizacji: `jarvo agent wdroz` jako osobny proces; PID albo None, gdy start się nie udał.
pub fn uruchom_w_tle<E: From<Blad>>(u: &Uklad, uruchom: UruchomW<'_, E>) -> Result<Option<i32>, E> {
    let log = system::pathlib(u.logi.join(LOG).as_os_str());
    let bez_startu = |opis: &str| {
        let pola = [("stan", wartosc_str("blad")), ("opis", wartosc_str(opis))];
        zapisz_stan(u, &pola, teraz())
    };
    match uruchom(u, &log) {
        Ok(Some(pid)) if pid > 0 => {
            let plik = sciezka_w(u, &PRZEJETE);
            match std::fs::remove_file(&plik) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => Err(E::from(Blad::systemu(e, &plik))),
                _ => Ok(Some(pid)),
            }
        }
        Ok(_) => {
            bez_startu("Brak potwierdzenia startu wdrożenia.").map_err(E::from)?;
            Ok(None)
        }
        Err(BladTla::OsError(tekst)) => {
            let opis: String = format!("jarvo agent wdroz nie wystartował ({tekst})")
                .chars()
                .take(300)
                .collect();
            bez_startu(&opis).map_err(E::from)?;
            Ok(None)
        }
        Err(BladTla::Inne(e)) => {
            // ważniejszy jest powód przerwania niż nieudany zapis stanu
            let _ = bez_startu("Wdrożenie nie wystartowało.");
            Err(e)
        }
    }
}

/// Treść instrukcji z pliku (ścieżka z `~`), UTF-8 z zamianą błędnych bajtów i uniwersalnymi końcami linii.
pub(crate) fn instrukcja_z_pliku(zrodlo: &str) -> Result<String, Blad> {
    let p = system::rozwin_dom(std::ffi::OsStr::new(zrodlo))?;
    let dane = std::fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
    let tekst = String::from_utf8_lossy(&dane).into_owned();
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

/// `_instrukcja`: pusty dla braku źródła, `-` czyta wejście, inaczej plik.
pub(crate) fn instrukcja<E: From<Blad>>(
    zrodlo: Option<&str>,
    stdin: &mut dyn FnMut() -> Result<String, BladInstrukcji<E>>,
) -> Result<String, BladInstrukcji<E>> {
    match zrodlo {
        None | Some("") => Ok(String::new()),
        Some("-") => stdin(),
        Some(z) => instrukcja_z_pliku(z).map_err(|b| match b {
            Blad::System { .. } => BladInstrukcji::OsError(oserror_tekst(&b)),
            inne => BladInstrukcji::Inne(E::from(inne)),
        }),
    }
}

/// `jarvo agent nowy`: zapis agenta, potem wdrożenie od razu (`--teraz` poza agentem floty) albo zlecenie.
#[allow(clippy::too_many_arguments)] // sygnatura odwzorowuje wywołanie `jarvo agent nowy` z wejściem, wyjściem i wdrożeniem
pub fn polecenie_nowy<E: From<Blad>>(
    u: &Uklad,
    nazwa: &str,
    rola: &str,
    instrukcja_zrodlo: Option<&str>,
    instrukcja_opis: &str,
    od_razu: bool,
    stdin: &mut dyn FnMut() -> Result<String, BladInstrukcji<E>>,
    wypisz: &mut dyn FnMut(&str, bool) -> Result<(), E>,
    wdroz: &mut dyn FnMut(&Uklad) -> Result<i32, E>,
) -> Result<i32, E> {
    let blad_instrukcji = |opis: &str| format!("Nie czytam instrukcji {instrukcja_opis} ({opis}). Nic nie zmieniłem.");
    let tekst = match instrukcja(instrukcja_zrodlo, stdin) {
        Ok(tekst) => tekst,
        Err(BladInstrukcji::OsError(opis)) => {
            wypisz(&blad_instrukcji(&opis), true)?;
            return Ok(2);
        }
        Err(BladInstrukcji::Inne(e)) => return Err(e),
    };
    let mut zegar = || Ok::<f64, E>(teraz());
    let wpis = match nowy(u, nazwa, rola, &tekst, &mut zegar) {
        Ok(wpis) => wpis,
        Err(BladNowego::Agenta(e)) => {
            let jezyk = Jezyk::procesu();
            let tekst = format!(
                "{} {}",
                e.w_jezyku(jezyk),
                jezyk.wybierz("Nic nie zmieniłem.", "Nothing changed.")
            );
            wypisz(&tekst, true)?;
            return Ok(2);
        }
        Err(BladNowego::Rdzen(blad)) => {
            if let Blad::System { .. } = &blad {
                wypisz(&blad_instrukcji(&oserror_tekst(&blad)), true)?;
                return Ok(2);
            }
            return Err(E::from(blad));
        }
        Err(BladNowego::Wywolanie(e)) => return Err(e),
    };
    let pole = |klucz: &str| wpis.get(klucz).map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
    let (tytul, uchwyt, profil) = (pole("title"), pole("handle"), pole("name"));
    let katalog_tekst = tekst_sciezki(&katalog(u));
    let tekst = format!("Zapisany agent {tytul} (@{uchwyt}, profil {profil}) w {katalog_tekst}.");
    wypisz(&tekst, false)?;
    let hermes = std::env::var_os("HERMES_HOME").is_some_and(|v| !v.is_empty());
    if od_razu && !hermes {
        return wdroz(u);
    }
    zlec_wdrozenie(u).map_err(E::from)?;
    wypisz(ZLECENIE, false)?;
    Ok(0)
}

/// `jarvo agent lista [--json]`: agenci właściciela i stan ostatniego wdrożenia.
pub fn polecenie_lista<E: From<Blad>>(
    u: &Uklad,
    jako_json: bool,
    wypisz: &mut dyn FnMut(&str) -> Result<(), E>,
) -> Result<i32, E> {
    let agenci = lista(u).map_err(|b| E::from(b.into()))?;
    let s = stan(u);
    if jako_json {
        let mut obj = Map::new();
        obj.insert("agenci".into(), Value::Array(agenci));
        obj.insert("wdrozenie".into(), s);
        obj.insert("prosba".into(), Value::Bool(prosba(u)));
        wypisz(&dumps(&Value::Object(obj), false, false, Some(1)))?;
        return Ok(0);
    }
    if agenci.is_empty() {
        wypisz("Nie masz jeszcze własnych agentów. Nowy: jarvo agent nowy --nazwa NAZWA --rola \"opis roli\".")?;
    }
    for x in &agenci {
        let pole = |klucz: &str| x.get(klucz).map(tekst_pythona).unwrap_or_else(|| "None".to_owned());
        wypisz(&format!(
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
        wypisz(&format!("Wdrożenie: {stan_tekst}{opis}."))?;
    }
    Ok(0)
}

#[cfg(test)]
mod testy {
    use std::cell::RefCell;
    use std::collections::VecDeque;
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::sciezki;
    use jarvo_fundament::testowe::Katalog;

    type W = BladWywolania<BladTest>;
    type I = BladInstrukcji<BladTest>;

    #[derive(Debug)]
    enum BladTest {
        Rdzen,
        Aktualizacji,
        Wyjatek,
        Przerwanie,
    }

    impl From<Blad> for BladTest {
        fn from(_: Blad) -> Self {
            BladTest::Rdzen
        }
    }

    fn w(blad: BladTest, tekst: &str, opis: &str) -> Wywolanie<BladTest> {
        Wywolanie {
            blad,
            tekst: tekst.to_owned(),
            opis: opis.to_owned(),
            oserror: None,
        }
    }

    fn akt() -> W {
        W::Aktualizacji(Box::new(w(BladTest::Aktualizacji, "kanban.db", "")))
    }
    fn wyj() -> Wywolanie<BladTest> {
        w(
            BladTest::Wyjatek,
            "build floty nie przeszedł",
            "RuntimeError: build floty nie przeszedł",
        )
    }
    fn uklad_testowy(t: &Katalog) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", t.sciezka().join("j").as_os_str())])).unwrap()
    }

    #[test]
    fn zloz_slug_i_soul_granice() {
        assert_eq!(zloz("Łódź Future  Doze!"), "lodz future  doze!");
        assert_eq!(zloz("Zażółć gęślą jaźń"), "zazolc gesla jazn");
        assert_eq!(slug("Łódź Future  Doze!"), "lodz-future-doze");
        assert_eq!(
            slug("123456789012345678901234567890-tak"),
            "123456789012345678901234567890"
        );
        assert_eq!(jedna_linia("  Future \n Doze  "), "Future Doze");
        let tekst = soul("FutureDoze", "prowadzi kanał", "# Agent\n<!-- Jarvo:PROTOCOL -->");
        assert_eq!(tekst.matches(ZNACZNIK).count(), 1);
        assert!(tekst.contains("Moja rola: prowadzi kanał.") && tekst.ends_with(&format!("{ZNACZNIK}\n")));
        assert!(!soul("A", "rola", "   ").contains("## Instrukcja od"));
    }

    #[test]
    fn lista_nowy_i_stan_granice() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        // literówka albo zły kształt: błąd po polsku i angielsku, a plik zostaje taki, jaki był
        for zla in [
            "{\"agents\": [{\"name\": \"jarvo-a\"}",
            "[]",
            "{\"agents\": 5}",
            "{\"agents\": [\"abc\"]}",
        ] {
            fs::write(kat.join("fleet.yaml"), zla).unwrap();
            let Err(BladNowego::Agenta(e)) = nowy(&u, "FutureDoze", "prowadzi kanał", "", &mut zegar) else {
                panic!("{zla}");
            };
            assert_eq!((e.kod.as_str(), e.en.contains("Fix the file")), ("zly_plik", true));
            assert!(e.en.is_ascii() && e.en != e.pl, "{e:?}");
            // `jarvo agent lista` i opis nieudanego wdrożenia mówią w języku użytkownika
            assert_eq!((e.w_jezyku(Jezyk::Pl), e.w_jezyku(Jezyk::En)), (&*e.pl, &*e.en));
            assert_eq!(Blad::from(e.clone()).to_string(), e.w_jezyku(Jezyk::procesu()));
            assert_eq!(fs::read_to_string(kat.join("fleet.yaml")).unwrap(), zla);
            assert!(!kat.join("profiles").exists());
        }
        fs::write(
            kat.join("fleet.yaml"),
            format!("{NAGLOWEK}{{\"agents\": [{{\"name\": \"jarvo-reczny\"}}]}}\n"),
        )
        .unwrap();
        assert_eq!(lista(&u).unwrap(), [json!({"name": "jarvo-reczny"})]);
        fs::remove_file(kat.join("fleet.yaml")).unwrap();
        assert!(lista(&u).unwrap().is_empty());
        let wpis = nowy(&u, "FutureDoze", "prowadzi kanał", "", &mut zegar).unwrap();
        let klucze: Vec<&str> = wpis.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(&klucze[..3], ["name", "title", "hq_short"]);
        assert_eq!(&klucze[klucze.len() - 2..], ["en", "utworzony"]);
        let plik = fs::read_to_string(kat.join("fleet.yaml")).unwrap();
        assert!(plik.starts_with(NAGLOWEK) && plik.contains("\n   \"name\": \"jarvo-futuredoze\","));
        assert!(
            matches!(nowy(&u, "FutureDoze", "drugi", "", &mut zegar), Err(BladNowego::Agenta(e)) if e.kod == "zajete")
        );
        assert!(
            matches!(nowy(&u, &"a".repeat(41), "rola", "", &mut zegar), Err(BladNowego::Agenta(e)) if e.kod == "zle_dane")
        );
        assert!(nowy(&u, &"a".repeat(NAZWA_MAKS), "rola", "", &mut zegar).is_ok());
        assert!(matches!(
            nowy(&u, "Nowy", "rola", &"x".repeat(INSTRUKCJA_MAKS + 1), &mut zegar),
            Err(BladNowego::Agenta(_))
        ));
        let d = zapisz_stan(&u, &[("stan", wartosc_str("gotowe")), ("opis", wartosc_str(""))], 10.0).unwrap();
        assert_eq!(d["at"], json!(10.0));
        let zapis = fs::read_to_string(u.jarvo_dane().join("state/agenci-wdrozenie.json")).unwrap();
        assert!(zapis.starts_with("{\n \"stan\": \"gotowe\",\n \"opis\": \"\",\n \"at\": 10.0\n}\n"));
        fs::write(u.jarvo_dane().join("state/agenci-request"), "1\n").unwrap();
        assert_eq!(stan(&u)["stan"], json!("czeka"));
        assert!(wez_prosbe(&u) && !prosba(&u) && !wez_prosbe(&u));
    }

    #[test]
    fn rownoczesne_zapisy_agentow_i_stanu_nic_nie_gubia() {
        const ILE: usize = 8;
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let start = std::sync::Barrier::new(ILE);
        std::thread::scope(|s| {
            for i in 0..ILE {
                let (u, start) = (&u, &start);
                s.spawn(move || {
                    let mut zegar = || Ok::<f64, BladTest>(0.0);
                    start.wait();
                    assert!(nowy(u, &format!("Agent {i}"), "rola", "", &mut zegar).is_ok());
                    start.wait();
                    zapisz_stan(u, &[(format!("pole{i}").as_str(), json!(i))], 1.0).unwrap();
                });
            }
        });
        assert_eq!(lista(&u).unwrap().len(), ILE);
        // pola i `at`
        assert_eq!(stan(&u).as_object().unwrap().len(), ILE + 1);
    }

    #[test]
    fn wdroz_czeka_blad_przerwanie_i_zamek() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let ka = RefCell::new(VecDeque::from([Ok(vec!["1 jarvo: tura".to_owned()]), Ok(Vec::new())]));
        let fl = RefCell::new(VecDeque::from([Ok(WynikWdrozenia {
            agenci: vec![],
            zrestartowane: vec!["brama".to_owned()],
        })]));
        let ze = RefCell::new(VecDeque::from([0.0]));
        let cz = RefCell::new(Vec::new());
        let lo = RefCell::new(Vec::new());
        let mut k = |_: &Uklad| ka.borrow_mut().pop_front().unwrap_or(Ok(Vec::new()));
        let mut f = |_: &Uklad| fl.borrow_mut().pop_front().unwrap_or_else(|| Ok(Default::default()));
        let mut l = |t: &str| {
            lo.borrow_mut().push(t.to_owned());
            Ok(())
        };
        let mut c = |s: f64| {
            cz.borrow_mut().push(s);
            Ok(())
        };
        let mut g = || Ok(ze.borrow_mut().pop_front().unwrap_or(0.0));
        let mut uruchom = |p: &mut dyn FnMut() -> io::Result<()>| {
            wdroz(&u, &mut k, &mut f, &mut l, &mut c, &mut g, "aktualizacja.lock", p)
        };
        let mut p = || Ok(());
        assert_eq!(uruchom(&mut p).unwrap(), 0);
        assert_eq!(cz.borrow().as_slice(), [CZEKAJ_S]);
        assert_eq!(stan(&u)["stan"], json!("gotowe"));
        fl.borrow_mut().push_back(Err(W::Wyjatek(Box::new(wyj()))));
        assert_eq!(uruchom(&mut p).unwrap(), 1);
        assert_eq!(stan(&u)["stan"], json!("blad"));
        ka.borrow_mut().push_back(Err(akt()));
        assert_eq!(uruchom(&mut p).unwrap(), 1);
        assert_eq!(stan(&u)["opis"], json!("kanban.db"));
        ka.borrow_mut().push_back(Ok(vec!["t_1".to_owned()]));
        ze.borrow_mut().extend([0.0, CZEKAJ_MAKS_S]);
        assert_eq!(uruchom(&mut p).unwrap(), 1);
        assert!(stan(&u)["opis"].as_str().unwrap().contains("nadal pracują"));
        ka.borrow_mut().push_back(Ok(vec!["t_1".to_owned()]));
        let mut przerwane = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(uruchom(&mut przerwane).is_err());
        let zamek = przenosne::Zamek::new(&u.stan.join("aktualizacja.lock"), false);
        let _trzymany = zamek.zajmij(&mut || Ok(())).unwrap();
        assert_eq!(uruchom(&mut p).unwrap(), 75);
        assert_eq!(stan(&u)["opis"], json!("trwa aktualizacja"));
    }

    /// Przegląd 323 (Neon 4): od zlecenia do startu wdrożenia panel widzi „czeka”, a nie wynik poprzedniego.
    #[test]
    fn jezyk_czeka_od_zlecenia_do_startu_wdrozenia() {
        for poprzednie in [None, Some("gotowe"), Some("blad")] {
            let t = Katalog::nowy();
            let u = uklad_testowy(&t);
            let dane = u.jarvo_dane();
            let jezyk = || stan_jezyka(&dane, "en");
            potwierdz_jezyk(&dane, false).unwrap();
            if let Some(stan) = poprzednie {
                zapisz_stan(&u, &[("stan", wartosc_str(stan))], 1.0).unwrap();
            }
            assert_eq!(jezyk(), "blad", "{poprzednie:?}: nic nie zlecono");
            zlec_przebudowe(&dane).unwrap();
            assert_eq!(jezyk(), "czeka", "{poprzednie:?}");
            assert!(wez_prosbe(&u));
            assert_eq!(jezyk(), "czeka", "{poprzednie:?}: prośba przejęta");
            let mut start = |_: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
                assert_eq!(jezyk(), "czeka", "{poprzednie:?}: start");
                Ok(Some(42))
            };
            assert_eq!(uruchom_w_tle(&u, &mut start).unwrap(), Some(42));
            assert_eq!(jezyk(), "czeka", "{poprzednie:?}: po starcie");
            // wdrożenie szybsze niż powrót ze startu: jego wynik zostaje
            let mut start = |u: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
                zapisz_stan(u, &[("stan", wartosc_str("gotowe"))], 2.0).unwrap();
                Ok(Some(43))
            };
            uruchom_w_tle(&u, &mut start).unwrap();
            assert_eq!(stan(&u)["stan"], "gotowe");
        }
    }

    /// Przegląd 323 (Neon 4): start, który się nie udał, kończy czekanie błędem z przyciskiem Ponów.
    #[test]
    fn jezyk_po_nieudanym_starcie_to_blad() {
        type Start = fn() -> Result<Option<i32>, BladTla<BladTest>>;
        let nieudane: [Start; 3] = [
            || Ok(None),
            || Err(BladTla::OsError("brak programu".to_owned())),
            || Err(BladTla::Inne(BladTest::Przerwanie)),
        ];
        for nieudany in nieudane {
            let t = Katalog::nowy();
            let u = uklad_testowy(&t);
            zlec_przebudowe(&u.jarvo_dane()).unwrap();
            assert!(wez_prosbe(&u));
            let _ = uruchom_w_tle(&u, &mut |_: &Uklad, _: &Path| nieudany());
            assert_eq!(stan_jezyka(&u.jarvo_dane(), "en"), "blad");
        }
    }

    /// Przegląd 323 (Sonnet 3 nr 2): każdy błąd wdrożenia kończy czekanie, a gotowego wyniku nie psuje.
    #[test]
    fn blad_wdrozenia_konczy_czekanie() {
        let uruchom = |u: &Uklad, k: Karty<'_, BladTest>, l: LogW<'_, BladTest>, g: ZegarW<'_, BladTest>| {
            zapisz_stan(u, &[("stan", wartosc_str("czeka"))], teraz()).unwrap();
            let mut f = |_: &Uklad| Ok(WynikWdrozenia::default());
            wdroz(u, k, &mut f, l, &mut |_| Ok(()), g, "aktualizacja.lock", &mut || Ok(()))
        };
        let inny = || W::Wyjatek(Box::new(wyj()));
        let przerwanie = || W::Przerwanie(Box::new(w(BladTest::Przerwanie, "", "")));
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let po_bledzie = |wynik: Result<i32, BladTest>| {
            assert!(wynik.is_err());
            assert_eq!(stan_jezyka(&u.jarvo_dane(), "en"), "blad");
            assert_eq!(stan(&u)["opis"], opis_przerwania(Jezyk::procesu()));
        };
        po_bledzie(uruchom(&u, &mut |_| Err(inny()), &mut |_| Ok(()), &mut || Ok(0.0)));
        po_bledzie(uruchom(&u, &mut |_| Err(przerwanie()), &mut |_| Ok(()), &mut || {
            Ok(0.0)
        }));
        po_bledzie(uruchom(&u, &mut |_| Ok(vec![]), &mut |_| Ok(()), &mut || Err(inny())));
        // flota stoi, a pada dopiero wypisanie wyniku
        assert!(uruchom(&u, &mut |_| Ok(vec![]), &mut |_| Err(inny()), &mut || Ok(0.0)).is_err());
        assert_eq!(stan(&u)["stan"], "gotowe");
        assert!(opis_przerwania(Jezyk::Pl).contains("przerwane"));
        assert!(opis_przerwania(Jezyk::En).contains("interrupted"));
    }

    /// Przegląd 323 (Sonnet 3 nr 2): czekanie bez prośby i bez wykonawcy, np. po restarcie komputera, to błąd z Ponów.
    #[test]
    fn stare_czekanie_bez_procesu_to_blad() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let dane = u.jarvo_dane();
        let widac = || (stan_jezyka(&dane, "en"), stan(&u)["stan"].as_str().unwrap().to_owned());
        let blad = ("blad", "blad".to_owned());
        for zapisany in ["czeka", "wdraza"] {
            let trwa = ("czeka", zapisany.to_owned());
            let zapisz = |at: f64| zapisz_stan(&u, &[("stan", wartosc_str(zapisany))], at).unwrap();
            zapisz(teraz());
            assert_eq!(widac(), trwa, "proces dopiero startuje");
            zapisz(teraz() - 2.0 * START_S);
            assert_eq!(widac(), blad);
            assert_eq!(stan(&u)["opis"], opis_przerwania(Jezyk::procesu()));
            // aktualizacja Jarva wdroży agentów razem ze sobą
            let zamek = przenosne::Zamek::new(&u.stan.join(crate::aktualizacja::ZAMEK), false);
            let aktualizacja = zamek.zajmij(&mut || Ok(())).unwrap();
            assert_eq!(widac(), trwa, "trwa aktualizacja");
            drop(aktualizacja);
            assert_eq!(widac(), blad);
            zlec_przebudowe(&dane).unwrap();
            assert_eq!(widac(), trwa, "nowa prośba");
            fs::remove_file(sciezka_w(&u, &PROSBA)).unwrap();
        }
        // żywe wdrożenie czeka godzinami na koniec pracy agentów
        let praca = RefCell::new(VecDeque::from([vec!["t_1".to_owned()], vec![]]));
        let mut czekaj = |_: f64| {
            zapisz_stan(&u, &[("stan", wartosc_str("czeka"))], teraz() - 3600.0).unwrap();
            assert_eq!(widac(), ("czeka", "czeka".to_owned()), "proces żyje");
            Ok(())
        };
        let mut karty = |_: &Uklad| Ok(praca.borrow_mut().pop_front().unwrap());
        let mut flota = |_: &Uklad| Ok(WynikWdrozenia::default());
        let (log, zegar, przerwanie) = (&mut |_: &str| Ok(()), &mut || Ok(0.0), &mut || Ok(()));
        let zamek = crate::aktualizacja::ZAMEK;
        let kod: Result<i32, BladTest> = wdroz(&u, &mut karty, &mut flota, log, &mut czekaj, zegar, zamek, przerwanie);
        assert_eq!(kod.unwrap(), 0);
        assert!(praca.borrow().is_empty());
        zapisz_stan(&u, &[("stan", wartosc_str("czeka"))], teraz() - 3600.0).unwrap();
        assert_eq!(widac(), blad, "po końcu procesu");
    }

    /// Przegląd 323 (Sonnet 4 nr 1): wdrożenie, które trafiło na aktualizację, kończy się po niej prawdziwym wynikiem.
    #[test]
    fn wdrozenie_w_trakcie_aktualizacji_konczy_sie_po_niej() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let dane = u.jarvo_dane();
        let wdrozenia = std::cell::Cell::new(0);
        let uruchom = || {
            let mut flota = |u: &Uklad| {
                wdrozenia.set(wdrozenia.get() + 1);
                potwierdz_jezyk(&u.jarvo_dane(), true).unwrap();
                Ok(WynikWdrozenia::default())
            };
            let (log, zegar, przerwanie) = (&mut |_: &str| Ok(()), &mut || Ok(0.0), &mut || Ok(()));
            let zamek = crate::aktualizacja::ZAMEK;
            let mut karty = |_: &Uklad| Ok(vec![]);
            let kod: Result<i32, BladTest> = wdroz(
                &u,
                &mut karty,
                &mut flota,
                log,
                &mut |_| Ok(()),
                zegar,
                zamek,
                przerwanie,
            );
            kod.unwrap()
        };
        zlec_przebudowe(&dane).unwrap();
        assert!(wez_prosbe(&u));
        let zamek = przenosne::Zamek::new(&u.stan.join(crate::aktualizacja::ZAMEK), false);
        let aktualizacja = zamek.zajmij(&mut || Ok(())).unwrap();
        assert_eq!(uruchom(), 75);
        // aktualizacja trwa dłużej niż czas na start procesu
        zapisz_stan(&u, &[], teraz() - 2.0 * START_S).unwrap();
        assert_eq!(stan(&u)["opis"], "trwa aktualizacja");
        drop(aktualizacja);
        assert_eq!(stan(&u)["stan"], "czeka");
        assert_eq!(stan_jezyka(&dane, "en"), "czeka");
        // pomocnik bierze prośbę po zwolnieniu zamka
        assert!(wez_prosbe(&u));
        assert_eq!(uruchom(), 0);
        assert_eq!(stan(&u)["stan"], "gotowe");
        assert_eq!(stan_jezyka(&dane, "en"), "gotowe");
        assert!(!prosba(&u) && !wez_prosbe(&u), "bez kolejnego wdrożenia");
        assert_eq!(wdrozenia.get(), 1);
    }

    #[test]
    fn po_awarii_startu_zostaje_przejeta_prosba() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        zlec_przebudowe(&u.jarvo_dane()).unwrap();
        let plik = u.jarvo_dane().join("state/agenci-request");
        let tresc = fs::read(&plik).unwrap();
        assert!(wez_prosbe(&u));
        let mut start = |_: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
            Err(BladTla::OsError("brak programu".to_owned()))
        };
        assert_eq!(uruchom_w_tle(&u, &mut start).unwrap(), None);
        assert_eq!(stan(&u)["stan"], "blad");
        assert_eq!(fs::read(u.jarvo_dane().join("state/agenci-przejete")).unwrap(), tresc);
        assert!(!prosba(&u));
        zlec_przebudowe(&u.jarvo_dane()).unwrap();
        assert!(wez_prosbe(&u));
        let mut start = |u: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
            zlec_przebudowe(&u.jarvo_dane()).unwrap();
            Ok(Some(42))
        };
        assert_eq!(uruchom_w_tle(&u, &mut start).unwrap(), Some(42));
        assert!(prosba(&u));
        assert!(!sciezka_w(&u, &PRZEJETE).exists());
    }

    #[test]
    fn uruchom_instrukcja_i_polecenia() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut uruchom = |_: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
            Err(BladTla::OsError("brak programu".to_owned()))
        };
        assert_eq!(uruchom_w_tle(&u, &mut uruchom).unwrap(), None);
        assert_eq!(
            stan(&u)["opis"],
            json!("jarvo agent wdroz nie wystartował (brak programu)")
        );
        let mut uruchom = |_: &Uklad, _: &Path| -> Result<Option<i32>, BladTla<BladTest>> {
            Err(BladTla::Inne(BladTest::Przerwanie))
        };
        assert!(uruchom_w_tle(&u, &mut uruchom).is_err());
        let plik = t.sciezka().join("instrukcja.md");
        fs::write(&plik, b"Ala\r\nma kota\r\xff").unwrap();
        assert_eq!(
            instrukcja_z_pliku(plik.to_str().unwrap()).unwrap(),
            "Ala\nma kota\n\u{fffd}"
        );
        let mut stdin = || Ok::<String, I>("z wejscia".to_owned());
        assert_eq!(instrukcja::<BladTest>(Some("-"), &mut stdin).unwrap(), "z wejscia");
        assert!(matches!(
            instrukcja_z_pliku(t.sciezka().join("nie-ma").to_str().unwrap()),
            Err(Blad::System { .. })
        ));
        let mut stdin = || Ok::<String, I>(String::new());
        let mut wypisz = |_: &str, _: bool| Ok::<(), BladTest>(());
        let mut wdroz = |_: &Uklad| Ok::<i32, BladTest>(3);
        let mut nowy_cmd = |nazwa: &str, rola: &str, zrodlo: Option<&str>, opis: &str| {
            polecenie_nowy(&u, nazwa, rola, zrodlo, opis, true, &mut stdin, &mut wypisz, &mut wdroz)
        };
        assert_eq!(nowy_cmd("X", "rola", None, "None").unwrap(), 2);
        let brak = t.sciezka().join("nie-ma.md");
        assert_eq!(
            nowy_cmd("Alfa", "rola", brak.to_str(), brak.to_str().unwrap()).unwrap(),
            2
        );
        let mut linie = Vec::new();
        let mut wypisz = |t: &str| {
            linie.push(t.to_owned());
            Ok::<(), BladTest>(())
        };
        assert_eq!(polecenie_lista(&u, true, &mut wypisz).unwrap(), 0);
        let dane: Value = jarvo_fundament::json::loads(&linie[0]).unwrap();
        assert_eq!(
            dane.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(),
            ["agenci", "wdrozenie", "prosba"]
        );
        assert!(linie[0].starts_with("{\n \"agenci\": ["));
    }
}
