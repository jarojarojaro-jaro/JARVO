//! Natywne wejście skryptu `lemo_wake.py` (profil `jarvo-studio`): instalacja i środowisko lemo-wake.
//!
//! Wyrocznia: `profiles/jarvo-studio/scripts/lemo_wake.py` z `c69cbc2b` / `0a30e08f`. Ten moduł wypisuje
//! identyczny stdout i stderr oraz zwraca kod wyjścia jak oryginał. Bez PyO3 i bez wywoływania Pythona
//! dla logiki skryptu; programy zewnętrzne (git, uv, npm) idą przez PATH jak w oryginale.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, Write as _};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::LazyLock;

use jarvo_rdzen::Blad as BladRdzen;
use jarvo_rdzen::fundament::json::{dumps, tekst_pythona, wartosc_cyfry};
use jarvo_rdzen::fundament::proces;
use jarvo_rdzen::fundament::sciezka::{nazwa_path, rodzic_pathlib, tekst_sciezki, zlacz, zlacz_wiele};
use jarvo_rdzen::fundament::tekst::linie;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::system;
use regex::Regex;
use serde_json::{Map, Value};
use sha2::{Digest, Sha256};

const REPO: &str = "https://github.com/lemomo-ai/lemo-wake.git";
const REV: &str = "ebb758c66c61cf571b57d341ec3f5cbb4bf74d08";
const POMIN: [&str; 4] = [
    "/skills/upload/",
    "/README.zh-CN.md",
    "/.github/",
    "/.claude-plugin/",
];
const PY_PAKIETY: [&str; 6] = [
    "numpy==2.5.3",
    "pillow==13.0.0",
    "pillow-heif==1.8.0",
    "psd-tools==1.23.0",
    "opencv-python-headless==4.14.0.94",
    "onnxruntime==1.30.0",
];
const PW_VERSION: &str = "1.63.0";
const MODELE: [(&str, &[&str]); 5] = [
    ("depth", &["depth_anything_v2_small.onnx"]),
    ("general", &["birefnet_lite.onnx"]),
    ("portrait", &["modnet.onnx"]),
    ("sam", &["mobile_sam_image_encoder.onnx", "sam_mask_decoder_multi.onnx"]),
    ("lama", &["lama_fp32.onnx"]),
];
const ZNAKI_CMD: &str = "&|<>^%!\"\r\n";

const OPIS: &str = r#"lemo-wake dla Studia: jedno zdjęcie albo grafika → pętla ok. 5 s (MP4, GIF, WebP) i rozbicie na warstwy (PSD).

    python3 lemo_wake.py sprawdz        # co gotowe (JSON): biblioteka, Python, playwright, przeglądarka, modele, zgoda
    python3 lemo_wake.py instaluj       # raz: klon na przypiętym commicie + pakiety (ok. 350 MB, bez modeli)
    python3 lemo_wake.py env            # eval "$(python3 lemo_wake.py env)": LW, LW_WARSTWY, LW_PY, LEMO_WAKE_MODELS, LW_HISTORIA
    python3 lemo_wake.py uruchom -- <polecenie> [argumenty]   # to samo bez eval; {LW}, {LW_PY}… w argumentach

Biblioteka to sam skill z github.com/lemomo-ai/lemo-wake (wake + layers, bez upload: publikuje w cudzej galerii),
na tym samym commicie co kopia skilla w profilu (vendor/skills.lock.yaml → lemo-wake). Zasady jak narzedzia.py
Wideografa: wszystko raz do JARVO_NARZEDZIA (przeżywa restart i aktualizację), przeglądarka z CHROME_PATH,
Python z przypiętymi pakietami zamiast `uv run --script` (ten bierze najnowsze wersje przy każdym uruchomieniu).
Modele ONNX (ok. 600 MB z Hugging Face) pobierają same skrypty skilla dopiero po zgodzie właściciela
(`models.py consent yes`); trzymamy je poza klonem, więc aktualizacja biblioteki ich nie rusza.
Licencja CC BY-NC 4.0: użycie komercyjne tylko za zgodą autora (skill `zywy-obraz`).
Linux, macOS i Windows: venv w bin/ albo Scripts\, npm (.cmd) przez PATH, `env` na Windows ze ścieżkami
dla Git Bash (z „/”), `uruchom` bez powłoki."#;

