//! Polski normalizator tekstu lektora (jarvo-tts, głosy pl-PL-Matcha-*): liczby, daty, godziny, kwoty,
//! procenty, jednostki, numery telefonów, skróty i skrótowce na słowa, zanim tekst trafi do fonemizera.
//! Port `infra/bin/jarvo_tts_pl.py` bez Pythona.

use std::cmp::Reverse;
use std::collections::HashSet;
use std::sync::LazyLock;

use regex::{Captures, Regex};

use crate::system;
use crate::{Blad, Rodzaj};

const JEDN: [&str; 10] = [
    "zero",
    "jeden",
    "dwa",
    "trzy",
    "cztery",
    "pięć",
    "sześć",
    "siedem",
    "osiem",
    "dziewięć",
];
const NASCIE: [&str; 10] = [
    "dziesięć",
    "jedenaście",
    "dwanaście",
    "trzynaście",
    "czternaście",
    "piętnaście",
    "szesnaście",
    "siedemnaście",
    "osiemnaście",
    "dziewiętnaście",
];
const DZIES: [&str; 10] = [
    "",
    "",
    "dwadzieścia",
    "trzydzieści",
    "czterdzieści",
    "pięćdziesiąt",
    "sześćdziesiąt",
    "siedemdziesiąt",
    "osiemdziesiąt",
    "dziewięćdziesiąt",
];
const SETKI: [&str; 10] = [
    "",
    "sto",
    "dwieście",
    "trzysta",
    "czterysta",
    "pięćset",
    "sześćset",
    "siedemset",
    "osiemset",
    "dziewięćset",
];
const JEDN_D: [&str; 10] = [
    "zera",
    "jednego",
    "dwóch",
    "trzech",
    "czterech",
    "pięciu",
    "sześciu",
    "siedmiu",
    "ośmiu",
    "dziewięciu",
];
const NASCIE_D: [&str; 10] = [
    "dziesięciu",
    "jedenastu",
    "dwunastu",
    "trzynastu",
    "czternastu",
    "piętnastu",
    "szesnastu",
    "siedemnastu",
    "osiemnastu",
    "dziewiętnastu",
];
const DZIES_D: [&str; 10] = [
    "",
    "",
    "dwudziestu",
    "trzydziestu",
    "czterdziestu",
    "pięćdziesięciu",
    "sześćdziesięciu",
    "siedemdziesięciu",
    "osiemdziesięciu",
    "dziewięćdziesięciu",
];
const SETKI_D: [&str; 10] = [
    "",
    "stu",
    "dwustu",
    "trzystu",
    "czterystu",
    "pięciuset",
    "sześciuset",
    "siedmiuset",
    "ośmiuset",
    "dziewięciuset",
];

const POR_JEDN: [&str; 10] = [
    "",
    "pierwsz",
    "drug",
    "trzec",
    "czwart",
    "piąt",
    "szóst",
    "siódm",
    "ósm",
    "dziewiąt",
];
const POR_NASCIE: [&str; 10] = [
    "dziesiąt",
    "jedenast",
    "dwunast",
    "trzynast",
    "czternast",
    "piętnast",
    "szesnast",
    "siedemnast",
    "osiemnast",
    "dziewiętnast",
];
const POR_DZIES: [&str; 10] = [
    "",
    "",
    "dwudziest",
    "trzydziest",
    "czterdziest",
    "pięćdziesiąt",
    "sześćdziesiąt",
    "siedemdziesiąt",
    "osiemdziesiąt",
    "dziewięćdziesiąt",
];
const POR_SETKI: [&str; 10] = [
    "",
    "setn",
    "dwusetn",
    "trzechsetn",
    "czterechsetn",
    "pięćsetn",
    "sześćsetn",
    "siedemsetn",
    "osiemsetn",
    "dziewięćsetn",
];
const POR_TYS: [&str; 10] = [
    "",
    "",
    "dwu",
    "trzy",
    "cztero",
    "pięcio",
    "sześcio",
    "siedmio",
    "ośmio",
    "dziewięcio",
];

const ZENSKIE_RDZENIE: [&str; 57] = [
    "minut",
    "godzin",
    "sekund",
    "osob",
    "sztuk",
    "stron",
    "firm",
    "dob",
    "zmian",
    "klas",
    "metod",
    "zasad",
    "scen",
    "kart",
    "liczb",
    "liter",
    "kaw",
    "herbat",
    "płyt",
    "warstw",
    "ulic",
    "szkoł",
    "umow",
    "faktur",
    "reklam",
    "grafik",
    "procedur",
    "tabel",
    "kolumn",
    "szans",
    "prób",
    "rund",
    "nagrod",
    "cen",
    "mark",
    "usług",
    "ofert",
    "notatk",
    "platform",
    "kamer",
    "spółk",
    "książk",
    "lampk",
    "butelk",
    "łyżk",
    "córk",
    "siostr",
    "kobiet",
    "dziewczyn",
    "złotówk",
    "minutk",
    "gwiazdk",
    "sylab",
    "drog",
    "ścieżk",
    "nog",
    "głow",
];
const ZENSKIE_DODATKOWE: [&str; 55] = [
    "wersja",
    "wersje",
    "wersji",
    "opcja",
    "opcje",
    "opcji",
    "aplikacja",
    "aplikacje",
    "aplikacji",
    "lekcja",
    "lekcje",
    "lekcji",
    "funkcja",
    "funkcje",
    "funkcji",
    "kategoria",
    "kategorie",
    "kategorii",
    "linia",
    "linie",
    "linii",
    "porcja",
    "porcje",
    "porcji",
    "sekcja",
    "sekcje",
    "sekcji",
    "decyzja",
    "decyzje",
    "decyzji",
    "kampania",
    "kampanie",
    "kampanii",
    "historia",
    "historie",
    "historii",
    "rzecz",
    "rzeczy",
    "noc",
    "noce",
    "nocy",
    "część",
    "części",
    "wiadomość",
    "wiadomości",
    "odpowiedź",
    "odpowiedzi",
    "chwila",
    "chwile",
    "chwili",
    "rola",
    "role",
    "roli",
    "dłoń",
    "dłonie",
];

static ZENSKIE: LazyLock<HashSet<String>> = LazyLock::new(|| {
    let mut zbior = HashSet::new();
    for rdzen in ZENSKIE_RDZENIE {
        zbior.insert(format!("{rdzen}a"));
        let koncowka = if rdzen.ends_with('k') || rdzen.ends_with('g') {
            'i'
        } else {
            'y'
        };
        zbior.insert(format!("{rdzen}{koncowka}"));
    }
    for slowo in ZENSKIE_DODATKOWE {
        zbior.insert(slowo.to_owned());
    }
    zbior
});

/// Częste rzeczowniki żeńskie po liczbie (mianownik liczby pojedynczej i mnogiej).
pub fn zenskie() -> &'static HashSet<String> {
    &ZENSKIE
}

/// Jednostki po liczbie: (1, 2-4, 5+, dopełniacz po ułamku, rodzaj liczebnika).
pub const JEDNOSTKI: [(&str, [&str; 5]); 33] = [
    ("zł", ["złoty", "złote", "złotych", "złotego", "m"]),
    ("pln", ["złoty", "złote", "złotych", "złotego", "m"]),
    ("gr", ["grosz", "grosze", "groszy", "grosza", "m"]),
    ("€", ["euro", "euro", "euro", "euro", "n"]),
    ("eur", ["euro", "euro", "euro", "euro", "n"]),
    ("euro", ["euro", "euro", "euro", "euro", "n"]),
    ("$", ["dolar", "dolary", "dolarów", "dolara", "m"]),
    ("usd", ["dolar", "dolary", "dolarów", "dolara", "m"]),
    ("%", ["procent", "procent", "procent", "procent", "m"]),
    ("proc.", ["procent", "procent", "procent", "procent", "m"]),
    (
        "km/h",
        [
            "kilometr na godzinę",
            "kilometry na godzinę",
            "kilometrów na godzinę",
            "kilometra na godzinę",
            "m",
        ],
    ),
    ("km", ["kilometr", "kilometry", "kilometrów", "kilometra", "m"]),
    ("cm", ["centymetr", "centymetry", "centymetrów", "centymetra", "m"]),
    ("mm", ["milimetr", "milimetry", "milimetrów", "milimetra", "m"]),
    ("m", ["metr", "metry", "metrów", "metra", "m"]),
    ("kg", ["kilogram", "kilogramy", "kilogramów", "kilograma", "m"]),
    ("g", ["gram", "gramy", "gramów", "grama", "m"]),
    ("ml", ["mililitr", "mililitry", "mililitrów", "mililitra", "m"]),
    ("l", ["litr", "litry", "litrów", "litra", "m"]),
    ("tb", ["terabajt", "terabajty", "terabajtów", "terabajta", "m"]),
    ("gb", ["gigabajt", "gigabajty", "gigabajtów", "gigabajta", "m"]),
    ("mb", ["megabajt", "megabajty", "megabajtów", "megabajta", "m"]),
    ("kb", ["kilobajt", "kilobajty", "kilobajtów", "kilobajta", "m"]),
    (
        "°c",
        [
            "stopień Celsjusza",
            "stopnie Celsjusza",
            "stopni Celsjusza",
            "stopnia Celsjusza",
            "m",
        ],
    ),
    ("°", ["stopień", "stopnie", "stopni", "stopnia", "m"]),
    ("h", ["godzina", "godziny", "godzin", "godziny", "z"]),
    ("godz.", ["godzina", "godziny", "godzin", "godziny", "z"]),
    ("min.", ["minuta", "minuty", "minut", "minuty", "z"]),
    ("min", ["minuta", "minuty", "minut", "minuty", "z"]),
    ("sek.", ["sekunda", "sekundy", "sekund", "sekundy", "z"]),
    ("s", ["sekunda", "sekundy", "sekund", "sekundy", "z"]),
    ("x", ["raz", "razy", "razy", "razy", "m"]),
    ("×", ["raz", "razy", "razy", "razy", "m"]),
];

