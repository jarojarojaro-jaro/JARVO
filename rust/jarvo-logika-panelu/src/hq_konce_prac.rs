//! Końce prac rozmówcy omp (docs/HQ.md „Koniec pracy na osi rozmowy”): podagent, praca w tle albo pomocnik skończył,
//! padł albo został zatrzymany. Czujnik wykrywa koniec, panel dopisuje go do rozmowy, a stan w bazie pilnuje, żeby
//! po starcie od nowa niczego nie zabrakło i nic nie stało dwa razy.

use std::fs;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use crate::hq_prace_w_tle::Zrodlo;

/// Tyle wstecz od ostatniego zapisanego końca czujnik sprawdza po starcie; powtórkę odrzuca klucz wpisu.
pub const ZAPAS_S: f64 = 600.0;
/// Przerwana tura, która w tym czasie rusza dalej, nie jest końcem pracy.
pub const ZWLOKA_S: f64 = 3.0;
/// Po nieudanym zapisie następna próba.
pub const PONOW_S: f64 = 5.0;
const WYNIK_MAKS: usize = 20_000;
const SKROT_MAKS: usize = 300;
/// Zdanie kończące się wcześniej zostawiłoby sam początek, np. „Gotowe.”.
const SKROT_MIN: usize = 80;
const LINKOW: usize = 3;
const OGON_SESJI: u64 = 4 * 1024 * 1024;

/// Jeden koniec pracy, gotowy do wpisu w rozmowie.
#[derive(Debug, Clone, PartialEq)]
pub struct KoniecPracy {
    /// Stały klucz końca: ten sam po restarcie, inny po wznowieniu.
    pub klucz: String,
    pub nazwa: String,
    pub opis: String,
    /// „gotowe”, „blad”, „przerwany” albo „koniec” (skończone, kod wyjścia nieznany).
    pub stan: String,
    pub od: Option<f64>,
    pub kiedy: f64,
    pub kod: Option<i32>,
    pub wynik: String,
    /// Wynik to koniec logu programu, a nie odpowiedź agenta.
    pub log: bool,
    /// Jednostka systemd, z której dziennika panel doczyta wynik.
    pub dziennik: Option<String>,
}

impl KoniecPracy {
    /// Pola `dane` wpisu; teksty muszą być już bez sekretów.
    pub fn dane(&self) -> Map<String, Value> {
        let wynik: String = self.wynik.trim().chars().take(WYNIK_MAKS).collect();
        let skrot = if self.log {
            skrot_logu(&wynik)
        } else {
            skrot_wyniku(&wynik)
        };
        let mut m = Map::new();
        m.insert("typ".to_owned(), json!("koniec_pracy"));
        m.insert("nazwa".to_owned(), json!(self.nazwa));
        m.insert("opis".to_owned(), json!(self.opis));
        m.insert("stan".to_owned(), json!(self.stan));
        m.insert("od".to_owned(), json!(self.od));
        m.insert("koniec".to_owned(), json!(self.kiedy));
        if let Some(kod) = self.kod.filter(|k| *k != 0) {
            m.insert("kod".to_owned(), json!(kod));
        }
        m.insert("skrot".to_owned(), json!(skrot));
        m.insert("linki".to_owned(), json!(linki(&wynik)));
        m.insert("log".to_owned(), json!(self.log));
        m.insert("wynik".to_owned(), json!(wynik));
        m
    }

    /// Wpis zwykłym zdaniem: podgląd rozmowy i eksport.
    pub fn zdanie(&self, skrot: &str) -> String {
        let co = match self.stan.as_str() {
            "blad" => "padł",
            "przerwany" => "zatrzymany",
            _ => "skończył",
        };
        format!("{}: {co}. {skrot}", self.nazwa).trim_end().to_owned()
    }
}

/// Stan końców rozmówcy między startami panelu.
#[derive(Debug, Clone, Default)]
pub struct StanKoncow {
    /// Końce sprzed tej chwili są załatwione.
    pub od: f64,
    /// Katalog podagentów ostatnio obserwowanej sesji.
    pub katalog: Option<String>,
    /// Prace, które panel widział żywe (`zapis_pracy`).
    pub prace: Vec<Value>,
    pub kolejka: Vec<KoniecPracy>,
    /// Następna próba po nieudanym zapisie.
    pub ponow: f64,
    pub do_zapisu: bool,
}