#[derive(Debug)]
enum BladLemo {
    SystemExit(String),
    Blad(String),
}

impl BladLemo {
    fn z_bledu(e: BladRdzen) -> Self {
        BladLemo::Blad(e.to_string())
    }

    fn z_io(e: io::Error, p: &Path) -> Self {
        BladLemo::Blad(BladRdzen::systemu(e, p).to_string())
    }
}

#[derive(Debug)]
struct Sciezki {
    lib: PathBuf,
    dane: PathBuf,
    venv: PathBuf,
    skrypty: PathBuf,
}

impl Sciezki {
    fn nowe() -> Result<Self, BladLemo> {
        let root = match std::env::var_os("JARVO_NARZEDZIA").filter(|v| !v.is_empty()) {
            Some(v) => system::pathlib(&v),
            None => {
                let dom = system::dom().map_err(BladLemo::z_bledu)?;
                system::pathlib(zlacz_wiele(&dom, &[".cache", "jarvo-narzedzia"]).as_os_str())
            }
        };
        let lib = zlacz(&root, "lemo-wake");
        let dane = zlacz(&root, "lemo-wake-dane");
        let venv = zlacz(&lib, ".venv");
        let skrypty = zlacz_wiele(&lib, &["skills", "wake", "scripts"]);
        Ok(Sciezki {
            lib,
            dane,
            venv,
            skrypty,
        })
    }
}

fn venv_python(venv: &Path) -> PathBuf {
    if cfg!(windows) {
        zlacz(&zlacz(venv, "Scripts"), "python.exe")
    } else {
        zlacz(&zlacz(venv, "bin"), "python")
    }
}

fn znacznik_py(s: &Sciezki) -> PathBuf {
    zlacz(&s.venv, ".jarvo-ok")
}

fn znacznik_node(s: &Sciezki) -> PathBuf {
    zlacz_wiele(&s.skrypty, &["node_modules", ".jarvo-ok"])
}

fn podpis(tekst: &str) -> String {
    let hash = Sha256::digest(tekst.as_bytes());
    let mut hex = String::with_capacity(64);
    for bajt in hash.iter() {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{bajt:02x}");
    }
    hex[..16].to_owned()
}

fn czytaj_marker(p: &Path) -> String {
    match przenosne::czytaj_tekst(p, Kodowanie::Utf8, 1) {
        Ok(tekst) => system::py_strip(&tekst).to_owned(),
        Err(_) => String::new(),
    }
}

fn czytaj_utf8(p: &Path) -> Result<String, BladLemo> {
    przenosne::czytaj_tekst(p, Kodowanie::Utf8, 1).map_err(BladLemo::z_bledu)
}

fn zapisz_tekst_python(p: &Path, tekst: &str) -> Result<(), BladLemo> {
    #[cfg(windows)]
    let tekst = tekst.replace('\n', "\r\n");
    fs::write(p, tekst.as_bytes()).map_err(|e| BladLemo::z_io(e, p))
}

fn python_gotowy(s: &Sciezki) -> bool {
    venv_python(&s.venv).exists() && czytaj_marker(&znacznik_py(s)) == podpis(&PY_PAKIETY.join("\n"))
}

fn node_gotowy(s: &Sciezki) -> bool {
    let lock = zlacz(&s.skrypty, "package-lock.json");
    if !lock.exists() {
        return false;
    }
    let Ok(tresc) = czytaj_utf8(&lock) else {
        return false;
    };
    czytaj_marker(&znacznik_node(s)) == podpis(&tresc)
}

fn uv_zwolnienia(pakiety: &[&str]) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for spec in pakiety {
        if let Some((nazwa, _)) = spec.split_once("==") {
            out.push("--exclude-newer-package".to_owned());
            out.push(format!("{nazwa}=false"));
        }
    }
    out
}

