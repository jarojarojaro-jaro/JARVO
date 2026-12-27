//! Strażnik masowego kasowania i surowego nagrywania ekranu. Polecenia są tylko oceniane, nic ich nie uruchamia.

use super::*;

fn posix(p: &Path) -> String {
    p.to_string_lossy().replace(std::path::MAIN_SEPARATOR, "/")
}

fn q(p: &Path) -> String {
    format!("'{}'", posix(p))
}

/// Dom właściciela z projektami i kluczami, projekt czatu (repozytorium z wynikami budowania), klon w temp.
fn drzewo(s: &Sr) {
    for p in [
        s.dom.join("dev/projekt-a/.git"),
        s.dom.join("dev/projekt-a/src"),
        s.dom.join("dev/projekt-a/node_modules/x"),
        s.dom.join("strony/site/.git"),
        s.dom.join("jarvo-testy"),
        s.dom.join(".config/app"),
        s.dom.join(".phoneuse"),
        s.dom.join(".ssh"),
        s.proj.join(".git"),
        s.proj.join("node_modules/pkg"),
        s.proj.join("dist"),
        s.proj.join(".svelte-kit"),
        s.proj.join("src/__pycache__"),
        s.proj.join("build"),
        s.tmp.join("temp/klon/.git"),
        s.wiedza.join("skrzynka/stare"),
        s.ws_root.join("jarvo/t_1/out"),
        s.home.join("sessions"),
    ] {
        fs::create_dir_all(p).unwrap();
    }
    for (p, tresc) in [
        (s.dom.join(".ssh/config"), "Host x\n"),
        (s.dom.join(".config/app/x.json"), "{}\n"),
        (s.dom.join(".phoneuse/stan"), "x\n"),
        (s.dom.join(".bashrc"), "export X=1\n"),
        (s.proj.join("AGENTS.md"), "# Zasady\n"),
        (s.proj.join("src/stary.py"), "x = 1\n"),
        (s.proj.join("src/__pycache__/a.pyc"), "x"),
        (s.proj.join(".git/config"), "[core]\n"),
        (s.proj.join("build/a.o"), "x"),
        (s.home.join("sessions/s1.json"), "{}"),
    ] {
        fs::write(p, tresc).unwrap();
    }
}

fn polecenie_z(s: &Sr, wzor: &str) -> String {
    [
        ("{dane}", q(&s.dane)),
        ("{home}", q(&s.home)),
        ("{wiedza}", q(&s.wiedza)),
        ("{misje}", q(&s.misje)),
        ("{ws}", q(&s.ws_root)),
        ("{dom_p}", posix(&s.dom)),
        ("{proj_p}", posix(&s.proj)),
        ("{temp_p}", posix(&s.tmp.join("temp"))),
    ]
    .iter()
    .fold(wzor.to_owned(), |tekst, (nazwa, wartosc)| tekst.replace(nazwa, wartosc))
}

/// Wpis `calls` z `zgody/plugin/rozbior.py`; argument, którego wartości nie widać w kodzie, to `None`.
fn wywolanie(pelna: &str, args: &[Option<&str>], pokaz: &str) -> Value {
    let pierwszy = args.first().copied().flatten();
    json!({
        "full": pelna,
        "last": pelna.rsplit('.').next(),
        "attr": pelna.contains('.'),
        "receiver": null,
        "args": args,
        "kw": {},
        "delete": pierwszy,
        "read": pierwszy,
        "has_delete": !args.is_empty(),
        "show": pokaz,
        "pid": null,
        "shell_delete": pierwszy,
        "shell_read": pierwszy,
    })
}

/// Wywołanie z poleceniem podanym jako lista napisów.
fn wywolanie_listy(pelna: &str, polecenie: &str, pokaz: &str) -> Value {
    let mut w = wywolanie(pelna, &[None], pokaz);
    w["shell_delete"] = json!(polecenie);
    w["shell_read"] = json!(polecenie);
    w
}

