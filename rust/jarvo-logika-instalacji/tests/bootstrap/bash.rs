use super::super::{CZAS_LEKKA, CZAS_PELNA, NAPIS, ROBOT, ROBOT_ASCII};
use super::*;
use regex::Regex;

const ATRAPY: &str = r#"
uname() { case "${1:-}" in -m) echo "$FAKE_M" ;; *) echo "$FAKE_S" ;; esac; }
sysctl() { echo "${FAKE_ARM64:-0}"; }
defaults() { [ -n "${FAKE_JEZYKI:-}" ] && printf '(\n%s\n)\n' "$FAKE_JEZYKI"; }
"#;

fn msys(p: &Path) -> String {
    let s = p.to_str().unwrap();
    if cfg!(windows) {
        format!("/{}{}", s[..1].to_ascii_lowercase(), s[2..].replace('\\', "/"))
    } else {
        s.to_owned()
    }
}

fn bash(t: &Katalog) -> Command {
    // Nigdy System32\bash.exe (WSL).
    #[cfg(windows)]
    let program = std::env::split_paths(&std::env::var_os("PATH").unwrap())
        .filter(|p| p.join("git.exe").is_file())
        .filter_map(|p| Some(p.parent()?.join("bin/bash.exe")))
        .chain(std::env::var_os("ProgramFiles").map(|p| PathBuf::from(p).join("Git/bin/bash.exe")))
        .find(|p| p.is_file())
        .expect("Git Bash");
    #[cfg(not(windows))]
    let program = Path::new("bash");
    let mut cmd = polecenie(program.to_str().unwrap(), t);
    cmd.env_remove("MSYS_NO_PATHCONV")
        .env_remove("MSYS2_ARG_CONV_EXCL")
        .env("HOME", msys(&t.sciezka().join("dom")))
        .env("JARVO_ROOT", msys(&t.sciezka().join("root")))
        .env("BOOT", msys(&repo().join("jarvo/bootstrap/install.sh")))
        .env("GLOWNY", msys(&repo().join("install.sh")))
        .env("JARVO_BEZ_PATH", "1")
        .env("JARVO_PROC_VERSION", "/dev/null")
        .env("BASH_COMPAT", "3.2");
    cmd
}

fn sh(t: &Katalog, skrypt: &str) -> Command {
    let mut cmd = bash(t);
    cmd.arg("-c").arg(format!("{ATRAPY}\n{skrypt}"));
    cmd
}

#[test]
fn skladnia_i_rozwiniecia_zmiennych_bash_32() {
    let t = Katalog::nowy();
    let zmienna = Regex::new(r"\$[A-Za-z_][A-Za-z0-9_]*[^\x00-\x7f]").unwrap();
    for plik in ["jarvo/bootstrap/install.sh", "install.sh"] {
        let p = repo().join(plik);
        let tekst = fs::read_to_string(&p).unwrap();
        assert_eq!(tekst.lines().next(), Some("#!/usr/bin/env bash"));
        udany(&bash(&t).arg("-n").arg(msys(&p)).output().unwrap());
        // Parser nowych wersji nawet w trybie zgodności dopuszcza te rozszerzenia.
        for w in tekst.lines().filter(|w| !w.trim_start().starts_with('#')) {
            assert!(!zmienna.is_match(w), "{plik}: {w}");
            for rozszerzenie in ["declare -A", "mapfile", ",,}", "^^}", "readarray", "local -n"] {
                assert!(!w.contains(rozszerzenie), "{plik}: {w}");
            }
        }
    }
}

#[test]
fn robot_napis_i_czasy_ekranu_instalatora() {
    let t = Katalog::nowy();
    let skrypt = r#"source "$BOOT"
printf '%s\n' "$ROBOT" "$NAPIS" "$ROBOT_ASCII" "$CZAS_LEKKA" "$CZAS_PELNA""#;
    let wynik = udany(&sh(&t, skrypt).output().unwrap());
    let czasy = [CZAS_LEKKA.to_string(), CZAS_PELNA.to_string()];
    let grafika = ROBOT.into_iter().chain(NAPIS).chain(ROBOT_ASCII);
    assert!(wynik.lines().eq(grafika.chain(czasy.iter().map(String::as_str))));

    // Dane ekranu PS są literałami ASCII. Porównujemy je z rysunkiem instalatora także bez PowerShella.
    let ps = fs::read_to_string(repo().join("jarvo/bootstrap/install.ps1")).unwrap();
    let dane = |nazwa: &str| {
        let mut wiersze = ps.lines();
        let (_, wartosc) = wiersze
            .by_ref()
            .filter_map(|w| w.trim().split_once(" = "))
            .find(|(k, _)| *k == nazwa)
            .unwrap();
        if wartosc == "@'" {
            wiersze.take_while(|w| *w != "'@").collect::<Vec<_>>().join("\n")
        } else {
            wartosc.to_owned()
        }
    };
    assert_eq!(dane("$JarvoCzasLekka"), czasy[0]);
    assert_eq!(dane("$JarvoCzasPelna"), czasy[1]);
    assert_eq!(dane("$JarvoRobot"), ROBOT.join("\n"));
    assert_eq!(dane("$JarvoNapis"), NAPIS.join("\n"));
}

