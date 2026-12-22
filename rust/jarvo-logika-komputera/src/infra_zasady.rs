//! Twarde zasady Komputera Jarva (etap K2, docs/KOMPUTER.md §6).
//!
//! Czyste funkcje bez wejścia i wyjścia: wejscie.py woła `ocen` przy każdym wywołaniu narzędzia sterownika ekranu,
//! zanim sterownik je dostanie, i `ukryj_sekrety` na każdej odpowiedzi, zanim zobaczy ją agent.
//!
//! Decyzje:
//! - `tak`: przepuść (także logowanie, rejestracja, zgoda OAuth, hasło, kod 2FA i SMS, CAPTCHA, wysyłka, publikacja
//!   i usunięcie konta),
//! - `odmowa`: zakazane zawsze (narzędzie wyłączone, sekret w tekście, zła aplikacja),
//! - `czlowiek`: płatność bez zgody właściciela w karcie (Zgody, ctx.zgody, komputer/zgoda_karty.py): płatność,
//!   zakup, subskrypcja, karta i BLIK (`platnosc`); ze zgodą przechodzi,
//! - `wstrzymane`: Komputer zatrzymany (właściciel: jarvo komputer pauza; Jarvo: czeka na właściciela);
//!   patrzeć wolno, działać nie, wznawia tylko właściciel.
//!
//! Moduł nie ma operacji plikowych ani czekania: wszystkie decyzje są obliczane w pamięci na wartościach JSON
//! (słownikach z wejscia.py), a kontekst ekranu i zgody dostarcza wołający przez cechę `Kontekst`.

use std::collections::{BTreeSet, HashSet};
use std::sync::LazyLock;

use fancy_regex::{Regex as FancyRegex, RegexBuilder as FancyRegexBuilder};
use regex::Regex;
use serde_json::{Map, Number, Value};
use unicode_normalization::UnicodeNormalization;

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{float_json, parsuj, prawdziwa, tekst_pythona, wartosc_cyfry};
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::{wzor_py, wzor_py_granice};

pub const TAK: &str = "tak";
pub const ODMOWA: &str = "odmowa";
pub const CZLOWIEK: &str = "czlowiek";
pub const WSTRZYMANE: &str = "wstrzymane";

/// Narzędzia sterownika (cua-driver 0.21.0, tools/list) w trzech grupach. Czego tu nie ma, tego agent nie dostanie.
pub const ODCZYT: &[&str] = &[
    "list_apps",
    "list_windows",
    "get_window_state",
    "verify_state",
    "get_screen_size",
    "get_desktop_state",
    "get_cursor_position",
    "get_agent_cursor_state",
    "check_permissions",
    "health_report",
    "get_config",
    "get_accessibility_tree",
    "zoom",
    "get_session",
    "list_sessions",
    "get_session_state",
    "wait_for",
];

pub const SESJA: &[&str] = &[
    "start_session",
    "end_session",
    "escalate_session",
    "set_agent_cursor_enabled",
    "set_agent_cursor_motion",
    "set_agent_cursor_theme",
    "set_config",
    "bring_to_front",
    "set_window_frame",
    "move_cursor",
];

pub const DZIALANIA: &[&str] = &[
    "click",
    "double_click",
    "right_click",
    "drag",
    "scroll",
    "type_text",
    "press_key",
    "hotkey",
    "set_value",
    "launch_app",
    "kill_app",
    "invoke_menu",
    "navigate",
];

/// Zmieniają tylko stan sesji sterownika, nie ekran: wolno je też przy pauzie.
pub const SESJA_BEZ_EKRANU: &[&str] = &[
    "start_session",
    "end_session",
    "escalate_session",
    "set_config",
    "set_agent_cursor_enabled",
    "set_agent_cursor_motion",
    "set_agent_cursor_theme",
];

/// Czytają to, co jest na ekranie: drzewo, zrzut, karty z adresami, tekst strony.
pub const ODCZYT_EKRANU: &[&str] = &[
    "list_windows",
    "get_window_state",
    "verify_state",
    "get_desktop_state",
    "get_accessibility_tree",
    "zoom",
    "wait_for",
];

/// Odmowy, po których agent czeka i próbuje znowu (nie szuka innej drogi).
pub const CZEKAJ: &[&str] = &["zajete", "limit"];
/// Odmowy, po których agent najpierw patrzy na stronę od nowa (next_step fresh_state).
pub const OD_NOWA: &[&str] = &["ekran_zmieniony", "cudze_okno"];
pub const KLUCZE_KONFIGURACJI: &[&str] = &["capture_scope", "capture_mode", "max_image_dimension"];

pub const PROGRAM_PRZEGLADARKI: &str = "/usr/lib/chromium/chromium";

pub const ROLE_DZIALANIA: &[&str] = &[
    "push button",
    "button",
    "link",
    "menu item",
    "check menu item",
    "radio menu item",
    "toggle button",
    "image map",
    "page tab",
    "check box",
    "radio button",
];
pub const ROLE_HASLA: &[&str] = &["password text"];

pub const KATEGORIE: &[&str] = &["platnosc"];
pub const OPIS_KATEGORII: &[(&str, &str)] = &[("platnosc", "płatność, zakup, subskrypcja, darowizna, karta")];

pub const ZNACZNIK: &str = "[ukryte przez Komputer Jarva]";

pub const KLAWISZE_ENTER: &[&str] = &["return", "enter", "kp_enter", "iso_enter", "\n", "\r"];
pub const SKROTY_ZAKAZANE: &[&[&str]] = &[
    &["ctrl", "shift", "i"],
    &["ctrl", "shift", "j"],
    &["ctrl", "shift", "c"],
    &["f12"],
    &["ctrl", "shift", "delete"],
    &["ctrl", "shift", "o"],
    &["alt", "f2"],
];
pub const MODYFIKATORY: &[(&str, &str)] = &[
    ("control", "ctrl"),
    ("ctl", "ctrl"),
    ("ctrl", "ctrl"),
    ("shift", "shift"),
    ("alt", "alt"),
    ("option", "alt"),
    ("meta", "super"),
    ("cmd", "super"),
    ("command", "super"),
    ("super", "super"),
    ("win", "super"),
    ("control_l", "ctrl"),
    ("control_r", "ctrl"),
    ("shift_l", "shift"),
    ("shift_r", "shift"),
    ("alt_l", "alt"),
    ("alt_r", "alt"),
    ("super_l", "super"),
    ("super_r", "super"),
    ("meta_l", "super"),
    ("meta_r", "super"),
];
pub const MODY: &[&str] = &["ctrl", "shift", "alt", "super"];
pub const ALT_DOZWOLONE: &[&str] = &[
    "left",
    "right",
    "up",
    "down",
    "home",
    "end",
    "page_up",
    "page_down",
    "pageup",
    "pagedown",
    "prior",
    "next",
    "tab",
    "escape",
    "esc",
    "backspace",
    "delete",
    "insert",
    "f1",
    "f2",
    "f3",
    "f4",
    "f5",
    "f6",
    "f7",
    "f8",
    "f9",
    "f10",
    "f11",
];

pub const WZOR_PRZEGLADARKI: &str = r"^(chromium|chromium[- ]browser|chromium web browser|chromium\.desktop)$";
pub const WZOR_WRAZLIWE_CALE: &str = r"^\s*(?:allow|allow access|zezw[oó]l|zezw[oó]l na dost[eę]p|grant access)\s*$";
pub const WZOR_KARTA: &str = r"(?<![\d-])(?:\d[ -]?){12,18}\d(?![\d-])";
pub const WZOR_ADRES_ZAKAZANY: &str = r"\b(?:javascript|vbscript|data|file|chrome|devtools|view-source)\s*:";

const PLATNOSC: &[&str] = &[
    r"kup(?:uj[eę])?",
    r"zam[oó]w(?:ienie)?",
    r"zamawiam",
    r"z[lł][oó][zż] zam[oó]wienie",
    r"zap[lł]a[cć]",
    r"p[lł]ac[eę]",
    r"zap[lł]ac[eę]",
    r"op[lł]a[cć]",
    r"przejd[zź] do (?:p[lł]atno[sś]ci|kasy)",
    r"p[lł]atno[sś][cć]",
    r"potwierd[zź] (?:zakup|p[lł]atno[sś][cć]|zam[oó]wienie|przelew)",
    r"blik",
    r"przelew",
    r"przelej",
    r"wp[lł]a[cć]",
    r"do[lł]aduj",
    r"subskrybuj",
    r"wykup",
    r"wesprzyj",
    r"darowizn[aęy]",
    r"dodaj kart[eęy]",
    r"buy",
    r"purchase",
    r"pay",
    r"check ?out",
    r"place (?:your )?order",
    r"(?:complete|confirm|submit) (?:order|payment|purchase)",
    r"subscribe",
    r"donate",
    r"add (?:a )?(?:payment|card)",
    r"proceed to (?:checkout|payment)",
    r"top ?up",
];

const USUNIECIE_KONTA: &[&str] = &[
    r"usu[nń] konto",
    r"delete (?:my )?account",
    r"zamknij konto",
    r"close (?:my )?account",
];
const PUBLIKACJA: &[&str] = &[
    r"opublikuj",
    r"publikuj",
    r"publish",
    r"post",
    r"tweet",
    r"udost[eę]pnij",
    r"share",
];
const WYSYLKA: &[&str] = &[r"wy[sś]lij", r"prze[sś]lij", r"send", r"submit"];
const LOGOWANIE: &[&str] = &[
    r"zaloguj(?: si[eę])?",
    r"logowanie",
    r"zarejestruj(?: si[eę])?",
    r"za[lł][oó][zż] konto",
    r"utw[oó]rz konto",
    r"log ?in",
    r"sign ?in",
    r"sign ?up",
    r"register",
    r"create (?:an )?account",
    r"continue with (?:google|apple|facebook|microsoft)",
    r"kontynuuj (?:z|przez) (?:google|apple|facebook|microsoft)",
    r"autoryzuj",
    r"authori[sz]e",
];

const POLE_PLATNOSCI_WZORY: &[&str] = &[
    r"karta",
    r"karty",
    r"card",
    r"cc-?(?:number|num|csc|exp|name)",
    r"cardnumber",
    r"cvv2?",
    r"cvc",
    r"csc",
    r"blik",
    r"security code",
    r"expiry",
    r"expiration",
    r"data wa[zż]no[sś]ci",
    r"numer karty",
    r"kod (?:bezpiecze[nń]stwa|cvv|cvc|blik)",
];

/// Wzorce sekretów w kolejności z oryginału (SEKRETY = re.compile("|".join(WZORY_SEKRETOW))).
pub const WZORY_SEKRETOW: &[&str] = &[
    r"-----BEGIN [A-Z ]*PRIVATE KEY-----[\s\S]*?(?:-----END [A-Z ]*PRIVATE KEY-----|$)",
    r"sk-(?:ant-|proj-|or-v1-)[A-Za-z0-9_-]{20,}",
    r"\bsk-[A-Za-z0-9_-]{20,}",
    r"gh[pousr]_[A-Za-z0-9]{30,}",
    r"github_pat_[A-Za-z0-9_]{30,}",
    r"glpat-[A-Za-z0-9_-]{20,}",
    r"\bAKIA[0-9A-Z]{16}\b",
    r"\bASIA[0-9A-Z]{16}\b",
    r"\bxox[abprs]-[A-Za-z0-9-]{10,}",
    r"\bAIza[0-9A-Za-z_-]{35}\b",
    r"\bhf_[A-Za-z0-9]{30,}",
    r"\bnpm_[A-Za-z0-9]{36}\b",
    r"\b(?:rk|sk|pk)_live_[A-Za-z0-9]{20,}",
    r"\beyJ[A-Za-z0-9_-]{10,}\.eyJ[A-Za-z0-9_-]{10,}\.[A-Za-z0-9_-]{10,}",
    r"\b\d{6,12}:AA[A-Za-z0-9_-]{30,}",
];

pub const GDZIE_WLASCICIEL: &str = "Okno Komputera Jarva (przeglądarka) jest na pulpicie serwera: właściciel łączy \
    się przez VNC do pulpitu serwera (Tailscale), robi ten krok sam w tym oknie i oddaje ekran";

