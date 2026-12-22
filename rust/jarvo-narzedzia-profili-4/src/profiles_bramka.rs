//! Bramka aplikacji: jeden werdykt z kontroli kodu, zrzutów, testów wrogich (web, Android, iOS) i oceny rubryką
//! (`profiles/jarvo-mobile/scripts/bramka.py`).
//!
//! Logika bez Pythona: ocena rubryki i werdykt (`out/jakosc/werdykt-runda-N.json`, `WERDYKT.md`), warstwa web na
//! eksporcie `dist-web` (serwer SPA z `aplikacja.py` i `wrogie.cjs` przez node) oraz polecenie CLI. Czekanie na proces
//! jest przerywalne sygnałem Pythona przez parametr `przerwanie`.

use std::borrow::Cow;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, wzgledna, zlacz, zlacz_wiele};
use jarvo_fundament::system;

/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub const OPIS: &str = r#"Bramka aplikacji: jeden werdykt z kontroli kodu, zrzutów, testów wrogich (web, Android, iOS) i oceny rubryką.

    bramka.py wrogie <app> [--trasy / /wiecej …]          # warstwa web: eksport już zrobiony przez `aplikacja.py podglad`
    bramka.py ocena-szablon > <app>/out/jakosc/ocena-runda-1.json
    bramka.py werdykt <app> --runda N --ocena <app>/out/jakosc/ocena-runda-N.json [--json]

Źródła (z katalogu aplikacji): `out/jakosc/sprawdz.json` (aplikacja.py sprawdz), `out/zrzuty/zrzuty.json`
(aplikacja.py podglad), `out/jakosc/wrogie/wrogie.json` (warstwa web), opcjonalnie `out/jakosc/wrogie-android/wrogie.json`
(urzadzenie.py wrogie) i `out/jakosc/ios/wynik.json` (ios_ci.py). Ocena rubryką (10 osi, references/rubryka.md) to JSON
od agenta: każda oś zaliczona albo różnica z dowodem i najmniejszą poprawką.

Punkty: start 100; różnica na osiach 1–5 −8, na osiach 6–10 −5; każdy problem blokujący (kontrola kodu, test wrogi
`blad`, poważny błąd axe, błąd konsoli) −15. `BLOCK` zawsze przy: awarii na urządzeniu, sekrecie w kodzie, braku zrzutów,
4. rundzie. `PASS` od 90 bez blokad. `not_run` to brak pomiaru: werdykt go wypisuje, nie liczy jako zaliczenie.
Wynik: `out/jakosc/werdykt-runda-N.json` i `WERDYKT.md`. Kod: 0 = PASS, 1 = REVISE, 2 = BLOCK.
"#;

/// Osie rubryki w kolejności oceny.
pub const OSIE: [(i64, &str); 10] = [
    (1, "Pierwsze 30 sekund"),
    (2, "Nawigacja wg platformy"),
    (3, "Kciuk i cele dotyku"),
    (4, "Tekst i duża czcionka"),
    (5, "Stany ekranów"),
    (6, "Formularze i klawiatura"),
    (7, "Tryb ciemny i kontrast"),
    (8, "Ruch i płynność"),
    (9, "Uprawnienia i zaufanie"),
    (10, "Marka i dopracowanie"),
];

/// Najwyższa dozwolona runda poprawek.
pub const MAKS_RUND: i64 = 3;

/// Domyślne trasy testów wrogich warstwy web.
pub const TRASY_DOMYSLNE: [&str; 4] = ["/", "/wiecej", "/kontakt", "/prywatnosc"];

static PREFIKS_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"src="(/[^"/]+)/_expo/"#).expect("poprawny wzór"));

/// Błąd operacji bramki: błąd rdzenia, przekroczenie czasu procesu, przerwanie sygnałem albo błąd wywołania Pythona
/// (wiązanie podnosi zapamiętany wyjątek).
#[derive(Debug)]
pub enum BladBramki {
    Rdzen(Blad),
    Timeout { cmd: Vec<String>, timeout: i64 },
    Przerwanie(io::Error),
    Python,
}

impl From<Blad> for BladBramki {
    fn from(blad: Blad) -> Self {
        BladBramki::Rdzen(blad)
    }
}

/// Uruchomiony serwer SPA z `aplikacja.py`; zamykany w `finally` po procesie `wrogie.cjs`.
pub trait SerwerSpa {
    fn zamknij(&mut self) -> Result<(), BladBramki>;
}

/// Zależność modułu od sąsiada `aplikacja.py`: serwer SPA dla eksportu `dist-web`.
pub trait Zaleznosci {
    type Serwer: SerwerSpa;
    /// Przygotowanie zależności przed sprawdzeniem eksportu (w Pythonie `import aplikacja` na początku funkcji).
    fn przygotuj(&mut self) -> Result<(), BladBramki> {
        Ok(())
    }
    fn serwer_spa(&mut self, katalog: &Path, prefiks: &str) -> Result<(Self::Serwer, u16), BladBramki>;
}

fn posix_path(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) { s.replace('\\', "/") } else { s }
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

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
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

fn wczytaj_json_opt(p: &Path) -> Option<Value> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).ok()?;
    parsuj_json(&tekst).ok()
}

fn wczytaj_json_strict(p: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)?;
    parsuj_json(&tekst)
}

fn zapisz_tekst(p: &Path, tekst: &str) -> Result<(), Blad> {
    #[cfg(unix)]
    let tryb = {
        use std::os::unix::fs::PermissionsExt;
        fs::metadata(p).ok().map(|m| m.permissions().mode() & 0o777)
    };
    #[cfg(not(unix))]
    let tryb: Option<u32> = None;
    let tresc = if cfg!(windows) {
        Cow::Owned(tekst.replace('\n', "\r\n"))
    } else {
        Cow::Borrowed(tekst)
    };
    przenosne::zapisz_tekst(p, &tresc, tryb)
}

fn element<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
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

