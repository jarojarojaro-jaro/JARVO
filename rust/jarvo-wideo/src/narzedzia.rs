//! Natywne wejście skryptu `narzedzia.py` (profil `jarvo-wideo`): wspólne narzędzia „wideo z kodu” —
//! sprawdzanie, instalacja, środowisko i kroje. Bez Pythona i PyO3.

use std::collections::{HashMap, HashSet};
use std::ffi::{OsStr, OsString};
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::{LazyLock, Mutex};
use std::thread;
use std::time::Duration;

use regex::Regex;
use serde_json::{Map, Value};

use jarvo_rdzen::fundament::json::{dumps, prawdziwa, typ_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::tekst;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use jarvo_rdzen::Blad;

use crate::bledy::{traceback, wypisz_blad, BladSkryptu};
use crate::edytor::as_posix;

const OPIS: &str = r##"Narzędzia „wideo z kodu”: sprawdzenie i instalacja raz, we wspólnym katalogu.

    python3 narzedzia.py sprawdz                 # co jest gotowe, czego brak (JSON)
    python3 narzedzia.py instaluj [motion|lemo|anidoodle|animacja|remotion|shotcraft|html|lottie|mg|mgaudio|earshot|huashu|silnikjava|wszystko]
    python3 narzedzia.py env <narzedzie>         # zmienne środowiska do wklejenia: eval "$(python3 narzedzia.py env motion)"
    python3 narzedzia.py uruchom <narzedzie> -- <polecenie> [argumenty]   # to samo bez eval (każda powłoka i system)
    python3 narzedzia.py link <katalog>          # <katalog>/node_modules → wspólne (skrypty .mjs nie czytają NODE_PATH)
    python3 narzedzia.py kroje <katalog>         # brakujące kroje z <katalog>/fonts.css: google/fonts (OFL) + polskie znaki

Narzędzia: motion (motion-broll), lemo (lemo-opuscar), anidoodle, remotion (skill remotion-best-practices, iart),
shotcraft (video-shotcraft na Remotion), html (html_wideo.py: animacja HTML → klatki / MP4; pixel2motion, iart,
bang-motion), lottie (oficjalny player Skottie do text-to-lottie + eksport przez html_wideo.py lottie),
mg (mg-styles-15: kod 15 filmów-wzorów stylów motion design, notatki stylów, okładki, tekstury, kroje wzorów),
mgaudio (dodatek: muzyka i efekty pisane kodem z mg-styles-15 dla muzyka.py; własny venv ok. 390 MB i sample 56 MB),
earshot (efekty dźwiękowe liczone kodem na CPU dla projekt.py efekt i edytora HQ; klon ok. 45 MB, własny venv ok. 430 MB),
huashu (huashu-art-motion: silnik kanwy 2D z 35 stylami malarskimi i 8 gramatykami explainera, ok. 45 MB z gitem;
podawany stronom pod /_lib/huashu/, polska nakładka /_lib/jarvo/huashu_pl.js), silnikjava (rysowane filmy objaśniające
z ręką i lektorem w 21 stylach, malarz obrazów pędzlem i na papierze, voxel ASCII; ok. 40 MB z gitem i krojami stylów;
podawany stronom pod /_lib/silnikjava/, zmienne SILNIKJAVA, MALARZ, VOXEL).

Zasady (8 GB RAM, bez dubli):
- przeglądarka: Chromium/Chrome z instalacji (PLAYWRIGHT_BROWSERS_PATH / CHROME_PATH), nic nie pobieramy; wersja
  playwright (Node i Python) przypięta do tej przeglądarki (PW_VERSION),
- pakiety npm i Python raz do JARVO_NARZEDZIA (przeżywają restart), a nie w każdym projekcie,
- biblioteki z repo (lemo-opuscar, video-shotcraft, player Lottie) przypięte do commitów z vendor/skills.lock.yaml
  (bez samoczynnych aktualizacji; nowy commit w repo Jarva → `instaluj` przenosi istniejący klon na niego);
  video-shotcraft z indeksem kart galerii, bez jej filmów, edytora workbench i eksportu JianYing;
  mg-styles-15 bez filmów (okładki zostają), strony pokazowej, zdjęć bez opisanego źródła i modeli do Blendera,
  z krojami wzorów z google/fonts (OFL, Apache-2.0; chińskie spoza google/fonts zastępuje Noto Sans SC);
  huashu-art-motion bez assets/ (filmy pokazowe, plansze, rysunki postaci autora) i danych kresek kroju AR PL (Arphic);
  silnikjava bez obrazków dokumentacji, nagrań głosów przykładów i tools/ (render, lint i audyt robią skrypty Jarva),
  z krojami stylów z google/fonts i scipy dla voxel ASCII;
  HDRI do stylów 3D lemo (~12 MB) zawsze; ciężkie assety lemo (głos Kokoro ~340 MB, sample ~1,4 GB) tylko
  z JARVO_EXTRAS „lemo”; mgaudio w `wszystko` tylko z JARVO_EXTRAS „mgaudio” (osobno: `instaluj mgaudio`), earshot tylko
  z JARVO_EXTRAS „earshot” (osobno: `instaluj earshot`).
- Linux, macOS i Windows: venv w bin/ albo Scripts\, programy .cmd (npm) przez PATH, node_modules projektu jako
  dowiązanie (na Windows junction), `env` na Windows wypisuje ścieżki dla Git Bash; `uruchom` działa wszędzie.
"##;

pub const WINDOWS: bool = cfg!(windows);

pub static ROOT: LazyLock<PathBuf> = LazyLock::new(|| {
    let surowa = match std::env::var_os("JARVO_NARZEDZIA").filter(|v| !v.is_empty()) {
        Some(v) => PathBuf::from(v),
        None => {
            let dom = system::dom().unwrap_or_else(|_| PathBuf::from(""));
            zlacz_wiele(&dom, &[".cache", "jarvo-narzedzia"])
        }
    };
    system::pathlib(surowa.as_os_str())
});
pub static NODE: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "node"));
pub static VENV: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "venv"));
pub const PW_VERSION: &str = "1.63.0";

pub static LEMO: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "lemo-opuscar"));
pub const LEMO_REPO: &str = "https://github.com/lemomo-ai/lemo-opuscar.git";
pub const LEMO_REV: &str = "b65efe6ea393fdc71212898ea4c57c754cfefa46";
pub const LEMO_POMIN: &[&str] = &[
    "/styles/*/demo/",
    "/styleboard/",
    "/docs/frames/",
    "/docs/cover.jpg",
    "/docs/opuscar98.jpg",
    "/styles/*/poster.jpg",
];
pub static LEMO_DODANE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/styles/[^/*]+/(demo/|poster\.jpg)").expect("regex LEMO_DODANE"));
pub const LEMO_POZIOMY: &[(&str, &str)] = &[
    ("core", "requirements.txt"),
    ("music", "requirements-music.txt"),
    ("voice", "requirements-voice.txt"),
];

pub static SHOTCRAFT: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "video-shotcraft"));
pub const SHOTCRAFT_REPO: &str = "https://github.com/Vincentwei1021/video-shotcraft.git";
pub const SHOTCRAFT_REV: &str = "e2d8928c57ef84701f9b0119ca4a1c28a62050c1";
pub const SHOTCRAFT_POMIN: &[&str] = &[
    "/gallery/media/",
    "/gallery/og-image.jpg",
    "/workbench/",
    "/jianying-export/",
];

pub static MGSTYLES: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "mg-styles-15"));
pub const MGSTYLES_REPO: &str = "https://github.com/Vincentwei1021/mg-styles-15.git";
pub const MGSTYLES_REV: &str = "49052d80bfaf9fa8412cc9710530e5e95a3b8d8c";
pub const MGSTYLES_POMIN: &[&str] = &[
    "/videos/*.mp4",
    "/docs/",
    "/site/",
    "/index.html",
    "/.nojekyll",
    "/demos/18-hanazi/assets/",
    "/demos/06-collage/assets/",
    "/demos/04-3d-render/assets/",
    "/demos/19-paperclip/assets/stickers/",
    "/lib/audio/samples/",
];
pub const MG_LIBS: &[&str] = &[
    "d3@7.9.0",
    "opentype.js@2.0.0",
    "simplex-noise@4.0.3",
    "topojson-client@3.1.0",
];

pub static MGAUDIO_VENV: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "venv-mgaudio"));
pub const MGAUDIO_PY: &[&str] = &[
    "numpy==2.4.6",
    "scipy==1.16.3",
    "soundfile==0.14.0",
    "numba==0.66.0",
    "pedalboard==0.9.25",
    "pyloudnorm==0.2.0",
];

pub static EARSHOT: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "earshot"));
pub const EARSHOT_REPO: &str = "https://github.com/Leonxlnx/earshot.git";
pub const EARSHOT_REV: &str = "7a7f7c5c70d4a763a1eca4b3666af7c77e313f97";
pub const EARSHOT_POMIN: &[&str] = &[
    "/docs/",
    "/tests/",
    "/eval/",
    "/skills/",
    "/commands/",
    "/.claude-plugin/",
    "/.github/",
];
pub static EARSHOT_VENV: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "venv-earshot"));
pub const EARSHOT_PY: &[&str] = &[
    "numpy==2.4.6",
    "scipy==1.16.3",
    "soundfile==0.14.0",
    "numba==0.66.0",
    "soxr==1.2.0",
];
pub const MG_SAMPLE: &str = "/lib/audio/samples/";
pub static MG_DODANE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"/lib/audio/samples/").expect("regex MG_DODANE"));

pub static HUASHU: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "huashu-art-motion"));
pub const HUASHU_REPO: &str = "https://github.com/alchaincyf/huashu-art-motion.git";
pub const HUASHU_REV: &str = "26dba25b2b495c2138848c29a2c90df356a20325";
pub const HUASHU_POMIN: &[&str] = &[
    "/assets/",
    "/scripts/engine/reference_films/spacex/spacex_wb/assets/strokes.js",
];

pub static SILNIKJAVA: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "silnikjava"));
pub const SILNIKJAVA_REPO: &str = "https://github.com/jarojarojaro-jaro/silnikjava.git";
pub const SILNIKJAVA_REV: &str = "f63c0947d5ca055a039183e5fe53f3a75b7eab35";
pub const SILNIKJAVA_POMIN: &[&str] = &[
    "/docs/img/",
    "/examples/voice/*/*.ogg",
    "/tools/",
    "/.claude/skills/malarz/film.mjs",
];
pub static MALARZ: LazyLock<PathBuf> = LazyLock::new(|| {
    zlacz_wiele(
        &zlacz_wiele(SILNIKJAVA.as_path(), &[".claude", "skills"]),
        &["malarz"],
    )
});
pub static VOXEL: LazyLock<PathBuf> = LazyLock::new(|| {
    zlacz_wiele(
        &zlacz_wiele(SILNIKJAVA.as_path(), &[".claude", "skills"]),
        &["voxel-ascii"],
    )
});
pub const SILNIKJAVA_KROJE: &str = "kroje";
pub const VOXEL_PY: &[&str] = &["scipy==1.16.3"];

pub static LOTTIE: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "lottie-player"));
pub const LOTTIE_REPO: &str = "https://github.com/diffusionstudio/lottie.git";
pub const LOTTIE_REV: &str = "3c72912fad543897f90045ed4d355813837927fc";

pub const REMOTION_VERSION: &str = "4.0.529";
pub static REMOTION_PKGS: LazyLock<Vec<String>> = LazyLock::new(|| {
    vec![
        format!("remotion@{REMOTION_VERSION}"),
        format!("@remotion/cli@{REMOTION_VERSION}"),
        "react@19.2.3".to_owned(),
        "react-dom@19.2.3".to_owned(),
    ]
});
pub const PUPPETEER: &str = "puppeteer@24.43.1";
pub const HTML_LIBS: &[&str] = &["three@0.187.0", "gsap@3.15.0", "p5@2.3.4"];

pub static JARVO_JS: LazyLock<PathBuf> = LazyLock::new(|| zlacz(ROOT.as_path(), "jarvo-js"));
pub const JARVO_JS_PLIKI: &[&str] = &[
    "ruch.js",
    "kreska.js",
    "morph.js",
    "crt.js",
    "plotno.js",
    "piksel.js",
    "os_czasu.js",
    "strona.js",
    "ujecia.js",
    "tokeny.js",
    "huashu_pl.js",
];
pub const PY_BASE: &[&str] = &["numpy", "pillow"];
pub static PY_HTML: LazyLock<Vec<String>> = LazyLock::new(|| {
    vec![
        format!("playwright=={PW_VERSION}"),
        "imageio".to_owned(),
    ]
});
pub const PY_MODULES: &[(&str, &str)] = &[
    ("pillow", "PIL"),
    ("kokoro-onnx", "kokoro_onnx"),
    ("faster-whisper", "faster_whisper"),
];
pub const NO_DOWNLOAD: &[(&str, &str)] = &[
    ("PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD", "1"),
    ("PUPPETEER_SKIP_DOWNLOAD", "1"),
];

pub static CHROME_WRAPPER: LazyLock<PathBuf> =
    LazyLock::new(|| zlacz_wiele(ROOT.as_path(), &["bin", "chrome-no-sandbox"]));
pub const CHROME_WRAPPER_SH: &str = "#!/bin/sh\n# Chromium z obrazu Hermesa z --no-sandbox (narzedzia.py env ustawia JARVO_CHROME_REAL)\nexec \"${JARVO_CHROME_REAL:?brak JARVO_CHROME_REAL: najpierw eval narzedzia.py env html}\" --no-sandbox \"$@\"\n";

#[cfg(target_os = "macos")]
pub const SHELL_LAYOUTS: &[(&str, &str)] = &[
    ("chrome-headless-shell-mac-arm64", "chrome-headless-shell"),
    ("chrome-headless-shell-mac-x64", "chrome-headless-shell"),
    ("chrome-mac", "headless_shell"),
];
#[cfg(windows)]
pub const SHELL_LAYOUTS: &[(&str, &str)] = &[
    ("chrome-headless-shell-win64", "chrome-headless-shell.exe"),
    ("chrome-win", "headless_shell.exe"),
];
#[cfg(not(any(target_os = "macos", windows)))]
pub const SHELL_LAYOUTS: &[(&str, &str)] = &[
    ("chrome-headless-shell-linux64", "chrome-headless-shell"),
    ("chrome-linux", "headless_shell"),
];

pub const ZNAKI_CMD: &[char] = &['&', '|', '<', '>', '^', '%', '!', '"', '\r', '\n'];

pub static ANIMACJA_SKILL: LazyLock<PathBuf> = LazyLock::new(|| {
    let baza = match std::env::var_os("HERMES_HOME") {
        Some(v) => system::pathlib(v.as_os_str()),
        None => system::dom().unwrap_or_else(|_| PathBuf::from("")),
    };
    zlacz_wiele(&baza, &["skills", "video", "claude-animation"])
});

