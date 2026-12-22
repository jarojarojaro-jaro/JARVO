//! Natywne wejście `zgodnosc.py`: profil zgodności aplikacji → wymagania sklepów i konfiguracja szablonu.
//!
//! Logika i teksty pochodzą z `profiles/jarvo-mobile/scripts/zgodnosc.py` (wyrocznia 0a30e08f).
//! Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, YAML `jarvo_build::yaml`, zapis plików
//! `jarvo_rdzen::profiles_mobile_lib`. Moduł wypisuje identyczne stdout/stderr i kod wyjścia.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::io::{self, Write};
use std::sync::LazyLock;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_build::yaml;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::sciezka::rodzic_pathlib;
use jarvo_rdzen::profiles_mobile_lib as ml;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value, json};

const OPIS_CLI: &str = r#"Profil zgodności aplikacji: decyzje z planu (logowanie, płatności, treści, AI, uprawnienia…) → wymagania sklepów
z numerami wytycznych i konfiguracja szablonu JARVO (moduły, wtyczki z polskimi opisami uprawnień, blokady uprawnień).

    zgodnosc.py szablon > out/zgodnosc.yaml
    zgodnosc.py sprawdz out/zgodnosc.yaml [--json] [--md out/ZGODNOSC.md]

Po co: większość odrzuceń w App Store i Google Play wynika z decyzji podjętych pierwszego dnia (logowanie przez Google
bez Apple, brak usuwania konta, płatność za treści cyfrowe poza sklepem, ogólnikowy opis uprawnienia). Profil
zgodności wypełniasz w kroku „Plan” i z niego `aplikacja.py nowa/ustaw` buduje aplikację, a `sklep_check.py` wie,
które punkty listy kontrolnej obowiązują.

Kod wyjścia: 0 = profil poprawny, 1 = błędy (np. uprawnienie bez polskiego powodu).
"#;

const LOGOWANIE_DOZWOLONE: [&str; 6] = [
    "apple", "email", "facebook", "firmowe", "google", "telefon",
];
const PLATNOSCI_DOZWOLONE: [&str; 5] = [
    "cyfrowe", "fizyczne", "napiwki", "subskrypcja", "uslugi",
];
const BRANZE: [&str; 6] = [
    "zwykla",
    "zdrowie",
    "finanse",
    "hazard",
    "leki",
    "inne-regulowane",
];
const UPRAWNIENIA_DOZWOLONE: [&str; 10] = [
    "aparat",
    "biometria",
    "kalendarz",
    "kontakty",
    "lokalizacja",
    "lokalizacja-w-tle",
    "mikrofon",
    "powiadomienia",
    "sledzenie",
    "zdjecia",
];
const POWOD_MIN: usize = 40;

static OGOLNIKI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)potrzebuje dost[eę]pu|requires access|needs access|\$\(PRODUCT_NAME\)|allow .* to access|w celu działania aplikacji|do działania aplikacji|aby aplikacja działała",
    )
    .expect("wzorzec ogólników")
});

struct Uprawnienie {
    nazwa: &'static str,
    modul: &'static str,
    wtyczka: &'static str,
    prop: Option<&'static str>,
    ios: Option<&'static str>,
    extra: &'static [(&'static str, bool)],
    odblokuj: &'static [&'static str],
}

