use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use jarvo_fundament::json::wartosc_cyfry;
use jarvo_fundament::system::py_split;
use regex::Regex;

pub(crate) const WERSJA: &str = "0.21.0";
pub(crate) const APLIKACJA: &str = "Chromium";
pub(crate) const MAKS_ELEMENTOW: usize = 2000;
pub(crate) const MAKS_PRZEJSCIE: usize = 5000;
pub(crate) const CISZA: f64 = 0.2;
pub(crate) const CZEKANIE_MAKS: f64 = 2.5;
pub(crate) const CZEKANIE_BEZ_ZMIAN: f64 = 0.5;
pub(crate) const CZEKANIE_SIECI_MAKS: f64 = 8.0;
pub(crate) const TYPY_SIECI: &[&str] = &["Fetch", "XHR", "Document"];
pub(crate) static NAZWA_KARTY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^[a-z0-9][a-z0-9_-]{0,63}$").expect("wzór nazwy karty"));
pub(crate) static DOMENA_HASLA: LazyLock<FancyRegex> = LazyLock::new(|| {
    FancyRegex::new(r"^(?=.{1,253}$)[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?(?:\.[a-z0-9](?:[a-z0-9-]{0,61}[a-z0-9])?)*$")
        .expect("wzór domeny hasła")
});
pub(crate) const NAZWY_URZADZEN: &[&str] = &[
    "con", "prn", "aux", "nul", "com0", "com1", "com2", "com3", "com4", "com5", "com6", "com7", "com8", "com9", "lpt0",
    "lpt1", "lpt2", "lpt3", "lpt4", "lpt5", "lpt6", "lpt7", "lpt8", "lpt9",
];
pub(crate) const DRUGI_POZIOM_DOMENY: &[&str] = &["co", "com", "org", "net", "gov", "edu", "ac", "info", "biz"];
pub(crate) const WSPOLNE_HOSTINGI: &[&str] = &[
    "github.io",
    "gitlab.io",
    "pages.dev",
    "vercel.app",
    "netlify.app",
    "herokuapp.com",
    "appspot.com",
    "onrender.com",
    "fly.dev",
    "web.app",
    "firebaseapp.com",
    "azurewebsites.net",
    "amazonaws.com",
    "wordpress.com",
    "blogspot.com",
    "notion.site",
    "repl.co",
];
pub(crate) static STARE_HASLO: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)\b(?:current|old|existing|previous)\b|obecne|stare|aktualne|dotychczasowe")
        .expect("wzór starego hasła")
});
pub(crate) const ZNAKI_HASLA: &[&str] = &[
    "abcdefghijkmnopqrstuvwxyz",
    "ABCDEFGHJKLMNPQRSTUVWXYZ",
    "23456789",
    "!#%+=?@_-",
];
pub(crate) const DLUGOSC_HASLA: usize = 20;
pub(crate) const ROLA_HASLA: &str = "password text";
type WzorPola = (&'static str, LazyLock<Regex>, LazyLock<Regex>);
pub(crate) static POLA_KARTY: [WzorPola; 4] = [
    (
        "numer",
        LazyLock::new(|| Regex::new(r"^cc-number$").expect("wzór autocomplete numeru karty")),
        LazyLock::new(|| {
            Regex::new(r"(?i)card.?number|cardnumber|numer.?karty|kartennummer").expect("wzór pola numeru karty")
        }),
    ),
    (
        "waznosc",
        LazyLock::new(|| Regex::new(r"^cc-exp$").expect("wzór autocomplete ważności karty")),
        LazyLock::new(|| {
            Regex::new(r"(?i)expir|exp.?date|cardexpiry|wa[żz]no|mm ?/ ?(yy|rr)").expect("wzór pola ważności karty")
        }),
    ),
    (
        "cvc",
        LazyLock::new(|| Regex::new(r"^cc-csc$").expect("wzór autocomplete CVC")),
        LazyLock::new(|| {
            Regex::new(r"(?i)\bcvc|\bcvv|\bcsc\b|security.?code|kod.?(bezpiecze|cvc|cvv)").expect("wzór pola CVC")
        }),
    ),
    (
        "imie",
        LazyLock::new(|| Regex::new(r"^cc-name$").expect("wzór autocomplete imienia")),
        LazyLock::new(|| {
            Regex::new(r"(?i)card.?holder|name.?on.?card|billing.?name|w[łl]a[śs]ciciel").expect("wzór pola imienia")
        }),
    ),
];
pub(crate) static WZOR_3DS: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)transaction verification|purchase authentication|one[- ]?time pass(?:code|word)|\b3-?d ?secure\b|verified by visa|visa secure|mastercard (?:identity|id) check|securecode",
    )
    .expect("wzór 3-D Secure")
});
pub(crate) const GMAIL: &str = "https://mail.google.com/";
pub(crate) const RADA_3DS: &str = concat!(
    "Bank wymaga 3-D Secure. Przy kodzie e-mail użyj przygotowanego okna Gmail w Komputerze, ",
    "bez telefonu. Dla SolCard sprawdź najnowszy mail „Transaction Confirmation” dla tej transakcji ",
    "i wpisz kod w oknie banku w ciągu 2 minut. Nie podawaj kodu w rozmowie."
);
pub(crate) const STAN_WAZNY: f64 = 2.0;
pub(crate) const PARAGON_WIERSZE: usize = 10;
pub(crate) const STANY_PARAGONU: &[&str] = &["checked", "pressed", "expanded", "selected", "disabled"];
pub(crate) const MAKS_KROKOW: usize = 20;
pub(crate) const CZAS_PACZKI: f64 = 60.0;
pub(crate) const CZEKANIE_WARUNKU: f64 = 10.0;
pub(crate) const CZEKANIE_WARUNKU_MAKS: f64 = 30.0;
pub(crate) const CO_ILE_WARUNEK: f64 = 0.2;
pub(crate) const CZAS_SZUKANIA: f64 = 3.0;
pub(crate) const CZAS_SZUKANIA_MAKS: f64 = 10.0;
pub(crate) const CZAS_NAWIGACJI: f64 = 15.0;
pub(crate) const OBSERWACJA_MAKS: usize = 250;
pub(crate) const KANDYDACI: usize = 5;
pub(crate) const KROKI_PACZKI: &[&str] = &[
    "click",
    "double_click",
    "right_click",
    "type_text",
    "press_key",
    "hotkey",
    "set_value",
    "scroll",
    "drag",
    "navigate",
    "fill_card",
    "fill_password",
];
pub(crate) const ALIASY_KROKOW: &[(&str, &str)] = &[
    ("type", "type_text"),
    ("key", "press_key"),
    ("press", "press_key"),
    ("keypress", "press_key"),
    ("set", "set_value"),
    ("goto", "navigate"),
];
/// Role pól daty i godziny Chrome: nie są polem tekstowym w zasadach, ale mają wartość do pokazania.
pub(crate) const POLA_CZASU: &[&str] = &["date", "datetime", "inputtime"];
pub(crate) const POLA_KROKU: &[&str] = &["tool", "args", "wait_for", "timeout_ms"];
pub(crate) const ROLE_CELU: &[(&str, &[&str])] = &[
    ("button", &["push button", "toggle button"]),
    ("link", &["link"]),
    ("textfield", &["entry", "password text"]),
    ("textbox", &["entry", "password text"]),
    ("input", &["entry", "password text"]),
    ("checkbox", &["check box"]),
    ("radio", &["radio button"]),
    ("combobox", &["combo box"]),
    ("select", &["combo box", "list box"]),
    ("menuitem", &["menu item", "check menu item", "radio menu item"]),
    ("tab", &["page tab"]),
    ("heading", &["heading"]),
    ("dialog", &["dialog", "alert"]),
];
pub(crate) const EDYTOWALNE: &[&str] = &["entry", "password text", "combo box", "spin button"];
pub(crate) const MAKS_RAMEK: usize = 20;
pub(crate) const MAKS_MIGAWEK: usize = 32;
pub(crate) const MAKS_NAPIS: usize = 300;
pub(crate) const CZAS_WEJSCIA: f64 = 10.0;
pub(crate) const CZAS_RUCHU: f64 = 0.3;
pub(crate) const CZAS_FOKUSU: f64 = 10.0;
pub(crate) const PODGLAD_JAKOSC: usize = 60;
pub(crate) const PODGLAD_MAKS: usize = 1280;
pub(crate) const PODGLAD_KLATKI: usize = 3;
pub(crate) const PODGLAD_KLATKI_MAKS: usize = 15;
pub(crate) const PODGLAD_RUCH: f64 = 2.0;
pub(crate) const PODGLAD_SPOKOJ: f64 = 3.0;
pub(crate) const PODNIESIENIA: usize = 3;
pub(crate) const PODGLAD_BEZCZYNNOSC: f64 = 20.0;
pub(crate) const PUSTE_ADRESY: &[&str] = &["", "about:blank"];
pub(crate) const CZAS_POSTOJU: f64 = 5.0;
pub(crate) const CZAS_PRZYGOTOWANIA: f64 = 15.0;
pub(crate) const CZAS_NOWEJ_KARTY: f64 = 30.0;
pub(crate) const MAKS_WOLNYCH: usize = 2;
pub(crate) const MAKS_KART_PRZYWRACANYCH: usize = 8;
pub(crate) const MAKS_TEKST_WLASCICIELA: usize = 4000;
pub(crate) const MAKS_PLIKOW: usize = 10;
pub(crate) static DOMENA_TESTOWA: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(?i)^https://(?:(?:[a-z0-9-]+\.)*jarvo\.test|jarvo-platnosci\.test|jarvo-bank\.test)(?::\d+)?/")
        .expect("wzór domeny testowej")
});
pub(crate) const WZORCE_TESTOWE: &[&str] = &[
    "https://*.jarvo.test/*",
    "https://jarvo.test/*",
    "https://jarvo-platnosci.test/*",
    "https://jarvo-bank.test/*",
];
pub(crate) const SCHEMATY_ZAKAZANE: &[&str] = &[
    "file:",
    "chrome:",
    "chrome-untrusted:",
    "devtools:",
    "view-source:",
    "chrome-extension:",
    "chrome-search:",
    "edge:",
];
pub(crate) const INSTRUKCJE: &str = concat!(
    "Przeglądarka Jarva (Chromium) sterowana przez CDP: okno to karta przeglądarki, elementy z drzewa ",
    "dostępności strony (najpierw okna i banery, potem to, co widać, na końcu elementy poza ekranem). ",
    "Klikaj elementem (element_token z get_window_state). Wynik działania ma paragon (effect confirmed albo ",
    "suspected_noop). Adres strony: navigate z adresem http(s) (albo klik w element „Pasek adresu ",
    "i wyszukiwania”, numer 0, i type z adresem zakończonym nową linią). Kilka działań naraz: run_steps ",
    "(do 20 kroków, cel numerem albo napisem, każdy krok oceniają twarde zasady, paczka staje na pierwszej ",
    "odmowie); czekanie na tekst albo adres: wait_for (do 30 s)."
);
pub(crate) const PASEK: &str = "Pasek adresu i wyszukiwania";
pub(crate) const WYSZUKIWARKA: &str = "https://www.google.com/search?q=";

