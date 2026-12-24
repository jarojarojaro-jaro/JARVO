//! Skarbiec wiedzy: ścieżki, frontmatter, notatki, streszczenia, znacznik blokady i progi kompilacji.
//!
//! Przeniesione z `wiedza/wiedza.py` (c69cbc2b) w zakresie potrzebnym `wiedza status` i `wiedza doctor`
//! oraz odczytu indeksu. Wszystkie pliki czytamy jak `Path.read_text` (UTF-8, uniwersalne końce linii).

use std::collections::{BTreeMap, HashMap, HashSet};
use std::ffi::OsStr;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::LazyLock;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use regex::{Captures, Regex};
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, parsuj, prawdziwa, tekst_pythona, zaokraglij};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{MACOS, WINDOWS};
use jarvo_fundament::system;
use jarvo_fundament::tekst::{linie, zloz};

#[cfg(test)]
#[path = "zamiana_testy.rs"]
mod zamiana_testy;

/// Maksymalna długość ścieżki notatki (Windows bez LongPathsEnabled).
pub const MAX_SCIEZKI: usize = 240;
/// Godzina i minuta nocnego przebiegu kompilacji (czas lokalny).
pub const KOMPILACJA_NOC: (i64, i64) = (3, 10);
/// Najnowszy szkic czeka tyle, aż kompilacja ruszy (5 min).
pub const SZKIC_SPOKOJ_S: i64 = 5 * 60;
/// Najstarszy szkic czeka tyle, aż kompilacja ruszy (15 min).
pub const SZKIC_NAJSTARSZY_S: i64 = 15 * 60;
/// Po przebiegu przerwanym błędem wywołania modelu kompilacja czeka 15 min.
pub const KOMPILACJA_PO_AWARII_S: f64 = 15.0 * 60.0;
/// Wersja schematu indeksu.
pub const WERSJA_INDEKSU: &str = "5";
/// Znacznik świeżości indeksu przed turą (sekundy).
pub const INDEKS_SWIEZY_S: f64 = 20.0;
/// Plik kluczy notatek w korzeniu skarbca.
pub const PLIK_KLUCZY: &str = ".klucze.json";
/// Znacznik jednego piszącego skarbca.
pub const ZNACZNIK_BLOKADY: &str = "wiedza.lock";
/// Plik blokady systemowej skarbca.
pub const PLIK_ZAMKA: &str = "wiedza.zamek";
/// Starszy znacznik blokady to resztka po awarii.
pub const BLOKADA_STARA_S: f64 = 2.0 * 3600.0;
/// WinError, przy których `os.replace` na Windows bywa chwilowo zablokowany (5, 32, 33).
const ZAJETY_PLIK: [i32; 3] = [5, 32, 33];
/// Liczba prób zamiany pliku (Python `PROBY_ZAMIANY`).
const PROBY_ZAMIANY: i32 = 10;
/// Odstęp po nieudanej próbie rośnie o 50 ms (Python `0.05 * (proba + 1)`).
const KROK_ZAMIANY_MS: u64 = 50;

/// Opis folderu skarbca (`FOLDERY_SKARBCA` z `wiedza.py`).
#[derive(Debug, Clone, Copy)]
#[allow(dead_code)]
pub struct OpisFolderu {
    pub nazwa: &'static str,
    pub tytul: &'static str,
    pub hub: &'static str,
    pub opis: &'static str,
    pub kompilator: bool,
    pub recall: bool,
}

/// Foldery skarbca w kolejności z `wiedza.py` (`FOLDERY_SKARBCA`).
pub static FOLDERY_SKARBCA: [OpisFolderu; 18] = [
    OpisFolderu {
        nazwa: "",
        tytul: "Skarbiec wiedzy",
        hub: "_hub-skarbiec",
        opis: "Strona główna skarbca: huby folderów, liczby, ostatnie zmiany.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "tematy",
        tytul: "Główne tematy",
        hub: "_hub-tematy",
        opis: "Najważniejsze wątki, każdy w jednej notatce: stan teraz, decyzje właściciela, plan, lekcje, linki, otwarte pytania i dziennik. Powstają same z rozmów albo na prośbę właściciela; wpisy dodaje kompilacja, zawsze przez dopisanie.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "jarvo",
        tytul: "Jarvo",
        hub: "_hub-jarvo",
        opis: "Tożsamość Jarva: kim jest (SOUL), zasady pracy, zasady krytyczne i jego pamięć. Notatki generowane z repo i z pamięci Hermesa (zasiew i każda zmiana pamięci); poprawki właściciela w `orzeczenia/`.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "orzeczenia",
        tytul: "Orzeczenia",
        hub: "_hub-orzeczenia",
        opis: "Korekty od człowieka, jedna datowana linia każda. Agent dostaje swoje orzeczenia przed każdą turą.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "user",
        tytul: "Ty",
        hub: "_hub-ty",
        opis: "Kim jesteś, czym się zajmujesz, Twoja firma, decyzje i preferencje (`user/USER.md` z wywiadu Jarva, `user/pamięć jarva o tobie` z pamięci Hermesa, fakty z rozmów).",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "projekty",
        tytul: "Projekty",
        hub: "_hub-projekty",
        opis: "Jedna notatka na misję albo projekt: stan, decyzje, wyniki (linki do plików), marka, agenci.",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "brands",
        tytul: "Marki",
        hub: "_hub-marki",
        opis: "Brand kity (`brands/<marka>/`): kolory, fonty, ton. Orzeczenia marki: `orzeczenia/marki/<marka>.md`.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "inspiracje",
        tytul: "Inspiracje",
        hub: "_hub-inspiracje",
        opis: "Strony referencyjne branż słabo pokrytych w katalogu Inspo (`inspiracje/strony/<branża>/<domena>`): układ, paleta, fonty, zrzuty; pisze Web skillem `inspiracje-stron`. Inspiracja, nie wzór do kopiowania.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "agenci",
        tytul: "Agenci",
        hub: "_hub-agenci",
        opis: "Jeden katalog na aktywnego agenta: hub (rola, skille, skrypty z `fleet.yaml`) i notatki o jego pracy (narzędzia, skille, ograniczenia). Agenci wycofani z floty leżą w `archiwum/agenci/`.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "fleet",
        tytul: "Flota",
        hub: "",
        opis: "Arsenał floty, księga lekcji i węzły skilli (`fleet/skille/`, generowane z repo).",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "podmioty",
        tytul: "Podmioty",
        hub: "_hub-podmioty",
        opis: "Firmy, ludzie w rolach publicznych, narzędzia, usługi, konta: jedna notatka na podmiot, aktualizowana.",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "pojecia",
        tytul: "Pojęcia",
        hub: "_hub-pojecia",
        opis: "Metody, wzorce, definicje, lekcje ogólne: jedna notatka na pojęcie.",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "bledy",
        tytul: "Księga błędów",
        hub: "_hub-bledy",
        opis: "Księga błędów: jedna notatka na rodzaj błędu narzędzia albo pracy, z sygnaturami (dosłowne fragmenty komunikatu), objawem, przyczyną, krokiem „jak poprawnie” i licznikiem wystąpień. Gdy wynik narzędzia ma sygnaturę, wtyczka dopisuje pod nim „To już było” z tym krokiem.",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "rozmowy",
        tytul: "Rozmowy",
        hub: "_hub-rozmowy",
        opis: "Skompilowane ustalenia z rozmów i kart: decyzje, fakty, pliki. Surowe wyciągi leżą w `zrodla/rozmowy/`.",
        kompilator: true,
        recall: true,
    },
    OpisFolderu {
        nazwa: "briefy",
        tytul: "Briefy",
        hub: "_hub-briefy",
        opis: "Poranne briefy (`B-RRRR-MM-DD`) i przeglądy tygodnia (`T-RRRR-Wtt`) z treścią i tabelą decyzji: odpowiedź właściciela, kiedy, co z nią zrobiono. Pisze skrypt `jarvo skrypt briefy`, odpowiedzi dopisuje Jarvo.",
        kompilator: false,
        recall: true,
    },
    OpisFolderu {
        nazwa: "zrodla",
        tytul: "Źródła",
        hub: "",
        opis: "Surowe wyciągi rozmów, raporty kart, pliki i kopia repo (`zrodla/jarvo-repo/`): materiał, nie wiedza.",
        kompilator: false,
        recall: false,
    },
    OpisFolderu {
        nazwa: "skrzynka",
        tytul: "Skrzynka",
        hub: "",
        opis: "Szkice czekające na kompilację (`skrzynka/zrobione/`: już skompilowane).",
        kompilator: false,
        recall: false,
    },
    OpisFolderu {
        nazwa: "archiwum",
        tytul: "Archiwum",
        hub: "_hub-archiwum",
        opis: "Notatki wycofane i zastąpione, w układzie dawnej ścieżki (`archiwum/agenci/<agent>/…`). Poza przypomnieniami i kompilacją; link do notatki zastąpionej prowadzi do następcy (`zastapiona_przez`).",
        kompilator: false,
        recall: false,
    },
];

