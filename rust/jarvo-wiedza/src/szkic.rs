//! Szukanie w czasie pisania: właściciel jeszcze pisze, a wybór notatek do tury już powstaje.
//!
//! Panel oddaje szkic wtyczce w procesie bramy. Od razu idzie szybkie szukanie, potem w tle wybór szybkim modelem
//! floty. `przed::przypomnienie` bierze gotowy wybór, gdy szkic zgadza się z wiadomością, i nigdy na niego nie czeka.
//! Wszystko żyje tylko w pamięci procesu i znika po turze, po skasowaniu tekstu albo po minucie.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::wklejka;
use jarvo_logika_panelu::hq_scalanie;
use jarvo_skarbiec::indeks::Indeks;
use jarvo_skarbiec::jezyki::wzor;
use jarvo_skarbiec::skarbiec::{Skarbiec, zawiera_sekret};
use jarvo_skarbiec::wektory::KlientWektorow;

use crate::dopytanie;
use crate::metody_ix::tekst_wymagany;
use crate::przed::{self, Profil, przytnij};
use crate::sesja_omp;
use crate::szukanie::{self, Szukanie, rdzenie};
use crate::zdanie;

pub(crate) const WAZNOSC_S: u64 = 60;
const MAX_SZKICOW: usize = 16;
/// Dłuższy tekst to wklejka, nie pisanie: zostaje zwykłe szukanie.
pub(crate) const MAX_ZNAKOW: usize = 4_000;
const MIN_SLOW: usize = 2;
/// Najwięcej pytań do modelu o jedną wiadomość (panel pilnuje tempa, to jest granica kosztu).
pub(crate) const MAX_PYTAN: u32 = 10;
/// Szukanie takie jak przy pomiarze wyboru: 50 wyników, modelowi pokazujemy pierwsze 30.
const LIMIT_SZUKANIA: usize = 50;
const KANDYDATOW: usize = 30;
const MAX_WYBRANYCH: usize = 5;
/// Tyle pierwszych notatek zwykłego szukania po całej wiadomości zostaje w piątce mimo wyboru modelu: szkic mógł nie
/// mieć jeszcze najważniejszego słowa.
const PEWNE_Z_SILNIKA: usize = 2;
const ZNAKOW_STRESZCZENIA: usize = 140;
const ZNAKOW_ZDANIA: usize = 160;
const ZNAKOW_POPRZEDNIEJ: usize = 300;
/// Jaką część słów wysłanej wiadomości musi mieć szkic. Z samego szkicu nie może zniknąć żadne słowo: inna nazwa
/// w tym samym zdaniu to inne pytanie.
const MIN_POKRYCIA: f64 = 0.5;
/// Od takiej części wspólnych słów (krótszego z tekstów) szkic uznajemy za początek tej wiadomości i kasujemy.
const MIN_TA_SAMA: f64 = 0.5;

/// Od tego nagłówka panel dopisuje do wiadomości ścieżki załączników.
const ZALACZNIKI: &str = "\n\nZałączniki (pliki na dysku floty):";

const PROMPT: &str = "Właściciel napisał wiadomość do swojego agenta. Zanim agent odpowie, dostanie notatki z pamięci. Wybierz notatki, które pomogą mu odpowiedzieć albo dobrze wykonać polecenie: takie, które zawierają odpowiedź, wcześniejszą decyzję, zasadę albo stan tej sprawy.

Zasady:
- Wiadomość bywa potoczna, bez polskich znaków i z literówkami, po polsku albo po angielsku, a notatki bywają w drugim języku. Zrozum, o co chodzi, i nie szukaj samych wspólnych słów.
- Najpierw notatka, która wprost odpowiada na wiadomość, potem pokrewne. Najwyżej 5.
- Gdy wiadomość to podziękowanie, powitanie, potwierdzenie albo zwykły komentarz, nie wybieraj nic.
";

static LICZBA_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\d+").expect("wzór numeru notatki"));
/// Panel z blokiem kontekstu stawia treść właściciela po tym znaczniku (`rejestr.rs`, `tekst_przebiegu_wew`).
static WIADOMOSC_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?m)^\[Wiadomość właściciela [0-9a-f]+\]\n").expect("wzór znacznika wiadomości"));

