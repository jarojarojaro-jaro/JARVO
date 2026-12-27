//! Twarde zasady Komputera natywnie: przekład 1:1 `komputer/zasady_natywne.py` (wyrocznia `c69cbc2b`)
//! wprost na `jarvo_logika_komputera::infra_zasady` (`jarvo_logika_komputera::infra_zasady`).
//!
//! Rdzeń (`infra_zasady::ocen`) ocenia płatności, karty, sekrety, adresy, skróty narzędzi deweloperskich,
//! accesskey, okno nieaktywne i pauzę. Ten moduł dokłada zasady oceniane PRZED rdzeniem:
//! - `schowek`: Ctrl/Cmd+V, Shift+Insert, Ctrl+Shift+V oraz Ctrl/Cmd+C/X, Ctrl+Insert — odmowa,
//! - `skrot_przegladarki`: skróty okna przeglądarki — odmowa,
//! - `okno_wrazliwe`: OK (klik, Enter) w oknie JavaScript z wrażliwym tekstem — robi właściciel,
//! - `wybor_pliku`: klik, Enter albo spacja na polu wyboru pliku — plik wybiera właściciel,
//! - `pole_wrazliwe`: pojedynczy znak w polu karty/CVV/BLIK bez zgody `platnosc` — wymaga zgody,
//! - `weryfikacja_czlowieka`: jedno kliknięcie okienka „jestem człowiekiem” na stronę w karcie; drugie
//!   albo każde po nieudanej weryfikacji — odmowa z drogą na telefon floty i do właściciela.
//!
//! Błąd oceny (kontekstu, maski, nieprawidłowy element) to odmowa `blad_zasady`: zasady nigdy nie są łagodniejsze
//! od Pythona.

use crate::zgoda::{GRANICA_SLOWA_PY, SPACJA_PY};
use jarvo_fundament::wspolne::{lista_wartosci, tekst_lub_pusty};
use std::collections::HashSet;
use std::sync::LazyLock;

use fancy_regex::Regex as FancyRegex;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_komputera::infra_zasady::{
    CZLOWIEK, DZIALANIA, KLAWISZE_ENTER, ODMOWA, ROLE_DZIALANIA, SESJA_BEZ_EKRANU, Werdykt, ZgodyStan, bez_zgody,
    celowane, etykieta, napis, opis_z_maska, pokaz_z_maska, pole_platnosci_z_maska, przycisk_wrazliwy, rola,
    skrot as skrot_rdzenia, wrazliwa_etykieta,
};
use regex::Regex;
use serde_json::{Map, Value};

const SLOWO_PY: &str = r"\p{L}\p{N}_";
/// Skróty, które wklejają ze schowka właściciela albo go zmieniają (po normalizacji `infra_zasady::skrot`).
pub(crate) const SCHOWEK: &[&[&str]] = &[
    &["ctrl", "v"],
    &["super", "v"],
    &["shift", "insert"],
    &["ctrl", "shift", "v"],
    &["shift", "super", "v"],
    &["ctrl", "c"],
    &["super", "c"],
    &["ctrl", "x"],
    &["super", "x"],
    &["ctrl", "insert"],
    &["ctrl", "shift", "c"],
];

const LITERY_PRZEGLADARKI: &str = "ltnosphjudkeqmwfg";

