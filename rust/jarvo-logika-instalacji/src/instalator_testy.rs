//! Testy Rusta instalatora: przypadki z pytest (test_natywne_instalacja.py, test_natywne_cli.py,
//! test_lekka_instalacja.py, test_przy_uzyciu.py).

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, Read, Write};
use std::net::TcpListener;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::thread;

use crate::instalator::*;
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::{Blad, Rodzaj};
use serde_json::{Value, json};

static LICZNIK: AtomicU32 = AtomicU32::new(0);

struct Temp(PathBuf);

impl Temp {
    fn nowy() -> Self {
        let numer = LICZNIK.fetch_add(1, Ordering::Relaxed);
        let p = std::env::temp_dir().join(format!("jarvo-inst-test-{}-{numer}", std::process::id()));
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

fn uklad(t: &Temp) -> Uklad {
    let root = t.p().join("j");
    let p = |n: &str| root.join(n);
    Uklad::z_pol([
        root.clone(),
        p("program"),
        p("dane"),
        p("stan"),
        p("logi"),
        p("cache"),
        p("build"),
    ])
}

#[test]
fn json_shlex_i_isabs() {
    assert_eq!(
        json_instalatora(&json!({"b": 1, "a": "ż"})),
        "{\n  \"a\": \"ż\",\n  \"b\": 1\n}\n"
    );
    assert_eq!(shlex_quote("a b"), "'a b'");
    assert_eq!(shlex_quote("a'b"), "'a'\"'\"'b'");
    assert_eq!(isabs("/x"), !cfg!(windows));
    assert_eq!(isabs(r"C:\x"), cfg!(windows));
    assert!(!isabs("x"));
}

#[cfg(unix)]
#[test]
fn uruchom_captured_i_polecenie() {
    let argv: Vec<String> = ["sh", "-c", "printf hej; printf blad >&2; exit 3"]
        .into_iter()
        .map(String::from)
        .collect();
    let w = uruchom_polecenie(&argv, 5.0, &mut || Ok(())).unwrap();
    assert_eq!(w.kod, 3);
    assert_eq!(w.stdout, "hej");
    assert_eq!(w.stderr, "blad");
    let w2 = uruchom_captured(
        &[
            std::ffi::OsString::from("sh"),
            std::ffi::OsString::from("-c"),
            std::ffi::OsString::from("exit 0"),
        ],
        5.0,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(w2.kod, 0);
    let wolno: Vec<String> = ["sh", "-c", "sleep 2"].into_iter().map(String::from).collect();
    let blad = uruchom_polecenie(&wolno, 0.05, &mut || Ok(())).unwrap_err();
    assert!(matches!(blad, BladI::TimeoutProcesu { .. }));
    let mut przerwane = || Err(io::Error::from(io::ErrorKind::Interrupted));
    let blad = uruchom_polecenie(&wolno, 5.0, &mut przerwane).unwrap_err();
    assert!(blad.jest_przerwaniem());
}

#[cfg(unix)]
#[test]
fn uruchom_w_tle_core_i_systemowy_core() {
    let t = Temp::nowy();
    let log = t.p().join("log.txt");
    let pid = uruchom_w_tle_core(
        &["/bin/sh".into(), "-c".into(), "exit 0".into()],
        &[("PATH".into(), "/usr/bin:/bin".into())],
        &log,
        false,
    )
    .unwrap();
    assert!(pid > 0);
    assert!(log.is_file());
    let katalog = t.p().join("bin");
    fs::create_dir_all(&katalog).unwrap();
    let program = katalog.join("atrapa");
    fs::write(&program, b"#!/bin/sh\nexit 0\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
    }
    let mut env = HashMap::new();
    env.insert("PATH".to_owned(), katalog.to_string_lossy().into_owned());
    assert_eq!(
        systemowy_core("atrapa", false, &env),
        Some(program.to_string_lossy().into_owned())
    );
    assert_eq!(systemowy_core("nie-ma-takiego-programu", false, &env), None);
}

#[test]
fn port_zajety_rozpoznaje_nasluch() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port() as i64;
    assert!(port_zajety(port, 0.2, &mut || Ok(())).unwrap());
    drop(listener);
    assert!(!port_zajety(port, 0.2, &mut || Ok(())).unwrap());
    assert!(!port_zajety(-1, 0.1, &mut || Ok(())).unwrap());
}

#[test]
fn zapytaj_http_core_czyta_json() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let watek = thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        let cialo = "{\"a\": 1}";
        let odp = format!(
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
            cialo.len(),
            cialo
        );
        s.write_all(odp.as_bytes()).unwrap();
    });
    let url = format!("http://127.0.0.1:{port}/api/status");
    let odp = zapytaj_http_core(&url, 2.0, &mut || Ok(())).unwrap().unwrap();
    watek.join().unwrap();
    assert_eq!(odp.0, 200);
    assert_eq!(odp.1, Some(json!({"a": 1})));
    assert!(
        zapytaj_http_core("http://127.0.0.1:1/x", 0.2, &mut || Ok(()))
            .unwrap()
            .is_none()
    );
    assert!(zapytaj_http_core("ftp://x", 0.2, &mut || Ok(())).unwrap().is_none());
}

#[test]
fn istniejacy_wolne_miejsce_dysk_punkt() {
    let t = Temp::nowy();
    let brak = t.p().join("a").join("b").join("c");
    assert_eq!(istniejacy(&brak).unwrap(), t.p());
    assert!(wolne_miejsce(t.p()).unwrap() > 0);
    assert!(dysk(t.p()).is_ok());
    let punkt = punkt_dysku(t.p(), cfg!(windows)).unwrap();
    assert!(Path::new(&punkt).is_absolute());
    assert!(t.p().starts_with(&punkt));
    #[cfg(windows)]
    assert_eq!(Path::new(&punkt).parent(), None);
}

#[test]
fn woluminy_bez_ochrony_i_polecany() {
    let proc = "/dev/sda1 / ext4 rw,relatime 0 0\n/dev/sdb1 /media/ola\\040dane exfat rw,nosuid 0 0\n";
    let w = woluminy_linux(proc);
    assert_eq!(w.len(), 2);
    assert_eq!(w[1].punkt, "/media/ola dane");
    assert_eq!(bez_ucieczek("a\\040b\\011c\\134d"), "a b\tc\\d");
    let mount = "/dev/disk3s1 on / (apfs, local, journaled)\n/dev/disk4s1 on /Volumes/Dane (apfs, local, journaled, noowners)\n";
    let m = woluminy_macos(mount);
    assert_eq!(m.len(), 2);
    assert_eq!(m[1].punkt, "/Volumes/Dane");
    assert!(m[1].ma_opcje("noowners"));
    let ntfs = Wolumin::z_opcjami("C:\\", "C:\\", "NTFS", vec!["staly".to_owned(), "acl".to_owned()]);
    assert_eq!(bez_ochrony(&ntfs, "windows"), None);
    assert!(polecany(&ntfs, "windows", false));
    let exfat = Wolumin::z_opcjami("E:\\", "E:\\", "exFAT", vec!["staly".to_owned()]);
    assert!(bez_ochrony(&exfat, "windows").unwrap().contains("nie przechowuje"));
    assert!(!polecany(&exfat, "windows", false));
    let zewn = Wolumin::z_opcjami(
        "/dev/disk5s1",
        "/Volumes/Dane",
        "apfs",
        vec!["local".to_owned(), "noowners".to_owned()],
    );
    assert!(bez_ochrony(&zewn, "macos").unwrap().contains("noowners"));
    assert!(!polecany(&zewn, "macos", false));
    let ext4 = Wolumin::z_opcjami("/dev/sda1", "/mnt/d", "ext4", vec!["rw".to_owned()]);
    assert_eq!(bez_ochrony(&ext4, "linux"), None);
    assert!(polecany(&ext4, "linux", false));
    let vfat = Wolumin::z_opcjami("/dev/sda1", "/mnt/d", "vfat", vec!["rw".to_owned()]);
    assert!(bez_ochrony(&vfat, "linux").unwrap().contains("nie przechowuje"));
}