fn as_posix(p: &Path) -> String {
    let s = tekst_sciezki(p);
    if cfg!(windows) {
        s.replace('\\', "/")
    } else {
        s
    }
}

fn powloka() -> &'static [(&'static str, &'static str)] {
    if cfg!(target_os = "macos") {
        &[
            ("chrome-headless-shell-mac-arm64", "chrome-headless-shell"),
            ("chrome-headless-shell-mac-x64", "chrome-headless-shell"),
        ]
    } else if cfg!(windows) {
        &[("chrome-headless-shell-win64", "chrome-headless-shell.exe")]
    } else {
        &[("chrome-headless-shell-linux64", "chrome-headless-shell")]
    }
}

fn przegladarka() -> Option<String> {
    if let Some(p) = std::env::var_os("CHROME_PATH") {
        if !p.is_empty() {
            let s = p.to_string_lossy().into_owned();
            if Path::new(&s).is_file() {
                return Some(s);
            }
        }
    }
    let env_base = std::env::var_os("PLAYWRIGHT_BROWSERS_PATH")?;
    if env_base.is_empty() {
        return None;
    }
    let base = system::pathlib(&env_base);
    let Ok(rd) = fs::read_dir(&base) else {
        return None;
    };
    let mut wpisy: Vec<(u128, PathBuf)> = Vec::new();
    for wpis in rd.flatten() {
        let nazwa_os = wpis.file_name();
        let nazwa = nazwa_os.to_string_lossy();
        if !nazwa.starts_with("chromium_headless_shell-") {
            continue;
        }
        let cyfry: String = nazwa
            .chars()
            .filter_map(|c| {
                wartosc_cyfry(c).and_then(|d| char::from_digit(d, 10))
            })
            .collect();
        let klucz: u128 = if cyfry.is_empty() {
            0
        } else {
            cyfry.parse().unwrap_or(u128::MAX)
        };
        wpisy.push((klucz, system::pathlib(wpis.path().as_os_str())));
    }
    wpisy.sort_by(|a, b| b.0.cmp(&a.0));
    for (_, d) in wpisy {
        for (katalog, plik) in powloka() {
            let exe = zlacz_wiele(&d, &[katalog, plik]);
            if exe.exists() {
                return Some(tekst_sciezki(&exe));
            }
        }
    }
    None
}

fn zgoda(s: &Sciezki) -> String {
    let p = zlacz_wiele(&s.dane, &["models", "consent.json"]);
    let tekst = match przenosne::czytaj_tekst(&p, Kodowanie::Utf8, 1) {
        Ok(t) => t,
        Err(_) => return "nie-pytano".to_owned(),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(v) => v,
        Err(_) => return "nie-pytano".to_owned(),
    };
    let Value::Object(mapa) = dane else {
        return "nie-pytano".to_owned();
    };
    match mapa.get("download") {
        Some(Value::Bool(true)) => "tak".to_owned(),
        Some(Value::Bool(false)) => "nie".to_owned(),
        _ => "nie-pytano".to_owned(),
    }
}

fn status(s: &Sciezki) -> Result<Map<String, Value>, BladLemo> {
    let biblioteka = if zlacz(&s.lib, ".git").exists() {
        git_head(&s.lib)? == REV
    } else {
        false
    };
    let python = python_gotowy(s);
    let playwright = node_gotowy(s);
    let przegladarka_val = match przegladarka() {
        Some(p) => Value::String(p),
        None => Value::Null,
    };
    let ffmpeg = system::ktory(OsStr::new("ffmpeg"), None).is_some()
        && system::ktory(OsStr::new("ffprobe"), None).is_some();
    let modele_dir = zlacz(&s.dane, "models");
    let mut modele = Map::new();
    for (klucz, pliki) in MODELE {
        let ok = pliki.iter().all(|f| zlacz(&modele_dir, *f).exists());
        modele.insert(klucz.to_owned(), Value::Bool(ok));
    }
    let mut w = Map::new();
    w.insert("biblioteka".to_owned(), Value::Bool(biblioteka));
    w.insert("python".to_owned(), Value::Bool(python));
    w.insert("playwright".to_owned(), Value::Bool(playwright));
    w.insert("przegladarka".to_owned(), przegladarka_val);
    w.insert("ffmpeg".to_owned(), Value::Bool(ffmpeg));
    w.insert("modele".to_owned(), Value::Object(modele));
    w.insert("zgoda_na_modele".to_owned(), Value::String(zgoda(s)));
    w.insert("katalog".to_owned(), Value::String(as_posix(&s.lib)));
    Ok(w)
}

