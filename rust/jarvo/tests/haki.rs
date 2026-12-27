//! Haki `scripts/hooks/python-tylko-w-dol` i `dlug-tylko-w-dol`: Pythona i długu w `rust/` może tylko ubywać.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};

struct Repo(PathBuf, &'static str);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn nowe(hak: &'static str, pliki: &[(&str, &str)]) -> Self {
        // testy tego samego haka biegną naraz: każdy dostaje własny katalog
        static NUMER: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(0);
        let numer = NUMER.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let repo = Repo(
            std::env::temp_dir().join(format!("hak-{hak}-{}-{numer}", std::process::id())),
            hak,
        );
        let _ = fs::remove_dir_all(&repo.0);
        fs::create_dir_all(&repo.0).unwrap();
        repo.git(&["init", "-q"]);
        for (plik, tresc) in pliki {
            repo.zapisz(plik, tresc);
        }
        repo.git(&["tag", "baza"]);
        repo
    }

    fn git(&self, argumenty: &[&str]) {
        let wynik = Command::new("git")
            .args([
                "-c",
                "user.name=t",
                "-c",
                "user.email=t@t",
                "-c",
                "core.hooksPath=/dev/null",
            ])
            .args(argumenty)
            .current_dir(&self.0)
            .output()
            .unwrap();
        assert!(
            wynik.status.success(),
            "{argumenty:?}: {}",
            String::from_utf8_lossy(&wynik.stderr)
        );
    }

    fn zapisz(&self, plik: &str, tresc: &str) {
        let cel = self.0.join(plik);
        fs::create_dir_all(cel.parent().unwrap()).unwrap();
        // ZEZWOL: ten plik też czyta hak
        fs::write(cel, tresc.replace("ZEZWOL", "allow")).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", plik]);
    }

    fn uruchom(&self, argument: &str) -> Output {
        Command::new("sh")
            .arg(
                Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../scripts/hooks")
                    .join(self.1),
            )
            .arg(argument)
            .current_dir(&self.0)
            .output()
            .unwrap()
    }

    /// `None`, gdy hak przepuszcza; inaczej jego komunikat. Potem repo wraca do bazy.
    fn hak(&self) -> Option<String> {
        let wynik = self.uruchom("baza");
        self.git(&["reset", "-q", "--hard", "baza"]);
        (!wynik.status.success()).then(|| String::from_utf8_lossy(&wynik.stderr).into_owned())
    }
}

#[test]
fn pythona_moze_tylko_ubywac() {
    let repo = Repo::nowe(
        "python-tylko-w-dol",
        &[
            ("tests/test_stary.py", "a = 1\nb = 2\n"),
            ("wtyczka/plugin.yaml", "name: x\n"),
            ("wtyczka/__init__.py", "a = 1\n"),
        ],
    );
    for (plik, tresc) in [
        ("tests/test_nowy ąę.py", "a = 1\n"),
        ("tests/test_stary.py", "a = 1\nb = 2\nc = 3\n"),
        ("narzedzia/bez-rozszerzenia", "#!/usr/bin/env python3\nprint(1)\n"),
        ("wtyczka/tests/test_x.py", "a = 1\n"),
    ] {
        repo.zapisz(plik, tresc);
        let komunikat = repo.hak().unwrap_or_else(|| panic!("hak przepuścił {plik}"));
        assert!(komunikat.contains(plik), "{komunikat}");
    }
    for (plik, tresc) in [
        ("tests/test_stary.py", "a = 1\nb = 3\n"),
        ("tests/test_stary.py", "a = 1\n"),
        ("wtyczka/lacznik.py", "a = 1\nb = 2\n"),
        ("skrypt.sh", "#!/bin/sh\necho python\n"),
    ] {
        repo.zapisz(plik, tresc);
        assert_eq!(repo.hak(), None, "{plik}");
    }
}

/// Test styku wtyczki z Hermesem zbiera przypadki z dawnych plików: nowy plik przechodzi tylko, gdy testów w Pythonie ubywa.
#[test]
fn test_styku_dochodzi_tylko_gdy_testow_w_pythonie_ubywa() {
    let repo = Repo::nowe(
        "python-tylko-w-dol",
        &[("tests/test_stary.py", "a = 1\nb = 2\nc = 3\n")],
    );
    repo.zapisz("tests/test_styk_zgody.py", "a = 1\n");
    let komunikat = repo.hak().expect("hak przepuścił test styku bez ubytku");
    assert!(komunikat.contains("tests/ razem: było 3, jest 4"), "{komunikat}");
    repo.zapisz("tests/test_styk_zgody.py", "a = 1\nb = 2\n");
    repo.zapisz("tests/test_stary.py", "c = 3\n");
    let komunikat = repo.hak().expect("hak przepuścił tę samą liczbę linii");
    assert!(komunikat.contains("tests/ razem: było 3, jest 3"), "{komunikat}");
    repo.zapisz("tests/test_styk_zgody.py", "a = 1\n");
    repo.zapisz("tests/test_stary.py", "c = 3\n");
    assert_eq!(repo.hak(), None);
    // inna nowa nazwa dalej nie przechodzi, nawet gdy razem ubywa
    repo.zapisz("tests/test_inny.py", "a = 1\n");
    repo.zapisz("tests/test_stary.py", "c = 3\n");
    assert!(repo.hak().is_some_and(|k| k.contains("tests/test_inny.py")));
}

const MANIFEST: &str =
    "[package]\nname = \"a\"\n\n[dependencies]\nregex.workspace = true\n\n[lints]\nworkspace = true\n";
