//! Natywne wejście `jarvo skrypt sources`: rejestr źródeł śledztwa (numery cytowań, ocena wiarygodności,
//! cytaty-dowody, blok „Źródła”, `verify` raportu, archiwum lokalne).
//!
//! Cała logika rejestru jest w tym pliku; `extract.rs` korzysta z gotowych funkcji rejestru
//! (`sciezka_rejestru`, `add_sources`) oraz z pobierania i tekstu HTML dla `--archive`.

use std::collections::{BTreeMap, BTreeSet};
use std::ffi::OsStr;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use chrono::Local;
use regex::Regex;

use jarvo_fundament::wzor_py::wzor_py;
use serde_json::{Map, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, z_nazwa};
use jarvo_fundament::skrot::sha256_hex;
use jarvo_fundament::tekst::linie;
use jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia;
use jarvo_logika_instalacji::lokalny_instalator::percent_encode;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;
use jarvo_narzedzia::profiles_seo_check;
use jarvo_narzedzia::profiles_strona::html_unescape;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::system;
use jarvo_logika_instalacji::zmiany_hosta::casefold;
use jarvo_fundament::{Blad, Rodzaj};

const DOMYSLNY: &str = "out/zrodla.json";
const STARY_DZIENNIK: &str = "zrodla.jsonl";
pub(crate) const TIERS: [&str; 4] = ["A", "B", "C", "D"];
pub(crate) const TYPY: [&str; 4] = ["pierwotne", "wtorne", "dane", "opinia"];
const WERSJA: i64 = 1;
const UA_ARCHIWUM: &str = "jarvo-sherlock/1.0";
const OPIS_CLI: &str = r#"Rejestr źródeł śledztwa: numery cytowań [n], ocena wiarygodności, cytaty-dowody i sprawdzenie raportu.

Rejestr nadaje numer w chwili pobrania strony i nigdy go nie zmienia, więc [3] w raporcie zawsze wskazuje
tę samą stronę. Agent wpisuje w tekst tylko numery, które dostał od rejestru; listę „Źródła” generuje
`render`, a `verify` sprawdza raport przed oddaniem.

    jarvo skrypt sources reset                                 # czysty rejestr na nowe zlecenie
    jarvo skrypt sources add <url> [<url>…] [--tier A|B|C|D] [--type pierwotne|wtorne|dane|opinia]         [--date RRRR-MM-DD] [--title "..."] [--note "..."] [--tekst plik.txt] [--archive] [--json]
    jarvo skrypt sources ingest wyniki.json|-                  # każdy URL z wyniku narzędzia (np. web_search)
    jarvo skrypt sources quote <n> --text "dokładne słowa" [--from plik.txt|-]
    jarvo skrypt sources list [--min-tier B] [--json]
    jarvo skrypt sources render [--cited-in RAPORT.md | --replace-in RAPORT.md] [--only 1,3-5] [--styl lista|dowody]
    jarvo skrypt sources cite …                                # to samo co render
    jarvo skrypt sources verify RAPORT.md [--min-coverage 0.5] [--dowody] [--strict]

Strony czyta `jarvo skrypt extract`: rejestruje źródło i zapisuje cały tekst w `strony/<n>.txt` obok rejestru.
`quote` przyjmuje tylko słowa, które naprawdę są w zapisanym tekście (bez znaczenia: odstępy, wielkość liter,
znaczniki markdown). Tekst przeczytany inaczej (PDF, transkrypcja) dołączasz przez `add <url> --tekst plik.txt`.
Twierdzenie bez źródła oznaczasz `[niezweryfikowane]` zamiast numeru.

Tier (skala w skillu weryfikacja-faktow): A oficjalne/pierwotne, B renomowane media/branża,
C blogi/fora z nazwiskiem, D anonimowe/afiliacyjne/niepewne.
--archive zapisuje lokalną kopię HTML i tekstu w archiwum/ (dowód, gdyby strona się zmieniła).

Rejestr (pierwsze wygrywa): --rejestr PLIK (przed albo po poleceniu), $JARVO_REJESTR_ZRODEL, out/zrodla.json
w katalogu karty. Wspólny rejestr dla subagentów: ta sama pełna ścieżka w --rejestr albo w zmiennej.

Silnik (rejestr z blokadą, dopasowanie cytatów, render i sprawdzanie raportu) przeniesiony z
`grounded-citations` 1.2.0 Hermes Agent (Hermes Agent + Teknium, MIT); zmiany JARVO: polskie nagłówki
i znaczniki, ocena wiarygodności, zapisany tekst stron, odcisk SHA-256, link z podświetleniem cytatu.
"#;

static CITE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\[(\d{1,4})\]").expect("wzorzec cytowania"));
static NAGLOWEK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"(?i)^\s*(?:#{1,6}\s*)?(?:\*\*)?(?:źródła|zrodla|sources):?(?:\*\*)?\s*$"))
        .expect("wzorzec nagłówka")
});
static LINIA_ZRODLA_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"^\s*(?:[-*]\s+)?\[(\d{1,4})\]\s*[-–:]?\s*(\S+)"))
        .expect("wzorzec linii źródła")
});
static URL_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r#"https?://(?:[^\s"'<>()\[\]{}]|\([^\s"'<>()]*\))+"#)).expect("wzorzec URL")
});
static FENCE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&wzor_py(r"^\s*(?:```|~~~)")).expect("wzorzec płotu"));
static NIEZWERYFIKOWANE_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)\[(?:niezweryfikowane|unverified)\]").expect("wzorzec niezweryfikowanego"));
static MD_LINK_RE: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(&wzor_py(r"\[([^\]]*)\]\((?:[^()\s]|\([^()]*\))*\)")).expect("wzorzec linku markdown")
});
pub(crate) static TAG_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").expect("wzorzec znacznika HTML"));
static OTWARCIE_SKRYPTU_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?is)<(script|style|noscript)[^>]*>").expect("wzorzec skryptu HTML"));

/// Błąd skryptu: `SystemExit` z komunikatem, błąd pobrania (łapany przez `extract`/`archive`)
/// albo nieoczekiwany wyjątek rdzenia.
#[derive(Debug)]
pub(crate) enum BladSkryptu {
    SystemExit(String),
    Pobranie(String),
    Nieoczekiwany(Blad),
}

/// Meta wpisu rejestru w kolejności pól `tier`, `type`, `date`, `note`.
#[derive(Debug, Default)]
pub(crate) struct Meta<'a> {
    pub tier: Option<&'a str>,
    pub typ: Option<&'a str>,
    pub date: Option<&'a str>,
    pub note: Option<&'a str>,
}

pub(crate) fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(tekst.as_bytes());
    let _ = wyjscie.flush();
}

pub(crate) fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

pub(crate) fn wypisz_blad(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        nazwa_wyjatku_rdzenia(blad)
    ));
}

pub(crate) fn dzis() -> String {
    Local::now().date_naive().format("%Y-%m-%d").to_string()
}

pub(crate) fn sciezka_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

fn z_koncowka(path: &Path, dodatek: &str) -> PathBuf {
    let mut os = path.as_os_str().to_os_string();
    os.push(dodatek);
    PathBuf::from(os)
}

fn zapisz_tekst_python(cel: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let tekst = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(cel, tekst.as_bytes()).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, cel)))
}

fn rozwin_sciezke(tekst: &str) -> Result<PathBuf, BladSkryptu> {
    system::rozwin_dom(OsStr::new(tekst)).map_err(BladSkryptu::Nieoczekiwany)
}

pub(crate) fn sciezka_rejestru(jawna: Option<&str>) -> Result<PathBuf, BladSkryptu> {
    if let Some(sciezka) = jawna.filter(|s| !s.is_empty()) {
        return rozwin_sciezke(sciezka);
    }
    let env = std::env::var_os("JARVO_REJESTR_ZRODEL")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    let env = system::py_strip(&env);
    if !env.is_empty() {
        return rozwin_sciezke(env);
    }
    Ok(PathBuf::from(DOMYSLNY))
}

// --------------------------------------------------------------------------------------------- rejestr

struct ZamekRejestru {
    lock_path: PathBuf,
    plik: Option<File>,
}

impl ZamekRejestru {
    fn nowy(path: &Path) -> Result<Self, BladSkryptu> {
        let lock_path = z_koncowka(path, ".lock");
        let rodzic = rodzic_pathlib(&lock_path);
        fs::create_dir_all(&rodzic).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, &rodzic)))?;
        let deadline = Instant::now() + Duration::from_secs(5);
        loop {
            let mut opcje = OpenOptions::new();
            opcje.write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opcje.mode(0o777);
            }
            match opcje.open(&lock_path) {
                Ok(plik) => {
                    return Ok(ZamekRejestru {
                        lock_path,
                        plik: Some(plik),
                    });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if Instant::now() >= deadline {
                        if fs::remove_file(&lock_path).is_err() {
                            return Ok(ZamekRejestru {
                                lock_path,
                                plik: None,
                            });
                        }
                        continue;
                    }
                    std::thread::sleep(Duration::from_millis(50));
                }
                Err(e) => return Err(BladSkryptu::Nieoczekiwany(Blad::systemu(e, &lock_path))),
            }
        }
    }
}

