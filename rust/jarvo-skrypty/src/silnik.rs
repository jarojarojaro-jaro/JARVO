//! Natywne wejście silnika pulpitu `rust/jarvo-pulpit/src` (wtyczka `jarvo-pulpit`) jako `jarvo skrypt silnik`.
//!
//! Wyrocznia: `rust/jarvo-pulpit/src` z commita `c69cbc2b` (bez zmian do main `0a30e08f`). Protokół to JSON Lines:
//! wiersz gotowości, potem polecenia `{"id": ..., "argumenty": {...}}` i odpowiedzi z `id` na stdout.
//!
//! X11/XTEST, Gdk, Wnck i AT-SPI wołane przez `dlopen` (libc) bez nowych zależności Cargo. Obraz odtwarza Pillow
//! bajtowo: skalowanie BILINEAR/LANCZOS z `Resample.c` (stała 2^22, zaokrąglenie +2^21), `convert("L")` 16-bitowe,
//! prostokąty i tekst Aileron Regular (12 px, FreeType) z mieszaniem `+127`; JPEG (jakość 72) zapisuje
//! `jarvo-konwerter`, bez biblioteki systemowej. Na Linuksie bez bibliotek Gdk, Wnck albo AT-SPI silnik mówi, której
//! brakuje; Pythona i pakietu `gi` nie potrzebuje.

#![allow(clippy::undocumented_unsafe_blocks)]

/// Uruchamia `jarvo skrypt silnik` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    #[cfg(target_os = "linux")]
    {
        linuks::uruchom(argv)
    }
    #[cfg(not(target_os = "linux"))]
    {
        use std::io::Write;
        let _ = argv;
        let linia = "{\"ok\": false, \"gotowy\": false, \"blad\": \"pulpit niedostępny: sterowanie pulpitem działa tylko na Linuksie (desktop control works on Linux only)\"}";
        let mut out = std::io::stdout().lock();
        let _ = writeln!(out, "{linia}");
        let _ = out.flush();
        1
    }
}

#[cfg(target_os = "linux")]
mod linuks {
    use std::collections::{BTreeMap, HashMap};
    use std::ffi::{CStr, CString, c_char, c_int, c_long, c_uint, c_ulong, c_void};
    use std::fs::OpenOptions;
    use std::io::{self, BufRead, BufReader, Read, Write};
    use std::os::unix::process::{CommandExt, ExitStatusExt};
    use std::path::Path;
    use std::process::{Command, Stdio};
    use std::sync::LazyLock;
    use std::time::{Duration, Instant};

    use base64::Engine as _;
    use base64::engine::general_purpose::STANDARD as BASE64;
    use regex::Regex;
    use serde_json::{Map, Value, json};

    use jarvo_fundament::json::{dumps, prawdziwa, repr_float, tekst_pythona, typ_pythona, zaokraglij};
    use jarvo_logika_komputera::infra_zasady;
    use jarvo_logika_instalacji::nadzorca::fmt_g;
    use jarvo_fundament::system;

    const SZER_OBRAZU: i32 = 1280;
    const JAKOSC: u8 = 72;
    const DOMYSLNIE_ELEMENTOW: usize = 60;
    const MAKS_ELEMENTOW: i64 = 200;
    const MAKS_WEZLOW: usize = 4000;
    const CZAS_DRZEWA: f64 = 2.5;
    const MAKS_DZIECI: usize = 300;
    const MINIATURA: (i32, i32) = (320, 180);
    const PROG_ZMIANY: f64 = 0.0003;

    const DZIALANIE: &[&str] = &[
        "push button",
        "button",
        "toggle button",
        "check box",
        "radio button",
        "menu item",
        "check menu item",
        "radio menu item",
        "menu",
        "combo box",
        "text",
        "entry",
        "password text",
        "spin button",
        "slider",
        "link",
        "list item",
        "page tab",
        "tree item",
        "icon",
        "push button menu",
        "split button",
        "table cell",
        "canvas",
        "document text",
    ];
    const OPIS: &[&str] = &["label", "heading", "status bar", "alert"];
    const POLA: &[&str] = &["text", "entry", "password text", "spin button", "combo box", "document text"];
    #[allow(dead_code)]
    const ROLE_PRZYCISKOW: &[&str] = &[
        "push button",
        "button",
        "link",
        "menu item",
        "check menu item",
        "radio menu item",
        "toggle button",
        "push button menu",
        "split button",
    ];

