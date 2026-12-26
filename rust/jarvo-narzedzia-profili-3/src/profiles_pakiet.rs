//! Pakiet do sklepów: metadane, grafiki i zrzuty, które sprawdza potem `jarvo skrypt sklep_check`.
//!
//! Logika `jarvo skrypt pakiet` bez Pythona. Zależności spoza obszaru
//! (`jarvo skrypt aplikacja`, `mobile_lib.py`, `jarvo skrypt urzadzenie`) idą przez trait `Zaleznosci` i `Urzadzenie`;
//! wiązanie PyO3 woła prawdziwe moduły sąsiadów.

use jarvo_fundament::wspolne::pobierz;
use std::collections::BTreeSet;
use std::fs;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, repr_wartosci, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{Kodowanie, czytaj, czytaj_tekst, nowe_linie};
use jarvo_fundament::sciezka::{tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::sciezki::WINDOWS;
use jarvo_fundament::sen_z_przerwaniem;
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie;

pub(crate) const TODO: &str = "JARVO-TODO";
pub(crate) const CELE: [(&str, &str, i64, i64, &str); 3] = [
    ("ios-6.9", "apple/pl-PL/ios-6.9", 1320, 2868, "iphone"),
    ("ipad-13", "apple/pl-PL/ipad-13", 2064, 2752, "ipad"),
    ("google", "google/pl-PL/images/phoneScreenshots", 1080, 1920, "pixel"),
];
pub(crate) const POMIN_TRASY: [&str; 5] = ["prywatnosc", "usun-konto", "+not-found", "kontakt", "_layout"];
pub(crate) const WZOR_SIEROTKI: &str = r"(?<!\S)([aiouwzAIOUWZ]|[a-zA-Z]{1}\.)\s+";

pub(crate) const SCENARIUSZ: &str = r#"# Kadry do sklepów (jarvo skrypt pakiet zrzuty): 2–8, kolejność jak w karcie. Każdy kadr = jedna korzyść dla klienta,
# z ekranem, który ją pokazuje w użyciu (nie logowanie, nie ekran startowy: Apple 2.3.3). Nagłówek ≤ 40 znaków,
# po polsku, od Studia; podtytuł opcjonalny. Dane na ekranach: realistyczne, bez danych prawdziwych klientów.
motyw: jasny
kadry:
{kadry}"#;

pub(crate) const NOTATKI: &str = r#"This app is published by {firma} ({strona}) for its own customers in Poland. The interface is in Polish.

Main features:
- {TODO}: feature 1 (what the customer does and on which screen)
- {TODO}: feature 2

How to test:
1. Open the app. The home screen shows {TODO}: what is visible without an account.
2. {TODO}: the path to the main feature, screen by screen.
{konto}
Updates: we use EAS Update only for bug fixes. New features ship in new App Store versions.
Contact for the review team: {email}, {telefon}."#;

pub(crate) const KONTO_TAK: &str =
    "3. Sign in with the demo account from the App Review Information fields (no SMS code, no 2FA).
4. Account deletion: More (Więcej) → Delete account (Usuń konto); the account and its data are removed.
";
pub(crate) const KONTO_NIE: &str = "The app has no user accounts; everything is available without signing in.\n";

pub(crate) const STYL: &str = r##"<!doctype html><html lang="pl"><meta charset="utf-8"><style>
html,body{{margin:0;width:{w}px;height:{h}px;overflow:hidden}}
body{{background:linear-gradient(170deg,{tlo} 0%,{tlo2} 100%);font-family:Inter,'Inter Display',system-ui,sans-serif;
  color:{tekst};display:flex;flex-direction:column;align-items:center}}
.nag{{margin-top:{gora}px;width:{szer_tekstu}px;text-align:center}}
h1{{font-size:{f1}px;line-height:1.12;font-weight:800;letter-spacing:-.01em;margin:0;text-wrap:balance}}
p{{font-size:{f2}px;line-height:1.3;font-weight:500;opacity:.88;margin:{odstep}px 0 0;text-wrap:balance}}
.ramka{{position:absolute;left:{rx}px;top:{ry}px;width:{rw}px;height:{rh}px;box-sizing:border-box;background:#0B0B0D;
  border-radius:{rr}px;padding:{bz}px;box-shadow:0 {cien}px {cien2}px rgba(0,0,0,.28)}}
.ekran{{width:100%;height:100%;border-radius:{er}px;overflow:hidden;background:#fff;display:flex;flex-direction:column}}
.pasek{{height:{ph}px;flex:none;display:{pasek};align-items:center;justify-content:space-between;padding:0 {pp}px;
  font:600 {pf}px Inter,system-ui,sans-serif;box-sizing:border-box}}
.ekran img{{width:100%;height:auto;display:block}}
</style>
<script>window.KADR_GOTOWY=false;</script>
<body><div class="nag"><h1>{naglowek}</h1>{podtytul}</div>
<div class="ramka"><div class="ekran"><div class="pasek" id="pasek"><span>9:41</span>
<svg width="{bw}" height="{bh}" viewBox="0 0 68 24" fill="currentColor" aria-hidden="true"><rect x="0" y="14" width="5" height="8" rx="1"/>
<rect x="8" y="10" width="5" height="12" rx="1"/><rect x="16" y="6" width="5" height="16" rx="1"/><rect x="24" y="2" width="5" height="20" rx="1"/>
<rect x="36" y="3" width="28" height="18" rx="4" fill="none" stroke="currentColor" stroke-width="2"/><rect x="39" y="6" width="22" height="12" rx="2"/>
<rect x="65" y="9" width="3" height="6" rx="1"/></svg></div><img id="zrzut" src="{obraz}"></div></div>
<script>
const img=document.getElementById('zrzut'), pasek=document.getElementById('pasek');
function gotowe(){{try{{const c=document.createElement('canvas');c.width=img.naturalWidth;c.height=4;const x=c.getContext('2d');
  x.drawImage(img,0,0);const d=x.getImageData(Math.floor(img.naturalWidth/2),1,1,1).data;
  pasek.style.background=`rgb(${{d[0]}},${{d[1]}},${{d[2]}})`;
  pasek.style.color=(0.299*d[0]+0.587*d[1]+0.114*d[2])>150?'#0B0B0D':'#FFFFFF';}}catch(e){{}}
  window.KADR_GOTOWY=true;}}
img.complete?gotowe():img.addEventListener('load',gotowe);
</script></body></html>"##;

const HTML_PROMO: &str = r##"<!doctype html><html lang="pl"><meta charset="utf-8"><style>
html,body{{margin:0;width:1024px;height:500px;overflow:hidden}}
body{{background:linear-gradient(160deg,{glowny},{tlo2});color:{na};
  font-family:Inter,system-ui,sans-serif;display:flex;align-items:center;gap:56px;padding:0 84px;box-sizing:border-box}}
img{{width:208px;height:208px;border-radius:46px;box-shadow:0 0 0 6px rgba(255,255,255,.28),0 18px 50px rgba(0,0,0,.3);flex:none}}
h1{{font-size:64px;line-height:1.05;margin:0 0 18px;font-weight:800;text-wrap:balance}} p{{font-size:30px;line-height:1.3;margin:0;opacity:.9}}
</style><body><img src="{ikona}"><div><h1>{nazwa}</h1>
<p style="text-wrap:balance">{opis}</p></div></body></html>"##;

const HTML_GALERIA: &str = r##"<!doctype html><html lang="pl"><meta charset="utf-8"><meta name="viewport" content="width=device-width">
<title>Pakiet do sklepów: {nazwa}</title><style>
body{{margin:0;font:16px/1.5 Inter,system-ui,sans-serif;background:#F4F5F7;color:#111318}}
header{{background:{glowny};color:{na};padding:28px 24px}} header h1{{margin:0;font-size:26px}}
main{{padding:8px 24px 40px;max-width:1200px}} h2{{font-size:19px;margin:28px 0 12px}} small{{color:#5B616E;font-weight:500}}
.rzad{{display:flex;gap:14px;overflow-x:auto;padding-bottom:8px}} .rzad img{{height:420px;border-radius:12px;
box-shadow:0 2px 10px rgba(0,0,0,.12)}} .rzad img.graf{{height:180px}} .uwaga{{background:#FFF4E5;border-left:4px solid #F79009;
padding:10px 14px;border-radius:6px}} li{{margin:6px 0}} a{{color:{link}}}
</style><header><h1>{nazwa}: pakiet do sklepów</h1><div>{opis}</div></header>
<main>{tresc}</main></html>"##;

pub(crate) const DOKUMENTACJA: &str = "Pakiet do sklepów: metadane, grafiki i zrzuty, które sprawdza potem `jarvo skrypt sklep_check`.

    jarvo skrypt pakiet szkic <app> [--nadpisz]               # store.config.json (EAS Metadata), karta Google, scenariusz zrzutów
    jarvo skrypt pakiet grafiki <app>                         # Google: ikona 512×512 i grafika promocyjna 1024×500
    jarvo skrypt pakiet zrzuty <app> [--zrodlo web|android|ios] [--scenariusz out/sklep/zrzuty.yaml]

Szkic wypełnia to, co wiadomo z `jarvo.app.json` (nazwa, opis, firma, adresy, konta), a pola na teksty sprzedażowe
(podtytuł, opis, słowa kluczowe, nagłówki kadrów) zostawia ze znacznikiem `JARVO-TODO`, który blokuje listę kontrolną,
dopóki ich nie napisze agent albo Studio. Istniejących plików nie nadpisuje bez `--nadpisz` (dopisuje brakujące pola).

Zrzuty: scenariusz 2–8 kadrów (trasa + nagłówek z korzyścią) → ekrany aplikacji ze źródła → kompozycja HTML
(kolor marki, nagłówek, ekran w ramce) w dokładnych wymiarach, PNG bez alfy:
- `out/sklep/apple/pl-PL/ios-6.9/NN.png` 1320×2868 (iPhone 6,9″), `ipad-13/NN.png` 2064×2752 przy tablecie;
- `out/sklep/google/pl-PL/images/phoneScreenshots/NN.png` 1080×1920.
Źródła ekranów: `web` (eksport z `jarvo skrypt aplikacja podglad`, przybliżenie do szkicu karty), `android` (telefon testowy
floty przez adb, tryb demo paska stanu, wymaga zainstalowanego builda), `ios` (artefakt `jarvo skrypt ios_ci`: symulator
z paskiem stanu 9:41). Do wysłania: android / ios. Opis kadrów i źródła: `out/sklep/zrzuty.json`.
Galeria do obejrzenia w podglądzie HQ: `out/sklep/index.html` (`jarvo skrypt jarvo_link <app>/out/sklep`; odświeża ją też
`jarvo skrypt sklep_check`).
Kod: 0 = OK, 1 = błąd, 2 = złe wejście.
";

static NIEPRZEWIDZIANE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[^\w-]+").unwrap());
static PREFIKS_WEB: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"src="(/[^"/]+)/_expo/"#).unwrap());

fn blad_pakiet(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Pakiet, tekst)
}

/// `x.get(klucz, domyslna)` dla słownika z JSON.
fn pobierz_domyslna<'a>(v: &'a Value, klucz: &str, domyslna: &'a Value) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).unwrap_or(domyslna)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

/// `x[klucz]` dla słownika z JSON; brak klucza to `KeyError`.
fn indeks<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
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
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn napis_scisly(v: &Value) -> Result<String, Blad> {
    match v {
        Value::String(s) => Ok(s.clone()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, got {}", typ_pythona(inne)),
        )),
    }
}

fn opcjonalny_napis(v: Option<&Value>) -> Result<Option<String>, Blad> {
    match v {
        None | Some(Value::Null) => Ok(None),
        Some(x) => Ok(Some(napis_scisly(x)?)),
    }
}

fn prawda(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn jako_liczba(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "liczba poza zakresem")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "'>=' not supported between instances of '{}' and 'int'",
                typ_pythona(inne)
            ),
        )),
    }
}

fn formatuj(szablon: &str, pola: &[(&str, String)]) -> Result<String, Blad> {
    let mut wynik = String::with_capacity(szablon.len());
    let mut znaki = szablon.chars().peekable();
    while let Some(z) = znaki.next() {
        match z {
            '{' => {
                if znaki.peek() == Some(&'{') {
                    znaki.next();
                    wynik.push('{');
                } else {
                    let mut klucz = String::new();
                    let mut zamkniete = false;
                    for c in znaki.by_ref() {
                        if c == '}' {
                            zamkniete = true;
                            break;
                        }
                        klucz.push(c);
                    }
                    if !zamkniete {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlaWartosc,
                            "Single '{' encountered in format string",
                        ));
                    }
                    let wartosc = pola
                        .iter()
                        .find(|(k, _)| *k == klucz)
                        .map(|(_, v)| v.clone())
                        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz))?;
                    wynik.push_str(&wartosc);
                }
            }
            '}' => {
                if znaki.peek() == Some(&'}') {
                    znaki.next();
                    wynik.push('}');
                } else {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "Single '}' encountered in format string",
                    ));
                }
            }
            c => wynik.push(c),
        }
    }
    Ok(wynik)
}

fn html_escape(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            '&' => wynik.push_str("&amp;"),
            '<' => wynik.push_str("&lt;"),
            '>' => wynik.push_str("&gt;"),
            '"' => wynik.push_str("&quot;"),
            '\'' => wynik.push_str("&#x27;"),
            z => wynik.push(z),
        }
    }
    wynik
}

fn ciemniej(hex: &str, o: f64) -> Result<String, Blad> {
    let b = hex.as_bytes();
    if b.len() < 7 || b[0] != b'#' {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 16: {}", system::repr_napisu(hex)),
        ));
    }
    let mut wynik = String::from("#");
    for i in [1usize, 3, 5] {
        let tekst = std::str::from_utf8(&b[i..i + 2]).unwrap_or("");
        let c = u8::from_str_radix(tekst, 16).map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 16: {}", system::repr_napisu(tekst)),
            )
        })?;
        let v = ((c as f64) * (1.0 - o)) as i64;
        let v = v.max(0);
        wynik.push_str(&format!("{v:02X}"));
    }
    Ok(wynik)
}