impl StanKoncow {
    /// `zapis` z poprzedniego startu; bez niego liczą się dopiero końce od teraz.
    pub fn z_zapisu(zapis: Option<Value>, teraz: f64) -> Self {
        let z = zapis.unwrap_or(Value::Null);
        StanKoncow {
            od: z["od"].as_f64().unwrap_or(teraz),
            katalog: z["katalog"].as_str().map(str::to_owned),
            prace: z["prace"].as_array().cloned().unwrap_or_default(),
            kolejka: Vec::new(),
            ponow: 0.0,
            do_zapisu: z.is_null(),
        }
    }

    pub fn dodaj(&mut self, konce: Vec<KoniecPracy>) {
        for k in konce {
            if !self.kolejka.iter().any(|x| x.klucz == k.klucz) {
                self.kolejka.push(k);
                self.kolejka.sort_by(|a, b| a.kiedy.total_cmp(&b.kiedy));
            }
        }
    }

    pub fn zapis(&self) -> Value {
        json!({"od": self.od, "katalog": self.katalog, "prace": self.prace})
    }
}

/// Praca, którą panel widział żywą, w zapisie między startami.
pub fn zapis_pracy(nr: &str, od: i64, nazwa: &str, opis: &str, zrodlo: Option<&Zrodlo>) -> Value {
    let (rodzaj, gdzie) = match zrodlo {
        Some(Zrodlo::Sesja(p)) => ("sesja", p.to_string_lossy().into_owned()),
        Some(Zrodlo::Log(p)) => ("log", p.to_string_lossy().into_owned()),
        Some(Zrodlo::Dziennik(j)) => ("dziennik", j.clone()),
        None => ("", String::new()),
    };
    json!({"nr": nr, "od": od, "nazwa": nazwa, "opis": opis, "zrodlo": rodzaj, "gdzie": gdzie})
}

pub fn zrodlo_z_zapisu(v: &Value) -> Option<Zrodlo> {
    let gdzie = v["gdzie"].as_str().filter(|g| !g.is_empty())?;
    Some(match v["zrodlo"].as_str()? {
        "sesja" => Zrodlo::Sesja(PathBuf::from(gdzie)),
        "log" => Zrodlo::Log(PathBuf::from(gdzie)),
        "dziennik" => Zrodlo::Dziennik(gdzie.to_owned()),
        _ => return None,
    })
}

/// Tekst odpowiedzi albo błędu z wpisu asystenta w transkrypcie omp.
pub fn tekst_odpowiedzi(ln: &[u8]) -> String {
    let Ok(v) = serde_json::from_slice::<Value>(ln) else {
        return String::new();
    };
    let m = &v["message"];
    if let Some(blad) = m["errorMessage"].as_str().filter(|_| m["stopReason"] == "error") {
        return tekst_bledu(blad);
    }
    match &m["content"] {
        Value::String(t) => t.clone(),
        Value::Array(bloki) => bloki
            .iter()
            .filter(|b| b["type"] == "text")
            .filter_map(|b| b["text"].as_str())
            .collect::<Vec<_>>()
            .join("\n\n"),
        _ => String::new(),
    }
}

/// Dostawca opakowuje powód w JSON („429 {"error":{"message":…}}”); właściciel ma zobaczyć samo zdanie.
fn tekst_bledu(blad: &str) -> String {
    let Some(i) = blad.find('{') else {
        return blad.to_owned();
    };
    let wpis: Value = serde_json::Deserializer::from_str(&blad[i..])
        .into_iter()
        .next()
        .and_then(Result::ok)
        .unwrap_or(Value::Null);
    let zdanie = [&wpis["error"]["message"], &wpis["message"]]
        .into_iter()
        .find_map(Value::as_str);
    match zdanie {
        Some(z) => format!("{} {z}", blad[..i].trim()).trim().to_owned(),
        None => blad.to_owned(),
    }
}

/// Ostatnia odpowiedź agenta z końca transkryptu.
pub fn ostatnia_odpowiedz(plik: &Path) -> String {
    let mut dane = Vec::new();
    let odczyt = fs::File::open(plik).and_then(|mut f| {
        let od = f.metadata()?.len().saturating_sub(OGON_SESJI);
        f.seek(SeekFrom::Start(od))?;
        f.take(OGON_SESJI).read_to_end(&mut dane)
    });
    if odczyt.is_err() {
        return String::new();
    }
    dane.split(|b| *b == b'\n')
        .rev()
        .filter(|ln| memchr::memmem::find(&ln[..ln.len().min(1024)], b"\"role\":\"assistant\"").is_some())
        .map(tekst_odpowiedzi)
        .find(|t| !t.trim().is_empty())
        .unwrap_or_default()
}