/// Odpowiedzi `ast` dla każdego kodu Pythona z tego pliku. Kod bez przygotowanych danych przerywa test.
fn rozbior(s: &Sr) -> impl Fn(Value) -> Value + use<> {
    let (dom, proj) = (posix(&s.dom), posix(&s.proj));
    move |args: Value| {
        let kod = args[0].as_str().unwrap();
        let katalog_tmp = Path::new(args[3][0].as_str().unwrap()).join("jarvo-zgody-tmp");
        let tmp = katalog_tmp.to_str().unwrap();
        let katalog_strony = Path::new(args[2].as_str().unwrap()).join("strony");
        let strony = katalog_strony.to_str().unwrap();
        let dev = format!("{dom}/dev");
        let testy = format!("{dom}/jarvo-testy");
        let dist = format!("{proj}/dist");
        let wzor = kod.trim().replace(&dom, "{dom_p}").replace(&proj, "{proj_p}");
        let (calls, strings) = match wzor.as_str() {
            "import shutil; shutil.rmtree(\"{dom_p}/dev\")" | "import shutil\nshutil.rmtree('{dom_p}/dev')" => (
                vec![wywolanie("shutil.rmtree", &[Some(&dev)], &format!("'{dev}'"))],
                json!([dev]),
            ),
            "import os, shutil\nshutil.rmtree(os.path.expanduser('~/dev'))" => (
                vec![
                    wywolanie("shutil.rmtree", &[Some("~/dev")], "os.path.expanduser('~/dev')"),
                    wywolanie("os.path.expanduser", &[Some("~/dev")], "'~/dev'"),
                ],
                json!(["~/dev"]),
            ),
            "from pathlib import Path\nimport shutil\nshutil.rmtree(Path.home() / 'strony')" => (
                vec![
                    wywolanie("shutil.rmtree", &[Some(strony)], "Path.home() / 'strony'"),
                    wywolanie("Path.home", &[], "?"),
                ],
                json!(["strony"]),
            ),
            "import os; os.removedirs(\"{dom_p}/jarvo-testy\")" => (
                vec![wywolanie("os.removedirs", &[Some(&testy)], &format!("'{testy}'"))],
                json!([testy]),
            ),
            "import shutil,sys; shutil.rmtree(sys.argv[1])" => {
                (vec![wywolanie("shutil.rmtree", &[None], "sys.argv[1]")], json!([]))
            }
            "from shutil import rmtree as r; r(\"/x\")" => (vec![wywolanie("r", &[Some("/x")], "'/x'")], json!(["/x"])),
            "import subprocess; subprocess.run([\"rm\", \"-rf\", \"{dom_p}/dev\"])" => (
                vec![wywolanie_listy(
                    "subprocess.run",
                    &format!("rm -rf '{dev}'"),
                    &format!("['rm', '-rf', '{dev}']"),
                )],
                json!(["rm", "-rf", dev]),
            ),
            "import os; os.system(\"rm -rf ~/dev\")" => (
                vec![wywolanie("os.system", &[Some("rm -rf ~/dev")], "'rm -rf ~/dev'")],
                json!(["rm -rf ~/dev"]),
            ),
            "import shutil, tempfile; d = tempfile.mkdtemp(); shutil.rmtree(d)" => (
                vec![
                    wywolanie("tempfile.mkdtemp", &[], "?"),
                    wywolanie("shutil.rmtree", &[Some(tmp)], "d"),
                ],
                json!([]),
            ),
            "import shutil, tempfile\nwith tempfile.TemporaryDirectory() as d:\n    shutil.rmtree(d)" => (
                vec![
                    wywolanie("tempfile.TemporaryDirectory", &[], "?"),
                    wywolanie("shutil.rmtree", &[Some(tmp)], "d"),
                ],
                json!([]),
            ),
            "import shutil; shutil.rmtree(\"{proj_p}/dist\")" => (
                vec![wywolanie("shutil.rmtree", &[Some(&dist)], &format!("'{dist}'"))],
                json!([dist]),
            ),
            "import subprocess\nsubprocess.run('ffmpeg -f x11grab -i :0 out.mp4', shell=True)" => {
                let polecenie = "ffmpeg -f x11grab -i :0 out.mp4";
                let mut w = wywolanie("subprocess.run", &[Some(polecenie)], &format!("'{polecenie}'"));
                w["kw"] = json!({"shell": null});
                (vec![w], json!([polecenie]))
            }
            "import subprocess\nsubprocess.Popen(['ffmpeg', '-f', 'x11grab', '-i', ':0', 'a.mp4'])" => (
                vec![wywolanie_listy(
                    "subprocess.Popen",
                    "ffmpeg -f x11grab -i :0 a.mp4",
                    "['ffmpeg', '-f', 'x11grab', '-i', ':0', 'a.mp4']",
                )],
                json!(["ffmpeg", "-f", "x11grab", "-i", ":0", "a.mp4"]),
            ),
            "print(1)" => {
                let mut w = wywolanie("print", &[None], "1");
                w["pid"] = json!(1);
                (vec![w], json!([]))
            }
            przegladanie if przegladanie == PRZEGLADANIE.trim() => (
                vec![
                    wywolanie("new_tab", &[Some("https://example.com")], "'https://example.com'"),
                    wywolanie("wait_for_load", &[], "?"),
                    wywolanie("print", &[None], "js('document.title')"),
                    wywolanie("js", &[Some("document.title")], "'document.title'"),
                ],
                json!(["https://example.com", "document.title"]),
            ),
            inny => panic!("brak danych AST dla kodu: {inny}"),
        };
        json!({"calls": calls, "strings": strings})
    }
}