#[test]
fn woluminy_core_wolumin_posix_windows_dyski() {
    let t = Temp::nowy();
    let w = Wolumin::nowy("/dev/proba", t.p().to_string_lossy().into_owned(), "ext4");
    assert_eq!(wolumin_posix_indeks(t.p(), &[w]), Some(0));
    assert_eq!(wolumin_posix_indeks(t.p(), &[]), None);
    #[cfg(windows)]
    let skrypt = {
        let p = t.p().join("mount-atrapa.cmd");
        let tmp = t.p().join("mount-atrapa.cmd.tmp");
        fs::write(&tmp, "@echo /dev/x on / (apfs, local)\r\n").unwrap();
        fs::rename(&tmp, &p).unwrap();
        p
    };
    #[cfg(unix)]
    let skrypt = {
        use std::os::unix::fs::PermissionsExt;
        let p = t.p().join("mount-atrapa");
        let tmp = t.p().join("mount-atrapa.tmp");
        fs::write(&tmp, "#!/bin/sh\nprintf '/dev/x on / (apfs, local)\\n'\n").unwrap();
        fs::set_permissions(&tmp, fs::Permissions::from_mode(0o755)).unwrap();
        fs::rename(&tmp, &p).unwrap();
        p
    };
    let mut systemowy = |_n: &str| Ok(Some(skrypt.to_string_lossy().into_owned()));
    let env: HashMap<String, String> = std::env::vars().collect();
    let lista = woluminy_core(true, &mut systemowy, &mut || Ok(())).unwrap();
    assert_eq!(lista.len(), 1);
    assert_eq!(lista[0].typ, "apfs");
    #[cfg(unix)]
    assert!(
        !woluminy_core(MACOS, &mut |n| Ok(systemowy_core(n, WINDOWS, &env)), &mut || Ok(()))
            .unwrap()
            .is_empty()
    );
    let wolumin = wolumin_core(t.p(), WINDOWS, MACOS, &mut |n| Ok(systemowy_core(n, WINDOWS, &env))).unwrap();
    #[cfg(windows)]
    assert_eq!(wolumin.unwrap().typ, "NTFS");
    #[cfg(unix)]
    if let Some(w) = wolumin {
        assert!(w.urzadzenie.starts_with("/dev/") || w.typ == "zfs");
    }
    #[cfg(not(windows))]
    assert_eq!(wolumin_windows_core(t.p()), None);
    #[cfg(not(windows))]
    assert!(
        dyski_lokalne_core(true, false, "linux", t.p(), &mut |_n| Ok(None))
            .unwrap()
            .is_empty()
    );
}

#[test]
fn rozmiar_katalogu_i_usuwanie() {
    let t = Temp::nowy();
    let katalog = t.p().join("d");
    fs::create_dir_all(katalog.join("pod")).unwrap();
    fs::write(katalog.join("a"), b"12345").unwrap();
    fs::write(katalog.join("pod").join("b"), b"123").unwrap();
    assert_eq!(rozmiar_katalogu(&katalog, &mut HashSet::new(), false).unwrap(), 8);
    assert_eq!(
        rozmiar_katalogu(&t.p().join("nie-ma"), &mut HashSet::new(), false).unwrap(),
        0
    );
    {
        let link = katalog.join("link");
        fs::hard_link(katalog.join("a"), &link).unwrap();
        assert_eq!(
            rozmiar_katalogu(&katalog, &mut HashSet::new(), false).unwrap(),
            if WINDOWS { 13 } else { 8 }
        );
        assert_eq!(rozmiar_katalogu(&katalog, &mut HashSet::new(), true).unwrap(), 3);
        fs::remove_file(&link).unwrap();
    }
    let zostaw = t.p().join("zostaw");
    fs::create_dir_all(&zostaw).unwrap();
    fs::write(zostaw.join("a"), b"x").unwrap();
    fs::write(zostaw.join("b"), b"y").unwrap();
    let zostalo = usun_zawartosc(&zostaw, &mut |w| Ok(w.nazwa == "a")).unwrap();
    assert_eq!(zostalo, 1);
    assert!(zostaw.join("a").is_file());
    assert!(!zostaw.join("b").exists());
    usun_drzewo(&zostaw).unwrap();
    assert!(!zostaw.exists());
}

#[test]
fn env_plik_porty_klucz_i_dodatki() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.dane).unwrap();
    let plik = u.dane.join(".env");
    fs::write(&plik, "# komentarz\nA=\"x\"\nB='y'\nexport C=3\n").unwrap();
    let env = czytaj_env(&plik).unwrap();
    assert_eq!(env.get("A"), Some(&json!("x")));
    assert_eq!(env.get("B"), Some(&json!("y")));
    assert_eq!(czytaj_env_map(&plik).unwrap()["C"], "3");
    let tekst = "# komentarz\nOPENROUTER_API_KEY=sk\nAPI_SERVER_PORT=1\nAPI_SERVER_PORT=2\n";
    assert_eq!(
        ustaw_w_env(tekst, "API_SERVER_PORT", "19161"),
        "# komentarz\nOPENROUTER_API_KEY=sk\nAPI_SERVER_PORT=19161\n"
    );
    assert_eq!(ustaw_w_env("", "A", "1"), "A=1\n");
    assert_eq!(ustaw_w_env("B=2", "A", "1"), "B=2\nA=1\n");
    assert!(port_poprawny("9119"));
    assert!(!port_poprawny("0"));
    assert!(!port_poprawny("abc"));
    let mut mapa = HashMap::new();
    mapa.insert("JARVO_PANEL_PORT".to_owned(), "9129".to_owned());
    assert_eq!(port_panelu_env(Some(&mapa)), 9129);
    assert_eq!(adres_panelu_env(Some(&mapa)), "http://127.0.0.1:9129/");
    assert_eq!(port_api(&u, Some(&HashMap::new())).unwrap(), 8642);
    fs::write(&plik, "API_SERVER_PORT=19000\n").unwrap();
    assert_eq!(port_api(&u, Some(&HashMap::new())).unwrap(), 19000);
    mapa.insert("JARVO_API_PORT".to_owned(), "19161".to_owned());
    assert_eq!(port_api(&u, Some(&mapa)).unwrap(), 19161);
    assert!(!klucz_api_dobry("krotki"));
    assert!(!klucz_api_dobry("changeme"));
    assert!(klucz_api_dobry(&"a".repeat(64)));
    assert_eq!(lista_dodatkow(" OCR; seo  ocr "), vec!["ocr", "seo"]);
}

#[test]
fn narzedzia_ustawienia_i_profil() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.stan).unwrap();
    let narz = json!({
        "z": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"url": "u", "sha256": "s", "rozmiar": 1}}},
        "uv": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"url": "u", "sha256": "s", "rozmiar": 1}}},
        "node": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"url": "u", "sha256": "s", "rozmiar": 1}}},
        "brak": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"brak": "nie"}}}
    });
    assert_eq!(
        narzedzia_instalacji(&narz, "linux-x64").unwrap(),
        vec!["uv", "node", "z"]
    );
    fs::write(
        u.stan.join("ustawienia.json"),
        json!({"JARVO_LEKKA": "1", "JARVO_PANEL_PORT": "9129", "JARVO_API_PORT": 19161}).to_string(),
    )
    .unwrap();
    let ust = ustawienia(&u).unwrap();
    assert!(ust.contains(&("JARVO_LEKKA".to_owned(), "1".to_owned())));
    assert!(ust.contains(&("JARVO_API_PORT".to_owned(), "19161".to_owned())));
    let mut env = HashMap::new();
    env.insert("JARVO_PANEL_PORT".to_owned(), "9999".to_owned());
    assert_eq!(wartosc_ustawienia(&u, Some(&env), "JARVO_PANEL_PORT").unwrap(), "9999");
    assert_eq!(wartosc_ustawienia(&u, Some(&env), "JARVO_API_PORT").unwrap(), "19161");
    assert!(jest_lekka(&u).unwrap());
    let app = t.p().join("app");
    assert!(!tesseract_w_kodzie(&app));
    fs::create_dir_all(app.join("vendor").join("pixi").join("tesseract")).unwrap();
    fs::write(
        app.join("vendor").join("pixi").join("tesseract").join("pixi.lock"),
        b"x",
    )
    .unwrap();
    assert!(tesseract_w_kodzie(&app));
}

#[test]
fn lekka_manifest_i_profil() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let app = t.p().join("app");
    fs::create_dir_all(app.join("vendor")).unwrap();
    let manifest = json!({
        "version": 1,
        "narzedzia": {"uv": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"url": "u", "sha256": "a", "rozmiar": 1, "format": "plik"}}}},
        "venvy": {"narzedzia": {"kiedy": "instalacja", "sha256": "b".repeat(64), "pobranie_mb": 1, "venv_mb": 2, "python": "python312"}},
        "modele": {"m": {"kiedy": "instalacja", "katalog": "m", "pliki": [{"rozmiar": 3}]}},
        "lekka": {"rdzen": {"narzedzia": ["uv"], "venvy": [], "modele": [], "kroki": [], "zrodla_skilli": []},
                   "dodatki": {"ocr": {"opis": "OCR", "narzedzia": [], "venvy": [], "modele": [], "kroki": [], "zrodla_skilli": ["skill-a"]}}}
    });
    fs::write(app.join("vendor").join("natywne.lock.json"), manifest.to_string()).unwrap();
    let czesci = json!({"narzedzia": ["uv"], "venvy": ["narzedzia"], "modele": ["m"], "kroki": []});
    assert_eq!(
        klucze_czesci(&app, "linux-x64", &czesci, &SwiatAtrapa::nowy(t.p())).unwrap(),
        vec!["uv", "venv-narzedzia", "model-m"]
    );
    let braki = braki_dodatkow(&u, &app, "linux-x64", None, &SwiatAtrapa::nowy(t.p())).unwrap();
    assert_eq!(braki, vec![("ocr".to_owned(), Vec::new())]);
    let mut env = HashMap::new();
    env.insert("JARVO_LEKKA".to_owned(), "1".to_owned());
    env.insert("JARVO_DODATKI".to_owned(), "ocr,nieznany".to_owned());
    let p = profil_instalacji(&u, &app, Some(&env), "linux-x64", &SwiatAtrapa::nowy(t.p())).unwrap();
    assert!(p.lekka);
    assert_eq!(p.dodatki, vec!["ocr"]);
    assert_eq!(p.nieznane, vec!["nieznany"]);
    assert!(p.dozwolone("narzedzia", "uv"));
    assert!(p.lekka);
    assert_eq!(
        p.ustawienia(),
        vec![
            ("JARVO_LEKKA".into(), "1".into()),
            ("JARVO_DODATKI".into(), "ocr".into())
        ]
    );
    assert!(!do_instalacji(&json!({"kiedy": "przy-uzyciu"})));
    assert!(do_instalacji(&json!({"kiedy": "instalacja"})));
    assert!(do_instalacji(&json!({})));
    assert_eq!(rozpakowane(&json!({"rozmiar": 64 * MB, "format": "tar.xz"})), 288 * MB);
    assert_eq!(
        rozpakowane(&json!({"rozmiar": 64 * MB, "format": "tar.xz", "rozpakowane": 570 * MB})),
        570 * MB
    );
}