fn as_uri(p: &Path) -> Result<String, Blad> {
    let p = system::pathlib(p.as_os_str());
    if !system::isabs(p.as_os_str()) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "relative path can't be expressed as a file URI",
        ));
    }
    let mut tekst = p.to_string_lossy().into_owned();
    if WINDOWS {
        tekst = tekst.replace('\\', "/");
    }
    let mut wynik = String::from(if WINDOWS { "file:///" } else { "file://" });
    for (i, &b) in tekst.as_bytes().iter().enumerate() {
        let bezpieczny = b.is_ascii_alphanumeric()
            || matches!(b, b'_' | b'.' | b'-' | b'~' | b'/')
            || (WINDOWS && i == 1 && b == b':');
        if bezpieczny {
            wynik.push(char::from(b));
        } else {
            wynik.push_str(&format!("%{b:02X}"));
        }
    }
    Ok(wynik)
}

fn stem(nazwa: &str) -> String {
    if let Some(i) = nazwa.rfind('.') {
        let przed = &nazwa[..i];
        if !przed.trim_start_matches('.').is_empty() {
            return przed.to_owned();
        }
    }
    nazwa.to_owned()
}

fn bez_sufiksu(nazwa: &str) -> String {
    let po_kropkach = nazwa.trim_start_matches('.');
    if let Some(i) = po_kropkach.rfind('.') {
        let sufiks = &po_kropkach[i..];
        if sufiks.len() < nazwa.len() {
            return nazwa[..nazwa.len() - sufiks.len()].to_owned();
        }
    }
    nazwa.to_owned()
}

fn wzgledna_posix(p: &Path, przodek: &Path) -> Result<String, Blad> {
    let rel = wzgledna(p, przodek)?;
    let tekst = rel.to_string_lossy();
    Ok(if WINDOWS {
        tekst.replace('\\', "/")
    } else {
        tekst.into_owned()
    })
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

pub(crate) fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| {
        let pelny = e.to_string();
        let komunikat = pelny
            .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
            .unwrap_or(&pelny);
        Blad::Json {
            komunikat: komunikat.to_owned(),
            pozycja: pozycja_bledu(tekst, e.line(), e.column()),
            dokument: tekst.to_owned(),
        }
    })
}

fn wczytaj_json_plik(p: &Path) -> Result<Value, Blad> {
    let tekst = czytaj_tekst(p, Kodowanie::Utf8, 10)?;
    parsuj_json(&tekst)
}

fn czytaj_tekst_replace(p: &Path) -> Result<String, Blad> {
    let dane = czytaj(p, 10)?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(nowe_linie(&tekst).into_owned())
}

fn json_dumps(v: &Value, indent: Option<usize>) -> String {
    dumps(v, false, false, indent)
}

/// `Path.write_text`: zapis bez tworzenia brakującego katalogu, z nowymi liniami jak w Pythonie.
fn zapisz_tekst_bez_katalogow(cel: &Path, tekst: &str) -> Result<(), Blad> {
    let cel = system::pathlib(cel.as_os_str());
    let wynik = if WINDOWS {
        fs::write(&cel, tekst.replace('\n', "\r\n").as_bytes())
    } else {
        fs::write(&cel, tekst.as_bytes())
    };
    wynik.map_err(|e| Blad::systemu(e, &cel))
}

fn obiekt(pary: impl IntoIterator<Item = (&'static str, Value)>) -> Value {
    let mut mapa = Map::new();
    for (k, v) in pary {
        mapa.insert(k.to_owned(), v);
    }
    Value::Object(mapa)
}

fn bez_sierotek_impl(t: &str) -> String {
    let znaki: Vec<char> = t.chars().collect();
    let mut wynik = String::with_capacity(t.len());
    let mut i = 0;
    while i < znaki.len() {
        let poprzedni_ok = i == 0 || system::py_isspace(znaki[i - 1]);
        if poprzedni_ok {
            let c = znaki[i];
            if matches!(c, 'a' | 'i' | 'o' | 'u' | 'w' | 'z' | 'A' | 'I' | 'O' | 'U' | 'W' | 'Z') {
                let mut j = i + 1;
                while j < znaki.len() && system::py_isspace(znaki[j]) {
                    j += 1;
                }
                if j > i + 1 {
                    wynik.push(c);
                    wynik.push('\u{00a0}');
                    i = j;
                    continue;
                }
            }
            if c.is_ascii_alphabetic() && znaki.get(i + 1) == Some(&'.') {
                let mut j = i + 2;
                while j < znaki.len() && system::py_isspace(znaki[j]) {
                    j += 1;
                }
                if j > i + 2 {
                    wynik.push(c);
                    wynik.push('.');
                    wynik.push('\u{00a0}');
                    i = j;
                    continue;
                }
            }
        }
        wynik.push(znaki[i]);
        i += 1;
    }
    wynik
}

/// Polska typografia: jednoliterowe spójniki i przyimki (w, z, i, a, o, u) nie zostają na końcu linii.
pub(crate) fn bez_sierotek(t: &str) -> String {
    bez_sierotek_impl(t)
}

fn nazwa_trasy(trasa: &str) -> String {
    if trasa == "/" {
        "start".to_owned()
    } else {
        NIEPRZEWIDZIANE
            .replace_all(trasa.trim_start_matches('/'), "_")
            .into_owned()
    }
}

fn cel_info(nazwa: &str) -> Result<(&'static str, i64, i64, &'static str), Blad> {
    CELE.iter()
        .find(|c| c.0 == nazwa)
        .map(|c| (c.1, c.2, c.3, c.4))
        .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, nazwa))
}

fn wczytaj_app(kat: &Path) -> Result<Value, Blad> {
    let p = zlacz(kat, "jarvo.app.json");
    if !p.exists() {
        return Err(blad_pakiet(format!(
            "{}: brak jarvo.app.json (to nie aplikacja z szablonu JARVO)",
            tekst_sciezki(kat)
        )));
    }
    wczytaj_json_plik(&p)
}

fn uzupelnij(stare: &Value, nowe: &Value) -> Value {
    match (stare, nowe) {
        (Value::Object(s), Value::Object(n)) => {
            let mut out = s.clone();
            for (k, v) in n {
                if let Some(old) = s.get(k) {
                    out.insert(k.clone(), uzupelnij(old, v));
                } else {
                    out.insert(k.clone(), v.clone());
                }
            }
            Value::Object(out)
        }
        _ => stare.clone(),
    }
}

fn ma_tsx(p: &Path) -> bool {
    let nazwa = system::nazwa(p).to_string_lossy();
    if WINDOWS {
        nazwa.to_lowercase().ends_with(".tsx")
    } else {
        nazwa.ends_with(".tsx")
    }
}

fn zbierz_tsx(katalog: &Path, wynik: &mut Vec<PathBuf>) -> Result<(), Blad> {
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let sciezka = system::pathlib(wpis.path().as_os_str());
        let meta = fs::metadata(&sciezka).map_err(|e| Blad::systemu(e, &sciezka))?;
        if meta.is_dir() {
            zbierz_tsx(&sciezka, wynik)?;
        } else if meta.is_file() && ma_tsx(&sciezka) {
            wynik.push(sciezka);
        }
    }
    Ok(())
}

pub(crate) fn trasy_aplikacji(kat: &Path) -> Result<Vec<String>, Blad> {
    let kat = system::pathlib(kat.as_os_str());
    let app_dir = zlacz_wiele(&kat, &["src", "app"]);
    let mut pliki = Vec::new();
    if app_dir.exists() {
        zbierz_tsx(&app_dir, &mut pliki)?;
    }
    pliki.sort_by_key(|a| system::normcase(a.as_os_str()));
    let mut out: Vec<String> = Vec::new();
    for p in pliki {
        let rel = wzgledna(&p, &app_dir)?;
        let mut czesci: Vec<String> = Vec::new();
        for c in rel.components() {
            if let Component::Normal(os) = c {
                czesci.push(os.to_string_lossy().into_owned());
            }
        }
        if let Some(last) = czesci.last_mut() {
            *last = bez_sufiksu(last);
        }
        czesci.retain(|c| !(c.starts_with('(') && c.ends_with(')')));
        if czesci.is_empty() {
            continue;
        }
        let ostatni = czesci.last().map(String::as_str).unwrap_or("");
        if POMIN_TRASY.contains(&ostatni) || czesci.iter().any(|c| c.starts_with('_') || c.starts_with('[')) {
            continue;
        }
        if ostatni == "index" {
            czesci.pop();
        }
        let trasa = format!("/{}", czesci.join("/"));
        if !out.contains(&trasa) {
            out.push(trasa);
        }
    }
    out.sort_by(|a, b| {
        let ka = (a.as_str() != "/", a.as_str());
        let kb = (b.as_str() != "/", b.as_str());
        ka.cmp(&kb)
    });
    Ok(out)
}

fn pole_tekst_or_puste(v: &Value, klucz: &str) -> Result<String, Blad> {
    match pobierz(v, klucz)? {
        Some(x) if prawdziwa(x) => Ok(tekst_pythona(x)),
        _ => Ok(String::new()),
    }
}

fn wartosc_pola(v: &Value, klucz: &str) -> Result<Value, Blad> {
    Ok(pobierz(v, klucz)?.cloned().unwrap_or(Value::Null))
}

fn kolor_marki(app: &Value) -> Result<String, Blad> {
    let puste = Value::Object(Map::new());
    let kolory = pobierz_domyslna(app, "kolory", &puste)?;
    let domyslny = Value::String("#2F5BEA".to_owned());
    let glowny = pobierz_domyslna(kolory, "glowny", &domyslny)?;
    napis_scisly(glowny)
}

fn int_py(x: f64) -> i64 {
    x.trunc() as i64
}

fn html_promo_impl(app: &Value, ikona: &Path, kolory: &Value) -> Result<String, Blad> {
    let glowny = napis_scisly(indeks(kolory, "glowny")?)?;
    let na = napis_scisly(indeks(kolory, "naGlownym")?)?;
    let tlo2 = ciemniej(&glowny, 0.22)?;
    let domyslna = Value::String(String::new());
    let nazwa_v = pobierz_domyslna(app, "nazwa", &domyslna)?;
    let nazwa = html_escape(&tekst_pythona(nazwa_v));
    let opis_tekst = pole_tekst_or_puste(app, "opis")?;
    let opis: String = opis_tekst.chars().take(110).collect();
    let opis = html_escape(&bez_sierotek_impl(&opis));
    let ikona_uri = as_uri(ikona)?;
    formatuj(
        HTML_PROMO,
        &[
            ("glowny", glowny),
            ("tlo2", tlo2),
            ("na", na),
            ("ikona", ikona_uri),
            ("nazwa", nazwa),
            ("opis", opis),
        ],
    )
}

pub(crate) fn html_promo(app: &Value, ikona: &Path, kolory: &Value) -> Result<String, Blad> {
    html_promo_impl(app, ikona, kolory)
}

/// Zależności spoza obszaru i wejście/wyjście CLI.
pub trait Zaleznosci<E> {
    fn katalog_skryptu(&mut self) -> Result<PathBuf, E>;
    fn ml_rok(&mut self) -> Result<i64, E>;
    fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, E>;
    fn ml_obraz(&mut self, sciezka: &Path) -> Result<(i64, i64), E>;
    fn aplikacja_paleta(&mut self, kolor: &str) -> Result<Value, E>;
    fn aplikacja_wczytaj_yaml(&mut self, sciezka: &Path) -> Result<Value, E>;
    fn serwer_spa(&mut self, dist: &Path, prefiks: &str) -> Result<(Box<dyn SerwerSpa<E>>, u16), E>;
    fn urzadzenie(&mut self) -> Result<Box<dyn Urzadzenie<E>>, E>;
    fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), E>;
}

pub trait SerwerSpa<E> {
    fn shutdown(&mut self) -> Result<(), E>;
}

#[derive(Debug)]
pub enum BladPolaczenia<E> {
    BrakUrzadzenia(String),
    Inny(E),
}

#[derive(Debug)]
pub enum BladAdb<E> {
    Runtime(String),
    Inny(E),
}

pub trait Urzadzenie<E> {
    fn nowy_adb(&mut self) -> Result<(), E>;
    fn polacz(&mut self) -> Result<(), BladPolaczenia<E>>;
    fn sh(&mut self, polecenie: &str) -> Result<String, BladAdb<E>>;
    fn zmiany(&mut self, test: &str) -> Result<(), E>;
    fn zmien(&mut self, ustawienie: &str, wartosc: &str, polecenia: &[String], sprawdz: bool)
    -> Result<(), BladAdb<E>>;
    fn przywroc(&mut self) -> Result<Vec<String>, E>;
    fn urzadzenie_testowe(&mut self) -> Result<bool, BladAdb<E>>;
    fn odczytaj(&mut self, ustawienie: &str, jednorazowe: bool) -> Result<(Option<String>, bool), BladAdb<E>>;
    fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, BladAdb<E>>;
    fn czekaj_s(&mut self) -> Result<f64, E>;
}

/// Błąd wywołania: `Pakiet` jest łapany jak `except Blad`, `Indeks` i `LimitCzasu` odpowiadają `IndexError`
/// i `subprocess.TimeoutExpired`, `Inny` idzie dalej jak zwykły wyjątek.
#[derive(Debug)]
pub enum BladZ<E> {
    Pakiet(Blad),
    Indeks(String),
    LimitCzasu { argv: Vec<String>, limit_s: u64 },
    Inny(E),
}

impl<E: From<Blad>> From<Blad> for BladZ<E> {
    fn from(blad: Blad) -> Self {
        match &blad {
            Blad::Komunikat {
                rodzaj: Rodzaj::Pakiet, ..
            } => BladZ::Pakiet(blad),
            _ => BladZ::Inny(E::from(blad)),
        }
    }
}

