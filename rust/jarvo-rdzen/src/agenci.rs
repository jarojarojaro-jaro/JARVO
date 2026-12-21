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
use std::sync::LazyLock;

use chrono::{Local, TimeZone};
use regex::Regex;
use serde_json::{Map, Value};
use unicode_general_category::{GeneralCategory, get_general_category};
use unicode_normalization::UnicodeNormalization;

use crate::blad::{Blad, Rodzaj};
use crate::manifest::tekst_pythona;
use crate::mozg_sesji::json_dumps_pythona;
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

/// Opis argumentu polecenia `jarvo agent`.
pub struct Argument {
    pub nazwa: &'static str,
    pub help: &'static str,
    pub metavar: Option<&'static str>,
    pub required: bool,
    pub akcja: Option<&'static str>,
}

/// Opis podpolecenia `jarvo agent`.
pub struct Podpolecenie {
    pub nazwa: &'static str,
    pub help: &'static str,
    pub argumenty: &'static [Argument],
    pub funkcja: &'static str,
    pub json: Option<bool>,
}

/// Pomoc polecenia `jarvo agent`.
pub const POMOC_AGENTA: &str = "własni agenci: nowy, lista, wdroz (ta sama droga co Nowy agent w panelu)";
/// Ustawienia podparsera `jarvo agent`.
pub const SUBPARSERY: [(&str, &str); 3] = [
    ("dest", "agent_polecenie"),
    ("metavar", "polecenie"),
    ("title", "polecenia"),
];
/// Podpolecenia `jarvo agent nowy|lista|wdroz`.
pub const POLECENIA: [Podpolecenie; 3] = [
    Podpolecenie {
        nazwa: "nowy",
        help: "nowy agent z własną rozmową w panelu (zapis w danych właściciela i wdrożenie)",
        argumenty: &[
            Argument {
                nazwa: "--nazwa",
                help: "nazwa agenta w panelu, np. FutureDoze",
                metavar: None,
                required: true,
                akcja: None,
            },
            Argument {
                nazwa: "--rola",
                help: "krótki opis roli, jednym zdaniem",
                metavar: None,
                required: true,
                akcja: None,
            },
            Argument {
                nazwa: "--instrukcja",
                help: "instrukcja agenta z pliku (Markdown albo tekst); - = wejście",
                metavar: Some("PLIK"),
                required: false,
                akcja: None,
            },
            Argument {
                nazwa: "--teraz",
                help: "wdróż od razu w tym terminalu (domyślnie robi to pomocnik)",
                metavar: None,
                required: false,
                akcja: Some("store_true"),
            },
        ],
        funkcja: "polecenie_nowy",
        json: None,
    },
    Podpolecenie {
        nazwa: "lista",
        help: "agenci właściciela i stan wdrożenia",
        argumenty: &[Argument {
            nazwa: "--json",
            help: "wynik w JSON",
            metavar: None,
            required: false,
            akcja: Some("store_true"),
        }],
        funkcja: "polecenie_lista",
        json: None,
    },
    Podpolecenie {
        nazwa: "wdroz",
        help: "build i instalacja floty z agentami właściciela, gdy nic nie pracuje",
        argumenty: &[],
        funkcja: "polecenie_wdroz",
        json: None,
    },
];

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
    pub fn z_bladu(blad: Blad) -> Self {
        let tekst = blad.to_string();
        let n = tekst.chars().count();
        let koncowka: String = tekst.chars().skip(n.saturating_sub(400)).collect();
        let oserror = matches!(blad, Blad::System { .. }).then(|| oserror_tekst(&blad));
        Wywolanie {
            opis: format!("OSError: {koncowka}"),
            tekst,
            oserror,
            blad: E::from(blad),
        }
    }
}

/// Wywołanie z sąsiada Pythona rozdzielone na wyjątek `BladAktualizacji`, inny wyjątek i przerwanie.
#[derive(Debug)]
pub enum BladWywolania<E> {
    Aktualizacji(Wywolanie<E>),
    Wyjatek(Wywolanie<E>),
    Przerwanie(Wywolanie<E>),
}