/// Skróty okna przeglądarki (Windows i Linux z Ctrl, macOS z Cmd); Ctrl+Shift+I/J/C/O/Delete i F12 ma już rdzeń.
pub(crate) static SKROTY_PRZEGLADARKI: LazyLock<HashSet<Vec<String>>> = LazyLock::new(|| {
    let mut zbior: HashSet<Vec<String>> = HashSet::new();
    for m in ["ctrl", "super"] {
        for k in LITERY_PRZEGLADARKI.chars() {
            zbior.insert(vec![m.to_owned(), k.to_string()]);
        }
    }
    for k in "ntbwamqd".chars() {
        zbior.insert(vec!["ctrl".to_owned(), "shift".to_owned(), k.to_string()]);
        zbior.insert(vec!["shift".to_owned(), "super".to_owned(), k.to_string()]);
    }
    for k in ["d", "e", "f", "home", "left", "right"] {
        zbior.insert(vec!["alt".to_owned(), k.to_owned()]);
    }
    for k in ["f6", "f1", "f10", "f11", "f3"] {
        zbior.insert(vec![k.to_owned()]);
    }
    for sekwencja in [
        vec!["ctrl", "tab"],
        vec!["ctrl", "shift", "tab"],
        vec!["ctrl", "page_up"],
        vec!["ctrl", "page_down"],
        vec!["ctrl", "prior"],
        vec!["ctrl", "next"],
        vec!["ctrl", "pageup"],
        vec!["ctrl", "pagedown"],
        vec!["alt", "super", "left"],
        vec!["alt", "super", "right"],
        vec!["super", "comma"],
        vec!["super", ","],
        vec!["ctrl", "f4"],
        vec!["alt", "f4"],
    ] {
        zbior.insert(sekwencja.into_iter().map(str::to_owned).collect());
    }
    for m in ["ctrl", "super", "alt"] {
        for i in 0..10 {
            zbior.insert(vec![m.to_owned(), i.to_string()]);
        }
    }
    zbior
});

/// Tekst okna JavaScript, którego OK zatwierdza właściciel (rdzenie słów, bo okno pyta pełnym zdaniem).
pub(crate) static OKNO_WRAZLIWE: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"(?i)zap[lł]ac|p[lł]atno|op[lł]ac|przelew|blik|kup|zakup|zam[oó]w|subskryb|wykup|zaloguj|logowan|rejestr|wy[sś][lł]|prze[sś][lł]|opublik|publik|udost[eę]pni|usu[nń]{w}*{s}+(?:{w}+{s}+)?kont|zamkn{w}*{s}+(?:{w}+{s}+)?kont|{g}pay|{g}buy|purchase|{g}order|checkout|subscri|sign ?in|log ?in|register|{g}send|submit|publish|{g}share|delete{s}+(?:{w}+{s}+)?account|close{s}+(?:{w}+{s}+)?account",
        w = format!("[{SLOWO_PY}]"),
        s = format!("[{SPACJA_PY}]"),
        g = GRANICA_SLOWA_PY
    );
    FancyRegex::new(&wzor).expect("wzór okna wrażliwego")
});

/// Okienko „jestem człowiekiem”: napis elementu albo adres ramki, w której leży.
pub(crate) static WERYFIKACJA: LazyLock<FancyRegex> = LazyLock::new(|| {
    let wzor = format!(
        r"(?i){g}(?:re|h)?captcha{g}|turnstile|nie jestem robotem|jestem cz[lł]owiekiem|(?:potwierd[zź]|zweryfikuj),? [zż]e jeste[sś] cz[lł]owiekiem|i.?m not a robot|i am not a robot|(?:verify|confirm) (?:that )?you(?: a|.)re (?:a )?human|human verification|are you (?:a )?(?:human|robot)",
        g = GRANICA_SLOWA_PY
    );
    FancyRegex::new(&wzor).expect("wzór weryfikacji człowieka")
});

/// Ramka serwisu weryfikacji (Turnstile, reCAPTCHA, hCaptcha, DataDome, Arkose).
pub(crate) static RAMKA_WERYFIKACJI: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(
        r"(?i)^https?://(?:[^/]*\.)?(?:challenges\.cloudflare\.com|hcaptcha\.com|recaptcha\.net|captcha-delivery\.com|arkoselabs\.com|funcaptcha\.com)(?:[:/]|(?:\n)?\z)|^https?://(?:www\.)?google\.com/recaptcha/",
    )
    .expect("wzór ramki weryfikacji")
});

