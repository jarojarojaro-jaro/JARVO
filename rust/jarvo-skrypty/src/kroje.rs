//! Natywne wejście skryptu `kroje.py`: kroje OFL (Fontsource) do napisów i typografii.
//!
//! Wyrocznia: `scripts/kroje.py` z commita `0a30e08f` (ten sam plik co w `c69cbc2b`). Pobieranie plików,
//! sumy SHA-256, `kroje.css` i sprawdzenie zgodności są tutaj; bez PyO3 i bez wywoływania Pythona.

use std::collections::{BTreeSet, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

use serde_json::{Map, Value};

use jarvo_rdzen::fundament::json::dumps;
use jarvo_rdzen::fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::siec::Klient;
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::instalator::nazwa_wyjatku_rdzenia;
use jarvo_rdzen::profiles_eksperyment::parsuj_json;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use jarvo_rdzen::Blad;

const OPIS: &str = r##"Kroje do napisów i typografii (OFL, lokalnie): pobranie, CSS i sprawdzenie zgodności.

Pliki woff2 z pakietów Fontsource (npm, wersje przypięte w KROJE) leżą w hq/web/fonts/kroje/ razem z licencjami
OFL i kroje.css (@font-face, generowany). Edytor HQ ładuje kroje.css ze style.css, a render agenta i eksport
typografii wstawiają te same pliki jako data: URL (edytor.kroje_css), więc nic nie idzie do Google Fonts.

    python3 scripts/kroje.py pobierz     # pobierz brakujące pliki i licencje (sieć: cdn.jsdelivr.net)
    python3 scripts/kroje.py css         # wygeneruj kroje.css z KROJE
    python3 scripts/kroje.py sprawdz     # pliki, sumy SHA-256 i kroje.css zgodne z KROJE (test i CI)
"##;

const CDN: &str = "https://cdn.jsdelivr.net/npm";
const UA: &str = "Python-urllib/3.13";
const LATIN: &str = "U+0000-00FF, U+0131, U+0152-0153, U+02BB-02BC, U+02C6, U+02DA, U+02DC, U+0304, U+0308, U+0329, U+2000-206F, \
U+20AC, U+2122, U+2191, U+2193, U+2212, U+2215, U+FEFF, U+FFFD";
const LATIN_EXT: &str = "U+0100-02BA, U+02BD-02C5, U+02C7-02CC, U+02CE-02D7, U+02DD-02FF, U+0304, U+0308, U+0329, U+1D00-1DBF, \
U+1E00-1E9F, U+1EF2-1EFF, U+2020, U+20A0-20AB, U+20AD-20C0, U+2113, U+2C60-2C7F, U+A720-A7FF";

#[derive(Debug)]
struct Kroj {
    family: &'static str,
    pkg: &'static str,
    ver: &'static str,
    faces: &'static [(&'static str, &'static str, &'static str)],
}

#[derive(Debug)]
struct Plik {
    kroj: &'static Kroj,
    name: String,
    w: &'static str,
    st: &'static str,
    rng: &'static str,
}

