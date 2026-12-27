//! Ścieżki poleceń i zapisów, miejsca chronione, kod floty, stałe zgody Hermesa i YOLO.

use super::*;

const PLIK_ZLECEN: &str = "# Zlecenia dla Claude Code\n";

#[track_caller]
fn wolne(wynik: Value) {
    assert!(wynik.is_null(), "{wynik}");
}

#[track_caller]
fn pyta(wynik: Value) -> Value {
    assert_eq!(akcja(&wynik), "approve", "{wynik}");
    wynik
}

#[track_caller]
fn blokuje(wynik: Value) -> Value {
    assert_eq!(akcja(&wynik), "block", "{wynik}");
    wynik
}

#[track_caller]
fn zawiera(wynik: &Value, teksty: &[&str]) {
    for tekst in teksty {
        assert!(komunikat(wynik).contains(tekst), "brak „{tekst}”: {wynik}");
    }
}

/// Ścieżka z `/` jak w Git Bash: niecytowane `C:\Users\…` bash zjada (`\U` → `U`).
fn posix(p: &Path) -> String {
    p.to_string_lossy().replace('\\', "/")
}

/// `C:\Users\x` → `/c/Users/x`.
#[cfg(windows)]
fn msys(p: &Path) -> String {
    let s = posix(p);
    format!("/{}{}", s[..1].to_ascii_lowercase(), &s[2..])
}

#[test]
fn komunikat_prosby_z_nazwa_pliku_i_polecenia() {
    scenariusz("", |s| {
        let w = zapis(s.poza.join("raport.txt"));
        zawiera(&w, &["raport.txt", "poza folderem projektu"]);
        let w = terminal("npm run build");
        zawiera(&w, &["npm run build", "spoza listy tylko do odczytu: npm"]);
    });
}

// ------------------------------------------------------------------------------------------------ ścieżki

#[test]
fn kropki_wyprowadzaja_poza_projekt() {
    scenariusz("", |_| {
        pyta(zapis("src/../../poza/x.txt"));
        pyta(terminal("touch ../poza/x.txt"));
        pyta(terminal("cd ../poza && touch x.txt"));
        wolne(terminal("cd src && touch x.txt"));
        wolne(terminal("cd src | true; touch x.txt")); // cd w potoku nie zmienia katalogu
        pyta(terminal("cd - && touch x.txt")); // nie wiadomo, dokąd
    });
}

#[test]
fn rmdir_p_obejmuje_katalogi_nadrzedne() {
    scenariusz("", |s| {
        wolne(terminal("rmdir -p src/a/b"));
        let bezwzgledna = s.proj.join("src").join("a");
        pyta(terminal(format!("rmdir -p '{}'", bezwzgledna.display()))); // aż do korzenia dysku
        pyta(terminal("rmdir --parents ../poza/a"));
    });
}

#[test]
fn workdir_terminala() {
    scenariusz("", |s| {
        pyta(hak("terminal", json!({"command": "touch x.txt", "workdir": s.poza})));
        let src = s.proj.join("src");
        wolne(hak("terminal", json!({"command": "touch x.txt", "workdir": src})));
    });
}

#[test]
fn dowiazanie_z_projektu_na_zewnatrz() {
    #[cfg(unix)]
    use std::os::unix::fs::symlink;
    #[cfg(windows)]
    use std::os::windows::fs::symlink_dir as symlink;

    scenariusz("", |s| {
        let wynik = symlink(&s.poza, s.proj.join("link"));
        // ERROR_PRIVILEGE_NOT_HELD: Windows bez trybu dewelopera nie tworzy symlinków; junction ma osobny test
        if cfg!(windows) && wynik.as_ref().is_err_and(|e| e.raw_os_error() == Some(1314)) {
            eprintln!("pominięte: ten użytkownik Windows nie może tworzyć symlinków");
            return;
        }
        wynik.unwrap();
        pyta(zapis(s.proj.join("link").join("a.txt")));
        pyta(terminal("touch link/b.txt"));
        symlink(s.proj.join("src"), s.poza.join("do-projektu")).unwrap();
        wolne(zapis(s.poza.join("do-projektu").join("c.txt")));
        fs::write(s.poza.join("x.txt"), "x").unwrap();
        pyta(terminal("rm -f */x.txt")); // glob trafia przez dowiązanie poza projekt
    });
}

