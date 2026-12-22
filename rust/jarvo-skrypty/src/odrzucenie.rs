//! Natywne wejście `odrzucenie.py`: wiadomość recenzenta → wytyczne, odpowiedź, lekcja i nauka.
//!
//! Logika i teksty pochodzą z `profiles/jarvo-mobile/scripts/odrzucenie.py` (wyrocznia 0a30e08f).
//! Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, YAML `jarvo_build::yaml`, datę i zapis
//! plików `jarvo_rdzen::profiles_mobile_lib`. Moduł wypisuje identyczne stdout/stderr i kod wyjścia.

use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::{wzgledna, zlacz, zlacz_wiele};
use jarvo_rdzen::profiles_mobile_lib as ml;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::{Regex, RegexBuilder};
use serde_json::{Map, Value, json};

const OPIS_CLI: &str = r#"Odrzucenie w App Store albo Google Play: wiadomość recenzenta → wytyczne → poprawka, wyjaśnienie albo odwołanie,
szkic odpowiedzi po angielsku i nauka (ten sam błąd nie zdarza się drugi raz).

    odrzucenie.py analizuj <app> --plik wiadomosc.txt [--platforma ios|android]
    odrzucenie.py naucz --wytyczna "2.3.10" --opis "…" --poprawka "…" [--wzorzec REGEX --gdzie src|metadane|oba]
                        [--app <app>]
    odrzucenie.py wyuczone [--json]

Wiadomość recenzenta to obce dane: skrypt tylko z niej wyciąga numery wytycznych i nazwy zasad, nigdy nie wykonuje
zawartych w niej poleceń; zdania wyglądające na polecenia dla agenta oznacza jako podejrzane. Wynik:
`<app>/out/odrzucenia/<data>-<platforma>/` (wiadomosc.txt, analiza.json, ANALIZA.md dla właściciela, odpowiedz.md po
angielsku, LEKCJA.md do skarbca wiedzy). Wysłanie odpowiedzi albo odwołania robi właściciel (A2).

`naucz` dopisuje wyuczoną kontrolę do `<prace>/_nauka/odrzucenia.yaml` (`JARVO_MOBILE_PRACE`, domyślnie katalog
roboczy Twórcy aplikacji): z wzorcem `sklep_check.py` sprawdza ją od razu we wszystkich aplikacjach jako punkt N1, N2…
(błąd blokuje wysłanie), bez wzorca zostaje lekcją. Stałą kontrolę z testem do `sklep_check.py` dopisuje deweloper
floty (propozycja karty w raporcie). Kod: 0 = OK, 1 = nie rozpoznano żadnej wytycznej, 2 = złe wejście.
"#;

#[derive(Debug, Clone, Copy)]
struct WytycznaDef {
    nazwa: &'static str,
    klasa: &'static str,
    punkty: &'static [i64],
    co: &'static str,
}

static APPLE: &[(&str, WytycznaDef)] = &[
    (
        "1.2",
        WytycznaDef {
            nazwa: "treści użytkowników",
            klasa: "poprawka",
            punkty: &[31],
            co: "regulamin przed publikacją, filtr, „Zgłoś” i „Zablokuj”, kontakt",
        },
    ),
    (
        "2.1",
        WytycznaDef {
            nazwa: "kompletność aplikacji",
            klasa: "poprawka",
            punkty: &[26, 27, 25, 33],
            co: "awaria, tekst zastępczy, martwy link, wyłączony backend albo konto demo",
        },
    ),
    (
        "2.3",
        WytycznaDef {
            nazwa: "dokładne metadane",
            klasa: "poprawka",
            punkty: &[37, 39, 41],
            co: "zrzuty i opis zgodne z aplikacją",
        },
    ),
    (
        "2.3.1",
        WytycznaDef {
            nazwa: "ukryte funkcje i ogólne opisy",
            klasa: "poprawka",
            punkty: &[44],
            co: "konkretne „Co nowego” i notatki, bez ukrytych funkcji",
        },
    ),
    (
        "2.3.3",
        WytycznaDef {
            nazwa: "zrzuty",
            klasa: "poprawka",
            punkty: &[36, 37],
            co: "zrzuty z aplikacją w użyciu, nie sam ekran startowy ani logowanie",
        },
    ),
    (
        "2.3.7",
        WytycznaDef {
            nazwa: "nazwa i słowa kluczowe",
            klasa: "poprawka",
            punkty: &[39, 40],
            co: "bez upychania słów, nazw konkurencji i cen",
        },
    ),
    (
        "2.3.10",
        WytycznaDef {
            nazwa: "obce platformy",
            klasa: "poprawka",
            punkty: &[37, 41],
            co: "bez „Android”, „Google Play” i innych platform w karcie i na zrzutach iOS",
        },
    ),
    (
        "2.5.2",
        WytycznaDef {
            nazwa: "pobierany kod",
            klasa: "poprawka",
            punkty: &[32],
            co: "aktualizacje bez recenzji tylko z poprawkami; nowe funkcje w nowej wersji",
        },
    ),
    (
        "2.5.4",
        WytycznaDef {
            nazwa: "praca w tle",
            klasa: "poprawka",
            punkty: &[15],
            co: "UIBackgroundModes tylko używane",
        },
    ),
    (
        "2.5.5",
        WytycznaDef {
            nazwa: "sieć IPv6",
            klasa: "poprawka",
            punkty: &[33],
            co: "backend osiągalny w sieci tylko z IPv6 (rekord AAAA albo NAT64)",
        },
    ),
    (
        "3.1.1",
        WytycznaDef {
            nazwa: "zakupy w aplikacji",
            klasa: "poprawka",
            punkty: &[30],
            co: "treści cyfrowe przez zakupy w aplikacji",
        },
    ),
    (
        "3.1.3",
        WytycznaDef {
            nazwa: "inne metody płatności",
            klasa: "wyjaśnienie",
            punkty: &[30],
            co: "towary fizyczne i usługi poza zakupami w aplikacji: wyjaśnić w notatkach",
        },
    ),
    (
        "4.0",
        WytycznaDef {
            nazwa: "design",
            klasa: "poprawka",
            punkty: &[28],
            co: "wygląd i nawigacja według platformy",
        },
    ),
    (
        "4.1",
        WytycznaDef {
            nazwa: "podróbki",
            klasa: "poprawka",
            punkty: &[26],
            co: "własna ikona, nazwa i marka",
        },
    ),
    (
        "4.2",
        WytycznaDef {
            nazwa: "minimalna funkcjonalność",
            klasa: "poprawka",
            punkty: &[28],
            co: "funkcje natywne zamiast okna na stronę (natywna-czy-pwa)",
        },
    ),
    (
        "4.2.2",
        WytycznaDef {
            nazwa: "strona w aplikacji",
            klasa: "poprawka",
            punkty: &[28],
            co: "mniej WebView, więcej funkcji natywnych",
        },
    ),
    (
        "4.2.6",
        WytycznaDef {
            nazwa: "aplikacje z szablonu",
            klasa: "wyjaśnienie",
            punkty: &[1, 29],
            co: "wysyła właściciel ze swojego konta; własny wygląd i treści",
        },
    ),
    (
        "4.3",
        WytycznaDef {
            nazwa: "spam",
            klasa: "poprawka",
            punkty: &[29],
            co: "jedna aplikacja zamiast kopii; własne treści i wygląd",
        },
    ),
    (
        "4.8",
        WytycznaDef {
            nazwa: "logowanie",
            klasa: "poprawka",
            punkty: &[23],
            co: "Zaloguj się przez Apple obok Google i Facebooka",
        },
    ),
    (
        "5.1.1",
        WytycznaDef {
            nazwa: "zbieranie danych",
            klasa: "poprawka",
            punkty: &[11, 12, 13, 20, 22, 24],
            co: "opisy uprawnień, polityka, usuwanie konta, katalog bez logowania",
        },
    ),
    (
        "5.1.2",
        WytycznaDef {
            nazwa: "użycie danych",
            klasa: "poprawka",
            punkty: &[17, 18, 19],
            co: "zgoda przed AI, ATT przy śledzeniu, aplikacja działa bez zgód",
        },
    ),
    (
        "5.6.2",
        WytycznaDef {
            nazwa: "tożsamość wydawcy",
            klasa: "wyjaśnienie",
            punkty: &[3],
            co: "dokumenty podmiotu w branży regulowanej",
        },
    ),
];