#[test]
fn git_wersja_tekst_pliku() {
    let t = Temp::nowy();
    let app = t.p().join("app");
    fs::create_dir_all(&app).unwrap();
    fs::write(app.join(".jarvo-wersja"), b"fb7e3ffa0e77b125f7f24457f8316026bbb3a07b\n").unwrap();
    assert_eq!(wersja_aplikacji(&app).unwrap(), "fb7e3ffa0e77");
    let pusta = t.p().join("pusta");
    fs::create_dir_all(&pusta).unwrap();
    assert_eq!(wersja_aplikacji(&pusta).unwrap(), "dev");
    let git = t.p().join("repo");
    fs::create_dir_all(git.join(".git").join("refs").join("heads")).unwrap();
    fs::write(git.join(".git").join("HEAD"), b"ref: refs/heads/main\n").unwrap();
    fs::write(git.join(".git").join("refs").join("heads").join("main"), b"abc123\n").unwrap();
    assert_eq!(head_gita(&git).unwrap(), Some("abc123".into()));
    let plik = t.p().join("x");
    fs::write(&plik, "  treść \n").unwrap();
    assert_eq!(tekst_pliku(&plik).unwrap(), "treść");
    assert_eq!(tekst_pliku(&t.p().join("nie-ma")).unwrap(), "");
}

#[cfg(windows)]
#[test]
fn natywne_jarvo_cmd_przetrwa_podmiane_i_zwraca_kod() {
    const LAUNCHER: &str = "jarvo.cmd";
    let exe = std::env::current_exe().unwrap();
    // Dziecko: ten sam plik testowy wywołany przez launcher podmienia go na dłuższy i kończy się zadanym kodem.
    if let Ok(kod) = std::env::var("JARVO_TEST_CMD_KOD") {
        assert_eq!(
            fs::read(LAUNCHER).unwrap(),
            tresc_jarvo_bin_cmd(&exe, &[]).unwrap(),
            "launcher dziecka nie ma treści generatora dla tego exe"
        );
        let dluzsza = format!(
            "@echo off\r\nrem podmieniony launcher przez test (dluzszy)\r\n{}exit /b 123\r\n",
            "rem x\r\n".repeat(500)
        );
        jarvo_fundament::przenosne::zapisz_atomowo(Path::new(LAUNCHER), dluzsza.as_bytes(), None, 20).unwrap();
        std::process::exit(kod.parse().unwrap());
    }

    let tresc = tresc_jarvo_bin_cmd(&exe, &[]).unwrap();
    let t = Temp::nowy();
    let launcher = t.p().join(LAUNCHER);
    let wzgledny = format!(".\\{LAUNCHER}");
    let nazwa = "instalator_testy::natywne_jarvo_cmd_przetrwa_podmiane_i_zwraca_kod";
    for kod in [0, 1, 37] {
        fs::write(&launcher, &tresc).unwrap();
        let wynik = std::process::Command::new("cmd.exe")
            .args(["/d", "/c", wzgledny.as_str(), nazwa, "--exact"])
            .current_dir(t.p())
            .env("JARVO_TEST_CMD_KOD", kod.to_string())
            .output()
            .unwrap();
        assert_eq!(
            wynik.status.code(),
            Some(kod),
            "kod {kod}: stdout={} stderr={}",
            String::from_utf8_lossy(&wynik.stdout),
            String::from_utf8_lossy(&wynik.stderr)
        );
        assert!(
            fs::read(&launcher).unwrap().len() > tresc.len(),
            "launcher nie został podmieniony na dłuższy"
        );
    }
}

#[test]
fn polecenia_i_sciezki_startowe() {
    let exe = Path::new("/home/a/bin/jarvo");
    let korzen = vec!["--korzen".to_owned(), "/home/a/j".to_owned()];
    let cmd = tresc_jarvo_bin_cmd(exe, &korzen).unwrap();
    assert!(cmd.is_ascii());
    assert!(
        !cmd.iter()
            .enumerate()
            .any(|(i, b)| *b == b'\n' && (i == 0 || cmd[i - 1] != b'\r'))
    );
    // na Windows ścieżka programu wychodzi z odwrotnymi ukośnikami, a argumenty zostają dosłowne
    let wywolanie = format!("\"{}\" --korzen \"/home/a/j\" %*", tekst_sciezki(exe));
    assert!(String::from_utf8_lossy(&cmd).contains(&wywolanie));
    assert!(matches!(
        tresc_jarvo_bin_cmd(Path::new("/home/a/ż"), &korzen),
        Err(BladI::Instalator(_))
    ));
    let sh = tresc_jarvo_bin_sh(exe, &korzen);
    assert!(sh.starts_with("#!/bin/sh\n# "));
    assert!(sh.ends_with("exec /home/a/bin/jarvo --korzen /home/a/j \"$@\"\n"));
    assert_eq!(
        korzen_polecenia("exec '/home/a/py' '/x' --korzen '/home/a/j' \"$@\""),
        Some("/home/a/j".into())
    );
    assert_eq!(korzen_polecenia("bez korzenia"), None);
    let t = Temp::nowy();
    let dom = t.p();
    assert_eq!(plik_rc(dom, "/bin/zsh", false), dom.join(".zprofile"));
    assert_eq!(plik_rc(dom, "/bin/bash", false), dom.join(".profile"));
    fs::write(dom.join(".bash_profile"), b"").unwrap();
    assert_eq!(plik_rc(dom, "/bin/bash", false), dom.join(".bash_profile"));
    assert_eq!(plik_rc(dom, "/bin/bash", true), dom.join(".zprofile"));
    assert!(kiedy_dziala_path(false, false).contains("ponownym zalogowaniu"));
    assert_eq!(kiedy_dziala_path(false, true), "w nowym oknie Terminala");
    assert!(rada_autostartu(true, false, false).starts_with("Serwis uruchamiam bezpośrednio."));
    assert!(rada_autostartu(false, true, false).contains("Harmonogram zadań"));
    assert!(rada_autostartu(false, false, true).contains("launchctl"));
}

#[test]
fn katalog_aliasow_i_obca_instalacja() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let lad = t.p().join("lad");
    let aliasy = lad.join("Microsoft").join("WindowsApps");
    fs::create_dir_all(&aliasy).unwrap();
    let mut env = HashMap::new();
    env.insert("LOCALAPPDATA".into(), lad.to_string_lossy().into_owned());
    env.insert("PATH".into(), aliasy.to_string_lossy().into_owned());
    assert_eq!(katalog_aliasow(&env, true).unwrap(), Some(aliasy));
    assert_eq!(katalog_aliasow(&env, false).unwrap(), None);
    assert_eq!(katalog_aliasow(&HashMap::new(), true).unwrap(), None);
    let dom = t.p().join("dom");
    let mut s = SwiatAtrapa::nowy(&dom);
    s.windows = WINDOWS;
    fs::create_dir_all(dom.join(".local").join("bin")).unwrap();
    assert_eq!(obca_instalacja(&u, Some(dom.as_path()), true, &s).unwrap(), None);
    let plik = if WINDOWS {
        u.root.join("bin").join("jarvo.cmd")
    } else {
        dom.join(".local").join("bin").join("jarvo")
    };
    fs::create_dir_all(plik.parent().unwrap()).unwrap();
    fs::write(&plik, b"echo obce\n").unwrap();
    let opis = obca_instalacja(&u, Some(dom.as_path()), true, &s).unwrap().unwrap();
    assert!(opis.contains(if WINDOWS { "WSL" } else { "innej instalacji" }));
    if WINDOWS {
        assert_eq!(obca_instalacja(&u, Some(&dom), false, &s).unwrap(), Some(opis));
        fs::write(&plik, ZNACZNIK).unwrap();
    }
    assert_eq!(obca_instalacja(&u, Some(dom.as_path()), false, &s).unwrap(), None);
}