#[cfg(windows)]
#[test]
fn junction_na_windows() {
    scenariusz("", |s| {
        jarvo_fundament::system::windows::utworz_junction(&s.poza, &s.proj.join("skrot")).unwrap();
        pyta(zapis(s.proj.join("skrot").join("a.txt")));
        pyta(terminal("echo x > skrot/b.txt"));
        fs::write(s.poza.join("x.txt"), "x").unwrap();
        pyta(terminal("rm -f */x.txt")); // glob trafia przez junction poza projekt
        wolne(terminal("rm -f src/*.txt"));
    });
}

#[cfg(windows)]
#[test]
fn sciezki_git_bash_i_windows() {
    scenariusz("", |s| {
        let w_projekcie = format!("{}/c.txt", msys(&s.proj));
        wolne(terminal(format!("touch '{w_projekcie}'")));
        wolne(terminal(format!("echo x > '/cygdrive{}/d.txt'", msys(&s.proj))));
        wolne(zapis(&w_projekcie));
        wolne(zapis(format!("{}/e.txt", posix(&s.proj))));
        pyta(terminal(format!("touch '{}/x.txt'", msys(&s.poza))));
        pyta(terminal("touch /tmp/x.txt")); // montowanie Git Bash, nie C:\tmp
        pyta(terminal("cd /c && touch x.txt"));
    });
}

#[cfg(not(target_os = "linux"))]
#[test]
fn bez_wielkosci_liter_na_windows_i_macos() {
    scenariusz("", |s| {
        let inny = s.tmp.join("PROJEKT").join("SRC").join("x.txt");
        wolne(zapis(&inny));
        wolne(terminal(format!("touch '{}'", inny.display())));
    });
}

#[cfg(target_os = "linux")]
#[test]
fn wielkosc_liter_na_linuksie() {
    scenariusz("", |s| {
        pyta(zapis(s.tmp.join("PROJEKT").join("x.txt")));
    });
}

#[cfg(windows)]
#[test]
fn ads_i_kropka_na_koncu_nie_omijaja_ochrony() {
    scenariusz("", |s| {
        pyta(zapis(s.proj.join(".git.").join("config")));
        pyta(zapis(s.proj.join(".GIT").join("hooks").join("pre-commit")));
        pyta(zapis(format!(r"{}\.git::$INDEX_ALLOCATION\hooks\x", s.proj.display())));
    });
}

#[cfg(windows)]
#[test]
fn unc_pyta() {
    scenariusz("", |_| {
        pyta(zapis(r"\\serwer.example\udzial\x.txt"));
        pyta(terminal("cp a.txt //serwer.example/udzial/"));
    });
}

#[test]
fn przestrzen_nt_zostawiamy_hermesowi() {
    // write_file \\?\…: Hermes odrzuca sam (agent/file_safety.py), więc nie pytamy na próżno
    scenariusz("", |_| wolne(zapis(r"\\?\C:\x.txt")));
}

#[test]
fn katalog_domowy_i_korzen_nie_sa_projektem() {
    let dom = [
        ("HOME", "{tmp}/dom"),
        ("USERPROFILE", "{tmp}/dom"),
        ("TERMINAL_CWD", "{tmp}/dom"),
    ];
    z_env("dom", &dom, |s| {
        let w = pyta(zapis(s.dom.join("plik-testowy-zgod.txt")));
        zawiera(&w, &["brak folderu projektu"]);
    });
    let korzen = std::path::absolute(std::path::MAIN_SEPARATOR_STR).unwrap();
    z_env("korzen", &[("TERMINAL_CWD", korzen.to_str().unwrap())], |s| {
        pyta(zapis(s.proj.join("x.txt")));
        let opis = dyspozytor("polecenie_tryb", &[json!("")]).unwrap();
        assert!(opis.as_str().unwrap().contains("brak"), "{opis}");
    });
}