fn env(s: &Sciezki) -> Vec<(String, String)> {
    let mut out: Vec<(String, String)> = vec![
        (
            "LW".to_owned(),
            tekst_sciezki(&zlacz_wiele(&s.lib, &["skills", "wake"])),
        ),
        (
            "LW_WARSTWY".to_owned(),
            tekst_sciezki(&zlacz_wiele(&s.lib, &["skills", "layers"])),
        ),
        ("LW_PY".to_owned(), tekst_sciezki(&venv_python(&s.venv))),
        (
            "LEMO_WAKE_MODELS".to_owned(),
            tekst_sciezki(&zlacz(&s.dane, "models")),
        ),
        (
            "LW_HISTORIA".to_owned(),
            tekst_sciezki(&zlacz(&s.dane, "history.jsonl")),
        ),
    ];
    if let Some(chrome) = przegladarka() {
        out.push(("CHROME".to_owned(), chrome));
    }
    out
}

fn dla_powloki(wartosc: &str) -> String {
    if cfg!(windows) {
        wartosc.replace('\\', "/")
    } else {
        wartosc.to_owned()
    }
}

fn git_head(dest: &Path) -> Result<String, BladLemo> {
    let mut cmd = Command::new("git");
    cmd.arg("-C").arg(tekst_sciezki(dest)).arg("rev-parse").arg("HEAD");
    let (_, stdout, _) = uruchom_przechwyc(&mut cmd)?;
    Ok(system::py_strip(&stdout).to_owned())
}

fn uruchom_przechwyc(cmd: &mut Command) -> Result<(i32, String, String), BladLemo> {
    let program = cmd.get_program().to_string_lossy().into_owned();
    cmd.stdout(Stdio::piped()).stderr(Stdio::piped());
    let out = cmd
        .output()
        .map_err(|e| BladLemo::Blad(BladRdzen::systemu(e, Path::new(&program)).to_string()))?;
    Ok((
        proces::kod(out.status),
        proces::tekst(&out.stdout),
        proces::tekst(&out.stderr),
    ))
}

fn git_bash() -> Option<String> {
    let mut kandydaci: Vec<PathBuf> = Vec::new();
    if let Some(git) = system::ktory(OsStr::new("git"), None) {
        let sciezka = PathBuf::from(git);
        let rozw = match system::realpath(sciezka.as_os_str()) {
            Ok(r) => r,
            Err(_) => sciezka,
        };
        for przodek in rozw.ancestors().skip(1).take(3) {
            kandydaci.push(zlacz_wiele(przodek, &["bin", "bash.exe"]));
            kandydaci.push(zlacz_wiele(przodek, &["usr", "bin", "bash.exe"]));
        }
    }
    for (zmienna, czesci) in [
        ("ProgramFiles", &["Git", "bin", "bash.exe"][..]),
        ("ProgramW6432", &["Git", "bin", "bash.exe"][..]),
        ("LOCALAPPDATA", &["Programs", "Git", "bin", "bash.exe"][..]),
    ] {
        if let Some(val) = std::env::var_os(zmienna).filter(|v| !v.is_empty()) {
            let baza = system::pathlib(&val);
            kandydaci.push(zlacz_wiele(&baza, czesci));
        }
    }
    kandydaci
        .into_iter()
        .find(|k| k.is_file() && !tekst_sciezki(k).to_lowercase().contains("system32"))
        .map(|k| tekst_sciezki(&k))
}

