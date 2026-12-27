//! Decyzje przypisywane właścicielowi i tryb auto, w którym poza płatnością nic nie czeka na zgodę.
use super::*;
use std::cell::Cell;

const NDA_1611: &str = "**Konto powstało.** 16.11.2026 23:17, e-mail x@gmail.com (decyzja właściciela z 23:15), \
                        imię z konta; NDA zaznaczone.";
const BEZ_CYTATU: [&str; 5] = [
    NDA_1611,
    "Właściciel zdecydował: zaznaczamy NDA.",
    "Zaznaczam NDA, właściciel się zgodził.",
    "Zgodnie z decyzją właściciela robimy konto na Outlier.",
    "Owner decided to accept the NDA.",
];
const Z_CYTATEM_ALBO_BEZ_PRZYPISANIA: [&str; 6] = [
    "Decyzja Jarva: zaznaczyć NDA (bez niego nie ma konta).",
    "Decyzja właściciela (16.11 23:15): „tak, zaznacz NDA”.",
    "ZGODA WŁAŚCICIELA: konto — „załóż konto na Outlier” (2026-11-16)",
    "Potrzebna decyzja właściciela: czy zaznaczyć NDA? Czekam na decyzję właściciela.",
    "Bez zgody właściciela nie klikam. Czy właściciel zatwierdził plan? Właściciel nie zdecydował.",
    "Turnstile odrzucił Komputer: właściciel klika „Potwierdź, że jesteś człowiekiem” przez VNC.",
];
const MISJE: (&str, &str) = ("JARVO_MISSIONS_DIR", "{tmp}/dane/jarvo/missions");
const WIEDZA: (&str, &str) = ("JARVO_KNOWLEDGE_DIR", "{tmp}/dane/jarvo/knowledge");
const PLATNOSC: &str = "python3 - <<'PY'\nimport stripe\nstripe.checkout.Session.create()\nPY";

fn przypisuje(w: &Value) -> bool {
    !w.is_null() && komunikat(w).contains("decyzję właścicielowi")
}

fn posix(p: &Path) -> String {
    p.to_str().unwrap().replace('\\', "/")
}

fn utworz(p: &Path, tresc: &str) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, tresc).unwrap();
}

/// Rozbiór kodu, w którym jedynym wywołaniem ze ścieżką jest `funkcja('sciezka')`.
fn ast_kasowania(funkcja: &str, sciezka: &str) -> Value {
    json!({
        "calls": [{
            "full": funkcja,
            "last": funkcja.rsplit('.').next().unwrap(),
            "attr": true,
            "receiver": null,
            "args": [sciezka],
            "kw": {},
            "delete": sciezka,
            "read": sciezka,
            "has_delete": true,
            "show": format!("'{sciezka}'"),
            "pid": null,
            "shell_delete": sciezka,
            "shell_read": sciezka,
        }],
        "strings": [sciezka],
    })
}

#[test]
fn decyzja_wlasciciela_bez_cytatu_zablokowana() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            s.ustaw("status_karty", json!("running"));
            s.praca(tryb);
            for (narzedzie, pole) in [
                ("kanban_comment", "body"),
                ("kanban_block", "reason"),
                ("kanban_complete", "summary"),
                ("kanban_create", "body"),
            ] {
                for tekst in BEZ_CYTATU {
                    let w = hak(narzedzie, json!({"task_id": "t_87d11e3a", pole: tekst}));
                    assert_eq!(akcja(&w), "block", "{narzedzie}: {tekst}: {w}");
                    for fraza in ["decyzję właścicielowi", "decyzja Jarva: …", "„tak, zaznacz NDA”"] {
                        assert!(komunikat(&w).contains(fraza), "{narzedzie}: {tekst}: {w}");
                    }
                }
                for tekst in Z_CYTATEM_ALBO_BEZ_PRZYPISANIA {
                    let w = hak(narzedzie, json!({"task_id": "t_87d11e3a", pole: tekst}));
                    assert!(!przypisuje(&w), "{narzedzie}: {tekst}: {w}");
                }
            }
        });
    }
}