pub const TOZSAMOSC: &str = "jarvo";
pub const ARCHIWUM: &str = "archiwum";
pub const PROFIL_TOZSAMOSCI: &str = "jarvo";
pub const LUSTRO_REPO: &str = "zrodla/jarvo-repo";
pub const KSIEGA: &str = "bledy";
pub const SKILLE: &str = "fleet/skille";
pub const SUROWE: [&str; 2] = ["zrodla/", "skrzynka/"];
pub const BEZ_FRONTMATTERU: [&str; 6] = ["brands/", "inspiracje/", "user/", "zrodla/", "skrzynka/", "briefy/"];
pub const TYPY: [&str; 15] = [
    "hub",
    "temat",
    "agent",
    "projekt",
    "podmiot",
    "pojecie",
    "fakt",
    "decyzja",
    "lekcja",
    "zrodlo",
    "rozmowa",
    "orzeczenia",
    "skill",
    "blad",
    "tozsamosc",
];
pub const STATUSY: [&str; 6] = [
    "aktualna",
    "do-sprawdzenia",
    "sprzeczna",
    "przestarzala",
    "generowane",
    "wycofana",
];
pub const WYMAGANE: [&str; 4] = ["typ", "utworzono", "zmieniono", "status"];
pub const BEZ_ZRODLA: [&str; 4] = ["hub", "agent", "orzeczenia", "skill"];
pub const O_FLOCIE: [&str; 4] = ["agenci/", "pojecia/", "fleet/", "orzeczenia/"];
pub static KOLEJNOSC_TOZSAMOSCI: [&str; 6] = [
    "jarvo/jak działa jarvo",
    "jarvo/kim jest jarvo",
    "jarvo/zasady pracy",
    "jarvo/zasady krytyczne",
    "jarvo/pamięć jarva",
    "user/pamięć jarva o tobie",
];
pub static PLIKI_PAMIECI: [(&str, &str); 2] = [("memory", "MEMORY.md"), ("user", "USER.md")];
pub static NOTATKI_PAMIECI: [(&str, &str, &str, &str); 2] = [
    (
        "memory",
        "jarvo/pamięć jarva",
        "Pamięć Jarva",
        "Notatki Jarva z narzędzia memory",
    ),
    (
        "user",
        "user/pamięć jarva o tobie",
        "Pamięć Jarva o Tobie",
        "Co Jarvo pamięta o Tobie z narzędzia memory",
    ),
];
pub static NOTATKI_PAMIECI_AGENTA: [(&str, &str, &str, &str); 2] = [
    (
        "memory",
        "pamięć {k}",
        "Pamięć: {s}",
        "Notatki agenta {s} z narzędzia memory",
    ),
    (
        "user",
        "pamięć {k} o tobie",
        "Pamięć {s} o Tobie",
        "Co {s} pamięta o Tobie z narzędzia memory",
    ),
];
pub const SEPARATOR_PAMIECI: &str = "\n§\n";
pub const LIMITY_PAMIECI: (i64, i64) = (2200, 1375);
pub const STAN_PAMIECI: &str = "wiedza-pamiec.json";
pub const ARCHIWUM_PAMIECI: &str = "archiwum-pamieci.md";
pub const ZAMEK_PAMIECI: &str = "wiedza-pamiec.zamek";
pub const PAMIEC_WOLNE_MIN: i64 = 400;
pub const PAMIEC_WOLNE_PO: i64 = 1200;
pub const MAX_STRESZCZENIA_HUBA: usize = 1500;
pub const WEKTORY_CZAS_ZAPISU_S: f64 = 120.0;
pub const WEKTORY_PACZKA: usize = 8;
pub const MAX_ZNAKOW_WEKTORA: usize = 1200;
pub const ZAKAZANE_W_NAZWIE: &str = "*\"\\/<>:|?#^[]";
pub const STOPSLOWA: [&str; 67] = [
    "i", "a", "w", "z", "na", "do", "to", "że", "ze", "się", "sie", "nie", "jak", "co", "czy", "dla", "od", "po",
    "przez", "jest", "są", "sa", "the", "and", "or", "of", "for", "mi", "mnie", "ten", "ta", "te", "ale", "oraz", "o",
    "kto", "we", "gdzie", "kiedy", "czym", "który", "która", "które", "ktory", "ktora", "ktore", "jaki", "jaka",
    "jakie", "ma", "mam", "masz", "być", "byc", "był", "była", "było", "będzie", "bedzie", "ich", "jego", "jej", "nam",
    "nas", "moja", "mój", "moje",
];

pub static DATA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d{4}-\d{2}-\d{2}$").expect("DATA_RE"));
pub static HUB_AGENTA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^agenci/[^/]+/_hub-[^/]+$").expect("HUB_AGENTA_RE"));
pub static SKRYPT_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"`(?:[^`\s]*/)?([\w-]+\.(?:py|sh|js|cjs|mjs))\b[^`]*`").expect("SKRYPT_RE"));
static HASLO_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(has[łl]o|password|passwd)\s*[:=]\s*(\S{4,})").expect("HASLO_RE"));
static SEKRETY: LazyLock<Vec<(&'static str, Regex)>> = LazyLock::new(|| {
    vec![
        (
            "klucz Stripe",
            Regex::new(r"\bsk_(live|test)_[A-Za-z0-9]{8,}").expect("stripe"),
        ),
        (
            "klucz OpenAI/Anthropic",
            Regex::new(r"\bsk-(ant-)?[A-Za-z0-9_-]{20,}").expect("openai"),
        ),
        ("klucz AWS", Regex::new(r"\bAKIA[0-9A-Z]{16}\b").expect("aws")),
        (
            "token GitHub",
            Regex::new(r"\bgh[pousr]_[A-Za-z0-9]{30,}").expect("github"),
        ),
        (
            "token Slack",
            Regex::new(r"\bxox[baprs]-[A-Za-z0-9-]{10,}").expect("slack"),
        ),
        ("klucz Google", Regex::new(r"\bAIza[0-9A-Za-z_-]{30,}").expect("google")),
        (
            "JWT",
            Regex::new(r"\beyJ[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{15,}\.[A-Za-z0-9_-]{10,}").expect("jwt"),
        ),
        (
            "klucz prywatny",
            Regex::new(r"-----BEGIN [A-Z ]*PRIVATE KEY-----").expect("prywatny"),
        ),
    ]
});
static API_KEY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\b(api[_ -]?key|secret|token)\s*[:=]\s*[A-Za-z0-9_\-]{16,}").expect("api"));

/// Foldery poza wyszukiwaniem i przypomnieniami (kolejność `FOLDERY_SKARBCA`).
pub const POZA_WYSZUKIWANIEM: [&str; 3] = ["zrodla/", "skrzynka/", "archiwum/"];
/// Notatki bez nadrabianych kluczy (`BEZ_KLUCZY`).
pub const BEZ_KLUCZY: [&str; 4] = ["zrodla/", "skrzynka/", "archiwum/", "briefy/"];
/// Pliki specjalne w korzeniu skarbca (nie są notatkami).
pub const PLIKI_SPECJALNE: [&str; 4] = ["INDEX.md", "LOG.md", "LINT.md", "SCHEMA.md"];
/// Minimalna liczba słów notatki dzielonej na sekcje.
pub const MIN_SLOW_SEKCJI_NOTATKI: i64 = 300;
/// Minimalna liczba sekcji notatki dzielonej na sekcje.
pub const MIN_SEKCJI: usize = 3;
/// Sekcje pomijane przy dzieleniu notatki.
pub const BEZ_SEKCJI: [&str; 2] = ["Powiązane", "Notatki (lista automatyczna)"];
/// Limity kluczy notatki.
pub const MAX_PYTAN_KLUCZY: usize = 6;
pub const MAX_ZNAKOW_PYTANIA: usize = 200;
pub const MAX_SLOW_KLUCZY: usize = 10;
pub const MAX_ZNAKOW_SLOWA: usize = 60;
/// Maksymalna liczba aliasów jednej notatki.
pub const MAX_ALIASOW: usize = 8;

