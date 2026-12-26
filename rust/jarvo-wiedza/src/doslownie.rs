//! Dosłowne zdania właściciela z rozmów panelu (`rozmowy.db`), z datą: drugie źródło obok notatek. Notatka jest krótsza
//! i pewniejsza, więc zdanie pokazuje się tylko, gdy notatki o tym milczą albo są od niego starsze, i gdy pytanie jest
//! o same słowa („co mówiłem”, „kiedy”, „dokładnie”). Tak samo u agentów floty i w sesjach omp (Operator, Kernel).
//!
//! Indeks stoi w `wiedza.db` obok notatek i dokłada tylko nowe wiadomości. Rozmowa skasowana w panelu zabiera swoje
//! zdania przy najbliższym odświeżeniu, a przed pokazaniem każde zdanie i tak sprawdza, czy jego rozmowa jeszcze jest.

use std::borrow::Cow;
use std::cmp::Reverse;
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::LazyLock;
use std::time::Duration;

use chrono::{DateTime, Datelike, Local, NaiveDate};
use regex::Regex;
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use serde_json::{Value, json};

use jarvo_skarbiec::jezyki::{STOPSLOWA, Slowa, wzor};
use jarvo_skarbiec::skarbiec::{bez_markdown, czas_epoch, zawiera_sekret};

use crate::dopytanie::ADRES_RE;
use crate::swieze;
use crate::szkic::tresc_wlasciciela;
use crate::szukanie::slowa_lista;
use crate::wyciag;

/// Koordynator rozmów z Jarvem.
pub(crate) const JARVO: &str = "jarvo";
/// Tyle zdań przy zwykłym pytaniu i przy pytaniu o same słowa.
const MAX_ZWYKLE: usize = 2;
const MAX_O_SLOWA: usize = 5;
const ZNAKOW_ZDANIA: usize = 280;
/// Tylu kandydatów z indeksu ocenia kod.
const KANDYDATOW: usize = 60;
/// Tylu słów pytania szuka indeks. Dłuższy tekst (szkic odpowiedzi, treść linku) nie jest pytaniem, tylko tłem.
const SLOW_PYTANIA: usize = 12;
/// Część wagi słów pytania (rzadkie ważą więcej), którą zdanie musi mieć.
const POKRYCIE: f64 = 0.45;
/// Część wagi słów zdania, o którą pyta wiadomość: zdanie jest o tym, a nie tylko o to zahacza. Przy długim tekście więcej.
const SEDNO: f64 = 0.18;
const SEDNO_DLUGIEGO: f64 = 0.25;
/// Jedno wspólne słowo wystarcza, gdy jest rzadkie i samo niesie tyle wagi pytania.
const JEDNO: f64 = 0.6;
const RZADKIE: usize = 25;
const MIN_ZDAN: u32 = 200;
/// Tyle nowych słów albo jedną liczbę zdanie musi dodać do pytania, żeby na nie odpowiadać.
const DODAJE_SLOW: usize = 2;
/// Przed turą dochodzi najwyżej tyle wiadomości; więcej (pierwszy indeks) robią zasiew i kompilacja.
const NOWYCH_PRZED_TURA: i64 = 200;
/// Wiadomość sprzed rozpoznawania wklejek wchodzi cała tylko jako jedna krótka linia; z dłuższej zostaje dopisek na końcu.
const MAX_STAREJ: usize = 300;
/// Tyle znaków ma najdłuższa wiadomość z samych pełnych zdań, którą bierzemy za napisaną przez właściciela.
const MAX_STARANNEJ: usize = 1200;

const SCHEMAT: &str = "CREATE TABLE IF NOT EXISTS slowa_wpisy(wpis TEXT PRIMARY KEY) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS slowa(id INTEGER PRIMARY KEY, wpis TEXT NOT NULL, z_kim TEXT NOT NULL, kiedy REAL NOT NULL, tekst TEXT NOT NULL);
CREATE INDEX IF NOT EXISTS slowa_wpis ON slowa(wpis);
CREATE VIRTUAL TABLE IF NOT EXISTS slowa_fts USING fts5(rdzenie, detail='none', columnsize=0);";

/// Wiadomości, których słowa wolno pokazać: właściciela, z rozmowy, która jest, i nie ze zwykłego czatu bez pamięci.
const ZYWE: &str = "FROM wpisy w JOIN watki t ON t.id = w.watek_id WHERE w.rodzaj = 'wlasciciel' AND t.usuniety_at IS NULL \
     AND t.rodzaj NOT IN ('test', 'decyzje') AND COALESCE(json_extract(w.dane, '$.czat'), 0) = 0";