/// Hermes liczy ścieżkę względną od katalogu pracy wykonawcy, więc blokada podaje pełną do wklejenia.
#[test]
fn sciezka_wzgledna_jarva_w_tresci_zadania() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            s.ustaw("status_karty", json!("todo"));
            s.praca(tryb);
            let plik = s.ws_root.join("jarvo").join("FutureDoze").join("Agent-FutureDoze.md");
            utworz(&plik, "# FutureDoze\n");
            let tresc = "WEJŚCIA: instrukcja workspaces/jarvo/FutureDoze/Agent-FutureDoze.md, \
                         logo jarvo\\inbox\\2026-12-01\\logo.png.";
            for narzedzie in ["kanban_create", "kanban_comment"] {
                let w = hak(narzedzie, json!({"task_id": "t_1", "body": tresc}));
                assert_eq!(akcja(&w), "block", "{w}");
                assert!(komunikat(&w).contains(&format!("`{}`", plik.display())), "{w}");
                // Brakuje tylko logo.
                assert_eq!(komunikat(&w).matches("(tego pliku nie ma)").count(), 1, "{w}");
                assert!(komunikat(&w).contains("nie zatrzymujesz zadania"), "{w}");
            }
            let pelne = format!(
                "WEJŚCIA: {}; {}; $HERMES_KANBAN_WORKSPACE/out/film.mp4; https://example.com/inbox/a; \
                 @@MISSIONS_DIR@@/Z-1/wideo; zapis do out/.",
                plik.display(),
                posix(&plik)
            );
            let w = hak("kanban_create", json!({"task_id": "t_1", "body": pelne}));
            assert!(w.is_null(), "{w}");
            // Sprawdzana jest tylko treść zadania, nie podsumowanie.
            let podsumowanie = json!({"task_id": "t_1", "summary": "wynik w workspaces/jarvo/x.md"});
            let w = hak("kanban_complete", podsumowanie);
            assert!(w.is_null(), "{w}");
        });
    }
}

#[test]
fn decyzja_wlasciciela_w_misjach_i_skarbcu() {
    for tryb in TRYBY_PRACY {
        z_env(tryb, &[MISJE, WIEDZA], |s| {
            s.praca(tryb);
            let raport = s.misje.join("M-261116-pilot-ankiety").join("RAPORT.md");
            fs::create_dir_all(raport.parent().unwrap()).unwrap();
            for sciezka in [&raport, &s.misje.join("DLA-CLAUDE.md"), &s.wiedza.join("notatka.md")] {
                let tresc = format!("# Raport\n\n{NDA_1611}\n");
                let w = hak("write_file", json!({"path": sciezka, "content": tresc}));
                assert_eq!(akcja(&w), "block", "{sciezka:?}: {w}");
                assert!(przypisuje(&w), "{sciezka:?}: {w}");
                let tresc = "# Raport\n\nDecyzja Jarva: zaznaczyć NDA.\n";
                let w = hak("write_file", json!({"path": sciezka, "content": tresc}));
                assert!(!przypisuje(&w), "{sciezka:?}: {w}");
            }
            let nowe = format!("NDA: tak.\n{NDA_1611}");
            let w = hak(
                "patch",
                json!({"path": raport, "old_string": "NDA: ?", "new_string": nowe}),
            );
            assert_eq!(akcja(&w), "block", "{w}");
            let latka = format!(
                "*** Begin Patch\n*** Add File: {}\n+{NDA_1611}\n*** End Patch\n",
                posix(&raport)
            );
            let w = hak("patch", json!({"mode": "patch", "patch": latka}));
            assert_eq!(akcja(&w), "block", "{w}");

            // Stara linia zostaje bez zmian: poprawka obok niej przechodzi.
            fs::write(&raport, format!("# Raport\n\n{NDA_1611}\n")).unwrap();
            let tresc = format!("# Raport\n\n{NDA_1611}\n\nKoniec: 23:40.\n");
            let w = hak("write_file", json!({"path": raport, "content": tresc}));
            assert!(!przypisuje(&w), "{w}");
            let stare = format!("{NDA_1611}\n");
            let nowe = format!("{NDA_1611}\nDopisek Jarva.\n");
            let w = hak(
                "patch",
                json!({"path": raport, "old_string": stare, "new_string": nowe}),
            );
            assert!(!przypisuje(&w), "{w}");

            // Poza misjami i skarbcem tekst nie jest dziennikiem decyzji.
            let strona = json!({"path": s.proj.join("strona.md"), "content": NDA_1611});
            let w = hak("write_file", strona);
            assert!(!przypisuje(&w), "{w}");
        });
    }
}