#[test]
#[cfg(target_os = "linux")]
fn dash_odmawia_w_jezyku_komputera() {
    let t = Katalog::nowy();
    for (locale, tekst) in [("pl_PL.UTF-8", "przez bash"), ("C.UTF-8", "with bash")] {
        let r = polecenie("dash", &t)
            .arg(repo().join("jarvo/bootstrap/install.sh"))
            .env("LC_ALL", locale)
            .output();
        if matches!(&r, Err(e) if e.kind() == std::io::ErrorKind::NotFound) {
            return;
        }
        let r = r.unwrap();
        assert_eq!(r.status.code(), Some(1));
        assert!(String::from_utf8_lossy(&r.stderr).contains(tekst));
    }
}

#[test]
fn na_sucho_wybiera_pliki_platformy() {
    let lock = lock();
    let start = Regex::new(
        r"python313/3\.13\.17/bin/python3 -I -X utf8 \S+/app/fb7e3ffa0e77/jarvo/start\.py instaluj --web-lokalnie",
    )
    .unwrap();
    for (system, maszyna, arm, platforma) in [
        ("Darwin", "arm64", "1", "macos-arm64"),
        ("Darwin", "x86_64", "1", "macos-arm64"),
        ("Linux", "x86_64", "0", "linux-x64"),
        ("Linux", "aarch64", "0", "linux-arm64"),
    ] {
        let t = Katalog::nowy();
        let r = sh(&t, "source \"$BOOT\"; main")
            .env_remove("JARVO_BEZ_PATH")
            .env("JARVO_DRY_RUN", "1")
            .env("JARVO_REF", SHA)
            .env("JARVO_WEB_LOKALNIE", "1")
            .env("FAKE_S", system)
            .env("FAKE_M", maszyna)
            .env("FAKE_ARM64", arm)
            .output()
            .unwrap();
        let plan = udany(&r);
        assert!(plan.contains(&format!("platforma {platforma}")));
        for narzedzie in ["uv", "python313"] {
            let plik = &lock["narzedzia"][narzedzie]["pliki"][platforma];
            for pole in ["url", "sha256"] {
                assert!(
                    plan.contains(plik[pole].as_str().unwrap()),
                    "{narzedzie} {pole}: {plan}"
                );
            }
        }
        assert!(plan.contains("/program/narzedzia/python313/3.13.17"));
        assert!(plan.contains(&format!("codeload.github.com/jarojarojaro-jaro/JARVO/tar.gz/{SHA}")));
        assert!(start.is_match(&plan), "{plan}");
        assert!(!t.sciezka().join("root").exists());
    }
}

#[test]
fn mac_z_intelem_nie_pobiera() {
    let t = Katalog::nowy();
    let r = sh(&t, "source \"$BOOT\"; main")
        .env("JARVO_DRY_RUN", "1")
        .env("FAKE_S", "Darwin")
        .env("FAKE_M", "x86_64")
        .env("FAKE_ARM64", "0")
        .env("FAKE_JEZYKI", "    \"pl-PL\"")
        .output()
        .unwrap();
    let err = String::from_utf8_lossy(&r.stderr);
    assert_eq!(r.status.code(), Some(1));
    assert!(err.contains("Intel") && err.contains("I06"));
    assert!(!String::from_utf8_lossy(&r.stdout).contains("pobierz"));
}

