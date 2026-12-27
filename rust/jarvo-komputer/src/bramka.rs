//! Bramka sterownika ekranu dla Hermesa (`komputer/jarvo_cua.py`): manifest, powiadomienia karty i grupy,
//! rozmowa MCP przez kanał `cua` usługi Komputera, budzenie natywnym `jarvo` obok binarki i odmowy.
//! Przekład 1:1 z `rust/jarvo-rdzen/src/komputer_jarvo_cua.rs` (gałąź `rust-ob-reszta-komputer_jarvo_cua`),
//! bez adapterów Pythona: kanał z `jarvo_logika_komputera::komputer_kanal`, proces z `jarvo_fundament::proces`.

#[cfg(test)]
mod testy_natywne;

pub(crate) use crate::wtyczka::stale::{GRUPA_ENV, KARTA_EKRANU_ENV, ROZMOWA_ENV};
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant};

use jarvo_fundament::json::{dumps, prawdziwa};
use jarvo_fundament::otoczenie::Proces;
use jarvo_fundament::przenosne::{self, Kodowanie};
use jarvo_fundament::sciezka::tekst_sciezki;
use jarvo_fundament::sciezki;
use jarvo_fundament::{Blad, Rodzaj};
use jarvo_logika_instalacji::{nadzorca, srodowisko};
use jarvo_logika_komputera::komputer_kanal as kanal;
use serde_json::{Map, Value, json};

pub(crate) const WERSJA_STEROWNIKA: &str = "0.21.0";
pub(crate) const WYLACZONY: &str = "Komputer Jarva jest wyłączony albo jeszcze startuje. Włącz go na komputerze z Jarvem: \
                             jarvo komputer on (docs/KOMPUTER.md).";
pub(crate) const BEZ_KANALU_NATYWNIE: &str = "Komputer Jarva działa, ale jego kanał sterownika nie odpowiada: \
                                        jarvo komputer status, jarvo logs komputer (docs/KOMPUTER.md).";
pub(crate) const KOD_ODMOWY: i32 = 64;
pub(crate) const KOD_BRAK_KOMPUTERA: i32 = 69;
pub(crate) const PO_KONCU_WEJSCIA: f64 = 2.0;
pub(crate) const KARTA_ENV: &str = "HERMES_KANBAN_TASK";
pub(crate) const TABLICA_ENV: &str = "HERMES_KANBAN_BOARD";

pub(crate) const POMOC: &str = "\
cua-driver (bramka Jarvo)

Użycie: cua-driver <czasownik>
  mcp [--no-overlay]   serwer MCP na stdin/stdout (sterownik w Komputerze Jarva)
  manifest             opis wywołania MCP (JSON)
  status               czy Komputer Jarva odpowiada
  obudz                natywnie: uśpiony albo jeszcze nie włączany Komputer wstaje (jarvo komputer on)
  --version            wersja sterownika

Pozostałe czasowniki (check-update, update, install, skills, extension, serve, stop, call, ...) są wyłączone.
";

fn env(nazwa: &str) -> Option<String> {
    std::env::var(nazwa).ok()
}