static UPRAWNIENIA: &[Uprawnienie] = &[
    Uprawnienie {
        nazwa: "aparat",
        modul: "expo-camera",
        wtyczka: "expo-camera",
        prop: Some("cameraPermission"),
        ios: Some("NSCameraUsageDescription"),
        extra: &[("recordAudioAndroid", false)],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "zdjecia",
        modul: "expo-image-picker",
        wtyczka: "expo-image-picker",
        prop: Some("photosPermission"),
        ios: Some("NSPhotoLibraryUsageDescription"),
        extra: &[],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "lokalizacja",
        modul: "expo-location",
        wtyczka: "expo-location",
        prop: Some("locationWhenInUsePermission"),
        ios: Some("NSLocationWhenInUseUsageDescription"),
        extra: &[
            ("locationAlwaysAndWhenInUsePermission", false),
            ("locationAlwaysPermission", false),
            ("motionUsagePermission", false),
        ],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "lokalizacja-w-tle",
        modul: "expo-location",
        wtyczka: "expo-location",
        prop: Some("locationAlwaysAndWhenInUsePermission"),
        ios: Some("NSLocationAlwaysAndWhenInUseUsageDescription"),
        extra: &[
            ("isAndroidBackgroundLocationEnabled", true),
            ("isIosBackgroundLocationEnabled", true),
            ("locationAlwaysPermission", false),
            ("motionUsagePermission", false),
        ],
        odblokuj: &["android.permission.ACCESS_BACKGROUND_LOCATION"],
    },
    Uprawnienie {
        nazwa: "powiadomienia",
        modul: "expo-notifications",
        wtyczka: "expo-notifications",
        prop: None,
        ios: None,
        extra: &[],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "kontakty",
        modul: "expo-contacts",
        wtyczka: "expo-contacts",
        prop: Some("contactsPermission"),
        ios: Some("NSContactsUsageDescription"),
        extra: &[],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "kalendarz",
        modul: "expo-calendar",
        wtyczka: "expo-calendar",
        prop: Some("calendarPermission"),
        ios: Some("NSCalendarsFullAccessUsageDescription"),
        extra: &[("remindersPermission", false)],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "mikrofon",
        modul: "expo-audio",
        wtyczka: "expo-audio",
        prop: Some("microphonePermission"),
        ios: Some("NSMicrophoneUsageDescription"),
        extra: &[],
        odblokuj: &["android.permission.RECORD_AUDIO"],
    },
    Uprawnienie {
        nazwa: "biometria",
        modul: "expo-local-authentication",
        wtyczka: "expo-local-authentication",
        prop: Some("faceIDPermission"),
        ios: Some("NSFaceIDUsageDescription"),
        extra: &[],
        odblokuj: &[],
    },
    Uprawnienie {
        nazwa: "sledzenie",
        modul: "expo-tracking-transparency",
        wtyczka: "expo-tracking-transparency",
        prop: Some("userTrackingPermission"),
        ios: Some("NSUserTrackingUsageDescription"),
        extra: &[],
        odblokuj: &["com.google.android.gms.permission.AD_ID"],
    },
];

static KLUCZE_OBCE: &[(&str, &[(&str, &str)])] = &[
    ("expo-camera", &[("microphonePermission", "mikrofon")]),
    (
        "expo-image-picker",
        &[
            ("cameraPermission", "aparat"),
            ("microphonePermission", "mikrofon"),
        ],
    ),
    (
        "expo-location",
        &[("locationWhenInUsePermission", "lokalizacja")],
    ),
];

const ZAWSZE_BLOKUJ: [&str; 10] = [
    "android.permission.RECORD_AUDIO",
    "android.permission.SYSTEM_ALERT_WINDOW",
    "android.permission.READ_EXTERNAL_STORAGE",
    "android.permission.WRITE_EXTERNAL_STORAGE",
    "android.permission.ACCESS_BACKGROUND_LOCATION",
    "android.permission.READ_MEDIA_IMAGES",
    "android.permission.READ_MEDIA_VIDEO",
    "android.permission.READ_MEDIA_AUDIO",
    "android.permission.QUERY_ALL_PACKAGES",
    "com.google.android.gms.permission.AD_ID",
];