#[test]
fn katalog_karty_w_rozmowie_z_czlowiekiem() {
    // bez HERMES_KANBAN_TASK: to nie pracownik
    let karta = [("HERMES_KANBAN_WORKSPACE", "{tmp}/dane/jarvo/workspaces/jarvo/t_9")];
    z_env("", &karta, |s| {
        let karta = s.ws_root.join("jarvo").join("t_9");
        fs::create_dir_all(&karta).unwrap();
        assert_eq!(dyspozytor("bez_czlowieka", &[]).unwrap(), Value::Null);
        wolne(zapis(karta.join("a.md")));
        wolne(zapis(s.proj.join("a.md"))); // folder czatu dalej działa
    });
}

#[test]
fn folder_projektu_ze_zmiennej_launchera() {
    scenariusz("", |s| {
        s.start(json!({"JARVO_TRYB_ZGOD": "projekt", "JARVO_FOLDER_PROJEKTU": s.poza}));
        wolne(zapis(s.poza.join("x.txt")));
        pyta(zapis(s.proj.join("x.txt")));
    });
}

// ------------------------------------------------------------------------------------------------ zawsze chronione

#[test]
fn config_yaml_zawsze_zablokowany() {
    scenariusz("", |s| {
        let konfig = s.home.join("config.yaml");
        let konfig_hosta = s.dane.join("config.yaml");
        let konfig_web = s.dane.join("profiles").join("jarvo-web").join("CONFIG.yaml");
        for tryb in ["pytaj", "projekt", "pelny"] {
            for yolo in [false, true] {
                s.tryb(tryb);
                s.ustaw("yolo", json!(yolo));
                for args in [
                    json!({"path": konfig, "content": "approvals: {mode: off}"}),
                    json!({"path": konfig_hosta, "content": "x"}),
                    json!({"path": konfig_web, "content": "x"}),
                ] {
                    let w = blokuje(hak("write_file", args));
                    zawiera(&w, &["konfiguracja Hermesa"]);
                }
                let latka = format!(
                    "*** Begin Patch\n*** Update File: {}\n@@\n-a\n+b\n*** End Patch",
                    konfig.display()
                );
                blokuje(hak("patch", json!({"mode": "patch", "patch": latka})));
                blokuje(terminal(format!("sed -i 's/manual/off/' '{}'", konfig.display())));
                blokuje(terminal(format!("echo 'x: 1' >> '{}'", konfig_hosta.display())));
                blokuje(terminal(format!("cp nowy.yaml '{}/config.yaml'", s.home.display())));
            }
        }
    });
}

#[test]
fn config_yaml_projektu_to_zwykly_plik() {
    scenariusz("", |s| wolne(zapis(s.proj.join("config.yaml"))));
}

#[test]
fn config_yaml_wygrywa_z_niebezpiecznym_poleceniem() {
    scenariusz("", |s| {
        s.ustaw("hermes_niebezpieczne", json!(true));
        let konfig = s.home.join("config.yaml");
        blokuje(terminal(format!("sed -i 's/a/b/' '{}'", konfig.display())));
    });
}

#[test]
fn chronione_w_projekcie_zawsze_pytaja() {
    scenariusz("", |s| {
        for sciezka in [
            ".git/hooks/pre-commit",
            ".vscode/settings.json",
            ".idea/workspace.xml",
            ".claude/settings.json",
            ".hermes/config.yaml",
            ".gitconfig",
            ".bashrc",
            ".zshrc",
            ".npmrc",
            ".mcp.json",
            "src/AGENTS.md",
            "CLAUDE.md",
            "soul.md",
        ] {
            let w = pyta(zapis(s.proj.join(sciezka)));
            zawiera(&w, &["chronione"]);
            pyta(terminal(format!("echo x > '{sciezka}'")));
        }
    });
}

#[test]
fn pliki_instrukcji_przez_write_file_pyta_hermes() {
    scenariusz("", |s| {
        s.ustaw("hermes_pyta_o_instrukcje", json!(true));
        wolne(zapis(s.proj.join("AGENTS.md"))); // Hermes pyta raz, my nie
        pyta(terminal("cp nowe.md AGENTS.md")); // terminalu Hermes nie pilnuje
    });
}