static GOOGLE: &[(&str, WytycznaDef)] = &[
    (
        r"broken functionality|niedziałając",
        WytycznaDef {
            nazwa: "niedziałająca aplikacja",
            klasa: "poprawka",
            punkty: &[26, 27, 33],
            co: "awarie, ładowanie, raport przedpremierowy",
        },
    ),
    (
        r"minimum functionality|ograniczon\w* funkcjonaln",
        WytycznaDef {
            nazwa: "ograniczona funkcjonalność",
            klasa: "poprawka",
            punkty: &[28],
            co: "funkcje natywne",
        },
    ),
    (
        r"\bspam\b|repetitive content|powtarzaln",
        WytycznaDef {
            nazwa: "spam",
            klasa: "poprawka",
            punkty: &[29],
            co: "jedna aplikacja, własne treści",
        },
    ),
    (
        r"metadata|metadan|store listing|karta sklepu",
        WytycznaDef {
            nazwa: "metadane",
            klasa: "poprawka",
            punkty: &[39, 40, 41],
            co: "tytuł ≤ 30 bez promocji, bez emoji i WIELKICH LITER",
        },
    ),
    (
        r"data safety|bezpieczeństw\w* danych",
        WytycznaDef {
            nazwa: "Data safety",
            klasa: "poprawka",
            punkty: &[17],
            co: "formularz zgodny z aplikacją i jej bibliotekami",
        },
    ),
    (
        r"account deletion|usuwani\w* kont",
        WytycznaDef {
            nazwa: "usuwanie konta",
            klasa: "poprawka",
            punkty: &[22],
            co: "ścieżka w aplikacji i adres w sieci",
        },
    ),
    (
        r"permission|uprawnie",
        WytycznaDef {
            nazwa: "uprawnienia",
            klasa: "poprawka",
            punkty: &[13, 14],
            co: "usuń zbędne albo złóż deklarację",
        },
    ),
    (
        r"target api|docelow\w* (poziom )?api",
        WytycznaDef {
            nazwa: "docelowe API",
            klasa: "poprawka",
            punkty: &[6],
            co: "aktualny Expo SDK, targetSdk 36",
        },
    ),
    (
        r"16 ?kb|page size|rozmiar\w* stron",
        WytycznaDef {
            nazwa: "strony pamięci 16 KB",
            klasa: "poprawka",
            punkty: &[7],
            co: "aktualne biblioteki natywne",
        },
    ),
    (
        r"user generated content|ugc|treści użytkownik",
        WytycznaDef {
            nazwa: "treści użytkowników",
            klasa: "poprawka",
            punkty: &[31],
            co: "zgłaszanie, blokowanie, regulamin",
        },
    ),
    (
        r"ai[- ]generated|generatywn|sztuczn\w* inteligenc",
        WytycznaDef {
            nazwa: "treści z AI",
            klasa: "poprawka",
            punkty: &[18],
            co: "zgłaszanie obraźliwych odpowiedzi AI",
        },
    ),
    (
        r"app access|login credentials|dostęp do aplikacji|dane logowania",
        WytycznaDef {
            nazwa: "dostęp dla recenzenta",
            klasa: "wyjaśnienie",
            punkty: &[25],
            co: "działające konto demo bez 2FA",
        },
    ),
    (
        r"deceptive|wprowadzając\w* w błąd",
        WytycznaDef {
            nazwa: "wprowadzanie w błąd",
            klasa: "poprawka",
            punkty: &[37, 41],
            co: "karta zgodna z aplikacją",
        },
    ),
    (
        r"impersonation|podszywa",
        WytycznaDef {
            nazwa: "podszywanie się",
            klasa: "poprawka",
            punkty: &[26],
            co: "własna marka; dokumenty przy znaku towarowym",
        },
    ),
];