/// Strona po nieudanej weryfikacji. Składnia wspólna Pythona i JavaScriptu (sterownik sprawdza nią tekst ramek).
pub(crate) const WERYFIKACJA_NIEUDANA: &str = concat!(
    r"weryfikacja (?:negatywna|nieudana|nie powiod[lł]a si[eę])|nie uda[lł]o si[eę] (?:zweryfikowa|potwierdzi)|",
    r"nie mo[zż]emy (?:zweryfikowa|potwierdzi)|(?:could ?n.?t|could not|unable to|failed to) verify|",
    r"verification (?:failed|unsuccessful|expired)|sorry, you have been blocked"
);

static NIEUDANA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!("(?i){WERYFIKACJA_NIEUDANA}")).expect("wzór nieudanej weryfikacji"));

const DRUGI_POZIOM: &[&str] = &["co", "com", "org", "net", "gov", "edu", "ac"];

/// Rozszerzenie `jarvo_logika_komputera::infra_zasady::Kontekst` o metody, których wymaga `zasady_natywne.py`.
pub(crate) trait KontekstNatywny: jarvo_logika_komputera::infra_zasady::Kontekst {
    /// `KontekstCDP.weryfikacja(args)`: `(strona, liczba prób okienka, czy nieudana)`.
    /// `None` oznacza kontekst bez tej metody (w Pythonie `getattr(ctx, "weryfikacja", None) is None`).
    fn weryfikacja(&self, _args: &Value) -> Result<Option<(String, i64, bool)>, Self::Blad> {
        Ok(None)
    }

    /// Zapisuje `ctx.proba_weryfikacji = strona` (Python ustawia pole na kontekście).
    fn ustaw_probe_weryfikacji(&self, _strona: Option<&str>) {}
}

fn puste_dane() -> Value {
    Value::Object(Map::new())
}

fn dane_kategoria(kategoria: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("kategoria".to_owned(), Value::String(kategoria.to_owned()));
    Value::Object(mapa)
}

fn blad_kontekstu<K: KontekstNatywny>(tekst: &str) -> K::Blad {
    K::z_bledu(Blad::komunikat(Rodzaj::ZlaWartosc, tekst.to_owned()))
}

fn blad_zasady() -> Werdykt {
    Werdykt::nowy(
        ODMOWA,
        "blad_zasady",
        "wewnętrzny błąd zasad; działanie wstrzymane",
        "",
        puste_dane(),
    )
}

fn tekst_z_mapy(mapa: &Map<String, Value>, klucz: &str) -> String {
    tekst_lub_pusty(mapa.get(klucz))
}

fn tekst_pole_z_domyslna(mapa: &Map<String, Value>, klucz: &str) -> String {
    match mapa.get(klucz) {
        Some(v) => tekst_pythona(v),
        None => String::new(),
    }
}

fn sprawdz_el_opcjonalnie<K: KontekstNatywny>(el: Option<&Value>) -> Result<Option<&Value>, K::Blad> {
    if let Some(v) = el
        && prawdziwa(v)
        && !v.is_object()
    {
        return Err(blad_kontekstu::<K>("element nie jest słownikiem"));
    }
    Ok(el)
}

fn czy_nieznany<K: KontekstNatywny>(el: &Value) -> Result<bool, K::Blad> {
    let mapa = el
        .as_object()
        .ok_or_else(|| blad_kontekstu::<K>("element nie jest słownikiem"))?;
    Ok(mapa.get("nieznany").is_some_and(prawdziwa))
}

fn jest_skrotem_w(sk: &[String], zbior: &[&[&str]]) -> bool {
    zbior
        .iter()
        .any(|wzorzec| wzorzec.len() == sk.len() && wzorzec.iter().zip(sk).all(|(a, b)| *a == b.as_str()))
}

/// Strona (domena) adresu karty do liczenia prób weryfikacji; `example.co.uk` bierze trzy człony.
pub(crate) fn strona(adres: &str) -> String {
    let host = match crate::zgoda::hostname_z_url(adres) {
        Some(h) => h.to_lowercase().trim_end_matches('.').to_owned(),
        None => String::new(),
    };
    let czlony: Vec<&str> = host.split('.').collect();
    if czlony.len() > 2
        && czlony[czlony.len() - 1].chars().count() == 2
        && DRUGI_POZIOM.contains(&czlony[czlony.len() - 2])
    {
        return czlony[czlony.len() - 3..].join(".");
    }
    let start = czlony.len().saturating_sub(2);
    czlony[start..].join(".")
}