impl<E> BladWywolania<E> {
    fn wlasny(self) -> E {
        match self {
            BladWywolania::Aktualizacji(w) | BladWywolania::Wyjatek(w) | BladWywolania::Przerwanie(w) => w.blad,
        }
    }
}

/// Błąd wywołania `wiedza_cli.wdroz_flote` rozdzielony na łapany wyjątek i przerwanie.
#[derive(Debug)]
pub enum BladFlote<E> {
    Wyjatek(Wywolanie<E>),
    Przerwanie(Wywolanie<E>),
}

/// Wynik `wiedza_cli.wdroz_flote`: zainstalowani agenci i zrestartowane usługi.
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
pub fn zloz(s: &str) -> String {
    let bez: String = s
        .nfkd()
        .filter(|c| {
            !matches!(
                get_general_category(*c),
                GeneralCategory::NonspacingMark | GeneralCategory::SpacingMark | GeneralCategory::EnclosingMark
            )
        })
        .collect();
    bez.replace('ł', "l").replace('Ł', "L").to_lowercase()
}

/// „Future Doze!” → „future-doze” (litery i cyfry ASCII, myślnik między słowami, najwyżej 30 znaków).
pub fn slug(nazwa: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^a-z0-9]+").unwrap());
    let z = RE.replace_all(&zloz(nazwa), "-");
    let z = z.trim_matches('-');
    let przyciete: String = z.chars().take(30).collect();
    przyciete.trim_matches('-').to_owned()
}

/// `<dane>/jarvo/agenci`.
pub fn katalog(u: &Uklad) -> PathBuf {
    sciezka_w(u, &[KATALOG])
}

/// Wpisy `agents:` z `<dane>/jarvo/agenci/fleet.yaml` (pusta lista bez pliku albo przy złej treści).
pub fn lista(u: &Uklad) -> Vec<Value> {
    let Ok(tekst) = przenosne::czytaj_tekst(&sciezka_w(u, &[KATALOG, "fleet.yaml"]), Kodowanie::Utf8, 10) else {
        return Vec::new();
    };
    let tresc = tekst
        .lines()
        .filter(|x| !system::py_strip(x).starts_with('#'))
        .collect::<Vec<_>>()
        .join("\n");
    let Ok(Value::Object(mapa)) = serde_json::from_str::<Value>(if tresc.is_empty() { "{}" } else { &tresc }) else {
        return Vec::new();
    };
    match mapa.get("agents") {
        Some(Value::Array(agenci)) => agenci.iter().filter(|a| a.is_object()).cloned().collect(),
        _ => Vec::new(),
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
pub fn zajete(u: &Uklad) -> HashSet<String> {
    let flota = srodowisko::wczytaj_json(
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
                for v in aliasy {
                    if let Value::String(s) = v
                        && !s.is_empty()
                    {
                        slowa.insert(zloz(s));
                    }
                }
            }
        }
    }
    for wpis in lista(u).iter().filter_map(Value::as_object) {
        dodaj_klucze(&mut slowa, wpis, &["name", "handle", "hq_short"]);
    }
    slowa
}

