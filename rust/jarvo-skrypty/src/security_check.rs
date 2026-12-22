//! Natywne wejście `profiles/jarvo-web/scripts/security_check.py` (wyrocznia c69cbc2b, zmiany do main 0a30e08f).
//!
//! Wszystkie tryby (`repo`, `naglowki`, `url` z `--zgoda-wlasciciela` i bez, `atak`) są przeniesione 1:1 z
//! wyroczni, z tymi samymi bramkami zgody i adresu, limitami żądań, odstępem i treścią wyniku.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{LazyLock, mpsc};
use std::time::{Duration, Instant};

use base64::Engine;
use chrono::NaiveDate;
use regex::Regex;
use serde_json::{Map, Value, json};
use url::Url;

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json::{
    dumps, prawdziwa, repr_float, tekst_pythona, wartosc_cyfry, zaokraglij,
};
use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use jarvo_rdzen::fundament::siec::Klient;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::przenosne;
use jarvo_rdzen::system;

const OPIS_CLI: &str = r#"Automatyczne sprawdzenia bezpieczeństwa strony/aplikacji (część mechaniczna skilla bezpieczenstwo-aplikacji).

    python3 security_check.py repo <katalog projektu> [--offline] [--json]   # kod: sekrety, .env w gicie, zależności, wzorce ryzyka
                                                                             # i polityki RLS w *.sql (auth.uid() bez select)
    python3 security_check.py naglowki https://strona.pl [--json]            # produkcja po wgraniu: JEDNO żądanie HEAD
                                                                             # (jak `curl -sI`, bez przekierowań): nagłówki,
                                                                             # HTTPS, ciasteczka, CORS
    python3 security_check.py url https://strona.pl [--json]                 # działająca strona: nagłówki, ciasteczka, CORS
                                                                             # (jedno żądanie HTML z obcym Origin), klucze
                                                                             # w JS wysyłanym do przeglądarki, publiczne mapy
                                                                             # źródeł (.js.map z kodem), ciasteczko sesji
                                                                             # w odpowiedzi dla cache CDN
    python3 security_check.py url http://localhost:4321 --zgoda-wlasciciela  # nasz podgląd, pełny skan: do tego sondy
                                                                             # wycieków (/.env, /.git…), pliki .map obok
                                                                             # skryptów i GPS w zdjęciach strony
    python3 security_check.py atak http://localhost:4321 [próby…] [--json]    # nieniszczące próby na działającej aplikacji

Ruch w `url` i `naglowki` (SEOHost 18.11 zablokował nasze IP po ~660 żądaniach na 12 domen w 48 s): twardy limit żądań
na domenę, w tym każde przekierowanie (`naglowki` 1, `url` 20, podgląd z `--zgoda-wlasciciela` 120), i odstęp między
żądaniami do jednego hosta (`--odstep`, domyślnie 1 s, na podglądzie 0; poza podglądem nie mniej niż 1 s). Sondy wycieków,
zgadywane `.map` i zdjęcia tylko na naszym podglądzie (localhost, adres prywatny) z `--zgoda-wlasciciela`; ta flaga przy
`url` na innym adresie to odmowa. User-Agent zostaje jawny (`jarvo-web-security/1.0`): nie udajemy przeglądarki,
chroni nas mała liczba żądań.

`atak` (tylko nasz podgląd albo aplikacja użytkownika za jego zgodą: `--zgoda-wlasciciela`), próby wybierasz flagami:
    --chronione /api/orders /admin       trasy, które bez sesji muszą odmówić (401/403/przekierowanie na logowanie)
    --sesja-a "Cookie: sid=…" --sesja-b "Authorization: Bearer …" --zasob-a /api/orders/17
                                         konto B nie może czytać zasobu konta A (IDOR); nagłówki kont testowych;
                                         odpowiedź dla konta A nie może pozwalać na cache CDN (public, s-maxage)
    --logowanie /api/login               12 szybkich prób nieistniejącym kontem: oczekiwane 429 (limit prób)
    --limit /api/search                  12 szybkich żądań GET: oczekiwane 429 (endpointu AI z prawdziwym modelem nie testuj)
    --upload /api/upload[:pole]          plik HTML udający obrazek (z sesją A): oczekiwana odmowa 4xx
    --wyloguj /api/logout                na końcu: po wylogowaniu sesja A nie może działać (wymaga --zasob-a)

To nie zastępuje przeglądu kodu (model czyta przepływ danych: skill, references/przeglad-kodu.md), tylko łapie
to, co da się wykryć maszynowo i bez fałszywych alarmów. Każde ustalenie ma wagę: KRYTYCZNE / WYSOKIE / ŚREDNIE / NISKIE.
Kod wyjścia: 0 = brak KRYTYCZNYCH i WYSOKICH, 1 = są, 2 = złe wejście albo brak zgody. Sieć: badana strona, a w `repo`
rejestry npm i PyPI (czy zależności istnieją, wiek, pobrania; `--offline` pomija). Bez zależności poza biblioteką standardową.
`repo` i `url` z `--zgoda-wlasciciela` na podglądzie szukają też współrzędnych GPS w zdjęciach (EXIF w JPEG, PNG, WebP,
HEIC, AVIF, TIFF i XMP): zdjęcie z telefonu zdradza, gdzie je zrobiono (często dom właściciela).
"#;

const WAGI: [&str; 4] = ["KRYTYCZNE", "WYSOKIE", "ŚREDNIE", "NISKIE"];
const POMIN: [&str; 11] = [
    "node_modules",
    ".git",
    "dist",
    "build",
    ".next",
    ".astro",
    ".output",
    "vendor",
    "__pycache__",
    ".venv",
    "coverage",
];

const UA: &str = "jarvo-web-security/1.0";
const LIMIT_ZADAN: u32 = 20;
const LIMIT_PODGLAD: u32 = 120;
const MAX_PRZEKIEROWAN: usize = 5;
const OBCY_ORIGIN: &str = "https://atak.example";
const POCZATEK: usize = 512_000;
const MAX_ZDJEC: usize = 40;
const WYCIEKI: [(&str, &str); 10] = [
    ("/.env", "KRYTYCZNE"),
    ("/.git/HEAD", "KRYTYCZNE"),
    ("/.git/config", "KRYTYCZNE"),
    ("/.DS_Store", "NISKIE"),
    ("/server-status", "ŚREDNIE"),
    ("/phpinfo.php", "WYSOKIE"),
    ("/.vscode/settings.json", "NISKIE"),
    ("/wp-config.php.bak", "KRYTYCZNE"),
    ("/config.json", "ŚREDNIE"),
    ("/backup.zip", "WYSOKIE"),
];

const SEKRETY: [(&str, &str); 9] = [
    ("klucz AWS", r"AKIA[0-9A-Z]{16}"),
    ("klucz prywatny", r"-----BEGIN (RSA |EC |OPENSSH |)PRIVATE KEY-----"),
    ("token GitHub", r"gh[pousr]_[A-Za-z0-9]{36,}"),
    ("klucz Stripe (live)", r"sk_live_[0-9a-zA-Z]{20,}"),
    ("klucz OpenAI/Anthropic/OpenRouter", r"sk-(ant-|or-v1-|proj-)?[A-Za-z0-9_\-]{32,}"),
    ("klucz Google API", r"AIza[0-9A-Za-z_\-]{35}"),
    ("token Slack", r"xox[baprs]-[0-9A-Za-z\-]{10,}"),
    (
        "klucz Supabase service_role / JWT",
        r"eyJhbGciOi[A-Za-z0-9_\-]{20,}\.eyJ[A-Za-z0-9_\-]{20,}\.[A-Za-z0-9_\-]{20,}",
    ),
    (
        "hasło w kodzie",
        r#"(?i)(password|passwd|haslo|secret)\s*[:=]\s*['"][^'"\s]{8,}['"]"#,
    ),
];

const WRAZLIWE: &str = r"[A-Z0-9_]*(?:SECRET|PASSWORD|PASSWD|PASS|TOKEN|API_KEY|PRIVATE_KEY|SIGNING_KEY|JWT)[A-Z0-9_]*";

const NAGLOWKI: [(&str, &str, &str); 5] = [
    (
        "strict-transport-security",
        "ŚREDNIE",
        "HSTS: wymusza HTTPS (max-age ≥ 15552000; includeSubDomains)",
    ),
    (
        "content-security-policy",
        "ŚREDNIE",
        "CSP: ogranicza skrypty (XSS); minimum default-src 'self', frame-ancestors 'none'",
    ),
    (
        "x-content-type-options",
        "NISKIE",
        "nosniff: przeglądarka nie zgaduje typów plików",
    ),
    (
        "referrer-policy",
        "NISKIE",
        "strict-origin-when-cross-origin: adresy nie wyciekają do obcych stron",
    ),
    (
        "permissions-policy",
        "NISKIE",
        "wyłącza nieużywane API (kamera, mikrofon, geolokalizacja)",
    ),
];

const POPULARNE_NPM: &str = "react react-dom next vue nuxt svelte astro vite webpack typescript express fastify koa axios lodash
underscore moment dayjs date-fns zod yup joi prisma mongoose sequelize knex pg mysql2 redis ioredis jsonwebtoken bcrypt
bcryptjs argon2 passport helmet cors dotenv uuid nanoid chalk commander yargs inquirer debug winston pino morgan
body-parser cookie-parser multer sharp jimp puppeteer playwright cheerio jsdom marked dompurify tailwindcss postcss
autoprefixer eslint prettier jest vitest mocha chai sinon supertest nodemon rimraf glob minimist semver ws socket.io
graphql apollo-server stripe openai @anthropic-ai/sdk @supabase/supabase-js firebase aws-sdk @aws-sdk/client-s3
nodemailer resend twilio bullmq cron node-fetch got superagent qs formidable busboy rxjs immer zustand redux
@reduxjs/toolkit react-router react-router-dom @tanstack/react-query swr clsx classnames framer-motion three
chart.js d3 leaflet mapbox-gl sass less styled-components @emotion/react";

const POPULARNE_PYPI: &str = "requests urllib3 httpx aiohttp flask django fastapi starlette uvicorn gunicorn pydantic sqlalchemy
alembic psycopg2 psycopg2-binary psycopg asyncpg pymysql redis celery boto3 botocore numpy pandas scipy matplotlib
pillow opencv-python scikit-learn torch tensorflow transformers openai anthropic langchain tiktoken beautifulsoup4
lxml selenium playwright pytest black ruff mypy flake8 click typer rich pyyaml python-dotenv jinja2 werkzeug
cryptography pyjwt bcrypt argon2-cffi passlib stripe twilio sentry-sdk python-multipart markdown bleach";

const CDN_CACHE: [&str; 4] = [
    "cdn-cache-control",
    "surrogate-control",
    "cloudflare-cdn-cache-control",
    "vercel-cdn-cache-control",
];
const POPRAWKA_CACHE: &str = "odpowiedzi zalogowanego: Cache-Control: private, no-store (Next: dynamic/cookies() bez revalidate, Astro SSR: nagłówek w odpowiedzi); cache CDN tylko dla treści takich samych dla wszystkich";
const POPRAWKA_MAP: &str = "wyłącz mapy na produkcji (Next: productionBrowserSourceMaps: false; Vite/Astro: build.sourcemap false albo 'hidden' i nie wgrywaj plików .map na serwer); mapy tylko do narzędzia błędów (Sentry)";
const USUN_GPS: &str = "usuń metadane: `konwertuj.py --usun-metadane <plik>` (skill konwersja-plikow) albo przepuść przez images.cjs (sharp ich nie kopiuje)";

#[derive(Debug)]
struct Regula {
    waga: &'static str,
    opis: &'static str,
    wzor: Regex,
    poprawka: &'static str,
}

static SEKRETY_RE: LazyLock<Vec<Regex>> = LazyLock::new(|| {
    SEKRETY
        .iter()
        .map(|para| Regex::new(para.1).expect("wzorzec sekretu"))
        .collect()
});

static RYZYKA: LazyLock<Vec<Regula>> = LazyLock::new(|| {
    vec![
        Regula {
            waga: "WYSOKIE",
            opis: "token logowania w localStorage/sessionStorage",
            wzor: Regex::new(
                r#"(local|session)Storage\.setItem\(\s*['"][^'"]*(token|jwt|session|auth)"#,
            )
            .expect("wzorzec localStorage"),
            poprawka: "token w ciasteczku httpOnly; Secure; SameSite=Lax (ustawia serwer)",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "SQL sklejany z danych wejściowych",
            wzor: Regex::new(
                r#"(?i)(query|execute|raw)\s*\(\s*[`'"](select|insert|update|delete)[^`'"]*(\$\{|['"]\s*\+)"#,
            )
            .expect("wzorzec SQL"),
            poprawka: "zapytania z parametrami ($1/?/:nazwa) albo ORM",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "eval na danych",
            wzor: Regex::new(r"\beval\s*\(|new Function\s*\(").expect("wzorzec eval"),
            poprawka: "usuń eval; parsuj JSON.parse, mapuj akcje słownikiem",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "HTML wstrzykiwany bez oczyszczenia",
            wzor: Regex::new(
                r"dangerouslySetInnerHTML|\.innerHTML\s*=|v-html=|set:html=|\{@html",
            )
            .expect("wzorzec HTML"),
            poprawka: "tekst zamiast HTML; jeśli musi być HTML: DOMPurify po stronie klienta/serwera",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "klucz serwerowy w zmiennej publicznej frontu",
            wzor: Regex::new(
                r"(NEXT_PUBLIC|PUBLIC|VITE|NUXT_PUBLIC)_[A-Z0-9_]*(SECRET|SERVICE_ROLE|PRIVATE|STRIPE_SK)",
            )
            .expect("wzorzec zmiennej publicznej"),
            poprawka: "sekret tylko w zmiennych serwera; na froncie wyłącznie klucze publiczne (anon, publishable)",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "CORS otwarty dla wszystkich z ciasteczkami",
            wzor: Regex::new(
                r#"(?i)(origin:\s*['"]\*['"]|Access-Control-Allow-Origin['"]?\s*[,:]\s*['"]\*)"#,
            )
            .expect("wzorzec CORS"),
            poprawka: "lista dozwolonych domen; nigdy * razem z credentials",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "tryb debug na stałe",
            wzor: Regex::new(r"(?i)(DEBUG\s*=\s*True|app\.debug\s*=\s*true|debug:\s*true)")
                .expect("wzorzec debug"),
            poprawka: "debug tylko z env i nigdy na produkcji",
        },
        Regula {
            waga: "NISKIE",
            opis: "haszowanie hasła słabym algorytmem",
            wzor: Regex::new(r"(?i)(md5|sha1)\s*\(.*pass").expect("wzorzec haszowania"),
            poprawka: "argon2id albo bcrypt (koszt ≥ 12)",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "mapy źródeł publikowane w buildzie produkcyjnym (cały kod frontu do przeczytania)",
            wzor: Regex::new(r"productionBrowserSourceMaps\s*:\s*true")
                .expect("wzorzec map źródeł"),
            poprawka: "productionBrowserSourceMaps: false; mapy tylko do narzędzia błędów (Sentry), nie na serwer",
        },
    ]
});

