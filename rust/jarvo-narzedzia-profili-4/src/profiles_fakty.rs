//! Brief do filmu (`out/fakty.json`) Sherlocka: szablon, kontrola liczb z rejestrem źródeł i ten sam zapis liczb
//! co u Wideografa. Logika bez Pythona; plik `profiles/jarvo-sherlock/scripts/fakty.py` tylko re-eksportuje moduł.

use std::fs;
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz};
use jarvo_fundament::system;

/// Wersja formatu briefu.
pub const WERSJA: i64 = 1;
/// Oceny wiarygodności źródła od najlepszej do najsłabszej.
pub const TIERY: [&str; 4] = ["A", "B", "C", "D"];
/// Ile liczb do wyboru potrzeba na długość filmu (lektor użyje części; reszta to zapas na ekran i pytania).
pub const LICZBY_NA_DLUGOSC: [(i64, (i64, i64)); 4] = [(90, (3, 6)), (180, (8, 10)), (300, (10, 16)), (480, (18, 24))];
/// Cel liczby analogii do wyboru.
pub const ANALOGII_CEL: i64 = 5;
/// Górny limit terminów słowniczka.
pub const SLOWNICZEK_MAX: usize = 30;
/// Mnożniki liczb w zapisie polskim i angielskim.
pub const MNOZNIKI: [(&str, f64); 11] = [
    ("tys", 1e3),
    ("tysięcy", 1e3),
    ("tysiące", 1e3),
    ("thousand", 1e3),
    ("k", 1e3),
    ("mln", 1e6),
    ("million", 1e6),
    ("M", 1e6),
    ("mld", 1e9),
    ("billion", 1e9),
    ("B", 1e9),
];
/// Wzór niewypełnionego pola z szablonu (publiczny `ZNACZNIK` modułu Pythona).
pub const WZOR_ZNACZNIKA: &str = r"<[^<>]{3,}>";