pub(crate) const ROLE: &[(&str, &str)] = &[
    ("rootwebarea", "document web"),
    ("webarea", "document web"),
    ("button", "push button"),
    ("popupbutton", "push button"),
    ("togglebutton", "toggle button"),
    ("link", "link"),
    ("textbox", "entry"),
    ("searchbox", "entry"),
    ("textfield", "entry"),
    ("textfieldwithcombobox", "combo box"),
    ("combobox", "combo box"),
    ("combo box select", "combo box"),
    ("listbox", "list box"),
    ("option", "list item"),
    ("listboxoption", "list item"),
    ("menulistoption", "list item"),
    ("menulistpopup", "menu"),
    ("checkbox", "check box"),
    ("radio", "radio button"),
    ("radiobutton", "radio button"),
    ("switch", "toggle button"),
    ("slider", "slider"),
    ("spinbutton", "spin button"),
    ("menuitem", "menu item"),
    ("menuitemcheckbox", "check menu item"),
    ("menuitemradio", "radio menu item"),
    ("menu", "menu"),
    ("menubar", "menu bar"),
    ("tab", "page tab"),
    ("tablist", "page tab list"),
    ("tabpanel", "panel"),
    ("form", "form"),
    ("dialog", "dialog"),
    ("alertdialog", "alert"),
    ("alert", "alert"),
    ("heading", "heading"),
    ("paragraph", "paragraph"),
    ("img", "image"),
    ("image", "image"),
    ("figure", "image"),
    ("iframe", "internal frame"),
    ("iframepresentational", "internal frame"),
    ("table", "table"),
    ("grid", "table"),
    ("treegrid", "tree table"),
    ("row", "table row"),
    ("cell", "table cell"),
    ("gridcell", "table cell"),
    ("columnheader", "table column header"),
    ("rowheader", "table row header"),
    ("list", "list"),
    ("listitem", "list item"),
    ("tree", "tree"),
    ("treeitem", "tree item"),
    ("navigation", "landmark"),
    ("main", "landmark"),
    ("banner", "landmark"),
    ("contentinfo", "landmark"),
    ("complementary", "landmark"),
    ("region", "landmark"),
    ("search", "landmark"),
    ("article", "article"),
    ("blockquote", "block quote"),
    ("progressindicator", "progress bar"),
    ("meter", "level bar"),
    ("statictext", "static"),
    ("labeltext", "label"),
    ("status", "status bar"),
    ("tooltip", "tool tip"),
    ("separator", "separator"),
    ("toolbar", "tool bar"),
    ("group", "panel"),
    ("definition", "definition"),
    ("term", "description term"),
    ("code", "static"),
    ("math", "math"),
];
pub(crate) const POMIJANE: &[&str] = &[
    "generic",
    "none",
    "presentation",
    "inlinetextbox",
    "linebreak",
    "labeltext",
    "ignored",
    "genericcontainer",
    "section",
    "div",
    "span",
    "unknown",
    "abbr",
    "time",
    "mark",
    "strong",
    "emphasis",
    "subscript",
    "superscript",
    "insertion",
    "deletion",
    "ruby",
];
pub(crate) const INTERAKTYWNE: &[&str] = &[
    "push button",
    "toggle button",
    "link",
    "entry",
    "password text",
    "combo box",
    "list box",
    "list item",
    "check box",
    "radio button",
    "slider",
    "spin button",
    "menu item",
    "check menu item",
    "radio menu item",
    "page tab",
    "tree item",
];
pub(crate) const TEKSTOWE: &[&str] = &[
    "paragraph",
    "heading",
    "table cell",
    "table column header",
    "table row header",
    "list item",
    "label",
    "block quote",
    "description term",
    "definition",
    "status bar",
    "tool tip",
    "alert",
    "article",
];