static DOMYSLNE: LazyLock<Vec<Regula>> = LazyLock::new(|| {
    let wzor_zapasowy = format!(
        r#"(?:environ\.get|getenv|ENV\.fetch)\(\s*['"]{}['"]\s*,\s*['"][^'"]+['"]|process\.env\.{}\s*(?:\|\||\?\?)\s*['"`][^'"`]+['"`]"#,
        WRAZLIWE, WRAZLIWE
    );
    vec![
        Regula {
            waga: "WYSOKIE",
            opis: "sekret z wartością zapasową w kodzie (aplikacja ruszy ze znanym kluczem)",
            wzor: Regex::new(&wzor_zapasowy).expect("wzorzec sekretu zapasowego"),
            poprawka: "bez wartości zapasowej: brak zmiennej = błąd przy starcie (os.environ['X'] / throw)",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "zabezpieczenie wyłączone, gdy brak konfiguracji (fail-open)",
            wzor: Regex::new(
                r#"(?i)(?:environ\.get|getenv|process\.env)\W+(?:REQUIRE_AUTH|AUTH_ENABLED|ENABLE_AUTH|CSRF\w*|VERIFY_\w+|SSL_VERIFY)['"]?\s*(?:,|\|\||\?\?)\s*['"](?:false|0|no|off)['"]"#,
            )
            .expect("wzorzec fail-open"),
            poprawka: "domyślnie włączone; wyłączenie tylko jawną zmienną w środowisku deweloperskim",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "weryfikacja certyfikatu TLS wyłączona",
            wzor: Regex::new(
                r#"verify\s*=\s*False|rejectUnauthorized\s*:\s*false|NODE_TLS_REJECT_UNAUTHORIZED\s*=\s*['"]?0"#,
            )
            .expect("wzorzec TLS"),
            poprawka: "zostaw weryfikację; własny CA przez verify=<ścieżka do CA> / ca: [...]",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "JWT bez weryfikacji podpisu",
            wzor: Regex::new(
                r#"(?i)algorithms\s*=\s*\[?\s*['"]none['"]|verify_signature['"]?\s*:\s*False|jwt\.decode\([^)]*verify\s*=\s*False"#,
            )
            .expect("wzorzec JWT"),
            poprawka: "stały algorytm (HS256/RS256) i weryfikacja podpisu zawsze",
        },
        Regula {
            waga: "WYSOKIE",
            opis: "domyślne hasło w kodzie",
            wzor: Regex::new(
                r#"(?i)(?:password|passwd|pass|haslo)\w*['"]?\s*[:=]\s*['"](?:admin|password|changeme|root|secret|qwerty|123456)\w{0,4}['"]"#,
            )
            .expect("wzorzec domyślnego hasła"),
            poprawka: "hasło tylko ze zmiennej środowiskowej; żadnego konta z hasłem domyślnym",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "szczegóły błędu (stos, komunikat bazy) w odpowiedzi do klienta",
            wzor: Regex::new(
                r"(?:jsonify|res\.(?:send|json)|Response)\([^\n]*(?:traceback\.format_exc|\.stack\b)",
            )
            .expect("wzorzec błędu"),
            poprawka: "pełny błąd do logów, klientowi ogólny komunikat",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "introspekcja GraphQL włączona na stałe",
            wzor: Regex::new(r"introspection\s*:\s*true").expect("wzorzec GraphQL"),
            poprawka: "introspection: process.env.NODE_ENV !== 'production'",
        },
        Regula {
            waga: "ŚREDNIE",
            opis: "uprawnienia plików dla wszystkich (0o666/0o777, public-read)",
            wzor: Regex::new(
                r#"0o?7[67]7\b|0o?666\b|chmod\s+(?:-R\s+)?777|['"]public-read(?:-write)?['"]"#,
            )
            .expect("wzorzec uprawnień"),
            poprawka: "najmniejsze potrzebne uprawnienia; publiczny odczyt tylko dla zasobów, które mają być publiczne",
        },
    ]
});

static PLIK_TESTOW: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(^|/)(tests?|__tests__|spec|fixtures?)/|(^|/)test_[^/]*$|[._](test|spec)\.[a-z]+$")
        .expect("wzorzec pliku testów")
});

static RE_SEKRET_IGNOROWANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(example|placeholder|twoj|your|xxx|dummy|test)").expect("wzorzec ignorowany"));
static RE_SEKRET_JS_IGNOROWANY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)(example|placeholder|your|xxx|dummy)").expect("wzorzec ignorowany JS"));
static RE_ENV: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\.env(\..+)?$").expect("wzorzec .env"));
static RE_POLITYKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)create\s+policy|alter\s+policy").expect("wzorzec polityki"));
static RE_AUTH_POLITYKA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\bauth\.(uid|jwt|role)\(\)").expect("wzorzec auth w polityce"));
static RE_SELECT_NA_WEJSICU: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\(\s*select\s+$").expect("wzorzec select"));
static RE_MAP_HEADER: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:webpack|vite|turbopack)://[^/]*/").expect("wzorzec prefiksu mapy")
});
static RE_MAP_DOT: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:\.\./|\./)+").expect("wzorzec kropek mapy"));
static RE_SOURCE_MAP_URL: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[#@]\s*sourceMappingURL=(\S+)").expect("wzorzec sourceMappingURL"));
static RE_ODMOWA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)log|sign|auth").expect("wzorzec odmowy"));
static RE_IMG_SRC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<(?:img|source)[^>]+?(?:data-)?src=["']([^"']+)"#).expect("wzorzec zdjęcia src")
});
static RE_IMG_SRCSET: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<(?:img|source)[^>]+?srcset=["']([^"']+)"#).expect("wzorzec zdjęcia srcset")
});
static RE_OG_IMAGE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<meta[^>]+property=["']og:image["'][^>]*content=["']([^"']+)"#)
        .expect("wzorzec og:image")
});
static RE_JPG_W_BYTACH: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r"[A-Za-z0-9_./-]+\.jpg").expect("wzorzec ścieżki .jpg")
});
static RE_SCRIPT_SRC: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<script[^>]+src=["']([^"']+)"#).expect("wzorzec script src")
});
static RE_MODULEPRELOAD: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r#"(?i)<link[^>]+rel=["']modulepreload["'][^>]*href=["']([^"']+)"#)
        .expect("wzorzec modulepreload")
});
static RE_DIGIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d").expect("wzorzec cyfry"));
static RE_CIAS_NAZWA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)sess|token|auth|sid|jwt").expect("wzorzec ciasteczka"));
static RE_DEBUG_BODY: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(
        r"(?i)(Traceback \(most recent|Whoops!|DEBUG = True|stack trace|at Object\.<anonymous>)",
    )
    .expect("wzorzec debug w odpowiedzi")
});
static RE_XMP_LAT: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r#"exif:GPSLatitude(?:="|>)([^"<]{2,40})"#).expect("wzorzec XMP Latitude")
});
static RE_XMP_LON: LazyLock<regex::bytes::Regex> = LazyLock::new(|| {
    regex::bytes::Regex::new(r#"exif:GPSLongitude(?:="|>)([^"<]{2,40})"#)
        .expect("wzorzec XMP Longitude")
});
static RE_XMP_STOPNIE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(\d+(?:\.\d+)?)(?:,(\d+(?:\.\d+)?))?(?:,(\d+(?:\.\d+)?))?([NSEW])$")
        .expect("wzorzec stopni XMP")
});
static RE_CACHE_CDN_AGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:s-)?max-age=(\d+)").expect("wzorzec wieku cache CDN"));
static RE_S_MAXAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"s-maxage=(\d+)").expect("wzorzec s-maxage"));
static RE_MAXAGE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"max-age=(\d+)").expect("wzorzec max-age"));
static RE_SPEC_PAKIETU: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^\s*([A-Za-z0-9][A-Za-z0-9._-]*)").expect("wzorzec nazwy pakietu")
});
static RE_SPEC_LOKALNY: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:file|link|workspace|git\+|github:|https?:|npm:)").expect("wzorzec lokalnej zależności")
});

#[derive(Debug)]
enum BladSkryptu {
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}\n"));
        }
    }
    1
}

fn u(
    waga: &str,
    co: impl Into<String>,
    gdzie: impl Into<String>,
    poprawka: impl Into<String>,
) -> Value {
    let mut m = Map::new();
    m.insert("waga".to_owned(), Value::String(waga.to_owned()));
    m.insert("co".to_owned(), Value::String(co.into()));
    m.insert("gdzie".to_owned(), Value::String(gdzie.into()));
    m.insert("poprawka".to_owned(), Value::String(poprawka.into()));
    Value::Object(m)
}

struct Stan {
    uwagi: Vec<String>,
    sprawdzone: Vec<String>,
    limit: Option<u32>,
    odstep: f64,
    zadania: HashMap<String, u32>,
    nastepne: HashMap<String, f64>,
    baza: Instant,
}

impl Stan {
    fn nowy() -> Self {
        Stan {
            uwagi: Vec::new(),
            sprawdzone: Vec::new(),
            limit: None,
            odstep: 0.0,
            zadania: HashMap::new(),
            nastepne: HashMap::new(),
            baza: Instant::now(),
        }
    }
}

fn max_py(a: f64, b: f64) -> f64 {
    if b > a { b } else { a }
}

fn kolejka(stan: &mut Stan, url: &str) -> bool {
    let Some(limit) = stan.limit else {
        return true;
    };
    let host = host_z_url(url);
    let zrobione = stan.zadania.get(&host).copied().unwrap_or(0);
    if zrobione >= limit {
        let uwaga = format!(
            "limit {limit} żądań do {host} wyczerpany (z przekierowaniami): reszta nie sprawdzona"
        );
        if !stan.uwagi.contains(&uwaga) {
            stan.uwagi.push(uwaga);
        }
        return false;
    }
    stan.zadania.insert(host.clone(), zrobione + 1);
    let teraz = stan.baza.elapsed().as_secs_f64();
    let start = max_py(teraz, stan.nastepne.get(&host).copied().unwrap_or(teraz));
    stan.nastepne.insert(host, start + stan.odstep);
    if start > teraz {
        let delta = start - teraz;
        if delta.is_finite() && delta > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(delta));
        }
    }
    true
}

#[derive(Debug, Clone)]
struct Wpis {
    sciezka: PathBuf,
    rel: String,
}

fn czy_pomin(rel: &str) -> bool {
    rel.split('/').any(|czesc| POMIN.contains(&czesc))
}

fn sufiks_py(nazwa: &str) -> &str {
    match nazwa.rfind('.') {
        Some(i) if i > 0 => &nazwa[i..],
        _ => "",
    }
}

fn nazwa_pliku(sciezka: &Path) -> String {
    sciezka
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default()
}

/// `root.rglob("*")` w kolejności Pythona: wpisy katalogu w kolejności `scandir`, potem katalogi
/// ze stosu LIFO (bez wchodzenia w dowiązania symboliczne).
fn chodz_wpisy(root: &Path) -> Vec<Wpis> {
    let mut wynik = Vec::new();
    let start = if root.as_os_str().is_empty() {
        PathBuf::from(".")
    } else {
        root.to_path_buf()
    };
    let mut stos: Vec<(PathBuf, String)> = vec![(start, String::new())];
    while let Some((katalog, rel_katalog)) = stos.pop() {
        let Ok(czytnik) = fs::read_dir(&katalog) else {
            continue;
        };
        let mut katalogi: Vec<(PathBuf, String)> = Vec::new();
        for wpis in czytnik.flatten() {
            let nazwa_os = wpis.file_name();
            let nazwa = nazwa_os.to_string_lossy().into_owned();
            let sciezka = wpis.path();
            let rel = if rel_katalog.is_empty() {
                nazwa
            } else {
                format!("{rel_katalog}/{nazwa}")
            };
            let jest_katalogiem = wpis.file_type().map(|t| t.is_dir()).unwrap_or(false);
            wynik.push(Wpis {
                sciezka: sciezka.clone(),
                rel: rel.clone(),
            });
            if jest_katalogiem {
                katalogi.push((sciezka, rel));
            }
        }
        for katalog_wpisu in katalogi {
            stos.push(katalog_wpisu);
        }
    }
    wynik
}

fn pliki(root: &Path) -> Vec<Wpis> {
    chodz_wpisy(root)
        .into_iter()
        .filter(|wpis| {
            if czy_pomin(&wpis.rel) {
                return false;
            }
            match fs::metadata(&wpis.sciezka) {
                Ok(meta) => meta.is_file() && meta.len() < 2_000_000,
                Err(_) => false,
            }
        })
        .collect()
}

fn dekoduj_ignore(dane: &[u8]) -> String {
    let mut out = String::new();
    let mut i = 0usize;
    while i < dane.len() {
        match std::str::from_utf8(&dane[i..]) {
            Ok(s) => {
                out.push_str(s);
                break;
            }
            Err(e) => {
                let poprawna = e.valid_up_to();
                if poprawna > 0 && let Ok(s) = std::str::from_utf8(&dane[i..i + poprawna]) {
                    out.push_str(s);
                }
                i += poprawna;
                let blad = e.error_len().unwrap_or(dane.len() - i);
                i += blad;
            }
        }
    }
    out
}

fn czytaj_tekst_ignore(p: &Path) -> Option<String> {
    let dane = fs::read(p).ok()?;
    Some(przenosne::nowe_linie(&dekoduj_ignore(&dane)).into_owned())
}

fn czytaj_tekst_scisly(p: &Path) -> Option<String> {
    let dane = fs::read(p).ok()?;
    let tekst = std::str::from_utf8(&dane).ok()?;
    Some(przenosne::nowe_linie(tekst).into_owned())
}

fn ostatnie_znaki(s: &str, n: usize) -> &str {
    if n == 0 {
        return "";
    }
    let start = s
        .char_indices()
        .rev()
        .nth(n - 1)
        .map(|(i, _)| i)
        .unwrap_or(0);
    &s[start..]
}

fn ostatnie_znaki_przed(s: &str, byte_pos: usize, n: usize) -> &str {
    let prefix = &s[..byte_pos];
    if n == 0 {
        return "";
    }
    let start = prefix
        .char_indices()
        .rev()
        .nth(n - 1)
        .map(|(i, _)| i)
        .unwrap_or(0);
    &prefix[start..]
}

