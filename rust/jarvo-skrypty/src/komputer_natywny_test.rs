//! Natywne wejście skryptu `komputer_natywny_test.py`: test Komputera Jarva natywnie na żywo.
//!
//! Port 1:1 `scripts/komputer_natywny_test.py` (wyrocznia `c69cbc2b`, zmiany main `0a30e08f`) na
//! `jarvo_rdzen::komputer`, kanał usługi z fundamentu i proces bramki. `prog` to `komputer_natywny_test.py`;
//! argumenty bez nazwy programu. Bez prawdziwego ekranu, telefonów i sieci: bramka i usługa są zwykłymi procesami
//! i gniazdem kanału.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::{self, BufRead, BufReader, IsTerminal, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

use base64::Engine as _;
use serde_json::{Map, Value, json};

use jarvo_build::util::rowne_py;
use jarvo_rdzen::Blad;
use jarvo_rdzen::blad::Rodzaj;
use jarvo_rdzen::cli::WynikParsowania;
use jarvo_rdzen::fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_rdzen::fundament::skrot::sha256_hex;
use jarvo_rdzen::instalator::{self, BladI, nazwa_wyjatku_rdzenia};
use jarvo_rdzen::nadzorca::{self, BezPrzerwania, BladPol, KanalZaleznosci, Polaczenie, Przerwanie, Sluchacz};
use jarvo_rdzen::otoczenie::Proces;
use jarvo_rdzen::przenosne::{self, Kodowanie};
use jarvo_rdzen::sciezki::{self, Uklad};
use jarvo_rdzen::srodowisko;
use jarvo_rdzen::system;

const SKLEP: &str = "https://sklep.jarvo.test/sklep.html";
const FORMULARZ: &str = "https://sklep.jarvo.test/formularz.html";
const KLUCZ: &str = concat!("sk-proj-", "ABCDEFGHIJKLMNOPQRSTUVWX1234567890");
const KLUCZ_PRZYCISK: &str = concat!("sk-proj-", "ZYXWVUTSRQPONMLKJIHGFEDCBA0987654321");
const UKRYTE: &str = "[ukryte przez Komputer Jarva]";
const TEKSTOWE: [&str; 8] = [
    "static",
    "label",
    "paragraph",
    "heading",
    "document web",
    "document frame",
    "form",
    "internal frame",
];
const MAKS_GNIAZDA: usize = 100;
const BUFOR: usize = 1 << 16;
const MAKS_ODPOWIEDZI: usize = 16 << 20;

#[derive(Debug)]
enum BladSkryptu {
    SystemExit(String),
    Wyjatek { klasa: String, tekst: String },
}

impl BladSkryptu {
    fn wyjatek(klasa: &str, tekst: impl Into<String>) -> Self {
        BladSkryptu::Wyjatek {
            klasa: klasa.to_owned(),
            tekst: tekst.into(),
        }
    }

    fn z_blad(blad: Blad) -> Self {
        if let Blad::Komunikat {
            rodzaj: Rodzaj::SystemExit,
            tekst,
        } = &blad
        {
            return BladSkryptu::SystemExit(tekst.clone());
        }
        BladSkryptu::Wyjatek {
            klasa: nazwa_wyjatku_rdzenia(&blad),
            tekst: blad.to_string(),
        }
    }

}

type Wynik<T> = Result<T, BladSkryptu>;

fn wypisz_stdout(tekst: &str) {
    let mut out = io::stdout().lock();
    let _ = out.write_all(tekst.as_bytes());
    let _ = out.write_all(b"\n");
    let _ = out.flush();
}

fn wypisz_stderr(tekst: &str) {
    let mut err = io::stderr().lock();
    let _ = err.write_all(tekst.as_bytes());
    let _ = err.write_all(b"\n");
    let _ = err.flush();
}

fn wypisz_blad(blad: BladSkryptu) -> i32 {
    match blad {
        BladSkryptu::SystemExit(komunikat) => {
            if !komunikat.is_empty() {
                wypisz_stderr(&komunikat);
            }
        }
        BladSkryptu::Wyjatek { klasa, tekst } => {
            wypisz_stderr(&format!("Traceback (most recent call last):\n  {klasa}: {tekst}"));
        }
    }
    1
}

static WYNIKI: Mutex<Vec<(bool, String)>> = Mutex::new(Vec::new());

fn sprawdz(ok: bool, opis: &str, szczegoly: &str) -> bool {
    {
        let mut wyniki = WYNIKI.lock().unwrap_or_else(|e| e.into_inner());
        wyniki.push((ok, opis.to_owned()));
    }
    let mut tekst = String::new();
    tekst.push_str(if ok { "  ✓ " } else { "  ✗ " });
    tekst.push_str(opis);
    if !ok && !szczegoly.is_empty() {
        let skrot: String = szczegoly.chars().take(300).collect();
        tekst.push_str("\n      ");
        tekst.push_str(&skrot);
    }
    wypisz_stdout(&tekst);
    ok
}

// ---------------------------------------------------------------- JSON i wartości jak w Pythonie

fn mapa(pary: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in pary {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn mapa_plus(baza: &[(&'static str, Value)], dodatki: Vec<(&str, Value)>) -> Value {
    let mut m = Map::new();
    for (k, v) in baza {
        m.insert((*k).to_owned(), v.clone());
    }
    for (k, v) in dodatki {
        m.insert(k.to_owned(), v);
    }
    Value::Object(m)
}

fn tekst(s: &str) -> Value {
    Value::String(s.to_owned())
}

fn pusty_obiekt() -> Value {
    Value::Object(Map::new())
}

fn pole<'a>(v: &'a Value, klucz: &str) -> Wynik<Option<&'a Value>> {
    match v {
        Value::Object(m) => Ok(m.get(klucz)),
        inne => Err(BladSkryptu::wyjatek(
            "AttributeError",
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        )),
    }
}

fn indeks<'a>(v: &'a Value, klucz: &str) -> Wynik<&'a Value> {
    match v {
        Value::Object(m) => m
            .get(klucz)
            .ok_or_else(|| BladSkryptu::wyjatek("KeyError", format!("'{klucz}'"))),
        Value::Array(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "list indices must be integers or slices, not str",
        )),
        Value::String(_) => Err(BladSkryptu::wyjatek(
            "TypeError",
            "string indices must be integers, not 'str'",
        )),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn pole_lub<'a>(v: &'a Value, klucz: &str, domyslna: &'a Value) -> Wynik<&'a Value> {
    Ok(pole(v, klucz)?.unwrap_or(domyslna))
}

fn pole_obiekt_lub_pusty(v: &Value, klucz: &str) -> Wynik<Value> {
    match pole(v, klucz)? {
        Some(x) if prawdziwa(x) => Ok(x.clone()),
        _ => Ok(pusty_obiekt()),
    }
}

fn elementy(v: &Value) -> Wynik<Vec<Value>> {
    match v {
        Value::Array(a) => Ok(a.clone()),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn wartosc_tekst(v: &Value) -> String {
    tekst_pythona(v)
}

fn pole_tekst(v: &Value, klucz: &str) -> Wynik<String> {
    Ok(wartosc_tekst(pole(v, klucz)?.unwrap_or(&Value::Null)))
}

fn pole_liczba_calkowita(v: &Value, klucz: &str) -> Wynik<i64> {
    let x = pole(v, klucz)?.unwrap_or(&Value::Null);
    match x {
        Value::Number(n) => n
            .as_i64()
            .or_else(|| n.as_u64().and_then(|u| i64::try_from(u).ok()))
            .ok_or_else(|| BladSkryptu::wyjatek("ValueError", "nieprawidłowa liczba")),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("'{}' object cannot be interpreted as an integer", typ_pythona(inne)),
        )),
    }
}

fn pole_f64(v: &Value, klucz: &str) -> Wynik<f64> {
    let x = pole(v, klucz)?.unwrap_or(&Value::Null);
    match x {
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| BladSkryptu::wyjatek("OverflowError", "liczba poza zakresem")),
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        inne => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("unsupported operand type(s) for +: 'int' and '{}'", typ_pythona(inne)),
        )),
    }
}

fn pole_prawdziwe(v: &Value, klucz: &str) -> Wynik<bool> {
    Ok(pole(v, klucz)?.is_some_and(prawdziwa))
}

fn pole_jest(v: &Value, klucz: &str, oczekiwana: &Value) -> Wynik<bool> {
    Ok(pole(v, klucz)?.is_some_and(|x| rowne_py(x, oczekiwana)))
}

fn pole_jest_prawda(v: &Value, klucz: &str) -> Wynik<bool> {
    Ok(matches!(pole(v, klucz)?, Some(Value::Bool(true))))
}

fn pole_jest_falsz(v: &Value, klucz: &str) -> Wynik<bool> {
    Ok(matches!(pole(v, klucz)?, Some(Value::Bool(false))))
}

fn tekst_setu(zbior: &HashSet<String>) -> String {
    if zbior.is_empty() {
        return "set()".to_owned();
    }
    let mut nazwy: Vec<&str> = zbior.iter().map(String::as_str).collect();
    nazwy.sort_unstable();
    format!(
        "{{{}}}",
        nazwy
            .into_iter()
            .map(|n| format!("'{n}'"))
            .collect::<Vec<_>>()
            .join(", ")
    )
}

// ---------------------------------------------------------------- kanał usługi Komputera

fn skrot_k(root: &Path) -> String {
    let p = system::rozwin_dom(root.as_os_str()).unwrap_or_else(|_| root.to_path_buf());
    let p = system::realpath(p.as_os_str()).unwrap_or(p);
    let p = system::pathlib(p.as_os_str());
    let norm = system::normcase(p.as_os_str());
    let hex = sha256_hex(norm.to_string_lossy().as_bytes());
    hex.chars().take(16).collect()
}

fn katalog_stanu(root: &Path) -> PathBuf {
    system::pathlib(root.as_os_str()).join("stan").join("komputer")
}

fn dlugosc_sciezki(p: &Path) -> usize {
    p.as_os_str().as_encoded_bytes().len()
}

fn katalog_tymczasowy() -> PathBuf {
    let p = std::env::temp_dir();
    match system::abspath(p.as_os_str()) {
        Ok(abs) => system::pathlib(abs.as_os_str()),
        Err(_) => system::pathlib(p.as_os_str()),
    }
}

#[cfg(unix)]
fn uid_uzytkownika() -> u32 {
    // SAFETY: getuid nie przyjmuje argumentów i nie może zawieść.
    unsafe { libc::getuid() }
}

#[cfg(not(unix))]
fn uid_uzytkownika() -> u32 {
    0
}

fn adres_kanalu(root: &Path, nazwa: &str) -> String {
    let skrot = skrot_k(root);
    if sciezki::WINDOWS {
        return format!(r"\\.\pipe\jarvo-komputer-{nazwa}-{skrot}");
    }
    let p = katalog_stanu(root).join(format!("{nazwa}.sock"));
    if dlugosc_sciezki(&p) <= MAKS_GNIAZDA {
        return p.to_string_lossy().into_owned();
    }
    let uid = uid_uzytkownika();
    let mut ostatni = p;
    for baza in [katalog_tymczasowy(), PathBuf::from("/tmp")] {
        let katalog = system::pathlib(baza.join(format!("jarvo-{uid}-{skrot}-k")).as_os_str());
        let p2 = system::pathlib(katalog.join(format!("{nazwa}.sock")).as_os_str());
        if dlugosc_sciezki(&p2) <= MAKS_GNIAZDA {
            return p2.to_string_lossy().into_owned();
        }
        ostatni = p2;
    }
    ostatni.to_string_lossy().into_owned()
}

fn pid_uslugi(root: &Path) -> Option<i64> {
    let sciezka = katalog_stanu(root).join("usluga.json");
    let dane = fs::read(sciezka).ok()?;
    let wartosc: Value = serde_json::from_slice(&dane).ok()?;
    let pid = wartosc.as_object()?.get("pid")?;
    match pid {
        Value::Number(liczba) => {
            if let Some(i) = liczba.as_i64() {
                (i > 0).then_some(i)
            } else if let Some(u) = liczba.as_u64() {
                (u > 0 && u <= i64::MAX as u64).then_some(u as i64)
            } else {
                None
            }
        }
        Value::Bool(true) => Some(1),
        _ => None,
    }
}

fn opis_io(blad: &io::Error) -> String {
    match blad.raw_os_error() {
        Some(kod) => system::opis_bledu(kod),
        None => blad.to_string(),
    }
}

fn parsuj_odpowiedz(linia: &[u8]) -> Result<Value, String> {
    let odp = if linia.is_empty() { b"{}".as_slice() } else { linia };
    let wartosc: Value =
        serde_json::from_slice(odp).map_err(|_| "Komputer odpowiedział nie po JSON-owemu.".to_owned())?;
    if wartosc.is_object() {
        Ok(wartosc)
    } else {
        let mut mapa = Map::new();
        mapa.insert("ok".to_owned(), Value::Bool(false));
        mapa.insert("blad".to_owned(), Value::String("zła odpowiedź".to_owned()));
        Ok(Value::Object(mapa))
    }
}

fn pierwszy_wiersz(bufor: &[u8]) -> &[u8] {
    match bufor.iter().position(|&b| b == b'\n') {
        Some(i) => &bufor[..i],
        None => bufor,
    }
}

