//! Testy i zrzuty aplikacji w symulatorze iOS na GitHub Actions (runner macos-26).
//!
//! Logika modułu `jarvo skrypt ios_ci` bez Pythona: przygotowanie workflow w repo aplikacji,
//! wypchnięcie kodu na gałąź `jarvo/ci`, uruchomienie przebiegu i pobranie artefaktu, ocena zrzutów w formacie
//! warstw bramki oraz polecenie CLI. Token GitHub idzie do gita przez zmienne środowiska (`GIT_CONFIG_*`), nigdy
//! w argumentach polecenia. Czekanie i procesy są przerywalne sygnałem Pythona przez parametr `przerwanie`.

pub(crate) use jarvo_fundament::wspolne::host_z_adresu;
use jarvo_fundament::wspolne::{UstawieniaProxy, czas_unix, proxy_z_otoczenia};
use std::fs;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::Duration;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wartosc_cyfry};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{tekst_sciezki, zlacz_wiele};
use jarvo_fundament::system;
use jarvo_fundament::{proces, sen_z_przerwaniem, tekst};

/// Nazwa workflow w repo aplikacji.
pub const WORKFLOW: &str = "jarvo-ios.yml";
/// Gałąź repozytorium aplikacji, na którą idzie kod testowy.
pub(crate) const GALAZ: &str = "jarvo/ci";
/// Domyślny adres API GitHuba (`GITHUB_API` go nadpisuje).
pub const DOMYSLNY_API: &str = "https://api.github.com";
/// Limit czasu jednego wywołania `git` w `wypchnij` (jak `timeout=300` w oryginale).
pub(crate) const LIMIT_GITA: i64 = 300;
/// Komunikat braku tokenu (znak w znak jak w oryginale).
pub(crate) const KOMUNIKAT_TOKENU: &str = "brak GITHUB_TOKEN (token fine-grained właściciela do repozytorium aplikacji: Contents i Actions read/write) w .env profilu jarvo-mobile";
/// Opis modułu i treść pomocy CLI (dawny `__doc__`).
pub(crate) const OPIS: &str = concat!(
    "iPhone bez Maca: testy i zrzuty aplikacji w symulatorze iOS na GitHub Actions (runner macos-26).\n",
    "\n",
    "    jarvo skrypt ios_ci przygotuj <app>                                   # workflow .github/workflows/jarvo-ios.yml w repo aplikacji\n",
    "    jarvo skrypt ios_ci wypchnij <app> --repo wlasciciel/nazwa             # kod na gałąź jarvo/ci repozytorium właściciela\n",
    "    jarvo skrypt ios_ci uruchom <app> --repo wlasciciel/nazwa [--tryb expo-go|build] [--trasy / /wiecej] [--czekaj 45]\n",
    "    jarvo skrypt ios_ci wynik <app> --repo wlasciciel/nazwa --run <id>     # pobranie artefaktu z zakończonego przebiegu\n",
    "\n",
    "Wymaga `GITHUB_TOKEN` w .env profilu: token „fine-grained” właściciela tylko do repozytorium aplikacji, uprawnienia\n",
    "Contents: read and write (gałąź jarvo/ci), Actions: read and write. Token idzie do gita przez zmienne środowiska\n",
    "(GIT_CONFIG_*), nigdy w argumentach polecenia. Repo publiczne: minuty macOS za darmo; prywatne: płatne ponad limit.\n",
    "\n",
    "Wynik: `<app>/out/jakosc/ios/` (zrzuty jasny / ciemny / duża czcionka, logi) i `wynik.json` w formacie warstw bramki.\n",
    "Kod: 0 = OK, 1 = błędy w testach albo przebieg nieudany, 2 = złe wejście, 3 = brak tokenu.\n"
);

/// Błąd operacji iOS: brak tokenu, błąd GitHuba/gita, błąd rdzenia, przerwanie sygnałem albo błąd wywołania
/// zwrotnego Pythona (wiązanie podnosi zapamiętany wyjątek).
#[derive(Debug)]
pub enum BladIos {
    Token(String),
    Runtime(String),
    /// Przekroczenie limitu procesu `git`: wiązanie podnosi `subprocess.TimeoutExpired(cmd, timeout)`.
    Timeout {
        argv: Vec<String>,
        timeout: i64,
    },
    Rdzen(Blad),
    Przerwanie(io::Error),
    Python,
}

impl From<Blad> for BladIos {
    fn from(blad: Blad) -> Self {
        BladIos::Rdzen(blad)
    }
}

/// Odpowiedź API GitHuba: JSON albo surowe bajty archiwum.
#[derive(Debug, Clone, PartialEq)]
pub enum Odpowiedz {
    Json(Value),
    Bajty(Vec<u8>),
}

/// Wywołanie API GitHuba (`api`); wiązanie podstawia wywołanie Pythona z podmienioną funkcją `api`.
pub trait Api {
    fn wywolaj(
        &mut self,
        metoda: &str,
        sciezka: &str,
        dane: Option<&Value>,
        surowe: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Odpowiedz, BladIos>;
}

/// Domyślne API GitHuba przez HTTP.
#[derive(Debug)]
pub struct ApiWlasne<'a> {
    pub api_base: &'a str,
}

impl Api for ApiWlasne<'_> {
    fn wywolaj(
        &mut self,
        metoda: &str,
        sciezka: &str,
        dane: Option<&Value>,
        surowe: bool,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Odpowiedz, BladIos> {
        api_wlasne(self.api_base, metoda, sciezka, dane, surowe, przerwanie)
    }
}

/// Ścieżka szablonu workflow względem rzeczywistego pliku skryptu (`Path(__file__).resolve().parent.parent /
/// "templates" / "ci" / WORKFLOW`).
pub(crate) fn szablon_z_pliku(plik: &Path) -> PathBuf {
    let pelna = system::realpath(plik.as_os_str()).unwrap_or_else(|_| plik.to_path_buf());
    let pelna = system::pathlib(pelna.as_os_str());
    let katalog_skryptow = jarvo_fundament::sciezka::rodzic_pathlib(&pelna);
    let katalog_profilu = jarvo_fundament::sciezka::rodzic_pathlib(&katalog_skryptow);
    zlacz_wiele(&katalog_profilu, &["templates", "ci", WORKFLOW])
}

/// Ścieżka szablonu workflow w kodzie Jarva (`profiles/jarvo-mobile/templates/ci/jarvo-ios.yml`).
pub(crate) fn szablon_z_repo(repo: &Path) -> PathBuf {
    zlacz_wiele(repo, &["profiles", "jarvo-mobile", "templates", "ci", WORKFLOW])
}

/// Token GitHub z otoczenia (`os.environ.get("GITHUB_TOKEN", "").strip()`).
pub(crate) fn token() -> Result<String, BladIos> {
    let t = std::env::var_os("GITHUB_TOKEN")
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_default();
    token_z(&t)
}

/// Token z podanego tekstu: puste albo same odstępy to `BrakTokenu`.
pub(crate) fn token_z(t: &str) -> Result<String, BladIos> {
    let t = system::py_strip(t);
    if t.is_empty() {
        return Err(BladIos::Token(KOMUNIKAT_TOKENU.to_owned()));
    }
    Ok(t.to_owned())
}

enum BladHttp {
    Status(u16, Vec<u8>),
    Transport(String),
}

/// `host:port` jak `urllib.request._splitport`: port tylko z cyfr, inaczej całość to host.
pub(crate) fn host_bez_portu(host: &str) -> &str {
    if let Some((przed, po)) = host.rsplit_once(':')
        && !po.is_empty()
        && po.bytes().all(|b| b.is_ascii_digit())
    {
        return przed;
    }
    host
}

pub(crate) fn proxy_bypass(host: &str, no_proxy: Option<&str>) -> bool {
    let Some(no_proxy) = no_proxy else {
        return false;
    };
    if no_proxy == "*" {
        return true;
    }
    let host = host.to_lowercase();
    let hostonly = host_bez_portu(&host);
    for nazwa in no_proxy.split(',') {
        let nazwa = system::py_strip(nazwa);
        if nazwa.is_empty() {
            continue;
        }
        let nazwa = nazwa.trim_start_matches('.').to_lowercase();
        if hostonly == nazwa || host == nazwa {
            return true;
        }
        let z_kropka = format!(".{nazwa}");
        if hostonly.ends_with(&z_kropka) || host.ends_with(&z_kropka) {
            return true;
        }
    }
    false
}

fn proxy_dla_adresu(url: &str, ustawienia: &UstawieniaProxy) -> Option<String> {
    if let Some(host) = host_z_adresu(url)
        && proxy_bypass(host, ustawienia.no.as_deref())
    {
        return None;
    }
    let scheme = url.split_once(':').map_or("", |(s, _)| s).to_ascii_lowercase();
    let wlasny = match scheme.as_str() {
        "https" => ustawienia.https.as_ref(),
        "http" => ustawienia.http.as_ref(),
        _ => None,
    };
    wlasny.or(ustawienia.all.as_ref()).cloned()
}

pub(crate) fn opis_os_jak_python(e: &io::Error) -> String {
    if let Some(kod) = e.raw_os_error() {
        let opis = system::opis_bledu(kod);
        if cfg!(windows) {
            format!("[WinError {kod}] {opis}")
        } else {
            format!("[Errno {kod}] {opis}")
        }
    } else {
        e.to_string()
    }
}

