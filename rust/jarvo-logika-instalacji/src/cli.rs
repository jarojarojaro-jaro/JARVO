//! Polecenie `jarvo` natywnie (docs/NATYWNIE.md, N01-N17 i c4): jedno CLI na Windows, macOS i Linuksie.
//!
//! Logika wszystkich poleceń, parsera, statusu, logów i doctora jest tutaj; operacje zależne od Pythona
//! (argparse, strumienie, moduły jeszcze nieprzeniesione, sqlite3, procesy, sygnały) idą przez interfejs zwrotny
//! `Zaplecze` i `OtoczenieCli`, który wiązanie `jarvo-py` wypełnia prawdziwymi wywołaniami Pythona.

use std::any::Any;
use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fmt;
use std::fs::{self, File, OpenOptions};
use std::io::{self, Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use serde_json::{Map, Value};

use crate::chrome;
use crate::manifest;
use crate::srodowisko;
use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry, wczytaj_json};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{self, MACOS, Uklad, WINDOWS};
use jarvo_fundament::system;
use jarvo_fundament::tekst::linie as linie_pythona;

/// Tryby zgód rozmowy.
pub const TRYBY: [&str; 4] = ["auto", "projekt", "pytaj", "pelny"];
/// Wzór nazwy profilu (jak `_PROFILE_NAME_RE` w `hermes_cli/main.py`).
pub const PROFIL_WZOR: &str = r"^[a-z0-9][a-z0-9_-]{0,63}$";
/// Minimalna wersja SQLite (błąd WAL-reset naprawiony w 3.51.3).
pub const SQLITE_MIN: [i64; 3] = [3, 51, 3];
/// Porty Jarva: (nazwa, stały port albo None dla dynamicznego).
pub const PORTY: [(&str, Option<i64>); 3] = [("panel", None), ("API bramy", None), ("podgląd HQ", Some(9120))];
/// Porty, które bez działającego serwisu muszą być wolne.
pub const NASZE_PORTY: [&str; 2] = ["panel", "API bramy"];
/// Polecenia, którym reszta argumentów idzie dalej bez błędu.
pub const Z_RESZTA: [&str; 4] = ["chat", "serwis", "komputer", "sesja"];
/// Adres bootstrapu Jarva.
pub const BOOTSTRAP: &str = "https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap";
/// Rada instalacji zależna od systemu.
pub const RADA_INSTALACJI: &str = if WINDOWS {
    "Zainstaluj Jarvo jednym poleceniem: irm https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.ps1 | iex (PowerShell); w kopii repo: python -m jarvo instaluj. Inny katalog: ustaw JARVO_ROOT."
} else {
    "Zainstaluj Jarvo jednym poleceniem: curl -fsSL https://raw.githubusercontent.com/jarojarojaro-jaro/JARVO/main/jarvo/bootstrap/install.sh | bash; w kopii repo: python -m jarvo instaluj. Inny katalog: ustaw JARVO_ROOT."
};

/// Tłumaczenia argparse (użycie, opcje, błędy) po polsku.
pub const PO_POLSKU: [(&str, &str); 13] = [
    ("usage: ", "użycie: "),
    ("positional arguments", "argumenty"),
    ("options", "opcje"),
    ("optional arguments", "opcje"),
    ("show this help message and exit", "pokaż tę pomoc i zakończ"),
    ("%(prog)s: error: %(message)s\n", "%(prog)s: błąd: %(message)s\n"),
    ("unrecognized arguments: %s", "nieznane argumenty: %s"),
    ("the following arguments are required: %s", "brakuje argumentów: %s"),
    (
        "invalid choice: %(value)r (choose from %(choices)s)",
        "nieznana wartość %(value)r (do wyboru: %(choices)s)",
    ),
    (
        "argument %(argument_name)s: %(message)s",
        "argument %(argument_name)s: %(message)s",
    ),
    ("expected one argument", "brakuje wartości"),
    ("invalid %(type)s value: %(value)r", "zła wartość: %(value)r"),
    (
        "ambiguous option: %(option)s could match %(matches)s",
        "niejednoznaczna opcja %(option)s: pasuje do %(matches)s",
    ),
];

/// Tłumaczenie napisu argparse przez `PO_POLSKU`.
pub fn tlumacz_argparse(tekst: &str) -> String {
    PO_POLSKU
        .iter()
        .find(|(klucz, _)| *klucz == tekst)
        .map(|(_, wartosc)| (*wartosc).to_owned())
        .unwrap_or_else(|| tekst.to_owned())
}

/// Akcja argumentu argparse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AkcjaArg {
    Store,
    StoreTrue,
}

/// Opis pomocy argumentu argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PomocArg {
    Tekst(&'static str),
    Ukryta,
    Brak,
}

/// Typ argumentu argparse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TypArg {
    Str,
    Int,
    Profil,
}

/// Domyślna wartość argumentu argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WartoscDomyslna {
    Napis(&'static str),
    Liczba(i64),
    Prawda(bool),
    Null,
}

/// Argument jednego parsera.
#[derive(Debug, Clone)]
pub struct SpecArg {
    pub flagi: Vec<&'static str>,
    pub dest: Option<&'static str>,
    pub akcja: AkcjaArg,
    pub nargs: Option<&'static str>,
    pub metavar: Option<&'static str>,
    pub pomoc: PomocArg,
    pub domyslna: Option<WartoscDomyslna>,
    pub wybory: Option<Vec<&'static str>>,
    pub typ: TypArg,
    pub wymagane: bool,
}

/// Funkcja ustawiana jako `funkcja` polecenia w argparse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NazwaFunkcji {
    Instaluj,
    Serwis,
    Up,
    Down,
    Status,
    Panel,
    Chat,
    Logs,
    Autostart,
    Komputer,
    Doctor,
    Update,
    Uninstall,
    Wersja,
    Help,
}

/// Opis podpolecenia parsera.
#[derive(Debug, Clone)]
pub struct SpecPolecenie {
    pub nazwa: &'static str,
    pub aliasy: Vec<&'static str>,
    pub pomoc: Option<&'static str>,
    pub opis: Option<&'static str>,
    pub bez_pomocy: bool,
    pub bez_skrotow: bool,
    pub argumenty: Vec<SpecArg>,
    pub domyslna: NazwaFunkcji,
    pub po_argumentach: Vec<&'static str>,
}

/// Krok budowy parsera: podpolecenie albo moduł rodzeństwa z `dodaj_polecenia(sub)`.
#[derive(Debug, Clone)]
pub enum KrokParsera {
    Polecenie(SpecPolecenie),
    Modul(&'static str),
}

/// Deklaracja całego parsera `jarvo`.
#[derive(Debug, Clone)]
pub struct OpisParsera {
    pub prog: &'static str,
    pub opis: &'static str,
    pub argumenty: Vec<SpecArg>,
    pub kroki: Vec<KrokParsera>,
}

fn opcja(flagi: &[&'static str], pomoc: &'static str) -> SpecArg {
    SpecArg {
        flagi: flagi.to_vec(),
        dest: None,
        akcja: AkcjaArg::Store,
        nargs: None,
        metavar: None,
        pomoc: PomocArg::Tekst(pomoc),
        domyslna: None,
        wybory: None,
        typ: TypArg::Str,
        wymagane: false,
    }
}

fn flaga(flagi: &[&'static str], pomoc: PomocArg) -> SpecArg {
    SpecArg {
        flagi: flagi.to_vec(),
        dest: None,
        akcja: AkcjaArg::StoreTrue,
        nargs: None,
        metavar: None,
        pomoc,
        domyslna: None,
        wybory: None,
        typ: TypArg::Str,
        wymagane: false,
    }
}

fn pozycja(
    nazwa: &'static str,
    nargs: Option<&'static str>,
    metavar: Option<&'static str>,
    pomoc: &'static str,
) -> SpecArg {
    SpecArg {
        flagi: vec![nazwa],
        dest: None,
        akcja: AkcjaArg::Store,
        nargs,
        metavar,
        pomoc: PomocArg::Tekst(pomoc),
        domyslna: None,
        wybory: None,
        typ: TypArg::Str,
        wymagane: false,
    }
}

fn polecenie(
    nazwa: &'static str,
    pomoc: &'static str,
    opis: Option<&'static str>,
    argumenty: Vec<SpecArg>,
    domyslna: NazwaFunkcji,
) -> SpecPolecenie {
    SpecPolecenie {
        nazwa,
        aliasy: Vec::new(),
        pomoc: Some(pomoc),
        opis,
        bez_pomocy: false,
        bez_skrotow: false,
        argumenty,
        domyslna,
        po_argumentach: Vec::new(),
    }
}

/// Deklaracja parsera `jarvo` (kolejność poleceń i opisów jak w Pythonie).
pub fn specyfikacja_parsera() -> OpisParsera {
    let mut tryb = opcja(
        &["--tryb"],
        "zgody: auto = bez pytań poza chronionymi miejscami i płatnością na telefonie (domyślny), projekt = bez pytania w folderze projektu, pytaj = o każdy zapis i polecenie, pelny = bez pytań na tę sesję",
    );
    tryb.wybory = Some(TRYBY.to_vec());
    tryb.domyslna = Some(WartoscDomyslna::Napis("auto"));
    let mut profil_arg = opcja(&["--profil"], "profil agenta (domyślnie jarvo)");
    profil_arg.typ = TypArg::Profil;
    profil_arg.domyslna = Some(WartoscDomyslna::Napis("jarvo"));
    let mut wiersze = opcja(&["-n", "--wiersze"], "ile ostatnich wierszy (domyślnie 40)");
    wiersze.typ = TypArg::Int;
    let mut akcja = pozycja("akcja", None, Some("on|off|status"), "");
    akcja.pomoc = PomocArg::Brak;
    akcja.wybory = Some(vec!["on", "off", "status"]);

    let mut panel = polecenie(
        "panel",
        "otwiera panel w przeglądarce (startuje serwis, gdy trzeba); panel w sieci Tailscale: panel siec on|off|status|wyloguj, panel klucz",
        Some(
            "Samo `jarvo panel` otwiera panel na 127.0.0.1 (bez hasła). `jarvo panel siec on` dokłada nasłuch na adresie Tailscale z logowaniem kluczem jednorazowym (`jarvo panel klucz`).",
        ),
        vec![flaga(
            &["--bez-przegladarki"],
            PomocArg::Tekst("tylko uruchom i wypisz adres"),
        )],
        NazwaFunkcji::Panel,
    );
    panel.po_argumentach = vec!["panel_siec"];

    let mut chat = polecenie(
        "chat",
        "rozmowa z Jarvem w terminalu (domyślne polecenie)",
        Some("Rozmowa przez Hermesa w środowisku Jarva. Dodatkowe argumenty idą do `hermes chat` (np. --resume <id>)."),
        vec![tryb, profil_arg],
        NazwaFunkcji::Chat,
    );
    chat.bez_skrotow = true;

    let mut serwis = polecenie(
        "serwis",
        "nadzorca bramy i panelu (pierwszy plan; autostart w tle)",
        Some("Argumenty idą do nadzorcy (jarvo serwis --help)."),
        Vec::new(),
        NazwaFunkcji::Serwis,
    );
    serwis.bez_pomocy = true;

    let mut komputer = polecenie(
        "komputer",
        "Komputer Jarva: przeglądarka Jarva (on, off, status, …)",
        Some("Argumenty idą do jarvo/komputer.py (jarvo komputer --help)."),
        Vec::new(),
        NazwaFunkcji::Komputer,
    );
    komputer.bez_pomocy = true;

    let mut update = polecenie(
        "update",
        "aktualizacja do nowej wersji z GitHuba (obok starej, powrót przy błędzie)",
        Some(
            "Sprawdza wersję na GitHubie (ref instalacji, zwykle main), pobiera ją do <program>/app obok bieżącej, uruchamia jej instalator i jarvo doctor; przy błędzie wraca do poprzedniej wersji. Ta sama wersja: nic nie zmienia. Prywatna kopia repo: JARVO_TOKEN albo klucz w magazynie systemu (jarvo-github).",
        ),
        vec![
            flaga(&["--sprawdz"], PomocArg::Tekst("tylko sprawdź, czy jest nowa wersja")),
            opcja(
                &["--ref"],
                "gałąź, tag albo pełny SHA (zapamiętany dla następnych aktualizacji)",
            ),
            flaga(&["--json"], PomocArg::Tekst("wynik w JSON (CI); komunikaty na stderr")),
            flaga(
                &["--mimo-kart"],
                PomocArg::Tekst("aktualizuj mimo kart w toku (restart bramy je przerwie); bez tego update odmawia"),
            ),
            flaga(
                &["--po-kartach"],
                PomocArg::Tekst("poczekaj na koniec kart w toku (tablica lokalnie, GitHub pytany raz) i aktualizuj"),
            ),
            flaga(
                &["--pomocnik"],
                PomocArg::Tekst(
                    "pomocnik aktualizacji dla panelu: prośby z <dane>/jarvo/state/update-request (uruchamia go nadzorca)",
                ),
            ),
            flaga(&["--raz"], PomocArg::Ukryta),
        ],
        NazwaFunkcji::Update,
    );
    update.argumenty[1].metavar = Some("REF");

    let mut uninstall = polecenie(
        "uninstall",
        "odinstalowanie: stop, autostart, PATH i pliki Jarva; dane tylko z --all",
        Some(
            "Zatrzymuje Jarvo, wyłącza autostart, cofa zmiany poza katalogiem Jarva (PATH, plik startowy powłoki, polecenie jarvo) i usuwa program, logi i cache. Dane (profile, rozmowy, skarbiec, klucze) zostają, chyba że podasz --all (wtedy po pytaniu). Na końcu skan śladów.",
        ),
        vec![
            {
                let mut a = flaga(&["--all"], PomocArg::Tekst("usuń też dane (<dane>), po pytaniu"));
                a.dest = Some("wszystko");
                a
            },
            {
                let mut a = flaga(
                    &["--yes", "-y"],
                    PomocArg::Tekst("bez pytań (CI, skrypty); z --all usuwa też dane"),
                );
                a.dest = Some("tak");
                a
            },
            flaga(&["--json"], PomocArg::Tekst("raport w JSON (CI); komunikaty na stderr")),
        ],
        NazwaFunkcji::Uninstall,
    );
    uninstall.domyslna = NazwaFunkcji::Uninstall;

    let mut version = polecenie(
        "version",
        "wersja kodu Jarva i przypięty Hermes (jak --wersja)",
        None,
        Vec::new(),
        NazwaFunkcji::Wersja,
    );
    version.aliasy = vec!["wersja"];

    let mut help = polecenie(
        "help",
        "pomoc: lista poleceń albo opis jednego (jarvo help status)",
        None,
        vec![pozycja(
            "temat",
            Some("?"),
            Some("polecenie"),
            "polecenie, którego opis pokazać",
        )],
        NazwaFunkcji::Help,
    );
    help.aliasy = vec!["pomoc"];

    let mut autostart = polecenie(
        "autostart",
        "start nadzorcy po zalogowaniu: on, off, status",
        None,
        vec![akcja],
        NazwaFunkcji::Autostart,
    );
    autostart.argumenty[0].pomoc = PomocArg::Tekst("");

    let kroki = vec![
        KrokParsera::Polecenie(polecenie(
            "instaluj",
            "instalacja albo naprawa (bootstrap woła ją sam)",
            Some(
                "Instaluje albo naprawia Jarvo w katalogu z JARVO_ROOT (domyślnie %LOCALAPPDATA%\\Jarvo, ~/.jarvo albo ~/.local/share/jarvo). Drugi przebieg niczego nie zmienia.",
            ),
            vec![
                flaga(
                    &["--bez-autostartu"],
                    PomocArg::Tekst("bez startu nadzorcy po zalogowaniu"),
                ),
                flaga(
                    &["--web-lokalnie"],
                    PomocArg::Tekst("zbuduj front panelu od nowa na tym komputerze (npm), także gdy jest gotowy"),
                ),
                flaga(
                    &["--bez-startu"],
                    PomocArg::Tekst("nie uruchamiaj serwisu i nie czekaj na panel"),
                ),
                flaga(
                    &["--bez-path"],
                    PomocArg::Tekst(
                        "polecenie jarvo tylko w <korzeń>/bin, bez PATH i plików startowych powłoki (próby)",
                    ),
                ),
            ],
            NazwaFunkcji::Instaluj,
        )),
        KrokParsera::Polecenie(serwis),
        KrokParsera::Polecenie(polecenie(
            "up",
            "uruchom serwis w tle i poczekaj na panel",
            None,
            Vec::new(),
            NazwaFunkcji::Up,
        )),
        KrokParsera::Polecenie(polecenie(
            "down",
            "zatrzymaj serwis (brama kończy trwające tury); wstanie dopiero po jarvo up",
            None,
            Vec::new(),
            NazwaFunkcji::Down,
        )),
        KrokParsera::Polecenie(polecenie(
            "status",
            "czy serwis działa: brama, panel, wersje, autostart, porty",
            None,
            vec![flaga(&["--json"], PomocArg::Tekst("wynik w JSON (CI, skrypty)"))],
            NazwaFunkcji::Status,
        )),
        KrokParsera::Polecenie(panel),
        KrokParsera::Polecenie(chat),
        KrokParsera::Polecenie(polecenie(
            "logs",
            "logi nadzorcy i Hermesa",
            None,
            vec![
                pozycja(
                    "usluga",
                    Some("?"),
                    Some("usługa"),
                    "brama, panel, nadzorca, instalacja albo hermes (Hermes: hermes-agent, hermes-gateway…)",
                ),
                flaga(
                    &["-f", "--sledz"],
                    PomocArg::Tekst("pokazuj nowe wiersze na bieżąco (Ctrl+C kończy)"),
                ),
                wiersze,
            ],
            NazwaFunkcji::Logs,
        )),
        KrokParsera::Polecenie(autostart),
        KrokParsera::Modul("wiedza_cli"),
        KrokParsera::Modul("android"),
        KrokParsera::Modul("telefon"),
        KrokParsera::Modul("local_ai"),
        KrokParsera::Modul("sesje_omp"),
        KrokParsera::Modul("stan"),
        KrokParsera::Modul("os_floty_cli"),
        KrokParsera::Modul("dodatki"),
        KrokParsera::Modul("agenci"),
        KrokParsera::Polecenie(komputer),
        KrokParsera::Polecenie(polecenie(
            "doctor",
            "diagnoza instalacji z radą przy każdym wyniku",
            None,
            vec![flaga(&["--json"], PomocArg::Tekst("wynik w JSON (CI)"))],
            NazwaFunkcji::Doctor,
        )),
        KrokParsera::Polecenie(update),
        KrokParsera::Polecenie(uninstall),
        KrokParsera::Polecenie(version),
        KrokParsera::Polecenie(help),
    ];

    OpisParsera {
        prog: "jarvo",
        opis: "Jarvo natywnie: flota agentów na Twoim komputerze. Samo `jarvo` otwiera rozmowę (jarvo chat).",
        argumenty: vec![
            flaga(&["--wersja"], PomocArg::Tekst("wersja kodu Jarva i przypięty Hermes")),
            {
                let mut a = opcja(&["--korzen"], "korzeń instalacji (jak JARVO_ROOT; tylko na początku)");
                a.metavar = Some("KATALOG");
                a
            },
        ],
        kroki,
    }
}

/// Błąd wywołania `BladInstalacji` z modułu instalatora albo inny błąd rdzenia.
#[derive(Debug)]
pub enum BladInstalatora {
    Instalacji(String),
    Blad(Blad),
}

/// Wynik wywołania funkcji modułu rodzeństwa.
#[derive(Debug, Clone)]
pub enum WynikModulu<T> {
    Wynik(T),
    BrakModulu(String),
    SystemExit(Option<i32>),
}

/// Wynik próby włączenia albo wyłączenia autostartu.
#[derive(Debug, Clone)]
pub enum WynikAutostartu {
    Ok,
    BrakModulu(String),
    BladAutostartu(String),
}

/// Przerwanie czekania przez sygnał Pythona (Ctrl+C).
#[derive(Debug)]
pub enum Przerwanie {
    Przerwane,
    Blad(Blad),
}

/// Wynik wywołania funkcji polecenia w `main`.
#[derive(Debug, Clone)]
pub enum WynikFunkcji {
    Kod(i32),
    Przerwanie,
    Wyjatek { nazwa: String, tekst: String },
}

/// Wynik `main`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikMain {
    Kod(i32),
    Ponow,
}

/// Wynik uruchomienia programu z przechwyconym wyjściem.
#[derive(Debug, Clone)]
pub enum Uruchomienie {
    Stdout(String),
    BladSubprocess(String),
}

/// Wynik parsowania argumentów przez argparse.
pub enum WynikParsowania {
    Ok {
        argumenty: Box<dyn ArgumentyCli>,
        reszta: Vec<String>,
    },
    SystemExit(Option<i32>),
}

impl fmt::Debug for WynikParsowania {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            WynikParsowania::Ok { reszta, .. } => f.debug_struct("Ok").field("reszta", reszta).finish(),
            WynikParsowania::SystemExit(kod) => f.debug_tuple("SystemExit").field(kod).finish(),
        }
    }
}

/// Wynik pomocy parsera: wypisana pomoc, nieznane polecenie (lista nazw) albo polecenie `serwis`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WynikPomocy {
    Wypisano,
    Nieznane(Vec<String>),
    Serwis,
}

/// Argumenty polecenia (Namespace argparse) widziane przez rdzeń.
pub trait ArgumentyCli: Any {
    fn jako_any(&self) -> &dyn Any;
    fn polecenie(&self) -> Option<String>;
    fn wersja(&self) -> bool;
    fn bez_autostartu(&self) -> bool;
    fn web_lokalnie(&self) -> bool;
    fn bez_startu(&self) -> bool;
    fn bez_path(&self) -> bool;
    fn json(&self) -> bool;
    fn bez_przegladarki(&self) -> bool;
    fn tryb(&self) -> String;
    fn profil(&self) -> String;
    fn usluga(&self) -> Option<String>;
    fn sledz(&self) -> bool;
    fn wiersze(&self) -> Option<i64>;
    fn akcja(&self) -> Option<String>;
    fn temat(&self) -> Option<String>;
}

/// Interfejs zwrotny do obiektu `Otoczenie` Pythona i modułów rodzeństwa wołanych z `ot`.
pub trait OtoczenieCli: Any {
    fn jako_any(&self) -> &dyn Any;
    fn env(&self) -> Result<Value, Blad>;
    fn env_get(&self, klucz: &str) -> Result<Option<Value>, Blad>;
    fn env_ustaw(&self, klucz: &str, wartosc: &str) -> Result<(), Blad>;
    fn czekaj(&self, sekundy: f64) -> Result<(), Przerwanie>;
    fn sluchacz(&self, port: i64) -> Result<Option<(i64, String)>, Blad>;
    fn zapytaj_http(&self, url: &str, czas: f64) -> Result<Option<(i64, Value)>, Blad>;
    fn otworz(&self, adres: &str) -> Result<(), Blad>;
    fn na_pierwszym_planie(&self, argv: &[String], env: &Value) -> Result<Option<i32>, Blad>;
    fn instaluj(
        &self,
        u: &Uklad,
        autostart: bool,
        web_lokalnie: bool,
        start: bool,
        bez_path: bool,
    ) -> Result<i32, Blad>;
    fn instaluj_domyslne(&self, u: &Uklad) -> Result<i32, Blad>;
    fn stan_serwisu(&self, u: &Uklad) -> Result<(Option<Value>, String), Blad>;
    fn stan_panelu(&self, u: &Uklad) -> Result<(String, String), Blad>;
    fn stan_autostartu(&self, u: &Uklad) -> Result<Value, Blad>;
    fn zdejmij_zatrzymanie(&self, u: &Uklad) -> Result<(), BladInstalatora>;
    fn oznacz_zatrzymanie(&self, u: &Uklad, powod: &str) -> Result<Option<bool>, BladInstalatora>;
    fn zatrzymaj_serwis(&self, u: &Uklad, powod: &str) -> Result<bool, BladInstalatora>;
    fn uruchom_serwis(&self, u: &Uklad) -> Result<String, BladInstalatora>;
    fn czekaj_na_panel(&self, u: &Uklad) -> Result<String, BladInstalatora>;
    fn opis_obcego_portu(&self, port: i64, opis: &str) -> Result<String, Blad>;
    fn program_bezwzgledny(&self, nazwa: &str) -> Result<Option<String>, Blad>;
    fn nadzorca_main(&self, reszta: &[String]) -> Result<WynikModulu<i32>, Blad>;
    fn nadzorca_stan_z_pliku(&self, u: &Uklad) -> Result<Value, Blad>;
    fn aktualizacja_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad>;
    fn odinstalowanie_polecenie(&self, u: &Uklad, a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad>;
    fn komputer_main(&self, reszta: &[String], u: &Uklad) -> Result<WynikModulu<i32>, Blad>;
    fn hermes_argv(&self, checkout: &Path, argumenty: &[String]) -> Result<WynikModulu<Vec<String>>, Blad>;
    fn autostart_wlacz(&self, u: &Uklad) -> Result<WynikAutostartu, Blad>;
    fn autostart_wylacz(&self, u: &Uklad) -> Result<WynikAutostartu, Blad>;
    fn autostart_status(&self, u: &Uklad) -> Result<WynikModulu<Value>, Blad>;
    fn panel_siec_do_statusu(&self, u: &Uklad) -> Result<Value, Blad>;
    fn panel_siec_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;
    fn wiedza_cli_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;
    fn android_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;
    fn telefon_sprawdzenia(&self, u: &Uklad) -> Result<Vec<Value>, Blad>;
}

/// Interfejs zwrotny do biblioteki standardowej Pythona i modułów rodzeństwa wołanych bez `ot`.
pub trait Zaplecze {
    fn wypisz(&self, tekst: &str) -> Result<(), Blad>;
    fn wypisz_flush(&self, tekst: &str) -> Result<(), Blad>;
    fn wypisz_blad(&self, tekst: &str) -> Result<(), Blad>;
    fn flush_wyjscia(&self) -> Result<(), Blad>;
    fn bezpieczne_wyjscie(&self) -> Result<(), Blad>;
    fn argv_procesu(&self) -> Result<Vec<String>, Blad>;
    fn brak_konsoli(&self) -> Result<bool, Blad>;
    fn zaloz_log_bez_konsoli(&self, sciezka: &Path, argv: &[String]) -> Result<(), Blad>;
    fn getcwd(&self) -> Result<String, Blad>;
    fn ustaw_os_env(&self, nazwa: &str, wartosc: &str) -> Result<(), Blad>;
    fn tempdir(&self) -> Result<PathBuf, Blad>;
    fn strftime(&self, format: &str) -> Result<String, Blad>;
    fn log_startu(&self) -> Result<String, Blad>;
    fn odswiez_path_ps(&self) -> Result<String, Blad>;
    fn sys_version_info(&self) -> Result<(i64, i64, i64), Blad>;
    fn sys_executable(&self) -> Result<String, Blad>;
    fn sqlite_wersja(&self) -> Result<String, Blad>;
    fn sqlite_wersja_info(&self) -> Result<(i64, i64, i64), Blad>;
    fn fts5_ok(&self) -> Result<bool, Blad>;
    /// Doctor: wiersz „Python” podany przez zaplecze bez Pythona; `None` liczy z `sys_version_info` i
    /// `sys_executable` (PyO3 bez zmian).
    fn python_doctor(&self, _u: &Uklad) -> Result<Option<Value>, Blad> {
        Ok(None)
    }
    /// Doctor: pierwszy wiersz „SQLite” podany przez zaplecze bez Pythona; `None` liczy z `sqlite_wersja`,
    /// `sqlite_wersja_info` i `fts5_ok` (PyO3 bez zmian).
    fn sqlite_doctor(&self, _u: &Uklad) -> Result<Option<Value>, Blad> {
        Ok(None)
    }
    fn uruchom_argv(&self, argv: &[String]) -> Result<Uruchomienie, Blad>;
    fn parsuj(&self, argv: &[String]) -> Result<WynikParsowania, Blad>;
    fn blad_argumentow(&self, tekst: &str) -> Result<i32, Blad>;
    fn pomoc(&self, temat: Option<&str>) -> Result<WynikPomocy, Blad>;
    fn uruchom_funkcje(
        &self,
        a: &dyn ArgumentyCli,
        u: &Uklad,
        reszta: &[String],
        ot: &dyn OtoczenieCli,
    ) -> Result<WynikFunkcji, Blad>;
    fn ignoruj_sigint(&self) -> Result<(), Blad>;
    fn przywroc_sigint(&self) -> Result<(), Blad>;
    fn popen_wait(&self, argv: &[String], env: &Value) -> Result<i32, Blad>;
    fn execvpe(&self, argv: &[String], env: &Value) -> Result<(), Blad>;
    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad>;
    fn wersja_aplikacji(&self, app: &Path) -> Result<String, Blad>;
    fn ustawienia(&self, u: &Uklad) -> Result<Vec<(String, String)>, Blad>;
    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad>;
    fn head_gita(&self, katalog: &Path) -> Result<Option<String>, Blad>;
    fn katalog_aliasow(&self, env: &Value) -> Result<Option<PathBuf>, Blad>;
    fn czytaj_env(&self, plik: &Path) -> Result<Value, Blad>;
    fn klucz_api_dobry(&self, klucz: &Value) -> Result<bool, Blad>;
    fn port_api(&self, u: &Uklad, env: &Value) -> Result<i64, Blad>;
    fn port_panelu(&self, env: &Value) -> Result<i64, Blad>;
    fn adres_panelu(&self, env: &Value) -> Result<String, Blad>;
    fn port_zajety(&self, port: i64) -> Result<bool, Blad>;
    fn sprawdz_miejsce(&self, u: &Uklad) -> Result<Value, Blad>;
    fn zatrzymanie(&self, u: &Uklad) -> Result<Option<Value>, Blad>;
    fn rada_autostartu(&self, start: bool) -> Result<String, Blad>;
    fn dodatki_stan(&self, u: &Uklad) -> Result<Value, Blad>;
    fn dodatki_opis(&self, profil: &Value) -> Result<String, Blad>;
    fn dodatki_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad>;
    fn panel_siec_opis_do_statusu(&self, r: Option<&Value>) -> Result<Option<String>, Blad>;
    fn bin_floty_sprawdz(&self, u: &Uklad) -> Result<Value, Blad>;
    fn bin_floty_na_zywo(&self) -> Result<Vec<String>, Blad>;
    fn zgody_cli_sprawdzenie(&self, u: &Uklad) -> Result<Value, Blad>;
    fn zgody_cli_sprawdzenie_ladowania(&self, u: &Uklad) -> Result<Value, Blad>;
}

fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa),
        inne => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute '{metoda}'", typ_pythona(inne)),
        )),
    }
}