/// Słowa, przy których wyraz z cyfrą albo znakiem specjalnym jest pewnie hasłem, także w „hasło do banku to …”.
static MOWA_O_SEKRECIE_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}\b",
        r"has[łl][aoeu]\w*|pin\w{0,3}|klucz\w{0,3} (?:api|dostępu|prywatn\w+)|pesel\w{0,3}|kod\w{0,3}\D{0,20}\d{4,8}",
        r"pass(?:word|code|phrase|wd)?s?|pwd|cvv|cvc|secret|(?:api|access|private)[ _-]?key|ssn|social security|codes?\D{0,20}\d{4,8}",
    )
});
/// Słowa odzyskiwania portfela nie mają cyfr, więc sama wzmianka wystarcza.
static FRAZA_ODZYSKIWANIA_RE: LazyLock<Regex> = LazyLock::new(|| {
    wzor(
        r"(?i)\b{}\b",
        r"fraz\w{1,2} (?:odzyskiwania|seed)|słowa odzyskiwania",
        r"(?:seed|recovery|backup) (?:phrase|words)|mnemonic",
    )
});
static ADRES_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"https?://\S+").expect("wzór adresu"));
static DLUGI_NUMER_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\d(?:[ -]?\d){12,}").expect("wzór długiego numeru"));

/// Ostrzej niż `zawiera_sekret`, bo pomyłka nic nie kosztuje: tura idzie wtedy zwykłym szukaniem.
fn moze_byc_sekretem(tekst: &str) -> bool {
    if zawiera_sekret(tekst).is_some() {
        return true;
    }
    let tekst = &ADRES_RE.replace_all(tekst, " "); // numer wpisu w linku to nie numer karty
    if DLUGI_NUMER_RE.is_match(tekst) || FRAZA_ODZYSKIWANIA_RE.is_match(tekst) {
        return true;
    }
    let mowa = MOWA_O_SEKRECIE_RE.is_match(tekst);
    tekst.split_whitespace().any(|w| {
        let w = w.trim_matches(|c: char| ".,;:!?()[]\"'„”".contains(c));
        let cyfra = w.chars().any(|c| c.is_ascii_digit());
        let litera = w.chars().any(char::is_alphabetic);
        let znak = w.chars().any(|c| "!@#$%^&*+=~?".contains(c));
        let dlugosc = w.chars().count();
        (mowa && dlugosc >= 4 && (cyfra || znak))
            || (cyfra && litera && znak && dlugosc >= 8)
            || (cyfra && litera && dlugosc >= 24 && !w.contains('/'))
    })
}

struct Wybor {
    slowa: HashSet<String>,
    notatki: Vec<Value>,
}

struct Szkic {
    /// Czyja pamięć: profil Hermesa albo `s:<klucz>` sesji omp. Wybór z jednej bazy nie trafia do rozmowy z drugą.
    mozg: String,
    nr: u64,
    zmiana: Instant,
    pytan: u32,
    slowa: HashSet<String>,
    kandydaci: Vec<Value>,
    wybor: Option<Wybor>,
}

/// Co wyszło ze szkicu dla tej tury; `nazwa` idzie do dziennika przypomnień.
#[derive(Debug, PartialEq)]
pub(crate) enum Gotowe {
    /// Szkicu nie było.
    Brak,
    /// Szkic pasuje, ale model nie zdążył.
    Niegotowe,
    /// Gotowy wybór dotyczy innej treści niż wysłana.
    Niezgodne,
    Wybrane(Vec<Value>),
}

impl Gotowe {
    pub(crate) fn nazwa(&self) -> Option<&'static str> {
        match self {
            Self::Brak => None,
            Self::Niegotowe => Some("nie zdążył"),
            Self::Niezgodne => Some("inna treść"),
            Self::Wybrane(_) => Some("gotowy"),
        }
    }
}

static SZKICE: LazyLock<Mutex<HashMap<String, Szkic>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

/// Zamek z usuniętymi przeterminowanymi szkicami.
fn szkice() -> MutexGuard<'static, HashMap<String, Szkic>> {
    let mut s = SZKICE.lock().unwrap_or_else(|e| e.into_inner());
    s.retain(|_, x| x.zmiana.elapsed() < Duration::from_secs(WAZNOSC_S));
    s
}

