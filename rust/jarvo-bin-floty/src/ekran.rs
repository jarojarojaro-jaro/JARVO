//! `jarvo-ekran`: zrzut albo nagranie ekranu tego komputera albo zdalnego po SSH. Na stdout jedna linia `MEDIA:<plik>`.

use std::ffi::{OsStr, OsString};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Output, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::{proces, system};

use crate::argumenty::{Argumenty, Opis, blad};

/// Najdłuższe nagranie (sekundy).
const MAKS_CZAS_S: u64 = 300;
const SSH_OPCJE: [&str; 4] = ["-o", "BatchMode=yes", "-o", "ConnectTimeout=15"];
const FFMPEG: [&str; 5] = ["-hide_banner", "-loglevel", "error", "-y", "-nostdin"];
const KODER: [&str; 14] = [
    "-vf",
    "crop=trunc(iw/2)*2:trunc(ih/2)*2",
    "-c:v",
    "libx264",
    "-preset",
    "ultrafast",
    "-crf",
    "28",
    "-pix_fmt",
    "yuv420p",
    "-movflags",
    "+faststart",
    "-threads",
    "2",
];

const OPIS: Opis = Opis {
    opcje: &[
        (&["--wyjscie", "-o"], true),
        (&["--czas", "-d"], true),
        (&["--ssh"], true),
        (&["--display"], true),
        (&["--w-trakcie"], true),
        (&["--opoznienie"], true),
        (&["--fps"], true),
        (&["--timeout"], true),
    ],
    pomoc: "Zrzut albo nagranie N sekund ekranu tego komputera albo zdalnego po SSH.

    jarvo-ekran -o zrzut.png
    jarvo-ekran --czas 10 -o film.mp4
    jarvo-ekran --ssh jaro@100.82.234.54 --czas 10 -o mac.mp4 --w-trakcie 'jarvo-model -m qwen4 \"test\"'

  -o, --wyjscie PLIK      .png dla zrzutu, .mp4 albo .mov dla nagrania
  -d, --czas SEKUNDY      0 albo brak: zrzut, 1..300: nagranie
  --ssh HOST              zdalny komputer (macOS albo Linux)
  --display EKRAN         ekran X11 dla Linuksa (domyślnie $DISPLAY albo :0)
  --w-trakcie POLECENIE   polecenie uruchamiane lokalnie w trakcie nagrania
  --opoznienie SEKUNDY    przed --w-trakcie (domyślnie 0.5)
  --fps N                 klatki na sekundę (domyślnie 15)
  --timeout SEKUNDY       limit czasu (domyślnie czas + 60)
",
};

struct Zlecenie<'a> {
    czas: u64,
    fps: u32,
    ekran: Option<&'a str>,
    limit: Duration,
    w_trakcie: Option<&'a str>,
    opoznienie: Duration,
    srodowisko: &'a [(OsString, OsString)],
}

fn zmienna<'a>(srodowisko: &'a [(OsString, OsString)], nazwa: &str) -> Option<&'a OsStr> {
    srodowisko
        .iter()
        .find(|(k, v)| k.eq_ignore_ascii_case(nazwa) && !v.is_empty())
        .map(|(_, v)| v.as_os_str())
}

/// `shlex.quote`.
fn cytuj(tekst: &str) -> String {
    format!("'{}'", tekst.replace('\'', "'\"'\"'"))
}

fn gotowy(plik: &Path) -> bool {
    fs::metadata(plik).is_ok_and(|m| m.is_file() && m.len() > 0)
}