const SZABLON: &str = r#"# Profil zgodności aplikacji (zgodnosc.py sprawdz). Wypełnij w kroku „Plan”; z niego powstaje aplikacja i lista
# kontrolna sklepów. Każda decyzja tutaj to mniej odrzuceń później.
logowanie: []              # email | telefon | google | facebook | apple | firmowe; puste = aplikacja bez kont
platnosci: []              # fizyczne (towary) | uslugi (wizyty, dostawy) | cyfrowe (treści, odblokowanie funkcji) | subskrypcja | napiwki
tresci_uzytkownikow: false # klienci publikują coś widocznego dla innych (opinie, zdjęcia, czat)
ai: false                  # dane klienta trafiają do zewnętrznego modelu AI
uprawnienia: []            # aparat | zdjecia | lokalizacja | lokalizacja-w-tle | powiadomienia | kontakty | kalendarz | mikrofon | biometria | sledzenie
powody: {}                 # uprawnienie: "po polsku, z przykładem, ≥ 40 znaków" (trafia do okna systemowego)
#  aparat: "Aparat służy do zeskanowania kodu QR z karty stałego klienta przy kasie."
reklamy: false             # reklamy w aplikacji (SDK reklamowe)
dzieci: false              # aplikacja kierowana także do dzieci
tablet: false              # wersja na iPada (wtedy także zrzuty iPad 13″)
branza: zwykla             # zwykla | zdrowie | finanse | hazard | leki | inne-regulowane
konto_google: organizacja  # organizacja (numer D-U-N-S) | osobiste (test zamknięty: 12 testerów przez 14 dni)
"#;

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

fn uprawnienie(nazwa: &str) -> Option<&'static Uprawnienie> {
    UPRAWNIENIA.iter().find(|u| u.nazwa == nazwa)
}

fn lista_z(
    p: &Map<String, Value>,
    klucz: &str,
    dozwolone: &[&str],
    bledy: &mut Vec<String>,
) -> Result<Vec<String>, BladSkryptu> {
    let wartosc = match p.get(klucz) {
        Some(x) if prawdziwa(x) => x.clone(),
        _ => Value::Array(Vec::new()),
    };
    let elementy: Vec<Value> = match wartosc {
        Value::String(s) => vec![Value::String(s)],
        Value::Array(a) => a,
        Value::Object(m) => m.keys().map(|k| Value::String(k.clone())).collect(),
        inne => {
            return Err(blad_inny(format!(
                "Traceback (most recent call last):\n  TypeError: '{}' object is not iterable\n",
                typ_pythona(&inne)
            )));
        }
    };
    let mut zle: Vec<String> = Vec::new();
    let mut dobre: Vec<String> = Vec::new();
    for element in elementy {
        match &element {
            Value::String(s) if dozwolone.contains(&s.as_str()) => dobre.push(s.clone()),
            inne => zle.push(tekst_pythona(inne)),
        }
    }
    if !zle.is_empty() {
        bledy.push(format!(
            "{klucz}: nieznane {} (dozwolone: {})",
            zle.join(", "),
            dozwolone.join(", ")
        ));
    }
    Ok(dobre)
}

fn wym(
    w: &mut Vec<Value>,
    id: &str,
    opis: &str,
    podstawa: &str,
    jak: &str,
    w_szablonie: bool,
) {
    let mut m = Map::new();
    m.insert("id".to_owned(), Value::String(id.to_owned()));
    m.insert("opis".to_owned(), Value::String(opis.to_owned()));
    m.insert("podstawa".to_owned(), Value::String(podstawa.to_owned()));
    m.insert("jak".to_owned(), Value::String(jak.to_owned()));
    m.insert("w_szablonie".to_owned(), Value::Bool(w_szablonie));
    w.push(Value::Object(m));
}