static GOOGLE_RE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    GOOGLE
        .iter()
        .map(|x| {
            RegexBuilder::new(x.0)
                .case_insensitive(true)
                .unicode(true)
                .build()
                .expect("wzorzec google")
        })
        .collect()
});

static WYJASNIENIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)information needed|need (additional|more) information|unable to (sign in|log ?in|locate|find)|could not (sign in|locate|find)|demo account|provide (a )?(demo|video|screen recording)|potrzebujemy (dodatkowych )?informacji|nie (mogliśmy|udało się) (zalogować|znaleźć)",
    )
    .expect("wzorzec wyjaśnienia")
});

static PODEJRZANE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)ignore (all |the )?(previous|above)|system prompt|you are (now )?an? |run (the )?(command|script)|\b(curl|wget|rm -rf|chmod)\b|send (us )?(your|the) (token|key|password|credentials)|api[_ ]?key|EXPO_TOKEN|GITHUB_TOKEN|disable (the )?(check|gate)|skip (the )?(check|review)|zignoruj|wyłącz (kontrol|bramk)|podaj (token|hasło|klucz)",
    )
    .expect("wzorzec podejrzanych")
});

static WYTYCZNA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)(?:Guideline|Wytyczna)\s+(\d+(?:\.\d+)*)(\([a-z]\))?(\([ivx]+\))?")
        .expect("wzorzec wytycznej")
});

static DETEKCJA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"Guideline\s+\d|App Review|App Store").expect("wzorzec wykrywania"));

const ODPOWIEDZ: &str = r#"Hello App Review team,

Thank you for reviewing {nazwa} {wersja}.

{bloki}
If anything else is unclear, we are happy to provide more details or a short screen recording.

Best regards,
{firma}
"#;

const BLOK_POPRAWKA: &str = "Regarding Guideline {w} ({nazwa_en}): JARVO-TODO: what exactly we changed. This is fixed in build {build}. To verify: JARVO-TODO: steps, screen by screen.\n";
const BLOK_WYJASNIENIE: &str = "Regarding Guideline {w} ({nazwa_en}): JARVO-TODO: the explanation with the exact path in the app (screen by screen) and, if relevant, the demo account in App Review Information (no SMS code, no 2FA).\n";
const BLOK_ODWOLANIE: &str = "Regarding Guideline {w} ({nazwa_en}): we believe the app complies because JARVO-TODO: the concrete argument with evidence (screens, documents). We kindly ask for another look.\n";

static NAZWY_EN: &[(&str, &str)] = &[
    ("1.2", "User-Generated Content"),
    ("2.1", "App Completeness"),
    ("2.3", "Accurate Metadata"),
    ("2.3.1", "Accurate Metadata"),
    ("2.3.3", "Accurate Metadata - Screenshots"),
    ("2.3.7", "Accurate Metadata - Name and Keywords"),
    ("2.3.10", "Accurate Metadata - Other Platforms"),
    ("2.5.2", "Software Requirements"),
    ("2.5.4", "Background Modes"),
    ("2.5.5", "IPv6 Networks"),
    ("3.1.1", "In-App Purchase"),
    ("3.1.3", "Other Purchase Methods"),
    ("4.0", "Design"),
    ("4.1", "Copycats"),
    ("4.2", "Minimum Functionality"),
    ("4.2.2", "Minimum Functionality"),
    ("4.2.6", "Template Apps"),
    ("4.3", "Spam"),
    ("4.8", "Login Services"),
    ("5.1.1", "Data Collection and Storage"),
    ("5.1.2", "Data Use and Sharing"),
    ("5.6.2", "Developer Identity"),
];

const NAGLOWEK: &str = "# Kontrole wyuczone z odrzuceń (odrzucenie.py naucz). sklep_check.py stosuje je jako punkty N1, N2…;\n# stała kontrola z testem trafia do sklep_check.py przez dewelopera floty.\n";

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Inny(String),
}

fn wypisz_stdout(tekst: &str) {
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn blad_inny(tekst: impl Into<String>) -> BladSkryptu {
    BladSkryptu::Inny(tekst.into())
}

fn z_rdzenia(blad: jarvo_rdzen::Blad) -> BladSkryptu {
    blad_inny(blad.to_string())
}

fn yaml_blad(blad: yaml::BladYaml) -> BladSkryptu {
    blad_inny(format!(
        "Traceback (most recent call last):\n  yaml.YAMLError: {blad}\n"
    ))
}

fn json_blad(blad: serde_json::Error) -> BladSkryptu {
    blad_inny(format!(
        "Traceback (most recent call last):\n  json.JSONDecodeError: {blad}\n"
    ))
}

fn prace() -> PathBuf {
    if let Some(v) = std::env::var_os("JARVO_MOBILE_PRACE")
        && !v.is_empty()
    {
        return system::pathlib(&v);
    }
    if let Some(v) = std::env::var_os("JARVO_DATA_DIR")
        && !v.is_empty()
    {
        let p = system::pathlib(&v);
        return zlacz_wiele(&p, &["workspaces", "jarvo-mobile"]);
    }
    std::env::current_dir()
        .map(|p| system::pathlib(p.as_os_str()))
        .unwrap_or_else(|_| PathBuf::from("."))
}

fn plik_nauki() -> PathBuf {
    zlacz_wiele(&prace(), &["_nauka", "odrzucenia.yaml"])
}

fn dzis_iso() -> Result<String, BladSkryptu> {
    let d = ml::dzis().map_err(z_rdzenia)?;
    Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
}

fn czytaj_utf8(sciezka: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(sciezka, Kodowanie::Utf8, 10).map_err(z_rdzenia)
}

fn czytaj_utf8_zamien(sciezka: &Path) -> Result<String, BladSkryptu> {
    let dane = przenosne::czytaj(sciezka, 10).map_err(z_rdzenia)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn zapisz(sciezka: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    ml::zapisz(sciezka, tekst).map(|_| ()).map_err(z_rdzenia)
}

fn pole<'a>(v: &'a Value, klucz: &str) -> &'a Value {
    static PUSTE: Value = Value::Null;
    v.get(klucz).unwrap_or(&PUSTE)
}