fn pierwsze_znaki(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn linia_meczu(tekst: &str, byte_pos: usize) -> usize {
    tekst.as_bytes()[..byte_pos]
        .iter()
        .filter(|&&b| b == b'\n')
        .count()
        + 1
}

fn netloc_z_url(url: &str) -> String {
    let bez_schematu = if let Some(i) = url.find("://") {
        let schemat = &url[..i];
        let poprawny = !schemat.is_empty()
            && schemat
                .bytes()
                .next()
                .is_some_and(|b| b.is_ascii_alphabetic())
            && schemat
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'));
        if !poprawny {
            return String::new();
        }
        &url[i + 3..]
    } else if let Some(reszta) = url.strip_prefix("//") {
        reszta
    } else {
        return String::new();
    };
    let koniec = bez_schematu
        .find(['/', '?', '#'])
        .unwrap_or(bez_schematu.len());
    bez_schematu[..koniec].to_owned()
}

fn host_z_url(url: &str) -> String {
    let netloc = netloc_z_url(url);
    if netloc.is_empty() {
        return String::new();
    }
    let bez_user = netloc.rsplit_once('@').map_or(netloc.as_str(), |(_, h)| h);
    let host = if let Some(po) = bez_user.strip_prefix('[') {
        po.split_once(']').map_or(po, |(h, _)| h)
    } else if let Some((przed, po)) = bez_user.rsplit_once(':') {
        if !po.is_empty() && po.bytes().all(|b| b.is_ascii_digit()) {
            przed
        } else {
            bez_user
        }
    } else {
        bez_user
    };
    host.to_lowercase()
}

fn urljoin_py(base: &str, rel: &str) -> String {
    match Url::parse(base).and_then(|b| b.join(rel)) {
        Ok(u) => u.to_string(),
        Err(_) => rel.to_owned(),
    }
}

fn quote_py(s: &str, safe: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        let znak = b as char;
        if b.is_ascii_alphanumeric()
            || matches!(b, b'_' | b'.' | b'-' | b'~')
            || safe.as_bytes().contains(&b)
        {
            out.push(znak);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn git(root: &Path, args: &[&str]) -> Result<String, BladSkryptu> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(tekst_sciezki(root));
    for a in args {
        cmd.arg(*a);
    }
    let out = cmd.output().map_err(|e| {
        if e.kind() == io::ErrorKind::NotFound {
            BladSkryptu::wyjatek("FileNotFoundError", "[Errno 2] No such file or directory: 'git'")
        } else {
            BladSkryptu::wyjatek("OSError", e.to_string())
        }
    })?;
    if out.status.success() {
        Ok(proces_tekst(&out.stdout))
    } else {
        Ok(String::new())
    }
}

fn proces_tekst(dane: &[u8]) -> String {
    przenosne::nowe_linie(&String::from_utf8_lossy(dane)).into_owned()
}

fn repo(root: &Path) -> Result<Vec<Value>, BladSkryptu> {
    let mut wyn: Vec<Value> = Vec::new();
    let sledzone_tekst = git(root, &["ls-files"])?;
    let sledzone: HashSet<String> = linie(&sledzone_tekst)
        .into_iter()
        .map(str::to_owned)
        .collect();
    let mut sledzone_posortowane: Vec<String> = sledzone.iter().cloned().collect();
    sledzone_posortowane.sort();
    for f in sledzone_posortowane {
        let name = nazwa_pliku(Path::new(&f));
        if RE_ENV.is_match(&name)
            && !(name.ends_with(".example")
                || name.ends_with(".sample")
                || name.ends_with(".template"))
        {
            wyn.push(u(
                "KRYTYCZNE",
                "plik .env w repozytorium",
                f,
                "git rm --cached; dopisz .env* do .gitignore; UNIEWAŻNIJ klucze z pliku",
            ));
        }
    }
    let top_tekst = git(root, &["rev-parse", "--show-toplevel"])?;
    let top_tekst = system::py_strip(&top_tekst);
    let top = if top_tekst.is_empty() {
        root.to_path_buf()
    } else {
        system::pathlib(OsStr::new(top_tekst))
    };
    if !sledzone.is_empty() && !top.join(".gitignore").exists() {
        wyn.push(u(
            "ŚREDNIE",
            "brak .gitignore",
            ".",
            "dodaj .gitignore (.env*, node_modules, dist)",
        ));
    }
    for p in pliki(root) {
        let name = nazwa_pliku(&p.sciezka);
        let sufiks = sufiks_py(&name);
        if name.ends_with(".example")
            || name.ends_with(".sample")
            || name.ends_with(".lock")
            || matches!(
                sufiks,
                ".png" | ".jpg" | ".woff2" | ".mp4" | ".pdf"
            )
        {
            continue;
        }
        let Some(txt) = czytaj_tekst_ignore(&p.sciezka) else {
            continue;
        };
        let rel = p.rel.as_str();
        for (idx, para) in SEKRETY.iter().enumerate() {
            let (nazwa, _wzor) = *para;
            let re = &SEKRETY_RE[idx];
            for m in re.find_iter(&txt) {
                if RE_SEKRET_IGNOROWANY.is_match(m.as_str()) {
                    continue;
                }
                let line = linia_meczu(&txt, m.start());
                wyn.push(u(
                    "KRYTYCZNE",
                    format!("{nazwa} w kodzie"),
                    format!("{rel}:{line}"),
                    "przenieś do zmiennych serwera; UNIEWAŻNIJ klucz",
                ));
                break;
            }
        }
        if matches!(
            sufiks,
            ".js" | ".mjs"
                | ".cjs"
                | ".ts"
                | ".tsx"
                | ".jsx"
                | ".astro"
                | ".vue"
                | ".svelte"
                | ".py"
                | ".php"
                | ".rb"
                | ".go"
                | ".html"
        ) {
            let testowy = PLIK_TESTOW.is_match(rel);
            for reg in RYZYKA.iter() {
                if let Some(m) = reg.wzor.find(&txt) {
                    let line = linia_meczu(&txt, m.start());
                    wyn.push(u(
                        reg.waga,
                        reg.opis,
                        format!("{rel}:{line}"),
                        reg.poprawka,
                    ));
                }
            }
            if !testowy {
                for reg in DOMYSLNE.iter() {
                    if let Some(m) = reg.wzor.find(&txt) {
                        let line = linia_meczu(&txt, m.start());
                        wyn.push(u(
                            reg.waga,
                            reg.opis,
                            format!("{rel}:{line}"),
                            reg.poprawka,
                        ));
                    }
                }
            }
        }
    }
    let wzor_gita: String = SEKRETY[..7]
        .iter()
        .map(|(_, w)| *w)
        .collect::<Vec<_>>()
        .join("|");
    let historia = git(
        root,
        &[
            "log",
            "-p",
            "--all",
            "-G",
            wzor_gita.as_str(),
            "--format=@@%h",
        ],
    )?;
    let mut hits: HashSet<String> = HashSet::new();
    for idx in 0..7 {
        let re = &SEKRETY_RE[idx];
        for m in re.find_iter(&historia) {
            hits.insert(pierwsze_znaki(m.as_str(), 12));
        }
    }
    if !hits.is_empty() {
        wyn.push(u(
            "KRYTYCZNE",
            format!("sekrety w historii gita ({})", hits.len()),
            "git log",
            "UNIEWAŻNIJ klucze (usunięcie z historii nie wystarczy: kopie już istnieją); potem git filter-repo",
        ));
    }
    let npm = przenosne::program(OsStr::new("npm"), None);
    if root.join("package.json").exists()
        && let Some(npm) = npm
    {
        let out = Command::new(npm)
            .args(["audit", "--json", "--omit=dev"])
            .current_dir(root)
            .output()
            .map_err(|e| {
                if e.kind() == io::ErrorKind::NotFound {
                    BladSkryptu::wyjatek("FileNotFoundError", "[Errno 2] No such file or directory: 'npm'")
                } else {
                    BladSkryptu::wyjatek("OSError", e.to_string())
                }
            })?;
        let stdout = proces_tekst(&out.stdout);
        let tekst = if stdout.is_empty() { "{}" } else { &stdout };
        if let Ok(wartosc) = serde_json::from_str::<Value>(tekst) {
            let v = wartosc
                .get("metadata")
                .filter(|&x| prawdziwa(x))
                .and_then(|x| x.get("vulnerabilities"))
                .filter(|&x| prawdziwa(x));
            if let Some(v) = v
                && let Some(map) = v.as_object()
            {
                for (waga, klucz) in [("KRYTYCZNE", "critical"), ("WYSOKIE", "high")] {
                    if let Some(wartosc) = map.get(klucz)
                        && prawdziwa(wartosc)
                    {
                        wyn.push(u(
                            waga,
                            format!(
                                "zależności z podatnościami: {} ({klucz})",
                                tekst_pythona(wartosc)
                            ),
                            "package.json",
                            "npm audit fix; większe skoki wersji ręcznie z testem",
                        ));
                    }
                }
            }
        }
    }
    Ok(wyn)
}

fn odleglosc1(a: &str, b: &str) -> bool {
    let a: Vec<char> = a.chars().collect();
    let b: Vec<char> = b.chars().collect();
    if a == b || (a.len() as isize - b.len() as isize).abs() > 1 {
        return false;
    }
    if a.len() == b.len() {
        let rozne: Vec<usize> = (0..a.len()).filter(|&i| a[i] != b[i]).collect();
        return rozne.len() == 1
            || (rozne.len() == 2
                && rozne[1] == rozne[0] + 1
                && a[rozne[0]] == b[rozne[1]]
                && a[rozne[1]] == b[rozne[0]]);
    }
    let (krotsza, dluzsza) = if a.len() < b.len() {
        (&a, &b)
    } else {
        (&b, &a)
    };
    (0..dluzsza.len()).any(|i| {
        let mut kopia = dluzsza.clone();
        kopia.remove(i);
        kopia == *krotsza
    })
}

// ------------------------------------------------------------------------------------------ TOML (project)

fn usun_komentarz(linia: &str) -> String {
    let znaki: Vec<char> = linia.chars().collect();
    let mut i = 0usize;
    let mut cudzyslow: Option<char> = None;
    let mut ucieczka = false;
    while i < znaki.len() {
        let z = znaki[i];
        if let Some(q) = cudzyslow {
            if q == '"' && ucieczka {
                ucieczka = false;
            } else if q == '"' && z == '\\' {
                ucieczka = true;
            } else if z == q {
                cudzyslow = None;
            }
        } else if z == '"' || z == '\'' {
            cudzyslow = Some(z);
        } else if z == '#' {
            return znaki[..i].iter().copied().collect();
        }
        i += 1;
    }
    linia.to_owned()
}

fn znajdz_rownanie(linia: &str) -> Option<usize> {
    let znaki: Vec<char> = linia.chars().collect();
    let mut cudzyslow: Option<char> = None;
    let mut ucieczka = false;
    let mut offset_bajtow = 0usize;
    for (i, &z) in znaki.iter().enumerate() {
        if let Some(q) = cudzyslow {
            if q == '"' && ucieczka {
                ucieczka = false;
            } else if q == '"' && z == '\\' {
                ucieczka = true;
            } else if z == q {
                cudzyslow = None;
            }
        } else if z == '"' || z == '\'' {
            cudzyslow = Some(z);
        } else if z == '=' {
            return Some(offset_bajtow);
        }
        offset_bajtow += z.len_utf8();
        let _ = i;
    }
    None
}

fn wartosc_zbalansowana(wartosc: &str) -> bool {
    let mut cudzyslow: Option<char> = None;
    let mut ucieczka = false;
    let mut glebokosc = 0i32;
    for z in wartosc.chars() {
        if let Some(q) = cudzyslow {
            if q == '"' && ucieczka {
                ucieczka = false;
            } else if q == '"' && z == '\\' {
                ucieczka = true;
            } else if z == q {
                cudzyslow = None;
            }
        } else {
            match z {
                '"' | '\'' => cudzyslow = Some(z),
                '[' | '{' => glebokosc += 1,
                ']' | '}' => glebokosc -= 1,
                _ => {}
            }
        }
    }
    cudzyslow.is_none() && glebokosc <= 0
}

fn parsuj_napis_podstawowy(znaki: &[char], i: &mut usize) -> Option<String> {
    if znaki.get(*i) != Some(&'"') {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < znaki.len() {
        let z = znaki[*i];
        if z == '"' {
            *i += 1;
            return Some(out);
        }
        if z == '\n' || z == '\r' {
            return None;
        }
        if z == '\\' {
            *i += 1;
            let esc = *znaki.get(*i)?;
            *i += 1;
            match esc {
                'b' => out.push('\u{08}'),
                't' => out.push('\t'),
                'n' => out.push('\n'),
                'f' => out.push('\u{0c}'),
                'r' => out.push('\r'),
                '"' => out.push('"'),
                '\\' => out.push('\\'),
                'u' | 'U' => {
                    let ile = if esc == 'u' { 4 } else { 8 };
                    let mut hex = String::new();
                    for _ in 0..ile {
                        let c = *znaki.get(*i)?;
                        *i += 1;
                        hex.push(c);
                    }
                    let kod = u32::from_str_radix(&hex, 16).ok()?;
                    out.push(char::from_u32(kod)?);
                }
                _ => return None,
            }
            continue;
        }
        out.push(z);
        *i += 1;
    }
    None
}

fn parsuj_napis_literowy(znaki: &[char], i: &mut usize) -> Option<String> {
    if znaki.get(*i) != Some(&'\'') {
        return None;
    }
    *i += 1;
    let mut out = String::new();
    while *i < znaki.len() {
        let z = znaki[*i];
        if z == '\'' {
            *i += 1;
            return Some(out);
        }
        if z == '\n' || z == '\r' {
            return None;
        }
        out.push(z);
        *i += 1;
    }
    None
}

fn parsuj_tablice_stringow(s: &str) -> Option<Vec<String>> {
    let znaki: Vec<char> = s.chars().collect();
    let mut i = 0usize;
    while i < znaki.len() && znaki[i].is_whitespace() {
        i += 1;
    }
    if znaki.get(i) != Some(&'[') {
        return None;
    }
    i += 1;
    let mut wynik = Vec::new();
    loop {
        while i < znaki.len() && znaki[i].is_whitespace() {
            i += 1;
        }
        if i >= znaki.len() {
            return None;
        }
        if znaki[i] == ']' {
            i += 1;
            break;
        }
        let tekst = if znaki[i] == '"' {
            parsuj_napis_podstawowy(&znaki, &mut i)?
        } else if znaki[i] == '\'' {
            parsuj_napis_literowy(&znaki, &mut i)?
        } else {
            return None;
        };
        wynik.push(tekst);
        while i < znaki.len() && znaki[i].is_whitespace() {
            i += 1;
        }
        if i >= znaki.len() {
            return None;
        }
        if znaki[i] == ',' {
            i += 1;
            continue;
        }
        if znaki[i] == ']' {
            i += 1;
            break;
        }
        return None;
    }
    while i < znaki.len() && znaki[i].is_whitespace() {
        i += 1;
    }
    if i != znaki.len() {
        return None;
    }
    Some(wynik)
}

fn parsuj_toml_projekt(tekst: &str) -> Vec<String> {
    let wszystkie = linie(tekst);
    let mut tabela: Vec<String> = Vec::new();
    let mut wynik: Vec<String> = Vec::new();
    let mut i = 0usize;
    while i < wszystkie.len() {
        let bez_komentarza = usun_komentarz(wszystkie[i]);
        let przycieta = system::py_strip(&bez_komentarza);
        if przycieta.is_empty() {
            i += 1;
            continue;
        }
        if przycieta.starts_with('[') {
            let Some(koniec) = przycieta.find(']') else {
                return Vec::new();
            };
            let wnetrze = system::py_strip(&przycieta[1..koniec]);
            tabela = wnetrze
                .split('.')
                .map(|czesc| {
                    system::py_strip(czesc)
                        .trim_matches('"')
                        .trim_matches('\'')
                        .to_owned()
                })
                .collect();
            i += 1;
            continue;
        }
        let Some(eq) = znajdz_rownanie(przycieta) else {
            i += 1;
            continue;
        };
        let klucz = system::py_strip(&przycieta[..eq])
            .trim_matches('"')
            .trim_matches('\'')
            .to_owned();
        let mut wartosc = przycieta[eq + 1..].to_owned();
        let interesuje = (tabela.len() == 1 && tabela[0] == "project" && klucz == "dependencies")
            || (tabela.len() == 2
                && tabela[0] == "project"
                && tabela[1] == "optional-dependencies");
        if interesuje {
            while !wartosc_zbalansowana(&wartosc) {
                i += 1;
                if i >= wszystkie.len() {
                    return Vec::new();
                }
                wartosc.push('\n');
                wartosc.push_str(&usun_komentarz(wszystkie[i]));
            }
            match parsuj_tablice_stringow(wartosc.trim()) {
                Some(lista) => wynik.extend(lista),
                None => return Vec::new(),
            }
        } else if wartosc.trim_start().starts_with('[') || wartosc.trim_start().starts_with('{') {
            while !wartosc_zbalansowana(&wartosc) {
                i += 1;
                if i >= wszystkie.len() {
                    break;
                }
                wartosc.push('\n');
                wartosc.push_str(&usun_komentarz(wszystkie[i]));
            }
        }
        i += 1;
    }
    wynik
}

fn manifesty(root: &Path) -> Vec<(String, String, String)> {
    let mut out: Vec<(String, String, String)> = Vec::new();
    let pj = root.join("package.json");
    if pj.is_file()
        && let Some(tekst) = czytaj_tekst_scisly(&pj)
        && let Ok(Value::Object(d)) = serde_json::from_str::<Value>(&tekst)
    {
        for sekcja in ["dependencies", "devDependencies", "optionalDependencies"] {
            if let Some(mapa) = d.get(sekcja).and_then(Value::as_object) {
                for (nazwa, spec) in mapa {
                    let spec_tekst = tekst_pythona(spec);
                    if !RE_SPEC_LOKALNY.is_match(&spec_tekst) {
                        out.push(("npm".to_owned(), nazwa.clone(), "package.json".to_owned()));
                    }
                }
            }
        }
    }
    let mut reqs: Vec<(String, PathBuf)> = Vec::new();
    if let Ok(czytnik) = fs::read_dir(root) {
        for wpis in czytnik.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.starts_with("requirements") && nazwa.ends_with(".txt") {
                reqs.push((nazwa, wpis.path()));
            }
        }
    }
    reqs.sort_by(|a, b| a.0.cmp(&b.0));
    for (nazwa_pliku_req, sciezka) in reqs {
        let Some(tekst) = czytaj_tekst_ignore(&sciezka) else {
            continue;
        };
        for linia in linie(&tekst) {
            let m = RE_SPEC_PAKIETU.captures(linia);
            let bez_spacji = linia.trim_start_matches(system::py_isspace);
            if let Some(caps) = m
                && !(bez_spacji.starts_with('#') || bez_spacji.starts_with('-'))
                && let Some(grupa) = caps.get(1)
            {
                out.push((
                    "pypi".to_owned(),
                    grupa.as_str().to_owned(),
                    nazwa_pliku_req.clone(),
                ));
            }
        }
    }
    let pp = root.join("pyproject.toml");
    if pp.is_file()
        && let Some(tekst) = czytaj_tekst_scisly(&pp)
    {
        for spec in parsuj_toml_projekt(&tekst) {
            if let Some(caps) = RE_SPEC_PAKIETU.captures(&spec)
                && let Some(grupa) = caps.get(1)
            {
                out.push((
                    "pypi".to_owned(),
                    grupa.as_str().to_owned(),
                    "pyproject.toml".to_owned(),
                ));
            }
        }
    }
    let mut widziane: HashSet<(String, String, String)> = HashSet::new();
    let mut wynik = Vec::new();
    for wpis in out {
        if widziane.insert(wpis.clone()) {
            wynik.push(wpis);
        }
    }
    wynik
}

fn json_z(url: &str, timeout: u64) -> (i64, Value) {
    let klient = match Klient::z_limitem(Duration::from_secs(timeout)) {
        Ok(k) => k,
        Err(_) => return (0, Value::Null),
    };
    let naglowki = [("Accept".to_owned(), "application/json".to_owned())];
    let odp = match klient.odpowiedz(url, UA, &naglowki, 0) {
        Ok(o) => o,
        Err(_) => return (0, Value::Null),
    };
    let status = i64::from(odp.status());
    if status >= 400 {
        return (status, Value::Null);
    }
    let mut dane = Vec::new();
    let mut czytnik = odp.into_reader().take(8_000_000);
    if czytnik.read_to_end(&mut dane).is_err() {
        return (0, Value::Null);
    }
    if dane.is_empty() {
        return (status, Value::Null);
    }
    match serde_json::from_slice::<Value>(&dane) {
        Ok(v) => (status, v),
        Err(_) => (0, Value::Null),
    }
}

#[derive(Debug, Clone)]
struct Pakiet {
    istnieje: Option<bool>,
    pobrania: Option<Value>,
    utworzony: Option<String>,
}

impl Pakiet {
    fn nieznany() -> Self {
        Pakiet {
            istnieje: None,
            pobrania: None,
            utworzony: None,
        }
    }
}

fn wartosc_z_obiektu<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object()
        .and_then(|m| m.get(klucz))
        .filter(|x| !x.is_null())
}

fn liczba_f64(v: &Value) -> Option<f64> {
    v.as_f64()
}

fn pakiet(eko: &str, nazwa: &str) -> Pakiet {
    if eko == "npm" {
        let kod_url = format!(
            "https://api.npmjs.org/downloads/point/last-week/{}",
            quote_py(nazwa, "@")
        );
        let (kod, dl) = json_z(&kod_url, 10);
        let pobrania = if kod == 200 {
            wartosc_z_obiektu(&dl, "downloads").cloned()
        } else {
            None
        };
        if let Some(p) = &pobrania
            && liczba_f64(p).is_some_and(|x| x >= 10_000.0)
        {
            return Pakiet {
                istnieje: Some(true),
                pobrania,
                utworzony: None,
            };
        }
        let kod_url = format!("https://registry.npmjs.org/{}", quote_py(nazwa, "@"));
        let (kod, doc) = json_z(&kod_url, 10);
        if kod == 404 {
            return Pakiet {
                istnieje: Some(false),
                pobrania: None,
                utworzony: None,
            };
        }
        if kod != 200 {
            return Pakiet::nieznany();
        }
        let utworzony = wartosc_z_obiektu(&doc, "time")
            .and_then(|time| wartosc_z_obiektu(time, "created"))
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
            .map(str::to_owned);
        return Pakiet {
            istnieje: Some(true),
            pobrania,
            utworzony,
        };
    }
    let kod_url = format!(
        "https://pypi.org/pypi/{}/json",
        quote_py(nazwa, "/")
    );
    let (kod, doc) = json_z(&kod_url, 10);
    if kod == 404 {
        return Pakiet {
            istnieje: Some(false),
            pobrania: None,
            utworzony: None,
        };
    }
    if kod != 200 {
        return Pakiet::nieznany();
    }
    let mut daty: Vec<String> = Vec::new();
    if let Some(releases) = doc
        .as_object()
        .and_then(|m| m.get("releases"))
        .and_then(Value::as_object)
    {
        for pliki in releases.values() {
            if let Some(lista) = pliki.as_array() {
                for f in lista {
                    if let Some(data) = f
                        .as_object()
                        .and_then(|m| m.get("upload_time_iso_8601"))
                        .and_then(Value::as_str)
                        && !data.is_empty()
                    {
                        daty.push(data.to_owned());
                    }
                }
            }
        }
    }
    let utworzony = daty.into_iter().min();
    let url_stats = format!(
        "https://pypistats.org/api/packages/{}/recent",
        nazwa.to_lowercase()
    );
    let (kod2, st) = json_z(&url_stats, 10);
    let pobrania = if kod2 == 200 {
        wartosc_z_obiektu(&st, "data")
            .and_then(|d| wartosc_z_obiektu(d, "last_week"))
            .cloned()
    } else {
        None
    };
    Pakiet {
        istnieje: Some(true),
        pobrania,
        utworzony,
    }
}

fn pobierz_pakiety(lista: &[(String, String, String)]) -> Vec<Pakiet> {
    let n = lista.len();
    if n == 0 {
        return Vec::new();
    }
    let mut wyniki: Vec<Option<Pakiet>> = (0..n).map(|_| None).collect();
    let indeks = AtomicUsize::new(0);
    std::thread::scope(|s| {
        let (tx, rx) = mpsc::channel::<(usize, Pakiet)>();
        for _ in 0..6.min(n) {
            let tx = tx.clone();
            let indeks = &indeks;
            s.spawn(move || {
                loop {
                    let i = indeks.fetch_add(1, Ordering::Relaxed);
                    if i >= n {
                        break;
                    }
                    let wynik = pakiet(&lista[i].0, &lista[i].1);
                    if tx.send((i, wynik)).is_err() {
                        break;
                    }
                }
            });
        }
        drop(tx);
        for _ in 0..n {
            if let Ok((i, p)) = rx.recv() {
                wyniki[i] = Some(p);
            }
        }
    });
    wyniki.into_iter().map(|x| x.unwrap_or_else(Pakiet::nieznany)).collect()
}

fn zaleznosci(root: &Path, dzis: Option<NaiveDate>, stan: &mut Stan) -> Vec<Value> {
    let lista: Vec<(String, String, String)> = manifesty(root).into_iter().take(200).collect();
    if lista.is_empty() {
        return Vec::new();
    }
    let dzis = dzis.unwrap_or_else(|| chrono::Local::now().date_naive());
    let dane = pobierz_pakiety(&lista);
    let mut wyn = Vec::new();
    for ((eko, nazwa, plik), d) in lista.into_iter().zip(dane) {
        let Some(istnieje) = d.istnieje else {
            stan
                .uwagi
                .push(format!("{eko} {nazwa}: rejestr nie odpowiedział, nie oceniono"));
            continue;
        };
        if !istnieje {
            wyn.push(u(
                "WYSOKIE",
                format!("zależność {nazwa} nie istnieje w rejestrze {eko} (nazwa zmyślona?)"),
                plik,
                "usuń albo znajdź prawdziwy pakiet; nazwę sprawdza człowiek w rejestrze, zanim ktoś ją zarejestruje",
            ));
            continue;
        }
        let pobrania = d.pobrania.clone();
        let mut wiek: Option<i64> = None;
        if let Some(utworzony) = &d.utworzony {
            let pierwsze = pierwsze_znaki(utworzony, 10);
            if let Ok(data) = NaiveDate::parse_from_str(&pierwsze, "%Y-%m-%d") {
                wiek = Some((dzis - data).num_days());
            }
        }
        let malo = pobrania
            .as_ref()
            .and_then(liczba_f64)
            .is_some_and(|x| x < 1000.0);
        let popularne = if eko == "npm" {
            POPULARNE_NPM
        } else {
            POPULARNE_PYPI
        };
        let nazwa_mala = nazwa.to_lowercase();
        let podobny = popularne
            .split_whitespace()
            .find(|p| odleglosc1(&nazwa_mala, p))
            .map(str::to_owned);
        let pobrania_tekst = pobrania
            .as_ref()
            .map(tekst_pythona)
            .unwrap_or_else(|| "?".to_owned());
        if let Some(podobny) = &podobny
            && (pobrania.is_none()
                || pobrania
                    .as_ref()
                    .and_then(liczba_f64)
                    .is_some_and(|x| x < 10_000.0))
        {
            wyn.push(u(
                "WYSOKIE",
                format!(
                    "zależność {nazwa} różni się jedną literą od popularnego {podobny} ({pobrania_tekst} pobrań/tydz.)"
                ),
                plik,
                format!(
                    "literówka albo podszycie: użyj {podobny}, chyba że {nazwa} to świadomy wybór z opisem"
                ),
            ));
        } else if let Some(wiek) = wiek
            && wiek < 90
            && (malo || pobrania.is_none())
        {
            wyn.push(u(
                "ŚREDNIE",
                format!(
                    "zależność {nazwa} jest nowa ({wiek} dni) i mało używana ({pobrania_tekst} pobrań/tydz.)"
                ),
                plik,
                "sprawdź repozytorium, autora i skrypty instalacyjne; w razie wątpliwości zamień na znany pakiet",
            ));
        }
    }
    wyn
}

fn rls_w_sql(root: &Path) -> Vec<Value> {
    let mut wyn = Vec::new();
    for p in pliki(root) {
        let nazwa = nazwa_pliku(&p.sciezka);
        if sufiks_py(&nazwa).to_lowercase() != ".sql" {
            continue;
        }
        let Some(txt) = czytaj_tekst_ignore(&p.sciezka) else {
            continue;
        };
        if !RE_POLITYKA.is_match(&txt) {
            continue;
        }
        let mut zle: Vec<(String, usize)> = Vec::new();
        for caps in RE_AUTH_POLITYKA.captures_iter(&txt) {
            let Some(m) = caps.get(0) else {
                continue;
            };
            let przed = ostatnie_znaki_przed(&txt, m.start(), 20);
            if !RE_SELECT_NA_WEJSICU.is_match(przed)
                && let Some(grupa) = caps.get(1)
            {
                zle.push((grupa.as_str().to_owned(), m.start()));
            }
        }
        if let Some((grupa, start)) = zle.first() {
            let line = linia_meczu(&txt, *start);
            wyn.push(u(
                "NISKIE",
                format!(
                    "polityka RLS liczy auth.{grupa}() dla każdego wiersza ({}× w pliku; wydajność)",
                    zle.len()
                ),
                format!("{}:{line}", p.rel),
                format!(
                    "(select auth.{grupa}()) zamiast auth.{grupa}() i indeks na kolumnie z polityki (np. user_id)"
                ),
            ));
        }
    }
    wyn
}

// ------------------------------------------------------------------------------------------ EXIF / GPS

fn czytaj_u16(t: &[u8], o: usize, maly: bool) -> Option<u16> {
    let koniec = o.checked_add(2)?;
    if koniec > t.len() {
        return None;
    }
    let b = [t[o], t[o + 1]];
    Some(if maly {
        u16::from_le_bytes(b)
    } else {
        u16::from_be_bytes(b)
    })
}

fn czytaj_u32(t: &[u8], o: usize, maly: bool) -> Option<u32> {
    let koniec = o.checked_add(4)?;
    if koniec > t.len() {
        return None;
    }
    let b = [t[o], t[o + 1], t[o + 2], t[o + 3]];
    Some(if maly {
        u32::from_le_bytes(b)
    } else {
        u32::from_be_bytes(b)
    })
}

#[derive(Debug)]
enum WartoscTiff {
    Tekst(String),
    Liczby(Vec<f64>),
}

fn ifd_tiff(t: &[u8], off: usize, maly: bool) -> HashMap<u16, (u16, u32, usize)> {
    let mut wpisy = HashMap::new();
    let Some(koniec_n) = off.checked_add(2) else {
        return wpisy;
    };
    if koniec_n > t.len() {
        return wpisy;
    }
    let Some(n) = czytaj_u16(t, off, maly) else {
        return wpisy;
    };
    for i in 0..usize::from(n.min(200)) {
        let Some(o) = off
            .checked_add(2)
            .and_then(|x| x.checked_add(12usize.checked_mul(i)?))
        else {
            break;
        };
        let Some(koniec) = o.checked_add(12) else {
            break;
        };
        if koniec > t.len() {
            break;
        }
        let Some(tag) = czytaj_u16(t, o, maly) else {
            break;
        };
        let Some(typ) = czytaj_u16(t, o + 2, maly) else {
            break;
        };
        let Some(ile) = czytaj_u32(t, o + 4, maly) else {
            break;
        };
        wpisy.insert(tag, (typ, ile, o + 8));
    }
    wpisy
}

fn wartosc_tiff(
    t: &[u8],
    typ: u16,
    ile: u32,
    o: usize,
    maly: bool,
) -> Option<WartoscTiff> {
    if typ == 2 {
        if o >= t.len() {
            return Some(WartoscTiff::Tekst(String::new()));
        }
        let b = t[o];
        if b < 128 {
            return Some(WartoscTiff::Tekst((b as char).to_string()));
        }
        return Some(WartoscTiff::Tekst(String::new()));
    }
    if typ == 5 {
        let p = czytaj_u32(t, o, maly)? as usize;
        let ile_usize = ile as usize;
        let rozmiar = ile_usize.checked_mul(8)?;
        let koniec = p.checked_add(rozmiar)?;
        if koniec > t.len() {
            return None;
        }
        let mut liczby = Vec::with_capacity(ile_usize);
        for k in 0..ile_usize {
            let off = p + 8 * k;
            let a = czytaj_u32(t, off, maly)?;
            let b = czytaj_u32(t, off + 4, maly)?;
            liczby.push(if b != 0 {
                f64::from(a) / f64::from(b)
            } else {
                0.0
            });
        }
        return Some(WartoscTiff::Liczby(liczby));
    }
    None
}

fn gps_tiff(t: &[u8]) -> Option<(f64, f64)> {
    if t.len() < 8 || !(t.starts_with(b"II") || t.starts_with(b"MM")) {
        return None;
    }
    let maly = t.starts_with(b"II");
    let off0 = czytaj_u32(t, 4, maly)? as usize;
    let gl = ifd_tiff(t, off0, maly);
    let &(_typ, _ile, o) = gl.get(&0x8825)?;
    let gps_off = czytaj_u32(t, o, maly)? as usize;
    let g = ifd_tiff(t, gps_off, maly);
    let mut st: Vec<f64> = Vec::new();
    for (ref_tag, val_tag) in [(1u16, 2u16), (3u16, 4u16)] {
        let &(rtyp, rile, ro) = g.get(&ref_tag)?;
        let &(vtyp, vile, vo) = g.get(&val_tag)?;
        let r = wartosc_tiff(t, rtyp, rile, ro, maly);
        let v = wartosc_tiff(t, vtyp, vile, vo, maly);
        let liczby = match v {
            Some(WartoscTiff::Liczby(x)) if x.len() >= 3 => x,
            _ => return None,
        };
        let kierunek = match r {
            Some(WartoscTiff::Tekst(s)) => s,
            _ => String::new(),
        };
        let x = liczby[0] + liczby[1] / 60.0 + liczby[2] / 3600.0;
        st.push(if kierunek == "S" || kierunek == "W" {
            -x
        } else {
            x
        });
    }
    if st.len() != 2 {
        return None;
    }
    if (st[0].abs() < 1e-6 && st[1].abs() < 1e-6)
        || st[0].abs() > 90.0
        || st[1].abs() > 180.0
    {
        return None;
    }
    Some((zaokraglij(st[0], 5), zaokraglij(st[1], 5)))
}

fn xmp_stopnie(v: &str) -> Option<f64> {
    let m = RE_XMP_STOPNIE.captures(system::py_strip(v))?;
    let stopnie = m.get(1)?.as_str().parse::<f64>().ok()?;
    let minuty = m
        .get(2)
        .and_then(|x| x.as_str().parse::<f64>().ok())
        .unwrap_or(0.0);
    let sekundy = m
        .get(3)
        .and_then(|x| x.as_str().parse::<f64>().ok())
        .unwrap_or(0.0);
    let x = stopnie + minuty / 60.0 + sekundy / 3600.0;
    let kierunek = m.get(4)?.as_str();
    Some(if kierunek == "S" || kierunek == "W" {
        -x
    } else {
        x
    })
}

fn znajdz_bajty(b: &[u8], needle: &[u8], od: usize) -> Option<usize> {
    if od > b.len() || needle.is_empty() {
        return None;
    }
    b[od..]
        .windows(needle.len())
        .position(|w| w == needle)
        .map(|p| p + od)
}

fn gps_w_obrazie(b: &[u8]) -> Option<(f64, f64)> {
    let mut kandydaci: Vec<&[u8]> = Vec::new();
    if b.len() >= 4 && (b.starts_with(b"II*\x00") || b.starts_with(b"MM\x00*")) {
        kandydaci.push(b);
    }
    if b.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut o = 8usize;
        while o + 8 <= b.len() {
            let n = u32::from_be_bytes([b[o], b[o + 1], b[o + 2], b[o + 3]]) as usize;
            let typ = &b[o + 4..o + 8];
            if typ == &b"eXIf"[..] {
                let start = o + 8;
                let end = start.saturating_add(n).min(b.len());
                if start <= b.len() {
                    kandydaci.push(&b[start..end]);
                }
            }
            if typ == &b"IDAT"[..] {
                break;
            }
            o = match o.checked_add(12).and_then(|x| x.checked_add(n)) {
                Some(x) => x,
                None => break,
            };
        }
    }
    if b.len() >= 12 && b.starts_with(b"RIFF") && b[8..12] == b"WEBP"[..] {
        let mut o = 12usize;
        while o + 8 <= b.len() {
            let typ = &b[o..o + 4];
            let n = u32::from_le_bytes([b[o + 4], b[o + 5], b[o + 6], b[o + 7]]) as usize;
            if typ == &b"EXIF"[..] {
                let start = o + 8;
                let end = start.saturating_add(n).min(b.len());
                if start <= b.len() {
                    let kawal = &b[start..end];
                    if kawal.starts_with(b"Exif\x00\x00") {
                        kandydaci.push(&kawal[6..]);
                    } else {
                        kandydaci.push(kawal);
                    }
                }
            }
            o = match o
                .checked_add(8)
                .and_then(|x| x.checked_add(n))
                .and_then(|x| x.checked_add(n & 1))
            {
                Some(x) => x,
                None => break,
            };
        }
    }
    let mut o = znajdz_bajty(b, b"Exif\x00\x00", 0);
    while let Some(pos) = o {
        if kandydaci.len() >= 8 {
            break;
        }
        kandydaci.push(&b[pos + 6..]);
        o = znajdz_bajty(b, b"Exif\x00\x00", pos + 6);
    }
    for k in kandydaci {
        if let Some(gps) = gps_tiff(k) {
            return Some(gps);
        }
    }
    let mut lat: Option<f64> = None;
    let mut lon: Option<f64> = None;
    if let Some(caps) = RE_XMP_LAT.captures(b)
        && let Some(grupa) = caps.get(1)
    {
        let tekst: String = grupa
            .as_bytes()
            .iter()
            .filter(|&&x| x < 128)
            .map(|&x| x as char)
            .collect();
        lat = xmp_stopnie(&tekst);
    }
    if let Some(caps) = RE_XMP_LON.captures(b)
        && let Some(grupa) = caps.get(1)
    {
        let tekst: String = grupa
            .as_bytes()
            .iter()
            .filter(|&&x| x < 128)
            .map(|&x| x as char)
            .collect();
        lon = xmp_stopnie(&tekst);
    }
    if let (Some(lat), Some(lon)) = (lat, lon) {
        return Some((zaokraglij(lat, 5), zaokraglij(lon, 5)));
    }
    None
}

