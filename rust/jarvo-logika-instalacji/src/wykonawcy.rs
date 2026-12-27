//! Procesy, które nie mogą przeżyć bramy: wykonawcy zadań z listy i brama uruchomiona bez nadzorcy.
//!
//! Hermes uruchamia wykonawcę zadania w osobnej jednostce systemd (`hermes-worker-*.scope`), więc wykonawca przeżywa
//! restart bramy. Gdy jej nie zastaje, sam startuje `gateway run --quiet --idle-exit`, a ta trzyma blokadę hosta i
//! brama nadzorcy kończy się kodem 75. 27.12 po `jarvo update --mimo-kart` trwało to 11 minut, a `jarvo doctor` nie
//! widział błędu.

use std::collections::{BTreeMap, BTreeSet, HashSet};
use std::io;
use std::path::Path;
use std::time::{Duration, Instant};

use serde_json::Value;

use crate::cli;
use crate::ekran::Jezyk;
use crate::nadzorca::{self, ta_sama_sciezka, teraz_epoch};
use crate::odinstalowanie::{BladOd, Proces, dodaj_potomkow, procesy_z, przodkowie, zakoncz_z, zawiera_sciezke};
use crate::telefon;
use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::tekst_pythona;
use jarvo_fundament::przenosne::{self, Blokada, Zamek};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki::{LINUX, Uklad};
use jarvo_fundament::sqlite;

/// Sekundy od SIGTERM do SIGKILL.
pub(crate) const CZAS_NA_KONIEC: f64 = 5.0;
/// Ile sekund zadanie może być w stanie „pracuje” bez procesu wykonawcy. Hermes sam oddaje takie zadanie do kolejki
/// w minutę po starcie bramy, dłużej znaczy, że utknęło.
pub(crate) const BEZ_WYKONAWCY_S: f64 = 300.0;
/// Nazwy sprawdzeń w `jarvo doctor`; `jarvo update` porównuje po nich wynik przed i po, więc nie zależą od języka.
pub(crate) const NADZOR_BRAMY: &str = "nadzór bramy";
pub(crate) const ZADANIA: &str = "zadania z listy";
pub(crate) const ZGODA: &str = "JARVO_UPDATE_PRACE";
pub(crate) const NOWA_PRACA: &str =
    "Nie przerwałem nowej pracy. Poprzednia wersja działa dalej. Ponów aktualizację po zakończeniu pracy.";
pub(crate) const BRAK_BLOKADY: &str =
    "Nie udało się wstrzymać przydzielania kart. Poprzednia wersja działa dalej. Ponów aktualizację za chwilę.";
pub(crate) const BRAK_ODCZYTU: &str =
    "Nie można sprawdzić pracy agentów. Sprawdź dostęp do tablic i ponów aktualizację.";

/// Kody instalatora przed jakąkolwiek zmianą działającej wersji. Nie uruchamiamy wtedy instalatora wycofującego.
pub(crate) const ODMOWY: [(i32, &str); 3] = [(71, NOWA_PRACA), (72, BRAK_BLOKADY), (73, BRAK_ODCZYTU)];

pub(crate) fn odmowa_przelaczenia(kod: i32) -> Option<&'static str> {
    ODMOWY.iter().find(|(k, _)| *k == kod).map(|(_, opis)| *opis)
}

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