fn pelna_grupa(s: &str) -> bool {
    let n = s.chars().count();
    (16..=64).contains(&n) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn pelna_karta(s: &str) -> bool {
    let n = s.chars().count();
    (1..=64).contains(&n) && s.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-')
}

fn pelna_tablica(s: &str) -> bool {
    let mut znaki = s.chars();
    let Some(pierwszy) = znaki.next() else {
        return false;
    };
    if !(pierwszy.is_ascii_lowercase() || pierwszy.is_ascii_digit()) {
        return false;
    }
    let mut n = 1;
    for z in znaki {
        if !(z.is_ascii_lowercase() || z.is_ascii_digit() || z == '_' || z == '-') {
            return false;
        }
        n += 1;
        if n > 64 {
            return false;
        }
    }
    true
}

fn linia_json(mapa: Map<String, Value>) -> Vec<u8> {
    let mut tekst = dumps(&Value::Object(mapa), true, false, None);
    tekst.push('\n');
    tekst.into_bytes()
}

/// Wiersz MCP z grupą ekranu procesu agenta, jego kartą kanbana i rozmową Hermesa dla wejścia.
pub(crate) fn powiadomienie_grupy() -> Vec<u8> {
    let grupa = env(GRUPA_ENV).unwrap_or_default();
    if !pelna_grupa(&grupa) {
        return Vec::new();
    }
    let mut params = Map::new();
    params.insert("grupa".to_owned(), Value::String(grupa));
    let karta_raw = env(KARTA_EKRANU_ENV)
        .filter(|s| !s.is_empty())
        .or_else(|| env(KARTA_ENV).filter(|s| !s.is_empty()))
        .unwrap_or_default();
    let karta = jarvo_fundament::system::py_strip(&karta_raw);
    if pelna_karta(karta) {
        params.insert("karta".to_owned(), Value::String(karta.to_owned()));
    }
    let rozmowa_raw = env(ROZMOWA_ENV).unwrap_or_default();
    let rozmowa = jarvo_fundament::system::py_strip(&rozmowa_raw);
    if pelna_karta(rozmowa) {
        params.insert("rozmowa".to_owned(), Value::String(rozmowa.to_owned()));
    }
    let mut mapa = Map::new();
    mapa.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
    mapa.insert(
        "method".to_owned(),
        Value::String("notifications/jarvo/grupa".to_owned()),
    );
    mapa.insert("params".to_owned(), Value::Object(params));
    linia_json(mapa)
}

/// Wiersz MCP z kartą kanbana pracownika dla wejścia natywnego.
pub(crate) fn powiadomienie_karty() -> Vec<u8> {
    let karta_raw = env(KARTA_ENV).unwrap_or_default();
    let karta = jarvo_fundament::system::py_strip(&karta_raw);
    let tablica_raw = env(TABLICA_ENV).unwrap_or_default();
    let dolna = jarvo_fundament::system::py_strip(&tablica_raw).to_lowercase();
    let tablica = if dolna.is_empty() { "default".to_owned() } else { dolna };
    if !pelna_karta(karta) || !pelna_tablica(&tablica) {
        return Vec::new();
    }
    let mut params = Map::new();
    params.insert("karta".to_owned(), Value::String(karta.to_owned()));
    params.insert("tablica".to_owned(), Value::String(tablica));
    let mut mapa = Map::new();
    mapa.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
    mapa.insert(
        "method".to_owned(),
        Value::String("notifications/jarvo/karta".to_owned()),
    );
    mapa.insert("params".to_owned(), Value::Object(params));
    linia_json(mapa)
}

fn pid_uslugi(root: &Path) -> Option<i64> {
    match kanal::pid_uslugi(root) {
        Some(Value::Number(n)) => n.as_i64().or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok())),
        Some(Value::Bool(true)) => Some(1),
        _ => None,
    }
}

/// Czy Komputer Jarva odpowiada na kanale `ster` dla korzenia z otoczenia.
fn komputer_dostepny(root: Option<&str>) -> bool {
    let Some(root) = root.filter(|r| !r.is_empty()) else {
        return false;
    };
    let root_path = Path::new(root);
    let Ok(adres) = kanal::adres(root_path, "ster") else {
        return false;
    };
    let pid = pid_uslugi(root_path);
    let polecenie = json!({"polecenie": "stan"});
    match kanal::zapytaj(&adres, &polecenie, 3.0, pid, 1 << 20, &mut || Ok(())) {
        Ok(Value::Object(mapa)) => mapa.get("ok").is_some_and(prawdziwa),
        _ => false,
    }
}

/// Wyłączony Komputer albo działający bez odpowiadającego kanału sterownika.
fn powod_braku() -> String {
    if let Some(root) = env("JARVO_ROOT").filter(|r| !r.is_empty())
        && let Some(pid) = pid_uslugi(Path::new(root.as_str()))
        && pid != 0
    {
        return BEZ_KANALU_NATYWNIE.to_owned();
    }
    WYLACZONY.to_owned()
}

fn sciezka_biezacej_binarki() -> PathBuf {
    if let Ok(p) = std::env::current_exe() {
        return jarvo_fundament::system::abspath(p.as_os_str()).unwrap_or(p);
    }
    let pierwszy = std::env::args_os()
        .next()
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from("jarvo-komputer"));
    jarvo_fundament::system::abspath(pierwszy.as_os_str()).unwrap_or(pierwszy)
}