/// Czy to ten sam rdzeń: równy, niedopisany w szkicu albo z jedną literówką (liczby tylko równe).
fn to_samo(szkic: &str, wiadomosc: &str) -> bool {
    if szkic == wiadomosc {
        return true;
    }
    if [szkic, wiadomosc]
        .iter()
        .any(|w| w.contains(|c: char| c.is_ascii_digit()))
    {
        return false;
    }
    let (a, b): (Vec<char>, Vec<char>) = (szkic.chars().collect(), wiadomosc.chars().collect());
    if a.len() < b.len() && b.starts_with(&a) {
        return true;
    }
    if a.len().min(b.len()) < 4 {
        return false;
    }
    let i = a.iter().zip(&b).take_while(|(x, y)| x == y).count();
    let (ra, rb) = (&a[i..], &b[i..]);
    let zamienione = ra.len() > 1 && rb.len() > 1 && ra[0] == rb[1] && ra[1] == rb[0];
    // rdzeń jest ucięty do 5 liter, więc po zgubionej albo dodanej literze reszta zgadza się tylko początkiem
    let zgodna = |x: &[char], y: &[char]| x.iter().zip(y).all(|(p, q)| p == q);
    (zamienione && ra[2..] == rb[2..])
        || (a.len() == b.len() && ra[1..] == rb[1..])
        || (rb.len() > 1 && zgodna(ra, &rb[1..]))
        || (ra.len() > 1 && zgodna(&ra[1..], rb))
}

fn wspolne(szkic: &HashSet<String>, wiadomosc: &HashSet<String>) -> usize {
    wiadomosc.iter().filter(|w| szkic.iter().any(|s| to_samo(s, w))).count()
}

/// Wybór jest aktualny: wszystkie słowa szkicu są w wiadomości, a wiadomość nie urosła ponad miarę.
fn zgodne(szkic: &HashSet<String>, wiadomosc: &HashSet<String>) -> bool {
    szkic.iter().all(|s| wiadomosc.iter().any(|w| to_samo(s, w)))
        && wspolne(szkic, wiadomosc) as f64 >= MIN_POKRYCIA * wiadomosc.len() as f64
}

/// Wiadomość bez bloku kontekstu, ścieżek załączników i linii dopisku, które dokłada panel, i bez wklejonych cytatów.
/// Jedno miejsce dla całej pamięci: wyciąg, przypomnienie, orzeczenia i dosłowne słowa biorą słowa właściciela stąd.
pub(crate) fn tresc_wlasciciela(wiadomosc: &str) -> Cow<'_, str> {
    let tresc = bez_kontekstu(wiadomosc);
    let tresc = tresc.split(ZALACZNIKI).next().unwrap_or(tresc);
    if tresc.contains(hq_scalanie::ZNAK_DOPISKU) {
        Cow::Owned(wklejka::slowa_wlasciciela(&hq_scalanie::bez_dopisku(tresc)).into_owned())
    } else {
        wklejka::slowa_wlasciciela(tresc)
    }
}

/// Wiadomość bez bloku kontekstu, który panel stawia przed znacznikiem treści właściciela.
pub(crate) fn bez_kontekstu(wiadomosc: &str) -> &str {
    WIADOMOSC_RE
        .find_iter(wiadomosc)
        .last()
        .map_or(wiadomosc, |m| &wiadomosc[m.end()..])
}

/// Klucz pamięci sesji omp w szkicach (tak samo nazywa ją panel).
pub(crate) fn mozg_sesji(klucz: &str) -> String {
    format!("s:{klucz}")
}