/// Opis CLI (dawny `__doc__` modułu Pythona); argparse wstawia go w pomoc główną.
pub const OPIS_CLI: &str = "\
Brief do filmu (`out/fakty.json`): fakty, liczby ze źródłem, analogie i słowniczek dla Wideografa.

    python3 fakty.py szablon [-o out/fakty.json] [--temat \"Jak działa kolejka\"] [--dlugosc 90]
    python3 fakty.py sprawdz out/fakty.json [--rejestr out/zrodla.json] [--dlugosc 90] [--json]

Wideograf czyta brief przy `film.py narracja` (liczba lektora z listy niepewnych zatrzymuje syntezę, liczba bez
pokrycia daje ostrzeżenie, `slowniczek[].wymowa` mówi lektorowi, jak czytać termin) i przy pomiarze animacji
(liczby na ekranie). Dlatego każda liczba w `liczby` musi naprawdę stać w przeczytanym źródle z rejestru
(`sources.py`, tekst w `strony/<n>.txt` albo cytat-dowód), a wszystko, czego nie da się potwierdzić, idzie do
`niepewne` i nie trafia ani do lektora, ani na ekran. Format i zasady: skill raport-sledztwa,
references/brief-do-filmu.md.

`sprawdz` (kod 1 = błędy): pola obowiązkowe bez znaczników <…> z szablonu, każda liczba z id, wartością cyframi,
twierdzeniem i numerami źródeł; z rejestrem: źródło istnieje, jest przeczytane, ma ocenę A–C (D albo bez oceny =
do `niepewne`), deklarowany tier nie jest lepszy niż w rejestrze, a wartość jest w tekście źródła (też zapis
z mnożnikiem: „3,5 mln” = „3 500 000” = „3.5 million”); analogia ma `psuje_sie`. Ostrzeżenia: liczba bez
przeliczenia na skalę (`skala`) albo bez daty, mniej liczb, niż potrzeba na długość filmu, mniej niż 3 analogie,
słowniczek ponad 30 terminów, brak rejestru.";

/// Jedno dopasowanie liczby z zapisu: grupa 1, opcjonalny ułamek i opcjonalny mnożnik.
#[derive(Debug, Clone, PartialEq)]
struct Dopasowanie {
    zapis: String,
    wartosci: Vec<f64>,
    ma_mnoznik: bool,
}

#[derive(Debug)]
struct Zrodlo {
    id: Value,
    mapa: Map<String, Value>,
}

fn cyfra(z: char) -> bool {
    wartosc_cyfry(z).is_some()
}

/// `\w` z Pythona: alfanumeryczne Unicode i podkreślenie.
fn slowo(z: char) -> bool {
    z.is_alphanumeric() || z == '_'
}

fn granica(znaki: &[char], pozycja: usize) -> bool {
    let przed = pozycja > 0 && slowo(znaki[pozycja - 1]);
    let po = pozycja < znaki.len() && slowo(znaki[pozycja]);
    przed != po
}

fn ciag_cyfr(znaki: &[char], start: usize, limit: Option<usize>) -> usize {
    let koniec = limit.map_or(znaki.len(), |l| start.saturating_add(l).min(znaki.len()));
    let mut i = start;
    while i < koniec && cyfra(znaki[i]) {
        i += 1;
    }
    i - start
}

fn dopasuj_literal(znaki: &[char], start: usize, literal: &str) -> Option<usize> {
    let litery: Vec<char> = literal.chars().collect();
    if start + litery.len() <= znaki.len() && znaki[start..start + litery.len()] == litery[..] {
        Some(start + litery.len())
    } else {
        None
    }
}

fn koniec_slowa(znaki: &[char], start: usize) -> usize {
    let mut i = start;
    while i < znaki.len() && slowo(znaki[i]) {
        i += 1;
    }
    i
}

/// Mnożnik na pozycji `start` (już po `\s*`), w kolejności alternatyw wzorca.
fn dopasuj_mnoznik(znaki: &[char], start: usize) -> Option<(String, usize)> {
    let wynik = |koniec: usize| -> (String, usize) { (znaki[start..koniec].iter().collect(), koniec) };
    if let Some(koniec_tys) = dopasuj_literal(znaki, start, "tys") {
        if znaki.get(koniec_tys) == Some(&'.') && granica(znaki, koniec_tys + 1) {
            return Some(wynik(koniec_tys + 1));
        }
        if granica(znaki, koniec_tys) {
            return Some(wynik(koniec_tys));
        }
    }
    for literal in ["tysięcy", "tysiące", "mln"] {
        if let Some(koniec) = dopasuj_literal(znaki, start, literal)
            && granica(znaki, koniec)
        {
            return Some(wynik(koniec));
        }
    }
    if let Some(koniec) = dopasuj_literal(znaki, start, "milion") {
        let koniec = koniec_slowa(znaki, koniec);
        if granica(znaki, koniec) {
            return Some(wynik(koniec));
        }
    }
    if let Some(koniec) = dopasuj_literal(znaki, start, "mld")
        && granica(znaki, koniec)
    {
        return Some(wynik(koniec));
    }
    if let Some(koniec) = dopasuj_literal(znaki, start, "miliard") {
        let koniec = koniec_slowa(znaki, koniec);
        if granica(znaki, koniec) {
            return Some(wynik(koniec));
        }
    }
    for literal in ["thousand", "million", "billion", "k", "M", "B"] {
        if let Some(koniec) = dopasuj_literal(znaki, start, literal)
            && granica(znaki, koniec)
        {
            return Some(wynik(koniec));
        }
    }
    None
}

fn mnoznik(slowo: Option<&str>) -> f64 {
    let Some(slowo) = slowo.filter(|s| !s.is_empty()) else {
        return 1.0;
    };
    let s = slowo.trim_end_matches('.');
    for (klucz, wartosc) in MNOZNIKI {
        if s == klucz {
            return wartosc;
        }
    }
    if s.starts_with("milion") {
        return 1e6;
    }
    if s.starts_with("miliard") {
        return 1e9;
    }
    1.0
}

fn liczba_z_napisu(calosc: &str, ulamek: &str) -> f64 {
    let mut tekst = String::with_capacity(calosc.len() + ulamek.len() + 1);
    for z in calosc.chars() {
        if let Some(c) = wartosc_cyfry(z) {
            tekst.push(char::from_digit(c, 10).unwrap_or('0'));
        }
    }
    if !ulamek.is_empty() {
        tekst.push('.');
        for z in ulamek.chars().skip(1) {
            if let Some(c) = wartosc_cyfry(z) {
                tekst.push(char::from_digit(c, 10).unwrap_or('0'));
            }
        }
    }
    tekst.parse::<f64>().unwrap_or(f64::INFINITY)
}

fn ulamek_trzy_cyfry(ulamek: &str) -> bool {
    let znaki: Vec<char> = ulamek.chars().collect();
    znaki.len() == 4 && matches!(znaki[0], ',' | '.') && znaki[1..].iter().all(|&z| cyfra(z))
}

fn posortuj_wartosci(mut wartosci: Vec<f64>) -> Vec<f64> {
    wartosci.sort_unstable_by(|a, b| a.total_cmp(b));
    wartosci.dedup();
    wartosci
}

fn wartosci_dopasowania(calosc: &[char], ulamek: &[char], mnoznik_tekst: Option<&str>) -> Vec<f64> {
    let calosc: String = calosc.iter().collect();
    let ulamek: String = ulamek.iter().collect();
    let mut wartosci = vec![liczba_z_napisu(&calosc, &ulamek)];
    if ulamek_trzy_cyfry(&ulamek) {
        let bez_przecinka: String = ulamek.chars().skip(1).collect();
        let mut tekst = String::new();
        for z in calosc.chars().chain(bez_przecinka.chars()) {
            if let Some(c) = wartosc_cyfry(z) {
                tekst.push(char::from_digit(c, 10).unwrap_or('0'));
            }
        }
        wartosci.push(tekst.parse::<f64>().unwrap_or(f64::INFINITY));
    }
    let k = mnoznik(mnoznik_tekst);
    if k != 1.0 {
        let oryginalne = wartosci.clone();
        for v in oryginalne {
            wartosci.push(v * k);
        }
    }
    posortuj_wartosci(wartosci)
}

/// Dopasowanie na pozycji `start`, z tym samym cofaniem co wyrażenie `_LICZBA` z Pythona.
fn dopasuj_na(znaki: &[char], start: usize) -> Option<Dopasowanie> {
    if start > 0 && (slowo(znaki[start - 1]) || matches!(znaki[start - 1], ',' | '.')) {
        return None;
    }
    let maks_c = ciag_cyfr(znaki, start, Some(3));
    if maks_c == 0 {
        return None;
    }

    // Kolejność cofania: najpierw grupy tysięcy spacją, potem kropką, na końcu `\d+`.
    let mut kandydaci: Vec<usize> = Vec::new();
    for c in (1..=maks_c).rev() {
        let mut r = 0usize;
        let mut pozycja = start + c;
        while pozycja < znaki.len()
            && matches!(znaki[pozycja], ' ' | '\u{00a0}' | '\u{202f}')
            && pozycja + 4 <= znaki.len()
            && znaki[pozycja + 1..pozycja + 4].iter().all(|&z| cyfra(z))
        {
            r += 1;
            pozycja += 4;
        }
        for ile in (1..=r).rev() {
            kandydaci.push(start + c + 4 * ile);
        }
    }
    for c in (1..=maks_c).rev() {
        let mut r = 0usize;
        let mut pozycja = start + c;
        while pozycja < znaki.len()
            && znaki[pozycja] == '.'
            && pozycja + 4 <= znaki.len()
            && znaki[pozycja + 1..pozycja + 4].iter().all(|&z| cyfra(z))
        {
            r += 1;
            pozycja += 4;
        }
        for ile in (1..=r).rev() {
            let koniec = start + c + 4 * ile;
            let nastepny_cyfra = koniec < znaki.len() && cyfra(znaki[koniec]);
            let separator_cyfra =
                koniec + 1 < znaki.len() && matches!(znaki[koniec], ',' | '.') && cyfra(znaki[koniec + 1]);
            if !nastepny_cyfra && !separator_cyfra {
                kandydaci.push(koniec);
            }
        }
    }
    let maks_d = ciag_cyfr(znaki, start, None);
    if maks_d > 0 {
        kandydaci.push(start + maks_d);
    }

    for koniec_g1 in kandydaci {
        let (koniec_ulamek, ulamek_start) = if koniec_g1 < znaki.len()
            && matches!(znaki[koniec_g1], ',' | '.')
            && koniec_g1 + 1 < znaki.len()
            && cyfra(znaki[koniec_g1 + 1])
        {
            let dl = ciag_cyfr(znaki, koniec_g1 + 1, None);
            let koniec = koniec_g1 + 1 + dl;
            (koniec, Some(koniec_g1))
        } else {
            if koniec_g1 < znaki.len() && cyfra(znaki[koniec_g1]) {
                continue;
            }
            (koniec_g1, None)
        };
        let mut koniec = koniec_ulamek;
        let spacje_koniec = {
            let mut p = koniec;
            while p < znaki.len() && system::py_isspace(znaki[p]) {
                p += 1;
            }
            p
        };
        let mut mnoznik_tekst: Option<String> = None;
        if let Some((tekst, k)) = dopasuj_mnoznik(znaki, spacje_koniec) {
            mnoznik_tekst = Some(tekst);
            koniec = k;
        }
        let zapis: String = znaki[start..koniec].iter().collect();
        let ulamek: &[char] = match ulamek_start {
            Some(u) => &znaki[u..koniec_ulamek],
            None => &[],
        };
        let wartosci = wartosci_dopasowania(&znaki[start..koniec_g1], ulamek, mnoznik_tekst.as_deref());
        return Some(Dopasowanie {
            zapis: system::py_strip(&zapis).to_owned(),
            wartosci,
            ma_mnoznik: mnoznik_tekst.is_some(),
        });
    }
    None
}

fn wszystkie_dopasowania(tekst: &str) -> Vec<Dopasowanie> {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut wynik = Vec::new();
    let mut i = 0;
    while i < znaki.len() {
        if let Some(d) = dopasuj_na(&znaki, i) {
            let dlugosc = d.zapis.chars().count();
            wynik.push(d);
            i += dlugosc.max(1);
        } else {
            i += 1;
        }
    }
    wynik
}

/// Liczby zapisane cyframi: [(zapis, możliwe wartości)]. „3,5 mln” → {3.5, 3 500 000}; „1,234” po angielsku
/// może znaczyć 1234, więc dostaje obie wartości.
pub fn liczby(tekst: &str) -> Vec<(String, Vec<f64>)> {
    wszystkie_dopasowania(tekst)
        .into_iter()
        .map(|d| (d.zapis, d.wartosci))
        .collect()
}

fn rowne(a: f64, b: f64) -> bool {
    (a - b).abs() <= 1e-9 * 1.0_f64.max(a.abs()).max(b.abs())
}

/// Czy liczba z briefu stoi w tekście źródła (dowolny zapis tej samej wartości).
pub fn wartosc_w_tekscie(wartosc: &str, tekst: &str) -> bool {
    let dopasowania = wszystkie_dopasowania(wartosc);
    let Some(pierwsze) = dopasowania.first() else {
        return false;
    };
    let szukane: Vec<f64> = if pierwsze.ma_mnoznik {
        pierwsze
            .wartosci
            .iter()
            .copied()
            .max_by(|a, b| a.total_cmp(b))
            .into_iter()
            .collect()
    } else {
        pierwsze.wartosci.clone()
    };
    let w_tekscie: Vec<f64> = wszystkie_dopasowania(tekst)
        .into_iter()
        .flat_map(|d| d.wartosci)
        .collect();
    szukane.iter().any(|a| w_tekscie.iter().any(|v| rowne(*a, *v)))
}

fn obiekt(pary: Vec<(&str, Value)>) -> Value {
    let mut mapa = Map::new();
    for (klucz, wartosc) in pary {
        mapa.insert(klucz.to_owned(), wartosc);
    }
    Value::Object(mapa)
}

fn napis(tekst: &str) -> Value {
    Value::String(tekst.to_owned())
}

/// Pusty brief z opisem pól.
pub fn szablon(temat: &str, dlugosc: i64) -> Value {
    let temat = if temat.is_empty() { "<temat filmu>" } else { temat };
    obiekt(vec![
        ("wersja", Value::Number(WERSJA.into())),
        ("temat", napis(temat)),
        ("dlugosc_s", Value::Number(dlugosc.into())),
        ("stan_na", napis("<RRRR-MM-DD>")),
        (
            "przeslanie",
            napis("<jedno zdanie: co widz wie po filmie, czego nie wiedział>"),
        ),
        (
            "zaskoczenie",
            napis("<najmniej oczywista rzecz w temacie, z przypisem [n]>"),
        ),
        (
            "sytuacja",
            napis("<konkretna sytuacja widza, którą da się narysować: kto, gdzie, co mu się dzieje>"),
        ),
        (
            "geneza",
            napis("<skąd się wzięło: kto, kiedy, jaki problem rozwiązywało [n]>"),
        ),
        (
            "mechanizm",
            Value::Array(vec![obiekt(vec![
                ("krok", napis("<co się dzieje>")),
                ("po_co", napis("<dlaczego tak>")),
                ("przyklad", napis("<liczba albo przykład [n]>")),
            ])]),
        ),
        (
            "granice",
            Value::Array(vec![napis("<z czym się myli, gdzie nie działa, częsty błąd>")]),
        ),
        (
            "spory",
            Value::Array(vec![napis(
                "<kto twierdzi co i na jakiej podstawie [n]; zmiany z ostatnich 2 lat>",
            )]),
        ),
        (
            "przypadki",
            Value::Array(vec![obiekt(vec![
                ("opis", napis("<prawdziwy przypadek, udany albo porażka>")),
                ("udany", Value::Bool(true)),
                ("zrodla", Value::Array(vec![Value::Number(1.into())])),
            ])]),
        ),
        (
            "liczby",
            Value::Array(vec![obiekt(vec![
                ("id", napis("L1")),
                ("wartosc", napis("<np. 3,5 mln>")),
                ("jednostka", napis("<np. bochenków rocznie>")),
                ("twierdzenie", napis("<pełne zdanie z faktem>")),
                ("zrodla", Value::Array(vec![Value::Number(1.into())])),
                ("tier", napis("A")),
                ("skala", napis("<przeliczenie, które czuć: np. jeden co 9 sekund>")),
                ("data", napis("<rok albo stan na>")),
            ])]),
        ),
        (
            "analogie",
            Value::Array(vec![obiekt(vec![
                ("analogia", napis("<np. kolejka w piekarni>")),
                ("pasuje", napis("<co oddaje dobrze>")),
                ("psuje_sie", napis("<gdzie zaczyna kłamać: tam jej nie ciągniemy>")),
            ])]),
        ),
        (
            "slowniczek",
            Value::Array(vec![obiekt(vec![
                ("termin", napis("<np. Next.js>")),
                ("prosto", napis("<po ludzku, jednym zdaniem>")),
                (
                    "wymowa",
                    napis("<jak czytać po polsku, np. nekst dżej es; puste, gdy oczywiste>"),
                ),
            ])]),
        ),
        (
            "przykladowe",
            Value::Array(vec![napis(
                "<wartość pokazowa na makiecie, np. cena 49 zł w przykładowym sklepie: oznaczona jako przykład>",
            )]),
        ),
        (
            "niepewne",
            Value::Array(vec![napis(
                "<twierdzenie, którego nie potwierdziło źródło A–C: nie trafia do lektora ani na ekran>",
            )]),
        ),
    ])
}

/// Zakres liczby liczb do wyboru na długość filmu.
pub fn zakres_liczb(dlugosc: f64) -> (i64, i64) {
    for (do_, zakres) in LICZBY_NA_DLUGOSC {
        if dlugosc <= do_ as f64 {
            return zakres;
        }
    }
    LICZBY_NA_DLUGOSC[LICZBY_NA_DLUGOSC.len() - 1].1
}

fn znacznik_w_tekscie(tekst: &str) -> bool {
    let znaki: Vec<char> = tekst.chars().collect();
    let mut i = 0;
    while i < znaki.len() {
        if znaki[i] == '<' {
            let mut j = i + 1;
            let mut licznik = 0usize;
            while j < znaki.len() && znaki[j] != '<' && znaki[j] != '>' {
                licznik += 1;
                j += 1;
            }
            if j < znaki.len() && znaki[j] == '>' && licznik >= 3 {
                return true;
            }
        }
        i += 1;
    }
    false
}

fn zbierz_znaczniki(obj: &Value, sciezka: &str, wynik: &mut Vec<String>) {
    match obj {
        Value::String(s) => {
            if znacznik_w_tekscie(s) {
                wynik.push(sciezka.to_owned());
            }
        }
        Value::Object(mapa) => {
            for (klucz, wartosc) in mapa {
                let nowa = if sciezka.is_empty() {
                    klucz.clone()
                } else {
                    format!("{sciezka}.{klucz}")
                };
                zbierz_znaczniki(wartosc, &nowa, wynik);
            }
        }
        Value::Array(lista) => {
            for (i, wartosc) in lista.iter().enumerate() {
                zbierz_znaczniki(wartosc, &format!("{sciezka}[{i}]"), wynik);
            }
        }
        _ => {}
    }
}

fn tekst_lub_pusty(v: Option<&Value>) -> String {
    match v {
        Some(x) if prawdziwa(x) => tekst_pythona(x),
        _ => String::new(),
    }
}

fn iterowalne(v: Option<&Value>) -> Result<Vec<&Value>, Blad> {
    let Some(v) = v.filter(|x| prawdziwa(x)) else {
        return Ok(Vec::new());
    };
    match v {
        Value::Array(lista) => Ok(lista.iter().collect()),
        Value::String(_) | Value::Object(_) => Ok(Vec::new()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn parsuj_json(tekst: &str) -> Result<Value, Blad> {
    if tekst.starts_with('\u{feff}') {
        return Err(Blad::Json {
            komunikat: "Unexpected UTF-8 BOM (decode using utf-8-sig)".to_owned(),
            dokument: tekst.to_owned(),
            pozycja: 0,
        });
    }
    jarvo_fundament::json::loads(tekst).map_err(|e| blad_json(tekst, &e))
}

fn poczatek_wiersza(tekst: &str, wiersz: usize) -> usize {
    if wiersz <= 1 {
        return 0;
    }
    let mut numer = 1usize;
    for (i, b) in tekst.bytes().enumerate() {
        if b == b'\n' {
            numer += 1;
            if numer == wiersz {
                return i + 1;
            }
        }
    }
    tekst.len()
}

fn granica_znaku(tekst: &str, bajt: usize) -> usize {
    let mut b = bajt.min(tekst.len());
    while b > 0 && !tekst.is_char_boundary(b) {
        b -= 1;
    }
    b
}

fn indeks_znaku(tekst: &str, bajt: usize) -> usize {
    tekst[..granica_znaku(tekst, bajt)].chars().count()
}

fn ostatni_niews(tekst: &str, koniec: usize) -> Option<usize> {
    let mut b = granica_znaku(tekst, koniec);
    while b > 0 {
        let znak = tekst[..b].chars().next_back()?;
        let start = b - znak.len_utf8();
        if !matches!(znak, ' ' | '\t' | '\n' | '\r') {
            return Some(start);
        }
        b = start;
    }
    None
}

fn cudzyslow_otwierajacy(tekst: &str, przed: usize) -> Option<usize> {
    let bajty = tekst.as_bytes();
    let mut i = przed.min(bajty.len());
    while i > 0 {
        i -= 1;
        if bajty[i] == b'"' {
            let mut n = 0usize;
            let mut j = i;
            while j > 0 && bajty[j - 1] == b'\\' {
                n += 1;
                j -= 1;
            }
            if n.is_multiple_of(2) {
                return Some(i);
            }
        }
    }
    None
}

fn niedokonczone_u(tekst: &str, otwarcie: usize) -> Option<usize> {
    let bajty = tekst.as_bytes();
    let mut i = otwarcie + 1;
    while i < bajty.len() {
        if bajty[i] == b'\\' {
            if i + 1 >= bajty.len() {
                return None;
            }
            if bajty[i + 1] == b'u' {
                let start = i + 2;
                let poprawne =
                    start + 4 <= bajty.len() && bajty[start..start + 4].iter().all(|b| b.is_ascii_hexdigit());
                if !poprawne {
                    return Some(i + 1);
                }
                i = start + 4;
            } else {
                i += 2;
            }
        } else {
            i += 1;
        }
    }
    None
}

fn poczatek_wykladnika(tekst: &str) -> Option<usize> {
    let bajty = tekst.as_bytes();
    let len = bajty.len();
    if len == 0 {
        return None;
    }
    if matches!(bajty[len - 1], b'e' | b'E') {
        return Some(len - 1);
    }
    if matches!(bajty[len - 1], b'+' | b'-') && len >= 2 && matches!(bajty[len - 2], b'e' | b'E') {
        return Some(len - 2);
    }
    None
}

fn wykladnik_przed(tekst: &str, koniec: usize) -> Option<usize> {
    let bajty = tekst.as_bytes();
    let mut i = koniec.min(bajty.len());
    while i > 0 {
        i -= 1;
        match bajty[i] {
            b'e' | b'E' => return Some(i),
            b'0'..=b'9' | b'.' | b'+' | b'-' => {}
            _ => return None,
        }
    }
    None
}

/// Kontekst prefiksu przed błędem: `Some(true)` = w obiekcie, `Some(false)` = w tablicy, `None` = poza nimi.
/// Ustalamy go `serde_json` na poprawnym prefiksie, bez własnego parsera.
fn kontener_prefiksu(tekst: &str, koniec: usize) -> Option<bool> {
    let prefix = &tekst[..granica_znaku(tekst, koniec)];
    match jarvo_fundament::json::loads(prefix) {
        Ok(_) => None,
        Err(e) => {
            let opis = e.to_string();
            if opis.starts_with("EOF while parsing an object") {
                Some(true)
            } else if opis.starts_with("EOF while parsing a list") {
                Some(false)
            } else {
                None
            }
        }
    }
}

fn komunikat_po_liczbie(tekst: &str, poczatek: usize) -> &'static str {
    if kontener_prefiksu(tekst, poczatek).is_some() {
        "Expecting ',' delimiter"
    } else {
        "Extra data"
    }
}

fn komunikat_po_przecinku(tekst: &str, przecinek: usize) -> &'static str {
    match kontener_prefiksu(tekst, przecinek) {
        Some(true) => "Expecting property name enclosed in double quotes",
        Some(false) | None => "Expecting value",
    }
}

fn eof_wartosci(tekst: &str) -> (&'static str, usize) {
    let bajty = tekst.as_bytes();
    let Some(l) = ostatni_niews(tekst, tekst.len()) else {
        return ("Expecting value", tekst.len());
    };
    let mut start = tekst.len();
    while start > 0 && matches!(bajty.get(start - 1), Some(b) if b.is_ascii_alphabetic()) {
        start -= 1;
    }
    let token = &tekst[granica_znaku(tekst, start)..];
    if !token.is_empty() && ["null", "true", "false"].iter().any(|pelny| pelny.starts_with(token)) {
        return ("Expecting value", start);
    }
    if let Some(e) = poczatek_wykladnika(tekst) {
        return (komunikat_po_liczbie(tekst, e), e);
    }
    if bajty.last() == Some(&b'-') {
        return ("Expecting value", tekst.len() - 1);
    }
    if bajty.last() == Some(&b'.') {
        let dot = tekst.len() - 1;
        return (komunikat_po_liczbie(tekst, dot), dot);
    }
    if bajty.get(l) == Some(&b',') {
        return (komunikat_po_przecinku(tekst, l), tekst.len());
    }
    ("Expecting value", tekst.len())
}

fn eof_obiektu(tekst: &str) -> (&'static str, usize) {
    let bajty = tekst.as_bytes();
    let komunikat = match ostatni_niews(tekst, tekst.len()) {
        None => "Expecting property name enclosed in double quotes",
        Some(l) if bajty.get(l) == Some(&b'{') => "Expecting property name enclosed in double quotes",
        Some(l) if bajty.get(l) == Some(&b'"') => match cudzyslow_otwierajacy(tekst, l) {
            Some(o) if ostatni_niews(tekst, o).and_then(|p| bajty.get(p)) == Some(&b':') => "Expecting ',' delimiter",
            _ => "Expecting ':' delimiter",
        },
        Some(_) => "Expecting ',' delimiter",
    };
    (komunikat, tekst.len())
}

fn eof_listy(tekst: &str) -> (&'static str, usize) {
    let bajty = tekst.as_bytes();
    let komunikat = match ostatni_niews(tekst, tekst.len()) {
        None => "Expecting value",
        Some(l) if bajty.get(l) == Some(&b'[') => "Expecting value",
        Some(_) => "Expecting ',' delimiter",
    };
    (komunikat, tekst.len())
}

fn eof_tekstu(tekst: &str) -> (&'static str, usize) {
    let otwarcie = cudzyslow_otwierajacy(tekst, tekst.len()).unwrap_or(0);
    match niedokonczone_u(tekst, otwarcie) {
        Some(u) => ("Invalid \\uXXXX escape", u),
        None => ("Unterminated string starting at", otwarcie),
    }
}

fn blad_json(tekst: &str, blad: &serde_json::Error) -> Blad {
    let pelny = blad.to_string();
    let lokalizacja = format!(" at line {} column {}", blad.line(), blad.column());
    let kod = pelny.strip_suffix(&lokalizacja).unwrap_or(&pelny);
    let wiersz_start = poczatek_wiersza(tekst, blad.line());
    let serde_i = wiersz_start.saturating_add(blad.column());
    let bajt = if kod.starts_with("EOF while parsing") {
        tekst.len()
    } else {
        serde_i.saturating_sub(1)
    };
    let bajty = tekst.as_bytes();
    let (komunikat, pozycja_bajt) = match kod {
        "expected value" => ("Expecting value", bajt),
        "expected ident" => {
            let mut start = bajt.min(tekst.len());
            while start > 0 && matches!(bajty.get(start - 1), Some(b) if b.is_ascii_alphabetic()) {
                start -= 1;
            }
            ("Expecting value", start)
        }
        "expected `:`" => ("Expecting ':' delimiter", bajt),
        "expected `,` or `]`" | "expected `,` or `}`" => ("Expecting ',' delimiter", bajt),
        "key must be a string" => ("Expecting property name enclosed in double quotes", bajt),
        "trailing characters" => ("Extra data", bajt),
        "trailing comma" => {
            let mut i = bajt.min(bajty.len());
            while i > 0 && matches!(bajty[i - 1], b' ' | b'\t' | b'\n' | b'\r') {
                i -= 1;
            }
            let przecinek = if i > 0 && bajty[i - 1] == b',' { i - 1 } else { bajt };
            let komunikat = if bajty.get(bajt) == Some(&b'}') {
                "Illegal trailing comma before end of object"
            } else {
                "Illegal trailing comma before end of array"
            };
            (komunikat, przecinek)
        }
        "invalid escape" => {
            let b = bajt.min(bajty.len());
            if b >= 5 && bajty[b - 5] == b'\\' && bajty[b - 4] == b'u' {
                ("Invalid \\uXXXX escape", b - 4)
            } else if b >= 1 && bajty[b - 1] == b'\\' {
                ("Invalid \\escape", b - 1)
            } else {
                ("Invalid \\escape", b)
            }
        }
        "invalid number" => {
            let b = bajt.min(bajty.len());
            if b >= 1 && bajty[b - 1] == b'-' {
                ("Expecting value", b - 1)
            } else if b >= 1 && bajty[b - 1] == b'.' {
                (komunikat_po_liczbie(tekst, b - 1), b - 1)
            } else if let Some(e) = wykladnik_przed(tekst, b) {
                (komunikat_po_liczbie(tekst, e), e)
            } else if b >= 1
                && bajty[b - 1].is_ascii_digit()
                && matches!(bajty.get(b), Some(znak) if znak.is_ascii_digit())
            {
                (komunikat_po_liczbie(tekst, b), b)
            } else {
                ("Expecting value", b)
            }
        }
        "control character (\\u0000-\\u001F) found while parsing a string" => ("Invalid control character at", bajt),
        "EOF while parsing a string" => eof_tekstu(tekst),
        "EOF while parsing an object" => eof_obiektu(tekst),
        "EOF while parsing a list" => eof_listy(tekst),
        "EOF while parsing a value" => eof_wartosci(tekst),
        "number out of range" => ("Expecting value", bajt),
        "lone leading surrogate in hex escape" | "unexpected end of hex escape" => {
            let b = bajt.min(bajty.len());
            if kod == "unexpected end of hex escape" && b >= 1 && bajty[b - 1] == b'\\' {
                ("Invalid \\escape", b - 1)
            } else {
                let mut u = None;
                let mut i = b;
                while i > 0 {
                    i -= 1;
                    if bajty[i] == b'u' && i >= 1 && bajty[i - 1] == b'\\' {
                        u = Some(i);
                        break;
                    }
                }
                ("Invalid \\uXXXX escape", u.unwrap_or(b))
            }
        }
        _ => (kod, bajt),
    };
    Blad::Json {
        komunikat: komunikat.to_owned(),
        pozycja: indeks_znaku(tekst, pozycja_bajt),
        dokument: tekst.to_owned(),
    }
}

fn czytaj_tekst_zamien(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn rel_sciezka(v: Option<&Value>) -> Result<Option<PathBuf>, Blad> {
    match v {
        Some(Value::String(s)) if !s.is_empty() => Ok(Some(PathBuf::from(s))),
        Some(x) if prawdziwa(x) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "unsupported operand type(s) for /: 'PosixPath' and '{}'",
                typ_pythona(x)
            ),
        )),
        _ => Ok(None),
    }
}