/// Mnożniki liczbowe i ich rząd wielkości.
pub const MNOZNIKI: [(&str, usize); 5] = [("tys.", 1), ("tys", 1), ("mln", 2), ("mld", 3), ("bln", 4)];

/// Przyimki z dopełniaczem: liczba po nich w dopełniaczu.
pub const PRZYIMKI_D: [&str; 23] = [
    "od",
    "do",
    "około",
    "ok.",
    "bez",
    "dla",
    "u",
    "wśród",
    "spośród",
    "oprócz",
    "zamiast",
    "według",
    "wg",
    "powyżej",
    "poniżej",
    "blisko",
    "niespełna",
    "kilku",
    "spod",
    "sprzed",
    "znad",
    "zza",
    "naprzeciw",
];

/// Nazwy miesięcy w dopełniaczu.
pub const MIESIACE: [&str; 12] = [
    "stycznia",
    "lutego",
    "marca",
    "kwietnia",
    "maja",
    "czerwca",
    "lipca",
    "sierpnia",
    "września",
    "października",
    "listopada",
    "grudnia",
];

/// Przyimki z miejscownikiem: w 2026 roku.
pub const PRZYIMKI_MS: [&str; 5] = ["w", "we", "o", "przy", "po"];

/// Skróty i ich rozwinięcia.
pub const SKROTY: [(&str, &str); 40] = [
    ("np.", "na przykład"),
    ("m.in.", "między innymi"),
    ("itd.", "i tak dalej"),
    ("itp.", "i tym podobne"),
    ("tzn.", "to znaczy"),
    ("tj.", "to jest"),
    ("tzw.", "tak zwany"),
    ("ok.", "około"),
    ("wg", "według"),
    ("ds.", "do spraw"),
    ("im.", "imienia"),
    ("ul.", "ulica"),
    ("al.", "aleja"),
    ("os.", "osiedle"),
    ("nr", "numer"),
    ("nr.", "numer"),
    ("tel.", "telefon"),
    ("dr", "doktor"),
    ("dr.", "doktor"),
    ("prof.", "profesor"),
    ("inż.", "inżynier"),
    ("mgr", "magister"),
    ("św.", "święty"),
    ("pt.", "pod tytułem"),
    ("zob.", "zobacz"),
    ("por.", "porównaj"),
    ("maks.", "maksymalnie"),
    ("godz.", "godzina"),
    ("proc.", "procent"),
    ("tys.", "tysięcy"),
    ("mln", "milionów"),
    ("mld", "miliardów"),
    ("zł", "złotych"),
    ("gr", "groszy"),
    ("ws.", "w sprawie"),
    ("jw.", "jak wyżej"),
    ("etc.", "et cetera"),
    ("vs", "kontra"),
    ("vs.", "kontra"),
    ("min.", "minimum"),
];

/// Skróty, po których kropka często kończy zdanie.
pub const SKROTY_KONCOWE: [&str; 8] = ["itd.", "itp.", "etc.", "jw.", "tys.", "proc.", "maks.", "min."];

/// Skróty z inną formą po przyimku.
pub const SKROTY_PO: [((&str, &str), &str); 19] = [
    (("ul.", "na"), "ulicy"),
    (("ul.", "przy"), "ulicy"),
    (("ul.", "z"), "ulicy"),
    (("ul.", "do"), "ulicy"),
    (("al.", "na"), "alei"),
    (("al.", "przy"), "alei"),
    (("al.", "z"), "alei"),
    (("al.", "do"), "alei"),
    (("godz.", "o"), "godzinie"),
    (("godz.", "po"), "godzinie"),
    (("godz.", "od"), "godziny"),
    (("godz.", "do"), "godziny"),
    (("godz.", "około"), "godziny"),
    (("godz.", "ok."), "godziny"),
    (("godz.", "przed"), "godziną"),
    (("godz.", "za"), "godzinę"),
    (("nr", "pod"), "numerem"),
    (("nr", "z"), "numerem"),
    (("nr.", "pod"), "numerem"),
];

/// Litery po polsku do czytania skrótowców.
pub const LITERY: [(char, &str); 35] = [
    ('A', "a"),
    ('Ą', "ą"),
    ('B', "be"),
    ('C', "ce"),
    ('Ć', "cie"),
    ('D', "de"),
    ('E', "e"),
    ('Ę', "ę"),
    ('F', "ef"),
    ('G', "gie"),
    ('H', "ha"),
    ('I', "i"),
    ('J', "jot"),
    ('K', "ka"),
    ('L', "el"),
    ('Ł', "eł"),
    ('M', "em"),
    ('N', "en"),
    ('Ń', "eń"),
    ('O', "o"),
    ('Ó', "o kreskowane"),
    ('P', "pe"),
    ('Q', "ku"),
    ('R', "er"),
    ('S', "es"),
    ('Ś', "eś"),
    ('T', "te"),
    ('U', "u"),
    ('V', "fau"),
    ('W', "wu"),
    ('X', "iks"),
    ('Y', "igrek"),
    ('Z', "zet"),
    ('Ź', "ziet"),
    ('Ż', "żet"),
];

/// Skrótowce czytane inaczej niż litera po literze.
pub const SKROTOWCE: [(&str, &str); 24] = [
    ("AI", "ej aj"),
    ("OK", "okej"),
    ("CEO", "si i oł"),
    ("PR", "pi ar"),
    ("IT", "aj ti"),
    ("VAT", "wat"),
    ("PIN", "pin"),
    ("NATO", "nato"),
    ("NASA", "nasa"),
    ("ZUS", "zus"),
    ("GUS", "gus"),
    ("NIK", "nik"),
    ("PIT", "pit"),
    ("NIP", "nip"),
    ("PESEL", "pesel"),
    ("REGON", "regon"),
    ("KRUS", "krus"),
    ("UNESCO", "unesko"),
    ("WiFi", "łajfaj"),
    ("Wi-Fi", "łajfaj"),
    ("iOS", "aj o es"),
    ("macOS", "mak o es"),
    ("B2B", "bi tu bi"),
    ("B2C", "bi tu si"),
];

const TLD: [(&str, &str); 9] = [
    ("pl", "pe el"),
    ("com", "kom"),
    ("eu", "e u"),
    ("io", "aj oł"),
    ("ai", "ej aj"),
    ("org", "org"),
    ("net", "net"),
    ("dev", "dev"),
    ("app", "ap"),
];

const MNOZ_RX: &str = r"tys\.|tys\b|mln\b|mld\b|bln\b";
const LICZBA: &str = r"\d+(?:,\d+)?";

#[derive(Clone, Copy, PartialEq, Eq)]
enum RodzajLiczby {
    M,
    Z,
    N,
}

impl RodzajLiczby {
    fn z_plci(znak: &str) -> Self {
        match znak {
            "z" => Self::Z,
            "n" => Self::N,
            _ => Self::M,
        }
    }
}

#[derive(Clone, Copy)]
enum Forma {
    M,
    D,
    Ms,
    Zm,
    Zd,
    Zn,
}

impl Forma {
    fn z_napisu(forma: &str) -> Option<Self> {
        match forma {
            "m" => Some(Self::M),
            "d" => Some(Self::D),
            "ms" => Some(Self::Ms),
            "zm" => Some(Self::Zm),
            "zd" => Some(Self::Zd),
            "zn" => Some(Self::Zn),
            _ => None,
        }
    }
}

fn jest_lit(c: char) -> bool {
    c.is_ascii_alphabetic()
        || matches!(
            c,
            'Ą' | 'Ć'
                | 'Ę'
                | 'Ł'
                | 'Ń'
                | 'Ó'
                | 'Ś'
                | 'Ź'
                | 'Ż'
                | 'ą'
                | 'ć'
                | 'ę'
                | 'ł'
                | 'ń'
                | 'ó'
                | 'ś'
                | 'ź'
                | 'ż'
        )
}

fn jest_duza_lit(c: char) -> bool {
    c.is_ascii_uppercase() || matches!(c, 'Ą' | 'Ć' | 'Ę' | 'Ł' | 'Ń' | 'Ó' | 'Ś' | 'Ź' | 'Ż')
}

fn jest_mala_lit(c: char) -> bool {
    c.is_ascii_lowercase() || matches!(c, 'ą' | 'ć' | 'ę' | 'ł' | 'ń' | 'ó' | 'ś' | 'ź' | 'ż')
}

fn jest_bialy(c: char) -> bool {
    system::py_isspace(c)
}

fn slowo(c: char) -> bool {
    c.is_alphanumeric() || c == '_'
}

const CYFRY_DZIESIETNE: [u32; 76] = [
    0x0030, 0x0660, 0x06F0, 0x07C0, 0x0966, 0x09E6, 0x0A66, 0x0AE6, 0x0B66, 0x0BE6, 0x0C66, 0x0CE6, 0x0D66,
    0x0DE6, 0x0E50, 0x0ED0, 0x0F20, 0x1040, 0x1090, 0x17E0, 0x1810, 0x1946, 0x19D0, 0x1A80, 0x1A90, 0x1B50,
    0x1BB0, 0x1C40, 0x1C50, 0xA620, 0xA8D0, 0xA900, 0xA9D0, 0xA9F0, 0xAA50, 0xABF0, 0xFF10, 0x104A0,
    0x10D30, 0x10D40, 0x11066, 0x110F0, 0x11136, 0x111D0, 0x112F0, 0x11450, 0x114D0, 0x11650, 0x116C0,
    0x116D0, 0x116DA, 0x11730, 0x118E0, 0x11950, 0x11BF0, 0x11C50, 0x11D50, 0x11DA0, 0x11F50, 0x16130,
    0x16A60, 0x16AC0, 0x16B50, 0x16D70, 0x1CCF0, 0x1D7CE, 0x1D7D8, 0x1D7E2, 0x1D7EC, 0x1D7F6, 0x1E140,
    0x1E2F0, 0x1E4F0, 0x1E5F1, 0x1E950, 0x1FBF0,
];

fn wartosc_cyfry(c: char) -> Option<u32> {
    let kod = c as u32;
    let indeks = CYFRY_DZIESIETNE.partition_point(|&start| start <= kod);
    if indeks == 0 {
        return None;
    }
    let start = CYFRY_DZIESIETNE[indeks - 1];
    (kod <= start + 9).then_some(kod - start)
}

