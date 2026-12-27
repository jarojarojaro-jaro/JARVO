//! Bramka sterownika (`jarvo-komputer bramka`) uruchamiana tak jak przez Hermesa, z wyłączonym Komputerem.

use std::path::Path;
use std::process::{Command, Stdio};

use jarvo_fundament::testowe::Katalog;
use serde_json::Value;

const PROGRAM: &str = env!("CARGO_BIN_EXE_jarvo-komputer");

struct Wynik {
    kod: Option<i32>,
    wyjscie: String,
    bledy: String,
}

/// Bramka na własnym katalogu danych, w którym właściciel wyłączył Komputer.
fn bramka(args: &[&str]) -> Wynik {
    let katalog = Katalog::nowy();
    let root = katalog.sciezka().join("jarvo");
    let stan = root.join("stan").join("komputer");
    std::fs::create_dir_all(&stan).unwrap();
    std::fs::write(stan.join("ustawienia.json"), r#"{"wlaczony": false}"#).unwrap();
    let wynik = Command::new(PROGRAM)
        .arg("bramka")
        .args(args)
        .env("JARVO_ROOT", &root)
        .stdin(Stdio::null())
        .output()
        .unwrap();
    Wynik {
        kod: wynik.status.code(),
        wyjscie: String::from_utf8(wynik.stdout).unwrap(),
        bledy: String::from_utf8(wynik.stderr).unwrap(),
    }
}

fn manifest() -> Value {
    let wynik = bramka(&["manifest"]);
    assert_eq!(wynik.kod, Some(0), "{}", wynik.bledy);
    serde_json::from_str(&wynik.wyjscie).unwrap()
}

/// To samo sprawdza `_manifest_contract_reason` w Hermesie: wersja ≥ 0.20, wywołanie MCP, flagi czasowników.
#[test]
fn manifest_spelnia_kontrakt_hermesa() {
    let m = manifest();
    let wersja: Vec<u32> = m["binary_version"]
        .as_str()
        .unwrap()
        .split('.')
        .map(|czesc| czesc.parse().unwrap())
        .collect();
    assert_eq!(wersja.len(), 3, "{wersja:?}");
    assert!(wersja >= vec![0, 20, 0], "{wersja:?}");
    assert_eq!(m["backend"], "cdp");
    assert_eq!(m["mcp_invocation"]["args"], serde_json::json!(["mcp"]));
    let polecenie = Path::new(m["mcp_invocation"]["command"].as_str().unwrap());
    assert_eq!(
        polecenie.canonicalize().unwrap(),
        Path::new(PROGRAM).canonicalize().unwrap()
    );
    let czasowniki = m["subcommands"].as_array().unwrap();
    let wymagania: [(&str, &[&str]); 3] = [
        ("mcp", &["--socket", "--grant"]),
        (
            "serve",
            &[
                "--socket",
                "--permission-mode",
                "--capability-manifest",
                "--approve-capability-manifest",
                "--embedded",
            ],
        ),
        ("stop", &["--socket"]),
    ];
    for (nazwa, wymagane) in wymagania {
        let opis = czasowniki.iter().find(|c| c["name"] == nazwa).expect(nazwa);
        let flagi = opis["args"].as_array().unwrap();
        for flaga in wymagane {
            assert!(flagi.iter().any(|f| f["name"] == *flaga), "{nazwa} {flaga}: {flagi:?}");
        }
    }
}

#[test]
fn pomoc_i_wersja() {
    let pomoc = bramka(&["--help"]);
    assert_eq!(pomoc.kod, Some(0));
    // Hermes dopisuje --no-overlay do mcp tylko wtedy, gdy widzi tę flagę w pomocy
    assert!(pomoc.wyjscie.contains("--no-overlay"), "{}", pomoc.wyjscie);
    let wersja = format!("cua-driver {}", manifest()["binary_version"].as_str().unwrap());
    let wynik = bramka(&["--version"]);
    assert!(wynik.wyjscie.starts_with(&wersja), "{}", wynik.wyjscie);
}

#[test]
fn odmowa_aktualizacji_instalacji_i_trybu_bez_ograniczen() {
    for czasownik in [
        "check-update",
        "update",
        "serve",
        "install",
        "skills",
        "extension",
        "call",
        "autostart",
    ] {
        let wynik = bramka(&[czasownik, "--json"]);
        assert_eq!(wynik.kod, Some(64), "{czasownik}");
        assert!(
            wynik.bledy.contains("wyłączone w bramce Jarvo"),
            "{czasownik}: {}",
            wynik.bledy
        );
    }
}

/// Samo sprawdzenie importów nie wykrywałoby klienta sieci schowanego za inną skrzynią.
/// Uruchomiona bramka ma wymienić wiadomości z usługą po gnieździe uniksowym. Próba otwarcia
/// gniazda IPv4 lub IPv6 kończy cały proces potomny, nawet gdyby bramka ignorowała błąd.
#[cfg(all(target_os = "linux", any(target_arch = "x86_64", target_arch = "aarch64")))]
#[test]
fn mcp_rozmawia_lokalnie_bez_gniazd_internetowych() {
    use jarvo_logika_komputera::komputer_kanal as kanal;
    use std::io::Write;
    use std::os::unix::process::CommandExt;
    use std::time::{Duration, Instant};

    fn bez_internetu() -> std::io::Result<()> {
        let wczytaj = (libc::BPF_LD | libc::BPF_W | libc::BPF_ABS) as u16;
        let rowne = (libc::BPF_JMP | libc::BPF_JEQ | libc::BPF_K) as u16;
        let zwroc = (libc::BPF_RET | libc::BPF_K) as u16;
        let instrukcja = |code, k, jt, jf| libc::sock_filter { code, jt, jf, k };
        let mut filtr = [
            instrukcja(wczytaj, 0, 0, 0), // seccomp_data.nr
            instrukcja(rowne, libc::SYS_socket as u32, 0, 4),
            instrukcja(wczytaj, 16, 0, 0), // seccomp_data.args[0]
            instrukcja(rowne, libc::AF_INET as u32, 1, 0),
            instrukcja(rowne, libc::AF_INET6 as u32, 0, 1),
            instrukcja(zwroc, libc::SECCOMP_RET_KILL_PROCESS, 0, 0),
            instrukcja(zwroc, libc::SECCOMP_RET_ALLOW, 0, 0),
        ];
        let program = libc::sock_fprog {
            len: filtr.len() as u16,
            filter: filtr.as_mut_ptr(),
        };
        // SAFETY: filtr żyje do końca prctl, jądro kopiuje go podczas wywołania. Tylko proces potomny.
        unsafe {
            if libc::prctl(libc::PR_SET_NO_NEW_PRIVS, 1, 0, 0, 0) != 0
                || libc::prctl(libc::PR_SET_SECCOMP, libc::SECCOMP_MODE_FILTER, &program) != 0
            {
                return Err(std::io::Error::last_os_error());
            }
        }
        Ok(())
    }

    let katalog = Katalog::nowy();
    let adres = kanal::adres(katalog.sciezka(), "cua").unwrap();
    let gniazdo = kanal::Gniazdo::utworz(&adres).unwrap();
    let mut cmd = Command::new(PROGRAM);
    cmd.args(["bramka", "mcp"])
        .env_clear()
        .env("JARVO_ROOT", katalog.sciezka())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped());
    // SAFETY: przed exec jedynie ustawiamy ograniczenia procesu przez prctl, bez alokacji i blokad.
    unsafe { cmd.pre_exec(bez_internetu) };
    let mut dziecko = cmd.spawn().unwrap();
    let pytanie = br#"{"jsonrpc":"2.0","id":1,"method":"tools/list"}"#;
    let mut stdin = dziecko.stdin.take().unwrap();
    stdin.write_all(pytanie).unwrap();
    stdin.write_all(b"\n").unwrap();
    drop(stdin);
    let start = Instant::now();
    let s = loop {
        if let Some(s) = gniazdo.przyjmij(&mut || Ok(())).unwrap() {
            break s;
        }
        assert!(dziecko.try_wait().unwrap().is_none() && start.elapsed() < Duration::from_secs(5));
    };
    s.ustaw_timeout(Some(5.0)).unwrap();
    assert_eq!(
        kanal::czytaj_wiersz(|n| s.recv(n, &mut || Ok(())), 4096).unwrap(),
        pytanie
    );
    let odpowiedz = b"{\"jsonrpc\":\"2.0\",\"id\":1,\"result\":{\"tools\":[]}}\n";
    s.sendall(odpowiedz, &mut || Ok(())).unwrap();
    s.zamknij();
    let wynik = dziecko.wait_with_output().unwrap();
    assert!(wynik.status.success(), "{}", wynik.status);
    assert_eq!(wynik.stdout, odpowiedz);
}

#[test]
fn bez_komputera_mcp_i_status_mowia_jak_wlaczyc() {
    for (czasownik, kod) in [("mcp", 69), ("status", 1)] {
        let wynik = bramka(&[czasownik]);
        assert_eq!(wynik.kod, Some(kod), "{czasownik}: {}", wynik.bledy);
        assert!(
            wynik.bledy.contains("jarvo komputer on"),
            "{czasownik}: {}",
            wynik.bledy
        );
    }
}