fn gps_ustalenie(gps: (f64, f64), gdzie: impl Into<String>, poprawka: &str) -> Value {
    let mapa = format!(
        "https://www.openstreetmap.org/?mlat={0}&mlon={1}#map=17/{0}/{1}",
        repr_float(gps.0),
        repr_float(gps.1)
    );
    u(
        "ŚREDNIE",
        format!(
            "zdjęcie zdradza miejsce zrobienia (GPS {}, {}; {mapa})",
            repr_float(gps.0),
            repr_float(gps.1)
        ),
        gdzie,
        poprawka,
    )
}

fn gps_w_repo(root: &Path) -> Vec<Value> {
    let mut wyn = Vec::new();
    for wpis in chodz_wpisy(root) {
        let nazwa = nazwa_pliku(&wpis.sciezka);
        let sufiks = sufiks_py(&nazwa).to_lowercase();
        if !matches!(
            sufiks.as_str(),
            ".jpg" | ".jpeg" | ".png" | ".webp" | ".heic" | ".heif" | ".avif" | ".tif" | ".tiff"
        ) || czy_pomin(&wpis.rel)
        {
            continue;
        }
        let meta = match fs::metadata(&wpis.sciezka) {
            Ok(m) => m,
            Err(_) => continue,
        };
        if !meta.is_file() {
            continue;
        }
        let dane = match fs::File::open(&wpis.sciezka) {
            Ok(f) => {
                let mut bufor = Vec::new();
                let mut czytnik = f.take(POCZATEK as u64);
                if czytnik.read_to_end(&mut bufor).is_err() {
                    continue;
                }
                bufor
            }
            Err(_) => continue,
        };
        if let Some(gps) = gps_w_obrazie(&dane) {
            let poprawka = format!(
                "{USUN_GPS}; potem commit (stara wersja zostaje w historii gita: jeśli to adres prywatny, powiedz właścicielowi)"
            );
            wyn.push(gps_ustalenie(gps, wpis.rel, poprawka.as_str()));
        }
    }
    wyn
}