fn jest_cyfra(c: char) -> bool {
    wartosc_cyfry(c).is_some()
}

fn na_ascii_cyfry(s: &str) -> Option<String> {
    let mut wynik = String::with_capacity(s.len());
    for c in s.chars() {
        let d = wartosc_cyfry(c)?;
        wynik.push(char::from(b'0' + d as u8));
    }
    Some(wynik)
}

fn parsuj_i64_cyfr(s: &str) -> Option<i64> {
    na_ascii_cyfry(s)?.parse::<i64>().ok()
}

fn rowne_bez_wielkosci(a: char, b: char) -> bool {
    a.to_lowercase().eq(b.to_lowercase())
}

fn jest_isupper(s: &str) -> bool {
    let mut ma_duza = false;
    for c in s.chars() {
        if c.is_lowercase() {
            return false;
        }
        if c.is_uppercase() {
            ma_duza = true;
        }
    }
    ma_duza
}

fn odmiana_wybor(n: u64) -> usize {
    if n == 1 {
        return 0;
    }
    if matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
        1
    } else {
        2
    }
}

fn odmiana_wybor_i64(n: i64) -> usize {
    if n == 1 {
        return 0;
    }
    if matches!(n % 10, 2..=4) && !matches!(n % 100, 12..=14) {
        1
    } else {
        2
    }
}

/// Indeks formy rzeczownika po liczbie: (1, 2-4, 5+).
pub fn odmiana_indeks(n: i64) -> usize {
    odmiana_wybor_i64(n)
}

/// Forma rzeczownika po liczbie: (1, 2-4, 5+); 12-14 i 22, 25... jak 5+.
pub fn odmiana(n: i64, formy: &[String; 3]) -> String {
    formy[odmiana_wybor_i64(n)].clone()
}

fn odmiana_cyfr(cyfry: &str) -> usize {
    let znaki: Vec<u32> = cyfry.chars().filter_map(wartosc_cyfry).collect();
    if znaki.as_slice() == [1] {
        return 0;
    }
    let ostatnia = znaki.last().copied().unwrap_or(0);
    let dwie = if znaki.len() >= 2 {
        znaki[znaki.len() - 2] * 10 + ostatnia
    } else {
        ostatnia
    };
    if matches!(ostatnia, 2..=4) && !matches!(dwie, 12..=14) {
        1
    } else {
        2
    }
}

fn znormalizuj_cyfry(s: &str) -> String {
    let ascii: String = s
        .chars()
        .map(|c| wartosc_cyfry(c).map_or(c, |d| char::from(b'0' + d as u8)))
        .collect();
    let bez = ascii.trim_start_matches('0');
    if bez.is_empty() { "0".to_owned() } else { bez.to_owned() }
}

fn parsuj_int_literal(s: &str) -> Result<(bool, String), Blad> {
    let tekst = system::py_strip(s);
    let (ujemna, reszta) = match tekst.strip_prefix('-') {
        Some(r) => (true, r),
        None => (false, tekst.strip_prefix('+').unwrap_or(tekst)),
    };
    if reszta.is_empty() || !reszta.chars().all(jest_cyfra) {
        return Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
        ));
    }
    let cyfry = znormalizuj_cyfry(reszta);
    Ok((ujemna && cyfry != "0", cyfry))
}

fn liczebnik_cyfr(cyfry: &str, ujemna: bool, dop: bool, rodzaj: RodzajLiczby) -> String {
    let dodatnia = liczebnik_dodatnie(cyfry, dop, rodzaj);
    if ujemna { format!("minus {dodatnia}") } else { dodatnia }
}

fn trojka(n: u64, dop: bool, rodzaj: RodzajLiczby, sama: bool) -> Vec<String> {
    let s = (n / 100) as usize;
    let r = n % 100;
    let mut out = Vec::new();
    if s != 0 {
        out.push((if dop { SETKI_D } else { SETKI })[s].to_owned());
    }
    if (10..20).contains(&r) {
        out.push((if dop { NASCIE_D } else { NASCIE })[(r - 10) as usize].to_owned());
        return out;
    }
    let d = (r / 10) as usize;
    let j = r % 10;
    if d != 0 {
        out.push((if dop { DZIES_D } else { DZIES })[d].to_owned());
    }
    if j != 0 {
        if j == 1 && !(sama && n == 1) {
            out.push("jeden".to_owned());
        } else if j == 1 {
            let forma = match (rodzaj, dop) {
                (RodzajLiczby::Z, true) => "jednej",
                (RodzajLiczby::Z, false) => "jedna",
                (RodzajLiczby::N, true) => "jednego",
                (RodzajLiczby::N, false) => "jedno",
                (RodzajLiczby::M, true) => "jednego",
                (RodzajLiczby::M, false) => "jeden",
            };
            out.push(forma.to_owned());
        } else if j == 2 && rodzaj == RodzajLiczby::Z && !dop {
            out.push("dwie".to_owned());
        } else {
            out.push((if dop { JEDN_D } else { JEDN })[j as usize].to_owned());
        }
    }
    out
}

fn rzedy(k: usize) -> [&'static str; 3] {
    match k {
        1 => ["tysiąc", "tysiące", "tysięcy"],
        2 => ["milion", "miliony", "milionów"],
        3 => ["miliard", "miliardy", "miliardów"],
        4 => ["bilion", "biliony", "bilionów"],
        _ => ["", "", ""],
    }
}

fn rzedy_d(k: usize) -> [&'static str; 2] {
    match k {
        1 => ["tysiąca", "tysięcy"],
        2 => ["miliona", "milionów"],
        3 => ["miliarda", "miliardów"],
        4 => ["biliona", "bilionów"],
        _ => ["", ""],
    }
}

fn liczebnik_dodatnie(cyfry: &str, dop: bool, rodzaj: RodzajLiczby) -> String {
    if cyfry == "0" {
        return if dop { "zera".to_owned() } else { "zero".to_owned() };
    }
    if cyfry.chars().count() > 15 {
        return cyfry
            .chars()
            .filter_map(wartosc_cyfry)
            .map(|d| JEDN[d as usize])
            .collect::<Vec<_>>()
            .join(" ");
    }
    let mut grupy: Vec<(usize, u64)> = Vec::new();
    let mut koniec = cyfry.len();
    let mut k = 0;
    while koniec > 0 {
        let start = koniec.saturating_sub(3);
        let g = cyfry[start..koniec].parse::<u64>().unwrap_or(0);
        grupy.push((k, g));
        koniec = start;
        k += 1;
    }
    let mut slowa: Vec<String> = Vec::new();
    for &(k, g) in grupy.iter().rev() {
        if g == 0 {
            continue;
        }
        if k == 0 {
            slowa.extend(trojka(g, dop, rodzaj, slowa.is_empty()));
        } else if g == 1 {
            let forma = if dop { rzedy_d(k)[0] } else { rzedy(k)[0] };
            slowa.push(forma.to_owned());
        } else {
            slowa.extend(trojka(g, dop, RodzajLiczby::M, false));
            let forma = if dop {
                rzedy_d(k)[1]
            } else {
                let f = rzedy(k);
                f[odmiana_wybor(g)]
            };
            slowa.push(forma.to_owned());
        }
    }
    slowa.join(" ")
}

/// Liczebnik główny: mianownik (dop=false) albo dopełniacz; rodzaj m/z/n wpływa na 1 i 2.
pub fn liczebnik(n: i64, dop: bool, rodzaj: &str) -> Result<String, Blad> {
    if (n == 1 || n == -1) && !matches!(rodzaj, "m" | "z" | "n") {
        return Err(Blad::komunikat(Rodzaj::BrakKlucza, rodzaj.to_owned()));
    }
    let r = RodzajLiczby::z_plci(rodzaj);
    let ujemna = n < 0;
    let cyfry = n.unsigned_abs().to_string();
    Ok(liczebnik_cyfr(&cyfry, ujemna, dop, r))
}

/// Cyfra po cyfrze: "007" na "zero zero siedem".
pub fn cyfry(s: &str) -> String {
    s.chars()
        .filter_map(wartosc_cyfry)
        .map(|d| JEDN[d as usize])
        .collect::<Vec<_>>()
        .join(" ")
}

fn grupa_cyfr(s: &str) -> String {
    let zera = s.bytes().take_while(|&b| b == b'0').count();
    let reszta = &s[zera..];
    let mut czesci = vec!["zero".to_owned(); zera];
    if !reszta.is_empty() {
        czesci.push(liczebnik_dodatnie(&znormalizuj_cyfry(reszta), false, RodzajLiczby::M));
    }
    czesci.join(" ")
}

/// Grupa cyfr numeru telefonu: zera z przodu osobno ("05" na "zero pięć"), reszta jako liczba.
pub fn grupa(s: &str) -> Result<String, Blad> {
    let zera = s.bytes().take_while(|&b| b == b'0').count();
    let reszta = &s[zera..];
    let mut czesci = vec!["zero".to_owned(); zera];
    if !reszta.is_empty() {
        let (ujemna, cyfry) = parsuj_int_literal(reszta)?;
        czesci.push(liczebnik_cyfr(&cyfry, ujemna, false, RodzajLiczby::M));
    }
    Ok(czesci.join(" "))
}

fn por(rdzen: &str, forma: Forma) -> String {
    let koncowka = if rdzen == "trzec" {
        match forma {
            Forma::M => "i",
            Forma::D => "iego",
            Forma::Ms => "im",
            Forma::Zm => "ia",
            Forma::Zd => "iej",
            Forma::Zn => "ią",
        }
    } else if rdzen.ends_with('g') || rdzen.ends_with('k') {
        match forma {
            Forma::M => "i",
            Forma::D => "iego",
            Forma::Ms => "im",
            Forma::Zm => "a",
            Forma::Zd => "iej",
            Forma::Zn => "ą",
        }
    } else {
        match forma {
            Forma::M => "y",
            Forma::D => "ego",
            Forma::Ms => "ym",
            Forma::Zm => "a",
            Forma::Zd => "ej",
            Forma::Zn => "ą",
        }
    };
    format!("{rdzen}{koncowka}")
}