fn sen_z_przerwaniem_e<E: From<Blad>>(
    sekundy: f64,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<(), BladZ<E>> {
    let mut zapamietany: Option<E> = None;
    let wynik = sen_z_przerwaniem(sekundy, &mut || match przerwanie() {
        Ok(()) => Ok(()),
        Err(e) => {
            zapamietany = Some(e);
            Err(io::ErrorKind::Interrupted.into())
        }
    });
    if let Some(e) = zapamietany {
        return Err(BladZ::Inny(e));
    }
    wynik.map_err(BladZ::from)
}

fn usun_drzewo_z_przerwaniem<E: From<Blad>>(p: &Path, przerwanie: &mut dyn FnMut() -> Result<(), E>) -> Result<(), E> {
    let mut zapamietany: Option<E> = None;
    let wynik = jarvo_logika_instalacji::pobieracz::usun_drzewo(p, &mut || match przerwanie() {
        Ok(()) => Ok(()),
        Err(e) => {
            zapamietany = Some(e);
            Err(io::ErrorKind::Interrupted.into())
        }
    });
    if let Some(e) = zapamietany {
        return Err(e);
    }
    wynik.map_err(E::from)
}

struct WynikProcesu {
    kod: i32,
    stdout: String,
    stderr: String,
}

fn uruchom_proces<E: From<Blad>>(
    argv: &[String],
    limit_s: u64,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<WynikProcesu, BladZ<E>> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]).stdin(Stdio::null());
    let mut sen = |sekundy: f64| -> Result<(), E> {
        if sekundy.is_finite() && sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    };
    let wynik = proces::wynik(
        &mut cmd,
        Duration::from_secs(limit_s),
        false,
        None,
        przerwanie,
        &mut sen,
    );
    let output = match wynik {
        Err(e) => return Err(BladZ::Inny(e)),
        Ok(Err(e)) => {
            return Err(BladZ::Inny(E::from(Blad::systemu(e, Path::new(&argv[0])))));
        }
        Ok(Ok(None)) => {
            return Err(BladZ::LimitCzasu {
                argv: argv.to_vec(),
                limit_s,
            });
        }
        Ok(Ok(Some(output))) => output,
    };
    Ok(WynikProcesu {
        kod: proces::kod(output.status),
        stdout: proces::tekst(&output.stdout),
        stderr: proces::tekst(&output.stderr),
    })
}

fn ostatnie_1200(stdout: &str, stderr: &str) -> String {
    let polaczone = format!("{stdout}{stderr}");
    let przyciete = system::py_strip(&polaczone);
    let znaki: Vec<char> = przyciete.chars().collect();
    let start = znaki.len().saturating_sub(1200);
    znaki[start..].iter().collect()
}

fn wynik_kadry_cjs<E: From<Blad>>(stdout: &str) -> Result<Vec<Value>, BladZ<E>> {
    let stdout = system::py_strip(stdout);
    let linie_stdout = linie(stdout);
    let Some(ostatnia) = linie_stdout.last().copied() else {
        return Err(BladZ::Indeks("list index out of range".to_owned()));
    };
    let wartosc = parsuj_json(ostatnia)?;
    let lista = match &wartosc {
        Value::Array(a) => a,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    };
    let mut zle = Vec::new();
    for w in lista {
        let ok = indeks(w, "ok")?;
        if !prawdziwa(ok) {
            zle.push(w.clone());
        }
    }
    if !zle.is_empty() {
        return Err(blad_pakiet(format!(
            "kadry.cjs: złe wymiary albo alfa: {}",
            repr_wartosci(&Value::Array(zle))
        ))
        .into());
    }
    Ok(lista.clone())
}

fn kadry_cjs<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    zadania: &Value,
    katalog: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Vec<Value>, BladZ<E>> {
    let plik = zlacz(katalog, "zadania.json");
    let tekst = json_dumps(zadania, None);
    zapisz_tekst_bez_katalogow(&plik, &tekst)?;
    let tu = z.katalog_skryptu().map_err(BladZ::Inny)?;
    let skrypt = zlacz(&tu, "kadry.cjs");
    let argv = vec!["node".to_owned(), tekst_sciezki(&skrypt), tekst_sciezki(&plik)];
    let wynik = uruchom_proces(&argv, 900, przerwanie)?;
    if wynik.kod != 0 && wynik.kod != 1 {
        return Err(blad_pakiet(format!("kadry.cjs: {}", ostatnie_1200(&wynik.stdout, &wynik.stderr))).into());
    }
    wynik_kadry_cjs(&wynik.stdout)
}

fn paleta<E: From<Blad>>(z: &mut dyn Zaleznosci<E>, app: &Value) -> Result<Value, BladZ<E>> {
    let kolor = kolor_marki(app)?;
    z.aplikacja_paleta(&kolor).map_err(BladZ::Inny)
}

pub(crate) fn szkic<E: From<Blad>>(z: &mut dyn Zaleznosci<E>, kat: &Path, nadpisz: bool) -> Result<Value, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let app = wczytaj_app(&kat)?;
    let puste = Value::Object(Map::new());
    let firma_v = pobierz(&app, "firma")?;
    let firma = match firma_v {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => puste.clone(),
    };
    let funkcje_v = pobierz(&app, "funkcje")?;
    let funkcje = match funkcje_v {
        Some(v) if prawdziwa(v) => v.clone(),
        _ => puste.clone(),
    };
    let domyslny_false = Value::Bool(false);
    let konta = prawdziwa(pobierz_domyslna(&funkcje, "konta", &domyslny_false)?);
    let nazwa_v = pobierz(&app, "nazwa")?;
    let nazwa = match nazwa_v {
        Some(v) if prawdziwa(v) => napis_scisly(v)?,
        _ => String::new(),
    };
    let opis_v = pobierz(&app, "opis")?;
    let opis = match opis_v {
        Some(v) if prawdziwa(v) => napis_scisly(v)?,
        _ => String::new(),
    };
    let rok = z.ml_rok().map_err(BladZ::Inny)?;
    let pusty = Value::String(String::new());
    let firma_nazwa = pobierz_domyslna(&firma, "nazwa", &pusty)?.clone();
    let firma_strona = pobierz_domyslna(&firma, "strona", &pusty)?.clone();
    let firma_email = pobierz_domyslna(&firma, "email", &pusty)?.clone();
    let firma_telefon = pobierz_domyslna(&firma, "telefon", &pusty)?.clone();
    let firma_prywatnosc = pobierz_domyslna(&firma, "prywatnosc_url", &pusty)?.clone();
    let copyright = format!("{rok} {}", tekst_pythona(&firma_nazwa));
    let copyright = system::py_strip(&copyright).to_owned();
    let tytul: String = nazwa.chars().take(30).collect();
    let krotki = if opis.chars().count() > 80 {
        format!("{TODO}: korzyść w ≤ 80 znakach")
    } else {
        opis.clone()
    };
    let konto = if konta { KONTO_TAK } else { KONTO_NIE };
    let notatki = formatuj(
        NOTATKI,
        &[
            ("firma", tekst_pythona(&firma_nazwa)),
            ("strona", tekst_pythona(&firma_strona)),
            ("TODO", TODO.to_owned()),
            ("konto", konto.to_owned()),
            ("email", tekst_pythona(&firma_email)),
            ("telefon", tekst_pythona(&firma_telefon)),
        ],
    )?;
    let mut review = Map::new();
    review.insert("firstName".into(), Value::String(String::new()));
    review.insert("lastName".into(), Value::String(String::new()));
    review.insert("email".into(), firma_email.clone());
    review.insert("phone".into(), firma_telefon.clone());
    review.insert("demoRequired".into(), Value::Bool(konta));
    if konta {
        review.insert("demoUsername".into(), Value::String(String::new()));
    }
    review.insert("notes".into(), Value::String(notatki));
    let mut info_pl = Map::new();
    info_pl.insert("title".into(), Value::String(tytul.clone()));
    info_pl.insert(
        "subtitle".into(),
        Value::String(format!("{TODO}: korzyść w ≤ 30 znakach")),
    );
    info_pl.insert(
        "description".into(),
        Value::String(format!(
            "{opis}\n\n{TODO}: 3–5 akapitów o tym, co klient załatwi w aplikacji (bez cen, rabatów i superlatyw)."
        )),
    );
    info_pl.insert("keywords".into(), Value::Array(vec![Value::String(TODO.to_owned())]));
    info_pl.insert("promoText".into(), Value::String(String::new()));
    info_pl.insert(
        "releaseNotes".into(),
        Value::String(format!("Pierwsza wersja aplikacji {nazwa}.")),
    );
    info_pl.insert("marketingUrl".into(), firma_strona.clone());
    info_pl.insert("supportUrl".into(), firma_strona);
    info_pl.insert("privacyPolicyUrl".into(), firma_prywatnosc);
    let mut info = Map::new();
    info.insert("pl-PL".into(), Value::Object(info_pl));
    let mut apple = Map::new();
    apple.insert("copyright".into(), Value::String(copyright));
    apple.insert("info".into(), Value::Object(info));
    apple.insert("review".into(), Value::Object(review));
    let store = obiekt([
        ("configVersion", Value::Number(0i64.into())),
        ("apple", Value::Object(apple)),
    ]);

    let p = zlacz(&kat, "store.config.json");
    let stary = if p.exists() && !nadpisz {
        Some(wczytaj_json_plik(&p)?)
    } else {
        None
    };
    let wynik = match stary {
        Some(s) if prawdziwa(&s) => uzupelnij(&s, &store),
        _ => store,
    };
    zapisz_tekst_bez_katalogow(&p, &format!("{}\n", json_dumps(&wynik, Some(2))))?;
    let mut pliki = vec![p];
    let g = zlacz_wiele(&kat, &["out", "sklep", "google", "pl-PL"]);
    for (nazwa_pliku, tresc) in [
        ("title.txt", tytul),
        ("short_description.txt", krotki),
        (
            "full_description.txt",
            format!("{opis}\n\n{TODO}: pełny opis do 4000 znaków (bez cen, rabatów i superlatyw)."),
        ),
    ] {
        let cel = zlacz(&g, nazwa_pliku);
        if nadpisz || !cel.exists() {
            let zapis = z.ml_zapisz(&cel, &format!("{tresc}\n")).map_err(BladZ::Inny)?;
            pliki.push(zapis);
        }
    }
    let sc = zlacz_wiele(&kat, &["out", "sklep", "zrzuty.yaml"]);
    if nadpisz || !sc.exists() {
        let trasy = trasy_aplikacji(&kat)?;
        let kadry = trasy
            .iter()
            .take(8)
            .map(|t| format!("  - trasa: {t}\n    naglowek: \"{TODO}: korzyść ekranu {t}\""))
            .collect::<Vec<_>>()
            .join("\n");
        let tresc = format!("{}\n", formatuj(SCENARIUSZ, &[("kadry", kadry)])?);
        let zapis = z.ml_zapisz(&sc, &tresc).map_err(BladZ::Inny)?;
        pliki.push(zapis);
    }
    let mut todo: usize = 0;
    let mut pliki_wzgledne = Vec::with_capacity(pliki.len());
    for f in &pliki {
        let tresc = czytaj_tekst(f, Kodowanie::Utf8, 10)?;
        todo += tresc.matches(TODO).count();
        pliki_wzgledne.push(Value::String(wzgledna_posix(f, &kat)?));
    }
    Ok(obiekt([
        ("pliki", Value::Array(pliki_wzgledne)),
        ("do_uzupelnienia", Value::Number((todo as u64).into())),
        (
            "dalej",
            Value::String(
                "teksty sprzedażowe (Studio: opisy, słowa kluczowe, nagłówki kadrów), konto demo, potem `jarvo skrypt pakiet zrzuty`"
                    .to_owned(),
            ),
        ),
    ]))
}

pub(crate) fn html_kadru<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    cel: &str,
    obraz: &Path,
    naglowek: &str,
    podtytul: &str,
    kolory: &Value,
    pasek: bool,
) -> Result<String, BladZ<E>> {
    let (_, w, h, _) = cel_info(cel)?;
    let (szer, wys) = z.ml_obraz(obraz).map_err(BladZ::Inny)?;
    let proporcja = if szer != 0 { wys as f64 / szer as f64 } else { 2.17 };
    let skala = w as f64 / 1320.0;
    let mut gora = int_py(150.0 * skala);
    let mut f1 = int_py(92.0 * skala);
    let mut f2 = int_py(48.0 * skala);
    if cel == "ipad-13" {
        gora = 150;
        f1 = 104;
        f2 = 54;
    }
    if cel == "google" {
        gora = 110;
        f1 = 66;
        f2 = 36;
    }
    let mut naglowek_h = gora + int_py(f1 as f64 * 1.12 * 2.0);
    if !podtytul.is_empty() {
        naglowek_h += int_py(f2 as f64 * 1.3) + int_py(20.0 * skala);
    }
    naglowek_h += int_py(70.0 * skala);
    let rh_max = h - naglowek_h - int_py(70.0 * skala);
    let pasek_wzgl = if pasek { 0.105 } else { 0.0 };
    let mut rw = int_py(w as f64 * if cel == "ipad-13" { 0.74 } else { 0.76 });
    let mut bz = int_py(rw as f64 * 0.026).max(10);
    let mut rw_ekran = rw - 2 * bz;
    let mut rh = int_py(rw_ekran as f64 * (proporcja + pasek_wzgl)) + 2 * bz;
    let mut iteracja = 0;
    while rh > rh_max && iteracja < 39 {
        rw = int_py(rw as f64 * 0.97);
        bz = int_py(rw as f64 * 0.026).max(10);
        rw_ekran = rw - 2 * bz;
        rh = int_py(rw_ekran as f64 * (proporcja + pasek_wzgl)) + 2 * bz;
        iteracja += 1;
    }
    if rh > rh_max {
        rw = int_py(rw as f64 * 0.97);
    }
    let rx = (w - rw).div_euclid(2);
    let ry = naglowek_h + (rh_max - rh).div_euclid(2).max(0);
    let ph = int_py(rw_ekran as f64 * pasek_wzgl);
    let glowny = napis_scisly(indeks(kolory, "glowny")?)?;
    let tekst = napis_scisly(indeks(kolory, "naGlownym")?)?;
    let tlo2 = ciemniej(&glowny, 0.22)?;
    let obraz_uri = as_uri(obraz)?;
    let naglowek_html = html_escape(&bez_sierotek_impl(naglowek));
    let podtytul_html = if podtytul.is_empty() {
        String::new()
    } else {
        format!("<p>{}</p>", html_escape(&bez_sierotek_impl(podtytul)))
    };
    let wynik = formatuj(
        STYL,
        &[
            ("w", w.to_string()),
            ("h", h.to_string()),
            ("tlo", glowny),
            ("tlo2", tlo2),
            ("tekst", tekst),
            ("gora", gora.to_string()),
            ("szer_tekstu", int_py(w as f64 * 0.86).to_string()),
            ("f1", f1.to_string()),
            ("f2", f2.to_string()),
            ("odstep", int_py(20.0 * skala).to_string()),
            ("rx", rx.to_string()),
            ("ry", ry.to_string()),
            ("rw", rw.to_string()),
            ("rh", rh.to_string()),
            (
                "rr",
                int_py(rw as f64 * if cel == "ipad-13" { 0.05 } else { 0.12 }).to_string(),
            ),
            ("bz", bz.to_string()),
            (
                "er",
                int_py(rw as f64 * if cel == "ipad-13" { 0.04 } else { 0.10 }).to_string(),
            ),
            ("cien", int_py(30.0 * skala).to_string()),
            ("cien2", int_py(80.0 * skala).to_string()),
            ("ph", ph.to_string()),
            ("pasek", if pasek { "flex".to_owned() } else { "none".to_owned() }),
            ("pp", int_py(rw_ekran as f64 * 0.07).to_string()),
            ("pf", int_py(rw_ekran as f64 * 0.042).to_string()),
            ("bw", int_py(rw_ekran as f64 * 0.17).to_string()),
            ("bh", int_py(rw_ekran as f64 * 0.06).to_string()),
            ("obraz", obraz_uri),
            ("naglowek", naglowek_html),
            ("podtytul", podtytul_html),
        ],
    )?;
    Ok(wynik)
}

