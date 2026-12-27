//! Ekran instalacji i aktualizacji w terminalu: robot Jarva, jedna żywa linia (etap, procent, czas do końca), pod nią
//! gotowe etapy, a na końcu adres panelu albo opis błędu z jednym poleceniem i ścieżką logu.
//!
//! [`Obraz`] to sam stan i napisy, bez terminala. Czyta te same wiersze, które bez terminala idą na wyjście linia po
//! linii (`[###---] 5/20  Hermes`, `[Kod wersji …]`, `BŁĄD…`): `jarvo update` dostaje je od instalatora innej wersji
//! przez potok, więc wiersze są protokołem, a instalacja używa ich tak samo. [`Ekran`] trzyma terminal i wątek, który
//! odświeża żywą linię.
//!
//! Bootstrap (`install.sh`, `install.ps1`) rysuje początek sam i oddaje ekran zmienną `JARVO_EKRAN`:
//! `<start: sekundy od 1970> <pl|en> <24|256> <utf8|ascii> <linie żywej części> <kolumny>`; `JARVO_EKRAN=0` wyłącza ekran.
//! Robot, napis i czasy są w trzech plikach takie same (pilnuje `tests/test_natywne_cli.py`).

mod angielski;

use std::collections::HashMap;
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::File;
use std::io::{self, BufRead, BufReader, IsTerminal, Write};
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, mpsc};
use std::thread::JoinHandle;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jarvo_fundament::sciezki::{LINUX, MACOS, WINDOWS};
use jarvo_fundament::system;

/// Zmienna, którą bootstrap oddaje ekran; `0` = zwykłe wyjście linia po linii.
pub const ZMIENNA: &str = "JARVO_EKRAN";
/// Ile zwykle trwa cała instalacja od wklejenia polecenia (s): lekka i pełna.
pub(crate) const CZAS_LEKKA: u32 = 310;
pub(crate) const CZAS_PELNA: u32 = 460;

/// Najmniejszy terminal z żywą linią i od ilu kolumn rysujemy robota.
const MIN_KOLUMN: usize = 50;
const MIN_WIERSZY: usize = 12;
const KOLUMNY_ROBOTA: usize = 60;
const CO_ILE: Duration = Duration::from_millis(120);

const ROBOT: [&str; 22] = [
    "................kk....",
    "...............kggk...",
    "...............kggk...",
    "...kkkkkkkkkkkkksk....",
    "..kwwwwwwwwwwwwwwwk...",
    ".kwwwwwwwwwwwwwwwwwk..",
    "krwwbbbbbbbbbbbbbwwrk.",
    "rrwwbbbbbbbbbbbbbwwrr.",
    "rrwwbbggbbggbbbbbwwrr.",
    "rrwwbbggbbbbggbbbwwrr.",
    "rrwwbbggbbggbbbbbwwrr.",
    "rrwwbbbbbbbbbbbbbwwrr.",
    "krwwwwwwwwwwwwwwwwsrk.",
    ".kwsssssssssssssssk...",
    "..kkkkrrrbbbrrrkkkk...",
    "...krrrrrbbbrrrrrk....",
    "..krrkrrrbbbrggkrrk...",
    "..kddkrrrbbbrrrkddk...",
    "..kwwkdddbbbdddkwwk...",
    "...kkknnnnnnnnnkkk....",
    "....kwwwrk..krwwwk....",
    "....kkkkkk..kkkkkk....",
];

const ROBOT_RADOSC: [&str; 22] = [
    "..................kk......",
    ".................kggk.....",
    ".................kggk.....",
    ".....kkkkkkkkkkkkksk......",
    ".kk.kwwwwwwwwwwwwwwwk.kk..",
    "kwwkwwwwwwwwwwwwwwwwwkwwk.",
    "kwwkwwbbbbbbbbbbbbbwwkwwk.",
    "krrrwwbbbbbbbbbbbbbwwrrrk.",
    "krrrwwbbbgbbbbbgbbbwwrrrk.",
    ".krrwwbbgbgbbbgbgbbwwrrk..",
    ".krrwwbbbbbbbbbbbbbwwrrk..",
    ".krrwwbbbbbbbbbbbbbwwrrk..",
    ".krrkwwwwwwwwwwwwwwskrrk..",
    "..krrksssssssssssskkrrk...",
    "..krrrkkrrrbbbrrrkkrrrk...",
    "...krrrrrrrbbbrrrrrrrk....",
    "....kkkkrrrbbbrggkkkk.....",
    ".......krrrbbbrrrk........",
    ".......kdddbbbdddk........",
    ".......knnnnnnnnnk........",
    "......kwwwrk..krwwwk......",
    "......kkkkkk..kkkkkk......",
];

/// „JARVO” i świecący piksel pomysłu ze strony (`#` = kolor tekstu terminala).
const NAPIS: [&str; 6] = [
    "..##...##...###...#..#...##....",
    "...#..#..#..#..#..#..#..#..#...",
    "...#..####..###...#..#..#..#...",
    "#..#..#..#..#.#....##...#..#.gg",
    ".##...#..#..#..#...##....##..gg",
    "...............................",
];

const ROBOT_ASCII: [&str; 6] = [
    "   .---------.o   ",
    " [|  |  >     |]  ",
    "  \\-----------/   ",
    "    /|  #  |\\     ",
    "     |_____|      ",
    "     _|   |_      ",
];