fn porzadkowy_wew(n: i64, forma: Forma) -> String {
    if !(0 < n && n < 10000) {
        return liczebnik_cyfr(&n.unsigned_abs().to_string(), n < 0, false, RodzajLiczby::M);
    }
    let t = n / 1000;
    let r = n % 1000;
    if r == 0 {
        let rdzen = format!("{}tysięczn", POR_TYS[t as usize]);
        return por(&rdzen, forma);
    }
    let mut slowa: Vec<String> = Vec::new();
    if t != 0 {
        slowa.push(liczebnik_dodatnie(&(t * 1000).to_string(), false, RodzajLiczby::M));
    }
    let s = r / 100;
    let r2 = r % 100;
    if s != 0 {
        if r2 == 0 {
            slowa.push(por(POR_SETKI[s as usize], forma));
        } else {
            slowa.push(SETKI[s as usize].to_owned());
        }
    }
    if r2 != 0 {
        if r2 < 10 {
            slowa.push(por(POR_JEDN[r2 as usize], forma));
        } else if r2 < 20 {
            slowa.push(por(POR_NASCIE[(r2 - 10) as usize], forma));
        } else {
            let d = r2 / 10;
            let j = r2 % 10;
            slowa.push(por(POR_DZIES[d as usize], forma));
            if j != 0 {
                slowa.push(por(POR_JEDN[j as usize], forma));
            }
        }
    }
    slowa.join(" ")
}

/// Liczebnik porządkowy (1-9999).
pub fn porzadkowy(n: i64, forma: &str) -> Result<String, Blad> {
    if !(0 < n && n < 10000) {
        return Ok(liczebnik_cyfr(
            &n.unsigned_abs().to_string(),
            n < 0,
            false,
            RodzajLiczby::M,
        ));
    }
    let Some(forma_wybrana) = Forma::z_napisu(forma) else {
        return Err(Blad::komunikat(Rodzaj::BrakKlucza, forma.to_owned()));
    };
    Ok(porzadkowy_wew(n, forma_wybrana))
}

fn wartosc_rzymska(c: char) -> Option<i64> {
    match c {
        'I' => Some(1),
        'V' => Some(5),
        'X' => Some(10),
        'L' => Some(50),
        'C' => Some(100),
        'D' => Some(500),
        'M' => Some(1000),
        _ => None,
    }
}

/// Wartość liczby rzymskiej.
pub fn rzymska(s: &str) -> Result<i64, Blad> {
    let znaki: Vec<char> = s.chars().collect();
    let mut n = 0;
    for (i, &a) in znaki.iter().enumerate() {
        let wa = wartosc_rzymska(a).ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, a.to_string()))?;
        let wb = znaki.get(i + 1).and_then(|&b| wartosc_rzymska(b)).unwrap_or(0);
        if wb > wa {
            n -= wa;
        } else {
            n += wa;
        }
    }
    Ok(n)
}

fn litera(c: char) -> Option<&'static str> {
    LITERY.iter().find(|(k, _)| *k == c).map(|(_, v)| *v)
}

/// Skrótowiec litera po literze po polsku: "PDF" na "pe de ef".
pub fn literuj(s: &str) -> String {
    s.chars()
        .map(|c| match litera(c) {
            Some(v) => v.to_owned(),
            None => c.to_lowercase().collect::<String>(),
        })
        .collect::<Vec<_>>()
        .join(" ")
}

fn jednostka(nazwa: &str) -> Option<[&'static str; 5]> {
    JEDNOSTKI.iter().find(|(k, _)| *k == nazwa).map(|(_, f)| *f)
}

fn mnoznik(nazwa: &str) -> Option<usize> {
    MNOZNIKI.iter().find(|(k, _)| *k == nazwa).map(|(_, v)| *v)
}

fn tld_wartosc(nazwa: &str) -> Option<&'static str> {
    TLD.iter().find(|(k, _)| *k == nazwa).map(|(_, v)| *v)
}

fn skrot_rozw(klucz: &str) -> Option<&'static str> {
    SKROTY.iter().find(|(k, _)| *k == klucz).map(|(_, v)| *v)
}

fn skrot_po(klucz: &str, przyimek: &str) -> Option<&'static str> {
    SKROTY_PO
        .iter()
        .find(|((k, p), _)| *k == klucz && *p == przyimek)
        .map(|(_, v)| *v)
}

fn skrotowiec_rozw(slowo: &str) -> Option<&'static str> {
    SKROTOWCE.iter().find(|(k, _)| *k == slowo).map(|(_, v)| *v)
}

static JEDNOSTKI_KOLEJNOSC: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut klucze: Vec<&'static str> = JEDNOSTKI.iter().map(|(k, _)| *k).collect();
    klucze.sort_by_key(|a| Reverse(a.chars().count()));
    klucze
});

static SKROTY_KOLEJNOSC: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut klucze: Vec<&'static str> = SKROTY.iter().map(|(k, _)| *k).collect();
    klucze.sort_by_key(|a| Reverse(a.chars().count()));
    klucze
});

static SKROTOWCE_KOLEJNOSC: LazyLock<Vec<&'static str>> = LazyLock::new(|| {
    let mut klucze: Vec<&'static str> = SKROTOWCE.iter().map(|(k, _)| *k).filter(|k| !jest_isupper(k)).collect();
    klucze.sort_by_key(|a| Reverse(a.chars().count()));
    klucze
});

static DOMENY: LazyLock<Regex> = LazyLock::new(|| {
    let tld = TLD.iter().map(|(k, _)| *k).collect::<Vec<_>>().join("|");
    Regex::new(&format!(r"(?i)\b([\w-]+)\.({tld})\b")).unwrap()
});

static DATA_ISO: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{4})-(\d{2})-(\d{2})\b").unwrap());
static DATA_KROPKI: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"\b(\d{1,2})\.(\d{1,2})\.(\d{4})(?:\s*r\.|\s+roku\b)?").unwrap());
static DATA_MIESIACA: LazyLock<Regex> = LazyLock::new(|| {
    let mies = MIESIACE.join("|");
    Regex::new(&format!(
        r"\b(\d{{1,2}})\s+({mies})(?:\s+(\d{{4}})(?:\s*r\.|\s+roku\b)?)?"
    ))
    .unwrap()
});
static WIEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b([IVXLC]{1,6})\s?(w\.|wieku\b|wiek\b)").unwrap());
static ROK_SUFIKS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b(\d{4})(\s*r\.|\s+roku\b|\s+rok\b)").unwrap());
static ROK_W: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"((?:1[5-9]|20)\d{2})\b").unwrap());
static GODZ_GODZ: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(godz\.\s*)(\d{1,2})(?:[:.](\d{2}))?\b").unwrap());
static GODZ_KOLON: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\d{1,2}):(\d{2})\b").unwrap());
static TEL_1: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(\+\d{2}\s?)?\b(\d{3}[ -]\d{3}[ -]\d{3}|\d{2} \d{3} \d{2} \d{2})\b").unwrap()
});
static TEL_2: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(\+\d{2}\s?)(\d{9})\b").unwrap());
static TYS_SPACJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b\d{1,3}(?: \d{3})+(?:,\d+)?\b").unwrap());
static WALUTA: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(&format!(r"([\$€])\s?({LICZBA})(?:\s?({MNOZ_RX}))?")).unwrap());
static ZNAK_AMP: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s&\s").unwrap());
static ZNAK_PLUS: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s\+\s").unwrap());
static ZNAK_ROWNA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\s=\s").unwrap());
static WIELKIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\b[A-ZĄĆĘŁŃÓŚŹŻ]{3,}\b").unwrap());
static PRZESTRZENIE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[ \t]+").unwrap());
static KLAMRY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\{[^{}]*\}").unwrap());

fn dopasuj_ci(s: &str, pos: usize, klucz: &str) -> Option<usize> {
    let mut it = s[pos..].char_indices();
    let mut end = pos;
    for kc in klucz.chars() {
        let (i, c) = it.next()?;
        if !rowne_bez_wielkosci(c, kc) {
            return None;
        }
        end = pos + i + c.len_utf8();
    }
    Some(end)
}

fn granica_po_slowie(s: &str, end: usize) -> bool {
    s[end..].chars().next().is_none_or(|c| !slowo(c))
}

fn dopasuj_liczbe(s: &str, pos: usize) -> Option<(usize, &str)> {
    let mut p = pos;
    let mut ma = false;
    while let Some(c) = s[p..].chars().next() {
        if jest_cyfra(c) {
            p += c.len_utf8();
            ma = true;
        } else {
            break;
        }
    }
    if !ma {
        return None;
    }
    if let Some(c) = s[p..].chars().next()
        && c == ','
    {
        let mut q = p + 1;
        let mut ma2 = false;
        while let Some(d) = s[q..].chars().next() {
            if jest_cyfra(d) {
                q += d.len_utf8();
                ma2 = true;
            } else {
                break;
            }
        }
        if ma2 {
            p = q;
        }
    }
    Some((p, &s[pos..p]))
}

fn dopasuj_mnoznik(s: &str, pos: usize) -> Option<(usize, &'static str)> {
    let reszta = &s[pos..];
    if reszta.starts_with("tys.") {
        return Some((pos + 4, "tys."));
    }
    for tekst in ["tys", "mln", "mld", "bln"] {
        if reszta.starts_with(tekst) {
            let end = pos + tekst.len();
            if granica_po_slowie(s, end) {
                return Some((end, tekst));
            }
        }
    }
    None
}

fn dopasuj_jednostke(s: &str, pos: usize) -> Option<(usize, &'static str)> {
    for &klucz in JEDNOSTKI_KOLEJNOSC.iter() {
        let end = if klucz.chars().count() < 2 {
            if s[pos..].starts_with(klucz) {
                Some(pos + klucz.len())
            } else {
                None
            }
        } else {
            dopasuj_ci(s, pos, klucz)
        };
        if let Some(end) = end {
            let ok = s[end..]
                .chars()
                .next()
                .is_none_or(|c| !jest_lit(c) && !c.is_ascii_digit());
            if ok {
                return Some((end, klucz));
            }
        }
    }
    None
}