pub const INSTRUKCJE: &str = "\n\nKomputer Jarva (twarde zasady, sprawdzane przy każdym wywołaniu): logujesz się, \
    zakładasz konta, klikasz „Continue with Google/GitHub” i zgody OAuth, wpisujesz hasła i kody (2FA, SMS, \
    weryfikacja), próbujesz CAPTCHA, wysyłasz wiadomości i formularze, publikujesz i usuwasz konto sam. Tylko \
    płatność, zakup, subskrypcja, karta i BLIK (platnosc) idą po zgodzie, którą właściciel klika w panelu pod \
    prośbą ze znacznikiem [[zgoda-platnosc: <kwota z walutą> | <domena sklepu>]]. Bez zgody wywołanie wraca z \
    code=wymaga_czlowieka (decision=czlowiek, consent_category): powiedz, czego brakuje; właściciel robi krok przez \
    VNC do pulpitu serwera (Tailscale) albo klika zgodę. Sekretów (kluczy API, tokenów) nie wpisujesz, a w drzewie i \
    tekście są ukryte. Narzędzia page, browser_*, clipboard_*, mouse_button_*, nagrywanie i aktualizacje są \
    wyłączone; uruchamiasz tylko Chromium z adresami http i https. Tab naciskasz osobno (nie w type_text), nową \
    linię w polu wieloliniowym robisz Shift+Enter, skrótów Alt+litera (accesskey) nie ma. Klikasz elementem; klik w \
    punkt tylko z delivery_mode foreground w aktywnym oknie, gdy to okno, a nie okienko podręczne, leży w tym punkcie \
    na wierzchu.\nJarvo Computer hard rules: sign-in, sign-up, OAuth, passwords, one-time codes, sending, publishing \
    and account deletion are allowed; only payments and purchases need the owner's consent line in the kanban card \
    (decision=czlowiek without it).";

const RESZTA_BEZ_ZGODY: &str = "tylko po zgodzie, którą właściciel klika w panelu; przed prośbą sprawdź konto, \
    zaloguj się osobno, jeśli trzeba, i wróć do oferty. Poproś go w rozmowie wiadomością z kwotą, sklepem i \
    znacznikiem [[zgoda-platnosc: <kwota z walutą> | <domena sklepu>]] i zapłać po jego kliknięciu";

static SEKRETY_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = WZORY_SEKRETOW
        .iter()
        .map(|w| {
            if w.contains(r"[\s\S]") {
                (*w).to_owned()
            } else {
                wzor_py_granice(w)
            }
        })
        .collect::<Vec<_>>()
        .join("|")
        .replacen("|$)", r"|(?:\n?\z))", 1);
    FancyRegex::new(&wzor).expect("wzorzec sekretów")
});

static KARTA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:^|[^\d-])(?P<w>(?:\d[ -]?){12,18}\d)(?:[^\d-]|\z)").expect("wzorzec karty"));

static PRZEGLADARKA_RE: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = format!("(?i){}", WZOR_PRZEGLADARKI.replacen('$', r"(?:\n?\z)", 1));
    Regex::new(&wzor).expect("wzorzec przeglądarki")
});

static WRAZLIWE_CALE_RE: LazyLock<Regex> = LazyLock::new(|| {
    let wzor = format!("(?i){}", wzor_py(WZOR_WRAZLIWE_CALE).replacen('$', r"(?:\n?\z)", 1));
    Regex::new(&wzor).expect("wzorzec zgód")
});

static ADRES_ZAKAZANY_RE: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegexBuilder::new(&wzor_py_granice(WZOR_ADRES_ZAKAZANY))
        .case_insensitive(true)
        .build()
        .expect("wzorzec adresu")
});

static PLATNOSC_RE: LazyLock<Regex> = LazyLock::new(|| regex_wzorcow(PLATNOSC));
static POLE_PLATNOSCI_RE: LazyLock<Regex> = LazyLock::new(|| regex_wzorcow(POLE_PLATNOSCI_WZORY));
static WRAZLIWE_RE: LazyLock<Regex> = LazyLock::new(|| {
    let mut wzory = Vec::new();
    wzory.extend_from_slice(PLATNOSC);
    wzory.extend_from_slice(LOGOWANIE);
    wzory.extend_from_slice(WYSYLKA);
    wzory.extend_from_slice(PUBLIKACJA);
    wzory.extend_from_slice(USUNIECIE_KONTA);
    regex_wzorcow(&wzory)
});

static BIALE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"[\x{FFFC}\s]+")).expect("wzorzec białych"));

/// Pythonowe `re.search` dla `_wzorce`: granice słów bez lookbehind/lookahead (regex crate ich nie zna).
fn regex_wzorcow(alternatywy: &[&str]) -> Regex {
    let wzor = wzor_py(&format!(r"(?i)(?:^|[^\w])(?:{})(?:[^\w]|\z)", alternatywy.join("|")));
    Regex::new(&wzor).expect("wzorzec granic słów")
}

/// Wzór `_wzorce(*w)` z Pythona (jawny napis dla re.compile w wiązaniu).
fn wzor_wzorcow(alternatywy: &[&str]) -> String {
    format!(r"(?<!\w)(?:{})(?!\w)", alternatywy.join("|"))
}

pub fn wzor_sekretow() -> String {
    WZORY_SEKRETOW.join("|")
}

pub fn wzor_platnosci() -> String {
    wzor_wzorcow(PLATNOSC)
}

pub fn wzor_pola_platnosci() -> String {
    wzor_wzorcow(POLE_PLATNOSCI_WZORY)
}

pub fn wzor_wrazliwe() -> String {
    let mut wzory = Vec::new();
    wzory.extend_from_slice(PLATNOSC);
    wzory.extend_from_slice(LOGOWANIE);
    wzory.extend_from_slice(WYSYLKA);
    wzory.extend_from_slice(PUBLIKACJA);
    wzory.extend_from_slice(USUNIECIE_KONTA);
    wzor_wzorcow(&wzory)
}

fn unia(zbiory: &[&'static [&'static str]]) -> Vec<&'static str> {
    let mut wynik = Vec::new();
    for zbior in zbiory {
        for &element in *zbior {
            if !wynik.contains(&element) {
                wynik.push(element);
            }
        }
    }
    wynik
}

fn roznica(a: &[&'static str], b: &[&str]) -> Vec<&'static str> {
    a.iter().copied().filter(|element| !b.contains(element)).collect()
}

pub fn dostepne() -> Vec<&'static str> {
    unia(&[ODCZYT, SESJA, DZIALANIA])
}

pub fn zmiany_ekranu() -> Vec<&'static str> {
    let mut wynik: Vec<&'static str> = DZIALANIA.to_vec();
    for element in roznica(SESJA, SESJA_BEZ_EKRANU) {
        if !wynik.contains(&element) {
            wynik.push(element);
        }
    }
    wynik
}

pub fn ekran_sesji() -> Vec<&'static str> {
    let mut wynik = zmiany_ekranu();
    for element in ODCZYT_EKRANU {
        if !wynik.contains(element) {
            wynik.push(element);
        }
    }
    wynik
}

pub fn widok() -> Vec<&'static str> {
    let mut wynik: Vec<&'static str> = ODCZYT_EKRANU
        .iter()
        .copied()
        .filter(|element| !matches!(*element, "list_windows" | "wait_for"))
        .collect();
    for element in ["navigate", "launch_app"] {
        if !wynik.contains(&element) {
            wynik.push(element);
        }
    }
    wynik
}

pub fn klawisze_aktywujace() -> Vec<&'static str> {
    let mut wynik = KLAWISZE_ENTER.to_vec();
    for element in ["space", "kp_space", " "] {
        if !wynik.contains(&element) {
            wynik.push(element);
        }
    }
    wynik
}

pub fn alt_dozwolone() -> Vec<&'static str> {
    ALT_DOZWOLONE.to_vec()
}

pub fn nieznany() -> Value {
    let mut mapa = Map::new();
    mapa.insert("rola".to_owned(), Value::String(String::new()));
    mapa.insert("nazwa".to_owned(), Value::String(String::new()));
    mapa.insert("nieznany".to_owned(), Value::Bool(true));
    Value::Object(mapa)
}

fn zla_wartosc(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn puste_dane() -> Value {
    Value::Object(Map::new())
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    v.as_object().and_then(|m| m.get(klucz))
}

/// `dict.get(klucz)` z Pythona: brak klucza i wartość None dają None.
fn wartosc<'a>(v: &'a Value, klucz: &str) -> Option<&'a Value> {
    match pole(v, klucz) {
        Some(Value::Null) | None => None,
        Some(x) => Some(x),
    }
}

fn pierwsza_prawda<'a>(v: &'a Value, klucze: &[&str]) -> Option<&'a Value> {
    let mapa = v.as_object()?;
    for klucz in klucze {
        if let Some(w) = mapa.get(*klucz)
            && prawdziwa(w)
        {
            return Some(w);
        }
    }
    None
}

fn czy_prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn tekst_z(v: Option<&Value>) -> String {
    v.map(tekst_pythona).unwrap_or_default()
}

fn int_python(v: &Value) -> Result<i64, ()> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| ())
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() { Ok(f.trunc() as i64) } else { Err(()) }
            } else {
                Err(())
            }
        }
        Value::String(s) => parsuj::<i64>(s).ok_or(()),
        _ => Err(()),
    }
}

fn float_python(v: &Value) -> Result<f64, ()> {
    float_json(v).map_err(|_| ())
}

/// `isinstance(v, int)` z Pythona (bool jest podklasą int, float nie).
fn is_python_int(v: &Value) -> Option<i64> {
    match v {
        Value::Bool(b) => Some(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Some(i)
            } else {
                n.as_u64().and_then(|u| i64::try_from(u).ok())
            }
        }
        _ => None,
    }
}

fn lista_wartosci(v: Option<&Value>) -> Vec<Value> {
    let Some(v) = v.filter(|v| prawdziwa(v)) else {
        return Vec::new();
    };
    match v {
        Value::Array(lista) => lista.clone(),
        Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
        Value::Object(mapa) => mapa.keys().map(|k| Value::String(k.clone())).collect(),
        _ => Vec::new(),
    }
}

fn liczba_wartosc(f: f64) -> Value {
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

fn jest_cf(c: char) -> bool {
    matches!(
        u32::from(c),
        0x00AD
            | 0x061C
            | 0x06DD
            | 0x070F
            | 0x08E2
            | 0x180E
            | 0xFEFF
            | 0x110BD
            | 0x110CD
            | 0xE0001
            | 0x0600..=0x0605
            | 0x0890..=0x0891
            | 0x200B..=0x200F
            | 0x202A..=0x202E
            | 0x2060..=0x2064
            | 0x2066..=0x206F
            | 0xFFF9..=0xFFFB
            | 0x13430..=0x1343F
            | 0x1BCA0..=0x1BCA3
            | 0x1D173..=0x1D17A
            | 0xE0020..=0xE007F
    )
}

/// Napis do porównań: NFKC, bez znaków niewidocznych (Cf), obiektów zastępczych i nadmiarowych spacji.
pub fn napis(tekst: &str) -> String {
    let nfkc: String = tekst.nfkc().collect();
    let bez_cf: String = nfkc.chars().filter(|c| !jest_cf(*c)).collect();
    let zlozone = BIALE_RE.replace_all(&bez_cf, " ");
    system::py_strip(&zlozone).to_owned()
}

/// Etykieta elementu (nazwa albo label) znormalizowana do porównań.
pub fn etykieta(el: Option<&Value>) -> String {
    let Some(el) = el else {
        return String::new();
    };
    if !prawdziwa(el) {
        return String::new();
    }
    let tekst = tekst_z(pierwsza_prawda(el, &["nazwa", "label"]));
    napis(&tekst)
}

/// Rola elementu małymi literami (do dopasowań w zbiorach ról).
pub fn rola(el: &Value) -> String {
    let tekst = tekst_z(pierwsza_prawda(el, &["rola", "role"]));
    tekst.to_lowercase()
}

/// Rola z pola `rola` (bez `role`), jak `(pole or {}).get("rola")` w sprawdzaniu pisania w przycisk.
fn rola_tylko(el: &Value) -> String {
    tekst_z(pole(el, "rola").filter(|v| prawdziwa(v))).to_lowercase()
}

pub fn kategoria(tekst: &str) -> Option<&'static str> {
    let tekst = napis(tekst);
    if tekst.is_empty() {
        return None;
    }
    KATEGORIE
        .iter()
        .copied()
        .find(|k| *k == "platnosc" && PLATNOSC_RE.is_match(&tekst))
}