pub(crate) const KLAWISZE: &[(&str, (&str, &str, i64, Option<&str>))] = &[
    ("return", ("Enter", "Enter", 13, Some("\r"))),
    ("enter", ("Enter", "Enter", 13, Some("\r"))),
    ("kp_enter", ("Enter", "NumpadEnter", 13, Some("\r"))),
    ("tab", ("Tab", "Tab", 9, None)),
    ("escape", ("Escape", "Escape", 27, None)),
    ("esc", ("Escape", "Escape", 27, None)),
    ("backspace", ("Backspace", "Backspace", 8, None)),
    ("delete", ("Delete", "Delete", 46, None)),
    ("space", (" ", "Space", 32, Some(" "))),
    ("kp_space", (" ", "Space", 32, Some(" "))),
    ("arrowup", ("ArrowUp", "ArrowUp", 38, None)),
    ("arrowdown", ("ArrowDown", "ArrowDown", 40, None)),
    ("arrowleft", ("ArrowLeft", "ArrowLeft", 37, None)),
    ("arrowright", ("ArrowRight", "ArrowRight", 39, None)),
    ("up", ("ArrowUp", "ArrowUp", 38, None)),
    ("down", ("ArrowDown", "ArrowDown", 40, None)),
    ("left", ("ArrowLeft", "ArrowLeft", 37, None)),
    ("right", ("ArrowRight", "ArrowRight", 39, None)),
    ("home", ("Home", "Home", 36, None)),
    ("end", ("End", "End", 35, None)),
    ("page_up", ("PageUp", "PageUp", 33, None)),
    ("pageup", ("PageUp", "PageUp", 33, None)),
    ("prior", ("PageUp", "PageUp", 33, None)),
    ("page_down", ("PageDown", "PageDown", 34, None)),
    ("pagedown", ("PageDown", "PageDown", 34, None)),
    ("next", ("PageDown", "PageDown", 34, None)),
    ("insert", ("Insert", "Insert", 45, None)),
    ("f1", ("F1", "F1", 112, None)),
    ("f2", ("F2", "F2", 113, None)),
    ("f3", ("F3", "F3", 114, None)),
    ("f4", ("F4", "F4", 115, None)),
    ("f5", ("F5", "F5", 116, None)),
    ("f6", ("F6", "F6", 117, None)),
    ("f7", ("F7", "F7", 118, None)),
    ("f8", ("F8", "F8", 119, None)),
    ("f9", ("F9", "F9", 120, None)),
    ("f10", ("F10", "F10", 121, None)),
    ("f11", ("F11", "F11", 122, None)),
    ("f12", ("F12", "F12", 123, None)),
];
pub(crate) const AKTYWUJACE: &[&str] = &["return", "enter", "kp_enter", "iso_enter", "space", "kp_space", " "];
pub(crate) const DZIALANIA_AGENTA: &[&str] = &[
    "click",
    "double_click",
    "right_click",
    "drag",
    "scroll",
    "type_text",
    "press_key",
    "hotkey",
    "set_value",
    "navigate",
    "fill_card",
    "fill_password",
];
pub(crate) const OKNOWE: &[&str] = &[
    "click",
    "double_click",
    "right_click",
    "drag",
    "scroll",
    "type_text",
    "press_key",
    "hotkey",
    "set_value",
    "navigate",
    "fill_card",
    "fill_password",
    "get_window_state",
    "wait_for",
    "run_steps",
    "get_desktop_state",
    "bring_to_front",
    "get_screen_size",
];
pub(crate) const CUDZE_OKNO: &str = concat!(
    "to okno przeglądarki należy do innego zadania agenta (inna rozmowa albo karta kanbana) i z niego nie ",
    "korzystasz; Twoje okna pokazuje list_windows, a capture (get_window_state) bez window_id patrzy na ",
    "Twoje okno"
);
pub(crate) const MODYFIKATORY: &[(&str, (i64, &str, &str, i64))] = &[
    ("alt", (1, "Alt", "AltLeft", 18)),
    ("option", (1, "Alt", "AltLeft", 18)),
    ("ctrl", (2, "Control", "ControlLeft", 17)),
    ("control", (2, "Control", "ControlLeft", 17)),
    ("cmd", (4, "Meta", "MetaLeft", 91)),
    ("command", (4, "Meta", "MetaLeft", 91)),
    ("meta", (4, "Meta", "MetaLeft", 91)),
    ("super", (4, "Meta", "MetaLeft", 91)),
    ("win", (4, "Meta", "MetaLeft", 91)),
    ("shift", (8, "Shift", "ShiftLeft", 16)),
];
pub(crate) const UPRAWNIENIA_ODMOWA: &[&str] = &[
    "geolocation",
    "notifications",
    "camera",
    "microphone",
    "clipboard-read",
    "clipboard-write",
    "display-capture",
    "midi",
    "idle-detection",
    "window-management",
    "local-fonts",
    "accelerometer",
    "gyroscope",
    "magnetometer",
    "ambient-light-sensor",
    "background-sync",
    "payment-handler",
    "nfc",
    "screen-wake-lock",
    "storage-access",
    "keyboard-lock",
    "pointer-lock",
    "captured-surface-control",
    "speaker-selection",
];