#[test]
fn gb_pasek_w_korzeniu_i_ten_sam_katalog() {
    assert_eq!(
        (gb(11.44 * GB as f64), gb(0.72 * GB as f64), gb(0.0)),
        ("11,4".to_owned(), "0,72".to_owned(), "0,00".to_owned())
    );
    assert_eq!(pasek(1, 4, 4), "[#---]  1/4");
    assert_eq!(pasek(4, 4, 4), "[####]  4/4");
    let t = Temp::nowy();
    assert!(w_korzeniu(&t.p().join("a").join("b"), t.p()).unwrap());
    let obok = t.p().parent().unwrap().join("inny-katalog");
    assert!(!w_korzeniu(&obok, t.p()).unwrap());
    assert!(ten_sam_katalog(t.p(), &t.p().join(".")).unwrap());
}

#[test]
fn ustaw_w_env_znacznik_i_aktywne_tury() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.dane).unwrap();
    assert_eq!(aktywne_tury(&u), 0);
    fs::write(
        u.dane.join("gateway_state.json"),
        json!({"gateway_state": "running", "active_agents": 2}).to_string(),
    )
    .unwrap();
    assert_eq!(aktywne_tury(&u), 2);
    fs::write(u.dane.join("gateway_state.json"), "{zly").unwrap();
    assert_eq!(aktywne_tury(&u), 0);
}

#[test]
fn czekaj_na_tury_publikacja() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.dane).unwrap();
    fs::write(
        u.dane.join("gateway_state.json"),
        json!({"gateway_state": "running", "active_agents": 1}).to_string(),
    )
    .unwrap();
    let mut log = Vec::new();
    let mut czasy = vec![0.0, 0.0, 100.0].into_iter();
    let n = czekaj_na_tury(
        &mut || Ok(1),
        &mut |t| {
            log.push(t.to_owned());
            Ok(())
        },
        60.0,
        &mut |_s| Ok(()),
        &mut || Ok(czasy.next().unwrap_or(100.0)),
        0,
        &mut || Ok(()),
    )
    .unwrap();
    assert_eq!(n, 1);
    assert!(log.iter().any(|l| l.contains("Restart bramy przerwie 1")));
}

use std::cell::{Cell, RefCell};

struct SwiatAtrapa {
    dom: PathBuf,
    windows: bool,
    env: Vec<(String, String)>,
    http: Option<(i64, Option<Value>)>,
    sluchacz: Option<(i64, String)>,
    tury: i64,
    zegar: Cell<f64>,
    nadzorca: RefCell<Option<Value>>,
    autostart_stan: Value,
    autostart_wynik: Value,
    autostart_blad: Option<String>,
    oznaczono: RefCell<Vec<String>>,
    wolne: i64,
    dysk: Value,
    dyski: Vec<PathBuf>,
    w_tle: RefCell<Vec<Vec<String>>>,
    /// Co dzieje się, gdy serwis dostaje polecenie końca; potem już nie działa.
    przy_stopie: RefCell<Option<Box<dyn FnOnce()>>>,
}

impl SwiatAtrapa {
    fn nowy(dom: &Path) -> Self {
        SwiatAtrapa {
            dom: dom.to_path_buf(),
            windows: false,
            env: vec![],
            http: None,
            sluchacz: None,
            tury: 0,
            zegar: Cell::new(0.0),
            nadzorca: RefCell::new(None),
            autostart_stan: json!({"wlaczony": false, "nasz": false, "mechanizm": null}),
            autostart_wynik: json!({"uruchomiony": false, "zmieniony": false, "mechanizm": "harmonogram"}),
            autostart_blad: None,
            oznaczono: RefCell::new(vec![]),
            wolne: 50 * GB,
            dysk: json!("C"),
            dyski: vec![],
            w_tle: RefCell::new(vec![]),
            przy_stopie: RefCell::new(None),
        }
    }
}

