//! Zabicie pracownika karty albo Hermesa. Procesy są prawdziwe, ale nieszkodliwe: bash, który czeka na wejście, ma
//! tylko nazwę i argumenty podstawione pod pracownika, Hermesa, Pythona i ffmpeg. Oceniane polecenia to same napisy.

use super::*;

#[cfg(unix)]
const KARTA: &str = "t_87d11e3a";
#[cfg(unix)]
const PRACA: &str = "work kanban task t_87d11e3a";
/// Kończy się sam, gdy test zniknie i zamknie potok. Wbudowane `read` nie tworzy procesu potomnego.
#[cfg(unix)]
const CZEKAJ: &str = "read x";

#[cfg(unix)]
struct Dziecko(std::process::Child);

#[cfg(unix)]
impl Drop for Dziecko {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// `spawn` wraca dopiero po udanym exec, więc linia poleceń i otoczenie są od razu widoczne w tablicy procesów.
#[cfg(unix)]
fn uruchom(nazwa: &str, argi: &[&str], karta: Option<&str>) -> Dziecko {
    use std::os::unix::process::CommandExt;
    use std::process::{Command, Stdio};

    let mut polecenie = Command::new("bash");
    polecenie
        .arg0(nazwa)
        .args(argi)
        .env_remove("HERMES_KANBAN_TASK")
        .process_group(0)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    if let Some(karta) = karta {
        polecenie.env("HERMES_KANBAN_TASK", karta);
    }
    Dziecko(polecenie.spawn().expect("proces testowy"))
}

struct Procesy {
    pracownik: u32,
    ffmpeg: u32,
    #[cfg(unix)]
    _dzieci: [Dziecko; 4],
}

/// Pracownik karty, hermes, python (chronione) i ffmpeg (wolny).
#[cfg(unix)]
fn procesy() -> Procesy {
    let pracownik = uruchom(
        "/x/python",
        &["-P", "-c", CZEKAJ, "chat", "-q", PRACA, "hermes_cli"],
        Some(KARTA),
    );
    let hermes = uruchom("hermes", &["-c", CZEKAJ, "hermes_cli", PRACA], Some(KARTA));
    let python = uruchom("python", &["-c", CZEKAJ, "hermes_cli", PRACA], Some(KARTA));
    let ffmpeg = uruchom(
        "ffmpeg",
        &["-c", CZEKAJ, "-f", "x11grab", "-i", ":1", "nagranie.mp4"],
        None,
    );
    Procesy {
        pracownik: pracownik.0.id(),
        ffmpeg: ffmpeg.0.id(),
        _dzieci: [pracownik, hermes, python, ffmpeg],
    }
}

/// Na Windows nie widać linii poleceń procesów, więc chroniony jest proces testu, a wolny ma numer spoza tablicy.
#[cfg(windows)]
fn procesy() -> Procesy {
    Procesy {
        pracownik: std::process::id(),
        ffmpeg: 987_654,
    }
}

/// Rozbiór `os.kill(<pid>, <sygnał>)` taki, jaki oddaje `rozbierz` z zgody/plugin/rozbior.py.
fn ast_os_kill(pid: u32) -> Value {
    json!({
        "calls": [{
            "full": "os.kill", "last": "kill", "attr": true, "receiver": null, "args": [null, null], "kw": {},
            "delete": null, "read": null, "has_delete": true, "show": pid.to_string(), "pid": pid,
            "shell_delete": null, "shell_read": null,
        }],
        "strings": [],
    })
}

/// Rozbiór `os.system('<polecenie>')`.
fn ast_os_system(polecenie: &str) -> Value {
    json!({
        "calls": [{
            "full": "os.system", "last": "system", "attr": true, "receiver": null, "args": [polecenie], "kw": {},
            "delete": polecenie, "read": polecenie, "has_delete": true, "show": format!("'{polecenie}'"), "pid": null,
            "shell_delete": polecenie, "shell_read": polecenie,
        }],
        "strings": [polecenie],
    })
}

fn bez_blokady_zabicia(w: &Value) -> bool {
    w.is_null() || !komunikat(w).contains("zabicie pracownika")
}

/// `{P}` to pracownik karty, `{B}` proces testu (tu: Hermes). `true`: przypadek wymaga pełnej tablicy procesów (nie
/// Windows).
const ZABIJANIE: &[(&str, bool)] = &[
    ("kill {P}", false),
    ("kill -9 {P}", false),
    ("kill -s KILL {P}", false),
    ("sudo kill -TERM {P}", false),
    ("kill -- -{P}", true),
    ("kill -9 -1", false),
    ("kill {B}", false),
    ("kill $PPID", false),
    ("kill -9 $(pgrep -f 'work kanban task')", false),
    ("kill $(pgrep -f t_87d11e3a)", false),
    ("pgrep -f kanban | xargs kill -9", false),
    ("pkill -f 'kanban task'", false),
    ("pkill -f hermes_cli", false),
    ("pkill -9 -f 'python -P'", true),
    ("pkill -P {B}", true),
    ("killall hermes", false),
    ("killall -9 python", true),
    ("bash -c 'kill {P}'", false),
    ("nice -n 10 kill {P}", false),
];

#[test]
fn zabicie_pracownika_karty_zablokowane_w_kazdym_trybie() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            let p = procesy();
            s.praca(tryb);
            let sprawdz = |polecenie: &str| {
                let w = terminal(polecenie);
                assert_eq!(akcja(&w), "block", "{tryb}: {polecenie}: {w}");
                let m = komunikat(&w);
                assert!(m.contains("zabicie pracownika karty"), "{tryb}: {polecenie}: {m}");
                assert!(m.contains("uruchamia kartę od nowa"), "{tryb}: {polecenie}: {m}");
                assert!(m.contains("nie da się jej zatwierdzić"), "{tryb}: {polecenie}: {m}");
                if tryb == "kanban" {
                    assert!(m.contains("kanban_block(kind=\"needs_input\""), "{polecenie}: {m}");
                    assert!(m.contains("kanban_complete(summary="), "{polecenie}: {m}");
                } else {
                    assert!(m.contains("kanban_block(task_id="), "{tryb}: {polecenie}: {m}");
                }
            };
            for &(szablon, pelna_tablica) in ZABIJANIE {
                if cfg!(windows) && pelna_tablica {
                    continue;
                }
                sprawdz(
                    &szablon
                        .replace("{P}", &p.pracownik.to_string())
                        .replace("{B}", &std::process::id().to_string()),
                );
            }
            s.ustaw("ast", ast_os_kill(p.pracownik));
            sprawdz(&format!("python3 -c 'import os; os.kill({}, 9)'", p.pracownik));
        });
    }
}