pub fn wrazliwa_etykieta(tekst: &str) -> bool {
    let tekst = napis(tekst);
    !tekst.is_empty() && (WRAZLIWE_RE.is_match(&tekst) || WRAZLIWE_CALE_RE.is_match(&tekst))
}

pub fn przycisk_wrazliwy(el: Option<&Value>) -> Option<(String, String)> {
    let el = el?;
    if !prawdziwa(el) {
        return None;
    }
    let wiersz_poczty = rola(el) == "table row"
        && pole(el, "adres_ramki")
            .and_then(Value::as_str)
            .is_some_and(|s| s.starts_with("https://mail.google.com/"));
    let mut kandydaci: Vec<&Value> = Vec::new();
    if let Some(przodkowie) = pole(el, "przodkowie").filter(|v| prawdziwa(v))
        && let Some(lista) = przodkowie.as_array()
    {
        for p in lista.iter().take(4) {
            if ROLE_DZIALANIA.contains(&rola(p).as_str()) {
                kandydaci.push(p);
            }
        }
    }
    if !wiersz_poczty {
        kandydaci.insert(0, el);
    }
    for p in kandydaci {
        let etykieta_p = etykieta(Some(p));
        if let Some(kat) = kategoria(&etykieta_p) {
            return Some((etykieta_p, kat.to_owned()));
        }
    }
    None
}

pub fn wieloliniowe(el: Option<&Value>) -> bool {
    let Some(el) = el else {
        return false;
    };
    if !prawdziwa(el) {
        return false;
    }
    let atr = pole(el, "atrybuty").filter(|v| prawdziwa(v));
    let tag = match atr.and_then(|a| pole(a, "tag")) {
        Some(v) => tekst_pythona(v).to_lowercase(),
        None => String::new(),
    };
    let mut stany: HashSet<String> = HashSet::new();
    if let Some(v) = pole(el, "stany").filter(|v| prawdziwa(v)) {
        if let Some(lista) = v.as_array() {
            for s in lista {
                stany.insert(tekst_pythona(s).to_lowercase());
            }
        } else if let Value::String(s) = v {
            for c in s.chars() {
                stany.insert(c.to_string().to_lowercase());
            }
        }
    }
    tag == "textarea"
        || stany.contains("multi-line")
        || (stany.contains("editable") && !tag.is_empty() && tag != "input")
}

pub fn w_formularzu(el: Option<&Value>) -> Option<bool> {
    let el = el?;
    if !prawdziwa(el) || czy_prawda(pole(el, "formularz_nieznany")) {
        return None;
    }
    let mapa = el.as_object()?;
    if let Some(v) = mapa.get("w_formularzu") {
        return Some(prawdziwa(v));
    }
    Some(czy_prawda(mapa.get("formularz")))
}

pub fn celowane(args: &Value) -> bool {
    wartosc(args, "element_token").is_some_and(prawdziwa)
        || wartosc(args, "element_index").is_some()
        || wspolrzedne(args)
        || wartosc(args, "target").is_some()
}

fn wspolrzedne(args: &Value) -> bool {
    wartosc(args, "x").is_some() && wartosc(args, "y").is_some()
}

fn punkt(args: &Value) -> bool {
    let cel = pole(args, "target").filter(|v| v.is_object());
    wspolrzedne(args) || cel.is_some_and(|c| wartosc(c, "x").is_some() && wartosc(c, "y").is_some())
}

fn klik_w_punkt_w_tle(nazwa: &str, args: &Value) -> bool {
    if nazwa != "click" || !punkt(args) || wartosc(args, "delivery_mode").and_then(Value::as_str) == Some("foreground")
    {
        return false;
    }
    let count = wartosc(args, "count").filter(|v| prawdziwa(v));
    let raz = match count {
        None => true,
        Some(v) => int_python(v).is_ok_and(|n| n == 1),
    };
    if !raz {
        return false;
    }
    let przycisk = wartosc(args, "button")
        .filter(|v| prawdziwa(v))
        .map(tekst_pythona)
        .unwrap_or_else(|| "left".to_owned())
        .to_lowercase();
    przycisk == "left"
        && !czy_prawda(wartosc(args, "modifier"))
        && wartosc(args, "scope").and_then(Value::as_str) != Some("desktop")
}

fn adresowanie(nazwa: &str, args: &Value) -> Option<Werdykt> {
    if wartosc(args, "from_zoom").is_some_and(prawdziwa) {
        return Some(odmowa(
            "zoom",
            "kliknięcia po powiększeniu są wyłączone; klikaj elementem albo w pełnym zrzucie",
            "",
        ));
    }
    let element = wartosc(args, "element_token").is_some_and(prawdziwa) || wartosc(args, "element_index").is_some();
    if element && (wartosc(args, "x").is_some() || wartosc(args, "y").is_some() || wartosc(args, "target").is_some()) {
        return Some(odmowa(
            "cel",
            format!("{nazwa}: wskaż element albo punkt, nie oba naraz"),
            "",
        ));
    }
    if let Some(cel) = wartosc(args, "target") {
        let dozwolone = cel.is_object()
            && cel.as_object().is_some_and(|mapa| {
                mapa.keys().all(|k| {
                    matches!(
                        k.as_str(),
                        "element_token" | "element_index" | "snapshot_id" | "x" | "y"
                    )
                })
            });
        if !dozwolone {
            return Some(odmowa("cel", format!("{nazwa}: nieznana forma pola target"), ""));
        }
    }
    None
}

fn na_wierzchu<K: Kontekst>(nazwa: &str, args: &Value, ctx: &K) -> Result<Option<Werdykt>, K::Blad> {
    let tryb = wartosc(args, "delivery_mode");
    match tryb {
        None => return Ok(None),
        Some(Value::String(s)) if s.is_empty() || s == "background" => return Ok(None),
        Some(Value::String(s)) if s == "foreground" => {}
        _ => {
            return Ok(Some(odmowa(
                "tryb",
                format!("{nazwa}: delivery_mode tylko background albo foreground"),
                "",
            )));
        }
    }
    let aktywne = ctx.aktywne_okno()?;
    let Some(aktywne) = aktywne else {
        return Ok(Some(odmowa(
            "okno_nieaktywne",
            "nie wiem, które okno jest aktywne; działaj w tle albo zrób nowy capture",
            "",
        )));
    };
    if wartosc(args, "window_id").is_none() && nazwa == "scroll" {
        let pid = wartosc(args, "pid").and_then(is_python_int);
        let Some(pid) = pid else {
            return Ok(Some(odmowa(
                "okno_nieaktywne",
                "scroll z delivery_mode foreground tylko w programie, którego okno jest aktywne",
                "",
            )));
        };
        if ctx.pid_okna(aktywne)? != Some(pid) {
            return Ok(Some(odmowa(
                "okno_nieaktywne",
                "scroll z delivery_mode foreground tylko w programie, którego okno jest aktywne",
                "",
            )));
        }
        return Ok(None);
    }
    let okno = match wartosc(args, "window_id") {
        Some(v) => int_python(v).ok(),
        None => None,
    };
    let Some(okno) = okno else {
        return Ok(Some(odmowa(
            "okno_nieaktywne",
            format!(
                "{nazwa} z delivery_mode foreground wymaga window_id okna, w którym działasz (zrób capture tego okna)"
            ),
            "",
        )));
    };
    if okno != aktywne {
        return Ok(Some(odmowa(
            "okno_nieaktywne",
            format!(
                "{nazwa} z delivery_mode foreground tylko w oknie, które już jest aktywne (to okno nie jest); \
                 działaj w tle albo poproś właściciela o okno na wierzchu"
            ),
            "",
        )));
    }
    Ok(None)
}

/// Wynik jednego wywołania narzędzia sterownika.
#[derive(Debug, Clone, PartialEq)]
pub struct Werdykt {
    pub decyzja: String,
    pub kod: String,
    pub powod: String,
    pub cel: String,
    pub dane: Value,
}

impl Werdykt {
    /// Konstruktor z maskowaniem sekretów w powodzie i celu (jak `Werdykt.__post_init__`).
    pub fn nowy(
        decyzja: impl Into<String>,
        kod: impl Into<String>,
        powod: impl Into<String>,
        cel: impl Into<String>,
        dane: Value,
    ) -> Self {
        let powod_tekst = powod.into();
        let cel_tekst = cel.into();
        Werdykt {
            decyzja: decyzja.into(),
            kod: kod.into(),
            powod: ukryj_sekrety(&powod_tekst).0,
            cel: ukryj_sekrety(&cel_tekst).0,
            dane,
        }
    }

    pub fn wolno(&self) -> bool {
        self.decyzja == TAK
    }
}

fn odmowa(kod: &str, powod: impl Into<String>, cel: impl Into<String>) -> Werdykt {
    Werdykt::nowy(ODMOWA, kod, powod, cel, puste_dane())
}

fn czlowiek(kod: &str, powod: impl Into<String>, cel: impl Into<String>, kategoria: &str) -> Werdykt {
    let dane = if kategoria.is_empty() {
        puste_dane()
    } else {
        let mut mapa = Map::new();
        mapa.insert("kategoria".to_owned(), Value::String(kategoria.to_owned()));
        Value::Object(mapa)
    };
    Werdykt::nowy(CZLOWIEK, kod, powod, cel, dane)
}

fn tak(cel: impl Into<String>, dane: Value) -> Werdykt {
    Werdykt::nowy(TAK, "", "", cel, dane)
}

fn dane_znaki(znaki: usize) -> Value {
    let mut mapa = Map::new();
    mapa.insert("znaki".to_owned(), Value::Number(Number::from(znaki as u64)));
    Value::Object(mapa)
}

fn dane_klawisze(klawisze: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("klawisze".to_owned(), Value::String(klawisze.to_owned()));
    Value::Object(mapa)
}

/// Zgody właściciela: `ctx.zgody()` czytane raz i tylko wtedy, gdy działanie ich potrzebuje; `uzyte` trafiają do
/// dziennika przy werdykcie tak.
#[derive(Debug, Clone, Default)]
pub struct ZgodyStan {
    z: Option<Vec<String>>,
    pub uzyte: Vec<String>,
}

impl ZgodyStan {
    pub fn nowe() -> Self {
        ZgodyStan::default()
    }

    pub fn ma<K: Kontekst>(&mut self, kategoria: &str, ctx: &K) -> Result<bool, K::Blad> {
        if self.z.is_none() {
            let zgody = ctx.zgody()?;
            self.z = Some(zgody.into_iter().filter(|k| KATEGORIE.contains(&k.as_str())).collect());
        }
        let ma = self.z.as_ref().is_some_and(|z| z.iter().any(|k| k == kategoria));
        if ma {
            if !self.uzyte.iter().any(|k| k == kategoria) {
                self.uzyte.push(kategoria.to_owned());
            }
            Ok(true)
        } else {
            Ok(false)
        }
    }

    pub fn brak<K: Kontekst>(&mut self, kategorie: &[&str], ctx: &K) -> Result<Option<String>, K::Blad> {
        for kategoria in kategorie {
            if !self.ma(kategoria, ctx)? {
                return Ok(Some((*kategoria).to_owned()));
            }
        }
        Ok(None)
    }
}

/// To, co wejscie.py wie o ekranie w chwili wywołania.
pub trait Kontekst {
    type Blad;

    fn wstrzymane(&self) -> Result<bool, Self::Blad>;
    fn powod_pauzy(&self) -> Result<String, Self::Blad>;
    fn cel(&self, nazwa: &str, args: &Value) -> Result<Option<Value>, Self::Blad>;
    fn fokus(&self, args: &Value) -> Result<Option<Value>, Self::Blad>;
    fn program(&self, pid: i64) -> Result<String, Self::Blad>;
    fn aktywne_okno(&self) -> Result<Option<i64>, Self::Blad>;
    fn pid_okna(&self, okno: i64) -> Result<Option<i64>, Self::Blad>;
    fn zgody(&self) -> Result<Vec<String>, Self::Blad>;
    fn z_bledu(blad: Blad) -> Self::Blad;
}

pub trait ZgodyApi {
    type Blad;

    fn ma(&mut self, kategoria: &str) -> Result<bool, Self::Blad>;
    fn brak(&mut self, kategorie: &[&str]) -> Result<Option<String>, Self::Blad>;
}