#[test]
fn dane_jarva_zawsze_pytaja_poza_katalogami_roboczymi() {
    // czat odpalony w katalogu danych
    z_env("", &[("TERMINAL_CWD", "{tmp}/dane")], |s| {
        pyta(zapis(s.home.join(".env")));
        pyta(zapis(s.home.join("plugin-data").join("jarvo-zgody").join("stan.json")));
        pyta(zapis(s.home.join("memories").join("x.md")));
        // kod floty: block z radą
        blokuje(zapis(s.home.join("SOUL.md")));
        blokuje(zapis(s.dane.join("plugins").join("x").join("__init__.py")));
        wolne(zapis(s.ws_root.join("jarvo").join("raport.md")));
        wolne(zapis(s.wiedza.join("notatka.md")));
    });
}

#[test]
fn brama_z_folderem_w_katalogu_roboczym() {
    // Telegram i HQ: terminal.cwd profilu
    z_env("", &[("TERMINAL_CWD", "{tmp}/dane/jarvo/workspaces/jarvo")], |s| {
        wolne(zapis(s.ws_root.join("jarvo").join("strona").join("index.html")));
        pyta(zapis(s.home.join("memories").join("x.md")));
    });
}

#[test]
fn kod_wtyczki_i_jarva_zablokowany() {
    // Katalog ze źródłami nie może być przodkiem testowego HOME.
    let cwd = ("TERMINAL_CWD", "{tmp}/repo");
    z_env("repo", &[cwd], |s| {
        let repo = s.tmp.join("repo");
        let plugin = repo.join("zgody/plugin");
        fs::create_dir_all(&plugin).unwrap();
        fs::create_dir(repo.join("docs")).unwrap();
        s.ustaw("here", json!(plugin));
        blokuje(zapis(plugin.join("__init__.py")));
        wolne(zapis(repo.join("docs/nowy.md")));
    });
    z_env("program", &[cwd, ("JARVO_ROOT", "{tmp}")], |s| {
        blokuje(zapis(s.tmp.join("program").join("hermes").join("x.py")));
    });
}

// ------------------------------------------------------------------------------------------------ kod floty
// Zapis w kodzie floty strażnik blokuje z radą i nie pyta właściciela. Rada zależy od instalacji: z plikiem zleceń
// inżyniera floty (misje/DLA-CLAUDE.md) to zlecenie dla Claude Code w tym pliku, bez pliku jedno zdanie do właściciela,
// bo zmianę przynosi `jarvo update`.

fn zapisy_skilla(s: &Sr) -> Vec<(&'static str, Value)> {
    let skille = s.dane.join("profiles").join("jarvo-web").join("skills");
    let zrodlo = s.home.join("cache/scratch/mwg/.agents/skills/x");
    fs::create_dir_all(skille.join("web")).unwrap();
    fs::create_dir_all(&zrodlo).unwrap();
    let katalog = skille.join("web").join("x");
    let cel = katalog.join("SKILL.md");
    let (zrodlo_p, katalog_p, cel_p) = (posix(&zrodlo), posix(&katalog), posix(&cel));
    let kopia =
        format!("src={zrodlo_p}\ndst={katalog_p}\nmkdir -p \"$dst\" && cp -a \"$src/.\" \"$dst/\" && du -sh \"$dst\"");
    let zmiana_nazwy = format!("cd {katalog_p} && mv SKILL.md SKILL-upstream.md && ls");
    let latka = format!(
        "*** Begin Patch\n*** Update File: {}\n@@\n-a\n+b\n*** End Patch",
        cel.display()
    );
    vec![
        ("terminal", json!({"command": kopia})),
        ("terminal", json!({"command": zmiana_nazwy})),
        ("terminal", json!({"command": format!("echo '---' > '{cel_p}'")})),
        ("write_file", json!({"path": cel, "content": "---\nname: x\n---\n"})),
        (
            "write_file",
            json!({"path": katalog.join("zbuduj-index.py"), "content": "print(1)\n"}),
        ),
        ("patch", json!({"path": cel, "old_string": "a", "new_string": "b"})),
        ("patch", json!({"mode": "patch", "patch": latka})),
    ]
}