/// Pytanie o same słowa: co, kiedy albo jak dokładnie właściciel coś powiedział.
static O_SLOWA_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}\b",
        r"(?:mówi|mowi|powiedzia|pisa|napisa|prosi|poprosi|kaza|chcia|ustali|wspomina|wspomnia|decydowa|zdecydowa|obieca)(?:łe|le|ła|la)m|(?:mówi|mowi|ustali|zdecydowa)(?:liśmy|lismy)|moje słowa|moje slowa|moimi słowami|moimi slowami|słowo w słowo|slowo w slowo|dosłownie|doslownie|dokładnie|dokladnie|kiedy",
        r"(?:did|have|had) (?:i|we) (?:ever )?(?:say|said|tell|told|ask|asked|write|wrote|written|mention|mentioned|decide|decided|agree|agreed|want|wanted)|(?:i|we) (?:said|told|asked|wrote|mentioned|decided|agreed)|my (?:exact )?words|word for word|exactly|when",
    )
});
/// Słowa takiego pytania mówią, czego właściciel chce, a nie o czym były jego słowa.
const O_SLOWACH: Slowa = Slowa::nowe(
    &[
        "mowil", "mowi", "powie", "pisal", "napis", "prosi", "popro", "kazal", "chcia", "ustal", "wspom", "decyd",
        "zdecy", "obiec", "slowa", "slowo", "slowe", "doslo", "dokla", "kiedy", "ostat", "wczes", "wczor", "dzisi",
        "przyp", "pamie",
    ],
    &[
        "say", "said", "tell", "told", "ask", "asked", "write", "wrote", "menti", "decid", "agree", "words", "word",
        "exact", "when", "yeste", "today", "last", "remem", "earli",
    ],
);
/// Słowa, które stoją w co drugiej wiadomości i nie mówią, o czym ona jest (rdzenie bez ogonków).
const PUSTE: Slowa = Slowa::nowe(
    &[
        "jeszc", "juz", "teraz", "mamy", "masz", "moze", "mozna", "mozes", "trzeb", "bardz", "tez", "tylko", "chyba",
        "wlasn", "prosz", "dobra", "sluch", "czyli", "wiec", "nasz", "nasze", "naszy", "jakim", "jakie", "jakas",
        "ile", "wgl", "tam", "tutaj", "tu", "daj", "znac", "zrob", "wez", "zobac", "spraw", "dzial", "zadan", "kurwa",
        "kurde", "ogarn", "jeste", "chce", "chcia",
    ],
    &[
        "still", "alrea", "now", "yet", "also", "only", "maybe", "got", "get", "reall", "all", "show", "tell", "make",
        "want", "need", "going",
    ],
);
/// Miesiące po polsku (w odmianie, bez ogonków) i po angielsku. Gwiazdka to początek słowa, a reszta stoi w całości, bo
/// „czerwony”, „marchewka” i „majonez” to nie miesiące. Angielskiego „may” nie ma: to zwykle „może”. „maja” bez
/// ogonków to także „mają”, więc liczy się tylko po liczbie albo przyimku (`maj_po`).
const MIESIACE: [&[&str]; 12] = [
    &["styczen*", "styczni*", "january"],
    &["luty", "lutego", "lutym", "february"],
    &["marzec", "marca", "marcu", "marcem", "march"],
    &["kwiecien*", "kwietnia", "kwietniu", "kwietniem", "april"],
    &["maj", "maju", "majem"],
    &["czerwiec", "czerwca", "czerwcu", "czerwcem", "june"],
    &["lipiec", "lipca", "lipcu", "lipcem", "july"],
    &["sierpien*", "sierpni*", "august"],
    &["wrzesien*", "wrzesni*", "september"],
    &["pazdziernik*", "october"],
    &["listopad*", "november"],
    &["grudzien*", "grudni*", "december"],
];
const WCZORAJ: Slowa = Slowa::nowe(&["wczoraj"], &["yesterday"]);
const DZISIAJ: Slowa = Slowa::nowe(&["dzis", "dzisiaj"], &["today"]);

static SCIEZKA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?:~|\.{0,2})?/[\w.@~-]+(?:/[\w.@~-]*)+|\b[A-Za-z]:\\\S+").expect("wzór ścieżki"));
/// Nagłówek dymka skopiowany z panelu („Kernel, 20:12”, „20:13”) i linia pracy agenta („1 krok · 0:03”).
static DYMEK_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(?:[\p{Lu}][\w ]{1,24},? ?)?\d{1,2}:\d{2}$|· \d+:\d{2}$").expect("wzór dymka"));

fn baza(e: &rusqlite::Error) -> String {
    format!("wiedza: słowa właściciela: {e}")
}

/// Zdanie właściciela z datą jego wiadomości.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Zdanie {
    pub kiedy: String,
    pub tekst: String,
}

impl Zdanie {
    pub(crate) fn wpis(&self) -> Value {
        json!({"kiedy": self.kiedy, "slowa_wlasciciela": self.tekst})
    }
}

/// Słowo do porównań: bez ogonków, 5 liter, liczba w całości.
fn rdzen(slowo: &str) -> String {
    if slowo.starts_with(|c: char| c.is_ascii_digit()) {
        slowo.to_owned()
    } else {
        slowo.chars().take(5).collect()
    }
}

/// Znaczące rdzenie tekstu, każdy raz, w kolejności.
fn rdzenie(tekst: &str) -> Vec<String> {
    let mut widziane = HashSet::new();
    slowa_lista(tekst)
        .iter()
        .filter(|w| (w.chars().count() >= 2 || w.starts_with(|c: char| c.is_ascii_digit())) && !STOPSLOWA.contains(w))
        .map(|w| rdzen(w))
        .filter(|r| widziane.insert(r.clone()))
        .collect()
}

fn otworz(stan: &Path) -> Option<Connection> {
    let plik = stan.join("rozmowy.db");
    if !plik.is_file() {
        return None;
    }
    let db =
        Connection::open_with_flags(plik, OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX).ok()?;
    db.busy_timeout(Duration::from_millis(100)).ok()?;
    Some(db)
}

// ------------------------------------------------------------------------------------------------ indeks

fn meta(db: &Connection, klucz: &str) -> rusqlite::Result<Option<String>> {
    db.query_row("SELECT wartosc FROM meta WHERE klucz = ?1", [klucz], |r| r.get(0))
        .optional()
}

fn zapisz_meta(db: &Connection, klucz: &str, wartosc: &str) -> rusqlite::Result<()> {
    db.execute("INSERT OR REPLACE INTO meta VALUES(?1, ?2)", params![klucz, wartosc])
        .map(|_| ())
}

/// Wiadomość automatu albo agenta zaczyna się znacznikiem i nie jest właściciela.
fn od_kogos(tekst: &str) -> bool {
    let t = tekst.trim_start();
    t.starts_with('[') || wyciag::od_automatu(t)
}