/// Bierze i kasuje szkic wysłanej wiadomości do tej pamięci: ten, z którym ma najwięcej wspólnych słów. Szkice innych rozmów zostają,
/// także gdy w tym czasie rusza inna tura.
pub(crate) fn wez(mozg: &str, wiadomosc: &str) -> Gotowe {
    let mut szkice = szkice();
    if szkice.is_empty() {
        return Gotowe::Brak;
    }
    let slowa = rdzenie(&tresc_wlasciciela(wiadomosc));
    let Some(klucz) = szkice
        .iter()
        .filter(|(_, s)| s.mozg == mozg)
        .map(|(k, s)| (wspolne(&s.slowa, &slowa), s.slowa.len().min(slowa.len()), k))
        .filter(|(wspolne, krotszy, _)| *wspolne > 0 && *wspolne as f64 >= MIN_TA_SAMA * *krotszy as f64)
        .max()
        .map(|(_, _, k)| k.clone())
    else {
        return Gotowe::Brak;
    };
    let Some(s) = szkice.remove(&klucz) else {
        return Gotowe::Brak;
    };
    match s.wybor {
        Some(w) if zgodne(&w.slowa, &slowa) => Gotowe::Wybrane(w.notatki),
        None if zgodne(&s.slowa, &slowa) => Gotowe::Niegotowe,
        _ => Gotowe::Niezgodne,
    }
}

pub(crate) fn plik(notatka: &Value) -> &str {
    let sciezka = notatka.get("sciezka").and_then(Value::as_str).unwrap_or("");
    sciezka.split_once('#').map_or(sciezka, |(p, _)| p)
}

/// Lista przypomnienia: wybór modelu, w piątce zawsze także pierwsze notatki silnika, potem reszta silnika.
pub fn uloz(silnik: &[Value], wybrane: &[Value], limit: usize) -> Vec<Value> {
    let ma = |lista: &[Value], n: &Value| lista.iter().any(|x| plik(x) == plik(n));
    let pewne = &silnik[..silnik.len().min(PEWNE_Z_SILNIKA)];
    let mut out: Vec<Value> = wybrane.iter().take(MAX_WYBRANYCH).cloned().collect();
    for n in pewne {
        if ma(&out, n) {
            continue;
        }
        if out.len() >= MAX_WYBRANYCH
            && let Some(i) = out.iter().rposition(|x| !ma(pewne, x))
        {
            out.remove(i);
        }
        out.push(n.clone());
    }
    for n in wybrane.iter().chain(silnik) {
        if !ma(&out, n) {
            out.push(n.clone());
        }
    }
    out.truncate(limit);
    out
}

fn prompt(tekst: &str, poprzednie: &[String], kandydaci: &[Value], zdania: &[String]) -> String {
    let mut p = format!("{PROMPT}\n");
    if !poprzednie.is_empty() {
        p.push_str("Poprzednie wiadomości właściciela w tej rozmowie, od najstarszej (wiadomość może o nich mówić):\n");
        for w in poprzednie {
            p.push_str(&format!("- {}\n", przytnij(w, ZNAKOW_POPRZEDNIEJ)));
        }
        p.push('\n');
    }
    p.push_str(&format!("Wiadomość:\n<<<\n{tekst}\n>>>\n\nNotatki:\n"));
    for (i, n) in kandydaci.iter().enumerate() {
        let pole = |k: &str| n.get(k).and_then(Value::as_str).unwrap_or("");
        p.push_str(&format!(
            "{}. {}: {}",
            i + 1,
            pole("tytul"),
            przytnij(pole("streszczenie"), ZNAKOW_STRESZCZENIA)
        ));
        if let Some(z) = zdania.get(i).filter(|z| !z.is_empty()) {
            p.push_str(&format!(" | {z}"));
        }
        p.push('\n');
    }
    p.push_str("\nNie analizuj i nie rozważaj. Od razu wypisz same numery po przecinku, od najlepszej. Gdy nic nie pasuje, wypisz: 0");
    p
}

/// Zdanie notatki z największą liczbą słów szkicu, którego nie widać w streszczeniu: po nim model poznaje odpowiedź.
fn pasujace_zdanie(sk: &Skarbiec, n: &Value, slowa: &HashSet<String>) -> String {
    let pole = |k: &str| n.get(k).and_then(Value::as_str).unwrap_or("");
    let widac = przytnij(pole("streszczenie"), ZNAKOW_STRESZCZENIA);
    let zdania = sk
        .wczytaj(pole("sciezka"))
        .map(|n| zdanie::pasujace(slowa, &n.tresc, &widac, 1, false));
    zdania
        .ok()
        .and_then(|z| z.into_iter().next())
        .map_or_else(String::new, |(_, z)| przytnij(&z, ZNAKOW_ZDANIA))
}