fn wzor(w: &str) -> Regex {
    Regex::new(w).expect("wzór skrótu wyniku")
}

static LINK_MD: LazyLock<Regex> = LazyLock::new(|| wzor(r"!?\[([^\]]*)\]\([^)\s]*\)"));
static ADRES: LazyLock<Regex> = LazyLock::new(|| wzor(r#"https?://[^\s<>"'`\])|]+"#));
static POCZATEK_WIERSZA: LazyLock<Regex> =
    LazyLock::new(|| wzor(r"^(?:#{1,6}\s+|>\s*|[-*+•]\s+(?:\[[ xX]\]\s+)?|\d{1,3}[.)]\s+)+"));
static SCIEZKA: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?:[a-z][a-z0-9+-]*://|~/|\.{1,2}/|/)[\w.@%+~-]+(?:/[\w.@%+~-]*)*|[\w.@%+~-]+(?:/[\w.@%+~-]+){2,}/?|[\w.@%+~-]+/[\w@%+~-]+\.[A-Za-z]\w{0,5}\b",
    )
});

/// Adresy http z wyniku, bez powtórzeń i bez adresów tego komputera.
pub fn linki(wynik: &str) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for m in ADRES.find_iter(wynik) {
        let adres = m.as_str().trim_end_matches(KONIEC_ADRESU);
        let host = host(adres);
        if host.is_empty() || host == "localhost" || host == "0.0.0.0" || host.starts_with("127.") {
            continue;
        }
        if !out.iter().any(|x| x == adres) {
            out.push(adres.to_owned());
        }
        if out.len() == LINKOW {
            break;
        }
    }
    out
}

/// Znaki zdania i Markdownu po adresie.
const KONIEC_ADRESU: [char; 8] = ['.', ',', ';', ':', '!', '?', '*', '_'];

fn host(adres: &str) -> &str {
    let bez_schematu = adres.split("://").nth(1).unwrap_or("");
    bez_schematu.split(['/', ':', '?', '#']).next().unwrap_or("")
}

/// Sama nazwa zamiast ścieżki: „raport w ~/praca/x/RAPORT.md” to „raport w RAPORT.md”.
fn bez_sciezek(tekst: &str) -> String {
    SCIEZKA
        .replace_all(tekst, |c: &regex::Captures<'_>| {
            let cala = &c[0];
            let przed = tekst[..c.get(0).map_or(0, |m| m.start())].chars().next_back();
            // „/” w środku słowa albo daty („PL/EN”, „24/12”) nie zaczyna ścieżki
            let w_slowie = cala.starts_with('/') && przed.is_some_and(char::is_alphanumeric);
            if w_slowie || !cala.contains(char::is_alphabetic) {
                return cala.to_owned();
            }
            // kropka po ścieżce kończy zdanie, a nie nazwę („leży w ~/x/raporty/.”)
            let sciezka = cala.trim_end_matches('.');
            let nazwa = sciezka.trim_end_matches('/').rsplit('/').next().unwrap_or(sciezka);
            format!("{nazwa}{}", &cala[sciezka.len()..])
        })
        .into_owned()
}

/// Adres w zdaniu zostaje samą nazwą strony; cały jest obok jako link.
fn bez_adresow(tekst: &str) -> String {
    ADRES
        .replace_all(tekst, |c: &regex::Captures<'_>| {
            let adres = c[0].trim_end_matches(KONIEC_ADRESU);
            format!("{}{}", host(adres), &c[0][adres.len()..])
        })
        .into_owned()
}