impl Drop for ZamekRejestru {
    fn drop(&mut self) {
        self.plik.take();
        let _ = fs::remove_file(&self.lock_path);
    }
}

fn int_pythona(v: &Value) -> Result<i64, BladSkryptu> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                Ok(i64::try_from(u).unwrap_or(i64::MAX))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(BladSkryptu::Nieoczekiwany(Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    "int() argument must be a string, a bytes-like object or a real number",
                )))
            }
        }
        Value::String(s) => parsuj::<i64>(s).ok_or_else(|| {
            BladSkryptu::Nieoczekiwany(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ))
        }),
        inne => Err(BladSkryptu::Nieoczekiwany(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        ))),
    }
}

fn wartosc_id(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .or_else(|| n.as_f64().map(|f| f.trunc() as i64)),
        Value::Bool(b) => Some(i64::from(*b)),
        _ => None,
    }
}

fn id_rowny(v: &Value, source_id: i64) -> bool {
    match v {
        Value::Number(n) => {
            n.as_i64() == Some(source_id)
                || (source_id >= 0 && n.as_u64() == Some(source_id as u64))
                || n.as_f64() == Some(source_id as f64)
        }
        Value::Bool(b) => i64::from(*b) == source_id,
        _ => false,
    }
}

fn normalizuj_url(url: &str) -> String {
    let mut u = system::py_strip(url).to_owned();
    if let Some(pos) = u.find('#') {
        u.truncate(pos);
    }
    let bez = u.trim_end_matches('/');
    if bez.is_empty() { u } else { bez.to_owned() }
}

fn ze_starego(path: &Path) -> Result<Option<Map<String, Value>>, BladSkryptu> {
    let stary = z_nazwa(path, STARY_DZIENNIK).map_err(BladSkryptu::Nieoczekiwany)?;
    if !stary.exists() {
        return Ok(None);
    }
    let tekst = przenosne::czytaj_tekst(&stary, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)?;
    let mut sources: Vec<Value> = Vec::new();
    for linia in linie(&tekst) {
        if system::py_strip(linia).is_empty() {
            continue;
        }
        let e = parsuj_json(linia).map_err(BladSkryptu::Nieoczekiwany)?;
        let mapa = match &e {
            Value::Object(m) => m,
            inne => {
                return Err(BladSkryptu::Nieoczekiwany(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                )));
            }
        };
        let id = match mapa.get("n").filter(|v| prawdziwa(v)) {
            Some(v) => int_pythona(v)?,
            None => i64::try_from(sources.len()).unwrap_or(i64::MAX) + 1,
        };
        let url = match mapa.get("url").and_then(Value::as_str) {
            Some(u) => normalizuj_url(u),
            None => {
                return Err(BladSkryptu::Nieoczekiwany(Blad::komunikat(
                    Rodzaj::BrakKlucza,
                    "url",
                )));
            }
        };
        let title = mapa
            .get("title")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String(String::new()));
        let accessed = mapa
            .get("checked_at")
            .filter(|v| prawdziwa(v))
            .cloned()
            .unwrap_or_else(|| Value::String(dzis()));
        let mut wpis = Map::new();
        wpis.insert("id".to_owned(), Value::Number(id.into()));
        wpis.insert("url".to_owned(), Value::String(url));
        wpis.insert("title".to_owned(), title);
        wpis.insert("accessed".to_owned(), accessed);
        for klucz in ["tier", "type", "date", "note", "archive"] {
            if let Some(v) = mapa.get(klucz).filter(|v| prawdziwa(v)) {
                wpis.insert(klucz.to_owned(), v.clone());
            }
        }
        sources.push(Value::Object(wpis));
    }
    let mut dane = Map::new();
    dane.insert("version".to_owned(), Value::Number(WERSJA.into()));
    dane.insert("sources".to_owned(), Value::Array(sources));
    Ok(Some(dane))
}

fn wczytaj_rejestr(path: &Path) -> Result<Map<String, Value>, BladSkryptu> {
    if !path.exists() {
        if let Some(stary) = ze_starego(path)? {
            return Ok(stary);
        }
        let mut dane = Map::new();
        dane.insert("version".to_owned(), Value::Number(WERSJA.into()));
        dane.insert("sources".to_owned(), Value::Array(Vec::new()));
        return Ok(dane);
    }
    let tekst = match przenosne::czytaj_tekst(path, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(e @ Blad::System { .. }) => {
            return Err(BladSkryptu::SystemExit(format!(
                "błąd: rejestru {} nie da się odczytać ({e}); zacznij od nowa: reset",
                tekst_sciezki(path)
            )));
        }
        Err(e) => return Err(BladSkryptu::Nieoczekiwany(e)),
    };
    let dane = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(e @ Blad::Json { .. }) => {
            return Err(BladSkryptu::SystemExit(format!(
                "błąd: rejestru {} nie da się odczytać ({e}); zacznij od nowa: reset",
                tekst_sciezki(path)
            )));
        }
        Err(e) => return Err(BladSkryptu::Nieoczekiwany(e)),
    };
    let ksztalt_ok = matches!(&dane, Value::Object(mapa) if matches!(mapa.get("sources"), Some(Value::Array(_))));
    if !ksztalt_ok {
        return Err(BladSkryptu::SystemExit(format!(
            "błąd: rejestr {} ma nieoczekiwany kształt; zacznij od nowa: reset",
            tekst_sciezki(path)
        )));
    }
    match dane {
        Value::Object(mapa) => Ok(mapa),
        _ => unreachable!("kształt sprawdzony wyżej"),
    }
}

fn zapisz_rejestr(path: &Path, data: &Map<String, Value>) -> Result<(), BladSkryptu> {
    let rodzic = rodzic_pathlib(path);
    fs::create_dir_all(&rodzic).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, &rodzic)))?;
    let tmp = z_koncowka(path, &format!(".tmp{}", std::process::id()));
    let tekst = format!(
        "{}\n",
        dumps(&Value::Object(data.clone()), false, false, Some(2))
    );
    zapisz_tekst_python(&tmp, &tekst)?;
    przenosne::zamien(&tmp, path).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu2(e, &tmp, path)))?;
    Ok(())
}

fn zapisz_tekst_zrodla(path: &Path, entry: &mut Map<String, Value>, text: &str) -> Result<(), BladSkryptu> {
    let id = entry.get("id").map(tekst_pythona).unwrap_or_default();
    let rel = format!("strony/{id}.txt");
    let katalog = system::pathlib(rodzic_pathlib(path).join("strony").as_os_str());
    fs::create_dir_all(&katalog).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, &katalog)))?;
    let plik = katalog.join(format!("{id}.txt"));
    zapisz_tekst_python(&plik, text)?;
    entry.insert("tekst".to_owned(), Value::String(rel));
    entry.insert("sha256".to_owned(), Value::String(sha256_hex(text.as_bytes())));
    Ok(())
}

pub(crate) fn add_sources(
    path: &Path,
    urls: &[String],
    title: Option<&str>,
    meta: &Meta<'_>,
    text: Option<&str>,
    nadpisz_tytul: bool,
) -> Result<Vec<Map<String, Value>>, BladSkryptu> {
    let urls: Vec<String> = urls
        .iter()
        .map(|u| system::py_strip(u).to_owned())
        .filter(|u| !u.is_empty())
        .collect();
    if urls.is_empty() {
        return Ok(Vec::new());
    }
    let _zamek = ZamekRejestru::nowy(path)?;
    let mut data = wczytaj_rejestr(path)?;
    let mut out: Vec<Map<String, Value>> = Vec::new();
    {
        let sources = data
            .get_mut("sources")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "sources to nie lista"))
            })?;
        for raw in &urls {
            let key = normalizuj_url(raw);
            let idx = sources.iter().rposition(|s| {
                s.as_object()
                    .and_then(|m| m.get("url"))
                    .and_then(Value::as_str)
                    == Some(key.as_str())
            });
            let idx = match idx {
                Some(i) => i,
                None => {
                    let max_id = sources
                        .iter()
                        .filter_map(|s| s.as_object().and_then(|m| m.get("id")).and_then(wartosc_id))
                        .max()
                        .unwrap_or(0);
                    let mut entry = Map::new();
                    entry.insert("id".to_owned(), Value::Number((max_id + 1).into()));
                    entry.insert("url".to_owned(), Value::String(key.clone()));
                    entry.insert("title".to_owned(), Value::String(String::new()));
                    entry.insert("accessed".to_owned(), Value::String(dzis()));
                    sources.push(Value::Object(entry));
                    sources.len() - 1
                }
            };
            let entry = sources[idx].as_object_mut().ok_or_else(|| {
                BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "wpis rejestru to nie słownik"))
            })?;
            let puste = !entry.get("title").is_some_and(prawdziwa);
            if let Some(t) = title.filter(|t| !t.is_empty())
                && (puste || (urls.len() == 1 && nadpisz_tytul))
            {
                entry.insert("title".to_owned(), Value::String(system::py_strip(t).to_owned()));
            }
            if urls.len() == 1 {
                for (klucz, wartosc) in [
                    ("tier", meta.tier),
                    ("type", meta.typ),
                    ("date", meta.date),
                    ("note", meta.note),
                ] {
                    if let Some(v) = wartosc.filter(|s| !s.is_empty()) {
                        entry.insert(klucz.to_owned(), Value::String(v.to_owned()));
                    }
                }
                if let Some(txt) = text.filter(|t| !t.is_empty()) {
                    zapisz_tekst_zrodla(path, entry, txt)?;
                    entry.insert("accessed".to_owned(), Value::String(dzis()));
                }
            }
            out.push(entry.clone());
        }
    }
    zapisz_rejestr(path, &data)?;
    Ok(out)
}