/// Manifest w formacie, który sprawdza Hermes (wersja, wywołanie MCP, flagi czasowników).
/// MCP uruchamia bieżącą binarkę z czasownikiem `mcp`.
pub(crate) fn manifest() -> Value {
    let exe = sciezka_biezacej_binarki();
    let sciezka = tekst_sciezki(&exe);
    let flagi: [(&str, &[&str]); 4] = [
        ("mcp", &["--socket", "--grant", "--no-overlay"]),
        (
            "serve",
            &[
                "--socket",
                "--permission-mode",
                "--capability-manifest",
                "--approve-capability-manifest",
                "--embedded",
            ],
        ),
        ("stop", &["--socket"]),
        ("status", &["--socket"]),
    ];
    let mut wywolanie = Map::new();
    wywolanie.insert("command".to_owned(), Value::String(sciezka.clone()));
    wywolanie.insert("args".to_owned(), json!(["mcp"]));
    let mut podpolecenia = Vec::with_capacity(flagi.len());
    for (nazwa, argumenty) in flagi {
        let mut opis = Map::new();
        opis.insert("name".to_owned(), Value::String(nazwa.to_owned()));
        opis.insert(
            "args".to_owned(),
            Value::Array(
                argumenty
                    .iter()
                    .map(|f| {
                        let mut a = Map::new();
                        a.insert("name".to_owned(), Value::String((*f).to_owned()));
                        Value::Object(a)
                    })
                    .collect(),
            ),
        );
        podpolecenia.push(Value::Object(opis));
    }
    let mut mapa = Map::new();
    mapa.insert("binary_version".to_owned(), Value::String(WERSJA_STEROWNIKA.to_owned()));
    mapa.insert("binary_path".to_owned(), Value::String(sciezka));
    mapa.insert("gateway".to_owned(), Value::String("jarvo".to_owned()));
    mapa.insert("backend".to_owned(), Value::String("cdp".to_owned()));
    mapa.insert("mcp_invocation".to_owned(), Value::Object(wywolanie));
    mapa.insert("subcommands".to_owned(), Value::Array(podpolecenia));
    Value::Object(mapa)
}

/// Zamek obejmuje odczyt decyzji właściciela, włączenie usługi i oczekiwanie na jej kanał.
fn obudz(root: &str) -> bool {
    obudz_z(
        root,
        || komputer_dostepny(Some(root)),
        |sciezka, ust| match uruchom_usluge(sciezka, ust) {
            Ok(gotowa) => gotowa,
            Err(e) => {
                eprintln!("Komputer Jarva: {e}");
                false
            }
        },
    )
}

pub(crate) fn obudz_z(root: &str, dostepny: impl FnOnce() -> bool, uruchom: impl FnOnce(&Path, Value) -> bool) -> bool {
    let root_path = Path::new(root);
    let stan = kanal::katalog_stanu(root_path);
    let zamek = przenosne::Zamek::new(&stan.join("obudz.lock"), true);
    let Ok(_blokada) = zamek.zajmij(&mut || Ok(())) else {
        return false;
    };
    if dostepny() {
        return true;
    }
    let ust = match przenosne::czytaj_tekst(&stan.join("ustawienia.json"), Kodowanie::Utf8, 10) {
        Ok(tekst) => match serde_json::from_str::<Value>(&tekst) {
            Ok(wartosc) => wartosc,
            Err(_) => return false,
        },
        Err(e) => {
            if e.zrodlo_systemu().is_some_and(|z| z.kind() == io::ErrorKind::NotFound) {
                json!({})
            } else {
                return false;
            }
        }
    };
    let Some(mapa) = ust.as_object() else {
        return false;
    };
    let uspiony = mapa.get("uspiony").is_some_and(prawdziwa);
    if !(uspiony || !mapa.contains_key("wlaczony")) {
        return false;
    }
    uruchom(root_path, ust)
}

