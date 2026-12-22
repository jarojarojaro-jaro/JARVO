//! Natywne wejście skryptu `brand_extract.py` (profil `jarvo-web`): ekstrakcja systemu designu ze strony
//! (dembrandt) do brand kitu.
//!
//! Chrome z systemu (`CHROME_PATH`) i narzędzia npm pochodzą ze wspólnych funkcji `audit.rs`; dembrandt
//! dostaje `BROWSER_CDP_ENDPOINT` z lokalnego portu DevTools. Bez PyO3 i bez wywoływania Pythona; wypisujemy
//! te same teksty na stdout i stderr oraz zwracamy kod wyjścia jak `sys.exit(main())`.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa};
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_fundament::proces;
use jarvo_narzedzia::profiles_eksperyment::parsuj_json;
use jarvo_narzedzia::profiles_mobile_lib;
use jarvo_fundament::przenosne;
use serde_json::{Map, Value};

use crate::audit::{bez_piaskownicy, brak_chrome, chrome_path, jako_posix, program_npm, utf8};

const UZYCIE: &str = "Użycie: brand_extract.py <url> <slug> [--pages N] [--kit <ścieżka w skarbcu>]";
const CZAS_STARTU_CHROME: f64 = 30.0;

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let mut bledy = io::stderr().lock();
    let _ = bledy.write_all(tekst.as_bytes());
    let _ = bledy.flush();
}

fn wypisz_traceback(blad: &Blad) {
    wypisz_stderr(&format!(
        "Traceback (most recent call last):\n  {}: {blad}\n",
        jarvo_logika_instalacji::instalator::nazwa_wyjatku_rdzenia(blad)
    ));
}

fn blad(tekst: &str, kod: i32) -> i32 {
    wypisz_stderr(&format!("{tekst}\n"));
    kod
}

fn ma_dysk(s: &str) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0].is_ascii_alphabetic() && b[1] == b':'
}

enum BladChrome {
    Runtime(String),
    Rdzen(Blad),
}

struct ChromeCdp {
    dziecko: Child,
    endpoint: String,
}

impl Drop for ChromeCdp {
    fn drop(&mut self) {
        if let Ok(Some(_)) = self.dziecko.try_wait() {
            return;
        }
        let _ = self.dziecko.kill();
        let _ = self.dziecko.wait();
    }
}

/// `chrome_cdp(profil)`: Chrome z systemu w tle z własnym profilem i portem DevTools; Drop kończy proces.
fn uruchom_chrome(profil: &Path) -> Result<ChromeCdp, BladChrome> {
    let chrome = match chrome_path() {
        Some(c) if Path::new(&c).is_file() => c,
        _ => return Err(BladChrome::Runtime(brak_chrome())),
    };
    let mut cmd = Command::new(&chrome);
    cmd.arg("--headless=new")
        .arg(format!("--user-data-dir={}", tekst_sciezki(profil)))
        .arg("--remote-debugging-port=0")
        .arg("--no-first-run")
        .arg("--no-default-browser-check")
        .arg("--disable-extensions")
        .arg("--disable-blink-features=AutomationControlled");
    if bez_piaskownicy(None) {
        cmd.arg("--no-sandbox");
    }
    cmd.arg("about:blank")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let dziecko = cmd
        .spawn()
        .map_err(|e| BladChrome::Rdzen(Blad::systemu(e, Path::new(&chrome))))?;
    let mut cdp = ChromeCdp {
        dziecko,
        endpoint: String::new(),
    };
    let plik = zlacz(profil, "DevToolsActivePort");
    let start = Instant::now();
    let limit = Duration::from_secs_f64(CZAS_STARTU_CHROME);
    let mut port = String::new();
    loop {
        if !port.is_empty() {
            break;
        }
        match cdp.dziecko.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) => {}
            Err(e) => {
                return Err(BladChrome::Rdzen(Blad::systemu(e, Path::new(&chrome))));
            }
        }
        if start.elapsed() >= limit {
            break;
        }
        if let Ok(tekst) = fs::read_to_string(&plik) {
            let pierwsza = tekst.split('\n').next().unwrap_or("");
            port = jarvo_fundament::system::py_strip(pierwsza).to_owned();
        }
        if port.is_empty() {
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    if port.is_empty() || !port.chars().all(|c| c.is_ascii_digit()) {
        return Err(BladChrome::Runtime(format!(
            "Google Chrome ({chrome}) nie otworzył portu DevTools w 30 s"
        )));
    }
    cdp.endpoint = format!("http://127.0.0.1:{port}");
    Ok(cdp)
}