fn aktualizuj_wpis(path: &Path, source_id: i64, fields: &[(&str, Value)]) -> Result<Map<String, Value>, BladSkryptu> {
    let _zamek = ZamekRejestru::nowy(path)?;
    let mut data = wczytaj_rejestr(path)?;
    let wynik = {
        let sources = data
            .get_mut("sources")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "sources to nie lista"))
            })?;
        let idx = sources
            .iter()
            .position(|s| {
                s.as_object()
                    .and_then(|m| m.get("id"))
                    .is_some_and(|v| id_rowny(v, source_id))
            })
            .ok_or_else(|| BladSkryptu::SystemExit(format!("błąd: w rejestrze nie ma źródła [{source_id}]")))?;
        let entry = sources[idx].as_object_mut().ok_or_else(|| {
            BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "wpis rejestru to nie słownik"))
        })?;
        for (klucz, wartosc) in fields {
            if prawdziwa(wartosc) {
                entry.insert((*klucz).to_owned(), wartosc.clone());
            }
        }
        entry.clone()
    };
    zapisz_rejestr(path, &data)?;
    Ok(wynik)
}

fn normalizuj_biale(text: &str) -> String {
    system::py_split(text).collect::<Vec<_>>().join(" ")
}

fn usun_markdown(tekst: &str) -> String {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = String::with_capacity(tekst.len());
    let mut i = 0usize;
    while i < znaki.len() {
        let c = znaki[i];
        if matches!(c, '*' | '_' | '`' | '~') {
            i += 1;
            continue;
        }
        if c == '\\' && i + 1 < znaki.len() {
            let nast = znaki[i + 1];
            let slowo = nast.is_alphanumeric() || nast == '_';
            if !slowo && !system::py_isspace(nast) {
                i += 1;
                continue;
            }
        }
        wynik.push(c);
        i += 1;
    }
    wynik
}

fn klucz_dopasowania(text: &str) -> String {
    let bez_linkow = MD_LINK_RE.replace_all(text, "${1}");
    let bez_smieci = usun_markdown(&bez_linkow);
    casefold(&normalizuj_biale(&bez_smieci))
}

fn cytat_w_tekscie(quote: &str, evidence: &str) -> bool {
    let q = klucz_dopasowania(quote);
    !q.is_empty() && klucz_dopasowania(evidence).contains(&q)
}

fn dolacz_cytat(path: &Path, source_id: i64, quote: &str, evidence: &str) -> Result<Map<String, Value>, BladSkryptu> {
    let quote = system::py_strip(quote);
    if system::py_split(quote).count() < 3 {
        return Err(BladSkryptu::SystemExit(
            "błąd: cytat za krótki, potrzeba co najmniej 3 słów dosłownego tekstu".to_owned(),
        ));
    }
    if !cytat_w_tekscie(quote, evidence) {
        return Err(BladSkryptu::SystemExit(
            "błąd: tego cytatu nie ma dosłownie w tekście strony; skopiuj dokładne słowa z pobranego tekstu, bez parafrazy"
                .to_owned(),
        ));
    }
    let _zamek = ZamekRejestru::nowy(path)?;
    let mut data = wczytaj_rejestr(path)?;
    let (nowy, wynik) = {
        let sources = data
            .get_mut("sources")
            .and_then(Value::as_array_mut)
            .ok_or_else(|| {
                BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "sources to nie lista"))
            })?;
        let idx = sources
            .iter()
            .position(|s| {
                s.as_object()
                    .and_then(|m| m.get("id"))
                    .is_some_and(|v| id_rowny(v, source_id))
            })
            .ok_or_else(|| BladSkryptu::SystemExit(format!("błąd: w rejestrze nie ma źródła [{source_id}]")))?;
        let entry = sources[idx].as_object_mut().ok_or_else(|| {
            BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "wpis rejestru to nie słownik"))
        })?;
        if !entry.contains_key("quotes") {
            entry.insert("quotes".to_owned(), Value::Array(Vec::new()));
        }
        let nowy = {
            let quotes = entry.get_mut("quotes").and_then(Value::as_array_mut).ok_or_else(|| {
                BladSkryptu::Nieoczekiwany(Blad::komunikat(Rodzaj::ZlyTyp, "quotes to nie lista"))
            })?;
            let norm = klucz_dopasowania(quote);
            let istnieje = quotes.iter().any(|q| {
                let tekst_q = q
                    .as_object()
                    .and_then(|m| m.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                klucz_dopasowania(tekst_q) == norm
            });
            if istnieje {
                false
            } else {
                let mut cytat = Map::new();
                cytat.insert("text".to_owned(), Value::String(quote.to_owned()));
                cytat.insert("added".to_owned(), Value::String(dzis()));
                quotes.push(Value::Object(cytat));
                true
            }
        };
        (nowy, entry.clone())
    };
    if nowy {
        zapisz_rejestr(path, &data)?;
    }
    Ok(wynik)
}

fn tekst_dowodu(path: &Path, entry: &Map<String, Value>) -> Result<Option<String>, BladSkryptu> {
    for klucz in ["tekst", "archiwum_tekst"] {
        if let Some(rel) = entry.get(klucz).filter(|v| prawdziwa(v)).and_then(Value::as_str) {
            let p = system::pathlib(rodzic_pathlib(path).join(rel).as_os_str());
            if p.is_file() {
                let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)?;
                return Ok(Some(tekst));
            }
        }
    }
    Ok(None)
}

fn link_podswietlenia(url: &str, quote: &str) -> String {
    let bez_linkow = MD_LINK_RE.replace_all(quote, "${1}");
    let slowa: Vec<&str> = system::py_split(&bez_linkow).collect();
    let koduj = |ws: &[&str]| -> String {
        let tekst = ws.join(" ");
        percent_encode(&tekst, "").replace('-', "%2D")
    };
    let fragment = if slowa.len() <= 8 {
        koduj(&slowa)
    } else {
        let pierwsze = koduj(&slowa[..4]);
        let ostatnie = koduj(&slowa[slowa.len() - 4..]);
        format!("{pierwsze},{ostatnie}")
    };
    format!("{url}#:~:text={fragment}")
}

fn linia_zrodla(s: &Map<String, Value>) -> String {
    let id = s.get("id").map(tekst_pythona).unwrap_or_default();
    let url = s.get("url").and_then(Value::as_str).unwrap_or_default();
    let mut opis = String::new();
    if let Some(title) = s.get("title").filter(|v| prawdziwa(v)) {
        let title_txt = tekst_pythona(title);
        if normalizuj_url(&title_txt) != url {
            opis = format!(" — {title_txt}");
        }
    }
    let mut info: Vec<String> = Vec::new();
    if let Some(date) = s.get("date").filter(|v| prawdziwa(v)) {
        info.push(format!("opublikowano {}", tekst_pythona(date)));
    }
    if let Some(tier) = s.get("tier").filter(|v| prawdziwa(v)) {
        let mut tekst = format!("wiarygodność {}", tekst_pythona(tier));
        if let Some(typ) = s.get("type").filter(|v| prawdziwa(v)) {
            tekst.push_str(&format!(", {}", tekst_pythona(typ)));
        }
        info.push(tekst);
    }
    let dostep = s
        .get("accessed")
        .map(tekst_pythona)
        .unwrap_or_else(|| "?".to_owned());
    info.push(format!("dostęp {dostep}"));
    format!("- [{id}] {url}{opis} ({})", info.join("; "))
}

fn id_wpisu(s: &Map<String, Value>) -> Option<i64> {
    s.get("id").and_then(wartosc_id)
}

fn render_sources(sources: &[Map<String, Value>], styl: &str, only: Option<&BTreeSet<i64>>) -> String {
    let mut picked: Vec<&Map<String, Value>> = sources
        .iter()
        .filter(|s| only.is_none_or(|zbior| id_wpisu(s).is_some_and(|id| zbior.contains(&id))))
        .collect();
    picked.sort_by_key(|s| id_wpisu(s).unwrap_or(0));
    if picked.is_empty() {
        return String::new();
    }
    let mut lines: Vec<String> = vec!["## Źródła".to_owned(), String::new()];
    for s in picked {
        lines.push(linia_zrodla(s));
        if styl == "dowody"
            && let Some(Value::Array(quotes)) = s.get("quotes")
        {
            let url = s.get("url").and_then(Value::as_str).unwrap_or_default();
            for q in quotes {
                let tekst_q = q
                    .as_object()
                    .and_then(|m| m.get("text"))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                lines.push(format!(
                    "  > „{tekst_q}” ([podświetl]({}))",
                    link_podswietlenia(url, &tekst_q)
                ));
            }
        }
    }
    lines.join("\n")
}