/// Same słowa właściciela z wiadomości panelu; `None`, gdy nie jego (automat, agent) albo nic z niej nie zostaje.
fn oczysc(tekst: &str) -> Option<String> {
    let moje = tresc_wlasciciela(tekst);
    let moje = moje.trim();
    if od_kogos(moje) {
        return None;
    }
    let (mut out, mut kod) = (String::with_capacity(moje.len()), false);
    for linia in moje.lines().map(str::trim) {
        if linia.starts_with("```") {
            kod = !kod;
        } else if !kod && !linia.starts_with(['#', '|', '>']) && !DYMEK_RE.is_match(linia) {
            let bez = ADRES_RE.replace_all(linia, " ");
            let bez = bez_markdown(&SCIEZKA_RE.replace_all(&bez, " "));
            out.push_str(&bez.split_whitespace().collect::<Vec<_>>().join(" "));
            out.push('\n');
        }
    }
    Some(out).filter(|t| t.chars().any(char::is_alphanumeric))
}

/// Słowa właściciela z wiadomości, w której panel nie oznaczył jeszcze wklejki: krótka linia w całości, a z tekstu, który
/// zaczyna się jak zdanie agenta, tylko dopisek na końcu, pisany małymi albo samymi wielkimi literami.
fn ze_starej(tekst: &str) -> &str {
    static DOPISEK_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"(?:[.!?…]\s+|^\s*)(\p{Ll}[^.!?]*\s.*|\p{Lu}{2,}\s+\p{Lu}{2,}.*)$").expect("wzór dopisku")
    });
    static ZDANIE_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^[\p{Lu}\d„*#-]").expect("wzór zdania"));
    static KRZYK_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\p{Lu}{2,}\s").expect("wzór krzyku"));
    let tekst = tekst.trim();
    let ostatnia = tekst.lines().last().unwrap_or("");
    let jedna = ostatnia.len() == tekst.len() && tekst.chars().count() <= MAX_STAREJ;
    let agenta = !jedna || (ZDANIE_RE.is_match(tekst) && !KRZYK_RE.is_match(tekst));
    let dopisek = DOPISEK_RE
        .captures(ostatnia)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().trim());
    match dopisek {
        Some(d) if agenta && d.len() < tekst.len() => d,
        _ if !jedna || (agenta && tekst.ends_with(['.', ':'])) => "",
        _ => tekst,
    }
}

/// Słowa pisane na szybko, bez ogonków i apostrofów. W bloku, w którym poza tym ich nie ma, zdradzają właściciela.
const NA_SZYBKO: Slowa = Slowa::nowe(
    &[
        "ze", "sie", "zeby", "juz", "wiec", "bedzie", "cos", "jakis", "tez", "zrob", "wgl", "nwm", "xd", "dzieki",
        "prosze", "gdzies", "ktory", "ktore", "wtf",
    ],
    &[
        "pls", "plz", "idk", "dont", "cant", "ive", "btw", "gonna", "wanna", "thx", "ur",
    ],
);
/// Kropka po skrócie nie kończy zdania („5 tys. zł do piątku”).
const SKROTY: Slowa = Slowa::nowe(
    &[
        "tys", "mln", "mld", "ok", "np", "itd", "itp", "godz", "ul", "al", "str", "nr", "min", "tzn", "tj", "dr",
        "prof", "inż", "art", "ust", "pkt", "zł", "in", "św", "os", "tel",
    ],
    &[
        "etc", "vs", "no", "inc", "ltd", "approx", "e", "g", "i", "mr", "ms", "mrs", "st", "a", "p", "m",
    ],
);