/// Polecenie `--w-trakcie`: rusza po opóźnieniu, a po końcu nagrania ma 5 s na dokończenie.
fn akcja(polecenie: String, opoznienie: Duration, srodowisko: Vec<(OsString, OsString)>, koniec: mpsc::Receiver<()>) {
    if koniec.recv_timeout(opoznienie) != Err(mpsc::RecvTimeoutError::Timeout) {
        return;
    }
    #[cfg(windows)]
    let mut cmd = {
        // cmd nie zna ucieczki `\"` z `arg`: polecenie idzie dosłownie
        let mut c = Command::new("cmd");
        std::os::windows::process::CommandExt::raw_arg(&mut c, format!("/S /C \"{polecenie}\""));
        c
    };
    #[cfg(not(windows))]
    let mut cmd = {
        let mut c = Command::new("sh");
        c.args(["-c", &polecenie]);
        c
    };
    cmd.env_clear()
        .envs(srodowisko)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let mut dziecko: Child = match cmd.spawn() {
        Ok(d) => d,
        Err(e) => {
            eprintln!("jarvo-ekran: ostrzeżenie: nie uruchomiłem --w-trakcie: {e}");
            return;
        }
    };
    let _ = koniec.recv();
    let od = Instant::now();
    while od.elapsed() < Duration::from_secs(5) {
        if !matches!(dziecko.try_wait(), Ok(None)) {
            return;
        }
        thread::sleep(Duration::from_millis(50));
    }
    let _ = dziecko.kill();
    let _ = dziecko.wait();
}