#[test]
fn oba_skrypty_mowia_jezykiem_komputera() {
    let t = Katalog::nowy();
    for (system, jezyki, all, messages, lang, pl) in [
        ("Darwin", "    \"en-US\",\n    \"pl-PL\"", "", "", "pl_PL.UTF-8", false),
        ("Darwin", "    \"pl-PL\",\n    \"en-US\"", "", "", "C.UTF-8", true),
        ("Darwin", "    pl", "", "", "en_US.UTF-8", true),
        ("Darwin", "", "", "", "pl_PL.UTF-8", false),
        ("Linux", "", "", "", "pl_PL.UTF-8", true),
        ("Linux", "", "", "", "", false),
        ("Linux", "", "", "", "C.UTF-8", false),
        ("Linux", "", "POSIX", "", "pl_PL.UTF-8", false),
        ("Linux", "", "", "de_DE.UTF-8", "pl_PL.UTF-8", false),
    ] {
        let uruchom = |kod| {
            sh(&t, kod)
                .env("FAKE_S", system)
                .env("FAKE_M", "arm64")
                .env("FAKE_JEZYKI", jezyki)
                .env("LC_ALL", all)
                .env("LC_MESSAGES", messages)
                .env("LANG", lang)
                .env("JARVO_DRY_RUN", "1")
                .output()
                .unwrap()
        };
        let r = uruchom(r#"source "$BOOT"; die 'po polsku' 'in English'"#);
        assert_eq!(r.status.code(), Some(1));
        let oczekiwany = if pl { "JARVO: po polsku" } else { "JARVO: in English" };
        assert_eq!(String::from_utf8_lossy(&r.stderr).trim(), oczekiwany);
        let plan = udany(&uruchom(r#"source "$GLOWNY""#));
        assert!(plan.contains(if pl { "Na sucho (" } else { "Dry run (" }), "{plan}");
    }
}

#[test]
fn instalator_bez_tokena_i_bledy_procesu() {
    let t = Katalog::nowy();
    let py = t.sciezka().join("py/bin/python3");
    fs::create_dir_all(py.parent().unwrap()).unwrap();
    fs::write(
        &py,
        "#!/usr/bin/env bash\necho \"TOKEN=${JARVO_TOKEN:-BRAK} ARGV=$*\"\n",
    )
    .unwrap();
    let start = r#"source "$BOOT"; chmod +x py/bin/python3; PY_KAT=$PWD/py; APP=/x/app; DRY=0"#;
    let r = sh(&t, &format!("{start}; instalator --bez-startu"))
        .env_remove("JARVO_BEZ_PATH")
        .env("JARVO_TOKEN", "tajny-klucz-0123456789")
        .output()
        .unwrap();
    let s = udany(&r);
    assert!(s.contains("TOKEN=BRAK ARGV=-I -X utf8 /x/app/jarvo/start.py instaluj --bez-startu"));
    assert!(!s.contains("tajny") && !String::from_utf8_lossy(&r.stderr).contains("tajny"));
    for kod in [3, 1] {
        fs::write(&py, format!("#!/usr/bin/env bash\nexit {kod}\n")).unwrap();
        let r = sh(&t, &format!("{start}; instalator; echo KOD=$KOD")).output().unwrap();
        assert_eq!(r.status.code(), Some(1));
        assert!(!String::from_utf8_lossy(&r.stdout).contains("KOD="));
        let err = String::from_utf8_lossy(&r.stderr);
        assert!(err.contains("błędem") || err.contains("failed"), "{err}");
    }
}

#[test]
fn pobranie_suma_i_rozpakowanie_uv() {
    let dane = uv();
    let sha = suma(&dane);
    let http = serwer("uv.tar.gz", dane);
    for dobra in [true, false] {
        let t = Katalog::nowy();
        let kod = r#"source "$BOOT"
plik() { K=1.0; P=1; F=tar.gz; U=$URL; S=$SUMA; }
PLATFORMA=linux-x64; PROGRAM=$PWD/program; POBRANE=$PWD/pobrane; DRY=0
narzedzie uv; narzedzie uv"#;
        let zla = "0".repeat(64);
        let r = sh(&t, kod)
            .env("URL", &http.url)
            .env("SUMA", if dobra { &sha } else { &zla })
            .output()
            .unwrap();
        let kat = t.sciezka().join("program/narzedzia/uv/1.0");
        if dobra {
            assert!(udany(&r).contains("uv 1.0: już jest"));
            assert_eq!(fs::read(kat.join("uv")).unwrap(), b"atrapa-uv");
            assert_eq!(fs::read_to_string(kat.join(".jarvo-suma")).unwrap().trim(), sha);
        } else {
            assert_eq!(r.status.code(), Some(1));
            let err = String::from_utf8_lossy(&r.stderr);
            assert!(err.contains("Suma sha256") || err.contains("The sha256"), "{err}");
            assert!(!kat.exists());
            for plik in fs::read_dir(t.sciezka().join("pobrane")).unwrap() {
                assert!(!plik.unwrap().file_name().to_string_lossy().ends_with(".czesc"));
            }
        }
    }
}

#[test]
fn kod_jarva_zastepuje_niepelny_katalog() {
    let t = Katalog::nowy();
    let http = serwer("app.tar.gz", archiwum(true, false));
    let app = t.sciezka().join("program/app/fb7e3ffa0e77");
    fs::create_dir_all(app.join("resztka")).unwrap();
    let kod = r#"source "$BOOT"
adres_kodu() { echo "$URL"; }
PROGRAM=$PWD/program; POBRANE=$PWD/pobrane; DRY=0; kod; kod"#;
    let r = sh(&t, kod).env("URL", &http.url).env("SHA", SHA).output().unwrap();
    assert!(udany(&r).contains("już jest"));
    assert_eq!(fs::read(app.join("jarvo/start.py")).unwrap(), b"# start");
    assert_eq!(fs::read_to_string(app.join(".jarvo-wersja")).unwrap().trim(), SHA);
    assert!(!app.join("resztka").exists());
}