/// Element okienka „jestem człowiekiem”: napis, ramka serwisu weryfikacji albo przodek-ramka/dokument z napisem.
pub(crate) fn weryfikacja_czlowieka(el: Option<&Value>) -> bool {
    let Some(el) = el else {
        return false;
    };
    if !prawdziwa(el) {
        return false;
    }
    let Some(mapa) = el.as_object() else {
        return false;
    };
    let kandydat = mapa
        .get("sciezka_przodkow")
        .filter(|v| prawdziwa(v))
        .or_else(|| mapa.get("przodkowie").filter(|v| prawdziwa(v)));
    let ramki: &[Value] = match kandydat {
        None => &[],
        Some(Value::Array(lista)) => lista.as_slice(),
        Some(_) => return true,
    };
    if WERYFIKACJA.is_match(&etykieta(Some(el))).unwrap_or(true) {
        return true;
    }
    let adres = tekst_z_mapy(mapa, "adres_ramki");
    if RAMKA_WERYFIKACJI.is_match(&adres) {
        return true;
    }
    for p in ramki {
        let Some(pm) = p.as_object() else {
            continue;
        };
        let rola_ok = pm
            .get("rola")
            .and_then(Value::as_str)
            .is_some_and(|r| matches!(r, "internal frame" | "document web"));
        if !rola_ok {
            continue;
        }
        let nazwa = tekst_z_mapy(pm, "nazwa");
        if WERYFIKACJA.is_match(&napis(&nazwa)).unwrap_or(true) {
            return true;
        }
    }
    false
}

/// `nieudana_weryfikacja(tekst)`: strona pokazuje nieudaną weryfikację.
pub(crate) fn nieudana_weryfikacja(tekst: &str) -> bool {
    NIEUDANA.is_match(&napis(tekst))
}

/// `_skrot(args, nazwa)`: znormalizowany skrót z argumentów `press_key`/`hotkey`.
pub(crate) fn skrot(args: &Value, nazwa: &str) -> Vec<String> {
    let mapa = args.as_object();
    let mut klawisze: Vec<Value> = Vec::new();
    if nazwa == "press_key" {
        klawisze.push(mapa.and_then(|m| m.get("key")).cloned().unwrap_or(Value::Null));
        klawisze.extend(lista_wartosci(mapa.and_then(|m| m.get("modifiers"))));
    } else {
        klawisze.extend(lista_wartosci(mapa.and_then(|m| m.get("keys"))));
    }
    let teksty: Vec<String> = klawisze.iter().filter(|k| prawdziwa(k)).map(tekst_pythona).collect();
    skrot_rdzenia(&teksty)
}

/// Odmowa skrótu płatności (wpisanie tekstu w przycisk płatności).
pub(crate) fn odmowa_skrotu_platnosci() -> Werdykt {
    Werdykt::nowy(
        ODMOWA,
        "platnosc_klik",
        "Płatność wymaga pojedynczego kliknięcia w przycisk z ceną. Nie wysłano formularza.",
        "",
        puste_dane(),
    )
}