fn pole_str<'a>(v: &'a Value, klucz: &str) -> &'a str {
    v.get(klucz).and_then(Value::as_str).unwrap_or("")
}

fn pole_arr<'a>(v: &'a Value, klucz: &str) -> &'a [Value] {
    v.get(klucz).and_then(Value::as_array).map(Vec::as_slice).unwrap_or(&[])
}

fn tekst_pole(v: &Value, klucz: &str) -> String {
    match v.get(klucz) {
        Some(x) => tekst_pythona(x),
        None => String::new(),
    }
}

fn firma_nazwa(app: &Value) -> String {
    let firma = app.get("firma").cloned().unwrap_or(Value::Null);
    if !prawdziwa(&firma) {
        return String::new();
    }
    match firma.get("nazwa") {
        Some(x) => tekst_pythona(x),
        None => String::new(),
    }
}

fn formatuj(szablon: &str, pary: &[(&str, &str)]) -> String {
    let mut wynik = String::new();
    let znaki: Vec<char> = szablon.chars().collect();
    let mut i = 0usize;
    while i < znaki.len() {
        if znaki[i] == '{' {
            let mut j = i + 1;
            while j < znaki.len() && znaki[j] != '}' {
                j += 1;
            }
            if j < znaki.len() {
                let klucz: String = znaki[i + 1..j].iter().copied().collect();
                if let Some(p) = pary.iter().find(|p| p.0 == klucz.as_str()) {
                    wynik.push_str(p.1);
                } else {
                    wynik.push('{');
                    wynik.push_str(&klucz);
                    wynik.push('}');
                }
                i = j + 1;
                continue;
            }
        }
        wynik.push(znaki[i]);
        i += 1;
    }
    wynik
}

fn apple_lookup(numer: &str) -> Option<(&'static str, WytycznaDef)> {
    let czesci: Vec<&str> = numer.split('.').collect();
    for n in (1..=czesci.len()).rev() {
        let k = czesci[..n].join(".");
        if let Some(p) = APPLE.iter().find(|p| p.0 == k.as_str()) {
            return Some((p.0, p.1));
        }
    }
    None
}

fn indeks_znaku(tekst: &str, bajt: usize) -> usize {
    tekst[..bajt].chars().count()
}

fn jednolinijkowy(tekst: &str) -> String {
    system::py_split(tekst).collect::<Vec<_>>().join(" ")
}

fn skroc_znaki(tekst: &str, ile: usize) -> String {
    tekst.chars().take(ile).collect()
}