/// Wiadomość bez znaku wklejki, w której stoi cudzy tekst (mail, strona, lista): zostaje z niej tylko to, co właściciel
/// napisał nad blokiem albo pod nim. Blok to kilka linii, razem dłuższych niż `MAX_STAREJ`, albo mail każdej długości.
/// Swoje poznaje po tym, że jest pisane na szybko: od małej litery, wielkimi literami albo bez ogonków. Gdy taki ślad
/// jest w wiadomości, linie bez niego odpadają; wiadomość z samych pełnych zdań, bez takiego śladu, zostaje cała.
pub fn bez_bloku(tekst: &str) -> Cow<'_, str> {
    static OTWARCIE_RE: LazyLock<Regex> = LazyLock::new(|| {
        wzor(
            r"(?i)^\W*{}",
            r"(?:od|nadawca|do|data|temat):|(?:dzień dobry|dzien dobry|szanown\w+|witam|cześć|czesc)\b",
            r"(?:from|to|date|subject|sent):|(?:hi|hello|dear|good (?:morning|afternoon))\b",
        )
    });
    static NAGLOWEK_RE: LazyLock<Regex> =
        LazyLock::new(|| wzor(r"(?i)^\W*{}:", "od|nadawca|temat", "from|subject|sent"));
    static PODPIS_RE: LazyLock<Regex> = LazyLock::new(|| {
        wzor(
            r"(?i)^\W*{}\b",
            "pozdrawiam|pozdrowienia|z poważaniem|z powazaniem|łączę wyrazy",
            "(?:best |kind |warm )?regards|sincerely|best wishes",
        )
    });
    static POCZATEK_ZDANIA_RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"(?m)(?:^\s*|[.!?]\s+)\p{Lu}\p{Ll}").expect("wzór początku zdania"));

    let linie: Vec<&str> = tekst.lines().map(str::trim).collect();
    let pelne: Vec<&str> = linie.iter().copied().filter(|l| !l.is_empty()).collect();
    let [pierwsza, srodek @ .., ostatnia] = pelne.as_slice() else {
        return Cow::Borrowed(tekst);
    };
    let otwarcie = pelne.iter().position(|l| OTWARCIE_RE.is_match(l));
    let mail = otwarcie.filter(|i| {
        pelne[*i..]
            .iter()
            .any(|l| NAGLOWEK_RE.is_match(l) || PODPIS_RE.is_match(l))
    });
    if mail.is_none() {
        let luznych = pelne.iter().filter(|l| mala(l) || krzyk(l)).count();
        let caly_jego = (mala(pierwsza) || krzyk(pierwsza))
            && luznych * 2 > pelne.len()
            && POCZATEK_ZDANIA_RE.find_iter(tekst).count() < 2;
        // same pełne zdania, bez ani jednej linii pisanej na szybko: to staranna wiadomość właściciela. Skopiowana
        // strona albo dokument ma tytuł, menu albo podpis, czyli linię bez kropki na końcu.
        // Granica długości: artykuł, regulamin albo ogłoszenie z samych pełnych zdań jest dłuższe i nie wchodzi
        // do słów właściciela.
        let bez_kontrastu = luznych == 0
            && tekst.chars().count() <= MAX_STARANNEJ
            && !pelne.iter().any(|l| na_szybko(l))
            && pelne.iter().all(|l| l.ends_with(['.', '!', '?', '…']));
        if tekst.chars().count() <= MAX_STAREJ || caly_jego || bez_kontrastu {
            return Cow::Borrowed(tekst);
        }
    }
    let odcina_sie = !srodek.iter().any(|l| na_szybko(l));
    let mut moje: Vec<&str> = match mail {
        Some(i) => pelne[..i].to_vec(),
        None if mala(pierwsza) || krzyk(pierwsza) || (odcina_sie && na_szybko(pierwsza)) => vec![pierwsza],
        None => Vec::new(),
    };
    // w mailu łamanym co 70 znaków linia od małej litery to dalszy ciąg poprzedniej
    let nad = linie
        .iter()
        .rposition(|l| !l.is_empty())
        .and_then(|i| linie[..i].last())
        .copied()
        .unwrap_or("");
    let ciag_dalszy =
        (40..=100).contains(&nad.chars().count()) && nad.ends_with(|c: char| c.is_alphanumeric() || c == ',');
    if let Some(d) = dopisek(ostatnia) {
        moje.push(d);
    } else if krzyk(ostatnia) || (mala(ostatnia) && !ciag_dalszy) || (odcina_sie && na_szybko(ostatnia)) {
        moje.push(ostatnia);
    }
    Cow::Owned(moje.join("\n"))
}

fn mala(linia: &str) -> bool {
    linia.starts_with(char::is_lowercase)
}

/// Zdanie wielkimi literami; krótsze to zwykle nagłówek.
fn krzyk(linia: &str) -> bool {
    linia
        .split_whitespace()
        .take(5)
        .filter(|w| *w == w.to_uppercase())
        .count()
        == 5
        && linia.chars().filter(|c| c.is_alphabetic()).count() >= 15
}

fn na_szybko(linia: &str) -> bool {
    !linia.contains(|c: char| "ąćęłńóśźż".contains(c))
        && linia.chars().count() <= MAX_STAREJ
        && linia
            .to_lowercase()
            .split(|c: char| !c.is_alphanumeric())
            .any(|w| NA_SZYBKO.contains(w))
}

/// Dopisek na końcu linii, od pierwszego zdania pisanego małymi albo samymi wielkimi literami.
fn dopisek(linia: &str) -> Option<&str> {
    linia.match_indices(['.', '!', '?', '…']).find_map(|(i, znak)| {
        let slowo = linia[..i].rsplit(|c: char| !c.is_alphanumeric()).next()?.to_lowercase();
        let reszta = &linia[i + znak.len()..];
        let dalej = reszta.trim_start();
        let nowe_zdanie =
            dalej.len() < reszta.len() && dalej.contains(' ') && !(znak == "." && SKROTY.contains(&slowo));
        (nowe_zdanie && (mala(dalej) || krzyk(dalej))).then_some(dalej)
    })
}

/// Kawałki do pokazania: linie, a w długich zdania sklejane do `ZNAKOW_ZDANIA`; zdanie samo nie traci kontekstu wiadomości.
fn kawalki(tekst: &str) -> Vec<String> {
    let tekst = tekst.trim();
    if tekst.chars().count() <= ZNAKOW_ZDANIA {
        return vec![tekst.replace('\n', " ")];
    }
    let mut out: Vec<String> = Vec::new();
    let mut ostatni = 0;
    let mut dodaj = |s: &str, sklej: bool| {
        let n = s.chars().count();
        match out.last_mut() {
            Some(o) if sklej && ostatni + 1 + n <= ZNAKOW_ZDANIA => {
                o.push(' ');
                o.push_str(s);
                ostatni += 1 + n;
            }
            _ => {
                out.push(s.to_owned());
                ostatni = n;
            }
        }
    };
    for z in tekst
        .split_inclusive(['.', '!', '?', ';', '\n'])
        .map(str::trim)
        .filter(|z| !z.is_empty())
    {
        if z.chars().count() <= ZNAKOW_ZDANIA {
            dodaj(z, true);
        } else {
            for s in z.split(' ') {
                dodaj(s, true);
            }
        }
    }
    out
}

/// Długi ciąg liter z cyframi to klucz albo hasło, a 13 do 19 cyfr to numer karty.
static CIAG_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"[A-Za-z0-9_+=-]{16,}|\b\d(?:[ -]?\d){12,18}\b").expect("wzór ciągu"));
static O_DOSTEPIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}",
        r"has[łl][oae]|pasy\b|kod(?:u|em|y)?\b|klucz|cvv|cvc|token",
        r"passw|pass\b|passcode|code\b|key\b|pin\b|secret|login",
    )
});