impl Swiat for SwiatAtrapa {
    fn dom(&self) -> Result<PathBuf, BladI> {
        Ok(self.dom.clone())
    }
    fn windows(&self) -> bool {
        self.windows
    }
    fn app_domyslne(&self) -> Result<PathBuf, BladI> {
        Ok(self.dom.clone())
    }
    fn python_wersja(&self) -> Result<String, BladI> {
        Ok("3.13.0".into())
    }
    fn binarka(&self) -> Result<PathBuf, BladI> {
        Ok(PathBuf::from("/opt/jarvo"))
    }
    fn env(&self) -> Result<Vec<(String, String)>, BladI> {
        Ok(self.env.clone())
    }
    fn czas_teraz(&self) -> f64 {
        self.zegar.get()
    }
    fn program(&self, _nazwa: &str) -> Result<Option<String>, BladI> {
        Ok(None)
    }
    fn uruchom_w_tle(&self, argv: &[String], _env: &[(String, String)], _log: &Path) -> Result<i64, BladI> {
        self.w_tle.borrow_mut().push(argv.to_vec());
        Ok(42)
    }
    fn zapytaj_http(
        &self,
        _url: &str,
        _czas: f64,
        _przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, Option<Value>)>, BladI> {
        Ok(self.http.clone())
    }
    fn sluchacz_ot(
        &self,
        _port: i64,
        _przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<(i64, String)>, BladI> {
        Ok(self.sluchacz.clone())
    }
    fn wolne_miejsce_ot(&self, _p: &Path) -> Result<i64, BladI> {
        Ok(self.wolne)
    }
    fn dysk_ot(&self, _p: &Path) -> Result<Value, BladI> {
        Ok(self.dysk.clone())
    }
    fn wolumin_ot(&self, _p: &Path) -> Result<Option<Wolumin>, BladI> {
        Ok(None)
    }
    fn dyski_ot(&self) -> Result<Vec<PathBuf>, BladI> {
        Ok(self.dyski.clone())
    }
    fn czekaj_ot(&self, s: f64) -> Result<(), BladI> {
        self.zegar.set(self.zegar.get() + s);
        Ok(())
    }
    fn zegar_ot(&self) -> Result<f64, BladI> {
        Ok(self.zegar.get())
    }
    fn aktywne_tury(&self, _u: &Uklad) -> Result<i64, BladI> {
        Ok(self.tury)
    }
    fn slad(&self, blad: &BladI) -> String {
        format!("Traceback (most recent call last):\n  {}\n", blad.tekst())
    }
    fn nadzorca_status(&self, _u: &Uklad) -> Result<Value, BladI> {
        match self.nadzorca.borrow().as_ref().cloned() {
            Some(v) => Ok(v),
            None => Err(BladI::Rdzen(Blad::komunikat(
                Rodzaj::NadzorcaNieDziala,
                "nadzorca nie działa",
            ))),
        }
    }
    fn nadzorca_czas_zatrzymania(&self) -> Result<f64, BladI> {
        Ok(0.0)
    }
    fn nadzorca_oznacz(&self, _u: &Uklad, powod: &str) -> Result<(), BladI> {
        self.oznaczono.borrow_mut().push(powod.to_owned());
        Ok(())
    }
    fn nadzorca_zdejmij(&self, _u: &Uklad) -> Result<(), BladI> {
        Ok(())
    }
    fn nadzorca_stan_z_pliku(&self, _u: &Uklad) -> Result<Value, BladI> {
        Ok(json!({"dziala": false}))
    }
    fn nadzorca_stop(&self, _u: &Uklad, _czekaj: f64, _powod: &str) -> Result<(), BladI> {
        if let Some(f) = self.przy_stopie.borrow_mut().take() {
            f();
            *self.nadzorca.borrow_mut() = None;
        }
        Ok(())
    }
    fn nadzorca_restart(&self, _u: &Uklad, _nazwa: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn autostart_stan(&self, _u: &Uklad) -> Result<Value, BladI> {
        Ok(self.autostart_stan.clone())
    }
    fn autostart_wlacz(
        &self,
        _u: &Uklad,
        _argv: &[String],
        _start: bool,
        _uzyj_log: bool,
        _env: &[(String, String)],
    ) -> Result<WynikAutostartu, BladI> {
        if let Some(t) = &self.autostart_blad {
            Ok(WynikAutostartu::Blad(t.clone()))
        } else {
            Ok(WynikAutostartu::Wynik(self.autostart_wynik.clone()))
        }
    }
    fn autostart_wylacz(&self, _u: &Uklad, _env: &[(String, String)]) -> Result<(), BladI> {
        Ok(())
    }
    fn venvy_zainstaluj(
        &self,
        _u: &Uklad,
        _app: &Path,
        _nazwa: &str,
        _wpis: &Value,
        _uv: &Path,
        _python: &Path,
    ) -> Result<(Value, bool), BladI> {
        Ok((json!({}), false))
    }
    fn venvy_sprzatnij_cache(&self, _u: &Uklad, _uv: &Path) -> Result<bool, BladI> {
        Ok(false)
    }
    fn venvy_katalog(&self, u: &Uklad, nazwa: &str, wpis: &Value) -> Result<PathBuf, BladI> {
        let sha = wpis.get("sha256").map(tekst_pythona).unwrap_or_default();
        Ok(u.program
            .join("venvs")
            .join(format!("{nazwa}-{}", &sha[..sha.len().min(12)])))
    }
    fn venvy_zainstalowany(&self, _kat: &Path, _wpis: &Value) -> Result<bool, BladI> {
        Ok(false)
    }
    fn venvy_miejsce(&self, _wpis: &Value, _platforma: &str) -> Result<(i64, i64), BladI> {
        Ok((0, 0))
    }
    fn modele_zainstaluj(&self, _nazwa: &str, _wpis: &Value, _katalog: &Path) -> Result<(Value, bool), BladI> {
        Ok((json!({}), false))
    }
    fn modele_katalog(&self, katalog_modeli: &Path, wpis: &Value) -> Result<PathBuf, BladI> {
        Ok(katalog_modeli.join(wpis.get("katalog").map(tekst_pythona).unwrap_or_default()))
    }
    fn modele_gotowy(&self, _kat: &Path, _wpis: &Value) -> Result<bool, BladI> {
        Ok(false)
    }
    fn tesseract_zainstaluj(
        &self,
        _u: &Uklad,
        _app: &Path,
        _pixi: &Path,
        _env: &Value,
        _platforma: &str,
        _modele: &Path,
    ) -> Result<(Value, bool), BladI> {
        Ok((json!({}), false))
    }
    fn tesseract_sprawdz(&self, _tess: &Path, _tessdata: &Path) -> Result<(bool, String), BladI> {
        Ok((true, String::new()))
    }
    fn tesseract_sprzatnij_cache(&self, _u: &Uklad) -> Result<bool, BladI> {
        Ok(false)
    }
    fn bin_floty_przygotuj(
        &self,
        _u: &Uklad,
        _venv_python: &Path,
        _uv: Option<&Path>,
        _tesseract: Option<&Path>,
    ) -> Result<Vec<String>, BladI> {
        Ok(vec![])
    }
    fn flota_zainstaluj(&self, _u: &Uklad, _env: &Value, _bez_zrodel: &[String]) -> Result<Value, BladI> {
        Ok(json!({"agenci": [], "zmiany": [], "ostrzezenia": []}))
    }
    fn flota_uslugi_do_restartu(&self, _wynik: &Value) -> Result<Vec<String>, BladI> {
        Ok(vec![])
    }
    fn flota_potwierdz_restart_panelu(&self, _u: &Uklad, _odcisk: &str) -> Result<(), BladI> {
        Ok(())
    }
    fn hermes_zainstaluj(&self, _u: &Uklad, _pin: &Value, _git: &Path, _python: &Path) -> Result<PathBuf, BladI> {
        Ok(self.dom.join("hermes"))
    }
    fn hermes_web_dist(&self, _u: &Uklad, checkout: &Path) -> Result<PathBuf, BladI> {
        Ok(checkout.join("web_dist"))
    }
    fn hermes_konfiguracja(&self, _u: &Uklad, _checkout: &Path, _env: &Value) -> Result<(), BladI> {
        Ok(())
    }
    fn hermes_znacznik_web(&self) -> Result<String, BladI> {
        Ok(".jarvo-web-dist.json".into())
    }
    fn hermes_katalog_checkoutu(&self, u: &Uklad, commit: &str) -> Result<PathBuf, BladI> {
        Ok(u.program.join("hermes").join(&commit[..commit.len().min(12)]))
    }
    fn pobieracz_katalog_wersji(&self, wersja: &str) -> Result<String, BladI> {
        Ok(wersja.split('+').next().unwrap_or("").to_owned())
    }
    fn pobieracz_zainstaluj(
        &self,
        nazwa: &str,
        wersja: &str,
        _wpis: &Value,
        katalog_narzedzi: &Path,
        _pobrane: &Path,
    ) -> Result<PathBuf, BladI> {
        Ok(katalog_narzedzi
            .join(nazwa)
            .join(wersja.split('+').next().unwrap_or("")))
    }
    fn zmiany_zapisz_plik(
        &self,
        _u: &Uklad,
        _sciezka: &Path,
        _tresc: &[u8],
        _tryb: Option<u32>,
    ) -> Result<bool, BladI> {
        Ok(true)
    }
    fn zmiany_dodaj_do_path(&self, _u: &Uklad, _katalog: &Path) -> Result<bool, BladI> {
        Ok(false)
    }
    fn zmiany_dodaj_blok_rc(&self, _u: &Uklad, _rc: &Path, _tresc: &str) -> Result<bool, BladI> {
        Ok(false)
    }
    fn zmiany_katalog_przed_zmiana(&self, _u: &Uklad, _cel: &Path, _dozwolone: &[String]) -> Result<(), BladI> {
        Ok(())
    }
    fn przy_uzyciu_zamek(&self) -> Result<String, BladI> {
        Ok("przy-uzyciu.lock".into())
    }
    fn cli_bootstrap(&self) -> Result<String, BladI> {
        Ok("https://example.test/bootstrap".into())
    }
    fn node_floty(&self, _app: &Path) -> Result<Option<Box<dyn NodeFloty>>, BladI> {
        Ok(None)
    }
    fn manimgx_zainstaluj(&self, _app: &Path, _bin_floty: &Path, _python: &Path) -> Result<Vec<String>, BladI> {
        Ok(vec![])
    }
}

fn app_z_manifestem(t: &Temp, manifest: &Value) -> PathBuf {
    let app = t.p().join("app");
    fs::create_dir_all(app.join("vendor")).unwrap();
    fs::write(app.join("vendor").join("natywne.lock.json"), manifest.to_string()).unwrap();
    app
}

fn manifest_min() -> Value {
    json!({
        "version": 1,
        "narzedzia": {
            "uv": {"wersja": "1", "kiedy": "instalacja", "pliki": {"linux-x64": {"url": "u", "sha256": "a", "rozmiar": 100, "format": "plik"}}}
        },
        "venvy": {"narzedzia": {"kiedy": "instalacja", "sha256": "b".repeat(64), "pobranie_mb": 10, "venv_mb": 20, "python": "python312"}},
        "modele": {"m": {"kiedy": "instalacja", "katalog": "m", "pliki": [{"rozmiar": 1000}]}},
        "hermes": {"commit": "abcdef0123456789"}
    })
}

#[test]
fn panel_obcy_port_i_czekanie() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.dane).unwrap();
    let mut s = SwiatAtrapa::nowy(t.p());
    s.env.push(("JARVO_PANEL_PORT".into(), "19199".into()));
    s.http = Some((
        200,
        Some(json!({"version": "0.21.5", "hermes_home": u.dane.to_string_lossy()})),
    ));
    assert_eq!(
        stan_panelu(&u, &s, &mut || Ok(())).unwrap(),
        ("nasz".into(), String::new())
    );
    s.http = None;
    assert_eq!(
        stan_panelu(&u, &s, &mut || Ok(())).unwrap(),
        ("brak".into(), "brak odpowiedzi".into())
    );
    s.http = Some((500, None));
    assert_eq!(
        stan_panelu(&u, &s, &mut || Ok(())).unwrap(),
        ("brak".into(), "HTTP 500".into())
    );
    s.http = Some((200, Some(json!({"status": "ok"}))));
    let (stan, opis) = stan_panelu(&u, &s, &mut || Ok(())).unwrap();
    assert_eq!(stan, "obcy");
    assert!(opis.contains("program, który nie odpowiada"));
    s.sluchacz = Some((7, "prog".into()));
    assert!(
        opis_obcego_portu(19199, "opis", &s, &mut || Ok(()))
            .unwrap()
            .contains("prog (PID 7)")
    );
    s.sluchacz = None;
    assert!(
        opis_obcego_portu(19199, "opis", &s, &mut || Ok(()))
            .unwrap()
            .contains("inny program")
    );
    s.http = Some((
        200,
        Some(json!({"version": "1", "hermes_home": u.dane.to_string_lossy()})),
    ));
    let adres = czekaj_na_panel(&u, &s, &mut |_t| Ok(()), 5.0, &mut || Ok(())).unwrap();
    assert_eq!(adres, "http://127.0.0.1:19199/");
    s.http = None;
    s.zegar.set(0.0);
    let blad = czekaj_na_panel(&u, &s, &mut |_t| Ok(()), 180.0, &mut || Ok(())).unwrap_err();
    assert!(blad.tekst().contains("serwis Jarva nie działa"));

    fs::create_dir_all(&u.stan).unwrap();
    // panel, który padł raz, dostaje cały limit; ten, który pada w kółko, kończy czekanie od razu
    let panel = |bledy: i64| {
        let powod = "kod 127 po 0 s działania; ponowienie za 40 s";
        Some(json!({"uslugi": {"panel": {"stan": "ponowienie", "bledy_z_rzedu": bledy, "powod": powod}}}))
    };
    *s.nadzorca.borrow_mut() = panel(1);
    s.zegar.set(0.0);
    let blad = czekaj_na_panel(&u, &s, &mut |_t| Ok(()), 180.0, &mut || Ok(())).unwrap_err();
    assert!(blad.tekst().contains("nie odpowiada po 180 s"));
    *s.nadzorca.borrow_mut() = panel(4);
    s.zegar.set(0.0);
    let blad = czekaj_na_panel(&u, &s, &mut |_t| Ok(()), 180.0, &mut || Ok(())).unwrap_err();
    assert!(blad.tekst().contains("panel nie wstaje (4 razy z rzędu: kod 127"));
    assert!(s.zegar.get() < 10.0);
}