fn szukaj_io<'a>(blad: &'a (dyn std::error::Error + 'static)) -> Option<&'a io::Error> {
    if let Some(io) = blad.downcast_ref::<io::Error>() {
        return Some(io);
    }
    let mut zrodlo = std::error::Error::source(blad);
    while let Some(s) = zrodlo {
        if let Some(io) = s.downcast_ref::<io::Error>() {
            return Some(io);
        }
        zrodlo = std::error::Error::source(s);
    }
    None
}

pub(crate) fn domyslny_kod_odmowy() -> i32 {
    #[cfg(unix)]
    {
        libc::ECONNREFUSED
    }
    #[cfg(windows)]
    {
        10061
    }
    #[cfg(not(any(unix, windows)))]
    {
        111
    }
}

fn os_error_z_tekstu(tekst: &str) -> Option<i32> {
    let start = tekst.find("os error ")? + "os error ".len();
    let reszta = &tekst[start..];
    let koniec = reszta.find(|c: char| !c.is_ascii_digit()).unwrap_or(reszta.len());
    if koniec == 0 {
        return None;
    }
    reszta[..koniec].parse().ok()
}

pub(crate) fn komunikat_io(e: &io::Error) -> String {
    match e.kind() {
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock => "timed out".to_owned(),
        _ => opis_os_jak_python(e),
    }
}

fn komunikat_transportu(t: &ureq::Transport) -> String {
    let zrodlo = szukaj_io(t);
    let rodzaj_io = zrodlo.map(io::Error::kind);
    let pelny = t.to_string();
    let diagnostyka = format!("{:?} {} {}", t.kind(), t.message().unwrap_or(""), pelny).to_lowercase();
    let odmowa = rodzaj_io == Some(io::ErrorKind::ConnectionRefused)
        || diagnostyka.contains("connection refused")
        || diagnostyka.contains("refused");
    if odmowa {
        let opis = zrodlo
            .filter(|e| e.raw_os_error().is_some())
            .map(opis_os_jak_python)
            .or_else(|| {
                let kod = os_error_z_tekstu(&pelny)?;
                Some(opis_os_jak_python(&io::Error::from_raw_os_error(kod)))
            })
            .unwrap_or_else(|| opis_os_jak_python(&io::Error::from_raw_os_error(domyslny_kod_odmowy())));
        return format!("<urlopen error {opis}>");
    }
    let limit = rodzaj_io == Some(io::ErrorKind::TimedOut)
        || rodzaj_io == Some(io::ErrorKind::WouldBlock)
        || diagnostyka.contains("timed out")
        || diagnostyka.contains("timeout");
    if limit {
        if format!("{:?}", t.kind()).contains("ConnectionFailed") {
            return "<urlopen error timed out>".to_owned();
        }
        return "timed out".to_owned();
    }
    if let Some(e) = zrodlo {
        return format!("<urlopen error {}>", opis_os_jak_python(e));
    }
    if let Some(kod) = os_error_z_tekstu(&pelny) {
        return format!(
            "<urlopen error {}>",
            opis_os_jak_python(&io::Error::from_raw_os_error(kod))
        );
    }
    if let Some(wiadomosc) = t.message().filter(|w| !w.is_empty()) {
        format!("<urlopen error {wiadomosc}>")
    } else {
        "<urlopen error>".to_owned()
    }
}

fn agent_http(url: &str) -> ureq::Agent {
    let mut budowniczy = ureq::AgentBuilder::new()
        .timeout_connect(Duration::from_secs(60))
        .timeout_read(Duration::from_secs(60))
        .timeout_write(Duration::from_secs(60));
    let ustawienia = proxy_z_otoczenia();
    if let Some(adres) = proxy_dla_adresu(url, &ustawienia) {
        let adres = if adres.contains("://") {
            adres
        } else {
            format!("http://{adres}")
        };
        if let Ok(proxy) = ureq::Proxy::new(&adres) {
            budowniczy = budowniczy.proxy(proxy);
        }
    }
    budowniczy.build()
}

fn zadanie_http(
    url: String,
    metoda: String,
    naglowki: Vec<(String, String)>,
    body: Option<Vec<u8>>,
) -> Result<Vec<u8>, BladHttp> {
    let agent = agent_http(&url);
    let mut req = agent.request(&metoda, &url);
    for (k, v) in &naglowki {
        req = req.set(k, v);
    }
    let odp = match body {
        Some(dane) => req.send_bytes(&dane),
        None => req.call(),
    };
    match odp {
        Ok(odp) => {
            let mut dane = Vec::new();
            odp.into_reader()
                .read_to_end(&mut dane)
                .map_err(|e| BladHttp::Transport(komunikat_io(&e)))?;
            Ok(dane)
        }
        Err(ureq::Error::Status(kod, odp)) => {
            let mut dane = Vec::new();
            odp.into_reader()
                .take(300)
                .read_to_end(&mut dane)
                .map_err(|e| BladHttp::Transport(komunikat_io(&e)))?;
            Err(BladHttp::Status(kod, dane))
        }
        Err(ureq::Error::Transport(e)) => Err(BladHttp::Transport(komunikat_transportu(&e))),
    }
}

fn pozycja_bledu(tekst: &str, wiersz: usize, kolumna: usize) -> usize {
    let poczatek_wiersza: usize = tekst
        .split_inclusive('\n')
        .take(wiersz.saturating_sub(1))
        .map(str::len)
        .sum::<usize>()
        .min(tekst.len());
    let mut bajt = (poczatek_wiersza + kolumna.saturating_sub(1)).min(tekst.len());
    while !tekst.is_char_boundary(bajt) {
        bajt -= 1;
    }
    tekst[..bajt].chars().count()
}

fn json_blad(tekst: &str, e: &serde_json::Error) -> Blad {
    let pelny = e.to_string();
    let komunikat = pelny
        .strip_suffix(&format!(" at line {} column {}", e.line(), e.column()))
        .unwrap_or(&pelny);
    Blad::Json {
        komunikat: komunikat.to_owned(),
        pozycja: pozycja_bledu(tekst, e.line(), e.column()),
        dokument: tekst.to_owned(),
    }
}

/// `api` z oryginału: żądanie do API GitHuba z tokenem, `RuntimeError` z treścią błędu HTTP.
pub(crate) fn api_wlasne(
    api_base: &str,
    metoda: &str,
    sciezka: &str,
    dane: Option<&Value>,
    surowe: bool,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Odpowiedz, BladIos> {
    let token = token()?;
    let url = format!("{api_base}{sciezka}");
    let mut naglowki = vec![
        ("Authorization".to_owned(), format!("Bearer {token}")),
        ("Accept".to_owned(), "application/vnd.github+json".to_owned()),
        ("X-GitHub-Api-Version".to_owned(), "2022-11-28".to_owned()),
        ("User-Agent".to_owned(), "jarvo-mobile".to_owned()),
    ];
    let body = match dane {
        Some(dane) => {
            naglowki.push((
                "Content-Type".to_owned(),
                "application/x-www-form-urlencoded".to_owned(),
            ));
            Some(dumps(dane, true, false, None).into_bytes())
        }
        None => None,
    };
    przerwanie().map_err(BladIos::Przerwanie)?;
    let (tx, rx) = mpsc::channel();
    let metoda_tekst = metoda.to_owned();
    let sciezka_tekst = sciezka.to_owned();
    std::thread::spawn(move || {
        let _ = tx.send(zadanie_http(url, metoda_tekst, naglowki, body));
    });
    let wynik = loop {
        przerwanie().map_err(BladIos::Przerwanie)?;
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(wynik) => break wynik,
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => break Err(BladHttp::Transport("połączenie przerwane".to_owned())),
        }
    };
    match wynik {
        Ok(dane) => {
            if surowe {
                return Ok(Odpowiedz::Bajty(dane));
            }
            if dane.is_empty() {
                return Ok(Odpowiedz::Json(Value::Object(Map::new())));
            }
            let tekst = std::str::from_utf8(&dane).map_err(|e| BladIos::Rdzen(Blad::utf8(&dane, e)))?;
            let tekst = przenosne::nowe_linie(tekst);
            let wartosc: Value =
                jarvo_fundament::json::loads(&tekst).map_err(|e| BladIos::Rdzen(json_blad(&tekst, &e)))?;
            Ok(Odpowiedz::Json(wartosc))
        }
        Err(BladHttp::Status(kod, dane)) => {
            let tekst = String::from_utf8_lossy(&dane);
            Err(BladIos::Runtime(format!(
                "GitHub {metoda} {sciezka_tekst}: HTTP {kod} {tekst}"
            )))
        }
        Err(BladHttp::Transport(tekst)) => Err(BladIos::Rdzen(Blad::komunikat(Rodzaj::System, tekst))),
    }
}

fn base64_koduj(dane: &[u8]) -> String {
    const ZNAKI: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut wynik = String::with_capacity(dane.len().div_ceil(3) * 4);
    for porcja in dane.chunks(3) {
        let b0 = u32::from(porcja[0]);
        let b1 = u32::from(*porcja.get(1).unwrap_or(&0));
        let b2 = u32::from(*porcja.get(2).unwrap_or(&0));
        let n = (b0 << 16) | (b1 << 8) | b2;
        wynik.push(ZNAKI[((n >> 18) & 63) as usize] as char);
        wynik.push(ZNAKI[((n >> 12) & 63) as usize] as char);
        wynik.push(if porcja.len() > 1 {
            ZNAKI[((n >> 6) & 63) as usize] as char
        } else {
            '='
        });
        wynik.push(if porcja.len() > 2 {
            ZNAKI[(n & 63) as usize] as char
        } else {
            '='
        });
    }
    wynik
}

fn skopiuj_z_metadanymi(
    zrodlo: &Path,
    cel: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladIos> {
    przerwanie().map_err(BladIos::Przerwanie)?;
    if zrodlo.exists()
        && cel.exists()
        && let (Ok(a), Ok(b)) = (fs::canonicalize(zrodlo), fs::canonicalize(cel))
        && a == b
    {
        return Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::System,
            format!(
                "{} and {} are the same file",
                system::repr_napisu(&tekst_sciezki(zrodlo)),
                system::repr_napisu(&tekst_sciezki(cel))
            ),
        )));
    }
    let mut wejscie = fs::File::open(zrodlo).map_err(|e| BladIos::Rdzen(Blad::systemu(e, zrodlo)))?;
    let meta = wejscie
        .metadata()
        .map_err(|e| BladIos::Rdzen(Blad::systemu(e, zrodlo)))?;
    let mut wyjscie = fs::File::create(cel).map_err(|e| BladIos::Rdzen(Blad::systemu(e, cel)))?;
    let mut bufor = [0u8; 64 * 1024];
    loop {
        przerwanie().map_err(BladIos::Przerwanie)?;
        let n = wejscie
            .read(&mut bufor)
            .map_err(|e| BladIos::Rdzen(Blad::systemu(e, zrodlo)))?;
        if n == 0 {
            break;
        }
        wyjscie
            .write_all(&bufor[..n])
            .map_err(|e| BladIos::Rdzen(Blad::systemu(e, cel)))?;
    }
    wyjscie
        .set_permissions(meta.permissions())
        .map_err(|e| BladIos::Rdzen(Blad::systemu(e, cel)))?;
    if let (Ok(dostep), Ok(modyfikacja)) = (meta.accessed(), meta.modified()) {
        let czasy = fs::FileTimes::new().set_accessed(dostep).set_modified(modyfikacja);
        wyjscie
            .set_times(czasy)
            .map_err(|e| BladIos::Rdzen(Blad::systemu(e, cel)))?;
    }
    Ok(())
}

