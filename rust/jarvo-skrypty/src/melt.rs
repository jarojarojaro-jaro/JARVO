//! Natywne wejście `jarvo skrypt melt`: render i sprawdzenie projektu `.kdenlive` / `.mlt` przez melt z AppImage Kdenlive.
//!
//! Program Kdenlive pochodzi z `JARVO_KDENLIVE`, z PATH albo z manifestu instalacji Jarva (przy pierwszym
//! użyciu pobiera go `jarvo_logika_instalacji::przy_uzyciu` z sumą SHA-256). Skrypt montuje AppImage (FUSE 2), bez FUSE
//! rozpakowuje paczkę raz obok programu i uruchamia `melt` z otoczeniem jak AppRun paczki. Kod wyjścia jest
//! kodem melt.

use std::ffi::OsStr;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::time::{Duration, Instant};

use serde_json::Value;

use jarvo_fundament::Blad;
use jarvo_fundament::json::typ_pythona;
use jarvo_fundament::proces;
use jarvo_fundament::sciezka::{rodzic_pathlib, tekst_sciezki, zlacz_wiele};
use jarvo_logika_instalacji::instalator::{self, nazwa_wyjatku_rdzenia};
use jarvo_fundament::otoczenie::Proces;
use jarvo_logika_instalacji::pobieracz;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_logika_instalacji::przy_uzyciu::{self, BladOperacji, Sasiedzi};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;
use jarvo_logika_instalacji::venvy;

const OPIS: &str = r#"melt (MLT 7) z AppImage Kdenlive: render i sprawdzenie projektu `.kdenlive` / `.mlt` bez okna.

    jarvo skrypt melt projekt.kdenlive -consumer avformat:film.mp4 vcodec=libx264 acodec=aac
    jarvo skrypt melt film.mp4 -profile vertical_hd_30 -filter crop center=1         -attach dynamictext:"Napis" geometry=0%/75%:100%x15% halign=center size=72         -consumer avformat:pion.mp4 vcodec=libx264 acodec=aac preset=veryfast threads=2
    jarvo skrypt melt --program          # ścieżka AppImage Kdenlive (pobiera ją przy pierwszym użyciu)

AppImage Kdenlive (vendor/natywne.yaml `kdenlive`) ma w środku melt, ffmpeg i moduły MLT; skrypt montuje go
(FUSE 2), ustawia otoczenie jak AppRun paczki (moduły MLT, Qt bez ekranu) i uruchamia melt z podanymi argumentami.
Bez FUSE rozpakowuje paczkę raz obok programu. Kod wyjścia = kod melt.
"#;

const URUCHOM: &str = r#"this_dir="$1"; shift; for h in "$this_dir"/apprun-hooks/*.sh; do . "$h"; done; exec "$this_dir/usr/bin/melt" "$@""#;

#[derive(Debug)]
enum BladMelt {
    /// `sys.exit("...")` z komunikatem: bez śladu stosu, kod 1.
    Wyjscie(String),
    /// Nieoczekiwany wyjątek `BladPrzyUzyciu` albo błąd rdzenia.
    Operacja(BladOperacji),
    Rdzen(Blad),
    Traceback { typ: String, tekst: String },
}

impl From<BladOperacji> for BladMelt {
    fn from(blad: BladOperacji) -> Self {
        BladMelt::Operacja(blad)
    }
}

impl From<Blad> for BladMelt {
    fn from(blad: Blad) -> Self {
        BladMelt::Rdzen(blad)
    }
}

fn wypisz_stderr(tekst: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.flush();
}

fn wypisz_blad(blad: &BladMelt) {
    match blad {
        BladMelt::Wyjscie(tekst) => wypisz_stderr(&format!("{tekst}\n")),
        BladMelt::Operacja(BladOperacji::PrzyUzyciu(b)) => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  BladPrzyUzyciu: {b}\n"));
        }
        BladMelt::Operacja(BladOperacji::Rdzen(b)) | BladMelt::Rdzen(b) => {
            wypisz_stderr(&format!(
                "Traceback (most recent call last):\n  {}: {b}\n",
                nazwa_wyjatku_rdzenia(b)
            ));
        }
        BladMelt::Traceback { typ, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {typ}: {tekst}\n"));
        }
    }
}

struct SasiedziMelt;