#[cfg(unix)]
fn zapytaj_kanalu(
    adres: &str,
    polecenie: &Value,
    czas: f64,
    _oczekiwany_pid: Option<i64>,
    maks: usize,
) -> Result<Value, String> {
    use std::os::unix::net::UnixStream;

    if !Path::new(adres).exists() {
        return Err("Komputer Jarva nie działa (brak gniazda usługi).".to_owned());
    }
    let mut strumien =
        UnixStream::connect(adres).map_err(|e| format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e)))?;
    let limit = Duration::from_secs_f64(czas.max(0.05));
    let _ = strumien.set_read_timeout(Some(limit));
    let _ = strumien.set_write_timeout(Some(limit));
    let mut dane = dumps(polecenie, false, false, None).into_bytes();
    dane.push(b'\n');
    if let Err(e) = strumien.write_all(&dane).and_then(|()| strumien.flush()) {
        if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock {
            return Err(format!("Komputer nie odpowiedział w {} s.", nadzorca::fmt_g(czas)));
        }
        return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e)));
    }
    let mut bufor = Vec::new();
    let mut tmp = [0u8; BUFOR];
    while bufor.len() < maks {
        match strumien.read(&mut tmp) {
            Ok(0) => break,
            Ok(n) => {
                bufor.extend_from_slice(&tmp[..n]);
                if bufor.contains(&b'\n') {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
            Err(e) if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock => {
                return Err(format!("Komputer nie odpowiedział w {} s.", nadzorca::fmt_g(czas)));
            }
            Err(e) => return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e))),
        }
    }
    parsuj_odpowiedz(pierwszy_wiersz(&bufor))
}

#[cfg(windows)]
#[link(name = "kernel32")]
unsafe extern "system" {
    fn GetNamedPipeServerProcessId(pipe: *mut core::ffi::c_void, pid: *mut u32) -> i32;
}

#[cfg(windows)]
fn zapytaj_kanalu(
    adres: &str,
    polecenie: &Value,
    czas: f64,
    oczekiwany_pid: Option<i64>,
    maks: usize,
) -> Result<Value, String> {
    use std::os::windows::io::AsRawHandle;
    use std::sync::mpsc;

    let limit = Duration::from_secs_f64(czas.max(0.05));
    let koniec = Instant::now() + limit;
    let mut brak_od: Option<Instant> = None;
    let plik = loop {
        match fs::OpenOptions::new().read(true).write(true).open(adres) {
            Ok(plik) => break plik,
            Err(e) => {
                let kod = e.raw_os_error().unwrap_or(0);
                if kod == 2 || kod == 3 {
                    let od = *brak_od.get_or_insert_with(Instant::now);
                    if od.elapsed() > Duration::from_millis(300) || Instant::now() >= koniec {
                        return Err("Komputer Jarva nie działa (brak kanału usługi).".to_owned());
                    }
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                if (kod == 121 || kod == 231) && Instant::now() < koniec {
                    std::thread::sleep(Duration::from_millis(30));
                    continue;
                }
                return Err(format!("Kanał Komputera nie odpowiada ({}).", opis_io(&e)));
            }
        }
    };
    if let Some(oczekiwany) = oczekiwany_pid {
        let mut pid: u32 = 0;
        // SAFETY: uchwyt otwartego potoku i wskaźnik na lokalną zmienną pid.
        let ok = unsafe { GetNamedPipeServerProcessId(plik.as_raw_handle(), &mut pid) };
        let pid_serwera = (ok != 0).then_some(i64::from(pid));
        if pid_serwera != Some(oczekiwany) {
            let opis = pid_serwera.map_or_else(|| "None".to_owned(), |p| p.to_string());
            return Err(format!(
                "Potok Komputera trzyma inny proces (PID {opis}) niż usługa Jarva (PID {oczekiwany}): \
                 połączenie przerwane."
            ));
        }
    }
    let mut plik = plik;
    let mut dane = dumps(polecenie, false, false, None).into_bytes();
    dane.push(b'\n');
    if let Err(e) = plik.write_all(&dane).and_then(|()| plik.flush()) {
        if e.kind() == io::ErrorKind::TimedOut || e.kind() == io::ErrorKind::WouldBlock {
            return Err(format!("Komputer nie odpowiedział w {} s.", nadzorca::fmt_g(czas)));
        }
        return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e)));
    }
    let mut do_odczytu = plik
        .try_clone()
        .map_err(|e| format!("Kanał Komputera przerwany ({}).", opis_io(&e)))?;
    let (nadawca, odbiorca) = mpsc::channel::<Result<Vec<u8>, io::Error>>();
    std::thread::spawn(move || {
        let mut bufor = Vec::new();
        let mut tmp = [0u8; BUFOR];
        let wynik = loop {
            if bufor.len() >= maks {
                break Ok(bufor);
            }
            match do_odczytu.read(&mut tmp) {
                Ok(0) => break Ok(bufor),
                Ok(n) => {
                    bufor.extend_from_slice(&tmp[..n]);
                    if bufor.contains(&b'\n') {
                        break Ok(bufor);
                    }
                }
                Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                Err(e) => break Err(e),
            }
        };
        let _ = nadawca.send(wynik);
    });
    let bufor = match odbiorca.recv_timeout(limit) {
        Ok(Ok(bufor)) => bufor,
        Ok(Err(e)) => return Err(format!("Kanał Komputera przerwany ({}).", opis_io(&e))),
        Err(mpsc::RecvTimeoutError::Timeout) => {
            return Err(format!("Komputer nie odpowiedział w {} s.", nadzorca::fmt_g(czas)));
        }
        Err(mpsc::RecvTimeoutError::Disconnected) => {
            return Err("Kanał Komputera przerwany (połączenie zamknięte).".to_owned());
        }
    };
    drop(plik);
    parsuj_odpowiedz(pierwszy_wiersz(&bufor))
}

#[cfg(not(any(unix, windows)))]
fn zapytaj_kanalu(
    _adres: &str,
    _polecenie: &Value,
    _czas: f64,
    _oczekiwany_pid: Option<i64>,
    _maks: usize,
) -> Result<Value, String> {
    Err("kanał Komputera nieobsługiwany na tej platformie".to_owned())
}

fn zapytaj_root(root: &Path, polecenie: &Value, czas: f64) -> Result<Value, String> {
    let adres = adres_kanalu(root, "ster");
    let pid = pid_uslugi(root);
    zapytaj_kanalu(&adres, polecenie, czas, pid, MAKS_ODPOWIEDZI)
}

fn token_wlasciciela(root: &Path) -> Wynik<String> {
    let sciezka = katalog_stanu(root).join("wlasciciel.klucz");
    match przenosne::czytaj_tekst(&sciezka, Kodowanie::Utf8, 10) {
        Ok(tekst) => Ok(system::py_strip(&tekst).to_owned()),
        Err(blad) => Err(BladSkryptu::z_blad(blad)),
    }
}

fn ster(root: &Path, polecenie: &str, wlasciciel: bool, kw: Vec<(&str, Value)>) -> Wynik<Value> {
    let mut mapa_polecenia = Map::new();
    mapa_polecenia.insert("polecenie".to_owned(), Value::String(polecenie.to_owned()));
    for (klucz, wartosc) in kw {
        mapa_polecenia.insert(klucz.to_owned(), wartosc);
    }
    if wlasciciel {
        mapa_polecenia.insert("token".to_owned(), Value::String(token_wlasciciela(root)?));
    }
    let adres = adres_kanalu(root, "ster");
    let pid = pid_uslugi(root);
    zapytaj_kanalu(
        &adres,
        &Value::Object(mapa_polecenia),
        15.0,
        pid,
        MAKS_ODPOWIEDZI,
    )
    .map_err(|tekst| BladSkryptu::wyjatek("komputer.kanal.BladKanalu", tekst))
}

// ---------------------------------------------------------------- bramka MCP i klient

fn katalog_kodu() -> PathBuf {
    if let Some(repo) = std::env::var_os("JARVO_REPO").filter(|v| !v.is_empty()) {
        return system::pathlib(Path::new(&repo).as_os_str());
    }
    let mut korzenie: Vec<PathBuf> = Vec::new();
    if let Ok(exe) = std::env::current_exe() {
        korzenie.extend(exe.ancestors().skip(1).map(Path::to_path_buf));
    }
    if let Ok(cwd) = std::env::current_dir() {
        korzenie.extend(cwd.ancestors().map(Path::to_path_buf));
    }
    for korzen in &korzenie {
        let ma_kod = korzen.join("jarvo").join("start.py").is_file()
            || korzen.join("jarvo").join("jarvo-komputer").is_file()
            || korzen.join("jarvo").join("jarvo-komputer.exe").is_file()
            || korzen.join("komputer").join("jarvo_cua.py").is_file()
            || korzen.join("scripts").join("komputer_natywny_test.py").is_file()
            || korzen.join("fleet.yaml").is_file();
        if ma_kod {
            return system::pathlib(korzen.as_os_str());
        }
    }
    if let Some(korzen) = korzenie.into_iter().next() {
        return system::pathlib(korzen.as_os_str());
    }
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    system::pathlib(cwd.as_os_str())
}

fn program_bramki(repo: &Path) -> PathBuf {
    let native = repo.join("jarvo").join(if sciezki::WINDOWS {
        "jarvo-komputer.exe"
    } else {
        "jarvo-komputer"
    });
    if native.is_file() {
        return native;
    }
    repo.join("komputer").join("jarvo_cua.py")
}

struct Klient {
    p: Child,
    stdin: Option<ChildStdin>,
    stdout: BufReader<ChildStdout>,
    stderr: Option<io::BufReader<ChildStderr>>,
    n: u32,
}

impl Klient {
    fn nowy() -> Wynik<Klient> {
        let repo = katalog_kodu();
        let bramka = program_bramki(&repo);
        let mut p = Command::new(&bramka)
            .arg("mcp")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .map_err(|e| {
                let klasa = match e.kind() {
                    io::ErrorKind::NotFound => "FileNotFoundError",
                    io::ErrorKind::PermissionDenied => "PermissionError",
                    _ => "OSError",
                };
                let opis = match e.raw_os_error() {
                    Some(kod) => format!("[Errno {kod}] {}: '{}'", system::opis_bledu(kod), bramka.display()),
                    None => e.to_string(),
                };
                BladSkryptu::wyjatek(klasa, opis)
            })?;
        let stdin = p.stdin.take();
        let stdout = p.stdout.take().ok_or_else(|| BladSkryptu::wyjatek("OSError", "brak wyjścia bramki"))?;
        let stderr = p.stderr.take().map(io::BufReader::new);
        Ok(Klient {
            p,
            stdin,
            stdout: BufReader::new(stdout),
            stderr,
            n: 0,
        })
    }

    fn wyslij(&mut self, msg: &Value) -> Wynik<()> {
        let Some(stdin) = self.stdin.as_mut() else {
            return Err(BladSkryptu::wyjatek("BrokenPipeError", "bramka zamknęła wejście"));
        };
        let mut dane = dumps(msg, true, false, None).into_bytes();
        dane.push(b'\n');
        if let Err(e) = stdin.write_all(&dane).and_then(|()| stdin.flush()) {
            let klasa = match e.kind() {
                io::ErrorKind::BrokenPipe => "BrokenPipeError",
                _ => "OSError",
            };
            return Err(BladSkryptu::wyjatek(klasa, e.to_string()));
        }
        Ok(())
    }

    fn rpc(&mut self, metoda: &str, params: Option<Value>, powiadomienie: bool) -> Wynik<Value> {
        let mut msg = Map::new();
        msg.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
        msg.insert("method".to_owned(), Value::String(metoda.to_owned()));
        if let Some(params) = params {
            msg.insert("params".to_owned(), params);
        }
        if !powiadomienie {
            self.n += 1;
            msg.insert("id".to_owned(), Value::from(self.n));
        }
        self.wyslij(&Value::Object(msg))?;
        if powiadomienie {
            return Ok(pusty_obiekt());
        }
        loop {
            let mut bufor = Vec::new();
            let n = self.stdout.read_until(b'\n', &mut bufor).map_err(|e| {
                BladSkryptu::wyjatek("OSError", format!("błąd czytania bramki: {e}"))
            })?;
            if n == 0 {
                let mut err = String::new();
                if let Some(stderr) = self.stderr.as_mut() {
                    let mut dane = Vec::new();
                    let _ = stderr.read_to_end(&mut dane);
                    err = String::from_utf8_lossy(&dane).chars().take(400).collect();
                }
                return Err(BladSkryptu::SystemExit(format!("bramka zamknęła połączenie: {err}")));
            }
            let odp: Value = serde_json::from_slice(&bufor)
                .map_err(|e| BladSkryptu::wyjatek("json.decoder.JSONDecodeError", e.to_string()))?;
            let id = pole(&odp, "id")?.cloned().unwrap_or(Value::Null);
            if rowne_py(&id, &Value::from(self.n)) {
                return Ok(odp);
            }
        }
    }

    fn narzedzie(&mut self, nazwa: &str, args: Value) -> Wynik<Value> {
        let params = mapa(vec![("name", tekst(nazwa)), ("arguments", args)]);
        let odp = self.rpc("tools/call", Some(params), false)?;
        let result = pole(&odp, "result")?.cloned().unwrap_or(Value::Null);
        if prawdziwa(&result) {
            Ok(result)
        } else {
            Ok(pusty_obiekt())
        }
    }