const RADOSC_ASCII: [&str; 6] = [
    "   .---------.o   ",
    "\\[|   ^  ^    |]/ ",
    "  \\-----------/   ",
    "     |  #  |      ",
    "     |_____|      ",
    "     _|   |_      ",
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Jezyk {
    Pl,
    En,
}

impl Jezyk {
    /// Język, w którym mówią polecenia tego procesu. Odczyt jest jeden, bo na macOS pyta osobny program.
    pub fn procesu() -> Self {
        static JEZYK: OnceLock<Jezyk> = OnceLock::new();
        *JEZYK.get_or_init(|| Wyglad::z_otoczenia(&|n| std::env::var(n).ok()).jezyk)
    }

    /// Polski tekst programu w tym języku. Czego nie ma w tabeli tłumaczeń, po to angielska wersja odsyła do logu.
    pub fn przetlumacz(self, tekst: &str) -> String {
        match self {
            Jezyk::Pl => tekst.to_owned(),
            Jezyk::En => angielski::przetlumacz(tekst).unwrap_or_else(|| "details: `jarvo logs nadzorca`".to_owned()),
        }
    }

    pub(crate) fn wybierz<T>(self, pl: T, en: T) -> T {
        match self {
            Jezyk::Pl => pl,
            Jezyk::En => en,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tryb {
    Instalacja,
    /// Ponowna instalacja na działającej: sprawdzenie i uzupełnienie braków.
    Naprawa,
    Aktualizacja,
}

/// Co umie terminal i w jakim języku mówi ekran.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Wyglad {
    pub jezyk: Jezyk,
    /// Półbloki i polskie litery; bez nich ASCII.
    pub znaki: bool,
    /// Kolory 24-bitowe; bez nich paleta 256 (Terminal macOS).
    pub pelne_kolory: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Etap {
    Nowosci,
    Pobieranie,
    Miejsce,
    Narzedzia,
    Dodatki,
    Silnik,
    Panel,
    Zespol,
    Start,
    Diagnoza,
}

type Dwa = (&'static str, &'static str);

impl Etap {
    /// Napis w trakcie i po skończeniu: `((pl, en), (pl, en))`.
    fn napisy(self, tryb: Tryb) -> (Dwa, Dwa) {
        match self {
            Etap::Nowosci => (
                ("Sprawdzam, co nowego", "Checking what's new"),
                ("Jest nowa wersja", "New version found"),
            ),
            Etap::Pobieranie if tryb == Tryb::Aktualizacja => (
                ("Pobieram nową wersję", "Downloading the update"),
                ("Nowa wersja pobrana", "Update downloaded"),
            ),
            Etap::Pobieranie => (
                ("Pobieram Jarva", "Downloading Jarvo"),
                ("Jarvo pobrany", "Jarvo downloaded"),
            ),
            Etap::Miejsce => (
                ("Sprawdzam miejsce", "Checking disk space"),
                ("Miejsca na dysku wystarczy", "Enough disk space"),
            ),
            Etap::Narzedzia => (
                ("Rozkładam narzędzia", "Unpacking tools"),
                ("Narzędzia na swoim miejscu", "Tools in place"),
            ),
            Etap::Dodatki => (
                ("Dokładam głos i wzrok", "Adding voice and vision"),
                ("Głos i wzrok gotowe", "Voice and vision ready"),
            ),
            Etap::Silnik => (
                ("Składam silnik rozmów", "Building the chat engine"),
                ("Silnik rozmów złożony", "Chat engine built"),
            ),
            Etap::Panel => (
                ("Urządzam panel", "Setting up the panel"),
                ("Panel urządzony", "Panel set up"),
            ),
            Etap::Zespol => (
                ("Zwołuję zespół", "Gathering the team"),
                ("Zespół w komplecie", "The team is here"),
            ),
            Etap::Start => (
                ("Uruchamiam Jarva", "Starting Jarvo"),
                ("Jarvo działa", "Jarvo is running"),
            ),
            Etap::Diagnoza => (
                ("Sprawdzam nową wersję", "Checking the update"),
                ("Nowa wersja działa", "The update works"),
            ),
        }
    }
}

#[derive(Debug, Clone, Copy)]
enum Wzor {
    /// Krok instalatora: `[###---] 5/20  <nazwa>`.
    Krok(&'static str),
    /// Początek innego wiersza (bez wcięcia).
    Wiersz(&'static str),
    /// Krok spoza listy przed silnikiem rozmów: narzędzia z manifestu.
    Narzedzia,
    /// `Venv …`, `Model …`, Tesseract i narzędzia npm.
    Dodatki,
}

/// Punkt przebiegu: po czym go poznać, ile zwykle trwa (s: lekka instalacja, pełna, aktualizacja albo naprawa) i co widać obok etapu.
#[derive(Debug)]
struct Punkt {
    wzor: Wzor,
    etap: Etap,
    czas: [f64; 3],
    /// Tylko przy nowej wersji Hermesa: aktualizacja i naprawa liczą go dopiero, gdy się pojawi.
    hermes: bool,
    opis: Dwa,
}

const fn p(wzor: Wzor, etap: Etap, czas: [f64; 3], opis: Dwa) -> Punkt {
    Punkt {
        wzor,
        etap,
        czas,
        hermes: false,
        opis,
    }
}

const fn h(wzor: Wzor, etap: Etap, czas: f64, opis: Dwa) -> Punkt {
    Punkt {
        wzor,
        etap,
        czas: [czas; 3],
        hermes: true,
        opis,
    }
}

const fn r(s: f64) -> [f64; 3] {
    [s; 3]
}

const BEZ: Dwa = ("", "");

/// Kolejność przebiegu z czasami z czystych instalacji na 4 vCPU (instalacja 23.12.2026).
static PUNKTY: [Punkt; 43] = {
    use Etap::*;
    use Wzor::{Krok as K, Wiersz as W};
    [
        p(W("Jarvo update:"), Nowosci, [0.0, 0.0, 3.0], BEZ),
        p(W("opcje instalacji:"), Nowosci, [0.0, 0.0, 2.0], BEZ),
        p(W("[Kod wersji "), Pobieranie, [0.0, 0.0, 4.0], BEZ),
        p(W("[Moduł natywny "), Pobieranie, [0.0, 0.0, 5.0], BEZ),
        p(W("[Instalator wersji "), Pobieranie, [0.0, 0.0, 1.0], BEZ),
        p(K("Sprawdzenie komputera"), Miejsce, r(1.0), BEZ),
        p(K("Katalogi"), Miejsce, r(0.0), BEZ),
        p(Wzor::Narzedzia, Narzedzia, [4.0, 70.0, 1.0], BEZ),
        p(Wzor::Dodatki, Dodatki, [0.0, 75.0, 1.0], BEZ),
        p(K("Spis narzędzi"), Silnik, r(0.0), BEZ),
        p(K("Wersja Jarva"), Silnik, r(0.0), BEZ),
        p(K("Hermes"), Silnik, r(1.0), BEZ),
        h(
            W("Hermes: pobieram kod"),
            Silnik,
            20.0,
            ("pobieram kod", "downloading code"),
        ),
        h(
            W("Hermes: checkout"),
            Silnik,
            23.0,
            ("układam pliki", "laying out files"),
        ),
        h(
            W("Hermes: narzędzia i zależności"),
            Silnik,
            42.0,
            ("biblioteki", "libraries"),
        ),
        h(W("Hermes: dodatki"), Silnik, 17.0, ("komunikatory", "messengers")),
        p(K("Front panelu"), Panel, r(1.0), BEZ),
        h(
            W("Hermes: zależności frontu"),
            Panel,
            15.0,
            ("pobieram części", "downloading parts"),
        ),
        h(
            W("Hermes: budowa frontu"),
            Panel,
            31.0,
            ("składam ekrany", "building screens"),
        ),
        p(
            K("Bezpieczne ustawienia Hermesa"),
            Panel,
            r(10.0),
            ("zabezpieczam", "locking it down"),
        ),
        p(K("Klucz API bramy"), Panel, r(0.0), BEZ),
        p(K("Przełączenie wersji"), Panel, [0.0, 0.0, 3.0], BEZ),
        p(K("Programy floty"), Panel, r(0.0), BEZ),
        p(K("Flota"), Zespol, r(0.5), BEZ),
        p(W("Build floty"), Zespol, [3.0, 3.0, 1.0], ("Jarvo", "Jarvo")),
        p(W("✓ jarvo:"), Zespol, [4.0, 4.0, 0.2], ("Sherlock", "Sherlock")),
        p(W("✓ jarvo-sherlock:"), Zespol, [26.0, 26.0, 0.5], ("Web", "Web")),
        p(W("✓ jarvo-web:"), Zespol, [5.0, 5.0, 0.2], ("Studio", "Studio")),
        p(W("✓ jarvo-studio:"), Zespol, [33.0, 33.0, 0.5], ("Wideograf", "Video")),
        p(W("✓ jarvo-wideo:"), Zespol, [1.0, 1.0, 0.1], ("Ads", "Ads")),
        p(W("✓ jarvo-ads:"), Zespol, [0.5, 0.5, 0.1], ("Łowca", "Lead Hunter")),
        p(W("✓ jarvo-lowca:"), Zespol, [6.0, 6.0, 0.2], ("Mobile", "Mobile")),
        p(
            W("Instalacja floty"),
            Zespol,
            [8.0, 8.0, 4.0],
            ("rozdaję biurka", "assigning desks"),
        ),
        p(
            W("▶ Skarbiec wiedzy"),
            Zespol,
            [2.0, 2.0, 1.0],
            ("układam pamięć", "arranging memory"),
        ),
        p(
            W("▶ Wtyczka "),
            Zespol,
            [4.0, 4.0, 1.0],
            ("ostatnie poprawki", "final touches"),
        ),
        p(K("Środowisko procesów"), Start, r(0.0), BEZ),
        p(K("Polecenie jarvo"), Start, r(0.0), BEZ),
        p(K("Autostart"), Start, r(1.0), BEZ),
        p(K("Serwis"), Start, r(1.0), BEZ),
        p(
            K("Panel"),
            Start,
            [31.0, 31.0, 20.0],
            ("czekam na panel", "waiting for the panel"),
        ),
        p(
            W("panel Jarva odpowiada"),
            Start,
            r(4.0),
            ("sprzątam po sobie", "tidying up"),
        ),
        p(W("[Diagnoza nowej wersji]"), Diagnoza, [0.0, 0.0, 4.0], BEZ),
        p(
            W("[Sprzątanie starych wersji]"),
            Diagnoza,
            [0.0, 0.0, 3.0],
            ("sprzątam po sobie", "tidying up"),
        ),
    ]
};

/// Nazwa z wiersza kroku `[###---]  5/20  Nazwa` (nic, gdy to inny wiersz).
fn nazwa_kroku(wiersz: &str) -> Option<&str> {
    let (pasek, reszta) = wiersz.strip_prefix('[')?.split_once("] ")?;
    if pasek.is_empty() || !pasek.bytes().all(|b| matches!(b, b'#' | b'-')) {
        return None;
    }
    let (ulamek, nazwa) = reszta.trim_start().split_once("  ")?;
    let (i, n) = ulamek.split_once('/')?;
    (i.parse::<u32>().is_ok() && n.parse::<u32>().is_ok()).then(|| nazwa.trim())
}

fn dodatek(nazwa: &str) -> bool {
    nazwa.starts_with("Venv ") || nazwa.starts_with("Model ") || matches!(nazwa, "Tesseract" | "Narzędzia npm floty")
}

/// Co widać obok „Dokładam głos i wzrok”: nazwy pakietów mówią coś tylko programiście.
fn opis_dodatku(nazwa: &str) -> Dwa {
    let n = nazwa.to_lowercase();
    if n.contains("ocr") || n.contains("tess") {
        ("czytanie zdjęć", "reading images")
    } else if n.contains("matcha") || n.contains("paradee") || n.contains("narzedzia") {
        ("lektor", "voice")
    } else if n.contains("fonty") {
        ("kroje pisma", "typefaces")
    } else if n.contains("npm") {
        ("strony i wideo", "web and video")
    } else {
        BEZ
    }
}

/// Miejsce wiersza w przebiegu i dopisek do etapu.
fn rozpoznaj(wiersz: &str, jezyk: Jezyk) -> Option<(usize, String)> {
    let w = wiersz.trim();
    let krok = nazwa_kroku(w);
    let wybierz = |d: Dwa| if jezyk == Jezyk::Pl { d.0 } else { d.1 }.to_owned();
    if let Some(i) = PUNKTY.iter().position(|p| match (p.wzor, krok) {
        (Wzor::Krok(n), Some(k)) => n == k,
        (Wzor::Wiersz(n), None) => w.starts_with(n),
        _ => false,
    }) {
        return Some((i, wybierz(PUNKTY[i].opis)));
    }
    let krok = krok?;
    let szukany = |p: &Punkt| matches!(p.wzor, Wzor::Dodatki) == dodatek(krok) && !matches!(p.wzor, Wzor::Krok(_));
    let i = PUNKTY
        .iter()
        .position(|p| matches!(p.wzor, Wzor::Dodatki | Wzor::Narzedzia) && szukany(p))?;
    let opis = if dodatek(krok) {
        wybierz(opis_dodatku(krok))
    } else if jezyk == Jezyk::En {
        krok.replace(" i ", " and ").replace("fonty", "fonts")
    } else {
        krok.to_owned()
    };
    Some((i, opis))
}

/// Dane do ekranu końcowego po udanej instalacji.
#[derive(Debug, Clone, Default)]
pub struct Sukces {
    /// Adres panelu; `None`, gdy instalacja go nie uruchamiała (`--bez-startu`).
    pub panel: Option<String>,
    /// Panel otworzył się w przeglądarce.
    pub otwarty: bool,
    /// Tunel ssh do panelu, gdy instalacja szła przez ssh.
    pub tunel: Option<String>,
    /// Polecenie rozmowy, które działa od razu w tym terminalu (`jarvo` albo pełna ścieżka).
    pub polecenie: Option<String>,
}

/// Stan przebiegu i napisy ekranu. Czas `t` to sekundy od wklejenia polecenia.
#[derive(Debug)]
pub(crate) struct Obraz {
    pub wyglad: Wyglad,
    tryb: Tryb,
    lekka: bool,
    punkt: Option<usize>,
    od: f64,
    opis: String,
    hermes: bool,
    etap: Etap,
    etap_od: f64,
    gotowe: Vec<(Etap, f64)>,
    /// Suma czasów prawdziwych i zwykłych skończonych punktów: tempo tego komputera i łącza.
    tempo: (f64, f64),
    postep: f64,
    powrot: bool,
    blad: Vec<String>,
    zbieram_blad: bool,
    /// Serwis stoi po błędzie: trzeba go włączyć poleceniem.
    stoi: bool,
    ostatni: String,
    nowosci: Vec<String>,
    brak_chrome: bool,
    uwagi: Vec<String>,
}

impl Obraz {
    pub(crate) fn nowy(wyglad: Wyglad, tryb: Tryb, lekka: bool, t: f64) -> Self {
        Obraz {
            wyglad,
            tryb,
            lekka,
            punkt: None,
            od: t,
            opis: String::new(),
            hermes: tryb == Tryb::Instalacja,
            etap: if tryb == Tryb::Aktualizacja {
                Etap::Nowosci
            } else {
                Etap::Pobieranie
            },
            etap_od: 0.0,
            gotowe: Vec::new(),
            tempo: (0.0, 0.0),
            postep: 0.0,
            powrot: false,
            blad: Vec::new(),
            zbieram_blad: false,
            stoi: false,
            ostatni: String::new(),
            nowosci: Vec::new(),
            brak_chrome: false,
            uwagi: Vec::new(),
        }
    }

    fn t(&self, d: Dwa) -> &'static str {
        if self.wyglad.jezyk == Jezyk::Pl { d.0 } else { d.1 }
    }

    /// Powód albo uwaga instalatora w języku ekranu; `None` = znamy to tylko po polsku, a ekran mówi po angielsku.
    fn po_ludzku(&self, tekst: &str) -> Option<String> {
        match self.wyglad.jezyk {
            Jezyk::Pl => Some(tekst.to_owned()),
            Jezyk::En => angielski::przetlumacz(tekst),
        }
    }

    /// Kolumna czasów tego przebiegu.
    fn plan(&self) -> usize {
        match (self.tryb, self.lekka) {
            (Tryb::Aktualizacja | Tryb::Naprawa, _) => 2,
            (_, true) => 0,
            (_, false) => 1,
        }
    }

    fn czas(&self, i: usize) -> f64 {
        let p = &PUNKTY[i];
        if p.hermes && !self.hermes {
            0.0
        } else {
            p.czas[self.plan()]
        }
    }

    /// Wiersz postępu (także wieloliniowy): etap, błąd, uwaga albo szczegół.
    pub(crate) fn wiersz(&mut self, tekst: &str, t: f64) {
        for w in tekst.lines() {
            self.jeden_wiersz(w, t);
        }
        if !tekst.starts_with(' ') && !tekst.trim().is_empty() {
            self.ostatni = tekst.to_owned();
        }
    }

    fn jeden_wiersz(&mut self, w: &str, t: f64) {
        let tresc = w.trim();
        if tresc.is_empty() {
            return;
        }
        if tresc.starts_with("Serwis Jarva stoi") {
            self.stoi = true;
        }
        let w_kroku = |x: &str| x.starts_with("BŁĄD w kroku");
        if (w_kroku(tresc) && !self.blad.first().is_some_and(|b| w_kroku(b)))
            || (tresc.starts_with("BŁĄD") && self.blad.is_empty())
        {
            // błąd kroku kończy instalację, więc zastępuje wcześniejsze wypisy programów
            self.blad.clear();
            self.zbieram_blad = true;
        } else if tresc.starts_with("Instalację można")
            || tresc.starts_with("Serwis Jarva stoi")
            || rozpoznaj(w, self.wyglad.jezyk).is_some()
        {
            self.zbieram_blad = false;
        }
        if self.zbieram_blad {
            if self.blad.len() < 12 {
                self.blad.push(tresc.to_owned());
            }
            return;
        }
        if tresc.starts_with("Lekka instalacja") {
            self.lekka = true;
        } else if let Some(uwaga) = tresc.strip_prefix("Uwaga: ") {
            if uwaga.starts_with("Brak Google Chrome") {
                self.brak_chrome = true;
            } else {
                self.uwagi.push(uwaga.to_owned());
            }
        } else if tresc.starts_with("[Powrót do wersji") {
            self.powrot = true;
        } else if self.tryb == Tryb::Aktualizacja
            && self.punkt == Some(0)
            && let Some((sha, temat)) = w.strip_prefix("      ").and_then(|x| x.split_once(' '))
            && sha.len() >= 7
            && sha.bytes().all(|b| b.is_ascii_hexdigit())
        {
            self.nowosci.push(temat.to_owned());
        }
        if !self.powrot
            && let Some((i, opis)) = rozpoznaj(w, self.wyglad.jezyk)
        {
            self.przejdz(i, opis, t);
        }
    }

    fn przejdz(&mut self, i: usize, opis: String, t: f64) {
        match self.punkt {
            Some(p) if i < p => return,
            Some(p) if i == p => {
                self.opis = opis;
                return;
            }
            Some(p) => {
                let (bylo, zwykle) = (t - self.od, self.czas(p));
                if zwykle >= 2.0 && bylo >= 0.2 * zwykle {
                    self.tempo.0 += bylo;
                    self.tempo.1 += zwykle;
                }
            }
            None => {}
        }
        let punkt = &PUNKTY[i];
        self.hermes |= punkt.hermes;
        if punkt.etap != self.etap {
            self.zamknij_etap(t);
            self.etap = punkt.etap;
        }
        self.punkt = Some(i);
        self.od = t;
        self.opis = opis;
    }

    fn zamknij_etap(&mut self, t: f64) {
        self.gotowe.push((self.etap, t - self.etap_od));
        self.etap_od = t;
    }

    /// Ile sekund zostało: reszta tego punktu i następne, w tempie tego komputera.
    fn zostalo(&self, t: f64) -> f64 {
        let (mut bylo, mut zwykle) = self.tempo;
        let tu = (t - self.od).max(0.0);
        let ten = self.punkt.map_or(1.0, |p| self.czas(p));
        if tu > ten && ten > 0.0 {
            bylo += tu;
            zwykle += ten;
        }
        // 90 s zwykłego tempa na start: pojedynczy szybki albo wolny punkt nie przestawia zegara
        let tempo = ((bylo + 90.0) / (zwykle + 90.0)).clamp(0.2, 20.0);
        let ten = ten * tempo;
        let reszta = if tu <= 0.85 * ten {
            ten - tu
        } else {
            (ten - tu).max(0.15 * ten * (0.85 * ten / tu.max(1e-3)))
        };
        let dalej: f64 = (self.punkt.map_or(0, |p| p + 1)..PUNKTY.len())
            .map(|i| self.czas(i))
            .sum();
        reszta + dalej * tempo
    }

    /// Postęp 0–99 %: część czasu, która minęła. Nigdy się nie cofa.
    fn procent(&mut self, t: f64) -> u32 {
        self.postep = self.postep.max(t / (t + self.zostalo(t)).max(1e-3)).min(0.99);
        (self.postep * 100.0) as u32
    }

    fn opis_reszty(&self, s: f64) -> String {
        let pl = self.wyglad.jezyk == Jezyk::Pl;
        match s {
            s if s >= 90.0 => format!("{} {} min", if pl { "ok." } else { "about" }, (s / 60.0).round() as u32),
            s if s >= 50.0 => if pl { "ok. minuty" } else { "about a minute" }.to_owned(),
            s if s >= 10.0 => format!(
                "{} {} s",
                if pl { "ok." } else { "about" },
                (s / 10.0).ceil() as u32 * 10
            ),
            _ => if pl { "już chwila" } else { "almost there" }.to_owned(),
        }
    }

    /// Żywa część ekranu: linia postępu, a pod nią gotowe etapy.
    pub(crate) fn region(&mut self, t: f64, kolumny: usize, wiersze: usize) -> Vec<String> {
        let w = self.wyglad;
        let prawa = kolumny.saturating_sub(2).min(96);
        let mut wynik = Vec::new();
        if self.powrot {
            let tekst = self.t(("Wracam do poprzedniej wersji", "Going back to the previous version"));
            wynik.push(format!(
                "  {} {}",
                w.barwa('r', if w.znaki { "■" } else { "*" }),
                w.tekst(tekst)
            ));
        } else {
            let procent = self.procent(t);
            let szer = match kolumny {
                0..70 => 10,
                70..100 => 18,
                _ => 26,
            };
            let reszta = self.opis_reszty(self.zostalo(t));
            let mut tekst = self.t(self.etap.napisy(self.tryb).0).to_owned();
            let miejsce = prawa.saturating_sub(2 + szer + 2 + 4 + 2 + 2 + reszta.chars().count());
            if !self.opis.is_empty() && tekst.chars().count() + 2 + self.opis.chars().count() <= miejsce {
                tekst = format!("{tekst}: {}", self.opis);
            }
            let tekst = przytnij(&tekst, miejsce);
            wynik.push(format!(
                "  {}  {procent:>3}%  {}{}  {}",
                w.pasek(procent, szer, ((t * 2.0) as u64).is_multiple_of(2)),
                w.tekst(&tekst),
                " ".repeat(miejsce - tekst.chars().count()),
                w.szary(&reszta)
            ));
        }
        let gotowe = self.gotowe_etapy(wiersze);
        if !gotowe.is_empty() {
            wynik.push(String::new());
            wynik.extend(gotowe);
        }
        wynik
    }

    /// Lista skończonych etapów z czasami (najnowsze, które się mieszczą).
    fn gotowe_etapy(&self, wiersze: usize) -> Vec<String> {
        let w = self.wyglad;
        let mut wynik = Vec::new();
        let ile = self.gotowe.len().min(wiersze.saturating_sub(4));
        for (etap, trwal) in &self.gotowe[self.gotowe.len() - ile..] {
            let nazwa = self.t(etap.napisy(self.tryb).1);
            wynik.push(format!(
                "  {} {}{}{}",
                w.barwa('g', if w.znaki { "■" } else { "+" }),
                w.tekst(nazwa),
                " ".repeat(30usize.saturating_sub(nazwa.chars().count())),
                w.szary(&czas_trwania(*trwal))
            ));
        }
        wynik
    }

    /// Robot, napis i zdanie na początek.
    pub(crate) fn naglowek(&self, kolumny: usize, przegladarka: bool) -> Vec<String> {
        let pl = self.wyglad.jezyk == Jezyk::Pl;
        let minuty = (if self.lekka { CZAS_LEKKA } else { CZAS_PELNA } + 30) / 60;
        let zdania = match (self.tryb, pl) {
            (Tryb::Instalacja, true) => [
                "Wprowadzam się na Twój komputer.".to_owned(),
                if przegladarka {
                    format!("Za około {minuty} minut otworzę panel.")
                } else {
                    format!("Za około {minuty} minut będę gotowy.")
                },
            ],
            (Tryb::Instalacja, false) => [
                "I'm moving into your computer.".to_owned(),
                if przegladarka {
                    format!("Panel opens in {minuty} minutes or so.")
                } else {
                    format!("I'll be ready in {minuty} min or so.")
                },
            ],
            (Tryb::Naprawa, true) => [
                "Sprawdzam tę instalację".to_owned(),
                "i dokładam, czego brakuje.".to_owned(),
            ],
            (Tryb::Naprawa, false) => [
                "Checking this installation".to_owned(),
                "and adding what's missing.".to_owned(),
            ],
            (Tryb::Aktualizacja, true) => [
                "Szukam nowej wersji.".to_owned(),
                "Rozmowy i ustawienia zostają.".to_owned(),
            ],
            (Tryb::Aktualizacja, false) => [
                "Looking for a new version.".to_owned(),
                "Chats and settings stay put.".to_owned(),
            ],
        };
        self.wyglad.obok_robota(false, kolumny, true, &zdania)
    }

    /// Ekran końcowy po udanej instalacji: ostatni etap gotowy, robot się cieszy, adres i co dalej.
    pub(crate) fn sukces(&mut self, t: f64, s: &Sukces, log: &str, kolumny: usize, wiersze: usize) -> Vec<String> {
        self.zamknij_etap(t);
        let w = self.wyglad;
        let mut wynik = self.gotowe_etapy(wiersze);
        let mut tekst = vec![
            w.gruby(self.t(("Jarvo jest gotowy.", "Jarvo is ready."))),
            w.szary(&match self.tryb {
                Tryb::Instalacja => format!("{} {}.", self.t(("Instalacja trwała", "Installed in")), czas_trwania(t)),
                _ => format!("{} {}.", self.t(("Trwało to", "It took")), czas_trwania(t)),
            }),
            String::new(),
        ];
        if let Some(panel) = &s.panel {
            tekst.push(format!("\x1b[1;4m{panel}\x1b[0m"));
            tekst.push(w.tekst(if s.otwarty {
                self.t((
                    "Panel otworzył się w przeglądarce.",
                    "The panel is open in your browser.",
                ))
            } else if s.tunel.is_some() {
                self.t(("To adres na tym serwerze.", "This address is on the server."))
            } else {
                self.t(("Otwórz ten adres w przeglądarce.", "Open it in your browser."))
            }));
            tekst.push(String::new());
            tekst.push(w.tekst(self.t((
                "Powiedz mi, kim jesteś i co robisz.",
                "Tell me who you are and what you do.",
            ))));
        } else {
            tekst.push(w.tekst(self.t(("Włączysz go poleceniem: jarvo up", "Start it with: jarvo up"))));
        }
        wynik.extend(w.obok_robota(true, kolumny, false, &tekst));
        if let Some(tunel) = &s.tunel {
            wynik.push(format!(
                "  {}",
                w.tekst(self.t((
                    "Panel na swoim komputerze: uruchom tam to polecenie i otwórz adres wyżej.",
                    "To see the panel on your own computer, run this there and open the address above."
                )))
            ));
            wynik.push(format!("  {}", w.gruby(tunel)));
        }
        if let Some(polecenie) = &s.polecenie {
            let gdzie = self.t(("Rozmowa w terminalu:", "Chat in the terminal:"));
            wynik.push(format!("  {} {}", w.szary(gdzie), w.gruby(polecenie)));
        }
        if self.brak_chrome {
            let rada = self.t((
                "Dodaj Google Chrome, a wejdę też na strony: google.com/chrome",
                "Add Google Chrome and I can use websites: google.com/chrome",
            ));
            wynik.extend(
                zawin(rada, kolumny.saturating_sub(3))
                    .iter()
                    .map(|x| format!("  {}", w.szary(x))),
            );
        }
        // treść uwagi od razu, bez szukania jej w dzienniku; przy wielu dwie pierwsze, a reszta zostaje w pliku
        for uwaga in self.uwagi.iter().take(2) {
            let uwaga = self
                .po_ludzku(uwaga)
                .unwrap_or_else(|| format!("one more thing to check, described in {log}"));
            wynik.extend(
                zawin(
                    &format!("{} {uwaga}", self.t(("Uwaga:", "Note:"))),
                    kolumny.saturating_sub(3),
                )
                .iter()
                .map(|x| format!("  {}", w.szary(x))),
            );
        }
        if self.uwagi.len() > 2 {
            let reszta = format!("{} {log}", self.t(("Pozostałe uwagi:", "More notes:")));
            wynik.push(format!("  {}", w.szary(&reszta)));
        }
        wynik.push(String::new());
        wynik
    }

    /// Ekran końcowy udanej aktualizacji.
    fn aktualne(&mut self, t: f64, kolumny: usize, wiersze: usize) -> Vec<String> {
        let w = self.wyglad;
        let nowa = self.ostatni.strip_prefix("Gotowe: Jarvo ").map(str::to_owned);
        let mut wynik = Vec::new();
        if let Some(nowa) = nowa {
            self.zamknij_etap(t);
            wynik = self.gotowe_etapy(wiersze);
            let (wersja, byla) = nowa
                .trim_end_matches(").")
                .split_once(" (było ")
                .unwrap_or((nowa.as_str(), ""));
            let mut tekst = vec![
                w.gruby(self.t(("Mam nową wersję.", "I'm on the new version."))),
                w.szary(&format!(
                    "{wersja}, {} {byla}. {} {}.",
                    self.t(("było", "was")),
                    self.t(("Trwało to", "It took")),
                    czas_trwania(t)
                )),
            ];
            // tematy zmian są po polsku, więc po angielsku zostaje sama nowa wersja
            if !self.nowosci.is_empty() && w.jezyk == Jezyk::Pl {
                tekst.push(String::new());
                tekst.push(w.tekst("Co nowego:"));
                let szer = kolumny.saturating_sub(if kolumny >= 72 { 34 } else { 4 }).min(66);
                tekst.extend(
                    self.nowosci
                        .iter()
                        .take(3)
                        .map(|n| w.szary(&przytnij(&format!("- {n}"), szer))),
                );
            }
            wynik.extend(w.obok_robota(true, kolumny, false, &tekst));
        } else {
            wynik.push(format!(
                "  {} {} {}",
                w.barwa('g', if w.znaki { "■" } else { "+" }),
                w.gruby(self.t(("Masz najnowszą wersję.", "You have the latest version."))),
                w.szary(self.t(("Nic nie trzeba robić.", "Nothing to do.")))
            ));
            wynik.push(String::new());
        }
        wynik
    }

    /// Ekran błędu: co się stało, co zrobić (jedno polecenie) i gdzie jest log.
    pub(crate) fn niepowodzenie(&mut self, polecenie: &str, log: &str, kolumny: usize, wiersze: usize) -> Vec<String> {
        let w = self.wyglad;
        let pl = w.jezyk == Jezyk::Pl;
        let szer = kolumny.saturating_sub(6).min(90);
        let mut wynik = self.gotowe_etapy(wiersze);
        let tresc = self.blad.join("\n");
        let tresc = if tresc.is_empty() { self.ostatni.clone() } else { tresc };
        let b = Opis::z(&tresc, self, polecenie);
        wynik.push(String::new());
        wynik.push(format!(
            "  {} {}",
            w.barwa('r', if w.znaki { "■" } else { "!" }),
            w.gruby(&b.naglowek)
        ));
        for akapit in &b.akapity {
            wynik.extend(zawin(akapit, szer).iter().map(|x| format!("    {}", w.tekst(x))));
        }
        for x in b.szczegoly.iter().flat_map(|x| zawin(x, szer)).take(5) {
            wynik.push(format!("    {}", w.szary(&x)));
        }
        if self.tryb == Tryb::Aktualizacja && !b.wlasne {
            let dalej = if self.ostatni.contains("Działa dalej") || self.ostatni.contains("wróciła poprzednia") {
                self.t((
                    "Poprzednia wersja działa dalej, nic nie zginęło.",
                    "The previous version keeps running, nothing is lost.",
                ))
            } else {
                self.t(("Stan Jarva pokaże: jarvo doctor", "To see its state: jarvo doctor"))
            };
            wynik.push(format!("    {}", w.tekst(dalej)));
        }
        wynik.push(String::new());
        wynik.push(format!("    {}", w.tekst(&b.rada)));
        // polecenia nie zawijamy: ma się dać skopiować w całości
        wynik.push(format!("      {}", w.gruby(&b.polecenie)));
        // po nieudanej aktualizacji poprzednia wersja wstaje sama
        if self.stoi && self.tryb != Tryb::Aktualizacja {
            wynik.push(format!(
                "    {} {}",
                w.tekst(self.t(("Jarvo teraz stoi. Włączysz go:", "Jarvo is stopped. Start it with:"))),
                w.gruby("jarvo up")
            ));
        }
        wynik.push(String::new());
        wynik.push(format!(
            "    {}",
            w.szary(&format!("{} {log}", if pl { "Szczegóły:" } else { "Details:" }))
        ));
        wynik.push(String::new());
        wynik
    }
}

/// Błąd po ludzku.
struct Opis {
    naglowek: String,
    akapity: Vec<String>,
    /// Surowy komunikat (szaro), gdy sam nagłówek nie mówi wszystkiego.
    szczegoly: Vec<String>,
    rada: String,
    polecenie: String,
    /// To nie awaria, tylko odmowa z powodem: bez zdania o poprzedniej wersji.
    wlasne: bool,
}

fn miedzy<'a>(tekst: &'a str, od: &str, przed: &str) -> Option<&'a str> {
    let (_, reszta) = tekst.split_once(od)?;
    reszta.split_once(przed).map(|(x, _)| x)
}

fn liczba(tekst: &str) -> Option<f64> {
    tekst.trim().replace(',', ".").parse().ok()
}

impl Opis {
    fn z(tresc: &str, o: &Obraz, ponow: &str) -> Opis {
        let pl = o.wyglad.jezyk == Jezyk::Pl;
        let jeszcze_raz = o
            .t((
                "Potem uruchom jeszcze raz (gotowe części zostają):",
                "Then run it again (finished parts are kept):",
            ))
            .to_owned();
        if tresc.starts_with("Na tablicy pracuje agent") {
            return Opis {
                naglowek: o.t(("Agent jeszcze pracuje.", "An agent is still working.")).to_owned(),
                akapity: vec![
                    o.t((
                        "Aktualizacja włącza Jarva od nowa i przerwałaby to zadanie.",
                        "The update restarts Jarvo and would interrupt that task.",
                    ))
                    .to_owned(),
                ],
                szczegoly: Vec::new(),
                rada: o.t(("Zaktualizuj, gdy skończy:", "Update once it's done:")).to_owned(),
                polecenie: "jarvo update --po-kartach".to_owned(),
                wlasne: true,
            };
        }
        if let (Some(wolne), Some(potrzeba)) = (
            miedzy(tresc, " jest ", " GB wolnego miejsca, a "),
            miedzy(tresc, " potrzebuje na nim ok. ", " GB"),
        ) {
            let inny = miedzy(tresc, "Wystarczy miejsca na: ", ". Zainstaluj");
            let tam = tresc
                .lines()
                .map(str::trim)
                .find(|w| w.contains("JARVO_ROOT") && (w.contains("install.sh") || w.contains("install.ps1")));
            let brakuje = liczba(potrzeba)
                .zip(liczba(wolne))
                .map(|(p, w)| ((p - w).max(0.0) * 10.0).ceil() / 10.0);
            let (rada, polecenie) = match (inny, tam) {
                (Some(inny), Some(tam)) => (
                    if pl {
                        format!("Miejsca wystarczy na: {inny}. Zainstaluj tam:")
                    } else {
                        "Another disk has enough space. Install there:".to_owned()
                    },
                    tam.to_owned(),
                ),
                _ => (
                    match brakuje.map(|b| b.to_string()) {
                        Some(b) if pl => {
                            format!("Zwolnij co najmniej {} GB i uruchom jeszcze raz:", b.replace('.', ","))
                        }
                        Some(b) => format!("Free up at least {b} GB and run it again:"),
                        None => jeszcze_raz,
                    },
                    ponow.to_owned(),
                ),
            };
            let stan = o.t(if o.tryb == Tryb::Instalacja {
                ("Niczego jeszcze nie zainstalowałem.", "Nothing is installed yet.")
            } else {
                (
                    "Działająca wersja zostaje bez zmian.",
                    "The running version stays as it is.",
                )
            });
            return Opis {
                naglowek: o.t(("Za mało miejsca na dysku.", "Not enough disk space.")).to_owned(),
                akapity: vec![if pl {
                    format!("Wolne jest {wolne} GB, a potrzeba około {potrzeba} GB. {stan}")
                } else {
                    format!(
                        "{} GB is free and about {} GB is needed. {stan}",
                        wolne.replace(',', "."),
                        potrzeba.replace(',', ".")
                    )
                }],
                szczegoly: Vec::new(),
                rada,
                polecenie,
                wlasne: true,
            };
        }
        let surowe = tresc
            .split_once("”: ")
            .filter(|_| tresc.starts_with("BŁĄD w kroku"))
            .map_or_else(|| tresc.strip_prefix("BŁĄD: ").unwrap_or(tresc), |(_, r)| r);
        let male = surowe.to_lowercase();
        let siec = [
            "sieć",
            "sieci",
            "połączeni",
            "connection",
            "timed out",
            "could not resolve",
            "nie udało się pobrać",
            "dns",
        ]
        .iter()
        .any(|x| male.contains(x));
        let powod = o
            .po_ludzku(surowe)
            .unwrap_or_else(|| "The exact reason is in the log, in Polish.".to_owned());
        let szczegoly = powod.lines().map(str::to_owned).collect();
        if siec {
            return Opis {
                naglowek: o.t(("Nie udało się pobrać plików.", "The download failed.")).to_owned(),
                akapity: Vec::new(),
                szczegoly,
                rada: o
                    .t((
                        "Sprawdź internet i uruchom jeszcze raz (pobrane części zostają):",
                        "Check your connection and run it again (finished parts are kept):",
                    ))
                    .to_owned(),
                polecenie: ponow.to_owned(),
                wlasne: false,
            };
        }
        let etap = o.t(o.etap.napisy(o.tryb).0);
        Opis {
            naglowek: if pl {
                format!("Nie udał się etap „{etap}”.")
            } else {
                format!("This step failed: {etap}.")
            },
            akapity: Vec::new(),
            szczegoly,
            rada: o
                .t((
                    "Uruchom jeszcze raz (gotowe części zostają):",
                    "Run it again (finished parts are kept):",
                ))
                .to_owned(),
            polecenie: ponow.to_owned(),
            wlasne: false,
        }
    }
}

/// `4 min 52 s`, `52 s`; krócej niż sekunda: nic.
fn czas_trwania(s: f64) -> String {
    match s.round() as u64 {
        0 => String::new(),
        s @ 1..60 => format!("{s} s"),
        s if s % 60 == 0 => format!("{} min", s / 60),
        s => format!("{} min {} s", s / 60, s % 60),
    }
}

fn przytnij(s: &str, ile: usize) -> String {
    if s.chars().count() <= ile {
        return s.to_owned();
    }
    let mut w: String = s.chars().take(ile.saturating_sub(1)).collect();
    w.push('…');
    w
}

/// Zawijanie po słowach; dłuższe słowo (adres, ścieżka) zostaje w całości w swoim wierszu.
fn zawin(tekst: &str, ile: usize) -> Vec<String> {
    let mut wynik: Vec<String> = Vec::new();
    for slowo in tekst.split_whitespace() {
        match wynik.last_mut() {
            Some(w) if w.chars().count() + 1 + slowo.chars().count() <= ile => {
                w.push(' ');
                w.push_str(slowo);
            }
            _ => wynik.push(slowo.to_owned()),
        }
    }
    wynik
}

/// Polskie litery i znaki spoza ASCII na zamienniki czytelne w konsoli bez UTF-8.
fn na_ascii(s: &str) -> String {
    let mut w = String::with_capacity(s.len());
    for z in s.chars() {
        w.push(match z {
            'ą' => 'a',
            'ć' => 'c',
            'ę' => 'e',
            'ł' => 'l',
            'ń' => 'n',
            'ó' => 'o',
            'ś' => 's',
            'ź' | 'ż' => 'z',
            'Ą' => 'A',
            'Ć' => 'C',
            'Ę' => 'E',
            'Ł' => 'L',
            'Ń' => 'N',
            'Ó' => 'O',
            'Ś' => 'S',
            'Ź' | 'Ż' => 'Z',
            '„' | '”' => '"',
            '…' => '.',
            z if z.is_ascii() => z,
            _ => '?',
        });
    }
    w
}

impl Wyglad {
    fn sgr(self, k: char, tlo: bool) -> String {
        let (r, g, b, paleta) = match k {
            'k' => (0x23, 0x2B, 0x3B, 235),
            'w' => (0xF2, 0xF1, 0xE8, 255),
            's' => (0xC9, 0xC5, 0xB6, 250),
            'r' => (0xD4, 0x21, 0x3D, 160),
            'd' => (0x98, 0x16, 0x2C, 88),
            'b' => (0x0E, 0x12, 0x1A, 233),
            'g' => (0xB8, 0xFF, 0x3D, 155),
            'n' => (0x52, 0x5C, 0x72, 60),
            _ => return if tlo { "49" } else { "39" }.to_owned(),
        };
        let rodzaj = if tlo { 48 } else { 38 };
        if self.pelne_kolory {
            format!("{rodzaj};2;{r};{g};{b}")
        } else {
            format!("{rodzaj};5;{paleta}")
        }
    }

    fn tekst(self, s: &str) -> String {
        if self.znaki { s.to_owned() } else { na_ascii(s) }
    }

    fn barwa(self, k: char, s: &str) -> String {
        format!("\x1b[{}m{}\x1b[0m", self.sgr(k, false), self.tekst(s))
    }

    fn szary(self, s: &str) -> String {
        if s.is_empty() {
            String::new()
        } else {
            format!("\x1b[38;5;245m{}\x1b[0m", self.tekst(s))
        }
    }

    fn gruby(self, s: &str) -> String {
        format!("\x1b[1m{}\x1b[0m", self.tekst(s))
    }

    /// Pasek postępu: karmazyn, na końcu świecący piksel, reszta ciemna.
    fn pasek(self, procent: u32, szer: usize, jasno: bool) -> String {
        let szer = if self.znaki { szer } else { szer - 2 };
        let pelne = (procent as usize * szer / 100).min(szer - 1);
        let reszta = szer - pelne - 1;
        if !self.znaki {
            let glowa = if jasno { ">" } else { "-" };
            return format!("[{}{glowa}{}]", "#".repeat(pelne), "-".repeat(reszta));
        }
        let piksel = if jasno {
            self.sgr('g', false)
        } else {
            "38;5;107".to_owned()
        };
        format!(
            "\x1b[{}m{}\x1b[{piksel}m▄\x1b[38;5;240m{}\x1b[0m",
            self.sgr('r', false),
            "▄".repeat(pelne),
            "▄".repeat(reszta)
        )
    }

    /// Dwa wiersze pikseli w jednym wierszu znaków.
    fn piksele(self, gora: &str, dol: &str) -> String {
        let mut w = String::new();
        let mut teraz = String::new();
        for (g, d) in gora.chars().zip(dol.chars()) {
            let (znak, styl) = match (g, d) {
                ('.', '.') => (' ', String::new()),
                (g, '.') => ('▀', self.sgr(g, false)),
                ('.', d) => ('▄', self.sgr(d, false)),
                (g, d) if g == d => ('█', self.sgr(g, false)),
                (g, d) => ('▀', format!("{};{}", self.sgr(g, false), self.sgr(d, true))),
            };
            if styl != teraz {
                w.push_str("\x1b[0m");
                if !styl.is_empty() {
                    w.push_str(&format!("\x1b[{styl}m"));
                }
                teraz = styl;
            }
            w.push(znak);
        }
        if !teraz.is_empty() {
            w.push_str("\x1b[0m");
        }
        w
    }

    /// Robot, a obok niego (na wąskim terminalu pod nim albo zamiast niego) napis „JARVO” i tekst.
    fn obok_robota(self, radosc: bool, kolumny: usize, napis: bool, tekst: &[String]) -> Vec<String> {
        let obraz: Vec<String> = match (self.znaki, radosc) {
            (true, false) => ROBOT.chunks(2).map(|p| self.piksele(p[0], p[1])).collect(),
            (true, true) => ROBOT_RADOSC.chunks(2).map(|p| self.piksele(p[0], p[1])).collect(),
            (false, false) => ROBOT_ASCII.iter().map(|x| (*x).to_owned()).collect(),
            (false, true) => RADOSC_ASCII.iter().map(|x| (*x).to_owned()).collect(),
        };
        let mut obok: Vec<String> = Vec::new();
        if napis {
            if self.znaki {
                obok.extend(NAPIS.chunks(2).map(|p| self.piksele(p[0], p[1])));
            } else {
                obok.push("J A R V O".to_owned());
            }
            obok.push(String::new());
        }
        obok.extend(tekst.iter().map(|x| self.tekst(x)));
        let mut wynik = vec![String::new()];
        if kolumny < if radosc { 72 } else { KOLUMNY_ROBOTA } {
            if radosc && kolumny >= KOLUMNY_ROBOTA / 2 {
                wynik.extend(obraz.iter().map(|x| format!("  {x}")));
                wynik.push(String::new());
            }
            wynik.extend(obok.iter().map(|x| format!("  {x}")));
        } else {
            let gora = obraz.len().saturating_sub(obok.len()).div_ceil(2);
            for i in 0..obraz.len().max(gora + obok.len()) {
                let puste = || " ".repeat(if self.znaki { if radosc { 26 } else { 22 } } else { 18 });
                let lewa = obraz.get(i).cloned().unwrap_or_else(puste);
                let prawa = i.checked_sub(gora).and_then(|j| obok.get(j)).map_or("", String::as_str);
                wynik.push(format!("  {lewa}   {prawa}").trim_end().to_owned());
            }
        }
        wynik.push(String::new());
        wynik
    }

    /// Wygląd z otoczenia procesu.
    pub(crate) fn z_otoczenia(env: &dyn Fn(&str) -> Option<String>) -> Self {
        let pierwsza = |nazwy: &[&str]| {
            nazwy
                .iter()
                .find_map(|n| env(n).filter(|x| !x.is_empty()))
                .unwrap_or_default()
        };
        let kodowanie = pierwsza(&["LC_ALL", "LC_CTYPE", "LANG"]).to_lowercase();
        let kolory = env("COLORTERM").unwrap_or_default().to_lowercase();
        Wyglad {
            jezyk: if WINDOWS {
                jezyk_windows()
            } else if MACOS {
                jezyk_z_apple(&jezyki_macos())
            } else {
                jezyk_z_locale(&pierwsza(&["LC_ALL", "LC_MESSAGES", "LANG"]))
            },
            znaki: !LINUX || kodowanie.contains("utf-8") || kodowanie.contains("utf8"),
            pelne_kolory: WINDOWS || kolory == "truecolor" || kolory == "24bit",
        }
    }
}

/// `pl_PL.UTF-8` = polski; inny język i brak ustawienia (puste, `C`, `POSIX`) = angielski. Tak samo w `install.sh`.
fn jezyk_z_locale(locale: &str) -> Jezyk {
    if locale.split(['.', '_', '-', '@']).next() == Some("pl") {
        Jezyk::Pl
    } else {
        Jezyk::En
    }
}

/// Pierwszy język z ustawień systemu macOS (wypis `defaults read -g AppleLanguages`); `LANG` go nie zna.
fn jezyk_z_apple(wypis: &str) -> Jezyk {
    jezyk_z_locale(
        wypis
            .split(|c: char| !c.is_ascii_alphanumeric() && c != '-')
            .find(|x| !x.is_empty())
            .unwrap_or(""),
    )
}

fn jezyki_macos() -> String {
    let argv = ["/usr/bin/defaults", "read", "-g", "AppleLanguages"].map(str::to_owned);
    let mut przerwanie = || Ok::<(), io::Error>(());
    crate::zmiany_hosta::uruchom_domyslnie(&argv, 5.0, &mut przerwanie)
        .ok()
        .filter(|(kod, _)| *kod == 0)
        .map_or_else(String::new, |(_, wypis)| wypis)
}

#[cfg(windows)]
fn jezyk_windows() -> Jezyk {
    // SAFETY: funkcja bez argumentów, zwraca identyfikator języka.
    let id = unsafe { windows_sys::Win32::Globalization::GetUserDefaultUILanguage() };
    // LANG_POLISH = 0x15 (młodsze 10 bitów)
    if id & 0x3FF == 0x15 { Jezyk::Pl } else { Jezyk::En }
}

#[cfg(not(windows))]
fn jezyk_windows() -> Jezyk {
    Jezyk::Pl
}

/// Czy pokazywać żywy ekran: terminal, który umie kody sterujące, bez `NO_COLOR`, CI i `JARVO_EKRAN=0`.
pub(crate) fn mozliwy(env: &dyn Fn(&str) -> Option<String>, terminal: bool) -> bool {
    let jest = |n: &str| env(n).is_some_and(|x| !x.is_empty());
    let term = env("TERM").unwrap_or_default();
    terminal
        && env(ZMIENNA).as_deref() != Some("0")
        && !jest("NO_COLOR")
        && !jest("CI")
        && term != "dumb"
        && (WINDOWS || !term.is_empty())
}

/// Ekran oddany przez bootstrap: sekundy od wklejenia polecenia, wygląd, linie żywej części i kolumny, na które je
/// narysował (starszy bootstrap ich nie podaje).
fn oddany(wartosc: &str, teraz: f64) -> Option<(f64, Wyglad, usize, Option<usize>)> {
    let mut x = wartosc.split_whitespace();
    let minelo = teraz - x.next()?.parse::<f64>().ok()?;
    let jezyk = match x.next()? {
        "pl" => Jezyk::Pl,
        "en" => Jezyk::En,
        _ => return None,
    };
    let pelne_kolory = x.next()? == "24";
    let znaki = x.next()? == "utf8";
    let linie = x.next()?.parse().ok()?;
    let kolumny = x.next().and_then(|k| k.parse().ok());
    // starsza wartość to zmienna odziedziczona po innej instalacji, a nie ten przebieg
    (0.0..7200.0).contains(&minelo).then_some((
        minelo,
        Wyglad {
            jezyk,
            znaki,
            pelne_kolory,
        },
        linie,
        kolumny,
    ))
}

/// Polecenie instalacji do powtórzenia, z ustawieniami, z którymi ruszyło (bez klucza `JARVO_TOKEN`).
pub fn polecenie_ponowne(env: &dyn Fn(&str) -> Option<String>, windows: bool) -> String {
    let ustawienia = [
        "JARVO_ROOT",
        "JARVO_REF",
        "JARVO_LEKKA",
        "JARVO_DODATKI",
        "JARVO_NO_AUTOSTART",
        "JARVO_WEB_LOKALNIE",
        "JARVO_BEZ_PATH",
    ]
    .iter()
    .filter_map(|n| env(n).filter(|x| !x.is_empty()).map(|x| (*n, x)));
    if windows {
        let zmienne: String = ustawienia
            .map(|(n, x)| format!("$env:{n} = '{}'; ", x.replace('\'', "''")))
            .collect();
        format!("{zmienne}irm https://jarvo.pl/install.ps1 | iex")
    } else {
        let zmienne: String = ustawienia
            .map(|(n, x)| {
                let zwykla = x
                    .bytes()
                    .all(|b| b.is_ascii_alphanumeric() || b"/._-,:=@%+".contains(&b));
                if zwykla {
                    format!("{n}={x} ")
                } else {
                    format!("{n}='{}' ", x.replace('\'', "'\\''"))
                }
            })
            .collect();
        format!("curl -fsSL https://jarvo.pl/install.sh | {zmienne}bash")
    }
}

/// Ścieżka z `~` zamiast katalogu domowego (macOS i Linux).
pub fn skrocona_sciezka(p: &Path, dom: &Path) -> String {
    match p.strip_prefix(dom) {
        Ok(r) if !WINDOWS => format!("~/{}", r.display()),
        _ => p.display().to_string(),
    }
}

// --------------------------------------------------------------------------- terminal

/// Terminal pod własnym uchwytem: działa też wtedy, gdy wyjście procesu idzie do logu.
struct Konsola {
    plik: File,
    #[cfg(windows)]
    tryb: u32,
}

impl Konsola {
    #[cfg(unix)]
    fn otworz() -> Option<Konsola> {
        use std::os::fd::AsFd;
        let plik = File::from(io::stdout().as_fd().try_clone_to_owned().ok()?);
        Some(Konsola { plik })
    }

    #[cfg(windows)]
    fn otworz() -> Option<Konsola> {
        use std::os::windows::io::{AsHandle, AsRawHandle};
        use windows_sys::Win32::System::Console::{
            ENABLE_PROCESSED_OUTPUT, ENABLE_VIRTUAL_TERMINAL_PROCESSING, GetConsoleMode, SetConsoleMode,
        };
        let plik = File::from(io::stdout().as_handle().try_clone_to_owned().ok()?);
        let mut tryb = 0;
        // SAFETY: uchwyt żyje w `plik`, a funkcje czytają i piszą tylko `tryb`. Starszy Windows odmawia kodów
        // sterujących: wtedy zostaje zwykłe wyjście.
        let ok = unsafe {
            GetConsoleMode(plik.as_raw_handle(), &mut tryb) != 0
                && SetConsoleMode(
                    plik.as_raw_handle(),
                    tryb | ENABLE_PROCESSED_OUTPUT | ENABLE_VIRTUAL_TERMINAL_PROCESSING,
                ) != 0
        };
        ok.then_some(Konsola { plik, tryb })
    }

    #[cfg(unix)]
    fn rozmiar(&self) -> (usize, usize) {
        use std::os::fd::AsRawFd;
        // SAFETY: `winsize` z samych zer jest poprawną wartością, a ioctl zapisuje tylko do niej.
        let (wynik, okno) = unsafe {
            let mut okno: libc::winsize = std::mem::zeroed();
            (libc::ioctl(self.plik.as_raw_fd(), libc::TIOCGWINSZ, &mut okno), okno)
        };
        if wynik == 0 && okno.ws_col > 0 && okno.ws_row > 0 {
            (usize::from(okno.ws_col), usize::from(okno.ws_row))
        } else {
            (80, 24)
        }
    }

    #[cfg(windows)]
    fn rozmiar(&self) -> (usize, usize) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::{CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo};
        // SAFETY: struktura z samych zer jest poprawną wartością, a funkcja zapisuje tylko do niej.
        let (wynik, okno) = unsafe {
            let mut okno: CONSOLE_SCREEN_BUFFER_INFO = std::mem::zeroed();
            (GetConsoleScreenBufferInfo(self.plik.as_raw_handle(), &mut okno), okno)
        };
        let bok = |a: i16, b: i16| usize::try_from(i32::from(b) - i32::from(a) + 1).unwrap_or(0);
        let (k, w) = (
            bok(okno.srWindow.Left, okno.srWindow.Right),
            bok(okno.srWindow.Top, okno.srWindow.Bottom),
        );
        if wynik != 0 && k > 0 && w > 0 { (k, w) } else { (80, 24) }
    }

    /// Zapis jednym wywołaniem (bez migania). Zamknięty terminal nie przerywa instalacji.
    #[cfg(unix)]
    fn pisz(&mut self, tekst: &str) {
        let _ = self.plik.write_all(tekst.as_bytes()).and_then(|()| self.plik.flush());
    }

    /// WriteConsoleW: polskie litery i bloki niezależnie od strony kodowej konsoli.
    #[cfg(windows)]
    fn pisz(&mut self, tekst: &str) {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::System::Console::WriteConsoleW;
        let znaki: Vec<u16> = tekst.encode_utf16().collect();
        let mut reszta = &znaki[..];
        while !reszta.is_empty() {
            let mut ile = 0u32;
            // SAFETY: wskaźnik i długość opisują wycinek `reszta`, a `ile` dostaje liczbę zapisanych jednostek.
            let ok = unsafe {
                WriteConsoleW(
                    self.plik.as_raw_handle(),
                    reszta.as_ptr().cast(),
                    u32::try_from(reszta.len().min(8192)).unwrap_or(8192),
                    &mut ile,
                    std::ptr::null(),
                )
            };
            if ok == 0 || ile == 0 {
                return;
            }
            reszta = &reszta[(ile as usize).min(reszta.len())..];
        }
        let _ = self.plik.flush();
    }
}

#[cfg(windows)]
impl Drop for Konsola {
    fn drop(&mut self) {
        use std::os::windows::io::AsRawHandle;
        // SAFETY: uchwyt konsoli żyje w `plik`; wraca tryb sprzed ekranu.
        unsafe { windows_sys::Win32::System::Console::SetConsoleMode(self.plik.as_raw_handle(), self.tryb) };
    }
}

struct Wnetrze {
    obraz: Obraz,
    konsola: Konsola,
    start: Instant,
    /// Sekundy, które minęły przed startem tego procesu (bootstrap).
    przedtem: f64,
    linie: usize,
    ostatnio: Vec<String>,
    /// Rozmiar okna przy ostatnim rysowaniu (kolumny, wiersze).
    okno: (usize, usize),
    /// Panel otworzy się w przeglądarce tego komputera (zdanie w nagłówku).
    przegladarka: bool,
}

/// Początek ekranu po zmianie rozmiaru okna. Terminal zawija wtedy stare wiersze po swojemu (jedne tak, inne nie), więc
/// nie da się policzyć, o ile wierszy wrócić: czyścimy okno i rysujemy nagłówek od nowa. Od drugiego wiersza w dół,
/// a pierwszy osobno, bo po skasowaniu całego ekranu naraz część terminali odkłada go do historii przewijania.
fn od_nowa(naglowek: &[String]) -> String {
    let mut w = "\x1b[2;1H\x1b[J\x1b[H\x1b[2K".to_owned();
    for l in naglowek {
        w.push_str(l);
        w.push_str("\r\n");
    }
    w
}

impl Wnetrze {
    fn t(&self) -> f64 {
        self.przedtem + self.start.elapsed().as_secs_f64()
    }

    fn zamaluj(&mut self, linie: &[String], okno: (usize, usize)) {
        // bez zawijania: okno mogło się zwęzić po odczycie rozmiaru
        let mut w = "\x1b[?7l".to_owned();
        if okno != self.okno {
            self.okno = okno;
            w.push_str(&od_nowa(&self.obraz.naglowek(okno.0, self.przegladarka)));
        } else if self.linie > 0 {
            w.push_str(&format!("\x1b[{}A", self.linie));
        }
        w.push('\r');
        for l in linie {
            w.push_str(l);
            w.push_str("\x1b[K\r\n");
        }
        w.push_str("\x1b[J\x1b[?7h");
        self.konsola.pisz(&w);
        self.linie = linie.len();
    }

    fn maluj(&mut self) {
        let okno = self.konsola.rozmiar();
        let t = self.t();
        let linie = self.obraz.region(t, okno.0, okno.1);
        if linie != self.ostatnio || okno != self.okno {
            self.zamaluj(&linie, okno);
            self.ostatnio = linie;
        }
    }
}

/// Żywy ekran na terminalu. Rysuje go też wątek, więc linia żyje, gdy krok długo milczy.
pub struct Ekran {
    wnetrze: Arc<Mutex<Wnetrze>>,
    koniec: Arc<AtomicBool>,
    watek: Option<JoinHandle<()>>,
}

impl fmt::Debug for Ekran {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Ekran").finish_non_exhaustive()
    }
}

impl Ekran {
    /// Ekran na wyjściu procesu albo `None`, gdy ma zostać zwykłe wyjście linia po linii.
    pub fn otworz(tryb: Tryb, lekka: bool, env: &dyn Fn(&str) -> Option<String>) -> Option<Ekran> {
        if !mozliwy(env, io::stdout().is_terminal()) {
            return None;
        }
        let konsola = Konsola::otworz()?;
        let (kolumny, wiersze) = konsola.rozmiar();
        let teraz = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let przejete = env(ZMIENNA).and_then(|x| oddany(&x, teraz));
        if przejete.is_none() && (kolumny < MIN_KOLUMN || wiersze < MIN_WIERSZY) {
            return None;
        }
        let (przedtem, wyglad, linie, rysowane) = przejete.unwrap_or_else(|| (0.0, Wyglad::z_otoczenia(env), 0, None));
        let mut w = Wnetrze {
            obraz: Obraz::nowy(wyglad, tryb, lekka, przedtem),
            konsola,
            start: Instant::now(),
            przedtem,
            linie,
            ostatnio: Vec::new(),
            okno: (rysowane.unwrap_or(kolumny), wiersze),
            przegladarka: przegladarka_mozliwa(env),
        };
        if przejete.is_none() {
            let naglowek = w.obraz.naglowek(kolumny, w.przegladarka);
            w.zamaluj(&naglowek, (kolumny, wiersze));
            w.linie = 0;
        }
        w.maluj();
        let wnetrze = Arc::new(Mutex::new(w));
        let koniec = Arc::new(AtomicBool::new(false));
        let watek = {
            let (wnetrze, koniec) = (Arc::clone(&wnetrze), Arc::clone(&koniec));
            std::thread::spawn(move || {
                loop {
                    std::thread::park_timeout(CO_ILE);
                    let mut w = zamek(&wnetrze);
                    if koniec.load(Ordering::Relaxed) {
                        return;
                    }
                    w.maluj();
                }
            })
        };
        Some(Ekran {
            wnetrze,
            koniec,
            watek: Some(watek),
        })
    }

    /// Wiersz postępu z instalatora albo aktualizacji.
    pub fn wiersz(&self, tekst: &str) {
        let mut w = zamek(&self.wnetrze);
        let t = w.t();
        w.obraz.wiersz(tekst, t);
    }

    fn zakoncz(&self, napisz: impl FnOnce(&mut Obraz, f64, usize, usize) -> Vec<String>) {
        let mut w = zamek(&self.wnetrze);
        // pod blokadą: wątek nie zamaluje już ekranu końcowego
        self.koniec.store(true, Ordering::Relaxed);
        let okno = w.konsola.rozmiar();
        let t = w.t();
        let linie = napisz(&mut w.obraz, t, okno.0, okno.1);
        w.zamaluj(&linie, okno);
        w.ostatnio = linie;
        w.linie = 0;
    }

    pub fn sukces(&self, s: &Sukces, log: &str) {
        self.zakoncz(|o, t, k, w| o.sukces(t, s, log, k, w));
    }

    pub fn niepowodzenie(&self, polecenie: &str, log: &str) {
        self.zakoncz(|o, _, k, w| o.niepowodzenie(polecenie, log, k, w));
    }

    /// Koniec `jarvo update`: kod 0 = nowa albo aktualna wersja, 130 = przerwane przez człowieka.
    pub fn koniec_aktualizacji(&self, kod: i32, log: &str) {
        self.zakoncz(|o, t, k, w| match kod {
            0 => o.aktualne(t, k, w),
            130 => {
                let tekst = o.t((
                    "Aktualizacja przerwana. Dokończysz ją poleceniem: jarvo update",
                    "Update interrupted. To finish it, run: jarvo update",
                ));
                vec![String::new(), format!("  {}", o.wyglad.tekst(tekst)), String::new()]
            }
            _ => o.niepowodzenie("jarvo update", log, k, w),
        });
    }
}

impl Drop for Ekran {
    fn drop(&mut self) {
        self.koniec.store(true, Ordering::Relaxed);
        if let Some(watek) = self.watek.take() {
            watek.thread().unpark();
            let _ = watek.join();
        }
    }
}

fn zamek<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

// --------------------------------------------------------------------------- wyjście procesu do logu

/// Na czas żywego ekranu wyjście i błędy procesu (także programów, które je dziedziczą) idą wiersz po wierszu do
/// funkcji zwrotnej zamiast na terminal. Koniec zakresu przywraca oba strumienie.
pub struct Przechwycone {
    stare: Strumienie,
    reszta: mpsc::Receiver<()>,
}

impl fmt::Debug for Przechwycone {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Przechwycone").finish_non_exhaustive()
    }
}