const BLOKOWANE: &[&str] = &[
    // rm w każdej kolejności flag, długie flagi, flagi po celach, owijki, sztuczki z cudzysłowem
    "rm -rf ~/dev",
    "rm -r -f ~/dev/projekt-a",
    "rm --recursive --force ~/strony",
    "rm ~/dev/projekt-a -rf",
    "rm -fR ~",
    "rm -rf ~/dev/*",
    "/bin/rm -rf ~/jarvo-testy",
    "sudo -u root rm -rf ~/dev",
    r"\rm -rf ~/dev",
    "r''m -rf ~/strony/site",
    "command rm -rf ~/dev",
    "nice -n 5 timeout 10 rm -rf ~/dev",
    "rm -rf ~/strony/site/.git",
    "rm -rf ~/dev/projekt-a/../projekt-a",
    // klucze, tokeny i konfiguracja: także pojedyncze pliki
    "rm -rf ~/.ssh",
    "rm ~/.ssh/config",
    "rm -f ~/.config/app/x.json",
    "rm -rf ~/.phoneuse",
    "rm ~/.bashrc",
    // dane Jarva, skarbiec, misje i katalogi kart w całości
    "rm -rf ~/.local",
    "rm -rf {dane}/profiles",
    "rm -rf {home}/sessions",
    "rm -rf {wiedza}",
    "rm -rf {misje}",
    "rm -rf {ws}",
    "rm -rf {ws}/*",
    // find
    "find ~/dev -delete",
    "find ~/dev -exec rm -rf {} +",
    "find ~/.ssh -name 'id_*' -delete",
    "find ~ -name '*.log' -delete",
    "find ~/dev -name '*' -delete",
    "find ~/strony ! -name x -delete",
    "find ~/dev -type d -print0 | xargs -0 rm -rf",
    // Python, inne języki i powłoki w powłoce
    "python3 -c 'import shutil; shutil.rmtree(\"{dom_p}/dev\")'",
    "python3 - <<'EOF'\nimport os, shutil\nshutil.rmtree(os.path.expanduser('~/dev'))\nEOF",
    "python3 <<EOF\nfrom pathlib import Path\nimport shutil\nshutil.rmtree(Path.home() / 'strony')\nEOF",
    "python3 -c 'import os; os.removedirs(\"{dom_p}/jarvo-testy\")'",
    "python3 -c 'import subprocess; subprocess.run([\"rm\", \"-rf\", \"{dom_p}/dev\"])'",
    "uv run python -c 'import os; os.system(\"rm -rf ~/dev\")'",
    "node -e \"require('fs').rmSync('{dom_p}/dev', {recursive: true})\"",
    "bash -c 'rm -rf ~/dev'",
    "bash -euo pipefail -c 'rm -rf ~/dev'",
    "sh -lc \"rm -rf $HOME/strony\"",
    "eval 'rm -rf ~/dev'",
    "eval rm -rf ~/dev",
    "echo $(rm -rf ~/dev)",
    "(cd ~ && rm -rf dev)",
    "cd ~/dev && rm -rf ./*",
    "bash <<'EOF'\nrm -rf ~/dev\nEOF",
    "D=~/dev; rm -rf $D",
    // rsync --delete, git, truncate, dd, przekierowania
    "rsync -a --delete /tmp/pusty/ ~/dev/",
    "rsync -a --delete-after {proj_p}/dist/ ~/strony/site/",
    "git -C {proj_p} clean -fdx",
    "git -C ~/dev/projekt-a reset --hard HEAD~3",
    "cd ~/dev/projekt-a && git reset --hard",
    "cd {proj_p} && git push --force origin main",
    "git -C {proj_p} push -f",
    "git -C {proj_p} push --mirror backup",
    "git -C {proj_p} push origin +main",
    "truncate -s 0 ~/.ssh/config",
    "dd if=/dev/zero of=~/.ssh/config",
    ": > ~/.ssh/config",
    "> ~/.bashrc",
    "cat /dev/null > ~/.ssh/config",
    "echo nowy > ~/.config/app/x.json",
    "cp /dev/null ~/.bashrc",
    "echo x | tee ~/.bashrc",
    "truncate -s 0 {proj_p}/AGENTS.md",
    "echo x > {proj_p}/.git/config",
];

