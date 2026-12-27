use super::*;

const LATA: &str = "*** Begin Patch\n*** Update File: src/a.py\n@@\n-a\n+b\n*** Add File: src/nowy.py\n+x = 1\n*** Delete File: src/stary.py\n*** End Patch\n";

fn lata_poza(s: &Sr) -> String {
    format!(
        "*** Begin Patch\n*** Update File: src/a.py\n@@\n-a\n+b\n*** Add File: {}\n+x\n*** End Patch",
        s.poza.join("obcy.py").display()
    )
}

// Kolejne kolumny: pytaj, projekt, auto, pełny bez YOLO.
type Decyzje = [&'static str; 4];
const ZAPIS: Decyzje = ["approve", "", "", ""];
const PYTA: Decyzje = ["approve", "approve", "", "approve"];
const PRZEPUSZCZA: Decyzje = [""; 4];

fn przypadki(s: &Sr) -> Vec<(&'static str, Value, Decyzje)> {
    let plik = |p: PathBuf| json!({"path": p, "content": "x"});
    let zmiana = |p: PathBuf| json!({"path": p, "old_string": "a", "new_string": "b"});
    let mut lista = vec![
        ("write_file", plik(s.proj.join("b.txt")), ZAPIS),
        ("write_file", plik("src/b.txt".into()), ZAPIS),
        ("write_file", plik(s.poza.join("b.txt")), PYTA),
        ("write_file", plik(s.misje.join("Z-1/MISSION.md")), ZAPIS),
        ("write_file", plik(s.wiedza.join("user/USER.md")), ZAPIS),
        ("patch", zmiana(s.proj.join("a.txt")), ZAPIS),
        ("patch", zmiana(s.poza.join("a.txt")), PYTA),
        ("patch", json!({"mode": "patch", "patch": LATA}), ZAPIS),
        ("patch", json!({"mode": "patch", "patch": lata_poza(s)}), PYTA),
        ("patch", json!({"patch": lata_poza(s)}), PYTA),
        ("execute_code", json!({"code": "print(1)\nprint(2)"}), PYTA),
        (
            "process_manage",
            json!({"action": "kill", "session_id": "proc_1"}),
            PYTA,
        ),
        (
            "process_manage",
            json!({"action": "poll", "session_id": "proc_1"}),
            PRZEPUSZCZA,
        ),
        (
            "cronjob_manage",
            json!({"action": "create", "schedule": "every 1h", "prompt": "x"}),
            PYTA,
        ),
        ("cronjob_manage", json!({"action": "list"}), PRZEPUSZCZA),
        ("read_file", json!({"path": s.poza.join("x")}), PRZEPUSZCZA),
        ("web_search", json!({"query": "rm -rf"}), PRZEPUSZCZA),
    ];
    let poza = s.poza.display();
    let x = s.poza.join("x.txt");
    let b = s.poza.join("b.txt");
    for (cmd, decyzje) in [
        ("ls -la && git status && cat a.txt | grep -n a | wc -l", PRZEPUSZCZA),
        ("sed -n '1,20p' a.txt; sed 's/a/b/g' a.txt", PRZEPUSZCZA),
        ("find . -name '*.py' -type f", PRZEPUSZCZA),
        ("ls > /dev/null 2>&1; echo ok >&2", PRZEPUSZCZA),
        ("python3 --version", PRZEPUSZCZA),
        ("npm install", PYTA),
        ("git commit -m 'zmiana'", PYTA),
        ("git -c core.pager=cat log", PYTA),
        ("find . -name '*.tmp' -delete", PYTA),
        ("mkdir -p build && touch build/x.txt", ZAPIS),
        ("echo hej > notatka.txt && echo dwa >> notatka.txt", ZAPIS),
        ("rm -f src/*.tmp a.txt", ZAPIS),
        ("rmdir -p src/a/b", ZAPIS),
        ("sed -i 's/a/b/' a.txt", ZAPIS),
        ("sed 's/a/b/w wynik.txt' a.txt", PYTA),
        ("echo x | tee -a log.txt", ZAPIS),
        ("cat > raport.md <<'EOF'\n# Raport\nrm -rf /\nEOF", ZAPIS),
        ("mkdir -p src/{a,b}/c src/{1..3}", ZAPIS),
        ("echo \"$(whoami)\" > kto.txt", PYTA),
        ("OUT=build/out; mkdir -p \"$OUT\" && touch $OUT/x", ZAPIS),
        ("touch $NIEZNANA_ZM/x", PYTA),
        ("echo 'bez końca", PYTA),
        (&format!("mkdir -p '{}/Z-1/out'", s.misje.display()), ZAPIS),
        (&format!("echo hej > '{}'", x.display()), PYTA),
        (&format!("cp '{}' src/", s.poza.join("zrodlo.txt").display()), ZAPIS),
        (&format!("cp a.txt '{}'", b.display()), PYTA),
        (&format!("cp -t '{poza}' a.txt"), PYTA),
        (&format!("mv '{}' .", x.display()), PYTA),
        (
            &format!("sed -i.bak -e 's/a/b/' '{}'", s.poza.join("x").display()),
            PYTA,
        ),
        (&format!("echo x | tee '{}'", s.poza.join("log.txt").display()), PYTA),
        (&format!("sort a.txt -o '{}'", b.display()), PYTA),
        (&format!("touch {{x.txt,'{poza}'/y.txt}}"), PYTA),
        (&format!("rm {{-f,'{poza}'/w.txt}}"), PYTA),
    ] {
        lista.push(("terminal", json!({"command": cmd}), decyzje));
    }
    lista
}

#[test]
fn tryb_razy_narzedzie() {
    scenariusz("", |s| {
        let tabela = przypadki(s);
        for (i, tryb) in ["pytaj", "projekt", "auto", "pelny"].into_iter().enumerate() {
            s.tryb(tryb);
            for (nazwa, args, decyzje) in &tabela {
                let w = hak(nazwa, args.clone());
                assert_eq!(akcja(&w), decyzje[i], "{tryb}: {nazwa} {args}: {w}");
                if decyzje[i] == "approve" {
                    assert!(komunikat(&w).starts_with("jarvo-zgody (tryb "));
                    assert!(
                        w["rule_key"]
                            .as_str()
                            .unwrap()
                            .starts_with(&format!("jarvo-zgody:{nazwa}:"))
                    );
                }
            }
        }
    });
}

fn tryb() -> Value {
    dyspozytor("tryb_zgod", &[Value::Null]).unwrap()
}

#[test]
fn domyslny_tryb_auto_bez_prosb() {
    scenariusz("", |s| {
        s.start(json!({}));
        assert_eq!(tryb(), json!(["auto", "domyślny"]));
        assert!(zapis(s.poza.join("x.txt")).is_null());
        assert!(
            terminal(format!(
                "cp a.txt '{}' && ffmpeg -y -i a.png out.mp4",
                s.poza.join("b.txt").display()
            ))
            .is_null()
        );
        assert!(hak("execute_code", json!({"code": "print(1)"})).is_null());
        assert!(
            hak(
                "cronjob_manage",
                json!({"action":"create", "schedule":"every 1h", "prompt":"x"})
            )
            .is_null()
        );
    });
}

#[test]
fn rutyny_bez_prob_i_kopii() {
    scenariusz("", |s| {
        s.tryb("auto");
        let cron = s.home.join("cron");
        fs::create_dir(&cron).unwrap();
        let jobs = json!({"jobs":[{"id":"lowca-sygnaly", "name":"Łowca: raport sygnałów", "enabled":false, "state":"paused"}]});
        fs::write(cron.join("jobs.json"), jobs.to_string()).unwrap();
        let nowa = |nazwa: &str, plan: &str| {
            hak(
                "cronjob_manage",
                json!({"action":"create", "name":nazwa, "schedule":plan, "prompt":"x"}),
            )
        };
        let w = hak("cronjob_manage", json!({"action":"run", "job_id":"lowca-sygnaly"}));
        assert_eq!(akcja(&w), "block");
        assert!(komunikat(&w).contains("Aktualizacji"));
        let w = nowa("łowca: raport sygnałów", "35 8 * * *");
        assert_eq!(akcja(&w), "block");
        assert!(komunikat(&w).contains("job_id=lowca-sygnaly") && komunikat(&w).contains("wstrzymana"));
        assert_eq!(akcja(&nowa("test-raport-rano", "in 1m")), "block");
        assert!(nowa("Łowca: przypomnienie o skrzynkach", "0 9 * * *").is_null());
        assert!(hak("cronjob_manage", json!({"action":"resume", "job_id":"lowca-sygnaly"})).is_null());
    });
}

/// Przegląd 323 (Neon 6): gdy przez chwilę nie da się sprawdzić pliku, działa ostatni znany tryb, a bez niego „pytaj”.
#[cfg(unix)]
#[test]
fn tryb_z_pliku_po_bledzie_sprawdzenia() {
    scenariusz("", |s| {
        s.start(json!({}));
        let tryb = || dyspozytor("tryb_zgod", &[json!(s.home)]).unwrap()[0].clone();
        let stan: PathBuf = serde_json::from_value(dyspozytor("sciezka_stanu", &[json!(s.home)]).unwrap()).unwrap();
        fs::create_dir_all(stan.parent().unwrap()).unwrap();
        let _ = fs::remove_file(&stan);
        // dowiązanie do samego siebie: błąd inny niż brak pliku
        let zepsuj = || std::os::unix::fs::symlink(&stan, &stan).unwrap();
        zepsuj();
        assert_eq!(tryb(), "pytaj", "nie wiadomo, co ustawił właściciel");
        fs::remove_file(&stan).unwrap();
        fs::write(&stan, r#"{"tryb": "projekt"}"#).unwrap();
        assert_eq!(tryb(), "projekt");
        fs::remove_file(&stan).unwrap();
        zepsuj();
        assert_eq!(tryb(), "projekt");
        fs::remove_file(&stan).unwrap();
        assert_eq!(tryb(), "auto", "bez pliku domyślny");
    });
}

/// Neon, cały kod (zgody 7): chwilowy błąd odczytu nie zamienia ustawionego trybu na „auto” aż do restartu.
#[cfg(unix)]
#[test]
fn tryb_z_pliku_po_bledzie_odczytu() {
    use std::os::unix::fs::PermissionsExt;
    scenariusz("", |s| {
        s.start(json!({}));
        let tryb = || dyspozytor("tryb_zgod", &[json!(s.home)]).unwrap()[0].clone();
        assert_eq!(tryb(), "auto", "bez pliku domyślny");
        let stan: PathBuf = serde_json::from_value(dyspozytor("sciezka_stanu", &[json!(s.home)]).unwrap()).unwrap();
        fs::create_dir_all(stan.parent().unwrap()).unwrap();
        let prawa = |tryb: u32| fs::set_permissions(&stan, fs::Permissions::from_mode(tryb)).unwrap();
        fs::write(&stan, r#"{"tryb": "projekt"}"#).unwrap();
        prawa(0);
        assert_eq!(tryb(), "pytaj", "plik jest, ale nieczytelny");
        prawa(0o600);
        assert_eq!(tryb(), "projekt");
        // zmieniony plik chwilowo nieczytelny: ostatni znany tryb
        fs::write(&stan, r#"{"tryb": "auto", "zmieniono": "x"}"#).unwrap();
        prawa(0);
        assert_eq!(tryb(), "projekt");
        prawa(0o600);
        assert_eq!(tryb(), "auto");
        fs::write(&stan, "popsuty").unwrap();
        assert_eq!(tryb(), "auto", "treść bez trybu: domyślny jak dotąd");
    });
}

/// Neon, cały kod (zgody 14): profil podaje Hermes, a zmienna `HERMES_HOME` bywa pusta.
#[test]
fn kopia_rutyny_zablokowana_bez_zmiennej_hermes_home() {
    z_env("", &[("HERMES_HOME", "")], |s| {
        s.ustaw("hermes_home", json!(s.home));
        s.tryb("auto");
        let cron = s.home.join("cron");
        fs::create_dir(&cron).unwrap();
        fs::write(
            cron.join("jobs.json"),
            r#"{"jobs":[{"id":"r1", "name":"Raport poranny"}]}"#,
        )
        .unwrap();
        let nowa = |nazwa: &str| {
            let args = json!({"action":"create", "name":nazwa, "schedule":"0 8 * * *", "prompt":"x"});
            hak("cronjob_manage", args)
        };
        let w = nowa("Raport poranny");
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("job_id=r1"), "{w}");
        let w = nowa("Raport wieczorny");
        assert!(w.is_null(), "{w}");
    });
}

#[test]
fn auto_zostawia_strazniki() {
    scenariusz("", |s| {
        s.tryb("auto");
        assert_eq!(akcja(&zapis(s.home.join("config.yaml"))), "block");
        assert!(zapis(s.proj.join("SOUL.md")).is_null());
        assert!(terminal(format!("echo x >> '{}'", s.proj.join(".git/config").display())).is_null());
        assert_eq!(akcja(&terminal(format!("rm -rf '{}'", s.dom.display()))), "block");
        let tap = json!({"phone":"first", "cmd":"tap", "args":{"text":"Continue"}, "confirm":true});
        assert!(hak("mcp__phone__act", tap).is_null());
        let zakup = json!({"cmd":"tap", "args":{"text":"Kup teraz"}, "confirm":true});
        assert_eq!(akcja(&hak("mcp__phone__act", zakup)), "approve");
        let usun = json!({"steps":[{"cmd":"tap", "text":"Usuń konto", "confirm":true}]});
        assert_eq!(akcja(&hak("mcp__phone__batch", usun)), "approve");
    });
}

#[test]
fn auto_pozwala_na_brudnopis_i_home_ale_nie_kod_floty() {
    scenariusz("", |s| {
        s.tryb("auto");
        for rel in [
            "cache/scratch/gpu_audyt.py",
            "home/notatki.txt",
            "workspace/a.md",
            "plans/plan.md",
        ] {
            let plik = s.home.join(rel);
            fs::create_dir_all(plik.parent().unwrap()).unwrap();
            assert!(zapis(plik).is_null(), "{rel}");
        }
        let cache = s.dane.join("profiles/jarvo-web/cache");
        fs::create_dir_all(&cache).unwrap();
        assert!(zapis(cache.join("x.py")).is_null());
        assert!(
            terminal(format!(
                "python3 a.py > '{}'",
                s.home.join("cache/scratch/wynik.json").display()
            ))
            .is_null()
        );
        assert!(zapis(s.home.join(".env")).is_null());
        for rel in ["plugins/jarvo-zgody/__init__.py", "skills/x/SKILL.md"] {
            let plik = s.home.join(rel);
            fs::create_dir_all(plik.parent().unwrap()).unwrap();
            assert_eq!(akcja(&zapis(plik)), "block", "{rel}");
        }
    });
}

#[test]
fn bez_czlowieka_zapis_poza_zablokowany() {
    for k in KONTEKSTY {
        scenariusz(k, |s| {
            let w = zapis(s.poza.join("x.txt"));
            assert_eq!(akcja(&w), "block");
            assert!(komunikat(&w).contains("bez człowieka"));
            assert_eq!(
                komunikat(&w).contains("kanban_block(kind=\"needs_input\""),
                k == "kanban"
            );
            let polecenia = [
                terminal(format!("touch '{}'", s.poza.join("y.txt").display())),
                terminal(format!("mv '{}' out/", s.poza.join("zdjecie.png").display())),
                hak("patch", json!({"mode":"patch", "patch":lata_poza(s)})),
                hak("execute_code", json!({"code":"print(1)"})),
                hak(
                    "cronjob_manage",
                    json!({"action":"create", "schedule":"every 1h", "prompt":"x"}),
                ),
                zapis(s.home.join("config.yaml")),
            ];
            for wynik in polecenia {
                assert_eq!(akcja(&wynik), "block", "{k}: {wynik}");
            }
        });
    }
}

#[test]
fn bez_czlowieka_skarbiec_misje_i_karta_przechodza() {
    for k in KONTEKSTY {
        scenariusz(k, |s| {
            assert!(zapis(s.wiedza.join("skrzynka/x.md")).is_null());
            assert!(zapis(s.misje.join("INDEX.md")).is_null());
            let m = s.misje.display();
            assert!(terminal(format!("mkdir -p '{m}/m1' && echo x > '{m}/m1/raport.md'")).is_null());
            assert!(terminal("npm test").is_null());
            assert!(terminal("touch $NIEZNANA_ZM/x").is_null());
            assert!(hak("process_manage", json!({"action":"kill", "session_id":"proc_1"})).is_null());
            if k == "kanban" {
                assert!(zapis(s.ws.join("out/raport.md")).is_null());
                assert!(terminal("mkdir -p $HERMES_KANBAN_WORKSPACE/out && cat > out/a.md <<'EOF'\nx\nEOF").is_null());
                assert_eq!(akcja(&zapis(s.ws.join(".git/config"))), "block");
            }
        });
    }
}

#[test]
fn bez_czlowieka_folder_projektu_wedlug_trybu() {
    for k in ["cron", "q", "podagent"] {
        scenariusz(k, |s| {
            let plik = s.proj.join("src/x.py");
            assert!(zapis(&plik).is_null());
            s.tryb("pytaj");
            assert_eq!(akcja(&zapis(&plik)), "block");
        });
    }
}

#[test]
fn bez_czlowieka_nigdy_approve() {
    for k in KONTEKSTY {
        scenariusz(k, |s| {
            let tabela = przypadki(s);
            for tryb in ["pytaj", "projekt", "pelny"] {
                s.tryb(tryb);
                s.ustaw("yolo", json!(false));
                for (nazwa, args, _) in &tabela {
                    assert_ne!(
                        akcja(&hak(nazwa, args.clone())),
                        "approve",
                        "{k}: {tryb}, {nazwa} {args}"
                    );
                }
                s.ustaw("yolo", json!(true));
                assert_eq!(akcja(&zapis(s.poza.join("x"))), "block");
            }
        });
    }
}

#[test]
fn gdy_czlowiek_znika_w_trakcie_oceny_zgoda_zmienia_sie_w_blokade() {
    z_env("", &[("HERMES_HOME", "{tmp}/dane/profiles/jarvo-web")], |s| {
        s.tryb("pytaj");
        fs::create_dir(s.dane.join("profiles/jarvo-web")).unwrap();
        let n = Rc::new(std::cell::Cell::new(0));
        let licznik = n.clone();
        s.zwrotny("ktos_odpowie", move |_| {
            licznik.set(licznik.get() + 1);
            json!(licznik.get() == 1)
        });
        let w = zapis("x");
        assert_eq!(akcja(&w), "block");
        assert!(komunikat(&w).contains("praca bez człowieka"));
        assert!(n.get() >= 2);
    });
}

#[test]
fn blad_lacznika_przerywa_ocene_i_nie_ujawnia_argumentow() {
    scenariusz("", |s| {
        s.odpowiedzi
            .borrow_mut()
            .insert("ktos_odpowie", Box::new(|_| Err("tajne-haslo-z-argumentow".into())));
        let blad = std::panic::catch_unwind(|| terminal("echo tajne-haslo-z-argumentow")).unwrap_err();
        assert!(!blad.is::<String>() && !blad.is::<&str>());
    });
}

#[test]
fn blad_w_srodku_oceny_przerywa_tylko_sprawdzane_wywolania() {
    scenariusz("", |s| {
        s.odpowiedzi
            .borrow_mut()
            .insert("terminal_cwd", Box::new(|_| Err("dysk".into())));
        assert!(std::panic::catch_unwind(|| zapis("a.txt")).is_err());
        assert!(std::panic::catch_unwind(|| terminal("ls")).is_err());
        assert!(hak("read_file", json!({"path":"a.txt"})).is_null());
    });
}

#[test]
fn brak_argumentow_i_polecenie_dluzsze_od_limitu() {
    scenariusz("", |_| {
        assert!(hak("write_file", Value::Null).is_null());
        assert!(hak("terminal", json!({"command":null})).is_null());
        assert_eq!(akcja(&terminal("x".repeat(100_001))), "approve");
    });
}

fn polecenie(arg: &str) -> String {
    dyspozytor("polecenie_tryb", &[json!(arg)])
        .unwrap()
        .as_str()
        .unwrap()
        .to_owned()
}

fn stan(s: &Sr) -> PathBuf {
    let p = dyspozytor("sciezka_stanu", &[json!(s.home)]).unwrap();
    let plik = s.home.join("plugin-data/jarvo-zgody/stan.json");
    assert_eq!(p, json!(plik));
    plik
}

// Odczyt w nowym procesie nie może skorzystać z pamięci sesji, która zapisała plik.
fn wznow(tryb: &str, zrodlo: &str, zmienna: &str) {
    let wynik = Command::new(env::current_exe().unwrap())
        .args(["--exact", std::thread::current().name().unwrap()])
        .env("JARVO_TRYB_ZGOD", zmienna)
        .env("TEST_TRYB", tryb)
        .env("TEST_ZRODLO", zrodlo)
        .output()
        .unwrap();
    let tekst = String::from_utf8_lossy(&wynik.stdout);
    assert!(wynik.status.success() && tekst.contains("1 passed"), "{tekst}");
}

fn wznowiony(s: &Sr) -> bool {
    if let Ok(oczekiwany) = env::var("TEST_TRYB") {
        s.tryb(&env::var("JARVO_TRYB_ZGOD").unwrap());
        assert_eq!(tryb(), json!([oczekiwany, env::var("TEST_ZRODLO").unwrap()]));
        true
    } else {
        false
    }
}

#[test]
fn polecenie_tryb_zmienia_stan_i_decyzje() {
    scenariusz("", |s| {
        if wznowiony(s) {
            return;
        }
        s.start(json!({}));
        let opis = polecenie("");
        for tekst in ["auto", "domyślny", "projekt"] {
            assert!(opis.contains(tekst), "{opis}");
        }
        let plik = s.proj.join("x.txt");
        assert!(zapis(&plik).is_null());
        assert!(polecenie("pytaj").starts_with("Tryb zgód: pytaj"));
        let dane: Value = serde_json::from_slice(&fs::read(stan(s)).unwrap()).unwrap();
        assert_eq!(dane["tryb"], "pytaj");
        assert_eq!(tryb(), json!(["pytaj", "/tryb"]));
        assert_eq!(akcja(&zapis(&plik)), "approve");
        wznow("pytaj", "plik", "");
        polecenie("Projekt");
        assert_eq!(tryb()[0], "projekt");
        assert!(zapis(plik).is_null());
    });
}

#[test]
fn pelny_nie_wlacza_yolo() {
    scenariusz("", |s| {
        s.start(json!({}));
        let odp = polecenie("pełny");
        assert!(odp.contains("/yolo") && odp.contains("sama go nie włącza"));
        assert_eq!(tryb(), json!(["auto", "domyślny"]));
        assert!(!stan(s).exists());
        assert!(polecenie("cokolwiek").starts_with("Użycie: /tryb"));
    });
}

#[test]
fn kolejnosc_zrodel_trybu() {
    scenariusz("", |s| {
        if wznowiony(s) {
            return;
        }
        assert_eq!(tryb(), json!(["projekt", "JARVO_TRYB_ZGOD"]));
        polecenie("pytaj");
        assert_eq!(tryb(), json!(["pytaj", "/tryb"]));
        fs::write(stan(s), json!({"tryb":"pelny"}).to_string()).unwrap();
        wznow("auto", "domyślny", "");
        wznow("projekt", "JARVO_TRYB_ZGOD", "projekt");
    });
}

#[test]
fn zmienna_trybu_czytana_raz() {
    z_env("", &[("JARVO_TRYB_ZGOD", "pelny")], |s| {
        s.tryb("pytaj");
        assert_eq!(tryb(), json!(["pytaj", "JARVO_TRYB_ZGOD"]));
    });
}

#[test]
fn tryb_osobno_dla_kazdego_profilu() {
    scenariusz("", |s| {
        polecenie("pytaj");
        let inny = s.dane.join("profiles/jarvo-web");
        fs::create_dir(&inny).unwrap();
        s.ustaw("hermes_home", json!(inny));
        s.start(json!({}));
        assert_eq!(tryb(), json!(["auto", "domyślny"]));
    });
}

#[test]
fn klucz_reguly_zalezy_od_pliku_polecenia_i_folderu() {
    scenariusz("", |s| {
        let a = s.poza.join("a.txt");
        let plik = zapis(&a);
        let k = &plik["rule_key"];
        assert_eq!(
            k,
            &hak("write_file", json!({"path":a, "content":"inna treść"}))["rule_key"]
        );
        assert_ne!(k, &zapis(s.poza.join("b.txt"))["rule_key"]);
        let npm = terminal("npm install");
        let t = npm["rule_key"].as_str().unwrap();
        assert_ne!(t, terminal("npm install lodash")["rule_key"]);
        assert!(!t.contains("npm"));
        fs::create_dir(s.poza.join("sub")).unwrap();
        s.ustaw("terminal_cwd", json!(s.poza));
        s.ustaw("baza", json!(s.poza));
        assert_ne!(t, terminal("npm install")["rule_key"]);
        let czesci: Vec<_> = t.split(':').collect();
        assert_eq!(&czesci[..2], &["jarvo-zgody", "terminal"]);
        assert_eq!(czesci.len(), 4);
        assert_eq!((czesci[2].len(), czesci[3].len()), (10, 16));
    });
}

#[test]
fn sekrety_w_komunikatach_zamaskowane() {
    scenariusz("", |_| {
        let token = format!("ghp_{}", "A1b2C3d4".repeat(5));
        for cmd in [
            "curl -H 'Authorization: Bearer abcdefghijklmnop123456' https://api.example.com",
            "API_KEY=supersekret123456789 npm run deploy",
            &format!("git push https://uzytkownik:{token}@github.com/x/y.git"),
            "mysql --password=haslo-bardzo-tajne -e 'select 1'",
        ] {
            let w = terminal(cmd);
            assert_eq!(akcja(&w), "approve");
            for sekret in [
                "abcdefghijklmnop123456",
                "supersekret123456789",
                &token,
                "haslo-bardzo-tajne",
            ] {
                assert!(!komunikat(&w).contains(sekret));
            }
            assert!(komunikat(&w).contains("***"));
        }
    });
}

#[test]
fn sztuczki_powloki_pytaja_w_trybie_projekt() {
    scenariusz("", |_| {
        for cmd in [
            "LESSOPEN='|rm -rf ~ %s' less a.txt",
            "GIT_PAGER='rm -rf ~' git log",
            "HOME=/x git status",
            "PATH=.:$PATH; ls",
            "export LD_PRELOAD=./zly.so && cat a.txt",
            "CDPATH=/; cd tmp && rm -f x",
            "set -a; LESSOPEN='|x %s'; less a.txt",
            "IFS=/; x=a/b; touch $x",
            "tree -o raport.txt",
            "tree -ao raport.txt",
            "file -C -m magia",
            "history -w plik",
            "for f in *.md; do rm \"$f\"; done",
            "touch $USERPROFILE/x.txt",
        ] {
            assert_eq!(akcja(&terminal(cmd)), "approve", "{cmd}");
        }
    });
}

#[test]
fn zwykle_konstrukcje_bez_pytania() {
    scenariusz("", |_| {
        for cmd in [
            "set -euo pipefail; ls",
            "LANG=C ls -la",
            "[[ -f a.txt ]] && cat a.txt",
            "OUT=build; mkdir -p $OUT",
            "export X=1; echo $X",
        ] {
            assert!(terminal(cmd).is_null(), "{cmd}");
        }
    });
}

/// Neon, cały kod (zgody 11): dwie sesje zmieniają tryb naraz, a żadna nie dostaje błędu ani nie zostawia plików.
#[test]
fn rownoczesna_zmiana_trybu_w_wielu_sesjach() {
    scenariusz("", |s| {
        s.start(json!({}));
        let start = std::sync::Barrier::new(8);
        std::thread::scope(|watki| {
            for i in 0..8 {
                let (home, start) = (s.home.clone(), &start);
                watki.spawn(move || {
                    let _k = ustaw_zwrotny(Box::new(move |nazwa, _| {
                        Ok(if nazwa == "hermes_home" {
                            json!(home)
                        } else {
                            Value::Null
                        })
                    }));
                    start.wait();
                    for j in 0..40 {
                        let tryb = ["auto", "projekt", "pytaj"][(i + j) % 3];
                        let w = dyspozytor("polecenie_tryb", &[json!(tryb)]).unwrap();
                        assert!(w.as_str().unwrap().starts_with(&format!("Tryb zgód: {tryb}")), "{w}");
                    }
                });
            }
        });
        let stan: PathBuf = serde_json::from_value(dyspozytor("sciezka_stanu", &[json!(s.home)]).unwrap()).unwrap();
        let tresc = fs::read_to_string(&stan).unwrap();
        let zapisany: Value = serde_json::from_str(&tresc).unwrap();
        assert!(
            ["auto", "projekt", "pytaj"].contains(&zapisany["tryb"].as_str().unwrap()),
            "{tresc}"
        );
        assert_eq!(zapisany["przez"], "/tryb");
        assert_eq!(
            fs::read_dir(stan.parent().unwrap()).unwrap().count(),
            1,
            "bez plików tymczasowych"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&stan).unwrap().permissions().mode() & 0o777, 0o600);
        }
    });
}