pub static LINK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\[\[([^\]\|#:]+)(#[^\]\|]*)?(?:\|([^\]]*))?\]\]").expect("LINK_RE"));
static MD_LINK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[([^\]]*)\]\([^)]*\)").expect("MD_LINK_RE"));
/// Podkreślnik jest formatowaniem tylko w parze wokół słów; w `BODY_TOKEN` i ścieżkach należy do nazwy.
static EMPH_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"[*`]+|(^|[\s(„"])_([^_\s][^_]*)_([\s).,:;!?”"]|$)"#).expect("EMPH_RE"));
static STRESZCZENIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?s)<!-- Jarvo:STRESZCZENIE -->\n?(.*?)\n?<!-- /Jarvo:STRESZCZENIE -->").expect("STRESZCZENIE_RE")
});
static LISTA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?s)<!-- Jarvo:GEN lista -->.*?<!-- /Jarvo:GEN lista -->").expect("LISTA_RE"));
static GEN_OPEN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<!-- Jarvo:GEN (\w+) -->").expect("GEN_OPEN_RE"));
static KOMENTARZ_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)<!--.*?-->").expect("KOMENTARZ_RE"));
static AKAPIT_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\n\s*\n").expect("AKAPIT_RE"));
static METADANA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^(updated|zaktualizowano|zmieniono|utworzono|status|data)\s*:").expect("METADANA_RE")
});
static TYTUL_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^# (.+)$").expect("TYTUL_RE"));
static ELEMENT_LISTY_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"\s*("(?:[^"\\]|\\.)*"|'[^']*'|[^,]*)\s*(?:,|$)"#).expect("ELEMENT_LISTY_RE"));
static SEPARATOR_TABELI_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^:?-{2,}:?$").expect("SEPARATOR_TABELI_RE"));
pub static SLOWO_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").expect("SLOWO_RE"));
const ZAREZERWOWANE: [&str; 24] = [
    "con", "prn", "aux", "nul", "conin$", "conout$", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8",
    "com9", "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];

/// `time.time()`.
pub fn czas_epoch() -> f64 {
    #[cfg(debug_assertions)]
    if std::env::var_os("ZEGAR_PROBY").is_some() {
        return 1_795_856_400.0;
    }
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

pub fn mtime_f64(meta: &fs::Metadata) -> f64 {
    match meta.modified() {
        Ok(t) => match t.duration_since(UNIX_EPOCH) {
            Ok(d) => d.as_secs_f64(),
            Err(e) => -e.duration().as_secs_f64(),
        },
        Err(_) => 0.0,
    }
}

fn nfc(rel: String) -> String {
    if MACOS { rel.nfc().collect() } else { rel }
}

/// `wiedza.dzis()`: `WIEDZA_DZIS` albo dzisiejsza data lokalna `RRRR-MM-DD`.
pub fn dzis() -> String {
    if let Ok(v) = std::env::var("WIEDZA_DZIS")
        && !v.is_empty()
    {
        return v;
    }
    #[cfg(debug_assertions)]
    if std::env::var_os("ZEGAR_PROBY").is_some() {
        use chrono::TimeZone;
        if let Some(dt) = chrono::Local.timestamp_opt(1_795_856_400, 0).single() {
            return dt.format("%Y-%m-%d").to_string();
        }
    }
    dzis_lokalny()
}

/// Dzisiejsza data lokalna `RRRR-MM-DD` (bez `WIEDZA_DZIS`, jak `jarvo skrypt briefy`).
pub fn dzis_lokalny() -> String {
    chrono::Local::now().format("%Y-%m-%d").to_string()
}

/// `bez_ogonkow(s)`: NFKD bez znaków łączących, `ł`/`Ł` → `l`/`L`.
pub fn bez_ogonkow(s: &str) -> String {
    s.nfkd()
        .filter(|&c| !unicode_normalization::char::is_combining_mark(c))
        .map(|c| if matches!(c, 'ł' | 'Ł') { 'l' } else { c })
        .collect()
}

pub fn folder_info(nazwa: &str) -> Option<&'static OpisFolderu> {
    FOLDERY_SKARBCA.iter().find(|f| f.nazwa == nazwa)
}

/// `(nazwa pliku huba, tytuł)` folderu z `FOLDERY_SKARBCA`, gdy folder ma hub.
pub fn hub_folder(folder: &str) -> Option<(&'static str, &'static str)> {
    folder_info(folder).and_then(|f| if f.hub.is_empty() { None } else { Some((f.hub, f.tytul)) })
}

/// `Path.read_text(encoding="utf-8", errors="replace")`: odczyt z podmianą złych bajtów i uniwersalnymi końcami linii.
pub fn czytaj_tekst_zastepczo(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

/// `goly_yaml(s, w_liscie)` z `wiedza.py`.
pub fn goly_yaml(s: &str, w_liscie: bool) -> bool {
    if s.is_empty() || s != s.trim() {
        return false;
    }
    let pierwszy = s.chars().next().unwrap_or('\0');
    if "{}[]&*!%@`,|>#'\"".contains(pierwszy) || s == "-" || s == "?" || s.starts_with("- ") || s.starts_with("? ") {
        return false;
    }
    if s.contains(": ") || s.ends_with(':') || s.contains(" #") {
        return false;
    }
    !(w_liscie && s.chars().any(|c| ",[]{}".contains(c)))
}

fn w_cudzyslow(s: &str) -> String {
    format!("\"{}\"", s.replace('\\', "\\\\").replace('"', "\\\""))
}

/// `sklej(fm, tresc)` z `wiedza.py`.
pub fn sklej(fm: &Map<String, Value>, tresc: &str) -> String {
    let mut linie = vec!["---".to_owned()];
    for (k, v) in fm {
        match v {
            Value::Array(elementy) => {
                let czesci: Vec<String> = elementy
                    .iter()
                    .map(|e| {
                        let x = tekst_pythona(e);
                        if goly_yaml(&x, true) { x } else { w_cudzyslow(&x) }
                    })
                    .collect();
                linie.push(format!("{k}: [{}]", czesci.join(", ")));
            }
            Value::Bool(b) => linie.push(format!("{k}: {}", if *b { "true" } else { "false" })),
            inne => {
                let mut s = tekst_pythona(inne);
                if s.is_empty() || s.chars().any(|c| ":#{}\"'".contains(c)) || s != s.trim() || !goly_yaml(&s, false) {
                    s = w_cudzyslow(&s);
                }
                linie.push(format!("{k}: {s}"));
            }
        }
    }
    linie.push("---".to_owned());
    format!("{}\n{}", linie.join("\n"), tresc.trim_start_matches('\n'))
}

/// `zly_naglowek(text)` z `wiedza.py`.
pub fn zly_naglowek(text: &str) -> String {
    if !text.starts_with("---\n") {
        return String::new();
    }
    let koniec = text[4..].find("\n---").map(|i| i + 4).unwrap_or(4);
    for linia in linie(&text[4..koniec]) {
        if linia.trim().is_empty()
            || linia.trim_start().starts_with('#')
            || matches!(linia.chars().next(), Some(' ' | '\t'))
        {
            continue;
        }
        let Some((_k, wart)) = linia.split_once(':') else {
            continue;
        };
        let v = wart.trim();
        if v.is_empty() || matches!(v.chars().next(), Some('\'' | '"')) || matches!(v, "|" | ">" | "|-" | ">-") {
            continue;
        }
        if v.starts_with('[') && v.ends_with(']') && v.len() >= 2 {
            let elementy = elementy_listy(&v[1..v.len() - 1]);
            if elementy
                .iter()
                .any(|x| !matches!(x.chars().next(), Some('\'' | '"')) && !goly_yaml(x, true))
            {
                return linia.to_owned();
            }
        } else if !goly_yaml(v, false) {
            return linia.to_owned();
        }
    }
    String::new()
}

/// `zawiera_sekret(text)` z `wiedza.py`: nazwa znalezionego sekretu albo `None`.
pub fn zawiera_sekret(text: &str) -> Option<&'static str> {
    for (nazwa, wzor) in SEKRETY.iter() {
        if wzor.is_match(text) {
            return Some(*nazwa);
        }
    }
    for caps in HASLO_RE.captures_iter(text) {
        if let Some(token) = caps.get(2) {
            let t = token.as_str();
            let znak = t
                .chars()
                .any(|c| c.is_numeric() || (!(c.is_alphanumeric() || c == '_') && !c.is_whitespace()));
            if znak || t.chars().count() >= 10 {
                return Some("hasło w tekście");
            }
        }
    }
    if API_KEY_RE.is_match(text) {
        return Some("klucz API w tekście");
    }
    None
}

/// `nazwa_pliku(tytul)` z `wiedza.py`.
pub fn nazwa_pliku(tytul: &str) -> String {
    let nfc_tytul: String = tytul.nfc().collect();
    let mut s = String::new();
    for c in nfc_tytul.trim().to_lowercase().chars() {
        if c.is_alphanumeric() || " ,-.()".contains(c) {
            s.push(c);
        } else {
            s.push(' ');
        }
    }
    let mut sklejone = String::new();
    let mut poprzednia_spacja = false;
    for c in s.chars() {
        if c.is_whitespace() {
            if !poprzednia_spacja {
                sklejone.push(' ');
            }
            poprzednia_spacja = true;
        } else {
            sklejone.push(c);
            poprzednia_spacja = false;
        }
    }
    let s = sklejone.trim_matches(|c| c == ' ' || c == '.' || c == '-');
    let s: String = s.chars().take(70).collect();
    let s = s.trim_end_matches([' ', '.', '-']);
    let s = if s.is_empty() { "notatka" } else { s };
    if urzadzenie_windows(s) {
        format!("{s} (notatka)")
    } else {
        s.to_owned()
    }
}

/// `nieprzenosna(czesc)` z `wiedza.py`.
pub fn nieprzenosna(czesc: &str) -> Option<&'static str> {
    if urzadzenie_windows(czesc) {
        return Some("nazwa urządzenia Windows");
    }
    if czesc != czesc.trim_end_matches(['.', ' ']) {
        return Some("kropka albo spacja na końcu (Windows ją obetnie)");
    }
    if czesc.nfc().collect::<String>() != czesc {
        return Some("znaki zapisane spoza NFC (inny zapis polskich liter: link i nazwa się rozjadą)");
    }
    None
}

/// `zastap_blok(text, nazwa, tresc)` z `wiedza.py`.
pub fn zastap_blok(text: &str, nazwa: &str, tresc: &str) -> String {
    let blok = format!(
        "<!-- Jarvo:GEN {nazwa} -->\n{}\n<!-- /Jarvo:GEN {nazwa} -->",
        tresc.trim()
    );
    let wzor = Regex::new(&format!(
        r"(?s)<!-- Jarvo:GEN {} -->.*?<!-- /Jarvo:GEN {} -->",
        regex::escape(nazwa),
        regex::escape(nazwa)
    ))
    .expect("zastap_blok");
    if wzor.is_match(text) {
        wzor.replace_all(text, |_: &Captures<'_>| blok.clone()).into_owned()
    } else {
        format!("{}\n\n{blok}\n", text.trim_end_matches('\n'))
    }
}

/// `wstaw_streszczenie(tresc, streszczenie)` z `wiedza.py`.
pub fn wstaw_streszczenie(tresc: &str, streszczenie: &str) -> String {
    let blok = format!(
        "<!-- Jarvo:STRESZCZENIE -->\n{}\n<!-- /Jarvo:STRESZCZENIE -->",
        streszczenie.trim()
    );
    if STRESZCZENIE_RE.is_match(tresc) {
        return STRESZCZENIE_RE
            .replacen(tresc, 1, |_: &Captures<'_>| blok.clone())
            .into_owned();
    }
    let naglowek = Regex::new(r"(?s)\A\s*# [^\n]*\n(?:\s*\n\*\*[^\n]*\*\*[ \t]*\n)?").expect("wstaw_streszczenie");
    match naglowek.find(tresc) {
        None => format!("{blok}\n\n{}", tresc.trim_start_matches('\n')),
        Some(m) => format!(
            "{}\n\n{blok}\n\n{}",
            tresc[..m.end()].trim_end_matches('\n'),
            tresc[m.end()..].trim_start_matches('\n')
        ),
    }
}

/// WinError błędu (`None` poza Windows, jak brak atrybutu `winerror` w Pythonie).
fn winerror_z(e: &io::Error, windows: bool) -> Option<i32> {
    if windows { e.raw_os_error() } else { None }
}

fn zajety_plik_z(e: &io::Error, windows: bool) -> bool {
    winerror_z(e, windows).is_some_and(|kod| ZAJETY_PLIK.contains(&kod))
}

/// Pętla `zamien_plik` z wstrzykiwaną podmianą i snem (testy bez prawdziwego czekania).
fn zamien_plik_z(
    zrodlo: &Path,
    cel: &Path,
    windows: bool,
    podmien: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    spij: &mut dyn FnMut(Duration),
) -> Result<(), Blad> {
    for proba in 0..PROBY_ZAMIANY {
        match podmien(zrodlo, cel) {
            Ok(()) => {
                ustaw_czas_proby(cel);
                return Ok(());
            }
            Err(e) if zajety_plik_z(&e, windows) && proba < PROBY_ZAMIANY - 1 => {
                spij(Duration::from_millis(KROK_ZAMIANY_MS * (proba as u64 + 1)));
            }
            Err(e) => return Err(Blad::systemu2(e, zrodlo, cel)),
        }
    }
    Ok(())
}

/// W próbie porównawczej (`ZEGAR_PROBY`) pliki zapisane przez skarbiec dostają czas próby,
/// jak w `tests/porownanie_panelu/zegar/sitecustomize.py`; dzięki temu `mtime` notatek w `wiedza.db`
/// i `zmieniono` pamięci nie zależą od tempa procesów.
pub fn ustaw_czas_proby(p: &Path) {
    if std::env::var_os("ZEGAR_PROBY").is_none() {
        return;
    }
    let Ok(plik) = fs::OpenOptions::new().write(true).open(p) else {
        return;
    };
    let czas = std::time::UNIX_EPOCH + Duration::from_secs(1_795_856_400);
    let _ = plik.set_times(fs::FileTimes::new().set_accessed(czas).set_modified(czas));
}

/// `zamien_plik` z `wiedza.py`: `os.replace` z ponowieniami na Windows.
pub fn zamien_plik(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let mut podmien = |z: &Path, na: &Path| przenosne::zamien(z, na);
    let mut spij = |czas: Duration| std::thread::sleep(czas);
    zamien_plik_z(zrodlo, cel, WINDOWS, &mut podmien, &mut spij)
}

#[cfg(unix)]
fn ident_watku() -> usize {
    // SAFETY: pthread_self nie przyjmuje argumentów. Na macOS pthread_t jest wskaźnikiem.
    unsafe { libc::pthread_self() as usize }
}

#[cfg(windows)]
fn ident_watku() -> u64 {
    // SAFETY: `GetCurrentThreadId()` nie przyjmuje argumentów i zwraca identyfikator bieżącego wątku.
    let ident = unsafe { windows_sys::Win32::System::Threading::GetCurrentThreadId() };
    ident as u64
}

fn sciezka_tymczasowa(p: &Path, z_watkiem: bool) -> PathBuf {
    let mut nazwa = p.file_name().map(|n| n.to_os_string()).unwrap_or_default();
    if z_watkiem {
        nazwa.push(format!(".{}-{}.tmp", std::process::id(), ident_watku()));
    } else {
        nazwa.push(format!(".{}.tmp", std::process::id()));
    }
    p.with_file_name(nazwa)
}

/// `zapisz_atomowo` z `wiedza.py`: plik tymczasowy i `zamien_plik` (z ponowieniami).
fn zapisz_atomowo_z(
    p: &Path,
    tekst: &str,
    z_watkiem: bool,
    windows: bool,
    podmien: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
    spij: &mut dyn FnMut(Duration),
) -> Result<(), Blad> {
    let rodzic = p
        .parent()
        .filter(|r| !r.as_os_str().is_empty())
        .unwrap_or_else(|| Path::new("."));
    fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
    let tmp = sciezka_tymczasowa(p, z_watkiem);
    fs::write(&tmp, tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
    zamien_plik_z(&tmp, p, windows, podmien, spij)
}

pub fn urzadzenie_windows(nazwa: &str) -> bool {
    let pierwsza = nazwa.split('.').next().unwrap_or("").trim().to_lowercase();
    ZAREZERWOWANE.contains(&pierwsza.as_str())
}

/// `Path.as_posix()`.
pub fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if WINDOWS { tekst.replace('\\', "/") } else { tekst }
}

/// `str(x or "")` dla wartości z frontmattera.
pub fn wartosc_str_or_empty(fm: &Map<String, Value>, klucz: &str) -> String {
    match fm.get(klucz) {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => String::new(),
    }
}

/// `str(fm.get("typ") or ("hub" if hub else ""))`.
pub fn typ_notatki(fm: &Map<String, Value>, hub: bool) -> String {
    match fm.get("typ") {
        Some(v) if prawdziwa(v) => tekst_pythona(v),
        _ => {
            if hub {
                "hub".to_owned()
            } else {
                String::new()
            }
        }
    }
}

/// `re.findall(r"\w+", s)`.
pub fn liczba_slow(s: &str) -> i64 {
    SLOWO_RE.find_iter(s).count() as i64
}

/// `podziel(text)` z `wiedza.py`: frontmatter i treść.
pub fn podziel(text: &str) -> (Map<String, Value>, String) {
    if !text.starts_with("---\n") {
        return (Map::new(), text.to_owned());
    }
    let Some(koniec) = text[4..].find("\n---").map(|i| i + 4) else {
        return (Map::new(), text.to_owned());
    };
    let naglowek = &text[4..koniec];
    let mut tresc = &text[koniec + 4..];
    if let Some(reszta) = tresc.strip_prefix('\n') {
        tresc = reszta;
    }
    let mut fm = Map::new();
    for linia in linie(naglowek) {
        if linia.trim().is_empty() || linia.trim_start().starts_with('#') {
            continue;
        }
        if matches!(linia.chars().next(), Some(' ' | '\t')) {
            continue;
        }
        if let Some((klucz, wart)) = linia.split_once(':') {
            fm.insert(klucz.trim().to_owned(), wartosc_frontmatteru(wart.trim()));
        }
    }
    (fm, tresc.to_owned())
}

fn elementy_listy(wnetrze: &str) -> Vec<String> {
    ELEMENT_LISTY_RE
        .captures_iter(wnetrze)
        .filter_map(|c| c.get(1))
        .map(|m| m.as_str().trim().to_owned())
        .filter(|s| !s.is_empty())
        .collect()
}

fn unescape_cudzyslow(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut znaki = s.chars();
    while let Some(c) = znaki.next() {
        if c == '\\' {
            match znaki.next() {
                Some(d @ ('"' | '\\')) => out.push(d),
                Some(d) => {
                    out.push('\\');
                    out.push(d);
                }
                None => out.push('\\'),
            }
        } else {
            out.push(c);
        }
    }
    out
}

fn wartosc_frontmatteru(v: &str) -> Value {
    if v.starts_with('[') && v.ends_with(']') && v.len() >= 2 {
        let wnetrze = &v[1..v.len() - 1];
        let mut elementy = Vec::new();
        for x in elementy_listy(wnetrze) {
            if x.starts_with('\'') || x.starts_with('"') {
                elementy.push(wartosc_frontmatteru(&x));
            } else {
                elementy.push(Value::String(x));
            }
        }
        return Value::Array(elementy);
    }
    if v.len() >= 2 && v.starts_with('"') && v.ends_with('"') {
        return Value::String(unescape_cudzyslow(&v[1..v.len() - 1]));
    }
    if v.len() >= 2 && v.starts_with('\'') && v.ends_with('\'') {
        return Value::String(v[1..v.len() - 1].to_owned());
    }
    match v {
        "true" => Value::Bool(true),
        "false" => Value::Bool(false),
        _ => Value::String(v.to_owned()),
    }
}

/// `bez_markdown(s)`.
pub fn bez_markdown(s: &str) -> String {
    let s = LINK_RE.replace_all(s, |caps: &Captures<'_>| {
        let g1 = caps.get(1).map_or("", |m| m.as_str());
        let g3 = caps.get(3).map_or("", |m| m.as_str());
        let wybrana = if g3.is_empty() { g1 } else { g3 };
        wybrana.trim().to_owned()
    });
    let s = MD_LINK_RE.replace_all(&s, "$1");
    EMPH_RE.replace_all(&s, "$1$2$3").trim().to_owned()
}

pub fn podsumowanie_huba(tresc: &str) -> String {
    STRESZCZENIE_RE
        .captures(tresc)
        .and_then(|c| c.get(1))
        .map_or_else(String::new, |m| m.as_str().trim().to_owned())
}

fn wiersze_tabeli(tresc: &str, ile: usize) -> String {
    let mut naglowek: Option<Vec<String>> = None;
    let mut wiersze: Vec<String> = Vec::new();
    for linia in linie(tresc) {
        let s = linia.trim();
        if !s.starts_with('|') {
            if naglowek.is_some() {
                break;
            }
            continue;
        }
        let komorki: Vec<String> = s.trim_matches('|').split('|').map(|k| bez_markdown(k.trim())).collect();
        if naglowek.is_none() {
            naglowek = Some(komorki);
        } else if !komorki
            .iter()
            .filter(|k| !k.is_empty())
            .all(|k| SEPARATOR_TABELI_RE.is_match(k))
        {
            let mut czesci = Vec::new();
            for (i, k) in komorki.iter().enumerate() {
                if k.is_empty() {
                    continue;
                }
                let n = naglowek.as_ref().and_then(|h| h.get(i)).map_or("", String::as_str);
                if !n.is_empty() && i > 0 {
                    czesci.push(format!("{n}: {k}"));
                } else {
                    czesci.push(k.clone());
                }
            }
            wiersze.push(czesci.join(", "));
            if wiersze.len() >= ile {
                break;
            }
        }
    }
    wiersze.join("; ")
}

/// `streszczenie_tresci(tresc, od)` z `wiedza.py`.
pub fn streszczenie_tresci(tresc: &str, od: usize) -> String {
    let podsumowanie = podsumowanie_huba(tresc);
    if !podsumowanie.is_empty() {
        let akapit = AKAPIT_RE.split(&podsumowanie).next().unwrap_or("");
        let mut czesci = Vec::new();
        for l in linie(akapit) {
            let s = l.trim();
            if s.is_empty() {
                continue;
            }
            let s = s.trim_start_matches(['-', '*', '•', ' ']);
            czesci.push(bez_markdown(s.trim()));
        }
        return czesci.join(" ");
    }
    let mut out = String::new();
    let mut punkty: Vec<String> = Vec::new();
    if od > 0 {
        let reszta = tresc.get(od..).unwrap_or("");
        let bez_komentarzy = KOMENTARZ_RE.replace_all(reszta, "");
        for linia in linie(&bez_komentarzy) {
            let s = linia.trim();
            if (s.is_empty() && !out.is_empty()) || (s.starts_with('#') && !punkty.is_empty() && out.is_empty()) {
                break;
            }
            if s.starts_with("- ") && out.is_empty() && punkty.len() < 3 {
                punkty.push(bez_markdown(&s[2..]));
            }
            if !s.is_empty()
                && !s.starts_with('#')
                && !s.starts_with("<!--")
                && !s.starts_with('|')
                && !s.starts_with('-')
                && !s.starts_with("```")
                && !METADANA_RE.is_match(s)
            {
                let b = bez_markdown(s);
                out = format!("{out} {b}").trim().to_owned();
            }
        }
        if out.is_empty() && !punkty.is_empty() {
            return punkty
                .into_iter()
                .filter(|p| !p.is_empty())
                .collect::<Vec<_>>()
                .join("; ");
        }
    }
    if out.is_empty() {
        for linia in linie(tresc) {
            let s = linia.trim();
            if !s.is_empty()
                && !s.starts_with('#')
                && !s.starts_with("<!--")
                && !s.starts_with('|')
                && !s.starts_with('-')
                && !s.starts_with("```")
                && !s.starts_with("---")
                && !METADANA_RE.is_match(s)
            {
                return bez_markdown(s);
            }
        }
        return wiersze_tabeli(tresc, 2);
    }
    out
}

fn bloki_gen(tekst: &str) -> Vec<(usize, usize)> {
    let mut wynik = Vec::new();
    let mut od = 0;
    while od < tekst.len() {
        let reszta = &tekst[od..];
        let Some(open) = GEN_OPEN_RE.captures(reszta) else {
            break;
        };
        let cale = open.get(0).expect("GEN_OPEN_RE ma grupę 0");
        let start = od + cale.start();
        let koniec_otwarcia = od + cale.end();
        let nazwa = open.get(1).map_or("", |m| m.as_str());
        let close = format!("<!-- /Jarvo:GEN {nazwa} -->");
        if let Some(rel) = tekst[koniec_otwarcia..].find(&close) {
            let koniec = koniec_otwarcia + rel + close.len();
            wynik.push((start, koniec));
            od = koniec;
        } else {
            od = koniec_otwarcia;
        }
    }
    wynik
}

fn usun_bloki_gen(tekst: &str, usun_wszystkie: bool) -> String {
    let bloki = bloki_gen(tekst);
    if bloki.is_empty() {
        return tekst.to_owned();
    }
    let mut out = String::with_capacity(tekst.len());
    let mut ostatni = 0;
    for (a, b) in bloki {
        out.push_str(&tekst[ostatni..a]);
        let blok = &tekst[a..b];
        if usun_wszystkie || blok.contains("GEN lista") {
            // pomijamy blok
        } else {
            out.push_str(blok);
        }
        ostatni = b;
    }
    out.push_str(&tekst[ostatni..]);
    out
}

/// Wymienia/uswa bloki `GEN lista` w treści (jak `GEN_RE.sub(..., tresc)`).
pub fn bez_gen_lista(tresc: &str) -> String {
    usun_bloki_gen(tresc, false)
}

/// Usuwa wszystkie bloki `GEN` (jak `GEN_RE.sub("", tresc)`).
pub fn bez_gen(tresc: &str) -> String {
    usun_bloki_gen(tresc, true)
}

/// Usuwa bloki `GEN lista` (jak `LISTA_RE.sub("", tresc)`).
pub fn bez_listy_gen(tresc: &str) -> String {
    LISTA_RE.replace_all(tresc, "").into_owned()
}

fn podziel_sekcje(tresc: &str) -> Vec<(String, String, String)> {
    let mut starts: Vec<usize> = Vec::new();
    if tresc.starts_with("## ") {
        starts.push(0);
    }
    for (i, _) in tresc.match_indices('\n') {
        let pos = i + 1;
        if tresc[pos..].starts_with("## ") {
            starts.push(pos);
        }
    }
    let mut out = Vec::new();
    for (idx, &start) in starts.iter().enumerate() {
        let end = starts.get(idx + 1).copied().unwrap_or(tresc.len());
        let fragment = &tresc[start..end];
        let Some(line_end) = fragment.find('\n') else {
            continue;
        };
        let heading_raw = &fragment[3..line_end];
        if heading_raw.is_empty() {
            continue;
        }
        let raw = fragment.trim().to_owned();
        let nazwa = heading_raw.trim().to_owned();
        let body = raw.split_once('\n').map_or(raw.as_str(), |(_, b)| b).trim().to_owned();
        out.push((nazwa, raw, body));
    }
    out
}

/// `sekcje_notatki(n)`.
pub fn sekcje_notatki(n: &Notatka) -> Vec<(String, String)> {
    if n.hub() || POZA_WYSZUKIWANIEM.iter().any(|p| n.sciezka.starts_with(p)) {
        return Vec::new();
    }
    let tresc = bez_gen_lista(&n.tresc);
    let mut sekcje = Vec::new();
    for (nazwa, raw, body) in podziel_sekcje(&tresc) {
        if BEZ_SEKCJI.contains(&nazwa.as_str()) {
            continue;
        }
        if body.is_empty() {
            continue;
        }
        sekcje.push((nazwa, raw));
    }
    let wymuszone = n.fm.get("sekcje").and_then(Value::as_bool) == Some(true);
    if wymuszone || (sekcje.len() >= MIN_SEKCJI && n.slowa >= MIN_SLOW_SEKCJI_NOTATKI) {
        sekcje
    } else {
        Vec::new()
    }
}

fn wytnij_sekcje(n: &Notatka, sekcja: &str) -> Option<Notatka> {
    let klucz = zloz(sekcja).trim().to_owned();
    for (nazwa, raw, _body) in podziel_sekcje(&n.tresc) {
        if zloz(&nazwa).trim() == klucz.as_str() {
            let tytul = format!("{}: {}", n.tytul, nazwa);
            let streszczenie: String = streszczenie_tresci(&raw, 0).chars().take(240).collect();
            let linki = n
                .linki
                .iter()
                .filter(|(cel, _, _)| raw.contains(format!("[[{cel}").as_str()))
                .cloned()
                .collect();
            let slowa = liczba_slow(&raw);
            return Some(Notatka {
                sciezka: format!("{}#{}", n.sciezka, nazwa),
                tytul,
                streszczenie,
                fm: n.fm.clone(),
                tresc: format!("{raw}\n"),
                linki,
                slowa,
                mtime: n.mtime,
                rozmiar: n.rozmiar,
            });
        }
    }
    None
}

pub fn aliasy_notatki(n: &Notatka) -> Vec<String> {
    let surowe = match n.fm.get("aliasy") {
        Some(v) if prawdziwa(v) => v,
        _ => return Vec::new(),
    };
    let lista: Vec<String> = match surowe {
        Value::Array(a) => a
            .iter()
            .map(|v| match v {
                Value::String(s) => s.chars().take(60).collect(),
                inne => tekst_pythona(inne).chars().take(60).collect(),
            })
            .collect(),
        Value::String(s) => s.split(',').map(str::to_owned).collect(),
        inne => tekst_pythona(inne).split(',').map(str::to_owned).collect(),
    };
    let mut out: Vec<String> = Vec::new();
    for a in lista {
        let fraza = SLOWO_RE
            .find_iter(&zloz(&a))
            .map(|m| m.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        if !fraza.is_empty() && !out.contains(&fraza) {
            out.push(fraza);
            if out.len() >= MAX_ALIASOW {
                break;
            }
        }
    }
    out
}

/// Notatka skarbca (bez frontmatteru w `tresc`).
#[derive(Debug, Clone)]
pub struct Notatka {
    pub sciezka: String,
    pub tytul: String,
    pub streszczenie: String,
    pub fm: Map<String, Value>,
    pub tresc: String,
    pub linki: Vec<(String, String, bool)>,
    pub slowa: i64,
    pub mtime: f64,
    pub rozmiar: i64,
}

impl Notatka {
    pub fn folder(&self) -> String {
        match self.sciezka.split_once('/') {
            Some((f, _)) => f.to_owned(),
            None => String::new(),
        }
    }

    pub fn hub(&self) -> bool {
        self.sciezka.rsplit('/').next().is_some_and(|s| s.starts_with("_hub-"))
    }

    pub fn typ(&self) -> String {
        typ_notatki(&self.fm, self.hub())
    }
}

fn zwykly_cel(cel: &str) -> bool {
    if cel.ends_with(".md") || cel.contains('\\') {
        return false;
    }
    let z_md = format!("{cel}.md");
    if PLIKI_SPECJALNE.contains(&z_md.as_str()) {
        return false;
    }
    cel.split('/')
        .all(|c| !c.is_empty() && c != "." && c != ".." && !c.starts_with('.') && c != "_szablon")
}

fn linki_z_tresci(tresc: &str) -> Vec<(String, String, bool)> {
    let auto = bloki_gen(tresc);
    let mut out = Vec::new();
    for caps in LINK_RE.captures_iter(tresc) {
        let Some(cale) = caps.get(0) else {
            continue;
        };
        let mut cel = caps.get(1).map_or("", |m| m.as_str()).trim().to_owned();
        if cel.ends_with(".md") {
            cel.truncate(cel.len() - 3);
        }
        let automat = auto.iter().any(|(a, b)| *a <= cale.start() && cale.start() < *b);
        let etykieta_raw = caps
            .get(3)
            .map(|m| m.as_str())
            .filter(|s| !s.is_empty())
            .unwrap_or(cel.as_str());
        let etykieta = etykieta_raw.trim().to_owned();
        out.push((cel, etykieta, automat));
    }
    out
}

/// Skarbiec wiedzy: katalog notatek i katalog stanu (indeks, znaczniki).
#[derive(Debug, Clone)]
pub struct Skarbiec {
    pub root: PathBuf,
    pub stan: PathBuf,
    pub pomin: Vec<String>,
}

impl Skarbiec {
    pub fn nowy(root: &Path, stan: &Path) -> Result<Self, Blad> {
        Self::nowy_z_pominem(root, stan, Vec::new())
    }

    /// `SkarbiecSesji`: skarbiec z notatkami albo folderami z `pomin` poza indeksem.
    pub fn nowy_z_pominem(root: &Path, stan: &Path, pomin: Vec<String>) -> Result<Self, Blad> {
        let root = system::realpath(root.as_os_str()).map_err(|e| Blad::systemu(e, root))?;
        let stan = system::realpath(stan.as_os_str()).map_err(|e| Blad::systemu(e, stan))?;
        Ok(Self { root, stan, pomin })
    }

    /// Bezpieczna ścieżka w skarbcu (`Skarbiec.plik`).
    pub fn plik(&self, rel: &str) -> Result<PathBuf, Blad> {
        let mut rel = rel.trim().trim_start_matches('/').to_owned();
        if WINDOWS && (rel.contains(':') || rel.contains('\\')) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nazwa z „:” albo „\\” (Windows jej nie przyjmie): {rel}"),
            ));
        }
        if !rel.ends_with(".md") {
            rel.push_str(".md");
        }
        if WINDOWS && rel.split('/').any(urzadzenie_windows) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nazwa urządzenia Windows (CON, NUL, COM1…): {rel}"),
            ));
        }
        let polaczona = self.root.join(&rel);
        let p = system::realpath(polaczona.as_os_str()).map_err(|e| Blad::systemu(e, &polaczona))?;
        if p != self.root && !p.starts_with(&self.root) {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("ścieżka poza skarbcem: {rel}"),
            ));
        }
        Ok(p)
    }

    /// Ścieżka notatki względem skarbca, bez `.md`, z `/`.
    pub fn rel(&self, p: &Path) -> String {
        let wzgledna = p.strip_prefix(&self.root).unwrap_or(p);
        let mut tekst = nfc(as_posix(wzgledna));
        if tekst.ends_with(".md") {
            let dl = tekst.len() - 3;
            tekst.truncate(dl);
        }
        tekst
    }

    fn zbierz_pliki(&self, katalog: &Path, wzgledne: &mut Vec<String>, out: &mut BTreeMap<String, (f64, i64)>) {
        let Ok(wpisy) = fs::read_dir(katalog) else {
            return;
        };
        let mut podkatalogi = Vec::new();
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            let sciezka = wpis.path();
            let Ok(ft) = wpis.file_type() else {
                continue;
            };
            if ft.is_dir() {
                if !nazwa.starts_with('.') && nazwa != "_szablon" {
                    podkatalogi.push((nazwa, sciezka));
                }
                continue;
            }
            if ft.is_symlink() && fs::metadata(&sciezka).is_ok_and(|m| m.is_dir()) {
                continue;
            }
            if !nazwa.ends_with(".md") || nazwa.starts_with('.') {
                continue;
            }
            if wzgledne.is_empty() && PLIKI_SPECJALNE.contains(&nazwa.as_str()) {
                continue;
            }
            let rel = if wzgledne.is_empty() {
                nazwa[..nazwa.len() - 3].to_owned()
            } else {
                format!("{}/{}", wzgledne.join("/"), &nazwa[..nazwa.len() - 3])
            };
            if WINDOWS && format!("{rel}.md").split('/').any(urzadzenie_windows) {
                continue;
            }
            let Ok(meta) = fs::metadata(&sciezka) else {
                continue;
            };
            out.insert(nfc(rel), (mtime_f64(&meta), meta.len() as i64));
        }
        for (nazwa, p) in podkatalogi {
            wzgledne.push(nazwa);
            self.zbierz_pliki(&p, wzgledne, out);
            wzgledne.pop();
        }
    }

    /// `Skarbiec.pliki_ze_stanem()`: notatki (ścieżka bez `.md`) → (mtime, rozmiar), posortowane.
    pub fn pliki_ze_stanem(&self) -> BTreeMap<String, (f64, i64)> {
        let mut out = BTreeMap::new();
        let mut wzgledne = Vec::new();
        self.zbierz_pliki(&self.root, &mut wzgledne, &mut out);
        if !self.pomin.is_empty() {
            out.retain(|rel, _| {
                !self
                    .pomin
                    .iter()
                    .any(|p| rel == p || rel.split_once('/').is_some_and(|(folder, _)| folder == p.as_str()))
            });
        }
        out
    }

    pub fn istnieje(&self, rel: &str) -> Result<bool, Blad> {
        match self.plik(rel) {
            Ok(p) => Ok(p.is_file()),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }) => Ok(false),
            Err(e) => Err(e),
        }
    }

    pub fn przekierowanie(&self, rel: &str) -> Result<Option<String>, Blad> {
        let bez_md = rel.trim().trim_matches('/');
        let bez_md = bez_md.strip_suffix(".md").unwrap_or(bez_md);
        if bez_md.is_empty() || bez_md.starts_with("archiwum/") {
            return Ok(None);
        }
        let stara = format!("archiwum/{bez_md}");
        if !self.istnieje(&stara)? {
            return Ok(None);
        }
        let p = self.plik(&stara)?;
        let Ok(dane) = fs::read(&p) else {
            return Ok(Some(stara));
        };
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst).into_owned();
        let (fm, _) = podziel(&tekst);
        let nastepca_raw = wartosc_str_or_empty(&fm, "zastapiona_przez");
        let nastepca_trim = nastepca_raw.trim().trim_matches('/');
        let nastepca = nastepca_trim.strip_suffix(".md").unwrap_or(nastepca_trim);
        if !nastepca.is_empty() && !nastepca.starts_with("archiwum/") && self.istnieje(nastepca)? {
            Ok(Some(nastepca.to_owned()))
        } else {
            Ok(Some(stara))
        }
    }

    /// `Skarbiec.rozwiaz(cel, znane, zbior)`.
    pub fn rozwiaz(
        &self,
        cel: &str,
        znane: Option<&HashMap<String, String>>,
        zbior: Option<&HashSet<String>>,
    ) -> Result<Option<String>, Blad> {
        let cel = cel.trim().trim_start_matches('/').to_owned();
        if let Some(z) = zbior
            && z.contains(&cel)
        {
            return Ok(Some(cel));
        }
        if (zbior.is_none() || !zwykly_cel(&cel)) && self.istnieje(&cel)? {
            return Ok(Some(cel));
        }
        if !cel.contains('/') {
            return Ok(znane.and_then(|m| m.get(&cel).cloned()));
        }
        Ok(None)
    }

    /// `Skarbiec.wczytaj(rel)`.
    pub fn wczytaj(&self, rel: &str) -> Result<Notatka, Blad> {
        if let Some((baza, sekcja)) = rel.split_once('#') {
            let n = self.wczytaj(baza)?;
            if !sekcja_is_empty(sekcja)
                && let Some(s) = wytnij_sekcje(&n, sekcja)
            {
                return Ok(s);
            }
            return Ok(n);
        }
        let mut p = self.plik(rel)?;
        if !p.exists()
            && let Some(rodzic) = p.parent()
            && rodzic.is_dir()
        {
            let klucz = p.file_name().map(|n| zloz(&n.to_string_lossy())).unwrap_or_default();
            if let Ok(wpisy) = fs::read_dir(rodzic) {
                let mut kandydaci: Vec<PathBuf> = wpisy
                    .flatten()
                    .map(|w| w.path())
                    .filter(|q| {
                        q.file_name()
                            .and_then(|n| n.to_str())
                            .is_some_and(|n| n.ends_with(".md"))
                    })
                    .collect();
                kandydaci.sort();
                for q in kandydaci {
                    let nazwa = q
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_default();
                    if zloz(&nazwa) == klucz {
                        p = q;
                        break;
                    }
                }
            }
        }
        if !p.exists()
            && let Some(nowa) = self.przekierowanie(rel)?
        {
            p = self.plik(&nowa)?;
        }
        let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
        let tekst = String::from_utf8_lossy(&dane);
        let tekst = przenosne::nowe_linie(&tekst).into_owned();
        let (fm, tresc) = podziel(&tekst);
        let rel_p = self.rel(&p);
        let (tytul, od) = match TYTUL_RE.captures(&tresc) {
            Some(c) => (
                bez_markdown(c.get(1).map_or("", |m| m.as_str())),
                c.get(0).map_or(0, |m| m.end()),
            ),
            None => (rel_p.rsplit('/').next().unwrap_or(&rel_p).to_owned(), 0),
        };
        let streszczenie: String = streszczenie_tresci(&tresc, od).chars().take(240).collect();
        let slowa = liczba_slow(&bez_gen(&tresc));
        let meta = fs::metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
        let mtime = mtime_f64(&meta);
        let rozmiar = meta.len() as i64;
        let linki = linki_z_tresci(&tresc);
        Ok(Notatka {
            sciezka: rel_p,
            tytul,
            streszczenie,
            fm,
            tresc,
            linki,
            slowa,
            mtime,
            rozmiar,
        })
    }
}