/// `_okno_js(el)`: OK w oknie JavaScript z wrażliwym tekstem zatwierdza właściciel.
pub(crate) fn okno_js<K: KontekstNatywny>(
    el: Option<&Value>,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Result<Option<Werdykt>, K::Blad> {
    let Some(el_val) = el else {
        return Ok(None);
    };
    if !prawdziwa(el_val) {
        return Ok(None);
    }
    let Some(mapa) = el_val.as_object() else {
        return Err(blad_kontekstu::<K>("element nie jest słownikiem"));
    };
    let Some(dialog_v) = mapa.get("dialog") else {
        return Ok(None);
    };
    if !prawdziwa(dialog_v) {
        return Ok(None);
    }
    let Some(dialog) = dialog_v.as_object() else {
        return Err(blad_kontekstu::<K>("dialog nie jest słownikiem"));
    };
    let akceptuje = dialog.get("akceptuje").is_some_and(prawdziwa);
    if !akceptuje {
        return Ok(None);
    }
    let wiadomosc = tekst_z_mapy(dialog, "wiadomosc");
    let tekst = napis(&wiadomosc);
    let wrazliwa = wrazliwa_etykieta(&tekst);
    let okno = OKNO_WRAZLIWE
        .is_match(&tekst)
        .map_err(|e| blad_kontekstu::<K>(&e.to_string()))?;
    if wrazliwa || okno {
        let pokazany = pokaz_z_maska(&wiadomosc, 80, &mut *maska)?;
        let cel = opis_z_maska(Some(el_val), &mut *maska)?;
        let powod = format!("okno potwierdzenia „{pokazany}” zatwierdza właściciel (Anuluj możesz kliknąć sam)");
        return Ok(Some(Werdykt::nowy(CZLOWIEK, "okno_wrazliwe", powod, cel, puste_dane())));
    }
    Ok(None)
}

/// `_plik(el)`: plik do wysłania wybiera właściciel.
pub(crate) fn plik<K: KontekstNatywny>(
    el: Option<&Value>,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Result<Option<Werdykt>, K::Blad> {
    let Some(el_val) = el else {
        return Ok(None);
    };
    if !prawdziwa(el_val) {
        return Ok(None);
    }
    let Some(mapa) = el_val.as_object() else {
        return Err(blad_kontekstu::<K>("element nie jest słownikiem"));
    };
    let ma_plik = mapa.get("plik").is_some_and(prawdziwa);
    let atrybuty = match mapa.get("atrybuty").filter(|v| prawdziwa(v)) {
        None => None,
        Some(Value::Object(m)) => Some(m),
        Some(_) => return Err(blad_kontekstu::<K>("atrybuty nie są słownikiem")),
    };
    let atrybuty_ok = atrybuty.is_some_and(|atr| {
        tekst_pole_z_domyslna(atr, "tag").to_lowercase() == "input"
            && tekst_pole_z_domyslna(atr, "text-input-type").to_lowercase() == "file"
    });
    if ma_plik || atrybuty_ok {
        let cel = opis_z_maska(Some(el_val), &mut *maska)?;
        return Ok(Some(Werdykt::nowy(
            CZLOWIEK,
            "wybor_pliku",
            "plik do wysłania wybiera właściciel (wybór pliku z jego dysku)",
            cel,
            puste_dane(),
        )));
    }
    Ok(None)
}

/// `_weryfikacja(el, args, ctx)`: jedno kliknięcie okienka „jestem człowiekiem” na stronę w karcie.
pub(crate) fn weryfikacja<K: KontekstNatywny>(
    el: Option<&Value>,
    args: &Value,
    ctx: &K,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Result<Option<Werdykt>, K::Blad> {
    if !weryfikacja_czlowieka(el) {
        return Ok(None);
    }
    let Some((adres, proby, nieudana)) = ctx.weryfikacja(args)? else {
        return Ok(None);
    };
    if proby == 0 && !nieudana {
        ctx.ustaw_probe_weryfikacji(Some(&adres));
        return Ok(None);
    }
    let nazwa = if adres.is_empty() {
        "tej stronie".to_owned()
    } else {
        adres.clone()
    };
    let przyczyna = if nieudana {
        "strona pokazuje nieudaną weryfikację"
    } else {
        "jedno kliknięcie na tej stronie w tej karcie już było i nie przeszło"
    };
    let powod = format!(
        "okienko „jestem człowiekiem” na {nazwa}: {przyczyna}. Drugiej próby w Komputerze nie ma: nie klikaj go ponownie, nie zmieniaj przeglądarki ani user-agenta i nie obchodź sprawdzenia. Ten sam krok dokończ teraz na telefonie floty: MCP `phone`, Chrome na telefonie, to samo konto i ten sam adres. Bez telefonu albo gdy on też nie przejdzie → zakończ pracę karty na ekranie: `kanban_block` z `kind: needs_input` i jednym zdaniem dla właściciela, np. „{nazwa}: sprawdzenie „jestem człowiekiem” nie przepuszcza Komputera, kliknij je raz w oknie Komputera albo na telefonie”; w rozmowie bez karty to samo zdanie właścicielowi"
    );
    let cel = opis_z_maska(el, &mut *maska)?;
    let dane = if adres.is_empty() {
        puste_dane()
    } else {
        let mut mapa = Map::new();
        mapa.insert("strona".to_owned(), Value::String(adres));
        Value::Object(mapa)
    };
    Ok(Some(Werdykt::nowy(ODMOWA, "weryfikacja_czlowieka", powod, cel, dane)))
}

/// `ocen(nazwa, args, ctx)`: werdykt zasady natywnej albo `None` (wtedy ocenia rdzeń). Błąd to odmowa.
pub(crate) fn ocen<K: KontekstNatywny>(
    nazwa: &str,
    args: &Value,
    ctx: &K,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Option<Werdykt> {
    match ocen_wynik(nazwa, args, ctx, maska) {
        Ok(wynik) => wynik,
        Err(_) => Some(blad_zasady()),
    }
}

/// Wersja `ocen` z błędem kontekstu do zalogowania przez wołającego; błąd trzeba zamienić na odmowę.
pub(crate) fn ocen_wynik<K: KontekstNatywny>(
    nazwa: &str,
    args: &Value,
    ctx: &K,
    maska: &mut dyn FnMut(&str) -> Result<String, K::Blad>,
) -> Result<Option<Werdykt>, K::Blad> {
    let puste = Value::Object(Map::new());
    let args = if args.is_object() { args } else { &puste };
    if !DZIALANIA.contains(&nazwa) {
        return Ok(None);
    }
    if ctx.wstrzymane()? && !SESJA_BEZ_EKRANU.contains(&nazwa) {
        return Ok(None);
    }
    if nazwa == "press_key" || nazwa == "hotkey" {
        let sk = skrot(args, nazwa);
        if jest_skrotem_w(&sk, SCHOWEK) {
            return Ok(Some(Werdykt::nowy(
                ODMOWA,
                "schowek",
                "schowek właściciela jest poza Komputerem: agent nie wkleja z niego i go nie zmienia; tekst wpisz przez type_text",
                "",
                puste_dane(),
            )));
        }
        if SKROTY_PRZEGLADARKI.contains(&sk) {
            let powod = format!(
                "skrót {} steruje oknem przeglądarki (pasek adresu, karty, pliki, druk, ustawienia); adres otwórz przez navigate, paskiem adresu (element 0 migawki: klik, type, Enter), launch_app albo linkiem na stronie",
                sk.join("+")
            );
            return Ok(Some(Werdykt::nowy(
                ODMOWA,
                "skrot_przegladarki",
                powod,
                "",
                puste_dane(),
            )));
        }
    }
    let celowane_teraz = celowane(args);
    if matches!(nazwa, "click" | "double_click" | "drag" | "right_click") {
        let el_owned = if celowane_teraz { ctx.cel("click", args)? } else { None };
        let el = sprawdz_el_opcjonalnie::<K>(el_owned.as_ref())?;
        if let Some(el_val) = el.filter(|e| prawdziwa(e))
            && !czy_nieznany::<K>(el_val)?
        {
            if nazwa == "right_click" {
                return okno_js::<K>(Some(el_val), &mut *maska);
            }
            if let Some(w) = okno_js::<K>(Some(el_val), &mut *maska)? {
                return Ok(Some(w));
            }
            if let Some(w) = plik::<K>(Some(el_val), &mut *maska)? {
                return Ok(Some(w));
            }
            return weryfikacja(Some(el_val), args, ctx, &mut *maska);
        }
        return Ok(None);
    }
    if nazwa == "press_key" || nazwa == "hotkey" {
        let sk = skrot(args, nazwa);
        let znak_po_znaku = match sk.last() {
            Some(ostatni) => ostatni.chars().count() == 1 && sk[..sk.len() - 1].iter().all(|k| k.as_str() == "shift"),
            None => false,
        };
        if znak_po_znaku {
            let el = if celowane_teraz {
                ctx.cel(nazwa, args)?
            } else {
                ctx.fokus(args)?
            };
            if let Some(el_val) = el.as_ref() {
                let mapa = el_val
                    .as_object()
                    .ok_or_else(|| blad_kontekstu::<K>("element nie jest słownikiem"))?;
                if mapa.get("nieznany").is_some_and(prawdziwa) {
                    return Ok(Some(Werdykt::nowy(
                        ODMOWA,
                        "nieznany_cel",
                        "nie wiem, gdzie trafi znak (fokus się zmienił albo pola nie da się sprawdzić); zrób get_window_state i kliknij pole",
                        "",
                        puste_dane(),
                    )));
                }
            }
            let powod = pole_platnosci_z_maska(el.as_ref(), &mut *maska)?;
            if let Some(powod) = powod {
                let mut zgody = ZgodyStan::nowe();
                if !zgody.ma("platnosc", ctx)? {
                    let bez = bez_zgody("platnosc").map_err(|b| K::z_bledu(b))?;
                    let cel_opis = opis_z_maska(el.as_ref(), &mut *maska)?;
                    let tekst = format!("{powod}: kartę, CVV i BLIK, także znak po znaku ({bez})");
                    return Ok(Some(Werdykt::nowy(
                        CZLOWIEK,
                        "pole_wrazliwe",
                        tekst,
                        cel_opis,
                        dane_kategoria("platnosc"),
                    )));
                }
            }
            // spacja wpisuje znak, ale na przycisku działa jak klik: dalsze zasady też jej dotyczą
            if sk.last().is_none_or(|k| k != " ") {
                return Ok(None);
            }
        }
        let Some(ostatni) = sk.last() else {
            return Ok(None);
        };
        let aktywujacy =
            KLAWISZE_ENTER.contains(&ostatni.as_str()) || matches!(ostatni.as_str(), "space" | "kp_space" | " ");
        if !aktywujacy {
            return Ok(None);
        }
        let el_owned = if celowane_teraz {
            ctx.cel(nazwa, args)?
        } else {
            ctx.fokus(args)?
        };
        let el = sprawdz_el_opcjonalnie::<K>(el_owned.as_ref())?;
        if let Some(el_val) = el.filter(|e| prawdziwa(e))
            && !czy_nieznany::<K>(el_val)?
        {
            if KLAWISZE_ENTER.contains(&ostatni.as_str())
                && let Some(zly) = okno_js::<K>(Some(el_val), &mut *maska)?
            {
                return Ok(Some(zly));
            }
            if let Some(w) = plik::<K>(Some(el_val), &mut *maska)? {
                return Ok(Some(w));
            }
            return weryfikacja(Some(el_val), args, ctx, &mut *maska);
        }
        return Ok(None);
    }
    if nazwa == "type_text" {
        let el_owned = if celowane_teraz {
            ctx.cel(nazwa, args)?
        } else {
            ctx.fokus(args)?
        };
        let el = sprawdz_el_opcjonalnie::<K>(el_owned.as_ref())?;
        if let Some(el_val) = el.filter(|e| prawdziwa(e))
            && !czy_nieznany::<K>(el_val)?
        {
            let mapa = el_val
                .as_object()
                .ok_or_else(|| blad_kontekstu::<K>("element nie jest słownikiem"))?;
            let tekst = tekst_lub_pusty(args.as_object().and_then(|m| m.get("text")));
            if ROLE_DZIALANIA.contains(&rola(el_val).as_str()) && przycisk_wrazliwy(Some(el_val)).is_some() {
                return Ok(Some(odmowa_skrotu_platnosci()));
            }
            if celowane_teraz && let Some(przodkowie) = mapa.get("przodkowie").filter(|v| prawdziwa(v)) {
                if let Value::Array(lista) = przodkowie {
                    for p in lista.iter().take(4) {
                        if ROLE_DZIALANIA.contains(&rola(p).as_str()) && przycisk_wrazliwy(Some(p)).is_some() {
                            return Ok(Some(odmowa_skrotu_platnosci()));
                        }
                    }
                } else {
                    return Err(blad_kontekstu::<K>("przodkowie nie są listą"));
                }
            }
            if mapa.get("dialog").is_some_and(prawdziwa) && (tekst.contains('\n') || tekst.contains('\r')) {
                let dialog_v = mapa.get("dialog").cloned().unwrap_or(Value::Null);
                let Some(dialog) = dialog_v.as_object() else {
                    return Err(blad_kontekstu::<K>("dialog nie jest słownikiem"));
                };
                let mut nowy_dialog = dialog.clone();
                nowy_dialog.insert("akceptuje".to_owned(), Value::Bool(true));
                let mut nowy_el = mapa.clone();
                nowy_el.insert("dialog".to_owned(), Value::Object(nowy_dialog));
                let nowy_el_val = Value::Object(nowy_el);
                if let Some(zly) = okno_js::<K>(Some(&nowy_el_val), &mut *maska)? {
                    return Ok(Some(zly));
                }
            }
        }
        return Ok(None);
    }
    if nazwa == "set_value" {
        let el_owned = ctx.cel(nazwa, args)?;
        let el = sprawdz_el_opcjonalnie::<K>(el_owned.as_ref())?;
        if let Some(el_val) = el.filter(|e| prawdziwa(e))
            && !czy_nieznany::<K>(el_val)?
        {
            return plik::<K>(Some(el_val), &mut *maska);
        }
        return Ok(None);
    }
    Ok(None)
}

#[cfg(test)]
pub(crate) mod testy_cdp;

#[cfg(test)]
mod testy {
    use super::*;

    struct PoProbie;

    impl jarvo_logika_komputera::infra_zasady::Kontekst for PoProbie {
        type Blad = Blad;

        fn wstrzymane(&self) -> Result<bool, Blad> {
            Ok(false)
        }

        fn powod_pauzy(&self) -> Result<String, Blad> {
            Ok(String::new())
        }

        fn cel(&self, _nazwa: &str, _args: &Value) -> Result<Option<Value>, Blad> {
            Ok(Some(
                serde_json::json!({"rola": "check box", "nazwa": "Potwierdź, że jesteś człowiekiem"}),
            ))
        }

        fn fokus(&self, _args: &Value) -> Result<Option<Value>, Blad> {
            Ok(None)
        }

        fn program(&self, _pid: i64) -> Result<String, Blad> {
            Ok(String::new())
        }

        fn aktywne_okno(&self) -> Result<Option<i64>, Blad> {
            Ok(None)
        }

        fn pid_okna(&self, _okno: i64) -> Result<Option<i64>, Blad> {
            Ok(None)
        }

        fn zgody(&self) -> Result<Vec<String>, Blad> {
            Ok(Vec::new())
        }

        fn z_bledu(blad: Blad) -> Blad {
            blad
        }
    }

    impl KontekstNatywny for PoProbie {
        fn weryfikacja(&self, _args: &Value) -> Result<Option<(String, i64, bool)>, Blad> {
            Ok(Some(("sklep.test".to_owned(), 1, true)))
        }
    }

    #[test]
    fn rada_po_nieudanej_weryfikacji_pasuje_do_kazdej_instalacji() {
        let args = serde_json::json!({"element_token": "s1:1"});
        let w = ocen("click", &args, &PoProbie, &mut |t| Ok(t.to_owned())).unwrap();
        assert_eq!(w.kod, "weryfikacja_czlowieka");
        for obce in ["third", "first", "VNC", "Tailscale"] {
            assert!(!w.powod.contains(obce), "{obce}: {}", w.powod);
        }
        assert!(
            w.powod.contains("sklep.test") && w.powod.contains("telefon"),
            "{}",
            w.powod
        );
    }
}