/// Wiersz bez znaków Markdownu; ścieżka i adres zostają samą nazwą.
pub(crate) fn zwykly_tekst(wiersz: &str) -> String {
    let t = POCZATEK_WIERSZA.replace(wiersz, "");
    let t = LINK_MD.replace_all(&t, "$1");
    let t = bez_adresow(&t);
    let t = bez_sciezek(&t.replace("**", "").replace("__", "").replace(['`', '*'], ""));
    t.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Pierwsze zdania wyniku zwykłym tekstem.
pub fn skrot_wyniku(wynik: &str) -> String {
    let mut out = String::new();
    let mut kod = false;
    for wiersz in wynik.lines().map(str::trim) {
        if wiersz.starts_with("```") || wiersz.starts_with("~~~") {
            kod = !kod;
            continue;
        }
        if kod || wiersz.starts_with('|') || !wiersz.chars().any(char::is_alphanumeric) {
            continue;
        }
        let t = zwykly_tekst(wiersz);
        if t.is_empty() {
            continue;
        }
        if !out.is_empty() {
            if !out.ends_with(['.', '!', '?', ':', ';', ',', '…']) {
                out.push('.');
            }
            out.push(' ');
        }
        out.push_str(&t);
        if out.chars().count() > SKROT_MAKS {
            break;
        }
    }
    utnij(&out)
}

/// Do `SKROT_MAKS` znaków: na końcu zdania, a gdy żadne się nie mieści, na granicy słowa.
fn utnij(tekst: &str) -> String {
    let Some((granica, _)) = tekst.char_indices().nth(SKROT_MAKS) else {
        return tekst.to_owned();
    };
    let poczatek = &tekst[..granica];
    let zdanie = poczatek
        .match_indices(['.', '!', '?'])
        .map(|(i, z)| i + z.len())
        .rfind(|i| tekst[*i..].starts_with(' ') && tekst[..*i].chars().count() >= SKROT_MIN);
    if let Some(i) = zdanie {
        return tekst[..i].to_owned();
    }
    let slowo = poczatek.rfind(' ').unwrap_or(granica);
    format!("{}…", poczatek[..slowo].trim_end_matches([',', ';', ':', ' ']))
}

/// O wyniku programu mówi koniec logu: dwa ostatnie czytelne wiersze.
fn skrot_logu(log: &str) -> String {
    let mut wiersze: Vec<&str> = log
        .lines()
        .rev()
        .map(str::trim)
        .filter(|w| w.chars().any(char::is_alphanumeric) && !w.starts_with(['{', '[', '"']))
        .take(2)
        .collect();
    wiersze.reverse();
    utnij(&bez_sciezek(&bez_adresow(&wiersze.join(" · "))))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn skrot_to_pierwsze_zdania_bez_markdownu_i_sciezek() {
        let wynik = "## Raport\n\nRaport gotowy: `~/jarvo-testy/badania/sky/RAPORT.md` (90 linii), zmiana w **rust/jarvo-panel/src/main.rs** i `os/widok.js`, całość w `~/x/raporty/`. \
            Opis: [strona](https://jarvo.dev/a), PL/EN, 24/12, https://jarvo.dev/b.\n\n| a | b |\n|---|---|\n```\nkod\n```\n1. **Czasy:** 4 min\n";
        assert_eq!(
            skrot_wyniku(wynik),
            "Raport. Raport gotowy: RAPORT.md (90 linii), zmiana w main.rs i widok.js, całość w raporty. Opis: strona, PL/EN, 24/12, jarvo.dev. Czasy: 4 min"
        );
        assert_eq!(skrot_wyniku(""), "");
        let dlugi = format!(
            "{} Drugie zdanie, które {}",
            "Pierwsze zdanie ma sto znaków i mówi, co się stało z robotą, zanim przyjdą szczegóły tej sprawy.",
            "już się nie mieści ".repeat(20)
        );
        assert!(skrot_wyniku(&dlugi).ends_with("tej sprawy."));
        let bez_kropek = skrot_wyniku(&"słowo ".repeat(100));
        assert!(bez_kropek.ends_with("słowo…") && bez_kropek.chars().count() <= SKROT_MAKS + 1);
    }

    #[test]
    fn linki_tylko_z_sieci_bez_powtorzen_najwyzej_trzy() {
        let t = "http://127.0.0.1:9120/x http://localhost/y (https://a.pl/1), <https://a.pl/1> **https://b.pl/2**. https://c.pl/3?x=1, https://d.pl/4";
        assert_eq!(linki(t), ["https://a.pl/1", "https://b.pl/2", "https://c.pl/3?x=1"]);
    }

    #[test]
    fn blad_dostawcy_jednym_zdaniem_a_log_od_konca() {
        let ln = json!({"type": "message", "message": {"role": "assistant", "stopReason": "error", "content": [],
            "errorMessage": "429 {\"type\":\"error\",\"error\":{\"type\":\"rate_limit_error\",\"message\":\"Too many requests\"}}"}});
        assert_eq!(tekst_odpowiedzi(ln.to_string().as_bytes()), "429 Too many requests");
        assert_eq!(
            skrot_logu("a\nkompiluję\n{\"x\":1}\nWgrane: /srv/x/panel\n\n"),
            "kompiluję · Wgrane: panel"
        );
    }
}
