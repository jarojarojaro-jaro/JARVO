//! Lista kontrolna przed wysłaniem do App Store i Google Play (jarvo skrypt sklep_check).
//!
//! Logika bez Pythona: odczyt AAB (protobuf aapt2), ELF, IPA (plist), kontekst aplikacji, 44 punkty kontroli,
//! raport Markdown i potwierdzenia. Zależności z profilu (mobile_lib, audyt_mobilny) wołane są bezpośrednio
//! z rdzenia; zgodnosc, odrzucenie, pakiet i czas bieżący przychodzą przez wiązanie PyO3.

use jarvo_fundament::wspolne::pole;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashSet};
use std::ffi::OsStr;
use std::fs::{self, File};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::{Duration, SystemTime};

use crate::profiles_audyt_mobilny::{self, BladMobilny, Mobilne};
use crate::profiles_mobile_lib;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{self, dumps, tekst_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::system;
use regex::Regex;
use serde_json::{Map, Value};
use unicode_normalization::UnicodeNormalization;

pub(crate) const DOC: &str = r##"Lista kontrolna przed wysłaniem do App Store i Google Play: 44 punkty z docs/MOBILE.md §8, każdy z dowodem,
najmniejszą poprawką i podstawą (numer wytycznej albo zasada sklepu).

    jarvo skrypt sklep_check <app> [--aab plik.aab] [--ipa plik.ipa] [--apk plik.apk] [--zgodnosc zgodnosc.yaml]
                   [--bez-sieci] [--json]
    jarvo skrypt sklep_check potwierdz <app> <nr> --kto właściciel --uwaga "…"     # punkt pół / ręczny sprawdzony przez człowieka

Czyta to, co sklepy faktycznie dostaną:
- konfigurację po wtyczkach (`npx expo config --type introspect`: Info.plist i uprawnienia Androida bez prebuilda;
  `--type public`: tylko to, co ustawiła aplikacja);
- zbudowane pliki, jeśli są (`--aab` / `--ipa` / `--apk` albo najnowsze w `out/build/`): manifest AAB (protobuf aapt2),
  wyrównanie bibliotek `.so` do 16 KB (nagłówki ELF), Info.plist i PrivacyInfo.xcprivacy z IPA, paczka JS;
- metadane: `store.config.json` (EAS Metadata, App Store) i karta Google w układzie fastlane supply
  (`out/sklep/google/pl-PL/{title,short_description,full_description}.txt`, `images/`);
- obrazy (nagłówek PNG: typ koloru 4/6 albo tRNS = kanał alfa) i adresy (2xx po przekierowaniach).

Tryby punktów: auto = skrypt rozstrzyga, błąd blokuje wysłanie; pół = skrypt zbiera dowody, człowiek potwierdza;
ręcznie = punkt dla właściciela w konsoli sklepu. Potwierdzenia: `out/sklep/potwierdzenia.json`.
Wynik: `out/sklep/check.json` i `out/sklep/CHECK.md`. Kod: 0 = brak błędów auto, 1 = są błędy auto, 2 = złe wejście.
"##;

pub(crate) const PUNKTY: [(i64, &str, &str, &str, &str); 44] = [
    (
        1,
        "A",
        "ręcznie",
        "wysyła właściciel ze swoich kont Apple i Google; agent jako członek zespołu",
        "Apple 4.2.6, 5.6.2",
    ),
    (
        2,
        "A",
        "ręcznie",
        "status przedsiębiorcy DSA zweryfikowany w App Store Connect",
        "Apple: wymagania DSA",
    ),
    (
        3,
        "A",
        "pół",
        "branża regulowana → wysyła podmiot prawny, dokumenty w notatkach",
        "Apple 5.6.2",
    ),
    (
        4,
        "B",
        "auto",
        "identyfikatory iOS i Android w odwrotnej notacji domeny, nie przykładowe",
        "App Store Connect, Google Play",
    ),
    (
        5,
        "B",
        "auto",
        "wersja wyższa niż w sklepie, numery buildów rosną same",
        "EAS, App Store Connect",
    ),
    (
        6,
        "B",
        "auto",
        "Xcode ≥ 26, iOS od minimum SDK, targetSdkVersion ≥ 36",
        "Apple, Google (docelowe API)",
    ),
    (
        7,
        "B",
        "auto",
        "biblioteki .so (64-bit) wyrównane do 16 KB",
        "Google (strony pamięci 16 KB)",
    ),
    (
        8,
        "B",
        "auto",
        "bez debug, bez ruchu bez TLS, bez localhost i serwerów testowych w paczce",
        "Apple 2.1, 2.5.1",
    ),
    (
        9,
        "B",
        "auto",
        "ustawione ios.config.usesNonExemptEncryption",
        "Apple: eksport szyfrowania",
    ),
    (10, "B", "auto", "expo-doctor i expo install --check bez błędów", "Expo"),
    (
        11,
        "C",
        "auto",
        "każdy moduł z uprawnieniem ma opis w Info.plist",
        "Apple 5.1.1(ii)",
    ),
    (
        12,
        "C",
        "auto",
        "opisy uprawnień po polsku, ≥ 40 znaków, bez ogólników",
        "Apple 5.1.1(ii)",
    ),
    (
        13,
        "C",
        "auto",
        "brak zbędnych uprawnień (Info.plist i manifest wobec kodu)",
        "Apple 5.1.1(iii), Google: uprawnienia",
    ),
    (
        14,
        "C",
        "pół",
        "uprawnienia wymagające deklaracji w Play Console oznaczone",
        "Google: uprawnienia wrażliwe",
    ),
    (
        15,
        "C",
        "auto",
        "UIBackgroundModes tylko używane w kodzie",
        "Apple 2.5.4",
    ),
    (
        16,
        "C",
        "auto",
        "manifest prywatności z powodami dla API z listy Apple",
        "Apple: manifest prywatności",
    ),
    (
        17,
        "C",
        "pół",
        "szkic etykiety prywatności i Data safety z inwentarza bibliotek; ATT przy śledzeniu",
        "Apple 5.1.2, Google: Data safety",
    ),
    (
        18,
        "C",
        "pół",
        "zewnętrzne AI → informacja i zgoda, zgłaszanie odpowiedzi",
        "Apple 5.1.2(i), Google: treści z AI",
    ),
    (
        19,
        "C",
        "pół",
        "prośba o uprawnienie nie blokuje pierwszego ekranu",
        "Apple 5.1.2(i)",
    ),
    (
        20,
        "D",
        "auto",
        "polityka prywatności: 200, nazwa firmy, po polsku, podlinkowana w aplikacji",
        "Apple 5.1.1(i), Google",
    ),
    (
        21,
        "D",
        "auto",
        "strona wsparcia: 200, e-mail albo telefon",
        "App Review: wsparcie",
    ),
    (
        22,
        "D",
        "auto",
        "konta → „Usuń konto” w aplikacji i działający adres w sieci",
        "Apple 5.1.1(v), Google: usuwanie konta",
    ),
    (
        23,
        "D",
        "auto",
        "logowanie Google/Facebook → Zaloguj się przez Apple",
        "Apple 4.8",
    ),
    (
        24,
        "D",
        "pół",
        "katalog i informacje dostępne bez logowania",
        "Apple 5.1.1(v)",
    ),
    (
        25,
        "D",
        "auto",
        "konto demo dla recenzji, bez SMS i 2FA",
        "Apple 2.1, Google: dane logowania",
    ),
    (
        26,
        "E",
        "auto",
        "brak tekstów zastępczych, TODO, „Wkrótce”, example.com, danych z szablonu",
        "Apple 2.1",
    ),
    (
        27,
        "E",
        "auto",
        "linki w aplikacji i metadanych działają; pliki linków pasują do aplikacji",
        "Apple 2.1",
    ),
    (
        28,
        "E",
        "pół",
        "to nie okno na stronę: mało WebView, funkcje natywne",
        "Apple 4.2, 4.2.2, Google: spam",
    ),
    (
        29,
        "E",
        "pół",
        "podobieństwo do innych aplikacji floty poniżej progu",
        "Apple 4.3, Google: spam",
    ),
    (
        30,
        "E",
        "auto",
        "treści cyfrowe tylko przez zakupy w aplikacji; Stripe/P24/PayU/BLIK za towary i usługi",
        "Apple 3.1.1, 3.1.3(e)",
    ),
    (
        31,
        "E",
        "auto",
        "treści użytkowników → zgłaszanie, blokowanie, regulamin, kontakt",
        "Apple 1.2, Google: UGC",
    ),
    (
        32,
        "E",
        "pół",
        "aktualizacje bez recenzji: polityka fingerprint, tylko poprawki",
        "Apple 2.5.2, Google: nadużycia",
    ),
    (
        33,
        "E",
        "ręcznie",
        "przejście na prawdziwym iPhonie i Androidzie, IPv6, raport przedpremierowy, TestFlight",
        "Apple 2.1, 2.5.5",
    ),
    (
        34,
        "F",
        "auto",
        "ikona iOS 1024 bez alfy, ikona adaptacyjna Androida, ekran startowy",
        "Expo: ikony",
    ),
    (
        35,
        "F",
        "auto",
        "ikona Google 512×512 ≤ 1 MB, grafika promocyjna 1024×500 bez alfy",
        "Google: grafiki",
    ),
    (
        36,
        "F",
        "auto",
        "zrzuty w wymiarach i liczbie sklepów, bez alfy",
        "Apple: zrzuty, Google: grafiki",
    ),
    (
        37,
        "F",
        "pół",
        "zrzuty pokazują aplikację w użyciu; na iOS bez „Android”",
        "Apple 2.3.3, 2.3.10",
    ),
    (
        38,
        "F",
        "ręcznie",
        "grafiki zrobione z pomocą AI oznaczone w Play Console",
        "Google: treści z AI",
    ),
    (39, "G", "auto", "limity znaków metadanych", "Apple, Google: metadane"),
    (
        40,
        "G",
        "auto",
        "słowa kluczowe ≤ 100 bajtów, bez nazwy aplikacji, firmy i konkurencji",
        "Apple 2.3.7",
    ),
    (
        41,
        "G",
        "auto",
        "bez zakazanych słów: obce platformy, „#1”, „najlepsza”, „darmowa”, rabaty, emoji, WIELKIE LITERY",
        "Apple 2.3.10, Google: metadane",
    ),
    (
        42,
        "G",
        "auto",
        "karta i nazwa w wersji pl-PL",
        "App Store Connect, Play Console",
    ),
    (
        43,
        "G",
        "ręcznie",
        "kwestionariusz wieku Apple; IARC, grupa docelowa, reklamy, Data safety w Google",
        "Apple, Google: kontrole przed recenzją",
    ),
    (
        44,
        "G",
        "pół",
        "notatki dla recenzenta po angielsku: funkcje, ścieżka testu, konto demo",
        "Apple 2.3.1(a)",
    ),
];

pub(crate) const GRUPY: [(&str, &str); 8] = [
    ("A", "Konto i tożsamość"),
    ("B", "Build i konfiguracja"),
    ("C", "Uprawnienia i prywatność"),
    ("D", "Konta i logowanie"),
    ("E", "Treść i funkcje"),
    ("F", "Grafiki"),
    ("G", "Metadane"),
    ("N", "Wyuczone z odrzuceń"),
];

pub(crate) const ZNAKI: [(&str, &str); 4] = [("ok", "✓"), ("blad", "✗"), ("?", "?"), ("recznie", "☐")];

pub(crate) const SZABLON: [&str; 7] = [
    "pl.mojafirma.app",
    "Moja Firma",
    "Moja Firma sp. z o.o.",
    "ul. Przykładowa 1, 00-001 Warszawa",
    "kontakt@mojafirma.pl",
    "https://mojafirma.pl",
    "Krótki opis, co klient załatwi w aplikacji.",
];

pub(crate) const WZOR_PRZYKLADOWE_ID: &str = r"^(com|org|pl)\.(example|mojafirma|test|demo|myapp|yourcompany)\b|^host\.exp\.";
pub(crate) const WZOR_LOKALNE: &str = r"\b(localhost|127\.0\.0\.1|0\.0\.0\.0|10\.\d+\.\d+\.\d+|192\.168\.\d+\.\d+|172\.(1[6-9]|2\d|3[01])\.\d+\.\d+|[\w-]+\.ngrok(-free)?\.(io|app|dev)|[\w-]+\.loca\.lt|[\w.-]+\.local\b|staging\.|\.test\b|:8081\b)";
pub(crate) const WZOR_ZASTEPCZE: &str = r"lorem ipsum|\bTODO\b|\bFIXME\b|JARVO-TODO|\bwkrótce\b|coming soon|example\.(com|org)|\bplaceholder\b|\bXXX\b|tekst zastępczy|tu pojawi(ą)? się";
pub(crate) const WZOR_POLSKIE: &str = r"[ąćęłńóśźż]|\b(się|jest|nie|aby|oraz|dla|przy|twoje|twój|w|z|na|do)\b";
pub(crate) const WZOR_ANGIELSKIE: &str = r"\b(the|and|to|of|with|tap|open|login|log in|account|screen|test|you)\b";
pub(crate) const WZOR_POLSKIE_SLOWA: &str = r"\b(się|jest|nie|aby|oraz|dla|przy|że|jak|lub|który|która|można|będzie|twoje)\b";
pub(crate) const WZOR_DWA_ETAPY: &str =
    r"(?<!no )(?<!without )(?<!bez )(?<!not )\b(sms|2fa|one[- ]time code|otp|verification code)\b";
pub(crate) const WZOR_DWA_ETAPY_BAZA: &str = r"\b(sms|2fa|one[- ]time code|otp|verification code)\b";
pub(crate) const WZOR_OBCE_PLATFORMY: &str =
    r"\bandroid\w*|google play|play store|sklep\w* play|\bwindows\b|\bhuawei\w*|appgallery";
pub(crate) const WZOR_ZAKAZANE: &str = r"#\s?1\b|\bnr\s?1\b|\bnumer jeden\b|najlepsz\w*|\bnajtańsz\w*|\bbest\b|\btop\b|darmow\w*|za darmo|\bfree\b|\bgratis\b|rabat\w*|promocj\w*|zniżk\w*|-\s?\d{1,2}\s?%|\bsale\b|\bdiscount\b|\bbeta\b|\bnowość\b|\bnew\b|\bhit\b";
pub(crate) const WZOR_EMOJI: &str = r"[\u{1F300}-\u{1FAFF}\u{2600}-\u{27BF}\u{1F000}-\u{1F2FF}\u{1F900}-\u{1F9FF}]";
pub(crate) const WZOR_AI_WZORCE: &str = r"api\.openai\.com|api\.anthropic\.com|generativelanguage\.googleapis\.com|api\.mistral\.ai|openrouter\.ai|api\.groq\.com|api\.deepseek\.com|bedrock|vertexai";

pub(crate) const KONKURENCJA: [&str; 22] = [
    "booksy",
    "wolt",
    "pyszne",
    "glovo",
    "uber",
    "bolt",
    "allegro",
    "olx",
    "vinted",
    "zalando",
    "żabka",
    "zabka",
    "instagram",
    "facebook",
    "tiktok",
    "google",
    "apple",
    "android",
    "iphone",
    "fresha",
    "znanylekarz",
    "docplanner",
];

pub(crate) const SKROTY: [&str; 32] = [
    "SMS", "QR", "PDF", "BLIK", "VAT", "NIP", "PIN", "GPS", "USB", "FAQ", "RODO", "SPA", "AI", "IT", "PLN", "EUR",
    "CEO", "HR", "SEO", "UX", "UI", "API", "B2B", "DIY", "LED", "TV", "DJ", "PZU", "ZUS", "NFZ", "PKO", "IKE",
];

pub(crate) const TRYBY_TLA: [(&str, &[&str]); 7] = [
    ("location", &["expo-location", "expo-task-manager"]),
    ("remote-notification", &["expo-notifications"]),
    ("audio", &["expo-audio", "expo-av", "react-native-track-player"]),
    ("fetch", &["expo-background-fetch", "expo-background-task"]),
    ("processing", &["expo-background-task"]),
    (
        "voip",
        &["react-native-callkeep", "react-native-voip-push-notification"],
    ),
    ("bluetooth-central", &["react-native-ble-plx"]),
];

pub(crate) const ANDROID_MODULY: [(&str, &[&str]); 21] = [
    (
        "CAMERA",
        &["expo-camera", "expo-image-picker", "react-native-vision-camera"],
    ),
    ("RECORD_AUDIO", &["expo-audio", "expo-av", "expo-camera"]),
    ("ACCESS_FINE_LOCATION", &["expo-location"]),
    ("ACCESS_COARSE_LOCATION", &["expo-location"]),
    ("ACCESS_BACKGROUND_LOCATION", &["expo-location"]),
    ("READ_CONTACTS", &["expo-contacts"]),
    ("WRITE_CONTACTS", &["expo-contacts"]),
    ("READ_CALENDAR", &["expo-calendar"]),
    ("WRITE_CALENDAR", &["expo-calendar"]),
    ("USE_BIOMETRIC", &["expo-local-authentication"]),
    ("USE_FINGERPRINT", &["expo-local-authentication"]),
    ("POST_NOTIFICATIONS", &["expo-notifications"]),
    ("READ_MEDIA_IMAGES", &["expo-image-picker", "expo-media-library"]),
    ("READ_MEDIA_VIDEO", &["expo-image-picker", "expo-media-library"]),
    (
        "READ_MEDIA_VISUAL_USER_SELECTED",
        &["expo-image-picker", "expo-media-library"],
    ),
    ("VIBRATE", &[]),
    ("INTERNET", &[]),
    ("ACCESS_NETWORK_STATE", &[]),
    ("WAKE_LOCK", &[]),
    ("RECEIVE_BOOT_COMPLETED", &[]),
    (
        "FOREGROUND_SERVICE",
        &["expo-location", "expo-audio", "expo-task-manager", "expo-notifications"],
    ),
];

pub(crate) const DEKLAROWANE: [(&str, &str); 15] = [
    ("ACCESS_BACKGROUND_LOCATION", "lokalizacja w tle (formularz z filmem)"),
    ("READ_MEDIA_IMAGES", "zdjęcia i filmy (selektor zdjęć zwykle wystarcza)"),
    ("READ_MEDIA_VIDEO", "zdjęcia i filmy"),
    ("READ_CONTACTS", "kontakty (od 2026 selektor kontaktów)"),
    ("QUERY_ALL_PACKAGES", "widoczność wszystkich aplikacji"),
    ("MANAGE_EXTERNAL_STORAGE", "dostęp do wszystkich plików"),
    ("SCHEDULE_EXACT_ALARM", "dokładne alarmy"),
    ("USE_EXACT_ALARM", "dokładne alarmy"),
    ("READ_SMS", "SMS"),
    ("SEND_SMS", "SMS"),
    ("RECEIVE_SMS", "SMS"),
    ("READ_CALL_LOG", "rejestr połączeń"),
    ("AD_ID", "identyfikator reklamowy (formularz reklam)"),
    ("SYSTEM_ALERT_WINDOW", "okno nad innymi aplikacjami"),
    ("USE_FULL_SCREEN_INTENT", "powiadomienia pełnoekranowe"),
];

pub(crate) const FOREGROUND_TYPY: &str = "FOREGROUND_SERVICE_";

pub(crate) const AI_PACZKI: [&str; 9] = [
    "openai",
    "@anthropic-ai/sdk",
    "@google/generative-ai",
    "@google/genai",
    "@mistralai/mistralai",
    "ai",
    "@ai-sdk/openai",
    "@ai-sdk/anthropic",
    "groq-sdk",
];
pub(crate) const IAP_PACZKI: [&str; 4] = [
    "react-native-iap",
    "expo-iap",
    "react-native-purchases",
    "expo-in-app-purchases",
];
pub(crate) const PLATNOSCI_ZEWN: [&str; 4] = [
    "@stripe/stripe-react-native",
    "react-native-payu",
    "react-native-przelewy24",
    "@adyen/react-native",
];
pub(crate) const SLEDZENIE_PACZKI: [&str; 8] = [
    "react-native-google-mobile-ads",
    "react-native-fbsdk-next",
    "@react-native-firebase/analytics",
    "react-native-appsflyer",
    "react-native-adjust",
    "@amplitude/analytics-react-native",
    "expo-ads-admob",
    "react-native-branch",
];
pub(crate) const LOGOWANIE_ZEWN: [(&str, &str); 4] = [
    ("@react-native-google-signin/google-signin", "Google"),
    ("react-native-fbsdk-next", "Facebook"),
    ("expo-auth-session", "OAuth (Google/Facebook?)"),
    ("@invertase/react-native-apple-authentication", "Apple"),
];
pub(crate) const INWENTARZ: [(&str, &[&str]); 17] = [
    ("expo-location", &["lokalizacja dokładna"]),
    ("expo-camera", &["zdjęcia lub filmy (tylko na urządzeniu?)"]),
    ("expo-image-picker", &["zdjęcia lub filmy"]),
    ("expo-contacts", &["kontakty"]),
    ("expo-calendar", &["kalendarz"]),
    ("expo-notifications", &["identyfikator urządzenia (token powiadomień)"]),
    ("@sentry/react-native", &["dane diagnostyczne (awarie)"]),
    ("sentry-expo", &["dane diagnostyczne (awarie)"]),
    (
        "@react-native-firebase/analytics",
        &["identyfikatory", "interakcje z aplikacją"],
    ),
    ("@react-native-firebase/crashlytics", &["dane diagnostyczne (awarie)"]),
    (
        "react-native-google-mobile-ads",
        &["identyfikator reklamowy", "interakcje z aplikacją"],
    ),
    ("react-native-fbsdk-next", &["identyfikatory", "interakcje z aplikacją"]),
    (
        "@react-native-google-signin/google-signin",
        &["e-mail", "imię i nazwisko"],
    ),
    ("expo-apple-authentication", &["e-mail", "imię i nazwisko"]),
    ("@stripe/stripe-react-native", &["dane płatności (u operatora)"]),
    ("posthog-react-native", &["interakcje z aplikacją"]),
    (
        "@amplitude/analytics-react-native",
        &["interakcje z aplikacją", "identyfikatory"],
    ),
];

pub(crate) const LIMITY_APPLE: [(&str, usize); 5] = [
    ("title", 30),
    ("subtitle", 30),
    ("promoText", 170),
    ("description", 4000),
    ("releaseNotes", 4000),
];
pub(crate) const LIMITY_GOOGLE: [(&str, usize); 3] = [
    ("title.txt", 30),
    ("short_description.txt", 80),
    ("full_description.txt", 4000),
];
pub(crate) const ZRZUTY_APPLE: [(&str, &[(i64, i64)]); 3] = [
    ("ios-6.9", &[(1320, 2868), (1290, 2796)]),
    ("ios-6.5", &[(1284, 2778), (1242, 2688)]),
    ("ipad-13", &[(2064, 2752), (2048, 2732)]),
];
pub(crate) const MIN_IOS_DOMYSLNE: &str = "16.4";
pub(crate) const TARGET_SDK_MIN: i64 = 36;

pub(crate) const RECZNE_PODPOWIEDZI: [(i64, &str); 5] = [
    (
        1,
        "App Store Connect → Użytkownicy: agent jako członek zespołu; Play Console → Użytkownicy i uprawnienia",
    ),
    (
        2,
        "App Store Connect → Business → status przedsiębiorcy (DSA): adres, telefon, e-mail widoczne na karcie",
    ),
    (
        33,
        "TestFlight na iPhonie (i iPadzie przy tablecie), raport przedpremierowy Google, sieć tylko IPv6 (Apple 2.5.5)",
    ),
    (
        38,
        "Play Console → Karta sklepu: oznaczenie grafik wygenerowanych z pomocą AI",
    ),
    (
        43,
        "Apple: kwestionariusz kategorii wiekowej; Google: IARC, grupa docelowa, reklamy, funkcje finansowe, Data safety",
    ),
];

static PRZYKLADOWE_ID: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_PRZYKLADOWE_ID}")).unwrap());
static LOKALNE: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_LOKALNE).unwrap());
static ZASTEPCZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_ZASTEPCZE}")).unwrap());
static POLSKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_POLSKIE}")).unwrap());
static ANGIELSKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_ANGIELSKIE}")).unwrap());
static POLSKIE_SLOWA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_POLSKIE_SLOWA}")).unwrap());
static DWA_ETAPY_BAZA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_DWA_ETAPY_BAZA}")).unwrap());
static OBCE_PLATFORMY: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_OBCE_PLATFORMY}")).unwrap());
static ZAKAZANE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_ZAKAZANE}")).unwrap());
static EMOJI: LazyLock<Regex> = LazyLock::new(|| Regex::new(WZOR_EMOJI).unwrap());
static AI_WZORCE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){WZOR_AI_WZORCE}")).unwrap());

pub(crate) fn prawda(v: &Value) -> bool {
    json::prawdziwa(v)
}

fn pole_tekst<'a>(v: &'a Value, klucz: &str) -> Option<&'a str> {
    pole(v, klucz).and_then(Value::as_str)
}

fn wymagaj<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        Value::Null => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "'NoneType' object is not subscriptable",
        )),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", json::typ_pythona(inne)),
        )),
    }
}

fn wymagaj_obiekt<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", json::typ_pythona(inne)),
        )),
    }
}

fn pozycja_json(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_json(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

pub(crate) const LIMIT_NPX: i64 = 180;

fn blad_limitu_czasu(argv: &[String], limit: i64) -> Blad {
    let dane = Value::Array(vec![
        Value::Number(limit.into()),
        Value::Array(argv.iter().cloned().map(Value::String).collect()),
    ]);
    Blad::komunikat(Rodzaj::Timeout, dumps(&dane, true, false, None))
}

/// Polecenie i limit z komunikatu błędu `Rodzaj::Timeout` (wiązanie buduje z nich `subprocess.TimeoutExpired`).
pub(crate) fn odkoduj_limit(tekst: &str) -> (Vec<String>, i64) {
    match jarvo_fundament::json::loads(tekst) {
        Ok(Value::Array(lista)) if lista.len() == 2 => {
            let limit = lista[0].as_i64().unwrap_or(LIMIT_NPX);
            let argv = match &lista[1] {
                Value::Array(argumenty) => argumenty.iter().filter_map(Value::as_str).map(str::to_owned).collect(),
                _ => Vec::new(),
            };
            (argv, limit)
        }
        _ => (Vec::new(), LIMIT_NPX),
    }
}

fn tekst(v: &Value) -> String {
    tekst_pythona(v)
}

fn obiekt(pary: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pary {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn lub_pusty(v: Option<&Value>) -> Value {
    match v {
        Some(x) if prawda(x) => x.clone(),
        _ => Value::Object(Map::new()),
    }
}

fn lub_pusta_lista(v: Option<&Value>) -> Vec<Value> {
    match v {
        Some(Value::Array(a)) if !a.is_empty() => a.clone(),
        _ => Vec::new(),
    }
}

fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawda(x) => tekst(x),
        _ => String::new(),
    }
}

fn klucze_wartosci(v: Option<&Value>) -> BTreeSet<String> {
    let mut out = BTreeSet::new();
    match v {
        Some(Value::Object(m)) => {
            for k in m.keys() {
                out.insert(k.clone());
            }
        }
        Some(Value::Array(a)) => {
            for x in a {
                out.insert(tekst(x));
            }
        }
        Some(Value::String(s)) => {
            for c in s.chars() {
                out.insert(c.to_string());
            }
        }
        _ => {}
    }
    out
}

fn prawda_pola(pv: &Pole) -> bool {
    match pv {
        Pole::Varint(n) => *n != 0,
        Pole::Bytes(b) => !b.is_empty(),
        Pole::Fixed32(n) => *n != 0,
        Pole::Fixed64(n) => *n != 0,
        Pole::Bool(b) => *b,
    }
}

fn jako_i64(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "int too large"))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "invalid int"))
            }
        }
        Value::String(s) => json::parsuj::<i64>(s).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        other => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                json::typ_pythona(other)
            ),
        )),
    }
}