pub(crate) fn grafiki<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    kat: &Path,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Value, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let app = wczytaj_app(&kat)?;
    let ikona = zlacz_wiele(&kat, &["assets", "icon.png"]);
    if !ikona.exists() {
        return Err(blad_pakiet("brak assets/icon.png: najpierw `jarvo skrypt aplikacja ustaw`").into());
    }
    let obr = zlacz_wiele(&kat, &["out", "sklep", "google", "pl-PL", "images"]);
    let robocze = zlacz_wiele(&kat, &["out", "sklep", ".robocze"]);
    fs::create_dir_all(&robocze).map_err(|e| Blad::systemu(e, &robocze))?;
    let kolory = paleta(z, &app)?;
    let promo = html_promo_impl(&app, &ikona, &kolory)?;
    let promo_html = zlacz(&robocze, "promo.html");
    zapisz_tekst_bez_katalogow(&promo_html, &promo)?;
    let zadania = Value::Array(vec![
        obiekt([
            ("ikona", Value::String(tekst_sciezki(&ikona))),
            ("out", Value::String(tekst_sciezki(&zlacz(&obr, "icon.png")))),
            ("rozmiar", Value::Number(512i64.into())),
        ]),
        obiekt([
            ("html", Value::String(tekst_sciezki(&promo_html))),
            ("out", Value::String(tekst_sciezki(&zlacz(&obr, "featureGraphic.png")))),
            ("w", Value::Number(1024i64.into())),
            ("h", Value::Number(500i64.into())),
        ]),
    ]);
    let wyniki = kadry_cjs(z, &zadania, &robocze, przerwanie)?;
    let mut pliki = Vec::with_capacity(wyniki.len());
    for w in &wyniki {
        let out = indeks(w, "out")?;
        let sciezka = system::pathlib(Path::new(&napis_scisly(out)?).as_os_str());
        pliki.push(Value::String(wzgledna_posix(&sciezka, &kat)?));
    }
    Ok(obiekt([("pliki", Value::Array(pliki))]))
}

pub(crate) fn ekrany_web<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    kat: &Path,
    trasy: &[String],
    urzadzenia: &[String],
    motyw: &str,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Vec<(String, PathBuf)>, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let dist = zlacz_wiele(&kat, &["dist-web"]);
    let index = zlacz(&dist, "index.html");
    if !index.exists() {
        return Err(
            blad_pakiet("brak dist-web: najpierw `jarvo skrypt aplikacja podglad <app>` (eksport webowy)").into(),
        );
    }
    let tekst = czytaj_tekst_replace(&index)?;
    let prefiks = PREFIKS_WEB
        .captures(&tekst)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned())
        .unwrap_or_default();
    let surowe = zlacz_wiele(&kat, &["out", "sklep", ".robocze", "surowe"]);
    let (mut serwer, port) = z.serwer_spa(&dist, &prefiks).map_err(BladZ::Inny)?;
    let tu = z.katalog_skryptu().map_err(BladZ::Inny)?;
    let skrypt = zlacz(&tu, "zrzuty.cjs");
    let argv = vec![
        "node".to_owned(),
        tekst_sciezki(&skrypt),
        format!("http://127.0.0.1:{port}{prefiks}"),
        tekst_sciezki(&surowe),
        "--trasy".to_owned(),
        trasy.join(","),
        "--urzadzenia".to_owned(),
        urzadzenia.join(","),
        "--motywy".to_owned(),
        motyw.to_owned(),
    ];
    let wynik = uruchom_proces(&argv, 900, przerwanie);
    let shutdown = serwer.shutdown().map_err(BladZ::Inny);
    shutdown?;
    let wynik = wynik?;
    if wynik.kod != 0 && wynik.kod != 1 {
        return Err(blad_pakiet(format!("zrzuty.cjs: {}", ostatnie_1200(&wynik.stdout, &wynik.stderr))).into());
    }
    let raport = wczytaj_json_plik(&zlacz(&surowe, "zrzuty.json"))?;
    let wyniki = indeks(&raport, "wyniki")?;
    let lista = match wyniki {
        Value::Array(a) => a,
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )
            .into());
        }
    };
    let mut puste: Vec<String> = Vec::new();
    for w in lista {
        let trasa = napis_scisly(indeks(w, "trasa")?)?;
        let pusty = prawda(pobierz(w, "pusty")?);
        let status = match pobierz(w, "status")? {
            Some(v) if prawdziwa(v) => jako_liczba(v)?,
            _ => 200.0,
        };
        if pusty || status >= 400.0 {
            puste.push(trasa);
        }
    }
    if !puste.is_empty() {
        let unikalne: BTreeSet<String> = puste.into_iter().collect();
        let lista = unikalne.into_iter().collect::<Vec<_>>().join(", ");
        return Err(blad_pakiet(format!("puste albo niedziałające ekrany: {lista}")).into());
    }
    let mut out = Vec::new();
    for u in urzadzenia {
        for t in trasy {
            let katalog = zlacz(&surowe, &format!("{u}-{motyw}"));
            let plik = zlacz(&katalog, &format!("{}.png", nazwa_trasy(t)));
            out.push((format!("{u}:{t}"), plik));
        }
    }
    Ok(out)
}

pub(crate) fn ekrany_ios(kat: &Path, trasy: &[String]) -> Result<Vec<(String, PathBuf)>, Blad> {
    let kat = system::pathlib(kat.as_os_str());
    let art = zlacz_wiele(&kat, &["out", "jakosc", "ios"]);
    let mut out = Vec::new();
    let mut braki = Vec::new();
    for t in trasy {
        let p = zlacz(&art, &format!("jasny-{}.png", nazwa_trasy(t)));
        if p.exists() {
            out.push((format!("ios:{t}"), p));
        } else {
            braki.push(t.clone());
        }
    }
    if !braki.is_empty() {
        return Err(blad_pakiet(format!(
            "artefakt iOS bez tras {}: `jarvo skrypt ios_ci uruchom <app> --repo … --tryb build --trasy …`",
            braki.join(", ")
        )));
    }
    Ok(out)
}

fn blad_adb<E: From<Blad>>(b: BladAdb<E>) -> BladZ<E> {
    match b {
        BladAdb::Runtime(msg) => BladZ::Pakiet(blad_pakiet(format!("telefon testowy (adb): {msg}"))),
        BladAdb::Inny(e) => BladZ::Inny(e),
    }
}

pub(crate) fn ekrany_android<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    kat: &Path,
    trasy: &[String],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Vec<(String, PathBuf)>, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let mut ur = z.urzadzenie().map_err(BladZ::Inny)?;
    let app = wczytaj_app(&kat)?;
    ur.nowy_adb().map_err(BladZ::Inny)?;
    match ur.polacz() {
        Ok(()) => {}
        Err(BladPolaczenia::BrakUrzadzenia(msg)) => {
            return Err(blad_pakiet(format!("telefon testowy: {msg}")).into());
        }
        Err(BladPolaczenia::Inny(e)) => return Err(BladZ::Inny(e)),
    }
    let surowe = zlacz_wiele(&kat, &["out", "sklep", ".robocze", "surowe", "android"]);
    let pakiet = opcjonalny_napis(pobierz(&app, "pakiet_android")?)?;
    let schemat = opcjonalny_napis(pobierz(&app, "scheme")?)?;
    let pakiet_f = pakiet.clone().unwrap_or_else(|| "None".to_owned());
    let schemat_f = schemat.clone().unwrap_or_else(|| "None".to_owned());
    let demo: Vec<String> = vec![
        "am broadcast -a com.android.systemui.demo -e command enter".to_owned(),
        "am broadcast -a com.android.systemui.demo -e command clock -e hhmm 0941".to_owned(),
        "am broadcast -a com.android.systemui.demo -e command battery -e level 100 -e plugged false"
            .to_owned(),
        "am broadcast -a com.android.systemui.demo -e command network -e wifi show -e level 4 -e mobile show -e datatype none -e level 4"
            .to_owned(),
        "am broadcast -a com.android.systemui.demo -e command notifications -e visible false"
            .to_owned(),
    ];
    ur.zmiany("zrzuty-do-sklepu").map_err(BladZ::Inny)?;
    let proba = (|| -> Result<Vec<(String, PathBuf)>, BladZ<E>> {
        let mut out: Vec<(String, PathBuf)> = Vec::new();
        let lista = ur.sh(&format!("pm list packages {pakiet_f}")).map_err(blad_adb)?;
        let pakiet_tekst = pakiet.as_deref().ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::ZlyTyp,
                "'in <string>' requires string as left operand, not NoneType",
            )
        })?;
        if !lista.contains(pakiet_tekst) {
            return Err(blad_pakiet(format!(
                "na telefonie testowym nie ma {pakiet_f}: zainstaluj build (`jarvo skrypt urzadzenie zainstaluj plik.apk`)"
            ))
            .into());
        }
        let jednorazowe = ur.urzadzenie_testowe().map_err(blad_adb)?;
        let (zgoda, odczytana) = ur.odczytaj("demo_zgoda", jednorazowe).map_err(blad_adb)?;
        let zgoda = zgoda.ok_or_else(|| {
            blad_pakiet(
                "nie odczytam ustawienia sysui_demo_allowed telefonu, więc nie włączę trybu demo paska stanu \
                 (nie umiałbym go przywrócić, a zrzut bez niego pokazałby powiadomienia właściciela); zrzuty \
                 Androida z emulatora albo telefonu testowego",
            )
        })?;
        if zgoda != "1" {
            ur.zmien(
                "demo_zgoda",
                &zgoda,
                &["settings put global sysui_demo_allowed 1".to_owned()],
                odczytana,
            )
            .map_err(blad_adb)?;
        }
        ur.zmien("demo", "1", &demo, true).map_err(blad_adb)?;
        for t in trasy {
            let polecenie = format!(
                "am start -a android.intent.action.VIEW -d '{schemat_f}://{}' {pakiet_f}",
                t.trim_start_matches('/')
            );
            ur.sh(&polecenie).map_err(blad_adb)?;
            let sekundy = ur.czekaj_s().map_err(BladZ::Inny)?;
            if sekundy < 0.0 {
                return Err(BladZ::Inny(E::from(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "sleep length must be non-negative",
                ))));
            }
            sen_z_przerwaniem_e(sekundy, przerwanie)?;
            let plik = zlacz(&surowe, &format!("{}.png", nazwa_trasy(t)));
            let zapis = ur.zrzut(&plik).map_err(blad_adb)?;
            out.push((format!("android:{t}"), zapis));
        }
        Ok(out)
    })();
    let przywroc = ur.przywroc();
    let nie = przywroc.map_err(BladZ::Inny)?;
    match proba {
        Err(BladZ::Pakiet(blad)) => {
            if !nie.is_empty() {
                return Err(blad_pakiet(format!(
                    "na telefonie zostały zmienione ustawienia: {}; przywróci je `jarvo skrypt urzadzenie przywroc`, gdy telefon znów odpowiada (powiedz o tym właścicielowi); wcześniej: {blad}",
                    nie.join(", ")
                ))
                .into());
            }
            Err(BladZ::Pakiet(blad))
        }
        Err(inny) => Err(inny),
        Ok(out) => {
            if !nie.is_empty() {
                return Err(blad_pakiet(format!(
                    "na telefonie zostały zmienione ustawienia: {}; przywróci je `jarvo skrypt urzadzenie przywroc`, gdy telefon znów odpowiada (powiedz o tym właścicielu)",
                    nie.join(", ")
                ))
                .into());
            }
            Ok(out)
        }
    }
}

fn lista_kadrow(sc: &Value) -> Result<Vec<Value>, Blad> {
    match pobierz(sc, "kadry")? {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(a) => Ok(a.clone()),
            inne => Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )),
        },
        _ => Ok(Vec::new()),
    }
}

fn zrodlo_ekranu(zrodlo: &str, cel: &str) -> Option<&'static str> {
    match (zrodlo, cel) {
        ("web", "ios-6.9") => Some("iphone"),
        ("web", "ipad-13") => Some("ipad"),
        ("web", "google") => Some("pixel"),
        ("android", "google") => Some("android"),
        ("ios", "ios-6.9") => Some("ios"),
        _ => None,
    }
}