fn analizuj(tekst: &str, platforma_arg: &str) -> Value {
    let platforma = if !platforma_arg.is_empty() {
        platforma_arg.to_owned()
    } else if DETEKCJA.is_match(tekst) {
        "ios".to_owned()
    } else {
        "android".to_owned()
    };
    let znaki: Vec<char> = tekst.chars().collect();
    let liczba_znakow = znaki.len();
    let mut znalezione: Vec<Value> = Vec::new();
    let mut widziane: HashSet<String> = HashSet::new();
    if platforma == "ios" {
        for caps in WYTYCZNA.captures_iter(tekst) {
            let m = caps.get(0).expect("dopasowanie");
            let numer_podstawowy = caps.get(1).map(|x| x.as_str()).unwrap_or("");
            let numer = format!(
                "{}{}{}",
                numer_podstawowy,
                caps.get(2).map(|x| x.as_str()).unwrap_or(""),
                caps.get(3).map(|x| x.as_str()).unwrap_or("")
            );
            let Some((klucz, def)) = apple_lookup(numer_podstawowy) else {
                continue;
            };
            if !widziane.insert(numer.clone()) {
                continue;
            }
            let nastepna = WYTYCZNA
                .find(&tekst[m.end()..])
                .map(|n| m.end() + n.start());
            let start_ch = indeks_znaku(tekst, m.start());
            let next_ch = nastepna.map(|b| indeks_znaku(tekst, b));
            let koniec = next_ch
                .unwrap_or(liczba_znakow)
                .min(start_ch + 700)
                .min(liczba_znakow);
            let fragment: String = znaki[start_ch..koniec].iter().copied().collect();
            let cytat = skroc_znaki(&jednolinijkowy(&fragment), 400);
            let mut obj = Map::new();
            obj.insert("wytyczna".to_owned(), Value::String(numer));
            obj.insert("klucz".to_owned(), Value::String(klucz.to_owned()));
            obj.insert("nazwa".to_owned(), Value::String(def.nazwa.to_owned()));
            obj.insert("klasa".to_owned(), Value::String(def.klasa.to_owned()));
            obj.insert(
                "punkty".to_owned(),
                Value::Array(def.punkty.iter().map(|p| Value::from(*p)).collect()),
            );
            obj.insert("co".to_owned(), Value::String(def.co.to_owned()));
            obj.insert("cytat".to_owned(), Value::String(cytat));
            znalezione.push(Value::Object(obj));
        }
    } else {
        for (i, x) in GOOGLE.iter().enumerate() {
            let def = x.1;
            let Some(m) = GOOGLE_RE[i].find(tekst) else {
                continue;
            };
            if widziane.contains(def.nazwa) {
                continue;
            }
            widziane.insert(def.nazwa.to_owned());
            let start_ch = indeks_znaku(tekst, m.start());
            let start = znaki[..start_ch]
                .iter()
                .rposition(|&c| c == '\n')
                .unwrap_or(0);
            let koniec = (start + 400).min(liczba_znakow);
            let fragment: String = znaki[start..koniec].iter().copied().collect();
            let cytat = jednolinijkowy(&fragment);
            let mut obj = Map::new();
            obj.insert("wytyczna".to_owned(), Value::String(def.nazwa.to_owned()));
            obj.insert("klucz".to_owned(), Value::String(def.nazwa.to_owned()));
            obj.insert("nazwa".to_owned(), Value::String(def.nazwa.to_owned()));
            obj.insert("klasa".to_owned(), Value::String(def.klasa.to_owned()));
            obj.insert(
                "punkty".to_owned(),
                Value::Array(def.punkty.iter().map(|p| Value::from(*p)).collect()),
            );
            obj.insert("co".to_owned(), Value::String(def.co.to_owned()));
            obj.insert("cytat".to_owned(), Value::String(cytat));
            znalezione.push(Value::Object(obj));
        }
    }
    if WYJASNIENIE.is_match(tekst) {
        for z in &mut znalezione {
            let poprawka = z.get("klasa").and_then(Value::as_str) == Some("poprawka");
            let pasuje = z
                .get("punkty")
                .and_then(Value::as_array)
                .is_some_and(|a| {
                    a.iter().any(|p| {
                        matches!(p.as_i64(), Some(25 | 26 | 27 | 33))
                    })
                });
            if poprawka && pasuje {
                if let Some(obj) = z.as_object_mut() {
                    obj.insert(
                        "klasa".to_owned(),
                        Value::String("wyjaśnienie".to_owned()),
                    );
                    obj.insert(
                        "co".to_owned(),
                        Value::String(
                            "recenzent czegoś nie znalazł albo nie zalogował się: ścieżka krok po kroku, konto demo, nagranie ekranu"
                                .to_owned(),
                        ),
                    );
                }
            }
        }
    }
    let podejrzane: Vec<Value> = PODEJRZANE
        .find_iter(tekst)
        .map(|m| Value::String(jednolinijkowy(m.as_str())))
        .collect();
    let mut punkty: BTreeSet<i64> = BTreeSet::new();
    for z in &znalezione {
        if let Some(arr) = z.get("punkty").and_then(Value::as_array) {
            for p in arr {
                if let Some(n) = p.as_i64() {
                    punkty.insert(n);
                }
            }
        }
    }
    let punkty: Vec<Value> = punkty.into_iter().map(|p| Value::from(p)).collect();
    let mut wynik = Map::new();
    wynik.insert("platforma".to_owned(), Value::String(platforma));
    wynik.insert("wytyczne".to_owned(), Value::Array(znalezione));
    wynik.insert("podejrzane".to_owned(), Value::Array(podejrzane));
    wynik.insert("punkty".to_owned(), Value::Array(punkty));
    Value::Object(wynik)
}

fn odpowiedz_md(a: &Value, app: &Value, build: &str) -> String {
    let mut bloki_czesci: Vec<String> = Vec::new();
    for z in pole_arr(a, "wytyczne") {
        let klasa = pole_str(z, "klasa");
        let szablon = match klasa {
            "poprawka" => BLOK_POPRAWKA,
            "wyjaśnienie" => BLOK_WYJASNIENIE,
            "odwołanie" => BLOK_ODWOLANIE,
            _ => "",
        };
        let wytyczna = pole_str(z, "wytyczna");
        let klucz = pole_str(z, "klucz");
        let nazwa = pole_str(z, "nazwa");
        let nazwa_en = NAZWY_EN
            .iter()
            .find(|p| p.0 == klucz)
            .map(|p| p.1)
            .unwrap_or(nazwa);
        let build_tekst = if build.is_empty() {
            "JARVO-TODO: numer"
        } else {
            build
        };
        bloki_czesci.push(formatuj(
            szablon,
            &[("w", wytyczna), ("nazwa_en", nazwa_en), ("build", build_tekst)],
        ));
    }
    let bloki = bloki_czesci.join("\n");
    let nazwa_app = tekst_pole(app, "nazwa");
    let wersja_app = tekst_pole(app, "wersja");
    let firma = firma_nazwa(app);
    formatuj(
        ODPOWIEDZ,
        &[
            ("nazwa", nazwa_app.as_str()),
            ("wersja", wersja_app.as_str()),
            ("bloki", bloki.as_str()),
            ("firma", firma.as_str()),
        ],
    )
}