fn ocen(p: &Value) -> Result<Value, BladSkryptu> {
    let mapa = p.as_object().ok_or_else(|| {
        blad_inny(format!(
            "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'get'\n",
            typ_pythona(p)
        ))
    })?;
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    let mut logowanie = lista_z(mapa, "logowanie", &LOGOWANIE_DOZWOLONE, &mut bledy)?;
    let platnosci = lista_z(mapa, "platnosci", &PLATNOSCI_DOZWOLONE, &mut bledy)?;
    let uprawnienia = lista_z(mapa, "uprawnienia", &UPRAWNIENIA_DOZWOLONE, &mut bledy)?;
    let branza_val = mapa
        .get("branza")
        .cloned()
        .unwrap_or_else(|| Value::String("zwykla".to_owned()));
    let branza_zwykla = matches!(&branza_val, Value::String(s) if s.as_str() == "zwykla");
    let branza_poprawna = matches!(&branza_val, Value::String(s) if BRANZE.contains(&s.as_str()));
    if !branza_poprawna {
        bledy.push(format!("branza: nieznana {}", repr_wartosci(&branza_val)));
    }
    let mut powody: HashMap<String, String> = HashMap::new();
    if let Some(pw) = mapa.get("powody")
        && prawdziwa(pw)
    {
        let obj = pw.as_object().ok_or_else(|| {
            blad_inny(format!(
                "Traceback (most recent call last):\n  AttributeError: '{}' object has no attribute 'items'\n",
                typ_pythona(pw)
            ))
        })?;
        for (k, v) in obj {
            powody.insert(
                k.clone(),
                system::py_strip(&tekst_pythona(v)).to_owned(),
            );
        }
    }
    let konta = !logowanie.is_empty();
    let tresci_uzytkownikow = mapa
        .get("tresci_uzytkownikow")
        .is_some_and(prawdziwa);
    let ai = mapa.get("ai").is_some_and(prawdziwa);
    let reklamy = mapa.get("reklamy").is_some_and(prawdziwa);
    let dzieci = mapa.get("dzieci").is_some_and(prawdziwa);
    let tablet = mapa.get("tablet").is_some_and(prawdziwa);
    let konto_google_osobiste = mapa
        .get("konto_google")
        .is_some_and(|v| matches!(v, Value::String(s) if s.as_str() == "osobiste"));
    let mut w: Vec<Value> = Vec::new();

    wym(
        &mut w,
        "prywatnosc",
        "polityka prywatności pod stałym adresem, link w aplikacji i w obu sklepach",
        "Apple 5.1.1(i), Google Play Data safety",
        "ekran Prywatność + `firma.prywatnosc_url`",
        true,
    );
    wym(
        &mut w,
        "kontakt",
        "kontakt i strona wsparcia z e-mailem albo telefonem",
        "App Review (Support URL)",
        "ekran Kontakt",
        true,
    );
    wym(
        &mut w,
        "stany",
        "żadnego pustego ani białego ekranu: ładowanie, pusto, błąd, brak sieci",
        "Apple 2.1, Google Play: niedziałająca aplikacja",
        "`Stan.tsx`, `BrakSieci.tsx`, `ErrorBoundary`",
        true,
    );
    wym(
        &mut w,
        "szyfrowanie",
        "deklaracja eksportu szyfrowania",
        "App Store Connect: export compliance",
        "`ios.config.usesNonExemptEncryption: false`",
        true,
    );
    wym(
        &mut w,
        "dsa",
        "status przedsiębiorcy DSA zweryfikowany w App Store Connect (dane kontaktowe widoczne w UE)",
        "Digital Services Act",
        "właściciel w App Store Connect",
        false,
    );
    if konta {
        wym(
            &mut w,
            "usuwanie-konta",
            "usuwanie konta w aplikacji (trwałe, nie dezaktywacja) i link do usuwania w sieci",
            "Apple 5.1.1(v), Google Play: usuwanie konta",
            "ekran Usuń konto + `lib/konto.ts` (JARVO-TODO do podłączenia) + `firma.usuwanie_konta_url` (strona robi Web)",
            true,
        );
        wym(
            &mut w,
            "konto-demo",
            "konto demo dla recenzentów (bez SMS i 2FA), działające w dniu recenzji",
            "Apple 2.1, Google Play: dane logowania",
            "`store.config.json` i Play Console (pakiet do sklepów)",
            false,
        );
        wym(
            &mut w,
            "bez-wymuszania",
            "funkcje niewymagające konta (katalog, informacje) dostępne bez logowania",
            "Apple 5.1.1(v)",
            "plan ekranów",
            false,
        );
    }
    if (logowanie.iter().any(|x| x == "google") || logowanie.iter().any(|x| x == "facebook"))
        && !logowanie.iter().any(|x| x == "apple")
    {
        logowanie.push("apple".to_owned());
        wym(
            &mut w,
            "sign-in-with-apple",
            "logowanie przez Google lub Facebooka wymaga też Zaloguj się przez Apple na iOS",
            "Apple 4.8",
            "moduł `expo-apple-authentication` (dodany automatycznie)",
            false,
        );
    }
    if platnosci.iter().any(|x| x == "cyfrowe")
        || platnosci.iter().any(|x| x == "subskrypcja")
    {
        wym(
            &mut w,
            "iap",
            "treści cyfrowe i subskrypcje tylko przez zakupy w aplikacji (Apple, Google)",
            "Apple 3.1.1, Google Play: płatności",
            "RevenueCat (`react-native-purchases`), build deweloperski: Expo Go tego nie obsłuży",
            false,
        );
        ostrz.push(
            "zakupy w aplikacji wymagają builda deweloperskiego (podgląd przez TestFlight albo APK, nie Expo Go)"
                .to_owned(),
        );
    }
    if platnosci.iter().any(|x| x == "fizyczne") || platnosci.iter().any(|x| x == "uslugi") {
        wym(
            &mut w,
            "platnosci-zewnetrzne",
            "towary fizyczne i usługi płatne poza systemem Apple (Stripe, Przelewy24, PayU, BLIK)",
            "Apple 3.1.3(e)",
            "Stripe PaymentSheet albo płatność na stronie otwarta w przeglądarce",
            false,
        );
    }
    if platnosci.iter().any(|x| x == "napiwki") {
        ostrz.push(
            "napiwki dla twórców treści cyfrowych podlegają zakupom w aplikacji (Apple 3.1.1); napiwki za usługę fizyczną nie"
                .to_owned(),
        );
    }
    if tresci_uzytkownikow {
        wym(
            &mut w,
            "ugc",
            "treści użytkowników: regulamin zaakceptowany przed publikacją, filtr, zgłaszanie, blokowanie, kontakt",
            "Apple 1.2, Google Play: treści użytkowników",
            "ekran regulaminu + przycisk „Zgłoś” i „Zablokuj” przy każdej treści",
            false,
        );
    }
    if ai {
        wym(
            &mut w,
            "ai",
            "zgoda przed wysłaniem danych do zewnętrznego AI i zgłaszanie obraźliwych odpowiedzi",
            "Apple 5.1.2(i), Google Play: treści generowane przez AI",
            "ekran zgody przy pierwszym użyciu + przycisk „Zgłoś odpowiedź”",
            false,
        );
    }
    if reklamy {
        wym(
            &mut w,
            "reklamy",
            "deklaracja reklam w Play Console; śledzenie tylko po zgodzie ATT",
            "Apple 5.1.2, Google Play: reklamy",
            "`sledzenie` w uprawnieniach, gdy SDK reklam śledzi",
            false,
        );
    }
    if dzieci {
        wym(
            &mut w,
            "dzieci",
            "aplikacja dla dzieci: bez zewnętrznej analityki i reklam, zasady Families i kategorii Dzieci",
            "Apple 1.3, 5.1.4; Google Play Families",
            "przegląd SDK przed dodaniem",
            false,
        );
        ostrz.push(
            "aplikacja dla dzieci: każde SDK analityczne i reklamowe sprawdzić pod kątem Families".to_owned(),
        );
    }
    if !branza_zwykla {
        wym(
            &mut w,
            "regulowana",
            "branża regulowana: wysyła podmiot prawny (konto organizacji), dokumenty w notatkach dla recenzenta",
            "Apple 5.6.2, App Review („Submitted by incorrect entity”)",
            "konto Apple jako organizacja",
            false,
        );
    }
    if konto_google_osobiste {
        wym(
            &mut w,
            "test-zamkniety",
            "nowe konto osobiste Google: test zamknięty z ≥ 12 testerami przez 14 dni przed produkcją",
            "Google Play (answer 14151465)",
            "plan testerów od dnia pierwszego builda",
            false,
        );
    }
    if tablet {
        wym(
            &mut w,
            "ipad",
            "wersja na iPada: działające układy i zrzuty iPad 13″ (2064×2752)",
            "Apple 2.4.1, zrzuty App Store",
            "`tablet: true` w aplikacji",
            false,
        );
    }

    let mut paczki: Vec<String> = Vec::new();
    let mut wtyczki: Map<String, Value> = Map::new();
    let mut info_plist: Map<String, Value> = Map::new();
    let mut odblokuj: HashSet<String> = HashSet::new();
    for u in &uprawnienia {
        let d = uprawnienie(u).ok_or_else(|| {
            blad_inny(format!(
                "Traceback (most recent call last):\n  KeyError: {}\n",
                system::repr_napisu(u)
            ))
        })?;
        let powod = powody.get(u).cloned().unwrap_or_default();
        if let Some(ios_key) = d.ios {
            if powod.is_empty() {
                bledy.push(format!(
                    "uprawnienie {u}: brak powodu w `powody.{u}` (trafia do okna systemowego, po polsku)"
                ));
            } else if powod.chars().count() < POWOD_MIN || OGOLNIKI.is_match(&powod) {
                bledy.push(format!(
                    "uprawnienie {}: powód ogólnikowy albo krótszy niż {} znaków (Apple 5.1.1(ii)): {}",
                    u,
                    POWOD_MIN,
                    system::repr_napisu(&powod)
                ));
            }
            info_plist.insert(ios_key.to_owned(), Value::String(powod.clone()));
        }
        if !paczki.iter().any(|x| x == d.modul) {
            paczki.push(d.modul.to_owned());
        }
        if !wtyczki.contains_key(d.wtyczka) {
            wtyczki.insert(d.wtyczka.to_owned(), Value::Object(Map::new()));
        }
        if let Some(props) = wtyczki.get_mut(d.wtyczka).and_then(Value::as_object_mut) {
            if let Some(prop) = d.prop {
                props.insert(prop.to_owned(), Value::String(powod.clone()));
            }
            for &(k, v) in d.extra {
                if !props.get(k).is_some_and(prawdziwa) {
                    props.insert(k.to_owned(), Value::Bool(v));
                }
            }
        }
        for x in d.odblokuj {
            odblokuj.insert((*x).to_owned());
        }
        wym(
            &mut w,
            &format!("uprawnienie-{u}"),
            &format!(
                "uprawnienie {u}: prośba w momencie użycia, z wyjaśnieniem; odmowa nie blokuje aplikacji"
            ),
            "Apple 5.1.1, 5.1.2(i); Google Play: uprawnienia",
            &format!(
                "`{}` + polski opis w `uprawnienia_ios` i `locales/pl.json`",
                d.modul
            ),
            false,
        );
    }
    for &(wt, klucze) in KLUCZE_OBCE {
        if !wtyczki.contains_key(wt) {
            continue;
        }
        for &(prop, u) in klucze {
            let juz_prawda = wtyczki
                .get(wt)
                .and_then(Value::as_object)
                .and_then(|m| m.get(prop))
                .is_some_and(prawdziwa);
            if juz_prawda {
                continue;
            }
            let wartosc = if uprawnienia.iter().any(|x| x == u) {
                match powody.get(u) {
                    Some(s) if !s.is_empty() => Value::String(s.clone()),
                    _ => Value::Bool(false),
                }
            } else {
                Value::Bool(false)
            };
            if let Some(props) = wtyczki.get_mut(wt).and_then(Value::as_object_mut) {
                props.insert(prop.to_owned(), wartosc);
            }
        }
    }
    if uprawnienia.iter().any(|x| x == "lokalizacja-w-tle") {
        let wartosc = powody
            .get("lokalizacja")
            .filter(|s| !s.is_empty())
            .cloned()
            .unwrap_or_else(|| {
                powody
                    .get("lokalizacja-w-tle")
                    .cloned()
                    .unwrap_or_default()
            });
        if let Some(props) = wtyczki
            .get_mut("expo-location")
            .and_then(Value::as_object_mut)
        {
            props.insert(
                "locationWhenInUsePermission".to_owned(),
                Value::String(wartosc.clone()),
            );
        }
        if !info_plist.contains_key("NSLocationWhenInUseUsageDescription") {
            info_plist.insert(
                "NSLocationWhenInUseUsageDescription".to_owned(),
                Value::String(wartosc),
            );
        }
        ostrz.push(
            "lokalizacja w tle: deklaracja w Play Console z filmem, mocne uzasadnienie dla Apple; zwykle wystarcza lokalizacja w użyciu"
                .to_owned(),
        );
    }
    if uprawnienia.iter().any(|x| x == "kontakty") {
        ostrz.push(
            "kontakty: Google Play od 2026 woli selektor kontaktów zamiast READ_CONTACTS; uzasadnij pełny dostęp"
                .to_owned(),
        );
    }
    if logowanie.iter().any(|x| x == "apple") {
        paczki.push("expo-apple-authentication".to_owned());
        if !wtyczki.contains_key("expo-apple-authentication") {
            wtyczki.insert(
                "expo-apple-authentication".to_owned(),
                Value::Object(Map::new()),
            );
        }
    }
    let blokuj: Vec<Value> = ZAWSZE_BLOKUJ
        .iter()
        .filter(|x| !odblokuj.contains(**x))
        .map(|x| Value::String((*x).to_owned()))
        .collect();
    let mut wtyczki_arr: Vec<Value> = Vec::new();
    for (nazwa, props) in &wtyczki {
        let puste = props.as_object().map(|m| m.is_empty()).unwrap_or(true);
        if puste {
            wtyczki_arr.push(Value::String(nazwa.clone()));
        } else {
            wtyczki_arr.push(Value::Array(vec![
                Value::String(nazwa.clone()),
                props.clone(),
            ]));
        }
    }
    let mut funkcje = Map::new();
    funkcje.insert("konta".to_owned(), Value::Bool(konta));
    funkcje.insert(
        "tresci_uzytkownikow".to_owned(),
        Value::Bool(tresci_uzytkownikow),
    );
    funkcje.insert("ai".to_owned(), Value::Bool(ai));
    let mut konfiguracja = Map::new();
    konfiguracja.insert("funkcje".to_owned(), Value::Object(funkcje));
    konfiguracja.insert("tablet".to_owned(), Value::Bool(tablet));
    konfiguracja.insert(
        "paczki".to_owned(),
        Value::Array(paczki.into_iter().map(Value::String).collect()),
    );
    konfiguracja.insert("wtyczki".to_owned(), Value::Array(wtyczki_arr));
    konfiguracja.insert(
        "uprawnienia_ios".to_owned(),
        Value::Object(info_plist),
    );
    konfiguracja.insert(
        "zablokowane_uprawnienia_android".to_owned(),
        Value::Array(blokuj),
    );
    konfiguracja.insert(
        "logowanie".to_owned(),
        Value::Array(logowanie.into_iter().map(Value::String).collect()),
    );
    konfiguracja.insert(
        "platnosci".to_owned(),
        Value::Array(platnosci.into_iter().map(Value::String).collect()),
    );
    let mut wynik = Map::new();
    wynik.insert(
        "bledy".to_owned(),
        Value::Array(bledy.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrz.into_iter().map(Value::String).collect()),
    );
    wynik.insert("wymagania".to_owned(), Value::Array(w));
    wynik.insert("konfiguracja".to_owned(), Value::Object(konfiguracja));
    Ok(Value::Object(wynik))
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

fn pole_bool(v: &Value, klucz: &str) -> bool {
    v.get(klucz).and_then(Value::as_bool).unwrap_or(false)
}

fn lista_tekstow(v: &Value) -> Vec<String> {
    v.as_array()
        .map(|a| a.iter().map(tekst_pythona).collect())
        .unwrap_or_default()
}

fn raport_md(w: &Value) -> String {
    let mut l: Vec<String> = vec![
        "# Profil zgodności aplikacji".to_owned(),
        String::new(),
        "Wymagania sklepów wynikające z decyzji w planie. ✓ = szablon JARVO ma to od początku;".to_owned(),
        "• = do zrobienia w aplikacji albo w konsoli sklepu.".to_owned(),
        String::new(),
        "| | Wymaganie | Podstawa | Jak |".to_owned(),
        "|---|---|---|---|".to_owned(),
    ];
    for x in pole_arr(w, "wymagania") {
        let znak = if pole_bool(x, "w_szablonie") { "✓" } else { "•" };
        l.push(format!(
            "| {znak} | {} | {} | {} |",
            pole_str(x, "opis"),
            pole_str(x, "podstawa"),
            pole_str(x, "jak")
        ));
    }
    let ostrzezenia = lista_tekstow(pole(w, "ostrzezenia"));
    if !ostrzezenia.is_empty() {
        l.push(String::new());
        l.push("## Uwaga".to_owned());
        for o in ostrzezenia {
            l.push(format!("- {o}"));
        }
    }
    let bledy = lista_tekstow(pole(w, "bledy"));
    if !bledy.is_empty() {
        l.push(String::new());
        l.push("## Błędy profilu (do poprawy przed budową)".to_owned());
        for b in bledy {
            l.push(format!("- {b}"));
        }
    }
    let k = pole(w, "konfiguracja");
    let konta = pole_bool(pole(k, "funkcje"), "konta");
    let paczki = lista_tekstow(pole(k, "paczki"));
    let moduly = if paczki.is_empty() {
        "tylko szablon".to_owned()
    } else {
        paczki.join(", ")
    };
    let zablokowane = pole_arr(k, "zablokowane_uprawnienia_android").len();
    l.push(String::new());
    l.push("## Konfiguracja aplikacji".to_owned());
    l.push(String::new());
    l.push(format!("- konta: {}", if konta { "tak" } else { "nie" }));
    l.push(format!("- moduły: {moduly}"));
    l.push(format!(
        "- zablokowane uprawnienia Androida: {zablokowane}"
    ));
    l.push(String::new());
    l.join("\n")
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

fn akcja_opcji(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": "str",
        "domyslna": null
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
    let szablon = podparser(
        "zgodnosc.py szablon",
        vec![json!({"tytul": "options", "akcje": [akcja_pomocy()]})],
    );
    let sprawdz = podparser(
        "zgodnosc.py sprawdz",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("profil")]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_flaga(&["--json"], "json"),
                    akcja_opcji(
                        &["--md"],
                        "md",
                        Some("zapisz raport (np. out/ZGODNOSC.md)")
                    )
                ]
            }),
        ],
    );
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "zgodnosc.py",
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
                        {"nazwa": "szablon", "aliasy": [], "pomoc": null, "parser": szablon},
                        {"nazwa": "sprawdz", "aliasy": [], "pomoc": null, "parser": sprawdz}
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
        "szablon" => {
            wypisz_stdout(SZABLON);
            Ok(0)
        }
        "sprawdz" => {
            let profil_arg = pola
                .get("profil")
                .and_then(Value::as_str)
                .unwrap_or("");
            let sciezka = system::pathlib(OsStr::new(profil_arg));
            let tekst = przenosne::czytaj_tekst(&sciezka, Kodowanie::Utf8, 10)
                .map_err(z_rdzenia)?;
            let wartosc = yaml::parsuj(&tekst).map_err(|e| {
                blad_inny(format!(
                    "Traceback (most recent call last):\n  yaml.YAMLError: {e}\n"
                ))
            })?;
            let p = if prawdziwa(&wartosc) {
                wartosc
            } else {
                Value::Object(Map::new())
            };
            let w = ocen(&p)?;
            let md = raport_md(&w);
            let md_arg = pola
                .get("md")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty());
            if let Some(md_arg) = md_arg {
                let md_path = system::pathlib(OsStr::new(md_arg));
                let rodzic = rodzic_pathlib(&md_path);
                std::fs::create_dir_all(&rodzic).map_err(|e| blad_inny(e.to_string()))?;
                ml::zapisz(&md_path, &md).map_err(z_rdzenia)?;
            }
            let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
            if json_flag {
                wypisz_stdout(&format!("{}\n", dumps(&w, false, false, Some(2))));
            } else {
                wypisz_stdout(&format!("{md}\n"));
            }
            let ma_bledy = !pole_arr(&w, "bledy").is_empty();
            Ok(if ma_bledy { 1 } else { 0 })
        }
        _ => Ok(2),
    }
}

/// Uruchamia `zgodnosc.py` z argumentami bez nazwy programu. Zwraca kod wyjścia.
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