fn tekst_zrodla(rejestr: &Path, s: &Map<String, Value>) -> Result<Option<String>, Blad> {
    let rodzic = rodzic_pathlib(rejestr);
    let mut czesci: Vec<String> = Vec::new();
    for klucz in ["tekst", "archiwum_tekst"] {
        if let Some(rel) = rel_sciezka(s.get(klucz))? {
            let p = zlacz(&rodzic, &rel);
            if p.is_file() {
                czesci.push(czytaj_tekst_zamien(&p)?);
            }
        }
    }
    if let Some(quotes) = s.get("quotes")
        && prawdziwa(quotes)
    {
        match quotes {
            Value::Array(lista) => {
                for (i, q) in lista.iter().enumerate() {
                    match q {
                        Value::Object(mapa) => match mapa.get("text") {
                            None => czesci.push(String::new()),
                            Some(Value::String(tekst)) => czesci.push(tekst.clone()),
                            Some(inne) => {
                                return Err(Blad::komunikat(
                                    Rodzaj::ZlyTyp,
                                    format!("sequence item {i}: expected str instance, {} found", typ_pythona(inne)),
                                ));
                            }
                        },
                        inne => {
                            return Err(Blad::komunikat(
                                Rodzaj::BrakAtrybutu,
                                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                            ));
                        }
                    }
                }
            }
            Value::String(_) | Value::Object(_) => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    "'str' object has no attribute 'get'",
                ));
            }
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        }
    }
    if czesci.is_empty() {
        Ok(None)
    } else {
        Ok(Some(czesci.join("\n")))
    }
}

