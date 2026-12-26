//! Jarvo HQ: edytor filmów (logika bez serwera, testowalna).
//!
//! Projekt montażu to mały JSON zapisywany obok filmu jako `<nazwa>.edycja.json`. Klipy leżą jeden za drugim,
//! napisy i muzyka mają własny czas, a eksport to jeden przebieg ffmpeg (klipy, przejścia, warstwy PNG, miks audio,
//! koder H.264 przez VA-API albo x264). Ten moduł przenosi całą logikę z `hq/plugin/edytor.py` do Rusta; wiązanie
//! PyO3 tłumaczy wartości, ścieżki, wyjątki i monkeypatch, a `hq/plugin/edytor.py` re-eksportuje nazwy.

pub(crate) use crate::kolor_math::KOLOR_LUT_N;
use jarvo_fundament::wspolne::czas_mtime_ns;
pub use jarvo_fundament::wspolne::{GLOSY, NAZYWO_ETAPY, PRZEJSCIA, kamera_krzywa, zgodny_poczatek};
use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::OsStr;
use std::fmt::Write as _;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use indexmap::IndexMap;
use regex::Regex;
use serde_json::{Map, Number, Value};
use sha1::Sha1;
use sha2::{Digest, Sha256};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, parsuj};
use jarvo_fundament::przenosne::{self, Blokada, Zamek};
use jarvo_fundament::skrot;
use jarvo_fundament::system;
use jarvo_fundament::wzor_py::wzor_py;

pub(crate) const VIDEO_EXT: [&str; 5] = [".mp4", ".webm", ".mov", ".mkv", ".m4v"];
pub(crate) const IMAGE_EXT: [&str; 4] = [".png", ".jpg", ".jpeg", ".webp"];
pub(crate) const AUDIO_EXT: [&str; 7] = [".mp3", ".wav", ".m4a", ".aac", ".ogg", ".flac", ".opus"];

pub(crate) const MAX_CLIPS: usize = 200;
pub(crate) const MAX_TEXTS: usize = 60;
pub(crate) const MAX_TYPO: usize = 400;
pub(crate) const MAX_TYPO_WORDS: usize = 14;
pub(crate) const TYPO_MOTYWY: [&str; 14] = [
    "czysty",
    "kino",
    "ulica",
    "energia",
    "elegancki",
    "podcast",
    "vlog",
    "komiks",
    "magazyn",
    "tech",
    "nowoczesny",
    "retro",
    "neon",
    "show",
];
pub(crate) const TYPO_UKLADY: [&str; 7] = ["kolumna", "schodki", "srodek", "skos", "3d", "za", "rozrzut"];
pub(crate) const TYPO_WEJSCIA: [&str; 7] = ["ciecie", "pop", "kontur", "maska", "pisanie", "zjazd", "skok"];
pub(crate) const TYPO_WYJSCIA: [&str; 3] = ["ciecie", "zanik", "smuga"];
pub(crate) const TYPO_STYLE: [&str; 7] = ["wypelnij", "kontur", "3d", "blask", "tlo", "obrys", "show"];
pub(crate) const TYPO_KROJE: &[&str] = &[
    "bricolage",
    "bricolageL",
    "montserrat",
    "montserratI",
    "montserratL",
    "unbounded",
    "unboundedL",
    "poppins",
    "poppinsL",
    "inter",
    "interL",
    "archivo",
    "rubik",
    "spartan",
    "kanit",
    "kanitI",
    "outfit",
    "syne",
    "raleway",
    "anton",
    "bebas",
    "barlow",
    "barlowI",
    "barlowL",
    "oswald",
    "teko",
    "fjalla",
    "staatliches",
    "shoulders",
    "saira",
    "titan",
    "baloo",
    "balooL",
    "nunito",
    "paytone",
    "dynapuff",
    "coiny",
    "grandstander",
    "playfair",
    "playfairI",
    "instrument",
    "instrumentI",
    "abril",
    "dmserif",
    "dmserifI",
    "lora",
    "bodoni",
    "cormorant",
    "cormorantI",
    "fraunces",
    "alfaslab",
    "yeseva",
    "caveat",
    "pacifico",
    "dancing",
    "lobster",
    "kaushan",
    "greatvibes",
    "amatic",
    "brush",
    "patrick",
    "graffiti",
    "shrikhand",
    "bangers",
    "neon",
    "grunge",
    "righteous",
    "bungee",
    "monoton",
    "pixel",
    "glitch",
    "bubbles",
    "russo",
    "blackops",
    "sigmar",
    "rammetto",
    "space",
    "spaceL",
    "mono",
    "audiowide",
    "chakra",
    "spaceMono",
    "majorMono",
];
pub(crate) const TYPO_KAMERY: [&str; 3] = ["brak", "spokojna", "dynamiczna"];
pub(crate) const TYPO_RUCHY: [&str; 4] = ["najazd", "odjazd", "przesuniecie", "brak"];
pub(crate) const TYPO_KIERUNKI: [&str; 4] = ["lewo", "prawo", "gora", "dol"];
pub(crate) const TYPO_KRZYWE: [&str; 2] = ["plynnie", "uderzenie"];
pub(crate) const TYPO_OSTROSC: [&str; 2] = ["napis", "osoba"];
pub(crate) const KAMERA_Z: [(&str, f64); 2] = [("przod", 0.8), ("tyl", 1.3)];
pub(crate) const KAMERA_ZMAX: f64 = 0.25;
pub(crate) const KAMERA_SILA: [(&str, f64); 2] = [("spokojna", 0.35), ("dynamiczna", 0.6)];
pub(crate) const KAMERA_UDERZENIE: f64 = 0.4;
pub(crate) const KAMERA_MIN_BLOK: f64 = 0.6;
pub(crate) const KAMERA_TRZYMAJ: f64 = 2.5;
pub(crate) const KAMERA_SKALA: f64 = 1.15;
pub(crate) const TYPO_LEAD: f64 = 0.03;
pub(crate) const TYPO_EFEKTY: [&str; 2] = ["pierscien", "przejscie"];
pub(crate) const EFEKT_KIERUNKI: [&str; 2] = ["lewo", "prawo"];
pub(crate) const EFEKT_KOLEJNOSC: [&str; 2] = ["za-przod", "przod-za"];
pub(crate) const EFEKT_PREDKOSC: (f64, f64, f64) = (5.0, 40.0, 180.0);
pub(crate) const EFEKT_NACHYLENIE: (f64, f64) = (40.0, 14.0);
pub(crate) const EFEKT_SLEDZ: usize = 40;
pub(crate) const PRZEJSCIE_D: f64 = 0.5;
pub(crate) const ROZMYCIE_PRZEJSCIA: f64 = 40.0;

/// Style koloru (`KOLOR_STYLE`): nazwa, pola z liczbami.
pub(crate) const KOLOR_STYLE_DANE: [(&str, &[(&str, f64)]); 7] = [
    ("naturalny", &[("contrast", 8.0), ("saturation", 6.0), ("krzywa", 0.5)]),
    (
        "cieply",
        &[
            ("contrast", 10.0),
            ("saturation", -6.0),
            ("temperature", 30.0),
            ("krzywa", 0.6),
        ],
    ),
    (
        "chlodny",
        &[("contrast", 6.0), ("saturation", -4.0), ("temperature", -28.0)],
    ),
    (
        "kinowy",
        &[
            ("contrast", 14.0),
            ("saturation", -16.0),
            ("temperature", 10.0),
            ("krzywa", 1.0),
        ],
    ),
    ("zywy", &[("contrast", 10.0), ("saturation", 30.0)]),
    ("czb", &[("contrast", 18.0), ("saturation", -100.0), ("krzywa", 0.6)]),
    (
        "wyblakly",
        &[("contrast", -18.0), ("saturation", -24.0), ("lift", 0.07)],
    ),
];
pub(crate) const KOLOR_SUWAKI: [&str; 4] = ["brightness", "contrast", "saturation", "temperature"];
pub(crate) const KOLOR_X: [f64; 5] = [0.0, 0.25, 0.5, 0.75, 1.0];
pub(crate) const KOLOR_S: [f64; 5] = [0.0, -0.04, 0.0, 0.04, 0.0];
pub(crate) const KOLOR_WEJSCIA: [&str; 4] = ["rec709", "hlg", "pq", "log"];
pub(crate) const KOLOR_LICZBY_DANE: [(&str, f64, f64, f64); 6] = [
    ("ekspozycja", -3.0, 3.0, 0.0),
    ("odcien", -100.0, 100.0, 0.0),
    ("pivot", 0.2, 0.8, 0.5),
    ("gestosc", -100.0, 100.0, 0.0),
    ("vibrance", -100.0, 100.0, 0.0),
    ("skora", 0.0, 1.0, 0.6),
];
pub(crate) const KOLOR_TROJKI_DANE: [(&str, f64, f64, f64); 4] = [
    ("balans", 0.5, 2.0, 1.0),
    ("cienie", -0.2, 0.2, 0.0),
    ("srodek", 0.5, 2.0, 1.0),
    ("swiatla", 0.5, 2.0, 1.0),
];
pub(crate) const KOLOR_KRZYWE: [&str; 4] = ["master", "r", "g", "b"];
pub(crate) const KOLOR_KRZYWA_MAX: usize = 16;
pub(crate) const KOLOR_ODCIENIE_DANE: [(&str, f64); 8] = [
    ("czerwien", 0.0),
    ("pomarancz", 30.0),
    ("zolc", 60.0),
    ("zielen", 120.0),
    ("turkus", 180.0),
    ("niebieski", 225.0),
    ("fiolet", 270.0),
    ("magenta", 315.0),
];
pub(crate) const KOLOR_ODCIEN_SZER: f64 = 45.0;
pub(crate) const KOLOR_WYKONCZENIE_DANE: [(&str, f64, f64); 5] = [
    ("poswiata", 0.0, 1.0),
    ("deband", 0.0, 1.0),
    ("winieta", 0.0, 1.0),
    ("ostrosc", -1.0, 1.0),
    ("ziarno", 0.0, 1.0),
];
pub(crate) const KOLOR_LOOK_SILA: f64 = 0.35;
pub(crate) const SKORA_ODCIEN: (f64, f64) = (18.0, 35.0);
pub(crate) const SKORA_CHROMA: f64 = 0.12;
pub(crate) const SKORA_JASNOSC: f64 = 0.02;
pub(crate) const KOLOR_WERSJA: i64 = 3;
pub(crate) const MAX_AUDIO: usize = 64;
pub(crate) const ZANIK_MAX: f64 = 10.0;
pub(crate) const MAX_WORDS: usize = 40;
pub const MAX_DURATION: f64 = 3.0 * 3600.0;
pub(crate) const MIN_CLIP: f64 = 0.04;
pub(crate) const CICHE_CIECIE: f64 = 0.025;
pub(crate) const FPS_ALLOWED: [i64; 5] = [24, 25, 30, 50, 60];
pub(crate) const LIMIT_EKSPORTU: f64 = 0.79;
pub(crate) const LIMITER_EKSPORTU: &str = "aresample=192000,alimiter=limit=0.79:level=false,aresample=48000";
pub(crate) const SCISZANIE_DB: f64 = 14.0;
pub(crate) const SCISZANIE_ZAKRES: (f64, f64) = (6.0, 24.0);
pub(crate) const SCISZANIE_WYPRZEDZENIE: f64 = 0.3;
pub(crate) const SCISZANIE_KLUCZ: &str = "highpass=f=120,lowpass=f=5000";
pub(crate) const SCISZANIE_KOMPRESOR: &str = "sidechaincompress=threshold=0.006:ratio=20:attack=400:release=1500:knee=2";
pub(crate) const ROLE_AUDIO: [&str; 3] = ["muzyka", "mowa", "efekt"];
pub(crate) const MUZYKA_MIN: f64 = 10.0;
pub const KLUCZ_KROK: f64 = 0.05;
pub(crate) const KLUCZ_CISZA: i64 = -100;
pub(crate) const ROLA_VAD_S: f64 = 60.0;
pub(crate) const ROLA_VAD_MOWA: f64 = 0.5;

pub(crate) const RECENZJA_LISTY: [&str; 3] = ["clips", "texts", "audio"];
pub(crate) const RECENZJA_SLOWNIKI: [&str; 1] = ["typo"];
pub(crate) const RECENZJA_POMIN: [&str; 4] = ["rev", "zmienil", "notes", "version"];
pub(crate) const RECENZJA_REGULY: &str = "recenzja-reguly.md";
pub(crate) const RECENZJA_ZRODLO: &str = "edytor HQ";
pub(crate) const MAX_ZMIAN: usize = 200;
pub(crate) const RECENZJA_LISTA: [&str; 9] = ["id", "op", "powod", "kto", "kiedy", "status", "od", "do", "notatka"];

pub(crate) const MAX_KROTSZY: f64 = 1080.0;
pub(crate) const WINIETA_ROG: f64 = 0.555;
pub(crate) const WINIETA_Y0: f64 = 0.42;
pub(crate) const WINIETA_MASKA: i64 = 128;
pub(crate) const POSWIATA_SKALA: f64 = 4.0;

pub const GLOS: [&str; 3] = ["lekki", "sredni", "mocny"];
pub(crate) const GLOS_ZAPAS: f64 = 1.0;
pub(crate) const GLOS_OPOZNIENIE: f64 = 0.025;
pub(crate) const GLOS_TLO: f64 = -50.0;
pub(crate) const SZUM_OKNO: f64 = 0.05;
pub(crate) const SZUM_MAX: f64 = 600.0;

pub(crate) const KODER_ENV: &str = "JARVO_WIDEO_KODER";
pub(crate) const KODERY: [&str; 3] = ["auto", "vaapi", "cpu"];
pub(crate) const KARTA_DOMYSLNA: &str = "/dev/dri/renderD128";
pub(crate) const VAAPI_KONIEC: &str = "format=nv12,hwupload";
pub(crate) const PRZEPLYWNOSC_1080: (f64, f64) = (10.0, 12.0);

pub const TONEMAP: &str = "mobius:param=0.5:desat=0";
pub(crate) const PROBE_KOLOR: &str = "color_transfer,color_primaries,color_space,color_range";
pub(crate) const PROBE_SIDE: &str = "rotation,side_data_type,dv_profile,dv_bl_signal_compatibility_id";
pub(crate) const SDR_KONIEC: &str = "format=yuv420p";

pub(crate) const ZNACZNIK_EKSPORTU: &str = "eksport.json";
pub(crate) const DZWIEKI_DIR: &str = "dzwieki";
pub(crate) const LEKTOR_DIR: &str = "lektor";
pub const GLOSY_LOKALNE: [&str; 3] = ["pl-PL-Matcha-Meski", "pl-PL-Matcha-Damski", "en-US-Paradee"];
pub const LEKTOR_MAX: usize = 3000;

pub(crate) const SILENCE_DB: i64 = -35;
pub(crate) const SILENCE_MIN: f64 = 0.35;
pub const NAPIS_ZNAKI: i64 = 42;
pub const NAPIS_ZNAKI_PION: i64 = 22;
pub const NAPIS_LINIE: i64 = 2;
pub(crate) const NAPIS_CPS: f64 = 17.0;
pub(crate) const NAPIS_MIN: f64 = 0.83;
pub(crate) const NAPIS_MAX: f64 = 7.0;
pub(crate) const NAPIS_PRZERWA: i64 = 2;
pub(crate) const NAPIS_DOMKNIJ: i64 = 12;
pub(crate) const NAPIS_PAUZA: f64 = 0.8;
pub(crate) const NAPIS_WEJSCIE: f64 = 0.25;
pub(crate) const NAPIS_WYJSCIE: f64 = 0.5;

pub(crate) const CISZA: f64 = 0.5;
pub(crate) const PLAN_CISZA: f64 = 0.3;
pub(crate) const CISZA_SLOWA: f64 = 0.08;
pub(crate) const DOCIAGNIJ: f64 = 0.15;
pub(crate) const ZAPAS_MIN: f64 = 0.03;
pub(crate) const ZAPAS_MAX: f64 = 0.2;
pub(crate) const FRAZA: f64 = 0.25;
pub(crate) const DUBEL_SLOWA: usize = 20;
pub(crate) const DUBEL_ODSTEP: f64 = 6.0;
pub(crate) const MIN_KAWALEK: f64 = 0.1;
pub(crate) const W_SLOWIE: f64 = 0.01;
pub(crate) const KROTKI_KAWALEK: f64 = 1.0;
pub(crate) const CISZA_ZOSTAJE: f64 = 1.5;

pub(crate) const NAZYWO_SPOCZYNEK: f64 = 4.0;
pub(crate) const NAZYWO_GLEBIA: usize = 3;
pub(crate) const POWTORZENIA_WZOR: &str = r"^(.*?)(?: \(×(\d+)\))?$";
pub(crate) const ROBOCZE_WZOR: &str =
    r"^(qa|arkusz|klatk[ai]|kandydaci|porownanie|galeria|wzor)\b|[-_](qa|arkusz|telefon|pasek)\b";
pub(crate) const ROLE_EFEKT_WZOR: &str = r"efekt|sfx|whoosh";
pub(crate) const ROLE_MOWA_WZOR: &str = r"(^|[^a-ząćęłńóśźż])(lektor|nagranie|glos|głos|voice|mowa)|-dzwiek$";
pub(crate) const ROLE_MUZYKA_WZOR: &str = r"muzyk|music|podklad|podkład|soundtrack";
pub(crate) const HEX_WZOR: &str = r"^#[0-9A-Fa-f]{6}$";
pub(crate) const FILLER_WZOR: &str = r"^(y+|e+|ee+m*|m+|h?m+|ym+|em+|uh+m*|um+|eh+m*|ah+|yhm+|mhm+)$";
pub(crate) const PRZECINEK_WZOR: &str = r#"[,;:–—]["'”»)\]]*\n?$"#;
pub(crate) const KONIEC_ZDANIA_WZOR: &str = r"[.!?…]\n?$";
pub(crate) const SRT_TIME_WZOR: &str = r"(\d+):(\d{2}):(\d{2})[,.](\d{1,3})";
pub(crate) const NAZYWO_ID_WZOR: &str = r"^t_[0-9a-f]{4,32}$";
pub(crate) const NAZYWO_POMIN_WZOR: &str = r"^(qa|dzwieki|lektor|node_modules)$|\.maska$|-sciezki$";
pub(crate) const NAZYWO_WZORY_DANE: [(&str, &str); 7] = [
    ("kontrola", r"^qa\b|kontrol|sprawdz"),
    ("napisy", r"napis|(?<!\.auto)\.srt$"),
    ("glosnosc", r"glos|dzwiek|lufs|loud"),
    ("kadr", r"pion|kadr|przytnij|rozmyte|poziom|kwadrat|9x16|16x9|4x5|1x1"),
    ("kolor", r"kolor|grade|look"),
    ("ciecie", r"ciec|^edl\b|\.mowa\.json$|\.slowa\.json$|\.auto\.srt$"),
    ("stabilizacja", r"stabil|drzen|ruch"),
];

pub(crate) const NIE_NA_KONCU_DANE: &[&str] = &[
    "a", "i", "o", "u", "w", "z", "we", "ze", "do", "na", "od", "po", "za", "ku", "przy", "przez", "pod", "nad", "bez",
    "dla", "przed", "między", "oraz", "lub", "albo", "ani", "czy", "ale", "lecz", "że", "żeby", "aby", "bo", "by",
    "gdy", "kiedy", "jeśli", "jeżeli", "niż", "jak", "nie", "który", "która", "które", "którzy", "którego", "której",
    "którym", "an", "the", "of", "to", "in", "on", "at", "for", "with", "from", "by", "into", "onto", "about", "as",
    "and", "or", "nor", "but", "if", "than", "that", "who", "which", "whose", "when", "where", "while", "because",
    "until", "since", "my", "your", "his", "her", "its", "our", "their", "bez", "dla", "przed", "między", "oraz",
    "lub", "albo", "ani", "czy", "ale", "lecz", "że", "żeby", "aby", "bo", "by", "gdy", "kiedy", "jeśli", "jeżeli",
    "niż", "jak", "nie", "który", "która", "które", "którzy", "którego", "której", "którym",
];
pub(crate) const NOWA_FRAZA_DANE: &[&str] = &[
    "a", "i", "ale", "bo", "że", "żeby", "aby", "gdy", "kiedy", "jeśli", "który", "która", "które", "którzy", "oraz",
    "lub", "albo", "czyli", "and", "but", "or", "because", "so", "when", "while", "if", "which", "who", "that",
    "where", "although", "a", "i", "ale",
];
pub(crate) const LICZEBNIKI_DANE: &[&str] = &[
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "jeden",
    "jedna",
    "dwa",
    "dwie",
    "trzy",
    "cztery",
    "pięć",
    "sześć",
    "siedem",
    "osiem",
    "dziewięć",
    "dziesięć",
    "jedenaście",
    "dwanaście",
    "dwadzieścia",
    "trzydzieści",
    "sto",
    "tysiąc",
    "zero",
    "one",
    "two",
    "three",
    "four",
    "five",
    "six",
    "seven",
    "eight",
    "nine",
    "ten",
    "eleven",
    "twelve",
    "thirteen",
    "fourteen",
    "fifteen",
    "sixteen",
    "seventeen",
    "eighteen",
    "nineteen",
    "twenty",
    "thirty",
    "forty",
    "fifty",
    "sixty",
    "seventy",
    "eighty",
    "ninety",
    "hundred",
    "thousand",
    "jeden",
    "jedna",
    "dwa",
];

pub(crate) const HDR_TRC_DANE: [(&str, &str); 2] = [("smpte2084", "HDR10 (PQ)"), ("arib-std-b67", "HLG")];
pub(crate) const ZSCALE_TRC_DANE: [&str; 8] = [
    "bt709",
    "bt2020-10",
    "bt2020-12",
    "smpte170m",
    "bt470bg",
    "bt470m",
    "smpte240m",
    "iec61966-2-1",
];
pub(crate) const ZSCALE_MAT_DANE: [&str; 8] = [
    "bt709",
    "bt2020nc",
    "bt2020c",
    "smpte170m",
    "bt470bg",
    "smpte240m",
    "fcc",
    "ycgco",
];

pub(crate) const _JOB_KILL_ON_JOB_CLOSE: u32 = 0x2000;
pub(crate) const _JOB_EXTENDED_LIMIT_INFORMATION: i32 = 9;

/// Wartość dynamiczna jak w JSON-owych projektach edytora: zachowuje typy Pythona (int, float, bool, napis, ścieżka,
/// lista, krotka, słownik z kolejnością kluczy), żeby rdzeń nie potrzebował Pythona.
#[derive(Clone, Debug)]
pub enum Dane {
    Null,
    Bool(bool),
    Int(i64),
    Float(f64),
    Str(String),
    Path(PathBuf),
    List(Vec<Dane>),
    Tuple(Vec<Dane>),
    Dict(IndexMap<String, Dane>),
}

impl Dane {
    pub fn pusty() -> Self {
        Dane::Dict(IndexMap::new())
    }

    pub(crate) fn slownik(pary: impl IntoIterator<Item = (&'static str, Dane)>) -> Self {
        let mut m = IndexMap::new();
        for (k, v) in pary {
            m.insert(k.to_owned(), v);
        }
        Dane::Dict(m)
    }

    pub(crate) fn lista(v: Vec<Dane>) -> Self {
        Dane::List(v)
    }

    pub(crate) fn krotka(v: Vec<Dane>) -> Self {
        Dane::Tuple(v)
    }

    pub(crate) fn napis(s: impl Into<String>) -> Self {
        Dane::Str(s.into())
    }

    pub(crate) fn liczba_f(x: f64) -> Self {
        Dane::Float(x)
    }

    pub(crate) fn liczba_i(x: i64) -> Self {
        Dane::Int(x)
    }

    pub fn get(&self, klucz: &str) -> Option<&Dane> {
        match self {
            Dane::Dict(m) => m.get(klucz),
            _ => None,
        }
    }

    pub(crate) fn get_mut(&mut self, klucz: &str) -> Option<&mut Dane> {
        match self {
            Dane::Dict(m) => m.get_mut(klucz),
            _ => None,
        }
    }

    pub fn set(&mut self, klucz: &str, wartosc: Dane) {
        if let Dane::Dict(m) = self {
            m.insert(klucz.to_owned(), wartosc);
        }
    }

    pub(crate) fn usun(&mut self, klucz: &str) -> Option<Dane> {
        match self {
            Dane::Dict(m) => m.shift_remove(klucz),
            _ => None,
        }
    }

    pub(crate) fn ma_klucz(&self, klucz: &str) -> bool {
        matches!(self, Dane::Dict(m) if m.contains_key(klucz))
    }

    pub fn as_dict(&self) -> Option<&IndexMap<String, Dane>> {
        self.jako_dict()
    }

    pub fn as_str(&self) -> Option<&str> {
        self.jako_str()
    }

    pub(crate) fn as_lista(&self) -> Option<&Vec<Dane>> {
        self.jako_lista()
    }

    pub(crate) fn jako_dict(&self) -> Option<&IndexMap<String, Dane>> {
        match self {
            Dane::Dict(m) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn jako_dict_mut(&mut self) -> Option<&mut IndexMap<String, Dane>> {
        match self {
            Dane::Dict(m) => Some(m),
            _ => None,
        }
    }

    pub(crate) fn jako_lista(&self) -> Option<&Vec<Dane>> {
        match self {
            Dane::List(v) | Dane::Tuple(v) => Some(v),
            _ => None,
        }
    }

    pub(crate) fn jako_lista_tylko(&self) -> Option<&Vec<Dane>> {
        match self {
            Dane::List(v) => Some(v),
            _ => None,
        }
    }

    pub(crate) fn jako_str(&self) -> Option<&str> {
        match self {
            Dane::Str(s) => Some(s),
            _ => None,
        }
    }

    pub(crate) fn jako_sciezka(&self) -> Option<&Path> {
        match self {
            Dane::Path(p) => Some(p),
            _ => None,
        }
    }

    pub fn prawda(&self) -> bool {
        match self {
            Dane::Null => false,
            Dane::Bool(b) => *b,
            Dane::Int(i) => *i != 0,
            Dane::Float(f) => *f != 0.0,
            Dane::Str(s) => !s.is_empty(),
            Dane::Path(_) => true,
            Dane::List(v) | Dane::Tuple(v) => !v.is_empty(),
            Dane::Dict(m) => !m.is_empty(),
        }
    }

    pub(crate) fn dlugosc(&self) -> usize {
        match self {
            Dane::Str(s) => s.chars().count(),
            Dane::List(v) | Dane::Tuple(v) => v.len(),
            Dane::Dict(m) => m.len(),
            _ => 0,
        }
    }

    pub fn tekst(&self) -> String {
        match self {
            Dane::Null => "None".to_owned(),
            Dane::Bool(b) => {
                if *b {
                    "True".to_owned()
                } else {
                    "False".to_owned()
                }
            }
            Dane::Int(i) => i.to_string(),
            Dane::Float(f) => py_float_str(*f),
            Dane::Str(s) => s.clone(),
            Dane::Path(p) => tekst_sciezki(p),
            Dane::List(v) | Dane::Tuple(v) => {
                let otwarcie = if matches!(self, Dane::Tuple(_)) { "(" } else { "[" };
                let zamkniecie = if matches!(self, Dane::Tuple(_)) { ")" } else { "]" };
                let mut wynik = String::from(otwarcie);
                for (i, x) in v.iter().enumerate() {
                    if i > 0 {
                        wynik.push_str(", ");
                    }
                    wynik.push_str(&x.repr());
                }
                if matches!(self, Dane::Tuple(_)) && v.len() == 1 {
                    wynik.push(',');
                }
                wynik.push_str(zamkniecie);
                wynik
            }
            Dane::Dict(m) => {
                let mut wynik = String::from("{");
                for (i, (k, v)) in m.iter().enumerate() {
                    if i > 0 {
                        wynik.push_str(", ");
                    }
                    wynik.push_str(&system::repr_napisu(k));
                    wynik.push_str(": ");
                    wynik.push_str(&v.repr());
                }
                wynik.push('}');
                wynik
            }
        }
    }

    pub(crate) fn repr(&self) -> String {
        match self {
            Dane::Str(s) => system::repr_napisu(s),
            _ => self.tekst(),
        }
    }

    pub(crate) fn rownosc(&self, inny: &Dane) -> bool {
        match (self, inny) {
            (Dane::Null, Dane::Null) => true,
            (Dane::Bool(a), Dane::Bool(b)) => a == b,
            (Dane::Bool(a), Dane::Int(b)) | (Dane::Int(b), Dane::Bool(a)) => i64::from(*a) == *b,
            (Dane::Bool(a), Dane::Float(b)) | (Dane::Float(b), Dane::Bool(a)) => f64::from(i32::from(*a)) == *b,
            (Dane::Int(a), Dane::Int(b)) => a == b,
            (Dane::Int(a), Dane::Float(b)) | (Dane::Float(b), Dane::Int(a)) => (*a as f64) == *b,
            (Dane::Float(a), Dane::Float(b)) => a == b,
            (Dane::Str(a), Dane::Str(b)) => a == b,
            (Dane::Path(a), Dane::Path(b)) => a == b,
            (Dane::List(a), Dane::List(b)) | (Dane::Tuple(a), Dane::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b).all(|(x, y)| x.rownosc(y))
            }
            (Dane::Dict(a), Dane::Dict(b)) => {
                a.len() == b.len() && a.iter().all(|(k, v)| b.get(k).is_some_and(|w| v.rownosc(w)))
            }
            _ => false,
        }
    }

    pub(crate) fn rowny_str(&self, s: &str) -> bool {
        matches!(self, Dane::Str(x) if x == s)
    }

    pub(crate) fn w_zbiorze<'a>(&self, zbior: impl IntoIterator<Item = &'a str>) -> bool {
        match self {
            Dane::Str(s) => zbior.into_iter().any(|x| x == s),
            _ => false,
        }
    }
}

/// Kontekst edytora: katalog, od którego szuka się biblioteki looków.
#[derive(Clone, Debug)]
pub struct Kontekst {
    pub katalog: PathBuf,
    /// Katalogi looków spoza wtyczki, szukane po `JARVO_LOOKI`.
    pub looki: Vec<PathBuf>,
    /// Eksport z panelu: nazwa tablicy kolorów liczona z krzywych i siły looku jako liczb zmiennoprzecinkowych, a
    /// nieudany jej zapis to komunikat dla właściciela.
    pub eksport_panelu: bool,
}

impl Kontekst {
    pub fn nowy(katalog: impl Into<PathBuf>) -> Self {
        Kontekst {
            katalog: katalog.into(),
            looki: Vec::new(),
            eksport_panelu: false,
        }
    }
}

/// Pythonowy `str(float)`.
pub(crate) fn py_float_str(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x > 0.0 { "inf".to_owned() } else { "-inf".to_owned() };
    }
    let s = format!("{x}");
    if s.contains('.') || s.contains('e') || s.contains('E') {
        s
    } else {
        format!("{s}.0")
    }
}

/// Pythonowe `round(x, n)` dla liczby zmiennoprzecinkowej (formatowanie zaokrągla połówki do parzystej).
pub(crate) fn zaokraglij(x: f64, n: usize) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.n$}").parse::<f64>().unwrap_or(x)
}

/// Pythonowe `round(x)` jako liczba całkowita.
pub(crate) fn zaokraglij_do_int(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    format!("{x:.0}").parse::<i64>().unwrap_or(0)
}

/// Pythonowe `format(x, "g")` dla wartości używanych w tym module.
pub(crate) fn py_g(x: f64) -> String {
    if x == 0.0 {
        return "0".to_owned();
    }
    if !x.is_finite() {
        return py_float_str(x);
    }
    let precyzja = 6i32;
    let exp = x.abs().log10().floor() as i32;
    if exp < -4 || exp >= precyzja {
        let s = format!("{x:.5e}");
        let (mantysa, wyk) = s.split_once('e').unwrap_or((&s, "0"));
        let wyk: i32 = wyk.parse().unwrap_or(0);
        let mantysa = mantysa.trim_end_matches('0').trim_end_matches('.');
        if wyk >= 0 {
            format!("{mantysa}e+{wyk:02}")
        } else {
            format!("{mantysa}e-{:02}", -wyk)
        }
    } else {
        let miejsca = (precyzja - 1 - exp).max(0) as usize;
        let s = format!("{x:.miejsca$}");
        let s = s.trim_end_matches('0').trim_end_matches('.');
        if s.is_empty() || s == "-" {
            "0".to_owned()
        } else {
            s.to_owned()
        }
    }
}

/// Pythonowe `float(v)` dla wartości dynamicznej.
pub(crate) fn float_z_dane(v: &Dane) -> Result<f64, Blad> {
    match v {
        Dane::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Dane::Int(i) => Ok(*i as f64),
        Dane::Float(f) => Ok(*f),
        Dane::Str(s) => parsuj_float(s),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "float() argument must be a string or a real number, not '{}'",
                nazwa_typu(v)
            ),
        )),
    }
}

fn nazwa_typu(v: &Dane) -> &'static str {
    match v {
        Dane::Null => "NoneType",
        Dane::Bool(_) => "bool",
        Dane::Int(_) => "int",
        Dane::Float(_) => "float",
        Dane::Str(_) => "str",
        Dane::Path(_) => "PosixPath",
        Dane::List(_) => "list",
        Dane::Tuple(_) => "tuple",
        Dane::Dict(_) => "dict",
    }
}

fn parsuj_float(s: &str) -> Result<f64, Blad> {
    let t = system::py_strip(s);
    parsuj::<f64>(t).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("could not convert string to float: {}", system::repr_napisu(s)),
        )
    })
}

/// Pythonowe `int(v)`.
pub(crate) fn int_z_dane(v: &Dane) -> Result<i64, Blad> {
    match v {
        Dane::Bool(b) => Ok(i64::from(*b)),
        Dane::Int(i) => Ok(*i),
        Dane::Float(f) => Ok(*f as i64),
        Dane::Str(s) => {
            let t = system::py_strip(s);
            t.parse::<i64>().map_err(|_| {
                Blad::komunikat(
                    Rodzaj::ZlaWartosc,
                    format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
                )
            })
        }
        _ => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string or a real number, not '{}'",
                nazwa_typu(v)
            ),
        )),
    }
}

/// `float(v)` z zapasem, jak w kodzie łapiącym `(TypeError, ValueError)`.
pub fn float_or(v: Option<&Dane>, domyslna: f64) -> f64 {
    v.and_then(|x| float_z_dane(x).ok()).unwrap_or(domyslna)
}

pub fn int_or(v: Option<&Dane>, domyslna: i64) -> i64 {
    v.and_then(|x| int_z_dane(x).ok()).unwrap_or(domyslna)
}

pub(crate) fn tekst_sciezki(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

/// `Path(p).name` z pathlib.
pub(crate) fn nazwa_sciezki(p: &Path) -> String {
    match p.file_name() {
        Some(n) => n.to_string_lossy().into_owned(),
        None => String::new(),
    }
}

/// `Path(p).parent` z pathlib (`"."` dla samej nazwy).
pub(crate) fn rodzic_sciezki(p: &Path) -> PathBuf {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => r.to_path_buf(),
        Some(_) => PathBuf::from("."),
        None => PathBuf::from("."),
    }
}

/// `Path(p).parent` bez zamiany pustego rodzica na `"."` (do `with_name`).
fn rodzic_join(p: &Path) -> Option<&Path> {
    p.parent().filter(|r| !r.as_os_str().is_empty())
}

/// `Path(p).suffix` z pathlib.
pub(crate) fn sufiks_sciezki(p: &Path) -> String {
    let nazwa = nazwa_sciezki(p);
    let Some(kropka) = nazwa.rfind('.') else {
        return String::new();
    };
    if kropka == 0 && nazwa[1..].find('.').is_none() {
        return String::new();
    }
    if kropka + 1 == nazwa.len() {
        return String::new();
    }
    nazwa[kropka..].to_owned()
}

/// `Path(p).stem` z pathlib.
pub(crate) fn rdzen_sciezki(p: &Path) -> String {
    let nazwa = nazwa_sciezki(p);
    let sufiks = sufiks_sciezki(p);
    if sufiks.is_empty() {
        nazwa
    } else {
        nazwa[..nazwa.len() - sufiks.len()].to_owned()
    }
}

/// `p.with_name(nazwa)` z pathlib.
pub(crate) fn z_nazwa(p: &Path, nazwa: &str) -> PathBuf {
    match rodzic_join(p) {
        Some(r) => r.join(nazwa),
        None => PathBuf::from(nazwa),
    }
}

/// `Path(p).as_posix()`.
pub(crate) fn as_posix(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) { s.replace('\\', "/") } else { s }
}

/// Pythonowe `Path(p).resolve()` (strict=False).
pub(crate) fn resolve_sciezki(p: &Path) -> PathBuf {
    system::realpath(p.as_os_str()).unwrap_or_else(|_| p.to_path_buf())
}

/// Nazwa katalogu rodzica (`Path(p).parent.name`).
pub(crate) fn nazwa_rodzica(p: &Path) -> String {
    match p.parent() {
        Some(r) if !r.as_os_str().is_empty() => nazwa_sciezki(r),
        _ => String::new(),
    }
}

/// Ścieżka z wartości dynamicznej (napis albo Path).
pub(crate) fn sciezka_z_dane(v: &Dane) -> Option<PathBuf> {
    match v {
        Dane::Path(p) => Some(p.clone()),
        Dane::Str(s) => Some(PathBuf::from(s)),
        _ => None,
    }
}

/// Pythonowe `str(x)` dla wartości opcjonalnej (`None` -> `"None"`).
pub(crate) fn tekst_opcji(v: Option<&Dane>) -> String {
    v.map(Dane::tekst).unwrap_or_else(|| "None".to_owned())
}

/// `x or {}` dla słowników.
pub(crate) fn slownik_albo_pusty(v: Option<&Dane>) -> IndexMap<String, Dane> {
    match v {
        Some(Dane::Dict(m)) if !m.is_empty() => m.clone(),
        _ => IndexMap::new(),
    }
}

/// `x or []` dla list.
pub fn lista_albo_pusta(v: Option<&Dane>) -> Vec<Dane> {
    match v {
        Some(Dane::List(l)) | Some(Dane::Tuple(l)) => l.clone(),
        _ => Vec::new(),
    }
}

/// `_num(v, lo, hi, default)`.
pub(crate) fn num(v: Option<&Dane>, lo: f64, hi: f64, domyslna: f64) -> f64 {
    let Ok(x) = v.map(float_z_dane).unwrap_or(Ok(domyslna)) else {
        return domyslna;
    };
    if !x.is_finite() {
        return domyslna;
    }
    hi.min(lo.max(x))
}

/// Pythonowe `min(hi, max(lo, x))` z zachowaniem typu liczby (int/float) jak w Pythonie: przy równości
/// z granicą `max`/`min` zwraca pierwszy argument, więc granica całkowita daje int w JSON.
pub(crate) fn liczba_dane(v: Option<&Dane>, lo: &Dane, hi: &Dane, dom: &Dane) -> Dane {
    let Ok(x) = v.map(float_z_dane).unwrap_or(Ok(float_or(Some(dom), 0.0))) else {
        return dom.clone();
    };
    if !x.is_finite() {
        return dom.clone();
    }
    let lo_f = float_or(Some(lo), 0.0);
    let a = if x > lo_f { Dane::Float(x) } else { lo.clone() };
    let a_f = float_or(Some(&a), 0.0);
    let hi_f = float_or(Some(hi), 0.0);
    if hi_f <= a_f { hi.clone() } else { a }
}

/// Pythonowe `round(x, n)`: int zostaje intem, float floatem.
pub(crate) fn zaokraglij_dane(d: &Dane, n: usize) -> Dane {
    match d {
        Dane::Int(i) => Dane::Int(*i),
        Dane::Float(f) => Dane::Float(zaokraglij(*f, n)),
        inne => inne.clone(),
    }
}

/// Pythonowe odejmowanie liczb z zachowaniem int/float.
pub(crate) fn odejmij_dane(a: &Dane, b: &Dane) -> Dane {
    match (a, b) {
        (Dane::Int(x), Dane::Int(y)) => Dane::Int(x - y),
        _ => Dane::Float(float_or(Some(a), 0.0) - float_or(Some(b), 0.0)),
    }
}

/// `_bez_bool(v)`: prawda/fałsz to nie liczba.
pub(crate) fn bez_bool(v: Option<&Dane>) -> Option<&Dane> {
    match v {
        Some(Dane::Bool(_)) => None,
        _ => v,
    }
}

/// `_liczba(v)`: liczba skończona, bez bool.
pub(crate) fn liczba(v: Option<&Dane>) -> bool {
    match v {
        Some(Dane::Int(_)) => true,
        Some(Dane::Float(f)) => f.is_finite(),
        _ => false,
    }
}

/// `_f(x)`: do czterech miejsc po przecinku, bez zbędnych zer.
pub(crate) fn f_liczba(x: f64) -> String {
    let s = format!("{x:.4}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    if s.is_empty() || s == "-0" {
        if s == "-0" { "-0".to_owned() } else { "0".to_owned() }
    } else {
        s.to_owned()
    }
}

/// `json.loads` na tekście jako wartość dynamiczna.
pub(crate) fn json_wczytaj(tekst: &str) -> Result<Dane, Blad> {
    let v: Value = serde_json::from_str(tekst)
        .map_err(|e| Blad::komunikat(Rodzaj::ZlaWartosc, format!("JSONDecodeError: {e}")))?;
    Ok(dane_z_json(&v))
}

pub fn dane_z_json(v: &Value) -> Dane {
    match v {
        Value::Null => Dane::Null,
        Value::Bool(b) => Dane::Bool(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Dane::Int(i)
            } else if let Some(u) = n.as_u64() {
                Dane::Int(u as i64)
            } else {
                Dane::Float(n.as_f64().unwrap_or(0.0))
            }
        }
        Value::String(s) => Dane::Str(s.clone()),
        Value::Array(a) => Dane::List(a.iter().map(dane_z_json).collect()),
        Value::Object(o) => {
            let mut m = IndexMap::new();
            for (k, x) in o {
                m.insert(k.clone(), dane_z_json(x));
            }
            Dane::Dict(m)
        }
    }
}

pub fn json_z_dane(v: &Dane) -> Value {
    match v {
        Dane::Null => Value::Null,
        Dane::Bool(b) => Value::Bool(*b),
        Dane::Int(i) => Value::Number(Number::from(*i)),
        Dane::Float(f) => Number::from_f64(*f).map_or(Value::Null, Value::Number),
        Dane::Str(s) => Value::String(s.clone()),
        Dane::Path(p) => Value::String(tekst_sciezki(p)),
        Dane::List(l) | Dane::Tuple(l) => Value::Array(l.iter().map(json_z_dane).collect()),
        Dane::Dict(m) => {
            let mut o = Map::new();
            for (k, x) in m {
                o.insert(k.clone(), json_z_dane(x));
            }
            Value::Object(o)
        }
    }
}

fn escape_json(s: &str, wynik: &mut String) {
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\n' => wynik.push_str("\\n"),
            '\r' => wynik.push_str("\\r"),
            '\t' => wynik.push_str("\\t"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{0c}' => wynik.push_str("\\f"),
            z if (z as u32) < 0x20 => {
                let _ = write!(wynik, "\\u{:04x}", z as u32);
            }
            z => wynik.push(z),
        }
    }
    wynik.push('"');
}

fn json_pisz(v: &Dane, wynik: &mut String, poziom: usize, indent: Option<usize>, sort_keys: bool) {
    match v {
        Dane::Null => wynik.push_str("null"),
        Dane::Bool(b) => wynik.push_str(if *b { "true" } else { "false" }),
        Dane::Int(i) => {
            let _ = write!(wynik, "{i}");
        }
        Dane::Float(f) => {
            if f.is_nan() {
                wynik.push_str("NaN");
            } else if f.is_infinite() {
                wynik.push_str(if *f > 0.0 { "Infinity" } else { "-Infinity" });
            } else {
                wynik.push_str(&py_float_str(*f));
            }
        }
        Dane::Str(s) => escape_json(s, wynik),
        Dane::Path(p) => escape_json(&tekst_sciezki(p), wynik),
        Dane::List(l) | Dane::Tuple(l) => {
            if l.is_empty() {
                wynik.push_str("[]");
                return;
            }
            wynik.push('[');
            for (i, x) in l.iter().enumerate() {
                if i > 0 {
                    wynik.push(',');
                    if indent.is_none() {
                        wynik.push(' ');
                    }
                }
                if let Some(n) = indent {
                    wynik.push('\n');
                    for _ in 0..(poziom + 1) * n {
                        wynik.push(' ');
                    }
                }
                json_pisz(x, wynik, poziom + 1, indent, sort_keys);
            }
            if let Some(n) = indent {
                wynik.push('\n');
                for _ in 0..poziom * n {
                    wynik.push(' ');
                }
            }
            wynik.push(']');
        }
        Dane::Dict(m) => {
            if m.is_empty() {
                wynik.push_str("{}");
                return;
            }
            let mut klucze: Vec<&String> = m.keys().collect();
            if sort_keys {
                klucze.sort();
            }
            wynik.push('{');
            for (i, k) in klucze.iter().enumerate() {
                if i > 0 {
                    wynik.push(',');
                    if indent.is_none() {
                        wynik.push(' ');
                    }
                }
                if let Some(n) = indent {
                    wynik.push('\n');
                    for _ in 0..(poziom + 1) * n {
                        wynik.push(' ');
                    }
                }
                escape_json(k, wynik);
                wynik.push(':');
                wynik.push(' ');
                json_pisz(&m[*k], wynik, poziom + 1, indent, sort_keys);
            }
            if let Some(n) = indent {
                wynik.push('\n');
                for _ in 0..poziom * n {
                    wynik.push(' ');
                }
            }
            wynik.push('}');
        }
    }
}

/// `json.dumps(v, ensure_ascii=False, indent=indent, sort_keys=sort_keys)`.
pub(crate) fn json_dumps(v: &Dane, indent: Option<usize>, sort_keys: bool) -> String {
    let mut wynik = String::new();
    json_pisz(v, &mut wynik, 0, indent, sort_keys);
    wynik
}

/// Bieżący czas w sekundach (jak `time.time()`).
pub(crate) fn czas_teraz() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// `time.localtime(ts)` -> (rok, miesiąc, dzień, godzina, minuta, sekunda).
pub(crate) fn czas_lokalny(ts: f64) -> (i32, u32, u32, u32, u32, u32) {
    #[cfg(unix)]
    {
        let t = ts as libc::time_t;
        // SAFETY: `tm` jest w pełni inicjalizowane przez `localtime_r`.
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        // SAFETY: wskaźniki pochodzą z lokalnych zmiennych o czasie życia obejmującym wywołanie.
        let ptr = unsafe { libc::localtime_r(&t, &mut tm) };
        if !ptr.is_null() {
            return (
                tm.tm_year + 1900,
                (tm.tm_mon + 1) as u32,
                tm.tm_mday as u32,
                tm.tm_hour as u32,
                tm.tm_min as u32,
                tm.tm_sec as u32,
            );
        }
    }
    czas_utc(ts)
}

/// Czas UTC jako zapas (Windows i błąd localtime).
fn czas_utc(ts: f64) -> (i32, u32, u32, u32, u32, u32) {
    let sek = ts.floor() as i64;
    let dni = sek.div_euclid(86400);
    let reszta = sek.rem_euclid(86400);
    let godzina = (reszta / 3600) as u32;
    let minuta = ((reszta % 3600) / 60) as u32;
    let sekunda = (reszta % 60) as u32;
    // algorytm Howarda Hinnanta (cywilny kalendarz gregoriański)
    let z = dni + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let y = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = (doy - (153 * mp + 2) / 5 + 1) as u32;
    let m = (if mp < 10 { mp + 3 } else { mp - 9 }) as u32;
    let rok = (y + i64::from(m <= 2)) as i32;
    (rok, m, d, godzina, minuta, sekunda)
}

pub(crate) fn data_iso(ts: f64) -> String {
    let (r, m, d, _, _, _) = czas_lokalny(ts);
    format!("{r:04}-{m:02}-{d:02}")
}

pub(crate) fn data_czas_nazwa(ts: f64) -> String {
    let (r, m, d, g, mi, s) = czas_lokalny(ts);
    format!("{r:04}{m:02}{d:02}-{g:02}{mi:02}{s:02}")
}

/// `hashlib.sha256(...).hexdigest()`.
pub(crate) fn sha256_hex(dane: &[u8]) -> String {
    let mut h = Sha256::new();
    h.update(dane);
    let wynik = h.finalize();
    let mut hex = String::with_capacity(64);
    for b in wynik {
        let _ = write!(hex, "{b:02x}");
    }
    hex
}

/// SHA-1 (dla `proxy_key`, jak `hashlib.sha1`).
pub fn sha1_hex(dane: &[u8]) -> String {
    skrot::hex(&Sha1::digest(dane))
}

/// Losowy ciąg hex (uuid4().hex): 16 losowych bajtów z generatora systemu, z bitami wersji 4 jak `uuid.uuid4()`.
pub(crate) fn losowy_hex(ile: usize) -> String {
    // 32 bajty: próba podaje wspólną próbkę dla getrandom(32), a losowanie HashMap w std (16 bajtów) jej nie zużywa.
    let mut buf = [0u8; 32];
    if getrandom::getrandom(&mut buf).is_err() {
        static LICZNIK: AtomicU64 = AtomicU64::new(0);
        let n = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let czas = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let pid = std::process::id() as u64;
        let adres = &n as *const u64 as u64;
        let mut ziarno = Vec::new();
        ziarno.extend_from_slice(&czas.to_le_bytes());
        ziarno.extend_from_slice(&pid.to_le_bytes());
        ziarno.extend_from_slice(&n.to_le_bytes());
        ziarno.extend_from_slice(&adres.to_le_bytes());
        let a = sha256_hex(&ziarno);
        let b = sha256_hex(format!("{a}{n}").as_bytes());
        buf.copy_from_slice(&format!("{a}{b}").as_bytes()[..32]);
    }
    buf[6] = (buf[6] & 0x0f) | 0x40;
    buf[8] = (buf[8] & 0x3f) | 0x80;
    let mut wynik = String::with_capacity(32);
    for b in &buf[..16] {
        let _ = write!(wynik, "{b:02x}");
    }
    wynik.truncate(ile.min(wynik.len()));
    wynik
}

/// `base64.b64encode(...).decode()`.
pub(crate) fn base64(dane: &[u8]) -> String {
    const ALFABET: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for blok in dane.chunks(3) {
        let b0 = blok[0] as u32;
        let b1 = *blok.get(1).unwrap_or(&0) as u32;
        let b2 = *blok.get(2).unwrap_or(&0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        wynik.push(ALFABET[((n >> 18) & 63) as usize] as char);
        wynik.push(ALFABET[((n >> 12) & 63) as usize] as char);
        if blok.len() > 1 {
            wynik.push(ALFABET[((n >> 6) & 63) as usize] as char);
        } else {
            wynik.push('=');
        }
        if blok.len() > 2 {
            wynik.push(ALFABET[(n & 63) as usize] as char);
        } else {
            wynik.push('=');
        }
    }
    wynik
}

/// CRC-32 (PNG, jak `zlib.crc32`).
pub(crate) fn crc32(dane: &[u8]) -> u32 {
    let mut crc = 0xFFFF_FFFFu32;
    for &b in dane {
        crc ^= b as u32;
        for _ in 0..8 {
            let m = crc & 1;
            crc >>= 1;
            if m != 0 {
                crc ^= 0xEDB8_8320;
            }
        }
    }
    !crc
}

/// Adler-32 (stopka strumienia zlib).
pub(crate) fn adler32(dane: &[u8]) -> u32 {
    let (mut a, mut b) = (1u32, 0u32);
    for &x in dane {
        a = (a + x as u32) % 65521;
        b = (b + a) % 65521;
    }
    (b << 16) | a
}

/// Strumień zlib z blokami bez kompresji (dekodowany przez zlib/PNG/ffmpeg).
pub(crate) fn zlib_stored(dane: &[u8]) -> Vec<u8> {
    let mut wynik = vec![0x78, 0x01];
    if dane.is_empty() {
        wynik.extend_from_slice(&[0x01, 0x00, 0x00, 0xFF, 0xFF]);
    } else {
        let kawalki: Vec<&[u8]> = dane.chunks(65535).collect();
        for (i, k) in kawalki.iter().enumerate() {
            let ostatni = i + 1 == kawalki.len();
            wynik.push(if ostatni { 0x01 } else { 0x00 });
            let len = k.len() as u16;
            wynik.extend_from_slice(&len.to_le_bytes());
            wynik.extend_from_slice(&(!len).to_le_bytes());
            wynik.extend_from_slice(k);
        }
    }
    wynik.extend_from_slice(&adler32(dane).to_be_bytes());
    wynik
}

fn png_chunk(typ: &[u8; 4], dane: &[u8]) -> Vec<u8> {
    let mut wynik = Vec::with_capacity(dane.len() + 12);
    wynik.extend_from_slice(&(dane.len() as u32).to_be_bytes());
    wynik.extend_from_slice(typ);
    wynik.extend_from_slice(dane);
    let mut do_crc = Vec::with_capacity(4 + dane.len());
    do_crc.extend_from_slice(typ);
    do_crc.extend_from_slice(dane);
    wynik.extend_from_slice(&crc32(&do_crc).to_be_bytes());
    wynik
}

fn png_zrob(ihdr: &[u8], idat: &[u8]) -> Vec<u8> {
    let mut wynik = b"\x89PNG\r\n\x1a\n".to_vec();
    wynik.extend_from_slice(&png_chunk(b"IHDR", ihdr));
    wynik.extend_from_slice(&png_chunk(b"IDAT", idat));
    wynik.extend_from_slice(&png_chunk(b"IEND", b""));
    wynik
}

/// Przezroczysty PNG w×h (tło warstwy karaoke między napisami).
pub fn blank_png(path: &Path, w: i64, h: i64) -> Result<PathBuf, Blad> {
    let w = w.max(0) as usize;
    let h = h.max(0) as usize;
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&(w as u32).to_be_bytes());
    ihdr.extend_from_slice(&(h as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
    let mut enc = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::best());
    enc.write_all(&vec![0; h * (1 + 4 * w)]).map_err(Blad::bez_sciezki)?;
    let idat = enc.finish().map_err(Blad::bez_sciezki)?;
    let png = png_zrob(&ihdr, &idat);
    fs::write(path, png).map_err(|e| Blad::systemu(e, path))?;
    Ok(path.to_path_buf())
}

/// `os.replace` z ponawianiem na Windows, gdy plik jest chwilowo trzymany.
pub fn zamien(zrodlo: &Path, cel: &Path) -> io::Result<()> {
    let mut proby = if cfg!(windows) { 40 } else { 1 };
    loop {
        proby -= 1;
        match przenosne::zamien(zrodlo, cel) {
            Err(e) if proby > 0 && e.kind() == io::ErrorKind::PermissionDenied => {
                std::thread::sleep(Duration::from_millis(50));
            }
            wynik => return wynik,
        }
    }
}

/// `tempfile.gettempdir()`: `TMPDIR`, `TEMP`, `TMP`, potem domyślne katalogi systemu.
pub fn tempdir() -> PathBuf {
    for zmienna in ["TMPDIR", "TEMP", "TMP"] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = system::pathlib(v.as_os_str());
            if p.is_dir() {
                return p;
            }
        }
    }
    #[cfg(unix)]
    {
        ["/tmp", "/var/tmp", "/usr/tmp"]
            .into_iter()
            .map(PathBuf::from)
            .find(|p| p.is_dir())
            .unwrap_or_else(|| PathBuf::from("/tmp"))
    }
    #[cfg(windows)]
    {
        std::env::current_dir().map_or_else(|_| PathBuf::from("."), |p| system::pathlib(p.as_os_str()))
    }
}

/// Zapis atomowy z nazwą unikalną dla procesu i wywołania (jak `zapisz_atomowo` w edytorze):
/// plik tymczasowy `.{nazwa}.{pid}.{hex}.part` tworzony jak `write_text` (0666 & umask), potem `replace`.
pub fn zapisz_atomowo(cel: &Path, tekst: &str) -> Result<(), Blad> {
    let nazwa = cel
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = cel.with_file_name(format!(".{nazwa}.{}.{}.part", std::process::id(), losowy_hex(8)));
    let wynik = (|| -> Result<(), Blad> {
        let mut opcje = fs::OpenOptions::new();
        opcje.write(true).create(true).truncate(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            opcje.mode(0o666);
        }
        let mut plik = opcje.open(&tmp).map_err(|e| Blad::systemu(e, &tmp))?;
        plik.write_all(tekst.as_bytes()).map_err(|e| Blad::systemu(e, &tmp))?;
        drop(plik);
        zamien(&tmp, cel).map_err(|e| Blad::systemu2(e, &tmp, cel))
    })();
    if tmp.exists() {
        let _ = fs::remove_file(&tmp);
    }
    wynik
}

/// Zamek recenzji filmu (jak `zamek_zmian`): blokada na `.film.zmiany.lock`.
pub(crate) fn zajmij_zamek_zmian(video: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Blokada, Blad> {
    let nazwa = format!(".{}.zmiany.lock", rdzen_sciezki(video));
    let sciezka = z_nazwa(video, &nazwa);
    let zamek = Zamek::new(&sciezka, true);
    zamek.zajmij(przerwanie)
}

pub fn zmiany_path(video: &Path) -> PathBuf {
    z_nazwa(video, &format!("{}.zmiany.json", rdzen_sciezki(video)))
}

pub fn project_path(video: &Path) -> PathBuf {
    z_nazwa(video, &format!("{}.edycja.json", rdzen_sciezki(video)))
}

/// `media_kind(p)` z rozszerzenia (bez wielkości liter).
pub(crate) fn media_kind(p: &Path) -> Option<&'static str> {
    let ext = sufiks_sciezki(p).to_lowercase();
    if VIDEO_EXT.contains(&ext.as_str()) {
        Some("video")
    } else if IMAGE_EXT.contains(&ext.as_str()) {
        Some("image")
    } else if AUDIO_EXT.contains(&ext.as_str()) {
        Some("audio")
    } else {
        None
    }
}

// Regexy używane w rdzeniu (Python `re` z flagami I dla części wzorów).
static RE_ROBOCZE: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ROBOCZE_WZOR}")).unwrap());
static RE_ROLA_EFEKT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ROLE_EFEKT_WZOR}")).unwrap());
static RE_ROLA_MOWA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ROLE_MOWA_WZOR}")).unwrap());
static RE_ROLA_MUZYKA: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){ROLE_MUZYKA_WZOR}")).unwrap());
static RE_HEX: LazyLock<Regex> = LazyLock::new(|| Regex::new(HEX_WZOR).unwrap());
static RE_FILLER: LazyLock<Regex> = LazyLock::new(|| Regex::new(FILLER_WZOR).unwrap());
static RE_PRZECINEK: LazyLock<Regex> = LazyLock::new(|| Regex::new(PRZECINEK_WZOR).unwrap());
static RE_KONIEC_ZDANIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(KONIEC_ZDANIA_WZOR).unwrap());
static RE_SRT_TIME: LazyLock<Regex> = LazyLock::new(|| Regex::new(SRT_TIME_WZOR).unwrap());
static RE_POWTORZENIA: LazyLock<Regex> = LazyLock::new(|| Regex::new(POWTORZENIA_WZOR).unwrap());
static RE_NAZYWO_POMIN: LazyLock<Regex> = LazyLock::new(|| Regex::new(&format!("(?i){NAZYWO_POMIN_WZOR}")).unwrap());
static RE_NAZYWO_KONTROLA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)^qa\b|kontrol|sprawdz").unwrap());
static RE_NAZYWO_GLOSNOSC: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)glos|dzwiek|lufs|loud").unwrap());
static RE_NAZYWO_KADR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)pion|kadr|przytnij|rozmyte|poziom|kwadrat|9x16|16x9|4x5|1x1").unwrap());
static RE_NAZYWO_KOLOR: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)kolor|grade|look").unwrap());
static RE_NAZYWO_CIECIE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"(?i)ciec|^edl\b|\.mowa\.json$|\.slowa\.json$|\.auto\.srt$").unwrap());
static RE_NAZYWO_STABILIZACJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)stabil|drzen|ruch").unwrap());
static RE_NAZYWO_NAPISY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?i)napis").unwrap());
static RE_EDYCJA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"-edycja(-\d+)?$").unwrap());
static RE_SILENCE_START: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"silence_start: (-?[\d.]+)").unwrap());
static RE_SILENCE_END: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"silence_end: ([\d.]+)").unwrap());
static RE_TAG: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"<[^>]+>").unwrap());
static RE_BLOK_SRT: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"\n\s*\n")).unwrap());
static RE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\w+").unwrap());
static RE_NIE_WORD: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"[^\w]")).unwrap());
static RE_NAZWA_PLIKU: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"[^\w-]+")).unwrap());
static RE_FONT_FAMILY: LazyLock<Regex> = LazyLock::new(|| Regex::new(r#"font-family: "([^"]+)""#).unwrap());
static RE_URL: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"url\(([\w.-]+)\)").unwrap());
static RE_RMS: LazyLock<Regex> = LazyLock::new(|| Regex::new(&wzor_py(r"RMS_level=(\S+)")).unwrap());
static RE_SZUM: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"lavfi\.astats\.Overall\.RMS_level=(-?\d+(?:\.\d+)?)").unwrap());
static RE_POMIAR: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"lavfi\.signalstats\.(YAVG|YLOW|YHIGH|SATAVG)=([\d.]+)").unwrap());
static RE_REGUŁA: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^- \[(\d{4}-\d{2}-\d{2})\] (.+)$").unwrap());

/// `_rdzen(slowo)`.
pub(crate) fn _rdzen(slowo: &str) -> String {
    RE_NIE_WORD.replace_all(&slowo.to_lowercase(), "").into_owned()
}

/// Pythonowe `bool` dla listy `napisy`/słowników.
fn prawda_opcji(v: Option<&Dane>) -> bool {
    v.is_some_and(Dane::prawda)
}

/// Wczytanie tekstu z pliku jak `Path.read_text(encoding="utf-8")`.
fn czytaj_tekst(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = std::str::from_utf8(&dane).map_err(|e| Blad::utf8(&dane, e))?;
    Ok(przenosne::nowe_linie(tekst).into_owned())
}

/// Wczytanie tekstu z pliku z zamianą błędów UTF-8 (`errors="replace"`).
fn czytaj_tekst_lossy(p: &Path) -> Result<String, Blad> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn blad_projekt(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Projekt, tekst)
}

fn blad_wartosc(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::ZlaWartosc, tekst)
}

fn blad_wyjscie(tekst: impl Into<String>) -> Blad {
    Blad::komunikat(Rodzaj::Wyjscie, tekst)
}

/// `media_kind(Path(p))` dla napisu/ścieżki z dynamicznej wartości.
pub(crate) fn media_kind_dane(p: &Path) -> Option<&'static str> {
    media_kind(p)
}

/// `_lista_id(v)`: lista słowników z niepustymi, unikalnymi napisowymi id.
pub(crate) fn _lista_id(v: &Dane) -> bool {
    let Dane::List(v) = v else {
        return false;
    };
    let mut ids = Vec::new();
    for x in v {
        let Some(x) = x.jako_dict() else {
            return false;
        };
        let Some(Dane::Str(id)) = x.get("id") else {
            return false;
        };
        if id.is_empty() {
            return false;
        }
        ids.push(id.clone());
    }
    let zbior: HashSet<&String> = ids.iter().collect();
    zbior.len() == ids.len()
}

/// Fragment klucza `s` słowników d0 → d1 pod nazwą `k`.
pub(crate) fn _fragment(
    k: &str,
    d0: &Dane,
    d1: &Dane,
    s: &str,
    lista: bool,
    przed: &mut IndexMap<String, Dane>,
    po: &mut IndexMap<String, Dane>,
) {
    let a = d0.get(s);
    let b = d1.get(s);
    let ma_klucz = d0.ma_klucz(s);
    let mb_klucz = d1.ma_klucz(s);
    let rowne = match (a, b) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    if rowne && ma_klucz == mb_klucz {
        return;
    }
    let a_lista = match a {
        Some(x) if x.prawda() => x.clone(),
        _ => Dane::List(Vec::new()),
    };
    let b_lista = match b {
        Some(x) if x.prawda() => x.clone(),
        _ => Dane::List(Vec::new()),
    };
    if lista && _lista_id(&a_lista) && _lista_id(&b_lista) {
        let Dane::List(al) = &a_lista else { return };
        let Dane::List(bl) = &b_lista else { return };
        let mut ma: IndexMap<String, Dane> = IndexMap::new();
        for x in al {
            if let (Some(id), Some(_)) = (x.get("id").and_then(Dane::as_str), Some(x)) {
                ma.insert(id.to_owned(), x.clone());
            }
        }
        let mut mb: IndexMap<String, Dane> = IndexMap::new();
        for x in bl {
            if let Some(id) = x.get("id").and_then(Dane::as_str) {
                mb.insert(id.to_owned(), x.clone());
            }
        }
        let mut widziane = HashSet::new();
        let mut ids = Vec::new();
        for id in ma.keys().chain(mb.keys()) {
            if !widziane.insert(id.clone()) {
                continue;
            }
            let rozne = match (ma.get(id), mb.get(id)) {
                (Some(x), Some(y)) => !x.rownosc(y),
                _ => true,
            };
            if rozne {
                ids.push(id.clone());
            }
        }
        let mut el_przed = IndexMap::new();
        let mut el_po = IndexMap::new();
        for id in &ids {
            el_przed.insert(id.clone(), ma.get(id).cloned().unwrap_or(Dane::Null));
            el_po.insert(id.clone(), mb.get(id).cloned().unwrap_or(Dane::Null));
        }
        let ids_przed: Vec<Dane> = ma.keys().map(|x| Dane::Str(x.clone())).collect();
        let ids_po: Vec<Dane> = mb.keys().map(|x| Dane::Str(x.clone())).collect();
        let mut fp = Dane::slownik([("el", Dane::Dict(el_przed)), ("ids", Dane::List(ids_przed))]);
        let mut fpo = Dane::slownik([("el", Dane::Dict(el_po)), ("ids", Dane::List(ids_po))]);
        let wspolne_przed: Vec<&String> = ma.keys().filter(|i| mb.contains_key(*i)).collect();
        let wspolne_po: Vec<&String> = mb.keys().filter(|i| ma.contains_key(*i)).collect();
        if wspolne_przed != wspolne_po {
            fp.set("przestaw", Dane::Bool(true));
            fpo.set("przestaw", Dane::Bool(true));
            przed.insert(k.to_owned(), fp);
            po.insert(k.to_owned(), fpo);
        } else if ids.is_empty() {
            // brak zmian w elementach
        } else {
            przed.insert(k.to_owned(), fp);
            po.insert(k.to_owned(), fpo);
        }
    } else {
        let fp = if ma_klucz {
            Dane::slownik([("v", a.cloned().unwrap_or(Dane::Null))])
        } else {
            Dane::slownik([("brak", Dane::Bool(true))])
        };
        let fpo = if mb_klucz {
            Dane::slownik([("v", b.cloned().unwrap_or(Dane::Null))])
        } else {
            Dane::slownik([("brak", Dane::Bool(true))])
        };
        przed.insert(k.to_owned(), fp);
        po.insert(k.to_owned(), fpo);
    }
}

/// `zmiana_fragmenty(p0, p1)`: fragmenty przed i po jednej zmianie.
pub(crate) fn zmiana_fragmenty(p0: &Dane, p1: &Dane) -> (Dane, Dane) {
    let mut przed = IndexMap::new();
    let mut po = IndexMap::new();
    let mut klucze = Vec::new();
    if let Some(m) = p0.jako_dict() {
        for k in m.keys() {
            if !RECENZJA_POMIN.contains(&k.as_str()) && !klucze.contains(k) {
                klucze.push(k.clone());
            }
        }
    }
    if let Some(m) = p1.jako_dict() {
        for k in m.keys() {
            if !RECENZJA_POMIN.contains(&k.as_str()) && !klucze.contains(k) {
                klucze.push(k.clone());
            }
        }
    }
    klucze.sort();
    for k in klucze {
        let a = p0.get(&k);
        let b = p1.get(&k);
        if RECENZJA_SLOWNIKI.contains(&k.as_str())
            && matches!(a, Some(Dane::Dict(_)))
            && matches!(b, Some(Dane::Dict(_)))
        {
            let mut pod = Vec::new();
            if let Some(Dane::Dict(ma)) = a {
                for x in ma.keys() {
                    if !pod.contains(x) {
                        pod.push(x.clone());
                    }
                }
            }
            if let Some(Dane::Dict(mb)) = b {
                for x in mb.keys() {
                    if !pod.contains(x) {
                        pod.push(x.clone());
                    }
                }
            }
            pod.sort();
            for s in pod {
                _fragment(
                    &format!("{k}.{s}"),
                    a.unwrap(),
                    b.unwrap(),
                    &s,
                    true,
                    &mut przed,
                    &mut po,
                );
            }
        } else {
            _fragment(
                &k,
                p0,
                p1,
                &k,
                RECENZJA_LISTY.contains(&k.as_str()),
                &mut przed,
                &mut po,
            );
        }
    }
    (Dane::Dict(przed), Dane::Dict(po))
}

fn opcje_rowne(a: Option<&Dane>, b: Option<&Dane>) -> bool {
    match (a, b) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    }
}

/// `_scal(cur, cel, wzor)`: bieżąca wartość po zmianie wzor → cel, bez ruszania późniejszych poprawek.
pub(crate) fn _scal(cur: &Dane, cel: &Dane, wzor: &Dane) -> Dane {
    if let (Dane::Dict(cm), Dane::Dict(ce), Dane::Dict(wz)) = (cur, cel, wzor) {
        let mut out = cm.clone();
        let mut pola = Vec::new();
        for p in ce.keys() {
            if !pola.contains(p) {
                pola.push(p.clone());
            }
        }
        for p in wz.keys() {
            if !pola.contains(p) {
                pola.push(p.clone());
            }
        }
        for p in pola {
            let a = ce.get(&p);
            let b = wz.get(&p);
            if opcje_rowne(a, b) {
                continue;
            }
            let c = cm.get(&p);
            if !opcje_rowne(c, b) {
                continue;
            }
            match a {
                None => {
                    out.shift_remove(&p);
                }
                Some(v) => {
                    out.insert(p, v.clone());
                }
            }
        }
        return Dane::Dict(out);
    }
    if cur.rownosc(wzor) { cel.clone() } else { cur.clone() }
}

/// `_zastosuj_klucz(d, k, f, w)`: nałożenie fragmentu jednego klucza na słownik.
pub(crate) fn _zastosuj_klucz(d: &mut Dane, k: &str, f: &Dane, w: Option<&Dane>) {
    let Some(fd) = f.jako_dict() else {
        return;
    };
    if !fd.contains_key("el") {
        let brak_f = fd.get("brak").is_some_and(Dane::prawda);
        let cel: Option<Dane> = if brak_f {
            None
        } else {
            Some(fd.get("v").cloned().unwrap_or(Dane::Null))
        };
        let cel = if let Some(w) = w.filter(|w| !w.ma_klucz("el")) {
            let wzor: Option<Dane> = if w.get("brak").is_some_and(Dane::prawda) {
                None
            } else {
                Some(w.get("v").cloned().unwrap_or(Dane::Null))
            };
            let biezacy = d.get(k);
            match (biezacy, cel.as_ref(), wzor.as_ref()) {
                (Some(cur), Some(c), Some(wz)) => Some(_scal(cur, c, wz)),
                (Some(cur), None, Some(wz)) => {
                    if cur.rownosc(wz) {
                        None
                    } else {
                        Some(cur.clone())
                    }
                }
                (None, Some(c), None) => Some(c.clone()),
                (None, Some(_), Some(_)) => None,
                (Some(cur), Some(_), None) => Some(cur.clone()),
                (Some(cur), None, None) => Some(cur.clone()),
                (None, None, _) => None,
            }
        } else {
            cel
        };
        match cel {
            None => {
                d.usun(k);
            }
            Some(v) => {
                d.set(k, v);
            }
        }
        return;
    }
    let el = fd.get("el").and_then(Dane::as_dict);
    let Some(el) = el else { return };
    let ids: Vec<String> = fd
        .get("ids")
        .and_then(Dane::as_lista)
        .map(|l| l.iter().filter_map(|x| x.as_str().map(ToOwned::to_owned)).collect())
        .unwrap_or_default();
    let wel: Option<&IndexMap<String, Dane>> = w.and_then(|w| w.get("el")).and_then(Dane::as_dict);
    let pos: HashMap<String, usize> = ids.iter().enumerate().map(|(n, i)| (i.clone(), n)).collect();
    let mut cur: Vec<Dane> = Vec::new();
    if let Some(Dane::List(lista)) = d.get(k) {
        for x in lista {
            let id = x.get("id").and_then(Dane::as_str);
            let w_el = id.and_then(|i| el.get(i));
            if w_el.is_some_and(|v| matches!(v, Dane::Null)) {
                continue;
            }
            if let (Some(i), Some(v)) = (id, w_el) {
                let nowy = if let Some(ww) = wel.and_then(|w| w.get(i)).filter(|x| !matches!(x, Dane::Null)) {
                    _scal(x, v, ww)
                } else {
                    v.clone()
                };
                cur.push(nowy);
            } else {
                cur.push(x.clone());
            }
        }
    } else if d.get(k).is_some_and(Dane::prawda) {
        // nie-lista: w Pythonie pętla po wartości; w praktyce listy mają poprawne kształty
    }
    let jest: HashSet<String> = cur
        .iter()
        .filter_map(|x| x.get("id").and_then(Dane::as_str).map(ToOwned::to_owned))
        .collect();
    let braki: Vec<(usize, String)> = ids
        .iter()
        .enumerate()
        .filter(|(_, i)| el.get(*i).is_some_and(|x| !matches!(x, Dane::Null)) && !jest.contains(*i))
        .map(|(n, i)| (n, i.clone()))
        .collect();
    if !braki.is_empty() {
        let mut ost: Vec<i64> = vec![-1; ids.len()];
        for (m, x) in cur.iter().enumerate() {
            if let Some(&n) = x.get("id").and_then(Dane::as_str).and_then(|id| pos.get(id)) {
                ost[n] = m as i64;
            }
        }
        let mut przerwy: HashMap<usize, Vec<Dane>> = HashMap::new();
        let (mut g, mut za, mut v) = (0usize, -1i64, 0usize);
        for (n, i) in &braki {
            while v < *n {
                za = za.max(ost[v]);
                v += 1;
            }
            g = g.max((za + 1) as usize);
            if let Some(w) = el.get(i) {
                przerwy.entry(g).or_default().push(w.clone());
            }
        }
        let mut nowy_cur = Vec::new();
        for (m, x) in cur.iter().enumerate() {
            if let Some(p) = przerwy.get(&m) {
                nowy_cur.extend(p.iter().cloned());
            }
            nowy_cur.push(x.clone());
        }
        if let Some(p) = przerwy.get(&cur.len()) {
            nowy_cur.extend(p.iter().cloned());
        }
        cur = nowy_cur;
    }
    if fd.get("przestaw").is_some_and(Dane::prawda) {
        let miejsca: Vec<usize> = cur
            .iter()
            .enumerate()
            .filter_map(|(m, x)| {
                x.get("id")
                    .and_then(Dane::as_str)
                    .is_some_and(|i| pos.contains_key(i))
                    .then_some(m)
            })
            .collect();
        let mut znane: Vec<Dane> = miejsca.iter().map(|&m| cur[m].clone()).collect();
        znane.sort_by_key(|x| {
            let id = x.get("id").and_then(Dane::as_str).unwrap_or("");
            pos.get(id).copied().unwrap_or(usize::MAX)
        });
        for (m, x) in miejsca.into_iter().zip(znane) {
            cur[m] = x;
        }
    }
    d.set(k, Dane::List(cur));
}

/// `zmiana_zastosuj(proj, frag, wzor)`: projekt z nałożonym fragmentem.
pub(crate) fn zmiana_zastosuj(proj: &Dane, frag: &Dane, wzor: Option<&Dane>) -> Dane {
    let mut out = proj.clone();
    let Some(frag_d) = frag.jako_dict() else {
        return out;
    };
    let wzor_d = wzor.and_then(Dane::as_dict);
    for (k, f) in frag_d {
        let w = wzor_d.and_then(|m| m.get(k));
        if let Some((top, sub)) = k.split_once('.') {
            let mut pod = match out.get(top) {
                Some(Dane::Dict(m)) => Dane::Dict(m.clone()),
                _ => Dane::Dict(IndexMap::new()),
            };
            _zastosuj_klucz(&mut pod, sub, f, w);
            out.set(top, pod);
        } else {
            _zastosuj_klucz(&mut out, k, f, w);
        }
    }
    out
}

/// `_zakres_el(k, x, lay)`.
pub(crate) fn _zakres_el(k: &str, x: &Dane, lay: &HashMap<String, (f64, f64)>) -> Option<(f64, f64)> {
    if k == "clips" {
        let id = x.get("id").and_then(Dane::as_str)?;
        return lay.get(id).copied();
    }
    let start = match x.get("start") {
        Some(v) if v.prawda() => float_z_dane(v).ok()?,
        _ => 0.0,
    };
    let end = if x.ma_klucz("end") {
        float_z_dane(x.get("end")?).ok()?
    } else {
        let out = match x.get("out") {
            Some(v) if v.prawda() => float_z_dane(v).ok()?,
            _ => 0.0,
        };
        let inp = match x.get("in") {
            Some(v) if v.prawda() => float_z_dane(v).ok()?,
            _ => 0.0,
        };
        start + 0.0f64.max(out - inp)
    };
    Some((start, start.max(end)))
}

fn layout_mapa(p: &Dane) -> HashMap<String, (f64, f64)> {
    let clips: Vec<Dane> = lista_albo_pusta(p.get("clips"))
        .into_iter()
        .filter(|x| x.jako_dict().is_some())
        .collect();
    let mut mapa = HashMap::new();
    for (c, s, e) in layout_clips(&clips) {
        if let Some(id) = c.get("id") {
            mapa.insert(id.tekst(), (s, e));
        }
    }
    mapa
}

/// `zmiana_zakres(p0, p1, przed, po)`: zakres osi zmiany.
pub(crate) fn zmiana_zakres(p0: &Dane, p1: &Dane, przed: &Dane, po: &Dane) -> (f64, f64) {
    let l0 = layout_mapa(p0);
    let l1 = layout_mapa(p1);
    let mut span: Vec<f64> = Vec::new();
    let Some(przed_d) = przed.jako_dict() else {
        return (0.0, 0.0);
    };
    let po_d = po.jako_dict();
    for (k, frag) in przed_d {
        let Some(fd) = frag.jako_dict() else {
            continue;
        };
        if !fd.contains_key("el") {
            let dl = l1.values().map(|(_, e)| *e).fold(0.0f64, f64::max);
            return (0.0, zaokraglij(dl, 3));
        }
        let mut sprawdz = vec![(frag, &l0)];
        if let Some(pf) = po_d.and_then(|m| m.get(k)) {
            sprawdz.push((pf, &l1));
        }
        for (fr, ly) in sprawdz {
            if let Some(el) = fr.get("el").and_then(Dane::as_dict) {
                for x in el.values() {
                    if x.jako_dict().is_some()
                        && let Some((a, b)) = _zakres_el(k, x, ly)
                    {
                        span.push(a);
                        span.push(b);
                    }
                }
            }
        }
    }
    if span.is_empty() {
        (0.0, 0.0)
    } else {
        let min = span.iter().copied().fold(f64::INFINITY, f64::min);
        let max = span.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        (zaokraglij(min, 3), zaokraglij(max, 3))
    }
}

/// `zmiany_wczytaj(video)`.
pub(crate) fn zmiany_wczytaj(video: &Path) -> Vec<Dane> {
    let p = zmiany_path(video);
    let Ok(tekst) = czytaj_tekst(&p) else {
        return Vec::new();
    };
    let Ok(d) = json_wczytaj(&tekst) else {
        return Vec::new();
    };
    let zmiany = d
        .get("zmiany")
        .and_then(|z| if z.prawda() { z.jako_lista() } else { None });
    let Some(zmiany) = zmiany else {
        return Vec::new();
    };
    zmiany
        .iter()
        .filter(|z| z.jako_dict().is_some() && prawda_opcji(z.get("id")))
        .cloned()
        .collect()
}

/// `zmiana_na_liste(z)`.
pub(crate) fn zmiana_na_liste(z: &Dane) -> Dane {
    let mut out = IndexMap::new();
    for k in RECENZJA_LISTA {
        if let Some(v) = z.get(k) {
            out.insert(k.to_owned(), v.clone());
        }
    }
    Dane::Dict(out)
}

/// `zmiana_stany(video, zid)`.
pub(crate) fn zmiana_stany(video: &Path, zid: &str) -> Option<Dane> {
    let z = zmiany_wczytaj(video)
        .into_iter()
        .find(|x| x.get("id").is_some_and(|id| id.rownosc(&Dane::Str(zid.to_owned()))))?;
    let przed = z
        .get("przed")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(|| Dane::Dict(IndexMap::new()));
    let po = z
        .get("po")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(|| Dane::Dict(IndexMap::new()));
    Some(Dane::slownik([
        ("id", Dane::Str(zid.to_owned())),
        ("przed", przed),
        ("po", po),
    ]))
}

pub(crate) fn zmiany_zapisz(video: &Path, zmiany: &[Dane]) -> Result<(), Blad> {
    let start = zmiany.len().saturating_sub(MAX_ZMIAN);
    let ostatnie = zmiany[start..].to_vec();
    let d = Dane::slownik([("wersja", Dane::Int(1)), ("zmiany", Dane::List(ostatnie))]);
    zapisz_atomowo(&zmiany_path(video), &json_dumps(&d, Some(1), false))
}

/// `zmiana_dodaj(video, p0, p1, op, powod, kto, polecenie)`: zapis zmiany do recenzji.
#[allow(clippy::too_many_arguments)]
pub fn zmiana_dodaj(
    video: &Path,
    p0: &Dane,
    p1: &Dane,
    op: &str,
    powod: &str,
    kto: &str,
    polecenie: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<Dane>, Blad> {
    let (przed, po) = zmiana_fragmenty(p0, p1);
    let puste = przed.jako_dict().is_none_or(IndexMap::is_empty);
    if puste {
        return Ok(None);
    }
    let (od, do_) = zmiana_zakres(p0, p1, &przed, &po);
    let powod_tekst = system::py_split(powod).collect::<Vec<_>>().join(" ");
    let powod_tekst: String = powod_tekst.chars().take(400).collect();
    let powod_final = if powod_tekst.is_empty() {
        op.to_owned()
    } else {
        powod_tekst
    };
    let mut z = Dane::slownik([
        ("id", Dane::Str(format!("z{}", losowy_hex(10)))),
        ("op", Dane::Str(op.to_owned())),
        ("powod", Dane::Str(powod_final)),
        ("od", Dane::Float(od)),
        ("do", Dane::Float(do_)),
        ("przed", przed),
        ("po", po),
        ("status", Dane::Str("czeka".to_owned())),
        ("kto", Dane::Str(kto.to_owned())),
        ("kiedy", Dane::Float(czas_teraz())),
    ]);
    if !polecenie.is_empty() {
        z.set("polecenie", Dane::Str(polecenie.chars().take(400).collect()));
    }
    let blokada = zajmij_zamek_zmian(video, przerwanie)?;
    let mut zmiany = zmiany_wczytaj(video);
    zmiany.push(z.clone());
    let wynik = zmiany_zapisz(video, &zmiany);
    drop(blokada);
    wynik?;
    Ok(Some(z))
}

/// `recenzja_regula(z, decyzja, notatka)`.
pub(crate) fn recenzja_regula(z: &Dane, decyzja: &str, notatka: &str) -> String {
    let utnij = |t: &str, n: usize| -> String {
        let znaki: Vec<char> = t.chars().collect();
        if znaki.len() <= n {
            t.to_owned()
        } else {
            let mut s: String = znaki.into_iter().take(n - 1).collect();
            s.push('…');
            s
        }
    };
    let powod = utnij(&tekst_opcji(z.get("powod")), 160);
    let nota = utnij(notatka, 200);
    let op = tekst_opcji(z.get("op"));
    if decyzja == "odrzuc" {
        let mut s = format!("Odrzucone w edytorze HQ: {op} „{powod}”");
        if !nota.is_empty() {
            s.push_str(&format!(": {nota}"));
        }
        s
    } else {
        format!("Do poprawy w edytorze HQ: {op} „{powod}”: {nota}")
    }
}

/// `_rdzen_reguly(t)`.
pub(crate) fn _rdzen_reguly(t: &str) -> String {
    let male = t.to_lowercase();
    let slowa: Vec<&str> = RE_WORD.find_iter(&male).map(|m| m.as_str()).collect();
    slowa.join(" ")
}

/// `regula_filmu(video, tresc)`.
pub(crate) fn regula_filmu(video: &Path, tresc: &str) -> Result<i64, Blad> {
    let reg = z_nazwa(video, RECENZJA_REGULY);
    let mut linie: Vec<String> = if reg.is_file() {
        czytaj_tekst(&reg)?.split('\n').map(ToOwned::to_owned).collect()
    } else {
        vec![
            "# Reguły z recenzji właściciela".to_owned(),
            String::new(),
            "Odrzucone i poprawione zmiany Wideografa w edytorze HQ. Nie powtarzaj ich.".to_owned(),
            String::new(),
        ]
    };
    let mut ile = 1i64;
    let mut znaleziono = false;
    for linia in &mut linie {
        if let Some(m) = RE_REGUŁA.captures(linia) {
            let data = m.get(1).map(|x| x.as_str()).unwrap_or("");
            let reszta = m.get(2).map(|x| x.as_str()).unwrap_or("");
            if let Some(c) = RE_POWTORZENIA.captures(reszta) {
                let tekst = c.get(1).map(|x| x.as_str()).unwrap_or("");
                if _rdzen_reguly(tekst) == _rdzen_reguly(tresc) {
                    let licznik = c
                        .get(2)
                        .and_then(|x| x.as_str().parse::<i64>().ok())
                        .filter(|_| c.get(2).is_some())
                        .unwrap_or(1);
                    ile = licznik + 1;
                    *linia = format!("- [{data}] {tekst} (×{ile})");
                    znaleziono = true;
                    break;
                }
            }
        }
    }
    if !znaleziono {
        linie.push(format!("- [{}] {tresc}", data_iso(czas_teraz())));
    }
    let mut tekst = linie.join("\n");
    tekst.push('\n');
    zapisz_atomowo(&reg, &tekst)?;
    Ok(ile)
}

/// Wynik `recenzja_decyzja` bez wywołania zewnętrznej reguły skarbca.
#[derive(Debug)]
pub(crate) struct WynikRecenzji {
    pub wynik: Dane,
    pub regula: Option<(String, String)>,
}

/// `recenzja_decyzja(video, zid, decyzja, notatka, regula)`: decyzja właściciela o zmianie.
pub(crate) fn recenzja_decyzja_core(
    video: &Path,
    zid: &str,
    decyzja: &str,
    notatka: &str,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikRecenzji, Blad> {
    let decyzje = [
        ("zostaw", "zostawiona"),
        ("popraw", "poprawka"),
        ("odrzuc", "odrzucona"),
    ];
    let status = decyzje
        .iter()
        .find_map(|(k, v)| (*k == decyzja).then_some(*v))
        .ok_or_else(|| blad_projekt(format!("Nieznana decyzja: {decyzja}")))?;
    let notatka = system::py_split(notatka).collect::<Vec<_>>().join(" ");
    let notatka: String = notatka.chars().take(600).collect();
    if decyzja == "popraw" && notatka.chars().count() < 3 {
        return Err(blad_projekt("Popraw: napisz, co agent ma zmienić."));
    }
    let (wynik, regula) = {
        let blokada = zajmij_zamek_zmian(video, przerwanie)?;
        let mut zmiany = zmiany_wczytaj(video);
        let idx = zmiany
            .iter()
            .position(|x| x.get("id").is_some_and(|id| id.rownosc(&Dane::Str(zid.to_owned()))));
        let Some(idx) = idx else {
            return Err(blad_projekt(format!("Nie ma zmiany {zid}")));
        };
        if zmiany[idx]
            .get("status")
            .is_some_and(|s| s.rownosc(&Dane::Str("odrzucona".to_owned())))
        {
            return Err(blad_projekt("Ta zmiana jest już odrzucona."));
        }
        if decyzja == "odrzuc" {
            let pp = project_path(video);
            let tekst = czytaj_tekst(&pp)?;
            let proj_we = json_wczytaj(&tekst)?;
            let przed = zmiany[idx]
                .get("przed")
                .filter(|x| x.prawda())
                .cloned()
                .unwrap_or_else(|| Dane::Dict(IndexMap::new()));
            let po = zmiany[idx]
                .get("po")
                .filter(|x| x.prawda())
                .cloned()
                .unwrap_or_else(|| Dane::Dict(IndexMap::new()));
            let mut proj = zmiana_zastosuj(&proj_we, &przed, Some(&po));
            let rev = proj
                .get("rev")
                .map_or(0, |v| if v.prawda() { int_or(Some(v), 0) } else { 0 });
            proj.set("rev", Dane::Int(rev + 1));
            proj.set(
                "zmienil",
                Dane::slownik([
                    ("kto", Dane::Str("hq-recenzja".to_owned())),
                    ("kiedy", Dane::Float(czas_teraz())),
                ]),
            );
            zapisz_atomowo(&pp, &json_dumps(&proj, Some(1), false))?;
        }
        let teraz = czas_teraz();
        zmiany[idx].set("status", Dane::Str(status.to_owned()));
        zmiany_idx_set(&mut zmiany[idx], "decyzja_kiedy", Dane::Float(teraz));
        if !notatka.is_empty() {
            zmiany[idx].set("notatka", Dane::Str(notatka.clone()));
        }
        zmiany_zapisz(video, &zmiany)?;
        let z = zmiany[idx].clone();
        let mut wynik = Dane::slownik([("zmiana", z.clone()), ("zmiany", Dane::List(zmiany))]);
        let mut regula = None;
        if decyzja != "zostaw" {
            let tresc = recenzja_regula(&z, decyzja, &notatka);
            let film = regula_filmu(video, &tresc)?;
            wynik.set(
                "regula",
                Dane::slownik([("tresc", Dane::Str(tresc.clone())), ("film", Dane::Int(film))]),
            );
            regula = Some((tresc, format!("{RECENZJA_ZRODLO}, film {}", nazwa_sciezki(video))));
        }
        drop(blokada);
        (wynik, regula)
    };
    Ok(WynikRecenzji { wynik, regula })
}

fn zmiany_idx_set(d: &mut Dane, k: &str, v: Dane) {
    d.set(k, v);
}

/// `plik_roboczy(p)`.
pub(crate) fn plik_roboczy(p: &Path) -> bool {
    RE_ROBOCZE.is_match(&rdzen_sciezki(p))
}

/// `zakres_strony(proj, c)`.
pub fn zakres_strony(proj: &Dane, c: &Dane) -> Option<(f64, f64)> {
    let zk = proj
        .get("zKodu")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let uj = zk
        .get("ujecia")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let strona_plik = zk
        .get("strona")
        .filter(|x| x.prawda())
        .and_then(|x| x.get("plik"))
        .is_some_and(Dane::prawda);
    let kind_video = c.get("kind").is_some_and(|x| x.rowny_str("video"));
    if !strona_plik || !kind_video {
        return None;
    }
    let src = c.get("src").map(Dane::tekst).unwrap_or_else(|| "None".to_owned());
    let od_baza = uj.get(&src)?;
    let od = float_z_dane(od_baza).ok()?;
    let c_in = c.get("in").and_then(|v| float_z_dane(v).ok())?;
    let c_out = c.get("out").and_then(|v| float_z_dane(v).ok())?;
    let od = od + c_in;
    Some((zaokraglij(od, 3), zaokraglij(od + c_out - c_in, 3)))
}

/// `_num` jako funkcja publiczna.
pub(crate) fn _num(v: Option<&Dane>, lo: f64, hi: f64, domyslna: f64) -> f64 {
    num(v, lo, hi, domyslna)
}

/// `_even(n)`.
pub fn _even(n: f64) -> i64 {
    let n = zaokraglij_do_int(n);
    2.max(n - n % 2)
}

/// `kadr_eksportu(w, h)`.
pub(crate) fn kadr_eksportu(w: i64, h: i64) -> (i64, i64) {
    let k = (MAX_KROTSZY / (1.max(w.min(h)) as f64)).min(1.0);
    (_even((w as f64 * k + 0.5).floor()), _even((h as f64 * k + 0.5).floor()))
}

/// `zanik(x, d)`.
pub(crate) fn zanik(x: &Dane, d: f64) -> (Dane, Dane) {
    let lim = 0.0f64.max(ZANIK_MAX.min(d / 2.0));
    let z = |k: &str| {
        let v = liczba_albo(x.get(k), &Dane::Int(0), &Dane::Float(ZANIK_MAX), &Dane::Int(0));
        if float_or(Some(&v), 0.0) > lim {
            Dane::Float(lim)
        } else {
            v
        }
    };
    (z("fadeIn"), z("fadeOut"))
}

/// `liczba_dane` z wartością domyślną bez zmiany typu, gdy pola nie ma.
fn liczba_albo(v: Option<&Dane>, lo: &Dane, hi: &Dane, dom: &Dane) -> Dane {
    v.map_or_else(|| dom.clone(), |v| liczba_dane(Some(v), lo, hi, dom))
}

/// `ciche_ciecie(d)`.
pub(crate) fn ciche_ciecie(d: f64) -> f64 {
    CICHE_CIECIE.min(0.0f64.max(d) / 4.0)
}

/// `ciagly(a, b)`.
pub(crate) fn ciagly(a: Option<&Dane>, b: Option<&Dane>) -> bool {
    let (Some(a), Some(b)) = (a, b) else {
        return false;
    };
    let kind =
        a.get("kind").is_some_and(|x| x.rowny_str("video")) && b.get("kind").is_some_and(|x| x.rowny_str("video"));
    if !kind {
        return false;
    }
    let src_rowne = a.get("src").map(Dane::tekst) == b.get("src").map(Dane::tekst);
    let in_b = num(b.get("in"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let out_a = num(a.get("out"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let zlaczone = (in_b - out_a).abs() < 1e-3;
    let speed_rowne = match (a.get("speed"), b.get("speed")) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    let volume_rowne = match (a.get("volume"), b.get("volume")) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    let voice_rowne = match (a.get("voice"), b.get("voice")) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    src_rowne
        && zlaczone
        && speed_rowne
        && !prawda_opcji(a.get("muted"))
        && !prawda_opcji(b.get("muted"))
        && volume_rowne
        && voice_rowne
}

/// `ciagle_audio(a, b)`.
pub(crate) fn ciagle_audio(a: &Dane, b: &Dane) -> bool {
    let src_rowne = a.get("src").map(Dane::tekst) == b.get("src").map(Dane::tekst);
    let in_b = num(b.get("in"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let out_a = num(a.get("out"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let start_b = num(b.get("start"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let start_a = num(a.get("start"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let in_a = num(a.get("in"), f64::NEG_INFINITY, f64::INFINITY, 0.0);
    let volume_rowne = match (a.get("volume"), b.get("volume")) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    let voice_rowne = match (a.get("voice"), b.get("voice")) {
        (Some(x), Some(y)) => x.rownosc(y),
        (None, None) => true,
        _ => false,
    };
    src_rowne
        && (in_b - out_a).abs() < 1e-3
        && ((start_b - start_a) - (out_a - in_a)).abs() < 1e-3
        && volume_rowne
        && voice_rowne
}

/// `afade(fi, fo, st, d)`.
pub(crate) fn afade(fi: f64, fo: f64, st: f64, d: f64) -> String {
    let mut out = Vec::new();
    if fi > 0.0 {
        out.push(format!("afade=t=in:st={}:d={}:curve=tri", f_liczba(st), f_liczba(fi)));
    }
    if fo > 0.0 {
        out.push(format!(
            "afade=t=out:st={}:d={}:curve=tri",
            f_liczba(st + d - fo),
            f_liczba(fo)
        ));
    }
    out.join(",")
}

/// `sciszanie_norm(raw)`.
pub(crate) fn sciszanie_norm(raw: Option<&Dane>) -> Option<Dane> {
    let raw = match raw {
        Some(Dane::Dict(m)) => Dane::Dict(m.clone()),
        _ => Dane::pusty(),
    };
    if raw.get("wlacz").is_some_and(|x| matches!(x, Dane::Bool(false))) {
        return None;
    }
    let db = num(raw.get("db"), SCISZANIE_ZAKRES.0, SCISZANIE_ZAKRES.1, SCISZANIE_DB);
    Some(Dane::slownik([("db", Dane::Float(zaokraglij(db, 1)))]))
}

/// `_rola_z_nazwy(m, path)`.
pub(crate) fn _rola_z_nazwy(m: &Dane, path: &Path) -> Option<&'static str> {
    let label = m
        .get("label")
        .filter(|x| x.prawda())
        .map(Dane::tekst)
        .unwrap_or_default();
    let nazwa = format!("{label} {}", rdzen_sciezki(path));
    let nazwa = system::py_strip(&nazwa);
    if RE_ROLA_EFEKT.is_match(nazwa) {
        return Some("efekt");
    }
    if nazwa_rodzica(path) == LEKTOR_DIR || RE_ROLA_MOWA.is_match(nazwa) {
        return Some("mowa");
    }
    if RE_ROLA_MUZYKA.is_match(nazwa) {
        return Some("muzyka");
    }
    None
}

/// `rola_audio(m, path, d)`.
pub(crate) fn rola_audio(m: &Dane, path: &Path, d: f64) -> String {
    if let Some(rola) = m.get("rola").and_then(Dane::as_str)
        && ROLE_AUDIO.contains(&rola)
    {
        return rola.to_owned();
    }
    if prawda_opcji(m.get("voice")) {
        return "mowa".to_owned();
    }
    if let Some(r) = _rola_z_nazwy(m, path) {
        return r.to_owned();
    }
    if media_kind(path) == Some("video") {
        return "mowa".to_owned();
    }
    if d >= MUZYKA_MIN {
        "muzyka".to_owned()
    } else {
        "efekt".to_owned()
    }
}

/// `rola_niepewna(m, path, d)`.
pub(crate) fn rola_niepewna(m: &Dane, path: &Path, d: f64) -> bool {
    let rola_w_zbiorze = m
        .get("rola")
        .and_then(Dane::as_str)
        .is_some_and(|r| ROLE_AUDIO.contains(&r));
    !rola_w_zbiorze
        && !prawda_opcji(m.get("voice"))
        && _rola_z_nazwy(m, path).is_none()
        && media_kind(path) != Some("video")
        && d >= MUZYKA_MIN
}

/// `vad_cmd(src, od, stt)`.
pub fn vad_cmd(src: &Path, od: f64, stt: &str) -> Vec<String> {
    vec![
        stt.to_owned(),
        tekst_sciezki(src),
        "--mowa".to_owned(),
        "-".to_owned(),
        "--od".to_owned(),
        py_g(od),
        "--do".to_owned(),
        py_g(od + ROLA_VAD_S),
    ]
}

/// `rola_z_vad(wynik)`; błąd, gdy `czesc` nie jest liczbą.
pub fn rola_z_vad(wynik: &Dane) -> Result<&'static str, Blad> {
    let czesc = wynik
        .get("czesc")
        .filter(|x| x.prawda())
        .map_or(Ok(0.0), float_z_dane)?;
    Ok(if czesc >= ROLA_VAD_MOWA { "mowa" } else { "muzyka" })
}

/// `klucz_cmd(src, ffmpeg)`.
pub fn klucz_cmd(src: &Path, ffmpeg: &str) -> Vec<String> {
    let n = zaokraglij_do_int(16000.0 * KLUCZ_KROK);
    let af = format!(
        "aformat=channel_layouts=stereo,aresample=16000,{SCISZANIE_KLUCZ},pan=mono|c0=0.5*c0+0.5*c1,asetnsamples=n={n}:p=0,\
astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,\
ametadata=print:key=lavfi.astats.Overall.RMS_level:file=-"
    );
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-map".to_owned(),
        "0:a:0".to_owned(),
        "-af".to_owned(),
        af,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

/// `klucz_z_wyjscia(tekst)`; błąd przy nieczytelnym poziomie.
pub fn klucz_z_wyjscia(tekst: &str) -> Result<Vec<i64>, Blad> {
    RE_RMS
        .captures_iter(tekst)
        .map(|m| {
            let v = m.get(1).map(|x| x.as_str()).unwrap_or("");
            if v.contains("inf") || v.contains("nan") {
                return Ok(KLUCZ_CISZA);
            }
            let x = parsuj_float(v)?;
            if x.is_infinite() {
                return Err(blad_wartosc("cannot convert float infinity to integer"));
            }
            Ok(KLUCZ_CISZA.max(x.round_ties_even() as i64))
        })
        .collect()
}

pub(crate) type PlanSciszania = (Vec<(i64, String)>, Vec<String>);

/// `sciszanie_graf(p, mowa_klipow)`.
pub(crate) fn sciszanie_graf(p: &Dane, mowa_klipow: bool) -> Option<PlanSciszania> {
    if !prawda_opcji(p.get("sciszanie")) {
        return None;
    }
    let mut role = Vec::new();
    for (k, m) in lista_albo_pusta(p.get("audio")).iter().enumerate() {
        let rola = m.get("rola").map(Dane::tekst).unwrap_or_else(|| "efekt".to_owned());
        role.push((k as i64, rola));
    }
    let mut mowa = Vec::new();
    if mowa_klipow {
        mowa.push("ac".to_owned());
    }
    for (k, r) in &role {
        if r == "mowa" {
            mowa.push(format!("m{k}"));
        }
    }
    let ma_muzyke = role.iter().any(|(_, r)| r == "muzyka");
    if !ma_muzyke || mowa.is_empty() {
        return None;
    }
    Some((role, mowa))
}

/// `normalize(project, resolve)`.
pub fn normalize(project: &Dane, resolve: &mut dyn FnMut(&str) -> Option<PathBuf>) -> Result<Dane, Blad> {
    normalize_z(project, resolve, false)
}

/// `normalize`, które z `calkowite` zostawia głośność, kadr i zaniki na granicy zakresu jako liczby całkowite.
pub(crate) fn normalize_z(
    project: &Dane,
    resolve: &mut dyn FnMut(&str) -> Option<PathBuf>,
    calkowite: bool,
) -> Result<Dane, Blad> {
    let typ = |v: Dane| {
        if calkowite {
            v
        } else {
            Dane::Float(float_or(Some(&v), 0.0))
        }
    };
    let w_zakresie =
        |v: Option<&Dane>, lo: i64, hi: i64, dom: Dane| typ(liczba_albo(v, &Dane::Int(lo), &Dane::Int(hi), &dom));
    if project.jako_dict().is_none() {
        return Err(blad_projekt("Projekt musi być obiektem JSON."));
    }
    let cv = slownik_albo_pusty(project.get("canvas"));
    let cv_d = Dane::Dict(cv);
    let fps = num(cv_d.get("fps"), 1.0, 60.0, 30.0) as i64;
    let w = _even(num(cv_d.get("w"), 16.0, 3840.0, 1920.0));
    let h = _even(num(cv_d.get("h"), 16.0, 3840.0, 1080.0));
    let (cw, ch) = kadr_eksportu(w, h);
    let fps_best = {
        let mut best = FPS_ALLOWED[0];
        let mut best_d = ((best as f64) - fps as f64).abs();
        for f in FPS_ALLOWED {
            let d = ((f as f64) - fps as f64).abs();
            if d < best_d {
                best = f;
                best_d = d;
            }
        }
        best
    };
    let canvas = Dane::slownik([("w", Dane::Int(cw)), ("h", Dane::Int(ch)), ("fps", Dane::Int(fps_best))]);
    let mut clips: Vec<Dane> = Vec::new();
    let wejscia = lista_albo_pusta(project.get("clips"));
    let pusty = Dane::pusty();
    for c in wejscia.iter().take(MAX_CLIPS + 1) {
        if clips.len() >= MAX_CLIPS {
            return Err(blad_projekt(format!("Najwyżej {MAX_CLIPS} klipów.")));
        }
        let c = if c.prawda() { c } else { &pusty };
        let src_dane = c.get("src").filter(|x| x.prawda());
        let src_txt = src_dane.map(Dane::tekst).unwrap_or_default();
        let path = resolve(&src_txt);
        let kind = path.as_deref().and_then(media_kind);
        if !matches!(kind, Some("video") | Some("image")) {
            let pokaz = c.get("src").map(Dane::tekst).unwrap_or_else(|| "None".to_owned());
            return Err(blad_projekt(format!(
                "Klip spoza katalogów floty albo nie wideo/obraz: {pokaz}"
            )));
        }
        let kind = kind.unwrap();
        let path = path.unwrap();
        let a = num(c.get("in"), 0.0, MAX_DURATION, 0.0);
        let b = num(c.get("out"), 0.0, MAX_DURATION, a + 3.0);
        if b - a < MIN_CLIP {
            return Err(blad_projekt(format!(
                "Klip krótszy niż klatka: {}",
                nazwa_sciezki(&path)
            )));
        }
        let speed = if kind == "image" {
            1.0
        } else {
            num(c.get("speed"), 0.25, 4.0, 1.0)
        };
        let fit = c
            .get("fit")
            .filter(|x| x.w_zbiorze(["cover", "blur"]))
            .and_then(Dane::as_str)
            .unwrap_or("contain");
        let mut klip = Dane::slownik([
            ("src", Dane::Path(path.clone())),
            ("kind", Dane::Str(kind.to_owned())),
            ("in", Dane::Float(a)),
            ("out", Dane::Float(b)),
            ("speed", Dane::Float(speed)),
            ("volume", w_zakresie(c.get("volume"), 0, 2, Dane::Int(1))),
            ("muted", Dane::Bool(prawda_opcji(c.get("muted")))),
            ("fit", Dane::Str(fit.to_owned())),
            ("fx", w_zakresie(c.get("fx"), 0, 1, Dane::Float(0.5))),
            ("fy", w_zakresie(c.get("fy"), 0, 1, Dane::Float(0.5))),
            ("zoom", w_zakresie(c.get("zoom"), 1, 3, Dane::Int(1))),
        ]);
        let (fi, fo) = zanik(c, (b - a) / speed);
        if fi.prawda() || fo.prawda() {
            klip.set("fade_in", typ(fi));
            klip.set("fade_out", typ(fo));
        }
        if let Some(tr) = c.get("transition").filter(|x| x.jako_dict().is_some())
            && let Some(typ) = tr.get("type").and_then(Dane::as_str)
            && PRZEJSCIA.contains(&typ)
        {
            klip.set(
                "transition",
                Dane::slownik([
                    ("type", Dane::Str(typ.to_owned())),
                    ("dur", Dane::Float(num(tr.get("dur"), 0.1, 3.0, PRZEJSCIE_D))),
                ]),
            );
        }
        if let Some(kol) = kolor_norm(c.get("color")) {
            klip.set("color", kol);
        }
        if kind == "video"
            && let Some(v) = c.get("voice").filter(|v| glos_norm(Some(v)).is_some())
        {
            klip.set("voice", v.clone());
        }
        clips.push(klip);
    }
    if clips.is_empty() {
        return Err(blad_projekt("Oś czasu jest pusta: dodaj co najmniej jeden klip."));
    }
    let total: f64 = clips
        .iter()
        .map(|c| {
            let o = float_or(c.get("out"), 0.0);
            let i = float_or(c.get("in"), 0.0);
            let sp = float_or(c.get("speed"), 1.0);
            (o - i) / sp
        })
        .sum();
    if total > MAX_DURATION {
        return Err(blad_projekt("Film dłuższy niż 3 godziny."));
    }
    let mut texts = Vec::new();
    for (i, t) in lista_albo_pusta(project.get("texts"))
        .into_iter()
        .take(MAX_TEXTS)
        .enumerate()
    {
        let t = if t.prawda() { t } else { pusty.clone() };
        let s = num(t.get("start"), 0.0, total, 0.0);
        let e = num(t.get("end"), 0.0, total, s);
        if e - s >= MIN_CLIP {
            let mut x = Dane::slownik([
                ("start", Dane::Float(s)),
                ("end", Dane::Float(e)),
                ("i", Dane::Int(i as i64)),
            ]);
            if let Some(kara) = karaoke_windows(&t, s, e) {
                x.set("kara", kara);
            }
            texts.push(x);
        }
    }
    let mut audio = Vec::new();
    for m in lista_albo_pusta(project.get("audio")).into_iter().take(MAX_AUDIO) {
        let m = if m.prawda() { m } else { pusty.clone() };
        let src_dane = m.get("src").filter(|x| x.prawda());
        let src_txt = src_dane.map(Dane::tekst).unwrap_or_default();
        let path = resolve(&src_txt);
        if path.is_none() || !matches!(path.as_deref().and_then(media_kind), Some("audio") | Some("video")) {
            let pokaz = m.get("src").map(Dane::tekst).unwrap_or_else(|| "None".to_owned());
            return Err(blad_projekt(format!("Ścieżka dźwięku spoza katalogów floty: {pokaz}")));
        }
        let path = path.unwrap();
        let a = num(m.get("in"), 0.0, MAX_DURATION, 0.0);
        let mut b = num(m.get("out"), 0.0, MAX_DURATION, a);
        let start = num(m.get("start"), 0.0, total, 0.0);
        b = b.min(a + (total - start));
        if b - a >= MIN_CLIP {
            let rola = rola_audio(&m, &path, b - a);
            let mut element = Dane::slownik([
                ("src", Dane::Path(path.clone())),
                ("in", Dane::Float(a)),
                ("out", Dane::Float(b)),
                ("start", Dane::Float(start)),
                ("volume", w_zakresie(m.get("volume"), 0, 2, Dane::Int(1))),
                ("rola", Dane::Str(rola)),
            ]);
            if let Some(v) = m.get("voice").filter(|v| glos_norm(Some(v)).is_some()) {
                element.set("voice", v.clone());
            }
            let (fi, fo) = zanik(&m, b - a);
            if fi.prawda() || fo.prawda() {
                element.set("fade_in", typ(fi));
                element.set("fade_out", typ(fo));
            }
            audio.push(element);
        }
    }
    let przejscia = przejscia_osi(&clips, fps_best);
    let typo = normalize_typo(project.get("typo"), total);
    let sciszanie = sciszanie_norm(project.get("sciszanie")).unwrap_or(Dane::Null);
    Ok(Dane::slownik([
        ("canvas", canvas),
        ("clips", Dane::List(clips)),
        ("texts", Dane::List(texts)),
        ("audio", Dane::List(audio)),
        ("duration", Dane::Float(total)),
        (
            "przejscia",
            Dane::List(przejscia.into_iter().map(|x| x.unwrap_or(Dane::Null)).collect()),
        ),
        ("typo", typo),
        ("sciszanie", sciszanie),
    ]))
}

/// `glos_norm(raw)`.
pub(crate) fn glos_norm(raw: Option<&Dane>) -> Option<String> {
    let s = raw?.as_str()?;
    if GLOS.contains(&s) { Some(s.to_owned()) } else { None }
}

/// `normalize_typo(raw, total)`.
pub(crate) fn normalize_typo(raw: Option<&Dane>, total: f64) -> Dane {
    let raw = match raw {
        Some(Dane::Dict(m)) => Dane::Dict(m.clone()),
        _ => Dane::pusty(),
    };
    let motyw = raw
        .get("motyw")
        .and_then(Dane::as_str)
        .filter(|x| TYPO_MOTYWY.contains(x))
        .unwrap_or("czysty");
    let mut out = IndexMap::new();
    out.insert("motyw".to_owned(), Dane::Str(motyw.to_owned()));
    out.insert("bloki".to_owned(), Dane::List(Vec::new()));
    if let Some(akcent) = raw.get("akcent").and_then(Dane::as_str)
        && RE_HEX.is_match(akcent)
    {
        out.insert("akcent".to_owned(), Dane::Str(akcent.to_owned()));
    }
    if let Some(Dane::List(paleta)) = raw.get("paleta") {
        let mut kolory: Vec<Dane> = Vec::new();
        for x in paleta {
            if let Some(s) = x.as_str()
                && RE_HEX.is_match(s)
            {
                kolory.push(Dane::Str(s.to_uppercase()));
                if kolory.len() == 4 {
                    break;
                }
            }
        }
        if !kolory.is_empty() {
            out.insert("paleta".to_owned(), Dane::List(kolory));
        }
    }
    if raw.get("odstep").is_some_and(|x| x.rowny_str("tusz")) {
        out.insert("odstep".to_owned(), Dane::Str("tusz".to_owned()));
    }
    if let Some(k) = raw.get("kamera").filter(|x| x.jako_dict().is_some()) {
        let styl = k
            .get("styl")
            .and_then(Dane::as_str)
            .filter(|x| TYPO_KAMERY.contains(x))
            .unwrap_or("brak");
        let ostrosc = k
            .get("ostrosc")
            .and_then(Dane::as_str)
            .filter(|x| TYPO_OSTROSC.contains(x))
            .unwrap_or("napis");
        out.insert(
            "kamera".to_owned(),
            Dane::slownik([
                ("styl", Dane::Str(styl.to_owned())),
                (
                    "przyslona",
                    zaokraglij_dane(
                        &liczba_dane(k.get("przyslona"), &Dane::Int(0), &Dane::Int(1), &Dane::Float(0.5)),
                        3,
                    ),
                ),
                ("ostrosc", Dane::Str(ostrosc.to_owned())),
            ]),
        );
    }
    let bloki_we = match raw.get("bloki") {
        Some(Dane::List(l)) => l.clone(),
        _ => Vec::new(),
    };
    let mut bloki = Vec::new();
    for b in bloki_we.iter().take(MAX_TYPO) {
        let Some(bd) = b.jako_dict() else {
            continue;
        };
        let Some(Dane::List(slowa_we)) = bd.get("slowa") else {
            continue;
        };
        let s_d = liczba_dane(bd.get("start"), &Dane::Int(0), &Dane::Float(total), &Dane::Int(0));
        let e_d = liczba_dane(bd.get("end"), &Dane::Int(0), &Dane::Float(total), &s_d);
        let s = float_or(Some(&s_d), 0.0);
        let e = float_or(Some(&e_d), 0.0);
        if e - s < MIN_CLIP {
            continue;
        }
        let rozp = odejmij_dane(&e_d, &s_d);
        let mut slowa: Vec<Dane> = Vec::new();
        for w in slowa_we.iter().take(MAX_TYPO_WORDS) {
            let Some(wd) = w.jako_dict() else {
                continue;
            };
            let tekst_we = wd
                .get("tekst")
                .filter(|x| x.prawda())
                .map(Dane::tekst)
                .unwrap_or_default();
            let tekst = system::py_strip(&tekst_we).to_owned();
            if tekst.is_empty() {
                continue;
            }
            let t_d = liczba_dane(wd.get("t"), &Dane::Int(0), &rozp, &Dane::Int(0));
            let k_d = liczba_dane(wd.get("k"), &t_d, &rozp, &t_d);
            let mut x = IndexMap::new();
            x.insert("t".to_owned(), zaokraglij_dane(&t_d, 3));
            x.insert("k".to_owned(), zaokraglij_dane(&k_d, 3));
            x.insert("tekst".to_owned(), Dane::Str(tekst.chars().take(40).collect()));
            x.insert("waga".to_owned(), Dane::Int(num(wd.get("waga"), 0.0, 3.0, 1.0) as i64));
            x.insert(
                "linia".to_owned(),
                Dane::Int(num(wd.get("linia"), 0.0, MAX_TYPO_WORDS as f64, slowa.len() as f64) as i64),
            );
            if let Some(g) = wd.get("glebia")
                && (g.rownosc(&Dane::Int(-1)) || g.rownosc(&Dane::Int(1)))
            {
                x.insert("glebia".to_owned(), g.clone());
            }
            if let Some(kolor) = wd.get("kolor").and_then(Dane::as_str)
                && RE_HEX.is_match(kolor)
            {
                x.insert("kolor".to_owned(), Dane::Str(kolor.to_owned()));
            }
            if let Some(kroj) = wd.get("kroj").and_then(Dane::as_str)
                && TYPO_KROJE.contains(&kroj)
            {
                x.insert("kroj".to_owned(), Dane::Str(kroj.to_owned()));
            }
            if let Some(styl) = wd.get("styl").and_then(Dane::as_str)
                && TYPO_STYLE.contains(&styl)
            {
                x.insert("styl".to_owned(), Dane::Str(styl.to_owned()));
            }
            if wd.get("plyta").is_some_and(|x| matches!(x, Dane::Bool(true))) {
                x.insert("plyta".to_owned(), Dane::Bool(true));
            }
            if let Some(wejscie) = wd.get("wejscie").and_then(Dane::as_str)
                && TYPO_WEJSCIA.contains(&wejscie)
            {
                x.insert("wejscie".to_owned(), Dane::Str(wejscie.to_owned()));
            }
            if let Some(wielkie) = wd.get("wielkie")
                && matches!(wielkie, Dane::Bool(_))
            {
                x.insert("wielkie".to_owned(), wielkie.clone());
            }
            if let Some(skala) = wd.get("skala").filter(|x| !matches!(x, Dane::Null)) {
                x.insert(
                    "skala".to_owned(),
                    zaokraglij_dane(
                        &liczba_dane(Some(skala), &Dane::Float(0.3), &Dane::Int(3), &Dane::Int(1)),
                        3,
                    ),
                );
            }
            if let Some(z) = wd.get("z").filter(|x| !matches!(x, Dane::Null)) {
                x.insert(
                    "z".to_owned(),
                    zaokraglij_dane(
                        &liczba_dane(Some(z), &Dane::Float(0.3), &Dane::Int(3), &Dane::Int(1)),
                        3,
                    ),
                );
            }
            slowa.push(Dane::Dict(x));
        }
        if slowa.is_empty() {
            continue;
        }
        let id_we = bd.get("id").filter(|x| x.prawda()).map(Dane::tekst);
        let id = match id_we {
            Some(id) => id.chars().take(32).collect::<String>(),
            None => format!("b{}", bloki.len()),
        };
        let uklad = bd
            .get("uklad")
            .and_then(Dane::as_str)
            .filter(|x| TYPO_UKLADY.contains(x))
            .unwrap_or("kolumna");
        let mut nb = IndexMap::new();
        nb.insert("id".to_owned(), Dane::Str(id));
        nb.insert("start".to_owned(), zaokraglij_dane(&s_d, 3));
        nb.insert("end".to_owned(), zaokraglij_dane(&e_d, 3));
        nb.insert("uklad".to_owned(), Dane::Str(uklad.to_owned()));
        nb.insert(
            "x".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("x"), &Dane::Int(0), &Dane::Int(1), &Dane::Float(0.5)),
                4,
            ),
        );
        nb.insert(
            "y".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("y"), &Dane::Int(0), &Dane::Int(1), &Dane::Float(0.3)),
                4,
            ),
        );
        nb.insert(
            "w".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("w"), &Dane::Float(0.15), &Dane::Int(1), &Dane::Float(0.62)),
                4,
            ),
        );
        nb.insert(
            "rot".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("rot"), &Dane::Int(-45), &Dane::Int(45), &Dane::Int(0)),
                2,
            ),
        );
        nb.insert(
            "tilt".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("tilt"), &Dane::Int(-45), &Dane::Int(45), &Dane::Int(0)),
                2,
            ),
        );
        nb.insert(
            "rozmiar".to_owned(),
            zaokraglij_dane(
                &liczba_dane(bd.get("rozmiar"), &Dane::Float(0.3), &Dane::Int(3), &Dane::Int(1)),
                3,
            ),
        );
        nb.insert(
            "warstwa".to_owned(),
            Dane::Str(if bd.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
                "tyl".to_owned()
            } else {
                "przod".to_owned()
            }),
        );
        nb.insert("slowa".to_owned(), Dane::List(slowa.clone()));
        for (k, ok) in [
            ("wejscie", TYPO_WEJSCIA.as_slice()),
            ("wyjscie", TYPO_WYJSCIA.as_slice()),
        ] {
            if let Some(v) = bd.get(k).and_then(Dane::as_str)
                && ok.contains(&v)
            {
                nb.insert(k.to_owned(), Dane::Str(v.to_owned()));
            }
        }
        if let Some(z) = bd.get("z").filter(|x| !matches!(x, Dane::Null)) {
            nb.insert(
                "z".to_owned(),
                zaokraglij_dane(
                    &liczba_dane(Some(z), &Dane::Float(0.3), &Dane::Int(3), &Dane::Int(1)),
                    3,
                ),
            );
        }
        if let Some(ruch) = kamera_ruch_norm(bd.get("kamera"), slowa.len()) {
            nb.insert("kamera".to_owned(), ruch);
        }
        if let Some(efekt) = efekt_norm(bd.get("efekt")) {
            nb.insert("efekt".to_owned(), efekt);
        }
        bloki.push(Dane::Dict(nb));
    }
    bloki.sort_by(|a, b| {
        let x = float_or(a.get("start"), 0.0);
        let y = float_or(b.get("start"), 0.0);
        x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal)
    });
    out.insert("bloki".to_owned(), Dane::List(bloki));
    Dane::Dict(out)
}

/// `efekt_norm(raw)`.
pub(crate) fn efekt_norm(raw: Option<&Dane>) -> Option<Dane> {
    let raw = raw?;
    let rd = raw.jako_dict()?;
    let rodzaj = rd.get("rodzaj").and_then(Dane::as_str)?;
    if !TYPO_EFEKTY.contains(&rodzaj) {
        return None;
    }
    let pier = rodzaj == "pierscien";
    let kierunek = rd
        .get("kierunek")
        .and_then(Dane::as_str)
        .filter(|x| EFEKT_KIERUNKI.contains(x))
        .unwrap_or(if pier { "lewo" } else { "prawo" });
    let mut e = IndexMap::new();
    e.insert("rodzaj".to_owned(), Dane::Str(rodzaj.to_owned()));
    e.insert("kierunek".to_owned(), Dane::Str(kierunek.to_owned()));
    if pier {
        let (lo, dom, hi) = EFEKT_PREDKOSC;
        e.insert(
            "predkosc".to_owned(),
            zaokraglij_dane(
                &liczba_dane(
                    bez_bool(rd.get("predkosc")),
                    &Dane::Int(lo as i64),
                    &Dane::Int(hi as i64),
                    &Dane::Int(dom as i64),
                ),
                2,
            ),
        );
        let (n, dom) = EFEKT_NACHYLENIE;
        e.insert(
            "nachylenie".to_owned(),
            zaokraglij_dane(
                &liczba_dane(
                    bez_bool(rd.get("nachylenie")),
                    &Dane::Int(-(n as i64)),
                    &Dane::Int(n as i64),
                    &Dane::Int(dom as i64),
                ),
                2,
            ),
        );
        if rd.get("powtorz").is_some_and(|x| matches!(x, Dane::Bool(false))) {
            e.insert("powtorz".to_owned(), Dane::Bool(false));
        }
    } else {
        let kolejnosc = rd
            .get("kolejnosc")
            .and_then(Dane::as_str)
            .filter(|x| EFEKT_KOLEJNOSC.contains(x))
            .unwrap_or("za-przod");
        e.insert("kolejnosc".to_owned(), Dane::Str(kolejnosc.to_owned()));
    }
    let mut sledz = Vec::new();
    if let Some(lista) = rd.get("sledz").and_then(Dane::as_lista) {
        for q in lista {
            let Some(q) = q.jako_lista() else {
                continue;
            };
            if q.len() != 3 || !q.iter().all(|x| liczba(Some(x))) {
                continue;
            }
            sledz.push(vec![
                zaokraglij_dane(
                    &liczba_dane(q.first(), &Dane::Int(0), &Dane::Int(MAX_DURATION as i64), &Dane::Int(0)),
                    3,
                ),
                zaokraglij_dane(&liczba_dane(q.get(1), &Dane::Int(-1), &Dane::Int(1), &Dane::Int(0)), 4),
                zaokraglij_dane(&liczba_dane(q.get(2), &Dane::Int(-1), &Dane::Int(1), &Dane::Int(0)), 4),
            ]);
        }
    }
    if !sledz.is_empty() {
        sledz.sort_by(|a, b| {
            float_or(a.first(), 0.0)
                .partial_cmp(&float_or(b.first(), 0.0))
                .unwrap_or(std::cmp::Ordering::Equal)
        });
        sledz.truncate(EFEKT_SLEDZ);
        e.insert(
            "sledz".to_owned(),
            Dane::List(sledz.into_iter().map(Dane::List).collect()),
        );
    }
    Some(Dane::Dict(e))
}

/// `typo_warstwy(b)`.
pub(crate) fn typo_warstwy(b: &Dane) -> Vec<&'static str> {
    if let Some(ef) = b.get("efekt").filter(|x| x.jako_dict().is_some())
        && ef
            .get("rodzaj")
            .and_then(Dane::as_str)
            .is_some_and(|x| TYPO_EFEKTY.contains(&x))
    {
        return vec!["tyl", "przod"];
    }
    let blok = if b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
        "tyl"
    } else {
        "przod"
    };
    let mut ws: HashSet<&'static str> = HashSet::new();
    for w in lista_albo_pusta(b.get("slowa")) {
        if liczba(w.get("z")) {
            let z = float_or(w.get("z"), 1.0).clamp(0.3, 3.0);
            ws.insert(if z > 1.0 { "tyl" } else { "przod" });
        } else {
            ws.insert(blok);
        }
    }
    ["tyl", "przod"].into_iter().filter(|k| ws.contains(k)).collect()
}

/// `kamera_ruch_norm(raw, n_slow)`.
pub(crate) fn kamera_ruch_norm(raw: Option<&Dane>, n_slow: usize) -> Option<Dane> {
    let raw = raw?;
    let rd = raw.jako_dict()?;
    let ruch = rd.get("ruch").and_then(Dane::as_str)?;
    if !TYPO_RUCHY.contains(&ruch) {
        return None;
    }
    let mut r = IndexMap::new();
    r.insert("ruch".to_owned(), Dane::Str(ruch.to_owned()));
    if ruch == "brak" {
        return Some(Dane::Dict(r));
    }
    r.insert(
        "sila".to_owned(),
        zaokraglij_dane(
            &liczba_dane(rd.get("sila"), &Dane::Float(0.05), &Dane::Int(1), &Dane::Float(0.5)),
            3,
        ),
    );
    let krzywa = rd
        .get("krzywa")
        .and_then(Dane::as_str)
        .filter(|x| TYPO_KRZYWE.contains(x))
        .unwrap_or("plynnie");
    r.insert("krzywa".to_owned(), Dane::Str(krzywa.to_owned()));
    if ruch == "przesuniecie" {
        let kierunek = rd
            .get("kierunek")
            .and_then(Dane::as_str)
            .filter(|x| TYPO_KIERUNKI.contains(x))
            .unwrap_or("prawo");
        r.insert("kierunek".to_owned(), Dane::Str(kierunek.to_owned()));
    }
    if let Some(Dane::Int(slowo)) = rd.get("slowo")
        && *slowo >= 0
        && (*slowo as usize) < n_slow
    {
        r.insert("slowo".to_owned(), Dane::Int(*slowo));
    }
    Some(Dane::Dict(r))
}

/// `kamera_z(b)`.
pub(crate) fn kamera_z(b: &Dane) -> f64 {
    if let Some(z) = b.get("z")
        && matches!(z, Dane::Int(_) | Dane::Float(_))
    {
        return float_or(Some(z), 1.0);
    }
    if b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
        KAMERA_Z[1].1
    } else {
        KAMERA_Z[0].1
    }
}

/// `kamera_auto(b, styl, stan)`.
pub(crate) fn kamera_auto(b: &Dane, styl: &str, stan: &mut Dane) -> Option<Dane> {
    let start = float_or(b.get("start"), 0.0);
    let end = float_or(b.get("end"), 0.0);
    if end - start < KAMERA_MIN_BLOK {
        return None;
    }
    let sila = if styl == "dynamiczna" {
        KAMERA_SILA[1].1
    } else {
        KAMERA_SILA[0].1
    };
    let hit = lista_albo_pusta(b.get("slowa"))
        .iter()
        .position(|w| w.get("waga").is_some_and(|x| x.rownosc(&Dane::Int(3))));
    if b.get("warstwa").is_some_and(|x| x.rowny_str("tyl")) {
        return Some(Dane::slownik([
            ("ruch", Dane::Str("najazd".to_owned())),
            ("sila", Dane::Float(sila)),
            ("krzywa", Dane::Str("plynnie".to_owned())),
        ]));
    }
    let wcisnieta = stan.get("wcisnieta").is_some_and(Dane::prawda);
    if wcisnieta {
        let od = float_or(stan.get("od"), 0.0);
        if styl == "dynamiczna" || start - od >= KAMERA_TRZYMAJ {
            return Some(Dane::slownik([
                ("ruch", Dane::Str("odjazd".to_owned())),
                ("sila", Dane::Float(sila)),
                ("krzywa", Dane::Str("plynnie".to_owned())),
            ]));
        }
        return None;
    }
    if let Some(hit) = hit {
        if styl == "dynamiczna" {
            return Some(Dane::slownik([
                ("ruch", Dane::Str("najazd".to_owned())),
                ("sila", Dane::Float(sila)),
                ("krzywa", Dane::Str("uderzenie".to_owned())),
                ("slowo", Dane::Int(hit as i64)),
            ]));
        }
        return Some(Dane::slownik([
            ("ruch", Dane::Str("najazd".to_owned())),
            ("sila", Dane::Float(sila)),
            ("krzywa", Dane::Str("plynnie".to_owned())),
        ]));
    }
    let spokoj = int_or(stan.get("spokoj"), 0) + 1;
    stan.set("spokoj", Dane::Int(spokoj));
    if styl == "dynamiczna" || spokoj.rem_euclid(3) == 0 {
        let x = float_or(b.get("x"), 0.5);
        return Some(Dane::slownik([
            ("ruch", Dane::Str("przesuniecie".to_owned())),
            ("sila", Dane::Float(sila)),
            ("krzywa", Dane::Str("plynnie".to_owned())),
            (
                "kierunek",
                Dane::Str(if x >= 0.5 { "prawo" } else { "lewo" }.to_owned()),
            ),
        ]));
    }
    None
}

/// `kamera_ruchy(typo)`.
pub(crate) fn kamera_ruchy(typo: &Dane) -> Vec<(Dane, Dane)> {
    let styl = typo
        .get("kamera")
        .and_then(Dane::as_dict)
        .and_then(|k| k.get("styl"))
        .and_then(Dane::as_str);
    let mut out = Vec::new();
    let mut stan = Dane::slownik([
        ("wcisnieta", Dane::Bool(false)),
        ("od", Dane::Float(0.0)),
        ("spokoj", Dane::Int(0)),
    ]);
    let mut bloki = lista_albo_pusta(typo.get("bloki"));
    bloki.sort_by(|a, b| {
        float_or(a.get("start"), 0.0)
            .partial_cmp(&float_or(b.get("start"), 0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    for b in bloki {
        let r = if b.get("kamera").is_none_or(|x| matches!(x, Dane::Null)) {
            match styl {
                Some(s) if TYPO_KAMERY.contains(&s) && s != "brak" => kamera_auto(&b, s, &mut stan),
                _ => None,
            }
        } else {
            b.get("kamera").cloned()
        };
        let Some(r) = r else {
            continue;
        };
        if !r.prawda() || r.get("ruch").is_some_and(|x| x.rowny_str("brak")) {
            continue;
        }
        out.push((b.clone(), r.clone()));
        let ruch = r.get("ruch").and_then(Dane::as_str).unwrap_or("");
        let wcisnieta = stan.get("wcisnieta").is_some_and(Dane::prawda);
        if ruch == "najazd" && !wcisnieta {
            stan.set("od", Dane::Float(float_or(b.get("start"), 0.0)));
        }
        let nowa = ruch == "najazd" || (wcisnieta && ruch == "przesuniecie");
        stan.set("wcisnieta", Dane::Bool(nowa));
    }
    out
}

/// `kamera_stan(odc, t)`.
pub(crate) fn kamera_stan(odc: &[Dane], t: f64) -> (f64, f64, f64) {
    let mut stan = (0.0, 0.0, 0.0);
    for o in odc {
        let a = float_or(o.get("a"), 0.0);
        if t < a {
            break;
        }
        let b = float_or(o.get("b"), 0.0);
        let c = float_or(o.get("c"), 0.0);
        let p = if b <= a { 1.0 } else { (t.min(c) - a) / (b - a) };
        let e = kamera_krzywa(o.get("krzywa").and_then(Dane::as_str).unwrap_or("plynnie"), p);
        let s0 = triple(o.get("s0"));
        let s1 = triple(o.get("s1"));
        stan = (
            s0.0 + (s1.0 - s0.0) * e,
            s0.1 + (s1.1 - s0.1) * e,
            s0.2 + (s1.2 - s0.2) * e,
        );
    }
    stan
}

fn triple(v: Option<&Dane>) -> (f64, f64, f64) {
    let Some(lista) = v.and_then(Dane::as_lista) else {
        return (0.0, 0.0, 0.0);
    };
    (
        float_or(lista.first(), 0.0),
        float_or(lista.get(1), 0.0),
        float_or(lista.get(2), 0.0),
    )
}

/// `kamera_odcinki(typo)`.
pub(crate) fn kamera_odcinki(typo: &Dane) -> Vec<Dane> {
    let mut odc: Vec<Dane> = Vec::new();
    for (b, r) in kamera_ruchy(typo) {
        let mut a = float_or(b.get("start"), 0.0);
        if let Some(Dane::Int(slowo)) = r.get("slowo") {
            let slowa = lista_albo_pusta(b.get("slowa"));
            if *slowo >= 0 && (*slowo as usize) < slowa.len() {
                let t = slowa[*slowo as usize]
                    .get("t")
                    .filter(|x| x.prawda())
                    .map(|x| float_or(Some(x), 0.0))
                    .unwrap_or(0.0);
                a += 0.0f64.max(t - TYPO_LEAD);
            }
        }
        if let Some(ostatni) = odc.last() {
            a = a.max(float_or(ostatni.get("a"), 0.0));
        }
        let krzywa = r.get("krzywa").and_then(Dane::as_str).unwrap_or("plynnie");
        let mut koniec = if krzywa == "uderzenie" {
            (a + KAMERA_UDERZENIE).min(float_or(b.get("end"), 0.0))
        } else {
            float_or(b.get("end"), 0.0)
        };
        koniec = koniec.max(a + 0.1);
        if let Some(ostatni) = odc.last_mut() {
            let b_ost = float_or(ostatni.get("b"), 0.0);
            ostatni.set("c", Dane::Float(b_ost.min(a)));
        }
        let (mut z0, mut x0, mut y0) = kamera_stan(&odc, a);
        let sila = float_or(r.get("sila"), 0.5);
        let dz = 0.04 + 0.12 * sila;
        let dp = 0.015 + 0.05 * sila;
        let (z1, x1, y1);
        let ruch = r.get("ruch").and_then(Dane::as_str).unwrap_or("");
        if ruch == "najazd" {
            let z1v = KAMERA_ZMAX
                .min(z0 + dz)
                .min(z0.max(kamera_z(&b) * (1.0 - 1.0 / KAMERA_SKALA)));
            let x1v = x0 + (float_or(b.get("x"), 0.5) - 0.5) * dz * 0.5;
            let y1v = y0 + (float_or(b.get("y"), 0.5) - 0.5) * dz * 0.5;
            z1 = z1v;
            x1 = x1v;
            y1 = y1v;
        } else if ruch == "odjazd" {
            if z0 < dz / 2.0 {
                z0 = KAMERA_ZMAX.min(z0 + dz);
            }
            z1 = 0.0;
            x1 = 0.0;
            y1 = 0.0;
        } else {
            let k = r.get("kierunek").and_then(Dane::as_str).unwrap_or("prawo");
            let x1v = if k == "lewo" || k == "prawo" {
                if k == "prawo" { dp } else { -dp }
            } else {
                x0
            };
            let y1v = if k == "gora" || k == "dol" {
                if k == "dol" { dp } else { -dp }
            } else {
                y0
            };
            let z1v = z0.max(2.0 * x1v.abs() + 0.01).max(2.0 * y1v.abs() + 0.01);
            let z1v = z1v.min(KAMERA_ZMAX);
            z1 = z1v;
            x1 = x1v;
            y1 = y1v;
        }
        let x1 = x1.clamp(-z1 / 2.0, z1 / 2.0);
        let y1 = y1.clamp(-z1 / 2.0, z1 / 2.0);
        x0 = x0.clamp(-z0 / 2.0, z0 / 2.0);
        y0 = y0.clamp(-z0 / 2.0, z0 / 2.0);
        odc.push(Dane::slownik([
            ("a", Dane::Float(zaokraglij(a, 4))),
            ("b", Dane::Float(zaokraglij(koniec, 4))),
            ("c", Dane::Float(zaokraglij(koniec, 4))),
            ("krzywa", Dane::Str(krzywa.to_owned())),
            (
                "s0",
                Dane::Tuple(vec![
                    Dane::Float(zaokraglij(z0, 5)),
                    Dane::Float(zaokraglij(x0, 5)),
                    Dane::Float(zaokraglij(y0, 5)),
                ]),
            ),
            (
                "s1",
                Dane::Tuple(vec![
                    Dane::Float(zaokraglij(z1, 5)),
                    Dane::Float(zaokraglij(x1, 5)),
                    Dane::Float(zaokraglij(y1, 5)),
                ]),
            ),
        ]));
    }
    odc
}

/// `_kamera_suma(odc, wsp, F)`.
pub(crate) fn _kamera_suma(odc: &[Dane], wsp: (f64, f64, f64), f: f64) -> String {
    let lin = |s: (f64, f64, f64)| wsp.0 * s.0 + wsp.1 * s.1 + wsp.2 * s.2;
    let mut czesci: Vec<String> = Vec::new();
    let mut przed = 0.0;
    for o in odc {
        let a = float_or(o.get("a"), 0.0);
        let b = float_or(o.get("b"), 0.0);
        let c = float_or(o.get("c"), 0.0);
        let s0 = triple(o.get("s0"));
        let s1 = triple(o.get("s1"));
        let aa = a * f - 0.5;
        let skok = lin(s0) - przed;
        if skok.abs() > 1e-6 {
            czesci.push(format!("{skok:.6}*gte(in,{aa:.3})"));
        }
        let d = lin(s1) - lin(s0);
        if b > a && d.abs() > 1e-6 {
            let p = format!("clip((min(in,{:.3})-{aa:.3})/{:.3},0,1)", c * f - 0.5, (b - a) * f);
            let e = if o.get("krzywa").and_then(Dane::as_str) == Some("uderzenie") {
                format!("(st(0,1-{p});1-ld(0)*ld(0)*ld(0))")
            } else {
                format!("(st(0,{p});ld(0)*ld(0)*(3-2*ld(0)))")
            };
            czesci.push(format!("{d:.6}*{e}"));
        }
        let p = if b <= a { 1.0 } else { (c - a) / (b - a) };
        przed = lin(s0) + d * kamera_krzywa(o.get("krzywa").and_then(Dane::as_str).unwrap_or("plynnie"), p);
    }
    if czesci.is_empty() {
        "0".to_owned()
    } else {
        czesci.join("+")
    }
}

/// `kamera_filter(typo, F)`.
pub(crate) fn kamera_filter(typo: &Dane, f: f64) -> String {
    let odc = kamera_odcinki(typo);
    if odc.is_empty() {
        return String::new();
    }
    let mut okna: Vec<(f64, f64)> = Vec::new();
    let mut od: Option<f64> = None;
    for (i, o) in odc.iter().enumerate() {
        let a = float_or(o.get("a"), 0.0);
        let c = float_or(o.get("c"), 0.0);
        od = Some(od.unwrap_or(a));
        let nast = odc.get(i + 1).map(|x| float_or(x.get("a"), 0.0));
        let (z, x, y) = kamera_stan(&odc, c);
        let stoi = z.abs().max(x.abs()).max(y.abs()) < 1e-5;
        if stoi && (nast.is_none() || nast.is_some_and(|n| n > c)) {
            okna.push((od.unwrap(), c));
            od = None;
        }
    }
    if let Some(od) = od {
        okna.push((od, MAX_DURATION));
    }
    let xl = _kamera_suma(&odc, (0.5, 1.0, 0.0), f);
    let xp = _kamera_suma(&odc, (-0.5, 1.0, 0.0), f);
    let yg = _kamera_suma(&odc, (0.5, 0.0, 1.0), f);
    let yd = _kamera_suma(&odc, (-0.5, 0.0, 1.0), f);
    let enable = okna
        .iter()
        .map(|(a, b)| {
            format!(
                "between(t,{},{})",
                f_liczba(0.0f64.max(a - 1.0 / f)),
                f_liczba(b + 1.0 / f)
            )
        })
        .collect::<Vec<_>>()
        .join("+");
    format!(
        "perspective=x0='W*({xl})':y0='H*({yg})':x1='W*(1+{xp})':y1='H*({yg})':x2='W*({xl})':y2='H*(1+{yd})':\
x3='W*(1+{xp})':y3='H*(1+{yd})':interpolation=linear:eval=frame:enable='{enable}'"
    )
}

/// `plik_listy(p)`: wpis `file …` listy demuxera concat.
pub(crate) fn plik_listy(p: &Path) -> String {
    format!("file '{}'", tekst_sciezki(p).replace('\'', "'\\''"))
}

/// `typo_concat(segments, blank, dest)`.
pub fn typo_concat(segments: &[(f64, Option<PathBuf>)], blank: &Path, dest: &Path) -> Result<Option<PathBuf>, Blad> {
    if !segments.iter().any(|(_, png)| png.is_some()) {
        return Ok(None);
    }
    let mut linie = vec!["ffconcat version 1.0".to_owned()];
    for (dur, png) in segments {
        if *dur >= 0.0005 {
            linie.push(plik_listy(png.as_deref().unwrap_or(blank)));
            linie.push(format!("duration {dur:.4}"));
        }
    }
    linie.push(plik_listy(blank));
    let mut tekst = linie.join("\n");
    tekst.push('\n');
    fs::write(dest, tekst.as_bytes()).map_err(|e| Blad::systemu(e, dest))?;
    Ok(Some(dest.to_path_buf()))
}

/// `layout_clips(clips)`.
pub(crate) fn layout_clips(clips: &[Dane]) -> Vec<(Dane, f64, f64)> {
    let mut out = Vec::new();
    let mut t = 0.0;
    for c in clips {
        let out_c = float_or(c.get("out"), 0.0);
        let in_c = float_or(c.get("in"), 0.0);
        let sp = c
            .get("speed")
            .filter(|x| x.prawda())
            .map(|x| float_or(Some(x), 1.0))
            .unwrap_or(1.0);
        let d = (out_c - in_c) / sp;
        out.push((c.clone(), t, t + d));
        t += d;
    }
    out
}

/// `przejscia_osi(clips, fps)`.
pub(crate) fn przejscia_osi(clips: &[Dane], fps: i64) -> Vec<Option<Dane>> {
    let dl = |x: &Dane| -> f64 {
        let out = float_or(x.get("out"), 0.0);
        let in_ = float_or(x.get("in"), 0.0);
        let sp = x
            .get("speed")
            .filter(|v| v.prawda())
            .map(|v| float_or(Some(v), 1.0))
            .unwrap_or(1.0);
        (out - in_) / sp
    };
    let mut out = Vec::new();
    for (i, c) in clips.iter().enumerate() {
        let tr = c.get("transition");
        let nast = clips.get(i + 1);
        let typ = tr
            .and_then(|t| t.get("type"))
            .and_then(Dane::as_str)
            .filter(|t| PRZEJSCIA.contains(t));
        if nast.is_none() || tr.is_none() || typ.is_none() {
            out.push(None);
            continue;
        }
        let n = nast.unwrap();
        let cap = 2.0 * ((dl(c).min(dl(n)) * fps as f64 / 2.0 + 1e-6).floor());
        let dur = num(tr.and_then(|t| t.get("dur")), 0.1, 3.0, PRZEJSCIE_D);
        let k = (2.0 * (dur * fps as f64 / 2.0 + 0.5).floor()).min(cap);
        if k >= 2.0 {
            out.push(Some(Dane::slownik([
                ("type", Dane::Str(typ.unwrap().to_owned())),
                ("d", Dane::Float(k / fps as f64)),
            ])));
        } else {
            out.push(None);
        }
    }
    out
}

/// `przypiete(m, l0, l1, ids0, uzyte)`.
pub(crate) fn przypiete(
    m: &Dane,
    l0: &[(Dane, f64, f64)],
    l1: &[(Dane, f64, f64)],
    ids0: &[Dane],
    uzyte: &mut HashSet<String>,
) -> Vec<Dane> {
    let s0 = float_or(m.get("start"), 0.0);
    let i0 = float_or(m.get("in"), 0.0);
    let e0 = s0 + float_or(m.get("out"), 0.0) - i0;
    let mut kaw: Vec<[f64; 3]> = Vec::new();
    for (c0, a0, b0) in l0 {
        let x = a0.max(s0);
        let y = b0.min(e0);
        if y - x < 1e-6 {
            continue;
        }
        let sp0 = c0
            .get("speed")
            .filter(|v| v.prawda())
            .map(|v| float_or(Some(v), 1.0))
            .unwrap_or(1.0);
        let in0 = float_or(c0.get("in"), 0.0);
        let u0 = in0 + (x - a0) * sp0;
        let u1 = in0 + (y - a0) * sp0;
        for (c1, a1, _b1) in l1 {
            let to_samo_src = match (c1.get("src"), c0.get("src")) {
                (Some(a), Some(b)) => a.rownosc(b),
                (None, None) => true,
                _ => false,
            };
            let id_c1 = c1.get("id");
            let id_c0 = c0.get("id");
            let ten_sam = opcje_rowne(id_c1, id_c0);
            let id_nowe = !id_c1.is_some_and(|id| ids0.iter().any(|x| x.rownosc(id)));
            if !to_samo_src || !(ten_sam || id_nowe) {
                continue;
            }
            let in1 = float_or(c1.get("in"), 0.0);
            let out1 = float_or(c1.get("out"), 0.0);
            let sp1 = c1
                .get("speed")
                .filter(|v| v.prawda())
                .map(|v| float_or(Some(v), 1.0))
                .unwrap_or(1.0);
            let v0 = u0.max(in1);
            let v1 = u1.min(out1);
            if v1 - v0 < 1e-6 {
                continue;
            }
            kaw.push([
                a1 + (v0 - in1) / sp1,
                i0 + a0 + (v0 - in0) / sp0 - s0,
                i0 + a0 + (v1 - in0) / sp0 - s0,
            ]);
        }
    }
    kaw.sort_by(|a, b| {
        a[0].partial_cmp(&b[0])
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a[1].partial_cmp(&b[1]).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut zlaczone: Vec<[f64; 3]> = Vec::new();
    for k in kaw {
        if let Some(p) = zlaczone.last_mut()
            && (k[0] - p[0] - (p[2] - p[1])).abs() < 1e-3
            && (k[1] - p[2]).abs() < 1e-3
        {
            p[2] = k[2];
            continue;
        }
        zlaczone.push(k);
    }
    let mut out = Vec::new();
    let id_we = m.get("id").map(Dane::tekst).unwrap_or_else(|| "None".to_owned());
    for (j, k) in zlaczone.iter().enumerate() {
        let (st, a, b) = (k[0], k[1], k[2]);
        let mut id_ = m.get("id").cloned().unwrap_or(Dane::Null);
        if j > 0 {
            let mut n = 1;
            loop {
                let kandydat = format!("{id_we}-{n}");
                if !uzyte.contains(&kandydat) {
                    id_ = Dane::Str(kandydat.clone());
                    uzyte.insert(kandydat);
                    break;
                }
                n += 1;
            }
        }
        let mut element = m.clone();
        element.set("id", id_);
        element.set("start", Dane::Float(zaokraglij(st, 3)));
        element.set("in", Dane::Float(zaokraglij(a, 3)));
        element.set("out", Dane::Float(zaokraglij(b, 3)));
        out.push(element);
    }
    out
}

fn speed_or1(c: &Dane) -> f64 {
    c.get("speed")
        .filter(|x| x.prawda())
        .map(|x| float_or(Some(x), 1.0))
        .unwrap_or(1.0)
}

fn klucz_klipu(c: &Dane) -> String {
    format!(
        "{}|{}|{}|{}",
        tekst_opcji(c.get("id")),
        py_float_str(float_or(c.get("in"), 0.0)),
        py_float_str(float_or(c.get("out"), 0.0)),
        py_float_str(speed_or1(c))
    )
}

fn mapuj_czas(t: f64, l0: &[(Dane, f64, f64)], l1: &[(Dane, f64, f64)], ids0: &[Dane], tot0: f64, tot1: f64) -> f64 {
    // słowo karaoke sprzed początku osi zachowuje swój odstęp od niego
    if t < 0.0 {
        return mapuj_czas(0.0, l0, l1, ids0, tot0, tot1) + t;
    }
    if t >= tot0 - 1e-9 {
        return t + tot1 - tot0;
    }
    let i = l0.iter().position(|(_, _, e)| t < *e).unwrap_or(0);
    let Some((c0, a0, _)) = l0.get(i) else {
        return tot1;
    };
    let u = float_or(c0.get("in"), 0.0) + (t - a0) * speed_or1(c0);
    let ten_plik = |c: &Dane| match (c.get("src"), c0.get("src")) {
        (Some(a), Some(b)) => a.rownosc(b),
        (None, None) => true,
        _ => false,
    };
    let nowy = |c: &Dane| !c.get("id").is_some_and(|x| ids0.iter().any(|y| y.rownosc(x)));
    let trafia =
        |c: &Dane| ten_plik(c) && float_or(c.get("in"), 0.0) - 1e-6 <= u && u <= float_or(c.get("out"), 0.0) + 1e-6;
    // pocięty klip: stare id ma tylko pierwszy kawałek, następne stoją zaraz za nim
    let kawalki = match l1.iter().position(|s| opcje_rowne(s.0.get("id"), c0.get("id"))) {
        Some(p) => {
            let nowe = l1[p + 1..].iter().take_while(|s| ten_plik(&s.0) && nowy(&s.0)).count();
            &l1[p..=p + nowe]
        }
        None => &[],
    };
    let s1 = (kawalki.iter().find(|s| trafia(&s.0))).or_else(|| l1.iter().find(|s| nowy(&s.0) && trafia(&s.0)));
    if let Some(s1) = s1 {
        return s1.1 + (u - float_or(s1.0.get("in"), 0.0)) / speed_or1(&s1.0);
    }
    // wycięty fragment klipu: na koniec kawałka tuż przed nim
    if let Some(pierwszy) = kawalki.first() {
        let przed = kawalki.iter().rfind(|s| float_or(s.0.get("in"), 0.0) <= u);
        return przed.map_or(pierwszy.1, |s| s.2);
    }
    l0.iter()
        .skip(i + 1)
        .find_map(|s| {
            l1.iter()
                .find_map(|x| opcje_rowne(x.0.get("id"), s.0.get("id")).then_some(x.1))
        })
        .unwrap_or(tot1)
}

/// `remap_times(p0, p1)`: oś magnetyczna.
pub(crate) fn remap_times(p0: &Dane, p1: &Dane) -> Dane {
    let clips0 = lista_albo_pusta(p0.get("clips"));
    let clips1 = lista_albo_pusta(p1.get("clips"));
    let l0 = layout_clips(&clips0);
    let l1 = layout_clips(&clips1);
    let tot0 = l0.last().map_or(0.0, |x| x.2);
    let tot1 = l1.last().map_or(0.0, |x| x.2);
    let ids0: Vec<Dane> = clips0
        .iter()
        .map(|c| c.get("id").cloned().unwrap_or(Dane::Null))
        .collect();
    let reorder = clips0.len() == clips1.len() && {
        let mut k0: Vec<String> = clips0.iter().map(klucz_klipu).collect();
        let mut k1: Vec<String> = clips1.iter().map(klucz_klipu).collect();
        k0.sort();
        k1.sort();
        k0 == k1
    };
    let mapuj = |t: f64| mapuj_czas(t, &l0, &l1, &ids0, tot0, tot1);
    let mut texts = Vec::new();
    for x in lista_albo_pusta(p1.get("texts")) {
        let a = float_or(x.get("start"), 0.0);
        let b = float_or(x.get("end"), 0.0);
        let (a, b) = if reorder {
            let d = mapuj((a + b) / 2.0) - (a + b) / 2.0;
            (a + d, b + d)
        } else {
            (mapuj(a), mapuj(b))
        };
        if b - a >= 0.05 {
            let mut y = x.clone();
            y.set("start", Dane::Float(zaokraglij(a, 3)));
            y.set("end", Dane::Float(zaokraglij(b, 3)));
            // karaoke: każde słowo zostaje przy swoim dźwięku (jak remapTimes w 45-edytor.js)
            if !reorder && let Some(slowa) = x.get("words").and_then(Dane::as_lista) {
                let start = float_or(x.get("start"), 0.0);
                let slowa = slowa.iter().map(|w| {
                    let Some(pola) = w.jako_lista() else {
                        return w.clone();
                    };
                    let mut pola = pola.clone();
                    for v in pola.iter_mut().take(2) {
                        *v = Dane::Float(zaokraglij(mapuj(start + float_or(Some(v), 0.0)) - a, 3));
                    }
                    Dane::List(pola)
                });
                y.set("words", Dane::List(slowa.collect()));
            }
            texts.push(y);
        }
    }
    let mut uzyte: HashSet<String> = HashSet::new();
    for m in lista_albo_pusta(p1.get("audio")) {
        if let Some(id) = m.get("id") {
            uzyte.insert(id.tekst());
        }
    }
    let mut audio = Vec::new();
    for m in lista_albo_pusta(p1.get("audio")) {
        if prawda_opcji(m.get("linked")) {
            audio.extend(przypiete(&m, &l0, &l1, &ids0, &mut uzyte));
        } else if reorder {
            audio.push(m);
        } else {
            let mut y = m.clone();
            let start = float_or(y.get("start"), 0.0);
            y.set("start", Dane::Float(zaokraglij(mapuj(start), 3)));
            audio.push(y);
        }
    }
    let mut notes = Vec::new();
    for n in lista_albo_pusta(p1.get("notes")) {
        let mut y = n.clone();
        let t = float_or(y.get("t"), 0.0);
        y.set("t", Dane::Float(zaokraglij(mapuj(t), 3)));
        notes.push(y);
    }
    let mut out = p1.clone();
    out.set("texts", Dane::List(texts));
    out.set("audio", Dane::List(audio));
    out.set("notes", Dane::List(notes));
    if let Some(typo) = p1.get("typo").filter(|t| t.jako_dict().is_some())
        && let Some(Dane::List(bloki_we)) = typo.get("bloki")
    {
        let mut bloki = Vec::new();
        for b in bloki_we {
            if b.jako_dict().is_none() {
                continue;
            }
            let a = float_or(b.get("start"), 0.0);
            let e = float_or(b.get("end"), 0.0);
            let d = if reorder {
                mapuj((a + e) / 2.0) - (a + e) / 2.0
            } else {
                0.0
            };
            let f = |x: f64| if reorder { x + d } else { mapuj(x) };
            let s1 = f(a);
            let e1 = f(e);
            if e1 - s1 < 0.05 {
                continue;
            }
            let mut slowa = Vec::new();
            for w in lista_albo_pusta(b.get("slowa")) {
                if w.jako_dict().is_none() {
                    continue;
                }
                let tw = w
                    .get("t")
                    .filter(|x| x.prawda())
                    .map(|x| float_or(Some(x), 0.0))
                    .unwrap_or(0.0);
                let kw = w
                    .get("k")
                    .filter(|x| x.prawda())
                    .map(|x| float_or(Some(x), 0.0))
                    .unwrap_or(0.0);
                let mut ww = w.clone();
                ww.set("t", Dane::Float(zaokraglij(0.0f64.max(f(a + tw) - s1), 3)));
                ww.set("k", Dane::Float(zaokraglij(0.0f64.max(f(a + kw) - s1), 3)));
                slowa.push(ww);
            }
            let mut bb = b.clone();
            bb.set("start", Dane::Float(zaokraglij(s1, 3)));
            bb.set("end", Dane::Float(zaokraglij(e1, 3)));
            bb.set("slowa", Dane::List(slowa));
            bloki.push(bb);
        }
        let mut tt = typo.clone();
        tt.set("bloki", Dane::List(bloki));
        out.set("typo", tt);
    }
    out
}

/// `karaoke_words(t)`.
pub(crate) fn karaoke_words(t: &Dane) -> Option<Vec<String>> {
    let tekst = t
        .get("text")
        .filter(|x| x.prawda())
        .map(Dane::tekst)
        .unwrap_or_default();
    let toks: Vec<String> = system::py_split(&tekst).map(ToOwned::to_owned).collect();
    let words = t.get("words");
    let words_ok = matches!(words, Some(Dane::List(l)) if !l.is_empty());
    if !prawda_opcji(t.get("hl"))
        || !words_ok
        || toks.len() != words.and_then(Dane::as_lista).map_or(0, Vec::len)
        || toks.len() > MAX_WORDS
    {
        return None;
    }
    Some(toks)
}

/// `karaoke_windows(t, s, e)`.
pub(crate) fn karaoke_windows(t: &Dane, s: f64, e: f64) -> Option<Dane> {
    karaoke_words(t)?;
    let words = t.get("words")?.as_lista()?;
    let mut starts = Vec::new();
    let mut top = 0.0f64;
    for w in words {
        let rel = match w.jako_lista().and_then(|l| l.first()) {
            Some(v) => num(Some(v), 0.0, MAX_DURATION, 0.0),
            None => 0.0,
        };
        top = top.max(rel);
        starts.push(e.min(s + top));
    }
    let mut out = Vec::new();
    for (j, &start_j) in starts.iter().enumerate() {
        let a = if j == 0 { s } else { start_j };
        let b = starts.get(j + 1).copied().unwrap_or(e);
        if b - a >= 0.001 {
            out.push(Dane::Tuple(vec![Dane::Float(a), Dane::Float(b), Dane::Int(j as i64)]));
        }
    }
    if out.is_empty() { None } else { Some(Dane::List(out)) }
}

/// `karaoke_concat(p, pngs, blank, dest)`.
pub fn karaoke_concat(
    p: &Dane,
    pngs: &HashMap<i64, Vec<PathBuf>>,
    blank: &Path,
    dest: &Path,
) -> Result<Option<PathBuf>, Blad> {
    let mut events: Vec<(f64, f64, PathBuf)> = Vec::new();
    for x in lista_albo_pusta(p.get("texts")) {
        let Some(kara) = x.get("kara").filter(|k| k.prawda()) else {
            continue;
        };
        let i = int_or(x.get("i"), 0);
        let Some(lista) = kara.as_lista() else {
            continue;
        };
        for q in lista {
            let Some(t) = q.as_lista() else { continue };
            let a = float_or(t.first(), 0.0);
            let b = float_or(t.get(1), 0.0);
            let j = int_or(t.get(2), 0);
            if let Some(png) = pngs.get(&i).and_then(|v| v.get(j as usize)) {
                events.push((a, b, png.clone()));
            }
        }
    }
    events.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
            .then_with(|| tekst_sciezki(&a.2).cmp(&tekst_sciezki(&b.2)))
    });
    if events.is_empty() {
        return Ok(None);
    }
    let mut lines = vec!["ffconcat version 1.0".to_owned()];
    let mut t = 0.0f64;
    let add = |lines: &mut Vec<String>, path: &Path, dur: f64| {
        if dur >= 0.001 {
            lines.push(plik_listy(path));
            lines.push(format!("duration {dur:.3}"));
        }
    };
    for (a, b, png) in events {
        if b <= t {
            continue;
        }
        let a = a.max(t);
        add(&mut lines, blank, a - t);
        add(&mut lines, &png, b - a);
        t = b;
    }
    let dlugosc = float_or(p.get("duration"), 0.0);
    add(&mut lines, blank, 0.0f64.max(dlugosc - t));
    lines.push(plik_listy(blank));
    let mut tekst = lines.join("\n");
    tekst.push('\n');
    fs::write(dest, tekst.as_bytes()).map_err(|e| Blad::systemu(e, dest))?;
    Ok(Some(dest.to_path_buf()))
}

/// `_atempo(speed)`.
pub(crate) fn _atempo(speed: f64) -> String {
    let mut parts = Vec::new();
    let mut s = speed;
    while s > 2.0 {
        parts.push("atempo=2.0".to_owned());
        s /= 2.0;
    }
    while s < 0.5 {
        parts.push("atempo=0.5".to_owned());
        s /= 0.5;
    }
    if (s - 1.0).abs() > 1e-6 {
        parts.push(format!("atempo={s:.6}"));
    }
    parts.join(",")
}

/// `_f(x)`.
pub(crate) fn _f(x: f64) -> String {
    f_liczba(x)
}

/// `cover_filter(W, H, c)`.
pub(crate) fn cover_filter(w: i64, h: i64, c: &Dane) -> String {
    let z = float_or(c.get("zoom"), 1.0);
    let fx = float_or(c.get("fx"), 0.5);
    let fy = float_or(c.get("fy"), 0.5);
    let (sw, sh) = if z != 1.0 {
        (_even(w as f64 * z), _even(h as f64 * z))
    } else {
        (w, h)
    };
    format!(
        "scale={sw}:{sh}:force_original_aspect_ratio=increase,crop={w}:{h}:(iw-{w})*{}:(ih-{h})*{}",
        _f(fx),
        _f(fy)
    )
}

/// `_r4(v)`.
pub(crate) fn _r4(v: f64) -> f64 {
    (v * 10000.0 + 0.5).floor() / 10000.0
}

fn style_kolor(nazwa: &str) -> Option<&'static [(&'static str, f64)]> {
    KOLOR_STYLE_DANE.iter().find_map(|(n, p)| (*n == nazwa).then_some(*p))
}

fn styl_wert(nazwa: &str, pole: &str) -> Option<f64> {
    style_kolor(nazwa)?.iter().find_map(|(k, v)| (*k == pole).then_some(*v))
}

fn kolor_styl_wartosc_dane(nazwa: &str) -> Option<Dane> {
    let pola = style_kolor(nazwa)?;
    let mut m = IndexMap::new();
    for (k, v) in pola {
        let d = if v.fract() == 0.0 {
            Dane::Int(*v as i64)
        } else {
            Dane::Float(*v)
        };
        m.insert((*k).to_owned(), d);
    }
    Some(Dane::Dict(m))
}

/// `KOLOR_STYLE` jako wartość dynamiczna (dla wiązania).
pub(crate) fn kolor_style_dane() -> Dane {
    let mut out = IndexMap::new();
    for (nazwa, _) in KOLOR_STYLE_DANE {
        out.insert(
            nazwa.to_owned(),
            kolor_styl_wartosc_dane(nazwa).unwrap_or_else(Dane::pusty),
        );
    }
    Dane::Dict(out)
}

/// `kolor_norm(raw)`.
pub(crate) fn kolor_norm(raw: Option<&Dane>) -> Option<Dane> {
    let raw = raw?;
    let rd = raw.jako_dict()?;
    let mut out = IndexMap::new();
    if let Some(look) = rd.get("look").and_then(Dane::as_str)
        && style_kolor(look).is_some()
    {
        out.insert("look".to_owned(), Dane::Str(look.to_owned()));
    }
    for k in KOLOR_SUWAKI {
        let v = (num(rd.get(k), -100.0, 100.0, 0.0) + 0.5).floor() as i64;
        if v != 0 {
            out.insert(k.to_owned(), Dane::Int(v));
        }
    }
    if let Some(w) = rd.get("wejscie").and_then(Dane::as_str)
        && KOLOR_WEJSCIA.contains(&w)
    {
        out.insert("wejscie".to_owned(), Dane::Str(w.to_owned()));
    }
    for (k, lo, hi, n) in KOLOR_LICZBY_DANE {
        let v = zaokraglij(num(rd.get(k), lo, hi, n), 4);
        if v != n {
            out.insert(k.to_owned(), Dane::Float(v));
        }
    }
    for (k, lo, hi, n) in KOLOR_TROJKI_DANE {
        if let Some(t) = rd.get(k).and_then(Dane::as_lista)
            && t.len() == 3
        {
            let v: Vec<Dane> = t
                .iter()
                .map(|x| Dane::Float(zaokraglij(num(Some(x), lo, hi, n), 4)))
                .collect();
            if v.iter().any(|x| float_or(Some(x), n) != n) {
                out.insert(k.to_owned(), Dane::List(v));
            }
        }
    }
    let kr = rd
        .get("krzywe")
        .filter(|x| x.jako_dict().is_some())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let mut krzywe = IndexMap::new();
    for k in KOLOR_KRZYWE {
        if let Some(p) = krzywa_norm_dane(kr.get(k)) {
            krzywe.insert(k.to_owned(), Dane::List(p));
        }
    }
    if !krzywe.is_empty() {
        out.insert("krzywe".to_owned(), Dane::Dict(krzywe));
    }
    let od = rd
        .get("odcienie")
        .filter(|x| x.jako_dict().is_some())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let mut odc = IndexMap::new();
    for (k, _) in KOLOR_ODCIENIE_DANE {
        let v = (num(od.get(k), -100.0, 100.0, 0.0) + 0.5).floor() as i64;
        if v != 0 {
            odc.insert(k.to_owned(), Dane::Int(v));
        }
    }
    if !odc.is_empty() {
        out.insert("odcienie".to_owned(), Dane::Dict(odc));
    }
    if let Some(lk) = rd.get("look").filter(|x| x.jako_dict().is_some())
        && let Some(nazwa) = lk.get("nazwa").and_then(Dane::as_str)
    {
        let nazwa = system::py_strip(nazwa);
        if !nazwa.is_empty() {
            let s = zaokraglij(num(lk.get("sila"), 0.0, 1.0, KOLOR_LOOK_SILA), 3);
            if s > 0.0 {
                let sila = if sila_na_granicy(lk.get("sila")) && s >= 1.0 {
                    Dane::Int(1)
                } else {
                    Dane::Float(s)
                };
                out.insert(
                    "look".to_owned(),
                    Dane::slownik([("nazwa", Dane::Str(nazwa.to_owned())), ("sila", sila)]),
                );
            }
        }
    }
    let wk = rd
        .get("wykonczenie")
        .filter(|x| x.jako_dict().is_some())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let mut wyk = IndexMap::new();
    for (k, lo, hi) in KOLOR_WYKONCZENIE_DANE {
        let v = zaokraglij(num(wk.get(k), lo, hi, 0.0), 3);
        if v != 0.0 {
            wyk.insert(k.to_owned(), Dane::Float(v));
        }
    }
    if !wyk.is_empty() {
        out.insert("wykonczenie".to_owned(), Dane::Dict(wyk));
    }
    if out.is_empty() { None } else { Some(Dane::Dict(out)) }
}

fn krzywa_wartosc(raw: Option<&Dane>, dom: f64) -> Dane {
    match raw {
        Some(d) => match float_z_dane(d) {
            Ok(v) if v.is_finite() => {
                if v <= 0.0 {
                    Dane::Int(0)
                } else if v >= 1.0 {
                    Dane::Int(1)
                } else {
                    Dane::Float(zaokraglij(v, 4))
                }
            }
            _ => {
                if dom == 0.0 {
                    Dane::Int(0)
                } else {
                    Dane::Float(dom)
                }
            }
        },
        None => {
            if dom == 0.0 {
                Dane::Int(0)
            } else {
                Dane::Float(dom)
            }
        }
    }
}

/// Punkty krzywej z typami liczb jak w Pythonie (`_krzywa_norm` zwraca int przy granicach 0/1).
fn krzywa_norm_dane(raw: Option<&Dane>) -> Option<Vec<Dane>> {
    let raw = raw?.as_lista()?;
    let mut pts: Vec<(f64, f64, Dane, Dane)> = Vec::new();
    for p in raw.iter().take(KOLOR_KRZYWA_MAX) {
        let Some(p) = p.as_lista() else { continue };
        if p.len() != 2 {
            continue;
        }
        let x = zaokraglij(num(p.first(), 0.0, 1.0, -1.0), 4);
        let y = zaokraglij(num(p.get(1), 0.0, 1.0, 0.0), 4);
        let xd = krzywa_wartosc(p.first(), -1.0);
        let yd = krzywa_wartosc(p.get(1), 0.0);
        if let Some(e) = pts.iter_mut().find(|(px, _, _, _)| *px == x) {
            e.1 = y;
            e.3 = yd;
        } else {
            pts.push((x, y, xd, yd));
        }
    }
    pts.retain(|(x, _, _, _)| *x != -1.0);
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if pts.len() < 2 {
        return None;
    }
    let prosta = pts.iter().all(|(x, y, _, _)| (x - y).abs() < 1e-4)
        && pts.first().is_some_and(|p| p.0 == 0.0)
        && pts.last().is_some_and(|p| p.0 == 1.0);
    if prosta {
        return None;
    }
    Some(pts.into_iter().map(|(_, _, xd, yd)| Dane::List(vec![xd, yd])).collect())
}

/// `_krzywa_norm(raw)`.
pub(crate) fn _krzywa_norm(raw: Option<&Dane>) -> Option<Vec<(f64, f64)>> {
    let raw = raw?.as_lista()?;
    let mut pts: Vec<(f64, f64)> = Vec::new();
    for p in raw.iter().take(KOLOR_KRZYWA_MAX) {
        let Some(p) = p.as_lista() else { continue };
        if p.len() != 2 {
            continue;
        }
        let x = zaokraglij(num(p.first(), 0.0, 1.0, -1.0), 4);
        let y = zaokraglij(num(p.get(1), 0.0, 1.0, 0.0), 4);
        if let Some(e) = pts.iter_mut().find(|(px, _)| *px == x) {
            e.1 = y;
        } else {
            pts.push((x, y));
        }
    }
    pts.retain(|(x, _)| *x != -1.0);
    pts.sort_by(|a, b| a.0.partial_cmp(&b.0).unwrap_or(std::cmp::Ordering::Equal));
    if pts.len() < 2 {
        return None;
    }
    let prosta = pts.iter().all(|(x, y)| (x - y).abs() < 1e-4)
        && pts.first().is_some_and(|p| p.0 == 0.0)
        && pts.last().is_some_and(|p| p.0 == 1.0);
    if prosta {
        return None;
    }
    Some(pts)
}

/// `kolor_domyslne(look)`.
pub(crate) fn kolor_domyslne(look: &str) -> Dane {
    let mut out = IndexMap::new();
    if let Some(pola) = style_kolor(look) {
        for (k, v) in pola {
            if KOLOR_SUWAKI.contains(k) {
                let d = if v.fract() == 0.0 {
                    Dane::Int(*v as i64)
                } else {
                    Dane::Float(*v)
                };
                out.insert((*k).to_owned(), d);
            }
        }
    }
    Dane::Dict(out)
}

/// `kolor_tabele(raw)`.
pub(crate) fn kolor_tabele(raw: Option<&Dane>) -> Option<(Dane, f64)> {
    let k = kolor_norm(raw)?;
    let kd = k.jako_dict()?;
    let ma_look_str = matches!(kd.get("look"), Some(Dane::Str(_)));
    let ma_suwak = KOLOR_SUWAKI.iter().any(|s| kd.contains_key(*s));
    if !ma_look_str && !ma_suwak {
        return None;
    }
    let look = kd.get("look").and_then(Dane::as_str).unwrap_or("");
    let a = styl_wert(look, "krzywa").unwrap_or(0.0);
    let lift = styl_wert(look, "lift").unwrap_or(0.0);
    let kon = 1.0 + float_or(kd.get("contrast"), 0.0) / 100.0 * 0.35;
    let piv = float_or(kd.get("pivot"), 0.5);
    let jas = float_or(kd.get("brightness"), 0.0) / 100.0 * 0.2;
    let t = float_or(kd.get("temperature"), 0.0) / 100.0;
    let zysk = [1.0 + 0.10 * t, 1.0 + 0.02 * t, 1.0 - 0.12 * t];
    let sn = float_or(kd.get("saturation"), 0.0) / 100.0;
    let mut tab = IndexMap::new();
    for (i, ch) in ["r", "g", "b"].iter().enumerate() {
        let mut ys = Vec::new();
        for (x, sx) in KOLOR_X.iter().zip(KOLOR_S.iter()) {
            let mut y = lift + (1.0 - lift) * (x + a * sx);
            y = (y - piv) * kon + piv + jas;
            ys.push(Dane::Float(_r4((y * zysk[i]).clamp(0.0, 1.0))));
        }
        tab.insert((*ch).to_owned(), Dane::List(ys));
    }
    let sat = _r4(if sn < 0.0 { 1.0 + sn } else { 1.0 + 0.8 * sn });
    Some((Dane::Dict(tab), sat))
}

/// `kolor_macierz(s)`.
pub(crate) fn kolor_macierz(s: f64) -> Vec<Vec<f64>> {
    vec![
        vec![0.213 + 0.787 * s, 0.715 - 0.715 * s, 0.072 - 0.072 * s],
        vec![0.213 - 0.213 * s, 0.715 + 0.285 * s, 0.072 - 0.072 * s],
        vec![0.213 - 0.213 * s, 0.715 - 0.715 * s, 0.072 + 0.928 * s],
    ]
}

/// `_krzywa_tab(pts, n)`.
pub(crate) fn _krzywa_tab(pts: &[(f64, f64)], n: usize) -> Vec<f64> {
    let xs: Vec<f64> = pts.iter().map(|p| p.0).collect();
    let ys: Vec<f64> = pts.iter().map(|p| p.1).collect();
    let m = xs.len();
    if m < 2 {
        return vec![ys.first().copied().unwrap_or(0.0); n + 1];
    }
    let d: Vec<f64> = (0..m - 1)
        .map(|i| (ys[i + 1] - ys[i]) / (xs[i + 1] - xs[i]).max(1e-6))
        .collect();
    let mut t: Vec<f64> = Vec::with_capacity(m);
    t.push(d[0]);
    for para in d.windows(2) {
        if para[0] * para[1] <= 0.0 {
            t.push(0.0);
        } else {
            t.push((para[0] + para[1]) / 2.0);
        }
    }
    t.push(d[m - 2]);
    let mut i = 0;
    while i + 1 < m {
        if d[i] == 0.0 {
            t[i] = 0.0;
            t[i + 1] = 0.0;
            i += 1;
            continue;
        }
        let a = t[i] / d[i];
        let b = t[i + 1] / d[i];
        if a * a + b * b > 9.0 {
            let s = 3.0 / (a * a + b * b).sqrt();
            t[i] = s * a * d[i];
            t[i + 1] = s * b * d[i];
        }
        i += 1;
    }
    let mut out = Vec::with_capacity(n + 1);
    let mut j = 0usize;
    for q in 0..=n {
        let x = q as f64 / n as f64;
        if x <= xs[0] || x >= xs[m - 1] {
            out.push(if x <= xs[0] { ys[0] } else { ys[m - 1] });
            continue;
        }
        while x > xs[j + 1] {
            j += 1;
        }
        let h = xs[j + 1] - xs[j];
        let u = (x - xs[j]) / h;
        let y = (1.0 + 2.0 * u) * (1.0 - u).powi(2) * ys[j]
            + u * (1.0 - u).powi(2) * h * t[j]
            + u * u * (3.0 - 2.0 * u) * ys[j + 1]
            + u * u * (u - 1.0) * h * t[j + 1];
        out.push(y.clamp(0.0, 1.0));
    }
    out
}

/// `_z_tabeli(tab, v)`.
pub(crate) fn _z_tabeli(tab: &[f64], v: f64) -> f64 {
    let n = tab.len().saturating_sub(1);
    if n == 0 {
        return tab.first().copied().unwrap_or(0.0);
    }
    let x = v.clamp(0.0, 1.0) * n as f64;
    let i = x as usize;
    if i >= n {
        tab[n]
    } else {
        tab[i] + (tab[i + 1] - tab[i]) * (x - i as f64)
    }
}

/// `_odcinki(ys, v)`.
pub(crate) fn _odcinki(ys: &[f64], v: f64) -> f64 {
    let x = v.clamp(0.0, 1.0) * 4.0;
    let i = (x as usize).min(3);
    ys[i] + (ys[i + 1] - ys[i]) * (x - i as f64)
}

/// `_hsv(r, g, b)`.
pub(crate) fn _hsv(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let mx = r.max(g).max(b);
    let mn = r.min(g).min(b);
    let c = mx - mn;
    if c <= 1e-9 || mx <= 0.0 {
        return (0.0, 0.0, mx);
    }
    let h = if mx == r {
        ((g - b) / c).rem_euclid(6.0)
    } else if mx == g {
        (b - r) / c + 2.0
    } else {
        (r - g) / c + 4.0
    };
    (h * 60.0, c / mx, mx)
}

/// `skora_waga(r, g, b)`.
pub(crate) fn skora_waga(r: f64, g: f64, b: f64) -> f64 {
    let (h, s, v) = _hsv(r, g, b);
    let d = ((h - SKORA_ODCIEN.0 + 180.0).rem_euclid(360.0) - 180.0).abs();
    if d >= SKORA_ODCIEN.1 || !(0.08 < s && s < 0.85) || v <= 0.1 {
        return 0.0;
    }
    0.5 * (1.0 + (std::f64::consts::PI * d / SKORA_ODCIEN.1).cos())
        * ((s - 0.08) / 0.1).min(1.0)
        * ((0.85 - s) / 0.15).min(1.0)
        * ((v - 0.1) / 0.1).min(1.0)
}

/// `_apple_log(r, g, b)`.
pub(crate) fn _apple_log(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let lin = |p: f64| -> f64 {
        if p >= 0.20856 {
            2f64.powf((p - 0.69336945) / 0.08550479) - 0.00964052
        } else {
            (p.max(0.0) / 47.28711236).sqrt() - 0.05641088
        }
    };
    let (a, c, e) = (lin(r), lin(g), lin(b));
    let out = (
        1.6605 * a - 0.5876 * c - 0.0728 * e,
        -0.1246 * a + 1.1329 * c - 0.0083 * e,
        -0.0182 * a - 0.1006 * c + 1.1187 * e,
    );
    let f = |x: f64| -> f64 {
        if x > 0.0 {
            (x * (1.0 + x / 256.0) / (1.0 + x)).powf(1.0 / 2.4)
        } else {
            0.0
        }
    };
    (f(out.0), f(out.1), f(out.2))
}

/// `kolor_looki_katalogi()`.
pub fn kolor_looki_katalogi(ctx: &Kontekst) -> Vec<PathBuf> {
    let mut out = Vec::new();
    if let Ok(env) = std::env::var("JARVO_LOOKI") {
        for p in env.split(if cfg!(windows) { ';' } else { ':' }) {
            if !p.is_empty() {
                out.push(system::pathlib(OsStr::new(p)));
            }
        }
    }
    for p in &ctx.looki {
        if !out.contains(p) {
            out.push(p.clone());
        }
    }
    out.push(ctx.katalog.join("looki"));
    let here = &ctx.katalog;
    if let Some(parent) = here.parent() {
        let mut przodkowie = Vec::new();
        let mut p = parent;
        przodkowie.push(p.to_path_buf());
        while let Some(up) = p.parent() {
            if up == p {
                break;
            }
            przodkowie.push(up.to_path_buf());
            p = up;
        }
        if przodkowie.len() > 1 {
            out.push(
                przodkowie[1]
                    .join("profiles")
                    .join("jarvo-wideo")
                    .join("scripts")
                    .join("looki"),
            );
        }
    }
    out.into_iter().filter(|p| p.is_dir()).collect()
}

/// `kolor_look_plik(nazwa)`.
pub fn kolor_look_plik(nazwa: &str, ctx: &Kontekst) -> Option<PathBuf> {
    let p = system::pathlib(OsStr::new(nazwa));
    let suf = sufiks_sciezki(&p).to_lowercase();
    if (suf == ".json" || suf == ".cube") && p.is_absolute() {
        return p.is_file().then_some(p);
    }
    let znak = |b: u8| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-';
    if nazwa.is_empty() || nazwa.starts_with('-') || !nazwa.bytes().all(znak) {
        return None;
    }
    kolor_looki_katalogi(ctx).into_iter().find_map(|d| {
        [".json", ".cube"]
            .into_iter()
            .map(|ext| d.join(format!("{nazwa}{ext}")))
            .find(|p| p.is_file())
    })
}

/// Czy `_num(v, 0, 1, …)` trafił w całkowitą granicę (w Pythonie `min`/`max` zwraca wtedy int).
fn sila_na_granicy(v: Option<&Dane>) -> bool {
    let Ok(x) = v.map(float_z_dane).unwrap_or(Ok(KOLOR_LOOK_SILA)) else {
        return false;
    };
    x.is_finite() && (x <= 0.0 || x >= 1.0)
}

/// `kolor_look_domyslne(nazwa)`.
pub(crate) fn kolor_look_domyslne(nazwa: &str, ctx: &Kontekst) -> Dane {
    let p = kolor_look_plik(nazwa, ctx);
    let mut rec = Dane::pusty();
    if let Some(p) = p
        && sufiks_sciezki(&p).eq_ignore_ascii_case(".json")
        && let Ok(tekst) = czytaj_tekst(&p)
        && let Ok(d) = json_wczytaj(&tekst)
    {
        rec = d;
    }
    let wyk = kolor_norm(Some(&Dane::slownik([(
        "wykonczenie",
        rec.get("wykonczenie").cloned().unwrap_or(Dane::Null),
    )])))
    .and_then(|k| k.get("wykonczenie").cloned())
    .unwrap_or_else(Dane::pusty);
    let sila = zaokraglij(num(rec.get("sila"), 0.0, 1.0, KOLOR_LOOK_SILA), 3);
    let sila = if sila_na_granicy(rec.get("sila")) {
        if sila >= 1.0 { Dane::Int(1) } else { Dane::Int(0) }
    } else {
        Dane::Float(sila)
    };
    Dane::slownik([("sila", sila), ("wykonczenie", wyk)])
}

/// `kolor_z_lookiem(grade, nazwa, sila)`.
pub(crate) fn kolor_z_lookiem(grade: Option<&Dane>, nazwa: &str, sila: Option<f64>, ctx: &Kontekst) -> Dane {
    let dom = kolor_look_domyslne(nazwa, ctx);
    let dom_sila = dom.get("sila").cloned().unwrap_or_else(|| Dane::Float(KOLOR_LOOK_SILA));
    let mut g = match grade {
        Some(Dane::Dict(m)) => m.clone(),
        _ => IndexMap::new(),
    };
    let sila = sila.map(Dane::Float).unwrap_or(dom_sila);
    g.insert(
        "look".to_owned(),
        Dane::slownik([("nazwa", Dane::Str(nazwa.to_owned())), ("sila", sila)]),
    );
    let dom_wyk = dom.get("wykonczenie").cloned().unwrap_or_else(Dane::pusty);
    let ma_wyk = g.get("wykonczenie").is_some_and(Dane::prawda);
    if dom_wyk.prawda() && !ma_wyk {
        g.insert("wykonczenie".to_owned(), dom_wyk);
    }
    kolor_norm(Some(&Dane::Dict(g))).unwrap_or_else(Dane::pusty)
}

/// `kolor_cube_tekst(lut, n, tytul)`.
pub(crate) fn kolor_cube_tekst(lut: &[(f64, f64, f64)], n: usize, tytul: &str) -> String {
    let mut out = format!("TITLE \"{tytul}\"\nLUT_3D_SIZE {n}\nDOMAIN_MIN 0 0 0\nDOMAIN_MAX 1 1 1\n");
    for (r, g, b) in lut {
        let _ = writeln!(out, "{r:.6} {g:.6} {b:.6}");
    }
    out
}

pub type Lut3D = Vec<(f64, f64, f64)>;

/// `kolor_cube_wczytaj(path)`.
pub(crate) fn kolor_cube_wczytaj(path: &Path) -> Result<(usize, Lut3D), Blad> {
    let tekst = czytaj_tekst_lossy(path)?;
    let mut n = 0i64;
    let mut lut = Vec::new();
    for line in jarvo_fundament::tekst::linie(&tekst) {
        let s = system::py_strip(line);
        if s.starts_with("LUT_3D_SIZE") {
            let czesci: Vec<&str> = s.split_whitespace().collect();
            if czesci.len() < 2 {
                return Err(blad_wartosc("index out of range"));
            }
            n = czesci[1]
                .parse::<i64>()
                .map_err(|_| blad_wartosc("invalid literal for int()"))?;
        } else if !s.is_empty() {
            let pierwszy = s.chars().next().unwrap_or(' ');
            if pierwszy.is_ascii_digit() || pierwszy == '-' || pierwszy == '.' {
                let czesci: Vec<&str> = s.split_whitespace().collect();
                if czesci.len() < 3 {
                    return Err(blad_wartosc("not enough values to unpack"));
                }
                let r = parsuj_float(czesci[0])?;
                let g = parsuj_float(czesci[1])?;
                let b = parsuj_float(czesci[2])?;
                lut.push((r, g, b));
            }
        }
    }
    if n < 2 || lut.len() as i64 != n.pow(3) {
        return Err(blad_wartosc(format!(
            "{}: zły plik .cube ({} wierszy, rozmiar {n})",
            tekst_sciezki(path),
            lut.len()
        )));
    }
    Ok((n as usize, lut))
}
/// Funkcja punktowa koloru (grade albo tablica LUT).
#[derive(Clone, Debug)]
pub enum FunkcjaPunktowa {
    Kolor(Box<KolorPunkt>),
    Lut { n: usize, lut: Lut3D },
    Tozsama,
}

impl FunkcjaPunktowa {
    pub(crate) fn f(&self, r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        match self {
            FunkcjaPunktowa::Kolor(k) => k.f(r, g, b),
            FunkcjaPunktowa::Lut { n, lut } => lut_probka(*n, lut, r, g, b),
            FunkcjaPunktowa::Tozsama => (r, g, b),
        }
    }
}

fn lut_probka(n: usize, lut: &[(f64, f64, f64)], r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let nn = n * n;
    let m = n - 1;
    let x = r.clamp(0.0, 1.0) * m as f64;
    let y = g.clamp(0.0, 1.0) * m as f64;
    let z = b.clamp(0.0, 1.0) * m as f64;
    let i = (x as usize).min(m - 1);
    let j = (y as usize).min(m - 1);
    let k = (z as usize).min(m - 1);
    let fx = x - i as f64;
    let fy = y - j as f64;
    let fz = z - k as f64;
    let o = i + n * j + nn * k;
    let c0 = lut[o];
    let c7 = lut[o + 1 + n + nn];
    let (a, b_, wa, wb, w0, w7) = if fx >= fy {
        if fy >= fz {
            (lut[o + 1], lut[o + 1 + n], fx - fy, fy - fz, 1.0 - fx, fz)
        } else if fx >= fz {
            (lut[o + 1], lut[o + 1 + nn], fx - fz, fz - fy, 1.0 - fx, fy)
        } else {
            (lut[o + nn], lut[o + 1 + nn], fz - fx, fx - fy, 1.0 - fz, fy)
        }
    } else if fz >= fy {
        (lut[o + nn], lut[o + n + nn], fz - fy, fy - fx, 1.0 - fz, fx)
    } else if fz >= fx {
        (lut[o + n], lut[o + n + nn], fy - fz, fz - fx, 1.0 - fy, fx)
    } else {
        (lut[o + n], lut[o + 1 + n], fy - fx, fx - fz, 1.0 - fy, fz)
    };
    let mieszaj = |q: usize| -> f64 {
        let (c0q, aq, bq, c7q) = match q {
            0 => (c0.0, a.0, b_.0, c7.0),
            1 => (c0.1, a.1, b_.1, c7.1),
            _ => (c0.2, a.2, b_.2, c7.2),
        };
        w0 * c0q + wa * aq + wb * bq + w7 * c7q
    };
    (mieszaj(0), mieszaj(1), mieszaj(2))
}

/// `kolor_cube_probka(n, lut)` jako funkcja punktowa.
pub(crate) fn kolor_cube_probka(n: usize, lut: Lut3D) -> FunkcjaPunktowa {
    FunkcjaPunktowa::Lut { n, lut }
}

pub(crate) type StareKoloru = ([Vec<f64>; 3], Option<[[f64; 3]; 3]>);

/// Od tej jasności zysk powyżej 1 zagina się łagodnie do bieli.
const KOLANO: f64 = 0.8;

/// Część punktowa grade'u jako funkcja (r, g, b) → (r, g, b).
#[derive(Clone, Debug)]
pub struct KolorPunkt {
    log: bool,
    lin: bool,
    zysk: [f64; 3],
    ramie: [f64; 3],
    stare: Option<StareKoloru>,
    cdl: bool,
    sl: [f64; 3],
    of: [f64; 3],
    pw: [f64; 3],
    krzywe: [Option<Vec<f64>>; 4],
    odc: Vec<(f64, f64)>,
    gest: f64,
    vib: f64,
    look: Option<Arc<FunkcjaPunktowa>>,
    sila: f64,
    skora: f64,
    tworcze: bool,
}

fn trojka(v: Option<&Dane>, dom: [f64; 3]) -> [f64; 3] {
    let Some(l) = v.and_then(Dane::as_lista) else {
        return dom;
    };
    [
        float_or(l.first(), dom[0]),
        float_or(l.get(1), dom[1]),
        float_or(l.get(2), dom[2]),
    ]
}

fn tab_z_dane(tab: &Dane) -> Option<[Vec<f64>; 3]> {
    let mut out = [Vec::new(), Vec::new(), Vec::new()];
    for (i, ch) in ["r", "g", "b"].iter().enumerate() {
        let l = tab.get(ch)?.as_lista()?;
        out[i] = l.iter().map(|x| float_or(Some(x), 0.0)).collect();
    }
    Some(out)
}

impl KolorPunkt {
    pub(crate) fn nowy(k: &Dane, ctx: &Kontekst) -> Option<KolorPunkt> {
        if !k.prawda() {
            return None;
        }
        let log = k.get("wejscie").is_some_and(|x| x.rowny_str("log"));
        let t = float_or(k.get("odcien"), 0.0) / 100.0;
        let bal = trojka(k.get("balans"), [1.0, 1.0, 1.0]);
        let ev = 2f64.powf(float_or(k.get("ekspozycja"), 0.0));
        let zysk = [
            (ev * bal[0] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
            (ev * bal[1] * (1.0 - 0.15 * t)).powf(1.0 / 2.4),
            (ev * bal[2] * (1.0 + 0.075 * t)).powf(1.0 / 2.4),
        ];
        let lin = zysk.iter().any(|z| (z - 1.0).abs() > 1e-9);
        let ramie = zysk.map(|z| (z - KOLANO) / (1.0 - KOLANO));
        let stare_we = kolor_tabele(Some(k));
        let stare = stare_we.as_ref().and_then(|(tab, s)| {
            let t = tab_z_dane(tab)?;
            let mac = if (s - 1.0).abs() > 1e-6 {
                let m = kolor_macierz(*s);
                Some([
                    [m[0][0], m[0][1], m[0][2]],
                    [m[1][0], m[1][1], m[1][2]],
                    [m[2][0], m[2][1], m[2][2]],
                ])
            } else {
                None
            };
            Some((t, mac))
        });
        let sl = trojka(k.get("swiatla"), [1.0, 1.0, 1.0]);
        let of = trojka(k.get("cienie"), [0.0, 0.0, 0.0]);
        let pw = trojka(k.get("srodek"), [1.0, 1.0, 1.0]);
        let cdl = ["swiatla", "cienie", "srodek"].iter().any(|x| k.ma_klucz(x));
        let mut krzywe: [Option<Vec<f64>>; 4] = [None, None, None, None];
        let mut ma_krzywe = false;
        if let Some(kr) = k.get("krzywe").filter(|x| x.jako_dict().is_some()) {
            for (i, c) in KOLOR_KRZYWE.iter().enumerate() {
                if let Some(pts) = _krzywa_norm(kr.get(c)) {
                    krzywe[i] = Some(_krzywa_tab(&pts, 1024));
                    ma_krzywe = true;
                }
            }
        }
        let mut odc = Vec::new();
        if let Some(od) = k.get("odcienie").filter(|x| x.jako_dict().is_some()) {
            for (k_, srodek) in KOLOR_ODCIENIE_DANE {
                if let Some(v) = od.get(k_) {
                    odc.push((srodek, float_or(Some(v), 0.0) / 100.0));
                }
            }
        }
        let gest = 1.0 + float_or(k.get("gestosc"), 0.0) / 100.0;
        let vib = float_or(k.get("vibrance"), 0.0) / 100.0;
        let lk = k.get("look").filter(|x| x.jako_dict().is_some());
        let look = lk
            .and_then(|lk| lk.get("nazwa"))
            .and_then(Dane::as_str)
            .and_then(|n| _look_fn(n, ctx));
        let sila = lk.map_or(0.0, |lk| float_or(lk.get("sila"), 0.0));
        let skora = float_or(k.get("skora"), 0.6);
        let tworcze = cdl || ma_krzywe || !odc.is_empty() || gest != 1.0 || vib != 0.0 || look.is_some();
        if !(log || lin || stare.is_some() || tworcze) {
            return None;
        }
        Some(KolorPunkt {
            log,
            lin,
            zysk,
            ramie,
            stare,
            cdl,
            sl,
            of,
            pw,
            krzywe,
            odc,
            gest,
            vib,
            look,
            sila,
            skora,
            tworcze,
        })
    }

    pub(crate) fn f(&self, r: f64, g: f64, b: f64) -> (f64, f64, f64) {
        let mut r = r;
        let mut g = g;
        let mut b = b;
        if self.log {
            let (r2, g2, b2) = _apple_log(r, g, b);
            r = r2;
            g = g2;
            b = b2;
        }
        if self.lin {
            let mut c = [r * self.zysk[0], g * self.zysk[1], b * self.zysk[2]];
            for q in 0..3 {
                if self.zysk[q] > 1.0 && c[q] > KOLANO {
                    let u = (c[q] - KOLANO) / (self.zysk[q] - KOLANO);
                    c[q] = KOLANO + (1.0 - KOLANO) * u * self.ramie[q] / (1.0 + (self.ramie[q] - 1.0) * u);
                }
            }
            r = c[0].clamp(0.0, 1.0);
            g = c[1].clamp(0.0, 1.0);
            b = c[2].clamp(0.0, 1.0);
        }
        if let Some((tab, mac)) = &self.stare {
            r = _odcinki(&tab[0], r);
            g = _odcinki(&tab[1], g);
            b = _odcinki(&tab[2], b);
            if let Some(m) = mac {
                let (r2, g2, b2) = (
                    m[0][0] * r + m[0][1] * g + m[0][2] * b,
                    m[1][0] * r + m[1][1] * g + m[1][2] * b,
                    m[2][0] * r + m[2][1] * g + m[2][2] * b,
                );
                r = r2.clamp(0.0, 1.0);
                g = g2.clamp(0.0, 1.0);
                b = b2.clamp(0.0, 1.0);
            }
        }
        if !self.tworcze {
            return (r, g, b);
        }
        if self.cdl {
            let vals = [r, g, b];
            let mut nowe = [0.0; 3];
            for q in 0..3 {
                nowe[q] = (vals[q] * self.sl[q] + self.of[q]).max(0.0).powf(self.pw[q]);
            }
            r = nowe[0];
            g = nowe[1];
            b = nowe[2];
        }
        let (r0, g0, b0) = (r, g, b);
        if let Some(master) = &self.krzywe[0] {
            r = _z_tabeli(master, r);
            g = _z_tabeli(master, g);
            b = _z_tabeli(master, b);
        }
        if let Some(kr) = &self.krzywe[1] {
            r = _z_tabeli(kr, r);
        }
        if let Some(kg) = &self.krzywe[2] {
            g = _z_tabeli(kg, g);
        }
        if let Some(kb) = &self.krzywe[3] {
            b = _z_tabeli(kb, b);
        }
        if !self.odc.is_empty() {
            let (h, _, _) = _hsv(r, g, b);
            let mut m = 1.0;
            for (srodek, v) in &self.odc {
                let d = ((h - srodek + 180.0).rem_euclid(360.0) - 180.0).abs();
                if d < KOLOR_ODCIEN_SZER {
                    m += v * 0.5 * (1.0 + (std::f64::consts::PI * d / KOLOR_ODCIEN_SZER).cos());
                }
            }
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            let m = m.max(0.0);
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if self.gest != 1.0 {
            let v = r.max(g).max(b);
            r = 0.0f64.max(v - (v - r) * self.gest);
            g = 0.0f64.max(v - (v - g) * self.gest);
            b = 0.0f64.max(v - (v - b) * self.gest);
        }
        if self.vib != 0.0 {
            let (_, s, _) = _hsv(r, g, b);
            let m = 1.0 + self.vib * (1.0 - s.min(1.0)).powi(2) * (1.0 - 0.5 * skora_waga(r, g, b));
            let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
            r = y + (r - y) * m;
            g = y + (g - y) * m;
            b = y + (b - y) * m;
        }
        if let Some(look) = &self.look {
            let (lr, lg, lb) = look.f(r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0));
            r = r + self.sila * (lr - r);
            g = g + self.sila * (lg - g);
            b = b + self.sila * (lb - b);
        }
        if self.skora != 0.0 {
            let sw = skora_waga(r0, g0, b0);
            if sw > 0.0 {
                let w = self.skora * sw;
                let v = (self.skora / 0.6).min(1.0) * (3.0 * sw).min(1.0);
                let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
                let mut cb = b - y;
                let mut cr = r - y;
                let y0 = 0.2126 * r0 + 0.7152 * g0 + 0.0722 * b0;
                let cb0 = b0 - y0;
                let cr0 = r0 - y0;
                let d = cr.atan2(cb) - cr0.atan2(cb0);
                let d = (d + std::f64::consts::PI).rem_euclid(2.0 * std::f64::consts::PI) - std::f64::consts::PI;
                let cs = (-d * w).cos();
                let sn = (-d * w).sin();
                let ncb = cb * cs - cr * sn;
                let ncr = cb * sn + cr * cs;
                cb = ncb;
                cr = ncr;
                let c = cb.hypot(cr);
                let cmax = cb0.hypot(cr0) * (1.0 + SKORA_CHROMA);
                if c > cmax {
                    let k = 1.0 - v * (1.0 - cmax / c);
                    cb *= k;
                    cr *= k;
                }
                let mut y = y;
                if y < y0 - SKORA_JASNOSC {
                    y += v * (y0 - SKORA_JASNOSC - y);
                }
                r = y + cr;
                b = y + cb;
                g = (y - 0.2126 * r - 0.0722 * b) / 0.7152;
            }
        }
        (r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0))
    }
}

/// `_kolor_punkt(k)`.
pub(crate) fn _kolor_punkt(k: Option<&Dane>, ctx: &Kontekst) -> Option<KolorPunkt> {
    let k = k?;
    KolorPunkt::nowy(k, ctx)
}

type KluczLook = (String, i64, i64);
type WpisLook = (KluczLook, Arc<FunkcjaPunktowa>);

static CACHE_LOOK: LazyLock<Mutex<VecDeque<WpisLook>>> = LazyLock::new(|| Mutex::new(VecDeque::new()));

/// `_look_fn_plik(path, _mtime, _size)` z pamięcią 32 ostatnich.
pub(crate) fn _look_fn_plik(path: &Path, mtime: i64, size: i64, ctx: &Kontekst) -> Result<Arc<FunkcjaPunktowa>, Blad> {
    let klucz = (tekst_sciezki(path), mtime, size);
    let z_pamieci = CACHE_LOOK.lock();
    if let Ok(cache) = z_pamieci
        && let Some((_, f)) = cache.iter().find(|(k, _)| *k == klucz)
    {
        return Ok(f.clone());
    }
    let wynik = if sufiks_sciezki(path).eq_ignore_ascii_case(".cube") {
        let (n, lut) = kolor_cube_wczytaj(path)?;
        Arc::new(FunkcjaPunktowa::Lut { n, lut })
    } else {
        let tekst = czytaj_tekst(path)?;
        let rec = json_wczytaj(&tekst)?;
        let grade_we = rec
            .get("grade")
            .filter(|x| x.prawda())
            .cloned()
            .unwrap_or_else(Dane::pusty);
        let mut grade = IndexMap::new();
        if let Some(m) = grade_we.jako_dict() {
            for (k, v) in m {
                if k != "look" && k != "wykonczenie" {
                    grade.insert(k.clone(), v.clone());
                }
            }
        }
        let k = kolor_norm(Some(&Dane::Dict(grade)));
        let f = match k.as_ref().and_then(|k| _kolor_punkt(Some(k), ctx)) {
            Some(kp) => FunkcjaPunktowa::Kolor(Box::new(kp)),
            None => FunkcjaPunktowa::Tozsama,
        };
        Arc::new(f)
    };
    let z_pamieci = CACHE_LOOK.lock();
    if let Ok(mut cache) = z_pamieci {
        if cache.len() >= 32 {
            cache.pop_front();
        }
        cache.push_back((klucz, wynik.clone()));
    }
    Ok(wynik)
}

/// `_look_fn(nazwa)`.
pub fn _look_fn(nazwa: &str, ctx: &Kontekst) -> Option<Arc<FunkcjaPunktowa>> {
    let p = kolor_look_plik(nazwa, ctx)?;
    let st = fs::metadata(&p).ok()?;
    let mtime = st
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_nanos() as i64)
        .unwrap_or(0);
    let size = st.len() as i64;
    _look_fn_plik(&p, mtime, size, ctx).ok()
}

/// `kolor_lut(raw, n)`.
pub(crate) fn kolor_lut(raw: Option<&Dane>, n: usize, ctx: &Kontekst) -> Option<Lut3D> {
    let k = kolor_norm(raw)?;
    let f = _kolor_punkt(Some(&k), ctx)?;
    let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let mut out = Vec::with_capacity(n * n * n);
    for b in &s {
        for g in &s {
            for r in &s {
                out.push(f.f(*r, *g, *b));
            }
        }
    }
    Some(out)
}

fn calkowite_na_float(d: &mut Dane) {
    match d {
        Dane::Int(i) => *d = Dane::Float(*i as f64),
        Dane::List(l) | Dane::Tuple(l) => l.iter_mut().for_each(calkowite_na_float),
        Dane::Dict(m) => m.values_mut().for_each(calkowite_na_float),
        _ => {}
    }
}

/// `kolor_klucz(raw)`.
pub(crate) fn kolor_klucz(raw: Option<&Dane>, ctx: &Kontekst) -> Option<String> {
    let mut k = kolor_norm(raw)?;
    if let Dane::Dict(m) = &mut k {
        m.shift_remove("wykonczenie");
        if ctx.eksport_panelu {
            if let Some(krzywe) = m.get_mut("krzywe") {
                calkowite_na_float(krzywe);
            }
            if let Some(Dane::Dict(look)) = m.get_mut("look")
                && let Some(sila) = look.get_mut("sila")
            {
                calkowite_na_float(sila);
            }
        }
    }
    let lk = k.get("look").filter(|x| x.jako_dict().is_some());
    let p = lk
        .and_then(|lk| lk.get("nazwa"))
        .and_then(Dane::as_str)
        .and_then(|n| kolor_look_plik(n, ctx));
    let znacznik = match p {
        Some(p) => {
            let st = fs::metadata(&p).ok()?;
            Dane::List(vec![
                Dane::Str(tekst_sciezki(&p)),
                Dane::Int(czas_mtime_ns(&st).unwrap_or(0)),
                Dane::Int(st.len() as i64),
            ])
        }
        None => Dane::Null,
    };
    let dane = Dane::List(vec![Dane::Int(KOLOR_WERSJA), k, znacznik]);
    let tekst = dumps(&json_z_dane(&dane), true, true, None);
    Some(sha256_hex(tekst.as_bytes())[..20].to_owned())
}

/// Plik LUT z korekcją koloru albo `None`, gdy nic nie zmienia obrazu. Nieudany zapis to błąd: bez niego film
/// wychodziłby po cichu bez kolorów z edytora.
pub(crate) fn kolor_lut_plik(raw: Option<&Dane>, katalog: Option<&Path>, ctx: &Kontekst) -> Result<Option<PathBuf>, Blad> {
    let Some(klucz) = kolor_klucz(raw, ctx) else {
        return Ok(None);
    };
    let d = match katalog {
        Some(k) => k.to_path_buf(),
        None => match std::env::var_os("JARVO_KOLOR_CACHE") {
            Some(v) if !v.is_empty() => system::pathlib(&v),
            _ => tempdir().join("jarvo-kolor"),
        },
    };
    let p = d.join(format!("{klucz}.cube"));
    if p.is_file() {
        return Ok(Some(p));
    }
    let Some(lut) = kolor_lut(raw, KOLOR_LUT_N, ctx) else {
        return Ok(None);
    };
    let tekst = kolor_cube_tekst(&lut, KOLOR_LUT_N, &klucz);
    fs::create_dir_all(&d)
        .map_err(|e| Blad::systemu(e, &d))
        .and_then(|()| zapisz_atomowo(&p, &tekst))
        .map_err(|e| match e {
            Blad::System { zrodlo: e, .. } if ctx.eksport_panelu => blad_wartosc(format!(
                "Nie udało się zapisać kolorów filmu: {e} / Could not save the film colors: {e}"
            )),
            e => e,
        })?;
    Ok(Some(p))
}

/// `kolor_lut_png(raw, n)`.
pub(crate) fn kolor_lut_png(raw: Option<&Dane>, n: usize, ctx: &Kontekst) -> Vec<u8> {
    let s: Vec<f64> = (0..n).map(|i| i as f64 / (n - 1) as f64).collect();
    let lut = kolor_lut(raw, n, ctx).unwrap_or_else(|| {
        let mut v = Vec::with_capacity(n * n * n);
        for b in &s {
            for g in &s {
                for r in &s {
                    v.push((*r, *g, *b));
                }
            }
        }
        v
    });
    let mut ihdr = Vec::with_capacity(13);
    ihdr.extend_from_slice(&((n * n) as u32).to_be_bytes());
    ihdr.extend_from_slice(&(n as u32).to_be_bytes());
    ihdr.extend_from_slice(&[8, 2, 0, 0, 0]);
    let mut surowe = Vec::with_capacity(n * (1 + n * n * 3));
    for g in 0..n {
        surowe.push(0);
        for b in 0..n {
            for r in 0..n {
                let idx = r + n * g + n * n * b;
                let (rr, gg, bb) = lut[idx];
                for v in [rr, gg, bb] {
                    surowe.push((v * 255.0 + 0.5).floor().clamp(0.0, 255.0) as u8);
                }
            }
        }
    }
    png_zrob(&ihdr, &zlib_stored(&surowe))
}

/// `_sciezka_filtra(p)`.
pub(crate) fn _sciezka_filtra(p: &Path) -> Result<String, Blad> {
    let s = if cfg!(windows) { as_posix(p) } else { tekst_sciezki(p) };
    if s.contains('\'') {
        return Err(blad_wartosc(format!("apostrof w ścieżce: {s}")));
    }
    Ok(format!("'{}'", s.replace(':', "\\:")))
}

/// `kolor_wykonczenie(wyk, etykieta, bok)`.
pub(crate) fn kolor_wykonczenie(wyk: Option<&Dane>, etykieta: &str, bok: i64) -> String {
    let w = wyk.filter(|x| x.jako_dict().is_some());
    let e = etykieta;
    let mut out = Vec::new();
    let ostrosc = w.map_or(0.0, |w| float_or(w.get("ostrosc"), 0.0));
    if ostrosc > 0.0 {
        out.push(format!("cas=strength={}", _f(0.6 * ostrosc)));
    } else if ostrosc < 0.0 {
        out.push(format!("gblur=sigma={}", _f(-ostrosc * bok as f64 / 540.0)));
    }
    {
        let win = w.map_or(0.0, |w| float_or(w.get("winieta"), 0.0));
        if win != 0.0 {
            let k = WINIETA_ROG * win;
            let d = format!(
                "hypot(2*(X+0.5)/W-1,((Y+0.5)/H-{WINIETA_Y0})/{})/sqrt(2)",
                1.0 - WINIETA_Y0
            );
            let m = format!("65535*(1-{}*pow(min(1,{d}),2.5))", _f(k));
            let n = WINIETA_MASKA;
            out.push(format!(
                "split[{e}w0][{e}w1];[{e}w1]trim=end_frame=1,split[{e}w7][{e}w8];\
[{e}w7]scale={n}:{n}:flags=neighbor,format=gbrp16le,geq=r='{m}':g='{m}':b='{m}'[{e}w2];\
[{e}w2][{e}w8]scale2ref=flags=bilinear[{e}w3][{e}w4];[{e}w4]nullsink;[{e}w3]format=gbrp16le[{e}w5];\
[{e}w0]format=gbrp16le[{e}w6];[{e}w6][{e}w5]blend=all_mode=multiply"
            ));
        }
    }
    {
        let posw = w.map_or(0.0, |w| float_or(w.get("poswiata"), 0.0));
        if posw != 0.0 {
            let s = POSWIATA_SKALA;
            let op = posw;
            out.push(format!(
                "split[{e}p0][{e}p1];[{e}p1]colorlevels=rimin=0.75:gimin=0.75:bimin=0.75,\
scale=iw/{s}:ih/{s}:flags=area,format=gbrp16le,gblur=sigma={},colorchannelmixer=rr={}:gg={}:bb={}[{e}p2];\
[{e}p2][{e}p0]scale2ref=flags=bilinear[{e}p3][{e}p4];[{e}p3]format=gbrp16le[{e}p5];\
[{e}p4]format=gbrp16le[{e}p6];[{e}p6][{e}p5]blend=all_mode=screen",
                _f(bok as f64 / 16.0 / s),
                _f(op),
                _f(op),
                _f(op)
            ));
        }
    }
    {
        let deb = w.map_or(0.0, |w| float_or(w.get("deband"), 0.0));
        if deb != 0.0 {
            out.push(format!(
                "split[{e}d0][{e}d1];[{e}d1]deband=1thr=0.015:2thr=0.015:3thr=0.015:range=16:blur=1,format=gbrp16le[{e}d2];\
[{e}d0]format=gbrp16le[{e}d3];[{e}d3][{e}d2]mix=inputs=2:weights='{} {}'",
                _f(1.0 - deb),
                _f(deb)
            ));
        }
    }
    {
        let ziarno = w.map_or(0.0, |w| float_or(w.get("ziarno"), 0.0));
        if ziarno != 0.0 {
            let s = zaokraglij_do_int(ziarno * 14.0).max(1);
            out.push(format!("gblur=sigma=0.4,format=yuv444p16le,noise=c0s={s}:c0f=t"));
        }
    }
    out.join(",")
}

/// `kolor_filter(raw, etykieta, bok)`.
pub(crate) fn kolor_filter(raw: Option<&Dane>, etykieta: &str, bok: i64, ctx: &Kontekst) -> Result<String, Blad> {
    let Some(k) = kolor_norm(raw) else {
        return Ok(String::new());
    };
    let lut = kolor_lut_plik(Some(&k), None, ctx)?;
    let wyk = kolor_wykonczenie(k.get("wykonczenie"), etykieta, bok);
    if lut.is_none() && wyk.is_empty() {
        return Ok(String::new());
    }
    let mut czesci = vec!["format=gbrp16le".to_owned()];
    if let Some(lut) = lut {
        czesci.push(format!("lut3d=file={}:interp=tetrahedral", _sciezka_filtra(&lut)?));
    }
    if !wyk.is_empty() {
        czesci.push(wyk);
    }
    Ok(czesci.join(","))
}

/// `kolor_wejscie(raw, sdr)`.
pub(crate) fn kolor_wejscie(raw: Option<&Dane>, sdr: &str) -> String {
    let w = kolor_norm(raw)
        .and_then(|k| k.get("wejscie").cloned())
        .and_then(|x| x.as_str().map(ToOwned::to_owned));
    if matches!(w.as_deref(), Some("rec709") | Some("log")) {
        return String::new();
    }
    if matches!(w.as_deref(), Some("hlg") | Some("pq")) && sdr.is_empty() {
        let trc = if w.as_deref() == Some("hlg") {
            "arib-std-b67"
        } else {
            "smpte2084"
        };
        let h = Dane::slownik([
            ("rodzaj", Dane::Str(w.unwrap_or_default())),
            ("tonemap", Dane::Bool(true)),
            ("trc", Dane::Str(trc.to_owned())),
            ("prim", Dane::Str("bt2020".to_owned())),
            ("mat", Dane::Str("bt2020nc".to_owned())),
            ("range", Dane::Str("tv".to_owned())),
            ("uwaga", Dane::Null),
        ]);
        return sdr_filter(Some(&h));
    }
    sdr.to_owned()
}

/// `kolor_lancuch(raw, sdr, bok, etykieta)`.
pub(crate) fn kolor_lancuch(raw: Option<&Dane>, sdr: &str, bok: i64, etykieta: &str, ctx: &Kontekst) -> Result<String, Blad> {
    let mut hd = kolor_wejscie(raw, sdr);
    let kol = kolor_filter(raw, etykieta, bok, ctx)?;
    if !kol.is_empty() && !hd.is_empty() {
        hd = sdr_16bit(&hd);
    }
    let mut czesci = Vec::new();
    if !hd.is_empty() {
        czesci.push(hd);
    }
    if !kol.is_empty() {
        czesci.push(kol);
    }
    Ok(czesci.join(","))
}

/// `kolor_scopes_vf(raw, sdr)`.
pub(crate) fn kolor_scopes_vf(raw: Option<&Dane>, sdr: &str, ctx: &Kontekst) -> Result<String, Blad> {
    let g = kolor_lancuch(raw, sdr, 360, "k", ctx)?;
    let g_part = if g.is_empty() { String::new() } else { format!(",{g}") };
    Ok(format!(
        "scale=-2:360:flags=area{g_part},format=gbrp,split=4[o][a][b][c];\
[o]scale=640:360:force_original_aspect_ratio=decrease,pad=640:360:(ow-iw)/2:(oh-ih)/2[o2];\
[a]format=yuv444p,waveform=components=1:graticule=green:flags=numbers+dots:intensity=0.2,scale=640:360[w];\
[b]waveform=display=parade:components=7:graticule=green:flags=numbers:intensity=0.2:bgopacity=0,scale=640:360[p];\
[c]format=yuv444p,vectorscope=mode=color3:graticule=color:flags=name,scale=360:360,pad=640:360:140:0[v];\
[o2][w][p][v]xstack=inputs=4:layout=0_0|w0_0|0_h0|w0_h0"
    ))
}

/// `kolor_pomiar_cmd(src, a, b, ffmpeg, sdr)`.
pub(crate) fn kolor_pomiar_cmd(src: &Path, a: f64, b: f64, ffmpeg: &str, sdr: &str) -> Vec<String> {
    if media_kind(src) == Some("image") {
        return vec![
            ffmpeg.to_owned(),
            "-nostdin".to_owned(),
            "-hide_banner".to_owned(),
            "-nostats".to_owned(),
            "-loglevel".to_owned(),
            "info".to_owned(),
            "-i".to_owned(),
            tekst_sciezki(src),
            "-vf".to_owned(),
            "scale=320:-2,signalstats,metadata=print".to_owned(),
            "-frames:v".to_owned(),
            "1".to_owned(),
            "-f".to_owned(),
            "null".to_owned(),
            "-".to_owned(),
        ];
    }
    let d = 0.1f64.max(b - a);
    let fps = 4.0f64.min(0.5f64.max(12.0 / d));
    let sdr_czesc = if sdr.is_empty() {
        String::new()
    } else {
        format!("{sdr},")
    };
    let vf = format!("fps={fps:.3},scale=320:-2,{sdr_czesc}signalstats,metadata=print");
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
        "-loglevel".to_owned(),
        "info".to_owned(),
        "-ss".to_owned(),
        _f(a),
        "-t".to_owned(),
        _f(d),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vf".to_owned(),
        vf,
        "-an".to_owned(),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

/// `kolor_z_pomiaru(log)`.
pub(crate) fn kolor_z_pomiaru(log: &str) -> Option<Dane> {
    let mut v: HashMap<&str, Vec<f64>> = HashMap::new();
    for k in ["YAVG", "YLOW", "YHIGH", "SATAVG"] {
        v.insert(k, Vec::new());
    }
    for m in RE_POMIAR.captures_iter(log) {
        let k = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let x = m.get(2).and_then(|x| x.as_str().parse::<f64>().ok()).unwrap_or(0.0);
        if let Some(lista) = v.get_mut(k) {
            lista.push(x);
        }
    }
    if v.values().any(|x| x.is_empty()) {
        return None;
    }
    let sr = |k: &str| -> f64 {
        let l = v.get(k).unwrap();
        l.iter().sum::<f64>() / l.len() as f64
    };
    let y = (sr("YAVG") - 16.0) / 219.0;
    let zakres = (sr("YHIGH") - sr("YLOW")) / 219.0;
    let sat = sr("SATAVG");
    let jas = if y < 0.40 {
        zaokraglij_do_int((0.45 - y) / 0.2 * 100.0).min(30)
    } else if y > 0.62 {
        zaokraglij_do_int((0.58 - y) / 0.2 * 100.0).max(-15)
    } else {
        0
    };
    let kon = if zakres < 0.55 {
        zaokraglij_do_int((0.62 / zakres.max(0.2) - 1.0) / 0.35 * 100.0).min(30)
    } else {
        0
    };
    let nas = if sat < 14.0 {
        15
    } else if sat > 55.0 {
        -10
    } else {
        0
    };
    let kol = Dane::slownik([
        ("brightness", Dane::Int(jas)),
        ("contrast", Dane::Int(kon)),
        ("saturation", Dane::Int(nas)),
    ]);
    let color = kolor_norm(Some(&kol)).unwrap_or(Dane::Null);
    Some(Dane::slownik([
        ("color", color),
        (
            "pomiar",
            Dane::slownik([
                ("jasnosc", Dane::Float(zaokraglij(y, 3))),
                ("rozpietosc", Dane::Float(zaokraglij(zakres, 3))),
                ("nasycenie", Dane::Float(zaokraglij(sat, 1))),
            ]),
        ),
    ]))
}

/// `glos_filter(poziom, tlo)`.
pub(crate) fn glos_filter(poziom: Option<&str>, tlo: Option<f64>) -> String {
    let Some(poziom) = poziom else {
        return String::new();
    };
    if !GLOS.contains(&poziom) {
        return String::new();
    }
    if poziom == "lekki" {
        return "highpass=f=80,acompressor=threshold=-18dB:ratio=2:attack=5:release=80:makeup=1.4".to_owned();
    }
    let t = tlo.unwrap_or(GLOS_TLO);
    let nf = |o: f64| -> i64 { zaokraglij_do_int(t + o).clamp(-80, -20) };
    let prog = format!("{:.5}", 10f64.powf((t + 6.0) / 20.0));
    let c1 = "acompressor=threshold=-18dB:ratio=3:attack=5:release=80:makeup=2";
    if poziom == "sredni" {
        format!(
            "highpass=f=80,deesser=i=0.4,afftdn=nr=20:nf={},agate=threshold={prog}:ratio=2:range=0.35:attack=5:release=250,{c1}",
            nf(6.0)
        )
    } else {
        format!(
            "highpass=f=80,deesser=i=0.4,afftdn=nr=25:nf={},agate=threshold={prog}:ratio=3:range=0.18:attack=5:release=250,{c1},deesser=i=0.6,acompressor=threshold=-24dB:ratio=4:attack=5:release=120:makeup=3,alimiter=limit=0.891251:level=disabled",
            nf(12.0)
        )
    }
}

/// `glos_opoznienie(poziom)`.
pub(crate) fn glos_opoznienie(poziom: Option<&str>) -> f64 {
    if matches!(poziom, Some("sredni") | Some("mocny")) {
        GLOS_OPOZNIENIE
    } else {
        0.0
    }
}

/// `glos_auto(tlo)`.
pub fn glos_auto(tlo: Option<f64>) -> String {
    match tlo {
        None => "sredni".to_owned(),
        Some(t) if t <= -60.0 => "lekki".to_owned(),
        Some(t) if t > -42.0 => "mocny".to_owned(),
        Some(_) => "sredni".to_owned(),
    }
}

/// `szum_cmd(src, ffmpeg, a, d)`.
pub fn szum_cmd(src: &Path, ffmpeg: &str, a: f64, d: f64) -> Vec<String> {
    let n = zaokraglij_do_int(48000.0 * SZUM_OKNO);
    let af = format!(
        "aresample=48000,highpass=f=80,asetnsamples=n={n}:p=0,astats=metadata=1:reset=1:measure_perchannel=none:measure_overall=RMS_level,ametadata=print:key=lavfi.astats.Overall.RMS_level"
    );
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-nostats".to_owned(),
        "-loglevel".to_owned(),
        "info".to_owned(),
        "-ss".to_owned(),
        _f(0.0f64.max(a)),
        "-t".to_owned(),
        _f(SZUM_MAX.min(0.5f64.max(d))),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-map".to_owned(),
        "0:a:0".to_owned(),
        "-af".to_owned(),
        af,
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

/// `szum_z_logu(log)`.
pub fn szum_z_logu(log: &str) -> Option<f64> {
    let mut v: Vec<f64> = RE_SZUM
        .captures_iter(log)
        .filter_map(|m| m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()))
        .filter(|x| *x > -90.0)
        .collect();
    v.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    if v.len() < 10 {
        return None;
    }
    Some(zaokraglij(v[v.len() / 10], 1))
}

/// `szum_zakresy(p)`.
pub fn szum_zakresy(p: &Dane) -> Dane {
    let mut zak: IndexMap<String, [f64; 2]> = IndexMap::new();
    for x in lista_albo_pusta(p.get("clips"))
        .into_iter()
        .chain(lista_albo_pusta(p.get("audio")))
    {
        if glos_opoznienie(x.get("voice").and_then(Dane::as_str)) != 0.0 {
            let src = tekst_opcji(x.get("src"));
            let a = float_or(x.get("in"), 0.0);
            let b = float_or(x.get("out"), 0.0);
            let z = zak.entry(src).or_insert([a, b]);
            z[0] = z[0].min(a);
            z[1] = z[1].max(b);
        }
    }
    let mut out = IndexMap::new();
    for (s, [a, b]) in zak {
        let od = 0.0f64.max(a - 30.0);
        out.insert(
            s,
            Dane::Tuple(vec![Dane::Float(od), Dane::Float(SZUM_MAX.min(b - od + 30.0))]),
        );
    }
    Dane::Dict(out)
}

/// `glos_wejscie(od, dl, poziom, tlo)`.
pub(crate) fn glos_wejscie(od: f64, dl: f64, poziom: Option<&str>, tlo: Option<f64>) -> (Vec<String>, String) {
    let z = GLOS_ZAPAS.min(0.0f64.max(od));
    let lat = glos_opoznienie(poziom);
    (
        vec!["-ss".to_owned(), _f(od - z), "-t".to_owned(), _f(dl + z + lat + 0.05)],
        format!(
            "{},atrim=start={},asetpts=PTS-STARTPTS",
            glos_filter(poziom, tlo),
            _f(z + lat)
        ),
    )
}

/// `glos_probka_cmd(...)`.
pub fn glos_probka_cmd(
    src: &Path,
    a: f64,
    d: f64,
    poziom: Option<&str>,
    tlo: Option<f64>,
    out: &Path,
    ffmpeg: &str,
) -> Vec<String> {
    let (wej, ch) = glos_wejscie(a, d, poziom, tlo);
    let mut wynik = vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
    ];
    wynik.extend(wej);
    wynik.extend([
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-map".to_owned(),
        "0:a:0".to_owned(),
        "-af".to_owned(),
        format!("asetpts=PTS-STARTPTS,{ch},atrim=duration={}", _f(d)),
        "-c:a".to_owned(),
        "libmp3lame".to_owned(),
        "-b:a".to_owned(),
        "160k".to_owned(),
        tekst_sciezki(out),
    ]);
    wynik
}

/// `blur_filter(W, H, i)`.
pub(crate) fn blur_filter(w: i64, h: i64, i: usize) -> String {
    let r = 2.max(zaokraglij_do_int(w.min(h) as f64 * 0.022));
    format!(
        "split[bg{i}][fg{i}];[bg{i}]scale={w}:{h}:force_original_aspect_ratio=increase,crop={w}:{h},boxblur={r}:2,eq=brightness=-0.08[bb{i}];\
[fg{i}]scale={w}:{h}:force_original_aspect_ratio=decrease[ff{i}];[bb{i}][ff{i}]overlay=(W-w)/2:(H-h)/2"
    )
}

/// `rozmycie_przejscia(i, L, F, smax, glowa, ogon)`.
pub(crate) fn rozmycie_przejscia(i: usize, l: f64, f: i64, smax: f64, glowa: f64, ogon: f64) -> String {
    let mut cmds: Vec<(f64, f64)> = Vec::new();
    let mut okna: Vec<String> = Vec::new();
    if glowa != 0.0 {
        let n = 1.max(zaokraglij_do_int(glowa * f as f64));
        for k in 0..=n {
            cmds.push((k as f64 / f as f64, smax * (1.0 - k as f64 / n as f64)));
        }
        okna.push(format!("between(t,0,{})", _f(glowa)));
    }
    if ogon != 0.0 {
        let n = 1.max(zaokraglij_do_int(ogon * f as f64));
        let t0 = l - ogon;
        for k in 0..=n {
            cmds.push((t0 + k as f64 / f as f64, smax * k as f64 / n as f64));
        }
        okna.push(format!("between(t,{},{})", _f(t0), _f(l + 1.0)));
    }
    let lista = cmds
        .iter()
        .map(|(t, s)| format!("{t:.4} gblur@pb{i} sigma {s:.2}"))
        .collect::<Vec<_>>()
        .join(";");
    format!(",sendcmd=c='{lista}',gblur@pb{i}=sigma=0:enable='{}'", okna.join("+"))
}

/// `maska_dir(video)`.
pub(crate) fn maska_dir(video: &Path) -> PathBuf {
    z_nazwa(video, &format!("{}.maska", rdzen_sciezki(video)))
}

/// `_k3(x, d)`.
pub(crate) fn _k3(x: Option<&Dane>, d: f64) -> String {
    match x {
        Some(v) if !matches!(v, Dane::Null) => match float_z_dane(v) {
            Ok(f) => format!("{f:.3}"),
            Err(_) => format!("{d:.3}"),
        },
        _ => format!("{d:.3}"),
    }
}

/// `maska_klucz(p)`.
pub(crate) fn maska_klucz(p: &Dane) -> String {
    let mut parts = Vec::new();
    for c in lista_albo_pusta(p.get("clips")) {
        let fit = c
            .get("fit")
            .and_then(Dane::as_str)
            .filter(|x| *x == "cover" || *x == "blur")
            .unwrap_or("contain");
        let kadr = if fit == "cover" {
            format!(
                ",{},{},{}",
                _k3(c.get("fx"), 0.5),
                _k3(c.get("fy"), 0.5),
                _k3(c.get("zoom"), 1.0)
            )
        } else {
            String::new()
        };
        parts.push(format!(
            "{}|{}|{}|{}|{fit}{kadr}",
            tekst_opcji(c.get("src")),
            _k3(c.get("in"), 0.0),
            _k3(c.get("out"), 0.0),
            _k3(c.get("speed"), 1.0)
        ));
    }
    let cv = p
        .get("canvas")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let w = cv
        .get("w")
        .filter(|x| x.prawda())
        .map(|x| int_or(Some(x), 0))
        .unwrap_or(0);
    let h = cv
        .get("h")
        .filter(|x| x.prawda())
        .map(|x| int_or(Some(x), 0))
        .unwrap_or(0);
    format!("{}#{w}x{h}@{}", parts.join(";"), _k3(cv.get("fps"), 30.0))
}

/// `maska_indeks(video, raw)`.
pub(crate) fn maska_indeks(video: &Path, raw: &Dane) -> Option<Dane> {
    let tekst = czytaj_tekst(&maska_dir(video).join("indeks.json")).ok()?;
    let idx = json_wczytaj(&tekst).ok()?;
    let id = idx.jako_dict()?;
    let cv = raw
        .get("canvas")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let klucz_ok = id.get("klucz").is_some_and(|k| k.rownosc(&Dane::Str(maska_klucz(raw))));
    if !klucz_ok || _k3(id.get("fps"), 0.0) != _k3(cv.get("fps"), 30.0) {
        return None;
    }
    Some(idx)
}

fn int_truthy(v: Option<&Dane>, dom: i64) -> i64 {
    v.filter(|x| x.prawda()).map(|x| int_or(Some(x), dom)).unwrap_or(dom)
}

/// `maska_concat(video, raw, p, tmpdir)`.
pub fn maska_concat(video: &Path, raw: &Dane, p: &Dane, tmpdir: &Path) -> Result<Option<PathBuf>, Blad> {
    let typo = p.get("typo").filter(|x| x.prawda());
    let mut tyl = Vec::new();
    if let Some(t) = typo {
        for b in lista_albo_pusta(t.get("bloki")) {
            if typo_warstwy(&b).contains(&"tyl") {
                tyl.push(b);
            }
        }
    }
    let idx = if tyl.is_empty() { None } else { maska_indeks(video, raw) };
    let Some(idx) = idx.filter(Dane::prawda) else {
        return Ok(None);
    };
    let f = float_or(p.get("canvas").and_then(|c| c.get("fps")), 30.0);
    let d = maska_dir(video);
    let mut jest: HashSet<i64> = HashSet::new();
    for k in lista_albo_pusta(idx.get("klatki")) {
        if matches!(k, Dane::Int(_) | Dane::Float(_)) {
            jest.insert(int_or(Some(&k), 0));
        }
    }
    let n = 1.max(zaokraglij_do_int(float_or(p.get("duration"), 0.0) * f)) as usize;
    let mut w = vec![false; n];
    for b in &tyl {
        let start = (float_or(b.get("start"), 0.0) * f) as i64;
        let end = zaokraglij_do_int(float_or(b.get("end"), 0.0) * f) + 1;
        for k in start.max(0)..end.min(n as i64) {
            let png = d.join(format!("k{k:06}.png"));
            w[k as usize] = jest.contains(&k) && png.is_file();
        }
    }
    if w.iter().all(|x| !*x) {
        return Ok(None);
    }
    let mut segs: Vec<(f64, Option<PathBuf>)> = Vec::new();
    for (k, on) in w.iter().enumerate() {
        let png = if *on {
            Some(d.join(format!("k{k:06}.png")))
        } else {
            None
        };
        if png.is_none()
            && let Some(last) = segs.last_mut()
            && last.1.is_none()
        {
            last.0 += 1.0 / f;
            continue;
        }
        segs.push((1.0 / f, png));
    }
    let blank = blank_png(
        &tmpdir.join("maska-pusta.png"),
        int_truthy(idx.get("w"), 32),
        int_truthy(idx.get("h"), 32),
    )?;
    typo_concat(&segs, &blank, &tmpdir.join("maska.ffconcat"))
}

/// `xfade_graph(tr, dlug, F)`.
pub(crate) fn xfade_graph(tr: &[Dane], dlug: &[f64], f: i64) -> Vec<String> {
    let mut grupy: Vec<Vec<usize>> = vec![vec![0]];
    for i in 1..dlug.len() {
        if tr.get(i - 1).is_some_and(Dane::prawda) {
            grupy.push(vec![i]);
        } else if let Some(ostatnia) = grupy.last_mut() {
            ostatnia.push(i);
        }
    }
    let mut graph = Vec::new();
    let mut cur: Option<(String, String)> = None;
    let mut cur_len = 0.0;
    for (g, idx) in grupy.iter().enumerate() {
        let (lv, la) = if idx.len() == 1 {
            (format!("v{}", idx[0]), format!("a{}", idx[0]))
        } else {
            let wejscia: String = idx.iter().map(|i| format!("[v{i}][a{i}]")).collect();
            graph.push(format!("{wejscia}concat=n={}:v=1:a=1[gq{g}][ga{g}]", idx.len()));
            graph.push(format!("[gq{g}]fps={f}[gv{g}]"));
            (format!("gv{g}"), format!("ga{g}"))
        };
        let glen: f64 = idx.iter().map(|i| dlug[*i]).sum();
        let Some((cur0, cur1)) = cur.clone() else {
            cur = Some((lv, la));
            cur_len = glen;
            continue;
        };
        let t = tr
            .get(idx[0] - 1)
            .filter(|x| x.jako_dict().is_some())
            .cloned()
            .unwrap_or_else(Dane::pusty);
        let typ = t.get("type").and_then(Dane::as_str).unwrap_or("fade");
        let typ = if typ == "blur" { "fade" } else { typ };
        let d = float_or(t.get("d"), 0.0);
        let (ov, oa) = if g + 1 == grupy.len() {
            ("vc".to_owned(), "ac".to_owned())
        } else {
            (format!("xv{g}"), format!("xa{g}"))
        };
        graph.push(format!(
            "[{cur0}][{lv}]xfade=transition={typ}:duration={}:offset={}[{ov}]",
            _f(d),
            _f(cur_len - d)
        ));
        graph.push(format!("[{cur1}][{la}]acrossfade=d={}:c1=tri:c2=tri[{oa}]", _f(d)));
        cur = Some((ov, oa));
        cur_len = cur_len + glen - d;
    }
    graph
}

/// Koder H.264 jednego polecenia ffmpeg.
#[derive(Debug, Clone)]
pub struct Koder {
    pub rodzaj: String,
    pub wejscie: Vec<String>,
    pub wyjscie: Vec<String>,
    pub koniec: String,
}

impl Koder {
    pub(crate) fn obraz(&self, lancuch: &str) -> String {
        [lancuch, &self.koniec]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(",")
    }
}

/// `przeplywnosc(w, h)`.
pub(crate) fn przeplywnosc(w: i64, h: i64) -> (f64, f64) {
    let k = (1.max(w * h) as f64 / (1920.0 * 1080.0)).powf(0.75);
    (
        zaokraglij(PRZEPLYWNOSC_1080.0 * k, 1).clamp(2.0, 40.0),
        zaokraglij(PRZEPLYWNOSC_1080.1 * k, 1).clamp(2.0, 40.0),
    )
}

/// `vaapi_qp(crf, preset)`.
pub(crate) fn vaapi_qp(crf: i64, preset: &str) -> i64 {
    let plus = match preset {
        "medium" => 2,
        "veryfast" => 4,
        "ultrafast" => 0,
        _ => 0,
    };
    crf + plus
}

/// `_vaapi_wyjscie(crf, preset, limity, wymiar)`.
pub(crate) fn _vaapi_wyjscie(crf: i64, preset: &str, limity: bool, wymiar: Option<(i64, i64)>) -> Vec<String> {
    let rc: Vec<String> = if let Some((w, h)) = wymiar.filter(|_| preset != "ultrafast") {
        let (cel, szczyt) = przeplywnosc(w, h);
        vec![
            "-rc_mode".to_owned(),
            "VBR".to_owned(),
            "-b:v".to_owned(),
            format!("{}M", py_g(cel)),
            "-maxrate".to_owned(),
            format!("{}M", py_g(szczyt)),
            "-bufsize".to_owned(),
            format!("{}M", py_g(2.0 * szczyt)),
        ]
    } else {
        vec![
            "-rc_mode".to_owned(),
            "CQP".to_owned(),
            "-qp".to_owned(),
            vaapi_qp(crf, preset).to_string(),
        ]
    };
    let mut out = vec!["-c:v".to_owned(), "h264_vaapi".to_owned()];
    out.extend(rc);
    if limity {
        out.extend(["-filter_threads".to_owned(), "2".to_owned()]);
    }
    out
}

/// `karty_vaapi()`.
pub(crate) fn karty_vaapi() -> Vec<String> {
    let d = Path::new("/dev/dri");
    if !d.is_dir() {
        return Vec::new();
    }
    let mut out = Vec::new();
    if let Ok(rd) = fs::read_dir(d) {
        for e in rd.flatten() {
            let nazwa = e.file_name();
            if nazwa.to_string_lossy().starts_with("renderD") {
                out.push(tekst_sciezki(&e.path()));
            }
        }
    }
    out.sort();
    out
}

/// `THREADS`/`ENC_LIMITS` z bieżącego otoczenia.
pub(crate) fn enc_limits() -> Vec<String> {
    let threads = std::env::var("JARVO_WIDEO_WATKI").unwrap_or_else(|_| "2".to_owned());
    vec![
        "-threads".to_owned(),
        threads,
        "-filter_threads".to_owned(),
        "2".to_owned(),
        "-x264-params".to_owned(),
        "rc-lookahead=10".to_owned(),
    ]
}

/// Tryb kodera z otoczenia (`JARVO_WIDEO_KODER`).
pub(crate) fn tryb_kodera() -> String {
    let raw = std::env::var(KODER_ENV)
        .ok()
        .filter(|x| !x.is_empty())
        .unwrap_or_else(|| "auto".to_owned());
    system::py_strip(&raw).to_lowercase()
}

/// `koder_wideo(...)` po wybraniu karty.
pub(crate) fn koder_wideo_z(
    crf: i64,
    preset: &str,
    limity: bool,
    wymiar: Option<(i64, i64)>,
    tryb: &str,
    karta: Option<&str>,
    enc: &[String],
) -> Result<Koder, Blad> {
    if !KODERY.contains(&tryb) {
        return Err(blad_wyjscie(format!(
            "{KODER_ENV}={}: dozwolone {}",
            system::repr_napisu(tryb),
            KODERY.join(" | ")
        )));
    }
    if let Some(karta) = karta {
        return Ok(Koder {
            rodzaj: "vaapi".to_owned(),
            wejscie: vec!["-vaapi_device".to_owned(), karta.to_owned()],
            wyjscie: _vaapi_wyjscie(crf, preset, limity, wymiar),
            koniec: VAAPI_KONIEC.to_owned(),
        });
    }
    let szczyt = match wymiar {
        Some((w, h)) if preset != "ultrafast" => przeplywnosc(w, h).1,
        _ => 0.0,
    };
    let mut wyjscie = vec![
        "-c:v".to_owned(),
        "libx264".to_owned(),
        "-preset".to_owned(),
        preset.to_owned(),
        "-crf".to_owned(),
        crf.to_string(),
        "-pix_fmt".to_owned(),
        "yuv420p".to_owned(),
    ];
    if szczyt != 0.0 {
        wyjscie.extend([
            "-maxrate".to_owned(),
            format!("{}M", py_g(szczyt)),
            "-bufsize".to_owned(),
            format!("{}M", py_g(2.0 * szczyt)),
        ]);
    }
    if limity {
        wyjscie.extend(enc.iter().cloned());
    }
    Ok(Koder {
        rodzaj: "cpu".to_owned(),
        wejscie: Vec::new(),
        wyjscie,
        koniec: String::new(),
    })
}

/// Pierwsza karta, na której h264_vaapi naprawdę koduje (raz na proces).
pub(crate) fn karta_vaapi() -> Option<String> {
    static KARTA: LazyLock<Mutex<Option<Option<String>>>> = LazyLock::new(|| Mutex::new(None));
    {
        let g = KARTA.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(w) = g.as_ref() {
            return w.clone();
        }
    }
    let wynik = (|| -> Option<String> {
        let ffmpeg = system::ktory(OsStr::new("ffmpeg"), None)?;
        let ffmpeg = ffmpeg.to_string_lossy().into_owned();
        for karta in karty_vaapi() {
            let mut args: Vec<String> = vec![
                ffmpeg.clone(),
                "-nostdin".to_owned(),
                "-hide_banner".to_owned(),
                "-loglevel".to_owned(),
                "error".to_owned(),
                "-vaapi_device".to_owned(),
                karta.clone(),
                "-f".to_owned(),
                "lavfi".to_owned(),
                "-i".to_owned(),
                "color=c=black:s=64x64:r=30:d=0.1".to_owned(),
                "-vf".to_owned(),
                VAAPI_KONIEC.to_owned(),
            ];
            args.extend(_vaapi_wyjscie(18, "medium", true, Some((1080, 1920))));
            args.extend(["-f".to_owned(), "null".to_owned(), "-".to_owned()]);
            let Ok(mut dziecko) = Command::new(&args[0])
                .args(&args[1..])
                .stdout(std::process::Stdio::null())
                .stderr(std::process::Stdio::null())
                .spawn()
            else {
                continue;
            };
            let start = Instant::now();
            let ok = loop {
                match dziecko.try_wait() {
                    Ok(Some(status)) => break status.success(),
                    Ok(None) if start.elapsed() < Duration::from_secs(30) => {
                        std::thread::sleep(Duration::from_millis(10));
                    }
                    _ => {
                        let _ = dziecko.kill();
                        let _ = dziecko.wait();
                        break false;
                    }
                }
            };
            if ok {
                return Some(karta);
            }
        }
        None
    })();
    let mut g = KARTA.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(w) = g.as_ref() {
        return w.clone();
    }
    *g = Some(wynik.clone());
    wynik
}

/// `koder_wideo(crf, preset, limity, wymiar)`: karta (VA-API) albo libx264, jak w `edytor.py`.
pub fn koder_wideo(crf: i64, preset: &str, limity: bool, wymiar: Option<(i64, i64)>) -> Result<Koder, Blad> {
    let tryb = tryb_kodera();
    let karta = if tryb == "auto" {
        karta_vaapi()
    } else if tryb == "vaapi" {
        Some(
            karty_vaapi()
                .into_iter()
                .next()
                .unwrap_or_else(|| KARTA_DOMYSLNA.to_owned()),
        )
    } else {
        None
    };
    let enc = enc_limits();
    koder_wideo_z(crf, preset, limity, wymiar, &tryb, karta.as_deref(), &enc)
}

/// Opcje `build_command`.
#[derive(Debug)]
pub struct OpcjeBuild<'a> {
    pub ffmpeg: &'a str,
    pub karaoke: Option<&'a Path>,
    pub typo: Option<&'a Dane>,
    pub maska: Option<&'a Path>,
    pub sdr: Option<&'a HashMap<String, String>>,
    pub szum: Option<&'a HashMap<String, f64>>,
}

/// `build_command(p, has_audio, text_pngs, out, ...)`.
pub fn build_command(
    p: &Dane,
    has_audio: &HashMap<String, bool>,
    text_pngs: &[PathBuf],
    out: &Path,
    opcje: &OpcjeBuild<'_>,
    kod: &Koder,
    ctx: &Kontekst,
) -> Result<Vec<String>, Blad> {
    let canvas = p.get("canvas").cloned().unwrap_or_else(Dane::pusty);
    let w = int_or(canvas.get("w"), 1920);
    let h = int_or(canvas.get("h"), 1080);
    let f = int_or(canvas.get("fps"), 30);
    let clips = lista_albo_pusta(p.get("clips"));
    let mut args = vec![
        opcje.ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-progress".to_owned(),
        "pipe:1".to_owned(),
        "-nostats".to_owned(),
    ];
    args.extend(kod.wejscie.iter().cloned());
    let mut graph: Vec<String> = Vec::new();
    let mut n = 0usize;
    let mut seg_labels = Vec::new();
    let tr: Vec<Dane> = match p.get("przejscia") {
        Some(Dane::List(l)) if !l.is_empty() => l.clone(),
        _ => vec![Dane::Null; clips.len()],
    };
    let jest_tr = tr.iter().any(Dane::prawda);
    let smax = 2.max(zaokraglij_do_int(w.min(h) as f64 / ROZMYCIE_PRZEJSCIA));
    let mut dlug: Vec<f64> = Vec::new();
    let mut mowa_klipow = false;
    for (i, c) in clips.iter().enumerate() {
        let sp = float_or(c.get("speed"), 1.0);
        let pre = if i > 0 {
            tr.get(i - 1)
                .filter(|x| x.prawda())
                .map(|x| float_or(x.get("d"), 0.0) / 2.0)
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let post = tr
            .get(i)
            .filter(|x| x.prawda())
            .map(|x| float_or(x.get("d"), 0.0) / 2.0)
            .unwrap_or(0.0);
        let l = (float_or(c.get("out"), 0.0) - float_or(c.get("in"), 0.0)) / sp + pre + post;
        dlug.push(l);
        let src = tekst_opcji(c.get("src"));
        let kind = c.get("kind").and_then(Dane::as_str).unwrap_or("");
        let mut brak = 0.0f64;
        if kind == "image" {
            args.extend([
                "-loop".to_owned(),
                "1".to_owned(),
                "-framerate".to_owned(),
                f.to_string(),
                "-t".to_owned(),
                _f(l),
                "-i".to_owned(),
                src.clone(),
            ]);
        } else {
            let mut od = float_or(c.get("in"), 0.0) - pre * sp;
            brak = 0.0f64.max(-od / sp);
            od = 0.0f64.max(od);
            args.extend([
                "-ss".to_owned(),
                _f(od),
                "-t".to_owned(),
                _f(float_or(c.get("out"), 0.0) + post * sp - od),
                "-i".to_owned(),
                src.clone(),
            ]);
        }
        let vi = n;
        n += 1;
        let fit = match c.get("fit").and_then(Dane::as_str) {
            Some("cover") => cover_filter(w, h, c),
            Some("blur") => blur_filter(w, h, i),
            _ => format!(
                "scale={w}:{h}:force_original_aspect_ratio=decrease,pad={w}:{h}:(ow-iw)/2:(oh-ih)/2:color=black"
            ),
        };
        let glowa = if i > 0 {
            tr.get(i - 1)
                .filter(|x| x.prawda() && x.get("type").is_some_and(|t| t.rowny_str("blur")))
                .map(|x| float_or(x.get("d"), 0.0))
                .unwrap_or(0.0)
        } else {
            0.0
        };
        let ogon = tr
            .get(i)
            .filter(|x| x.prawda() && x.get("type").is_some_and(|t| t.rowny_str("blur")))
            .map(|x| float_or(x.get("d"), 0.0))
            .unwrap_or(0.0);
        let sdr_str = if kind == "video" {
            opcje.sdr.and_then(|m| m.get(&src)).map(String::as_str).unwrap_or("")
        } else {
            ""
        };
        let kol = kolor_lancuch(c.get("color"), sdr_str, w.min(h), &format!("k{i}"), ctx)?;
        let mut fragment = format!("[{vi}:v]setpts=(PTS-STARTPTS)/{},fps={f},{fit}", _f(sp));
        if !kol.is_empty() {
            fragment.push(',');
            fragment.push_str(&kol);
        }
        fragment.push_str(",setsar=1,format=yuv420p,");
        if brak > 1e-4 {
            fragment.push_str(&format!("tpad=start_mode=clone:start_duration={},", _f(brak)));
        }
        fragment.push_str(&format!(
            "tpad=stop_mode=clone:stop_duration={},trim=duration={},setpts=PTS-STARTPTS",
            _f(post + 1.0),
            _f(l)
        ));
        if glowa != 0.0 || ogon != 0.0 {
            fragment.push_str(&rozmycie_przejscia(i, l, f, smax as f64, glowa, ogon));
        }
        if jest_tr {
            fragment.push_str(&format!(",fps={f}"));
        }
        fragment.push_str(&format!("[v{i}]"));
        graph.push(fragment);
        let volume = float_or(c.get("volume"), 1.0);
        if kind == "video"
            && !prawda_opcji(c.get("muted"))
            && has_audio.get(&src).copied().unwrap_or(false)
            && volume > 0.0
        {
            let mut ai = vi;
            let mut glos = String::new();
            mowa_klipow = true;
            if prawda_opcji(c.get("voice")) {
                let od = 0.0f64.max(float_or(c.get("in"), 0.0) - pre * sp);
                let dl = float_or(c.get("out"), 0.0) + post * sp - od;
                let tlo = opcje.szum.and_then(|m| m.get(&src)).copied();
                let (wej, g) = glos_wejscie(od, dl, c.get("voice").and_then(Dane::as_str), tlo);
                args.extend(wej);
                args.extend(["-i".to_owned(), src.clone()]);
                ai = n;
                n += 1;
                glos = g;
            }
            let chain = [
                "asetpts=PTS-STARTPTS".to_owned(),
                glos,
                _atempo(sp),
                if (volume - 1.0).abs() > 1e-12 {
                    format!("volume={}", _f(volume))
                } else {
                    String::new()
                },
            ]
            .into_iter()
            .filter(|x| !x.is_empty())
            .collect::<Vec<_>>()
            .join(",");
            let pre_ciag = i > 0 && ciagly(clips.get(i - 1), Some(c));
            let next_ciag = ciagly(Some(c), clips.get(i + 1));
            let fi = if prawda_opcji(c.get("fade_in")) {
                float_or(c.get("fade_in"), 0.0)
            } else if pre != 0.0 || pre_ciag {
                0.0
            } else {
                ciche_ciecie(l - pre - post)
            };
            let fo = if prawda_opcji(c.get("fade_out")) {
                float_or(c.get("fade_out"), 0.0)
            } else if post != 0.0 || next_ciag {
                0.0
            } else {
                ciche_ciecie(l - pre - post)
            };
            let zan = afade(fi, fo, pre, l - pre - post);
            let mut fragment =
                format!("[{ai}:a]{chain},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,");
            if brak > 1e-4 {
                fragment.push_str(&format!("adelay={}:all=1,", zaokraglij_do_int(brak * 1000.0)));
            }
            fragment.push_str(&format!("apad,atrim=duration={},asetpts=PTS-STARTPTS", _f(l)));
            if !zan.is_empty() {
                fragment.push(',');
                fragment.push_str(&zan);
            }
            fragment.push_str(&format!("[a{i}]"));
            graph.push(fragment);
        } else {
            graph.push(format!(
                "anullsrc=r=48000:cl=stereo,atrim=duration={},aformat=sample_fmts=fltp[a{i}]",
                _f(l)
            ));
        }
        seg_labels.push(format!("[v{i}][a{i}]"));
    }
    if !jest_tr {
        graph.push(format!(
            "{}concat=n={}:v=1:a=1[vc][ac]",
            seg_labels.join(""),
            clips.len()
        ));
    } else {
        graph.extend(xfade_graph(&tr, &dlug, f));
    }
    let mut vlast = "vc".to_owned();
    let mut osoba: Option<String> = None;
    let typo_pusty = Dane::pusty();
    let typo_projektu = p.get("typo").unwrap_or(&typo_pusty);
    let kam = kamera_filter(typo_projektu, f as f64);
    if !kam.is_empty() {
        graph.push(format!("[vc]{kam}[vkam]"));
        vlast = "vkam".to_owned();
    }
    let ma_tyl = opcje.typo.and_then(|t| t.get("tyl")).is_some_and(Dane::prawda);
    if opcje.maska.is_some() && ma_tyl {
        graph.push(format!("[{vlast}]split[vcm][vco]"));
        vlast = "vcm".to_owned();
        osoba = Some("vco".to_owned());
    }
    for warstwa in ["tyl", "przod"] {
        let lista = opcje
            .typo
            .and_then(|t| t.get(warstwa))
            .filter(|x| x.prawda())
            .map(Dane::tekst);
        let Some(lista) = lista else {
            continue;
        };
        args.extend([
            "-reinit_filter".to_owned(),
            "0".to_owned(),
            "-f".to_owned(),
            "concat".to_owned(),
            "-safe".to_owned(),
            "0".to_owned(),
            "-i".to_owned(),
            lista,
        ]);
        let yi = n;
        n += 1;
        graph.push(format!("[{yi}:v]format=yuva420p,fps={f}[ty{warstwa}]"));
        graph.push(format!(
            "[{vlast}][ty{warstwa}]overlay=0:0:format=yuv420:eof_action=pass[vy{warstwa}]"
        ));
        vlast = format!("vy{warstwa}");
        if warstwa == "tyl"
            && let Some(osoba) = &osoba
            && let Some(maska) = opcje.maska
        {
            args.extend([
                "-reinit_filter".to_owned(),
                "0".to_owned(),
                "-f".to_owned(),
                "concat".to_owned(),
                "-safe".to_owned(),
                "0".to_owned(),
                "-i".to_owned(),
                tekst_sciezki(maska),
            ]);
            let mi = n;
            n += 1;
            let kam_part = if kam.is_empty() {
                String::new()
            } else {
                format!(",{kam}")
            };
            graph.push(format!(
                "[{mi}:v]scale={w}:{h}:flags=bicubic,format=rgba,alphaextract,fps={f}{kam_part}[mka]"
            ));
            graph.push(format!("[{osoba}]format=rgba[osb];[osb][mka]alphamerge[osa]"));
            graph.push(format!("[{vlast}][osa]overlay=0:0:format=yuv420:eof_action=pass[vos]"));
            vlast = "vos".to_owned();
        }
    }
    let texts = lista_albo_pusta(p.get("texts"));
    for (k, (t, png)) in texts.iter().zip(text_pngs.iter()).enumerate() {
        if prawda_opcji(t.get("kara")) && opcje.karaoke.is_some() {
            continue;
        }
        args.extend(["-i".to_owned(), tekst_sciezki(png)]);
        let ti = n;
        n += 1;
        graph.push(format!(
            "[{vlast}][{ti}:v]overlay=0:0:format=auto:enable='between(t,{},{})'[vt{k}]",
            _f(float_or(t.get("start"), 0.0)),
            _f(float_or(t.get("end"), 0.0))
        ));
        vlast = format!("vt{k}");
    }
    if let Some(karaoke) = opcje.karaoke {
        args.extend([
            "-reinit_filter".to_owned(),
            "0".to_owned(),
            "-f".to_owned(),
            "concat".to_owned(),
            "-safe".to_owned(),
            "0".to_owned(),
            "-i".to_owned(),
            tekst_sciezki(karaoke),
        ]);
        let ki = n;
        n += 1;
        graph.push(format!("[{ki}:v]format=yuva420p,fps={f}[kl]"));
        graph.push(format!("[{vlast}][kl]overlay=0:0:format=yuv420:eof_action=pass[vk]"));
        vlast = "vk".to_owned();
    }
    let mut alast = "ac".to_owned();
    let audio = lista_albo_pusta(p.get("audio"));
    if !audio.is_empty() {
        let mut mix = vec!["[ac]".to_owned()];
        for (k, m) in audio.iter().enumerate() {
            let src = tekst_opcji(m.get("src"));
            let mut glos = String::new();
            let dl_audio = float_or(m.get("out"), 0.0) - float_or(m.get("in"), 0.0);
            if prawda_opcji(m.get("voice")) {
                let tlo = opcje.szum.and_then(|s| s.get(&src)).copied();
                let (wej, g) = glos_wejscie(
                    float_or(m.get("in"), 0.0),
                    dl_audio,
                    m.get("voice").and_then(Dane::as_str),
                    tlo,
                );
                glos = format!("{g},atrim=duration={}", _f(dl_audio));
                args.extend(wej);
                args.extend(["-i".to_owned(), src.clone()]);
            } else {
                args.extend([
                    "-ss".to_owned(),
                    _f(float_or(m.get("in"), 0.0)),
                    "-t".to_owned(),
                    _f(dl_audio),
                    "-i".to_owned(),
                    src.clone(),
                ]);
            }
            let mi = n;
            n += 1;
            let ms = zaokraglij_do_int(float_or(m.get("start"), 0.0) * 1000.0);
            let mik = ciche_ciecie(dl_audio);
            let dalej = audio.iter().any(|x| ciagle_audio(m, x));
            let dalszy = audio.iter().any(|x| ciagle_audio(x, m));
            let fi = if prawda_opcji(m.get("fade_in")) {
                float_or(m.get("fade_in"), 0.0)
            } else if float_or(m.get("in"), 0.0) > 0.001 && !dalszy {
                mik
            } else {
                0.0
            };
            let fo = if prawda_opcji(m.get("fade_out")) {
                float_or(m.get("fade_out"), 0.0)
            } else if dalej {
                0.0
            } else {
                mik
            };
            let zan = afade(fi, fo, 0.0, dl_audio);
            let mut fragment = format!("[{mi}:a]asetpts=PTS-STARTPTS,");
            if !glos.is_empty() {
                fragment.push_str(&glos);
                fragment.push(',');
            }
            fragment.push_str(&format!(
                "volume={},aresample=48000,aformat=sample_fmts=fltp:channel_layouts=stereo,",
                _f(float_or(m.get("volume"), 1.0))
            ));
            if !zan.is_empty() {
                fragment.push_str(&zan);
                fragment.push(',');
            }
            fragment.push_str(&format!("adelay={ms}|{ms}[m{k}]"));
            graph.push(fragment);
            mix.push(format!("[m{k}]"));
        }
        if let Some(plan) = sciszanie_graf(p, mowa_klipow) {
            let db = float_or(p.get("sciszanie").and_then(|s| s.get("db")), SCISZANIE_DB);
            mix = sciszanie_miks(&mut graph, &plan, db);
        }
        graph.push(format!(
            "{}amix=inputs={}:duration=first:normalize=0,{LIMITER_EKSPORTU}[amx]",
            mix.join(""),
            mix.len()
        ));
        alast = "amx".to_owned();
    }
    if !kod.koniec.is_empty() {
        graph.push(format!("[{vlast}]{}[vkod]", kod.obraz("")));
        vlast = "vkod".to_owned();
    }
    args.extend([
        "-filter_complex".to_owned(),
        graph.join(";"),
        "-map".to_owned(),
        format!("[{vlast}]"),
        "-map".to_owned(),
        format!("[{alast}]"),
        "-t".to_owned(),
        _f(float_or(p.get("duration"), 0.0)),
        "-r".to_owned(),
        f.to_string(),
    ]);
    args.extend(kod.wyjscie.iter().cloned());
    args.extend([
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "192k".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        tekst_sciezki(out),
    ]);
    Ok(args)
}

/// `sciszanie_miks(graph, plan, db)`.
pub(crate) fn sciszanie_miks(graph: &mut Vec<String>, plan: &PlanSciszania, db: f64) -> Vec<String> {
    let (role, mowa) = plan;
    let g = 10f64.powf(-db / 20.0);
    let mut wejscia: Vec<String> = Vec::new();
    let mut klucz: Vec<String> = Vec::new();
    let mut labele: Vec<String> = vec!["ac".to_owned()];
    labele.extend(role.iter().map(|(k, _)| format!("m{k}")));
    for lab in &labele {
        let r = if lab == "ac" {
            "mowa".to_owned()
        } else {
            let k: i64 = lab[1..].parse().unwrap_or(0);
            role.iter()
                .find_map(|(kk, r)| (*kk == k).then(|| r.clone()))
                .unwrap_or_else(|| "efekt".to_owned())
        };
        if mowa.contains(lab) {
            graph.push(format!("[{lab}]asplit[{lab}g][{lab}k]"));
            wejscia.push(format!("[{lab}g]"));
            klucz.push(format!("[{lab}k]"));
        } else if r != "muzyka" {
            wejscia.push(format!("[{lab}]"));
        }
    }
    let muz: Vec<String> = role
        .iter()
        .filter(|(_, r)| r == "muzyka")
        .map(|(k, _)| format!("[m{k}]"))
        .collect();
    graph.push(format!(
        "{}amix=inputs={}:duration=longest:normalize=0,{SCISZANIE_KLUCZ},atrim=start={},asetpts=PTS-STARTPTS,apad,asplit[sk1][sk2]",
        klucz.join(""),
        klucz.len(),
        _f(SCISZANIE_WYPRZEDZENIE)
    ));
    graph.push(format!(
        "{}amix=inputs={}:duration=longest:normalize=0,asplit[smd][sms]",
        muz.join(""),
        muz.len()
    ));
    graph.push(format!(
        "[sms][sk1]{SCISZANIE_KOMPRESOR}[sc1];[sc1][sk2]{SCISZANIE_KOMPRESOR}[sc2]"
    ));
    graph.push(format!("[smd]volume={}[smg];[sc2]volume={}[smc]", _f(g), _f(1.0 - g)));
    wejscia.push("[smg]".to_owned());
    wejscia.push("[smc]".to_owned());
    wejscia
}

/// `obrot(v)`.
pub(crate) fn obrot(v: &Dane) -> i64 {
    for sd in lista_albo_pusta(v.get("side_data_list")) {
        if let Some(r) = sd.get("rotation").filter(|x| !matches!(x, Dane::Null)) {
            if let Ok(f) = float_z_dane(r) {
                return zaokraglij_do_int(f).rem_euclid(360);
            }
            break;
        }
    }
    let tags = v
        .get("tags")
        .filter(|x| x.jako_dict().is_some())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let r = tags.get("rotate").cloned().unwrap_or(Dane::Int(0));
    match float_z_dane(&r) {
        Ok(f) => zaokraglij_do_int(f).rem_euclid(360),
        Err(_) => 0,
    }
}

/// `hdr(v)`.
pub(crate) fn hdr(v: &Dane) -> Option<Dane> {
    let trc_we = v
        .get("color_transfer")
        .filter(|x| x.prawda())
        .map(Dane::tekst)
        .unwrap_or_default();
    let prim = v
        .get("color_primaries")
        .filter(|x| x.prawda())
        .map(Dane::tekst)
        .unwrap_or_default();
    let dovi = lista_albo_pusta(v.get("side_data_list")).into_iter().find(|sd| {
        sd.ma_klucz("dv_profile")
            || sd
                .get("side_data_type")
                .filter(|x| x.prawda())
                .map(Dane::tekst)
                .unwrap_or_default()
                .contains("DOVI")
    });
    let mat = v
        .get("color_space")
        .and_then(Dane::as_str)
        .filter(|x| ZSCALE_MAT_DANE.contains(x))
        .unwrap_or("bt2020nc");
    let rng = match v.get("color_range").and_then(Dane::as_str) {
        Some("pc") | Some("jpeg") | Some("full") => "pc",
        _ => "tv",
    };
    let trc_w_zbiorze = HDR_TRC_DANE.iter().any(|(k, _)| *k == trc_we);
    if trc_w_zbiorze || dovi.is_some() {
        let mut trc = trc_we.clone();
        let mut_uwaga = |u: Option<&str>| u.map(|s| Dane::Str(s.to_owned())).unwrap_or(Dane::Null);
        let uwaga = if let Some(dovi) = dovi.as_ref() {
            let prof = dovi.get("dv_profile");
            let rodzaj = match prof.filter(|x| !matches!(x, Dane::Null)) {
                Some(p) => format!("Dolby Vision (profil {})", p.tekst()),
                None => "Dolby Vision".to_owned(),
            };
            if !trc_w_zbiorze {
                trc = "smpte2084".to_owned();
            }
            let uwaga = if prof.is_some_and(|p| p.tekst() == "5") {
                "profil 5 nie ma warstwy zgodnej z HDR10/HLG: kolory po przeliczeniu mogą być przesunięte"
            } else {
                ""
            };
            let uwaga = if uwaga.is_empty() { None } else { Some(uwaga) };
            return Some(Dane::slownik([
                ("rodzaj", Dane::Str(rodzaj)),
                ("tonemap", Dane::Bool(true)),
                ("trc", Dane::Str(trc)),
                ("prim", Dane::Str("bt2020".to_owned())),
                ("mat", Dane::Str(mat.to_owned())),
                ("range", Dane::Str(rng.to_owned())),
                ("uwaga", mut_uwaga(uwaga)),
            ]));
        } else {
            let rodzaj = HDR_TRC_DANE
                .iter()
                .find_map(|(k, v)| (*k == trc).then_some(*v))
                .unwrap_or("HDR");
            Dane::slownik([
                ("rodzaj", Dane::Str(rodzaj.to_owned())),
                ("tonemap", Dane::Bool(true)),
                ("trc", Dane::Str(trc.clone())),
                ("prim", Dane::Str("bt2020".to_owned())),
                ("mat", Dane::Str(mat.to_owned())),
                ("range", Dane::Str(rng.to_owned())),
                ("uwaga", Dane::Null),
            ])
        };
        return Some(uwaga);
    }
    if prim == "bt2020" {
        let trc = if ZSCALE_TRC_DANE.contains(&trc_we.as_str()) {
            trc_we
        } else {
            "bt709".to_owned()
        };
        return Some(Dane::slownik([
            ("rodzaj", Dane::Str("BT.2020 (SDR)".to_owned())),
            ("tonemap", Dane::Bool(false)),
            ("trc", Dane::Str(trc)),
            ("prim", Dane::Str("bt2020".to_owned())),
            ("mat", Dane::Str(mat.to_owned())),
            ("range", Dane::Str(rng.to_owned())),
            ("uwaga", Dane::Null),
        ]));
    }
    None
}

/// `sdr_filter(h)`.
pub(crate) fn sdr_filter(h: Option<&Dane>) -> String {
    let Some(h) = h.filter(|x| x.prawda()) else {
        return String::new();
    };
    let trc = tekst_opcji(h.get("trc"));
    let prim = tekst_opcji(h.get("prim"));
    let mat = tekst_opcji(h.get("mat"));
    let range = tekst_opcji(h.get("range"));
    let wej =
        format!("zscale=tin={trc}:pin={prim}:min={mat}:rin={range}:t=linear:npl=100,format=gbrpf32le,zscale=p=bt709");
    let mapa = if prawda_opcji(h.get("tonemap")) {
        format!(",tonemap=tonemap={TONEMAP}")
    } else {
        String::new()
    };
    format!("{wej}{mapa},zscale=t=bt709:m=bt709:r=tv,{SDR_KONIEC}")
}

/// `sdr_16bit(sdr)`.
pub(crate) fn sdr_16bit(sdr: &str) -> String {
    if let Some(prefix) = sdr.strip_suffix(SDR_KONIEC) {
        format!("{prefix}format=yuv444p16le")
    } else {
        sdr.to_owned()
    }
}

/// `probe(path, ffprobe)` z wywołaniem procesu przez funkcję.
pub(crate) fn probe_z<F>(
    path: &Path,
    ffprobe: &str,
    mut uruchom: F,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Dane, Blad>
where
    F: FnMut(&[String]) -> Result<String, Blad>,
{
    let cmd = vec![
        ffprobe.to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-show_entries".to_owned(),
        format!(
            "format=duration:stream=codec_type,codec_name,width,height,r_frame_rate,{PROBE_KOLOR}:stream_side_data={PROBE_SIDE}:stream_tags=rotate"
        ),
        "-of".to_owned(),
        "json".to_owned(),
        tekst_sciezki(path),
    ];
    przerwanie().map_err(Blad::bez_sciezki)?;
    let stdout = match uruchom(&cmd) {
        Ok(s) => s,
        Err(Blad::Komunikat {
            rodzaj: Rodzaj::Przerwanie,
            tekst,
        }) => {
            return Err(Blad::komunikat(Rodzaj::Przerwanie, tekst));
        }
        Err(_) => return Ok(Dane::slownik([("ok", Dane::Bool(false))])),
    };
    przerwanie().map_err(Blad::bez_sciezki)?;
    let tekst = if stdout.is_empty() { "{}" } else { stdout.as_str() };
    let Ok(data) = json_wczytaj(tekst) else {
        return Ok(Dane::slownik([("ok", Dane::Bool(false))]));
    };
    let streams = lista_albo_pusta(data.get("streams"));
    let v = streams
        .iter()
        .find(|s| s.get("codec_type").is_some_and(|x| x.rowny_str("video")))
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let mut w = v.get("width").cloned().unwrap_or(Dane::Null);
    let mut h = v.get("height").cloned().unwrap_or(Dane::Null);
    if matches!(obrot(&v), 90 | 270) {
        std::mem::swap(&mut w, &mut h);
    }
    let fps = if let Some(Dane::Str(r)) = v.get("r_frame_rate").filter(|x| x.prawda()) {
        if let Some((a, b)) = r.split_once('/') {
            let a = a.parse::<f64>().ok();
            let b = b.parse::<f64>().ok();
            match (a, b) {
                (Some(a), Some(b)) if b != 0.0 => Some(zaokraglij(a / b, 3)),
                _ => None,
            }
        } else {
            None
        }
    } else {
        None
    };
    let format = data
        .get("format")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let dur = format.get("duration").filter(|x| !matches!(x, Dane::Null));
    let duration = match dur {
        Some(Dane::Str(s)) if s == "N/A" => Dane::Null,
        Some(v) => Dane::Float(float_z_dane(v)?),
        None => Dane::Null,
    };
    let a = streams
        .iter()
        .find(|s| s.get("codec_type").is_some_and(|x| x.rowny_str("audio")))
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let hd = if v.prawda() && media_kind(path) == Some("video") {
        hdr(&v)
    } else {
        None
    };
    let hdr_rodzaj = hd.as_ref().and_then(|x| x.get("rodzaj")).cloned().unwrap_or(Dane::Null);
    let sdr = sdr_filter(hd.as_ref());
    Ok(Dane::slownik([
        ("ok", Dane::Bool(true)),
        ("duration", duration),
        ("w", w),
        ("h", h),
        ("fps", fps.map(Dane::Float).unwrap_or(Dane::Null)),
        ("audio", Dane::Bool(a.prawda())),
        ("acodec", a.get("codec_name").cloned().unwrap_or(Dane::Null)),
        ("video", Dane::Bool(v.prawda() && media_kind(path) != Some("audio"))),
        ("vcodec", v.get("codec_name").cloned().unwrap_or(Dane::Null)),
        ("hdr", hdr_rodzaj),
        ("sdr", Dane::Str(sdr)),
    ]))
}

/// `export_name(video)`.
pub fn export_name(video: &Path) -> Result<PathBuf, Blad> {
    let stem = RE_EDYCJA.replace_all(&rdzen_sciezki(video), "").into_owned();
    for k in 1..1000 {
        let nazwa = if k == 1 {
            format!("{stem}-edycja.mp4")
        } else {
            format!("{stem}-edycja-{k}.mp4")
        };
        let kandydat = z_nazwa(video, &nazwa);
        if !kandydat.exists() {
            return Ok(kandydat);
        }
    }
    Err(blad_projekt("Za dużo wersji tego filmu w katalogu."))
}

/// `parse_progress(chunk)`.
pub fn parse_progress(chunk: &str) -> Option<f64> {
    let mut val = None;
    for line in chunk.lines() {
        let (k, v) = line.split_once('=').unwrap_or((line, ""));
        if k == "out_time_us" || k == "out_time_ms" {
            let t = system::py_strip(v);
            let bez = t.strip_prefix('-').unwrap_or(t);
            if !bez.is_empty()
                && bez.chars().all(|c| c.is_ascii_digit())
                && let Ok(n) = t.parse::<i64>()
            {
                val = Some(0.0f64.max(n as f64 / 1e6));
            }
        }
    }
    val
}

pub(crate) fn srt_sec(tekst: &str) -> Result<Option<f64>, Blad> {
    let Some(c) = RE_SRT_TIME.captures(tekst) else {
        return Ok(None);
    };
    let liczba = |i: usize, razy: i128| parsuj::<i128>(&c[i])?.checked_mul(razy);
    let sekundy = || liczba(1, 3600)?.checked_add(liczba(2, 60)?)?.checked_add(liczba(3, 1)?);
    let ms = || parsuj::<i64>(&format!("{:0<3}", &c[4]));
    match (sekundy(), ms()) {
        (Some(s), Some(ms)) => Ok(Some(s as f64 + ms as f64 / 1000.0)),
        _ => Err(blad_wartosc(format!("za duża liczba w czasie SRT: {}", &c[0]))),
    }
}

/// `parse_srt(text, limit)`.
pub fn parse_srt(text: &str, limit: i64) -> Result<Vec<Dane>, Blad> {
    let tekst = text.replace(['\r', '\u{feff}'], "");
    let tekst = system::py_strip(&tekst);
    let mut out = Vec::new();
    for block in RE_BLOK_SRT.split(tekst) {
        let lines: Vec<&str> = block.split('\n').filter(|x| !system::py_strip(x).is_empty()).collect();
        for (i, line) in lines.iter().enumerate() {
            if let Some((a, b)) = line.split_once("-->") {
                let ma = srt_sec(a)?;
                let mb = srt_sec(b)?;
                let body_we = lines[i + 1..].join("\n");
                let body = RE_TAG.replace_all(&body_we, "");
                let body = system::py_strip(body.as_ref()).to_owned();
                if let (Some(a), Some(b)) = (ma, mb)
                    && !body.is_empty()
                    && b > a
                {
                    out.push(Dane::slownik([
                        ("start", Dane::Float(a)),
                        ("end", Dane::Float(b)),
                        ("text", Dane::Str(body)),
                    ]));
                }
                break;
            }
        }
        if out.len() as i64 >= limit {
            break;
        }
    }
    Ok(out)
}

pub(crate) fn srt_ts(t: f64) -> String {
    let ms = zaokraglij_do_int(t * 1000.0);
    format!(
        "{:02}:{:02}:{:02},{:03}",
        ms / 3600000,
        (ms / 60000) % 60,
        (ms / 1000) % 60,
        ms % 1000
    )
}

/// `to_srt(lines)`.
pub fn to_srt(lines: &[Dane]) -> String {
    let mut out = String::new();
    for (i, x) in lines.iter().enumerate() {
        let start = float_or(x.get("start"), 0.0);
        let end = float_or(x.get("end"), 0.0);
        let text = tekst_opcji(x.get("text"));
        let _ = writeln!(out, "{}", i + 1);
        let _ = writeln!(out, "{} --> {}", srt_ts(start), srt_ts(end));
        let _ = writeln!(out, "{text}");
        let _ = writeln!(out);
    }
    out
}

/// `auto_srt_path(src)`.
pub fn auto_srt_path(src: &Path) -> PathBuf {
    z_nazwa(src, &format!("{}.auto.srt", rdzen_sciezki(src)))
}

/// `stt_bin()` z `which` podanym przez wiązanie.
pub(crate) fn stt_bin_z<F: FnMut(&str) -> Option<String>>(mut which: F) -> Option<String> {
    if let Ok(env) = std::env::var("JARVO_STT_BIN")
        && !env.is_empty()
    {
        return if Path::new(&env).exists() { Some(env) } else { None };
    }
    which("jarvo-stt")
}

/// `stt_bin()`.
pub(crate) fn stt_bin() -> Option<String> {
    stt_bin_z(|n| system::ktory(OsStr::new(n), None).map(|x| x.to_string_lossy().into_owned()))
}

/// `kroje_css(root, rodziny)`.
pub(crate) fn kroje_css(root: Option<&Path>, rodziny: Option<&HashSet<String>>) -> Result<String, Blad> {
    let Some(root) = root else {
        return Ok(String::new());
    };
    let plik_css = root.join("kroje.css");
    if !plik_css.is_file() {
        return Ok(String::new());
    }
    let mut css = czytaj_tekst(&plik_css)?;
    if let Some(rodziny) = rodziny {
        let linie: Vec<String> = css
            .lines()
            .filter(|r| {
                !r.starts_with("@font-face")
                    || RE_FONT_FAMILY
                        .captures(r)
                        .and_then(|m| m.get(1))
                        .is_some_and(|m| rodziny.contains(m.as_str()))
            })
            .map(ToOwned::to_owned)
            .collect();
        css = format!("{}\n", linie.join("\n"));
    }
    let mut wynik = String::with_capacity(css.len());
    let mut ostatni = 0usize;
    for m in RE_URL.captures_iter(&css) {
        let caly = m.get(0).unwrap();
        wynik.push_str(&css[ostatni..caly.start()]);
        ostatni = caly.end();
        let nazwa = m.get(1).map(|x| x.as_str()).unwrap_or("");
        let f = root.join(nazwa);
        if sufiks_sciezki(&f) != ".woff2" || rodzic_sciezki(&f).as_path() != root || !f.is_file() {
            wynik.push_str(caly.as_str());
        } else {
            let dane = fs::read(&f).map_err(|e| Blad::systemu(e, &f))?;
            wynik.push_str(&format!("url(data:font/woff2;base64,{})", base64(&dane)));
        }
    }
    wynik.push_str(&css[ostatni..]);
    Ok(wynik)
}

/// `tools()` z `which` podanym przez wiązanie.
pub(crate) fn tools_z<F: FnMut(&str) -> Option<String>>(mut which: F) -> Dane {
    let ffmpeg = which("ffmpeg");
    let ffprobe = which("ffprobe");
    let mut w2 = which;
    let stt = stt_bin_z(&mut w2);
    let wartosc = |v: Option<String>| v.map(Dane::Str).unwrap_or(Dane::Null);
    Dane::slownik([
        ("ffmpeg", wartosc(ffmpeg)),
        ("ffprobe", wartosc(ffprobe)),
        ("stt", wartosc(stt)),
    ])
}

/// `tools()`.
pub(crate) fn tools() -> Dane {
    tools_z(|n| system::ktory(OsStr::new(n), None).map(|x| x.to_string_lossy().into_owned()))
}

/// `dzwieki_katalog(root)`.
pub fn dzwieki_katalog(root: Option<&Path>) -> Dane {
    let mut kat = Dane::pusty();
    if let Some(root) = root
        && let Ok(tekst) = czytaj_tekst(&root.join("katalog.json"))
        && let Ok(d) = json_wczytaj(&tekst)
        && d.jako_dict().is_some()
    {
        kat = d;
    }
    let wartosc_lista = |k: &str| -> Dane {
        match kat.get(k) {
            Some(v) if v.prawda() => v.clone(),
            _ => Dane::List(Vec::new()),
        }
    };
    let role = match kat.get("role") {
        Some(v) if v.prawda() => v.clone(),
        _ => Dane::pusty(),
    };
    Dane::slownik([
        ("kategorie", wartosc_lista("kategorie")),
        ("role", role),
        ("dzwieki", wartosc_lista("dzwieki")),
    ])
}

/// `dzwiek_plik(root, id_)`.
pub fn dzwiek_plik(root: Option<&Path>, id_: &str) -> Option<(Dane, PathBuf)> {
    let kat = dzwieki_katalog(root);
    let dzwieki = kat.get("dzwieki")?.as_lista()?;
    let w = dzwieki
        .iter()
        .find(|d| d.get("id").is_some_and(|id| id.rownosc(&Dane::Str(id_.to_owned()))))?;
    let root = root?;
    let base = resolve_sciezki(root);
    let plik = w
        .get("plik")
        .filter(|x| x.prawda())
        .map(Dane::tekst)
        .unwrap_or_default();
    let p = resolve_sciezki(&base.join(plik));
    if p == base || !p.starts_with(&base) || !p.is_file() {
        return None;
    }
    Some((w.clone(), p))
}

/// `dzwiek_do_filmu(root, id_, film)`.
pub fn dzwiek_do_filmu(root: Option<&Path>, id_: &str, film: &Path) -> Result<PathBuf, Blad> {
    let Some((_w, src)) = dzwiek_plik(root, id_) else {
        return Err(blad_projekt(format!("Nie ma dźwięku „{id_}” w bibliotece.")));
    };
    let dest = rodzic_sciezki(film).join(DZWIEKI_DIR).join(nazwa_sciezki(&src));
    let trzeba = match (fs::metadata(&dest), fs::metadata(&src)) {
        (Ok(d), Ok(s)) => !dest.is_file() || d.len() != s.len(),
        _ => true,
    };
    if trzeba {
        if let Some(parent) = dest.parent() {
            fs::create_dir_all(parent).map_err(|e| Blad::systemu(e, parent))?;
        }
        let tmp = z_nazwa(&dest, &format!(".{}.{}.part", nazwa_sciezki(&dest), losowy_hex(8)));
        let wynik = fs::File::open(&src)
            .and_then(|mut we| io::copy(&mut we, &mut fs::File::create(&tmp)?))
            .and_then(|_| zamien(&tmp, &dest));
        if let Err(e) = wynik {
            let _ = fs::remove_file(&tmp);
            return Err(Blad::systemu2(e, &src, &dest));
        }
    }
    Ok(dest)
}

/// `_nazwa_pliku(stem, limit)`.
pub(crate) fn _nazwa_pliku(stem: &str, limit: usize) -> String {
    let s = RE_NAZWA_PLIKU.replace_all(stem, "-");
    let s = s.trim_matches(|c| c == '-' || c == '_');
    let s: String = s.chars().take(limit).collect();
    if s.is_empty() { "plik".to_owned() } else { s }
}

/// `wyodrebnij_cel(film, src)`.
pub fn wyodrebnij_cel(film: &Path, src: &Path) -> PathBuf {
    rodzic_sciezki(film)
        .join(DZWIEKI_DIR)
        .join(format!("{}-dzwiek.m4a", _nazwa_pliku(&rdzen_sciezki(src), 40)))
}

/// `wyodrebnij_cmd(src, dest, acodec, ffmpeg)`.
pub fn wyodrebnij_cmd(src: &Path, dest: &Path, acodec: Option<&str>, ffmpeg: &str) -> Vec<String> {
    let mut out = vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-map".to_owned(),
        "0:a:0".to_owned(),
        "-vn".to_owned(),
        "-sn".to_owned(),
        "-dn".to_owned(),
    ];
    if acodec == Some("aac") {
        out.extend(["-c:a".to_owned(), "copy".to_owned()]);
    } else {
        out.extend([
            "-c:a".to_owned(),
            "aac".to_owned(),
            "-b:a".to_owned(),
            "192k".to_owned(),
        ]);
    }
    out.extend(["-movflags".to_owned(), "+faststart".to_owned(), tekst_sciezki(dest)]);
    out
}

/// `lektor_cel(film, tekst, glos, tempo)`.
pub fn lektor_cel(film: &Path, tekst: &str, glos: &str, tempo: &str) -> PathBuf {
    let h = sha256_hex(format!("{glos}|{tempo}|{tekst}").as_bytes());
    rodzic_sciezki(film).join(LEKTOR_DIR).join(format!(
        "lektor-{}-{}.mp3",
        _nazwa_pliku(&tekst.to_lowercase(), 24),
        &h[..8]
    ))
}

/// `tempo_tts(v)`; `None` dla nieskończoności (w Pythonie `OverflowError`).
pub fn tempo_tts(v: &Dane) -> Option<String> {
    let tekst = v.tekst();
    let x = parsuj::<f64>(system::py_strip(&tekst).trim_end_matches('%')).unwrap_or(0.0);
    if x.is_infinite() {
        return None;
    }
    Some(format!("{:+}%", zaokraglij_do_int(x.clamp(-50.0, 50.0))))
}

/// `nagranie_cel(film, now)`.
pub fn nagranie_cel(film: &Path, now: f64) -> PathBuf {
    rodzic_sciezki(film)
        .join(LEKTOR_DIR)
        .join(format!("nagranie-{}.m4a", data_czas_nazwa(now)))
}

/// `nagranie_cmd(src, dest, ffmpeg)`.
pub fn nagranie_cmd(src: &Path, dest: &Path, ffmpeg: &str) -> Vec<String> {
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        "48000".to_owned(),
        "-c:a".to_owned(),
        "aac".to_owned(),
        "-b:a".to_owned(),
        "128k".to_owned(),
        "-movflags".to_owned(),
        "+faststart".to_owned(),
        tekst_sciezki(dest),
    ]
}

/// `is_filler(word)`.
pub(crate) fn is_filler(word: &str) -> bool {
    let w = RE_NIE_WORD.replace_all(&word.to_lowercase(), "").into_owned();
    !w.is_empty() && RE_FILLER.is_match(&w)
}

/// `parse_silences(log, duration)`.
pub fn parse_silences(log: &str, duration: Option<f64>) -> Vec<Vec<f64>> {
    let mut out = Vec::new();
    let mut start: Option<f64> = None;
    for line in log.lines() {
        if let Some(m) = RE_SILENCE_START.captures(line) {
            let x = m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()).unwrap_or(0.0);
            start = Some(0.0f64.max(x));
            continue;
        }
        if let Some(m) = RE_SILENCE_END.captures(line)
            && let (Some(s), Some(e)) = (start, m.get(1).and_then(|x| x.as_str().parse::<f64>().ok()))
        {
            out.push(vec![zaokraglij(s, 3), zaokraglij(e, 3)]);
            start = None;
        }
    }
    if let (Some(s), Some(d)) = (start, duration.filter(|d| *d != 0.0)) {
        out.push(vec![zaokraglij(s, 3), zaokraglij(d, 3)]);
    }
    out.retain(|x| x[1] - x[0] > 0.05);
    out
}

/// Parametry `lines_from_words`.
#[derive(Debug, Clone)]
pub struct ZasadyNapisy {
    pub max_chars: i64,
    pub max_lines: i64,
    pub fps: f64,
    pub ciecia: Vec<f64>,
    pub max_gap: f64,
    pub max_dur: f64,
    pub cps: f64,
    pub min_dur: f64,
}

impl Default for ZasadyNapisy {
    fn default() -> Self {
        ZasadyNapisy {
            max_chars: NAPIS_ZNAKI,
            max_lines: NAPIS_LINIE,
            fps: 24.0,
            ciecia: Vec::new(),
            max_gap: NAPIS_PAUZA,
            max_dur: NAPIS_MAX,
            cps: NAPIS_CPS,
            min_dur: NAPIS_MIN,
        }
    }
}

pub(crate) fn koszt_podzialu(slowo: &str, nastepne: Option<&str>) -> f64 {
    if RE_KONIEC_ZDANIA.is_match(slowo) {
        return 0.0;
    }
    if RE_PRZECINEK.is_match(slowo) {
        return 0.4;
    }
    let r = _rdzen(slowo);
    if NIE_NA_KONCU_DANE.contains(&r.as_str()) {
        return 6.0;
    }
    if nastepne.is_some_and(|n| NOWA_FRAZA_DANE.contains(&_rdzen(n).as_str())) {
        0.8
    } else {
        1.5
    }
}

pub(crate) fn podzial_linii(
    p: &[i64],
    kp: &[f64],
    i: usize,
    j: usize,
    max_chars: i64,
    max_lines: i64,
) -> Option<(usize, f64)> {
    let znaki = p[j] - p[i] + (j - i) as i64 - 1;
    if znaki <= max_chars {
        return Some((0, 0.0));
    }
    if max_lines < 2 {
        return None;
    }
    let mut best: Option<(usize, f64)> = None;
    for k in i + 1..j {
        let g = p[k] - p[i] + (k - i) as i64 - 1;
        let d = p[j] - p[k] + (j - k) as i64 - 1;
        if g > max_chars || d > max_chars {
            continue;
        }
        let koszt = kp[k] + 0.6 * (g - d).abs() as f64 / max_chars as f64 + 0.15 * if g > d { 1.0 } else { 0.0 };
        if best.is_none_or(|b| koszt < b.1) {
            best = Some((k, koszt));
        }
    }
    best
}

fn slowo_wartosc(w: &Dane, i: usize) -> f64 {
    w.as_lista()
        .and_then(|l| l.get(i))
        .map(|v| float_or(Some(v), 0.0))
        .unwrap_or(0.0)
}

fn slowo_tekst(w: &Dane) -> String {
    w.as_lista()
        .and_then(|l| l.get(2))
        .map(Dane::tekst)
        .unwrap_or_else(|| "None".to_owned())
}

/// `lines_from_words(words, ...)`; chwile spoza zakresu klatek są przycinane.
pub(crate) fn lines_from_words(words: &[Dane], zasady: &ZasadyNapisy) -> Vec<Dane> {
    napisy_ze_slow(words, zasady, |x| Ok(x as i128)).unwrap_or_default()
}

/// Jak `lines_from_words`, ale NaN i nieskończoność w numerze klatki to błąd `int()` z Pythona.
pub fn lines_from_words_scisle(words: &[Dane], zasady: &ZasadyNapisy) -> Result<Vec<Dane>, Blad> {
    napisy_ze_slow(words, zasady, |x| {
        if x.is_nan() {
            return Err(blad_wartosc("cannot convert float NaN to integer"));
        }
        if x.is_infinite() || x.abs() > i128::MAX as f64 {
            return Err(blad_wartosc("cannot convert float infinity to integer"));
        }
        Ok(x as i128)
    })
}

fn napisy_ze_slow(
    words: &[Dane],
    zasady: &ZasadyNapisy,
    klatka: impl Fn(f64) -> Result<i128, Blad>,
) -> Result<Vec<Dane>, Blad> {
    let mut ws: Vec<(f64, f64, String, bool)> = Vec::new();
    for w in words {
        let tekst = slowo_tekst(w);
        if is_filler(&tekst) {
            continue;
        }
        let start = slowo_wartosc(w, 0);
        let end = slowo_wartosc(w, 1);
        let podzial = w.as_lista().and_then(|l| l.get(3)).is_some_and(Dane::prawda);
        ws.push((start, end, tekst, podzial));
    }
    let n = ws.len();
    if n == 0 {
        return Ok(Vec::new());
    }
    let mut cuts: Vec<f64> = zasady.ciecia.clone();
    cuts.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let mut wymuszony = vec![false; n + 1];
    wymuszony[n] = true;
    let mut ci = 0usize;
    for k in 1..n {
        let a = &ws[k - 1];
        let b = &ws[k];
        while ci < cuts.len() && cuts[ci] <= (a.0 + a.1) / 2.0 {
            ci += 1;
        }
        let r = _rdzen(&a.2);
        let pauza = zasady.max_gap
            * if NIE_NA_KONCU_DANE.contains(&r.as_str()) && !RE_PRZECINEK.is_match(&a.2) {
                2.5
            } else {
                1.0
            };
        wymuszony[k] = b.0 - a.1 > pauza || a.3 || (ci < cuts.len() && cuts[ci] <= (b.0 + b.1) / 2.0);
    }
    let mut p: Vec<i64> = vec![0];
    for w in &ws {
        p.push(p.last().copied().unwrap_or(0) + w.2.chars().count() as i64);
    }
    let mut kp: Vec<f64> = vec![0.0];
    for k in 1..n {
        kp.push(koszt_podzialu(&ws[k - 1].2, Some(&ws[k].2)));
    }
    kp.push(0.0);
    let zdanie: Vec<bool> = ws.iter().map(|w| RE_KONIEC_ZDANIA.is_match(&w.2)).collect();
    let limit_znakow = zasady.max_chars * zasady.max_lines + zasady.max_lines - 1;
    let mut best: Vec<Option<(f64, i64, i64)>> = vec![None; n + 1];
    best[0] = Some((0.0, -1, 0));
    for i in 0..n {
        let Some((bi, _, _)) = best[i] else { continue };
        let mut zdania = 0i64;
        for j in i + 1..=n {
            let znaki = p[j] - p[i] + (j - i) as i64 - 1;
            if j - i > 1 {
                if znaki > limit_znakow || ws[j - 1].1 - ws[i].0 > zasady.max_dur {
                    break;
                }
                zdania += i64::from(zdanie[j - 2]);
            }
            let podz = match podzial_linii(&p, &kp, i, j, zasady.max_chars, zasady.max_lines) {
                Some(x) => x,
                None => {
                    if j - i > 1 {
                        break;
                    }
                    (0, 10.0)
                }
            };
            let koniec = if j < n { ws[j].0 } else { ws[j - 1].1 + 1.0 };
            let czas = koniec.min(ws[i].0 + zasady.max_dur) - ws[i].0;
            let mut koszt = bi
                + 1.0
                + podz.1
                + 2.0 * (znaki as f64 / czas.max(1e-3) - zasady.cps).max(0.0) / zasady.cps
                + 1.2 * zdania as f64;
            if j < n && !wymuszony[j] {
                koszt += kp[j];
            }
            if j - i == 1 && !(wymuszony[i] || i == 0) && !wymuszony[j] {
                koszt += 1.5;
            }
            if best[j].is_none_or(|b| koszt < b.0) {
                best[j] = Some((koszt, i as i64, podz.0 as i64));
            }
            if wymuszony[j] {
                break;
            }
        }
    }
    let mut grupy: Vec<(usize, usize, Vec<String>)> = Vec::new();
    let mut j = n;
    while j > 0 {
        let (_, i, k) = best[j].unwrap();
        let i = i as usize;
        let k = k as usize;
        let toks: Vec<&str> = ws[i..j].iter().map(|w| w.2.as_str()).collect();
        let linie = if k == 0 {
            vec![toks.join(" ")]
        } else {
            vec![toks[..k - i].join(" "), toks[k - i..].join(" ")]
        };
        grupy.push((i, j, linie));
        j = i;
    }
    grupy.reverse();
    let f = zasady.fps;
    let g = i128::from(if zasady.max_lines > 1 { NAPIS_PRZERWA } else { 0 });
    let dom = i128::from(NAPIS_DOMKNIJ);
    let cf = cuts
        .iter()
        .map(|c| klatka((c * f).round_ties_even()))
        .collect::<Result<Vec<i128>, _>>()?;
    let max_f = klatka((zasady.max_dur * f).round_ties_even())?;
    let wej = grupy
        .iter()
        .map(|(i, _, _)| {
            Ok((
                klatka(((ws[*i].0 - NAPIS_WEJSCIE) * f - 1e-6).ceil())?,
                klatka(((ws[*i].0 + NAPIS_WEJSCIE) * f + 1e-6).floor())?,
            ))
        })
        .collect::<Result<Vec<_>, Blad>>()?;
    let wyj = grupy
        .iter()
        .map(|(_, j, _)| klatka(((ws[j - 1].1 + NAPIS_WYJSCIE) * f + 1e-6).floor()))
        .collect::<Result<Vec<_>, _>>()?;
    let mut s_f: Vec<i128> = Vec::new();
    for (k, (i, _, _)) in grupy.iter().enumerate() {
        let s = klatka((ws[*i].0 * f).round_ties_even())?;
        let srodek = (ws[*i].0 + ws[*i].1) / 2.0 * f;
        let c = cf
            .iter()
            .copied()
            .find(|&c| s < c && c <= s + g && c as f64 <= srodek && c <= wej[k].1);
        let c = c.or_else(|| {
            cf.iter()
                .copied()
                .rfind(|&c| wej[k].0 <= c && c <= s && (s_f.is_empty() || *s_f.last().unwrap() < c))
        });
        s_f.push(c.unwrap_or(s));
    }
    let mut ramy: Vec<[f64; 3]> = Vec::new();
    let mut prev_e: Option<i128> = None;
    for (k, (_i, j, linie)) in grupy.iter().enumerate() {
        let mut s = if let Some(pe) = prev_e {
            s_f[k].max(pe + g)
        } else {
            s_f[k]
        };
        let cut_po = cf.iter().copied().find(|&c| c > s);
        let cut_przed = cf.iter().copied().rfind(|&c| c <= s);
        let nast = if k + 1 < grupy.len() { Some(s_f[k + 1]) } else { None };
        let granica = [nast, cut_po].into_iter().flatten().map(|x| x - g).min();
        let limit = [Some(s + max_f), Some(wyj[k]), granica]
            .into_iter()
            .flatten()
            .min()
            .unwrap_or(s + max_f);
        let dl_tekstu = linie.join(" ").chars().count() as f64;
        let trzeba = klatka(((zasady.min_dur.max(dl_tekstu / zasady.cps)) * f - 1e-6).ceil())?;
        let mut e = (s + 1)
            .max(klatka((ws[j - 1].1 * f - 1e-6).ceil())?)
            .max(s + trzeba)
            .min(limit);
        if let (Some(gr), Some(lim)) = (granica, Some(limit))
            && lim == gr
            && gr - e < dom
        {
            e = gr;
        }
        if e - s < trzeba {
            let dol = [prev_e.map(|pe| pe + g), cut_przed, Some(wej[k].0), Some(0)]
                .into_iter()
                .flatten()
                .max()
                .unwrap_or(0);
            s = s.min(e - trzeba);
            s = s.max(dol);
        }
        e = e.max(s + 1);
        prev_e = Some(e);
        ramy.push([s as f64, e as f64, zasady.min_dur.max(dl_tekstu / zasady.cps) * f]);
    }
    let mut zmiana = true;
    for _ in 0..50 {
        if !zmiana {
            break;
        }
        zmiana = false;
        for k in 0..ramy.len().saturating_sub(1) {
            let (s1, e1, t1) = (ramy[k][0], ramy[k][1], ramy[k][2]);
            let (s2, e2, t2) = (ramy[k + 1][0], ramy[k + 1][1], ramy[k + 1][2]);
            let ok1 = e1 - s1 >= t1 - 1e-9;
            let ok2 = e2 - s2 >= t2 - 1e-9;
            if (s2 - e1 - g as f64).abs() > 1e-12 || (ok1 && ok2) || cf.iter().any(|&c| e1 < c as f64 && c as f64 <= s2)
            {
                continue;
            }
            let lo = (s1 + 1.0).max(wej[k + 1].0 as f64 - g as f64);
            let hi = (e2 - g as f64 - 1.0)
                .min(wej[k + 1].1 as f64 - g as f64)
                .min(wyj[k] as f64);
            if lo > hi {
                continue;
            }
            let nowe = if ok2 {
                let gora = (s1 + (t1 - 1e-9).ceil())
                    .min(hi)
                    .min(e2 - g as f64 - (t2 - 1e-9).ceil());
                lo.max(gora)
            } else if ok1 {
                let dol = lo.max(e2 - g as f64 - (t2 - 1e-9).ceil()).max(s1 + (t1 - 1e-9).ceil());
                hi.min(dol)
            } else {
                let cel = s1 + (e2 - g as f64 - s1) * t1 / (t1 + t2);
                [cel.floor(), cel.ceil()]
                    .into_iter()
                    .map(|x| x.clamp(lo, hi))
                    .min_by(|a, b| {
                        let va = (t1 / (a - s1)).max(t2 / (e2 - a - g as f64));
                        let vb = (t1 / (b - s1)).max(t2 / (e2 - b - g as f64));
                        va.partial_cmp(&vb).unwrap_or(std::cmp::Ordering::Equal)
                    })
                    .unwrap_or(cel)
            };
            let stary = (t1 / (e1 - s1)).max(t2 / (e2 - s2));
            let nowy = (t1 / (nowe - s1)).max(t2 / (e2 - nowe - g as f64));
            if nowy < stary - 1e-9 {
                ramy[k][1] = nowe;
                ramy[k + 1][0] = nowe + g as f64;
                zmiana = true;
            }
        }
    }
    let mut out = Vec::new();
    for ((i, j, linie), ramy) in grupy.iter().zip(ramy.iter()) {
        let a = ramy[0] / f;
        let b = ramy[1] / f;
        let mut slowa = Vec::new();
        for w in &ws[*i..*j] {
            slowa.push(Dane::List(vec![
                Dane::Float(zaokraglij(0.0f64.max(w.0 - a), 3)),
                Dane::Float(zaokraglij(0.0f64.max(w.1 - a), 3)),
                Dane::Str(w.2.clone()),
            ]));
        }
        out.push(Dane::slownik([
            ("start", Dane::Float(zaokraglij(a, 3))),
            ("end", Dane::Float(zaokraglij(b, 3))),
            ("text", Dane::Str(linie.join("\n"))),
            ("words", Dane::List(slowa)),
            (
                "mowa",
                Dane::List(vec![
                    Dane::Float(zaokraglij(ws[*i].0, 3)),
                    Dane::Float(zaokraglij(ws[j - 1].1, 3)),
                ]),
            ),
        ]));
    }
    Ok(out)
}

/// `sprawdz_napisy(...)`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn sprawdz_napisy(
    napisy: &[Dane],
    fps: f64,
    ciecia: &[f64],
    slowa: Option<&[Dane]>,
    max_chars: i64,
    max_lines: i64,
    cps: f64,
    min_dur: f64,
    max_dur: f64,
) -> Dane {
    let tol = 0.1 / fps;
    let mut lista = Vec::new();
    let mut licz: IndexMap<String, i64> = IndexMap::new();
    let mut szybka = Vec::new();
    for (k, x) in napisy.iter().enumerate() {
        let a = float_or(x.get("start"), 0.0);
        let b = float_or(x.get("end"), 0.0);
        let tekst = tekst_opcji(x.get("text"));
        let linie: Vec<String> = tekst
            .split('\n')
            .map(|l| system::py_strip(l).to_owned())
            .filter(|l| !l.is_empty())
            .collect();
        let dur = b - a;
        let znaki = linie.join(" ").chars().count() as f64;
        let mut powody: Vec<String> = Vec::new();
        if linie.iter().any(|ln| ln.chars().count() as i64 > max_chars) {
            powody.push("znaki".to_owned());
        }
        if linie.len() as i64 > max_lines {
            powody.push("linie".to_owned());
        }
        if dur > 0.0 && znaki / dur > cps + 0.05 {
            let mut mowa: Option<(f64, f64)> = None;
            if let Some(m) = x.get("mowa").filter(|m| !matches!(m, Dane::Null)) {
                mowa = m
                    .as_lista()
                    .map(|l| (float_or(l.first(), 0.0), float_or(l.get(1), 0.0)));
            } else if let Some(slowa) = slowa {
                let ws: Vec<&Dane> = slowa
                    .iter()
                    .filter(|w| {
                        let c = (slowo_wartosc(w, 0) + slowo_wartosc(w, 1)) / 2.0;
                        a <= c && c <= b
                    })
                    .collect();
                if !ws.is_empty() {
                    let min = ws.iter().map(|w| slowo_wartosc(w, 0)).fold(f64::INFINITY, f64::min);
                    let max = ws.iter().map(|w| slowo_wartosc(w, 1)).fold(f64::NEG_INFINITY, f64::max);
                    mowa = Some((min, max));
                }
            }
            let tempo_mowy = match mowa {
                Some((a0, b0)) if b0 > a0 => znaki / (b0 - a0),
                _ => 0.0,
            };
            if tempo_mowy > cps + 0.05 {
                szybka.push(Dane::slownik([
                    ("nr", Dane::Int((k + 1) as i64)),
                    ("start", Dane::Float(zaokraglij(a, 3))),
                    ("end", Dane::Float(zaokraglij(b, 3))),
                    ("text", Dane::Str(tekst.clone())),
                    ("cps", Dane::Float(zaokraglij(znaki / dur, 1))),
                    ("mowa_cps", Dane::Float(zaokraglij(tempo_mowy, 1))),
                ]));
            } else {
                powody.push("cps".to_owned());
            }
        }
        if dur < min_dur - 0.5 / fps {
            powody.push("krotki".to_owned());
        }
        if dur > max_dur + tol {
            powody_push(&mut powody, "dlugi");
        }
        if k + 1 < napisy.len() && float_or(napisy[k + 1].get("start"), 0.0) - b < NAPIS_PRZERWA as f64 / fps - tol {
            powody.push("przerwa".to_owned());
        }
        if ciecia.iter().any(|c| a + 0.5 / fps < *c && *c < b - 0.5 / fps) {
            powody.push("ciecie".to_owned());
        }
        let mut konce: Vec<String> = linie[..linie.len().saturating_sub(1)]
            .iter()
            .filter_map(|l| l.split_whitespace().last().map(ToOwned::to_owned))
            .collect();
        if !linie.is_empty()
            && k + 1 < napisy.len()
            && let Some(ost) = linie.last().and_then(|l| l.split_whitespace().last())
        {
            konce.push(ost.to_owned());
        }
        if konce.iter().any(|t| {
            let r = _rdzen(t);
            NIE_NA_KONCU_DANE.contains(&r.as_str()) && !RE_PRZECINEK.is_match(t) && !RE_KONIEC_ZDANIA.is_match(t)
        }) {
            powody.push("sierota".to_owned());
        }
        for p in &powody {
            *licz.entry(p.clone()).or_insert(0) += 1;
        }
        if !powody.is_empty() {
            lista.push(Dane::slownik([
                ("nr", Dane::Int((k + 1) as i64)),
                ("start", Dane::Float(zaokraglij(a, 3))),
                ("end", Dane::Float(zaokraglij(b, 3))),
                ("text", Dane::Str(tekst)),
                ("powody", Dane::List(powody.into_iter().map(Dane::Str).collect())),
            ]));
        }
    }
    let n = napisy.len() as f64;
    let odsetek = if n > 0.0 {
        zaokraglij(100.0 * lista.len() as f64 / n, 1)
    } else {
        0.0
    };
    let odsetek_szybka = if n > 0.0 {
        zaokraglij(100.0 * szybka.len() as f64 / n, 1)
    } else {
        0.0
    };
    Dane::slownik([
        ("napisy", Dane::Int(napisy.len() as i64)),
        ("z_bledami", Dane::Int(lista.len() as i64)),
        ("odsetek", Dane::Float(odsetek)),
        (
            "powody",
            Dane::Dict(licz.into_iter().map(|(k, v)| (k, Dane::Int(v))).collect()),
        ),
        ("lista", Dane::List(lista)),
        (
            "szybka_mowa",
            Dane::slownik([
                ("napisy", Dane::Int(szybka.len() as i64)),
                ("odsetek", Dane::Float(odsetek_szybka)),
                ("lista", Dane::List(szybka)),
            ]),
        ),
        (
            "limity",
            Dane::slownik([
                ("znaki", Dane::Int(max_chars)),
                ("linie", Dane::Int(max_lines)),
                ("cps", Dane::Float(cps)),
                ("min_s", Dane::Float(min_dur)),
                ("max_s", Dane::Float(max_dur)),
                ("przerwa_klatek", Dane::Int(NAPIS_PRZERWA)),
                ("fps", Dane::Float(fps)),
            ]),
        ),
    ])
}

fn powody_push(powody: &mut Vec<String>, s: &str) {
    if !powody.contains(&s.to_owned()) {
        powody.push(s.to_owned());
    }
}

/// `napisy_przelozone(napisy, teksty, **zasady)`.
pub(crate) fn napisy_przelozone(napisy: &[Dane], teksty: &[String], zasady: &ZasadyNapisy) -> Result<Vec<Dane>, Blad> {
    if napisy.len() != teksty.len() {
        return Err(blad_wartosc(format!(
            "przekładów {}, napisów {}: ma być tyle samo",
            teksty.len(),
            napisy.len()
        )));
    }
    let mut slowa = Vec::new();
    for (x, t) in napisy.iter().zip(teksty.iter()) {
        let toks: Vec<&str> = system::py_split(t).collect();
        let a = float_or(x.get("start"), 0.0);
        let b = float_or(x.get("end"), 0.0);
        let razem: f64 = toks.iter().map(|s| s.chars().count() as f64 + 1.0).sum();
        for (k, s) in toks.iter().enumerate() {
            let przed: f64 = toks[..k].iter().map(|z| z.chars().count() as f64 + 1.0).sum();
            let od = a + (b - a) * przed / razem;
            let dl = (s.chars().count() as f64 + 1.0) / razem;
            slowa.push(Dane::List(vec![
                Dane::Float(od),
                Dane::Float(od + (b - a) * dl),
                Dane::Str((*s).to_owned()),
                Dane::Bool(k + 1 == toks.len()),
            ]));
        }
    }
    Ok(lines_from_words(&slowa, zasady))
}

fn czy_word_char(z: char) -> bool {
    z.is_alphanumeric() || z == '_'
}

fn znajdz_z_granica(tekst: &str, wzor: &str) -> bool {
    let Ok(re) = Regex::new(&format!("(?i){}", regex::escape(wzor))) else {
        return false;
    };
    for m in re.find_iter(tekst) {
        let start = m.start();
        if start == 0 || !tekst[..start].chars().next_back().is_some_and(czy_word_char) {
            return true;
        }
    }
    false
}

/// `bledy_glosariusza(zrodlo, cel, glosariusz)`.
pub(crate) fn bledy_glosariusza(zrodlo: &[String], cel: &[String], glosariusz: &Dane) -> Vec<Dane> {
    let mut out = Vec::new();
    let pary: Vec<(String, String)> = glosariusz
        .jako_dict()
        .map(|m| m.iter().map(|(k, v)| (k.clone(), v.tekst())).collect())
        .unwrap_or_default();
    for (nr, (z, c)) in zrodlo.iter().zip(cel.iter()).enumerate() {
        for (termin, odp) in &pary {
            if !znajdz_z_granica(z, termin) {
                continue;
            }
            let rdzenie: Vec<String> = system::py_split(odp)
                .map(|s| {
                    let znaki: Vec<char> = s.chars().collect();
                    let ile = 4usize.max(znaki.len().saturating_sub(2));
                    znaki.into_iter().take(ile).collect()
                })
                .collect();
            if !rdzenie.iter().all(|r| znajdz_z_granica(c, r)) {
                out.push(Dane::slownik([
                    ("nr", Dane::Int((nr + 1) as i64)),
                    ("termin", Dane::Str(termin.clone())),
                    ("ma_byc", Dane::Str(odp.clone())),
                    ("tekst", Dane::Str(c.clone())),
                ]));
            }
        }
    }
    out
}

/// `speech_path(src)`.
pub fn speech_path(src: &Path) -> PathBuf {
    z_nazwa(src, &format!("{}.mowa.json", rdzen_sciezki(src)))
}

/// `cisze_cmd(src, ffmpeg)`.
pub fn cisze_cmd(src: &Path, ffmpeg: &str) -> Vec<String> {
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-threads".to_owned(),
        "2".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vn".to_owned(),
        "-af".to_owned(),
        format!("silencedetect=noise={SILENCE_DB}dB:d={CISZA_SLOWA}"),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ]
}

/// `dociagnij(words, cisze)`.
pub(crate) fn dociagnij(words: &[Dane], cisze: &[Dane]) -> Vec<Dane> {
    let mut cisze_f: Vec<(f64, f64)> = cisze
        .iter()
        .filter_map(|s| {
            let l = s.as_lista()?;
            Some((float_or(l.first(), 0.0), float_or(l.get(1), 0.0)))
        })
        .collect();
    cisze_f.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let konce: Vec<f64> = cisze_f.iter().map(|(_, b)| *b).collect();
    let mut out: Vec<Dane> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let mut s = slowo_wartosc(w, 0);
        let mut e = slowo_wartosc(w, 1);
        let t = w.as_lista().and_then(|l| l.get(2)).cloned().unwrap_or(Dane::Null);
        let prev_e = out
            .last()
            .and_then(|x: &Dane| x.as_lista())
            .and_then(|l| l.get(1))
            .map(|v| float_or(Some(v), 0.0))
            .unwrap_or(0.0);
        let next_s = if i + 1 < words.len() {
            slowo_wartosc(&words[i + 1], 0)
        } else {
            f64::INFINITY
        };
        let mut k = konce.partition_point(|b| *b <= s - DOCIAGNIJ);
        while k < cisze_f.len() && cisze_f[k].0 < e + DOCIAGNIJ {
            let (a, b) = cisze_f[k];
            k += 1;
            if a <= s + 0.02 && b >= e - 0.02 {
                continue;
            }
            if s < a && a < e + DOCIAGNIJ && b >= e - 0.02 && a < next_s && a - s >= 0.04 {
                e = a;
            }
            if s - DOCIAGNIJ < b && b < e && a <= s + 0.02 && b > prev_e && e - b >= 0.04 {
                s = b;
            }
        }
        out.push(Dane::List(vec![
            Dane::Float(zaokraglij(s, 3)),
            Dane::Float(zaokraglij(e, 3)),
            t,
        ]));
    }
    out
}

/// `przerwa(words, k, dur)`.
pub(crate) fn przerwa(words: &[Dane], k: i64, dur: f64) -> f64 {
    let a = if k >= 0 {
        slowo_wartosc(&words[k as usize], 1)
    } else {
        0.0
    };
    let b = if (k + 1) as usize >= words.len() {
        dur
    } else {
        slowo_wartosc(&words[(k + 1) as usize], 0)
    };
    0.0f64.max(b - a)
}

/// `krawedz_po(words, k, dur)`.
pub(crate) fn krawedz_po(words: &[Dane], k: i64, dur: f64) -> (f64, bool) {
    let g = przerwa(words, k, dur);
    let w1 = slowo_wartosc(&words[k as usize], 1);
    if g < 2.0 * ZAPAS_MIN {
        (zaokraglij(w1 + g / 2.0, 3), true)
    } else {
        (zaokraglij(w1 + ZAPAS_MAX.min(g / 2.0), 3), false)
    }
}

/// `krawedz_przed(words, k, dur)`.
pub(crate) fn krawedz_przed(words: &[Dane], k: i64, dur: f64) -> (f64, bool) {
    let g = przerwa(words, k - 1, dur);
    let w0 = slowo_wartosc(&words[k as usize], 0);
    if g < 2.0 * ZAPAS_MIN {
        (zaokraglij(w0 - g / 2.0, 3), true)
    } else {
        (zaokraglij(w0 - ZAPAS_MAX.min(g / 2.0), 3), false)
    }
}

/// `zakres_slow(words, i, j, dur)`.
pub(crate) fn zakres_slow(words: &[Dane], i: i64, j: i64, dur: f64) -> (f64, f64, bool) {
    let (od, c1) = if i > 0 {
        krawedz_po(words, i - 1, dur)
    } else {
        (0.0, false)
    };
    let (do_, c2) = if (j + 1) as usize >= words.len() {
        (zaokraglij(dur, 3), false)
    } else {
        krawedz_przed(words, j + 1, dur)
    };
    (od, do_, c1 || c2)
}

/// `zakres_ciszy(words, k, dur)`.
pub(crate) fn zakres_ciszy(words: &[Dane], k: i64, dur: f64) -> (f64, f64) {
    let g = przerwa(words, k, dur);
    let zap = ZAPAS_MAX.min(ZAPAS_MIN.max(g / 4.0));
    let od = if k >= 0 {
        slowo_wartosc(&words[k as usize], 1) + zap
    } else {
        0.0
    };
    let do_ = if (k + 1) as usize >= words.len() {
        dur
    } else {
        slowo_wartosc(&words[(k + 1) as usize], 0) - zap
    };
    (zaokraglij(od, 3), zaokraglij(do_, 3))
}

/// `frazy(words)`.
pub(crate) fn frazy(words: &[Dane]) -> Vec<Vec<usize>> {
    let mut out: Vec<Vec<usize>> = Vec::new();
    for (i, w) in words.iter().enumerate() {
        let nowa = match out.last() {
            None => true,
            Some(ost) => {
                let last = *ost.last().unwrap();
                slowo_wartosc(w, 0) - slowo_wartosc(&words[last], 1) >= FRAZA
                    || RE_KONIEC_ZDANIA.is_match(&slowo_tekst(&words[last]))
            }
        };
        if nowa {
            out.push(vec![i]);
        } else if let Some(ost) = out.last_mut() {
            ost.push(i);
        }
    }
    out
}

/// `_slowo_norm(t)`.
pub(crate) fn _slowo_norm(t: &str) -> String {
    RE_NIE_WORD.replace_all(&t.to_lowercase(), "").into_owned()
}

pub(crate) fn znak_nazwy(t: &str) -> bool {
    let s = RE_NIE_WORD.replace_all(t, "").into_owned();
    if s.is_empty() {
        return false;
    }
    let ma_cyfre = s.chars().any(|c| c.is_numeric());
    let pojedyncza = s.chars().count() == 1 && s.chars().next().is_some_and(|c| c.is_alphabetic() && c.is_uppercase());
    ma_cyfre || pojedyncza || LICZEBNIKI_DANE.contains(&s.to_lowercase().as_str())
}

/// `wtracenie_w_nazwie(words, i, j)`.
pub(crate) fn wtracenie_w_nazwie(words: &[Dane], i: i64, j: i64) -> Option<String> {
    for k in i..=j {
        if _slowo_norm(&slowo_tekst(&words[k as usize])).chars().count() > 2 {
            return None;
        }
    }
    let mut n = 0i64;
    let mut k = i - 1;
    while k >= 0
        && znak_nazwy(&slowo_tekst(&words[k as usize]))
        && slowo_wartosc(&words[(k + 1) as usize], 0) - slowo_wartosc(&words[k as usize], 1) < FRAZA
    {
        n += 1;
        k -= 1;
    }
    let mut k = j + 1;
    while (k as usize) < words.len()
        && znak_nazwy(&slowo_tekst_bezpieczne(words, k))
        && slowo_wartosc(&words[k as usize], 0) - slowo_wartosc(&words[(k - 1) as usize], 1) < FRAZA
    {
        n += 1;
        k += 1;
    }
    if n < 2 {
        return None;
    }
    Some("nie wycięte automatem, bo stoi bez pauzy wśród pojedynczych liter i liczebników (literowana nazwa, model albo skrót), a wycinasz je ręcznie tylko wtedy, gdy w nagraniu to naprawdę wtrącenie".to_owned())
}

fn slowo_tekst_bezpieczne(words: &[Dane], k: i64) -> String {
    if k >= 0 && (k as usize) < words.len() {
        slowo_tekst(&words[k as usize])
    } else {
        String::new()
    }
}

/// `duble(words)`.
pub(crate) fn duble(words: &[Dane]) -> Vec<(usize, usize, usize, String)> {
    let tresc = |f: &[usize]| -> Vec<usize> {
        f.iter()
            .copied()
            .filter(|i| !is_filler(&slowo_tekst(&words[*i])))
            .collect()
    };
    let fr: Vec<Vec<usize>> = frazy(words).into_iter().filter(|f| !tresc(f).is_empty()).collect();
    let mut out = Vec::new();
    for (k, f) in fr.iter().enumerate() {
        let idx = tresc(f);
        let tok: Vec<String> = idx.iter().map(|i| _slowo_norm(&slowo_tekst(&words[*i]))).collect();
        if k + 1 < fr.len()
            && tok.len() <= DUBEL_SLOWA
            && slowo_wartosc(&words[fr[k + 1][0]], 0) - slowo_wartosc(&words[*f.last().unwrap()], 1) <= DUBEL_ODSTEP
        {
            let nast: Vec<String> = tresc(&fr[k + 1])
                .iter()
                .map(|i| _slowo_norm(&slowo_tekst(&words[*i])))
                .collect();
            let m = zgodny_poczatek(&tok, &nast);
            if (m >= 2 && (2 * m >= tok.len() || m >= 3))
                || (m == tok.len() && tok.len() == 1 && tok[0].chars().count() >= 4)
            {
                out.push((
                    f[0],
                    *f.last().unwrap(),
                    fr[k + 1][0],
                    f.iter().map(|i| slowo_tekst(&words[*i])).collect::<Vec<_>>().join(" "),
                ));
                continue;
            }
        }
        let mut p = 0usize;
        while p < idx.len() {
            let mut znalazl = false;
            let max_n = 8usize.min((idx.len() - p) / 2);
            if max_n >= 2 {
                'n: for n in (2..=max_n).rev() {
                    for dn in [0i64, 1, -1] {
                        let q = p + n;
                        let qn = q as i64 + n as i64 + dn;
                        if qn > idx.len() as i64 || (n as i64 + dn) < 2 {
                            continue;
                        }
                        let warunek = if dn == 0 {
                            tok[p..q] == tok[q..q + n]
                        } else {
                            let porownaj = zgodny_poczatek(&tok[p..q], &tok[q..(q as i64 + n as i64 + dn) as usize]);
                            porownaj >= (n as i64 - i64::from(dn < 0)) as usize && n >= 3
                        };
                        if warunek {
                            out.push((
                                idx[p],
                                idx[q - 1],
                                idx[q],
                                idx[p..q]
                                    .iter()
                                    .map(|i| slowo_tekst(&words[*i]))
                                    .collect::<Vec<_>>()
                                    .join(" "),
                            ));
                            p = q;
                            znalazl = true;
                            break 'n;
                        }
                    }
                }
            }
            if !znalazl {
                p += 1;
            }
        }
    }
    out
}

/// `audyt_zlaczy(words, segs, dur)`.
pub(crate) fn audyt_zlaczy(words: &[Dane], segs: &[(f64, f64)], dur: f64) -> Vec<Dane> {
    let zostaje = |w: &Dane| -> bool {
        let sr = (slowo_wartosc(w, 0) + slowo_wartosc(w, 1)) / 2.0;
        segs.iter().any(|(a, b)| *a <= sr && sr < *b)
    };
    let kept: Vec<(usize, &Dane)> = words.iter().enumerate().filter(|(_, w)| zostaje(w)).collect();
    let granice: Vec<f64> = segs
        .iter()
        .take(segs.len().saturating_sub(1))
        .map(|(_, b)| zaokraglij(*b, 3))
        .collect();
    let mut out: Vec<Dane> = Vec::new();
    for (n, para) in kept.windows(2).enumerate() {
        let (i, w) = para[0];
        let (j, v) = para[1];
        if j == i + 1
            && !granice
                .iter()
                .any(|g| slowo_wartosc(w, 1) <= *g && *g <= slowo_wartosc(v, 0))
        {
            let gap = slowo_wartosc(v, 0) - slowo_wartosc(w, 1);
            if gap > CISZA_ZOSTAJE {
                out.push(Dane::slownik([
                    ("rodzaj", Dane::Str("cisza".to_owned())),
                    ("slowo", Dane::Int(i as i64)),
                    ("t", Dane::Float(zaokraglij(slowo_wartosc(w, 1), 3))),
                    ("sek", Dane::Float(zaokraglij(gap, 2))),
                    (
                        "opis",
                        Dane::Str(format!("zostaje cisza {gap:.1} s po „{}”", slowo_tekst(w))),
                    ),
                ]));
            }
            continue;
        }
        let przed: Vec<String> = kept[n.saturating_sub(3)..=n]
            .iter()
            .map(|(_, x)| _slowo_norm(&slowo_tekst(x)))
            .collect();
        let po: Vec<String> = kept[n + 1..(n + 5).min(kept.len())]
            .iter()
            .map(|(_, x)| _slowo_norm(&slowo_tekst(x)))
            .collect();
        for dl in (1..=3usize.min(przed.len())).rev() {
            if przed[przed.len() - dl..] == po[..dl.min(po.len())]
                && przed[przed.len() - dl..].iter().any(|t| t.chars().count() > 1)
            {
                let tekst = kept[n + 1 - dl..=n]
                    .iter()
                    .map(|(_, x)| slowo_tekst(x))
                    .collect::<Vec<_>>()
                    .join(" ");
                out.push(Dane::slownik([
                    ("rodzaj", Dane::Str("powtorzenie".to_owned())),
                    ("slowo", Dane::Int(j as i64)),
                    ("t", Dane::Float(zaokraglij(slowo_wartosc(v, 0), 3))),
                    ("slow", Dane::Int(dl as i64)),
                    (
                        "opis",
                        Dane::Str(format!(
                            "„{tekst}” gra dwa razy przez złącze: wytnij pierwsze albo drugie"
                        )),
                    ),
                ]));
                break;
            }
        }
    }
    for (a, b) in segs {
        let wewn: Vec<(usize, &Dane)> = kept
            .iter()
            .copied()
            .filter(|(_, w)| {
                let c = (slowo_wartosc(w, 0) + slowo_wartosc(w, 1)) / 2.0;
                *a <= c && c < *b
            })
            .collect();
        if *a > 0.0 && *b < dur && *b - *a < KROTKI_KAWALEK && !wewn.is_empty() && wewn.len() <= 2 {
            let tekst = wewn.iter().map(|(_, w)| slowo_tekst(w)).collect::<Vec<_>>().join(" ");
            out.push(Dane::slownik([
                ("rodzaj", Dane::Str("krotki_kawalek".to_owned())),
                ("slowo", Dane::Int(wewn[0].0 as i64)),
                ("t", Dane::Float(zaokraglij(*a, 3))),
                ("sek", Dane::Float(zaokraglij(*b - *a, 2))),
                (
                    "opis",
                    Dane::Str(format!(
                        "kawałek {:.2} s („{tekst}”) między dwoma cięciami brzmi jak jąkanie",
                        *b - *a
                    )),
                ),
            ]));
        }
    }
    out.sort_by(|a, b| {
        float_or(a.get("t"), 0.0)
            .partial_cmp(&float_or(b.get("t"), 0.0))
            .unwrap_or(std::cmp::Ordering::Equal)
    });
    out
}

/// `decyzja(words, dur, rodzaj, i, j, powod)`.
pub(crate) fn decyzja(words: &[Dane], dur: f64, rodzaj: &str, i: i64, j: i64, powod: &str) -> Dane {
    let (od, do_, ciasno) = zakres_slow(words, i, j, dur);
    let tekst = words[i as usize..=j as usize]
        .iter()
        .map(slowo_tekst)
        .collect::<Vec<_>>()
        .join(" ");
    let mut d = Dane::slownik([
        ("rodzaj", Dane::Str(rodzaj.to_owned())),
        ("slowa", Dane::List(vec![Dane::Int(i), Dane::Int(j)])),
        ("od", Dane::Float(od)),
        ("do", Dane::Float(do_)),
        ("sek", Dane::Float(zaokraglij(do_ - od, 3))),
        ("tekst", Dane::Str(tekst)),
        ("powod", Dane::Str(powod.to_owned())),
        ("aktywna", Dane::Bool(true)),
    ]);
    if ciasno {
        d.set(
            "uwaga",
            Dane::Str("ciasno: słowa stykają się, krawędź na środku przerwy krótszej niż 60 ms".to_owned()),
        );
    }
    d
}

/// `plan_decyzji(words, dur, cisza, dubel, wypelniacze)`.
pub(crate) fn plan_decyzji(words: &[Dane], dur: f64, cisza: f64, dubel_wl: bool, wypelniacze: bool) -> Vec<Dane> {
    let mut out: Vec<Dane> = Vec::new();
    for k in -1..words.len() as i64 {
        let g = przerwa(words, k, dur);
        if g > cisza && !words.is_empty() {
            let (od, do_) = zakres_ciszy(words, k, dur);
            if do_ - od > 0.05 {
                let gdzie = if k < 0 {
                    "przed pierwszym słowem".to_owned()
                } else if (k + 1) as usize >= words.len() {
                    "po ostatnim słowie".to_owned()
                } else {
                    format!(
                        "między „{}” a „{}”",
                        slowo_tekst(&words[k as usize]),
                        slowo_tekst(&words[(k + 1) as usize])
                    )
                };
                out.push(Dane::slownik([
                    ("rodzaj", Dane::Str("cisza".to_owned())),
                    ("po_slowie", Dane::Int(k)),
                    ("od", Dane::Float(od)),
                    ("do", Dane::Float(do_)),
                    ("sek", Dane::Float(zaokraglij(do_ - od, 3))),
                    ("przerwa", Dane::Float(zaokraglij(g, 3))),
                    ("tekst", Dane::Str(format!("cisza {g:.2} s {gdzie}"))),
                    (
                        "powod",
                        Dane::Str(format!("cisza {g:.2} s, zostaje oddech {:.2} s", g - (do_ - od))),
                    ),
                    ("aktywna", Dane::Bool(true)),
                ]));
            }
        }
    }
    if dubel_wl {
        for (i, j, z, _txt) in duble(words) {
            out.push(decyzja(
                words,
                dur,
                "dubel",
                i as i64,
                j as i64,
                &format!(
                    "dubel: to samo zaczyna się od słowa {z} („{}”), zostaje ostatnie podejście",
                    slowo_tekst(&words[z])
                ),
            ));
        }
    }
    if wypelniacze {
        let mut i = 0usize;
        while i < words.len() {
            if is_filler(&slowo_tekst(&words[i])) {
                let mut j = i;
                while j + 1 < words.len() && is_filler(&slowo_tekst(&words[j + 1])) {
                    j += 1;
                }
                let mut d = decyzja(words, dur, "wypelniacz", i as i64, j as i64, "wtrącenie bez treści");
                if let Some(w) = wtracenie_w_nazwie(words, i as i64, j as i64) {
                    d.set("aktywna", Dane::Bool(false));
                    d.set("wstrzymana", Dane::Str(w));
                }
                out.push(d);
                i = j + 1;
            } else {
                i += 1;
            }
        }
    }
    out.sort_by(|a, b| {
        let x = (float_or(a.get("od"), 0.0), float_or(a.get("do"), 0.0));
        let y = (float_or(b.get("od"), 0.0), float_or(b.get("do"), 0.0));
        x.0.partial_cmp(&y.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(x.1.partial_cmp(&y.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    for (n, d) in out.iter_mut().enumerate() {
        d.set("id", Dane::Int((n + 1) as i64));
    }
    out
}

/// `segmenty_ciec(dur, words, decyzje)`.
pub(crate) fn segmenty_ciec(dur: f64, words: &[Dane], decyzje: &[Dane]) -> Vec<Vec<f64>> {
    let mut wyc: Vec<(f64, f64)> = decyzje
        .iter()
        .filter(|d| d.get("aktywna").is_none_or(Dane::prawda))
        .map(|d| (float_or(d.get("od"), 0.0), float_or(d.get("do"), 0.0)))
        .collect();
    wyc.sort_by(|a, b| {
        a.0.partial_cmp(&b.0)
            .unwrap_or(std::cmp::Ordering::Equal)
            .then(a.1.partial_cmp(&b.1).unwrap_or(std::cmp::Ordering::Equal))
    });
    let mut scal: Vec<[f64; 2]> = Vec::new();
    for (a, b) in wyc {
        if let Some(last) = scal.last_mut()
            && a <= last[1]
        {
            last[1] = last[1].max(b);
            continue;
        }
        scal.push([a, b]);
    }
    let mut out: Vec<Vec<f64>> = Vec::new();
    let mut t = 0.0;
    for k in scal.into_iter().chain(std::iter::once([dur, dur])) {
        let (a, b) = (k[0], k[1]);
        if a > t {
            out.push(vec![zaokraglij(t, 3), zaokraglij(a, 3)]);
        }
        t = t.max(b);
    }
    out.retain(|s| {
        s[1] - s[0] >= MIN_KAWALEK
            || words.iter().any(|w| {
                let c = (slowo_wartosc(w, 0) + slowo_wartosc(w, 1)) / 2.0;
                s[0] <= c && c < s[1]
            })
    });
    out
}

/// `w_slowie(words, segs, dur)`.
pub(crate) fn w_slowie(words: &[Dane], segs: &[Vec<f64>], dur: f64) -> Vec<Dane> {
    let mut out = Vec::new();
    for s in segs {
        let (a, b) = (s[0], s[1]);
        for (e, strona) in [(a, "początek kawałka"), (b, "koniec kawałka")] {
            if e > 0.0 && e < dur {
                for w in words {
                    let ws = slowo_wartosc(w, 0);
                    let wk = slowo_wartosc(w, 1);
                    if ws + W_SLOWIE < e && e < wk - W_SLOWIE {
                        let tekst = slowo_tekst(w);
                        let zrodlo = w
                            .as_lista()
                            .map(|l| Dane::List(l.iter().take(2).cloned().collect()))
                            .unwrap_or_else(|| Dane::List(vec![Dane::Null, Dane::Null]));
                        out.push(Dane::slownik([
                            ("krawedz", Dane::Float(e)),
                            ("strona", Dane::Str(strona.to_owned())),
                            ("slowo", Dane::Str(tekst)),
                            ("zrodlo", zrodlo),
                        ]));
                    }
                }
            }
        }
    }
    out
}

/// `speech_data(words, silences, duration, cisze, fps, ciecia)`.
pub fn speech_data(
    words: &[Dane],
    silences: &[Dane],
    duration: Option<f64>,
    cisze: Option<&[Dane]>,
    fps: f64,
    ciecia: &[f64],
) -> Dane {
    let words_out: Vec<Dane>;
    let silences_out: Vec<Dane>;
    if let Some(cisze) = cisze {
        words_out = dociagnij(words, cisze);
        silences_out = cisze
            .iter()
            .filter(|s| {
                let l = s.as_lista();
                l.map(|l| float_or(l.get(1), 0.0) - float_or(l.first(), 0.0) >= SILENCE_MIN)
                    .unwrap_or(false)
            })
            .cloned()
            .collect();
    } else {
        words_out = words
            .iter()
            .map(|w| match w {
                Dane::Tuple(l) => Dane::List(l.clone()),
                _ => w.clone(),
            })
            .collect();
        silences_out = silences.to_vec();
    }
    let dur = duration
        .filter(|d| *d != 0.0)
        .unwrap_or_else(|| words_out.last().map(|w| slowo_wartosc(w, 1)).unwrap_or(0.0));
    let mut kraw = Vec::new();
    for k in 0..words_out.len() {
        let (p, cp) = krawedz_przed(&words_out, k as i64, dur);
        let (q, cq) = krawedz_po(&words_out, k as i64, dur);
        kraw.push(Dane::List(vec![
            Dane::Float(p),
            Dane::Float(q),
            Dane::Int(i64::from(cp) | (2 * i64::from(cq))),
        ]));
    }
    let fillers: Vec<Dane> = words_out
        .iter()
        .enumerate()
        .filter_map(|(i, w)| is_filler(&slowo_tekst(w)).then_some(Dane::Int(i as i64)))
        .collect();
    let zasady = ZasadyNapisy {
        fps,
        ciecia: ciecia.to_vec(),
        ..ZasadyNapisy::default()
    };
    let lines = lines_from_words(&words_out, &zasady);
    let plan = plan_decyzji(&words_out, dur, PLAN_CISZA, true, true);
    Dane::slownik([
        ("v", Dane::Int(1 + i64::from(cisze.is_some()))),
        ("duration", duration.map(Dane::Float).unwrap_or(Dane::Null)),
        ("words", Dane::List(words_out)),
        ("silences", Dane::List(silences_out)),
        ("fillers", Dane::List(fillers)),
        ("lines", Dane::List(lines)),
        ("plan", Dane::List(plan)),
        ("krawedzie", Dane::List(kraw)),
    ])
}

/// `mowa_v2(data, cisze)`.
pub(crate) fn mowa_v2(data: &Dane, cisze: &[Dane]) -> Dane {
    let words = lista_albo_pusta(data.get("words"));
    let silences = lista_albo_pusta(data.get("silences"));
    let duration = data
        .get("duration")
        .filter(|x| !matches!(x, Dane::Null))
        .and_then(|x| float_z_dane(x).ok());
    speech_data(&words, &silences, duration, Some(cisze), 24.0, &[])
}

/// `proxy_key(src, sdr)`.
pub fn proxy_key(src: &Path, sdr: &str) -> Result<String, Blad> {
    let st = fs::metadata(src).map_err(|e| Blad::systemu(e, src))?;
    let mtime = st
        .modified()
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    let s = format!(
        "{}|{}|{}{}",
        tekst_sciezki(src),
        st.len(),
        mtime,
        if sdr.is_empty() { "" } else { "|sdr" }
    );
    Ok(sha1_hex(s.as_bytes())[..20].to_owned())
}

/// `proxy_command(src, out, ffmpeg, sdr)`.
pub fn proxy_command(src: &Path, out: &Path, ffmpeg: &str, sdr: &str) -> Vec<String> {
    let sdr_czesc = if sdr.is_empty() {
        String::new()
    } else {
        format!("{sdr},")
    };
    let vf = format!("scale=-2:'min(540,ih)':flags=bilinear,{sdr_czesc}format=yuv420p");
    vec![
        ffmpeg.to_owned(),
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-y".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-vf".to_owned(),
        vf,
        "-c:v".to_owned(),
        "libvpx-vp9".to_owned(),
        "-deadline".to_owned(),
        "realtime".to_owned(),
        "-cpu-used".to_owned(),
        "8".to_owned(),
        "-row-mt".to_owned(),
        "1".to_owned(),
        "-b:v".to_owned(),
        "1200k".to_owned(),
        "-g".to_owned(),
        "15".to_owned(),
        "-c:a".to_owned(),
        "libopus".to_owned(),
        "-b:a".to_owned(),
        "96k".to_owned(),
        "-ac".to_owned(),
        "2".to_owned(),
        "-f".to_owned(),
        "webm".to_owned(),
        tekst_sciezki(out),
    ]
}

/// `nazywo_etap(nazwa)`.
pub(crate) fn nazywo_etap(nazwa: &str) -> Option<&'static str> {
    let niz = nazwa.to_lowercase();
    if RE_NAZYWO_KONTROLA.is_match(nazwa) {
        return Some("kontrola");
    }
    if RE_NAZYWO_NAPISY.is_match(nazwa) || (niz.ends_with(".srt") && !niz.ends_with(".auto.srt")) {
        return Some("napisy");
    }
    if RE_NAZYWO_GLOSNOSC.is_match(nazwa) {
        return Some("glosnosc");
    }
    if RE_NAZYWO_KADR.is_match(nazwa) {
        return Some("kadr");
    }
    if RE_NAZYWO_KOLOR.is_match(nazwa) {
        return Some("kolor");
    }
    if RE_NAZYWO_CIECIE.is_match(nazwa) {
        return Some("ciecie");
    }
    if RE_NAZYWO_STABILIZACJA.is_match(nazwa) {
        return Some("stabilizacja");
    }
    None
}

/// `nazywo_katalog(ws, korzenie)`.
pub(crate) fn nazywo_katalog(ws: &Path, korzenie: &[PathBuf]) -> Option<PathBuf> {
    let meta = fs::metadata(ws).ok()?;
    if !meta.is_dir() {
        return None;
    }
    let p = resolve_sciezki(ws);
    if !p.is_dir() {
        return None;
    }
    if korzenie.iter().any(|r| p.strip_prefix(r).is_ok()) {
        Some(p)
    } else {
        None
    }
}

/// Wpis katalogu roboczego dla `NaZywo`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct WpisNazywo {
    pub nazwa: String,
    pub sciezka: PathBuf,
    pub katalog: bool,
    pub mtime_ns: i64,
    pub rozmiar: i64,
}

/// `_nazywo_wpisy(d)`.
pub(crate) fn _nazywo_wpisy(d: &Path) -> Vec<WpisNazywo> {
    let Ok(rd) = fs::read_dir(d) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for e in rd.flatten() {
        let nazwa = e.file_name().to_string_lossy().into_owned();
        if nazwa.starts_with('.') {
            continue;
        }
        let Ok(ft) = e.file_type() else { continue };
        if ft.is_symlink() {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(e.path()) else {
            continue;
        };
        let mtime_ns = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
            .map(|d| d.as_nanos() as i64)
            .unwrap_or(0);
        out.push(WpisNazywo {
            nazwa,
            sciezka: e.path(),
            katalog: ft.is_dir(),
            mtime_ns,
            rozmiar: meta.len() as i64,
        });
    }
    out
}

/// `_nazywo_film(out)`.
pub(crate) fn _nazywo_film(out: &Path) -> (Option<PathBuf>, Vec<WpisNazywo>) {
    let mut kolejka: Vec<(PathBuf, usize)> = vec![(out.to_path_buf(), 0)];
    let mut wpisy_wg: IndexMap<PathBuf, Vec<WpisNazywo>> = IndexMap::new();
    while let Some((d, gl)) = kolejka.pop() {
        let mut wpisy = Vec::new();
        for e in _nazywo_wpisy(&d) {
            let katalog = e.katalog;
            let nazwa = e.nazwa.clone();
            let sciezka = e.sciezka.clone();
            wpisy.push(e);
            if katalog && gl < NAZYWO_GLEBIA && !RE_NAZYWO_POMIN.is_match(&nazwa) && !nazwa.ends_with("-ciecia") {
                kolejka.push((sciezka, gl + 1));
            }
        }
        wpisy_wg.insert(d, wpisy);
    }
    let mut najlepszy: Option<PathBuf> = None;
    let mut czas: i64 = -1;
    for (d, wpisy) in &wpisy_wg {
        let podkatalogi: Vec<String> = wpisy
            .iter()
            .filter(|w| w.katalog && wpisy_wg.contains_key(&d.join(&w.nazwa)))
            .map(|w| w.nazwa.clone())
            .collect();
        for w in wpisy {
            if w.katalog {
                continue;
            }
            let n = &w.nazwa;
            let ext = sufiks_sciezki(Path::new(n)).to_lowercase();
            if !VIDEO_EXT.contains(&ext.as_str()) {
                continue;
            }
            let cel = podkatalogi
                .iter()
                .find_map(|s| (n.starts_with(&format!("{s}-")) || n.starts_with(&format!("{s}."))).then(|| d.join(s)))
                .unwrap_or_else(|| d.clone());
            if w.mtime_ns > czas {
                czas = w.mtime_ns;
                najlepszy = Some(cel);
            }
        }
    }
    let Some(najlepszy) = najlepszy else {
        return (None, Vec::new());
    };
    let nazwa_naj = nazwa_sciezki(&najlepszy);
    let mut gora = Vec::new();
    if let Some(rodzic) = najlepszy.parent()
        && let Some(wpisy_gora) = wpisy_wg.get(rodzic)
    {
        for w in wpisy_gora {
            if !w.katalog
                && najlepszy.as_path() != out
                && (w.nazwa.starts_with(&format!("{nazwa_naj}-")) || w.nazwa.starts_with(&format!("{nazwa_naj}.")))
                && media_kind(Path::new(&w.nazwa)) == Some("video")
            {
                gora.push(w.clone());
            }
        }
    }
    let mut wynik = wpisy_wg.get(&najlepszy).cloned().unwrap_or_default();
    wynik.extend(gora);
    (Some(najlepszy), wynik)
}

/// `_nazywo_plan(edl)`.
pub(crate) fn _nazywo_plan(edl: &Dane) -> Dane {
    let w = edl
        .get("wynik")
        .filter(|x| x.prawda())
        .cloned()
        .unwrap_or_else(Dane::pusty);
    let bierz = |k: &str| w.get(k).cloned().unwrap_or(Dane::Null);
    Dane::slownik([
        ("ciec", bierz("ciec")),
        ("wyciete_s", bierz("wyciete_s")),
        ("przed_s", bierz("przed_s")),
        ("po_s", bierz("po_s")),
    ])
}

/// Pusty wynik `NaZywo.stan` (brak katalogu filmu).
pub(crate) fn nazywo_pusty() -> Dane {
    Dane::slownik([
        ("katalog", Dane::Null),
        ("etapy", Dane::List(Vec::new())),
        ("wideo", Dane::List(Vec::new())),
        ("film", Dane::Null),
        ("plan", Dane::Null),
        ("edl", Dane::Null),
        ("mowa", Dane::Null),
        ("projekt", Dane::Null),
    ])
}

pub(crate) type PodpisNazywo = Vec<(String, bool, i64, i64)>;
pub(crate) type WpisSkanu = (PodpisNazywo, Dane);
pub(crate) type WpisEdl = (Vec<i64>, Option<Dane>);

/// Podpis wpisów katalogu do pamięci `NaZywo` (jak `tuple(sorted(wpisy))`).
pub(crate) fn nazywo_podpis(wpisy: &[WpisNazywo]) -> PodpisNazywo {
    let mut podpis: PodpisNazywo = wpisy
        .iter()
        .map(|w| (w.nazwa.clone(), w.katalog, w.mtime_ns, w.rozmiar))
        .collect();
    podpis.sort_by(|a, b| {
        a.0.cmp(&b.0)
            .then(a.1.cmp(&b.1))
            .then(a.2.cmp(&b.2))
            .then(a.3.cmp(&b.3))
    });
    podpis
}

/// Wynik `NaZywo.stan` z gotowością liczona od zegara (`teraz`).
pub(crate) fn nazywo_na_zywo(baza: &Dane, teraz: f64) -> Dane {
    let wideo: Vec<Dane> = baza
        .get("wideo")
        .and_then(Dane::as_lista)
        .map(|l| {
            l.iter()
                .map(|w| {
                    let mut w = w.clone();
                    let gotowy = teraz - float_or(w.get("mtime"), 0.0) >= NAZYWO_SPOCZYNEK;
                    w.set("gotowy", Dane::Bool(gotowy));
                    w
                })
                .collect()
        })
        .unwrap_or_default();
    let film = wideo
        .iter()
        .rev()
        .find(|w| w.get("gotowy").is_some_and(Dane::prawda))
        .cloned()
        .unwrap_or(Dane::Null);
    let mut wynik = baza.clone();
    wynik.set("wideo", Dane::List(wideo));
    wynik.set("film", film);
    wynik
}

/// Stan `NaZywo` w rdzeniu: skan katalogów i cache planu EDL.
#[derive(Default, Debug)]
pub(crate) struct NaZywoRdzen {
    pub skan: std::collections::HashMap<String, WpisSkanu>,
    pub edl: std::collections::HashMap<String, WpisEdl>,
}

impl NaZywoRdzen {
    pub(crate) fn nowy() -> Self {
        NaZywoRdzen::default()
    }

    /// `_wczytaj_edl(p, klucz)`.
    pub(crate) fn wczytaj_edl(&mut self, p: &Path, klucz: (i64, i64)) -> Option<Dane> {
        let k = tekst_sciezki(p);
        if !p.is_file() {
            self.edl.remove(&k);
            return None;
        }
        let klucz_v = vec![klucz.0, klucz.1];
        if let Some((zapisany, dane)) = self.edl.get(&k)
            && *zapisany == klucz_v
        {
            return dane.clone();
        }
        let dane = czytaj_tekst(p)
            .ok()
            .and_then(|t| json_wczytaj(&t).ok())
            .filter(|d| d.jako_dict().is_some())
            .map(|d| _nazywo_plan(&d));
        if self.edl.len() > 64 {
            self.edl.clear();
        }
        self.edl.insert(k, (klucz_v, dane.clone()));
        dane
    }

    /// `_zbuduj(katalog, wpisy)`.
    pub(crate) fn zbuduj(&mut self, katalog: &Path, wpisy: &[WpisNazywo]) -> Dane {
        let mut posortowane: Vec<&WpisNazywo> = wpisy.iter().collect();
        posortowane.sort_by_key(|w| w.mtime_ns);
        let nazwa_kat = nazwa_sciezki(katalog);
        let rodzic_kat = rodzic_sciezki(katalog);
        let mut etapy: IndexMap<String, (Vec<String>, f64)> = IndexMap::new();
        for etap in NAZYWO_ETAPY {
            etapy.insert(etap.to_owned(), (Vec::new(), 0.0));
        }
        let mut wideo: Vec<Dane> = Vec::new();
        let mut inne: Vec<Dane> = Vec::new();
        let mut edl_sciezka: Option<String> = None;
        let mut edl_mtime = 0.0f64;
        let mut edl_klucz = (0i64, 0i64);
        let mut mowa: Option<(String, f64)> = None;
        for w in posortowane {
            let n = w.nazwa.clone();
            let k = w.katalog;
            let sek = w.mtime_ns as f64 / 1e9;
            let sciezka: Option<PathBuf> = if !k {
                let p = katalog.join(&n);
                if p.is_file() {
                    Some(p)
                } else {
                    Some(rodzic_kat.join(&n))
                }
            } else {
                None
            };
            let reszta = n
                .strip_prefix(nazwa_kat.as_str())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| n.clone());
            let mut etap = nazywo_etap(&reszta).map(ToOwned::to_owned);
            let jest_wideo = !k && media_kind(Path::new(&n)) == Some("video");
            if etap.is_none() && !jest_wideo {
                continue;
            }
            if etap.is_none() {
                etap = Some(format!("plik:{n}"));
                inne.push(Dane::slownik([
                    ("id", Dane::Str(format!("plik:{n}"))),
                    ("nazwa", Dane::Str(n.clone())),
                    ("pliki", Dane::List(vec![Dane::Str(n.clone())])),
                    ("czas", Dane::Float(sek)),
                ]));
            } else {
                let id = etap.clone().unwrap_or_default();
                let wpis = etapy.entry(id).or_default();
                wpis.0.push(n.clone());
                wpis.1 = wpis.1.max(sek);
            }
            if jest_wideo {
                let sc = sciezka.unwrap_or_else(|| rodzic_kat.join(&n));
                wideo.push(Dane::slownik([
                    ("path", Dane::Str(as_posix(&sc))),
                    ("nazwa", Dane::Str(n.clone())),
                    ("etap", Dane::Str(etap.clone().unwrap_or_default())),
                    ("mtime", Dane::Float(sek)),
                    ("rozmiar", Dane::Int(w.rozmiar)),
                ]));
            } else if n == "edl.json"
                && let Some(sc) = &sciezka
            {
                edl_sciezka = Some(as_posix(sc));
                edl_mtime = sek;
                edl_klucz = (w.mtime_ns, w.rozmiar);
            } else if n.ends_with(".mowa.json")
                && let Some(sc) = &sciezka
                && (mowa.is_none() || mowa.as_ref().is_some_and(|(_, m)| sek >= *m))
            {
                mowa = Some((as_posix(sc), sek));
            }
        }
        let nazwy: std::collections::HashSet<String> = wpisy.iter().map(|w| w.nazwa.clone()).collect();
        let projekt = wideo.iter().rev().find_map(|v| {
            let nazwa = v.get("nazwa")?.tekst();
            let szukana = format!("{}.edycja.json", rdzen_sciezki(Path::new(&nazwa)));
            if nazwy.contains(&szukana) {
                Some(Dane::slownik([
                    ("path", v.get("path").cloned().unwrap_or(Dane::Null)),
                    ("nazwa", v.get("nazwa").cloned().unwrap_or(Dane::Null)),
                ]))
            } else {
                None
            }
        });
        let plan = match &edl_sciezka {
            Some(p) => self.wczytaj_edl(Path::new(p), edl_klucz),
            None => None,
        };
        let mut etapy_out: Vec<Dane> = etapy
            .into_iter()
            .map(|(id, (pliki, czas))| {
                Dane::slownik([
                    ("id", Dane::Str(id)),
                    ("pliki", Dane::List(pliki.into_iter().map(Dane::Str).collect())),
                    ("czas", Dane::Float(czas)),
                ])
            })
            .collect();
        etapy_out.extend(inne);
        let edl_out = edl_sciezka.map(|p| Dane::slownik([("path", Dane::Str(p)), ("mtime", Dane::Float(edl_mtime))]));
        let mowa_out = mowa.map(|(p, m)| Dane::slownik([("path", Dane::Str(p)), ("mtime", Dane::Float(m))]));
        Dane::slownik([
            ("katalog", Dane::Str(as_posix(katalog))),
            ("etapy", Dane::List(etapy_out)),
            ("wideo", Dane::List(wideo)),
            ("plan", plan.unwrap_or(Dane::Null)),
            ("edl", edl_out.unwrap_or(Dane::Null)),
            ("mowa", mowa_out.unwrap_or(Dane::Null)),
            ("projekt", projekt.unwrap_or(Dane::Null)),
        ])
    }

    /// `_stan(teraz)` z `NaZywo`: skan, cache i gotowość.
    pub fn stan<F>(&mut self, ws: &Path, teraz: f64, mut zbuduj: F) -> Dane
    where
        F: FnMut(&Path, &[WpisNazywo]) -> Dane,
    {
        let out = ws.join("out");
        let start = if out.is_dir() { out.as_path() } else { ws };
        let (katalog, wpisy) = _nazywo_film(start);
        let Some(katalog) = katalog else {
            return nazywo_pusty();
        };
        let klucz = tekst_sciezki(&katalog);
        let podpis = nazywo_podpis(&wpisy);
        let baza = match self.skan.get(&klucz) {
            Some((p, b)) if *p == podpis => b.clone(),
            _ => {
                let b = zbuduj(&katalog, &wpisy);
                if self.skan.len() > 64 {
                    self.skan.clear();
                }
                self.skan.insert(klucz, (podpis, b.clone()));
                b
            }
        };
        nazywo_na_zywo(&baza, teraz)
    }
}

// ---- drzewo procesow (Windows Job Object) ----

#[cfg(windows)]
mod winjob {
    use std::ffi::c_void;

    #[repr(C)]
    #[derive(Default)]
    struct BasicLimit {
        per_process_user_time_limit: i64,
        per_job_user_time_limit: i64,
        limit_flags: u32,
        minimum_working_set_size: usize,
        maximum_working_set_size: usize,
        active_process_limit: u32,
        affinity: usize,
        priority_class: u32,
        scheduling_class: u32,
    }

    #[repr(C)]
    #[derive(Default)]
    struct IoCounters {
        read_operation_count: u64,
        write_operation_count: u64,
        other_operation_count: u64,
        read_transfer_count: u64,
        write_transfer_count: u64,
        other_transfer_count: u64,
    }

    #[repr(C)]
    #[derive(Default)]
    struct ExtendedLimit {
        basic: BasicLimit,
        io: IoCounters,
        process_memory_limit: usize,
        job_memory_limit: usize,
        peak_process_memory_used: usize,
        peak_job_memory_used: usize,
    }

    unsafe extern "system" {
        fn CreateJobObjectW(attrs: *mut c_void, name: *const u16) -> isize;
        fn SetInformationJobObject(job: isize, class: u32, info: *const c_void, len: u32) -> i32;
        fn AssignProcessToJobObject(job: isize, process: isize) -> i32;
        fn TerminateJobObject(job: isize, exit_code: u32) -> i32;
        fn CloseHandle(handle: isize) -> i32;
    }

    pub(crate) fn przypnij(handle: usize) -> Option<usize> {
        // SAFETY: wywołania WinAPI z poprawnymi typami i sprawdzanymi uchwytami.
        unsafe {
            let job = CreateJobObjectW(std::ptr::null_mut(), std::ptr::null());
            if job == 0 {
                return None;
            }
            let mut info = ExtendedLimit::default();
            info.basic.limit_flags = super::_JOB_KILL_ON_JOB_CLOSE;
            let ok = SetInformationJobObject(
                job,
                super::_JOB_EXTENDED_LIMIT_INFORMATION as u32,
                &info as *const ExtendedLimit as *const c_void,
                std::mem::size_of::<ExtendedLimit>() as u32,
            );
            if ok == 0 || AssignProcessToJobObject(job, handle as isize) == 0 {
                CloseHandle(job);
                return None;
            }
            Some(job as usize)
        }
    }

    pub(crate) fn zamknij(job: usize) {
        // SAFETY: zamykamy uchwyt zadania utworzony przez `przypnij`.
        unsafe {
            CloseHandle(job as isize);
        }
    }

    pub(crate) fn zabij(job: usize) {
        // SAFETY: kończymy procesy przypięte do zadania utworzonego przez `przypnij`.
        unsafe {
            TerminateJobObject(job as isize, 1);
        }
    }
}

/// Przypina proces do zadania Windows (na innych systemach nic nie robi).
pub(crate) fn przypnij_drzewo_handle(handle: usize) -> Option<usize> {
    #[cfg(windows)]
    {
        winjob::przypnij(handle)
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
        None
    }
}

/// Zamyka uchwyt zadania Windows.
pub(crate) fn zamknij_zadanie(handle: usize) {
    #[cfg(windows)]
    {
        winjob::zamknij(handle);
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
    }
}

/// Zabija całe drzewo procesu Windows.
pub(crate) fn zabij_zadanie(handle: usize) {
    #[cfg(windows)]
    {
        winjob::zabij(handle);
    }
    #[cfg(not(windows))]
    {
        let _ = handle;
    }
}

/// `zapisz_eksport(katalog, czesc, pid)` (znacznik trwającego eksportu).
pub fn zapisz_eksport(katalog: &Path, czesc: &Path, pid: Option<i64>) -> Result<(), Blad> {
    let pid = pid.unwrap_or_else(|| std::process::id() as i64);
    let d = Dane::slownik([("pid", Dane::Int(pid)), ("czesc", Dane::Str(tekst_sciezki(czesc)))]);
    let tekst = json_dumps(&d, None, false);
    let cel = katalog.join(ZNACZNIK_EKSPORTU);
    fs::write(&cel, tekst).map_err(|e| Blad::systemu(e, &cel))
}

/// `sprzataj_porzucone_eksporty(baza, pid)`.
pub fn sprzataj_porzucone_eksporty(baza: &Path, pid: Option<i64>) -> Vec<PathBuf> {
    let pid = pid.unwrap_or_else(|| std::process::id() as i64);
    let Ok(rd) = fs::read_dir(baza) else {
        return Vec::new();
    };
    let mut znaczniki: Vec<PathBuf> = rd
        .flatten()
        .map(|e| e.path().join(ZNACZNIK_EKSPORTU))
        .filter(|p| p.is_file())
        .collect();
    znaczniki.sort_by_key(|p| tekst_sciezki(p.as_path()));
    let mut usuniete = Vec::new();
    for znacznik in znaczniki {
        let Ok(tekst) = czytaj_tekst(&znacznik) else {
            continue;
        };
        let Ok(dane) = json_wczytaj(&tekst) else {
            continue;
        };
        if dane.jako_dict().is_none() {
            continue;
        }
        let cudzy = match dane.get("pid") {
            Some(Dane::Int(p)) => *p != pid,
            Some(v) if v.rownosc(&Dane::Int(pid)) => false,
            _ => true,
        };
        if !cudzy {
            continue;
        }
        let czesc_tekst = dane
            .get("czesc")
            .filter(|x| x.prawda())
            .map(Dane::tekst)
            .unwrap_or_default();
        let czesc = PathBuf::from(czesc_tekst);
        let nazwa = nazwa_sciezki(&czesc);
        if nazwa.starts_with('.') && nazwa.ends_with(".part.mp4") && czesc.is_file() {
            if fs::remove_file(&czesc).is_err() {
                continue;
            }
            usuniete.push(czesc);
        }
        if let Some(parent) = znacznik.parent() {
            let _ = fs::remove_dir_all(parent);
            usuniete.push(parent.to_path_buf());
        }
    }
    usuniete
}

// ==== KONIEC_CZESCI_4C2 ====

#[cfg(test)]
mod testy {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};

    static LICZNIK: AtomicU64 = AtomicU64::new(0);

    struct Temp(PathBuf);

    impl Temp {
        fn nowa(nazwa: &str) -> Self {
            let p = std::env::temp_dir().join(format!(
                "hq_edytor_{}_{}_{}",
                std::process::id(),
                LICZNIK.fetch_add(1, Ordering::Relaxed),
                nazwa
            ));
            let _ = fs::remove_dir_all(&p);
            fs::create_dir_all(&p).unwrap();
            Temp(p)
        }
        fn p(&self) -> &Path {
            &self.0
        }
    }

    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn d(tekst: &str) -> Dane {
        json_wczytaj(tekst).unwrap()
    }

    fn ctx_temp(t: &Temp) -> Kontekst {
        Kontekst::nowy(t.p())
    }

    #[test]
    fn test_py_float_str() {
        assert_eq!(py_float_str(1.0), "1.0");
        assert_eq!(py_float_str(0.1), "0.1");
    }

    #[test]
    fn test_zaokraglij() {
        assert_eq!(zaokraglij(1.23456, 2), 1.23);
        assert_eq!(zaokraglij(1.235, 2), 1.24);
    }

    #[test]
    fn test_zaokraglij_do_int() {
        assert_eq!(zaokraglij_do_int(2.5), 2);
        assert_eq!(zaokraglij_do_int(3.5), 4);
    }

    #[test]
    fn test_py_g() {
        assert_eq!(py_g(10.0), "10");
        assert_eq!(py_g(5.4), "5.4");
    }

    #[test]
    fn test_float_z_dane() {
        assert_eq!(float_z_dane(&Dane::Int(2)).unwrap(), 2.0);
        assert_eq!(float_z_dane(&Dane::Str(" 1.5 ".to_owned())).unwrap(), 1.5);
        assert!(float_z_dane(&Dane::Null).is_err());
    }

    #[test]
    fn test_int_z_dane() {
        assert_eq!(int_z_dane(&Dane::Bool(true)).unwrap(), 1);
        assert_eq!(int_z_dane(&Dane::Float(2.9)).unwrap(), 2);
        assert_eq!(int_z_dane(&Dane::Str("42".to_owned())).unwrap(), 42);
        assert!(int_z_dane(&Dane::Str("x".to_owned())).is_err());
    }

    #[test]
    fn test_float_or() {
        assert_eq!(float_or(Some(&Dane::Str("x".to_owned())), 3.0), 3.0);
        assert_eq!(float_or(Some(&Dane::Int(2)), 0.0), 2.0);
    }

    #[test]
    fn test_int_or() {
        assert_eq!(int_or(Some(&Dane::Str("x".to_owned())), 3), 3);
        assert_eq!(int_or(Some(&Dane::Int(2)), 0), 2);
    }

    #[test]
    fn test_tekst_sciezki() {
        assert_eq!(tekst_sciezki(Path::new("/a/b")), "/a/b");
    }

    #[test]
    fn test_nazwa_sciezki() {
        assert_eq!(nazwa_sciezki(Path::new("/a/b.txt")), "b.txt");
    }

    #[test]
    fn test_rodzic_sciezki() {
        assert_eq!(rodzic_sciezki(Path::new("/a/b")), PathBuf::from("/a"));
        assert_eq!(rodzic_sciezki(Path::new("b")), PathBuf::from("."));
    }

    #[test]
    fn test_sufiks_sciezki() {
        assert_eq!(sufiks_sciezki(Path::new("a.MP4")), ".MP4");
        assert_eq!(sufiks_sciezki(Path::new("a")), "");
    }

    #[test]
    fn test_rdzen_sciezki() {
        assert_eq!(rdzen_sciezki(Path::new("a/b.mp4")), "b");
        assert_eq!(rdzen_sciezki(Path::new("a.b.mp4")), "a.b");
    }

    #[test]
    fn test_z_nazwa() {
        assert_eq!(z_nazwa(Path::new("/a/b.mp4"), "c.json"), PathBuf::from("/a/c.json"));
        assert_eq!(z_nazwa(Path::new("b.mp4"), "c.json"), PathBuf::from("c.json"));
    }

    #[test]
    fn test_as_posix() {
        assert_eq!(as_posix(Path::new("/a/b")), "/a/b");
    }

    #[test]
    fn test_resolve_sciezki() {
        let t = Temp::nowa("resolve");
        let p = t.p().join("x");
        fs::write(&p, "x").unwrap();
        assert!(resolve_sciezki(&p).ends_with("x"));
    }

    #[test]
    fn test_nazwa_rodzica() {
        assert_eq!(nazwa_rodzica(Path::new("/a/b/c.mp4")), "b");
    }

    #[test]
    fn test_sciezka_z_dane() {
        assert_eq!(sciezka_z_dane(&Dane::Str("/a".to_owned())), Some(PathBuf::from("/a")));
        assert_eq!(
            sciezka_z_dane(&Dane::Path(PathBuf::from("/b"))),
            Some(PathBuf::from("/b"))
        );
        assert_eq!(sciezka_z_dane(&Dane::Null), None);
    }

    #[test]
    fn test_tekst_opcji() {
        assert_eq!(tekst_opcji(None), "None");
        assert_eq!(tekst_opcji(Some(&Dane::Str("x".to_owned()))), "x");
    }

    #[test]
    fn test_slownik_albo_pusty() {
        assert!(slownik_albo_pusty(Some(&Dane::pusty())).is_empty());
        assert_eq!(slownik_albo_pusty(Some(&d(r#"{"a": 1}"#))).len(), 1);
    }

    #[test]
    fn test_lista_albo_pusta() {
        assert!(lista_albo_pusta(Some(&Dane::Null)).is_empty());
        assert_eq!(lista_albo_pusta(Some(&d("[1, 2]"))).len(), 2);
    }

    #[test]
    fn test_num() {
        assert_eq!(num(Some(&Dane::Int(20)), 0.0, 10.0, 1.0), 10.0);
        assert_eq!(num(Some(&Dane::Str("x".to_owned())), 0.0, 10.0, 1.0), 1.0);
    }

    #[test]
    fn test_bez_bool() {
        assert!(bez_bool(Some(&Dane::Bool(true))).is_none());
        assert!(bez_bool(Some(&Dane::Int(1))).is_some());
    }

    #[test]
    fn test_liczba() {
        assert!(liczba(Some(&Dane::Int(1))));
        assert!(liczba(Some(&Dane::Float(1.5))));
        assert!(!liczba(Some(&Dane::Bool(true))));
        assert!(!liczba(Some(&Dane::Float(f64::NAN))));
    }

    #[test]
    fn test_f_liczba() {
        assert_eq!(f_liczba(1.23456), "1.2346");
        assert_eq!(f_liczba(1.0), "1");
    }

    #[test]
    fn test_json_wczytaj() {
        let d = json_wczytaj(r#"{"a": [1, true, null], "b": 2.5}"#).unwrap();
        assert_eq!(d.get("a").and_then(Dane::as_lista).unwrap().len(), 3);
        assert_eq!(d.get("b").map(Dane::tekst).unwrap(), "2.5");
    }

    #[test]
    fn test_dane_z_json() {
        let v: Value = serde_json::from_str(r#"{"a": 1}"#).unwrap();
        let d = dane_z_json(&v);
        assert_eq!(d.get("a").map(Dane::tekst).unwrap(), "1");
    }

    #[test]
    fn test_json_z_dane() {
        let d = d(r#"{"a": 1, "b": [2]}"#);
        let v = json_z_dane(&d);
        assert_eq!(v["a"], 1);
    }

    #[test]
    fn test_json_dumps() {
        let d = d(r#"{"a": 1, "b": [2, 3]}"#);
        assert_eq!(json_dumps(&d, None, false), r#"{"a": 1, "b": [2, 3]}"#);
    }

    #[test]
    fn test_czas_teraz() {
        assert!(czas_teraz() > 1_600_000_000.0);
    }

    #[test]
    fn test_czas_lokalny() {
        let (r, _, _, _, _, _) = czas_lokalny(1_700_000_000.0);
        assert!((2023..=2024).contains(&r));
    }

    #[test]
    fn test_data_iso() {
        let s = data_iso(1_700_000_000.0);
        assert_eq!(s.len(), 10);
        assert_eq!(&s[4..5], "-");
        assert_eq!(&s[7..8], "-");
    }

    #[test]
    fn test_data_czas_nazwa() {
        let s = data_czas_nazwa(1_700_000_000.0);
        assert_eq!(s.len(), 15);
        assert!(s.chars().all(|c| c.is_ascii_digit() || c == '-'));
    }

    #[test]
    fn test_sha256_hex() {
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
    }

    #[test]
    fn test_sha1_hex() {
        assert_eq!(sha1_hex(b"abc"), "a9993e364706816aba3e25717850c26c9cd0d89d");
    }

    #[test]
    fn test_losowy_hex() {
        let s = losowy_hex(16);
        assert_eq!(s.len(), 16);
        assert!(s.chars().all(|c| c.is_ascii_hexdigit()));
    }

    #[test]
    fn test_base64() {
        assert_eq!(base64(b"abc"), "YWJj");
        assert_eq!(base64(b""), "");
    }

    #[test]
    fn test_crc32() {
        assert_eq!(crc32(b"123456789"), 0xcbf43926);
    }

    #[test]
    fn test_adler32() {
        assert_eq!(adler32(b"Wikipedia"), 0x11E60398);
    }

    #[test]
    fn test_zlib_stored() {
        let z = zlib_stored(b"abc");
        assert_eq!(&z[..2], &[0x78, 0x01]);
        assert!(z.len() > 7);
    }

    #[test]
    fn test_blank_png() {
        let t = Temp::nowa("png");
        let p = t.p().join("a.png");
        blank_png(&p, 3, 2).unwrap();
        let b = fs::read(&p).unwrap();
        assert_eq!(&b[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn test_zapisz_atomowo() {
        let t = Temp::nowa("atom");
        let p = t.p().join("a.txt");
        zapisz_atomowo(&p, "ala").unwrap();
        assert_eq!(fs::read_to_string(&p).unwrap(), "ala");
    }

    #[test]
    fn test_zajmij_zamek_zmian() {
        let t = Temp::nowa("zamek");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let b = zajmij_zamek_zmian(&video, &mut || Ok(())).unwrap();
        assert!(t.p().join(".film.zmiany.lock").is_file());
        drop(b);
    }

    #[test]
    fn test_zmiany_path() {
        assert_eq!(
            zmiany_path(Path::new("/a/film.mp4")),
            PathBuf::from("/a/film.zmiany.json")
        );
    }

    #[test]
    fn test_project_path() {
        assert_eq!(
            project_path(Path::new("/a/film.mp4")),
            PathBuf::from("/a/film.edycja.json")
        );
    }

    #[test]
    fn test_media_kind() {
        assert_eq!(media_kind(Path::new("a.MP4")), Some("video"));
        assert_eq!(media_kind(Path::new("a.png")), Some("image"));
        assert_eq!(media_kind(Path::new("a.mp3")), Some("audio"));
        assert_eq!(media_kind(Path::new("a.txt")), None);
    }

    #[test]
    fn test_rdzen() {
        assert_eq!(_rdzen("Kot,"), "kot");
    }

    #[test]
    fn test_media_kind_dane() {
        assert_eq!(media_kind_dane(Path::new("a.mp4")), Some("video"));
    }

    #[test]
    fn test_lista_id() {
        assert!(_lista_id(&d(r#"[{"id":"a"},{"id":"b"}]"#)));
        assert!(!_lista_id(&d(r#"[{"id":"a"},{"id":"a"}]"#)));
        assert!(!_lista_id(&d(r#"[{"id":""}]"#)));
    }

    #[test]
    fn test_fragment() {
        let d0 = d(r#"{"clips":[{"id":"a","x":1}]}"#);
        let d1 = d(r#"{"clips":[{"id":"a","x":2}]}"#);
        let mut przed = IndexMap::new();
        let mut po = IndexMap::new();
        _fragment("clips", &d0, &d1, "clips", true, &mut przed, &mut po);
        assert!(przed.contains_key("clips"));
        assert!(po.contains_key("clips"));
    }

    #[test]
    fn test_zmiana_fragmenty() {
        let p0 = d(r#"{"clips":[{"id":"a","x":1}],"rev":1}"#);
        let p1 = d(r#"{"clips":[{"id":"a","x":2}],"rev":2}"#);
        let (przed, po) = zmiana_fragmenty(&p0, &p1);
        assert!(przed.get("clips").is_some());
        assert!(po.get("clips").is_some());
        assert!(przed.get("rev").is_none());
    }

    #[test]
    fn test_scal() {
        let cur = d(r#"{"a":1,"b":2}"#);
        let cel = d(r#"{"a":3}"#);
        let wzor = d(r#"{"a":1,"b":2}"#);
        let w = _scal(&cur, &cel, &wzor);
        assert_eq!(w.get("a").map(Dane::tekst).unwrap(), "3");
        assert!(w.get("b").is_none());
    }

    #[test]
    fn test_zastosuj_klucz() {
        let mut dane = d(r#"{"a":1}"#);
        let f = d(r#"{"v":2}"#);
        _zastosuj_klucz(&mut dane, "a", &f, None);
        assert_eq!(dane.get("a").map(Dane::tekst).unwrap(), "2");
        let mut dane = d(r#"{"a":1}"#);
        let f = d(r#"{"brak":true}"#);
        _zastosuj_klucz(&mut dane, "a", &f, None);
        assert!(dane.get("a").is_none());
    }

    #[test]
    fn test_zmiana_zastosuj() {
        let proj = d(r#"{"clips":[{"id":"a","x":1}]}"#);
        let frag = d(r#"{"clips":{"el":{"a":{"id":"a","x":2}},"ids":["a"]}}"#);
        let out = zmiana_zastosuj(&proj, &frag, None);
        assert_eq!(
            out.get("clips").and_then(Dane::as_lista).unwrap()[0]
                .get("x")
                .map(Dane::tekst)
                .unwrap(),
            "2"
        );
    }

    #[test]
    fn test_zakres_el() {
        let mut lay = HashMap::new();
        lay.insert("c1".to_owned(), (0.0, 2.0));
        assert_eq!(_zakres_el("clips", &d(r#"{"id":"c1"}"#), &lay), Some((0.0, 2.0)));
        assert_eq!(
            _zakres_el("texts", &d(r#"{"start":1,"end":2}"#), &lay),
            Some((1.0, 2.0))
        );
    }

    #[test]
    fn test_zmiana_zakres() {
        let p0 = d(r#"{"clips":[{"id":"a","kind":"video","src":"x","in":0,"out":2}]}"#);
        let p1 = d(r#"{"clips":[{"id":"a","kind":"video","src":"x","in":0,"out":3}]}"#);
        let (przed, po) = zmiana_fragmenty(&p0, &p1);
        let (a, b) = zmiana_zakres(&p0, &p1, &przed, &po);
        assert!(b >= a);
    }

    #[test]
    fn test_zmiany_wczytaj() {
        let t = Temp::nowa("zmiany");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        assert!(zmiany_wczytaj(&video).is_empty());
    }

    #[test]
    fn test_zmiana_na_liste() {
        let z = d(r#"{"id":"z1","op":"tnij","powod":"p","kto":"k","kiedy":1,"przed":{},"po":{},"status":"czeka"}"#);
        let out = zmiana_na_liste(&z);
        assert_eq!(out.get("id").map(Dane::tekst).unwrap(), "z1");
        assert!(out.get("przed").is_none());
    }

    #[test]
    fn test_zmiana_stany() {
        let t = Temp::nowa("stany");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let p0 = d(r#"{"clips":[]}"#);
        let p1 = d(r#"{"clips":[{"id":"c1","kind":"video","src":"a.mp4","in":0,"out":2}]}"#);
        let z = zmiana_dodaj(&video, &p0, &p1, "dodaj", "powod", "kto", "", &mut || Ok(()))
            .unwrap()
            .unwrap();
        let id = z.get("id").unwrap().tekst();
        let st = zmiana_stany(&video, &id).unwrap();
        assert_eq!(st.get("id").map(|x| x.tekst()).unwrap(), id);
    }

    #[test]
    fn test_zmiany_zapisz() {
        let t = Temp::nowa("zapisz");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let z = d(r#"{"id":"z1","op":"x"}"#);
        zmiany_zapisz(&video, &[z]).unwrap();
        assert_eq!(zmiany_wczytaj(&video).len(), 1);
    }

    #[test]
    fn test_zmiana_dodaj() {
        let t = Temp::nowa("dodaj");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let p0 = d(r#"{"clips":[]}"#);
        let p1 = d(r#"{"clips":[{"id":"c1","kind":"video","src":"a.mp4","in":0,"out":2}]}"#);
        let z = zmiana_dodaj(&video, &p0, &p1, "dodaj", "powod", "kto", "polecenie", &mut || Ok(())).unwrap();
        assert!(z.is_some());
        let z = zmiana_dodaj(&video, &p0, &p0, "dodaj", "x", "kto", "", &mut || Ok(())).unwrap();
        assert!(z.is_none());
    }

    #[test]
    fn test_recenzja_regula() {
        let z = d(r#"{"op":"dodaj","powod":"powod"}"#);
        let s = recenzja_regula(&z, "odrzuc", "nota");
        assert_eq!(s, "Odrzucone w edytorze HQ: dodaj „powod”: nota");
        let s = recenzja_regula(&z, "popraw", "nota");
        assert!(s.starts_with("Do poprawy"));
    }

    #[test]
    fn test_rdzen_reguly() {
        assert_eq!(_rdzen_reguly("Kot, Pies!"), "kot pies");
    }

    #[test]
    fn test_regula_filmu() {
        let t = Temp::nowa("regula");
        let video = t.p().join("film.mp4");
        assert_eq!(regula_filmu(&video, "Nie rób tego").unwrap(), 1);
        assert_eq!(regula_filmu(&video, "nie rób tego").unwrap(), 2);
        let tekst = fs::read_to_string(t.p().join(RECENZJA_REGULY)).unwrap();
        assert!(tekst.contains("(×2)"));
    }

    #[test]
    fn test_recenzja_decyzja_core() {
        let t = Temp::nowa("decyzja");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let p0 = d(r#"{"clips":[]}"#);
        let p1 = d(r#"{"clips":[{"id":"c1","kind":"video","src":"a.mp4","in":0,"out":2}]}"#);
        let z = zmiana_dodaj(&video, &p0, &p1, "dodaj", "powod", "kto", "", &mut || Ok(()))
            .unwrap()
            .unwrap();
        let id = z.get("id").unwrap().tekst();
        let w = recenzja_decyzja_core(&video, &id, "zostaw", "", &mut || Ok(())).unwrap();
        assert_eq!(
            w.wynik.get("zmiana").unwrap().get("status").map(Dane::tekst).unwrap(),
            "zostawiona"
        );
        assert!(recenzja_decyzja_core(&video, "brak", "zostaw", "", &mut || Ok(())).is_err());
    }

    #[test]
    fn test_plik_roboczy() {
        assert!(plik_roboczy(Path::new("qa-test.mp4")));
        assert!(!plik_roboczy(Path::new("film.mp4")));
    }

    #[test]
    fn test_zakres_strony() {
        let proj = d(r#"{"zKodu":{"strona":{"plik":"/a/index.html"},"ujecia":{"/s/o.mp4":2.0}}}"#);
        let c = d(r#"{"kind":"video","src":"/s/o.mp4","in":0.5,"out":1.25}"#);
        assert_eq!(zakres_strony(&proj, &c), Some((2.5, 3.25)));
        assert_eq!(
            zakres_strony(&proj, &d(r#"{"kind":"video","src":"/x.mp4","in":0,"out":1}"#)),
            None
        );
    }

    #[test]
    fn test_num_wartosc() {
        assert_eq!(_num(Some(&Dane::Int(5)), 0.0, 10.0, 1.0), 5.0);
        assert_eq!(_num(None, 0.0, 10.0, 1.0), 1.0);
    }

    #[test]
    fn test_even() {
        assert_eq!(_even(3.0), 2);
        assert_eq!(_even(2.4), 2);
        assert_eq!(_even(0.0), 2);
    }

    #[test]
    fn test_kadr_eksportu() {
        assert_eq!(kadr_eksportu(2160, 3840), (1080, 1920));
        assert_eq!(kadr_eksportu(3840, 2160), (1920, 1080));
        assert_eq!(kadr_eksportu(720, 1280), (720, 1280));
    }

    #[test]
    fn test_zanik() {
        let (a, b) = zanik(&d(r#"{"fadeIn":1,"fadeOut":3}"#), 2.0);
        assert_eq!(json_z_dane(&a), serde_json::json!(1.0));
        assert_eq!(json_z_dane(&b), serde_json::json!(1.0));
        let (a, b) = zanik(&d(r#"{"fadeIn":0}"#), 2.0);
        assert!(matches!((a, b), (Dane::Int(0), Dane::Int(0))));
    }

    #[test]
    fn liczby_calkowite_na_granicy_tylko_na_zadanie() {
        let projekt = d(r#"{"clips":[{"src":"/a.mp4","out":2,"volume":5,"fx":0,"zoom":1.5,"fadeOut":9}]}"#);
        let mut resolve = |s: &str| Some(PathBuf::from(s));
        let klip = |calkowite: bool, resolve: &mut dyn FnMut(&str) -> Option<PathBuf>| {
            let p = normalize_z(&projekt, resolve, calkowite).unwrap();
            let k = p.get("clips").and_then(Dane::as_lista).unwrap()[0].clone();
            ["volume", "fx", "fy", "zoom", "fade_in", "fade_out"].map(|x| json_dumps(k.get(x).unwrap(), None, false))
        };
        assert_eq!(klip(true, &mut resolve), ["2", "0", "0.5", "1.5", "0", "1.0"]);
        assert_eq!(klip(false, &mut resolve), ["2.0", "0.0", "0.5", "1.5", "0.0", "1.0"]);
    }

    #[test]
    fn test_ciche_ciecie() {
        assert_eq!(ciche_ciecie(1.0), 0.025);
        assert_eq!(ciche_ciecie(0.04), 0.01);
    }

    #[test]
    fn test_ciagly() {
        let a = d(r#"{"kind":"video","src":"a","in":0,"out":2}"#);
        let b = d(r#"{"kind":"video","src":"a","in":2,"out":3}"#);
        assert!(ciagly(Some(&a), Some(&b)));
        assert!(!ciagly(Some(&a), None));
    }

    #[test]
    fn test_ciagle_audio() {
        let a = d(r#"{"src":"a","in":0,"out":2,"start":0}"#);
        let b = d(r#"{"src":"a","in":2,"out":3,"start":2}"#);
        assert!(ciagle_audio(&a, &b));
    }

    #[test]
    fn test_afade() {
        assert_eq!(afade(0.0, 0.0, 0.0, 1.0), "");
        assert!(afade(0.5, 0.25, 1.0, 2.0).contains("afade=t=in:st=1:d=0.5:curve=tri"));
    }

    #[test]
    fn test_sciszanie_norm() {
        assert!(sciszanie_norm(Some(&d(r#"{"wlacz":false}"#))).is_none());
        assert_eq!(
            sciszanie_norm(None).unwrap().get("db").map(Dane::tekst).unwrap(),
            "14.0"
        );
    }

    #[test]
    fn test_rola_z_nazwy() {
        assert_eq!(
            _rola_z_nazwy(&d(r#"{"label":"efekt"}"#), Path::new("x.mp3")),
            Some("efekt")
        );
        assert_eq!(
            _rola_z_nazwy(&d(r#"{"label":""}"#), Path::new("lektor/x.mp3")),
            Some("mowa")
        );
        assert_eq!(
            _rola_z_nazwy(&d(r#"{"label":"muzyka"}"#), Path::new("x.mp3")),
            Some("muzyka")
        );
    }

    #[test]
    fn test_rola_audio() {
        assert_eq!(rola_audio(&d(r#"{"rola":"mowa"}"#), Path::new("x.mp3"), 1.0), "mowa");
        assert_eq!(rola_audio(&d(r#"{}"#), Path::new("x.mp3"), 20.0), "muzyka");
        assert_eq!(rola_audio(&d(r#"{}"#), Path::new("x.mp3"), 1.0), "efekt");
    }

    #[test]
    fn test_rola_niepewna() {
        assert!(rola_niepewna(&d(r#"{}"#), Path::new("x.mp3"), 20.0));
        assert!(!rola_niepewna(&d(r#"{}"#), Path::new("x.mp3"), 1.0));
    }

    #[test]
    fn test_vad_cmd() {
        let c = vad_cmd(Path::new("/a.mp4"), 5.0, "stt");
        assert_eq!(c[0], "stt");
        assert!(c.contains(&"--mowa".to_owned()));
    }

    #[test]
    fn test_rola_z_vad() {
        assert_eq!(rola_z_vad(&d(r#"{"czesc":0.6}"#)).unwrap(), "mowa");
        assert_eq!(rola_z_vad(&d(r#"{"czesc":0.2}"#)).unwrap(), "muzyka");
    }

    #[test]
    fn test_klucz_cmd() {
        let c = klucz_cmd(Path::new("/a.mp4"), "ffmpeg");
        assert_eq!(c[0], "ffmpeg");
        assert!(c.iter().any(|x| x.contains("astats")));
    }

    #[test]
    fn test_klucz_z_wyjscia() {
        assert_eq!(
            klucz_z_wyjscia("RMS_level=-20\nRMS_level=-inf\nRMS_level=-101.5").unwrap(),
            vec![-20, -100, -100]
        );
    }

    #[test]
    fn test_sciszanie_graf() {
        let p = d(r#"{"sciszanie":{"wlacz":true},"audio":[{"rola":"muzyka"},{"rola":"mowa"}]}"#);
        let (role, mowa) = sciszanie_graf(&p, true).unwrap();
        assert_eq!(role.len(), 2);
        assert!(mowa.contains(&"ac".to_owned()));
        assert!(mowa.contains(&"m1".to_owned()));
        assert!(sciszanie_graf(&d(r#"{"sciszanie":false,"audio":[]}"#), false).is_none());
    }

    #[test]
    fn test_normalize() {
        let t = Temp::nowa("normalize");
        let src = t.p().join("a.mp4");
        fs::write(&src, "x").unwrap();
        let project = d(r#"{"canvas":{"w":1920,"h":1080,"fps":30},"clips":[{"src":"a.mp4","in":0,"out":1}]}"#);
        let mut resolve = |s: &str| -> Option<PathBuf> { if s == "a.mp4" { Some(src.clone()) } else { None } };
        let out = normalize(&project, &mut resolve).unwrap();
        assert_eq!(out.get("clips").and_then(Dane::as_lista).unwrap().len(), 1);
        assert_eq!(out.get("canvas").unwrap().get("w").map(Dane::tekst).unwrap(), "1920");
    }

    #[test]
    fn test_glos_norm() {
        assert_eq!(
            glos_norm(Some(&Dane::Str("mocny".to_owned()))),
            Some("mocny".to_owned())
        );
        assert_eq!(glos_norm(Some(&Dane::Str("x".to_owned()))), None);
    }

    #[test]
    fn test_normalize_typo() {
        let raw = d(
            r##"{"motyw":"kino","akcent":"#ff0000","bloki":[{"start":0,"end":2,"slowa":[{"t":0,"tekst":"Ala","waga":3}]}]}"##,
        );
        let out = normalize_typo(Some(&raw), 2.0);
        assert_eq!(out.get("motyw").map(Dane::tekst).unwrap(), "kino");
        assert_eq!(out.get("bloki").and_then(Dane::as_lista).unwrap().len(), 1);
    }

    #[test]
    fn test_efekt_norm() {
        let out = efekt_norm(Some(&d(
            r#"{"rodzaj":"pierscien","predkosc":40,"nachylenie":14,"powtorz":false}"#,
        )))
        .unwrap();
        assert_eq!(out.get("rodzaj").map(Dane::tekst).unwrap(), "pierscien");
        assert_eq!(out.get("powtorz").map(Dane::tekst).unwrap(), "False");
    }

    #[test]
    fn test_typo_warstwy() {
        let b = d(r#"{"efekt":{"rodzaj":"pierscien"},"slowa":[]}"#);
        assert_eq!(typo_warstwy(&b), vec!["tyl", "przod"]);
        let b = d(r#"{"warstwa":"tyl","slowa":[{"tekst":"a"}]}"#);
        assert_eq!(typo_warstwy(&b), vec!["tyl"]);
    }

    #[test]
    fn test_kamera_ruch_norm() {
        let out = kamera_ruch_norm(Some(&d(r#"{"ruch":"najazd","sila":0.5,"krzywa":"plynnie"}"#)), 3).unwrap();
        assert_eq!(out.get("ruch").map(Dane::tekst).unwrap(), "najazd");
        assert!(kamera_ruch_norm(Some(&d(r#"{"ruch":"x"}"#)), 3).is_none());
    }

    #[test]
    fn test_kamera_z() {
        assert_eq!(kamera_z(&d(r#"{"warstwa":"tyl"}"#)), 1.3);
        assert_eq!(kamera_z(&d(r#"{"warstwa":"przod"}"#)), 0.8);
        assert_eq!(kamera_z(&d(r#"{"z":1.5}"#)), 1.5);
    }

    #[test]
    fn test_kamera_auto() {
        let mut stan = d(r#"{"wcisnieta":false,"od":0,"spokoj":0}"#);
        let b = d(r#"{"start":0,"end":1,"slowa":[],"warstwa":"tyl"}"#);
        let out = kamera_auto(&b, "spokojna", &mut stan).unwrap();
        assert_eq!(out.get("ruch").map(Dane::tekst).unwrap(), "najazd");
    }

    #[test]
    fn test_kamera_ruchy() {
        let typo = d(r#"{"bloki":[{"start":0,"end":1,"kamera":{"ruch":"najazd","sila":0.5,"krzywa":"plynnie"}}]}"#);
        assert_eq!(kamera_ruchy(&typo).len(), 1);
    }

    #[test]
    fn test_kamera_krzywa() {
        assert_eq!(kamera_krzywa("plynnie", 0.5), 0.5);
        assert_eq!(kamera_krzywa("uderzenie", 0.5), 0.875);
    }

    #[test]
    fn odjazd_ze_spoczynku() {
        let typo = d(r#"{"bloki": [
            {"start": 0, "end": 1, "slowa": [{"tekst": "Raz"}], "kamera": {"ruch": "odjazd"}},
            {"start": 1.5, "end": 3, "slowa": [{"tekst": "Dwa"}], "kamera": {"ruch": "przesuniecie"}}
        ]}"#);
        let odc = kamera_odcinki(&normalize_typo(Some(&typo), 3.0));
        assert!(kamera_stan(&odc[..1], 0.0).0 > 0.0, "odjazd zaczyna się z bliska");
        assert_eq!(kamera_stan(&odc[..1], 1.0), (0.0, 0.0, 0.0));
        assert_eq!(kamera_stan(&odc, 1.5), (0.0, 0.0, 0.0));
    }

    #[test]
    fn test_kamera_stan() {
        let odc = vec![d(
            r#"{"a":0,"b":1,"c":1,"krzywa":"plynnie","s0":[0,0,0],"s1":[0.2,0.1,0]}"#,
        )];
        let (z, x, y) = kamera_stan(&odc, 0.5);
        assert!((z - 0.1).abs() < 1e-9);
        assert!((x - 0.05).abs() < 1e-9);
        assert_eq!(y, 0.0);
        let odc = vec![d(
            r#"{"a":0,"b":1,"c":1,"krzywa":"plynnie","s0":[0.16,0,0],"s1":[0,0,0]}"#,
        )];
        let (z, x, y) = kamera_stan(&odc, 0.0);
        assert!((z - 0.16).abs() < 1e-9 && x.abs() < 1e-9 && y.abs() < 1e-9);
    }

    #[test]
    fn test_kamera_odcinki() {
        let typo = d(r#"{"bloki":[{"start":0,"end":1,"kamera":{"ruch":"najazd","sila":0.5,"krzywa":"plynnie"}}]}"#);
        assert!(!kamera_odcinki(&typo).is_empty());
    }

    #[test]
    fn test_kamera_suma() {
        let odc = vec![d(
            r#"{"a":0,"b":1,"c":1,"krzywa":"plynnie","s0":[0,0,0],"s1":[0.2,0.1,0]}"#,
        )];
        let s = _kamera_suma(&odc, (0.0, 0.0, 0.0), 30.0);
        assert!(!s.is_empty());
    }

    #[test]
    fn test_kamera_filter() {
        assert_eq!(kamera_filter(&Dane::pusty(), 30.0), "");
        let typo = d(r#"{"kamera":{"styl":"spokojna"},"bloki":[]}"#);
        assert!(kamera_filter(&typo, 30.0).is_empty());
    }

    #[test]
    fn test_plik_listy() {
        assert_eq!(plik_listy(Path::new("/a/b.png")), "file '/a/b.png'");
        assert_eq!(plik_listy(Path::new("/a/b'c.png")), "file '/a/b'\\''c.png'");
    }

    #[test]
    fn test_typo_concat() {
        let t = Temp::nowa("typo");
        let png = t.p().join("a.png");
        fs::write(&png, "x").unwrap();
        let blank = t.p().join("blank.png");
        fs::write(&blank, "x").unwrap();
        let dest = t.p().join("lista.ffconcat");
        let out = typo_concat(&[(1.0, Some(png.clone())), (0.5, None)], &blank, &dest).unwrap();
        assert_eq!(out, Some(dest.clone()));
        assert!(fs::read_to_string(&dest).unwrap().contains("ffconcat version 1.0"));
        assert_eq!(typo_concat(&[(1.0, None)], &blank, &dest).unwrap(), None);
    }

    #[test]
    fn test_layout_clips() {
        let clips = d(r#"[{"in":0,"out":2},{"in":1,"out":3,"speed":2}]"#)
            .as_lista()
            .unwrap()
            .clone();
        let l = layout_clips(&clips);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].1, 0.0);
        assert_eq!(l[0].2, 2.0);
        assert_eq!(l[1].2, 3.0);
    }

    #[test]
    fn test_przejscia_osi() {
        let clips = d(r#"[{"in":0,"out":2,"transition":{"type":"fade","dur":0.5}},{"in":0,"out":2}]"#)
            .as_lista()
            .unwrap()
            .clone();
        let tr = przejscia_osi(&clips, 25);
        assert!(tr[0].is_some());
        assert!(tr[1].is_none());
    }

    #[test]
    fn test_przypiete() {
        let m = d(r#"{"id":"a","src":"x.mp4","in":0,"out":4,"start":0}"#);
        let l0 = vec![(d(r#"{"id":"c1","src":"x.mp4","in":0,"out":4}"#), 0.0, 4.0)];
        let l1 = vec![(d(r#"{"id":"c1","src":"x.mp4","in":0,"out":4}"#), 0.0, 4.0)];
        let mut uzyte = HashSet::new();
        let out = przypiete(&m, &l0, &l1, &[Dane::Str("c1".to_owned())], &mut uzyte);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_remap_times() {
        let p0 = d(r#"{"clips":[{"id":"a","kind":"video","src":"x","in":0,"out":2}],"texts":[]}"#);
        let p1 = d(
            r#"{"clips":[{"id":"a","kind":"video","src":"x","in":0,"out":3}],"texts":[{"start":0,"end":1,"text":"t"}]}"#,
        );
        let out = remap_times(&p0, &p1);
        assert_eq!(out.get("clips").and_then(Dane::as_lista).unwrap().len(), 1);
    }

    /// Te same liczby co test „karaoke idzie z mową” w tests/js/hq_front.test.cjs.
    #[test]
    fn remap_times_przenosi_slowa_karaoke() {
        let p0 = d(
            r#"{"clips":[{"id":"a","src":"f.mp4","in":0,"out":10,"speed":1},{"id":"b","src":"f.mp4","in":10,"out":20,"speed":1}],
            "texts":[{"id":"t1","start":12,"end":14,"text":"raz dwa trzy","words":[[0,0.5,"raz"],[0.8,1.2,"dwa"],[1.4,1.9,"trzy"]]}],"audio":[],"notes":[]}"#,
        );
        for (klip, start, koniec, slowa) in [
            (
                r#"{"id":"b","src":"f.mp4","in":10,"out":20,"speed":2}"#,
                11.0,
                12.0,
                [[0.0, 0.25], [0.4, 0.6], [0.7, 0.95]],
            ),
            (
                r#"{"id":"b","src":"f.mp4","in":10,"out":20,"speed":0.5}"#,
                14.0,
                18.0,
                [[0.0, 1.0], [1.6, 2.4], [2.8, 3.8]],
            ),
            (
                r#"{"id":"b","src":"f.mp4","in":13,"out":20,"speed":1}"#,
                10.0,
                11.0,
                [[0.0, 0.0], [0.0, 0.2], [0.4, 0.9]],
            ),
        ] {
            let mut p1 = p0.clone();
            let a = p0.get("clips").and_then(Dane::as_lista).unwrap()[0].clone();
            p1.set("clips", Dane::List(vec![a, d(klip)]));
            let out = remap_times(&p0, &p1);
            let t = &out.get("texts").and_then(Dane::as_lista).unwrap()[0];
            assert_eq!(
                (float_or(t.get("start"), -1.0), float_or(t.get("end"), -1.0)),
                (start, koniec)
            );
            let w: Vec<[f64; 2]> = (t.get("words").and_then(Dane::as_lista).unwrap().iter())
                .map(|w| w.jako_lista().unwrap())
                .map(|w| [float_or(w.first(), -1.0), float_or(w.get(1), -1.0)])
                .collect();
            assert_eq!(w, slowa, "{klip}");
        }
    }

    /// Te same liczby co test „słowa sprzed początku osi” w tests/js/hq_front.test.cjs.
    #[test]
    fn remap_times_zostawia_slowa_sprzed_poczatku_osi() {
        let p0 = d(
            r#"{"clips":[{"id":"a","src":"f.mp4","in":0,"out":10,"speed":1}],"audio":[],"notes":[],"texts":[
            {"id":"t1","start":0,"end":2,"words":[[-1,-0.5,"raz"],[-0.2,0.4,"dwa"],[0.5,1,"trzy"]]}]}"#,
        );
        let ciecie = r#"[{"id":"a","src":"f.mp4","in":0,"out":5},{"id":"a2","src":"f.mp4","in":8,"out":10}]"#;
        let wstawka = r#"[{"id":"n","src":"g.mp4","in":0,"out":3},{"id":"a","src":"f.mp4","in":0,"out":10}]"#;
        for (klipy, start) in [(ciecie, 0.0), (wstawka, 3.0)] {
            let mut p1 = p0.clone();
            p1.set("clips", d(klipy));
            let out = remap_times(&p0, &p1);
            let t = &out.get("texts").and_then(Dane::as_lista).unwrap()[0];
            assert_eq!(float_or(t.get("start"), -1.0), start);
            let w: Vec<[f64; 2]> = (t.get("words").and_then(Dane::as_lista).unwrap().iter())
                .map(|w| w.jako_lista().unwrap())
                .map(|w| [float_or(w.first(), 9.0), float_or(w.get(1), 9.0)])
                .collect();
            assert_eq!(w, [[-1.0, -0.5], [-0.2, 0.4], [0.5, 1.0]], "{klipy}");
        }
    }

    /// Te same liczby co test „dwa i trzy cięcia w jednym klipie” w tests/js/hq_front.test.cjs.
    #[test]
    fn remap_times_kilka_ciec_w_jednym_klipie() {
        // (klipy przed, klipy po, chwila muzyki i uwagi, blok typografii, napisy, wynik w tej samej kolejności)
        let przypadki = [
            (
                r#"[["a","f",0,20,1]]"#,
                r#"[["a","f",0,5,1],["a1","f",8,12,1],["a2","f",15,20,1]]"#,
                (13.0, 9.0),
                ([13.0, 17.0], [9.0, 11.0]),
                r#"[["koniec",9,13,[[0,1,"raz"],[3.5,3.8,"yyy"]]],["start",13,17,[[0.5,1,"yyy"],[2.5,3,"dwa"]]],["oba",6,14,[]],["caly",13,14,[]]]"#,
                r#"[["koniec",6,9,[[0,1,"raz"],[3,3,"yyy"]]],["start",9,11,[[0,0,"yyy"],[0.5,1,"dwa"]]],["oba",5,9,[]]]"#,
            ),
            (
                r#"[["a","f",0,20,1]]"#,
                r#"[["a","f",0,5,1],["a1","f",8,12.9,1],["a2","f",13.5,20,1]]"#,
                (13.0, 9.9),
                ([12.0, 14.5], [9.0, 10.9]),
                r#"[["k",12,14.5,[[0,0.8,"raz"],[1,1.4,"yyy"],[1.6,2,"dwa"]]]]"#,
                r#"[["k",9,10.9,[[0,0.8,"raz"],[0.9,0.9,"yyy"],[1,1.4,"dwa"]]]]"#,
            ),
            (
                r#"[["p","g",0,4,1],["a","f",10,50,2]]"#,
                r#"[["p","g",0,4,1],["a","f",10,14,2],["a1","f",18,26,2],["a2","f",30,38,2],["a3","f",42,50,2]]"#,
                (19.0, 14.0),
                ([13.0, 16.0], [10.0, 12.0]),
                r#"[["koniec",10,13,[[0,1,"raz"],[2.5,2.8,"yyy"]]],["start",13,16,[]],["trzecie",19,22,[]],["oba",7,19,[]],["caly",12.5,13.5,[]]]"#,
                r#"[["koniec",8,10,[[0,1,"raz"],[2,2,"yyy"]]],["start",10,12,[]],["trzecie",14,16,[]],["oba",6,14,[]]]"#,
            ),
            (
                r#"[["a","f",0,20,1]]"#,
                r#"[["a","f",3,8,1],["a1","f",10,20,1]]"#,
                (1.0, 0.0),
                ([1.0, 9.0], [0.0, 5.0]),
                r#"[["start",1,5,[]],["koniec",6,9,[]]]"#,
                r#"[["start",0,2,[]],["koniec",3,5,[]]]"#,
            ),
            (
                r#"[["a","f",0,10,1],["b","f",0,10,1]]"#,
                r#"[["a","f",0,2,1],["a1","f",3,6,1],["a2","f",7,10,1],["b","f",0,2,1],["b1","f",3,6,1],["b2","f",7,10,1]]"#,
                (16.5, 13.0),
                ([16.5, 18.0], [13.0, 14.0]),
                r#"[["start",16.5,18,[]],["koniec",14,16.5,[]]]"#,
                r#"[["start",13,14,[]],["koniec",11,13,[]]]"#,
            ),
        ];
        let krotki = |tekst: &str, pola: &[&str]| -> Dane {
            let lista = d(tekst).as_lista().unwrap().clone();
            Dane::List(
                (lista.iter())
                    .map(|k| {
                        let mut x = Dane::pusty();
                        for (pole, v) in pola.iter().zip(k.as_lista().unwrap()) {
                            x.set(pole, v.clone());
                        }
                        x
                    })
                    .collect(),
            )
        };
        let liczba = |x: &Dane, pole: &str| float_or(x.get(pole), -99.0);
        let napisy = |x: &Dane| -> Vec<String> {
            (x.as_lista().unwrap().iter())
                .map(|t| {
                    let slowa: Vec<[f64; 2]> = (t.get("words").and_then(Dane::as_lista).unwrap().iter())
                        .map(|w| w.jako_lista().unwrap())
                        .map(|w| [float_or(w.first(), -99.0), float_or(w.get(1), -99.0)])
                        .collect();
                    let id = t.get("id").unwrap().tekst();
                    format!("{id} {} {} {slowa:?}", liczba(t, "start"), liczba(t, "end"))
                })
                .collect()
        };
        const KLIP: [&str; 5] = ["id", "src", "in", "out", "speed"];
        const NAPIS: [&str; 4] = ["id", "start", "end", "words"];
        for (przed, po, (chwila, chwila_po), (blok, blok_po), teksty, teksty_po) in przypadki {
            let mut p0 = d(&format!(
                r#"{{"audio":[{{"id":"m","start":{chwila},"in":0,"out":4}}],"notes":[{{"id":"n","t":{chwila}}}],
                "typo":{{"bloki":[{{"id":"b","start":{},"end":{},"slowa":[]}}]}}}}"#,
                blok[0], blok[1]
            ));
            p0.set("clips", krotki(przed, &KLIP));
            p0.set("texts", krotki(teksty, &NAPIS));
            let mut p1 = p0.clone();
            p1.set("clips", krotki(po, &KLIP));
            let out = remap_times(&p0, &p1);
            assert_eq!(
                napisy(out.get("texts").unwrap()),
                napisy(&krotki(teksty_po, &NAPIS)),
                "{po}"
            );
            let pierwszy = |x: &Dane, pole: &str| x.get(pole).and_then(Dane::as_lista).unwrap()[0].clone();
            assert_eq!(liczba(&pierwszy(&out, "audio"), "start"), chwila_po, "muzyka: {po}");
            assert_eq!(liczba(&pierwszy(&out, "notes"), "t"), chwila_po, "uwaga: {po}");
            let b = pierwszy(out.get("typo").unwrap(), "bloki");
            assert_eq!([liczba(&b, "start"), liczba(&b, "end")], blok_po, "typografia: {po}");
        }
    }

    #[test]
    fn test_karaoke_words() {
        let t = d(r##"{"hl":"#fff","text":"Ala ma","words":[[0,1],[1,2]]}"##);
        assert_eq!(karaoke_words(&t), Some(vec!["Ala".to_owned(), "ma".to_owned()]));
        assert!(karaoke_words(&d(r##"{"hl":"#fff","text":"Ala","words":[]}"##)).is_none());
    }

    #[test]
    fn test_karaoke_windows() {
        let t = d(r##"{"hl":"#fff","text":"Ala ma","words":[[0,1],[0.5,1]]}"##);
        let w = karaoke_windows(&t, 0.0, 2.0).unwrap();
        assert_eq!(w.as_lista().unwrap().len(), 2);
    }

    #[test]
    fn test_karaoke_concat() {
        let t = Temp::nowa("karaoke");
        let blank = t.p().join("blank.png");
        let png = t.p().join("k.png");
        fs::write(&blank, "x").unwrap();
        fs::write(&png, "x").unwrap();
        let p = d(r#"{"duration":2.0,"texts":[{"i":0,"kara":[[0,1,0]]}]}"#);
        let mut pngs = HashMap::new();
        pngs.insert(0, vec![png]);
        let dest = t.p().join("k.ffconcat");
        assert!(karaoke_concat(&p, &pngs, &blank, &dest).unwrap().is_some());
        let p0 = d(r#"{"duration":2.0,"texts":[]}"#);
        assert!(karaoke_concat(&p0, &pngs, &blank, &dest).unwrap().is_none());
    }

    #[test]
    fn test_atempo() {
        assert_eq!(_atempo(1.0), "");
        assert_eq!(_atempo(4.0), "atempo=2.0,atempo=2.000000");
        assert_eq!(_atempo(0.25), "atempo=0.5,atempo=0.500000");
    }

    #[test]
    fn test_f() {
        assert_eq!(_f(1.5), "1.5");
    }

    #[test]
    fn test_cover_filter() {
        let c = d(r#"{"zoom":1,"fx":0.5,"fy":0.5}"#);
        assert_eq!(
            cover_filter(1080, 1920, &c),
            "scale=1080:1920:force_original_aspect_ratio=increase,crop=1080:1920:(iw-1080)*0.5:(ih-1920)*0.5"
        );
    }

    #[test]
    fn test_r4() {
        assert_eq!(_r4(0.123456), 0.1235);
    }

    #[test]
    fn test_kolor_style_dane() {
        let s = kolor_style_dane();
        assert_eq!(s.jako_dict().unwrap().len(), 7);
    }

    #[test]
    fn test_kolor_norm() {
        let out = kolor_norm(Some(&d(r#"{"brightness":50,"look":"kinowy"}"#))).unwrap();
        assert_eq!(out.get("brightness").map(Dane::tekst).unwrap(), "50");
        assert_eq!(out.get("look").map(Dane::tekst).unwrap(), "kinowy");
        assert!(kolor_norm(Some(&d("{}"))).is_none());
    }

    #[test]
    fn test_krzywa_norm() {
        assert!(_krzywa_norm(Some(&d("[[0,0],[1,1]]"))).is_none());
        assert!(_krzywa_norm(Some(&d("[[0,0],[0.5,0.8],[1,1]]"))).is_some());
    }

    #[test]
    fn test_kolor_domyslne() {
        let out = kolor_domyslne("kinowy");
        assert_eq!(out.get("contrast").map(Dane::tekst).unwrap(), "14");
    }

    #[test]
    fn test_kolor_tabele() {
        let (tab, sat) = kolor_tabele(Some(&d(r#"{"contrast":20}"#))).unwrap();
        assert!(tab.get("r").is_some());
        assert!(sat > 0.0);
    }

    #[test]
    fn test_kolor_macierz() {
        let m = kolor_macierz(1.0);
        assert!((m[0][0] - 1.0).abs() < 1e-9);
        assert!(m[0][1].abs() < 1e-9);
    }

    #[test]
    fn test_krzywa_tab() {
        let tab = _krzywa_tab_help();
        assert_eq!(tab.len(), 5);
        assert_eq!(tab[0], 0.0);
        assert_eq!(tab[4], 1.0);
    }

    fn _krzywa_tab_help() -> Vec<f64> {
        _krzywa_tab(&[(0.0, 0.0), (1.0, 1.0)], 4)
    }

    #[test]
    fn test_z_tabeli() {
        assert_eq!(_z_tabeli(&[0.0, 1.0], 0.5), 0.5);
    }

    #[test]
    fn test_odcinki() {
        assert_eq!(_odcinki(&[0.0, 0.25, 0.5, 0.75, 1.0], 0.5), 0.5);
    }

    #[test]
    fn test_hsv() {
        let (h, s, v) = _hsv(1.0, 0.0, 0.0);
        assert_eq!((h, s, v), (0.0, 1.0, 1.0));
    }

    #[test]
    fn test_skora_waga() {
        assert!(skora_waga(0.8, 0.5, 0.4) > 0.0);
    }

    #[test]
    fn test_apple_log() {
        let (r, g, b) = _apple_log(0.5, 0.5, 0.5);
        assert!(r > 0.0 && (r - g).abs() < 1e-3 && (g - b).abs() < 1e-3);
    }

    fn kubelek(t: &Temp) -> PathBuf {
        let p = t.p().join("looki");
        fs::create_dir_all(&p).unwrap();
        let cube = p.join("x.cube");
        fs::write(
            &cube,
            "TITLE \"x\"\nLUT_3D_SIZE 2\n0 0 0\n1 0 0\n0 1 0\n1 1 0\n0 0 1\n1 0 1\n0 1 1\n1 1 1\n",
        )
        .unwrap();
        cube
    }

    #[test]
    fn test_kolor_looki_katalogi() {
        let t = Temp::nowa("looki");
        kubelek(&t);
        let ctx = ctx_temp(&t);
        assert!(kolor_looki_katalogi(&ctx).iter().any(|p| p.ends_with("looki")));
    }

    #[test]
    fn test_kolor_look_plik() {
        let t = Temp::nowa("lookplik");
        let cube = kubelek(&t);
        let ctx = ctx_temp(&t);
        assert_eq!(kolor_look_plik("x", &ctx), Some(cube.clone()));
        assert_eq!(kolor_look_plik(&cube.to_string_lossy(), &ctx), Some(cube));
        assert_eq!(kolor_look_plik("nie-ma", &ctx), None);
    }

    #[test]
    fn test_kolor_look_domyslne() {
        let t = Temp::nowa("lookdom");
        kubelek(&t);
        let ctx = ctx_temp(&t);
        let out = kolor_look_domyslne("x", &ctx);
        assert_eq!(out.get("sila").map(Dane::tekst).unwrap(), "0.35");
    }

    #[test]
    fn test_kolor_z_lookiem() {
        let t = Temp::nowa("zlook");
        kubelek(&t);
        let ctx = ctx_temp(&t);
        let out = kolor_z_lookiem(None, "x", Some(0.5), &ctx);
        assert_eq!(out.get("look").unwrap().get("sila").map(Dane::tekst).unwrap(), "0.5");
    }

    #[test]
    fn test_kolor_cube_tekst() {
        let s = kolor_cube_tekst(&[(0.0, 0.0, 0.0), (1.0, 1.0, 1.0)], 2, "Test");
        assert!(s.contains("TITLE \"Test\""));
        assert!(s.contains("LUT_3D_SIZE 2"));
    }

    #[test]
    fn look_z_opisem_spoza_utf8_dziala_w_eksporcie() {
        let t = Temp::nowa("look1250");
        let plik = t.p().join("Zachód.cube");
        // Opis w windows-1250, a tablica zamienia każdy kolor na czerwień.
        let mut cube = b"# Ciep\xB3y zach\xF3d s\xB3o\xF1ca\nLUT_3D_SIZE 2\n".to_vec();
        cube.extend_from_slice("1 0 0\n".repeat(8).as_bytes());
        fs::write(&plik, cube).unwrap();
        let look = _look_fn(plik.to_str().unwrap(), &ctx_temp(&t)).expect("look widoczny w podglądzie zniknął z filmu");
        assert_eq!(look.f(0.2, 0.4, 0.6), (1.0, 0.0, 0.0));
    }

    #[test]
    fn test_kolor_cube_wczytaj() {
        let t = Temp::nowa("cube");
        let p = kubelek(&t);
        let (n, lut) = kolor_cube_wczytaj(&p).unwrap();
        assert_eq!(n, 2);
        assert_eq!(lut.len(), 8);
    }

    #[test]
    fn test_kolor_cube_probka() {
        let f = kolor_cube_probka(
            2,
            vec![
                (0.0, 0.0, 0.0),
                (1.0, 0.0, 0.0),
                (0.0, 1.0, 0.0),
                (1.0, 1.0, 0.0),
                (0.0, 0.0, 1.0),
                (1.0, 0.0, 1.0),
                (0.0, 1.0, 1.0),
                (1.0, 1.0, 1.0),
            ],
        );
        assert_eq!(f.f(0.0, 0.0, 0.0), (0.0, 0.0, 0.0));
        assert_eq!(f.f(1.0, 1.0, 1.0), (1.0, 1.0, 1.0));
    }

    #[test]
    fn test_kolor_punkt() {
        let t = Temp::nowa("punkt");
        let ctx = ctx_temp(&t);
        let k = kolor_norm(Some(&d(r#"{"ekspozycja":1}"#)));
        let f = _kolor_punkt(k.as_ref(), &ctx).unwrap();
        assert!(f.f(0.2, 0.2, 0.2).0 > 0.2);
        assert!(_kolor_punkt(None, &ctx).is_none());
    }

    #[test]
    fn test_look_fn_plik() {
        let t = Temp::nowa("lookfn");
        let cube = kubelek(&t);
        let ctx = ctx_temp(&t);
        let f = _look_fn_plik(&cube, 1, 2, &ctx).unwrap();
        assert_eq!(f.f(0.0, 0.0, 0.0), (0.0, 0.0, 0.0));
    }

    #[test]
    fn test_look_fn() {
        let t = Temp::nowa("lookfn2");
        kubelek(&t);
        let ctx = ctx_temp(&t);
        assert!(_look_fn("x", &ctx).is_some());
        assert!(_look_fn("nie-ma", &ctx).is_none());
    }

    #[test]
    fn test_kolor_lut() {
        let t = Temp::nowa("lut");
        let ctx = ctx_temp(&t);
        let lut = kolor_lut(Some(&d(r#"{"ekspozycja":1}"#)), 3, &ctx).unwrap();
        assert_eq!(lut.len(), 27);
    }

    #[test]
    fn test_kolor_klucz() {
        let t = Temp::nowa("klucz");
        let ctx = ctx_temp(&t);
        let k = kolor_klucz(Some(&d(r#"{"ekspozycja":1}"#)), &ctx).unwrap();
        assert_eq!(k.len(), 20);
        assert!(kolor_klucz(Some(&d("{}")), &ctx).is_none());
    }

    #[test]
    fn test_kolor_lut_plik() {
        let t = Temp::nowa("lutplik");
        let ctx = ctx_temp(&t);
        let katalog = t.p().join("cache");
        let p = kolor_lut_plik(Some(&d(r#"{"ekspozycja":1}"#)), Some(katalog.as_path()), &ctx)
            .unwrap()
            .unwrap();
        assert!(p.is_file());
        assert!(
            kolor_lut_plik(Some(&d("{}")), Some(katalog.as_path()), &ctx)
                .unwrap()
                .is_none()
        );
        // Plik w miejscu katalogu: zapisać się nie da na żadnym systemie i z żadnymi prawami.
        let zajete = t.p().join("zajete");
        fs::write(&zajete, "").unwrap();
        let zapis = |ctx: &Kontekst| kolor_lut_plik(Some(&d(r#"{"ekspozycja":1}"#)), Some(&zajete), ctx).unwrap_err();
        assert!(matches!(zapis(&ctx), Blad::System { .. }));
        let panel = Kontekst {
            eksport_panelu: true,
            ..ctx
        };
        let blad = zapis(&panel).to_string();
        assert!(blad.contains("Nie udało się") && blad.contains("Could not"), "{blad}");
        assert!(!blad.contains("zajete"), "{blad}");
    }

    #[test]
    fn test_kolor_lut_png() {
        let t = Temp::nowa("lutpng");
        let ctx = ctx_temp(&t);
        let png = kolor_lut_png(Some(&d("{}")), 2, &ctx);
        assert_eq!(&png[..8], b"\x89PNG\r\n\x1a\n");
    }

    #[test]
    fn test_sciezka_filtra() {
        assert_eq!(_sciezka_filtra(Path::new("/a/b")).unwrap(), "'/a/b'");
        assert!(_sciezka_filtra(Path::new("/a/b'c")).is_err());
    }

    #[test]
    fn test_kolor_wykonczenie() {
        assert_eq!(kolor_wykonczenie(None, "k", 1080), "");
        let s = kolor_wykonczenie(Some(&d(r#"{"winieta":0.5}"#)), "k", 1080);
        assert!(s.contains("hypot"));
    }

    #[test]
    fn test_kolor_filter() {
        let t = Temp::nowa("filtr");
        let ctx = ctx_temp(&t);
        assert_eq!(kolor_filter(None, "k", 1080, &ctx).unwrap(), "");
        let s = kolor_filter(Some(&d(r#"{"wykonczenie":{"winieta":0.5}}"#)), "k", 1080, &ctx).unwrap();
        assert!(s.contains("hypot"));
    }

    #[test]
    fn test_kolor_wejscie() {
        assert_eq!(kolor_wejscie(None, ""), "");
        assert!(kolor_wejscie(Some(&d(r#"{"wejscie":"hlg"}"#)), "").contains("zscale"));
        assert_eq!(kolor_wejscie(Some(&d(r#"{"wejscie":"hlg"}"#)), "SDR"), "SDR");
    }

    #[test]
    fn test_kolor_lancuch() {
        let t = Temp::nowa("lancuch");
        let ctx = ctx_temp(&t);
        let s = kolor_lancuch(Some(&d(r#"{"wykonczenie":{"winieta":0.5}}"#)), "", 1080, "k", &ctx).unwrap();
        assert!(s.contains("hypot"));
    }

    #[test]
    fn test_kolor_scopes_vf() {
        let t = Temp::nowa("scopes");
        let ctx = ctx_temp(&t);
        let s = kolor_scopes_vf(None, "", &ctx).unwrap();
        assert!(s.contains("xstack"));
    }

    #[test]
    fn test_kolor_pomiar_cmd() {
        let c = kolor_pomiar_cmd(Path::new("/a.mp4"), 1.0, 2.0, "ffmpeg", "");
        assert_eq!(c[0], "ffmpeg");
        assert!(c.iter().any(|x| x.contains("signalstats")));
    }

    #[test]
    fn test_kolor_z_pomiaru() {
        let log = "lavfi.signalstats.YAVG=100\nlavfi.signalstats.YLOW=20\nlavfi.signalstats.YHIGH=200\nlavfi.signalstats.SATAVG=20\n";
        let out = kolor_z_pomiaru(log).unwrap();
        assert!(out.get("color").is_some());
        assert!(kolor_z_pomiaru("").is_none());
    }

    #[test]
    fn test_glos_filter() {
        assert_eq!(glos_filter(None, None), "");
        assert!(!glos_filter(Some("lekki"), None).is_empty());
    }

    #[test]
    fn test_glos_opoznienie() {
        assert_eq!(glos_opoznienie(None), 0.0);
        assert!(glos_opoznienie(Some("mocny")) > 0.0);
    }

    #[test]
    fn test_glos_auto() {
        assert!(!glos_auto(Some(-40.0)).is_empty());
    }

    #[test]
    fn test_szum_cmd() {
        let c = szum_cmd(Path::new("/a.mp4"), "ffmpeg", 0.0, 600.0);
        assert_eq!(c[0], "ffmpeg");
        assert!(c.iter().any(|x| x.contains("astats")));
    }

    #[test]
    fn test_szum_z_logu() {
        let log = (0..10)
            .map(|i| format!("lavfi.astats.Overall.RMS_level=-{}", 40 + i))
            .collect::<Vec<_>>()
            .join("\n");
        assert_eq!(szum_z_logu(&log), Some(-48.0));
        assert!(szum_z_logu("").is_none());
    }

    #[test]
    fn test_szum_zakresy() {
        let p = d(r#"{"clips":[{"src":"a.mp4","in":2,"out":5,"voice":"mocny"}],"audio":[]}"#);
        let out = szum_zakresy(&p);
        assert!(out.get("a.mp4").is_some());
        assert_eq!(out.jako_dict().unwrap().len(), 1);
    }

    #[test]
    fn test_glos_wejscie() {
        let (wej, filtr) = glos_wejscie(1.0, 2.0, Some("lekki"), None);
        assert!(wej.contains(&"-ss".to_owned()));
        assert!(filtr.contains("atrim"));
    }

    #[test]
    fn test_glos_probka_cmd() {
        let c = glos_probka_cmd(
            Path::new("/a.mp4"),
            1.0,
            2.0,
            Some("lekki"),
            None,
            Path::new("/o.mp3"),
            "ffmpeg",
        );
        assert_eq!(c[0], "ffmpeg");
    }

    #[test]
    fn test_blur_filter() {
        let s = blur_filter(1080, 1920, 0);
        assert!(s.contains("boxblur="));
        assert!(s.contains("[bb0]"));
    }

    #[test]
    fn test_rozmycie_przejscia() {
        let s = rozmycie_przejscia(0, 2.0, 25, 40.0, 0.5, 0.5);
        assert!(s.contains("sendcmd="));
        assert!(s.contains("gblur@pb0"));
    }

    #[test]
    fn test_maska_dir() {
        assert_eq!(maska_dir(Path::new("/a/film.mp4")), PathBuf::from("/a/film.maska"));
    }

    #[test]
    fn test_k3() {
        assert_eq!(_k3(None, 1.0), "1.000");
        assert_eq!(_k3(Some(&Dane::Float(1.2)), 0.0), "1.200");
    }

    #[test]
    fn test_maska_klucz() {
        let p = d(
            r#"{"clips":[{"src":"a.mp4","in":0,"out":1,"fit":"cover","fx":0.5,"fy":0.5,"zoom":1}],"canvas":{"w":1920,"h":1080,"fps":30}}"#,
        );
        let k = maska_klucz(&p);
        assert!(k.contains("a.mp4"));
        assert!(k.contains("1920x1080"));
    }

    #[test]
    fn test_maska_indeks() {
        let t = Temp::nowa("maska");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let raw = d(r#"{"canvas":{"w":1920,"h":1080,"fps":30}}"#);
        let dir = maska_dir(&video);
        fs::create_dir_all(&dir).unwrap();
        let idx = Dane::slownik([
            ("klucz", Dane::Str(maska_klucz(&raw))),
            ("fps", Dane::Float(30.0)),
            ("klatki", Dane::List(vec![Dane::Int(0)])),
        ]);
        fs::write(dir.join("indeks.json"), json_dumps(&idx, None, false)).unwrap();
        assert!(maska_indeks(&video, &raw).is_some());
    }

    #[test]
    fn test_maska_concat() {
        let t = Temp::nowa("maskacat");
        let video = t.p().join("film.mp4");
        fs::write(&video, "x").unwrap();
        let raw = d(r#"{"canvas":{"w":1920,"h":1080,"fps":30}}"#);
        let dir = maska_dir(&video);
        fs::create_dir_all(&dir).unwrap();
        let idx = Dane::slownik([
            ("klucz", Dane::Str(maska_klucz(&raw))),
            ("fps", Dane::Float(30.0)),
            ("klatki", Dane::List(vec![Dane::Int(0)])),
            ("w", Dane::Int(16)),
            ("h", Dane::Int(16)),
        ]);
        fs::write(dir.join("indeks.json"), json_dumps(&idx, None, false)).unwrap();
        fs::write(dir.join("k000000.png"), "x").unwrap();
        let p = d(
            r#"{"canvas":{"w":1920,"h":1080,"fps":30},"duration":1.0,"typo":{"bloki":[{"start":0,"end":1,"warstwa":"tyl","slowa":[{"z":1.5}]}]}}"#,
        );
        assert!(maska_concat(&video, &raw, &p, t.p()).unwrap().is_some());
        let p0 = d(r#"{"canvas":{"w":1920,"h":1080,"fps":30},"duration":1.0,"typo":{"bloki":[]}}"#);
        assert!(maska_concat(&video, &raw, &p0, t.p()).unwrap().is_none());
    }

    #[test]
    fn test_xfade_graph() {
        let tr = vec![Dane::Null, Dane::Null];
        let g = xfade_graph(&tr, &[1.0, 1.0], 25);
        assert!(g.iter().any(|x| x.contains("concat")));
    }

    #[test]
    fn test_przeplywnosc() {
        assert_eq!(przeplywnosc(1920, 1080), (10.0, 12.0));
        assert_eq!(przeplywnosc(1, 1), (2.0, 2.0));
    }

    #[test]
    fn test_vaapi_qp() {
        assert_eq!(vaapi_qp(19, "medium"), 21);
        assert_eq!(vaapi_qp(19, "veryfast"), 23);
        assert_eq!(vaapi_qp(19, "ultrafast"), 19);
    }

    #[test]
    fn test_vaapi_wyjscie() {
        let c = _vaapi_wyjscie(18, "medium", true, None);
        assert_eq!(c[0], "-c:v");
        assert!(c.contains(&"CQP".to_owned()));
        let c = _vaapi_wyjscie(18, "veryfast", false, Some((1920, 1080)));
        assert!(c.contains(&"VBR".to_owned()));
    }

    #[test]
    fn test_karty_vaapi() {
        let _ = karty_vaapi();
    }

    #[test]
    fn test_enc_limits() {
        let c = enc_limits();
        assert!(c.contains(&"-threads".to_owned()));
    }

    #[test]
    fn test_tryb_kodera() {
        let _ = tryb_kodera();
    }

    #[test]
    fn test_koder_wideo_z() {
        let enc = enc_limits();
        let k = koder_wideo_z(20, "veryfast", false, None, "cpu", None, &enc).unwrap();
        assert_eq!(k.rodzaj, "cpu");
        let k = koder_wideo_z(20, "veryfast", false, None, "vaapi", Some("/dev/dri/renderD128"), &enc).unwrap();
        assert_eq!(k.rodzaj, "vaapi");
        assert!(koder_wideo_z(20, "veryfast", false, None, "zly", None, &enc).is_err());
    }

    #[test]
    fn test_build_command() {
        let t = Temp::nowa("build");
        let ctx = ctx_temp(&t);
        let p = d(
            r#"{"canvas":{"w":320,"h":240,"fps":25},"duration":1.0,"clips":[{"id":"c1","kind":"video","src":"/a.mp4","in":0,"out":1}],"texts":[],"audio":[]}"#,
        );
        let kod = Koder {
            rodzaj: "cpu".to_owned(),
            wejscie: vec![],
            wyjscie: vec!["-c:v".to_owned(), "libx264".to_owned()],
            koniec: String::new(),
        };
        let opcje = OpcjeBuild {
            ffmpeg: "ffmpeg",
            karaoke: None,
            typo: None,
            maska: None,
            sdr: None,
            szum: None,
        };
        let cmd = build_command(&p, &HashMap::new(), &[], Path::new("/o.mp4"), &opcje, &kod, &ctx).unwrap();
        assert!(cmd.contains(&"-filter_complex".to_owned()));
        assert!(cmd.contains(&"libx264".to_owned()));
    }

    #[test]
    fn test_sciszanie_miks() {
        let mut g = Vec::new();
        let plan = (
            vec![(0, "muzyka".to_owned()), (1, "mowa".to_owned())],
            vec!["m1".to_owned()],
        );
        let wej = sciszanie_miks(&mut g, &plan, 14.0);
        assert!(!g.is_empty());
        assert!(wej.contains(&"[smg]".to_owned()));
    }

    #[test]
    fn test_obrot() {
        assert_eq!(obrot(&d(r#"{"side_data_list":[{"rotation":90}]}"#)), 90);
        assert_eq!(obrot(&d(r#"{"tags":{"rotate":"180"}}"#)), 180);
    }

    #[test]
    fn test_hdr() {
        let h = hdr(&d(
            r#"{"color_transfer":"smpte2084","color_primaries":"bt2020","color_space":"bt2020nc"}"#,
        ))
        .unwrap();
        assert_eq!(h.get("rodzaj").map(Dane::tekst).unwrap(), "HDR10 (PQ)");
        assert!(hdr(&d("{}")).is_none());
    }

    #[test]
    fn test_sdr_filter() {
        let h = hdr(&d(r#"{"color_transfer":"smpte2084"}"#));
        let s = sdr_filter(h.as_ref());
        assert!(s.contains("zscale"));
        assert_eq!(sdr_filter(None), "");
    }

    #[test]
    fn test_sdr_16bit() {
        let s = sdr_filter(hdr(&d(r#"{"color_transfer":"smpte2084"}"#)).as_ref());
        assert!(sdr_16bit(&s).ends_with("format=yuv444p16le"));
        assert_eq!(sdr_16bit("x"), "x");
    }

    #[test]
    fn test_probe_z() {
        let json = r#"{"format":{"duration":"2.5"},"streams":[{"codec_type":"video","codec_name":"h264","width":1920,"height":1080,"r_frame_rate":"30/1"}]}"#;
        let out = probe_z(Path::new("/a.mp4"), "ffprobe", |_| Ok(json.to_owned()), &mut || Ok(())).unwrap();
        assert_eq!(out.get("ok").map(Dane::tekst).unwrap(), "True");
        assert_eq!(out.get("duration").map(Dane::tekst).unwrap(), "2.5");
        let out = probe_z(
            Path::new("/a.mp4"),
            "ffprobe",
            |_| Err(Blad::bez_sciezki(io::Error::other("x"))),
            &mut || Ok(()),
        )
        .unwrap();
        assert_eq!(out.get("ok").map(Dane::tekst).unwrap(), "False");
    }

    #[test]
    fn test_export_name() {
        let t = Temp::nowa("export");
        let video = t.p().join("film.mp4");
        assert_eq!(export_name(&video).unwrap(), t.p().join("film-edycja.mp4"));
        fs::write(t.p().join("film-edycja.mp4"), "x").unwrap();
        assert_eq!(export_name(&video).unwrap(), t.p().join("film-edycja-2.mp4"));
    }

    #[test]
    fn test_parse_progress() {
        assert_eq!(parse_progress("out_time_us=1500000\n"), Some(1.5));
        assert_eq!(parse_progress("x=1\n"), None);
    }

    #[test]
    fn test_srt_sec() {
        assert_eq!(srt_sec("00:01:02,500").unwrap(), Some(62.5));
    }

    #[test]
    fn test_parse_srt() {
        let s = "1\n00:00:01,000 --> 00:00:02,500\nAla ma\n\n2\n00:00:03,000 --> 00:00:04,000\nKota\n";
        let out = parse_srt(s, 5000).unwrap();
        assert_eq!(out.len(), 2);
        assert_eq!(out[0].get("text").map(Dane::tekst).unwrap(), "Ala ma");
    }

    #[test]
    fn test_srt_ts() {
        assert_eq!(srt_ts(62.5), "00:01:02,500");
    }

    #[test]
    fn test_to_srt() {
        let lines = d(r#"[{"start":1.0,"end":2.5,"text":"Ala"}]"#)
            .as_lista()
            .unwrap()
            .clone();
        assert!(to_srt(&lines).contains("00:00:01,000 --> 00:00:02,500"));
    }

    #[test]
    fn test_auto_srt_path() {
        assert_eq!(
            auto_srt_path(Path::new("/a/film.mp4")),
            PathBuf::from("/a/film.auto.srt")
        );
    }

    #[test]
    fn test_stt_bin_z() {
        assert_eq!(
            stt_bin_z(|_| Some("/x/jarvo-stt".to_owned())),
            Some("/x/jarvo-stt".to_owned())
        );
    }

    #[test]
    fn test_stt_bin() {
        let _ = stt_bin();
    }

    #[test]
    fn test_kroje_css() {
        assert_eq!(kroje_css(None, None).unwrap(), "");
        let t = Temp::nowa("kroje");
        fs::write(
            t.p().join("kroje.css"),
            "@font-face { font-family: \"A\"; src: url(a.woff2); }\n.b { font-family: \"B\"; }\n",
        )
        .unwrap();
        fs::write(t.p().join("a.woff2"), "abc").unwrap();
        let css = kroje_css(Some(t.p()), None).unwrap();
        assert!(css.contains("data:font/woff2;base64,"));
        let mut rodziny = HashSet::new();
        rodziny.insert("B".to_owned());
        let css = kroje_css(Some(t.p()), Some(&rodziny)).unwrap();
        assert!(!css.contains("@font-face"));
    }

    #[test]
    fn test_tools_z() {
        let out = tools_z(|n| Some(format!("/bin/{n}")));
        assert_eq!(out.get("ffmpeg").map(Dane::tekst).unwrap(), "/bin/ffmpeg");
        assert_eq!(out.get("ffprobe").map(Dane::tekst).unwrap(), "/bin/ffprobe");
    }

    #[test]
    fn test_tools() {
        let out = tools();
        assert!(out.get("ffmpeg").is_some());
    }

    #[test]
    fn test_przypnij_drzewo_handle() {
        assert_eq!(przypnij_drzewo_handle(0), None);
    }

    #[test]
    fn test_zamknij_zadanie() {
        zamknij_zadanie(0);
    }

    #[test]
    fn test_zabij_zadanie() {
        zabij_zadanie(0);
    }

    #[test]
    fn test_zapisz_eksport() {
        let t = Temp::nowa("eksport");
        let czesc = t.p().join(".film.part.mp4");
        zapisz_eksport(t.p(), &czesc, Some(123)).unwrap();
        let dane = d(&fs::read_to_string(t.p().join(ZNACZNIK_EKSPORTU)).unwrap());
        assert_eq!(dane.get("pid").map(Dane::tekst).unwrap(), "123");
    }

    #[test]
    fn test_sprzataj_porzucone_eksporty() {
        let t = Temp::nowa("sprzataj");
        let baza = t.p().join("baza");
        let katalog = baza.join("stary");
        fs::create_dir_all(&katalog).unwrap();
        let czesc = t.p().join(".film.part.mp4");
        fs::write(&czesc, "x").unwrap();
        zapisz_eksport(&katalog, &czesc, Some(999999)).unwrap();
        let usuniete = sprzataj_porzucone_eksporty(&baza, Some(1));
        assert!(usuniete.contains(&czesc));
        assert!(!katalog.exists());
    }

    #[test]
    fn test_dzwieki_katalog() {
        let t = Temp::nowa("dzwieki");
        fs::write(
            t.p().join("katalog.json"),
            r#"{"kategorie":[{"id":"k"}],"role":{"k":"efekt"},"dzwieki":[{"id":"x","plik":"a.mp3"}]}"#,
        )
        .unwrap();
        fs::write(t.p().join("a.mp3"), "x").unwrap();
        let kat = dzwieki_katalog(Some(t.p()));
        assert_eq!(kat.get("dzwieki").and_then(Dane::as_lista).unwrap().len(), 1);
    }

    #[test]
    fn test_dzwiek_plik() {
        let t = Temp::nowa("dzwiekplik");
        fs::write(t.p().join("katalog.json"), r#"{"dzwieki":[{"id":"x","plik":"a.mp3"}]}"#).unwrap();
        fs::write(t.p().join("a.mp3"), "x").unwrap();
        assert!(dzwiek_plik(Some(t.p()), "x").is_some());
        assert!(dzwiek_plik(Some(t.p()), "nie-ma").is_none());
        assert!(dzwiek_plik(None, "x").is_none());
    }

    #[test]
    fn test_dzwiek_do_filmu() {
        let t = Temp::nowa("dzwiekfilm");
        fs::write(t.p().join("katalog.json"), r#"{"dzwieki":[{"id":"x","plik":"a.mp3"}]}"#).unwrap();
        fs::write(t.p().join("a.mp3"), "abc").unwrap();
        let film = t.p().join("film.mp4");
        let out = dzwiek_do_filmu(Some(t.p()), "x", &film).unwrap();
        assert_eq!(out, t.p().join("dzwieki").join("a.mp3"));
        assert_eq!(fs::read_to_string(&out).unwrap(), "abc");
        assert!(dzwiek_do_filmu(Some(t.p()), "nie-ma", &film).is_err());
    }

    #[test]
    fn test_nazwa_pliku() {
        assert_eq!(_nazwa_pliku("Ala ma kota!", 10), "Ala-ma-kot");
        assert_eq!(_nazwa_pliku("!!!", 10), "plik");
    }

    #[test]
    fn test_wyodrebnij_cel() {
        assert_eq!(
            wyodrebnij_cel(Path::new("/a/film.mp4"), Path::new("/b/src.mov")),
            PathBuf::from("/a/dzwieki/src-dzwiek.m4a")
        );
    }

    #[test]
    fn test_wyodrebnij_cmd() {
        let c = wyodrebnij_cmd(Path::new("/a.mp4"), Path::new("/b.m4a"), Some("aac"), "ffmpeg");
        assert!(c.contains(&"copy".to_owned()));
        let c = wyodrebnij_cmd(Path::new("/a.mp4"), Path::new("/b.m4a"), None, "ffmpeg");
        assert!(c.contains(&"aac".to_owned()));
    }

    #[test]
    fn test_lektor_cel() {
        let p = lektor_cel(Path::new("/a/film.mp4"), "Ala ma kota", "glos", "+5%");
        assert!(p.starts_with("/a/lektor"));
        assert!(p.to_string_lossy().ends_with(".mp3"));
    }

    #[test]
    fn test_tempo_tts() {
        assert_eq!(tempo_tts(&Dane::Str("+10%".to_owned())).unwrap(), "+10%");
        assert_eq!(tempo_tts(&Dane::Str("70".to_owned())).unwrap(), "+50%");
        assert_eq!(tempo_tts(&Dane::Str("x".to_owned())).unwrap(), "+0%");
        assert_eq!(tempo_tts(&Dane::Str("inf".to_owned())), None);
    }

    #[test]
    fn test_nagranie_cel() {
        let p = nagranie_cel(Path::new("/a/film.mp4"), 1_700_000_000.0);
        assert!(p.to_string_lossy().contains("nagranie-"));
    }

    #[test]
    fn test_nagranie_cmd() {
        let c = nagranie_cmd(Path::new("/a.wav"), Path::new("/b.m4a"), "ffmpeg");
        assert_eq!(c[0], "ffmpeg");
        assert!(c.contains(&"aac".to_owned()));
    }

    #[test]
    fn test_is_filler() {
        assert!(is_filler("yyy"));
        assert!(!is_filler("kot"));
    }

    #[test]
    fn test_parse_silences() {
        let log = "silence_start: 1.0\nsilence_end: 2.5 | silence_duration: 1.5\n";
        assert_eq!(parse_silences(log, Some(3.0)), vec![vec![1.0, 2.5]]);
        assert_eq!(parse_silences("silence_start: 1.0\n", Some(3.0)), vec![vec![1.0, 3.0]]);
    }

    #[test]
    fn test_slowo_norm() {
        assert_eq!(_slowo_norm("Kot,"), "kot");
    }

    #[test]
    fn test_znak_nazwy() {
        assert!(znak_nazwy("E"));
        assert!(znak_nazwy("10"));
        assert!(!znak_nazwy("Ala"));
    }

    #[test]
    fn test_wtracenie_w_nazwie() {
        let w = d(r#"[[0,0.2,"A"],[0.2,0.4,"B"],[0.4,0.6,"x"],[0.6,0.8,"C"],[0.8,1.0,"D"]]"#)
            .as_lista()
            .unwrap()
            .clone();
        assert!(wtracenie_w_nazwie(&w, 2, 2).is_some());
        let w2 = d(r#"[[0,0.2,"Ala"],[0.2,0.4,"B"],[0.4,0.6,"x"],[0.6,0.8,"C"]]"#)
            .as_lista()
            .unwrap()
            .clone();
        assert!(wtracenie_w_nazwie(&w2, 2, 2).is_some());
    }

    #[test]
    fn test_dociagnij() {
        let words = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        let cisze = d(r#"[[0.85,1.05],[1.9,2.1]]"#).as_lista().unwrap().clone();
        let out = dociagnij(&words, &cisze);
        assert_eq!(out[0].as_lista().unwrap()[1].tekst(), "0.85");
        assert_eq!(out[1].as_lista().unwrap()[0].tekst(), "2.1");
    }

    #[test]
    fn test_przerwa() {
        let w = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(przerwa(&w, 0, 4.0), 1.0);
        assert_eq!(przerwa(&w, -1, 4.0), 0.0);
    }

    #[test]
    fn test_krawedz_po() {
        let w = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(krawedz_po(&w, 0, 4.0), (1.2, false));
        let w2 = d(r#"[[0,1,"a"],[1.04,2,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(krawedz_po(&w2, 0, 4.0), (1.02, true));
    }

    #[test]
    fn test_krawedz_przed() {
        let w = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(krawedz_przed(&w, 1, 4.0), (1.8, false));
    }

    #[test]
    fn test_zakres_slow() {
        let w = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(zakres_slow(&w, 0, 0, 4.0), (0.0, 1.8, false));
    }

    #[test]
    fn test_zakres_ciszy() {
        let w = d(r#"[[0,1,"a"],[2,3,"b"]]"#).as_lista().unwrap().clone();
        assert_eq!(zakres_ciszy(&w, 0, 4.0), (1.2, 1.8));
    }

    #[test]
    fn test_frazy() {
        let w = d(r#"[[0,1,"Ala"],[1.1,2,"ma"],[3,4,"kota"]]"#)
            .as_lista()
            .unwrap()
            .clone();
        let f = frazy(&w);
        assert_eq!(f.len(), 2);
    }

    #[test]
    fn test_zgodny_poczatek() {
        assert_eq!(
            zgodny_poczatek(
                &["a".to_owned(), "b".to_owned()],
                &["a".to_owned(), "b".to_owned(), "c".to_owned()]
            ),
            2
        );
        assert_eq!(zgodny_poczatek(&["a".to_owned()], &["b".to_owned()]), 0);
    }

    #[test]
    fn test_duble() {
        let w = d(r#"[[0,0.2,"Ala"],[0.25,0.4,"ma"],[0.45,0.6,"Ala"],[0.65,0.8,"ma"]]"#)
            .as_lista()
            .unwrap()
            .clone();
        let out = duble(&w);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, 0);
        assert_eq!(out[0].1, 1);
        assert_eq!(out[0].2, 2);
    }

    #[test]
    fn test_audyt_zlaczy() {
        let w = d(r#"[[0,0.5,"a"],[2.6,2.8,"b"]]"#).as_lista().unwrap().clone();
        let out = audyt_zlaczy(&w, &[(0.0, 3.0)], 3.0);
        assert!(out.iter().any(|x| x.get("rodzaj").map(Dane::tekst).unwrap() == "cisza"));
    }

    #[test]
    fn test_decyzja() {
        let w = d(r#"[[0,1,"Ala"],[2,3,"ma"]]"#).as_lista().unwrap().clone();
        let out = decyzja(&w, 4.0, "dubel", 0, 1, "powod");
        assert_eq!(out.get("rodzaj").map(Dane::tekst).unwrap(), "dubel");
        assert_eq!(out.get("tekst").map(Dane::tekst).unwrap(), "Ala ma");
    }

    #[test]
    fn test_plan_decyzji() {
        let w = d(r#"[[0,1,"Ala"],[2,3,"ma"]]"#).as_lista().unwrap().clone();
        let out = plan_decyzji(&w, 4.0, 0.5, true, false);
        assert!(out.iter().any(|x| x.get("rodzaj").map(Dane::tekst).unwrap() == "cisza"));
        assert!(out.iter().all(|x| x.get("id").is_some()));
    }

    #[test]
    fn test_segmenty_ciec() {
        let w = d(r#"[[0,1,"Ala"],[2,3,"ma"]]"#).as_lista().unwrap().clone();
        let decyzje = vec![decyzja(&w, 4.0, "wypelniacz", 1, 1, "x")];
        let out = segmenty_ciec(4.0, &w, &decyzje);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_w_slowie() {
        let w = d(r#"[[0,1,"Ala"]]"#).as_lista().unwrap().clone();
        let out = w_slowie(&w, &[vec![0.5, 1.5]], 2.0);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].get("strona").map(Dane::tekst).unwrap(), "początek kawałka");
    }

    #[test]
    fn test_speech_data() {
        let words = d(r#"[[0,1,"Ala"],[1.5,2,"ma"]]"#).as_lista().unwrap().clone();
        let out = speech_data(&words, &[], Some(2.0), None, 24.0, &[]);
        assert_eq!(out.get("v").map(Dane::tekst).unwrap(), "1");
        assert!(out.get("lines").and_then(Dane::as_lista).is_some());
    }

    #[test]
    fn test_mowa_v2() {
        let data = d(r#"{"words":[[0,1,"Ala"],[1.5,2,"ma"]],"silences":[],"duration":2.0}"#);
        let out = mowa_v2(&data, &[]);
        assert_eq!(out.get("v").map(Dane::tekst).unwrap(), "2");
    }

    #[test]
    fn test_lines_from_words() {
        let words = d(r#"[[0,1,"Ala"],[1.05,2,"ma"]]"#).as_lista().unwrap().clone();
        let out = lines_from_words(&words, &ZasadyNapisy::default());
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].get("text").map(Dane::tekst).unwrap(), "Ala ma");
    }

    #[test]
    fn test_sprawdz_napisy() {
        let napisy = d(r#"[{"start":0,"end":1,"text":"Ala ma"}]"#)
            .as_lista()
            .unwrap()
            .clone();
        let out = sprawdz_napisy(&napisy, 24.0, &[], None, 42, 2, 17.0, 0.83, 7.0);
        assert_eq!(out.get("napisy").map(Dane::tekst).unwrap(), "1");
    }

    #[test]
    fn test_napisy_przelozone() {
        let napisy = d(r#"[{"start":0,"end":1,"text":"Ala"}]"#).as_lista().unwrap().clone();
        let out = napisy_przelozone(&napisy, &["Kot".to_owned()], &ZasadyNapisy::default()).unwrap();
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_bledy_glosariusza() {
        let out = bledy_glosariusza(&["Ala".to_owned()], &["Ala".to_owned()], &d(r#"{"Ala":"Kot"}"#));
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn test_speech_path() {
        assert_eq!(
            speech_path(Path::new("/a/film.mp4")),
            PathBuf::from("/a/film.mowa.json")
        );
    }

    #[test]
    fn test_cisze_cmd() {
        let c = cisze_cmd(Path::new("/a.mp4"), "ffmpeg");
        assert!(c.iter().any(|x| x.contains("silencedetect")));
    }

    #[test]
    fn test_proxy_key() {
        let t = Temp::nowa("proxy");
        let src = t.p().join("a.mp4");
        fs::write(&src, "abc").unwrap();
        let k = proxy_key(&src, "").unwrap();
        assert_eq!(k.len(), 20);
        assert_ne!(k, proxy_key(&src, "sdr").unwrap());
    }

    #[test]
    fn test_proxy_command() {
        let c = proxy_command(Path::new("/a.mp4"), Path::new("/o.webm"), "ffmpeg", "");
        assert!(c.contains(&"libvpx-vp9".to_owned()));
        let c = proxy_command(Path::new("/a.mp4"), Path::new("/o.webm"), "ffmpeg", "zscale");
        assert!(c.iter().any(|x| x.contains("zscale")));
    }

    #[test]
    fn test_nazywo_etap() {
        assert_eq!(nazywo_etap("edl.json"), Some("ciecie"));
        assert_eq!(nazywo_etap("x.auto.srt"), Some("ciecie"));
        assert_eq!(nazywo_etap("pion-dzwiek.mp4"), Some("glosnosc"));
        assert_eq!(nazywo_etap("x.mp4"), None);
    }

    #[test]
    fn test_nazywo_katalog() {
        let t = Temp::nowa("nazywokat");
        let root = t.p().join("root");
        let ws = root.join("t_abc");
        fs::create_dir_all(&ws).unwrap();
        let root = resolve_sciezki(&root);
        assert_eq!(
            nazywo_katalog(&ws, std::slice::from_ref(&root)),
            Some(resolve_sciezki(&ws))
        );
        let obcy = t.p().join("obcy");
        fs::create_dir_all(&obcy).unwrap();
        assert_eq!(nazywo_katalog(&obcy, std::slice::from_ref(&root)), None);
        assert_eq!(nazywo_katalog(&root.join("brak"), &[root]), None);
    }

    #[test]
    fn test_nazywo_wpisy() {
        let t = Temp::nowa("wpisy");
        fs::write(t.p().join("a.mp4"), "x").unwrap();
        fs::write(t.p().join(".ukryty"), "x").unwrap();
        let w = _nazywo_wpisy(t.p());
        assert_eq!(w.len(), 1);
        assert_eq!(w[0].nazwa, "a.mp4");
    }

    #[test]
    fn test_nazywo_film() {
        let t = Temp::nowa("filmn");
        let out = t.p().join("out");
        let film = out.join("wideo").join("rolka");
        fs::create_dir_all(&film).unwrap();
        fs::write(film.join("a.mp4"), "x").unwrap();
        let (kat, wpisy) = _nazywo_film(&out);
        assert_eq!(kat, Some(film));
        assert!(wpisy.iter().any(|w| w.nazwa == "a.mp4"));
    }

    #[test]
    fn test_nazywo_plan() {
        let edl = d(r#"{"wynik":{"ciec":6,"wyciete_s":1.5,"przed_s":10.0,"po_s":8.5}}"#);
        let plan = _nazywo_plan(&edl);
        assert_eq!(plan.get("ciec").map(Dane::tekst).unwrap(), "6");
        assert_eq!(plan.get("wyciete_s").map(Dane::tekst).unwrap(), "1.5");
    }

    #[test]
    fn test_nazywo_pusty() {
        let p = nazywo_pusty();
        assert!(p.get("katalog").is_some());
        assert_eq!(p.get("wideo").and_then(Dane::as_lista).unwrap().len(), 0);
    }

    #[test]
    fn test_nazywo_podpis() {
        let w = vec![
            WpisNazywo {
                nazwa: "b".to_owned(),
                sciezka: PathBuf::new(),
                katalog: false,
                mtime_ns: 2,
                rozmiar: 1,
            },
            WpisNazywo {
                nazwa: "a".to_owned(),
                sciezka: PathBuf::new(),
                katalog: false,
                mtime_ns: 1,
                rozmiar: 1,
            },
        ];
        let p = nazywo_podpis(&w);
        assert_eq!(p[0].0, "a");
    }

    #[test]
    fn test_nazywo_na_zywo() {
        let baza = d(r#"{"wideo":[{"nazwa":"a.mp4","mtime":100.0},{"nazwa":"b.mp4","mtime":90.0}]}"#);
        let out = nazywo_na_zywo(&baza, 105.0);
        let w = out.get("wideo").and_then(Dane::as_lista).unwrap();
        assert_eq!(w[0].get("gotowy").map(Dane::tekst).unwrap(), "True");
        assert_eq!(out.get("film").unwrap().get("nazwa").map(Dane::tekst).unwrap(), "b.mp4");
    }

    #[test]
    fn test_koszt_podzialu() {
        assert_eq!(koszt_podzialu("Ala.", None), 0.0);
        assert!(koszt_podzialu("Ala", None) > 0.0);
    }

    #[test]
    fn test_podzial_linii() {
        let p = vec![0, 2, 4];
        let kp = vec![0.0, 1.0, 0.0];
        assert_eq!(podzial_linii(&p, &kp, 0, 2, 3, 2), Some((1, 1.0)));
        assert_eq!(podzial_linii(&p, &kp, 0, 2, 3, 1), None);
    }

    #[test]
    fn test_nazywo_rdzen_zbuduj_i_stan() {
        let t = Temp::nowa("rdzen");
        let ws = t.p().join("t_abc");
        let film = ws.join("out").join("wideo").join("rolka");
        fs::create_dir_all(&film).unwrap();
        let edl = d(r#"{"wynik":{"ciec":6,"wyciete_s":1.0,"przed_s":2.0,"po_s":1.0}}"#);
        fs::write(film.join("edl.json"), json_dumps(&edl, None, false)).unwrap();
        fs::write(film.join("a.mp4"), "x").unwrap();
        let mut r = NaZywoRdzen::nowy();
        let katalog = resolve_sciezki(&film);
        let wpisy = _nazywo_wpisy(&katalog);
        let baza = r.zbuduj(&katalog, &wpisy);
        assert!(baza.get("plan").is_some());
        let stan = r.stan(&ws, czas_teraz(), |k, w| NaZywoRdzen::nowy().zbuduj(k, w));
        assert!(stan.get("katalog").is_some());
        assert!(stan.get("etapy").and_then(Dane::as_lista).is_some());
        assert!(r.wczytaj_edl(&film.join("edl.json"), (1, 1)).is_some());
    }
}