/// `.github/workflows/jarvo-ios.yml` w repo aplikacji z szablonu (`shutil.copy2`).
pub(crate) fn przygotuj(
    app: &Path,
    szablon: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<PathBuf, BladIos> {
    let cel = zlacz_wiele(app, &[".github", "workflows", WORKFLOW]);
    let rodzic = jarvo_fundament::sciezka::rodzic_pathlib(&cel);
    fs::create_dir_all(&rodzic).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &rodzic)))?;
    skopiuj_z_metadanymi(szablon, &cel, przerwanie)?;
    Ok(cel)
}

#[derive(Debug)]
struct WynikGita {
    returncode: i32,
    stdout: String,
    stderr: String,
}

fn git_z_limitem(
    program: &str,
    app: &Path,
    env: &[(&str, String)],
    args: &[&str],
    limit: Duration,
    timeout_s: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikGita, BladIos> {
    let mut cmd = Command::new(program);
    cmd.args(args).current_dir(app);
    for (klucz, wartosc) in env {
        cmd.env(klucz, wartosc);
    }
    let wynik = proces::wynik::<io::Error>(&mut cmd, limit, false, None, przerwanie, &mut proces::spij);
    let argv: Vec<String> = std::iter::once(program.to_owned())
        .chain(args.iter().map(|a| (*a).to_owned()))
        .collect();
    match wynik {
        Ok(Ok(Some(out))) => Ok(z_wyniku_gita(out)),
        Ok(Ok(None)) => Err(BladIos::Timeout {
            argv,
            timeout: timeout_s,
        }),
        Ok(Err(e)) => Err(BladIos::Rdzen(Blad::systemu(e, Path::new(program)))),
        Err(e) => Err(BladIos::Przerwanie(e)),
    }
}

fn git(
    app: &Path,
    env: &[(&str, String)],
    args: &[&str],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikGita, BladIos> {
    git_z_limitem(
        "git",
        app,
        env,
        args,
        Duration::from_secs(LIMIT_GITA.unsigned_abs()),
        LIMIT_GITA,
        przerwanie,
    )
}

fn z_wyniku_gita(out: Output) -> WynikGita {
    WynikGita {
        returncode: proces::kod(out.status),
        stdout: proces::tekst(&out.stdout),
        stderr: proces::tekst(&out.stderr),
    }
}

fn git_udany(r: &WynikGita, co: &str) -> Result<(), BladIos> {
    if r.returncode == 0 {
        return Ok(());
    }
    let stderr = system::py_strip(&r.stderr);
    let znaki: Vec<char> = stderr.chars().collect();
    let start = znaki.len().saturating_sub(400);
    let koncowka: String = znaki[start..].iter().collect();
    Err(BladIos::Runtime(format!("git {co}: {koncowka}")))
}

/// Commit bieżącego stanu, gdy jest co zatwierdzić. Nieudany krok to błąd: CI ruszyłoby na starym kodzie.
fn zatwierdz(
    app: &Path,
    env: &[(&str, String)],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), BladIos> {
    if !app.join(".git").exists() {
        git_udany(&git(app, env, &["init", "-q"], przerwanie)?, "init")?;
    }
    git_udany(&git(app, env, &["add", "-A"], przerwanie)?, "add")?;
    let r = git(app, env, &["diff", "--cached", "--quiet"], przerwanie)?;
    if r.returncode != 1 {
        // 0: nic do zatwierdzenia, reszta to błąd
        return git_udany(&r, "diff");
    }
    let r = git(
        app,
        env,
        &[
            "-c",
            "user.name=Jarvo",
            "-c",
            "user.email=jarvo@localhost",
            "commit",
            "-q",
            "-m",
            "jarvo: stan do testów iOS",
        ],
        przerwanie,
    )?;
    git_udany(&r, "commit")
}

/// Commit bieżącego stanu i wypchnięcie na gałąź `jarvo/ci` (nie main właściciela).
pub(crate) fn wypchnij(app: &Path, repo: &str, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<String, BladIos> {
    let token = token()?;
    let basic = base64_koduj(format!("x-access-token:{token}").as_bytes());
    let env = [
        ("GIT_CONFIG_COUNT", "1".to_owned()),
        ("GIT_CONFIG_KEY_0", "http.https://github.com/.extraheader".to_owned()),
        ("GIT_CONFIG_VALUE_0", format!("AUTHORIZATION: basic {basic}")),
        ("GIT_TERMINAL_PROMPT", "0".to_owned()),
    ];
    zatwierdz(app, &env, przerwanie)?;
    let url = format!("https://github.com/{repo}.git");
    let refspec = format!("HEAD:refs/heads/{GALAZ}");
    git_udany(
        &git(app, &env, &["push", "--force", &url, &refspec], przerwanie)?,
        "push",
    )?;
    let r = git(app, &env, &["rev-parse", "HEAD"], przerwanie)?;
    Ok(system::py_strip(&r.stdout).to_owned())
}

fn cywil_z_dni(dni: i64) -> (i64, u32, u32) {
    let z = dni + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 } / 146_097;
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let rok = yoe + era * 400;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let dzien = doy - (153 * mp + 2) / 5 + 1;
    let miesiac = mp + if mp < 10 { 3 } else { -9 };
    let rok = rok + i64::from(miesiac <= 2);
    (rok, miesiac as u32, dzien as u32)
}

fn format_utc(sekundy: i64) -> String {
    let dni = sekundy.div_euclid(86_400);
    let reszta = sekundy.rem_euclid(86_400);
    let (rok, miesiac, dzien) = cywil_z_dni(dni);
    let godzina = reszta / 3600;
    let minuta = (reszta % 3600) / 60;
    let sekunda = reszta % 60;
    format!("{rok:04}-{miesiac:02}-{dzien:02}T{godzina:02}:{minuta:02}:{sekunda:02}Z")
}

fn sen(sekundy: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladIos> {
    sen_z_przerwaniem(sekundy, przerwanie).map_err(|blad| match blad {
        Blad::System { zrodlo, .. } => BladIos::Przerwanie(zrodlo),
        inne => BladIos::Rdzen(inne),
    })
}

fn element(v: &Value, klucz: &str) -> Result<Value, BladIos> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .cloned()
            .ok_or_else(|| BladIos::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, klucz))),
        Value::Array(_) => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str",
        ))),
        Value::String(_) => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "string indices must be integers, not 'str'",
        ))),
        inne => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

fn get_get(v: &Value, klucz: &str) -> Result<Value, BladIos> {
    match v {
        Value::Object(mapa) => Ok(mapa.get(klucz).cloned().unwrap_or(Value::Null)),
        inne => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
        ))),
    }
}

fn wartosc_odp(odp: &Odpowiedz) -> Result<Value, BladIos> {
    match odp {
        Odpowiedz::Json(v) => Ok(v.clone()),
        Odpowiedz::Bajty(_) => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "'bytes' object has no attribute 'get'",
        ))),
    }
}

fn get_odpowiedz(odp: &Odpowiedz, klucz: &str, domyslny: Value) -> Result<Value, BladIos> {
    match odp {
        Odpowiedz::Json(v) => match v {
            Value::Object(mapa) => Ok(mapa.get(klucz).cloned().unwrap_or(domyslny)),
            inne => Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            ))),
        },
        Odpowiedz::Bajty(_) => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            "'bytes' object has no attribute 'get'",
        ))),
    }
}

fn parsuj_int(s: &str) -> Option<i64> {
    let s = system::py_strip(s);
    if s.is_empty() {
        return None;
    }
    let (znak, reszta) = match s.as_bytes()[0] {
        b'+' => (1i64, &s[1..]),
        b'-' => (-1i64, &s[1..]),
        _ => (1i64, s),
    };
    if reszta.is_empty() {
        return None;
    }
    let mut cyfry = String::new();
    let mut poprzednia_cyfra = false;
    for z in reszta.chars() {
        if z == '_' {
            if !poprzednia_cyfra {
                return None;
            }
            poprzednia_cyfra = false;
        } else {
            let n = wartosc_cyfry(z)?;
            cyfry.push(char::from_digit(n, 10)?);
            poprzednia_cyfra = true;
        }
    }
    if !poprzednia_cyfra {
        return None;
    }
    cyfry.parse::<i64>().ok().map(|v| v * znak)
}

fn int_python(v: &Value) -> Result<i64, BladIos> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                return Ok(i);
            }
            if let Some(u) = n.as_u64() {
                return i64::try_from(u).map_err(|_| {
                    BladIos::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "int too large to convert to C long",
                    ))
                });
            }
            if let Some(f) = n.as_f64() {
                if f.is_nan() {
                    return Err(BladIos::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float NaN to integer",
                    )));
                }
                if f.is_infinite() {
                    return Err(BladIos::Rdzen(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float infinity to integer",
                    )));
                }
                return Ok(f.trunc() as i64);
            }
            Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "int() argument must be a number",
            )))
        }
        Value::String(s) => parsuj_int(s).ok_or_else(|| {
            BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            ))
        }),
        inne => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        ))),
    }
}

fn pierwszy_element(v: &Value) -> Result<Value, BladIos> {
    match v {
        Value::Array(lista) => lista
            .first()
            .cloned()
            .ok_or_else(|| BladIos::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "list index out of range"))),
        Value::Object(mapa) => mapa
            .get("0")
            .cloned()
            .ok_or_else(|| BladIos::Rdzen(Blad::komunikat(Rodzaj::BrakKlucza, "0"))),
        inne => Err(BladIos::Rdzen(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        ))),
    }
}