impl Zlecenie<'_> {
    fn program(&self, nazwa: &str) -> Option<OsString> {
        system::ktory(OsStr::new(nazwa), zmienna(self.srodowisko, "PATH"))
    }

    fn wymagany(&self, nazwa: &str) -> Result<OsString, Blad> {
        self.program(nazwa)
            .ok_or_else(|| blad(format!("brak programu {nazwa} w PATH")))
    }

    fn polecenie(&self, program: &OsStr) -> Command {
        let mut cmd = Command::new(program);
        cmd.stdin(Stdio::null())
            .env_clear()
            .envs(self.srodowisko.iter().map(|(k, v)| (k, v)));
        cmd
    }

    /// Koduje z niższym pierwszeństwem procesora, gdy jest `nice`.
    fn ffmpeg(&self) -> Result<Command, Blad> {
        let ffmpeg = self.wymagany("ffmpeg")?;
        let mut cmd = match self.program("nice").filter(|_| !cfg!(windows)) {
            Some(nice) => {
                let mut c = self.polecenie(&nice);
                c.args(["-n", "15"]).arg(ffmpeg);
                c
            }
            None => self.polecenie(&ffmpeg),
        };
        cmd.args(FFMPEG);
        Ok(cmd)
    }

    fn wykonaj(&self, cmd: &mut Command, limit: Duration, co: &str) -> Result<Output, Blad> {
        let wynik = proces::proba(cmd, limit)
            .map_err(|e| blad(format!("{co}: {e}")))?
            .ok_or_else(|| blad(format!("{co}: limit czasu {} s", limit.as_secs())))?;
        if wynik.status.success() {
            return Ok(wynik);
        }
        let tekst = String::from_utf8_lossy(if wynik.stderr.is_empty() {
            &wynik.stdout
        } else {
            &wynik.stderr
        })
        .trim()
        .to_owned();
        Err(blad(format!("{co} (kod {}): {tekst}", proces::kod(wynik.status))))
    }

    fn przechwyc(&self, cmd: &mut Command, co: &str) -> Result<(), Blad> {
        let akcja = self.w_trakcie.map(|polecenie| {
            let (koniec, odbior) = mpsc::channel();
            let (polecenie, opoznienie) = (polecenie.to_owned(), self.opoznienie);
            let srodowisko = self.srodowisko.to_vec();
            (
                koniec,
                thread::spawn(move || akcja(polecenie, opoznienie, srodowisko, odbior)),
            )
        });
        let wynik = self.wykonaj(cmd, self.limit, co);
        if let Some((koniec, watek)) = akcja {
            let _ = koniec.send(());
            drop(koniec);
            let _ = watek.join();
        }
        wynik.map(|_| ())
    }

    fn mov_do_mp4(&self, zrodlo: &Path, cel: &Path) -> Result<(), Blad> {
        let mut cmd = self.ffmpeg()?;
        cmd.arg("-i").arg(zrodlo).args(KODER).arg(cel);
        self.wykonaj(&mut cmd, self.limit, "zamiana .mov na .mp4").map(|_| ())
    }

    /// `screencapture` nagrywa .mov; .mp4 powstaje z pliku roboczego obok celu.
    fn macos(&self, cel: &Path, przechwyc: impl FnOnce(&Path) -> Result<(), Blad>) -> Result<(), Blad> {
        if self.czas == 0 || rozszerzenie(cel) != "mp4" {
            return przechwyc(cel);
        }
        let roboczy = cel.with_extension("tmp.mov");
        let wynik = przechwyc(&roboczy).and_then(|()| self.mov_do_mp4(&roboczy, cel));
        let _ = fs::remove_file(&roboczy);
        wynik
    }

    fn lokalnie(&self, cel: &Path) -> Result<(), Blad> {
        if cfg!(target_os = "macos") {
            return self.macos(cel, |plik| {
                let mut cmd = self.polecenie(&self.wymagany("screencapture")?);
                cmd.arg("-x");
                if self.czas > 0 {
                    cmd.args(["-V", &self.czas.to_string()]);
                }
                self.przechwyc(cmd.arg(plik), "screencapture")
            });
        }
        let ekran = if cfg!(windows) {
            "desktop".to_owned()
        } else {
            self.ekran_x11()?
        };
        let mut cmd = match self.ffmpeg() {
            Ok(cmd) => cmd,
            Err(b) if self.czas > 0 || cfg!(windows) => return Err(b),
            Err(_) => return self.zrzut_bez_ffmpeg(cel, &ekran),
        };
        cmd.args(["-f", if cfg!(windows) { "gdigrab" } else { "x11grab" }]);
        if self.czas > 0 {
            cmd.args(["-framerate", &self.fps.to_string(), "-draw_mouse", "1", "-i", &ekran])
                .args(["-t", &self.czas.to_string()])
                .args(KODER);
        } else {
            cmd.args(["-i", &ekran, "-frames:v", "1"]);
        }
        self.przechwyc(cmd.env("DISPLAY", &ekran).arg(cel), "nagranie ekranu")
    }

    fn zrzut_bez_ffmpeg(&self, cel: &Path, ekran: &str) -> Result<(), Blad> {
        for (nazwa, argumenty) in [
            ("scrot", &["-o"][..]),
            ("import", &["-window", "root"]),
            ("gnome-screenshot", &["-f"]),
            ("grim", &[]),
        ] {
            if let Some(program) = self.program(nazwa) {
                let mut cmd = self.polecenie(&program);
                return self.przechwyc(cmd.args(argumenty).arg(cel).env("DISPLAY", ekran), nazwa);
            }
        }
        Err(blad(
            "brak programu do zrzutu ekranu (ffmpeg, scrot, import, gnome-screenshot, grim)",
        ))
    }

    fn ekran_x11(&self) -> Result<String, Blad> {
        if let Some(e) = self.ekran {
            return Ok(e.to_owned());
        }
        if let Some(e) = zmienna(self.srodowisko, "DISPLAY") {
            return Ok(e.to_string_lossy().into_owned());
        }
        if Path::new("/tmp/.X11-unix/X0").exists() {
            return Ok(":0".to_owned());
        }
        Err(blad(
            "brak pulpitu X11 (DISPLAY nie jest ustawiony i brak /tmp/.X11-unix/X0); podaj --display albo --ssh",
        ))
    }

    fn ssh(&self, program: &str) -> Result<Command, Blad> {
        let mut cmd = self.polecenie(&self.wymagany(program)?);
        cmd.args(SSH_OPCJE);
        Ok(cmd)
    }

    fn zdalnie(&self, host: &str, cel: Option<PathBuf>) -> Result<PathBuf, Blad> {
        let wynik = self.wykonaj(
            self.ssh("ssh")?.args([host, "uname -s"]),
            Duration::from_secs(25),
            &format!("SSH do {host}"),
        )?;
        let nazwa = String::from_utf8_lossy(&wynik.stdout);
        let macos = match nazwa.lines().last().map(str::trim) {
            Some("Darwin") => true,
            Some("Linux") => false,
            inna => {
                return Err(blad(format!(
                    "nieobsługiwany system {host}: {}",
                    inna.unwrap_or("nieznany")
                )));
            }
        };
        let cel = cel.unwrap_or_else(|| self.domyslny_plik(macos));
        przygotuj_cel(&cel, self.czas)?;
        let nagranie_mov = macos && self.czas > 0;
        let zdalny = format!(
            "/tmp/jarvo-ekran-{}-{}.{}",
            std::process::id(),
            znacznik(),
            if nagranie_mov {
                "mov".to_owned()
            } else {
                rozszerzenie(&cel)
            }
        );
        let polecenie = if macos {
            let czas = if self.czas > 0 {
                format!("-V {} ", self.czas)
            } else {
                String::new()
            };
            format!("screencapture -x {czas}{zdalny}")
        } else {
            self.polecenie_linuksa(&zdalny)
        };
        let pobierz = |plik: &Path| {
            self.przechwyc(self.ssh("ssh")?.args([host, &polecenie]), &format!("ekran {host}"))?;
            let mut scp = self.ssh("scp")?;
            scp.arg(format!("{host}:{zdalny}")).arg(plik);
            self.wykonaj(&mut scp, self.limit, &format!("scp z {host}")).map(|_| ())
        };
        let wynik = if macos {
            self.macos(&cel, pobierz)
        } else {
            pobierz(&cel)
        };
        let _ = self.wykonaj(
            self.ssh("ssh")?.args([host, &format!("rm -f {zdalny}")]),
            Duration::from_secs(15),
            "sprzątanie",
        );
        wynik.map(|()| cel)
    }

    fn polecenie_linuksa(&self, plik: &str) -> String {
        let ekran = self.ekran.map_or_else(|| "\"${DISPLAY:-:0}\"".to_owned(), cytuj);
        let ffmpeg = FFMPEG.join(" ");
        let kod = if self.czas > 0 {
            format!(
                "nice -n 15 ffmpeg {ffmpeg} -f x11grab -framerate {} -draw_mouse 1 -i \"$DISPLAY\" -t {} {} {plik}",
                self.fps,
                self.czas,
                KODER.map(cytuj).join(" ")
            )
        } else {
            format!(
                "if command -v ffmpeg >/dev/null 2>&1; then ffmpeg {ffmpeg} -f x11grab -i \"$DISPLAY\" -frames:v 1 \
                 {plik}; elif command -v scrot >/dev/null 2>&1; then scrot -o {plik}; else import -window root {plik}; fi"
            )
        };
        format!("DISPLAY={ekran}; export DISPLAY; {kod}")
    }

    fn domyslny_plik(&self, macos: bool) -> PathBuf {
        let katalog = zmienna(self.srodowisko, "JARVO_DATA_DIR")
            .map(PathBuf::from)
            .or_else(|| zmienna(self.srodowisko, "JARVO_ROOT").map(|r| Path::new(r).join("dane").join("jarvo")))
            .map_or_else(std::env::temp_dir, |d| d.join("workspaces").join("ekran"));
        let typ = match (self.czas, macos) {
            (0, _) => "png",
            (_, true) => "mov",
            (_, false) => "mp4",
        };
        katalog.join(format!("jarvo-ekran-{}-{}.{typ}", znacznik(), std::process::id()))
    }
}