fn cytowania(tekst: &str) -> Vec<i64> {
    let mut wynik = Vec::new();
    for caps in CITE_RE.captures_iter(tekst) {
        let Some(cale) = caps.get(0) else { continue };
        let nastepny = tekst[cale.end()..].chars().next();
        if matches!(nastepny, Some('(' | ':')) {
            continue;
        }
        if let Some(nr) = caps.get(1).and_then(|m| parsuj::<i64>(m.as_str())) {
            wynik.push(nr);
        }
    }
    wynik
}

fn numery(ids: &BTreeSet<i64>) -> String {
    ids.iter()
        .map(|i| format!("[{i}]"))
        .collect::<Vec<_>>()
        .join(", ")
}

fn podziel_szkic(text: &str) -> (String, BTreeMap<i64, String>) {
    let lines = linie(text);
    let mut naglowek: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if NAGLOWEK_RE.is_match(line) {
            naglowek = Some(i);
        }
    }
    let mut listed: BTreeMap<i64, String> = BTreeMap::new();
    let body_lines: &[&str] = if let Some(idx) = naglowek {
        for line in &lines[idx + 1..] {
            if let Some(caps) = LINIA_ZRODLA_RE.captures(line) {
                let nr = caps.get(1).and_then(|m| parsuj::<i64>(m.as_str())).unwrap_or(0);
                let url = URL_RE
                    .find(line)
                    .map(|m| m.as_str().to_owned())
                    .unwrap_or_else(|| caps.get(2).map(|m| m.as_str().to_owned()).unwrap_or_default());
                listed.insert(nr, url);
            }
        }
        &lines[..idx]
    } else {
        lines.as_slice()
    };
    let mut prose: Vec<&str> = Vec::new();
    let mut w_fence = false;
    for line in body_lines {
        if FENCE_RE.is_match(line) {
            w_fence = !w_fence;
            continue;
        }
        if !w_fence {
            prose.push(*line);
        }
    }
    (prose.join("\n"), listed)
}

fn bez_bloku_zrodel(text: &str) -> String {
    let lines = linie(text);
    let mut naglowek: Option<usize> = None;
    for (i, line) in lines.iter().enumerate() {
        if NAGLOWEK_RE.is_match(line) {
            naglowek = Some(i);
        }
    }
    match naglowek {
        None => text.to_owned(),
        Some(idx) => lines[..idx].join("\n"),
    }
}

fn podziel_na_zdania(tekst: &str) -> Vec<String> {
    let znaki: Vec<(usize, char)> = tekst.char_indices().collect();
    let mut wynik = Vec::new();
    let mut poczatek = 0usize;
    let mut i = 0usize;
    while i < znaki.len() {
        if matches!(znaki[i].1, '.' | '!' | '?') {
            let mut j = i + 1;
            while j < znaki.len() && system::py_isspace(znaki[j].1) {
                j += 1;
            }
            if j > i + 1 {
                let koniec = znaki[i + 1].0;
                wynik.push(tekst[poczatek..koniec].to_owned());
                poczatek = if j < znaki.len() { znaki[j].0 } else { tekst.len() };
                i = j;
                continue;
            }
        }
        i += 1;
    }
    if poczatek <= tekst.len() {
        wynik.push(tekst[poczatek..].to_owned());
    }
    wynik
}

fn zdania(prose: &str) -> Vec<String> {
    let mut out = Vec::new();
    for line in linie(prose) {
        let mut stripped = system::py_strip(line);
        if stripped.is_empty() || stripped.starts_with('#') || stripped.starts_with('|') {
            continue;
        }
        if let Some(rest) = stripped.strip_prefix('>') {
            stripped = system::py_strip(rest.trim_start_matches(['>', ' ']));
        }
        for part in podziel_na_zdania(stripped) {
            let part = system::py_strip(&part);
            if system::py_split(part).count() >= 4 {
                out.push(part.to_owned());
            }
        }
    }
    out
}

fn oczysc_url(url: &str) -> String {
    let bez: String = url.chars().filter(|c| !matches!(c, '\t' | '\r' | '\n')).collect();
    bez.trim_matches(|c: char| (c as u32) <= 0x20).to_owned()
}

fn hostname_z_url(url: &str) -> Option<String> {
    let url = oczysc_url(url);
    let reszta = match url.find(':') {
        Some(i)
            if i > 0
                && url[..i].chars().next().is_some_and(|c| c.is_ascii_alphabetic())
                && url[..i]
                    .chars()
                    .all(|c| c.is_ascii_alphanumeric() || matches!(c, '+' | '-' | '.')) =>
        {
            &url[i + 1..]
        }
        _ => url.as_str(),
    };
    let netloc = if let Some(po) = reszta.strip_prefix("//") {
        let koniec = po.find(['/', '?', '#']).unwrap_or(po.len());
        &po[..koniec]
    } else {
        ""
    };
    if netloc.is_empty() {
        return None;
    }
    let hostinfo = netloc.rsplit_once('@').map_or(netloc, |(_, h)| h);
    let hostname = if let Some(reszta) = hostinfo.strip_prefix('[') {
        reszta.split_once(']').map_or(reszta, |(h, _)| h)
    } else {
        hostinfo.split_once(':').map_or(hostinfo, |(h, _)| h)
    };
    if hostname.is_empty() {
        return None;
    }
    Some(hostname.to_lowercase())
}

fn weryfikuj_szkic(
    draft_path: &Path,
    sources: &[Map<String, Value>],
    strict: bool,
    min_coverage: Option<f64>,
    require_evidence: bool,
) -> Result<(i32, Vec<String>, Vec<String>), BladSkryptu> {
    let tekst = przenosne::czytaj_tekst(draft_path, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)?;
    let (prose, listed) = podziel_szkic(&tekst);
    let mut by_id: BTreeMap<i64, &Map<String, Value>> = BTreeMap::new();
    for s in sources {
        if let Some(id) = id_wpisu(s) {
            by_id.insert(id, s);
        }
    }
    let mut errors: Vec<String> = Vec::new();
    let mut warnings: Vec<String> = Vec::new();
    let cited: BTreeSet<i64> = cytowania(&prose).into_iter().collect();
    let known: BTreeSet<i64> = cited.iter().copied().filter(|id| by_id.contains_key(id)).collect();
    let unknown: BTreeSet<i64> = cited.difference(&known).copied().collect();
    if !unknown.is_empty() {
        errors.push(format!(
            "numery spoza rejestru (zmyślone albo przenumerowane): {}",
            numery(&unknown)
        ));
    }
    if !cited.is_empty() && listed.is_empty() {
        errors.push(
            "raport cytuje źródła, ale nie ma bloku „## Źródła”; uruchom render --replace-in".to_owned(),
        );
    }
    let listed_ids: BTreeSet<i64> = listed.keys().copied().collect();
    let missing_from_block: BTreeSet<i64> = if listed.is_empty() {
        BTreeSet::new()
    } else {
        cited.difference(&listed_ids).copied().collect()
    };
    if !missing_from_block.is_empty() {
        errors.push(format!(
            "cytowane, a brak ich w bloku „Źródła”: {}",
            numery(&missing_from_block)
        ));
    }
    for (sid, url) in &listed {
        match by_id.get(sid) {
            None => errors.push(format!(
                "blok „Źródła” wymienia [{sid}], którego nie ma w rejestrze"
            )),
            Some(entry) => {
                let entry_url = entry.get("url").and_then(Value::as_str).unwrap_or_default();
                if normalizuj_url(url) != entry_url {
                    errors.push(format!(
                        "adres [{sid}] w bloku „Źródła” różni się od rejestru (blok: {url} / rejestr: {entry_url}); uruchom render --replace-in"
                    ));
                }
            }
        }
    }
    let bez_oceny: BTreeSet<i64> = known
        .iter()
        .copied()
        .filter(|id| {
            let entry = by_id.get(id).copied().expect("znane id");
            !entry
                .get("tier")
                .and_then(Value::as_str)
                .is_some_and(|t| TIERS.contains(&t))
        })
        .collect();
    if !bez_oceny.is_empty() {
        errors.push(format!(
            "cytowane źródła bez oceny wiarygodności (add <url> --tier … --type …): {}",
            numery(&bez_oceny)
        ));
    }
    let nieprzeczytane: BTreeSet<i64> = known
        .iter()
        .copied()
        .filter(|id| {
            let entry = by_id.get(id).copied().expect("znane id");
            !(entry.get("tekst").is_some_and(prawdziwa)
                || entry.get("archiwum_tekst").is_some_and(prawdziwa)
                || entry.get("quotes").is_some_and(prawdziwa))
        })
        .collect();
    if !nieprzeczytane.is_empty() {
        errors.push(format!(
            "cytowane źródła bez przeczytanego tekstu, tylko z wyniku wyszukiwania (jarvo skrypt extract <url> albo add <url> --tekst plik.txt): {}",
            numery(&nieprzeczytane)
        ));
    }
    if require_evidence {
        let bez_cytatu: BTreeSet<i64> = known
            .iter()
            .copied()
            .filter(|id| {
                let entry = by_id.get(id).copied().expect("znane id");
                !entry.get("quotes").is_some_and(prawdziwa)
            })
            .collect();
        if !bez_cytatu.is_empty() {
            errors.push(format!(
                "cytowane źródła bez cytatu-dowodu (quote <n> --text …): {}",
                numery(&bez_cytatu)
            ));
        }
    }
    let extra_in_block: BTreeSet<i64> = listed_ids.difference(&cited).copied().collect();
    if !extra_in_block.is_empty() {
        warnings.push(format!(
            "w bloku „Źródła”, ale nigdzie nie cytowane w tekście: {}",
            numery(&extra_in_block)
        ));
    }
    let uncited: BTreeSet<i64> = by_id
        .keys()
        .copied()
        .filter(|id| !cited.contains(id))
        .collect();
    if !uncited.is_empty() {
        warnings.push(format!(
            "w rejestrze, ale nie cytowane w tym raporcie: {}",
            numery(&uncited)
        ));
    }
    let sentences = zdania(&prose);
    let cited_sentences = sentences.iter().filter(|s| !cytowania(s).is_empty()).count();
    let unverified = sentences
        .iter()
        .filter(|s| NIEZWERYFIKOWANE_RE.is_match(s))
        .count();
    let covered = sentences
        .iter()
        .filter(|s| !cytowania(s).is_empty() || NIEZWERYFIKOWANE_RE.is_match(s))
        .count();
    let coverage = if sentences.is_empty() {
        0.0
    } else {
        covered as f64 / sentences.len() as f64
    };
    if let Some(min) = min_coverage
        && !sentences.is_empty()
        && coverage < min
    {
        errors.push(format!(
            "pokrycie {:.0}% poniżej wymaganych {:.0}% ({}/{} zdań ma numer źródła albo [niezweryfikowane])",
            coverage * 100.0,
            min * 100.0,
            covered,
            sentences.len()
        ));
    }
    let over_cited = sentences.iter().filter(|s| cytowania(s).len() > 3).count();
    if over_cited > 0 {
        warnings.push(format!("{over_cited} zdań ma więcej niż 3 numery źródeł"));
    }
    let domeny: BTreeSet<Option<String>> = known
        .iter()
        .map(|id| {
            let entry = by_id.get(id).copied().expect("znane id");
            hostname_z_url(entry.get("url").and_then(Value::as_str).unwrap_or_default())
        })
        .collect();
    let code = if !errors.is_empty() || (strict && !warnings.is_empty()) {
        1
    } else {
        0
    };
    let quoted = sources
        .iter()
        .filter(|s| s.get("quotes").is_some_and(prawdziwa))
        .count();
    let stats = format!(
        "{} zdań, {} z podanym pochodzeniem ({:.0}%): {} z numerem źródła, {} [niezweryfikowane]; cytowane źródła: {} z {} domen; w rejestrze {} ({} z cytatami-dowodami)",
        sentences.len(),
        covered,
        coverage * 100.0,
        cited_sentences,
        unverified,
        known.len(),
        domeny.len(),
        by_id.len(),
        quoted
    );
    warnings.insert(0, format!("stats: {stats}"));
    Ok((code, errors, warnings))
}