fn program(nazwa: &str, path: Option<&OsStr>) -> Result<String, BladLemo> {
    if !cfg!(windows) || !system::dirname(OsStr::new(nazwa)).as_os_str().is_empty() {
        return Ok(nazwa.to_owned());
    }
    let maly = nazwa.to_lowercase();
    if matches!(maly.as_str(), "bash" | "bash.exe" | "sh" | "sh.exe") {
        return match git_bash() {
            Some(b) => Ok(b),
            None => Err(BladLemo::SystemExit(
                "brak Git Bash: na Windows polecenia bash potrzebują Git for Windows (bash z System32 to WSL)"
                    .to_owned(),
            )),
        };
    }
    match system::ktory(OsStr::new(nazwa), path) {
        Some(p) => Ok(p.to_string_lossy().into_owned()),
        None => Ok(nazwa.to_owned()),
    }
}

fn bez_wsadu(argv: &[String]) -> Result<(), BladLemo> {
    if cfg!(windows) {
        if let Some(pierwszy) = argv.first() {
            let maly = pierwszy.to_lowercase();
            if maly.ends_with(".cmd") || maly.ends_with(".bat") {
                if let Some(zle) = argv[1..]
                    .iter()
                    .find(|a| a.chars().any(|c| ZNAKI_CMD.contains(c)))
                {
                    let nazwa = nazwa_path(&system::pathlib(OsStr::new(pierwszy)));
                    let skrocone: String = zle.chars().take(60).collect();
                    return Err(BladLemo::SystemExit(format!(
                        "✗ {nazwa} to plik wsadowy cmd.exe, a argument {} ma znaki, które cmd.exe wykonałby jako polecenie (& | < > ^ % ! \"). Podaj go bez nich (np. w pliku).",
                        system::repr_napisu(&skrocone)
                    )));
                }
            }
        }
    }
    Ok(())
}

fn run(cmd: &[String], cwd: Option<&Path>, envs: &[(&str, &str)]) -> Result<(), BladLemo> {
    if cmd.is_empty() {
        return Ok(());
    }
    println!("▶ {}", cmd.join(" "));
    let _ = io::stdout().flush();
    let program0 = program(&cmd[0], None)?;
    let mut c = Command::new(program0.as_str());
    c.args(&cmd[1..]);
    if let Some(d) = cwd {
        c.current_dir(d);
    }
    for (k, v) in envs {
        c.env(*k, *v);
    }
    let status = c
        .status()
        .map_err(|e| BladLemo::Blad(BladRdzen::systemu(e, Path::new(&program0)).to_string()))?;
    if !status.success() {
        return Err(BladLemo::Blad(format!(
            "CalledProcessError: polecenie zakończyło się kodem {}",
            proces::kod(status)
        )));
    }
    Ok(())
}

fn klon(s: &Sciezki) -> Result<(), BladLemo> {
    let dest = &s.lib;
    let dest_s = tekst_sciezki(dest);
    if zlacz(dest, ".git").exists() {
        if git_head(dest)? != REV {
            let cmd: Vec<String> = vec![
                "git".to_owned(),
                "-C".to_owned(),
                dest_s.clone(),
                "fetch".to_owned(),
                "--quiet".to_owned(),
                "--filter=blob:none".to_owned(),
                "origin".to_owned(),
                REV.to_owned(),
            ];
            run(&cmd, None, &[])?;
        }
    } else {
        let rodzic = rodzic_pathlib(dest);
        fs::create_dir_all(&rodzic).map_err(|e| BladLemo::z_io(e, &rodzic))?;
        let cmd: Vec<String> = vec![
            "git".to_owned(),
            "clone".to_owned(),
            "--quiet".to_owned(),
            "--filter=blob:none".to_owned(),
            "--sparse".to_owned(),
            "--no-checkout".to_owned(),
            REPO.to_owned(),
            dest_s.clone(),
        ];
        run(&cmd, None, &[])?;
    }
    let wzorce: Vec<String> = std::iter::once("/*".to_owned())
        .chain(POMIN.iter().map(|p| format!("!{p}")))
        .collect();
    let mut cmd = Command::new("git");
    cmd.arg("-C")
        .arg(&dest_s)
        .arg("sparse-checkout")
        .arg("list");
    let (_, stdout, _) = uruchom_przechwyc(&mut cmd)?;
    let lista: Vec<String> = linie(&stdout).into_iter().map(str::to_owned).collect();
    if git_head(dest)? == REV && lista == wzorce {
        return Ok(());
    }
    let mut cmd: Vec<String> = vec![
        "git".to_owned(),
        "-C".to_owned(),
        dest_s.clone(),
        "sparse-checkout".to_owned(),
        "set".to_owned(),
        "--no-cone".to_owned(),
    ];
    cmd.extend(wzorce.iter().cloned());
    run(&cmd, None, &[])?;
    let cmd: Vec<String> = vec![
        "git".to_owned(),
        "-C".to_owned(),
        dest_s,
        "checkout".to_owned(),
        "--quiet".to_owned(),
        "--force".to_owned(),
        REV.to_owned(),
    ];
    run(&cmd, None, &[])?;
    Ok(())
}