fn pobierz<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn lista(v: &Value) -> Result<&[Value], Blad> {
    match v {
        Value::Array(lista) => Ok(lista),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn prawdziwa_opt(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

fn liczba_rowna(v: &Value, n: i64) -> bool {
    match v {
        Value::Number(liczba) => liczba.as_i64() == Some(n) || liczba.as_f64() == Some(n as f64),
        Value::Bool(b) => i64::from(*b) == n,
        _ => false,
    }
}

fn znajdz_osie(osie: &[Value], n: i64) -> Result<Option<&Value>, Blad> {
    let mut wynik = None;
    for o in osie {
        if pobierz(o, "os")?.is_some_and(|v| liczba_rowna(v, n)) {
            wynik = Some(o);
        }
    }
    Ok(wynik)
}

fn napis(v: &Value) -> Result<&str, Blad> {
    match v {
        Value::String(s) => Ok(s),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str instance, {} found", typ_pythona(inne)),
        )),
    }
}

fn ogon(s: &str, max: usize) -> String {
    let ile = s.chars().count();
    if ile <= max {
        s.to_owned()
    } else {
        s.chars().skip(ile - max).collect()
    }
}

fn wyodrebnij_prefiks(html: &str) -> String {
    PREFIKS_RE
        .captures(html)
        .and_then(|c| c.get(1))
        .map_or_else(String::new, |m| m.as_str().to_owned())
}

/// Szablon oceny rubryką z pustymi dowodami i różnicami.
pub fn ocena_szablon() -> Value {
    let osie: Vec<Value> = OSIE
        .iter()
        .map(|(n, nazwa)| {
            let mut m = Map::new();
            m.insert("os".to_owned(), Value::from(*n));
            m.insert("nazwa".to_owned(), Value::String((*nazwa).to_owned()));
            m.insert("zaliczona".to_owned(), Value::Null);
            m.insert("dowod".to_owned(), Value::String(String::new()));
            m.insert("roznica".to_owned(), Value::String(String::new()));
            m.insert("poprawka".to_owned(), Value::String(String::new()));
            Value::Object(m)
        })
        .collect();
    let mut m = Map::new();
    m.insert("runda".to_owned(), Value::from(1));
    m.insert("osie".to_owned(), Value::Array(osie));
    Value::Object(m)
}

/// Werdykt rundy z kontroli kodu, zrzutów, testów wrogich i oceny rubryką (10 osi).
pub fn werdykt(app: &Path, runda: i64, ocena: &Value) -> Result<Value, Blad> {
    let jak = zlacz_wiele(app, &["out", "jakosc"]);
    let mut blokady: Vec<String> = Vec::new();
    let mut problemy: Vec<String> = Vec::new();
    let mut niezmierzone: Vec<String> = Vec::new();
    let mut roznice: Vec<Value> = Vec::new();
    let mut punkty: i64 = 100;

    let spr = wczytaj_json_opt(&zlacz(&jak, "sprawdz.json"));
    let spr = spr.as_ref().filter(|v| prawdziwa(v));
    if let Some(spr) = spr {
        let kontrole = match pobierz(spr, "kontrole")? {
            Some(v) => lista(v)?,
            None => &[],
        };
        for k in kontrole {
            if !pobierz(k, "ok")?.is_some_and(prawdziwa) {
                let id = element(k, "id")?;
                let opis = element(k, "opis")?;
                if matches!(id, Value::String(s) if s == "J-SEKRET" || s == "J-PUBLIC") {
                    blokady.push(format!("sekret w kodzie aplikacji: {}", tekst_pythona(opis)));
                } else {
                    problemy.push(format!("kontrola {}: {}", tekst_pythona(id), tekst_pythona(opis)));
                }
            }
        }
    } else {
        problemy.push("brak out/jakosc/sprawdz.json (aplikacja.py sprawdz)".to_owned());
    }

    let zr = wczytaj_json_opt(&zlacz_wiele(app, &["out", "zrzuty", "zrzuty.json"]));
    let zr = zr.as_ref().filter(|v| prawdziwa(v));
    let zrzuty_ok = match zr {
        Some(v) => pobierz(v, "wyniki")?.is_some_and(prawdziwa),
        None => false,
    };
    if !zrzuty_ok {
        blokady.push("brak zrzutów (aplikacja.py podglad): ocena bez zrzutów nie istnieje".to_owned());
    } else if let Some(zr) = zr {
        if pobierz(zr, "bledy_lacznie")?.is_some_and(prawdziwa) {
            let wartosc = element(zr, "bledy_lacznie")?;
            problemy.push(format!(
                "zrzuty: {} błędów konsoli, przewijania albo pustych ekranów",
                tekst_pythona(wartosc)
            ));
        }
        if pobierz(zr, "axe_powazne")?.is_some_and(prawdziwa) {
            let wartosc = element(zr, "axe_powazne")?;
            problemy.push(format!(
                "zrzuty: {} poważnych błędów dostępności (axe)",
                tekst_pythona(wartosc)
            ));
        }
    }

    let warstwy = [
        ("web", zlacz_wiele(&jak, &["wrogie", "wrogie.json"])),
        ("android", zlacz_wiele(&jak, &["wrogie-android", "wrogie.json"])),
        ("ios", zlacz_wiele(&jak, &["ios", "wynik.json"])),
    ];
    let mut zmierzone: Vec<String> = Vec::new();
    for (warstwa, plik) in warstwy {
        let dane = wczytaj_json_opt(&plik);
        let Some(dane) = dane.as_ref().filter(|v| prawdziwa(v)) else {
            let rel = wzgledna(&plik, app)?;
            niezmierzone.push(format!("warstwa {warstwa}: brak wyników ({})", posix_path(&rel)));
            continue;
        };
        zmierzone.push(warstwa.to_owned());
        let wyniki = match pobierz(dane, "wyniki")? {
            Some(v) => lista(v)?,
            None => &[],
        };
        for w in wyniki {
            let status = element(w, "status")?;
            if matches!(status, Value::String(s) if s == "blad") {
                let id = element(w, "id")?;
                let dlaczego = element(w, "dlaczego")?;
                let awaria = warstwa != "web"
                    && pobierz(w, "dlaczego")?
                        .and_then(|v| v.as_str())
                        .is_some_and(|s| s.contains("awaria"));
                if awaria {
                    blokady.push(format!("{warstwa}/{}: {}", tekst_pythona(id), tekst_pythona(dlaczego)));
                } else {
                    problemy.push(format!("{warstwa}/{}: {}", tekst_pythona(id), tekst_pythona(dlaczego)));
                }
            } else if matches!(status, Value::String(s) if s == "not_run") {
                let id = element(w, "id")?;
                let dlaczego = pobierz(w, "dlaczego")?
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new()));
                niezmierzone.push(format!("{warstwa}/{}: {}", tekst_pythona(id), tekst_pythona(&dlaczego)));
            }
        }
    }
    if !zmierzone.iter().any(|w| w == "web") {
        problemy.push("brak testów wrogich warstwy web (bramka.py wrogie)".to_owned());
    }

    let osie_v = match pobierz(ocena, "osie")? {
        Some(v) => lista(v)?,
        None => &[],
    };
    for (n, nazwa) in OSIE {
        let Some(o) = znajdz_osie(osie_v, n)? else {
            problemy.push(format!("oś {n} ({nazwa}) bez oceny"));
            continue;
        };
        let zaliczona = pobierz(o, "zaliczona")?;
        if zaliczona.is_none() || matches!(zaliczona, Some(Value::Null)) {
            problemy.push(format!("oś {n} ({nazwa}) bez oceny"));
            continue;
        }
        if !prawdziwa_opt(pobierz(o, "dowod")?) {
            problemy.push(format!("oś {n} ({nazwa}) bez dowodu (który zrzut, co widać)"));
        }
        if !prawdziwa(element(o, "zaliczona")?) {
            punkty -= if n <= 5 { 8 } else { 5 };
            let mut r = Map::new();
            r.insert("os".to_owned(), Value::String(format!("{n}. {nazwa}")));
            r.insert(
                "roznica".to_owned(),
                pobierz(o, "roznica")?
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new())),
            );
            r.insert(
                "poprawka".to_owned(),
                pobierz(o, "poprawka")?
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new())),
            );
            r.insert(
                "dowod".to_owned(),
                pobierz(o, "dowod")?
                    .cloned()
                    .unwrap_or_else(|| Value::String(String::new())),
            );
            roznice.push(Value::Object(r));
            if !prawdziwa_opt(pobierz(o, "poprawka")?) {
                problemy.push(format!("oś {n}: różnica bez najmniejszej poprawki"));
            }
        }
    }
    punkty -= 15 * i64::try_from(problemy.len()).unwrap_or(i64::MAX);
    punkty = punkty.max(0);
    if runda > MAKS_RUND {
        blokady.push(format!(
            "runda {runda} > {MAKS_RUND}: oddaj z ostatnim werdyktem i listą niezamkniętych różnic"
        ));
    }
    let stan = if !blokady.is_empty() {
        "BLOCK"
    } else if punkty >= 90 && problemy.is_empty() {
        "PASS"
    } else {
        "REVISE"
    };
    let mut m = Map::new();
    m.insert("runda".to_owned(), Value::from(runda));
    m.insert("wynik".to_owned(), Value::from(punkty));
    m.insert("werdykt".to_owned(), Value::String(stan.to_owned()));
    m.insert(
        "blokady".to_owned(),
        Value::Array(blokady.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "problemy".to_owned(),
        Value::Array(problemy.into_iter().map(Value::String).collect()),
    );
    m.insert("roznice".to_owned(), Value::Array(roznice));
    m.insert(
        "niezmierzone".to_owned(),
        Value::Array(niezmierzone.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "warstwy".to_owned(),
        Value::Array(zmierzone.into_iter().map(Value::String).collect()),
    );
    m.insert(
        "zrzuty".to_owned(),
        Value::String(posix_path(&zlacz_wiele(app, &["out", "zrzuty"]))),
    );
    Ok(Value::Object(m))
}

/// Markdown werdyktu (`WERDYKT.md`).
pub fn werdykt_md(w: &Value) -> Result<String, Blad> {
    let runda = element(w, "runda")?;
    let werdykt = element(w, "werdykt")?;
    let wynik = element(w, "wynik")?;
    let warstwy_v = element(w, "warstwy")?;
    let warstwy = lista(warstwy_v)?;
    let warstwy_tekst = if warstwy.is_empty() {
        "brak".to_owned()
    } else {
        warstwy.iter().map(napis).collect::<Result<Vec<_>, _>>()?.join(", ")
    };
    let mut l: Vec<String> = vec![
        format!("# Bramka aplikacji: runda {}", tekst_pythona(runda)),
        String::new(),
        format!(
            "**{}** · wynik {}/100 · warstwy: {}",
            tekst_pythona(werdykt),
            tekst_pythona(wynik),
            warstwy_tekst
        ),
        String::new(),
    ];
    for (tytul, klucz) in [("Blokady", "blokady"), ("Problemy (−15 każdy)", "problemy")] {
        let wartosc = element(w, klucz)?;
        if prawdziwa(wartosc) {
            l.push(format!("## {tytul}"));
            for x in lista(wartosc)? {
                l.push(format!("- {}", tekst_pythona(x)));
            }
            l.push(String::new());
        }
    }
    let roznice = element(w, "roznice")?;
    if prawdziwa(roznice) {
        l.push("## Różnice z rubryki".to_owned());
        l.push(String::new());
        l.push("| Oś | Różnica | Najmniejsza poprawka | Dowód |".to_owned());
        l.push("|---|---|---|---|".to_owned());
        for r in lista(roznice)? {
            let os = element(r, "os")?;
            let roznica = element(r, "roznica")?;
            let poprawka = element(r, "poprawka")?;
            let dowod = element(r, "dowod")?;
            l.push(format!(
                "| {} | {} | {} | {} |",
                tekst_pythona(os),
                tekst_pythona(roznica),
                tekst_pythona(poprawka),
                tekst_pythona(dowod)
            ));
        }
        l.push(String::new());
    }
    let niezmierzone = element(w, "niezmierzone")?;
    if prawdziwa(niezmierzone) {
        l.push("## Niezmierzone (to nie jest zaliczenie)".to_owned());
        for x in lista(niezmierzone)? {
            l.push(format!("- {}", tekst_pythona(x)));
        }
        l.push(String::new());
    }
    Ok(l.join("\n"))
}

struct WynikProcesu {
    kod: i32,
    stdout: String,
    stderr: String,
}

fn uruchom_proces(argv: &[String], przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<WynikProcesu, BladBramki> {
    let mut cmd = Command::new(&argv[0]);
    cmd.args(&argv[1..]);
    let wynik = proces::wynik::<io::Error>(
        &mut cmd,
        Duration::from_secs(900),
        false,
        None,
        przerwanie,
        &mut proces::spij,
    );
    match wynik {
        Ok(Ok(Some(out))) => Ok(WynikProcesu {
            kod: proces::kod(out.status),
            stdout: proces::tekst(&out.stdout),
            stderr: proces::tekst(&out.stderr),
        }),
        Ok(Ok(None)) => Err(BladBramki::Timeout {
            cmd: argv.to_vec(),
            timeout: 900,
        }),
        Ok(Err(e)) => Err(BladBramki::Rdzen(Blad::systemu(e, Path::new(&argv[0])))),
        Err(e) => Err(BladBramki::Przerwanie(e)),
    }
}

/// `Path(__file__).resolve().parent` dla pliku skryptu (dowiązania rozwiązane).
pub fn katalog_skryptu(plik_skryptu: &Path) -> Result<PathBuf, Blad> {
    let real = system::realpath(plik_skryptu.as_os_str()).map_err(|e| Blad::systemu(e, plik_skryptu))?;
    let real = system::pathlib(real.as_os_str());
    Ok(rodzic_pathlib(&real))
}

fn argv_wrogie(
    port: u16,
    prefiks: &str,
    out: &Path,
    trasy: &[String],
    plik_skryptu: &Path,
) -> Result<Vec<String>, Blad> {
    let katalog = katalog_skryptu(plik_skryptu)?;
    Ok(vec![
        "node".to_owned(),
        tekst_sciezki(&zlacz(&katalog, "wrogie.cjs")),
        format!("http://127.0.0.1:{port}{prefiks}"),
        tekst_sciezki(out),
        "--trasy".to_owned(),
        trasy.join(","),
    ])
}

/// Warstwa web na eksporcie z `dist-web` (serwer zrzutów z `aplikacja.py`, bez HQ).
pub fn wrogie_web<Z: Zaleznosci>(
    app: &Path,
    trasy: &[String],
    plik_skryptu: &Path,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladBramki> {
    z.przygotuj()?;
    let dist = zlacz_wiele(app, &["dist-web"]);
    if !zlacz(&dist, "index.html").exists() {
        return Err(BladBramki::Rdzen(Blad::komunikat(
            Rodzaj::SystemExit,
            "brak dist-web: najpierw `aplikacja.py podglad` (eksport)",
        )));
    }
    let dane = przenosne::czytaj(&zlacz(&dist, "index.html"), 10)?;
    let html = String::from_utf8_lossy(&dane);
    let html = przenosne::nowe_linie(&html);
    let prefiks = wyodrebnij_prefiks(&html);
    let (mut serwer, port) = z.serwer_spa(&dist, &prefiks)?;
    let out = zlacz_wiele(app, &["out", "jakosc", "wrogie"]);
    let proces = match argv_wrogie(port, &prefiks, &out, trasy, plik_skryptu) {
        Ok(argv) => uruchom_proces(&argv, przerwanie),
        Err(e) => Err(e.into()),
    };
    let zamkniecie = serwer.zamknij();
    match (proces, zamkniecie) {
        (_, Err(e)) => Err(e),
        (Err(e), Ok(())) => Err(e),
        (Ok(r), Ok(())) => {
            let plik = zlacz(&out, "wrogie.json");
            if !(r.kod == 0 || r.kod == 1) || !plik.exists() {
                let polaczone = format!("{}{}", r.stdout, r.stderr);
                return Err(BladBramki::Rdzen(Blad::komunikat(
                    Rodzaj::SystemExit,
                    format!("wrogie.cjs: {}", ogon(&polaczone, 1200)),
                )));
            }
            Ok(wczytaj_json_strict(&plik)?)
        }
    }
}

// ------------------------------------------------------------------ CLI (argparse)

fn linie_uzycia(poczatek: &str, opt: &[&str], pos: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let indent_dl = indent.chars().count();
    let kontynuacja = " ".repeat(indent_dl.saturating_sub(1));
    let mut linia = poczatek.to_owned();
    let mut dlugosc = linia.chars().count();
    for czesc in opt {
        let dl = czesc.chars().count();
        if dlugosc + 1 + dl > szerokosc {
            linie.push(linia);
            linia = kontynuacja.clone();
            dlugosc = indent_dl.saturating_sub(1);
        }
        linia.push(' ');
        linia.push_str(czesc);
        dlugosc += 1 + dl;
    }
    linie.push(linia);
    let mut linia_pos = kontynuacja;
    let mut dlugosc_pos = indent_dl.saturating_sub(1);
    let mut cos_pos = false;
    for czesc in pos {
        let dl = czesc.chars().count();
        if dlugosc_pos + 1 + dl > szerokosc && cos_pos {
            linie.push(linia_pos);
            linia_pos = " ".repeat(indent_dl.saturating_sub(1));
            dlugosc_pos = indent_dl.saturating_sub(1);
        }
        linia_pos.push(' ');
        linia_pos.push_str(czesc);
        dlugosc_pos += 1 + dl;
        cos_pos = true;
    }
    if !pos.is_empty() {
        linie.push(linia_pos);
    }
    linie
}

fn usage(prog: &str, polecenie: Option<&str>, opt: &[&str], pos: &[&str]) -> String {
    let nazwa = match polecenie {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    let prefix = "usage: ";
    let mut czesci = vec![nazwa.as_str()];
    czesci.extend_from_slice(opt);
    czesci.extend_from_slice(pos);
    let pelny = format!("{prefix}{}", czesci.join(" "));
    if pelny.chars().count() <= 78 {
        return pelny;
    }
    let dl_prog = nazwa.chars().count();
    let indent = " ".repeat(prefix.len() + dl_prog + 1);
    let linie = if prefix.len() + dl_prog <= 58 {
        let mut linie = linie_uzycia(&format!("{prefix}{nazwa}"), opt, &[], &indent, 78);
        linie.extend(linie_uzycia(&indent, &[], pos, &indent, 78).into_iter().skip(1));
        linie
    } else {
        linie_uzycia(&format!("{prefix}{nazwa}"), opt, pos, &indent, 78)
    };
    linie.join("\n")
}

fn usage_glowne(prog: &str) -> String {
    usage(prog, None, &["[-h]"], &["{wrogie,ocena-szablon,werdykt} ..."])
}

fn usage_polecenia(prog: &str, polecenie: &str) -> String {
    match polecenie {
        "wrogie" => usage(prog, Some("wrogie"), &["[-h]", "[--trasy [TRASY ...]]"], &["app"]),
        "ocena-szablon" => usage(prog, Some("ocena-szablon"), &["[-h]"], &[]),
        _ => usage(
            prog,
            Some("werdykt"),
            &["[-h]", "--runda RUNDA", "--ocena OCENA", "[--json]"],
            &["app"],
        ),
    }
}

fn help_glowne(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS}\npositional arguments:\n  {{wrogie,ocena-szablon,werdykt}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        usage_glowne(prog)
    )
}

fn help_polecenia(prog: &str, polecenie: &str) -> String {
    match polecenie {
        "wrogie" => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help           show this help message and exit\n  --trasy [TRASY ...]\n",
            usage_polecenia(prog, "wrogie")
        ),
        "ocena-szablon" => format!(
            "{}\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage_polecenia(prog, "ocena-szablon")
        ),
        _ => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help     show this help message and exit\n  --runda RUNDA\n  --ocena OCENA\n  --json\n",
            usage_polecenia(prog, "werdykt")
        ),
    }
}

fn blad_glowny(prog: &str, komunikat: &str) -> WynikParsowania {
    WynikParsowania::Blad(format!("{}\n{prog}: error: {komunikat}\n", usage_glowne(prog)))
}

fn blad_polecenia(prog: &str, polecenie: &str, komunikat: &str) -> WynikSub {
    WynikSub::Blad(format!(
        "{}\n{prog} {polecenie}: error: {komunikat}\n",
        usage_polecenia(prog, polecenie)
    ))
}

fn dopasuj_opcje<'a>(nazwa: &'a str, opcje: &[&'a str]) -> Result<Option<&'a str>, Vec<&'a str>> {
    if opcje.contains(&nazwa) {
        return Ok(Some(nazwa));
    }
    if !nazwa.starts_with("--") {
        return Ok(None);
    }
    let pasujace: Vec<&str> = opcje.iter().copied().filter(|o| o.starts_with(nazwa)).collect();
    match pasujace.len() {
        0 => Ok(None),
        1 => Ok(Some(pasujace[0])),
        _ => Err(pasujace),
    }
}

fn czy_wartosc_opcji(token: &str) -> bool {
    if !token.starts_with('-') || token == "-" {
        return true;
    }
    parsuj::<i64>(token).is_some() || token.parse::<f64>().is_ok()
}

fn wartosc_opcji(reszta: &[String], i: &mut usize, nazwa: &str, w_tej: Option<String>) -> Result<String, String> {
    if let Some(w) = w_tej {
        return Ok(w);
    }
    if *i + 1 >= reszta.len() || !czy_wartosc_opcji(&reszta[*i + 1]) {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    *i += 1;
    Ok(reszta[*i].clone())
}

/// Polecenie CLI po sparsowaniu.
#[derive(Debug, PartialEq, Eq)]
pub enum Polecenie {
    Wrogie {
        app: String,
        trasy: Vec<String>,
    },
    OcenaSzablon,
    Werdykt {
        app: String,
        runda: i64,
        ocena: String,
        json: bool,
    },
}

/// Wynik parsowania argumentów: polecenie, pomoc albo błąd argparse (kod 2).
#[derive(Debug, PartialEq, Eq)]
pub enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

enum WynikSub {
    Argumenty(Polecenie),
    Pomoc(String),
    Blad(String),
    Nadmiar(Vec<String>),
}

fn parsuj_wrogie(prog: &str, reszta: &[String]) -> WynikSub {
    let mut app: Option<String> = None;
    let mut trasy: Vec<String> = TRASY_DOMYSLNE.iter().map(|s| (*s).to_owned()).collect();
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0;
    let mut po_kresce = false;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (arg == "-h" || arg == "--help") {
            return WynikSub::Pomoc(help_polecenia(prog, "wrogie"));
        }
        if !po_kresce && arg.starts_with('-') && arg != "-" {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_opcje(nazwa, &["--help", "--trasy"]) {
                Ok(Some(o)) => o,
                Ok(None) => {
                    extras.push(arg.clone());
                    i += 1;
                    continue;
                }
                Err(pasujace) => {
                    return blad_polecenia(
                        prog,
                        "wrogie",
                        &format!("ambiguous option: {nazwa} could match {}", pasujace.join(", ")),
                    );
                }
            };
            match opcja {
                "--help" => {
                    if let Some(w) = w_tej {
                        return blad_polecenia(
                            prog,
                            "wrogie",
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        );
                    }
                    return WynikSub::Pomoc(help_polecenia(prog, "wrogie"));
                }
                _ => {
                    if let Some(w) = w_tej {
                        trasy = vec![w];
                    } else {
                        let mut lista = Vec::new();
                        while i + 1 < reszta.len() {
                            let nast = &reszta[i + 1];
                            if nast == "--" || (nast.starts_with('-') && nast != "-") {
                                break;
                            }
                            lista.push(nast.clone());
                            i += 1;
                        }
                        trasy = lista;
                    }
                }
            }
        } else if !po_kresce && arg.starts_with('-') && arg != "-" {
            extras.push(arg.clone());
        } else if app.is_none() {
            app = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return WynikSub::Nadmiar(extras);
    }
    let Some(app) = app else {
        return blad_polecenia(prog, "wrogie", "the following arguments are required: app");
    };
    WynikSub::Argumenty(Polecenie::Wrogie { app, trasy })
}

fn parsuj_ocena_szablon(prog: &str, reszta: &[String]) -> WynikSub {
    let mut extras: Vec<String> = Vec::new();
    let mut po_kresce = false;
    for arg in reszta {
        if !po_kresce && arg == "--" {
            po_kresce = true;
            continue;
        }
        if !po_kresce && (arg == "-h" || arg == "--help") {
            return WynikSub::Pomoc(help_polecenia(prog, "ocena-szablon"));
        }
        if !po_kresce && arg.starts_with('-') && arg != "-" {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            if let Ok(Some("--help")) = dopasuj_opcje(nazwa, &["--help"]) {
                if let Some(w) = w_tej {
                    return blad_polecenia(
                        prog,
                        "ocena-szablon",
                        &format!(
                            "argument -h/--help: ignored explicit argument {}",
                            system::repr_napisu(&w)
                        ),
                    );
                }
                return WynikSub::Pomoc(help_polecenia(prog, "ocena-szablon"));
            }
        }
        extras.push(arg.clone());
    }
    if !extras.is_empty() {
        return WynikSub::Nadmiar(extras);
    }
    WynikSub::Argumenty(Polecenie::OcenaSzablon)
}

fn parsuj_werdykt(prog: &str, reszta: &[String]) -> WynikSub {
    let mut app: Option<String> = None;
    let mut runda: Option<i64> = None;
    let mut ocena: Option<String> = None;
    let mut json = false;
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0;
    let mut po_kresce = false;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (arg == "-h" || arg == "--help") {
            return WynikSub::Pomoc(help_polecenia(prog, "werdykt"));
        }
        if !po_kresce && arg.starts_with('-') && arg != "-" {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            let opcja = match dopasuj_opcje(nazwa, &["--help", "--runda", "--ocena", "--json"]) {
                Ok(Some(o)) => o,
                Ok(None) => {
                    extras.push(arg.clone());
                    i += 1;
                    continue;
                }
                Err(pasujace) => {
                    return blad_polecenia(
                        prog,
                        "werdykt",
                        &format!("ambiguous option: {nazwa} could match {}", pasujace.join(", ")),
                    );
                }
            };
            match opcja {
                "--help" => {
                    if let Some(w) = w_tej {
                        return blad_polecenia(
                            prog,
                            "werdykt",
                            &format!(
                                "argument -h/--help: ignored explicit argument {}",
                                system::repr_napisu(&w)
                            ),
                        );
                    }
                    return WynikSub::Pomoc(help_polecenia(prog, "werdykt"));
                }
                "--runda" => match wartosc_opcji(reszta, &mut i, "--runda", w_tej) {
                    Ok(w) => match parsuj::<i64>(&w) {
                        Some(v) => runda = Some(v),
                        None => {
                            return blad_polecenia(
                                prog,
                                "werdykt",
                                &format!("argument --runda: invalid int value: {}", system::repr_napisu(&w)),
                            );
                        }
                    },
                    Err(e) => return blad_polecenia(prog, "werdykt", &e),
                },
                "--ocena" => match wartosc_opcji(reszta, &mut i, "--ocena", w_tej) {
                    Ok(w) => ocena = Some(w),
                    Err(e) => return blad_polecenia(prog, "werdykt", &e),
                },
                _ => {
                    if let Some(w) = w_tej {
                        return blad_polecenia(
                            prog,
                            "werdykt",
                            &format!("argument --json: ignored explicit argument {}", system::repr_napisu(&w)),
                        );
                    }
                    json = true;
                }
            }
        } else if !po_kresce && arg.starts_with('-') && arg != "-" {
            extras.push(arg.clone());
        } else if app.is_none() {
            app = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return WynikSub::Nadmiar(extras);
    }
    let mut braki = Vec::new();
    if app.is_none() {
        braki.push("app");
    }
    if runda.is_none() {
        braki.push("--runda");
    }
    if ocena.is_none() {
        braki.push("--ocena");
    }
    if !braki.is_empty() {
        return blad_polecenia(
            prog,
            "werdykt",
            &format!("the following arguments are required: {}", braki.join(", ")),
        );
    }
    WynikSub::Argumenty(Polecenie::Werdykt {
        app: app.unwrap_or_default(),
        runda: runda.unwrap_or_default(),
        ocena: ocena.unwrap_or_default(),
        json,
    })
}

fn parsuj_polecenie(prog: &str, polecenie: &str, reszta: &[String]) -> WynikSub {
    match polecenie {
        "wrogie" => parsuj_wrogie(prog, reszta),
        "ocena-szablon" => parsuj_ocena_szablon(prog, reszta),
        _ => parsuj_werdykt(prog, reszta),
    }
}

/// Parsowanie argumentów CLI jak `argparse` z oryginału.
pub fn parsuj_argumenty(argv: &[String], prog: &str) -> WynikParsowania {
    let mut i = 0usize;
    let mut cmd: Option<(String, usize)> = None;
    let mut nieznane: Vec<String> = Vec::new();
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if matches!(nastepny, "wrogie" | "ocena-szablon" | "werdykt") {
                    cmd = Some((nastepny.to_owned(), i + 1));
                } else {
                    return blad_glowny(
                        prog,
                        &format!(
                            "argument cmd: invalid choice: {} (choose from 'wrogie', 'ocena-szablon', 'werdykt')",
                            system::repr_napisu(nastepny)
                        ),
                    );
                }
            }
            break;
        }
        if !arg.starts_with('-') || arg == "-" {
            if matches!(arg.as_str(), "wrogie" | "ocena-szablon" | "werdykt") {
                cmd = Some((arg.clone(), i + 1));
            } else {
                return blad_glowny(
                    prog,
                    &format!(
                        "argument cmd: invalid choice: {} (choose from 'wrogie', 'ocena-szablon', 'werdykt')",
                        system::repr_napisu(arg)
                    ),
                );
            }
            break;
        }
        if arg == "-h" {
            return WynikParsowania::Pomoc(help_glowne(prog));
        }
        let (nazwa, w_tej) = match arg.split_once('=') {
            Some((n, w)) => (n, Some(w.to_owned())),
            None => (arg.as_str(), None),
        };
        if let Ok(Some("--help")) = dopasuj_opcje(nazwa, &["--help"]) {
            if let Some(w) = w_tej {
                return blad_glowny(
                    prog,
                    &format!(
                        "argument -h/--help: ignored explicit argument {}",
                        system::repr_napisu(&w)
                    ),
                );
            }
            return WynikParsowania::Pomoc(help_glowne(prog));
        }
        nieznane.push(arg.clone());
        i += 1;
    }
    let Some((nazwa, start)) = cmd else {
        return blad_glowny(prog, "the following arguments are required: cmd");
    };
    let reszta = &argv[start..];
    let wynik = parsuj_polecenie(prog, &nazwa, reszta);
    match wynik {
        WynikSub::Argumenty(a) => {
            if !nieznane.is_empty() {
                return blad_glowny(prog, &format!("unrecognized arguments: {}", nieznane.join(" ")));
            }
            WynikParsowania::Polecenie(a)
        }
        WynikSub::Pomoc(tekst) => WynikParsowania::Pomoc(tekst),
        WynikSub::Blad(tekst) => WynikParsowania::Blad(tekst),
        WynikSub::Nadmiar(mut extras) => {
            extras.extend(nieznane);
            blad_glowny(prog, &format!("unrecognized arguments: {}", extras.join(" ")))
        }
    }
}