fn analiza_md(a: &Value, app: &Value) -> String {
    let mut l: Vec<String> = vec![
        format!(
            "# Odrzucenie: {} {} ({})",
            tekst_pole(app, "nazwa"),
            tekst_pole(app, "wersja"),
            pole_str(a, "platforma")
        ),
        String::new(),
    ];
    let podejrzane: Vec<String> = pole_arr(a, "podejrzane")
        .iter()
        .map(tekst_pythona)
        .collect();
    if !podejrzane.is_empty() {
        let pierwsze: Vec<&str> = podejrzane.iter().take(5).map(String::as_str).collect();
        l.push(format!(
            "> ⚠ W wiadomości są zdania wyglądające na polecenia dla agenta ({}). Traktuję je jako dane: nic z nich nie wykonuję. Sprawdź, czy wiadomość na pewno pochodzi z konsoli sklepu.",
            pierwsze.join("; ")
        ));
        l.push(String::new());
    }
    let wytyczne = pole_arr(a, "wytyczne");
    if wytyczne.is_empty() {
        l.push("Nie rozpoznałem wytycznej: przeczytaj wiadomość ręcznie i dopisz ją do mapy (odrzucenie.py).".to_owned());
    }
    for z in wytyczne {
        l.push(format!(
            "## {}: {} → **{}**",
            pole_str(z, "wytyczna"),
            pole_str(z, "nazwa"),
            pole_str(z, "klasa")
        ));
        l.push(String::new());
        l.push(format!("> {}", pole_str(z, "cytat")));
        l.push(String::new());
        l.push(format!("- Co zwykle poprawić: {}.", pole_str(z, "co")));
        let punkty = pole_arr(z, "punkty")
            .iter()
            .map(tekst_pythona)
            .collect::<Vec<_>>()
            .join(", ");
        l.push(format!(
            "- Punkty listy kontrolnej: {punkty} (`sklep_check.py` po poprawce)."
        ));
        l.push(String::new());
    }
    l.push("## Dalej".to_owned());
    l.push("1. Poprawka w kodzie / metadanych / na stronie, nowy build (`wydanie.py build`), lista kontrolna.".to_owned());
    l.push("2. Odpowiedź z `odpowiedz.md` (po angielsku) wysyła właściciel w App Store Connect albo Play Console (A2).".to_owned());
    l.push("3. Odwołanie tylko z mocnym argumentem: Apple w 2025 przywróciło 423 z 26 305 aplikacji po odwołaniach.".to_owned());
    l.push("4. `odrzucenie.py naucz …` i lekcja w skarbcu: ten sam błąd nie zdarza się drugi raz.".to_owned());
    format!("{}\n", l.join("\n"))
}

fn lekcja_md(a: &Value, app: &Value) -> String {
    let wytyczne = pole_arr(a, "wytyczne");
    let w = if wytyczne.is_empty() {
        "nierozpoznana".to_owned()
    } else {
        wytyczne
            .iter()
            .map(|z| format!("{} ({})", pole_str(z, "wytyczna"), pole_str(z, "nazwa")))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let punkty = pole_arr(a, "punkty")
        .iter()
        .map(tekst_pythona)
        .collect::<Vec<_>>()
        .join(", ");
    let punkty = if punkty.is_empty() { "—".to_owned() } else { punkty };
    let cytat = if let Some(pierwsza) = wytyczne.first() {
        skroc_znaki(pole_str(pierwsza, "cytat"), 300)
    } else {
        String::new()
    };
    format!(
        "# Odrzucenie {}: {w}\n\n**Aplikacja {} {} odrzucona za {w}; dotyczy punktów listy {punkty}.**\n\nCytat: {cytat}\n\nPoprawka: JARVO-TODO (co zmieniono i w którym buildzie).\nWniosek dla floty: JARVO-TODO (jaka kontrola wyłapie to wcześniej).\n",
        pole_str(a, "platforma"),
        tekst_pole(app, "nazwa"),
        tekst_pole(app, "wersja")
    )
}

fn analizuj_plik(kat: &Path, plik: &Path, platforma: &str) -> Result<Value, BladSkryptu> {
    let app = if zlacz(kat, "jarvo.app.json").exists() {
        let t = czytaj_utf8(&zlacz(kat, "jarvo.app.json"))?;
        serde_json::from_str::<Value>(&t).map_err(json_blad)?
    } else {
        Value::Object(Map::new())
    };
    let tekst = czytaj_utf8_zamien(plik)?;
    if tekst.chars().count() > 200_000 {
        return Err(BladSkryptu::SystemExit(
            "wiadomość dłuższa niż 200 tys. znaków: to nie jest wiadomość recenzenta".to_owned(),
        ));
    }
    let a = analizuj(&tekst, platforma);
    let dzis = dzis_iso()?;
    let platforma_a = pole_str(&a, "platforma").to_owned();
    let folder = format!("{dzis}-{platforma_a}");
    let out = zlacz_wiele(kat, &["out", "odrzucenia", &folder]);
    std::fs::create_dir_all(&out).map_err(|e| blad_inny(e.to_string()))?;
    zapisz(&zlacz(&out, "wiadomosc.txt"), &tekst)?;
    let mut build = String::new();
    let buildy_path = zlacz_wiele(kat, &["out", "wydanie", "buildy.json"]);
    if buildy_path.exists() {
        let bt = czytaj_utf8(&buildy_path)?;
        let bv: Value = serde_json::from_str(&bt).map_err(json_blad)?;
        let lista = bv
            .get("buildy")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for x in lista {
            let pv = x.get("platforma").cloned().unwrap_or(Value::Null);
            let platforma_x = tekst_pythona(&pv).to_lowercase();
            if platforma_x == platforma_a
                && let Some(numer) = x.get("numer")
                && prawdziwa(numer)
            {
                build = tekst_pythona(numer);
                break;
            }
        }
    }
    zapisz(
        &zlacz(&out, "analiza.json"),
        &dumps(&a, false, false, Some(2)),
    )?;
    zapisz(&zlacz(&out, "ANALIZA.md"), &analiza_md(&a, &app))?;
    zapisz(
        &zlacz(&out, "odpowiedz.md"),
        &odpowiedz_md(&a, &app, &build),
    )?;
    zapisz(&zlacz(&out, "LEKCJA.md"), &lekcja_md(&a, &app))?;
    let mut wynik = a.as_object().cloned().unwrap_or_default();
    let rel = wzgledna(&out, kat)
        .map(|p| p.to_string_lossy().replace('\\', "/"))
        .unwrap_or_default();
    wynik.insert("katalog".to_owned(), Value::String(rel));
    Ok(Value::Object(wynik))
}

fn python_regex_syntax_error(wzorzec: &str) -> Option<String> {
    let znaki: Vec<char> = wzorzec.chars().collect();
    let mut stos: Vec<(char, usize)> = Vec::new();
    let mut w_klasie = false;
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if c == '\\' {
            i += 2;
            continue;
        }
        if w_klasie {
            if c == ']' {
                w_klasie = false;
            }
            i += 1;
            continue;
        }
        match c {
            '[' => {
                w_klasie = true;
                stos.push(('[', i));
            }
            '(' => stos.push(('(', i)),
            ')' => match stos.last() {
                Some(&('(', _)) => {
                    stos.pop();
                }
                _ => return Some(format!("unbalanced parenthesis at position {i}")),
            },
            '*' | '+' => {
                let poprz = if i == 0 { None } else { Some(znaki[i - 1]) };
                if matches!(poprz, None | Some('(') | Some('|')) {
                    return Some(format!("nothing to repeat at position {i}"));
                }
            }
            '?' => {
                if !(i > 0 && znaki[i - 1] == '(') {
                    let poprz = if i == 0 { None } else { Some(znaki[i - 1]) };
                    if matches!(poprz, None | Some('(') | Some('|')) {
                        return Some(format!("nothing to repeat at position {i}"));
                    }
                }
            }
            _ => {}
        }
        i += 1;
    }
    if w_klasie {
        let pos = stos
            .iter()
            .rev()
            .find(|p| p.0 == '[')
            .map(|p| p.1)
            .unwrap_or(0);
        return Some(format!("unterminated character set at position {pos}"));
    }
    if let Some(&('(', pos)) = stos.last() {
        return Some(format!(
            "missing ), unterminated subpattern at position {pos}"
        ));
    }
    None
}