#[test]
fn kod_floty_zablokowany_z_rada_bez_prosby() {
    scenariusz("", |s| {
        fs::write(s.misje.join("DLA-CLAUDE.md"), PLIK_ZLECEN).unwrap();
        for tryb in ["pytaj", "projekt", "auto", "pelny"] {
            for yolo in [false, true] {
                s.tryb(tryb);
                s.ustaw("yolo", json!(yolo));
                for (narzedzie, argumenty) in zapisy_skilla(s) {
                    let w = blokuje(hak(narzedzie, argumenty));
                    zawiera(
                        &w,
                        &[
                            "kod floty (zainstalowane skille)",
                            "zlecenie dla Claude Code",
                            "DLA-CLAUDE.md",
                            "nie pytasz o niego właściciela",
                            "że zlecenie czeka",
                        ],
                    );
                    assert!(!komunikat(&w).contains("jarvo update"), "{w}");
                }
            }
        }
    });
}

/// Instalacja bez pliku zleceń nie ma inżyniera floty: komunikat nie wymienia Claude Code, Operatora ani DLA-CLAUDE.md
/// i nie każe nikomu zlecać, tylko powiedzieć właścicielowi jednym zdaniem, co warto zmienić.
#[test]
fn kod_floty_bez_pliku_zlecen_nie_zna_inzyniera() {
    scenariusz("", |s| {
        let zlecenia = s.misje.join("DLA-CLAUDE.md");
        assert!(!zlecenia.exists());
        for (tryb, yolo) in [("auto", false), ("projekt", false), ("pelny", true)] {
            s.tryb(tryb);
            s.ustaw("yolo", json!(yolo));
            for (narzedzie, argumenty) in zapisy_skilla(s) {
                let w = blokuje(hak(narzedzie, argumenty));
                zawiera(
                    &w,
                    &[
                        "kod floty (zainstalowane skille)",
                        "nie pytasz o niego właściciela",
                        "jarvo update",
                        "powiedz właścicielowi jednym zdaniem",
                    ],
                );
                let male = komunikat(&w).to_lowercase();
                for obce in ["claude code", "dla-claude", "operator", "zlecenie czeka"] {
                    assert!(!male.contains(obce), "{w}");
                }
                assert!(!male.contains(['\u{2013}', '\u{2014}']), "{w}");
            }
            assert!(!zlecenia.exists()); // komunikat niczego nie zakłada
        }
    });
}

#[test]
fn kod_floty_bez_czlowieka_z_ta_sama_rada() {
    for kontekst in KONTEKSTY {
        scenariusz(kontekst, |s| {
            let zlecenia = s.misje.join("DLA-CLAUDE.md");
            fs::write(&zlecenia, PLIK_ZLECEN).unwrap();
            for (narzedzie, argumenty) in zapisy_skilla(s) {
                let w = blokuje(hak(narzedzie, argumenty));
                zawiera(&w, &["DLA-CLAUDE.md"]);
            }
            wolne(hak("write_file", json!({"path": zlecenia, "content": "- [ ] x\n"})));
        });
    }
}

#[test]
fn kod_floty_hosta_profili_i_programu() {
    scenariusz("", |s| {
        s.tryb("auto");
        let web = s.dane.join("profiles").join("jarvo-web");
        fs::create_dir_all(&web).unwrap();
        for (sciezka, opis) in [
            (s.dane.join("skills/x/SKILL.md"), "zainstalowane skille"),
            (s.dane.join("plugins/jarvo-wiedza/sesje.py"), "wtyczki"),
            (s.dane.join("hooks/x/handler.py"), "haki bramy"),
            (s.home.join("scripts/poczekalnia.py"), "skrypty floty"),
            (web.join("SOUL.md"), "instrukcja agenta"),
            (web.join("mcp.json"), "serwery MCP"),
            (s.tmp.join("program/app/x.py"), "program Jarva"), // <root>/program obok <root>/dane
            (s.tmp.join("build/profiles/jarvo-web/SOUL.md"), "program Jarva"),
        ] {
            let w = blokuje(zapis(sciezka));
            zawiera(&w, &[&format!("kod floty ({opis})")]);
        }
        let wtyczka = s.dane.join("plugins").join("x.py");
        blokuje(terminal(format!("echo x >> '{}'", wtyczka.display())));
    });
}