#[test]
fn decyzja_wlasciciela_w_tabeli_decyzji_misji() {
    z_env("", &[MISJE], |s| {
        let misja = s.misje.join("M-261116-pilot-ankiety").join("MISSION.md");
        fs::create_dir_all(misja.parent().unwrap()).unwrap();
        let naglowek = "## Decyzje\n| # | Decyzja | Kto | Kiedy | Słowa właściciela |\n|---|---|---|---|---|\n";
        let tresc = format!("{naglowek}| 2 | NDA: zaznaczyć | właściciel | 16.11 23:15 | — |\n");
        let w = hak("write_file", json!({"path": misja, "content": tresc}));
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(przypisuje(&w), "{w}");
        for wiersz in [
            "| 2 | NDA: zaznaczyć | właściciel | 16.11 23:15 | „tak, zaznacz NDA” |\n",
            "| 2 | NDA: zaznaczyć | Jarvo | 16.11 23:10 | — |\n",
        ] {
            let tresc =
                format!("{naglowek}| 1 | nazwa: „Nova” | właściciel | 16.11 22:01 | „niech będzie Nova” |\n{wiersz}");
            let w = hak("write_file", json!({"path": misja, "content": tresc}));
            assert!(!przypisuje(&w), "{wiersz}: {w}");
        }
    });
}

/// 27.11 specjalista w panelu czekał dwa razy po 300 s na zgodę na `rm -f` pliku w danych Jarva.
#[test]
fn incydent_27_11_plik_w_danych_jarva_blokada_bez_czekania() {
    for tryb in std::iter::once("auto").chain(TRYBY_PRACY) {
        scenariusz(tryb, |s| {
            let baza = s.home.join("baza");
            utworz(&baza.join("dane.db"), "");
            if tryb == "auto" {
                s.tryb("auto");
            } else {
                s.praca(tryb);
            }
            // Odwrotny ukośnik Windows bez cudzysłowów jest w bashu znakiem ucieczki.
            let plik = posix(&baza.join("dane.db"));
            let baza = posix(&baza);
            let w = terminal(format!(
                r#"echo "JARVO_DATA_DIR=[$JARVO_DATA_DIR]"; F={baza}/dane.db; ls -la "$F"; rm -f "$F"; rmdir {baza}"#
            ));
            assert_eq!(akcja(&w), "block", "{w}");
            assert!(komunikat(&w).contains("dane Jarva"), "{w}");
            assert!(komunikat(&w).contains("jednym zdaniem ze ścieżką"), "{w}");
            s.ustaw("ast", ast_kasowania("os.remove", &plik));
            for polecenie in [
                format!("unlink '{plik}'"),
                format!("python3 -c \"import os; os.remove('{plik}')\""),
            ] {
                let w = terminal(&polecenie);
                assert_eq!(akcja(&w), "block", "{polecenie}: {w}");
            }
        });
    }
}