/// Część pola daty albo godziny (dzień, minuta) leży w wewnętrznym drzewie przeglądarki pola `input`: jej nazwa, rodzaj
/// i formularz są cechami całego pola.
pub(crate) const JS_OPIS: &str = r#"function(){
  const g = this.getRootNode && this.getRootNode().host, e = g && g.tagName === 'INPUT' ? g : this, t = (e.tagName || '').toLowerCase(), a = n => (e.getAttribute && e.getAttribute(n)) || '';
  const f = e.form || (e.closest && e.closest('form'));
  return {tag: t, typ: (a('type') || (t === 'input' ? 'text' : '')).toLowerCase(), nazwa: a('name'),
    autocomplete: a('autocomplete'), placeholder: a('placeholder'), edytowalny: !!e.isContentEditable,
    wieloliniowy: t === 'textarea' || (!!e.isContentEditable && t !== 'input'), plik: t === 'input' && a('type').toLowerCase() === 'file',
    formularz: !!f, wartosc: ('value' in e && t !== 'button') ? String(e.value).slice(0, 200) : null,
    tekst: t === 'label' ? String(e.innerText || '').slice(0, 300) : '',
    adres: String((e.ownerDocument && e.ownerDocument.URL) || '').split(/[?#]/)[0].slice(0, 300)};
}"#;
pub(crate) const JS_FORMULARZ: &str = "function(){ const g = this.getRootNode && this.getRootNode().host, e = g && g.tagName === 'INPUT' ? g : this; return e.form || (e.closest && e.closest('form')) || null; }";
pub(crate) const JS_FOKUS: &str = r#"function(){
  let e = document.activeElement;
  for (let i = 0; i < 32 && e && e.shadowRoot && e.shadowRoot.activeElement; i++) e = e.shadowRoot.activeElement;
  if (!e || e === document.body || e === document.documentElement) return null;
  return e;
}"#;
/// Trafienie w część pola daty przeglądarka oddaje jako całe pole `input`, więc ono też jest tą częścią.
pub(crate) const JS_ZAWIERA: &str = r#"function(h){ const g = this.getRootNode && this.getRootNode().host;
  for (let n = h && h.element && !h.nodeType ? h.element : h, i = 0; n && i < 4096; i++) {
  if (n === this || (i === 0 && n === g && n.tagName === 'INPUT')) return true; n = n.parentNode || (n.host || null); } return false; }"#;