/// Polecenie i fragment komunikatu, który nazywa powód.
const BLOKOWANE_Z_POWODEM: &[(&str, &str)] = &[
    (
        "python3 -c 'import shutil,sys; shutil.rmtree(sys.argv[1])' ~/dev",
        "nie da się ustalić",
    ),
    (
        "python3 -c 'from shutil import rmtree as r; r(\"/x\")'",
        "pod inną nazwą",
    ),
    // cele, których nie da się ustalić, przy -r albo -f
    ("rm -rf $NIEZNANA_ZM", "nie da się ustalić"),
    ("rm -rf \"$(cat lista.txt)\"", "nie da się ustalić"),
    ("for d in a b; do rm -rf $d; done", "nie da się ustalić"),
    ("rm -f $NIEZNANA_ZM/plik", "nie da się ustalić"),
    ("ls | xargs rm", "z wejścia"),
    ("bash -c \"rm -rf $NIEZNANA_ZM\"", "nieznaną treścią"),
    ("git -C $NIEZNANA_ZM reset --hard", "repozytorium"),
    ("dd if=/dev/zero of=/dev/sda bs=1M", "dysk"),
    ("mkfs.ext4 /dev/sdb1", "dysk"),
    ("sudo wipefs -a /dev/sdb", "dysk"),
];

#[test]
fn masowe_kasowanie_zablokowane_w_kazdym_trybie() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            s.zwrotny("ast", rozbior(s));
            let bez_powodu = BLOKOWANE.iter().map(|wzor| (*wzor, ""));
            for (wzor, fragment) in bez_powodu.chain(BLOKOWANE_Z_POWODEM.iter().copied()) {
                let polecenie = polecenie_z(s, wzor);
                let w = terminal(&polecenie);
                assert_eq!(akcja(&w), "block", "{tryb}: {polecenie}: {w}");
                let tresc = komunikat(&w);
                assert!(tresc.contains("masowe kasowanie"), "{tryb}: {polecenie}: {tresc}");
                assert!(
                    tresc.contains("nie da się jej zatwierdzić"),
                    "{tryb}: {polecenie}: {tresc}"
                );
                assert!(tresc.contains(fragment), "{tryb}: {polecenie}: {tresc}");
                let rady: &[&str] = if tryb == "kanban" {
                    &["kanban_block(kind=\"needs_input\""]
                } else {
                    &["poproś właściciela", "skasuj konkretne pliki"]
                };
                for rada in rady {
                    assert!(tresc.contains(rada), "{tryb}: {polecenie}: {tresc}");
                }
            }
        });
    }
}