fn instaluj_python(s: &Sciezki) -> Result<(), BladLemo> {
    let python = venv_python(&s.venv);
    if !python.exists() {
        let cmd: Vec<String> = if system::ktory(OsStr::new("uv"), None).is_some() {
            vec![
                "uv".to_owned(),
                "venv".to_owned(),
                "--quiet".to_owned(),
                "--python".to_owned(),
                "3.12".to_owned(),
                tekst_sciezki(&s.venv),
            ]
        } else {
            vec![
                "python3".to_owned(),
                "-m".to_owned(),
                "venv".to_owned(),
                tekst_sciezki(&s.venv),
            ]
        };
        run(&cmd, None, &[])?;
    }
    if system::ktory(OsStr::new("uv"), None).is_some() {
        let mut cmd: Vec<String> = vec![
            "uv".to_owned(),
            "pip".to_owned(),
            "install".to_owned(),
            "--quiet".to_owned(),
            "--python".to_owned(),
            tekst_sciezki(&python),
        ];
        cmd.extend(uv_zwolnienia(&PY_PAKIETY));
        cmd.extend(PY_PAKIETY.iter().map(|p| (*p).to_owned()));
        run(&cmd, None, &[])?;
    } else {
        let mut cmd: Vec<String> = vec![
            tekst_sciezki(&python),
            "-m".to_owned(),
            "pip".to_owned(),
            "install".to_owned(),
            "--quiet".to_owned(),
        ];
        cmd.extend(PY_PAKIETY.iter().map(|p| (*p).to_owned()));
        run(&cmd, None, &[])?;
    }
    let marker = znacznik_py(s);
    let tekst = format!("{}\n", podpis(&PY_PAKIETY.join("\n")));
    zapisz_tekst_python(&marker, &tekst)
}

fn instaluj_node(s: &Sciezki) -> Result<(), BladLemo> {
    let lock = zlacz(&s.skrypty, "package-lock.json");
    let tresc = czytaj_utf8(&lock)?;
    let dane: Value = serde_json::from_str(&tresc)
        .map_err(|e| BladLemo::Blad(format!("JSONDecodeError: {e}")))?;
    let wersja: Option<Value> = dane
        .get("packages")
        .and_then(Value::as_object)
        .and_then(|m| m.get("node_modules/playwright-core"))
        .and_then(Value::as_object)
        .and_then(|m| m.get("version"))
        .cloned();
    let rowna = matches!(&wersja, Some(Value::String(v)) if v.as_str() == PW_VERSION);
    if !rowna {
        let tekst = match &wersja {
            Some(v) => tekst_pythona(v),
            None => "None".to_owned(),
        };
        return Err(BladLemo::SystemExit(format!(
            "package-lock skilla ma playwright-core {tekst}, a przeglądarka z obrazu pasuje do {PW_VERSION}"
        )));
    }
    let cmd: Vec<String> = vec![
        "npm".to_owned(),
        "ci".to_owned(),
        "--omit=dev".to_owned(),
        "--no-audit".to_owned(),
        "--no-fund".to_owned(),
        "--silent".to_owned(),
    ];
    run(
        &cmd,
        Some(&s.skrypty),
        &[("PLAYWRIGHT_SKIP_BROWSER_DOWNLOAD", "1")],
    )?;
    let tresc2 = czytaj_utf8(&lock)?;
    let marker = znacznik_node(s);
    let tekst = format!("{}\n", podpis(&tresc2));
    zapisz_tekst_python(&marker, &tekst)
}