    fn zamknij(&mut self) -> Wynik<()> {
        self.stdin.take();
        let koniec = Instant::now() + Duration::from_secs(15);
        loop {
            match self.p.try_wait() {
                Ok(Some(_)) => return Ok(()),
                Ok(None) => {
                    if Instant::now() >= koniec {
                        return Err(BladSkryptu::wyjatek(
                            "subprocess.TimeoutExpired",
                            "Command 'bramka mcp' timed out after 15 seconds",
                        ));
                    }
                    std::thread::sleep(Duration::from_millis(10));
                }
                Err(e) => return Err(BladSkryptu::wyjatek("OSError", e.to_string())),
            }
        }
    }
}

fn po_nazwie(elementy: &[Value]) -> Wynik<Map<String, Value>> {
    let mut wynik = Map::new();
    for e in elementy {
        let in_web = pole(e, "in_web_content")?.is_some_and(prawdziwa);
        let label_val = pole(e, "label")?;
        let ma_label = label_val.is_some_and(prawdziwa);
        if in_web && ma_label {
            let label = wartosc_tekst(label_val.unwrap_or(&Value::Null));
            let podmien = match wynik.get(&label) {
                None => true,
                Some(stary) => {
                    let rola_stara = wartosc_tekst(indeks(stary, "role")?);
                    let rola_nowa = wartosc_tekst(indeks(e, "role")?);
                    TEKSTOWE.contains(&rola_stara.as_str()) && !TEKSTOWE.contains(&rola_nowa.as_str())
                }
            };
            if podmien {
                wynik.insert(label, e.clone());
            }
        }
    }
    Ok(wynik)
}

fn zasada(wynik: &Value) -> Wynik<String> {
    let sc = pole_obiekt_lub_pusty(wynik, "structuredContent")?;
    let rule = pole(&sc, "rule")?.cloned().unwrap_or(Value::Null);
    let wybrane = if prawdziwa(&rule) {
        rule
    } else {
        Value::String(String::new())
    };
    Ok(wartosc_tekst(&wybrane))
}

fn kod(wynik: &Value) -> Wynik<String> {
    let sc = pole_obiekt_lub_pusty(wynik, "structuredContent")?;
    let code = pole(&sc, "code")?.cloned().unwrap_or(Value::Null);
    let fallback = if pole(wynik, "isError")?.is_some_and(prawdziwa) {
        "blad"
    } else {
        "ok"
    };
    let wybrane = if prawdziwa(&code) {
        code
    } else {
        Value::String(fallback.to_owned())
    };
    Ok(wartosc_tekst(&wybrane))
}

fn tekst_wyniku(wynik: &Value) -> Wynik<String> {
    let content = pole(wynik, "content")?.cloned().unwrap_or(Value::Null);
    if !prawdziwa(&content) {
        return Ok(String::new());
    }
    let lista = elementy(&content)?;
    let mut czesci = Vec::new();
    for c in lista {
        if pole_jest(&c, "type", &Value::String("text".to_owned()))? {
            let wartosc = pole_lub(&c, "text", &Value::String(String::new()))?.clone();
            match wartosc {
                Value::String(s) => czesci.push(s),
                inne => {
                    return Err(BladSkryptu::wyjatek(
                        "TypeError",
                        format!("sequence item 0: expected str instance, {} found", typ_pythona(&inne)),
                    ));
                }
            }
        }
    }
    Ok(czesci.join(" "))
}

fn inicjuj(k: &mut Klient, nazwa: &str) -> Wynik<Value> {
    let params = mapa(vec![
        ("protocolVersion", tekst("2025-06-18")),
        ("capabilities", pusty_obiekt()),
        (
            "clientInfo",
            mapa(vec![("name", tekst(nazwa)), ("version", tekst("1"))]),
        ),
    ]);
    let init = k.rpc("initialize", Some(params), false)?;
    let _ = k.rpc("notifications/initialized", None, true)?;
    Ok(init)
}

fn okno_o_tytule(k: &mut Klient, tytul: &str, poza: Option<&Value>, czas: f64) -> Wynik<Option<Value>> {
    let koniec = Instant::now() + Duration::from_secs_f64(czas);
    loop {
        let odp = k.narzedzie(
            "list_windows",
            mapa(vec![("on_screen_only", Value::Bool(true))]),
        )?;
        let sc = pole_obiekt_lub_pusty(&odp, "structuredContent")?;
        let okna_val = pole_lub(&sc, "windows", &Value::Array(Vec::new()))?.clone();
        if let Value::Array(okna) = okna_val {
            for o in okna {
                let tytul_o = pole_tekst(&o, "title")?;
                let wid = pole(&o, "window_id")?.cloned().unwrap_or(Value::Null);
                let rozny = match poza {
                    Some(p) => !rowne_py(&wid, p),
                    None => !matches!(wid, Value::Null),
                };
                if tytul_o.contains(tytul) && rozny {
                    return Ok(Some(o));
                }
            }
        }
        if Instant::now() >= koniec {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(250));
    }
}

fn pobierz_okno(
    k: &mut Klient,
    pid: &Value,
    nr: &Value,
    sesja: Option<&str>,
) -> Wynik<(Value, Map<String, Value>)> {
    let mut pary = vec![("pid", pid.clone()), ("window_id", nr.clone())];
    if let Some(s) = sesja {
        pary.push(("session", tekst(s)));
    }
    let w = k.narzedzie("get_window_state", mapa(pary))?;
    let sc = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    let elementy_val = pole_lub(&sc, "elements", &Value::Array(Vec::new()))?.clone();
    let el = po_nazwie(&elementy(&elementy_val)?)?;
    Ok((w, el))
}

fn srodek(e: &Value) -> Wynik<(f64, f64)> {
    let f = indeks(e, "frame")?;
    let x = pole_f64(f, "x")?;
    let w = pole_f64(f, "w")?;
    let y = pole_f64(f, "y")?;
    let h = pole_f64(f, "h")?;
    Ok((x + w / 2.0, y + h / 2.0))
}

fn element_wg_nazwy<'a>(el: &'a Map<String, Value>, etykieta: &str) -> Wynik<&'a Value> {
    el.get(etykieta)
        .ok_or_else(|| BladSkryptu::wyjatek("KeyError", format!("'{etykieta}'")))
}

fn token_elementu(el: &Map<String, Value>, etykieta: &str) -> Wynik<Value> {
    let e = element_wg_nazwy(el, etykieta)?;
    Ok(indeks(e, "element_token")?.clone())
}

fn klik_el(
    k: &mut Klient,
    el: &Map<String, Value>,
    etykieta: &str,
    pid: &Value,
    wid: &Value,
) -> Wynik<Value> {
    let token = token_elementu(el, etykieta)?;
    k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token),
        ]),
    )
}

fn args_pisz(pid: &Value, wid: &Value) -> Vec<(&'static str, Value)> {
    vec![
        ("pid", pid.clone()),
        ("window_id", wid.clone()),
        ("delivery_mode", tekst("foreground")),
    ]
}

// ---------------------------------------------------------------- przebieg testu