/// Jedna linia wyjścia `main`: tekst i czy idzie na błąd standardowy.
#[derive(Debug, PartialEq, Eq)]
pub struct Wypis {
    pub tekst: String,
    pub blad: bool,
}

/// Wynik `main`: kod z wyjściem, wyjście argparse (`SystemExit`) albo nieprzechwycony błąd z wyjściem.
#[derive(Debug)]
pub enum WynikMain {
    Kod { kod: i32, wyjscia: Vec<Wypis> },
    Wyjscie { kod: i32, tekst: String, blad: bool },
    Blad { wyjscia: Vec<Wypis>, blad: BladBramki },
}

fn rozwiaz_sciezke(app: &str) -> Result<PathBuf, BladBramki> {
    let real =
        system::realpath(std::ffi::OsStr::new(app)).map_err(|e| BladBramki::Rdzen(Blad::systemu(e, Path::new(app))))?;
    Ok(system::pathlib(real.as_os_str()))
}

fn any_status_blad(r: &Value) -> Result<bool, Blad> {
    let wyniki = element(r, "wyniki")?;
    for w in lista(wyniki)? {
        if matches!(element(w, "status")?, Value::String(s) if s == "blad") {
            return Ok(true);
        }
    }
    Ok(false)
}

/// Główne wejście CLI: `main(argv=None)` z oryginału.
pub fn main<Z: Zaleznosci>(
    argv: &[String],
    prog: &str,
    plik_skryptu: &Path,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladBramki> {
    let polecenie = match parsuj_argumenty(argv, prog) {
        WynikParsowania::Polecenie(p) => p,
        WynikParsowania::Pomoc(tekst) => {
            return Ok(WynikMain::Wyjscie {
                kod: 0,
                tekst,
                blad: false,
            });
        }
        WynikParsowania::Blad(tekst) => {
            return Ok(WynikMain::Wyjscie {
                kod: 2,
                tekst,
                blad: true,
            });
        }
    };
    match polecenie {
        Polecenie::OcenaSzablon => Ok(WynikMain::Kod {
            kod: 0,
            wyjscia: vec![Wypis {
                tekst: dumps(&ocena_szablon(), false, false, Some(2)),
                blad: false,
            }],
        }),
        Polecenie::Wrogie { app, trasy } => {
            let app = rozwiaz_sciezke(&app)?;
            let r = wrogie_web(&app, &trasy, plik_skryptu, z, przerwanie)?;
            let podsumowanie = element(&r, "podsumowanie")?;
            let wyjscia = vec![Wypis {
                tekst: tekst_pythona(podsumowanie),
                blad: false,
            }];
            match any_status_blad(&r) {
                Ok(blad) => Ok(WynikMain::Kod {
                    kod: if blad { 1 } else { 0 },
                    wyjscia,
                }),
                Err(e) => Ok(WynikMain::Blad {
                    wyjscia,
                    blad: BladBramki::Rdzen(e),
                }),
            }
        }
        Polecenie::Werdykt {
            app,
            runda,
            ocena,
            json,
        } => {
            let app = rozwiaz_sciezke(&app)?;
            let ocena_tekst = przenosne::czytaj_tekst(Path::new(&ocena), Kodowanie::Utf8, 10)?;
            let ocena_v = parsuj_json(&ocena_tekst)?;
            let wynik = werdykt(&app, runda, &ocena_v)?;
            let jak = zlacz_wiele(&app, &["out", "jakosc"]);
            fs::create_dir_all(&jak).map_err(|e| Blad::systemu(e, &jak))?;
            let json_tekst = dumps(&wynik, false, false, Some(2));
            let md_tekst = werdykt_md(&wynik)?;
            zapisz_tekst(&zlacz(&jak, &format!("werdykt-runda-{runda}.json")), &json_tekst)?;
            zapisz_tekst(&zlacz(&jak, "WERDYKT.md"), &md_tekst)?;
            let wyjscia = vec![Wypis {
                tekst: if json { json_tekst } else { md_tekst },
                blad: false,
            }];
            let stan = element(&wynik, "werdykt")?;
            let kod = match stan {
                Value::String(s) if s == "PASS" => 0,
                Value::String(s) if s == "REVISE" => 1,
                Value::String(s) if s == "BLOCK" => 2,
                _ => {
                    return Ok(WynikMain::Blad {
                        wyjscia,
                        blad: BladBramki::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, tekst_pythona(stan))),
                    });
                }
            };
            Ok(WynikMain::Kod { kod, wyjscia })
        }
    }
}