fn formatuj_procent(x: f64) -> String {
    format!("{:.0}%", x * 100.0)
}

fn liczba_znakow(s: &str) -> usize {
    s.chars().count()
}

fn ostatnie_znaki(s: &str, n: usize) -> String {
    let dlugosc = s.chars().count();
    if dlugosc <= n {
        return s.to_owned();
    }
    s.chars().skip(dlugosc - n).collect()
}

fn pierwsze_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn jako_posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

fn nazwa_pliku(p: &Path) -> String {
    nazwa_path(p)
}

fn zloz_u(s: &str) -> String {
    if s.is_ascii() {
        return s.to_ascii_lowercase();
    }
    s.nfkd().filter(|c| c.is_ascii()).collect::<String>().to_lowercase()
}

fn dwa_etapy(tekst: &str) -> bool {
    for m in DWA_ETAPY_BAZA.find_iter(tekst) {
        let przed = tekst[..m.start()].to_lowercase();
        if przed.ends_with("no ") || przed.ends_with("without ") || przed.ends_with("bez ") || przed.ends_with("not ") {
            continue;
        }
        return true;
    }
    false
}

fn w_szablonie(v: &Value) -> bool {
    match v {
        Value::String(s) => SZABLON.contains(&s.as_str()),
        _ => false,
    }
}

fn w_konkurencji(u: &str) -> bool {
    let slowa: Vec<&str> = system::py_split(u).collect();
    KONKURENCJA.iter().any(|k| *k == u || slowa.iter().any(|s| s == k))
}

fn ma_obca_platforme(t: &str) -> Option<String> {
    OBCE_PLATFORMY.find(t).map(|m| m.as_str().to_owned())
}

fn czy_zakazane_mocne(t: &str) -> bool {
    static MOCNE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)#\s?1|nr\s?1|najlepsz|darmow|za darmo|rabat|-\s?\d+\s?%").unwrap());
    MOCNE.is_match(t)
}

fn jedyne_wartosci(lista: Vec<String>) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for x in lista {
        if !out.contains(&x) {
            out.push(x);
        }
    }
    out
}

fn wartosc_do_stringa(v: &Value) -> String {
    match v {
        Value::Null => "None".to_owned(),
        Value::Bool(b) => if *b { "True" } else { "False" }.to_owned(),
        _ => tekst(v),
    }
}

fn wartosc_do_lower(v: &Value) -> String {
    match v {
        Value::Null => "none".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        _ => tekst(v).to_lowercase(),
    }
}

pub(crate) fn bez_komentarzy(kod: &str) -> String {
    static BLOK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?s)/\*.*?\*/").unwrap());
    static LINIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)(^|[^:\\'"])//.*$"#).unwrap());
    let bez_blokow = BLOK.replace_all(kod, " ");
    LINIA.replace_all(&bez_blokow, "$1").into_owned()
}

fn tekst_html(html: &str) -> String {
    static OTWARCIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)<(script|style|noscript)\b").unwrap());
    static TAGI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
    static SPACJE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s+").unwrap());
    let mut wynik = String::with_capacity(html.len());
    let mut reszta = html;
    while let Some(caps) = OTWARCIE.captures(reszta) {
        let m = caps.get(0).expect("grupa 0");
        wynik.push_str(&reszta[..m.start()]);
        let tag = caps.get(1).map(|g| g.as_str().to_ascii_lowercase()).unwrap_or_default();
        let zamykajacy = format!("</{tag}>");
        let po = m.end();
        let reszta_po = &reszta[po..];
        if let Some(pos) = znajdz_ascii_ci(reszta_po, &zamykajacy) {
            wynik.push(' ');
            reszta = &reszta_po[pos + zamykajacy.len()..];
        } else {
            wynik.push_str(m.as_str());
            reszta = reszta_po;
        }
    }
    wynik.push_str(reszta);
    let bez_tagow = TAGI.replace_all(&wynik, " ");
    SPACJE.replace_all(&bez_tagow, " ").into_owned()
}

fn znajdz_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    for i in 0..=h.len() - n.len() {
        if h[i..i + n.len()].eq_ignore_ascii_case(n) {
            return Some(i);
        }
    }
    None
}

pub(crate) fn http_domyslny<Z: Zaleznosci>(
    url: &str,
    ctx: &Kontekst,
    z: &mut Z,
) -> Result<(Option<i64>, String, String), Z::Blad> {
    if !ctx.siec {
        return Ok((None, String::new(), String::new()));
    }
    match z.pobierz(url, 0, 20, false)? {
        WynikPobrania::Odpowiedz { kod, tresc, url } => Ok((Some(kod), tresc, url)),
        WynikPobrania::BladPolaczenia(msg) => Ok((Some(0), msg, url.to_owned())),
    }
}

fn post_json_core(url: &str, body: &str) -> Result<i64, String> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(20))
        .timeout_read(Duration::from_secs(20))
        .timeout_write(Duration::from_secs(20))
        .build();
    match agent
        .post(url)
        .set("Content-Type", "application/json")
        .send_string(body)
    {
        Ok(odp) => Ok(i64::from(odp.status())),
        Err(ureq::Error::Status(kod, _)) => Err(format!("HTTP Error {kod}")),
        Err(e) => Err(e.to_string()),
    }
}

pub(crate) fn ocr_domyslny(p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Blad> {
    let mut cmd = Command::new("tesseract");
    cmd.arg(p);
    cmd.arg("-");
    cmd.arg("-l");
    cmd.arg("pol+eng");
    let wynik = proces::wynik::<io::Error>(
        &mut cmd,
        Duration::from_secs(60),
        false,
        None,
        przerwanie,
        &mut proces::spij::<io::Error>,
    );
    match wynik {
        Ok(Ok(Some(out))) if proces::kod(out.status) == 0 => Ok(proces::tekst(&out.stdout)),
        Ok(Ok(Some(_))) => Ok(String::new()),
        Ok(Ok(None)) => Ok(String::new()),
        Ok(Err(_)) => Ok(String::new()),
        Err(e) => Err(Blad::bez_sciezki(e)),
    }
}

#[derive(Debug)]
pub enum WynikPobrania {
    Odpowiedz { kod: i64, tresc: String, url: String },
    BladPolaczenia(String),
}

#[derive(Debug)]
pub enum WynikJsonZ {
    Wartosc(Value),
    BladPolaczenia,
}

pub trait Zaleznosci: Sized {
    type Blad: From<Blad>;

    fn czytaj_json(&mut self, p: &Path) -> Result<Value, Self::Blad> {
        Ok(profiles_mobile_lib::czytaj_json(p))
    }
    fn zapisz(&mut self, p: &Path, tresc: &str) -> Result<(), Self::Blad> {
        profiles_mobile_lib::zapisz(p, tresc).map(|_| ()).map_err(Into::into)
    }
    fn polecenie(&mut self, argv: &[String]) -> Result<Vec<String>, Self::Blad> {
        let os_name = if cfg!(windows) { "nt" } else { "posix" };
        match profiles_mobile_lib::polecenie(argv, os_name) {
            Ok(w) => Ok(w),
            Err(profiles_mobile_lib::BladPolecenia::Wyjscie(tekst)) => {
                Err(Blad::komunikat(Rodzaj::SystemExit, tekst).into())
            }
            Err(profiles_mobile_lib::BladPolecenia::Indeks(tekst)) => {
                Err(Blad::komunikat(Rodzaj::Indeks, tekst).into())
            }
        }
    }
    fn json_z(&mut self, url: &str, pamiec_h: i64) -> Result<WynikJsonZ, Self::Blad> {
        if let Some(w) = self.zastap_json_z(url, pamiec_h) {
            return w.map_err(Into::into);
        }
        if let Some(w) = self.zastap_pobierz(url, pamiec_h, 25, false) {
            return match w {
                Ok(WynikPobrania::BladPolaczenia(_)) => Ok(WynikJsonZ::BladPolaczenia),
                Ok(WynikPobrania::Odpowiedz { kod, tresc, .. }) => {
                    if kod != 200 {
                        Ok(WynikJsonZ::Wartosc(Value::Null))
                    } else {
                        Ok(WynikJsonZ::Wartosc(
                            jarvo_fundament::json::loads(&tresc).unwrap_or(Value::Null),
                        ))
                    }
                }
                Err(e) => Err(e.into()),
            };
        }
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h as f64,
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty: false,
        };
        let cache = profiles_mobile_lib::cache_path()?;
        let pauza = profiles_mobile_lib::pauza_s()?;
        let wynik = {
            let mut sygnal = || self.sprawdz_sygnal();
            profiles_mobile_lib::json_z(url, &opcje, &cache, pauza, &mut sygnal)
        };
        match wynik {
            Ok(Some(v)) => Ok(WynikJsonZ::Wartosc(v)),
            Ok(None) => Ok(WynikJsonZ::Wartosc(Value::Null)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada,
                ..
            }) => Ok(WynikJsonZ::BladPolaczenia),
            Err(e) => Err(e.into()),
        }
    }
    fn obraz(&mut self, p: &Path) -> Result<Value, Self::Blad> {
        let i = profiles_mobile_lib::obraz(p)?;
        Ok(obiekt(vec![
            ("typ", i.typ.map_or(Value::Null, Value::String)),
            ("szer", Value::Number(i.szer.into())),
            ("wys", Value::Number(i.wys.into())),
            ("alfa", Value::Bool(i.alfa)),
            ("bajty", Value::Number((i.bajty as u64).into())),
        ]))
    }
    fn md_komorka(&mut self, tekst: &str) -> Result<String, Self::Blad> {
        Ok(profiles_mobile_lib::md_komorka(tekst))
    }
    fn dzis(&mut self) -> Result<String, Self::Blad> {
        if let Some(iso) = self.zastap_dzis() {
            return Ok(iso);
        }
        let d = profiles_mobile_lib::dzis()?;
        Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
    }
    fn pobierz(&mut self, url: &str, pamiec_h: i64, timeout: i64, roboty: bool) -> Result<WynikPobrania, Self::Blad> {
        if let Some(w) = self.zastap_pobierz(url, pamiec_h, timeout, roboty) {
            return w.map_err(Into::into);
        }
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h as f64,
            timeout,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty,
        };
        let cache = profiles_mobile_lib::cache_path()?;
        let pauza = profiles_mobile_lib::pauza_s()?;
        let wynik = {
            let mut sygnal = || self.sprawdz_sygnal();
            profiles_mobile_lib::pobierz(url, &opcje, &cache, pauza, &mut sygnal)
        };
        match wynik {
            Ok(o) => Ok(WynikPobrania::Odpowiedz {
                kod: o.kod,
                tresc: o.tresc,
                url: o.url,
            }),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie | Rodzaj::Blokada,
                tekst,
            }) => Ok(WynikPobrania::BladPolaczenia(tekst)),
            Err(e) => Err(e.into()),
        }
    }
    fn http(&mut self, url: &str, ctx: &Kontekst) -> Result<(Option<i64>, String, String), Self::Blad> {
        http_domyslny(url, ctx, self)
    }
    fn ocr(&mut self, p: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, Self::Blad> {
        ocr_domyslny(p, przerwanie).map_err(Into::into)
    }
    fn zgodnosc_powod_min(&mut self) -> Result<i64, Self::Blad>;
    fn zgodnosc_ogolniki(&mut self, tekst: &str) -> Result<bool, Self::Blad>;
    fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Self::Blad>;
    fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Self::Blad>;
    fn zgodnosc_wczytaj(&mut self, p: &Path) -> Result<Value, Self::Blad>;
    fn aasa(&mut self, host: &str) -> Result<Value, Self::Blad> {
        let adapter = MobilneZ { z: RefCell::new(self) };
        profiles_audyt_mobilny::aasa(host, &adapter).map_err(|e| blad_mobilny_do_blad(e).into())
    }
    fn assetlinks(&mut self, host: &str) -> Result<Value, Self::Blad> {
        let adapter = MobilneZ { z: RefCell::new(self) };
        profiles_audyt_mobilny::assetlinks(host, &adapter).map_err(|e| blad_mobilny_do_blad(e).into())
    }
    fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Self::Blad>;
    fn galeria(&mut self, kat: &Path) -> Result<Result<(), String>, Self::Blad>;
    fn teraz_minuty(&mut self) -> Result<String, Self::Blad>;
    fn katalog_profilu(&self) -> PathBuf;
    fn tekst_bledu(&self, e: &Self::Blad) -> String;
    fn klasa_bledu(&self, e: &Self::Blad) -> String;
    fn lapany_blad(&self, _e: &Self::Blad) -> bool {
        true
    }
    fn lapany_w_punkcie(&self, _e: &Self::Blad) -> bool {
        true
    }
    fn sprawdz_sygnal(&mut self) -> io::Result<()> {
        Ok(())
    }
    fn zastap_pobierz(
        &mut self,
        _url: &str,
        _pamiec_h: i64,
        _timeout: i64,
        _roboty: bool,
    ) -> Option<Result<WynikPobrania, Blad>> {
        None
    }
    fn zastap_json_z(&mut self, _url: &str, _pamiec_h: i64) -> Option<Result<WynikJsonZ, Blad>> {
        None
    }
    fn zastap_dzis(&mut self) -> Option<String> {
        None
    }
}

fn blad_mobilny_do_blad(blad: BladMobilny) -> Blad {
    match blad {
        BladMobilny::Rdzen(b) => b,
        BladMobilny::Polaczenie(tekst) => Blad::komunikat(Rodzaj::Polaczenie, tekst),
        BladMobilny::Blokada(tekst) => Blad::komunikat(Rodzaj::Blokada, tekst),
        BladMobilny::Przerwanie(e) => Blad::bez_sciezki(e),
        BladMobilny::Python => Blad::komunikat(Rodzaj::Python, "błąd wywołania Pythona"),
    }
}

fn data_mobilna(d: profiles_mobile_lib::Data) -> profiles_audyt_mobilny::Data {
    profiles_audyt_mobilny::Data {
        rok: d.rok,
        miesiac: d.miesiac,
        dzien: d.dzien,
    }
}

struct MobilneZ<'a, Z: Zaleznosci> {
    z: RefCell<&'a mut Z>,
}

impl<Z: Zaleznosci> Mobilne for MobilneZ<'_, Z> {
    fn pobierz(
        &self,
        url: &str,
        pamiec_h: Option<f64>,
        roboty: bool,
    ) -> Result<profiles_audyt_mobilny::Odpowiedz, BladMobilny> {
        let pamiec = pamiec_h.unwrap_or(6.0) as i64;
        let zastapienie = {
            let mut z = self.z.borrow_mut();
            z.zastap_pobierz(url, pamiec, 25, roboty)
        };
        if let Some(wynik) = zastapienie {
            return match wynik {
                Ok(WynikPobrania::Odpowiedz { kod, tresc, url }) => Ok(profiles_audyt_mobilny::Odpowiedz {
                    kod,
                    tresc,
                    url,
                    typ: String::new(),
                    przekierowania: Vec::new(),
                }),
                Ok(WynikPobrania::BladPolaczenia(tekst)) => Err(BladMobilny::Polaczenie(tekst)),
                Err(b) => Err(BladMobilny::Rdzen(b)),
            };
        }
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladMobilny::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladMobilny::Rdzen)?;
        let wynik = {
            let mut z = self.z.borrow_mut();
            let mut sygnal = || z.sprawdz_sygnal();
            profiles_mobile_lib::pobierz(url, &opcje, &cache, pauza, &mut sygnal)
        };
        match wynik {
            Ok(o) => Ok(profiles_audyt_mobilny::Odpowiedz {
                kod: o.kod,
                tresc: o.tresc,
                url: o.url,
                typ: o.typ,
                przekierowania: o.przekierowania,
            }),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            }) => Err(BladMobilny::Polaczenie(tekst)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                tekst,
            }) => Err(BladMobilny::Blokada(tekst)),
            Err(e) => Err(BladMobilny::Rdzen(e)),
        }
    }

    fn json_z(&self, url: &str, pamiec_h: Option<f64>) -> Result<Option<Value>, BladMobilny> {
        let pamiec = pamiec_h.unwrap_or(6.0) as i64;
        let zastapienie = {
            let mut z = self.z.borrow_mut();
            z.zastap_json_z(url, pamiec)
        };
        if let Some(wynik) = zastapienie {
            return match wynik {
                Ok(WynikJsonZ::Wartosc(v)) => Ok(if v.is_null() { None } else { Some(v) }),
                Ok(WynikJsonZ::BladPolaczenia) => Err(BladMobilny::Polaczenie(String::new())),
                Err(b) => Err(BladMobilny::Rdzen(b)),
            };
        }
        let zastapienie = {
            let mut z = self.z.borrow_mut();
            z.zastap_pobierz(url, pamiec, 25, false)
        };
        if let Some(wynik) = zastapienie {
            return match wynik {
                Ok(WynikPobrania::BladPolaczenia(_)) => Err(BladMobilny::Polaczenie(String::new())),
                Ok(WynikPobrania::Odpowiedz { kod, tresc, .. }) => {
                    if kod != 200 {
                        Ok(None)
                    } else {
                        Ok(jarvo_fundament::json::loads(&tresc).ok().filter(|v| !v.is_null()))
                    }
                }
                Err(b) => Err(BladMobilny::Rdzen(b)),
            };
        }
        let opcje = profiles_mobile_lib::Opcje {
            pamiec_h: pamiec_h.unwrap_or(6.0),
            timeout: 25,
            max_mb: 4,
            naglowki: Vec::new(),
            max_przekierowan: 5,
            roboty: false,
        };
        let cache = profiles_mobile_lib::cache_path().map_err(BladMobilny::Rdzen)?;
        let pauza = profiles_mobile_lib::pauza_s().map_err(BladMobilny::Rdzen)?;
        let wynik = {
            let mut z = self.z.borrow_mut();
            let mut sygnal = || z.sprawdz_sygnal();
            profiles_mobile_lib::json_z(url, &opcje, &cache, pauza, &mut sygnal)
        };
        match wynik {
            Ok(v) => Ok(v.filter(|v| !v.is_null())),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Polaczenie,
                tekst,
            }) => Err(BladMobilny::Polaczenie(tekst)),
            Err(Blad::Komunikat {
                rodzaj: Rodzaj::Blokada,
                tekst,
            }) => Err(BladMobilny::Blokada(tekst)),
            Err(e) => Err(BladMobilny::Rdzen(e)),
        }
    }

    fn domena(&self, url: &str) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::domena(url))
    }

    fn strona_glowna(&self, url: &str) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::strona_glowna(url))
    }

    fn data_pl(&self, tekst: &str) -> Result<Option<profiles_audyt_mobilny::Data>, BladMobilny> {
        Ok(profiles_mobile_lib::data_pl(tekst).map(data_mobilna))
    }

    fn data_iso(&self, wartosc: &Value) -> Result<Option<profiles_audyt_mobilny::Data>, BladMobilny> {
        if !prawda(wartosc) {
            return Ok(None);
        }
        let s = tekst_pythona(wartosc);
        Ok(profiles_mobile_lib::data_iso(&s).map(data_mobilna))
    }

    fn dni_temu(&self, d: Option<profiles_audyt_mobilny::Data>) -> Result<Option<i64>, BladMobilny> {
        let Some(d) = d else {
            return Ok(None);
        };
        let dzis = profiles_mobile_lib::dzis().map_err(BladMobilny::Rdzen)?;
        let data = profiles_mobile_lib::Data {
            rok: d.rok,
            miesiac: d.miesiac,
            dzien: d.dzien,
        };
        Ok(Some(profiles_mobile_lib::dni_temu(data, dzis)))
    }

    fn dzis_iso(&self) -> Result<String, BladMobilny> {
        let d = profiles_mobile_lib::dzis().map_err(BladMobilny::Rdzen)?;
        Ok(format!("{:04}-{:02}-{:02}", d.rok, d.miesiac, d.dzien))
    }

    fn md_komorka(&self, wartosc: &Value) -> Result<String, BladMobilny> {
        let tekst = if wartosc.is_null() {
            String::new()
        } else {
            tekst_pythona(wartosc)
        };
        Ok(profiles_mobile_lib::md_komorka(&tekst))
    }

    fn zapisz(&self, sciezka: &Path, tresc: &str) -> Result<(), BladMobilny> {
        profiles_mobile_lib::zapisz(sciezka, tresc)
            .map(|_| ())
            .map_err(BladMobilny::Rdzen)
    }

    fn podsumowanie(&self) -> Result<String, BladMobilny> {
        Ok(profiles_mobile_lib::podsumowanie())
    }

    fn waga(&self, status: &str) -> Result<i64, BladMobilny> {
        profiles_mobile_lib::WAGA
            .iter()
            .find(|(k, _)| *k == status)
            .map(|(_, v)| *v)
            .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned())))
    }

    fn znak(&self, status: &str) -> Result<String, BladMobilny> {
        profiles_mobile_lib::ZNAK
            .iter()
            .find(|(k, _)| *k == status)
            .map(|(_, v)| (*v).to_owned())
            .ok_or_else(|| BladMobilny::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, status.to_owned())))
    }
}

#[derive(Debug, Clone)]
pub struct Build {
    pub rodzaj: String,
    pub sciezka: PathBuf,
    pub manifest: Option<Value>,
    pub plist: Value,
    pub prywatnosc: Option<Value>,
    pub sdk_prywatnosc: Vec<String>,
    pub biblioteki: Vec<Value>,
    pub js: Vec<u8>,
}

impl Build {
    pub(crate) fn nowy(rodzaj: String, sciezka: PathBuf) -> Self {
        Build {
            rodzaj,
            sciezka,
            manifest: None,
            plist: Value::Object(Map::new()),
            prywatnosc: None,
            sdk_prywatnosc: Vec::new(),
            biblioteki: Vec::new(),
            js: Vec::new(),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct Wynik {
    pub nr: i64,
    pub stan: String,
    pub dowod: String,
    pub poprawka: String,
}

impl Wynik {
    pub(crate) fn nowy(nr: i64, stan: &str, dowod: impl Into<String>, poprawka: impl Into<String>) -> Self {
        Wynik {
            nr,
            stan: stan.to_owned(),
            dowod: dowod.into(),
            poprawka: poprawka.into(),
        }
    }
}

#[derive(Debug, Clone)]
pub struct Kontekst {
    pub kat: PathBuf,
    pub siec: bool,
    pub builds: Vec<(String, Build)>,
    pub profil: Value,
    pub cfg: Value,
    pub app: Value,
    pub pkg: Value,
    pub deps: BTreeSet<String>,
    pub src: Vec<(String, String)>,
    pub importy: BTreeSet<String>,
    pub store: Value,
    pub apple_info: Value,
    pub apple_pl: Value,
    pub review: Value,
    pub sklep: PathBuf,
    pub google: Vec<(String, String)>,
    pub google_dir: PathBuf,
    pub potw: Value,
    pub funkcje: Value,
    pub firma: Value,
}

impl Kontekst {
    pub(crate) fn nowy<Z: Zaleznosci>(
        kat: &Path,
        siec: bool,
        builds: Vec<(String, Build)>,
        profil: Value,
        cfg: Value,
        z: &mut Z,
    ) -> Result<Self, Z::Blad> {
        let kat = system::pathlib(kat.as_os_str());
        let app = z.czytaj_json(&zlacz(&kat, "jarvo.app.json"))?;
        wymagaj_obiekt(&app, "get")?;
        let pkg = z.czytaj_json(&zlacz(&kat, "package.json"))?;
        wymagaj_obiekt(&pkg, "get")?;
        let mut deps = klucze_wartosci(pole(&pkg, "dependencies"));
        deps.extend(klucze_wartosci(pole(&pkg, "devDependencies")));

        let katalog_src = zlacz(&kat, "src");
        let mut src: Vec<(String, String)> = Vec::new();
        if katalog_src.exists() {
            let mut pliki = Vec::new();
            zbierz_pliki_rek(&katalog_src, &mut pliki)?;
            pliki.sort();
            for p in pliki {
                let rozszerzenie = p.extension().and_then(|e| e.to_str()).unwrap_or("");
                if !matches!(rozszerzenie, "ts" | "tsx" | "js" | "jsx") {
                    continue;
                }
                if !p.is_file() {
                    continue;
                }
                let wzgledna = wzgledna(&p, &kat)?;
                let klucz = jako_posix(&wzgledna);
                let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
                let tekst = String::from_utf8_lossy(&dane);
                let tresc = przenosne::nowe_linie(&tekst).into_owned();
                src.push((klucz, tresc));
            }
        }

        let mut importy = BTreeSet::new();
        for (_, t) in &src {
            for caps in IMPORTY.captures_iter(t) {
                if let Some(g) = caps.get(1) {
                    importy.insert(g.as_str().to_owned());
                }
            }
        }

        let store = z.czytaj_json(&zlacz(&kat, "store.config.json"))?;
        wymagaj_obiekt(&store, "get")?;
        let apple = match pole(&store, "apple") {
            Some(v) if prawda(v) => {
                wymagaj_obiekt(v, "get")?;
                v.clone()
            }
            _ => Value::Object(Map::new()),
        };
        let apple_info = match pole(&apple, "info") {
            Some(v) if prawda(v) => {
                wymagaj_obiekt(v, "get")?;
                v.clone()
            }
            _ => Value::Object(Map::new()),
        };
        let apple_pl = lub_pusty(pole(&apple_info, "pl-PL"));
        let review = lub_pusty(pole(&apple, "review"));
        let sklep = zlacz_wiele(&kat, &["out", "sklep"]);
        let google_dir = zlacz_wiele(&sklep, &["google", "pl-PL"]);
        let mut google = Vec::new();
        for (nazwa, _) in LIMITY_GOOGLE {
            let p = zlacz(&google_dir, nazwa);
            if p.exists() {
                let tresc = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10)?;
                google.push((nazwa.to_owned(), system::py_strip(&tresc).to_owned()));
            }
        }
        let potw = z.czytaj_json(&zlacz(&sklep, "potwierdzenia.json"))?;
        let funkcje = lub_pusty(pole(&app, "funkcje"));
        let firma = lub_pusty(pole(&app, "firma"));
        Ok(Kontekst {
            kat,
            siec,
            builds,
            profil,
            cfg,
            app,
            pkg,
            deps,
            src,
            importy,
            store,
            apple_info,
            apple_pl,
            review,
            sklep,
            google,
            google_dir,
            potw,
            funkcje,
            firma,
        })
    }

    pub(crate) fn build(&self, rodzaj: &str) -> Option<&Build> {
        self.builds.iter().find(|(k, _)| k == rodzaj).map(|(_, b)| b)
    }

    pub(crate) fn public(&self) -> Value {
        lub_pusty(pole(&self.cfg, "public"))
    }

    pub(crate) fn plist(&self) -> Value {
        if let Some(ipa) = self.build("ipa") {
            return ipa.plist.clone();
        }
        let intro = lub_pusty(pole(&self.cfg, "introspect"));
        let ios = lub_pusty(pole(&intro, "ios"));
        lub_pusty(pole(&ios, "infoPlist"))
    }

    pub(crate) fn uzywa(&self, modul: &str) -> bool {
        if self.deps.contains(modul) {
            return true;
        }
        let prefiks = format!("{modul}/");
        self.importy.iter().any(|i| i == modul || i.starts_with(&prefiks))
    }

    pub(crate) fn wtyczki(&self) -> Map<String, Value> {
        let public = self.public();
        let plugins = lub_pusta_lista(pole(&public, "plugins"));
        let mut out = Map::new();
        for w in plugins {
            let (n, pr) = match &w {
                Value::Array(a) => {
                    let n = a.first().cloned().unwrap_or(Value::Null);
                    let pr = if a.len() > 1 {
                        a[1].clone()
                    } else {
                        Value::Object(Map::new())
                    };
                    (n, pr)
                }
                inne => (inne.clone(), Value::Object(Map::new())),
            };
            let klucz = tekst(&n);
            let wartosc = if prawda(&pr) { pr } else { Value::Object(Map::new()) };
            out.insert(klucz, wartosc);
        }
        out
    }

    pub(crate) fn uprawnienia_android(&self) -> BTreeSet<String> {
        if let Some(aab) = self.build("aab")
            && let Some(manifest) = &aab.manifest
        {
            let mut out = BTreeSet::new();
            for e in znajdz(manifest, "uses-permission") {
                let nazwa = pole(e, "atrybuty")
                    .and_then(|a| pole(a, "name"))
                    .map(tekst)
                    .unwrap_or_default();
                out.insert(nazwa);
            }
            return out;
        }
        let intro = lub_pusty(pole(&self.cfg, "introspect"));
        let a = lub_pusty(pole(&intro, "android"));
        let mut out = klucze_wartosci(pole(&a, "permissions"));
        let blokowane = klucze_wartosci(pole(&a, "blockedPermissions"));
        for b in blokowane {
            out.remove(&b);
        }
        out
    }

    pub(crate) fn metadane_teksty(&self) -> Map<String, Value> {
        let mut out = Map::new();
        if let Some(m) = self.apple_pl.as_object() {
            for (k, v) in m {
                if let Value::String(s) = v {
                    out.insert(format!("apple.{k}"), Value::String(s.clone()));
                }
            }
            if let Some(Value::Array(lista)) = m.get("keywords") {
                let joined = lista.iter().map(tekst).collect::<Vec<_>>().join(", ");
                out.insert("apple.keywords".to_owned(), Value::String(joined));
            }
        }
        for (k, v) in &self.google {
            out.insert(format!("google.{k}"), Value::String(v.clone()));
        }
        out
    }
}

static NULL: Value = Value::Null;

static IMPORTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r#"(?:from|import|require\()\s*['"]([@\w./-]+)['"]"#).unwrap());

fn zbierz_pliki_rek(kat: &Path, wynik: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let wpisy = match fs::read_dir(kat) {
        Ok(w) => w,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(Blad::systemu(e, kat)),
    };
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, kat))?;
        let p = wpis.path();
        let typ = wpis.file_type().map_err(|e| Blad::systemu(e, &p))?;
        if typ.is_dir() {
            zbierz_pliki_rek(&p, wynik)?;
        } else {
            wynik.push(p);
        }
    }
    Ok(())
}