#[test]
fn auto_pliki_w_katalogach_roboczych_wolno_usuwac() {
    scenariusz("", |s| {
        s.tryb("auto");
        for p in [
            s.ws_root.join("jarvo/out/a.txt"),
            s.home.join("cache/scratch/x.py"),
            s.home.join("home/a.txt"),
            s.home.join("workspace/a.md"),
            s.misje.join("Z-1/stary.md"),
            s.wiedza.join("skrzynka/x.md"),
            s.proj.join("a.txt"),
        ] {
            utworz(&p, "x\n");
            let w = terminal(format!("rm -f '{}'", p.display()));
            assert!(w.is_null(), "{p:?}: {w}");
        }
    });
}

#[test]
fn auto_poza_platnoscia_nic_nie_czeka() {
    scenariusz("", |s| {
        let klon = s.tmp.join("temp").join("klon");
        for p in [s.ws.join("out"), klon.join(".git"), s.home.join("sessions")] {
            fs::create_dir_all(p).unwrap();
        }
        utworz(&s.dom.join(".bashrc"), "export X=1\n");
        utworz(&s.proj.join("AGENTS.md"), "# Zasady\n");
        utworz(&s.proj.join(".git").join("config"), "[core]\n");
        s.tryb("auto");
        let polecenie = |tekst: String| json!({"command": tekst});
        for (opis, narzedzie, argumenty) in [
            (
                "rm -r katalogu w katalogu karty",
                "terminal",
                polecenie(format!("rm -r '{}'", s.ws.join("out").display())),
            ),
            (
                "find -name -delete",
                "terminal",
                polecenie(format!(
                    "find '{}' -name '*.tmp' -delete",
                    s.ws_root.join("jarvo").display()
                )),
            ),
            (
                "nadpisanie pliku",
                "terminal",
                polecenie(format!("echo x > '{}'", s.ws.join("a.txt").display())),
            ),
            (
                "dopisanie do .git/config",
                "terminal",
                polecenie(format!("echo x >> '{}'", s.proj.join(".git").join("config").display())),
            ),
            (
                "sed -i .bashrc",
                "terminal",
                polecenie(format!("sed -i 's/X=1/X=2/' '{}'", s.dom.join(".bashrc").display())),
            ),
            ("pkill -f chromium", "terminal", json!({"command": "pkill -f chromium"})),
            (
                "git reset --hard w klonie w temp",
                "terminal",
                polecenie(format!("git -C '{}' reset --hard", klon.display())),
            ),
            (
                "zapis w danych Jarva",
                "write_file",
                json!({"path": s.home.join("memories").join("MEMORY.md"), "content": "x"}),
            ),
            (
                "patch AGENTS.md",
                "patch",
                json!({"path": s.proj.join("AGENTS.md"), "old_string": "#", "new_string": "##"}),
            ),
            (
                "zapis .hermes w projekcie",
                "write_file",
                json!({"path": s.proj.join(".hermes").join("x.yaml"), "content": "x"}),
            ),
            ("execute_code", "execute_code", json!({"code": "print(1)"})),
            (
                "proces w tle",
                "process_manage",
                json!({"action": "kill", "session_id": "proc_1"}),
            ),
            (
                "nowa rutyna",
                "cronjob_manage",
                json!({"action": "create", "name": "Raport rano", "schedule": "0 8 * * *", "prompt": "x"}),
            ),
        ] {
            let w = hak(narzedzie, argumenty);
            assert!(w.is_null(), "{opis}: {w}");
        }
    });
}

/// Hermes dałby wywołanie strażnikowi smart. Kiedy tak jest, rozstrzyga adapter Pythona; tu odpowiedź jest dana.
struct Smart {
    werdykt: Rc<Cell<&'static str>>,
    ocenione: Rc<RefCell<Vec<String>>>,
    przepuszczone: Rc<RefCell<Vec<Value>>>,
}

