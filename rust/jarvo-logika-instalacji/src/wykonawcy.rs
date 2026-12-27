//! Procesy, które nie mogą przeżyć bramy: wykonawcy zadań z listy i brama uruchomiona bez nadzorcy.
//!
//! Hermes uruchamia wykonawcę zadania w osobnej jednostce systemd (`hermes-worker-*.scope`), więc wykonawca przeżywa
//! restart bramy. Gdy jej nie zastaje, sam startuje `gateway run --quiet --idle-exit`, a ta trzyma blokadę hosta i
//! brama nadzorcy kończy się kodem 75. 27.12 po `jarvo update --mimo-kart` trwało to 11 minut, a `jarvo doctor` nie
//! widział błędu.

use std::collections::{BTreeMap, BTreeSet};
use std::io;
use std::path::Path;

use crate::nadzorca::ta_sama_sciezka;
use crate::odinstalowanie::{BladOd, Proces, procesy_z, przodkowie, zakoncz_z, zawiera_sciezke};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{LINUX, Uklad};

/// Sekundy od SIGTERM do SIGKILL.
pub(crate) const CZAS_NA_KONIEC: f64 = 5.0;
/// To, czego nie ma w wierszu polecenia: jednostka systemd wykonawcy i `HERMES_HOME` procesu (tylko Linux).
struct Slady<'a> {
    jednostka: &'a dyn Fn(i32) -> Option<String>,
    dom: &'a dyn Fn(i32) -> Option<String>,
}

#[derive(Debug, Default)]
struct Znalezione {
    /// Bramy tej instalacji bez `--external-supervisor`.
    bramy: Vec<Proces>,
    /// Procesy wykonawców z nazwą jednostki, gdy ją mają.
    wykonawcy: Vec<(Option<String>, Proces)>,
}

/// Wynik `zatrzymaj_prace`: co dostało sygnał i co mimo SIGKILL dalej żyje.
#[derive(Debug, Default)]
pub(crate) struct Zatrzymane {
    pub opisy: BTreeSet<String>,
    pub zywe: Vec<String>,
}

fn jednostka_procesu(pid: i32) -> Option<String> {
    if !LINUX {
        return None;
    }
    let tekst = std::fs::read_to_string(format!("/proc/{pid}/cgroup")).ok()?;
    jednostka_z_grup(&tekst)
}

fn jednostka_z_grup(tekst: &str) -> Option<String> {
    tekst
        .split(['/', '\n'])
        .find(|c| c.starts_with("hermes-worker-") && c.ends_with(".scope"))
        .map(str::to_owned)
}

fn dom_procesu(pid: i32) -> Option<String> {
    if !LINUX {
        return None;
    }
    let dane = std::fs::read(format!("/proc/{pid}/environ")).ok()?;
    let wartosc = dane.split(|&b| b == 0).find_map(|z| z.strip_prefix(b"HERMES_HOME="))?;
    Some(String::from_utf8_lossy(wartosc).into_owned())
}

/// Słowa polecenia za modułem Hermesa `modul` (`python -m modul …` albo `python …/modul.py …`). `None`, gdy to nie
/// Python, tylko np. powłoka z takim tekstem w argumencie.
fn argumenty_modulu<'a>(p: &'a Proces, modul: &str) -> Option<Vec<&'a str>> {
    let python = |s: &str| {
        let nazwa = s.rsplit(['/', '\\']).next().unwrap_or(s);
        nazwa.to_lowercase().starts_with("python")
    };
    let mut slowa = p.polecenie.split_whitespace().map(|s| s.trim_matches('"'));
    if !python(slowa.clone().next()?) && !python(&p.program) {
        return None;
    }
    let plik = format!("{}.py", modul.replace('.', "/"));
    slowa.find(|s| *s == modul || s.replace('\\', "/").ends_with(&plik))?;
    Some(slowa.collect())
}