fn uruchom_usluge(root: &Path, mut ust: Value) -> Result<bool, Box<dyn std::error::Error>> {
    use std::process::{Command, Stdio};
    let u = sciezki::uklad(&Proces)?;
    let Some(program) = crate::przegladarka::program(None, None).filter(|p| Path::new(p).is_file()) else {
        eprintln!("{}", jarvo_logika_instalacji::chrome::brak(None, None));
        return Ok(false);
    };
    let ekran: Map<_, _> = ["DISPLAY", "WAYLAND_DISPLAY", "XAUTHORITY"]
        .into_iter()
        .filter_map(|k| {
            env(k)
                .filter(|v| !v.trim().is_empty())
                .map(|v| (k.to_owned(), Value::String(v)))
        })
        .collect();
    if ust["okno"].is_null() {
        ust["okno"] =
            json!(!cfg!(target_os = "linux") || ekran.contains_key("DISPLAY") || ekran.contains_key("WAYLAND_DISPLAY"));
    }
    if cfg!(target_os = "linux") && prawdziwa(&ust["okno"]) && !ekran.is_empty() {
        ust["ekran"] = Value::Object(ekran);
    }
    ust["wlaczony"] = json!(true);
    for pole in ["uspiony", "chrome", "wersja", "sha256", "strona_testowa", "proba"] {
        ust[pole] = Value::Null;
    }
    if env(crate::przegladarka::ZMIENNA_PROBY).is_some_and(|s| !s.trim().is_empty()) {
        ust["proba"] = Value::String(program);
    }
    let ustawienia = kanal::katalog_stanu(root).join("ustawienia.json");
    let pod_nadzorca = nadzorca::zajety(&u, &nadzorca::BezPrzerwania)?;
    przenosne::zapisz_atomowo(
        &ustawienia,
        format!("{}\n", dumps(&ust, false, false, Some(2))).as_bytes(),
        Some(0o600),
        20,
    )?;
    let mut dziecko = if pod_nadzorca {
        None
    } else {
        std::fs::create_dir_all(&u.logi)?;
        let log = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(u.logi.join("komputer.log"))?;
        let mut cmd = Command::new(std::env::current_exe()?);
        cmd.arg("usluga")
            .arg("--korzen")
            .arg(root)
            .env_clear()
            .envs(std::env::vars_os().filter(|(k, _)| k.to_str().is_some_and(srodowisko::przechodzi)))
            .stdin(Stdio::null())
            .stdout(log.try_clone()?)
            .stderr(log);
        #[cfg(unix)]
        // SAFETY: setsid w procesie potomnym przed exec, bez użycia pamięci procesu nadrzędnego. Usługa zostaje, gdy
        // znika sesja agenta, który ją obudził.
        unsafe {
            std::os::unix::process::CommandExt::pre_exec(&mut cmd, || {
                if libc::setsid() == -1 {
                    return Err(io::Error::last_os_error());
                }
                Ok(())
            });
        }
        #[cfg(windows)]
        std::os::windows::process::CommandExt::creation_flags(&mut cmd, 0x0800_0200);
        Some(cmd.spawn()?)
    };
    let koniec = Instant::now() + Duration::from_secs(120);
    while Instant::now() < koniec {
        if komputer_dostepny(root.to_str()) {
            return Ok(true);
        }
        if let Some(p) = dziecko.as_mut()
            && p.try_wait()?.is_some()
        {
            return Ok(false);
        }
        thread::sleep(Duration::from_millis(100));
    }
    Ok(false)
}

fn czy_blad_kanalu(b: &Blad) -> bool {
    matches!(
        b,
        Blad::Komunikat {
            rodzaj: Rodzaj::Kanalu,
            ..
        }
    )
}

fn czy_blad_os(b: &Blad) -> bool {
    matches!(b, Blad::System { .. })
}

fn czy_timeout(b: &Blad) -> bool {
    matches!(
        b,
        Blad::System { zrodlo, .. } if zrodlo.kind() == io::ErrorKind::TimedOut
    )
}

fn tekst_bledu(b: &Blad) -> String {
    b.to_string()
}

fn polacz(root: &str) -> Result<kanal::Strumien, Blad> {
    let root_path = Path::new(root);
    let adres = kanal::adres(root_path, "cua")?;
    let pid = pid_uslugi(root_path);
    let strumien = kanal::polacz(&adres, 5.0, pid, &mut || Ok(()))?;
    let mut powiadomienie = powiadomienie_karty();
    powiadomienie.extend_from_slice(&powiadomienie_grupy());
    strumien.sendall(&powiadomienie, &mut || Ok(()))?;
    Ok(strumien)
}

