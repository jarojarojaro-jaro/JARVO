//! Hak `scripts/hooks/python-tylko-w-dol`: Pythona w repo może tylko ubywać.
#![cfg(unix)]

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

struct Repo(PathBuf);

impl Drop for Repo {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

impl Repo {
    fn nowe() -> Self {
        let repo = Repo(std::env::temp_dir().join(format!("hak-python-{}", std::process::id())));
        let _ = fs::remove_dir_all(&repo.0);
        fs::create_dir_all(&repo.0).unwrap();
        repo.git(&["init", "-q"]);
        repo.zapisz("tests/test_stary.py", "a = 1\nb = 2\n");
        repo.zapisz("wtyczka/plugin.yaml", "name: x\n");
        repo.zapisz("wtyczka/__init__.py", "a = 1\n");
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
        fs::write(cel, tresc).unwrap();
        self.git(&["add", "-A"]);
        self.git(&["commit", "-qm", plik]);
    }

    /// `None`, gdy hak przepuszcza; inaczej jego komunikat. Potem repo wraca do bazy.
    fn hak(&self) -> Option<String> {
        let hak = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../scripts/hooks/python-tylko-w-dol");
        let wynik = Command::new("sh")
            .arg(hak)
            .arg("baza")
            .current_dir(&self.0)
            .output()
            .unwrap();
        self.git(&["reset", "-q", "--hard", "baza"]);
        (!wynik.status.success()).then(|| String::from_utf8_lossy(&wynik.stderr).into_owned())
    }
}

#[test]
fn pythona_moze_tylko_ubywac() {
    let repo = Repo::nowe();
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