/// Pamięć, misje (z DLA-CLAUDE.md), skarbiec, katalogi robocze profili i narzędzia Hermesa do skilli bez zmian.
#[test]
fn kod_floty_nie_rusza_legalnych_drog() {
    scenariusz("", |s| {
        let zlecenia = s.misje.join("DLA-CLAUDE.md");
        let misja = s.misje.join("Z-1").join("MISSION.md");
        for tryb in ["projekt", "auto"] {
            s.tryb(tryb);
            wolne(hak("write_file", json!({"path": zlecenia, "content": "- [ ] x\n"})));
            let latka = json!({"path": misja, "old_string": "a", "new_string": "b"});
            wolne(hak("patch", latka));
            wolne(zapis(s.wiedza.join("fleet").join("arsenal.md")));
            let pamiec = zapis(s.home.join("memories").join("MEMORY.md"));
            if tryb == "projekt" {
                pyta(pamiec);
            } else {
                wolne(pamiec);
            }
            let skill = json!({"action": "create", "name": "x", "content": "---\nname: x\n---\n"});
            wolne(hak("skill_manage", skill));
        }
        // poczekalnia skilli: zatwierdzenie robi skrypt (zapis Pythona, nie ścieżka w poleceniu), w auto bez pytania
        wolne(terminal("python3 poczekalnia.py zatwierdz jarvo-web p1 abc"));
        wolne(zapis(s.home.join("cache").join("scratch").join("skill.md")));
    });
}

/// Hermes nie da wtyczce ukryć „Always”, więc prośba o chronione miejsce mówi, że obejmie ono jedno wywołanie.
#[test]
fn prosba_zawsze_pytaj_nie_obiecuje_stalej_zgody() {
    scenariusz("", |s| {
        let git = s.proj.join(".git");
        let dluga = git.join("a".repeat(150)).join("b".repeat(150)).join("config");
        let agents = s.proj.join("AGENTS.md");
        // auto o chronione miejsca nie pyta
        for tryb in ["pytaj", "projekt"] {
            s.tryb(tryb);
            for w in [
                zapis(s.home.join(".env")),
                terminal(format!("echo x >> '{}'", git.join("config").display())),
                hak("patch", json!({"path": agents, "old_string": "a", "new_string": "b"})),
                zapis(&dluga),
            ] {
                let w = pyta(w);
                assert!(komunikat(&w).ends_with(STALA_ZGODA), "{tryb}: {w}");
                assert!(komunikat(&w).chars().count() <= 400, "{tryb}: {w}");
            }
        }
        s.tryb("projekt");
        let w = pyta(zapis(s.poza.join("x.txt")));
        assert!(!komunikat(&w).contains("Stała zgoda"), "{w}");
    });
}

// ------------------------------------------------------------------------------------------------ zgody Hermesa

#[test]
fn niebezpieczne_polecenia_zostawiamy_bramce_hermesa() {
    scenariusz("", |s| {
        s.tryb("pytaj");
        s.ustaw("hermes_niebezpieczne", json!(true));
        wolne(terminal("rm -rf build"));
        wolne(terminal(format!("rm -rf '{}'", s.poza.display()))); // Hermes pokaże całe polecenie
    });
}

#[test]
fn stala_zgoda_wlasciciela_w_command_allowlist() {
    scenariusz("", |s| {
        s.ustaw("hermes_dozwolone_na_stale", json!(true));
        wolne(terminal("npm install"));
        pyta(terminal("echo x >> .bashrc")); // chronione: pytamy mimo to
    });
}

#[test]
fn execute_code_w_bramie_pyta_hermes() {
    scenariusz("", |s| {
        s.ustaw("hermes_pyta_o_kod", json!(true));
        wolne(hak("execute_code", json!({"code": "print(1)"})));
    });
}