fn element_ref<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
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

fn get_nie_none<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, Blad> {
    let mapa = jako_mapa(v, "get")?;
    Ok(mapa.get(klucz).filter(|x| !matches!(**x, Value::Null)))
}

fn get_tekst(v: &Value, klucz: &str) -> Result<String, Blad> {
    let mapa = jako_mapa(v, "get")?;
    Ok(mapa.get(klucz).map(tekst_pythona).unwrap_or_else(|| "None".to_owned()))
}

fn get_tekst_domyslna(v: &Value, klucz: &str, domyslna: &str) -> Result<String, Blad> {
    let mapa = jako_mapa(v, "get")?;
    Ok(mapa
        .get(klucz)
        .map(tekst_pythona)
        .unwrap_or_else(|| domyslna.to_owned()))
}

fn sciezka_z_wartosci(v: &Value) -> Result<PathBuf, Blad> {
    match v {
        Value::String(s) => Ok(system::pathlib(OsStr::new(s))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
        )),
    }
}

fn env_do_mapy(v: &Value, nazwy: &[&str]) -> Result<HashMap<String, OsString>, Blad> {
    let mapa = jako_mapa(v, "get")?;
    let mut wynik = HashMap::new();
    for nazwa in nazwy {
        if let Some(w) = mapa.get(*nazwa) {
            let os = if prawdziwa(w) {
                match w {
                    Value::String(s) => OsString::from(s),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(inne)),
                        ));
                    }
                }
            } else {
                OsString::new()
            };
            wynik.insert((*nazwa).to_owned(), os);
        }
    }
    Ok(wynik)
}

fn opis_oserror(e: &io::Error) -> String {
    if let Some(kod) = e.raw_os_error() {
        let opis = system::opis_bledu(kod);
        if !opis.is_empty() {
            return opis;
        }
    }
    e.to_string()
}

fn czy_lapany_wartosc(blad: &Blad) -> bool {
    match blad {
        Blad::System { .. } | Blad::Utf8 { .. } | Blad::Json { .. } => true,
        Blad::Komunikat { rodzaj, .. } => matches!(
            rodzaj,
            Rodzaj::ZlaWartosc
                | Rodzaj::BrakKlucza
                | Rodzaj::System
                | Rodzaj::BrakPliku
                | Rodzaj::PlikIstnieje
                | Rodzaj::Zajety
        ),
    }
}

fn jako_int_py(v: &Value) -> Option<i64> {
    match v {
        Value::Number(n) => n.as_i64(),
        Value::Bool(b) => Some(if *b { 1 } else { 0 }),
        _ => None,
    }
}

fn iterowalne(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::String(s) => Ok(s.chars().map(|c| Value::String(c.to_string())).collect()),
        Value::Object(mapa) => Ok(mapa.keys().map(|k| Value::String(k.clone())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn czy_bezwzgledna(s: &str) -> bool {
    if WINDOWS {
        let b = s.as_bytes();
        if b.first().is_some_and(|&c| c == b'\\' || c == b'/') {
            return true;
        }
        b.len() >= 3 && b[0].is_ascii_alphabetic() && b[1] == b':' && (b[2] == b'\\' || b[2] == b'/')
    } else {
        s.starts_with('/')
    }
}

fn plik_istnieje(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_file()).unwrap_or(false)
}

fn katalog_istnieje(p: &Path) -> bool {
    fs::metadata(p).map(|m| m.is_dir()).unwrap_or(false)
}

fn pierwsze(s: &str, n: usize) -> String {
    s.chars().take(n).collect()
}

fn casefold(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len());
    for z in s.chars() {
        match z {
            'ß' | 'ẞ' => wynik.push_str("ss"),
            'İ' => wynik.push_str("i\u{307}"),
            'ς' => wynik.push('σ'),
            'µ' => wynik.push('μ'),
            'ﬀ' => wynik.push_str("ff"),
            'ﬁ' => wynik.push_str("fi"),
            'ﬂ' => wynik.push_str("fl"),
            'ﬃ' => wynik.push_str("ffi"),
            'ﬄ' => wynik.push_str("ffl"),
            _ => wynik.extend(z.to_lowercase()),
        }
    }
    wynik
}

/// Nazwa profilu jak `_profil` z argparse: małe litery, cyfry, `-` i `_`, do 64 znaków.
pub fn profil(wartosc: &str) -> Result<String, String> {
    let w = casefold(system::py_strip(wartosc));
    let ok = {
        let mut znaki = w.chars();
        match znaki.next() {
            Some(c) if c.is_ascii_lowercase() || c.is_ascii_digit() => {
                let reszta: Vec<char> = znaki.collect();
                reszta.len() <= 63
                    && reszta
                        .iter()
                        .all(|z| z.is_ascii_lowercase() || z.is_ascii_digit() || *z == '_' || *z == '-')
            }
            _ => false,
        }
    };
    if ok {
        Ok(w)
    } else {
        Err(format!(
            "{} to nie nazwa profilu (małe litery, cyfry, - i _)",
            system::repr_napisu(&w)
        ))
    }
}

/// Nagłówek pliku logu procesu bez konsoli.
pub fn naglowek_logu(argv: &[String], czas: &str, pid: i64) -> String {
    format!("=== {czas} jarvo {} (PID {pid}, bez konsoli)\n", argv.join(" "))
}

fn stem_py(p: &Path) -> String {
    let nazwa = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
    if let Some(idx) = nazwa.rfind('.')
        && idx > 0
    {
        return nazwa[..idx].to_owned();
    }
    nazwa
}

fn wstaw_log(wynik: &mut Vec<(String, PathBuf)>, klucz: String, sciezka: PathBuf) {
    if let Some((_, p)) = wynik.iter_mut().find(|(k, _)| *k == klucz) {
        *p = sciezka;
    } else {
        wynik.push((klucz, sciezka));
    }
}

fn zbierz_logi(katalog: &Path, prefiks: &str, wynik: &mut Vec<(String, PathBuf)>) {
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return;
    };
    let mut znalezione: Vec<PathBuf> = Vec::new();
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if nazwa.ends_with(".log") {
            znalezione.push(katalog.join(wpis.file_name()));
        }
    }
    znalezione.sort_by_key(|p| p.to_string_lossy().into_owned());
    for p in znalezione {
        let klucz = format!("{prefiks}{}", stem_py(&p));
        wstaw_log(wynik, klucz, p);
    }
}

/// Logi nadzorcy i usług (`<logi>/*.log`) i Hermesa (`<dane>/logs/*.log` jako `hermes-<nazwa>`).
pub fn pliki_logow(u: &Uklad) -> Vec<(String, PathBuf)> {
    let mut logi = Vec::new();
    if u.logi.is_dir() {
        zbierz_logi(&u.logi, "", &mut logi);
    }
    let hermes = u.dane.join("logs");
    if hermes.is_dir() {
        zbierz_logi(&hermes, "hermes-", &mut logi);
    }
    logi
}

/// Ostatnie `n` wierszy pliku bez czytania całości.
pub fn ogon(p: &Path, n: i64) -> Result<Vec<String>, Blad> {
    let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
    if n <= 0 {
        return Ok(Vec::new());
    }
    let n = usize::try_from(n).unwrap_or(usize::MAX);
    let koniec = plik.seek(SeekFrom::End(0)).map_err(|e| Blad::systemu(e, p))?;
    let mut pozycja = koniec;
    let mut dane: Vec<u8> = Vec::new();
    let blok: u64 = 1 << 16;
    while pozycja > 0 && dane.iter().filter(|&&b| b == b'\n').count() <= n {
        let start = pozycja.saturating_sub(blok);
        plik.seek(SeekFrom::Start(start)).map_err(|e| Blad::systemu(e, p))?;
        let mut bufor = vec![0u8; (pozycja - start) as usize];
        plik.read_exact(&mut bufor).map_err(|e| Blad::systemu(e, p))?;
        bufor.extend_from_slice(&dane);
        dane = bufor;
        pozycja = start;
    }
    let tekst = String::from_utf8_lossy(&dane);
    let linie = linie_pythona(&tekst);
    let start = linie.len().saturating_sub(n);
    Ok(linie[start..].iter().map(|wiersz| (*wiersz).to_owned()).collect())
}

/// Wynik doctora: słownik z polami nazwa, stan, opis, rada.
pub fn wynik(nazwa: &str, stan: &str, opis: &str, rada: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("nazwa".to_owned(), Value::String(nazwa.to_owned()));
    mapa.insert("stan".to_owned(), Value::String(stan.to_owned()));
    mapa.insert("opis".to_owned(), Value::String(opis.to_owned()));
    mapa.insert("rada".to_owned(), Value::String(rada.to_owned()));
    Value::Object(mapa)
}

/// Porównanie krotki wersji jak w Pythonie: `tuple(wersja) >= (3, 51, 3)`.
pub fn sqlite_ok(wersja: &[i64]) -> bool {
    let min = SQLITE_MIN;
    for i in 0..wersja.len().min(min.len()) {
        if wersja[i] != min[i] {
            return wersja[i] > min[i];
        }
    }
    wersja.len() >= min.len()
}

/// `bool(srodowisko.biezace(u).get("app"))`.
pub fn zainstalowane(u: &Uklad) -> bool {
    let biez = srodowisko::biezace(u);
    match biez {
        Value::Object(mapa) => mapa.get("app").map(prawdziwa).unwrap_or(false),
        _ => false,
    }
}

/// `_zdejmij_korzen`: `--korzen` na początku argv.
pub fn zdejmij_korzen(argv: Vec<String>) -> (Option<String>, Vec<String>) {
    if argv.len() >= 2 && argv[0] == "--korzen" {
        return (Some(argv[1].clone()), argv[2..].to_vec());
    }
    if let Some(pierwszy) = argv.first()
        && pierwszy.starts_with("--korzen=")
    {
        let wartosc = pierwszy.split_once('=').map(|(_, w)| w.to_owned()).unwrap_or_default();
        return (Some(wartosc), argv[1..].to_vec());
    }
    (None, argv)
}

/// `_przygotuj_proces`: na Windows wyłącza szukanie programów w katalogu bieżącym.
pub fn przygotuj_proces(z: &dyn Zaplecze) -> Result<(), Blad> {
    if WINDOWS {
        z.ustaw_os_env("NoDefaultCurrentDirectoryInExePath", "1")?;
    }
    Ok(())
}

/// `_bezpieczne_wyjscie`: polskie znaki nie wywracają wyjścia w obcej stronie kodowej.
pub fn bezpieczne_wyjscie(z: &dyn Zaplecze) -> Result<(), Blad> {
    z.bezpieczne_wyjscie()
}

/// `_ustal_korzen`: `--korzen` albo JARVO_ROOT jako ścieżka bezwzględna.
pub fn ustal_korzen(
    ot: &dyn OtoczenieCli,
    korzen: Option<&str>,
    prawdziwy: bool,
    z: &dyn Zaplecze,
) -> Result<(), Blad> {
    let z_korzenia = korzen.filter(|k| !k.is_empty()).map(str::to_owned);
    let wartosc = match z_korzenia {
        Some(k) => Some(k),
        None => match ot.env_get("JARVO_ROOT")? {
            Some(v) if prawdziwa(&v) => Some(tekst_pythona(&v)),
            _ => None,
        },
    };
    let Some(wartosc) = wartosc else {
        return Ok(());
    };
    let rozwinieta = system::rozwin_dom_os(OsStr::new(&wartosc));
    let pelna = system::abspath(&rozwinieta).map_err(Blad::bez_sciezki)?;
    let tekst = pelna.as_os_str().to_string_lossy().into_owned();
    ot.env_ustaw("JARVO_ROOT", &tekst)?;
    if prawdziwy {
        z.ustaw_os_env("JARVO_ROOT", &tekst)?;
    }
    Ok(())
}

/// `_uklad`: układ katalogów, bez tworzenia korzenia dla poleceń innych niż instaluj i up.
pub fn uklad(ot: &dyn OtoczenieCli, polecenie: Option<&str>, z: &dyn Zaplecze) -> Result<Option<Uklad>, Blad> {
    let env = ot.env()?;
    let mapa = env_do_mapy(&env, &sciezki::ZMIENNE_UKLADU)?;
    let blad = match sciezki::uklad(&mapa) {
        Ok(u) => return Ok(Some(u)),
        Err(e) => e,
    };
    let root = sciezki::korzen(&mapa)?;
    let blad = if !root.exists() {
        if !matches!(polecenie, Some("instaluj") | Some("up")) {
            let zl = |nazwa: &str| system::pathlib(root.join(nazwa).as_os_str());
            return Ok(Some(Uklad {
                root: root.clone(),
                program: zl("program"),
                dane: zl("dane"),
                stan: zl("stan"),
                logi: zl("logi"),
                cache: zl("cache"),
                build: zl("build"),
            }));
        }
        if let Err(e) = fs::create_dir_all(&root) {
            Blad::systemu(e, &root)
        } else {
            match sciezki::uklad(&mapa) {
                Ok(u) => return Ok(Some(u)),
                Err(e) => e,
            }
        }
    } else {
        blad
    };
    z.wypisz_blad(&format!("BŁĄD: {blad}"))?;
    Ok(None)
}

/// `_log_bez_konsoli`: `<logi>/serwis-start.log` instalacji albo plik w katalogu tymczasowym.
pub fn log_bez_konsoli(env: &Value, z: &dyn Zaplecze) -> Result<PathBuf, Blad> {
    let mapa = env_do_mapy(env, &sciezki::ZMIENNE_UKLADU)?;
    match sciezki::uklad(&mapa) {
        Ok(u) => {
            if u.root.is_dir() {
                let start = z.log_startu()?;
                return Ok(system::pathlib(u.logi.join(start).as_os_str()));
            }
        }
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Uklad, ..
        }) => {}
        Err(e) => return Err(e),
    }
    Ok(system::pathlib(z.tempdir()?.join("jarvo-serwis-start.log").as_os_str()))
}

/// `_brak_instalacji`: komunikat o braku instalacji i kod 1.
pub fn brak_instalacji(u: &Uklad, z: &dyn Zaplecze) -> Result<i32, Blad> {
    z.wypisz_blad(&format!(
        "Jarvo nie jest zainstalowane w {}.\n{}",
        tekst_sciezki(&u.root),
        RADA_INSTALACJI
    ))?;
    Ok(1)
}

/// `polecenie_wersja`: wersja kodu Jarva i przypięty Hermes.
pub fn polecenie_wersja(u: &Uklad, z: &dyn Zaplecze) -> Result<i32, Blad> {
    let app = z.katalog_aplikacji(u)?;
    let hermes = match manifest::hermes(&app) {
        Ok(pin) => {
            let wersja = get_tekst(&pin, "wersja")?;
            let tag = get_tekst(&pin, "tag")?;
            let commit = get_tekst(&pin, "commit")?;
            format!("Hermes {wersja} ({tag}, {})", pierwsze(&commit, 7))
        }
        Err(e) if czy_lapany_wartosc(&e) => "Hermes: brak manifestu".to_owned(),
        Err(e) => return Err(e),
    };
    let wersja = z.wersja_aplikacji(&app)?;
    z.wypisz(&format!("Jarvo {wersja} ({}); {hermes}", tekst_sciezki(&app)))?;
    Ok(0)
}

/// `polecenie_help`: pomoc całości albo jednego polecenia (jeden parser na całe polecenie).
pub fn polecenie_help(a: &dyn ArgumentyCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    let temat = a.temat().filter(|t| !t.is_empty());
    match z.pomoc(temat.as_deref())? {
        WynikPomocy::Wypisano => Ok(0),
        WynikPomocy::Serwis => {
            z.wypisz("jarvo serwis: nadzorca bramy i panelu. Jego opcje: jarvo serwis --help")?;
            Ok(0)
        }
        WynikPomocy::Nieznane(mut nazwy) => {
            nazwy.sort();
            z.wypisz_blad(&format!(
                "Nie znam polecenia {}. Są: {}.",
                system::repr_napisu(temat.as_deref().unwrap_or("")),
                nazwy.join(", ")
            ))?;
            Ok(2)
        }
    }
}

/// `polecenie_instaluj`: instalacja albo naprawa.
pub fn polecenie_instaluj(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli) -> Result<i32, Blad> {
    ot.instaluj(u, !a.bez_autostartu(), a.web_lokalnie(), !a.bez_startu(), a.bez_path())
}

/// `polecenie_serwis`: nadzorca na pierwszym planie.
pub fn polecenie_serwis(reszta: &[String], ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    match ot.nadzorca_main(reszta)? {
        WynikModulu::Wynik(k) => Ok(k),
        WynikModulu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu nadzorcy ({e}). Instalacja jest niepełna: uruchom ją ponownie."
            ))?;
            Ok(1)
        }
        WynikModulu::SystemExit(kod) => Ok(kod.unwrap_or(0)),
    }
}

/// `polecenie_update`: aktualizacja do nowej wersji z GitHuba.
pub fn polecenie_update(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    if !zainstalowane(u) {
        return brak_instalacji(u, z);
    }
    match ot.aktualizacja_polecenie(u, a)? {
        WynikModulu::Wynik(k) => Ok(k),
        WynikModulu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu aktualizacji ({e}). Uruchom polecenie instalacji ponownie."
            ))?;
            Ok(1)
        }
        WynikModulu::SystemExit(kod) => Ok(kod.unwrap_or(0)),
    }
}

/// `polecenie_uninstall`: odinstalowanie.
pub fn polecenie_uninstall(
    u: &Uklad,
    a: &dyn ArgumentyCli,
    ot: &dyn OtoczenieCli,
    z: &dyn Zaplecze,
) -> Result<i32, Blad> {
    match ot.odinstalowanie_polecenie(u, a)? {
        WynikModulu::Wynik(k) => Ok(k),
        WynikModulu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu odinstalowania ({e}). Uruchom polecenie instalacji ponownie albo usuń {} ręcznie.",
                tekst_sciezki(&u.root)
            ))?;
            Ok(1)
        }
        WynikModulu::SystemExit(kod) => Ok(kod.unwrap_or(0)),
    }
}

/// `polecenie_komputer`: Komputer Jarva.
pub fn polecenie_komputer(u: &Uklad, reszta: &[String], ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    match ot.komputer_main(reszta, u)? {
        WynikModulu::Wynik(k) => Ok(k),
        WynikModulu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu Komputera ({e}). Uruchom polecenie instalacji ponownie."
            ))?;
            Ok(1)
        }
        WynikModulu::SystemExit(kod) => Ok(kod.unwrap_or(0)),
    }
}

/// Program interaktywny w tym terminalu.
pub fn uruchom_na_pierwszym_planie(argv: &[String], env: &Value, z: &dyn Zaplecze) -> Result<i32, Blad> {
    z.flush_wyjscia()?;
    if !WINDOWS {
        z.execvpe(argv, env)?;
        return Ok(0);
    }
    z.ignoruj_sigint()?;
    let wynik = z.popen_wait(argv, env);
    z.przywroc_sigint()?;
    wynik
}

/// `polecenie_chat`: rozmowa z Jarvem w terminalu.
pub fn polecenie_chat(
    u: &Uklad,
    a: &dyn ArgumentyCli,
    reszta: &[String],
    ot: &dyn OtoczenieCli,
    z: &dyn Zaplecze,
) -> Result<i32, Blad> {
    let biez = srodowisko::biezace(u);
    let hermes_val = match &biez {
        Value::Object(mapa) => mapa.get("hermes").cloned(),
        _ => None,
    };
    let Some(hermes_val) = hermes_val.filter(prawdziwa) else {
        return brak_instalacji(u, z);
    };
    let profil = a.profil();
    if profil != "default" && !u.dane.join("profiles").join(&profil).is_dir() {
        z.wypisz_blad(&format!(
            "Profil {profil} nie jest jeszcze zainstalowany (profile floty instaluje etap E4). Rozmowa z samym Hermesem: jarvo chat --profil default"
        ))?;
        return Ok(1);
    }
    let env = ot.env()?;
    let mut env = srodowisko::srodowisko(u, &env, None, None, None)?;
    let folder = z.getcwd()?;
    {
        let Value::Object(mapa) = &mut env else {
            return Err(Blad::komunikat(Rodzaj::ZlyTyp, "srodowisko: oczekiwano słownika"));
        };
        mapa.remove("HERMES_YOLO_MODE");
        mapa.insert("JARVO_TRYB_ZGOD".to_owned(), Value::String(a.tryb()));
        mapa.insert("JARVO_FOLDER_PROJEKTU".to_owned(), Value::String(folder.clone()));
        let sep = if WINDOWS { ";" } else { ":" };
        let dane = tekst_sciezki(&u.dane);
        let mut czesci = Vec::new();
        for x in [dane, folder] {
            if !czesci.contains(&x) {
                czesci.push(x);
            }
        }
        mapa.insert("HERMES_WRITE_SAFE_ROOT".to_owned(), Value::String(czesci.join(sep)));
    }
    let checkout = sciezka_z_wartosci(&hermes_val)?;
    let mut argumenty = vec!["-p".to_owned(), profil, "chat".to_owned()];
    if a.tryb() == "pelny" {
        argumenty.push("--yolo".to_owned());
    }
    argumenty.extend(reszta.iter().cloned());
    let argv = match ot.hermes_argv(&checkout, &argumenty)? {
        WynikModulu::Wynik(lista) => lista,
        WynikModulu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu Hermesa ({e}). Uruchom instalację ponownie."
            ))?;
            return Ok(1);
        }
        WynikModulu::SystemExit(kod) => return Ok(kod.unwrap_or(0)),
    };
    if let Some(kod) = ot.na_pierwszym_planie(&argv, &env)? {
        return Ok(kod);
    }
    uruchom_na_pierwszym_planie(&argv, &env, z)
}