#[test]
fn znacznik_serwisu_i_uruchom_serwis() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.stan).unwrap();
    fs::create_dir_all(u.logi.clone()).unwrap();
    let mut s = SwiatAtrapa::nowy(t.p());
    assert!(zatrzymanie(&u).is_none());
    oznacz_zatrzymanie(&u, &s, "powod").unwrap();
    assert_eq!(*s.oznaczono.borrow(), vec!["powod".to_owned()]);
    assert!(!zatrzymaj_serwis(&u, &s, "", None, &mut || Ok(())).unwrap());
    *s.nadzorca.borrow_mut() = Some(json!({"uslugi": {}}));
    s.zegar.set(0.0);
    let blad = zatrzymaj_serwis(&u, &s, "stop", Some(0.0), &mut || Ok(())).unwrap_err();
    assert!(blad.tekst().contains("nie zatrzymał się"));
    *s.nadzorca.borrow_mut() = None;
    let opis = uruchom_serwis(&u, &s, &mut |_t| Ok(()), Some(false), &mut || Ok(())).unwrap();
    assert_eq!(opis, "w tle (PID 42)");
    assert_eq!(s.w_tle.borrow().len(), 1);
    *s.nadzorca.borrow_mut() = Some(json!({"uslugi": {}}));
    s.autostart_stan = json!({"wlaczony": true, "nasz": true, "mechanizm": "harmonogram"});
    s.autostart_wynik = json!({"uruchomiony": true, "zmieniony": false, "mechanizm": "harmonogram", "uwagi": []});
    let opis = uruchom_serwis_autostart(&u, &s);
    assert_eq!(opis, "przez autostart");
}

fn uruchom_serwis_autostart(u: &Uklad, s: &SwiatAtrapa) -> String {
    uruchom_serwis(u, s, &mut |_t| Ok(()), None, &mut || Ok(())).unwrap()
}

#[test]
fn stan_serwisu_i_autostartu_oraz_usluga() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let s = SwiatAtrapa::nowy(t.p());
    assert_eq!(
        stan_serwisu(&u, &s).unwrap(),
        (None, "Jarvo nie jest zainstalowane w tym katalogu".to_owned())
    );
    fs::create_dir_all(&u.stan).unwrap();
    assert_eq!(stan_serwisu(&u, &s).unwrap(), (None, "nadzorca nie działa".to_owned()));
    let auto = stan_autostartu(&u, &s).unwrap();
    assert_eq!(auto, json!({"wlaczony": false, "nasz": false, "mechanizm": null}));
    let st = json!({"uslugi": {"brama": {"stan": "dziala", "pid": 101}}});
    assert_eq!(usluga_nadzorcy(Some(&st), "brama")["pid"], json!(101));
    assert_eq!(usluga_nadzorcy(Some(&st), "panel"), json!({}));
    assert_eq!(usluga_nadzorcy(None, "brama"), json!({}));
}

#[test]
fn miejsce_bilans_inne_dyski_i_komunikaty() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let app = app_z_manifestem(&t, &manifest_min());
    let mut s = SwiatAtrapa::nowy(&app);
    s.env.push(("JARVO_PANEL_PORT".into(), "19199".into()));
    let wynik = sprawdz_miejsce(&u, &s, &mut || Ok(())).unwrap();
    assert_eq!(wynik["stan"], json!("ok"));
    assert!(wynik["opis"].as_str().unwrap().contains("instalacja potrzebuje"));
    let potrzeby = potrzebne_miejsce(&u, &app, "linux-x64", false, None, true, &s).unwrap();
    assert!(potrzeby.iter().any(|p| p.opis.starts_with("archiwa narzędzi")));
    assert!(potrzeby.iter().any(|p| p.opis == "venvy (1)"));
    assert!(potrzeby.iter().any(|p| p.opis == "modele (1)"));
    let b = bilans_dyskow(&u, &[Potrzeba::nowa("program", u.program.clone(), 2 * GB, GB)], &s).unwrap();
    assert_eq!(b[0].potrzeba, ((2 * GB) as f64 * 1.1) as i64 + ZAPAS_MB * MB);
    assert_eq!(b[0].zostaje, GB);
    assert_eq!(b[0].wolne, Some(50 * GB));
    let kandydat = t.p().join("kandydat");
    fs::create_dir_all(&kandydat).unwrap();
    s.dyski = vec![kandydat.clone()];
    s.dysk = json!("C");
    assert!(inne_dyski(&u, GB, &s, None).unwrap().is_empty());
    s.dysk = json!("D");
    let inne = inne_dyski(&u, GB, &s, Some(&[json!("C")])).unwrap();
    assert_eq!(inne.len(), 1);
    assert_eq!(inne[0].punkt, kandydat.to_string_lossy());
    assert_eq!(
        polecenie_instalacji("/mnt/dane/jarvo", false, &s).unwrap(),
        "curl -fsSL https://example.test/bootstrap/install.sh | JARVO_ROOT=/mnt/dane/jarvo bash"
    );
    assert_eq!(
        polecenie_instalacji("D:\\Jarvo", true, &s).unwrap(),
        "$env:JARVO_ROOT = 'D:\\Jarvo'; irm https://example.test/bootstrap/install.ps1 | iex"
    );
    assert!(
        polecenie_instalacji("D:\\O'Brien\\Jarvo", true, &s)
            .unwrap()
            .contains("D:\\O''Brien\\Jarvo")
    );
    let brak = vec![BilansDysk {
        dysk: json!("C"),
        punkt: "C:\\".into(),
        potrzeba: 10 * GB,
        zostaje: GB,
        wolne: Some(GB),
    }];
    let tekst = komunikat_braku_miejsca(&u, &app, "linux-x64", &brak, &s, true).unwrap();
    assert!(tekst.contains("Niczego nie zainstalowałem"));
    assert!(tekst.contains("JARVO_ROOT"));
    fs::create_dir_all(&u.program).unwrap();
    fs::write(u.program.join("current.json"), b"{}").unwrap();
    let tekst2 = komunikat_braku_miejsca(&u, &app, "linux-x64", &brak, &s, true).unwrap();
    assert!(tekst2.contains("Działająca wersja zostaje bez zmian"));
    let w = Wolumin::z_opcjami("/dev/sdb1", "/media/ola/USB", "exfat", vec!["rw".to_owned()]);
    let powod = bez_ochrony(&w, "linux").unwrap();
    let tekst = komunikat_dysku_bez_ochrony(&u, &app, "linux-x64", &w, &powod, &s).unwrap();
    assert!(tekst.contains("Niczego nie zainstalowałem"));
    assert!(tekst.contains("exfat"));
    s.dyski.clear();
    let g = gdzie_indziej(&u, &app, "linux-x64", &[json!("C")], &s, "C:\\", "zwolnij, ", true).unwrap();
    assert!(g.contains("zwolnij"));
}

#[test]
fn sciezki_ukladu_i_polecenia_jarva() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let wzgledny = Uklad::z_pol([
        PathBuf::from("j"),
        PathBuf::from("j/program"),
        PathBuf::from("j/dane"),
        PathBuf::from("j/stan"),
        PathBuf::from("j/logi"),
        PathBuf::from("j/cache"),
        PathBuf::from("j/build"),
    ]);
    let b = bezwzgledny(&wzgledny).unwrap();
    assert!(b.root.is_absolute());
    let domyslny = jarvo_fundament::sciezki::uklad(&jarvo_fundament::otoczenie::Proces).unwrap();
    let mut u2 = uklad(&t);
    u2.root = domyslny.root.clone();
    let mut env = HashMap::new();
    env.insert("HOME".to_owned(), "/x".to_owned());
    assert!(korzen_domyslny(&u2, Some(&env)).unwrap());
    assert!(!korzen_domyslny(&u, Some(&env)).unwrap());
    let s = SwiatAtrapa::nowy(&t.p().join("ktos"));
    assert!(korzen_nieosobny(&u, &s).unwrap().is_none());
    let domowy = t.p().join("dom");
    fs::create_dir_all(&domowy).unwrap();
    fs::write(domowy.join("wakacje.jpg"), b"x").unwrap();
    let mut u_dom = uklad(&t);
    u_dom.root = domowy.clone();
    let powod = korzen_nieosobny(&u_dom, &s).unwrap().unwrap();
    assert!(powod.contains("wakacje.jpg"));
    fs::create_dir_all(domowy.join("program")).unwrap();
    fs::remove_file(domowy.join("wakacje.jpg")).unwrap();
    assert!(korzen_nieosobny(&u_dom, &s).unwrap().is_none());
    let korzen = argumenty_korzenia(&u, Some(&env)).unwrap();
    assert_eq!(
        korzen,
        vec!["--korzen".to_owned(), u.root.to_string_lossy().into_owned()]
    );
    let app = t.p().join("app");
    fs::create_dir_all(app.join("jarvo")).unwrap();
    fs::write(app.join("jarvo").join("start.py"), b"").unwrap();
    fs::create_dir_all(&u.program).unwrap();
    fs::write(
        u.program.join("current.json"),
        json!({"app": app.to_string_lossy()}).to_string(),
    )
    .unwrap();
    let mut s2 = SwiatAtrapa::nowy(&app);
    s2.dom = app.clone();
    assert_eq!(katalog_aplikacji_z(&u, &s2).unwrap(), app);
    assert_eq!(
        polecenie_jarva(&u, &["serwis".into()], Some(&env), &s2).unwrap(),
        [
            &tekst_sciezki(Path::new("/opt/jarvo")),
            "--korzen",
            &u.root.to_string_lossy(),
            "serwis"
        ]
    );
}