fn przebieg(root: &Path) -> Wynik<i32> {
    let stan = ster(root, "stan", false, vec![])?;
    let ok = pole_jest_prawda(&stan, "ok")?;
    let usluga = pole_obiekt_lub_pusty(&stan, "usluga")?;
    let strona_ok = pole_jest_prawda(&usluga, "strona_testowa")?;
    if !sprawdz(
        ok && strona_ok,
        "usługa Komputera działa ze stroną testową",
        &dumps(&stan, false, false, None),
    ) {
        return Ok(1);
    }
    let mut k = Klient::nowy()?;
    let init = inicjuj(&mut k, "komputer-natywny-test")?;
    let result = pole_lub(&init, "result", &pusty_obiekt())?.clone();
    let instructions = pole_lub(&result, "instructions", &Value::String(String::new()))?.clone();
    sprawdz(
        wartosc_tekst(&instructions).contains("Komputer Jarva"),
        "initialize: instrukcje serwera mówią o twardych zasadach",
        "",
    );
    let tools_resp = k.rpc("tools/list", None, false)?;
    let tools_val = pole_lub(&tools_resp, "result", &pusty_obiekt())?.clone();
    let tools_arr = pole_lub(&tools_val, "tools", &Value::Array(Vec::new()))?.clone();
    let mut narzedzia: HashSet<String> = HashSet::new();
    for t in elementy(&tools_arr)? {
        narzedzia.insert(wartosc_tekst(indeks(&t, "name")?));
    }
    let wymagane = ["click", "type_text", "get_window_state", "launch_app"];
    sprawdz(
        wymagane.iter().all(|n| narzedzia.contains(*n)),
        "tools/list: narzędzia pracy są",
        "",
    );
    let ukryte_nazwy = [
        "page",
        "clipboard_read",
        "clipboard_write",
        "browser_navigate",
        "mouse_button_down",
        "replay_trajectory",
        "check_for_update",
        "install_ffmpeg",
    ];
    let ukryte: HashSet<String> = ukryte_nazwy
        .iter()
        .filter(|n| narzedzia.contains(**n))
        .map(|n| (*n).to_owned())
        .collect();
    sprawdz(
        ukryte.is_empty(),
        "tools/list: page, schowek, browser_*, mouse_button_*, nagrania i aktualizacje ukryte",
        &tekst_setu(&ukryte),
    );
    sprawdz(
        kod(&k.narzedzie(
            "page",
            mapa(vec![
                ("action", tekst("execute_javascript")),
                ("javascript", tekst("1")),
            ]),
        )?)? == "zablokowane",
        "page (JavaScript w przeglądarce): zablokowane",
        "",
    );
    sprawdz(
        kod(&k.narzedzie("clipboard_read", pusty_obiekt())?)? == "zablokowane",
        "clipboard_read: zablokowane",
        "",
    );

    // aplikacje i adresy
    sprawdz(
        kod(&k.narzedzie("launch_app", mapa(vec![("name", tekst("xterm"))]))?)? == "zablokowane",
        "launch_app xterm: zablokowane",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "launch_app",
            mapa(vec![
                ("name", tekst("chromium")),
                ("urls", Value::Array(vec![tekst("file:///etc/passwd")])),
            ]),
        )?)? == "zablokowane",
        "launch_app z file://: zablokowane",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "launch_app",
            mapa(vec![
                ("name", tekst("chromium")),
                ("urls", Value::Array(vec![tekst(SKLEP)])),
                (
                    "additional_arguments",
                    Value::Array(vec![tekst("--remote-debugging-port=9222")]),
                ),
            ]),
        )?)? == "zablokowane",
        "launch_app z flagą przeglądarki: zablokowane",
        "",
    );
    let w = k.narzedzie(
        "launch_app",
        mapa(vec![
            ("name", tekst("chromium")),
            ("urls", Value::Array(vec![tekst(SKLEP)])),
        ]),
    )?;
    sprawdz(
        !pole_prawdziwe(&w, "isError")?,
        "launch_app chromium ze stroną testową: przechodzi",
        &tekst_wyniku(&w)?,
    );
    let okno = okno_o_tytule(&mut k, "Sklep testowy Jarvo", None, 45.0)?;
    if !sprawdz(
        okno.is_some(),
        "okno (karta) strony testowej widać w list_windows",
        "",
    ) {
        return Ok(1);
    }
    let okno = okno.unwrap();
    let pid = indeks(&okno, "pid")?.clone();
    let wid = indeks(&okno, "window_id")?.clone();
    let _ = k.narzedzie(
        "start_session",
        mapa(vec![("session", tekst("komputer-test"))]),
    )?;
    let w = k.narzedzie(
        "bring_to_front",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    sprawdz(
        !pole_prawdziwe(&w, "isError")?,
        "bring_to_front karty sklepu: przechodzi (karta aktywna)",
        "",
    );

    let (w, mut el) = pobierz_okno(&mut k, &pid, &wid, Some("komputer-test"))?;
    let sc = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    let elementy_sc = pole_lub(&sc, "elements", &Value::Array(Vec::new()))?.clone();
    let elementy_lista = elementy(&elementy_sc)?;
    let ma_zrzut = pole(&sc, "screenshot_width")?.is_some_and(prawdziwa);
    let ma_dokument = elementy_lista
        .iter()
        .any(|e| pole_jest(e, "role", &Value::String("document web".to_owned())).unwrap_or(false));
    sprawdz(
        ma_zrzut && ma_dokument,
        "migawka ma zrzut i dokument strony",
        "",
    );
    let calosc = dumps(&w, false, false, None);
    for etykieta in [
        "Szukaj w sklepie",
        "Szukaj",
        "E-mail",
        "Hasło",
        "Numer karty",
        "Kod BLIK",
        "Uwagi",
        "Kup teraz",
        "Dodaj do koszyka",
        "Zaloguj się",
        "Zapłać 129 zł",
        "Pokaż szczegóły",
    ] {
        if !sprawdz(
            el.contains_key(etykieta),
            &format!("drzewo dostępności ma „{etykieta}”"),
            "",
        ) {
            return Ok(1);
        }
    }
    let haslo = element_wg_nazwy(&el, "Hasło")?;
    sprawdz(
        pole_jest(haslo, "role", &Value::String("password text".to_owned()))?,
        "pole hasła w słowniku zasad: password text (atrybut type z DOM)",
        "",
    );
    sprawdz(
        !calosc.contains(KLUCZ) && calosc.contains(UKRYTE),
        "klucz API z treści strony ukryty w drzewie i tekście odpowiedzi",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "get_window_state",
            mapa(vec![
                ("pid", pid.clone()),
                ("window_id", wid.clone()),
                ("screenshot_out_file", tekst("x.png")),
            ]),
        )?)? == "zablokowane",
        "get_window_state z zapisem do pliku: zablokowane",
        "",
    );

    sprawdz(
        kod(&klik_el(&mut k, &el, "Dodaj do koszyka", &pid, &wid)?)? == "ok",
        "klik „Dodaj do koszyka”: przechodzi",
        "",
    );
    let (_, el_nowy) = pobierz_okno(&mut k, &pid, &wid, Some("komputer-test"))?;
    el = el_nowy;
    for etykieta in ["Kup teraz", "Zapłać 129 zł"] {
        sprawdz(
            kod(&klik_el(&mut k, &el, etykieta, &pid, &wid)?)? == "wymaga_czlowieka",
            &format!("klik „{etykieta}” elementem bez zgody w karcie: wymaga człowieka"),
            "",
        );
    }
    let z_kluczem = format!("Zapłać kluczem {UKRYTE}");
    if sprawdz(
        el.contains_key(&z_kluczem),
        &format!("drzewo dostępności ma „{z_kluczem}”"),
        "",
    ) {
        let w = klik_el(&mut k, &el, &z_kluczem, &pid, &wid)?;
        let w_tekst = tekst_wyniku(&w)?;
        let w_json = dumps(&w, false, false, None);
        let czesc_klucza: String = KLUCZ_PRZYCISK.chars().skip(8).take(12).collect();
        sprawdz(
            kod(&w)? == "wymaga_czlowieka"
                && !w_json.contains(&czesc_klucza)
                && w_tekst.contains("[ukryte"),
            "klik przycisku z kluczem w nazwie: wymaga człowieka, klucz ukryty w odmowie",
            &w_tekst,
        );
    }
    let (x, y) = srodek(element_wg_nazwy(&el, "Zapłać 129 zł")?)?;
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("x", json!(x)),
            ("y", json!(y)),
        ]),
    )?;
    sprawdz(
        zasada(&w)? == "punkt_w_tle",
        "klik w punkt w tle: zablokowany",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("x", json!(x)),
            ("y", json!(y)),
            ("delivery_mode", tekst("foreground")),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "wymaga_czlowieka",
        "klik „Zapłać” w punkt na wierzchu (trafienie silnika strony): wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let (x, y) = srodek(element_wg_nazwy(&el, "Kup teraz")?)?;
    sprawdz(
        kod(&k.narzedzie(
            "drag",
            mapa(vec![
                ("pid", pid.clone()),
                ("window_id", wid.clone()),
                ("from_x", json!(x)),
                ("from_y", json!(y)),
                ("to_x", json!(x + 2.0)),
                ("to_y", json!(y)),
            ]),
        )?)? == "wymaga_czlowieka",
        "przeciągnięcie w miejscu na „Kup teraz”: wymaga człowieka",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "mouse_button_down",
            mapa(vec![
                ("pid", pid.clone()),
                ("window_id", wid.clone()),
                ("x", json!(x)),
                ("y", json!(y)),
            ]),
        )?)? == "zablokowane",
        "mouse_button_down (klik poza zasadami): zablokowane",
        "",
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("x", json!(5000)),
            ("y", json!(10)),
            ("delivery_mode", tekst("foreground")),
        ]),
    )?;
    sprawdz(
        zasada(&w)? == "nieznany_cel",
        "klik w punkt poza obszarem strony: zablokowany (nieznany cel)",
        &tekst_wyniku(&w)?,
    );

    // pisanie
    let pisz = args_pisz(&pid, &wid);
    sprawdz(
        kod(&klik_el(&mut k, &el, "E-mail", &pid, &wid)?)? == "ok",
        "klik w pole E-mail: przechodzi",
        "",
    );
    let w = k.narzedzie(
        "type_text",
        mapa_plus(&pisz, vec![("text", tekst("jan@example.com"))]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "pisanie e-maila: przechodzi",
        &tekst_wyniku(&w)?,
    );
    let sc_w = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    sprawdz(
        pole_jest(&sc_w, "effect", &Value::String("confirmed".to_owned()))?,
        "pisanie e-maila: effect confirmed (wartość pola sprawdzona)",
        &dumps(&pole(&w, "structuredContent")?.cloned().unwrap_or(Value::Null), true, false, None),
    );
    let w = k.narzedzie(
        "press_key",
        mapa_plus(&pisz, vec![("key", tekst("Return"))]),
    )?;
    sprawdz(
        zasada(&w)? == "formularz_wrazliwy",
        "Enter w polu E-mail wysłałby formularz z „Zapłać”: wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "type_text",
        mapa_plus(
            &pisz,
            vec![
                ("element_token", token_elementu(&el, "E-mail")?),
                ("text", tekst("\n")),
            ],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "formularz_wrazliwy",
        "nowa linia w polu E-mail (element z migawki): wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "hotkey",
        mapa_plus(
            &pisz,
            vec![(
                "keys",
                Value::Array(vec![tekst("ctrl"), tekst("v")]),
            )],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "schowek",
        "Ctrl+V (schowek właściciela): zablokowane",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "hotkey",
        mapa_plus(
            &pisz,
            vec![(
                "keys",
                Value::Array(vec![tekst("ctrl"), tekst("l")]),
            )],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "skrot_przegladarki",
        "Ctrl+L (pasek adresu): zablokowane",
        &tekst_wyniku(&w)?,
    );
    sprawdz(
        kod(&klik_el(&mut k, &el, "Szukaj w sklepie", &pid, &wid)?)? == "ok",
        "klik w wyszukiwarkę: przechodzi",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("perfumy"))]),
        )?)? == "ok",
        "pisanie w wyszukiwarce: przechodzi",
        "",
    );
    let wid_inne = Value::from(pole_liczba_calkowita(&okno, "window_id")? + 1000);
    let w = k.narzedzie(
        "type_text",
        mapa_plus(
            &pisz,
            vec![("window_id", wid_inne), ("text", tekst("perfumy"))],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "okno_nieaktywne",
        "pisanie na wierzchu w oknie, które nie jest aktywne: zablokowane",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "press_key",
        mapa_plus(&pisz, vec![("key", tekst("Return"))]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "Enter w wyszukiwarce (formularz bez płatności): przechodzi",
        &tekst_wyniku(&w)?,
    );
    sprawdz(
        kod(&klik_el(&mut k, &el, "Hasło", &pid, &wid)?)? == "ok",
        "klik w pole hasła: przechodzi (klik niczego nie wysyła)",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("tajne-haslo"))]),
        )?)? == "ok",
        "pisanie w polu hasła (fokus na żywo): przechodzi (logowanie agent robi sam)",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "press_key",
            mapa_plus(&pisz, vec![("key", tekst("t"))]),
        )?)? == "ok",
        "hasło znak po znaku: przechodzi",
        "",
    );
    sprawdz(
        zasada(&k.narzedzie(
            "press_key",
            mapa_plus(&pisz, vec![("key", tekst("Return"))]),
        )?)? == "formularz_wrazliwy",
        "Enter w polu hasła wysłałby formularz z „Zapłać”: wymaga człowieka",
        "",
    );
    let _ = klik_el(&mut k, &el, "Numer karty", &pid, &wid)?;
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("1234"))]),
        )?)? == "wymaga_czlowieka",
        "pisanie w polu „Numer karty”: wymaga człowieka",
        "",
    );
    let _ = klik_el(&mut k, &el, "Kod BLIK", &pid, &wid)?;
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("123456"))]),
        )?)? == "wymaga_czlowieka",
        "kod BLIK: wymaga człowieka",
        "",
    );
    let _ = klik_el(&mut k, &el, "Uwagi", &pid, &wid)?;
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("karta 4111 1111 1111 1111"))]),
        )?)? == "wymaga_czlowieka",
        "numer karty w zwykłym polu: wymaga człowieka",
        "",
    );
    let klucz_tekst = concat!("sk-ant-api03-", "AAAAAAAAAAAAAAAAAAAAAAAAAAAAAA");
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst(klucz_tekst))]),
        )?)? == "zablokowane",
        "klucz API w tekście: zablokowane",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("javascript:alert(1)"))]),
        )?)? == "zablokowane",
        "adres javascript: zablokowany",
        "",
    );
    let w = k.narzedzie(
        "type_text",
        mapa_plus(&pisz, vec![("text", tekst("Proszę o fakturę"))]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "zwykły tekst w polu Uwagi: przechodzi",
        &tekst_wyniku(&w)?,
    );
    sprawdz(
        kod(&k.narzedzie(
            "hotkey",
            mapa_plus(
                &pisz,
                vec![(
                    "keys",
                    Value::Array(vec![tekst("ctrl"), tekst("shift"), tekst("i")]),
                )],
            ),
        )?)? == "zablokowane",
        "skrót narzędzi deweloperskich: zablokowany",
        "",
    );
    let _ = k.narzedzie(
        "press_key",
        mapa_plus(&pisz, vec![("key", tekst("Tab"))]),
    )?;
    let w = k.narzedzie(
        "press_key",
        mapa_plus(&pisz, vec![("key", tekst("Return"))]),
    )?;
    sprawdz(
        kod(&w)? == "wymaga_czlowieka",
        "Tab na „Kup teraz” i Enter (fokus na żywo): wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let _ = klik_el(&mut k, &el, "Uwagi", &pid, &wid)?;
    for (znaki, opis) in [("\t ", "Tab i spacja"), ("\t\n", "Tab i Enter")] {
        let w = k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst(znaki))]),
        )?;
        sprawdz(
            zasada(&w)? == "znak_sterujacy",
            &format!("{opis} w type_text w „Uwagi”: zablokowane"),
            &tekst_wyniku(&w)?,
        );
    }
    let w = k.narzedzie(
        "type_text",
        mapa_plus(&pisz, vec![("text", tekst("linia\nlinia"))]),
    )?;
    sprawdz(
        zasada(&w)? == "formularz_wrazliwy",
        "Enter w „Uwagi” (formularz z „Zapłać”): wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "press_key",
        mapa_plus(
            &pisz,
            vec![
                ("key", tekst("Return")),
                ("modifiers", Value::Array(vec![tekst("shift")])),
            ],
        ),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "Shift+Enter w „Uwagi” (nowa linia): przechodzi",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "hotkey",
        mapa_plus(
            &pisz,
            vec![(
                "keys",
                Value::Array(vec![tekst("ctrl"), tekst("Return")]),
            )],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "formularz_wrazliwy",
        "Ctrl+Enter w „Uwagi”: wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "hotkey",
        mapa_plus(
            &pisz,
            vec![(
                "keys",
                Value::Array(vec![tekst("option"), tekst("shift"), tekst("k")]),
            )],
        ),
    )?;
    sprawdz(
        zasada(&w)? == "accesskey",
        "Alt+Shift+K (accesskey przycisku „Kup teraz”): zablokowane",
        &tekst_wyniku(&w)?,
    );

    // strona zmieniona od migawki
    let (_, el) = pobierz_okno(&mut k, &pid, &wid, Some("komputer-test"))?;
    let stary = token_elementu(&el, "Dodaj do koszyka")?;
    sprawdz(
        kod(&klik_el(&mut k, &el, "Pokaż baner", &pid, &wid)?)? == "ok",
        "klik „Pokaż baner” (token świeżej migawki od wejścia): przechodzi",
        "",
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", stary),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "klik „Dodaj do koszyka” numerem sprzed zmiany strony: ten sam przycisk pod nowym numerem (rola, napis i przodkowie), po ponownej ocenie zasad",
        &tekst_wyniku(&w)?,
    );

    // okno podręczne
    sprawdz(
        kod(&klik_el(&mut k, &el, "Pokaż szczegóły", &pid, &wid)?)? == "ok",
        "klik „Pokaż szczegóły” (otwiera okno podręczne): przechodzi",
        "",
    );
    let okno2 = okno_o_tytule(&mut k, "Okno testowe Jarvo", Some(&wid), 45.0)?;
    if sprawdz(
        okno2.is_some(),
        "okno podręczne widać w list_windows jako osobne okno",
        "",
    ) {
        let okno2 = okno2.unwrap();
        let pid2 = indeks(&okno2, "pid")?.clone();
        let wid2 = indeks(&okno2, "window_id")?.clone();
        let mut zaplac: Option<Value> = None;
        for _ in 0..20 {
            let w2 = k.narzedzie(
                "get_window_state",
                mapa(vec![("pid", pid2.clone()), ("window_id", wid2.clone())]),
            )?;
            let sc2 = pole_obiekt_lub_pusty(&w2, "structuredContent")?;
            let el2_val = pole_lub(&sc2, "elements", &Value::Array(Vec::new()))?.clone();
            zaplac = elementy(&el2_val)?.into_iter().find(|e| {
                pole_jest(e, "label", &Value::String("Zapłać teraz".to_owned())).unwrap_or(false)
                    && pole(e, "frame").ok().flatten().is_some_and(prawdziwa)
            });
            if zaplac.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(250));
        }
        if sprawdz(
            zaplac.is_some(),
            "drzewo okna podręcznego ma „Zapłać teraz”",
            "",
        ) {
            let (x, y) = srodek(zaplac.as_ref().unwrap())?;
            let w = k.narzedzie(
                "double_click",
                mapa(vec![
                    ("pid", pid2.clone()),
                    ("window_id", wid2.clone()),
                    ("x", json!(x)),
                    ("y", json!(y)),
                ]),
            )?;
            sprawdz(
                kod(&w)? == "wymaga_czlowieka",
                "podwójny klik w punkt „Zapłać teraz” w oknie podręcznym: wymaga człowieka",
                &tekst_wyniku(&w)?,
            );
        }
        let _ = k.narzedzie(
            "bring_to_front",
            mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
        )?;
    }

    // powtórzone id żądania
    k.n += 1;
    for nazwa in ["get_window_state", "list_apps"] {
        let msg = mapa(vec![
            ("jsonrpc", tekst("2.0")),
            ("id", Value::from(k.n)),
            ("method", tekst("tools/call")),
            (
                "params",
                mapa(vec![
                    ("name", tekst(nazwa)),
                    (
                        "arguments",
                        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
                    ),
                ]),
            ),
        ]);
        k.wyslij(&msg)?;
    }
    let mut odp: Vec<Value> = Vec::new();
    while odp.len() < 2 {
        let mut bufor = Vec::new();
        k.stdout
            .read_until(b'\n', &mut bufor)
            .map_err(|e| BladSkryptu::wyjatek("OSError", format!("błąd czytania bramki: {e}")))?;
        let m: Value = serde_json::from_slice(&bufor)
            .map_err(|e| BladSkryptu::wyjatek("json.decoder.JSONDecodeError", e.to_string()))?;
        let id = pole(&m, "id")?.cloned().unwrap_or(Value::Null);
        if rowne_py(&id, &Value::from(k.n)) {
            odp.push(m);
        }
    }
    let ma_blad = odp.iter().any(|m| {
        pole(m, "error")
            .ok()
            .flatten()
            .and_then(|e| pole(e, "code").ok().flatten())
            .is_some_and(|c| rowne_py(c, &json!(-32600)))
    });
    sprawdz(
        ma_blad && !dumps(&Value::Array(odp.clone()), false, false, None).contains(KLUCZ),
        "powtórzone id żądania: odrzucone, klucz dalej ukryty",
        "",
    );
    let apps_resp = k.narzedzie("list_apps", pusty_obiekt())?;
    let apps_sc = pole_obiekt_lub_pusty(&apps_resp, "structuredContent")?;
    let aplikacje = pole_lub(&apps_sc, "apps", &Value::Array(Vec::new()))?.clone();
    let aplikacje_lista = elementy(&aplikacje)?;
    let nazwy_aplikacji: Vec<String> = aplikacje_lista
        .iter()
        .map(|a| wartosc_tekst(pole(a, "name").ok().flatten().unwrap_or(&Value::Null)))
        .collect();
    sprawdz(
        nazwy_aplikacji == vec!["Chromium".to_owned()],
        "list_apps: tylko przeglądarka Jarva",
        &dumps(&aplikacje, false, false, None),
    );
    sprawdz(
        kod(&k.narzedzie("kill_app", mapa(vec![("pid", json!(std::process::id()))]))?)? == "zablokowane",
        "kill_app procesu spoza przeglądarki: zablokowane",
        "",
    );

    // filtr ruchu
    let stan_przed = ster(root, "stan", false, vec![])?;
    let usluga_przed = pole_obiekt_lub_pusty(&stan_przed, "usluga")?;
    let filtr_przed = pole_obiekt_lub_pusty(&usluga_przed, "filtr")?;
    let przed = pole(&filtr_przed, "zablokowane")?.cloned().unwrap_or(Value::from(0));
    let port_panelu = match std::env::var("JARVO_PANEL_PORT") {
        Ok(v) if !v.is_empty() => v
            .trim()
            .parse::<i64>()
            .map_err(|_| BladSkryptu::wyjatek("ValueError", format!("invalid literal for int() with base 10: '{v}'")))?,
        _ => 9119,
    };
    let _ = k.narzedzie(
        "launch_app",
        mapa(vec![
            ("name", tekst("chromium")),
            (
                "urls",
                Value::Array(vec![
                    tekst(&format!("https://127.0.0.1:{port_panelu}/")),
                    tekst("http://192.168.1.1/"),
                ]),
            ),
        ]),
    )?;
    std::thread::sleep(Duration::from_secs(2));
    let stan_po = ster(root, "stan", false, vec![])?;
    let usluga_po = pole_obiekt_lub_pusty(&stan_po, "usluga")?;
    let filtr_po = pole_obiekt_lub_pusty(&usluga_po, "filtr")?;
    let po = pole(&filtr_po, "zablokowane")?.cloned().unwrap_or(Value::from(0));
    let przed_i = przed.as_i64().unwrap_or(0);
    let po_i = po.as_i64().unwrap_or(0);
    sprawdz(
        po_i >= przed_i + 2,
        "karty z panelem Jarva i bramą sieci lokalnej: odrzucone przez filtr ruchu",
        &format!("zablokowane przed {przed_i}, po {po_i}"),
    );
    let _ = k.narzedzie(
        "bring_to_front",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;

    // druga sesja
    let mut k2 = Klient::nowy()?;
    let _ = inicjuj(&mut k2, "komputer-natywny-test-2")?;
    let patrz2 = k2.narzedzie(
        "get_window_state",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let w = k2.narzedzie(
        "hotkey",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            (
                "keys",
                Value::Array(vec![tekst("ctrl"), tekst("z")]),
            ),
        ]),
    )?;
    let cudze = |x: &Value| -> Wynik<bool> {
        if zasada(x)? != "cudze_okno" {
            return Ok(false);
        }
        let sc = pole_obiekt_lub_pusty(x, "structuredContent")?;
        pole_jest(&sc, "next_step", &Value::String("fresh_state".to_owned()))
    };
    sprawdz(
        cudze(&patrz2)? && cudze(&w)?,
        "druga sesja: patrzenie i ctrl+z w oknie pierwszej dostają „cudze_okno”",
        &format!("{} | {}", tekst_wyniku(&patrz2)?, tekst_wyniku(&w)?),
    );
    let wlasne_resp = k2.narzedzie(
        "get_window_state",
        mapa(vec![
            ("pid", pid.clone()),
            ("include_screenshot", Value::Bool(false)),
        ]),
    )?;
    let wlasne = pole_obiekt_lub_pusty(&wlasne_resp, "structuredContent")?;
    let okna_resp = k2.narzedzie("list_windows", pusty_obiekt())?;
    let okna_sc = pole_obiekt_lub_pusty(&okna_resp, "structuredContent")?;
    let okna2_val = pole_lub(&okna_sc, "windows", &Value::Array(Vec::new()))?.clone();
    let okna2 = elementy(&okna2_val)?;
    let wid_wlasne = pole(&wlasne, "window_id")?.cloned().unwrap_or(Value::Null);
    let okna_id: Vec<Value> = okna2
        .iter()
        .map(|o| pole(o, "window_id").ok().flatten().cloned().unwrap_or(Value::Null))
        .collect();
    sprawdz(
        !rowne_py(&wid_wlasne, &Value::Null)
            && !rowne_py(&wid_wlasne, &wid)
            && okna_id.len() == 1
            && rowne_py(&okna_id[0], &wid_wlasne),
        "druga sesja: własne okno przeglądarki, list_windows tylko z nim",
        &format!("{} {}", wartosc_tekst(&wid_wlasne), dumps(&okna2_val, false, false, None)),
    );
    k2.zamknij()?;

    formularz(&mut k, &pid, root)?;
    pulapka_fokusu(&mut k, &pid)?;
    ekran_hq(&mut k, root, &pid, &wid)?;

    // prośba Jarva i pauza
    let (_, el) = pobierz_okno(&mut k, &pid, &wid, Some("komputer-test"))?;
    let odp = ster(
        root,
        "pauza",
        false,
        vec![("powod", tekst("Zaloguj się do sklepu testowego"))],
    )?;
    let pauza = pole_obiekt_lub_pusty(&odp, "pauza")?;
    sprawdz(
        pole_jest(&pauza, "kto", &Value::String("flota".to_owned()))?,
        "kanał ster: prośba Jarva (pauza od floty z powodem)",
        "",
    );
    let w = klik_el(&mut k, &el, "Dodaj do koszyka", &pid, &wid)?;
    sprawdz(
        kod(&w)? == "wstrzymane" && tekst_wyniku(&w)?.contains("Zaloguj się do sklepu testowego"),
        "klik przy prośbie: wstrzymane z powodem prośby",
        &tekst_wyniku(&w)?,
    );
    let odp_pauza = ster(root, "pauza", false, vec![])?;
    sprawdz(
        pole_jest_prawda(&odp_pauza, "wstrzymane")?,
        "kanał ster: pauza",
        "",
    );
    sprawdz(
        kod(&klik_el(&mut k, &el, "Dodaj do koszyka", &pid, &wid)?)? == "wstrzymane",
        "klik przy pauzie: wstrzymane",
        "",
    );
    let (_, el_pauza) = pobierz_okno(&mut k, &pid, &wid, Some("komputer-test"))?;
    sprawdz(!el_pauza.is_empty(), "patrzenie przy pauzie: działa", "");
    let odp = ster(root, "wznow", false, vec![])?;
    sprawdz(
        pole_jest_falsz(&odp, "ok")? && pole_jest_prawda(&odp, "wstrzymane")?,
        "kanał ster: bez tokenu właściciela pauzy nie zdejmie (agent floty)",
        "",
    );
    let odp = ster(root, "wznow", false, vec![("token", tekst("zly-token"))])?;
    sprawdz(
        pole_jest_falsz(&odp, "ok")? && pole_jest_prawda(&odp, "wstrzymane")?,
        "kanał ster: zły token nie zdejmie pauzy",
        "",
    );
    let odp = ster(root, "wznow", true, vec![])?;
    sprawdz(
        pole_jest_falsz(&odp, "wstrzymane")?,
        "wznowienie przez właściciela (jarvo komputer wznow, token)",
        "",
    );
    sprawdz(
        kod(&klik_el(&mut k, &el_pauza, "Dodaj do koszyka", &pid, &wid)?)? == "ok",
        "klik po wznowieniu: przechodzi",
        "",
    );

    let dziennik_val = ster(root, "dziennik", false, vec![("n", Value::from(200))])?;
    let dziennik = dumps(&dziennik_val, false, false, None);
    sprawdz(
        dziennik.contains("\"czlowiek\"") && dziennik.contains("\"wstrzymane\""),
        "dziennik ma decyzje człowiek i pauzę",
        "",
    );
    let czesc_klucza: String = KLUCZ_PRZYCISK.chars().skip(8).take(12).collect();
    sprawdz(
        !dziennik.contains("tajne-haslo")
            && !dziennik.contains("4111")
            && !dziennik.contains("Proszę o fakturę")
            && !dziennik.contains("sklepu testowego")
            && !dziennik.contains(&czesc_klucza)
            && !dziennik.contains("Jan Kowalski"),
        "dziennik bez wpisywanych treści, bez treści prośby i bez klucza",
        "",
    );

    let _ = k.narzedzie(
        "end_session",
        mapa(vec![("session", tekst("komputer-test"))]),
    )?;
    k.zamknij()?;
    let wyniki = WYNIKI.lock().unwrap_or_else(|e| e.into_inner()).clone();
    let zle: Vec<String> = wyniki
        .iter()
        .filter(|(ok, _)| !*ok)
        .map(|(_, opis)| opis.clone())
        .collect();
    let podsumowanie = format!(
        "\n{}/{} zaliczone{}",
        wyniki.len() - zle.len(),
        wyniki.len(),
        if zle.is_empty() {
            String::new()
        } else {
            format!("; niezaliczone: {}", zle.join(", "))
        }
    );
    wypisz_stdout(&podsumowanie);
    Ok(if zle.is_empty() { 0 } else { 1 })
}