/// Wysłanie workflow (`workflow_dispatch`) i zwrócenie numeru przebiegu.
pub(crate) fn uruchom(
    api: &mut dyn Api,
    repo: &str,
    tryb: &str,
    trasy: &[String],
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<i64, BladIos> {
    let od = format_utc((czas_unix() - 5.0).floor() as i64);
    let mut inputs = Map::new();
    inputs.insert("tryb".to_owned(), Value::String(tryb.to_owned()));
    inputs.insert("trasy".to_owned(), Value::String(trasy.join(" ")));
    let mut dane = Map::new();
    dane.insert("ref".to_owned(), Value::String(GALAZ.to_owned()));
    dane.insert("inputs".to_owned(), Value::Object(inputs));
    dane.insert("return_run_details".to_owned(), Value::Bool(true));
    let dane = Value::Object(dane);
    let odp = api.wywolaj(
        "POST",
        &format!("/repos/{repo}/actions/workflows/{WORKFLOW}/dispatches"),
        Some(&dane),
        false,
        przerwanie,
    )?;
    if let Odpowiedz::Json(Value::Object(mapa)) = &odp
        && let Some(v) = mapa.get("workflow_run_id")
        && prawdziwa(v)
    {
        return int_python(v);
    }
    for _ in 0..30 {
        sen(4.0, przerwanie)?;
        let sciezka = format!(
            "/repos/{repo}/actions/workflows/{WORKFLOW}/runs?event=workflow_dispatch&branch={GALAZ}&created=%3E%3D{od}&per_page=5"
        );
        let odp = api.wywolaj("GET", &sciezka, None, false, przerwanie)?;
        let runs = get_odpowiedz(&odp, "workflow_runs", Value::Array(Vec::new()))?;
        if prawdziwa(&runs) {
            let pierwszy = pierwszy_element(&runs)?;
            let id = element(&pierwszy, "id")?;
            return int_python(&id);
        }
    }
    Err(BladIos::Runtime("przebieg nie pojawił się w ciągu 2 minut".to_owned()))
}

/// Czekanie na zakończenie przebiegu (domyślnie co 20 s, limit w minutach).
pub(crate) fn czekaj(
    api: &mut dyn Api,
    repo: &str,
    run_id: i64,
    minuty: i64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladIos> {
    let koniec = czas_unix() + minuty as f64 * 60.0;
    while czas_unix() < koniec {
        let odp = api.wywolaj(
            "GET",
            &format!("/repos/{repo}/actions/runs/{run_id}"),
            None,
            false,
            przerwanie,
        )?;
        let run = wartosc_odp(&odp)?;
        let status = get_get(&run, "status")?;
        if status == Value::String("completed".to_owned()) {
            return Ok(run);
        }
        sen(20.0, przerwanie)?;
    }
    Err(BladIos::Runtime(format!(
        "przebieg {run_id} nie skończył się w {minuty} min (sprawdź kolejkę runnerów macOS)"
    )))
}

fn oczysc_nazwe_zipa(nazwa: &str) -> PathBuf {
    let mut wynik = PathBuf::new();
    for czesc in nazwa.split('/') {
        if czesc.is_empty() || czesc == "." || czesc == ".." {
            continue;
        }
        wynik.push(czesc);
    }
    wynik
}

fn blad_zip_archiwum(e: zip::result::ZipError) -> BladIos {
    let tekst = e.to_string();
    let maly = tekst.to_ascii_lowercase();
    let tekst = if maly.contains("eocd") || maly.contains("end of central") || maly.contains("not a zip") {
        "File is not a zip file".to_owned()
    } else {
        tekst
    };
    BladIos::Rdzen(Blad::komunikat(Rodzaj::BadZip, tekst))
}

fn blad_zip_wpisu(e: zip::result::ZipError) -> BladIos {
    BladIos::Rdzen(Blad::komunikat(Rodzaj::BadZip, e.to_string()))
}

fn blad_zip_odczytu(e: io::Error, nazwa: &str) -> BladIos {
    let tekst = e.to_string();
    let maly = tekst.to_ascii_lowercase();
    let tekst = if maly.contains("crc") || maly.contains("checksum") {
        format!("Bad CRC-32 for file {}", system::repr_napisu(nazwa))
    } else {
        tekst
    };
    BladIos::Rdzen(Blad::komunikat(Rodzaj::BadZip, tekst))
}

fn rozpakuj_zip(dane: &[u8], out: &Path, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<(), BladIos> {
    let mut archiwum = zip::ZipArchive::new(io::Cursor::new(dane)).map_err(blad_zip_archiwum)?;
    for i in 0..archiwum.len() {
        przerwanie().map_err(BladIos::Przerwanie)?;
        let mut wpis = archiwum.by_index(i).map_err(blad_zip_wpisu)?;
        let nazwa = wpis.name().map_err(blad_zip_wpisu)?.into_owned();
        let katalog = wpis.is_dir() || nazwa.ends_with('/');
        let wzgledna = oczysc_nazwe_zipa(&nazwa);
        if wzgledna.as_os_str().is_empty() {
            if katalog {
                continue;
            }
            return Err(BladIos::Rdzen(Blad::komunikat(Rodzaj::ZlaWartosc, "Empty filename.")));
        }
        let cel = out.join(&wzgledna);
        if katalog {
            fs::create_dir_all(&cel).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &cel)))?;
            continue;
        }
        if let Some(rodzic) = cel.parent() {
            fs::create_dir_all(rodzic).map_err(|e| BladIos::Rdzen(Blad::systemu(e, rodzic)))?;
        }
        let mut plik = fs::File::create(&cel).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &cel)))?;
        let mut bufor = [0u8; 64 * 1024];
        loop {
            przerwanie().map_err(BladIos::Przerwanie)?;
            let n = wpis.read(&mut bufor).map_err(|e| blad_zip_odczytu(e, &nazwa))?;
            if n == 0 {
                break;
            }
            plik.write_all(&bufor[..n])
                .map_err(|e| BladIos::Rdzen(Blad::systemu(e, &cel)))?;
        }
    }
    Ok(())
}

fn znajdz_artefakt(arts: &Value) -> Result<Option<Value>, BladIos> {
    let lista = match arts {
        Value::Array(lista) => lista,
        Value::Null => {
            return Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "'NoneType' object is not iterable",
            )));
        }
        Value::String(_) => {
            return Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                "string indices must be integers, not 'str'",
            )));
        }
        inne => {
            return Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    };
    for art in lista {
        let nazwa = element(art, "name")?;
        if nazwa == Value::String("jarvo-ios".to_owned()) {
            return Ok(Some(art.clone()));
        }
    }
    Ok(None)
}

fn wartosci_tekstowe(lista: &[String]) -> Value {
    Value::Array(lista.iter().map(|s| Value::String(s.clone())).collect())
}

fn wpis_wyniku(id: &str, status: &str, obserwacje: Value, dlaczego: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("id".to_owned(), Value::String(id.to_owned()));
    mapa.insert("warstwa".to_owned(), Value::String("ios".to_owned()));
    mapa.insert("status".to_owned(), Value::String(status.to_owned()));
    mapa.insert("obserwacje".to_owned(), obserwacje);
    mapa.insert("dlaczego".to_owned(), Value::String(dlaczego.to_owned()));
    Value::Object(mapa)
}

fn zapisz_wynik(cel: &Path, tresc: &str) -> Result<(), Blad> {
    #[cfg(windows)]
    let tresc = tresc.replace('\n', "\r\n");
    fs::write(cel, tresc.as_bytes()).map_err(|e| Blad::systemu(e, cel))
}

/// Ocena zrzutów z artefaktu i zapis `wynik.json` w formacie warstw bramki.
pub(crate) fn ocen_artefakt(out: &Path, run: &Value) -> Result<Value, BladIos> {
    let mut pliki: Vec<String> = Vec::new();
    if out.is_dir() {
        let wpisy = fs::read_dir(out).map_err(|e| BladIos::Rdzen(Blad::systemu(e, out)))?;
        for wpis in wpisy {
            let wpis = wpis.map_err(|e| BladIos::Rdzen(Blad::systemu(e, out)))?;
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa.ends_with(".png") {
                pliki.push(nazwa);
            }
        }
        pliki.sort();
    }
    let bledy_sciezka = out.join("bledy.txt");
    let bledy: Vec<String> = if bledy_sciezka.exists() {
        let dane = fs::read(&bledy_sciezka).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &bledy_sciezka)))?;
        let tresc = String::from_utf8_lossy(&dane);
        tekst::linie(&tresc).into_iter().map(str::to_owned).collect()
    } else {
        Vec::new()
    };
    let mut puste = Vec::new();
    for p in &pliki {
        let sciezka = out.join(p);
        let meta = fs::metadata(&sciezka).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &sciezka)))?;
        if meta.len() < 15_000 {
            puste.push(p.clone());
        }
    }
    let mut wyniki = Vec::new();
    for (wariant, opis) in [
        ("jasny", "start i trasy w trybie jasnym"),
        ("ciemny", "tryb ciemny"),
        ("duza-czcionka", "największa czcionka systemowa (Dynamic Type)"),
    ] {
        let z: Vec<String> = pliki
            .iter()
            .filter(|p| p.starts_with(&format!("{wariant}-")))
            .cloned()
            .collect();
        if z.is_empty() {
            wyniki.push(wpis_wyniku(
                wariant,
                "not_run",
                Value::Object(Map::new()),
                &format!("brak zrzutów: {opis}"),
            ));
            continue;
        }
        let pz: Vec<String> = z.iter().filter(|p| puste.contains(*p)).cloned().collect();
        let mut obserwacje = Map::new();
        obserwacje.insert("zrzuty".to_owned(), wartosci_tekstowe(&z));
        obserwacje.insert("puste".to_owned(), wartosci_tekstowe(&pz));
        let status = if pz.is_empty() { "ok" } else { "blad" };
        let dlaczego = if pz.is_empty() { "" } else { "pusty albo czarny ekran" };
        wyniki.push(wpis_wyniku(wariant, status, Value::Object(obserwacje), dlaczego));
    }
    if !bledy.is_empty() {
        let mut obserwacje = Map::new();
        let pierwsze: Vec<String> = bledy.iter().take(10).cloned().collect();
        obserwacje.insert("bledy".to_owned(), wartosci_tekstowe(&pierwsze));
        wyniki.push(wpis_wyniku(
            "logi",
            "blad",
            Value::Object(obserwacje),
            "awaria albo błąd JS w logach symulatora",
        ));
    }
    let conclusion = get_get(run, "conclusion")?;
    let conclusion_ok = match &conclusion {
        Value::Null => true,
        Value::String(s) if s == "success" => true,
        _ => false,
    };
    if !conclusion_ok {
        let mut obserwacje = Map::new();
        obserwacje.insert("url".to_owned(), get_get(run, "html_url")?);
        wyniki.push(wpis_wyniku(
            "przebieg",
            "blad",
            Value::Object(obserwacje),
            &format!("przebieg CI: {}", tekst_pythona(&conclusion)),
        ));
    }
    let ok = wyniki
        .iter()
        .filter(|w| w.get("status").and_then(Value::as_str) == Some("ok"))
        .count();
    let blad = wyniki
        .iter()
        .filter(|w| w.get("status").and_then(Value::as_str) == Some("blad"))
        .count();
    let mut raport = Map::new();
    raport.insert("run".to_owned(), get_get(run, "id")?);
    raport.insert("url".to_owned(), get_get(run, "html_url")?);
    raport.insert("wyniki".to_owned(), Value::Array(wyniki));
    raport.insert("zrzuty".to_owned(), wartosci_tekstowe(&pliki));
    raport.insert(
        "podsumowanie".to_owned(),
        Value::String(format!("iOS: {ok} ok, {blad} błędów, {} zrzutów", pliki.len())),
    );
    let raport = Value::Object(raport);
    let tresc = dumps(&raport, false, false, Some(2));
    zapisz_wynik(&out.join("wynik.json"), &tresc).map_err(BladIos::Rdzen)?;
    Ok(raport)
}