/// `_serwis_z_panelem`: adres działającego panelu albo uruchomienie serwisu w tle.
pub fn serwis_z_panelem(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<Option<String>, Blad> {
    match ot.zdejmij_zatrzymanie(u) {
        Ok(()) => {}
        Err(BladInstalatora::Instalacji(e)) => {
            z.wypisz_blad(&format!("BŁĄD: {e}"))?;
            return Ok(None);
        }
        Err(BladInstalatora::Blad(b)) => return Err(b),
    }
    let env = ot.env()?;
    let adres = z.adres_panelu(&env)?;
    let (panel, opis) = ot.stan_panelu(u)?;
    if panel == "nasz" {
        return Ok(Some(adres));
    }
    let (stan, powod) = ot.stan_serwisu(u)?;
    if stan.is_none() && powod.starts_with("brak modułu") {
        z.wypisz_blad(&format!("BŁĄD: {powod}. Uruchom instalację ponownie."))?;
        return Ok(None);
    }
    if panel == "obcy" {
        let port = z.port_panelu(&env)?;
        let opis_portu = ot.opis_obcego_portu(port, &opis)?;
        z.wypisz_blad(&format!("BŁĄD: {opis_portu}"))?;
        return Ok(None);
    }
    if stan.is_none() {
        z.wypisz("Serwis nie działa: uruchamiam go…")?;
        match ot.uruchom_serwis(u) {
            Ok(opis_serwisu) => z.wypisz(&format!("Serwis uruchomiony {opis_serwisu}."))?,
            Err(BladInstalatora::Instalacji(e)) => {
                z.wypisz_blad(&format!("BŁĄD: {e}"))?;
                return Ok(None);
            }
            Err(BladInstalatora::Blad(b)) => return Err(b),
        }
    }
    match ot.czekaj_na_panel(u) {
        Ok(adres) => Ok(Some(adres)),
        Err(BladInstalatora::Instalacji(e)) => {
            z.wypisz_blad(&format!("BŁĄD: {e}"))?;
            Ok(None)
        }
        Err(BladInstalatora::Blad(b)) => Err(b),
    }
}

/// `polecenie_panel`: otwarcie panelu w przeglądarce.
pub fn polecenie_panel(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    if !zainstalowane(u) {
        return brak_instalacji(u, z);
    }
    let Some(adres) = serwis_z_panelem(u, ot, z)? else {
        return Ok(1);
    };
    z.wypisz(&format!("Panel: {adres}"))?;
    if !a.bez_przegladarki() {
        ot.otworz(&adres)?;
    }
    Ok(0)
}

/// `polecenie_up`: start serwisu i czekanie na panel, a bez instalacji instalacja.
pub fn polecenie_up(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    if !zainstalowane(u) {
        z.wypisz(&format!(
            "Jarvo nie jest zainstalowane w {}: instaluję (jak `jarvo instaluj`).",
            tekst_sciezki(&u.root)
        ))?;
        let kod = ot.instaluj_domyslne(u)?;
        if kod == 0 {
            let adres = z.adres_panelu(&ot.env()?)?;
            z.wypisz(&format!("Jarvo działa. Panel: {adres}"))?;
        }
        return Ok(kod);
    }
    let Some(adres) = serwis_z_panelem(u, ot, z)? else {
        return Ok(1);
    };
    z.wypisz(&format!("Jarvo działa. Panel: {adres}"))?;
    Ok(0)
}

/// `polecenie_down`: zatrzymanie serwisu ze znacznikiem zatrzymania.
pub fn polecenie_down(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    if !u.stan.is_dir() {
        z.wypisz("Serwis nie działa (Jarvo nie jest zainstalowane w tym katalogu).")?;
        return Ok(0);
    }
    let (stan, powod) = ot.stan_serwisu(u)?;
    let zna: Option<bool> = match ot.oznacz_zatrzymanie(u, "jarvo down") {
        Ok(v) => v,
        Err(BladInstalatora::Instalacji(e)) => {
            z.wypisz_blad(&format!("Uwaga: {e}."))?;
            None
        }
        Err(BladInstalatora::Blad(b)) => return Err(b),
    };
    match &stan {
        None => z.wypisz(&format!("Serwis nie działa ({powod})."))?,
        Some(_) => {
            z.wypisz("Zatrzymuję serwis (brama kończy trwające tury)…")?;
            match ot.zatrzymaj_serwis(u, "jarvo down") {
                Ok(_) => {}
                Err(BladInstalatora::Instalacji(e)) => {
                    z.wypisz_blad(&format!("BŁĄD: {e}"))?;
                    return Ok(1);
                }
                Err(BladInstalatora::Blad(b)) => return Err(b),
            }
            z.wypisz("Serwis zatrzymany.")?;
        }
    }
    if zna == Some(true) {
        z.wypisz("Nie wstanie sam, także z autostartu, dopóki nie wpiszesz `jarvo up` albo `jarvo panel`.")?;
    } else if zna == Some(false) {
        z.wypisz(
            "Uwaga: ta wersja nadzorcy nie zna znacznika zatrzymania, więc autostart może go podnieść (Windows: zapasowe wyzwalacze co 5 minut). Wznowienie: jarvo up; na stałe bez startu: jarvo autostart off.",
        )?;
    }
    Ok(0)
}

/// `_porty`: porty panelu, API bramy i podglądu HQ.
pub fn porty(u: &Uklad, env: &Value, z: &dyn Zaplecze) -> Result<Vec<(String, i64)>, Blad> {
    let dynamiczne_panel = z.port_panelu(env)?;
    let dynamiczne_api = z.port_api(u, env)?;
    let dynamiczne = [("panel", dynamiczne_panel), ("API bramy", dynamiczne_api)];
    let mut wynik = Vec::new();
    for (nazwa, port) in PORTY {
        let wartosc = match port {
            Some(p) if p != 0 => p,
            _ => dynamiczne
                .iter()
                .find(|(n, _)| *n == nazwa)
                .map(|(_, p)| *p)
                .unwrap_or(0),
        };
        wynik.push((nazwa.to_owned(), wartosc));
    }
    Ok(wynik)
}

/// `stan_nakladki`: nakładka prywatna ostatniego buildu floty.
pub fn stan_nakladki(u: &Uklad) -> Option<Value> {
    let plik = system::pathlib(u.build.join("BUILD.json").as_os_str());
    let dane = wczytaj_json(&plik);
    let mapa = dane.as_object()?;
    let n = mapa.get("nakladka")?;
    let n_mapa = n.as_object()?;
    if n_mapa.get("sciezka").map(prawdziwa).unwrap_or(false) {
        Some(n.clone())
    } else {
        None
    }
}

/// `_pidy_jarva`: PID-y nadzorcy i jego usług z kanału nadzorcy.
pub fn pidy_jarva(stan: &Value) -> HashSet<i64> {
    let mut pidy = HashSet::new();
    let Some(mapa) = stan.as_object() else {
        return pidy;
    };
    if let Some(Value::Object(n)) = mapa.get("nadzorca")
        && let Some(p) = n.get("pid").and_then(jako_int_py)
    {
        pidy.insert(p);
    }
    if let Some(Value::Object(uslugi)) = mapa.get("uslugi") {
        for us in uslugi.values() {
            let Value::Object(u) = us else {
                continue;
            };
            if let Some(p) = u.get("pid").and_then(jako_int_py) {
                pidy.insert(p);
            }
            if let Some(pidy_val) = u.get("pidy")
                && prawdziwa(pidy_val)
                && let Value::Array(lista) = pidy_val
            {
                for x in lista {
                    if let Some(p) = jako_int_py(x) {
                        pidy.insert(p);
                    }
                }
            }
        }
    }
    pidy
}

/// `_opis_uslug`: usługi nadzorcy w wierszach statusu.
pub fn opis_uslug(stan: &Value) -> Result<Vec<String>, Blad> {
    let mapa = jako_mapa(stan, "get")?;
    let uslugi_val = mapa.get("uslugi").cloned().unwrap_or(Value::Null);
    let uslugi: Vec<Value> = if let Value::Object(obj) = &uslugi_val {
        let mut lista = Vec::new();
        for (k, v) in obj {
            let mut wpis = Map::new();
            wpis.insert("nazwa".to_owned(), Value::String(k.clone()));
            if let Value::Object(m) = v {
                for (kk, vv) in m {
                    wpis.insert(kk.clone(), vv.clone());
                }
            } else {
                wpis.insert("stan".to_owned(), v.clone());
            }
            lista.push(Value::Object(wpis));
        }
        lista
    } else if let Value::Array(lista) = &uslugi_val {
        lista.clone()
    } else {
        let mut wynik = Vec::new();
        for (k, v) in mapa {
            if !matches!(v, Value::Object(_) | Value::Array(_)) {
                wynik.push(format!("    {k}: {}", tekst_pythona(v)));
            }
        }
        return Ok(wynik);
    };
    let mut wiersze = Vec::new();
    for us in uslugi {
        let Value::Object(us) = us else {
            continue;
        };
        let mut czesci = vec![us.get("stan").map(tekst_pythona).unwrap_or_else(|| "?".to_owned())];
        if matches!(us.get("gotowa"), Some(Value::Bool(true))) {
            czesci.push("gotowa".to_owned());
        }
        for (klucz, etykieta) in [
            ("pid", "PID"),
            ("ostatni_kod", "kod"),
            ("kod", "kod"),
            ("restarty", "restarty"),
            ("powod", "powód"),
        ] {
            let wartosc = us.get(klucz);
            let pomijac = match wartosc {
                None | Some(Value::Null) => true,
                Some(Value::String(s)) if s.is_empty() => true,
                Some(v) if (klucz == "pid" || klucz == "restarty") && !prawdziwa(v) => true,
                _ => false,
            };
            if pomijac {
                continue;
            }
            if let Some(v) = wartosc {
                czesci.push(format!("{etykieta} {}", tekst_pythona(v)));
            }
        }
        let nazwa = us.get("nazwa").map(tekst_pythona).unwrap_or_else(|| "?".to_owned());
        wiersze.push(format!("    {nazwa}: {}", czesci.join(", ")));
    }
    Ok(wiersze)
}

/// `_opis_autostartu`: wiersz autostartu w statusie.
pub fn opis_autostartu(a: &Value) -> Result<String, Blad> {
    let mapa = jako_mapa(a, "get")?;
    if matches!(mapa.get("sprawdzony"), Some(Value::Bool(false))) {
        let powod = get_tekst_domyslna(a, "powod", "?")?;
        return Ok(format!("nie sprawdzony ({powod})"));
    }
    if let Some(opis) = mapa.get("opis")
        && prawdziwa(opis)
    {
        return Ok(tekst_pythona(element_ref(a, "opis")?));
    }
    if let Some(wl) = mapa.get("wlaczony") {
        return Ok(if prawdziwa(wl) {
            "włączony".to_owned()
        } else {
            "wyłączony (jarvo autostart on)".to_owned()
        });
    }
    let tekst = mapa
        .iter()
        .map(|(k, v)| format!("{k}: {}", tekst_pythona(v)))
        .collect::<Vec<_>>()
        .join(", ");
    Ok(if tekst.is_empty() { "?".to_owned() } else { tekst })
}

/// `_opis_panelu`: wiersz panelu w statusie.
pub fn opis_panelu(p: &Value) -> Result<String, Blad> {
    let mapa = jako_mapa(p, "get")?;
    match mapa.get("stan").and_then(Value::as_str) {
        Some("nasz") => Ok("odpowiada panel Jarva".to_owned()),
        Some("obcy") => Ok(format!("port trzyma inny program: {}", get_tekst(p, "opis")?)),
        _ => Ok(format!("nie odpowiada ({})", get_tekst(p, "opis")?)),
    }
}

/// `opis_statusu`: wieloliniowy opis statusu dla człowieka.
pub fn opis_statusu(r: &Value, z: &dyn Zaplecze) -> Result<String, Blad> {
    let mut w = vec![format!("Jarvo: {}", tekst_pythona(element_ref(r, "root")?))];
    let zainstalowane_ = prawdziwa(element_ref(r, "zainstalowane")?);
    if !zainstalowane_ {
        w.push(format!("  instalacja: brak. {RADA_INSTALACJI}"));
    } else {
        let wersja = get_nie_none(r, "wersja")?;
        let wersja_tekst = wersja
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "?".to_owned());
        w.push(format!("  wersja:     {wersja_tekst} ({})", get_tekst(r, "app")?));
        let hermes = get_nie_none(r, "hermes")?
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "brak (instalacja niepełna)".to_owned());
        w.push(format!("  Hermes:     {hermes}"));
        let narzedzia = element_ref(r, "narzedzia")?;
        if prawdziwa(narzedzia) {
            let mapa = jako_mapa(narzedzia, "items")?;
            let tekst = mapa
                .iter()
                .map(|(n, v)| format!("{n} {}", tekst_pythona(v)))
                .collect::<Vec<_>>()
                .join(", ");
            w.push(format!("  narzędzia:  {tekst}"));
        }
        if let Some(profil) = get_nie_none(r, "profil")?
            && prawdziwa(profil)
        {
            let opis = z.dodatki_opis(profil)?;
            w.push(format!("  profil:     {opis}"));
        }
    }
    let s = element_ref(r, "serwis")?;
    let s_mapa = jako_mapa(s, "get")?;
    let z_pliku = s_mapa.get("z_pliku").map(prawdziwa).unwrap_or(false);
    let zatrzymanie = s_mapa.get("zatrzymanie").filter(|v| !matches!(v, Value::Null));
    if prawdziwa(element_ref(s, "dziala")?) {
        w.push("  serwis:     działa".to_owned());
    } else if let Some(zv) = zatrzymanie {
        let z_mapa = jako_mapa(zv, "get")?;
        let opis = ["powod", "kiedy"]
            .iter()
            .filter_map(|k| z_mapa.get(*k).filter(|v| prawdziwa(v)).map(tekst_pythona))
            .collect::<Vec<_>>()
            .join(", ");
        let mut linia = String::from("  serwis:     zatrzymany");
        if !opis.is_empty() {
            linia.push_str(&format!(" ({opis})"));
        }
        linia.push_str(": autostart go nie uruchomi, start: jarvo up");
        if z_pliku {
            linia.push_str("; ostatni stan z pliku:");
        }
        w.push(linia);
    } else if prawdziwa(element_ref(s, "proces_zyje")?) {
        w.push(format!(
            "  serwis:     proces nadzorcy żyje, ale kanał nie odpowiada ({}); ostatni stan z pliku:",
            get_tekst(s, "powod")?
        ));
    } else {
        let mut linia = format!("  serwis:     nie działa ({})", get_tekst(s, "powod")?);
        if z_pliku {
            linia.push_str("; ostatni stan z pliku:");
        }
        w.push(linia);
    }
    if let Some(stan) = s_mapa.get("stan")
        && prawdziwa(stan)
    {
        w.extend(opis_uslug(stan)?);
    }
    w.push(format!(
        "  autostart:  {}",
        opis_autostartu(element_ref(r, "autostart")?)?
    ));
    let porty_val = element_ref(r, "porty")?;
    let porty_map = jako_mapa(porty_val, "items")?;
    let porty_tekst = porty_map
        .iter()
        .map(|(port, p)| {
            let mapa = jako_mapa(p, "get")?;
            let zajety = mapa.get("zajety").map(prawdziwa).unwrap_or(false);
            Ok(format!(
                "{port} {} ({})",
                if zajety { "zajęty" } else { "wolny" },
                get_tekst(p, "nazwa")?
            ))
        })
        .collect::<Result<Vec<_>, Blad>>()?
        .join(", ");
    w.push(format!("  porty:      {porty_tekst}"));
    let pusty = Value::Object(Map::new());
    let panel_jarva = match r.get("panel_jarva") {
        Some(v) if prawdziwa(v) => v,
        _ => &pusty,
    };
    w.push(format!(
        "  panel:      {} ({})",
        get_tekst(r, "panel")?,
        opis_panelu(panel_jarva)?
    ));
    let panel_siec = r.get("panel_siec").filter(|v| !matches!(**v, Value::Null));
    if let Some(siec) = z.panel_siec_opis_do_statusu(panel_siec)?
        && !siec.is_empty()
    {
        w.push(format!("  w sieci:    {siec}"));
    }
    let nakladka = r.get("nakladka").filter(|v| prawdziwa(v));
    let nakladka_tekst = match nakladka {
        Some(n) => {
            let sciezka = get_tekst(n, "sciezka")?;
            let mapa_n = jako_mapa(n, "get")?;
            let commit = match mapa_n.get("commit") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => "(bez gita)".to_owned(),
            };
            format!("{sciezka} {commit}")
        }
        None => "brak".to_owned(),
    };
    w.push(format!("  nakładka:   {nakladka_tekst}"));
    Ok(w.join("\n"))
}

/// `zbierz_status`: pełny status instalacji jako słownik.
pub fn zbierz_status(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<Value, Blad> {
    let biez = srodowisko::biezace(u);
    let biez_mapa = jako_mapa(&biez, "get")?;
    let (stan, powod) = ot.stan_serwisu(u)?;
    let z_pliku = if stan.is_none() && u.stan.is_dir() {
        ot.nadzorca_stan_z_pliku(u)?
    } else {
        Value::Object(Map::new())
    };
    let z_pliku_mapa = jako_mapa(&z_pliku, "get")?;
    let env = ot.env()?;
    let porty_lista = porty(u, &env, z)?;
    let mut porty_map = Map::new();
    for (nazwa, port) in &porty_lista {
        let zajety = z.port_zajety(*port)?;
        let mut wpis = Map::new();
        wpis.insert("nazwa".to_owned(), Value::String(nazwa.clone()));
        wpis.insert("zajety".to_owned(), Value::Bool(zajety));
        porty_map.insert(port.to_string(), Value::Object(wpis));
    }
    let port_panelu_num = z.port_panelu(&env)?;
    let panel_zajety = porty_map
        .get(&port_panelu_num.to_string())
        .and_then(Value::as_object)
        .and_then(|m| m.get("zajety"))
        .map(prawdziwa)
        .unwrap_or(false);
    let panel = if panel_zajety {
        let (pstan, popis) = ot.stan_panelu(u)?;
        let mut m = Map::new();
        m.insert("stan".to_owned(), Value::String(pstan));
        m.insert("opis".to_owned(), Value::String(popis));
        Value::Object(m)
    } else {
        let mut m = Map::new();
        m.insert("stan".to_owned(), Value::String("brak".to_owned()));
        m.insert("opis".to_owned(), Value::String("nikt nie słucha".to_owned()));
        Value::Object(m)
    };
    let app_ok = biez_mapa.get("app").map(prawdziwa).unwrap_or(false);
    let narz = srodowisko::narzedzia(u);
    let narz_mapa = jako_mapa(&narz, "items")?;
    let mut narz_wynik = Map::new();
    let mut klucze: Vec<&String> = narz_mapa.keys().collect();
    klucze.sort();
    for k in klucze {
        if let Some(Value::Object(w)) = narz_mapa.get(k) {
            narz_wynik.insert(k.clone(), w.get("wersja").cloned().unwrap_or(Value::Null));
        }
    }
    let profil = if app_ok { z.dodatki_stan(u)? } else { Value::Null };
    let proces_zyje = stan.is_some() || z_pliku_mapa.get("dziala").map(prawdziwa).unwrap_or(false);
    let z_pliku_bool = stan.is_none() && !z_pliku_mapa.is_empty();
    let zatrzymanie = if u.stan.is_dir() {
        match z.zatrzymanie(u)? {
            Some(v) => v,
            None => Value::Null,
        }
    } else {
        Value::Null
    };
    let autostart = ot.stan_autostartu(u)?;
    let panel_adres = z.adres_panelu(&env)?;
    let nakladka = stan_nakladki(u).unwrap_or(Value::Null);
    let panel_siec = ot.panel_siec_do_statusu(u)?;
    let mut serwis = Map::new();
    serwis.insert("dziala".to_owned(), Value::Bool(stan.is_some()));
    serwis.insert("powod".to_owned(), Value::String(powod));
    serwis.insert(
        "stan".to_owned(),
        match stan {
            Some(s) => s,
            None => z_pliku.clone(),
        },
    );
    serwis.insert("z_pliku".to_owned(), Value::Bool(z_pliku_bool));
    serwis.insert("proces_zyje".to_owned(), Value::Bool(proces_zyje));
    serwis.insert("zatrzymanie".to_owned(), zatrzymanie);
    let mut wynik = Map::new();
    wynik.insert("root".to_owned(), Value::String(tekst_sciezki(&u.root)));
    wynik.insert("zainstalowane".to_owned(), Value::Bool(app_ok));
    wynik.insert(
        "wersja".to_owned(),
        biez_mapa.get("wersja").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("app".to_owned(), biez_mapa.get("app").cloned().unwrap_or(Value::Null));
    wynik.insert(
        "hermes".to_owned(),
        biez_mapa.get("hermes").cloned().unwrap_or(Value::Null),
    );
    wynik.insert("narzedzia".to_owned(), Value::Object(narz_wynik));
    wynik.insert("profil".to_owned(), profil);
    wynik.insert("serwis".to_owned(), Value::Object(serwis));
    wynik.insert("autostart".to_owned(), autostart);
    wynik.insert("porty".to_owned(), Value::Object(porty_map));
    wynik.insert("panel".to_owned(), Value::String(panel_adres));
    wynik.insert("nakladka".to_owned(), nakladka);
    wynik.insert("panel_jarva".to_owned(), panel);
    wynik.insert("panel_siec".to_owned(), panel_siec);
    Ok(Value::Object(wynik))
}

/// `polecenie_status`: wypisuje status i zwraca 0, gdy serwis działa.
pub fn polecenie_status(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    let raport = zbierz_status(u, ot, z)?;
    let tekst = if a.json() {
        dumps(&raport, false, false, Some(2))
    } else {
        opis_statusu(&raport, z)?
    };
    z.wypisz(&tekst)?;
    let dziala = prawdziwa(element_ref(element_ref(&raport, "serwis")?, "dziala")?);
    Ok(if dziala { 0 } else { 1 })
}

/// `polecenie_logs`: wypisuje logi i ewentualnie śledzi nowe wiersze.
pub fn polecenie_logs(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    let logi = pliki_logow(u);
    if logi.is_empty() {
        z.wypisz_blad(&format!(
            "Brak logów w {} i {} (serwis jeszcze nie działał?).",
            tekst_sciezki(&u.logi),
            tekst_sciezki(&u.dane.join("logs"))
        ))?;
        return Ok(1);
    }
    let usluga = a.usluga().filter(|s| !s.is_empty());
    let wybrane: Vec<(String, PathBuf)> = if let Some(usluga) = &usluga {
        let usluga_s = usluga.as_str();
        let dokladne: Vec<_> = logi.iter().filter(|(k, _)| k.as_str() == usluga_s).cloned().collect();
        let wybrane = if !dokladne.is_empty() {
            dokladne
        } else {
            logi.iter().filter(|(k, _)| k.starts_with(usluga_s)).cloned().collect()
        };
        if wybrane.is_empty() {
            z.wypisz_blad(&format!(
                "Nie znam logu {}. Są: {}.",
                system::repr_napisu(usluga),
                logi.iter().map(|(k, _)| k.as_str()).collect::<Vec<_>>().join(", ")
            ))?;
            return Ok(2);
        }
        wybrane
    } else {
        let bez_hermesa: Vec<_> = logi
            .iter()
            .filter(|(k, _)| !k.starts_with("hermes-"))
            .cloned()
            .collect();
        if bez_hermesa.is_empty() {
            logi.clone()
        } else {
            bez_hermesa
        }
    };
    let n = a.wiersze().unwrap_or(if wybrane.len() > 1 { 40 } else { 100 });
    for (nazwa, p) in &wybrane {
        if wybrane.len() > 1 {
            z.wypisz(&format!("==> {nazwa} ({}) <==", tekst_sciezki(p)))?;
        }
        for wiersz in ogon(p, n)? {
            z.wypisz(&wiersz)?;
        }
    }
    if usluga.is_none() && logi.iter().any(|(k, _)| k.starts_with("hermes-")) {
        z.wypisz("(logi Hermesa: jarvo logs hermes)")?;
    }
    if a.sledz() {
        return sledz_logi(&wybrane, ot, None, z);
    }
    Ok(0)
}

/// `sledz_logi`: `tail -f` dla kilku plików naraz; plik przycięty przy rotacji czytamy od nowa.
pub fn sledz_logi(
    pliki: &[(String, PathBuf)],
    ot: &dyn OtoczenieCli,
    obiegi: Option<i64>,
    z: &dyn Zaplecze,
) -> Result<i32, Blad> {
    let mut pozycje: Vec<u64> = pliki
        .iter()
        .map(|(_, p)| fs::metadata(p).map(|m| m.len()).unwrap_or(0))
        .collect();
    let prefiks = pliki.len() > 1;
    let mut i: i64 = 0;
    loop {
        if let Some(limit) = obiegi
            && i >= limit
        {
            break;
        }
        i += 1;
        for (indeks, (nazwa, p)) in pliki.iter().enumerate() {
            let rozmiar = match fs::metadata(p) {
                Ok(m) => m.len(),
                Err(_) => continue,
            };
            if rozmiar < pozycje[indeks] {
                pozycje[indeks] = 0;
            }
            if rozmiar == pozycje[indeks] {
                continue;
            }
            let mut plik = File::open(p).map_err(|e| Blad::systemu(e, p))?;
            plik.seek(SeekFrom::Start(pozycje[indeks]))
                .map_err(|e| Blad::systemu(e, p))?;
            let mut dane = Vec::new();
            plik.read_to_end(&mut dane).map_err(|e| Blad::systemu(e, p))?;
            let koniec = dane.iter().rposition(|&b| b == b'\n').map_or(0, |k| k + 1);
            let kompletne = &dane[..koniec];
            pozycje[indeks] += kompletne.len() as u64;
            let tekst = String::from_utf8_lossy(kompletne);
            for wiersz in linie_pythona(&tekst) {
                let linia = if prefiks {
                    format!("[{nazwa}] {wiersz}")
                } else {
                    wiersz.to_owned()
                };
                z.wypisz_flush(&linia)?;
            }
        }
        match ot.czekaj(0.5) {
            Ok(()) => {}
            Err(Przerwanie::Przerwane) => break,
            Err(Przerwanie::Blad(b)) => return Err(b),
        }
    }
    Ok(0)
}

/// `polecenie_autostart`: włączenie, wyłączenie albo status autostartu.
pub fn polecenie_autostart(
    u: &Uklad,
    a: &dyn ArgumentyCli,
    ot: &dyn OtoczenieCli,
    z: &dyn Zaplecze,
) -> Result<i32, Blad> {
    let akcja = a.akcja();
    if akcja.as_deref() == Some("on") && !zainstalowane(u) {
        return brak_instalacji(u, z);
    }
    if akcja.as_deref() == Some("status") || (akcja.as_deref() != Some("on") && akcja.as_deref() != Some("off")) {
        return match ot.autostart_status(u)? {
            WynikModulu::Wynik(stan) => {
                let opis = opis_autostartu(&stan)?;
                z.wypisz(&format!("Autostart: {opis}"))?;
                Ok(0)
            }
            WynikModulu::BrakModulu(e) => {
                z.wypisz_blad(&format!(
                    "BŁĄD: brak modułu autostartu ({e}). Uruchom instalację ponownie."
                ))?;
                Ok(1)
            }
            WynikModulu::SystemExit(kod) => Ok(kod.unwrap_or(0)),
        };
    }
    let wynik = if akcja.as_deref() == Some("on") {
        ot.autostart_wlacz(u)?
    } else {
        ot.autostart_wylacz(u)?
    };
    match wynik {
        WynikAutostartu::Ok => {
            let stan = ot.stan_autostartu(u)?;
            let opis = opis_autostartu(&stan)?;
            z.wypisz(&format!("Autostart: {opis}"))?;
            Ok(0)
        }
        WynikAutostartu::BrakModulu(e) => {
            z.wypisz_blad(&format!(
                "BŁĄD: brak modułu autostartu ({e}). Uruchom instalację ponownie."
            ))?;
            Ok(1)
        }
        WynikAutostartu::BladAutostartu(e) => {
            z.wypisz_blad(&format!("BŁĄD: {e}"))?;
            if akcja.as_deref() == Some("on") {
                let rada = z.rada_autostartu(false)?;
                z.wypisz_blad(&format!("Rada: {rada}"))?;
            }
            Ok(1)
        }
    }
}

/// `_bin`: program narzędzia z narzedzia.json sprawdzany wprost w katalogach `bin` albo wersji.
pub fn bin(narz: &Value, nazwa: &str, program: &str) -> Result<Option<PathBuf>, Blad> {
    let mapa = jako_mapa(narz, "get")?;
    let pusty = Value::Object(Map::new());
    let wpis = match mapa.get(nazwa) {
        Some(v) if prawdziwa(v) => v,
        _ => &pusty,
    };
    let wpis_mapa = jako_mapa(wpis, "get")?;
    let katalogi: Vec<Value> = match wpis_mapa.get("bin") {
        Some(v) if prawdziwa(v) => iterowalne(v)?,
        _ => vec![wpis_mapa.get("katalog").cloned().unwrap_or(Value::Null)],
    };
    let nazwy: Vec<String> = if WINDOWS {
        vec![
            format!("{program}.exe"),
            format!("{program}.cmd"),
            format!("{program}.bat"),
        ]
    } else {
        vec![program.to_owned()]
    };
    for katalog in katalogi {
        if !prawdziwa(&katalog) {
            continue;
        }
        let katalog_s = tekst_pythona(&katalog);
        if !czy_bezwzgledna(&katalog_s) {
            continue;
        }
        let katalog_path = system::pathlib(OsStr::new(&katalog_s));
        for n in &nazwy {
            let p = system::pathlib(katalog_path.join(n).as_os_str());
            if system::ktory_bez_biezacego(p.as_os_str(), None).is_some() {
                return Ok(Some(p));
            }
        }
    }
    Ok(None)
}

/// Plik próby doctora tylko dla właściciela; usuwany przy zakończeniu życia (także przy błędzie).
struct TempPlik(PathBuf);

impl Drop for TempPlik {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.0);
    }
}

fn temp_plik_doctora(root: &Path) -> io::Result<TempPlik> {
    static LICZNIK: AtomicU64 = AtomicU64::new(0);
    for _ in 0..100 {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let czas = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map_or(0, |d| d.as_nanos());
        let nazwa = format!(".doctor-{}-{numer}-{czas:x}", std::process::id());
        let p = root.join(nazwa);
        let mut opcje = OpenOptions::new();
        opcje.write(true).create_new(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o600);
        }
        match opcje.open(&p) {
            Ok(plik) => {
                drop(plik);
                #[cfg(windows)]
                if let Err(e) = system::windows::chron(&p, false) {
                    let _ = fs::remove_file(&p);
                    return Err(e);
                }
                return Ok(TempPlik(p));
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
            Err(e) => return Err(e),
        }
    }
    Err(io::Error::new(
        io::ErrorKind::AlreadyExists,
        "nie udało się utworzyć pliku próby",
    ))
}

/// `sprawdz_korzen`: czy korzeń istnieje, zapisuje się i nie leży w synchronizowanym folderze.
pub fn sprawdz_korzen(u: &Uklad) -> Value {
    let root_s = tekst_sciezki(&u.root);
    if !u.root.is_dir() {
        return wynik(
            "korzeń",
            "blad",
            &format!("{root_s} nie istnieje: Jarvo nie jest tu zainstalowane"),
            RADA_INSTALACJI,
        );
    }
    match temp_plik_doctora(&u.root) {
        Ok(_plik) => {}
        Err(e) => {
            return wynik(
                "korzeń",
                "blad",
                &format!("{root_s}: brak zapisu ({})", opis_oserror(&e)),
                "Sprawdź uprawnienia katalogu albo ustaw JARVO_ROOT na katalog w swoim profilu.",
            );
        }
    }
    let niski = root_s.to_lowercase();
    if niski.contains("onedrive") || niski.contains("mobile documents") || niski.contains("icloud") {
        return wynik(
            "korzeń",
            "uwaga",
            &format!("{root_s} leży w folderze synchronizowanym (OneDrive albo iCloud)"),
            "Bazy SQLite w trybie WAL psują się przy synchronizacji: przenieś Jarvo poza ten folder (JARVO_ROOT na lokalny dysk) i zainstaluj ponownie.",
        );
    }
    if !system::ascii(u.program.as_os_str()) {
        return wynik(
            "korzeń",
            "blad",
            &format!("{} ma znaki spoza ASCII", tekst_sciezki(&u.program)),
            "Ustaw JARVO_ROOT na katalog z samymi literami ASCII (np. C:\\Jarvo) i zainstaluj ponownie.",
        );
    }
    wynik("korzeń", "ok", &format!("{root_s} (zapis działa)"), "")
}