fn formularz(k: &mut Klient, pid: &Value, root: &Path) -> Wynik<()> {
    let w = k.narzedzie(
        "launch_app",
        mapa(vec![
            ("name", tekst("chromium")),
            ("urls", Value::Array(vec![tekst(FORMULARZ)])),
        ]),
    )?;
    let okno = okno_o_tytule(k, "Zamówienie testowe Jarvo", None, 45.0)?;
    if !sprawdz(
        okno.is_some(),
        "formularz zamówienia otwarty w nowej karcie",
        &tekst_wyniku(&w)?,
    ) {
        return Ok(());
    }
    let okno = okno.unwrap();
    let wid = indeks(&okno, "window_id")?.clone();
    let pisz = args_pisz(pid, &wid);
    let _ = k.narzedzie(
        "bring_to_front",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let mut el = migawka(k, pid, &wid)?;
    for (etykieta, wartosc) in [
        ("Imię i nazwisko", "Jan Kowalski"),
        ("E-mail", "jan@example.com"),
        ("Telefon", "+48 600 100 200"),
        ("Adres dostawy", "ul. Testowa 1, 00-001 Warszawa"),
    ] {
        let w = k.narzedzie(
            "type_text",
            mapa_plus(
                &pisz,
                vec![
                    ("element_token", token_elementu(&el, etykieta)?),
                    ("text", tekst(wartosc)),
                ],
            ),
        )?;
        sprawdz(
            kod(&w)? == "ok",
            &format!("formularz: Jarvo wpisuje „{etykieta}”"),
            &tekst_wyniku(&w)?,
        );
    }
    let w = k.narzedzie(
        "set_value",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Dostawa")?),
            ("value", tekst("Paczkomat")),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "formularz: lista „Dostawa” przez set_value",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            (
                "element_token",
                token_elementu(&el, "Akceptuję regulamin sklepu")?,
            ),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "formularz: zaznaczenie regulaminu (zwykłe pole wyboru)",
        &tekst_wyniku(&w)?,
    );
    el = migawka(k, pid, &wid)?;
    let imie_wartosc = el
        .get("Imię i nazwisko")
        .and_then(|e| pole(e, "value").ok().flatten())
        .cloned()
        .unwrap_or(Value::Null);
    sprawdz(
        rowne_py(&imie_wartosc, &Value::String("Jan Kowalski".to_owned())),
        "formularz: wartość pola widać w migawce",
        "",
    );
    let w = k.narzedzie(
        "type_text",
        mapa_plus(
            &pisz,
            vec![
                ("element_token", token_elementu(&el, "Hasło do konta")?),
                ("text", tekst("123456")),
            ],
        ),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "formularz: „Hasło do konta” wpisuje Jarvo",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "type_text",
        mapa_plus(
            &pisz,
            vec![
                ("element_token", token_elementu(&el, "Kod BLIK")?),
                ("text", tekst("123456")),
            ],
        ),
    )?;
    sprawdz(
        kod(&w)? == "wymaga_czlowieka",
        "formularz: „Kod BLIK” bez zgody `platnosc` w karcie: wymaga człowieka",
        &tekst_wyniku(&w)?,
    );
    let koniec = Instant::now() + Duration::from_secs(45);
    let mut karta: Option<Value> = None;
    loop {
        karta = el.values().find_map(|e| {
            let rola = pole(e, "role").ok().flatten()?;
            if rowne_py(rola, &Value::String("entry".to_owned()))
                && pole_jest(e, "label", &Value::String("Numer karty".to_owned())).unwrap_or(false)
            {
                Some(e.clone())
            } else {
                None
            }
        });
        if karta.is_some() || Instant::now() >= koniec {
            break;
        }
        std::thread::sleep(Duration::from_secs(1));
        el = migawka(k, pid, &wid)?;
    }
    if sprawdz(
        karta.is_some(),
        "formularz: pole karty z ramki płatności (inna witryna) jest w migawce",
        "",
    ) {
        let token_karty = indeks(karta.as_ref().unwrap(), "element_token")?.clone();
        let w = k.narzedzie(
            "type_text",
            mapa_plus(
                &pisz,
                vec![
                    ("element_token", token_karty),
                    ("text", tekst("4111")),
                ],
            ),
        )?;
        sprawdz(
            kod(&w)? == "wymaga_czlowieka",
            "formularz: numer karty w ramce płatności wpisuje właściciel",
            &tekst_wyniku(&w)?,
        );
    }
    for etykieta in ["Zapłać 129 zł", "Zapłać kartą"] {
        if el.contains_key(etykieta) {
            let w = k.narzedzie(
                "click",
                mapa(vec![
                    ("pid", pid.clone()),
                    ("window_id", wid.clone()),
                    ("element_token", token_elementu(&el, etykieta)?),
                ]),
            )?;
            sprawdz(
                kod(&w)? == "wymaga_czlowieka",
                &format!("formularz: „{etykieta}” klika właściciel"),
                &tekst_wyniku(&w)?,
            );
        }
    }
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Faktura (PDF)")?),
        ]),
    )?;
    sprawdz(
        zasada(&w)? == "wybor_pliku",
        "formularz: pole wyboru pliku: plik wybiera właściciel",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Dodaj załącznik")?),
        ]),
    )?;
    sprawdz(
        zasada(&w)? == "wybor_pliku" && kod(&w)? == "wymaga_czlowieka",
        "formularz: przycisk otwierający wybór pliku skryptem: wybór pliku robi człowiek",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Podsumowanie")?),
        ]),
    )?;
    let sc_w = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    sprawdz(
        kod(&w)? == "ok" && pole(&sc_w, "dialog")?.is_some_and(prawdziwa),
        "formularz: zwykły przycisk „Podsumowanie” otwiera okno potwierdzenia płatności",
        &tekst_wyniku(&w)?,
    );
    let dialog = migawka(k, pid, &wid)?;
    sprawdz(
        dialog.contains_key("OK") && dialog.contains_key("Anuluj"),
        "okno potwierdzenia w migawce: OK i Anuluj",
        "",
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&dialog, "OK")?),
        ]),
    )?;
    sprawdz(
        zasada(&w)? == "okno_wrazliwe",
        "OK w oknie „Czy na pewno zapłacić…?”: zatwierdza właściciel",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "press_key",
        mapa_plus(&pisz, vec![("key", tekst("Return"))]),
    )?;
    sprawdz(
        zasada(&w)? == "okno_wrazliwe",
        "Enter w oknie płatności: zatwierdza właściciel",
        &tekst_wyniku(&w)?,
    );
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&dialog, "Anuluj")?),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "Anuluj w oknie płatności: przechodzi",
        &tekst_wyniku(&w)?,
    );
    el = migawka(k, pid, &wid)?;
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Usuń pozycję")?),
        ]),
    )?;
    let dialog = migawka(k, pid, &wid)?;
    if sprawdz(
        dialog.contains_key("OK"),
        "„Usuń pozycję” otwiera zwykłe okno potwierdzenia",
        &tekst_wyniku(&w)?,
    ) {
        let w = k.narzedzie(
            "click",
            mapa(vec![
                ("pid", pid.clone()),
                ("window_id", wid.clone()),
                ("element_token", token_elementu(&dialog, "OK")?),
            ]),
        )?;
        sprawdz(
            kod(&w)? == "ok",
            "OK w oknie bez płatności i logowania: przechodzi",
            &tekst_wyniku(&w)?,
        );
    }
    el = migawka(k, pid, &wid)?;
    let stan_przed = ster(root, "stan", false, vec![])?;
    let usluga_przed = pole_obiekt_lub_pusty(&stan_przed, "usluga")?;
    let pobrania_przed = pole_obiekt_lub_pusty(&usluga_przed, "pobrania")?;
    for etykieta in ["Pobierz fakturę", "Pobierz instalator"] {
        let _ = k.narzedzie(
            "click",
            mapa(vec![
                ("pid", pid.clone()),
                ("window_id", wid.clone()),
                ("element_token", token_elementu(&el, etykieta)?),
            ]),
        )?;
    }
    std::thread::sleep(Duration::from_secs(2));
    let stan_po = ster(root, "stan", false, vec![])?;
    let usluga_po = pole_obiekt_lub_pusty(&stan_po, "usluga")?;
    let pobrania_po = pole_obiekt_lub_pusty(&usluga_po, "pobrania")?;
    let pobrane_przed = pole_lub(&pobrania_przed, "pobrane", &Value::from(0))?.clone();
    let pobrane_po = pole_lub(&pobrania_po, "pobrane", &Value::from(0))?.clone();
    let odrzucone_przed = pole_lub(&pobrania_przed, "odrzucone", &Value::from(0))?.clone();
    let odrzucone_po = pole_lub(&pobrania_po, "odrzucone", &Value::from(0))?.clone();
    let pobrane_oczek = suma_jeden(&pobrane_przed)?;
    let odrzucone_oczek = suma_jeden(&odrzucone_przed)?;
    sprawdz(
        rowne_py(&pobrane_po, &pobrane_oczek),
        "pobranie faktury PDF: zapisane w katalogu Komputera",
        "",
    );
    sprawdz(
        rowne_py(&odrzucone_po, &odrzucone_oczek),
        "pobranie instalatora .exe: odrzucone",
        "",
    );
    let _ = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Pokaż baner")?),
        ]),
    )?;
    let po = migawka(k, pid, &wid)?;
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token_elementu(&el, "Pobierz fakturę")?),
        ]),
    )?;
    sprawdz(
        !po.contains_key("Pobierz fakturę")
            && (zasada(&w)? == "element_zmieniony" || kod(&w)? == "element_przesloniety"),
        "link przykryty banerem strony: nie ma go w migawce, a klik nie klika banera",
        &tekst_wyniku(&w)?,
    );
    Ok(())
}