fn zbierz_pliki_z_rozszerzeniem(kat: &Path, rozszerzenie: &str) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    if kat.exists() {
        let _ = zbierz_pliki_rek(kat, &mut wynik);
    }
    wynik
        .into_iter()
        .filter(|p| p.extension().and_then(|e| e.to_str()) == Some(rozszerzenie))
        .collect()
}

pub(crate) fn znajdz<'a>(el: &'a Value, nazwa: &str) -> Vec<&'a Value> {
    fn rek<'a>(el: &'a Value, nazwa: &str, out: &mut Vec<&'a Value>) {
        if pole_tekst(el, "nazwa") == Some(nazwa) {
            out.push(el);
        }
        if let Some(dzieci) = pole(el, "dzieci").and_then(Value::as_array) {
            for d in dzieci {
                rek(d, nazwa, out);
            }
        }
    }
    let mut out = Vec::new();
    rek(el, nazwa, &mut out);
    out
}

enum Pole {
    Varint(u64),
    Bytes(Vec<u8>),
    Fixed32(u32),
    Fixed64(u64),
    Bool(bool),
}

impl Pole {
    fn jako_bajty(&self) -> Option<&[u8]> {
        match self {
            Pole::Bytes(b) => Some(b),
            _ => None,
        }
    }

    fn tekst_lower(&self) -> String {
        match self {
            Pole::Varint(n) => n.to_string(),
            Pole::Fixed32(n) => n.to_string(),
            Pole::Fixed64(n) => n.to_string(),
            Pole::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
            Pole::Bytes(b) => {
                let s = String::from_utf8_lossy(b);
                format!("b'{}'", s).to_lowercase()
            }
        }
    }
}

fn varint(b: &[u8], i: &mut usize) -> Result<u64, Blad> {
    let mut r: u64 = 0;
    let mut s: u32 = 0;
    loop {
        let x = *b
            .get(*i)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "protobuf: niepełne dane"))?;
        *i += 1;
        r |= u64::from(x & 0x7F) << s;
        s += 7;
        if x & 0x80 == 0 {
            return Ok(r);
        }
        if s >= 64 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "protobuf: za duży varint"));
        }
    }
}

fn pola(b: &[u8]) -> Result<Vec<(u64, u8, Pole)>, Blad> {
    let mut out = Vec::new();
    let mut i = 0usize;
    while i < b.len() {
        let k = varint(b, &mut i)?;
        let nr = k >> 3;
        let typ = (k & 7) as u8;
        let v = match typ {
            0 => Pole::Varint(varint(b, &mut i)?),
            2 => {
                let n = varint(b, &mut i)? as usize;
                let start = i.min(b.len());
                let end = i.saturating_add(n).min(b.len());
                let dane = b[start..end].to_vec();
                i = i.saturating_add(n);
                Pole::Bytes(dane)
            }
            5 => {
                let start = i.min(b.len());
                let end = i.saturating_add(4).min(b.len());
                let mut arr = [0u8; 4];
                arr[..end - start].copy_from_slice(&b[start..end]);
                i = i.saturating_add(4);
                Pole::Fixed32(u32::from_le_bytes(arr))
            }
            1 => {
                let start = i.min(b.len());
                let end = i.saturating_add(8).min(b.len());
                let mut arr = [0u8; 8];
                arr[..end - start].copy_from_slice(&b[start..end]);
                i = i.saturating_add(8);
                Pole::Fixed64(u64::from_le_bytes(arr))
            }
            inny => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("protobuf: nieobsługiwany typ {inny}"),
                ));
            }
        };
        out.push((nr, typ, v));
    }
    Ok(out)
}

fn dekoduj(b: &[u8]) -> Result<String, Blad> {
    String::from_utf8(b.to_vec()).map_err(|e| Blad::utf8(b, e.utf8_error()))
}

fn element_aab(b: &[u8]) -> Result<Value, Blad> {
    let mut nazwa = String::new();
    let mut atrybuty = Map::new();
    let mut dzieci = Vec::new();
    for (nr, _, v) in pola(b)? {
        match nr {
            3 => {
                if let Some(bytes) = v.jako_bajty() {
                    nazwa = dekoduj(bytes)?;
                }
            }
            4 => {
                if let Some(bytes) = v.jako_bajty() {
                    let mut anazwa = String::new();
                    let mut wartosc = String::new();
                    let mut prim: Option<Pole> = None;
                    for (anr, _, av) in pola(bytes)? {
                        match anr {
                            2 => {
                                if let Some(b) = av.jako_bajty() {
                                    anazwa = dekoduj(b)?;
                                }
                            }
                            3 => {
                                if let Some(b) = av.jako_bajty() {
                                    wartosc = dekoduj(b)?;
                                }
                            }
                            6 => {
                                if let Some(ab) = av.jako_bajty() {
                                    for (inr, _, iv) in pola(ab)? {
                                        if inr == 7
                                            && let Some(ib) = iv.jako_bajty()
                                        {
                                            for (pnr, _, pv) in pola(ib)? {
                                                if pnr == 8 {
                                                    prim = Some(Pole::Bool(prawda_pola(&pv)));
                                                } else {
                                                    prim = Some(pv);
                                                }
                                            }
                                        }
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    let wartosc = if !wartosc.is_empty() {
                        wartosc
                    } else {
                        match prim {
                            Some(p) => p.tekst_lower(),
                            None => String::new(),
                        }
                    };
                    atrybuty.insert(anazwa, Value::String(wartosc));
                }
            }
            5 => {
                if let Some(bytes) = v.jako_bajty() {
                    for (cnr, _, cv) in pola(bytes)? {
                        if cnr == 1
                            && let Some(cb) = cv.jako_bajty()
                        {
                            dzieci.push(element_aab(cb)?);
                        }
                    }
                }
            }
            _ => {}
        }
    }
    Ok(obiekt(vec![
        ("nazwa", Value::String(nazwa)),
        ("atrybuty", Value::Object(atrybuty)),
        ("dzieci", Value::Array(dzieci)),
    ]))
}

pub(crate) fn manifest_aab(dane: &[u8]) -> Result<Value, Blad> {
    for (nr, _, v) in pola(dane)? {
        if nr == 1
            && let Some(bytes) = v.jako_bajty()
        {
            return element_aab(bytes);
        }
    }
    Err(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        "manifest AAB bez elementu głównego",
    ))
}

fn czytaj_int(dane: &[u8], o: usize, n: usize, little: bool) -> u64 {
    if o >= dane.len() {
        return 0;
    }
    let koniec = (o + n).min(dane.len());
    let mut arr = [0u8; 8];
    let dlugosc = koniec - o;
    arr[..dlugosc].copy_from_slice(&dane[o..koniec]);
    if little {
        u64::from_le_bytes(arr)
    } else {
        let mut arr_be = [0u8; 8];
        arr_be[8 - dlugosc..].copy_from_slice(&dane[o..koniec]);
        u64::from_be_bytes(arr_be)
    }
}

pub(crate) fn elf_wyrownanie(dane: &[u8]) -> Option<(u8, u64)> {
    if dane.get(..4) != Some(b"\x7fELF") {
        return None;
    }
    let bity = if dane.get(4) == Some(&2) { 64 } else { 32 };
    let little = dane.get(5) == Some(&1);
    let (phoff, phentsize, phnum) = if bity == 64 {
        (
            czytaj_int(dane, 32, 8, little),
            czytaj_int(dane, 54, 2, little),
            czytaj_int(dane, 56, 2, little),
        )
    } else {
        (
            czytaj_int(dane, 28, 4, little),
            czytaj_int(dane, 42, 2, little),
            czytaj_int(dane, 44, 2, little),
        )
    };
    let mut najm: Option<u64> = None;
    for k in 0..phnum {
        let o = phoff.saturating_add(k.saturating_mul(phentsize)) as usize;
        if czytaj_int(dane, o, 4, little) != 1 {
            continue;
        }
        let align = if bity == 64 {
            czytaj_int(dane, o.saturating_add(48), 8, little)
        } else {
            czytaj_int(dane, o.saturating_add(28), 4, little)
        };
        najm = Some(match najm {
            Some(x) => x.min(align),
            None => align,
        });
    }
    Some((bity, najm.unwrap_or(0)))
}

fn badzip(e: impl std::fmt::Display) -> Blad {
    Blad::komunikat(Rodzaj::BadZip, e.to_string())
}

fn odczytaj_plik_zip(z: &mut zip::ZipArchive<File>, nazwa: &str) -> Result<Vec<u8>, Blad> {
    let mut f = z
        .by_name(nazwa)
        .map_err(|_| Blad::komunikat(Rodzaj::BrakKlucza, nazwa.to_owned()))?;
    let mut dane = Vec::new();
    f.read_to_end(&mut dane).map_err(badzip)?;
    Ok(dane)
}

fn extra_len_lokalnego_naglowka(p: &Path, header_start: u64) -> Result<usize, Blad> {
    let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    plik.seek(SeekFrom::Start(header_start))
        .map_err(|e| Blad::systemu(e, p))?;
    let mut naglowek = [0u8; 30];
    plik.read_exact(&mut naglowek).map_err(|e| Blad::systemu(e, p))?;
    Ok(u16::from_le_bytes([naglowek[28], naglowek[29]]) as usize)
}

pub(crate) fn czytaj_build(p: &Path) -> Result<Build, Blad> {
    let nazwa = nazwa_path(p);
    let rodzaj = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    let mut z = zip::ZipArchive::new(plik).map_err(badzip)?;
    let nazwy: Vec<String> = z
        .file_names()
        .map(|n| n.map(|n| n.into_owned()).map_err(badzip))
        .collect::<Result<_, _>>()?;
    let mut b = Build::nowy(rodzaj.clone(), p.to_path_buf());
    if rodzaj == "aab" {
        let dane = odczytaj_plik_zip(&mut z, "base/manifest/AndroidManifest.xml")?;
        b.manifest = Some(manifest_aab(&dane)?);
    }
    if rodzaj == "aab" || rodzaj == "apk" {
        for i in 0..z.len() {
            let (filename, compression, header_start) = {
                let f = z.by_index(i).map_err(badzip)?;
                (
                    f.name().map_err(badzip)?.into_owned(),
                    f.compression(),
                    f.header_start(),
                )
            };
            if !filename.ends_with(".so") || !format!("/{filename}").contains("/lib/") {
                continue;
            }
            let czesci: Vec<&str> = filename.split('/').collect();
            let abi = czesci
                .iter()
                .position(|c| *c == "lib")
                .and_then(|idx| czesci.get(idx + 1))
                .copied()
                .unwrap_or("?")
                .to_owned();
            let naglowek = {
                let mut f = z.by_index(i).map_err(badzip)?;
                let mut buf = vec![0u8; 4096];
                let mut n = 0usize;
                while n < buf.len() {
                    let r = f.read(&mut buf[n..]).map_err(badzip)?;
                    if r == 0 {
                        break;
                    }
                    n += r;
                }
                buf.truncate(n);
                buf
            };
            let Some((bity, align)) = elf_wyrownanie(&naglowek) else {
                continue;
            };
            let mut zip_ok = true;
            if rodzaj == "apk" && compression == zip::CompressionMethod::Stored {
                let extra = extra_len_lokalnego_naglowka(p, header_start)?;
                let start = header_start + 30 + filename.len() as u64 + extra as u64;
                zip_ok = start.is_multiple_of(16384);
            }
            b.biblioteki.push(obiekt(vec![
                ("plik", Value::String(filename)),
                ("abi", Value::String(abi)),
                ("bity", Value::Number(bity.into())),
                ("align", Value::Number(align.into())),
                ("zip_ok", Value::Bool(zip_ok)),
            ]));
        }
        if let Some(bundle) = nazwy.iter().find(|n| n.ends_with("index.android.bundle")) {
            b.js = odczytaj_plik_zip(&mut z, bundle)?;
        }
    }
    if rodzaj == "ipa" {
        static INFO_PLIST: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Payload/[^/]+\.app/Info\.plist$").unwrap());
        let app = nazwy
            .iter()
            .find(|n| INFO_PLIST.is_match(n))
            .and_then(|n| n.rsplit_once('/').map(|(a, _)| a.to_owned()));
        let Some(app) = app else {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("{nazwa}: brak Payload/*.app/Info.plist"),
            ));
        };
        let plist = odczytaj_plik_zip(&mut z, &format!("{app}/Info.plist"))?;
        b.plist = wczytaj_plist(&plist)?;
        let prywatnosc_nazwa = format!("{app}/PrivacyInfo.xcprivacy");
        if nazwy.iter().any(|n| n == &prywatnosc_nazwa) {
            let dane = odczytaj_plik_zip(&mut z, &prywatnosc_nazwa)?;
            b.prywatnosc = Some(wczytaj_plist(&dane)?);
        }
        let mut sdk: BTreeSet<String> = BTreeSet::new();
        for n in &nazwy {
            if n.ends_with("PrivacyInfo.xcprivacy") && n.matches('/').count() > 2 {
                let czesci: Vec<&str> = n.split('/').collect();
                if czesci.len() >= 2 {
                    sdk.insert(czesci[czesci.len() - 2].to_owned());
                }
            }
        }
        b.sdk_prywatnosc = sdk.into_iter().collect();
        let js_nazwa = format!("{app}/main.jsbundle");
        if nazwy.iter().any(|n| n == &js_nazwa) {
            b.js = odczytaj_plik_zip(&mut z, &js_nazwa)?;
        }
    }
    Ok(b)
}

fn czytaj_bajty_plist(dane: &[u8], o: usize, n: usize) -> Result<&[u8], Blad> {
    dane.get(o..o.saturating_add(n))
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: niepełne dane"))
}

fn plist_int_z_bajtow(b: &[u8]) -> i128 {
    let mut v: i128 = 0;
    for &x in b {
        v = (v << 8) | i128::from(x);
    }
    v
}

fn plist_odczyt_obiekt(
    dane: &[u8],
    offsety: &[usize],
    ref_size: usize,
    nr: usize,
    glebokosc: usize,
) -> Result<Value, Blad> {
    if glebokosc > 128 || nr >= offsety.len() {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły obiekt"));
    }
    let offs = offsety[nr];
    let marker = *dane
        .get(offs)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: poza danymi"))?;
    let typ = marker >> 4;
    let niski = (marker & 0x0f) as usize;
    let mut pos = offs + 1;
    let mut dlugosc = niski;
    if niski == 0x0f {
        let m = *dane
            .get(pos)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: brak długości"))?;
        pos += 1;
        let rozmiar = 1usize << (m & 0x0f);
        let bajty = czytaj_bajty_plist(dane, pos, rozmiar)?;
        pos += rozmiar;
        dlugosc = plist_int_z_bajtow(bajty).max(0) as usize;
    }
    match typ {
        0x0 => match marker {
            0x08 => Ok(Value::Bool(false)),
            0x09 => Ok(Value::Bool(true)),
            _ => Ok(Value::Null),
        },
        0x1 => {
            let rozmiar = 1usize << niski;
            let bajty = czytaj_bajty_plist(dane, pos, rozmiar)?;
            let v = plist_int_z_bajtow(bajty);
            Ok(Value::Number(serde_json::Number::from(v as i64)))
        }
        0x2 => {
            let bajty = czytaj_bajty_plist(dane, pos, 1 << niski)?;
            let f = if niski == 2 {
                f64::from(f32::from_be_bytes([bajty[0], bajty[1], bajty[2], bajty[3]]))
            } else if niski == 3 {
                f64::from_be_bytes([
                    bajty[0], bajty[1], bajty[2], bajty[3], bajty[4], bajty[5], bajty[6], bajty[7],
                ])
            } else {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły typ real"));
            };
            Ok(serde_json::Number::from_f64(f)
                .map(Value::Number)
                .unwrap_or(Value::Null))
        }
        0x3 => {
            let bajty = czytaj_bajty_plist(dane, pos, 8)?;
            let f = f64::from_be_bytes([
                bajty[0], bajty[1], bajty[2], bajty[3], bajty[4], bajty[5], bajty[6], bajty[7],
            ]);
            Ok(Value::String(f.to_string()))
        }
        0x4 => {
            let bajty = czytaj_bajty_plist(dane, pos, dlugosc)?;
            Ok(Value::Array(bajty.iter().map(|b| Value::Number((*b).into())).collect()))
        }
        0x5 => {
            let bajty = czytaj_bajty_plist(dane, pos, dlugosc)?;
            let s = std::str::from_utf8(bajty)
                .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły napis ASCII"))?;
            Ok(Value::String(s.to_owned()))
        }
        0x6 => {
            let bajty = czytaj_bajty_plist(dane, pos, dlugosc.saturating_mul(2))?;
            let mut u16s = Vec::with_capacity(dlugosc);
            for pair in bajty.as_chunks::<2>().0 {
                u16s.push(u16::from_be_bytes(*pair));
            }
            let s = String::from_utf16(&u16s)
                .map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły napis UTF-16"))?;
            Ok(Value::String(s))
        }
        0x8 => {
            let rozmiar = niski + 1;
            let bajty = czytaj_bajty_plist(dane, pos, rozmiar)?;
            let v = plist_int_z_bajtow(bajty);
            Ok(Value::Number(serde_json::Number::from(v as i64)))
        }
        0xA | 0xC => {
            let mut arr = Vec::new();
            for i in 0..dlugosc {
                let r = czytaj_bajty_plist(dane, pos + i * ref_size, ref_size)?;
                let idx = plist_int_z_bajtow(r).max(0) as usize;
                arr.push(plist_odczyt_obiekt(dane, offsety, ref_size, idx, glebokosc + 1)?);
            }
            Ok(Value::Array(arr))
        }
        0xD => {
            let mut klucze = Vec::with_capacity(dlugosc);
            for i in 0..dlugosc {
                let r = czytaj_bajty_plist(dane, pos + i * ref_size, ref_size)?;
                let idx = plist_int_z_bajtow(r).max(0) as usize;
                let k = plist_odczyt_obiekt(dane, offsety, ref_size, idx, glebokosc + 1)?;
                let klucz = match k {
                    Value::String(s) => s,
                    _ => return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: klucz nie jest napisem")),
                };
                klucze.push(klucz);
            }
            let mut mapa = Map::new();
            let start_wart = pos + dlugosc * ref_size;
            for (i, klucz) in klucze.into_iter().enumerate() {
                let r = czytaj_bajty_plist(dane, start_wart + i * ref_size, ref_size)?;
                let idx = plist_int_z_bajtow(r).max(0) as usize;
                let v = plist_odczyt_obiekt(dane, offsety, ref_size, idx, glebokosc + 1)?;
                mapa.insert(klucz, v);
            }
            Ok(Value::Object(mapa))
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("plist: nieobsługiwany typ {typ}"),
        )),
    }
}

fn plist_odczyt_binarny(dane: &[u8]) -> Result<Value, Blad> {
    if dane.len() < 40 {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zbyt krótki plik"));
    }
    let trailer = &dane[dane.len() - 32..];
    let offset_size = trailer[6] as usize;
    let ref_size = trailer[7] as usize;
    if offset_size == 0 || offset_size > 8 || ref_size == 0 || ref_size > 8 {
        return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: złe rozmiary"));
    }
    let num_objects = plist_int_z_bajtow(&trailer[8..16]) as usize;
    let top_object = plist_int_z_bajtow(&trailer[16..24]) as usize;
    let offset_table = plist_int_z_bajtow(&trailer[24..32]) as usize;
    let mut offsety = Vec::with_capacity(num_objects);
    for i in 0..num_objects {
        let o = offset_table + i * offset_size;
        let b = czytaj_bajty_plist(dane, o, offset_size)?;
        offsety.push(plist_int_z_bajtow(b) as usize);
    }
    plist_odczyt_obiekt(dane, &offsety, ref_size, top_object, 0)
}

pub(crate) fn wczytaj_plist(dane: &[u8]) -> Result<Value, Blad> {
    if dane.starts_with(b"bplist00") {
        plist_odczyt_binarny(dane)
    } else {
        plist_xml(dane)
    }
}

fn plist_xml(dane: &[u8]) -> Result<Value, Blad> {
    let tekst = std::str::from_utf8(dane).map_err(|e| Blad::utf8(dane, e))?;
    let mut p = Xml { s: tekst, i: 0 };
    p.pominij();
    while p.s[p.i..].starts_with("<?") || p.s[p.i..].starts_with("<!--") || p.s[p.i..].starts_with("<!DOCTYPE") {
        if p.s[p.i..].starts_with("<?") {
            if let Some(k) = p.s[p.i..].find("?>") {
                p.i += k + 2;
            } else {
                break;
            }
        } else if p.s[p.i..].starts_with("<!--") {
            if let Some(k) = p.s[p.i..].find("-->") {
                p.i += k + 3;
            } else {
                break;
            }
        } else if let Some(k) = p.s[p.i..].find('>') {
            p.i += k + 1;
        } else {
            break;
        }
        p.pominij();
    }
    let (_, wartosc) = p.element()?;
    Ok(wartosc)
}

struct Xml<'a> {
    s: &'a str,
    i: usize,
}

impl Xml<'_> {
    fn pominij(&mut self) {
        while self.i < self.s.len() && self.s.as_bytes()[self.i].is_ascii_whitespace() {
            self.i += 1;
        }
    }

    fn czytaj_do<'a>(&'a mut self, koniec: &str) -> Option<&'a str> {
        let reszta = &self.s[self.i..];
        let pos = reszta.find(koniec)?;
        let out = &reszta[..pos];
        self.i += pos + koniec.len();
        Some(out)
    }

    fn element(&mut self) -> Result<(String, Value), Blad> {
        self.pominij();
        if !self.s[self.i..].starts_with('<') {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: brak elementu"));
        }
        self.i += 1;
        let koniec = self.s[self.i..]
            .find(|c: char| c.is_ascii_whitespace() || c == '>' || c == '/')
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły tag"))?;
        let nazwa = self.s[self.i..self.i + koniec].to_owned();
        self.i += koniec;
        self.pominij();
        let samozamkniety = if self.s[self.i..].starts_with('/') {
            self.i += 1;
            if !self.s[self.i..].starts_with('>') {
                return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zły tag"));
            }
            self.i += 1;
            true
        } else {
            if self.s[self.i..].starts_with('>') {
                self.i += 1;
            } else {
                while self.i < self.s.len() && !self.s[self.i..].starts_with('>') {
                    self.i += 1;
                }
                if self.s[self.i..].starts_with('>') {
                    self.i += 1;
                }
            }
            false
        };
        let wartosc = match nazwa.as_str() {
            "dict" => {
                let mut mapa = Map::new();
                if !samozamkniety {
                    loop {
                        self.pominij();
                        if self.s[self.i..].starts_with("</dict>") {
                            self.i += "</dict>".len();
                            break;
                        }
                        let (k, _) = self.element()?;
                        let (_, v) = self.element()?;
                        mapa.insert(k, v);
                    }
                }
                Value::Object(mapa)
            }
            "array" => {
                let mut lista = Vec::new();
                if !samozamkniety {
                    loop {
                        self.pominij();
                        if self.s[self.i..].starts_with("</array>") {
                            self.i += "</array>".len();
                            break;
                        }
                        let (_, v) = self.element()?;
                        lista.push(v);
                    }
                }
                Value::Array(lista)
            }
            "string" | "key" | "date" | "data" => {
                let tresc = if samozamkniety {
                    String::new()
                } else {
                    let koniec_tag = format!("</{nazwa}>");
                    let raw = self
                        .czytaj_do(&koniec_tag)
                        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: brak końca napisu"))?;
                    odkoduj_encje(raw)
                };
                if nazwa == "key" {
                    return Ok((tresc, Value::Null));
                }
                Value::String(tresc)
            }
            "integer" | "real" => {
                let tresc = if samozamkniety {
                    String::new()
                } else {
                    let koniec_tag = format!("</{nazwa}>");
                    let raw = self
                        .czytaj_do(&koniec_tag)
                        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: brak liczby"))?;
                    odkoduj_encje(raw)
                };
                if nazwa == "integer" {
                    let v = json::parsuj::<i64>(&tresc)
                        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zła liczba"))?;
                    Value::Number(v.into())
                } else {
                    let f = json::parsuj::<f64>(&tresc)
                        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "plist: zła liczba"))?;
                    serde_json::Number::from_f64(f)
                        .map(Value::Number)
                        .unwrap_or(Value::Null)
                }
            }
            "true" => {
                if !samozamkniety {
                    let _ = self.czytaj_do("</true>");
                }
                Value::Bool(true)
            }
            "false" => {
                if !samozamkniety {
                    let _ = self.czytaj_do("</false>");
                }
                Value::Bool(false)
            }
            "plist" => {
                if samozamkniety {
                    Value::Null
                } else {
                    let (_, v) = self.element()?;
                    self.pominij();
                    if self.s[self.i..].starts_with("</plist>") {
                        self.i += "</plist>".len();
                    }
                    v
                }
            }
            inny => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("plist: nieznany element {inny}"),
                ));
            }
        };
        Ok((nazwa, wartosc))
    }
}