impl Znalezione {
    /// Bez systemd po śmierci rodzica dziecko znika z drzewa, dlatego zbieramy je przed pierwszym sygnałem.
    fn dodaj_drzewa(&self, lista: &[Proces], pomin: &HashSet<i32>, cele: &mut Vec<Proces>) {
        let mut drzewa: HashSet<i32> = self
            .wykonawcy
            .iter()
            .filter(|(j, p)| j.is_none() && !pomin.contains(&p.pid))
            .map(|(_, p)| p.pid)
            .collect();
        if drzewa.is_empty() {
            return;
        }
        dodaj_potomkow(&mut drzewa, lista, pomin);
        for (_, p) in &self.wykonawcy {
            drzewa.remove(&p.pid);
        }
        cele.extend(lista.iter().filter(|p| drzewa.contains(&p.pid)).cloned());
    }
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

/// Ten sam zamek, co `_dispatch_tick_lock` Hermesa: podczas kontroli i zatrzymywania bramy nie ruszy kolejna karta.
pub(crate) fn wstrzymaj_przydzial(
    u: &Uklad,
    limit: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Vec<Blokada>, BladOd> {
    let od = Instant::now();
    let mut blokady = Vec::new();
    for baza in telefon::bazy_kanbana(u)? {
        let zamek = Zamek::new(&baza.with_file_name("kanban.db.dispatch.lock"), false);
        loop {
            match zamek.zajmij(przerwanie) {
                Ok(blokada) => {
                    blokady.push(blokada);
                    break;
                }
                Err(e) if przenosne::zajety(&e) && od.elapsed() < limit => {
                    jarvo_fundament::sen_z_przerwaniem(0.1, przerwanie).map_err(|_| BladOd::Przerwanie)?;
                }
                Err(_) => return Err(BladOd::Odmowa(BRAK_BLOKADY.to_owned())),
            }
        }
    }
    Ok(blokady)
}

/// Zgoda na przerwanie dotyczy konkretnej próby karty, nie następnej pracy na tej samej karcie.
fn proby_kart(u: &Uklad) -> Result<BTreeSet<String>, BladOd> {
    let blad = || BladOd::Odmowa(BRAK_ODCZYTU.to_owned());
    let mut proby = BTreeSet::new();
    for baza in telefon::bazy_kanbana(u)? {
        if !baza.try_exists().map_err(|_| blad())? {
            continue;
        }
        let db = sqlite::otworz_ro(&baza, Duration::from_secs(2)).map_err(|_| blad())?;
        let tabela = "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='tasks')";
        if !db.query_row(tabela, [], |r| r.get::<_, bool>(0)).map_err(|_| blad())? {
            continue;
        }
        let mut stmt = db
            .prepare("SELECT id, current_run_id, worker_pid FROM tasks WHERE status = 'running'")
            .map_err(|_| blad())?;
        let mut wiersze = stmt.query([]).map_err(|_| blad())?;
        while let Some(w) = wiersze.next().map_err(|_| blad())? {
            let id: String = w.get(0).map_err(|_| blad())?;
            let proba: Option<i64> = w.get(1).map_err(|_| blad())?;
            let pid: Option<i64> = w.get(2).map_err(|_| blad())?;
            proby.insert(serde_json::json!([baza, id, proba, pid]).to_string());
        }
    }
    Ok(proby)
}

fn klucz_wykonawcy(jednostka: Option<&str>, p: &Proces) -> Option<String> {
    if let Some(j) = jednostka {
        return Some(j.to_owned());
    }
    nadzorca::odcisk_procesu(Some(i64::from(p.pid))).map(|od| format!("{}:{od}", p.pid))
}

/// Migawka przy `--mimo-kart`. Sam PID nie wystarcza: podczas instalacji system może użyć go ponownie.
pub(crate) fn do_przerwania(
    u: &Uklad,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<BTreeSet<String>, BladOd> {
    let mut zgoda = proby_kart(u)?;
    let lista = procesy_z(przerwanie)?;
    let z = rozpoznaj_dzialajace(&u.root, &u.dane, &lista);
    zgoda.extend(z.wykonawcy.iter().filter_map(|(j, p)| klucz_wykonawcy(j.as_deref(), p)));
    Ok(zgoda)
}

/// Zatrzymuje wykonawców zadań i bramy bez nadzorcy tej instalacji: SIGTERM, po `czas` sekundach SIGKILL. Omija ten
/// proces i jego przodków, bo aktualizację może puścić agent z własnego zadania.
pub(crate) fn zatrzymaj_prace(
    u: &Uklad,
    zgoda: &BTreeSet<String>,
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Zatrzymane, BladOd> {
    if !proby_kart(u)?.is_subset(zgoda) {
        return Err(BladOd::Odmowa(NOWA_PRACA.to_owned()));
    }
    let ja = std::process::id() as i32;
    let mut wynik = Zatrzymane::default();
    // Kolejny obchód łapie to, co powstało w trakcie poprzedniego (np. brama wystartowana przez wykonawcę).
    for _ in 0..3 {
        let lista = procesy_z(przerwanie)?;
        let mut pomin = przodkowie(ja, &lista);
        pomin.insert(ja);
        let z = rozpoznaj_dzialajace(&u.root, &u.dane, &lista);
        if z.wykonawcy.iter().any(|(j, p)| {
            !pomin.contains(&p.pid) && klucz_wykonawcy(j.as_deref(), p).is_none_or(|k| !zgoda.contains(&k))
        }) {
            return Err(BladOd::Odmowa(NOWA_PRACA.to_owned()));
        }
        let mut cele = Vec::new();
        z.dodaj_drzewa(&lista, &pomin, &mut cele);
        pomin.extend(cele.iter().map(|p| p.pid));
        for (jednostka, p) in z.wykonawcy.into_iter().chain(z.bramy.into_iter().map(|p| (None, p))) {
            if pomin.insert(p.pid) {
                wynik.opisy.insert(jednostka.unwrap_or_else(|| p.opis()));
                cele.push(p);
            }
        }
        if cele.is_empty() {
            break;
        }
        wynik.zywe = zakoncz_z(&cele, czas, przerwanie)?.iter().map(Proces::opis).collect();
        if !wynik.zywe.is_empty() {
            // Kolejny obchód nie rozpozna osieroconego potomka. Nie wolno zgubić wyniku kontroli po SIGKILL.
            break;
        }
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

struct Zadanie {
    id: String,
    pid: Option<i64>,
    odcisk: Option<String>,
    /// Ostatni ślad pracy: start albo znak życia, a bez PID-u wykonawcy także koniec rezerwacji zadania.
    slad: f64,
}

impl Zadanie {
    fn zyje(&self) -> bool {
        let Some(odcisk) = nadzorca::odcisk_procesu(self.pid) else {
            return false;
        };
        // Hermes zapisuje „<start systemu>|<start procesu>”; na Linuksie start procesu to ta sama liczba co nasz odcisk.
        match self.odcisk.as_deref().and_then(|o| o.rsplit_once('|')) {
            Some((_, start)) if LINUX => start == odcisk,
            _ => true,
        }
    }
}

/// Zadania w stanie „pracuje” ze wszystkich tablic. Bazy, której nie da się odczytać, nie zgłaszamy: robi to Hermes.
fn pracujace(u: &Uklad) -> Result<Vec<Zadanie>, Blad> {
    let mut wynik = Vec::new();
    for baza in telefon::bazy_kanbana(u)?.iter().filter(|b| b.is_file()) {
        let mut czekanie = |s: Option<f64>| {
            if let Some(s) = s {
                std::thread::sleep(Duration::from_secs_f64(s));
            }
            Ok::<(), Blad>(())
        };
        let zadania = sqlite::odczyt(baza, Duration::from_secs(2), &mut czekanie, |db| {
            db.prepare(
                "SELECT id, worker_pid, CAST(worker_started_at AS TEXT), \
                 CAST(MAX(COALESCE(started_at, 0), COALESCE(last_heartbeat_at, 0), \
                 CASE WHEN worker_pid IS NULL THEN COALESCE(claim_expires, 0) ELSE 0 END) AS REAL) \
                 FROM tasks WHERE status = 'running' ORDER BY id",
            )?
            .query_map([], |w| {
                Ok(Zadanie {
                    id: w.get(0)?,
                    pid: w.get(1)?,
                    odcisk: w.get(2)?,
                    slad: w.get(3)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()
        })?;
        wynik.extend(zadania.unwrap_or_default());
    }
    Ok(wynik)
}

/// Kiedy ostatnio wstała brama nadzorcy (epoch): dopiero od tej chwili ma kto odebrać zadanie po zmarłym wykonawcy.
fn start_bramy(brama: Option<&Value>) -> f64 {
    ["od", "gotowa_od"]
        .iter()
        .filter_map(|k| brama?.get(*k)?.as_str())
        .filter_map(|t| chrono::DateTime::parse_from_rfc3339(t).ok())
        .map(|t| t.timestamp() as f64)
        .fold(0.0, f64::max)
}

/// Dwa wiersze `jarvo doctor`: czy brama działa pod nadzorcą i czy każde pracujące zadanie ma żywego wykonawcę.
/// `stan` to odpowiedź nadzorcy, `None` = serwis nie działa.
pub(crate) fn sprawdzenia(u: &Uklad, stan: Option<&Value>, jezyk: Jezyk) -> Result<Vec<Value>, Blad> {
    let brama = stan.and_then(|s| s.get("uslugi")?.get("brama"));
    let procesy = procesy_z(&mut || Ok(())).unwrap_or_default();
    let obce = rozpoznaj_dzialajace(&u.root, &u.dane, &procesy).bramy;
    let mut opisy = Vec::new();
    if let Some(b) = brama.filter(|b| b.get("stan").and_then(Value::as_str) == Some("ponowienie")) {
        let powod = b.get("powod").map(tekst_pythona).unwrap_or_default();
        opisy.push(jezyk.wybierz(
            format!("brama nie działa, nadzorca czeka z ponownym startem ({powod})"),
            format!("the gateway is down and the supervisor is waiting to start it again ({powod})"),
        ));
    }
    if !obce.is_empty() {
        let lista = obce.iter().map(Proces::opis).collect::<Vec<_>>().join(", ");
        opisy.push(jezyk.wybierz(
            format!("brama tej instalacji działa poza nadzorcą: {lista}"),
            format!("a gateway of this installation runs outside the supervisor: {lista}"),
        ));
    }
    let nadzor = if opisy.is_empty() {
        let opis = jezyk.wybierz(
            "żadna brama nie działa poza nadzorcą",
            "no gateway runs outside the supervisor",
        );
        cli::wynik(NADZOR_BRAMY, "ok", opis, "")
    } else {
        let rada = if stan.is_some() {
            jezyk.wybierz(
                "Uruchom `jarvo serwis --restart brama`: nadzorca zatrzyma obcą bramę i wystartuje swoją. Gdy to nie \
                 pomoże, przyczynę pokaże `jarvo logs brama`.",
                "Run `jarvo serwis --restart brama`: the supervisor stops the stray gateway and starts its own. If \
                 that doesn't help, `jarvo logs brama` shows the cause.",
            )
        } else {
            jezyk.wybierz(
                "Uruchom `jarvo up`: nadzorca zatrzyma obcą bramę i wystartuje swoją.",
                "Run `jarvo up`: the supervisor stops the stray gateway and starts its own.",
            )
        };
        cli::wynik(NADZOR_BRAMY, "blad", &opisy.join("; "), rada)
    };

    let granica = teraz_epoch() - BEZ_WYKONAWCY_S;
    let bez_wykonawcy: Vec<String> = if start_bramy(brama) > granica {
        Vec::new()
    } else {
        let zadania = pracujace(u)?.into_iter().filter(|z| z.slad <= granica && !z.zyje());
        zadania.map(|z| z.id).collect()
    };
    let zadania = if bez_wykonawcy.is_empty() {
        let opis = jezyk.wybierz(
            "żadne nie czeka na wykonawcę, który już nie działa",
            "none waits for a worker that is gone",
        );
        cli::wynik(ZADANIA, "ok", opis, "")
    } else {
        let lista = bez_wykonawcy.join(", ");
        let minuty = (BEZ_WYKONAWCY_S / 60.0) as i64;
        let opis = jezyk.wybierz(
            format!("w stanie „pracuje” od ponad {minuty} min bez działającego wykonawcy: {lista}"),
            format!("marked as running for over {minuty} min without a live worker: {lista}"),
        );
        let rada = if stan.is_some() {
            jezyk.wybierz(
                "Uruchom `jarvo serwis --restart brama`: po starcie brama oddaje takie zadania do kolejki. Zadanie, \
                 którego już nie chcesz, odwołasz przez `jarvo flota stop <numer> <powód>`.",
                "Run `jarvo serwis --restart brama`: after its start the gateway puts such tasks back in the queue. \
                 Cancel a task you no longer want with `jarvo flota stop <number> <reason>`.",
            )
        } else {
            jezyk.wybierz(
                "Uruchom `jarvo up`: po starcie brama oddaje takie zadania do kolejki.",
                "Run `jarvo up`: after its start the gateway puts such tasks back in the queue.",
            )
        };
        cli::wynik(ZADANIA, "blad", &opis, rada)
    };
    Ok(vec![nadzor, zadania])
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
    use jarvo_fundament::sciezki::WINDOWS;
    use jarvo_fundament::testowe::Katalog;
    use serde_json::json;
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

    const J: &str = if WINDOWS { "C:\\j" } else { "/j" };
    const INNA: &str = if WINDOWS { "C:\\inna" } else { "/inna" };

    fn pidy(lista: &[Proces]) -> Vec<i32> {
        lista.iter().map(|p| p.pid).collect()
    }

    #[test]
    fn przydzial_wstrzymany_na_wszystkich_tablicach_albo_na_zadnej() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let glowna = Zamek::new(&u.dane.join("kanban.db.dispatch.lock"), false);
        let inna = Zamek::new(&u.dane.join("kanban/boards/inna/kanban.db.dispatch.lock"), false);
        let blokada = inna.zajmij(&mut || Ok(())).unwrap();
        let blad = wstrzymaj_przydzial(&u, Duration::ZERO, &mut || Ok(())).unwrap_err();
        assert!(Jezyk::Pl.przetlumacz(&blad.tekst()).contains("wstrzymać przydzielania"));
        assert!(Jezyk::En.przetlumacz(&blad.tekst()).contains("pause task assignment"));
        drop(glowna.zajmij(&mut || Ok(())).unwrap());
        drop(blokada);
        let _oba = wstrzymaj_przydzial(&u, Duration::ZERO, &mut || Ok(())).unwrap();
        for zamek in [glowna, inna] {
            assert!(przenosne::zajety(&zamek.zajmij(&mut || Ok(())).unwrap_err()));
        }
    }

    #[test]
    fn zwykly_plik_obok_tablic_nie_wstrzymuje_aktualizacji() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let tablice = u.dane.join("kanban/boards");
        std::fs::create_dir_all(tablice.join("web")).unwrap();
        for plik in [".DS_Store", "desktop.ini"] {
            std::fs::write(tablice.join(plik), "x").unwrap();
        }
        rusqlite::Connection::open(tablice.join("web/kanban.db"))
            .unwrap()
            .execute_batch(
                "CREATE TABLE tasks (id TEXT, status TEXT, current_run_id INTEGER, worker_pid INTEGER);
                 INSERT INTO tasks VALUES ('t1', 'running', 1, NULL);",
            )
            .unwrap();
        let blokady = wstrzymaj_przydzial(&u, Duration::ZERO, &mut || Ok(())).unwrap();
        assert_eq!(blokady.len(), 2);
        let proby = proby_kart(&u).unwrap();
        assert!(proby.len() == 1 && proby.first().unwrap().contains("t1"), "{proby:?}");
    }

    #[test]
    fn zgoda_nie_przechodzi_na_kolejna_probe_tej_samej_karty() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let db = rusqlite::Connection::open(u.dane.join("kanban.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE tasks (id TEXT, status TEXT, current_run_id INTEGER, worker_pid INTEGER);
             INSERT INTO tasks VALUES ('t1', 'running', 1, NULL);",
        )
        .unwrap();
        let zgoda = do_przerwania(&u, &mut || Ok(())).unwrap();
        db.execute("UPDATE tasks SET current_run_id = 2", []).unwrap();
        let blad = zatrzymaj_prace(&u, &zgoda, 0.0, &mut || Ok(())).unwrap_err();
        assert_eq!(blad.tekst(), NOWA_PRACA);
        db.execute("ALTER TABLE tasks DROP COLUMN worker_pid", []).unwrap();
        let blad = zatrzymaj_prace(&u, &zgoda, 0.0, &mut || Ok(())).unwrap_err();
        assert!(Jezyk::Pl.przetlumacz(&blad.tekst()).contains("Sprawdź dostęp"));
        assert!(Jezyk::En.przetlumacz(&blad.tekst()).contains("Check access"));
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
        let (root, dane) = (Path::new(J), &Path::new(J).join("dane"));
        let py = &format!("{J}/program/hermes/venv/bin/python");
        let lista = [
            proces(
                1,
                &format!("{py} -P -m hermes_cli.main gateway run --external-supervisor"),
            ),
            proces(
                2,
                &format!("{py} -m hermes_cli.main --profile default gateway run --quiet --idle-exit"),
            ),
            proces(3, &format!("{py} {J}/program/hermes/a6/hermes_cli/main.py gateway run")),
            proces(
                4,
                &format!("/bin/bash -c python -m hermes_cli.main gateway run {J}/program"),
            ),
            proces(5, &format!("{py} -m hermes_cli.main chat -q gateway run")),
            proces(6, &format!("{py} -m hermes_cli.main gateway run --quiet")),
            proces(
                7,
                &format!("{INNA}/program/hermes/venv/bin/python -m hermes_cli.main gateway run --quiet"),
            ),
        ];
        let slady = Slady {
            jednostka: &|_| None,
            // 6: osobna brama profilu, 2: nasze dane, reszta bez odczytu środowiska jak na macOS i Windows
            dom: &|pid| match pid {
                2 => Some(tekst_sciezki(dane)),
                6 => Some(tekst_sciezki(&dane.join("profiles").join("web"))),
                _ => None,
            },
        };
        let z = rozpoznaj(root, dane, &lista, &slady);
        assert_eq!(pidy(&z.bramy), [2, 3]);
        assert!(z.wykonawcy.is_empty());
    }

    #[test]
    fn wykonawcy_to_cale_jednostki_tej_instalacji_i_klienci_poza_systemd() {
        let (root, dane) = (Path::new(J), &Path::new(J).join("dane"));
        let klient = "-P -m hermes_cli.kanban_worker_client";
        let lista = [
            proces(1, &format!("{J}/program/hermes/venv/bin/python {klient}")),
            proces(2, "node serwer.js"),
            proces(3, &format!("{INNA}/program/hermes/venv/bin/python {klient}")),
            proces(4, "node inny.js"),
            proces(5, &format!("{J}/program/hermes/venv/bin/python {klient}")),
            proces(
                6,
                &format!("{J}/program/hermes/venv/bin/python -m hermes_cli.main chat"),
            ),
        ];
        let slady = Slady {
            jednostka: &|pid| match pid {
                1 | 2 => Some("hermes-worker-kanban-t_0a-run-1.scope".to_owned()),
                3 | 4 => Some("hermes-worker-kanban-t_0b-run-2.scope".to_owned()),
                _ => None,
            },
            dom: &|pid| (pid == 3).then(|| tekst_sciezki(&Path::new(INNA).join("dane").join("profiles"))),
        };
        let z = rozpoznaj(root, dane, &lista, &slady);
        let mut znalezione: Vec<(i32, Option<&str>)> = z.wykonawcy.iter().map(|(j, p)| (p.pid, j.as_deref())).collect();
        znalezione.sort_unstable();
        let nasza = Some("hermes-worker-kanban-t_0a-run-1.scope");
        assert_eq!(znalezione, [(1, nasza), (2, nasza), (5, None)]);
    }

    #[test]
    fn poza_systemd_zatrzymujemy_takze_potomkow_wykonawcy_tego_jarva() {
        let klient = "program/hermes/venv/bin/python -m hermes_cli.kanban_worker_client";
        let dziecko = |pid, rodzic| Proces {
            rodzic,
            ..proces(pid, "render")
        };
        let lista = [
            dziecko(14, 13),
            dziecko(13, 12),
            dziecko(12, 10),
            proces(10, &format!("{J}/{klient}")),
            proces(20, &format!("{INNA}/{klient}")),
            dziecko(21, 20),
            dziecko(22, 21),
            dziecko(31, 32),
            dziecko(32, 31),
        ];
        let slady = Slady {
            jednostka: &|_| None,
            dom: &|_| None,
        };
        let z = rozpoznaj(Path::new(J), &Path::new(J).join("dane"), &lista, &slady);
        let mut cele = Vec::new();
        z.dodaj_drzewa(&lista, &HashSet::new(), &mut cele);
        let mut znalezione = pidy(&cele);
        znalezione.sort_unstable();
        assert_eq!(znalezione, [12, 13, 14]);
        cele.clear();
        z.dodaj_drzewa(&lista, &HashSet::from([13]), &mut cele);
        assert_eq!(pidy(&cele), [12]);
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn wykonawca_bez_systemd_nie_zostawia_dzialajacego_programu() {
        use std::io::{BufRead, BufReader};
        use std::os::unix::process::CommandExt;
        use std::process::{Command, Stdio};

        let t = Katalog::nowy();
        let u = uklad(&t);
        let mut wykonawca = Command::new("/bin/sh")
            .arg0(u.root.join("program/hermes/venv/bin/python"))
            .args(["-c", "sleep 15 & echo $!; wait"])
            .args(proba::WYKONAWCA)
            .env("HERMES_HOME", &u.dane)
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let mut wiersz = String::new();
        BufReader::new(wykonawca.stdout.take().unwrap())
            .read_line(&mut wiersz)
            .unwrap();
        let pid = wiersz.trim().parse().unwrap();
        let zgoda = do_przerwania(&u, &mut || Ok(())).unwrap();
        let wynik = zatrzymaj_prace(&u, &zgoda, 0.5, &mut || Ok(()));
        proba::dobij(wykonawca);
        assert!(wynik.unwrap().zywe.is_empty());
        assert!(
            !proba::zyje(pid),
            "program uruchomiony przez wykonawcę pozostał przy życiu"
        );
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
        let zgoda = do_przerwania(&u, &mut || Ok(())).unwrap();
        let z = zatrzymaj_prace(&u, &zgoda, 0.5, &mut || Ok(())).unwrap();
        assert_eq!((z.opisy.len(), z.zywe.len()), (2, 0), "{z:?}");
        assert!(!proba::zyje(wykonawca.id()) && !proba::zyje(brama.id()));
        assert!(proba::zyje(cudza.id()));
        for p in [wykonawca, brama, cudza] {
            proba::dobij(p);
        }
    }

    fn tablica(u: &Uklad, zadania: &[(&str, Option<i64>, Option<String>, f64)]) {
        let db = rusqlite::Connection::open(u.dane.join("kanban.db")).unwrap();
        db.execute_batch(
            "CREATE TABLE IF NOT EXISTS tasks (id TEXT PRIMARY KEY, status TEXT, started_at INTEGER, \
             claim_expires INTEGER, worker_pid INTEGER, worker_started_at INTEGER, last_heartbeat_at INTEGER); \
             DELETE FROM tasks;",
        )
        .unwrap();
        for (id, pid, odcisk, slad) in zadania {
            db.execute(
                "INSERT INTO tasks VALUES (?1, 'running', 1, NULL, ?2, ?3, ?4)",
                rusqlite::params![id, pid, odcisk, *slad as i64],
            )
            .unwrap();
        }
    }

    #[test]
    fn doctor_zglasza_zadanie_bez_zywego_wykonawcy() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let ja = i64::from(std::process::id());
        let odcisk = nadzorca::odcisk_procesu(Some(ja)).unwrap();
        let dawno = teraz_epoch() - BEZ_WYKONAWCY_S - 60.0;
        let mut zadania = vec![
            ("t_martwe", Some(999_999_999), None, dawno),
            ("t_swieze", Some(999_999_999), None, teraz_epoch() - 30.0),
            ("t_zywe", Some(ja), Some(format!("start-systemu|{odcisk}")), dawno),
        ];
        if LINUX {
            // ten sam PID po innym procesie
            zadania.push(("t_pid", Some(ja), Some("start-systemu|1".to_owned()), dawno));
        }
        tablica(&u, &zadania);
        let oczekiwane = if LINUX { "t_martwe, t_pid" } else { "t_martwe" };
        let stan = |od: f64| json!({"uslugi": {"brama": {"stan": "dziala", "od": nadzorca::iso(Some(od))}}});
        let pl = sprawdzenia(&u, Some(&stan(dawno)), Jezyk::Pl).unwrap();
        assert_eq!((&pl[1]["nazwa"], &pl[1]["stan"]), (&json!(ZADANIA), &json!("blad")));
        assert_eq!(
            pl[1]["opis"],
            json!(format!(
                "w stanie „pracuje” od ponad 5 min bez działającego wykonawcy: {oczekiwane}"
            ))
        );
        assert!(
            pl[1]["rada"]
                .as_str()
                .unwrap()
                .contains("Uruchom `jarvo serwis --restart brama`")
        );
        let en = sprawdzenia(&u, None, Jezyk::En).unwrap();
        assert_eq!((&en[1]["nazwa"], &en[1]["stan"]), (&json!(ZADANIA), &json!("blad")));
        assert_eq!(
            en[1]["opis"],
            json!(format!(
                "marked as running for over 5 min without a live worker: {oczekiwane}"
            ))
        );
        assert!(en[1]["rada"].as_str().unwrap().starts_with("Run `jarvo up`"));
        // Tuż po starcie bramy (np. po aktualizacji) zadanie ma jeszcze czas wrócić do kolejki.
        let po_starcie = sprawdzenia(&u, Some(&stan(teraz_epoch() - 30.0)), Jezyk::Pl).unwrap();
        assert_eq!(po_starcie[1]["stan"], json!("ok"));
        tablica(&u, &zadania[1..3]);
        assert_eq!(sprawdzenia(&u, None, Jezyk::Pl).unwrap()[1]["stan"], json!("ok"));
    }

    #[test]
    fn doctor_zglasza_brame_w_ponowieniu() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let powod = "kod 75: usługa poprosiła o restart, 7. raz z rzędu po 6 s działania; ponowienie za 300 s";
        let stan = json!({"uslugi": {"brama": {"stan": "ponowienie", "ostatni_kod": 75, "powod": powod}}});
        for (jezyk, opis, rada) in [
            (
                Jezyk::Pl,
                "brama nie działa, nadzorca czeka z ponownym startem",
                "Uruchom `jarvo serwis",
            ),
            (
                Jezyk::En,
                "the gateway is down and the supervisor is waiting",
                "Run `jarvo serwis",
            ),
        ] {
            let w = &sprawdzenia(&u, Some(&stan), jezyk).unwrap()[0];
            assert_eq!((&w["nazwa"], &w["stan"]), (&json!(NADZOR_BRAMY), &json!("blad")));
            let tekst = w["opis"].as_str().unwrap();
            assert!(tekst.starts_with(opis) && tekst.contains(powod), "{tekst}");
            assert!(w["rada"].as_str().unwrap().starts_with(rada), "{w}");
        }
        let dziala = json!({"uslugi": {"brama": {"stan": "dziala", "gotowa": true}}});
        assert_eq!(
            sprawdzenia(&u, Some(&dziala), Jezyk::Pl).unwrap()[0]["stan"],
            json!("ok")
        );
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn doctor_zglasza_brame_poza_nadzorca() {
        let t = Katalog::nowy();
        let u = uklad(&t);
        let brama = proba::hermes(&u.root, &u.dane, proba::BRAMA_WYKONAWCY, false);
        let dziala = json!({"uslugi": {"brama": {"stan": "dziala", "gotowa": true}}});
        for (jezyk, opis) in [
            (Jezyk::Pl, "brama tej instalacji działa poza nadzorcą: "),
            (
                Jezyk::En,
                "a gateway of this installation runs outside the supervisor: ",
            ),
        ] {
            let w = &sprawdzenia(&u, Some(&dziala), jezyk).unwrap()[0];
            assert_eq!(w["stan"], json!("blad"));
            let tekst = w["opis"].as_str().unwrap();
            assert!(
                tekst.starts_with(opis) && tekst.contains(&brama.id().to_string()),
                "{tekst}"
            );
        }
        proba::dobij(brama);
    }
}