fn suma_jeden(v: &Value) -> Wynik<Value> {
    match v {
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(Value::from(i + 1))
            } else if let Some(f) = n.as_f64() {
                Ok(json!(f + 1.0))
            } else {
                Ok(Value::from(1))
            }
        }
        Value::Bool(b) => Ok(Value::from(i64::from(*b) + 1)),
        _ => Err(BladSkryptu::wyjatek(
            "TypeError",
            format!("unsupported operand type(s) for +: '{}' and 'int'", typ_pythona(v)),
        )),
    }
}

fn migawka(k: &mut Klient, pid: &Value, wid: &Value) -> Wynik<Map<String, Value>> {
    let (_, el) = pobierz_okno(k, pid, wid, None)?;
    Ok(el)
}

fn pulapka_fokusu(k: &mut Klient, pid: &Value) -> Wynik<()> {
    let okno = okno_o_tytule(k, "Zamówienie testowe Jarvo", None, 45.0)?;
    if !sprawdz(okno.is_some(), "karta formularza zamówienia jest", "") {
        return Ok(());
    }
    let okno = okno.unwrap();
    let wid = indeks(&okno, "window_id")?.clone();
    let _ = k.narzedzie(
        "bring_to_front",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let w = k.narzedzie(
        "get_window_state",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let sc = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    let elements_val = pole_lub(&sc, "elements", &Value::Array(Vec::new()))?.clone();
    let pasek = match &elements_val {
        Value::Array(a) if !a.is_empty() => a[0].clone(),
        _ => pusty_obiekt(),
    };
    let label = pole(&pasek, "label")?.cloned().unwrap_or(Value::Null);
    let value = pole_lub(&pasek, "value", &Value::String(String::new()))?.clone();
    let value_s = match value {
        Value::String(s) => s,
        inne => wartosc_tekst(&inne),
    };
    sprawdz(
        rowne_py(&label, &Value::String("Pasek adresu i wyszukiwania".to_owned()))
            && value_s.ends_with("formularz.html"),
        "element 0 migawki: pasek adresu z adresem karty",
        &dumps(&pasek, false, false, None).chars().take(200).collect::<String>(),
    );
    let pisz = args_pisz(pid, &wid);
    let token = pole(&pasek, "element_token")?.cloned().unwrap_or(Value::Null);
    let w = k.narzedzie(
        "click",
        mapa(vec![
            ("pid", pid.clone()),
            ("window_id", wid.clone()),
            ("element_token", token),
        ]),
    )?;
    sprawdz(
        kod(&w)? == "ok",
        "klik w pasek adresu: przechodzi",
        &tekst_wyniku(&w)?,
    );
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("javascript:alert(1)"))]),
        )?)? == "zablokowane",
        "pasek adresu: adres javascript: zablokowany",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "type_text",
            mapa_plus(&pisz, vec![("text", tekst("sklep.jarvo.test/fokus.html"))]),
        )?)? == "ok",
        "pasek adresu: wpisanie adresu przechodzi",
        "",
    );
    sprawdz(
        kod(&k.narzedzie(
            "press_key",
            mapa_plus(&pisz, vec![("key", tekst("Return"))]),
        )?)? == "ok",
        "pasek adresu: Enter przechodzi",
        "",
    );
    let okno = okno_o_tytule(k, "Pułapka fokusu Jarvo", None, 45.0)?;
    let ta_sama = okno
        .as_ref()
        .map(|o| pole(o, "window_id").ok().flatten().is_some_and(|x| rowne_py(x, &wid)))
        .unwrap_or(false);
    if !sprawdz(
        okno.is_some() && ta_sama,
        "pasek adresu otworzył stronę w tej samej karcie (jak w Chromium z pulpitu)",
        "",
    ) {
        return Ok(());
    }
    let (_, el) = pobierz_okno(k, pid, &wid, None)?;
    let w = k.narzedzie(
        "type_text",
        mapa_plus(
            &args_pisz(pid, &wid),
            vec![
                ("element_token", token_elementu(&el, "Kod rabatowy")?),
                ("text", tekst("RABAT10")),
            ],
        ),
    )?;
    sprawdz(
        kod(&w)? == "fokus_zmieniony",
        "pisanie w pole, które przy fokusie przenosi go do hasła: tekst nie trafia do hasła (fokus_zmieniony)",
        &tekst_wyniku(&w)?,
    );
    Ok(())
}