fn instaluj(s: &Sciezki) -> Result<(), BladLemo> {
    klon(s)?;
    if !python_gotowy(s) {
        instaluj_python(s)?;
    }
    if !node_gotowy(s) {
        instaluj_node(s)?;
    }
    let modele = zlacz(&s.dane, "models");
    fs::create_dir_all(&modele).map_err(|e| BladLemo::z_io(e, &modele))?;
    let st = status(s)?;
    println!("{}", dumps(&Value::Object(st), false, false, Some(2)));
    Ok(())
}

fn uruchom_polecenie(s: &Sciezki, polecenie: &[String]) -> Result<i32, BladLemo> {
    static RE_PLACEHOLDER: LazyLock<Regex> =
        LazyLock::new(|| Regex::new(r"\{([A-Z_][A-Z0-9_]*)\}").expect("wzór zmiennej"));
    let zmienne = env(s);
    let podstaw = |arg: &str| -> String {
        RE_PLACEHOLDER
            .replace_all(arg, |caps: &regex::Captures<'_>| -> String {
                let klucz = caps.get(1).map(|m| m.as_str()).unwrap_or("");
                match zmienne.iter().find(|(k, _)| k.as_str() == klucz) {
                    Some((_, v)) => v.clone(),
                    None => caps
                        .get(0)
                        .map(|m| m.as_str().to_owned())
                        .unwrap_or_default(),
                }
            })
            .into_owned()
    };
    let mut argv: Vec<String> = polecenie.iter().map(|a| podstaw(a)).collect();
    if argv.is_empty() {
        return Ok(0);
    }
    let path = std::env::var_os("PATH");
    let program0 = program(&argv[0], path.as_deref())?;
    argv[0] = program0;
    bez_wsadu(&argv)?;
    let mut c = Command::new(argv[0].as_str());
    c.args(&argv[1..]);
    for (k, v) in &zmienne {
        c.env(k, v);
    }
    let status = c.status().map_err(|e| {
        BladLemo::Blad(BladRdzen::systemu(e, Path::new(&argv[0])).to_string())
    })?;
    Ok(proces::kod(status))
}

fn uruchom_main(argv: &[String]) -> Result<i32, BladLemo> {
    let s = Sciezki::nowe()?;
    let cmd = argv.first().map(String::as_str).unwrap_or("sprawdz");
    match cmd {
        "sprawdz" => {
            let st = status(&s)?;
            println!("{}", dumps(&Value::Object(st), false, false, Some(2)));
            Ok(0)
        }
        "instaluj" => {
            instaluj(&s)?;
            Ok(0)
        }
        "env" => {
            let zmienne = env(&s);
            let linie_out: Vec<String> = zmienne
                .iter()
                .map(|(k, v)| {
                    format!(
                        "export {k}={}",
                        dumps(&Value::String(dla_powloki(v)), false, false, None)
                    )
                })
                .collect();
            println!("{}", linie_out.join("\n"));
            Ok(0)
        }
        "uruchom" => {
            let polecenie: &[String] = if argv.get(1).map(String::as_str) == Some("--") {
                &argv[2..]
            } else if argv.len() > 1 {
                &argv[1..]
            } else {
                &[]
            };
            if polecenie.is_empty() {
                return Err(BladLemo::SystemExit(
                    "uruchom -- <polecenie> [argumenty]".to_owned(),
                ));
            }
            uruchom_polecenie(&s, polecenie)
        }
        _ => {
            print!("{OPIS}\n\n");
            let _ = io::stdout().flush();
            Ok(2)
        }
    }
}

pub fn uruchom(argv: &[String]) -> i32 {
    match uruchom_main(argv) {
        Ok(kod) => kod,
        Err(BladLemo::SystemExit(msg)) | Err(BladLemo::Blad(msg)) => {
            eprintln!("{msg}");
            1
        }
    }
}