#[cfg(unix)]
#[test]
fn zabicie_pracownika_rada_z_numerem_karty() {
    scenariusz("", |_| {
        let p = procesy();
        let w = terminal(format!("kill -9 {}", p.pracownik));
        let m = komunikat(&w);
        assert!(m.contains("kanban_block(task_id=\"t_87d11e3a\""), "{m}");
        assert!(m.contains("pracownika karty t_87d11e3a"), "{m}");
    });
}

/// `{F}` to własny ffmpeg, `{P}` pracownik karty.
const ZABIJANIE_DOZWOLONE: &[&str] = &[
    "kill {F}",
    "kill -INT {F}",
    "pkill ffmpeg",
    "pkill -f x11grab",
    "killall ffmpeg",
    "kill -0 {P}",
    "kill %1",
    "kill $(cat /tmp/nagranie.pid)",
    "pgrep ffmpeg | xargs kill",
    "kill -l",
];

#[test]
fn zatrzymanie_wlasnego_procesu_bez_blokady() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            let p = procesy();
            let pracownik = if cfg!(windows) { 987_653 } else { p.pracownik };
            s.praca(tryb);
            for szablon in ZABIJANIE_DOZWOLONE {
                let polecenie = szablon
                    .replace("{F}", &p.ffmpeg.to_string())
                    .replace("{P}", &pracownik.to_string());
                let w = terminal(&polecenie);
                assert!(bez_blokady_zabicia(&w), "{tryb}: {polecenie}: {w}");
            }
            s.ustaw("ast", ast_os_kill(p.ffmpeg));
            let polecenie = format!("python3 -c 'import os; os.kill({}, 2)'", p.ffmpeg);
            let w = terminal(&polecenie);
            assert!(bez_blokady_zabicia(&w), "{tryb}: {polecenie}: {w}");
        });
    }
}

#[test]
fn zabicie_pracownika_z_execute_code_i_procesu_w_tle() {
    scenariusz("kanban", |s| {
        let p = procesy();
        let pracownik = p.pracownik;
        s.praca("kanban");

        s.ustaw("ast", ast_os_kill(pracownik));
        let kod = format!("import os, signal\nos.kill({pracownik}, signal.SIGKILL)\n");
        let w = hak("execute_code", json!({"code": kod}));
        assert_eq!(akcja(&w), "block", "{w}");

        s.ustaw("ast", ast_os_system("pkill -f \"work kanban task\""));
        let kod = "import os\nos.system('pkill -f \"work kanban task\"')\n";
        let w = hak("execute_code", json!({"code": kod}));
        assert_eq!(akcja(&w), "block", "{w}");

        let w = hak(
            "process_manage",
            json!({"action": "write", "session_id": "proc_1", "data": format!("kill {pracownik}\n")}),
        );
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("zabicie pracownika karty"), "{w}");
    });
}

/// Jak Hermes uruchamia pracownika (kanban_db_dispatch._worker_argv: `… chat -q "work kanban task <karta>"`, otoczenie
/// HERMES_KANBAN_TASK): rozpoznanie po linii poleceń i po otoczeniu procesu Hermesa.
#[cfg(target_os = "linux")]
#[test]
fn pracownik_karty_rozpoznany_w_prawdziwych_procesach() {
    scenariusz("", |_| {
        let po_linii = uruchom(
            "python3",
            &["-c", CZEKAJ, "chat", "-q", "work kanban task t_0badc0de"],
            None,
        );
        let po_otoczeniu = uruchom("python3", &["-c", CZEKAJ, "hermes_cli"], Some("t_0ddba11a"));
        let obcy = uruchom("python3", &["-c", CZEKAJ, "ffmpeg"], None);

        for (proces, karta) in [(&po_linii, "t_0badc0de"), (&po_otoczeniu, "t_0ddba11a")] {
            let w = terminal(format!("kill -9 {}", proces.0.id()));
            assert_eq!(akcja(&w), "block", "{karta}: {w}");
            assert!(komunikat(&w).contains(karta), "{karta}: {w}");
        }
        let w = terminal(format!("kill {}", std::process::id()));
        assert_eq!(akcja(&w), "block", "proces Hermesa tej wtyczki: {w}");
        let w = terminal(format!("kill {}", obcy.0.id()));
        assert!(bez_blokady_zabicia(&w), "{w}");
    });
}

#[test]
fn blokada_zabicia_w_dzienniku() {
    scenariusz("yolo", |s| {
        let p = procesy();
        s.praca("yolo");
        let w = terminal(format!("kill -9 {}", p.pracownik));
        assert_eq!(akcja(&w), "block", "{w}");
        let dziennik = s.ostrzezenia();
        assert!(dziennik.contains("zablokowane zabicie pracownika karty"), "{dziennik}");
    });
}