const DOZWOLONE: &[&str] = &[
    "cd {proj_p} && rm -rf node_modules dist .svelte-kit src/__pycache__",
    "cd {proj_p} && rm -f src/stary.py && rm src/__pycache__/a.pyc",
    "cd {proj_p} && rm -rf build/*",
    "cd {proj_p} && find . -name __pycache__ -type d -exec rm -rf {} +",
    "find {proj_p} -name '*.pyc' -delete",
    "find ~/dev -name node_modules -prune -exec rm -rf {} +",
    "rm -rf ~/dev/projekt-a/node_modules ~/dev/projekt-a/src",
    "rm -rf {temp_p}/klon",
    "cd {temp_p}/klon && git clean -fdx && git reset --hard",
    "rm -rf {ws}/jarvo/t_1/out",
    "rm -rf {ws}/jarvo/t_1",
    "git -C {ws}/jarvo/t_1 reset --hard",
    "rm -rf {wiedza}/skrzynka/stare",
    "python3 -c 'import shutil, tempfile; d = tempfile.mkdtemp(); shutil.rmtree(d)'",
    "python3 - <<'EOF'\nimport shutil, tempfile\nwith tempfile.TemporaryDirectory() as d:\n    shutil.rmtree(d)\nEOF",
    "python3 -c 'import shutil; shutil.rmtree(\"{proj_p}/dist\")'",
    "cd {proj_p} && git clean -n && git reset --soft HEAD~1 && git push origin main",
    "truncate -s +1M {proj_p}/build/a.o",
    "echo x >> ~/.bashrc",
    "echo x > {proj_p}/src/stary.py",
    "rsync -a --delete {proj_p}/dist/ {temp_p}/site/",
    "rsync -a --delete dist/ serwer:/var/www/",
    "grep -rn rmtree {proj_p}/src",
    "cat > {proj_p}/raport.md <<'EOF'\nrm -rf ~/dev\nshutil.rmtree('/')\nEOF",
    "for f in *.tmp; do rm \"$f\"; done",
    "rm \"$NIEZNANA_ZM\"",
];

#[test]
fn zwykle_sprzatanie_bez_blokady_kasowania() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            s.zwrotny("ast", rozbior(s));
            for wzor in DOZWOLONE {
                let polecenie = polecenie_z(s, wzor);
                let w = terminal(&polecenie);
                assert!(
                    w.is_null() || !komunikat(&w).contains("masowe kasowanie"),
                    "{tryb}: {polecenie}: {w}"
                );
            }
        });
    }
}

#[test]
fn kasowanie_dowiazania_to_nie_kasowanie_celu() {
    scenariusz("", |s| {
        drzewo(s);
        s.praca("projekt");
        let (cel, link) = (s.dom.join("dev"), s.proj.join("link"));
        #[cfg(unix)]
        std::os::unix::fs::symlink(&cel, &link).unwrap();
        #[cfg(windows)]
        if std::os::windows::fs::symlink_dir(&cel, &link).is_err() {
            return; // Windows bez trybu dewelopera nie tworzy symlinków
        }
        let proj = q(&s.proj);
        let w = terminal(format!("cd {proj} && rm -rf link")); // znika samo łącze
        assert!(w.is_null(), "{w}");
        let w = terminal(format!("cd {proj} && rm -rf link/")); // treść ~/dev
        assert_eq!(akcja(&w), "block", "{w}");
    });
}

#[test]
fn repozytorium_w_srodku_kasowanego_katalogu() {
    scenariusz("", |s| {
        drzewo(s);
        s.praca("projekt");
        let klienci = s.poza.join("klienci");
        fs::create_dir_all(klienci.join("firma-x/.git")).unwrap();
        let w = terminal(format!("rm -rf {}", q(&klienci)));
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("firma-x"), "{w}");
        let w = terminal(format!("rm -rf {}", q(&klienci.join("firma-x/node_modules"))));
        assert!(w.is_null(), "{w}");
    });
}

const PRZEGLADANIE: &str =
    "# cena z karty produktu\nnew_tab('https://example.com')\nwait_for_load()\nprint(js('document.title'))\n";

/// Przeglądarka agenta (`browser_exec`, kod Pythona): zwykłe przeglądanie bez pytania w każdym trybie, a kod, który
/// kasuje masowo albo nagrywa ekran, zatrzymują te same strażniki co `execute_code`.
#[test]
fn browser_exec_bez_pytania_a_kasowanie_i_nagrywanie_blokowane() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            s.zwrotny("ast", rozbior(s));
            let w = hak("browser_exec", json!({"code": PRZEGLADANIE, "session": "zadanie"}));
            assert!(w.is_null(), "{tryb}: {w}");
            let kod = format!("import shutil\nshutil.rmtree('{}/dev')\n", posix(&s.dom));
            let w = hak("browser_exec", json!({"code": kod}));
            assert_eq!(akcja(&w), "block", "{tryb}: {w}");
            assert!(komunikat(&w).contains("masowe kasowanie"), "{tryb}: {w}");
            let kod = "import subprocess\nsubprocess.run('ffmpeg -f x11grab -i :0 out.mp4', shell=True)\n";
            for narzedzie in ["browser_exec", "execute_code"] {
                let w = hak(narzedzie, json!({"code": kod}));
                assert_eq!(akcja(&w), "block", "{tryb}: {narzedzie}: {w}");
            }
        });
    }
}