pub(crate) fn zrzuty<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    kat: &Path,
    zrodlo: &str,
    scenariusz: Option<&Path>,
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<Value, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let app = wczytaj_app(&kat)?;
    let sc_plik = match scenariusz {
        Some(p) => p.to_path_buf(),
        None => zlacz_wiele(&kat, &["out", "sklep", "zrzuty.yaml"]),
    };
    if !sc_plik.exists() {
        return Err(blad_pakiet(format!(
            "brak scenariusza {}: `jarvo skrypt pakiet szkic <app>`",
            tekst_sciezki(&sc_plik)
        ))
        .into());
    }
    let sc = z.aplikacja_wczytaj_yaml(&sc_plik).map_err(BladZ::Inny)?;
    let kadry = lista_kadrow(&sc)?;
    if !(2..=8).contains(&kadry.len()) {
        return Err(blad_pakiet(format!(
            "scenariusz: {} kadrów (2–8: Google wymaga co najmniej 2, App Store do 10)",
            kadry.len()
        ))
        .into());
    }
    let trasy: Vec<String> = kadry
        .iter()
        .map(|k| {
            let domyslna = Value::String("/".to_owned());
            let v = pobierz_domyslna(k, "trasa", &domyslna)?;
            Ok(tekst_pythona(v))
        })
        .collect::<Result<Vec<_>, Blad>>()?;
    let domyslny_motyw = Value::String("jasny".to_owned());
    let motyw_v = pobierz_domyslna(&sc, "motyw", &domyslny_motyw)?.clone();
    let motyw = tekst_pythona(&motyw_v);
    let tablet = prawda(pobierz(&app, "tablet")?);
    let mut cele: Vec<&'static str> = vec!["ios-6.9", "google"];
    if tablet {
        cele.push("ipad-13");
    }
    let ekrany = match zrodlo {
        "web" => {
            let mut urzadzenia: Vec<String> = vec!["iphone".to_owned(), "pixel".to_owned()];
            if tablet {
                urzadzenia.push("ipad".to_owned());
            }
            ekrany_web(z, &kat, &trasy, &urzadzenia, &motyw, przerwanie)?
        }
        "android" => {
            cele = vec!["google"];
            ekrany_android(z, &kat, &trasy, przerwanie)?
        }
        "ios" => {
            cele = vec!["ios-6.9"];
            ekrany_ios(&kat, &trasy)?
        }
        inne => {
            return Err(blad_pakiet(format!(
                "nieznane źródło {}: web, android albo ios",
                system::repr_napisu(inne)
            ))
            .into());
        }
    };
    let kolory = paleta(z, &app)?;
    let sklep = zlacz_wiele(&kat, &["out", "sklep"]);
    let robocze = zlacz(&sklep, ".robocze");
    fs::create_dir_all(&robocze).map_err(|e| Blad::systemu(e, &robocze))?;
    // Kadry powstają obok i podmieniają gotowe dopiero po udanym renderze.
    let nowe = zlacz(&robocze, "nowe");
    if nowe.exists() {
        usun_drzewo_z_przerwaniem(&nowe, przerwanie).map_err(BladZ::Inny)?;
    }
    let mut zadania: Vec<Value> = Vec::new();
    let mut pliki_meta = Vec::new();
    for &cel in &cele {
        let (katalog_rel, szer, wys, _) = cel_info(cel)?;
        for (nr, (k, t)) in kadry.iter().zip(trasy.iter()).enumerate() {
            let i = nr + 1;
            let zrodlo_celu = zrodlo_ekranu(zrodlo, cel).unwrap_or("");
            let klucz = format!("{zrodlo_celu}:{t}");
            let obraz = ekrany
                .iter()
                .find(|(k, _)| k == &klucz)
                .map(|(_, p)| p.clone())
                .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.clone()))?;
            let naglowek = pole_tekst_or_puste(k, "naglowek")?;
            let podtytul = pole_tekst_or_puste(k, "podtytul")?;
            let html = html_kadru(z, cel, &obraz, &naglowek, &podtytul, &kolory, zrodlo == "web")?;
            let h_path = zlacz(&robocze, &format!("{cel}-{i:02}.html"));
            zapisz_tekst_bez_katalogow(&h_path, &html)?;
            let nazwa = format!("{i:02}.png");
            let out = zlacz(&zlacz(&nowe, cel), &nazwa);
            pliki_meta.push(Value::String(format!("out/sklep/{katalog_rel}/{nazwa}")));
            zadania.push(obiekt([
                ("html", Value::String(tekst_sciezki(&h_path))),
                ("out", Value::String(tekst_sciezki(&out))),
                ("w", Value::Number(szer.into())),
                ("h", Value::Number(wys.into())),
            ]));
        }
    }
    kadry_cjs(z, &Value::Array(zadania), &robocze, przerwanie)?;
    for &cel in &cele {
        let (katalog_rel, ..) = cel_info(cel)?;
        let czesci: Vec<&str> = katalog_rel.split('/').collect();
        let katalog = zlacz_wiele(&sklep, &czesci);
        if katalog.exists() {
            // podmiany nie przerywamy w połowie
            usun_drzewo_z_przerwaniem(&katalog, &mut || Ok(())).map_err(BladZ::Inny)?;
        } else if let Some(rodzic) = katalog.parent() {
            fs::create_dir_all(rodzic).map_err(|e| Blad::systemu(e, rodzic))?;
        }
        let gotowe = zlacz(&nowe, cel);
        jarvo_fundament::przenosne::zamien(&gotowe, &katalog).map_err(|e| Blad::systemu2(e, &gotowe, &katalog))?;
    }
    let kadry_meta = kadry
        .iter()
        .zip(trasy.iter())
        .map(|(k, t)| {
            Ok(obiekt([
                ("trasa", Value::String(t.clone())),
                ("naglowek", wartosc_pola(k, "naglowek")?),
                ("podtytul", wartosc_pola(k, "podtytul")?),
            ]))
        })
        .collect::<Result<Vec<_>, Blad>>()?;
    let mut cele_meta = Map::new();
    for &cel in &cele {
        let (rel, _, _, _) = cel_info(cel)?;
        cele_meta.insert(cel.to_owned(), Value::String(rel.to_owned()));
    }
    let uwaga = if zrodlo == "web" {
        "źródło web to przybliżenie do szkicu karty; do wysłania przechwyć z buildu (android / ios)"
    } else {
        ""
    };
    let meta = obiekt([
        ("zrodlo", Value::String(zrodlo.to_owned())),
        ("motyw", motyw_v),
        ("kadry", Value::Array(kadry_meta)),
        ("cele", Value::Object(cele_meta)),
        ("pliki", Value::Array(pliki_meta)),
        ("uwaga", Value::String(uwaga.to_owned())),
    ]);
    let tekst = json_dumps(&meta, Some(2));
    z.ml_zapisz(&zlacz(&sklep, "zrzuty.json"), &tekst)
        .map_err(BladZ::Inny)?;
    Ok(meta)
}

fn pliki_png(katalog: &Path) -> Result<Vec<PathBuf>, Blad> {
    if !katalog.exists() {
        return Ok(Vec::new());
    }
    let wpisy = fs::read_dir(katalog).map_err(|e| Blad::systemu(e, katalog))?;
    let mut pliki = Vec::new();
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, katalog))?;
        let p = system::pathlib(wpis.path().as_os_str());
        let nazwa = system::nazwa(&p).to_string_lossy();
        let pasuje = if WINDOWS {
            nazwa.to_lowercase().ends_with(".png")
        } else {
            nazwa.ends_with(".png")
        };
        if pasuje {
            pliki.push(p);
        }
    }
    pliki.sort_by_key(|a| system::normcase(a.as_os_str()));
    Ok(pliki)
}

pub fn galeria<E: From<Blad>>(z: &mut dyn Zaleznosci<E>, kat: &Path) -> Result<PathBuf, BladZ<E>> {
    let kat = system::pathlib(kat.as_os_str());
    let app = wczytaj_app(&kat)?;
    let sklep = zlacz_wiele(&kat, &["out", "sklep"]);
    let kolory = paleta(z, &app)?;
    let glowny = napis_scisly(indeks(&kolory, "glowny")?)?;
    let na = napis_scisly(indeks(&kolory, "naGlownym")?)?;
    let mut sekcje: Vec<String> = Vec::new();
    for (tytul, rel) in [
        ("App Store: iPhone 6,9″", "apple/pl-PL/ios-6.9"),
        ("App Store: iPad 13″", "apple/pl-PL/ipad-13"),
        ("Google Play: telefon", "google/pl-PL/images/phoneScreenshots"),
    ] {
        let czesci: Vec<&str> = rel.split('/').collect();
        let katalog = zlacz_wiele(&sklep, &czesci);
        let pliki = pliki_png(&katalog)?;
        if !pliki.is_empty() {
            let mut h = format!("<h2>{tytul} <small>{}</small></h2><div class=rzad>", pliki.len());
            for f in &pliki {
                let rel_posix = wzgledna_posix(f, &sklep)?;
                let esc = html_escape(&rel_posix);
                let nazwa = system::nazwa(f).to_string_lossy();
                let st = stem(&nazwa);
                h.push_str(&format!(
                    "<a href=\"{esc}\"><img src=\"{esc}\" alt=\"kadr {st}\" loading=lazy></a>"
                ));
            }
            h.push_str("</div>");
            sekcje.push(h);
        }
    }
    let obr = zlacz_wiele(&sklep, &["google", "pl-PL", "images"]);
    let graf: Vec<PathBuf> = ["featureGraphic.png", "icon.png"]
        .iter()
        .map(|n| zlacz(&obr, n))
        .filter(|p| p.exists())
        .collect();
    if !graf.is_empty() {
        let mut h = String::from("<h2>Google Play: grafiki</h2><div class=rzad>");
        for f in &graf {
            let rel_posix = wzgledna_posix(f, &sklep)?;
            let esc = html_escape(&rel_posix);
            let nazwa = system::nazwa(f).to_string_lossy();
            let st = stem(&nazwa);
            h.push_str(&format!("<img class=graf src=\"{esc}\" alt=\"{st}\">"));
        }
        h.push_str("</div>");
        sekcje.push(h);
    }
    let meta_path = zlacz(&sklep, "zrzuty.json");
    let meta = if meta_path.exists() {
        wczytaj_json_plik(&meta_path)?
    } else {
        Value::Object(Map::new())
    };
    if let Some(uwaga) = pobierz(&meta, "uwaga")?
        && prawdziwa(uwaga)
    {
        let tekst = html_escape(&tekst_pythona(uwaga));
        sekcje.insert(0, format!("<p class=uwaga>{tekst}</p>"));
    }
    let check_path = zlacz(&sklep, "check.json");
    let check = if check_path.exists() {
        Some(wczytaj_json_plik(&check_path)?)
    } else {
        None
    };
    if let Some(check) = check
        && prawdziwa(&check)
    {
        let wyniki = indeks(&check, "wyniki")?;
        let lista = match wyniki {
            Value::Array(a) => a,
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                )
                .into());
            }
        };
        let mut zle = Vec::new();
        for w in lista {
            let stan = indeks(w, "stan")?;
            if stan.as_str() == Some("blad") {
                zle.push(w);
            }
        }
        let data = html_escape(&napis_scisly(indeks(&check, "data")?)?);
        let podsumowanie = html_escape(&napis_scisly(indeks(&check, "podsumowanie")?)?);
        let mut h = format!("<h2>Lista kontrolna ({data})</h2><p>{podsumowanie}</p>");
        if !zle.is_empty() {
            h.push_str("<ul>");
            for w in &zle {
                let nr = tekst_pythona(indeks(w, "nr")?);
                let tytul = html_escape(&napis_scisly(indeks(w, "tytul")?)?);
                let dowod = napis_scisly(indeks(w, "dowod")?)?;
                let dowod: String = dowod.chars().take(220).collect();
                let podstawa = html_escape(&napis_scisly(indeks(w, "podstawa")?)?);
                h.push_str(&format!(
                    "<li><b>{nr}.</b> {tytul}: {} <i>({podstawa})</i></li>",
                    html_escape(&dowod)
                ));
            }
            h.push_str("</ul>");
        }
        h.push_str("<p><a href=\"CHECK.md\">CHECK.md: wszystkie 44 punkty</a></p>");
        sekcje.push(h);
    }
    let pusty = Value::String(String::new());
    let nazwa_v = pobierz_domyslna(&app, "nazwa", &pusty)?;
    let nazwa = html_escape(&tekst_pythona(nazwa_v));
    let opis_v = pobierz_domyslna(&app, "opis", &pusty)?;
    let opis = html_escape(&tekst_pythona(opis_v));
    let tresc = if sekcje.is_empty() {
        "<p>Pakiet jest pusty: jarvo skrypt pakiet szkic, grafiki, zrzuty.</p>".to_owned()
    } else {
        sekcje.concat()
    };
    let strona = formatuj(
        HTML_GALERIA,
        &[
            ("nazwa", nazwa),
            ("glowny", glowny.clone()),
            ("na", na),
            ("link", glowny),
            ("opis", opis),
            ("tresc", tresc),
        ],
    )?;
    z.ml_zapisz(&zlacz(&sklep, "index.html"), &strona).map_err(BladZ::Inny)
}

/// Wynik `main`: kod zwracany albo `SystemExit` z argparse (pomoc i błąd wejścia).
#[derive(Debug)]
pub enum WynikMain {
    Kod(i32),
    Wyjscie(i32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum Polecenie {
    Szkic {
        app: String,
        nadpisz: bool,
    },
    Grafiki {
        app: String,
    },
    Zrzuty {
        app: String,
        zrodlo: String,
        scenariusz: Option<String>,
    },
}

#[derive(Debug)]
enum Parsowanie {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

fn top_usage(prog: &str) -> String {
    format!("usage: {prog} [-h] {{szkic,grafiki,zrzuty}} ...\n")
}

fn pomoc_top(prog: &str) -> String {
    format!(
        "{}\n{DOKUMENTACJA}\npositional arguments:\n  {{szkic,grafiki,zrzuty}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        top_usage(prog)
    )
}

fn usage_zrzuty(prog: &str) -> String {
    let prefix = "usage: ";
    let prog_cmd = format!("{prog} zrzuty");
    let opt = ["[-h]", "[--zrodlo {web,android,ios}]", "[--scenariusz SCENARIUSZ]"];
    let pelne = format!("{prog_cmd} {} app", opt.join(" "));
    let width = std::env::var("COLUMNS")
        .ok()
        .and_then(|v| v.parse::<usize>().ok())
        .unwrap_or(80)
        .saturating_sub(2);
    if prefix.len() + pelne.chars().count() <= width {
        return format!("{prefix}{pelne}\n");
    }
    let indent_len = prefix.len() + prog_cmd.chars().count() + 1;
    let indent = " ".repeat(indent_len);
    let mut linie: Vec<String> = Vec::new();
    let mut linia: Vec<&str> = Vec::new();
    let mut dlugosc = prefix.len().saturating_sub(1);
    let mut pierwsza = true;
    for czesc in std::iter::once(prog_cmd.as_str()).chain(opt) {
        let dl = czesc.chars().count();
        if dlugosc + 1 + dl > width && !linia.is_empty() {
            let tekst = format!("{}{}", if pierwsza { prefix } else { indent.as_str() }, linia.join(" "));
            linie.push(tekst);
            pierwsza = false;
            linia.clear();
            dlugosc = indent_len.saturating_sub(1);
        }
        linia.push(czesc);
        dlugosc += dl + 1;
    }
    if !linia.is_empty() {
        let tekst = format!("{}{}", if pierwsza { prefix } else { indent.as_str() }, linia.join(" "));
        linie.push(tekst);
    }
    linie.push(format!("{indent}app"));
    format!("{}\n", linie.join("\n"))
}

fn usage_pod(prog: &str, cmd: &str) -> String {
    match cmd {
        "szkic" => format!("usage: {prog} szkic [-h] [--nadpisz] app\n"),
        "grafiki" => format!("usage: {prog} grafiki [-h] app\n"),
        _ => usage_zrzuty(prog),
    }
}

fn pomoc_pod(prog: &str, cmd: &str) -> String {
    let usage = usage_pod(prog, cmd);
    match cmd {
        "szkic" => format!(
            "{usage}\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n  --nadpisz\n"
        ),
        "grafiki" => format!(
            "{usage}\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n"
        ),
        _ => format!(
            "{usage}\npositional arguments:\n  app\n\noptions:\n  -h, --help            show this help message and exit\n  --zrodlo {{web,android,ios}}\n  --scenariusz SCENARIUSZ\n"
        ),
    }
}

fn blad_top(prog: &str, msg: &str) -> String {
    format!("{}{prog}: error: {msg}\n", top_usage(prog))
}

fn blad_pod(prog: &str, cmd: &str, msg: &str) -> String {
    format!("{}{prog} {cmd}: error: {msg}\n", usage_pod(prog, cmd))
}

/// Długa opcja argparse: dokładna nazwa albo jednoznaczny skrót (np. `--zr` → `--zrodlo`).
fn dopasuj_opcje_dluga<'a>(nazwa: &str, opcje: &[&'a str]) -> Option<&'a str> {
    if let Some(dokladna) = opcje.iter().find(|o| **o == nazwa) {
        return Some(*dokladna);
    }
    if !nazwa.starts_with("--") || nazwa.len() <= 2 {
        return None;
    }
    let mut pasujace = opcje.iter().filter(|o| o.starts_with(nazwa));
    let pierwsza = pasujace.next()?;
    if pasujace.next().is_some() {
        return None;
    }
    Some(*pierwsza)
}