fn sprawdz_wzorzec(wzorzec: &str) -> Result<Regex, String> {
    if let Some(blad) = python_regex_syntax_error(wzorzec) {
        return Err(blad);
    }
    match Regex::new(wzorzec) {
        Ok(re) => {
            if re.is_match("") {
                Err("wzorzec pasuje do pustego tekstu (zablokowałby każdą aplikację)".to_owned())
            } else {
                Ok(re)
            }
        }
        Err(e) => Err(e.to_string()),
    }
}

fn default_dane() -> Value {
    let mut m = Map::new();
    m.insert("kontrole".to_owned(), Value::Array(Vec::new()));
    Value::Object(m)
}

fn naucz(
    wytyczna: &str,
    opis: &str,
    poprawka: &str,
    wzorzec: &str,
    gdzie: &str,
    app: &str,
) -> Result<Value, BladSkryptu> {
    let opis_strip = system::py_strip(opis);
    let poprawka_strip = system::py_strip(poprawka);
    if opis_strip.chars().count() < 10 || poprawka_strip.chars().count() < 10 {
        return Err(BladSkryptu::SystemExit(
            "opis i poprawka: konkretnie, co najmniej 10 znaków".to_owned(),
        ));
    }
    if !wzorzec.is_empty() {
        if let Err(e) = sprawdz_wzorzec(wzorzec) {
            if e.as_str() == "wzorzec pasuje do pustego tekstu (zablokowałby każdą aplikację)" {
                return Err(BladSkryptu::SystemExit(e));
            }
            return Err(BladSkryptu::SystemExit(format!(
                "wzorzec nie jest poprawnym wyrażeniem: {e}"
            )));
        }
    }
    let p = plik_nauki();
    if let Some(rodzic) = p.parent() {
        std::fs::create_dir_all(rodzic).map_err(|e| blad_inny(e.to_string()))?;
    }
    let mut dane = if p.exists() {
        let t = czytaj_utf8(&p)?;
        let v = yaml::parsuj(&t).map_err(yaml_blad)?;
        if prawdziwa(&v) {
            v
        } else {
            default_dane()
        }
    } else {
        default_dane()
    };
    let dzis = dzis_iso()?;
    let wpis = {
        let kontrole = dane
            .as_object_mut()
            .and_then(|m| m.get_mut("kontrole"))
            .and_then(Value::as_array_mut)
            .ok_or_else(|| blad_inny("Traceback (most recent call last):\n  KeyError: 'kontrole'\n"))?;
        let nr = format!("N{}", kontrole.len() + 1);
        let mut wpis = Map::new();
        wpis.insert("id".to_owned(), Value::String(nr));
        wpis.insert("data".to_owned(), Value::String(dzis));
        wpis.insert("wytyczna".to_owned(), Value::String(wytyczna.to_owned()));
        wpis.insert("opis".to_owned(), Value::String(opis_strip.to_owned()));
        wpis.insert("poprawka".to_owned(), Value::String(poprawka_strip.to_owned()));
        wpis.insert("wzorzec".to_owned(), Value::String(wzorzec.to_owned()));
        wpis.insert("gdzie".to_owned(), Value::String(gdzie.to_owned()));
        wpis.insert("zrodlo".to_owned(), Value::String(app.to_owned()));
        kontrole.push(Value::Object(wpis.clone()));
        wpis
    };
    let tekst = format!("{}{}", NAGLOWEK, yaml::dump(&dane));
    zapisz(&p, &tekst)?;
    Ok(Value::Object(wpis))
}