fn odkoduj_encje(s: &str) -> String {
    s.replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&quot;", "\"")
        .replace("&apos;", "'")
        .replace("&amp;", "&")
}

pub(crate) fn znajdz_buildy(
    kat: &Path,
    aab: Option<&Path>,
    ipa: Option<&Path>,
    apk: Option<&Path>,
) -> Result<Vec<(String, Build)>, Blad> {
    let mut out = Vec::new();
    let katalog = zlacz_wiele(kat, &["out", "build"]);
    for (rodzaj, jawny) in [("aab", aab), ("ipa", ipa), ("apk", apk)] {
        let p: Option<PathBuf> = if let Some(j) = jawny {
            Some(j.to_path_buf())
        } else if katalog.exists() {
            let mut najlepszy: Option<(PathBuf, std::time::SystemTime)> = None;
            if let Ok(wpisy) = fs::read_dir(&katalog) {
                for wpis in wpisy.flatten() {
                    let p = wpis.path();
                    if p.extension().and_then(|e| e.to_str()).map(str::to_lowercase) != Some(rodzaj.to_owned()) {
                        continue;
                    }
                    let Ok(meta) = p.metadata() else { continue };
                    let Ok(mtime) = meta.modified() else { continue };
                    if najlepszy.as_ref().is_none_or(|(_, m)| mtime > *m) {
                        najlepszy = Some((p, mtime));
                    }
                }
            }
            najlepszy.map(|(p, _)| p)
        } else {
            None
        };
        if let Some(p) = p {
            out.push((rodzaj.to_owned(), czytaj_build(&p)?));
        }
    }
    Ok(out)
}

pub(crate) fn wczytaj_profil<Z: Zaleznosci>(kat: &Path, sciezka: Option<&str>, z: &mut Z) -> Result<Value, Z::Blad> {
    let kandydaci: Vec<PathBuf> = match sciezka {
        Some(s) if !s.is_empty() => vec![PathBuf::from(s)],
        _ => vec![
            zlacz_wiele(kat, &["out", "zgodnosc.yaml"]),
            zlacz(&rodzic_pathlib(kat), "zgodnosc.yaml"),
        ],
    };
    for p in kandydaci {
        if p.exists() {
            return z.zgodnosc_wczytaj(&p);
        }
    }
    Ok(Value::Object(Map::new()))
}

fn obraz_pole<'a>(i: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    wymagaj(i, klucz)
}

fn obraz_i64(i: &Value, klucz: &str) -> Result<i64, Blad> {
    jako_i64(obraz_pole(i, klucz)?)
}

fn obraz_bool(i: &Value, klucz: &str) -> Result<bool, Blad> {
    Ok(prawda(obraz_pole(i, klucz)?))
}

fn obraz_typ(i: &Value) -> Result<String, Blad> {
    Ok(tekst(obraz_pole(i, "typ")?))
}

fn obraz_obraz(kat: &Path) -> Vec<PathBuf> {
    if !kat.exists() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Ok(wpisy) = fs::read_dir(kat) {
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
            if matches!(ext.as_str(), "png" | "jpg" | "jpeg") {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn pierwsze_ekrany(ctx: &Kontekst) -> Vec<(String, String)> {
    let wybrane = [
        "src/app/_layout.tsx",
        "src/app/(tabs)/_layout.tsx",
        "src/app/(tabs)/index.tsx",
        "src/app/index.tsx",
    ];
    ctx.src
        .iter()
        .filter(|(r, _)| wybrane.contains(&r.as_str()))
        .cloned()
        .collect()
}

fn klucze_modulow<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Vec<(String, Vec<String>)>, Z::Blad> {
    let uprawnienia = z.zgodnosc_uprawnienia()?;
    let mut out: Vec<(String, Vec<String>)> = Vec::new();
    let plist = ctx.plist();
    if let Some(mapa) = uprawnienia.as_object() {
        for (u, d) in mapa {
            let ios_val = wymagaj(d, "ios")?;
            if !prawda(ios_val) {
                continue;
            }
            let modul_val = wymagaj(d, "modul")?;
            let modul = tekst(modul_val);
            if !ctx.uzywa(&modul) {
                continue;
            }
            if u == "lokalizacja-w-tle" && pole(&plist, "UIBackgroundModes").is_none() {
                continue;
            }
            let ios = tekst(ios_val);
            if let Some((_, lista)) = out.iter_mut().find(|(m, _)| m.as_str() == modul.as_str()) {
                lista.push(ios);
            } else {
                out.push((modul, vec![ios]));
            }
        }
    }
    Ok(out)
}

fn klucze_android_moduly(krotka: &str) -> Option<&'static [&'static str]> {
    ANDROID_MODULY.iter().find(|(k, _)| *k == krotka).map(|(_, v)| *v)
}

fn deklarowane(krotka: &str) -> Option<&'static str> {
    DEKLAROWANE.iter().find(|(k, _)| *k == krotka).map(|(_, v)| *v)
}

fn tryby_tla(tryb: &str) -> Option<&'static [&'static str]> {
    TRYBY_TLA.iter().find(|(k, _)| *k == tryb).map(|(_, v)| *v)
}

fn min_ios<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<String, Z::Blad> {
    let pod = zlacz_wiele(&ctx.kat, &["node_modules", "expo", "Expo.podspec"]);
    if pod.exists() {
        let dane = fs::read(&pod).map_err(|e| Blad::systemu(e, &pod))?;
        let tekst = String::from_utf8_lossy(&dane);
        static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r":ios\s*=>\s*'([\d.]+)'").unwrap());
        if let Some(m) = WZOR.captures(&tekst)
            && let Some(g) = m.get(1)
        {
            return Ok(g.as_str().to_owned());
        }
    }
    Ok(MIN_IOS_DOMYSLNE.to_owned())
}

fn target_sdk_szablon(ctx: &Kontekst) -> Result<Option<i64>, Blad> {
    let toml = zlacz_wiele(
        &ctx.kat,
        &["node_modules", "react-native", "gradle", "libs.versions.toml"],
    );
    if !toml.exists() {
        return Ok(None);
    }
    let dane = fs::read(&toml).map_err(|e| Blad::systemu(e, &toml))?;
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"(?m)^targetSdk\s*=\s*"(\d+)""#).unwrap());
    if let Some(m) = WZOR.captures(tekst)
        && let Some(g) = m.get(1)
        && let Ok(v) = g.as_str().parse::<i64>()
    {
        return Ok(Some(v));
    }
    Ok(None)
}

fn semver(v: &str) -> Vec<i64> {
    static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").unwrap());
    let mut out: Vec<i64> = WZOR
        .find_iter(v)
        .take(3)
        .filter_map(|m| json::parsuj::<i64>(m.as_str()))
        .collect();
    if out.is_empty() {
        out.push(0);
    }
    out
}

fn publiczny(url: &str) -> String {
    if !url.starts_with("https://") {
        return format!("{url}: nie HTTPS");
    }
    if LOKALNE.is_match(url) {
        return format!("{url}: adres lokalny albo testowy");
    }
    String::new()
}

pub(crate) fn p3<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let branza = match pole(&ctx.profil, "branza") {
        Some(v) if prawda(v) => tekst(v),
        _ => "zwykla".to_owned(),
    };
    if branza == "zwykla" {
        let dowod = if prawda(&ctx.profil) {
            "branża zwykła (profil zgodności)"
        } else {
            "brak profilu zgodności: przyjęta branża zwykła"
        };
        return Ok(Wynik::nowy(3, "ok", dowod, ""));
    }
    Ok(Wynik::nowy(
        3,
        "?",
        format!("branża {branza}: konto Apple organizacji i dokumenty w notatkach dla recenzenta"),
        "potwierdź, że wysyła podmiot prawny z licencją; dokumenty w załączniku App Review",
    ))
}

pub(crate) fn p4<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let public = ctx.public();
    let ios_el = lub_pusty(pole(&public, "ios"));
    let android_el = lub_pusty(pole(&public, "android"));
    let mut ios = tekst_lub_pusty(pole(&ios_el, "bundleIdentifier"));
    let mut android = tekst_lub_pusty(pole(&android_el, "package"));
    if let Some(aab) = ctx.build("aab")
        && let Some(manifest) = &aab.manifest
        && let Some(a) = pole(manifest, "atrybuty")
        && let Some(v) = pole(a, "package")
        && prawda(v)
    {
        android = tekst(v);
    }
    if let Some(ipa) = ctx.build("ipa")
        && let Some(v) = pole(&ipa.plist, "CFBundleIdentifier")
        && prawda(v)
    {
        ios = tekst(v);
    }
    let mut zle = Vec::new();
    for (nazwa, v) in [("iOS", ios.as_str()), ("Android", android.as_str())] {
        if v.is_empty() {
            zle.push(format!("{nazwa}: brak identyfikatora"));
            continue;
        }
        static ID: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"(?i)^(?:[a-z][a-z0-9]*(\.[a-z][a-z0-9_]*){2,})$").unwrap());
        if !ID.is_match(v) {
            zle.push(format!(
                "{nazwa}: {} nie jest odwrotną domeną (np. pl.firma.app)",
                system::repr_napisu(v)
            ));
        } else if PRZYKLADOWE_ID.is_match(v) || SZABLON.contains(&v) {
            zle.push(format!(
                "{nazwa}: {} to identyfikator przykładowy albo z szablonu",
                system::repr_napisu(v)
            ));
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            4,
            "blad",
            zle.join("; "),
            "ustaw bundle w out/aplikacja.yaml (odwrotna domena firmy) i `jarvo skrypt aplikacja ustaw`; po pierwszym wgraniu zmiana jest niemożliwa",
        ));
    }
    Ok(Wynik::nowy(4, "ok", format!("iOS {ios}, Android {android}"), ""))
}

pub(crate) fn p5<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let public = ctx.public();
    let wersja_val = match pole(&public, "version") {
        Some(v) if prawda(v) => v.clone(),
        _ => pole(&ctx.app, "wersja")
            .cloned()
            .unwrap_or(Value::String(String::new())),
    };
    let wersja = tekst_lub_pusty(Some(&wersja_val));
    let eas = z.czytaj_json(&zlacz(&ctx.kat, "eas.json"))?;
    let eas_mapa = wymagaj_obiekt(&eas, "get")?;
    let cli = lub_pusty(eas_mapa.get("cli"));
    let zrodlo = pole(&cli, "appVersionSource").cloned().unwrap_or(Value::Null);
    let build = lub_pusty(eas_mapa.get("build"));
    let prod = lub_pusty(pole(&build, "production"));
    let auto = pole(&prod, "autoIncrement").cloned().unwrap_or(Value::Null);
    let mut dowody = vec![format!("wersja {wersja}")];
    let mut zle = Vec::new();
    if zrodlo != Value::String("remote".into()) || !prawda(&auto) {
        zle.push(
            "eas.json: numery buildów nie rosną same (cli.appVersionSource=remote i build.production.autoIncrement)"
                .to_owned(),
        );
    } else {
        dowody.push("buildy numeruje EAS (remote, autoIncrement)".to_owned());
    }
    let ios_el = lub_pusty(pole(&public, "ios"));
    let bundle = pole(&ios_el, "bundleIdentifier").cloned().unwrap_or(Value::Null);
    if ctx.siec && prawda(&bundle) {
        let bundle_s = tekst(&bundle);
        let url = format!("https://itunes.apple.com/lookup?bundleId={bundle_s}&country=pl");
        match z.json_z(&url, 1)? {
            WynikJsonZ::BladPolaczenia => {}
            WynikJsonZ::Wartosc(d) => {
                let wyniki = match pole(&d, "results") {
                    Some(v) if prawda(v) => v.clone(),
                    _ => Value::Array(Vec::new()),
                };
                if let Value::Array(lista) = &wyniki {
                    if let Some(first) = lista.first() {
                        let w_sklepie = tekst_lub_pusty(pole(first, "version"));
                        dowody.push(format!("App Store: {w_sklepie}"));
                        if semver(&wersja) <= semver(&w_sklepie) {
                            zle.push(format!("wersja {wersja} nie jest wyższa niż w App Store ({w_sklepie})"));
                        }
                    } else {
                        dowody.push("App Store: aplikacji jeszcze nie ma (pierwsze wydanie)".to_owned());
                    }
                }
            }
        }
    }
    if !wersja_ok(&wersja) {
        zle.push(format!("wersja {} nie ma postaci X.Y.Z", system::repr_napisu(&wersja)));
    }
    if !zle.is_empty() {
        let mut razem = zle;
        razem.extend(dowody);
        return Ok(Wynik::nowy(
            5,
            "blad",
            razem.join("; "),
            "podnieś `wersja` w aplikacja.yaml; numery buildów zostaw EAS",
        ));
    }
    Ok(Wynik::nowy(5, "ok", dowody.join("; "), ""))
}

fn wersja_ok(v: &str) -> bool {
    static WZOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\d+\.\d+\.\d+$").unwrap());
    WZOR.is_match(v)
}

pub(crate) fn p6<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut dowody = Vec::new();
    let mut zle = Vec::new();
    let mut nie_wiem = Vec::new();
    let wtyczki = ctx.wtyczki();
    let bp = wtyczki
        .get("expo-build-properties")
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let mut target: Option<Value> = None;
    if let Some(aab) = ctx.build("aab")
        && let Some(manifest) = &aab.manifest
    {
        let sdk = znajdz(manifest, "uses-sdk");
        let wartosc = match sdk.first() {
            Some(first) => match pole(first, "atrybuty").and_then(|a| pole(a, "targetSdkVersion")) {
                Some(v) if prawda(v) => v.clone(),
                _ => Value::Number(0.into()),
            },
            None => Value::Number(0.into()),
        };
        let t = jako_i64(&wartosc)?;
        dowody.push(format!("AAB targetSdkVersion {t}"));
        target = Some(Value::Number(t.into()));
    }
    if target.is_none() {
        let bp_android = lub_pusty(pole(&bp, "android"));
        let z_konfiguracji = pole(&bp_android, "targetSdkVersion").filter(|v| prawda(v)).cloned();
        target = match z_konfiguracji {
            Some(v) => Some(v),
            None => target_sdk_szablon(ctx)?.map(|v| Value::Number(v.into())),
        };
        match &target {
            Some(t) if prawda(t) => dowody.push(format!("targetSdkVersion {} (konfiguracja / React Native)", tekst(t))),
            _ => nie_wiem.push("targetSdkVersion nieznany (brak AAB i node_modules)".to_owned()),
        }
    }
    if let Some(t) = &target
        && prawda(t)
    {
        let liczba = jako_i64(t)?;
        if liczba < TARGET_SDK_MIN {
            zle.push(format!(
                "targetSdkVersion {} < {TARGET_SDK_MIN} (Google: nowe aplikacje i aktualizacje od 31.08.2026)",
                tekst(t)
            ));
        }
    }
    let bp_ios = lub_pusty(pole(&bp, "ios"));
    let mut min_ios_val = pole(&bp_ios, "deploymentTarget").filter(|v| prawda(v)).cloned();
    if min_ios_val.is_none() {
        min_ios_val = Some(Value::String(min_ios(ctx, z)?));
    }
    if let Some(ipa) = ctx.build("ipa") {
        let xcode_val = pole(&ipa.plist, "DTXcode").cloned().unwrap_or(Value::Null);
        let xcode = if prawda(&xcode_val) {
            tekst(&xcode_val)
        } else {
            String::new()
        };
        let minimum = pole(&ipa.plist, "MinimumOSVersion")
            .map(tekst)
            .unwrap_or_else(|| "?".to_owned());
        dowody.push(format!(
            "IPA: Xcode {}, iOS od {minimum}",
            if xcode.is_empty() { "?" } else { xcode.as_str() }
        ));
        let xcode_int = if xcode.is_empty() {
            0
        } else {
            let pierwsze2: String = xcode.chars().take(2).collect();
            if pierwsze2.is_empty() {
                0
            } else {
                json::parsuj::<i64>(&pierwsze2).ok_or_else(|| {
                    Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "invalid literal for int() with base 10: {}",
                            system::repr_napisu(&pierwsze2)
                        ),
                    )
                })?
            }
        };
        if xcode.is_empty() || xcode_int < 26 {
            zle.push(format!(
                "IPA zbudowane Xcode {} (< 26, wymóg Apple od 28.04.2026)",
                if xcode.is_empty() { "?" } else { xcode.as_str() }
            ));
        }
        if let Some(m) = pole(&ipa.plist, "MinimumOSVersion").filter(|v| prawda(v)) {
            min_ios_val = Some(m.clone());
        }
    } else {
        nie_wiem.push("wersja Xcode: dopiero z IPA (EAS buduje na aktualnym obrazie)".to_owned());
    }
    let min_ios_s = min_ios_val.as_ref().map(tekst).unwrap_or_else(|| "None".to_owned());
    let wymagane = min_ios(ctx, z)?;
    if semver(&min_ios_s) < semver(&wymagane) {
        zle.push(format!("iOS od {min_ios_s}, a Expo SDK wymaga {wymagane}"));
    } else {
        dowody.push(format!("iOS od {min_ios_s}"));
    }
    if !zle.is_empty() {
        let mut razem = zle;
        razem.extend(dowody);
        return Ok(Wynik::nowy(
            6,
            "blad",
            razem.join("; "),
            "aktualny Expo SDK i obraz EAS; targetSdk z expo-build-properties tylko w górę",
        ));
    }
    let stan = if nie_wiem.is_empty() { "ok" } else { "?" };
    let mut razem = dowody;
    razem.extend(nie_wiem);
    Ok(Wynik::nowy(6, stan, razem.join("; "), ""))
}

pub(crate) fn p7<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut libs = Vec::new();
    for b in ["aab", "apk"] {
        if let Some(build) = ctx.build(b) {
            libs.extend(build.biblioteki.clone());
        }
    }
    if libs.is_empty() {
        return Ok(Wynik::nowy(
            7,
            "?",
            "brak AAB/APK: wyrównanie bibliotek sprawdzimy na buildzie (out/build/*.aab)",
            "",
        ));
    }
    let mut zle = Vec::new();
    for l in &libs {
        let bity = obraz_i64(l, "bity")?;
        if bity != 64 {
            continue;
        }
        let align = obraz_i64(l, "align")?;
        if align < 16384 {
            zle.push(format!("{} (p_align {align})", tekst(wymagaj(l, "plik")?)));
        }
    }
    for l in &libs {
        if !obraz_bool(l, "zip_ok")? {
            zle.push(format!(
                "{} (APK: dane nie od granicy 16 KB)",
                tekst(wymagaj(l, "plik")?)
            ));
        }
    }
    if !zle.is_empty() {
        let dowod = format!(
            "{} z {} bibliotek: {}",
            zle.len(),
            libs.len(),
            zle.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
        );
        return Ok(Wynik::nowy(
            7,
            "blad",
            dowod,
            "zaktualizuj biblioteki natywne (NDK r28+ wyrównuje do 16 KB); od 1.02.2027 bez tego nie wyjdzie aktualizacja",
        ));
    }
    Ok(Wynik::nowy(
        7,
        "ok",
        format!("{} bibliotek .so, 64-bitowe wyrównane do 16 KB", libs.len()),
        "",
    ))
}

pub(crate) fn p8<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    if let Some(aab) = ctx.build("aab")
        && let Some(manifest) = &aab.manifest
    {
        let app_el = znajdz(manifest, "application");
        let at = app_el
            .first()
            .and_then(|e| pole(e, "atrybuty"))
            .cloned()
            .unwrap_or(Value::Object(Map::new()));
        if pole_tekst(&at, "debuggable") == Some("true") {
            zle.push("AAB: android:debuggable=true".to_owned());
        }
        if pole_tekst(&at, "usesCleartextTraffic") == Some("true") {
            zle.push("AAB: usesCleartextTraffic=true (ruch bez TLS)".to_owned());
        }
        dowody.push("manifest AAB sprawdzony".to_owned());
    }
    let public = ctx.public();
    let ios_el = lub_pusty(pole(&public, "ios"));
    let plist = if let Some(ipa) = ctx.build("ipa") {
        ipa.plist.clone()
    } else {
        lub_pusty(pole(&ios_el, "infoPlist"))
    };
    let ats = lub_pusty(pole(&plist, "NSAppTransportSecurity"));
    if prawda(pole(&ats, "NSAllowsArbitraryLoads").unwrap_or(&NULL)) {
        zle.push(format!(
            "NSAllowsArbitraryLoads=true (ruch bez TLS){}",
            if ctx.build("ipa").is_some() {
                ""
            } else {
                " w konfiguracji aplikacji"
            }
        ));
    }
    let android_el = lub_pusty(pole(&public, "android"));
    if prawda(pole(&android_el, "usesCleartextTraffic").unwrap_or(&NULL)) {
        zle.push("android.usesCleartextTraffic w konfiguracji".to_owned());
    }
    let mut trafienia = Vec::new();
    for (rel, t) in &ctx.src {
        for m in LOKALNE.find_iter(t) {
            let linia = t[..m.start()].matches('\n').count() + 1;
            trafienia.push(format!("{rel}:{linia} {}", m.as_str()));
        }
    }
    for (_, b) in &ctx.builds {
        if !b.js.is_empty() {
            let tekst = b.js.iter().map(|&x| x as char).collect::<String>();
            for m in LOKALNE.find_iter(&tekst) {
                trafienia.push(format!("{} (paczka JS): {}", nazwa_pliku(&b.sciezka), m.as_str()));
            }
        }
    }
    if !trafienia.is_empty() {
        let mut uniq = jedyne_wartosci(trafienia);
        uniq.sort();
        zle.push(format!(
            "adresy lokalne / testowe: {}",
            uniq.iter().take(6).cloned().collect::<Vec<_>>().join(", ")
        ));
    }
    dowody.push(format!(
        "kod: {} plików{}",
        ctx.src.len(),
        if ctx.builds.iter().any(|(_, b)| !b.js.is_empty()) {
            ", paczka JS z buildu"
        } else {
            ""
        }
    ));
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            8,
            "blad",
            zle.join("; "),
            "adres backendu z produkcji (HTTPS), bez wyjątków ATS; build profilem production",
        ));
    }
    Ok(Wynik::nowy(8, "ok", dowody.join("; "), ""))
}

pub(crate) fn p9<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let intro = lub_pusty(pole(&ctx.cfg, "introspect"));
    let ios = lub_pusty(pole(&intro, "ios"));
    let config = lub_pusty(pole(&ios, "config"));
    let mut v = pole(&config, "usesNonExemptEncryption").cloned();
    if v.as_ref().is_none_or(|x| x.is_null()) {
        v = pole(&ctx.plist(), "ITSAppUsesNonExemptEncryption").cloned();
    }
    if let Some(ipa) = ctx.build("ipa")
        && let Some(x) = pole(&ipa.plist, "ITSAppUsesNonExemptEncryption")
    {
        v = Some(x.clone());
    }
    match v {
        None => Ok(Wynik::nowy(
            9,
            "blad",
            "brak ios.config.usesNonExemptEncryption: każde wgranie utknie na pytaniu o szyfrowanie",
            "ios.config.usesNonExemptEncryption: false (HTTPS i szyfrowanie systemowe są zwolnione)",
        )),
        Some(Value::Null) => Ok(Wynik::nowy(
            9,
            "blad",
            "brak ios.config.usesNonExemptEncryption: każde wgranie utknie na pytaniu o szyfrowanie",
            "ios.config.usesNonExemptEncryption: false (HTTPS i szyfrowanie systemowe są zwolnione)",
        )),
        Some(x) => Ok(Wynik::nowy(
            9,
            "ok",
            format!("usesNonExemptEncryption = {}", wartosc_do_lower(&x)),
            "",
        )),
    }
}

pub(crate) fn p10<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z, sprawdz: Option<&Value>) -> Result<Wynik, Z::Blad> {
    let spr = match sprawdz {
        Some(v) => v.clone(),
        None => z.czytaj_json(&zlacz_wiele(&ctx.kat, &["out", "jakosc", "sprawdz.json"]))?,
    };
    let mapa = wymagaj_obiekt(&spr, "get")?;
    let kontrole_lista = match mapa.get("kontrole") {
        None => Vec::new(),
        Some(Value::Array(lista)) => lista.clone(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", json::typ_pythona(inne)),
            )
            .into());
        }
    };
    let mut kontrole: Vec<(Value, Value)> = Vec::new();
    for k in kontrole_lista {
        let id = wymagaj(&k, "id")?.clone();
        if let Some((_, v)) = kontrole.iter_mut().find(|para| para.0 == id) {
            *v = k;
        } else {
            kontrole.push((id, k));
        }
    }
    if kontrole.is_empty() {
        return Ok(Wynik::nowy(
            10,
            "?",
            "brak wyników `jarvo skrypt aplikacja sprawdz` (out/jakosc/sprawdz.json)",
            "uruchom `jarvo skrypt aplikacja sprawdz <app>`",
        ));
    }
    let mut zle = Vec::new();
    for i in ["WERSJE", "DOCTOR", "INSTALACJA"] {
        if let Some((_, k)) = kontrole.iter().find(|(id, _)| id.as_str() == Some(i)) {
            let ok = wymagaj(k, "ok")?;
            if !prawda(ok) {
                let opis = wymagaj(k, "opis")?;
                zle.push(format!("{i}: {}", tekst(opis)));
            }
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            10,
            "blad",
            zle.join("; "),
            "`npx expo install --fix`, potem poprawki z expo-doctor",
        ));
    }
    let braki: Vec<&str> = ["WERSJE", "DOCTOR"]
        .into_iter()
        .filter(|i| !kontrole.iter().any(|(id, _)| id.as_str() == Some(*i)))
        .collect();
    if !braki.is_empty() {
        return Ok(Wynik::nowy(
            10,
            "?",
            format!("kontrole {} nie uruchomione (bez sieci?)", braki.join(", ")),
            "`jarvo skrypt aplikacja sprawdz` z siecią",
        ));
    }
    Ok(Wynik::nowy(
        10,
        "ok",
        "expo install --check i expo-doctor bez błędów",
        "",
    ))
}