/// W rozmowie klucz albo hasło stoi bez opisu, więc wzory z notatek (`zawiera_sekret`) nie wystarczą.
fn poufne(tekst: &str) -> bool {
    let cyfra = |t: &str| t.contains(|c: char| c.is_ascii_digit());
    zawiera_sekret(tekst).is_some()
        || CIAG_RE.find_iter(tekst).any(|m| cyfra(m.as_str()))
        || (O_DOSTEPIE_RE.is_match(tekst) && tekst.split_whitespace().any(|t| t.chars().count() >= 3 && cyfra(t)))
}

/// Kawałki wiadomości, które da się znaleźć i wolno pokazać, z rdzeniami do indeksu.
fn do_indeksu(tekst: &str) -> impl Iterator<Item = (String, String)> {
    kawalki(tekst).into_iter().filter_map(|k| {
        let r = rdzenie(&k);
        (r.len() >= DODAJE_SLOW && !poufne(&k)).then(|| (k, r.join(" ")))
    })
}

fn usun(db: &Connection, wpis: &str) -> rusqlite::Result<()> {
    db.execute(
        "DELETE FROM slowa_fts WHERE rowid IN (SELECT id FROM slowa WHERE wpis = ?1)",
        [wpis],
    )?;
    db.execute("DELETE FROM slowa WHERE wpis = ?1", [wpis])?;
    db.execute("DELETE FROM slowa_wpisy WHERE wpis = ?1", [wpis])?;
    Ok(())
}

/// Dokłada nowe wiadomości i wyjmuje te, których rozmowy już nie ma. `wszystko` (zasiew, kompilacja) buduje też pierwszy
/// indeks; przed turą zostaje to, co kosztuje kilka milisekund.
pub(crate) fn odswiez(db: &Connection, stan: &Path, wszystko: bool) {
    let Some(rozmowy) = otworz(stan) else { return };
    if let Err(e) = odswiez_w(db, &rozmowy, wszystko) {
        eprintln!("{}", baza(&e));
    }
}

fn odswiez_w(db: &Connection, rozmowy: &Connection, wszystko: bool) -> rusqlite::Result<()> {
    db.execute_batch(SCHEMAT)?;
    let (ile, ostatni): (i64, i64) =
        rozmowy.query_row("SELECT count(*), COALESCE(max(rowid), 0) FROM wpisy", [], |r| {
            Ok((r.get(0)?, r.get(1)?))
        })?;
    // skasowanie, przywrócenie i nowa rozmowa zmieniają ten podpis; sama nowa wiadomość nie
    let watki: String = rozmowy.query_row(
        "SELECT count(*) || ':' || count(usuniety_at) || ':' || COALESCE(sum(usuniety_at), 0) FROM watki",
        [],
        |r| r.get(0),
    )?;
    let stary = meta(db, "slowa_podpis")?;
    let podpis = format!("{ile}|{ostatni}|{watki}");
    if stary.as_deref() == Some(podpis.as_str()) {
        return Ok(());
    }
    let pola: Vec<&str> = stary.as_deref().unwrap_or("").split('|').collect();
    let (bylo, do_) = (
        pola.first().and_then(|p| p.parse::<i64>().ok()).unwrap_or(0),
        pola.get(1).and_then(|p| p.parse::<i64>().ok()).unwrap_or(0),
    );
    let nowych: i64 = rozmowy.query_row("SELECT count(*) FROM wpisy WHERE rowid > ?1", [do_], |r| r.get(0))?;
    if !wszystko && nowych > NOWYCH_PRZED_TURA {
        return Ok(());
    }
    let tylko_nowe = bylo + nowych == ile && pola.get(2) == Some(&watki.as_str());
    // od pierwszej oznaczonej wklejki panel sam rozpoznaje wiadomości agentów; cudzego maila ani strony nie zna
    let od_kiedy = match meta(db, "slowa_od")?.and_then(|t| t.parse::<f64>().ok()) {
        Some(t) => t,
        None => rozmowy
            .query_row(
                "SELECT min(utworzony_at) FROM wpisy WHERE json_extract(dane, '$.wlasne') IS NOT NULL",
                [],
                |r| r.get::<_, Option<f64>>(0),
            )?
            .unwrap_or_else(czas_epoch),
    };
    let mut nowe: Vec<(String, f64, Option<String>, String, String)> = Vec::new();
    let mut usuniete: Vec<String> = Vec::new();
    let wiersz = |r: &rusqlite::Row<'_>| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get(4)?));
    let pola_wpisu = "SELECT w.id, w.utworzony_at, json_extract(w.dane, '$.wlasne'), w.tekst, t.koordynator";
    if tylko_nowe {
        nowe = rozmowy
            .prepare(&format!("{pola_wpisu} {ZYWE} AND w.rowid > ?1"))?
            .query_map([do_], wiersz)?
            .collect::<Result<_, _>>()?;
    } else {
        let sa: HashSet<String> = db
            .prepare("SELECT wpis FROM slowa_wpisy")?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        let zywe: HashSet<String> = rozmowy
            .prepare(&format!("SELECT w.id {ZYWE}"))?
            .query_map([], |r| r.get(0))?
            .collect::<Result<_, _>>()?;
        usuniete.extend(sa.difference(&zywe).cloned());
        let mut jeden = rozmowy.prepare(&format!("{pola_wpisu} {ZYWE} AND w.id = ?1"))?;
        for id in zywe.difference(&sa) {
            nowe.extend(jeden.query_row([id], wiersz).optional()?);
        }
    }
    let slowa = nowe.into_iter().map(|(id, kiedy, wlasne, tekst, z_kim)| {
        let moje = match &wlasne {
            Some(w) => bez_bloku(w),
            None if od_kogos(&tekst) => Cow::Borrowed(""),
            None if kiedy < od_kiedy => Cow::Borrowed(ze_starej(&tekst)),
            None => bez_bloku(&tekst),
        };
        (id, kiedy, oczysc(&moje), z_kim)
    });
    let t = db.unchecked_transaction()?;
    t.pragma_update(None, "secure_delete", true)?;
    t.execute("INSERT INTO slowa_fts(slowa_fts, rank) VALUES('secure-delete', 1)", [])?;
    for id in usuniete.iter() {
        usun(&t, id)?;
    }
    {
        let mut wpis = t.prepare("INSERT OR REPLACE INTO slowa_wpisy VALUES(?1)")?;
        let mut zdanie = t.prepare("INSERT INTO slowa(wpis, z_kim, kiedy, tekst) VALUES(?1, ?2, ?3, ?4)")?;
        let mut indeks = t.prepare("INSERT INTO slowa_fts(rowid, rdzenie) VALUES(?1, ?2)")?;
        for (id, kiedy, tekst, z_kim) in slowa {
            wpis.execute([&id])?;
            for (k, r) in tekst.iter().flat_map(|t| do_indeksu(t)) {
                zdanie.execute(params![id, z_kim, kiedy, k])?;
                indeks.execute(params![t.last_insert_rowid(), r])?;
            }
        }
    }
    zapisz_meta(&t, "slowa_podpis", &podpis)?;
    zapisz_meta(&t, "slowa_od", &od_kiedy.to_string())?;
    t.commit()
}