pub const TOOLS: &[&str] = &[
    "motion",
    "lemo",
    "anidoodle",
    "animacja",
    "remotion",
    "shotcraft",
    "html",
    "lottie",
    "mg",
    "mgaudio",
    "earshot",
    "huashu",
    "silnikjava",
];

pub const POLSKIE: &str = "ąćęłńóśźżĄĆĘŁŃÓŚŹŻ";
pub const GOOGLE_FONTS_REPO: &str = "https://github.com/google/fonts.git";
pub const MG_CJK: &str = "assets/fonts/cjk/notosanssc/NotoSansSC-VF.ttf";
pub const MG_BEZ_POBIERANIA: &[&str] = &["notoserifsc"];

pub static _ODWROC_BITY: LazyLock<[u8; 256]> = LazyLock::new(|| {
    let mut tablica = [0u8; 256];
    for (i, miejsce) in tablica.iter_mut().enumerate() {
        *miejsce = (i as u8).reverse_bits();
    }
    tablica
});

// Parametry skryptu zapamiętane przez `uruchom` (odpowiednik `sys.argv[1:]` dla `od_nowa`).
static ARGV_BEZ_PROGRAMU: LazyLock<Mutex<Vec<OsString>>> = LazyLock::new(|| Mutex::new(Vec::new()));

fn wypisz_linie(tekst: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn zapisz_tekst(cel: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    let tresc = if WINDOWS {
        tekst.replace('\n', "\r\n")
    } else {
        tekst.to_owned()
    };
    fs::write(cel, tresc.as_bytes()).map_err(|e| Blad::systemu(e, cel).into())
}

fn zapisz_tekst_bez_konwersji(cel: &Path, tekst: &str) -> Result<(), BladSkryptu> {
    fs::write(cel, tekst.as_bytes()).map_err(|e| Blad::systemu(e, cel).into())
}

fn zapisz_bajty(cel: &Path, dane: &[u8]) -> Result<(), BladSkryptu> {
    fs::write(cel, dane).map_err(|e| Blad::systemu(e, cel).into())
}

fn czytaj_tekst(p: &Path) -> Result<String, BladSkryptu> {
    Ok(przenosne::czytaj_tekst(p, Kodowanie::Utf8, 10)?)
}

fn czytaj_tekst_lossy(p: &Path) -> Result<String, BladSkryptu> {
    let dane = fs::read(p).map_err(|e| Blad::systemu(e, p))?;
    let tekst = String::from_utf8_lossy(&dane);
    Ok(przenosne::nowe_linie(&tekst).into_owned())
}

fn dekoduj_utf8_scisle(bajty: &[u8]) -> Result<String, BladSkryptu> {
    match std::str::from_utf8(bajty) {
        Ok(tekst) => Ok(tekst.to_owned()),
        Err(blad) => Err(Blad::utf8(bajty, blad).into()),
    }
}

fn lista(args: &[&str]) -> Vec<String> {
    args.iter().map(|s| (*s).to_owned()).collect()
}

fn git_cmd(dest: &Path, args: &[&str]) -> Vec<String> {
    let mut wynik = vec!["git".to_owned(), "-C".to_owned(), tekst_sciezki(dest)];
    wynik.extend(args.iter().map(|s| (*s).to_owned()));
    wynik
}

fn zmienna_niepusta(nazwa: &str) -> Option<String> {
    std::env::var_os(nazwa)
        .map(|v| v.to_string_lossy().into_owned())
        .filter(|v| !v.is_empty())
}

fn uruchom_przechwyc(cmd: &[String]) -> Result<Output, BladSkryptu> {
    let pierwszy = cmd
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    Command::new(pierwszy.as_str())
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(pierwszy.as_str()))))
}

fn blad_wywolania(cmd: &[String], kod: i32) -> BladSkryptu {
    let lista_arg = cmd
        .iter()
        .map(|s| system::repr_napisu(s))
        .collect::<Vec<_>>()
        .join(", ");
    let tekst = if kod < 0 {
        let numer = -kod;
        let nazwa = match numer {
            1 => Some("SIGHUP"),
            2 => Some("SIGINT"),
            3 => Some("SIGQUIT"),
            6 => Some("SIGABRT"),
            9 => Some("SIGKILL"),
            11 => Some("SIGSEGV"),
            13 => Some("SIGPIPE"),
            14 => Some("SIGALRM"),
            15 => Some("SIGTERM"),
            _ => None,
        };
        match nazwa {
            Some(nazwa) => format!("Command '[{lista_arg}]' died with <Signals.{nazwa}: {numer}>."),
            None => format!("Command '[{lista_arg}]' died with {numer}."),
        }
    } else {
        format!("Command '[{lista_arg}]' returned non-zero exit status {kod}.")
    };
    traceback("subprocess.CalledProcessError", tekst)
}

fn zrealizuj(p: &Path) -> PathBuf {
    match system::realpath(p.as_os_str()) {
        Ok(real) => system::pathlib(real.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

/// Katalog skryptów profilu `jarvo-wideo` (odpowiednik `Path(__file__).resolve().parent`).
fn katalog_skryptow_wideo() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        let p = zlacz_wiele(&PathBuf::from(repo), &["profiles", "jarvo-wideo", "scripts"]);
        if p.is_dir() {
            return zrealizuj(&p);
        }
    }
    if let Ok(cwd) = std::env::current_dir() {
        for korzen in cwd.ancestors() {
            let p = zlacz_wiele(korzen, &["profiles", "jarvo-wideo", "scripts"]);
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    if let Ok(exe) = std::env::current_exe() {
        for korzen in exe.ancestors().skip(1) {
            let p = zlacz_wiele(korzen, &["profiles", "jarvo-wideo", "scripts"]);
            if p.is_dir() {
                return zrealizuj(&p);
            }
        }
    }
    zrealizuj(Path::new("profiles/jarvo-wideo/scripts"))
}

fn klucz_sciezki(p: &Path) -> Vec<String> {
    let p = system::pathlib(p.as_os_str());
    p.components()
        .map(|c| {
            let s = c.as_os_str().to_string_lossy().into_owned();
            if WINDOWS {
                s.to_lowercase()
            } else {
                s
            }
        })
        .collect()
}

fn pasuje_koncowka(nazwa: &str, koncowka: &str) -> bool {
    if WINDOWS {
        nazwa.to_lowercase().ends_with(&koncowka.to_lowercase())
    } else {
        nazwa.ends_with(koncowka)
    }
}

fn pasuje_prefiks(nazwa: &str, prefiks: &str) -> bool {
    if WINDOWS {
        nazwa.to_lowercase().starts_with(&prefiks.to_lowercase())
    } else {
        nazwa.starts_with(prefiks)
    }
}

fn glob_ma_koncowke(katalog: &Path, koncowka: &str) -> bool {
    let Ok(odczyt) = fs::read_dir(katalog) else {
        return false;
    };
    for wpis in odczyt.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if pasuje_koncowka(&nazwa, koncowka) {
            return true;
        }
    }
    false
}

fn glob_prefix_istnieje(katalog: &Path, prefiks: &str) -> bool {
    let Ok(odczyt) = fs::read_dir(katalog) else {
        return false;
    };
    for wpis in odczyt.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if pasuje_prefiks(&nazwa, prefiks) {
            return true;
        }
    }
    false
}

fn nazwy_txt(katalog: &Path) -> HashSet<String> {
    let mut wynik = HashSet::new();
    let Ok(odczyt) = fs::read_dir(katalog) else {
        return wynik;
    };
    for wpis in odczyt.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if pasuje_koncowka(&nazwa, ".txt") {
            wynik.insert(nazwa.to_lowercase());
        }
    }
    wynik
}

fn zbierz_dzieci(katalog: &Path, wynik: &mut Vec<PathBuf>) {
    let Ok(odczyt) = fs::read_dir(katalog) else {
        return;
    };
    for wpis in odczyt.flatten() {
        let p = system::pathlib(wpis.path().as_os_str());
        wynik.push(p.clone());
        let katalog_ok = wpis.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if katalog_ok {
            zbierz_dzieci(&p, wynik);
        }
    }
}

fn glob_demos(demos: &Path) -> Vec<PathBuf> {
    let mut wynik = Vec::new();
    let Ok(odczyt) = fs::read_dir(demos) else {
        return wynik;
    };
    for wpis in odczyt.flatten() {
        let katalog_ok = wpis.file_type().map(|t| t.is_dir()).unwrap_or(false);
        if !katalog_ok {
            continue;
        }
        let pierwszy = system::pathlib(wpis.path().as_os_str());
        zbierz_dzieci(&pierwszy, &mut wynik);
    }
    wynik
}

fn jest_symlinkiem(p: &Path) -> bool {
    fs::symlink_metadata(p)
        .map(|m| m.file_type().is_symlink())
        .unwrap_or(false)
}

#[cfg(unix)]
fn relpath_posix(path: &Path, start: &Path) -> Result<String, BladSkryptu> {
    let pa = system::abspath(path.as_os_str()).map_err(Blad::bez_sciezki)?;
    let sa = system::abspath(start.as_os_str()).map_err(Blad::bez_sciezki)?;
    let ps = pa.to_string_lossy();
    let ss = sa.to_string_lossy();
    if ps == ss {
        return Ok(".".to_owned());
    }
    let p_czesci: Vec<&str> = ps.split('/').filter(|c| !c.is_empty()).collect();
    let s_czesci: Vec<&str> = ss.split('/').filter(|c| !c.is_empty()).collect();
    let mut i = 0;
    while i < p_czesci.len() && i < s_czesci.len() && p_czesci[i] == s_czesci[i] {
        i += 1;
    }
    let mut wynik: Vec<&str> = Vec::new();
    for _ in i..s_czesci.len() {
        wynik.push("..");
    }
    wynik.extend_from_slice(&p_czesci[i..]);
    if wynik.is_empty() {
        Ok(".".to_owned())
    } else {
        Ok(wynik.join("/"))
    }
}

pub fn browsers_path() -> String {
    std::env::var_os("PLAYWRIGHT_BROWSERS_PATH")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default()
}

pub fn venv_bin(venv: &Path) -> PathBuf {
    zlacz(venv, if WINDOWS { "Scripts" } else { "bin" })
}

pub fn venv_python(venv: &Path) -> PathBuf {
    zlacz(&venv_bin(venv), if WINDOWS { "python.exe" } else { "python" })
}

pub fn site_packages(venv: &Path) -> Vec<PathBuf> {
    if WINDOWS {
        return vec![zlacz(&zlacz(venv, "Lib"), "site-packages")];
    }
    let lib = zlacz(venv, "lib");
    let mut wynik = Vec::new();
    let Ok(odczyt) = fs::read_dir(&lib) else {
        return wynik;
    };
    for wpis in odczyt.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !pasuje_prefiks(&nazwa, "python3") {
            continue;
        }
        let kandydat = zlacz(&system::pathlib(wpis.path().as_os_str()), "site-packages");
        if kandydat.exists() {
            wynik.push(kandydat);
        }
    }
    wynik.sort_by(|a, b| klucz_sciezki(a).cmp(&klucz_sciezki(b)));
    wynik
}

pub fn bash() -> Option<String> {
    if !WINDOWS {
        return system::ktory(OsStr::new("bash"), None).map(|p| p.to_string_lossy().into_owned());
    }
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(git) = system::ktory(OsStr::new("git"), None) {
        let git_path = system::pathlib(git.as_os_str());
        let resolved = match system::realpath(git_path.as_os_str()) {
            Ok(real) => system::pathlib(real.as_os_str()),
            Err(_) => git_path,
        };
        let mut biezacy = resolved.parent().map(Path::to_path_buf);
        for _ in 0..3 {
            let Some(przodek) = biezacy else { break };
            kandydaci.push(zlacz(&zlacz(&przodek, "bin"), "bash.exe"));
            kandydaci.push(zlacz_wiele(&przodek, &["usr", "bin", "bash.exe"]));
            biezacy = przodek.parent().map(Path::to_path_buf);
        }
    }
    for (zmienna, podkatalog) in [
        ("ProgramFiles", "Git"),
        ("ProgramW6432", "Git"),
        ("LOCALAPPDATA", "Programs/Git"),
    ] {
        if let Some(v) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let p = system::pathlib(v.as_os_str());
            let baza = zlacz(&p, podkatalog);
            kandydaci.push(zlacz_wiele(&baza, &["bin", "bash.exe"]));
        }
    }
    for k in kandydaci {
        let tekst = tekst_sciezki(&k);
        if fs::metadata(&k).map(|m| m.is_file()).unwrap_or(false)
            && !tekst.to_lowercase().contains("system32")
        {
            return Some(tekst);
        }
    }
    None
}

pub fn sh() -> Result<String, BladSkryptu> {
    if !WINDOWS {
        return Ok("sh".to_owned());
    }
    match bash() {
        Some(b) => Ok(b),
        None => Err(BladSkryptu::SystemExit(
            "brak Git Bash: skrypty .sh bibliotek (np. fetch.sh lemo) potrzebują go na Windows".to_owned(),
        )),
    }
}

pub fn bez_wsadu(argv: &[String]) -> Result<&[String], BladSkryptu> {
    if WINDOWS {
        if let Some(pierwszy) = argv.first() {
            let maly = pierwszy.to_lowercase();
            if maly.ends_with(".cmd") || maly.ends_with(".bat") {
                let zle = argv[1..]
                    .iter()
                    .find(|a| a.chars().any(|z| ZNAKI_CMD.contains(&z)));
                if let Some(zle) = zle {
                    let nazwa = nazwa_path(&system::pathlib(Path::new(pierwszy.as_str()).as_os_str()));
                    let skrot: String = zle.chars().take(60).collect();
                    return Err(BladSkryptu::SystemExit(format!(
                        "✗ {nazwa} to plik wsadowy cmd.exe, a argument {} ma znaki, które cmd.exe wykonałby jako polecenie (& | < > ^ % ! \"). Podaj go bez nich (np. w pliku).",
                        system::repr_napisu(&skrot)
                    )));
                }
            }
        }
    }
    Ok(argv)
}

pub fn program(nazwa: &str, path: Option<&str>) -> Result<String, BladSkryptu> {
    if !WINDOWS || !system::dirname(OsStr::new(nazwa)).is_empty() {
        return Ok(nazwa.to_owned());
    }
    let maly = nazwa.to_lowercase();
    if matches!(maly.as_str(), "bash" | "bash.exe" | "sh" | "sh.exe") {
        return sh();
    }
    match system::ktory(OsStr::new(nazwa), path.map(|p| OsStr::new(p))) {
        Some(p) => Ok(p.to_string_lossy().into_owned()),
        None => Ok(nazwa.to_owned()),
    }
}