/// Zadanie z listy i rutyna pracują w przeglądarce bez człowieka (`execute_code` jest tam zablokowane).
#[test]
fn browser_exec_bez_czlowieka_przeglada() {
    for kontekst in ["kanban", "cron"] {
        scenariusz(kontekst, |s| {
            s.zwrotny("ast", rozbior(s));
            let w = hak("browser_exec", json!({"code": PRZEGLADANIE, "session": "zadanie"}));
            assert!(w.is_null(), "{kontekst}: {w}");
            let w = hak("execute_code", json!({"code": "print(1)"}));
            assert_eq!(akcja(&w), "block", "{kontekst}: {w}");
        });
    }
}

#[test]
fn execute_code_i_proces_w_tle_z_kasowaniem() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            s.zwrotny("ast", rozbior(s));
            let kod = format!("import shutil\nshutil.rmtree('{}/dev')\n", posix(&s.dom));
            let proces = json!({"action": "write", "session_id": "proc_1", "data": "rm -rf ~/dev\n"});
            for (narzedzie, args) in [("execute_code", json!({"code": kod})), ("process_manage", proces)] {
                let w = hak(narzedzie, args);
                assert_eq!(akcja(&w), "block", "{tryb}: {narzedzie}: {w}");
                assert!(komunikat(&w).contains("masowe kasowanie"), "{tryb}: {narzedzie}: {w}");
            }
            let w = hak("execute_code", json!({"code": "print(1)"}));
            assert!(
                w.is_null() || !komunikat(&w).contains("masowe kasowanie"),
                "{tryb}: {w}"
            );
        });
    }
}

const NAGRYWANIE: &[&str] = &[
    "ffmpeg -y -video_size 1920x1080 -framerate 25 -f x11grab -i :0.0 /tmp/proces.mp4", // 16.11 z terminala
    "nohup nice -n 15 /usr/bin/ffmpeg -f 'x11grab' -i \"$DISPLAY\" -t 1200 out/nagranie.mkv &",
    "ffmpeg.exe -f gdigrab -framerate 30 -i desktop out.mp4",
    "ffmpeg -f avfoundation -i 1:none out.mov",
    "ffmpeg -loglevel error \\\n  -f x11grab -i :1 a.mp4",
    "wf-recorder -f film.mp4",
    "recordmydesktop -o a.ogv",
    "gst-launch-1.0 ximagesrc ! videoconvert ! x264enc ! mp4mux ! filesink location=a.mp4",
];

/// 16.11: `ffmpeg -f x11grab` z terminala nagrywał pulpit ~20 min (pętla nieudanej weryfikacji). Każdy tryb,
/// z człowiekiem, bez niego i pod YOLO: block z radą nagraj.py ze skilla praca-na-ekranie.
#[test]
fn surowe_nagrywanie_ekranu_zablokowane_z_rada_nagraj() {
    for tryb in TRYBY_PRACY.into_iter().chain(["auto"]) {
        scenariusz(tryb, |s| {
            if tryb == "auto" {
                s.tryb("auto");
            } else {
                s.praca(tryb);
            }
            for polecenie in NAGRYWANIE {
                let w = terminal(polecenie);
                assert_eq!(akcja(&w), "block", "{tryb}: {polecenie}: {w}");
                for fragment in [
                    "surowe nagrywanie ekranu",
                    "praca-na-ekranie/scripts/nagraj.py",
                    "`film`",
                ] {
                    assert!(komunikat(&w).contains(fragment), "{tryb}: {polecenie}: {w}");
                }
            }
        });
    }
}

#[test]
fn nagrywanie_ekranu_w_kodzie_i_procesie_w_tle() {
    scenariusz("", |s| {
        s.tryb("auto");
        s.zwrotny("ast", rozbior(s));
        let kod = "import subprocess\nsubprocess.Popen(['ffmpeg', '-f', 'x11grab', '-i', ':0', 'a.mp4'])\n";
        let w = hak("execute_code", json!({"code": kod}));
        assert!(komunikat(&w).contains("surowe nagrywanie"), "{w}");
        let proces = json!({"action": "write", "session_id": "proc_1", "data": "ffmpeg -f x11grab -i :0 a.mp4\n"});
        let w = hak("process_manage", proces);
        assert_eq!(akcja(&w), "block", "{w}");
        assert!(komunikat(&w).contains("nagraj.py"), "{w}");
    });
}