fn rowne_id(a: &Value, b: &Value) -> bool {
    match (a, b) {
        (Value::String(x), Value::String(y)) => x == y,
        (Value::Bool(x), Value::Bool(y)) => x == y,
        (Value::Null, Value::Null) => true,
        (Value::Number(x), Value::Number(y)) => match (x.as_i64(), y.as_i64()) {
            (Some(i), Some(j)) => i == j,
            _ => match (x.as_u64(), y.as_u64()) {
                (Some(i), Some(j)) => i == j,
                _ => x.as_f64() == y.as_f64(),
            },
        },
        _ => false,
    }
}

fn zbuduj_zrodla(rejestr: &Path) -> Result<Vec<Zrodlo>, Blad> {
    let tekst = przenosne::czytaj_tekst(rejestr, Kodowanie::Utf8, 10)?;
    let dane = parsuj_json(&tekst)?;
    let Value::Object(mapa) = &dane else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(&dane)),
        ));
    };
    let sources = mapa.get("sources").filter(|v| prawdziwa(v));
    let elementy: Vec<&Value> = match sources {
        Some(Value::Array(lista)) => lista.iter().collect(),
        None | Some(Value::String(_)) | Some(Value::Object(_)) => Vec::new(),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut zrodla: Vec<Zrodlo> = Vec::new();
    for s in elementy {
        if let Value::Object(mapa_s) = s
            && let Some(id) = mapa_s.get("id")
        {
            if let Some(pozycja) = zrodla.iter().position(|z| rowne_id(&z.id, id)) {
                zrodla[pozycja].mapa = mapa_s.clone();
            } else {
                zrodla.push(Zrodlo {
                    id: id.clone(),
                    mapa: mapa_s.clone(),
                });
            }
        }
    }
    Ok(zrodla)
}

fn jest_liczba_calkowita(v: &Value) -> bool {
    matches!(v, Value::Number(n) if n.is_i64() || n.is_u64())
}

fn sprawdz_numery(
    gdzie: &str,
    numery: Option<&Value>,
    zrodla: Option<&[Zrodlo]>,
    bledy: &mut Vec<String>,
) -> Vec<usize> {
    let Some(Value::Array(lista)) = numery else {
        bledy.push(format!("{gdzie}: „zrodla” to lista numerów z rejestru, np. [3, 7]"));
        return Vec::new();
    };
    if lista.is_empty() || !lista.iter().all(jest_liczba_calkowita) {
        bledy.push(format!("{gdzie}: „zrodla” to lista numerów z rejestru, np. [3, 7]"));
        return Vec::new();
    }
    let Some(zrodla) = zrodla else {
        return Vec::new();
    };
    let brak: Vec<&Value> = lista
        .iter()
        .filter(|n| !zrodla.iter().any(|z| rowne_id(&z.id, n)))
        .collect();
    if !brak.is_empty() {
        let opis = brak
            .iter()
            .map(|n| format!("[{}]", tekst_pythona(n)))
            .collect::<Vec<_>>()
            .join(", ");
        bledy.push(format!("{gdzie}: źródeł {opis} nie ma w rejestrze"));
    }
    lista
        .iter()
        .filter_map(|n| zrodla.iter().position(|z| rowne_id(&z.id, n)))
        .collect()
}

fn indeks_tieru(v: &Value) -> Option<usize> {
    match v {
        Value::String(s) => TIERY.iter().position(|t| t == s),
        _ => None,
    }
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x.is_sign_negative() { "-inf" } else { "inf" }.to_owned();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    let znak = if x < 0.0 { "-" } else { "" };
    let wartosc = x.abs();
    let naukowy = format!("{wartosc:.5e}");
    let (mantysa, wykladnik) = naukowy.split_once('e').unwrap_or((naukowy.as_str(), "0"));
    let exp: i32 = wykladnik.parse().unwrap_or(0);
    if !(-4..6).contains(&exp) {
        let mantysa = mantysa.trim_end_matches('0').trim_end_matches('.');
        format!("{znak}{mantysa}e{exp:+03}")
    } else {
        let miejsca = (5 - exp).max(0) as usize;
        let tekst = format!("{wartosc:.miejsca$}");
        let tekst = tekst.trim_end_matches('0').trim_end_matches('.');
        format!("{znak}{tekst}")
    }
}

fn liczba_z_json(v: Option<&Value>) -> Option<f64> {
    match v {
        Some(Value::Number(n)) => n.as_f64(),
        Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
        _ => None,
    }
}

/// Sposób podania długości filmu w `sprawdz`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Dlugosc {
    /// Brak albo wartość fałszywa: bierzemy `dlugosc_s` z briefu.
    Brak,
    /// Liczba (także NaN i nieskończoność jak w Pythonie).
    Liczba(f64),
    /// Prawdziwa wartość inna niż liczba: bez sprawdzania zakresu.
    Inna,
}