pub fn _build_no(d: &Path) -> i128 {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"-(\d+)(?:\n)?\z").expect("regex numeru buildu"));
    let nazwa = nazwa_path(d);
    let Some(caps) = RE.captures(&nazwa) else {
        return -1;
    };
    let cyfry = caps.get(1).map(|m| m.as_str()).unwrap_or("");
    let mut wartosc: i128 = 0;
    for z in cyfry.chars() {
        let cyfra = wartosc_cyfry(z).unwrap_or(0) as i128;
        wartosc = wartosc.saturating_mul(10).saturating_add(cyfra);
    }
    wartosc
}

pub fn przegladarka() -> Option<String> {
    let p = std::env::var_os("CHROME_PATH")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    if !p.is_empty() {
        let sciezka = system::pathlib(OsStr::new(p.as_str()));
        if fs::metadata(&sciezka).map(|m| m.is_file()).unwrap_or(false) {
            return Some(p);
        }
    }
    let bp = browsers_path();
    let base = system::pathlib(OsStr::new(bp.as_str()));
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Ok(odczyt) = fs::read_dir(&base) {
        for wpis in odczyt.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if pasuje_prefiks(&nazwa, "chromium_headless_shell-") {
                kandydaci.push(zlacz(&base, nazwa.as_str()));
            }
        }
    }
    kandydaci.sort_by(|a, b| _build_no(b.as_path()).cmp(&_build_no(a.as_path())));
    for d in &kandydaci {
        for &(sub, exe) in SHELL_LAYOUTS {
            let sciezka = zlacz(&zlacz(d.as_path(), sub), exe);
            if sciezka.exists() {
                return Some(tekst_sciezki(&sciezka));
            }
        }
    }
    None
}

pub fn wymagaj_przegladarki() -> Result<String, BladSkryptu> {
    match przegladarka() {
        Some(p) => Ok(p),
        None => Err(BladSkryptu::SystemExit(
            zmienna_niepusta("JARVO_CHROME_BRAK").unwrap_or_else(|| {
                "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.".to_owned()
            }),
        )),
    }
}

pub fn dodatek(nazwa: &str) -> bool {
    let s = std::env::var_os("JARVO_EXTRAS")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default()
        .replace(',', " ");
    system::py_split(&s).any(|czesc| czesc == nazwa)
}

pub fn full_extras() -> bool {
    dodatek("lemo")
}

pub fn run(
    cmd: &[String],
    cwd: Option<&Path>,
    env: Option<&[(&str, &str)]>,
) -> Result<(), BladSkryptu> {
    wypisz_linie(&format!("▶ {}", cmd.join(" ")));
    let pierwszy = cmd
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let program0 = program(pierwszy, None)?;
    let mut pelne = vec![program0];
    pelne.extend(cmd[1..].iter().cloned());
    let argumenty = bez_wsadu(&pelne)?;
    let mut c = Command::new(argumenty[0].as_str());
    c.args(&argumenty[1..]);
    if let Some(katalog) = cwd {
        c.current_dir(katalog);
    }
    if let Some(pary) = env {
        for &(k, v) in pary {
            c.env(k, v);
        }
    }
    let status = c
        .status()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(argumenty[0].as_str()))))?;
    let kod = proces::kod(status);
    if kod != 0 {
        return Err(blad_wywolania(argumenty, kod));
    }
    Ok(())
}

pub fn py() -> String {
    tekst_sciezki(&venv_python(VENV.as_path()))
}

fn sys_executable() -> String {
    // W Ruście nie ma `sys.executable`; w instalacji i porównaniu daje go JARVO_HERMES_PYTHON,
    // a bez niego bierzemy python3 (POSIX) albo python (Windows).
    if let Some(py) = zmienna_niepusta("JARVO_HERMES_PYTHON") {
        return py;
    }
    let nazwa = if WINDOWS { "python" } else { "python3" };
    system::ktory(OsStr::new(nazwa), None)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or_else(|| nazwa.to_owned())
}

pub fn od_nowa<P: AsRef<Path>>(python: P, skrypt: &str) -> Result<(), BladSkryptu> {
    let python: &Path = python.as_ref();
    let python_s = tekst_sciezki(python);
    let skrypt_s = tekst_sciezki(&zrealizuj(Path::new(skrypt)));
    let mut argv: Vec<OsString> = vec![
        OsString::from(python_s.as_str()),
        OsString::from(skrypt_s.as_str()),
    ];
    let dodatkowe = ARGV_BEZ_PROGRAMU
        .lock()
        .map(|g| (*g).clone())
        .unwrap_or_default();
    argv.extend(dodatkowe);

    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        let mut cmd = Command::new(&argv[0]);
        cmd.args(&argv[1..]);
        let blad = cmd.exec();
        Err(Blad::systemu(blad, Path::new(python_s.as_str())).into())
    }
    #[cfg(windows)]
    {
        let _ = io::stdout().flush();
        let _ = io::stderr().flush();
        let status = Command::new(&argv[0])
            .args(&argv[1..])
            .status()
            .map_err(|e| Blad::systemu(e, Path::new(python_s.as_str())))?;
        Err(BladSkryptu::SystemExitKod(proces::kod(status)))
    }
    #[cfg(not(any(unix, windows)))]
    {
        let _ = (&argv, python_s);
        Err(BladSkryptu::SystemExit(
            "od_nowa: brak execv na tym systemie".to_owned(),
        ))
    }
}

pub fn wymagaj_playwright(
    _skrypt: &str,
    _flaga: &str,
    _komunikat: &str,
    _dopisek: &str,
) -> Result<(), BladSkryptu> {
    // W Ruście nie importujemy Pythona: realnym warunkiem jest obecność przeglądarki (ten sam komunikat instalacji).
    wymagaj_przegladarki().map(|_| ())
}

pub fn wymagaj_modulow(_skrypt: &str, _flaga: &str, _moduly: &[&str]) -> bool {
    // Obliczenia są natywne, więc numpy/PIL nie są tu potrzebne.
    false
}

pub fn py_name(spec: &str) -> String {
    static RE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"[=<>!~\[]").expect("regex specyfikacji pip"));
    let pierwsza = RE.split(spec).next().unwrap_or("");
    system::py_strip(pierwsza).to_owned()
}

pub fn py_module(spec: &str) -> String {
    let name = py_name(spec);
    match name.as_str() {
        "pillow" => "PIL".to_owned(),
        "kokoro-onnx" => "kokoro_onnx".to_owned(),
        "faster-whisper" => "faster_whisper".to_owned(),
        _ => name.replace('-', "_"),
    }
}

pub fn uv_exempt<S: AsRef<str>>(pkgs: &[S]) -> Vec<String> {
    let mut out = Vec::new();
    for p in pkgs {
        let spec: &str = p.as_ref();
        if spec.contains("==") {
            out.push("--exclude-newer-package".to_owned());
            out.push(format!("{}=false", py_name(spec)));
        }
    }
    out
}

pub fn pip_install<S: AsRef<str>>(python: &str, pkgs: &[S]) -> Result<(), BladSkryptu> {
    if system::ktory(OsStr::new("uv"), None).is_some() {
        let mut cmd = vec![
            "uv".to_owned(),
            "pip".to_owned(),
            "install".to_owned(),
            "--quiet".to_owned(),
            "--python".to_owned(),
            python.to_owned(),
        ];
        cmd.extend(uv_exempt(pkgs));
        cmd.extend(pkgs.iter().map(|p| {
            let spec: &str = p.as_ref();
            spec.to_owned()
        }));
        run(&cmd, None, None)
    } else {
        let mut cmd = vec![
            python.to_owned(),
            "-m".to_owned(),
            "pip".to_owned(),
            "install".to_owned(),
            "--quiet".to_owned(),
        ];
        cmd.extend(pkgs.iter().map(|p| {
            let spec: &str = p.as_ref();
            spec.to_owned()
        }));
        run(&cmd, None, None)
    }
}

pub fn py_ma(python: &Path, spec: &str) -> Result<bool, BladSkryptu> {
    let python_s = tekst_sciezki(python);
    if let Some((_, wersja)) = spec.split_once("==") {
        let kod = format!(
            "import importlib.metadata as m; print(m.version({}))",
            system::repr_napisu(&py_name(spec))
        );
        let out = Command::new(python_s.as_str())
            .arg("-c")
            .arg(&kod)
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(python_s.as_str()))))?;
        if proces::kod(out.status) != 0 {
            return Ok(false);
        }
        let stdout = proces::tekst(&out.stdout);
        Ok(system::py_strip(&stdout) == wersja)
    } else {
        let kod = format!("import {}", py_module(spec));
        let out = Command::new(python_s.as_str())
            .arg("-c")
            .arg(&kod)
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(python_s.as_str()))))?;
        Ok(proces::kod(out.status) == 0)
    }
}

pub fn ensure_venv<S: AsRef<str>>(pkgs: &[S], venv: Option<&Path>) -> Result<(), BladSkryptu> {
    let venv = venv.unwrap_or(VENV.as_path());
    let python = venv_python(venv);
    if !python.exists() {
        let venv_s = tekst_sciezki(venv);
        if system::ktory(OsStr::new("uv"), None).is_some() {
            run(
                &lista(&["uv", "venv", "--quiet", "--python", "3.12", venv_s.as_str()]),
                None,
                None,
            )?;
        } else {
            let py_s = sys_executable();
            run(
                &vec![
                    py_s,
                    "-m".to_owned(),
                    "venv".to_owned(),
                    venv_s,
                ],
                None,
                None,
            )?;
        }
    }
    let mut missing: Vec<String> = Vec::new();
    for p in pkgs {
        let spec: &str = p.as_ref();
        if !py_ma(&python, spec)? {
            missing.push(spec.to_owned());
        }
    }
    if !missing.is_empty() {
        pip_install(&tekst_sciezki(&python), &missing)?;
    }
    Ok(())
}

pub fn npm_name(spec: &str) -> String {
    let scoped = spec.starts_with('@');
    let body = if scoped { &spec[1..] } else { spec };
    let head = body.split_once('@').map(|(h, _)| h).unwrap_or(body);
    if scoped {
        format!("@{head}")
    } else {
        head.to_owned()
    }
}

pub fn npm_installed(spec: &str, node_modules: &Path) -> Result<bool, BladSkryptu> {
    let name = npm_name(spec);
    let meta = zlacz(&zlacz(node_modules, name.as_str()), "package.json");
    if !meta.exists() {
        return Ok(false);
    }
    let len_name = name.chars().count();
    let len_spec = spec.chars().count();
    let want: String = if len_spec > len_name {
        spec.chars().skip(len_name + 1).collect()
    } else {
        String::new()
    };
    static RE_WERSJA: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\A\d+\.\d+\.\d+\z").expect("regex wersji npm"));
    if !RE_WERSJA.is_match(&want) {
        return Ok(true);
    }
    let tekst = match czytaj_tekst(&meta) {
        Ok(t) => t,
        Err(_) => return Ok(false),
    };
    let wartosc = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    match wartosc {
        Value::Object(mapa) => Ok(matches!(
            mapa.get("version"),
            Some(Value::String(v)) if v == &want
        )),
        inne => Err(traceback(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_pythona(&inne)),
        )),
    }
}

pub fn ensure_node<S: AsRef<str>>(pkgs: &[S]) -> Result<(), BladSkryptu> {
    fs::create_dir_all(NODE.as_path()).map_err(|e| Blad::systemu(e, NODE.as_path()))?;
    let package = zlacz(NODE.as_path(), "package.json");
    if !package.exists() {
        zapisz_tekst(&package, "{\"private\": true}\n")?;
    }
    let nm = zlacz(NODE.as_path(), "node_modules");
    let mut missing: Vec<String> = Vec::new();
    for p in pkgs {
        let spec: &str = p.as_ref();
        if !npm_installed(spec, &nm)? {
            missing.push(spec.to_owned());
        }
    }
    if !missing.is_empty() {
        let mut cmd = lista(&["npm", "install", "--no-audit", "--no-fund", "--silent"]);
        cmd.extend(missing);
        run(&cmd, Some(NODE.as_path()), Some(NO_DOWNLOAD))?;
    }
    Ok(())
}

pub fn git_head(dest: &Path) -> Result<String, BladSkryptu> {
    let out = uruchom_przechwyc(&git_cmd(dest, &["rev-parse", "HEAD"]))?;
    let tekst = proces::tekst(&out.stdout);
    Ok(system::py_strip(&tekst).to_owned())
}

pub fn git_sparse(dest: &Path) -> Result<String, BladSkryptu> {
    let out = uruchom_przechwyc(&git_cmd(dest, &["sparse-checkout", "list"]))?;
    Ok(proces::tekst(&out.stdout))
}

fn pelne_dopasowanie(re: &Regex, tekst: &str) -> bool {
    re.find_iter(tekst)
        .any(|m| m.start() == 0 && m.end() == tekst.len())
}

pub fn clone_pinned<S: AsRef<str>>(
    repo: &str,
    rev: &str,
    dest: &Path,
    exclude: &[S],
    keep: Option<&Regex>,
) -> Result<(), BladSkryptu> {
    let git_dir = zlacz(dest, ".git");
    if git_dir.exists() {
        if git_head(dest)? != rev {
            run(
                &git_cmd(
                    dest,
                    &["fetch", "--quiet", "--filter=blob:none", "origin", rev],
                ),
                None,
                None,
            )?;
        }
    } else {
        let rodzic = rodzic_pathlib(dest);
        fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
        let dest_s = tekst_sciezki(dest);
        run(
            &lista(&[
                "git",
                "clone",
                "--quiet",
                "--filter=blob:none",
                "--sparse",
                "--no-checkout",
                repo,
                dest_s.as_str(),
            ]),
            None,
            None,
        )?;
    }
    let lista_tekst = git_sparse(dest)?;
    let linie = tekst::linie(&lista_tekst);
    let mut dodane: Vec<String> = Vec::new();
    if let Some(re) = keep {
        for w in &linie {
            if pelne_dopasowanie(re, *w) {
                dodane.push((*w).to_owned());
            }
        }
    }
    let mut wzorce: Vec<String> = vec!["/*".to_owned()];
    for e in exclude {
        let wykluczenie: &str = e.as_ref();
        wzorce.push(format!("!{wykluczenie}"));
    }
    wzorce.extend(dodane);
    let linie_wlasne: Vec<String> = linie.iter().map(|s| (*s).to_owned()).collect();
    if git_head(dest)? == rev && linie_wlasne == wzorce {
        return Ok(());
    }
    let mut cmd = git_cmd(dest, &["sparse-checkout", "set", "--no-cone"]);
    cmd.extend(wzorce);
    run(&cmd, None, None)?;
    run(&git_cmd(dest, &["checkout", "--quiet", "--force", rev]), None, None)?;
    Ok(())
}