/// Pobranie artefaktu zakończonego przebiegu, rozpakowanie i ocena.
pub(crate) fn wynik(
    api: &mut dyn Api,
    app: &Path,
    repo: &str,
    run_id: i64,
    run: Option<Value>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, BladIos> {
    let run = match run {
        Some(v) if prawdziwa(&v) => v,
        _ => {
            let odp = api.wywolaj(
                "GET",
                &format!("/repos/{repo}/actions/runs/{run_id}"),
                None,
                false,
                przerwanie,
            )?;
            wartosc_odp(&odp)?
        }
    };
    let out = zlacz_wiele(app, &["out", "jakosc", "ios"]);
    if out.exists() {
        jarvo_logika_instalacji::pobieracz::usun_drzewo(&out, przerwanie).map_err(BladIos::Rdzen)?;
    }
    fs::create_dir_all(&out).map_err(|e| BladIos::Rdzen(Blad::systemu(e, &out)))?;
    let odp = api.wywolaj(
        "GET",
        &format!("/repos/{repo}/actions/runs/{run_id}/artifacts"),
        None,
        false,
        przerwanie,
    )?;
    let arts = get_odpowiedz(&odp, "artifacts", Value::Array(Vec::new()))?;
    if let Some(art) = znajdz_artefakt(&arts)?.filter(prawdziwa) {
        let id = element(&art, "id")?;
        let id_tekst = tekst_pythona(&id);
        let odp = api.wywolaj(
            "GET",
            &format!("/repos/{repo}/actions/artifacts/{id_tekst}/zip"),
            None,
            true,
            przerwanie,
        )?;
        let dane = match odp {
            Odpowiedz::Bajty(dane) => dane,
            Odpowiedz::Json(v) => {
                return Err(BladIos::Rdzen(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("a bytes-like object is required, not '{}'", typ_pythona(&v)),
                )));
            }
        };
        rozpakuj_zip(&dane, &out, przerwanie)?;
    }
    ocen_artefakt(&out, &run)
}

/// Polecenie CLI po sparsowaniu.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Polecenie {
    Przygotuj {
        app: String,
    },
    Wypchnij {
        app: String,
        repo: String,
    },
    Uruchom {
        app: String,
        repo: String,
        tryb: String,
        trasy: Vec<String>,
        czekaj: i64,
    },
    Wynik {
        app: String,
        repo: String,
        run: i64,
    },
}

/// Wynik parsowania argumentów: polecenie, pomoc albo błąd argparse (kod 2).
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum WynikParsowania {
    Polecenie(Polecenie),
    Pomoc(String),
    Blad(String),
}

pub(crate) fn linie_uzycia(poczatek: &str, opt: &[&str], pos: &[&str], indent: &str, szerokosc: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let indent_dl = indent.chars().count();
    let kontynuacja = " ".repeat(indent_dl.saturating_sub(1));
    let mut linia = poczatek.to_owned();
    let mut dlugosc = linia.chars().count();
    for czesc in opt {
        let dl = czesc.chars().count();
        if dlugosc + 1 + dl > szerokosc {
            linie.push(linia);
            linia = kontynuacja.clone();
            dlugosc = indent_dl.saturating_sub(1);
        }
        linia.push(' ');
        linia.push_str(czesc);
        dlugosc += 1 + dl;
    }
    linie.push(linia);
    let mut linia_pos = kontynuacja;
    let mut dlugosc_pos = indent_dl.saturating_sub(1);
    let mut cos_pos = false;
    for czesc in pos {
        let dl = czesc.chars().count();
        if dlugosc_pos + 1 + dl > szerokosc && cos_pos {
            linie.push(linia_pos);
            linia_pos = " ".repeat(indent_dl.saturating_sub(1));
            dlugosc_pos = indent_dl.saturating_sub(1);
        }
        linia_pos.push(' ');
        linia_pos.push_str(czesc);
        dlugosc_pos += 1 + dl;
        cos_pos = true;
    }
    if !pos.is_empty() {
        linie.push(linia_pos);
    }
    linie
}

pub(crate) fn usage(prog: &str, polecenie: Option<&str>, opt: &[&str], pos: &[&str]) -> String {
    let nazwa = match polecenie {
        Some(p) => format!("{prog} {p}"),
        None => prog.to_owned(),
    };
    let prefix = "usage: ";
    let mut czesci = vec![nazwa.as_str()];
    czesci.extend_from_slice(opt);
    czesci.extend_from_slice(pos);
    let pelny = format!("{prefix}{}", czesci.join(" "));
    if pelny.chars().count() <= 78 {
        return pelny;
    }
    let dl_prog = nazwa.chars().count();
    let indent = " ".repeat(prefix.len() + dl_prog + 1);
    let linie = if prefix.len() + dl_prog <= 58 {
        let mut linie = linie_uzycia(&format!("{prefix}{nazwa}"), opt, &[], &indent, 78);
        linie.extend(linie_uzycia(&indent, &[], pos, &indent, 78).into_iter().skip(1));
        linie
    } else {
        linie_uzycia(&format!("{prefix}{nazwa}"), opt, pos, &indent, 78)
    };
    linie.join("\n")
}

fn help_glowne(prog: &str) -> String {
    format!(
        "{}\n\n{OPIS}\npositional arguments:\n  {{przygotuj,wypchnij,uruchom,wynik}}\n\noptions:\n  -h, --help            show this help message and exit\n",
        usage(prog, None, &["[-h]"], &["{przygotuj,wypchnij,uruchom,wynik} ..."])
    )
}

fn help_polecenia(prog: &str, polecenie: &str) -> String {
    match polecenie {
        "przygotuj" => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help  show this help message and exit\n",
            usage(prog, Some("przygotuj"), &["[-h]"], &["app"])
        ),
        "wypchnij" => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help   show this help message and exit\n  --repo REPO\n",
            usage(prog, Some("wypchnij"), &["[-h]", "--repo REPO"], &["app"])
        ),
        "wynik" => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help   show this help message and exit\n  --repo REPO\n  --run RUN\n",
            usage(prog, Some("wynik"), &["[-h]", "--repo REPO", "--run RUN"], &["app"])
        ),
        _ => format!(
            "{}\n\npositional arguments:\n  app\n\noptions:\n  -h, --help            show this help message and exit\n  --repo REPO\n  --tryb {{expo-go,build}}\n  --trasy [TRASY ...]\n  --czekaj CZEKAJ\n",
            usage(
                prog,
                Some("uruchom"),
                &[
                    "[-h]",
                    "--repo REPO",
                    "[--tryb {expo-go,build}]",
                    "[--trasy [TRASY ...]]",
                    "[--czekaj CZEKAJ]",
                ],
                &["app"]
            )
        ),
    }
}

fn blad_glowny(prog: &str, komunikat: &str) -> WynikParsowania {
    WynikParsowania::Blad(format!(
        "{}\n{prog}: error: {komunikat}\n",
        usage(prog, None, &["[-h]"], &["{przygotuj,wypchnij,uruchom,wynik} ..."])
    ))
}

fn blad_polecenia(prog: &str, polecenie: &str, komunikat: &str) -> WynikParsowania {
    let opt: &[&str] = match polecenie {
        "przygotuj" => &["[-h]"],
        "wypchnij" => &["[-h]", "--repo REPO"],
        "wynik" => &["[-h]", "--repo REPO", "--run RUN"],
        _ => &[
            "[-h]",
            "--repo REPO",
            "[--tryb {expo-go,build}]",
            "[--trasy [TRASY ...]]",
            "[--czekaj CZEKAJ]",
        ],
    };
    WynikParsowania::Blad(format!(
        "{}\n{prog} {polecenie}: error: {komunikat}\n",
        usage(prog, Some(polecenie), opt, &["app"])
    ))
}

fn czy_wartosc_opcji(token: &str) -> bool {
    if !token.starts_with('-') || token == "-" {
        return true;
    }
    parsuj_int(token).is_some() || token.parse::<f64>().is_ok()
}