const KOD: &str = "pub fn uzywana() { regex::escape(\"\"); }\n// powód\n#[ZEZWOL(dead_code)]\nfn stara() {}\n";

#[test]
fn dlug_w_ruscie_moze_tylko_malec() {
    let repo = Repo::nowe(
        "dlug-tylko-w-dol",
        &[
            ("rust/a/Cargo.toml", MANIFEST),
            ("rust/a/src/lib.rs", KOD),
            (
                "rust/b/Cargo.toml",
                "[package]\nname = \"b\"\n\n[lints]\nworkspace = true\n",
            ),
            ("rust/b/src/main.rs", "fn main() { a::uzywana(); }\n"),
            (
                "rust/dlug.txt",
                "wylaczenia-martwego-kodu 1\nwylaczenia-calych-plikow 0\nwylaczenia-bez-powodu 0\nzbedne-zaleznosci 0\n\
                 pub-na-wyrost 0\nskrzynki-bez-lintow 0\n",
            ),
        ],
    );
    for (liczba, plik, tresc) in [
        (
            "wylaczenia-martwego-kodu",
            "rust/a/src/x.rs",
            "// powód\n#[ZEZWOL(unused_variables)]\nfn f() {}\n",
        ),
        (
            "wylaczenia-martwego-kodu",
            "rust/a/src/x.rs",
            "// powód\n#[cfg_attr(\n    not(windows),\n    ZEZWOL(dead_code)\n)]\nfn f() {}\n",
        ),
        (
            "wylaczenia-calych-plikow",
            "rust/a/src/x.rs",
            "#![ZEZWOL(clippy::all)] // powód\n",
        ),
        (
            "wylaczenia-bez-powodu",
            "rust/a/src/x.rs",
            "// opis\n#[inline] fn a() {}\n#[ZEZWOL(dead_code)]\nfn f() {}\n",
        ),
        (
            "wylaczenia-bez-powodu",
            "rust/a/src/x.rs",
            "\n#[ZEZWOL(dead_code)]\nfn f() {}\n",
        ),
        (
            "zbedne-zaleznosci",
            "rust/b/Cargo.toml",
            "[package]\nname = \"b\"\n\n[target.'cfg(windows)'.dependencies]\nserde_json.workspace = true\n\n[lints]\nworkspace = true\n",
        ),
        ("pub-na-wyrost", "rust/a/src/x.rs", "pub const fn tylko_tutaj() {}\n"),
        ("skrzynki-bez-lintow", "rust/b/Cargo.toml", "[package]\nname = \"b\"\n"),
    ] {
        repo.zapisz(plik, tresc);
        let komunikat = repo.hak().unwrap_or_else(|| panic!("hak przepuścił {liczba}: {tresc}"));
        assert!(komunikat.contains(&format!("{liczba}: było ")), "{komunikat}");
        assert!(komunikat.contains(plik), "{komunikat}");
    }
    for (plik, tresc) in [
        (
            "rust/a/src/x.rs",
            "pub(crate) fn tylko_tutaj() {}\n// #[ZEZWOL(dead_code)] w komentarzu\n",
        ),
        ("rust/a/src/main.rs", "fn main() {}\n"),
        (
            "rust/b/Cargo.toml",
            "[package]\nname = \"b\"\n\n[dependencies]\n# bez użycia w kodzie: włącza cechę\nrusqlite.workspace = true\n\n[lints]\nworkspace = true\n",
        ),
    ] {
        repo.zapisz(plik, tresc);
        assert_eq!(repo.hak(), None, "{tresc}");
    }
    // powód tuż nad wyłączeniem liczy się także po wierszu, w którym za atrybutem stoi kod, i nad atrybutem z listą
    repo.zapisz(
        "rust/a/src/x.rs",
        "#[cfg(unix)] use std::fs;\n// powód\n#[cfg_attr(\n    not(windows),\n    ZEZWOL(dead_code)\n)]\nfn f() {}\n",
    );
    let komunikat = repo.hak().unwrap();
    assert!(
        komunikat.contains("wylaczenia-martwego-kodu") && !komunikat.contains("wylaczenia-bez-powodu"),
        "{komunikat}"
    );
    // podniesienie liczby w samym pliku niczego nie otwiera
    repo.zapisz("rust/a/src/x.rs", "// powód\n#[ZEZWOL(dead_code)]\nfn f() {}\n");
    assert!(!repo.uruchom("--zapisz").status.success());
    repo.zapisz(
        "rust/dlug.txt",
        "wylaczenia-martwego-kodu 2\nwylaczenia-calych-plikow 0\nwylaczenia-bez-powodu 0\nzbedne-zaleznosci 0\n\
         pub-na-wyrost 0\nskrzynki-bez-lintow 0\n",
    );
    assert!(repo.hak().unwrap().contains("wylaczenia-martwego-kodu: było 1, jest 2"));
    // po zmniejszeniu plik ma dostać nową liczbę
    repo.zapisz("rust/a/src/lib.rs", "pub fn uzywana() { regex::escape(\"\"); }\n");
    assert!(!repo.uruchom("baza").status.success());
    assert!(repo.uruchom("--zapisz").status.success());
    assert!(repo.uruchom("baza").status.success());
    let liczby = String::from_utf8(repo.uruchom("--liczby").stdout).unwrap();
    assert_eq!(liczby, fs::read_to_string(repo.0.join("rust/dlug.txt")).unwrap());
    assert!(liczby.starts_with("wylaczenia-martwego-kodu 0\n"), "{liczby}");
}
