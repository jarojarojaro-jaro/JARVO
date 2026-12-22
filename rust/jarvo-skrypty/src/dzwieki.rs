//! Natywne wejście skryptu `dzwieki.py`: biblioteka dźwięków CC0 edytora HQ i Wideografa.
//!
//! Wyrocznia: `scripts/dzwieki.py` z commita `0a30e08f` (ten sam plik co w `c69cbc2b`). Pobieranie,
//! przygotowanie przez ffmpeg/ffprobe, pomiar szczytów i sprawdzenie zgodności są tutaj; bez PyO3
//! i bez wywoływania Pythona. Argumenty parsuje `jarvo_argumenty::parsuj_skrypt`, teksty i JSON
//! `jarvo_rdzen::fundament`, pliki i procesy `jarvo_rdzen`.

use std::collections::{BTreeSet, HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::LazyLock;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json::{
    dumps, float_json, prawdziwa, repr_float, repr_wartosci, tekst_pythona, typ_pythona, zaokraglij,
};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::siec::Klient;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use jarvo_rdzen::{Blad, Rodzaj};

const OPIS_CLI: &str = r##"Biblioteka dźwięków edytora HQ i Wideografa (CC0, lokalnie): pobranie, przygotowanie i sprawdzenie zgodności.

Efekty i podkłady muzyczne na licencji CC0 (Kenney.nl i Freesound z licencją CC0, bez popularnych piosenek)
leżą w hq/web/dzwieki/<kategoria>/<id>.mp3 razem z katalog.json (generowany). Edytor HQ pokazuje je w menu Audio
(Efekty, Muzyka) z odsłuchem, a Wideograf ma je w `projekt.py dzwieki` i `dodaj-dzwiek`. Dodanie kopiuje plik
obok filmu (<katalog filmu>/dzwieki/), więc projekt działa bez biblioteki i po jej zmianie.

    python3 scripts/dzwieki.py pobierz [--cache KAT]   # surowe pliki do pamięci podręcznej (sieć: kenney.nl, freesound.org)
    python3 scripts/dzwieki.py zbuduj [--cache KAT]    # ffmpeg: przycięcie ciszy, głośność, mp3, katalog.json
    python3 scripts/dzwieki.py zmierz                  # ffmpeg: tylko szczyty, role i flagi w katalog.json (pliki bez zmian)
    python3 scripts/dzwieki.py sprawdz                 # pliki, sumy SHA-256 i katalog zgodne z DZWIEKI (test i CI)

Każdy efekt ma w katalogu `szczyt` (s od początku pliku do najgłośniejszych 10 ms: narastanie ma go na końcu, więc
start = chwila zdarzenia − szczyt), `rola` (do czego służy w zdaniu dźwiękowym i serii, ROLE niżej) i `gra`
(syntetyczny dźwięk interfejsu albo gry: nie do filmu produktowego). Role i flaga za video-shotcraft (Apache-2.0):
słownik efektów dobiera się do rodzaju filmu, a w reklamie zakazana jest barwa „jak z gry”, nie sama czynność.

`pobierz` przy każdym dźwięku z Freesound czyta jego stronę i odmawia, gdy licencja nie jest CC0. Bez klucza API:
Freesound daje bez logowania podgląd HQ (mp3 128 kb/s), a to wystarcza do krótkich efektów i podkładów.
"##;

const CC0: &str = "creativecommons.org/publicdomain/zero/1.0";
const MUZYKA_MAX: f64 = 60.0;
const EFEKT_MAX: f64 = 10.0;
const CISZA: &str = "silenceremove=start_periods=1:start_threshold=-50dB:start_silence=0.01";
const UA_DZWIEKI: &str = "Jarvo/1.0 (+https://github.com/jarojarojaro-jaro/JARVO)";

const KENNEY: &[(&str, &str)] = &[
    ("casino-audio", "https://kenney.nl/media/pages/assets/casino-audio/2472606a04-1721639069/kenney_casino-audio.zip"),
    ("digital-audio", "https://kenney.nl/media/pages/assets/digital-audio/216eac4753-1677590265/kenney_digital-audio.zip"),
    ("impact-sounds", "https://kenney.nl/media/pages/assets/impact-sounds/87b4ddecda-1677589768/kenney_impact-sounds.zip"),
    ("interface-sounds", "https://kenney.nl/media/pages/assets/interface-sounds/fa43c1dd4d-1677589452/kenney_interface-sounds.zip"),
    ("music-jingles", "https://kenney.nl/media/pages/assets/music-jingles/f37e530b9e-1677590399/kenney_music-jingles.zip"),
    ("rpg-audio", "https://kenney.nl/media/pages/assets/rpg-audio/8e99002d76-1677590336/kenney_rpg-audio.zip"),
    ("sci-fi-sounds", "https://kenney.nl/media/pages/assets/sci-fi-sounds/6b296f9ecf-1677589334/kenney_sci-fi-sounds.zip"),
    ("ui-audio", "https://kenney.nl/media/pages/assets/ui-audio/490d233f68-1677590494/kenney_ui-audio.zip"),
];

const KATEGORIE: &[(&str, &str, &str)] = &[
    ("przejscia", "Przejścia", "Transitions"),
    ("reakcje", "Reakcje", "Reactions"),
    ("pieniadze", "Pieniądze", "Money"),
    ("uderzenia", "Uderzenia", "Impacts"),
    ("akcja", "Akcja", "Action"),
    ("interfejs", "Interfejs", "Interface"),
    ("technika", "Technika", "Tech"),
    ("natura", "Natura", "Nature"),
    ("zwierzeta", "Zwierzęta", "Animals"),
    ("codzienne", "Codzienne", "Everyday"),
    ("zabawne", "Zabawne", "Cartoon"),
    ("gry", "Gry i retro", "Games & retro"),
    ("dzingle", "Dżingle", "Jingles"),
    ("muzyka", "Muzyka", "Music"),
];

const ROLE: &[(&str, &[&str])] = &[
    ("narastanie", &["narastanie", "narastanie-krotkie"]),
    ("uderzenie", &["boom-kinowy", "uderzenie-duze", "uderzenie-niskie", "uderzenie-przejscia"]),
    ("blysk", &["magia", "dzwonek"]),
    ("ruch", &["whoosh", "whoosh-szybki", "whoosh-sredni", "swoosh", "swoosh-przejscie", "swoosh-dlugi", "bicz"]),
    ("przejscie", &["swoosh-przejscie", "uderzenie-przejscia", "swoosh-wybuch", "przewijanie", "glitch", "glitch-vhs"]),
    ("pojawienie", &["pop", "plop", "pyk", "kropla"]),
    ("klik", &["klik", "klik-2", "klik-myszy", "przelacznik", "tik", "migawka"]),
    ("pisanie", &["klawiatura-mechaniczna", "klawiatura", "pisanie-cyfrowe"]),
];

const OPIS_ROL: &[(&str, &str)] = &[
    ("narastanie", "napięcie przed dużą chwilą"),
    ("uderzenie", "lądowanie, stempel, najgłośniejsza chwila"),
    ("blysk", "błysk po uderzeniu, światło"),
    ("ruch", "whoosh pod ruch kamery i elementu"),
    ("przejscie", "zmiana sceny"),
    ("pojawienie", "element wskakuje (seria: na zmianę)"),
    ("klik", "kliknięcie, przełącznik, migawka"),
    ("pisanie", "pisanie tekstu na ekranie"),
];

const GRA: &[&str] = &[
    "blad", "bong", "ding-szklany", "dzingiel-8bit", "dzingiel-8bit-2", "laser-duzy", "laser-maly", "laser-retro",
    "moneta-gra", "osiagniecie", "otworz", "pole-silowe", "potwierdzenie", "pytanie", "szarpniecie", "upuszczenie",
    "wybor", "zamknij",
];

#[derive(Debug, Clone, Copy)]
enum Zrodlo {
    Fs { num: i64, autor: &'static str },
    Kenney { paczka: &'static str, plik: &'static str, autor: &'static str },
}

#[derive(Debug, Clone, Copy)]
struct Dzwiek {
    id: &'static str,
    kat: &'static str,
    nazwa: &'static str,
    en: &'static str,
    zrodlo: Zrodlo,
}

impl Dzwiek {
    fn autor(&self) -> &'static str {
        match self.zrodlo {
            Zrodlo::Fs { autor, .. } | Zrodlo::Kenney { autor, .. } => autor,
        }
    }

    fn zrodlo_url(&self) -> String {
        match self.zrodlo {
            Zrodlo::Fs { num, autor } => format!("https://freesound.org/people/{autor}/sounds/{num}/"),
            Zrodlo::Kenney { paczka, .. } => format!("https://kenney.nl/assets/{paczka}"),
        }
    }
}

const DZWIEKI: &[(&str, &str, &str, &str, Zrodlo)] = &[
    ("whoosh", "przejscia", "Whoosh", "Whoosh", Zrodlo::Fs { num: 60013, autor: "qubodup" }),
    ("whoosh-szybki", "przejscia", "Whoosh szybki", "Quick whoosh", Zrodlo::Fs { num: 683101, autor: "florianreichelt" }),
    ("swoosh", "przejscia", "Swoosh", "Swoosh", Zrodlo::Fs { num: 169867, autor: "Halgrimm" }),
    ("swoosh-przejscie", "przejscia", "Swoosh przejścia", "Transition swoosh", Zrodlo::Fs { num: 632763, autor: "adh.dreaming" }),
    ("whoosh-sredni", "przejscia", "Whoosh średni", "Medium whoosh", Zrodlo::Fs { num: 425706, autor: "moogy73" }),
    ("swoosh-dlugi", "przejscia", "Swoosh długi", "Long swoosh", Zrodlo::Fs { num: 264777, autor: "Shinplaster" }),
    ("swoosh-wybuch", "przejscia", "Swoosh z wybuchem", "Swoosh explosion", Zrodlo::Fs { num: 234555, autor: "Electroviolence" }),
    ("bicz", "przejscia", "Smagnięcie", "Whip", Zrodlo::Fs { num: 346373, autor: "denao270" }),
    ("narastanie", "przejscia", "Narastanie", "Riser", Zrodlo::Fs { num: 685256, autor: "syntheffects" }),
    ("narastanie-krotkie", "przejscia", "Narastanie krótkie", "Short riser", Zrodlo::Fs { num: 561207, autor: "Rizzard" }),
    ("uderzenie-przejscia", "przejscia", "Uderzenie przejścia", "Transition hit", Zrodlo::Fs { num: 648534, autor: "AudioPapkin" }),
    ("przewijanie", "przejscia", "Przewijanie taśmy", "Rewind", Zrodlo::Fs { num: 178555, autor: "richienoodles" }),
    ("oklaski", "reakcje", "Oklaski", "Applause", Zrodlo::Fs { num: 277022, autor: "Sandermotions" }),
    ("wiwaty", "reakcje", "Wiwaty", "Cheer", Zrodlo::Fs { num: 333404, autor: "jayfrosting" }),
    ("tlum-hura", "reakcje", "Tłum: hura", "Crowd cheer", Zrodlo::Fs { num: 182571, autor: "qubodup" }),
    ("smiech", "reakcje", "Śmiech", "Laughing", Zrodlo::Fs { num: 138112, autor: "snakebarney" }),
    ("smiech-oklaski", "reakcje", "Śmiech i oklaski", "Sitcom laugh", Zrodlo::Fs { num: 371562, autor: "Kinoton" }),
    ("werble", "reakcje", "Werble", "Drum roll", Zrodlo::Fs { num: 191718, autor: "adriann" }),
    ("werble-talerz", "reakcje", "Werble z puentą", "Rimshot", Zrodlo::Fs { num: 440829, autor: "tlwmdbt" }),
    ("porazka", "reakcje", "Porażka (trąbka)", "Fail horn", Zrodlo::Fs { num: 362206, autor: "TaranP" }),
    ("tadam", "reakcje", "Ta-dam", "Ta-da", Zrodlo::Fs { num: 397355, autor: "plasterbrain" }),
    ("dobrze", "reakcje", "Dobrze", "Correct", Zrodlo::Fs { num: 243701, autor: "ertfelda" }),
    ("sukces", "reakcje", "Sukces", "Success", Zrodlo::Fs { num: 456965, autor: "FunWithSound" }),
    ("zle", "reakcje", "Źle (brzęczyk)", "Wrong buzzer", Zrodlo::Fs { num: 700641, autor: "Producing_RayLite" }),
    ("zgrzyt-plyty", "reakcje", "Zgrzyt płyty", "Record scratch", Zrodlo::Fs { num: 43404, autor: "simkiott" }),
    ("magia", "reakcje", "Magia", "Magic sparkle", Zrodlo::Fs { num: 511485, autor: "MLaudio" }),
    ("osiagniecie", "reakcje", "Osiągnięcie", "Achievement", Zrodlo::Fs { num: 715067, autor: "SkySpeira" }),
    ("kasa", "pieniadze", "Kasa fiskalna", "Cash register", Zrodlo::Fs { num: 209578, autor: "Zott820" }),
    ("kasa-2", "pieniadze", "Kasa: cha-ching", "Cha-ching", Zrodlo::Fs { num: 184438, autor: "CapsLok" }),
    ("liczenie-banknotow", "pieniadze", "Liczenie banknotów", "Banknote counter", Zrodlo::Fs { num: 178097, autor: "madvedj" }),
    ("spadajace-monety", "pieniadze", "Spadające monety", "Coins dropping", Zrodlo::Fs { num: 17502, autor: "Jace" }),
    ("moneta", "pieniadze", "Moneta", "Coin drop", Zrodlo::Fs { num: 343462, autor: "Rocotilos" }),
    ("moneta-gra", "pieniadze", "Moneta z gry", "Money pickup", Zrodlo::Fs { num: 163451, autor: "LeMudCrab" }),
    ("wygrana-automat", "pieniadze", "Wygrana w automacie", "Slot payout", Zrodlo::Fs { num: 361346, autor: "jack126guy" }),
    ("monety-w-dloni", "pieniadze", "Monety w dłoni", "Coins in hand", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/handleCoins.ogg", autor: "Kenney" }),
    ("monety-w-dloni-2", "pieniadze", "Monety w dłoni 2", "Coins in hand 2", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/handleCoins2.ogg", autor: "Kenney" }),
    ("zetony", "pieniadze", "Żetony", "Chips stack", Zrodlo::Kenney { paczka: "casino-audio", plik: "Audio/chips-stack-1.ogg", autor: "Kenney" }),
    ("zetony-2", "pieniadze", "Żetony 2", "Chips collide", Zrodlo::Kenney { paczka: "casino-audio", plik: "Audio/chips-collide-1.ogg", autor: "Kenney" }),
    ("skaner", "pieniadze", "Skaner w sklepie", "Store scanner", Zrodlo::Fs { num: 144418, autor: "zerolagtime" }),
    ("boom-kinowy", "uderzenia", "Boom kinowy", "Cinematic boom", Zrodlo::Fs { num: 201571, autor: "Julien_Matthey" }),
    ("uderzenie-duze", "uderzenia", "Duże uderzenie", "Big impact", Zrodlo::Fs { num: 430977, autor: "AudioPapkin" }),
    ("uderzenie-niskie", "uderzenia", "Niskie uderzenie", "Low impact", Zrodlo::Fs { num: 430978, autor: "AudioPapkin" }),
    ("bas", "uderzenia", "Zejście basu", "Sub drop", Zrodlo::Fs { num: 59540, autor: "uzerx" }),
    ("cios-boks", "uderzenia", "Cios bokserski", "Boxing punch", Zrodlo::Fs { num: 348244, autor: "newagesoup" }),
    ("cios", "uderzenia", "Cios", "Punch", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactPunch_heavy_000.ogg", autor: "Kenney" }),
    ("cios-lekki", "uderzenia", "Cios lekki", "Light punch", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactPunch_medium_000.ogg", autor: "Kenney" }),
    ("metal", "uderzenia", "Metal", "Metal hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactMetal_heavy_000.ogg", autor: "Kenney" }),
    ("drewno", "uderzenia", "Drewno", "Wood hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactWood_heavy_000.ogg", autor: "Kenney" }),
    ("szklo", "uderzenia", "Szkło", "Glass hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactGlass_heavy_000.ogg", autor: "Kenney" }),
    ("dzwon", "uderzenia", "Dzwon", "Bell hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactBell_heavy_000.ogg", autor: "Kenney" }),
    ("miekkie", "uderzenia", "Miękkie uderzenie", "Soft hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactSoft_heavy_000.ogg", autor: "Kenney" }),
    ("talerz", "uderzenia", "Talerz", "Plate hit", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/impactPlate_heavy_000.ogg", autor: "Kenney" }),
    ("tluczone-szklo", "uderzenia", "Tłuczone szkło", "Glass break", Zrodlo::Fs { num: 141563, autor: "avrahamy" }),
    ("strzal-pistolet", "akcja", "Strzał z pistoletu", "Pistol shot", Zrodlo::Fs { num: 427592, autor: "michorvath" }),
    ("strzal-strzelba", "akcja", "Strzał ze strzelby", "Shotgun", Zrodlo::Fs { num: 427595, autor: "michorvath" }),
    ("strzal", "akcja", "Strzał", "Gunshot", Zrodlo::Fs { num: 166191, autor: "ShawnyBoy" }),
    ("seria", "akcja", "Seria z karabinu", "Machine gun", Zrodlo::Fs { num: 165394, autor: "ShawnyBoy" }),
    ("wybuch", "akcja", "Wybuch", "Explosion", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/explosionCrunch_000.ogg", autor: "Kenney" }),
    ("wybuch-2", "akcja", "Wybuch 2", "Explosion 2", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/explosionCrunch_002.ogg", autor: "Kenney" }),
    ("wybuch-gleboki", "akcja", "Wybuch głęboki", "Deep explosion", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/lowFrequency_explosion_000.ogg", autor: "Kenney" }),
    ("rakieta", "akcja", "Rakieta", "Rocket", Zrodlo::Fs { num: 36847, autor: "EcoDTR" }),
    ("laser-duzy", "akcja", "Laser duży", "Large laser", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/laserLarge_000.ogg", autor: "Kenney" }),
    ("laser-maly", "akcja", "Laser mały", "Small laser", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/laserSmall_000.ogg", autor: "Kenney" }),
    ("laser-retro", "akcja", "Laser retro", "Retro laser", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/laserRetro_000.ogg", autor: "Kenney" }),
    ("pole-silowe", "akcja", "Pole siłowe", "Force field", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/forceField_000.ogg", autor: "Kenney" }),
    ("noz", "akcja", "Cięcie nożem", "Knife slice", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/knifeSlice.ogg", autor: "Kenney" }),
    ("klik", "interfejs", "Klik", "Click", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/click_001.ogg", autor: "Kenney" }),
    ("klik-2", "interfejs", "Klik 2", "Click 2", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/click_003.ogg", autor: "Kenney" }),
    ("klik-myszy", "interfejs", "Klik myszy", "Mouse click", Zrodlo::Kenney { paczka: "ui-audio", plik: "Audio/mouseclick1.ogg", autor: "Kenney" }),
    ("wybor", "interfejs", "Wybór", "Select", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/select_001.ogg", autor: "Kenney" }),
    ("potwierdzenie", "interfejs", "Potwierdzenie", "Confirmation", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/confirmation_001.ogg", autor: "Kenney" }),
    ("blad", "interfejs", "Błąd", "Error", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/error_001.ogg", autor: "Kenney" }),
    ("pytanie", "interfejs", "Pytanie", "Question", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/question_001.ogg", autor: "Kenney" }),
    ("przelacznik", "interfejs", "Przełącznik", "Switch", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/switch_001.ogg", autor: "Kenney" }),
    ("szarpniecie", "interfejs", "Szarpnięcie struny", "Pluck", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/pluck_001.ogg", autor: "Kenney" }),
    ("upuszczenie", "interfejs", "Upuszczenie", "Drop", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/drop_002.ogg", autor: "Kenney" }),
    ("ding-szklany", "interfejs", "Ding szklany", "Glass ding", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/glass_001.ogg", autor: "Kenney" }),
    ("bong", "interfejs", "Bong", "Bong", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/bong_001.ogg", autor: "Kenney" }),
    ("tik", "interfejs", "Tik", "Tick", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/tick_001.ogg", autor: "Kenney" }),
    ("otworz", "interfejs", "Otwórz", "Open", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/maximize_001.ogg", autor: "Kenney" }),
    ("zamknij", "interfejs", "Zamknij", "Close", Zrodlo::Kenney { paczka: "interface-sounds", plik: "Audio/minimize_001.ogg", autor: "Kenney" }),
    ("powiadomienie", "interfejs", "Powiadomienie", "Notification", Zrodlo::Fs { num: 380482, autor: "Jofae" }),
    ("wiadomosc", "interfejs", "Nowa wiadomość", "Message received", Zrodlo::Fs { num: 760369, autor: "Froey_" }),
    ("pop", "interfejs", "Pop", "Pop", Zrodlo::Fs { num: 401542, autor: "ConarB13" }),
    ("plop", "interfejs", "Plop", "Plop", Zrodlo::Fs { num: 447910, autor: "Breviceps" }),
    ("migawka", "technika", "Migawka aparatu", "Camera shutter", Zrodlo::Fs { num: 170229, autor: "roachpowder" }),
    ("migawka-telefon", "technika", "Zdjęcie telefonem", "Phone camera", Zrodlo::Fs { num: 431588, autor: "pooky1" }),
    ("lustrzanka", "technika", "Lustrzanka", "DSLR shutter", Zrodlo::Fs { num: 61059, autor: "xef6" }),
    ("klawiatura", "technika", "Pisanie na klawiaturze", "Keyboard typing", Zrodlo::Fs { num: 447909, autor: "Breviceps" }),
    ("klawiatura-mechaniczna", "technika", "Klawiatura mechaniczna", "Mechanical keyboard", Zrodlo::Fs { num: 348239, autor: "newagesoup" }),
    ("pisanie-cyfrowe", "technika", "Pisanie cyfrowe", "Digital typing", Zrodlo::Fs { num: 416777, autor: "Sky_Motion" }),
    ("dane", "technika", "Odsłonięcie danych", "Data reveal", Zrodlo::Fs { num: 511418, autor: "Sky_Motion" }),
    ("wibracja", "technika", "Wibracja telefonu", "Phone vibration", Zrodlo::Fs { num: 515295, autor: "Breviceps" }),
    ("bip", "technika", "Bip", "Beep", Zrodlo::Fs { num: 250104, autor: "phatcorns" }),
    ("glitch", "technika", "Glitch", "Glitch", Zrodlo::Fs { num: 332711, autor: "AmicaSys" }),
    ("glitch-vhs", "technika", "Glitch VHS", "VHS glitch", Zrodlo::Fs { num: 264935, autor: "Sassaby" }),
    ("komputer", "technika", "Szum komputera", "Computer noise", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/computerNoise_000.ogg", autor: "Kenney" }),
    ("plusk", "natura", "Plusk", "Splash", Zrodlo::Fs { num: 9508, autor: "petenice" }),
    ("plusk-duzy", "natura", "Duży plusk", "Big splash", Zrodlo::Fs { num: 442773, autor: "qubodup" }),
    ("kropla", "natura", "Kropla", "Water drop", Zrodlo::Fs { num: 371274, autor: "Mafon2" }),
    ("deszcz", "natura", "Deszcz", "Light rain", Zrodlo::Fs { num: 137022, autor: "Jeffreys2" }),
    ("duze-krople", "natura", "Duże krople", "Big raindrops", Zrodlo::Fs { num: 396483, autor: "macdaddyno1" }),
    ("wiatr", "natura", "Wiatr", "Wind gust", Zrodlo::Fs { num: 146932, autor: "crashoverride6" }),
    ("wiatr-krotki", "natura", "Wiatr krótki", "Short wind", Zrodlo::Fs { num: 104078, autor: "RutgerMuller" }),
    ("grzmot", "natura", "Grzmot", "Thunder", Zrodlo::Fs { num: 193170, autor: "netaj" }),
    ("grzmot-krotki", "natura", "Grzmot krótki", "Short thunder", Zrodlo::Fs { num: 475094, autor: "Josh74000MC" }),
    ("ptaki", "natura", "Ptaki", "Birds chirping", Zrodlo::Fs { num: 182502, autor: "swiftoid" }),
    ("ptaszarnia", "natura", "Wiele ptaków", "Birds in aviary", Zrodlo::Fs { num: 204341, autor: "bunting" }),
    ("kot", "zwierzeta", "Kot", "Cat meow", Zrodlo::Fs { num: 110011, autor: "tuberatanka" }),
    ("kot-2", "zwierzeta", "Kot krótko", "Short meow", Zrodlo::Fs { num: 412017, autor: "skymary" }),
    ("pies", "zwierzeta", "Pies", "Dog bark", Zrodlo::Fs { num: 277058, autor: "kwahmah_02" }),
    ("piesek", "zwierzeta", "Mały pies", "Small dog bark", Zrodlo::Fs { num: 163459, autor: "LittleBigSounds" }),
    ("mewy", "zwierzeta", "Mewy", "Seagulls", Zrodlo::Fs { num: 166703, autor: "Snapper4298" }),
    ("pukanie", "codzienne", "Pukanie", "Door knock", Zrodlo::Fs { num: 268500, autor: "wjtaylor" }),
    ("walenie-w-drzwi", "codzienne", "Walenie w drzwi", "Angry knocking", Zrodlo::Fs { num: 194365, autor: "Macif" }),
    ("dzwonek-do-drzwi", "codzienne", "Dzwonek do drzwi", "Doorbell", Zrodlo::Fs { num: 361564, autor: "MatthewWong" }),
    ("drzwi-otwarcie", "codzienne", "Otwarcie drzwi", "Door open", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/doorOpen_1.ogg", autor: "Kenney" }),
    ("drzwi-zamkniecie", "codzienne", "Zamknięcie drzwi", "Door close", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/doorClose_1.ogg", autor: "Kenney" }),
    ("skrzypienie", "codzienne", "Skrzypienie", "Creak", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/creak1.ogg", autor: "Kenney" }),
    ("krok-beton", "codzienne", "Krok na betonie", "Footstep concrete", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/footstep_concrete_000.ogg", autor: "Kenney" }),
    ("krok-drewno", "codzienne", "Krok na drewnie", "Footstep wood", Zrodlo::Kenney { paczka: "impact-sounds", plik: "Audio/footstep_wood_000.ogg", autor: "Kenney" }),
    ("kartka", "codzienne", "Kartka", "Page flip", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/bookFlip1.ogg", autor: "Kenney" }),
    ("ksiazka", "codzienne", "Zamknięcie książki", "Book close", Zrodlo::Kenney { paczka: "rpg-audio", plik: "Audio/bookClose.ogg", autor: "Kenney" }),
    ("zegar", "codzienne", "Zegar", "Clock ticking", Zrodlo::Fs { num: 130388, autor: "olver" }),
    ("stoper", "codzienne", "Stoper", "Stopwatch", Zrodlo::Fs { num: 275802, autor: "DavidJGurney" }),
    ("budzik", "codzienne", "Budzik", "Alarm clock", Zrodlo::Fs { num: 102435, autor: "tuberatanka" }),
    ("dzwonek", "codzienne", "Dzwonek", "Bell ding", Zrodlo::Fs { num: 611113, autor: "5ro4" }),
    ("ding-kuchenka", "codzienne", "Ding kuchenki", "Oven ding", Zrodlo::Fs { num: 265012, autor: "sethlind" }),
    ("klakson", "codzienne", "Klakson", "Car horn", Zrodlo::Fs { num: 434878, autor: "MicktheMicGuy" }),
    ("serce", "codzienne", "Bicie serca", "Heartbeat", Zrodlo::Fs { num: 22416, autor: "Lunardrive" }),
    ("boing", "zabawne", "Boing", "Boing", Zrodlo::Fs { num: 540790, autor: "magnuswaker" }),
    ("odbicie", "zabawne", "Odbicie", "Bounce", Zrodlo::Fs { num: 383240, autor: "Jofae" }),
    ("skok", "zabawne", "Skok", "Cute jump", Zrodlo::Fs { num: 618961, autor: "Hemplock" }),
    ("skoki-anime", "zabawne", "Skoki jak z anime", "Anime jumps", Zrodlo::Fs { num: 396196, autor: "plasterbrain" }),
    ("bum-kreskowka", "zabawne", "Bum z kreskówki", "Cartoon hit", Zrodlo::Fs { num: 209771, autor: "Johnnyfarmer" }),
    ("pyk", "zabawne", "Pyk", "Cartoon pop", Zrodlo::Fs { num: 221091, autor: "AlaskaRobotics" }),
    ("sluz", "zabawne", "Śluz", "Slime", Zrodlo::Kenney { paczka: "sci-fi-sounds", plik: "Audio/slime_000.ogg", autor: "Kenney" }),
    ("power-up", "gry", "Power-up", "Power-up", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/powerUp1.ogg", autor: "Kenney" }),
    ("power-up-2", "gry", "Power-up 2", "Power-up 2", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/powerUp5.ogg", autor: "Kenney" }),
    ("wygrana-gra", "gry", "Wygrana", "Game success", Zrodlo::Fs { num: 242501, autor: "GabrielAraujo" }),
    ("skok-retro", "gry", "Skok retro", "Retro jump", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/phaseJump1.ogg", autor: "Kenney" }),
    ("zap", "gry", "Zap", "Zap", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/zap1.ogg", autor: "Kenney" }),
    ("trzy-tony", "gry", "Trzy tony", "Three tone", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/threeTone1.ogg", autor: "Kenney" }),
    ("w-gore", "gry", "W górę", "High up", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/highUp.ogg", autor: "Kenney" }),
    ("w-dol", "gry", "W dół", "Low down", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/lowDown.ogg", autor: "Kenney" }),
    ("pep", "gry", "Pep", "Pep", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/pepSound1.ogg", autor: "Kenney" }),
    ("laser-gra", "gry", "Laser z gry", "Game laser", Zrodlo::Kenney { paczka: "digital-audio", plik: "Audio/laser1.ogg", autor: "Kenney" }),
    ("dzingiel-hit", "dzingle", "Dżingiel: hit", "Jingle: hit", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Hit jingles/jingles_HIT00.ogg", autor: "Kenney" }),
    ("dzingiel-hit-2", "dzingle", "Dżingiel: hit 2", "Jingle: hit 2", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Hit jingles/jingles_HIT05.ogg", autor: "Kenney" }),
    ("dzingiel-8bit", "dzingle", "Dżingiel: 8-bit", "Jingle: 8-bit", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/8-Bit jingles/jingles_NES00.ogg", autor: "Kenney" }),
    ("dzingiel-8bit-2", "dzingle", "Dżingiel: 8-bit 2", "Jingle: 8-bit 2", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/8-Bit jingles/jingles_NES03.ogg", autor: "Kenney" }),
    ("dzingiel-pizzicato", "dzingle", "Dżingiel: pizzicato", "Jingle: pizzicato", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Pizzicato jingles/jingles_PIZZI00.ogg", autor: "Kenney" }),
    ("dzingiel-pizzicato-2", "dzingle", "Dżingiel: pizzicato 2", "Jingle: pizzicato 2", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Pizzicato jingles/jingles_PIZZI04.ogg", autor: "Kenney" }),
    ("dzingiel-saksofon", "dzingle", "Dżingiel: saksofon", "Jingle: sax", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Sax jingles/jingles_SAX00.ogg", autor: "Kenney" }),
    ("dzingiel-saksofon-2", "dzingle", "Dżingiel: saksofon 2", "Jingle: sax 2", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Sax jingles/jingles_SAX03.ogg", autor: "Kenney" }),
    ("dzingiel-steel", "dzingle", "Dżingiel: steel drum", "Jingle: steel drum", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Steel jingles/jingles_STEEL00.ogg", autor: "Kenney" }),
    ("dzingiel-steel-2", "dzingle", "Dżingiel: steel drum 2", "Jingle: steel drum 2", Zrodlo::Kenney { paczka: "music-jingles", plik: "Audio/Steel jingles/jingles_STEEL02.ogg", autor: "Kenney" }),
    ("muzyka-energia", "muzyka", "Energia", "Upbeat", Zrodlo::Fs { num: 696111, autor: "Seth_Makes_Sounds" }),
    ("muzyka-pozytywna", "muzyka", "Pozytywnie", "Upbeat loop", Zrodlo::Fs { num: 512340, autor: "mistermender" }),
    ("muzyka-hiphop", "muzyka", "Hip-hop na luzie", "Chill hip hop", Zrodlo::Fs { num: 264081, autor: "klaudux" }),
    ("muzyka-spokojna", "muzyka", "Spokojnie", "Calm background", Zrodlo::Fs { num: 671900, autor: "Bertsz" }),
    ("muzyka-gitara", "muzyka", "Gitara folk", "Folk guitar", Zrodlo::Fs { num: 246315, autor: "Dvideoguy" }),
    ("muzyka-lofi", "muzyka", "Lo-fi gitara", "Lo-fi guitar", Zrodlo::Fs { num: 629150, autor: "holizna" }),
    ("muzyka-reklama", "muzyka", "Reklama", "Advertisement", Zrodlo::Fs { num: 561190, autor: "code_box" }),
    ("muzyka-napiecie", "muzyka", "Napięcie", "Suspense", Zrodlo::Fs { num: 387223, autor: "awrmacd" }),
    ("muzyka-8bit", "muzyka", "8-bit przygoda", "8-bit adventure", Zrodlo::Fs { num: 240376, autor: "edtijo" }),
];

static MEAN_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"mean_volume: (-?[\d.]+) dB").unwrap());
static MAX_RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"max_volume: (-?[\d.]+) dB").unwrap());

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Traceback { typ: String, tekst: String },
}

impl From<Blad> for BladSkryptu {
    fn from(blad: Blad) -> Self {
        BladSkryptu::Traceback {
            typ: nazwa_wyjatku(&blad),
            tekst: blad.to_string(),
        }
    }
}

fn nazwa_wyjatku(blad: &Blad) -> String {
    match blad {
        Blad::System { zrodlo, .. } => match zrodlo.kind() {
            io::ErrorKind::NotFound => "FileNotFoundError",
            io::ErrorKind::PermissionDenied => "PermissionError",
            io::ErrorKind::AlreadyExists => "FileExistsError",
            io::ErrorKind::WouldBlock => "BlockingIOError",
            io::ErrorKind::IsADirectory => "IsADirectoryError",
            io::ErrorKind::NotADirectory => "NotADirectoryError",
            _ => "OSError",
        }
        .to_owned(),
        Blad::Komunikat {
            rodzaj: Rodzaj::BadZip,
            ..
        } => "zipfile.BadZipFile".to_owned(),
        _ => nazwa_wyjatku_rdzenia(blad),
    }
}

fn traceback(typ: &str, tekst: impl Into<String>) -> BladSkryptu {
    BladSkryptu::Traceback {
        typ: typ.to_owned(),
        tekst: tekst.into(),
    }
}

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(tekst) => {
            wypisz_stderr(&format!("{tekst}\n"));
            1
        }
        BladSkryptu::Traceback { typ, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
            1
        }
    }
}

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

fn katalog_repo() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return zrealizuj(&PathBuf::from(repo));
    }
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in korzenie {
        if zlacz_wiele(&korzen, &["scripts", "dzwieki.py"]).is_file()
            || zlacz_wiele(&korzen, &["hq", "web", "dzwieki"]).is_dir()
        {
            return zrealizuj(&korzen);
        }
    }
    zrealizuj(Path::new("."))
}

fn katalog_dzwiekow() -> PathBuf {
    zlacz_wiele(&katalog_repo(), &["hq", "web", "dzwieki"])
}

fn domyslny_cache() -> PathBuf {
    zlacz_wiele(&katalog_repo(), &[".cache", "dzwieki"])
}

fn istnieje(p: &Path) -> bool {
    fs::metadata(p).is_ok()
}

fn czytaj_tekst(p: &Path) -> Result<String, BladSkryptu> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10).map_err(BladSkryptu::from)
}

fn zapisz_bajty(cel: &Path, dane: &[u8]) -> Result<(), BladSkryptu> {
    fs::write(cel, dane).map_err(|e| Blad::systemu(e, cel).into())
}

fn zapisz_tekst(cel: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    zapisz_bajty(cel, tekst.as_bytes())
}

fn utworz_katalog(path: &Path, rodzice: bool, exist_ok: bool) -> Result<(), BladSkryptu> {
    match fs::create_dir(path) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound && rodzice => {
            let rodzic = rodzic_pathlib(path);
            if rodzic == path {
                return Err(Blad::systemu(e, path).into());
            }
            utworz_katalog(&rodzic, true, exist_ok)?;
            fs::create_dir(path).map_err(|e| Blad::systemu(e, path).into())
        }
        Err(e) => {
            if exist_ok && path.is_dir() {
                Ok(())
            } else {
                Err(Blad::systemu(e, path).into())
            }
        }
    }
}

fn plik_wzgl(d: &Dzwiek) -> String {
    format!("{}/{}.mp3", d.kat, d.id)
}

fn kenney_url(paczka: &str) -> Option<&'static str> {
    KENNEY.iter().find(|(nazwa, _)| *nazwa == paczka).map(|(_, url)| *url)
}

fn role_id(id: &str) -> Vec<String> {
    ROLE.iter()
        .filter(|(_, ids)| ids.iter().any(|i| *i == id))
        .map(|(rola, _)| (*rola).to_owned())
        .collect()
}

fn gra(d: &Dzwiek) -> bool {
    d.kat == "gry" || GRA.iter().any(|i| *i == d.id)
}

fn dzwiek(d: &(&'static str, &'static str, &'static str, &'static str, Zrodlo)) -> Dzwiek {
    Dzwiek {
        id: d.0,
        kat: d.1,
        nazwa: d.2,
        en: d.3,
        zrodlo: d.4,
    }
}

fn id_poprawne(id: &str) -> bool {
    !id.is_empty()
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn typ_wartosci(v: &Value) -> &'static str {
    typ_pythona(v)
}

fn blad_klucza(klucz: &str) -> BladSkryptu {
    traceback("KeyError", system::repr_napisu(klucz))
}

fn blad_atrybutu(v: &Value, atrybut: &str) -> BladSkryptu {
    traceback(
        "AttributeError",
        format!("'{}' object has no attribute '{atrybut}'", typ_wartosci(v)),
    )
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, BladSkryptu> {
    match v {
        Value::Object(m) => m.get(klucz).ok_or_else(|| blad_klucza(klucz)),
        Value::Array(_) => Err(traceback(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_wartosci(inne)),
        )),
    }
}

fn pobierz_pole<'a>(v: &'a Value, klucz: &str) -> Result<Option<&'a Value>, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(blad_atrybutu(inne, "get")),
    }
}

fn jako_map_get<'a>(v: &'a Value) -> Result<&'a Map<String, Value>, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(blad_atrybutu(inne, "get")),
    }
}

fn lista_lub_pusta<'a>(v: Option<&'a Value>) -> Result<Vec<&'a Value>, BladSkryptu> {
    match v {
        None => Ok(Vec::new()),
        Some(v) if !prawdziwa(v) => Ok(Vec::new()),
        Some(Value::Array(a)) => Ok(a.iter().collect()),
        Some(inne) => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_wartosci(inne)),
        )),
    }
}

fn rowna_rola(v: Option<&Value>, oczek: &[String]) -> bool {
    match v {
        Some(Value::Array(a)) => {
            a.len() == oczek.len()
                && a.iter()
                    .zip(oczek.iter())
                    .all(|(x, y)| x.as_str() == Some(y.as_str()))
        }
        _ => false,
    }
}

fn rowny_bool(v: Option<&Value>, oczek: bool) -> bool {
    match v {
        Some(Value::Bool(b)) => *b == oczek,
        Some(Value::Number(n)) => n.as_f64().is_some_and(|f| f == if oczek { 1.0 } else { 0.0 }),
        _ => false,
    }
}

fn float_lub_zero(v: Option<&Value>) -> Result<f64, BladSkryptu> {
    match v {
        None | Some(Value::Null) => Ok(0.0),
        Some(Value::Bool(b)) => Ok(if *b { 1.0 } else { 0.0 }),
        Some(Value::Number(n)) => n
            .as_f64()
            .ok_or_else(|| traceback("OverflowError", "int too large to convert to float")),
        Some(Value::String(s)) => {
            if s.is_empty() {
                Ok(0.0)
            } else {
                float_json(v.unwrap()).map_err(BladSkryptu::from)
            }
        }
        Some(Value::Array(a)) if a.is_empty() => Ok(0.0),
        Some(Value::Object(o)) if o.is_empty() => Ok(0.0),
        Some(inne) => float_json(inne).map_err(BladSkryptu::from),
    }
}

fn str_wartosci(v: Option<&Value>) -> String {
    v.map(tekst_pythona).unwrap_or_else(|| "None".to_owned())
}

fn klucz_sumy(v: Option<&Value>) -> Result<String, BladSkryptu> {
    match v {
        None | Some(Value::Null) => Ok("N".to_owned()),
        Some(Value::Bool(b)) => Ok(format!("I:{}", if *b { 1 } else { 0 })),
        Some(Value::Number(n)) => {
            if let Some(i) = n.as_i64() {
                Ok(format!("I:{i}"))
            } else if let Some(f) = n.as_f64() {
                if f.fract() == 0.0 && f.abs() < 9.0e15 {
                    Ok(format!("I:{}", f as i64))
                } else {
                    Ok(format!("F:{}", repr_float(f)))
                }
            } else {
                Ok(format!("F:{n}"))
            }
        }
        Some(Value::String(s)) => Ok(format!("S:{s}")),
        Some(Value::Array(_)) => Err(traceback("TypeError", "unhashable type: 'list'")),
        Some(Value::Object(_)) => Err(traceback("TypeError", "unhashable type: 'dict'")),
    }
}

fn role_rowne(v: Option<&Value>) -> bool {
    let Some(Value::Object(m)) = v else {
        return false;
    };
    if m.len() != ROLE.len() {
        return false;
    }
    ROLE.iter().all(|(rola, ids)| match m.get(*rola) {
        Some(Value::Array(a)) => {
            a.len() == ids.len()
                && a.iter()
                    .zip(ids.iter())
                    .all(|(x, id)| x.as_str() == Some(*id))
        }
        _ => false,
    })
}

fn glob_mp3(dir: &Path) -> Result<Vec<(String, PathBuf)>, BladSkryptu> {
    let mut wynik = Vec::new();
    let wpisy = match fs::read_dir(dir) {
        Ok(w) => w,
        Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => return Ok(wynik),
        Err(e) => return Err(Blad::systemu(e, dir).into()),
    };
    for wpis in wpisy {
        let wpis = wpis.map_err(|e| Blad::systemu(e, dir))?;
        let p = wpis.path();
        if !p.is_dir() {
            continue;
        }
        let nazwa_katalogu = wpis.file_name().to_string_lossy().into_owned();
        let pod = match fs::read_dir(&p) {
            Ok(w) => w,
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => continue,
            Err(e) => return Err(Blad::systemu(e, &p).into()),
        };
        for wpis2 in pod {
            let wpis2 = wpis2.map_err(|e| Blad::systemu(e, &p))?;
            let nazwa = wpis2.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".mp3") {
                let rel = format!("{nazwa_katalogu}/{nazwa}");
                wynik.push((rel, wpis2.path()));
            }
        }
    }
    Ok(wynik)
}

fn program_path(nazwa: &str) -> String {
    system::ktory(OsStr::new(nazwa), None)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

fn uruchom_cmd(program: &str, args: &[String]) -> Result<std::process::Output, BladSkryptu> {
    let mut cmd = Command::new(program);
    cmd.args(args);
    let mut przerwanie = || -> Result<(), BladSkryptu> { Ok(()) };
    let mut sen = |s: f64| -> Result<(), BladSkryptu> { proces::spij::<BladSkryptu>(s) };
    match proces::wynik::<BladSkryptu>(&mut cmd, Duration::MAX, false, None, &mut przerwanie, &mut sen) {
        Ok(Ok(Some(out))) => Ok(out),
        Ok(Ok(None)) => Err(traceback("TimeoutExpired", "proces nie zakończył się")),
        Ok(Err(e)) => Err(Blad::systemu(e, Path::new(program)).into()),
        Err(blad) => Err(blad),
    }
}

fn blad_wywolania(cmd: &[String], kod: i32) -> BladSkryptu {
    let lista = cmd
        .iter()
        .map(|s| system::repr_napisu(s))
        .collect::<Vec<_>>()
        .join(", ");
    let tekst = if kod < 0 {
        let nazwa = match -kod {
            2 => "SIGINT",
            9 => "SIGKILL",
            11 => "SIGSEGV",
            13 => "SIGPIPE",
            15 => "SIGTERM",
            _ => "SIG",
        };
        format!("Command '[{lista}]' died with <Signals.{nazwa}: {}>.", -kod)
    } else {
        format!("Command '[{lista}]' returned non-zero exit status {kod}.")
    };
    traceback("subprocess.CalledProcessError", tekst)
}

fn ff(args: &[String]) -> Result<String, BladSkryptu> {
    let program = program_path("ffmpeg");
    let mut pelne = Vec::with_capacity(args.len() + 2);
    pelne.push("-nostdin".to_owned());
    pelne.push("-hide_banner".to_owned());
    pelne.extend(args.iter().cloned());
    let out = uruchom_cmd(&program, &pelne)?;
    let kod = proces::kod(out.status);
    if kod != 0 {
        let stderr = proces::tekst(&out.stderr);
        let przyciete = system::py_strip(&stderr);
        let ostatnia = linie(przyciete)
            .last()
            .map(|s| (*s).to_owned())
            .unwrap_or_else(|| "ffmpeg: błąd".to_owned());
        return Err(BladSkryptu::SystemExit(ostatnia));
    }
    Ok(proces::tekst(&out.stderr))
}

fn grupa_liczby(re: &Regex, log: &str) -> Result<f64, BladSkryptu> {
    let caps = re
        .captures(log)
        .ok_or_else(|| traceback("AttributeError", "'NoneType' object has no attribute 'group'"))?;
    let tekst = caps.get(1).map(|g| g.as_str()).unwrap_or("");
    float_json(&Value::String(tekst.to_owned())).map_err(BladSkryptu::from)
}

fn poziomy(path: &Path, af: &str) -> Result<(f64, f64), BladSkryptu> {
    let args = vec![
        "-i".to_owned(),
        tekst_sciezki(path),
        "-af".to_owned(),
        format!("{af},volumedetect"),
        "-f".to_owned(),
        "null".to_owned(),
        "-".to_owned(),
    ];
    let log = ff(&args)?;
    let mean = grupa_liczby(&MEAN_RE, &log)?;
    let peak = grupa_liczby(&MAX_RE, &log)?;
    Ok((mean, peak))
}

fn filtr(muzyka: bool) -> String {
    if muzyka {
        format!("{CISZA},atrim=0:{}", repr_float(MUZYKA_MAX))
    } else {
        format!("{CISZA},areverse,{CISZA},areverse,atrim=0:{}", repr_float(EFEKT_MAX))
    }
}

fn przygotuj(src: &Path, dest: &Path, muzyka: bool) -> Result<(), BladSkryptu> {
    let af = filtr(muzyka);
    let (mean, peak) = poziomy(src, &af)?;
    let gain = (-1.0 - peak).min(if muzyka { -20.0 - mean } else { 99.0 });
    let mut chain = format!("{af},volume={gain:.2}dB");
    if muzyka && dlugosc(src)? > MUZYKA_MAX {
        chain.push_str(&format!(",afade=t=out:st={:.2}:d=2", MUZYKA_MAX - 2.0));
    }
    let rodzic = rodzic_pathlib(dest);
    utworz_katalog(&rodzic, true, true)?;
    let enc: Vec<&str> = if muzyka { vec!["-b:a", "96k"] } else { vec!["-q:a", "6"] };
    let kanaly = if muzyka {
        "2"
    } else if !mono(src)? {
        "2"
    } else {
        "1"
    };
    let mut args = vec![
        "-y".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(src),
        "-af".to_owned(),
        chain,
        "-ar".to_owned(),
        "44100".to_owned(),
        "-ac".to_owned(),
        kanaly.to_owned(),
        "-map_metadata".to_owned(),
        "-1".to_owned(),
        "-c:a".to_owned(),
        "libmp3lame".to_owned(),
    ];
    args.extend(enc.iter().map(|s| (*s).to_owned()));
    args.push("-write_xing".to_owned());
    args.push("1".to_owned());
    args.push(tekst_sciezki(dest));
    ff(&args)?;
    Ok(())
}

fn probe(path: &Path) -> Result<Value, BladSkryptu> {
    let program = program_path("ffprobe");
    let args = vec![
        "-v".to_owned(),
        "error".to_owned(),
        "-show_entries".to_owned(),
        "format=duration:stream=channels".to_owned(),
        "-of".to_owned(),
        "json".to_owned(),
        tekst_sciezki(path),
    ];
    let mut cmd_list = vec![program.clone()];
    cmd_list.extend(args.iter().cloned());
    let out = uruchom_cmd(&program, &args)?;
    let kod = proces::kod(out.status);
    if kod != 0 {
        return Err(blad_wywolania(&cmd_list, kod));
    }
    let stdout = proces::tekst(&out.stdout);
    Ok(parsuj_json(&stdout)?)
}

fn dlugosc(path: &Path) -> Result<f64, BladSkryptu> {
    let prob = probe(path)?;
    let format = pole(&prob, "format")?;
    let duration = pole(format, "duration")?;
    float_json(duration).map_err(BladSkryptu::from)
}

fn mono(path: &Path) -> Result<bool, BladSkryptu> {
    let prob = probe(path)?;
    let obiekt = match &prob {
        Value::Object(m) => m,
        inne => return Err(blad_atrybutu(inne, "get")),
    };
    match obiekt.get("streams") {
        None => Ok(true),
        Some(v) if !prawdziwa(v) => Ok(true),
        Some(Value::Array(lista)) => {
            for s in lista {
                let kanaly = pobierz_pole(s, "channels")?;
                if !rowny_bool(kanaly, true) {
                    return Ok(false);
                }
            }
            Ok(true)
        }
        Some(Value::String(_)) | Some(Value::Object(_)) => {
            Err(traceback("AttributeError", "'str' object has no attribute 'get'"))
        }
        Some(inne) => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_wartosci(inne)),
        )),
    }
}

fn szczyt(path: &Path) -> Result<f64, BladSkryptu> {
    let program = program_path("ffmpeg");
    let args = vec![
        "-nostdin".to_owned(),
        "-hide_banner".to_owned(),
        "-loglevel".to_owned(),
        "error".to_owned(),
        "-i".to_owned(),
        tekst_sciezki(path),
        "-ac".to_owned(),
        "1".to_owned(),
        "-ar".to_owned(),
        "8000".to_owned(),
        "-f".to_owned(),
        "s16le".to_owned(),
        "-".to_owned(),
    ];
    let mut cmd_list = vec![program.clone()];
    cmd_list.extend(args.iter().cloned());
    let out = uruchom_cmd(&program, &args)?;
    let kod = proces::kod(out.status);
    if kod != 0 {
        return Err(blad_wywolania(&cmd_list, kod));
    }
    let dane = out.stdout;
    let mut energie: Vec<i64> = Vec::new();
    let mut suma = 0i64;
    let mut ile = 0usize;
    for chunk in dane.chunks_exact(2) {
        let x = i64::from(i16::from_le_bytes([chunk[0], chunk[1]]));
        suma += x * x;
        ile += 1;
        if ile == 80 {
            energie.push(suma);
            suma = 0;
            ile = 0;
        }
    }
    if ile > 0 {
        energie.push(suma);
    }
    if energie.is_empty() {
        return Ok(0.0);
    }
    let mut max_idx = 0usize;
    let mut max_val = energie[0];
    for (i, &e) in energie.iter().enumerate().skip(1) {
        if e > max_val {
            max_val = e;
            max_idx = i;
        }
    }
    Ok(zaokraglij(max_idx as f64 / 100.0, 2))
}

fn liczba(f: f64) -> Value {
    Number::from_f64(f).map_or(Value::Null, Value::Number)
}

fn cechy(d: &Dzwiek, path: &Path) -> Result<Vec<(&'static str, Value)>, BladSkryptu> {
    if d.kat == "muzyka" {
        return Ok(Vec::new());
    }
    let szcz = szczyt(path)?;
    let rola: Vec<Value> = role_id(d.id).into_iter().map(Value::String).collect();
    Ok(vec![
        ("szczyt", liczba(szcz)),
        ("rola", Value::Array(rola)),
        ("gra", Value::Bool(gra(d))),
    ])
}

fn wpis(d: &Dzwiek, path: &Path) -> Result<Value, BladSkryptu> {
    let mut obj = Map::new();
    obj.insert("id".to_owned(), Value::String(d.id.to_owned()));
    obj.insert("kat".to_owned(), Value::String(d.kat.to_owned()));
    obj.insert("nazwa".to_owned(), Value::String(d.nazwa.to_owned()));
    obj.insert("en".to_owned(), Value::String(d.en.to_owned()));
    obj.insert("plik".to_owned(), Value::String(plik_wzgl(d)));
    let dl = zaokraglij(dlugosc(path)?, 3);
    obj.insert("dl".to_owned(), liczba(dl));
    obj.insert("autor".to_owned(), Value::String(d.autor().to_owned()));
    obj.insert("zrodlo".to_owned(), Value::String(d.zrodlo_url()));
    obj.insert("licencja".to_owned(), Value::String("CC0-1.0".to_owned()));
    let dane = przenosne::czytaj(path, 10)?;
    obj.insert("sha256".to_owned(), Value::String(sha256_hex(&dane)));
    for (k, v) in cechy(d, path)? {
        obj.insert(k.to_owned(), v);
    }
    Ok(Value::Object(obj))
}

fn katalog_z_lista(lista: Value) -> Value {
    let mut mapa = Map::new();
    mapa.insert("wersja".to_owned(), json!(1));
    mapa.insert(
        "opis".to_owned(),
        Value::String("Biblioteka dźwięków CC0 (scripts/dzwieki.py). Plik generowany.".to_owned()),
    );
    let kategorie: Vec<Value> = KATEGORIE
        .iter()
        .map(|(k, n, e)| {
            let mut m = Map::new();
            m.insert("id".to_owned(), Value::String((*k).to_owned()));
            m.insert("nazwa".to_owned(), Value::String((*n).to_owned()));
            m.insert("en".to_owned(), Value::String((*e).to_owned()));
            m.insert("muzyka".to_owned(), Value::Bool(*k == "muzyka"));
            Value::Object(m)
        })
        .collect();
    mapa.insert("kategorie".to_owned(), Value::Array(kategorie));
    let mut role = Map::new();
    for (rola, ids) in ROLE {
        let lista_ids: Vec<Value> = ids.iter().map(|i| Value::String((*i).to_owned())).collect();
        role.insert((*rola).to_owned(), Value::Array(lista_ids));
    }
    mapa.insert("role".to_owned(), Value::Object(role));
    mapa.insert("dzwieki".to_owned(), lista);
    Value::Object(mapa)
}

fn licencje() -> String {
    let mut out = String::from(
        "# Licencje dźwięków\n\nWszystkie pliki w tym katalogu są na licencji **CC0 1.0** (domena publiczna,\n\
         https://creativecommons.org/publicdomain/zero/1.0/): wolno ich używać w filmach, także komercyjnie,\n\
         bez podawania autora. Autorów wymieniamy z wdzięczności. Plik generowany: `python3 scripts/dzwieki.py zbuduj`.\n\n\
         | Plik | Nazwa | Autor i źródło |\n|---|---|---|\n",
    );
    for d in DZWIEKI {
        let d = dzwiek(d);
        out.push_str(&format!(
            "| `{}` | {} | [{}]({}) |\n",
            plik_wzgl(&d),
            d.nazwa,
            d.autor(),
            d.zrodlo_url()
        ));
    }
    out
}

fn bledy() -> Result<Vec<String>, BladSkryptu> {
    let mut out = Vec::new();
    let ids: Vec<&str> = DZWIEKI.iter().map(|d| d.0).collect();
    let unikalne: HashSet<&str> = ids.iter().copied().collect();
    if ids.len() != unikalne.len() {
        out.push("powtórzone id w DZWIEKI".to_owned());
    }
    let kats: HashSet<&str> = KATEGORIE.iter().map(|(k, _, _)| *k).collect();
    for d in DZWIEKI {
        if !kats.contains(d.1) {
            out.push(format!("{}: nieznana kategoria {}", d.0, d.1));
        }
    }
    for d in DZWIEKI {
        if !id_poprawne(d.0) {
            out.push(format!("{}: id tylko z małych liter, cyfr i „-”", d.0));
        }
    }
    for d in DZWIEKI {
        if let Zrodlo::Kenney { paczka, .. } = &d.4
            && kenney_url(*paczka).is_none()
        {
            out.push(format!("{}: paczka Kenney spoza KENNEY", d.0));
        }
    }
    let efekty: HashSet<&str> = DZWIEKI
        .iter()
        .filter(|d| d.1 != "muzyka")
        .map(|d| d.0)
        .collect();
    for (rola, role_ids) in ROLE {
        for i in *role_ids {
            if !efekty.contains(i) {
                out.push(format!("ROLE[{rola}]: {i} nie jest efektem z DZWIEKI"));
            }
        }
    }
    for (rola, role_ids) in ROLE {
        if role_ids.len() < 2 {
            out.push(format!(
                "ROLE[{rola}]: tylko {} efekt (seria potrzebuje dwóch różnych)",
                role_ids.len()
            ));
        }
    }
    for i in GRA {
        if !efekty.contains(i) {
            out.push(format!("GRA: {i} nie jest efektem z DZWIEKI"));
        }
    }
    for (rola, _) in ROLE {
        if !OPIS_ROL.iter().any(|(r, _)| r == rola) {
            out.push(format!("{rola}: rola bez opisu w OPIS_ROL"));
        }
    }
    let dir = katalog_dzwiekow();
    let katalog_path = zlacz(&dir, "katalog.json");
    if !katalog_path.is_file() {
        out.push("brak katalog.json (python3 scripts/dzwieki.py zbuduj)".to_owned());
        return Ok(out);
    }
    let kat = {
        let tekst = czytaj_tekst(&katalog_path)?;
        parsuj_json(&tekst)?
    };
    let kat_obj = jako_map_get(&kat)?;
    let lista = lista_lub_pusta(kat_obj.get("dzwieki"))?;
    let mut wpisy: HashMap<String, &Value> = HashMap::new();
    for w in &lista {
        let id_val = pole(w, "id")?;
        if let Some(id) = id_val.as_str() {
            wpisy.insert(id.to_owned(), *w);
        } else if matches!(id_val, Value::Array(_) | Value::Object(_)) {
            return Err(traceback("TypeError", "unhashable type"));
        }
    }
    let mut lista_ids: Vec<Option<&str>> = Vec::with_capacity(lista.len());
    for w in &lista {
        let id_val = pole(w, "id")?;
        lista_ids.push(id_val.as_str());
    }
    let rowne_ids = lista_ids.len() == DZWIEKI.len()
        && lista_ids
            .iter()
            .zip(DZWIEKI.iter())
            .all(|(a, d)| *a == Some(d.0));
    if !rowne_ids {
        out.push("katalog.json ma inne dźwięki albo kolejność niż DZWIEKI (zbuduj)".to_owned());
    }
    let lista_kat = lista_lub_pusta(kat_obj.get("kategorie"))?;
    let mut ids_kat: Vec<Option<&str>> = Vec::with_capacity(lista_kat.len());
    for c in &lista_kat {
        let id_val = pole(c, "id")?;
        ids_kat.push(id_val.as_str());
    }
    let rowne_kat = ids_kat.len() == KATEGORIE.len()
        && ids_kat
            .iter()
            .zip(KATEGORIE.iter())
            .all(|(a, k)| *a == Some(k.0));
    if !rowne_kat {
        out.push("katalog.json ma inne kategorie niż KATEGORIE (zbuduj)".to_owned());
    }
    if !role_rowne(kat_obj.get("role")) {
        out.push("katalog.json ma inne role albo kolejność niż ROLE (zmierz)".to_owned());
    }
    for d in DZWIEKI {
        let d = dzwiek(d);
        let Some(w) = wpisy.get(d.id).copied() else {
            continue;
        };
        if !prawdziwa(w) {
            continue;
        }
        let kat_w = pole(w, "kat")?;
        let nazwa_w = pole(w, "nazwa")?;
        let en_w = pole(w, "en")?;
        let plik_w = pole(w, "plik")?;
        let zrodlo_w = pole(w, "zrodlo")?;
        let licencja_w = pole(w, "licencja")?;
        let plik_oczek = plik_wzgl(&d);
        let zrodlo_oczek = d.zrodlo_url();
        let zgodny = kat_w.as_str() == Some(d.kat)
            && nazwa_w.as_str() == Some(d.nazwa)
            && en_w.as_str() == Some(d.en)
            && plik_w.as_str() == Some(plik_oczek.as_str())
            && zrodlo_w.as_str() == Some(zrodlo_oczek.as_str())
            && licencja_w.as_str() == Some("CC0-1.0");
        if !zgodny {
            out.push(format!("{}: wpis w katalog.json niezgodny z DZWIEKI (zbuduj)", d.id));
        }
        if d.kat != "muzyka" {
            let rola_w = pobierz_pole(w, "rola")?;
            let gra_w = pobierz_pole(w, "gra")?;
            let rola_oczek = role_id(d.id);
            if !rowna_rola(rola_w, &rola_oczek) || !rowny_bool(gra_w, gra(&d)) {
                out.push(format!(
                    "{}: rola albo flaga „gra” w katalog.json niezgodna z ROLE/GRA (zmierz)",
                    d.id
                ));
            }
            let szczyt_w = pobierz_pole(w, "szczyt")?;
            let szczyt_f = match szczyt_w {
                Some(Value::Bool(b)) => Some(if *b { 1.0 } else { 0.0 }),
                Some(Value::Number(n)) => Some(n.as_f64().unwrap_or(f64::INFINITY)),
                _ => None,
            };
            let szczyt_ok = match szczyt_f {
                Some(s) => {
                    if 0.0 <= s {
                        let dl_f = float_lub_zero(pobierz_pole(w, "dl")?)?;
                        s <= dl_f
                    } else {
                        false
                    }
                }
                None => false,
            };
            if !szczyt_ok {
                out.push(format!(
                    "{}: brak szczytu w katalog.json albo poza długością (zmierz)",
                    d.id
                ));
            }
        }
        let nazwa_pliku = format!("{}.mp3", d.id);
        let p = zlacz_wiele(&dir, &[d.kat, nazwa_pliku.as_str()]);
        if !p.is_file() {
            out.push(format!("brak pliku {plik_oczek}"));
        } else {
            let dane = przenosne::czytaj(&p, 10)?;
            let hash = sha256_hex(&dane);
            let sha_w = pobierz_pole(w, "sha256")?;
            if sha_w.and_then(Value::as_str) != Some(hash.as_str()) {
                out.push(format!("suma SHA-256 {plik_oczek} niezgodna z katalog.json"));
            }
        }
        let limit = if d.kat == "muzyka" { MUZYKA_MAX } else { EFEKT_MAX };
        let dl_w = pobierz_pole(w, "dl")?;
        let dl_f = float_lub_zero(dl_w)?;
        if !(0.0 < dl_f && dl_f <= limit + 0.1) {
            out.push(format!(
                "{}: długość {} s poza 0–{:.0} s",
                d.id,
                str_wartosci(dl_w),
                limit
            ));
        }
    }
    let mut sumy: HashMap<String, String> = HashMap::new();
    for w in &lista {
        let sha_w = pobierz_pole(w, "sha256")?;
        let klucz = klucz_sumy(sha_w)?;
        let id_w = pole(w, "id")?;
        let id_str = str_wartosci(Some(id_w));
        if let Some(poprzedni) = sumy.get(&klucz) {
            out.push(format!("{id_str}: ten sam plik co {poprzedni} (suma SHA-256)"));
        } else {
            sumy.insert(klucz, id_str);
        }
    }
    let allowed: HashSet<String> = DZWIEKI.iter().map(|d| plik_wzgl(&dzwiek(d))).collect();
    let zbedne: BTreeSet<String> = glob_mp3(&dir)?
        .into_iter()
        .map(|(rel, _)| rel)
        .filter(|rel| !allowed.contains(rel))
        .collect();
    if !zbedne.is_empty() {
        out.push(format!(
            "pliki spoza DZWIEKI: {}",
            zbedne.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    let lic = zlacz(&dir, "LICENCJE.md");
    if !lic.is_file() || czytaj_tekst(&lic)? != licencje() {
        out.push("LICENCJE.md niezgodny z DZWIEKI (zbuduj)".to_owned());
    }
    Ok(out)
}

fn sprawdz() -> Result<i32, BladSkryptu> {
    let err = bledy()?;
    for e in &err {
        wypisz_stdout(&format!("BŁĄD: {e}\n"));
    }
    if err.is_empty() {
        let efekty = DZWIEKI.iter().filter(|d| d.1 != "muzyka").count();
        let dir = katalog_dzwiekow();
        let mut rozmiar: u64 = 0;
        for (_, p) in glob_mp3(&dir)? {
            let meta = fs::metadata(&p).map_err(|e| Blad::systemu(e, &p))?;
            rozmiar += meta.len();
        }
        let mb = rozmiar as f64 / (1024.0_f64 * 1024.0);
        wypisz_stdout(&format!(
            "OK: {} efektów i {} podkładów w {} kategoriach, {:.1} MB\n",
            efekty,
            DZWIEKI.len() - efekty,
            KATEGORIE.len(),
            mb
        ));
    }
    Ok(if err.is_empty() { 0 } else { 1 })
}

fn podglad_fs(strona: &str, num: i64) -> Result<String, BladSkryptu> {
    if !strona.contains(CC0) {
        return Err(BladSkryptu::SystemExit(format!(
            "Freesound {num}: licencja inna niż CC0, nie bierzemy"
        )));
    }
    let wzor = format!(r"https://cdn\.freesound\.org/previews/\d+/{num}_\d+-lq\.mp3");
    let re = Regex::new(&wzor).map_err(|e| traceback("re.error", e.to_string()))?;
    let m = re.find(strona).ok_or_else(|| {
        BladSkryptu::SystemExit(format!("Freesound {num}: brak adresu podglądu na stronie"))
    })?;
    Ok(m.as_str().replace("-lq.mp3", "-hq.mp3"))
}

fn pobierz_url(klient: &Klient, url: &str, ua: &str) -> Result<Vec<u8>, BladSkryptu> {
    let odp = klient
        .odpowiedz(url, ua, &[], 0)
        .map_err(|e| traceback("urllib.error.URLError", format!("<urlopen error {e}>")))?;
    if odp.status() >= 400 {
        return Err(traceback(
            "urllib.error.HTTPError",
            format!("HTTP Error {}: {}", odp.status(), odp.status_text()),
        ));
    }
    let mut dane = Vec::new();
    odp.into_reader()
        .read_to_end(&mut dane)
        .map_err(|e| traceback("urllib.error.URLError", format!("<urlopen error {e}>")))?;
    Ok(dane)
}

fn pobierz_url_lazy(klient: &mut Option<Klient>, url: &str, ua: &str) -> Result<Vec<u8>, BladSkryptu> {
    if klient.is_none() {
        *klient = Some(Klient::nowy().map_err(BladSkryptu::from)?);
    }
    pobierz_url(klient.as_ref().unwrap(), url, ua)
}

fn pobierz(cache: &Path) -> Result<i32, BladSkryptu> {
    utworz_katalog(cache, true, true)?;
    let mut klient: Option<Klient> = None;
    let paczki: BTreeSet<&'static str> = DZWIEKI
        .iter()
        .filter_map(|d| match &d.4 {
            Zrodlo::Kenney { paczka, .. } => Some(*paczka),
            Zrodlo::Fs { .. } => None,
        })
        .collect();
    for paczka in paczki {
        let z = zlacz(cache, &format!("kenney_{paczka}.zip"));
        if !istnieje(&z) {
            let url = kenney_url(paczka).ok_or_else(|| blad_klucza(paczka))?;
            let dane = pobierz_url_lazy(&mut klient, url, UA_DZWIEKI)?;
            zapisz_bajty(&z, &dane)?;
            wypisz_stdout(&format!("pobrano paczkę Kenney {paczka}\n"));
        }
    }
    for d in DZWIEKI {
        let d = dzwiek(d);
        let Zrodlo::Fs { num, .. } = d.zrodlo else {
            continue;
        };
        let dest = zlacz(cache, &format!("fs_{num}.mp3"));
        if istnieje(&dest) {
            continue;
        }
        let strona_bytes = pobierz_url_lazy(&mut klient, &d.zrodlo_url(), UA_DZWIEKI)?;
        let strona = String::from_utf8_lossy(&strona_bytes).into_owned();
        let url = podglad_fs(&strona, num)?;
        let dane = pobierz_url_lazy(&mut klient, &url, UA_DZWIEKI)?;
        zapisz_bajty(&dest, &dane)?;
        wypisz_stdout(&format!("pobrano Freesound {num} ({})\n", d.id));
    }
    Ok(0)
}

struct TempDir {
    sciezka: PathBuf,
}

impl TempDir {
    fn nowy(prefix: &str) -> Result<Self, BladSkryptu> {
        let baza = system::pathlib(std::env::temp_dir().as_os_str());
        for _ in 0..100 {
            let mut losowe = [0u8; 8];
            let _ = getrandom::getrandom(&mut losowe);
            let ogon: String = losowe.iter().map(|b| format!("{b:02x}")).collect();
            let sciezka = zlacz(&baza, &format!("{prefix}{ogon}"));
            match fs::create_dir(&sciezka) {
                Ok(()) => return Ok(TempDir { sciezka }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Blad::systemu(e, &sciezka).into()),
            }
        }
        Err(traceback("FileExistsError", "nie utworzę katalogu tymczasowego"))
    }

    fn sciezka(&self) -> &Path {
        &self.sciezka
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

fn python_suffix(plik: &str) -> &str {
    let nazwa = plik.rsplit('/').next().unwrap_or(plik);
    match nazwa.rfind('.') {
        Some(i) if i > 0 && i < nazwa.len() => &nazwa[i..],
        _ => "",
    }
}

fn z_bledu_pobieracza(blad: Blad) -> BladSkryptu {
    if let Blad::Komunikat {
        rodzaj: Rodzaj::BadZip,
        tekst,
    } = &blad
        && (tekst.contains("invalid Zip archive") || tekst.contains("Could not find") || tekst.contains("Invalid archive"))
    {
        return traceback("zipfile.BadZipFile", "File is not a zip file");
    }
    BladSkryptu::from(blad)
}

fn zbuduj(cache: &Path) -> Result<i32, BladSkryptu> {
    if system::ktory(OsStr::new("ffmpeg"), None).is_none() {
        return Err(BladSkryptu::SystemExit(
            "brak ffmpeg (wymagany ffmpeg w PATH)".to_owned(),
        ));
    }
    let temp = TempDir::nowy("tmp")?;
    let paczki = [
        "interface-sounds",
        "ui-audio",
        "casino-audio",
        "impact-sounds",
        "sci-fi-sounds",
        "digital-audio",
        "music-jingles",
        "rpg-audio",
    ];
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    for paczka in paczki {
        let zpath = zlacz(cache, &format!("kenney_{paczka}.zip"));
        let cel = zlacz(temp.sciezka(), paczka);
        jarvo_rdzen::pobieracz::rozpakuj(&zpath, &cel, "zip", 0, None, &mut przerwanie)
            .map_err(z_bledu_pobieracza)?;
    }
    let dir = katalog_dzwiekow();
    let mut wpisy: Vec<Value> = Vec::new();
    for d in DZWIEKI {
        let d = dzwiek(d);
        let src = match d.zrodlo {
            Zrodlo::Fs { num, .. } => zlacz(cache, &format!("fs_{num}.mp3")),
            Zrodlo::Kenney { paczka, plik, .. } => {
                let mut zrodlo_zip = zlacz(temp.sciezka(), paczka);
                for czesc in plik.split('/') {
                    zrodlo_zip = zlacz(&zrodlo_zip, czesc);
                }
                let dane = match fs::read(&zrodlo_zip) {
                    Ok(dane) => dane,
                    Err(e) if e.kind() == io::ErrorKind::NotFound => {
                        return Err(traceback(
                            "KeyError",
                            system::repr_napisu(&format!(
                                "There is no item named '{plik}' in the archive"
                            )),
                        ));
                    }
                    Err(e) => return Err(Blad::systemu(e, &zrodlo_zip).into()),
                };
                let src = zlacz(temp.sciezka(), &format!("{}{}", d.id, python_suffix(plik)));
                zapisz_bajty(&src, &dane)?;
                src
            }
        };
        let nazwa_pliku = format!("{}.mp3", d.id);
        let dest = zlacz_wiele(&dir, &[d.kat, nazwa_pliku.as_str()]);
        przygotuj(&src, &dest, d.kat == "muzyka")?;
        let w = wpis(&d, &dest)?;
        let dl = w.get("dl").and_then(Value::as_f64).unwrap_or(0.0);
        wpisy.push(w);
        let rozmiar = fs::metadata(&dest).map_err(|e| Blad::systemu(e, &dest))?.len();
        wypisz_stdout(&format!("{}: {:.2} s, {} KB\n", plik_wzgl(&d), dl, rozmiar / 1024));
    }
    drop(temp);
    let allowed: HashSet<String> = DZWIEKI.iter().map(|d| plik_wzgl(&dzwiek(d))).collect();
    for (rel, p) in glob_mp3(&dir)? {
        if !allowed.contains(&rel) {
            fs::remove_file(&p).map_err(|e| BladSkryptu::from(Blad::systemu(e, &p)))?;
        }
    }
    let katalog_path = zlacz(&dir, "katalog.json");
    let json = format!("{}\n", dumps(&katalog_z_lista(Value::Array(wpisy)), false, false, Some(1)));
    zapisz_tekst(&katalog_path, &json)?;
    let lic_path = zlacz(&dir, "LICENCJE.md");
    zapisz_tekst(&lic_path, &licencje())?;
    sprawdz()
}

fn zmierz() -> Result<i32, BladSkryptu> {
    if system::ktory(OsStr::new("ffmpeg"), None).is_none() {
        return Err(BladSkryptu::SystemExit(
            "brak ffmpeg (wymagany ffmpeg w PATH)".to_owned(),
        ));
    }
    let dir = katalog_dzwiekow();
    let katalog_path = zlacz(&dir, "katalog.json");
    let tekst = czytaj_tekst(&katalog_path)?;
    let root = parsuj_json(&tekst)?;
    let lista = pole(&root, "dzwieki")?.clone();
    let mut kat = katalog_z_lista(lista);
    let po_id: HashMap<&str, Dzwiek> = DZWIEKI.iter().map(|d| (d.0, dzwiek(d))).collect();
    let mapa = match &mut kat {
        Value::Object(mapa) => mapa,
        _ => return Err(traceback("TypeError", "katalog nie jest obiektem")),
    };
    let lista_mut = match mapa.get_mut("dzwieki") {
        Some(Value::Array(lista)) => lista,
        _ => return Err(traceback("TypeError", "'dzwieki' nie jest listą")),
    };
    for w in lista_mut.iter_mut() {
        let obj = match w {
            Value::Object(obj) => obj,
            inne => return Err(blad_atrybutu(&*inne, "pop")),
        };
        obj.shift_remove("szczyt");
        obj.shift_remove("rola");
        obj.shift_remove("gra");
        let id_val = obj.get("id").cloned().ok_or_else(|| blad_klucza("id"))?;
        let d = match id_val.as_str().and_then(|s| po_id.get(s)) {
            Some(d) => *d,
            None => return Err(traceback("KeyError", repr_wartosci(&id_val))),
        };
        let plik_val = obj.get("plik").cloned().ok_or_else(|| blad_klucza("plik"))?;
        let plik = match plik_val.as_str() {
            Some(s) => s.to_owned(),
            None => {
                return Err(traceback(
                    "TypeError",
                    format!(
                        "unsupported operand type(s) for /: 'PosixPath' and '{}'",
                        typ_wartosci(&plik_val)
                    ),
                ));
            }
        };
        let path = zlacz(&dir, &plik);
        for (k, v) in cechy(&d, &path)? {
            obj.insert(k.to_owned(), v);
        }
    }
    let json = format!("{}\n", dumps(&kat, false, false, Some(1)));
    zapisz_tekst(&katalog_path, &json)?;
    sprawdz()
}

fn akcja_pomocy() -> Value {
    json!({
        "flagi": ["-h", "--help"],
        "dest": "help",
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": "show this help message and exit",
        "dzieci": [],
        "akcja": "_HelpAction",
        "typ": "str",
        "domyslna": "==SUPPRESS=="
    })
}

fn schemat_argumentow() -> Value {
    let cache_domyslny = tekst_sciezki(&domyslny_cache());
    json!({
        "skrypt": true,
        "surowy_opis": true,
        "prog": "dzwieki.py",
        "opis": OPIS_CLI,
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "cmd",
                    "nargs": "?",
                    "metavar": null,
                    "wybory": ["pobierz", "zbuduj", "zmierz", "sprawdz"],
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": "sprawdz"
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    {
                        "flagi": ["--cache"],
                        "dest": "cache",
                        "nargs": null,
                        "metavar": null,
                        "wybory": null,
                        "wymagane": false,
                        "pomoc": "surowe pliki (domyślnie .cache/dzwieki w repo)",
                        "dzieci": [],
                        "akcja": "_StoreAction",
                        "typ": "Path",
                        "domyslna": cache_domyslny
                    }
                ]
            }
        ]
    })
}

/// Uruchamia `dzwieki.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `dzwieki.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => return wypisz_blad(&BladSkryptu::from(blad)),
    };
    let cmd = pola.get("cmd").and_then(Value::as_str).unwrap_or("sprawdz").to_owned();
    let cache = match pola.get("cache").and_then(Value::as_str) {
        Some(tekst) => system::pathlib(Path::new(tekst).as_os_str()),
        None => domyslny_cache(),
    };
    let wynik = match cmd.as_str() {
        "pobierz" => pobierz(&cache),
        "zbuduj" => zbuduj(&cache),
        "zmierz" => zmierz(),
        _ => sprawdz(),
    };
    match wynik {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