static KROJE: &[Kroj] = &[
    Kroj { family: "Anton", pkg: "@fontsource/anton", ver: "5.3.0", faces: &[("anton-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Bebas Neue", pkg: "@fontsource/bebas-neue", ver: "5.3.0", faces: &[("bebas-neue-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Barlow Condensed", pkg: "@fontsource/barlow-condensed", ver: "5.3.0", faces: &[("barlow-condensed-{s}-600-normal", "600", "normal"), ("barlow-condensed-{s}-800-normal", "800", "normal"), ("barlow-condensed-{s}-800-italic", "800", "italic")] },
    Kroj { family: "Oswald", pkg: "@fontsource-variable/oswald", ver: "5.3.0", faces: &[("oswald-{s}-wght-normal", "200 700", "normal")] },
    Kroj { family: "Playfair Display", pkg: "@fontsource-variable/playfair-display", ver: "5.3.0", faces: &[("playfair-display-{s}-wght-normal", "400 900", "normal"), ("playfair-display-{s}-wght-italic", "400 900", "italic")] },
    Kroj { family: "Caveat", pkg: "@fontsource-variable/caveat", ver: "5.3.0", faces: &[("caveat-{s}-wght-normal", "400 700", "normal")] },
    Kroj { family: "Rubik Dirt", pkg: "@fontsource/rubik-dirt", ver: "5.3.0", faces: &[("rubik-dirt-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Bricolage Grotesque", pkg: "@fontsource-variable/bricolage-grotesque", ver: "5.3.0", faces: &[("bricolage-grotesque-{s}-wght-normal", "200 800", "normal")] },
    Kroj { family: "JetBrains Mono", pkg: "@fontsource-variable/jetbrains-mono", ver: "5.3.0", faces: &[("jetbrains-mono-{s}-wght-normal", "100 800", "normal")] },
    Kroj { family: "Montserrat", pkg: "@fontsource-variable/montserrat", ver: "5.3.0", faces: &[("montserrat-{s}-wght-normal", "100 900", "normal"), ("montserrat-{s}-wght-italic", "100 900", "italic")] },
    Kroj { family: "Titan One", pkg: "@fontsource/titan-one", ver: "5.3.0", faces: &[("titan-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Baloo 2", pkg: "@fontsource-variable/baloo-2", ver: "5.3.0", faces: &[("baloo-2-{s}-wght-normal", "400 800", "normal")] },
    Kroj { family: "Bangers", pkg: "@fontsource/bangers", ver: "5.3.0", faces: &[("bangers-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Instrument Serif", pkg: "@fontsource/instrument-serif", ver: "5.3.0", faces: &[("instrument-serif-{s}-400-normal", "400", "normal"), ("instrument-serif-{s}-400-italic", "400", "italic")] },
    Kroj { family: "Space Grotesk", pkg: "@fontsource-variable/space-grotesk", ver: "5.3.0", faces: &[("space-grotesk-{s}-wght-normal", "300 700", "normal")] },
    Kroj { family: "Unbounded", pkg: "@fontsource-variable/unbounded", ver: "5.3.0", faces: &[("unbounded-{s}-wght-normal", "200 900", "normal")] },
    Kroj { family: "Shrikhand", pkg: "@fontsource/shrikhand", ver: "5.3.0", faces: &[("shrikhand-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Pacifico", pkg: "@fontsource/pacifico", ver: "5.3.0", faces: &[("pacifico-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Tilt Neon", pkg: "@fontsource/tilt-neon", ver: "5.3.0", faces: &[("tilt-neon-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Poppins", pkg: "@fontsource/poppins", ver: "5.3.0", faces: &[("poppins-{s}-500-normal", "500", "normal"), ("poppins-{s}-800-normal", "800", "normal")] },
    Kroj { family: "Inter", pkg: "@fontsource-variable/inter", ver: "5.3.0", faces: &[("inter-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Archivo Black", pkg: "@fontsource/archivo-black", ver: "5.3.0", faces: &[("archivo-black-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Rubik", pkg: "@fontsource-variable/rubik", ver: "5.3.0", faces: &[("rubik-{s}-wght-normal", "300 900", "normal")] },
    Kroj { family: "League Spartan", pkg: "@fontsource-variable/league-spartan", ver: "5.3.0", faces: &[("league-spartan-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Kanit", pkg: "@fontsource/kanit", ver: "5.3.0", faces: &[("kanit-{s}-800-normal", "800", "normal"), ("kanit-{s}-800-italic", "800", "italic")] },
    Kroj { family: "Outfit", pkg: "@fontsource-variable/outfit", ver: "5.3.0", faces: &[("outfit-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Syne", pkg: "@fontsource-variable/syne", ver: "5.3.0", faces: &[("syne-{s}-wght-normal", "400 800", "normal")] },
    Kroj { family: "Raleway", pkg: "@fontsource-variable/raleway", ver: "5.3.0", faces: &[("raleway-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Teko", pkg: "@fontsource-variable/teko", ver: "5.3.0", faces: &[("teko-{s}-wght-normal", "300 700", "normal")] },
    Kroj { family: "Fjalla One", pkg: "@fontsource/fjalla-one", ver: "5.3.0", faces: &[("fjalla-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Staatliches", pkg: "@fontsource/staatliches", ver: "5.3.0", faces: &[("staatliches-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Big Shoulders Display", pkg: "@fontsource-variable/big-shoulders-display", ver: "5.3.0", faces: &[("big-shoulders-display-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Saira Condensed", pkg: "@fontsource/saira-condensed", ver: "5.3.0", faces: &[("saira-condensed-{s}-800-normal", "800", "normal")] },
    Kroj { family: "Nunito", pkg: "@fontsource-variable/nunito", ver: "5.3.0", faces: &[("nunito-{s}-wght-normal", "200 1000", "normal")] },
    Kroj { family: "Paytone One", pkg: "@fontsource/paytone-one", ver: "5.3.0", faces: &[("paytone-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "DynaPuff", pkg: "@fontsource-variable/dynapuff", ver: "5.3.0", faces: &[("dynapuff-{s}-wght-normal", "400 700", "normal")] },
    Kroj { family: "Coiny", pkg: "@fontsource/coiny", ver: "5.3.0", faces: &[("coiny-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Grandstander", pkg: "@fontsource-variable/grandstander", ver: "5.3.0", faces: &[("grandstander-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Abril Fatface", pkg: "@fontsource/abril-fatface", ver: "5.3.0", faces: &[("abril-fatface-{s}-400-normal", "400", "normal")] },
    Kroj { family: "DM Serif Display", pkg: "@fontsource/dm-serif-display", ver: "5.3.0", faces: &[("dm-serif-display-{s}-400-normal", "400", "normal"), ("dm-serif-display-{s}-400-italic", "400", "italic")] },
    Kroj { family: "Lora", pkg: "@fontsource-variable/lora", ver: "5.3.0", faces: &[("lora-{s}-wght-normal", "400 700", "normal")] },
    Kroj { family: "Bodoni Moda", pkg: "@fontsource-variable/bodoni-moda", ver: "5.3.0", faces: &[("bodoni-moda-{s}-wght-normal", "400 900", "normal")] },
    Kroj { family: "Cormorant Garamond", pkg: "@fontsource/cormorant-garamond", ver: "5.3.0", faces: &[("cormorant-garamond-{s}-600-normal", "600", "normal"), ("cormorant-garamond-{s}-600-italic", "600", "italic")] },
    Kroj { family: "Fraunces", pkg: "@fontsource-variable/fraunces", ver: "5.3.0", faces: &[("fraunces-{s}-wght-normal", "100 900", "normal")] },
    Kroj { family: "Alfa Slab One", pkg: "@fontsource/alfa-slab-one", ver: "5.3.0", faces: &[("alfa-slab-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Yeseva One", pkg: "@fontsource/yeseva-one", ver: "5.3.0", faces: &[("yeseva-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Dancing Script", pkg: "@fontsource-variable/dancing-script", ver: "5.3.0", faces: &[("dancing-script-{s}-wght-normal", "400 700", "normal")] },
    Kroj { family: "Lobster", pkg: "@fontsource/lobster", ver: "5.3.0", faces: &[("lobster-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Kaushan Script", pkg: "@fontsource/kaushan-script", ver: "5.3.0", faces: &[("kaushan-script-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Great Vibes", pkg: "@fontsource/great-vibes", ver: "5.3.0", faces: &[("great-vibes-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Amatic SC", pkg: "@fontsource/amatic-sc", ver: "5.3.0", faces: &[("amatic-sc-{s}-700-normal", "700", "normal")] },
    Kroj { family: "Caveat Brush", pkg: "@fontsource/caveat-brush", ver: "5.3.0", faces: &[("caveat-brush-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Patrick Hand", pkg: "@fontsource/patrick-hand", ver: "5.3.0", faces: &[("patrick-hand-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Sedgwick Ave", pkg: "@fontsource/sedgwick-ave", ver: "5.3.0", faces: &[("sedgwick-ave-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Righteous", pkg: "@fontsource/righteous", ver: "5.3.0", faces: &[("righteous-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Bungee", pkg: "@fontsource/bungee", ver: "5.3.0", faces: &[("bungee-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Monoton", pkg: "@fontsource/monoton", ver: "5.3.0", faces: &[("monoton-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Press Start 2P", pkg: "@fontsource/press-start-2p", ver: "5.3.0", faces: &[("press-start-2p-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Rubik Glitch", pkg: "@fontsource/rubik-glitch", ver: "5.3.0", faces: &[("rubik-glitch-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Rubik Bubbles", pkg: "@fontsource/rubik-bubbles", ver: "5.3.0", faces: &[("rubik-bubbles-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Russo One", pkg: "@fontsource/russo-one", ver: "5.3.0", faces: &[("russo-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Black Ops One", pkg: "@fontsource/black-ops-one", ver: "5.3.0", faces: &[("black-ops-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Sigmar", pkg: "@fontsource/sigmar", ver: "5.3.0", faces: &[("sigmar-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Rammetto One", pkg: "@fontsource/rammetto-one", ver: "5.3.0", faces: &[("rammetto-one-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Audiowide", pkg: "@fontsource/audiowide", ver: "5.3.0", faces: &[("audiowide-{s}-400-normal", "400", "normal")] },
    Kroj { family: "Chakra Petch", pkg: "@fontsource/chakra-petch", ver: "5.3.0", faces: &[("chakra-petch-{s}-700-normal", "700", "normal")] },
    Kroj { family: "Space Mono", pkg: "@fontsource/space-mono", ver: "5.3.0", faces: &[("space-mono-{s}-700-normal", "700", "normal")] },
    Kroj { family: "Major Mono Display", pkg: "@fontsource/major-mono-display", ver: "5.3.0", faces: &[("major-mono-display-{s}-400-normal", "400", "normal")] },
];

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

/// `ROOT = Path(__file__).resolve().parents[1]`: `JARVO_REPO`, potem obok programu albo w bieżącym katalogu.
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
        if zlacz_wiele(&korzen, &["scripts", "kroje.py"]).is_file()
            || zlacz_wiele(&korzen, &["hq", "web", "fonts", "kroje"]).is_dir()
        {
            return zrealizuj(&korzen);
        }
    }
    zrealizuj(Path::new("."))
}

fn katalog_krojow() -> PathBuf {
    zlacz_wiele(&katalog_repo(), &["hq", "web", "fonts", "kroje"])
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

fn pobierz_url_lazy(klient: &mut Option<Klient>, url: &str) -> Result<Vec<u8>, BladSkryptu> {
    if klient.is_none() {
        *klient = Some(Klient::nowy().map_err(BladSkryptu::from)?);
    }
    pobierz_url(klient.as_ref().unwrap(), url)
}

fn pobierz_url(klient: &Klient, url: &str) -> Result<Vec<u8>, BladSkryptu> {
    let odp = klient
        .odpowiedz(url, UA, &[], 0)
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

fn pliki() -> Vec<Plik> {
    let mut wynik = Vec::new();
    for kroj in KROJE {
        for &(stem, w, st) in kroj.faces {
            for &(sub, rng) in &[("latin", LATIN), ("latin-ext", LATIN_EXT)] {
                let name = format!("{}.woff2", stem.replace("{s}", sub));
                wynik.push(Plik {
                    kroj,
                    name,
                    w,
                    st,
                    rng,
                });
            }
        }
    }
    wynik
}

fn licencja(k: &Kroj) -> String {
    format!("OFL-{}.txt", k.family.replace(' ', ""))
}

fn css() -> String {
    let head = "/* Kroje OFL do napisów i typografii (Fontsource, wersje w scripts/kroje.py). Plik generowany:\n   python3 scripts/kroje.py css. Polskie znaki: podzbiór latin-ext. */\n";
    let mut out = String::from(head);
    for (i, p) in pliki().iter().enumerate() {
        if i > 0 {
            out.push('\n');
        }
        out.push_str(&format!(
            "@font-face {{ font-family: \"{}\"; font-style: {}; font-weight: {}; font-display: swap; src: url({}) format(\"woff2\"); unicode-range: {}; }}",
            p.kroj.family, p.st, p.w, p.name, p.rng
        ));
    }
    out.push('\n');
    out
}

fn jako_map<'a>(v: &'a Value, atrybut: &str) -> Result<&'a Map<String, Value>, BladSkryptu> {
    match v {
        Value::Object(m) => Ok(m),
        inne => Err(traceback(
            "AttributeError",
            format!(
                "'{}' object has no attribute '{atrybut}'",
                jarvo_rdzen::fundament::json::typ_pythona(inne)
            ),
        )),
    }
}

fn pobierz() -> Result<i32, BladSkryptu> {
    let dir = katalog_krojow();
    utworz_katalog(&dir, true, true)?;
    let sumy_path = zlacz(&dir, "sumy.json");
    let mut sumy: Map<String, Value> = if istnieje(&sumy_path) {
        let tekst = czytaj_tekst(&sumy_path)?;
        let wartosc = parsuj_json(&tekst)?;
        jako_map(&wartosc, "get")?.clone()
    } else {
        Map::new()
    };
    let mut klient: Option<Klient> = None;
    for p in pliki() {
        let dest = zlacz(&dir, &p.name);
        if !istnieje(&dest) {
            let url = format!("{CDN}/{}@{}/files/{}", p.kroj.pkg, p.kroj.ver, p.name);
            let dane = pobierz_url_lazy(&mut klient, &url)?;
            zapisz_bajty(&dest, &dane)?;
            let rozmiar = fs::metadata(&dest).map_err(|e| Blad::systemu(e, &dest))?.len();
            wypisz_stdout(&format!("pobrano {} ({} KB)\n", p.name, rozmiar / 1024));
        }
        let dane = przenosne::czytaj(&dest, 10)?;
        let hash = sha256_hex(&dane);
        if !sumy.contains_key(&p.name) {
            sumy.insert(p.name.clone(), Value::String(hash));
        }
    }
    for k in KROJE {
        let nazwa = licencja(k);
        let dest = zlacz(&dir, &nazwa);
        if !istnieje(&dest) {
            let url = format!("{CDN}/{}@{}/LICENSE", k.pkg, k.ver);
            let dane = pobierz_url_lazy(&mut klient, &url)?;
            zapisz_bajty(&dest, &dane)?;
        }
        let dane = przenosne::czytaj(&dest, 10)?;
        let hash = sha256_hex(&dane);
        if !sumy.contains_key(&nazwa) {
            sumy.insert(nazwa, Value::String(hash));
        }
    }
    let mut posortowane = Map::new();
    let mut klucze: Vec<&String> = sumy.keys().collect();
    klucze.sort();
    for klucz in klucze {
        if let Some(wartosc) = sumy.get(klucz) {
            posortowane.insert(klucz.clone(), wartosc.clone());
        }
    }
    let json = format!("{}\n", dumps(&Value::Object(posortowane), true, false, Some(1)));
    zapisz_tekst(&sumy_path, &json)?;
    let css_path = zlacz(&dir, "kroje.css");
    zapisz_tekst(&css_path, &css())?;
    sprawdz()
}

fn bledy() -> Result<Vec<String>, BladSkryptu> {
    let mut out = Vec::new();
    let dir = katalog_krojow();
    let sumy_path = zlacz(&dir, "sumy.json");
    let sumy: Map<String, Value> = if istnieje(&sumy_path) {
        let tekst = czytaj_tekst(&sumy_path)?;
        let wartosc = parsuj_json(&tekst)?;
        jako_map(&wartosc, "get")?.clone()
    } else {
        Map::new()
    };
    let pliki_woff = pliki();
    let mut potrzebne: Vec<String> = pliki_woff.iter().map(|p| p.name.clone()).collect();
    for k in KROJE {
        potrzebne.push(licencja(k));
    }
    for name in &potrzebne {
        let p = zlacz(&dir, name);
        if !p.is_file() {
            out.push(format!("brak pliku {name} (python3 scripts/kroje.py pobierz)"));
        } else {
            let dane = przenosne::czytaj(&p, 10)?;
            let hash = sha256_hex(&dane);
            if sumy.get(name).and_then(Value::as_str) != Some(hash.as_str()) {
                out.push(format!("suma SHA-256 {name} niezgodna z sumy.json"));
            }
        }
    }
    let potrzebne_zbior: HashSet<&str> = potrzebne.iter().map(String::as_str).collect();
    let zbedne: BTreeSet<&str> = sumy
        .keys()
        .map(String::as_str)
        .filter(|k| !potrzebne_zbior.contains(k))
        .collect();
    if !zbedne.is_empty() {
        out.push(format!(
            "sumy.json ma pliki spoza KROJE: {}",
            zbedne.into_iter().collect::<Vec<_>>().join(", ")
        ));
    }
    let cssp = zlacz(&dir, "kroje.css");
    if !cssp.is_file() || czytaj_tekst(&cssp)? != css() {
        out.push("kroje.css niezgodny z KROJE (python3 scripts/kroje.py css)".to_owned());
    }
    Ok(out)
}

fn sprawdz() -> Result<i32, BladSkryptu> {
    let err = bledy()?;
    for e in &err {
        wypisz_stdout(&format!("BŁĄD: {e}\n"));
    }
    if err.is_empty() {
        wypisz_stdout(&format!(
            "OK: {} rodzin, {} plików woff2\n",
            KROJE.len(),
            pliki().len()
        ));
    }
    Ok(if err.is_empty() { 0 } else { 1 })
}

fn main(argv: &[String]) -> Result<i32, BladSkryptu> {
    let cmd = argv.first().map(String::as_str).unwrap_or("sprawdz");
    if cmd == "pobierz" {
        return pobierz();
    }
    if cmd == "css" {
        let dir = katalog_krojow();
        let css_path = zlacz(&dir, "kroje.css");
        zapisz_tekst(&css_path, &css())?;
        return sprawdz();
    }
    if cmd == "sprawdz" {
        return sprawdz();
    }
    wypisz_stdout(&format!("{OPIS}\n"));
    Ok(2)
}

/// Uruchamia `kroje.py` z argumentami `argv` (bez nazwy skryptu); `prog` to `kroje.py`.
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(&blad),
    }
}