/// `gateway run` bez `--external-supervisor`, czyli brama, której nie uruchomił nadzorca.
fn brama_bez_nadzorcy(p: &Proces) -> bool {
    let Some(argumenty) = argumenty_modulu(p, "hermes_cli.main") else {
        return false;
    };
    let mut i = 0;
    while let Some(a) = argumenty.get(i).filter(|a| a.starts_with('-')) {
        i += if matches!(*a, "--profile" | "-p") { 2 } else { 1 };
    }
    argumenty.get(i) == Some(&"gateway")
        && argumenty.get(i + 1) == Some(&"run")
        && !argumenty.contains(&"--external-supervisor")
}

fn rozpoznaj(root: &Path, dane: &Path, lista: &[Proces], slady: &Slady<'_>) -> Znalezione {
    let w_programie = |p: &Proces| zawiera_sciezke(&p.program, root) || zawiera_sciezke(&p.polecenie, root);
    let nasz = |p: &Proces| match (slady.dom)(p.pid) {
        Some(dom) => zawiera_sciezke(&dom, dane),
        None => w_programie(p),
    };
    let mut wynik = Znalezione::default();
    let mut jednostki: BTreeMap<String, Vec<&Proces>> = BTreeMap::new();
    for p in lista {
        if brama_bez_nadzorcy(p)
            && match (slady.dom)(p.pid) {
                Some(dom) => ta_sama_sciezka(&dom, &tekst_sciezki(dane)),
                None => w_programie(p),
            }
        {
            wynik.bramy.push(p.clone());
        }
        if let Some(j) = (slady.jednostka)(p.pid) {
            jednostki.entry(j).or_default().push(p);
        } else if argumenty_modulu(p, "hermes_cli.kanban_worker_client").is_some() && nasz(p) {
            wynik.wykonawcy.push((None, p.clone()));
        }
    }
    // Jednostka jest nasza, gdy rozpoznajemy choć jeden jej proces: serwer puszczony przez agenta nie ma ani ścieżki
    // Jarva, ani HERMES_HOME, a też ma się skończyć. Cudzych jednostek (druga instalacja obok) nie dotykamy.
    for (nazwa, procesy) in jednostki {
        if procesy.iter().any(|p| nasz(p)) {
            let z_nazwa = procesy.into_iter().map(|p| (Some(nazwa.clone()), p.clone()));
            wynik.wykonawcy.extend(z_nazwa);
        }
    }
    wynik
}

fn rozpoznaj_dzialajace(root: &Path, dane: &Path, lista: &[Proces]) -> Znalezione {
    let slady = Slady {
        jednostka: &jednostka_procesu,
        dom: &dom_procesu,
    };
    rozpoznaj(root, dane, lista, &slady)
}