/// `sprawdz_miejsce`: zajęte przez Jarvo i wolne miejsce.
pub fn sprawdz_miejsce(u: &Uklad, z: &dyn Zaplecze) -> Result<Value, Blad> {
    z.sprawdz_miejsce(u)
}

/// `sprawdz_python`: wersja Pythona i zgodność z Pythonem Jarva.
pub fn sprawdz_python(u: &Uklad, z: &dyn Zaplecze) -> Result<Value, Blad> {
    if let Some(w) = z.python_doctor(u)? {
        return Ok(w);
    }
    let (major, minor, micro) = z.sys_version_info()?;
    let wersja = format!("{major}.{minor}.{micro}");
    let exe = z.sys_executable()?;
    if major < 3 || (major == 3 && minor < 12) {
        return Ok(wynik(
            "Python",
            "blad",
            &format!("{wersja} ({exe}) jest za stary"),
            "Polecenie jarvo potrzebuje Pythona 3.12+: uruchom je przez jarvo.cmd albo ~/.local/bin/jarvo (Python 3.13 z instalacji).",
        ));
    }
    let jarva = z.python_jarva(u)?;
    if zainstalowane(u) {
        let a = system::realpath(OsStr::new(exe.as_str())).map_err(Blad::bez_sciezki)?;
        let b = system::realpath(jarva.as_os_str()).map_err(Blad::bez_sciezki)?;
        if system::normcase(a.as_os_str()) != system::normcase(b.as_os_str()) {
            return Ok(wynik(
                "Python",
                "uwaga",
                &format!("{wersja} ({exe}), a nie Python Jarva ({})", tekst_sciezki(&jarva)),
                "Doctor działa na innym Pythonie niż polecenie jarvo: wyniki SQLite mogą się różnić. Uruchom `jarvo doctor` z nowego terminala.",
            ));
        }
    }
    Ok(wynik("Python", "ok", &format!("{wersja} ({exe})"), ""))
}

fn czy_wersja_sqlite(w: &str) -> Option<[i64; 3]> {
    let czesci: Vec<&str> = w.split('.').collect();
    if czesci.len() != 3 {
        return None;
    }
    let mut wynik = [0i64; 3];
    for (i, czesc) in czesci.iter().enumerate() {
        if czesc.is_empty() {
            return None;
        }
        let mut liczba = 0i64;
        for z in czesc.chars() {
            liczba = liczba.checked_mul(10)?.checked_add(i64::from(wartosc_cyfry(z)?))?;
        }
        wynik[i] = liczba;
    }
    Some(wynik)
}

/// `sprawdz_sqlite`: wersja SQLite z FTS5 i SQLite środowiska Hermesa.
pub fn sprawdz_sqlite(u: &Uklad, z: &dyn Zaplecze) -> Result<Vec<Value>, Blad> {
    let mut wyniki = Vec::new();
    if let Some(w) = z.sqlite_doctor(u)? {
        wyniki.push(w);
    } else {
        let wersja = z.sqlite_wersja()?;
        let (a, b, c) = z.sqlite_wersja_info()?;
        if !sqlite_ok(&[a, b, c]) {
            let exe = z.sys_executable()?;
            let minimum = SQLITE_MIN.iter().map(|x| x.to_string()).collect::<Vec<_>>().join(".");
            wyniki.push(wynik(
                "SQLite",
                "blad",
                &format!("{wersja} w {exe}: ma błąd WAL-reset (potrzebne {minimum}+)"),
                "Polecenie jarvo ma działać na Pythonie z instalacji (python-build-standalone 20261021, SQLite 3.53): uruchom je przez jarvo.cmd albo ~/.local/bin/jarvo, a gdy to nie pomoże, zainstaluj ponownie.",
            ));
        } else if !z.fts5_ok()? {
            wyniki.push(wynik(
                "SQLite",
                "blad",
                &format!("{wersja}: brak FTS5 z remove_diacritics"),
                "Wyszukiwanie skarbca bez polskich znaków nie zadziała: zainstaluj ponownie.",
            ));
        } else {
            wyniki.push(wynik(
                "SQLite",
                "ok",
                &format!("{wersja} z FTS5 (remove_diacritics)"),
                "",
            ));
        }
    }
    let biez = srodowisko::biezace(u);
    let checkout_val = match &biez {
        Value::Object(mapa) => mapa.get("hermes").cloned(),
        _ => None,
    };
    if let Some(v) = checkout_val.filter(prawdziwa) {
        let checkout = sciezka_z_wartosci(&v)?;
        let python = srodowisko::hermes_python(&checkout);
        if python.is_file() {
            let argv = vec![
                tekst_sciezki(&python),
                "-I".to_owned(),
                "-c".to_owned(),
                "import sqlite3; print(sqlite3.sqlite_version)".to_owned(),
            ];
            let (w, ok) = match z.uruchom_argv(&argv)? {
                Uruchomienie::Stdout(out) => {
                    let w = system::py_strip(&out).to_owned();
                    let ok = czy_wersja_sqlite(&w).map(|wersja| sqlite_ok(&wersja)).unwrap_or(false);
                    (w, ok)
                }
                Uruchomienie::BladSubprocess(_) => ("?".to_owned(), false),
            };
            wyniki.push(wynik(
                "SQLite Hermesa",
                if ok { "ok" } else { "blad" },
                &format!("{w} w {}", tekst_sciezki(&python)),
                if ok {
                    ""
                } else {
                    "Środowisko Hermesa ma być zbudowane na Pythonie z instalacji: zainstaluj ponownie."
                },
            ));
        }
    }
    Ok(wyniki)
}

/// `sprawdz_uv`: uv z narzedzia.json i zgodność wersji z manifestem.
pub fn sprawdz_uv(u: &Uklad, app: &Path, z: &dyn Zaplecze) -> Result<Value, Blad> {
    let narz = srodowisko::narzedzia(u);
    let uv = bin(&narz, "uv", "uv")?;
    let Some(uv) = uv else {
        return Ok(wynik(
            "uv",
            "blad",
            "brak (narzedzia.json nie zna uv albo nie ma pliku)",
            "Uruchom instalację (jarvo instaluj albo polecenie jednej linii): uv pobierze się z sumą z manifestu.",
        ));
    };
    let oczekiwana = match manifest::wczytaj(app).and_then(|n| manifest::wersja(&n, "uv")) {
        Ok(w) => w,
        Err(e) if czy_lapany_wartosc(&e) => String::new(),
        Err(e) => return Err(e),
    };
    let argv = vec![tekst_sciezki(&uv), "--version".to_owned()];
    let wyjscie = match z.uruchom_argv(&argv)? {
        Uruchomienie::Stdout(out) => system::py_strip(&out).to_owned(),
        Uruchomienie::BladSubprocess(e) => {
            return Ok(wynik(
                "uv",
                "blad",
                &format!("{} się nie uruchamia ({e})", tekst_sciezki(&uv)),
                "Uruchom instalację ponownie.",
            ));
        }
    };
    if !oczekiwana.is_empty() && !system::py_split(&wyjscie).any(|czesc| czesc == oczekiwana) {
        let pokaz = if wyjscie.is_empty() { "?" } else { wyjscie.as_str() };
        return Ok(wynik(
            "uv",
            "uwaga",
            &format!("{pokaz}, a manifest ma {oczekiwana}"),
            "Uruchom instalację ponownie: dobierze wersję z manifestu.",
        ));
    }
    Ok(wynik("uv", "ok", &format!("{wyjscie} ({})", tekst_sciezki(&uv)), ""))
}

/// `sprawdz_hermesa`: checkout Hermesa wobec pinu i środowisko.
pub fn sprawdz_hermesa(u: &Uklad, app: &Path, z: &dyn Zaplecze) -> Result<Value, Blad> {
    let biez = srodowisko::biezace(u);
    let checkout_val = match &biez {
        Value::Object(mapa) => mapa.get("hermes").cloned(),
        _ => None,
    };
    let Some(checkout_val) = checkout_val.filter(prawdziwa) else {
        return Ok(wynik(
            "Hermes",
            "blad",
            "brak checkoutu w current.json",
            "Uruchom instalację (jarvo instaluj).",
        ));
    };
    let checkout = sciezka_z_wartosci(&checkout_val)?;
    let pin = match manifest::hermes(app) {
        Ok(v) => v,
        Err(e) if czy_lapany_wartosc(&e) => Value::Object(Map::new()),
        Err(e) => return Err(e),
    };
    let pin_mapa = jako_mapa(&pin, "get")?;
    let head = match z.head_gita(&checkout)? {
        Some(s) if !s.is_empty() => Some(s),
        _ => srodowisko::commit_hermesa(&checkout)?,
    };
    let checkout_s = tekst_sciezki(&checkout);
    if !checkout.is_dir() || head.is_none() {
        return Ok(wynik(
            "Hermes",
            "blad",
            &format!("{checkout_s}: brak checkoutu Hermesa (ani .git, ani .hermes_build_sha)"),
            "Uruchom instalację ponownie.",
        ));
    }
    let head = head.unwrap_or_default();
    if let Some(commit_val) = pin_mapa.get("commit")
        && prawdziwa(commit_val)
    {
        let pasuje = matches!(commit_val, Value::String(s) if s == &head);
        if !pasuje {
            let commit_pin = tekst_pythona(commit_val);
            let tag = get_tekst_domyslna(&pin, "tag", "?")?;
            return Ok(wynik(
                "Hermes",
                "blad",
                &format!(
                    "{checkout_s}: commit {}, a pin ma {} ({tag})",
                    pierwsze(&head, 12),
                    pierwsze(&commit_pin, 12)
                ),
                "Uruchom instalację ponownie: zrobi checkout przypiętego commitu. Nie używaj `hermes update` (ciągnie gałąź główną, H16).",
            ));
        }
    }
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Ok(wynik(
            "Hermes",
            "blad",
            &format!("{checkout_s}: brak środowiska Hermesa ({})", tekst_sciezki(&python)),
            "Uruchom instalację ponownie.",
        ));
    }
    let wersja = get_tekst_domyslna(&pin, "wersja", "?")?;
    let tag = get_tekst_domyslna(&pin, "tag", "?")?;
    Ok(wynik(
        "Hermes",
        "ok",
        &format!("{wersja} ({} = pin {tag}) w {checkout_s}", pierwsze(&head, 7)),
        "",
    ))
}

/// `sprawdz_porty`: porty Jarva wolne albo zajęte przez Jarvo.
pub fn sprawdz_porty(
    u: &Uklad,
    ot: &dyn OtoczenieCli,
    stan: Option<&Value>,
    z: &dyn Zaplecze,
) -> Result<Vec<Value>, Blad> {
    let dziala = stan.is_some();
    let mut nasze = HashSet::new();
    if let Some(s) = stan {
        nasze = pidy_jarva(s);
        // Usługa `hermes-panel` nie jest w stanie dla właściciela, a trzyma port podglądu.
        if let Ok(tekst) = std::fs::read_to_string(u.stan.join("nadzorca-ukryte.json"))
            && let Ok(ukryte) = serde_json::from_str::<Value>(&tekst)
        {
            nasze.extend(pidy_jarva(&ukryte));
        }
    }
    let env = ot.env()?;
    let mut wyniki = Vec::new();
    for (nazwa, port) in porty(u, &env, z)? {
        let etykieta = format!("port {port} ({nazwa})");
        if !z.port_zajety(port)? {
            if dziala && NASZE_PORTY.contains(&nazwa.as_str()) {
                let usluga = if nazwa == "panel" { "panel" } else { "brama" };
                wyniki.push(wynik(
                    &etykieta,
                    "uwaga",
                    "serwis działa, ale nikt nie słucha",
                    &format!("Zobacz `jarvo logs {usluga}` i `jarvo status`."),
                ));
            } else {
                wyniki.push(wynik(&etykieta, "ok", "wolny", ""));
            }
            continue;
        }
        if nazwa == "panel" {
            let (panel, opis) = ot.stan_panelu(u)?;
            if panel == "nasz" {
                wyniki.push(wynik(&etykieta, "ok", "panel Jarva", ""));
                continue;
            }
            if panel == "obcy" {
                let rada = ot.opis_obcego_portu(port, &opis)?;
                wyniki.push(wynik(&etykieta, "blad", &format!("zajęty: {opis}"), &rada));
                continue;
            }
        }
        let s = ot.sluchacz(port)?;
        if let Some((pid, nazwa_prog)) = &s
            && nasze.contains(pid)
        {
            wyniki.push(wynik(
                &etykieta,
                "ok",
                &format!("używa go Jarvo ({nazwa_prog}, PID {pid})"),
                "",
            ));
            continue;
        }
        let kto = match &s {
            Some((pid, nazwa_prog)) => format!("{nazwa_prog} (PID {pid})"),
            None => "inny program".to_owned(),
        };
        let mut rada = format!("Zamknij ten program albo zmień jego port; Jarvo potrzebuje {port} na 127.0.0.1.");
        if nazwa == "panel" {
            rada.push_str(" Inny port panelu: JARVO_PANEL_PORT i polecenie instalacji jeszcze raz.");
        }
        if dziala && s.is_none() {
            wyniki.push(wynik(
                &etykieta,
                "uwaga",
                "zajęty; nie umiem sprawdzić, przez kogo (brak netstat albo lsof)",
                &rada,
            ));
        } else {
            let stan_wyniku = if NASZE_PORTY.contains(&nazwa.as_str()) && !dziala {
                "blad"
            } else {
                "uwaga"
            };
            let opis = format!(
                "zajęty przez {kto}{}",
                if dziala { ", nie przez usługę Jarva" } else { "" }
            );
            wyniki.push(wynik(&etykieta, stan_wyniku, &opis, &rada));
        }
    }
    Ok(wyniki)
}

/// `sprawdz_autostart`: wynik autostartu dla doctora.
pub fn sprawdz_autostart(u: &Uklad, ot: &dyn OtoczenieCli) -> Result<Value, Blad> {
    if !zainstalowane(u) {
        return Ok(wynik(
            "autostart",
            "uwaga",
            "nie sprawdzony (brak instalacji)",
            "Po instalacji: jarvo autostart on.",
        ));
    }
    let stan = ot.stan_autostartu(u)?;
    let mapa = jako_mapa(&stan, "get")?;
    if matches!(mapa.get("sprawdzony"), Some(Value::Bool(false))) {
        return Ok(wynik(
            "autostart",
            "uwaga",
            &opis_autostartu(&stan)?,
            "Uruchom instalację ponownie.",
        ));
    }
    let wlaczony = mapa.get("wlaczony").map(prawdziwa).unwrap_or(false);
    let nasz_falsz = matches!(mapa.get("nasz"), Some(Value::Bool(false)));
    if !wlaczony || nasz_falsz {
        return Ok(wynik(
            "autostart",
            "uwaga",
            &opis_autostartu(&stan)?,
            "Włącz: jarvo autostart on (bez tego serwis trzeba uruchamiać ręcznie po każdym zalogowaniu: jarvo up).",
        ));
    }
    Ok(wynik("autostart", "ok", &opis_autostartu(&stan)?, ""))
}

/// `sprawdz_polecenie`: czy polecenie `jarvo` w PATH wskazuje tę instalację.
pub fn sprawdz_polecenie(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<Value, Blad> {
    if !zainstalowane(u) {
        return Ok(wynik(
            "polecenie jarvo",
            "uwaga",
            "nie sprawdzone (brak instalacji)",
            "Po instalacji: nowe okno terminala.",
        ));
    }
    let mut nasze = vec![system::pathlib(
        u.root
            .join("bin")
            .join(if WINDOWS { "jarvo.cmd" } else { "jarvo" })
            .as_os_str(),
    )];
    if !WINDOWS {
        let dom = system::dom()?;
        nasze.insert(
            0,
            system::pathlib(dom.join(".local").join("bin").join("jarvo").as_os_str()),
        );
    }
    let env = ot.env()?;
    if let Some(aliasy) = z.katalog_aliasow(&env)? {
        nasze.push(system::pathlib(aliasy.join("jarvo.cmd").as_os_str()));
    }
    let path_val = match &env {
        Value::Object(mapa) => mapa.get("PATH").cloned(),
        _ => None,
    };
    let sciezka_szukania: Option<OsString> = match path_val {
        None | Some(Value::Null) => None,
        Some(Value::String(s)) => Some(OsString::from(s)),
        Some(inne) => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("expected str, bytes or os.PathLike object, not {}", typ_pythona(&inne)),
            ));
        }
    };
    let znalezione = system::ktory(OsStr::new("jarvo"), sciezka_szukania.as_deref());
    let Some(znalezione) = znalezione else {
        let kiedy = if WINDOWS {
            format!(
                "zamknij wszystkie okna Windows Terminal i otwórz nowe (jego karty mają zmienne z chwili jego startu) albo w tym oknie PowerShella: {}",
                z.odswiez_path_ps()?
            )
        } else if MACOS {
            "otwórz nowe okno Terminala".to_owned()
        } else {
            "zaloguj się ponownie (terminal w GNOME i KDE nie czyta ~/.profile, w którym jest blok PATH)".to_owned()
        };
        return Ok(wynik(
            "polecenie jarvo",
            "uwaga",
            &format!("nie ma go w PATH tego terminala (plik: {})", tekst_sciezki(&nasze[0])),
            &format!(
                "PATH zmienia się dla nowych sesji: {kiedy}, albo uruchamiaj pełną ścieżką. Po instalacji z --bez-path zawsze pełną ścieżką."
            ),
        ));
    };
    let znalezione_s = znalezione.to_string_lossy().into_owned();
    let znaleziona_sciezka = system::pathlib(OsStr::new(&znalezione_s));
    let zreal = system::realpath(znaleziona_sciezka.as_os_str()).map_err(Blad::bez_sciezki)?;
    let zreal_norm = system::normcase(zreal.as_os_str());
    let mut pasuje = false;
    for p in &nasze {
        let r = system::realpath(p.as_os_str()).map_err(Blad::bez_sciezki)?;
        if system::normcase(r.as_os_str()) == zreal_norm {
            pasuje = true;
            break;
        }
    }
    if !pasuje {
        return Ok(wynik(
            "polecenie jarvo",
            "uwaga",
            &format!(
                "w PATH najpierw jest {znalezione_s}, a nie {}",
                tekst_sciezki(&nasze[0])
            ),
            "To polecenie innej kopii Jarva: uruchom tę pełną ścieżką albo usuń starszy wpis z PATH.",
        ));
    }
    Ok(wynik("polecenie jarvo", "ok", &znalezione_s, ""))
}

/// `sprawdz_git`: git z manifestu (Windows) albo z systemu.
pub fn sprawdz_git(u: &Uklad, ot: &dyn OtoczenieCli) -> Result<Value, Blad> {
    let narz = srodowisko::narzedzia(u);
    let narz_mapa = jako_mapa(&narz, "get")?;
    if let Some(git_wpis) = narz_mapa.get("git") {
        let git = bin(&narz, "git", "git")?;
        let git_mapa = jako_mapa(git_wpis, "get")?;
        let bash_s = match git_mapa.get("env") {
            Some(env_val) if prawdziwa(env_val) => {
                let env_mapa = jako_mapa(env_val, "get")?;
                match env_mapa.get("HERMES_GIT_BASH_PATH") {
                    Some(v) if prawdziwa(v) => tekst_pythona(v),
                    _ => String::new(),
                }
            }
            _ => String::new(),
        };
        let bash = if bash_s.is_empty() {
            PathBuf::from(".")
        } else {
            system::pathlib(OsStr::new(&bash_s))
        };
        let Some(git) = git else {
            let katalog = get_tekst(git_wpis, "katalog")?;
            return Ok(wynik(
                "git",
                "blad",
                &format!("brak git.exe w {katalog}"),
                "Uruchom instalację ponownie: Git for Windows pobierze się z sumą z manifestu.",
            ));
        };
        if WINDOWS && !bash.is_file() {
            return Ok(wynik(
                "git",
                "blad",
                &format!("{}, ale bez Git Bash ({})", tekst_sciezki(&git), tekst_sciezki(&bash)),
                "Narzędzie terminal agentów potrzebuje Git Bash: uruchom instalację ponownie.",
            ));
        }
        let wersja = get_tekst(git_wpis, "wersja")?;
        let opis = if WINDOWS {
            format!("{wersja} ({}, Git Bash {})", tekst_sciezki(&git), tekst_sciezki(&bash))
        } else {
            format!("{wersja} ({})", tekst_sciezki(&git))
        };
        return Ok(wynik("git", "ok", &opis, ""));
    }
    if let Some(git) = ot.program_bezwzgledny("git")? {
        return Ok(wynik("git", "ok", &git, ""));
    }
    let rada = if WINDOWS {
        "Uruchom instalację ponownie: Git for Windows z manifestu (I05)."
    } else {
        "macOS: xcode-select --install; Linux: menedżer pakietów (np. sudo apt install git)."
    };
    Ok(wynik(
        "git",
        "uwaga",
        "brak w PATH (potrzebny do instalacji i aktualizacji Hermesa)",
        rada,
    ))
}

struct EnvWartosci<'a>(&'a Map<String, Value>);

impl jarvo_fundament::otoczenie::Otoczenie for EnvWartosci<'_> {
    fn surowa(&self, nazwa: &str) -> Option<OsString> {
        match self.0.get(nazwa) {
            None | Some(Value::Null) => None,
            Some(v) if prawdziwa(v) => Some(OsString::from(tekst_pythona(v))),
            Some(_) => Some(OsString::new()),
        }
    }
}

/// `sprawdz_chrome`: Google Chrome z systemu.
pub fn sprawdz_chrome(ot: &dyn OtoczenieCli) -> Result<Value, Blad> {
    let env = ot.env()?;
    let mapa = jako_mapa(&env, "get")?;
    let mut szukaj = |nazwa: &str, sciezka: Option<&OsStr>| -> Result<Option<OsString>, Blad> {
        Ok(system::ktory(OsStr::new(nazwa), sciezka))
    };
    let mut istnieje = |p: &OsStr| -> Result<bool, Blad> { Ok(chrome::jest_plikiem(p)) };
    let program = chrome::znajdz(&EnvWartosci(mapa), None, &mut szukaj, &mut istnieje, None)?;
    let Some(program) = program else {
        return Ok(wynik(
            "Google Chrome",
            "uwaga",
            "brak (Komputer, zrzuty, PDF i wideo z HTML nie zadziałają)",
            &chrome::brak(None, None),
        ));
    };
    let wersja = chrome::wersja(&program).unwrap_or_else(|| "?".to_owned());
    Ok(wynik(
        "Google Chrome",
        "ok",
        &format!("{wersja} ({})", program.to_string_lossy()),
        "",
    ))
}

/// `sprawdz_narzedzia`: narzędzia, venvy, modele i programy floty z narzedzia.json.
pub fn sprawdz_narzedzia(u: &Uklad, z: &dyn Zaplecze) -> Result<Vec<Value>, Blad> {
    if !zainstalowane(u) {
        return Ok(Vec::new());
    }
    let narz = srodowisko::narzedzia(u);
    let narz_mapa = jako_mapa(&narz, "items")?;
    let mut brak = Vec::new();
    let mut venvy = Vec::new();
    let mut modele = Vec::new();
    let mut klucze: Vec<&String> = narz_mapa.keys().collect();
    klucze.sort();
    for nazwa in klucze {
        let Some(Value::Object(wpis)) = narz_mapa.get(nazwa) else {
            continue;
        };
        let katalog_s = match wpis.get("katalog") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        };
        let katalog = if katalog_s.is_empty() {
            PathBuf::from(".")
        } else {
            system::pathlib(OsStr::new(&katalog_s))
        };
        let ok = if let Some(nazwa_venvu) = nazwa.strip_prefix("venv-") {
            let py_s = match wpis.get("python") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let py = if py_s.is_empty() {
                PathBuf::from(".")
            } else {
                system::pathlib(OsStr::new(&py_s))
            };
            venvy.push(nazwa_venvu.to_owned());
            plik_istnieje(&py)
        } else if nazwa == "tesseract" {
            let prog_s = match wpis.get("program") {
                Some(v) if prawdziwa(v) => tekst_pythona(v),
                _ => String::new(),
            };
            let prog = if prog_s.is_empty() {
                PathBuf::from(".")
            } else {
                system::pathlib(OsStr::new(&prog_s))
            };
            plik_istnieje(&prog)
        } else {
            if let Some(nazwa_modelu) = nazwa.strip_prefix("model-") {
                modele.push(nazwa_modelu.to_owned());
            }
            katalog_istnieje(&katalog)
        };
        if !ok {
            brak.push(nazwa.clone());
        }
    }
    let mut wyniki = Vec::new();
    if !brak.is_empty() {
        wyniki.push(wynik(
            "narzędzia",
            "blad",
            &format!("brak na dysku: {}", brak.join(", ")),
            "Uruchom instalację ponownie: brakujące pobiorą się z sumą z manifestu.",
        ));
    } else {
        wyniki.push(wynik(
            "narzędzia",
            "ok",
            &format!(
                "{} wpisów (venvy: {}; modele: {})",
                narz_mapa.len(),
                if venvy.is_empty() {
                    "brak".to_owned()
                } else {
                    venvy.join(", ")
                },
                if modele.is_empty() {
                    "brak".to_owned()
                } else {
                    modele.join(", ")
                }
            ),
            "",
        ));
    }
    if narz_mapa.contains_key("venv-narzedzia") {
        let programy = z.bin_floty_sprawdz(u)?;
        let programy_mapa = jako_mapa(&programy, "get")?;
        let mut chce = z.bin_floty_na_zywo()?;
        if narz_mapa.contains_key("tesseract") {
            chce.push("tesseract".to_owned());
        }
        let braki: Vec<String> = chce
            .iter()
            .filter(|p| !programy_mapa.get(p.as_str()).map(prawdziwa).unwrap_or(false))
            .cloned()
            .collect();
        let bin_s = tekst_sciezki(&u.bin_floty());
        if braki.is_empty() {
            wyniki.push(wynik(
                "programy floty",
                "ok",
                &format!("{} w {bin_s}", chce.join(", ")),
                "",
            ));
        } else {
            wyniki.push(wynik(
                "programy floty",
                "blad",
                &format!("brak: {} w {bin_s}", braki.join(", ")),
                "Uruchom instalację ponownie (krok „Programy floty”).",
            ));
        }
    }
    Ok(wyniki)
}