fn parsuj(prog: &str, argv: &[String]) -> Parsowanie {
    if argv.is_empty() {
        return Parsowanie::Blad(blad_top(prog, "the following arguments are required: cmd"));
    }
    let mut cmd: Option<&str> = None;
    let mut przed: Vec<String> = Vec::new();
    let mut i = 0;
    while i < argv.len() {
        let a = argv[i].as_str();
        if a == "-h" {
            return Parsowanie::Pomoc(pomoc_top(prog));
        }
        if a == "--" {
            i += 1;
            if i < argv.len() {
                cmd = Some(argv[i].as_str());
                i += 1;
            }
            break;
        }
        if a.starts_with("--") {
            let (nazwa, wartosc_eq) = match a.split_once('=') {
                Some((n, w)) => (n, Some(w)),
                None => (a, None),
            };
            if dopasuj_opcje_dluga(nazwa, &["--help"]) == Some("--help") {
                if let Some(w) = wartosc_eq {
                    return Parsowanie::Blad(blad_top(
                        prog,
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(w)
                        ),
                    ));
                }
                return Parsowanie::Pomoc(pomoc_top(prog));
            }
        }
        if !a.starts_with('-') || a == "-" {
            cmd = Some(a);
            i += 1;
            break;
        }
        przed.push(argv[i].clone());
        i += 1;
    }
    let Some(cmd) = cmd else {
        return Parsowanie::Blad(blad_top(prog, "the following arguments are required: cmd"));
    };
    if !matches!(cmd, "szkic" | "grafiki" | "zrzuty") {
        return Parsowanie::Blad(blad_top(
            prog,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'szkic', 'grafiki', 'zrzuty')",
                system::repr_napisu(cmd)
            ),
        ));
    }
    let reszta = &argv[i..];
    if !przed.is_empty() {
        return Parsowanie::Blad(blad_top(prog, &format!("unrecognized arguments: {}", przed.join(" "))));
    }
    let mut pozycyjne: Vec<String> = Vec::new();
    let mut extras: Vec<String> = Vec::new();
    let mut po_dwukropku = false;
    match cmd {
        "szkic" | "grafiki" => {
            let mut nadpisz = false;
            let opcje: &[&str] = if cmd == "szkic" {
                &["--help", "--nadpisz"]
            } else {
                &["--help"]
            };
            for a in reszta {
                let a = a.as_str();
                if !po_dwukropku && a == "--" {
                    po_dwukropku = true;
                    continue;
                }
                if !po_dwukropku && a == "-h" {
                    return Parsowanie::Pomoc(pomoc_pod(prog, cmd));
                }
                if !po_dwukropku && a.starts_with("--") {
                    let (nazwa, wartosc_eq) = match a.split_once('=') {
                        Some((n, w)) => (n, Some(w)),
                        None => (a, None),
                    };
                    if let Some(opcja) = dopasuj_opcje_dluga(nazwa, opcje) {
                        match opcja {
                            "--help" => {
                                if let Some(w) = wartosc_eq {
                                    return Parsowanie::Blad(blad_pod(
                                        prog,
                                        cmd,
                                        &format!(
                                            "argument -h/--help: ignored explicit argument {}",
                                            system::repr_napisu(w)
                                        ),
                                    ));
                                }
                                return Parsowanie::Pomoc(pomoc_pod(prog, cmd));
                            }
                            "--nadpisz" => {
                                if let Some(w) = wartosc_eq {
                                    return Parsowanie::Blad(blad_pod(
                                        prog,
                                        cmd,
                                        &format!(
                                            "argument --nadpisz: ignored explicit argument {}",
                                            system::repr_napisu(w)
                                        ),
                                    ));
                                }
                                nadpisz = true;
                                continue;
                            }
                            _ => {}
                        }
                    }
                    extras.push(a.to_owned());
                    continue;
                }
                if !po_dwukropku && a.starts_with('-') && a != "-" {
                    extras.push(a.to_owned());
                    continue;
                }
                pozycyjne.push(a.to_owned());
            }
            if pozycyjne.len() > 1 {
                extras.extend(pozycyjne.drain(1..));
            }
            if !extras.is_empty() {
                return Parsowanie::Blad(blad_top(prog, &format!("unrecognized arguments: {}", extras.join(" "))));
            }
            let Some(app) = pozycyjne.into_iter().next() else {
                return Parsowanie::Blad(blad_pod(prog, cmd, "the following arguments are required: app"));
            };
            if cmd == "szkic" {
                Parsowanie::Polecenie(Polecenie::Szkic { app, nadpisz })
            } else {
                Parsowanie::Polecenie(Polecenie::Grafiki { app })
            }
        }
        _ => {
            let mut zrodlo = "web".to_owned();
            let mut scenariusz: Option<String> = None;
            let mut app: Option<String> = None;
            let mut j = 0;
            while j < reszta.len() {
                let a = reszta[j].as_str();
                if !po_dwukropku && a == "--" {
                    po_dwukropku = true;
                    j += 1;
                    continue;
                }
                if !po_dwukropku && a == "-h" {
                    return Parsowanie::Pomoc(pomoc_pod(prog, cmd));
                }
                if !po_dwukropku && a.starts_with("--") {
                    let (nazwa, wartosc_eq) = match a.split_once('=') {
                        Some((n, w)) => (n, Some(w)),
                        None => (a, None),
                    };
                    let opcja = match dopasuj_opcje_dluga(nazwa, &["--help", "--zrodlo", "--scenariusz"]) {
                        Some(o) => o,
                        None => {
                            extras.push(a.to_owned());
                            j += 1;
                            continue;
                        }
                    };
                    if opcja == "--help" {
                        if let Some(w) = wartosc_eq {
                            return Parsowanie::Blad(blad_pod(
                                prog,
                                cmd,
                                &format!(
                                    "argument -h/--help: ignored explicit argument {}",
                                    system::repr_napisu(w)
                                ),
                            ));
                        }
                        return Parsowanie::Pomoc(pomoc_pod(prog, cmd));
                    }
                    let wartosc = match wartosc_eq {
                        Some(w) => w.to_owned(),
                        None => {
                            if j + 1 < reszta.len() && (reszta[j + 1] == "-" || !reszta[j + 1].starts_with('-')) {
                                j += 1;
                                reszta[j].clone()
                            } else {
                                return Parsowanie::Blad(blad_pod(
                                    prog,
                                    cmd,
                                    &format!("argument {opcja}: expected one argument"),
                                ));
                            }
                        }
                    };
                    if opcja == "--zrodlo" {
                        if !matches!(wartosc.as_str(), "web" | "android" | "ios") {
                            return Parsowanie::Blad(blad_pod(
                                prog,
                                cmd,
                                &format!(
                                    "argument --zrodlo: invalid choice: {} (choose from 'web', 'android', 'ios')",
                                    system::repr_napisu(&wartosc)
                                ),
                            ));
                        }
                        zrodlo = wartosc;
                    } else {
                        scenariusz = Some(wartosc);
                    }
                    j += 1;
                    continue;
                }
                if !po_dwukropku && a.starts_with('-') && a != "-" {
                    extras.push(a.to_owned());
                    j += 1;
                    continue;
                }
                if app.is_none() {
                    app = Some(a.to_owned());
                } else {
                    extras.push(a.to_owned());
                }
                j += 1;
            }
            if !extras.is_empty() {
                return Parsowanie::Blad(blad_top(prog, &format!("unrecognized arguments: {}", extras.join(" "))));
            }
            let Some(app) = app else {
                return Parsowanie::Blad(blad_pod(prog, cmd, "the following arguments are required: app"));
            };
            Parsowanie::Polecenie(Polecenie::Zrzuty {
                app,
                zrodlo,
                scenariusz,
            })
        }
    }
}