#[cfg(test)]
mod testy {
    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn zapisz(p: &Path, tresc: &str) {
        if let Some(kat) = p.parent() {
            fs::create_dir_all(kat).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    #[test]
    fn szablon_ma_dziesiec_osi_i_kolejnosc_kluczy() {
        let szablon = ocena_szablon();
        let tekst = dumps(&szablon, false, false, None);
        assert!(tekst.starts_with(
            "{\"runda\": 1, \"osie\": [{\"os\": 1, \"nazwa\": \"Pierwsze 30 sekund\", \"zaliczona\": null, \"dowod\": \"\", \"roznica\": \"\", \"poprawka\": \"\"}"
        ));
        assert_eq!(lista(element(&szablon, "osie").unwrap()).unwrap().len(), 10);
    }

    #[test]
    fn werdykt_zly_json_braki_i_zaokraglenie_do_zera() {
        let t = Katalog::nowy();
        zapisz(&t.sciezka().join("out/jakosc/sprawdz.json"), "{zly json");
        let w = werdykt(t.sciezka(), 4, &json!({"osie": []})).unwrap();
        assert_eq!(element(&w, "werdykt").unwrap(), &json!("BLOCK"));
        assert_eq!(element(&w, "wynik").unwrap(), &json!(0));
        assert_eq!(element(&w, "warstwy").unwrap(), &json!([]));
        let blokady = lista(element(&w, "blokady").unwrap()).unwrap();
        assert!(blokady.iter().any(|x| tekst_pythona(x).contains("brak zrzutów")));
        assert!(blokady.iter().any(|x| tekst_pythona(x).contains("runda 4 > 3")));
        let problemy = lista(element(&w, "problemy").unwrap()).unwrap();
        assert!(
            problemy
                .iter()
                .any(|x| tekst_pythona(x).contains("brak out/jakosc/sprawdz.json"))
        );
        assert_eq!(
            problemy
                .iter()
                .filter(|x| tekst_pythona(x).contains("bez oceny"))
                .count(),
            10
        );
        let niezmierzone = lista(element(&w, "niezmierzone").unwrap()).unwrap();
        assert_eq!(niezmierzone.len(), 3);
        assert_eq!(
            tekst_pythona(&niezmierzone[0]),
            "warstwa web: brak wyników (out/jakosc/wrogie/wrogie.json)"
        );
    }

    #[test]
    fn json_plik_zwraca_none_dla_bledow() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("dane.json");
        assert!(wczytaj_json_opt(&p).is_none());
        fs::write(&p, b"\xff\xfe").unwrap();
        assert!(wczytaj_json_opt(&p).is_none());
        fs::write(&p, "{").unwrap();
        assert!(wczytaj_json_opt(&p).is_none());
        fs::write(&p, "{\"a\": 1}").unwrap();
        assert_eq!(wczytaj_json_opt(&p).unwrap(), json!({"a": 1}));
    }

    #[test]
    fn werdykt_md_pelny_format() {
        let w = json!({
            "runda": 2,
            "wynik": 82,
            "werdykt": "REVISE",
            "blokady": ["b1"],
            "problemy": ["p1"],
            "roznice": [{"os": "1. Pierwsze 30 sekund", "roznica": "r", "poprawka": "c", "dowod": "d"}],
            "niezmierzone": ["n1"],
            "warstwy": ["web", "android"],
            "zrzuty": "x"
        });
        let md = werdykt_md(&w).unwrap();
        assert_eq!(
            md,
            "# Bramka aplikacji: runda 2\n\n**REVISE** · wynik 82/100 · warstwy: web, android\n\n## Blokady\n- b1\n\n## Problemy (−15 każdy)\n- p1\n\n## Różnice z rubryki\n\n| Oś | Różnica | Najmniejsza poprawka | Dowód |\n|---|---|---|---|\n| 1. Pierwsze 30 sekund | r | c | d |\n\n## Niezmierzone (to nie jest zaliczenie)\n- n1\n"
        );
        let pusty = json!({
            "runda": 1,
            "wynik": 100,
            "werdykt": "PASS",
            "blokady": [],
            "problemy": [],
            "roznice": [],
            "niezmierzone": [],
            "warstwy": []
        });
        assert_eq!(
            werdykt_md(&pusty).unwrap(),
            "# Bramka aplikacji: runda 1\n\n**PASS** · wynik 100/100 · warstwy: brak\n"
        );
    }

    struct BrakSerwera;

    struct FakeZaleznosci {
        wywolania: Vec<(PathBuf, String)>,
        dziala: bool,
    }

    impl Zaleznosci for FakeZaleznosci {
        type Serwer = BrakSerwera;

        fn serwer_spa(&mut self, katalog: &Path, prefiks: &str) -> Result<(Self::Serwer, u16), BladBramki> {
            self.wywolania.push((katalog.to_path_buf(), prefiks.to_owned()));
            if self.dziala {
                Ok((BrakSerwera, 0))
            } else {
                Err(BladBramki::Rdzen(Blad::komunikat(
                    Rodzaj::SystemExit,
                    "brak serwera w teście",
                )))
            }
        }
    }

    impl SerwerSpa for BrakSerwera {
        fn zamknij(&mut self) -> Result<(), BladBramki> {
            Ok(())
        }
    }

    #[test]
    fn wrogie_web_brak_dist_i_prefiks() {
        let t = Katalog::nowy();
        let skrypt = t.sciezka().join("bramka.py");
        zapisz(&skrypt, "");
        let mut z = FakeZaleznosci {
            wywolania: Vec::new(),
            dziala: false,
        };
        let mut p = || Ok(());
        let blad = wrogie_web(t.sciezka(), &[], &skrypt, &mut z, &mut p).unwrap_err();
        match blad {
            BladBramki::Rdzen(Blad::Komunikat { rodzaj, tekst }) => {
                assert_eq!(rodzaj, Rodzaj::SystemExit);
                assert_eq!(tekst, "brak dist-web: najpierw `aplikacja.py podglad` (eksport)");
            }
            inne => panic!("oczekiwano SystemExit, było {inne:?}"),
        }
        assert!(z.wywolania.is_empty());
        assert_eq!(
            wyodrebnij_prefiks("<script src=\"/abc/_expo/main.js\"></script>"),
            "/abc"
        );
        assert_eq!(
            wyodrebnij_prefiks("<script src=\"https://x/_expo/main.js\"></script>"),
            ""
        );
        let dist = t.sciezka().join("dist-web");
        zapisz(&dist.join("index.html"), "<script src=\"/abc/_expo/main.js\"></script>");
        let blad = wrogie_web(t.sciezka(), &["/".to_owned()], &skrypt, &mut z, &mut p).unwrap_err();
        assert!(matches!(blad, BladBramki::Rdzen(Blad::Komunikat { .. })));
        assert_eq!(z.wywolania.len(), 1);
        assert_eq!(z.wywolania[0].0, dist);
        assert_eq!(z.wywolania[0].1, "/abc");
    }

    #[test]
    fn wrogie_cjs_z_kopii_pod_obca_nazwa() {
        let t = Katalog::nowy();
        let kopia = t.sciezka().join("kopia");
        fs::create_dir_all(&kopia).unwrap();
        let skrypt = kopia.join("obca_nazwa.py");
        fs::write(&skrypt, "").unwrap();
        let oczekiwany = system::pathlib(system::realpath(kopia.as_os_str()).unwrap().as_os_str());
        assert_eq!(katalog_skryptu(&skrypt).unwrap(), oczekiwany);
        let out = t.sciezka().join("out");
        let argv = argv_wrogie(8123, "/app", &out, &["/".to_owned(), "/x".to_owned()], &skrypt).unwrap();
        assert_eq!(argv[0], "node");
        assert_eq!(argv[1], tekst_sciezki(&zlacz(&oczekiwany, "wrogie.cjs")));
        assert_eq!(argv[2], "http://127.0.0.1:8123/app");
        assert_eq!(argv[3], tekst_sciezki(&out));
        assert_eq!(argv[4], "--trasy");
        assert_eq!(argv[5], "/,/x");
    }

    #[cfg(unix)]
    #[test]
    fn katalog_skryptu_rozwiazuje_dowiazanie() {
        let t = Katalog::nowy();
        let prawdziwy = t.sciezka().join("prawdziwy");
        let kopia = t.sciezka().join("kopia");
        fs::create_dir_all(&prawdziwy).unwrap();
        fs::create_dir_all(&kopia).unwrap();
        let cel = prawdziwy.join("bramka.py");
        fs::write(&cel, "").unwrap();
        let link = kopia.join("obca_nazwa.py");
        std::os::unix::fs::symlink(&cel, &link).unwrap();
        let oczekiwany = system::pathlib(system::realpath(prawdziwy.as_os_str()).unwrap().as_os_str());
        assert_eq!(katalog_skryptu(&link).unwrap(), oczekiwany);
    }

    #[test]
    fn cli_pomoc_bledy_i_argumenty() {
        let pomoc = parsuj_argumenty(&["--help".to_owned()], "bramka.py");
        let WynikParsowania::Pomoc(tekst) = pomoc else {
            panic!("oczekiwano pomocy");
        };
        assert!(tekst.starts_with("usage: bramka.py [-h] {wrogie,ocena-szablon,werdykt} ...\n\nBramka aplikacji:"));
        assert!(tekst.ends_with("options:\n  -h, --help            show this help message and exit\n"));
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(&[], "bramka.py") else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("the following arguments are required: cmd"));
        let WynikParsowania::Blad(tekst) = parsuj_argumenty(
            &[
                "werdykt".to_owned(),
                "a".to_owned(),
                "--runda".to_owned(),
                "x".to_owned(),
                "--ocena".to_owned(),
                "y".to_owned(),
            ],
            "bramka.py",
        ) else {
            panic!("oczekiwano błędu");
        };
        assert!(tekst.contains("argument --runda: invalid int value: 'x'"));
        let WynikParsowania::Polecenie(Polecenie::Wrogie { app, trasy }) = parsuj_argumenty(
            &[
                "wrogie".to_owned(),
                "a".to_owned(),
                "--trasy".to_owned(),
                "/".to_owned(),
                "/x".to_owned(),
            ],
            "bramka.py",
        ) else {
            panic!("oczekiwano polecenia wrogie");
        };
        assert_eq!(app, "a");
        assert_eq!(trasy, ["/", "/x"]);
        let WynikParsowania::Polecenie(Polecenie::Werdykt {
            app,
            runda,
            ocena,
            json,
        }) = parsuj_argumenty(
            &[
                "werdykt".to_owned(),
                "a".to_owned(),
                "--ocena".to_owned(),
                "o.json".to_owned(),
                "--runda=2".to_owned(),
                "--json".to_owned(),
            ],
            "bramka.py",
        )
        else {
            panic!("oczekiwano polecenia werdykt");
        };
        assert_eq!((app.as_str(), runda, ocena.as_str(), json), ("a", 2, "o.json", true));
    }

    #[cfg(unix)]
    #[test]
    fn proces_przerywa_sie_sygnalem() {
        let argv = vec!["sh".to_owned(), "-c".to_owned(), "sleep 5".to_owned()];
        let mut proby = 0;
        let mut przerwanie = || {
            proby += 1;
            if proby >= 2 {
                Err(io::Error::from(io::ErrorKind::Interrupted))
            } else {
                Ok(())
            }
        };
        let start = std::time::Instant::now();
        let wynik = uruchom_proces(&argv, &mut przerwanie);
        assert!(matches!(wynik, Err(BladBramki::Przerwanie(_))));
        assert!(start.elapsed() < Duration::from_secs(2));
    }
}