/// MCP na stdin/stdout ↔ kanał `cua` usługi Komputera (potok albo gniazdo), bajt w bajt. Potok Windows nie ma
/// półzamknięcia: po końcu stdin bramka czyta jeszcze najwyżej PO_KONCU_WEJSCIA s i kończy.
fn pompuj_natywnie(root: &str) -> i32 {
    let strumien = match polacz(root) {
        Ok(s) => s,
        Err(pierwszy) => {
            if !(czy_blad_kanalu(&pierwszy) || czy_blad_os(&pierwszy)) {
                eprintln!("{}", tekst_bledu(&pierwszy));
                return KOD_BRAK_KOMPUTERA;
            }
            let drugi = if obudz(root) { polacz(root) } else { Err(pierwszy) };
            match drugi {
                Ok(s) => s,
                Err(e2) if czy_blad_kanalu(&e2) || czy_blad_os(&e2) => {
                    let powod = powod_braku();
                    eprintln!("{powod} ({})", tekst_bledu(&e2));
                    return KOD_BRAK_KOMPUTERA;
                }
                Err(e2) => {
                    eprintln!("{}", tekst_bledu(&e2));
                    return KOD_BRAK_KOMPUTERA;
                }
            }
        }
    };
    let strumien = Arc::new(strumien);
    let koniec_wejscia = Arc::new(Mutex::new(None::<Instant>));
    let s_wejscie = Arc::clone(&strumien);
    let k_wejscie = Arc::clone(&koniec_wejscia);
    let _ = thread::Builder::new().name("bramka-wejscie".to_owned()).spawn(move || {
        let mut stdin = io::stdin();
        let mut bufor = vec![0u8; 1 << 16];
        loop {
            match stdin.read(&mut bufor) {
                Ok(0) => break,
                Ok(n) => {
                    if s_wejscie.sendall(&bufor[..n], &mut || Ok(())).is_err() {
                        break;
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(_) => break,
            }
        }
        let teraz = Instant::now();
        {
            let mut g = k_wejscie.lock().unwrap_or_else(|p| p.into_inner());
            *g = Some(teraz);
        }
        let _ = s_wejscie.shutdown(1);
    });
    if strumien.ustaw_timeout(Some(0.5)).is_err() {
        strumien.zamknij();
        return 0;
    }
    let stdout_handle = io::stdout();
    let mut wyjscie = stdout_handle.lock();
    loop {
        match strumien.recv(1 << 16, &mut || Ok(())) {
            Ok(dane) => {
                if dane.is_empty() {
                    break;
                }
                if wyjscie.write_all(&dane).is_err() || wyjscie.flush().is_err() {
                    break;
                }
            }
            Err(e) => {
                if czy_timeout(&e) {
                    let minelo = {
                        let g = koniec_wejscia.lock().unwrap_or_else(|p| p.into_inner());
                        g.is_some_and(|od| od.elapsed() > Duration::from_secs_f64(PO_KONCU_WEJSCIA))
                    };
                    if minelo {
                        break;
                    }
                    continue;
                }
                break;
            }
        }
    }
    strumien.zamknij();
    0
}

/// `cua-driver <czasownik>`: odpowiedzi stałe, status, budzenie, rozmowa MCP i odmowy. `args` bez nazwy programu.
pub(crate) fn main(args: &[String]) -> i32 {
    let czas = args.first().map(String::as_str).unwrap_or("--help");
    if matches!(czas, "--help" | "-h" | "help") {
        print!("{POMOC}");
        let _ = io::stdout().flush();
        return 0;
    }
    if matches!(czas, "--version" | "-V" | "version") {
        println!("cua-driver {WERSJA_STEROWNIKA} (bramka Jarvo)");
        let _ = io::stdout().flush();
        return 0;
    }
    if czas == "manifest" {
        println!("{}", dumps(&manifest(), false, false, None));
        let _ = io::stdout().flush();
        return 0;
    }
    if czas == "status" {
        let root = env("JARVO_ROOT");
        if komputer_dostepny(root.as_deref()) {
            println!("Komputer Jarva odpowiada.");
            let _ = io::stdout().flush();
            return 0;
        }
        eprintln!("{}", powod_braku());
        return 1;
    }
    let root = env("JARVO_ROOT");
    if czas == "obudz" {
        let ok = match root.as_deref().filter(|r| !r.is_empty()) {
            Some(r) => {
                if komputer_dostepny(Some(r)) {
                    true
                } else if obudz(r) {
                    komputer_dostepny(Some(r))
                } else {
                    false
                }
            }
            None => false,
        };
        if ok {
            println!("Komputer Jarva odpowiada.");
            let _ = io::stdout().flush();
            return 0;
        }
        eprintln!("{}", powod_braku());
        return KOD_BRAK_KOMPUTERA;
    }
    if czas == "mcp" {
        let Some(r) = root.as_deref().filter(|r| !r.is_empty()) else {
            eprintln!("{}", powod_braku());
            return KOD_BRAK_KOMPUTERA;
        };
        return pompuj_natywnie(r);
    }
    eprintln!(
        "cua-driver {czas}: wyłączone w bramce Jarvo. Sterownik nie aktualizuje się ani nie instaluje sam; \
         nową wersję wprowadza przegląd źródła (docs/SOURCES.md)."
    );
    KOD_ODMOWY
}