// ------------------------------------------------------------------------------------------------ szukanie

/// Numer miesiąca od zera.
fn miesiac(slowo: &str) -> Option<usize> {
    MIESIACE.iter().position(|m| {
        m.iter().any(|w| match w.strip_suffix('*') {
            Some(poczatek) => slowo.starts_with(poczatek),
            None => slowo == *w,
        })
    })
}

/// Słowo przed „maja”, po którym to miesiąc: „5 maja”, „do maja”, „koniec maja”.
fn maj_po(poprzednie: &str) -> bool {
    poprzednie.chars().all(|c| c.is_ascii_digit())
        || [
            "do", "od", "z", "koniec", "konca", "koncu", "poczatek", "poczatku", "polowie", "polowy",
        ]
        .contains(&poprzednie)
}

/// Słowo mówi, kiedy, a nie o czym.
fn mowi_kiedy(slowo: &str) -> bool {
    WCZORAJ.contains(slowo) || DZISIAJ.contains(slowo) || miesiac(slowo).is_some()
}

/// Dni, o które pyta wiadomość („w październiku”, „wczoraj”); lata rozstrzyga najbliższa przeszłość.
fn okres(slowa: &[String], dzis: NaiveDate) -> Option<(NaiveDate, NaiveDate)> {
    slowa.iter().enumerate().find_map(|(i, s)| {
        if WCZORAJ.contains(s) {
            return dzis.pred_opt().map(|d| (d, d));
        }
        if DZISIAJ.contains(s) {
            return Some((dzis, dzis));
        }
        let maj = s == "maja" && i > 0 && maj_po(&slowa[i - 1]);
        let m = if maj { 5 } else { miesiac(s)? as u32 + 1 };
        let od = NaiveDate::from_ymd_opt(dzis.year() - i32::from(m > dzis.month()), m, 1)?;
        let do_ = od.checked_add_months(chrono::Months::new(1))?.pred_opt()?;
        Some((od, do_))
    })
}

/// Notatka pokazana w przypomnieniu: z którego jest dnia i jakie słowa mają jej linie.
#[derive(Debug, Default)]
pub(crate) struct Notatka {
    data: String,
    linie: Vec<HashSet<String>>,
}

impl Notatka {
    pub(crate) fn nowa(data: &str, tresc: &str) -> Self {
        let linie = tresc.lines().map(|l| rdzenie(l).into_iter().collect::<HashSet<_>>());
        Self {
            data: data.to_owned(),
            linie: linie.filter(|l| !l.is_empty()).collect(),
        }
    }

    /// Notatka mówi to samo i nie jest starsza od zdania: jej linia ma wszystkie słowa pytania, które ma zdanie.
    fn mowi_to(&self, dzien: &str, trafione: &[&String]) -> bool {
        self.data.as_str() >= dzien && self.linie.iter().any(|l| trafione.iter().all(|r| l.contains(*r)))
    }
}

/// Kto i o co pyta.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Pytanie<'a> {
    pub tekst: &'a str,
    /// Poprzednie wiadomości właściciela przy krótkim dopytaniu.
    pub poprzednie: &'a [String],
    /// Czyje rozmowy: koordynatorzy wątków (`jarvo`, `s:op`); puste to wszystkie.
    pub rozmowy_z: &'a [&'a str],
    /// Tekst może być długi: szkic odpowiedzi albo treść linku. Długie polecenie właściciela zdań nie szuka.
    pub tlo: bool,
}

struct Kandydat {
    wpis: String,
    kiedy: f64,
    tekst: String,
    /// Trafione słowa pytania.
    ma: Vec<usize>,
    waga: f64,
}

fn chwila(kiedy: f64) -> Option<DateTime<Local>> {
    DateTime::from_timestamp(kiedy as i64, 0).map(|d| d.with_timezone(&Local))
}

/// Zdania właściciela do pytania, od najstarszego. `notatki` woła dopiero wtedy, gdy jest co z nimi porównać.
pub(crate) fn znajdz(
    db: &Connection,
    stan: &Path,
    pytanie: &Pytanie<'_>,
    notatki: impl FnOnce() -> Vec<Notatka>,
) -> Vec<Zdanie> {
    let Some(rozmowy) = otworz(stan) else {
        return Vec::new();
    };
    znajdz_w(db, &rozmowy, pytanie, notatki).unwrap_or_else(|e| {
        eprintln!("{}", baza(&e));
        Vec::new()
    })
}