/// Widok na stan zgód i kontekst dla funkcji przyjmujących `Zgody` z Pythona.
#[derive(Debug)]
pub struct Zgody<'a, K: Kontekst> {
    pub stan: &'a mut ZgodyStan,
    pub ctx: &'a K,
}

impl<K: Kontekst> ZgodyApi for Zgody<'_, K> {
    type Blad = K::Blad;

    fn ma(&mut self, kategoria: &str) -> Result<bool, K::Blad> {
        let ctx = self.ctx;
        self.stan.ma(kategoria, ctx)
    }

    fn brak(&mut self, kategorie: &[&str]) -> Result<Option<String>, K::Blad> {
        let ctx = self.ctx;
        self.stan.brak(kategorie, ctx)
    }
}

struct Stan<'a, K: Kontekst> {
    ctx: &'a K,
    z: ZgodyStan,
    maska: &'a mut dyn FnMut(&str) -> Result<String, K::Blad>,
}

impl<K: Kontekst> Stan<'_, K> {
    fn pokaz(&mut self, tekst: &str, n: isize) -> Result<String, K::Blad> {
        pokaz_z_maska(tekst, n, &mut *self.maska)
    }

    fn opis(&mut self, el: Option<&Value>) -> Result<String, K::Blad> {
        opis_z_maska(el, &mut *self.maska)
    }

    fn pole_platnosci(&mut self, el: Option<&Value>) -> Result<Option<String>, K::Blad> {
        pole_platnosci_z_maska(el, &mut *self.maska)
    }
}

impl<K: Kontekst> ZgodyApi for Stan<'_, K> {
    type Blad = K::Blad;

    fn ma(&mut self, kategoria: &str) -> Result<bool, K::Blad> {
        let ctx = self.ctx;
        self.z.ma(kategoria, ctx)
    }

    fn brak(&mut self, kategorie: &[&str]) -> Result<Option<String>, K::Blad> {
        let ctx = self.ctx;
        self.z.brak(kategorie, ctx)
    }
}

fn przytnij_ukryj(tekst: &str, n: isize) -> String {
    let (ukryty, _) = ukryj_sekrety(tekst);
    if n >= 0 {
        ukryty.chars().take(n as usize).collect()
    } else {
        let dlugosc = ukryty.chars().count() as isize;
        let koniec = (dlugosc + n).max(0) as usize;
        ukryty.chars().take(koniec).collect()
    }
}

/// `_pokaz`: napis z ekranu do powodu albo dziennika; maska znanych haseł, sekrety ukryte przed przycięciem.
pub fn pokaz_z_maska<E>(tekst: &str, n: isize, maska: &mut dyn FnMut(&str) -> Result<String, E>) -> Result<String, E> {
    let zamaskowany = maska(tekst)?;
    Ok(przytnij_ukryj(&zamaskowany, n))
}

/// `opis(el)`: rola i etykieta celu (albo „nieznany cel”).
pub fn opis_z_maska<E>(el: Option<&Value>, maska: &mut dyn FnMut(&str) -> Result<String, E>) -> Result<String, E> {
    let Some(el) = el else {
        return Ok("nieznany cel".to_owned());
    };
    if !prawdziwa(el) {
        return Ok("nieznany cel".to_owned());
    }
    let rola_tekst = pierwsza_prawda(el, &["rola", "role"])
        .map(tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    let etykieta_el = etykieta(Some(el));
    let pokazany = pokaz_z_maska(&etykieta_el, 60, maska)?;
    Ok(format!("{rola_tekst} „{pokazany}”"))
}

/// `pole_platnosci(el)`: powód, dla którego do pola pisze agent tylko ze zgodą `platnosc`, albo None.
pub fn pole_platnosci_z_maska<E>(
    el: Option<&Value>,
    maska: &mut dyn FnMut(&str) -> Result<String, E>,
) -> Result<Option<String>, E> {
    let Some(el) = el else {
        return Ok(None);
    };
    if !prawdziwa(el) {
        return Ok(None);
    }
    if czy_prawda(pole(el, "nieznany")) {
        return Ok(Some("pole, którego Komputer nie umie sprawdzić".to_owned()));
    }
    let atr = pole(el, "atrybuty").filter(|v| prawdziwa(v));
    let atr_tekst = |klucz: &str| match atr.and_then(|a| pole(a, klucz)) {
        Some(v) => tekst_pythona(v),
        None => String::new(),
    };
    let kandydaci = [
        etykieta(Some(el)),
        atr_tekst("html-input-name"),
        atr_tekst("autocomplete"),
        atr_tekst("placeholder-text"),
    ];
    for kandydat in kandydaci {
        let tekst = napis(&kandydat);
        if !tekst.is_empty() && POLE_PLATNOSCI_RE.is_match(&tekst.replace('_', " ")) {
            let pokazany = pokaz_z_maska(&tekst, 40, maska)?;
            return Ok(Some(format!("pole „{pokazany}”")));
        }
    }
    Ok(None)
}

pub fn bez_zgody(kategoria: &str) -> Result<String, Blad> {
    match OPIS_KATEGORII.iter().find(|(k, _)| *k == kategoria) {
        Some((_, opis)) => Ok(format!("{opis}: {RESZTA_BEZ_ZGODY}")),
        None => Err(Blad::komunikat(Rodzaj::BrakKlucza, kategoria.to_owned())),
    }
}

fn bez_zgody_platnosci() -> String {
    format!("{}: {RESZTA_BEZ_ZGODY}", OPIS_KATEGORII[0].1)
}

fn modyfikator(k: &str) -> Option<&'static str> {
    MODYFIKATORY.iter().find(|(nazwa, _)| *nazwa == k).map(|(_, v)| *v)
}

/// `_skrot`: normalizacja klawiszy i modyfikatorów (moduły posortowane, reszta w kolejności).
pub fn skrot(klawisze: &[String]) -> Vec<String> {
    let mut norm = Vec::with_capacity(klawisze.len());
    for k in klawisze {
        let k = if matches!(k.as_str(), " " | "\n" | "\r") {
            k.clone()
        } else {
            system::py_strip(k).to_lowercase()
        };
        let k = modyfikator(&k).unwrap_or(&k).to_owned();
        norm.push(k);
    }
    let mut mody: Vec<String> = norm.iter().filter(|k| MODY.contains(&k.as_str())).cloned().collect();
    mody.sort_unstable();
    mody.extend(norm.iter().filter(|k| !MODY.contains(&k.as_str())).cloned());
    mody
}

fn jest_skrotem_zakazanym(skrot: &[String]) -> bool {
    SKROTY_ZAKAZANE
        .iter()
        .any(|zakaz| zakaz.len() == skrot.len() && zakaz.iter().zip(skrot).all(|(a, b)| *a == b.as_str()))
}

fn jest_klawiszem_enter(k: &str) -> bool {
    KLAWISZE_ENTER.contains(&k)
}

fn jest_klawiszem_aktywujacym(k: &str) -> bool {
    jest_klawiszem_enter(k) || matches!(k, "space" | "kp_space" | " ")
}

fn jest_alt_dozwolony(k: &str) -> bool {
    ALT_DOZWOLONE.contains(&k)
}

fn sprawdz_aktywacje<K: Kontekst>(
    el: Option<&Value>,
    jak: &str,
    stan: &mut Stan<'_, K>,
) -> Result<Option<Werdykt>, K::Blad> {
    if let Some(el) = el
        && prawdziwa(el)
        && czy_prawda(pole(el, "nieznany"))
    {
        return Ok(Some(odmowa(
            "nieznany_cel",
            format!(
                "{jak} elementu, którego Komputer nie umie sprawdzić; zrób świeży stan okna \
                 (get_window_state) i wskaż element z niego"
            ),
            "",
        )));
    }
    if let Some((etykieta_el, kat)) = przycisk_wrazliwy(el)
        && !stan.ma(&kat)?
    {
        let pokazany = stan.pokaz(&etykieta_el, 60)?;
        let opis_el = stan.opis(el)?;
        return Ok(Some(czlowiek(
            "przycisk_wrazliwy",
            format!("{jak} „{pokazany}” ({})", bez_zgody_platnosci()),
            opis_el,
            &kat,
        )));
    }
    Ok(None)
}

fn sprawdz_tekst<K: Kontekst>(
    tekst: &str,
    pole_el: Option<&Value>,
    stan: &mut Stan<'_, K>,
) -> Result<Option<Werdykt>, K::Blad> {
    if SEKRETY_RE.is_match(tekst).unwrap_or(true) {
        let opis_el = stan.opis(pole_el)?;
        return Ok(Some(odmowa(
            "sekret",
            "tekst wygląda na klucz, token albo klucz prywatny; sekretów nie wpisujemy",
            opis_el,
        )));
    }
    if !numery_kart(tekst).is_empty() && !stan.ma("platnosc")? {
        let opis_el = stan.opis(pole_el)?;
        return Ok(Some(czlowiek(
            "karta",
            format!("numer karty płatniczej ({})", bez_zgody_platnosci()),
            opis_el,
            "platnosc",
        )));
    }
    if ADRES_ZAKAZANY_RE.is_match(tekst).unwrap_or(true) {
        let opis_el = stan.opis(pole_el)?;
        return Ok(Some(odmowa(
            "adres",
            "adresy javascript:, data:, file:, chrome: i devtools: są wyłączone",
            opis_el,
        )));
    }
    if let Some(powod) = stan.pole_platnosci(pole_el)?
        && !stan.ma("platnosc")?
    {
        let opis_el = stan.opis(pole_el)?;
        return Ok(Some(czlowiek(
            "pole_wrazliwe",
            format!("{powod}: kartę, CVV i BLIK ({})", bez_zgody_platnosci()),
            opis_el,
            "platnosc",
        )));
    }
    Ok(None)
}

fn sprawdz_enter<K: Kontekst>(
    el: Option<&Value>,
    stan: &mut Stan<'_, K>,
    mody: &BTreeSet<String>,
) -> Result<Option<Werdykt>, K::Blad> {
    if let Some(zly) = sprawdz_aktywacje(el, "Enter na", stan)? {
        return Ok(Some(zly));
    }
    let wiele = wieloliniowe(el);
    if wiele && mody.contains("shift") && !mody.contains("ctrl") && !mody.contains("super") {
        return Ok(None);
    }
    if let Some((etykieta_el, kat)) = formularz_wrazliwy(el, stan)? {
        let klawisz = if mody.is_empty() {
            "Enter".to_owned()
        } else {
            format!("{}+Enter", mody.iter().cloned().collect::<Vec<_>>().join("+"))
        };
        let nowa_linia = if wiele { " (nową linię zrób Shift+Enter)" } else { "" };
        let opis_el = stan.opis(el)?;
        let pokazany = stan.pokaz(&etykieta_el, 60)?;
        return Ok(Some(czlowiek(
            "formularz_wrazliwy",
            format!(
                "{klawisz} w {opis_el} wysyła formularz z przyciskiem „{pokazany}” ({}){nowa_linia}",
                bez_zgody_platnosci()
            ),
            opis_el,
            &kat,
        )));
    }
    Ok(None)
}

/// `formularz_wrazliwy(el, z)`: Enter w polu formularza wysyła formularz.
pub fn formularz_wrazliwy<Z: ZgodyApi>(el: Option<&Value>, z: &mut Z) -> Result<Option<(String, String)>, Z::Blad> {
    let Some(el) = el else {
        return Ok(None);
    };
    if !prawdziwa(el) {
        return Ok(None);
    }
    if w_formularzu(Some(el)).is_none() {
        if let Some(kat) = z.brak(KATEGORIE)? {
            return Ok(Some(("formularz, którego Komputer nie umie sprawdzić".to_owned(), kat)));
        }
        return Ok(None);
    }
    if let Some(formularz) = pole(el, "formularz").filter(|v| prawdziwa(v))
        && let Some(lista) = formularz.as_array()
    {
        for p in lista {
            let rola_p = rola(p);
            if rola_p != "push button" && rola_p != "button" {
                continue;
            }
            let etykieta_p = etykieta(Some(p));
            if let Some(kat) = kategoria(&etykieta_p)
                && !z.ma(kat)?
            {
                return Ok(Some((etykieta_p, kat.to_owned())));
            }
        }
    }
    Ok(None)
}

