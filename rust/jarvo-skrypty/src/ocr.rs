//! Natywne wejście skryptu `ocr.py` (skill `odczyt-ekranu`).
//!
//! Logika i teksty pochodzą z `shared/skills/odczyt-ekranu/scripts/ocr.py` (wyrocznia 0a30e08f).
//! CLI parsuje `jarvo_argumenty::parsuj_skrypt`, JSON i teksty `jarvo_rdzen::fundament::json`,
//! ścieżki i programy `jarvo_rdzen::system`. Tesseract, Ghostscript, qpdf i ffmpeg są wołane
//! natywnie. Po trzech próbach przeniesienia bibliotek modelu (raport modele-1.md, `zespol notka 337`)
//! jedyny cienki styk Pythona to `ocr_model.py` (Indra, OpenCV, NumPy, pypdfium2, onnxruntime),
//! wołany tylko z `JARVO_OCR_PYTHON`, gdy plik styku jest zainstalowany obok skryptu.

use std::collections::HashSet;
use std::ffi::OsStr;
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output, Stdio};
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use regex::Regex;
use serde_json::{Map, Number, Value, json};

use jarvo_argumenty::{WynikSkryptu, parsuj_skrypt};
use jarvo_rdzen::fundament::json::{dumps, parsuj, prawdziwa, repr_float, tekst_pythona, zaokraglij};
use jarvo_rdzen::fundament::proces::{kod as kod_procesu, proba};
use jarvo_rdzen::fundament::sciezka::{nazwa_path, tekst_sciezki};
use jarvo_rdzen::fundament::tekst::{linie, zloz};
use jarvo_rdzen::system;
use jarvo_rdzen::zmiany_hosta::casefold;

const FILMY: [&str; 7] = [".mp4", ".mov", ".mkv", ".webm", ".avi", ".m4v", ".gif"];
const MAKS_STRON: usize = 50;
const MAKS_PIKSELI: f64 = 100e6;
const NAGLOWEK_PDF: usize = 1024;
const OBRAZY_NA_POCZATKU: [&[u8]; 6] = [
    b"\x89PNG",
    b"\xff\xd8\xff",
    b"GIF8",
    b"II*\x00",
    b"MM\x00*",
    b"BM",
];

static RE_STRONY: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^(\d+)(?:-(\d*))?$").expect("wzorzec stron"));

fn wypisz_stdout(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stdout = io::stdout();
    let mut out = stdout.lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    if tekst.is_empty() {
        return;
    }
    let stderr = io::stderr();
    let mut err = stderr.lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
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

fn akcja_opcji(
    flagi: &[&str],
    dest: &str,
    typ: &str,
    domyslna: Value,
    pomoc: Option<&str>,
    wybory: Option<Vec<&str>>,
) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": null,
        "metavar": null,
        "wybory": wybory,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreAction",
        "typ": typ,
        "domyslna": domyslna
    })
}

fn akcja_flaga(flagi: &[&str], dest: &str, pomoc: Option<&str>) -> Value {
    json!({
        "flagi": flagi,
        "dest": dest,
        "nargs": "0",
        "metavar": null,
        "wybory": null,
        "wymagane": false,
        "pomoc": pomoc,
        "dzieci": [],
        "akcja": "_StoreTrueAction",
        "typ": "str",
        "domyslna": false
    })
}

fn liczba_cpu() -> i64 {
    #[cfg(target_os = "linux")]
    {
        if let Ok(tekst) = fs::read_to_string("/proc/cpuinfo") {
            let ile = tekst
                .lines()
                .filter(|linia| linia.starts_with("processor"))
                .count() as i64;
            if ile > 0 {
                return ile;
            }
        }
    }
    #[cfg(windows)]
    {
        if let Ok(tekst) = std::env::var("NUMBER_OF_PROCESSORS")
            && let Ok(ile) = tekst.parse::<i64>()
            && ile > 0
        {
            return ile;
        }
    }
    std::thread::available_parallelism()
        .map(|n| n.get() as i64)
        .unwrap_or(1)
}

fn domyslne_watki() -> i64 {
    std::cmp::min(4, liczba_cpu().max(1))
}

fn schemat_argumentow() -> Value {
    json!({
        "skrypt": true,
        "surowy_opis": false,
        "prog": "ocr.py",
        "opis": "Tekst z obrazu, skanu, PDF albo klatki filmu (Indra OCR, zapas: Tesseract).",
        "skroty": true,
        "wykluczenia": [],
        "grupy": [
            {
                "tytul": "positional arguments",
                "akcje": [{
                    "flagi": [],
                    "dest": "pliki",
                    "nargs": "*",
                    "metavar": null,
                    "wybory": null,
                    "wymagane": false,
                    "pomoc": null,
                    "dzieci": [],
                    "akcja": "_StoreAction",
                    "typ": "str",
                    "domyslna": null
                }]
            },
            {
                "tytul": "options",
                "akcje": [
                    akcja_pomocy(),
                    akcja_opcji(
                        &["--format"],
                        "format",
                        "str",
                        Value::String("tekst".to_owned()),
                        None,
                        Some(vec!["tekst", "json", "md"])
                    ),
                    akcja_opcji(
                        &["--szukaj"],
                        "szukaj",
                        "str",
                        Value::Null,
                        Some("gdzie jest ten napis (JSON: ramka i środek; bez wielkości liter i ogonków)"),
                        None
                    ),
                    akcja_opcji(
                        &["--silnik"],
                        "silnik",
                        "str",
                        Value::String("auto".to_owned()),
                        None,
                        Some(vec!["auto", "indra", "tesseract"])
                    ),
                    akcja_opcji(
                        &["--strony"],
                        "strony",
                        "str",
                        Value::Null,
                        Some("strony PDF, np. 1-3,5 (bez: najwyżej 50)"),
                        None
                    ),
                    akcja_opcji(
                        &["--czas"],
                        "czas",
                        "float",
                        Value::Null,
                        Some("film: klatka w tej sekundzie (domyślnie 0)"),
                        None
                    ),
                    akcja_opcji(
                        &["--dpi"],
                        "dpi",
                        "float",
                        json!(200.0),
                        Some("PDF: rozdzielczość renderu strony (domyślnie 200)"),
                        None
                    ),
                    akcja_opcji(
                        &["--jezyk"],
                        "jezyk",
                        "str",
                        Value::String("pol+eng".to_owned()),
                        Some("języki Tesseracta (Indra rozpoznaje pismo sama)"),
                        None
                    ),
                    akcja_opcji(
                        &["--watki"],
                        "watki",
                        "int",
                        json!(domyslne_watki()),
                        None,
                        None
                    ),
                    akcja_flaga(
                        &["--wzory"],
                        "wzory",
                        Some("Indra: wzory matematyczne jako LaTeX (wolniej)")
                    ),
                    akcja_flaga(&["--stan"], "stan", Some("który silnik działa tutaj (JSON)"))
                ]
            }
        ]
    })
}