// ------------------------------------------------------------------------------------------ HTTP / strona

#[derive(Debug, Clone)]
struct Odpowiedz {
    status: u16,
    naglowki: HashMap<String, String>,
    ciasteczka: Vec<String>,
    cialo: Vec<u8>,
}

impl Odpowiedz {
    fn pusta() -> Self {
        Odpowiedz {
            status: 0,
            naglowki: HashMap::new(),
            ciasteczka: Vec::new(),
            cialo: Vec::new(),
        }
    }
}

struct OpcjePobrania {
    timeout: u64,
    limit: usize,
    przekierowania: bool,
}

fn pobierz(
    stan: &mut Stan,
    url: &str,
    method: &str,
    headers: &[(String, String)],
    dane: Option<&[u8]>,
    opcje: OpcjePobrania,
) -> Result<Odpowiedz, BladSkryptu> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(opcje.timeout))
        .timeout_read(Duration::from_secs(opcje.timeout))
        .timeout_write(Duration::from_secs(opcje.timeout))
        .redirects(0)
        .build();
    let mut biezacy = url.to_owned();
    let mut metoda = method.to_owned();
    let mut cialo_dane = dane;
    let mut ostatni: Option<Odpowiedz> = None;
    for _ in 0..=MAX_PRZEKIEROWAN {
        if !kolejka(stan, &biezacy) {
            return Ok(Odpowiedz::pusta());
        }
        let mut req = agent.request(metoda.as_str(), biezacy.as_str());
        req = req.set("User-Agent", UA);
        for (k, v) in headers {
            req = req.set(k.as_str(), v.as_str());
        }
        let wynik = if let Some(d) = cialo_dane {
            req.send_bytes(d)
        } else {
            req.call()
        };
        let odp = match wynik {
            Ok(o) => o,
            Err(ureq::Error::Status(_, o)) => o,
            Err(ureq::Error::Transport(t)) => {
                return Err(BladSkryptu::wyjatek(
                    "URLError",
                    format!("<urlopen error {t}>"),
                ));
            }
        };
        let status = odp.status();
        let ciasteczka: Vec<String> = odp
            .all("Set-Cookie")
            .into_iter()
            .map(|v| v.to_string())
            .collect();
        let mut naglowki: HashMap<String, String> = HashMap::new();
        for nazwa in odp.headers_names() {
            let dolna = nazwa.to_ascii_lowercase();
            let wartosci = odp.all(&nazwa);
            if let Some(wartosc) = wartosci.last() {
                naglowki.insert(dolna, wartosc.to_string());
            }
        }
        let mut cialo = Vec::new();
        let mut czytnik = odp.into_reader().take(opcje.limit as u64);
        czytnik
            .read_to_end(&mut cialo)
            .map_err(|e| BladSkryptu::wyjatek("OSError", e.to_string()))?;
        let wynik = Odpowiedz {
            status,
            naglowki,
            ciasteczka,
            cialo,
        };
        let location = wynik
            .naglowki
            .get("location")
            .cloned()
            .unwrap_or_default();
        if !opcje.przekierowania
            || !matches!(status, 301 | 302 | 303 | 307 | 308)
            || location.is_empty()
        {
            return Ok(wynik);
        }
        biezacy = urljoin_py(&biezacy, &location);
        if status == 303 || (matches!(status, 301 | 302) && metoda == "POST") {
            metoda = "GET".to_owned();
            cialo_dane = None;
        }
        ostatni = Some(wynik);
    }
    Ok(ostatni.unwrap_or_else(Odpowiedz::pusta))
}

fn pobierz_get(
    stan: &mut Stan,
    url: &str,
    headers: &[(String, String)],
    limit: usize,
) -> Result<Odpowiedz, BladSkryptu> {
    pobierz(
        stan,
        url,
        "GET",
        headers,
        None,
        OpcjePobrania {
            timeout: 15,
            limit,
            przekierowania: true,
        },
    )
}

fn int_dodatni(tekst: &str) -> bool {
    tekst.chars().any(|z| wartosc_cyfry(z).is_some_and(|d| d > 0))
}

fn cache_wspolny(h: &HashMap<String, String>) -> Option<String> {
    let cc = h
        .get("cache-control")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    for nag in CDN_CACHE {
        let wartosc = h.get(nag).map(String::as_str).unwrap_or("");
        if let Some(m) = RE_CACHE_CDN_AGE.captures(&wartosc.to_lowercase())
            && m.get(1).is_some_and(|g| int_dodatni(g.as_str()))
        {
            return Some(format!("{nag}: {wartosc}"));
        }
    }
    if cc.contains("private") || cc.contains("no-store") {
        return None;
    }
    let m = RE_S_MAXAGE
        .captures(&cc)
        .or_else(|| RE_MAXAGE.captures(&cc));
    if cc.contains("public")
        || m.and_then(|x| x.get(1)).is_some_and(|g| int_dodatni(g.as_str()))
    {
        return h.get("cache-control").map(|v| format!("Cache-Control: {v}"));
    }
    None
}