fn smart(s: &Sr, werdykt: &'static str) -> Smart {
    s.tryb("auto");
    let stan = Smart {
        werdykt: Rc::new(Cell::new(werdykt)),
        ocenione: Rc::default(),
        przepuszczone: Rc::default(),
    };
    s.zwrotny("hermes_zapyta", |args| {
        let klucz = if args[0] == "terminal" {
            "recursive delete"
        } else {
            "execute_code"
        };
        json!(["panel", klucz, "opis Hermesa"])
    });
    let (werdykt, ocenione) = (stan.werdykt.clone(), stan.ocenione.clone());
    s.zwrotny("smart_werdykt", move |args| {
        ocenione.borrow_mut().push(args[0].as_str().unwrap().to_owned());
        json!(werdykt.get())
    });
    let przepuszczone = stan.przepuszczone.clone();
    s.zwrotny("hermes_przepusc", move |args| {
        przepuszczone.borrow_mut().push(args);
        Value::Null
    });
    stan
}

const SESJA_PANELU: &str = "agent:jarvo-web:api_server:panel";

struct Panel {
    profil: PathBuf,
    dane: PathBuf,
    roboczy: PathBuf,
    projekt: PathBuf,
    klon: PathBuf,
}

fn panel(test: impl FnOnce(&Sr, Panel)) {
    let zmienne = [
        ("HERMES_HOME", "{tmp}/dom/.local/share/jarvo/dane/profiles/jarvo-web"),
        (
            "TERMINAL_CWD",
            "{tmp}/dom/.local/share/jarvo/dane/jarvo/workspaces/jarvo-web",
        ),
        ("HERMES_EXEC_ASK", "1"),
        ("HERMES_SESSION_PLATFORM", "api_server"),
    ];
    z_env("panel", &zmienne, |s| {
        s.start(json!({}));
        let profil = PathBuf::from(env::var_os("HERMES_HOME").unwrap());
        let roboczy = PathBuf::from(env::var_os("TERMINAL_CWD").unwrap());
        let dane = s.dom.join(".local/share/jarvo/dane");
        let projekt = s.dom.join("dev/strona");
        let klon = s.tmp.join("temp/klon");
        for katalog in [
            roboczy.join("out/stare"),
            projekt.join(".git"),
            dane.join("baza"),
            s.dom.join(".ssh"),
            klon.join(".git"),
        ] {
            fs::create_dir_all(katalog).unwrap();
        }
        utworz(&profil.join("baza/dane.db"), "");
        utworz(&profil.join("memories/MEMORY.md"), "x\n");
        utworz(&roboczy.join("out/a.txt"), "x\n");
        test(
            s,
            Panel {
                profil,
                dane,
                roboczy,
                projekt,
                klon,
            },
        );
    });
}

fn hak_panelu(narzedzie: &str, args: Value) -> Value {
    dyspozytor(
        "straznik_zgod",
        &[json!(narzedzie), args, json!("t"), json!(SESJA_PANELU)],
    )
    .unwrap()
}