fn parsuj_only(spec: Option<&str>) -> Result<Option<BTreeSet<i64>>, BladSkryptu> {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else {
        return Ok(None);
    };
    let mut out = BTreeSet::new();
    let bez_spacji = spec.replace(' ', "");
    for chunk in bez_spacji.split(',') {
        if chunk.is_empty() {
            continue;
        }
        if let Some((lo, hi)) = chunk.split_once('-') {
            let lo = parsuj::<i64>(lo).ok_or_else(|| int_blad(lo))?;
            let hi = parsuj::<i64>(hi).ok_or_else(|| int_blad(hi))?;
            let mut i = lo;
            while i <= hi {
                out.insert(i);
                match i.checked_add(1) {
                    Some(n) => i = n,
                    None => break,
                }
            }
        } else {
            let n = parsuj::<i64>(chunk).ok_or_else(|| int_blad(chunk))?;
            out.insert(n);
        }
    }
    Ok(Some(out))
}

fn int_blad(tekst: &str) -> BladSkryptu {
    BladSkryptu::Nieoczekiwany(Blad::komunikat(
        Rodzaj::ZlaWartosc,
        format!("invalid literal for int() with base 10: {}", system::repr_napisu(tekst)),
    ))
}

fn czytaj_we(spec: &str) -> Result<String, BladSkryptu> {
    if spec == "-" {
        let mut bajty = Vec::new();
        let stdin = io::stdin();
        let mut wejscie = stdin.lock();
        wejscie
            .read_to_end(&mut bajty)
            .map_err(|e| BladSkryptu::Nieoczekiwany(Blad::bez_sciezki(e)))?;
        let tekst = match std::str::from_utf8(&bajty) {
            Ok(s) => s.to_owned(),
            Err(e) => return Err(BladSkryptu::Nieoczekiwany(Blad::utf8(&bajty, e))),
        };
        Ok(przenosne::nowe_linie(&tekst).into_owned())
    } else {
        let p = system::pathlib(Path::new(spec).as_os_str());
        przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)
    }
}

fn urls_z_json(payload: &Value) -> Vec<(String, String)> {
    fn walk(node: &Value, found: &mut Vec<(String, String)>, seen: &mut BTreeSet<String>) {
        match node {
            Value::Object(mapa) => {
                let url_val = ["url", "link", "source_url"]
                    .iter()
                    .filter_map(|k| mapa.get(*k))
                    .find(|v| prawdziwa(v));
                if let Some(Value::String(url)) = url_val
                    && (url.starts_with("http://") || url.starts_with("https://"))
                {
                    let key = normalizuj_url(url);
                    if seen.insert(key) {
                        let raw_title = ["title", "name"]
                            .iter()
                            .filter_map(|k| mapa.get(*k))
                            .find(|v| prawdziwa(v));
                        let title = match raw_title {
                            Some(Value::String(s)) => s.as_str().to_owned(),
                            _ => String::new(),
                        };
                        found.push((url.as_str().to_owned(), title));
                    }
                }
                for v in mapa.values() {
                    walk(v, found, seen);
                }
            }
            Value::Array(items) => {
                for v in items {
                    walk(v, found, seen);
                }
            }
            _ => {}
        }
    }
    let mut found = Vec::new();
    let mut seen = BTreeSet::new();
    walk(payload, &mut found, &mut seen);
    found
}

// -------------------------------------------------------------------------------------- HTML i HTTP

fn zwij_spacje(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut w_spacji = false;
    for c in tekst.chars() {
        if system::py_isspace(c) {
            if !w_spacji {
                wynik.push(' ');
                w_spacji = true;
            }
        } else {
            wynik.push(c);
            w_spacji = false;
        }
    }
    wynik
}

fn znajdz_ascii_ci(haystack: &str, needle: &str) -> Option<usize> {
    let h = haystack.as_bytes();
    let n = needle.as_bytes();
    if n.is_empty() || h.len() < n.len() {
        return None;
    }
    h.windows(n.len())
        .position(|okno| okno.eq_ignore_ascii_case(n))
}

fn usun_skrypty(page: &str) -> String {
    let mut wynik = String::with_capacity(page.len());
    let mut kursor = 0usize;
    let mut szukaj = 0usize;
    while szukaj < page.len() {
        let Some(caps) = OTWARCIE_SKRYPTU_RE.captures(&page[szukaj..]) else {
            break;
        };
        let Some(cale) = caps.get(0) else { break };
        let start = szukaj + cale.start();
        let end = szukaj + cale.end();
        let tag = caps
            .get(1)
            .map(|m| m.as_str().to_ascii_lowercase())
            .unwrap_or_default();
        let zamykajacy = format!("</{tag}>");
        if let Some(po) = znajdz_ascii_ci(&page[end..], &zamykajacy) {
            wynik.push_str(&page[kursor..start]);
            wynik.push(' ');
            kursor = end + po + zamykajacy.len();
            szukaj = kursor;
        } else {
            let krok = page[start..].chars().next().map_or(1, char::len_utf8);
            szukaj = start + krok;
        }
    }
    wynik.push_str(&page[kursor..]);
    wynik
}

/// Prosty fallback `html_na_tekst` (bez trafilatury): usuwa skrypty i style, znaczniki na spację,
/// zwija białe znaki, odkodowuje encje HTML i obcina białe znaki na brzegach.
pub(crate) fn html_na_tekst(raw: &str) -> String {
    let body = usun_skrypty(raw);
    let bez_tagow = TAG_RE.replace_all(&body, " ");
    let spacje = zwij_spacje(&bez_tagow);
    system::py_strip(&html_unescape(&spacje)).to_owned()
}