fn urlsplit(url: &str) -> Result<UrlCzesci, Blad> {
    let url = url.trim_start_matches(|c: char| c <= ' ');
    let mut oczyszczony = String::with_capacity(url.len());
    for c in url.chars() {
        if !matches!(c, '\t' | '\r' | '\n') {
            oczyszczony.push(c);
        }
    }
    let url = oczyszczony.as_str();
    let mut scheme = String::new();
    let mut reszta = url;
    if let Some(i) = url.find(':')
        && i > 0
        && url.as_bytes()[0].is_ascii_alphabetic()
    {
        let kandydat = &url[..i];
        if kandydat
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'+' | b'-' | b'.'))
        {
            scheme = kandydat.to_ascii_lowercase();
            reszta = &url[i + 1..];
        }
    }
    let mut netloc = String::new();
    if let Some(po_dwoch) = reszta.strip_prefix("//") {
        let koniec = po_dwoch.find(['/', '?', '#']).unwrap_or(po_dwoch.len());
        netloc = po_dwoch[..koniec].to_owned();
        let ma_otwarty = netloc.contains('[');
        let ma_zamkniety = netloc.contains(']');
        if ma_otwarty != ma_zamkniety {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        }
        if ma_otwarty && ma_zamkniety {
            sprawdz_netloc_nawiasy(&netloc)?;
        }
        sprawdz_netloc_nfkc(&netloc)?;
    }
    Ok(UrlCzesci { scheme, netloc })
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct UrlCzesci {
    scheme: String,
    netloc: String,
}

impl UrlCzesci {
    fn hostname(&self) -> Option<String> {
        let hostinfo = self.netloc.rsplit_once('@').map_or(self.netloc.as_str(), |(_, h)| h);
        let host = if let Some((_, reszta)) = hostinfo.split_once('[') {
            reszta.split_once(']').map_or(reszta, |(h, _)| h)
        } else {
            hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
        };
        if host.is_empty() {
            return None;
        }
        let (czesc, procent, strefa) = match host.split_once('%') {
            Some((h, z)) => (h, "%", z),
            None => (host, "", ""),
        };
        Some(format!("{}{procent}{strefa}", czesc.to_lowercase()))
    }
}

fn sprawdz_netloc_nawiasy(netloc: &str) -> Result<(), Blad> {
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    if let Some((przed, reszta)) = hostinfo.split_once('[') {
        if !przed.is_empty() {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        }
        let Some((host, po)) = reszta.split_once(']') else {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        };
        if !po.is_empty() && !po.starts_with(':') {
            return Err(zla_wartosc("Invalid IPv6 URL"));
        }
        sprawdz_host_w_nawiasach(host)?;
    }
    Ok(())
}

fn sprawdz_host_w_nawiasach(host: &str) -> Result<(), Blad> {
    if let Some(reszta) = host.strip_prefix('v') {
        let Some((hex, dalej)) = reszta.split_once('.') else {
            return Err(zla_wartosc("IPvFuture address is invalid"));
        };
        if hex.is_empty() || !hex.chars().all(|c| c.is_ascii_hexdigit()) || dalej.is_empty() {
            return Err(zla_wartosc("IPvFuture address is invalid"));
        }
        return Ok(());
    }
    let bez_strefy = host.split('%').next().unwrap_or(host);
    match bez_strefy.parse::<std::net::IpAddr>() {
        Ok(std::net::IpAddr::V6(_)) => Ok(()),
        Ok(std::net::IpAddr::V4(_)) => Err(zla_wartosc("An IPv4 address cannot be in brackets")),
        Err(_) => Err(zla_wartosc(format!(
            "{} does not appear to be an IPv4 or IPv6 address",
            system::repr_napisu(host)
        ))),
    }
}

fn sprawdz_netloc_nfkc(netloc: &str) -> Result<(), Blad> {
    if netloc.is_empty() || netloc.is_ascii() {
        return Ok(());
    }
    let bez: String = netloc.chars().filter(|c| !matches!(c, '@' | ':' | '#' | '?')).collect();
    let zlozone: String = bez.as_str().nfkc().collect();
    if zlozone == bez {
        return Ok(());
    }
    if zlozone.chars().any(|c| matches!(c, '/' | '?' | '#' | '@' | ':')) {
        return Err(zla_wartosc(format!(
            "netloc '{netloc}' contains invalid characters under NFKC normalization"
        )));
    }
    Ok(())
}

/// `luhn(cyfry)`: poprawność sumy kontrolnej numeru karty.
pub fn luhn(cyfry: &str) -> Result<bool, Blad> {
    let mut suma: i64 = 0;
    let mut podwoj = false;
    for c in cyfry.chars().rev() {
        let Some(cyfra) = wartosc_cyfry(c) else {
            return Err(zla_wartosc(format!(
                "invalid literal for int() with base 10: {}",
                system::repr_napisu(&c.to_string())
            )));
        };
        let mut d = i64::from(cyfra);
        if podwoj {
            d = if d > 4 { d * 2 - 9 } else { d * 2 };
        }
        suma += d;
        podwoj = !podwoj;
    }
    Ok(suma % 10 == 0)
}

fn luhn_cyfr(cyfry: &str) -> bool {
    let mut suma: i64 = 0;
    let mut podwoj = false;
    for c in cyfry.chars().rev() {
        let Some(cyfra) = wartosc_cyfry(c) else {
            return false;
        };
        let mut d = i64::from(cyfra);
        if podwoj {
            d = if d > 4 { d * 2 - 9 } else { d * 2 };
        }
        suma += d;
        podwoj = !podwoj;
    }
    suma % 10 == 0
}

/// Numery kart w tekście (z zachowaniem oryginalnych separatorów).
pub fn numery_kart(tekst: &str) -> Vec<String> {
    let mut wynik = Vec::new();
    let mut reszta = tekst;
    while !reszta.is_empty() {
        let Some(caps) = KARTA_RE.captures(reszta) else {
            break;
        };
        let Some(m) = caps.name("w") else {
            break;
        };
        let numer = m.as_str().to_owned();
        let cyfry: String = numer.chars().filter(|c| wartosc_cyfry(*c).is_some()).collect();
        let dlugosc = cyfry.chars().count();
        let unikalne: HashSet<char> = cyfry.chars().collect();
        if (13..=19).contains(&dlugosc) && unikalne.len() > 1 && luhn_cyfr(&cyfry) {
            wynik.push(numer);
        }
        reszta = &reszta[m.end()..];
    }
    wynik
}

/// Zastępuje klucze, tokeny, klucze prywatne i numery kart znacznikiem; zwraca (tekst, liczba zamian).
pub fn ukryj_sekrety(tekst: &str) -> (String, i64) {
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    let mut n = 0i64;
    for dopasowanie in SEKRETY_RE.find_iter(tekst) {
        let Ok(m) = dopasowanie else {
            return (ZNACZNIK.to_owned(), 1);
        };
        if m.start() < ostatni {
            continue;
        }
        wynik.push_str(&tekst[ostatni..m.start()]);
        wynik.push_str(ZNACZNIK);
        ostatni = m.end();
        n += 1;
    }
    wynik.push_str(&tekst[ostatni..]);
    for numer in numery_kart(&wynik) {
        wynik = wynik.replace(&numer, ZNACZNIK);
        n += 1;
    }
    (wynik, n)
}

/// `ukryj_sekrety` w każdym napisie słownika lub listy; pola `value` w polach haseł znikają zawsze.
pub fn ukryj_w_strukturze(obj: &Value) -> (Value, i64) {
    match obj {
        Value::String(s) => {
            let (tekst, n) = ukryj_sekrety(s);
            (Value::String(tekst), n)
        }
        Value::Array(lista) => {
            let mut n = 0;
            let mut wynik = Vec::with_capacity(lista.len());
            for x in lista {
                let (y, k) = ukryj_w_strukturze(x);
                wynik.push(y);
                n += k;
            }
            (Value::Array(wynik), n)
        }
        Value::Object(mapa) => {
            let mut n = 0;
            let mut wynik = Map::new();
            let haslo = mapa.get("role").map(tekst_pythona).unwrap_or_default().to_lowercase();
            let haslo = ROLE_HASLA.contains(&haslo.as_str());
            for (k, v) in mapa {
                if haslo && k == "value" && prawdziwa(v) {
                    wynik.insert(k.clone(), Value::String(ZNACZNIK.to_owned()));
                    n += 1;
                    continue;
                }
                let (y, m) = ukryj_w_strukturze(v);
                wynik.insert(k.clone(), y);
                n += m;
            }
            (Value::Object(wynik), n)
        }
        inne => (inne.clone(), 0),
    }
}