/// `sprawdz_brame`: klucz API bramy i GET /health.
pub fn sprawdz_brame(u: &Uklad, ot: &dyn OtoczenieCli, stan: Option<&Value>, z: &dyn Zaplecze) -> Result<Value, Blad> {
    let nazwa = "API bramy";
    if !zainstalowane(u) {
        return Ok(wynik(
            nazwa,
            "uwaga",
            "nie sprawdzone (brak instalacji)",
            RADA_INSTALACJI,
        ));
    }
    let env = ot.env()?;
    let port = z.port_api(u, &env)?;
    let env_plik = z.czytaj_env(&u.dane.join(".env"))?;
    let klucz = match &env_plik {
        Value::Object(mapa) => mapa
            .get("API_SERVER_KEY")
            .cloned()
            .unwrap_or(Value::String(String::new())),
        _ => Value::String(String::new()),
    };
    if !z.klucz_api_dobry(&klucz)? {
        return Ok(wynik(
            nazwa,
            "blad",
            &format!(
                "brak klucza API_SERVER_KEY w {}: brama nie otworzy API",
                tekst_sciezki(&u.dane.join(".env"))
            ),
            "Uruchom instalację ponownie: dopisze klucz (krok „Klucz API bramy”).",
        ));
    }
    let Some(stan) = stan else {
        return Ok(wynik(
            nazwa,
            "uwaga",
            &format!("nie sprawdzone: serwis nie działa (port {port})"),
            "Uruchom: jarvo up.",
        ));
    };
    let stan_mapa = jako_mapa(stan, "get")?;
    let uslugi = stan_mapa.get("uslugi");
    let brama = match uslugi {
        Some(Value::Object(m)) => m.get("brama").cloned(),
        _ => None,
    };
    let odp = ot.zapytaj_http(&format!("http://127.0.0.1:{port}/health"), 2.0)?;
    if let Some((kod, tresc)) = &odp
        && *kod == 200
        && let Value::Object(mapa) = tresc
        && mapa.get("platform").and_then(Value::as_str) == Some("hermes-agent")
    {
        let wersja = get_tekst_domyslna(tresc, "version", "?")?;
        return Ok(wynik(
            nazwa,
            "ok",
            &format!("brama słucha na http://127.0.0.1:{port} (Hermes {wersja})"),
            "",
        ));
    }
    let opis = match &odp {
        None => "nikt nie odpowiada".to_owned(),
        Some((kod, _)) => format!("odpowiedź HTTP {kod} nie od bramy Hermesa"),
    };
    let stan_bramy = match &brama {
        Some(Value::Object(m)) => m
            .get("stan")
            .filter(|v| prawdziwa(v))
            .map(tekst_pythona)
            .unwrap_or_else(|| "?".to_owned()),
        _ => "?".to_owned(),
    };
    Ok(wynik(
        nazwa,
        "blad",
        &format!("http://127.0.0.1:{port}/health: {opis} (brama: {stan_bramy})"),
        "Zobacz `jarvo logs brama` (np. port zajęty przez innego Hermesa albo zły klucz), potem `jarvo down` i `jarvo up`; inny port: JARVO_API_PORT i polecenie instalacji jeszcze raz.",
    ))
}

/// `zbierz_diagnoze`: pełna diagnoza dla `jarvo doctor`.
pub fn zbierz_diagnoze(u: &Uklad, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<Value, Blad> {
    let app = z.katalog_aplikacji(u)?;
    let (stan, _) = ot.stan_serwisu(u)?;
    let mut wyniki = Vec::new();
    wyniki.push(sprawdz_korzen(u));
    wyniki.push(sprawdz_miejsce(u, z)?);
    wyniki.push(sprawdz_python(u, z)?);
    wyniki.extend(sprawdz_sqlite(u, z)?);
    wyniki.push(sprawdz_uv(u, &app, z)?);
    wyniki.push(sprawdz_hermesa(u, &app, z)?);
    wyniki.extend(sprawdz_porty(u, ot, stan.as_ref(), z)?);
    wyniki.push(sprawdz_brame(u, ot, stan.as_ref(), z)?);
    wyniki.extend(sprawdz_narzedzia(u, z)?);
    wyniki.push(sprawdz_chrome(ot)?);
    wyniki.push(sprawdz_autostart(u, ot)?);
    wyniki.push(sprawdz_polecenie(u, ot, z)?);
    wyniki.push(sprawdz_git(u, ot)?);
    if zainstalowane(u) {
        wyniki.push(z.dodatki_sprawdzenie(u)?);
    }
    if u.dane.join("profiles").is_dir() || u.build.join("BUILD.json").is_file() {
        wyniki.extend(ot.wiedza_cli_sprawdzenia(u)?);
        wyniki.push(z.zgody_cli_sprawdzenie(u)?);
        wyniki.push(z.zgody_cli_sprawdzenie_ladowania(u)?);
    }
    wyniki.extend(ot.android_sprawdzenia(u)?);
    wyniki.extend(ot.telefon_sprawdzenia(u)?);
    wyniki.extend(ot.panel_siec_sprawdzenia(u)?);
    let czas = z.strftime("%Y-%m-%dT%H:%M:%S")?;
    let mut bledy: i64 = 0;
    let mut uwagi: i64 = 0;
    for w in &wyniki {
        let stan_w = element_ref(w, "stan")?;
        if stan_w == &Value::String("blad".to_owned()) {
            bledy += 1;
        } else if stan_w == &Value::String("uwaga".to_owned()) {
            uwagi += 1;
        }
    }
    let mut wynik = Map::new();
    wynik.insert("root".to_owned(), Value::String(tekst_sciezki(&u.root)));
    wynik.insert("czas".to_owned(), Value::String(czas));
    wynik.insert("serwis".to_owned(), Value::Bool(stan.is_some()));
    wynik.insert("wyniki".to_owned(), Value::Array(wyniki));
    wynik.insert("bledy".to_owned(), Value::Number(bledy.into()));
    wynik.insert("uwagi".to_owned(), Value::Number(uwagi.into()));
    Ok(Value::Object(wynik))
}

/// `opis_diagnozy`: wieloliniowy opis diagnozy dla człowieka.
pub fn opis_diagnozy(d: &Value) -> Result<String, Blad> {
    jako_mapa(d, "get")?;
    let mut w = vec![format!("Jarvo doctor: {}", tekst_pythona(element_ref(d, "root")?))];
    let wyniki = element_ref(d, "wyniki")?;
    let Value::Array(lista) = wyniki else {
        return Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(wyniki)),
        ));
    };
    for r in lista {
        let stan = tekst_pythona(element_ref(r, "stan")?);
        let znak = match stan.as_str() {
            "ok" => "[ok]   ",
            "uwaga" => "[uwaga]",
            "blad" => "[błąd] ",
            inne => {
                return Err(Blad::komunikat(Rodzaj::BrakKlucza, inne.to_owned()));
            }
        };
        w.push(format!(
            "  {znak} {}: {}",
            tekst_pythona(element_ref(r, "nazwa")?),
            tekst_pythona(element_ref(r, "opis")?)
        ));
        let rada = element_ref(r, "rada")?;
        if prawdziwa(rada) && stan != "ok" {
            w.push(format!("          rada: {}", tekst_pythona(rada)));
        }
    }
    let bledy = jako_int_py(element_ref(d, "bledy")?)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "diagnoza: bledy nie jest liczbą"))?;
    let uwagi = jako_int_py(element_ref(d, "uwagi")?)
        .ok_or_else(|| Blad::komunikat(Rodzaj::ZlyTyp, "diagnoza: uwagi nie jest liczbą"))?;
    let ok = lista.len() as i64 - bledy - uwagi;
    w.push(format!("Wynik: {ok} ok, {uwagi} uwag, {bledy} błędów."));
    Ok(w.join("\n"))
}

/// `polecenie_doctor`: diagnoza i wypisanie wyniku.
pub fn polecenie_doctor(u: &Uklad, a: &dyn ArgumentyCli, ot: &dyn OtoczenieCli, z: &dyn Zaplecze) -> Result<i32, Blad> {
    let d = zbierz_diagnoze(u, ot, z)?;
    let tekst = if a.json() {
        dumps(&d, false, false, Some(2))
    } else {
        opis_diagnozy(&d)?
    };
    z.wypisz(&tekst)?;
    let bledy = jako_int_py(element_ref(&d, "bledy")?).unwrap_or(0);
    Ok(if bledy != 0 { 1 } else { 0 })
}

/// `main`: pełne wejście polecenia `jarvo`.
pub fn main(
    argv: Option<Vec<String>>,
    prawdziwy: bool,
    ot: &dyn OtoczenieCli,
    z: &dyn Zaplecze,
) -> Result<WynikMain, Blad> {
    if prawdziwy {
        przygotuj_proces(z)?;
    }
    bezpieczne_wyjscie(z)?;
    let argv0 = match argv {
        Some(v) => v,
        None => z.argv_procesu()?,
    };
    let (korzen, mut argv) = zdejmij_korzen(argv0);
    ustal_korzen(ot, korzen.as_deref(), prawdziwy, z)?;
    if prawdziwy && z.brak_konsoli()? {
        let sciezka = log_bez_konsoli(&ot.env()?, z)?;
        z.zaloz_log_bez_konsoli(&sciezka, &argv)?;
    }
    if argv.is_empty() || (argv[0].starts_with('-') && !matches!(argv[0].as_str(), "-h" | "--help" | "--wersja")) {
        argv.insert(0, "chat".to_owned());
    }
    let (argumenty, mut reszta) = match z.parsuj(&argv)? {
        WynikParsowania::Ok { argumenty, reszta } => (argumenty, reszta),
        WynikParsowania::SystemExit(kod) => return Ok(WynikMain::Kod(kod.unwrap_or(0))),
    };
    let polecenie = argumenty.polecenie();
    let dozwolone = polecenie.as_deref().map(|p| Z_RESZTA.contains(&p)).unwrap_or(false);
    if !reszta.is_empty() && !dozwolone {
        let kod = z.blad_argumentow(&format!("nieznane argumenty: {}", reszta.join(" ")))?;
        return Ok(WynikMain::Kod(kod));
    }
    let Some(u) = uklad(ot, polecenie.as_deref(), z)? else {
        return Ok(WynikMain::Kod(1));
    };
    for (klucz, wartosc) in z.ustawienia(&u)? {
        let obecna = ot.env_get(&klucz)?;
        let tekst = obecna
            .as_ref()
            .map(|v| if prawdziwa(v) { tekst_pythona(v) } else { String::new() })
            .unwrap_or_default();
        if system::py_strip(&tekst).is_empty() {
            ot.env_ustaw(&klucz, &wartosc)?;
            if prawdziwy {
                z.ustaw_os_env(&klucz, &wartosc)?;
            }
        }
    }
    if argumenty.wersja() {
        return Ok(WynikMain::Kod(polecenie_wersja(&u, z)?));
    }
    if reszta.first().map(String::as_str) == Some("--") {
        reszta.remove(0);
    }
    match z.uruchom_funkcje(&*argumenty, &u, &reszta, ot)? {
        WynikFunkcji::Kod(k) => Ok(WynikMain::Kod(k)),
        WynikFunkcji::Przerwanie => {
            z.wypisz("")?;
            Ok(WynikMain::Kod(130))
        }
        WynikFunkcji::Wyjatek { nazwa, tekst } => {
            let debug = matches!(ot.env_get("JARVO_DEBUG")?, Some(Value::String(s)) if s == "1");
            if debug {
                return Ok(WynikMain::Ponow);
            }
            z.wypisz_blad(&format!("BŁĄD: {nazwa}: {tekst} (pełny ślad: JARVO_DEBUG=1)"))?;
            Ok(WynikMain::Kod(1))
        }
    }
}

#[cfg(test)]
mod testy {
    use std::cell::{Cell, RefCell};
    use std::collections::VecDeque;
    use std::fs;
    use std::path::PathBuf;

    use serde_json::{Map, Value, json};

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    #[derive(Debug, Clone)]
    struct ArgumentyTestowe {
        polecenie: Option<String>,
        wersja: bool,
        bez_autostartu: bool,
        web_lokalnie: bool,
        bez_startu: bool,
        bez_path: bool,
        json: bool,
        bez_przegladarki: bool,
        tryb: String,
        profil: String,
        usluga: Option<String>,
        sledz: bool,
        wiersze: Option<i64>,
        akcja: Option<String>,
        temat: Option<String>,
    }

    impl Default for ArgumentyTestowe {
        fn default() -> Self {
            Self {
                polecenie: None,
                wersja: false,
                bez_autostartu: false,
                web_lokalnie: false,
                bez_startu: false,
                bez_path: false,
                json: false,
                bez_przegladarki: false,
                tryb: "auto".to_owned(),
                profil: "jarvo".to_owned(),
                usluga: None,
                sledz: false,
                wiersze: None,
                akcja: None,
                temat: None,
            }
        }
    }

    impl ArgumentyCli for ArgumentyTestowe {
        fn jako_any(&self) -> &dyn Any {
            self
        }
        fn polecenie(&self) -> Option<String> {
            self.polecenie.clone()
        }
        fn wersja(&self) -> bool {
            self.wersja
        }
        fn bez_autostartu(&self) -> bool {
            self.bez_autostartu
        }
        fn web_lokalnie(&self) -> bool {
            self.web_lokalnie
        }
        fn bez_startu(&self) -> bool {
            self.bez_startu
        }
        fn bez_path(&self) -> bool {
            self.bez_path
        }
        fn json(&self) -> bool {
            self.json
        }
        fn bez_przegladarki(&self) -> bool {
            self.bez_przegladarki
        }
        fn tryb(&self) -> String {
            self.tryb.clone()
        }
        fn profil(&self) -> String {
            self.profil.clone()
        }
        fn usluga(&self) -> Option<String> {
            self.usluga.clone()
        }
        fn sledz(&self) -> bool {
            self.sledz
        }
        fn wiersze(&self) -> Option<i64> {
            self.wiersze
        }
        fn akcja(&self) -> Option<String> {
            self.akcja.clone()
        }
        fn temat(&self) -> Option<String> {
            self.temat.clone()
        }
    }

    struct Mock {
        out: RefCell<Vec<String>>,
        err: RefCell<Vec<String>>,
        env: RefCell<Value>,
        os_env: RefCell<Vec<(String, String)>>,
        argv_procesu: RefCell<Vec<String>>,
        parsowanie: RefCell<Option<WynikParsowania>>,
        parsuj_argv: RefCell<Option<Vec<String>>>,
        blad_argumentow_kod: Cell<i32>,
        blad_argumentow_tekst: RefCell<Option<String>>,
        polecenia: RefCell<Vec<String>>,
        pomoc: RefCell<Vec<Option<String>>>,
        uruchom_funkcje: RefCell<Option<WynikFunkcji>>,
        uruchom_reszta: RefCell<Option<Vec<String>>>,
        ustawienia: RefCell<Vec<(String, String)>>,
        uruchom_argv: RefCell<Option<Uruchomienie>>,
        brak_konsoli: Cell<bool>,
        log_zalozony: RefCell<Option<(PathBuf, Vec<String>)>>,
        getcwd: RefCell<String>,
        tempdir: RefCell<PathBuf>,
        strftime: RefCell<String>,
        log_startu: RefCell<String>,
        odswiez_path_ps: RefCell<String>,
        sys_wersja: Cell<(i64, i64, i64)>,
        sys_exe: RefCell<String>,
        sqlite_wersja: RefCell<String>,
        sqlite_info: Cell<(i64, i64, i64)>,
        fts5: Cell<bool>,
        katalog_aplikacji: RefCell<PathBuf>,
        wersja_aplikacji: RefCell<String>,
        python_jarva: RefCell<PathBuf>,
        head_gita: RefCell<Option<String>>,
        katalog_aliasow: RefCell<Option<PathBuf>>,
        czytaj_env: RefCell<Value>,
        klucz_api_dobry: Cell<bool>,
        port_api: Cell<i64>,
        port_panelu: Cell<i64>,
        adres_panelu: RefCell<String>,
        zajete_porty: RefCell<HashSet<i64>>,
        sprawdz_miejsce: RefCell<Value>,
        zatrzymanie: RefCell<Option<Value>>,
        rada_autostartu: RefCell<String>,
        dodatki_stan: RefCell<Value>,
        dodatki_opis: RefCell<String>,
        dodatki_sprawdzenie: RefCell<Value>,
        panel_siec_opis: RefCell<Option<String>>,
        bin_floty_sprawdz: RefCell<Value>,
        bin_floty_na_zywo: RefCell<Vec<String>>,
        zgody_sprawdzenie: RefCell<Value>,
        zgody_ladowania: RefCell<Value>,
        sigint_ignorowany: Cell<bool>,
        sigint_przywrocony: Cell<bool>,
        popen_kod: Cell<i32>,
        execvpe_calls: RefCell<Vec<(Vec<String>, Value)>>,
        czekaj_skrypt: RefCell<VecDeque<Box<dyn FnMut()>>>,
        czekaj_przerwane: Cell<bool>,
        instaluj_args: RefCell<Option<(bool, bool, bool, bool)>>,
        instaluj_kod: Cell<i32>,
        instaluj_domyslne_kod: Cell<i32>,
        stan_serwisu: RefCell<(Option<Value>, String)>,
        stan_panelu: RefCell<(String, String)>,
        stan_autostartu: RefCell<Value>,
        zdejmij: RefCell<Option<String>>,
        oznacz: RefCell<Result<Option<bool>, String>>,
        zatrzymaj: RefCell<Result<bool, String>>,
        uruchom_serwis: RefCell<Result<String, String>>,
        czekaj_na_panel: RefCell<Result<String, String>>,
        opis_obcego: RefCell<String>,
        program_bezwzgledny: RefCell<Option<String>>,
        nadzorca_main: RefCell<Option<WynikModulu<i32>>>,
        nadzorca_stan: RefCell<Value>,
        aktualizacja: RefCell<Option<WynikModulu<i32>>>,
        odinstalowanie: RefCell<Option<WynikModulu<i32>>>,
        komputer: RefCell<Option<WynikModulu<i32>>>,
        hermes: RefCell<Option<WynikModulu<Vec<String>>>>,
        hermes_args: RefCell<Option<(PathBuf, Vec<String>)>>,
        autostart_wlacz: RefCell<Option<WynikAutostartu>>,
        autostart_wylacz: RefCell<Option<WynikAutostartu>>,
        autostart_status: RefCell<Option<WynikModulu<Value>>>,
        panel_siec_status: RefCell<Value>,
        panel_siec_sprawdzenia: RefCell<Vec<Value>>,
        wiedza_sprawdzenia: RefCell<Vec<Value>>,
        android_sprawdzenia: RefCell<Vec<Value>>,
        telefon_sprawdzenia: RefCell<Vec<Value>>,
        otworz_calls: RefCell<Vec<String>>,
        na_pierwszym_planie: RefCell<Option<i32>>,
        na_pierwszym_env: RefCell<Option<(Vec<String>, Value)>>,
        sluchacz: RefCell<Option<(i64, String)>>,
        zapytaj_http: RefCell<Option<(i64, Value)>>,
    }

    impl Mock {
        fn nowy() -> Self {
            Self {
                out: RefCell::new(Vec::new()),
                err: RefCell::new(Vec::new()),
                env: RefCell::new(json!({})),
                os_env: RefCell::new(Vec::new()),
                argv_procesu: RefCell::new(Vec::new()),
                parsowanie: RefCell::new(None),
                parsuj_argv: RefCell::new(None),
                blad_argumentow_kod: Cell::new(2),
                blad_argumentow_tekst: RefCell::new(None),
                polecenia: RefCell::new(vec!["help".into(), "status".into(), "serwis".into()]),
                pomoc: RefCell::new(Vec::new()),
                uruchom_funkcje: RefCell::new(None),
                uruchom_reszta: RefCell::new(None),
                ustawienia: RefCell::new(Vec::new()),
                uruchom_argv: RefCell::new(None),
                brak_konsoli: Cell::new(false),
                log_zalozony: RefCell::new(None),
                getcwd: RefCell::new("/cwd".to_owned()),
                tempdir: RefCell::new(PathBuf::from("/tmp")),
                strftime: RefCell::new("2026-10-25T10:00:00".to_owned()),
                log_startu: RefCell::new("serwis-start.log".to_owned()),
                odswiez_path_ps: RefCell::new("odswiez PATH".to_owned()),
                sys_wersja: Cell::new((3, 13, 0)),
                sys_exe: RefCell::new("/usr/bin/python3".to_owned()),
                sqlite_wersja: RefCell::new("3.53.0".to_owned()),
                sqlite_info: Cell::new((3, 53, 0)),
                fts5: Cell::new(true),
                katalog_aplikacji: RefCell::new(PathBuf::from("/app")),
                wersja_aplikacji: RefCell::new("abc123def456".to_owned()),
                python_jarva: RefCell::new(PathBuf::from("/usr/bin/python3")),
                head_gita: RefCell::new(None),
                katalog_aliasow: RefCell::new(None),
                czytaj_env: RefCell::new(json!({})),
                klucz_api_dobry: Cell::new(true),
                port_api: Cell::new(8642),
                port_panelu: Cell::new(9119),
                adres_panelu: RefCell::new("http://127.0.0.1:9119/".to_owned()),
                zajete_porty: RefCell::new(HashSet::new()),
                sprawdz_miejsce: RefCell::new(json!({
                    "nazwa": "wolne miejsce", "stan": "ok", "opis": "ok", "rada": ""
                })),
                zatrzymanie: RefCell::new(None),
                rada_autostartu: RefCell::new("Rada autostartu.".to_owned()),
                dodatki_stan: RefCell::new(json!({"profil": "pełna", "dodatki": {}})),
                dodatki_opis: RefCell::new("pełna (wszystkie części instalacji)".to_owned()),
                dodatki_sprawdzenie: RefCell::new(json!({
                    "nazwa": "profil instalacji", "stan": "ok", "opis": "", "rada": ""
                })),
                panel_siec_opis: RefCell::new(None),
                bin_floty_sprawdz: RefCell::new(json!({})),
                bin_floty_na_zywo: RefCell::new(Vec::new()),
                zgody_sprawdzenie: RefCell::new(json!({
                    "nazwa": "zgody", "stan": "ok", "opis": "", "rada": ""
                })),
                zgody_ladowania: RefCell::new(json!({
                    "nazwa": "zgody ladowanie", "stan": "ok", "opis": "", "rada": ""
                })),
                sigint_ignorowany: Cell::new(false),
                sigint_przywrocony: Cell::new(false),
                popen_kod: Cell::new(0),
                execvpe_calls: RefCell::new(Vec::new()),
                czekaj_skrypt: RefCell::new(VecDeque::new()),
                czekaj_przerwane: Cell::new(false),
                instaluj_args: RefCell::new(None),
                instaluj_kod: Cell::new(0),
                instaluj_domyslne_kod: Cell::new(0),
                stan_serwisu: RefCell::new((None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned())),
                stan_panelu: RefCell::new(("brak".to_owned(), "brak odpowiedzi".to_owned())),
                stan_autostartu: RefCell::new(json!({
                    "sprawdzony": false, "powod": "brak instalacji"
                })),
                zdejmij: RefCell::new(None),
                oznacz: RefCell::new(Ok(Some(true))),
                zatrzymaj: RefCell::new(Ok(true)),
                uruchom_serwis: RefCell::new(Ok("w tle (PID 1)".to_owned())),
                czekaj_na_panel: RefCell::new(Ok("http://127.0.0.1:9119/".to_owned())),
                opis_obcego: RefCell::new("port trzyma inny program".to_owned()),
                program_bezwzgledny: RefCell::new(None),
                nadzorca_main: RefCell::new(None),
                nadzorca_stan: RefCell::new(json!({})),
                aktualizacja: RefCell::new(None),
                odinstalowanie: RefCell::new(None),
                komputer: RefCell::new(None),
                hermes: RefCell::new(None),
                hermes_args: RefCell::new(None),
                autostart_wlacz: RefCell::new(None),
                autostart_wylacz: RefCell::new(None),
                autostart_status: RefCell::new(None),
                panel_siec_status: RefCell::new(Value::Null),
                panel_siec_sprawdzenia: RefCell::new(Vec::new()),
                wiedza_sprawdzenia: RefCell::new(Vec::new()),
                android_sprawdzenia: RefCell::new(Vec::new()),
                telefon_sprawdzenia: RefCell::new(Vec::new()),
                otworz_calls: RefCell::new(Vec::new()),
                na_pierwszym_planie: RefCell::new(None),
                na_pierwszym_env: RefCell::new(None),
                sluchacz: RefCell::new(None),
                zapytaj_http: RefCell::new(None),
            }
        }

        fn out_tekst(&self) -> String {
            self.out.borrow().join("\n")
        }

        fn err_tekst(&self) -> String {
            self.err.borrow().join("\n")
        }
    }