struct TempDir {
    sciezka: PathBuf,
}

impl TempDir {
    fn nowy(prefix: &str) -> Result<Self, String> {
        let baza = std::env::temp_dir();
        for _ in 0..100 {
            let mut losowe = [0u8; 8];
            let _ = getrandom::getrandom(&mut losowe);
            let ogon: String = losowe.iter().map(|b| format!("{b:02x}")).collect();
            let sciezka = baza.join(format!("{prefix}{ogon}"));
            match fs::create_dir(&sciezka) {
                Ok(()) => return Ok(TempDir { sciezka }),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => continue,
                Err(e) => return Err(e.to_string()),
            }
        }
        Err("nie utworzę katalogu tymczasowego".to_owned())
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

struct ProcOut {
    kod: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn tekst_danych(dane: &[u8]) -> String {
    String::from_utf8_lossy(dane).into_owned()
}

fn skroc_znaki(tekst: &str, ile: usize) -> String {
    tekst.chars().take(ile).collect()
}

fn uruchom_z_wejściem(mut polecenie: Command, dane: &[u8], limit: Duration) -> Result<Output, String> {
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        polecenie.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(0x0800_0000);
    }
    polecenie
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    let mut dziecko = polecenie.spawn().map_err(|e| e.to_string())?;
    let mut stdin = dziecko
        .stdin
        .take()
        .ok_or_else(|| "brak wejścia procesu".to_owned())?;
    let dane = dane.to_vec();
    let pisanie = std::thread::spawn(move || {
        let _ = stdin.write_all(&dane);
    });
    let mut stdout = dziecko
        .stdout
        .take()
        .ok_or_else(|| "brak wyjścia procesu".to_owned())?;
    let mut stderr = dziecko
        .stderr
        .take()
        .ok_or_else(|| "brak błędów procesu".to_owned())?;
    let czytaj_out = std::thread::spawn(move || {
        let mut bufor = Vec::new();
        let _ = stdout.read_to_end(&mut bufor);
        bufor
    });
    let czytaj_err = std::thread::spawn(move || {
        let mut bufor = Vec::new();
        let _ = stderr.read_to_end(&mut bufor);
        bufor
    });
    let start = Instant::now();
    let status = loop {
        match dziecko.try_wait() {
            Ok(Some(status)) => break status,
            Ok(None) => {
                if start.elapsed() >= limit {
                    let _ = dziecko.kill();
                    let _ = dziecko.wait();
                    return Err("timeout".to_owned());
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            Err(e) => return Err(e.to_string()),
        }
    };
    let _ = pisanie.join();
    let stdout = czytaj_out.join().unwrap_or_default();
    let stderr = czytaj_err.join().unwrap_or_default();
    Ok(Output {
        status,
        stdout,
        stderr,
    })
}

fn uruchom_program(
    cmd: &[String],
    timeout_s: f64,
    wejscie: Option<&[u8]>,
    check: bool,
) -> Result<ProcOut, String> {
    let Some((pierwszy, reszta)) = cmd.split_first() else {
        return Err("pusta lista polecenia".to_owned());
    };
    let program = if system::dirname(OsStr::new(pierwszy.as_str())).is_empty() {
        system::ktory(OsStr::new(pierwszy.as_str()), None)
            .map(|x| x.to_string_lossy().into_owned())
            .unwrap_or_else(|| pierwszy.as_str().to_owned())
    } else {
        pierwszy.as_str().to_owned()
    };
    let mut polecenie = Command::new(&program);
    polecenie.args(reszta);
    let limit = if timeout_s.is_finite() && timeout_s > 0.0 {
        Duration::from_secs_f64(timeout_s)
    } else {
        Duration::MAX
    };
    let wyjscie = match wejscie {
        None => {
            polecenie.stdin(Stdio::null());
            match proba(&mut polecenie, limit) {
                Ok(Some(out)) => out,
                Ok(None) => return Err("timeout".to_owned()),
                Err(e) => return Err(e.to_string()),
            }
        }
        Some(dane) => uruchom_z_wejściem(polecenie, dane, limit)?,
    };
    let kod = kod_procesu(wyjscie.status);
    if check && kod != 0 {
        return Err(format!("Command returned non-zero exit status {kod}"));
    }
    Ok(ProcOut {
        kod,
        stdout: wyjscie.stdout,
        stderr: wyjscie.stderr,
    })
}

fn py_round_int(x: f64) -> i64 {
    if !x.is_finite() {
        return 0;
    }
    let podloga = x.floor();
    let reszta = x - podloga;
    let wynik = if reszta > 0.5 {
        podloga + 1.0
    } else if reszta < 0.5 {
        podloga
    } else if (podloga as i64) % 2 == 0 {
        podloga
    } else {
        podloga + 1.0
    };
    wynik as i64
}

fn format_g(x: f64) -> String {
    if x.is_nan() {
        return "nan".to_owned();
    }
    if x.is_infinite() {
        return if x < 0.0 { "-inf" } else { "inf" }.to_owned();
    }
    if x == 0.0 {
        return if x.is_sign_negative() { "-0" } else { "0" }.to_owned();
    }
    const PRECYZJA: usize = 6;
    let naukowa = format!("{:.*e}", PRECYZJA - 1, x);
    let Some((mantysa, wykladnik)) = naukowa.split_once('e') else {
        return bez_zer(&naukowa);
    };
    let e: i32 = wykladnik.parse().unwrap_or(0);
    if e < -4 || e >= PRECYZJA as i32 {
        let znak = if e < 0 { '-' } else { '+' };
        format!("{}e{znak}{:02}", bez_zer(mantysa), e.abs())
    } else {
        let miejsca = (PRECYZJA as i32 - 1 - e).max(0) as usize;
        bez_zer(&format!("{x:.miejsca$}"))
    }
}

fn bez_zer(tekst: &str) -> String {
    if !tekst.contains('.') {
        return tekst.to_owned();
    }
    let obciete = tekst.trim_end_matches('0').trim_end_matches('.');
    if obciete.is_empty() || obciete == "-" {
        "0".to_owned()
    } else {
        obciete.to_owned()
    }
}

fn wartosc_liczba(v: &Value) -> Option<f64> {
    match v {
        Value::Null => None,
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        Value::String(s) if !s.is_empty() => parsuj::<f64>(s),
        _ => None,
    }
}

fn linia_z_values(ramka: &[f64], tekst: &str, pewnosc: Option<f64>) -> Value {
    let ramka_v = Value::Array(
        ramka
            .iter()
            .map(|v| Value::Number(py_round_int(*v).into()))
            .collect(),
    );
    let pewnosc_v = match pewnosc {
        Some(v) => Number::from_f64(zaokraglij(v, 3))
            .map(Value::Number)
            .unwrap_or(Value::Null),
        None => Value::Null,
    };
    json!({"tekst": tekst, "ramka": ramka_v, "pewnosc": pewnosc_v})
}

struct Slowo {
    x: i64,
    y: i64,
    s: i64,
    h: i64,
    conf: f64,
    tekst: String,
}

fn tsv_linie(tsv: &str) -> Result<Vec<Value>, String> {
    let mut grupy: Vec<((i64, i64, i64), Vec<Slowo>)> = Vec::new();
    for w in linie(tsv).into_iter().skip(1) {
        let k: Vec<&str> = w.split('\t').collect();
        if k.len() < 12 || k[0] != "5" || system::py_strip(k[11]).is_empty() {
            continue;
        }
        let x = parsuj::<i64>(k[6]).ok_or_else(|| "invalid literal for int()".to_owned())?;
        let y = parsuj::<i64>(k[7]).ok_or_else(|| "invalid literal for int()".to_owned())?;
        let s = parsuj::<i64>(k[8]).ok_or_else(|| "invalid literal for int()".to_owned())?;
        let h = parsuj::<i64>(k[9]).ok_or_else(|| "invalid literal for int()".to_owned())?;
        let conf = parsuj::<f64>(k[10]).ok_or_else(|| "could not convert string to float".to_owned())?;
        let klucz = (
            parsuj::<i64>(k[2]).ok_or_else(|| "invalid literal for int()".to_owned())?,
            parsuj::<i64>(k[3]).ok_or_else(|| "invalid literal for int()".to_owned())?,
            parsuj::<i64>(k[4]).ok_or_else(|| "invalid literal for int()".to_owned())?,
        );
        let slowo = Slowo {
            x,
            y,
            s,
            h,
            conf,
            tekst: k[11].to_owned(),
        };
        if let Some((_, lista)) = grupy.iter_mut().find(|(klucz_g, _)| *klucz_g == klucz) {
            lista.push(slowo);
        } else {
            grupy.push((klucz, vec![slowo]));
        }
    }
    let mut wynik = Vec::new();
    for (_, slowa) in grupy {
        let x0 = slowa.iter().map(|s| s.x).min().unwrap_or(0);
        let y0 = slowa.iter().map(|s| s.y).min().unwrap_or(0);
        let x1 = slowa.iter().map(|s| s.x + s.s).max().unwrap_or(0);
        let y1 = slowa.iter().map(|s| s.y + s.h).max().unwrap_or(0);
        let tekst = slowa
            .iter()
            .map(|s| s.tekst.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let suma: f64 = slowa.iter().map(|s| s.conf).sum();
        let pewnosc = suma / slowa.len() as f64 / 100.0;
        wynik.push(linia_z_values(
            &[x0 as f64, y0 as f64, x1 as f64, y1 as f64],
            &tekst,
            Some(pewnosc),
        ));
    }
    Ok(wynik)
}

fn pdf_plik(plik: &Path) -> bool {
    let Ok(mut f) = fs::File::open(plik) else {
        return false;
    };
    let mut poczatek = vec![0u8; NAGLOWEK_PDF];
    let Ok(n) = f.read(&mut poczatek) else {
        return false;
    };
    poczatek.truncate(n);
    if OBRAZY_NA_POCZATKU
        .iter()
        .any(|sygnatura| poczatek.starts_with(*sygnatura))
    {
        return false;
    }
    if poczatek.len() >= 12 && poczatek.starts_with(b"RIFF") && &poczatek[8..12] == b"WEBP" {
        return false;
    }
    poczatek.windows(5).any(|okno| okno == b"%PDF-")
}

fn sufiks_python(p: &Path) -> String {
    let nazwa = nazwa_path(p);
    if nazwa.is_empty() || nazwa.ends_with('.') {
        return String::new();
    }
    let Some(kropka) = nazwa.rfind('.') else {
        return String::new();
    };
    if kropka == 0 {
        return String::new();
    }
    nazwa[kropka..].to_lowercase()
}

fn zakres_stron(spec: Option<&str>, ile: usize) -> Result<Vec<usize>, String> {
    let Some(spec) = spec.filter(|s| !s.is_empty()) else {
        return Ok((0..ile.min(MAKS_STRON)).collect());
    };
    let mut wynik: Vec<usize> = Vec::new();
    for kaw in spec.split(',') {
        let kaw = system::py_strip(kaw);
        let Some(m) = RE_STRONY.captures(kaw) else {
            return Err(format!(
                "--strony: nie rozumiem „{kaw}” (przykład: 1-3,5)"
            ));
        };
        let a = parsuj::<i64>(m.get(1).map(|x| x.as_str()).unwrap_or("0")).unwrap_or(0);
        let b = match m.get(2) {
            None => a,
            Some(g) if g.as_str().is_empty() => ile as i64,
            Some(g) => parsuj::<i64>(g.as_str()).unwrap_or(0),
        };
        let gora = std::cmp::min(b, ile as i64);
        let start = a.max(1);
        if start <= gora {
            for i in start..=gora {
                wynik.push((i - 1) as usize);
            }
        }
    }
    wynik.sort_unstable();
    wynik.dedup();
    Ok(wynik)
}

fn as_posix(p: &Path) -> String {
    tekst_sciezki(p).replace('\\', "/")
}

fn katalog_modeli() -> Option<PathBuf> {
    let k = std::env::var_os("INDRA_OCR_MODEL_DIR")?;
    if k.is_empty() {
        return None;
    }
    let p = system::pathlib(&k);
    if p.join("det.onnx").is_file() && p.join("rec.onnx").is_file() {
        Some(p)
    } else {
        None
    }
}

fn jezyki_tesseracta(chce: &str) -> String {
    let r = match uruchom_program(
        &["tesseract".to_owned(), "--list-langs".to_owned()],
        30.0,
        None,
        false,
    ) {
        Ok(r) => r,
        Err(_) => return chce.to_owned(),
    };
    let out = tekst_danych(&r.stdout);
    let mut sa: HashSet<String> = HashSet::new();
    for x in linie(&out).into_iter().skip(1) {
        let x = system::py_strip(x);
        if !x.is_empty() {
            sa.insert(x.to_owned());
        }
    }
    let jest: Vec<String> = chce
        .split('+')
        .filter(|j| sa.contains(*j))
        .map(str::to_owned)
        .collect();
    if !jest.is_empty() {
        return jest.join("+");
    }
    let mut reszta: Vec<String> = sa.into_iter().filter(|x| x != "osd").collect();
    reszta.sort();
    reszta
        .into_iter()
        .next()
        .unwrap_or_else(|| "eng".to_owned())
}

fn wykonywalny(p: &Path) -> bool {
    if !p.is_file() {
        return false;
    }
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        p.metadata()
            .map(|m| m.permissions().mode() & 0o111 != 0)
            .unwrap_or(false)
    }
    #[cfg(not(unix))]
    {
        true
    }
}

fn znajdz_helper() -> Option<PathBuf> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        kandydaci.push(
            PathBuf::from(repo)
                .join("shared")
                .join("skills")
                .join("odczyt-ekranu")
                .join("scripts")
                .join("ocr_model.py"),
        );
    }
    if let Some(home) = std::env::var_os("HERMES_HOME").filter(|v| !v.is_empty()) {
        let h = PathBuf::from(home);
        kandydaci.push(
            h.join("skills")
                .join("pliki")
                .join("odczyt-ekranu")
                .join("scripts")
                .join("ocr_model.py"),
        );
        kandydaci.push(
            h.join("skills")
                .join("odczyt-ekranu")
                .join("scripts")
                .join("ocr_model.py"),
        );
    }
    if let Ok(cwd) = std::env::current_dir() {
        kandydaci.push(
            cwd.join("shared")
                .join("skills")
                .join("odczyt-ekranu")
                .join("scripts")
                .join("ocr_model.py"),
        );
    }
    if let Ok(exe) = std::env::current_exe()
        && let Some(katalog) = exe.parent()
    {
        kandydaci.push(
            katalog
                .join("shared")
                .join("skills")
                .join("odczyt-ekranu")
                .join("scripts")
                .join("ocr_model.py"),
        );
        if let Some(wyzej) = katalog.parent() {
            kandydaci.push(
                wyzej
                    .join("shared")
                    .join("skills")
                    .join("odczyt-ekranu")
                    .join("scripts")
                    .join("ocr_model.py"),
            );
        }
    }
    kandydaci.into_iter().find(|p| p.is_file())
}

struct ModelStan {
    helper: Option<PathBuf>,
    python: Option<PathBuf>,
    indra_ok: bool,
    indra_version: Option<String>,
    pdfium_ok: bool,
    pdfium_info: Option<String>,
    python_sciezka: Option<String>,
}

static MODEL_STAN: LazyLock<ModelStan> = LazyLock::new(oblicz_model_stan);

fn model_stan() -> &'static ModelStan {
    &MODEL_STAN
}

fn oblicz_model_stan() -> ModelStan {
    let helper = znajdz_helper();
    let python = std::env::var_os("JARVO_OCR_PYTHON")
        .filter(|v| !v.is_empty())
        .map(|v| system::pathlib(v.as_os_str()))
        .filter(|p| wykonywalny(p));
    let mut wynik = ModelStan {
        helper: helper.clone(),
        python: python.clone(),
        indra_ok: false,
        indra_version: None,
        pdfium_ok: false,
        pdfium_info: None,
        python_sciezka: None,
    };
    let (Some(h), Some(py)) = (helper.as_ref(), python.as_ref()) else {
        return wynik;
    };
    let args = vec![
        tekst_sciezki(py),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(h),
        "stan".to_owned(),
    ];
    let Ok(r) = uruchom_program(&args, 30.0, None, false) else {
        return wynik;
    };
    let tekst = String::from_utf8_lossy(&r.stdout);
    let Ok(v) = serde_json::from_str::<Value>(tekst.trim()) else {
        return wynik;
    };
    wynik.indra_ok = v.get("indra_ok").and_then(Value::as_bool).unwrap_or(false);
    wynik.indra_version = v.get("indra").and_then(Value::as_str).map(str::to_owned);
    wynik.pdfium_ok = v.get("pdfium_ok").and_then(Value::as_bool).unwrap_or(false);
    wynik.pdfium_info = v.get("pdfium").and_then(Value::as_str).map(str::to_owned);
    wynik.python_sciezka = v.get("python").and_then(Value::as_str).map(str::to_owned);
    wynik
}

fn python_rodzica() -> Option<String> {
    #[cfg(target_os = "linux")]
    {
        let stat = fs::read_to_string("/proc/self/stat").ok()?;
        let po_nawiasie = stat.rfind(')')?;
        let reszta = stat.get(po_nawiasie + 1..)?;
        let ppid = reszta.split_whitespace().nth(1)?;
        let cmdline = fs::read(format!("/proc/{ppid}/cmdline")).ok()?;
        let pierwszy = cmdline.split(|b| *b == 0).next()?;
        let pierwszy = String::from_utf8_lossy(pierwszy);
        let pierwszy = pierwszy.trim();
        if pierwszy.is_empty() {
            return None;
        }
        let nazwa = Path::new(pierwszy)
            .file_name()
            .map(|n| n.to_string_lossy().to_lowercase())
            .unwrap_or_default();
        if !nazwa.starts_with("python") {
            return None;
        }
        if Path::new(pierwszy).is_absolute() {
            return Some(pierwszy.to_owned());
        }
        if let Ok(exe) = fs::read_link(format!("/proc/{ppid}/exe"))
            && let Some(katalog) = exe.parent()
        {
            let kandydat = katalog.join(pierwszy);
            if kandydat.is_file() {
                return Some(tekst_sciezki(&system::pathlib(kandydat.as_os_str())));
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn stan() -> Value {
    let st = model_stan();
    let modele = katalog_modeli();
    let tesseract = system::ktory(OsStr::new("tesseract"), None);
    let jezyki = if tesseract.is_some() {
        Some(jezyki_tesseracta("pol+eng"))
    } else {
        None
    };
    let pdf_tess = if st.pdfium_ok {
        let info = st.pdfium_info.clone().unwrap_or_default();
        Some(format!("pypdfium2 {info}").trim().to_owned())
    } else if system::ktory(OsStr::new("gs"), None).is_some() {
        Some("ghostscript".to_owned())
    } else {
        None
    };
    let python = st
        .python_sciezka
        .clone()
        .or_else(|| st.python.as_ref().map(|p| as_posix(p)))
        .or_else(python_rodzica)
        .or_else(|| {
            system::ktory(OsStr::new("python3"), None)
                .map(|p| as_posix(&system::pathlib(p.as_os_str())))
        })
        .or_else(|| {
            system::ktory(OsStr::new("python"), None)
                .map(|p| as_posix(&system::pathlib(p.as_os_str())))
        })
        .unwrap_or_else(|| "python3".to_owned());
    let mut obj = Map::new();
    obj.insert(
        "indra".to_owned(),
        st.indra_version
            .as_ref()
            .map(|s| Value::String(s.clone()))
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "modele".to_owned(),
        modele
            .as_ref()
            .map(|p| Value::String(as_posix(p)))
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "tesseract".to_owned(),
        tesseract
            .as_ref()
            .map(|p| Value::String(as_posix(&system::pathlib(p.as_os_str()))))
            .unwrap_or(Value::Null),
    );
    obj.insert(
        "jezyki_tesseracta".to_owned(),
        jezyki.map(Value::String).unwrap_or(Value::Null),
    );
    obj.insert(
        "pdf_dla_tesseracta".to_owned(),
        pdf_tess.map(Value::String).unwrap_or(Value::Null),
    );
    obj.insert("python".to_owned(), Value::String(python));
    Value::Object(obj)
}

fn czytaj_indra(
    plik: &Path,
    strony: Option<&str>,
    dpi: f64,
    watki: i64,
    wzory: bool,
) -> Result<Vec<Value>, String> {
    let st = model_stan();
    if !st.indra_ok {
        return Err(
            "brak Indry OCR (venv OCR z instalacji Jarva: JARVO_OCR_PYTHON); lekka instalacja Jarva: doinstaluj `jarvo dodatki ocr`"
                .to_owned(),
        );
    }
    let modele = katalog_modeli().ok_or_else(|| {
        "brak modeli Indry (INDRA_OCR_MODEL_DIR); lekka instalacja Jarva: doinstaluj `jarvo dodatki ocr`"
            .to_owned()
    })?;
    let (Some(helper), Some(python)) = (st.helper.as_ref(), st.python.as_ref()) else {
        return Err(
            "brak Indry OCR (venv OCR z instalacji Jarva: JARVO_OCR_PYTHON); lekka instalacja Jarva: doinstaluj `jarvo dodatki ocr`"
                .to_owned(),
        );
    };
    let pdf = pdf_plik(plik);
    let mut args = vec![
        tekst_sciezki(python),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(helper),
        "czytaj-indra".to_owned(),
        "--plik".to_owned(),
        tekst_sciezki(plik),
        "--modele".to_owned(),
        tekst_sciezki(&modele),
        "--dpi".to_owned(),
        repr_float(dpi),
        "--watki".to_owned(),
        watki.to_string(),
    ];
    if pdf {
        args.push("--pdf".to_owned());
    }
    if let Some(spec) = strony {
        args.push("--strony".to_owned());
        args.push(spec.to_owned());
    }
    if wzory {
        args.push("--wzory".to_owned());
    }
    let r = uruchom_program(&args, 0.0, None, false)?;
    let tekst = String::from_utf8_lossy(&r.stdout);
    let v: Value = serde_json::from_str(tekst.trim()).map_err(|e| format!("styk modelu: {e}"))?;
    if let Some(blad) = v.get("blad").and_then(Value::as_str) {
        return Err(blad.to_owned());
    }
    let lista = v
        .get("strony")
        .and_then(Value::as_array)
        .ok_or_else(|| "styk modelu: brak stron".to_owned())?;
    let mut wynik = Vec::new();
    for p in lista {
        let strona = p.get("strona").cloned().unwrap_or(Value::Null);
        let zrodlo = p.get("zrodlo").cloned().unwrap_or(Value::Null);
        let obrot = p.get("obrot").cloned().unwrap_or(Value::Null);
        let markdown = p.get("markdown").cloned().unwrap_or(Value::Null);
        let mut linie_wynik = Vec::new();
        if let Some(linie_v) = p.get("linie").and_then(Value::as_array) {
            for ln in linie_v {
                let tekst_ln = ln.get("tekst").and_then(Value::as_str).unwrap_or("");
                let ramka: Vec<f64> = ln
                    .get("box")
                    .and_then(Value::as_array)
                    .map(|a| a.iter().filter_map(wartosc_liczba).collect())
                    .unwrap_or_default();
                let pewnosc = ln.get("pewnosc").and_then(Value::as_f64);
                linie_wynik.push(linia_z_values(&ramka, tekst_ln, pewnosc));
            }
        }
        let mut obj = Map::new();
        obj.insert("strona".to_owned(), strona);
        obj.insert("zrodlo".to_owned(), zrodlo);
        obj.insert("obrot".to_owned(), obrot);
        obj.insert("linie".to_owned(), Value::Array(linie_wynik));
        obj.insert("markdown".to_owned(), markdown);
        wynik.push(Value::Object(obj));
    }
    Ok(wynik)
}

fn pdfium_strony(
    plik: &Path,
    strony: Option<&str>,
    dpi: f64,
    tmp: &Path,
) -> Option<Result<Vec<(i64, Vec<u8>)>, String>> {
    let st = model_stan();
    if !st.pdfium_ok {
        return None;
    }
    let (Some(helper), Some(python)) = (st.helper.as_ref(), st.python.as_ref()) else {
        return None;
    };
    let mut args = vec![
        tekst_sciezki(python),
        "-I".to_owned(),
        "-X".to_owned(),
        "utf8".to_owned(),
        tekst_sciezki(helper),
        "pdf-strony".to_owned(),
        "--plik".to_owned(),
        tekst_sciezki(plik),
        "--dpi".to_owned(),
        repr_float(dpi),
        "--tmp".to_owned(),
        tekst_sciezki(tmp),
    ];
    if let Some(spec) = strony {
        args.push("--strony".to_owned());
        args.push(spec.to_owned());
    }
    let r = match uruchom_program(&args, 0.0, None, false) {
        Ok(r) => r,
        Err(e) => return Some(Err(format!("styk modelu: {e}"))),
    };
    let tekst = String::from_utf8_lossy(&r.stdout);
    let v: Value = match serde_json::from_str(tekst.trim()) {
        Ok(v) => v,
        Err(e) => return Some(Err(format!("styk modelu: {e}"))),
    };
    if v.get("brak").and_then(Value::as_bool) == Some(true) {
        return None;
    }
    if let Some(blad) = v.get("blad").and_then(Value::as_str) {
        return Some(Err(blad.to_owned()));
    }
    let lista = v
        .get("strony")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    let mut out = Vec::new();
    for wpis in lista {
        let arr = wpis.as_array();
        let nr = arr
            .and_then(|a| a.first())
            .and_then(Value::as_i64)
            .unwrap_or(0);
        let sciezka = arr
            .and_then(|a| a.get(1))
            .and_then(Value::as_str)
            .unwrap_or("");
        let dane = match fs::read(sciezka) {
            Ok(d) => d,
            Err(e) => return Some(Err(e.to_string())),
        };
        out.push((nr, dane));
    }
    Some(Ok(out))
}

fn strony_pdf_gs(
    plik: &Path,
    strony: Option<&str>,
    dpi: f64,
    tmp: &Path,
) -> Result<Vec<(i64, Vec<u8>)>, String> {
    let ile = if system::ktory(OsStr::new("qpdf"), None).is_some() {
        match uruchom_program(
            &[
                "qpdf".to_owned(),
                "--show-npages".to_owned(),
                tekst_sciezki(plik),
            ],
            120.0,
            None,
            false,
        ) {
            Ok(r) => system::py_strip(&tekst_danych(&r.stdout)).to_owned(),
            Err(_) => String::new(),
        }
    } else {
        String::new()
    };
    let n = if !ile.is_empty() && ile.chars().all(|c| c.is_ascii_digit()) {
        ile.parse::<usize>().unwrap_or(MAKS_STRON)
    } else {
        MAKS_STRON
    };
    let mut out = Vec::new();
    for i in zakres_stron(strony, n)? {
        let png = system::pathlib(tmp.join(format!("s{}.png", i + 1)).as_os_str());
        let args = vec![
            "gs".to_owned(),
            "-q".to_owned(),
            "-dSAFER".to_owned(),
            "-dBATCH".to_owned(),
            "-dNOPAUSE".to_owned(),
            "-sDEVICE=pnggray".to_owned(),
            format!("-r{}", dpi.trunc() as i64),
            format!("-dFirstPage={}", i + 1),
            format!("-dLastPage={}", i + 1),
            format!("-sOutputFile={}", tekst_sciezki(&png)),
            tekst_sciezki(plik),
        ];
        uruchom_program(&args, 300.0, None, true)?;
        if png.is_file() && png.metadata().map(|m| m.len() > 0).unwrap_or(false) {
            let dane = fs::read(&png).map_err(|e| e.to_string())?;
            out.push(((i + 1) as i64, dane));
        }
    }
    Ok(out)
}

fn czytaj_tesseract(
    plik: &Path,
    strony: Option<&str>,
    dpi: f64,
    jezyk: &str,
    tmp: &Path,
) -> Result<Vec<Value>, String> {
    if system::ktory(OsStr::new("tesseract"), None).is_none() {
        return Err(
            "brak Tesseracta (program tesseract z instalacji Jarva: bin-floty); lekka instalacja Jarva: doinstaluj `jarvo dodatki ocr`"
                .to_owned(),
        );
    }
    let mut rozdzielczosc: Vec<String> = Vec::new();
    let obrazy: Vec<(i64, Vec<u8>)>;
    if pdf_plik(plik) {
        rozdzielczosc = vec!["--dpi".to_owned(), (dpi.trunc() as i64).to_string()];
        if let Some(pdfium) = pdfium_strony(plik, strony, dpi, tmp) {
            obrazy = pdfium?;
        } else if system::ktory(OsStr::new("gs"), None).is_some() {
            obrazy = strony_pdf_gs(plik, strony, dpi, tmp)?;
        } else {
            return Err(
                "PDF przez Tesseract wymaga pypdfium2 (venv OCR z instalacji Jarva) albo Ghostscripta"
                    .to_owned(),
            );
        }
    } else {
        let dane = fs::read(plik).map_err(|e| e.to_string())?;
        obrazy = vec![(1, dane)];
    }
    let lang = jezyki_tesseracta(jezyk);
    let mut wynik = Vec::new();
    for (nr, dane) in obrazy {
        let mut args = vec![
            "tesseract".to_owned(),
            "stdin".to_owned(),
            "stdout".to_owned(),
            "-l".to_owned(),
            lang.clone(),
            "--psm".to_owned(),
            "3".to_owned(),
        ];
        args.extend(rozdzielczosc.iter().cloned());
        args.push("-c".to_owned());
        args.push("tessedit_create_tsv=1".to_owned());
        let r = uruchom_program(&args, 600.0, Some(&dane), false)?;
        if r.kod != 0 {
            let blad = skroc_znaki(system::py_strip(&tekst_danych(&r.stderr)), 200);
            return Err(format!("Tesseract: {blad}"));
        }
        let tsv = tekst_danych(&r.stdout);
        let linie_wynik = tsv_linie(&tsv)?;
        let mut obj = Map::new();
        obj.insert("strona".to_owned(), json!(nr));
        obj.insert("zrodlo".to_owned(), Value::String("ocr".to_owned()));
        obj.insert("obrot".to_owned(), json!(0));
        obj.insert("linie".to_owned(), Value::Array(linie_wynik));
        obj.insert("markdown".to_owned(), Value::Null);
        wynik.push(Value::Object(obj));
    }
    Ok(wynik)
}

fn klatka(film: &Path, czas: f64, tmp: &Path) -> Result<PathBuf, String> {
    if system::ktory(OsStr::new("ffmpeg"), None).is_none() {
        return Err("klatka filmu wymaga ffmpeg".to_owned());
    }
    let out = system::pathlib(
        tmp.join(format!("klatka-{}.png", format_g(czas)))
            .as_os_str(),
    );
    let args = vec![
        "ffmpeg".to_owned(),
        "-nostdin".to_owned(),
        "-v".to_owned(),
        "error".to_owned(),
        "-y".to_owned(),
        "-ss".to_owned(),
        repr_float(czas),
        "-i".to_owned(),
        tekst_sciezki(film),
        "-frames:v".to_owned(),
        "1".to_owned(),
        tekst_sciezki(&out),
    ];
    let r = uruchom_program(&args, 120.0, None, false)?;
    if r.kod != 0 || !out.is_file() {
        let blad = skroc_znaki(system::py_strip(&tekst_danych(&r.stderr)), 200);
        return Err(format!(
            "nie wyjąłem klatki {} s z {}: {blad}",
            format_g(czas),
            nazwa_path(film)
        ));
    }
    Ok(out)
}

fn bez_ogonkow(s: &str) -> String {
    let zlozone = casefold(s);
    zloz(&zlozone)
}

fn norm_tekst(s: &str) -> (String, Vec<usize>) {
    let mut out = String::new();
    let mut mapa: Vec<usize> = Vec::new();
    let mut spacja = false;
    for (i, c) in s.chars().enumerate() {
        let z = bez_ogonkow(&c.to_string());
        if z.is_empty() {
            continue;
        }
        if z.chars().all(system::py_isspace) {
            if !out.is_empty() && !spacja {
                out.push(' ');
                mapa.push(i);
            }
            spacja = true;
            continue;
        }
        spacja = false;
        for zz in z.chars() {
            out.push(zz);
            mapa.push(i);
        }
    }
    let wynik = system::py_strip(&out).to_owned();
    (wynik, mapa)
}

fn znajdz_znaki(hay: &str, needle: &str, od: usize) -> Option<usize> {
    let h: Vec<char> = hay.chars().collect();
    let n: Vec<char> = needle.chars().collect();
    if n.is_empty() {
        return (od <= h.len()).then_some(od);
    }
    if od >= h.len() || n.len() > h.len() {
        return None;
    }
    for i in od..=h.len() - n.len() {
        if &h[i..i + n.len()] == &n[..] {
            return Some(i);
        }
    }
    None
}

fn podnapis_znaki(s: &str, a: usize, b: usize) -> String {
    s.chars().skip(a).take(b.saturating_sub(a)).collect()
}

fn szukaj(strony: &[Value], fraza: &str) -> Result<Vec<Value>, String> {
    let (cel, _) = norm_tekst(fraza);
    if cel.is_empty() {
        return Err("--szukaj: pusty tekst".to_owned());
    }
    let cel_len = cel.chars().count();
    let mut trafienia = Vec::new();
    for s in strony {
        let strona_nr = s.get("strona").cloned().unwrap_or(Value::Null);
        let linie_v = s
            .get("linie")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        for ln in &linie_v {
            let tekst = ln.get("tekst").and_then(Value::as_str).unwrap_or("").to_owned();
            let (n, mapa) = norm_tekst(&tekst);
            let mut start_opt = znajdz_znaki(&n, &cel, 0);
            while let Some(start) = start_opt {
                if start + cel_len - 1 >= mapa.len() {
                    break;
                }
                let a = mapa[start];
                let b = mapa[start + cel_len - 1] + 1;
                let ramka_v = ln
                    .get("ramka")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let x0 = ramka_v.first().and_then(wartosc_liczba).unwrap_or(0.0);
                let y0 = ramka_v.get(1).and_then(wartosc_liczba).unwrap_or(0.0);
                let x1 = ramka_v.get(2).and_then(wartosc_liczba).unwrap_or(0.0);
                let y1 = ramka_v.get(3).and_then(wartosc_liczba).unwrap_or(0.0);
                let szer = (x1 - x0) / (tekst.chars().count().max(1) as f64);
                let r0 = py_round_int(x0 + a as f64 * szer);
                let r2 = py_round_int(x0 + b as f64 * szer);
                let ry0 = py_round_int(y0);
                let ry1 = py_round_int(y1);
                let srodek_x = py_round_int((r0 + r2) as f64 / 2.0);
                let srodek_y = py_round_int((ry0 + ry1) as f64 / 2.0);
                let tekst_traf = podnapis_znaki(&tekst, a, b);
                let pewnosc = ln.get("pewnosc").cloned().unwrap_or(Value::Null);
                let mut obj = Map::new();
                obj.insert("strona".to_owned(), strona_nr.clone());
                obj.insert("tekst".to_owned(), Value::String(tekst_traf));
                obj.insert("linia".to_owned(), Value::String(tekst.clone()));
                obj.insert(
                    "ramka".to_owned(),
                    Value::Array(vec![json!(r0), json!(ry0), json!(r2), json!(ry1)]),
                );
                obj.insert(
                    "srodek".to_owned(),
                    Value::Array(vec![json!(srodek_x), json!(srodek_y)]),
                );
                obj.insert("pewnosc".to_owned(), pewnosc);
                trafienia.push(Value::Object(obj));
                start_opt = znajdz_znaki(&n, &cel, start + 1);
            }
        }
    }
    Ok(trafienia)
}

fn tekst_strony(s: &Value, md: bool) -> String {
    if md
        && let Some(markdown) = s.get("markdown").and_then(Value::as_str)
        && !markdown.is_empty()
    {
        return system::py_strip(markdown).to_owned();
    }
    let linie_v = s
        .get("linie")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    linie_v
        .iter()
        .map(|ln| ln.get("tekst").and_then(Value::as_str).unwrap_or(""))
        .collect::<Vec<_>>()
        .join("\n")
}

fn odczytaj(plik: &Path, pola: &Map<String, Value>, tmp: &Path) -> Result<Value, String> {
    if !plik.is_file() {
        return Err(format!("nie ma pliku {}", tekst_sciezki(plik)));
    }
    let mut zrodlo = plik.to_path_buf();
    let czas = pola
        .get("czas")
        .and_then(Value::as_f64)
        .filter(|v| *v != 0.0)
        .unwrap_or(0.0);
    if FILMY.contains(&sufiks_python(plik).as_str()) {
        zrodlo = klatka(plik, czas, tmp)?;
    }
    let t0 = Instant::now();
    let mut uwagi: Vec<String> = Vec::new();
    let silnik_arg = pola
        .get("silnik")
        .and_then(Value::as_str)
        .unwrap_or("auto")
        .to_owned();
    let strony_arg = pola.get("strony").and_then(Value::as_str);
    let dpi = pola.get("dpi").and_then(Value::as_f64).unwrap_or(200.0);
    let watki = pola.get("watki").and_then(Value::as_i64).unwrap_or(1);
    let wzory = pola.get("wzory").and_then(Value::as_bool).unwrap_or(false);
    let jezyk = pola
        .get("jezyk")
        .and_then(Value::as_str)
        .unwrap_or("pol+eng")
        .to_owned();
    let mut silnik = silnik_arg.clone();
    let mut strony: Option<Vec<Value>> = None;
    if silnik == "auto" || silnik == "indra" {
        match czytaj_indra(&zrodlo, strony_arg, dpi, watki, wzory) {
            Ok(wynik) => {
                strony = Some(wynik);
                silnik = "indra".to_owned();
            }
            Err(e) => {
                if silnik_arg == "indra" {
                    return Err(format!("Indra OCR: {e}"));
                }
                uwagi.push(format!(
                    "Indra niedostępna ({}), czytał Tesseract",
                    skroc_znaki(&e, 160)
                ));
            }
        }
    }
    let strony = match strony {
        Some(wynik) => wynik,
        None => {
            silnik = "tesseract".to_owned();
            czytaj_tesseract(&zrodlo, strony_arg, dpi, &jezyk, tmp)?
        }
    };
    let sek = zaokraglij(t0.elapsed().as_secs_f64(), 2);
    let mut obj = Map::new();
    obj.insert("plik".to_owned(), Value::String(as_posix(plik)));
    obj.insert("silnik".to_owned(), Value::String(silnik));
    obj.insert(
        "sek".to_owned(),
        Number::from_f64(sek)
            .map(Value::Number)
            .unwrap_or(Value::Null),
    );
    obj.insert("strony".to_owned(), Value::Array(strony));
    if zrodlo != plik {
        obj.insert(
            "klatka_s".to_owned(),
            Number::from_f64(czas)
                .map(Value::Number)
                .unwrap_or(Value::Null),
        );
    }
    if !uwagi.is_empty() {
        obj.insert(
            "uwagi".to_owned(),
            Value::Array(uwagi.into_iter().map(Value::String).collect()),
        );
    }
    Ok(Value::Object(obj))
}

/// Uruchamia `ocr.py` z argumentami bez nazwy skryptu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    let pola = match parsuj_skrypt(&schemat_argumentow(), argv) {
        Ok(WynikSkryptu::Pola(pola)) => pola,
        Ok(WynikSkryptu::Wyjscie(kod)) => return kod,
        Err(blad) => {
            wypisz_stderr(&format!("{blad}\n"));
            return 1;
        }
    };
    let wynik = (|| -> Result<i32, String> {
        if pola.get("stan").and_then(Value::as_bool).unwrap_or(false) {
            let r = stan();
            wypisz_stdout(&format!("{}\n", dumps(&r, false, false, Some(2))));
            let indra_ok = r.get("indra").map(prawdziwa).unwrap_or(false);
            let modele_ok = r.get("modele").map(prawdziwa).unwrap_or(false);
            let tesseract_ok = r.get("tesseract").map(prawdziwa).unwrap_or(false);
            return Ok(if (indra_ok && modele_ok) || tesseract_ok {
                0
            } else {
                1
            });
        }
        let pliki_v = pola
            .get("pliki")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
        if pliki_v.is_empty() {
            return Err(
                "podaj plik (zrzut ekranu, skan, zdjęcie, PDF albo film z --czas)".to_owned(),
            );
        }
        let pliki: Vec<PathBuf> = pliki_v
            .iter()
            .map(|v| system::pathlib(OsStr::new(v.as_str().unwrap_or(""))))
            .collect();
        let tmp = TempDir::nowy("jarvo-ocr-")?;
        let wyniki: Vec<Value> = pliki
            .iter()
            .map(|p| odczytaj(p, &pola, tmp.sciezka()))
            .collect::<Result<Vec<_>, String>>()?;
        if let Some(fraza) = pola.get("szukaj").and_then(Value::as_str) {
            let mut out = Vec::new();
            for w in &wyniki {
                let strony = w
                    .get("strony")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let trafienia = szukaj(&strony, fraza)?;
                let mut obj = Map::new();
                obj.insert(
                    "plik".to_owned(),
                    w.get("plik").cloned().unwrap_or(Value::Null),
                );
                obj.insert(
                    "silnik".to_owned(),
                    w.get("silnik").cloned().unwrap_or(Value::Null),
                );
                obj.insert("szukane".to_owned(), Value::String(fraza.to_owned()));
                obj.insert("trafienia".to_owned(), Value::Array(trafienia));
                if let Some(uwagi) = w.get("uwagi") {
                    obj.insert("uwagi".to_owned(), uwagi.clone());
                }
                out.push(Value::Object(obj));
            }
            let wynik = if out.len() == 1 {
                out.remove(0)
            } else {
                Value::Array(out)
            };
            wypisz_stdout(&format!("{}\n", dumps(&wynik, false, false, Some(2))));
            return Ok(0);
        }
        let format = pola
            .get("format")
            .and_then(Value::as_str)
            .unwrap_or("tekst");
        if format == "json" {
            let wynik = if wyniki.len() == 1 {
                wyniki[0].clone()
            } else {
                Value::Array(wyniki.clone())
            };
            wypisz_stdout(&format!("{}\n", dumps(&wynik, false, false, Some(2))));
            return Ok(0);
        }
        let md = format == "md";
        let mut kawalki: Vec<String> = Vec::new();
        for w in &wyniki {
            if wyniki.len() > 1 {
                let plik = w
                    .get("plik")
                    .map(tekst_pythona)
                    .unwrap_or_else(|| "None".to_owned());
                kawalki.push(format!("=== {plik} ==="));
            }
            let strony = w
                .get("strony")
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            for s in &strony {
                if strony.len() > 1 {
                    let nr = s
                        .get("strona")
                        .map(tekst_pythona)
                        .unwrap_or_else(|| "None".to_owned());
                    kawalki.push(format!("--- strona {nr} ---"));
                }
                kawalki.push(tekst_strony(s, md));
            }
            if let Some(uwagi) = w.get("uwagi").and_then(Value::as_array) {
                for u in uwagi {
                    wypisz_stderr(&format!("! {}\n", tekst_pythona(u)));
                }
            }
        }
        wypisz_stdout(&format!("{}\n", kawalki.join("\n")));
        Ok(0)
    })();
    match wynik {
        Ok(kod) => kod,
        Err(komunikat) => {
            wypisz_stderr(&format!("✗ {komunikat}\n"));
            1
        }
    }
}