struct KatalogTymczasowy {
    sciezka: PathBuf,
}

impl KatalogTymczasowy {
    fn nowy(prefix: &str) -> Result<Self, Blad> {
        static LICZNIK: AtomicU64 = AtomicU64::new(0);
        let baza = jarvo_fundament::system::abspath(std::env::temp_dir().as_os_str())
            .map_err(Blad::bez_sciezki)?;
        let znaki = b"abcdefghijklmnopqrstuvwxyz0123456789_";
        for _ in 0..1000 {
            let nr = LICZNIK.fetch_add(1, Ordering::Relaxed);
            let czas = SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .map_or(0, |d| d.as_nanos());
            let mut ziarno = (u128::from(std::process::id()) << 32) ^ czas ^ u128::from(nr);
            let mut ogon = String::with_capacity(8);
            for _ in 0..8 {
                ziarno = ziarno
                    .wrapping_mul(6364136223846793005)
                    .wrapping_add(1442695040888963407);
                ogon.push(znaki[((ziarno >> 64) as usize) % znaki.len()] as char);
            }
            let p = zlacz(&baza, &format!("{prefix}{ogon}"));
            match fs::create_dir(&p) {
                Ok(()) => {
                    #[cfg(unix)]
                    {
                        use std::os::unix::fs::PermissionsExt;
                        let _ = fs::set_permissions(&p, fs::Permissions::from_mode(0o700));
                    }
                    return Ok(Self { sciezka: p });
                }
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(Blad::systemu(e, &p)),
            }
        }
        Err(Blad::komunikat(
            Rodzaj::PlikIstnieje,
            "[Errno 17] No usable temporary directory name found",
        ))
    }
}

impl Drop for KatalogTymczasowy {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.sciezka);
    }
}

fn pasuje_glob(nazwa: &str, wzor: &str) -> bool {
    if let Some(rest) = wzor.strip_prefix('*') {
        nazwa.ends_with(rest)
    } else if let Some(prefix) = wzor.strip_suffix('*') {
        nazwa.starts_with(prefix)
    } else {
        nazwa == wzor
    }
}

fn glob_w(katalog: &Path, segmenty: &[&str], wynik: &mut Vec<PathBuf>) {
    if segmenty.is_empty() {
        return;
    }
    let Ok(wpisy) = fs::read_dir(katalog) else {
        return;
    };
    let segment = segmenty[0];
    let reszta = &segmenty[1..];
    for wpis in wpisy.flatten() {
        let nazwa = wpis.file_name().to_string_lossy().into_owned();
        if !pasuje_glob(&nazwa, segment) {
            continue;
        }
        let pelna = wpis.path();
        if reszta.is_empty() {
            wynik.push(pelna);
        } else if pelna.is_dir() {
            glob_w(&pelna, reszta, wynik);
        }
    }
}

/// `najnowszy(wzor, katalog)`: najnowszy plik pasujący do wzorca (jak `Path.glob`), po `st_mtime`.
fn najnowszy(wzor: &str, katalog: &Path) -> Option<PathBuf> {
    let segmenty: Vec<&str> = wzor.split('/').collect();
    let mut pliki = Vec::new();
    glob_w(katalog, &segmenty, &mut pliki);
    let mut z_czasem: Vec<(f64, PathBuf)> = pliki
        .into_iter()
        .filter_map(|p| {
            let meta = fs::metadata(&p).ok()?;
            let czas = meta
                .modified()
                .ok()?
                .duration_since(UNIX_EPOCH)
                .map_or(0.0, |d| d.as_secs_f64());
            Some((czas, p))
        })
        .collect();
    z_czasem.sort_by(|a, b| b.0.partial_cmp(&a.0).unwrap_or(std::cmp::Ordering::Equal));
    z_czasem.into_iter().next().map(|(_, p)| p)
}