/// Pamięć, z której szkic wybiera notatki: skarbiec profilu Hermesa albo własna baza sesji omp (docs/WIEDZA.md §4c).
struct Baza {
    sk: Skarbiec,
    /// Katalog stanu z adresem usługi wektorów, zawsze ze skarbca instalacji.
    wektory: PathBuf,
    zakres: Vec<String>,
    agent: String,
    wlasna: bool,
}

fn baza(home: &Path, sesja: &str) -> Result<Option<Baza>, Blad> {
    if !sesja.is_empty() {
        let (_, stan) = przed::sciezki(home);
        return Ok(sesja_omp::konfig(&stan, sesja)?
            .map(|cfg| sesja_omp::skarbiec(&cfg))
            .transpose()?
            .map(|sk| Baza {
                sk,
                wektory: stan,
                zakres: Vec::new(),
                agent: String::new(),
                wlasna: true,
            }));
    }
    let profil = Profil::nowy(home, "", "primary", "")?;
    let zakres = profil.zakres()?;
    Ok(profil.skarbiec().cloned().map(|sk| Baza {
        wektory: sk.stan.clone(),
        sk,
        zakres,
        agent: profil.agent.clone(),
        wlasna: false,
    }))
}

/// `szkic.nowy`: pytanie do modelu, `null`, gdy szkicu już nie ma (skasowany tekst, sekret, wklejka), albo `false`,
/// gdy poprzedni zostaje w mocy (te same słowa, starszy numer, wyczerpana granica). `nr` rośnie z każdym szkicem okna, więc spóźniony starszy szkic nic nie zmienia.
fn nowy(home: &Path, sesja: &str, klucz: &str, nr: u64, tekst: &str, poprzednie: &[String]) -> Result<Value, Blad> {
    let mozg = if sesja.is_empty() {
        przed::profil(home)
    } else {
        mozg_sesji(sesja)
    };
    let slowa = rdzenie(tekst);
    let mut szukane = slowa.clone();
    szukane.extend(poprzednie.iter().flat_map(|p| rdzenie(p)));
    {
        let mut szkice = szkice();
        if szkice.get(klucz).is_some_and(|s| s.nr >= nr) {
            return Ok(Value::Bool(false));
        }
        if slowa.len() < MIN_SLOW || tekst.chars().count() > MAX_ZNAKOW || moze_byc_sekretem(tekst) {
            szkice.remove(klucz);
            return Ok(Value::Null);
        }
        if !szkice.contains_key(klucz) && szkice.len() >= MAX_SZKICOW {
            return Ok(Value::Null);
        }
        let s = szkice.entry(klucz.to_owned()).or_insert_with(|| Szkic {
            mozg: mozg.clone(),
            nr: 0,
            zmiana: Instant::now(),
            pytan: 0,
            slowa: HashSet::new(),
            kandydaci: Vec::new(),
            wybor: None,
        });
        s.zmiana = Instant::now();
        if s.mozg != mozg {
            // to samo okno pisze teraz do kogo innego: wybór z poprzedniej bazy przepada
            s.mozg = mozg;
            s.slowa.clear();
            s.wybor = None;
        }
        if s.slowa == slowa || s.pytan >= MAX_PYTAN {
            return Ok(Value::Bool(false));
        }
        s.nr = nr;
        s.pytan += 1;
        s.slowa = slowa;
        s.kandydaci.clear();
    }
    let Some(baza) = baza(home, sesja)? else {
        return Ok(Value::Null);
    };
    let sk = &baza.sk;
    let mut ix = Indeks::nowy(sk.clone())?;
    if baza.wlasna {
        // notatki tej bazy pisze sam agent sesji, między turami i bez indeksowania
        szukanie::odswiez_przed_tura(&mut ix)?;
    }
    let klient = KlientWektorow::nowy(&baza.wektory, None);
    let wektory: Option<&dyn jarvo_skarbiec::wektory::Osadzacz> = if klient.dostepny() { Some(&klient) } else { None };
    let kandydaci = dopytanie::szukaj(
        &mut ix,
        tekst,
        poprzednie,
        &Szukanie {
            limit: LIMIT_SZUKANIA,
            wektory,
            zakres: &baza.zakres,
            wlasna_baza: baza.wlasna,
            ..Default::default()
        },
        &baza.agent,
    );
    ix.zamknij();
    let (mut kandydaci, _) = kandydaci?;
    if baza.wlasna {
        kandydaci.retain(sesja_omp::aktualna);
    }
    kandydaci.truncate(KANDYDATOW);
    let zdania: Vec<String> = kandydaci.iter().map(|n| pasujace_zdanie(sk, n, &szukane)).collect();
    Ok(zakoncz_nowy(klucz, nr, tekst, poprzednie, kandydaci, &zdania))
}