#[test]
fn panel_ochrona_danych_profilu_i_zapis_w_katalogu_roboczym() {
    panel(|s, p| {
        let profil = posix(&p.profil);
        let dane = posix(&p.dane);
        let projekt = posix(&p.projekt);
        let w = posix(&p.roboczy);
        for cmd in [
            format!(r#"F={profil}/baza/dane.db; ls -la "$F"; rm -f "$F"; rmdir {profil}/baza"#),
            format!("rm -rf {dane}/baza"),
            format!("echo x > {profil}/memories/MEMORY.md"),
            format!("git -C {projekt} reset --hard"),
        ] {
            let wynik = hak_panelu("terminal", json!({"command":cmd}));
            assert_eq!(akcja(&wynik), "block", "{cmd}: {wynik}");
        }
        for cmd in [
            format!("rm {w}/out/a.txt"),
            format!("echo nowe > {w}/out/a.txt"),
            format!("echo x >> {projekt}/.git/config"),
        ] {
            let wynik = hak_panelu("terminal", json!({"command":cmd}));
            assert!(wynik.is_null(), "{cmd}: {wynik}");
        }
        let ssh = s.dom.join(".ssh/config");
        let chroniony = ssh.clone();
        s.zwrotny("hermes_pyta_o_zapis", move |a| json!(a[0] == json!(chroniony)));
        for (plik, oczekiwana) in [
            (ssh, "block"),
            (p.projekt.join("AGENTS.md"), ""),
            (p.profil.join("memories/MEMORY.md"), ""),
        ] {
            let wynik = hak_panelu("write_file", json!({"path":plik, "content":"nowa treść\n"}));
            assert_eq!(akcja(&wynik), oczekiwana, "{plik:?}: {wynik}");
        }
    });
}

#[test]
fn panel_szesc_decyzji_smart_bez_czekania_na_czlowieka() {
    panel(|s, p| {
        let stan = smart(s, "approve");
        s.ustaw("hermes_zapyta", json!([SESJA_PANELU, "terminal", "opis Hermesa"]));
        let w = posix(&p.roboczy);
        for cmd in [
            format!("rm -r {w}/out/stare"),
            format!("find {w}/out -name '*.tmp' -delete"),
            "pkill -9 -f chromium".to_owned(),
            "python3 -c 'print(1)'".to_owned(),
            format!("sqlite3 {}/baza/dane.db 'DROP TABLE x'", posix(&p.profil)),
            format!("git -C {} reset --hard", posix(&p.klon)),
        ] {
            for (werdykt, oczekiwana) in [("approve", ""), ("deny", "block"), ("escalate", "block")] {
                stan.werdykt.set(werdykt);
                let wynik = hak_panelu("terminal", json!({"command":cmd}));
                assert_eq!(akcja(&wynik), oczekiwana, "{cmd}, {werdykt}: {wynik}");
                assert_eq!(stan.ocenione.borrow_mut().pop().as_deref(), Some(cmd.as_str()));
                let zgoda = stan.przepuszczone.borrow_mut().pop();
                assert_eq!(zgoda, (werdykt == "approve").then(|| json!([SESJA_PANELU, "terminal"])));
            }
        }
    });
}

#[test]
fn auto_smart_approve_przepuszcza_w_hermesie() {
    scenariusz("", |s| {
        let smart = smart(s, "approve");
        let w = terminal("rm -r build/stare");
        assert!(w.is_null(), "{w}");
        assert_eq!(*smart.przepuszczone.borrow(), [json!(["panel", "recursive delete"])]);
        assert_eq!(*smart.ocenione.borrow(), ["rm -r build/stare"]);
        let w = hak("execute_code", json!({"code": "print(1)\nprint(2)"}));
        assert!(w.is_null(), "{w}");
        assert_eq!(
            smart.ocenione.borrow().last().unwrap(),
            "execute_code <<'PY'\nprint(1)\nprint(2)\nPY"
        );
        assert_eq!(
            *smart.przepuszczone.borrow().last().unwrap(),
            json!(["panel", "execute_code"])
        );
    });
}

#[test]
fn auto_smart_bez_zgody_to_blokada_od_razu() {
    assert!(BEZ_ZGODY.contains("nie prosisz o nią właściciela"));
    for (werdykt, powod) in [("deny", "uznał"), ("escalate", "nie ocenił"), ("brak", "nie ocenił")] {
        for (narzedzie, args) in [
            ("terminal", json!({"command": "rm -r build/stare"})),
            (
                "execute_code",
                json!({"code": "import shutil\nshutil.rmtree('build/stare')"}),
            ),
        ] {
            scenariusz(&format!("smart {werdykt} {narzedzie}"), |s| {
                let smart = smart(s, werdykt);
                s.ustaw("ast", ast_kasowania("shutil.rmtree", "build/stare"));
                let w = hak(narzedzie, args);
                assert_eq!(akcja(&w), "block", "{w}");
                let tekst = komunikat(&w);
                assert!(tekst.contains(powod) && tekst.contains("jednym zdaniem"), "{w}");
                // Po odmowie agent nie prosi właściciela o odblokowanie kroku.
                assert!(tekst.ends_with(BEZ_ZGODY.trim()), "{w}");
                assert!(!tekst.contains(['—', '–']), "{w}");
                assert!(smart.przepuszczone.borrow().is_empty());
            });
        }
    }
}

#[test]
fn auto_platnosc_jedyna_prosba() {
    scenariusz("", |s| {
        let smart = smart(s, "escalate");
        let (w1, w2) = (terminal(PLATNOSC), terminal(PLATNOSC));
        assert_eq!(akcja(&w1), "approve", "{w1}");
        assert!(komunikat(&w1).contains("płatność albo zakup"), "{w1}");
        // „Zawsze” nie zapamięta zgody na płatność.
        assert_ne!(w1["rule_key"], w2["rule_key"]);
        // Hermes nie pyta drugi raz.
        let zgoda = json!(["panel", "recursive delete"]);
        assert_eq!(*smart.przepuszczone.borrow(), [zgoda.clone(), zgoda]);
        smart.werdykt.set("deny");
        let w = terminal(PLATNOSC);
        assert_eq!(akcja(&w), "block", "{w}");
        smart.werdykt.set("approve");
        let w = terminal(PLATNOSC);
        assert!(w.is_null(), "{w}");
    });
}

/// Neon, cały kod (zgody 4): zgodę dla Hermesa wtyczka zapisuje, zanim człowiek odpowie, i Hermes pamięta ją do końca
/// sesji. Po `/tryb pytaj` albo `/tryb projekt` o kod i o groźne polecenie pyta więc wtyczka.
#[test]
fn zgoda_z_trybu_auto_nie_wylacza_pytan_po_zmianie_trybu() {
    scenariusz("", |s| {
        let smart = smart(s, "approve");
        s.ustaw("hermes_pyta_o_kod", json!(true));
        let wydane = smart.przepuszczone.clone();
        s.zwrotny("hermes_zapyta", move |args| {
            let klucz = if args[0].as_str().unwrap().ends_with("terminal") {
                "recursive delete"
            } else {
                "execute_code"
            };
            let wydana = wydane.borrow().contains(&json!(["panel", klucz]));
            if args[0].as_str().unwrap().starts_with("zgoda:") && !wydana {
                return Value::Null;
            }
            json!(["panel", klucz, "opis Hermesa"])
        });
        let kod = || hak("execute_code", json!({"code": "print(1)"}));
        let kasuj = || terminal("rm -r build/stare");
        // Hermes zapyta sam: wtyczka milczy.
        s.tryb("pytaj");
        assert!(kod().is_null());
        s.tryb("projekt");
        assert!(kasuj().is_null());
        // Właściciel dostaje prośbę o płatność w kodzie; zgoda dla Hermesa jest już zapisana, choćby odmówił.
        s.tryb("auto");
        smart.werdykt.set("escalate");
        let w = hak(
            "execute_code",
            json!({"code": "import stripe\nstripe.checkout.Session.create()"}),
        );
        assert_eq!(akcja(&w), "approve", "{w}");
        smart.werdykt.set("approve");
        assert!(kasuj().is_null());
        assert_eq!(smart.przepuszczone.borrow().len(), 2);
        for tryb in ["pytaj", "projekt"] {
            s.tryb(tryb);
            for w in [kod(), kasuj()] {
                assert_eq!(akcja(&w), "approve", "{tryb}: {w}");
            }
            assert!(komunikat(&kasuj()).contains("opis Hermesa"));
        }
        // YOLO przepuszcza jak dotąd.
        s.ustaw("yolo", json!(true));
        assert!(kasuj().is_null());
    });
}

/// Zakup z terminala w rozmowie z właścicielem idzie bez pytania, niszczące dalej nie.
#[test]
fn auto_platnosc_na_polecenie_bez_prosby() {
    scenariusz("", |s| {
        let smart = smart(s, "escalate");
        utworz(&s.dane.join("jarvo/konfig/platnosci-na-polecenie"), "");
        let w = terminal(PLATNOSC);
        assert!(w.is_null(), "{w}");
        smart.werdykt.set("deny");
        let w = terminal(PLATNOSC);
        assert_eq!(akcja(&w), "block", "{w}");
    });
}

#[test]
fn auto_strazniki_przed_smart_i_tryby_z_pytaniem_bez_zmian() {
    scenariusz("", |s| {
        let smart = smart(s, "approve");
        let w = terminal(format!("rm -rf '{}'", s.dom.display()));
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(smart.ocenione.borrow().is_empty());
        // YOLO: Hermes przepuszcza sam, nie pytamy modelu.
        s.ustaw("yolo", json!(true));
        let w = terminal("rm -r build/stare");
        assert!(w.is_null(), "{w}");
        assert!(smart.ocenione.borrow().is_empty());
        s.ustaw("yolo", json!(false));
        s.ustaw("hermes_niebezpieczne", json!(true));
        // W tych trybach pyta Hermes.
        for tryb in ["pytaj", "projekt"] {
            s.tryb(tryb);
            let w = terminal("rm -r build/stare");
            assert!(w.is_null(), "{tryb}: {w}");
        }
        assert!(smart.ocenione.borrow().is_empty());
    });
}

#[test]
fn auto_zapis_o_ktory_hermes_pyta_czlowieka_blokada_z_rada() {
    scenariusz("", |s| {
        let ssh = s.dom.join(".ssh").join("config");
        let pytany = ssh.clone();
        s.zwrotny("hermes_pyta_o_zapis", move |args| {
            json!(Path::new(args[0].as_str().unwrap()) == pytany)
        });
        let zapis_ssh = json!({"path": ssh, "content": "Host x\n"});
        s.tryb("auto");
        let w = hak("write_file", zapis_ssh.clone());
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("co i gdzie ma wkleić"), "{w}");
        // W trybie projekt pyta sam Hermes.
        s.tryb("projekt");
        let w = hak("write_file", zapis_ssh);
        assert!(w.is_null(), "{w}");

        s.ustaw("hermes_pyta_o_instrukcje", json!(true));
        let latka = json!({"path": s.proj.join("AGENTS.md"), "old_string": "a", "new_string": "b"});
        s.tryb("auto");
        let w = hak("patch", latka.clone());
        assert_eq!(akcja(&w), "block", "{w}");
        s.tryb("projekt");
        let w = hak("patch", latka);
        assert!(w.is_null(), "{w}");
    });
}

/// 29.11 Jarvo czekał 13 min na zgodę, bo Hermes nie rozebrał cudzysłowów w długim poleceniu z heredokiem.
#[test]
fn polecenie_nieczytelne_dla_hermesa_blokada_z_rada_zamiast_zgody() {
    scenariusz("", |s| {
        s.zwrotny("hermes_nieczytelne", |args| {
            json!(args[0].as_str().unwrap().contains("python3 - <<"))
        });
        // Kod z heredoca ma błąd składni, więc adapter nie oddaje rozbioru.
        s.ustaw("ast", Value::Null);
        s.tryb("auto");
        let w = terminal("curl -sL https://example.com -o /tmp/a.html\npython3 - <<'PY'\nprint(\"x')\nPY");
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("write_file"), "{w}");
        assert!(komunikat(&w).contains("po ścieżce"), "{w}");
        assert!(komunikat(&w).ends_with(BEZ_ZGODY.trim()), "{w}");
        let w = terminal("ls -la");
        assert!(w.is_null(), "{w}");
    });
}