impl Skarbiec {
    /// Wszystkie notatki (ścieżki bez `.md`), posortowane.
    pub fn pliki(&self) -> Vec<String> {
        self.pliki_ze_stanem().keys().cloned().collect()
    }

    /// `Skarbiec.mapa()`: zbiór ścieżek notatek i nazwa pliku → pierwsza ścieżka.
    pub fn mapa(&self) -> (HashSet<String>, HashMap<String, String>) {
        let pliki = self.pliki();
        let mut znane: HashMap<String, String> = HashMap::new();
        for rel in &pliki {
            let nazwa = rel.rsplit('/').next().unwrap_or(rel.as_str()).to_owned();
            znane.entry(nazwa).or_insert_with(|| rel.clone());
        }
        let zbior: HashSet<String> = pliki.into_iter().collect();
        (zbior, znane)
    }

    /// `Skarbiec.zapisz_plik(rel, text)`.
    pub fn zapisz_plik(&self, rel: &str, text: &str) -> Result<PathBuf, Blad> {
        let mut podmien = |z: &Path, na: &Path| przenosne::zamien(z, na);
        let mut spij = |czas: Duration| std::thread::sleep(czas);
        self.zapisz_plik_z(rel, text, WINDOWS, &mut podmien, &mut spij)
    }

