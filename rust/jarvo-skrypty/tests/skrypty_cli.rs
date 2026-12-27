//! Polecenia podane użytkownikom i agentom muszą należeć do rejestru programu.

use regex::Regex;
use std::collections::HashSet;
use std::fs;
use std::path::Path;

fn teksty(kat: &Path, agent: bool, sprawdz: &mut impl FnMut(&Path)) {
    for wpis in fs::read_dir(kat).unwrap() {
        let wpis = wpis.unwrap();
        let p = wpis.path();
        let nazwa = p.file_name().unwrap().to_string_lossy();
        if nazwa == "evals" || (agent && nazwa == "jarvo-wideo") {
            continue;
        }
        if wpis.file_type().unwrap().is_dir() {
            teksty(&p, agent, sprawdz);
        } else if matches!(
            p.extension().and_then(|e| e.to_str()),
            Some("md" | "yaml" | "yml" | "sh")
        ) && p.is_file()
            && !(agent
                && matches!(
                    nazwa.as_ref(),
                    "CHANGELOG.md" | "README.md" | "MAPA.md" | "config.yaml" | "distribution.yaml"
                ))
        {
            sprawdz(&p);
        }
    }
}

fn sprawdz_polecenia(agent: bool) {
    let repo = Path::new(env!("CARGO_MANIFEST_DIR")).ancestors().nth(2).unwrap();
    let dostepne: HashSet<_> = jarvo_skrypty::NAZWY.iter().chain(jarvo_wideo::NAZWY).copied().collect();
    assert!(!dostepne.is_empty());
    let nowe = Regex::new(r"\bjarvo\s+skrypt[ \t]+([\w][\w.-]*)").unwrap();
    let stare = if agent {
        Regex::new(r"(?:^|[^\w-])([a-z0-9_]+)\.py\b").unwrap()
    } else {
        Regex::new(r#"(?:@@PY@@|python(?:3(?:\.\d+)?)?)[ \t]+(?:-\w+\s+)*["']?(?:[^\s`"']*/)?([\w-]+)\.py\b"#).unwrap()
    };
    let script = Regex::new(r"^\s*script\s*:").unwrap();
    let mut bledy = Vec::new();
    let mut sprawdz = |p: &Path| {
        let yaml = matches!(p.extension().and_then(|e| e.to_str()), Some("yaml" | "yml"));
        for (i, w) in fs::read_to_string(p).unwrap().lines().enumerate() {
            if agent && yaml && (w.trim_start().starts_with('#') || script.is_match(w)) {
                continue;
            }
            for m in stare.captures_iter(w) {
                let nazwa = &m[1];
                if dostepne.contains(nazwa) || (agent && dostepne.contains(nazwa.replace('_', "-").as_str())) {
                    bledy.push(format!("{}:{}: stary sposób uruchomienia {nazwa}", p.display(), i + 1));
                }
            }
            for m in nowe.captures_iter(w) {
                let nazwa = m[1].trim_end_matches('.');
                if !dostepne.contains(nazwa) {
                    bledy.push(format!("{}:{}: nieznany skrypt {nazwa}", p.display(), i + 1));
                }
            }
        }
    };
    if !agent {
        sprawdz(&repo.join("README.md"));
        teksty(&repo.join("docs"), false, &mut sprawdz);
    }
    for katalog in ["profiles", "shared"] {
        teksty(&repo.join(katalog), agent, &mut sprawdz);
    }
    assert!(bledy.is_empty(), "{}", bledy.join("\n"));
}

#[test]
fn polecenia_w_tekstach_floty() {
    sprawdz_polecenia(false);
}

#[test]
fn teksty_agentow_bez_starego_py_i_znane_skrypty() {
    sprawdz_polecenia(true);
}