pub fn install_motion() -> Result<(), BladSkryptu> {
    ensure_node(&[format!("playwright@{PW_VERSION}")])?;
    ensure_venv(PY_BASE, None)
}

pub fn ensure_chrome_wrapper() -> Result<Option<PathBuf>, BladSkryptu> {
    if WINDOWS {
        return Ok(None);
    }
    let rodzic = rodzic_pathlib(CHROME_WRAPPER.as_path());
    fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
    let trzeba = if CHROME_WRAPPER.exists() {
        czytaj_tekst(CHROME_WRAPPER.as_path())? != CHROME_WRAPPER_SH
    } else {
        true
    };
    if trzeba {
        zapisz_tekst_bez_konwersji(CHROME_WRAPPER.as_path(), CHROME_WRAPPER_SH)?;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(
            CHROME_WRAPPER.as_path(),
            fs::Permissions::from_mode(0o755),
        )
        .map_err(|e| Blad::systemu(e, CHROME_WRAPPER.as_path()))?;
    }
    Ok(Some(CHROME_WRAPPER.as_path().to_path_buf()))
}

pub fn install_html() -> Result<(), BladSkryptu> {
    let _ = ensure_chrome_wrapper()?;
    let mut pkgs: Vec<String> = PY_BASE.iter().map(|s| (*s).to_owned()).collect();
    pkgs.extend(PY_HTML.iter().cloned());
    ensure_venv(&pkgs, None)?;
    let mut node_pkgs = vec![PUPPETEER.to_owned()];
    node_pkgs.extend(HTML_LIBS.iter().map(|s| (*s).to_owned()));
    ensure_node(&node_pkgs)?;
    let _ = sync_jarvo_js()?;
    Ok(())
}

pub fn _zastap(tmp: &Path, cel: &Path, tresc: &[u8]) -> Result<(), BladSkryptu> {
    for proba in 0..50 {
        match przenosne::zamien(tmp, cel) {
            Ok(()) => return Ok(()),
            Err(e) if system::odmowa_dostepu(&e) => {
                if let Ok(obecne) = fs::read(cel) {
                    if obecne.as_slice() == tresc {
                        return Ok(());
                    }
                }
                if proba == 49 {
                    return Err(Blad::systemu2(e, tmp, cel).into());
                }
                thread::sleep(Duration::from_millis(20));
            }
            Err(e) => return Err(Blad::systemu2(e, tmp, cel).into()),
        }
    }
    Ok(())
}

pub fn sync_jarvo_js() -> Result<PathBuf, BladSkryptu> {
    fs::create_dir_all(JARVO_JS.as_path()).map_err(|e| Blad::systemu(e, JARVO_JS.as_path()))?;
    let zrodlo_dir = katalog_skryptow_wideo();
    for nazwa in JARVO_JS_PLIKI {
        let zrodlo = zlacz(&zrodlo_dir, *nazwa);
        let tresc = fs::read(&zrodlo).map_err(|e| Blad::systemu(e, &zrodlo))?;
        let cel = zlacz(JARVO_JS.as_path(), *nazwa);
        let rozny = if cel.exists() {
            fs::read(&cel).map_err(|e| Blad::systemu(e, &cel))? != tresc
        } else {
            true
        };
        if !rozny {
            continue;
        }
        let mut proby = 0;
        let (mut plik, tmp) = loop {
            if proby >= 100 {
                return Err(Blad::systemu(
                    io::Error::new(
                        io::ErrorKind::AlreadyExists,
                        "brak wolnej nazwy pliku tymczasowego",
                    ),
                    JARVO_JS.as_path(),
                )
                .into());
            }
            let mut losowe = [0u8; 6];
            getrandom::getrandom(&mut losowe).map_err(|e| {
                BladSkryptu::from(Blad::bez_sciezki(io::Error::other(e.to_string())))
            })?;
            let sufiks: String = losowe.iter().map(|b| format!("{:02x}", *b)).collect();
            let kandydat = zlacz(JARVO_JS.as_path(), &format!(".{nazwa}.{sufiks}"));
            let mut opcje = OpenOptions::new();
            opcje.read(true).write(true).create_new(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                opcje.mode(0o600);
            }
            match opcje.open(&kandydat) {
                Ok(f) => break (f, kandydat),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    proby += 1;
                    continue;
                }
                Err(e) => return Err(Blad::systemu(e, &kandydat).into()),
            }
        };
        let zapis: Result<(), BladSkryptu> = plik
            .write_all(&tresc)
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, &tmp)));
        drop(plik);
        let wynik = zapis.and_then(|_| -> Result<(), BladSkryptu> {
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&tmp, fs::Permissions::from_mode(0o644))
                    .map_err(|e| Blad::systemu(e, &tmp))?;
            }
            _zastap(&tmp, &cel, &tresc)
        });
        if tmp.exists() {
            let _ = fs::remove_file(&tmp);
        }
        wynik?;
    }
    Ok(JARVO_JS.as_path().to_path_buf())
}

pub fn cksum(dane: &[u8]) -> u32 {
    let mut n = dane.len() as u64;
    let mut dlugosc = Vec::new();
    while n != 0 {
        dlugosc.push((n & 0xFF) as u8);
        n >>= 8;
    }
    let tablica = &*_ODWROC_BITY;
    let mut odwrocone = Vec::with_capacity(dane.len() + dlugosc.len());
    for &b in dane {
        odwrocone.push(tablica[b as usize]);
    }
    for &b in &dlugosc {
        odwrocone.push(tablica[b as usize]);
    }
    let mut crc = 0u32;
    for &b in &odwrocone {
        crc ^= b as u32;
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xEDB8_8320;
            } else {
                crc >>= 1;
            }
        }
    }
    (!crc).reverse_bits()
}

pub fn lemo_sig(files: &[&Path]) -> Result<String, BladSkryptu> {
    let mut dane = Vec::new();
    for &f in files {
        if fs::metadata(f).map(|m| m.is_file()).unwrap_or(false) {
            let czesc = fs::read(f).map_err(|e| Blad::systemu(e, f))?;
            dane.extend_from_slice(&czesc);
        }
    }
    Ok(cksum(&dane).to_string())
}

pub fn lemo_znacznik(poziom: Option<&str>) -> Result<(PathBuf, String), BladSkryptu> {
    let Some(poziom) = poziom else {
        let plik = zlacz_wiele(LEMO.as_path(), &["node_modules", ".lemo-ok"]);
        let p1 = zlacz(LEMO.as_path(), "package.json");
        let p2 = zlacz(LEMO.as_path(), "package-lock.json");
        let tresc = lemo_sig(&[p1.as_path(), p2.as_path()])?;
        return Ok((plik, tresc));
    };
    let venv_dir = zlacz(LEMO.as_path(), ".venv");
    let python = venv_python(&venv_dir);
    let python_s = tekst_sciezki(&python);
    let out = Command::new(python_s.as_str())
        .arg("-V")
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(python_s.as_str()))))?;
    let stdout = proces::tekst(&out.stdout);
    let stderr = proces::tekst(&out.stderr);
    let wybrane = if !stdout.is_empty() { stdout } else { stderr };
    let obciete = system::py_strip(&wybrane);
    let wersja = obciete.split('.').take(2).collect::<Vec<_>>().join(".");
    let plik_poziomu = match LEMO_POZIOMY.iter().copied().find(|(k, _)| *k == poziom) {
        Some((_, f)) => f,
        None => return Err(traceback("KeyError", system::repr_napisu(poziom))),
    };
    let wymagania = zlacz(LEMO.as_path(), plik_poziomu);
    let tresc = format!("{}-{wersja}", lemo_sig(&[wymagania.as_path()])?);
    let nazwa_markera = format!(".lemo-{poziom}");
    let plik = zlacz(&venv_dir, nazwa_markera.as_str());
    Ok((plik, tresc))
}

pub fn lemo_gotowe(poziom: Option<&str>) -> Result<bool, BladSkryptu> {
    let (plik, tresc) = lemo_znacznik(poziom)?;
    if !plik.exists() {
        return Ok(false);
    }
    let zawartosc = czytaj_tekst(&plik)?;
    Ok(system::py_strip(&zawartosc) == tresc.as_str())
}

pub fn lemo_poziomy() -> Vec<String> {
    let mut wynik = vec!["core".to_owned(), "music".to_owned()];
    if full_extras() {
        wynik.push("voice".to_owned());
    }
    wynik
}

pub fn install_lemo() -> Result<(), BladSkryptu> {
    clone_pinned(
        LEMO_REPO,
        LEMO_REV,
        LEMO.as_path(),
        LEMO_POMIN,
        Some(&*LEMO_DODANE),
    )?;
    let _ = uruchom_przechwyc(&git_cmd(
        LEMO.as_path(),
        &["config", "--unset", "lemo.managed"],
    ))?;
    if !lemo_gotowe(None)? {
        run(
            &lista(&["npm", "install", "--no-audit", "--no-fund", "--silent"]),
            Some(LEMO.as_path()),
            Some(NO_DOWNLOAD),
        )?;
        let _ = uruchom_przechwyc(&git_cmd(
            LEMO.as_path(),
            &["checkout", "-q", "--", "package.json", "package-lock.json"],
        ))?;
        let (plik, tresc) = lemo_znacznik(None)?;
        zapisz_tekst(&plik, &format!("{tresc}\n"))?;
    }
    let lemo_venv = zlacz(LEMO.as_path(), ".venv");
    if !venv_python(&lemo_venv).exists() {
        let venv_s = tekst_sciezki(&lemo_venv);
        if system::ktory(OsStr::new("uv"), None).is_some() {
            run(
                &lista(&["uv", "venv", "--quiet", "--python", "3.12", venv_s.as_str()]),
                None,
                None,
            )?;
        } else {
            let py_s = sys_executable();
            run(
                &vec![py_s, "-m".to_owned(), "venv".to_owned(), venv_s],
                None,
                None,
            )?;
        }
    }
    for poziom in lemo_poziomy() {
        if !lemo_gotowe(Some(&poziom))? {
            let plik_poziomu = match LEMO_POZIOMY.iter().copied().find(|(k, _)| *k == poziom) {
                Some((_, f)) => f,
                None => return Err(traceback("KeyError", system::repr_napisu(&poziom))),
            };
            let wymagania = zlacz(LEMO.as_path(), plik_poziomu);
            let pkgs = vec!["-r".to_owned(), tekst_sciezki(&wymagania)];
            let python_s = tekst_sciezki(&venv_python(&lemo_venv));
            pip_install(&python_s, &pkgs)?;
            let (plik, tresc) = lemo_znacznik(Some(&poziom))?;
            zapisz_tekst(&plik, &format!("{tresc}\n"))?;
        }
    }
    let hdri = zlacz_wiele(LEMO.as_path(), &["core", "assets", "polyhaven"]);
    if !hdri.is_dir() || !glob_ma_koncowke(&hdri, ".hdr") {
        let sh_p = sh()?;
        run(
            &lista(&[sh_p.as_str(), "tools/fetch.sh", "hdri"]),
            Some(LEMO.as_path()),
            None,
        )?;
    }
    if full_extras() {
        for what in [vec!["voice"], vec!["instruments", "all"]] {
            let sh_p = sh()?;
            let mut cmd = vec![sh_p, "tools/fetch.sh".to_owned()];
            cmd.extend(what.iter().map(|s| (*s).to_owned()));
            run(&cmd, Some(LEMO.as_path()), None)?;
        }
    }
    Ok(())
}

pub fn install_remotion() -> Result<(), BladSkryptu> {
    ensure_node(REMOTION_PKGS.as_slice())
}

pub fn install_shotcraft() -> Result<(), BladSkryptu> {
    install_remotion()?;
    ensure_node(&[PUPPETEER])?;
    let _ = ensure_chrome_wrapper()?;
    clone_pinned(
        SHOTCRAFT_REPO,
        SHOTCRAFT_REV,
        SHOTCRAFT.as_path(),
        SHOTCRAFT_POMIN,
        None,
    )?;
    let tpl = zlacz(SHOTCRAFT.as_path(), "template");
    let znacznik = zlacz_wiele(&tpl, &["node_modules", ".jarvo-ok"]);
    if !znacznik.exists() {
        run(
            &lista(&["npm", "ci", "--no-audit", "--no-fund", "--silent"]),
            Some(&tpl),
            Some(NO_DOWNLOAD),
        )?;
        let _ = OpenOptions::new()
            .write(true)
            .create(true)
            .open(&znacznik)
            .map_err(|e| Blad::systemu(e, &znacznik))?;
    }
    Ok(())
}

pub fn install_mg() -> Result<(), BladSkryptu> {
    install_html()?;
    ensure_node(MG_LIBS)?;
    clone_pinned(
        MGSTYLES_REPO,
        MGSTYLES_REV,
        MGSTYLES.as_path(),
        MGSTYLES_POMIN,
        Some(&*MG_DODANE),
    )?;
    napraw_indeks_sampli(None)?;
    for uwaga in kroje_mg(MGSTYLES.as_path(), None)? {
        eprintln!("! {uwaga}");
    }
    Ok(())
}

pub fn install_huashu() -> Result<(), BladSkryptu> {
    install_html()?;
    clone_pinned(
        HUASHU_REPO,
        HUASHU_REV,
        HUASHU.as_path(),
        HUASHU_POMIN,
        None,
    )
}

pub fn huashu_gotowe() -> Result<bool, BladSkryptu> {
    if !zlacz(HUASHU.as_path(), ".git").exists() {
        return Ok(false);
    }
    if git_head(HUASHU.as_path())? != HUASHU_REV {
        return Ok(false);
    }
    let silnik = zlacz_wiele(HUASHU.as_path(), &["scripts", "engine"]);
    Ok(zlacz_wiele(&silnik, &["lib", "paint.js"]).exists()
        && zlacz_wiele(&silnik, &["scenes", "index.js"]).exists()
        && zlacz(&silnik, "clip.js").exists())
}

pub fn install_silnikjava() -> Result<(), BladSkryptu> {
    install_html()?;
    let mut pkgs: Vec<String> = PY_BASE.iter().map(|s| (*s).to_owned()).collect();
    pkgs.extend(PY_HTML.iter().cloned());
    pkgs.extend(VOXEL_PY.iter().map(|s| (*s).to_owned()));
    ensure_venv(&pkgs, None)?;
    clone_pinned(
        SILNIKJAVA_REPO,
        SILNIKJAVA_REV,
        SILNIKJAVA.as_path(),
        SILNIKJAVA_POMIN,
        None,
    )?;
    for uwaga in kroje_silnikjava(SILNIKJAVA.as_path(), None)? {
        eprintln!("! {uwaga}");
    }
    Ok(())
}