fn wartosc_opcji(reszta: &[String], i: &mut usize, nazwa: &str, w_tej: Option<String>) -> Result<String, String> {
    if let Some(w) = w_tej {
        return Ok(w);
    }
    if *i + 1 >= reszta.len() || !czy_wartosc_opcji(&reszta[*i + 1]) {
        return Err(format!("argument {nazwa}: expected one argument"));
    }
    *i += 1;
    Ok(reszta[*i].clone())
}

fn parsuj_polecenie(prog: &str, polecenie: &str, reszta: &[String]) -> WynikParsowania {
    let mut app: Option<String> = None;
    let mut repo: Option<String> = None;
    let mut tryb = "expo-go".to_owned();
    let mut trasy: Vec<String> = vec![
        "/".to_owned(),
        "/wiecej".to_owned(),
        "/kontakt".to_owned(),
        "/prywatnosc".to_owned(),
    ];
    let mut czekaj_min = 45i64;
    let mut run_id: Option<i64> = None;
    let mut extras: Vec<String> = Vec::new();
    let mut i = 0;
    let mut po_kresce = false;
    while i < reszta.len() {
        let arg = &reszta[i];
        if !po_kresce && arg == "--" {
            po_kresce = true;
            i += 1;
            continue;
        }
        if !po_kresce && (arg == "-h" || arg == "--help") {
            return WynikParsowania::Pomoc(help_polecenia(prog, polecenie));
        }
        if !po_kresce && arg.starts_with("--") && arg.len() > 2 {
            let (nazwa, w_tej) = match arg.split_once('=') {
                Some((n, w)) => (n, Some(w.to_owned())),
                None => (arg.as_str(), None),
            };
            match (polecenie, nazwa) {
                ("wypchnij" | "uruchom" | "wynik", "--repo") => match wartosc_opcji(reszta, &mut i, "--repo", w_tej) {
                    Ok(w) => repo = Some(w),
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                ("uruchom", "--tryb") => match wartosc_opcji(reszta, &mut i, "--tryb", w_tej) {
                    Ok(w) => {
                        if w != "expo-go" && w != "build" {
                            return blad_polecenia(
                                prog,
                                polecenie,
                                &format!(
                                    "argument --tryb: invalid choice: {} (choose from 'expo-go', 'build')",
                                    system::repr_napisu(&w)
                                ),
                            );
                        }
                        tryb = w;
                    }
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                ("uruchom", "--trasy") => {
                    if let Some(w) = w_tej {
                        trasy = vec![w];
                    } else {
                        let mut lista = Vec::new();
                        while i + 1 < reszta.len() {
                            let nast = &reszta[i + 1];
                            if nast == "--" || (nast.starts_with('-') && nast != "-") {
                                break;
                            }
                            lista.push(nast.clone());
                            i += 1;
                        }
                        trasy = lista;
                    }
                }
                ("uruchom", "--czekaj") => match wartosc_opcji(reszta, &mut i, "--czekaj", w_tej) {
                    Ok(w) => match parsuj_int(&w) {
                        Some(v) => czekaj_min = v,
                        None => {
                            return blad_polecenia(
                                prog,
                                polecenie,
                                &format!("argument --czekaj: invalid int value: {}", system::repr_napisu(&w)),
                            );
                        }
                    },
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                ("wynik", "--run") => match wartosc_opcji(reszta, &mut i, "--run", w_tej) {
                    Ok(w) => match parsuj_int(&w) {
                        Some(v) => run_id = Some(v),
                        None => {
                            return blad_polecenia(
                                prog,
                                polecenie,
                                &format!("argument --run: invalid int value: {}", system::repr_napisu(&w)),
                            );
                        }
                    },
                    Err(e) => return blad_polecenia(prog, polecenie, &e),
                },
                _ => extras.push(arg.clone()),
            }
        } else if !po_kresce && arg.starts_with('-') && arg != "-" {
            extras.push(arg.clone());
        } else if app.is_none() {
            app = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    if !extras.is_empty() {
        return blad_glowny(prog, &format!("unrecognized arguments: {}", extras.join(" ")));
    }
    let mut braki = Vec::new();
    if app.is_none() {
        braki.push("app");
    }
    if polecenie != "przygotuj" && repo.is_none() {
        braki.push("--repo");
    }
    if polecenie == "wynik" && run_id.is_none() {
        braki.push("--run");
    }
    if !braki.is_empty() {
        return blad_polecenia(
            prog,
            polecenie,
            &format!("the following arguments are required: {}", braki.join(", ")),
        );
    }
    let app = app.unwrap_or_default();
    let polecenie = match polecenie {
        "przygotuj" => Polecenie::Przygotuj { app },
        "wypchnij" => Polecenie::Wypchnij {
            app,
            repo: repo.unwrap_or_default(),
        },
        "uruchom" => Polecenie::Uruchom {
            app,
            repo: repo.unwrap_or_default(),
            tryb,
            trasy,
            czekaj: czekaj_min,
        },
        _ => Polecenie::Wynik {
            app,
            repo: repo.unwrap_or_default(),
            run: run_id.unwrap_or_default(),
        },
    };
    WynikParsowania::Polecenie(polecenie)
}

/// Parsowanie argumentów CLI jak `argparse` z oryginału.
pub(crate) fn parsuj(argv: &[String], prog: &str) -> WynikParsowania {
    let mut i = 0;
    while i < argv.len() {
        let arg = &argv[i];
        if arg == "-h" || arg == "--help" {
            return WynikParsowania::Pomoc(help_glowne(prog));
        }
        if arg == "--" {
            i += 1;
            break;
        }
        if arg.starts_with('-') && arg != "-" {
            i += 1;
            continue;
        }
        break;
    }
    let Some(cmd) = argv.get(i) else {
        return blad_glowny(prog, "the following arguments are required: cmd");
    };
    match cmd.as_str() {
        "przygotuj" | "wypchnij" | "uruchom" | "wynik" => parsuj_polecenie(prog, cmd, &argv[i + 1..]),
        _ => blad_glowny(
            prog,
            &format!(
                "argument cmd: invalid choice: {} (choose from 'przygotuj', 'wypchnij', 'uruchom', 'wynik')",
                system::repr_napisu(cmd)
            ),
        ),
    }
}

/// Jedna linia wyjścia `main`: tekst i czy idzie na błąd standardowy.
#[derive(Debug, PartialEq, Eq)]
pub struct Wypis {
    pub tekst: String,
    pub blad: bool,
}

/// Wynik `main`: kod z wyjściem, wyjście argparse (`SystemExit`) albo nieprzechwycony błąd z wyjściem.
#[derive(Debug)]
pub enum WynikMain {
    Kod { kod: i32, wyjscia: Vec<Wypis> },
    Wyjscie { kod: i32, tekst: String, blad: bool },
    Blad { wyjscia: Vec<Wypis>, blad: BladIos },
}

fn podsumowanie_i_kod(r: &Value) -> Result<(String, i32), BladIos> {
    let podsumowanie = element(r, "podsumowanie")?;
    let tekst = tekst_pythona(&podsumowanie);
    let wyniki = element(r, "wyniki")?;
    let lista = match &wyniki {
        Value::Array(lista) => lista,
        inne => {
            return Err(BladIos::Rdzen(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            )));
        }
    };
    let mut blad = false;
    for w in lista {
        let status = element(w, "status")?;
        if status == Value::String("blad".to_owned()) {
            blad = true;
        }
    }
    Ok((tekst, if blad { 1 } else { 0 }))
}

/// Główne wejście CLI: `main(argv=None)` z oryginału.
pub fn main(
    argv: &[String],
    prog: &str,
    szablon: &Path,
    api: &mut dyn Api,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikMain, BladIos> {
    let polecenie = match parsuj(argv, prog) {
        WynikParsowania::Polecenie(p) => p,
        WynikParsowania::Pomoc(tekst) => {
            return Ok(WynikMain::Wyjscie {
                kod: 0,
                tekst,
                blad: false,
            });
        }
        WynikParsowania::Blad(tekst) => {
            return Ok(WynikMain::Wyjscie {
                kod: 2,
                tekst,
                blad: true,
            });
        }
    };
    let app_tekst = match &polecenie {
        Polecenie::Przygotuj { app }
        | Polecenie::Wypchnij { app, .. }
        | Polecenie::Uruchom { app, .. }
        | Polecenie::Wynik { app, .. } => app.clone(),
    };
    let app = system::realpath(Path::new(&app_tekst).as_os_str())
        .map_err(|e| BladIos::Rdzen(Blad::systemu(e, Path::new(&app_tekst))))?;
    let mut wyjscia = Vec::new();
    let wynik: Result<i32, BladIos> = (|| match polecenie {
        Polecenie::Przygotuj { .. } => {
            let cel = przygotuj(&app, szablon, przerwanie)?;
            wyjscia.push(Wypis {
                tekst: tekst_sciezki(&cel),
                blad: false,
            });
            Ok(0)
        }
        Polecenie::Wypchnij { repo, .. } => {
            let sha = wypchnij(&app, &repo, przerwanie)?;
            wyjscia.push(Wypis {
                tekst: format!("✓ {repo}@{GALAZ}: {sha}"),
                blad: false,
            });
            Ok(0)
        }
        Polecenie::Uruchom {
            repo,
            tryb,
            trasy,
            czekaj: czekaj_min,
            ..
        } => {
            let run_id = uruchom(api, &repo, &tryb, &trasy, przerwanie)?;
            wyjscia.push(Wypis {
                tekst: format!("… przebieg {run_id} (https://github.com/{repo}/actions/runs/{run_id})"),
                blad: true,
            });
            let run = czekaj(api, &repo, run_id, czekaj_min, przerwanie)?;
            let r = wynik(api, &app, &repo, run_id, Some(run), przerwanie)?;
            let (podsumowanie, kod) = podsumowanie_i_kod(&r)?;
            wyjscia.push(Wypis {
                tekst: podsumowanie,
                blad: false,
            });
            Ok(kod)
        }
        Polecenie::Wynik { repo, run, .. } => {
            let r = wynik(api, &app, &repo, run, None, przerwanie)?;
            let (podsumowanie, kod) = podsumowanie_i_kod(&r)?;
            wyjscia.push(Wypis {
                tekst: podsumowanie,
                blad: false,
            });
            Ok(kod)
        }
    })();
    match wynik {
        Ok(kod) => Ok(WynikMain::Kod { kod, wyjscia }),
        Err(BladIos::Token(msg)) => {
            wyjscia.push(Wypis {
                tekst: format!("✗ {msg}"),
                blad: true,
            });
            Ok(WynikMain::Kod { kod: 3, wyjscia })
        }
        Err(BladIos::Runtime(msg)) => {
            wyjscia.push(Wypis {
                tekst: format!("✗ {msg}"),
                blad: true,
            });
            Ok(WynikMain::Kod { kod: 1, wyjscia })
        }
        Err(blad) => Ok(WynikMain::Blad { wyjscia, blad }),
    }
}

#[cfg(test)]
mod testy {
    use jarvo_fundament::wspolne::proxy_z_listy;
    use std::collections::VecDeque;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::testowe::Katalog;

    struct AtrapaApi {
        odpowiedzi: VecDeque<Result<Odpowiedz, BladIos>>,
        wywolania: Vec<(String, String, Option<Value>, bool)>,
    }

    impl AtrapaApi {
        fn nowa(odpowiedzi: Vec<Odpowiedz>) -> Self {
            AtrapaApi {
                odpowiedzi: odpowiedzi.into_iter().map(Ok).collect(),
                wywolania: Vec::new(),
            }
        }
    }

    impl Api for AtrapaApi {
        fn wywolaj(
            &mut self,
            metoda: &str,
            sciezka: &str,
            dane: Option<&Value>,
            surowe: bool,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Odpowiedz, BladIos> {
            self.wywolania
                .push((metoda.to_owned(), sciezka.to_owned(), dane.cloned(), surowe));
            self.odpowiedzi
                .pop_front()
                .unwrap_or_else(|| Err(BladIos::Runtime("brak odpowiedzi atrapy".to_owned())))
        }
    }

    fn bez_przerwania() -> impl FnMut() -> io::Result<()> {
        || Ok(())
    }

    fn przerwanie_po(ile: usize) -> impl FnMut() -> io::Result<()> {
        let mut licznik = 0;
        move || {
            licznik += 1;
            if licznik > ile {
                Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C"))
            } else {
                Ok(())
            }
        }
    }

    #[test]
    fn nieudany_commit_nie_puszcza_starego_kodu() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        fs::create_dir_all(&app).unwrap();
        let mut bez = bez_przerwania();
        let glowa =
            |bez: &mut dyn FnMut() -> io::Result<()>| git(&app, &[], &["rev-parse", "HEAD"], bez).unwrap().stdout;
        fs::write(app.join("a.js"), "1").unwrap();
        zatwierdz(&app, &[], &mut bez).unwrap();
        let pierwszy = glowa(&mut bez);
        zatwierdz(&app, &[], &mut bez).expect("bez zmian nie ma czego zatwierdzać i to nie błąd");
        assert_eq!(glowa(&mut bez), pierwszy);

        fs::write(app.join("a.js"), "2").unwrap();
        // inny git trzyma indeks: `git add` pada
        fs::write(app.join(".git/index.lock"), "").unwrap();
        let blad = zatwierdz(&app, &[], &mut bez).unwrap_err();
        assert!(
            matches!(&blad, BladIos::Runtime(m) if m.contains("git add") && m.contains("index.lock")),
            "{blad:?}"
        );
        fs::remove_file(app.join(".git/index.lock")).unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let hak = app.join(".git/hooks/pre-commit");
            fs::create_dir_all(hak.parent().unwrap()).unwrap();
            fs::write(&hak, "#!/bin/sh\necho 'lint: błąd' >&2\nexit 1\n").unwrap();
            fs::set_permissions(&hak, fs::Permissions::from_mode(0o755)).unwrap();
            let blad = zatwierdz(&app, &[], &mut bez).unwrap_err();
            assert!(
                matches!(&blad, BladIos::Runtime(m) if m.contains("git commit") && m.contains("lint")),
                "{blad:?}"
            );
            fs::remove_file(&hak).unwrap();
        }
        zatwierdz(&app, &[], &mut bez).unwrap();
        assert_ne!(glowa(&mut bez), pierwszy);
    }

    #[test]
    fn przygotuj_brak_szablonu_i_przerwanie() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        let brak = t.sciezka().join("brak.yml");
        let blad = przygotuj(&app, &brak, &mut bez_przerwania()).unwrap_err();
        assert!(matches!(blad, BladIos::Rdzen(Blad::System { .. })));
        assert!(!app.join(".github/workflows/jarvo-ios.yml").exists());

        let szablon = t.sciezka().join("szablon.yml");
        fs::write(&szablon, b"macos-26\n").unwrap();
        let mut przerwij = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        let blad = przygotuj(&app, &szablon, &mut przerwij).unwrap_err();
        assert!(matches!(blad, BladIos::Przerwanie(_)));
    }

    #[test]
    fn ocen_artefakt_logi_przebieg_i_brak_katalogu() {
        let t = Katalog::nowy();
        let out = t.sciezka().join("ios");
        fs::create_dir_all(&out).unwrap();
        fs::write(out.join("jasny-start.png"), vec![0u8; 20_000]).unwrap();
        fs::write(out.join("ciemny-start.png"), vec![0u8; 10]).unwrap();
        fs::write(out.join("bledy.txt"), b"blad 1\r\nblad 2\n").unwrap();
        let run = json!({"id": 5, "conclusion": "failure", "html_url": "https://example.test/run/5"});
        let raport = ocen_artefakt(&out, &run).unwrap();
        let wyniki = raport["wyniki"].as_array().unwrap();
        let statusy: Vec<(&str, &str)> = wyniki
            .iter()
            .map(|w| (w["id"].as_str().unwrap(), w["status"].as_str().unwrap()))
            .collect();
        assert_eq!(
            statusy,
            vec![
                ("jasny", "ok"),
                ("ciemny", "blad"),
                ("duza-czcionka", "not_run"),
                ("logi", "blad"),
                ("przebieg", "blad"),
            ]
        );
        assert_eq!(raport["podsumowanie"], "iOS: 1 ok, 3 błędów, 2 zrzutów");
        let tresc = fs::read_to_string(out.join("wynik.json")).unwrap();
        let odczyt: Value = jarvo_fundament::json::loads(&tresc).unwrap();
        assert_eq!(odczyt, raport);
        let pozycje =
            ["\"run\"", "\"url\"", "\"wyniki\"", "\"zrzuty\"", "\"podsumowanie\""].map(|k| tresc.find(k).unwrap());
        assert!(pozycje.windows(2).all(|p| p[0] < p[1]));

        let pusty = t.sciezka().join("pusty");
        let blad = ocen_artefakt(&pusty, &json!({"conclusion": "success"})).unwrap_err();
        assert!(matches!(blad, BladIos::Rdzen(Blad::System { .. })));
        fs::create_dir_all(&pusty).unwrap();
        let raport = ocen_artefakt(&pusty, &json!({"conclusion": "success"})).unwrap();
        assert_eq!(raport["podsumowanie"], "iOS: 0 ok, 0 błędów, 0 zrzutów");
        assert!(pusty.join("wynik.json").exists());
    }

    #[test]
    fn uruchom_payload_i_przerwanie_starszego_api() {
        let mut api = AtrapaApi::nowa(vec![Odpowiedz::Json(json!({"workflow_run_id": 77}))]);
        let id = uruchom(
            &mut api,
            "o/r",
            "build",
            &["/".to_owned(), "/x".to_owned()],
            &mut bez_przerwania(),
        )
        .unwrap();
        assert_eq!(id, 77);
        let (metoda, sciezka, dane, surowe) = &api.wywolania[0];
        assert_eq!(metoda, "POST");
        assert_eq!(sciezka, "/repos/o/r/actions/workflows/jarvo-ios.yml/dispatches");
        assert!(!surowe);
        let dane = dane.as_ref().unwrap();
        assert_eq!(
            dumps(dane, true, false, None),
            r#"{"ref": "jarvo/ci", "inputs": {"tryb": "build", "trasy": "/ /x"}, "return_run_details": true}"#
        );

        let mut api = AtrapaApi::nowa(vec![Odpowiedz::Json(json!({}))]);
        let mut przerwij = przerwanie_po(0);
        let blad = uruchom(&mut api, "o/r", "expo-go", &["/".to_owned()], &mut przerwij).unwrap_err();
        assert!(matches!(blad, BladIos::Przerwanie(_)));
        assert_eq!(api.wywolania.len(), 1);
    }

    #[test]
    fn czekaj_limit_i_przerwanie() {
        let mut api = AtrapaApi::nowa(vec![]);
        let blad = czekaj(&mut api, "o/r", 12, 0, &mut bez_przerwania()).unwrap_err();
        assert!(
            matches!(blad, BladIos::Runtime(msg) if msg == "przebieg 12 nie skończył się w 0 min (sprawdź kolejkę runnerów macOS)")
        );
        assert!(api.wywolania.is_empty());

        let mut api = AtrapaApi::nowa(vec![Odpowiedz::Json(json!({"status": "queued"}))]);
        let mut przerwij = przerwanie_po(1);
        let blad = czekaj(&mut api, "o/r", 12, 1, &mut przerwij).unwrap_err();
        assert!(matches!(blad, BladIos::Przerwanie(_)));
    }

    #[test]
    fn wynik_zip_z_oczyszczeniem_sciezek_i_zly_zip() {
        let t = Katalog::nowy();
        let app = t.sciezka().join("app");
        let mut zip_dane = Vec::new();
        {
            let kursor = io::Cursor::new(&mut zip_dane);
            let mut pisarz = zip::ZipWriter::new(kursor);
            let opcje = zip::write::SimpleFileOptions::default();
            pisarz.start_file("../jasny-start.png", opcje).unwrap();
            pisarz.write_all(&vec![b'x'; 20_000]).unwrap();
            pisarz.finish().unwrap();
        }
        let mut api = AtrapaApi::nowa(vec![
            Odpowiedz::Json(json!({"artifacts": [{"name": "inny", "id": 1}, {"name": "jarvo-ios", "id": 9}]})),
            Odpowiedz::Bajty(zip_dane),
        ]);
        let raport = wynik(
            &mut api,
            &app,
            "o/r",
            5,
            Some(json!({"id": 5, "conclusion": "success"})),
            &mut bez_przerwania(),
        )
        .unwrap();
        assert_eq!(raport["podsumowanie"], "iOS: 1 ok, 0 błędów, 1 zrzutów");
        assert!(app.join("out/jakosc/ios/jasny-start.png").exists());
        assert_eq!(api.wywolania[1].2, None);
        assert!(api.wywolania[1].3);

        let mut api = AtrapaApi::nowa(vec![
            Odpowiedz::Json(json!({"artifacts": [{"name": "jarvo-ios", "id": 9}]})),
            Odpowiedz::Bajty(b"nie zip".to_vec()),
        ]);
        let blad = wynik(
            &mut api,
            &app,
            "o/r",
            5,
            Some(json!({"id": 5, "conclusion": "success"})),
            &mut bez_przerwania(),
        )
        .unwrap_err();
        match blad {
            BladIos::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BadZip,
                tekst,
            }) => assert_eq!(tekst, "File is not a zip file"),
            inne => panic!("oczekiwano BadZip, było {inne:?}"),
        }
    }

    #[cfg(unix)]
    #[test]
    fn ocen_artefakt_zachowuje_prawa_wyniku_przy_nadpisaniu() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let out = t.sciezka().join("ios");
        fs::create_dir_all(&out).unwrap();
        let cel = out.join("wynik.json");
        fs::write(&cel, b"stare").unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o640)).unwrap();
        let raport = ocen_artefakt(&out, &json!({"conclusion": "success"})).unwrap();
        assert_eq!(raport["podsumowanie"], "iOS: 0 ok, 0 błędów, 0 zrzutów");
        assert_eq!(fs::metadata(&cel).unwrap().permissions().mode() & 0o777, 0o640);
    }

    #[cfg(unix)]
    #[test]
    fn ocen_artefakt_pisze_wynik_przez_dowiazanie() {
        use std::os::unix::fs::symlink;

        let t = Katalog::nowy();
        let out = t.sciezka().join("ios");
        fs::create_dir_all(&out).unwrap();
        let cel = t.sciezka().join("prawdziwy-wynik.json");
        fs::write(&cel, b"stare").unwrap();
        let link = out.join("wynik.json");
        symlink(&cel, &link).unwrap();
        let raport = ocen_artefakt(&out, &json!({"conclusion": "success"})).unwrap();
        assert!(fs::symlink_metadata(&link).unwrap().file_type().is_symlink());
        let tresc = fs::read_to_string(&cel).unwrap();
        assert_eq!(jarvo_fundament::json::loads(&tresc).unwrap(), raport);
        assert_eq!(fs::read_to_string(&link).unwrap(), tresc);
    }

    #[cfg(unix)]
    #[test]
    fn ocen_artefakt_nie_nadpisuje_pliku_tylko_do_odczytu() {
        use std::os::unix::fs::PermissionsExt;

        let root = {
            // SAFETY: geteuid nie dotyka pamięci i nie może się nie udać.
            unsafe { libc::geteuid() == 0 }
        };
        if root {
            return;
        }
        let t = Katalog::nowy();
        let out = t.sciezka().join("ios");
        fs::create_dir_all(&out).unwrap();
        let cel = out.join("wynik.json");
        fs::write(&cel, b"stare").unwrap();
        fs::set_permissions(&cel, fs::Permissions::from_mode(0o444)).unwrap();
        let blad = ocen_artefakt(&out, &json!({"conclusion": "success"})).unwrap_err();
        match blad {
            BladIos::Rdzen(Blad::System { zrodlo, sciezka, .. }) => {
                assert_eq!(zrodlo.kind(), io::ErrorKind::PermissionDenied);
                assert_eq!(sciezka.as_deref(), Some(cel.as_path()));
            }
            inne => panic!("oczekiwano PermissionDenied, było {inne:?}"),
        }
        assert_eq!(fs::read(&cel).unwrap(), b"stare");
    }

    #[test]
    fn proxy_z_otoczenia_i_no_proxy() {
        let ustaw = |pary: &[(&str, &str)], cgi| {
            proxy_z_listy(pary.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())), cgi)
        };
        let u = ustaw(
            &[
                ("HTTP_PROXY", "http://gorny:1"),
                ("http_proxy", "http://maly:2"),
                ("HTTPS_PROXY", "http://https:3"),
                ("ALL_PROXY", "http://all:4"),
                ("NO_PROXY", "localhost, .example.com, 127.0.0.1:8080"),
            ],
            false,
        );
        assert_eq!(
            proxy_dla_adresu("http://x.test/a", &u).as_deref(),
            Some("http://maly:2")
        );
        assert_eq!(
            proxy_dla_adresu("https://x.test/a", &u).as_deref(),
            Some("http://https:3")
        );
        for url in [
            "http://localhost/a",
            "https://sub.example.com/a",
            "http://127.0.0.1:8080/a",
        ] {
            assert!(proxy_dla_adresu(url, &u).is_none(), "{url}");
        }
        assert!(proxy_dla_adresu("http://127.0.0.1:9999/a", &u).is_some());
        let wszystkie = ustaw(&[("ALL_PROXY", "http://all:4")], false);
        for url in ["http://x.test/", "https://x.test/"] {
            assert_eq!(proxy_dla_adresu(url, &wszystkie).as_deref(), Some("http://all:4"));
        }
        let cgi = ustaw(
            &[("HTTP_PROXY", "http://gorny:1"), ("http_proxy", "http://maly:2")],
            true,
        );
        assert_eq!(cgi.http.as_deref(), Some("http://maly:2"));
        assert_eq!(ustaw(&[("HTTP_PROXY", "http://gorny:1")], true).http, None);
        let puste = ustaw(&[("HTTP_PROXY", "http://gorny:1"), ("http_proxy", "")], false);
        assert!(puste.http.is_none());
        let gwiazda = ustaw(&[("HTTPS_PROXY", "http://p:1"), ("NO_PROXY", "*")], false);
        assert!(proxy_dla_adresu("https://x.test/", &gwiazda).is_none());
    }

    #[cfg(unix)]
    #[test]
    fn komunikat_odmowy_jak_urllib() {
        let e = io::Error::from_raw_os_error(libc::ECONNREFUSED);
        let oczekiwane = format!(
            "[Errno {}] {}",
            libc::ECONNREFUSED,
            system::opis_bledu(libc::ECONNREFUSED)
        );
        assert_eq!(opis_os_jak_python(&e), oczekiwane);
        assert_eq!(komunikat_io(&e), oczekiwane);
    }

    #[cfg(unix)]
    #[test]
    fn git_timeout_daje_blad_timeout_z_poleceniem() {
        use std::os::unix::fs::PermissionsExt;

        let t = Katalog::nowy();
        let skrypt = t.sciezka().join("git");
        fs::write(&skrypt, b"#!/bin/sh\nsleep 5\n").unwrap();
        fs::set_permissions(&skrypt, fs::Permissions::from_mode(0o755)).unwrap();
        let program = skrypt.to_str().unwrap();
        let blad = git_z_limitem(
            program,
            t.sciezka(),
            &[],
            &["status"],
            Duration::from_millis(50),
            LIMIT_GITA,
            &mut bez_przerwania(),
        )
        .unwrap_err();
        match blad {
            BladIos::Timeout { argv, timeout } => {
                assert_eq!(timeout, LIMIT_GITA);
                assert_eq!(argv, vec![program.to_owned(), "status".to_owned()]);
            }
            inne => panic!("oczekiwano Timeout, było {inne:?}"),
        }
    }

    #[test]
    fn token_cyfry_i_base64() {
        assert!(matches!(token_z(" \t\n"), Err(BladIos::Token(msg)) if msg == KOMUNIKAT_TOKENU));
        assert_eq!(token_z("  abc  ").unwrap(), "abc");
        assert_eq!(base64_koduj(b"x-access-token:x"), "eC1hY2Nlc3MtdG9rZW46eA==");
        assert_eq!(base64_koduj(b"abc"), "YWJj");
        assert_eq!(format_utc(0), "1970-01-01T00:00:00Z");
        assert_eq!(format_utc(951_782_400), "2000-02-29T00:00:00Z");
        assert_eq!(parsuj_int(" 1_0 "), Some(10));
        assert_eq!(parsuj_int("+7"), Some(7));
        assert_eq!(parsuj_int("1__0"), None);
        assert_eq!(int_python(&json!("42")).unwrap(), 42);
        assert!(int_python(&json!("x")).is_err());
    }

    #[test]
    fn parsuj_pomoc_bledy_i_polecenie() {
        let help = parsuj(&["--help".to_owned()], "jarvo skrypt ios_ci");
        assert!(
            matches!(help, WynikParsowania::Pomoc(t) if t.contains("macos-26") && t.contains("usage: jarvo skrypt ios_ci"))
        );
        let blad = parsuj(&[], "ios_ci.py");
        assert!(matches!(blad, WynikParsowania::Blad(t) if t.contains("required: cmd")));
        let blad = parsuj(
            &[
                "uruchom".to_owned(),
                "app".to_owned(),
                "--repo".to_owned(),
                "o/r".to_owned(),
                "--tryb".to_owned(),
                "zly".to_owned(),
            ],
            "jarvo skrypt ios_ci",
        );
        assert!(
            matches!(blad, WynikParsowania::Blad(t) if t.contains("invalid choice: 'zly' (choose from 'expo-go', 'build')"))
        );
        let ok = parsuj(
            &[
                "uruchom".to_owned(),
                "app".to_owned(),
                "--repo".to_owned(),
                "o/r".to_owned(),
                "--trasy".to_owned(),
                "/".to_owned(),
                "/x".to_owned(),
                "--czekaj".to_owned(),
                "5".to_owned(),
            ],
            "jarvo skrypt ios_ci",
        );
        assert_eq!(
            ok,
            WynikParsowania::Polecenie(Polecenie::Uruchom {
                app: "app".to_owned(),
                repo: "o/r".to_owned(),
                tryb: "expo-go".to_owned(),
                trasy: vec!["/".to_owned(), "/x".to_owned()],
                czekaj: 5,
            })
        );
    }
}