pub fn main<E: From<Blad>>(
    z: &mut dyn Zaleznosci<E>,
    prog: &str,
    argv: &[String],
    przerwanie: &mut dyn FnMut() -> Result<(), E>,
) -> Result<WynikMain, BladZ<E>> {
    let polecenie = match parsuj(prog, argv) {
        Parsowanie::Polecenie(p) => p,
        Parsowanie::Pomoc(tekst) => {
            z.pisz(&tekst, false).map_err(BladZ::Inny)?;
            return Ok(WynikMain::Wyjscie(0));
        }
        Parsowanie::Blad(tekst) => {
            z.pisz(&tekst, true).map_err(BladZ::Inny)?;
            return Ok(WynikMain::Wyjscie(2));
        }
    };
    let app = match &polecenie {
        Polecenie::Szkic { app, .. } | Polecenie::Grafiki { app } | Polecenie::Zrzuty { app, .. } => app,
    };
    let kat =
        system::realpath(Path::new(app).as_os_str()).map_err(|e| -> BladZ<E> { BladZ::from(Blad::bez_sciezki(e)) })?;
    let wynik = match &polecenie {
        Polecenie::Szkic { nadpisz, .. } => szkic(z, &kat, *nadpisz),
        Polecenie::Grafiki { .. } => grafiki(z, &kat, przerwanie),
        Polecenie::Zrzuty { zrodlo, scenariusz, .. } => {
            let sc = scenariusz.as_deref().filter(|s| !s.is_empty()).map(Path::new);
            zrzuty(z, &kat, zrodlo, sc, przerwanie)
        }
    };
    let mut r = match wynik {
        Ok(v) => v,
        Err(BladZ::Pakiet(blad)) => {
            let tekst = format!("✗ {blad}");
            z.pisz(&format!("{tekst}\n"), true).map_err(BladZ::Inny)?;
            let kod = if blad.to_string().contains("brak jarvo.app.json") {
                2
            } else {
                1
            };
            return Ok(WynikMain::Kod(kod));
        }
        Err(inny) => return Err(inny),
    };
    if !matches!(&polecenie, Polecenie::Szkic { .. }) {
        let galeria_path = galeria(z, &kat)?;
        let rel = wzgledna_posix(&galeria_path, &kat)?;
        match &mut r {
            Value::Object(mapa) => {
                mapa.insert("galeria".to_owned(), Value::String(rel));
            }
            inne => {
                return Err(BladZ::Inny(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object does not support item assignment", typ_pythona(&*inne)),
                ))));
            }
        }
    }
    let tekst = format!("{}\n", json_dumps(&r, Some(2)));
    z.pisz(&tekst, false).map_err(BladZ::Inny)?;
    Ok(WynikMain::Kod(0))
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::przenosne::zapisz_platformowo;
    use jarvo_fundament::testowe::Katalog;
    use std::cell::RefCell;
    use std::rc::Rc;

    #[derive(Default)]
    struct AndroidStan {
        lista: String,
        jednorazowe: bool,
        zgoda: Option<String>,
        odczytana: bool,
        czekaj_s: f64,
        blad_polaczenia: Option<String>,
        blad_sh: Option<String>,
        blad_demo: Option<String>,
        nie_przywrocone: Vec<String>,
        wywolania: Vec<String>,
        przywrocone: bool,
        zrzuty: Vec<PathBuf>,
    }

    struct AndroidTest {
        stan: Rc<RefCell<AndroidStan>>,
    }

    impl Urzadzenie<Blad> for AndroidTest {
        fn nowy_adb(&mut self) -> Result<(), Blad> {
            self.stan.borrow_mut().wywolania.push("adb".into());
            Ok(())
        }

        fn polacz(&mut self) -> Result<(), BladPolaczenia<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push("polacz".into());
            match &s.blad_polaczenia {
                Some(msg) => Err(BladPolaczenia::BrakUrzadzenia(msg.clone())),
                None => Ok(()),
            }
        }

        fn sh(&mut self, polecenie: &str) -> Result<String, BladAdb<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push(format!("sh:{polecenie}"));
            if let Some(msg) = &s.blad_sh {
                return Err(BladAdb::Runtime(msg.clone()));
            }
            if polecenie.starts_with("pm list") {
                Ok(s.lista.clone())
            } else {
                Ok(String::new())
            }
        }

        fn zmiany(&mut self, test: &str) -> Result<(), Blad> {
            self.stan.borrow_mut().wywolania.push(format!("zmiany:{test}"));
            Ok(())
        }

        fn zmien(
            &mut self,
            ustawienie: &str,
            wartosc: &str,
            polecenia: &[String],
            sprawdz: bool,
        ) -> Result<(), BladAdb<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania
                .push(format!("zmien:{ustawienie}:{wartosc}:{sprawdz}:{}", polecenia.len()));
            if ustawienie == "demo" && s.blad_demo.is_some() {
                return Err(BladAdb::Runtime(s.blad_demo.clone().unwrap_or_default()));
            }
            Ok(())
        }

        fn przywroc(&mut self) -> Result<Vec<String>, Blad> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push("przywroc".into());
            s.przywrocone = true;
            Ok(s.nie_przywrocone.clone())
        }

        fn urzadzenie_testowe(&mut self) -> Result<bool, BladAdb<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push("urzadzenie_testowe".into());
            Ok(s.jednorazowe)
        }

        fn odczytaj(&mut self, ustawienie: &str, jednorazowe: bool) -> Result<(Option<String>, bool), BladAdb<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push(format!("odczytaj:{ustawienie}:{jednorazowe}"));
            Ok((s.zgoda.clone(), s.odczytana))
        }

        fn zrzut(&mut self, plik: &Path) -> Result<PathBuf, BladAdb<Blad>> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push(format!("zrzut:{}", tekst_sciezki(plik)));
            if let Some(katalog) = plik.parent() {
                fs::create_dir_all(katalog).map_err(|e| BladAdb::Inny(Blad::systemu(e, katalog)))?;
            }
            fs::write(plik, b"png").map_err(|e| BladAdb::Inny(Blad::systemu(e, plik)))?;
            s.zrzuty.push(plik.to_path_buf());
            Ok(plik.to_path_buf())
        }

        fn czekaj_s(&mut self) -> Result<f64, Blad> {
            let mut s = self.stan.borrow_mut();
            s.wywolania.push("czekaj".into());
            Ok(s.czekaj_s)
        }
    }

    struct ZaleznosciTest {
        tu: PathBuf,
        rok: i64,
        obraz: (i64, i64),
        paleta: Value,
        yaml: Value,
        pisz: Vec<(String, bool)>,
        zapisane: Vec<PathBuf>,
        android: Option<Rc<RefCell<AndroidStan>>>,
    }

    impl ZaleznosciTest {
        fn nowe(t: &Katalog) -> Self {
            ZaleznosciTest {
                tu: t.sciezka().to_path_buf(),
                rok: 2026,
                obraz: (1320, 2868),
                paleta: obiekt([
                    ("glowny", Value::String("#C2185B".into())),
                    ("naGlownym", Value::String("#FFFFFF".into())),
                ]),
                yaml: Value::Object(Map::new()),
                pisz: Vec::new(),
                zapisane: Vec::new(),
                android: None,
            }
        }
    }

    impl Zaleznosci<Blad> for ZaleznosciTest {
        fn katalog_skryptu(&mut self) -> Result<PathBuf, Blad> {
            Ok(self.tu.clone())
        }

        fn ml_rok(&mut self) -> Result<i64, Blad> {
            Ok(self.rok)
        }

        fn ml_zapisz(&mut self, sciezka: &Path, tresc: &str) -> Result<PathBuf, Blad> {
            zapisz_platformowo(sciezka, tresc)?;
            self.zapisane.push(sciezka.to_path_buf());
            Ok(sciezka.to_path_buf())
        }

        fn ml_obraz(&mut self, _sciezka: &Path) -> Result<(i64, i64), Blad> {
            Ok(self.obraz)
        }

        fn aplikacja_paleta(&mut self, _kolor: &str) -> Result<Value, Blad> {
            Ok(self.paleta.clone())
        }

        fn aplikacja_wczytaj_yaml(&mut self, _sciezka: &Path) -> Result<Value, Blad> {
            Ok(self.yaml.clone())
        }

        fn serwer_spa(&mut self, _dist: &Path, _prefiks: &str) -> Result<(Box<dyn SerwerSpa<Blad>>, u16), Blad> {
            Err(Blad::komunikat(Rodzaj::ZlaWartosc, "serwer w teście"))
        }

        fn urzadzenie(&mut self) -> Result<Box<dyn Urzadzenie<Blad>>, Blad> {
            match &self.android {
                Some(stan) => Ok(Box::new(AndroidTest { stan: Rc::clone(stan) })),
                None => Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak urządzenia w teście")),
            }
        }

        fn pisz(&mut self, tekst: &str, blad: bool) -> Result<(), Blad> {
            self.pisz.push((tekst.to_owned(), blad));
            Ok(())
        }
    }

    fn aplikacja(kat: &Path, dodatkowe: &str) {
        fs::create_dir_all(kat.join("src/app")).unwrap();
        fs::write(
            kat.join("jarvo.app.json"),
            format!(
                r##"{{"nazwa":"Salon Ola","opis":"Rezerwuj wizyty i zbieraj pieczątki za każdą usługę.","firma":{{"nazwa":"Salon Ola sp. z o.o.","strona":"https://salonola.pl","email":"kontakt@salonola.pl","telefon":"+48 600 000 000","prywatnosc_url":"https://salonola.pl/polityka"}},"funkcje":{{"konta":true}},"kolory":{{"glowny":"#C2185B"}}{dodatkowe}}}"##
            ),
        )
        .unwrap();
    }

    fn kolory() -> Value {
        obiekt([
            ("glowny", Value::String("#C2185B".into())),
            ("naGlownym", Value::String("#FFFFFF".into())),
        ])
    }

    #[test]
    fn sierotki_granice() {
        assert_eq!(
            bez_sierotek("Wszystko o salonie w jednym miejscu"),
            "Wszystko o\u{a0}salonie w\u{a0}jednym miejscu"
        );
        assert_eq!(bez_sierotek("To a. test"), "To a.\u{a0}test");
        assert_eq!(bez_sierotek("W  z"), "W\u{a0}z");
        assert_eq!(bez_sierotek("A I O U W Z"), "A\u{a0}I\u{a0}O\u{a0}U\u{a0}W\u{a0}Z");
        assert_eq!(bez_sierotek("abc a "), "abc a\u{a0}");
        assert_eq!(bez_sierotek("x w.y"), "x w.y");
    }

    #[test]
    fn trasy_aplikacji_grupuje_i_sortuje() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        for rel in [
            "index.tsx",
            "(tabs)/index.tsx",
            "(tabs)/wiecej.tsx",
            "a/b.tsx",
            "z.tsx",
            "prywatnosc.tsx",
            "kontakt.tsx",
            "_layout.tsx",
            "[id].tsx",
        ] {
            let p = kat.join("src/app").join(rel);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "").unwrap();
        }
        assert_eq!(
            trasy_aplikacji(&kat).unwrap(),
            vec!["/".to_owned(), "/a/b".to_owned(), "/wiecej".to_owned(), "/z".to_owned()]
        );
    }

    #[test]
    fn html_kadru_i_promo_z_nbsp_i_escaped() {
        let t = Katalog::nowy();
        let obraz = t.sciezka().join("x.png");
        let mut z = ZaleznosciTest::nowe(&t);
        let h = html_kadru(
            &mut z,
            "ios-6.9",
            &obraz,
            "Wizyta w 30 sekund",
            "Krótki podtytuł",
            &kolory(),
            true,
        )
        .unwrap();
        assert!(h.contains("width:1320px;height:2868px"));
        assert!(h.contains("Wizyta w\u{a0}30 sekund"));
        assert!(h.contains("<p>Krótki podtytuł</p>"));
        assert!(h.contains("9:41"));
        assert!(h.contains("file://"));
        assert!(h.contains("display:flex"));
        let g = html_kadru(&mut z, "google", &obraz, "Ala & B", "", &kolory(), false).unwrap();
        assert!(g.contains("width:1080px;height:1920px"));
        assert!(g.contains("Ala &amp; B"));
        assert!(g.contains("display:none"));
        z.obraz = (0, 0);
        let p = html_kadru(&mut z, "ipad-13", &obraz, "Tytuł", "", &kolory(), true).unwrap();
        assert!(p.contains("width:2064px;height:2752px"));
        let app: Value =
            jarvo_fundament::json::loads(r#"{"nazwa":"Salon & Ola","opis":"Wizyta w 30 sekund"}"#).unwrap();
        let promo = html_promo(&app, &obraz, &kolory()).unwrap();
        assert!(promo.contains("width:1024px;height:500px"));
        assert!(promo.contains("Salon &amp; Ola"));
        assert!(promo.contains("Wizyta w\u{a0}30 sekund"));
        assert!(promo.contains("file://"));
    }

    #[test]
    fn szkic_tworzy_pliki_i_scala_bez_nadpisywania() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        fs::write(kat.join("src/app/index.tsx"), "").unwrap();
        fs::create_dir_all(kat.join("src/app/(tabs)")).unwrap();
        fs::write(kat.join("src/app/(tabs)/wiecej.tsx"), "").unwrap();
        let mut z = ZaleznosciTest::nowe(&t);
        let r = szkic(&mut z, &kat, false).unwrap();
        let mapa = r.as_object().unwrap();
        assert!(mapa["do_uzupelnienia"].as_u64().unwrap() > 0);
        let pliki = mapa["pliki"].as_array().unwrap();
        assert!(pliki.iter().any(|p| p.as_str() == Some("store.config.json")));
        assert!(
            pliki
                .iter()
                .any(|p| p.as_str() == Some("out/sklep/google/pl-PL/title.txt"))
        );
        assert!(pliki.iter().any(|p| p.as_str() == Some("out/sklep/zrzuty.yaml")));
        let store: Value =
            jarvo_fundament::json::loads(&fs::read_to_string(kat.join("store.config.json")).unwrap()).unwrap();
        assert_eq!(store["configVersion"].as_i64(), Some(0));
        assert_eq!(store["apple"]["copyright"].as_str(), Some("2026 Salon Ola sp. z o.o."));
        assert_eq!(store["apple"]["review"]["demoRequired"].as_bool(), Some(true));
        assert!(store["apple"]["review"]["notes"].as_str().unwrap().contains(KONTO_TAK));
        let sc = fs::read_to_string(kat.join("out/sklep/zrzuty.yaml")).unwrap();
        assert!(sc.contains("trasa: /"));
        assert!(sc.contains("trasa: /wiecej"));
        assert!(!sc.contains("/prywatnosc"));
        let mut s = store.clone();
        s["apple"]["info"]["pl-PL"]["subtitle"] = Value::String("Moje słowa".into());
        fs::write(kat.join("store.config.json"), json_dumps(&s, Some(2))).unwrap();
        szkic(&mut z, &kat, false).unwrap();
        let po: Value =
            jarvo_fundament::json::loads(&fs::read_to_string(kat.join("store.config.json")).unwrap()).unwrap();
        assert_eq!(po["apple"]["info"]["pl-PL"]["subtitle"].as_str(), Some("Moje słowa"));
        szkic(&mut z, &kat, true).unwrap();
        let po2: Value =
            jarvo_fundament::json::loads(&fs::read_to_string(kat.join("store.config.json")).unwrap()).unwrap();
        assert!(
            po2["apple"]["info"]["pl-PL"]["subtitle"]
                .as_str()
                .unwrap()
                .starts_with(TODO)
        );
        let brak = t.sciezka().join("brak");
        fs::create_dir_all(&brak).unwrap();
        let blad = szkic(&mut z, &brak, false).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string().contains("brak jarvo.app.json")));
    }

    #[test]
    fn galeria_i_ekrany_ios() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        let sklep = kat.join("out/sklep");
        fs::create_dir_all(sklep.join("apple/pl-PL/ios-6.9")).unwrap();
        fs::create_dir_all(sklep.join("google/pl-PL/images")).unwrap();
        fs::write(sklep.join("apple/pl-PL/ios-6.9/01.png"), b"png").unwrap();
        fs::write(sklep.join("google/pl-PL/images/featureGraphic.png"), b"png").unwrap();
        fs::write(sklep.join("zrzuty.json"), r#"{"uwaga":"Źródło web"}"#).unwrap();
        fs::write(
            sklep.join("check.json"),
            r#"{"data":"2026-10-02","podsumowanie":"1 błąd","wyniki":[{"nr":1,"stan":"blad","tytul":"Tytuł","dowod":"dowód","podstawa":"2.1"}]}"#,
        )
        .unwrap();
        let mut z = ZaleznosciTest::nowe(&t);
        let p = galeria(&mut z, &kat).unwrap();
        assert_eq!(p, sklep.join("index.html"));
        let h = fs::read_to_string(&p).unwrap();
        assert!(h.contains("src=\"apple/pl-PL/ios-6.9/01.png\""));
        assert!(h.contains("src=\"google/pl-PL/images/featureGraphic.png\""));
        assert!(h.contains("Lista kontrolna (2026-10-02)"));
        assert!(h.contains("href=\"CHECK.md\""));
        assert!(!h.contains("<script"));
        assert!(h.contains("Źródło web"));
        let ios = kat.join("out/jakosc/ios");
        fs::create_dir_all(&ios).unwrap();
        fs::write(ios.join("jasny-start.png"), b"png").unwrap();
        let mapa = ekrany_ios(&kat, &["/".into()]).unwrap();
        assert_eq!(mapa.len(), 1);
        assert_eq!(mapa[0].0, "ios:/");
        let blad = ekrany_ios(&kat, &["/".into(), "/brak".into()]).unwrap_err();
        assert!(blad.to_string().contains("artefakt iOS bez tras /brak"));
    }

    fn android_test(t: &Katalog, stan: AndroidStan) -> (PathBuf, ZaleznosciTest) {
        let kat = t.sciezka().join("app");
        aplikacja(&kat, r#","pakiet_android":"pl.jarvo.proba","scheme":"jarvoproba""#);
        let stan = Rc::new(RefCell::new(stan));
        let mut z = ZaleznosciTest::nowe(t);
        z.android = Some(stan);
        (kat, z)
    }

    #[test]
    fn ekrany_android_przywracaja_tryb_demo() {
        let t = Katalog::nowy();
        let stan = AndroidStan {
            lista: "package:pl.jarvo.proba\n".into(),
            zgoda: Some("0".into()),
            odczytana: true,
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let out = ekrany_android(&mut z, &kat, &["/".into(), "/oferta".into()], &mut || Ok(())).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].0, "android:/");
        assert_eq!(out[1].0, "android:/oferta");
        assert!(out.iter().all(|(_, p)| p.is_file()));
        let s = z.android.as_ref().unwrap().borrow();
        assert!(s.przywrocone);
        assert!(s.wywolania.iter().any(|w| w == "zmien:demo_zgoda:0:true:1"));
        assert!(s.wywolania.iter().any(|w| w == "zmien:demo:1:true:5"));
        assert_eq!(s.wywolania.last().map(String::as_str), Some("przywroc"));
    }

    #[test]
    fn ekrany_android_bledy_i_przerwanie() {
        let t = Katalog::nowy();
        let stan = AndroidStan {
            lista: "package:pl.jarvo.proba\n".into(),
            zgoda: Some("0".into()),
            odczytana: true,
            blad_demo: Some("adb padł".into()),
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let blad = ekrany_android(&mut z, &kat, &["/".into()], &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string() == "telefon testowy (adb): adb padł"));
        assert!(z.android.as_ref().unwrap().borrow().przywrocone);

        let t = Katalog::nowy();
        let stan = AndroidStan {
            lista: "package:pl.jarvo.proba\n".into(),
            zgoda: Some("0".into()),
            odczytana: true,
            nie_przywrocone: vec!["tryb demo paska stanu".into()],
            blad_demo: Some("adb padł".into()),
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let blad = ekrany_android(&mut z, &kat, &["/".into()], &mut || Ok(())).unwrap_err();
        assert!(matches!(
            blad,
            BladZ::Pakiet(b) if b.to_string().contains(
                "na telefonie zostały zmienione ustawienia: tryb demo paska stanu; przywróci je `jarvo skrypt urzadzenie przywroc`, gdy telefon znów odpowiada (powiedz o tym właścicielowi); wcześniej: telefon testowy (adb): adb padł"
            )
        ));

        let t = Katalog::nowy();
        let stan = AndroidStan {
            lista: "package:pl.jarvo.proba\n".into(),
            zgoda: None,
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let blad = ekrany_android(&mut z, &kat, &["/".into()], &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string().contains("sysui_demo_allowed")));
        assert!(z.android.as_ref().unwrap().borrow().przywrocone);

        let t = Katalog::nowy();
        let stan = AndroidStan {
            blad_polaczenia: Some("brak telefonu".into()),
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let blad = ekrany_android(&mut z, &kat, &["/".into()], &mut || Ok(())).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string() == "telefon testowy: brak telefonu"));

        let t = Katalog::nowy();
        let stan = AndroidStan {
            lista: "package:pl.jarvo.proba\n".into(),
            zgoda: Some("0".into()),
            odczytana: true,
            czekaj_s: 10.0,
            ..Default::default()
        };
        let (kat, mut z) = android_test(&t, stan);
        let mut przerwanie = || -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::ZlaWartosc, "Ctrl+C")) };
        let blad = ekrany_android(&mut z, &kat, &["/".into()], &mut przerwanie).unwrap_err();
        assert!(matches!(blad, BladZ::Inny(_)));
        assert!(z.android.as_ref().unwrap().borrow().przywrocone);
    }

    #[test]
    fn przerwanie_usuwania_drzewa_zostawia_katalog() {
        let t = Katalog::nowy();
        let katalog = t.sciezka().join("drzewo");
        fs::create_dir_all(&katalog).unwrap();
        fs::write(katalog.join("plik"), b"x").unwrap();
        let mut przerwanie = || -> Result<(), Blad> { Err(Blad::komunikat(Rodzaj::ZlaWartosc, "stop")) };
        let blad = usun_drzewo_z_przerwaniem(&katalog, &mut przerwanie).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        assert!(katalog.join("plik").is_file());
    }

    #[test]
    fn granice_web_grafik_i_scenariusza() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        let mut z = ZaleznosciTest::nowe(&t);
        let mut nic = || Ok(());
        let blad = ekrany_web(&mut z, &kat, &[], &[], "jasny", &mut nic).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string().contains("brak dist-web")));
        let blad = grafiki(&mut z, &kat, &mut nic).unwrap_err();
        assert!(
            matches!(blad, BladZ::Pakiet(b) if b.to_string() == "brak assets/icon.png: najpierw `jarvo skrypt aplikacja ustaw`")
        );

        let scenariusz = kat.join("out/sklep/zrzuty.yaml");
        fs::create_dir_all(scenariusz.parent().unwrap()).unwrap();
        fs::write(&scenariusz, "kadry: []\n").unwrap();
        z.yaml = jarvo_fundament::json::loads(r#"{"motyw":"jasny","kadry":[{"trasa":"/"}]}"#).unwrap();
        let blad = zrzuty(&mut z, &kat, "web", Some(&scenariusz), &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladZ::Pakiet(b) if b.to_string() == "scenariusz: 1 kadrów (2–8: Google wymaga co najmniej 2, App Store do 10)"
        ));
        z.yaml = jarvo_fundament::json::loads(r#"{"kadry":[{"trasa":"/"},{"trasa":"/a"}]}"#).unwrap();
        let blad = zrzuty(&mut z, &kat, "zle", Some(&scenariusz), &mut nic).unwrap_err();
        assert!(matches!(
            blad,
            BladZ::Pakiet(b) if b.to_string() == "nieznane źródło 'zle': web, android albo ios"
        ));
        let blad = zrzuty(&mut z, &kat, "web", Some(&kat.join("brak.yaml")), &mut nic).unwrap_err();
        assert!(matches!(blad, BladZ::Pakiet(b) if b.to_string().contains("brak scenariusza")));
    }

    #[test]
    fn skroty_dlugich_opcji() {
        match parsuj(
            "jarvo skrypt pakiet",
            &[
                "zrzuty".into(),
                "x".into(),
                "--zr".into(),
                "android".into(),
                "--sc".into(),
                "s".into(),
            ],
        ) {
            Parsowanie::Polecenie(Polecenie::Zrzuty {
                app,
                zrodlo,
                scenariusz,
            }) => {
                assert_eq!(app, "x");
                assert_eq!(zrodlo, "android");
                assert_eq!(scenariusz.as_deref(), Some("s"));
            }
            inne => panic!("oczekiwano zrzutów, było: {inne:?}"),
        }
        match parsuj("jarvo skrypt pakiet", &["szkic".into(), "--nad".into(), "x".into()]) {
            Parsowanie::Polecenie(Polecenie::Szkic { app, nadpisz }) => {
                assert_eq!(app, "x");
                assert!(nadpisz);
            }
            inne => panic!("oczekiwano szkicu, było: {inne:?}"),
        }
        assert!(matches!(
            parsuj("jarvo skrypt pakiet", &["--he".into()]),
            Parsowanie::Pomoc(_)
        ));
        assert!(matches!(
            parsuj(
                "jarvo skrypt pakiet",
                &["zrzuty".into(), "x".into(), "--zr".into(), "android".into()]
            ),
            Parsowanie::Polecenie(Polecenie::Zrzuty { .. })
        ));
        match parsuj("jarvo skrypt pakiet", &["szkic".into(), "x".into(), "--nad=1".into()]) {
            Parsowanie::Blad(tekst) => {
                assert!(tekst.contains("argument --nadpisz: ignored explicit argument '1'"));
            }
            inne => panic!("oczekiwano błędu, było: {inne:?}"),
        }
        match parsuj(
            "jarvo skrypt pakiet",
            &["zrzuty".into(), "x".into(), "--sc".into(), "-".into()],
        ) {
            Parsowanie::Polecenie(Polecenie::Zrzuty { scenariusz, .. }) => {
                assert_eq!(scenariusz.as_deref(), Some("-"));
            }
            inne => panic!("oczekiwano zrzutów, było: {inne:?}"),
        }
    }

    #[test]
    fn zapis_bez_katalogu_i_puste_wyjscie() {
        let t = Katalog::nowy();
        let cel = t.sciezka().join("brak").join("plik.html");
        let blad = zapisz_tekst_bez_katalogow(&cel, "treść").unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(std::io::Error::kind),
            Some(std::io::ErrorKind::NotFound)
        );
        assert!(!cel.exists());
        let blad = wynik_kadry_cjs::<Blad>(" \n\t").unwrap_err();
        assert!(matches!(blad, BladZ::Indeks(t) if t == "list index out of range"));
    }

    #[test]
    fn zrzuty_ios_same_robia_katalog_roboczy() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        let ios = kat.join("out/jakosc/ios");
        fs::create_dir_all(&ios).unwrap();
        fs::write(ios.join("jasny-start.png"), b"png").unwrap();
        fs::write(ios.join("jasny-oferta.png"), b"png").unwrap();
        let scenariusz = kat.join("out/sklep/zrzuty.yaml");
        fs::create_dir_all(scenariusz.parent().unwrap()).unwrap();
        fs::write(&scenariusz, "kadry: []\n").unwrap();
        let mut z = ZaleznosciTest::nowe(&t);
        z.yaml = jarvo_fundament::json::loads(r#"{"kadry":[{"trasa":"/"},{"trasa":"/oferta"}]}"#).unwrap();
        let mut nic = || Ok(());
        // nie ma kadry.cjs, więc pada dopiero sam render
        zrzuty(&mut z, &kat, "ios", Some(&scenariusz), &mut nic).unwrap_err();
        assert!(kat.join("out/sklep/.robocze/ios-6.9-02.html").is_file());
    }

    #[test]
    fn kadry_podmienia_dopiero_udany_render() {
        let t = Katalog::nowy();
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        let ios = kat.join("out/jakosc/ios");
        let sklep = kat.join("out/sklep");
        let kadry = sklep.join("apple/pl-PL/ios-6.9");
        fs::create_dir_all(&ios).unwrap();
        fs::create_dir_all(sklep.join(".robocze")).unwrap();
        fs::create_dir_all(&kadry).unwrap();
        fs::write(ios.join("jasny-start.png"), b"png").unwrap();
        fs::write(ios.join("jasny-oferta.png"), b"png").unwrap();
        fs::write(sklep.join("zrzuty.yaml"), "kadry: []\n").unwrap();
        fs::write(kadry.join("01.png"), b"gotowy").unwrap();
        fs::write(kadry.join("03.png"), b"gotowy").unwrap();
        let mut z = ZaleznosciTest::nowe(&t);
        z.yaml = jarvo_fundament::json::loads(r#"{"kadry":[{"trasa":"/"},{"trasa":"/oferta"}]}"#).unwrap();
        let mut nic = || Ok(());
        // nie ma kadry.cjs: render pada
        zrzuty(&mut z, &kat, "ios", None, &mut nic).unwrap_err();
        assert_eq!(fs::read(kadry.join("01.png")).unwrap(), b"gotowy");
        assert_eq!(fs::read(kadry.join("03.png")).unwrap(), b"gotowy");
        if jarvo_fundament::przenosne::program(std::ffi::OsStr::new("node"), None).is_none() {
            return;
        }
        fs::write(
            t.sciezka().join("kadry.cjs"),
            "const fs=require('fs'),path=require('path');\
             const z=JSON.parse(fs.readFileSync(process.argv[2],'utf8'));\
             for(const k of z){fs.mkdirSync(path.dirname(k.out),{recursive:true});fs.writeFileSync(k.out,'nowy');}\
             console.log(JSON.stringify(z.map(k=>({out:k.out,ok:true}))));",
        )
        .unwrap();
        let meta = zrzuty(&mut z, &kat, "ios", None, &mut nic).unwrap();
        assert_eq!(fs::read(kadry.join("01.png")).unwrap(), b"nowy");
        assert!(!kadry.join("03.png").exists(), "stary kadr nie zostaje obok nowych");
        assert_eq!(
            meta["pliki"],
            jarvo_fundament::json::loads(
                r#"["out/sklep/apple/pl-PL/ios-6.9/01.png","out/sklep/apple/pl-PL/ios-6.9/02.png"]"#
            )
            .unwrap()
        );
    }

    #[test]
    fn pomoc_i_bledy_cli() {
        assert_eq!(
            usage_zrzuty("jarvo skrypt pakiet"),
            "usage: jarvo skrypt pakiet zrzuty [-h] [--zrodlo {web,android,ios}]\n                                  [--scenariusz SCENARIUSZ]\n                                  app\n"
        );
        assert_eq!(
            pomoc_pod("jarvo skrypt pakiet", "szkic"),
            "usage: jarvo skrypt pakiet szkic [-h] [--nadpisz] app\n\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n  --nadpisz\n"
        );
        assert_eq!(
            pomoc_pod("jarvo skrypt pakiet", "grafiki"),
            "usage: jarvo skrypt pakiet grafiki [-h] app\n\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n"
        );
        let t = Katalog::nowy();
        let mut z = ZaleznosciTest::nowe(&t);
        let mut nic = || Ok(());
        let r = main(&mut z, "jarvo skrypt pakiet", &["--help".into()], &mut nic).unwrap();
        assert!(matches!(r, WynikMain::Wyjscie(0)));
        assert!(
            z.pisz[0]
                .0
                .starts_with("usage: jarvo skrypt pakiet [-h] {szkic,grafiki,zrzuty} ...\n\n")
        );
        assert!(z.pisz[0].0.contains(DOKUMENTACJA));
        z.pisz.clear();
        let r = main(&mut z, "jarvo skrypt pakiet", &["szkic".into()], &mut nic).unwrap();
        assert!(matches!(r, WynikMain::Wyjscie(2)));
        assert_eq!(
            z.pisz[0],
            (
                "usage: jarvo skrypt pakiet szkic [-h] [--nadpisz] app\njarvo skrypt pakiet szkic: error: the following arguments are required: app\n".into(),
                true
            )
        );
        z.pisz.clear();
        let r = main(
            &mut z,
            "jarvo skrypt pakiet",
            &["zrzuty".into(), "x".into(), "--zrodlo".into(), "zle".into()],
            &mut nic,
        )
        .unwrap();
        assert!(matches!(r, WynikMain::Wyjscie(2)));
        assert!(
            z.pisz[0]
                .0
                .contains("argument --zrodlo: invalid choice: 'zle' (choose from 'web', 'android', 'ios')")
        );
        let kat = t.sciezka().join("app");
        aplikacja(&kat, "");
        z.pisz.clear();
        let r = main(
            &mut z,
            "jarvo skrypt pakiet",
            &["szkic".into(), kat.to_string_lossy().into_owned()],
            &mut nic,
        )
        .unwrap();
        assert!(matches!(r, WynikMain::Kod(0)));
        assert!(z.pisz.iter().any(|(t, b)| !b && t.contains("\"pliki\"")));
        z.pisz.clear();
        let r = main(&mut z, "jarvo skrypt pakiet", &["x".into()], &mut nic).unwrap();
        assert!(matches!(r, WynikMain::Wyjscie(2)));
        assert!(
            z.pisz[0]
                .0
                .contains("invalid choice: 'x' (choose from 'szkic', 'grafiki', 'zrzuty')")
        );
    }
}