fn procent_odkoduj(tekst: &str) -> String {
    fn hex_cyfra(b: u8) -> Option<u8> {
        match b {
            b'0'..=b'9' => Some(b - b'0'),
            b'a'..=b'f' => Some(b - b'a' + 10),
            b'A'..=b'F' => Some(b - b'A' + 10),
            _ => None,
        }
    }
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0usize;
    while i < bajty.len() {
        if bajty[i] == b'%'
            && i + 2 < bajty.len()
            && let (Some(h), Some(l)) = (hex_cyfra(bajty[i + 1]), hex_cyfra(bajty[i + 2]))
        {
            wynik.push((h << 4) | l);
            i += 3;
            continue;
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn pobierz_plik(rest: &str) -> Result<Vec<u8>, BladSkryptu> {
    let bez_fragmentu = rest.split('#').next().unwrap_or("");
    let bez_zapytania = bez_fragmentu.split('?').next().unwrap_or("");
    let (authority, path) = if let Some(po) = bez_zapytania.strip_prefix("//") {
        let koniec = po.find('/').unwrap_or(po.len());
        (&po[..koniec], &po[koniec..])
    } else {
        ("", bez_zapytania)
    };
    #[cfg(windows)]
    let sciezka = {
        let mut url = path.to_owned();
        let lokalny = authority.is_empty()
            || authority.eq_ignore_ascii_case("localhost")
            || authority == "127.0.0.1";
        if authority.as_bytes().get(1) == Some(&b':') {
            url = format!("{authority}{url}");
        } else if !lokalny {
            url = format!("//{authority}{url}");
        } else if url.starts_with("///") {
            url = url[1..].to_owned();
        } else {
            if url.starts_with('/') && url.as_bytes().get(2) == Some(&b':') {
                url = url[1..].to_owned();
            }
            if url.as_bytes().get(1) == Some(&b'|') {
                url = format!("{}:{}", &url[..1], &url[2..]);
            }
        }
        procent_odkoduj(&url).replace('/', "\\")
    };
    #[cfg(not(windows))]
    let sciezka = {
        if !matches!(authority, "" | "localhost" | "127.0.0.1") {
            return Err(BladSkryptu::Pobranie(
                "<urlopen error file:// scheme is supported only on localhost>".to_owned(),
            ));
        }
        procent_odkoduj(path)
    };
    let p = PathBuf::from(sciezka);
    let meta = match fs::metadata(&p) {
        Ok(m) => m,
        Err(e) => {
            return Err(BladSkryptu::Pobranie(format!(
                "<urlopen error {}>",
                Blad::systemu(e, &p)
            )));
        }
    };
    if meta.is_dir() {
        let kod = if cfg!(windows) { 5 } else { 21 };
        let e = io::Error::from_raw_os_error(kod);
        return Err(BladSkryptu::Pobranie(format!(
            "<urlopen error {}>",
            Blad::systemu(e, &p)
        )));
    }
    let plik = match File::open(&p) {
        Ok(f) => f,
        Err(e) => {
            return Err(BladSkryptu::Pobranie(format!(
                "<urlopen error {}>",
                Blad::systemu(e, &p)
            )));
        }
    };
    let mut bufor = Vec::new();
    let mut czytnik = plik.take(8_000_000);
    if let Err(e) = czytnik.read_to_end(&mut bufor) {
        return Err(BladSkryptu::Pobranie(format!(
            "<urlopen error {}>",
            Blad::systemu(e, &p)
        )));
    }
    Ok(bufor)
}

fn charset_z_content_type(typ: &str) -> Option<String> {
    for czesc in typ.split(';').skip(1) {
        if let Some((klucz, wartosc)) = czesc.split_once('=')
            && klucz.trim().eq_ignore_ascii_case("charset")
        {
            let v = wartosc.trim().trim_matches('"');
            if !v.is_empty() {
                return Some(v.to_ascii_lowercase());
            }
        }
    }
    None
}

fn pobierz_http(url: &str, ua: &str) -> Result<(Vec<u8>, Option<String>), BladSkryptu> {
    let agent = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(40))
        .timeout_read(Duration::from_secs(40))
        .timeout_write(Duration::from_secs(40))
        .redirects(10)
        .build();
    let odp = match agent
        .get(url)
        .set("User-Agent", ua)
        .set("Accept-Encoding", "identity")
        .call()
    {
        Ok(odp) => odp,
        Err(ureq::Error::Status(kod, odp)) => {
            return Err(BladSkryptu::Pobranie(format!(
                "HTTP Error {kod}: {}",
                odp.status_text()
            )));
        }
        Err(ureq::Error::Transport(t)) => {
            return Err(BladSkryptu::Pobranie(format!("<urlopen error {t}>")));
        }
    };
    let charset = odp.header("Content-Type").and_then(charset_z_content_type);
    let mut bufor = Vec::new();
    let mut czytnik = odp.into_reader().take(8_000_000);
    if let Err(e) = czytnik.read_to_end(&mut bufor) {
        return Err(BladSkryptu::Pobranie(format!(
            "<urlopen error {}>",
            Blad::bez_sciezki(e)
        )));
    }
    Ok((bufor, charset))
}

fn podziel_typ(url: &str) -> Option<(String, &str)> {
    let i = url.find(':')?;
    let przed = &url[..i];
    if przed.is_empty() || przed.contains('/') {
        return None;
    }
    Some((przed.to_lowercase(), &url[i + 1..]))
}

/// Pobiera surowe bajty URL-a (http, https albo `file:`) i zwraca charset z nagłówka.
pub(crate) fn pobierz_surowe(url: &str, ua: &str) -> Result<(Vec<u8>, Option<String>), BladSkryptu> {
    let (schemat, reszta) = match podziel_typ(url) {
        Some(p) => p,
        None => {
            return Err(BladSkryptu::Pobranie(format!(
                "unknown url type: {}",
                system::repr_napisu(url)
            )));
        }
    };
    match schemat.as_str() {
        "file" => Ok((pobierz_plik(reszta)?, None)),
        "http" | "https" => pobierz_http(url, ua),
        _ => Err(BladSkryptu::Pobranie(format!(
            "<urlopen error unknown url type: {schemat}>"
        ))),
    }
}

pub(crate) fn dekoduj_tekst(bajty: &[u8], charset: Option<&str>) -> String {
    match charset {
        None => String::from_utf8_lossy(bajty).into_owned(),
        Some(c) => {
            let typ = format!("text/plain; charset={c}");
            profiles_seo_check::odpowiedz_tekst(bajty, &typ)
        }
    }
}

fn archiwizuj(path: &Path, url: &str) -> Result<Option<(String, String)>, BladSkryptu> {
    let (raw, charset) = match pobierz_surowe(url, UA_ARCHIWUM) {
        Ok(v) => v,
        Err(BladSkryptu::Pobranie(komunikat)) => {
            wypisz_stderr(&format!("archiwizacja nieudana: {komunikat}\n"));
            return Ok(None);
        }
        Err(inne) => return Err(inne),
    };
    let digest = sha256_hex(url.as_bytes());
    let krotki = &digest[..16];
    let katalog = system::pathlib(rodzic_pathlib(path).join("archiwum").as_os_str());
    fs::create_dir_all(&katalog).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, &katalog)))?;
    let html_path = katalog.join(format!("{krotki}.html"));
    let txt_path = katalog.join(format!("{krotki}.txt"));
    fs::write(&html_path, &raw).map_err(|e| BladSkryptu::Nieoczekiwany(Blad::systemu(e, &html_path)))?;
    let wejsciowy = dekoduj_tekst(&raw, charset.as_deref());
    let tekst = html_na_tekst(&wejsciowy);
    zapisz_tekst_python(&txt_path, &tekst)?;
    Ok(Some((
        format!("archiwum/{krotki}.html"),
        format!("archiwum/{krotki}.txt"),
    )))
}

// ------------------------------------------------------------------------------------------- CLI

pub(crate) fn akcja_pomocy() -> Value {
    akcja_opcji(
        &["-h", "--help"],
        "help",
        "_HelpAction",
        "str",
        None,
        Value::String("==SUPPRESS==".to_owned()),
        Some("show this help message and exit"),
    )
}

fn akcja_pozycyjna(dest: &str, nargs: Option<&str>, typ: &str, wymagane: bool, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": [],
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": null,
        "wymagane": wymagane,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": null
    })
}

pub(crate) fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    akcja: &str,
    typ: &str,
    wybory: Option<&[&str]>,
    domyslna: Value,
    pomoc: Option<&str>,
) -> Value {
    let nargs = if matches!(akcja, "_StoreTrueAction" | "_HelpAction") {
        Value::String("0".to_owned())
    } else {
        Value::Null
    };
    let wybory_val = match wybory {
        Some(lista) => json!(lista),
        None => Value::Null,
    };
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": nargs,
        "metavar": null,
        "wybory": wybory_val,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": akcja,
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_opcji_wymagana(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    pomoc: Option<&str>,
) -> Value {
    let mut akcja = akcja_opcji(flagi, dest, "_StoreAction", typ, None, Value::Null, pomoc);
    if let Some(mapa) = akcja.as_object_mut() {
        mapa.insert("wymagane".to_owned(), Value::Bool(true));
    }
    akcja
}

pub(crate) fn dziecko(nazwa: &str, pomoc: &str, parser: Value) -> Value {
    json!({
        "nazwa": nazwa,
        "aliasy": [],
        "pomoc": pomoc,
        "parser": parser
    })
}

fn parser_podpolecenia(nazwa: &str, grupy: Vec<Value>) -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": format!("jarvo skrypt sources {nazwa}"),
        "opis": null,
        "skroty": true,
        "wykluczenia": [],
        "grupy": grupy
    })
}