fn kopiuj_plik(zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
    let dane = przenosne::czytaj(zrodlo, 10)?;
    fs::write(cel, &dane).map_err(|e| Blad::systemu(e, cel))
}

/// Uruchamia `brand_extract.py` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    utf8();
    if argv.len() < 2 || argv[0] == "-h" || argv[0] == "--help" {
        return blad(UZYCIE, 2);
    }
    let url = argv[0].clone();
    let slug = argv[1].clone();
    let mut reszta = &argv[2..];
    let mut strony = "3".to_owned();
    let mut kit_rel = format!("brands/{slug}");
    while !reszta.is_empty() {
        if (reszta[0] == "--pages" || reszta[0] == "--kit") && reszta.len() > 1 {
            if reszta[0] == "--pages" {
                strony = reszta[1].clone();
            } else {
                kit_rel = reszta[1].clone();
            }
            reszta = &reszta[2..];
        } else {
            return blad(UZYCIE, 2);
        }
    }
    if kit_rel.is_empty()
        || kit_rel.starts_with('/')
        || kit_rel.contains("..")
        || kit_rel.contains('\\')
        || ma_dysk(&kit_rel)
    {
        return blad("--kit: ścieżka względna w skarbcu, bez \"..\"", 2);
    }
    let dembrandt = match program_npm("dembrandt", None) {
        Some(d) => d,
        None => {
            return blad(
                "brak dembrandt (paczka npm floty w NODE_PATH, infra/node/package.json)",
                1,
            );
        }
    };
    let skarbiec_os = match std::env::var_os("JARVO_KNOWLEDGE_DIR").filter(|v| !v.is_empty()) {
        Some(v) => v,
        None => {
            return blad("brak JARVO_KNOWLEDGE_DIR w otoczeniu (lub podaj --kit)", 2);
        }
    };
    let skarbiec = jarvo_fundament::system::pathlib(&skarbiec_os);
    let kit = zlacz(&skarbiec, kit_rel.trim_end_matches('/'));
    let marka = kit_rel.starts_with("brands/");
    let katalog_zrzutow = zlacz(&kit, "screenshots");
    if let Err(e) = fs::create_dir_all(&katalog_zrzutow) {
        wypisz_traceback(&Blad::systemu(e, &katalog_zrzutow));
        return 1;
    }
    if marka {
        let katalog_logo = zlacz(&kit, "logo");
        if let Err(e) = fs::create_dir_all(&katalog_logo) {
            wypisz_traceback(&Blad::systemu(e, &katalog_logo));
            return 1;
        }
    }
    let praca = match KatalogTymczasowy::nowy("brand_extract-") {
        Ok(k) => k,
        Err(b) => {
            wypisz_traceback(&b);
            return 1;
        }
    };
    let praca_sciezka = praca.sciezka.clone();
    let mut wspolne = Vec::new();
    if bez_piaskownicy(None) {
        wspolne.push("--no-sandbox".to_owned());
    }
    wspolne.push("--crawl".to_owned());
    wspolne.push(strony);
    wspolne.push("--slow".to_owned());

    wypisz_stderr("▶ dembrandt: surowe dane\n");
    let profil1 = zlacz(&praca_sciezka, "profil-1");
    let pierwszy = (|| -> Result<i32, BladChrome> {
        let cdp = uruchom_chrome(&profil1)?;
        let plik_json = zlacz(&kit, "dembrandt.json");
        let plik = File::create(&plik_json)
            .map_err(|e| BladChrome::Rdzen(Blad::systemu(e, &plik_json)))?;
        let mut cmd = Command::new(&dembrandt[0]);
        cmd.args(&dembrandt[1..])
            .arg(&url)
            .args(&wspolne)
            .arg("--json-only")
            .current_dir(&praca_sciezka)
            .env("BROWSER_CDP_ENDPOINT", &cdp.endpoint)
            .stdin(Stdio::null())
            .stdout(Stdio::from(plik));
        let status = cmd
            .status()
            .map_err(|e| BladChrome::Rdzen(Blad::systemu(e, Path::new(&dembrandt[0]))))?;
        drop(cdp);
        Ok(proces::kod(status))
    })();
    let kod = match pierwszy {
        Ok(k) => k,
        Err(BladChrome::Runtime(tekst)) => return blad(&format!("✗ {tekst}"), 1),
        Err(BladChrome::Rdzen(b)) => {
            wypisz_traceback(&b);
            return 1;
        }
    };
    if kod != 0 {
        return blad(&format!("✗ dembrandt zakończył się kodem {kod}"), kod);
    }

    wypisz_stderr("▶ dembrandt: DESIGN.md + tokeny DTCG + WCAG + zrzut\n");
    let profil2 = zlacz(&praca_sciezka, "profil-2");
    let drugi = (|| -> Result<(), BladChrome> {
        let cdp = uruchom_chrome(&profil2)?;
        let mut cmd = Command::new(&dembrandt[0]);
        cmd.args(&dembrandt[1..])
            .arg(&url)
            .args(&wspolne)
            .args(["--design-md", "--dtcg", "--wcag", "--screenshot"])
            .arg(tekst_sciezki(&zlacz_wiele(
                &kit,
                &["screenshots", "viewport.png"],
            )))
            .current_dir(&praca_sciezka)
            .env("BROWSER_CDP_ENDPOINT", &cdp.endpoint)
            .stdin(Stdio::null())
            .stdout(Stdio::null());
        let _status = cmd
            .status()
            .map_err(|e| BladChrome::Rdzen(Blad::systemu(e, Path::new(&dembrandt[0]))))?;
        Ok(())
    })();
    match drugi {
        Ok(()) => {}
        Err(BladChrome::Runtime(tekst)) => return blad(&format!("✗ {tekst}"), 1),
        Err(BladChrome::Rdzen(b)) => {
            wypisz_traceback(&b);
            return 1;
        }
    }
    if let Some(design) = najnowszy("output/*/DESIGN.md", &praca_sciezka) {
        let cel = zlacz(&kit, "DESIGN.md");
        if let Err(b) = kopiuj_plik(&design, &cel) {
            wypisz_traceback(&b);
            return 1;
        }
    }
    if let Some(tokeny) = najnowszy("output/*/*.tokens.json", &praca_sciezka) {
        let cel = zlacz(&kit, "tokens.json");
        if let Err(b) = kopiuj_plik(&tokeny, &cel) {
            wypisz_traceback(&b);
            return 1;
        }
    }
    drop(praca);

    let plik_dembrandt = zlacz(&kit, "dembrandt.json");
    if let Ok(dane) = fs::read(&plik_dembrandt)
        && let Ok(tekst) = std::str::from_utf8(&dane)
    {
        let tekst = przenosne::nowe_linie(tekst);
        if let Ok(d) = parsuj_json(&tekst) {
            let wcag = if let Value::Object(mapa) = &d {
                let pierwszy = mapa.get("wcag").filter(|v| prawdziwa(v)).cloned();
                let drugi = mapa.get("contrast").filter(|v| prawdziwa(v)).cloned();
                pierwszy
                    .or(drugi)
                    .unwrap_or_else(|| Value::Object(Map::new()))
            } else {
                Value::Object(Map::new())
            };
            let tekst_json = dumps(&wcag, false, false, Some(1));
            let _ = profiles_mobile_lib::zapisz(&zlacz(&kit, "wcag.json"), &tekst_json);
        }
    }
    let szablon = zlacz_wiele(&skarbiec, &["brands", "_szablon", "BRAND.md"]);
    let cel_brand = zlacz(&kit, "BRAND.md");
    if marka && !cel_brand.is_file() && szablon.is_file()
        && let Err(b) = kopiuj_plik(&szablon, &cel_brand) {
            wypisz_traceback(&b);
            return 1;
        }
    let mut wynik = Map::new();
    wynik.insert("kit".to_owned(), Value::String(jako_posix(&kit)));
    wynik.insert(
        "design_md".to_owned(),
        Value::Bool(zlacz(&kit, "DESIGN.md").is_file()),
    );
    wynik.insert(
        "tokens".to_owned(),
        Value::Bool(zlacz(&kit, "tokens.json").is_file()),
    );
    let mut wyjscie = io::stdout().lock();
    let _ = wyjscie.write_all(dumps(&Value::Object(wynik), false, false, None).as_bytes());
    let _ = wyjscie.write_all(b"\n");
    let _ = wyjscie.flush();
    0
}