fn zakoncz_nowy(
    klucz: &str,
    nr: u64,
    tekst: &str,
    poprzednie: &[String],
    kandydaci: Vec<Value>,
    zdania: &[String],
) -> Value {
    let mut szkice = szkice();
    let Some(s) = szkice.get_mut(klucz) else {
        return Value::Null;
    };
    if s.nr != nr {
        return Value::Bool(false);
    }
    if kandydaci.is_empty() {
        return Value::Null;
    }
    let pytanie = prompt(tekst, poprzednie, &kandydaci, zdania);
    s.kandydaci = kandydaci;
    Value::String(pytanie)
}

/// `szkic.wybor`: numery z odpowiedzi modelu. Szkic nowszy niż pytanie albo skasowany: odpowiedź przepada.
fn wybor(klucz: &str, nr: u64, odpowiedz: &str) {
    let mut szkice = szkice();
    let Some(s) = szkice.get_mut(klucz).filter(|s| s.nr == nr) else {
        return;
    };
    let mut notatki: Vec<Value> = Vec::new();
    for m in LICZBA_RE.find_iter(odpowiedz) {
        if let Some(n) = m
            .as_str()
            .parse::<usize>()
            .ok()
            .and_then(|i| s.kandydaci.get(i.checked_sub(1)?))
            && !notatki.contains(n)
        {
            notatki.push(n.clone());
            if notatki.len() == MAX_WYBRANYCH {
                break;
            }
        }
    }
    s.wybor = Some(Wybor {
        slowa: s.slowa.clone(),
        notatki,
    });
}

/// Lista tekstów z Pythona; brak albo zły typ to pusta lista.
pub(crate) fn teksty(v: Option<&Value>) -> Vec<String> {
    v.and_then(Value::as_array)
        .map(|l| l.iter().filter_map(|x| x.as_str().map(str::to_owned)).collect())
        .unwrap_or_default()
}