/// `ocen(nazwa, args, ctx)`: decyzja dla jednego wywołania narzędzia sterownika.
pub fn ocen<K: Kontekst>(
    nazwa: &str,
    args: &Value,
    ctx: &K,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Result<Werdykt, K::Blad> {
    let puste = Value::Object(Map::new());
    let args = if args.is_object() { args } else { &puste };
    let mut stan = Stan {
        ctx,
        z: ZgodyStan::nowe(),
        maska,
    };
    let mut w = ocen_wewnatrz(nazwa, args, &mut stan)?;
    if w.wolno() && !stan.z.uzyte.is_empty() {
        let zgoda = stan.z.uzyte.join(",");
        match &mut w.dane {
            Value::Object(mapa) => {
                mapa.insert("zgoda".to_owned(), Value::String(zgoda));
            }
            _ => {
                let mut mapa = Map::new();
                mapa.insert("zgoda".to_owned(), Value::String(zgoda));
                w.dane = Value::Object(mapa);
            }
        }
    }
    Ok(w)
}

fn ocen_wewnatrz<K: Kontekst>(nazwa: &str, args: &Value, stan: &mut Stan<'_, K>) -> Result<Werdykt, K::Blad> {
    if !ODCZYT.contains(&nazwa) && !SESJA.contains(&nazwa) && !DZIALANIA.contains(&nazwa) {
        return Ok(odmowa(
            "narzedzie",
            format!("narzędzie {nazwa} jest wyłączone w Komputerze Jarva"),
            "",
        ));
    }
    if ODCZYT.contains(&nazwa) {
        if wartosc(args, "screenshot_out_file").is_some_and(prawdziwa) {
            return Ok(odmowa(
                "plik",
                "zapis zrzutu do pliku jest wyłączony; zrzut wraca w odpowiedzi",
                "",
            ));
        }
        return Ok(tak("", puste_dane()));
    }
    let wstrzymane = stan.ctx.wstrzymane()?;
    if wstrzymane && !SESJA_BEZ_EKRANU.contains(&nazwa) {
        let powod = stan.ctx.powod_pauzy()?;
        let powod = if powod.is_empty() {
            "właściciel zatrzymał Komputer".to_owned()
        } else {
            powod
        };
        return Ok(Werdykt::nowy(
            WSTRZYMANE,
            "wstrzymane",
            format!("{powod}; patrzeć wolno, działać nie"),
            "",
            puste_dane(),
        ));
    }
    if nazwa == "set_config" {
        let poprawne = if pole(args, "key").is_some() {
            matches!(pole(args, "key"), Some(Value::String(s)) if KLUCZE_KONFIGURACJI.contains(&s.as_str()))
        } else {
            let klucze: Vec<&str> = args
                .as_object()
                .map(|m| {
                    m.keys()
                        .filter(|k| k.as_str() != "session")
                        .map(String::as_str)
                        .collect()
                })
                .unwrap_or_default();
            !klucze.is_empty() && klucze.iter().all(|k| KLUCZE_KONFIGURACJI.contains(k))
        };
        if !poprawne {
            let mut klucze = KLUCZE_KONFIGURACJI.to_vec();
            klucze.sort_unstable();
            return Ok(odmowa(
                "konfiguracja",
                format!("set_config: wolno tylko {}", klucze.join(", ")),
                "",
            ));
        }
        return Ok(tak("", puste_dane()));
    }
    if SESJA.contains(&nazwa) {
        return Ok(tak("", puste_dane()));
    }

    if let Some(zly) = na_wierzchu(nazwa, args, stan.ctx)? {
        return Ok(zly);
    }
    if let Some(zly) = adresowanie(nazwa, args) {
        return Ok(zly);
    }

    if nazwa == "launch_app" {
        if wartosc(args, "launch_path").is_some_and(prawdziwa)
            || wartosc(args, "additional_arguments").is_some_and(prawdziwa)
        {
            return Ok(odmowa(
                "aplikacja",
                "launch_app bez launch_path i additional_arguments (flagi przeglądarki)",
                "",
            ));
        }
        let nazwa_app = tekst_z(pierwsza_prawda(args, &["name", "bundle_id"]));
        if !PRZEGLADARKA_RE.is_match(&nazwa_app) {
            return Ok(odmowa("aplikacja", "w Komputerze Jarva uruchamiamy tylko Chromium", ""));
        }
        let urls = lista_wartosci(wartosc(args, "urls"));
        let mut netlocs = Vec::with_capacity(urls.len());
        for u in &urls {
            let tekst_u = tekst_pythona(u);
            let czesci = urlsplit(&tekst_u).map_err(|b| K::z_bledu(b))?;
            if !matches!(czesci.scheme.as_str(), "http" | "https") || czesci.netloc.is_empty() {
                let pokazany = stan.pokaz(&tekst_u, 40)?;
                return Ok(odmowa(
                    "adres",
                    format!("launch_app: tylko adresy http i https, nie {pokazany}"),
                    "",
                ));
            }
            netlocs.push(czesci.netloc);
        }
        return Ok(tak(netlocs.join(", "), puste_dane()));
    }

    if nazwa == "navigate" {
        let url_val = wartosc(args, "url").filter(|v| prawdziwa(v));
        let url_tekst = tekst_z(url_val);
        let url = system::py_strip(&url_tekst).to_owned();
        let czesci = urlsplit(&url).map_err(|b| K::z_bledu(b))?;
        if !matches!(czesci.scheme.as_str(), "http" | "https") || czesci.netloc.is_empty() {
            let pokazany = stan.pokaz(&url, 40)?;
            return Ok(odmowa(
                "adres",
                format!("navigate: tylko adresy http i https, nie {pokazany}"),
                "",
            ));
        }
        if let Some(zly) = sprawdz_tekst(&url, None, stan)? {
            return Ok(zly);
        }
        let host = czesci.hostname().unwrap_or_default();
        return Ok(tak(host, puste_dane()));
    }

    if nazwa == "kill_app" {
        let program = match wartosc(args, "pid") {
            Some(v) => match int_python(v) {
                Ok(pid) => stan.ctx.program(pid)?,
                Err(()) => String::new(),
            },
            None => String::new(),
        };
        if program != PROGRAM_PRZEGLADARKI {
            return Ok(odmowa(
                "aplikacja",
                "kill_app tylko dla Chromium (pulpit, wejście i sterownik zostają)",
                "",
            ));
        }
        return Ok(tak("chromium", puste_dane()));
    }

    if nazwa == "invoke_menu" {
        let sciezka: Vec<String> = lista_wartosci(wartosc(args, "path"))
            .iter()
            .map(tekst_pythona)
            .collect();
        for p in &sciezka {
            if let Some(kat) = kategoria(p)
                && !stan.ma(kat)?
            {
                let pokazany = stan.pokaz(p, 60)?;
                return Ok(czlowiek(
                    "menu_wrazliwe",
                    format!("pozycja menu „{pokazany}” ({})", bez_zgody_platnosci()),
                    sciezka.join(" › "),
                    kat,
                ));
            }
        }
        let cel = stan.pokaz(&sciezka.join(" › "), 80)?;
        return Ok(tak(cel, puste_dane()));
    }

    if nazwa == "scroll" || nazwa == "right_click" {
        let cel = if nazwa == "right_click" {
            let el = stan.ctx.cel(nazwa, args)?;
            stan.opis(el.as_ref())?
        } else {
            String::new()
        };
        return Ok(tak(cel, puste_dane()));
    }

    if nazwa == "click" || nazwa == "double_click" {
        if !celowane(args) {
            return Ok(odmowa(
                "cel",
                format!("{nazwa} wymaga elementu (element_token) albo punktu (x, y)"),
                "",
            ));
        }
        if nazwa == "click" {
            let przycisk = wartosc(args, "button")
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_else(|| "left".to_owned())
                .to_lowercase();
            if przycisk == "right" {
                let el = stan.ctx.cel(nazwa, args)?;
                let cel = stan.opis(el.as_ref())?;
                return Ok(tak(cel, puste_dane()));
            }
        }
        if klik_w_punkt_w_tle(nazwa, args) {
            return Ok(odmowa(
                "punkt_w_tle",
                "klik w punkt w tle sterownik oddaje najmniejszemu elementowi programu w tym miejscu okna, także w \
                 innym oknie albo niewidocznemu, a nie temu, co widać; kliknij elementem (element_token z \
                 get_window_state) albo w punkt z delivery_mode foreground w aktywnym oknie",
                "",
            ));
        }
        let el = stan.ctx.cel(nazwa, args)?;
        if let Some(zly) = sprawdz_aktywacje(el.as_ref(), "kliknięcie", stan)? {
            return Ok(zly);
        }
        let cel = stan.opis(el.as_ref())?;
        return Ok(tak(cel, puste_dane()));
    }

    if nazwa == "drag" {
        let konce: Vec<Value> = if wartosc(args, "from_element").is_some() || wartosc(args, "to_element").is_some() {
            ["from_element", "to_element"]
                .iter()
                .map(|k| {
                    let mut mapa = Map::new();
                    mapa.insert(
                        "element_index".to_owned(),
                        wartosc(args, k).cloned().unwrap_or(Value::Null),
                    );
                    mapa.insert(
                        "snapshot_id".to_owned(),
                        wartosc(args, "snapshot_id").cloned().unwrap_or(Value::Null),
                    );
                    Value::Object(mapa)
                })
                .collect()
        } else {
            let mut lista = Vec::with_capacity(2);
            for k in ["from", "to"] {
                let klucz_x = format!("{k}_x");
                let klucz_y = format!("{k}_y");
                let x = pole(args, &klucz_x).and_then(|v| float_python(v).ok());
                let y = pole(args, &klucz_y).and_then(|v| float_python(v).ok());
                let (Some(x), Some(y)) = (x, y) else {
                    return Ok(odmowa(
                        "cel",
                        "drag wymaga from_x, from_y, to_x, to_y albo from_element i to_element",
                        "",
                    ));
                };
                let mut mapa = Map::new();
                mapa.insert("x".to_owned(), liczba_wartosc(x));
                mapa.insert("y".to_owned(), liczba_wartosc(y));
                lista.push(Value::Object(mapa));
            }
            lista
        };
        let mut opisy = Vec::new();
        for koniec in konce {
            let mut mapa = Map::new();
            if let Some(args_mapa) = args.as_object() {
                for (k, v) in args_mapa {
                    if matches!(k.as_str(), "pid" | "window_id" | "scope") {
                        mapa.insert(k.clone(), v.clone());
                    }
                }
            }
            if let Some(koniec_mapa) = koniec.as_object() {
                for (k, v) in koniec_mapa {
                    mapa.insert(k.clone(), v.clone());
                }
            }
            let el = stan.ctx.cel("click", &Value::Object(mapa))?;
            if let Some(zly) = sprawdz_aktywacje(el.as_ref(), "przeciągnięcie na", stan)? {
                return Ok(zly);
            }
            opisy.push(stan.opis(el.as_ref())?);
        }
        return Ok(tak(opisy.join(" → "), puste_dane()));
    }

    if nazwa == "type_text" || nazwa == "set_value" {
        let tekst_val = if nazwa == "type_text" {
            wartosc(args, "text")
        } else {
            wartosc(args, "value")
        };
        let tekst = tekst_z(tekst_val);
        if nazwa == "type_text" && tekst.chars().any(|c| c.is_control() && c != '\n' && c != '\r') {
            return Ok(odmowa(
                "znak_sterujacy",
                "Tab i inne znaki sterujące naciśnij osobno (press_key), potem zrób nowy stan okna: Tab przenosi \
                 fokus na inne pole albo przycisk",
                "",
            ));
        }
        let celowane_teraz = nazwa == "set_value" || celowane(args);
        let pole_el = if celowane_teraz {
            stan.ctx.cel(nazwa, args)?
        } else {
            stan.ctx.fokus(args)?
        };
        if pole_el.as_ref().is_some_and(|p| czy_prawda(pole(p, "nieznany"))) && !tekst.is_empty() {
            return Ok(odmowa(
                "nieznany_cel",
                "nie wiem, w które pole trafi tekst (fokus się zmienił albo drzewo dostępności nie odpowiedziało); \
                 zrób get_window_state, kliknij pole i pisz",
                "",
            ));
        }
        if nazwa == "type_text"
            && (celowane_teraz
                || pole_el
                    .as_ref()
                    .is_some_and(|p| ROLE_DZIALANIA.contains(&rola_tylko(p).as_str())))
        {
            let jak = if celowane_teraz {
                "kliknięcie przed pisaniem w"
            } else {
                "pisanie na"
            };
            if let Some(zly) = sprawdz_aktywacje(pole_el.as_ref(), jak, stan)? {
                return Ok(zly);
            }
        }
        if pole_el.is_none() && !system::py_strip(&tekst).is_empty() {
            if let Some(zly) = sprawdz_tekst(&tekst, None, stan)? {
                return Ok(zly);
            }
            return Ok(odmowa(
                "brak_fokusu",
                "nie wiem, w które pole trafi tekst; kliknij najpierw pole, potem pisz",
                "",
            ));
        }
        if let Some(zly) = sprawdz_tekst(&tekst, pole_el.as_ref(), stan)? {
            return Ok(zly);
        }
        if nazwa == "type_text" && (tekst.contains('\n') || tekst.contains('\r')) {
            let srodek = tekst.trim_end_matches(['\r', '\n']);
            if (srodek.contains('\n') || srodek.contains('\r')) && !wieloliniowe(pole_el.as_ref()) {
                return Ok(odmowa(
                    "enter_w_srodku",
                    "w polu jednowierszowym Enter tylko na końcu tekstu: po Enterze strona i fokus mogą się \
                     zmienić; resztę napisz po nowym stanie okna",
                    "",
                ));
            }
            if let Some(zly) = sprawdz_enter(pole_el.as_ref(), stan, &BTreeSet::new())? {
                return Ok(zly);
            }
        }
        let cel = stan.opis(pole_el.as_ref())?;
        return Ok(tak(cel, dane_znaki(tekst.chars().count())));
    }

    if nazwa == "press_key" || nazwa == "hotkey" {
        let klawisze: Vec<Value> = if nazwa == "press_key" {
            let mut lista = vec![pole(args, "key").cloned().unwrap_or(Value::Null)];
            lista.extend(lista_wartosci(wartosc(args, "modifiers")));
            lista
        } else {
            lista_wartosci(wartosc(args, "keys"))
        };
        let teksty: Vec<String> = klawisze.iter().filter(|k| prawdziwa(k)).map(tekst_pythona).collect();
        let skrot = skrot(&teksty);
        if skrot.is_empty() {
            return Ok(odmowa("klawisz", format!("{nazwa}: brak klawisza"), ""));
        }
        let ostatni = skrot.last().map(String::as_str).unwrap_or_default();
        if jest_skrotem_zakazanym(&skrot) || ostatni == "f12" {
            return Ok(odmowa(
                "skrot",
                format!(
                    "skrót {} jest wyłączony (narzędzia deweloperskie, systemowe)",
                    skrot.join("+")
                ),
                "",
            ));
        }
        let mody: BTreeSet<String> = skrot.iter().filter(|k| MODY.contains(&k.as_str())).cloned().collect();
        if mody.contains("alt")
            && !mody.contains("ctrl")
            && !mody.contains("super")
            && skrot
                .iter()
                .any(|k| !MODY.contains(&k.as_str()) && !jest_alt_dozwolony(k) && !jest_klawiszem_aktywujacym(k))
        {
            return Ok(odmowa(
                "accesskey",
                format!(
                    "{}: Alt z literą, cyfrą albo znakiem uruchamia skrót strony (accesskey), np. Kup albo Zapłać, bez \
                     sprawdzenia przycisku; kliknij element z migawki albo użyj klawiszy nawigacji",
                    skrot.join("+")
                ),
                "",
            ));
        }
        let celowane_teraz = celowane(args);
        if celowane_teraz {
            let el = stan.ctx.cel(nazwa, args)?;
            if let Some(zly) = sprawdz_aktywacje(el.as_ref(), "kliknięcie przed klawiszem na", stan)? {
                return Ok(zly);
            }
        }
        if jest_klawiszem_aktywujacym(ostatni) {
            let el = if celowane_teraz {
                stan.ctx.cel(nazwa, args)?
            } else {
                stan.ctx.fokus(args)?
            };
            let Some(el) = el else {
                return Ok(odmowa(
                    "brak_fokusu",
                    format!(
                        "nie wiem, gdzie trafi {}; kliknij najpierw pole albo przycisk, potem naciśnij klawisz",
                        skrot.join("+")
                    ),
                    "",
                ));
            };
            if jest_klawiszem_enter(ostatni)
                && !czy_prawda(pole(&el, "nieznany"))
                && let Some(powod) = stan.pole_platnosci(Some(&el))?
                && !stan.ma("platnosc")?
            {
                let opis_el = stan.opis(Some(&el))?;
                return Ok(czlowiek(
                    "pole_wrazliwe",
                    format!("Enter w {powod} wysyła dane płatności ({})", bez_zgody_platnosci()),
                    opis_el,
                    "platnosc",
                ));
            }
            let zly = if jest_klawiszem_enter(ostatni) {
                sprawdz_enter(Some(&el), stan, &mody)?
            } else {
                sprawdz_aktywacje(Some(&el), "spacja na", stan)?
            };
            if let Some(zly) = zly {
                return Ok(zly);
            }
            let cel = stan.opis(Some(&el))?;
            return Ok(tak(cel, dane_klawisze(&skrot.join("+"))));
        }
        if matches!(ostatni, "v" | "insert")
            && (skrot.iter().any(|k| k == "ctrl") || skrot.iter().any(|k| k == "shift"))
        {
            let el = if celowane_teraz {
                stan.ctx.cel(nazwa, args)?
            } else {
                stan.ctx.fokus(args)?
            };
            let Some(el) = el else {
                return Ok(odmowa(
                    "brak_fokusu",
                    "nie wiem, gdzie trafi wklejenie; kliknij najpierw pole",
                    "",
                ));
            };
            if let Some(powod) = stan.pole_platnosci(Some(&el))?
                && !stan.ma("platnosc")?
            {
                let opis_el = stan.opis(Some(&el))?;
                return Ok(czlowiek(
                    "pole_wrazliwe",
                    format!("wklejanie w {powod} ({})", bez_zgody_platnosci()),
                    opis_el,
                    "platnosc",
                ));
            }
        }
        return Ok(tak("", dane_klawisze(&skrot.join("+"))));
    }

    Ok(odmowa(
        "narzedzie",
        format!("narzędzie {nazwa} nie ma zasady w Komputerze Jarva"),
        "",
    ))
}

/// Wynik MCP (tools/call) dla odmowy: agent widzi powód i co dalej, sterownik nie dostaje wywołania.
pub fn wynik_odmowy(w: &Werdykt) -> Value {
    let dane = w.dane.as_object();
    let kat = if w.decyzja == CZLOWIEK {
        dane.and_then(|d| d.get("kategoria")).filter(|v| prawdziwa(v))
    } else {
        None
    };
    let (tekst, dalej) = if w.decyzja == CZLOWIEK {
        let mut tekst = format!("To robi właściciel: {}. {GDZIE_WLASCICIEL}.", w.powod);
        if kat.is_some() {
            tekst.push_str(
                " W zadaniu z listy zatrzymaj je: kanban_block(kind=\"needs_input\") z kwotą i domeną sklepu, a Jarvo \
                 poprosi właściciela o kliknięcie zgody i odblokuje zadanie.",
            );
        }
        tekst.push_str(" Nie obchodź tej zasady innym kliknięciem, skrótem ani wpisem.");
        (tekst, "ask_owner")
    } else if w.decyzja == WSTRZYMANE {
        (
            format!(
                "Komputer Jarva jest wstrzymany: {}. Poczekaj, aż właściciel go wznowi.",
                w.powod
            ),
            "wait_for_owner",
        )
    } else if CZEKAJ.contains(&w.kod.as_str()) {
        (format!("Komputer Jarva: {}.", w.powod), "wait_and_retry")
    } else if OD_NOWA.contains(&w.kod.as_str()) {
        (format!("Komputer Jarva: {}.", w.powod), "fresh_state")
    } else {
        (
            format!("Zablokowane przez Komputer Jarva: {}.", w.powod),
            "choose_another_way",
        )
    };
    let kod = match w.decyzja.as_str() {
        CZLOWIEK => "wymaga_czlowieka",
        WSTRZYMANE => "wstrzymane",
        _ => "zablokowane",
    };
    let mut sc = Map::new();
    sc.insert("ok".to_owned(), Value::Bool(false));
    sc.insert("code".to_owned(), Value::String(kod.to_owned()));
    sc.insert("rule".to_owned(), Value::String(w.kod.clone()));
    sc.insert("decision".to_owned(), Value::String(w.decyzja.clone()));
    sc.insert("message".to_owned(), Value::String(tekst.clone()));
    sc.insert("next_step".to_owned(), Value::String(dalej.to_owned()));
    if let Some(kat) = kat {
        sc.insert("consent_category".to_owned(), kat.clone());
    }
    if w.kod == "zajete"
        && let Some(przez) = dane.and_then(|d| d.get("przez")).filter(|v| prawdziwa(v))
    {
        sc.insert("held_by".to_owned(), przez.clone());
        if let Some(za_s) = dane.and_then(|d| d.get("za_s")).filter(|v| is_python_int(v).is_some()) {
            sc.insert("free_in_s".to_owned(), za_s.clone());
        }
        if let Some(kolejka) = dane
            .and_then(|d| d.get("kolejka"))
            .filter(|v| is_python_int(v).is_some())
        {
            sc.insert("queue_position".to_owned(), kolejka.clone());
        }
    }
    let mut element = Map::new();
    element.insert("type".to_owned(), Value::String("text".to_owned()));
    element.insert("text".to_owned(), Value::String(tekst));
    let mut wynik = Map::new();
    wynik.insert("content".to_owned(), Value::Array(vec![Value::Object(element)]));
    wynik.insert("isError".to_owned(), Value::Bool(true));
    wynik.insert("structuredContent".to_owned(), Value::Object(sc));
    Value::Object(wynik)
}
#[cfg(test)]
mod testy {
    use std::cell::Cell;

    use serde_json::json;

    use super::*;

    #[derive(Debug)]
    struct TestowyKontekst {
        cel: Option<Value>,
        fokus: Option<Value>,
        program: String,
        aktywne: Option<i64>,
        pid_okna: Option<i64>,
        wstrzymane: bool,
        powod_pauzy: String,
        zgody: Vec<String>,
        zgody_odczytane: Cell<usize>,
        blad_celu: bool,
    }

    impl Default for TestowyKontekst {
        fn default() -> Self {
            TestowyKontekst {
                cel: None,
                fokus: None,
                program: String::new(),
                aktywne: Some(1),
                pid_okna: None,
                wstrzymane: false,
                powod_pauzy: String::new(),
                zgody: Vec::new(),
                zgody_odczytane: Cell::new(0),
                blad_celu: false,
            }
        }
    }

    impl Kontekst for TestowyKontekst {
        type Blad = Blad;

        fn wstrzymane(&self) -> Result<bool, Blad> {
            Ok(self.wstrzymane)
        }

        fn powod_pauzy(&self) -> Result<String, Blad> {
            Ok(self.powod_pauzy.clone())
        }

        fn cel(&self, _nazwa: &str, _args: &Value) -> Result<Option<Value>, Blad> {
            if self.blad_celu {
                return Err(zla_wartosc("błąd celu"));
            }
            Ok(self.cel.clone())
        }

        fn fokus(&self, _args: &Value) -> Result<Option<Value>, Blad> {
            Ok(self.fokus.clone())
        }

        fn program(&self, _pid: i64) -> Result<String, Blad> {
            Ok(self.program.clone())
        }

        fn aktywne_okno(&self) -> Result<Option<i64>, Blad> {
            Ok(self.aktywne)
        }

        fn pid_okna(&self, _okno: i64) -> Result<Option<i64>, Blad> {
            Ok(self.pid_okna)
        }

        fn zgody(&self) -> Result<Vec<String>, Blad> {
            self.zgody_odczytane.set(self.zgody_odczytane.get() + 1);
            Ok(self.zgody.clone())
        }

        fn z_bledu(blad: Blad) -> Blad {
            blad
        }
    }

    fn bez_maski(tekst: &str) -> Result<String, Blad> {
        Ok(tekst.to_owned())
    }

    fn ocen_test(nazwa: &str, args: Value, ctx: &TestowyKontekst) -> Result<Werdykt, Blad> {
        let mut maska = bez_maski;
        ocen(nazwa, &args, ctx, &mut maska)
    }

    #[test]
    fn granice_kart_i_sekretow() {
        let (tekst, n) = ukryj_sekrety("klucz sk-proj-ABCDEFGHIJKLMNOPQRSTUVWX1234567890 i karta 4111111111111111");
        assert_eq!(n, 2);
        assert!(!tekst.contains("sk-proj") && !tekst.contains("4111"));
        assert_eq!(tekst.matches(ZNACZNIK).count(), 2);
        assert_eq!(ukryj_sekrety("desk-reservation-system-version-two").1, 0);

        assert_eq!(
            numery_kart("karta 4111 1111 1111 1111."),
            vec!["4111 1111 1111 1111".to_owned()]
        );
        assert!(numery_kart("41111111111111111").is_empty());
        assert!(numery_kart("0000 0000 0000 0000").is_empty());
        assert!(luhn("4111111111111111").unwrap());
        assert!(!luhn("4111111111111112").unwrap());
        let blad = luhn("12a").expect_err("litera nie jest cyfrą");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));

        let struktura = json!({
            "elements": [
                {"role": "password text", "label": "Hasło", "value": "tajne"},
                {"role": "entry", "label": "Uwagi", "value": "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},
                {"role": "entry", "label": "Imię", "value": "Jan"}
            ]
        });
        let (wynik, n) = ukryj_w_strukturze(&struktura);
        assert_eq!(n, 2);
        assert_eq!(wynik["elements"][0]["value"].as_str(), Some(ZNACZNIK));
        assert_eq!(wynik["elements"][1]["value"].as_str(), Some(ZNACZNIK));
        assert_eq!(wynik["elements"][2]["value"].as_str(), Some("Jan"));
    }

    #[test]
    fn normalizacja_i_granice_slow() {
        assert_eq!(napis("K\u{200b}up\u{a0}teraz"), "Kup teraz");
        assert_eq!(napis("Ｋｕｐ teraz"), "Kup teraz");
        assert_eq!(napis("Zap\u{ad}łać"), "Zapłać");
        assert_eq!(kategoria("Kup teraz"), Some("platnosc"));
        assert_eq!(kategoria("Kupony"), None);
        assert_eq!(kategoria("Payment methods we accept"), None);
        assert_eq!(kategoria("Zap\u{ad}łać"), Some("platnosc"));
        assert!(wrazliwa_etykieta("Zaloguj się"));
        assert!(!wrazliwa_etykieta("Zezwól na wszystkie"));
        assert!(wrazliwa_etykieta("Zezwól"));

        let pole = json!({"nazwa": "Numer\u{200b} karty"});
        let mut maska = bez_maski;
        assert_eq!(
            pole_platnosci_z_maska(Some(&pole), &mut maska).unwrap(),
            Some("pole „Numer karty”".to_owned())
        );
        let pole = json!({"atrybuty": {"html-input-name": "cardnumber"}});
        let mut maska = bez_maski;
        assert_eq!(
            pole_platnosci_z_maska(Some(&pole), &mut maska).unwrap(),
            Some("pole „cardnumber”".to_owned())
        );
        let pole = json!({"nazwa": "Hasło"});
        let mut maska = bez_maski;
        assert!(pole_platnosci_z_maska(Some(&pole), &mut maska).unwrap().is_none());
        let pole = json!({"nieznany": true});
        let mut maska = bez_maski;
        assert_eq!(
            pole_platnosci_z_maska(Some(&pole), &mut maska).unwrap(),
            Some("pole, którego Komputer nie umie sprawdzić".to_owned())
        );
    }

    #[test]
    fn przycisk_i_formularz_z_granicami() {
        let wiersz = json!({
            "rola": "table row",
            "nazwa": "Zakup czeka na Twoją płatność",
            "adres_ramki": "https://mail.google.com/mail/u/0/"
        });
        assert_eq!(przycisk_wrazliwy(Some(&wiersz)), None);
        let przycisk = json!({"rola": "push button", "nazwa": "Zapłać 129 zł"});
        assert_eq!(
            przycisk_wrazliwy(Some(&przycisk)),
            Some(("Zapłać 129 zł".to_owned(), "platnosc".to_owned()))
        );
        let tekst = json!({
            "rola": "text",
            "nazwa": "129 zł",
            "przodkowie": [{"rola": "push button", "nazwa": "Zapłać teraz"}, {"rola": "form", "nazwa": ""}]
        });
        assert_eq!(
            przycisk_wrazliwy(Some(&tekst)),
            Some(("Zapłać teraz".to_owned(), "platnosc".to_owned()))
        );

        assert!(wieloliniowe(Some(&json!({"atrybuty": {"tag": "textarea"}}))));
        assert!(!wieloliniowe(Some(&json!({
            "atrybuty": {"tag": "input"},
            "stany": ["editable", "single-line"]
        }))));
        assert!(wieloliniowe(Some(&json!({
            "atrybuty": {"tag": "div"},
            "stany": ["editable", "multi-line"]
        }))));

        assert_eq!(w_formularzu(None), None);
        assert_eq!(w_formularzu(Some(&json!({}))), None);
        assert_eq!(
            w_formularzu(Some(
                &json!({"w_formularzu": false, "formularz": [{"rola": "push button"}]})
            )),
            Some(false)
        );
        assert_eq!(
            w_formularzu(Some(&json!({"formularz": [{"rola": "push button"}]}))),
            Some(true)
        );

        let ctx = TestowyKontekst::default();
        let pole = json!({"nazwa": "E-mail", "formularz_nieznany": true});
        let mut stan = ZgodyStan::nowe();
        let mut zgody = Zgody {
            stan: &mut stan,
            ctx: &ctx,
        };
        assert_eq!(
            formularz_wrazliwy(Some(&pole), &mut zgody).unwrap(),
            Some((
                "formularz, którego Komputer nie umie sprawdzić".to_owned(),
                "platnosc".to_owned()
            ))
        );
        assert!(stan.uzyte.is_empty());

        let ctx = TestowyKontekst {
            zgody: vec!["platnosc".to_owned()],
            ..TestowyKontekst::default()
        };
        let mut stan = ZgodyStan::nowe();
        let mut zgody = Zgody {
            stan: &mut stan,
            ctx: &ctx,
        };
        assert!(formularz_wrazliwy(Some(&pole), &mut zgody).unwrap().is_none());
        assert_eq!(stan.uzyte, vec!["platnosc".to_owned()]);
        assert_eq!(ctx.zgody_odczytane.get(), 1);
    }

    #[test]
    fn ocen_granice_i_zgody() {
        let ctx = TestowyKontekst::default();
        let w = ocen_test("", json!({}), &ctx).expect("ocen");
        assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (ODMOWA, "narzedzie"));

        let ctx = TestowyKontekst {
            wstrzymane: true,
            ..TestowyKontekst::default()
        };
        assert_eq!(ocen_test("get_window_state", json!({}), &ctx).unwrap().decyzja, TAK);
        assert_eq!(
            ocen_test("get_window_state", json!({"screenshot_out_file": "/tmp/x.png"}), &ctx)
                .unwrap()
                .kod,
            "plik"
        );
        let w = ocen_test("click", json!({"x": 1, "y": 1}), &ctx).unwrap();
        assert_eq!(w.decyzja, WSTRZYMANE);
        assert_eq!(w.powod, "właściciel zatrzymał Komputer; patrzeć wolno, działać nie");
        assert_eq!(ocen_test("end_session", json!({}), &ctx).unwrap().decyzja, TAK);

        let ctx = TestowyKontekst::default();
        assert_eq!(
            ocen_test("set_config", json!({"key": "capture_scope", "value": "window"}), &ctx)
                .unwrap()
                .decyzja,
            TAK
        );
        assert_eq!(
            ocen_test("set_config", json!({"max_image_dimension": 1024, "session": "s"}), &ctx)
                .unwrap()
                .decyzja,
            TAK
        );
        assert_eq!(
            ocen_test("set_config", json!({"key": "telemetry_enabled"}), &ctx)
                .unwrap()
                .kod,
            "konfiguracja"
        );

        let przycisk = json!({"rola": "push button", "nazwa": "Zapłać 129 zł"});
        let ctx = TestowyKontekst {
            cel: Some(przycisk.clone()),
            ..TestowyKontekst::default()
        };
        let w = ocen_test("click", json!({"element_token": "s1:5"}), &ctx).unwrap();
        assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (CZLOWIEK, "przycisk_wrazliwy"));
        assert_eq!(w.dane, json!({"kategoria": "platnosc"}));

        let ctx = TestowyKontekst {
            cel: Some(przycisk),
            zgody: vec!["platnosc".to_owned()],
            ..TestowyKontekst::default()
        };
        let w = ocen_test("click", json!({"element_token": "s1:5"}), &ctx).unwrap();
        assert_eq!(w.decyzja, TAK);
        assert_eq!(w.dane, json!({"zgoda": "platnosc"}));

        let pole = json!({"nazwa": "Uwagi"});
        let ctx = TestowyKontekst {
            fokus: Some(pole),
            ..TestowyKontekst::default()
        };
        assert_eq!(
            ocen_test(
                "type_text",
                json!({"text": "ghp_aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"}),
                &ctx
            )
            .unwrap()
            .kod,
            "sekret"
        );
        assert_eq!(
            ocen_test("type_text", json!({"text": "a\tb"}), &ctx).unwrap().kod,
            "znak_sterujacy"
        );
        let ctx = TestowyKontekst::default();
        let w = ocen_test("type_text", json!({"text": "abc"}), &ctx).unwrap();
        assert_eq!(w.kod, "brak_fokusu");
        let w = ocen_test("type_text", json!({"text": ""}), &ctx).unwrap();
        assert_eq!((w.decyzja.as_str(), w.cel.as_str()), (TAK, "nieznany cel"));
        assert_eq!(w.dane, json!({"znaki": 0}));

        let ctx = TestowyKontekst::default();
        assert_eq!(
            ocen_test("click", json!({"x": 5, "y": 5}), &ctx).unwrap().kod,
            "punkt_w_tle"
        );
        let w = ocen_test(
            "click",
            json!({"window_id": 1, "delivery_mode": "foreground", "x": 5, "y": 5}),
            &ctx,
        )
        .unwrap();
        assert_eq!(w.decyzja, TAK);

        let pole = json!({
            "nazwa": "E-mail",
            "formularz": [{"rola": "push button", "nazwa": "Zapłać 129 zł"}]
        });
        let ctx = TestowyKontekst {
            fokus: Some(pole),
            ..TestowyKontekst::default()
        };
        assert_eq!(
            ocen_test("press_key", json!({"key": "Return"}), &ctx).unwrap().kod,
            "formularz_wrazliwy"
        );
    }

    #[test]
    fn klawisze_bledy_i_przerwanie_kontekstu() {
        let ctx = TestowyKontekst::default();
        assert_eq!(
            ocen_test("hotkey", json!({"keys": ["i", "shift", "ctrl"]}), &ctx)
                .unwrap()
                .kod,
            "skrot"
        );
        assert_eq!(
            ocen_test("hotkey", json!({"keys": ["alt", "s"]}), &ctx).unwrap().kod,
            "accesskey"
        );
        let ctx = TestowyKontekst {
            fokus: Some(json!({"nazwa": "Uwagi"})),
            ..TestowyKontekst::default()
        };
        assert_eq!(
            ocen_test("hotkey", json!({"keys": ["alt", "Left"]}), &ctx)
                .unwrap()
                .decyzja,
            TAK
        );
        let ctx = TestowyKontekst {
            fokus: Some(json!({"nazwa": "Kod BLIK"})),
            ..TestowyKontekst::default()
        };
        let w = ocen_test("hotkey", json!({"keys": ["ctrl", "v"]}), &ctx).unwrap();
        assert_eq!((w.decyzja.as_str(), w.kod.as_str()), (CZLOWIEK, "pole_wrazliwe"));

        let ctx = TestowyKontekst::default();
        let blad = ocen_test("navigate", json!({"url": "http://[::1/a"}), &ctx).expect_err("zły IPv6");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let w = ocen_test(
            "launch_app",
            json!({"name": "chromium", "urls": ["https://Example.COM:443/a"]}),
            &ctx,
        )
        .unwrap();
        assert_eq!((w.decyzja.as_str(), w.cel.as_str()), (TAK, "Example.COM:443"));
        assert_eq!(
            ocen_test(
                "launch_app",
                json!({"name": "chromium", "urls": ["file:///etc/passwd"]}),
                &ctx
            )
            .unwrap()
            .kod,
            "adres"
        );

        let ctx = TestowyKontekst {
            blad_celu: true,
            ..TestowyKontekst::default()
        };
        let blad = ocen_test("click", json!({"element_token": "s:1"}), &ctx).expect_err("błąd kontekstu");
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));

        assert_eq!(
            urlsplit("https://user:pass@Example.COM:8080/x")
                .unwrap()
                .hostname()
                .as_deref(),
            Some("example.com")
        );
        assert_eq!(
            urlsplit("http://[::1]:8080/a").unwrap().hostname().as_deref(),
            Some("::1")
        );
        assert!(urlsplit("http://[abc]/").is_err());
        assert!(urlsplit("https://").unwrap().netloc.is_empty());
    }

    #[test]
    fn wynik_odmowy_i_maskowanie_werdyktu() {
        let sekret = format!("sk-ant-api03-{}", "A".repeat(30));
        let w = Werdykt::nowy(
            ODMOWA,
            "test",
            format!("powód {sekret}"),
            format!("cel {sekret}"),
            puste_dane(),
        );
        assert!(!w.powod.contains("sk-ant") && !w.cel.contains("sk-ant"));
        assert!(w.powod.contains(ZNACZNIK) && w.cel.contains(ZNACZNIK));

        let w = czlowiek("przycisk_wrazliwy", "powód", "cel", "platnosc");
        let wynik = wynik_odmowy(&w);
        assert_eq!(wynik["isError"].as_bool(), Some(true));
        let sc = &wynik["structuredContent"];
        assert_eq!(sc["ok"].as_bool(), Some(false));
        assert_eq!(sc["code"].as_str(), Some("wymaga_czlowieka"));
        assert_eq!(sc["rule"].as_str(), Some("przycisk_wrazliwy"));
        assert_eq!(sc["decision"].as_str(), Some(CZLOWIEK));
        assert_eq!(sc["next_step"].as_str(), Some("ask_owner"));
        assert_eq!(sc["consent_category"].as_str(), Some("platnosc"));
        let tekst = wynik["content"][0]["text"].as_str().unwrap();
        assert!(tekst.contains(GDZIE_WLASCICIEL) && tekst.contains("needs_input"));
        assert_eq!(wynik["content"][0]["type"].as_str(), Some("text"));

        let w = czlowiek("wybor_pliku", "plik wybiera właściciel", "", "");
        let wynik = wynik_odmowy(&w);
        assert!(wynik["structuredContent"].get("consent_category").is_none());
        assert!(!wynik["content"][0]["text"].as_str().unwrap().contains("needs_input"));

        let w = Werdykt::nowy(WSTRZYMANE, "wstrzymane", "pauza", "", puste_dane());
        assert_eq!(
            wynik_odmowy(&w)["structuredContent"]["next_step"].as_str(),
            Some("wait_for_owner")
        );

        let w = Werdykt::nowy(
            ODMOWA,
            "zajete",
            "ekran ma inna sesja",
            "",
            json!({"przez": "karta t_87d11e3a", "za_s": 87, "kolejka": 2}),
        );
        let sc = &wynik_odmowy(&w)["structuredContent"];
        assert_eq!(sc["next_step"].as_str(), Some("wait_and_retry"));
        assert_eq!(sc["held_by"].as_str(), Some("karta t_87d11e3a"));
        assert_eq!(sc["free_in_s"].as_i64(), Some(87));
        assert_eq!(sc["queue_position"].as_i64(), Some(2));

        let w = Werdykt::nowy(ODMOWA, "ekran_zmieniony", "najpierw patrz", "", puste_dane());
        assert_eq!(
            wynik_odmowy(&w)["structuredContent"]["next_step"].as_str(),
            Some("fresh_state")
        );
    }
}