fn sprawdz_fakty(fakty: &Value, rejestr_norm: Option<&Path>, dlugosc: Dlugosc) -> Result<Value, Blad> {
    let mut bledy: Vec<String> = Vec::new();
    let mut ostrz: Vec<String> = Vec::new();
    let Value::Object(mapa) = fakty else {
        let mut wynik = Map::new();
        wynik.insert("ok".to_owned(), Value::Bool(false));
        wynik.insert(
            "bledy".to_owned(),
            Value::Array(vec![napis("fakty.json to nie obiekt JSON")]),
        );
        wynik.insert("ostrzezenia".to_owned(), Value::Array(Vec::new()));
        return Ok(Value::Object(wynik));
    };
    for pole in ["temat", "przeslanie", "sytuacja"] {
        let tekst = tekst_lub_pusty(mapa.get(pole));
        if system::py_strip(&tekst).is_empty() {
            bledy.push(format!("brak pola „{pole}”"));
        }
    }
    let mut sciezki_znacznikow = Vec::new();
    zbierz_znaczniki(fakty, "", &mut sciezki_znacznikow);
    for p in sciezki_znacznikow {
        bledy.push(format!(
            "{p}: niewypełnione pole z szablonu (<…>): wpisz treść albo usuń wpis"
        ));
    }
    for pole in [
        "liczby",
        "analogie",
        "slowniczek",
        "niepewne",
        "przypadki",
        "mechanizm",
        "granice",
        "spory",
        "przykladowe",
    ] {
        if let Some(v) = mapa.get(pole)
            && !matches!(v, Value::Array(_))
        {
            bledy.push(format!("„{pole}” ma być listą"));
        }
    }
    if let Some(v) = mapa.get("niepewne")
        && prawdziwa(v)
    {
        match v {
            Value::Array(lista) => {
                if lista.iter().any(|x| !matches!(x, Value::String(_))) {
                    bledy.push("„niepewne” to lista zdań (tekst)".to_owned());
                }
            }
            Value::String(_) | Value::Object(_) => {}
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        }
    }

    let zrodla = if let Some(rejestr) = rejestr_norm {
        Some(zbuduj_zrodla(rejestr)?)
    } else {
        ostrz.push("bez rejestru źródeł (out/zrodla.json): numery źródeł i wartości niesprawdzone".to_owned());
        None
    };

    let lista_liczb: Vec<&Map<String, Value>> = iterowalne(mapa.get("liczby"))?
        .into_iter()
        .filter_map(|x| match x {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .collect();
    let ids: Vec<String> = lista_liczb.iter().map(|x| tekst_lub_pusty(x.get("id"))).collect();
    for (i, x) in lista_liczb.iter().enumerate() {
        let id = &ids[i];
        let gdzie = if id.is_empty() {
            format!("liczba #{}", i + 1)
        } else {
            format!("liczba {id}")
        };
        if id.is_empty() {
            bledy.push(format!("{gdzie}: brak „id” (L1, L2…)"));
        } else if ids.iter().filter(|inny| *inny == id).count() > 1 {
            bledy.push(format!("{gdzie}: „id” się powtarza"));
        }
        let wartosc = tekst_lub_pusty(x.get("wartosc"));
        if liczby(&wartosc).is_empty() {
            bledy.push(format!(
                "{gdzie}: „wartosc” cyframi (np. „3,5 mln”, „40%”), żeby lektor i ekran dało się sprawdzić"
            ));
        }
        let twierdzenie = tekst_lub_pusty(x.get("twierdzenie"));
        if system::py_strip(&twierdzenie).is_empty() {
            bledy.push(format!("{gdzie}: brak „twierdzenie” (pełne zdanie z faktem)"));
        }
        let zr = sprawdz_numery(&gdzie, x.get("zrodla"), zrodla.as_deref(), &mut bledy);
        let tier_x = x.get("tier");
        if let Some(t) = tier_x
            && prawdziwa(t)
            && indeks_tieru(t).is_none()
        {
            bledy.push(format!("{gdzie}: tier A–D"));
        }
        if !zr.is_empty() {
            let zrodla_slice = zrodla.as_deref().unwrap_or(&[]);
            let mut najlepszy: Option<usize> = None;
            for &k in &zr {
                let s = &zrodla_slice[k].mapa;
                if let Some(t) = s.get("tier")
                    && let Some(idx) = indeks_tieru(t)
                    && najlepszy.is_none_or(|n| idx < n)
                {
                    najlepszy = Some(idx);
                }
            }
            match najlepszy {
                None | Some(3) => bledy.push(format!(
                    "{gdzie}: tylko źródła D albo bez oceny: przenieś do „niepewne” albo znajdź źródło A–C"
                )),
                Some(naj) => {
                    if let Some(tx) = tier_x
                        && let Some(idx_tx) = indeks_tieru(tx)
                        && idx_tx < naj
                    {
                        bledy.push(format!(
                            "{gdzie}: tier {}, a najlepsze źródło w rejestrze ma {}",
                            TIERY[idx_tx], TIERY[naj]
                        ));
                    }
                }
            }
            let mut teksty: Vec<(Value, Option<String>)> = Vec::new();
            for &k in &zr {
                let s = &zrodla_slice[k].mapa;
                let id_s = s.get("id").cloned().unwrap_or(Value::Null);
                let tekst = tekst_zrodla(rejestr_norm.unwrap_or(Path::new("")), s)?;
                teksty.push((id_s, tekst));
            }
            let nieczytane: Vec<&Value> = teksty.iter().filter(|(_, t)| t.is_none()).map(|(n, _)| n).collect();
            if nieczytane.len() == teksty.len() {
                let opis = nieczytane
                    .iter()
                    .map(|n| format!("[{}]", tekst_pythona(n)))
                    .collect::<Vec<_>>()
                    .join(", ");
                bledy.push(format!(
                    "{gdzie}: źródła {opis} nieprzeczytane (sam wynik wyszukiwania): extract.py albo sources.py add --tekst"
                ));
            } else if !wartosc.is_empty()
                && !liczby(&wartosc).is_empty()
                && !teksty
                    .iter()
                    .any(|(_, t)| matches!(t, Some(t) if !t.is_empty() && wartosc_w_tekscie(&wartosc, t)))
            {
                let opis = teksty
                    .iter()
                    .map(|(n, _)| format!("[{}]", tekst_pythona(n)))
                    .collect::<Vec<_>>()
                    .join(", ");
                bledy.push(format!(
                    "{gdzie}: wartości „{wartosc}” nie ma w tekście źródeł {opis}: popraw liczbę albo źródło"
                ));
            }
        }
        let skala = tekst_lub_pusty(x.get("skala"));
        if system::py_strip(&skala).is_empty() {
            ostrz.push(format!(
                "{gdzie}: bez „skala” (przeliczenie, które czuć: „jeden co 9 sekund”)"
            ));
        }
        let data = tekst_lub_pusty(x.get("data"));
        if system::py_strip(&data).is_empty() {
            ostrz.push(format!("{gdzie}: bez „data” (stan na; liczby zmieniają się w czasie)"));
        }
    }

    let przypadki = iterowalne(mapa.get("przypadki"))?;
    for (i, p) in przypadki.iter().enumerate() {
        if let Value::Object(mapa_p) = p
            && mapa_p.contains_key("zrodla")
        {
            let _ = sprawdz_numery(
                &format!("przypadek #{}", i + 1),
                mapa_p.get("zrodla"),
                zrodla.as_deref(),
                &mut bledy,
            );
        }
    }

    let analogie: Vec<&Map<String, Value>> = iterowalne(mapa.get("analogie"))?
        .into_iter()
        .filter_map(|a| match a {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .collect();
    for (i, a) in analogie.iter().enumerate() {
        let numer = i + 1;
        let analogia = tekst_lub_pusty(a.get("analogia"));
        if system::py_strip(&analogia).is_empty() {
            bledy.push(format!("analogia #{numer}: brak „analogia”"));
        }
        let psuje = tekst_lub_pusty(a.get("psuje_sie"));
        if system::py_strip(&psuje).is_empty() {
            bledy.push(format!(
                "analogia #{numer}: brak „psuje_sie” (gdzie analogia kłamie; tam lektor jej nie ciągnie)"
            ));
        }
    }
    if analogie.len() < 3 {
        ostrz.push(format!(
            "analogie: {}, cel {ANALOGII_CEL} do wyboru (każda z „pasuje” i „psuje_sie”)",
            analogie.len()
        ));
    }

    let slownik: Vec<&Map<String, Value>> = iterowalne(mapa.get("slowniczek"))?
        .into_iter()
        .filter_map(|t| match t {
            Value::Object(m) => Some(m),
            _ => None,
        })
        .collect();
    for (i, t) in slownik.iter().enumerate() {
        let numer = i + 1;
        let termin = tekst_lub_pusty(t.get("termin"));
        let prosto = tekst_lub_pusty(t.get("prosto"));
        if system::py_strip(&termin).is_empty() || system::py_strip(&prosto).is_empty() {
            bledy.push(format!("słowniczek #{numer}: „termin” i „prosto” są obowiązkowe"));
        }
    }
    if slownik.len() > SLOWNICZEK_MAX {
        ostrz.push(format!(
            "słowniczek: {} terminów (> {SLOWNICZEK_MAX}); zostaw te, które padną w filmie",
            slownik.len()
        ));
    }

    let liczba_dl = match dlugosc {
        Dlugosc::Liczba(x) if x != 0.0 => Some(x),
        Dlugosc::Liczba(_) | Dlugosc::Brak => liczba_z_json(mapa.get("dlugosc_s")),
        Dlugosc::Inna => None,
    };
    let mut zakres: Option<(i64, i64)> = None;
    if let Some(d) = liczba_dl
        && d > 0.0
    {
        let z = zakres_liczb(d);
        zakres = Some(z);
        if lista_liczb.len() < z.0 as usize {
            ostrz.push(format!(
                "liczby: {}, na film {} s potrzeba {}–{} do wyboru",
                lista_liczb.len(),
                format_g(d),
                z.0,
                z.1
            ));
        }
    }

    let niepewne_dlugosc = match mapa.get("niepewne") {
        Some(Value::Array(lista)) => lista.len(),
        Some(Value::String(s)) => s.chars().count(),
        Some(Value::Object(o)) => o.len(),
        Some(inne) if prawdziwa(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("object of type '{}' has no len()", typ_pythona(inne)),
            ));
        }
        _ => 0usize,
    };
    let wymowa = slownik
        .iter()
        .filter(|t| {
            let w = tekst_lub_pusty(t.get("wymowa"));
            !system::py_strip(&w).is_empty()
        })
        .count();

    let mut wynik = Map::new();
    wynik.insert("ok".to_owned(), Value::Bool(bledy.is_empty()));
    wynik.insert(
        "bledy".to_owned(),
        Value::Array(bledy.into_iter().map(Value::String).collect()),
    );
    wynik.insert(
        "ostrzezenia".to_owned(),
        Value::Array(ostrz.into_iter().map(Value::String).collect()),
    );
    wynik.insert("liczby".to_owned(), Value::Number((lista_liczb.len() as i64).into()));
    wynik.insert(
        "zakres_liczb".to_owned(),
        match zakres {
            Some((a, b)) => Value::String(format!("{a}–{b}")),
            None => Value::Null,
        },
    );
    wynik.insert("analogie".to_owned(), Value::Number((analogie.len() as i64).into()));
    wynik.insert("slowniczek".to_owned(), Value::Number((slownik.len() as i64).into()));
    wynik.insert("wymowa".to_owned(), Value::Number((wymowa as i64).into()));
    wynik.insert("niepewne".to_owned(), Value::Number((niepewne_dlugosc as i64).into()));
    wynik.insert(
        "rejestr".to_owned(),
        match rejestr_norm {
            Some(r) => Value::String(as_posix(r)),
            None => Value::Null,
        },
    );
    Ok(Value::Object(wynik))
}

/// Sprawdza brief: pola obowiązkowe, znaczniki szablonu, liczby wobec rejestru źródeł, analogie i słowniczek.
pub fn sprawdz(fakty: &Value, rejestr: Option<&Path>, dlugosc: Dlugosc) -> Result<Value, Blad> {
    let rejestr_norm = rejestr.map(|r| system::pathlib(r.as_os_str()));
    sprawdz_fakty(fakty, rejestr_norm.as_deref(), dlugosc)
}

fn as_posix(p: &Path) -> String {
    let tekst = tekst_sciezki(p);
    if cfg!(windows) { tekst.replace('\\', "/") } else { tekst }
}

/// `_rejestr`: jawny plik, potem `$JARVO_REJESTR_ZRODEL`, potem `zrodla.json` obok briefu.
pub fn rejestr(jawna: Option<&str>, env: Option<&str>, fakty: &Path) -> Option<PathBuf> {
    for p in [jawna, env] {
        if let Some(s) = p
            && !s.is_empty()
        {
            let sciezka = system::pathlib(std::ffi::OsStr::new(s));
            if sciezka.is_file() {
                return Some(sciezka);
            }
        }
    }
    let p = zlacz(&rodzic_pathlib(fakty), "zrodla.json");
    if p.is_file() { Some(p) } else { None }
}

fn zapisz_tekst_python(cel: &Path, tekst: &str) -> Result<(), Blad> {
    let tekst = if cfg!(windows) {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(cel, tekst.as_bytes()).map_err(|e| Blad::systemu(e, cel))
}

fn wczytaj_json_plik(plik: &Path) -> Result<Value, Blad> {
    let tekst = przenosne::czytaj_tekst(plik, Kodowanie::Utf8, 10)?;
    parsuj_json(&tekst)
}

fn pole<'a>(wynik: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match wynik {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz)),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn lista_napisow(v: &Value) -> Result<Vec<String>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.iter().map(tekst_pythona).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// Wynik `main` do wypisania przez wiązanie.
#[derive(Debug, PartialEq)]
pub enum WynikMain {
    /// Zwykły kod wyjścia i tekst na stdout.
    Kod { kod: i32, wyjscie: String },
    /// `SystemExit(komunikat)` (np. istniejący plik, błąd odczytu briefu).
    SystemExitKomunikat(String),
    /// argparse: wypisz strumienie i podnieś `SystemExit(kod)`.
    SystemExitKod { kod: i32, wyjscie: String, bledy: String },
}

enum Parsowanie {
    Argumenty(Argumenty),
    Pomoc(String),
    Blad(String),
}

enum Argumenty {
    Szablon {
        o: String,
        temat: String,
        dlugosc: i64,
        nadpisz: bool,
    },
    Sprawdz {
        plik: String,
        rejestr: Option<String>,
        dlugosc: Option<f64>,
        json: bool,
    },
}

fn uzycie_glowne(prog: &str) -> String {
    format!("usage: {prog} [-h] {{szablon,sprawdz}} ...\n")
}

fn pomoc_glowna(prog: &str) -> String {
    format!(
        "usage: {prog} [-h] {{szablon,sprawdz}} ...\n\n{OPIS_CLI}\n\npositional arguments:\n  {{szablon,sprawdz}}\n    szablon          pusty brief z opisem pól\n    sprawdz          kontrola briefu przed oddaniem (kod 1 = błędy)\n\noptions:\n  -h, --help         show this help message and exit\n"
    )
}

fn uzycie_szablon(prog: &str) -> String {
    let pad = " ".repeat(7 + prog.chars().count() + 1 + "szablon".len() + 1);
    format!("usage: {prog} szablon [-h] [-o O] [--temat TEMAT] [--dlugosc DLUGOSC]\n{pad}[--nadpisz]\n")
}

fn pomoc_szablon(prog: &str) -> String {
    format!(
        "{}\noptions:\n  -h, --help         show this help message and exit\n  -o O\n  --temat TEMAT\n  --dlugosc DLUGOSC  długość filmu w s\n  --nadpisz\n",
        uzycie_szablon(prog)
    )
}

fn uzycie_sprawdz(prog: &str) -> String {
    let pad = " ".repeat(7 + prog.chars().count() + 1 + "sprawdz".len() + 1);
    format!("usage: {prog} sprawdz [-h] [--rejestr REJESTR] [--dlugosc DLUGOSC] [--json]\n{pad}[plik]\n")
}

fn pomoc_sprawdz(prog: &str) -> String {
    format!(
        "{}\npositional arguments:\n  plik\n\noptions:\n  -h, --help         show this help message and exit\n  --rejestr REJESTR  rejestr źródeł (domyślnie $JARVO_REJESTR_ZRODEL albo\n                     zrodla.json obok briefu)\n  --dlugosc DLUGOSC  długość filmu w s (domyślnie dlugosc_s z briefu)\n  --json             wynik jako JSON\n",
        uzycie_sprawdz(prog)
    )
}

fn blad_argumentow(prog: &str, podpolecenie: Option<&str>, uzycie: &str, komunikat: &str) -> String {
    let przedrostek = match podpolecenie {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    format!("{uzycie}{przedrostek}: error: {komunikat}\n")
}

fn rozwiaz_opcje<'a>(nazwa: &str, znane: &[&'a str]) -> Option<&'a str> {
    if let Some(dokladna) = znane.iter().find(|k| **k == nazwa) {
        return Some(dokladna);
    }
    if nazwa.starts_with("--") && nazwa.len() > 2 {
        let pasujace: Vec<&&str> = znane.iter().filter(|k| k.starts_with(nazwa)).collect();
        if pasujace.len() == 1 {
            return Some(pasujace[0]);
        }
    }
    None
}

fn wartosc_opcji(
    args: &[String],
    i: &mut usize,
    nazwa: &str,
    inline: Option<&str>,
    prog: &str,
    podpolecenie: &str,
    uzycie: &str,
) -> Result<String, String> {
    if let Some(v) = inline {
        return Ok(v.to_owned());
    }
    if *i + 1 < args.len() {
        *i += 1;
        return Ok(args[*i].clone());
    }
    Err(blad_argumentow(
        prog,
        Some(podpolecenie),
        uzycie,
        &format!("argument {nazwa}: expected one argument"),
    ))
}

fn parsuj_argumenty(prog: &str, argv: &[String]) -> Parsowanie {
    let mut i = 0usize;
    let mut cmd: Option<(&str, usize)> = None;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" || arg == "--help" || rozwiaz_opcje(arg, &["--help"]) == Some("--help") {
            return Parsowanie::Pomoc(pomoc_glowna(prog));
        }
        if arg == "--" {
            i += 1;
            if i < argv.len() {
                let nastepny = argv[i].as_str();
                if nastepny == "szablon" || nastepny == "sprawdz" {
                    cmd = Some((nastepny, i + 1));
                } else {
                    return Parsowanie::Blad(blad_argumentow(
                        prog,
                        None,
                        &uzycie_glowne(prog),
                        &format!(
                            "argument cmd: invalid choice: '{}' (choose from 'szablon', 'sprawdz')",
                            nastepny
                        ),
                    ));
                }
            }
            break;
        }
        if !arg.starts_with('-') {
            if arg == "szablon" || arg == "sprawdz" {
                cmd = Some((arg.as_str(), i + 1));
            } else {
                return Parsowanie::Blad(blad_argumentow(
                    prog,
                    None,
                    &uzycie_glowne(prog),
                    &format!(
                        "argument cmd: invalid choice: '{}' (choose from 'szablon', 'sprawdz')",
                        arg
                    ),
                ));
            }
            break;
        }
        i += 1;
    }
    let Some((podpolecenie, start)) = cmd else {
        return Parsowanie::Blad(blad_argumentow(
            prog,
            None,
            &uzycie_glowne(prog),
            "the following arguments are required: cmd",
        ));
    };
    let reszta = &argv[start..];
    match podpolecenie {
        "szablon" => parsuj_szablon(prog, reszta),
        "sprawdz" => parsuj_sprawdz(prog, reszta),
        _ => unreachable!(),
    }
}