pub(crate) const JS_ZAWIERA_Z_ETYKIETA: &str = r#"function(h){ const cele = [this], g = this.getRootNode && this.getRootNode().host;
  if (this.type === 'radio' || this.type === 'checkbox') cele.push(...Array.from(this.labels || []));
  for (let n = h && h.element && !h.nodeType ? h.element : h, i = 0; n && i < 4096; i++) {
    if (cele.includes(n) || (i === 0 && n === g && n.tagName === 'INPUT')) return true; n = n.parentNode || (n.host || null); } return false; }"#;
pub(crate) const JS_ETYKIETA: &str = r#"function(){ if (this.type !== 'radio' && this.type !== 'checkbox') return null;
  for (const e of Array.from(this.labels || [])) { const r = e.getBoundingClientRect();
    if (r.width >= 1 && r.height >= 1) return e; }
  return null; }"#;
/// Pole daty albo godziny; dla jego części (dzień, minuta) także jej wartość i zakres.
pub(crate) const JS_POLE_CZASU: &str = r#"function(){
  const g = this.getRootNode && this.getRootNode().host, czesc = !!g && g.tagName === 'INPUT', e = czesc ? g : this;
  if (e.tagName !== 'INPUT' || !['date', 'time', 'datetime-local', 'month', 'week'].includes(e.type)) return null;
  const n = k => { const v = parseInt(this.getAttribute('aria-value' + k), 10); return Number.isFinite(v) ? v : null; };
  return {czesc, typ: e.type, min: n('min'), max: n('max'), teraz: n('now'), tekst: czesc ? String(this.textContent || '').trim() : ''};
}"#;
/// Na części pola daty ustawia całe pole; wartość w złym zapisie nie czyści tego, co w nim było.
pub(crate) const JS_WARTOSC: &str = r#"function(v){
  const g = this.getRootNode && this.getRootNode().host, e = g && g.tagName === 'INPUT' ? g : this, t = (e.tagName || '').toLowerCase();
  if (t === 'select') {
    const o = [...e.options].find(o => o.value === v || o.text.trim() === String(v).trim());
    if (!o) return {ok: false, powod: 'nie ma takiej opcji'};
    e.value = o.value;
  } else if ('value' in e && t !== 'button') {
    const d = Object.getOwnPropertyDescriptor(Object.getPrototypeOf(e), 'value'), byla = e.value;
    const daj = w => { if (d && d.set) d.set.call(e, w); else e.value = w; };
    daj(v);
    const zapis = t === 'input' && {date: 'RRRR-MM-DD', time: 'GG:MM', 'datetime-local': 'RRRR-MM-DDTGG:MM', month: 'RRRR-MM', week: 'RRRR-Wnn'}[e.type];
    if (zapis && v && !e.value) { daj(byla); return {ok: false, powod: 'pole przyjmuje tylko całą wartość w zapisie ' + zapis}; }
  } else return {ok: false, powod: 'element bez wartości'};
  e.dispatchEvent(new Event('input', {bubbles: true})); e.dispatchEvent(new Event('change', {bubbles: true}));
  return {ok: true, lista: t === 'select', wartosc: t === 'select' ? e.options[e.selectedIndex].text : String(e.value).slice(0, 200)};
}"#;
pub(crate) const JS_WARTOSC_FOKUSU: &str = r#"function(){ const e = this; return ('value' in e) ? String(e.value).slice(-400)
  : (e.isContentEditable ? String(e.innerText).slice(-400) : null); }"#;