pub(crate) fn p11<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let plist = ctx.plist();
    let klucze = klucze_modulow(ctx, z)?;
    let mut braki = Vec::new();
    for (m, ks) in &klucze {
        for k in ks {
            if !prawda(pole(&plist, k).unwrap_or(&NULL)) {
                braki.push(format!("{m}: {k}"));
            }
        }
    }
    if !braki.is_empty() {
        return Ok(Wynik::nowy(
            11,
            "blad",
            format!("brak opisu: {}", braki.join(", ")),
            "uprawnienie w profilu zgodności z polskim powodem, `jarvo skrypt aplikacja ustaw`",
        ));
    }
    let mut opisane: Vec<String> = plist
        .as_object()
        .map(|m| m.keys().filter(|k| k.ends_with("UsageDescription")).cloned().collect())
        .unwrap_or_default();
    opisane.sort();
    let lista = if opisane.is_empty() {
        "aplikacja nie prosi o uprawnienia".to_owned()
    } else {
        opisane.join(", ")
    };
    let zrodlo = pole(&ctx.cfg, "zrodlo").cloned().unwrap_or(Value::String("IPA".into()));
    Ok(Wynik::nowy(
        11,
        "ok",
        format!("opisy: {lista} (źródło: {})", tekst(&zrodlo)),
        "",
    ))
}

pub(crate) fn p12<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let lokalne = z.czytaj_json(&zlacz_wiele(&ctx.kat, &["locales", "pl.json"]))?;
    let lokalne_mapa = wymagaj_obiekt(&lokalne, "get")?;
    let plist = ctx.plist();
    let powod_min = z.zgodnosc_powod_min()?;
    let mut zle = Vec::new();
    let mut klucze: Vec<(String, Value)> = plist
        .as_object()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.clone())).collect())
        .unwrap_or_default();
    klucze.sort_by(|a, b| a.0.cmp(&b.0));
    for (k, v) in klucze {
        if !k.ends_with("UsageDescription") {
            continue;
        }
        let lokalna = lokalne_mapa.get(&k).cloned().unwrap_or(Value::Null);
        let tekst_w = if prawda(&lokalna) {
            tekst(&lokalna)
        } else if prawda(&v) {
            tekst(&v)
        } else {
            String::new()
        };
        if liczba_znakow(&tekst_w) < powod_min as usize {
            zle.push(format!("{k}: za krótki ({} znaków)", liczba_znakow(&tekst_w)));
        } else if z.zgodnosc_ogolniki(&tekst_w)? {
            zle.push(format!(
                "{k}: ogólnik {}",
                system::repr_napisu(&pierwsze_znaki(&tekst_w, 60))
            ));
        } else if !POLSKIE.is_match(&tekst_w) {
            zle.push(format!(
                "{k}: nie po polsku {}",
                system::repr_napisu(&pierwsze_znaki(&tekst_w, 60))
            ));
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            12,
            "blad",
            zle.join("; "),
            "konkretny polski powód z nazwą funkcji (np. „Aparat służy do zeskanowania kodu QR…”) albo `false` dla klucza wtyczki, którego aplikacja nie używa",
        ));
    }
    Ok(Wynik::nowy(12, "ok", "opisy po polsku, konkretne", ""))
}

pub(crate) fn p13<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let klucze = klucze_modulow(ctx, z)?;
    let potrzebne: BTreeSet<String> = klucze.iter().flat_map(|(_, ks)| ks.iter().cloned()).collect();
    let uprawnienia = z.zgodnosc_uprawnienia()?;
    let mut znane: BTreeSet<String> = BTreeSet::new();
    if let Some(m) = uprawnienia.as_object() {
        for d in m.values() {
            let ios = wymagaj(d, "ios")?;
            if prawda(ios) {
                znane.insert(tekst(ios));
            }
        }
    }
    for k in [
        "NSMicrophoneUsageDescription",
        "NSLocationAlwaysUsageDescription",
        "NSMotionUsageDescription",
        "NSRemindersUsageDescription",
        "NSRemindersFullAccessUsageDescription",
        "NSCalendarsUsageDescription",
        "NSLocationWhenInUseUsageDescription",
        "NSPhotoLibraryAddUsageDescription",
        "NSBluetoothAlwaysUsageDescription",
    ] {
        znane.insert(k.to_owned());
    }
    let plist = ctx.plist();
    let mut zle = Vec::new();
    let mut klucze_plist: Vec<String> = plist
        .as_object()
        .map(|m| m.keys().cloned().collect())
        .unwrap_or_default();
    klucze_plist.sort();
    for k in klucze_plist {
        if k.ends_with("UsageDescription") && znane.contains(&k) && !potrzebne.contains(&k) {
            if k == "NSMicrophoneUsageDescription" && (ctx.uzywa("expo-audio") || ctx.uzywa("expo-av")) {
                continue;
            }
            if k == "NSLocationAlwaysUsageDescription"
                && potrzebne.contains("NSLocationAlwaysAndWhenInUseUsageDescription")
            {
                continue;
            }
            if k == "NSCalendarsUsageDescription" && ctx.uzywa("expo-calendar") {
                continue;
            }
            zle.push(format!("iOS {k} bez modułu, który go używa"));
        }
    }
    let android = ctx.uprawnienia_android();
    let zawsze_blokuj: BTreeSet<String> = z.zgodnosc_zawsze_blokuj()?.into_iter().collect();
    for perm in &android {
        let krotka = perm.rsplit('.').next().unwrap_or(perm.as_str());
        let krotka = if krotka.starts_with(FOREGROUND_TYPY) {
            "FOREGROUND_SERVICE"
        } else {
            krotka
        };
        if let Some(moduly) = klucze_android_moduly(krotka) {
            if !moduly.is_empty() && !moduly.iter().any(|m| ctx.uzywa(m)) {
                zle.push(format!("Android {krotka} bez modułu ({})", moduly.join(" / ")));
            }
        } else if zawsze_blokuj.contains(perm) {
            zle.push(format!(
                "Android {perm}: na liście blokowanych, a jest w {}",
                if ctx.build("aab").is_some() {
                    "AAB"
                } else {
                    "konfiguracji"
                }
            ));
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            13,
            "blad",
            zle.join("; "),
            "`false` w propsie wtyczki albo android.blockedPermissions; uprawnienie tylko dla użytej funkcji",
        ));
    }
    let liczba_ios = plist
        .as_object()
        .map(|m| m.keys().filter(|k| k.ends_with("UsageDescription")).count())
        .unwrap_or(0);
    Ok(Wynik::nowy(
        13,
        "ok",
        format!(
            "iOS {liczba_ios} opisów, Android {} uprawnień ({})",
            android.len(),
            if ctx.build("aab").is_some() {
                "AAB"
            } else {
                "konfiguracja; biblioteki dopiszą swoje w buildzie"
            }
        ),
        "",
    ))
}

pub(crate) fn p14<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut wrazliwe = Vec::new();
    for perm in ctx.uprawnienia_android() {
        let krotka = perm.rsplit('.').next().unwrap_or(perm.as_str());
        if let Some(opis) = deklarowane(krotka) {
            wrazliwe.push(format!("{krotka}: {opis}"));
        } else if krotka.starts_with(FOREGROUND_TYPY) {
            wrazliwe.push(format!("{krotka}: usługa pierwszoplanowa (deklaracja typu i film)"));
        }
    }
    if !wrazliwe.is_empty() {
        wrazliwe.sort();
        return Ok(Wynik::nowy(
            14,
            "?",
            format!("do deklaracji w Play Console: {}", wrazliwe.join("; ")),
            "właściciel wypełnia deklaracje w Play Console (Treść aplikacji) albo usuwamy uprawnienie",
        ));
    }
    Ok(Wynik::nowy(
        14,
        "ok",
        format!(
            "brak uprawnień wymagających deklaracji{}",
            if ctx.build("aab").is_some() {
                ""
            } else {
                " (konfiguracja; potwierdzi AAB)"
            }
        ),
        "",
    ))
}

pub(crate) fn p15<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let plist = ctx.plist();
    let tryby_val = pole(&plist, "UIBackgroundModes")
        .cloned()
        .unwrap_or(Value::Array(Vec::new()));
    let tryby: Vec<String> = match tryby_val {
        Value::Array(a) => a.iter().map(tekst).collect(),
        _ => Vec::new(),
    };
    let mut zle = Vec::new();
    for t in &tryby {
        if let Some(moduly) = tryby_tla(t) {
            if !moduly.iter().any(|m| ctx.uzywa(m)) {
                zle.push(t.clone());
            }
        } else {
            zle.push(t.clone());
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            15,
            "blad",
            format!("tryby tła bez użycia w kodzie: {}", zle.join(", ")),
            "usuń tryb z konfiguracji (isIosBackgroundLocationEnabled itd.)",
        ));
    }
    Ok(Wynik::nowy(
        15,
        "ok",
        format!(
            "tryby tła: {}",
            if tryby.is_empty() {
                "brak".to_owned()
            } else {
                tryby.join(", ")
            }
        ),
        "",
    ))
}

pub(crate) fn p16<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let public = ctx.public();
    let ios_el = lub_pusty(pole(&public, "ios"));
    if ctx.build("ipa").is_none() {
        let dodatkowe = pole(&ios_el, "privacyManifests").cloned().unwrap_or(Value::Null);
        return Ok(Wynik::nowy(
            16,
            "?",
            format!(
                "manifest prywatności dołącza Expo przy buildzie (moduły SDK mają własne); ios.privacyManifests w konfiguracji: {}; potwierdzi IPA",
                if prawda(&dodatkowe) { "tak" } else { "nie" }
            ),
            "sprawdź na IPA (out/build/*.ipa): `jarvo skrypt sklep_check --ipa`",
        ));
    }
    let ipa = ctx.build("ipa").unwrap();
    let Some(prywatnosc) = &ipa.prywatnosc else {
        return Ok(Wynik::nowy(
            16,
            "blad",
            "IPA bez PrivacyInfo.xcprivacy aplikacji",
            "ios.privacyManifests w app.config (Expo dołącza go przy prebuildzie)",
        ));
    };
    if !prawda(prywatnosc) {
        return Ok(Wynik::nowy(
            16,
            "blad",
            "IPA bez PrivacyInfo.xcprivacy aplikacji",
            "ios.privacyManifests w app.config (Expo dołącza go przy prebuildzie)",
        ));
    }
    let typy = lub_pusta_lista(pole(prywatnosc, "NSPrivacyAccessedAPITypes"));
    let mut zle = Vec::new();
    for t in &typy {
        let reasons = pole(t, "NSPrivacyAccessedAPITypeReasons");
        if !prawda(reasons.unwrap_or(&NULL)) {
            zle.push(
                pole(t, "NSPrivacyAccessedAPIType")
                    .map(tekst)
                    .unwrap_or_else(|| "?".to_owned()),
            );
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            16,
            "blad",
            format!("API bez powodu: {}", zle.join(", ")),
            "powód z listy Apple w ios.privacyManifests",
        ));
    }
    Ok(Wynik::nowy(
        16,
        "ok",
        format!(
            "manifest aplikacji: {} API z powodami; manifesty bibliotek: {}",
            typy.len(),
            ipa.sdk_prywatnosc.len()
        ),
        "",
    ))
}

pub(crate) fn szkic_prywatnosci(ctx: &Kontekst) -> Value {
    let mut dane: Map<String, Value> = Map::new();
    for (paczka, typy) in INWENTARZ {
        if ctx.uzywa(paczka) {
            for t in typy {
                let lista = dane.entry(t.to_string()).or_insert_with(|| Value::Array(Vec::new()));
                if let Value::Array(a) = lista {
                    a.push(Value::String(paczka.to_owned()));
                }
            }
        }
    }
    if prawda(pole(&ctx.funkcje, "konta").unwrap_or(&NULL)) {
        let lista = dane
            .entry("e-mail".to_owned())
            .or_insert_with(|| Value::Array(Vec::new()));
        if let Value::Array(a) = lista {
            a.push(Value::String("konto w aplikacji".to_owned()));
        }
    }
    let mut sledzenie: Vec<String> = SLEDZENIE_PACZKI
        .iter()
        .filter(|p| ctx.uzywa(p))
        .map(|p| (*p).to_owned())
        .collect();
    sledzenie.sort();
    obiekt(vec![
        ("dane", Value::Object(dane)),
        (
            "sledzenie",
            Value::Array(sledzenie.into_iter().map(Value::String).collect()),
        ),
        ("att", Value::Bool(ctx.uzywa("expo-tracking-transparency"))),
        (
            "uwaga",
            Value::String(
                "szkic z inwentarza bibliotek i funkcji; cel, powiązanie z osobą i udostępnianie potwierdza człowiek"
                    .to_owned(),
            ),
        ),
    ])
}

pub(crate) fn p17<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let s = szkic_prywatnosci(ctx);
    z.zapisz(
        &zlacz(&ctx.sklep, "prywatnosc-szkic.json"),
        &dumps(&s, false, false, Some(2)),
    )?;
    let sledzenie = lub_pusta_lista(pole(&s, "sledzenie"));
    let att = prawda(pole(&s, "att").unwrap_or(&NULL));
    if !sledzenie.is_empty() && !att {
        return Ok(Wynik::nowy(
            17,
            "blad",
            format!(
                "biblioteki śledzące ({}) bez expo-tracking-transparency (ATT)",
                sledzenie.iter().map(tekst).collect::<Vec<_>>().join(", ")
            ),
            "uprawnienie `sledzenie` w profilu zgodności albo usunięcie SDK",
        ));
    }
    let dane = pole(&s, "dane").cloned().unwrap_or(Value::Object(Map::new()));
    let opis = if let Some(m) = dane.as_object() {
        let czesci: Vec<String> = m
            .iter()
            .map(|(k, v)| {
                let lista = lub_pusta_lista(Some(v))
                    .iter()
                    .map(tekst)
                    .collect::<Vec<_>>()
                    .join(", ");
                format!("{k} ({lista})")
            })
            .collect();
        if czesci.is_empty() {
            "aplikacja nie zbiera danych przez biblioteki".to_owned()
        } else {
            czesci.join(", ")
        }
    } else {
        "aplikacja nie zbiera danych przez biblioteki".to_owned()
    };
    Ok(Wynik::nowy(
        17,
        "?",
        format!("szkic: out/sklep/prywatnosc-szkic.json: {opis}"),
        "właściciel przenosi szkic do etykiety App Store i formularza Data safety (cel, powiązanie z osobą)",
    ))
}

pub(crate) fn p18<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let ai = prawda(pole(&ctx.funkcje, "ai").unwrap_or(&NULL))
        || AI_PACZKI.iter().any(|p| ctx.uzywa(p))
        || ctx.src.iter().any(|(_, t)| AI_WZORCE.is_match(t));
    if !ai {
        return Ok(Wynik::nowy(18, "ok", "brak wywołań zewnętrznego AI", ""));
    }
    let tekst = ctx.src.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    static ZGODA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)zgod\w*[^\n]{0,80}\b(AI|sztuczn)|ZgodaAI|zgoda-ai").unwrap());
    static ZGLOS: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)Zgłoś (odpowiedź|treść)|zglosOdpowiedz|zgłoś").unwrap());
    let zgoda = ZGODA.is_match(&tekst);
    let zglos = ZGLOS.is_match(&tekst);
    let mut brak = Vec::new();
    if !zgoda {
        brak.push("ekran zgody przed pierwszym użyciem AI");
    }
    if !zglos {
        brak.push("„Zgłoś odpowiedź”");
    }
    if !brak.is_empty() {
        return Ok(Wynik::nowy(
            18,
            "blad",
            format!("AI bez: {}", brak.join(", ")),
            "ekran zgody (jaka firma, jakie dane) i przycisk zgłaszania przy odpowiedzi",
        ));
    }
    Ok(Wynik::nowy(
        18,
        "?",
        "AI: jest ekran zgody i zgłaszanie; treść zgody do potwierdzenia",
        "przeczytaj zgodę: nazwa dostawcy AI i zakres danych",
    ))
}

pub(crate) fn p19<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    static PROSBY: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"request\w*Permissions?Async|requestPermission\b|requestTrackingPermissionsAsync").unwrap()
    });
    let mut prosby = Vec::new();
    for (rel, t) in pierwsze_ekrany(ctx) {
        for m in PROSBY.find_iter(&t) {
            let linia = t[..m.start()].matches('\n').count() + 1;
            prosby.push(format!("{rel}:{linia} {}", m.as_str()));
        }
    }
    if !prosby.is_empty() {
        return Ok(Wynik::nowy(
            19,
            "blad",
            format!("prośba o uprawnienie na pierwszych ekranach: {}", prosby.join(", ")),
            "proś w chwili użycia funkcji, z ekranem wyjaśnienia; odmowa nie blokuje reszty",
        ));
    }
    Ok(Wynik::nowy(
        19,
        "?",
        "pierwsze ekrany bez prośby o uprawnienia (kod); ATT i powiadomienia sprawdź w przejściu na urządzeniu",
        "",
    ))
}

pub(crate) fn p20<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let url = tekst_lub_pusty(pole(&ctx.firma, "prywatnosc_url"));
    let sklep = pole(&ctx.apple_pl, "privacyPolicyUrl").cloned().unwrap_or(Value::Null);
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    if url.is_empty() {
        return Ok(Wynik::nowy(
            20,
            "blad",
            "brak firma.prywatnosc_url",
            "strona polityki prywatności na witrynie (jarvo-web), adres w aplikacja.yaml",
        ));
    }
    if SZABLON.contains(&url.as_str()) || url.contains("mojafirma") {
        zle.push(format!("adres z szablonu: {url}"));
    }
    let publik = publiczny(&url);
    if !publik.is_empty() {
        return Ok(Wynik::nowy(
            20,
            "blad",
            publik,
            "publiczny adres HTTPS polityki na witrynie firmy (jarvo-web)",
        ));
    }
    if prawda(&sklep) {
        let sklep_s = tekst(&sklep);
        if sklep_s.trim_end_matches('/') != url.trim_end_matches('/') {
            zle.push(format!(
                "store.config.json privacyPolicyUrl {sklep_s} ≠ adres w aplikacji {url}"
            ));
        }
    }
    let w_aplikacji = ctx
        .src
        .iter()
        .any(|(_, t)| t.contains("prywatnosc_url") || t.contains(&url));
    if !w_aplikacji {
        zle.push("aplikacja nie linkuje polityki (ekran Prywatność)".to_owned());
    }
    let (kod, tresc, _) = z.http(&url, ctx)?;
    match kod {
        None => dowody.push("bez sieci: adresu nie sprawdzono".to_owned()),
        Some(k) if !(200..300).contains(&k) => {
            zle.push(format!(
                "{url}: HTTP {}",
                if k != 0 {
                    k.to_string()
                } else {
                    "brak odpowiedzi".to_owned()
                }
            ));
        }
        Some(k) => {
            let t = tekst_html(&tresc);
            let firma = tekst_lub_pusty(pole(&ctx.firma, "nazwa"));
            static FORMA: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r"(?i)\b(sp\. z o\.o\.|s\.a\.|sp\.k\.|s\.c\.|spółka.*)$").unwrap());
            let rdzen = FORMA
                .replace_all(&firma, "")
                .trim_matches(|c| c == ' ' || c == '.' || c == ',')
                .to_owned();
            let rdzen_u = zloz_u(&rdzen);
            if !rdzen.is_empty() && !zloz_u(&t).contains(rdzen_u.as_str()) {
                zle.push(format!("polityka nie wymienia firmy „{rdzen}”"));
            }
            if POLSKIE.find_iter(&t).count() < 20 {
                zle.push("polityka nie jest po polsku".to_owned());
            }
            dowody.push(format!("{url}: HTTP {k}, {} znaków", liczba_znakow(&t)));
        }
    }
    if !zle.is_empty() {
        let mut razem = zle;
        razem.extend(dowody);
        return Ok(Wynik::nowy(
            20,
            "blad",
            razem.join("; "),
            "polityka po polsku z nazwą firmy (jarvo-web), ten sam adres w aplikacji i w sklepie",
        ));
    }
    let stan = if kod.is_none() { "?" } else { "ok" };
    dowody.push("link w aplikacji".to_owned());
    Ok(Wynik::nowy(20, stan, dowody.join("; "), ""))
}

pub(crate) fn p21<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let url = match pole(&ctx.apple_pl, "supportUrl") {
        Some(v) if prawda(v) => tekst(v),
        _ => tekst_lub_pusty(pole(&ctx.firma, "strona")),
    };
    if url.is_empty() {
        return Ok(Wynik::nowy(
            21,
            "blad",
            "brak adresu wsparcia (store.config.json supportUrl albo firma.strona)",
            "strona kontaktu na witrynie",
        ));
    }
    if url.contains("mojafirma") {
        return Ok(Wynik::nowy(
            21,
            "blad",
            format!("adres z szablonu: {url}"),
            "adres strony kontaktu firmy",
        ));
    }
    let publik = publiczny(&url);
    if !publik.is_empty() {
        return Ok(Wynik::nowy(21, "blad", publik, "publiczny adres HTTPS strony kontaktu"));
    }
    let (kod, tresc, _) = z.http(&url, ctx)?;
    let Some(k) = kod else {
        return Ok(Wynik::nowy(21, "?", format!("{url}: bez sieci nie sprawdzono"), ""));
    };
    if !(200..300).contains(&k) {
        return Ok(Wynik::nowy(
            21,
            "blad",
            format!(
                "{url}: HTTP {}",
                if k != 0 {
                    k.to_string()
                } else {
                    "brak odpowiedzi".to_owned()
                }
            ),
            "działająca strona kontaktu",
        ));
    }
    static HREF: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"href="(?:mailto|tel):([^"]+)""#).unwrap());
    let linki: Vec<String> = HREF
        .captures_iter(&tresc)
        .filter_map(|c| c.get(1).map(|m| m.as_str().to_owned()))
        .collect();
    let tekst = format!("{} {}", tekst_html(&tresc), linki.join(" "));
    static KONTAKT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[\w.+-]+@[\w-]+\.[\w.]+|\+?\d[\d \-]{7,}\d").unwrap());
    if !KONTAKT.is_match(&tekst) {
        return Ok(Wynik::nowy(
            21,
            "blad",
            format!("{url}: brak e-maila i telefonu na stronie"),
            "e-mail albo telefon widoczny na stronie wsparcia",
        ));
    }
    Ok(Wynik::nowy(
        21,
        "ok",
        format!("{url}: HTTP {k}, kontakt na stronie"),
        "",
    ))
}

pub(crate) fn p22<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    if !prawda(pole(&ctx.funkcje, "konta").unwrap_or(&NULL)) {
        return Ok(Wynik::nowy(22, "ok", "aplikacja bez kont", ""));
    }
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    if !ctx.src.iter().any(|(r, _)| r == "src/app/usun-konto.tsx") {
        zle.push("brak ekranu Usuń konto w aplikacji".to_owned());
    }
    let url = tekst_lub_pusty(pole(&ctx.firma, "usuwanie_konta_url"));
    if url.is_empty() {
        zle.push("brak firma.usuwanie_konta_url (Google wymaga adresu w sieci)".to_owned());
    } else {
        let publik = publiczny(&url);
        if !publik.is_empty() {
            zle.push(publik);
        } else {
            let (kod, tresc, _) = z.http(&url, ctx)?;
            match kod {
                None => dowody.push("bez sieci: adresu nie sprawdzono".to_owned()),
                Some(k) if !(200..300).contains(&k) => zle.push(format!(
                    "{url}: HTTP {}",
                    if k != 0 {
                        k.to_string()
                    } else {
                        "brak odpowiedzi".to_owned()
                    }
                )),
                Some(k) => {
                    static USUWANIE: LazyLock<Regex> =
                        LazyLock::new(|| Regex::new(r"(?i)usu\w* (konto|kont|danych)|delete (your )?account").unwrap());
                    if !USUWANIE.is_match(&tekst_html(&tresc)) {
                        zle.push(format!("{url}: strona nie opisuje usuwania konta"));
                    } else {
                        dowody.push(format!("{url}: HTTP {k}"));
                    }
                }
            }
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            22,
            "blad",
            zle.join("; "),
            "ekran Usuń konto (szablon) + strona usuwania konta na witrynie (jarvo-web)",
        ));
    }
    let stan = if dowody.iter().any(|d| d.contains("bez sieci")) {
        "?"
    } else {
        "ok"
    };
    Ok(Wynik::nowy(
        22,
        stan,
        format!("ekran Usuń konto; {}", dowody.join("; ")),
        "",
    ))
}

pub(crate) fn p23<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let zewn: Vec<&str> = LOGOWANIE_ZEWN
        .iter()
        .filter(|(p, n)| ctx.uzywa(p) && *n != "Apple")
        .map(|(_, n)| *n)
        .collect();
    if zewn.is_empty() {
        return Ok(Wynik::nowy(23, "ok", "brak logowania Google/Facebook", ""));
    }
    let apple = ctx.uzywa("expo-apple-authentication") || ctx.uzywa("@invertase/react-native-apple-authentication");
    static PRZYCISK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"AppleAuthenticationButton|signInAsync|appleAuth").unwrap());
    let przycisk = ctx.src.iter().any(|(_, t)| PRZYCISK.is_match(t));
    if !(apple && przycisk) {
        return Ok(Wynik::nowy(
            23,
            "blad",
            format!(
                "logowanie {} bez Zaloguj się przez Apple{}",
                zewn.join(", "),
                if apple { "" } else { " (brak modułu)" }
            ),
            "expo-apple-authentication + przycisk na ekranie logowania iOS (profil zgodności dodaje sam)",
        ));
    }
    Ok(Wynik::nowy(
        23,
        "ok",
        format!("logowanie {} + Apple", zewn.join(", ")),
        "",
    ))
}

pub(crate) fn p24<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    if !prawda(pole(&ctx.funkcje, "konta").unwrap_or(&NULL)) {
        return Ok(Wynik::nowy(24, "ok", "aplikacja bez kont", ""));
    }
    static PRZEKIEROWANIE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"(?i)<Redirect[^>]*href=['"{][^>]*(logowanie|login|zaloguj)[^>]*>"#).unwrap());
    let mut przekierowania = Vec::new();
    for (r, t) in pierwsze_ekrany(ctx) {
        for m in PRZEKIEROWANIE.find_iter(&t) {
            przekierowania.push(format!("{r}: {}", m.as_str()));
        }
    }
    if !przekierowania.is_empty() {
        return Ok(Wynik::nowy(
            24,
            "blad",
            format!(
                "pierwszy ekran przekierowuje do logowania: {}",
                przekierowania.join("; ")
            ),
            "katalog i informacje bez konta; logowanie dopiero przy rezerwacji / zakupie",
        ));
    }
    Ok(Wynik::nowy(
        24,
        "?",
        "brak przekierowania do logowania na pierwszych ekranach (kod); potwierdź przejściem bez konta",
        "",
    ))
}