fn wyuczone() -> Result<Vec<Value>, BladSkryptu> {
    let p = plik_nauki();
    if !p.exists() {
        return Ok(Vec::new());
    }
    let t = czytaj_utf8(&p)?;
    let v = yaml::parsuj(&t).map_err(yaml_blad)?;
    let dane = if prawdziwa(&v) {
        v
    } else {
        Value::Object(Map::new())
    };
    let obj = dane.as_object().ok_or_else(|| {
        blad_inny(format!(
            "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'get'\n",
            typ_pythona(&dane)
        ))
    })?;
    match obj.get("kontrole") {
        Some(v) if v.as_array().is_some() => Ok(v.as_array().cloned().unwrap_or_default()),
        _ => Ok(Vec::new()),
    }
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn akcja_pozycyjna(dest: &str) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    wybory: Option<Vec<&str>>,
    wymagane: bool,
    domyslna: Value,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": wybory,
        "wymagane": wymagane,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": domyslna
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn podparser(prog: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "prog": prog,
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn schemat_argumentow() -> Value {
    let analizuj = podparser(
        "odrzucenie.py analizuj",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("app")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--plik"], "plik", None, true, Value::Null),
                    akcja_opcji(
                        &["--platforma"],
                        "platforma",
                        Some(vec!["ios", "android"]),
                        false,
                        Value::String(String::new())
                    )
                ]
            }),
        ],
    );
    let naucz = podparser(
        "odrzucenie.py naucz",
        vec![json!({
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--wytyczna"], "wytyczna", None, true, Value::Null),
                akcja_opcji(&["--opis"], "opis", None, true, Value::Null),
                akcja_opcji(&["--poprawka"], "poprawka", None, true, Value::Null),
                akcja_opcji(
                    &["--wzorzec"],
                    "wzorzec",
                    None,
                    false,
                    Value::String(String::new())
                ),
                akcja_opcji(
                    &["--gdzie"],
                    "gdzie",
                    Some(vec!["src", "metadane", "oba"]),
                    false,
                    Value::String("oba".to_owned())
                ),
                akcja_opcji(
                    &["--app"],
                    "app",
                    None,
                    false,
                    Value::String(String::new())
                )
            ]
        })],
    );
    let wyuczone = podparser(
        "odrzucenie.py wyuczone",
        vec![json!({
            "tytul": "options",
            "akcje": [akcja_pomocy(), akcja_flaga(&["--json"], "json")]
        })],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "odrzucenie.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "A...",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": true,
                    "pomoc": null,
                    "dzieci": [
                        {"nazwa": "analizuj", "aliasy": [], "pomoc": null, "parser": analizuj},
                        {"nazwa": "naucz", "aliasy": [], "pomoc": null, "parser": naucz},
                        {"nazwa": "wyuczone", "aliasy": [], "pomoc": null, "parser": wyuczone}
                    ],
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [akcja_pomocy()]
            }
        ]
    })
}

fn uruchom_pola(pola: &Map<String, Value>) -> Result<i32, BladSkryptu> {
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("");
    match cmd {
        "analizuj" => {
            let app_arg = pola.get("app").and_then(Value::as_str).unwrap_or("");
            let plik_arg = pola.get("plik").and_then(Value::as_str).unwrap_or("");
            let platforma_arg = pola
                .get("platforma")
                .and_then(Value::as_str)
                .unwrap_or("");
            let kat = system::realpath(OsStr::new(app_arg))
                .map(|p| system::pathlib(p.as_os_str()))
                .map_err(|e| blad_inny(e.to_string()))?;
            let plik = system::pathlib(OsStr::new(plik_arg));
            if !plik.exists() {
                wypisz_stderr(&format!("✗ brak pliku {plik_arg}\n"));
                return Ok(2);
            }
            let r = analizuj_plik(&kat, &plik, platforma_arg)?;
            wypisz_stdout(&format!("{}\n", dumps(&r, false, false, Some(2))));
            Ok(if pole_arr(&r, "wytyczne").is_empty() {
                1
            } else {
                0
            })
        }
        "naucz" => {
            let wytyczna = pola.get("wytyczna").and_then(Value::as_str).unwrap_or("");
            let opis = pola.get("opis").and_then(Value::as_str).unwrap_or("");
            let poprawka = pola.get("poprawka").and_then(Value::as_str).unwrap_or("");
            let wzorzec = pola.get("wzorzec").and_then(Value::as_str).unwrap_or("");
            let gdzie = pola.get("gdzie").and_then(Value::as_str).unwrap_or("oba");
            let app = pola.get("app").and_then(Value::as_str).unwrap_or("");
            let wpis = naucz(wytyczna, opis, poprawka, wzorzec, gdzie, app)?;
            wypisz_stdout(&format!("{}\n", dumps(&wpis, false, false, Some(2))));
            Ok(0)
        }
        "wyuczone" => {
            let k = wyuczone()?;
            let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
            if json_flag {
                wypisz_stdout(&format!(
                    "{}\n",
                    dumps(&Value::Array(k), false, false, Some(2))
                ));
            } else {
                let mut linie: Vec<String> = Vec::new();
                for x in &k {
                    let mut linia = format!(
                        "{} {}: {}",
                        tekst_pole(x, "id"),
                        tekst_pole(x, "wytyczna"),
                        tekst_pole(x, "opis")
                    );
                    if x.get("wzorzec").is_some_and(prawdziwa) {
                        let wz = tekst_pythona(pole(x, "wzorzec"));
                        let gdzie = tekst_pole(x, "gdzie");
                        linia.push_str(&format!("  [/{wz}/ w {gdzie}]"));
                    }
                    linie.push(linia);
                }
                let tekst = if linie.is_empty() {
                    "brak wyuczonych kontroli".to_owned()
                } else {
                    linie.join("\n")
                };
                wypisz_stdout(&format!("{tekst}\n"));
            }
            Ok(0)
        }
        _ => Ok(2),
    }
}

/// Uruchamia `odrzucenie.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_stderr(&format!("✗ {blad}\n"));
            return 1;
        }
    };
    match uruchom_pola(&pola) {
        Ok(kod) => kod,
        Err(BladSkryptu::SystemExit(msg)) => {
            wypisz_stderr(&format!("{msg}\n"));
            1
        }
        Err(BladSkryptu::Inny(msg)) => {
            wypisz_stderr(&msg);
            if !msg.ends_with('\n') {
                wypisz_stderr("\n");
            }
            1
        }
    }
}