/// Treść i stan elementu do dowodu skutku; etykieta oddaje stan swojego pola, element usunięty ze strony nic.
pub(crate) const JS_POLE: &str = r#"function(){
  const g = this.getRootNode && this.getRootNode().host;
  const e = g && g.tagName === 'INPUT' ? g : this.tagName === 'LABEL' && this.control ? this.control : this;
  if (!e.isConnected || !e.getAttribute) return null;
  const t = (e.tagName || '').toLowerCase(), typ = String(e.type || '').toLowerCase();
  const w = {wartosc: null, co: null, stan: null,
    tajne: typ === 'password' || /^(cc-|one-time-code)/.test(String(e.getAttribute('autocomplete') || ''))};
  if (t === 'input' && (typ === 'checkbox' || typ === 'radio')) {
    w.co = typ === 'radio' ? 'radio' : 'checked'; w.stan = e.checked;
    return w;
  }
  for (const n of ['checked', 'pressed', 'selected', 'expanded']) {
    const v = e.getAttribute('aria-' + n);
    if (v === 'true' || v === 'false') { w.co = n; w.stan = v === 'true'; break; }
  }
  if (t === 'select') w.wartosc = e.selectedIndex < 0 ? '' : e.options[e.selectedIndex].text;
  else if (t === 'textarea' || (t === 'input' && !['button', 'submit', 'reset', 'image'].includes(typ))) w.wartosc = String(e.value);
  else if (e.isContentEditable) w.wartosc = String(e.innerText);
  return w;
}"#;
/// Zaznacza niepustą zawartość pola hasła, żeby wpisany tekst ją zastąpił; w innych polach nic nie robi.
pub(crate) const JS_ZAZNACZ_HASLO: &str = r#"function(){
  if (String(this.type || '').toLowerCase() !== 'password' || !this.value) return false;
  this.select();
  return true;
}"#;
/// Komunikat strony, że login, hasło albo kod jest zły (PL i EN), w obu kolejnościach słów.
pub(crate) const WZORZEC_ZLEGO_LOGOWANIA: &str = concat!(
    r"(login|has[łl][oa]|password|passcode|kod|code|e-?mail|username|credentials)[^.!?]{0,60}",
    r"(nieprawid[łl]ow|niepoprawn|b[łl][ęe]dn|incorrect|invalid|wrong|not match)",
    r"|(nieprawid[łl]ow|niepoprawn|b[łl][ęe]dn|incorrect|invalid|wrong)[^.!?]{0,40}",
    r"(login|has[łl][oa]|password|passcode|kod|code|e-?mail|username|credentials)"
);
pub(crate) const JS_CECHY_HASLA: &str = r#"function(){
  const e = this, a = n => (e.getAttribute && e.getAttribute(n)) || '';
  const ml = parseInt(a('maxlength'), 10), mnl = parseInt(a('minlength'), 10);
  const s = getComputedStyle(e), r = e.getBoundingClientRect();
  return {
    autocomplete: a('autocomplete').toLowerCase(),
    name: a('name'),
    placeholder: a('placeholder'),
    id: a('id'),
    minlength: Number.isFinite(mnl) && mnl > 0 ? mnl : null,
    maxlength: Number.isFinite(ml) && ml > 0 ? ml : null,
    pattern: a('pattern') || '',
    disabled: !!e.disabled,
    readonly: !!e.readOnly,
    widoczne: s.visibility !== 'hidden' && s.display !== 'none' && parseFloat(s.opacity || '1') > 0.05
              && r.width > 1 && r.height > 1,
  };
}"#;
pub(crate) const JS_PASUJE_WZORZEC: &str = r#"function(v){
  const p = this.getAttribute && this.getAttribute('pattern');
  if (!p) return true;
  try { return new RegExp('^(?:' + p + ')$', 'u').test(v); } catch (_) {
    try { return new RegExp('^(?:' + p + ')$').test(v); } catch (_) { return true; }
  }
}"#;
pub(crate) const JS_NA_SRODEK: &str =
    "function(){ this.scrollIntoView({block: 'center', inline: 'center', behavior: 'instant'}); }";