/// Zatrzymuje wykonawców zadań i bramy bez nadzorcy tej instalacji: SIGTERM, po `czas` sekundach SIGKILL. Omija ten
/// proces i jego przodków, bo aktualizację może puścić agent z własnego zadania.
pub(crate) fn zatrzymaj_prace(
    u: &Uklad,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Zatrzymane, BladOd> {
    let ja = std::process::id() as i32;
    let mut wynik = Zatrzymane::default();
    // Kolejny obchód łapie to, co powstało w trakcie poprzedniego (np. brama wystartowana przez wykonawcę).
    for _ in 0..3 {
        let lista = procesy_z(przerwanie)?;
        let mut pomin = przodkowie(ja, &lista);
        pomin.insert(ja);
        let z = rozpoznaj_dzialajace(&u.root, &u.dane, &lista);
        let mut cele = Vec::new();
        for (jednostka, p) in z.wykonawcy.into_iter().chain(z.bramy.into_iter().map(|p| (None, p))) {
            if pomin.insert(p.pid) {
                wynik.opisy.insert(jednostka.unwrap_or_else(|| p.opis()));
                cele.push(p);
            }
        }
        if cele.is_empty() {
            wynik.zywe.clear();
            break;
        }
        wynik.zywe = zakoncz_z(&cele, czas, przerwanie)?.iter().map(Proces::opis).collect();
    }
    Ok(wynik)
}

/// Zatrzymuje bramy tej instalacji uruchomione bez nadzorcy. `None`: nie ma żadnej. Wykonawcy zadań zostają: łączą się
/// z bramą nadzorcy, gdy ta wstanie.
pub(crate) fn zatrzymaj_obce_bramy(root: &Path, dane: &Path) -> Result<Option<Zatrzymane>, BladOd> {
    let mut przerwanie = || Ok(());
    let bramy = rozpoznaj_dzialajace(root, dane, &procesy_z(&mut przerwanie)?).bramy;
    if bramy.is_empty() {
        return Ok(None);
    }
    let zywe = zakoncz_z(&bramy, CZAS_NA_KONIEC, &mut przerwanie)?;
    Ok(Some(Zatrzymane {
        opisy: bramy.iter().map(Proces::opis).collect(),
        zywe: zywe.iter().map(Proces::opis).collect(),
    }))
}

/// Prawdziwe procesy, które w `/proc` wyglądają jak Hermes tej instalacji (powłoka z `argv[0]` Pythona Hermesa).
#[cfg(all(test, target_os = "linux"))]
pub(crate) mod proba {
    use std::os::unix::process::CommandExt;
    use std::path::Path;
    use std::process::{Child, Command};
    use std::sync::atomic::{AtomicU32, Ordering};

    pub(crate) const WYKONAWCA: &[&str] = &["-P", "-m", "hermes_cli.kanban_worker_client"];
    pub(crate) const BRAMA_WYKONAWCY: &[&str] = &[
        "-m",
        "hermes_cli.main",
        "--profile",
        "default",
        "gateway",
        "run",
        "--quiet",
        "--idle-exit",
    ];

    /// `uparty` nie kończy się na SIGTERM.
    pub(crate) fn hermes(root: &Path, dane: &Path, argumenty: &[&str], uparty: bool) -> Child {
        static LICZNIK: AtomicU32 = AtomicU32::new(0);
        let gotowy = root.join(format!("gotowy-{}", LICZNIK.fetch_add(1, Ordering::Relaxed)));
        std::fs::create_dir_all(root).unwrap();
        let pulapka = if uparty { "trap '' TERM; " } else { "" };
        let dziecko = Command::new("/bin/sh")
            .arg0(root.join("program/hermes/venv/bin/python"))
            .arg("-c")
            .arg(format!("{pulapka}: > \"$GOTOWY\"; while :; do sleep 0.05; done"))
            .args(argumenty)
            .env("HERMES_HOME", dane)
            .env("GOTOWY", &gotowy)
            .spawn()
            .unwrap();
        while !gotowy.exists() {
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        dziecko
    }

    pub(crate) fn zyje(pid: u32) -> bool {
        crate::nadzorca::odcisk_procesu(Some(i64::from(pid))).is_some()
    }

    pub(crate) fn dobij(mut dziecko: Child) {
        let _ = dziecko.kill();
        let _ = dziecko.wait();
    }
}

#[cfg(test)]
mod testy {
    use super::*;
    use jarvo_fundament::testowe::Katalog;
    use std::collections::HashMap;
    use std::ffi::OsString;

    fn uklad(t: &Katalog) -> Uklad {
        let env = HashMap::from([("JARVO_ROOT".to_owned(), OsString::from(t.sciezka()))]);
        let u = jarvo_fundament::sciezki::uklad(&env).unwrap();
        std::fs::create_dir_all(&u.dane).unwrap();
        u
    }

    fn proces(pid: i32, polecenie: &str) -> Proces {
        Proces {
            pid,
            rodzic: 1,
            program: polecenie.split(' ').next().unwrap().to_owned(),
            polecenie: polecenie.to_owned(),
            start: None,
        }
    }

    fn pidy(lista: &[Proces]) -> Vec<i32> {
        lista.iter().map(|p| p.pid).collect()
    }

    #[test]
    fn jednostka_wykonawcy_z_cgroup() {
        let grupa =
            "0::/user.slice/user-1000.slice/user@1000.service/app.slice/hermes-worker-kanban-t_0a-run-3.scope\n";
        assert_eq!(
            jednostka_z_grup(grupa).as_deref(),
            Some("hermes-worker-kanban-t_0a-run-3.scope")
        );
        assert_eq!(jednostka_z_grup("0::/user.slice/jarvo.service\n"), None);
    }

    #[test]
    fn obca_brama_to_tylko_gateway_run_bez_nadzorcy_z_tych_samych_danych() {
        let (root, dane) = (Path::new("/j"), Path::new("/j/dane"));
        let py = "/j/program/hermes/venv/bin/python";
        let lista = [
            proces(
                1,
                &format!("{py} -P -m hermes_cli.main gateway run --external-supervisor"),
            ),
            proces(
                2,
                &format!("{py} -m hermes_cli.main --profile default gateway run --quiet --idle-exit"),
            ),
            proces(3, &format!("{py} /j/program/hermes/a6/hermes_cli/main.py gateway run")),
            proces(4, "/bin/bash -c python -m hermes_cli.main gateway run /j/program"),
            proces(5, &format!("{py} -m hermes_cli.main chat -q gateway run")),
            proces(6, &format!("{py} -m hermes_cli.main gateway run --quiet")),
            proces(
                7,
                "/inna/program/hermes/venv/bin/python -m hermes_cli.main gateway run --quiet",
            ),
        ];
        let slady = Slady {
            jednostka: &|_| None,
            // 6: osobna brama profilu, 2: nasze dane, reszta bez odczytu środowiska jak na macOS i Windows
            dom: &|pid| match pid {
                2 => Some("/j/dane".to_owned()),
                6 => Some("/j/dane/profiles/web".to_owned()),
                _ => None,
            },
        };
        let z = rozpoznaj(root, dane, &lista, &slady);
        assert_eq!(pidy(&z.bramy), [2, 3]);
        assert!(z.wykonawcy.is_empty());
    }

    #[test]
    fn wykonawcy_to_cale_jednostki_tej_instalacji_i_klienci_poza_systemd() {
        let (root, dane) = (Path::new("/j"), Path::new("/j/dane"));
        let klient = "-P -m hermes_cli.kanban_worker_client";
        let lista = [
            proces(1, &format!("/j/program/hermes/venv/bin/python {klient}")),
            proces(2, "node serwer.js"),
            proces(3, &format!("/inna/program/hermes/venv/bin/python {klient}")),
            proces(4, "node inny.js"),
            proces(5, &format!("/j/program/hermes/venv/bin/python {klient}")),
            proces(6, "/j/program/hermes/venv/bin/python -m hermes_cli.main chat"),
        ];
        let slady = Slady {
            jednostka: &|pid| match pid {
                1 | 2 => Some("hermes-worker-kanban-t_0a-run-1.scope".to_owned()),
                3 | 4 => Some("hermes-worker-kanban-t_0b-run-2.scope".to_owned()),
                _ => None,
            },
            dom: &|pid| (pid == 3).then(|| "/inna/dane/profiles/web".to_owned()),
        };
        let z = rozpoznaj(root, dane, &lista, &slady);
        let mut znalezione: Vec<(i32, Option<&str>)> = z.wykonawcy.iter().map(|(j, p)| (p.pid, j.as_deref())).collect();
        znalezione.sort_unstable();
        let nasza = Some("hermes-worker-kanban-t_0a-run-1.scope");
        assert_eq!(znalezione, [(1, nasza), (2, nasza), (5, None)]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn praca_konczy_sie_takze_gdy_nie_slucha_sigterm_a_cudza_zostaje() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let inny = Katalog::nowy();
        let wykonawca = proba::hermes(&u.root, &u.dane.join("profiles/web"), proba::WYKONAWCA, true);
        let brama = proba::hermes(&u.root, &u.dane, proba::BRAMA_WYKONAWCY, false);
        let cudza = proba::hermes(
            inny.sciezka(),
            &inny.sciezka().join("dane"),
            proba::BRAMA_WYKONAWCY,
            false,
        );
        let z = zatrzymaj_prace(&u, 0.5, &mut || Ok(())).unwrap();
        assert_eq!((z.opisy.len(), z.zywe.len()), (2, 0), "{z:?}");
        assert!(!proba::zyje(wykonawca.id()) && !proba::zyje(brama.id()));
        assert!(proba::zyje(cudza.id()));
        for p in [wykonawca, brama, cudza] {
            proba::dobij(p);
        }
    }
}