fn znacznik() -> u128 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_millis())
}

fn rozszerzenie(p: &Path) -> String {
    p.extension()
        .map(|e| e.to_string_lossy().to_lowercase())
        .unwrap_or_default()
}

fn przygotuj_cel(cel: &Path, czas: u64) -> Result<(), Blad> {
    let nazwa = cel.display();
    match (czas, rozszerzenie(cel).as_str()) {
        (0, "png") | (1.., "mp4" | "mov") => {}
        (0, _) => {
            return Err(blad(format!(
                "dla zrzutu ekranu podaj plik .png (dostałem {nazwa}); do nagrania dodaj --czas <sekundy>"
            )));
        }
        _ => {
            return Err(blad(format!(
                "dla nagrania podaj plik .mp4 albo .mov (dostałem {nazwa})"
            )));
        }
    }
    match cel.parent() {
        Some(k) if !k.as_os_str().is_empty() => fs::create_dir_all(k).map_err(|e| Blad::systemu(e, k)),
        _ => Ok(()),
    }
}

pub(crate) fn uruchom(argv: &[String], srodowisko: &[(OsString, OsString)]) -> Result<i32, Blad> {
    let Some(a) = Argumenty::czytaj(&OPIS, argv)? else {
        print!("{}", OPIS.pomoc);
        return Ok(0);
    };
    if let Some(nadmiar) = a.pozycyjne.first() {
        return Err(blad(format!("nieznany argument {nadmiar} (pomoc: --help)")));
    }
    let czas = a.liczba("--czas", 0)?;
    let fps = a.liczba("--fps", 15)?;
    let opoznienie = a.liczba("--opoznienie", 0.5)?;
    if czas > MAKS_CZAS_S {
        return Err(blad(format!("--czas musi być między 0 a {MAKS_CZAS_S} s")));
    }
    if !(1..=60).contains(&fps) {
        return Err(blad("--fps musi być między 1 a 60"));
    }
    let opoznienie = Duration::try_from_secs_f64(opoznienie).map_err(|_| blad("--opoznienie nie może być ujemne"))?;
    let limit = match a.liczba("--timeout", 0)? {
        0 => czas + 60,
        t => t,
    };
    let zlecenie = Zlecenie {
        czas,
        fps,
        ekran: a.opcja("--display").map(str::trim).filter(|e| !e.is_empty()),
        limit: Duration::from_secs(limit),
        w_trakcie: a.opcja("--w-trakcie").filter(|w| !w.is_empty()),
        opoznienie,
        srodowisko,
    };
    let cel = a
        .opcja("--wyjscie")
        .map(|p| system::rozwin_dom(OsStr::new(p)))
        .transpose()?;
    let wynik = match a.opcja("--ssh") {
        Some(host) => zlecenie.zdalnie(host.trim(), cel)?,
        None => {
            let cel = cel.unwrap_or_else(|| zlecenie.domyslny_plik(cfg!(target_os = "macos")));
            przygotuj_cel(&cel, czas)?;
            zlecenie.lokalnie(&cel)?;
            cel
        }
    };
    if !gotowy(&wynik) {
        return Err(blad(format!(
            "plik wynikowy jest pusty albo nie powstał ({})",
            wynik.display()
        )));
    }
    let pelna = system::absolute(wynik.as_os_str()).map_err(|e| Blad::systemu(e, &wynik))?;
    println!("MEDIA:{}", pelna.display());
    Ok(0)
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn typ_pliku_pasuje_do_zlecenia() {
        let t = tempfile::tempdir().unwrap();
        for (nazwa, czas, dobry) in [
            ("a.png", 0, true),
            ("a.PNG", 0, true),
            ("a.mp4", 5, true),
            ("a.mov", 5, true),
            ("a.mp4", 0, false),
            ("a.png", 5, false),
        ] {
            assert_eq!(
                przygotuj_cel(&t.path().join("nowy").join(nazwa), czas).is_ok(),
                dobry,
                "{nazwa} {czas}"
            );
        }
    }

    /// Zapis w osobnym procesie: równoległy test, który rozwidla ten proces, nie trzyma pliku otwartego (ETXTBSY).
    #[cfg(unix)]
    fn zapisz_skrypt(sciezka: &Path, kod: &str) {
        let zapis = Command::new("sh")
            .args(["-c", "printf %s \"$1\" > \"$2\" && chmod 755 \"$2\"", "-", kod])
            .arg(sciezka)
            .status()
            .unwrap();
        assert!(zapis.success());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn zdalny_ekran_macos_i_polecenie_w_trakcie() {
        let t = tempfile::tempdir().unwrap();
        let log = t.path().join("log");
        for (nazwa, kod) in [
            (
                "ssh",
                "#!/bin/sh\neval p=\\${$#}\necho \"$p\" >> LOG\ncase \"$p\" in uname*) echo Darwin;; screencapture*) sleep 1;; esac\n",
            ),
            ("scp", "#!/bin/sh\neval p=\\${$#}\necho film > \"$p\"\n"),
            ("ffmpeg", "#!/bin/sh\neval p=\\${$#}\necho mp4 > \"$p\"\n"),
        ] {
            zapisz_skrypt(&t.path().join(nazwa), &kod.replace("LOG", log.to_str().unwrap()));
        }
        let sciezki = format!("{}:/usr/bin:/bin", t.path().display());
        let cel = t.path().join("mac.mp4");
        let slad = t.path().join("slad");
        let argv: Vec<String> = [
            "--ssh",
            "u@h",
            "--czas",
            "3",
            "-o",
            cel.to_str().unwrap(),
            "--opoznienie",
            "0.1",
            "--w-trakcie",
            &format!("echo tak > {}", slad.display()),
        ]
        .iter()
        .map(|x| (*x).to_owned())
        .collect();
        assert_eq!(uruchom(&argv, &[("PATH".into(), sciezki.into())]).unwrap(), 0);
        assert_eq!(fs::read_to_string(&cel).unwrap(), "mp4\n");
        assert_eq!(fs::read_to_string(&slad).unwrap(), "tak\n");
        assert!(!t.path().join("mac.tmp.mov").exists());
        let log = fs::read_to_string(&log).unwrap();
        let wiersze: Vec<&str> = log.lines().collect();
        assert_eq!(wiersze.len(), 3, "{log}");
        assert!(wiersze[1].starts_with("screencapture -x -V 3 /tmp/jarvo-ekran-") && wiersze[1].ends_with(".mov"));
        assert!(wiersze[2].starts_with("rm -f /tmp/jarvo-ekran-"));
    }

    /// Cały program `<program>/bin-floty/jarvo-ekran` w osobnym procesie; ssh, scp i programy nagrywające to atrapy.
    #[cfg(unix)]
    mod program {
        use std::os::unix::process::CommandExt;

        use super::*;

        /// Argumenty programu (JSON) dla `TEN_TEST` puszczonego w osobnym procesie.
        const ARGV: &str = "JARVO_PROBA_EKRANU";
        const TEN_TEST: &str = "ekran::testy::program::bledy_rozszerzen_i_czasu";
        /// Wiersz między nagłówkiem programu testów a wyjściem `jarvo-ekran`.
        const POCZATEK: &str = "--- wyjście jarvo-ekran ---";

        /// Zdalny komputer z systemem z pliku `system` i plikami w `zdalny`; nagranie na macOS trwa, aż `--w-trakcie`
        /// zapisze `akcja.ok`.
        const SSH: &str = r#"#!/bin/sh
dir="$(dirname "$0")/.."
printf "SSH: %s\n" "$*" >> "$dir/log"
for cmd in "$@"; do :; done
plik="$dir/zdalny/${cmd##*/}"
case "$cmd" in
  "uname -s") cat "$dir/system" ;;
  screencapture*)
    i=0
    while [ ! -s "$dir/akcja.ok" ]; do
      i=$((i + 1))
      if [ $i -gt 200 ]; then echo "brak akcji w trakcie nagrania" >&2; exit 1; fi
      sleep 0.05
    done
    printf "MACMOV" > "$plik"
    ;;
  *ffmpeg*) printf "LINMP4" > "$plik" ;;
  rm\ -f*) rm -f "$plik" ;;
  *) exit 1 ;;