#[test]
fn przytnij_log_i_sprzatanie_pobranych() {
    let t = Temp::nowy();
    let u = uklad(&t);
    fs::create_dir_all(&u.stan).unwrap();
    fs::create_dir_all(u.cache.join("pobrane")).unwrap();
    fs::create_dir_all(&u.logi).unwrap();
    let log = u.logi.join("serwis-start.log");
    fs::write(&log, vec![b'a'; 100]).unwrap();
    przytnij_log(&log, 10);
    assert!(!log.exists());
    assert!(u.logi.join("serwis-start.log.1").is_file());
    let nasz = "a".repeat(16);
    fs::write(u.cache.join("pobrane").join(format!("{nasz}-x.zip")), b"x").unwrap();
    fs::write(u.cache.join("pobrane").join("swiezy.bin"), b"y").unwrap();
    let s = SwiatAtrapa::nowy(t.p());
    let mut logi = Vec::new();
    let ok = sprzatnij_pobrane(
        &u,
        &HashSet::from([nasz.clone()]),
        &mut |t| {
            logi.push(t.to_owned());
            Ok(())
        },
        Some(1000.0),
        &s,
        &mut || Ok(()),
    )
    .unwrap();
    assert!(ok);
    assert!(!u.cache.join("pobrane").join(format!("{nasz}-x.zip")).exists());
    assert!(u.cache.join("pobrane").join("swiezy.bin").exists());
    let zajete = zajete_miejsce(&u).unwrap();
    assert!(zajete.iter().any(|(k, _)| k == "cache"));
    let opis = opis_zajetego(&[("program".into(), 4 * GB), ("dane".into(), 300 * MB)]);
    assert!(opis.contains("program"));
    fs::create_dir_all(&u.program).unwrap();
    fs::write(u.program.join("current.json"), b"{}").unwrap();
    let st = sprawdz_miejsce(&u, &s, &mut || Ok(())).unwrap();
    assert!(st["opis"].as_str().unwrap().contains("Jarvo zajmuje"));
    assert!(!logi.is_empty());
}

#[test]
fn stan_instalatora_katalogi_i_kroki() {
    let t = Temp::nowy();
    let u = uklad(&t);
    let app = app_z_manifestem(&t, &manifest_min());
    let s = SwiatAtrapa::nowy(&app);
    let mut st = Stan::nowy(u.clone(), &app, false, false, false, false, Some("linux-x64".into())).unwrap();
    st.katalogi().unwrap();
    assert!(u.root.is_dir() && u.dane.is_dir() && u.stan.is_dir());
    let mut log = Vec::new();
    st.uruchom(
        &s,
        &mut |t| {
            log.push(t.to_owned());
            Ok(())
        },
        &mut || Ok(()),
    )
    .unwrap();
    let kroki: Vec<&str> = log
        .iter()
        .filter(|l| l.starts_with('['))
        .filter_map(|l| l.rsplit("  ").next())
        .collect();
    assert!(
        kroki.starts_with(&["Sprawdzenie komputera", "Katalogi", "uv"]),
        "{log:?}"
    );
    let p = st.polecenia(&s).unwrap();
    assert!(p.starts_with("Polecenia: jarvo panel"));
    assert!(p.contains(", jarvo chat --profil default (") && !p.contains("E4"));
    let pusty = t.p().join("pusty");
    fs::create_dir_all(&pusty).unwrap();
    let mut st2 = Stan::nowy(u.clone(), &pusty, false, false, false, false, Some("linux-x64".into())).unwrap();
    let mut log = Vec::new();
    let kod = st2
        .uruchom(
            &s,
            &mut |t| {
                log.push(t.to_owned());
                Ok(())
            },
            &mut || Ok(()),
        )
        .unwrap();
    assert_eq!(kod, 1);
    assert!(log.iter().any(|l| l.contains("manifest narzędzi")));
}

#[cfg(unix)]
#[test]
fn uruchom_captured_utf8_nowe_linie_i_drzewo() {
    let argv: Vec<String> = ["sh", "-c", "printf 'a\\r\\nb\\n'; printf '\\377' >&2"]
        .into_iter()
        .map(String::from)
        .collect();
    let w = uruchom_polecenie(&argv, 5.0, &mut || Ok(())).unwrap();
    assert_eq!(w.kod, 0);
    assert_eq!(w.stdout, "a\nb\n");
    assert_eq!(w.stderr, "\u{fffd}");
    let drzewo: Vec<String> = ["sh", "-c", "sleep 30 & wait"].into_iter().map(String::from).collect();
    let start = std::time::Instant::now();
    let blad = uruchom_polecenie(&drzewo, 0.1, &mut || Ok(())).unwrap_err();
    assert!(matches!(blad, BladI::TimeoutProcesu { .. }));
    assert!(start.elapsed() < std::time::Duration::from_secs(4));
}

#[test]
fn zapytaj_http_401_redirect_i_gzip() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    listener.set_nonblocking(true).unwrap();
    let port = listener.local_addr().unwrap().port();
    let watek = thread::spawn(move || {
        let start = std::time::Instant::now();
        let mut ile = 0;
        while ile < 4 && start.elapsed() < std::time::Duration::from_secs(5) {
            let (mut s, _) = match listener.accept() {
                Ok(w) => w,
                Err(e) if e.kind() == io::ErrorKind::WouldBlock => {
                    thread::sleep(std::time::Duration::from_millis(5));
                    continue;
                }
                Err(_) => break,
            };
            s.set_nonblocking(false).unwrap();
            let mut buf = [0u8; 2048];
            let n = s.read(&mut buf).unwrap();
            let zadanie = String::from_utf8_lossy(&buf[..n]);
            let sciezka = zadanie
                .lines()
                .next()
                .and_then(|l| l.split_whitespace().nth(1))
                .unwrap_or("");
            let odp = match sciezka {
                "/401" => {
                    let cialo = br#"{"jarvo":"panel-siec"}"#;
                    let mut o = format!(
                        "HTTP/1.1 401 Unauthorized\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        cialo.len()
                    )
                    .into_bytes();
                    o.extend_from_slice(cialo);
                    o
                }
                "/redir" => {
                    b"HTTP/1.1 302 Found\r\nLocation: /ok\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec()
                }
                "/ok" => {
                    let cialo = br#"{"ok":true}"#;
                    let mut o = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        cialo.len()
                    )
                    .into_bytes();
                    o.extend_from_slice(cialo);
                    o
                }
                "/gzip" => {
                    let cialo = b"\x1f\x8b\x08\x00\x00\x00\x00\x00\x00\x03\xab\x56\xaa\xca\x2c\x50\xb2\x2a\x29\x2a\x4d\xad\x05\x00\x03\x7c\xa5\x19\x0c\x00\x00\x00";
                    let mut o = format!(
                        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Encoding: gzip\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                        cialo.len()
                    )
                    .into_bytes();
                    o.extend_from_slice(cialo);
                    o
                }
                _ => b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n".to_vec(),
            };
            s.write_all(&odp).unwrap();
            ile += 1;
        }
    });
    let bazowy = format!("http://127.0.0.1:{port}");
    let (kod, tresc) = zapytaj_http_core(&format!("{bazowy}/401"), 2.0, &mut || Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(kod, 401);
    assert_eq!(tresc, Some(json!({"jarvo": "panel-siec"})));
    let (kod, tresc) = zapytaj_http_core(&format!("{bazowy}/redir"), 2.0, &mut || Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(kod, 200);
    assert_eq!(tresc, Some(json!({"ok": true})));
    let (kod, tresc) = zapytaj_http_core(&format!("{bazowy}/gzip"), 2.0, &mut || Ok(()))
        .unwrap()
        .unwrap();
    assert_eq!(kod, 200);
    assert_eq!(tresc, None);
    watek.join().unwrap();
}

#[test]
fn zapytaj_http_nie_http_i_przerwanie() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let watek = thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        let _ = s.write_all(b"to nie jest HTTP\r\n");
    });
    let url = format!("http://127.0.0.1:{port}/");
    let odp = zapytaj_http_core(&url, 2.0, &mut || Ok(())).unwrap().unwrap();
    assert_eq!(odp.0, 0);
    assert_eq!(odp.1, None);
    watek.join().unwrap();

    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();
    let watek = thread::spawn(move || {
        let (mut s, _) = listener.accept().unwrap();
        let mut buf = [0u8; 1024];
        let _ = s.read(&mut buf);
        thread::sleep(std::time::Duration::from_millis(400));
        drop(s);
    });
    let url = format!("http://127.0.0.1:{port}/");
    let start = std::time::Instant::now();
    let mut wywolania = 0;
    let blad = zapytaj_http_core(&url, 2.0, &mut || {
        wywolania += 1;
        if wywolania >= 8 {
            Err(io::Error::from(io::ErrorKind::Interrupted))
        } else {
            Ok(())
        }
    })
    .unwrap_err();
    assert!(blad.jest_przerwaniem());
    assert!(start.elapsed() < std::time::Duration::from_secs(4));
    watek.join().unwrap();
}