fn z_cache(h: &HashMap<String, String>) -> bool {
    let cf = h
        .get("cf-cache-status")
        .map(|s| s.to_uppercase())
        .unwrap_or_default();
    let vercel = h
        .get("x-vercel-cache")
        .map(|s| s.to_uppercase())
        .unwrap_or_default();
    let x_cache = h
        .get("x-cache")
        .map(|s| s.to_lowercase())
        .unwrap_or_default();
    let age = h
        .get("age")
        .map(|s| system::py_strip(s.as_str()))
        .filter(|s| !s.is_empty())
        .and_then(|s| s.parse::<i64>().ok())
        .unwrap_or(0);
    cf == "HIT" || vercel == "HIT" || vercel == "STALE" || x_cache.contains("hit") || age > 0
}

fn base64_luzno(s: &str) -> Option<Vec<u8>> {
    let filtr: Vec<u8> = s
        .bytes()
        .filter(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'/' | b'='))
        .collect();
    if !filtr.len().is_multiple_of(4) {
        return None;
    }
    base64::engine::general_purpose::STANDARD.decode(filtr.as_slice()).ok()
}

fn rola_jwt(token: &str) -> Option<String> {
    let czesc = token.split('.').nth(1)?;
    let mut tekst = String::with_capacity(czesc.len());
    for z in czesc.chars() {
        if z == '-' {
            tekst.push('+');
        } else if z == '_' {
            tekst.push('/');
        } else if z.is_ascii_alphanumeric() || z == '+' || z == '/' || z == '=' {
            tekst.push(z);
        }
    }
    let pad = (4 - (tekst.len() % 4)) % 4;
    for _ in 0..pad {
        tekst.push('=');
    }
    let dane = base64::engine::general_purpose::STANDARD
        .decode(tekst.as_bytes())
        .ok()?;
    let wartosc: Value = serde_json::from_slice(&dane).ok()?;
    let rola = wartosc.get("role")?;
    if rola.is_null() {
        return None;
    }
    Some(tekst_pythona(rola))
}

fn sekrety_w_js(tekst: &str, gdzie: &str, skad: &str) -> Vec<Value> {
    let mut wyn = Vec::new();
    for (idx, para) in SEKRETY.iter().take(8).enumerate() {
        let (nazwa, _wzor) = *para;
        let re = &SEKRETY_RE[idx];
        for m in re.find_iter(tekst) {
            let s = m.as_str();
            if RE_SEKRET_JS_IGNOROWANY.is_match(s) {
                continue;
            }
            if nazwa.starts_with("klucz Supabase")
                && !matches!(
                    rola_jwt(s).as_deref(),
                    Some("service_role") | Some("supabase_admin")
                )
            {
                continue;
            }
            if nazwa == "klucz Google API" {
                wyn.push(u(
                    "ŚREDNIE",
                    format!("klucz Google API w {skad}"),
                    gdzie,
                    "klucze Maps/Firebase bywają publiczne: ogranicz je (referrer, lista API) w konsoli Google",
                ));
            } else {
                wyn.push(u(
                    "KRYTYCZNE",
                    format!("{nazwa} w {skad}"),
                    gdzie,
                    "klucz tylko na serwerze (trasa API/proxy); UNIEWAŻNIJ klucz u dostawcy",
                ));
            }
            break;
        }
    }
    wyn
}

fn krotko(zrodlo: &str) -> String {
    let krok1 = RE_MAP_HEADER.replace(zrodlo, "").into_owned();
    let krok2 = RE_MAP_DOT.replace(&krok1, "").into_owned();
    ostatnie_znaki(&krok2, 60).to_owned()
}