esac
"#;
        const SCP: &str = r#"#!/bin/sh
dir="$(dirname "$0")/.."
printf "SCP: %s\n" "$*" >> "$dir/log"
src=""
dst=""
for a in "$@"; do src="$dst"; dst="$a"; done
cp "$dir/zdalny/${src##*/}" "$dst"
"#;
        /// Lokalne `ffmpeg` i `screencapture`.
        const NAGRYWANIE: &str = r#"#!/bin/sh
printf "DISPLAY=%s | %s\n" "$DISPLAY" "$*" >> "$(dirname "$0")/../log"
for cel in "$@"; do :; done
printf "FAKEVIDEO" > "$cel"
"#;

        struct Wynik {
            kod: Option<i32>,
            stdout: String,
            stderr: String,
        }

        struct Komputer(tempfile::TempDir);

        impl Komputer {
            fn nowy() -> Self {
                let komputer = Self(tempfile::tempdir().unwrap());
                for katalog in ["bin", "program", "zdalny"] {
                    fs::create_dir(komputer.sciezka(katalog)).unwrap();
                }
                fs::write(komputer.sciezka("program/current.json"), "{}").unwrap();
                for (nazwa, kod) in [
                    ("ssh", SSH),
                    ("scp", SCP),
                    ("ffmpeg", NAGRYWANIE),
                    ("screencapture", NAGRYWANIE),
                ] {
                    zapisz_skrypt(&komputer.sciezka("bin").join(nazwa), kod);
                }
                komputer
            }

            /// Komputer, z którego `ssh` prowadzi do komputera z systemem `uname`.
            fn ze_zdalnym(uname: &str) -> Self {
                let komputer = Self::nowy();
                fs::write(komputer.sciezka("system"), format!("{uname}\n")).unwrap();
                komputer
            }

            fn sciezka(&self, wzgledna: &str) -> PathBuf {
                self.0.path().join(wzgledna)
            }

            /// Wywołania atrap, po jednym w wierszu.
            fn log(&self) -> String {
                fs::read_to_string(self.sciezka("log")).unwrap()
            }

            fn zdalny_posprzatany(&self) -> bool {
                fs::read_dir(self.sciezka("zdalny")).unwrap().next().is_none()
            }

            fn uruchom(&self, argv: &[&str], cel: &Path) -> Wynik {
                let argv = [argv, &["-o", cel.to_str().unwrap()][..]].concat();
                let wynik = Command::new(std::env::current_exe().unwrap())
                    .arg0(self.sciezka("program/bin-floty/jarvo-ekran"))
                    .args(["--exact", TEN_TEST, "--nocapture"])
                    .current_dir(self.0.path())
                    .env_clear()
                    .env("PATH", format!("{}:/usr/bin:/bin", self.sciezka("bin").display()))
                    .env(ARGV, serde_json::to_string(&argv).unwrap())
                    .output()
                    .unwrap();
                let stdout = String::from_utf8(wynik.stdout).unwrap();
                let stderr = String::from_utf8(wynik.stderr).unwrap();
                let Some((_, stdout)) = stdout.split_once(&format!("{POCZATEK}\n")) else {
                    panic!("program nie ruszył: {stdout}{stderr}");
                };
                Wynik {
                    kod: wynik.status.code(),
                    stdout: stdout.to_owned(),
                    stderr,
                }
            }

            /// Program się udaje, a na stdout jest tylko `MEDIA:<cel>`.
            fn udane(&self, argv: &[&str], cel: &Path) {
                let wynik = self.uruchom(argv, cel);
                assert_eq!(wynik.kod, Some(0), "{argv:?}: {}", wynik.stderr);
                assert_eq!(wynik.stdout, format!("MEDIA:{}\n", cel.display()), "{argv:?}");
            }
        }

        #[test]
        fn bledy_rozszerzen_i_czasu() {
            if let Ok(argv) = std::env::var(ARGV) {
                let argv: Vec<String> = serde_json::from_str(&argv).unwrap();
                let argv: Vec<OsString> = argv.into_iter().map(OsString::from).collect();
                let nazwa = crate::nazwa_z_argv0(&std::env::args_os().next().unwrap()).unwrap();
                println!("\n{POCZATEK}");
                std::process::exit(crate::uruchom(nazwa, &argv).unwrap());
            }
            let komputer = Komputer::nowy();
            for (argv, plik, komunikat) in [
                (&["--czas", "5"][..], "z.png", "podaj plik .mp4"),
                (&[], "film.mp4", "podaj plik .png"),
                (&["--czas", "999"], "x.mp4", "między 0 a 300 s"),
            ] {
                let wynik = komputer.uruchom(argv, &komputer.sciezka(plik));
                assert_eq!(wynik.kod, Some(1), "{plik}: {}", wynik.stderr);
                assert_eq!(wynik.stdout, "", "{plik}");
                assert!(wynik.stderr.contains(komunikat), "{plik}: {}", wynik.stderr);
            }
            assert!(!komputer.sciezka("log").exists(), "nagrywanie mimo błędu");
        }

        #[cfg(target_os = "linux")]
        #[test]
        fn nagranie_i_zrzut_ekranu_linuksa() {
            let komputer = Komputer::nowy();
            // katalog wyniku zakłada program
            let film = komputer.sciezka("wynik/nagranie.mp4");
            komputer.udane(&["--display", ":99", "--czas", "5"], &film);
            assert_eq!(fs::read(&film).unwrap(), b"FAKEVIDEO");
            komputer.udane(&["--display", ":99"], &komputer.sciezka("zrzut.png"));
            let log = komputer.log();
            assert_eq!(log.lines().count(), 2, "{log}");
            let oczekiwane = [
                &["DISPLAY=:99 |", "-f x11grab", "-i :99 ", "-t 5 "][..],
                &["DISPLAY=:99 |", "-f x11grab", "-i :99 ", "-frames:v 1 "],
            ];
            for (wiersz, fragmenty) in log.lines().zip(oczekiwane) {
                for fragment in fragmenty {
                    assert!(wiersz.contains(fragment), "{fragment}: {wiersz}");
                }
            }
        }

        /// Nagranie .mov z macOS przychodzi bez zamiany, a zdalny plik tymczasowy znika.
        #[test]
        fn zdalny_macos_nagrywa_mov_w_trakcie_polecenia() {
            let komputer = Komputer::ze_zdalnym("Darwin");
            let cel = komputer.sciezka("mac.mov");
            let akcja = komputer.sciezka("akcja.ok");
            let polecenie = format!("printf \"DONE\" > \"{}\"", akcja.display());
            let argv = [
                "--ssh",
                "jaro@100.82.234.54",
                "--czas",
                "10",
                "--opoznienie",
                "0.05",
                "--w-trakcie",
                &polecenie,
            ];
            komputer.udane(&argv, &cel);
            assert_eq!(fs::read(&cel).unwrap(), b"MACMOV");
            assert_eq!(fs::read_to_string(&akcja).unwrap(), "DONE");
            let log = komputer.log();
            let wiersze: Vec<&str> = log.lines().collect();
            assert_eq!(wiersze.len(), 4, "{log}");
            for (wiersz, poczatek, fragment) in [
                (wiersze[0], "SSH: ", "jaro@100.82.234.54 uname -s"),
                (
                    wiersze[1],
                    "SSH: ",
                    "jaro@100.82.234.54 screencapture -x -V 10 /tmp/jarvo-ekran-",
                ),
                (wiersze[2], "SCP: ", "jaro@100.82.234.54:/tmp/jarvo-ekran-"),
                (wiersze[3], "SSH: ", "jaro@100.82.234.54 rm -f /tmp/jarvo-ekran-"),
            ] {
                assert!(wiersz.starts_with(poczatek), "{poczatek}: {wiersz}");
                assert!(wiersz.contains(fragment), "{fragment}: {wiersz}");
            }
            assert!(komputer.zdalny_posprzatany());
        }

        #[test]
        fn zdalny_linux_nagrywa_ffmpegiem() {
            let komputer = Komputer::ze_zdalnym("Linux");
            let cel = komputer.sciezka("serwer.mp4");
            let argv = ["--ssh", "jaro@serwer", "--czas", "3", "--display", ":0"];
            komputer.udane(&argv, &cel);
            assert_eq!(fs::read(&cel).unwrap(), b"LINMP4");
            let log = komputer.log();
            for fragment in ["jaro@serwer DISPLAY=':0'; ", "-f x11grab ", " -t 3 "] {
                assert!(log.contains(fragment), "{fragment}: {log}");
            }
            assert!(komputer.zdalny_posprzatany());
        }
    }
}