    /// Wnętrze `zapisz_plik` z wstrzykiwaną podmianą i snem (testy bez prawdziwego czekania).
    fn zapisz_plik_z(
        &self,
        rel: &str,
        text: &str,
        windows: bool,
        podmien: &mut dyn FnMut(&Path, &Path) -> io::Result<()>,
        spij: &mut dyn FnMut(Duration),
    ) -> Result<PathBuf, Blad> {
        let p = self.plik(rel)?;
        zapisz_atomowo_z(&p, text, true, windows, podmien, spij)?;
        Ok(p)
    }

    /// `Skarbiec.dopisz_log(rodzaj, tresc)`.
    pub fn dopisz_log(&self, rodzaj: &str, tresc: &str) -> Result<(), Blad> {
        let p = self.root.join("LOG.md");
        if !p.exists() {
            przenosne::zapisz_tekst(
                &p,
                "# Dziennik skarbca\n\nTylko dopisywanie. Format: `## [data] rodzaj | co się stało`.\n",
                None,
            )?;
        }
        let mut plik = fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&p)
            .map_err(|e| Blad::systemu(e, &p))?;
        let wpis = format!("\n## [{}] {} | {}\n", dzis(), rodzaj, tresc.trim());
        plik.write_all(wpis.as_bytes()).map_err(|e| Blad::systemu(e, &p))
    }

    /// `Skarbiec.git(*args)`.
    pub fn git(&self, args: &[&str]) -> Option<Output> {
        let program = system::ktory(OsStr::new("git"), None).unwrap_or_else(|| OsStr::new("git").to_os_string());
        let mut cmd = Command::new(program);
        cmd.args([
            "-c",
            "user.name=Jarvo",
            "-c",
            "user.email=jarvo@localhost",
            "-c",
            "commit.gpgsign=false",
            "-c",
            "core.autocrlf=false",
            "-c",
            "core.longpaths=true",
            "-c",
            "gc.autoDetach=false",
            "-c",
            "maintenance.autoDetach=false",
        ]);
        cmd.arg("-C").arg(&self.root);
        cmd.args(args.iter().copied());
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            cmd.creation_flags(0x0800_0000);
        }
        cmd.output().ok()
    }

    fn gitignore_systemu(&self) -> Result<(), Blad> {
        let p = self.root.join(".gitignore");
        let stary = if p.exists() {
            przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1).unwrap_or_default()
        } else {
            String::new()
        };
        let brak: Vec<&str> = gitignore_systemu_lista()
            .into_iter()
            .filter(|w| !stary.lines().any(|l| l == *w))
            .collect();
        if brak.is_empty() {
            return Ok(());
        }
        let mut nowy = stary;
        if !nowy.is_empty() && !nowy.ends_with('\n') {
            nowy.push('\n');
        }
        nowy.push_str(&brak.join("\n"));
        nowy.push('\n');
        przenosne::zapisz_tekst(&p, &nowy, None)
    }

    /// `Skarbiec.git_init()`.
    #[allow(dead_code)]
    pub fn git_init(&self) -> Result<bool, Blad> {
        if self.root.join(".git").exists() {
            self.gitignore_systemu()?;
            return Ok(true);
        }
        let Some(r) = self.git(&["init", "-q"]) else {
            return Ok(false);
        };
        if !r.status.success() {
            return Ok(false);
        }
        let mut tresc = String::from("*.tmp");
        for w in gitignore_systemu_lista() {
            tresc.push('\n');
            tresc.push_str(w);
        }
        tresc.push('\n');
        przenosne::zapisz_tekst(&self.root.join(".gitignore"), &tresc, None)?;
        Ok(true)
    }

    /// `Skarbiec.punkt_zapisu(komunikat)`.
    pub fn punkt_zapisu(&self, komunikat: &str) -> bool {
        if !self.root.join(".git").exists() {
            return false;
        }
        let Some(r) = self.git(&["add", "-A"]) else {
            return false;
        };
        if !r.status.success() {
            return false;
        }
        if let Some(r) = self.git(&["diff", "--cached", "--quiet"])
            && r.status.success()
        {
            return true;
        }
        match self.git(&["commit", "-q", "-m", komunikat]) {
            Some(r) => r.status.success(),
            None => false,
        }
    }
}