#[cfg(unix)]
type Strumienie = (std::os::fd::OwnedFd, std::os::fd::OwnedFd);

/// Stare uchwyty i koniec potoku, który musi żyć, dopóki wskazują na niego oba strumienie.
#[cfg(windows)]
type Strumienie = (
    std::os::windows::io::RawHandle,
    std::os::windows::io::RawHandle,
    Option<io::PipeWriter>,
);

#[cfg(unix)]
fn podmien(potok: io::PipeWriter) -> io::Result<Strumienie> {
    use std::os::fd::{AsFd, AsRawFd};
    let stare = (
        io::stdout().as_fd().try_clone_to_owned()?,
        io::stderr().as_fd().try_clone_to_owned()?,
    );
    // SAFETY: oba deskryptory są otwarte; kopia pod 1 i 2 zostaje po zamknięciu `potok`.
    let ok = unsafe { libc::dup2(potok.as_raw_fd(), 1) >= 0 && libc::dup2(potok.as_raw_fd(), 2) >= 0 };
    if ok {
        Ok(stare)
    } else {
        let e = io::Error::last_os_error();
        przywroc(&mut { stare });
        Err(e)
    }
}

#[cfg(unix)]
fn przywroc(stare: &mut Strumienie) {
    use std::os::fd::AsRawFd;
    // SAFETY: zapisane kopie strumieni są otwarte do końca życia `stare`.
    unsafe {
        libc::dup2(stare.0.as_raw_fd(), 1);
        libc::dup2(stare.1.as_raw_fd(), 2);
    }
}