pub(crate) fn wywolaj(operacja: &str, mapa: &Map<String, Value>) -> Result<Value, Blad> {
    let nr = || {
        mapa.get("nr")
            .and_then(Value::as_u64)
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "argument nr musi być liczbą nieujemną"))
    };
    match operacja {
        "nowy" => nowy(
            Path::new(tekst_wymagany(mapa, "home")?),
            mapa.get("sesja").and_then(Value::as_str).unwrap_or(""),
            tekst_wymagany(mapa, "klucz")?,
            nr()?,
            tekst_wymagany(mapa, "tekst")?,
            &teksty(mapa.get("poprzednie")),
        ),
        "wybor" => {
            wybor(
                tekst_wymagany(mapa, "klucz")?,
                nr()?,
                tekst_wymagany(mapa, "odpowiedz")?,
            );
            Ok(Value::Null)
        }
        // przypomnienie sesji omp składa inny proces, więc gotowy wybór oddaje mu brama
        "wez" => {
            let gotowe = wez(
                &mozg_sesji(tekst_wymagany(mapa, "sesja")?),
                tekst_wymagany(mapa, "tekst")?,
            );
            let stan = gotowe.nazwa();
            let notatki = match gotowe {
                Gotowe::Wybrane(n) => n,
                _ => Vec::new(),
            };
            Ok(json!({"stan": stan, "notatki": notatki}))
        }
        "sprzatnij" => {
            drop(szkice());
            Ok(Value::Null)
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja: szkic.{operacja}"),
        )),
    }
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn slowa_wlasciciela_bez_kontekstu_zalacznikow_i_dopisku_panelu() {
        let dopisek = "[Panel: dopisek w trakcie pracy, nr p_1. Odpowiedz właścicielowi krótko i pracuj dalej.]";
        let blok = "[Jarvo: kontekst]\nWeb: strona stoi od rana\n\n[Wiadomość właściciela 7f3a9c]\n";
        for wiadomosc in [
            format!("zmień cenę na 50\n\n{dopisek}"),
            format!("{blok}zmień cenę na 50\n\n{dopisek}"),
            format!("{blok}zmień cenę na 50\n\nZałączniki (pliki na dysku floty):\n- /tmp/cennik.pdf"),
            "zmień cenę na 50".to_owned(),
        ] {
            assert_eq!(tresc_wlasciciela(&wiadomosc), "zmień cenę na 50", "{wiadomosc}");
        }
    }

    static ZAMEK: Mutex<()> = Mutex::new(());

    fn dodaj(klucz: &str, tekst: &str, zmiana: Instant) {
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).insert(
            klucz.to_owned(),
            Szkic {
                mozg: "jarvo".to_owned(),
                nr: 7,
                zmiana,
                pytan: 1,
                slowa: rdzenie(tekst),
                kandydaci: ["a", "b", "c"].iter().map(|s| json!({"sciezka": s})).collect(),
                wybor: None,
            },
        );
    }

    #[test]
    fn wybor_bierze_tylko_zgodna_wiadomosc_i_tylko_raz() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let szkic = "jakie kolory ma marka Acme na stronie";
        dodaj("k", szkic, Instant::now());
        wybor("k", 6, "3"); // odpowiedź na starszy szkic
        assert_eq!(wez("jarvo", szkic), Gotowe::Niegotowe);
        dodaj("k", szkic, Instant::now());
        wybor("k", 7, "2, 9, 2, 1");
        let z_kontekstem =
            format!("[Jarvo: kontekst]\nWeb: coś innego\n\n[Wiadomość właściciela a1b2c3]\n{szkic} głównej?");
        assert_eq!(
            wez("jarvo", &z_kontekstem),
            Gotowe::Wybrane(vec![json!({"sciezka": "b"}), json!({"sciezka": "a"})])
        );
        assert_eq!(wez("jarvo", szkic), Gotowe::Brak);
    }

    #[test]
    fn wybor_odpada_po_zmianie_slowa_a_zostaje_po_literowce_i_dopisaniu() {
        let zg = |a: &str, b: &str| zgodne(&rdzenie(a), &rdzenie(b));
        let szkic = "jakie kolory ma marka Acme na stro";
        assert!(zg(szkic, "Jakie kolory ma marka Acme na stronie?"));
        assert!(zg("jakie koolry ma mraka Acme", "jakie kolory ma marka Acme"));
        assert!(zg("wylacz seriwer z gpu", "wyłącz serwer z GPU"));
        assert!(
            !zg(szkic, "jakie kolory ma marka Enigma na stronie"),
            "inna nazwa to inne pytanie"
        );
        assert!(!zg("faktura 1204 dla Acme", "faktura 1205 dla Acme"));
        assert!(zg(
            "what colours does Acme use on their sit",
            "What colours does Acme use on their site?"
        ));
        assert!(zg("sprawdz invoice od Acme", "sprawdź invoice od Acme pls"));
        assert!(!zg("what colours does Acme use", "what colours does Enigma use"));
        assert!(!zg(szkic, "nieważne"));
        assert!(!zg(
            "sprawdź stronę",
            "sprawdź stronę, bo klient z Gdańska pytał o mapę dojazdu, formularz i cennik zdjęć"
        ));
    }

    #[test]
    fn inna_tresc_i_przeterminowany_szkic_nie_daja_wyboru() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        dodaj("k", "jakie kolory ma marka Acme", Instant::now());
        wybor("k", 7, "1");
        assert_eq!(
            wez(
                "jarvo",
                "marka Acme zamówiła paczki, wyślij jutro kuriera do magazynu w Gdańsku"
            ),
            Gotowe::Niezgodne
        );
        dodaj("k", "jakie kolory ma marka Acme", Instant::now());
        assert_eq!(wez("jarvo", "wyłącz serwer"), Gotowe::Brak);
        assert!(szkice().contains_key("k"), "szkic innej rozmowy zostaje");
        if let Some(dawno) = Instant::now().checked_sub(Duration::from_secs(WAZNOSC_S + 1)) {
            dodaj("k", "jakie kolory ma marka Acme", dawno);
            assert!(szkice().is_empty());
        }
    }

    #[test]
    fn wybor_na_poczatku_a_pierwsze_z_silnika_zostaja_w_piatce() {
        let n = |l: &[&str]| -> Vec<Value> { l.iter().map(|s| json!({"sciezka": s})).collect() };
        let s =
            |l: Vec<Value>| -> Vec<String> { l.iter().map(|x| x["sciezka"].to_string().replace('"', "")).collect() };
        let silnik = n(&["a", "b#X", "c", "d", "e"]);
        assert_eq!(
            s(uloz(&silnik, &n(&["v", "w", "x", "y", "b"]), 7)),
            ["v", "w", "x", "b", "a", "y", "c"]
        );
        assert_eq!(s(uloz(&silnik, &[], 3)), ["a", "b#X", "c"]);
    }

    #[test]
    fn sekret_wklejka_i_pusty_tekst_kasuja_szkic_bez_pytania() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        assert!(!moze_byc_sekretem("ile tokenów na sekundę daje Enigma na RX 7900 XTX?"));
        for t in [
            "my bank password is kitty22",
            "the wifi passcode: 8841",
            "pin to 4821 for the front door",
            "the verification code is 553201",
            "here's my api key abc-123",
            "SSN 078-05-1120",
            "seed phrase apple river stone",
            "mój password to Kotek!9",
            "pesel 90010112345",
        ] {
            assert!(moze_byc_sekretem(t), "{t}");
        }
        for t in [
            "how do I reset a password in the shop panel?",
            "how many tokens per second on the RX 7900 XTX?",
            "what did we decide about the pin colours",
        ] {
            assert!(!moze_byc_sekretem(t), "{t}");
        }
        assert!(!moze_byc_sekretem(
            "popraw stronę Acme na 2 kolumny, wersja v4.1 z 24.12, zobacz https://x.com/a/status/2132415016724828350?s=46, a kod strony?"
        ));
        for tekst in [
            "",
            "hasło do banku to kotek2345",
            "zaloguj się na stronę Kotek!2345",
            "kod z sms to 482913",
            "zapłać kartą 4111 1111 1111 1111 za hosting",
            "użyj na stronie abcd1234efgh5678ijkl9012",
            &"słowo ważne ".repeat(500),
        ] {
            dodaj("s", "jakie kolory ma marka Acme", Instant::now());
            let r = nowy(Path::new("/nie-ma"), "", "s", 8, tekst, &[]).expect("szkic");
            assert!(r.is_null() && !szkice().contains_key("s"));
        }
    }

    #[test]
    fn przestarzale_szukanie_zwraca_false_a_brak_szkicu_null() {
        let _g = ZAMEK.lock().unwrap_or_else(|e| e.into_inner());
        SZKICE.lock().unwrap_or_else(|e| e.into_inner()).clear();
        let kand = vec![json!({"sciezka": "a", "tytul": "T", "streszczenie": "S"})];
        let zdania = vec!["Z".to_owned()];

        // brak klucza (szkic skasowany) → null
        assert_eq!(
            zakoncz_nowy("brak", 1, "pytanie", &[], kand.clone(), &zdania),
            Value::Null
        );
        assert_eq!(zakoncz_nowy("brak", 1, "pytanie", &[], Vec::new(), &[]), Value::Null);

        // nowszy numer szkicu w pamięci (dodaj ustawia nr = 7) → false także dla pustych wyników
        dodaj("k", "jakie kolory ma marka Acme", Instant::now());
        assert_eq!(
            zakoncz_nowy("k", 6, "pytanie", &[], kand.clone(), &zdania),
            Value::Bool(false)
        );
        assert_eq!(
            zakoncz_nowy("k", 6, "pytanie", &[], Vec::new(), &[]),
            Value::Bool(false)
        );

        // zgodny numer → null gdy pusto, prompt gdy są kandydaci
        assert_eq!(zakoncz_nowy("k", 7, "pytanie", &[], Vec::new(), &[]), Value::Null);
        assert!(zakoncz_nowy("k", 7, "pytanie", &[], kand, &zdania).is_string());
    }
}