fn grupy_render() -> Vec<Value> {
    vec![json!({
        "tytul": "options",
        "akcje": [
            akcja_pomocy(),
            akcja_opcji(
                &["--styl"],
                "styl",
                "_StoreAction",
                "str",
                Some(&["lista", "dowody"][..]),
                Value::String("lista".to_owned()),
                Some("dowody: pod każdym źródłem jego cytaty z linkiem podświetlenia")
            ),
            akcja_opcji(
                &["--only"],
                "only",
                "_StoreAction",
                "str",
                None,
                Value::Null,
                Some("numery, np. 1,3,5-7")
            ),
            akcja_opcji(
                &["--cited-in"],
                "cited_in",
                "_StoreAction",
                "str",
                None,
                Value::Null,
                Some("tylko numery cytowane w tym raporcie")
            ),
            akcja_opcji(
                &["--replace-in"],
                "replace_in",
                "_StoreAction",
                "str",
                None,
                Value::Null,
                Some("podmienia blok „Źródła” w tym raporcie (cytowane w nim numery)")
            )
        ]
    })]
}

fn schemat_rejestru() -> Value {
    let reset = parser_podpolecenia(
        "reset",
        vec![json!({
            "tytul": "options",
            "akcje": [akcja_pomocy()]
        })],
    );

    let add = parser_podpolecenia(
        "add",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("urls", Some("+"), "str", true, None)]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(&["--tier"], "tier", "_StoreAction", "str", Some(&TIERS[..]), Value::Null, None),
                    akcja_opcji(&["--type"], "type", "_StoreAction", "str", Some(&TYPY[..]), Value::Null, None),
                    akcja_opcji(
                        &["--date"],
                        "date",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("data publikacji RRRR-MM-DD")
                    ),
                    akcja_opcji(&["--title"], "title", "_StoreAction", "str", None, Value::Null, None),
                    akcja_opcji(&["--note"], "note", "_StoreAction", "str", None, Value::Null, None),
                    akcja_opcji(
                        &["--tekst"],
                        "tekst",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("plik z przeczytaną treścią (PDF, transkrypcja…), dowód do cytatów")
                    ),
                    akcja_opcji(
                        &["--archive"],
                        "archive",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("lokalna kopia HTML i tekstu w archiwum/")
                    ),
                    akcja_opcji(
                        &["--json"],
                        "json",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        None
                    )
                ]
            }),
        ],
    );

    let ingest = parser_podpolecenia(
        "ingest",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("file", None, "str", true, Some("plik JSON albo - (stdin)"))]
            }),
            json!({
                "tytul": "options",
                "akcje": [akcja_pomocy()]
            }),
        ],
    );

    let quote = parser_podpolecenia(
        "quote",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("id", None, "int", true, None)]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji_wymagana(
                        &["--text"],
                        "text",
                        "str",
                        Some("dokładne słowa skopiowane z tekstu strony")
                    ),
                    akcja_opcji(
                        &["--from"],
                        "evidence",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("plik z tekstem strony albo - (domyślnie zapisany tekst źródła)")
                    )
                ]
            }),
        ],
    );

    let list = parser_podpolecenia(
        "list",
        vec![json!({
            "tytul": "options",
            "akcje": [
                akcja_pomocy(),
                akcja_opcji(&["--min-tier"], "min_tier", "_StoreAction", "str", Some(&TIERS[..]), Value::Null, None),
                akcja_opcji(&["--json"], "json", "_StoreTrueAction", "str", None, Value::Bool(false), None)
            ]
        })],
    );

    let render = parser_podpolecenia("render", grupy_render());
    let cite = parser_podpolecenia("cite", grupy_render());

    let verify = parser_podpolecenia(
        "verify",
        vec![
            json!({
                "tytul": "positional arguments",
                "akcje": [akcja_pozycyjna("draft", None, "str", true, None)]
            }),
            json!({
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--strict"],
                        "strict",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("ostrzeżenia też zatrzymują")
                    ),
                    akcja_opcji(
                        &["--min-coverage"],
                        "min_coverage",
                        "_StoreAction",
                        "float",
                        None,
                        Value::Null,
                        Some("wymagany udział zdań z pochodzeniem, np. 0.5")
                    ),
                    akcja_opcji(
                        &["--dowody"],
                        "dowody",
                        "_StoreTrueAction",
                        "str",
                        None,
                        Value::Bool(false),
                        Some("każde cytowane źródło musi mieć cytat-dowód")
                    )
                ]
            }),
        ],
    );

    let dzieci = vec![
        dziecko("reset", "czysty rejestr na nowe zlecenie", reset),
        dziecko("add", "rejestruje źródło (albo kilka), wypisuje numery", add),
        dziecko("ingest", "rejestruje każdy URL z wyniku narzędzia (JSON)", ingest),
        dziecko("quote", "dołącza dosłowny cytat-dowód do źródła", quote),
        dziecko("list", "pokazuje rejestr", list),
        dziecko("render", "blok „## Źródła” z rejestru", render),
        dziecko("cite", "blok „## Źródła” z rejestru (to samo co render)", cite),
        dziecko("verify", "sprawdza cytowania raportu z rejestrem", verify),
    ];
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "jarvo skrypt sources",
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
                    "dzieci": dzieci,
                    "akcja": "_SubParsersAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--rejestr"],
                        "rejestr",
                        "_StoreAction",
                        "str",
                        None,
                        Value::Null,
                        Some("plik rejestru (zamiast $JARVO_REJESTR_ZRODEL i out/zrodla.json)")
                    )
                ]
            }
        ]
    })
}

fn przesun_rejestr(argv: &[String]) -> Vec<String> {
    let mut args: Vec<String> = argv.to_vec();
    let mut i = 0usize;
    while i < args.len() {
        let arg = args[i].clone();
        if arg.starts_with("--rejestr=") || (arg == "--rejestr" && i + 1 < args.len()) {
            let (val, ile) = if let Some((_, v)) = arg.split_once('=') {
                (v.to_owned(), 1)
            } else {
                (args[i + 1].clone(), 2)
            };
            args.drain(i..i + ile);
            args.insert(0, val);
            args.insert(0, "--rejestr".to_owned());
            break;
        }
        i += 1;
    }
    args
}

fn pobierz_sources(data: &Map<String, Value>) -> Vec<Map<String, Value>> {
    let mut sources: Vec<Map<String, Value>> = data
        .get("sources")
        .and_then(Value::as_array)
        .map(|lista| lista.iter().filter_map(Value::as_object).cloned().collect())
        .unwrap_or_default();
    sources.sort_by_key(|s| id_wpisu(s).unwrap_or(0));
    sources
}