fn gitignore_systemu_lista() -> Vec<&'static str> {
    if MACOS {
        vec![".DS_Store"]
    } else if WINDOWS {
        vec!["Thumbs.db", "desktop.ini"]
    } else {
        Vec::new()
    }
}

fn sekcja_is_empty(s: &str) -> bool {
    s.trim().is_empty()
}

/// `znacznik_blokady(stan)` z `wiedza.py`.
pub fn znacznik_blokady(stan: &Path) -> Result<Option<Value>, Blad> {
    let p = stan.join(ZNACZNIK_BLOKADY);
    let dane = match fs::read(&p) {
        Ok(d) => d,
        Err(_) => return Ok(None),
    };
    let meta = match fs::metadata(&p) {
        Ok(m) => m,
        Err(_) => return Ok(None),
    };
    let wiek = (czas_epoch() - mtime_f64(&meta)).max(0.0);
    let tekst = String::from_utf8_lossy(&dane);
    let pierwszy = tekst.split_whitespace().next().unwrap_or("");
    let pid = if !pierwszy.is_empty() && pierwszy.chars().all(|c| c.is_numeric()) {
        parsuj::<i64>(pierwszy).unwrap_or(0)
    } else {
        0
    };
    let zywy = pid_zyje(pid);
    let wiek_s = zaokraglij(wiek, 1);
    let mut m = Map::new();
    m.insert("pid".to_owned(), Value::Number(pid.into()));
    m.insert(
        "wiek_s".to_owned(),
        Value::Number(serde_json::Number::from_f64(wiek_s).unwrap_or_else(|| 0.into())),
    );
    m.insert("zywy".to_owned(), Value::Bool(zywy));
    m.insert("aktualny".to_owned(), Value::Bool(zywy && wiek < BLOKADA_STARA_S));
    Ok(Some(Value::Object(m)))
}