    impl OtoczenieCli for Mock {
        fn jako_any(&self) -> &dyn Any {
            self
        }
        fn env(&self) -> Result<Value, Blad> {
            Ok(self.env.borrow().clone())
        }
        fn env_get(&self, klucz: &str) -> Result<Option<Value>, Blad> {
            match &*self.env.borrow() {
                Value::Object(mapa) => Ok(mapa.get(klucz).filter(|v| !matches!(v, Value::Null)).cloned()),
                inne => Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                )),
            }
        }
        fn env_ustaw(&self, klucz: &str, wartosc: &str) -> Result<(), Blad> {
            let Value::Object(mapa) = &mut *self.env.borrow_mut() else {
                return Err(Blad::komunikat(Rodzaj::ZlyTyp, "env nie jest słownikiem"));
            };
            mapa.insert(klucz.to_owned(), Value::String(wartosc.to_owned()));
            Ok(())
        }
        fn czekaj(&self, _sekundy: f64) -> Result<(), Przerwanie> {
            if self.czekaj_przerwane.get() {
                return Err(Przerwanie::Przerwane);
            }
            if let Some(mut f) = self.czekaj_skrypt.borrow_mut().pop_front() {
                f();
            }
            Ok(())
        }
        fn sluchacz(&self, _port: i64) -> Result<Option<(i64, String)>, Blad> {
            Ok(self.sluchacz.borrow().clone())
        }
        fn zapytaj_http(&self, _url: &str, _czas: f64) -> Result<Option<(i64, Value)>, Blad> {
            Ok(self.zapytaj_http.borrow().clone())
        }
        fn otworz(&self, adres: &str) -> Result<(), Blad> {
            self.otworz_calls.borrow_mut().push(adres.to_owned());
            Ok(())
        }
        fn na_pierwszym_planie(&self, argv: &[String], env: &Value) -> Result<Option<i32>, Blad> {
            *self.na_pierwszym_env.borrow_mut() = Some((argv.to_vec(), env.clone()));
            Ok(*self.na_pierwszym_planie.borrow())
        }
        fn instaluj(
            &self,
            _u: &Uklad,
            autostart: bool,
            web_lokalnie: bool,
            start: bool,
            bez_path: bool,
        ) -> Result<i32, Blad> {
            *self.instaluj_args.borrow_mut() = Some((autostart, web_lokalnie, start, bez_path));
            Ok(self.instaluj_kod.get())
        }
        fn instaluj_domyslne(&self, _u: &Uklad) -> Result<i32, Blad> {
            Ok(self.instaluj_domyslne_kod.get())
        }
        fn stan_serwisu(&self, _u: &Uklad) -> Result<(Option<Value>, String), Blad> {
            Ok(self.stan_serwisu.borrow().clone())
        }
        fn stan_panelu(&self, _u: &Uklad) -> Result<(String, String), Blad> {
            Ok(self.stan_panelu.borrow().clone())
        }
        fn stan_autostartu(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.stan_autostartu.borrow().clone())
        }
        fn zdejmij_zatrzymanie(&self, _u: &Uklad) -> Result<(), BladInstalatora> {
            match &*self.zdejmij.borrow() {
                Some(e) => Err(BladInstalatora::Instalacji(e.clone())),
                None => Ok(()),
            }
        }
        fn oznacz_zatrzymanie(&self, _u: &Uklad, _powod: &str) -> Result<Option<bool>, BladInstalatora> {
            match &*self.oznacz.borrow() {
                Ok(v) => Ok(*v),
                Err(e) => Err(BladInstalatora::Instalacji(e.clone())),
            }
        }
        fn zatrzymaj_serwis(&self, _u: &Uklad, _powod: &str) -> Result<bool, BladInstalatora> {
            match &*self.zatrzymaj.borrow() {
                Ok(v) => Ok(*v),
                Err(e) => Err(BladInstalatora::Instalacji(e.clone())),
            }
        }
        fn uruchom_serwis(&self, _u: &Uklad) -> Result<String, BladInstalatora> {
            match &*self.uruchom_serwis.borrow() {
                Ok(v) => Ok(v.clone()),
                Err(e) => Err(BladInstalatora::Instalacji(e.clone())),
            }
        }
        fn czekaj_na_panel(&self, _u: &Uklad) -> Result<String, BladInstalatora> {
            match &*self.czekaj_na_panel.borrow() {
                Ok(v) => Ok(v.clone()),
                Err(e) => Err(BladInstalatora::Instalacji(e.clone())),
            }
        }
        fn opis_obcego_portu(&self, _port: i64, _opis: &str) -> Result<String, Blad> {
            Ok(self.opis_obcego.borrow().clone())
        }
        fn program_bezwzgledny(&self, _nazwa: &str) -> Result<Option<String>, Blad> {
            Ok(self.program_bezwzgledny.borrow().clone())
        }
        fn nadzorca_main(&self, _reszta: &[String]) -> Result<WynikModulu<i32>, Blad> {
            Ok(self.nadzorca_main.borrow().clone().unwrap_or(WynikModulu::Wynik(0)))
        }
        fn nadzorca_stan_z_pliku(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.nadzorca_stan.borrow().clone())
        }
        fn aktualizacja_polecenie(&self, _u: &Uklad, _a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
            Ok(self.aktualizacja.borrow().clone().unwrap_or(WynikModulu::Wynik(0)))
        }
        fn odinstalowanie_polecenie(&self, _u: &Uklad, _a: &dyn ArgumentyCli) -> Result<WynikModulu<i32>, Blad> {
            Ok(self.odinstalowanie.borrow().clone().unwrap_or(WynikModulu::Wynik(0)))
        }
        fn komputer_main(&self, _reszta: &[String], _u: &Uklad) -> Result<WynikModulu<i32>, Blad> {
            Ok(self.komputer.borrow().clone().unwrap_or(WynikModulu::Wynik(0)))
        }
        fn hermes_argv(&self, checkout: &Path, argumenty: &[String]) -> Result<WynikModulu<Vec<String>>, Blad> {
            *self.hermes_args.borrow_mut() = Some((checkout.to_path_buf(), argumenty.to_vec()));
            Ok(self.hermes.borrow().clone().unwrap_or(WynikModulu::Wynik(Vec::new())))
        }
        fn autostart_wlacz(&self, _u: &Uklad) -> Result<WynikAutostartu, Blad> {
            Ok(self.autostart_wlacz.borrow().clone().unwrap_or(WynikAutostartu::Ok))
        }
        fn autostart_wylacz(&self, _u: &Uklad) -> Result<WynikAutostartu, Blad> {
            Ok(self.autostart_wylacz.borrow().clone().unwrap_or(WynikAutostartu::Ok))
        }
        fn autostart_status(&self, _u: &Uklad) -> Result<WynikModulu<Value>, Blad> {
            Ok(self
                .autostart_status
                .borrow()
                .clone()
                .unwrap_or(WynikModulu::Wynik(json!({}))))
        }
        fn panel_siec_do_statusu(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.panel_siec_status.borrow().clone())
        }
        fn panel_siec_sprawdzenia(&self, _u: &Uklad) -> Result<Vec<Value>, Blad> {
            Ok(self.panel_siec_sprawdzenia.borrow().clone())
        }
        fn wiedza_cli_sprawdzenia(&self, _u: &Uklad) -> Result<Vec<Value>, Blad> {
            Ok(self.wiedza_sprawdzenia.borrow().clone())
        }
        fn android_sprawdzenia(&self, _u: &Uklad) -> Result<Vec<Value>, Blad> {
            Ok(self.android_sprawdzenia.borrow().clone())
        }
        fn telefon_sprawdzenia(&self, _u: &Uklad) -> Result<Vec<Value>, Blad> {
            Ok(self.telefon_sprawdzenia.borrow().clone())
        }
    }

    impl Zaplecze for Mock {
        fn wypisz(&self, tekst: &str) -> Result<(), Blad> {
            self.out.borrow_mut().push(tekst.to_owned());
            Ok(())
        }
        fn wypisz_flush(&self, tekst: &str) -> Result<(), Blad> {
            self.wypisz(tekst)
        }
        fn wypisz_blad(&self, tekst: &str) -> Result<(), Blad> {
            self.err.borrow_mut().push(tekst.to_owned());
            Ok(())
        }
        fn flush_wyjscia(&self) -> Result<(), Blad> {
            Ok(())
        }
        fn bezpieczne_wyjscie(&self) -> Result<(), Blad> {
            Ok(())
        }
        fn argv_procesu(&self) -> Result<Vec<String>, Blad> {
            Ok(self.argv_procesu.borrow().clone())
        }
        fn brak_konsoli(&self) -> Result<bool, Blad> {
            Ok(self.brak_konsoli.get())
        }
        fn zaloz_log_bez_konsoli(&self, sciezka: &Path, argv: &[String]) -> Result<(), Blad> {
            *self.log_zalozony.borrow_mut() = Some((sciezka.to_path_buf(), argv.to_vec()));
            Ok(())
        }
        fn getcwd(&self) -> Result<String, Blad> {
            Ok(self.getcwd.borrow().clone())
        }
        fn ustaw_os_env(&self, nazwa: &str, wartosc: &str) -> Result<(), Blad> {
            self.os_env.borrow_mut().push((nazwa.to_owned(), wartosc.to_owned()));
            Ok(())
        }
        fn tempdir(&self) -> Result<PathBuf, Blad> {
            Ok(self.tempdir.borrow().clone())
        }
        fn strftime(&self, _format: &str) -> Result<String, Blad> {
            Ok(self.strftime.borrow().clone())
        }
        fn log_startu(&self) -> Result<String, Blad> {
            Ok(self.log_startu.borrow().clone())
        }
        fn odswiez_path_ps(&self) -> Result<String, Blad> {
            Ok(self.odswiez_path_ps.borrow().clone())
        }
        fn sys_version_info(&self) -> Result<(i64, i64, i64), Blad> {
            Ok(self.sys_wersja.get())
        }
        fn sys_executable(&self) -> Result<String, Blad> {
            Ok(self.sys_exe.borrow().clone())
        }
        fn sqlite_wersja(&self) -> Result<String, Blad> {
            Ok(self.sqlite_wersja.borrow().clone())
        }
        fn sqlite_wersja_info(&self) -> Result<(i64, i64, i64), Blad> {
            Ok(self.sqlite_info.get())
        }
        fn fts5_ok(&self) -> Result<bool, Blad> {
            Ok(self.fts5.get())
        }
        fn uruchom_argv(&self, _argv: &[String]) -> Result<Uruchomienie, Blad> {
            Ok(self
                .uruchom_argv
                .borrow()
                .clone()
                .unwrap_or(Uruchomienie::Stdout(String::new())))
        }
        fn parsuj(&self, argv: &[String]) -> Result<WynikParsowania, Blad> {
            *self.parsuj_argv.borrow_mut() = Some(argv.to_vec());
            Ok(self
                .parsowanie
                .borrow_mut()
                .take()
                .unwrap_or(WynikParsowania::SystemExit(Some(2))))
        }
        fn blad_argumentow(&self, tekst: &str) -> Result<i32, Blad> {
            *self.blad_argumentow_tekst.borrow_mut() = Some(tekst.to_owned());
            Ok(self.blad_argumentow_kod.get())
        }
        fn pomoc(&self, temat: Option<&str>) -> Result<WynikPomocy, Blad> {
            self.pomoc.borrow_mut().push(temat.map(str::to_owned));
            match temat {
                None => Ok(WynikPomocy::Wypisano),
                Some(t) => {
                    let nazwy = self.polecenia.borrow().clone();
                    if !nazwy.iter().any(|n| n == t) {
                        Ok(WynikPomocy::Nieznane(nazwy))
                    } else if t == "serwis" {
                        Ok(WynikPomocy::Serwis)
                    } else {
                        Ok(WynikPomocy::Wypisano)
                    }
                }
            }
        }
        fn uruchom_funkcje(
            &self,
            _a: &dyn ArgumentyCli,
            _u: &Uklad,
            reszta: &[String],
            _ot: &dyn OtoczenieCli,
        ) -> Result<WynikFunkcji, Blad> {
            *self.uruchom_reszta.borrow_mut() = Some(reszta.to_vec());
            Ok(self.uruchom_funkcje.borrow_mut().take().unwrap_or(WynikFunkcji::Kod(0)))
        }
        fn ignoruj_sigint(&self) -> Result<(), Blad> {
            self.sigint_ignorowany.set(true);
            Ok(())
        }
        fn przywroc_sigint(&self) -> Result<(), Blad> {
            self.sigint_przywrocony.set(true);
            Ok(())
        }
        fn popen_wait(&self, _argv: &[String], _env: &Value) -> Result<i32, Blad> {
            Ok(self.popen_kod.get())
        }
        fn execvpe(&self, argv: &[String], env: &Value) -> Result<(), Blad> {
            self.execvpe_calls.borrow_mut().push((argv.to_vec(), env.clone()));
            Ok(())
        }
        fn katalog_aplikacji(&self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.katalog_aplikacji.borrow().clone())
        }
        fn wersja_aplikacji(&self, _app: &Path) -> Result<String, Blad> {
            Ok(self.wersja_aplikacji.borrow().clone())
        }
        fn ustawienia(&self, _u: &Uklad) -> Result<Vec<(String, String)>, Blad> {
            Ok(self.ustawienia.borrow().clone())
        }
        fn python_jarva(&self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.python_jarva.borrow().clone())
        }
        fn head_gita(&self, _katalog: &Path) -> Result<Option<String>, Blad> {
            Ok(self.head_gita.borrow().clone())
        }
        fn katalog_aliasow(&self, _env: &Value) -> Result<Option<PathBuf>, Blad> {
            Ok(self.katalog_aliasow.borrow().clone())
        }
        fn czytaj_env(&self, _plik: &Path) -> Result<Value, Blad> {
            Ok(self.czytaj_env.borrow().clone())
        }
        fn klucz_api_dobry(&self, _klucz: &Value) -> Result<bool, Blad> {
            Ok(self.klucz_api_dobry.get())
        }
        fn port_api(&self, _u: &Uklad, _env: &Value) -> Result<i64, Blad> {
            Ok(self.port_api.get())
        }
        fn port_panelu(&self, _env: &Value) -> Result<i64, Blad> {
            Ok(self.port_panelu.get())
        }
        fn adres_panelu(&self, _env: &Value) -> Result<String, Blad> {
            Ok(self.adres_panelu.borrow().clone())
        }
        fn port_zajety(&self, port: i64) -> Result<bool, Blad> {
            Ok(self.zajete_porty.borrow().contains(&port))
        }
        fn sprawdz_miejsce(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.sprawdz_miejsce.borrow().clone())
        }
        fn zatrzymanie(&self, _u: &Uklad) -> Result<Option<Value>, Blad> {
            Ok(self.zatrzymanie.borrow().clone())
        }
        fn rada_autostartu(&self, _start: bool) -> Result<String, Blad> {
            Ok(self.rada_autostartu.borrow().clone())
        }
        fn dodatki_stan(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.dodatki_stan.borrow().clone())
        }
        fn dodatki_opis(&self, _profil: &Value) -> Result<String, Blad> {
            Ok(self.dodatki_opis.borrow().clone())
        }
        fn dodatki_sprawdzenie(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.dodatki_sprawdzenie.borrow().clone())
        }
        fn panel_siec_opis_do_statusu(&self, _r: Option<&Value>) -> Result<Option<String>, Blad> {
            Ok(self.panel_siec_opis.borrow().clone())
        }
        fn bin_floty_sprawdz(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.bin_floty_sprawdz.borrow().clone())
        }
        fn bin_floty_na_zywo(&self) -> Result<Vec<String>, Blad> {
            Ok(self.bin_floty_na_zywo.borrow().clone())
        }
        fn zgody_cli_sprawdzenie(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.zgody_sprawdzenie.borrow().clone())
        }
        fn zgody_cli_sprawdzenie_ladowania(&self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.zgody_ladowania.borrow().clone())
        }
    }

    fn uklad_test(root: &Path) -> Uklad {
        Uklad {
            root: root.to_path_buf(),
            program: root.join("program"),
            dane: root.join("dane"),
            stan: root.join("stan"),
            logi: root.join("logi"),
            cache: root.join("cache"),
            build: root.join("build"),
        }
    }

    fn zainstalowany(t: &Katalog, m: &Mock) -> Uklad {
        let root = t.sciezka().join("j");
        let u = uklad_test(&root);
        fs::create_dir_all(&u.program).unwrap();
        fs::write(
            u.program.join("current.json"),
            json!({"app": "/app", "hermes": "/h", "wersja": "abc"}).to_string(),
        )
        .unwrap();
        *m.env.borrow_mut() = json!({"JARVO_ROOT": u.root.to_string_lossy()});
        u
    }

    fn repo() -> PathBuf {
        Path::new(env!("CARGO_MANIFEST_DIR")).join("..").join("..")
    }

    #[test]
    fn test_tlumacz_argparse() {
        assert_eq!(tlumacz_argparse("usage: "), "użycie: ");
        assert_eq!(tlumacz_argparse("options"), "opcje");
        assert_eq!(tlumacz_argparse("nieznany tekst"), "nieznany tekst");
    }

    #[test]
    fn test_specyfikacja_parsera() {
        let spec = specyfikacja_parsera();
        assert_eq!(spec.prog, "jarvo");
        assert_eq!(spec.argumenty.len(), 2);
        assert_eq!(spec.argumenty[0].flagi, vec!["--wersja"]);
        assert_eq!(spec.argumenty[1].metavar, Some("KATALOG"));
        let nazwy: Vec<&str> = spec
            .kroki
            .iter()
            .filter_map(|k| match k {
                KrokParsera::Polecenie(p) => Some(p.nazwa),
                KrokParsera::Modul(_) => None,
            })
            .collect();
        for oczekiwane in [
            "instaluj",
            "serwis",
            "up",
            "down",
            "status",
            "panel",
            "chat",
            "logs",
            "autostart",
            "komputer",
            "doctor",
            "update",
            "uninstall",
            "version",
            "help",
        ] {
            assert!(nazwy.contains(&oczekiwane), "{oczekiwane}");
        }
        let panel = spec
            .kroki
            .iter()
            .find_map(|k| match k {
                KrokParsera::Polecenie(p) if p.nazwa == "panel" => Some(p),
                _ => None,
            })
            .unwrap();
        assert_eq!(panel.po_argumentach, vec!["panel_siec"]);
        let chat = spec
            .kroki
            .iter()
            .find_map(|k| match k {
                KrokParsera::Polecenie(p) if p.nazwa == "chat" => Some(p),
                _ => None,
            })
            .unwrap();
        assert!(chat.bez_skrotow);
        let tryb = chat.argumenty.iter().find(|a| a.flagi == vec!["--tryb"]).unwrap();
        assert_eq!(tryb.wybory, Some(TRYBY.to_vec()));
        assert_eq!(tryb.domyslna, Some(WartoscDomyslna::Napis("auto")));
        let serwis = spec
            .kroki
            .iter()
            .find_map(|k| match k {
                KrokParsera::Polecenie(p) if p.nazwa == "serwis" => Some(p),
                _ => None,
            })
            .unwrap();
        assert!(serwis.bez_pomocy);
        let update = spec
            .kroki
            .iter()
            .find_map(|k| match k {
                KrokParsera::Polecenie(p) if p.nazwa == "update" => Some(p),
                _ => None,
            })
            .unwrap();
        let raz = update.argumenty.iter().find(|a| a.flagi == vec!["--raz"]).unwrap();
        assert_eq!(raz.pomoc, PomocArg::Ukryta);
        let uninstall = spec
            .kroki
            .iter()
            .find_map(|k| match k {
                KrokParsera::Polecenie(p) if p.nazwa == "uninstall" => Some(p),
                _ => None,
            })
            .unwrap();
        assert_eq!(uninstall.argumenty[0].dest, Some("wszystko"));
        assert_eq!(uninstall.argumenty[1].dest, Some("tak"));
        let moduly: Vec<&str> = spec
            .kroki
            .iter()
            .filter_map(|k| match k {
                KrokParsera::Modul(m) => Some(*m),
                _ => None,
            })
            .collect();
        assert!(moduly.contains(&"wiedza_cli") && moduly.contains(&"agenci"));
    }

    #[test]
    fn test_profil() {
        assert_eq!(profil("  JARVO-Web ").unwrap(), "jarvo-web");
        assert_eq!(profil("default").unwrap(), "default");
        assert_eq!(profil("Straße").unwrap(), "strasse");
        let blad = profil("../x").unwrap_err();
        assert!(blad.contains("to nie nazwa profilu"), "{blad}");
        assert!(profil("").is_err());
        assert!(profil(&"a".repeat(65)).is_err());
        assert!(profil(&"a".repeat(64)).is_ok());
    }

    #[test]
    fn test_naglowek_logu() {
        let argv = vec!["serwis".to_owned(), "--status".to_owned()];
        assert_eq!(
            naglowek_logu(&argv, "2026-10-25 10:00:00", 42),
            "=== 2026-10-25 10:00:00 jarvo serwis --status (PID 42, bez konsoli)\n"
        );
    }

    #[test]
    fn test_pliki_logow() {
        let t = Katalog::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        fs::create_dir_all(&u.logi).unwrap();
        fs::create_dir_all(u.dane.join("logs")).unwrap();
        fs::write(u.logi.join("panel.log"), "x").unwrap();
        fs::write(u.logi.join("brama.log"), "x").unwrap();
        fs::write(u.dane.join("logs").join("gateway.log"), "x").unwrap();
        fs::write(u.logi.join("inny.txt"), "x").unwrap();
        let logi = pliki_logow(&u);
        let klucze: Vec<&str> = logi.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(klucze, vec!["brama", "panel", "hermes-gateway"]);
        assert_eq!(logi[0].1, u.logi.join("brama.log"));
        let puste = pliki_logow(&uklad_test(&t.sciezka().join("inny")));
        assert!(puste.is_empty());
    }

    #[test]
    fn test_ogon() {
        let t = Katalog::nowy();
        let p = t.sciezka().join("log.txt");
        let tresc: String = (0..200).map(|i| format!("wiersz {i}\n")).collect();
        fs::write(&p, tresc).unwrap();
        let ostatnie = ogon(&p, 2).unwrap();
        assert_eq!(ostatnie, vec!["wiersz 198", "wiersz 199"]);
        assert!(ogon(&p, 0).unwrap().is_empty());
        assert_eq!(ogon(&p, 1000).unwrap().len(), 200);
        let bez_konca = t.sciezka().join("bez.txt");
        fs::write(&bez_konca, "żółć\nbez końca").unwrap();
        assert_eq!(ogon(&bez_konca, 2).unwrap(), vec!["żółć", "bez końca"]);
        let blad = ogon(&t.sciezka().join("nie-ma.txt"), 2).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(std::io::Error::kind),
            Some(std::io::ErrorKind::NotFound)
        );
    }

    #[test]
    fn test_wynik() {
        let w = wynik("korzeń", "ok", "opis", "rada");
        assert_eq!(
            w,
            json!({"nazwa": "korzeń", "stan": "ok", "opis": "opis", "rada": "rada"})
        );
        let klucze: Vec<&String> = w.as_object().unwrap().keys().collect();
        assert_eq!(klucze, vec!["nazwa", "stan", "opis", "rada"]);
    }

    #[test]
    fn test_sqlite_ok() {
        assert!(sqlite_ok(&[3, 51, 3]));
        assert!(sqlite_ok(&[3, 51, 3, 0]));
        assert!(sqlite_ok(&[4, 0, 0]));
        assert!(!sqlite_ok(&[3, 51, 2]));
        assert!(!sqlite_ok(&[3, 51]));
        assert!(!sqlite_ok(&[2, 99, 99]));
    }

    #[test]
    fn test_zainstalowane() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        assert!(!zainstalowane(&u));
        let u = zainstalowany(&t, &m);
        assert!(zainstalowane(&u));
        fs::write(u.program.join("current.json"), "{}").unwrap();
        assert!(!zainstalowane(&u));
    }

    #[test]
    fn test_zdejmij_korzen() {
        let (k, r) = zdejmij_korzen(vec!["--korzen".into(), "/x".into(), "status".into()]);
        assert_eq!(k.as_deref(), Some("/x"));
        assert_eq!(r, vec!["status"]);
        let (k, r) = zdejmij_korzen(vec!["--korzen=/y".into(), "status".into()]);
        assert_eq!(k.as_deref(), Some("/y"));
        assert_eq!(r, vec!["status"]);
        let (k, r) = zdejmij_korzen(vec!["--korzen".into()]);
        assert_eq!(k, None);
        assert_eq!(r, vec!["--korzen"]);
        let (k, r) = zdejmij_korzen(vec!["status".into()]);
        assert_eq!(k, None);
        assert_eq!(r, vec!["status"]);
        let (k, r) = zdejmij_korzen(Vec::new());
        assert_eq!(k, None);
        assert!(r.is_empty());
    }

    #[test]
    fn test_przygotuj_proces() {
        let m = Mock::nowy();
        przygotuj_proces(&m).unwrap();
        if WINDOWS {
            assert_eq!(
                m.os_env.borrow().as_slice(),
                [("NoDefaultCurrentDirectoryInExePath".to_owned(), "1".to_owned())]
            );
        } else {
            assert!(m.os_env.borrow().is_empty());
        }
    }

    #[test]
    fn test_bezpieczne_wyjscie() {
        let m = Mock::nowy();
        bezpieczne_wyjscie(&m).unwrap();
    }

    #[test]
    fn test_ustal_korzen() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let katalog = t.sciezka().join("korzen");
        let oczekiwana = system::abspath(katalog.as_os_str()).unwrap();
        ustal_korzen(&m, Some(katalog.to_string_lossy().as_ref()), true, &m).unwrap();
        assert_eq!(
            m.env_get("JARVO_ROOT").unwrap(),
            Some(Value::String(tekst_sciezki(&oczekiwana)))
        );
        assert_eq!(
            m.os_env.borrow().last().cloned(),
            Some(("JARVO_ROOT".to_owned(), tekst_sciezki(&oczekiwana)))
        );
        let m2 = Mock::nowy();
        *m2.env.borrow_mut() = json!({"JARVO_ROOT": katalog.to_string_lossy()});
        ustal_korzen(&m2, None, false, &m2).unwrap();
        assert_eq!(
            m2.env_get("JARVO_ROOT").unwrap(),
            Some(Value::String(tekst_sciezki(&oczekiwana)))
        );
        assert!(m2.os_env.borrow().is_empty());
    }

    #[test]
    fn test_uklad() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let root = t.sciezka().join("j");
        *m.env.borrow_mut() = json!({"JARVO_ROOT": root.to_string_lossy()});
        let u = uklad(&m, Some("status"), &m).unwrap().unwrap();
        assert_eq!(u.root, system::pathlib(root.as_os_str()));
        assert!(!root.exists());
        let m_zly = Mock::nowy();
        *m_zly.env.borrow_mut() = Value::Null;
        assert!(uklad(&m_zly, None, &m_zly).is_err());
    }

    #[test]
    fn test_log_bez_konsoli() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let root = t.sciezka().join("j");
        fs::create_dir_all(&root).unwrap();
        let env = json!({"JARVO_ROOT": root.to_string_lossy()});
        let p = log_bez_konsoli(&env, &m).unwrap();
        assert_eq!(
            p,
            system::pathlib(root.join("logi").join("serwis-start.log").as_os_str())
        );
        let temp = t.sciezka().join("tmp");
        *m.tempdir.borrow_mut() = temp.clone();
        let env2 = json!({"JARVO_ROOT": t.sciezka().join("nie-ma").to_string_lossy()});
        let p2 = log_bez_konsoli(&env2, &m).unwrap();
        assert_eq!(p2, system::pathlib(temp.join("jarvo-serwis-start.log").as_os_str()));
    }

    #[test]
    fn test_brak_instalacji() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        assert_eq!(brak_instalacji(&u, &m).unwrap(), 1);
        let err = m.err_tekst();
        assert!(err.contains("Jarvo nie jest zainstalowane w"));
        assert!(err.contains("Zainstaluj Jarvo jednym poleceniem"));
    }

    #[test]
    fn test_polecenie_wersja() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        *m.katalog_aplikacji.borrow_mut() = repo();
        *m.wersja_aplikacji.borrow_mut() = "abc123".to_owned();
        assert_eq!(polecenie_wersja(&u, &m).unwrap(), 0);
        let out = m.out_tekst();
        assert!(out.starts_with("Jarvo abc123 ("), "{out}");
        assert!(out.contains("Hermes "), "{out}");
        let m2 = Mock::nowy();
        let pusty = t.sciezka().join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        *m2.katalog_aplikacji.borrow_mut() = pusty;
        assert_eq!(polecenie_wersja(&u, &m2).unwrap(), 0);
        assert!(m2.out_tekst().contains("Hermes: brak manifestu"));
    }

    #[test]
    fn test_polecenie_help() {
        let m = Mock::nowy();
        let a = ArgumentyTestowe::default();
        assert_eq!(polecenie_help(&a, &m).unwrap(), 0);
        assert_eq!(m.pomoc.borrow().as_slice(), [None]);
        let a = ArgumentyTestowe {
            temat: Some("serwis".to_owned()),
            ..Default::default()
        };
        assert_eq!(polecenie_help(&a, &m).unwrap(), 0);
        assert!(m.out_tekst().contains("jarvo serwis: nadzorca bramy i panelu"));
        assert_eq!(m.pomoc.borrow().last().cloned(), Some(Some("serwis".to_owned())));
        let a = ArgumentyTestowe {
            temat: Some("status".to_owned()),
            ..Default::default()
        };
        assert_eq!(polecenie_help(&a, &m).unwrap(), 0);
        assert_eq!(m.pomoc.borrow().last().cloned(), Some(Some("status".to_owned())));
        let a = ArgumentyTestowe {
            temat: Some("nie-ma".to_owned()),
            ..Default::default()
        };
        assert_eq!(polecenie_help(&a, &m).unwrap(), 2);
        let err = m.err_tekst();
        assert!(err.contains("Nie znam polecenia 'nie-ma'"), "{err}");
        assert!(err.contains("Są: help, serwis, status."), "{err}");
        assert_eq!(m.pomoc.borrow().last().cloned(), Some(Some("nie-ma".to_owned())));
        assert_eq!(m.pomoc.borrow().len(), 4);
    }

    #[test]
    fn test_polecenie_instaluj() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let a = ArgumentyTestowe {
            bez_autostartu: true,
            web_lokalnie: true,
            bez_startu: true,
            bez_path: true,
            ..Default::default()
        };
        assert_eq!(polecenie_instaluj(&u, &a, &m).unwrap(), 0);
        assert_eq!(*m.instaluj_args.borrow(), Some((false, true, false, true)));
    }

    #[test]
    fn test_polecenie_serwis() {
        let m = Mock::nowy();
        let reszta = vec!["--status".to_owned()];
        *m.nadzorca_main.borrow_mut() = Some(WynikModulu::BrakModulu("No module".to_owned()));
        assert_eq!(polecenie_serwis(&reszta, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("brak modułu nadzorcy (No module)"));
        *m.nadzorca_main.borrow_mut() = Some(WynikModulu::Wynik(3));
        assert_eq!(polecenie_serwis(&reszta, &m, &m).unwrap(), 3);
        *m.nadzorca_main.borrow_mut() = Some(WynikModulu::SystemExit(Some(2)));
        assert_eq!(polecenie_serwis(&reszta, &m, &m).unwrap(), 2);
        *m.nadzorca_main.borrow_mut() = Some(WynikModulu::SystemExit(None));
        assert_eq!(polecenie_serwis(&reszta, &m, &m).unwrap(), 0);
    }

    #[test]
    fn test_polecenie_update() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let a = ArgumentyTestowe::default();
        let u = uklad_test(&t.sciezka().join("j"));
        assert_eq!(polecenie_update(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("nie jest zainstalowane"));
        let u = zainstalowany(&t, &m);
        *m.aktualizacja.borrow_mut() = Some(WynikModulu::BrakModulu("brak".to_owned()));
        assert_eq!(polecenie_update(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("brak modułu aktualizacji (brak)"));
        *m.aktualizacja.borrow_mut() = Some(WynikModulu::Wynik(0));
        assert_eq!(polecenie_update(&u, &a, &m, &m).unwrap(), 0);
    }

    #[test]
    fn test_polecenie_uninstall() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let a = ArgumentyTestowe::default();
        let u = uklad_test(&t.sciezka().join("j"));
        *m.odinstalowanie.borrow_mut() = Some(WynikModulu::BrakModulu("brak".to_owned()));
        assert_eq!(polecenie_uninstall(&u, &a, &m, &m).unwrap(), 1);
        let err = m.err_tekst();
        assert!(err.contains("brak modułu odinstalowania (brak)"), "{err}");
        assert!(err.contains("ręcznie"), "{err}");
        *m.odinstalowanie.borrow_mut() = Some(WynikModulu::Wynik(1));
        assert_eq!(polecenie_uninstall(&u, &a, &m, &m).unwrap(), 1);
    }

    #[test]
    fn test_polecenie_komputer() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let reszta = vec!["on".to_owned(), "--w-tle".to_owned()];
        *m.komputer.borrow_mut() = Some(WynikModulu::BrakModulu("brak".to_owned()));
        assert_eq!(polecenie_komputer(&u, &reszta, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("brak modułu Komputera (brak)"));
        *m.komputer.borrow_mut() = Some(WynikModulu::Wynik(3));
        assert_eq!(polecenie_komputer(&u, &reszta, &m, &m).unwrap(), 3);
        *m.komputer.borrow_mut() = Some(WynikModulu::SystemExit(Some(2)));
        assert_eq!(polecenie_komputer(&u, &reszta, &m, &m).unwrap(), 2);
    }

    #[test]
    fn test_polecenie_chat() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = zainstalowany(&t, &m);
        let a = ArgumentyTestowe {
            profil: "default".to_owned(),
            tryb: "pelny".to_owned(),
            ..Default::default()
        };
        *m.hermes.borrow_mut() = Some(hermes_wynik_test());
        m.na_pierwszym_planie.replace(Some(7));
        let reszta = vec!["-q".to_owned(), "hej".to_owned()];
        assert_eq!(polecenie_chat(&u, &a, &reszta, &m, &m).unwrap(), 7);
        let (checkout, argumenty) = m.hermes_args.borrow().clone().unwrap();
        assert!(czy_checkout(&checkout, "/h"));
        assert_eq!(argumenty, vec!["-p", "default", "chat", "--yolo", "-q", "hej"]);
        let (argv, env) = m.na_pierwszym_env.borrow().clone().unwrap();
        assert_eq!(
            argv,
            vec![
                "python",
                "-m",
                "hermes_cli.main",
                "-p",
                "default",
                "chat",
                "--yolo",
                "-q",
                "hej"
            ]
        );
        let mapa = env.as_object().unwrap();
        assert_eq!(mapa.get("JARVO_TRYB_ZGOD"), Some(&json!("pelny")));
        assert_eq!(mapa.get("JARVO_FOLDER_PROJEKTU"), Some(&json!("/cwd")));
        assert!(!mapa.contains_key("HERMES_YOLO_MODE"));
        assert_eq!(mapa.get("HERMES_HOME"), Some(&json!(tekst_sciezki(&u.dane))));
        let sep = if WINDOWS { ";" } else { ":" };
        let dane = tekst_sciezki(&u.dane);
        assert_eq!(
            mapa.get("HERMES_WRITE_SAFE_ROOT")
                .and_then(Value::as_str)
                .unwrap()
                .split(sep)
                .collect::<Vec<_>>(),
            vec![dane.as_str(), "/cwd"]
        );
        let a = ArgumentyTestowe {
            profil: "web".to_owned(),
            tryb: "auto".to_owned(),
            ..Default::default()
        };
        assert_eq!(polecenie_chat(&u, &a, &reszta, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("etap E4"));
        fs::write(u.program.join("current.json"), json!({"app": "/app"}).to_string()).unwrap();
        assert_eq!(polecenie_chat(&u, &a, &reszta, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("nie jest zainstalowane"));
    }

    fn hermes_wynik_test() -> WynikModulu<Vec<String>> {
        WynikModulu::Wynik(vec![
            "python".into(),
            "-m".into(),
            "hermes_cli.main".into(),
            "-p".into(),
            "default".into(),
            "chat".into(),
            "--yolo".into(),
            "-q".into(),
            "hej".into(),
        ])
    }

    fn czy_checkout(checkout: &Path, oczekiwana: &str) -> bool {
        checkout == system::pathlib(OsStr::new(oczekiwana))
    }

    #[test]
    fn test_serwis_z_panelem() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        *m.adres_panelu.borrow_mut() = "http://127.0.0.1:19199/".to_owned();
        *m.stan_panelu.borrow_mut() = ("nasz".to_owned(), String::new());
        assert_eq!(
            serwis_z_panelem(&u, &m, &m).unwrap().as_deref(),
            Some("http://127.0.0.1:19199/")
        );
        *m.zdejmij.borrow_mut() = Some("zły znacznik".to_owned());
        assert!(serwis_z_panelem(&u, &m, &m).unwrap().is_none());
        assert!(m.err_tekst().contains("BŁĄD: zły znacznik"));
        *m.zdejmij.borrow_mut() = None;
        *m.stan_panelu.borrow_mut() = ("obcy".to_owned(), "opis".to_owned());
        assert!(serwis_z_panelem(&u, &m, &m).unwrap().is_none());
        assert!(m.err_tekst().contains("BŁĄD: port trzyma inny program"));
        *m.stan_panelu.borrow_mut() = ("brak".to_owned(), String::new());
        *m.stan_serwisu.borrow_mut() = (None, "brak modułu nadzorcy (No module)".to_owned());
        assert!(serwis_z_panelem(&u, &m, &m).unwrap().is_none());
        assert!(m.err_tekst().contains("Uruchom instalację ponownie."));
        *m.stan_serwisu.borrow_mut() = (None, "powód".to_owned());
        m.out.borrow_mut().clear();
        m.err.borrow_mut().clear();
        assert_eq!(
            serwis_z_panelem(&u, &m, &m).unwrap().as_deref(),
            Some("http://127.0.0.1:9119/")
        );
        let out = m.out_tekst();
        assert!(out.contains("Serwis nie działa: uruchamiam go…"), "{out}");
        assert!(out.contains("Serwis uruchomiony w tle (PID 1)."), "{out}");
        *m.uruchom_serwis.borrow_mut() = Err("nie wstał".to_owned());
        assert!(serwis_z_panelem(&u, &m, &m).unwrap().is_none());
        assert!(m.err_tekst().contains("BŁĄD: nie wstał"));
        *m.uruchom_serwis.borrow_mut() = Ok("w tle (PID 1)".to_owned());
        *m.czekaj_na_panel.borrow_mut() = Err("limit".to_owned());
        assert!(serwis_z_panelem(&u, &m, &m).unwrap().is_none());
        assert!(m.err_tekst().contains("BŁĄD: limit"));
    }

    #[test]
    fn test_polecenie_panel() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let a = ArgumentyTestowe::default();
        assert_eq!(polecenie_panel(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("nie jest zainstalowane"));
        let u = zainstalowany(&t, &m);
        *m.stan_panelu.borrow_mut() = ("nasz".to_owned(), String::new());
        *m.adres_panelu.borrow_mut() = "http://127.0.0.1:19199/".to_owned();
        m.out.borrow_mut().clear();
        assert_eq!(polecenie_panel(&u, &a, &m, &m).unwrap(), 0);
        assert!(m.out_tekst().contains("Panel: http://127.0.0.1:19199/"));
        assert_eq!(m.otworz_calls.borrow().as_slice(), ["http://127.0.0.1:19199/"]);
        let a = ArgumentyTestowe {
            bez_przegladarki: true,
            ..Default::default()
        };
        assert_eq!(polecenie_panel(&u, &a, &m, &m).unwrap(), 0);
        assert_eq!(m.otworz_calls.borrow().len(), 1);
        *m.stan_panelu.borrow_mut() = ("obcy".to_owned(), "opis".to_owned());
        assert_eq!(polecenie_panel(&u, &a, &m, &m).unwrap(), 1);
    }

    #[test]
    fn test_polecenie_up() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        m.instaluj_domyslne_kod.set(0);
        assert_eq!(polecenie_up(&u, &m, &m).unwrap(), 0);
        let out = m.out_tekst();
        assert!(out.contains("Jarvo nie jest zainstalowane w"), "{out}");
        assert!(out.contains("instaluję (jak `jarvo instaluj`)."), "{out}");
        assert!(out.contains("Jarvo działa. Panel: http://127.0.0.1:9119/"), "{out}");
        let m2 = Mock::nowy();
        let u2 = zainstalowany(&t, &m2);
        *m2.stan_panelu.borrow_mut() = ("nasz".to_owned(), String::new());
        assert_eq!(polecenie_up(&u2, &m2, &m2).unwrap(), 0);
        assert!(m2.out_tekst().contains("Jarvo działa. Panel:"));
        *m2.stan_panelu.borrow_mut() = ("obcy".to_owned(), "opis".to_owned());
        assert_eq!(polecenie_up(&u2, &m2, &m2).unwrap(), 1);
    }

    #[test]
    fn test_polecenie_down() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        assert_eq!(polecenie_down(&u, &m, &m).unwrap(), 0);
        assert!(
            m.out_tekst()
                .contains("Serwis nie działa (Jarvo nie jest zainstalowane w tym katalogu).")
        );
        fs::create_dir_all(&u.stan).unwrap();
        *m.stan_serwisu.borrow_mut() = (None, "brak".to_owned());
        *m.oznacz.borrow_mut() = Ok(Some(false));
        m.out.borrow_mut().clear();
        assert_eq!(polecenie_down(&u, &m, &m).unwrap(), 0);
        let out = m.out_tekst();
        assert!(out.contains("Serwis nie działa (brak)."), "{out}");
        assert!(out.contains("nie zna znacznika zatrzymania"), "{out}");
        assert!(!out.contains("Zatrzymuję"), "{out}");
        *m.stan_serwisu.borrow_mut() = (Some(json!({})), String::new());
        *m.oznacz.borrow_mut() = Ok(Some(true));
        m.out.borrow_mut().clear();
        assert_eq!(polecenie_down(&u, &m, &m).unwrap(), 0);
        let out = m.out_tekst();
        assert!(out.contains("Zatrzymuję serwis (brama kończy trwające tury)…"), "{out}");
        assert!(out.contains("Serwis zatrzymany."), "{out}");
        assert!(out.contains("Nie wstanie sam"), "{out}");
        *m.zatrzymaj.borrow_mut() = Err("nie zatrzymał się".to_owned());
        assert_eq!(polecenie_down(&u, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("BŁĄD: nie zatrzymał się"));
        *m.zatrzymaj.borrow_mut() = Ok(true);
        *m.stan_serwisu.borrow_mut() = (None, "brak".to_owned());
        *m.oznacz.borrow_mut() = Err("nie zapisano".to_owned());
        m.err.borrow_mut().clear();
        assert_eq!(polecenie_down(&u, &m, &m).unwrap(), 0);
        assert!(m.err_tekst().contains("Uwaga: nie zapisano."));
    }

    #[test]
    fn test_porty() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        m.port_panelu.set(19199);
        m.port_api.set(8642);
        let wynik = porty(&u, &json!({}), &m).unwrap();
        assert_eq!(
            wynik,
            vec![
                ("panel".to_owned(), 19199),
                ("API bramy".to_owned(), 8642),
                ("podgląd HQ".to_owned(), 9120),
            ]
        );
    }

    #[test]
    fn test_stan_nakladki() {
        let t = Katalog::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        assert!(stan_nakladki(&u).is_none());
        fs::create_dir_all(&u.build).unwrap();
        fs::write(
            u.build.join("BUILD.json"),
            json!({"nakladka": {"sciezka": "/n", "commit": "abc"}}).to_string(),
        )
        .unwrap();
        assert_eq!(stan_nakladki(&u), Some(json!({"sciezka": "/n", "commit": "abc"})));
        fs::write(
            u.build.join("BUILD.json"),
            json!({"nakladka": {"sciezka": ""}}).to_string(),
        )
        .unwrap();
        assert_eq!(stan_nakladki(&u), None);
    }

    #[test]
    fn test_pidy_jarva() {
        let stan = json!({
            "nadzorca": {"pid": 100},
            "uslugi": {
                "brama": {"pid": 101, "pidy": [111, 112]},
                "panel": {"pid": 102, "pidy": ["x", 113]}
            }
        });
        let pidy = pidy_jarva(&stan);
        for p in [100, 101, 102, 111, 112, 113] {
            assert!(pidy.contains(&p), "{p}");
        }
        assert!(!pidy.contains(&1));
        assert!(pidy_jarva(&json!([])).is_empty());
        assert!(pidy_jarva(&json!({"nadzorca": {"pid": "x"}})).is_empty());
    }

    #[test]
    fn test_opis_uslug() {
        let stan = json!({
            "uslugi": {
                "brama": {"stan": "dziala", "gotowa": true, "pid": 101, "restarty": 0, "powod": ""},
                "panel": {"stan": "dziala", "pid": 102, "ostatni_kod": 78, "powod": "x"}
            }
        });
        assert_eq!(
            opis_uslug(&stan).unwrap(),
            vec![
                "    brama: dziala, gotowa, PID 101",
                "    panel: dziala, PID 102, kod 78, powód x"
            ]
        );
        let obcy = json!({"x": 1, "y": {"a": 2}, "z": [1]});
        assert_eq!(opis_uslug(&obcy).unwrap(), vec!["    x: 1"]);
        let proste = json!({"uslugi": {"a": "dziala"}});
        assert_eq!(opis_uslug(&proste).unwrap(), vec!["    a: dziala"]);
    }

    #[test]
    fn test_opis_autostartu() {
        assert_eq!(
            opis_autostartu(&json!({"sprawdzony": false, "powod": "brak instalacji"})).unwrap(),
            "nie sprawdzony (brak instalacji)"
        );
        assert_eq!(
            opis_autostartu(&json!({"opis": "włączony (test)"})).unwrap(),
            "włączony (test)"
        );
        assert_eq!(opis_autostartu(&json!({"wlaczony": true})).unwrap(), "włączony");
        assert_eq!(
            opis_autostartu(&json!({"wlaczony": false})).unwrap(),
            "wyłączony (jarvo autostart on)"
        );
        assert_eq!(opis_autostartu(&json!({})).unwrap(), "?");
        assert_eq!(opis_autostartu(&json!({"a": 1, "b": "x"})).unwrap(), "a: 1, b: x");
    }

    #[test]
    fn test_opis_panelu() {
        assert_eq!(opis_panelu(&json!({"stan": "nasz"})).unwrap(), "odpowiada panel Jarva");
        assert_eq!(
            opis_panelu(&json!({"stan": "obcy", "opis": "ktoś"})).unwrap(),
            "port trzyma inny program: ktoś"
        );
        assert_eq!(
            opis_panelu(&json!({"stan": "brak", "opis": "brak odpowiedzi"})).unwrap(),
            "nie odpowiada (brak odpowiedzi)"
        );
    }

    #[test]
    fn test_opis_statusu() {
        let m = Mock::nowy();
        *m.panel_siec_opis.borrow_mut() = Some("wyłączony (jarvo panel siec on)".to_owned());
        let r = json!({
            "root": "/r",
            "zainstalowane": false,
            "serwis": {"dziala": true},
            "autostart": {},
            "porty": {},
            "panel": "http://127.0.0.1:9119/",
            "panel_siec": {"wlaczony": false}
        });
        let opis = opis_statusu(&r, &m).unwrap();
        assert!(opis.contains("Jarvo: /r"));
        assert!(opis.contains("instalacja: brak."));
        assert!(opis.contains("serwis:     działa"));
        assert!(opis.contains("porty:      "));
        assert!(opis.contains("panel:      http://127.0.0.1:9119/ (nie odpowiada (None))"));
        assert!(opis.contains("w sieci:    wyłączony (jarvo panel siec on)"));
        assert!(opis.contains("nakładka:   brak"));
        let r2 = json!({
            "root": "/r",
            "zainstalowane": true,
            "wersja": "abc",
            "app": "/app",
            "hermes": "/h",
            "narzedzia": {"uv": "1.2"},
            "profil": {"profil": "lekka", "dodatki": {}},
            "serwis": {
                "dziala": false,
                "powod": "brak",
                "proces_zyje": false,
                "z_pliku": false,
                "zatrzymanie": {"powod": "jarvo down", "kiedy": "2026-10-25T10:00:00"},
                "stan": {"uslugi": {"brama": {"stan": "postój"}}}
            },
            "autostart": {"wlaczony": true},
            "porty": {"9119": {"nazwa": "panel", "zajety": false}},
            "panel": "http://127.0.0.1:9119/",
            "panel_jarva": {"stan": "nasz"},
            "nakladka": {"sciezka": "/n", "commit": "abc"}
        });
        let opis2 = opis_statusu(&r2, &m).unwrap();
        assert!(opis2.contains("wersja:     abc (/app)"), "{opis2}");
        assert!(opis2.contains("Hermes:     /h"), "{opis2}");
        assert!(opis2.contains("narzędzia:  uv 1.2"), "{opis2}");
        assert!(
            opis2.contains("profil:     pełna (wszystkie części instalacji)"),
            "{opis2}"
        );
        assert!(
            opis2.contains(
                "serwis:     zatrzymany (jarvo down, 2026-10-25T10:00:00): autostart go nie uruchomi, start: jarvo up"
            ),
            "{opis2}"
        );
        assert!(opis2.contains("    brama: postój"), "{opis2}");
        assert!(opis2.contains("autostart:  włączony"), "{opis2}");
        assert!(opis2.contains("porty:      9119 wolny (panel)"), "{opis2}");
        assert!(
            opis2.contains("panel:      http://127.0.0.1:9119/ (odpowiada panel Jarva)"),
            "{opis2}"
        );
        assert!(opis2.contains("nakładka:   /n abc"), "{opis2}");
    }

    #[test]
    fn test_zbierz_status() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = zainstalowany(&t, &m);
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.stan.join("narzedzia.json"),
            json!({"uv": {"wersja": "1.2"}, "zly": 3}).to_string(),
        )
        .unwrap();
        *m.stan_serwisu.borrow_mut() = (None, "brak".to_owned());
        *m.nadzorca_stan.borrow_mut() = json!({"dziala": true, "uslugi": {}});
        *m.dodatki_stan.borrow_mut() = json!({"profil": "lekka", "dodatki": {}});
        *m.stan_autostartu.borrow_mut() = json!({"wlaczony": false});
        *m.panel_siec_status.borrow_mut() = json!({"wlaczony": false});
        let status = zbierz_status(&u, &m, &m).unwrap();
        assert_eq!(status["root"], json!(tekst_sciezki(&u.root)));
        assert_eq!(status["zainstalowane"], json!(true));
        assert_eq!(status["narzedzia"], json!({"uv": "1.2"}));
        assert_eq!(status["profil"], json!({"profil": "lekka", "dodatki": {}}));
        assert_eq!(status["serwis"]["dziala"], json!(false));
        assert_eq!(status["serwis"]["powod"], json!("brak"));
        assert_eq!(status["serwis"]["z_pliku"], json!(true));
        assert_eq!(status["serwis"]["proces_zyje"], json!(true));
        assert_eq!(status["serwis"]["zatrzymanie"], Value::Null);
        assert_eq!(status["porty"]["9119"]["zajety"], json!(false));
        assert_eq!(status["panel"], json!("http://127.0.0.1:9119/"));
        assert_eq!(
            status["panel_jarva"],
            json!({"stan": "brak", "opis": "nikt nie słucha"})
        );
        assert_eq!(status["panel_siec"], json!({"wlaczony": false}));
        m.zajete_porty.borrow_mut().insert(9119);
        *m.stan_panelu.borrow_mut() = ("nasz".to_owned(), String::new());
        *m.stan_serwisu.borrow_mut() = (Some(json!({"nadzorca": {"pid": 1}, "uslugi": {}})), String::new());
        *m.zatrzymanie.borrow_mut() = Some(json!({"powod": "jarvo down"}));
        let status2 = zbierz_status(&u, &m, &m).unwrap();
        assert_eq!(status2["serwis"]["dziala"], json!(true));
        assert_eq!(status2["serwis"]["z_pliku"], json!(false));
        assert_eq!(status2["serwis"]["zatrzymanie"], json!({"powod": "jarvo down"}));
        assert_eq!(status2["panel_jarva"], json!({"stan": "nasz", "opis": ""}));
        assert_eq!(status2["porty"]["9119"]["zajety"], json!(true));
    }

    #[test]
    fn test_polecenie_status() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let a = ArgumentyTestowe {
            json: true,
            ..Default::default()
        };
        *m.stan_serwisu.borrow_mut() = (None, "brak".to_owned());
        assert_eq!(polecenie_status(&u, &a, &m, &m).unwrap(), 1);
        let raport: Value = serde_json::from_str(&m.out_tekst()).unwrap();
        assert_eq!(raport["root"], json!(tekst_sciezki(&u.root)));
        assert_eq!(raport["serwis"]["dziala"], json!(false));
        m.out.borrow_mut().clear();
        *m.stan_serwisu.borrow_mut() = (Some(json!({})), String::new());
        assert_eq!(polecenie_status(&u, &a, &m, &m).unwrap(), 0);
        let raport: Value = serde_json::from_str(&m.out_tekst()).unwrap();
        assert_eq!(raport["serwis"]["dziala"], json!(true));
    }

    #[test]
    fn test_polecenie_logs() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        fs::create_dir_all(&u.logi).unwrap();
        fs::create_dir_all(u.dane.join("logs")).unwrap();
        let brama: String = (0..200).map(|i| format!("brama {i}\n")).collect();
        fs::write(u.logi.join("brama.log"), brama).unwrap();
        fs::write(u.logi.join("panel.log"), "panel start\nżółć gotowe\n").unwrap();
        fs::write(u.dane.join("logs").join("gateway.log"), "hermes brama\n").unwrap();
        let a = ArgumentyTestowe::default();
        assert_eq!(polecenie_logs(&u, &a, &m, &m).unwrap(), 0);
        let out = m.out_tekst();
        assert!(out.contains("==> brama"), "{out}");
        assert!(out.contains("brama 199"), "{out}");
        assert!(out.contains("brama 199"), "{out}");
        assert!(!out.contains("brama 150"), "{out}");
        assert!(out.contains("żółć gotowe"), "{out}");
        assert!(out.contains("jarvo logs hermes"), "{out}");
        assert!(!out.contains("hermes brama"), "{out}");
        m.out.borrow_mut().clear();
        let a = ArgumentyTestowe {
            usluga: Some("brama".to_owned()),
            wiersze: Some(2),
            ..Default::default()
        };
        assert_eq!(polecenie_logs(&u, &a, &m, &m).unwrap(), 0);
        assert_eq!(m.out.borrow().as_slice(), ["brama 198", "brama 199"]);
        m.out.borrow_mut().clear();
        let a = ArgumentyTestowe {
            usluga: Some("nieznany".to_owned()),
            ..Default::default()
        };
        assert_eq!(polecenie_logs(&u, &a, &m, &m).unwrap(), 2);
        assert!(m.err_tekst().contains("Nie znam logu 'nieznany'"));
        let a = ArgumentyTestowe {
            usluga: Some("panel".to_owned()),
            sledz: true,
            ..Default::default()
        };
        m.czekaj_przerwane.set(true);
        assert_eq!(polecenie_logs(&u, &a, &m, &m).unwrap(), 0);
        let pusty = Mock::nowy();
        let u2 = uklad_test(&t.sciezka().join("pusty"));
        let a2 = ArgumentyTestowe::default();
        assert_eq!(polecenie_logs(&u2, &a2, &pusty, &pusty).unwrap(), 1);
        assert!(pusty.err_tekst().contains("Brak logów w"));
    }

    #[test]
    fn test_sledz_logi() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let p = t.sciezka().join("panel.log");
        fs::write(&p, "start\n").unwrap();
        let p1 = p.clone();
        m.czekaj_skrypt.borrow_mut().push_back(Box::new(move || {
            let mut tresc = fs::read_to_string(&p1).unwrap();
            tresc.push_str("nowy 1\npół");
            fs::write(&p1, tresc).unwrap();
        }));
        let p2 = p.clone();
        m.czekaj_skrypt.borrow_mut().push_back(Box::new(move || {
            fs::write(&p2, "po rotacji\n").unwrap();
        }));
        m.czekaj_skrypt.borrow_mut().push_back(Box::new(|| {}));
        let pliki = vec![("panel".to_owned(), p.clone())];
        assert_eq!(sledz_logi(&pliki, &m, Some(3), &m).unwrap(), 0);
        assert_eq!(m.out.borrow().as_slice(), ["nowy 1", "po rotacji"]);
        let m2 = Mock::nowy();
        m2.czekaj_przerwane.set(true);
        assert_eq!(sledz_logi(&pliki, &m2, None, &m2).unwrap(), 0);
    }

    #[test]
    fn test_polecenie_autostart() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let a = ArgumentyTestowe {
            akcja: Some("on".to_owned()),
            ..Default::default()
        };
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("nie jest zainstalowane"));
        let u = zainstalowany(&t, &m);
        m.err.borrow_mut().clear();
        *m.autostart_wlacz.borrow_mut() = Some(WynikAutostartu::Ok);
        *m.stan_autostartu.borrow_mut() = json!({"wlaczony": true, "opis": "włączony"});
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 0);
        assert!(m.out_tekst().contains("Autostart: włączony"));
        m.err.borrow_mut().clear();
        *m.autostart_wlacz.borrow_mut() = Some(blad_autostartu_test());
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 1);
        let err = m.err_tekst();
        assert!(err.contains("BŁĄD: Brak usług"), "{err}");
        assert!(err.contains("Rada: Rada autostartu."), "{err}");
        let a = ArgumentyTestowe {
            akcja: Some("off".to_owned()),
            ..Default::default()
        };
        *m.autostart_wylacz.borrow_mut() = Some(WynikAutostartu::BrakModulu("brak".to_owned()));
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.err_tekst().contains("brak modułu autostartu (brak)"));
        let a = ArgumentyTestowe {
            akcja: Some("status".to_owned()),
            ..Default::default()
        };
        *m.autostart_status.borrow_mut() = Some(WynikModulu::Wynik(json!({"wlaczony": false, "opis": "wyłączony"})));
        m.out.borrow_mut().clear();
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 0);
        assert!(m.out_tekst().contains("Autostart: wyłączony"));
        *m.autostart_status.borrow_mut() = Some(WynikModulu::BrakModulu("brak".to_owned()));
        assert_eq!(polecenie_autostart(&u, &a, &m, &m).unwrap(), 1);
    }

    fn blad_autostartu_test() -> WynikAutostartu {
        WynikAutostartu::BladAutostartu("Brak usług".to_owned())
    }

    #[test]
    fn test_bin() {
        let t = Katalog::nowy();
        let dir = t.sciezka().join("narzedzia");
        fs::create_dir_all(&dir).unwrap();
        let nazwa = if WINDOWS { "uv.exe" } else { "uv" };
        let plik = dir.join(nazwa);
        fs::write(&plik, b"x").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut uprawnienia = fs::metadata(&plik).unwrap().permissions();
            uprawnienia.set_mode(0o755);
            fs::set_permissions(&plik, uprawnienia).unwrap();
        }
        let narz = json!({"uv": {"bin": [dir.to_string_lossy()]}});
        assert_eq!(bin(&narz, "uv", "uv").unwrap(), Some(plik.clone()));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let bez_prawa = dir.join("uv-bez-prawa");
            fs::write(&bez_prawa, b"x").unwrap();
            fs::set_permissions(&bez_prawa, fs::Permissions::from_mode(0o644)).unwrap();
            let narz_bez = json!({"uv": {"bin": [dir.to_string_lossy()]}});
            assert_eq!(bin(&narz_bez, "uv", "uv-bez-prawa").unwrap(), None);
        }
        assert_eq!(bin(&json!({}), "uv", "uv").unwrap(), None);
        let wzgledny = json!({"uv": {"bin": ["."], "katalog": "."}});
        assert_eq!(bin(&wzgledny, "uv", "uv").unwrap(), None);
        let zly = json!({"uv": {"bin": [t.sciezka().join("nie-ma").to_string_lossy()]}});
        assert_eq!(bin(&zly, "uv", "uv").unwrap(), None);
    }

    fn zrob_wykonywalny(p: &Path) {
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mut uprawnienia = fs::metadata(p).unwrap().permissions();
            uprawnienia.set_mode(0o755);
            fs::set_permissions(p, uprawnienia).unwrap();
        }
        #[cfg(not(unix))]
        {
            let _ = p;
        }
    }

    #[test]
    fn test_sprawdz_korzen() {
        let t = Katalog::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_korzen(&u);
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("nie istnieje"));
        fs::create_dir_all(&u.root).unwrap();
        let w = sprawdz_korzen(&u);
        assert_eq!(w["stan"], json!("ok"));
        assert!(w["opis"].as_str().unwrap().contains("zapis działa"));
        assert_eq!(fs::read_dir(&u.root).unwrap().count(), 0);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let plik = temp_plik_doctora(&u.root).unwrap();
            assert_eq!(fs::metadata(&plik.0).unwrap().permissions().mode() & 0o777, 0o600);
            let sciezka = plik.0.clone();
            drop(plik);
            assert!(!sciezka.exists());
        }
        let u_onedrive = uklad_test(&t.sciezka().join("OneDrive").join("Jarvo"));
        fs::create_dir_all(&u_onedrive.root).unwrap();
        let w = sprawdz_korzen(&u_onedrive);
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["rada"].as_str().unwrap().contains("SQLite"));
        #[cfg(not(windows))]
        {
            let mut u_prog = uklad_test(&t.sciezka().join("ascii"));
            fs::create_dir_all(&u_prog.root).unwrap();
            u_prog.program = t.sciezka().join("żółć");
            let w = sprawdz_korzen(&u_prog);
            assert_eq!(w["stan"], json!("blad"));
            assert!(w["opis"].as_str().unwrap().contains("znaki spoza ASCII"));
        }
    }

    #[test]
    fn test_sprawdz_miejsce() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let oczekiwane = json!({
            "nazwa": "wolne miejsce", "stan": "ok", "opis": "Jarvo zajmuje 0,02 GB", "rada": ""
        });
        *m.sprawdz_miejsce.borrow_mut() = oczekiwane.clone();
        assert_eq!(sprawdz_miejsce(&u, &m).unwrap(), oczekiwane);
    }

    #[test]
    fn test_sprawdz_python() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        m.sys_wersja.set((3, 11, 0));
        let w = sprawdz_python(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("za stary"));
        m.sys_wersja.set((3, 13, 0));
        let w = sprawdz_python(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        let u2 = zainstalowany(&t, &m);
        let exe = t.sciezka().join("python3");
        let jarva = t.sciezka().join("jarva-python");
        fs::write(&exe, b"").unwrap();
        fs::write(&jarva, b"").unwrap();
        *m.sys_exe.borrow_mut() = exe.to_string_lossy().into_owned();
        *m.python_jarva.borrow_mut() = jarva;
        let w = sprawdz_python(&u2, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["rada"].as_str().unwrap().contains("jarvo doctor"));
        *m.python_jarva.borrow_mut() = exe;
        let w = sprawdz_python(&u2, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
    }

    #[test]
    fn test_sprawdz_sqlite() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        m.sqlite_info.set((3, 50, 0));
        let w = sprawdz_sqlite(&u, &m).unwrap();
        assert_eq!(w[0]["stan"], json!("blad"));
        assert!(w[0]["opis"].as_str().unwrap().contains("WAL-reset"));
        m.sqlite_info.set((3, 53, 0));
        m.fts5.set(false);
        let w = sprawdz_sqlite(&u, &m).unwrap();
        assert_eq!(w[0]["stan"], json!("blad"));
        assert!(w[0]["opis"].as_str().unwrap().contains("FTS5"));
        m.fts5.set(true);
        let w = sprawdz_sqlite(&u, &m).unwrap();
        assert_eq!(w[0]["stan"], json!("ok"));
        let u2 = zainstalowany(&t, &m);
        let checkout = t.sciezka().join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            u2.program.join("current.json"),
            json!({"app": "/app", "hermes": checkout.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let py = srodowisko::hermes_python(&checkout);
        fs::create_dir_all(py.parent().unwrap()).unwrap();
        fs::write(&py, b"").unwrap();
        *m.uruchom_argv.borrow_mut() = Some(Uruchomienie::Stdout("3.53.0\n".to_owned()));
        let w = sprawdz_sqlite(&u2, &m).unwrap();
        assert_eq!(w.len(), 2);
        assert_eq!(w[1]["nazwa"], json!("SQLite Hermesa"));
        assert_eq!(w[1]["stan"], json!("ok"));
        *m.uruchom_argv.borrow_mut() = Some(Uruchomienie::BladSubprocess("timeout".to_owned()));
        let w = sprawdz_sqlite(&u2, &m).unwrap();
        assert_eq!(w[1]["stan"], json!("blad"));
        assert!(w[1]["opis"].as_str().unwrap().starts_with("? w "));
    }

    #[test]
    fn test_sprawdz_uv() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_uv(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("brak"));
        let dir = t.sciezka().join("uv-bin");
        fs::create_dir_all(&dir).unwrap();
        let plik = dir.join(if WINDOWS { "uv.exe" } else { "uv" });
        fs::write(&plik, b"x").unwrap();
        zrob_wykonywalny(&plik);
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.stan.join("narzedzia.json"),
            json!({"uv": {"bin": [dir.to_string_lossy()]}}).to_string(),
        )
        .unwrap();
        let oczekiwana = manifest::wersja(&manifest::wczytaj(&repo()).unwrap(), "uv").unwrap();
        *m.uruchom_argv.borrow_mut() = Some(Uruchomienie::Stdout(format!("uv {oczekiwana} (test)\n")));
        let w = sprawdz_uv(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        *m.uruchom_argv.borrow_mut() = Some(Uruchomienie::Stdout("uv 0.0.1\n".to_owned()));
        let w = sprawdz_uv(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("manifest ma"));
        *m.uruchom_argv.borrow_mut() = Some(Uruchomienie::BladSubprocess("brak".to_owned()));
        let w = sprawdz_uv(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("się nie uruchamia"));
    }

    #[test]
    fn test_sprawdz_hermesa() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("brak checkoutu"));
        let u = zainstalowany(&t, &m);
        let checkout = t.sciezka().join("hermes");
        fs::create_dir_all(&checkout).unwrap();
        fs::write(
            u.program.join("current.json"),
            json!({"app": "/app", "hermes": checkout.to_string_lossy()}).to_string(),
        )
        .unwrap();
        let pin = manifest::hermes(&repo()).unwrap();
        let commit = pin["commit"].as_str().unwrap().to_owned();
        *m.head_gita.borrow_mut() = Some("0".repeat(40));
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("a pin ma"));
        assert!(w["rada"].as_str().unwrap().contains("hermes update"));
        *m.head_gita.borrow_mut() = Some(commit.clone());
        let py = srodowisko::hermes_python(&checkout);
        fs::create_dir_all(py.parent().unwrap()).unwrap();
        fs::write(&py, b"").unwrap();
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        assert!(w["opis"].as_str().unwrap().contains(&commit[..7]));
        fs::remove_file(&py).unwrap();
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("brak środowiska"));
        *m.head_gita.borrow_mut() = None;
        fs::write(checkout.join(".hermes_build_sha"), format!("{commit}\n")).unwrap();
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        fs::write(&py, b"").unwrap();
        let w = sprawdz_hermesa(&u, &repo(), &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
    }

    #[test]
    fn test_sprawdz_porty() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_porty(&u, &m, None, &m).unwrap();
        assert_eq!(w.len(), 3);
        assert!(w.iter().all(|x| x["stan"] == json!("ok")));
        m.zajete_porty.borrow_mut().insert(9119);
        *m.stan_panelu.borrow_mut() = ("obcy".to_owned(), "opis".to_owned());
        *m.sluchacz.borrow_mut() = Some((999, "obcy.exe".to_owned()));
        let w = sprawdz_porty(&u, &m, None, &m).unwrap();
        let panel = w.iter().find(|x| x["nazwa"] == json!("port 9119 (panel)")).unwrap();
        assert_eq!(panel["stan"], json!("blad"));
        assert!(panel["opis"].as_str().unwrap().contains("zajęty: opis"));
        *m.stan_panelu.borrow_mut() = ("brak".to_owned(), "brak odpowiedzi".to_owned());
        *m.sluchacz.borrow_mut() = Some((112, "python.exe".to_owned()));
        let stan = json!({
            "nadzorca": {"pid": 100},
            "uslugi": {"panel": {"pid": 102, "pidy": [112]}}
        });
        let w = sprawdz_porty(&u, &m, Some(&stan), &m).unwrap();
        let panel = w.iter().find(|x| x["nazwa"] == json!("port 9119 (panel)")).unwrap();
        assert_eq!(panel["stan"], json!("ok"));
        assert!(
            panel["opis"]
                .as_str()
                .unwrap()
                .contains("używa go Jarvo (python.exe, PID 112)")
        );
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.stan.join("nadzorca-ukryte.json"),
            r#"{"uslugi": {"hermes-panel": {"pid": 113, "pidy": [113]}}}"#,
        )
        .unwrap();
        *m.sluchacz.borrow_mut() = Some((113, "hermes".to_owned()));
        let w = sprawdz_porty(&u, &m, Some(&stan), &m).unwrap();
        assert!(
            w.iter()
                .any(|x| x["opis"].as_str().unwrap().contains("używa go Jarvo (hermes, PID 113)"))
        );
        *m.sluchacz.borrow_mut() = Some((999, "obcy.exe".to_owned()));
        let w = sprawdz_porty(&u, &m, Some(&stan), &m).unwrap();
        let panel = w.iter().find(|x| x["nazwa"] == json!("port 9119 (panel)")).unwrap();
        assert_eq!(panel["stan"], json!("uwaga"));
        assert!(panel["opis"].as_str().unwrap().contains("nie przez usługę Jarva"));
        m.zajete_porty.borrow_mut().clear();
        let w = sprawdz_porty(&u, &m, Some(&stan), &m).unwrap();
        let panel = w.iter().find(|x| x["nazwa"] == json!("port 9119 (panel)")).unwrap();
        assert_eq!(panel["stan"], json!("uwaga"));
        assert!(
            panel["opis"]
                .as_str()
                .unwrap()
                .contains("serwis działa, ale nikt nie słucha")
        );
        m.zajete_porty.borrow_mut().insert(9119);
        *m.stan_panelu.borrow_mut() = ("nasz".to_owned(), String::new());
        let w = sprawdz_porty(&u, &m, None, &m).unwrap();
        let panel = w.iter().find(|x| x["nazwa"] == json!("port 9119 (panel)")).unwrap();
        assert_eq!(panel["opis"], json!("panel Jarva"));
    }

    #[test]
    fn test_sprawdz_autostart() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_autostart(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("nie sprawdzony"));
        let u = zainstalowany(&t, &m);
        *m.stan_autostartu.borrow_mut() = json!({"sprawdzony": false, "powod": "brak"});
        let w = sprawdz_autostart(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["rada"].as_str().unwrap().contains("Uruchom instalację ponownie"));
        *m.stan_autostartu.borrow_mut() = json!({"wlaczony": false, "opis": "wyłączony"});
        let w = sprawdz_autostart(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["rada"].as_str().unwrap().contains("jarvo autostart on"));
        *m.stan_autostartu.borrow_mut() = json!({"wlaczony": true, "nasz": false, "opis": "wyłączony"});
        let w = sprawdz_autostart(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        *m.stan_autostartu.borrow_mut() = json!({"wlaczony": true, "nasz": true, "opis": "włączony"});
        let w = sprawdz_autostart(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
    }

    #[test]
    fn test_sprawdz_polecenie() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_polecenie(&u, &m, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("nie sprawdzone"));
        let u = zainstalowany(&t, &m);
        let pusty = t.sciezka().join("pusty");
        fs::create_dir_all(&pusty).unwrap();
        *m.env.borrow_mut() = json!({
            "JARVO_ROOT": u.root.to_string_lossy(), "PATH": pusty.to_string_lossy()
        });
        let w = sprawdz_polecenie(&u, &m, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("nie ma go w PATH"));
        let bin = u.root.join("bin");
        fs::create_dir_all(&bin).unwrap();
        let plik = bin.join(if WINDOWS { "jarvo.cmd" } else { "jarvo" });
        fs::write(&plik, b"x").unwrap();
        zrob_wykonywalny(&plik);
        *m.env.borrow_mut() = json!({
            "JARVO_ROOT": u.root.to_string_lossy(), "PATH": bin.to_string_lossy()
        });
        let w = sprawdz_polecenie(&u, &m, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        // shutil.which zachowuje wielkość liter z PATHEXT, a nie z wpisu katalogu.
        let znaleziony = w["opis"].as_str().unwrap();
        assert_eq!(
            system::normcase(OsStr::new(znaleziony)),
            system::normcase(plik.as_os_str())
        );
        let inny = t.sciezka().join("inny");
        fs::create_dir_all(&inny).unwrap();
        let obcy = inny.join(if WINDOWS { "jarvo.cmd" } else { "jarvo" });
        fs::write(&obcy, b"x").unwrap();
        zrob_wykonywalny(&obcy);
        *m.env.borrow_mut() = json!({
            "JARVO_ROOT": u.root.to_string_lossy(), "PATH": inny.to_string_lossy()
        });
        let w = sprawdz_polecenie(&u, &m, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("w PATH najpierw jest"));
    }

    #[test]
    fn test_sprawdz_git() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_git(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("brak w PATH"));
        *m.program_bezwzgledny.borrow_mut() = Some("/usr/bin/git".to_owned());
        let w = sprawdz_git(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        assert_eq!(w["opis"], json!("/usr/bin/git"));
        let gitdir = t.sciezka().join("git");
        fs::create_dir_all(&gitdir).unwrap();
        let plik = gitdir.join(if WINDOWS { "git.exe" } else { "git" });
        fs::write(&plik, b"x").unwrap();
        zrob_wykonywalny(&plik);
        let mut env = Map::new();
        if WINDOWS {
            env.insert(
                "HERMES_GIT_BASH_PATH".to_owned(),
                Value::String(gitdir.join("bash.exe").to_string_lossy().into_owned()),
            );
        }
        fs::create_dir_all(&u.stan).unwrap();
        fs::write(
            u.stan.join("narzedzia.json"),
            json!({
                "git": {
                    "wersja": "2.56.0",
                    "katalog": gitdir.to_string_lossy(),
                    "bin": [gitdir.to_string_lossy()],
                    "env": env
                }
            })
            .to_string(),
        )
        .unwrap();
        if WINDOWS {
            let w = sprawdz_git(&u, &m).unwrap();
            assert_eq!(w["stan"], json!("blad"));
            assert!(w["opis"].as_str().unwrap().contains("Git Bash"));
            fs::write(gitdir.join("bash.exe"), b"").unwrap();
        }
        let w = sprawdz_git(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        assert!(w["opis"].as_str().unwrap().contains("2.56.0"));
        fs::remove_file(&plik).unwrap();
        let w = sprawdz_git(&u, &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("brak git.exe"));
    }

    #[test]
    fn test_sprawdz_chrome() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let plik = t.sciezka().join("chrome");
        fs::write(&plik, b"").unwrap();
        *m.env.borrow_mut() = json!({"JARVO_CHROME_PROBA": plik.to_string_lossy()});
        let w = sprawdz_chrome(&m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        let opis = w["opis"].as_str().unwrap();
        assert!(opis.starts_with("? ("), "{opis}");
        assert!(opis.contains(&tekst_sciezki(&plik)), "{opis}");
        *m.env.borrow_mut() = json!({
            "JARVO_CHROME_PROBA": t.sciezka().join("nie-ma").to_string_lossy()
        });
        let w = sprawdz_chrome(&m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("brak (Komputer"));
    }

    #[test]
    fn test_sprawdz_narzedzia() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        assert!(sprawdz_narzedzia(&u, &m).unwrap().is_empty());
        let u = zainstalowany(&t, &m);
        let uvdir = t.sciezka().join("uv");
        fs::create_dir_all(&uvdir).unwrap();
        let venv_py = t.sciezka().join("venv").join("bin").join("python");
        fs::create_dir_all(venv_py.parent().unwrap()).unwrap();
        fs::write(&venv_py, b"").unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        let narz = json!({
            "uv": {"katalog": uvdir.to_string_lossy()},
            "model-paradee": {"katalog": t.sciezka().join("brak").to_string_lossy()},
            "venv-narzedzia": {"python": venv_py.to_string_lossy()}
        });
        fs::write(u.stan.join("narzedzia.json"), narz.to_string()).unwrap();
        *m.bin_floty_sprawdz.borrow_mut() = json!({});
        *m.bin_floty_na_zywo.borrow_mut() = vec!["python3".to_owned()];
        let w = sprawdz_narzedzia(&u, &m).unwrap();
        let mapa: HashMap<String, &Value> = w.iter().map(|x| (x["nazwa"].as_str().unwrap().to_owned(), x)).collect();
        assert_eq!(mapa["narzędzia"]["stan"], json!("blad"));
        assert!(mapa["narzędzia"]["opis"].as_str().unwrap().contains("model-paradee"));
        assert_eq!(mapa["programy floty"]["stan"], json!("blad"));
        assert!(mapa["programy floty"]["opis"].as_str().unwrap().contains("python3"));
        *m.bin_floty_sprawdz.borrow_mut() = json!({"python3": true});
        let w = sprawdz_narzedzia(&u, &m).unwrap();
        let mapa: HashMap<String, &Value> = w.iter().map(|x| (x["nazwa"].as_str().unwrap().to_owned(), x)).collect();
        assert_eq!(mapa["programy floty"]["stan"], json!("ok"));
    }

    #[test]
    fn test_sprawdz_brame() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        let w = sprawdz_brame(&u, &m, None, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("nie sprawdzone"));
        let u = zainstalowany(&t, &m);
        m.klucz_api_dobry.set(false);
        *m.czytaj_env.borrow_mut() = json!({});
        let w = sprawdz_brame(&u, &m, None, &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("API_SERVER_KEY"));
        *m.czytaj_env.borrow_mut() = json!({"API_SERVER_KEY": "a".repeat(64)});
        m.klucz_api_dobry.set(true);
        m.port_api.set(19161);
        let w = sprawdz_brame(&u, &m, None, &m).unwrap();
        assert_eq!(w["stan"], json!("uwaga"));
        assert!(w["opis"].as_str().unwrap().contains("19161"));
        *m.zapytaj_http.borrow_mut() = None;
        let stan = json!({"uslugi": {"brama": {"stan": "dziala"}}});
        let w = sprawdz_brame(&u, &m, Some(&stan), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("nikt nie odpowiada"));
        assert!(w["rada"].as_str().unwrap().contains("jarvo logs brama"));
        *m.zapytaj_http.borrow_mut() = Some((200, json!({"platform": "hermes-agent", "version": "0.21.5"})));
        let w = sprawdz_brame(&u, &m, Some(&stan), &m).unwrap();
        assert_eq!(w["stan"], json!("ok"));
        assert!(w["opis"].as_str().unwrap().contains("Hermes 0.21.5"));
        *m.zapytaj_http.borrow_mut() = Some((404, Value::Null));
        let w = sprawdz_brame(&u, &m, Some(&stan), &m).unwrap();
        assert_eq!(w["stan"], json!("blad"));
        assert!(w["opis"].as_str().unwrap().contains("odpowiedź HTTP 404"));
    }

    fn mock_diagnozy(t: &Katalog) -> (Mock, Uklad) {
        let m = Mock::nowy();
        let u = zainstalowany(t, &m);
        let pusty = t.sciezka().join("pusty-path");
        fs::create_dir_all(&pusty).unwrap();
        *m.env.borrow_mut() = json!({
            "JARVO_ROOT": u.root.to_string_lossy(), "PATH": pusty.to_string_lossy()
        });
        *m.katalog_aplikacji.borrow_mut() = repo();
        *m.wersja_aplikacji.borrow_mut() = "abc123".to_owned();
        m.sys_wersja.set((3, 13, 0));
        *m.sys_exe.borrow_mut() = "/usr/bin/python3".to_owned();
        *m.python_jarva.borrow_mut() = PathBuf::from("/usr/bin/python3");
        *m.sqlite_wersja.borrow_mut() = "3.53.0".to_owned();
        m.sqlite_info.set((3, 53, 0));
        m.fts5.set(true);
        *m.dodatki_sprawdzenie.borrow_mut() = json!({
            "nazwa": "profil instalacji", "stan": "ok", "opis": "pełna", "rada": ""
        });
        (m, u)
    }

    #[test]
    fn test_zbierz_diagnoze() {
        let t = Katalog::nowy();
        let (m, u) = mock_diagnozy(&t);
        let d = zbierz_diagnoze(&u, &m, &m).unwrap();
        assert_eq!(d["root"], json!(tekst_sciezki(&u.root)));
        assert_eq!(d["czas"], json!("2026-10-25T10:00:00"));
        assert_eq!(d["serwis"], json!(false));
        let wyniki = d["wyniki"].as_array().unwrap();
        assert!(wyniki.len() >= 10);
        let nazwy: Vec<&str> = wyniki.iter().map(|w| w["nazwa"].as_str().unwrap()).collect();
        assert!(nazwy.contains(&"korzeń"));
        assert!(nazwy.contains(&"profil instalacji"));
        let bledy = wyniki.iter().filter(|w| w["stan"] == json!("blad")).count() as i64;
        let uwagi = wyniki.iter().filter(|w| w["stan"] == json!("uwaga")).count() as i64;
        assert_eq!(d["bledy"], json!(bledy));
        assert_eq!(d["uwagi"], json!(uwagi));
        assert!(bledy > 0);
    }

    #[test]
    fn test_opis_diagnozy() {
        let d = json!({
            "root": "/r",
            "wyniki": [
                {"nazwa": "a", "stan": "ok", "opis": "ok", "rada": "nie pokazuj"},
                {"nazwa": "b", "stan": "uwaga", "opis": "uwaga", "rada": "rada b"},
                {"nazwa": "c", "stan": "blad", "opis": "blad", "rada": "rada c"}
            ],
            "bledy": 1,
            "uwagi": 1
        });
        let opis = opis_diagnozy(&d).unwrap();
        assert!(opis.starts_with("Jarvo doctor: /r"), "{opis}");
        assert!(opis.contains("  [ok]    a: ok"), "{opis}");
        assert!(opis.contains("  [uwaga] b: uwaga"), "{opis}");
        assert!(opis.contains("  [błąd]  c: blad"), "{opis}");
        assert!(opis.contains("          rada: rada b"), "{opis}");
        assert!(opis.contains("          rada: rada c"), "{opis}");
        assert!(!opis.contains("rada: nie pokazuj"), "{opis}");
        assert!(opis.contains("Wynik: 1 ok, 1 uwag, 1 błędów."), "{opis}");
    }

    #[test]
    fn test_polecenie_doctor() {
        let t = Katalog::nowy();
        let (m, u) = mock_diagnozy(&t);
        let a = ArgumentyTestowe::default();
        assert_eq!(polecenie_doctor(&u, &a, &m, &m).unwrap(), 1);
        assert!(m.out_tekst().contains("Jarvo doctor: "));
        let a2 = ArgumentyTestowe {
            json: true,
            ..Default::default()
        };
        m.out.borrow_mut().clear();
        assert_eq!(polecenie_doctor(&u, &a2, &m, &m).unwrap(), 1);
        let d: Value = serde_json::from_str(&m.out_tekst()).unwrap();
        assert!(d["bledy"].as_i64().unwrap() > 0);
        assert!(d["wyniki"].is_array());
    }

    #[test]
    fn test_main() {
        let t = Katalog::nowy();
        let m = Mock::nowy();
        let u = uklad_test(&t.sciezka().join("j"));
        *m.env.borrow_mut() = json!({"JARVO_ROOT": u.root.to_string_lossy()});
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::SystemExit(Some(2)));
        assert_eq!(
            main(Some(vec!["status".into()]), false, &m, &m).unwrap(),
            WynikMain::Kod(2)
        );
        let a = ArgumentyTestowe {
            polecenie: Some("status".to_owned()),
            ..Default::default()
        };
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a),
            reszta: vec!["x".into(), "y".into()],
        });
        assert_eq!(
            main(Some(vec!["status".into()]), false, &m, &m).unwrap(),
            WynikMain::Kod(2)
        );
        assert_eq!(
            m.blad_argumentow_tekst.borrow().as_deref(),
            Some("nieznane argumenty: x y")
        );
        let a_chat = ArgumentyTestowe {
            polecenie: Some("chat".to_owned()),
            ..Default::default()
        };
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a_chat.clone()),
            reszta: vec!["--".into(), "-q".into(), "hej".into()],
        });
        *m.ustawienia.borrow_mut() = vec![("JARVO_PANEL_PORT".into(), "19199".into())];
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Kod(7));
        assert_eq!(
            main(Some(vec!["chat".into()]), true, &m, &m).unwrap(),
            WynikMain::Kod(7)
        );
        assert_eq!(
            m.env_get("JARVO_PANEL_PORT").unwrap(),
            Some(Value::String("19199".to_owned()))
        );
        assert!(
            m.os_env
                .borrow()
                .contains(&("JARVO_PANEL_PORT".to_owned(), "19199".to_owned()))
        );
        assert_eq!(
            m.uruchom_reszta.borrow().as_deref(),
            Some(&["-q".to_owned(), "hej".to_owned()][..])
        );
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a_chat.clone()),
            reszta: Vec::new(),
        });
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Przerwanie);
        assert_eq!(
            main(Some(vec!["chat".into()]), false, &m, &m).unwrap(),
            WynikMain::Kod(130)
        );
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a_chat.clone()),
            reszta: Vec::new(),
        });
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Wyjatek {
            nazwa: "ValueError".to_owned(),
            tekst: "zły".to_owned(),
        });
        assert_eq!(
            main(Some(vec!["chat".into()]), false, &m, &m).unwrap(),
            WynikMain::Kod(1)
        );
        assert!(
            m.err_tekst()
                .contains("BŁĄD: ValueError: zły (pełny ślad: JARVO_DEBUG=1)")
        );
        m.env_ustaw("JARVO_DEBUG", "1").unwrap();
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a_chat.clone()),
            reszta: Vec::new(),
        });
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Wyjatek {
            nazwa: "ValueError".to_owned(),
            tekst: "zły".to_owned(),
        });
        assert_eq!(
            main(Some(vec!["chat".into()]), false, &m, &m).unwrap(),
            WynikMain::Ponow
        );
        m.env_ustaw("JARVO_DEBUG", "0").unwrap();
        let a = ArgumentyTestowe {
            wersja: true,
            ..Default::default()
        };
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a),
            reszta: Vec::new(),
        });
        *m.katalog_aplikacji.borrow_mut() = repo();
        *m.wersja_aplikacji.borrow_mut() = "abc123".to_owned();
        m.out.borrow_mut().clear();
        assert_eq!(main(Some(Vec::new()), false, &m, &m).unwrap(), WynikMain::Kod(0));
        assert!(m.out_tekst().starts_with("Jarvo abc123 ("));
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a_chat.clone()),
            reszta: Vec::new(),
        });
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Kod(0));
        *m.argv_procesu.borrow_mut() = vec!["--tryb".into(), "pytaj".into()];
        assert_eq!(main(None, false, &m, &m).unwrap(), WynikMain::Kod(0));
        assert_eq!(
            m.parsuj_argv.borrow().as_deref(),
            Some(&["chat".to_owned(), "--tryb".to_owned(), "pytaj".to_owned()][..])
        );
        let a = ArgumentyTestowe {
            polecenie: Some("status".to_owned()),
            ..Default::default()
        };
        *m.parsowanie.borrow_mut() = Some(WynikParsowania::Ok {
            argumenty: Box::new(a),
            reszta: Vec::new(),
        });
        *m.uruchom_funkcje.borrow_mut() = Some(WynikFunkcji::Kod(0));
        m.brak_konsoli.set(true);
        *m.tempdir.borrow_mut() = t.sciezka().join("tmp");
        *m.argv_procesu.borrow_mut() = vec!["status".into()];
        *m.env.borrow_mut() = json!({
            "JARVO_ROOT": t.sciezka().join("nie-ma").to_string_lossy()
        });
        assert_eq!(main(None, true, &m, &m).unwrap(), WynikMain::Kod(0));
        let (sciezka, argv) = m.log_zalozony.borrow().clone().unwrap();
        assert_eq!(sciezka, t.sciezka().join("tmp").join("jarvo-serwis-start.log"));
        assert_eq!(argv, vec!["status"]);
    }

    #[test]
    fn test_uruchom_na_pierwszym_planie() {
        let m = Mock::nowy();
        let argv = vec!["program".to_owned(), "arg".to_owned()];
        let env = json!({"A": "1"});
        if WINDOWS {
            m.popen_kod.set(7);
            assert_eq!(uruchom_na_pierwszym_planie(&argv, &env, &m).unwrap(), 7);
            assert!(m.sigint_ignorowany.get() && m.sigint_przywrocony.get());
        } else {
            assert_eq!(uruchom_na_pierwszym_planie(&argv, &env, &m).unwrap(), 0);
            assert_eq!(m.execvpe_calls.borrow().len(), 1);
            assert_eq!(m.execvpe_calls.borrow()[0].0, argv);
        }
    }
}