#[test]
fn program_narzedzia_znajduje_plik_bez_bitu_wykonywalnego() {
    let t = Temp::nowy();
    let katalog = t.p().join("bin");
    fs::create_dir_all(&katalog).unwrap();
    let nazwa = if WINDOWS { "git.exe" } else { "git" };
    let program = katalog.join(nazwa);
    fs::write(&program, b"").unwrap();
    let u = uklad(&t);
    let app = app_z_manifestem(&t, &manifest_min());
    let mut st = Stan::nowy(u, &app, false, false, false, false, Some("linux-x64".into())).unwrap();
    st.narz = json!({"git": {"bin": [katalog.to_string_lossy()]}});
    assert_eq!(st.program_narzedzia("git", "git", WINDOWS).unwrap(), Some(program));
}

#[cfg(target_os = "linux")]
#[test]
fn nowa_karta_przed_przelaczeniem_zostawia_wykonawce_i_serwis_starej_wersji() {
    use crate::ekran::Jezyk;
    use crate::wykonawcy::proba;

    let t = Temp::nowy();
    let u = uklad(&t);
    for k in [&u.program, &u.dane, &u.stan] {
        fs::create_dir_all(k).unwrap();
    }
    fs::write(u.program.join("current.json"), r#"{"wersja": "stara"}"#).unwrap();
    fs::write(u.stan.join("narzedzia.json"), "{}").unwrap();
    let app = app_z_manifestem(&t, &manifest_min());
    let mut st = Stan::nowy(u.clone(), &app, false, false, false, false, Some("linux-x64".into())).unwrap();
    st.nowe = json!({"wersja": "nowa"});
    let s = SwiatAtrapa::nowy(t.p());
    *s.nadzorca.borrow_mut() = Some(json!({"uslugi": {}}));
    *s.przy_stopie.borrow_mut() = Some(Box::new(|| panic!("aktualizacja zatrzymała działający serwis")));
    let wykonawca = proba::hermes(&u.root, &u.dane, proba::WYKONAWCA, false);
    let db = rusqlite::Connection::open(u.dane.join("kanban.db")).unwrap();
    db.execute_batch(
        "CREATE TABLE tasks (id TEXT, assignee TEXT, title TEXT, status TEXT, started_at INTEGER,
          current_run_id INTEGER, worker_pid INTEGER);",
    )
    .unwrap();
    db.execute(
        "INSERT INTO tasks VALUES ('t1', 'web', 'render', 'running', 1, 123, ?)",
        [wykonawca.id()],
    )
    .unwrap();
    let wynik = st.zatrzymaj_do_przelaczenia(&s, &mut |_| Ok(()), &mut || Ok(()));
    let zyje = proba::zyje(wykonawca.id());
    proba::dobij(wykonawca);
    assert!(zyje);
    let blad = wynik.unwrap_err().tekst();
    assert!(Jezyk::Pl.przetlumacz(&blad).contains("po zakończeniu pracy"), "{blad}");
    assert!(Jezyk::En.przetlumacz(&blad).contains("when the work is finished"));
    assert!(s.nadzorca.borrow().is_some() && s.oznaczono.borrow().is_empty());
    assert_eq!(crate::srodowisko::biezace(&u)["wersja"], "stara");
    assert!(!u.program.join("current.poprzedni.json").exists());
    assert_eq!(fs::read_to_string(u.stan.join("narzedzia.json")).unwrap(), "{}");
}

/// 27.12 14:01: wykonawcy trzech zadań przeżyli przełączenie wersji i sami wystartowali bramę bez nadzorcy.
#[cfg(target_os = "linux")]
#[test]
fn przelaczenie_wersji_konczy_wykonawcow_zanim_zatrzyma_brame() {
    use crate::wykonawcy;
    use crate::wykonawcy::proba::{self, BRAMA_WYKONAWCY, WYKONAWCA};
    use jarvo_fundament::przenosne::{self, Zamek};
    use std::rc::Rc;

    let t = Temp::nowy();
    let u = uklad(&t);
    for k in [&u.program, &u.dane, &u.stan] {
        fs::create_dir_all(k).unwrap();
    }
    fs::write(u.program.join("current.json"), r#"{"wersja": "stara"}"#).unwrap();
    let app = app_z_manifestem(&t, &manifest_min());
    let mut st = Stan::nowy(u.clone(), &app, false, false, false, false, Some("linux-x64".into())).unwrap();
    st.nowe = json!({"wersja": "nowa"});
    let mut s = SwiatAtrapa::nowy(t.p());
    *s.nadzorca.borrow_mut() = Some(json!({"uslugi": {}}));
    let wykonawca = proba::hermes(&u.root, &u.dane.join("profiles/web"), WYKONAWCA, false);
    let zgoda = wykonawcy::do_przerwania(&u, &mut || Ok(())).unwrap();
    s.env.push((wykonawcy::ZGODA.to_owned(), json!(zgoda).to_string()));
    let pozny = Rc::new(RefCell::new(None));
    let zyl_przy_stopie = Rc::new(Cell::new(None));
    *s.przy_stopie.borrow_mut() = Some(Box::new({
        let (u, pid, pozny, zyl) = (u.clone(), wykonawca.id(), pozny.clone(), zyl_przy_stopie.clone());
        move || {
            zyl.set(Some(proba::zyje(pid)));
            let zamek = Zamek::new(&u.dane.join("kanban.db.dispatch.lock"), false);
            assert!(przenosne::zajety(&zamek.zajmij(&mut || Ok(())).unwrap_err()));
            *pozny.borrow_mut() = Some(proba::hermes(&u.root, &u.dane, BRAMA_WYKONAWCY, false));
        }
    }));
    let mut log = Vec::new();
    let mut pisz = |w: &str| {
        log.push(w.to_owned());
        Ok(())
    };
    st.zatrzymaj_do_przelaczenia(&s, &mut pisz, &mut || Ok(())).unwrap();
    let _wolny = Zamek::new(&u.dane.join("kanban.db.dispatch.lock"), false)
        .zajmij(&mut || Ok(()))
        .unwrap();
    st.przelaczenie(&s, &mut pisz).unwrap();
    let pozny = pozny.borrow_mut().take().unwrap();
    let pozny_zyje = proba::zyje(pozny.id());
    proba::dobij(wykonawca);
    proba::dobij(pozny);
    assert_eq!(zyl_przy_stopie.get(), Some(false), "wykonawca przeżył bramę");
    assert!(!pozny_zyje, "brama bez nadzorcy przeżyła przełączenie");
    assert_eq!(crate::srodowisko::biezace(&u)["wersja"], json!("nowa"));
    let zadania = log
        .iter()
        .filter(|w| w.contains("zatrzymałem pracujące zadania"))
        .count();
    assert_eq!(zadania, 2, "{log:?}");
    assert!(st.uwagi.is_empty(), "{:?}", st.uwagi);
}

#[test]
fn zapisz_jesli_inne_i_dziennik_utf8() {
    let t = Temp::nowy();
    let cel = t.p().join("plik.txt");
    assert!(zapisz_jesli_inne(&cel, "zażółć".as_bytes()).unwrap());
    assert!(!zapisz_jesli_inne(&cel, "zażółć".as_bytes()).unwrap());
    assert!(zapisz_jesli_inne(&cel, "gęślą".as_bytes()).unwrap());
    assert_eq!(fs::read(&cel).unwrap(), "gęślą".as_bytes());
    let u = uklad(&t);
    fs::create_dir_all(&u.logi).unwrap();
    dopisz_dziennik(&u.logi, "pierwsza linia\n").unwrap();
    dopisz_dziennik(&u.logi, "zażółć\n").unwrap();
    let tekst = fs::read_to_string(u.logi.join("instalacja.log")).unwrap();
    assert!(tekst.contains("pierwsza linia") && tekst.contains("zażółć"));
    let app = app_z_manifestem(&t, &manifest_min());
    let mut st = Stan::nowy(u.clone(), &app, false, false, false, false, Some("linux-x64".into())).unwrap();
    st.slad_tekst("Traceback (most recent call last):\n  błąd\n").unwrap();
    let tekst = fs::read_to_string(u.logi.join("instalacja.log")).unwrap();
    assert!(tekst.contains("Traceback (most recent call last):"));
}