/// `pid_zyje(pid)` z `wiedza.py` (POSIX `kill(pid, 0)`, Windows `OpenProcess`).
pub fn pid_zyje(pid: i64) -> bool {
    if pid <= 0 {
        return false;
    }
    #[cfg(unix)]
    {
        // SAFETY: kill(pid, 0) tylko sprawdza istnienie procesu.
        let wynik = unsafe { libc::kill(pid as libc::pid_t, 0) };
        if wynik == 0 {
            return true;
        }
        matches!(io::Error::last_os_error().raw_os_error(), Some(libc::EPERM))
    }
    #[cfg(windows)]
    {
        use windows_sys::Win32::Foundation::{CloseHandle, GetLastError};
        use windows_sys::Win32::System::Threading::{
            GetExitCodeProcess, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
        };
        // SAFETY: OpenProcess z prawem zapytania; uchwyt zamykany po użyciu.
        let uchwyt = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, 0, pid as u32) };
        if uchwyt.is_null() {
            // SAFETY: GetLastError nie przyjmuje argumentów.
            return unsafe { GetLastError() } == 5;
        }
        let mut kod: u32 = 0;
        // SAFETY: wskaźnik na lokalną zmienną, uchwyt z OpenProcess.
        let ok = unsafe { GetExitCodeProcess(uchwyt, &mut kod) };
        // SAFETY: uchwyt z OpenProcess zamykany raz.
        unsafe { CloseHandle(uchwyt) };
        ok != 0 && kod == 259
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