pub fn silnikjava_gotowe() -> Result<bool, BladSkryptu> {
    if !zlacz(SILNIKJAVA.as_path(), ".git").exists() {
        return Ok(false);
    }
    if git_head(SILNIKJAVA.as_path())? != SILNIKJAVA_REV {
        return Ok(false);
    }
    Ok(zlacz_wiele(SILNIKJAVA.as_path(), &["src", "index.js"]).exists()
        && zlacz(MALARZ.as_path(), "maluj.mjs").exists()
        && zlacz(VOXEL.as_path(), "run.py").exists()
        && zlacz_wiele(SILNIKJAVA.as_path(), &[SILNIKJAVA_KROJE, "fonts.css"]).exists()
        && venv_has("scipy"))
}

pub fn sample_mg() -> PathBuf {
    zlacz(MGSTYLES.as_path(), MG_SAMPLE.trim_matches('/'))
}

fn wpisy_iter(v: &Value) -> Result<Vec<&Value>, BladSkryptu> {
    match v {
        Value::Array(a) => Ok(a.iter().collect()),
        Value::Object(m) if m.is_empty() => Ok(Vec::new()),
        Value::String(s) if s.is_empty() => Ok(Vec::new()),
        Value::Object(_) | Value::String(_) => Err(traceback(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn wpis_file(w: &Value) -> Result<String, BladSkryptu> {
    match w {
        Value::Object(m) => match m.get("file") {
            Some(Value::String(s)) => Ok(s.clone()),
            Some(inne) => Err(traceback(
                "TypeError",
                format!(
                    "unsupported operand type(s) for /: '{}Path' and '{}'",
                    if WINDOWS { "Windows" } else { "Posix" },
                    typ_pythona(inne)
                ),
            )),
            None => Err(traceback("KeyError", system::repr_napisu("file"))),
        },
        Value::String(_) => Err(traceback(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        Value::Array(_) => Err(traceback(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        inne => Err(traceback(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn indeks_jako_obj<'a>(indeks: &'a Value, atrybut: &str) -> Result<&'a Map<String, Value>, BladSkryptu> {
    match indeks {
        Value::Object(m) => Ok(m),
        inne => Err(traceback(
            "AttributeError",
            format!("'{}' object has no attribute '{atrybut}'", typ_pythona(inne)),
        )),
    }
}

pub fn napraw_indeks_sampli(katalog: Option<&Path>) -> Result<i64, BladSkryptu> {
    let domyslny = sample_mg();
    let katalog = katalog.unwrap_or(domyslny.as_path());
    let plik = zlacz(katalog, "index.json");
    if !plik.exists() {
        return Ok(0);
    }
    let tekst = czytaj_tekst(&plik)?;
    let wartosc = parsuj_json(&tekst)?;
    let indeks = indeks_jako_obj(&wartosc, "items")?;
    let mut zgodny = Map::new();
    let mut usuniete: i64 = 0;
    for (k, v) in indeks.iter() {
        let wpisy = wpisy_iter(v)?;
        let mut zachowane = Vec::new();
        for w in wpisy {
            let file = wpis_file(w)?;
            if zlacz(katalog, file.as_str()).is_file() {
                zachowane.push(w.clone());
            } else {
                usuniete += 1;
            }
        }
        if !zachowane.is_empty() {
            zgodny.insert(k.clone(), Value::Array(zachowane));
        }
    }
    if usuniete != 0 {
        let tresc = format!(
            "{}\n",
            dumps(&Value::Object(zgodny.clone()), false, false, Some(1))
        );
        zapisz_tekst(&plik, &tresc)?;
        wypisz_linie(&format!(
            "↪ indeks sampli mgaudio: {usuniete} wpisów bez pliku usunięte, zostało {} instrumentów",
            zgodny.len()
        ));
    }
    Ok(usuniete)
}

pub fn indeks_sampli_zgodny(katalog: Option<&Path>) -> Result<bool, BladSkryptu> {
    let domyslny = sample_mg();
    let katalog = katalog.unwrap_or(domyslny.as_path());
    let plik = zlacz(katalog, "index.json");
    let tekst = match czytaj_tekst(&plik) {
        Ok(t) => t,
        Err(_) => return Ok(false),
    };
    let wartosc = match parsuj_json(&tekst) {
        Ok(v) => v,
        Err(_) => return Ok(false),
    };
    if !prawdziwa(&wartosc) {
        return Ok(false);
    }
    let indeks = indeks_jako_obj(&wartosc, "values")?;
    for v in indeks.values() {
        for w in wpisy_iter(v)? {
            let file = wpis_file(w)?;
            if !zlacz(katalog, file.as_str()).is_file() {
                return Ok(false);
            }
        }
    }
    Ok(true)
}

pub fn mgaudio_gotowe() -> Result<bool, BladSkryptu> {
    if !zlacz(MGSTYLES.as_path(), ".git").exists() {
        return Ok(false);
    }
    if git_head(MGSTYLES.as_path())? != MGSTYLES_REV {
        return Ok(false);
    }
    if !zlacz(MGSTYLES.as_path(), "lib/audio/mgaudio/__init__.py").exists() {
        return Ok(false);
    }
    if !indeks_sampli_zgodny(None)? {
        return Ok(false);
    }
    if !venv_python(MGAUDIO_VENV.as_path()).exists() {
        return Ok(false);
    }
    for m in ["numba", "scipy", "pedalboard", "pyloudnorm", "soundfile"] {
        let mut znaleziony = false;
        for sp in site_packages(MGAUDIO_VENV.as_path()) {
            if glob_prefix_istnieje(&sp, m) {
                znaleziony = true;
                break;
            }
        }
        if !znaleziony {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn install_mgaudio() -> Result<(), BladSkryptu> {
    clone_pinned(
        MGSTYLES_REPO,
        MGSTYLES_REV,
        MGSTYLES.as_path(),
        MGSTYLES_POMIN,
        Some(&*MG_DODANE),
    )?;
    let lista_tekst = git_sparse(MGSTYLES.as_path())?;
    if !tekst::linie(&lista_tekst).iter().any(|w| *w == MG_SAMPLE) {
        run(
            &git_cmd(
                MGSTYLES.as_path(),
                &["sparse-checkout", "add", MG_SAMPLE],
            ),
            None,
            None,
        )?;
    }
    napraw_indeks_sampli(None)?;
    ensure_venv(MGAUDIO_PY, Some(MGAUDIO_VENV.as_path()))
}

pub fn earshot_gotowe() -> Result<bool, BladSkryptu> {
    if !zlacz(EARSHOT.as_path(), ".git").exists() {
        return Ok(false);
    }
    if git_head(EARSHOT.as_path())? != EARSHOT_REV {
        return Ok(false);
    }
    if !zlacz(EARSHOT.as_path(), "earshot/forge/sfx.py").exists() {
        return Ok(false);
    }
    if !venv_python(EARSHOT_VENV.as_path()).exists() {
        return Ok(false);
    }
    for m in ["numba", "scipy", "soundfile", "soxr"] {
        let mut znaleziony = false;
        for sp in site_packages(EARSHOT_VENV.as_path()) {
            if glob_prefix_istnieje(&sp, m) {
                znaleziony = true;
                break;
            }
        }
        if !znaleziony {
            return Ok(false);
        }
    }
    Ok(true)
}

pub fn install_earshot() -> Result<(), BladSkryptu> {
    clone_pinned(
        EARSHOT_REPO,
        EARSHOT_REV,
        EARSHOT.as_path(),
        EARSHOT_POMIN,
        None,
    )?;
    ensure_venv(EARSHOT_PY, Some(EARSHOT_VENV.as_path()))
}

pub fn install_lottie() -> Result<(), BladSkryptu> {
    install_html()?;
    clone_pinned(
        LOTTIE_REPO,
        LOTTIE_REV,
        LOTTIE.as_path(),
        &["/assets/", "/skills/"],
        None,
    )?;
    if !zlacz_wiele(LOTTIE.as_path(), &["public", "canvaskit.wasm"]).exists() {
        run(
            &lista(&["npm", "install", "--no-audit", "--no-fund", "--silent"]),
            Some(LOTTIE.as_path()),
            Some(NO_DOWNLOAD),
        )?;
    }
    Ok(())
}

pub fn install_anidoodle() -> Result<(), BladSkryptu> {
    let pkgs = [
        format!("playwright-core@{PW_VERSION}"),
        "esbuild@0.25.12".to_owned(),
        "typescript@5.9.3".to_owned(),
    ];
    ensure_node(&pkgs)
}

pub fn install_animacja() -> Result<(), BladSkryptu> {
    ensure_node(&["@napi-rs/canvas@0.1.80"])?;
    if ANIMACJA_SKILL.is_dir() {
        let _ = link(ANIMACJA_SKILL.as_path())?;
    }
    Ok(())
}

pub fn canvaskit_dir() -> PathBuf {
    zlacz_wiele(
        LOTTIE.as_path(),
        &["node_modules", "canvaskit-wasm", "bin", "full"],
    )
}

pub fn venv_has(module: &str) -> bool {
    for sp in site_packages(VENV.as_path()) {
        if zlacz(&zlacz(&sp, module), "__init__.py").exists() {
            return true;
        }
    }
    false
}

pub fn _wyjscie(cmd: &[String]) -> Result<String, BladSkryptu> {
    let pierwszy = cmd
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let Some(exe) = system::ktory(OsStr::new(pierwszy.as_str()), None) else {
        return Ok(String::new());
    };
    let out = Command::new(exe.as_os_str())
        .args(&cmd[1..])
        .output()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(exe.as_os_str()))))?;
    Ok(proces::tekst(&out.stdout))
}

pub fn status() -> Result<Value, BladSkryptu> {
    let ff = _wyjscie(&lista(&["ffmpeg", "-hide_banner", "-encoders"]))?;
    let node_v = if system::ktory(OsStr::new("node"), None).is_some() {
        let out = _wyjscie(&lista(&["node", "--version"]))?;
        Some(system::py_strip(&out).to_owned())
    } else {
        None
    };
    let hdri = zlacz_wiele(LEMO.as_path(), &["core", "assets", "polyhaven"]);
    let instruments = zlacz_wiele(LEMO.as_path(), &["core", "audio", "instruments"]);
    let shell = przegladarka();
    let nm = zlacz(NODE.as_path(), "node_modules");
    let node_modules_playwright = zlacz(&nm, "playwright");
    let venv_py = venv_python(VENV.as_path());

    let mut html_biblioteki = true;
    for &p in HTML_LIBS {
        if !npm_installed(p, &nm)? {
            html_biblioteki = false;
            break;
        }
    }
    if html_biblioteki {
        for n in JARVO_JS_PLIKI {
            if !zlacz(JARVO_JS.as_path(), *n).exists() {
                html_biblioteki = false;
                break;
            }
        }
    }

    let lemo_ok = if !zlacz(LEMO.as_path(), ".git").exists() {
        false
    } else if git_head(LEMO.as_path())? != LEMO_REV {
        false
    } else {
        let mut ok = lemo_gotowe(None)?;
        if ok {
            for poziom in lemo_poziomy() {
                if !lemo_gotowe(Some(poziom.as_str()))? {
                    ok = false;
                    break;
                }
            }
        }
        ok
    };

    let lemo_hdri = hdri.is_dir() && glob_ma_koncowke(&hdri, ".hdr");
    let lemo_glos_kokoro = zlacz_wiele(
        LEMO.as_path(),
        &["core", "tts", "kokoro-v1.0.onnx"],
    )
    .exists();
    let lemo_sample = if !instruments.is_dir() {
        false
    } else {
        let mut it = fs::read_dir(&instruments).map_err(|e| Blad::systemu(e, &instruments))?;
        match it.next() {
            None => false,
            Some(Ok(_)) => true,
            Some(Err(e)) => return Err(Blad::systemu(e, &instruments).into()),
        }
    };

    let mg_ok = if !zlacz(MGSTYLES.as_path(), ".git").exists() {
        false
    } else if git_head(MGSTYLES.as_path())? != MGSTYLES_REV {
        false
    } else if !zlacz(MGSTYLES.as_path(), "prompts").is_dir() {
        false
    } else if !zlacz(MGSTYLES.as_path(), MG_CJK).exists() {
        false
    } else {
        let mut ok = true;
        for &p in MG_LIBS {
            if !npm_installed(p, &nm)? {
                ok = false;
                break;
            }
        }
        ok
    };

    let mut mapa = Map::new();
    mapa.insert("katalog".to_owned(), Value::String(as_posix(ROOT.as_path())));
    mapa.insert(
        "node".to_owned(),
        match node_v {
            Some(v) => Value::String(v),
            None => Value::Null,
        },
    );
    mapa.insert("ffmpeg".to_owned(), Value::Bool(!ff.is_empty()));
    mapa.insert("prores_ks".to_owned(), Value::Bool(ff.contains("prores_ks")));
    mapa.insert(
        "przegladarka".to_owned(),
        match shell {
            Some(s) => {
                let p = system::pathlib(OsStr::new(s.as_str()));
                Value::String(as_posix(&p))
            }
            None => Value::Null,
        },
    );
    mapa.insert(
        "playwright".to_owned(),
        Value::Bool(node_modules_playwright.exists()),
    );
    mapa.insert("venv".to_owned(), Value::Bool(venv_py.exists()));
    mapa.insert(
        "motion".to_owned(),
        Value::Bool(node_modules_playwright.exists() && venv_py.exists()),
    );
    mapa.insert(
        "html".to_owned(),
        Value::Bool(venv_has("playwright") && venv_has("PIL")),
    );
    mapa.insert("html_biblioteki".to_owned(), Value::Bool(html_biblioteki));
    mapa.insert("lemo".to_owned(), Value::Bool(lemo_ok));
    mapa.insert("lemo_hdri".to_owned(), Value::Bool(lemo_hdri));
    mapa.insert("lemo_glos_kokoro".to_owned(), Value::Bool(lemo_glos_kokoro));
    mapa.insert("lemo_sample".to_owned(), Value::Bool(lemo_sample));
    mapa.insert(
        "anidoodle".to_owned(),
        Value::Bool(zlacz(&nm, "esbuild").exists()),
    );
    mapa.insert(
        "animacja".to_owned(),
        Value::Bool(zlacz_wiele(&nm, &["@napi-rs", "canvas"]).exists()),
    );
    mapa.insert(
        "remotion".to_owned(),
        Value::Bool(zlacz_wiele(&nm, &["@remotion", "cli"]).exists()),
    );
    mapa.insert(
        "puppeteer".to_owned(),
        Value::Bool(zlacz(&nm, "puppeteer").exists()),
    );
    mapa.insert(
        "shotcraft".to_owned(),
        Value::Bool(
            zlacz_wiele(SHOTCRAFT.as_path(), &["template", "node_modules", ".jarvo-ok"]).exists()
                && zlacz_wiele(SHOTCRAFT.as_path(), &["gallery", "api", "library.json"]).exists(),
        ),
    );
    let lottie_wasm = zlacz_wiele(LOTTIE.as_path(), &["public", "canvaskit.wasm"]);
    let canvaskit_js = zlacz(canvaskit_dir().as_path(), "canvaskit.js");
    mapa.insert(
        "lottie".to_owned(),
        Value::Bool(lottie_wasm.exists() && canvaskit_js.exists()),
    );
    mapa.insert("mg".to_owned(), Value::Bool(mg_ok));
    mapa.insert("mgaudio".to_owned(), Value::Bool(mgaudio_gotowe()?));
    mapa.insert("earshot".to_owned(), Value::Bool(earshot_gotowe()?));
    mapa.insert("huashu".to_owned(), Value::Bool(huashu_gotowe()?));
    mapa.insert("silnikjava".to_owned(), Value::Bool(silnikjava_gotowe()?));
    mapa.insert("pelne_lemo".to_owned(), Value::Bool(full_extras()));
    Ok(Value::Object(mapa))
}

pub fn _path_z_venv() -> String {
    let sep = if WINDOWS { ";" } else { ":" };
    let path = std::env::var_os("PATH")
        .map(|v| v.to_string_lossy().into_owned())
        .unwrap_or_default();
    format!("{}{}{}", tekst_sciezki(&venv_bin(VENV.as_path())), sep, path)
}

fn env_push(env: &mut Vec<(String, String)>, klucz: &str, wartosc: impl Into<String>) {
    let wartosc = wartosc.into();
    if let Some(para) = env.iter_mut().find(|para| para.0.as_str() == klucz) {
        para.1 = wartosc;
    } else {
        env.push((klucz.to_owned(), wartosc));
    }
}

fn env_base() -> Vec<(String, String)> {
    let mut env = Vec::new();
    env_push(&mut env, "PLAYWRIGHT_BROWSERS_PATH", browsers_path());
    for &(k, v) in NO_DOWNLOAD {
        env_push(&mut env, k, v);
    }
    env
}

pub fn env_for(tool: &str) -> Result<Vec<(String, String)>, BladSkryptu> {
    let shell = przegladarka().unwrap_or_default();
    let chrome = if !shell.is_empty() && CHROME_WRAPPER.exists() {
        tekst_sciezki(CHROME_WRAPPER.as_path())
    } else {
        shell.clone()
    };
    let mut real: Vec<(String, String)> = Vec::new();
    if !shell.is_empty() {
        real.push(("JARVO_CHROME_REAL".to_owned(), shell.clone()));
    }
    if matches!(tool, "motion" | "html" | "mg" | "huashu" | "silnikjava") {
        let mut env = env_base();
        env_push(
            &mut env,
            "NODE_PATH",
            tekst_sciezki(&zlacz(NODE.as_path(), "node_modules")),
        );
        env_push(&mut env, "PYTHON", py());
        env_push(&mut env, "PATH", _path_z_venv());
        if tool == "motion" {
            return Ok(env);
        }
        for (k, v) in &real {
            env_push(&mut env, k.as_str(), v.clone());
        }
        env_push(&mut env, "CHROME_BIN", chrome.clone());
        env_push(&mut env, "PUPPETEER_EXECUTABLE_PATH", chrome.clone());
        if tool == "huashu" {
            env_push(&mut env, "HUASHU", tekst_sciezki(HUASHU.as_path()));
            return Ok(env);
        }
        if tool == "silnikjava" {
            env_push(&mut env, "SILNIKJAVA", tekst_sciezki(SILNIKJAVA.as_path()));
            env_push(&mut env, "MALARZ", tekst_sciezki(MALARZ.as_path()));
            env_push(&mut env, "VOXEL", tekst_sciezki(VOXEL.as_path()));
            return Ok(env);
        }
        if tool == "mg" {
            env_push(&mut env, "MGSTYLES", tekst_sciezki(MGSTYLES.as_path()));
        }
        return Ok(env);
    }
    if tool == "lemo" {
        let mut env = env_base();
        env_push(&mut env, "LEMO_OPUSCAR_HOME", tekst_sciezki(LEMO.as_path()));
        env_push(&mut env, "LIB", tekst_sciezki(LEMO.as_path()));
        if !shell.is_empty() {
            env_push(&mut env, "PLAYWRIGHT_CHROME", shell.clone());
        }
        return Ok(env);
    }
    if tool == "anidoodle" {
        let mut env = env_base();
        env_push(&mut env, "npm_config_prefer_offline", "true");
        env_push(&mut env, "npm_config_omit", "optional");
        return Ok(env);
    }
    if tool == "animacja" {
        if ANIMACJA_SKILL.is_dir() {
            let _ = link(ANIMACJA_SKILL.as_path())?;
        }
        let mut env = Vec::new();
        env_push(
            &mut env,
            "NODE_PATH",
            tekst_sciezki(&zlacz(NODE.as_path(), "node_modules")),
        );
        env_push(&mut env, "ANIM", tekst_sciezki(ANIMACJA_SKILL.as_path()));
        env_push(
            &mut env,
            "CLAUDE_ANIMATION_LIB",
            tekst_sciezki(&zlacz(ANIMACJA_SKILL.as_path(), "lib")),
        );
        return Ok(env);
    }
    if tool == "remotion" || tool == "shotcraft" {
        let mut env = env_base();
        env_push(
            &mut env,
            "NODE_PATH",
            tekst_sciezki(&zlacz(NODE.as_path(), "node_modules")),
        );
        for (k, v) in &real {
            env_push(&mut env, k.as_str(), v.clone());
        }
        env_push(&mut env, "CHROME_BIN", chrome.clone());
        env_push(&mut env, "PUPPETEER_EXECUTABLE_PATH", chrome.clone());
        env_push(&mut env, "REMOTION_BROWSER_EXECUTABLE", shell.clone());
        env_push(&mut env, "npm_config_prefer_offline", "true");
        if tool == "shotcraft" {
            env_push(&mut env, "SHOTCRAFT", tekst_sciezki(SHOTCRAFT.as_path()));
        }
        return Ok(env);
    }
    if tool == "lottie" {
        let mut env = env_base();
        env_push(&mut env, "LOTTIE_PLAYER", tekst_sciezki(LOTTIE.as_path()));
        env_push(&mut env, "PYTHON", py());
        for (k, v) in &real {
            env_push(&mut env, k.as_str(), v.clone());
        }
        env_push(&mut env, "CHROME_BIN", chrome.clone());
        env_push(&mut env, "PATH", _path_z_venv());
        return Ok(env);
    }
    if tool == "mgaudio" {
        let mut env = Vec::new();
        env_push(
            &mut env,
            "MGAUDIO",
            tekst_sciezki(&zlacz_wiele(MGSTYLES.as_path(), &["lib", "audio"])),
        );
        env_push(
            &mut env,
            "MGAUDIO_PY",
            tekst_sciezki(&venv_python(MGAUDIO_VENV.as_path())),
        );
        return Ok(env);
    }
    if tool == "earshot" {
        let mut env = Vec::new();
        env_push(&mut env, "EARSHOT", tekst_sciezki(EARSHOT.as_path()));
        env_push(
            &mut env,
            "EARSHOT_PY",
            tekst_sciezki(&venv_python(EARSHOT_VENV.as_path())),
        );
        return Ok(env);
    }
    Err(BladSkryptu::SystemExit(format!(
        "nieznane narzędzie: {} ({})",
        system::repr_napisu(tool),
        TOOLS.join(" | ")
    )))
}

pub fn jest_dowiazaniem(p: &Path) -> bool {
    przenosne::jest_dowiazaniem(p)
}

pub fn dowiaz_katalog(link_: &Path, cel: &Path) -> Result<(), BladSkryptu> {
    let cel_norm = system::pathlib(cel.as_os_str());
    #[cfg(unix)]
    {
        std::os::unix::fs::symlink(&cel_norm, link_)
            .map_err(|e| Blad::systemu2(e, &cel_norm, link_))?;
        Ok(())
    }
    #[cfg(not(unix))]
    {
        fs::create_dir_all(&cel_norm).map_err(|e| Blad::systemu(e, &cel_norm))?;
        let cel_pelny = zrealizuj(&cel_norm);
        przenosne::ustaw_dowiazanie(link_, &cel_pelny)?;
        Ok(())
    }
}

pub fn link(target: &Path) -> Result<PathBuf, BladSkryptu> {
    fs::create_dir_all(target).map_err(|e| Blad::systemu(e, target))?;
    let nm = zlacz(target, "node_modules");
    if jest_dowiazaniem(&nm) || !nm.exists() {
        if jest_dowiazaniem(&nm) {
            przenosne::usun_dowiazanie(&nm)?;
        }
        let cel = zlacz(NODE.as_path(), "node_modules");
        dowiaz_katalog(&nm, &cel)?;
    }
    Ok(nm)
}

fn struct_error(ile: usize, offset: usize, dlugosc: usize) -> BladSkryptu {
    traceback(
        "struct.error",
        format!(
            "unpack_from requires a buffer of at least {} bytes for unpacking {ile} bytes at offset {offset} (actual buffer size is {dlugosc})",
            offset.saturating_add(ile)
        ),
    )
}

fn u16_be(dane: &[u8], offset: usize) -> Result<u16, BladSkryptu> {
    let koniec = offset
        .checked_add(2)
        .ok_or_else(|| struct_error(2, offset, dane.len()))?;
    let kawalek = dane
        .get(offset..koniec)
        .ok_or_else(|| struct_error(2, offset, dane.len()))?;
    Ok(u16::from_be_bytes([kawalek[0], kawalek[1]]))
}

fn i16_be(dane: &[u8], offset: usize) -> Result<i16, BladSkryptu> {
    let koniec = offset
        .checked_add(2)
        .ok_or_else(|| struct_error(2, offset, dane.len()))?;
    let kawalek = dane
        .get(offset..koniec)
        .ok_or_else(|| struct_error(2, offset, dane.len()))?;
    Ok(i16::from_be_bytes([kawalek[0], kawalek[1]]))
}

fn u32_be(dane: &[u8], offset: usize) -> Result<u32, BladSkryptu> {
    let koniec = offset
        .checked_add(4)
        .ok_or_else(|| struct_error(4, offset, dane.len()))?;
    let kawalek = dane
        .get(offset..koniec)
        .ok_or_else(|| struct_error(4, offset, dane.len()))?;
    Ok(u32::from_be_bytes([
        kawalek[0], kawalek[1], kawalek[2], kawalek[3],
    ]))
}

fn u32x3_be(dane: &[u8], offset: usize) -> Result<(u32, u32, u32), BladSkryptu> {
    let koniec = offset
        .checked_add(12)
        .ok_or_else(|| struct_error(12, offset, dane.len()))?;
    let kawalek = dane
        .get(offset..koniec)
        .ok_or_else(|| struct_error(12, offset, dane.len()))?;
    let a = u32::from_be_bytes([kawalek[0], kawalek[1], kawalek[2], kawalek[3]]);
    let b = u32::from_be_bytes([kawalek[4], kawalek[5], kawalek[6], kawalek[7]]);
    let c = u32::from_be_bytes([kawalek[8], kawalek[9], kawalek[10], kawalek[11]]);
    Ok((a, b, c))
}

fn u32x2_be(dane: &[u8], offset: usize) -> Result<(u32, u32), BladSkryptu> {
    let koniec = offset
        .checked_add(8)
        .ok_or_else(|| struct_error(8, offset, dane.len()))?;
    let kawalek = dane
        .get(offset..koniec)
        .ok_or_else(|| struct_error(8, offset, dane.len()))?;
    let a = u32::from_be_bytes([kawalek[0], kawalek[1], kawalek[2], kawalek[3]]);
    let b = u32::from_be_bytes([kawalek[4], kawalek[5], kawalek[6], kawalek[7]]);
    Ok((a, b))
}

pub fn znaki_kroju(path: &Path) -> Result<HashSet<u32>, BladSkryptu> {
    let dane = fs::read(path).map_err(|e| Blad::systemu(e, path))?;
    let liczba_tabel = u16_be(&dane, 4)? as usize;
    let mut cmap: Option<(u32, u32)> = None;
    for i in 0..liczba_tabel {
        let start = 12usize
            .checked_add(16usize.saturating_mul(i))
            .ok_or_else(|| struct_error(4, 0, dane.len()))?;
        let koniec = start
            .checked_add(4)
            .ok_or_else(|| struct_error(4, start, dane.len()))?;
        if dane.get(start..koniec) == Some(&b"cmap"[..]) {
            let offset = start
                .checked_add(8)
                .ok_or_else(|| struct_error(8, start, dane.len()))?;
            cmap = Some(u32x2_be(&dane, offset)?);
            break;
        }
    }
    let mut kody = HashSet::new();
    let Some((off, _)) = cmap else {
        return Ok(kody);
    };
    let off = off as usize;
    let liczba_rekordow = u16_be(&dane, off.saturating_add(2))?;
    for i in 0..(liczba_rekordow as usize) {
        let rekord = off
            .checked_add(8)
            .and_then(|x| x.checked_add(8usize.saturating_mul(i)))
            .ok_or_else(|| struct_error(4, off, dane.len()))?;
        let rel = u32_be(&dane, rekord)? as usize;
        let s = off
            .checked_add(rel)
            .ok_or_else(|| struct_error(2, off, dane.len()))?;
        let fmt = u16_be(&dane, s)?;
        if fmt == 4 {
            let seg = (u16_be(&dane, s.saturating_add(6))? / 2) as usize;
            let ends = s.saturating_add(14);
            let starts = s.saturating_add(16).saturating_add(2usize.saturating_mul(seg));
            let deltas = starts.saturating_add(2usize.saturating_mul(seg));
            let ranges = starts.saturating_add(4usize.saturating_mul(seg));
            for k in 0..seg {
                let a = u16_be(&dane, starts.saturating_add(2usize.saturating_mul(k)))? as u32;
                let b = u16_be(&dane, ends.saturating_add(2usize.saturating_mul(k)))? as u32;
                let delta =
                    i16_be(&dane, deltas.saturating_add(2usize.saturating_mul(k)))? as i32;
                let ro = u16_be(&dane, ranges.saturating_add(2usize.saturating_mul(k)))? as usize;
                let gora = b.min(0xFFFE);
                if a <= gora {
                    for c in a..=gora {
                        let g: u16 = if ro == 0 {
                            ((c as i32 + delta) & 0xFFFF) as u16
                        } else {
                            let pozycja = ranges
                                .saturating_add(2usize.saturating_mul(k))
                                .saturating_add(ro)
                                .saturating_add(2usize.saturating_mul((c - a) as usize));
                            u16_be(&dane, pozycja)?
                        };
                        if g != 0 {
                            kody.insert(c);
                        }
                    }
                }
            }
        } else if fmt == 12 {
            let n = u32_be(&dane, s.saturating_add(12))?;
            for k in 0..(n as usize) {
                let baza = s
                    .saturating_add(16)
                    .saturating_add(12usize.saturating_mul(k));
                let (a, b, _) = u32x3_be(&dane, baza)?;
                if a <= b {
                    for c in a..=b {
                        kody.insert(c);
                    }
                }
            }
        }
    }
    Ok(kody)
}

#[derive(Debug)]
pub struct GoogleFonts {
    pub repo: PathBuf,
    pub odswiezone: bool,
}

impl GoogleFonts {
    pub fn new(repo: Option<&Path>) -> Self {
        let repo = match repo {
            Some(p) => system::pathlib(p.as_os_str()),
            None => zlacz(ROOT.as_path(), "google-fonts"),
        };
        GoogleFonts {
            repo,
            odswiezone: false,
        }
    }

    pub fn _git(&self, args: &[&str]) -> Result<Output, BladSkryptu> {
        Command::new("git")
            .arg("-C")
            .arg(tekst_sciezki(&self.repo))
            .args(args)
            .output()
            .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new("git"))))
    }

    pub fn pliki(&mut self, rodzina: &str) -> Result<Vec<String>, BladSkryptu> {
        self.pliki_z(rodzina, "ofl")
    }

    pub fn pliki_z(&mut self, rodzina: &str, licencja: &str) -> Result<Vec<String>, BladSkryptu> {
        if !zlacz(&self.repo, "HEAD").exists() {
            let rodzic = rodzic_pathlib(&self.repo);
            fs::create_dir_all(&rodzic).map_err(|e| Blad::systemu(e, &rodzic))?;
            let repo_s = tekst_sciezki(&self.repo);
            run(
                &lista(&[
                    "git",
                    "clone",
                    "--quiet",
                    "--bare",
                    "--depth=1",
                    "--filter=blob:none",
                    GOOGLE_FONTS_REPO,
                    repo_s.as_str(),
                ]),
                None,
                None,
            )?;
            self.odswiezone = true;
        }
        let sciezka_git = format!("{licencja}/{rodzina}/");
        let out = self._git(&["ls-tree", "--name-only", "HEAD", sciezka_git.as_str()])?;
        let mut tekst_out = dekoduj_utf8_scisle(&out.stdout)?;
        if tekst_out.is_empty() && !self.odswiezone {
            let _ = self._git(&["fetch", "--quiet", "--depth=1", "origin", "+HEAD:HEAD"])?;
            self.odswiezone = true;
            let out2 = self._git(&["ls-tree", "--name-only", "HEAD", sciezka_git.as_str()])?;
            tekst_out = dekoduj_utf8_scisle(&out2.stdout)?;
        }
        let mut wynik = Vec::new();
        for linia in tekst::linie(&tekst_out) {
            let czesc = linia.rsplit('/').next().unwrap_or(linia);
            wynik.push(czesc.to_owned());
        }
        Ok(wynik)
    }

    pub fn plik(&self, rodzina: &str, nazwa: &str) -> Result<Vec<u8>, BladSkryptu> {
        self.plik_z(rodzina, nazwa, "ofl")
    }

    pub fn plik_z(
        &self,
        rodzina: &str,
        nazwa: &str,
        licencja: &str,
    ) -> Result<Vec<u8>, BladSkryptu> {
        let spec = format!("HEAD:{licencja}/{rodzina}/{nazwa}");
        let p = self._git(&["cat-file", "blob", spec.as_str()])?;
        if proces::kod(p.status) != 0 {
            let stderr = dekoduj_utf8_scisle(&p.stderr)?;
            let obciete = system::py_strip(&stderr);
            let komunikat = if obciete.is_empty() {
                format!("brak {licencja}/{rodzina}/{nazwa}")
            } else {
                obciete.to_owned()
            };
            return Err(traceback("OSError", komunikat));
        }
        Ok(p.stdout)
    }
}

pub fn dopasuj_kroj(nazwa: &str, pliki: &[String]) -> Option<String> {
    if pliki.iter().any(|p| p.as_str() == nazwa) {
        return Some(nazwa.to_owned());
    }
    let kursywa = nazwa.to_lowercase().contains("italic");
    let mut ttf: Vec<String> = pliki
        .iter()
        .filter(|p| {
            let niz = p.to_lowercase();
            (niz.ends_with(".ttf") || niz.ends_with(".otf")) && niz.contains("italic") == kursywa
        })
        .cloned()
        .collect();
    ttf.sort();
    if let Some(zmienny) = ttf.iter().find(|p| p.contains('[')) {
        return Some(zmienny.clone());
    }
    static RE_STYL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"-([A-Za-z]+)\.(?:ttf|otf)(?:\n)?\z").expect("regex stylu kroju"));
    let styl = RE_STYL
        .captures(nazwa)
        .and_then(|c| c.get(1))
        .map(|m| m.as_str().to_owned());
    let kandydat = match &styl {
        Some(s) => s.clone(),
        None => {
            if kursywa {
                "Italic".to_owned()
            } else {
                "Regular".to_owned()
            }
        }
    };
    let szukany = format!("-{kandydat}");
    let trafione = ttf.iter().find(|p| {
        let rdzen = p.rsplit_once('.').map(|(a, _)| a).unwrap_or(p.as_str());
        rdzen.ends_with(szukany.as_str())
    });
    if let Some(p) = trafione {
        return Some(p.clone());
    }
    if styl.is_some() || ttf.len() != 1 {
        None
    } else {
        Some(ttf[0].clone())
    }
}

pub fn kroje(
    katalog: &Path,
    zrodlo: Option<&mut GoogleFonts>,
) -> Result<Vec<String>, BladSkryptu> {
    let css = czytaj_tekst(&zlacz(katalog, "fonts.css"))?;
    let mut domyslne = GoogleFonts::new(None);
    let zrodlo: &mut GoogleFonts = match zrodlo {
        Some(z) => z,
        None => &mut domyslne,
    };
    static RE_URL: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r#"url\(\s*['"]?([^'")]+?)['"]?\s*\)"#).expect("regex url css"));
    let mut nazwy: Vec<String> = Vec::new();
    let mut widziane = HashSet::new();
    for caps in RE_URL.captures_iter(&css) {
        let nazwa = caps.get(1).map(|m| m.as_str()).unwrap_or("").to_owned();
        if widziane.insert(nazwa.clone()) {
            nazwy.push(nazwa);
        }
    }
    let mut uwagi: Vec<String> = Vec::new();
    let mut katalogi: HashMap<String, Vec<String>> = HashMap::new();
    for nazwa in nazwy {
        let niz = nazwa.to_lowercase();
        if nazwa.contains('/') || !(niz.ends_with(".ttf") || niz.ends_with(".otf")) {
            continue;
        }
        let cel = zlacz(katalog, nazwa.as_str());
        if !cel.exists() {
            let rodzina = nazwa
                .split(|c| c == '-' || c == '.' || c == '[')
                .next()
                .unwrap_or("")
                .to_lowercase();
            let wybor = if let Some(pliki) = katalogi.get(&rodzina).cloned() {
                dopasuj_kroj(&nazwa, &pliki)
            } else {
                let pliki = zrodlo.pliki(&rodzina)?;
                let wybor = dopasuj_kroj(&nazwa, &pliki);
                katalogi.insert(rodzina.clone(), pliki);
                wybor
            };
            let Some(wybor) = wybor else {
                uwagi.push(format!(
                    "{nazwa}: nie ma go w google/fonts (ofl/{rodzina}); pobierz ręcznie albo zmień krój"
                ));
                continue;
            };
            let dane = zrodlo.plik(&rodzina, &wybor)?;
            zapisz_bajty(&cel, &dane)?;
            let licencje = nazwy_txt(katalog);
            let ma_ofl = katalogi
                .get(&rodzina)
                .map(|p| p.iter().any(|x| x.as_str() == "OFL.txt"))
                .unwrap_or(false);
            if ma_ofl
                && !licencje.contains(&format!("ofl-{rodzina}.txt"))
                && !licencje.contains("ofl.txt")
            {
                let dane = zrodlo.plik(&rodzina, "OFL.txt")?;
                zapisz_bajty(&zlacz(katalog, format!("OFL-{rodzina}.txt").as_str()), &dane)?;
            }
            wypisz_linie(&format!(
                "↓ {nazwa} ← google/fonts ofl/{rodzina}/{wybor}"
            ));
        }
        let kody = znaki_kroju(&cel)?;
        let brak: String = POLSKIE
            .chars()
            .filter(|z| !kody.contains(&(*z as u32)))
            .collect();
        if !brak.is_empty() {
            uwagi.push(format!(
                "{nazwa}: brak polskich znaków {brak} (przeglądarka podstawi inny krój): zmień krój na taki z polskimi znakami"
            ));
        }
    }
    Ok(uwagi)
}

pub fn kroje_mg(
    mg: &Path,
    zrodlo: Option<&mut GoogleFonts>,
) -> Result<Vec<String>, BladSkryptu> {
    let mut domyslne = GoogleFonts::new(None);
    let zrodlo: &mut GoogleFonts = match zrodlo {
        Some(z) => z,
        None => &mut domyslne,
    };
    static RE_URL: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"url\(\s*['"]?(/[^'")]+?\.(?:ttf|otf))['"]?\s*\)"#).expect("regex url mg")
    });
    static RE_KOD: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r#"['"(](/demos/[^'")]+?\.(?:ttf|otf))['")]"#).expect("regex krojów w kodzie")
    });
    let css = czytaj_tekst(&zlacz_wiele(mg, &["assets", "fonts", "fonts.css"]))?;
    let mut sciezki: Vec<String> = Vec::new();
    for caps in RE_URL.captures_iter(&css) {
        if let Some(m) = caps.get(1) {
            sciezki.push(m.as_str().to_owned());
        }
    }
    let mut kody_plikow = glob_demos(&zlacz(mg, "demos"));
    kody_plikow.sort_by(|a, b| klucz_sciezki(a).cmp(&klucz_sciezki(b)));
    for kod in &kody_plikow {
        let sufiks = crate::edytor::sufiks_sciezki(kod);
        if !matches!(sufiks.as_str(), ".html" | ".js" | ".mjs" | ".css") {
            continue;
        }
        if !fs::metadata(kod).map(|m| m.is_file()).unwrap_or(false) {
            continue;
        }
        let tresc = czytaj_tekst_lossy(kod)?;
        for caps in RE_KOD.captures_iter(&tresc) {
            if let Some(m) = caps.get(1) {
                sciezki.push(m.as_str().to_owned());
            }
        }
    }
    let wzor_zastepczy = format!("/{MG_CJK}");
    sciezki.sort_by_key(|s| s != &wzor_zastepczy);
    let mut widziane = HashSet::new();
    let sciezki: Vec<String> = sciezki
        .into_iter()
        .filter(|s| widziane.insert(s.clone()))
        .collect();

    let mut uwagi: Vec<String> = Vec::new();
    let mut zastepcze: Vec<String> = Vec::new();
    for sciezka in sciezki {
        let cel = zlacz(mg, sciezka.trim_start_matches('/'));
        if cel.exists() || jest_symlinkiem(&cel) {
            continue;
        }
        let rodzic_cel = rodzic_pathlib(&cel);
        let rodzic_rodzica = rodzic_pathlib(&rodzic_cel);
        let grupa = nazwa_path(&rodzic_rodzica);
        let nazwa_cel = nazwa_path(&cel);
        let rodzina = if grupa.as_str() == "latin" || grupa.as_str() == "cjk" {
            nazwa_path(&rodzic_cel)
        } else {
            nazwa_cel
                .split(|c| c == '-' || c == '.' || c == '[')
                .next()
                .unwrap_or("")
                .to_lowercase()
        };
        let mut wybor: Option<String> = None;
        let mut licencja = "ofl";
        if !MG_BEZ_POBIERANIA.contains(&rodzina.as_str()) {
            for lic in ["ofl", "apache"] {
                licencja = lic;
                let pliki = zrodlo.pliki_z(&rodzina, licencja)?;
                wybor = dopasuj_kroj(&nazwa_cel, &pliki);
                if wybor.is_some() {
                    break;
                }
            }
        }
        fs::create_dir_all(&rodzic_cel).map_err(|e| Blad::systemu(e, &rodzic_cel))?;
        if let Some(w) = wybor {
            let dane = zrodlo.plik_z(&rodzina, w.as_str(), licencja)?;
            zapisz_bajty(&cel, &dane)?;
            let lic = if licencja == "ofl" {
                "OFL.txt"
            } else {
                "LICENSE.txt"
            };
            let nazwa_lic = if grupa.as_str() == "latin" || grupa.as_str() == "cjk" {
                lic.to_owned()
            } else {
                format!(
                    "{}-{rodzina}.txt",
                    lic.strip_suffix(".txt").unwrap_or(lic)
                )
            };
            let lic_cel = zlacz(&rodzic_cel, nazwa_lic.as_str());
            if !lic_cel.exists() {
                let dane = zrodlo.plik_z(&rodzina, lic, licencja)?;
                zapisz_bajty(&lic_cel, &dane)?;
            }
            wypisz_linie(&format!(
                "↓ {sciezka} ← google/fonts {licencja}/{rodzina}/{w}"
            ));
        } else if grupa.as_str() == "cjk" && zlacz(mg, MG_CJK).exists() {
            let zrodlo_cjk = zlacz(mg, MG_CJK);
            if WINDOWS {
                if fs::hard_link(&zrodlo_cjk, &cel).is_err() {
                    fs::copy(&zrodlo_cjk, &cel).map_err(|e| Blad::systemu(e, &cel))?;
                }
            } else {
                #[cfg(unix)]
                {
                    let rel = relpath_posix(&zrodlo_cjk, &rodzic_cel)?;
                    std::os::unix::fs::symlink(&rel, &cel)
                        .map_err(|e| Blad::systemu2(e, Path::new(rel.as_str()), &cel))?;
                }
                #[cfg(not(unix))]
                {
                    let _ = (&zrodlo_cjk, &cel);
                }
            }
            zastepcze.push(nazwa_cel);
        } else {
            uwagi.push(format!(
                "{sciezka}: nie ma go w google/fonts; wzór narysuje go krojem zastępczym albo nie wystartuje"
            ));
        }
    }
    if !zastepcze.is_empty() {
        wypisz_linie(&format!(
            "↪ Noto Sans SC zamiast: {}",
            zastepcze.join(", ")
        ));
    }
    Ok(uwagi)
}

pub fn rodziny_stylow(themes_js: &str) -> Vec<String> {
    static RE_BLOK: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"fonts:\s*\{([^}]*)\}").expect("regex bloku fonts"));
    static RE_CYTAT: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r##""([^"]+)""##).expect("regex cytatu"));
    let mut out: Vec<String> = Vec::new();
    let mut widziane = HashSet::new();
    for caps in RE_BLOK.captures_iter(themes_js) {
        let blok = caps.get(1).map(|m| m.as_str()).unwrap_or("");
        for m in RE_CYTAT.captures_iter(blok) {
            if let Some(rodzina) = m.get(1) {
                let nazwa = rodzina.as_str().to_owned();
                if widziane.insert(nazwa.clone()) {
                    out.push(nazwa);
                }
            }
        }
    }
    out
}