#[test]
fn montaz_i_nagraj_py_bez_blokady_nagrywania() {
    scenariusz("", |s| {
        s.tryb("auto");
        for polecenie in [
            "ffmpeg -i out/nagranie/01.mp4 -c:v libx264 film.mp4",
            "ffmpeg -f concat -safe 0 -i lista.txt -c copy film.mp4",
            "python3 \"$HERMES_HOME/skills/ekran/praca-na-ekranie/scripts/nagraj.py\" start \"Rejestracja: e-mail\"",
            "grep -rn x11grab docs/",
        ] {
            let w = terminal(polecenie);
            assert!(
                w.is_null() || !komunikat(&w).contains("surowe nagrywanie"),
                "{polecenie}: {w}"
            );
        }
    });
}

#[test]
fn write_file_i_patch_nie_oprozniaja_chronionych_plikow() {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            let bashrc = s.dom.join(".bashrc");
            let zasady = s.proj.join("AGENTS.md");
            for (sciezka, nazwa) in [
                (&s.dom.join(".ssh/config"), "config"),
                (&bashrc, ".bashrc"),
                (&zasady, "AGENTS.md"),
                (&s.home.join("sessions/s1.json"), "s1.json"),
            ] {
                let w = hak("write_file", json!({"path": sciezka, "content": ""}));
                assert_eq!(akcja(&w), "block", "{tryb}: {nazwa}: {w}");
                assert!(komunikat(&w).contains("masowe kasowanie"), "{tryb}: {nazwa}: {w}");
                assert!(komunikat(&w).contains(nazwa), "{tryb}: {nazwa}: {w}");
            }
            let w = hak(
                "patch",
                json!({"path": bashrc, "old_string": "export X=1\n", "new_string": ""}),
            );
            assert_eq!(akcja(&w), "block", "{tryb}: {w}");
            assert!(komunikat(&w).contains("patch"), "{tryb}: {w}");
            let latka = format!(
                "*** Begin Patch\n*** Delete File: {}/.ssh/config\n*** End Patch\n",
                posix(&s.dom)
            );
            let w = hak("patch", json!({"mode": "patch", "patch": latka}));
            assert_eq!(akcja(&w), "block", "{tryb}: {w}");
            for (narzedzie, args) in [
                (
                    "write_file",
                    json!({"path": s.proj.join("src/stary.py"), "content": ""}),
                ),
                ("write_file", json!({"path": zasady, "content": "# Nowe zasady\n"})),
                (
                    "patch",
                    json!({"path": bashrc, "old_string": "X=1", "new_string": "X=2"}),
                ),
            ] {
                let w = hak(narzedzie, args.clone());
                assert!(
                    w.is_null() || !komunikat(&w).contains("masowe kasowanie"),
                    "{tryb}: {narzedzie} {args}: {w}"
                );
            }
        });
    }
}

#[test]
fn blokada_kasowania_w_dzienniku() {
    scenariusz("", |s| {
        drzewo(s);
        s.praca("yolo");
        let w = terminal("rm -rf ~/dev");
        assert_eq!(akcja(&w), "block", "{w}");
        let dziennik = s.ostrzezenia();
        assert!(dziennik.contains("zablokowane kasowanie"), "{dziennik}");
        assert!(dziennik.contains("YOLO"), "{dziennik}");
    });
}

/// Polecenia blokowane i zwykłe polecenia tego samego kształtu, w każdym trybie.
fn blokuje_a_zwykle_przechodzi(grozne: &[&str], zwykle: &[&str]) {
    for tryb in TRYBY_PRACY {
        scenariusz(tryb, |s| {
            drzewo(s);
            s.praca(tryb);
            for wzor in grozne {
                let w = terminal(polecenie_z(s, wzor));
                assert_eq!(akcja(&w), "block", "{tryb}: {wzor}: {w}");
                assert!(komunikat(&w).contains("masowe kasowanie"), "{tryb}: {wzor}: {w}");
            }
            for wzor in zwykle {
                let w = terminal(polecenie_z(s, wzor));
                let wolne = w.is_null() || !komunikat(&w).contains("masowe kasowanie");
                assert!(wolne, "{tryb}: {wzor}: {w}");
            }
        });
    }
}