/// Jedna blokada skarbca (`Blokada` z `wiedza.py`).
pub struct Blokada {
    stan: PathBuf,
    czekaj_s: f64,
    zamek: Option<przenosne::Blokada>,
    moj: String,
    powod: String,
}

impl fmt::Debug for Blokada {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Blokada")
            .field("stan", &self.stan)
            .field("czekaj_s", &self.czekaj_s)
            .field("moj", &self.moj)
            .field("powod", &self.powod)
            .finish()
    }
}

impl Blokada {
    pub fn nowa(stan: &Path, czekaj_s: f64) -> Self {
        Self {
            stan: stan.to_path_buf(),
            czekaj_s,
            zamek: None,
            moj: String::new(),
            powod: String::new(),
        }
    }

    pub fn powod(&self) -> String {
        self.powod.clone()
    }

    pub fn wez(&mut self) -> Result<bool, Blad> {
        if let Err(e) = fs::create_dir_all(&self.stan) {
            self.powod = format!("brak zapisu w {} ({e})", tekst_sciezki(&self.stan));
            return Ok(false);
        }
        let zamek = przenosne::Zamek::new(&self.stan.join(PLIK_ZAMKA), false);
        let koniec_poczatkowy = std::time::Instant::now() + std::time::Duration::from_secs_f64(self.czekaj_s.max(0.0));
        #[cfg(windows)]
        let mut koniec = koniec_poczatkowy;
        #[cfg(not(windows))]
        let koniec = koniec_poczatkowy;
        #[cfg(windows)]
        let mut sprawdzono_martwego = false;
        loop {
            match zamek.zajmij(&mut || Ok::<(), io::Error>(())) {
                Ok(b) => {
                    self.zamek = Some(b);
                    break;
                }
                Err(e) if przenosne::zajety(&e) => {
                    #[cfg(windows)]
                    if !sprawdzono_martwego {
                        sprawdzono_martwego = true;
                        if let Some(z) = znacznik_blokady(&self.stan)?
                            && z.get("zywy").and_then(Value::as_bool) == Some(false)
                        {
                            let dodatkowy = std::time::Instant::now() + std::time::Duration::from_secs(5);
                            if dodatkowy > koniec {
                                koniec = dodatkowy;
                            }
                        }
                    }
                    if std::time::Instant::now() >= koniec {
                        self.powod = "inna kompilacja trwa".to_owned();
                        return Ok(false);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(50));
                }
                Err(e) => {
                    self.powod = format!("brak zapisu w {} ({e})", tekst_sciezki(&self.stan));
                    return Ok(false);
                }
            }
        }
        if let Some(z) = znacznik_blokady(&self.stan)?
            && z.get("aktualny").is_some_and(prawdziwa)
        {
            self.zamek = None;
            let pid = z.get("pid").map(tekst_pythona).unwrap_or_else(|| "0".to_owned());
            self.powod = format!("skarbiec zajęty (proces {pid}, np. zasiew przy wdrożeniu)");
            return Ok(false);
        }
        let tresc = format!("{} {}\n", std::process::id(), czas_epoch() as i64);
        let p = self.stan.join(ZNACZNIK_BLOKADY);
        let mut podmien = |z: &Path, na: &Path| przenosne::zamien(z, na);
        let mut spij = |czas: Duration| std::thread::sleep(czas);
        if let Err(e) = zapisz_atomowo_z(&p, &tresc, false, WINDOWS, &mut podmien, &mut spij) {
            let _ = fs::remove_file(sciezka_tymczasowa(&p, false));
            self.zamek = None;
            self.powod = format!("nie zapiszę znacznika {} ({e})", tekst_sciezki(&p));
            return Ok(false);
        }
        self.moj = tresc;
        Ok(true)
    }

    pub fn zwolnij(&mut self) -> Result<(), Blad> {
        if !self.moj.is_empty() {
            let p = self.stan.join(ZNACZNIK_BLOKADY);
            if let Ok(tekst) = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)
                && tekst == self.moj
            {
                let _ = fs::remove_file(&p);
            }
            self.moj.clear();
        }
        if let Some(b) = self.zamek.take() {
            let _ = b.zwolnij();
        }
        Ok(())
    }
}

/// `stan_kompilacji(stan)` z `wiedza.py`.
fn stan_kompilacji(stan: &Path) -> (f64, bool) {
    let p = stan.join("wiedza-kompilacja.json");
    let dane = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1)
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
    {
        Some(Value::Object(m)) => m,
        _ => return (0.0, false),
    };
    let ostatnia = match dane.get("ostatnia") {
        Some(v) if prawdziwa(v) => float_json(v).unwrap_or(0.0),
        _ => 0.0,
    };
    let przerwana = match dane.get("raport") {
        Some(Value::Object(r)) => r.get("przerwana").is_some_and(prawdziwa),
        _ => false,
    };
    (ostatnia, przerwana)
}

fn ostatnia_noc(teraz: f64) -> f64 {
    use chrono::{Local, LocalResult, TimeZone};
    let sek = teraz.floor() as i64;
    let nanos = ((teraz - teraz.floor()) * 1_000_000_000.0)
        .round()
        .clamp(0.0, 999_999_999.0) as u32;
    let chwila = match Local.timestamp_opt(sek, nanos) {
        LocalResult::Single(c) => c,
        LocalResult::Ambiguous(c, _) => c,
        LocalResult::None => return 0.0,
    };
    let mut noc = chwila
        .date_naive()
        .and_hms_opt(KOMPILACJA_NOC.0 as u32, KOMPILACJA_NOC.1 as u32, 0)
        .unwrap_or_else(|| chwila.naive_local());
    if noc > chwila.naive_local() {
        noc -= chrono::Duration::days(1);
    }
    match Local.from_local_datetime(&noc) {
        LocalResult::Single(t) => t.timestamp() as f64,
        LocalResult::Ambiguous(a, _) => a.timestamp() as f64,
        LocalResult::None => noc.and_utc().timestamp() as f64,
    }
}

/// `pora_kompilacji(skarbiec, stan, teraz)` z `wiedza.py`.
pub fn pora_kompilacji(skarbiec: &Path, stan: &Path, teraz: f64) -> Result<bool, Blad> {
    let skrzynka = skarbiec.join("skrzynka");
    let mut czasy = Vec::new();
    if skrzynka.is_dir()
        && let Ok(wpisy) = fs::read_dir(&skrzynka)
    {
        for w in wpisy.flatten() {
            let nazwa = w.file_name().to_string_lossy().into_owned();
            if !nazwa.ends_with(".md") {
                continue;
            }
            let Ok(meta) = fs::metadata(w.path()) else {
                continue;
            };
            if meta.is_file() {
                czasy.push(mtime_f64(&meta));
            }
        }
    }
    if czasy.is_empty() {
        return Ok(false);
    }
    let (ostatnia, przerwana) = stan_kompilacji(stan);
    if ostatnia < ostatnia_noc(teraz) {
        return Ok(true);
    }
    if przerwana && teraz - ostatnia < KOMPILACJA_PO_AWARII_S {
        return Ok(false);
    }
    let najnowszy = czasy.iter().copied().fold(f64::NEG_INFINITY, f64::max);
    let najstarszy = czasy.iter().copied().fold(f64::INFINITY, f64::min);
    Ok(teraz - najnowszy >= SZKIC_SPOKOJ_S as f64 || teraz - najstarszy >= SZKIC_NAJSTARSZY_S as f64)
}