pub fn pliki_rodziny(pliki: &[String]) -> Vec<(String, String)> {
    let mut ttf: Vec<String> = pliki
        .iter()
        .filter(|p| {
            let niz = p.to_lowercase();
            (niz.ends_with(".ttf") || niz.ends_with(".otf")) && !niz.contains("italic")
        })
        .cloned()
        .collect();
    ttf.sort();
    if let Some(zmienny) = ttf.iter().find(|p| p.contains('[')) {
        return vec![(zmienny.clone(), "100 900".to_owned())];
    }
    let regular = ttf
        .iter()
        .find(|p| {
            p.rsplit_once('.')
                .map(|(a, _)| a)
                .unwrap_or(p.as_str())
                .ends_with("-Regular")
        })
        .cloned()
        .or_else(|| if ttf.len() == 1 { Some(ttf[0].clone()) } else { None });
    let bold = ttf
        .iter()
        .find(|p| {
            p.rsplit_once('.')
                .map(|(a, _)| a)
                .unwrap_or(p.as_str())
                .ends_with("-Bold")
        })
        .cloned();
    let mut wynik = Vec::new();
    if let Some(p) = regular {
        wynik.push((p, "400".to_owned()));
    }
    if let Some(p) = bold {
        wynik.push((p, "700".to_owned()));
    }
    wynik
}