/// Jedna linia tekstu: `str(tekst or "")` z odstępami złożonymi do jednej spacji.
pub fn jedna_linia(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

/// `SOUL.md` agenta: kim jest, rola, instrukcja właściciela i znacznik protokołu floty.
pub fn soul(nazwa: &str, rola: &str, instrukcja: &str) -> String {
    let instrukcja = system::py_strip(&instrukcja.replace(ZNACZNIK, ""));
    let mut wynik = format!(
        "# {nazwa}\n\nJestem {nazwa}, agent we flocie Jarva. Moja rola: {rola}. Szefem jest @@WLASCICIEL@@: daje cel i ma ostatnie słowo. Szefem floty jest Jarvo: zleca mi zadania, a pracę innych agentów zamawiam przez niego.\n\n## Głos\nPiszę w języku rozmówcy, krótko i konkretnie: najpierw wynik, potem szczegóły. Nie zgaduję faktów; czego nie wiem, sprawdzam albo mówię wprost.\n\n"
    );
    if !instrukcja.is_empty() {
        wynik.push_str("## Instrukcja od @@WLASCICIEL_D@@\n\n");
        wynik.push_str(instrukcja);
        wynik.push_str("\n\n");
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
    let zajete = zajete(u);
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
    let mut agenci = lista(u);
    agenci.push(wpis.clone());
    let mut obj = Map::new();
    obj.insert("agents".into(), Value::Array(agenci));
    let tresc = format!(
        "{NAGLOWEK}{}\n",
        json_dumps_pythona(&Value::Object(obj), false, false, Some(1))
    );
    przenosne::zapisz_atomowo(&kat.join("fleet.yaml"), tresc.as_bytes(), None, 20).map_err(BladNowego::Rdzen)?;
    Ok(wpis)
}

/// Ostatnie wdrożenie: {stan: czeka|wdraza|gotowe|blad, agenci, at, opis} albo {} (nic nie zlecono).
pub fn stan(u: &Uklad) -> Value {
    let d = srodowisko::wczytaj_json(&sciezka_w(u, &STAN));
    let Value::Object(mut mapa) = d else {
        return Value::Object(Map::new());
    };
    if mapa.get("stan").and_then(Value::as_str) == Some("gotowe") && prosba(u) {
        mapa.insert("stan".into(), wartosc_str("czeka"));
        mapa.insert("opis".into(), wartosc_str("czeka na kolejny przebieg wdrożenia"));
    }
    Value::Object(mapa)
}

/// Zapis stanu wdrożenia (`_zapisz_stan`): łączy z poprzednim stanem, ustawia `at` i zapisuje plik.
pub fn zapisz_stan(u: &Uklad, pola: &[(&str, Value)], teraz: f64) -> Result<Value, Blad> {
    let d = stan(u);
    let Value::Object(mut mapa) = d else {
        return Ok(d);
    };
    for (klucz, wartosc) in pola {
        mapa.insert((*klucz).to_owned(), wartosc.clone());
    }
    mapa.insert("at".into(), Value::from(teraz));
    let tekst = format!(
        "{}\n",
        json_dumps_pythona(&Value::Object(mapa.clone()), false, false, Some(1))
    );
    przenosne::zapisz_atomowo(&sciezka_w(u, &STAN), tekst.as_bytes(), None, 20)?;
    Ok(Value::Object(mapa))
}

/// Prośba o wdrożenie dla pomocnika aktualizacji; stan „czeka”.
pub fn zlec_wdrozenie(u: &Uklad) -> Result<Value, Blad> {
    let t1 = teraz();
    let tresc = format!("{}\n", tekst_pythona(&Value::from(t1)));
    przenosne::zapisz_atomowo(&sciezka_w(u, &PROSBA), tresc.as_bytes(), None, 20)?;
    let agenci = lista(u);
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

/// Pomocnik bierze prośbę (plik znika); True = była.
pub fn wez_prosbe(u: &Uklad) -> bool {
    std::fs::remove_file(sciezka_w(u, &PROSBA)).is_ok()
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
        BladWywolania::Aktualizacji(w) | BladWywolania::Wyjatek(w) => BladTry::Wyjatek(w),
    }
}

fn obsluz_blad_aktualizacji<E: From<Blad>>(
    u: &Uklad,
    e: BladWywolania<E>,
    log: &mut dyn FnMut(&str) -> Result<(), BladWywolania<E>>,
) -> Result<i32, E> {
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

fn wdroz_try<E: From<Blad>>(
    u: &Uklad,
    flote: &mut dyn FnMut(&Uklad) -> Result<WynikWdrozenia, BladFlote<E>>,
    log: &mut dyn FnMut(&str) -> Result<(), BladWywolania<E>>,
) -> Result<KoniecWdrozenia, BladTry<E>> {
    zapisz_stan(
        u,
        &[("stan", wartosc_str("wdraza")), ("opis", wartosc_str(""))],
        teraz(),
    )
    .map_err(|b| zlap(BladWywolania::Wyjatek(Wywolanie::z_bladu(b))))?;
    let wynik = match flote(u) {
        Ok(wynik) => wynik,
        Err(BladFlote::Wyjatek(w)) => return Err(BladTry::Wyjatek(w)),
        Err(BladFlote::Przerwanie(w)) => return Err(BladTry::Przerwanie(w.blad)),
    };
    let nazwy: Vec<String> = lista(u)
        .iter()
        .filter_map(|a| a.get("name").and_then(Value::as_str))
        .filter(|n| !n.is_empty())
        .map(str::to_owned)
        .collect();
    let zainstalowani: HashSet<String> = wynik.agenci.iter().cloned().collect();
    let gotowi: Vec<String> = nazwy.iter().filter(|n| zainstalowani.contains(*n)).cloned().collect();
    let zapisz = |stan: &str, agenci: &[String], opis: &str| {
        zapisz_agentow(u, stan, agenci, opis, teraz()).map_err(|b| zlap(BladWywolania::Wyjatek(Wywolanie::z_bladu(b))))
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

fn wdroz_pod_zamkiem<E: From<Blad>>(
    u: &Uklad,
    flote: &mut dyn FnMut(&Uklad) -> Result<WynikWdrozenia, BladFlote<E>>,
    log: &mut dyn FnMut(&str) -> Result<(), BladWywolania<E>>,
) -> Result<KoniecWdrozenia, E> {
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
pub fn wdroz<E: From<Blad>>(
    u: &Uklad,
    karty: &mut dyn FnMut(&Uklad) -> Result<Vec<String>, BladWywolania<E>>,
    flote: &mut dyn FnMut(&Uklad) -> Result<WynikWdrozenia, BladFlote<E>>,
    log: &mut dyn FnMut(&str) -> Result<(), BladWywolania<E>>,
    czekaj: &mut dyn FnMut(f64) -> Result<(), BladWywolania<E>>,
    zegar: &mut dyn FnMut() -> Result<f64, BladWywolania<E>>,
    zamek: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i32, E> {
    let koniec = zegar().map_err(|e| e.wlasny())? + CZEKAJ_MAKS_S;
    let mut zglosil = false;
    loop {
        let praca = match karty(u) {
            Ok(praca) => praca,
            Err(e) => return obsluz_blad_aktualizacji(u, e, log),
        };
        if praca.is_empty() {
            break;
        }
        let teraz = match zegar() {
            Ok(teraz) => teraz,
            Err(e) => return obsluz_blad_aktualizacji(u, e, log),
        };
        if teraz >= koniec {
            let tekst = "Agenci nadal pracują. Ponów wdrożenie po zakończeniu pracy.";
            zapisz_stan(
                u,
                &[("stan", wartosc_str("blad")), ("opis", wartosc_str(tekst))],
                teraz(),
            )
            .map_err(E::from)?;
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
        log(&format!(
            "Gotowe: agenci właściciela we flocie ({nazwy_tekst}); zrestartowane: {zrestartowane}."
        ))
        .map_err(|e| e.wlasny())?;
    }
    Ok(koniec.kod)
}

/// Pomocnik aktualizacji: `jarvo agent wdroz` jako osobny proces; PID albo None, gdy start się nie udał.
pub fn uruchom_w_tle<E: From<Blad>>(
    u: &Uklad,
    uruchom: &mut dyn FnMut(&Uklad, &Path) -> Result<Option<i32>, BladTla<E>>,
) -> Result<Option<i32>, E> {
    let log = system::pathlib(u.logi.join(LOG).as_os_str());
    match uruchom(u, &log) {
        Ok(pid) => Ok(pid),
        Err(BladTla::OsError(tekst)) => {
            let opis: String = format!("jarvo agent wdroz nie wystartował ({tekst})")
                .chars()
                .take(300)
                .collect();
            zapisz_stan(
                u,
                &[("stan", wartosc_str("blad")), ("opis", wartosc_str(&opis))],
                teraz(),
            )
            .map_err(E::from)?;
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
            wypisz(&format!("{} Nic nie zmieniłem.", e.pl), true)?;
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
    let pole = |klucz: &str| wpis.get(klucz).and_then(Value::as_str).unwrap_or("None");
    let katalog_tekst = tekst_sciezki(&katalog(u));
    wypisz(
        &format!(
            "Zapisany agent {} (@{}, profil {}) w {katalog_tekst}.",
            pole("title"),
            pole("handle"),
            pole("name")
        ),
        false,
    )?;
    let hermes = std::env::var_os("HERMES_HOME").is_some_and(|v| !v.is_empty());
    if od_razu && !hermes {
        return wdroz(u);
    }
    zlec_wdrozenie(u).map_err(E::from)?;
    wypisz(
        "Wdrożenie zlecone: Jarvo zbuduje flotę, gdy agenci skończą bieżącą pracę (kilka minut). Potem agent ma \
         własną rozmowę w lewej kolumnie panelu. Stan: jarvo agent lista.",
        false,
    )?;
    Ok(0)
}

/// `jarvo agent lista [--json]`: agenci właściciela i stan ostatniego wdrożenia.
pub fn polecenie_lista<E: From<Blad>>(
    u: &Uklad,
    jako_json: bool,
    wypisz: &mut dyn FnMut(&str) -> Result<(), E>,
) -> Result<i32, E> {
    let agenci = lista(u);
    let s = stan(u);
    if jako_json {
        let mut obj = Map::new();
        obj.insert("agenci".into(), Value::Array(agenci));
        obj.insert("wdrozenie".into(), s);
        obj.insert("prosba".into(), Value::Bool(prosba(u)));
        wypisz(&json_dumps_pythona(&Value::Object(obj), false, false, Some(1)))?;
        return Ok(0);
    }
    if agenci.is_empty() {
        wypisz("Nie masz jeszcze własnych agentów. Nowy: jarvo agent nowy --nazwa NAZWA --rola \"opis roli\".")?;
    }
    for x in &agenci {
        let pole = |klucz: &str| x.get(klucz).and_then(Value::as_str).unwrap_or("None");
        wypisz(&format!(
            "- {} (@{}, {}): {}",
            pole("title"),
            pole("handle"),
            pole("name"),
            pole("rola")
        ))?;
    }
    if s.as_object().is_some_and(|m| !m.is_empty()) {
        let stan_tekst = s.get("stan").and_then(Value::as_str).unwrap_or("None");
        let opis = match s.get("opis").and_then(Value::as_str) {
            Some(opis) if !opis.is_empty() => format!(" ({opis})"),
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
    use crate::otoczenie::slownik;
    use crate::sciezki;
    use crate::testowe::Katalog;

    type W = BladWywolania<BladTest>;
    type F = BladFlote<BladTest>;
    type I = BladInstrukcji<BladTest>;

    #[derive(Debug)]
    enum BladTest {
        Rdzen(Blad),
        Aktualizacji(String),
        Wyjatek(String),
        Przerwanie,
    }

    impl From<Blad> for BladTest {
        fn from(blad: Blad) -> Self {
            BladTest::Rdzen(blad)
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

    fn akt(t: &str) -> W {
        W::Aktualizacji(w(BladTest::Aktualizacji(t.to_owned()), t, ""))
    }
    fn wyj(t: &str) -> Wywolanie<BladTest> {
        w(BladTest::Wyjatek(t.to_owned()), t, &format!("RuntimeError: {t}"))
    }
    fn uklad_testowy(t: &Katalog) -> Uklad {
        sciezki::uklad(&slownik([("JARVO_ROOT", t.sciezka().join("j").as_os_str())])).unwrap()
    }

    struct ZaleznosciTest {
        karty: VecDeque<Result<Vec<String>, W>>,
        flote: VecDeque<Result<WynikWdrozenia, F>>,
        zegary: VecDeque<f64>,
        czekaj: Vec<f64>,
        logi: Vec<String>,
        wywolania: usize,
    }

    impl ZaleznosciTest {
        fn nowe() -> Self {
            ZaleznosciTest {
                karty: VecDeque::new(),
                flote: VecDeque::new(),
                zegary: VecDeque::from([0.0]),
                czekaj: Vec::new(),
                logi: Vec::new(),
                wywolania: 0,
            }
        }
    }

    fn wdroz_test(
        u: &Uklad,
        z: &RefCell<ZaleznosciTest>,
        p: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<i32, BladTest> {
        let mut karty = |_u: &Uklad| z.borrow_mut().karty.pop_front().unwrap_or(Ok(Vec::new()));
        let mut flote = |_u: &Uklad| {
            let mut z = z.borrow_mut();
            z.wywolania += 1;
            z.flote.pop_front().unwrap_or_else(|| Ok(WynikWdrozenia::default()))
        };
        let mut log = |t: &str| {
            z.borrow_mut().logi.push(t.to_owned());
            Ok(())
        };
        let mut czekaj = |s: f64| {
            z.borrow_mut().czekaj.push(s);
            Ok(())
        };
        let mut zegar = || Ok(z.borrow_mut().zegary.pop_front().unwrap_or(0.0));
        wdroz(
            u,
            &mut karty,
            &mut flote,
            &mut log,
            &mut czekaj,
            &mut zegar,
            "aktualizacja.lock",
            p,
        )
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
        assert!(tekst.contains("Moja rola: prowadzi kanał."));
        assert!(tekst.ends_with(&format!("{ZNACZNIK}\n")));
        assert!(!soul("A", "rola", "   ").contains("## Instrukcja od"));
    }

    #[test]
    fn lista_zajete_nowy_i_stan() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let kat = katalog(&u);
        fs::create_dir_all(&kat).unwrap();
        fs::write(
            kat.join("fleet.yaml"),
            format!("{NAGLOWEK}{}", json!({"agents": [{"name": "jarvo-a"}, "x", 3]})),
        )
        .unwrap();
        assert_eq!(lista(&u).len(), 1);
        for zla in ["{zly", "[]", "{\"agents\": 5}", "{\"agents\": \"abc\"}"] {
            fs::write(kat.join("fleet.yaml"), zla).unwrap();
            assert!(lista(&u).is_empty(), "{zla}");
        }
        let flota = u.build.join("plugins/jarvo-hq/dashboard/fleet.json");
        fs::create_dir_all(flota.parent().unwrap()).unwrap();
        fs::write(&flota, json!({"agents": [{"name": "jarvo-wideo", "handle": "wideo", "short": "Wideograf", "aliasy": ["wideo", 5]}]}).to_string()).unwrap();
        fs::write(
            kat.join("fleet.yaml"),
            json!({"agents": [{"name": "jarvo-alfa", "handle": "alfa", "hq_short": "Alfa"}]}).to_string(),
        )
        .unwrap();
        let zbior = zajete(&u);
        for slowo in ["jarvo", "wideo", "wideograf", "jarvo-alfa", "alfa"] {
            assert!(zbior.contains(slowo), "{slowo}");
        }
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        let wpis = nowy(&u, "FutureDoze", "prowadzi kanał", "", &mut zegar).unwrap();
        assert_eq!(
            wpis.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(),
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
                "utworzony"
            ]
        );
        let plik = fs::read_to_string(kat.join("fleet.yaml")).unwrap();
        assert!(
            plik.starts_with(NAGLOWEK) && plik.contains("\n \"agents\": [\n  {\n   \"name\": \"jarvo-futuredoze\",")
        );
        assert!(
            fs::read_to_string(kat.join("profiles/jarvo-futuredoze/SOUL.md"))
                .unwrap()
                .ends_with(&format!("{ZNACZNIK}\n"))
        );
        assert!(
            matches!(nowy(&u, "FutureDoze", "drugi", "", &mut zegar), Err(BladNowego::Agenta(e)) if e.kod == "zajete")
        );
        assert!(
            matches!(nowy(&u, &"a".repeat(41), "rola", "", &mut zegar), Err(BladNowego::Agenta(e)) if e.kod == "zle_dane")
        );
        let maks = "a".repeat(NAZWA_MAKS);
        assert_eq!(
            nowy(&u, &maks, "rola", "", &mut zegar).unwrap()["name"],
            json!(format!("jarvo-{maks}"))
        );
        assert!(matches!(
            nowy(&u, "Nowy", "x", "", &mut zegar),
            Err(BladNowego::Agenta(_))
        ));
        assert!(matches!(
            nowy(&u, "Nowy2", "rola", &"x".repeat(INSTRUKCJA_MAKS + 1), &mut zegar),
            Err(BladNowego::Agenta(_))
        ));
        assert_eq!(stan(&u), json!({}));
        let d = zapisz_stan(&u, &[("stan", wartosc_str("gotowe")), ("opis", wartosc_str(""))], 10.0).unwrap();
        assert_eq!(d["at"], json!(10.0));
        let zapis = fs::read_to_string(u.jarvo_dane().join("state/agenci-wdrozenie.json")).unwrap();
        assert!(zapis.starts_with("{\n \"stan\": \"gotowe\",\n \"opis\": \"\",\n \"at\": 10.0\n}\n"));
        fs::write(u.jarvo_dane().join("state/agenci-request"), "1\n").unwrap();
        assert_eq!(stan(&u)["stan"], json!("czeka"));
        assert!(wez_prosbe(&u) && !prosba(&u) && !wez_prosbe(&u));
        let d = zlec_wdrozenie(&u).unwrap();
        assert_eq!(d["agenci"], json!([]));
        let tresc = fs::read_to_string(u.jarvo_dane().join("state/agenci-request")).unwrap();
        assert!(tresc.ends_with('\n') && tresc.trim().parse::<f64>().is_ok());
    }

    #[test]
    fn wdroz_czeka_blad_prosba_przerwanie_i_zamek() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut zegar = || Ok::<f64, BladTest>(0.0);
        let a = nowy(&u, "Alfa", "pierwsza firma", "", &mut zegar).unwrap()["name"]
            .as_str()
            .unwrap()
            .to_owned();
        let mut p = || Ok(());
        let z = RefCell::new(ZaleznosciTest::nowe());
        z.borrow_mut().karty = VecDeque::from([Ok(vec!["1 jarvo: tura".to_owned()]), Ok(Vec::new())]);
        z.borrow_mut().flote.push_back(Ok(WynikWdrozenia {
            agenci: vec!["jarvo-alfa".to_owned()],
            zrestartowane: vec!["brama".to_owned()],
        }));
        assert_eq!(wdroz_test(&u, &z, &mut p).unwrap(), 0);
        assert_eq!(z.borrow().czekaj, vec![CZEKAJ_S]);
        assert_eq!(stan(&u)["stan"], json!("gotowe"));
        assert!(z.borrow().logi.iter().any(|l| l.contains("Gotowe: agenci właściciela")));
        let z2 = RefCell::new(ZaleznosciTest::nowe());
        z2.borrow_mut()
            .flote
            .push_back(Err(F::Wyjatek(wyj("build floty nie przeszedł"))));
        assert_eq!(wdroz_test(&u, &z2, &mut p).unwrap(), 1);
        assert_eq!(stan(&u)["stan"], json!("blad"));
        let z3 = RefCell::new(ZaleznosciTest::nowe());
        z3.borrow_mut().karty.push_back(Err(akt("kanban.db")));
        assert_eq!(wdroz_test(&u, &z3, &mut p).unwrap(), 1);
        assert_eq!(stan(&u)["opis"], json!("kanban.db"));
        let z4 = RefCell::new(ZaleznosciTest::nowe());
        z4.borrow_mut().karty.push_back(Ok(vec!["t_1 jarvo: trwa".to_owned()]));
        z4.borrow_mut().zegary = VecDeque::from([0.0, CZEKAJ_MAKS_S]);
        assert_eq!(wdroz_test(&u, &z4, &mut p).unwrap(), 1);
        assert!(stan(&u)["opis"].as_str().unwrap().contains("nadal pracują"));
        fs::write(u.jarvo_dane().join("state/agenci-request"), "1\n").unwrap();
        let z5 = RefCell::new(ZaleznosciTest::nowe());
        z5.borrow_mut().flote.push_back(Ok(WynikWdrozenia {
            agenci: vec!["jarvo-alfa".to_owned()],
            zrestartowane: vec![],
        }));
        assert_eq!(wdroz_test(&u, &z5, &mut p).unwrap(), 0);
        assert_eq!(stan(&u)["stan"], json!("czeka"));
        assert_eq!(stan(&u)["agenci"], json!([a]));
        assert!(wez_prosbe(&u));
        let z6 = RefCell::new(ZaleznosciTest::nowe());
        z6.borrow_mut().karty.push_back(Ok(vec!["t_1".to_owned()]));
        let mut przerwane = || Err(io::Error::from(io::ErrorKind::Interrupted));
        assert!(wdroz_test(&u, &z6, &mut przerwane).is_err());
        let z7 = RefCell::new(ZaleznosciTest::nowe());
        z7.borrow_mut()
            .flote
            .push_back(Err(F::Przerwanie(w(BladTest::Przerwanie, "", ""))));
        assert!(wdroz_test(&u, &z7, &mut p).is_err());
        let zamek = przenosne::Zamek::new(&u.stan.join("aktualizacja.lock"), false);
        let _trzymany = zamek.zajmij(&mut || Ok(())).unwrap();
        let z8 = RefCell::new(ZaleznosciTest::nowe());
        assert_eq!(wdroz_test(&u, &z8, &mut p).unwrap(), 75);
        assert_eq!(z8.borrow().czekaj.len(), 5);
        assert_eq!(stan(&u)["opis"], json!("trwa aktualizacja"));
    }

    #[test]
    fn uruchom_instrukcja_i_polecenia() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut log = None;
        let mut wynik: Option<Result<Option<i32>, BladTla<BladTest>>> = Some(Ok(Some(123)));
        let mut uruchom = |_u: &Uklad, l: &Path| {
            log = Some(l.to_path_buf());
            wynik.take().unwrap_or(Ok(None))
        };
        assert_eq!(uruchom_w_tle(&u, &mut uruchom).unwrap(), Some(123));
        assert_eq!(log.unwrap(), u.logi.join(LOG));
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
        assert_eq!(instrukcja::<BladTest>(None, &mut stdin).unwrap(), "");
        assert_eq!(instrukcja::<BladTest>(Some("-"), &mut stdin).unwrap(), "z wejscia");
        assert!(matches!(
            instrukcja_z_pliku(t.sciezka().join("nie-ma").to_str().unwrap()),
            Err(Blad::System { .. })
        ));
        let mut stdin = || Ok::<String, I>(String::new());
        let mut wypisz = |_t: &str, _blad: bool| Ok::<(), BladTest>(());
        let mut wdroz = |_u: &Uklad| Ok::<i32, BladTest>(3);
        let kod = polecenie_nowy(
            &u,
            "FutureDoze",
            "prowadzi kanał",
            plik.to_str(),
            plik.to_str().unwrap(),
            true,
            &mut stdin,
            &mut wypisz,
            &mut wdroz,
        )
        .unwrap();
        assert_eq!(kod, 3);
        let kod = polecenie_nowy(
            &u,
            "X",
            "rola",
            None,
            "None",
            false,
            &mut stdin,
            &mut wypisz,
            &mut wdroz,
        )
        .unwrap();
        assert_eq!(kod, 2);
        let brak = t.sciezka().join("nie-ma.md");
        let kod = polecenie_nowy(
            &u,
            "Alfa",
            "rola",
            brak.to_str(),
            brak.to_str().unwrap(),
            false,
            &mut stdin,
            &mut wypisz,
            &mut wdroz,
        )
        .unwrap();
        assert_eq!(kod, 2);
        let mut linie = Vec::new();
        let mut wypisz = |t: &str| {
            linie.push(t.to_owned());
            Ok::<(), BladTest>(())
        };
        assert_eq!(polecenie_lista(&u, true, &mut wypisz).unwrap(), 0);
        let dane: Value = serde_json::from_str(&linie[0]).unwrap();
        assert_eq!(
            dane.as_object().unwrap().keys().map(String::as_str).collect::<Vec<_>>(),
            ["agenci", "wdrozenie", "prosba"]
        );
        assert!(linie[0].starts_with("{\n \"agenci\": ["));
    }
}