impl Sasiedzi<BladOperacji> for SasiedziMelt {
    fn zapisz_atomowo(&mut self, cel: &Path, tekst: &str) -> Result<(), BladOperacji> {
        przenosne::zapisz_atomowo(cel, tekst.as_bytes(), None, 20).map_err(BladOperacji::Rdzen)
    }

    fn ustawienia(&mut self) -> Result<Vec<String>, BladOperacji> {
        Ok(instalator::USTAWIENIA.iter().map(|s| (*s).to_owned()).collect())
    }

    #[allow(clippy::too_many_arguments)]
    fn zainstaluj_venv(
        &mut self,
        u: &Uklad,
        app: &Path,
        nazwa: &str,
        wpis: &Value,
        uv: &Path,
        python: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), BladOperacji>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(Value, bool), BladOperacji> {
        venvy::zainstaluj::<BladOperacji>(u, app, nazwa, wpis, uv, python, log, przerwanie)
    }
}

fn wczytaj_app(current: &Path, root: &Path) -> Result<PathBuf, BladMelt> {
    let brak = || {
        BladMelt::Wyjscie(format!(
            "BŁĄD: brak instalacji Jarva w {}, więc nie ma skąd wziąć Kdenlive",
            tekst_sciezki(root)
        ))
    };
    let tekst = match przenosne::czytaj_tekst(current, Kodowanie::Utf8, 10) {
        Ok(tekst) => tekst,
        Err(_) => return Err(brak()),
    };
    let dane: Value = match serde_json::from_str(&tekst) {
        Ok(dane) => dane,
        Err(_) => return Err(brak()),
    };
    match dane {
        Value::Object(mapa) => match mapa.get("app") {
            Some(Value::String(s)) => Ok(system::pathlib(OsStr::new(s.as_str()))),
            Some(inne) => Err(BladMelt::Traceback {
                typ: "TypeError".into(),
                tekst: format!(
                    "expected str, bytes or os.PathLike object, not {}",
                    typ_pythona(inne)
                ),
            }),
            None => Err(brak()),
        },
        inne => Err(BladMelt::Traceback {
            typ: "TypeError".into(),
            tekst: format!(
                "'{}' object is not subscriptable",
                typ_pythona(&inne)
            ),
        }),
    }
}

fn program() -> Result<PathBuf, BladMelt> {
    if let Some(v) = std::env::var_os("JARVO_KDENLIVE").filter(|v| !v.is_empty()) {
        return Ok(system::pathlib(&v));
    }
    if let Some(p) = system::ktory(OsStr::new("kdenlive"), None) {
        return Ok(system::pathlib(&p));
    }
    let root = match std::env::var_os("JARVO_ROOT").filter(|v| !v.is_empty()) {
        Some(v) => system::pathlib(&v),
        None => {
            let dom = system::dom()?;
            system::pathlib(zlacz_wiele(&dom, &[".local", "share", "jarvo"]).as_os_str())
        }
    };
    let current = zlacz_wiele(&root, &["program", "current.json"]);
    let app = wczytaj_app(&current, &root)?;
    let u = przy_uzyciu::uklad(&Proces)?;
    let mut sasiedzi = SasiedziMelt;
    let mut wyjscie = pobieracz::Stderr;
    let mut log = |tekst: &str| -> Result<(), BladOperacji> {
        let mut err = io::stderr().lock();
        writeln!(err, "{tekst}").map_err(|e| BladOperacji::Rdzen(Blad::bez_sciezki(e)))?;
        err.flush().map_err(|e| BladOperacji::Rdzen(Blad::bez_sciezki(e)))
    };
    let mut przerwanie = || -> io::Result<()> { Ok(()) };
    let zadanie = przy_uzyciu::Zadanie {
        u: &u,
        nazwa: "kdenlive",
        app: Some(app.as_path()),
        platforma: None,
        app_domyslny: app.as_path(),
        pasek: true,
    };
    let wpis = przy_uzyciu::narzedzie::<BladOperacji, SasiedziMelt>(
        &zadanie,
        &mut log,
        &mut wyjscie,
        &mut sasiedzi,
        &mut przerwanie,
    )?;
    let program_n = przy_uzyciu::program_narzedzia(Some(&wpis), "kdenlive")?;
    match program_n {
        Some(p) => Ok(p),
        None => Err(BladMelt::Wyjscie(
            "BŁĄD: Kdenlive pobrany, ale bez programu w katalogu (zgłoś to)".to_owned(),
        )),
    }
}