fn glowny(argv: &[String]) -> Result<i32, BladSkryptu> {
    let args = przesun_rejestr(argv);
    let pola = match parsuj_skrypt(&schemat_rejestru(), &args) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return Ok(kod),
        Err(blad) => return Err(BladSkryptu::Nieoczekiwany(blad)),
    };
    let rejestr_arg = pola.get("rejestr").and_then(Value::as_str);
    let path = sciezka_rejestru(rejestr_arg)?;
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or_default();

    if cmd == "reset" {
        {
            let _zamek = ZamekRejestru::nowy(&path)?;
            let mut dane = Map::new();
            dane.insert("version".to_owned(), Value::Number(WERSJA.into()));
            dane.insert("sources".to_owned(), Value::Array(Vec::new()));
            zapisz_rejestr(&path, &dane)?;
        }
        let strony = system::pathlib(rodzic_pathlib(&path).join("strony").as_os_str());
        if let Ok(meta) = fs::symlink_metadata(&strony)
            && meta.file_type().is_dir()
        {
            let _ = fs::remove_dir_all(&strony);
        }
        wypisz_stdout(&format!("rejestr wyczyszczony: {}\n", tekst_sciezki(&path)));
        return Ok(0);
    }

    if cmd == "add" {
        let urls: Vec<String> = match pola.get("urls") {
            Some(Value::Array(lista)) => lista
                .iter()
                .filter_map(Value::as_str)
                .map(str::to_owned)
                .collect(),
            _ => Vec::new(),
        };
        let tekst = match pola.get("tekst").and_then(Value::as_str).filter(|s| !s.is_empty()) {
            Some(sciezka) => Some(czytaj_we(sciezka)?),
            None => None,
        };
        let meta = Meta {
            tier: pola.get("tier").and_then(Value::as_str),
            typ: pola.get("type").and_then(Value::as_str),
            date: pola.get("date").and_then(Value::as_str),
            note: pola.get("note").and_then(Value::as_str),
        };
        let title = pola.get("title").and_then(Value::as_str);
        let entries = add_sources(&path, &urls, title, &meta, tekst.as_deref(), true)?;
        let archive = pola.get("archive").and_then(Value::as_bool).unwrap_or(false);
        if archive {
            for e in &entries {
                let url = e.get("url").and_then(Value::as_str).unwrap_or_default();
                let id = e.get("id").and_then(wartosc_id).unwrap_or(0);
                if let Some((html, txt)) = archiwizuj(&path, url)? {
                    aktualizuj_wpis(
                        &path,
                        id,
                        &[
                            ("archive", Value::String(html)),
                            ("archiwum_tekst", Value::String(txt)),
                        ],
                    )?;
                }
            }
        }
        let dane = wczytaj_rejestr(&path)?;
        let final_entries: Vec<Map<String, Value>> = {
            let sources_arr = dane
                .get("sources")
                .and_then(Value::as_array)
                .map(Vec::as_slice)
                .unwrap_or(&[]);
            entries
                .iter()
                .filter_map(|e| {
                    let id = e.get("id");
                    sources_arr
                        .iter()
                        .find(|s| s.get("id") == id)
                        .and_then(Value::as_object)
                        .cloned()
                })
                .collect()
        };
        let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
        if json_flag {
            let arr = Value::Array(final_entries.into_iter().map(Value::Object).collect());
            wypisz_stdout(&format!("{}\n", dumps(&arr, false, false, Some(2))));
        } else {
            let mut out = String::new();
            for e in &final_entries {
                let id = e.get("id").map(tekst_pythona).unwrap_or_default();
                let url = e.get("url").map(tekst_pythona).unwrap_or_default();
                out.push_str(&format!("[{id}] {url}\n"));
            }
            wypisz_stdout(&out);
        }
        return Ok(0);
    }

    if cmd == "ingest" {
        let plik = pola.get("file").and_then(Value::as_str).unwrap_or_default();
        let tekst = czytaj_we(plik)?;
        let payload = match parsuj_json(&tekst) {
            Ok(v) => v,
            Err(e @ Blad::Json { .. }) => {
                wypisz_stderr(&format!("błąd: to nie jest poprawny JSON ({e})\n"));
                return Ok(2);
            }
            Err(e) => return Err(BladSkryptu::Nieoczekiwany(e)),
        };
        let pairs = urls_z_json(&payload);
        if pairs.is_empty() {
            wypisz_stderr("brak adresów w danych\n");
            return Ok(1);
        }
        let meta = Meta::default();
        let mut out = String::new();
        for (url, title) in pairs {
            let title_opt = if title.is_empty() { None } else { Some(title.as_str()) };
            let entries = add_sources(&path, &[url], title_opt, &meta, None, false)?;
            if let Some(e) = entries.first() {
                let id = e.get("id").map(tekst_pythona).unwrap_or_default();
                let url_wpis = e.get("url").map(tekst_pythona).unwrap_or_default();
                out.push_str(&format!("[{id}] {url_wpis}\n"));
            }
        }
        wypisz_stdout(&out);
        return Ok(0);
    }

    let data = wczytaj_rejestr(&path)?;
    let sources = pobierz_sources(&data);

    if cmd == "quote" {
        let id = pola.get("id").and_then(wartosc_id).unwrap_or(0);
        let Some(entry) = sources
            .iter()
            .find(|s| s.get("id").is_some_and(|v| id_rowny(v, id)))
        else {
            return Err(BladSkryptu::SystemExit(format!(
                "błąd: w rejestrze nie ma źródła [{id}]"
            )));
        };
        let evidence = match pola
            .get("evidence")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty())
        {
            Some(sciezka) => Some(czytaj_we(sciezka)?),
            None => tekst_dowodu(&path, entry)?,
        };
        let Some(evidence) = evidence else {
            let url = entry.get("url").and_then(Value::as_str).unwrap_or_default();
            return Err(BladSkryptu::SystemExit(format!(
                "błąd: źródło [{id}] nie ma zapisanego tekstu; przeczytaj je: jarvo skrypt extract {url} (albo add {url} --tekst plik.txt)"
            )));
        };
        let text = pola.get("text").and_then(Value::as_str).unwrap_or_default();
        let entry = dolacz_cytat(&path, id, text, &evidence)?;
        let n = entry
            .get("quotes")
            .and_then(Value::as_array)
            .map_or(0, Vec::len);
        wypisz_stdout(&format!("[{id}] cytat zapisany (cytatów: {n})\n"));
        return Ok(0);
    }

    if cmd == "list" {
        let limit = match pola.get("min_tier").and_then(Value::as_str) {
            Some(tier) => Some(
                TIERS
                    .iter()
                    .position(|t| *t == tier)
                    .ok_or_else(|| int_blad(tier))?,
            ),
            None => None,
        };
        let picked: Vec<&Map<String, Value>> = sources
            .iter()
            .filter(|s| match limit {
                None => true,
                Some(lim) => s
                    .get("tier")
                    .and_then(Value::as_str)
                    .and_then(|t| TIERS.iter().position(|x| *x == t))
                    .is_some_and(|idx| idx <= lim),
            })
            .collect();
        let json_flag = pola.get("json").and_then(Value::as_bool).unwrap_or(false);
        if json_flag {
            let arr = Value::Array(picked.iter().map(|s| Value::Object((*s).clone())).collect());
            wypisz_stdout(&format!("{}\n", dumps(&arr, false, false, Some(2))));
        } else if sources.is_empty() {
            wypisz_stdout(&format!("rejestr jest pusty: {}\n", tekst_sciezki(&path)));
        } else {
            let mut out = String::new();
            for s in picked {
                let stan = if s.get("tekst").is_some_and(prawdziwa)
                    || s.get("archiwum_tekst").is_some_and(prawdziwa)
                {
                    "przeczytane"
                } else {
                    "tylko wynik wyszukiwania"
                };
                let nq = s.get("quotes").and_then(Value::as_array).map_or(0, Vec::len);
                let id = s.get("id").map(tekst_pythona).unwrap_or_default();
                let tier = s
                    .get("tier")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let typ = s
                    .get("type")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let date = s
                    .get("date")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "?".to_owned());
                let title = s
                    .get("title")
                    .filter(|v| prawdziwa(v))
                    .map(tekst_pythona)
                    .unwrap_or_default();
                let url = s.get("url").map(tekst_pythona).unwrap_or_default();
                let mut linia = format!("[{id}] {tier} {typ} {date} {title} {url} ({stan}");
                if nq > 0 {
                    linia.push_str(&format!(", cytatów: {nq})"));
                } else {
                    linia.push(')');
                }
                out.push_str(&linia);
                out.push('\n');
            }
            wypisz_stdout(&out);
        }
        return Ok(0);
    }

    if cmd == "render" || cmd == "cite" {
        let styl = pola.get("styl").and_then(Value::as_str).unwrap_or("lista");
        let mut only = parsuj_only(pola.get("only").and_then(Value::as_str))?;
        let replace_in = pola
            .get("replace_in")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let cited_in = pola
            .get("cited_in")
            .and_then(Value::as_str)
            .filter(|s| !s.is_empty());
        let draft_for_ids = replace_in.or(cited_in);
        if let Some(draft) = draft_for_ids {
            let p = system::pathlib(Path::new(draft).as_os_str());
            let tekst = przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)?;
            let (prose, _) = podziel_szkic(&tekst);
            let cited: BTreeSet<i64> = cytowania(&prose).into_iter().collect();
            only = match only {
                None => Some(cited),
                Some(zbior) => Some(zbior.intersection(&cited).copied().collect()),
            };
        }
        let block = render_sources(&sources, styl, only.as_ref());
        if block.is_empty() {
            wypisz_stderr("brak źródeł do wypisania\n");
            return Ok(1);
        }
        if let Some(replace) = replace_in {
            let target = system::pathlib(Path::new(replace).as_os_str());
            let tekst = przenosne::czytaj_tekst(&target, Kodowanie::Utf8, 10).map_err(BladSkryptu::Nieoczekiwany)?;
            let body = bez_bloku_zrodel(&tekst);
            let nowy = format!("{}\n\n{block}\n", body.trim_end_matches('\n'));
            zapisz_tekst_python(&target, &nowy)?;
            wypisz_stdout(&format!(
                "blok „Źródła” podmieniony w {}\n",
                tekst_sciezki(&target)
            ));
            return Ok(0);
        }
        wypisz_stdout(&format!("{block}\n"));
        return Ok(0);
    }

    if cmd == "verify" {
        let draft = pola.get("draft").and_then(Value::as_str).unwrap_or_default();
        let draft_path = system::pathlib(Path::new(draft).as_os_str());
        if !draft_path.is_file() {
            wypisz_stderr(&format!("błąd: nie ma pliku {}\n", tekst_sciezki(&draft_path)));
            return Ok(2);
        }
        let strict = pola.get("strict").and_then(Value::as_bool).unwrap_or(false);
        let min_coverage = pola.get("min_coverage").and_then(Value::as_f64);
        let dowody = pola.get("dowody").and_then(Value::as_bool).unwrap_or(false);
        let (code, errors, warnings) =
            weryfikuj_szkic(&draft_path, &sources, strict, min_coverage, dowody)?;
        let mut out = String::new();
        for w in &warnings {
            if let Some(reszta) = w.strip_prefix("stats: ") {
                out.push_str(&format!("info: {reszta}\n"));
            } else {
                out.push_str(&format!("uwaga: {w}\n"));
            }
        }
        wypisz_stdout(&out);
        let mut err = String::new();
        for e in &errors {
            err.push_str(&format!("BŁĄD: {e}\n"));
        }
        wypisz_stderr(&err);
        wypisz_stdout(if code == 0 {
            "cytowania OK\n"
        } else {
            "sprawdzenie nieudane\n"
        });
        return Ok(code);
    }

    Ok(2)
}

/// Uruchamia `jarvo skrypt sources` z argumentami bez nazwy programu (`sys.argv[1:]`); zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(BladSkryptu::SystemExit(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Err(BladSkryptu::Pobranie(komunikat)) => {
            wypisz_stderr(&format!("{komunikat}\n"));
            1
        }
        Err(BladSkryptu::Nieoczekiwany(blad)) => {
            wypisz_blad(&blad);
            1
        }
    }
}