fn pasuje_jednostka_prefix(s: &str, pos: usize) -> bool {
    for &klucz in JEDNOSTKI_KOLEJNOSC.iter() {
        if klucz.chars().count() < 2 {
            if s[pos..].starts_with(klucz) {
                return true;
            }
        } else if dopasuj_ci(s, pos, klucz).is_some() {
            return true;
        }
    }
    false
}

fn przed(tekst: &str, start: usize) -> String {
    let prefix = &tekst[..start];
    let znaki: Vec<char> = prefix.chars().collect();
    let mut i = znaki.len();
    while i > 0 && jest_bialy(znaki[i - 1]) {
        i -= 1;
    }
    let end = i;
    if i > 0 && znaki[i - 1] == '.' {
        i -= 1;
    }
    let mut poczatek = i;
    while poczatek > 0 && jest_lit(znaki[poczatek - 1]) {
        poczatek -= 1;
    }
    if poczatek == i {
        return String::new();
    }
    znaki[poczatek..end].iter().collect::<String>().to_lowercase()
}

fn kropka(m0: &str, dalej: &str) -> &'static str {
    if !m0.ends_with('.') {
        return "";
    }
    let mut it = dalej.chars().skip_while(|&c| jest_bialy(c));
    match (it.next(), it.next()) {
        (None, _) => ".",
        (Some(a), Some(b)) if jest_duza_lit(a) && jest_mala_lit(b) => ".",
        _ => "",
    }
}

fn rodzaj_po(dalej: &str) -> RodzajLiczby {
    let dalej = dalej.trim_start_matches(jest_bialy);
    let mut slowo_tekst = String::new();
    for c in dalej.chars() {
        if jest_lit(c) {
            slowo_tekst.push(c);
        } else {
            break;
        }
    }
    if slowo_tekst.is_empty() {
        return RodzajLiczby::M;
    }
    let w = slowo_tekst.to_lowercase();
    if ZENSKIE.contains(&w) {
        RodzajLiczby::Z
    } else if w.ends_with('o') || w.ends_with('e') || w.ends_with("um") {
        RodzajLiczby::N
    } else {
        RodzajLiczby::M
    }
}

fn ulamek(calk: &str, ulam: &str, dop: bool, rodzaj: RodzajLiczby) -> String {
    if ulam == "5" {
        if calk == "1" {
            return if rodzaj == RodzajLiczby::Z {
                "półtorej".to_owned()
            } else {
                "półtora".to_owned()
            };
        }
        return format!("{} i pół", liczebnik_dodatnie(calk, dop, rodzaj));
    }
    format!(
        "{} przecinek {}",
        liczebnik_dodatnie(calk, dop, rodzaj),
        grupa_cyfr(ulam)
    )
}

fn kwota(liczba: &str, mnoznik_wartosc: Option<&str>, jedn: Option<&str>, dop: bool) -> String {
    let (calk_s, ulam) = match liczba.split_once(',') {
        Some((a, b)) => (a, Some(b)),
        None => (liczba, None),
    };
    let calk = znormalizuj_cyfry(calk_s);
    let j = jedn
        .filter(|s| !s.is_empty())
        .and_then(|s| jednostka(&s.to_lowercase()));
    let k = mnoznik_wartosc
        .filter(|s| !s.is_empty())
        .and_then(|s| mnoznik(&s.to_lowercase()));
    let rodzaj = if k.is_some() {
        RodzajLiczby::M
    } else {
        j.map(|f| RodzajLiczby::z_plci(f[4])).unwrap_or(RodzajLiczby::M)
    };
    if let Some(ulam) = ulam {
        let bez_zer = ulam.trim_end_matches('0');
        let ulam2 = if bez_zer.is_empty() { "0" } else { bez_zer };
        let mut slowa = vec![ulamek(&calk, ulam2, dop, rodzaj)];
        if let Some(k) = k {
            slowa.push(rzedy_d(k)[0].to_owned());
        }
        if let Some(j) = j {
            slowa.push((if k.is_some() { j[2] } else { j[3] }).to_owned());
        }
        return slowa.join(" ");
    }
    if let Some(k) = k {
        let mut slowa = Vec::new();
        if calk == "1" {
            slowa.push((if dop { rzedy_d(k)[0] } else { rzedy(k)[0] }).to_owned());
        } else {
            slowa.push(liczebnik_dodatnie(&calk, dop, RodzajLiczby::M));
            let forma = if dop {
                rzedy_d(k)[1]
            } else {
                let f = rzedy(k);
                f[odmiana_cyfr(&calk)]
            };
            slowa.push(forma.to_owned());
        }
        if let Some(j) = j {
            slowa.push(j[2].to_owned());
        }
        return slowa.join(" ");
    }
    let mut slowa = vec![liczebnik_dodatnie(&calk, dop, rodzaj)];
    if let Some(j) = j {
        if dop {
            slowa.push((if calk == "1" { j[3] } else { j[2] }).to_owned());
        } else {
            slowa.push(j[odmiana_cyfr(&calk)].to_owned());
        }
    }
    slowa.join(" ")
}

fn data(d: i64, m: i64, r: Option<i64>) -> Option<String> {
    if !(1..=31).contains(&d) || !(1..=12).contains(&m) {
        return None;
    }
    let mut out = format!("{} {}", porzadkowy_wew(d, Forma::D), MIESIACE[(m - 1) as usize]);
    if let Some(r) = r.filter(|&x| x != 0) {
        out.push_str(&format!(" {} roku", porzadkowy_wew(r, Forma::D)));
    }
    Some(out)
}

fn godzina_forma(przyimek: &str) -> Forma {
    if matches!(
        przyimek,
        "o" | "po" | "od" | "do" | "około" | "ok." | "godzinie" | "godziny"
    ) {
        Forma::Zd
    } else if matches!(przyimek, "przed" | "za" | "między" | "na" | "pomiędzy") {
        Forma::Zn
    } else {
        Forma::Zm
    }
}

fn godzina(h: i64, mi: i64, przyimek: &str) -> String {
    let mut out = if h != 0 {
        porzadkowy_wew(h, godzina_forma(przyimek))
    } else {
        "zero".to_owned()
    };
    if mi != 0 {
        out.push(' ');
        if mi < 10 {
            out.push_str(&grupa_cyfr(&format!("{mi:02}")));
        } else {
            out.push_str(&liczebnik_dodatnie(&mi.to_string(), false, RodzajLiczby::M));
        }
    }
    out
}

fn godz_wartosc(tekst: &str, start: usize, m0: &str, prefiks: Option<&str>, h: i64, mi: i64) -> String {
    if h > 24 || mi > 59 {
        return m0.to_owned();
    }
    let przyimek = przed(tekst, start);
    if prefiks.is_some() {
        let slowo_tekst = skrot_po("godz.", &przyimek).unwrap_or("godzina");
        let forma = if slowo_tekst == "godzinie" || slowo_tekst == "godziny" {
            slowo_tekst
        } else {
            przyimek.as_str()
        };
        format!("{slowo_tekst} {}", godzina(h, mi, forma))
    } else {
        godzina(h, mi, &przyimek)
    }
}

fn rok_wartosc(tekst: &str, start: usize, end: usize, year: i64, slowo_tekst: &str) -> String {
    let slowo_low = system::py_strip(slowo_tekst).to_lowercase();
    if slowo_low == "rok" {
        return format!("{} rok", porzadkowy_wew(year, Forma::M));
    }
    let forma = if PRZYIMKI_MS.contains(&przed(tekst, start).as_str()) {
        Forma::Ms
    } else {
        Forma::D
    };
    let mut out = format!("{} roku", porzadkowy_wew(year, forma));
    let m0 = &tekst[start..end];
    out.push_str(kropka(m0, &tekst[end..]));
    out
}

fn wiek_wartosc(tekst: &str, start: usize, end: usize, n: i64, slowo_tekst: &str) -> String {
    if slowo_tekst.to_lowercase() == "wiek" {
        return format!("{} wiek", porzadkowy_wew(n, Forma::M));
    }
    let forma = if PRZYIMKI_MS.contains(&przed(tekst, start).as_str()) {
        Forma::Ms
    } else {
        Forma::D
    };
    let m0 = &tekst[start..end];
    format!("{} wieku{}", porzadkowy_wew(n, forma), kropka(m0, &tekst[end..]))
}

fn zamien_re_z_filtrem(
    re: &Regex,
    tekst: &str,
    mut przyjmij: impl FnMut(&Captures) -> bool,
    mut zamien: impl FnMut(&Captures) -> String,
) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        let Some(caps) = re.captures_at(tekst, pos) else {
            wynik.push_str(&tekst[pos..]);
            break;
        };
        let Some(m) = caps.get(0) else {
            wynik.push_str(&tekst[pos..]);
            break;
        };
        let start = m.start();
        let end = m.end();
        if przyjmij(&caps) {
            wynik.push_str(&tekst[pos..start]);
            wynik.push_str(&zamien(&caps));
            pos = end;
        } else {
            let Some(c) = tekst[start..].chars().next() else {
                break;
            };
            let po = start + c.len_utf8();
            wynik.push_str(&tekst[pos..po]);
            pos = po;
        }
    }
    wynik
}

fn domena_zablokowana(tekst: &str, end: usize) -> bool {
    let mut it = tekst[end..].chars();
    match it.next() {
        None => false,
        Some(c) if slowo(c) => true,
        Some('.') => it.next().is_some_and(slowo),
        _ => false,
    }
}

fn zamien_domeny(tekst: &str) -> String {
    zamien_re_z_filtrem(
        &DOMENY,
        tekst,
        |caps| {
            let end = caps.get(0).map_or(0, |m| m.end());
            !domena_zablokowana(tekst, end)
        },
        |caps| {
            let g1 = caps.get(1).map_or("", |m| m.as_str());
            let g2 = caps.get(2).map_or("", |m| m.as_str());
            let tld = g2.to_lowercase();
            let rozw = tld_wartosc(&tld).unwrap_or(g2);
            format!("{g1} kropka {rozw}")
        },
    )
}