#[cfg(windows)]
fn podmien(potok: io::PipeWriter) -> io::Result<Strumienie> {
    use std::os::windows::io::AsRawHandle;
    use windows_sys::Win32::System::Console::{GetStdHandle, STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    // SAFETY: funkcje czytają i ustawiają tylko uchwyty procesu; potok żyje w zwracanej krotce.
    unsafe {
        let stare = (GetStdHandle(STD_OUTPUT_HANDLE), GetStdHandle(STD_ERROR_HANDLE));
        if SetStdHandle(STD_OUTPUT_HANDLE, potok.as_raw_handle()) == 0
            || SetStdHandle(STD_ERROR_HANDLE, potok.as_raw_handle()) == 0
        {
            let e = io::Error::last_os_error();
            SetStdHandle(STD_OUTPUT_HANDLE, stare.0);
            return Err(e);
        }
        Ok((stare.0, stare.1, Some(potok)))
    }
}

#[cfg(windows)]
fn przywroc(stare: &mut Strumienie) {
    use windows_sys::Win32::System::Console::{STD_ERROR_HANDLE, STD_OUTPUT_HANDLE, SetStdHandle};
    // SAFETY: to uchwyty, które proces miał na starcie; potok zamyka się dopiero po ich powrocie.
    unsafe {
        SetStdHandle(STD_OUTPUT_HANDLE, stare.0);
        SetStdHandle(STD_ERROR_HANDLE, stare.1);
    }
    stare.2 = None;
}

impl Przechwycone {
    pub fn nowe(mut wiersz: impl FnMut(&str) + Send + 'static) -> io::Result<Przechwycone> {
        let (czytaj, pisz) = io::pipe()?;
        let stare = podmien(pisz)?;
        let (daj, reszta) = mpsc::channel();
        std::thread::spawn(move || {
            let mut czytaj = BufReader::new(czytaj);
            let mut bufor = Vec::new();
            while czytaj.read_until(b'\n', &mut bufor).is_ok_and(|n| n > 0) {
                let tekst = String::from_utf8_lossy(&bufor);
                wiersz(tekst.trim_end_matches(['\n', '\r']));
                bufor.clear();
            }
            let _ = daj.send(());
        });
        Ok(Przechwycone { stare, reszta })
    }
}

impl Drop for Przechwycone {
    fn drop(&mut self) {
        let _ = io::stdout().flush();
        przywroc(&mut self.stare);
        // ostatnie wiersze; proces w tle, który odziedziczył potok, nie zatrzymuje końca
        let _ = self.reszta.recv_timeout(Duration::from_millis(500));
    }
}

// --------------------------------------------------------------------------- przeglądarka

/// Czy na tym komputerze da się pokazać stronę: jest pulpit i nie jesteśmy po drugiej stronie ssh.
pub fn przegladarka_mozliwa(env: &dyn Fn(&str) -> Option<String>) -> bool {
    let jest = |n: &str| env(n).is_some_and(|x| !x.is_empty());
    !jest("SSH_CONNECTION") && !jest("SSH_TTY") && (WINDOWS || MACOS || jest("DISPLAY") || jest("WAYLAND_DISPLAY"))
}

/// Polecenie tunelu do panelu dla kogoś, kto instaluje przez ssh (adres serwera z `SSH_CONNECTION`).
pub fn tunel_ssh(env: &dyn Fn(&str) -> Option<String>, port: i64) -> Option<String> {
    let polaczenie = env("SSH_CONNECTION")?;
    let mut pola = polaczenie.split_whitespace().skip(2);
    let (serwer, port_ssh) = (pola.next()?, pola.next()?);
    let konto = env("USER").or_else(|| env("USERNAME"))?;
    let port_ssh = if port_ssh == "22" {
        String::new()
    } else {
        format!("-p {port_ssh} ")
    };
    Some(format!("ssh {port_ssh}-L {port}:127.0.0.1:{port} {konto}@{serwer}"))
}

/// Otwarcie adresu w przeglądarce systemu (jak `webbrowser.open`); `false`, gdy nie ma czym albo się nie udało.
pub fn otworz_w_przegladarce(adres: &str, env: &HashMap<String, String>) -> bool {
    let mut przerwanie = || Ok::<(), io::Error>(());
    let mut wykonaj = |argv: Vec<String>| {
        crate::zmiany_hosta::uruchom_domyslnie(&argv, 20.0, &mut przerwanie).is_ok_and(|(kod, _)| kod == 0)
    };
    if WINDOWS {
        let cmd = crate::instalator::systemowy_core("cmd", true, env).unwrap_or_else(|| "cmd".to_owned());
        return wykonaj(vec![
            cmd,
            "/C".to_owned(),
            "start".to_owned(),
            String::new(),
            adres.to_owned(),
        ]);
    }
    if MACOS {
        return wykonaj(vec!["/usr/bin/open".to_owned(), adres.to_owned()]);
    }
    let path = env.get("PATH").map(|s| OsString::from(s.as_str()));
    let programy: [(&str, &[&str]); 4] = [
        ("xdg-open", &[]),
        ("gio", &["open"]),
        ("gvfs-open", &[]),
        ("kde-open", &[]),
    ];
    let Some((program, prefiks)) = programy
        .iter()
        .find_map(|(n, prefiks)| system::ktory(OsStr::new(n), path.as_deref()).map(|p| (p, *prefiks)))
    else {
        return false;
    };
    let mut argv = vec![program.to_string_lossy().into_owned()];
    argv.extend(prefiks.iter().map(|s| (*s).to_owned()));
    argv.push(adres.to_owned());
    wykonaj(argv)
}

#[cfg(test)]
#[path = "../tests/bootstrap/mod.rs"]
mod bootstrap;

#[cfg(test)]
mod testy {
    use super::*;

    const PL: Wyglad = Wyglad {
        jezyk: Jezyk::Pl,
        znaki: true,
        pelne_kolory: true,
    };

    fn bez_kodow(s: &str) -> String {
        let mut w = String::new();
        let mut z = s.chars();
        while let Some(c) = z.next() {
            if c == '\x1b' {
                for c in z.by_ref() {
                    if c.is_ascii_alphabetic() {
                        break;
                    }
                }
            } else {
                w.push(c);
            }
        }
        w
    }

    fn czysto(linie: &[String]) -> Vec<String> {
        linie.iter().map(|x| bez_kodow(x)).collect()
    }

    fn env(pary: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |n| pary.iter().find(|(k, _)| *k == n).map(|(_, v)| (*v).to_owned())
    }

    /// Przebieg lekkiej instalacji z czasami z nagrania: (sekunda, wiersz).
    const PRZEBIEG: [(f64, &str); 24] = [
        (20.0, "Lekka instalacja (JARVO_LEKKA=1): rdzeń, dodatki: bez dodatków."),
        (20.0, "[#-----------------------]  1/20  Sprawdzenie komputera"),
        (20.1, "[##----------------------]  2/20  Katalogi"),
        (20.2, "[######------------------]  5/20  Node.js i npm"),
        (23.0, "[##########--------------]  8/20  Spis narzędzi"),
        (23.0, "[############------------] 10/20  Hermes"),
        (23.0, "Hermes: pobieram kod z https://github.com/x (git clone)…"),
        (43.0, "Hermes: checkout a6a705983d77 (git dociąga pliki)…"),
        (66.0, "Hermes: narzędzia i zależności menedżerem Hermesa…"),
        (108.0, "Hermes: dodatki (messaging, otlp)…"),
        (125.0, "[#############-----------] 11/20  Front panelu"),
        (125.0, "Hermes: zależności frontu (pnpm install)…"),
        (140.0, "Hermes: budowa frontu (pnpm --filter web build)…"),
        (171.0, "[##############----------] 12/20  Bezpieczne ustawienia Hermesa"),
        (181.0, "[###################-----] 16/20  Flota"),
        (181.0, "Build floty: /x/build"),
        (188.0, "    ✓ jarvo-sherlock: 25 skilli, 0 rutyn cron"),
        (214.0, "    ✓ jarvo-web: 74 skilli, 0 rutyn cron"),
        (219.0, "    ✓ jarvo-studio: 37 skilli, 0 rutyn cron"),
        (252.0, "    ✓ jarvo-wideo: 88 skilli, 0 rutyn cron"),
        (259.0, "Instalacja floty (pierwsza)"),
        (273.0, "[#######################-] 19/20  Serwis"),
        (273.1, "[########################] 20/20  Panel"),
        (304.0, "    panel Jarva odpowiada: http://127.0.0.1:9119/"),
    ];

    #[test]
    fn postep_nie_cofa_sie_a_czas_do_konca_jest_bliski_prawdy() {
        // `razy`: wolniejszy komputer; po połowie przebiegu zegar ma się już dostroić
        for razy in [1.0, 2.5] {
            let mut o = Obraz::nowy(PL, Tryb::Instalacja, true, 20.0 * razy);
            let mut poprzedni = 0;
            let mut i = 0;
            for s in 200..3080u32 {
                let t = f64::from(s) / 10.0;
                while i < PRZEBIEG.len() && PRZEBIEG[i].0 <= t {
                    o.wiersz(PRZEBIEG[i].1, t * razy);
                    i += 1;
                }
                let procent = o.procent(t * razy);
                assert!(procent >= poprzedni && procent <= 99, "{t}: {procent} po {poprzedni}");
                poprzedni = procent;
                let (zostalo, prawda) = (o.zostalo(t * razy), (308.0 - t) * razy);
                if razy == 1.0 || t > 150.0 {
                    assert!(
                        (zostalo - prawda).abs() < 25.0 + 0.3 * prawda,
                        "{t}: {zostalo} / {prawda}"
                    );
                }
            }
            assert!(poprzedni >= 95, "{poprzedni}");
        }
    }

    #[test]
    fn region_miesci_sie_w_terminalu_i_nazywa_etapy_po_ludzku() {
        for jezyk in [Jezyk::Pl, Jezyk::En] {
            for (kolumny, wiersze) in [(50, 12), (60, 24), (80, 24), (120, 40)] {
                let mut o = Obraz::nowy(Wyglad { jezyk, ..PL }, Tryb::Instalacja, true, 20.0);
                for (t, w) in PRZEBIEG {
                    o.wiersz(w, t);
                    let linie = czysto(&o.region(t, kolumny, wiersze));
                    assert!(
                        linie.len() < wiersze && linie.iter().all(|x| x.chars().count() < kolumny),
                        "{linie:?}"
                    );
                }
            }
        }
        let mut o = Obraz::nowy(PL, Tryb::Instalacja, true, 20.0);
        for (t, w) in &PRZEBIEG[..18] {
            o.wiersz(w, *t);
        }
        let linie = czysto(&o.region(214.0, 80, 24));
        assert!(
            linie[0].contains("Zwołuję zespół: Studio") && linie[0].contains('%') && linie[0].contains("ok. 2 min")
        );
        assert_eq!(
            linie[2..]
                .iter()
                .map(|x| x.trim_start_matches("  ■ ").to_owned())
                .collect::<Vec<_>>(),
            [
                "Jarvo pobrany                 20 s",
                "Miejsca na dysku wystarczy    ",
                "Narzędzia na swoim miejscu    3 s",
                "Silnik rozmów złożony         1 min 42 s",
                "Panel urządzony               56 s",
            ]
        );
    }

    #[test]
    fn pelna_instalacja_ma_narzedzia_i_dodatki() {
        assert_eq!(nazwa_kroku("[##----] 10/44  ffmpeg"), Some("ffmpeg"));
        assert_eq!(nazwa_kroku("[Kod wersji abc]"), None);
        let etap = |w: &str| rozpoznaj(w, Jezyk::Pl).map(|(i, opis)| (PUNKTY[i].etap, opis));
        assert_eq!(
            etap("[##----] 10/44  ffmpeg"),
            Some((Etap::Narzedzia, "ffmpeg".to_owned()))
        );
        assert_eq!(
            etap("[##----] 25/44  Model indra-ocr"),
            Some((Etap::Dodatki, "czytanie zdjęć".to_owned()))
        );
        assert_eq!(
            etap("[##----] 30/44  Narzędzia npm floty"),
            Some((Etap::Dodatki, "strony i wideo".to_owned()))
        );
        assert_eq!(etap("    node 26.15.1: zainstalowany"), None);
    }

    #[test]
    fn brak_miejsca_mowi_ile_zwolnic_i_daje_jedno_polecenie() {
        let blad = "BŁĄD w kroku „Sprawdzenie komputera”: na dysku /data jest 11,0 GB wolnego miejsca, a instalacja \
                    Jarva potrzebuje na nim ok. 13,7 GB (w trakcie, z pobranymi archiwami i cache; po sprzątaniu \
                    zostaje ok. 7,3 GB). Niczego nie zainstalowałem. ";
        let mut o = Obraz::nowy(PL, Tryb::Instalacja, false, 7.0);
        o.wiersz("[#---]  1/44  Sprawdzenie komputera", 7.0);
        o.wiersz(
            &format!("{blad}Nie znalazłem innego dysku lokalnego z ok. 13,7 GB wolnego: podłącz inny dysk, np.:\n    curl -fsSL https://x/install.sh | JARVO_ROOT=/mnt/dysk/jarvo bash"),
            7.0,
        );
        let linie = czysto(&o.niepowodzenie("POLECENIE", "~/log", 80, 24)).join("\n");
        assert!(linie.contains("Za mało miejsca na dysku."), "{linie}");
        assert!(linie.contains("Wolne jest 11,0 GB, a potrzeba około 13,7 GB."));
        assert!(linie.contains("Zwolnij co najmniej 2,7 GB") && linie.contains("POLECENIE") && linie.contains("~/log"));
        assert!(
            !linie.contains("/mnt/dysk/jarvo"),
            "przykład nie jest poleceniem do wklejenia"
        );
        // jest inny dysk: jedno polecenie prowadzi tam; aktualizacja dostaje komunikat w osobnych wierszach
        let mut o = Obraz::nowy(PL, Tryb::Aktualizacja, false, 0.0);
        o.wiersz(
            &format!("    {blad}Wystarczy miejsca na: /mnt/d (90 GB wolnego). Zainstaluj Jarvo tam jednym poleceniem:"),
            7.0,
        );
        o.wiersz(
            "        curl -fsSL https://x/install.sh | JARVO_ROOT=/mnt/d/jarvo bash",
            7.0,
        );
        o.wiersz("    JARVO: koniec", 7.0);
        let linie = czysto(&o.niepowodzenie("POLECENIE", "~/log", 80, 24)).join("\n");
        assert!(
            linie.contains("JARVO_ROOT=/mnt/d/jarvo bash") && !linie.contains("POLECENIE"),
            "{linie}"
        );
    }

    #[test]
    fn blad_sieci_i_inny_blad_maja_powod_i_polecenie() {
        for (blad, naglowek) in [
            (
                "BŁĄD w kroku „Hermes”: git clone: Could not resolve host: github.com",
                "Nie udało się pobrać plików.",
            ),
            (
                "BŁĄD w kroku „Hermes”: uv sync zakończył się kodem 2",
                "Nie udał się etap „Składam silnik rozmów”.",
            ),
        ] {
            let mut o = Obraz::nowy(PL, Tryb::Instalacja, true, 0.0);
            o.wiersz("[###---] 10/20  Hermes", 1.0);
            o.wiersz(blad, 2.0);
            o.wiersz(
                "Serwis Jarva stoi (zatrzymany na czas aktualizacji): uruchom go poleceniem `jarvo up`",
                2.0,
            );
            o.wiersz(
                "Instalację można uruchomić ponownie: gotowe kroki zostaną pominięte.",
                2.0,
            );
            let linie = czysto(&o.niepowodzenie("POLECENIE", "LOG", 80, 24)).join("\n");
            assert!(linie.contains(naglowek), "{linie}");
            assert!(linie.contains(blad.split_once("”: ").unwrap().1));
            assert!(linie.contains("POLECENIE") && linie.contains("LOG") && linie.contains("jarvo up"));
        }
    }

    #[test]
    fn aktualizacja_ma_nowosci_wersje_i_etapy() {
        let mut o = Obraz::nowy(PL, Tryb::Aktualizacja, false, 0.0);
        for (t, w) in [
            (0.0, "Jarvo update: /x"),
            (1.0, "    wersja 111111111111 (ref stabilna)"),
            (2.0, "    GitHub: stabilna = 222222222222 (2 zmiany)"),
            (2.0, "      abcdef0 Panel: szybszy start"),
            (2.0, "      abcdef1 Telefon: lista dostawców"),
            (2.0, "    opcje instalacji: domyślne"),
            (8.0, "[Kod wersji 222222222222]"),
            (12.0, "[Instalator wersji 222222222222]"),
            (13.0, "    [#---]  1/20  Sprawdzenie komputera"),
            (14.0, "    [###-] 16/20  Flota"),
            (100.0, "    [####] 20/20  Panel"),
            (130.0, "    Gotowe. Zmiany w tym przebiegu: flota."),
            (130.0, "[Diagnoza nowej wersji]"),
            (140.0, "Gotowe: Jarvo 222222222222 (było 111111111111)."),
        ] {
            o.wiersz(w, t);
        }
        let linie = czysto(&o.aktualne(141.0, 80, 40)).join("\n");
        assert!(
            linie.contains("Mam nową wersję.") && linie.contains("222222222222, było 111111111111."),
            "{linie}"
        );
        assert!(linie.contains("- Panel: szybszy start") && linie.contains("Zespół w komplecie"));
        let mut o = Obraz::nowy(PL, Tryb::Aktualizacja, false, 0.0);
        o.wiersz("Jarvo update: /x", 0.0);
        o.wiersz(
            "Jarvo jest aktualne (222222222222, ref stabilna): nic do zrobienia.",
            2.0,
        );
        assert!(
            czysto(&o.aktualne(2.0, 80, 24))
                .join("\n")
                .contains("Masz najnowszą wersję.")
        );
        o.wiersz("Na tablicy pracuje agent (1 kart): aktualizuję po ich końcu.", 2.0);
        let linie = czysto(&o.niepowodzenie("jarvo update", "LOG", 80, 24)).join("\n");
        assert!(linie.contains("jarvo update --po-kartach"), "{linie}");
    }

    #[test]
    fn uwagi_widac_z_trescia_a_nadmiar_zostaje_w_dzienniku() {
        let mut o = Obraz::nowy(PL, Tryb::Instalacja, true, 0.0);
        o.wiersz(
            "Uwaga: autostart nie ruszył, włącz go poleceniem jarvo autostart wlacz",
            1.0,
        );
        let jedna = czysto(&o.sukces(2.0, &Sukces::default(), "~/dziennik", 80, 24)).join("\n");
        assert!(
            jedna.contains("Uwaga: autostart nie ruszył") && !jedna.contains("~/dziennik"),
            "{jedna}"
        );
        o.wiersz("Uwaga: druga", 1.0);
        o.wiersz("Uwaga: trzecia", 1.0);
        let trzy = czysto(&o.sukces(3.0, &Sukces::default(), "~/dziennik", 80, 24)).join("\n");
        assert!(
            trzy.contains("Uwaga: druga") && !trzy.contains("trzecia") && trzy.contains("~/dziennik"),
            "{trzy}"
        );
    }

    #[test]
    fn koniec_bez_utf8_jest_w_ascii() {
        let mut o = Obraz::nowy(Wyglad { znaki: false, ..PL }, Tryb::Instalacja, true, 0.0);
        let mut linie = o.naglowek(80, true);
        o.wiersz("[###---] 10/20  Hermes", 1.0);
        linie.extend(o.region(2.0, 80, 24));
        linie.extend(o.sukces(
            3.0,
            &Sukces {
                panel: Some("http://127.0.0.1:9119/".to_owned()),
                otwarty: true,
                ..Sukces::default()
            },
            "log",
            80,
            24,
        ));
        assert!(linie.iter().all(|x| x.is_ascii()), "{linie:?}");
        assert!(linie.iter().any(|x| x.contains("Panel otworzyl sie w przegladarce.")));
    }

    #[test]
    fn ekran_tylko_na_terminalu_ktory_go_umie() {
        assert!(mozliwy(&env(&[("TERM", "xterm-256color")]), true));
        assert!(!mozliwy(&env(&[("TERM", "xterm-256color")]), false));
        assert!(!mozliwy(&env(&[("TERM", "dumb")]), true));
        assert!(!mozliwy(&env(&[("TERM", "xterm"), ("NO_COLOR", "1")]), true));
        assert!(!mozliwy(&env(&[("TERM", "xterm"), ("CI", "true")]), true));
        assert!(!mozliwy(&env(&[("TERM", "xterm"), ("JARVO_EKRAN", "0")]), true));
        assert_eq!(
            oddany("100 en 256 utf8 1 80", 120.0).map(|x| (x.0, x.1.jezyk, x.2, x.3)),
            Some((20.0, Jezyk::En, 1, Some(80)))
        );
        // bootstrap sprzed szóstego pola
        assert_eq!(oddany("100 en 256 utf8 1", 120.0).map(|x| (x.2, x.3)), Some((1, None)));
        assert!(oddany("100 en 256 utf8 1", 9000.0).is_none() && oddany("0", 9000.0).is_none());
    }

    #[test]
    fn jezyk_komputera_a_bez_ustawienia_angielski() {
        for pl in ["pl_PL.UTF-8", "pl", "pl_PL@euro"] {
            assert_eq!(jezyk_z_locale(pl), Jezyk::Pl, "{pl}");
        }
        for en in ["", "C", "C.UTF-8", "POSIX", "en_US.UTF-8", "de_DE.UTF-8"] {
            assert_eq!(jezyk_z_locale(en), Jezyk::En, "{en}");
        }
        assert_eq!(jezyk_z_apple("(\n    \"en-US\",\n    \"pl-PL\"\n)\n"), Jezyk::En);
        assert_eq!(jezyk_z_apple("(\n    \"pl-PL\",\n    \"en-US\"\n)\n"), Jezyk::Pl);
        assert_eq!(jezyk_z_apple("(\n    pl\n)\n"), Jezyk::Pl);
        assert_eq!(jezyk_z_apple(""), Jezyk::En);
    }

    #[test]
    fn angielski_ekran_nie_pokazuje_polskich_powodow() {
        let en = Wyglad { jezyk: Jezyk::En, ..PL };
        let ekran = |tryb: Tryb, blad: &str| {
            let mut o = Obraz::nowy(en, tryb, true, 0.0);
            o.wiersz("[###---] 10/20  Hermes", 1.0);
            o.wiersz(blad, 2.0);
            let linie = czysto(&o.niepowodzenie("POLECENIE", "~/log", 100, 40)).join(" ");
            linie.split_whitespace().collect::<Vec<_>>().join(" ")
        };
        for (blad, jest) in [
            (
                "BŁĄD w kroku „Panel”: serwis Jarva nie działa (nie działa), więc panel http://127.0.0.1:9119/ nie wstanie. \
                 Zobacz `jarvo logs serwis-start` i `jarvo logs nadzorca`, potem uruchom `jarvo up`.",
                "Jarvo's service isn't running (not running), so the panel http://127.0.0.1:9119/ can't start.",
            ),
            (
                "BŁĄD w kroku „uv”: uv 0.14.0: nie udało się pobrać (połączenie przerwane)",
                "uv 0.14.0: the download failed (connection lost)",
            ),
            (
                "BŁĄD w kroku „Hermes”: git clone https://github.com/x nie przeszedł (kod 128):\nfatal: early EOF",
                "git clone https://github.com/x failed (code 128):",
            ),
            (
                "BŁĄD w kroku „Hermes”: git clone: Could not resolve host: github.com",
                "Could not resolve host",
            ),
            (
                "BŁĄD w kroku „Hermes”: coś zupełnie nowego poszło nie tak",
                "The exact reason is in the log, in Polish.",
            ),
        ] {
            let tekst = ekran(Tryb::Instalacja, blad);
            assert!(tekst.contains(jest), "{tekst}");
            assert!(!tekst.contains(|c| "ąćęłńóśźż".contains(c)), "{tekst}");
        }
        let mut o = Obraz::nowy(en, Tryb::Instalacja, true, 0.0);
        o.wiersz(
            "Uwaga: w PATH wcześniej jest inne polecenie jarvo (/usr/bin/jarvo); to uruchomisz pełną ścieżką /x/bin/jarvo",
            1.0,
        );
        o.wiersz("Uwaga: czego nikt nie przetłumaczył", 1.0);
        let tekst = czysto(&o.sukces(2.0, &Sukces::default(), "~/log", 200, 40)).join("\n");
        assert!(
            tekst.contains("Note: another jarvo command comes first in PATH (/usr/bin/jarvo); start this one with its full path /x/bin/jarvo")
                && tekst.contains("described in ~/log")
                && !tekst.contains("nikt"),
            "{tekst}"
        );
    }

    #[test]
    fn polecenie_ponowne_i_tunel() {
        let e = env(&[
            ("JARVO_LEKKA", "1"),
            ("JARVO_ROOT", "/mnt/moj dysk"),
            ("JARVO_TOKEN", "tajny"),
        ]);
        assert_eq!(
            polecenie_ponowne(&e, false),
            "curl -fsSL https://jarvo.pl/install.sh | JARVO_ROOT='/mnt/moj dysk' JARVO_LEKKA=1 bash"
        );
        assert_eq!(
            polecenie_ponowne(&e, true),
            "$env:JARVO_ROOT = '/mnt/moj dysk'; $env:JARVO_LEKKA = '1'; irm https://jarvo.pl/install.ps1 | iex"
        );
        let e = env(&[("SSH_CONNECTION", "10.0.0.2 5555 10.0.0.9 2222"), ("USER", "ola")]);
        assert_eq!(
            tunel_ssh(&e, 9119).as_deref(),
            Some("ssh -p 2222 -L 9119:127.0.0.1:9119 ola@10.0.0.9")
        );
        assert!(!przegladarka_mozliwa(&e));
    }
}