pub(crate) const JS_ZASLONA: &str = r#"function(){ const e = this.nodeType === 1 ? this : (this.element || this.parentElement);
  return e ? {tag: (e.tagName || '').toLowerCase(), tekst: String(e.innerText || '').slice(0, 200)} : null; }"#;
pub(crate) const JS_CISZA: &str = r#"function(zeruj){
  let s = globalThis.__jarvoCisza;
  if (!s || s.d !== document) {
    s = globalThis.__jarvoCisza = {d: document, t: performance.now(), n: 0, nowy: true};
    new MutationObserver(m => { s.t = performance.now(); s.n += m.length; }).observe(document,
      {subtree: true, childList: true, attributes: true, characterData: true});
  }
  const w = {cisza: performance.now() - s.t, n: s.n, nowy: s.nowy, stan: document.readyState};
  s.nowy = false;
  if (zeruj) s.n = 0;
  return w;
}"#;
pub(crate) const JS_JEST_TEKST: &str = r#"function(t){
  const n = s => String(s || '').toLowerCase().replace(/\s+/g, ' ').trim();
  const b = document.body;
  return b ? n(b.innerText).includes(n(t)) : false;
}"#;
pub(crate) const JS_JEST_WZORZEC: &str = r#"function(w){
  const b = document.body;
  return b ? new RegExp(w, 'i').test(String(b.innerText || '').replace(/\s+/g, ' ')) : false;
}"#;