fn lookbehind_rok(tekst: &str, start: usize, z_e: bool) -> bool {
    let b = tekst.as_bytes();
    if !z_e {
        if start < 2 || b[start - 1] != b' ' || !(b[start - 2] == b'w' || b[start - 2] == b'W') {
            return false;
        }
        tekst[..start - 2].chars().next_back().is_none_or(|c| !slowo(c))
    } else {
        if start < 3 || b[start - 1] != b' ' || b[start - 2] != b'e' || !(b[start - 3] == b'w' || b[start - 3] == b'W')
        {
            return false;
        }
        tekst[..start - 3].chars().next_back().is_none_or(|c| !slowo(c))
    }
}

fn alternatywy_po_roku(s: &str, pos: usize) -> bool {
    if pasuje_jednostka_prefix(s, pos) {
        return true;
    }
    if dopasuj_mnoznik(s, pos).is_some() {
        return true;
    }
    let mut it = s[pos..].chars();
    if let Some(c) = it.next() {
        let d = it.next();
        if (c == ',' || c == '.') && d.is_some_and(jest_cyfra) {
            return true;
        }
        if (c == '–' || c == '-') && d.is_some_and(jest_cyfra) {
            return true;
        }
    }
    false
}

fn rok_zablokowany(tekst: &str, end: usize) -> bool {
    if alternatywy_po_roku(tekst, end) {
        return true;
    }
    if let Some(c) = tekst[end..].chars().next()
        && jest_bialy(c)
        && alternatywy_po_roku(tekst, end + c.len_utf8())
    {
        return true;
    }
    false
}

fn zamien_rok_w(tekst: &str, z_e: bool) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        let Some(m) = ROK_W.find_at(tekst, pos) else {
            wynik.push_str(&tekst[pos..]);
            break;
        };
        let start = m.start();
        let end = m.end();
        let ok = lookbehind_rok(tekst, start, z_e) && !rok_zablokowany(tekst, end);
        if ok {
            wynik.push_str(&tekst[pos..start]);
            let year = parsuj_i64_cyfr(m.as_str()).unwrap_or(0);
            wynik.push_str(&rok_wartosc(tekst, start, end, year, ""));
            pos = end;
        } else {
            let Some(c) = tekst[start..].chars().next() else {
                break;
            };
            let po = start + c.len_utf8();
            wynik.push_str(&tekst[pos..po]);
            pos = po;
        }
    }
    wynik
}

fn zamien_godziny_kolona(tekst: &str) -> String {
    zamien_re_z_filtrem(
        &GODZ_KOLON,
        tekst,
        |caps| {
            let Some(m) = caps.get(0) else {
                return false;
            };
            let start = m.start();
            let end = m.end();
            let lewa = tekst[..start]
                .chars()
                .next_back()
                .is_none_or(|c| !jest_cyfra(c) && c != ':');
            let prawa = tekst[end..].chars().next().is_none_or(|c| c != ':');
            lewa && prawa
        },
        |caps| {
            let Some(m) = caps.get(0) else {
                return String::new();
            };
            let h = caps.get(1).and_then(|x| parsuj_i64_cyfr(x.as_str())).unwrap_or(0);
            let mi = caps.get(2).and_then(|x| parsuj_i64_cyfr(x.as_str())).unwrap_or(0);
            godz_wartosc(tekst, m.start(), m.as_str(), None, h, mi)
        },
    )
}

fn ciagi_cyfr(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = None;
    for (i, c) in s.char_indices() {
        if jest_cyfra(c) {
            if start.is_none() {
                start = Some(i);
            }
        } else if let Some(st) = start.take() {
            wynik.push(&s[st..i]);
        }
    }
    if let Some(st) = start {
        wynik.push(&s[st..]);
    }
    wynik
}

fn tel_wartosc(kier: Option<&str>, body: &str) -> String {
    let grupy: Vec<String> = ciagi_cyfr(body).into_iter().map(str::to_owned).collect();
    let grupy: Vec<String> = if grupy.len() == 1 {
        let g = &grupy[0];
        let znaki: Vec<char> = g.chars().collect();
        znaki.chunks(3).map(|ch| ch.iter().collect::<String>()).collect()
    } else {
        grupy
    };
    let mut out = String::new();
    if let Some(k) = kier
        && !k.is_empty()
    {
        let ktrim = system::py_strip(k);
        let cyfry_kier = ktrim.strip_prefix('+').unwrap_or(ktrim);
        if let Ok((ujemna, cyfry)) = parsuj_int_literal(cyfry_kier) {
            out.push_str("plus ");
            out.push_str(&liczebnik_cyfr(&cyfry, ujemna, false, RodzajLiczby::M));
            out.push(' ');
        }
    }
    let czesci: Vec<String> = grupy.iter().map(|g| grupa_cyfr(g)).collect();
    out.push_str(&czesci.join(" "));
    out
}

fn zamien_tel_tel(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if tekst[pos..].starts_with("tel. ") {
            let start = pos + 5;
            let mut end = start;
            let mut liczba = 0;
            while liczba < 9 {
                let Some(c) = tekst[end..].chars().next() else {
                    break;
                };
                if !jest_cyfra(c) {
                    break;
                }
                end += c.len_utf8();
                liczba += 1;
            }
            if liczba == 9 && granica_po_slowie(tekst, end) {
                wynik.push_str("tel. ");
                wynik.push_str(&tel_wartosc(None, &tekst[start..end]));
                pos = end;
                continue;
            }
        }
        let Some(c) = tekst[pos..].chars().next() else {
            break;
        };
        wynik.push(c);
        pos += c.len_utf8();
    }
    wynik
}

fn dopasuj_tys_kropki(s: &str, pos: usize) -> Option<usize> {
    let c0 = s[pos..].chars().next()?;
    if !jest_cyfra(c0) {
        return None;
    }
    if let Some(prev) = s[..pos].chars().next_back()
        && slowo(prev)
    {
        return None;
    }
    let mut p = pos;
    let mut nd = 0;
    while let Some(c) = s[p..].chars().next() {
        if jest_cyfra(c) {
            p += c.len_utf8();
            nd += 1;
        } else {
            break;
        }
    }
    if nd == 0 || nd > 3 {
        return None;
    }
    let mut end = p;
    let mut grupy = 0;
    loop {
        if !s[end..].starts_with('.') {
            break;
        }
        let mut q = end + 1;
        let mut n = 0;
        while let Some(c) = s[q..].chars().next() {
            if jest_cyfra(c) {
                q += c.len_utf8();
                n += 1;
            } else {
                break;
            }
        }
        if n != 3 {
            break;
        }
        end = q;
        grupy += 1;
    }
    if grupy == 0 {
        return None;
    }
    if let Some(next) = s[end..].chars().next()
        && slowo(next)
    {
        return None;
    }
    let mut it = s[end..].chars();
    if let Some('.') = it.next()
        && it.next().is_some_and(jest_cyfra)
    {
        return None;
    }
    Some(end)
}