pub fn kroje_silnikjava(
    sj: &Path,
    zrodlo: Option<&mut GoogleFonts>,
) -> Result<Vec<String>, BladSkryptu> {
    let katalog = zlacz(sj, SILNIKJAVA_KROJE);
    let css_plik = zlacz(&katalog, "fonts.css");
    let rodziny = rodziny_stylow(&czytaj_tekst(&zlacz_wiele(sj, &["src", "themes.js"]))?);
    let naglowek = format!("/* rodziny: {} */", rodziny.join(" | "));
    if css_plik.exists() {
        let css = czytaj_tekst(&css_plik)?;
        let naglowek_nl = format!("{naglowek}\n");
        if css.starts_with(&naglowek_nl) {
            static RE_URL: LazyLock<Regex> =
                LazyLock::new(|| Regex::new(r#"url\("([^"]+)"\)"#).expect("regex url fonts css"));
            let mut wszystkie = true;
            for caps in RE_URL.captures_iter(&css) {
                let p = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                if !zlacz(&katalog, p).exists() {
                    wszystkie = false;
                    break;
                }
            }
            if wszystkie {
                return Ok(Vec::new());
            }
        }
    }
    let mut domyslne = GoogleFonts::new(None);
    let zrodlo: &mut GoogleFonts = match zrodlo {
        Some(z) => z,
        None => &mut domyslne,
    };
    fs::create_dir_all(&katalog).map_err(|e| Blad::systemu(e, &katalog))?;
    static RE_NIE_ALNUM: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"[^a-z0-9]").expect("regex nazwy google fonts"));
    let mut uwagi: Vec<String> = Vec::new();
    let mut css: Vec<String> = vec![naglowek];
    for rodzina in &rodziny {
        let nazwa_gf = RE_NIE_ALNUM
            .replace_all(&rodzina.to_lowercase(), "")
            .into_owned();
        let mut wybor: Vec<(String, String)> = Vec::new();
        let mut licencja = "ofl";
        for lic in ["ofl", "apache"] {
            licencja = lic;
            let pliki = zrodlo.pliki_z(&nazwa_gf, licencja)?;
            wybor = pliki_rodziny(&pliki);
            if !wybor.is_empty() {
                break;
            }
        }
        if wybor.is_empty() {
            uwagi.push(format!(
                "{rodzina}: nie ma jej w google/fonts; styl weźmie następny krój ze swojej listy (zwykle Kalam)"
            ));
            continue;
        }
        for (plik, waga) in &wybor {
            let nazwa_cel = plik
                .replace('[', "-")
                .replace(']', "")
                .replace(',', "-");
            let cel = zlacz(&katalog, nazwa_cel.as_str());
            if !cel.exists() {
                let dane = zrodlo.plik_z(&nazwa_gf, plik.as_str(), licencja)?;
                zapisz_bajty(&cel, &dane)?;
                wypisz_linie(&format!(
                    "↓ {} ← google/fonts {licencja}/{nazwa_gf}/{plik}",
                    nazwa_path(&cel)
                ));
            }
            let lic = if licencja == "ofl" {
                "OFL.txt"
            } else {
                "LICENSE.txt"
            };
            let nazwa_lic = format!(
                "{}-{nazwa_gf}.txt",
                lic.strip_suffix(".txt").unwrap_or(lic)
            );
            let lic_cel = zlacz(&katalog, nazwa_lic.as_str());
            if !lic_cel.exists() {
                let dane = zrodlo.plik_z(&nazwa_gf, lic, licencja)?;
                zapisz_bajty(&lic_cel, &dane)?;
            }
            let kody = znaki_kroju(&cel)?;
            let brak: String = POLSKIE
                .chars()
                .filter(|z| !kody.contains(&(*z as u32)))
                .collect();
            if !brak.is_empty() && waga.as_str() != "700" {
                uwagi.push(format!(
                    "{rodzina}: bez polskich liter {brak}; te litery rysuje następny krój stylu"
                ));
            }
            css.push(format!(
                "@font-face{{font-family:\"{rodzina}\";src:url(\"{}\");font-weight:{waga};font-display:block}}",
                nazwa_path(&cel)
            ));
        }
    }
    let tresc = format!("{}\n", css.join("\n"));
    zapisz_tekst(&css_plik, &tresc)?;
    Ok(uwagi)
}