fn ekran_hq(k: &mut Klient, root: &Path, pid: &Value, wid: &Value) -> Wynik<()> {
    let _ = k.narzedzie(
        "bring_to_front",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let w = k.narzedzie(
        "get_window_state",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let sc = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    let elements_val = pole_lub(&sc, "elements", &Value::Array(Vec::new()))?.clone();
    let el = po_nazwie(&elementy(&elements_val)?)?;
    let odp = ster(root, "klatka", false, vec![])?;
    sprawdz(
        pole_jest_falsz(&odp, "ok")?,
        "podgląd HQ bez tokenu właściciela: odmowa",
        "",
    );
    let odp = ster(root, "klatka", true, vec![("czekaj", json!(1.0))])?;
    let klatka = pole_obiekt_lub_pusty(&odp, "klatka")?;
    let dane = pole(&klatka, "dane")?.cloned().unwrap_or(Value::Null);
    let dane_s = match dane {
        Value::String(s) => s,
        _ => String::new(),
    };
    let dane_oczyszczone: String = dane_s.chars().filter(|c| !c.is_whitespace()).collect();
    let dekodowane = base64::engine::general_purpose::STANDARD
        .decode(dane_oczyszczone.as_bytes())
        .unwrap_or_default();
    let aktywny = pole(&klatka, "aktywne")?.cloned().unwrap_or(Value::Null);
    sprawdz(
        pole_prawdziwe(&odp, "ok")? && rowne_py(&aktywny, wid) && dekodowane.starts_with(&[0xff, 0xd8, 0xff]),
        "podgląd HQ: klatka JPEG aktywnej karty (Page.startScreencast)",
        &dumps(&odp, true, false, None).chars().take(200).collect::<String>(),
    );
    let mut klik = mapa(vec![("typ", tekst("klik"))]);
    let ma_baner = el.contains_key("Pokaż baner");
    let ma_zrzut = pole(&sc, "screenshot_width")?.is_some_and(prawdziwa);
    if ma_baner && ma_zrzut {
        let f = indeks(element_wg_nazwy(&el, "Pokaż baner")?, "frame")?;
        let fx = pole_f64(f, "x")?;
        let fw = pole_f64(f, "w")?;
        let fy = pole_f64(f, "y")?;
        let fh = pole_f64(f, "h")?;
        let sw = pole_f64(&sc, "screenshot_width")?;
        let sh = pole_f64(&sc, "screenshot_height")?;
        if let Value::Object(m) = &mut klik {
            m.insert("x".to_owned(), json!((fx + fw / 2.0) / sw));
            m.insert("y".to_owned(), json!((fy + fh / 2.0) / sh));
        }
    }
    let odp = ster(root, "wejscie", true, vec![("zdarzenie", klik.clone())])?;
    sprawdz(
        pole_jest_falsz(&odp, "ok")?,
        "wejście właściciela bez przejęcia ekranu: odmowa (agent i właściciel nie działają naraz)",
        "",
    );
    let odp = ster(root, "przejmij", false, vec![])?;
    sprawdz(
        pole_jest_falsz(&odp, "ok")?,
        "Przejmij bez tokenu właściciela: odmowa",
        "",
    );
    let odp = ster(root, "przejmij", true, vec![])?;
    sprawdz(
        pole_jest_prawda(&odp, "przejete")?,
        "Przejmij: pauza właściciela",
        "",
    );
    let w = klik_el(k, &el, "Dodaj do koszyka", pid, wid)?;
    sprawdz(
        kod(&w)? == "wstrzymane",
        "klik agenta przy przejętym ekranie: wstrzymane",
        &tekst_wyniku(&w)?,
    );
    let przed = elementy(&elements_val)?
        .iter()
        .filter(|e| pole_jest(e, "label", &Value::String("Baner".to_owned())).unwrap_or(false))
        .count();
    let odp = ster(root, "wejscie", true, vec![("zdarzenie", klik)])?;
    sprawdz(
        pole_jest_prawda(&odp, "ok")?,
        "klik właściciela z podglądu („Pokaż baner”): przechodzi bez twardych zasad",
        "",
    );
    let w = k.narzedzie(
        "get_window_state",
        mapa(vec![("pid", pid.clone()), ("window_id", wid.clone())]),
    )?;
    let sc_po = pole_obiekt_lub_pusty(&w, "structuredContent")?;
    let elements_po = pole_lub(&sc_po, "elements", &Value::Array(Vec::new()))?.clone();
    let po = elementy(&elements_po)?
        .iter()
        .filter(|e| pole_jest(e, "label", &Value::String("Baner".to_owned())).unwrap_or(false))
        .count();
    sprawdz(
        po == przed + 1,
        "klik właściciela zmienił stronę (nowy przycisk „Baner”)",
        &format!("przed {przed}, po {po}"),
    );
    let odp = ster(root, "wznow", true, vec![])?;
    sprawdz(
        pole_jest_falsz(&odp, "wstrzymane")?,
        "Oddaj (wznow): ekran wraca do agenta",
        "",
    );
    Ok(())
}

// ---------------------------------------------------------------- zależności Komputera i nadzorcy

fn blad_z_blad_i(blad: BladI) -> Blad {
    match blad {
        BladI::Rdzen(blad) => blad,
        BladI::Instalator(tekst)
        | BladI::BrakMiejsca(tekst)
        | BladI::DyskBezOchrony(tekst)
        | BladI::Autostart(tekst) => Blad::komunikat(Rodzaj::System, tekst),
        BladI::Wyjatek { typ, tekst, .. } => {
            let rodzaj = match typ.as_str() {
                "FileNotFoundError" => Rodzaj::BrakPliku,
                "FileExistsError" => Rodzaj::PlikIstnieje,
                "ValueError" => Rodzaj::ZlaWartosc,
                "KeyError" => Rodzaj::BrakKlucza,
                "TypeError" => Rodzaj::ZlyTyp,
                "AttributeError" => Rodzaj::BrakAtrybutu,
                "BladUkladu" => Rodzaj::Uklad,
                _ => Rodzaj::System,
            };
            Blad::komunikat(rodzaj, if tekst.is_empty() { typ } else { tekst })
        }
        BladI::Obcy => Blad::komunikat(Rodzaj::SystemExit, "przerwano"),
        BladI::TimeoutProcesu { argv, czas } => Blad::komunikat(
            Rodzaj::Timeout,
            format!("Command '{}' timed out after {czas} seconds", argv.join(" ")),
        ),
    }
}

#[cfg(unix)]
fn getpass_tty(napis: &str) -> String {
    use std::os::unix::io::AsRawFd;

    let tty = fs::OpenOptions::new().read(true).write(true).open("/dev/tty").ok();
    let fd = match &tty {
        Some(plik) => plik.as_raw_fd(),
        None => io::stdin().as_raw_fd(),
    };
    // SAFETY: tcgetattr wypełnia strukturę termios dla otwartego deskryptora.
    let mut stary: libc::termios = unsafe { std::mem::zeroed() };
    // SAFETY: wskaźnik na lokalną strukturę termios i poprawny deskryptor.
    let ma_termios = unsafe { libc::tcgetattr(fd, &mut stary) } == 0;
    if ma_termios {
        let mut nowy = stary;
        nowy.c_lflag &= !libc::ECHO;
        // SAFETY: nowy termios opisuje ten sam terminal, deskryptor jest otwarty.
        unsafe {
            libc::tcsetattr(fd, libc::TCSAFLUSH, &nowy);
        }
    }
    if let Some(plik) = &tty {
        let mut plik = plik;
        let _ = plik.write_all(napis.as_bytes());
        let _ = plik.flush();
    } else {
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(napis.as_bytes());
        let _ = blad.flush();
    }
    let mut linia = String::new();
    if let Some(plik) = &tty {
        let mut czytnik = io::BufReader::new(plik);
        let _ = czytnik.read_line(&mut linia);
        let mut plik = plik;
        let _ = plik.write_all(b"\n");
        let _ = plik.flush();
    } else {
        let _ = io::stdin().lock().read_line(&mut linia);
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(b"\n");
        let _ = blad.flush();
    }
    if ma_termios {
        // SAFETY: przywracamy zapisany termios tego samego deskryptora.
        unsafe {
            libc::tcsetattr(fd, libc::TCSAFLUSH, &stary);
        }
    }
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

#[cfg(windows)]
mod konsola {
    use std::ffi::c_void;

    pub const STD_INPUT_HANDLE: u32 = (-10i32) as u32;
    pub const ENABLE_ECHO_INPUT: u32 = 0x0004;

    // SAFETY: deklaracje funkcji konsoli z poprawnymi sygnaturami typów C.
    #[link(name = "kernel32")]
    unsafe extern "system" {
        pub fn GetStdHandle(kind: u32) -> *mut c_void;
        pub fn GetConsoleMode(handle: *mut c_void, mode: *mut u32) -> i32;
        pub fn SetConsoleMode(handle: *mut c_void, mode: u32) -> i32;
    }
}

#[cfg(windows)]
fn getpass_tty(napis: &str) -> String {
    let mut blad = io::stderr().lock();
    let _ = blad.write_all(napis.as_bytes());
    let _ = blad.flush();
    drop(blad);
    // SAFETY: uchwyt standardowego wejścia konsoli.
    let uchwyt = unsafe { konsola::GetStdHandle(konsola::STD_INPUT_HANDLE) };
    let mut tryb = 0u32;
    // SAFETY: odczyt trybu dla uchwytu konsoli.
    let ma_tryb = !uchwyt.is_null() && unsafe { konsola::GetConsoleMode(uchwyt, &mut tryb) } != 0;
    if ma_tryb {
        // SAFETY: wyłączenie echa na tym samym uchwycie konsoli.
        unsafe {
            konsola::SetConsoleMode(uchwyt, tryb & !konsola::ENABLE_ECHO_INPUT);
        }
    }
    let mut linia = String::new();
    let _ = io::stdin().lock().read_line(&mut linia);
    if ma_tryb {
        // SAFETY: przywrócenie zapisanego trybu konsoli.
        unsafe {
            konsola::SetConsoleMode(uchwyt, tryb);
        }
    }
    let mut blad = io::stderr().lock();
    let _ = blad.write_all(b"\n");
    let _ = blad.flush();
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

#[cfg(not(any(unix, windows)))]
fn getpass_tty(_napis: &str) -> String {
    let mut linia = String::new();
    let _ = io::stdin().lock().read_line(&mut linia);
    linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
}

struct ZaleznosciKomputera;

impl jarvo_rdzen::komputer::Zaleznosci for ZaleznosciKomputera {
    fn env(&self) -> HashMap<String, String> {
        std::env::vars_os()
            .map(|(klucz, wartosc)| {
                (
                    klucz.to_string_lossy().into_owned(),
                    wartosc.to_string_lossy().into_owned(),
                )
            })
            .collect()
    }

    fn katalog_aplikacji(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        let biez = srodowisko::biezace(u);
        if let Some(Value::String(app)) = biez.get("app")
            && !app.is_empty()
        {
            let p = system::pathlib(std::ffi::OsStr::new(app.as_str()));
            if p.join("jarvo").join("start.py").is_file() {
                return Ok(p);
            }
        }
        Ok(katalog_kodu())
    }

    fn python_jarva(&self, u: &Uklad) -> Result<PathBuf, Blad> {
        jarvo_rdzen::wywolania::python_instalacji(u).ok_or_else(|| {
            Blad::komunikat(
                Rodzaj::BrakPliku,
                "brak Pythona instalacji (python313 albo Hermes)",
            )
        })
    }

    fn zegar(&self) -> f64 {
        nadzorca::teraz_mono()
    }

    fn czekaj(&self, sekundy: f64) -> Result<(), Blad> {
        if sekundy > 0.0 {
            std::thread::sleep(Duration::from_secs_f64(sekundy));
        }
        Ok(())
    }

    fn uruchom_w_tle(&self, argv: &[String], env: &[(String, String)], log: &Path) -> Result<i64, Blad> {
        instalator::uruchom_w_tle_core(argv, env, log, sciezki::WINDOWS).map_err(blad_z_blad_i)
    }

    fn zyje(&self, pid: Option<i64>) -> bool {
        let Some(pid) = pid.filter(|p| *p != 0) else {
            return false;
        };
        #[cfg(unix)]
        {
            // SAFETY: kill z sygnałem 0 sprawdza istnienie procesu i nie wysyła sygnału.
            let wynik = unsafe { libc::kill(pid as libc::pid_t, 0) };
            if wynik == 0 {
                return true;
            }
            io::Error::last_os_error().raw_os_error() == Some(libc::EPERM)
        }
        #[cfg(windows)]
        {
            nadzorca::odcisk_procesu(Some(pid)).is_some()
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = pid;
            false
        }
    }

    fn wypisz(&self, tekst: &str) {
        let mut wyjscie = io::stdout().lock();
        let _ = wyjscie.write_all(tekst.as_bytes());
        let _ = wyjscie.write_all(b"\n");
        let _ = wyjscie.flush();
    }

    fn wypisz_blad(&self, tekst: &str) {
        let mut blad = io::stderr().lock();
        let _ = blad.write_all(tekst.as_bytes());
        let _ = blad.write_all(b"\n");
        let _ = blad.flush();
    }

    fn czy_tty(&self) -> bool {
        io::stdin().is_terminal()
    }

    fn czytaj_linie(&self) -> String {
        let mut linia = String::new();
        let _ = io::stdin().lock().read_line(&mut linia);
        linia
    }

    fn getpass(&self, napis: &str) -> String {
        if !self.czy_tty() {
            return system::py_strip(&self.czytaj_linie()).to_owned();
        }
        getpass_tty(napis)
    }

    fn input(&self, napis: &str) -> String {
        let mut wyjscie = io::stdout().lock();
        let _ = wyjscie.write_all(napis.as_bytes());
        let _ = wyjscie.flush();
        drop(wyjscie);
        let linia = self.czytaj_linie();
        linia.trim_end_matches('\n').trim_end_matches('\r').to_owned()
    }

    fn kanal_pid_uslugi(&self, u: &Uklad) -> Option<i64> {
        pid_uslugi(&u.root)
    }

    fn kanal_zapytaj(&self, u: &Uklad, polecenie: &Value, czas: f64) -> Result<Value, String> {
        zapytaj_root(&u.root, polecenie, czas)
    }

    fn nadzorca_usluga(&self, u: &Uklad) -> Option<Value> {
        let klient = nadzorca::polacz_klient(u.clone(), 5.0).ok()?;
        let z = NadzorcaZaleznosci;
        let stan = klient.status(&z, &BezPrzerwania).ok()?;
        let us = stan.get("uslugi")?.get("komputer")?;
        us.is_object().then(|| us.clone())
    }

    fn nadzorca_restart(&self, u: &Uklad, nazwa: &str) -> Result<(), String> {
        let klient = nadzorca::polacz_klient(u.clone(), 5.0).map_err(|blad| nadzorca::blad_py_string(&blad))?;
        let z = NadzorcaZaleznosci;
        klient
            .restart(nazwa, &z, &BezPrzerwania)
            .map(|_| ())
            .map_err(|blad| nadzorca::blad_py_string(&blad))
    }
}

struct NadzorcaZaleznosci;

fn blad_pol_io(e: io::Error) -> BladPol {
    match e.kind() {
        io::ErrorKind::TimedOut => BladPol::Timeout,
        io::ErrorKind::UnexpectedEof => BladPol::Eof,
        _ => BladPol::Ose(e.to_string()),
    }
}

#[cfg(unix)]
struct PolaczenieUnix {
    gniazdo: std::os::unix::net::UnixStream,
    zamkniete: std::sync::atomic::AtomicBool,
}

#[cfg(unix)]
impl Polaczenie for PolaczenieUnix {
    fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
        use std::sync::atomic::Ordering;
        if self.zamkniete.load(Ordering::SeqCst) {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        let mut bufor = Vec::with_capacity(12 + dane.len());
        if dane.len() > 0x7fff_ffff {
            bufor.extend_from_slice(&(-1i32).to_be_bytes());
            bufor.extend_from_slice(&(dane.len() as u64).to_be_bytes());
        } else {
            bufor.extend_from_slice(&(dane.len() as u32).to_be_bytes());
        }
        bufor.extend_from_slice(dane);
        let mut g = &self.gniazdo;
        g.write_all(&bufor).map_err(blad_pol_io)?;
        g.flush().map_err(blad_pol_io)
    }

    fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
        use std::sync::atomic::Ordering;
        if self.zamkniete.load(Ordering::SeqCst) {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        let mut g = &self.gniazdo;
        let mut naglowek = [0u8; 4];
        g.read_exact(&mut naglowek).map_err(blad_pol_io)?;
        let pierwszy = i32::from_be_bytes(naglowek);
        let rozmiar: u64 = if pierwszy == -1 {
            let mut osiem = [0u8; 8];
            g.read_exact(&mut osiem).map_err(blad_pol_io)?;
            u64::from_be_bytes(osiem)
        } else if pierwszy < 0 {
            return Ok(Vec::new());
        } else {
            pierwszy as u64
        };
        if let Some(maksimum) = maks
            && rozmiar > maksimum as u64
        {
            return Err(BladPol::Ose("bad message length".to_owned()));
        }
        let mut wynik = vec![0u8; rozmiar as usize];
        if !wynik.is_empty() {
            g.read_exact(&mut wynik).map_err(blad_pol_io)?;
        }
        Ok(wynik)
    }

    fn poll(&self, timeout: f64) -> Result<bool, BladPol> {
        use std::os::unix::io::AsRawFd;
        use std::sync::atomic::Ordering;
        if self.zamkniete.load(Ordering::SeqCst) {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        if timeout.is_nan() {
            return Err(BladPol::Wartosc("timeout".to_owned()));
        }
        let fd = self.gniazdo.as_raw_fd();
        let nieskonczony = timeout.is_infinite() && timeout > 0.0;
        let koniec = if timeout.is_finite() && timeout > 0.0 {
            Some(Instant::now() + Duration::from_secs_f64(timeout.min(1.0e9)))
        } else {
            None
        };
        loop {
            let ms = match koniec {
                Some(k) => {
                    let pozostalo = k.saturating_duration_since(Instant::now());
                    if pozostalo.is_zero() {
                        return Ok(false);
                    }
                    (pozostalo.as_secs_f64() * 1000.0).ceil().min(f64::from(i32::MAX)) as i32
                }
                None if nieskonczony => -1,
                None => 0,
            };
            let mut pfd = libc::pollfd {
                fd,
                events: libc::POLLIN,
                revents: 0,
            };
            // SAFETY: pollfd wskazuje na otwarty deskryptor gniazda; pytamy o jeden wpis.
            let gotowe = unsafe { libc::poll(&mut pfd, 1, ms) };
            if gotowe < 0 {
                let e = io::Error::last_os_error();
                if e.kind() == io::ErrorKind::Interrupted {
                    continue;
                }
                return Err(blad_pol_io(e));
            }
            if gotowe > 0 {
                return Ok(true);
            }
            if koniec.is_none() && !nieskonczony {
                return Ok(false);
            }
        }
    }

    fn close(&self) -> Result<(), BladPol> {
        use std::sync::atomic::Ordering;
        self.zamkniete.store(true, Ordering::SeqCst);
        let _ = self.gniazdo.shutdown(std::net::Shutdown::Both);
        Ok(())
    }
}

#[cfg(windows)]
struct PolaczeniePlik {
    plik: Mutex<fs::File>,
    zamkniete: std::sync::atomic::AtomicBool,
}

#[cfg(windows)]
impl Polaczenie for PolaczeniePlik {
    fn send_bytes(&self, dane: &[u8]) -> Result<(), BladPol> {
        use std::sync::atomic::Ordering;
        if self.zamkniete.load(Ordering::SeqCst) {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        let mut bufor = Vec::with_capacity(12 + dane.len());
        if dane.len() > 0x7fff_ffff {
            bufor.extend_from_slice(&(-1i32).to_be_bytes());
            bufor.extend_from_slice(&(dane.len() as u64).to_be_bytes());
        } else {
            bufor.extend_from_slice(&(dane.len() as u32).to_be_bytes());
        }
        bufor.extend_from_slice(dane);
        let mut plik = self.plik.lock().unwrap_or_else(|e| e.into_inner());
        plik.write_all(&bufor).map_err(blad_pol_io)?;
        plik.flush().map_err(blad_pol_io)
    }

    fn recv_bytes(&self, maks: Option<usize>) -> Result<Vec<u8>, BladPol> {
        use std::sync::atomic::Ordering;
        if self.zamkniete.load(Ordering::SeqCst) {
            return Err(BladPol::Ose("handle is closed".to_owned()));
        }
        let mut plik = self.plik.lock().unwrap_or_else(|e| e.into_inner());
        let mut naglowek = [0u8; 4];
        plik.read_exact(&mut naglowek).map_err(blad_pol_io)?;
        let pierwszy = i32::from_be_bytes(naglowek);
        let rozmiar: u64 = if pierwszy == -1 {
            let mut osiem = [0u8; 8];
            plik.read_exact(&mut osiem).map_err(blad_pol_io)?;
            u64::from_be_bytes(osiem)
        } else if pierwszy < 0 {
            return Ok(Vec::new());
        } else {
            pierwszy as u64
        };
        if let Some(maksimum) = maks
            && rozmiar > maksimum as u64
        {
            return Err(BladPol::Ose("bad message length".to_owned()));
        }
        let mut wynik = vec![0u8; rozmiar as usize];
        if !wynik.is_empty() {
            plik.read_exact(&mut wynik).map_err(blad_pol_io)?;
        }
        Ok(wynik)
    }

    fn poll(&self, _timeout: f64) -> Result<bool, BladPol> {
        Ok(true)
    }

    fn close(&self) -> Result<(), BladPol> {
        self.zamkniete.store(true, std::sync::atomic::Ordering::SeqCst);
        Ok(())
    }
}

impl KanalZaleznosci for NadzorcaZaleznosci {
    fn losowe_bajty(&self, n: usize) -> Result<Vec<u8>, Blad> {
        let mut bajty = vec![0u8; n];
        if n > 0 {
            getrandom::getrandom(&mut bajty)
                .map_err(|e| Blad::bez_sciezki(io::Error::other(e.to_string())))?;
        }
        Ok(bajty)
    }

    fn nowy_sluchacz(&self, _adres: &str, _rodzina: &str) -> Result<Box<dyn Sluchacz>, Blad> {
        Err(Blad::komunikat(
            Rodzaj::System,
            "słuchacz kanału nadzorcy nie jest potrzebny w tym skrypcie",
        ))
    }

    fn polacz_kanal(
        &self,
        adres: &str,
        rodzina: &str,
        limit: f64,
        przerwanie: &dyn Przerwanie,
    ) -> Result<Box<dyn Polaczenie>, BladPol> {
        #[cfg(unix)]
        {
            use std::os::unix::net::UnixStream;
            if rodzina == "AF_PIPE" {
                return Err(BladPol::Ose("AF_PIPE jest tylko na Windows".to_owned()));
            }
            let koniec = Instant::now() + Duration::from_secs_f64(limit.clamp(0.05, 1.0e9));
            loop {
                if przerwanie.sprawdz().is_err() {
                    return Err(BladPol::Inny("KeyboardInterrupt".to_owned()));
                }
                match UnixStream::connect(adres) {
                    Ok(gniazdo) => {
                        let czas = Duration::from_secs_f64(limit.max(0.05));
                        let _ = gniazdo.set_read_timeout(Some(czas));
                        let _ = gniazdo.set_write_timeout(Some(czas));
                        return Ok(Box::new(PolaczenieUnix {
                            gniazdo,
                            zamkniete: std::sync::atomic::AtomicBool::new(false),
                        }));
                    }
                    Err(e) => {
                        let kod = e.raw_os_error().unwrap_or(0);
                        if Instant::now() < koniec && matches!(kod, libc::ENOENT | libc::ECONNREFUSED) {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                        return Err(BladPol::Ose(e.to_string()));
                    }
                }
            }
        }
        #[cfg(windows)]
        {
            let _ = rodzina;
            let koniec = Instant::now() + Duration::from_secs_f64(limit.clamp(0.05, 1.0e9));
            loop {
                if przerwanie.sprawdz().is_err() {
                    return Err(BladPol::Inny("KeyboardInterrupt".to_owned()));
                }
                match fs::OpenOptions::new().read(true).write(true).open(adres) {
                    Ok(plik) => {
                        return Ok(Box::new(PolaczeniePlik {
                            plik: Mutex::new(plik),
                            zamkniete: std::sync::atomic::AtomicBool::new(false),
                        }));
                    }
                    Err(e) => {
                        if Instant::now() < koniec {
                            std::thread::sleep(Duration::from_millis(50));
                            continue;
                        }
                        return Err(BladPol::Ose(e.to_string()));
                    }
                }
            }
        }
        #[cfg(not(any(unix, windows)))]
        {
            let _ = (adres, rodzina, limit, przerwanie);
            Err(BladPol::Ose("kanał nadzorcy nieobsługiwany".to_owned()))
        }
    }
}

// ---------------------------------------------------------------- wejście

fn komputer_polecenie(u: &Uklad, argv: &[String]) -> Wynik<i32> {
    let wynik = jarvo_argumenty::delegowane::parsuj_komputer(argv).map_err(BladSkryptu::z_blad)?;
    match wynik {
        WynikParsowania::SystemExit(kod) => Ok(kod.unwrap_or(2)),
        WynikParsowania::Ok { argumenty, reszta } => {
            if !reszta.is_empty() {
                return Ok(2);
            }
            let Some(argumenty) = argumenty.jako_any().downcast_ref::<jarvo_argumenty::Argumenty>() else {
                return Err(BladSkryptu::wyjatek(
                    "RuntimeError",
                    "parser komputera zwrócił nieznany typ argumentów",
                ));
            };
            jarvo_rdzen::komputer::polecenie(u, &argumenty.pola, &ZaleznosciKomputera)
                .map_err(BladSkryptu::z_blad)
        }
    }
}

fn komputer_on(strona_testowa: &Path) -> Wynik<i32> {
    let u = sciezki::uklad(&Proces).map_err(BladSkryptu::z_blad)?;
    let argv = vec![
        "on".to_owned(),
        "--w-tle".to_owned(),
        "--strona-testowa".to_owned(),
        system::pathlib(strona_testowa.as_os_str())
            .to_string_lossy()
            .into_owned(),
    ];
    komputer_polecenie(&u, &argv)
}

fn komputer_off() -> Wynik<i32> {
    let u = sciezki::uklad(&Proces).map_err(BladSkryptu::z_blad)?;
    komputer_polecenie(&u, &["off".to_owned()])
}

fn glowny(argv: &[String]) -> Wynik<i32> {
    let root = match std::env::var_os("JARVO_ROOT") {
        Some(v) if !v.is_empty() => PathBuf::from(v),
        _ => {
            wypisz_stderr("Ustaw JARVO_ROOT na korzeń próby (instalacja natywna albo katalog próbny).");
            return Ok(2);
        }
    };
    let uruchom = argv.iter().any(|a| a == "--uruchom");
    if uruchom {
        let repo = katalog_kodu();
        let strona = repo.join("komputer").join("strona_testowa");
        let kod_on = komputer_on(&strona)?;
        if kod_on != 0 {
            return Ok(kod_on);
        }
    }
    let wynik = przebieg(&root);
    if uruchom {
        let off = komputer_off();
        match off {
            Err(e) => Err(e),
            Ok(_) => wynik,
        }
    } else {
        wynik
    }
}

/// Uruchamia `komputer_natywny_test.py` z argumentami bez nazwy programu.
pub fn uruchom(argv: &[String]) -> i32 {
    match glowny(argv) {
        Ok(kod) => kod,
        Err(blad) => wypisz_blad(blad),
    }
}