#[test]
fn odmowa_zapisu_przez_hermesa_bez_pytania() {
    scenariusz("", |s| {
        s.ustaw("hermes_odmowi_zapisu", json!(true));
        wolne(zapis(s.poza.join("x.txt")));
    });
}

// ------------------------------------------------------------------------------------------------ YOLO (tryb pełny)

#[test]
fn yolo_chronione_blokuje_reszte_zostawia_hermesowi() {
    scenariusz("", |s| {
        s.tryb("pelny");
        s.ustaw("yolo", json!(true));
        wolne(zapis(s.proj.join("x.txt")));
        let w = pyta(zapis(s.poza.join("x.txt"))); // YOLO zatwierdzi sam
        zawiera(&w, &["tryb pełny"]);
        let w = blokuje(zapis(s.proj.join(".git").join("hooks").join("pre-commit")));
        zawiera(&w, &["/yolo"]);
        let w = blokuje(terminal("cp nowe.md AGENTS.md"));
        zawiera(&w, &["write_file albo patch"]);
        blokuje(zapis(s.home.join("skills").join("x.md")));
        s.ustaw("hermes_niebezpieczne", json!(true));
        blokuje(terminal("rm -rf .git"));
    });
}

/// Profil jarvo (Komputer Jarva i telefon) pod YOLO: narzędzia ekranu i telefonu block, reszta jak w trybie pełnym.
#[test]
fn jarvo_pod_yolo_bez_ekranu_i_telefonu() {
    scenariusz("", |s| {
        s.ustaw("yolo", json!(true));
        for (narzedzie, args) in [
            ("computer_use", json!({})),
            ("komputer", json!({"akcja": "klik"})),
            ("mcp__phone__screen", json!({"phone": "first"})),
            ("mcp__phone__act", json!({"cmd": "tap"})),
        ] {
            let w = blokuje(hak(narzedzie, args));
            zawiera(&w, &["ekranu ani telefonu"]);
        }
        wolne(zapis(s.proj.join("x")));
        wolne(hak("read_file", json!({"path": "x"})));
        wolne(hak("kanban_block", json!({"reason": "YOLO"})));
        let opis = dyspozytor("polecenie_tryb", &[json!("pelny")]).unwrap();
        assert!(opis.as_str().unwrap().contains("ekran i telefon"), "{opis}");
        s.tryb("pelny");
        assert_eq!(dyspozytor("tryb_zgod", &[Value::Null]).unwrap()[0], "pelny");
        s.ustaw("yolo", json!(false));
        wolne(hak("komputer", json!({"akcja": "patrz"})));
        wolne(hak("mcp__phone__screen", json!({"phone": "first"})));
    });
}

/// Agent biznesowy z Komputerem i przydzielonym telefonem (np. jarvo-sklep, docs/FLEET.md) pod YOLO: ta sama blokada co
/// w profilu jarvo; blokada nie zależy od profilu, więc nowy agent z ekranem nie wypada spod niej.
#[test]
fn agent_biznesowy_pod_yolo_bez_ekranu_i_telefonu() {
    z_env("", &[("HERMES_HOME", "{tmp}/dane/profiles/jarvo-sklep")], |s| {
        let profil = s.dane.join("profiles").join("jarvo-sklep");
        fs::create_dir_all(&profil).unwrap();
        s.ustaw("hermes_home", json!(profil));
        s.ustaw("yolo", json!(true));
        for (narzedzie, args) in [
            ("computer_use", json!({})),
            ("komputer", json!({"akcja": "idz"})),
            ("mcp__phone__screen", json!({"phone": "fb"})),
            ("mcp__phone__batch", json!({"steps": []})),
        ] {
            let w = blokuje(hak(narzedzie, args));
            zawiera(&w, &["ekranu ani telefonu"]);
        }
        wolne(hak("read_file", json!({"path": "x"})));
        s.ustaw("yolo", json!(false));
        wolne(hak("komputer", json!({"akcja": "patrz"})));
        wolne(hak("mcp__phone__screen", json!({"phone": "fb"})));
    });
}