pub(crate) fn p25<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    if !prawda(pole(&ctx.funkcje, "konta").unwrap_or(&NULL)) {
        return Ok(Wynik::nowy(25, "ok", "aplikacja bez kont: konto demo niepotrzebne", ""));
    }
    let r = wymagaj_obiekt(&ctx.review, "get")?;
    let mut zle = Vec::new();
    if !prawda(r.get("demoUsername").unwrap_or(&NULL)) {
        zle.push("brak apple.review.demoUsername w store.config.json".to_owned());
    }
    let haslo_env = std::env::var("JARVO_DEMO_HASLO").ok();
    if prawda(r.get("demoPassword").unwrap_or(&NULL)) {
        zle.push("hasło demo w store.config.json: plik jest w repo aplikacji (bywa publiczne dla darmowego CI iOS); hasło tylko w JARVO_DEMO_HASLO (.env profilu), wstawia je `jarvo skrypt wydanie karta` na czas wysyłki".to_owned());
    } else if haslo_env.as_deref().is_none_or(str::is_empty) {
        zle.push("brak hasła demo: JARVO_DEMO_HASLO w .env profilu (wpisuje właściciel, nie w czacie)".to_owned());
    }
    if matches!(r.get("demoRequired"), Some(Value::Bool(false))) {
        zle.push("demoRequired=false przy aplikacji z kontami".to_owned());
    }
    let notatki = tekst_lub_pusty(r.get("notes"));
    let username = tekst_lub_pusty(r.get("demoUsername"));
    if dwa_etapy(&format!("{notatki} {username}")) {
        zle.push("konto demo wymaga kodu SMS / 2FA (recenzent go nie dostanie)".to_owned());
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            25,
            "blad",
            zle.join("; "),
            "konto demo bez 2FA z przykładowymi danymi; to samo w Play Console (Dostęp do aplikacji)",
        ));
    }
    let logowanie = pole(&ctx.app, "backend")
        .and_then(|b| pole(b, "demo_login"))
        .cloned()
        .unwrap_or(Value::Null);
    if prawda(&logowanie) && ctx.siec {
        let login = r.get("demoUsername").cloned().unwrap_or(Value::Null);
        let haslo = match &haslo_env {
            Some(s) => Value::String(s.clone()),
            None => Value::Null,
        };
        let body = dumps(&obiekt(vec![("login", login), ("haslo", haslo)]), true, false, None);
        match post_json_core(&tekst(&logowanie), &body) {
            Err(e) => {
                return Ok(Wynik::nowy(
                    25,
                    "blad",
                    format!("logowanie kontem demo nie działa: {e}"),
                    "sprawdź konto demo na produkcyjnym backendzie",
                ));
            }
            Ok(kod) => {
                return Ok(Wynik::nowy(
                    25,
                    "ok",
                    format!("konto demo {username}: logowanie HTTP {kod}"),
                    "",
                ));
            }
        }
    }
    Ok(Wynik::nowy(
        25,
        "ok",
        format!("konto demo {username} (logowania nie sprawdzono: brak backend.demo_login)"),
        "",
    ))
}

pub(crate) fn p26<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut trafienia = Vec::new();
    for (rel, t) in &ctx.src {
        for m in ZASTEPCZE.find_iter(t) {
            let linia = t[..m.start()].matches('\n').count() + 1;
            trafienia.push(format!("{rel}:{linia} {}", m.as_str()));
        }
    }
    for (k, t) in ctx.metadane_teksty() {
        let t = tekst(&t);
        for m in ZASTEPCZE.find_iter(&t) {
            trafienia.push(format!("{k}: {}", m.as_str()));
        }
    }
    let mut pary: Vec<(String, Value)> = vec![
        (
            "nazwa".to_owned(),
            pole(&ctx.app, "nazwa").cloned().unwrap_or(Value::Null),
        ),
        (
            "opis".to_owned(),
            pole(&ctx.app, "opis").cloned().unwrap_or(Value::Null),
        ),
    ];
    if let Some(f) = ctx.firma.as_object() {
        for (a, b) in f {
            pary.push((format!("firma.{a}"), b.clone()));
        }
    }
    for (k, v) in pary {
        if w_szablonie(&v) || matches!(&v, Value::String(s) if s.contains("mojafirma")) {
            trafienia.push(format!("jarvo.app.json {k}: dane z szablonu ({})", tekst(&v)));
        }
    }
    if !trafienia.is_empty() {
        let dowod = format!(
            "{}: {}",
            trafienia.len(),
            trafienia.iter().take(8).cloned().collect::<Vec<_>>().join("; ")
        );
        return Ok(Wynik::nowy(
            26,
            "blad",
            dowod,
            "prawdziwe treści i dane firmy; JARVO-TODO zamknięte (Apple 2.1: aplikacja kompletna)",
        ));
    }
    Ok(Wynik::nowy(
        26,
        "ok",
        format!("kod ({} plików) i metadane bez tekstów zastępczych", ctx.src.len()),
        "",
    ))
}