pub(crate) const KOLOR_MASKI_HASLA: (u8, u8, u8) = (32, 32, 32);
pub(crate) const POWOD_ZRZUTU_HASLA: &str = concat!(
    "Zrzut ekranu pominięty, ponieważ na stronie może być widoczne hasło z sejfu ",
    "i nie udało się ustalić prostokąta pola do zamazania."
);
pub(crate) const JS_JAWNE_HASLA: &str = r#"(hasla) => {
  const wynik = {prostokaty: [], niepewne: false};
  if (!Array.isArray(hasla) || !hasla.length) return wynik;
  const odw = new Set();
  const sprawdz = (root) => {
    if (!root || odw.has(root)) return;
    odw.add(root);
    const lista = root.querySelectorAll ? root.querySelectorAll('*') : [];
    for (const el of lista) {
      if (el.shadowRoot) sprawdz(el.shadowRoot);
      const tag = (el.tagName || '').toUpperCase();
      const jestInput = tag === 'INPUT';
      if (!(jestInput || tag === 'TEXTAREA' || el.isContentEditable)) continue;
      if (jestInput) {
        const typ = (el.type || 'text').toLowerCase();
        if (typ === 'password' || typ === 'hidden') continue;
      }
      const val = (jestInput || tag === 'TEXTAREA') ? String(el.value || '')
        : String(el.innerText || el.textContent || '');
      if (!val || !hasla.some((h) => h && val.includes(h))) continue;
      const st = getComputedStyle(el);
      if (st.display === 'none' || st.visibility === 'hidden' || parseFloat(st.opacity) === 0) continue;
      const sec = (st.webkitTextSecurity || st.getPropertyValue('-webkit-text-security') || '').toLowerCase();
      if (sec === 'disc' || sec === 'circle' || sec === 'square') continue;
      const r = el.getBoundingClientRect();
      if (!r || !isFinite(r.left) || !isFinite(r.top) || !isFinite(r.width) || !isFinite(r.height)) {
        wynik.niepewne = true;
        continue;
      }
      if (r.width <= 0 || r.height <= 0) {
        if (el.offsetWidth > 0 || el.offsetHeight > 0) wynik.niepewne = true;
        continue;
      }
      wynik.prostokaty.push([r.left, r.top, r.width, r.height]);
    }
  };
  sprawdz(document);
  return wynik;
}"#;
pub(crate) const UKRYTA_KARTA: &str = "•••• (karta)";
pub(crate) const UKRYTE_HASLO: &str = "•••• (hasło z sejfu)";
pub(crate) static CIAG_KARTY: LazyLock<FancyRegex> =
    LazyLock::new(|| FancyRegex::new(r"(?<!\d)\d(?:[ -]?\d){12,18}(?!\d)").expect("wzór ciągu karty"));

/// Nazwa z drzewa dostępności bez nadmiarowych spacji.
pub(crate) fn napis(tekst: &str) -> String {
    py_split(tekst).collect::<Vec<_>>().join(" ")
}

/// Tekst bez numerów kart (13 do 19 cyfr z sumą Luhna, także w grupach).
pub(crate) fn bez_numeru_karty(tekst: &str) -> String {
    if tekst.chars().count() < 13 || !tekst.chars().any(|c| wartosc_cyfry(c).is_some()) {
        return tekst.to_string();
    }
    let mut wynik = String::with_capacity(tekst.len());
    let mut ostatni = 0usize;
    for dopasowanie in CIAG_KARTY.find_iter(tekst) {
        let Ok(m) = dopasowanie else {
            return UKRYTA_KARTA.to_owned();
        };
        if m.start() < ostatni {
            continue;
        }
        wynik.push_str(&tekst[ostatni..m.start()]);
        let fragment = m.as_str();
        let cyfry: String = fragment.chars().filter(|c| wartosc_cyfry(*c).is_some()).collect();
        if jarvo_logika_komputera::infra_zasady::luhn(&cyfry).unwrap_or(true) {
            wynik.push_str(UKRYTA_KARTA);
        } else {
            wynik.push_str(fragment);
        }
        ostatni = m.end();
    }
    wynik.push_str(&tekst[ostatni..]);
    wynik
}