#[cfg(unix)]
unsafe extern "C" {
    fn kill(pid: i32, sig: i32) -> i32;
}

fn terminuj(dziecko: &mut Child) {
    if matches!(dziecko.try_wait(), Ok(Some(_))) {
        return;
    }
    #[cfg(unix)]
    {
        // SAFETY: wysyłamy SIGTERM (15) do pid naszego procesu potomnego; wynik nie jest potrzebny.
        unsafe {
            kill(dziecko.id() as i32, 15);
        }
    }
    #[cfg(windows)]
    {
        let _ = dziecko.kill();
    }
}

fn main(argv: &[String]) -> Result<i32, BladMelt> {
    let prog = program()?;
    if argv.first().map(String::as_str) == Some("--program") {
        println!("{}", tekst_sciezki(&prog));
        return Ok(0);
    }
    if argv.is_empty() {
        println!("{OPIS}");
        return Ok(2);
    }
    let mut montaz: Option<Child> = None;
    let wynik = (|| -> Result<i32, BladMelt> {
        let mut dziecko = Command::new(&prog)
            .arg("--appimage-mount")
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .spawn()
            .map_err(|e| Blad::systemu(e, &prog))?;
        let mut linia = String::new();
        let mut czytnik = dziecko.stdout.take().map(BufReader::new);
        if let Some(czytnik) = czytnik.as_mut() {
            let _ = czytnik.read_line(&mut linia);
        }
        let oczyszczona = system::py_strip(&linia);
        let mut katalog = if oczyszczona.is_empty() {
            PathBuf::from(".")
        } else {
            system::pathlib(OsStr::new(oczyszczona))
        };
        let melt_w = zlacz_wiele(&katalog, &["usr", "bin", "melt"]);
        if !melt_w.is_file() {
            terminuj(&mut dziecko);
            drop(dziecko);
            katalog = zlacz_wiele(
                &rodzic_pathlib(&prog),
                &["rozpakowany", "squashfs-root"],
            );
            let melt_fb = zlacz_wiele(&katalog, &["usr", "bin", "melt"]);
            if !melt_fb.is_file() {
                wypisz_stderr("bez FUSE: rozpakowuję Kdenlive raz (ok. 1 min)\n");
                let rodzic = rodzic_pathlib(&katalog);
                match fs::create_dir(&rodzic) {
                    Ok(()) => {}
                    Err(e) if e.kind() == io::ErrorKind::AlreadyExists && rodzic.is_dir() => {}
                    Err(e) => return Err(BladMelt::Rdzen(Blad::systemu(e, &rodzic))),
                }
                let status = Command::new(&prog)
                    .arg("--appimage-extract")
                    .current_dir(&rodzic)
                    .stdout(Stdio::null())
                    .status()
                    .map_err(|e| Blad::systemu(e, &prog))?;
                if !status.success() {
                    return Err(BladMelt::Traceback {
                        typ: "subprocess.CalledProcessError".into(),
                        tekst: format!(
                            "Command {} returned non-zero exit status {}",
                            system::repr_napisu(&tekst_sciezki(&prog)),
                            proces::kod(status)
                        ),
                    });
                }
            }
        } else {
            montaz = Some(dziecko);
        }
        let mut cmd = Command::new("bash");
        cmd.arg("-c")
            .arg(URUCHOM)
            .arg("melt")
            .arg(tekst_sciezki(&katalog));
        cmd.args(argv);
        cmd.env("QT_QPA_PLATFORM", "offscreen");
        let status = cmd
            .status()
            .map_err(|e| Blad::systemu(e, Path::new("bash")))?;
        Ok(proces::kod(status))
    })();
    if let Some(mut dziecko) = montaz.take() {
        terminuj(&mut dziecko);
        let start = Instant::now();
        loop {
            match dziecko.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if start.elapsed() >= Duration::from_secs(10) {
                        let _ = dziecko.kill();
                        break;
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(_) => break,
            }
        }
    }
    wynik
}

/// Uruchamia `jarvo skrypt melt` z argumentami bez nazwy programu; zwraca kod wyjścia.
pub fn uruchom(argv: &[String]) -> i32 {
    match main(argv) {
        Ok(kod) => kod,
        Err(blad) => {
            wypisz_blad(&blad);
            1
        }
    }
}