pub fn msys(sciezka: &str) -> String {
    static RE: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"^([A-Za-z]):[\\/]?(.*)").expect("regex msys"));
    let wynik = match RE.captures(sciezka) {
        Some(caps) => {
            let litera = caps
                .get(1)
                .map(|m| m.as_str().to_ascii_lowercase())
                .unwrap_or_default();
            let reszta = caps.get(2).map(|m| m.as_str()).unwrap_or("");
            format!("/{litera}/{reszta}")
        }
        None => sciezka.to_owned(),
    };
    wynik.replace('\\', "/")
}

pub fn dla_powloki(nazwa: &str, wartosc: &str) -> String {
    if !WINDOWS {
        return wartosc.to_owned();
    }
    if nazwa == "PATH" {
        return wartosc
            .split(';')
            .filter(|c| !c.is_empty())
            .map(msys)
            .collect::<Vec<_>>()
            .join(":");
    }
    wartosc.replace('\\', "/")
}

pub fn uruchom_polecenie(tool: &str, polecenie: &[String]) -> Result<i32, BladSkryptu> {
    let zmienne = env_for(tool)?;
    let path_szukania: Option<String> = zmienne
        .iter()
        .find(|para| para.0.as_str() == "PATH")
        .map(|para| para.1.clone())
        .or_else(|| {
            std::env::var_os("PATH").map(|v| v.to_string_lossy().into_owned())
        });
    static RE_PLACEHOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{([A-Z_][A-Z0-9_]*)\}").expect("regex {NAZWA}"));
    let argv: Vec<String> = polecenie
        .iter()
        .map(|a| {
            RE_PLACEHOLDER
                .replace_all(a, |caps: &regex::Captures<'_>| -> String {
                    let klucz = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                    match zmienne.iter().find(|para| para.0.as_str() == klucz) {
                        Some(para) => para.1.clone(),
                        None => caps
                            .get(0)
                            .map(|m| m.as_str().to_owned())
                            .unwrap_or_default(),
                    }
                })
                .into_owned()
        })
        .collect();
    let pierwszy = argv
        .first()
        .ok_or_else(|| traceback("IndexError", "list index out of range"))?;
    let program0 = program(pierwszy, path_szukania.as_deref())?;
    let mut pelne = vec![program0];
    pelne.extend(argv[1..].iter().cloned());
    let argumenty = bez_wsadu(&pelne)?;
    let status = Command::new(argumenty[0].as_str())
        .args(&argumenty[1..])
        .envs(
            zmienne
                .iter()
                .map(|(k, v)| (k.as_str(), v.as_str())),
        )
        .status()
        .map_err(|e| BladSkryptu::from(Blad::systemu(e, Path::new(argumenty[0].as_str()))))?;
    Ok(proces::kod(status))
}

fn jest_os_error_typ(typ: &str) -> bool {
    matches!(
        typ,
        "OSError"
            | "FileNotFoundError"
            | "PermissionError"
            | "FileExistsError"
            | "BlockingIOError"
            | "IsADirectoryError"
            | "NotADirectoryError"
    )
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    if argv.is_empty() || matches!(argv[0].as_str(), "-h" | "--help") {
        wypisz_linie(system::py_strip(OPIS));
        return Ok(0);
    }
    let cmd = argv[0].as_str();
    if cmd == "sprawdz" {
        let stan = status()?;
        wypisz_linie(&dumps(&stan, false, false, Some(1)));
        return Ok(0);
    }
    if cmd == "env" {
        let tool = argv.get(1).map(String::as_str).unwrap_or("");
        let zmienne = env_for(tool)?;
        for (k, v) in zmienne {
            let wartosc = dla_powloki(&k, &v);
            let zakodowane = dumps(&Value::String(wartosc), false, false, None);
            wypisz_linie(&format!("export {k}={zakodowane}"));
        }
        return Ok(0);
    }
    if cmd == "uruchom" {
        let narz = argv.get(1).map(String::as_str);
        let polecenie: &[String] = if argv.get(2).map(String::as_str) == Some("--") {
            if argv.len() > 3 {
                &argv[3..]
            } else {
                &[]
            }
        } else if argv.len() > 2 {
            &argv[2..]
        } else {
            &[]
        };
        let Some(narz) = narz else {
            return Err(BladSkryptu::SystemExit(
                "uruchom <narzędzie> -- <polecenie> [argumenty]".to_owned(),
            ));
        };
        if polecenie.is_empty() {
            return Err(BladSkryptu::SystemExit(
                "uruchom <narzędzie> -- <polecenie> [argumenty]".to_owned(),
            ));
        }
        return uruchom_polecenie(narz, polecenie);
    }
    if cmd == "kroje" {
        if argv.len() < 2 {
            return Err(BladSkryptu::SystemExit(
                "kroje <katalog z fonts.css>".to_owned(),
            ));
        }
        let katalog = system::pathlib(Path::new(argv[1].as_str()).as_os_str());
        match kroje(&katalog, None) {
            Ok(uwagi) => {
                let tekst = if uwagi.is_empty() {
                    "kroje gotowe, wszystkie z polskimi znakami".to_owned()
                } else {
                    uwagi
                        .iter()
                        .map(|u| format!("! {u}"))
                        .collect::<Vec<_>>()
                        .join("\n")
                };
                wypisz_linie(&tekst);
                return Ok(if uwagi.is_empty() { 0 } else { 1 });
            }
            Err(blad) => {
                if let BladSkryptu::Traceback { typ, tekst } = &blad {
                    if typ.as_str() == "subprocess.CalledProcessError"
                        || jest_os_error_typ(typ.as_str())
                    {
                        eprintln!("! nie mogę pobrać krojów z google/fonts: {tekst}");
                        return Ok(1);
                    }
                }
                return Err(blad);
            }
        }
    }
    if cmd == "link" {
        if argv.len() < 2 {
            return Err(BladSkryptu::SystemExit("link <katalog>".to_owned()));
        }
        let katalog = system::pathlib(Path::new(argv[1].as_str()).as_os_str());
        let wynik = link(&katalog)?;
        wypisz_linie(&as_posix(&wynik));
        return Ok(0);
    }
    if cmd == "instaluj" {
        let what = argv.get(1).map(String::as_str).unwrap_or("wszystko");
        type Krok = fn() -> Result<(), BladSkryptu>;
        let steps: Option<Vec<Krok>> = match what {
            "motion" => Some(vec![install_motion as Krok]),
            "lemo" => Some(vec![install_lemo as Krok]),
            "anidoodle" => Some(vec![install_anidoodle as Krok]),
            "animacja" => Some(vec![install_animacja as Krok]),
            "remotion" => Some(vec![install_remotion as Krok]),
            "shotcraft" => Some(vec![install_shotcraft as Krok]),
            "html" => Some(vec![install_html as Krok]),
            "lottie" => Some(vec![install_lottie as Krok]),
            "mg" => Some(vec![install_mg as Krok]),
            "mgaudio" => Some(vec![install_mgaudio as Krok]),
            "earshot" => Some(vec![install_earshot as Krok]),
            "huashu" => Some(vec![install_huashu as Krok]),
            "silnikjava" => Some(vec![install_silnikjava as Krok]),
            "wszystko" => {
                let mut kroki: Vec<Krok> = vec![
                    install_motion as Krok,
                    install_html as Krok,
                    install_anidoodle as Krok,
                    install_animacja as Krok,
                    install_lemo as Krok,
                    install_shotcraft as Krok,
                    install_lottie as Krok,
                    install_mg as Krok,
                    install_huashu as Krok,
                    install_silnikjava as Krok,
                ];
                if dodatek("mgaudio") {
                    kroki.push(install_mgaudio as Krok);
                }
                if dodatek("earshot") {
                    kroki.push(install_earshot as Krok);
                }
                Some(kroki)
            }
            _ => None,
        };
        let Some(steps) = steps else {
            return Err(BladSkryptu::SystemExit(format!(
                "instaluj: {} | wszystko",
                TOOLS.join(" | ")
            )));
        };
        if przegladarka().is_none() {
            let komunikat = zmienna_niepusta("JARVO_CHROME_BRAK").unwrap_or_else(|| {
                "Brak Google Chrome: zainstaluj go ze strony https://www.google.com/chrome.".to_owned()
            });
            eprintln!("! {komunikat}");
        }
        for step in steps {
            step()?;
        }
        let stan = status()?;
        wypisz_linie(&dumps(&stan, false, false, Some(1)));
        return Ok(0);
    }
    Err(BladSkryptu::SystemExit(format!(
        "nieznane polecenie: {cmd}"
    )))
}

/// Uruchamia `narzedzia.py` z argumentami `argv` (bez nazwy skryptu).
pub fn uruchom(argv: &[String]) -> i32 {
    if let Ok(mut zapisane) = ARGV_BEZ_PROGRAMU.lock() {
        *zapisane = argv
            .iter()
            .map(|s| OsString::from(s.as_str()))
            .collect();
    }
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