fn zamien_tys_kropki(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some(end) = dopasuj_tys_kropki(tekst, pos) {
            wynik.push_str(&tekst[pos..end].replace('.', ""));
            pos = end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

fn dopasuj_ulamek_kropki(s: &str, pos: usize) -> Option<(usize, &str, &str)> {
    let c0 = s[pos..].chars().next()?;
    if !jest_cyfra(c0) {
        return None;
    }
    if let Some(prev) = s[..pos].chars().next_back()
        && slowo(prev)
    {
        return None;
    }
    let mut p = pos;
    while let Some(c) = s[p..].chars().next() {
        if jest_cyfra(c) {
            p += c.len_utf8();
        } else {
            break;
        }
    }
    let g1 = &s[pos..p];
    if !s[p..].starts_with('.') {
        return None;
    }
    let p2 = p + 1;
    let mut q = p2;
    let mut n = 0;
    while let Some(c) = s[q..].chars().next() {
        if jest_cyfra(c) {
            q += c.len_utf8();
            n += 1;
        } else {
            break;
        }
    }
    if n == 0 || n > 2 {
        return None;
    }
    let end = q;
    if let Some(next) = s[end..].chars().next()
        && slowo(next)
    {
        return None;
    }
    let mut it = s[end..].chars();
    if let Some('.') = it.next()
        && it.next().is_some_and(jest_cyfra)
    {
        return None;
    }
    Some((end, g1, &s[p2..end]))
}

fn zamien_ulamek_kropki(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some((end, g1, g2)) = dopasuj_ulamek_kropki(tekst, pos) {
            wynik.push_str(g1);
            wynik.push(',');
            wynik.push_str(g2);
            pos = end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

struct DopasowanieZakresu<'a> {
    end: usize,
    a: &'a str,
    b: &'a str,
    mnoznik: Option<&'static str>,
    jednostka: Option<&'static str>,
}

fn dopasuj_zakres(s: &str, pos: usize) -> Option<DopasowanieZakresu<'_>> {
    if let Some(prev) = s[..pos].chars().next_back()
        && (jest_cyfra(prev) || prev == ',' || prev == '.')
    {
        return None;
    }
    let (mut p, a) = dopasuj_liczbe(s, pos)?;
    if let Some(c) = s[p..].chars().next()
        && jest_bialy(c)
    {
        p += c.len_utf8();
    }
    let dash = s[p..].chars().next()?;
    if dash != '–' && dash != '-' {
        return None;
    }
    p += dash.len_utf8();
    if let Some(c) = s[p..].chars().next()
        && jest_bialy(c)
    {
        p += c.len_utf8();
    }
    let (mut p2, b) = dopasuj_liczbe(s, p)?;
    let mut mn = None;
    if let Some(c) = s[p2..].chars().next() {
        if jest_bialy(c) {
            let pw = p2 + c.len_utf8();
            if let Some((end, m)) = dopasuj_mnoznik(s, pw) {
                mn = Some(m);
                p2 = end;
            }
        } else if let Some((end, m)) = dopasuj_mnoznik(s, p2) {
            mn = Some(m);
            p2 = end;
        }
    }
    let mut j = None;
    if let Some(c) = s[p2..].chars().next() {
        if jest_bialy(c) {
            let pw = p2 + c.len_utf8();
            if let Some((end, k)) = dopasuj_jednostke(s, pw) {
                j = Some(k);
                p2 = end;
            }
        } else if let Some((end, k)) = dopasuj_jednostke(s, p2) {
            j = Some(k);
            p2 = end;
        }
    }
    Some(DopasowanieZakresu {
        end: p2,
        a,
        b,
        mnoznik: mn,
        jednostka: j,
    })
}

fn zakres_wartosc(a: &str, b: &str, mn: Option<&str>, j: Option<&str>, m0: &str) -> String {
    if a.chars().count() == 4 && b.chars().count() == 4 && j.is_none() {
        return m0.to_owned();
    }
    let jedn = j.and_then(jednostka);
    let mut zb = kwota(b, mn, None, true);
    if let Some(jf) = jedn {
        let forma = if b.contains(',') && mn.is_none() { jf[3] } else { jf[2] };
        zb.push(' ');
        zb.push_str(forma);
    }
    format!("od {} do {}", kwota(a, None, None, true), zb)
}

fn zamien_zakresy(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some(d) = dopasuj_zakres(tekst, pos) {
            wynik.push_str(&zakres_wartosc(d.a, d.b, d.mnoznik, d.jednostka, &tekst[pos..d.end]));
            pos = d.end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

struct DopasowanieLiczby<'a> {
    start: usize,
    end: usize,
    minus: bool,
    liczba: &'a str,
    mnoznik: Option<&'static str>,
    jednostka: Option<&'static str>,
}

fn dopasuj_liczbe_rx<'a>(s: &'a str, pos: usize) -> Option<DopasowanieLiczby<'a>> {
    if let Some(prev) = s[..pos].chars().next_back()
        && (slowo(prev) || prev == ',' || prev == '.')
    {
        return None;
    }
    let mut p = pos;
    let mut minus = false;
    if s[p..].starts_with('-') {
        minus = true;
        p += 1;
    }
    let (p_num, liczba) = dopasuj_liczbe(s, p)?;
    let mut p_after = p_num;
    let mut mn = None;
    if let Some(c) = s[p_after..].chars().next() {
        if jest_bialy(c) {
            let pw = p_after + c.len_utf8();
            if let Some((end, m)) = dopasuj_mnoznik(s, pw) {
                mn = Some(m);
                p_after = end;
            }
        } else if let Some((end, m)) = dopasuj_mnoznik(s, p_after) {
            mn = Some(m);
            p_after = end;
        }
    }
    let mut j = None;
    if let Some(c) = s[p_after..].chars().next() {
        if jest_bialy(c) {
            let pw = p_after + c.len_utf8();
            if let Some((end, k)) = dopasuj_jednostke(s, pw) {
                j = Some(k);
                p_after = end;
            }
        } else if let Some((end, k)) = dopasuj_jednostke(s, p_after) {
            j = Some(k);
            p_after = end;
        }
    }
    Some(DopasowanieLiczby {
        start: pos,
        end: p_after,
        minus,
        liczba,
        mnoznik: mn,
        jednostka: j,
    })
}

fn liczba_wartosc(tekst: &str, d: &DopasowanieLiczby) -> String {
    let minus = if d.minus { "minus " } else { "" };
    let mut j = d.jednostka;
    let mn = d.mnoznik;
    if j.is_some() && matches!(j, Some("x" | "×" | "m")) && mn.is_some() {
        j = None;
    }
    let bez_comma = !d.liczba.contains(',');
    if bez_comma && mn.is_none() && j.is_none() {
        let dl = d.liczba.chars().count();
        if dl > 1 && d.liczba.starts_with('0') {
            return format!("{minus}{}", cyfry(d.liczba));
        }
        if dl >= 9 {
            let znaki: Vec<char> = d.liczba.chars().collect();
            let czesci: Vec<String> = znaki
                .chunks(3)
                .map(|ch| grupa_cyfr(&ch.iter().collect::<String>()))
                .collect();
            return format!("{minus}{}", czesci.join(" "));
        }
    }
    let przed_slowo = przed(tekst, d.start);
    let dop = PRZYIMKI_D.contains(&przed_slowo.as_str());
    if mn.is_none() && j.is_none() && bez_comma {
        let n = znormalizuj_cyfry(d.liczba);
        let rodzaj = rodzaj_po(&tekst[d.end..]);
        return format!("{minus}{}", liczebnik_dodatnie(&n, dop, rodzaj));
    }
    format!("{minus}{}", kwota(d.liczba, mn, j, dop))
}

fn zamien_liczby(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some(d) = dopasuj_liczbe_rx(tekst, pos) {
            wynik.push_str(&liczba_wartosc(tekst, &d));
            pos = d.end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

fn dopasuj_skrot(s: &str, pos: usize) -> Option<(usize, &'static str)> {
    if let Some(prev) = s[..pos].chars().next_back()
        && (jest_lit(prev) || prev == '.')
    {
        return None;
    }
    for &klucz in SKROTY_KOLEJNOSC.iter() {
        if let Some(end) = dopasuj_ci(s, pos, klucz)
            && s[end..].chars().next().is_none_or(|c| !jest_lit(c))
        {
            return Some((end, klucz));
        }
    }
    None
}

fn skrot_wartosc(tekst: &str, start: usize, end: usize, m0: &str, klucz_wybrany: &'static str) -> String {
    let klucz = m0.to_lowercase();
    let klucz_lookup = if skrot_rozw(&klucz).is_some() {
        klucz.as_str()
    } else {
        klucz_wybrany
    };
    let przyimek = przed(tekst, start);
    let domyslne = skrot_rozw(klucz_lookup)
        .or_else(|| skrot_rozw(klucz_wybrany))
        .unwrap_or("");
    let rozw = skrot_po(klucz_lookup, &przyimek).unwrap_or(domyslne);
    let mut rozw = rozw.to_owned();
    if m0.chars().next().is_some_and(|c| c.is_uppercase()) {
        let mut chars = rozw.chars();
        if let Some(pierwszy) = chars.next() {
            let mut nowy = pierwszy.to_uppercase().collect::<String>();
            nowy.push_str(chars.as_str());
            rozw = nowy;
        }
    }
    if SKROTY_KONCOWE.contains(&klucz_lookup) {
        rozw.push_str(kropka(m0, &tekst[end..]));
    }
    rozw
}

fn zamien_skroty(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some((end, klucz)) = dopasuj_skrot(tekst, pos) {
            wynik.push_str(&skrot_wartosc(tekst, pos, end, &tekst[pos..end], klucz));
            pos = end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

fn lookahead_slowo_ok(s: &str, end: usize) -> bool {
    s[end..].chars().next().is_none_or(|c| !slowo(c))
}

fn dopasuj_koncowke_skrotowca(s: &str, base_end: usize) -> Option<(usize, &str)> {
    let sufiks = if s[base_end..].starts_with('-') {
        let mut p = base_end + 1;
        let mut ma = false;
        while let Some(c) = s[p..].chars().next() {
            if jest_mala_lit(c) {
                p += c.len_utf8();
                ma = true;
            } else {
                break;
            }
        }
        if ma { Some(p) } else { None }
    } else {
        None
    };
    if let Some(suf_end) = sufiks
        && lookahead_slowo_ok(s, suf_end)
    {
        return Some((suf_end, &s[base_end..suf_end]));
    }
    if lookahead_slowo_ok(s, base_end) {
        return Some((base_end, ""));
    }
    None
}

fn dopasuj_skrotowiec(s: &str, pos: usize) -> Option<(usize, &str, &str)> {
    if let Some(prev) = s[..pos].chars().next_back()
        && (slowo(prev) || prev == '-')
    {
        return None;
    }
    for &klucz in SKROTOWCE_KOLEJNOSC.iter() {
        if s[pos..].starts_with(klucz) {
            let base_end = pos + klucz.len();
            if let Some((end, konc)) = dopasuj_koncowke_skrotowca(s, base_end) {
                return Some((end, &s[pos..base_end], konc));
            }
        }
    }
    let c0 = s[pos..].chars().next()?;
    if !jest_duza_lit(c0) {
        return None;
    }
    let mut p = pos + c0.len_utf8();
    let mut last_upper_end = None;
    while let Some(c) = s[p..].chars().next() {
        if jest_duza_lit(c) {
            p += c.len_utf8();
            last_upper_end = Some(p);
        } else if c.is_ascii_digit() {
            p += 1;
        } else {
            break;
        }
    }
    let token_end = last_upper_end?;
    let (end, konc) = dopasuj_koncowke_skrotowca(s, token_end)?;
    Some((end, &s[pos..token_end], konc))
}

fn skrotowiec_wartosc(m0: &str, slowo_tekst: &str, konc: &str, caps_zdanie: bool) -> String {
    let out = if let Some(rozw) = skrotowiec_rozw(slowo_tekst) {
        rozw.to_owned()
    } else if caps_zdanie
        || (slowo_tekst.chars().count() > 4 && slowo_tekst.chars().any(|c| "AEIOUYĄĘÓ".contains(c)) && konc.is_empty())
    {
        return m0.to_lowercase();
    } else {
        literuj(slowo_tekst)
    };
    let mut wynik = out;
    if let Some(reszta) = konc.strip_prefix('-') {
        wynik.push_str(reszta);
    }
    wynik
}

fn zamien_skrotowce(tekst: &str, caps_zdanie: bool) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut pos = 0;
    while pos < tekst.len() {
        if let Some((end, slowo_tekst, konc)) = dopasuj_skrotowiec(tekst, pos) {
            wynik.push_str(&skrotowiec_wartosc(&tekst[pos..end], slowo_tekst, konc, caps_zdanie));
            pos = end;
        } else {
            let Some(c) = tekst[pos..].chars().next() else {
                break;
            };
            wynik.push(c);
            pos += c.len_utf8();
        }
    }
    wynik
}

fn tylko_litery(s: &str) -> String {
    s.chars().filter(|&c| jest_lit(c)).collect()
}

fn caps_zdanie(tekst: &str) -> bool {
    let wielkie: Vec<&str> = WIELKIE.find_iter(tekst).map(|m| m.as_str()).collect();
    let suma: usize = wielkie.iter().map(|w| w.chars().count()).sum();
    let litery = tylko_litery(tekst).chars().count();
    wielkie.len() >= 3 && (suma as f64) > 0.6 * (litery.max(1) as f64)
}

fn normalizuj_wew(t: &str) -> String {
    let mut t: String = t
        .chars()
        .map(|c| {
            if matches!(c, '\u{a0}' | '\u{202f}' | '\u{2009}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    t = t.replace('@', " małpa ");
    t = zamien_domeny(&t);
    t = DATA_ISO
        .replace_all(&t, |caps: &Captures| {
            let rok = caps.get(1).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let mies = caps.get(2).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let dzien = caps.get(3).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            match data(dzien, mies, Some(rok)) {
                Some(s) => s,
                None => caps.get(0).map_or("", |m| m.as_str()).to_owned(),
            }
        })
        .into_owned();
    let tekst_data = t.clone();
    t = DATA_KROPKI
        .replace_all(&tekst_data, |caps: &Captures| {
            let Some(m0) = caps.get(0) else {
                return String::new();
            };
            let d = caps.get(1).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let m = caps.get(2).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let y = caps.get(3).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            if data(d, m, Some(1)).is_none() {
                return m0.as_str().to_owned();
            }
            let mut out = data(d, m, Some(y)).unwrap_or_default();
            out.push_str(kropka(m0.as_str(), &tekst_data[m0.end()..]));
            out
        })
        .into_owned();
    let tekst_data = t.clone();
    t = DATA_MIESIACA
        .replace_all(&tekst_data, |caps: &Captures| {
            let Some(m0) = caps.get(0) else {
                return String::new();
            };
            let dzien = caps.get(1).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let mies = caps.get(2).map_or("", |m| m.as_str());
            let mut out = format!("{} {}", porzadkowy_wew(dzien, Forma::D), mies);
            if let Some(rok) = caps.get(3).and_then(|m| parsuj_i64_cyfr(m.as_str())) {
                out.push_str(&format!(" {} roku", porzadkowy_wew(rok, Forma::D)));
            }
            out.push_str(kropka(m0.as_str(), &tekst_data[m0.end()..]));
            out
        })
        .into_owned();
    let tekst_wiek = t.clone();
    t = WIEK
        .replace_all(&tekst_wiek, |caps: &Captures| {
            let Some(m0) = caps.get(0) else {
                return String::new();
            };
            let roman = caps.get(1).map_or("", |m| m.as_str());
            let Ok(n) = rzymska(roman) else {
                return m0.as_str().to_owned();
            };
            let slowo_tekst = caps.get(2).map_or("", |m| m.as_str());
            wiek_wartosc(&tekst_wiek, m0.start(), m0.end(), n, slowo_tekst)
        })
        .into_owned();
    let tekst_rok = t.clone();
    t = ROK_SUFIKS
        .replace_all(&tekst_rok, |caps: &Captures| {
            let Some(m0) = caps.get(0) else {
                return String::new();
            };
            let year = caps.get(1).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let slowo_tekst = caps.get(2).map_or("", |m| m.as_str());
            rok_wartosc(&tekst_rok, m0.start(), m0.end(), year, slowo_tekst)
        })
        .into_owned();
    t = zamien_rok_w(&t, false);
    t = zamien_rok_w(&t, true);
    let tekst_godz = t.clone();
    t = GODZ_GODZ
        .replace_all(&tekst_godz, |caps: &Captures| {
            let Some(m0) = caps.get(0) else {
                return String::new();
            };
            let prefiks = caps.get(1).map(|m| m.as_str());
            let h = caps.get(2).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            let mi = caps.get(3).and_then(|m| parsuj_i64_cyfr(m.as_str())).unwrap_or(0);
            godz_wartosc(&tekst_godz, m0.start(), m0.as_str(), prefiks, h, mi)
        })
        .into_owned();
    t = zamien_godziny_kolona(&t);
    t = TEL_1
        .replace_all(&t, |caps: &Captures| {
            let kier = caps.get(1).map(|m| m.as_str());
            let body = caps.get(2).map_or("", |m| m.as_str());
            tel_wartosc(kier, body)
        })
        .into_owned();
    t = TEL_2
        .replace_all(&t, |caps: &Captures| {
            let kier = caps.get(1).map(|m| m.as_str());
            let body = caps.get(2).map_or("", |m| m.as_str());
            tel_wartosc(kier, body)
        })
        .into_owned();
    t = zamien_tel_tel(&t);
    t = TYS_SPACJA
        .replace_all(&t, |caps: &Captures| {
            caps.get(0).map_or(String::new(), |m| m.as_str().replace(' ', ""))
        })
        .into_owned();
    t = zamien_tys_kropki(&t);
    t = zamien_ulamek_kropki(&t);
    t = WALUTA
        .replace_all(&t, |caps: &Captures| {
            let symbol = caps.get(1).map_or("", |m| m.as_str());
            let liczba = caps.get(2).map_or("", |m| m.as_str());
            let mnoz = caps.get(3).map_or("", |m| m.as_str());
            if mnoz.is_empty() {
                format!("{liczba} {symbol}")
            } else {
                format!("{liczba} {mnoz} {symbol}")
            }
        })
        .into_owned();
    t = zamien_zakresy(&t);
    t = zamien_liczby(&t);
    t = ZNAK_AMP.replace_all(&t, " i ").into_owned();
    t = ZNAK_PLUS.replace_all(&t, " plus ").into_owned();
    t = ZNAK_ROWNA.replace_all(&t, " równa się ").into_owned();
    t = zamien_skroty(&t);
    let caps = caps_zdanie(&t);
    t = zamien_skrotowce(&t, caps);
    PRZESTRZENIE.replace_all(&t, " ").into_owned()
}

/// Tekst po polsku na tekst do fonemizera: same słowa (poza angielskimi wstawkami w klamrach) i interpunkcja.
pub fn normalizuj(tekst: &str) -> String {
    let mut wynik = String::with_capacity(tekst.len());
    let mut last = 0;
    for m in KLAMRY.find_iter(tekst) {
        wynik.push_str(&normalizuj_wew(&tekst[last..m.start()]));
        wynik.push_str(m.as_str());
        last = m.end();
    }
    wynik.push_str(&normalizuj_wew(&tekst[last..]));
    let wynik = PRZESTRZENIE.replace_all(&wynik, " ").into_owned();
    system::py_strip(&wynik).to_owned()
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn liczebnik_granice_zakresu() {
        assert_eq!(
            liczebnik(1_000_000_000_000_000, false, "m").unwrap(),
            cyfry("1000000000000000")
        );
        assert_eq!(
            liczebnik(-1_000_000_000_000_000, false, "m").unwrap(),
            format!("minus {}", cyfry("1000000000000000"))
        );
        assert_eq!(liczebnik(0, true, "m").unwrap(), "zera");
    }

    #[test]
    fn liczebnik_bledny_rodzaj_tylko_przy_jedynce() {
        let blad = liczebnik(1, false, "x").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat { rodzaj: Rodzaj::BrakKlucza, tekst } if tekst == "x"
        ));
        assert_eq!(liczebnik(2, false, "x").unwrap(), "dwa");
        assert_eq!(liczebnik(2, false, "z").unwrap(), "dwie");
    }

    #[test]
    fn porzadkowy_granice_i_blad_formy() {
        assert_eq!(porzadkowy(0, "m").unwrap(), "zero");
        assert_eq!(porzadkowy(10000, "m").unwrap(), liczebnik(10000, false, "m").unwrap());
        assert_eq!(
            porzadkowy(9999, "d").unwrap(),
            "dziewięć tysięcy dziewięćset dziewięćdziesiątego dziewiątego"
        );
        let blad = porzadkowy(1, "x").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat { rodzaj: Rodzaj::BrakKlucza, tekst } if tekst == "x"
        ));
    }

    #[test]
    fn rzymska_pusta_wartosci_i_blad() {
        assert_eq!(rzymska("").unwrap(), 0);
        assert_eq!(rzymska("MCMXCIV").unwrap(), 1994);
        let blad = rzymska("IQ").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat { rodzaj: Rodzaj::BrakKlucza, tekst } if tekst == "Q"
        ));
    }

    #[test]
    fn grupa_bledy_i_zera() {
        assert_eq!(grupa("").unwrap(), "");
        assert_eq!(grupa("000").unwrap(), "zero zero zero");
        assert_eq!(grupa("-05").unwrap(), "minus pięć");
        let blad = grupa("12a").unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
    }

    #[test]
    fn normalizuj_klamry_i_pusta() {
        assert_eq!(normalizuj(""), "");
        assert_eq!(normalizuj("  {a  b}  "), "{a b}");
        assert_eq!(normalizuj("A  B"), "A B");
        assert_eq!(normalizuj("Dzięki za {feedback}."), "Dzięki za {feedback}.");
    }

    #[test]
    fn normalizuj_granice_dat_i_liczb() {
        assert_eq!(data(32, 13, Some(2026)), None);
        assert_eq!(kropka("itd.", ""), ".");
        assert_eq!(kropka("itd.", " x"), "");
        assert_eq!(normalizuj("W 2026."), "W dwa tysiące dwudziestym szóstym roku.");
        assert_eq!(normalizuj("Od 0 zł."), "Od zera złotych.");
    }

    #[test]
    fn normalizuj_cyfry_unicode() {
        assert_eq!(normalizuj("Zapłacono １２ zł."), "Zapłacono dwanaście złotych.");
        assert_eq!(normalizuj("Mamy ٢ osoby."), "Mamy dwie osoby.");
        assert_eq!(
            normalizuj("Raport z ２０２６-１０-１１."),
            "Raport z jedenastego października dwa tysiące dwudziestego szóstego roku."
        );
        assert_eq!(normalizuj("Od ٥ zł."), "Od pięciu złotych.");
        assert_eq!(normalizuj("{１２} ٣"), "{１２} trzy");
    }
}