/// Znaczące słowa pytania; bez tych, które mówią tylko, że pyta ono o słowa.
fn slowa_pytania(tekst: &str, o_slowa: bool) -> Vec<String> {
    let mut widziane = HashSet::new();
    let bez_pytania = slowa_lista(tekst)
        .into_iter()
        .filter(|w| !(o_slowa && (O_SLOWACH.contains(&rdzen(w)) || mowi_kiedy(w))))
        .collect::<Vec<_>>()
        .join(" ");
    let mut q = rdzenie(&bez_pytania);
    if q.iter().any(|r| !PUSTE.contains(r)) {
        q.retain(|r| !PUSTE.contains(r));
    }
    q.retain(|r| widziane.insert(r.clone()));
    q
}

struct Slowo {
    rdzen: String,
    /// Kwadrat rzadkości: rzadkie słowo mówi, o czym mowa, częste prawie nic.
    waga: f64,
    ids: Vec<i64>,
}

fn znajdz_w(
    db: &Connection,
    rozmowy: &Connection,
    pytanie: &Pytanie<'_>,
    notatki: impl FnOnce() -> Vec<Notatka>,
) -> rusqlite::Result<Vec<Zdanie>> {
    let moje = tresc_wlasciciela(pytanie.tekst);
    let moje = ADRES_RE.replace_all(&moje, " ");
    let o_slowa = O_SLOWA_RE.is_match(&moje);
    let mut q = slowa_pytania(&moje, o_slowa);
    let dlugie = q.len() > SLOW_PYTANIA;
    if dlugie && !pytanie.tlo {
        return Ok(Vec::new());
    }
    let o_slowa = o_slowa && !dlugie;
    let dni = if o_slowa {
        okres(&slowa_lista(&moje), Local::now().date_naive())
    } else {
        None
    };
    let wprost = q.len();
    if !dlugie {
        for p in pytanie.poprzednie {
            for r in slowa_pytania(p, o_slowa) {
                if q.len() < SLOW_PYTANIA && !q.contains(&r) {
                    q.push(r);
                }
            }
        }
    }
    let jest: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name = 'slowa_fts')",
        [],
        |r| r.get(0),
    )?;
    if q.is_empty() || !jest {
        return Ok(Vec::new());
    }
    let zdan: u32 = db.query_row("SELECT count(*) FROM slowa", [], |r| r.get(0))?;
    // w kilkunastu wiadomościach nowego właściciela każde słowo jest rzadkie, więc liczymy, jakby było ich więcej
    let wszystkich = f64::from(zdan.max(MIN_ZDAN));
    let rzadkosc = |ile: f64| (1.0 + wszystkich / (1.0 + ile)).ln().powi(2);
    let mut szukaj = db.prepare("SELECT rowid FROM slowa_fts WHERE slowa_fts MATCH ?1")?;
    let mut znajdz = |rdzen: &str| -> rusqlite::Result<Vec<i64>> {
        // rdzeń krótszy niż 5 liter to całe słowo, więc szuka też jego odmian („tort”, „tortu”)
        let gwiazdka = if (3..5).contains(&rdzen.len()) { "*" } else { "" };
        szukaj
            .query_map([format!("\"{rdzen}\"{gwiazdka}")], |w| w.get(0))?
            .collect()
    };
    let mut slowa: Vec<Slowo> = Vec::with_capacity(q.len());
    for r in q {
        let ids = znajdz(&r)?;
        // o czym właściciel nie mówił nigdy, tego pytanie o jego słowa nie znajdzie; przy zwykłym to znak, że pyta o coś innego
        let waga = if ids.is_empty() && o_slowa {
            0.0
        } else {
            rzadkosc(ids.len() as f64)
        };
        slowa.push(Slowo { rdzen: r, waga, ids });
    }
    let suma: f64 = slowa.iter().map(|s| s.waga).sum();
    let prog = if dlugie { 0.0 } else { POKRYCIE * suma };
    let mut trafienia: HashMap<i64, Vec<usize>> = HashMap::new();
    for (i, s) in slowa.iter().enumerate() {
        for id in &s.ids {
            trafienia.entry(*id).or_default().push(i);
        }
    }
    let rzadkie = |i: &usize| slowa[*i].ids.len() <= RZADKIE.min(zdan as usize / 20 + 2);
    let mut ranking: Vec<(i64, Vec<usize>, f64)> = trafienia
        .into_iter()
        .map(|(id, ma)| {
            let waga = ma.iter().map(|i| slowa[*i].waga).sum::<f64>();
            (id, ma, waga)
        })
        .filter(|(_, ma, waga)| {
            let wspolne = if dlugie {
                ma.len() >= 2 && ma.iter().any(rzadkie)
            } else {
                // jedno wspólne słowo z wielu to często przypadek, chyba że właściciel pyta wprost o swoje słowa
                o_slowa || ma.len() >= 2 || (ma.iter().all(rzadkie) && (slowa.len() <= 2 || *waga >= JEDNO * suma))
            };
            wspolne && *waga >= prog && (wprost == 0 || ma.iter().any(|i| *i < wprost))
        })
        .collect();
    ranking.sort_unstable_by(|a, b| b.2.total_cmp(&a.2).then(b.0.cmp(&a.0)));
    let znane: HashSet<&str> = slowa.iter().map(|s| s.rdzen.as_str()).collect();
    let mut czytaj = db.prepare("SELECT wpis, kiedy, tekst, z_kim FROM slowa WHERE id = ?1")?;
    let mut ile_zdan = db.prepare("SELECT count(*) FROM slowa_fts WHERE slowa_fts MATCH ?1")?;
    let mut rzadkosci: HashMap<String, f64> = HashMap::new();
    let mut kandydaci: Vec<Kandydat> = Vec::new();
    for (id, ma, waga) in ranking {
        if kandydaci.len() == KANDYDATOW {
            break;
        }
        let (wpis, kiedy, tekst, z_kim): (String, f64, String, String) =
            czytaj.query_row([id], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)))?;
        if !pytanie.rozmowy_z.is_empty() && !pytanie.rozmowy_z.contains(&z_kim.as_str()) {
            continue;
        }
        if dni.is_some_and(|(od, do_)| chwila(kiedy).is_none_or(|d| !(od..=do_).contains(&d.date_naive()))) {
            continue;
        }
        // samo pytanie (także to, które właśnie poszło) niczego do siebie nie dodaje
        let nowe: Vec<String> = rdzenie(&tekst)
            .into_iter()
            .filter(|r| !znane.contains(r.as_str()))
            .collect();
        let liczba = nowe.iter().any(|r| r.starts_with(|c: char| c.is_ascii_digit()));
        if (nowe.len() < DODAJE_SLOW && !liczba) || moje.contains(tekst.as_str()) {
            continue;
        }
        if !o_slowa {
            let czesc = if dlugie { SEDNO_DLUGIEGO } else { SEDNO };
            let o_tym: f64 = ma.iter().map(|i| rzadkosc(slowa[*i].ids.len() as f64)).sum();
            let mut zostalo = o_tym * (1.0 - czesc) / czesc;
            for r in nowe.iter().filter(|r| !PUSTE.contains(r)) {
                let waga = match rzadkosci.get(r) {
                    Some(w) => *w,
                    None => {
                        let w = rzadkosc(ile_zdan.query_row([format!("\"{r}\"")], |w| w.get(0))?);
                        rzadkosci.insert(r.clone(), w);
                        w
                    }
                };
                zostalo -= waga;
                if zostalo < 0.0 {
                    break;
                }
            }
            if zostalo < 0.0 {
                continue;
            }
        }
        kandydaci.push(Kandydat {
            wpis,
            kiedy,
            tekst,
            ma,
            waga,
        });
    }
    let mut wybrane: Vec<Kandydat> = Vec::new();
    if o_slowa {
        let prog = kandydaci.first().map_or(0.0, |k| k.waga * 0.75);
        let mut wpisy = HashSet::new();
        kandydaci.retain(|k| k.waga >= prog && wpisy.insert(k.wpis.clone()));
        wybrane.extend(kandydaci.into_iter().take(MAX_O_SLOWA));
    } else if !kandydaci.is_empty() {
        let notatki = notatki();
        kandydaci.retain(|k| {
            let trafione: Vec<&String> = k.ma.iter().map(|i| &slowa[*i].rdzen).collect();
            let dzien = chwila(k.kiedy)
                .map(|d| d.format("%Y-%m-%d").to_string())
                .unwrap_or_default();
            mowi(&k.tekst) && !notatki.iter().any(|n| n.mowi_to(&dzien, &trafione))
        });
        kandydaci.sort_by_key(|k| Reverse(k.kiedy as i64));
        for k in kandydaci {
            // starsze zdanie o tym samym mogło się zdezaktualizować
            if wybrane
                .iter()
                .all(|w| w.wpis != k.wpis && k.ma.iter().any(|i| !w.ma.contains(i)))
            {
                wybrane.push(k);
            }
            if wybrane.len() == MAX_ZWYKLE {
                break;
            }
        }
    }
    let mut zywy = rozmowy.prepare(&format!("SELECT 1 {ZYWE} AND w.id = ?1"))?;
    let mut out = Vec::with_capacity(wybrane.len());
    wybrane.sort_by(|a, b| a.kiedy.total_cmp(&b.kiedy));
    for k in wybrane {
        if zywy.exists([&k.wpis])?
            && let Some(d) = chwila(k.kiedy)
        {
            out.push(Zdanie {
                kiedy: d.format("%Y-%m-%d %H:%M").to_string(),
                tekst: k.tekst,
            });
        }
    }
    Ok(out)
}