fn zaczyna_sie_od_klamry(b: &[u8]) -> bool {
    b.iter()
        .find(|&&x| !matches!(x, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c'))
        .is_some_and(|&x| x == b'{')
}

fn zaczyna_sie_od_znaku_mniejszosci(b: &[u8]) -> bool {
    b.iter()
        .find(|&&x| !matches!(x, b' ' | b'\t' | b'\n' | b'\r' | b'\x0b' | b'\x0c'))
        .is_some_and(|&x| x == b'<')
}

fn losowy_hex(bajty: usize) -> Result<String, BladSkryptu> {
    let mut dane = vec![0u8; bajty];
    getrandom::getrandom(&mut dane)
        .map_err(|e| BladSkryptu::wyjatek("OSError", format!("getrandom: {e}")))?;
    let mut out = String::with_capacity(bajty * 2);
    for b in dane {
        out.push_str(&format!("{b:02x}"));
    }
    Ok(out)
}

fn losowy_token_urlsafe(bajty: usize) -> Result<String, BladSkryptu> {
    let mut dane = vec![0u8; bajty];
    getrandom::getrandom(&mut dane)
        .map_err(|e| BladSkryptu::wyjatek("OSError", format!("getrandom: {e}")))?;
    Ok(base64::engine::general_purpose::URL_SAFE_NO_PAD.encode(dane))
}

fn tresc_mapy(v: &Value) -> Option<&str> {
    match v {
        Value::String(s) if !system::py_strip(s).is_empty() => Some(s.as_str()),
        _ => None,
    }
}

fn mapa_zrodel(
    stan: &mut Stan,
    js: &str,
    tekst: &str,
    naglowki: &HashMap<String, String>,
    sondy: bool,
) -> Result<Vec<Value>, BladSkryptu> {
    let mut ref_url = naglowki
        .get("sourcemap")
        .filter(|s| !s.is_empty())
        .or_else(|| naglowki.get("x-sourcemap").filter(|s| !s.is_empty()))
        .cloned()
        .unwrap_or_default();
    let koncowka = ostatnie_znaki(tekst, 20_000);
    let mut ostatni_ref: Option<String> = None;
    for caps in RE_SOURCE_MAP_URL.captures_iter(koncowka) {
        if let Some(grupa) = caps.get(1) {
            ostatni_ref = Some(grupa.as_str().to_owned());
        }
    }
    if let Some(r) = ostatni_ref {
        ref_url = r;
    }
    let mapa: Value;
    let gdzie: String;
    if ref_url.starts_with("data:") {
        let Some((_, dane_b64)) = ref_url.split_once(',') else {
            return Ok(Vec::new());
        };
        let Some(dane) = base64_luzno(dane_b64) else {
            return Ok(Vec::new());
        };
        match serde_json::from_slice::<Value>(&dane) {
            Ok(v) => mapa = v,
            Err(_) => return Ok(Vec::new()),
        }
        gdzie = format!("{js} (mapa wbudowana w skrypt)");
    } else if !ref_url.is_empty() || sondy {
        gdzie = if !ref_url.is_empty() {
            urljoin_py(js, &ref_url)
        } else {
            format!("{}.map", js.split('?').next().unwrap_or(js))
        };
        if netloc_z_url(&gdzie) != netloc_z_url(js) {
            return Ok(Vec::new());
        }
        let odp = pobierz_get(stan, &gdzie, &[], 30_000_000)?;
        if odp.status != 200 || !zaczyna_sie_od_klamry(&odp.cialo) {
            return Ok(Vec::new());
        }
        match serde_json::from_slice::<Value>(&odp.cialo) {
            Ok(v) => mapa = v,
            Err(_) => return Ok(Vec::new()),
        }
    } else {
        return Ok(Vec::new());
    }
    let Some(mapa_obj) = mapa.as_object() else {
        return Ok(Vec::new());
    };
    let Some(sources_val) = mapa_obj.get("sources").filter(|&v| prawdziwa(v)) else {
        return Ok(Vec::new());
    };
    let Some(sources_arr) = sources_val.as_array() else {
        return Ok(Vec::new());
    };
    let zrodla: Vec<String> = sources_arr.iter().map(tekst_pythona).collect();
    let tresci: Vec<&Value> = match mapa_obj.get("sourcesContent") {
        Some(Value::Array(a)) if !a.is_empty() => a.iter().collect(),
        _ => Vec::new(),
    };
    let wlasne: Vec<String> = zrodla
        .iter()
        .zip(tresci.iter())
        .filter_map(|(z, c)| {
            if !z.contains("node_modules") && tresc_mapy(c).is_some() {
                Some(krotko(z))
            } else {
                None
            }
        })
        .collect();
    if !tresci.iter().any(|c| tresc_mapy(c).is_some()) {
        return Ok(vec![u(
            "NISKIE",
            format!(
                "publiczna mapa źródeł bez kodu ({} plików: nazwy i struktura projektu)",
                zrodla.len()
            ),
            gdzie,
            POPRAWKA_MAP,
        )]);
    }
    let przyklad = if wlasne.is_empty() {
        ")".to_owned()
    } else {
        format!(", np. {})", wlasne.iter().take(3).cloned().collect::<Vec<_>>().join(", "))
    };
    let mut wyn = vec![u(
        "ŚREDNIE",
        format!(
            "publiczna mapa źródeł z kodem źródłowym ({} własnych plików{przyklad}",
            wlasne.len()
        ),
        gdzie.clone(),
        POPRAWKA_MAP,
    )];
    for (z, c) in zrodla.iter().zip(tresci.iter()) {
        if let Some(tresc) = tresc_mapy(c)
            && !z.contains("node_modules")
        {
            wyn.extend(sekrety_w_js(
                tresc,
                &format!("{gdzie} → {}", krotko(z)),
                "kodzie z publicznej mapy źródeł",
            ));
        }
    }
    Ok(wyn)
}

fn skrypty_strony(base: &str, html: &str) -> Vec<String> {
    let host = netloc_z_url(base);
    let mut adresy: Vec<String> = Vec::new();
    for caps in RE_SCRIPT_SRC.captures_iter(html) {
        if let Some(g) = caps.get(1) {
            adresy.push(g.as_str().to_owned());
        }
    }
    for caps in RE_MODULEPRELOAD.captures_iter(html) {
        if let Some(g) = caps.get(1) {
            adresy.push(g.as_str().to_owned());
        }
    }
    let podstawa = format!("{base}/");
    let mut widziane: HashSet<String> = HashSet::new();
    let mut wynik = Vec::new();
    for a in adresy {
        let pelny = urljoin_py(&podstawa, &a);
        if netloc_z_url(&pelny) == host && widziane.insert(pelny.clone()) {
            wynik.push(pelny);
            if wynik.len() >= 20 {
                break;
            }
        }
    }
    wynik
}

fn odpowiedz(
    stan: &mut Stan,
    base: &str,
    h: &HashMap<String, String>,
    cookies: &[String],
    body: &[u8],
) -> Vec<Value> {
    let mut wyn = Vec::new();
    if base.starts_with("http://") {
        wyn.push(u(
            "WYSOKIE",
            "strona bez HTTPS",
            base,
            "certyfikat (Let's Encrypt) i przekierowanie 301 na https",
        ));
    }
    for (nag, waga, po_co) in NAGLOWKI {
        if !h.contains_key(nag)
            && !(nag == "content-security-policy"
                && h.contains_key("content-security-policy-report-only"))
        {
            wyn.push(u(waga, format!("brak nagłówka {nag}"), base, po_co));
        }
    }
    let csp = h
        .get("content-security-policy")
        .map(String::as_str)
        .unwrap_or("");
    if !h.contains_key("x-frame-options") && !csp.contains("frame-ancestors") {
        wyn.push(u(
            "ŚREDNIE",
            "strona może być osadzona w cudzej ramce (clickjacking)",
            base,
            "CSP frame-ancestors 'none' albo X-Frame-Options: DENY",
        ));
    }
    for nag in ["server", "x-powered-by"] {
        if let Some(wartosc) = h.get(nag)
            && RE_DIGIT.is_match(wartosc)
        {
            wyn.push(u(
                "NISKIE",
                format!("{nag} ujawnia wersję: {wartosc}"),
                base,
                "ukryj wersję serwera/frameworka",
            ));
        }
    }
    for c in cookies {
        let nazwa = c.split_once('=').map_or(c.as_str(), |(n, _)| n);
        let c_mala = c.to_lowercase();
        let brak: Vec<&str> = ["Secure", "HttpOnly", "SameSite"]
            .into_iter()
            .filter(|f| {
                let mala = f.to_lowercase();
                !c_mala.contains(mala.as_str())
            })
            .collect();
        if !brak.is_empty() && RE_CIAS_NAZWA.is_match(nazwa) {
            wyn.push(u(
                "WYSOKIE",
                format!("ciasteczko sesji {nazwa} bez {}", brak.join(", ")),
                base,
                "Set-Cookie: …; Secure; HttpOnly; SameSite=Lax",
            ));
        }
    }
    let sesyjne: Vec<String> = cookies
        .iter()
        .map(|c| c.split_once('=').map_or(c.as_str(), |(n, _)| n))
        .filter(|nazwa| RE_CIAS_NAZWA.is_match(nazwa))
        .map(str::to_owned)
        .collect();
    if let Some(pierwsze) = sesyjne.first() {
        if z_cache(h) {
            wyn.push(u(
                "KRYTYCZNE",
                format!(
                    "CDN podaje z cache odpowiedź z ciasteczkiem sesji {pierwsze} (każdy dostaje cudzą sesję)"
                ),
                base,
                format!("{POPRAWKA_CACHE}; potem wyczyść cache CDN i unieważnij sesje"),
            ));
        } else if let Some(zgoda) = cache_wspolny(h) {
            wyn.push(u(
                "WYSOKIE",
                format!(
                    "odpowiedź z ciasteczkiem sesji {pierwsze} może trafić do cache CDN ({zgoda})"
                ),
                base,
                POPRAWKA_CACHE,
            ));
        } else {
            stan.sprawdzone.push(format!(
                "ciasteczko sesji {pierwsze}: odpowiedź poza wspólnym cache"
            ));
        }
    }
    let acao = h
        .get("access-control-allow-origin")
        .map(String::as_str)
        .unwrap_or("");
    if acao == OBCY_ORIGIN
        || (acao == "*"
            && h.get("access-control-allow-credentials").map(String::as_str) == Some("true"))
    {
        wyn.push(u(
            "WYSOKIE",
            format!("CORS wpuszcza dowolną domenę ({acao})"),
            base,
            "lista dozwolonych domen; bez odbijania Origin",
        ));
    }
    let do_sprawdzenia = &body[..body.len().min(3000)];
    if RE_DEBUG_BODY.is_match(do_sprawdzenia) {
        wyn.push(u(
            "WYSOKIE",
            "strona pokazuje ślad błędu / tryb debug",
            base,
            "wyłącz debug na produkcji; własne strony błędów",
        ));
    }
    wyn
}

fn zdjecia_strony(base: &str, html: &str) -> Vec<String> {
    let mut adresy: Vec<String> = Vec::new();
    for caps in RE_IMG_SRC.captures_iter(html) {
        if let Some(g) = caps.get(1) {
            adresy.push(g.as_str().to_owned());
        }
    }
    for caps in RE_IMG_SRCSET.captures_iter(html) {
        if let Some(g) = caps.get(1) {
            for kawalek in g.as_str().split(',') {
                let k = kawalek.trim();
                if !k.is_empty() {
                    if let Some(pierwsze) = k.split_whitespace().next() {
                        adresy.push(pierwsze.to_owned());
                    }
                }
            }
        }
    }
    for caps in RE_OG_IMAGE.captures_iter(html) {
        if let Some(g) = caps.get(1) {
            adresy.push(g.as_str().to_owned());
        }
    }
    let podstawa = format!("{base}/");
    let mut widziane: HashSet<String> = HashSet::new();
    let mut wynik = Vec::new();
    for a in adresy {
        if a.starts_with("data:") {
            continue;
        }
        let pelny = urljoin_py(&podstawa, &a.replace("&amp;", "&"));
        if !(pelny.starts_with("http://") || pelny.starts_with("https://")) {
            continue;
        }
        let sciezka = Url::parse(&pelny)
            .map(|u| u.path().to_lowercase())
            .unwrap_or_default();
        if sciezka.ends_with(".svg") || sciezka.ends_with(".ico") || sciezka.ends_with(".gif") {
            continue;
        }
        if widziane.insert(pelny.clone()) {
            wynik.push(pelny);
        }
    }
    wynik
}

fn gps_na_stronie(stan: &mut Stan, base: &str, html: &str) -> Result<Vec<Value>, BladSkryptu> {
    let adresy = zdjecia_strony(base, html);
    if adresy.is_empty() {
        stan.uwagi.push(
            "zdjęcia: brak <img> w HTML (obrazy z CSS albo dokładane skryptem nie są sprawdzone)".to_owned(),
        );
        return Ok(Vec::new());
    }
    if adresy.len() > MAX_ZDJEC {
        stan.uwagi.push(format!(
            "zdjęcia: sprawdzono {MAX_ZDJEC} z {} (reszta: `repo` na plikach projektu)",
            adresy.len()
        ));
    }
    let mut wyn = Vec::new();
    let mut ok = 0usize;
    for adres in adresy.iter().take(MAX_ZDJEC) {
        let odp = pobierz_get(stan, adres, &[], POCZATEK)?;
        if odp.status != 200 || odp.cialo.is_empty() {
            continue;
        }
        ok += 1;
        if let Some(gps) = gps_w_obrazie(&odp.cialo) {
            let poprawka = format!("{USUN_GPS}, podmień plik na serwerze i wyczyść cache CDN");
            wyn.push(gps_ustalenie(gps, adres.clone(), poprawka.as_str()));
        }
    }
    if ok > 0 && wyn.is_empty() {
        stan
            .sprawdzone
            .push(format!("zdjęcia bez GPS ({ok} sprawdzonych)"));
    }
    Ok(wyn)
}

fn strona(url: &str, stan: &mut Stan, sondy: bool) -> Result<Vec<Value>, BladSkryptu> {
    let base = url.trim_end_matches('/').to_owned();
    let naglowki_origin = [("Origin".to_owned(), OBCY_ORIGIN.to_owned())];
    let odp = pobierz_get(stan, &base, &naglowki_origin, 3_000_000)?;
    let html = String::from_utf8_lossy(&odp.cialo).into_owned();
    let mut wyn = sekrety_w_js(&html, &base, "JS wysyłanym do przeglądarki");
    for js in skrypty_strony(&base, &html) {
        let odp_js = pobierz_get(stan, &js, &[], 8_000_000)?;
        if odp_js.status == 200 {
            let tekst = String::from_utf8_lossy(&odp_js.cialo).into_owned();
            wyn.extend(sekrety_w_js(&tekst, &js, "JS wysyłanym do przeglądarki"));
            wyn.extend(mapa_zrodel(stan, &js, &tekst, &odp_js.naglowki, sondy)?);
        }
    }
    wyn.extend(odpowiedz(
        stan,
        &base,
        &odp.naglowki,
        &odp.ciasteczka,
        &odp.cialo,
    ));
    if !sondy {
        stan.uwagi.push(
            "sondy wycieków (/.env, /.git…), pliki .map bez odnośnika i GPS w zdjęciach strony: tylko na naszym podglądzie z --zgoda-wlasciciela (na produkcji nie sondujemy)"
                .to_owned(),
        );
        return Ok(wyn);
    }
    if odp.status == 200 {
        wyn.extend(gps_na_stronie(stan, &base, &html)?);
    }
    for (sciezka, waga) in WYCIEKI {
        let cel = format!("{base}{sciezka}");
        let odp_wyciek = pobierz_get(stan, &cel, &[], 3000)?;
        let typ = odp_wyciek
            .naglowki
            .get("content-type")
            .map(String::as_str)
            .unwrap_or("");
        if odp_wyciek.status == 200
            && !odp_wyciek.cialo.is_empty()
            && !typ.contains("text/html")
            && !zaczyna_sie_od_znaku_mniejszosci(&odp_wyciek.cialo)
        {
            wyn.push(u(
                waga,
                format!("publicznie dostępny {sciezka}"),
                cel,
                "zablokuj na serwerze (deny) i usuń z katalogu publicznego",
            ));
        }
    }
    Ok(wyn)
}

fn tylko_naglowki(url: &str, stan: &mut Stan) -> Result<Vec<Value>, BladSkryptu> {
    let base = url.trim_end_matches('/').to_owned();
    let naglowki_origin = [("Origin".to_owned(), OBCY_ORIGIN.to_owned())];
    let odp = pobierz(
        stan,
        &base,
        "HEAD",
        &naglowki_origin,
        None,
        OpcjePobrania {
            timeout: 15,
            limit: 3000,
            przekierowania: false,
        },
    )?;
    if matches!(odp.status, 301 | 302 | 303 | 307 | 308) {
        let location = odp
            .naglowki
            .get("location")
            .cloned()
            .unwrap_or_else(|| "?".to_owned());
        stan.uwagi.push(format!(
            "{base}: {} → {location}; nagłówki strony docelowej niezmierzone (jedno żądanie na domenę: podaj adres docelowy)",
            odp.status
        ));
        return Ok(Vec::new());
    }
    if matches!(odp.status, 405 | 501) {
        stan.uwagi.push(format!(
            "{base}: serwer nie przyjmuje HEAD ({}); nagłówki niezmierzone",
            odp.status
        ));
        return Ok(Vec::new());
    }
    Ok(odpowiedz(
        stan,
        &base,
        &odp.naglowki,
        &odp.ciasteczka,
        b"",
    ))
}

fn lista_str(pola: &Map<String, Value>, klucz: &str) -> Vec<String> {
    match pola.get(klucz) {
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(|x| x.as_str().map(str::to_owned))
            .collect(),
        Some(Value::String(s)) => vec![s.clone()],
        _ => Vec::new(),
    }
}

fn naglowek(linia: Option<&str>) -> Vec<(String, String)> {
    let Some(linia) = linia else {
        return Vec::new();
    };
    if linia.is_empty() {
        return Vec::new();
    }
    let (k, v) = match linia.split_once(':') {
        Some((k, v)) => (k, v),
        None => (linia, ""),
    };
    vec![(k.trim().to_owned(), v.trim().to_owned())]
}

fn odmowa(status: u16, h: &HashMap<String, String>) -> bool {
    if matches!(status, 401 | 403 | 404) {
        return true;
    }
    if matches!(status, 301 | 302 | 303 | 307 | 308) {
        let location = h.get("location").map(String::as_str).unwrap_or("");
        return RE_ODMOWA.is_match(location);
    }
    false
}

fn url_sciezki(base: &str, sciezka: &str) -> String {
    format!("{base}/{}", sciezka.trim_start_matches('/'))
}

fn kody_tekst(kody: &[u16]) -> String {
    let mut v = kody.to_vec();
    v.sort_unstable();
    v.dedup();
    format!("{v:?}")
}

fn seria(
    stan: &mut Stan,
    base: &str,
    sciezka: &str,
    metoda: &str,
    cialo: Option<&[u8]>,
    naglowki: &[(String, String)],
) -> Result<Vec<u16>, BladSkryptu> {
    let mut kody = Vec::new();
    let cel = url_sciezki(base, sciezka);
    for _ in 0..12 {
        let odp = pobierz(
            stan,
            &cel,
            metoda,
            naglowki,
            cialo,
            OpcjePobrania {
                timeout: 15,
                limit: 500,
                przekierowania: false,
            },
        )?;
        kody.push(odp.status);
        if odp.status == 429 {
            break;
        }
    }
    Ok(kody)
}

fn atak(
    cel: &str,
    pola: &Map<String, Value>,
    stan: &mut Stan,
) -> Result<Vec<Value>, BladSkryptu> {
    let base = cel.trim_end_matches('/').to_owned();
    let mut wyn: Vec<Value> = Vec::new();
    let sa = naglowek(pola.get("sesja_a").and_then(Value::as_str));
    let sb = naglowek(pola.get("sesja_b").and_then(Value::as_str));
    let chronione = lista_str(pola, "chronione");
    let zasob_a = lista_str(pola, "zasob_a");
    let limity = lista_str(pola, "limit");
    let logowanie = pola.get("logowanie").and_then(Value::as_str);
    let upload = pola.get("upload").and_then(Value::as_str);
    let wyloguj = pola.get("wyloguj").and_then(Value::as_str);

    let nazwa404 = format!("jarvo-nie-istnieje-{}", losowy_hex(4)?);
    let odp404 = pobierz(
        stan,
        &url_sciezki(&base, &nazwa404),
        "GET",
        &[],
        None,
        OpcjePobrania {
            timeout: 15,
            limit: 20000,
            przekierowania: false,
        },
    )?;
    let wzor404 = odp404.cialo;

    for sciezka in &chronione {
        let odp = pobierz(
            stan,
            &url_sciezki(&base, sciezka),
            "GET",
            &[],
            None,
            OpcjePobrania {
                timeout: 15,
                limit: 20000,
                przekierowania: false,
            },
        )?;
        let s = odp.status;
        if odmowa(s, &odp.naglowki) {
            stan
                .sprawdzone
                .push(format!("{sciezka} bez sesji: {s} (odmowa)"));
        } else if s == 200 && odp.cialo == wzor404 {
            stan.uwagi.push(format!(
                "{sciezka} bez sesji: 200 jak dla nieistniejącej strony (SPA); sprawdź trasę API, nie widok"
            ));
        } else if s < 300 {
            wyn.push(u(
                "WYSOKIE",
                format!("{sciezka} odpowiada bez logowania ({s})"),
                url_sciezki(&base, sciezka),
                "sprawdzenie sesji i roli w handlerze/middleware serwera, nie tylko ukrycie w UI",
            ));
        } else {
            stan
                .uwagi
                .push(format!("{sciezka} bez sesji: {s}, nie oceniono"));
        }
    }

    for sciezka in &zasob_a {
        let odp_a = pobierz(
            stan,
            &url_sciezki(&base, sciezka),
            "GET",
            &sa,
            None,
            OpcjePobrania {
                timeout: 15,
                limit: 200000,
                przekierowania: false,
            },
        )?;
        let s_a = odp_a.status;
        if s_a != 200 {
            stan.uwagi.push(format!(
                "{sciezka}: konto A dostało {s_a}, a powinno widzieć własny zasób; próba IDOR pominięta"
            ));
            continue;
        }
        if let Some(zgoda) = cache_wspolny(&odp_a.naglowki) {
            wyn.push(u(
                "WYSOKIE",
                format!(
                    "odpowiedź dla zalogowanego może trafić do cache CDN i do innej osoby ({zgoda})"
                ),
                url_sciezki(&base, sciezka),
                POPRAWKA_CACHE,
            ));
        } else if !odp_a.naglowki.contains_key("cache-control") {
            wyn.push(u(
                "NISKIE",
                format!("odpowiedź dla zalogowanego bez Cache-Control ({sciezka})"),
                url_sciezki(&base, sciezka),
                "jawnie Cache-Control: private, no-store (domyślne zachowanie CDN zależy od dostawcy)",
            ));
        } else {
            let cc = odp_a
                .naglowki
                .get("cache-control")
                .map(String::as_str)
                .unwrap_or("");
            stan.sprawdzone.push(format!(
                "{sciezka} sesją konta A: {cc} (poza wspólnym cache)"
            ));
        }
        let odp_b = pobierz(
            stan,
            &url_sciezki(&base, sciezka),
            "GET",
            &sb,
            None,
            OpcjePobrania {
                timeout: 15,
                limit: 200000,
                przekierowania: false,
            },
        )?;
        let s_b = odp_b.status;
        if s_b == 200 && odp_b.cialo == odp_a.cialo {
            wyn.push(u(
                "WYSOKIE",
                format!("konto B czyta zasób konta A ({sciezka})"),
                url_sciezki(&base, sciezka),
                "zapytanie z właścicielem z sesji: where id = $1 and user_id = $2; RLS w bazie",
            ));
        } else if odmowa(s_b, &odp_b.naglowki) || s_b == 200 {
            let dokladka = if s_b == 200 {
                " (inna treść niż u A)"
            } else {
                " (odmowa)"
            };
            stan
                .sprawdzone
                .push(format!("{sciezka} sesją konta B: {s_b}{dokladka}"));
        }
        let odp0 = pobierz(
            stan,
            &url_sciezki(&base, sciezka),
            "GET",
            &[],
            None,
            OpcjePobrania {
                timeout: 15,
                limit: 2000,
                przekierowania: false,
            },
        )?;
        if odp0.status < 300 && !odmowa(odp0.status, &odp0.naglowki) {
            wyn.push(u(
                "WYSOKIE",
                format!("zasób konta A dostępny bez logowania ({sciezka})"),
                url_sciezki(&base, sciezka),
                "sprawdzenie sesji na serwerze",
            ));
        }
    }

    if let Some(sciezka) = logowanie {
        let email = format!("jarvo-test-{}@example.invalid", losowy_hex(3)?);
        let haslo = losowy_token_urlsafe(12)?;
        let cialo = format!("{{\"email\": \"{email}\", \"password\": \"{haslo}\"}}").into_bytes();
        let naglowki = [("Content-Type".to_owned(), "application/json".to_owned())];
        let kody = seria(stan, &base, sciezka, "POST", Some(&cialo), &naglowki)?;
        if kody.iter().all(|&k| k == 404 || k == 405) {
            stan.uwagi.push(format!(
                "{sciezka}: trasa nie istnieje albo nie przyjmuje POST ({}), nie oceniono",
                kody[0]
            ));
        } else if kody.contains(&429) {
            stan.sprawdzone.push(format!(
                "{sciezka}: limit prób działa (429 po {} próbach)",
                kody.len()
            ));
        } else {
            wyn.push(u(
                "WYSOKIE",
                format!(
                    "logowanie bez limitu prób: 12 prób, kody {}",
                    kody_tekst(&kody)
                ),
                url_sciezki(&base, sciezka),
                "limit na IP i konto (np. 5/min) z 429 i Retry-After; blokada po serii błędów",
            ));
        }
    }

    for sciezka in &limity {
        let kody = seria(stan, &base, sciezka, "GET", None, &sa)?;
        if kody.iter().all(|&k| k == 404 || k == 405) {
            stan
                .uwagi
                .push(format!("{sciezka}: trasa nie istnieje ({}), nie oceniono", kody[0]));
        } else if kody.contains(&429) {
            stan
                .sprawdzone
                .push(format!("{sciezka}: limit żądań działa (429 po {})", kody.len()));
        } else {
            wyn.push(u(
                "ŚREDNIE",
                format!(
                    "{sciezka} bez limitu żądań: 12 żądań, kody {}",
                    kody_tekst(&kody)
                ),
                url_sciezki(&base, sciezka),
                "limit na użytkownika i IP; przy endpointach AI także limit długości wejścia i max_tokens",
            ));
        }
    }

    if let Some(up) = upload {
        let (sciezka, pole) = match up.split_once(':') {
            Some((s, p)) if !p.is_empty() => (s, p),
            Some((s, _)) => (s, "file"),
            None => (up, "file"),
        };
        let granica = format!("jarvo{}", losowy_hex(8)?);
        let tresc = b"<html><body><script>alert(document.domain)</script></body></html>";
        let mut cialo: Vec<u8> = Vec::new();
        cialo.extend_from_slice(
            format!(
                "--{granica}\r\nContent-Disposition: form-data; name=\"{pole}\"; filename=\"obrazek.jpg\"\r\nContent-Type: image/jpeg\r\n\r\n"
            )
            .as_bytes(),
        );
        cialo.extend_from_slice(tresc);
        cialo.extend_from_slice(format!("\r\n--{granica}--\r\n").as_bytes());
        let mut naglowki = sa.clone();
        naglowki.push((
            "Content-Type".to_owned(),
            format!("multipart/form-data; boundary={granica}"),
        ));
        let odp = pobierz(
            stan,
            &url_sciezki(&base, sciezka),
            "POST",
            &naglowki,
            Some(&cialo),
            OpcjePobrania {
                timeout: 15,
                limit: 20000,
                przekierowania: false,
            },
        )?;
        let s = odp.status;
        if (400..500).contains(&s) {
            stan
                .sprawdzone
                .push(format!("{sciezka}: HTML jako obrazek odrzucony ({s})"));
        } else if (200..300).contains(&s) {
            let gdzie = RE_JPG_W_BYTACH
                .find(&odp.cialo)
                .map(|m| String::from_utf8_lossy(m.as_bytes()).into_owned());
            let mut waga = "WYSOKIE";
            let mut co = "upload przyjął plik HTML udający obrazek";
            if let Some(gdzie) = gdzie {
                let odp2 = pobierz(
                    stan,
                    &url_sciezki(&base, &gdzie),
                    "GET",
                    &[],
                    None,
                    OpcjePobrania {
                        timeout: 15,
                        limit: 500,
                        przekierowania: true,
                    },
                )?;
                let ct = odp2
                    .naglowki
                    .get("content-type")
                    .map(String::as_str)
                    .unwrap_or("");
                if odp2.status == 200 && ct.contains("html") {
                    waga = "KRYTYCZNE";
                    co = "upload przyjął HTML i serwuje go jako stronę (XSS z pliku)";
                }
            }
            wyn.push(u(
                waga,
                co,
                url_sciezki(&base, sciezka),
                "typ po zawartości (magic bytes), lista typów, losowa nazwa, osobna domena/bucket z Content-Disposition: attachment i nosniff",
            ));
        } else {
            stan
                .uwagi
                .push(format!("{sciezka}: upload odpowiedział {s}, nie oceniono"));
        }
    }

    if let Some(sciezka) = wyloguj {
        if zasob_a.is_empty() || sa.is_empty() {
            stan.uwagi.push(
                "--wyloguj wymaga --sesja-a i --zasob-a; pominięte".to_owned(),
            );
        } else {
            pobierz(
                stan,
                &url_sciezki(&base, sciezka),
                "POST",
                &sa,
                Some(b""),
                OpcjePobrania {
                    timeout: 15,
                    limit: 500,
                    przekierowania: false,
                },
            )?;
            let odp = pobierz(
                stan,
                &url_sciezki(&base, &zasob_a[0]),
                "GET",
                &sa,
                None,
                OpcjePobrania {
                    timeout: 15,
                    limit: 500,
                    przekierowania: false,
                },
            )?;
            if odmowa(odp.status, &odp.naglowki) {
                stan
                    .sprawdzone
                    .push(format!("po wylogowaniu stara sesja nie działa ({})", odp.status));
            } else if odp.status == 200 {
                wyn.push(u(
                    "ŚREDNIE",
                    "stara sesja działa po wylogowaniu",
                    url_sciezki(&base, sciezka),
                    "unieważnienie sesji na serwerze (lista odwołanych albo krótki JWT + odświeżanie z rotacją)",
                ));
            }
        }
    }
    Ok(wyn)
}

fn ip_prywatny(ip: std::net::IpAddr) -> bool {
    use std::net::IpAddr;
    match ip {
        IpAddr::V4(v) => {
            let o = v.octets();
            o[0] == 0
                || o[0] == 10
                || o[0] == 127
                || (o[0] == 169 && o[1] == 254)
                || (o[0] == 172 && (16..=31).contains(&o[1]))
                || (o[0] == 192 && o[1] == 0 && o[2] == 0 && o[3] < 8)
                || (o[0] == 192 && o[1] == 0 && o[2] == 0 && matches!(o[3], 170 | 171))
                || (o[0] == 192 && o[1] == 0 && o[2] == 2)
                || (o[0] == 192 && o[1] == 168)
                || (o[0] == 198 && matches!(o[1], 18 | 19))
                || (o[0] == 198 && o[1] == 51 && o[2] == 100)
                || (o[0] == 203 && o[1] == 0 && o[2] == 113)
                || o[0] >= 240
        }
        IpAddr::V6(v) => {
            let s = v.segments();
            let loopback = s[..7].iter().all(|&x| x == 0) && s[7] == 1;
            let unspecified = s.iter().all(|&x| x == 0);
            let unique_local = (s[0] & 0xfe00) == 0xfc00;
            let link_local = (s[0] & 0xffc0) == 0xfe80;
            let dokumentacja = s[0] == 0x2001 && s[1] == 0x0db8;
            let v4_map = s[..5].iter().all(|&x| x == 0) && s[5] == 0xffff;
            if v4_map {
                let v4 = std::net::Ipv4Addr::new(
                    (s[6] >> 8) as u8,
                    (s[6] & 0xff) as u8,
                    (s[7] >> 8) as u8,
                    (s[7] & 0xff) as u8,
                );
                return ip_prywatny(IpAddr::V4(v4));
            }
            loopback || unspecified || unique_local || link_local || dokumentacja
        }
    }
}

fn lokalny(url: &str) -> bool {
    let host = host_z_url(url);
    if host == "localhost"
        || host.ends_with(".localhost")
        || host.ends_with(".local")
        || host.ends_with(".test")
        || host.ends_with(".internal")
    {
        return true;
    }
    match host.parse::<std::net::IpAddr>() {
        Ok(ip) => ip_prywatny(ip),
        Err(_) => false,
    }
}

// ------------------------------------------------------------------------------------------ CLI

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

fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn akcja_opcji(flagi: &[&str], dest: &str, typ: &str, nargs: Option<&str>, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": null
    })
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "security_check.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [
                    {
                        "flagi": [],
                        "dest": "tryb",
                        "nargs": null,
                        "metavar": null,
                        "wybory": ["repo", "naglowki", "url", "atak"],
                        "wymagane": true,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    },
                    {
                        "flagi": [],
                        "dest": "cel",
                        "nargs": null,
                        "metavar": null,
                        "wybory": null,
                        "wymagane": true,
                        "pomoc": null,
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "str",
                        "domyslna": null
                    }
                ]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_flaga(&["--json"], "json", None),
                    akcja_flaga(
                        &["--offline"],
                        "offline",
                        Some("repo: bez pytania rejestrów npm/PyPI o zależności")
                    ),
                    akcja_flaga(
                        &["--zgoda-wlasciciela"],
                        "zgoda_wlasciciela",
                        Some("atak na adres spoza podglądu: właściciel się zgodził; url: pełny skan naszego podglądu (sondy wycieków, pliki .map, zdjęcia), poza podglądem odmowa")
                    ),
                    akcja_opcji(
                        &["--odstep"],
                        "odstep",
                        "float",
                        None,
                        Some("url/naglowki: sekundy między żądaniami do jednego hosta (domyślnie 1, na podglądzie 0; poza podglądem najmniej 1)")
                    ),
                    akcja_opcji(&["--chronione"], "chronione", "str", Some("+"), None),
                    akcja_opcji(&["--sesja-a"], "sesja_a", "str", None, None),
                    akcja_opcji(&["--sesja-b"], "sesja_b", "str", None, None),
                    akcja_opcji(&["--zasob-a"], "zasob_a", "str", Some("+"), None),
                    akcja_opcji(&["--logowanie"], "logowanie", "str", None, None),
                    akcja_opcji(&["--limit"], "limit", "str", Some("+"), None),
                    akcja_opcji(&["--upload"], "upload", "str", None, None),
                    akcja_opcji(&["--wyloguj"], "wyloguj", "str", None, None)
                ]
            }
        ]
    })
}