pub(crate) fn p27<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    static URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"https?://[^\s'"`<>)]+"#).unwrap());
    let mut adresy: HashSet<String> = HashSet::new();
    let metadane = ctx.metadane_teksty();
    for (_, t) in &ctx.src {
        for m in URL.find_iter(t) {
            adresy.insert(m.as_str().trim_end_matches(['.', ',', ')', ';', '\'', '"']).to_owned());
        }
    }
    for v in metadane.values() {
        for m in URL.find_iter(&tekst(v)) {
            adresy.insert(m.as_str().trim_end_matches(['.', ',', ')', ';', '\'', '"']).to_owned());
        }
    }
    if let Some(f) = ctx.firma.as_object() {
        for v in f.values() {
            if let Value::String(s) = v
                && s.starts_with("http")
            {
                adresy.insert(s.clone());
            }
        }
    }
    if let Some(m) = ctx.apple_pl.as_object() {
        for (k, v) in m {
            if k.ends_with("Url") && prawda(v) {
                adresy.insert(tekst(v));
            }
        }
    }
    adresy.retain(|a| !a.contains("${") && !LOKALNE.is_match(a) && !a.contains("u.expo.dev"));
    if !ctx.siec {
        return Ok(Wynik::nowy(
            27,
            "?",
            format!("bez sieci: {} adresów nie sprawdzono", adresy.len()),
            "",
        ));
    }
    let mut posortowane: Vec<String> = adresy.into_iter().collect();
    posortowane.sort();
    let mut zle = Vec::new();
    for a in posortowane.iter().take(40) {
        let (kod, _, _) = z.http(a, ctx)?;
        if kod.is_none_or(|k| k == 0 || !(200..400).contains(&k)) {
            zle.push(format!(
                "{a}: HTTP {}",
                match kod {
                    Some(k) if k != 0 => k.to_string(),
                    _ => "brak odpowiedzi".to_owned(),
                }
            ));
        }
    }
    let mut dowody = vec![format!("{} adresów", posortowane.len())];
    let public = ctx.public();
    let ios = lub_pusty(pole(&public, "ios"));
    let domeny: Vec<String> = lub_pusta_lista(pole(&ios, "associatedDomains"))
        .iter()
        .map(tekst)
        .filter_map(|d| d.strip_prefix("applinks:").map(|s| s.to_owned()))
        .collect();
    if !domeny.is_empty() {
        let bundle = tekst_lub_pusty(pole(&ios, "bundleIdentifier"));
        for host in &domeny {
            let a = z.aasa(host)?;
            let app_ids = lub_pusta_lista(pole(&a, "app_ids"));
            let ok = app_ids.iter().map(tekst).any(|i| i.ends_with(&format!(".{bundle}")));
            if !ok {
                zle.push(format!(
                    "{host}: apple-app-site-association bez {}",
                    pole(&ios, "bundleIdentifier")
                        .map(tekst)
                        .unwrap_or_else(|| "None".to_owned())
                ));
            }
        }
        dowody.push(format!("Universal Links: {}", domeny.join(", ")));
    }
    let android = lub_pusty(pole(&public, "android"));
    let filtry: Vec<Value> = lub_pusta_lista(pole(&android, "intentFilters"))
        .into_iter()
        .filter(|f| prawda(pole(f, "autoVerify").unwrap_or(&NULL)))
        .collect();
    if !filtry.is_empty() {
        let pakiet = pole(&android, "package").cloned().unwrap_or(Value::Null);
        let mut hosty: BTreeSet<String> = BTreeSet::new();
        for f in &filtry {
            for d in lub_pusta_lista(pole(f, "data")) {
                if let Some(h) = pole(&d, "host")
                    && prawda(h)
                {
                    hosty.insert(tekst(h));
                }
            }
        }
        for host in hosty {
            let a = z.assetlinks(&host)?;
            let pakiety = lub_pusty(pole(&a, "pakiety"));
            let ok = pole(&pakiety, &tekst(&pakiet)).is_some_and(prawda);
            if !ok {
                zle.push(format!(
                    "{host}: assetlinks.json bez {} z odciskiem certyfikatu",
                    tekst(&pakiet)
                ));
            }
        }
        dowody.push("App Links sprawdzone".to_owned());
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            27,
            "blad",
            zle.iter().take(8).cloned().collect::<Vec<_>>().join("; "),
            "napraw albo usuń martwe linki; pliki .well-known z jarvo-web",
        ));
    }
    Ok(Wynik::nowy(27, "ok", format!("{}: działają", dowody.join("; ")), ""))
}

pub(crate) fn p28<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let ekrany: Vec<&String> = ctx
        .src
        .iter()
        .filter(|(r, _)| r.starts_with("src/app/") && !r.rsplit('/').next().unwrap_or("").starts_with('_'))
        .map(|(r, _)| r)
        .collect();
    let webview: Vec<&String> = ekrany
        .iter()
        .copied()
        .filter(|r| {
            ctx.src
                .iter()
                .any(|(k, t)| k == *r && t.contains("react-native-webview"))
        })
        .collect();
    let natywne_lista = [
        "expo-notifications",
        "expo-camera",
        "expo-location",
        "expo-calendar",
        "expo-local-authentication",
        "expo-image-picker",
        "expo-apple-authentication",
        "react-native-maps",
        "expo-store-review",
        "expo-contacts",
        "expo-sharing",
    ];
    let mut natywne: Vec<&str> = natywne_lista.iter().copied().filter(|m| ctx.uzywa(m)).collect();
    natywne.sort();
    let udzial = webview.len() as f64 / 1usize.max(ekrany.len()) as f64;
    let dowod = format!(
        "ekrany {}, z WebView {} ({}); funkcje natywne: {}",
        ekrany.len(),
        webview.len(),
        formatuj_procent(udzial),
        if natywne.is_empty() {
            "brak".to_owned()
        } else {
            natywne.join(", ")
        }
    );
    if udzial >= 0.4 || (!webview.is_empty() && natywne.is_empty()) {
        return Ok(Wynik::nowy(
            28,
            "blad",
            dowod,
            "funkcje natywne z planu (powiadomienia, rezerwacja, offline) zamiast okna na stronę; albo PWA zamiast aplikacji (natywna-czy-pwa)",
        ));
    }
    Ok(Wynik::nowy(
        28,
        "?",
        dowod,
        "oceń, czy aplikacja daje więcej niż strona (Apple 4.2)",
    ))
}

fn odcisk<Z: Zaleznosci>(kat: &Path, z: &mut Z) -> Result<HashSet<String>, Z::Blad> {
    let mut teksty: HashSet<String> = HashSet::new();
    let src = zlacz(kat, "src");
    if src.exists() {
        static WZOR: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r#">\s*([^<>{}\n]{12,})\s*<|['"]([^'"\n]{16,})['"]"#).unwrap());
        for p in zbierz_pliki_z_rozszerzeniem(&src, "tsx") {
            let dane = fs::read(&p).map_err(|e| Blad::systemu(e, &p))?;
            let tekst = String::from_utf8_lossy(&dane);
            for m in WZOR.captures_iter(&tekst) {
                let s = m
                    .get(1)
                    .filter(|g| !g.as_str().is_empty())
                    .or_else(|| m.get(2))
                    .map(|g| g.as_str())
                    .unwrap_or("");
                let s = system::py_strip(s);
                if !s.is_empty()
                    && !s.starts_with('@')
                    && !s.starts_with("./")
                    && !s.starts_with("../")
                    && !s.starts_with("http")
                {
                    teksty.insert(zloz_u(s));
                }
            }
        }
    }
    let app = z.czytaj_json(&zlacz(kat, "jarvo.app.json"))?;
    let opis = match pole(&app, "opis") {
        Some(v) if prawda(v) => tekst(v),
        _ => String::new(),
    };
    teksty.insert(zloz_u(&opis));
    let app_src = zlacz_wiele(kat, &["src", "app"]);
    if app_src.exists() {
        for p in zbierz_pliki_z_rozszerzeniem(&app_src, "tsx") {
            let stem = p.file_stem().and_then(|s| s.to_str()).unwrap_or("");
            teksty.insert(format!("ekran:{stem}"));
        }
    }
    Ok(teksty)
}

fn glob_aplikacje(korzen: &Path) -> Vec<PathBuf> {
    fn rek(kat: &Path, out: &mut Vec<PathBuf>) {
        let Ok(wpisy) = fs::read_dir(kat) else { return };
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            let typ = wpis.file_type().ok();
            if typ.is_some_and(|t| t.is_dir()) {
                rek(&p, out);
            } else if p.file_name().and_then(|n| n.to_str()) == Some("jarvo.app.json") {
                out.push(p);
            }
        }
    }
    let mut out = Vec::new();
    if !korzen.exists() {
        return out;
    }
    if let Ok(wpisy) = fs::read_dir(korzen) {
        for wpis in wpisy.flatten() {
            let p = wpis.path();
            if p.is_dir() {
                rek(&p, &mut out);
            }
        }
    }
    out
}

pub(crate) fn p29<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let profil = rodzic_pathlib(&z.katalog_profilu());
    let szablon = odcisk(&zlacz_wiele(&profil, &["templates", "expo-jarvo"]), z)?;
    let nasz: HashSet<String> = odcisk(&ctx.kat, z)?.difference(&szablon).cloned().collect();
    let korzen = if let Some(v) = std::env::var_os("JARVO_MOBILE_PRACE").filter(|v| !v.is_empty()) {
        PathBuf::from(v)
    } else if let Some(v) = std::env::var_os("JARVO_DATA_DIR").filter(|v| !v.is_empty()) {
        PathBuf::from(v).join("workspaces").join("jarvo-mobile")
    } else {
        std::env::current_dir().map_err(Blad::bez_sciezki)?
    };
    let kat_resolve = system::realpath(ctx.kat.as_os_str()).map_err(Blad::bez_sciezki)?;
    let inne: Vec<PathBuf> = if korzen.exists() {
        glob_aplikacje(&korzen)
            .into_iter()
            .filter(|p| !p.components().any(|c| c.as_os_str() == "node_modules"))
            .filter(|p| {
                let rodzic = rodzic_pathlib(p);
                system::realpath(rodzic.as_os_str())
                    .map(|r| r != kat_resolve)
                    .unwrap_or(true)
            })
            .map(|p| rodzic_pathlib(&p))
            .collect()
    } else {
        Vec::new()
    };
    let mut najblizsze: Vec<(f64, PathBuf)> = Vec::new();
    for kat in inne.iter().take(50) {
        let ich: HashSet<String> = odcisk(kat, z)?.difference(&szablon).cloned().collect();
        if !nasz.is_empty() && !ich.is_empty() {
            let czesc = nasz.intersection(&ich).count() as f64;
            let suma = nasz.union(&ich).count() as f64;
            najblizsze.push((czesc / suma, kat.clone()));
        }
    }
    najblizsze.sort_by(|a, b| {
        b.0.partial_cmp(&a.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| b.1.cmp(&a.1))
    });
    let Some((wsp, kat)) = najblizsze.first() else {
        return Ok(Wynik::nowy(
            29,
            "?",
            format!(
                "brak innych aplikacji floty do porównania; własnych treści: {}",
                nasz.len()
            ),
            "",
        ));
    };
    let dowod = format!(
        "najbliższa: {} (wspólne treści poza szablonem {}); porównano {}",
        tekst_sciezki(kat),
        formatuj_procent(*wsp),
        najblizsze.len()
    );
    if *wsp >= 0.5 {
        return Ok(Wynik::nowy(
            29,
            "blad",
            dowod,
            "własne ekrany, treści i wygląd (oś 10 rubryki); jedna aplikacja zamiast kopii (Apple 4.3)",
        ));
    }
    Ok(Wynik::nowy(29, "?", dowod, ""))
}

pub(crate) fn p30<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let plat: BTreeSet<String> = klucze_wartosci(pole(&ctx.profil, "platnosci"));
    let iap: Vec<&str> = {
        let mut v: Vec<&str> = IAP_PACZKI.iter().copied().filter(|p| ctx.uzywa(p)).collect();
        v.sort();
        v
    };
    let zewn: Vec<&str> = {
        let mut v: Vec<&str> = PLATNOSCI_ZEWN.iter().copied().filter(|p| ctx.uzywa(p)).collect();
        v.sort();
        v
    };
    if plat.contains("cyfrowe") && iap.is_empty() {
        return Ok(Wynik::nowy(
            30,
            "blad",
            format!(
                "treści cyfrowe w profilu, brak zakupów w aplikacji (biblioteki: {})",
                if zewn.is_empty() {
                    "brak".to_owned()
                } else {
                    zewn.join(", ")
                }
            ),
            "expo-iap / RevenueCat dla treści cyfrowych (Apple 3.1.1)",
        ));
    }
    if !zewn.is_empty() && !plat.is_empty() && !plat.iter().any(|p| p.as_str() == "fizyczne" || p.as_str() == "uslugi")
    {
        return Ok(Wynik::nowy(
            30,
            "blad",
            format!("{} przy płatnościach tylko cyfrowych", zewn.join(", ")),
            "treści cyfrowe tylko przez zakupy w aplikacji",
        ));
    }
    if !iap.is_empty()
        && !plat.is_empty()
        && !plat
            .iter()
            .any(|p| p.as_str() == "cyfrowe" || p.as_str() == "subskrypcja")
    {
        return Ok(Wynik::nowy(
            30,
            "blad",
            format!(
                "zakupy w aplikacji ({}) przy towarach fizycznych / usługach (Apple 3.1.3(e))",
                iap.join(", ")
            ),
            "Stripe, P24, PayU, BLIK dla towarów i usług",
        ));
    }
    if (!zewn.is_empty() || !iap.is_empty()) && !prawda(&ctx.profil) {
        let mut lista = zewn.clone();
        lista.extend(iap.iter().copied());
        return Ok(Wynik::nowy(
            30,
            "?",
            format!(
                "płatności ({}) bez profilu zgodności: nie wiem, co jest sprzedawane",
                lista.join(", ")
            ),
            "podaj --zgodnosc out/zgodnosc.yaml",
        ));
    }
    let mut plat_vec: Vec<&str> = plat.iter().map(String::as_str).collect();
    plat_vec.sort();
    let mut biblioteki = zewn.clone();
    biblioteki.extend(iap.iter().copied());
    Ok(Wynik::nowy(
        30,
        "ok",
        format!(
            "płatności: {}; biblioteki: {}",
            if plat_vec.is_empty() {
                "brak".to_owned()
            } else {
                plat_vec.join(", ")
            },
            if biblioteki.is_empty() {
                "brak".to_owned()
            } else {
                biblioteki.join(", ")
            }
        ),
        "",
    ))
}

pub(crate) fn p31<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    if !prawda(pole(&ctx.funkcje, "tresci_uzytkownikow").unwrap_or(&NULL))
        && !prawda(pole(&ctx.profil, "tresci_uzytkownikow").unwrap_or(&NULL))
    {
        return Ok(Wynik::nowy(31, "ok", "brak treści użytkowników", ""));
    }
    let tekst = ctx.src.iter().map(|(_, t)| t.as_str()).collect::<Vec<_>>().join("\n");
    let wzorce = [
        ("zgłaszanie", r"Zgłoś|zglos"),
        ("blokowanie", r"Zablokuj|zablokuj|blokuj"),
        ("regulamin", r"[Rr]egulamin"),
        ("kontakt", r"kontakt"),
    ];
    let mut brak = Vec::new();
    for (nazwa, wzor) in wzorce {
        let re = Regex::new(wzor).unwrap();
        if !re.is_match(&tekst) {
            brak.push(nazwa);
        }
    }
    if !brak.is_empty() {
        return Ok(Wynik::nowy(
            31,
            "blad",
            format!("treści użytkowników bez: {}", brak.join(", ")),
            "regulamin przed publikacją, „Zgłoś” i „Zablokuj” przy treści, kontakt",
        ));
    }
    Ok(Wynik::nowy(
        31,
        "ok",
        "zgłaszanie, blokowanie, regulamin i kontakt w kodzie",
        "",
    ))
}

pub(crate) fn p32<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let public = ctx.public();
    let rv = pole(&public, "runtimeVersion")
        .filter(|v| prawda(v))
        .cloned()
        .unwrap_or(Value::Object(Map::new()));
    let polityka = match &rv {
        Value::Object(_) => pole(&rv, "policy").cloned().unwrap_or(Value::Null),
        inne => Value::String(format!("stała {}", tekst(inne))),
    };
    let eas = z.czytaj_json(&zlacz(&ctx.kat, "eas.json"))?;
    let eas_mapa = wymagaj_obiekt(&eas, "get")?;
    let build = lub_pusty(eas_mapa.get("build"));
    let prod = lub_pusty(pole(&build, "production"));
    let kanal = pole(&prod, "channel").cloned().unwrap_or(Value::Null);
    if polityka != Value::String("fingerprint".into()) {
        return Ok(Wynik::nowy(
            32,
            "blad",
            format!(
                "runtimeVersion: {} (aktualizacja JS może trafić do builda z innym kodem natywnym)",
                tekst(&polityka)
            ),
            "runtimeVersion { policy: 'fingerprint' } dla buildów sklepowych (szablon)",
        ));
    }
    Ok(Wynik::nowy(
        32,
        "?",
        format!(
            "runtimeVersion fingerprint, kanał {}; przez EAS Update tylko poprawki",
            if prawda(&kanal) {
                tekst(&kanal)
            } else {
                "brak".to_owned()
            }
        ),
        "nowe funkcje w nowej wersji z opisem w notatkach dla recenzenta",
    ))
}

pub(crate) fn p34<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    let a = zlacz(&ctx.kat, "assets");
    let ikona = zlacz(&a, "icon.png");
    if !ikona.exists() {
        zle.push("brak assets/icon.png".to_owned());
    } else {
        let i = z.obraz(&ikona)?;
        let szer = obraz_i64(&i, "szer")?;
        let wys = obraz_i64(&i, "wys")?;
        let alfa = obraz_bool(&i, "alfa")?;
        if (szer, wys) != (1024, 1024) || alfa {
            zle.push(format!(
                "icon.png {szer}×{wys}{} (iOS: 1024×1024 bez alfy)",
                if alfa { ", z kanałem alfa" } else { "" }
            ));
        } else {
            dowody.push("ikona 1024 bez alfy".to_owned());
        }
    }
    for n in [
        "android-icon-foreground.png",
        "android-icon-background.png",
        "android-icon-monochrome.png",
        "splash-icon.png",
    ] {
        if !zlacz(&a, n).exists() {
            zle.push(format!("brak assets/{n}"));
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            34,
            "blad",
            zle.join("; "),
            "`jarvo skrypt aplikacja ustaw` (ikony.cjs: z logo albo inicjałów, bez alfy)",
        ));
    }
    dowody.push("ikona adaptacyjna (3 warstwy)".to_owned());
    dowody.push("ekran startowy".to_owned());
    Ok(Wynik::nowy(34, "ok", dowody.join(", "), ""))
}

pub(crate) fn p35<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let obr = zlacz(&ctx.google_dir, "images");
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    let ikona = zlacz(&obr, "icon.png");
    let promo = zlacz(&obr, "featureGraphic.png");
    if !ikona.exists() {
        zle.push("brak out/sklep/google/pl-PL/images/icon.png".to_owned());
    } else {
        let i = z.obraz(&ikona)?;
        let szer = obraz_i64(&i, "szer")?;
        let wys = obraz_i64(&i, "wys")?;
        let typ = obraz_typ(&i)?;
        let bajty = obraz_i64(&i, "bajty")?;
        if (szer, wys) != (512, 512) || typ != "png" || bajty > 1_048_576 {
            zle.push(format!(
                "icon.png {szer}×{wys} {typ} {} KB (512×512 PNG ≤ 1 MB)",
                bajty / 1024
            ));
        } else {
            dowody.push("ikona 512".to_owned());
        }
    }
    let kand: Vec<PathBuf> = [promo, zlacz(&obr, "featureGraphic.jpg")]
        .into_iter()
        .filter(|p| p.exists())
        .collect();
    if kand.is_empty() {
        zle.push("brak grafiki promocyjnej images/featureGraphic.(png|jpg)".to_owned());
    } else {
        let i = z.obraz(&kand[0])?;
        let szer = obraz_i64(&i, "szer")?;
        let wys = obraz_i64(&i, "wys")?;
        let alfa = obraz_bool(&i, "alfa")?;
        if (szer, wys) != (1024, 500) || alfa {
            zle.push(format!(
                "{} {szer}×{wys}{} (1024×500 bez alfy)",
                nazwa_pliku(&kand[0]),
                if alfa { ", z alfą" } else { "" }
            ));
        } else {
            dowody.push("grafika 1024×500".to_owned());
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            35,
            "blad",
            zle.join("; "),
            "`jarvo skrypt pakiet grafiki <app>`",
        ));
    }
    Ok(Wynik::nowy(35, "ok", dowody.join(", "), ""))
}

pub(crate) fn p36<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    let apple = zlacz_wiele(&ctx.sklep, &["apple", "pl-PL"]);
    let zestawy: Vec<(&str, Vec<PathBuf>)> = ZRZUTY_APPLE
        .iter()
        .map(|(n, _)| (*n, obraz_obraz(&zlacz(&apple, n))))
        .collect();
    let ios69 = zestawy
        .iter()
        .find(|(n, _)| *n == "ios-6.9")
        .map(|(_, v)| v.is_empty())
        .unwrap_or(true);
    let ios65 = zestawy
        .iter()
        .find(|(n, _)| *n == "ios-6.5")
        .map(|(_, v)| v.is_empty())
        .unwrap_or(true);
    if ios69 && ios65 {
        zle.push("brak zrzutów iPhone 6,9″ (1320×2868) ani 6,5″ w out/sklep/apple/pl-PL/".to_owned());
    }
    let public = ctx.public();
    let ios_el = lub_pusty(pole(&public, "ios"));
    if prawda(pole(&ios_el, "supportsTablet").unwrap_or(&NULL)) {
        let ipad = zestawy
            .iter()
            .find(|(n, _)| *n == "ipad-13")
            .map(|(_, v)| v.is_empty())
            .unwrap_or(true);
        if ipad {
            zle.push("aplikacja na iPada (supportsTablet), a brak zrzutów iPad 13″ (2064×2752)".to_owned());
        }
    }
    for (n, pliki) in &zestawy {
        if pliki.is_empty() {
            continue;
        }
        if pliki.len() > 10 {
            zle.push(format!("{n}: {} zrzutów (najwyżej 10)", pliki.len()));
        }
        for p in pliki {
            let i = z.obraz(p)?;
            let szer = obraz_i64(&i, "szer")?;
            let wys = obraz_i64(&i, "wys")?;
            let alfa = obraz_bool(&i, "alfa")?;
            let dozwolone = ZRZUTY_APPLE
                .iter()
                .find(|(nn, _)| nn == n)
                .map(|(_, s)| *s)
                .unwrap_or(&[] as &[(i64, i64)]);
            if !dozwolone.contains(&(szer, wys)) || alfa {
                zle.push(format!(
                    "{n}/{}: {szer}×{wys}{}",
                    nazwa_pliku(p),
                    if alfa { ", alfa" } else { "" }
                ));
            }
        }
        dowody.push(format!("{n}: {}", pliki.len()));
    }
    let telefon = obraz_obraz(&zlacz_wiele(&ctx.google_dir, &["images", "phoneScreenshots"]));
    if !(2..=8).contains(&telefon.len()) {
        zle.push(format!("Google: {} zrzutów telefonu (2–8)", telefon.len()));
    }
    for p in &telefon {
        let i = z.obraz(p)?;
        let szer = obraz_i64(&i, "szer")?;
        let wys = obraz_i64(&i, "wys")?;
        let alfa = obraz_bool(&i, "alfa")?;
        let dl = szer.max(wys);
        let kr = szer.min(wys);
        if !(320 <= kr && dl <= 3840 && dl <= 2 * kr) || alfa {
            zle.push(format!(
                "google/{}: {szer}×{wys}{} (320–3840 px, proporcje ≤ 2:1)",
                nazwa_pliku(p),
                if alfa { ", alfa" } else { "" }
            ));
        }
    }
    if !telefon.is_empty() {
        dowody.push(format!("google telefon: {}", telefon.len()));
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            36,
            "blad",
            zle.iter().take(8).cloned().collect::<Vec<_>>().join("; "),
            "`jarvo skrypt pakiet zrzuty <app>` (kompozycja w dokładnych wymiarach, bez alfy)",
        ));
    }
    Ok(Wynik::nowy(36, "ok", dowody.join(", "), ""))
}

pub(crate) fn p37<Z: Zaleznosci>(
    ctx: &Kontekst,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Wynik, Z::Blad> {
    let meta = z.czytaj_json(&zlacz(&ctx.sklep, "zrzuty.json"))?;
    let meta_mapa = wymagaj_obiekt(&meta, "get")?;
    let mut zle = Vec::new();
    let mut dowody = Vec::new();
    let mut ios = Vec::new();
    for (n, _) in ZRZUTY_APPLE {
        ios.extend(obraz_obraz(&zlacz_wiele(&ctx.sklep, &["apple", "pl-PL", n])));
    }
    for p in &ios {
        let tekst = z.ocr(p, przerwanie)?;
        if let Some(m) = OBCE_PLATFORMY.find(&tekst) {
            zle.push(format!(
                "{}/{}: na zrzucie iOS widać „{}”",
                p.parent()
                    .and_then(|x| x.file_name())
                    .and_then(|x| x.to_str())
                    .unwrap_or(""),
                nazwa_pliku(p),
                m.as_str()
            ));
        }
    }
    let kadry = match meta_mapa.get("kadry") {
        Some(v) if prawda(v) => match v {
            Value::Array(lista) => lista.clone(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", json::typ_pythona(inne)),
                )
                .into());
            }
        },
        _ => Vec::new(),
    };
    static LOGOWANIE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?i)logowan|login|zaloguj|rejestr|start-?screen|splash").unwrap());
    let mut logowanie = Vec::new();
    for k in &kadry {
        let k_mapa = wymagaj_obiekt(k, "get")?;
        let trasa = k_mapa
            .get("trasa")
            .map(wartosc_do_stringa)
            .unwrap_or_else(|| "None".to_owned());
        if LOGOWANIE.is_match(&trasa) {
            logowanie.push(trasa);
        }
    }
    if !kadry.is_empty() && logowanie.len() * 2 >= kadry.len() {
        zle.push(format!(
            "połowa kadrów to logowanie / ekran startowy: {}",
            logowanie.join(", ")
        ));
    }
    if meta_mapa.get("zrodlo").and_then(Value::as_str) == Some("web") {
        dowody.push("źródło: wersja web (przybliżenie): przed wysłaniem przechwyć z buildu (android / ios)".to_owned());
    }
    let mut trasy: Vec<String> = Vec::new();
    for k in &kadry {
        let k_mapa = wymagaj_obiekt(k, "get")?;
        trasy.push(
            k_mapa
                .get("trasa")
                .map(wartosc_do_stringa)
                .unwrap_or_else(|| "None".to_owned()),
        );
    }
    dowody.push(format!(
        "kadry: {}",
        if trasy.is_empty() {
            "brak opisu (out/sklep/zrzuty.json)".to_owned()
        } else {
            trasy.join(", ")
        }
    ));
    if !ios.is_empty() {
        dowody.push(format!("OCR {} zrzutów iOS", ios.len()));
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            37,
            "blad",
            zle.join("; "),
            "kadry z aplikacją w użyciu (korzyść na kadr); bez nazw innych platform na iOS",
        ));
    }
    Ok(Wynik::nowy(
        37,
        "?",
        dowody.join("; "),
        "obejrzyj zrzuty: każdy pokazuje funkcję w użyciu",
    ))
}

pub(crate) fn p39<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    for (k, lim) in LIMITY_APPLE {
        if let Some(Value::String(v)) = pole(&ctx.apple_pl, k)
            && liczba_znakow(v) > lim
        {
            zle.push(format!("App Store {k}: {} > {lim}", liczba_znakow(v)));
        }
    }
    for (k, lim) in LIMITY_GOOGLE {
        if let Some((_, v)) = ctx.google.iter().find(|(kk, _)| kk.as_str() == k)
            && liczba_znakow(v) > lim
        {
            zle.push(format!("Google {k}: {} > {lim}", liczba_znakow(v)));
        }
    }
    let nazwa = tekst_lub_pusty(pole(&ctx.app, "nazwa"));
    if liczba_znakow(&nazwa) > 30 {
        zle.push(format!("nazwa aplikacji: {} > 30", liczba_znakow(&nazwa)));
    }
    if !prawda(&ctx.apple_pl) && ctx.google.is_empty() {
        return Ok(Wynik::nowy(
            39,
            "blad",
            "brak metadanych (store.config.json, out/sklep/google/pl-PL/)",
            "`jarvo skrypt pakiet szkic <app>`, teksty od Studia",
        ));
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            39,
            "blad",
            zle.join("; "),
            "skróć teksty (znaki, nie słowa)",
        ));
    }
    let apple: Vec<String> = ctx
        .apple_pl
        .as_object()
        .map(|m| {
            m.iter()
                .filter(|(k, v)| matches!(v, Value::String(_)) && LIMITY_APPLE.iter().any(|(kk, _)| kk == k))
                .map(|(k, v)| format!("{k} {}", liczba_znakow(&tekst(v))))
                .collect()
        })
        .unwrap_or_default();
    let google: Vec<String> = ctx
        .google
        .iter()
        .map(|(k, v)| format!("{} {}", k.strip_suffix(".txt").unwrap_or(k.as_str()), liczba_znakow(v)))
        .collect();
    Ok(Wynik::nowy(
        39,
        "ok",
        format!("App Store: {}; Google: {}", apple.join(", "), google.join(", ")),
        "",
    ))
}

pub(crate) fn p40<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let slowa = pole(&ctx.apple_pl, "keywords").cloned().unwrap_or(Value::Null);
    if !prawda(&slowa) {
        return Ok(Wynik::nowy(
            40,
            "blad",
            "brak słów kluczowych App Store (apple.info.pl-PL.keywords)",
            "`jarvo skrypt pakiet szkic`, słowa od Studia",
        ));
    }
    let lista: Vec<String> = match &slowa {
        Value::Array(a) => a.iter().map(tekst).collect(),
        inne => tekst(inne).split(',').map(|s| system::py_strip(s).to_owned()).collect(),
    };
    let bajty = lista.join(",").len();
    let mut zle = Vec::new();
    if bajty > 100 {
        zle.push(format!("{bajty} bajtów > 100 (polska litera z ogonkiem to 2 bajty)"));
    }
    let krotkie: Vec<&String> = lista.iter().filter(|s| liczba_znakow(s.as_str()) <= 2).collect();
    if !krotkie.is_empty() {
        zle.push(format!(
            "za krótkie: {}",
            krotkie.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    static SP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)\b(sp|z|o|s\.a)\b").unwrap());
    let nazwa = tekst_lub_pusty(pole(&ctx.app, "nazwa"));
    let firma = tekst_lub_pusty(pole(&ctx.firma, "nazwa"));
    let razem = format!("{nazwa} {}", SP.replace_all(&firma, ""));
    static WYRAZ: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w{3,}").unwrap());
    let zakazane: HashSet<String> = WYRAZ.find_iter(&razem).map(|m| zloz_u(m.as_str())).collect();
    let powt: Vec<&String> = lista
        .iter()
        .filter(|s| zakazane.contains(&zloz_u(s.as_str())))
        .collect();
    if !powt.is_empty() {
        zle.push(format!(
            "nazwa aplikacji lub firmy w słowach (już się liczy): {}",
            powt.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    let obce: Vec<&String> = lista.iter().filter(|s| w_konkurencji(&zloz_u(s.as_str()))).collect();
    if !obce.is_empty() {
        zle.push(format!(
            "nazwy innych firm lub platform: {}",
            obce.iter().map(|s| s.as_str()).collect::<Vec<_>>().join(", ")
        ));
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            40,
            "blad",
            zle.join("; "),
            "słowa po przecinku bez spacji, bez nazwy i konkurencji, ≤ 100 bajtów",
        ));
    }
    Ok(Wynik::nowy(
        40,
        "ok",
        format!("{} słów, {bajty} bajtów", lista.len()),
        "",
    ))
}

pub(crate) fn p41<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    let metadane = ctx.metadane_teksty();
    static WIELKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-ZĄĆĘŁŃÓŚŹŻ]{4,}\b").unwrap());
    for (k, v) in &metadane {
        if k.ends_with("Url") || k.ends_with("keywords") {
            continue;
        }
        let t = tekst(v);
        let tytul = matches!(
            k.as_str(),
            "apple.title" | "apple.subtitle" | "google.title.txt" | "google.short_description.txt"
        );
        if k.starts_with("apple.")
            && let Some(m) = ma_obca_platforme(&t)
        {
            zle.push(format!("{k}: „{m}” na karcie iOS"));
        }
        let mocne: Vec<String> = ZAKAZANE
            .find_iter(&t)
            .map(|m| m.as_str().to_owned())
            .filter(|x| tytul || czy_zakazane_mocne(x))
            .collect();
        if !mocne.is_empty() {
            let uniq = jedyne_wartosci(mocne);
            zle.push(format!(
                "{k}: {}",
                uniq.iter().map(|x| format!("„{x}”")).collect::<Vec<_>>().join(", ")
            ));
        }
        if EMOJI.is_match(&t) && (tytul || EMOJI.find_iter(&t).count() > 3) {
            zle.push(format!("{k}: emoji"));
        }
        let duze: Vec<String> = WIELKIE
            .find_iter(&t)
            .map(|m| m.as_str().to_owned())
            .filter(|w| !SKROTY.contains(&w.as_str()))
            .collect();
        if !duze.is_empty() && (tytul || duze.len() > 2) {
            zle.push(format!(
                "{k}: WIELKIE LITERY ({})",
                duze.iter().take(3).cloned().collect::<Vec<_>>().join(", ")
            ));
        }
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            41,
            "blad",
            zle.iter().take(8).cloned().collect::<Vec<_>>().join("; "),
            "opis korzyści bez superlatyw, cen, emoji i nazw innych platform",
        ));
    }
    Ok(Wynik::nowy(
        41,
        "ok",
        format!("{} pól metadanych bez zakazanych słów", metadane.len()),
        "",
    ))
}

pub(crate) fn p42<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let mut zle = Vec::new();
    if !prawda(&ctx.apple_pl) {
        zle.push("brak apple.info.pl-PL w store.config.json".to_owned());
    } else if !prawda(pole(&ctx.apple_pl, "title").unwrap_or(&NULL)) {
        zle.push("brak nazwy App Store pl-PL".to_owned());
    }
    if !ctx
        .google
        .iter()
        .any(|(k, v)| k.as_str() == "title.txt" && !v.is_empty())
    {
        zle.push("brak karty Google pl-PL (out/sklep/google/pl-PL/title.txt)".to_owned());
    }
    let public = ctx.public();
    let ios = lub_pusty(pole(&public, "ios"));
    let region = pole(&ios, "infoPlist")
        .and_then(|ip| pole(ip, "CFBundleDevelopmentRegion"))
        .cloned()
        .unwrap_or(Value::Null);
    let locales = lub_pusty(pole(&public, "locales"));
    let ma_pl = locales.as_object().is_some_and(|m| m.contains_key("pl"))
        || locales
            .as_array()
            .is_some_and(|a| a.iter().any(|v| v.as_str() == Some("pl")));
    if region != Value::String("pl".into()) && !ma_pl {
        zle.push("aplikacja bez polskiej lokalizacji (CFBundleDevelopmentRegion / locales.pl)".to_owned());
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            42,
            "blad",
            zle.join("; "),
            "`jarvo skrypt pakiet szkic <app>`",
        ));
    }
    let tytul_apple = pole(&ctx.apple_pl, "title")
        .map(tekst)
        .unwrap_or_else(|| "None".to_owned());
    let tytul_google = ctx
        .google
        .iter()
        .find(|(k, _)| k.as_str() == "title.txt")
        .map(|(_, v)| v.clone())
        .unwrap_or_default();
    Ok(Wynik::nowy(
        42,
        "ok",
        format!("pl-PL: „{tytul_apple}” / „{tytul_google}”"),
        "",
    ))
}

pub(crate) fn p44<Z: Zaleznosci>(ctx: &Kontekst, _z: &mut Z) -> Result<Wynik, Z::Blad> {
    let notatki = tekst_lub_pusty(pole(&ctx.review, "notes"));
    if notatki.is_empty() {
        return Ok(Wynik::nowy(
            44,
            "blad",
            "brak apple.review.notes w store.config.json",
            "notatki po angielsku: funkcje, ścieżka testu, konto demo",
        ));
    }
    let mut zle = Vec::new();
    if notatki.len() > 4000 {
        zle.push(format!("{} bajtów > 4000", notatki.len()));
    }
    let ang = ANGIELSKIE.find_iter(&notatki).count();
    let pol = POLSKIE_SLOWA.find_iter(&notatki).count();
    if ang < 8 || pol * 3 > ang {
        zle.push(format!("nie po angielsku (słowa angielskie {ang}, polskie {pol})"));
    }
    static KROKI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(^|\n)\s*(\d+[.)]|-|\*)\s").unwrap());
    if !KROKI.is_match(&notatki) {
        zle.push("bez kroków ścieżki testu (lista)".to_owned());
    }
    if liczba_znakow(&notatki) < 120 {
        zle.push("za ogólne (Apple 2.3.1(a): ogólne opisy są odrzucane)".to_owned());
    }
    if !zle.is_empty() {
        return Ok(Wynik::nowy(
            44,
            "blad",
            zle.join("; "),
            "`jarvo skrypt pakiet szkic` daje szablon notatek; uzupełnij ścieżkę testu konkretnej wersji",
        ));
    }
    Ok(Wynik::nowy(
        44,
        "?",
        format!("notatki: {} znaków, po angielsku, z krokami", liczba_znakow(&notatki)),
        "przeczytaj: ścieżka pasuje do tej wersji",
    ))
}

pub(crate) fn sprawdz_punkt<Z: Zaleznosci>(
    nr: i64,
    ctx: &Kontekst,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Wynik, Z::Blad> {
    match nr {
        3 => p3(ctx, z),
        4 => p4(ctx, z),
        5 => p5(ctx, z),
        6 => p6(ctx, z),
        7 => p7(ctx, z),
        8 => p8(ctx, z),
        9 => p9(ctx, z),
        10 => p10(ctx, z, None),
        11 => p11(ctx, z),
        12 => p12(ctx, z),
        13 => p13(ctx, z),
        14 => p14(ctx, z),
        15 => p15(ctx, z),
        16 => p16(ctx, z),
        17 => p17(ctx, z),
        18 => p18(ctx, z),
        19 => p19(ctx, z),
        20 => p20(ctx, z),
        21 => p21(ctx, z),
        22 => p22(ctx, z),
        23 => p23(ctx, z),
        24 => p24(ctx, z),
        25 => p25(ctx, z),
        26 => p26(ctx, z),
        27 => p27(ctx, z),
        28 => p28(ctx, z),
        29 => p29(ctx, z),
        30 => p30(ctx, z),
        31 => p31(ctx, z),
        32 => p32(ctx, z),
        34 => p34(ctx, z),
        35 => p35(ctx, z),
        36 => p36(ctx, z),
        37 => p37(ctx, z, przerwanie),
        39 => p39(ctx, z),
        40 => p40(ctx, z),
        41 => p41(ctx, z),
        42 => p42(ctx, z),
        44 => p44(ctx, z),
        _ => Err(Blad::komunikat(Rodzaj::BrakKlucza, nr.to_string()).into()),
    }
}

pub(crate) fn czy_sprawdzany(nr: i64) -> bool {
    !matches!(nr, 1 | 2 | 33 | 38 | 43)
}

pub(crate) fn punkty_wyuczone<Z: Zaleznosci>(ctx: &Kontekst, z: &mut Z) -> Result<Vec<Value>, Z::Blad> {
    let kontrole = match z.wyuczone()? {
        Ok(k) => k,
        Err(e) => {
            return Ok(vec![obiekt(vec![
                ("nr", Value::String("N?".to_owned())),
                ("grupa", Value::String("N".to_owned())),
                ("tryb", Value::String("auto".to_owned())),
                ("tytul", Value::String("kontrole wyuczone".to_owned())),
                ("podstawa", Value::String(String::new())),
                ("stan", Value::String("?".to_owned())),
                ("znak", Value::String("?".to_owned())),
                (
                    "dowod",
                    Value::String(format!("nie wczytano _nauka/odrzucenia.yaml: {e}")),
                ),
                ("poprawka", Value::String("popraw plik nauki".to_owned())),
            ])]);
        }
    };
    let mut out = Vec::new();
    for k in kontrole {
        let k_mapa = wymagaj_obiekt(&k, "get")?;
        let wzorzec = match k_mapa.get("wzorzec") {
            None => continue,
            Some(Value::String(s)) if s.is_empty() => continue,
            Some(Value::String(s)) => s.clone(),
            Some(v) if !prawda(v) => continue,
            Some(_) => {
                return Err(
                    Blad::komunikat(Rodzaj::ZlyTyp, "first argument must be string or compiled pattern").into(),
                );
            }
        };
        let wz =
            Regex::new(&format!("(?i){wzorzec}")).map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, e.to_string()))?;
        let gdzie = match k_mapa.get("gdzie") {
            None => "oba",
            Some(Value::String(s)) => s.as_str(),
            _ => "",
        };
        let mut zrodla: Vec<(String, String)> = Vec::new();
        if gdzie == "src" || gdzie == "oba" {
            for (n, t) in &ctx.src {
                zrodla.push((n.clone(), bez_komentarzy(t)));
            }
        }
        if gdzie == "metadane" || gdzie == "oba" {
            for (n, t) in ctx.metadane_teksty() {
                if let Some((_, v)) = zrodla.iter_mut().find(|(nn, _)| *nn == n) {
                    *v = tekst(&t);
                } else {
                    zrodla.push((n, tekst(&t)));
                }
            }
        }
        let mut trafienia = Vec::new();
        for (n, t) in &zrodla {
            if let Some(m) = wz.find(t) {
                trafienia.push(format!("{n}: {}", m.as_str()));
            }
        }
        let id = wymagaj(&k, "id")?.clone();
        let opis = wymagaj(&k, "opis")?.clone();
        let wytyczna = tekst(wymagaj(&k, "wytyczna")?);
        let data = tekst(wymagaj(&k, "data")?);
        let poprawka = wymagaj(&k, "poprawka")?.clone();
        out.push(obiekt(vec![
            ("nr", id),
            ("grupa", Value::String("N".to_owned())),
            ("tryb", Value::String("auto".to_owned())),
            ("tytul", opis),
            ("podstawa", Value::String(format!("{wytyczna} (odrzucenie {data})"))),
            (
                "stan",
                Value::String(if trafienia.is_empty() { "ok" } else { "blad" }.to_owned()),
            ),
            (
                "znak",
                Value::String(if trafienia.is_empty() { "✓" } else { "✗" }.to_owned()),
            ),
            (
                "dowod",
                Value::String(if trafienia.is_empty() {
                    format!("brak /{wzorzec}/")
                } else {
                    trafienia.iter().take(5).cloned().collect::<Vec<_>>().join("; ")
                }),
            ),
            ("poprawka", poprawka),
        ]));
    }
    Ok(out)
}

pub(crate) fn sprawdz<Z: Zaleznosci>(
    ctx: &Kontekst,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Z::Blad> {
    let potw_mapa = wymagaj_obiekt(&ctx.potw, "get")?;
    let mut wyniki: Vec<Value> = Vec::new();
    for (nr, grupa, tryb, tytul, podstawa) in PUNKTY {
        przerwanie().map_err(Blad::bez_sciezki)?;
        let w = if czy_sprawdzany(nr) {
            match sprawdz_punkt(nr, ctx, z, przerwanie) {
                Ok(w) => w,
                Err(e) if z.lapany_w_punkcie(&e) => Wynik::nowy(
                    nr,
                    "?",
                    format!(
                        "sprawdzenie nie powiodło się: {}: {}",
                        z.klasa_bledu(&e),
                        z.tekst_bledu(&e)
                    ),
                    "sprawdź ręcznie i zgłoś błąd skryptu",
                ),
                Err(e) => return Err(e),
            }
        } else {
            Wynik::nowy(
                nr,
                "recznie",
                RECZNE_PODPOWIEDZI
                    .iter()
                    .find(|(n, _)| *n == nr)
                    .map(|(_, s)| *s)
                    .unwrap_or(""),
                "",
            )
        };
        let potw = potw_mapa.get(&nr.to_string()).cloned().unwrap_or(Value::Null);
        let w = if prawda(&potw) && (w.stan == "?" || w.stan == "recznie") {
            let potw_obiekt = wymagaj_obiekt(&potw, "get")?;
            let kto = potw_obiekt
                .get("kto")
                .map(wartosc_do_stringa)
                .unwrap_or_else(|| "None".to_owned());
            let kiedy = potw_obiekt.get("kiedy").map(wartosc_do_stringa).unwrap_or_default();
            let uwaga = potw_obiekt.get("uwaga").map(wartosc_do_stringa).unwrap_or_default();
            Wynik::nowy(
                nr,
                "ok",
                format!("potwierdził {kto} {kiedy}: {uwaga} (dowód: {})", w.dowod),
                "",
            )
        } else {
            w
        };
        let znak = ZNAKI
            .iter()
            .find(|(s, _)| *s == w.stan.as_str())
            .map(|(_, z)| *z)
            .unwrap_or("");
        wyniki.push(obiekt(vec![
            ("nr", Value::Number(nr.into())),
            ("grupa", Value::String(grupa.to_owned())),
            ("tryb", Value::String(tryb.to_owned())),
            ("tytul", Value::String(tytul.to_owned())),
            ("podstawa", Value::String(podstawa.to_owned())),
            ("stan", Value::String(w.stan)),
            ("znak", Value::String(znak.to_owned())),
            ("dowod", Value::String(w.dowod)),
            ("poprawka", Value::String(w.poprawka)),
        ]));
    }
    wyniki.extend(punkty_wyuczone(ctx, z)?);
    let mut liczby = Map::new();
    for (s, _) in ZNAKI {
        let ile = wyniki.iter().filter(|w| pole_tekst(w, "stan") == Some(s)).count();
        liczby.insert(s.to_owned(), Value::Number((ile as i64).into()));
    }
    let blokujace: Vec<Value> = wyniki
        .iter()
        .filter(|w| pole_tekst(w, "stan") == Some("blad") && pole_tekst(w, "tryb") == Some("auto"))
        .map(|w| pole(w, "nr").cloned().unwrap_or(Value::Null))
        .collect();
    let liczba_ok = liczby.get("ok").and_then(Value::as_i64).unwrap_or(0);
    let liczba_blad = liczby.get("blad").and_then(Value::as_i64).unwrap_or(0);
    let liczba_q = liczby.get("?").and_then(Value::as_i64).unwrap_or(0);
    let liczba_recznie = liczby.get("recznie").and_then(Value::as_i64).unwrap_or(0);
    let mut buildy = Map::new();
    for (k, b) in &ctx.builds {
        buildy.insert(k.clone(), Value::String(nazwa_pliku(&b.sciezka)));
    }
    let aplikacja = jako_posix(&ctx.kat);
    let data = z.dzis()?;
    let konfiguracja = pole(&ctx.cfg, "zrodlo").cloned().unwrap_or(Value::Null);
    Ok(obiekt(vec![
        ("aplikacja", Value::String(aplikacja)),
        ("data", Value::String(data)),
        ("konfiguracja", konfiguracja),
        ("buildy", Value::Object(buildy)),
        ("wyniki", Value::Array(wyniki.clone())),
        ("liczby", Value::Object(liczby)),
        ("blokujace", Value::Array(blokujace.clone())),
        ("gotowe_do_wyslania", Value::Bool(liczba_ok == wyniki.len() as i64)),
        (
            "podsumowanie",
            Value::String(format!(
                "{liczba_ok} ✓, {liczba_blad} ✗ ({} blokuje), {liczba_q} ? do oceny, {liczba_recznie} ☐ dla właściciela",
                blokujace.len()
            )),
        ),
    ]))
}

pub(crate) fn raport_md<Z: Zaleznosci>(r: &Value, z: &mut Z) -> Result<String, Z::Blad> {
    let aplikacja = wymagaj(r, "aplikacja")?;
    let data = wymagaj(r, "data")?;
    let podsumowanie = wymagaj(r, "podsumowanie")?;
    let konfiguracja = wymagaj(r, "konfiguracja")?;
    let buildy_mapa = wymagaj_obiekt(wymagaj(r, "buildy")?, "items")?;
    let buildy = buildy_mapa
        .iter()
        .map(|(k, v)| format!("{k} {}", tekst(v)))
        .collect::<Vec<_>>()
        .join(", ");
    let buildy = if buildy.is_empty() {
        "brak (punkty buildów sprawdzi --aab/--ipa)".to_owned()
    } else {
        buildy
    };
    let mut l = vec![
        format!(
            "# Lista kontrolna sklepów: {}",
            nazwa_path(Path::new(&tekst(aplikacja)))
        ),
        String::new(),
        format!(
            "{} · {} · konfiguracja: {} · buildy: {buildy}",
            tekst(data),
            tekst(podsumowanie),
            tekst(konfiguracja)
        ),
        String::new(),
    ];
    let blokujace = wymagaj(r, "blokujace")?;
    if prawda(blokujace) {
        let lista = match blokujace {
            Value::Array(lista) => lista,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", json::typ_pythona(inne)),
                )
                .into());
            }
        };
        if !lista.is_empty() {
            l.push(format!(
                "**Blokuje wysłanie:** punkty {}.",
                lista.iter().map(tekst).collect::<Vec<_>>().join(", ")
            ));
            l.push(String::new());
        }
    }
    let wyniki = wymagaj(r, "wyniki")?;
    let wyniki = match wyniki {
        Value::Array(lista) => lista,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", json::typ_pythona(inne)),
            )
            .into());
        }
    };
    for (g, nazwa) in GRUPY {
        let mut ma_grupe = false;
        for w in wyniki {
            if wymagaj(w, "grupa")?.as_str() == Some(g) {
                ma_grupe = true;
                break;
            }
        }
        if !ma_grupe {
            continue;
        }
        l.push(format!("## {g}. {nazwa}"));
        l.push(String::new());
        l.push("| # | | Sprawdzenie | Tryb | Dowód | Poprawka | Podstawa |".to_owned());
        l.push("|---|---|---|---|---|---|---|".to_owned());
        for w in wyniki {
            if wymagaj(w, "grupa")?.as_str() != Some(g) {
                continue;
            }
            let nr = tekst(wymagaj(w, "nr")?);
            let znak = tekst(wymagaj(w, "znak")?);
            let tytul = tekst(wymagaj(w, "tytul")?);
            let tryb = tekst(wymagaj(w, "tryb")?);
            let dowod = tekst(wymagaj(w, "dowod")?);
            let poprawka = tekst(wymagaj(w, "poprawka")?);
            let podstawa = tekst(wymagaj(w, "podstawa")?);
            let tytul = z.md_komorka(&tytul)?;
            let dowod = z.md_komorka(&dowod)?;
            let poprawka = z.md_komorka(&poprawka)?;
            let podstawa = z.md_komorka(&podstawa)?;
            l.push(format!(
                "| {nr} | {znak} | {tytul} | {tryb} | {dowod} | {poprawka} | {podstawa} |"
            ));
        }
        l.push(String::new());
    }
    l.push("✓ zaliczone · ✗ błąd · ? do oceny człowieka · ☐ punkt dla właściciela w konsoli sklepu. Potwierdzenie: `jarvo skrypt sklep_check potwierdz <app> <nr> --kto … --uwaga …`.".to_owned());
    Ok(format!("{}\n", l.join("\n")))
}

pub(crate) fn potwierdz<Z: Zaleznosci>(kat: &Path, nr: i64, kto: &str, uwaga: &str, z: &mut Z) -> Result<Value, Z::Blad> {
    let tryb = PUNKTY
        .iter()
        .find(|p| p.0 == nr)
        .map(|p| p.2)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, format!("punkt {nr} nie istnieje")))?;
    if tryb == "auto" {
        return Err(Blad::komunikat(
            Rodzaj::SystemExit,
            format!("punkt {nr} jest automatyczny: poprawia się go w aplikacji, nie potwierdza"),
        )
        .into());
    }
    let uwaga_strip = system::py_strip(uwaga);
    if liczba_znakow(uwaga_strip) < 10 {
        return Err(Blad::komunikat(
            Rodzaj::SystemExit,
            "uwaga: co sprawdzono i gdzie (co najmniej 10 znaków)",
        )
        .into());
    }
    let p = zlacz_wiele(kat, &["out", "sklep", "potwierdzenia.json"]);
    let dane = z.czytaj_json(&p)?;
    let mut mapa = match dane {
        Value::Object(m) => m,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("dane potwierdzeń nie są słownikiem: {}", json::typ_pythona(&inne)),
            )
            .into());
        }
    };
    let klucz = nr.to_string();
    let wpis = obiekt(vec![
        ("kto", Value::String(kto.to_owned())),
        ("kiedy", Value::String(z.teraz_minuty()?)),
        ("uwaga", Value::String(uwaga_strip.to_owned())),
    ]);
    mapa.insert(klucz.clone(), wpis.clone());
    z.zapisz(&p, &dumps(&Value::Object(mapa), false, false, Some(2)))?;
    Ok(wpis)
}

pub(crate) fn rozwin_sciezke(tekst: &str) -> Result<PathBuf, Blad> {
    system::realpath(std::ffi::OsStr::new(tekst)).map_err(Blad::bez_sciezki)
}

#[derive(Debug)]
pub struct Opcje {
    pub app: String,
    pub aab: Option<String>,
    pub ipa: Option<String>,
    pub apk: Option<String>,
    pub zgodnosc: Option<String>,
    pub bez_sieci: bool,
    pub json: bool,
}

pub trait Wyjscie<E> {
    fn wypisz(&mut self, tekst: &str) -> Result<(), E>;
    fn blad(&mut self, tekst: &str) -> Result<(), E>;
}

pub fn uruchom<Z: Zaleznosci, W: Wyjscie<Z::Blad>>(
    opcje: &Opcje,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
    wyjscie: &mut W,
) -> Result<i32, Z::Blad> {
    let kat = system::realpath(std::ffi::OsStr::new(opcje.app.as_str())).map_err(Blad::bez_sciezki)?;
    if !zlacz(&kat, "jarvo.app.json").exists() {
        wyjscie.blad(&format!(
            "✗ {}: brak jarvo.app.json (to nie aplikacja z szablonu JARVO)",
            tekst_sciezki(&kat)
        ))?;
        return Ok(2);
    }
    let t0 = SystemTime::now();
    let budowa = (|| -> Result<Kontekst, Z::Blad> {
        let aab = opcje.aab.as_deref().filter(|s| !s.is_empty()).map(Path::new);
        let ipa = opcje.ipa.as_deref().filter(|s| !s.is_empty()).map(Path::new);
        let apk = opcje.apk.as_deref().filter(|s| !s.is_empty()).map(Path::new);
        let builds = znajdz_buildy(&kat, aab, ipa, apk)?;
        let profil = wczytaj_profil(&kat, opcje.zgodnosc.as_deref(), z)?;
        let cfg = konfiguracja(&kat, z, przerwanie)?;
        Kontekst::nowy(&kat, !opcje.bez_sieci, builds, profil, cfg, z)
    })();
    let ctx = match budowa {
        Ok(c) => c,
        Err(e) if z.lapany_blad(&e) => {
            wyjscie.blad(&format!("✗ {}", z.tekst_bledu(&e)))?;
            return Ok(2);
        }
        Err(e) => return Err(e),
    };
    let mut r = sprawdz(&ctx, z, przerwanie)?;
    let sekundy = match t0.elapsed() {
        Ok(d) => d.as_secs_f64(),
        Err(e) => -e.duration().as_secs_f64(),
    };
    let czas = json::zaokraglij(sekundy, 1);
    if let Some(m) = r.as_object_mut() {
        m.insert(
            "czas_s".to_owned(),
            serde_json::Number::from_f64(czas)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
    }
    let json_tekst = dumps(&r, false, false, Some(2));
    z.zapisz(&zlacz_wiele(&kat, &["out", "sklep", "check.json"]), &json_tekst)?;
    let md = raport_md(&r, z)?;
    z.zapisz(&zlacz_wiele(&kat, &["out", "sklep", "CHECK.md"]), &md)?;
    match z.galeria(&kat)? {
        Ok(()) => {}
        Err(msg) => wyjscie.blad(&format!("(galeria: {msg})"))?,
    }
    let wyjscie_tekst = if opcje.json { json_tekst } else { raport_md(&r, z)? };
    wyjscie.wypisz(&wyjscie_tekst)?;
    let podsumowanie = pole(&r, "podsumowanie").map(tekst).unwrap_or_default();
    let czas_tekst = pole(&r, "czas_s").map(wartosc_do_stringa).unwrap_or_default();
    wyjscie.blad(&format!("{podsumowanie} · {czas_tekst} s · out/sklep/CHECK.md"))?;
    let blokuje = pole(&r, "blokujace")
        .and_then(Value::as_array)
        .is_some_and(|a| !a.is_empty());
    Ok(if blokuje { 1 } else { 0 })
}

fn akcja_pozycyjna(dest: &str, metavar: Option<&str>, typ: &str, wybory: Value) -> Value {
    serde_json::json!({
        "flagi": [],
        "dest": dest,
        "nargs": null,
        "metavar": metavar,
        "wybory": wybory,
        "wymagane": true,
        "pomoc": null,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": null
    })
}

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    nargs: Option<&str>,
    wymagane: bool,
    akcja: &str,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    serde_json::json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": "str",
        "domyslna": domyslna
    })
}

fn akcja_pomocy() -> Value {
    akcja_opcji(
        &["-h", "--help"],
        "help",
        Some("0"),
        false,
        "_HelpAction",
        Value::String("==SUPPRESS==".to_owned()),
        Some("show this help message and exit"),
    )
}

/// Schemat argparse `jarvo skrypt sklep_check` dla `jarvo_argumenty::parsuj_skrypt` (jak `parser.json`).
pub fn schemat_argumentow(prog: &str) -> Value {
    let opcje = [
        akcja_pomocy(),
        akcja_opcji(&["--aab"], "aab", None, false, "_StoreAction", Value::Null, None),
        akcja_opcji(&["--ipa"], "ipa", None, false, "_StoreAction", Value::Null, None),
        akcja_opcji(&["--apk"], "apk", None, false, "_StoreAction", Value::Null, None),
        akcja_opcji(
            &["--zgodnosc"],
            "zgodnosc",
            None,
            false,
            "_StoreAction",
            Value::Null,
            None,
        ),
        akcja_opcji(
            &["--bez-sieci"],
            "bez_sieci",
            Some("0"),
            false,
            "_StoreTrueAction",
            Value::Bool(false),
            None,
        ),
        akcja_opcji(
            &["--json"],
            "json",
            Some("0"),
            false,
            "_StoreTrueAction",
            Value::Bool(false),
            None,
        ),
    ];
    serde_json::json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": prog,
        "opis": DOC,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("app", None, "str", Value::Null)]
            },
            {
                "tytul": "options",
                "akcje": opcje
            }
        ]
    })
}

/// Schemat argparse `jarvo skrypt sklep_check potwierdz` dla `jarvo_argumenty::parsuj_skrypt`.
pub fn schemat_potwierdz() -> Value {
    let wybory = Value::Array((1..=44).map(|n| Value::Number(n.into())).collect());
    let opcje = [
        akcja_pomocy(),
        akcja_opcji(&["--kto"], "kto", None, true, "_StoreAction", Value::Null, None),
        akcja_opcji(&["--uwaga"], "uwaga", None, true, "_StoreAction", Value::Null, None),
    ];
    serde_json::json!({
        "skrypt": true,
        "prog": "jarvo skrypt sklep_check potwierdz",
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    akcja_pozycyjna("app", None, "str", Value::Null),
                    akcja_pozycyjna("nr", Some("NR"), "int", wybory)
                ]
            },
            {
                "tytul": "options",
                "akcje": opcje
            }
        ]
    })
}

/// Pola CLI z `jarvo_argumenty::parsuj_skrypt` jako opcje sprawdzania.
pub fn opcje_z_pol(pola: &Map<String, Value>) -> Opcje {
    let tekst = |klucz: &str| pola.get(klucz).and_then(Value::as_str).map(str::to_owned);
    Opcje {
        app: tekst("app").unwrap_or_default(),
        aab: tekst("aab"),
        ipa: tekst("ipa"),
        apk: tekst("apk"),
        zgodnosc: tekst("zgodnosc"),
        bez_sieci: pola.get("bez_sieci").and_then(Value::as_bool).unwrap_or(false),
        json: pola.get("json").and_then(Value::as_bool).unwrap_or(false),
    }
}

/// Polecenie `potwierdz` z pól `jarvo_argumenty::parsuj_skrypt`.
pub fn uruchom_potwierdz<Z: Zaleznosci, W: Wyjscie<Z::Blad>>(
    pola: &Map<String, Value>,
    z: &mut Z,
    wyjscie: &mut W,
) -> Result<i32, Z::Blad> {
    let app = pola.get("app").and_then(Value::as_str).unwrap_or_default();
    let nr = pola.get("nr").and_then(Value::as_i64).unwrap_or_default();
    let kto = pola.get("kto").and_then(Value::as_str).unwrap_or_default();
    let uwaga = pola.get("uwaga").and_then(Value::as_str).unwrap_or_default();
    let kat = system::realpath(OsStr::new(app)).map_err(Blad::bez_sciezki)?;
    let v = potwierdz(&kat, nr, kto, uwaga, z)?;
    wyjscie.wypisz(&dumps(&v, false, false, None))?;
    Ok(0)
}
pub(crate) fn konfiguracja<Z: Zaleznosci>(
    kat: &Path,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, Z::Blad> {
    if zlacz_wiele(kat, &["node_modules", "expo"]).exists() {
        let mut out = Map::new();
        for typ in ["public", "introspect"] {
            let argv = z.polecenie(&[
                "npx".to_owned(),
                "expo".to_owned(),
                "config".to_owned(),
                "--type".to_owned(),
                typ.to_owned(),
                "--json".to_owned(),
            ])?;
            if argv.is_empty() {
                return Err(Blad::komunikat(Rodzaj::System, "puste polecenie").into());
            }
            let mut cmd = Command::new(&argv[0]);
            cmd.args(&argv[1..]);
            cmd.current_dir(kat);
            cmd.env("CI", "1");
            cmd.env("EXPO_NO_TELEMETRY", "1");
            let wynik = proces::wynik::<io::Error>(
                &mut cmd,
                Duration::from_secs(LIMIT_NPX.unsigned_abs()),
                false,
                None,
                przerwanie,
                &mut proces::spij::<io::Error>,
            )
            .map_err(Blad::bez_sciezki)?;
            let out_procesu = match wynik {
                Ok(Some(o)) => o,
                Ok(None) => return Err(blad_limitu_czasu(&argv, LIMIT_NPX).into()),
                Err(e) => return Err(Blad::systemu(e, Path::new(argv[0].as_str())).into()),
            };
            let kod = proces::kod(out_procesu.status);
            let stdout = proces::tekst(&out_procesu.stdout);
            let stderr = proces::tekst(&out_procesu.stderr);
            if kod != 0 {
                let razem = format!("{stdout}{stderr}");
                let przyciety = system::py_strip(&razem);
                return Err(Blad::komunikat(
                    Rodzaj::Runtime,
                    format!("expo config --type {typ}: {}", ostatnie_znaki(przyciety, 600)),
                )
                .into());
            }
            let od = if let Some(i) = stdout.find('{') {
                &stdout[i..]
            } else if stdout.is_empty() {
                ""
            } else {
                let idx = stdout.char_indices().last().map(|(i, _)| i).unwrap_or(0);
                &stdout[idx..]
            };
            let wartosc = parsuj_json(od)?;
            out.insert(typ.to_owned(), wartosc);
        }
        out.insert("zrodlo".to_owned(), Value::String("expo config".to_owned()));
        return Ok(Value::Object(out));
    }
    let app = z.czytaj_json(&zlacz(kat, "jarvo.app.json"))?;
    let uprawnienia_ios = lub_pusty(pole(&app, "uprawnienia_ios"));
    let mut info_plist = Map::new();
    info_plist.insert("CFBundleDevelopmentRegion".to_owned(), Value::String("pl".to_owned()));
    if let Some(m) = uprawnienia_ios.as_object() {
        for (k, v) in m {
            info_plist.insert(k.clone(), v.clone());
        }
    }
    let cfg = obiekt(vec![
        ("name", pole(&app, "nazwa").cloned().unwrap_or(Value::Null)),
        ("version", pole(&app, "wersja").cloned().unwrap_or(Value::Null)),
        (
            "runtimeVersion",
            obiekt(vec![("policy", Value::String("fingerprint".to_owned()))]),
        ),
        (
            "ios",
            obiekt(vec![
                (
                    "bundleIdentifier",
                    pole(&app, "bundle_ios").cloned().unwrap_or(Value::Null),
                ),
                ("supportsTablet", pole(&app, "tablet").cloned().unwrap_or(Value::Null)),
                ("config", obiekt(vec![("usesNonExemptEncryption", Value::Bool(false))])),
                ("infoPlist", Value::Object(info_plist)),
            ]),
        ),
        (
            "android",
            obiekt(vec![
                ("package", pole(&app, "pakiet_android").cloned().unwrap_or(Value::Null)),
                (
                    "blockedPermissions",
                    pole(&app, "zablokowane_uprawnienia_android")
                        .filter(|v| prawda(v))
                        .cloned()
                        .unwrap_or_else(|| Value::Array(Vec::new())),
                ),
            ]),
        ),
        (
            "locales",
            obiekt(vec![("pl", Value::String("./locales/pl.json".to_owned()))]),
        ),
        (
            "plugins",
            pole(&app, "wtyczki")
                .filter(|v| prawda(v))
                .cloned()
                .unwrap_or_else(|| Value::Array(Vec::new())),
        ),
    ]);
    Ok(obiekt(vec![
        ("public", cfg.clone()),
        ("introspect", cfg),
        ("zrodlo", Value::String("jarvo.app.json (bez node_modules)".to_owned())),
    ]))
}

#[cfg(test)]
mod testy {
    use super::*;
    #[cfg(unix)]
    use std::sync::atomic::{AtomicU64, Ordering};

    #[cfg(unix)]
    static LICZNIK_KATALOGOW: AtomicU64 = AtomicU64::new(0);

    #[cfg(unix)]
    struct KatalogTestowy(PathBuf);

    #[cfg(unix)]
    impl KatalogTestowy {
        fn nowy(nazwa: &str) -> Self {
            let numer = LICZNIK_KATALOGOW.fetch_add(1, Ordering::Relaxed);
            let p = std::env::temp_dir().join(format!("jarvo-sklep-{nazwa}-{}-{numer}", std::process::id()));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
    }

    #[cfg(unix)]
    impl Drop for KatalogTestowy {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    struct ZaleznosciTestowe {
        polecenie: Vec<String>,
    }

    impl ZaleznosciTestowe {
        fn nowe() -> Self {
            Self { polecenie: Vec::new() }
        }
    }

    impl Zaleznosci for ZaleznosciTestowe {
        type Blad = Blad;

        fn czytaj_json(&mut self, _p: &Path) -> Result<Value, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }
        fn zapisz(&mut self, _p: &Path, _tresc: &str) -> Result<(), Self::Blad> {
            Ok(())
        }
        fn polecenie(&mut self, _argv: &[String]) -> Result<Vec<String>, Self::Blad> {
            Ok(self.polecenie.clone())
        }
        fn json_z(&mut self, _url: &str, _pamiec_h: i64) -> Result<WynikJsonZ, Self::Blad> {
            Ok(WynikJsonZ::BladPolaczenia)
        }
        fn obraz(&mut self, _p: &Path) -> Result<Value, Self::Blad> {
            Ok(obiekt(vec![
                ("typ", Value::String("png".to_owned())),
                ("szer", Value::Number(1.into())),
                ("wys", Value::Number(1.into())),
                ("alfa", Value::Bool(false)),
                ("bajty", Value::Number(1.into())),
            ]))
        }
        fn md_komorka(&mut self, tekst: &str) -> Result<String, Self::Blad> {
            Ok(tekst.replace('|', "\\|").replace('\n', " ").trim().to_owned())
        }
        fn dzis(&mut self) -> Result<String, Self::Blad> {
            Ok("2026-01-01".to_owned())
        }
        fn pobierz(
            &mut self,
            _url: &str,
            _pamiec_h: i64,
            _timeout: i64,
            _roboty: bool,
        ) -> Result<WynikPobrania, Self::Blad> {
            Ok(WynikPobrania::Odpowiedz {
                kod: 200,
                tresc: String::new(),
                url: String::new(),
            })
        }
        fn zgodnosc_powod_min(&mut self) -> Result<i64, Self::Blad> {
            Ok(40)
        }
        fn zgodnosc_ogolniki(&mut self, _tekst: &str) -> Result<bool, Self::Blad> {
            Ok(false)
        }
        fn zgodnosc_uprawnienia(&mut self) -> Result<Value, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }
        fn zgodnosc_zawsze_blokuj(&mut self) -> Result<Vec<String>, Self::Blad> {
            Ok(Vec::new())
        }
        fn zgodnosc_wczytaj(&mut self, _p: &Path) -> Result<Value, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }
        fn aasa(&mut self, _host: &str) -> Result<Value, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }
        fn assetlinks(&mut self, _host: &str) -> Result<Value, Self::Blad> {
            Ok(Value::Object(Map::new()))
        }
        fn wyuczone(&mut self) -> Result<Result<Vec<Value>, String>, Self::Blad> {
            Ok(Ok(Vec::new()))
        }
        fn galeria(&mut self, _kat: &Path) -> Result<Result<(), String>, Self::Blad> {
            Ok(Ok(()))
        }
        fn teraz_minuty(&mut self) -> Result<String, Self::Blad> {
            Ok("2026-01-01 12:00".to_owned())
        }
        fn katalog_profilu(&self) -> PathBuf {
            PathBuf::from(".")
        }
        fn tekst_bledu(&self, e: &Self::Blad) -> String {
            e.to_string()
        }
        fn klasa_bledu(&self, _e: &Self::Blad) -> String {
            "Blad".to_owned()
        }
    }

    fn kontekst_testowy() -> Kontekst {
        Kontekst {
            kat: PathBuf::from("."),
            siec: false,
            builds: Vec::new(),
            profil: Value::Object(Map::new()),
            cfg: Value::Object(Map::new()),
            app: Value::Object(Map::new()),
            pkg: Value::Object(Map::new()),
            deps: BTreeSet::new(),
            src: Vec::new(),
            importy: BTreeSet::new(),
            store: Value::Object(Map::new()),
            apple_info: Value::Object(Map::new()),
            apple_pl: Value::Object(Map::new()),
            review: Value::Object(Map::new()),
            sklep: PathBuf::from("."),
            google: Vec::new(),
            google_dir: PathBuf::from("."),
            potw: Value::Object(Map::new()),
            funkcje: Value::Object(Map::new()),
            firma: Value::Object(Map::new()),
        }
    }

    #[test]
    fn elf_rozpoznaje_bity_i_zly_plik() {
        let elf64 = b"\x7fELF\x02\x01\x01\0\0\0\0\0\0\0\0\0";
        assert!(elf_wyrownanie(b"nie elf").is_none());
        assert_eq_option(elf_wyrownanie(elf64), Some((64, 0)));
    }

    fn assert_eq_option<T: PartialEq + std::fmt::Debug>(a: Option<T>, b: Option<T>) {
        assert_eq!(a, b);
    }

    #[test]
    fn komentarze_zostawiaja_adresy() {
        let kod = "const a = 'https://x.pl'; // komentarz\n/* blok */ const b = 1;";
        let wynik = bez_komentarzy(kod);
        assert!(wynik.contains("https://x.pl"));
        assert!(!wynik.contains("komentarz"));
        assert!(!wynik.contains("blok"));
    }

    #[test]
    fn tekst_przed_niedomknietym_skryptem_liczy_sie_raz() {
        assert_eq!(tekst_html("a<script>b"), "a b");
        assert_eq!(tekst_html("<p>Usuń konto</p><style>x"), " Usuń konto x");
    }

    #[test]
    fn html_usuwa_skrypty_i_tagi() {
        assert_eq!(
            tekst_html("<p>Ala <b>ma</b> kota</p><script>zle()</script>"),
            " Ala ma kota "
        );
        assert_eq!(publiczny("http://x.pl"), "http://x.pl: nie HTTPS");
        assert_eq!(
            publiczny("https://localhost/x"),
            "https://localhost/x: adres lokalny albo testowy"
        );
    }

    #[test]
    fn manifest_aab_bez_glownego_elementu_to_blad() {
        let blad = manifest_aab(&[0x0a, 0x02, 0xff, 0xff]).unwrap_err();
        assert!(matches!(blad, Blad::Komunikat { .. }));
    }

    #[test]
    fn normalizacja_usuwa_l_jak_w_pythonie() {
        assert_eq!(zloz_u("Łódź żółć"), "odz zoc");
        assert_eq!(zloz_u("Café ﬁ"), "cafe fi");
    }

    #[test]
    fn sprawdz_json_wymaga_pol() {
        let mut z = ZaleznosciTestowe::nowe();
        let ctx = kontekst_testowy();
        let brak_opisu = serde_json::json!({"kontrole": [{"id": "WERSJE", "ok": false}]});
        let blad = p10(&ctx, &mut z, Some(&brak_opisu)).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst
            } if tekst == "opis"
        ));
        let brak_ok = serde_json::json!({"kontrole": [{"id": "WERSJE", "opis": ""}]});
        let blad = p10(&ctx, &mut z, Some(&brak_ok)).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst
            } if tekst == "ok"
        ));
        let brak_id = serde_json::json!({"kontrole": [{"ok": true}]});
        let blad = p10(&ctx, &mut z, Some(&brak_id)).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst
            } if tekst == "id"
        ));
    }

    #[test]
    fn raport_md_wymaga_pol() {
        let mut z = ZaleznosciTestowe::nowe();
        let blad = raport_md(&Value::Object(Map::new()), &mut z).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst
            } if tekst == "aplikacja"
        ));
        let r = serde_json::json!({
            "aplikacja": "/x/app",
            "data": "2026-01-01",
            "podsumowanie": "s",
            "konfiguracja": null,
            "buildy": {},
            "blokujace": [],
            "wyniki": [{"grupa": "A", "nr": 1}]
        });
        let blad = raport_md(&r, &mut z).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                ref tekst
            } if tekst == "znak"
        ));
    }

    #[test]
    fn parsuj_json_zwraca_blad_json() {
        let blad = parsuj_json("{").unwrap_err();
        assert!(matches!(blad, Blad::Json { .. }));
    }

    #[test]
    fn limit_czasu_npx_zachowuje_polecenie_i_limit() {
        let argv = vec!["npx".to_owned(), "expo".to_owned(), "config".to_owned()];
        let blad = blad_limitu_czasu(&argv, LIMIT_NPX);
        match blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Timeout,
                tekst,
            } => {
                let (odkodowane, limit) = odkoduj_limit(&tekst);
                assert_eq!(odkodowane, argv);
                assert_eq!(limit, LIMIT_NPX);
            }
            inne => panic!("oczekiwano Timeout, było {inne:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn konfiguracja_czyta_json_i_blad_json_z_npx() {
        let katalog = KatalogTestowy::nowy("npx");
        fs::create_dir_all(katalog.0.join("node_modules").join("expo")).unwrap();
        let mut z = ZaleznosciTestowe {
            polecenie: vec!["sh".to_owned(), "-c".to_owned(), "printf '%s' '{\"a\": 1}'".to_owned()],
        };
        let wynik = konfiguracja(&katalog.0, &mut z, &mut || Ok(())).unwrap();
        assert_eq!(wynik["public"]["a"], 1);
        assert_eq!(wynik["introspect"]["a"], 1);
        assert_eq!(wynik["zrodlo"], "expo config");
        let mut z = ZaleznosciTestowe {
            polecenie: vec!["sh".to_owned(), "-c".to_owned(), "printf 'nie-json'".to_owned()],
        };
        let blad = konfiguracja(&katalog.0, &mut z, &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, Blad::Json { .. }));
    }

    #[cfg(unix)]
    #[test]
    fn konfiguracja_przerywa_sie() {
        let katalog = KatalogTestowy::nowy("przerwanie");
        fs::create_dir_all(katalog.0.join("node_modules").join("expo")).unwrap();
        let mut z = ZaleznosciTestowe {
            polecenie: vec!["sh".to_owned(), "-c".to_owned(), "sleep 5".to_owned()],
        };
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"));
        let blad = konfiguracja(&katalog.0, &mut z, &mut przerwanie).unwrap_err();
        assert!(matches!(
            blad,
            Blad::System {
                zrodlo,
                ..
            } if zrodlo.kind() == io::ErrorKind::Interrupted
        ));
    }

    #[test]
    fn sprawdz_przerywa_sie() {
        let mut z = ZaleznosciTestowe::nowe();
        let ctx = kontekst_testowy();
        let mut przerwanie = || Err(io::Error::new(io::ErrorKind::Interrupted, "przerwano"));
        let wynik = sprawdz(&ctx, &mut z, &mut przerwanie);
        assert!(wynik.is_err());
    }
}