/// Choć jedno zdanie coś mówi, a nie tylko pyta albo o coś prosi.
fn mowi(tekst: &str) -> bool {
    tekst
        .split_inclusive(['.', '!', '?'])
        .map(str::trim)
        .any(|z| rdzenie(z).len() >= DODAJE_SLOW && swieze::ustala(z))
}

pub(crate) const INFO: &str = "dosłowne słowa właściciela z rozmów, zapis z podanego dnia: gdy notatka mówi co innego, obowiązuje notatka, chyba że słowa są od niej nowsze; z dwóch zdań obowiązuje późniejsze";
const NAGLOWEK: &str = "## Słowa właściciela z rozmów (dosłownie, z dnia przy zdaniu; gdy notatka albo orzeczenie mówi co innego, obowiązuje ono, chyba że zdanie jest nowsze; z dwóch zdań późniejsze)";
const NAGLOWEK_EN: &str = "## The owner's words from past conversations (verbatim, as of the date shown; when a note or ruling says otherwise, it holds unless the words are newer; of two sentences the later one wins)";

/// Blok przypomnienia, pod notatkami.
pub(crate) fn blok(zdania: &[Zdanie], angielski: bool) -> Vec<String> {
    if zdania.is_empty() {
        return Vec::new();
    }
    let mut out = vec![if angielski { NAGLOWEK_EN } else { NAGLOWEK }.to_owned()];
    out.extend(zdania.iter().map(|z| format!("- {}: „{}”", z.kiedy, z.tekst)));
    out
}

#[cfg(test)]
#[path = "doslownie_testy.rs"]
mod testy;