fn waga_indeks(x: &Value) -> usize {
    let waga = x.get("waga").and_then(Value::as_str).unwrap_or("");
    WAGI.iter().position(|w| *w == waga).unwrap_or(WAGI.len())
}

fn uruchom_wewnetrznie(argv: &[String]) -> Result<i32, BladSkryptu> {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => {
            return Err(BladSkryptu::wyjatek(
                &nazwa_wyjatku_rdzenia(&blad),
                blad.to_string(),
            ));
        }
    };
    let tryb = pola
        .get("tryb")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let cel = pola
        .get("cel")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_owned();
    let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
    let offline = pola.get("offline").and_then(Value::as_bool).unwrap_or(false);
    let zgoda = pola
        .get("zgoda_wlasciciela")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let odstep_arg = pola.get("odstep").and_then(Value::as_f64);

    if tryb == "repo" {
        let root = system::pathlib(OsStr::new(&cel));
        if !root.is_dir() {
            wypisz_stderr("✗ brak katalogu\n");
            return Ok(2);
        }
    }
    if tryb == "atak" && !(lokalny(&cel) || zgoda) {
        wypisz_stderr(
            "✗ atak tylko na naszym podglądzie (localhost, adres prywatny) albo z --zgoda-wlasciciela po zgodzie właściciela aplikacji\n",
        );
        return Ok(2);
    }
    if tryb == "url" && zgoda && !lokalny(&cel) {
        wypisz_stderr(
            "✗ sondy wycieków, pliki .map i zdjęcia tylko na naszym podglądzie (localhost, adres prywatny); na produkcji `naglowki` (jedno żądanie) albo `url` bez --zgoda-wlasciciela\n",
        );
        return Ok(2);
    }
    let mut stan = Stan::nowy();
    if tryb == "url" || tryb == "naglowki" {
        stan.limit = Some(if tryb == "naglowki" {
            1
        } else if zgoda {
            LIMIT_PODGLAD
        } else {
            LIMIT_ZADAN
        });
        let mut odstep = odstep_arg.unwrap_or(0.0);
        if !lokalny(&cel) {
            odstep = max_py(odstep, 1.0);
        }
        stan.odstep = odstep;
    }

    let mut wyn: Vec<Value> = if tryb == "repo" {
        let root = system::pathlib(OsStr::new(&cel));
        let mut wszystkie = repo(&root)?;
        wszystkie.extend(rls_w_sql(&root));
        wszystkie.extend(gps_w_repo(&root));
        if !offline {
            wszystkie.extend(zaleznosci(&root, None, &mut stan));
        }
        wszystkie
    } else if tryb == "naglowki" {
        tylko_naglowki(&cel, &mut stan)?
    } else if tryb == "atak" {
        atak(&cel, &pola, &mut stan)?
    } else {
        strona(&cel, &mut stan, zgoda)?
    };

    wyn.sort_by_key(waga_indeks);
    let mut licz = Map::new();
    for waga in WAGI {
        let ile = wyn
            .iter()
            .filter(|x| x.get("waga").and_then(Value::as_str) == Some(waga))
            .count();
        licz.insert(waga.to_owned(), Value::Number((ile as u64).into()));
    }
    if json_flag {
        let mut obiekt = Map::new();
        obiekt.insert("cel".to_owned(), Value::String(cel.clone()));
        obiekt.insert("tryb".to_owned(), Value::String(tryb.clone()));
        obiekt.insert("podsumowanie".to_owned(), Value::Object(licz.clone()));
        obiekt.insert("ustalenia".to_owned(), Value::Array(wyn));
        obiekt.insert(
            "sprawdzone".to_owned(),
            Value::Array(
                stan
                    .sprawdzone
                    .iter()
                    .map(|s| Value::String(s.clone()))
                    .collect(),
            ),
        );
        obiekt.insert(
            "nie_ocenione".to_owned(),
            Value::Array(stan.uwagi.iter().map(|s| Value::String(s.clone())).collect()),
        );
        wypisz_stdout(&format!(
            "{}\n",
            dumps(&Value::Object(obiekt), false, false, Some(2))
        ));
    } else {
        let podsumowanie: Vec<String> = WAGI
            .iter()
            .map(|waga| {
                let ile = licz
                    .get(*waga)
                    .and_then(Value::as_u64)
                    .unwrap_or(0);
                format!("{waga} {ile}")
            })
            .collect();
        let mut tekst = format!("{cel}: {}\n", podsumowanie.join(", "));
        for x in &wyn {
            let waga = x.get("waga").and_then(Value::as_str).unwrap_or("");
            let co = x.get("co").and_then(Value::as_str).unwrap_or("");
            let gdzie = x.get("gdzie").and_then(Value::as_str).unwrap_or("");
            let poprawka = x.get("poprawka").and_then(Value::as_str).unwrap_or("");
            tekst.push_str(&format!(
                "  [{waga}] {co} · {gdzie}\n      → {poprawka}\n"
            ));
        }
        for s in &stan.sprawdzone {
            tekst.push_str(&format!("  ✓ {s}\n"));
        }
        for s in &stan.uwagi {
            tekst.push_str(&format!("  ? {s}\n"));
        }
        wypisz_stdout(&tekst);
    }
    let krytyczne = licz
        .get("KRYTYCZNE")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    let wysokie = licz
        .get("WYSOKIE")
        .and_then(Value::as_u64)
        .unwrap_or(0);
    Ok(if krytyczne > 0 || wysokie > 0 { 1 } else { 0 })
}

/// Uruchamia `security_check.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match uruchom_wewnetrznie(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