fn parsuj_szablon(prog: &str, args: &[String]) -> Parsowanie {
    let uzycie = uzycie_szablon(prog);
    let mut o = "out/fakty.json".to_owned();
    let mut temat = String::new();
    let mut dlugosc: i64 = 90;
    let mut nadpisz = false;
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0usize;
    let znane = ["--help", "--temat", "--dlugosc", "--nadpisz"];
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            extras.extend(args[i + 1..].iter().cloned());
            break;
        }
        if arg == "-h" || arg == "--help" || (arg.starts_with("--") && rozwiaz_opcje(arg, &znane) == Some("--help")) {
            return Parsowanie::Pomoc(pomoc_szablon(prog));
        }
        if arg == "-o" || (arg.starts_with("-o") && arg.len() > 2) {
            let inline = if arg.len() > 2 { Some(&arg[2..]) } else { None };
            match wartosc_opcji(args, &mut i, "-o", inline, prog, "szablon", &uzycie) {
                Ok(v) => o = v,
                Err(e) => return Parsowanie::Blad(e),
            }
            i += 1;
            continue;
        }
        if arg.starts_with("--") {
            let (nazwa, inline) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg, None),
            };
            match rozwiaz_opcje(nazwa, &znane) {
                Some("--temat") => match wartosc_opcji(args, &mut i, "--temat", inline, prog, "szablon", &uzycie) {
                    Ok(v) => temat = v,
                    Err(e) => return Parsowanie::Blad(e),
                },
                Some("--dlugosc") => {
                    let tekst = match wartosc_opcji(args, &mut i, "--dlugosc", inline, prog, "szablon", &uzycie) {
                        Ok(v) => v,
                        Err(e) => return Parsowanie::Blad(e),
                    };
                    match parsuj::<i64>(&tekst) {
                        Some(v) => dlugosc = v,
                        None => {
                            return Parsowanie::Blad(blad_argumentow(
                                prog,
                                Some("szablon"),
                                &uzycie,
                                &format!("argument --dlugosc: invalid int value: {}", system::repr_napisu(&tekst)),
                            ));
                        }
                    }
                }
                Some("--nadpisz") => {
                    if let Some(v) = inline {
                        return Parsowanie::Blad(blad_argumentow(
                            prog,
                            Some("szablon"),
                            &uzycie,
                            &format!("argument --nadpisz: ignored explicit argument '{}'", v),
                        ));
                    }
                    nadpisz = true;
                }
                _ => extras.push(arg.to_owned()),
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            extras.push(arg.to_owned());
            i += 1;
            continue;
        }
        extras.push(arg.to_owned());
        i += 1;
    }
    if !extras.is_empty() {
        return Parsowanie::Blad(blad_argumentow(
            prog,
            None,
            &uzycie_glowne(prog),
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Parsowanie::Argumenty(Argumenty::Szablon {
        o,
        temat,
        dlugosc,
        nadpisz,
    })
}

fn parsuj_sprawdz(prog: &str, args: &[String]) -> Parsowanie {
    let uzycie = uzycie_sprawdz(prog);
    let mut plik = "out/fakty.json".to_owned();
    let mut rejestr: Option<String> = None;
    let mut dlugosc: Option<f64> = None;
    let mut json = false;
    let mut extras: Vec<String> = Vec::new();
    let mut plik_podany = false;
    let mut i = 0usize;
    let znane = ["--help", "--rejestr", "--dlugosc", "--json"];
    while i < args.len() {
        let arg = args[i].as_str();
        if arg == "--" {
            for element in &args[i + 1..] {
                if !plik_podany {
                    plik = element.clone();
                    plik_podany = true;
                } else {
                    extras.push(element.clone());
                }
            }
            break;
        }
        if arg == "-h" || arg == "--help" || (arg.starts_with("--") && rozwiaz_opcje(arg, &znane) == Some("--help")) {
            return Parsowanie::Pomoc(pomoc_sprawdz(prog));
        }
        if arg.starts_with("--") {
            let (nazwa, inline) = match arg.split_once('=') {
                Some((n, v)) => (n, Some(v)),
                None => (arg, None),
            };
            match rozwiaz_opcje(nazwa, &znane) {
                Some("--rejestr") => match wartosc_opcji(args, &mut i, "--rejestr", inline, prog, "sprawdz", &uzycie) {
                    Ok(v) => rejestr = Some(v),
                    Err(e) => return Parsowanie::Blad(e),
                },
                Some("--dlugosc") => {
                    let tekst = match wartosc_opcji(args, &mut i, "--dlugosc", inline, prog, "sprawdz", &uzycie) {
                        Ok(v) => v,
                        Err(e) => return Parsowanie::Blad(e),
                    };
                    match parsuj::<f64>(&tekst) {
                        Some(v) => dlugosc = Some(v),
                        None => {
                            return Parsowanie::Blad(blad_argumentow(
                                prog,
                                Some("sprawdz"),
                                &uzycie,
                                &format!(
                                    "argument --dlugosc: invalid float value: {}",
                                    system::repr_napisu(&tekst)
                                ),
                            ));
                        }
                    }
                }
                Some("--json") => {
                    if let Some(v) = inline {
                        return Parsowanie::Blad(blad_argumentow(
                            prog,
                            Some("sprawdz"),
                            &uzycie,
                            &format!("argument --json: ignored explicit argument '{}'", v),
                        ));
                    }
                    json = true;
                }
                _ => extras.push(arg.to_owned()),
            }
            i += 1;
            continue;
        }
        if arg.starts_with('-') && arg != "-" {
            extras.push(arg.to_owned());
            i += 1;
            continue;
        }
        if !plik_podany {
            plik = arg.to_owned();
            plik_podany = true;
        } else {
            extras.push(arg.to_owned());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return Parsowanie::Blad(blad_argumentow(
            prog,
            None,
            &uzycie_glowne(prog),
            &format!("unrecognized arguments: {}", extras.join(" ")),
        ));
    }
    Parsowanie::Argumenty(Argumenty::Sprawdz {
        plik,
        rejestr,
        dlugosc,
        json,
    })
}

/// Logika `main` modułu: argparse, szablon, sprawdz. Wynik opisuje wyjście i kod bez dotykania Pythona.
pub fn main(prog: &str, argv: &[String], rejestr_env: Option<&str>) -> Result<WynikMain, Blad> {
    let argumenty = match parsuj_argumenty(prog, argv) {
        Parsowanie::Argumenty(a) => a,
        Parsowanie::Pomoc(tekst) => {
            return Ok(WynikMain::SystemExitKod {
                kod: 0,
                wyjscie: tekst,
                bledy: String::new(),
            });
        }
        Parsowanie::Blad(tekst) => {
            return Ok(WynikMain::SystemExitKod {
                kod: 2,
                wyjscie: String::new(),
                bledy: tekst,
            });
        }
    };
    match argumenty {
        Argumenty::Szablon {
            o,
            temat,
            dlugosc,
            nadpisz,
        } => {
            let out = system::pathlib(Path::new(&o).as_os_str());
            let out_txt = tekst_sciezki(&out);
            if out.exists() && !nadpisz {
                return Ok(WynikMain::SystemExitKomunikat(format!(
                    "{out_txt} już jest (--nadpisz, żeby zacząć od nowa)"
                )));
            }
            let rodzic = rodzic_pathlib(&out);
            fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
            let wartosc = szablon(&temat, dlugosc);
            let tekst = format!("{}\n", dumps(&wartosc, false, false, Some(1)));
            zapisz_tekst_python(&out, &tekst)?;
            let linia = format!("✓ {out_txt}: wypełnij pola <…>, potem fakty.py sprawdz {out_txt}");
            Ok(WynikMain::Kod {
                kod: 0,
                wyjscie: format!("{linia}\n"),
            })
        }
        Argumenty::Sprawdz {
            plik,
            rejestr: jawna,
            dlugosc,
            json,
        } => {
            let plik = system::pathlib(Path::new(&plik).as_os_str());
            let plik_txt = tekst_sciezki(&plik);
            let fakty = match wczytaj_json_plik(&plik) {
                Ok(v) => v,
                Err(e @ Blad::System { .. }) | Err(e @ Blad::Json { .. }) => {
                    return Ok(WynikMain::SystemExitKomunikat(format!("✗ {plik_txt}: {e}")));
                }
                Err(e) => return Err(e),
            };
            let rejestr_sciezka = rejestr(jawna.as_deref(), rejestr_env, &plik);
            let dlugosc = dlugosc.map_or(Dlugosc::Brak, Dlugosc::Liczba);
            let wynik = sprawdz(&fakty, rejestr_sciezka.as_deref(), dlugosc)?;
            let ok = prawdziwa(pole(&wynik, "ok")?);
            if json {
                let tekst = format!("{}\n", dumps(&wynik, false, false, Some(1)));
                return Ok(WynikMain::Kod {
                    kod: if ok { 0 } else { 1 },
                    wyjscie: tekst,
                });
            }
            let liczby_txt = tekst_pythona(pole(&wynik, "liczby")?);
            let zakres_txt = pole(&wynik, "zakres_liczb")?;
            let analogie_txt = tekst_pythona(pole(&wynik, "analogie")?);
            let slownik_txt = tekst_pythona(pole(&wynik, "slowniczek")?);
            let wymowa_txt = tekst_pythona(pole(&wynik, "wymowa")?);
            let niepewne_txt = tekst_pythona(pole(&wynik, "niepewne")?);
            let mut wyjscie = format!("{} {plik_txt}: liczby {liczby_txt}", if ok { "✓" } else { "✗" });
            if prawdziwa(zakres_txt) {
                wyjscie.push_str(&format!(" (na tę długość {})", tekst_pythona(zakres_txt)));
            }
            wyjscie.push_str(&format!(
                ", analogie {analogie_txt}, słowniczek {slownik_txt} (wymowa {wymowa_txt}), niepewne {niepewne_txt}\n"
            ));
            for b in lista_napisow(pole(&wynik, "bledy")?)? {
                wyjscie.push_str(&format!("  ✗ {b}\n"));
            }
            for o in lista_napisow(pole(&wynik, "ostrzezenia")?)? {
                wyjscie.push_str(&format!("  ⚠ {o}\n"));
            }
            Ok(WynikMain::Kod {
                kod: if ok { 0 } else { 1 },
                wyjscie,
            })
        }
    }
}

#[cfg(test)]
mod testy {
    use std::fs;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    fn zawiera(lista: &Value, fragment: &str) -> bool {
        lista
            .as_array()
            .is_some_and(|a| a.iter().any(|x| x.as_str().is_some_and(|s| s.contains(fragment))))
    }

    #[test]
    fn liczby_z_mnoznikami_i_granicami() {
        assert!(liczby("").is_empty());
        assert_eq!(liczby("3,5 mln"), vec![("3,5 mln".to_owned(), vec![3.5, 3_500_000.0])]);
        assert_eq!(liczby("1,234"), vec![("1,234".to_owned(), vec![1.234, 1234.0])]);
        assert_eq!(liczby("1.234.567"), vec![("1.234.567".to_owned(), vec![1_234_567.0])]);
        assert_eq!(liczby("12.480"), vec![("12.480".to_owned(), vec![12_480.0])]);
        assert_eq!(liczby("1.2.3"), vec![("1.2".to_owned(), vec![1.2])]);
        assert_eq!(liczby("7 tys. osób"), vec![("7 tys".to_owned(), vec![7.0, 7000.0])]);
        assert_eq!(
            liczby("15 milionów"),
            vec![("15 milionów".to_owned(), vec![15.0, 15_000_000.0])]
        );
        assert_eq!(liczby("2 mld"), vec![("2 mld".to_owned(), vec![2.0, 2_000_000_000.0])]);
        assert_eq!(liczby("1k"), vec![("1k".to_owned(), vec![1.0, 1000.0])]);
        assert_eq!(
            liczby("3 500 i 3\u{a0}500"),
            vec![
                ("3 500".to_owned(), vec![3500.0]),
                ("3\u{a0}500".to_owned(), vec![3500.0])
            ]
        );
        assert!(liczby("x123").is_empty());
    }

    #[test]
    fn wartosc_w_tekscie_i_rowne() {
        assert!(wartosc_w_tekscie("3,5 mln", "sprzedały 3 500 000 bochenków"));
        assert!(wartosc_w_tekscie("3,5 mln", "3.5 million"));
        assert!(wartosc_w_tekscie("1,234", "1234"));
        assert!(wartosc_w_tekscie("7", "czekał 7 minut"));
        assert!(!wartosc_w_tekscie("12", "czekał 7 minut"));
        assert!(!wartosc_w_tekscie("", "123"));
        assert!(!wartosc_w_tekscie("3,5 mln", "3,5"));
        assert!(rowne(1.0, 1.0 + 1e-10));
        assert!(!rowne(1.0, 1.0 + 1e-8));
    }

    #[test]
    fn szablon_i_zakres() {
        let s = szablon("", 90);
        let mapa = s.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "wersja",
                "temat",
                "dlugosc_s",
                "stan_na",
                "przeslanie",
                "zaskoczenie",
                "sytuacja",
                "geneza",
                "mechanizm",
                "granice",
                "spory",
                "przypadki",
                "liczby",
                "analogie",
                "slowniczek",
                "przykladowe",
                "niepewne"
            ]
        );
        assert_eq!(mapa["wersja"], json!(1));
        assert_eq!(mapa["temat"], json!("<temat filmu>"));
        assert_eq!(mapa["dlugosc_s"], json!(90));
        assert_eq!(szablon("Kolejki", 120)["temat"], json!("Kolejki"));
        assert_eq!(zakres_liczb(90.0), (3, 6));
        assert_eq!(zakres_liczb(90.5), (8, 10));
        assert_eq!(zakres_liczb(200.0), (10, 16));
        assert_eq!(zakres_liczb(1000.0), (18, 24));
        assert_eq!(zakres_liczb(f64::NAN), (18, 24));
    }

    #[test]
    fn format_g_jak_w_pythonie() {
        assert_eq!(format_g(200.0), "200");
        assert_eq!(format_g(123.456789), "123.457");
        assert_eq!(format_g(1e-5), "1e-05");
        assert_eq!(format_g(999999.9), "1e+06");
        assert_eq!(format_g(0.0), "0");
        assert_eq!(format_g(f64::INFINITY), "inf");
        assert_eq!(format_g(f64::NAN), "nan");
    }

    #[test]
    fn sprawdz_bledy_i_ostrzezenia() {
        let nie_obiekt = sprawdz(&json!([1, 2]), None, Dlugosc::Brak).unwrap();
        assert_eq!(nie_obiekt["ok"], json!(false));
        assert_eq!(nie_obiekt["bledy"], json!(["fakty.json to nie obiekt JSON"]));
        assert_eq!(nie_obiekt["ostrzezenia"], json!([]));

        let fakty = json!({
            "temat": "T",
            "przeslanie": "P",
            "sytuacja": "S",
            "dlugosc_s": 90,
            "niepewne": [1],
            "liczby": [{"id": "L1", "wartosc": "siedem", "twierdzenie": "", "zrodla": "1"}],
            "analogie": [{"analogia": "a"}],
            "slowniczek": [{"termin": "t"}],
            "przypadki": [{"zrodla": [3]}]
        });
        let w = sprawdz(&fakty, None, Dlugosc::Brak).unwrap();
        assert_eq!(w["ok"], json!(false));
        assert!(zawiera(&w["bledy"], "„niepewne” to lista zdań"));
        assert!(zawiera(&w["bledy"], "„wartosc” cyframi"));
        assert!(zawiera(&w["bledy"], "brak „twierdzenie”"));
        assert!(zawiera(&w["bledy"], "„zrodla” to lista numerów"));
        assert!(zawiera(&w["bledy"], "analogia #1: brak „psuje_sie”"));
        assert!(zawiera(&w["bledy"], "słowniczek #1: „termin” i „prosto”"));
        assert!(zawiera(&w["ostrzezenia"], "bez „skala”"));
        assert!(zawiera(&w["ostrzezenia"], "bez „data”"));
        assert!(zawiera(&w["ostrzezenia"], "liczby: 1, na film 90 s potrzeba 3–6"));
        assert!(zawiera(&w["ostrzezenia"], "bez rejestru źródeł"));
        assert_eq!(w["zakres_liczb"], json!("3–6"));
        assert_eq!(w["liczby"], json!(1));
        assert_eq!(w["niepewne"], json!(1));
        assert_eq!(w["rejestr"], Value::Null);

        let dlugosc = sprawdz(&fakty, None, Dlugosc::Liczba(200.0)).unwrap();
        assert!(zawiera(&dlugosc["ostrzezenia"], "na film 200 s potrzeba 10–16"));
    }

    #[test]
    fn sprawdz_z_rejestrem_plikow() {
        let t = Katalog::nowy();
        let out = t.sciezka().join("out");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("strony-1.txt"), "W 2025 roku sprzedano 3 500 000 bochenków.").unwrap();
        let rejestr = out.join("zrodla.json");
        fs::write(
            &rejestr,
            r#"{"version":1,"sources":[
                {"id":1,"tier":"A","tekst":"strony-1.txt"},
                {"id":2,"tier":"D"},
                {"id":3,"tier":"B","quotes":[{"text":"Podobno 40% klientów wychodzi z kolejki."}]}
            ]}"#,
        )
        .unwrap();
        let fakty = json!({
            "temat": "T",
            "przeslanie": "P",
            "sytuacja": "S",
            "dlugosc_s": 90,
            "liczby": [
                {"id": "L1", "wartosc": "3,5 mln", "twierdzenie": "x", "zrodla": [1], "skala": "s", "data": "d"},
                {"id": "L2", "wartosc": "40%", "twierdzenie": "x", "zrodla": [3], "skala": "s", "data": "d"},
                {"id": "L3", "wartosc": "12", "twierdzenie": "x", "zrodla": [1], "skala": "s", "data": "d"},
                {"id": "L4", "wartosc": "7", "twierdzenie": "x", "zrodla": [2], "skala": "s", "data": "d"}
            ],
            "analogie": [],
            "slowniczek": [],
            "niepewne": []
        });
        let w = sprawdz(&fakty, Some(&rejestr), Dlugosc::Brak).unwrap();
        assert_eq!(w["ok"], json!(false));
        assert!(zawiera(
            &w["bledy"],
            "liczba L3: wartości „12” nie ma w tekście źródeł [1]"
        ));
        assert!(zawiera(&w["bledy"], "liczba L4: tylko źródła D"));
        assert!(zawiera(&w["bledy"], "liczba L4: źródła [2] nieprzeczytane"));
        assert!(!zawiera(&w["bledy"], "liczba L1"));
        assert!(!zawiera(&w["bledy"], "liczba L2"));
        assert_eq!(w["rejestr"], json!(rejestr.to_string_lossy().replace('\\', "/")));

        let zly = out.join("zly.json");
        fs::write(&zly, "{").unwrap();
        assert!(matches!(
            sprawdz(&fakty, Some(&zly), Dlugosc::Brak),
            Err(Blad::Json { .. })
        ));
    }

    #[test]
    fn main_szablon_sprawdz_i_argparse() {
        let t = Katalog::nowy();
        let out = t.sciezka().join("out").join("fakty.json");
        let out_s = out.to_string_lossy().into_owned();
        let wynik = main(
            "fakty.py",
            &[
                "szablon".to_owned(),
                "-o".to_owned(),
                out_s.clone(),
                "--temat".to_owned(),
                "Kolejki".to_owned(),
                "--dlugosc".to_owned(),
                "120".to_owned(),
            ],
            None,
        )
        .unwrap();
        match wynik {
            WynikMain::Kod { kod, wyjscie } => {
                assert_eq!(kod, 0);
                assert!(wyjscie.starts_with("✓ "));
            }
            inne => panic!("nieoczekiwany wynik: {inne:?}"),
        }
        let brief: Value = jarvo_fundament::json::loads(&fs::read_to_string(&out).unwrap()).unwrap();
        assert_eq!(brief["temat"], json!("Kolejki"));
        assert_eq!(brief["dlugosc_s"], json!(120));

        let wynik = main(
            "fakty.py",
            &["szablon".to_owned(), "-o".to_owned(), out_s.clone()],
            None,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::SystemExitKomunikat(m) if m.contains("już jest")));

        let wynik = main(
            "fakty.py",
            &["sprawdz".to_owned(), out_s.clone(), "--json".to_owned()],
            None,
        )
        .unwrap();
        match wynik {
            WynikMain::Kod { kod, wyjscie } => {
                assert_eq!(kod, 1);
                let w: Value = jarvo_fundament::json::loads(&wyjscie).unwrap();
                assert_eq!(w["ok"], json!(false));
            }
            inne => panic!("nieoczekiwany wynik: {inne:?}"),
        }

        let wynik = main("fakty.py", &[], None).unwrap();
        match wynik {
            WynikMain::SystemExitKod { kod, wyjscie, bledy } => {
                assert_eq!(kod, 2);
                assert!(wyjscie.is_empty());
                assert!(bledy.contains("required: cmd"));
            }
            inne => panic!("nieoczekiwany wynik: {inne:?}"),
        }

        let wynik = main("fakty.py", &["--help".to_owned()], None).unwrap();
        match wynik {
            WynikMain::SystemExitKod { kod, wyjscie, .. } => {
                assert_eq!(kod, 0);
                assert!(wyjscie.starts_with("usage: fakty.py [-h] {szablon,sprawdz} ...\n\nBrief do filmu"));
            }
            inne => panic!("nieoczekiwany wynik: {inne:?}"),
        }

        let brak = t.sciezka().join("brak.json").to_string_lossy().into_owned();
        let wynik = main("fakty.py", &["sprawdz".to_owned(), brak], None).unwrap();
        assert!(matches!(wynik, WynikMain::SystemExitKomunikat(m) if m.starts_with("✗ ")));

        let zly = t.sciezka().join("zly.json");
        fs::write(&zly, "{").unwrap();
        let wynik = main(
            "fakty.py",
            &["sprawdz".to_owned(), zly.to_string_lossy().into_owned()],
            None,
        )
        .unwrap();
        match wynik {
            WynikMain::SystemExitKomunikat(m) => {
                assert!(m.starts_with("✗ "));
                assert!(m.contains("Expecting property name enclosed in double quotes: line 1 column 2 (char 1)",));
            }
            inne => panic!("nieoczekiwany wynik: {inne:?}"),
        }

        let nie_utf8 = t.sciezka().join("nie-utf8.json");
        fs::write(&nie_utf8, b"\xff").unwrap();
        assert!(matches!(
            main(
                "fakty.py",
                &["sprawdz".to_owned(), nie_utf8.to_string_lossy().into_owned()],
                None
            ),
            Err(Blad::Utf8 { .. })
        ));
    }

    #[test]
    fn rejestr_kolejnosc_i_plik_obok() {
        let t = Katalog::nowy();
        let out = t.sciezka().join("out");
        fs::create_dir_all(&out).unwrap();
        let fakty = out.join("fakty.json");
        fs::write(&fakty, "{}").unwrap();
        assert_eq!(rejestr(None, None, &fakty), None);
        let obok = out.join("zrodla.json");
        fs::write(&obok, "{}").unwrap();
        assert_eq!(rejestr(None, None, &fakty), Some(obok.clone()));
        let jawny = t.sciezka().join("jawny.json");
        fs::write(&jawny, "{}").unwrap();
        assert_eq!(
            rejestr(Some(jawny.to_str().unwrap()), Some(obok.to_str().unwrap()), &fakty),
            Some(jawny)
        );
        assert_eq!(rejestr(Some(""), Some(obok.to_str().unwrap()), &fakty), Some(obok));
    }

    #[cfg(unix)]
    #[test]
    fn szablon_zachowuje_uprawnienia() {
        use std::os::unix::fs::PermissionsExt;
        let t = Katalog::nowy();
        let out = t.sciezka().join("fakty.json");
        fs::write(&out, "{}").unwrap();
        fs::set_permissions(&out, fs::Permissions::from_mode(0o600)).unwrap();
        let wynik = main(
            "fakty.py",
            &[
                "szablon".to_owned(),
                "-o".to_owned(),
                out.to_string_lossy().into_owned(),
                "--nadpisz".to_owned(),
            ],
            None,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Kod { kod: 0, .. }));
        let tryb = fs::metadata(&out).unwrap().permissions().mode() & 0o777;
        assert_eq!(tryb, 0o600);
    }

    #[test]
    fn json_blad_pozycja_i_tresc() {
        let przypadki: &[(&str, &str, usize)] = &[
            ("{", "Expecting property name enclosed in double quotes", 1),
            ("[", "Expecting value", 1),
            ("{\"a\":", "Expecting value", 5),
            ("{\"a\":1", "Expecting ',' delimiter", 6),
            ("{\"a\":1,", "Expecting property name enclosed in double quotes", 7),
            ("[1,", "Expecting value", 3),
            ("{\"a\":1,}", "Illegal trailing comma before end of object", 6),
            ("[1,]", "Illegal trailing comma before end of array", 2),
            ("{\"a\": 1, }", "Illegal trailing comma before end of object", 7),
            ("{\"a\": \"\\q\"}", "Invalid \\escape", 7),
            ("{\"a\": \"\\u12\"}", "Invalid \\uXXXX escape", 8),
            ("{\"a\": \"abc", "Unterminated string starting at", 6),
            ("\"\\u12", "Invalid \\uXXXX escape", 2),
            ("{\"a\":1} x", "Extra data", 8),
            ("{\"a\": 01}", "Expecting ',' delimiter", 7),
            ("01", "Extra data", 1),
            ("1e", "Extra data", 1),
            ("{\"a\": 1e", "Expecting ',' delimiter", 7),
            ("{\"a\": 1.}", "Expecting ',' delimiter", 7),
            ("1..2", "Extra data", 1),
            ("tru", "Expecting value", 0),
            ("{\"a\": tru}", "Expecting value", 6),
            ("{\"a\": \"\n\"}", "Invalid control character at", 7),
            ("{\"ą\": 1, \"b\": }", "Expecting value", 14),
        ];
        for &(tekst, oczekiwany_komunikat, oczekiwana_pozycja) in przypadki {
            let blad = parsuj_json(tekst).expect_err(tekst);
            match &blad {
                Blad::Json { komunikat, pozycja, .. } => {
                    assert_eq!(komunikat.as_str(), oczekiwany_komunikat, "tekst {tekst:?}");
                    assert_eq!(*pozycja, oczekiwana_pozycja, "tekst {tekst:?}");
                }
                inne => panic!("nieoczekiwany błąd dla {tekst:?}: {inne:?}"),
            }
        }
        let blad = parsuj_json("{\n\"a\": 1,\n}").unwrap_err();
        assert_eq!(
            blad.to_string(),
            "Illegal trailing comma before end of object: line 2 column 7 (char 8)"
        );
    }

    #[cfg(unix)]
    #[test]
    fn szablon_nadpisz_pisze_w_miejscu_przez_dowiazanie() {
        use std::os::unix::fs::symlink;
        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel.json");
        let link = t.sciezka().join("link.json");
        fs::write(&cel, "stara treść").unwrap();
        symlink(&cel, &link).unwrap();
        let wynik = main(
            "fakty.py",
            &[
                "szablon".to_owned(),
                "-o".to_owned(),
                link.to_string_lossy().into_owned(),
                "--nadpisz".to_owned(),
            ],
            None,
        )
        .unwrap();
        assert!(matches!(wynik, WynikMain::Kod { kod: 0, .. }));
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        let tresc = fs::read_to_string(&cel).unwrap();
        assert!(tresc.contains("\"temat\": \"<temat filmu>\""));
    }

    #[cfg(unix)]
    #[test]
    fn szablon_nadpisz_odmawia_pliku_tylko_do_odczytu() {
        use std::os::unix::fs::PermissionsExt;
        use std::os::unix::fs::symlink;
        let t = Katalog::nowy();
        let cel = t.sciezka().join("cel.json");
        let link = t.sciezka().join("link.json");
        fs::write(&cel, "stara treść").unwrap();
        symlink(&cel, &link).unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o444)).unwrap();
        for sciezka in [&cel, &link] {
            let blad = main(
                "fakty.py",
                &[
                    "szablon".to_owned(),
                    "-o".to_owned(),
                    sciezka.to_string_lossy().into_owned(),
                    "--nadpisz".to_owned(),
                ],
                None,
            )
            .expect_err("zapis do pliku tylko do odczytu ma się nie udać");
            assert!(matches!(&blad, Blad::System { .. }));
            assert_eq!(
                blad.zrodlo_systemu().map(std::io::Error::kind),
                Some(std::io::ErrorKind::PermissionDenied)
            );
        }
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o600)).unwrap();
        assert_eq!(fs::read_to_string(&cel).unwrap(), "stara treść");
    }
}