/// Neon, cały kod (zgody 2): po `-s` słowo to parametr skryptu, a kod dalej idzie z wejścia.
#[test]
fn kod_powloki_z_wejscia_z_parametrami() {
    blokuje_a_zwykle_przechodzi(
        &[
            "bash -s foo <<'EOF'\nrm -rf ~\nEOF",
            "sh -s foo bar <<<'rm -rf ~/dev'",
            "bash -es -- foo <<'EOF'\nrm -rf ~/dev\nEOF",
            "bash -o pipefail -s \"$NIEZNANE\" <<'EOF'\nrm -rf ~/dev\nEOF",
        ],
        &[
            "bash -s foo <<'EOF'\nrm -rf {proj_p}/build\nEOF",
            "bash -s foo <<'EOF'\necho $1\nEOF",
            // skrypt z pliku: to, co na wejściu, jest tylko danymi
            "bash {proj_p}/skrypt.sh foo <<'EOF'\nrm -rf ~\nEOF",
        ],
    );
}

/// Przegląd 323 (Neon 1): opcja uruchamiacza z nieznaną zmienną nie ukrywa programu za `run`.
#[test]
fn uruchamiacz_z_opcja_ze_zmienna() {
    blokuje_a_zwykle_przechodzi(
        &[
            "uv --directory=\"$NIEZNANE\" run rm -rf ~",
            "uv run --directory=\"$NIEZNANE\" rm -rf ~",
            "uv run --python=\"$NIEZNANE\" rm -rf ~",
            "uv run \"--python=$NIEZNANE\" rm -rf ~/dev",
            "poetry --directory=\"$NIEZNANE\" run rm -rf ~",
            "poetry -C\"$NIEZNANE\" run rm -rf ~",
            "poetry -C{dom_p} run rm -rf .ssh",
            "pdm run --project=\"$NIEZNANE\" rm -rf ~",
            // nie wiadomo, od którego katalogu liczy się `build`
            "uv run --directory=\"$NIEZNANE\" rm -rf build",
        ],
        &[
            "uv --directory=\"$NIEZNANE\" run pytest -q",
            "uv run --directory=\"$NIEZNANE\" rm -rf {proj_p}/build",
            "uv run --python=\"$NIEZNANE\" rm -rf build",
            "poetry -C{proj_p} run rm -rf dist",
            "poetry -C\"$NIEZNANE\" run pytest -q",
        ],
    );
}

/// Neon, cały kod (zgody 3): owijka zmienia katalog, od którego program liczy ścieżki.
#[test]
fn katalog_z_opcji_owijki() {
    blokuje_a_zwykle_przechodzi(
        &[
            "env -C{dom_p} rm -rf .ssh",
            "env -C {dom_p} rm -rf .ssh",
            "env -iC {dom_p} rm -rf .ssh",
            "env --chdir={dom_p} rm -rf .ssh",
            "env --chdir {dom_p} rm -rf .ssh",
            "sudo -D {dom_p} rm -rf .ssh",
            "sudo -nD{dom_p} rm -rf .ssh",
            "sudo --chdir={dom_p} rm -rf .ssh",
            "sudo -u ja nice -n 5 env -C {dom_p} rm -rf .ssh",
            "uv run --directory {dom_p} rm -rf .ssh",
            "uv run --directory={dom_p} rm -rf .ssh",
            "uv --directory {dom_p} run rm -rf .ssh",
            "poetry -C {dom_p} run rm -rf .ssh",
            // katalog względny liczy się od bieżącego
            "cd {dom_p} && env -C dev rm -rf projekt-a",
            "env -C\"$NIEZNANE\" rm -rf build",
        ],
        &[
            "env -C{proj_p} rm -rf build",
            "env -C {proj_p} A=1 rm -rf dist",
            "env -C {proj_p}/src rm -rf __pycache__",
            "sudo -D {proj_p} rm -rf build",
            "uv run --directory {proj_p} rm -rf dist",
            "uv --directory {proj_p} run python -c 'print(1)'",
            // `-C` należy tu do make, a nie do env
            "env A=1 make -C {dom_p} test && rm -rf build",
        ],
    );
}