    static TERMINALE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?i)(terminal|xterm|konsole|kitty|alacritty|tilix|terminator|wezterm|foot|urxvt|xfrun|appfinder|taskmanager|gnome-system-monitor)")
            .expect("wzorzec terminali")
    });
    static OKNA_AWARII: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)apport").expect("wzorzec apport"));
    static SEKRETY_RE: LazyLock<Regex> = LazyLock::new(|| {
        let wzor = infra_zasady::WZORY_SEKRETOW.join("|").replacen("|$)", r"|(?:\n?\z))", 1);
        Regex::new(&wzor).expect("wzorzec sekretów")
    });

    const SKROTY_ZAKAZANE: &[&[&str]] = &[
        &["alt", "f2"],
        &["alt", "f3"],
        &["super", "r"],
        &["ctrl", "alt", "t"],
        &["super", "t"],
        &["ctrl", "alt", "delete"],
        &["ctrl", "alt", "backspace"],
        &["ctrl", "alt", "escape"],
        &["ctrl", "alt", "l"],
        &["super", "l"],
        &["ctrl", "shift", "escape"],
        &["super", "p"],
        &["alt", "super", "s"],
    ];
    const ZEWNETRZNE: &[&str] = &["kdenlive", "inkscape"];
    const PROGRAMY: &[(&str, &[&str])] = &[
        ("gimp", &["gimp"]),
        ("libreoffice", &["libreoffice"]),
        ("calc", &["libreoffice", "--calc"]),
        ("writer", &["libreoffice", "--writer"]),
        ("impress", &["libreoffice", "--impress"]),
        ("draw", &["libreoffice", "--draw"]),
        ("mousepad", &["mousepad"]),
        ("thunar", &["thunar"]),
        ("ristretto", &["ristretto"]),
        ("parole", &["parole"]),
        ("firefox", &["firefox", "--new-window"]),
        ("przegladarka", &["firefox", "--new-window"]),
    ];
    const OTOCZENIE_A11Y: &[(&str, &str)] = &[
        ("QT_LINUX_ACCESSIBILITY_ALWAYS_ON", "1"),
        ("QT_ACCESSIBILITY", "1"),
        ("GNOME_ACCESSIBILITY", "1"),
        ("ACCESSIBILITY_ENABLED", "1"),
        ("SAL_USE_VCLPLUGIN", "gtk3"),
    ];

    const AKCJE: &[&str] = &[
        "zobacz",
        "klik",
        "pisz",
        "klawisz",
        "przewin",
        "przeciagnij",
        "okna",
        "aktywuj",
        "zamknij",
        "uruchom",
        "czekaj",
    ];
    const AKCJE_BLAD: &str =
        "zobacz, klik, pisz, klawisz, przewin, przeciagnij, okna, aktywuj, zamknij, uruchom, czekaj, kroki";

    #[derive(Debug)]
    enum Blad {
        Odmowa(String),
        Inny { typ: &'static str, tekst: String },
    }

    impl Blad {
        fn odmowa(tekst: impl Into<String>) -> Self {
            Blad::Odmowa(tekst.into())
        }

        fn runtime(tekst: impl Into<String>) -> Self {
            Blad::Inny {
                typ: "RuntimeError",
                tekst: tekst.into(),
            }
        }

        fn start(self) -> String {
            match self {
                Blad::Odmowa(tekst) => tekst,
                Blad::Inny { tekst, .. } => tekst,
            }
        }

    }

    fn brak_biblioteki(nazwa: &str) -> Blad {
        Blad::runtime(format!("brak biblioteki systemowej {nazwa} (missing system library)"))
    }

    fn rola_pl(rola: &str) -> String {
        match rola {
            "push button" | "button" | "push button menu" | "split button" => "przycisk",
            "toggle button" | "toggle" => "przełącznik",
            "check box" => "pole wyboru",
            "radio button" => "opcja",
            "menu item" | "check menu item" | "radio menu item" => "pozycja menu",
            "menu" => "menu",
            "combo box" => "lista rozwijana",
            "text" => "pole tekstu",
            "entry" => "pole",
            "password text" => "pole hasła",
            "spin button" => "pole liczby",
            "slider" => "suwak",
            "link" => "link",
            "list item" => "element listy",
            "page tab" => "zakładka",
            "tree item" => "element drzewa",
            "table cell" => "komórka",
            "icon" => "ikona",
            "label" => "napis",
            "heading" => "nagłówek",
            "status bar" => "pasek stanu",
            "alert" => "komunikat",
            "dialog" => "okno dialogowe",
            "document text" | "document frame" => "dokument",
            "canvas" => "płótno",
            inne => inne,
        }
        .to_owned()
    }

    fn napis(t: &str, n: usize) -> String {
        let zlozone = system::py_split(t).collect::<Vec<_>>().join(" ");
        let znaki: Vec<char> = zlozone.chars().collect();
        if znaki.len() <= n {
            zlozone
        } else {
            let mut wynik: String = znaki[..n.saturating_sub(1)].iter().collect();
            wynik.push('…');
            wynik
        }
    }

    fn str_or_empty(v: Option<&Value>) -> String {
        match v {
            Some(w) if prawdziwa(w) => tekst_pythona(w),
            _ => String::new(),
        }
    }

    fn str_value(v: Option<&Value>) -> String {
        match v {
            Some(w) => tekst_pythona(w),
            None => "None".to_owned(),
        }
    }

    fn liczba_rzeczywista(v: &Value) -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            _ => None,
        }
    }

    fn liczba_python(v: &Value) -> Option<f64> {
        match v {
            Value::Number(n) => n.as_f64(),
            Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
            _ => None,
        }
    }

    fn liczba_zmiennoprzecinkowa(n: &serde_json::Number) -> bool {
        n.to_string().bytes().any(|b| matches!(b, b'.' | b'e' | b'E'))
    }

    fn numer_int(v: &Value) -> Option<i64> {
        match v {
            Value::Number(n) if !liczba_zmiennoprzecinkowa(n) => {
                n.as_i64().or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            }
            _ => None,
        }
    }

    fn liczba_json(v: f64) -> Value {
        serde_json::Number::from_f64(v).map_or(Value::Null, Value::Number)
    }

    fn round3(x: f64) -> f64 {
        (x * 1000.0).round_ties_even() / 1000.0
    }

    fn round_py(x: f64) -> i32 {
        x.round_ties_even() as i32
    }

    fn zmiana(a: &[u8], b: &[u8]) -> f64 {
        if a.is_empty() || b.is_empty() || a.len() != b.len() {
            return if a.is_empty() && b.is_empty() { 0.0 } else { 1.0 };
        }
        let rozne = a.iter().zip(b).filter(|(x, y)| (i32::from(**x) - i32::from(**y)).abs() > 16).count();
        rozne as f64 / a.len() as f64
    }

    fn klawisz_x(k: &str) -> Option<&'static str> {
        match k {
            "enter" | "return" => Some("Return"),
            "esc" | "escape" => Some("Escape"),
            "tab" => Some("Tab"),
            "spacja" | "space" => Some("space"),
            "bs" | "backspace" => Some("BackSpace"),
            "del" | "delete" => Some("Delete"),
            "ins" | "insert" => Some("Insert"),
            "gora" | "góra" | "up" => Some("Up"),
            "dol" | "dół" | "down" => Some("Down"),
            "lewo" | "left" => Some("Left"),
            "prawo" | "right" => Some("Right"),
            "home" => Some("Home"),
            "end" => Some("End"),
            "pgup" | "pageup" | "page_up" => Some("Prior"),
            "pgdn" | "pagedown" | "page_down" => Some("Next"),
            "plus" => Some("plus"),
            "minus" => Some("minus"),
            "menu" => Some("Menu"),
            "print" => Some("Print"),
            _ => None,
        }
    }

    fn mody_x(m: &str) -> Option<&'static str> {
        match m {
            "ctrl" | "control" | "ctl" => Some("Control_L"),
            "alt" => Some("Alt_L"),
            "shift" => Some("Shift_L"),
            "super" | "win" | "meta" => Some("Super_L"),
            _ => None,
        }
    }

    fn f_klawisz(k: &str) -> bool {
        let Some(rest) = k.strip_prefix('f') else {
            return false;
        };
        matches!(rest, "1" | "2" | "3" | "4" | "5" | "6" | "7" | "8" | "9" | "10" | "11" | "12")
    }

    fn skrot(kombinacja: &str) -> Result<(Vec<String>, Vec<String>), String> {
        let przycieta = system::py_strip(kombinacja);
        let znaki: Vec<char> = przycieta.chars().collect();
        let mut czesci: Vec<String> = Vec::new();
        let mut start = 0usize;
        for (i, z) in znaki.iter().enumerate() {
            if *z == '+' && i + 1 < znaki.len() {
                let kawalek: String = znaki[start..i].iter().collect();
                let kawalek = system::py_strip(&kawalek);
                if !kawalek.is_empty() {
                    czesci.push(kawalek.to_owned());
                }
                start = i + 1;
            }
        }
        let kawalek: String = znaki[start..].iter().collect();
        let kawalek = system::py_strip(&kawalek);
        if !kawalek.is_empty() {
            czesci.push(kawalek.to_owned());
        }
        if czesci.is_empty() {
            return Err("klawisz: podaj np. Return, ctrl+s, alt+F4".to_owned());
        }
        let mut mody: Vec<String> = Vec::new();
        let mut reszta: Vec<String> = Vec::new();
        for c in czesci {
            if mody_x(&c.to_lowercase()).is_some() {
                mody.push(c);
            } else {
                reszta.push(c);
            }
        }
        if reszta.len() > 1 {
            return Err(format!(
                "klawisz „{kombinacja}”: jeden klawisz z modyfikatorami (np. ctrl+shift+s)"
            ));
        }
        let mut norm: Vec<String> = mody
            .iter()
            .map(|m| match m.to_lowercase().as_str() {
                "control" | "ctl" => "ctrl".to_owned(),
                "win" | "meta" => "super".to_owned(),
                inne => inne.to_owned(),
            })
            .collect();
        norm.sort();
        norm.extend(reszta.iter().map(|r| r.to_lowercase()));
        for zakaz in SKROTY_ZAKAZANE {
            let mut norm_zakaz: Vec<String> = zakaz[..zakaz.len() - 1].iter().map(|s| (*s).to_owned()).collect();
            norm_zakaz.sort();
            norm_zakaz.push((*zakaz.last().unwrap_or(&"")).to_owned());
            if norm_zakaz == norm {
                return Err(format!(
                    "skrót {kombinacja} wylogowuje, blokuje ekran albo otwiera terminal: nie na pulpicie"
                ));
            }
        }
        let mut klawisz = reszta.first().cloned().unwrap_or_default();
        if !klawisz.is_empty() {
            let k = klawisz.to_lowercase();
            if let Some(x) = klawisz_x(&k) {
                klawisz = x.to_owned();
            } else if f_klawisz(&k) {
                klawisz = k.to_uppercase();
            }
        }
        let mody_wynik = mody.iter().map(|m| mody_x(&m.to_lowercase()).unwrap_or("").to_owned()).collect();
        let klawisz_wynik = if klawisz.is_empty() { Vec::new() } else { vec![klawisz] };
        Ok((mody_wynik, klawisz_wynik))
    }

    fn sprawdz_klik(el: Option<&Value>) -> Result<(), Blad> {
        if let Some((w, _)) = infra_zasady::przycisk_wrazliwy(el) {
            let skrocony: String = w.chars().take(60).collect();
            return Err(Blad::odmowa(format!(
                "płatność („{skrocony}”): pulpit nie potwierdza sklepu i kwoty. Użyj Komputera Jarva."
            )));
        }
        Ok(())
    }

    fn sprawdz_pisanie(tekst: &str, pole: Option<&Value>) -> Result<(), Blad> {
        if SEKRETY_RE.is_match(tekst) {
            return Err(Blad::odmowa(
                "w tekście jest klucz albo token: sekretów nie wpisujesz na ekranie",
            ));
        }
        sprawdz_klik(pole)?;
        let powod = if pole.is_some() {
            let mut maska = |s: &str| -> Result<String, ()> { Ok(s.to_owned()) };
            infra_zasady::pole_platnosci_z_maska(pole, &mut maska).unwrap_or(None)
        } else {
            None
        };
        if powod.is_some() || !infra_zasady::numery_kart(tekst).is_empty() {
            let powod = powod.as_deref().unwrap_or("numer karty w tekście");
            return Err(Blad::odmowa(format!(
                "dane karty ({powod}): użyj Komputera Jarva z rozpoznanym sklepem"
            )));
        }
        Ok(())
    }

    /// Tyle najdłużej pracuje jedna akcja, a tyle cała paczka `kroki`: mniej niż ich limit we wtyczce
    /// (`jarvo_pulpit::czasy`), z zapasem na paragon. Po limicie wtyczka zamyka silnik w połowie roboty.
    const CZAS_AKCJI: Duration = Duration::from_secs(240);
    const CZAS_PACZKI: Duration = Duration::from_secs(360);

    /// Tyle z żądanych sekund czekania mieści się przed `koniec`.
    fn najdluzej(sekundy: f64, koniec: Instant) -> f64 {
        sekundy.min(koniec.saturating_duration_since(Instant::now()).as_secs_f64().ceil())
    }

    /// Kroki paczki po kolei, do pierwszego błędu albo końca czasu; oddaje wiersz o każdym kroku.
    fn paczka(
        kroki: &[Value],
        koniec: Instant,
        wykonaj: &mut dyn FnMut(&str, &Value) -> Result<Value, Blad>,
    ) -> Result<Vec<String>, Blad> {
        let mut linie: Vec<String> = Vec::new();
        for (idx, k) in kroki.iter().enumerate() {
            let i = idx + 1;
            let akcja = if let Value::Object(m) = k {
                m.get("akcja").and_then(Value::as_str)
            } else {
                None
            };
            let Some(akcja) = akcja else {
                linie.push(format!(
                    "{i}. ODMOWA: krok bez dozwolonej akcji (klik, pisz, klawisz, przewin, przeciagnij, okna, aktywuj, zamknij, uruchom, czekaj); paczka stoi"
                ));
                break;
            };
            if !AKCJE.contains(&akcja) || matches!(akcja, "zobacz" | "kroki") {
                linie.push(format!(
                    "{i}. ODMOWA: krok bez dozwolonej akcji (klik, pisz, klawisz, przewin, przeciagnij, okna, aktywuj, zamknij, uruchom, czekaj); paczka stoi"
                ));
                break;
            }
            if Instant::now() >= koniec {
                linie.push(format!(
                    "{i}. BŁĄD {akcja}: zabrakło czasu na paczkę, ten i dalsze kroki nie ruszyły; zrób zobacz i wyślij je osobno"
                ));
                break;
            }
            let wynik = wykonaj(akcja, k);
            match wynik {
                Ok(w) => {
                    let ok = w.get("ok").map(prawdziwa).unwrap_or(false);
                    if ok {
                        let tekst = w.get("tekst").and_then(Value::as_str).unwrap_or("");
                        linie.push(format!("{i}. {tekst}"));
                    } else {
                        let blad = w
                            .get("blad")
                            .map(tekst_pythona)
                            .unwrap_or_else(|| "None".to_owned());
                        linie.push(format!("{i}. BŁĄD {akcja}: {blad}; paczka stoi"));
                        break;
                    }
                }
                Err(Blad::Odmowa(e)) => {
                    linie.push(format!("{i}. ODMOWA {akcja}: {e}; paczka stoi"));
                    break;
                }
                Err(e @ Blad::Inny { .. }) => return Err(e),
            }
        }
        Ok(linie)
    }

    /// Kawałek tekstu dla `pisz`: zwykłe znaki albo klawisz, który zatwierdza formularz (Return) lub przenosi fokus (Tab).
    #[derive(Debug, PartialEq)]
    enum Czesc<'a> {
        Tekst(&'a str),
        Klawisz(&'static str),
    }

    /// Pisze tekst kawałkami. Enter z tekstu przechodzi tę samą kontrolę co osobny klawisz, a znaki po Enterze
    /// albo Tabie kontrolę pola, w którym naprawdę wylądują: pole sprawdzone przed pisaniem to już nie to samo pole.
    fn pisz_czesciami(
        tekst: &str,
        fokus: &mut dyn FnMut() -> Option<Value>,
        wyslij: &mut dyn FnMut(&Czesc<'_>) -> Result<(), Blad>,
    ) -> Result<(), Blad> {
        let mut po_klawiszu = false;
        let mut reszta = tekst;
        while !reszta.is_empty() {
            let czesc = match reszta.find(['\n', '\r', '\t']) {
                Some(0) => {
                    let klawisz = if reszta.starts_with('\t') { "Tab" } else { "Return" };
                    // koniec linii Windows to jeden Enter
                    reszta = reszta.strip_prefix("\r\n").unwrap_or(&reszta[1..]);
                    Czesc::Klawisz(klawisz)
                }
                koniec => {
                    let (kawalek, dalej) = reszta.split_at(koniec.unwrap_or(reszta.len()));
                    reszta = dalej;
                    Czesc::Tekst(kawalek)
                }
            };
            match &czesc {
                Czesc::Klawisz("Return") => sprawdz_klik(fokus().as_ref())?,
                Czesc::Tekst(kawalek) if po_klawiszu => sprawdz_pisanie(kawalek, fokus().as_ref())?,
                _ => {}
            }
            wyslij(&czesc)?;
            po_klawiszu = matches!(czesc, Czesc::Klawisz(_));
        }
        Ok(())
    }

    fn appimage(sciezka: &str) -> bool {
        let Ok(mut f) = std::fs::File::open(sciezka) else {
            return false;
        };
        let mut buf = [0u8; 11];
        let n = f.read(&mut buf).unwrap_or(0);
        n >= 11 && &buf[8..11] == b"AI\x02".as_slice()
    }

    fn format_tuple(p: (i32, i32)) -> String {
        format!("({}, {})", p.0, p.1)
    }

    fn format_lista(v: &Value) -> String {
        if let Value::Array(a) = v {
            format!("[{}]", a.iter().map(tekst_pythona).collect::<Vec<_>>().join(", "))
        } else {
            tekst_pythona(v)
        }
    }

    // ---------------------------------------------------------------------------------------------- dlopen

    macro_rules! sym {
        ($uchwyt:expr, $nazwa:literal, $typ:ty) => {{
            let nazwa = CString::new($nazwa).expect("nazwa symbolu");
            let wskaznik = unsafe { libc::dlsym($uchwyt, nazwa.as_ptr()) };
            if wskaznik.is_null() {
                return None;
            }
            unsafe { std::mem::transmute::<*mut c_void, $typ>(wskaznik) }
        }};
    }

    fn otworz(nazwy: &[&str]) -> Option<*mut c_void> {
        for nazwa in nazwy {
            let Ok(nazwa) = CString::new(*nazwa) else {
                continue;
            };
            let uchwyt = unsafe { libc::dlopen(nazwa.as_ptr(), libc::RTLD_LAZY | libc::RTLD_LOCAL) };
            if !uchwyt.is_null() {
                return Some(uchwyt);
            }
        }
        None
    }

    #[derive(Clone, Copy)]
    struct GdkLib {
        init_check: unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int,
        display_get_default: unsafe extern "C" fn() -> *mut c_void,
        get_default_root_window: unsafe extern "C" fn() -> *mut c_void,
        window_get_width: unsafe extern "C" fn(*mut c_void) -> c_int,
        window_get_height: unsafe extern "C" fn(*mut c_void) -> c_int,
        pixbuf_get_from_window: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int) -> *mut c_void,
        x11_get_server_time: unsafe extern "C" fn(*mut c_void) -> c_uint,
    }

    impl GdkLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libgdk-3.so.0", "libgdk-3.so"])?;
            Some(GdkLib {
                init_check: sym!(
                    h,
                    "gdk_init_check",
                    unsafe extern "C" fn(*mut c_int, *mut *mut *mut c_char) -> c_int
                ),
                display_get_default: sym!(h, "gdk_display_get_default", unsafe extern "C" fn() -> *mut c_void),
                get_default_root_window: sym!(
                    h,
                    "gdk_get_default_root_window",
                    unsafe extern "C" fn() -> *mut c_void
                ),
                window_get_width: sym!(h, "gdk_window_get_width", unsafe extern "C" fn(*mut c_void) -> c_int),
                window_get_height: sym!(h, "gdk_window_get_height", unsafe extern "C" fn(*mut c_void) -> c_int),
                pixbuf_get_from_window: sym!(
                    h,
                    "gdk_pixbuf_get_from_window",
                    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_int) -> *mut c_void
                ),
                x11_get_server_time: sym!(h, "gdk_x11_get_server_time", unsafe extern "C" fn(*mut c_void) -> c_uint),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct PixbufLib {
        get_has_alpha: unsafe extern "C" fn(*mut c_void) -> c_int,
        get_width: unsafe extern "C" fn(*mut c_void) -> c_int,
        get_height: unsafe extern "C" fn(*mut c_void) -> c_int,
        get_pixels: unsafe extern "C" fn(*mut c_void) -> *mut u8,
        get_rowstride: unsafe extern "C" fn(*mut c_void) -> c_int,
        get_n_channels: unsafe extern "C" fn(*mut c_void) -> c_int,
    }

    impl PixbufLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libgdk_pixbuf-2.0.so.0", "libgdk_pixbuf-2.0.so"])?;
            Some(PixbufLib {
                get_has_alpha: sym!(h, "gdk_pixbuf_get_has_alpha", unsafe extern "C" fn(*mut c_void) -> c_int),
                get_width: sym!(h, "gdk_pixbuf_get_width", unsafe extern "C" fn(*mut c_void) -> c_int),
                get_height: sym!(h, "gdk_pixbuf_get_height", unsafe extern "C" fn(*mut c_void) -> c_int),
                get_pixels: sym!(h, "gdk_pixbuf_get_pixels", unsafe extern "C" fn(*mut c_void) -> *mut u8),
                get_rowstride: sym!(h, "gdk_pixbuf_get_rowstride", unsafe extern "C" fn(*mut c_void) -> c_int),
                get_n_channels: sym!(h, "gdk_pixbuf_get_n_channels", unsafe extern "C" fn(*mut c_void) -> c_int),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct GObjectLib {
        ref_: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        unref: unsafe extern "C" fn(*mut c_void),
    }

    impl GObjectLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libgobject-2.0.so.0", "libgobject-2.0.so"])?;
            Some(GObjectLib {
                ref_: sym!(h, "g_object_ref", unsafe extern "C" fn(*mut c_void) -> *mut c_void),
                unref: sym!(h, "g_object_unref", unsafe extern "C" fn(*mut c_void)),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct GlibLib {
        main_context_default: unsafe extern "C" fn() -> *mut c_void,
        main_context_iteration: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
        free: unsafe extern "C" fn(*mut c_void),
        error_free: unsafe extern "C" fn(*mut c_void),
        hash_table_get_keys_as_array: unsafe extern "C" fn(*mut c_void, *mut c_uint) -> *mut *mut c_void,
        hash_table_lookup: unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void,
        hash_table_unref: unsafe extern "C" fn(*mut c_void),
        variant_new: unsafe extern "C" fn(*const c_char, ...) -> *mut c_void,
        variant_new_boolean: unsafe extern "C" fn(c_int) -> *mut c_void,
        variant_unref: unsafe extern "C" fn(*mut c_void),
    }

    impl GlibLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libglib-2.0.so.0", "libglib-2.0.so"])?;
            Some(GlibLib {
                main_context_default: sym!(
                    h,
                    "g_main_context_default",
                    unsafe extern "C" fn() -> *mut c_void
                ),
                main_context_iteration: sym!(
                    h,
                    "g_main_context_iteration",
                    unsafe extern "C" fn(*mut c_void, c_int) -> c_int
                ),
                free: sym!(h, "g_free", unsafe extern "C" fn(*mut c_void)),
                error_free: sym!(h, "g_error_free", unsafe extern "C" fn(*mut c_void)),
                hash_table_get_keys_as_array: sym!(
                    h,
                    "g_hash_table_get_keys_as_array",
                    unsafe extern "C" fn(*mut c_void, *mut c_uint) -> *mut *mut c_void
                ),
                hash_table_lookup: sym!(
                    h,
                    "g_hash_table_lookup",
                    unsafe extern "C" fn(*mut c_void, *const c_void) -> *mut c_void
                ),
                hash_table_unref: sym!(h, "g_hash_table_unref", unsafe extern "C" fn(*mut c_void)),
                variant_new: sym!(
                    h,
                    "g_variant_new",
                    unsafe extern "C" fn(*const c_char, ...) -> *mut c_void
                ),
                variant_new_boolean: sym!(
                    h,
                    "g_variant_new_boolean",
                    unsafe extern "C" fn(c_int) -> *mut c_void
                ),
                variant_unref: sym!(h, "g_variant_unref", unsafe extern "C" fn(*mut c_void)),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct GioLib {
        bus_get_sync: unsafe extern "C" fn(c_int, *mut c_void, *mut *mut c_void) -> *mut c_void,
        connection_call_sync: unsafe extern "C" fn(
            *mut c_void,
            *const c_char,
            *const c_char,
            *const c_char,
            *const c_char,
            *mut c_void,
            *const c_void,
            c_int,
            c_int,
            *mut c_void,
            *mut *mut c_void,
        ) -> *mut c_void,
    }

    impl GioLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libgio-2.0.so.0", "libgio-2.0.so"])?;
            Some(GioLib {
                bus_get_sync: sym!(
                    h,
                    "g_bus_get_sync",
                    unsafe extern "C" fn(c_int, *mut c_void, *mut *mut c_void) -> *mut c_void
                ),
                connection_call_sync: sym!(
                    h,
                    "g_dbus_connection_call_sync",
                    unsafe extern "C" fn(
                        *mut c_void,
                        *const c_char,
                        *const c_char,
                        *const c_char,
                        *const c_char,
                        *mut c_void,
                        *const c_void,
                        c_int,
                        c_int,
                        *mut c_void,
                        *mut *mut c_void,
                    ) -> *mut c_void
                ),
            })
        }
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct GList {
        data: *mut c_void,
        next: *mut GList,
        prev: *mut GList,
    }

    #[derive(Clone, Copy)]
    struct WnckLib {
        screen_get_default: unsafe extern "C" fn() -> *mut c_void,
        screen_force_update: unsafe extern "C" fn(*mut c_void),
        screen_get_windows_stacked: unsafe extern "C" fn(*mut c_void) -> *mut GList,
        screen_get_active_window: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        window_get_window_type: unsafe extern "C" fn(*mut c_void) -> c_int,
        window_get_geometry: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, *mut c_int, *mut c_int),
        window_get_xid: unsafe extern "C" fn(*mut c_void) -> c_ulong,
        window_get_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
        window_get_class_group_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
        window_get_class_instance_name: unsafe extern "C" fn(*mut c_void) -> *const c_char,
        window_get_pid: unsafe extern "C" fn(*mut c_void) -> c_int,
        window_is_active: unsafe extern "C" fn(*mut c_void) -> c_int,
        window_is_minimized: unsafe extern "C" fn(*mut c_void) -> c_int,
        window_activate: unsafe extern "C" fn(*mut c_void, c_uint),
        window_unminimize: unsafe extern "C" fn(*mut c_void, c_uint),
        window_close: unsafe extern "C" fn(*mut c_void, c_uint),
    }

    impl WnckLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libwnck-3.so.0", "libwnck-3.so"])?;
            Some(WnckLib {
                screen_get_default: sym!(h, "wnck_screen_get_default", unsafe extern "C" fn() -> *mut c_void),
                screen_force_update: sym!(
                    h,
                    "wnck_screen_force_update",
                    unsafe extern "C" fn(*mut c_void)
                ),
                screen_get_windows_stacked: sym!(
                    h,
                    "wnck_screen_get_windows_stacked",
                    unsafe extern "C" fn(*mut c_void) -> *mut GList
                ),
                screen_get_active_window: sym!(
                    h,
                    "wnck_screen_get_active_window",
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void
                ),
                window_get_window_type: sym!(
                    h,
                    "wnck_window_get_window_type",
                    unsafe extern "C" fn(*mut c_void) -> c_int
                ),
                window_get_geometry: sym!(
                    h,
                    "wnck_window_get_geometry",
                    unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, *mut c_int, *mut c_int)
                ),
                window_get_xid: sym!(h, "wnck_window_get_xid", unsafe extern "C" fn(*mut c_void) -> c_ulong),
                window_get_name: sym!(
                    h,
                    "wnck_window_get_name",
                    unsafe extern "C" fn(*mut c_void) -> *const c_char
                ),
                window_get_class_group_name: sym!(
                    h,
                    "wnck_window_get_class_group_name",
                    unsafe extern "C" fn(*mut c_void) -> *const c_char
                ),
                window_get_class_instance_name: sym!(
                    h,
                    "wnck_window_get_class_instance_name",
                    unsafe extern "C" fn(*mut c_void) -> *const c_char
                ),
                window_get_pid: sym!(h, "wnck_window_get_pid", unsafe extern "C" fn(*mut c_void) -> c_int),
                window_is_active: sym!(h, "wnck_window_is_active", unsafe extern "C" fn(*mut c_void) -> c_int),
                window_is_minimized: sym!(h, "wnck_window_is_minimized", unsafe extern "C" fn(*mut c_void) -> c_int),
                window_activate: sym!(h, "wnck_window_activate", unsafe extern "C" fn(*mut c_void, c_uint)),
                window_unminimize: sym!(h, "wnck_window_unminimize", unsafe extern "C" fn(*mut c_void, c_uint)),
                window_close: sym!(h, "wnck_window_close", unsafe extern "C" fn(*mut c_void, c_uint)),
            })
        }
    }

    #[derive(Clone, Copy)]
    #[repr(C)]
    struct AtspiRect {
        x: c_int,
        y: c_int,
        width: c_int,
        height: c_int,
    }

    #[derive(Clone, Copy)]
    struct AtspiLib {
        get_desktop: unsafe extern "C" fn(c_int) -> *mut c_void,
        accessible_get_child_count: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int,
        accessible_get_child_at_index:
            unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_void,
        accessible_get_process_id: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_uint,
        accessible_get_state_set: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        state_set_contains: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
        accessible_get_role_name: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_char,
        accessible_get_name: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_char,
        accessible_get_attributes: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void,
        accessible_get_parent: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void,
        component_get_extents: unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut AtspiRect,
        component_get_accessible_at_point:
            unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, *mut *mut c_void) -> *mut c_void,
        accessible_get_text_iface: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        text_get_character_count: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int,
        text_get_text: unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut *mut c_void) -> *mut c_char,
        accessible_get_value_iface: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        value_get_current_value: unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> f64,
    }

    impl AtspiLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libatspi.so.0", "libatspi.so"])?;
            Some(AtspiLib {
                get_desktop: sym!(h, "atspi_get_desktop", unsafe extern "C" fn(c_int) -> *mut c_void),
                accessible_get_child_count: sym!(
                    h,
                    "atspi_accessible_get_child_count",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int
                ),
                accessible_get_child_at_index: sym!(
                    h,
                    "atspi_accessible_get_child_at_index",
                    unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut c_void
                ),
                accessible_get_process_id: sym!(
                    h,
                    "atspi_accessible_get_process_id",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_uint
                ),
                accessible_get_state_set: sym!(
                    h,
                    "atspi_accessible_get_state_set",
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void
                ),
                state_set_contains: sym!(
                    h,
                    "atspi_state_set_contains",
                    unsafe extern "C" fn(*mut c_void, c_int) -> c_int
                ),
                accessible_get_role_name: sym!(
                    h,
                    "atspi_accessible_get_role_name",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_char
                ),
                accessible_get_name: sym!(
                    h,
                    "atspi_accessible_get_name",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_char
                ),
                accessible_get_attributes: sym!(
                    h,
                    "atspi_accessible_get_attributes",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void
                ),
                accessible_get_parent: sym!(
                    h,
                    "atspi_accessible_get_parent",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> *mut c_void
                ),
                component_get_extents: sym!(
                    h,
                    "atspi_component_get_extents",
                    unsafe extern "C" fn(*mut c_void, c_int, *mut *mut c_void) -> *mut AtspiRect
                ),
                component_get_accessible_at_point: sym!(
                    h,
                    "atspi_component_get_accessible_at_point",
                    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, *mut *mut c_void) -> *mut c_void
                ),
                accessible_get_text_iface: sym!(
                    h,
                    "atspi_accessible_get_text_iface",
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void
                ),
                text_get_character_count: sym!(
                    h,
                    "atspi_text_get_character_count",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> c_int
                ),
                text_get_text: sym!(
                    h,
                    "atspi_text_get_text",
                    unsafe extern "C" fn(*mut c_void, c_int, c_int, *mut *mut c_void) -> *mut c_char
                ),
                accessible_get_value_iface: sym!(
                    h,
                    "atspi_accessible_get_value_iface",
                    unsafe extern "C" fn(*mut c_void) -> *mut c_void
                ),
                value_get_current_value: sym!(
                    h,
                    "atspi_value_get_current_value",
                    unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> f64
                ),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct Xlib {
        open_display: unsafe extern "C" fn(*const c_char) -> *mut c_void,
        string_to_keysym: unsafe extern "C" fn(*const c_char) -> c_ulong,
        keysym_to_keycode: unsafe extern "C" fn(*mut c_void, c_ulong) -> u8,
        get_keyboard_mapping: unsafe extern "C" fn(*mut c_void, u8, c_int, *mut c_int) -> *mut c_ulong,
        change_keyboard_mapping: unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_ulong, c_int),
        display_keycodes: unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int),
        sync: unsafe extern "C" fn(*mut c_void, c_int),
        free: unsafe extern "C" fn(*mut c_void),
    }

    impl Xlib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&[
                "libX11.so.6",
                "libX11.so",
                "/usr/lib/x86_64-linux-gnu/libX11.so.6",
                "/lib/x86_64-linux-gnu/libX11.so.6",
            ])?;
            Some(Xlib {
                open_display: sym!(h, "XOpenDisplay", unsafe extern "C" fn(*const c_char) -> *mut c_void),
                string_to_keysym: sym!(h, "XStringToKeysym", unsafe extern "C" fn(*const c_char) -> c_ulong),
                keysym_to_keycode: sym!(
                    h,
                    "XKeysymToKeycode",
                    unsafe extern "C" fn(*mut c_void, c_ulong) -> u8
                ),
                get_keyboard_mapping: sym!(
                    h,
                    "XGetKeyboardMapping",
                    unsafe extern "C" fn(*mut c_void, u8, c_int, *mut c_int) -> *mut c_ulong
                ),
                change_keyboard_mapping: sym!(
                    h,
                    "XChangeKeyboardMapping",
                    unsafe extern "C" fn(*mut c_void, c_int, c_int, *const c_ulong, c_int)
                ),
                display_keycodes: sym!(
                    h,
                    "XDisplayKeycodes",
                    unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int)
                ),
                sync: sym!(h, "XSync", unsafe extern "C" fn(*mut c_void, c_int)),
                free: sym!(h, "XFree", unsafe extern "C" fn(*mut c_void)),
            })
        }
    }

    #[derive(Clone, Copy)]
    struct XtstLib {
        query_extension:
            unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int,
        fake_motion: unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_ulong),
        fake_button: unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong),
        fake_key: unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong),
    }

    impl XtstLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libXtst.so.6", "libXtst.so"])?;
            Some(XtstLib {
                query_extension: sym!(
                    h,
                    "XTestQueryExtension",
                    unsafe extern "C" fn(*mut c_void, *mut c_int, *mut c_int, *mut c_int, *mut c_int) -> c_int
                ),
                fake_motion: sym!(
                    h,
                    "XTestFakeMotionEvent",
                    unsafe extern "C" fn(*mut c_void, c_int, c_int, c_int, c_ulong)
                ),
                fake_button: sym!(
                    h,
                    "XTestFakeButtonEvent",
                    unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong)
                ),
                fake_key: sym!(
                    h,
                    "XTestFakeKeyEvent",
                    unsafe extern "C" fn(*mut c_void, c_uint, c_int, c_ulong)
                ),
            })
        }
    }

    struct Obiekt {
        p: *mut c_void,
        ref_fn: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
        unref_fn: unsafe extern "C" fn(*mut c_void),
    }

    impl Obiekt {
        fn nowy(
            p: *mut c_void,
            ref_fn: unsafe extern "C" fn(*mut c_void) -> *mut c_void,
            unref_fn: unsafe extern "C" fn(*mut c_void),
        ) -> Self {
            Obiekt { p, ref_fn, unref_fn }
        }

    }

    impl Clone for Obiekt {
        fn clone(&self) -> Self {
            let p = if self.p.is_null() {
                self.p
            } else {
                unsafe { (self.ref_fn)(self.p) }
            };
            Obiekt {
                p,
                ref_fn: self.ref_fn,
                unref_fn: self.unref_fn,
            }
        }
    }

    impl Drop for Obiekt {
        fn drop(&mut self) {
            if !self.p.is_null() {
                unsafe { (self.unref_fn)(self.p) }
            }
        }
    }

    struct X11 {
        x11: Xlib,
        xt: XtstLib,
        d: *mut c_void,
        kmin: c_int,
        kmax: c_int,
    }

    /// (kod klawisza, znak X), które trzeba dopisać do mapy.
    type Znaczenia = [(c_int, c_ulong)];

    /// Część tekstu wpisywana przy jednej, stałej mapie klawiszy.
    #[derive(Debug, PartialEq)]
    struct Porcja {
        znakow: usize,
        /// (kod klawisza, znak X), które trzeba dopisać do mapy przed wpisaniem porcji.
        przypisz: Vec<(c_int, c_ulong)>,
        /// Kod klawisza dla każdego znaku X spoza układu.
        kody: HashMap<c_ulong, c_int>,
    }

    /// Znak dopisany do wolnego klawisza przez `pisz`, także przez poprzedni proces silnika: na każdym poziomie ten sam
    /// i spoza ASCII.
    fn dopisany(mapa: &[c_ulong]) -> Option<c_ulong> {
        let ks = *mapa.first()?;
        ((0xA0..=0xFF).contains(&ks) || ks > 0x0100_0000)
            .then_some(ks)
            .filter(|ks| mapa.iter().all(|k| k == ks || *k == 0))
    }

    /// Klawisze dla znaków spoza układu (`None`: znak układu). Program czyta mapę klawiszy później, niż dostaje klawisz,
    /// więc każdy znak ma w całej porcji własny kod, a kod zmienia znaczenie tylko między porcjami. `mapa` to klawisze
    /// od `kmin`.
    fn plan_pisania(znaki: &[Option<c_ulong>], mapa: &[Vec<c_ulong>], kmin: c_int) -> Vec<Porcja> {
        let kod = |i: usize| kmin + i as c_int;
        let mut stan: Vec<(c_int, Option<c_ulong>)> = (0..mapa.len())
            .rev()
            .filter(|&i| mapa[i].iter().all(|&k| k == 0))
            .map(|i| (kod(i), None))
            .chain((0..mapa.len()).filter_map(|i| dopisany(&mapa[i]).map(|ks| (kod(i), Some(ks)))))
            .collect();
        if stan.is_empty() {
            stan.push((kod(mapa.len().saturating_sub(1)), None));
        }
        let mut porcje = Vec::new();
        let mut od = 0;
        while od < znaki.len() {
            let mut potrzebne: Vec<c_ulong> = Vec::new();
            let mut znakow = 0;
            for ks in &znaki[od..] {
                if let Some(ks) = ks
                    && !potrzebne.contains(ks)
                {
                    if potrzebne.len() == stan.len() {
                        break;
                    }
                    potrzebne.push(*ks);
                }
                znakow += 1;
            }
            let mut przypisz = Vec::new();
            let mut kody = HashMap::new();
            for &ks in &potrzebne {
                let i = stan
                    .iter()
                    .position(|(_, z)| *z == Some(ks))
                    .or_else(|| stan.iter().position(|(_, z)| z.is_none()))
                    .or_else(|| stan.iter().position(|(_, z)| z.is_some_and(|z| !potrzebne.contains(&z))))
                    .expect("znaków porcji jest najwyżej tyle co klawiszy");
                if stan[i].1 != Some(ks) {
                    stan[i].1 = Some(ks);
                    przypisz.push((stan[i].0, ks));
                }
                kody.insert(ks, stan[i].0);
            }
            porcje.push(Porcja { znakow, przypisz, kody });
            od += znakow;
        }
        porcje
    }

    /// Pisanie całego tekstu jednym planem, choć `pisz_czesciami` podaje go kawałkami: klawisz znaku z pierwszego
    /// wiersza nie zmienia znaczenia przy drugim, zanim program go odczyta.
    struct Pisanie {
        /// Klawisze znaków układu; pozostałe znaki mają kody w porcjach.
        uklad: HashMap<char, (c_uint, bool)>,
        porcja: Porcja,
        dalsze: std::vec::IntoIter<Porcja>,
        /// Tyle znaków bieżącej porcji już wyszło.
        z_porcji: usize,
        wyszlo: usize,
        razem: usize,
        koniec: Instant,
    }

    impl Pisanie {
        fn nowe(
            tekst: &str,
            mapa: &[Vec<c_ulong>],
            kmin: c_int,
            koniec: Instant,
            kod: &mut dyn FnMut(&str) -> (c_uint, bool),
        ) -> Self {
            let mut uklad = HashMap::new();
            let znaki: Vec<Option<c_ulong>> = tekst
                .chars()
                .filter(|z| !matches!(z, '\n' | '\r' | '\t'))
                .map(|z| {
                    let znak = z.to_string();
                    if z.is_ascii() && uklad.entry(z).or_insert_with(|| kod(&znak)).0 != 0 {
                        return None;
                    }
                    Some(keysym(&znak))
                })
                .collect();
            Pisanie {
                uklad,
                porcja: Porcja {
                    znakow: 0,
                    przypisz: Vec::new(),
                    kody: HashMap::new(),
                },
                dalsze: plan_pisania(&znaki, mapa, kmin).into_iter(),
                z_porcji: 0,
                wyszlo: 0,
                // koniec linii Windows to jeden Enter
                razem: tekst.chars().count() - tekst.matches("\r\n").count(),
                koniec,
            }
        }

        /// Kod klawisza i Shift dla następnego znaku. `zmien` dostaje nowe znaczenia klawiszy i to, czy coś już wyszło.
        fn znak(
            &mut self,
            z: char,
            zmien: &mut dyn FnMut(&Znaczenia, bool),
        ) -> Result<(c_uint, bool), Blad> {
            if self.z_porcji == self.porcja.znakow
                && let Some(p) = self.dalsze.next()
            {
                if !p.przypisz.is_empty() {
                    zmien(&p.przypisz, self.wyszlo > 0);
                }
                self.porcja = p;
                self.z_porcji = 0;
            }
            self.krok()?;
            self.z_porcji += 1;
            Ok(match self.porcja.kody.get(&keysym(&z.to_string())) {
                Some(kod) => (*kod as c_uint, false),
                None => self.uklad[&z],
            })
        }

        /// Następny znak albo klawisz wychodzi, o ile jest na niego czas. Po limicie wtyczki silnik ginąłby w połowie
        /// tekstu, a agent, który nie wie, ile weszło, wpisałby go drugi raz.
        fn krok(&mut self) -> Result<(), Blad> {
            if Instant::now() >= self.koniec {
                return Err(Blad::odmowa(format!(
                    "pisz: zabrakło czasu, wpisane {} z {} znaków; zobacz pole i dopisz samą resztę",
                    self.wyszlo, self.razem
                )));
            }
            self.wyszlo += 1;
            Ok(())
        }
    }

    fn keysym(z: &str) -> c_ulong {
        let Some(znak) = z.chars().next() else {
            return 0;
        };
        let o = znak as u32;
        if (0x20..=0x7E).contains(&o) || (0xA0..=0xFF).contains(&o) {
            c_ulong::from(o)
        } else {
            c_ulong::from(0x0100_0000u32 + o)
        }
    }

    impl X11 {
        fn nowy(ekran: &str) -> Result<Self, Blad> {
            let x11 = Xlib::wczytaj().ok_or_else(|| Blad::runtime("brak libX11"))?;
            let xt = XtstLib::wczytaj().ok_or_else(|| Blad::runtime("brak libXtst"))?;
            let nazwa = CString::new(ekran).map_err(|_| Blad::runtime(format!("nie ma dostępu do ekranu {ekran} (X11)")))?;
            let d = unsafe { (x11.open_display)(nazwa.as_ptr()) };
            if d.is_null() {
                return Err(Blad::runtime(format!("nie ma dostępu do ekranu {ekran} (X11)")));
            }
            let mut a0: c_int = 0;
            let mut a1: c_int = 0;
            let mut a2: c_int = 0;
            let mut a3: c_int = 0;
            let ok = unsafe { (xt.query_extension)(d, &mut a0, &mut a1, &mut a2, &mut a3) };
            if ok == 0 {
                return Err(Blad::runtime(format!("ekran {ekran} nie ma rozszerzenia XTEST")));
            }
            let mut lo: c_int = 0;
            let mut hi: c_int = 0;
            unsafe { (x11.display_keycodes)(d, &mut lo, &mut hi) };
            Ok(X11 {
                x11,
                xt,
                d,
                kmin: lo,
                kmax: hi,
            })
        }

        fn sync(&self) {
            unsafe { (self.x11.sync)(self.d, 0) };
        }

        /// Znaki X na poziomach kolejnych `ile` klawiszy od `kod`.
        fn mapy(&self, kod: c_int, ile: c_int) -> Vec<Vec<c_ulong>> {
            let mut n: c_int = 0;
            let p = unsafe { (self.x11.get_keyboard_mapping)(self.d, kod as u8, ile, &mut n) };
            if p.is_null() {
                return Vec::new();
            }
            let wynik = if n > 0 {
                unsafe { std::slice::from_raw_parts(p, (n * ile) as usize) }
                    .chunks(n as usize)
                    .map(<[c_ulong]>::to_vec)
                    .collect()
            } else {
                Vec::new()
            };
            unsafe { (self.x11.free)(p.cast()) };
            wynik
        }

        fn mapa(&self, kod: c_int) -> Vec<c_ulong> {
            self.mapy(kod, 1).pop().unwrap_or_default()
        }

        fn ruch(&self, x: i32, y: i32) {
            unsafe { (self.xt.fake_motion)(self.d, -1, x, y, 0) };
            self.sync();
        }

        fn przycisk(&self, nr: i32, wcisniety: bool) {
            unsafe { (self.xt.fake_button)(self.d, nr as c_uint, if wcisniety { 1 } else { 0 }, 0) };
            self.sync();
        }

        fn klik(&self, x: i32, y: i32, nr: i32, razy: i32) {
            self.ruch(x, y);
            std::thread::sleep(Duration::from_secs_f64(0.03));
            for _ in 0..razy {
                self.przycisk(nr, true);
                self.przycisk(nr, false);
                std::thread::sleep(Duration::from_secs_f64(0.07));
            }
        }

        fn przewin(&self, kierunek: &str, ile: i32) {
            let nr = match kierunek {
                "gora" => 4,
                "dol" => 5,
                "lewo" => 6,
                "prawo" => 7,
                _ => 5,
            };
            for _ in 0..ile {
                self.przycisk(nr, true);
                self.przycisk(nr, false);
                std::thread::sleep(Duration::from_secs_f64(0.02));
            }
        }

        fn przeciagnij(&self, a: (i32, i32), b: (i32, i32), nr: i32) {
            self.ruch(a.0, a.1);
            std::thread::sleep(Duration::from_secs_f64(0.05));
            self.przycisk(nr, true);
            let kroki = 12i32;
            for i in 1..=kroki {
                let x = a.0 + ((b.0 - a.0) * i).div_euclid(kroki);
                let y = a.1 + ((b.1 - a.1) * i).div_euclid(kroki);
                self.ruch(x, y);
                std::thread::sleep(Duration::from_secs_f64(0.025));
            }
            std::thread::sleep(Duration::from_secs_f64(0.05));
            self.przycisk(nr, false);
        }

        fn kod(&self, nazwa: &str) -> (c_uint, bool) {
            let dlugosc = nazwa.chars().count();
            let mut ks = if dlugosc > 1 {
                let Ok(c) = CString::new(nazwa) else {
                    return (0, false);
                };
                unsafe { (self.x11.string_to_keysym)(c.as_ptr()) }
            } else {
                keysym(nazwa)
            };
            if ks == 0 && dlugosc == 1 {
                ks = keysym(nazwa);
            }
            let kod = if ks != 0 {
                unsafe { (self.x11.keysym_to_keycode)(self.d, ks) }
            } else {
                0
            };
            if kod == 0 {
                return (0, false);
            }
            let mapa = self.mapa(c_int::from(kod));
            if !mapa.is_empty() && mapa[0] == ks {
                return (c_uint::from(kod), false);
            }
            if mapa.len() > 1 && mapa[1] == ks {
                return (c_uint::from(kod), true);
            }
            if dlugosc > 1 {
                return (c_uint::from(kod), false);
            }
            let low_str = nazwa.to_lowercase();
            let low = keysym(&low_str);
            if !mapa.is_empty() && mapa[0] == low {
                return (c_uint::from(kod), nazwa != low_str.as_str());
            }
            (0, false)
        }

        fn klawisz(&self, mody: &[String], klawisz: &[String], razy: i32) -> Result<(), Blad> {
            let mut kody: Vec<c_uint> = Vec::new();
            for m in mody {
                kody.push(self.kod(m).0);
            }
            if let Some(k_name) = klawisz.first() {
                let (k, shift) = self.kod(k_name);
                if k == 0 {
                    return Err(Blad::odmowa(format!("nieznany klawisz: {k_name}")));
                }
                if shift && !mody.iter().any(|m| m == "Shift_L") {
                    kody.push(self.kod("Shift_L").0);
                }
                kody.push(k);
            }
            if kody.contains(&0) {
                return Err(Blad::odmowa("nieznany modyfikator"));
            }
            for _ in 0..razy {
                for k in &kody {
                    unsafe { (self.xt.fake_key)(self.d, *k, 1, 0) };
                }
                for k in kody.iter().rev() {
                    unsafe { (self.xt.fake_key)(self.d, *k, 0, 0) };
                }
                self.sync();
                std::thread::sleep(Duration::from_secs_f64(0.03));
            }
            Ok(())
        }

        fn planuj(&self, tekst: &str, koniec: Instant) -> Pisanie {
            let mapa = self.mapy(self.kmin, self.kmax - self.kmin + 1);
            Pisanie::nowe(tekst, &mapa, self.kmin, koniec, &mut |z| self.kod(z))
        }

        /// Pisze kolejny kawałek tekstu, dla którego powstał `plan`.
        fn pisz(&self, kawalek: &str, plan: &mut Pisanie) -> Result<(), Blad> {
            let shift = self.kod("Shift_L").0;
            for z in kawalek.chars() {
                let (kod, sh) = plan.znak(z, &mut |przypisz, pisane| {
                    if pisane {
                        // programy kończą poprzednią porcję, zanim jej kody zmienią znaczenie
                        std::thread::sleep(Duration::from_secs(1));
                    }
                    for (kod, ks) in przypisz {
                        let tab = [*ks, *ks];
                        unsafe { (self.x11.change_keyboard_mapping)(self.d, *kod, 2, tab.as_ptr(), 1) };
                    }
                    self.sync();
                    std::thread::sleep(Duration::from_secs_f64(0.3));
                })?;
                if sh {
                    unsafe { (self.xt.fake_key)(self.d, shift, 1, 0) };
                }
                unsafe {
                    (self.xt.fake_key)(self.d, kod, 1, 0);
                    (self.xt.fake_key)(self.d, kod, 0, 0);
                }
                if sh {
                    unsafe { (self.xt.fake_key)(self.d, shift, 0, 0) };
                }
                self.sync();
                std::thread::sleep(Duration::from_secs_f64(0.012));
            }
            Ok(())
        }
    }

    // ---------------------------------------------------------------------------------------------- obraz

    #[derive(Clone)]
    struct ObrazRgb {
        w: i32,
        h: i32,
        px: Vec<u8>,
    }

    fn sinc_filter(x: f64) -> f64 {
        if x == 0.0 {
            1.0
        } else {
            let x = x * std::f64::consts::PI;
            x.sin() / x
        }
    }

    fn lanczos_filter(x: f64) -> f64 {
        let x = x.abs();
        if x < 3.0 {
            sinc_filter(x) * sinc_filter(x / 3.0)
        } else {
            0.0
        }
    }

    fn bilinear_filter(x: f64) -> f64 {
        let x = x.abs();
        if x < 1.0 { 1.0 - x } else { 0.0 }
    }

    fn precompute(in_size: i32, out_size: i32, support: f64, filter: fn(f64) -> f64) -> (Vec<(i32, i32)>, Vec<Vec<i32>>) {
        let scale = f64::from(in_size) / f64::from(out_size);
        let filterscale = scale.max(1.0);
        let sup = support * filterscale;
        let ksize = ((sup.ceil() as i32) * 2 + 1).max(0) as usize;
        let mut bounds: Vec<(i32, i32)> = Vec::with_capacity(out_size as usize);
        let mut kk: Vec<Vec<i32>> = Vec::with_capacity(out_size as usize);
        for xx in 0..out_size {
            let center = (f64::from(xx) + 0.5) * scale;
            let ss = 1.0 / filterscale;
            let mut xmin = (center - sup + 0.5) as i32;
            if xmin < 0 {
                xmin = 0;
            }
            let mut xmax = (center + sup + 0.5) as i32;
            if xmax > in_size {
                xmax = in_size;
            }
            xmax -= xmin;
            let mut k = vec![0.0f64; ksize];
            let mut ww = 0.0f64;
            if xmax > 0 {
                for x in 0..xmax {
                    let w = filter((f64::from(x) + f64::from(xmin) - center + 0.5) * ss);
                    k[x as usize] = w;
                    ww += w;
                }
                if ww != 0.0 {
                    for w in k.iter_mut().take(xmax as usize) {
                        *w /= ww;
                    }
                }
            }
            let mut ik = Vec::with_capacity(xmax.max(0) as usize);
            for &kv in k.iter().take(xmax.max(0) as usize) {
                let v = kv * f64::from(1u32 << 22);
                let iv = if v >= 0.0 { (v + 0.5) as i32 } else { (v - 0.5) as i32 };
                ik.push(iv);
            }
            bounds.push((xmin, xmax));
            kk.push(ik);
        }
        (bounds, kk)
    }

    fn resize_rgb(src: &ObrazRgb, out_w: i32, out_h: i32, support: f64, filter: fn(f64) -> f64) -> ObrazRgb {
        if src.w == out_w && src.h == out_h {
            return src.clone();
        }
        let (bx, kx) = precompute(src.w, out_w, support, filter);
        let (by, ky) = precompute(src.h, out_h, support, filter);
        let half = 1i64 << 21;
        let sw = src.w.max(0) as usize;
        let sh = src.h.max(0) as usize;
        let ow = out_w.max(0) as usize;
        let oh = out_h.max(0) as usize;
        let mut tmp = vec![0u8; ow * sh * 3];
        for y in 0..sh {
            let row = y * sw * 3;
            let outrow = y * ow * 3;
            for (x, (&(xmin, xmax), k)) in bx.iter().zip(&kx).enumerate() {
                let mut r: i64 = 0;
                let mut g: i64 = 0;
                let mut b: i64 = 0;
                for (i, &ki) in k.iter().take(xmax.max(0) as usize).enumerate() {
                    let idx = row + (xmin.max(0) as usize + i) * 3;
                    let kk = i64::from(ki);
                    r += i64::from(src.px[idx]) * kk;
                    g += i64::from(src.px[idx + 1]) * kk;
                    b += i64::from(src.px[idx + 2]) * kk;
                }
                let o = outrow + x * 3;
                tmp[o] = ((r + half) >> 22).clamp(0, 255) as u8;
                tmp[o + 1] = ((g + half) >> 22).clamp(0, 255) as u8;
                tmp[o + 2] = ((b + half) >> 22).clamp(0, 255) as u8;
            }
        }
        let mut out = vec![0u8; ow * oh * 3];
        for (y, (&(ymin, ymax), k)) in by.iter().zip(&ky).enumerate() {
            let outrow = y * ow * 3;
            for x in 0..ow {
                let mut r: i64 = 0;
                let mut g: i64 = 0;
                let mut b: i64 = 0;
                for (j, &kj) in k.iter().take(ymax.max(0) as usize).enumerate() {
                    let idx = ((ymin.max(0) as usize + j) * ow + x) * 3;
                    let kk = i64::from(kj);
                    r += i64::from(tmp[idx]) * kk;
                    g += i64::from(tmp[idx + 1]) * kk;
                    b += i64::from(tmp[idx + 2]) * kk;
                }
                let o = outrow + x * 3;
                out[o] = ((r + half) >> 22).clamp(0, 255) as u8;
                out[o + 1] = ((g + half) >> 22).clamp(0, 255) as u8;
                out[o + 2] = ((b + half) >> 22).clamp(0, 255) as u8;
            }
        }
        ObrazRgb {
            w: out_w,
            h: out_h,
            px: out,
        }
    }

    fn convert_l(im: &ObrazRgb) -> Vec<u8> {
        let mut out = Vec::with_capacity((im.w.max(0) * im.h.max(0)) as usize);
        for piksel in im.px.as_chunks::<3>().0 {
            let r = i32::from(piksel[0]);
            let g = i32::from(piksel[1]);
            let b = i32::from(piksel[2]);
            out.push(((r * 19595 + g * 38470 + b * 7471 + 0x8000) >> 16) as u8);
        }
        out
    }

    fn ustaw_piksel(im: &mut ObrazRgb, x: i32, y: i32, kolor: (u8, u8, u8)) {
        if x >= 0 && x < im.w && y >= 0 && y < im.h {
            let o = ((y * im.w + x) * 3) as usize;
            im.px[o] = kolor.0;
            im.px[o + 1] = kolor.1;
            im.px[o + 2] = kolor.2;
        }
    }

    fn rysuj_prostokat_outline(im: &mut ObrazRgb, x0: f64, y0: f64, x1: f64, y1: f64, kolor: (u8, u8, u8)) {
        let mut x0 = x0 as i32;
        let mut y0 = y0 as i32;
        let mut x1 = x1 as i32;
        let mut y1 = y1 as i32;
        if x1 < x0 {
            std::mem::swap(&mut x0, &mut x1);
        }
        if y1 < y0 {
            std::mem::swap(&mut y0, &mut y1);
        }
        let w = im.w;
        let h = im.h;
        let lx0 = x0.max(0);
        let lx1 = x1.min(w - 1);
        if lx0 <= lx1 {
            if y0 >= 0 && y0 < h {
                for x in lx0..=lx1 {
                    ustaw_piksel(im, x, y0, kolor);
                }
            }
            if y1 >= 0 && y1 < h {
                for x in lx0..=lx1 {
                    ustaw_piksel(im, x, y1, kolor);
                }
            }
        }
        let ly0 = y0.max(0);
        let ly1 = y1.min(h - 1);
        if ly0 <= ly1 {
            if x0 >= 0 && x0 < w {
                for y in ly0..=ly1 {
                    ustaw_piksel(im, x0, y, kolor);
                }
            }
            if x1 >= 0 && x1 < w {
                for y in ly0..=ly1 {
                    ustaw_piksel(im, x1, y, kolor);
                }
            }
        }
    }

    fn rysuj_prostokat_fill(im: &mut ObrazRgb, x0: f64, y0: f64, x1: f64, y1: f64, kolor: (u8, u8, u8)) {
        let mut x0 = x0 as i32;
        let mut y0 = y0 as i32;
        let mut x1 = x1 as i32;
        let mut y1 = y1 as i32;
        if x1 < x0 {
            std::mem::swap(&mut x0, &mut x1);
        }
        if y1 < y0 {
            std::mem::swap(&mut y0, &mut y1);
        }
        let w = im.w;
        let h = im.h;
        let x0 = x0.max(0);
        let y0 = y0.max(0);
        let x1 = x1.min(w - 1);
        let y1 = y1.min(h - 1);
        if x0 > x1 || y0 > y1 {
            return;
        }
        for y in y0..=y1 {
            for x in x0..=x1 {
                ustaw_piksel(im, x, y, kolor);
            }
        }
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtGeneric {
        data: *mut c_void,
        finalizer: *mut c_void,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtBbox {
        x_min: c_long,
        y_min: c_long,
        x_max: c_long,
        y_max: c_long,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtBitmap {
        rows: c_uint,
        width: c_uint,
        pitch: c_int,
        buffer: *mut u8,
        num_grays: u16,
        pixel_mode: u8,
        palette_mode: u8,
        palette: *mut c_void,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtGlyphMetrics {
        width: c_long,
        height: c_long,
        hori_bearing_x: c_long,
        hori_bearing_y: c_long,
        hori_advance: c_long,
        vert_bearing_x: c_long,
        vert_bearing_y: c_long,
        vert_advance: c_long,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtVector {
        x: c_long,
        y: c_long,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtGlyphSlot {
        library: *mut c_void,
        face: *mut c_void,
        next: *mut c_void,
        glyph_index: c_uint,
        generic: FtGeneric,
        metrics: FtGlyphMetrics,
        linear_hori_advance: c_long,
        linear_vert_advance: c_long,
        advance: FtVector,
        format: c_uint,
        bitmap: FtBitmap,
        bitmap_left: c_int,
        bitmap_top: c_int,
    }

    #[allow(dead_code)]
    #[repr(C)]
    struct FtFace {
        num_faces: c_long,
        face_index: c_long,
        face_flags: c_long,
        style_flags: c_long,
        num_glyphs: c_long,
        family_name: *const c_char,
        style_name: *const c_char,
        num_fixed_sizes: c_int,
        available_sizes: *mut c_void,
        num_charmaps: c_int,
        charmaps: *mut c_void,
        generic: FtGeneric,
        bbox: FtBbox,
        units_per_em: u16,
        ascender: i16,
        descender: i16,
        height: i16,
        max_advance_width: i16,
        max_advance_height: i16,
        underline_position: i16,
        underline_thickness: i16,
        glyph: *mut FtGlyphSlot,
    }

    #[derive(Clone, Copy)]
    struct FtLib {
        init: unsafe extern "C" fn(*mut *mut c_void) -> c_int,
        new_memory_face:
            unsafe extern "C" fn(*mut c_void, *const u8, c_long, c_long, *mut *mut c_void) -> c_int,
        set_char_size: unsafe extern "C" fn(*mut c_void, c_long, c_long, c_uint, c_uint) -> c_int,
        get_char_index: unsafe extern "C" fn(*mut c_void, c_ulong) -> c_uint,
        load_glyph: unsafe extern "C" fn(*mut c_void, c_uint, i32) -> c_int,
        render_glyph: unsafe extern "C" fn(*mut c_void, c_int) -> c_int,
    }

    impl FtLib {
        fn wczytaj() -> Option<Self> {
            let h = otworz(&["libfreetype.so.6", "libfreetype.so"])?;
            Some(FtLib {
                init: sym!(h, "FT_Init_FreeType", unsafe extern "C" fn(*mut *mut c_void) -> c_int),
                new_memory_face: sym!(
                    h,
                    "FT_New_Memory_Face",
                    unsafe extern "C" fn(*mut c_void, *const u8, c_long, c_long, *mut *mut c_void) -> c_int
                ),
                set_char_size: sym!(
                    h,
                    "FT_Set_Char_Size",
                    unsafe extern "C" fn(*mut c_void, c_long, c_long, c_uint, c_uint) -> c_int
                ),
                get_char_index: sym!(
                    h,
                    "FT_Get_Char_Index",
                    unsafe extern "C" fn(*mut c_void, c_ulong) -> c_uint
                ),
                load_glyph: sym!(h, "FT_Load_Glyph", unsafe extern "C" fn(*mut c_void, c_uint, i32) -> c_int),
                render_glyph: sym!(h, "FT_Render_Glyph", unsafe extern "C" fn(*mut c_void, c_int) -> c_int),
            })
        }
    }

    /// Obraz zrzutu dla modelu: JPEG w base64.
    fn zrzut_jpeg(w: i32, h: i32, rgb: &[u8]) -> Result<String, Blad> {
        let bok = |x: i32| u16::try_from(x).map_err(|e| Blad::runtime(e.to_string()));
        let jpeg = jarvo_konwerter::jpeg_rgb(rgb, bok(w)?, bok(h)?, JAKOSC).map_err(Blad::runtime)?;
        Ok(BASE64.encode(jpeg))
    }

    fn blad_tekstu() -> Blad {
        Blad::runtime("FreeType nie narysował opisów zrzutu (FreeType could not draw the screenshot labels)")
    }

    // Aileron Regular 1.102 (No Rights Reserved) z PIL.ImageFont.load_default(size=12), 12676 bajtów.
    const FONT_AILERON_B64: &str = concat!(
        "AAEAAAAPAIAAAwBwRkZUTYwDlUAAADFoAAAAHEdERUYAqADnAAAo8AAAACRHUE9ThhmITwAAKfgAAAduR1NVQnHxefoAACkUAAAA4k9TLzJovoHLAAABeAAA",
        "AGBjbWFw5lFQMQAAA6gAAAGqZ2FzcP//AAMAACjoAAAACGdseWYmRXoPAAAGQAAAHfhoZWFkE18ayQAAAPwAAAA2aGhlYQboArEAAAE0AAAAJGhtdHjjERZ8",
        "AAAB2AAAAdBsb2NhuOexrgAABVQAAADqbWF4cAC7AEYAAAFYAAAAIG5hbWUr+h5lAAAkOAAAA6Jwb3N0D3oPTQAAJ9wAAAEKAAEAAAABGhxJDqIhXw889QAL",
        "A+gAAAAA0Bqf2QAAAADhCh2h/2r/LgOxAyAAAAAIAAIAAAAAAAAAAQAAA8r/GgAAA7j/av9qA7EAAQAAAAAAAAAAAAAAAAAAAHQAAQAAAHQAQwAFAAAAAAAC",
        "AAAAAQABAAAAQAAAAAAAAAADAfoBkAAFAAgCigJYAAAASwKKAlgAAAFeADIBPgAAAAAFAAAAAAAAAAAAAAcAAAAAAAAAAAAAAABVS1dOAEAAIPsCAwL/GgDI",
        "A8oA5iAAAJMAAAAAAhICsgAAACAAAwH0AAAAAAAAAU0AAADYAAAA8gA5AVMAVgJEAEYCRAA1AuQAKQKOAEAAsAArATsAZAE7AB4CMABVAkQAUADc/+EBEgAg",
        "ANwAJQEv//sCRAApAkQAggJEADwCRAAtAkQAIQJEADkCRAArAkQAMgJEACwCRAAxANwAJQDc/+ECRABnAkQAUAJEAEQB8wAjA1QANgJ/AB0CcwBkArsALwLF",
        "AGQCSwBkAjcAZALGAC8C2gBkAQgAZAIgADcCYQBkAj8AZANiAGQCzgBkAuEALwJWAGQC3QAvAmsAZAJJADQCZAAiAqoAXgJuACADuAAaAnEAGQJFABMCTwAu",
        "ATMAYgEv//sBJwAiAkQAUAH0ADIBLAApAhMAJAJjAEoCEQAeAmcAHgIlAB4BIgAVAmcAHgJRAEoA7gA+AOn/8wIKAEoA9wBGA1cASgJRAEoCSgAeAmMASgJn",
        "AB4BSgBKAcsAGAE5ABQCUABCAgIAAQMRAAEB4v/6AgEAAQHOABQBLwBAAPoAYAEvACECRABNA0YAJAItAHgBKgAcAkQAUAEsAHQAygAgAi0AOQD3ADYA9wAW",
        "AaEANgGhABYCbAAlAYMAeAGDADkA6/9qAhsAFAIKABUB/QAVAAAAAwAAAAMAAAAcAAEAAAAAAKQAAwABAAAAHAAEAIgAAAAeABAAAwAOAH4AqQCrALEAtAC3",
        "ALsgGSAdICYgOiBEISL7Av//AAAAIACpAKsAsAC0ALcAuyAYIBwgJiA5IEQhIvsB////4/+5/7j/tP+y/7D/reBR4E/gR+A14CzfTwVxAAEAAAAAAAAAAAAA",
        "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAAEGAAABAAAAAAAAAAECAAAAAgAAAAAAAAAAAAAAAAAAAAEAAAMEBQYHCAkKCwwNDg8QERITFBUWFxgZGhscHR4fICEi",
        "IyQlJicoKSorLC0uLzAxMjM0NTY3ODk6Ozw9Pj9AQUJDREVGR0hJSktMTU5PUFFSU1RVVldYWVpbXF1eX2BhAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAA",
        "AAAAAAAAAGQAAAAAAAAAYnFmAAAAAABlAAAAAAAAAAAAAAAAAAAAAAAAAAAAY2htAAAAAAAAAABrbGlqAAAAAHAAbm9ycwBnAAAAAAAAAAAAAAAAAAAAAAAA",
        "AAAAAAAAAAAAAAAAAAAAAAAmACYAJgAmAD4AUgCCAMoBCgFOAVwBcgGIAaYBvAHKAdYB6AH2AgwCIAJKAogCpgLWAw4DIgNkA5wDugPUA+gD/AQQBEYEogS8",
        "BPoFJgVSBWoFgAWwBcoF1gX6BhQGJAZMBmgGiga0BuIHGgdUB2YHkAeiB8AH3AfyCAoIHAgqCDoITghcCGoIogjSCPoJKglYCXwJwgnqCgIKKApACl4Klgq8",
        "CtwLDAs8C1YLjAuyC9oL7gwMDCYMSAxgDKAMrAzqDQoNTA1mDYQNoA2uDcAN2g3oDfYODA4iDkoOXA5sDnoOnA7EDvwAAAAFAAAAAAH0ArwAAwAGAAkADAAP",
        "AAAxESERAxMhExcRASELARETAfT6qv6syKr+jgFUqsiqArz9RAGLAP/+1P8B/v3VAP8BLP4CAP8AAgA5//IAuQKyAAMACwAANyMDMwIyFhQGIiY0oE4MZk84",
        "JCQ4JLQB/v3AJDgkJDgAAgBWAeUBPALfAAMABwAAEyMnMxcjJzOmRgpagkYKWgHl+vr6AAAAAAIARgAAAf4CsgAbAB8AAAEHMxUjByM3IwcjNyM1MzcjNTM3",
        "MwczNzMHMxUrAQczAZgdZXEvOi9bLzovWmYdZXEvOi9bLzovWp9bHlsBn4w429vb2ziMONvb29s4jAAAAAMANf+mAg4DDAAfACYALAAAJRQGBxUjNS4BJzMe",
        "ARcRLgE0Njc1MxUeARcjJicVHgEBFBYXNQ4BExU+ATU0Ag5xWDpgcgRcBz41Xl9oVTpVYwpcC1ttXP6cLTQuM5szOrVRZwlOTQZqVzZECAEAGlukZAlOTQdr",
        "UG8O7iNlAQgxNhDlCDj+8/YGOjReAAAAAAUAKf/yArsCvAAHAAsAFQAdACcAABIyFhQGIiY0EyMBMwQiBhUUFjI2NTQSMhYUBiImNDYiBhUUFjI2NTR5iFBQ",
        "iFCVVwHAV/5cOiMjOiPmiFBQiFCxOiMjOiMCvFaSVlaS/ZoCsjIzMC80NC8w/uNWklZWkhozMC80NC8wAAAAAgBA//ICbgLAACIALgAAARUjEQYjIiY1NDY3",
        "LgE1NDYzMhcVJiMiBhUUFhcWOwE1MxUFFBYzMjc1IyIHDgECbmBcYYOOVkg7R4hsQjY4Q0RNRD4SLDxW/pJUXzksPCkUUk0BgUb+zBVUZ0BkDw5RO1huCkUL",
        "QzpCOAMBcHDHRz0J/AIHRQAAAAEAKwHlAIUC3wADAAATIycze0YKWgHl+gAAAAABAGT/sAEXAwwACQAAEzMGEBcjLgE0Nt06dXU6OUBAAwzG/jDGVePs4wAA",
        "AAEAHv+wANEDDAAJAAATMx4BFAYHIzYQHjo5QEA5OnUDDFXj7ONVxgHQAAAAAQBVAFIB2wHbAA4AAAE3FwcXBycHJzcnNxcnMwEtmxOfcTJjYzJxnxObCj4B",
        "KD07KYolmZkliik7PbMAAQBQAFUB9AIlAAsAAAEjFSM1IzUzNTMVMwH0tTq1tTq1AR/KyjjOzgAAAAAB/+H/iACMAGQABAAANwcjNzOMWlFOXVrS3AAAAQAg",
        "AP8A8gE3AAMAABMjNTPy0tIA/zgAAQAl//IApQByAAcAADYyFhQGIiY0STgkJDgkciQ4JCQ4AAAAAf/7/+IBNALQAAMAABcjEzM5Pvs+HgLuAAAAAAIAKf/y",
        "AhsCwAADAAcAABIgECA2IBAgKQHy/g5gATL+zgLA/TJEAkYAAAAAAQCCAAABlgKyAAgAAAERIxEHNTc2MwGWVr6SIygCsv1OAldxW1sWAAEAPAAAAg4CwAAZ",
        "AAA3IRUhNRM+ATU0JiMiDwEjNz4BMzIWFRQGB7kBUv4x+kI2QTt+EAFWAQp8aGVtSl5GRjEA/0RVLzlLmAoKa3FsUkNxXQAAAAEALf/yAhYCwAAqAAABHgEV",
        "FAYjIi8BMxceATMyNjU0KwE1MzI2NTQmIyIGDwEjNz4BMzIWFRQGAYxBSZJo2RUBVgEHV0JBUaQREUBUQzc5TQcBVgEKfGhfcEMBbxJbQl1x0AoKRkZHPn9G",
        "SD80QUVCCgpfbGBPOlgAAAACACEAAAIkArIACgAPAAAlIxUjNSE1ATMRMyMRBg8BAiRXVv6qAVZWV60dHLCurq4rAdn+QgFLMibzAAABADn/8gIZArIAHQAA",
        "ATIWFRQGIyIvATMXFjMyNjU0JiMiByMTIRUhBzc2ATNvd5Fl1RQBVgIad0VSTkVhL1IwAYj+vh8rMAHHgGdtgcUKCoFXTU5bYgGRRvAuHQAAAAACACv/8gIT",
        "AsAAFwAjAAABMhYVFAYjIhE0NjMyFh8BIycmIyIDNzYTMjY1NCYjIgYVFBYBLmp7imr0l3RZdAgBXAIYZ5wKJzU6QVNJSz5SUAHSgWltiQFGxcNlVQoKdv7s",
        "Piz+ZF1LTmJbU0lhAAAAAQAyAAACGgKyAAYAAAEVASMBITUCGv6oXAFL/oECsij9dgJsRgAAAAMALP/xAhgCwAAWACAALAAAAR4BFRQGIyImNTQ2Ny4BNTQ2",
        "MhYVFAYmIgYVFBYyNjU0AzI2NTQmIyIGFRQWAZQ5S5BmbIpPOjA7ecp5P2F8Q0J8RIVJS0pLTEtOAW0TXTxpZ2ZqPF0SE1A3VWVlVTdQ/UU0N0RENzT9/ko+",
        "Ok1NOj1LAAIAMf/yAhkCwAAXACMAAAEyERQGIyImLwEzFxYzMhMHBiMiJjU0NhMyNjU0JiMiBhUUFgEl9Jd0WXQIAVwCGGecCic1SWp7imo+UlBAQVNJAsD+",
        "usXDZVUKCnYBFD4sgWltif5kW1NJYV1LTmIAAAACACX/8gClAiAABwAPAAASMhYUBiImNBIyFhQGIiY0STgkJDgkJDgkJDgkAiAkOCQkOP52JDgkJDgAAAAC",
        "/+H/iAClAiAABwAMAAASMhYUBiImNBMHIzczSTgkJDgkaFpSTl4CICQ4JCQ4/mba5gAAAQBnAB4B+AH0AAYAAAENARUlNSUB+P6qAVb+bwGRAbCmpkbJRMkA",
        "AAIAUAC7AfQBuwADAAcAAAEhNSERITUhAfT+XAGk/lwBpAGDOP8AOAABAEQAHgHVAfQABgAAARUFNS0BNQHV/m8BVv6qAStEyUSmpkYAAAAAAgAj//IB1ALA",
        "ABgAIAAAATIWFRQHDgEHIz4BNz4BNTQmIyIGByM+ARIyFhQGIiY0AQRibmktIAJWBSEqNig+NTlHBFoDezQ4JCQ4JALAZ1BjaS03JS1DMD5LLDQ/SUVgcv2y",
        "JDgkJDgAAAAAAgA2/5gDFgKYADYAQgAAAQMGFRQzMjY1NCYjIg4CFRQWMzI2NxcGIyImNTQ+AjMyFhUUBiMiJwcGIyImNTQ2MzIfATcHNzYmIyIGFRQzMjYC",
        "ej8EJjJJlnBAfGQ+oHtAhjUYg5OPx0h2k06Os3xRWQsVLjY5VHtdPBwJETcJDyUoOkZEJz8B0f74EQ8kZl6EkTFZjVOLlyknMVm1pmCiaTq4lX6CSCknTVRm",
        "mR8wPdYnQzxuSWVGAAIAHQAAAncCsgAHAAoAACUjByMTMxMjATMDAcj+UVz4dO5d/sjPZPT0ArL9TgE6ATQAAAADAGQAAAJMArIAEAAbACcAAAEeARUUBgcG",
        "KwERMzIXFhUUJRUzMjc2NTQnJiMTPgE1NCcmKwEVMzIBvkdHZkwiNt7LOSGq/oeFHBthahIlSTM+cB8Yj5UWAW8QT0VYYgwFArIEF5Fv1eMED2NfDAL93AU+",
        "N24PBP0AAAAAAQAv//ICjwLAABsAAAEyFh8BIycmIyIGFRQWMzI/ATMHDgEjIiY1NDYBdX+PCwFWAiKiaHx5ZaIiAlYBCpWBk6a0AsCAagoKpqN/gaOmCgpl",
        "hcicn8sAAAIAZAAAAp8CsgAMABkAAAEeARUUBgcGKwERMzITPgE1NCYnJisBETMyAY59lJp8IzXN0jUVWmdjWRs5d3I4Aq4QqJWUug8EArL9mQ+PeHGHDgX9",
        "2gAAAAABAGQAAAIvArIACwAAJRUhESEVIRUhFSEVAi/+NQHB/pUBTf6zRkYCskbwRvAAAAABAGQAAAIlArIACQAAExUhFSERIxEhFboBQ/69VgHBAmzwRv7K",
        "ArJGAAAAAAEAL//yAo8CwAAfAAABMxEjNQcGIyImNTQ2MzIWHwEjJyYjIgYVFBYzMjY1IwGP90wfPnWTprSSf48LAVYCIqJofHllVG+hAU3+s3hARsicn8uA",
        "agoKpqN/gaN1XAAAAAEAZAAAAowCsgALAAABESMRIREjETMRIRECjFb+hFZWAXwCsv1OAS7+0gKy/sQBPAAAAAABAGQAAAC6ArIAAwAAMyMRM7pWVgKyAAAB",
        "ADf/8gHoArIAEwAAAREUBw4BIyImLwEzFxYzMjc2NREB6AIFcGpgbQIBVgIHfXQKAQKy/lYxIltob2EpKYyEFD0BpwAAAAABAGQAAAJ0ArIACwAACQEjAwcV",
        "IxEzEQEzATsBJ3ntQlZWAVVlAWH+nwEnR+ACsv6RAW8AAQBkAAACLwKyAAUAACUVIREzEQIv/jVWRkYCsv2UAAABAGQAAAMUArIAFAAAAREjETQ3BgcDIwMm",
        "JxYVESMRMxsBAxRWAiMxemx8NxsCVo7MywKy/U4BY7ZLco7+nAFmoFxLtP6dArL9lwJpAAAAAAEAZAAAAoACsgANAAAhIwEWFREjETMBJjURMwKAhP67A1aE",
        "AUUDVAJeeov+pwKy/aJ5jAFZAAAAAgAv//ICuwLAAAkAEwAAEiAWFRQGICY1NBIyNjU0JiIGFRTbATSsrP7MrNrYenrYegLAxaKhxsahov47nIeIm5uIhwAC",
        "AGQAAAJHArIADgAYAAABHgEVFAYHBisBESMRMzITNjQnJisBETMyAZRUX2VOHzuAVtY7GlxcGDWIiDUCrgtnVlVpCgT+5gKy/rUV1BUF/vgAAAACAC//zAK9",
        "AsAAEgAcAAAlFhcHJiMiBwYjIiY1NDYgFhUUJRQWMjY1NCYiBgI9PUMxUDcfKh8omqysATSs/dR62Hp62HpICTg7NgkHxqGixcWitbWHnJyHiJubAAIAZAAA",
        "AlgCsgAXACMAACUWFyMmJyYnJisBESMRMzIXHgEVFAYHFiUzMjc+ATU0JyYrAQIqDCJfGQwNWhAhglbiOx9QXEY1Tv6bhDATMj1lGSyMtYgtOXR0BwH+1wKy",
        "BApbU0BSESRAAgVAOGoQBAABADT/8gIoAsAAJQAAATIWFyMuASMiBhUUFhceARUUBiMiJiczHgEzMjY1NCYnLgE1NDYBOmd2ClwGS0E6SUNRdW+HZnKKC1wP",
        "WkQ9Uk1cZGuEAsBwXUJHNjQ3OhIbZVZZbm5kREo+NT5DFRdYUFdrAAAAAAEAIgAAAmQCsgAHAAABIxEjESM1IQJk9lb2AkICbP2UAmxGAAEAXv/yAmQCsgAX",
        "AAABERQHDgEiJicmNREzERQXHgEyNjc2NRECZAIIgfCBCAJWAgZYmlgGAgKy/k0qFFxzc1wUKgGz/lUrEkRQUEQSKwGrAAAAAAEAIAAAAnoCsgAGAAAhIwMz",
        "GwEzAYJ07l3N1FwCsv2PAnEAAAEAGgAAA7ECsgAMAAABAyMLASMDMxsBMxsBA7HAcZyicrZikaB0nJkCsv1OAlP9rQKy/ZsCW/2kAmYAAAEAGQAAAm8CsgAL",
        "AAAhCwEjEwMzGwEzAxMCCsrEY/bkYre+Y/D6AST+3AFcAVb+5gEa/q3+oQAAAQATAAACUQKyAAgAAAERIxEDMxsBMwFdVvRjwLphARD+8AEQAaL+sQFPAAAB",
        "AC4AAAI5ArIACQAAJRUhNQEhNSEVAQI5/fUBof57Aen+YUZGQgIqRkX92QAAAAABAGL/sAEFAwwABwAAARUjETMVIxEBBWlpowMMOP0UOANcAAAB//v/4gE0",
        "AtAAAwAABSMDMwE0Pvs+HgLuAAAAAQAi/7AAxQMMAAcAABcjNTMRIzUzxaNpaaNQOALsOAABAFAA1wH0AmgABgAAJQsBIxMzEwGwjY1GsESw1wFZ/qcBkf5v",
        "AAAAAQAy/6oBwv/iAAMAAAUhNSEBwv5wAZBWOAAAAAEAKQJEALYCsgADAAATIycztjhVUAJEbgAAAAACACT/8gHQAiAAHQAlAAAhJwcGIyImNTQ2OwE1NCcm",
        "IyIHIz4BMzIXFh0BFBcnMjY9ASYVFAF6CR0wVUtgkJoiAgdgaQlaBm1Zrg4DCuQ9R+5MOSFQR1tbDiwUUXBUXowfJ8c9SjRORzYSgVwAAAAAAgBK//ICRQLf",
        "ABEAHgAAATIWFRQGIyImLwEVIxEzETc2EzI2NTQmIyIGHQEUFgFUcYCVbiNJEyNWVigySElcU01JXmECIJd4i5QTEDRJAt/+3jkq/hRuZV55ZWsdX14AAQAe",
        "//IB9wIgABgAAAEyFhcjJiMiBhUUFjMyNjczDgEjIiY1NDYBF152DFocbEJXU0A1Rw1aE3pbaoKQAiBoWH5qZm1tPDlaXYuLgZcAAAACAB7/8gIZAt8AEQAe",
        "AAABESM1BwYjIiY1NDYzMhYfAREDMjY9ATQmIyIGFRQWAhlWKDJacYCVbiNJEyOnSV5hQUlcUwLf/SFVOSqXeIuUExA0ARb9VWVrHV9ebmVeeQACAB7/8gH9",
        "AiAAFQAbAAABFAchHgEzMjY3Mw4BIyImNTQ2MzIWJyIGByEmAf0C/oAGUkA1SwlaD4FXbIWObmt45UBVBwEqDQEYFhNjWD84W16Oh3+akU9aU60AAAEAFQAA",
        "ARoC8gAWAAATBh0BMxUjESMRIzUzNTQ3PgEzMhcVJqcDbW1WOTkDB0k8Hx5oAngVITRC/jQBzEIsJRs5PwVHEwAAAAIAHv8uAhkCIAAiAC8AAAERFAcOASMi",
        "LwEzFx4BMzI2NzY9AQcGIyImNTQ2MzIWHwE1AzI2PQE0JiMiBhUUFgIZAQSEdNwRAVcBBU5DTlUDASgyWnGAlW4jSRMjp0leYUFJXFMCEv5wSh1zeq8KCTI8",
        "VU0ZIQk5Kpd4i5QTEDRJ/iJlax1fXm5lXnkAAQBKAAACCgLkABcAAAEWFREjETQnLgEHDgEdASMRMxE3NjMyFgIIAlYCBDs6RVRWViE5UVViAYUbQP7WASQx",
        "GzI7AQJyf+kC5P7TPSxUAAACAD4AAACsAsAABwALAAASMhYUBiImNBMjETNeLiAgLiBiVlYCwCAuICAu/WACEgAC//P/LgCnAsAABwAVAAASMhYUBiImNBcR",
        "FAcGIyInNRY3NjURWS4gIC4gYgMLcRwNSgYCAsAgLiAgLo79wCUbZAJGBzMOHgJEAAAAAQBKAAACCALfAAsAACEnBxUjETMREzMHEwGTwTJWVvdu9/rgN6kC",
        "3/4oAQv6/ugAAQBG//wA3gLfAA8AABMRFBceATcVBiMiJicmNRGcAQIcIxkkKi4CAQLf/bkhERoSBD4EJC8SNAJKAAAAAQBKAAADEAIgACQAAAEWFREjETQn",
        "JiMiFREjETQnJiMiFREjETMVNzYzMhYXNzYzMhYDCwVWBAxedFYEDF50VlYiJko7ThAvJkpEVAGfIjn+vAEcQyRZ1v76ARxDJFnW/voCEk08HzYtRB9HAAAA",
        "AAEASgAAAgoCIAAWAAABFhURIxE0JyYjIgYdASMRMxU3NjMyFgIIAlYCCXBEVVZWITlRVWIBhRtA/tYBJDEbbHR/6QISWz0sVAAAAAACAB7/8gIsAiAABwAR",
        "AAASIBYUBiAmNBIyNjU0JiIGFRSlAQCHh/8Ah7ieWlqeWgIgn/Cfn/D+s3ZfYHV1YF8AAgBK/zwCRQIgABEAHgAAATIWFRQGIyImLwERIxEzFTc2EzI2NTQm",
        "IyIGHQEUFgFUcYCVbiNJEyNWVigySElcU01JXmECIJd4i5QTEDT+8wLWVTkq/hRuZV55ZWsdX14AAgAe/zwCGQIgABEAHgAAAREjEQcGIyImNTQ2MzIWHwE1",
        "AzI2PQE0JiMiBhUUFgIZVigyWnGAlW4jSRMjp0leYUFJXFMCEv0qARk5Kpd4i5QTEDRJ/iJlax1fXm5lXnkAAQBKAAABPgIeAA0AAAEyFxUmBhURIxEzFTc2",
        "ARoWDkdXVlYwIwIeB0EFVlf+0gISU0cYAAEAGP/yAa0CIAAjAAATMhYXIyYjIgYVFBYXHgEVFAYjIiYnMxYzMjY1NCYnLgE1NDbkV2MJWhNdKy04PF1XbVhW",
        "bgxaE2ktOjlEUllkAiBaS2MrJCUoEBlPQkhOVFZoKCUmLhIWSEBIUwAAAAEAFP/4ARQCiQAXAAATERQXHgE3FQYjIiYnJjURIzUzNTMVMxWxAQMmMx8qMjME",
        "AUdHVmMBzP7PGw4mFgY/BSwxDjQBNUJ7e0IAAAABAEL/8gICAhIAFwAAAREjNQcGIyImJyY1ETMRFBceATMyNj0BAgJWITlRT2EKBVYEBkA1RFECEv3uWj4q",
        "TToiOQE+/tIlJC43c4DpAAAAAAEAAQAAAfwCEgAGAAABAyMDMxsBAfzJaclfop8CEv3uAhL+LQHTAAABAAEAAAMLAhIADAAAAQMjCwEjAzMbATMbAQMLqWZ2",
        "dmapY3t0a3Z7AhL97gG+/kICEv5AAcD+QwG9AAAB//oAAAHWAhIACwAAARMjJwcjEwMzFzczARq8ZIuKY763ZoWFYwEO/vLV1QEMAQbNzQAAAQAB/y4B+wIS",
        "ABEAAAEDDgEjIic1FjMyNj8BAzMbAQH72iFZQB8NDRIpNhQH02GenQIS/cFVUAJGASozEwIt/i4B0gABABQAAAGxAg4ACQAAJRUhNQEhNSEVAQGx/mMBNP7i",
        "AYL+zkREQgGIREX+ewAAAAABAED/sAEOAwwALAAAASMiBhUUFxYVFAYHHgEVFAcGFRQWOwEVIyImNTQ3NjU0JzU2NTQnJjU0NjsBAQ4MKiMLDS4pKS4NCyMq",
        "DAtERAwLUlILDERECwLUGBkWTlsgKzUFBTcrIFtOFhkYOC87GFVMIkUIOAhFIkxVGDsvAAAAAAEAYP84AJoDIAADAAAXIxEzmjo6yAPoAAEAIf+wAO8DDAAs",
        "AAATFQYVFBcWFRQGKwE1MzI2NTQnJjU0NjcuATU0NzY1NCYrATUzMhYVFAcGFRTvUgsMREQLDCojCw0uKSkuDQsjKgwLREQMCwF6OAhFIkxVGDsvOBgZFk5b",
        "ICs1BQU3KyBbThYZGDgvOxhVTCJFAAABAE0A3wH2AWQAEwAAATMUIyImJyYjIhUjNDMyFhcWMzIBvjhuGywtQR0xOG4bLC1BHTEBZIURGCNMhREYIwAAAwAk",
        "/94DIgLoAAcAEQApAAAAIBYQBiAmECQgBhUUFiA2NTQlMhYXIyYjIgYUFjMyNjczDgEjIiY1NDYBAQFE3d3+vN0CB/7wubkBELn+xVBnD1wSWDo+QTcqOQZc",
        "EmZWXHN2Aujg/rbg4AFKpr+Mjb6+jYxbWEldV5ZZNShLVn5na34AAgB4AFIB9AGeAAUACwAAAQcXIyc3MwcXIyc3AUqJiUmJifOJiUmJiQGepqampqampqYA",
        "AAIAHAHSAQ4CwAAHAA8AABIyFhQGIiY0NiIGFBYyNjRgakREakSTNCEhNCECwEJqQkJqCiM4IyM4AAAAAAIAUAAAAfQCCwALAA8AAAEzFSMVIzUjNTM1MxMh",
        "NSEBP7W1OrW1OrX+XAGkAVs4tLQ4sP31OAAAAQB0AkQBAQKyAAMAABMjNzOsOD1QAkRuAAAAAAEAIADsAKoBdgAHAAASMhYUBiImNEg6KCg6KAF2KDooKDoA",
        "AAIAOQBSAbUBngAFAAsAACUHIzcnMwUHIzcnMwELiUmJiUkBM4lJiYlJ+KampqampqYAAAABADYB5QDhAt8ABAAAEzczByM2Xk1OXQHv8PoAAQAWAeUAwQLf",
        "AAQAABMHIzczwV5NTl0C1fD6AAIANgHlAYsC3wAEAAkAABM3MwcjPwEzByM2Xk1OXapeTU5dAe/w+grw+gAAAgAWAeUBawLfAAQACQAAEwcjNzMXByM3M8Fe",
        "TU5dql5NTl0C1fD6CvD6AAADACX/8gI1AHIABwAPABcAADYyFhQGIiY0NjIWFAYiJjQ2MhYUBiImNEk4JCQ4JOw4JCQ4JOw4JCQ4JHIkOCQkOCQkOCQkOCQk",
        "OCQkOAAAAAEAeABSAUoBngAFAAABBxcjJzcBSomJSYmJAZ6mpqamAAAAAAEAOQBSAQsBngAFAAAlByM3JzMBC4lJiYlJ+KampgAAAf9qAAABgQKyAAMAACsB",
        "ATM/VwHAVwKyAAAAAAIAFAHIAdwClAAHABQAABMVIxUjNSM1BRUjNwcjJxcjNTMXN9pKMkoByDICKzQqATJLKysClCmjoykBy46KiY3Lm5sAAQAVAAABvALy",
        "ABgAAAERIxEjESMRIzUzNTQ3NjMyFxUmBgcGHQEBvFbCVjk5AxHHHx5iVgcDAg798gHM/jQBzEIOJRuWBUcIJDAVIRYAAAABABX//AHkAvIAJQAAJR4BNxUG",
        "IyImJyY1ESYjIgcGHQEzFSMRIxEjNTM1NDc2MzIXERQBowIcIxkkKi4CAR4nXgwDbW1WLy8DEbNdOmYaEQQ/BCQvEjQCFQZWFSEWQv40AcxCDiUblhP9uSEA",
        "AAAAAAAWAQ4AAQAAAAAAAAATACgAAQAAAAAAAQAHAEwAAQAAAAAAAgAHAGQAAQAAAAAAAwAaAKIA",
        "AQAAAAAABAAHAM0AAQAAAAAABQA8AU8AAQAAAAAABgAP",
        "AawAAQAAAAAACAALAdQAAQAAAAAACQALAfgAAQAAAAAACwAXAjQAAQAAAAAADAAXAnwAAwABBAkAAAAmAAAAAwABBAkAAQAOADwAAwABBAkAAgAOAFQAAwAB",
        "BAkAAwA0AGwAAwABBAkABAAOAL0AAwABBAkABQB4ANUAAwABBAkABgAeAYwAAwABBAkACAAWAbwAAwABBAkACQAWAeAAAwABBAkACwAuAgQAAwABBAkADAAu",
        "AkwATgBvACAAUgBpAGcAaAB0AHMAIABSAGUAcwBlAHIAdgBlAGQALgAATm8gUmlnaHRzIFJlc2VydmVkLgAAQQBpAGwAZQByAG8AbgAAQWlsZXJvbgAAUgBl",
        "AGcAdQBsAGEAcgAAUmVndWxhcgAAMQAuADEAMAAyADsAVQBLAFcATgA7AEEAaQBsAGUAcgBvAG4ALQBSAGUAZwB1AGwAYQByAAAxLjEwMjtVS1dOO0FpbGVy",
        "b24tUmVndWxhcgAAQQBpAGwAZQByAG8AbgAAQWlsZXJvbgAAVgBlAHIAcwBpAG8AbgAgADEALgAxADAAMgA7AFAAUwAgADAAMAAxAC4AMQAwADIAOwBoAG8A",
        "dABjAG8AbgB2ACAAMQAuADAALgA3ADAAOwBtAGEAawBlAG8AdABmAC4AbABpAGIAMgAuADUALgA1ADgAMwAyADkAAFZlcnNpb24gMS4xMDI7UFMgMDAxLjEw",
        "Mjtob3Rjb252IDEuMC43MDttYWtlb3RmLmxpYjIuNS41ODMyOQAAQQBpAGwAZQByAG8AbgAtAFIAZQBnAHUAbABhAHIAAEFpbGVyb24tUmVndWxhcgAAUwBv",
        "AHIAYQAgAFMAYQBnAGEAbgBvAABTb3JhIFNhZ2FubwAAUwBvAHIAYQAgAFMAYQBnAGEAbgBvAABTb3JhIFNhZ2FubwAAaAB0AHQAcAA6AC8ALwB3AHcAdwAu",
        "AGQAbwB0AGMAbwBsAG8AbgAuAG4AZQB0AABodHRwOi8vd3d3LmRvdGNvbG9uLm5ldAAAaAB0AHQAcAA6AC8ALwB3AHcAdwAuAGQAbwB0AGMAbwBsAG8AbgAu",
        "AG4AZQB0AABodHRwOi8vd3d3LmRvdGNvbG9uLm5ldAAAAAACAAAAAAAA/4MAMgAAAAAAAAAAAAAAAAAAAAAAAAAAAHQAAAABAAIAAwAEAAUABgAHAAgACQAK",
        "AAsADAANAA4ADwAQABEAEgATABQAFQAWABcAGAAZABoAGwAcAB0AHgAfACAAIQAiACMAJAAlACYAJwAoACkAKgArACwALQAuAC8AMAAxADIAMwA0ADUANgA3",
        "ADgAOQA6ADsAPAA9AD4APwBAAEEAQgBDAEQARQBGAEcASABJAEoASwBMAE0ATgBPAFAAUQBSAFMAVABVAFYAVwBYAFkAWgBbAFwAXQBeAF8AYABhAIsAqQCD",
        "AJMAjQDDAKoAtgC3ALQAtQCrAL4AvwC8AIwAwADBAAAAAAAB//8AAgABAAAADAAAABwAAAACAAIAAwBxAAEAcgBzAAIABAAAAAIAAAABAAAACgBMAGYAAkRG",
        "TFQADmxhdG4AGgAEAAAAAP//AAEAAAAWAANDQVQgAB5NT0wgABZST00gABYAAP//AAEAAAAA//8AAgAAAAEAAmxpZ2EADmxvY2wAFAAAAAEAAQAAAAEAAAAC",
        "AAYAEAAGAAAAAgASADQABAAAAAEATAADAAAAAgAQABYAAQAcAAAAAQABAE8AAQABAGcAAQABAE8AAwAAAAIAEAAWAAEAHAAAAAEAAQAvAAEAAQBnAAEAAQAv",
        "AAEAGgABAAgAAgAGAAwAcwACAE8AcgACAEwAAQABAEkAAAABAAAACgBGAGAAAkRGTFQADmxhdG4AHAAEAAAAAP//AAIAAAABABYAA0NBVCAAFk1PTCAAFlJP",
        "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",
    );

    #[derive(Clone)]
    struct Glyph {
        adv: i32,
        left: i32,
        top: i32,
        w: i32,
        rows: i32,
        data: Vec<u8>,
    }

    struct Mask {
        w: i32,
        h: i32,
        off_y: i32,
        px: Vec<u8>,
    }

    #[allow(dead_code)]
    struct Obraz {
        ft: FtLib,
        _ft_lib: *mut c_void,
        face: *mut c_void,
        _font: Vec<u8>,
        ascent: i32,
        glyphs: HashMap<char, Glyph>,
    }

    impl Obraz {
        fn nowy() -> Result<Self, Blad> {
            let ft = FtLib::wczytaj().ok_or_else(|| brak_biblioteki("libfreetype"))?;
            let mut ft_lib: *mut c_void = std::ptr::null_mut();
            if unsafe { (ft.init)(&mut ft_lib) } != 0 || ft_lib.is_null() {
                return Err(blad_tekstu());
            }
            let font = BASE64.decode(FONT_AILERON_B64).map_err(|_| blad_tekstu())?;
            let mut face: *mut c_void = std::ptr::null_mut();
            let ok = unsafe {
                (ft.new_memory_face)(
                    ft_lib,
                    font.as_ptr(),
                    font.len() as c_long,
                    0,
                    &mut face,
                )
            };
            if ok != 0 || face.is_null() {
                return Err(blad_tekstu());
            }
            if unsafe { (ft.set_char_size)(face, 0, 12 * 64, 72, 72) } != 0 {
                return Err(blad_tekstu());
            }
            let face_ref = unsafe { &*(face as *const FtFace) };
            let upem = f64::from(face_ref.units_per_em).max(1.0);
            let ascent = (f64::from(face_ref.ascender) * 12.0 / upem).ceil() as i32;
            Ok(Obraz {
                ft,
                _ft_lib: ft_lib,
                face,
                _font: font,
                ascent,
                glyphs: HashMap::new(),
            })
        }

        fn glyph(&mut self, ch: char) -> Result<Glyph, Blad> {
            if let Some(g) = self.glyphs.get(&ch) {
                return Ok(g.clone());
            }
            let gid = unsafe { (self.ft.get_char_index)(self.face, ch as c_ulong) };
            if unsafe { (self.ft.load_glyph)(self.face, gid, 0) } != 0 {
                return Err(blad_tekstu());
            }
            let slot_ptr = unsafe { (*(self.face as *const FtFace)).glyph };
            if slot_ptr.is_null() {
                return Err(blad_tekstu());
            }
            let slot = unsafe { &*slot_ptr };
            let adv = (slot.metrics.hori_advance as f64 / 64.0).round() as i32;
            let left = slot.bitmap_left;
            let top = slot.bitmap_top;
            if unsafe { (self.ft.render_glyph)(slot_ptr.cast(), 0) } != 0 {
                return Err(blad_tekstu());
            }
            let slot = unsafe { &*slot_ptr };
            let bm = &slot.bitmap;
            let rows = bm.rows as i32;
            let width = bm.width as i32;
            let mut data = Vec::new();
            if rows > 0 && width > 0 && !bm.buffer.is_null() {
                let pitch = bm.pitch.unsigned_abs() as usize;
                data.resize((rows * width) as usize, 0);
                for y in 0..rows as usize {
                    let src = unsafe {
                        std::slice::from_raw_parts(bm.buffer.add(y * pitch), width as usize)
                    };
                    data[y * width as usize..(y + 1) * width as usize].copy_from_slice(src);
                }
            }
            let g = Glyph {
                adv,
                left,
                top,
                w: width,
                rows,
                data,
            };
            self.glyphs.insert(ch, g.clone());
            Ok(g)
        }

        fn text_length(&mut self, tekst: &str) -> Result<i32, Blad> {
            let mut suma = 0i32;
            for ch in tekst.chars() {
                suma += self.glyph(ch)?.adv;
            }
            Ok(suma)
        }

        fn render_text(&mut self, tekst: &str, start_x: f64, start_y: f64) -> Result<Mask, Blad> {
            let mut gs: Vec<Glyph> = Vec::new();
            for ch in tekst.chars() {
                gs.push(self.glyph(ch)?);
            }
            let adv_total: i32 = gs.iter().map(|g| g.adv).sum();
            let mut x = 0i32;
            let mut maxx = 0i32;
            let mut max_top = 0i32;
            for g in &gs {
                maxx = maxx.max(x + g.left + g.w);
                x += g.adv;
                max_top = max_top.max(g.top);
            }
            let mut height = 0i32;
            for g in &gs {
                height = height.max(g.rows + (max_top - g.top));
            }
            let width = adv_total.max(maxx);
            let off_y = self.ascent - max_top;
            let qx = (start_x * 64.0 + 0.5).floor();
            let qy = (start_y * 64.0 + 0.5).floor();
            let shift_x = if qx >= 32.0 { 1 } else { 0 };
            let shift_y = if qy > 32.0 { 1 } else { 0 };
            let pad_x = if start_x > 0.0 { 1 } else { 0 };
            let pad_y = if start_y > 0.0 { 1 } else { 0 };
            let cw = width + pad_x;
            let ch = height + pad_y;
            let mut canvas = vec![0u8; (cw.max(0) * ch.max(0)) as usize];
            let mut cursor = 0i32;
            for g in &gs {
                let y_base = shift_y + (max_top - g.top);
                if g.w > 0 && g.rows > 0 {
                    let szer = g.w as usize;
                    for (gy, wiersz) in g.data.chunks_exact(szer).take(g.rows as usize).enumerate() {
                        let cy = y_base + gy as i32;
                        if cy < 0 || cy >= ch {
                            continue;
                        }
                        for (gx, &v) in wiersz.iter().enumerate() {
                            if v == 0 {
                                continue;
                            }
                            let cx = cursor + g.left + gx as i32 + shift_x;
                            if cx < 0 || cx >= cw {
                                continue;
                            }
                            let idx = (cy * cw + cx) as usize;
                            let old = u32::from(canvas[idx]);
                            let new = old + (u32::from(v) * (255 - old) + 127) / 255;
                            canvas[idx] = new.min(255) as u8;
                        }
                    }
                }
                cursor += g.adv;
            }
            Ok(Mask {
                w: cw,
                h: ch,
                off_y,
                px: canvas,
            })
        }

        fn miniatura(&self, im: &ObrazRgb) -> Vec<u8> {
            let maly = resize_rgb(im, MINIATURA.0, MINIATURA.1, 1.0, bilinear_filter);
            convert_l(&maly)
        }

        fn zrzut(
            &mut self,
            mut im: ObrazRgb,
            skala_obrazu: f64,
            przesun: (i32, i32),
            elementy: &[Element],
            numery: bool,
        ) -> Result<(String, i32, i32), Blad> {
            if numery && !elementy.is_empty() {
                let sk = skala_obrazu;
                for e in elementy {
                    let b = e.ekran;
                    let x0 = (f64::from(b.0) - f64::from(przesun.0)) / sk;
                    let y0 = (f64::from(b.1) - f64::from(przesun.1)) / sk;
                    let x1 = (f64::from(b.0 + b.2) - f64::from(przesun.0)) / sk;
                    let y1 = (f64::from(b.1 + b.3) - f64::from(przesun.1)) / sk;
                    if x1 < 0.0 || y1 < 0.0 || x0 > f64::from(im.w) || y0 > f64::from(im.h) {
                        continue;
                    }
                    rysuj_prostokat_outline(&mut im, x0, y0, x1, y1, (230, 30, 60));
                    let t = e.n.to_string();
                    let tw = self.text_length(&t)? + 4;
                    let lx = x0.max(0.0);
                    let ly = if y0 >= 13.0 { (y0 - 13.0).max(0.0) } else { y0.max(0.0) };
                    rysuj_prostokat_fill(
                        &mut im,
                        lx,
                        ly,
                        lx + f64::from(tw),
                        ly + 13.0,
                        (230, 30, 60),
                    );
                    let x_tekst = lx + 2.0;
                    let y_tekst = ly;
                    let fx = x_tekst - x_tekst.trunc();
                    let fy = y_tekst - y_tekst.trunc();
                    let mask = self.render_text(&t, fx, fy)?;
                    let px = x_tekst as i32;
                    let py = y_tekst as i32 + mask.off_y;
                    if mask.w > 0 && mask.h > 0 {
                        let szer = mask.w as usize;
                        for (my, wiersz) in mask.px.chunks_exact(szer).take(mask.h as usize).enumerate() {
                            let y = py + my as i32;
                            if y < 0 || y >= im.h {
                                continue;
                            }
                            for (mx, &a_byte) in wiersz.iter().enumerate() {
                                let a = u32::from(a_byte);
                                if a == 0 {
                                    continue;
                                }
                                let x = px + mx as i32;
                                if x < 0 || x >= im.w {
                                    continue;
                                }
                                let o = ((y * im.w + x) * 3) as usize;
                                for k in 0..3 {
                                    let bg = u32::from(im.px[o + k]);
                                    im.px[o + k] =
                                        ((bg * (255 - a) + 255 * a + 127) / 255) as u8;
                                }
                            }
                        }
                    }
                }
            }
            Ok((zrzut_jpeg(im.w, im.h, &im.px)?, im.w, im.h))
        }
    }

    #[derive(Clone)]
    struct Element {
        n: i64,
        rola: String,
        nazwa: String,
        wartosc: Option<String>,
        stany: Vec<String>,
        x: i64,
        y: i64,
        ekran: (c_int, c_int, c_int, c_int),
        acc: Obiekt,
    }

    fn linia_elementu(e: &Element) -> String {
        let mut s = format!("[{}] {}", e.n, rola_pl(&e.rola));
        if !e.nazwa.is_empty() {
            s.push_str(&format!(" „{}”", e.nazwa));
        }
        if let Some(w) = &e.wartosc
            && !w.is_empty()
        {
            s.push_str(&format!(" = „{w}”"));
        }
        if !e.stany.is_empty() {
            s.push_str(&format!(" ({})", e.stany.join(", ")));
        }
        s.push_str(&format!(" @{},{}", e.x, e.y));
        s
    }

    #[derive(Clone, Copy, Default)]
    struct Stany {
        showing: bool,
        focused: bool,
        checked: bool,
        selected: bool,
        expanded: bool,
        enabled: bool,
        sensitive: bool,
        active: bool,
        defunct: bool,
    }

    struct OpisOkna {
        id: String,
        tytul: String,
        program: String,
        x: i64,
        y: i64,
        szer: i64,
        wys: i64,
        aktywne: bool,
        zminimalizowane: bool,
    }

    struct Pulpit {
        ekran: String,
        gdk: GdkLib,
        pixbuf: PixbufLib,
        glib: GlibLib,
        gobject: GObjectLib,
        wnck: WnckLib,
        atspi: AtspiLib,
        gio: Option<GioLib>,
        x: X11,
        root: *mut c_void,
        wnck_screen: *mut c_void,
        w: i32,
        h: i32,
        skala: f64,
        elementy: BTreeMap<i64, Element>,
        ucieto: i64,
        wezly: Option<usize>,
        obraz: Option<Obraz>,
    }

    /// Program działa dalej sam, a silnik odbiera jego koniec: bez tego zamknięty zostaje procesem zombie.
    fn odbierz_w_tle(mut proc: std::process::Child) {
        std::thread::spawn(move || proc.wait());
    }

    fn wnck_str(p: *const c_char) -> Option<String> {
        if p.is_null() {
            None
        } else {
            Some(unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned())
        }
    }

    impl Pulpit {
        fn nowy(ekran: &str, argv: &[String]) -> Result<Self, Blad> {
            let c_display = CString::new("DISPLAY").expect("DISPLAY");
            let c_ekran = CString::new(ekran).map_err(|_| Blad::runtime("embedded null byte"))?;
            unsafe { libc::setenv(c_display.as_ptr(), c_ekran.as_ptr(), 1) };
            let gdk = GdkLib::wczytaj().ok_or_else(|| brak_biblioteki("libgdk-3"))?;
            // Python `Gdk.init_check(sys.argv)` przy imporcie Gdk (legacy_autoinit) otwiera ekran z DISPLAY/--display.
            let mut argumenty: Vec<CString> = Vec::with_capacity(argv.len() + 1);
            argumenty.push(CString::new("jarvo skrypt silnik").expect("argv0"));
            for a in argv {
                argumenty.push(CString::new(a.as_str()).map_err(|_| Blad::runtime("embedded null byte"))?);
            }
            let mut wskazniki: Vec<*mut c_char> =
                argumenty.iter().map(|c| c.as_ptr() as *mut c_char).collect();
            wskazniki.push(std::ptr::null_mut());
            let mut argc = argumenty.len() as c_int;
            unsafe {
                (gdk.init_check)(&mut argc, &mut wskazniki.as_mut_ptr());
            }
            let display = unsafe { (gdk.display_get_default)() };
            if display.is_null() {
                return Err(Blad::runtime(format!("nie ma dostępu do ekranu {ekran} (Gdk)")));
            }
            let x = X11::nowy(ekran)?;
            let root = unsafe { (gdk.get_default_root_window)() };
            if root.is_null() {
                return Err(Blad::runtime(format!("nie ma dostępu do ekranu {ekran} (Gdk)")));
            }
            let w = unsafe { (gdk.window_get_width)(root) };
            let h = unsafe { (gdk.window_get_height)(root) };
            let skala = (f64::from(w) / f64::from(SZER_OBRAZU)).max(1.0);
            let pixbuf = PixbufLib::wczytaj().ok_or_else(|| brak_biblioteki("libgdk_pixbuf-2.0"))?;
            let glib = GlibLib::wczytaj().ok_or_else(|| brak_biblioteki("libglib-2.0"))?;
            let gobject = GObjectLib::wczytaj().ok_or_else(|| brak_biblioteki("libgobject-2.0"))?;
            let wnck = WnckLib::wczytaj().ok_or_else(|| brak_biblioteki("libwnck-3"))?;
            let atspi = AtspiLib::wczytaj().ok_or_else(|| brak_biblioteki("libatspi"))?;
            let gio = GioLib::wczytaj();
            let wnck_screen = unsafe { (wnck.screen_get_default)() };
            if wnck_screen.is_null() {
                return Err(Blad::runtime("brak ekranu Wnck"));
            }
            let p = Pulpit {
                ekran: ekran.to_owned(),
                gdk,
                pixbuf,
                glib,
                gobject,
                wnck,
                atspi,
                gio,
                x,
                root,
                wnck_screen,
                w,
                h,
                skala,
                elementy: BTreeMap::new(),
                ucieto: 0,
                wezly: None,
                obraz: None,
            };
            p.wlacz_dostepnosc();
            Ok(p)
        }

        fn obiekt(&self, p: *mut c_void) -> Obiekt {
            Obiekt::nowy(p, self.gobject.ref_, self.gobject.unref)
        }

        fn blad_clear(&self, err: &mut *mut c_void) {
            if !err.is_null() {
                unsafe { (self.glib.error_free)(*err) };
                *err = std::ptr::null_mut();
            }
        }

        fn c_str_free(&self, p: *mut c_char) -> String {
            if p.is_null() {
                return String::new();
            }
            let s = unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned();
            unsafe { (self.glib.free)(p.cast()) };
            s
        }

        fn wlacz_dostepnosc(&self) {
            let Some(gio) = self.gio else {
                return;
            };
            let mut err: *mut c_void = std::ptr::null_mut();
            let bus = unsafe { (gio.bus_get_sync)(2, std::ptr::null_mut(), &mut err) };
            if !bus.is_null() {
                let fmt = CString::new("(ssv)").expect("format");
                let status = CString::new("org.a11y.Status").expect("status");
                let enabled = CString::new("IsEnabled").expect("enabled");
                let val = unsafe { (self.glib.variant_new_boolean)(1) };
                let params = unsafe {
                    (self.glib.variant_new)(fmt.as_ptr(), status.as_ptr(), enabled.as_ptr(), val)
                };
                let bus_name = CString::new("org.a11y.Bus").expect("bus");
                let path = CString::new("/org/a11y/bus").expect("path");
                let iface = CString::new("org.freedesktop.DBus.Properties").expect("iface");
                let method = CString::new("Set").expect("method");
                let mut err2: *mut c_void = std::ptr::null_mut();
                let ret = unsafe {
                    (gio.connection_call_sync)(
                        bus,
                        bus_name.as_ptr(),
                        path.as_ptr(),
                        iface.as_ptr(),
                        method.as_ptr(),
                        params,
                        std::ptr::null(),
                        0,
                        2000,
                        std::ptr::null_mut(),
                        &mut err2,
                    )
                };
                if !ret.is_null() {
                    unsafe { (self.glib.variant_unref)(ret) };
                }
                if !err2.is_null() {
                    unsafe { (self.glib.error_free)(err2) };
                }
                unsafe { (self.gobject.unref)(bus) };
            }
            if !err.is_null() {
                unsafe { (self.glib.error_free)(err) };
            }
        }

        fn na_obraz(&self, x: f64, y: f64) -> (i32, i32) {
            (
                round_py(x / self.skala),
                round_py(y / self.skala),
            )
        }

        fn na_ekran_wartosci(&self, xv: &Value, yv: &Value) -> Result<(i32, i32), Blad> {
            let x = liczba_python(xv).unwrap_or(0.0);
            let y = liczba_python(yv).unwrap_or(0.0);
            let sx = round_py(x * self.skala);
            let sy = round_py(y * self.skala);
            if !(0 <= sx && sx < self.w && 0 <= sy && sy < self.h) {
                return Err(Blad::odmowa(format!(
                    "punkt {},{} poza ekranem (obraz {}×{})",
                    tekst_pythona(xv),
                    tekst_pythona(yv),
                    self.szer_obr(),
                    self.wys_obr()
                )));
            }
            Ok((sx, sy))
        }

        fn szer_obr(&self) -> i32 {
            round_py(f64::from(self.w) / self.skala)
        }

        fn wys_obr(&self) -> i32 {
            round_py(f64::from(self.h) / self.skala)
        }

        fn odswiez(&self) {
            let ctx = unsafe { (self.glib.main_context_default)() };
            for _ in 0..500 {
                if unsafe { (self.glib.main_context_iteration)(ctx, 0) } == 0 {
                    break;
                }
            }
            unsafe { (self.wnck.screen_force_update)(self.wnck_screen) };
        }

        fn okna(&self) -> Vec<*mut c_void> {
            self.odswiez();
            let mut node = unsafe { (self.wnck.screen_get_windows_stacked)(self.wnck_screen) };
            let mut wynik = Vec::new();
            while !node.is_null() {
                let w = unsafe { (*node).data };
                if !w.is_null() {
                    let typ = unsafe { (self.wnck.window_get_window_type)(w) };
                    if matches!(typ, 0 | 3 | 6) {
                        wynik.push(w);
                    }
                }
                node = unsafe { (*node).next };
            }
            wynik
        }

        fn aktywne(&self) -> *mut c_void {
            self.odswiez();
            unsafe { (self.wnck.screen_get_active_window)(self.wnck_screen) }
        }

        fn w_name(&self, w: *mut c_void) -> Option<String> {
            wnck_str(unsafe { (self.wnck.window_get_name)(w) })
        }

        fn w_class_group(&self, w: *mut c_void) -> Option<String> {
            wnck_str(unsafe { (self.wnck.window_get_class_group_name)(w) })
        }

        fn w_class_instance(&self, w: *mut c_void) -> Option<String> {
            wnck_str(unsafe { (self.wnck.window_get_class_instance_name)(w) })
        }

        fn w_geometry(&self, w: *mut c_void) -> (c_int, c_int, c_int, c_int) {
            let mut x: c_int = 0;
            let mut y: c_int = 0;
            let mut ww: c_int = 0;
            let mut hh: c_int = 0;
            unsafe { (self.wnck.window_get_geometry)(w, &mut x, &mut y, &mut ww, &mut hh) };
            (x, y, ww, hh)
        }

        fn w_xid(&self, w: *mut c_void) -> c_ulong {
            unsafe { (self.wnck.window_get_xid)(w) }
        }

        fn w_pid(&self, w: *mut c_void) -> c_int {
            unsafe { (self.wnck.window_get_pid)(w) }
        }

        fn w_type(&self, w: *mut c_void) -> c_int {
            unsafe { (self.wnck.window_get_window_type)(w) }
        }

        fn w_active(&self, w: *mut c_void) -> bool {
            unsafe { (self.wnck.window_is_active)(w) != 0 }
        }

        fn w_minimized(&self, w: *mut c_void) -> bool {
            unsafe { (self.wnck.window_is_minimized)(w) != 0 }
        }

        fn czas_x(&self) -> c_uint {
            unsafe { (self.gdk.x11_get_server_time)(self.root) }
        }

        fn aktywuj(&self, w: *mut c_void) {
            let czas = self.czas_x();
            if self.w_minimized(w) {
                unsafe { (self.wnck.window_unminimize)(w, czas) };
            }
            unsafe { (self.wnck.window_activate)(w, self.czas_x()) };
            for _ in 0..15 {
                std::thread::sleep(Duration::from_secs_f64(0.05));
                let a = self.aktywne();
                if !a.is_null() && self.w_xid(a) == self.w_xid(w) {
                    return;
                }
            }
        }

        fn zakazane(&self, w: *mut c_void) -> Option<String> {
            if w.is_null() {
                return None;
            }
            let klasa = format!(
                "{} {}",
                self.w_class_group(w).unwrap_or_default(),
                self.w_class_instance(w).unwrap_or_default()
            );
            if TERMINALE.is_match(&klasa) {
                return Some(format!(
                    "okno „{}” to terminal albo uruchamianie poleceń: polecenia dajesz narzędziem terminal",
                    napis(&self.w_name(w).unwrap_or_default(), 40)
                ));
            }
            let pid = self.w_pid(w);
            let cmd = std::fs::read(format!("/proc/{pid}/cmdline")).unwrap_or_default();
            if cmd.windows(15).any(|x| x == b"komputer/profil".as_slice()) {
                return Some(
                    "to okno Komputera Jarva: strony w nim obsługujesz narzędziem komputer".to_owned(),
                );
            }
            None
        }

        fn okno_w_punkcie(&self, sx: i32, sy: i32) -> *mut c_void {
            for w in self.okna().into_iter().rev() {
                if self.w_minimized(w) {
                    continue;
                }
                let (x, y, ww, hh) = self.w_geometry(w);
                if x <= sx && sx < x + ww && y <= sy && sy < y + hh {
                    return w;
                }
            }
            std::ptr::null_mut()
        }

        fn znajdz_okno(&self, wzor_val: Option<&Value>) -> Result<*mut c_void, Blad> {
            let wzor = system::py_strip(&str_or_empty(wzor_val)).to_owned();
            if wzor.is_empty() {
                return Err(Blad::odmowa(
                    "podaj `okno`: fragment tytułu albo id z akcji okna",
                ));
            }
            let okna = self.okna();
            let wzor_lower = wzor.to_lowercase();
            for &w in &okna {
                if format!("{:#x}", self.w_xid(w)) == wzor_lower {
                    return Ok(w);
                }
            }
            let pasuje: Vec<*mut c_void> = okna
                .into_iter()
                .filter(|&w| {
                    self.w_name(w)
                        .unwrap_or_default()
                        .to_lowercase()
                        .contains(&wzor_lower)
                })
                .collect();
            if pasuje.is_empty() {
                return Err(Blad::odmowa(format!(
                    "nie ma okna z „{wzor}” w tytule; akcja okna pokaże listę"
                )));
            }
            Ok(*pasuje.last().unwrap())
        }

        fn okno_opis(&self, w: *mut c_void) -> OpisOkna {
            let (x, y, ww, hh) = self.w_geometry(w);
            let (ox, oy) = self.na_obraz(f64::from(x), f64::from(y));
            OpisOkna {
                id: format!("{:#x}", self.w_xid(w)),
                tytul: self.w_name(w).unwrap_or_default(),
                program: self.w_class_group(w).unwrap_or_default(),
                x: i64::from(ox),
                y: i64::from(oy),
                szer: (f64::from(ww) / self.skala) as i64,
                wys: (f64::from(hh) / self.skala) as i64,
                aktywne: self.w_active(w),
                zminimalizowane: self.w_minimized(w),
            }
        }

        fn pobierz_obraz(&self, x: i32, y: i32, w: i32, h: i32) -> Result<ObrazRgb, Blad> {
            let p = unsafe { (self.gdk.pixbuf_get_from_window)(self.root, x, y, w, h) };
            if p.is_null() {
                return Err(Blad::Inny {
                    typ: "AttributeError",
                    tekst: "'NoneType' object has no attribute 'get_has_alpha'".to_owned(),
                });
            }
            let pb = self.obiekt(p);
            let _has_alpha = unsafe { (self.pixbuf.get_has_alpha)(pb.p) } != 0;
            let width = unsafe { (self.pixbuf.get_width)(pb.p) };
            let height = unsafe { (self.pixbuf.get_height)(pb.p) };
            let channels = unsafe { (self.pixbuf.get_n_channels)(pb.p) };
            let stride = unsafe { (self.pixbuf.get_rowstride)(pb.p) };
            let pixels = unsafe { (self.pixbuf.get_pixels)(pb.p) };
            if width <= 0 || height <= 0 || channels < 3 || pixels.is_null() {
                return Err(Blad::runtime("brak danych zrzutu ekranu"));
            }
            let mut px = Vec::with_capacity((width * height * 3) as usize);
            for yy in 0..height {
                let row = unsafe { pixels.offset((yy as isize) * (stride as isize)) };
                for xx in 0..width {
                    let o = unsafe { row.add((xx * channels) as usize) };
                    let r = unsafe { *o };
                    let g = unsafe { *o.add(1) };
                    let b = unsafe { *o.add(2) };
                    px.push(r);
                    px.push(g);
                    px.push(b);
                }
            }
            Ok(ObrazRgb { w: width, h: height, px })
        }

        fn obraz_lib(&mut self) -> Result<&mut Obraz, Blad> {
            if self.obraz.is_none() {
                self.obraz = Some(Obraz::nowy()?);
            }
            Ok(self.obraz.as_mut().expect("obraz"))
        }

        fn miniatura(&mut self) -> Result<Vec<u8>, Blad> {
            let im = self.pobierz_obraz(0, 0, self.w, self.h)?;
            let lib = self.obraz_lib()?;
            Ok(lib.miniatura(&im))
        }

        fn zrzut(
            &mut self,
            elementy: &[Element],
            obszar: Option<&Value>,
            numery: bool,
        ) -> Result<(Option<String>, i32, i32), Blad> {
            let skala = self.skala;
            let sw = self.w;
            let sh = self.h;
            let (im, sk, przesun) = if let Some(obs) = obszar {
                let arr = match obs {
                    Value::Array(arr) => arr,
                    _ => {
                        return Err(Blad::odmowa(
                            "obszar: [x, y, szerokość, wysokość] w pikselach obrazu",
                        ));
                    }
                };
                if arr.len() != 4 {
                    return Err(Blad::odmowa(
                        "obszar: [x, y, szerokość, wysokość] w pikselach obrazu",
                    ));
                }
                let (ox, oy) = self.na_ekran_wartosci(&arr[0], &arr[1])?;
                let x = liczba_python(&arr[0]).unwrap_or(0.0);
                let y = liczba_python(&arr[1]).unwrap_or(0.0);
                let ww = liczba_python(&arr[2]).unwrap_or(0.0);
                let hh = liczba_python(&arr[3]).unwrap_or(0.0);
                let ex = sw.min(((x + ww) * skala) as i32);
                let ey = sh.min(((y + hh) * skala) as i32);
                if ex - ox < 8 || ey - oy < 8 {
                    return Err(Blad::odmowa(
                        "obszar: za mały (x, y, szerokość, wysokość w pikselach obrazu)",
                    ));
                }
                let mut im = self.pobierz_obraz(ox, oy, ex - ox, ey - oy)?;
                let mut sk2 = 1.0f64;
                if im.w > SZER_OBRAZU {
                    sk2 = f64::from(im.w) / f64::from(SZER_OBRAZU);
                    let nh = (f64::from(im.h) / sk2) as i32;
                    let mniejszy = resize_rgb(&im, SZER_OBRAZU, nh, 3.0, lanczos_filter);
                    im = mniejszy;
                }
                (im, sk2, (ox, oy))
            } else {
                let im0 = self.pobierz_obraz(0, 0, sw, sh)?;
                let ow = self.szer_obr();
                let oh = self.wys_obr();
                let im = resize_rgb(&im0, ow, oh, 3.0, lanczos_filter);
                (im, skala, (0, 0))
            };
            let lib = self.obraz_lib()?;
            let (b64, w, h) = lib.zrzut(im, sk, przesun, elementy, numery)?;
            Ok((Some(b64), w, h))
        }

        fn stany(&self, acc: &Obiekt) -> Stany {
            let p = unsafe { (self.atspi.accessible_get_state_set)(acc.p) };
            if p.is_null() {
                return Stany {
                    defunct: true,
                    ..Stany::default()
                };
            }
            let set = self.obiekt(p);
            let contains = |state: c_int| -> bool {
                unsafe { (self.atspi.state_set_contains)(set.p, state) != 0 }
            };
            Stany {
                showing: contains(25),
                focused: contains(12),
                checked: contains(4),
                selected: contains(23),
                expanded: contains(10),
                enabled: contains(8),
                sensitive: contains(24),
                active: contains(1),
                defunct: contains(6),
            }
        }

        fn rola_name(&self, acc: &Obiekt) -> Option<String> {
            let mut err: *mut c_void = std::ptr::null_mut();
            let p = unsafe { (self.atspi.accessible_get_role_name)(acc.p, &mut err) };
            if !err.is_null() {
                if !p.is_null() {
                    unsafe { (self.glib.free)(p.cast()) };
                }
                self.blad_clear(&mut err);
                return None;
            }
            Some(self.c_str_free(p))
        }

        fn nazwa(&self, acc: &Obiekt) -> Option<String> {
            let mut err: *mut c_void = std::ptr::null_mut();
            let p = unsafe { (self.atspi.accessible_get_name)(acc.p, &mut err) };
            if !err.is_null() {
                if !p.is_null() {
                    unsafe { (self.glib.free)(p.cast()) };
                }
                self.blad_clear(&mut err);
                return None;
            }
            Some(self.c_str_free(p))
        }

        fn child_count(&self, acc: &Obiekt) -> i32 {
            let mut err: *mut c_void = std::ptr::null_mut();
            let n = unsafe { (self.atspi.accessible_get_child_count)(acc.p, &mut err) };
            self.blad_clear(&mut err);
            n
        }

        fn child_at(&self, acc: &Obiekt, i: i32) -> Option<Obiekt> {
            let mut err: *mut c_void = std::ptr::null_mut();
            let p = unsafe { (self.atspi.accessible_get_child_at_index)(acc.p, i, &mut err) };
            self.blad_clear(&mut err);
            if p.is_null() {
                None
            } else {
                Some(self.obiekt(p))
            }
        }

        fn ramka(&self, acc: &Obiekt) -> Option<(c_int, c_int, c_int, c_int)> {
            let mut err: *mut c_void = std::ptr::null_mut();
            let rect = unsafe { (self.atspi.component_get_extents)(acc.p, 0, &mut err) };
            if !err.is_null() || rect.is_null() {
                if !rect.is_null() {
                    unsafe { (self.glib.free)(rect.cast()) };
                }
                self.blad_clear(&mut err);
                return None;
            }
            let r = unsafe { *rect };
            unsafe { (self.glib.free)(rect.cast()) };
            if r.width <= 1
                || r.height <= 1
                || r.x + r.width <= 0
                || r.y + r.height <= 0
                || r.x >= self.w
                || r.y >= self.h
            {
                return None;
            }
            Some((r.x, r.y, r.width, r.height))
        }

        fn tekst(&self, acc: &Obiekt, n: i32) -> String {
            let iface = unsafe { (self.atspi.accessible_get_text_iface)(acc.p) };
            if iface.is_null() {
                return String::new();
            }
            let ob = self.obiekt(iface);
            let mut err: *mut c_void = std::ptr::null_mut();
            let ile = unsafe { (self.atspi.text_get_character_count)(ob.p, &mut err) };
            if !err.is_null() || ile <= 0 {
                self.blad_clear(&mut err);
                return String::new();
            }
            let mut err2: *mut c_void = std::ptr::null_mut();
            let p = unsafe { (self.atspi.text_get_text)(ob.p, 0, ile.min(n), &mut err2) };
            if !err2.is_null() {
                if !p.is_null() {
                    unsafe { (self.glib.free)(p.cast()) };
                }
                self.blad_clear(&mut err2);
                return String::new();
            }
            self.c_str_free(p)
        }

        fn aplikacja(&self, pid: c_int) -> Option<Obiekt> {
            let desktop_p = unsafe { (self.atspi.get_desktop)(0) };
            if desktop_p.is_null() {
                return None;
            }
            let desktop = self.obiekt(desktop_p);
            let n = self.child_count(&desktop);
            for i in 0..n.max(0) {
                let Some(child) = self.child_at(&desktop, i) else {
                    continue;
                };
                let mut err: *mut c_void = std::ptr::null_mut();
                let p = unsafe { (self.atspi.accessible_get_process_id)(child.p, &mut err) };
                if err.is_null() && pid >= 0 && p == pid as c_uint {
                    return Some(child);
                }
                self.blad_clear(&mut err);
            }
            None
        }

        fn okna_aplikacji(&self, w: *mut c_void) -> Vec<Obiekt> {
            let app = if !w.is_null() {
                self.aplikacja(self.w_pid(w))
            } else {
                None
            };
            let Some(app) = app else {
                return Vec::new();
            };
            let nazwa_okna = self.w_name(w).unwrap_or_default();
            let tytul = system::py_strip(&nazwa_okna).to_owned();
            let n = self.child_count(&app).min(50);
            let mut glowne: Vec<Obiekt> = Vec::new();
            let mut menu: Vec<Obiekt> = Vec::new();
            let mut inne: Vec<Obiekt> = Vec::new();
            for i in 0..n.max(0) {
                let Some(c) = self.child_at(&app, i) else {
                    continue;
                };
                let st = self.stany(&c);
                let Some(rola) = self.rola_name(&c) else {
                    continue;
                };
                let pasuje_tytul = if !st.active && !tytul.is_empty() {
                    let nazwa = self.nazwa(&c).unwrap_or_default();
                    system::py_strip(&nazwa) == tytul.as_str()
                } else {
                    false
                };
                if st.active || pasuje_tytul {
                    glowne.push(c);
                } else if matches!(rola.as_str(), "menu" | "popup menu" | "window" | "tool tip") && st.showing {
                    menu.push(c);
                } else if st.showing {
                    inne.push(c);
                }
            }
            let mut wynik = menu;
            if !glowne.is_empty() {
                wynik.extend(glowne);
            } else {
                wynik.extend(inne);
            }
            wynik
        }

        fn element(
            &self,
            acc: &Obiekt,
            rola: &str,
            st: &Stany,
            ramka: (c_int, c_int, c_int, c_int),
        ) -> Element {
            let mut nazwa = self.nazwa(acc).unwrap_or_default();
            if nazwa.is_empty() && matches!(rola, "label" | "heading" | "status bar" | "alert" | "table cell") {
                nazwa = self.tekst(acc, 80);
            }
            let cx = self.na_obraz(
                f64::from(ramka.0) + f64::from(ramka.2) / 2.0,
                f64::from(ramka.1) + f64::from(ramka.3) / 2.0,
            );
            let mut wartosc: Option<String> = None;
            if POLA.contains(&rola) && rola != "password text" {
                wartosc = Some(napis(&self.tekst(acc, 200), 50));
            } else if rola == "slider" {
                let iface = unsafe { (self.atspi.accessible_get_value_iface)(acc.p) };
                if !iface.is_null() {
                    let ob = self.obiekt(iface);
                    let mut err: *mut c_void = std::ptr::null_mut();
                    let v = unsafe { (self.atspi.value_get_current_value)(ob.p, &mut err) };
                    if err.is_null() {
                        wartosc = Some(repr_float(zaokraglij(v, 2)));
                    }
                    self.blad_clear(&mut err);
                }
            }
            let mut stany: Vec<String> = Vec::new();
            if st.focused {
                stany.push("fokus".to_owned());
            }
            if st.checked {
                stany.push("zaznaczone".to_owned());
            }
            if st.selected && rola != "page tab" {
                stany.push("wybrane".to_owned());
            }
            if st.expanded {
                stany.push("rozwinięte".to_owned());
            }
            if !st.enabled && !st.sensitive && DZIALANIE.contains(&rola) {
                stany.push("nieaktywne".to_owned());
            }
            if rola == "page tab" && st.selected {
                stany.push("otwarta".to_owned());
            }
            Element {
                n: 0,
                rola: rola.to_owned(),
                nazwa: napis(&nazwa, 60),
                wartosc,
                stany,
                x: i64::from(cx.0),
                y: i64::from(cx.1),
                ekran: ramka,
                acc: acc.clone(),
            }
        }

        fn drzewo(&mut self, w: *mut c_void, maks: usize) -> Vec<Element> {
            let start = Instant::now();
            let mut wezly = 0usize;
            let mut wynik: Vec<Element> = Vec::new();
            let mut opisy: Vec<Element> = Vec::new();
            let mut stos: Vec<Obiekt> = self.okna_aplikacji(w);
            stos.reverse();
            while !stos.is_empty()
                && wezly < MAKS_WEZLOW
                && start.elapsed().as_secs_f64() < CZAS_DRZEWA
            {
                let Some(acc) = stos.pop() else {
                    break;
                };
                wezly += 1;
                let st = self.stany(&acc);
                let Some(rola) = self.rola_name(&acc) else {
                    continue;
                };
                if !st.showing || st.defunct {
                    continue;
                }
                if let Some(ramka) = self.ramka(&acc)
                    && (DZIALANIE.contains(&rola.as_str()) || OPIS.contains(&rola.as_str()))
                {
                    let e = self.element(&acc, &rola, &st, ramka);
                    if DZIALANIE.contains(&rola.as_str()) || !e.nazwa.is_empty() {
                        if DZIALANIE.contains(&rola.as_str()) {
                            wynik.push(e);
                        } else {
                            opisy.push(e);
                        }
                    }
                }
                let mut n = self.child_count(&acc);
                if rola == "combo box" && !st.expanded {
                    n = 0;
                }
                let mut dzieci: Vec<Obiekt> = Vec::new();
                for i in 0..n.max(0).min(MAKS_DZIECI as i32) {
                    if let Some(c) = self.child_at(&acc, i) {
                        dzieci.push(c);
                    }
                }
                for c in dzieci.into_iter().rev() {
                    stos.push(c);
                }
            }
            let ile_wynik = wynik.len();
            let ile_opisy = opisy.len();
            let bierz = maks.min(ile_wynik);
            let mut wybrane: Vec<Element> = wynik.into_iter().take(bierz).collect();
            let pozostalo = maks.saturating_sub(wybrane.len());
            let ile_op = opisy.len().min(pozostalo).min(maks / 3);
            wybrane.extend(opisy.into_iter().take(ile_op));
            wybrane.sort_by_key(|e| (e.ekran.1.div_euclid(12), e.ekran.0));
            for (i, e) in wybrane.iter_mut().enumerate() {
                e.n = (i + 1) as i64;
            }
            self.ucieto = (ile_wynik + ile_opisy) as i64 - wybrane.len() as i64;
            self.wezly = Some(wezly);
            wybrane
        }

        fn atrybuty(&self, acc: &Obiekt) -> Map<String, Value> {
            let mut mapa = Map::new();
            let mut err: *mut c_void = std::ptr::null_mut();
            let tab = unsafe { (self.atspi.accessible_get_attributes)(acc.p, &mut err) };
            if !tab.is_null() {
                let mut len: c_uint = 0;
                let klucze = unsafe { (self.glib.hash_table_get_keys_as_array)(tab, &mut len) };
                if !klucze.is_null() {
                    for i in 0..len as usize {
                        let k = unsafe { *klucze.add(i) };
                        if k.is_null() {
                            continue;
                        }
                        let v = unsafe { (self.glib.hash_table_lookup)(tab, k.cast_const()) };
                        let ks = unsafe { CStr::from_ptr(k.cast::<c_char>()) }
                            .to_string_lossy()
                            .into_owned();
                        let vs = if v.is_null() {
                            String::new()
                        } else {
                            unsafe { CStr::from_ptr(v.cast::<c_char>()) }
                                .to_string_lossy()
                                .into_owned()
                        };
                        mapa.insert(ks, Value::String(vs));
                    }
                    unsafe { (self.glib.free)(klucze.cast()) };
                }
                unsafe { (self.glib.hash_table_unref)(tab) };
            }
            self.blad_clear(&mut err);
            mapa
        }

        fn jeden(&self, acc: &Obiekt) -> Value {
            let atrybuty = self.atrybuty(acc);
            let mut err: *mut c_void = std::ptr::null_mut();
            let role_p = unsafe { (self.atspi.accessible_get_role_name)(acc.p, &mut err) };
            let role_ok = err.is_null();
            let role = self.c_str_free(role_p);
            self.blad_clear(&mut err);
            let mut err2: *mut c_void = std::ptr::null_mut();
            let name_p = unsafe { (self.atspi.accessible_get_name)(acc.p, &mut err2) };
            let name_ok = err2.is_null();
            let name = self.c_str_free(name_p);
            self.blad_clear(&mut err2);
            if !role_ok || !name_ok {
                return json!({"rola": "", "nazwa": ""});
            }
            let mut m = Map::new();
            m.insert("rola".to_owned(), Value::String(role));
            m.insert("nazwa".to_owned(), Value::String(name));
            m.insert("atrybuty".to_owned(), Value::Object(atrybuty));
            Value::Object(m)
        }

        fn opis_dla_zasad(&self, acc: &Obiekt) -> Value {
            let mut el = self.jeden(acc);
            let mut przodkowie: Vec<Value> = Vec::new();
            let mut cur = acc.clone();
            for _ in 0..4 {
                let mut err: *mut c_void = std::ptr::null_mut();
                let p = unsafe { (self.atspi.accessible_get_parent)(cur.p, &mut err) };
                let parent = if p.is_null() { None } else { Some(self.obiekt(p)) };
                if !err.is_null() {
                    self.blad_clear(&mut err);
                    break;
                }
                let Some(parent) = parent else {
                    break;
                };
                przodkowie.push(self.jeden(&parent));
                cur = parent;
            }
            if let Value::Object(m) = &mut el {
                m.insert("przodkowie".to_owned(), Value::Array(przodkowie));
            }
            el
        }

        fn element_w_punkcie(&self, sx: i32, sy: i32) -> Option<Obiekt> {
            let w = self.okno_w_punkcie(sx, sy);
            for top in self.okna_aplikacji(w) {
                let ramka = self.ramka(&top);
                let Some((rx, ry, rw, rh)) = ramka else {
                    continue;
                };
                if !(rx <= sx && sx < rx + rw && ry <= sy && sy < ry + rh) {
                    continue;
                }
                let mut acc = top;
                let mut glebokosc = 0;
                while glebokosc < 40 {
                    let mut err: *mut c_void = std::ptr::null_mut();
                    let p = unsafe {
                        (self.atspi.component_get_accessible_at_point)(acc.p, sx, sy, 0, &mut err)
                    };
                    let nast = if p.is_null() { None } else { Some(self.obiekt(p)) };
                    if !err.is_null() {
                        self.blad_clear(&mut err);
                        break;
                    }
                    let Some(nast) = nast else {
                        break;
                    };
                    if nast.p == acc.p {
                        break;
                    }
                    acc = nast;
                    glebokosc += 1;
                }
                return Some(acc);
            }
            None
        }

        fn fokus(&self) -> Option<Obiekt> {
            let w = self.aktywne();
            let start = Instant::now();
            let mut stos: Vec<Obiekt> = self.okna_aplikacji(w);
            let mut wezly = 0usize;
            while !stos.is_empty() && wezly < 3000 && start.elapsed().as_secs_f64() < 1.0 {
                let Some(acc) = stos.pop() else {
                    break;
                };
                wezly += 1;
                let st = self.stany(&acc);
                if !st.showing {
                    continue;
                }
                if st.focused {
                    return Some(acc);
                }
                let n = self.child_count(&acc).min(MAKS_DZIECI as i32);
                for i in 0..n.max(0) {
                    if let Some(c) = self.child_at(&acc, i) {
                        stos.push(c);
                    }
                }
            }
            None
        }

        fn opis_fokusu(&self) -> String {
            let Some(acc) = self.fokus() else {
                return String::new();
            };
            let Some(rola) = self.rola_name(&acc) else {
                return String::new();
            };
            let nazwa = self.nazwa(&acc).unwrap_or_default();
            let mut s = format!("{} „{}”", rola_pl(&rola), napis(&nazwa, 40));
            if POLA.contains(&rola.as_str()) && rola != "password text" {
                s.push_str(&format!(" = „{}”", napis(&self.tekst(&acc, 300), 80)));
            }
            s
        }

        fn teksty(&self, w: *mut c_void) -> String {
            let start = Instant::now();
            let mut wezly = 0usize;
            let mut out: Vec<String> = Vec::new();
            let mut stos: Vec<Obiekt> = self.okna_aplikacji(w);
            while !stos.is_empty()
                && wezly < MAKS_WEZLOW
                && start.elapsed().as_secs_f64() < CZAS_DRZEWA
            {
                let Some(acc) = stos.pop() else {
                    break;
                };
                wezly += 1;
                let st = self.stany(&acc);
                if !st.showing {
                    continue;
                }
                out.push(self.nazwa(&acc).unwrap_or_default());
                let Some(rola) = self.rola_name(&acc) else {
                    continue;
                };
                if OPIS.contains(&rola.as_str()) || POLA.contains(&rola.as_str()) {
                    out.push(self.tekst(&acc, 300));
                }
                let n = self.child_count(&acc).min(MAKS_DZIECI as i32);
                for i in 0..n.max(0) {
                    if let Some(c) = self.child_at(&acc, i) {
                        stos.push(c);
                    }
                }
            }
            out.join("\n")
        }
    }

    struct Przed {
        mini: Vec<u8>,
        okna: Vec<(c_ulong, String)>,
    }

    fn wstaw_okno(lista: &mut Vec<(c_ulong, String)>, xid: c_ulong, nazwa: String) {
        if let Some((_, stara)) = lista.iter_mut().find(|(x, _)| *x == xid) {
            *stara = nazwa;
        } else {
            lista.push((xid, nazwa));
        }
    }

    type Cel = (i32, i32, Option<Element>, Option<Obiekt>);

    struct Silnik {
        p: Pulpit,
    }

    impl Silnik {
        fn nowy(ekran: &str, argv: &[String]) -> Result<Self, Blad> {
            let p = Pulpit::nowy(ekran, argv)?;
            let s = Silnik { p };
            let _ = s.sprzataj();
            Ok(s)
        }

        fn sprzataj(&self) -> Vec<String> {
            let mut zamkniete = Vec::new();
            for w in self.p.okna() {
                let klasa = format!(
                    "{} {}",
                    self.p.w_class_group(w).unwrap_or_default(),
                    self.p.w_class_instance(w).unwrap_or_default()
                );
                if OKNA_AWARII.is_match(&klasa) {
                    let czas = self.p.czas_x();
                    unsafe { (self.p.wnck.window_close)(w, czas) };
                    zamkniete.push(self.p.w_name(w).unwrap_or_default());
                }
            }
            zamkniete
        }

        fn cel(
            &self,
            a: &Value,
            klucz_numeru: &str,
            klucz_xy: &str,
        ) -> Result<Cel, Blad> {
            if let Some(nr_val) = a.get(klucz_numeru)
                && let Value::Number(n) = nr_val
                && !liczba_zmiennoprzecinkowa(n)
            {
                let nr_tekst = tekst_pythona(nr_val);
                let nr = numer_int(nr_val);
                let Some(e) = nr.and_then(|k| self.p.elementy.get(&k)).cloned() else {
                    return Err(Blad::odmowa(format!(
                        "nie ma elementu [{nr_tekst}] w ostatnim zobacz: zrób zobacz i weź numer z nowej listy"
                    )));
                };
                let acc = e.acc.clone();
                let st = self.p.stany(&acc);
                let ramka = if st.defunct { None } else { self.p.ramka(&acc) };
                if ramka.is_none() || !st.showing {
                    return Err(Blad::odmowa(format!(
                        "element [{nr_tekst}] {} „{}” zniknął z ekranu: zrób zobacz",
                        rola_pl(&e.rola),
                        e.nazwa
                    )));
                }
                let r = ramka.expect("ramka");
                return Ok((
                    r.0 + r.2.div_euclid(2),
                    r.1 + r.3.div_euclid(2),
                    Some(e),
                    Some(acc),
                ));
            }
            if let Some(xy) = a.get(klucz_xy)
                && let Value::Array(arr) = xy
                && arr.len() == 2
                && arr.iter().all(|v| liczba_python(v).is_some())
            {
                let (sx, sy) = self.p.na_ekran_wartosci(&arr[0], &arr[1])?;
                let mut wybrany: Option<Element> = None;
                let mut najlepszy: Option<i64> = None;
                for e in self.p.elementy.values() {
                    let b = e.ekran;
                    if b.0 <= sx && sx < b.0 + b.2 && b.1 <= sy && sy < b.1 + b.3 {
                        let pole = i64::from(b.2) * i64::from(b.3);
                        if najlepszy.is_none() || pole < najlepszy.unwrap_or(i64::MAX) {
                            najlepszy = Some(pole);
                            wybrany = Some(e.clone());
                        }
                    }
                }
                if let Some(e) = wybrany {
                    let acc = e.acc.clone();
                    return Ok((sx, sy, Some(e), Some(acc)));
                }
                let acc = self.p.element_w_punkcie(sx, sy);
                return Ok((sx, sy, None, acc));
            }
            Err(Blad::odmowa(format!(
                "podaj cel: `{klucz_numeru}` (numer z zobacz) albo `{klucz_xy}` [x, y] z obrazu"
            )))
        }

        fn pilnuj_okna(&self, cel: Option<(i32, i32)>) -> Result<(), Blad> {
            let w = match cel {
                Some((sx, sy)) => self.p.okno_w_punkcie(sx, sy),
                None => self.p.aktywne(),
            };
            if let Some(powod) = self.p.zakazane(w) {
                return Err(Blad::odmowa(powod));
            }
            Ok(())
        }

        fn przed(&mut self) -> Result<Przed, Blad> {
            let mini = self.p.miniatura()?;
            let mut okna = Vec::new();
            for w in self.p.okna() {
                let xid = self.p.w_xid(w);
                let nazwa = self.p.w_name(w).unwrap_or_default();
                wstaw_okno(&mut okna, xid, nazwa);
            }
            Ok(Przed { mini, okna })
        }

        fn paragon(&mut self, przed: &Przed, co: &str, czekaj: f64) -> Result<String, Blad> {
            std::thread::sleep(Duration::from_secs_f64(0.3));
            let koniec = Instant::now() + Duration::from_secs_f64(czekaj);
            let mut poprz = self.p.miniatura()?;
            while Instant::now() < koniec {
                std::thread::sleep(Duration::from_secs_f64(0.15));
                let teraz = self.p.miniatura()?;
                if zmiana(&poprz, &teraz) < PROG_ZMIANY {
                    break;
                }
                poprz = teraz;
            }
            let mut po_okna = Vec::new();
            for w in self.p.okna() {
                let xid = self.p.w_xid(w);
                let nazwa = self.p.w_name(w).unwrap_or_default();
                wstaw_okno(&mut po_okna, xid, nazwa);
            }
            let z = zmiana(&przed.mini, &poprz);
            let ekran = if z < PROG_ZMIANY {
                "bez widocznej zmiany".to_owned()
            } else {
                format!("zmiana {:.1}%", 100.0 * z).replace('.', ",")
            };
            let mut czesci: Vec<String> = vec![format!("ok {co}"), format!("ekran: {ekran}")];
            let nowe: Vec<String> = po_okna
                .iter()
                .filter(|(x, _)| !przed.okna.iter().any(|(px, _)| px == x))
                .map(|(_, t)| t.clone())
                .collect();
            let znikly: Vec<String> = przed
                .okna
                .iter()
                .filter(|(x, _)| !po_okna.iter().any(|(px, _)| px == x))
                .map(|(_, t)| t.clone())
                .collect();
            if !nowe.is_empty() {
                czesci.push(format!(
                    "nowe okno: {}",
                    nowe.iter()
                        .map(|t| format!("„{}”", napis(t, 50)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            if !znikly.is_empty() {
                czesci.push(format!(
                    "zamknięte: {}",
                    znikly
                        .iter()
                        .map(|t| format!("„{}”", napis(t, 50)))
                        .collect::<Vec<_>>()
                        .join(", ")
                ));
            }
            let a = self.p.aktywne();
            if !a.is_null() {
                czesci.push(format!(
                    "aktywne: „{}”",
                    napis(&self.p.w_name(a).unwrap_or_default(), 60)
                ));
            } else {
                czesci.push("aktywne: brak".to_owned());
            }
            let f = self.p.opis_fokusu();
            if !f.is_empty() {
                czesci.push(format!("fokus: {f}"));
            }
            if zmiana(&przed.mini, &poprz) < PROG_ZMIANY && nowe.is_empty() && znikly.is_empty() {
                czesci.push("sprawdź zobacz, zanim powtórzysz".to_owned());
            }
            Ok(czesci.join(" | "))
        }

        fn zobacz(&mut self, a: &Value) -> Result<Value, Blad> {
            let t0 = Instant::now();
            let maks = a
                .get("maks")
                .and_then(numer_int)
                .filter(|&m| m > 0 && m <= MAKS_ELEMENTOW)
                .unwrap_or(DOMYSLNIE_ELEMENTOW as i64) as usize;
            let w = self.p.aktywne();
            let elementy: Vec<Element> =
                if matches!(a.get("elementy"), Some(Value::Bool(false))) {
                    Vec::new()
                } else {
                    self.p.drzewo(w, maks)
                };
            self.p.elementy = elementy.iter().map(|e| (e.n, e.clone())).collect();
            let t1 = Instant::now();
            let obszar_val = a.get("obszar").filter(|v| !v.is_null());
            if let Some(obs) = obszar_val {
                let ok = match obs {
                    Value::Array(arr) => {
                        arr.len() == 4 && arr.iter().all(|v| liczba_python(v).is_some())
                    }
                    _ => false,
                };
                if !ok {
                    return Err(Blad::odmowa(
                        "obszar: [x, y, szerokość, wysokość] w pikselach obrazu",
                    ));
                }
            }
            let (obraz, sz, wy) = if matches!(a.get("obraz"), Some(Value::Bool(false))) {
                (None, 0, 0)
            } else {
                let numery = !matches!(a.get("numery"), Some(Value::Bool(false)));
                self.p.zrzut(&elementy, obszar_val, numery)?
            };
            let okna = self.p.okna();
            let mut linie: Vec<String> = Vec::new();
            let mut pierwsza = format!(
                "pulpit {}: obraz {}×{} (x,y jak na obrazie)",
                self.p.ekran,
                self.p.szer_obr(),
                self.p.wys_obr()
            );
            if let Some(obs) = obszar_val {
                pierwsza.push_str(&format!(", powiększony obszar {}", format_lista(obs)));
            }
            linie.push(pierwsza);
            let aktywna = if !w.is_null() {
                format!(
                    "aktywne: „{}” ({})",
                    napis(&self.p.w_name(w).unwrap_or_default(), 70),
                    self.p
                        .w_class_group(w)
                        .unwrap_or_else(|| "None".to_owned())
                )
            } else {
                "aktywne: brak".to_owned()
            };
            linie.push(aktywna);
            let inne: Vec<String> = okna
                .iter()
                .rev()
                .filter(|&&o| !self.p.w_active(o))
                .take(8)
                .map(|&o| format!("„{}”", napis(&self.p.w_name(o).unwrap_or_default(), 40)))
                .collect();
            if !inne.is_empty() {
                linie.push(format!("inne okna: {}", inne.join(", ")));
            }
            if let Some(powod) = self.p.zakazane(w) {
                linie.push(format!("UWAGA: {powod}"));
            }
            if !elementy.is_empty() {
                let pom = if self.p.ucieto != 0 {
                    format!(", pominięto {}", self.p.ucieto)
                } else {
                    String::new()
                };
                linie.push(format!(
                    "elementy aktywnego okna ({}{pom}):",
                    elementy.len()
                ));
                for e in &elementy {
                    linie.push(linia_elementu(e));
                }
            } else if !matches!(a.get("elementy"), Some(Value::Bool(false))) {
                linie.push(
                    "elementy: brak drzewa dostępności w tym oknie (płótno albo program bez AT-SPI): klikasz x,y z obrazu, obszar powiększa fragment".to_owned(),
                );
            }
            let czas_drzewa = round3(t1.duration_since(t0).as_secs_f64());
            let czas = round3(Instant::now().duration_since(t0).as_secs_f64());
            Ok(json!({
                "ok": true,
                "tekst": linie.join("\n"),
                "obraz": obraz,
                "szer": sz,
                "wys": wy,
                "czas_drzewa": liczba_json(czas_drzewa),
                "czas": liczba_json(czas),
                "wezly": self.p.wezly.unwrap_or(0) as u64,
            }))
        }

        fn klik(&mut self, a: &Value) -> Result<Value, Blad> {
            let (sx, sy, e, acc) = self.cel(a, "numer", "xy")?;
            self.pilnuj_okna(Some((sx, sy)))?;
            let opis = acc.as_ref().map(|ac| self.p.opis_dla_zasad(ac));
            sprawdz_klik(opis.as_ref())?;
            let przycisk_str = {
                let s = str_or_empty(a.get("przycisk"));
                if s.is_empty() { "lewy".to_owned() } else { s }
            };
            let przycisk = match przycisk_str.as_str() {
                "prawy" => 3,
                "srodkowy" | "środkowy" => 2,
                _ => 1,
            };
            let razy = if matches!(a.get("podwojny"), Some(Value::Bool(true))) {
                2
            } else {
                1
            };
            let przed = self.przed()?;
            self.p.x.klik(sx, sy, przycisk, razy);
            let cel = if let Some(e) = &e {
                format!("[{}] {} „{}”", e.n, rola_pl(&e.rola), e.nazwa)
            } else {
                format_tuple(self.p.na_obraz(f64::from(sx), f64::from(sy)))
            };
            let rodzaj = format!(
                "{}{}",
                if przycisk == 3 { "prawy " } else { "" },
                if razy == 2 { "podwójny " } else { "" }
            );
            let tekst = self.paragon(&przed, &format!("{rodzaj}klik {cel}"), 1.5)?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn pisz(&mut self, a: &Value, koniec: Instant) -> Result<Value, Blad> {
            let tekst = match a.get("tekst") {
                Some(Value::String(s)) if !s.is_empty() => s.clone(),
                _ => return Err(Blad::odmowa("pisz: podaj `tekst`")),
            };
            let znaki = tekst.chars().count();
            if znaki > 5000 {
                return Err(Blad::odmowa(
                    "pisz: najwyżej 5000 znaków naraz; dłuższy tekst wklej z pliku programem albo w częściach",
                ));
            }
            let przed = self.przed()?;
            let ma_cel = a.get("numer").is_some_and(|v| !v.is_null())
                || a.get("xy").is_some_and(|v| !v.is_null());
            if ma_cel {
                let (sx, sy, _e, acc) = self.cel(a, "numer", "xy")?;
                self.pilnuj_okna(Some((sx, sy)))?;
                let opis = acc.as_ref().map(|ac| self.p.opis_dla_zasad(ac));
                sprawdz_pisanie(&tekst, opis.as_ref())?;
                self.p.x.klik(sx, sy, 1, 1);
                std::thread::sleep(Duration::from_secs_f64(0.15));
            } else {
                self.pilnuj_okna(None)?;
                let acc = self.p.fokus();
                let opis = acc.as_ref().map(|ac| self.p.opis_dla_zasad(ac));
                sprawdz_pisanie(&tekst, opis.as_ref())?;
            }
            if matches!(a.get("zamien"), Some(Value::Bool(true))) {
                self.p
                    .x
                    .klawisz(&["Control_L".to_owned()], &["a".to_owned()], 1)?;
                std::thread::sleep(Duration::from_secs_f64(0.05));
            }
            let p = &self.p;
            let mut plan = p.x.planuj(&tekst, koniec);
            pisz_czesciami(
                &tekst,
                &mut || p.fokus().map(|ac| p.opis_dla_zasad(&ac)),
                &mut |czesc| match czesc {
                    Czesc::Tekst(kawalek) => p.x.pisz(kawalek, &mut plan),
                    Czesc::Klawisz(k) => {
                        plan.krok()?;
                        p.x.klawisz(&[], &[(*k).to_owned()], 1)?;
                        // fokus po Enterze i Tabie ustala się chwilę
                        std::thread::sleep(Duration::from_secs_f64(0.15));
                        Ok(())
                    }
                },
            )?;
            let tekst_par = self.paragon(&przed, &format!("wpisane {znaki} znaków"), 1.5)?;
            Ok(json!({"ok": true, "tekst": tekst_par}))
        }

        fn klawisz(&mut self, a: &Value) -> Result<Value, Blad> {
            let kombinacja = str_or_empty(a.get("klawisz"));
            let (mody, k) = skrot(&kombinacja).map_err(Blad::odmowa)?;
            let razy = a
                .get("razy")
                .and_then(numer_int)
                .filter(|&r| (1..=50).contains(&r))
                .unwrap_or(1) as i32;
            self.pilnuj_okna(None)?;
            if let Some(first) = k.first()
                && matches!(first.as_str(), "Return" | "KP_Enter" | "space")
                && let Some(acc) = self.p.fokus()
            {
                let opis = self.p.opis_dla_zasad(&acc);
                sprawdz_klik(Some(&opis))?;
            }
            let przed = self.przed()?;
            self.p.x.klawisz(&mody, &k, razy)?;
            let dodat = if razy > 1 {
                format!(" ×{razy}")
            } else {
                String::new()
            };
            let tekst = self.paragon(
                &przed,
                &format!("klawisz {}{dodat}", str_value(a.get("klawisz"))),
                1.5,
            )?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn przewin(&mut self, a: &Value) -> Result<Value, Blad> {
            let mut kier = str_or_empty(a.get("kierunek"));
            if kier.is_empty() {
                kier = "dol".to_owned();
            }
            let kier = match kier.as_str() {
                "góra" | "up" => "gora".to_owned(),
                "dół" | "down" => "dol".to_owned(),
                "left" => "lewo".to_owned(),
                "right" => "prawo".to_owned(),
                inne => inne.to_owned(),
            };
            if !matches!(kier.as_str(), "gora" | "dol" | "lewo" | "prawo") {
                return Err(Blad::odmowa(
                    "przewin: kierunek gora, dol, lewo albo prawo",
                ));
            }
            let ile = a
                .get("ile")
                .and_then(numer_int)
                .filter(|&i| (1..=30).contains(&i))
                .unwrap_or(3) as i32;
            let (sx, sy) = if a.get("numer").is_some_and(|v| !v.is_null())
                || a.get("xy").is_some_and(|v| !v.is_null())
            {
                let (sx, sy, _, _) = self.cel(a, "numer", "xy")?;
                (sx, sy)
            } else {
                let w = self.p.aktywne();
                if w.is_null() {
                    return Err(Blad::odmowa(
                        "przewin: brak aktywnego okna; podaj numer albo xy",
                    ));
                }
                let (x, y, ww, hh) = self.p.w_geometry(w);
                (x + ww.div_euclid(2), y + hh.div_euclid(2))
            };
            self.pilnuj_okna(Some((sx, sy)))?;
            let przed = self.przed()?;
            self.p.x.ruch(sx, sy);
            self.p.x.przewin(&kier, ile);
            let tekst = self.paragon(&przed, &format!("przewinięte {kier} ×{ile}"), 1.5)?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn przeciagnij(&mut self, a: &Value) -> Result<Value, Blad> {
            let (sx, sy, _, start) = self.cel(a, "numer", "xy")?;
            let (tx, ty, _, koniec) = self.cel(a, "do_numer", "do_xy")?;
            self.pilnuj_okna(Some((sx, sy)))?;
            self.pilnuj_okna(Some((tx, ty)))?;
            for cel in [start.as_ref(), koniec.as_ref()].into_iter().flatten() {
                let opis = self.p.opis_dla_zasad(cel);
                sprawdz_klik(Some(&opis))?;
            }
            let przed = self.przed()?;
            self.p.x.przeciagnij((sx, sy), (tx, ty), 1);
            let tekst = self.paragon(
                &przed,
                &format!(
                    "przeciągnięte {} → {}",
                    format_tuple(self.p.na_obraz(f64::from(sx), f64::from(sy))),
                    format_tuple(self.p.na_obraz(f64::from(tx), f64::from(ty)))
                ),
                1.5,
            )?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn okna(&mut self, _a: &Value) -> Result<Value, Blad> {
            let mut linie = Vec::new();
            for w in self.p.okna().into_iter().rev() {
                let o = self.p.okno_opis(w);
                let mut linia = format!(
                    "{} „{}” {} @{},{} {}×{}",
                    o.id,
                    napis(&o.tytul, 70),
                    o.program,
                    o.x,
                    o.y,
                    o.szer,
                    o.wys
                );
                if o.aktywne {
                    linia.push_str(" (aktywne)");
                }
                if o.zminimalizowane {
                    linia.push_str(" (zminimalizowane)");
                }
                linie.push(linia);
            }
            let tekst = if linie.is_empty() {
                "brak okien".to_owned()
            } else {
                linie.join("\n")
            };
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn aktywuj(&mut self, a: &Value) -> Result<Value, Blad> {
            let w = self.p.znajdz_okno(a.get("okno"))?;
            if let Some(powod) = self.p.zakazane(w) {
                return Err(Blad::odmowa(powod));
            }
            let przed = self.przed()?;
            self.p.aktywuj(w);
            let tekst = self.paragon(
                &przed,
                &format!(
                    "aktywuję „{}”",
                    napis(&self.p.w_name(w).unwrap_or_default(), 60)
                ),
                0.6,
            )?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn zamknij(&mut self, a: &Value) -> Result<Value, Blad> {
            let w = self.p.znajdz_okno(a.get("okno"))?;
            if let Some(powod) = self.p.zakazane(w) {
                return Err(Blad::odmowa(powod));
            }
            let przed = self.przed()?;
            let czas = self.p.czas_x();
            unsafe { (self.p.wnck.window_close)(w, czas) };
            let tekst = self.paragon(
                &przed,
                &format!(
                    "zamykam „{}” (pytanie o zapis zostaje oknem, odpowiedz w nim)",
                    napis(&self.p.w_name(w).unwrap_or_default(), 60)
                ),
                1.5,
            )?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn uruchom(&mut self, a: &Value, koniec: Instant) -> Result<Value, Blad> {
            let nazwa = system::py_strip(&str_or_empty(a.get("program"))).to_lowercase();
            let polecenie = a.get("polecenie");
            let cmd_vec: Vec<String> = if ZEWNETRZNE.contains(&nazwa.as_str()) {
                let arr = match polecenie {
                    Some(Value::Array(arr)) => arr,
                    _ => {
                        return Err(Blad::odmowa(format!("{nazwa}: brak programu z manifestu")));
                    }
                };
                if arr.is_empty() {
                    return Err(Blad::odmowa(format!("{nazwa}: brak programu z manifestu")));
                }
                let mut v = Vec::new();
                for x in arr {
                    let Some(s) = x.as_str() else {
                        return Err(Blad::odmowa(format!("{nazwa}: brak programu z manifestu")));
                    };
                    v.push(s.to_owned());
                }
                v
            } else if let Some((_, prog)) = PROGRAMY.iter().find(|(n, _)| *n == nazwa.as_str()) {
                prog.iter().map(|s| (*s).to_owned()).collect()
            } else {
                let mut nazwy: Vec<&str> = PROGRAMY.iter().map(|(n, _)| *n).collect();
                nazwy.extend_from_slice(ZEWNETRZNE);
                nazwy.sort_unstable();
                return Err(Blad::odmowa(format!(
                    "nie znam programu „{nazwa}”; są: {}",
                    nazwy.join(", ")
                )));
            };
            let mut argumenty: Vec<String> = Vec::new();
            if let Some(v) = a.get("argumenty")
                && prawdziwa(v)
            {
                let Value::Array(arr) = v else {
                    return Err(Blad::odmowa(
                        "argumenty: lista napisów (pliki do otwarcia albo adres)",
                    ));
                };
                for x in arr {
                    let Some(s) = x.as_str() else {
                        return Err(Blad::odmowa(
                            "argumenty: lista napisów (pliki do otwarcia albo adres)",
                        ));
                    };
                    argumenty.push(s.to_owned());
                }
            }
            for x in &argumenty {
                if x.starts_with('-') {
                    return Err(Blad::odmowa(format!(
                        "argument „{x}”: tylko pliki i adresy, bez opcji programu"
                    )));
                }
            }
            let appimage_extract = if appimage(&cmd_vec[0]) {
                let fuse = [
                    "/usr/lib/x86_64-linux-gnu/libfuse.so.2",
                    "/lib/x86_64-linux-gnu/libfuse.so.2",
                    "/usr/lib64/libfuse.so.2",
                ];
                !fuse.iter().any(|p| Path::new(*p).exists())
            } else {
                false
            };
            let _ = self.sprzataj();
            let przed = self.przed()?;
            let katalog = std::env::var("JARVO_PULPIT_LOGI")
                .ok()
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| "/tmp".to_owned());
            let dziennik = Path::new(&katalog).join(format!("pulpit-{nazwa}.log"));
            let log = OpenOptions::new()
                .create(true)
                .append(true)
                .open(&dziennik)
                .map_err(|e| {
                    Blad::odmowa(format!(
                        "{nazwa} się nie uruchomił: {}",
                        jarvo_fundament::blad::Blad::systemu(e, &dziennik)
                    ))
                })?;
            let log2 = log.try_clone().map_err(|e| {
                Blad::odmowa(format!(
                    "{nazwa} się nie uruchomił: {}",
                    jarvo_fundament::blad::Blad::systemu(e, &dziennik)
                ))
            })?;
            let mut cmd = Command::new(&cmd_vec[0]);
            cmd.args(&cmd_vec[1..]).args(&argumenty);
            cmd.stdin(Stdio::null());
            cmd.stdout(Stdio::from(log));
            cmd.stderr(Stdio::from(log2));
            cmd.envs(OTOCZENIE_A11Y.iter().map(|(k, v)| (*k, *v)));
            cmd.env("DISPLAY", &self.p.ekran);
            if appimage_extract {
                cmd.env("APPIMAGE_EXTRACT_AND_RUN", "1");
            }
            let dom = system::dom().map_err(|_| Blad::runtime("Could not determine home directory."))?;
            cmd.current_dir(dom);
            // SAFETY: pre_exec wywołuje tylko setsid w procesie potomnym przed exec.
            unsafe {
                cmd.pre_exec(|| {
                    libc::setsid();
                    Ok(())
                });
            }
            let mut proc = cmd.spawn().map_err(|e| {
                Blad::odmowa(format!(
                    "{nazwa} się nie uruchomił: {}",
                    jarvo_fundament::blad::Blad::systemu(e, Path::new(&cmd_vec[0]))
                ))
            })?;
            let sekundy = a
                .get("sekundy")
                .and_then(liczba_rzeczywista)
                .filter(|s| *s >= 1.0 && *s <= 180.0)
                .unwrap_or(60.0);
            let sekundy = najdluzej(sekundy, koniec);
            let koniec = Instant::now() + Duration::from_secs_f64(sekundy);
            let mut nowe: *mut c_void = std::ptr::null_mut();
            while Instant::now() < koniec {
                std::thread::sleep(Duration::from_secs_f64(0.4));
                let okna: Vec<*mut c_void> = self
                    .p
                    .okna()
                    .into_iter()
                    .filter(|&w| !przed.okna.iter().any(|(x, _)| *x == self.p.w_xid(w)))
                    .collect();
                if !okna.is_empty() {
                    let pid = proc.id() as c_int;
                    let pierwsze = okna
                        .iter()
                        .copied()
                        .find(|&w| self.p.w_pid(w) == pid)
                        .unwrap_or(*okna.last().unwrap());
                    nowe = pierwsze;
                    std::thread::sleep(Duration::from_secs_f64(0.8));
                    let okna: Vec<*mut c_void> = self
                        .p
                        .okna()
                        .into_iter()
                        .filter(|&w| !przed.okna.iter().any(|(x, _)| *x == self.p.w_xid(w)))
                        .collect();
                    nowe = okna
                        .iter()
                        .rev()
                        .copied()
                        .find(|&w| self.p.w_type(w) == 0)
                        .or_else(|| okna.last().copied())
                        .unwrap_or(nowe);
                    break;
                }
                match proc.try_wait() {
                    Ok(Some(status)) => {
                        let kod = status.code().unwrap_or_else(|| -status.signal().unwrap_or(0));
                        if kod != 0 {
                            return Err(Blad::odmowa(format!(
                                "{nazwa} zakończył się kodem {kod} bez okna (dziennik: {})",
                                dziennik.display()
                            )));
                        }
                    }
                    Ok(None) => {}
                    Err(e) => {
                        return Err(Blad::odmowa(format!("{nazwa} się nie uruchomił: {e}")));
                    }
                }
            }
            let pid = proc.id();
            odbierz_w_tle(proc);
            if nowe.is_null() {
                return Ok(json!({
                    "ok": true,
                    "tekst": format!(
                        "{nazwa} uruchomiony (pid {pid}), ale okno nie pojawiło się w {} s: czekaj okno albo zobacz",
                        fmt_g(sekundy)
                    )
                }));
            }
            self.p.aktywuj(nowe);
            let tekst = self.paragon(&przed, &format!("uruchomiony {nazwa}"), 2.0)?;
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn czekaj(&mut self, a: &Value, koniec: Instant) -> Result<Value, Blad> {
            let sekundy = a
                .get("sekundy")
                .and_then(liczba_rzeczywista)
                .filter(|s| *s > 0.0 && *s <= 60.0)
                .unwrap_or(10.0);
            let sekundy = najdluzej(sekundy, koniec);
            let tekst_val = a.get("tekst").filter(|v| prawdziwa(v));
            let okno_val = a.get("okno").filter(|v| prawdziwa(v));
            let mut zniknie = matches!(a.get("zniknie"), Some(Value::Bool(true)));
            let start = Instant::now();
            let mut poprz: Option<Vec<u8>> =
                if tekst_val.is_none() && okno_val.is_none() {
                    Some(self.p.miniatura()?)
                } else {
                    None
                };
            loop {
                let jest: bool;
                if let Some(okno) = okno_val {
                    let szukaj = str_value(Some(okno)).to_lowercase();
                    let tytuly: Vec<String> = self
                        .p
                        .okna()
                        .iter()
                        .map(|&w| self.p.w_name(w).unwrap_or_default().to_lowercase())
                        .collect();
                    jest = tytuly.iter().any(|t| t.contains(&szukaj));
                } else if let Some(tekst) = tekst_val {
                    let szukaj = str_value(Some(tekst)).to_lowercase();
                    let w = self.p.aktywne();
                    let mut tresc = self.p.teksty(w);
                    tresc.push('\n');
                    if !w.is_null() {
                        tresc.push_str(&self.p.w_name(w).unwrap_or_default());
                    }
                    jest = tresc.to_lowercase().contains(&szukaj);
                } else {
                    std::thread::sleep(Duration::from_secs_f64(0.5));
                    let teraz = self.p.miniatura()?;
                    let zm = zmiana(poprz.as_deref().unwrap_or(&[]), &teraz);
                    jest = zm < PROG_ZMIANY;
                    poprz = Some(teraz);
                    zniknie = false;
                }
                if jest != zniknie {
                    let a_ = self.p.aktywne();
                    let co = if let Some(okno) = okno_val {
                        format!("okno „{}”", str_value(Some(okno)))
                    } else if let Some(tekst) = tekst_val {
                        format!("tekst „{}”", str_value(Some(tekst)))
                    } else {
                        "ekran stoi".to_owned()
                    };
                    let aktywna = if !a_.is_null() {
                        napis(&self.p.w_name(a_).unwrap_or_default(), 60)
                    } else {
                        String::new()
                    };
                    let wynik = format!(
                        "spełnione po {:.1} s: {co}{} | aktywne: „{aktywna}”",
                        start.elapsed().as_secs_f64(),
                        if zniknie { " zniknął" } else { "" }
                    );
                    return Ok(json!({"ok": true, "tekst": wynik}));
                }
                if start.elapsed().as_secs_f64() >= sekundy {
                    return Ok(json!({
                        "ok": false,
                        "blad": format!(
                            "czas minął ({} s), warunek niespełniony: zrób zobacz",
                            fmt_g(sekundy)
                        )
                    }));
                }
                std::thread::sleep(Duration::from_secs_f64(0.35));
            }
        }

        fn kroki(&mut self, a: &Value) -> Result<Value, Blad> {
            let Some(Value::Array(kroki)) = a.get("kroki") else {
                return Err(Blad::odmowa(
                    "kroki: lista 1–20 działań, np. [{\"akcja\": \"klik\", \"numer\": 4}, {\"akcja\": \"pisz\", \"tekst\": \"…\"}]",
                ));
            };
            if kroki.is_empty() || kroki.len() > 20 {
                return Err(Blad::odmowa(
                    "kroki: lista 1–20 działań, np. [{\"akcja\": \"klik\", \"numer\": 4}, {\"akcja\": \"pisz\", \"tekst\": \"…\"}]",
                ));
            }
            let koniec = Instant::now() + CZAS_PACZKI;
            let linie = paczka(kroki, koniec, &mut |akcja, k| match akcja {
                "klik" => self.klik(k),
                "pisz" => self.pisz(k, koniec),
                "klawisz" => self.klawisz(k),
                "przewin" => self.przewin(k),
                "przeciagnij" => self.przeciagnij(k),
                "okna" => self.okna(k),
                "aktywuj" => self.aktywuj(k),
                "zamknij" => self.zamknij(k),
                "uruchom" => self.uruchom(k, koniec),
                "czekaj" => self.czekaj(k, koniec),
                _ => unreachable!(),
            })?;
            let mut wynik = json!({"ok": true, "tekst": linie.join("\n")});
            if matches!(a.get("zobacz_po"), Some(Value::Bool(true))) {
                let mut mapa = Map::new();
                mapa.insert("maks".to_owned(), a.get("maks").cloned().unwrap_or(Value::Null));
                let z = self.zobacz(&Value::Object(mapa))?;
                let stary = wynik
                    .get("tekst")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let ztekst = z.get("tekst").and_then(Value::as_str).unwrap_or("").to_owned();
                if let Value::Object(m) = &mut wynik {
                    m.insert("obraz".to_owned(), z.get("obraz").cloned().unwrap_or(Value::Null));
                    m.insert("szer".to_owned(), z.get("szer").cloned().unwrap_or(Value::Null));
                    m.insert("wys".to_owned(), z.get("wys").cloned().unwrap_or(Value::Null));
                    m.insert("tekst".to_owned(), Value::String(format!("{stary}\n\n{ztekst}")));
                }
            }
            Ok(wynik)
        }

        fn stan(&self, _a: &Value) -> Result<Value, Blad> {
            let tekst = format!(
                "pulpit {} {}×{}, obraz {}×{}, okien: {}",
                self.p.ekran,
                self.p.w,
                self.p.h,
                self.p.szer_obr(),
                self.p.wys_obr(),
                self.p.okna().len()
            );
            Ok(json!({"ok": true, "tekst": tekst}))
        }

        fn obsluz(&mut self, a: &Value) -> Result<Value, Blad> {
            let Value::Object(mapa) = a else {
                return Err(Blad::Inny {
                    typ: "AttributeError",
                    tekst: format!("'{}' object has no attribute 'get'", typ_pythona(a)),
                });
            };
            let akcja = match mapa.get("akcja") {
                Some(Value::String(s)) => s.as_str(),
                _ => "",
            };
            if !matches!(
                akcja,
                "zobacz"
                    | "klik"
                    | "pisz"
                    | "klawisz"
                    | "przewin"
                    | "przeciagnij"
                    | "okna"
                    | "aktywuj"
                    | "zamknij"
                    | "uruchom"
                    | "czekaj"
                    | "kroki"
                    | "stan"
            ) {
                return Ok(json!({"ok": false, "blad": format!("akcja: {}", AKCJE_BLAD)}));
            }
            let wynik = match akcja {
                "zobacz" => self.zobacz(a),
                "klik" => self.klik(a),
                "pisz" => self.pisz(a, Instant::now() + CZAS_AKCJI),
                "klawisz" => self.klawisz(a),
                "przewin" => self.przewin(a),
                "przeciagnij" => self.przeciagnij(a),
                "okna" => self.okna(a),
                "aktywuj" => self.aktywuj(a),
                "zamknij" => self.zamknij(a),
                "uruchom" => self.uruchom(a, Instant::now() + CZAS_AKCJI),
                "czekaj" => self.czekaj(a, Instant::now() + CZAS_AKCJI),
                "kroki" => self.kroki(a),
                "stan" => self.stan(a),
                _ => unreachable!(),
            };
            match wynik {
                Ok(w) => Ok(w),
                Err(Blad::Odmowa(e)) => Ok(json!({"ok": false, "odmowa": true, "blad": e})),
                Err(e) => Err(e),
            }
        }
    }

    fn wypisz_json(v: &Value) -> bool {
        let tekst = dumps(v, false, false, None);
        let mut out = io::stdout().lock();
        if writeln!(out, "{tekst}").is_err() {
            return false;
        }
        out.flush().is_ok()
    }

    pub(super) fn uruchom(argv: &[String]) -> i32 {
        let ekran = if let Some(arg) = argv.first() {
            arg.clone()
        } else {
            std::env::var("DISPLAY").unwrap_or_else(|_| ":0".to_owned())
        };
        let mut silnik = match Silnik::nowy(&ekran, argv) {
            Ok(s) => s,
            Err(blad) => {
                let odp = json!({
                    "ok": false,
                    "gotowy": false,
                    "blad": format!("pulpit niedostępny: {}", blad.start())
                });
                wypisz_json(&odp);
                return 1;
            }
        };
        let gotowy = json!({"ok": true, "gotowy": true, "szer": silnik.p.w, "wys": silnik.p.h});
        if !wypisz_json(&gotowy) {
            return 1;
        }
        let stdin = io::stdin();
        let mut reader = BufReader::new(stdin.lock());
        let mut linia = String::new();
        loop {
            linia.clear();
            match reader.read_line(&mut linia) {
                Ok(0) => break,
                Ok(_) => {}
                Err(_) => break,
            }
            let pol: Value = match serde_json::from_str(&linia) {
                Ok(v) => v,
                Err(_) => continue,
            };
            let Value::Object(pol_map) = &pol else {
                let typ = typ_pythona(&pol);
                let mut blad_out = io::stderr().lock();
                let _ = writeln!(
                    blad_out,
                    "Traceback (most recent call last):\n  AttributeError: '{typ}' object has no attribute 'get'"
                );
                return 1;
            };
            let argumenty = match pol_map.get("argumenty") {
                Some(v) if prawdziwa(v) => v.clone(),
                _ => Value::Object(Map::new()),
            };
            let mut odp = match silnik.obsluz(&argumenty) {
                Ok(v) => v,
                Err(Blad::Odmowa(e)) => json!({"ok": false, "odmowa": true, "blad": e}),
                Err(Blad::Inny { typ, tekst }) => {
                    json!({"ok": false, "blad": format!("{typ}: {tekst}")})
                }
            };
            if let Value::Object(m) = &mut odp {
                m.insert(
                    "id".to_owned(),
                    pol_map.get("id").cloned().unwrap_or(Value::Null),
                );
            }
            if !wypisz_json(&odp) {
                return 1;
            }
        }
        0
    }

    #[cfg(test)]
    mod testy {
        use std::ffi::c_void;

        use serde_json::json;

        use super::*;

        unsafe extern "C" fn nic_ref(p: *mut c_void) -> *mut c_void {
            p
        }

        unsafe extern "C" fn nic_unref(_p: *mut c_void) {}

        fn pusty_obiekt() -> Obiekt {
            Obiekt::nowy(std::ptr::null_mut(), nic_ref, nic_unref)
        }

        #[test]
        fn skroty_zakazane_i_dozwolone() {
            for kombinacja in [
                "ctrl+alt+t",
                "Alt+F2",
                "super+l",
                "ctrl+alt+Delete",
                "alt+F3",
                "control+shift+Escape",
                "win+t",
                "ctrl+alt+BackSpace",
            ] {
                assert!(skrot(kombinacja).is_err(), "{kombinacja}");
            }
            assert_eq!(
                skrot("ctrl+s").unwrap(),
                (vec!["Control_L".to_owned()], vec!["s".to_owned()])
            );
            assert_eq!(
                skrot("ctrl+shift+e").unwrap(),
                (
                    vec!["Control_L".to_owned(), "Shift_L".to_owned()],
                    vec!["e".to_owned()]
                )
            );
            assert_eq!(
                skrot("alt+F4").unwrap(),
                (vec!["Alt_L".to_owned()], vec!["F4".to_owned()])
            );
            assert_eq!(skrot("Return").unwrap(), (vec![], vec!["Return".to_owned()]));
            assert_eq!(skrot("enter").unwrap(), (vec![], vec!["Return".to_owned()]));
            assert_eq!(
                skrot("ctrl++").unwrap(),
                (vec!["Control_L".to_owned()], vec!["+".to_owned()])
            );
            assert!(skrot("ctrl+a+b").is_err());
            assert!(skrot("").is_err());
        }

        /// Znaki, które zobaczy program czytający mapę dopiero po całej porcji.
        fn odczytaj(tekst: &str, mapa: &mut [Vec<c_ulong>], kmin: c_int) -> (String, usize) {
            let znaki: Vec<Option<c_ulong>> = tekst
                .chars()
                .map(|z| (!z.is_ascii()).then(|| keysym(&z.to_string())))
                .collect();
            let porcje = plan_pisania(&znaki, mapa, kmin);
            let mut wynik = String::new();
            let mut litery = tekst.chars().zip(&znaki);
            for p in &porcje {
                for (kod, ks) in &p.przypisz {
                    mapa[(kod - kmin) as usize] = vec![*ks, *ks];
                }
                for (z, ks) in litery.by_ref().take(p.znakow) {
                    wynik.push(ks.map_or(z, |ks| {
                        let widoczny = mapa[(p.kody[&ks] - kmin) as usize][0] as u32;
                        char::from_u32(if widoczny > 0x0100_0000 { widoczny - 0x0100_0000 } else { widoczny }).unwrap()
                    }));
                }
            }
            (wynik, porcje.len())
        }

        #[test]
        fn kod_klawisza_nie_zmienia_znaczenia_w_trakcie_pisania() {
            let tekst = "Zażółć gęślą jaźń, listę zakupów i ŻÓŁTĄ ŁÓDŹ; ĄĆĘŃŚŹ „koniec”…";
            let klawiatura = |wolnych: usize| {
                let mut m = vec![vec![0x61, 0x41]; 4];
                m.extend(vec![vec![0; 2]; wolnych]);
                m
            };
            let mut mapa = klawiatura(30);
            assert_eq!(odczytaj(tekst, &mut mapa, 8), (tekst.to_owned(), 1));
            let po = mapa.clone();
            assert_eq!(odczytaj(tekst, &mut mapa, 8), (tekst.to_owned(), 1));
            assert_eq!(mapa, po, "drugi raz bez zmian w mapie");
            for wolnych in 1..6 {
                let mut mapa = klawiatura(wolnych);
                let (wynik, porcji) = odczytaj(tekst, &mut mapa, 8);
                assert_eq!(wynik, tekst);
                assert!(porcji > 1);
                assert_eq!(mapa[..4], klawiatura(0)[..], "klawisze układu zostają");
            }
        }

        /// Pisze tekst jak silnik do programu, który czyta mapę klawiszy najpóźniej, jak może: dopiero w przerwie przed
        /// zmianą znaczeń, a na końcu po całym tekście.
        fn wpisz_do_spoznionego(tekst: &str, mapa: &mut [Vec<c_ulong>], kmin: c_int) -> String {
            let odczytaj = |czekaja: &mut Vec<(char, Option<c_uint>)>, mapa: &[Vec<c_ulong>], ekran: &mut String| {
                ekran.extend(czekaja.drain(..).map(|(z, kod)| {
                    let Some(kod) = kod else { return z };
                    let ks = mapa[(kod as c_int - kmin) as usize][0] as u32;
                    char::from_u32(if ks > 0x0100_0000 { ks - 0x0100_0000 } else { ks }).unwrap()
                }));
            };
            let koniec = Instant::now() + Duration::from_secs(60);
            // układ zna litery ASCII, a kodu 1 nie ma w mapie
            let mut plan = Pisanie::nowe(tekst, mapa, kmin, koniec, &mut |_| (1, false));
            let (mut ekran, mut czekaja) = (String::new(), Vec::new());
            pisz_czesciami(tekst, &mut || None, &mut |czesc| {
                match czesc {
                    Czesc::Klawisz(k) => {
                        plan.krok()?;
                        czekaja.push((if *k == "Tab" { '\t' } else { '\n' }, None));
                    }
                    Czesc::Tekst(kawalek) => {
                        for z in kawalek.chars() {
                            let (kod, _) = plan.znak(z, &mut |przypisz, pisane| {
                                if pisane {
                                    odczytaj(&mut czekaja, mapa, &mut ekran);
                                }
                                for (kod, ks) in przypisz {
                                    mapa[(kod - kmin) as usize] = vec![*ks, *ks];
                                }
                            })?;
                            czekaja.push((z, (kod != 1).then_some(kod)));
                        }
                    }
                }
                Ok(())
            })
            .map_err(Blad::start)
            .unwrap();
            assert_eq!(plan.wyszlo, plan.razem);
            odczytaj(&mut czekaja, mapa, &mut ekran);
            ekran
        }

        #[test]
        fn kolejny_wiersz_nie_zmienia_liter_poprzedniego() {
            // wszystkie wolne klawisze zajęte znakami z wcześniejszego pisania
            let zajete = |znaki: &str| -> Vec<Vec<c_ulong>> {
                let ukladu = std::iter::repeat_n(vec![0x61, 0x41], 4);
                ukladu.chain(znaki.chars().map(|z| vec![keysym(&z.to_string()); 2])).collect()
            };
            for (tekst, znaki) in [
                ("może\n— tak", "ż"),
                ("może\n— tak", "żó"),
                ("żółw\n„gęś”\tłąka\r\nkoń", "żół"),
                ("ż\n\n—\nż\n—", "ż"),
                ("Zażółć\ngęślą\njaźń\n\nŻÓŁTĄ ŁÓDŹ\t„koniec”…", "ąćęł"),
                ("price: 5 €\n— café", "€"),
                ("bez polskich\nliter", "ż"),
                ("\n\tż\n", "—"),
            ] {
                let mut mapa = zajete(znaki);
                let ekran = wpisz_do_spoznionego(tekst, &mut mapa, 8);
                assert_eq!(ekran, tekst.replace("\r\n", "\n"), "klawisze zajęte: {znaki}");
            }
        }

        #[test]
        fn pisanie_po_czasie_mowi_ile_weszlo() {
            let tekst = "ab\r\ncd";
            let mapa = vec![vec![0, 0]; 4];
            let mut plan = Pisanie::nowe(tekst, &mapa, 8, Instant::now() + Duration::from_secs(60), &mut |_| (1, false));
            let mut zmian = 0;
            let bez_zmian = &mut |_: &Znaczenia, _: bool| zmian += 1;
            assert_eq!(plan.znak('a', bez_zmian).map_err(Blad::start), Ok((1, false)));
            plan.koniec = Instant::now();
            for blad in [plan.znak('b', bez_zmian).map(|_| ()), plan.krok()] {
                let Err(Blad::Odmowa(t)) = blad else { panic!("ma odmówić") };
                assert!(t.contains("wpisane 1 z 5 znaków"), "{t}");
            }
            assert_eq!(zmian, 0, "znaki układu nie zmieniają mapy");
            // wtyczka czeka dłużej, niż silnik pisze: inaczej zamknęłaby go w połowie tekstu
            for (akcja, czas) in [("pisz", CZAS_AKCJI), ("kroki", CZAS_PACZKI)] {
                let limit = jarvo_pulpit::czasy()[akcja].as_f64().unwrap_or(60.0);
                assert!(limit >= czas.as_secs_f64() + 30.0, "{akcja}: {limit}");
            }
        }

        #[test]
        fn czas_liczy_sie_dla_calej_paczki() {
            let kroki = [json!({"akcja": "pisz"}), json!({"akcja": "pisz"}), json!({"akcja": "czekaj"})];
            let paczka_z = |zostalo: u64, krok: u64| {
                let koniec = Instant::now() + Duration::from_millis(zostalo);
                let mut ruszyly = 0;
                let linie = paczka(&kroki, koniec, &mut |_, _| {
                    ruszyly += 1;
                    std::thread::sleep(Duration::from_millis(krok));
                    Ok(json!({"ok": true, "tekst": "wpisane"}))
                });
                (ruszyly, linie.map_err(Blad::start).unwrap())
            };
            let (ruszyly, linie) = paczka_z(60_000, 0);
            assert_eq!((ruszyly, linie.len()), (3, 3));
            // drugi krok zastaje koniec czasu paczki, choć sam jeszcze nic nie zużył
            let (ruszyly, linie) = paczka_z(50, 80);
            assert_eq!((ruszyly, linie.len()), (1, 2), "{linie:?}");
            assert!(linie[1].contains("2. BŁĄD pisz") && linie[1].contains("nie ruszyły"), "{linie:?}");
            // czekanie w paczce nie wychodzi poza jej koniec
            let koniec = Instant::now() + Duration::from_secs(5);
            assert_eq!((najdluzej(60.0, koniec), najdluzej(3.0, koniec)), (5.0, 3.0));
            assert_eq!(najdluzej(60.0, Instant::now()), 0.0);
        }

        #[test]
        fn linia_elementu_i_zmiana() {
            let e = Element {
                n: 3,
                rola: "push button".to_owned(),
                nazwa: "Zapisz".to_owned(),
                wartosc: None,
                stany: vec!["fokus".to_owned()],
                x: 640,
                y: 360,
                ekran: (0, 0, 0, 0),
                acc: pusty_obiekt(),
            };
            assert_eq!(linia_elementu(&e), "[3] przycisk „Zapisz” (fokus) @640,360");
            let pole = Element {
                n: 7,
                rola: "text".to_owned(),
                nazwa: String::new(),
                wartosc: Some("Zażółć".to_owned()),
                stany: vec![],
                x: 1,
                y: 2,
                ekran: (0, 0, 0, 0),
                acc: pusty_obiekt(),
            };
            assert_eq!(linia_elementu(&pole), "[7] pole tekstu = „Zażółć” @1,2");
            assert_eq!(zmiana(b"", b""), 0.0);
            assert_eq!(zmiana(&[0u8; 100], &[0u8; 100]), 0.0);
            let drugi: Vec<u8> = std::iter::repeat_n(0u8, 90).chain(std::iter::repeat_n(255u8, 10)).collect();
            assert!((zmiana(&[0u8; 100], &drugi) - 0.1).abs() < 1e-12);
            assert_eq!(zmiana(&[], &[1u8]), 1.0);
        }

        #[test]
        fn enter_i_tab_w_tekscie_przechodza_kontrole_platnosci() {
            let uwagi = json!({"rola": "text", "nazwa": "Uwagi"});
            let kup = json!({"rola": "push button", "nazwa": "Kup teraz za 129 zł", "przodkowie": []});
            let karta = json!({"rola": "text", "nazwa": "Numer karty", "atrybuty": {}});
            let proba = |tekst: &str, pola: &[&Value]| {
                let mut kolejne = pola.iter().map(|p| (*p).clone());
                let mut wyslane = Vec::new();
                let wynik = pisz_czesciami(tekst, &mut || kolejne.next(), &mut |c| {
                    wyslane.push(match c {
                        Czesc::Tekst(t) => (*t).to_owned(),
                        Czesc::Klawisz(k) => format!("<{k}>"),
                    });
                    Ok(())
                });
                (wynik.is_ok(), wyslane.concat())
            };
            assert_eq!(proba("Dzień dobry", &[]), (true, "Dzień dobry".to_owned()));
            assert_eq!(proba("a\nb\r\tc", &[&uwagi; 4]), (true, "a<Return>b<Return><Tab>c".to_owned()));
            // koniec linii Windows to jeden Enter, a pusta linia to dalej dwa
            assert_eq!(proba("a\r\nb\r\n\r\n", &[&uwagi; 4]), (true, "a<Return>b<Return><Return>".to_owned()));
            // Enter przy fokusie na „Kup teraz” nie wychodzi
            assert_eq!(proba("x\n", &[&kup]), (false, "x".to_owned()));
            // Tab przenosi fokus do pola karty: reszta tekstu tam nie trafia
            assert_eq!(proba("Jan\t1234", &[&karta]), (false, "Jan<Tab>".to_owned()));
        }

        #[test]
        fn zrzut_zapisuje_sie_bez_systemowego_libjpeg() {
            let (w, h) = (64, 48);
            let px: Vec<u8> = (0..w * h).flat_map(|i| [(i % w * 4) as u8, (i / w * 5) as u8, 90]).collect();
            let jpeg = BASE64.decode(zrzut_jpeg(w, h, &px).unwrap()).unwrap();
            let ppm = jarvo_konwerter::zamien(&jpeg, "jpg", "ppm", &Default::default()).unwrap();
            // nagłówek PNM, a za nim surowe RGB
            assert!((px.len() + 1..px.len() + 200).contains(&ppm.len()), "wymiary: {}", ppm.len());
            let piksele = &ppm[ppm.len() - px.len()..];
            let roznica: u64 = piksele.iter().zip(&px).map(|(a, b)| u64::from(a.abs_diff(*b))).sum();
            assert!(roznica / (px.len() as u64) < 6, "średnia różnica za duża: {roznica}");
        }

        #[test]
        fn zamkniety_program_nie_zostaje_zombie() {
            let proc = Command::new("true").spawn().unwrap();
            let wpis = format!("/proc/{}", proc.id());
            odbierz_w_tle(proc);
            let koniec = Instant::now() + Duration::from_secs(5);
            while Path::new(&wpis).exists() {
                assert!(Instant::now() < koniec, "{wpis} dalej jest: zombie");
                std::thread::sleep(Duration::from_millis(5));
            }
        }

        #[test]
        fn zasady_pulpitu() {
            let kup = json!({"rola": "push button", "nazwa": "Kup teraz za 129 zł", "przodkowie": []});
            assert!(sprawdz_klik(Some(&kup)).is_err());
            assert!(sprawdz_pisanie("tekst", Some(&kup)).is_err());
            let eksport = json!({"rola": "push button", "nazwa": "Eksportuj", "przodkowie": []});
            assert!(sprawdz_klik(Some(&eksport)).is_ok());
            assert!(sprawdz_klik(None).is_ok());
            let pole = json!({"rola": "text", "nazwa": "Numer karty", "atrybuty": {}});
            assert!(sprawdz_pisanie("1234", Some(&pole)).is_err());
            let uwagi = json!({"rola": "text", "nazwa": "Uwagi"});
            let karta = concat!("4111 ", "1111 ", "1111 ", "1111");
            assert!(sprawdz_pisanie(karta, Some(&uwagi)).is_err());
            let token = concat!("ghp_", "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa");
            assert!(sprawdz_pisanie(token, None).is_err());
            let tytul = json!({"rola": "text", "nazwa": "Tytuł"});
            assert!(sprawdz_pisanie("Zażółć gęślą jaźń 123", Some(&tytul)).is_ok());
        }

        #[test]
        fn okna_zakazane_i_awarii() {
            assert!(TERMINALE.is_match("Xfce4-terminal xfce4-terminal"));
            assert!(TERMINALE.is_match("Xfrun4 xfrun4"));
            assert!(!TERMINALE.is_match("Gimp-3.2 gimp"));
            assert!(OKNA_AWARII.is_match("Apport-gtk apport-gtk"));
        }

        #[test]
        fn appimage_po_znaczniku() {
            let baza = std::env::temp_dir();
            let a = baza.join(format!("jarvo-pulpit-a-{}", std::process::id()));
            let b = baza.join(format!("jarvo-pulpit-b-{}", std::process::id()));
            let brak = baza.join(format!("jarvo-pulpit-brak-{}", std::process::id()));
            std::fs::write(&a, b"\x7fELF\x02\x01\x01\x00AI\x02\0\0\0").unwrap();
            std::fs::write(&b, b"\x7fELF\x02\x01\x01\x00\0\0\0\0\0").unwrap();
            assert!(appimage(a.to_str().unwrap()));
            assert!(!appimage(b.to_str().unwrap()));
            assert!(!appimage(brak.to_str().unwrap()));
            let _ = std::fs::remove_file(a);
            let _ = std::fs::remove_file(b);
        }
    }
}
