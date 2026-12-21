//! Flota natywnie: build profili i instalacja floty w układzie instalacji (docs/NATYWNIE.md: S05, S06, S07, E4).
//!
//! `zainstaluj_flote` buduje profile przez `scripts/build.py` Pythonem venvu Hermesa do `<root>/build`, potem
//! instaluje flotę przez `scripts/install_fleet.py` w `<dane>` i zwraca podsumowanie z polem `build`. Środowisko
//! obu kroków to otoczenie bez zmiennych obcych (srodowisko.OBCE) z HERMES_HOME Jarva, Pythonem Hermesa dla
//! budowy crona i wyjściem w UTF-8. Polecenia dostają listę argumentów bez powłoki i `-P`.
//!
//! Restartu nie robimy: robi go nadzorca. `uslugi_do_restartu` daje nazwy usług nadzorcy ("brama", "panel"),
//! a `potwierdz_restart_panelu` zapisuje odcisk wtyczek po restarcie panelu.

use std::collections::{HashMap, HashSet, VecDeque};
use std::ffi::{OsStr, OsString};
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, Command, ExitStatus, Stdio};
use std::sync::mpsc;
use std::thread;
use std::time::{Duration, Instant};

use serde_json::{Map, Number, Value};

use crate::blad::{Blad, Rodzaj};
use crate::manifest::{prawdziwa, tekst_pythona, typ_pythona};
use crate::przenosne::{self, Kodowanie};
use crate::sciezki::{self, MACOS, Uklad, WINDOWS};
use crate::srodowisko;
use crate::system as sys;

/// Nazwa profilu Jarva: jego profil jest znakiem, że flota już zainstalowana.
pub const ORKIESTRATOR: &str = "jarvo";
/// `<dane>/plugins`: odcisk wtyczek panelu po jego restarcie.
pub const ZNACZNIK_PANELU: &str = ".odcisk-panelu";
/// `<stan>`: klucze configu profili zależne od instalacji.
pub const USTAWIENIA_PROFILI: &str = "flota-ustawienia.json";
/// Pierwszy build klonuje rzadko 34 repo skilli, kolejne biorą je z cache.
pub const CZAS_BUILDU: f64 = 3600.0;
/// Profile update kopiuje skille 10 profili, zasiew skarbca i lint.
pub const CZAS_INSTALACJI: f64 = 3600.0;
/// Sekundy bez wyjścia programu, po których log dostaje znak życia.
pub const CISZA: f64 = 30.0;
/// Zmienna nakładki prywatnej, jak scripts/fleetlib.py.
pub const NAKLADKA_ENV: &str = "JARVO_NAKLADKA";
/// Zmienna agentów właściciela, jak scripts/fleetlib.py.
pub const AGENCI_ENV: &str = "JARVO_AGENCI";
/// Git pull nakładki: dłużej nie czekamy, aktualizacja idzie dalej.
pub const CZAS_PULL: f64 = 120.0;
/// Układ natywny: bez niego build.py zostaje przy ścieżkach kontenera.
pub const OPCJA_UKLADU: (&str, &str) = ("--uklad", "natywny");
/// Opcja systemu docelowego build.py.
pub const OPCJA_SYSTEMU: &str = "--system";
/// Lekka instalacja: bez skilli z tych źródeł.
pub const OPCJA_BEZ_ZRODLA: &str = "--bez-zrodla";
/// Wzór linii opcji z `build.py --help`.
pub const WZOR_OPCJI: &str = r"^\s+(?:-\w(?: \S+)?, )?(--[a-z][a-z0-9-]*)";
/// Wzór sekwencji ANSI usuwanej z logu.
pub const WZOR_ANSI: &str = r"\x1b\[[0-9;?]*[A-Za-z]";
/// Wzór słowa polecenia powłoki, które nie wymaga cudzysłowu.
pub const WZOR_SLOWA: &str = r"[A-Za-z0-9_./:@%+=,-]+";
/// Flagi procesu: na Windows bez okna konsoli, gdzie indziej 0.
pub const FLAGI: u32 = if WINDOWS { 0x0800_0000 } else { 0 };

/// Tokeny ścieżek E4 i opcje build.py, które je ustawiają. Pierwsza nazwa znana build.py wygrywa.
pub const OPCJE_BUILDU: [(&str, &[&str]); 5] = [
    ("DATA_DIR", &["--dane"]),
    ("REPO_DIR", &["--repo-dir", "--repo"]),
    ("TOOLS_DIR", &["--tools-dir", "--narzedzia-dir", "--narzedzia"]),
    ("BIN_DIR", &["--bin-dir", "--bin-floty", "--bin"]),
    ("PY", &["--py", "--python-floty"]),
];

/// Modele z obrazem dla dostawców floty (27.11): DeepSeek V4 Pro gubi obraz bez błędu.
pub const MODELE_Z_OBRAZEM: [(&str, &[(&str, bool)]); 1] = [(
    "commandcode",
    &[
        ("deepseek/deepseek-v4.1-flash", true),
        ("deepseek/deepseek-v4-flash", true),
        ("moonshotai/Kimi-K2.6", true),
        ("deepseek/deepseek-v4-pro", false),
    ],
)];

/// Wynik `argv_buildu`: argumenty, użyte opcje tokenów i tokeny bez opcji w tej wersji build.py.
pub type WynikBuildu = (Vec<String>, Vec<(String, String)>, Vec<String>);

/// Styl wyjścia procesu w `_strumien`.
#[derive(Debug, Clone, Copy)]
pub struct StylStrumienia<'a> {
    /// Wcięcie każdej linii logu.
    pub wciecie: &'a str,
    /// Dopisek do znaku życia po CISZA s.
    pub opis_ciszy: &'a str,
    /// Próg ciszy w sekundach.
    pub cisza: f64,
}

/// Wywołanie `_strumien` z `zainstaluj_flote` (pola jak argumenty funkcji modułu).
#[derive(Debug)]
pub struct WywolanieStrumienia<'a> {
    pub argv: &'a [String],
    pub cwd: &'a Path,
    pub env: &'a [(String, String)],
    pub czas: f64,
    pub wciecie: Option<&'a str>,
    pub opis_ciszy: Option<&'a str>,
}

/// Opcje instalacji floty.
#[derive(Debug, Clone, Default)]
pub struct OpcjeFloty {
    /// Pierwsza instalacja albo None: rozpoznaje `pierwsza_instalacja`.
    pub pierwsza: Option<bool>,
    /// `--resume-cron` po wznowieniu rutyn.
    pub wznow_rutyny: bool,
    /// Źródła skilli pomijane przez lekką instalację.
    pub bez_zrodel: Vec<String>,
}

/// Klucze wszystkich profili zależne od instalacji (MODELE_Z_OBRAZEM, kompresja, oczy, zgody).
pub fn klucze_wszystkich() -> Value {
    let mut mapa = Map::new();
    mapa.insert("updates.check".to_owned(), Value::Bool(false));
    mapa.insert("compression.model_thresholds.deepseek".to_owned(), liczba_f64(0.7));
    mapa.insert("compression.threshold_tokens".to_owned(), Value::Number(700000.into()));
    mapa.insert(
        "compression.idle_compact_after_seconds".to_owned(),
        Value::Number(0.into()),
    );
    mapa.insert("compression.proactive_prune_tokens".to_owned(), Value::Number(0.into()));
    for (dostawca, modele) in MODELE_Z_OBRAZEM {
        let mut mapa_modeli = Map::new();
        for (model, vision) in modele {
            let mut wpis = Map::new();
            wpis.insert("supports_vision".to_owned(), Value::Bool(*vision));
            mapa_modeli.insert((*model).to_owned(), Value::Object(wpis));
        }
        mapa.insert(format!("providers.{dostawca}.models"), Value::Object(mapa_modeli));
    }
    mapa.insert("auxiliary.vision.timeout".to_owned(), Value::Number(45.into()));
    mapa.insert(
        "auxiliary.vision.reasoning_effort".to_owned(),
        Value::String("low".to_owned()),
    );
    mapa.insert("tools.tool_search.enabled".to_owned(), Value::String("off".to_owned()));
    mapa.insert("approvals.timeout".to_owned(), Value::Number(86400.into()));
    Value::Object(mapa)
}

/// Zależności nieobecnych w bazie modułów i wywołań modułu przy `ustawienia_profili`.
pub trait ZaleznosciProfili<E> {
    /// `KLUCZE_WSZYSTKICH` (moduł może być podmieniony w testach).
    fn klucze_wszystkich(&mut self) -> Result<Value, E>;
    /// `telefon.klucze_profili(u, agenci)`.
    fn telefon_klucze_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, E>;
    /// `local_ai.klucze(u)`.
    fn local_ai_klucze(&mut self, u: &Uklad) -> Result<Value, E>;
}

/// Zależności `przygotuj_powloki`: `hermes._przygotuj_powloke` na Windows.
pub trait ZaleznosciHermes<E> {
    /// `hermes._przygotuj_powloke(u, agent, dom)`.
    fn przygotuj_powloke(&mut self, u: &Uklad, agent: &str, dom: &Path) -> Result<(), E>;
}

/// Zależności `zainstaluj_flote`: funkcje modułu wołane przez wiązanie Pythona (monkeypatch działa jak w Pythonie).
pub trait ZaleznosciFloty<E> {
    fn katalog_kodu(&mut self, u: &Uklad) -> Result<PathBuf, E>;
    fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), E>;
    fn env_podprocesu(&mut self, u: &Uklad, python: &Path) -> Result<Vec<(String, String)>, E>;
    fn python_floty(&mut self, u: &Uklad, hermes_py: &Path) -> Result<PathBuf, E>;
    fn opcje_buildu(
        &mut self,
        python: &Path,
        build_py: &Path,
        env: &[(String, String)],
        cwd: &Path,
    ) -> Result<HashSet<String>, E>;
    fn argv_buildu(
        &mut self,
        u: &Uklad,
        app: &Path,
        checkout: &Path,
        python: &Path,
        py_floty: &Path,
        znane: &HashSet<String>,
    ) -> Result<WynikBuildu, E>;
    fn pierwsza_instalacja(&mut self, u: &Uklad) -> Result<bool, E>;
    fn agenci_buildu(&mut self, u: &Uklad) -> Result<Vec<String>, E>;
    fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, E>;
    fn argv_instalacji(
        &mut self,
        u: &Uklad,
        app: &Path,
        python: &Path,
        pierwsza: bool,
        wznow_rutyny: bool,
        ustawienia: Option<&Path>,
    ) -> Result<Vec<String>, E>;
    fn przygotuj_powloki(&mut self, u: &Uklad, agenci: &[String]) -> Result<(), E>;
    fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, E>;
    fn lekki_profil_zapewnij(&mut self, u: &Uklad) -> Result<Value, E>;
    fn czas_buildu(&mut self) -> f64 {
        CZAS_BUILDU
    }
    fn czas_instalacji(&mut self) -> f64 {
        CZAS_INSTALACJI
    }
    /// `nakladka_floty(u, e, log)` z modułu (monkeypatch działa jak w Pythonie); zwraca `str(n)` albo None.
    fn nakladka_floty(
        &mut self,
        u: &Uklad,
        env: &[(String, String)],
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<String>, E>;
    /// `_strumien(argv, cwd=..., env=..., log=..., czas=..., wciecie=..., opis_ciszy=...)` z modułu;
    /// zwraca (czy kod jest prawdziwy, `str(kod)`, ostatnie linie).
    fn strumien(
        &mut self,
        wywolanie: &WywolanieStrumienia<'_>,
        log: &mut dyn FnMut(&str) -> Result<(), E>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(bool, String, Vec<String>), E>;
}

fn tekst(p: &Path) -> String {
    p.to_string_lossy().into_owned()
}

fn as_posix(p: &Path) -> String {
    let t = tekst(p);
    if WINDOWS { t.replace('\\', "/") } else { t }
}

fn zlacz(p: &Path, element: &str) -> PathBuf {
    sys::pathlib(p.join(element).as_os_str())
}

fn zlacz_wiele(p: &Path, elementy: &[&str]) -> PathBuf {
    let mut wynik = p.to_path_buf();
    for element in elementy {
        wynik.push(element);
    }
    sys::pathlib(wynik.as_os_str())
}

fn jarvo_dane(u: &Uklad) -> PathBuf {
    sys::pathlib(u.jarvo_dane().as_os_str())
}

fn ustaw_env(env: &mut Vec<(String, String)>, klucz: &str, wartosc: &str) {
    if let Some((_, v)) = env.iter_mut().find(|(k, _)| k == klucz) {
        *v = wartosc.to_owned();
    } else {
        env.push((klucz.to_owned(), wartosc.to_owned()));
    }
}

fn liczba_f64(x: f64) -> Value {
    Number::from_f64(x).map_or(Value::Null, Value::Number)
}

fn zaokraglij_1(x: f64) -> f64 {
    if !x.is_finite() {
        return x;
    }
    format!("{x:.1}").parse().unwrap_or(x)
}

fn blad_sciezki_pythona(v: &Value) -> String {
    format!(
        "argument should be a str or an os.PathLike object where __fspath__ returns a str, not '{}'",
        typ_pythona(v)
    )
}

fn sciezka_bledu_procesu(argv0: &str, cwd: Option<&Path>) -> PathBuf {
    match cwd {
        Some(k) if !k.is_dir() => k.to_path_buf(),
        _ => PathBuf::from(argv0),
    }
}

fn stdio_pipe(pisarz: io::PipeWriter) -> Stdio {
    #[cfg(unix)]
    {
        use std::os::fd::OwnedFd;
        Stdio::from(OwnedFd::from(pisarz))
    }
    #[cfg(windows)]
    {
        use std::os::windows::io::OwnedHandle;
        Stdio::from(OwnedHandle::from(pisarz))
    }
}

fn napis_json(s: &str) -> String {
    let mut wynik = String::with_capacity(s.len() + 2);
    wynik.push('"');
    for z in s.chars() {
        match z {
            '"' => wynik.push_str("\\\""),
            '\\' => wynik.push_str("\\\\"),
            '\u{08}' => wynik.push_str("\\b"),
            '\u{09}' => wynik.push_str("\\t"),
            '\u{0a}' => wynik.push_str("\\n"),
            '\u{0c}' => wynik.push_str("\\f"),
            '\u{0d}' => wynik.push_str("\\r"),
            z if (z as u32) < 0x20 => wynik.push_str(&format!("\\u{:04x}", z as u32)),
            z => wynik.push(z),
        }
    }
    wynik.push('"');
    wynik
}

fn dumps_py(v: &Value, poziom: usize) -> String {
    match v {
        Value::Null => "null".to_owned(),
        Value::Bool(b) => if *b { "true" } else { "false" }.to_owned(),
        Value::Number(n) => match (n.as_i64(), n.as_u64(), n.as_f64()) {
            (Some(i), _, _) => i.to_string(),
            (_, Some(u), _) => u.to_string(),
            (_, _, Some(_)) => tekst_pythona(v),
            _ => n.to_string(),
        },
        Value::String(s) => napis_json(s),
        Value::Array(lista) => {
            if lista.is_empty() {
                return "[]".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let elementy: Vec<String> = lista
                .iter()
                .map(|x| format!("{wciecie}{}", dumps_py(x, poziom + 1)))
                .collect();
            format!("[\n{}\n{koncowe}]", elementy.join(",\n"))
        }
        Value::Object(mapa) => {
            if mapa.is_empty() {
                return "{}".to_owned();
            }
            let wciecie = "  ".repeat(poziom + 1);
            let koncowe = "  ".repeat(poziom);
            let mut klucze: Vec<&String> = mapa.keys().collect();
            klucze.sort();
            let elementy: Vec<String> = klucze
                .into_iter()
                .map(|k| format!("{wciecie}{}: {}", napis_json(k), dumps_py(&mapa[k], poziom + 1)))
                .collect();
            format!("{{\n{}\n{koncowe}}}", elementy.join(",\n"))
        }
    }
}

fn kod_wyjscia(status: ExitStatus) -> i32 {
    if let Some(kod) = status.code() {
        return kod;
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::ExitStatusExt;
        status.signal().map_or(-1, |s| -s)
    }
    #[cfg(not(unix))]
    {
        -1
    }
}

fn termin(start: Instant, czas: f64) -> Option<Instant> {
    if !czas.is_finite() {
        return None;
    }
    if czas <= 0.0 {
        return Some(start);
    }
    let dlugosc = Duration::try_from_secs_f64(czas).ok()?;
    start.checked_add(dlugosc)
}

fn format_float_python(x: f64) -> String {
    let mut s = format!("{x}");
    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
        s.push_str(".0");
    }
    s
}

fn komunikat_timeout(argv: &[String], czas: &str) -> String {
    let lista: Vec<String> = argv.iter().map(|a| sys::repr_napisu(a)).collect();
    format!("Command '[{}]' timed out after {czas} seconds", lista.join(", "))
}

fn opcja_z_linii(linia: &str) -> Option<String> {
    let znaki: Vec<char> = linia.chars().collect();
    let mut i = 0;
    while i < znaki.len() && sys::py_isspace(znaki[i]) {
        i += 1;
    }
    if i == 0 {
        return None;
    }
    let start_dluga = i;
    if i + 1 < znaki.len() && znaki[i] == '-' && (znaki[i + 1].is_alphanumeric() || znaki[i + 1] == '_') {
        let mut j = i + 2;
        let mut ok_krotkiej = false;
        if j + 1 < znaki.len() && znaki[j] == ',' && znaki[j + 1] == ' ' {
            ok_krotkiej = true;
            j += 2;
        } else if j < znaki.len() && znaki[j] == ' ' {
            let mut k = j + 1;
            while k < znaki.len() && !sys::py_isspace(znaki[k]) {
                k += 1;
            }
            if k > j + 1 && k + 1 < znaki.len() && znaki[k] == ',' && znaki[k + 1] == ' ' {
                ok_krotkiej = true;
                j = k + 2;
            }
        }
        if ok_krotkiej {
            i = j;
        } else {
            i = start_dluga;
        }
    } else {
        i = start_dluga;
    }
    if i + 3 > znaki.len() || znaki[i] != '-' || znaki[i + 1] != '-' {
        return None;
    }
    let pierwsza = znaki[i + 2];
    if !pierwsza.is_ascii_lowercase() {
        return None;
    }
    let mut koniec = i + 3;
    while koniec < znaki.len() {
        let z = znaki[koniec];
        if z.is_ascii_lowercase() || z.is_ascii_digit() || z == '-' {
            koniec += 1;
        } else {
            break;
        }
    }
    Some(znaki[i..koniec].iter().collect())
}

fn usun_ansi(tekst: &str) -> String {
    let bajty = tekst.as_bytes();
    let mut wynik = Vec::with_capacity(bajty.len());
    let mut i = 0;
    while i < bajty.len() {
        if bajty[i] == 0x1b && i + 1 < bajty.len() && bajty[i + 1] == b'[' {
            let mut j = i + 2;
            while j < bajty.len() && matches!(bajty[j], b'0'..=b'9' | b';' | b'?') {
                j += 1;
            }
            if j < bajty.len() && bajty[j].is_ascii_alphabetic() {
                i = j + 1;
                continue;
            }
        }
        wynik.push(bajty[i]);
        i += 1;
    }
    String::from_utf8_lossy(&wynik).into_owned()
}

fn slowo_polecenia(s: &str) -> bool {
    !s.is_empty()
        && s.chars().all(|z| {
            z.is_ascii_alphanumeric() || matches!(z, '_' | '.' | '/' | ':' | '@' | '%' | '+' | '=' | ',' | '-')
        })
}

fn waliduj_odcisk(s: &str) -> bool {
    s.len() == 16 && s.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn linie_pythona(s: &str) -> Vec<&str> {
    let mut wynik = Vec::new();
    let mut start = 0;
    let mut iter = s.char_indices().peekable();
    while let Some((i, z)) = iter.next() {
        let separator = matches!(
            z,
            '\n' | '\r' | '\u{0b}' | '\u{0c}' | '\u{1c}' | '\u{1d}' | '\u{1e}' | '\u{85}' | '\u{2028}' | '\u{2029}'
        );
        if separator {
            wynik.push(&s[start..i]);
            if z == '\r' && matches!(iter.peek(), Some(&(_, '\n'))) {
                iter.next();
            }
            start = i + z.len_utf8();
        }
    }
    if start < s.len() {
        wynik.push(&s[start..]);
    }
    wynik
}

fn ostatnie_linie(ogon: &[String]) -> String {
    let start = ogon.len().saturating_sub(6);
    ogon[start..]
        .iter()
        .map(|x| format!("    {x}"))
        .collect::<Vec<_>>()
        .join("\n")
}

fn lista_tekstow_json(v: &Value) -> Option<Vec<String>> {
    match v {
        Value::Array(lista) => Some(lista.iter().map(tekst_pythona).collect()),
        Value::String(s) => Some(s.chars().map(|c| c.to_string()).collect()),
        Value::Object(mapa) => Some(mapa.keys().cloned().collect()),
        _ => None,
    }
}

fn polecenie_floty(argv: &[String], cwd: Option<&Path>, env: &[(String, String)]) -> Command {
    let mut polecenie = Command::new(&argv[0]);
    polecenie.args(&argv[1..]);
    if let Some(cwd) = cwd {
        polecenie.current_dir(cwd);
    }
    polecenie.env_clear();
    polecenie.envs(env.iter().map(|(k, v)| (k.as_str(), v.as_str())));
    polecenie.stdin(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        polecenie.creation_flags(FLAGI);
    }
    polecenie
}

struct CzytnikLinii<R: Read> {
    zrodlo: R,
    bufor: Vec<u8>,
    eof: bool,
}

impl<R: Read> CzytnikLinii<R> {
    fn nowy(zrodlo: R) -> Self {
        CzytnikLinii {
            zrodlo,
            bufor: Vec::new(),
            eof: false,
        }
    }

    fn nastepna(&mut self) -> io::Result<Option<Vec<u8>>> {
        loop {
            if let Some((koniec, dlugosc)) = znajdz_koniec(&self.bufor, self.eof) {
                let linia = self.bufor[..koniec].to_vec();
                self.bufor.drain(..koniec + dlugosc);
                return Ok(Some(linia));
            }
            if self.eof {
                if self.bufor.is_empty() {
                    return Ok(None);
                }
                return Ok(Some(std::mem::take(&mut self.bufor)));
            }
            let mut kawalek = [0u8; 4096];
            let n = self.zrodlo.read(&mut kawalek)?;
            if n == 0 {
                self.eof = true;
            } else {
                self.bufor.extend_from_slice(&kawalek[..n]);
            }
        }
    }
}

fn znajdz_koniec(bufor: &[u8], eof: bool) -> Option<(usize, usize)> {
    for (i, &bajt) in bufor.iter().enumerate() {
        if bajt == b'\n' {
            return Some((i, 1));
        }
        if bajt == b'\r' {
            if let Some(&nastepny) = bufor.get(i + 1) {
                return Some((i, if nastepny == b'\n' { 2 } else { 1 }));
            }
            if eof {
                return Some((i, 1));
            }
            return None;
        }
    }
    None
}

fn czytaj_linie_z_strumienia<R: Read + Send + 'static>(zrodlo: R, nadawca: mpsc::Sender<io::Result<String>>) {
    let mut czytnik = CzytnikLinii::nowy(zrodlo);
    loop {
        match czytnik.nastepna() {
            Ok(Some(linia)) => {
                let tekst = String::from_utf8_lossy(&linia).into_owned();
                if nadawca.send(Ok(tekst)).is_err() {
                    break;
                }
            }
            Ok(None) => break,
            Err(blad) => {
                let _ = nadawca.send(Err(blad));
                break;
            }
        }
    }
}

fn czytaj_wszystko(mut strumien: Option<impl Read>) -> io::Result<Vec<u8>> {
    let mut bajty = Vec::new();
    if let Some(s) = strumien.as_mut() {
        s.read_to_end(&mut bajty)?;
    }
    Ok(bajty)
}

fn ubic_proces(proces: &mut Child, watki: Vec<thread::JoinHandle<()>>) {
    let _ = proces.kill();
    let _ = proces.wait();
    for watek in watki {
        let _ = watek.join();
    }
}

/// Program bez wejścia i bez okna konsoli; wyjście linia po linii do `log`, po cisza s bez wyjścia znak życia,
/// po `czas` sekundach zabity. Zwraca kod wyjścia i ostatnie 12 linii.
pub fn _strumien<E: From<Blad>>(
    argv: &[String],
    cwd: &Path,
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    czas: f64,
    styl: StylStrumienia<'_>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(i32, Vec<String>), E> {
    if argv.is_empty() {
        return Err(E::from(Blad::komunikat(Rodzaj::Indeks, "list index out of range")));
    }
    let sciezka_programu = sys::pathlib(OsStr::new(&argv[0]));
    let nazwa_programu = sys::nazwa(&sciezka_programu).to_string_lossy().into_owned();
    let (czytnik, pisarz) = match io::pipe() {
        Ok(para) => para,
        Err(blad) => {
            let tekst_bledu = Blad::bez_sciezki(blad).to_string();
            return Err(E::from(Blad::komunikat(
                Rodzaj::Flota,
                format!("Nie uruchomię {nazwa_programu}: {tekst_bledu}"),
            )));
        }
    };
    let pisarz_err = match pisarz.try_clone() {
        Ok(pisarz) => pisarz,
        Err(blad) => {
            let tekst_bledu = Blad::bez_sciezki(blad).to_string();
            return Err(E::from(Blad::komunikat(
                Rodzaj::Flota,
                format!("Nie uruchomię {nazwa_programu}: {tekst_bledu}"),
            )));
        }
    };
    let mut polecenie = polecenie_floty(argv, Some(cwd), env);
    polecenie.stdout(stdio_pipe(pisarz));
    polecenie.stderr(stdio_pipe(pisarz_err));
    let mut proces = match polecenie.spawn() {
        Ok(proces) => proces,
        Err(blad) => {
            let sciezka = sciezka_bledu_procesu(&argv[0], Some(cwd));
            let tekst_bledu = Blad::systemu(blad, &sciezka).to_string();
            return Err(E::from(Blad::komunikat(
                Rodzaj::Flota,
                format!("Nie uruchomię {nazwa_programu}: {tekst_bledu}"),
            )));
        }
    };
    drop(polecenie);
    let (nadawca, odbiorca) = mpsc::channel::<io::Result<String>>();
    let watki = vec![thread::spawn(move || {
        czytaj_linie_z_strumienia(czytnik, nadawca);
    })];
    let mut ogon: VecDeque<String> = VecDeque::new();
    let start = Instant::now();
    let mut ostatnia = start;
    let mut nastepny_puls = start + Duration::from_secs(5);
    let cisza = Duration::try_from_secs_f64(styl.cisza).unwrap_or_else(|_| Duration::from_secs(30));
    let deadline = termin(start, czas);
    let mut zabity = false;
    let mut kanaly_otwarte = true;
    let status = loop {
        if let Err(blad) = przerwanie() {
            ubic_proces(&mut proces, watki);
            return Err(E::from(Blad::bez_sciezki(blad)));
        }
        let teraz = Instant::now();
        if !zabity && deadline.is_some_and(|d| teraz >= d) {
            zabity = true;
            let _ = proces.kill();
        }
        if teraz >= nastepny_puls {
            nastepny_puls = teraz + Duration::from_secs(5);
            if teraz.duration_since(ostatnia) >= cisza {
                ostatnia = teraz;
                let sekundy = teraz.duration_since(start).as_secs();
                let dodatek = if styl.opis_ciszy.is_empty() {
                    String::new()
                } else {
                    format!(", {}", styl.opis_ciszy)
                };
                let znak = format!("{}… nadal pracuję ({sekundy} s{dodatek})", styl.wciecie);
                if let Err(blad) = log(&znak) {
                    ubic_proces(&mut proces, watki);
                    return Err(blad);
                }
            }
        }
        if !kanaly_otwarte {
            match proces.try_wait() {
                Ok(Some(s)) => break s,
                Ok(None) => {
                    thread::sleep(Duration::from_millis(20));
                    continue;
                }
                Err(blad) => {
                    ubic_proces(&mut proces, watki);
                    return Err(E::from(Blad::bez_sciezki(blad)));
                }
            }
        }
        match odbiorca.recv_timeout(Duration::from_millis(50)) {
            Ok(Ok(surowa)) => {
                let bez_ansi = usun_ansi(&surowa);
                let linia = bez_ansi.trim_end_matches(sys::py_isspace).to_owned();
                if !sys::py_strip(&linia).is_empty() {
                    ostatnia = Instant::now();
                    if ogon.len() == 12 {
                        ogon.pop_front();
                    }
                    ogon.push_back(linia.clone());
                    if let Err(blad) = log(&format!("{}{linia}", styl.wciecie)) {
                        ubic_proces(&mut proces, watki);
                        return Err(blad);
                    }
                }
            }
            Ok(Err(blad)) => {
                ubic_proces(&mut proces, watki);
                return Err(E::from(Blad::bez_sciezki(blad)));
            }
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => {
                kanaly_otwarte = false;
            }
        }
    };
    for watek in watki {
        let _ = watek.join();
    }
    if zabity {
        if ogon.len() == 12 {
            ogon.pop_front();
        }
        let sekundy = if czas.is_finite() { czas.trunc() as i64 } else { 0 };
        ogon.push_back(format!("(przerwane po {sekundy} s)"));
    }
    Ok((kod_wyjscia(status), ogon.into_iter().collect()))
}

struct WynikProcesu {
    kod: i32,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
    przekroczono: bool,
}

fn uruchom_przechwyc(
    argv: &[String],
    cwd: Option<&Path>,
    env: &[(String, String)],
    czas: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<WynikProcesu, Blad> {
    if argv.is_empty() {
        return Err(Blad::komunikat(Rodzaj::Indeks, "list index out of range"));
    }
    let mut polecenie = polecenie_floty(argv, cwd, env);
    polecenie.stdout(Stdio::piped());
    polecenie.stderr(Stdio::piped());
    let mut proces = polecenie.spawn().map_err(|e| {
        let sciezka = sciezka_bledu_procesu(&argv[0], cwd);
        Blad::systemu(e, &sciezka)
    })?;
    let stdout = proces.stdout.take();
    let stderr = proces.stderr.take();
    let watek_out = thread::spawn(move || czytaj_wszystko(stdout));
    let watek_err = thread::spawn(move || czytaj_wszystko(stderr));
    let start = Instant::now();
    let deadline = termin(start, czas);
    let mut przekroczono = false;
    let status = loop {
        if let Err(blad) = przerwanie() {
            let _ = proces.kill();
            let _ = proces.wait();
            let _ = watek_out.join();
            let _ = watek_err.join();
            return Err(Blad::bez_sciezki(blad));
        }
        match proces.try_wait() {
            Ok(Some(s)) => break Some(s),
            Ok(None) => {}
            Err(blad) => {
                let _ = proces.kill();
                let _ = proces.wait();
                let _ = watek_out.join();
                let _ = watek_err.join();
                return Err(Blad::bez_sciezki(blad));
            }
        }
        if deadline.is_some_and(|d| Instant::now() >= d) {
            przekroczono = true;
            let _ = proces.kill();
            break proces.wait().ok();
        }
        thread::sleep(Duration::from_millis(10));
    };
    let stdout_b = watek_out.join().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
    let stderr_b = watek_err.join().unwrap_or_else(|_| Ok(Vec::new())).unwrap_or_default();
    let kod = status.map_or(-1, kod_wyjscia);
    Ok(WynikProcesu {
        kod,
        stdout: stdout_b,
        stderr: stderr_b,
        przekroczono,
    })
}

/// `env` bez zmiennych obcych (srodowisko.OBCE) + HERMES_HOME Jarva, Python Hermesa dla budowy crona i wyjście
/// w UTF-8. Na Windows nazwy zmiennych nie rozróżniają wielkości liter.
pub fn _env(u: &Uklad, env: &[(String, String)], python: &Path) -> Vec<(String, String)> {
    let obce: HashSet<String> = srodowisko::OBCE.iter().map(|o| o.to_uppercase()).collect();
    let mut wynik: Vec<(String, String)> = Vec::new();
    for (klucz, wartosc) in env {
        if !obce.contains(&klucz.to_uppercase()) {
            wynik.push((klucz.clone(), wartosc.clone()));
        }
    }
    let dane = tekst(&sys::pathlib(u.dane.as_os_str()));
    let python_tekst = tekst(&sys::pathlib(python.as_os_str()));
    let stan_pm = tekst(&srodowisko::stan_pm(u));
    let nadpisz = [
        ("HERMES_HOME", dane),
        ("JARVO_HERMES_PYTHON", python_tekst),
        ("HERMES_INSTALL_STATE_DIR", stan_pm),
        ("PYTHONUTF8", "1".to_owned()),
        ("PYTHONIOENCODING", "utf-8".to_owned()),
        ("NO_COLOR", "1".to_owned()),
    ];
    for (klucz, wartosc) in nadpisz {
        let duzy = klucz.to_uppercase();
        wynik.retain(|(k, _)| k.to_uppercase() != duzy);
        wynik.push((klucz.to_owned(), wartosc));
    }
    wynik
}

/// Opcje, które zna ta wersja build.py (z `--help`; tylko lista opcji, nie opis w docstringu).
pub fn opcje_buildu<E: From<Blad>>(
    python: &Path,
    build_py: &Path,
    env: &[(String, String)],
    cwd: &Path,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<HashSet<String>, E> {
    let argv = vec![tekst(python), "-P".to_owned(), tekst(build_py), "--help".to_owned()];
    let w = uruchom_przechwyc(&argv, Some(cwd), env, 180.0, przerwanie)
        .map_err(|blad| E::from(Blad::komunikat(Rodzaj::Flota, format!("build.py --help: {blad}"))))?;
    if w.przekroczono {
        let komunikat = komunikat_timeout(&argv, "180");
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!("build.py --help: {komunikat}"),
        )));
    }
    let out = przenosne::nowe_linie(&String::from_utf8_lossy(&w.stdout)).into_owned();
    let err = przenosne::nowe_linie(&String::from_utf8_lossy(&w.stderr)).into_owned();
    if w.kod != 0 {
        let tekst_wyjscia = format!("{out}{err}");
        let linie = linie_pythona(&tekst_wyjscia);
        let start = linie.len().saturating_sub(3);
        let koniec = linie[start..]
            .iter()
            .filter(|x| !sys::py_strip(x).is_empty())
            .copied()
            .collect::<Vec<_>>()
            .join(" / ");
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!("build.py --help: kod {}: {koniec}", w.kod),
        )));
    }
    let mut znane = HashSet::new();
    for linia in linie_pythona(&out) {
        if let Some(opcja) = opcja_z_linii(linia) {
            znane.insert(opcja);
        }
    }
    Ok(znane)
}

/// Kod aktywnej wersji Jarva (`app` z current.json), a bez instalacji katalog, z którego działa moduł.
pub fn katalog_kodu(u: &Uklad, app_domyslny: &Path) -> Result<PathBuf, Blad> {
    let biez = srodowisko::biezace(u);
    if let Some(v) = biez.get("app")
        && prawdziwa(v)
    {
        return match v {
            Value::String(s) => {
                let app = sys::pathlib(PathBuf::from(s).as_os_str());
                if zlacz_wiele(&app, &["scripts", "build.py"]).is_file() {
                    Ok(app)
                } else {
                    Ok(app_domyslny.to_path_buf())
                }
            }
            inne => Err(Blad::komunikat(Rodzaj::ZlyTyp, blad_sciezki_pythona(inne))),
        };
    }
    Ok(app_domyslny.to_path_buf())
}

/// (checkout Hermesa, Python jego venvu) z current.json; BladFloty, gdy Hermesa nie ma.
pub fn python_hermesa(u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
    let biez = srodowisko::biezace(u);
    let hermes = match biez.get("hermes") {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) => s.clone(),
            inne => return Err(Blad::komunikat(Rodzaj::ZlyTyp, blad_sciezki_pythona(inne))),
        },
        _ => {
            let current = tekst(&zlacz(&u.program, "current.json"));
            return Err(Blad::komunikat(
                Rodzaj::Flota,
                format!(
                    "Nie ma zainstalowanego Hermesa: {current} nie wskazuje checkoutu. Uruchom najpierw \
                     instalację Jarva (`jarvo instaluj`)."
                ),
            ));
        }
    };
    let checkout = sys::pathlib(PathBuf::from(hermes).as_os_str());
    let python = srodowisko::hermes_python(&checkout);
    if !python.is_file() {
        return Err(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "Brak Pythona Hermesa ({}): instalacja jest niepełna. Uruchom `jarvo instaluj` jeszcze raz.",
                tekst(&python)
            ),
        ));
    }
    Ok((checkout, python))
}

/// Python skryptów floty (token @@PY@@, F12): venv narzędzi z narzedzia.json przez stałą ścieżkę, a do czasu jego
/// instalacji Python Hermesa.
pub fn python_floty(u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
    let narz = srodowisko::narzedzia(u);
    let wpis = narz.get("venv-narzedzia");
    let py = match wpis {
        Some(Value::Object(mapa)) => mapa.get("python"),
        _ => None,
    };
    let py = match py {
        Some(v) if prawdziwa(v) => match v {
            Value::String(s) if !s.is_empty() => Some(s.clone()),
            Value::String(_) => None,
            inne => return Err(Blad::komunikat(Rodzaj::ZlyTyp, blad_sciezki_pythona(inne))),
        },
        _ => None,
    };
    if let Some(py) = py {
        let sciezka = sys::pathlib(PathBuf::from(py).as_os_str());
        if sciezka.is_file() {
            return srodowisko::stala_sciezka(u, &sciezka);
        }
    }
    Ok(hermes_py.to_path_buf())
}

/// Kod Jarva widziany przez flotę (token @@REPO_DIR@@): `<program>/app/current`, gdy wskazuje `app`, inaczej sam
/// `app` (M5: prompty i skille bez skrótu wersji).
pub fn kod_floty(u: &Uklad, app: &Path) -> Result<PathBuf, Blad> {
    srodowisko::stala_sciezka(u, app)
}

/// Wartości tokenów ścieżek tej instalacji, zawsze z `/` (Path.as_posix()). @@PY@@ to słowo polecenia w skillach:
/// w cudzysłowie, gdy ścieżka ma spację albo inny znak spoza bezpiecznych; opcji build.py idzie ścieżka bez
/// cudzysłowu.
pub fn wartosci_tokenow(u: &Uklad, app: &Path, py: &Path) -> Result<Vec<(String, String)>, Blad> {
    let jd = jarvo_dane(u);
    let py_tekst = as_posix(py);
    let repo_dir = as_posix(&kod_floty(u, app)?);
    let py_wartosc = if slowo_polecenia(&py_tekst) {
        py_tekst
    } else {
        format!("\"{py_tekst}\"")
    };
    Ok(vec![
        ("DATA_DIR".to_owned(), as_posix(&u.dane)),
        ("JARVO_DIR".to_owned(), as_posix(&jd)),
        ("KNOWLEDGE_DIR".to_owned(), as_posix(&zlacz(&jd, "knowledge"))),
        ("MISSIONS_DIR".to_owned(), as_posix(&zlacz(&jd, "missions"))),
        ("WORKSPACES_DIR".to_owned(), as_posix(&zlacz(&jd, "workspaces"))),
        ("INBOX_DIR".to_owned(), as_posix(&zlacz(&jd, "inbox"))),
        ("REPO_DIR".to_owned(), repo_dir),
        ("BUILD_DIR".to_owned(), as_posix(&u.build)),
        ("TOOLS_DIR".to_owned(), as_posix(&zlacz(&u.program, "narzedzia-floty"))),
        ("BIN_DIR".to_owned(), as_posix(&zlacz(&u.program, "bin-floty"))),
        ("PY".to_owned(), py_wartosc),
    ])
}

/// (argv build.py, {token: użyta opcja}, tokeny bez opcji w tej wersji build.py).
pub fn argv_buildu(
    u: &Uklad,
    app: &Path,
    checkout: &Path,
    python: &Path,
    py_floty: &Path,
    znane: &HashSet<String>,
) -> Result<WynikBuildu, Blad> {
    let jd = jarvo_dane(u);
    let mut argv = vec![
        tekst(python),
        "-P".to_owned(),
        tekst(&zlacz_wiele(app, &["scripts", "build.py"])),
        "--hermes-src".to_owned(),
        tekst(checkout),
        "--out".to_owned(),
        tekst(&u.build),
        "--cache".to_owned(),
        tekst(&zlacz(&u.cache, "build")),
        "--runtime-build-dir".to_owned(),
        as_posix(&u.build),
        "--wybor-modelu".to_owned(),
        tekst(&zlacz_wiele(&jd, &["state", "dostawca-modeli.json"])),
    ];
    let konfig = zlacz_wiele(&jd, &["konfig", "jarvo.env"]);
    if konfig.is_file() {
        argv.push("--env-file".to_owned());
        argv.push(tekst(&konfig));
    }
    if znane.contains(OPCJA_UKLADU.0) {
        argv.push(OPCJA_UKLADU.0.to_owned());
        argv.push(OPCJA_UKLADU.1.to_owned());
    }
    if znane.contains(OPCJA_SYSTEMU) {
        argv.push(OPCJA_SYSTEMU.to_owned());
        argv.push(system().to_owned());
    }
    let repo_dir = as_posix(&kod_floty(u, app)?);
    let wartosc_opcji = |token: &str| -> String {
        match token {
            "DATA_DIR" => as_posix(&u.dane),
            "REPO_DIR" => repo_dir.clone(),
            "TOOLS_DIR" => as_posix(&zlacz(&u.program, "narzedzia-floty")),
            "BIN_DIR" => as_posix(&zlacz(&u.program, "bin-floty")),
            "PY" => as_posix(py_floty),
            _ => String::new(),
        }
    };
    let mut uzyte = Vec::new();
    let mut brak = Vec::new();
    for (token, nazwy) in OPCJE_BUILDU {
        let mut opcja: Option<&str> = None;
        for nazwa in nazwy {
            if znane.contains(*nazwa) {
                opcja = Some(*nazwa);
                break;
            }
        }
        match opcja {
            None => brak.push(token.to_owned()),
            Some(opcja) => {
                argv.push(opcja.to_owned());
                argv.push(wartosc_opcji(token));
                uzyte.push((token.to_owned(), opcja.to_owned()));
            }
        }
    }
    Ok((argv, uzyte, brak))
}

/// System tej instalacji w nazwach build.py (`--system`): windows, macos albo linux.
pub fn system() -> &'static str {
    if WINDOWS {
        "windows"
    } else if MACOS {
        "macos"
    } else {
        "linux"
    }
}

/// argv install_fleet.py: sekrety z konfiguracji, ustawienia profili, first-run i resume-cron.
pub fn argv_instalacji(
    u: &Uklad,
    app: &Path,
    python: &Path,
    pierwsza: bool,
    wznow_rutyny: bool,
    ustawienia: Option<&Path>,
) -> Vec<String> {
    let jd = jarvo_dane(u);
    let konfig = zlacz(&jd, "konfig");
    let sekrety = if zlacz(&konfig, "host.env").is_file() {
        vec!["--sekrety".to_owned(), tekst(&konfig)]
    } else {
        vec!["--bez-sekretow".to_owned()]
    };
    let mut argv = vec![
        tekst(python),
        "-P".to_owned(),
        tekst(&zlacz_wiele(app, &["scripts", "install_fleet.py"])),
        "--dane".to_owned(),
        tekst(&u.dane),
        "--build".to_owned(),
        tekst(&u.build),
        "--repo".to_owned(),
        tekst(app),
        "--narzedzia".to_owned(),
        tekst(&zlacz(&u.program, "narzedzia-floty")),
        "--hermes-python".to_owned(),
        tekst(python),
        "--podsumowanie".to_owned(),
        tekst(&zlacz(&u.stan, "flota.json")),
    ];
    argv.extend(sekrety);
    if let Some(ustawienia) = ustawienia {
        argv.push("--ustawienia-profili".to_owned());
        argv.push(tekst(ustawienia));
    }
    if pierwsza {
        argv.push("--first-run".to_owned());
    }
    if wznow_rutyny {
        argv.push("--resume-cron".to_owned());
    }
    argv
}

/// Flota jeszcze niezainstalowana: profil Jarva bez distribution.yaml.
pub fn pierwsza_instalacja(u: &Uklad) -> bool {
    !zlacz_wiele(&u.dane, &["profiles", ORKIESTRATOR, "distribution.yaml"]).is_file()
}

/// Agenci z `<root>/build/BUILD.json` (pusta lista, gdy plik nieczytelny).
pub fn agenci_buildu(u: &Uklad) -> Result<Vec<String>, Blad> {
    let dane = srodowisko::wczytaj_json(&zlacz(&u.build, "BUILD.json"));
    let agents = match dane.get("agents") {
        Some(v) if prawdziwa(v) => v,
        _ => return Ok(Vec::new()),
    };
    let lista = match agents {
        Value::Array(lista) => lista,
        Value::String(_) | Value::Object(_) => return Ok(Vec::new()),
        inne => {
            return Err(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not iterable", typ_pythona(inne)),
            ));
        }
    };
    let mut wynik = Vec::new();
    for a in lista {
        let Value::Object(mapa) = a else { continue };
        if let Some(agent) = mapa.get("agent")
            && prawdziwa(agent)
        {
            wynik.push(tekst_pythona(agent));
        }
    }
    Ok(wynik)
}

/// `<stan>/powloka/<agent>.sh`: plik terminal.shell_init_files profilu na Windows.
pub fn plik_powloki(u: &Uklad, agent: &str) -> PathBuf {
    let nazwa = format!("{agent}.sh");
    zlacz_wiele(&u.stan, &["powloka", &nazwa])
}

fn dodaj_klucze_profilu(wpis: &mut Map<String, Value>, klucze: Value) -> Result<(), Blad> {
    match klucze {
        Value::Object(mapa) => {
            for (k, v) in mapa {
                wpis.insert(k, v);
            }
            Ok(())
        }
        Value::Array(lista) => {
            for (i, element) in lista.into_iter().enumerate() {
                let para: Vec<Value> = match element {
                    Value::Array(para) => para,
                    Value::String(s) => s.chars().map(|z| Value::String(z.to_string())).collect(),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("'{}' object is not iterable", typ_pythona(&inne)),
                        ));
                    }
                };
                if para.len() != 2 {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        format!(
                            "dictionary update sequence element #{i} has length {}; 2 is required",
                            para.len()
                        ),
                    ));
                }
                let mut iter = para.into_iter();
                let klucz = match iter.next().unwrap_or(Value::Null) {
                    Value::String(s) => s,
                    inne => tekst_pythona(&inne),
                };
                let wartosc = iter.next().unwrap_or(Value::Null);
                wpis.insert(klucz, wartosc);
            }
            Ok(())
        }
        Value::String(s) if s.is_empty() => Ok(()),
        Value::String(_) => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            "dictionary update sequence element #0 has length 1; 2 is required",
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(&inne)),
        )),
    }
}

/// Klucze configu profili zależne od instalacji (dla install_fleet.py --ustawienia-profili).
pub fn ustawienia_profili<E: From<Blad>, Z: ZaleznosciProfili<E>>(
    u: &Uklad,
    agenci: &[String],
    z: &mut Z,
) -> Result<Value, E> {
    let mut profile = Map::new();
    if WINDOWS {
        for agent in agenci {
            let mut wpis = Map::new();
            wpis.insert(
                "terminal.shell_init_files".to_owned(),
                Value::Array(vec![Value::String(tekst(&plik_powloki(u, agent)))]),
            );
            profile.insert(agent.clone(), Value::Object(wpis));
        }
    }
    let telefon = z.telefon_klucze_profili(u, agenci)?;
    let telefon_mapa = match telefon {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'items'", typ_pythona(&inne)),
            )));
        }
    };
    for (agent, klucze) in telefon_mapa {
        if !profile.contains_key(&agent) {
            profile.insert(agent.clone(), Value::Object(Map::new()));
        }
        if let Some(Value::Object(wpis)) = profile.get_mut(&agent) {
            dodaj_klucze_profilu(wpis, klucze).map_err(E::from)?;
        }
    }
    let mut wszystkie = match z.klucze_wszystkich()? {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(&inne)),
            )));
        }
    };
    let local = z.local_ai_klucze(u)?;
    let local_mapa = match local {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(&inne)),
            )));
        }
    };
    for (k, v) in local_mapa {
        wszystkie.insert(k, v);
    }
    let mut wynik = Map::new();
    wynik.insert("wersja".to_owned(), Value::Number(1.into()));
    wynik.insert("wszystkie".to_owned(), Value::Object(wszystkie));
    wynik.insert("profile".to_owned(), Value::Object(profile));
    Ok(Value::Object(wynik))
}

/// Windows: pliki powłoki profili i katalogi, na które wskazują (Codex CLI wymaga CODEX_HOME).
pub fn przygotuj_powloki<E: From<Blad>, Z: ZaleznosciHermes<E>>(
    u: &Uklad,
    agenci: &[String],
    z: &mut Z,
) -> Result<(), E> {
    if !WINDOWS {
        return Ok(());
    }
    for agent in agenci {
        let home = zlacz_wiele(&u.dane, &["profiles", agent.as_str()]);
        if home.is_dir() {
            let dom = zlacz(&home, "home");
            z.przygotuj_powloke(u, agent, &dom)?;
        }
    }
    Ok(())
}

/// Nakładka prywatna tej instalacji: JARVO_NAKLADKA albo `<root>/nakladka`. Gdy jest repo git, najpierw
/// `git pull --ff-only`, najlepiej jak się da: błąd idzie do logu i nie zatrzymuje instalacji.
pub fn nakladka_floty<E: From<Blad>>(
    u: &Uklad,
    env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    czas_pull: f64,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Option<PathBuf>, E> {
    let env_mapa: HashMap<String, OsString> = env.iter().map(|(k, v)| (k.clone(), OsString::from(v))).collect();
    let n = sciezki::nakladka(u, &env_mapa).map_err(E::from)?;
    let Some(n) = n else {
        return Ok(None);
    };
    log(&format!("Nakładka prywatna: {}", tekst(&n)))?;
    if n.join(".git").exists() {
        let path_env = env.iter().find(|(k, _)| k == "PATH").map(|(_, v)| OsString::from(v));
        let git = sys::ktory(OsStr::new("git"), path_env.as_deref());
        let Some(git) = git else {
            log("  ! bez gita: nakładka bez git pull")?;
            return Ok(Some(n));
        };
        let git_tekst = git.to_string_lossy().into_owned();
        let argv = vec![
            git_tekst,
            "-C".to_owned(),
            tekst(&n),
            "pull".to_owned(),
            "--ff-only".to_owned(),
            "--quiet".to_owned(),
        ];
        let mut env_git = env.to_vec();
        ustaw_env(&mut env_git, "GIT_TERMINAL_PROMPT", "0");
        match uruchom_przechwyc(&argv, None, &env_git, czas_pull, przerwanie) {
            Ok(w) => {
                if w.przekroczono {
                    let czas_tekst = format_float_python(czas_pull);
                    let komunikat = komunikat_timeout(&argv, &czas_tekst);
                    log(&format!("  ! git pull nakładki: {komunikat}; buduję to, co jest"))?;
                } else if w.kod != 0 {
                    let wyjscie = if !w.stderr.is_empty() { &w.stderr } else { &w.stdout };
                    let dekodowane = przenosne::nowe_linie(&String::from_utf8_lossy(wyjscie)).into_owned();
                    let przyciete = sys::py_strip(&dekodowane);
                    let znaki: Vec<char> = przyciete.chars().collect();
                    let start = znaki.len().saturating_sub(300);
                    let koncowka: String = znaki[start..].iter().collect();
                    log(&format!(
                        "  ! git pull nakładki (kod {}): {koncowka}; buduję to, co jest",
                        w.kod
                    ))?;
                }
            }
            Err(blad) => {
                if blad
                    .zrodlo_systemu()
                    .is_some_and(|e| e.kind() == io::ErrorKind::Interrupted)
                {
                    return Err(E::from(blad));
                }
                log(&format!("  ! git pull nakładki: {blad}; buduję to, co jest"))?;
            }
        }
    }
    Ok(Some(n))
}

/// Build profili do `<root>/build` i instalacja floty w `<dane>`. Zwraca podsumowanie install_fleet.py z polem
/// `build`; BladFloty, gdy któryś krok się nie uda.
pub fn zainstaluj_flote<E: From<Blad>, Z: ZaleznosciFloty<E>>(
    u: &Uklad,
    _env: &[(String, String)],
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    opcje: &OpcjeFloty,
    z: &mut Z,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<Value, E> {
    let app = z.katalog_kodu(u)?;
    let (checkout, python) = z.python_hermesa(u)?;
    for k in [&u.build, &u.cache, &u.stan, &u.dane] {
        fs::create_dir_all(sys::pathlib(k.as_os_str())).map_err(|e| E::from(Blad::systemu(e, k)))?;
    }
    let mut e = z.env_podprocesu(u, &python)?;
    let n = z.nakladka_floty(u, &e, log, przerwanie)?;
    if let Some(n) = n {
        ustaw_env(&mut e, NAKLADKA_ENV, &n);
    }
    let jd = jarvo_dane(u);
    let agenci_dir = zlacz(&jd, "agenci");
    if zlacz(&agenci_dir, "fleet.yaml").is_file() {
        ustaw_env(&mut e, AGENCI_ENV, &tekst(&agenci_dir));
    }
    let py_floty = z.python_floty(u, &python)?;
    let build_py = zlacz_wiele(&app, &["scripts", "build.py"]);
    let install_py = zlacz_wiele(&app, &["scripts", "install_fleet.py"]);
    if !build_py.is_file() || !install_py.is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "{} nie ma scripts/build.py i scripts/install_fleet.py: to nie jest kod Jarva.",
                tekst(&app)
            ),
        )));
    }
    log(&format!("Build floty: {}", tekst(&u.build)))?;
    let znane = z.opcje_buildu(&python, &build_py, &e, &app)?;
    let (mut argv, uzyte, brak) = z.argv_buildu(u, &app, &checkout, &python, &py_floty, &znane)?;
    if !brak.is_empty() {
        log(&format!(
            "  ! ta wersja build.py nie zna opcji dla tokenów {}: w buildzie zostają ich wartości kontenerowe \
             (np. /opt/data)",
            brak.join(", ")
        ))?;
    }
    if !opcje.bez_zrodel.is_empty() && znane.contains(OPCJA_BEZ_ZRODLA) {
        for zrodlo in &opcje.bez_zrodel {
            argv.push(OPCJA_BEZ_ZRODLA.to_owned());
            argv.push(zrodlo.clone());
        }
    } else if !opcje.bez_zrodel.is_empty() {
        log(&format!(
            "  ! ta wersja build.py nie zna {OPCJA_BEZ_ZRODLA}: buduję wszystkie skille"
        ))?;
    }
    let start = Instant::now();
    let czas_buildu_limit = z.czas_buildu();
    let (blad_kodu, kod_tekst, ogon) = z.strumien(
        &WywolanieStrumienia {
            argv: &argv,
            cwd: &app,
            env: &e,
            czas: czas_buildu_limit,
            wciecie: None,
            opis_ciszy: Some("pierwszy build pobiera źródła skilli, ok. 0,1 GB"),
        },
        log,
        przerwanie,
    )?;
    let czas_buildu = zaokraglij_1(start.elapsed().as_secs_f64());
    if blad_kodu || !zlacz(&u.build, "BUILD.json").is_file() {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "build floty nie przeszedł (kod {kod_tekst}):\n{}",
                ostatnie_linie(&ogon)
            ),
        )));
    }
    let pierwsza = match opcje.pierwsza {
        Some(p) => p,
        None => z.pierwsza_instalacja(u)?,
    };
    log(&format!(
        "Instalacja floty{}",
        if pierwsza { " (pierwsza)" } else { "" }
    ))?;
    let podsumowanie = zlacz(&u.stan, "flota.json");
    match fs::remove_file(&podsumowanie) {
        Ok(()) => {}
        Err(blad) if blad.kind() == io::ErrorKind::NotFound => {}
        Err(blad) => return Err(E::from(Blad::systemu(blad, &podsumowanie))),
    }
    let agenci = z.agenci_buildu(u)?;
    let ustawienia = zlacz(&u.stan, USTAWIENIA_PROFILI);
    let wartosc_ustawien = z.ustawienia_profili(u, &agenci)?;
    let tresc = format!("{}\n", dumps_py(&wartosc_ustawien, 0));
    let obecna = if ustawienia.is_file() {
        Some(przenosne::czytaj_tekst(&ustawienia, Kodowanie::Utf8, 10).map_err(E::from)?)
    } else {
        None
    };
    if obecna.as_deref() != Some(tresc.as_str()) {
        przenosne::zapisz_atomowo(&ustawienia, tresc.as_bytes(), None, 20).map_err(E::from)?;
    }
    let start_instalacji = Instant::now();
    let argv_instalacji = z.argv_instalacji(u, &app, &python, pierwsza, opcje.wznow_rutyny, Some(&ustawienia))?;
    let czas_instalacji_limit = z.czas_instalacji();
    let (blad_instalacji, kod_instalacji_tekst, ogon_instalacji) = z.strumien(
        &WywolanieStrumienia {
            argv: &argv_instalacji,
            cwd: &u.dane,
            env: &e,
            czas: czas_instalacji_limit,
            wciecie: Some("  "),
            opis_ciszy: None,
        },
        log,
        przerwanie,
    )?;
    let wynik = srodowisko::wczytaj_json(&podsumowanie);
    let pusty = match &wynik {
        Value::Object(mapa) => mapa.is_empty(),
        _ => true,
    };
    if blad_instalacji || pusty {
        return Err(E::from(Blad::komunikat(
            Rodzaj::Flota,
            format!(
                "instalacja floty nie przeszła (kod {kod_instalacji_tekst}):\n{}",
                ostatnie_linie(&ogon_instalacji)
            ),
        )));
    }
    let agenci_wynik = match wynik.get("agenci") {
        Some(v) if prawdziwa(v) => match lista_tekstow_json(v) {
            Some(lista) => lista,
            None => {
                return Err(E::from(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(v)),
                )));
            }
        },
        _ => agenci.clone(),
    };
    z.przygotuj_powloki(u, &agenci_wynik)?;
    let lekki = z.lekki_profil_zapewnij(u)?;
    let lekki_mapa = match &lekki {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(E::from(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
            )));
        }
    };
    let zmieniony = lekki_mapa.get("zmieniony").is_some_and(prawdziwa);
    if zmieniony {
        let profil = match lekki_mapa.get("profil") {
            Some(v) => tekst_pythona(v),
            None => {
                return Err(E::from(Blad::komunikat(Rodzaj::BrakKlucza, "profil")));
            }
        };
        log(&format!("  + profil lekki: {profil}"))?;
    }
    let tokeny = z.wartosci_tokenow(u, &app, &py_floty)?;
    let mut mapa_buildu = Map::new();
    mapa_buildu.insert("katalog".to_owned(), Value::String(as_posix(&u.build)));
    let mut mapa_uzytych = Map::new();
    for (token, opcja) in uzyte {
        mapa_uzytych.insert(token, Value::String(opcja));
    }
    mapa_buildu.insert("opcje".to_owned(), Value::Object(mapa_uzytych));
    mapa_buildu.insert(
        "bez_opcji".to_owned(),
        Value::Array(brak.into_iter().map(Value::String).collect()),
    );
    mapa_buildu.insert("czas_s".to_owned(), liczba_f64(czas_buildu));
    mapa_buildu.insert("tokeny".to_owned(), tokeny);
    let Value::Object(mut wynik_mapa) = wynik else {
        return Err(E::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "podsumowanie floty: oczekiwano słownika",
        )));
    };
    wynik_mapa.insert("build".to_owned(), Value::Object(mapa_buildu));
    wynik_mapa.insert(
        "czas_instalacji_s".to_owned(),
        liczba_f64(zaokraglij_1(start_instalacji.elapsed().as_secs_f64())),
    );
    wynik_mapa.insert("pierwsza".to_owned(), Value::Bool(pierwsza));
    Ok(Value::Object(wynik_mapa))
}

/// Nazwy usług nadzorcy do restartu po instalacji floty (kolejność startu nadzorcy: brama, potem panel).
pub fn uslugi_do_restartu(wynik: &Value) -> Vec<String> {
    let mapa = match wynik {
        Value::Object(mapa) => Some(mapa),
        _ => None,
    };
    let mut lista = Vec::new();
    for (nazwa, pole) in [("brama", "restart_bramy"), ("panel", "restart_panelu")] {
        if mapa.and_then(|m| m.get(pole)).is_some_and(prawdziwa) {
            lista.push(nazwa.to_owned());
        }
    }
    lista
}

/// Po restarcie panelu: zapis odcisku wtyczek, z którymi wstał (`<dane>/plugins/.odcisk-panelu`). True = zapisano;
/// pusty odcisk niczego nie zapisuje.
pub fn potwierdz_restart_panelu(u: &Uklad, odcisk: &str) -> Result<bool, Blad> {
    let odcisk = sys::py_strip(odcisk);
    if !waliduj_odcisk(odcisk) {
        return Ok(false);
    }
    let cel = zlacz_wiele(&u.dane, &["plugins", ZNACZNIK_PANELU]);
    match przenosne::czytaj_tekst(&cel, Kodowanie::Utf8, 10) {
        Ok(obecny) => {
            if sys::py_strip(&obecny) == odcisk {
                return Ok(false);
            }
        }
        Err(Blad::System { .. }) => {}
        Err(blad) => return Err(blad),
    }
    let tresc = format!("{odcisk}\n");
    przenosne::zapisz_atomowo(&cel, tresc.as_bytes(), None, 20)?;
    Ok(true)
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::path::{Path, PathBuf};

    use serde_json::json;

    use super::*;
    use crate::testowe::Katalog;

    fn uklad(t: &Katalog, nazwa: &str) -> Uklad {
        let root = t.sciezka().join(nazwa);
        let p = |n: &str| root.join(n);
        Uklad {
            root: root.clone(),
            program: p("program"),
            dane: p("dane"),
            stan: p("stan"),
            logi: p("logi"),
            cache: p("cache"),
            build: p("build"),
        }
    }

    fn pisz(p: &Path, tresc: &str) {
        if let Some(r) = p.parent() {
            fs::create_dir_all(r).unwrap();
        }
        fs::write(p, tresc).unwrap();
    }

    fn pary(env: &[(&str, &str)]) -> Vec<(String, String)> {
        env.iter().map(|(k, v)| ((*k).to_owned(), (*v).to_owned())).collect()
    }

    #[cfg(unix)]
    fn skrypt(t: &Katalog, nazwa: &str, tresc: &str) -> PathBuf {
        use std::os::unix::fs::PermissionsExt;
        let p = t.sciezka().join(nazwa);
        fs::write(&p, tresc).unwrap();
        fs::set_permissions(&p, fs::Permissions::from_mode(0o755)).unwrap();
        p
    }

    struct ProfiliTest {
        telefon: Value,
        local: Value,
    }

    impl ZaleznosciProfili<Blad> for ProfiliTest {
        fn klucze_wszystkich(&mut self) -> Result<Value, Blad> {
            Ok(klucze_wszystkich())
        }

        fn telefon_klucze_profili(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<Value, Blad> {
            Ok(self.telefon.clone())
        }

        fn local_ai_klucze(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.local.clone())
        }
    }

    struct HermesTest {
        wywolania: Vec<(String, PathBuf)>,
    }

    impl ZaleznosciHermes<Blad> for HermesTest {
        fn przygotuj_powloke(&mut self, _u: &Uklad, agent: &str, dom: &Path) -> Result<(), Blad> {
            self.wywolania.push((agent.to_owned(), dom.to_path_buf()));
            Ok(())
        }
    }

    struct FlotyTest {
        app_domyslny: PathBuf,
        env: Vec<(String, String)>,
        lekki: Value,
    }

    impl ZaleznosciFloty<Blad> for FlotyTest {
        fn katalog_kodu(&mut self, u: &Uklad) -> Result<PathBuf, Blad> {
            katalog_kodu(u, &self.app_domyslny)
        }

        fn python_hermesa(&mut self, u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
            python_hermesa(u)
        }

        fn env_podprocesu(&mut self, u: &Uklad, python: &Path) -> Result<Vec<(String, String)>, Blad> {
            Ok(_env(u, &self.env, python))
        }

        fn python_floty(&mut self, u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
            python_floty(u, hermes_py)
        }

        fn opcje_buildu(
            &mut self,
            python: &Path,
            build_py: &Path,
            env: &[(String, String)],
            cwd: &Path,
        ) -> Result<HashSet<String>, Blad> {
            opcje_buildu::<Blad>(python, build_py, env, cwd, &mut || Ok(()))
        }

        fn argv_buildu(
            &mut self,
            u: &Uklad,
            app: &Path,
            checkout: &Path,
            python: &Path,
            py_floty: &Path,
            znane: &HashSet<String>,
        ) -> Result<WynikBuildu, Blad> {
            argv_buildu(u, app, checkout, python, py_floty, znane)
        }

        fn pierwsza_instalacja(&mut self, u: &Uklad) -> Result<bool, Blad> {
            Ok(pierwsza_instalacja(u))
        }

        fn agenci_buildu(&mut self, u: &Uklad) -> Result<Vec<String>, Blad> {
            agenci_buildu(u)
        }

        fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
            let mut z = ProfiliTest {
                telefon: Value::Object(Map::new()),
                local: Value::Object(Map::new()),
            };
            ustawienia_profili(u, agenci, &mut z)
        }

        fn argv_instalacji(
            &mut self,
            u: &Uklad,
            app: &Path,
            python: &Path,
            pierwsza: bool,
            wznow_rutyny: bool,
            ustawienia: Option<&Path>,
        ) -> Result<Vec<String>, Blad> {
            Ok(argv_instalacji(u, app, python, pierwsza, wznow_rutyny, ustawienia))
        }

        fn przygotuj_powloki(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<(), Blad> {
            Ok(())
        }

        fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, Blad> {
            let pary = wartosci_tokenow(u, app, py)?;
            let mut mapa = Map::new();
            for (k, v) in pary {
                mapa.insert(k, Value::String(v));
            }
            Ok(Value::Object(mapa))
        }

        fn lekki_profil_zapewnij(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(self.lekki.clone())
        }

        fn nakladka_floty(
            &mut self,
            u: &Uklad,
            env: &[(String, String)],
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Option<String>, Blad> {
            Ok(nakladka_floty(u, env, log, CZAS_PULL, przerwanie)?.map(|p| tekst(&p)))
        }

        fn strumien(
            &mut self,
            wywolanie: &WywolanieStrumienia<'_>,
            log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(bool, String, Vec<String>), Blad> {
            let styl = StylStrumienia {
                wciecie: wywolanie.wciecie.unwrap_or("    "),
                opis_ciszy: wywolanie.opis_ciszy.unwrap_or(""),
                cisza: CISZA,
            };
            let (kod, ogon) = _strumien(
                wywolanie.argv,
                wywolanie.cwd,
                wywolanie.env,
                log,
                wywolanie.czas,
                styl,
                przerwanie,
            )?;
            Ok((kod != 0, kod.to_string(), ogon))
        }
    }

    #[test]
    fn klucze_wszystkich_i_modele_z_obrazem() {
        let k = klucze_wszystkich();
        assert_eq!(k["updates.check"], json!(false));
        assert_eq!(k["compression.model_thresholds.deepseek"], json!(0.7));
        assert_eq!(k["compression.threshold_tokens"], json!(700000));
        assert_eq!(k["compression.idle_compact_after_seconds"], json!(0));
        assert_eq!(k["compression.proactive_prune_tokens"], json!(0));
        assert_eq!(k["auxiliary.vision.timeout"], json!(45));
        assert_eq!(k["auxiliary.vision.reasoning_effort"], json!("low"));
        assert_eq!(k["tools.tool_search.enabled"], json!("off"));
        assert_eq!(k["approvals.timeout"], json!(86400));
        let modele = &k["providers.commandcode.models"];
        assert_eq!(modele["deepseek/deepseek-v4.1-flash"], json!({"supports_vision": true}));
        assert_eq!(modele["deepseek/deepseek-v4-flash"], json!({"supports_vision": true}));
        assert_eq!(modele["moonshotai/Kimi-K2.6"], json!({"supports_vision": true}));
        assert_eq!(modele["deepseek/deepseek-v4-pro"], json!({"supports_vision": false}));
        let klucze: Vec<&str> = k.as_object().unwrap().keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            [
                "updates.check",
                "compression.model_thresholds.deepseek",
                "compression.threshold_tokens",
                "compression.idle_compact_after_seconds",
                "compression.proactive_prune_tokens",
                "providers.commandcode.models",
                "auxiliary.vision.timeout",
                "auxiliary.vision.reasoning_effort",
                "tools.tool_search.enabled",
                "approvals.timeout",
            ]
        );
    }

    #[test]
    fn env_bez_obcych_i_z_nadpisaniami() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let env = pary(&[
            ("PYTHONPATH", "obcy"),
            ("pythonpath", "obcy2"),
            ("HERMES_YOLO_MODE", "1"),
            ("Inne", "zostaje"),
            ("HERMES_HOME", "zly"),
            ("PATH", "/bin"),
        ]);
        let python = Path::new("/usr/bin/python3");
        let wynik = _env(&u, &env, python);
        let mapa: HashMap<String, String> = wynik.iter().cloned().collect();
        assert_eq!(mapa.get("Inne").map(String::as_str), Some("zostaje"));
        assert_eq!(mapa.get("PATH").map(String::as_str), Some("/bin"));
        assert!(!mapa.contains_key("PYTHONPATH"));
        assert!(!mapa.contains_key("pythonpath"));
        assert!(!mapa.contains_key("HERMES_YOLO_MODE"));
        assert_eq!(
            mapa.get("HERMES_HOME").map(String::as_str),
            Some(tekst(&sys::pathlib(u.dane.as_os_str())).as_str())
        );
        assert_eq!(
            mapa.get("JARVO_HERMES_PYTHON").map(String::as_str),
            Some(tekst(python).as_str())
        );
        assert_eq!(
            mapa.get("HERMES_INSTALL_STATE_DIR").map(String::as_str),
            Some(tekst(&srodowisko::stan_pm(&u)).as_str())
        );
        assert_eq!(mapa.get("PYTHONUTF8").map(String::as_str), Some("1"));
        assert_eq!(mapa.get("PYTHONIOENCODING").map(String::as_str), Some("utf-8"));
        assert_eq!(mapa.get("NO_COLOR").map(String::as_str), Some("1"));
        let hermes_home: Vec<&String> = wynik
            .iter()
            .filter(|(k, _)| k.eq_ignore_ascii_case("HERMES_HOME"))
            .map(|(k, _)| k)
            .collect();
        assert_eq!(hermes_home.len(), 1);
        let ostatnie: Vec<&str> = wynik.iter().rev().take(6).map(|(k, _)| k.as_str()).rev().collect();
        assert_eq!(
            ostatnie,
            [
                "HERMES_HOME",
                "JARVO_HERMES_PYTHON",
                "HERMES_INSTALL_STATE_DIR",
                "PYTHONUTF8",
                "PYTHONIOENCODING",
                "NO_COLOR",
            ]
        );
    }

    #[test]
    fn system_instalacji() {
        let oczekiwany = if WINDOWS {
            "windows"
        } else if MACOS {
            "macos"
        } else {
            "linux"
        };
        assert_eq!(system(), oczekiwany);
    }

    #[test]
    fn katalog_kodu_z_current_json_albo_app() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let domyslny = t.sciezka().join("domyslny");
        assert_eq!(katalog_kodu(&u, &domyslny).unwrap(), domyslny);
        let app = t.sciezka().join("app");
        pisz(&app.join("scripts").join("build.py"), "# build\n");
        pisz(
            &u.program.join("current.json"),
            &json!({"app": app.to_string_lossy()}).to_string(),
        );
        assert_eq!(katalog_kodu(&u, &domyslny).unwrap(), app);
        fs::remove_file(app.join("scripts").join("build.py")).unwrap();
        assert_eq!(katalog_kodu(&u, &domyslny).unwrap(), domyslny);
        pisz(&u.program.join("current.json"), "{}");
        assert_eq!(katalog_kodu(&u, &domyslny).unwrap(), domyslny);
        pisz(&u.program.join("current.json"), &json!({"app": 5}).to_string());
        let blad = katalog_kodu(&u, &domyslny).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'int'")
        ));
    }

    #[test]
    fn python_hermesa_i_braki() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let blad = python_hermesa(&u).unwrap_err();
        let tekst_bledu = blad.to_string();
        assert!(tekst_bledu.contains("Nie ma zainstalowanego Hermesa"));
        assert!(tekst_bledu.contains("current.json") && tekst_bledu.contains("jarvo instaluj"));
        let checkout = t.sciezka().join("hermes");
        pisz(&u.program.join("current.json"), &json!({"hermes": 5}).to_string());
        let blad = python_hermesa(&u).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'int'")
        ));
        pisz(
            &u.program.join("current.json"),
            &json!({"hermes": checkout.to_string_lossy()}).to_string(),
        );
        let blad = python_hermesa(&u).unwrap_err();
        assert!(blad.to_string().contains("Brak Pythona Hermesa"));
        let python = srodowisko::hermes_python(&checkout);
        pisz(&python, "atrapa");
        let (zwrot_checkout, zwrot_python) = python_hermesa(&u).unwrap();
        assert_eq!(zwrot_checkout, checkout);
        assert_eq!(zwrot_python, python);
    }

    #[test]
    fn python_floty_i_kod_floty_ze_stalymi_sciezkami() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let hermes_py = t.sciezka().join("hermes-python");
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), hermes_py);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": 5}}).to_string(),
        );
        let blad = python_floty(&u, &hermes_py).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'int'")
        ));
        let venv = u.program.join("venvs").join("narzedzia-aaaaaaaaaaaa");
        let python = if WINDOWS {
            venv.join("Scripts").join("python.exe")
        } else {
            venv.join("bin").join("python")
        };
        pisz(&python, "atrapa");
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), python);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": t.sciezka().join("nie-ma").to_string_lossy()}}).to_string(),
        );
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), hermes_py);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        let link = u.program.join("venvs").join("narzedzia");
        przenosne::ustaw_dowiazanie(&link, &venv).unwrap();
        let rel = if WINDOWS {
            link.join("Scripts").join("python.exe")
        } else {
            link.join("bin").join("python")
        };
        assert_eq!(python_floty(&u, &hermes_py).unwrap(), rel);
        let app = t.sciezka().join("app");
        fs::create_dir_all(&app).unwrap();
        assert_eq!(kod_floty(&u, &app).unwrap(), app);
        let kod_link = u.program.join("app").join("current");
        przenosne_ustaw(&kod_link, &app);
        assert_eq!(kod_floty(&u, &app).unwrap(), kod_link);
    }

    fn przenosne_ustaw(link: &Path, cel: &Path) {
        if let Some(r) = link.parent() {
            fs::create_dir_all(r).unwrap();
        }
        przenosne::ustaw_dowiazanie(link, cel).unwrap();
    }

    #[test]
    fn wartosci_tokenow_i_cudzyslow_py() {
        let t = Katalog::nowy();
        let u = uklad(&t, "Jarvo Ż");
        let app = sys::pathlib(t.sciezka().join("app").as_os_str());
        let py_zwykle = t.sciezka().join("py").join("python3");
        let pary = wartosci_tokenow(&u, &app, &py_zwykle).unwrap();
        let mapa: HashMap<String, String> = pary.iter().cloned().collect();
        assert!(mapa.values().all(|v| !v.contains('\\')));
        assert_eq!(
            mapa.get("DATA_DIR").map(String::as_str),
            Some(as_posix(&u.dane).as_str())
        );
        assert_eq!(
            mapa.get("JARVO_DIR").map(String::as_str),
            Some(as_posix(&jarvo_dane(&u)).as_str())
        );
        assert!(mapa["INBOX_DIR"].ends_with("/dane/jarvo/inbox"));
        assert!(mapa["BIN_DIR"].ends_with("/program/bin-floty"));
        assert!(mapa["TOOLS_DIR"].ends_with("/program/narzedzia-floty"));
        assert_eq!(
            mapa.get("BUILD_DIR").map(String::as_str),
            Some(as_posix(&u.build).as_str())
        );
        assert_eq!(mapa.get("PY").map(String::as_str), Some(as_posix(&py_zwykle).as_str()));
        let py_polski = t.sciezka().join("Michał Żółć").join("python.exe");
        let pary2 = wartosci_tokenow(&u, &app, &py_polski).unwrap();
        let mapa2: HashMap<String, String> = pary2.iter().cloned().collect();
        assert_eq!(
            mapa2.get("PY").map(String::as_str),
            Some(format!("\"{}\"", as_posix(&py_polski)).as_str())
        );
        let klucze: Vec<&str> = pary.iter().map(|(k, _)| k.as_str()).collect();
        assert_eq!(
            klucze,
            [
                "DATA_DIR",
                "JARVO_DIR",
                "KNOWLEDGE_DIR",
                "MISSIONS_DIR",
                "WORKSPACES_DIR",
                "INBOX_DIR",
                "REPO_DIR",
                "BUILD_DIR",
                "TOOLS_DIR",
                "BIN_DIR",
                "PY",
            ]
        );
    }

    #[test]
    fn argv_buildu_z_znanymi_opcjami() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = sys::pathlib(t.sciezka().join("app").as_os_str());
        let checkout = t.sciezka().join("hermes");
        let python = t.sciezka().join("python");
        let py_floty = t.sciezka().join("py-floty");
        pisz(
            &jarvo_dane(&u).join("konfig").join("jarvo.env"),
            "TELEGRAM_OWNER_ID=1\n",
        );
        let znane: HashSet<String> = ["--uklad", "--system", "--dane", "--repo-dir", "--py"]
            .into_iter()
            .map(str::to_owned)
            .collect();
        let (argv, uzyte, brak) = argv_buildu(&u, &app, &checkout, &python, &py_floty, &znane).unwrap();
        let wartosc = |opcja: &str| -> String {
            let i = argv.iter().position(|x| x == opcja).unwrap();
            argv[i + 1].clone()
        };
        assert_eq!(argv[0], tekst(&python));
        assert_eq!(argv[1], "-P");
        assert_eq!(argv[2], tekst(&app.join("scripts").join("build.py")));
        assert_eq!(wartosc("--hermes-src"), tekst(&checkout));
        assert_eq!(wartosc("--out"), tekst(&u.build));
        assert_eq!(wartosc("--cache"), tekst(&u.cache.join("build")));
        assert_eq!(wartosc("--runtime-build-dir"), as_posix(&u.build));
        assert_eq!(
            wartosc("--wybor-modelu"),
            tekst(&jarvo_dane(&u).join("state").join("dostawca-modeli.json"))
        );
        assert_eq_env_file(&argv, &jarvo_dane(&u).join("konfig").join("jarvo.env"));
        assert_eq!(wartosc("--uklad"), "natywny");
        assert_eq!(wartosc("--system"), system());
        assert_eq!(wartosc("--dane"), as_posix(&u.dane));
        assert_eq!(wartosc("--repo-dir"), as_posix(&app));
        assert_eq!(wartosc("--py"), as_posix(&py_floty));
        assert_eq!(
            uzyte,
            [
                ("DATA_DIR".to_owned(), "--dane".to_owned()),
                ("REPO_DIR".to_owned(), "--repo-dir".to_owned()),
                ("PY".to_owned(), "--py".to_owned()),
            ]
        );
        assert_eq!(brak, ["TOOLS_DIR".to_owned(), "BIN_DIR".to_owned()]);
        let znane2: HashSet<String> = ["--repo", "--python-floty"].into_iter().map(str::to_owned).collect();
        let (argv2, uzyte2, brak2) = argv_buildu(&u, &app, &checkout, &python, &py_floty, &znane2).unwrap();
        assert_eq!(
            argv2[argv2.iter().position(|x| x == "--repo").unwrap() + 1],
            as_posix(&app)
        );
        assert_eq!(
            argv2[argv2.iter().position(|x| x == "--python-floty").unwrap() + 1],
            as_posix(&py_floty)
        );
        assert_eq!(uzyte2.len(), 2);
        assert_eq!(
            brak2,
            ["DATA_DIR".to_owned(), "TOOLS_DIR".to_owned(), "BIN_DIR".to_owned(),]
        );
    }

    fn assert_eq_env_file(argv: &[String], konfig: &Path) {
        let i = argv.iter().position(|x| x == "--env-file").unwrap();
        assert_eq!(argv[i + 1], tekst(konfig));
    }

    #[test]
    fn tokeny_i_argv_przez_stale_sciezki() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app").join("aaaaaaaaaaaa");
        fs::create_dir_all(&app).unwrap();
        let venv = u.program.join("venvs").join("narzedzia-aaaaaaaaaaaa");
        let python = if WINDOWS {
            venv.join("Scripts").join("python.exe")
        } else {
            venv.join("bin").join("python")
        };
        pisz(&python, "atrapa");
        let link_kodu = u.program.join("app").join("current");
        let link_venv = u.program.join("venvs").join("narzedzia");
        przenosne_ustaw(&link_kodu, &app);
        przenosne_ustaw(&link_venv, &venv);
        pisz(
            &u.stan.join("narzedzia.json"),
            &json!({"venv-narzedzia": {"python": python.to_string_lossy()}}).to_string(),
        );
        let hermes_py = t.sciezka().join("hermes-python");
        let py = python_floty(&u, &hermes_py).unwrap();
        assert_eq!(
            py,
            if WINDOWS {
                link_venv.join("Scripts").join("python.exe")
            } else {
                link_venv.join("bin").join("python")
            }
        );
        let tokeny = wartosci_tokenow(&u, &app, &py).unwrap();
        let mapa: HashMap<String, String> = tokeny.iter().cloned().collect();
        assert_eq!(
            mapa.get("REPO_DIR").map(String::as_str),
            Some(as_posix(&link_kodu).as_str())
        );
        assert_eq!(mapa.get("PY").map(String::as_str), Some(as_posix(&py).as_str()));
        let znane: HashSet<String> = ["--repo-dir", "--py"].into_iter().map(str::to_owned).collect();
        let (argv, _, _) = argv_buildu(&u, &app, t.sciezka(), &hermes_py, &py, &znane).unwrap();
        assert_eq!(
            argv[argv.iter().position(|x| x == "--repo-dir").unwrap() + 1],
            as_posix(&link_kodu)
        );
        assert_eq!(argv[argv.iter().position(|x| x == "--py").unwrap() + 1], as_posix(&py));
        assert!(tokeny.iter().all(|(_, v)| !v.contains("aaaaaaaaaaaa")));
        assert!(argv[3..].iter().all(|x| !x.contains("aaaaaaaaaaaa")));
    }

    #[test]
    fn argv_instalacji_sekrety_i_opcje() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app");
        let python = t.sciezka().join("python");
        let ustawienia = u.stan.join("x.json");
        let argv = argv_instalacji(&u, &app, &python, false, false, None);
        assert_eq!(argv[0], tekst(&python));
        assert_eq!(argv[1], "-P");
        assert_eq!(argv[2], tekst(&app.join("scripts").join("install_fleet.py")));
        let wartosc = |opcja: &str| -> String {
            let i = argv.iter().position(|x| x == opcja).unwrap();
            argv[i + 1].clone()
        };
        assert_eq!(wartosc("--dane"), tekst(&u.dane));
        assert_eq!(wartosc("--build"), tekst(&u.build));
        assert_eq!(wartosc("--repo"), tekst(&app));
        assert_eq!(wartosc("--narzedzia"), tekst(&u.program.join("narzedzia-floty")));
        assert_eq!(wartosc("--hermes-python"), tekst(&python));
        assert_eq!(wartosc("--podsumowanie"), tekst(&u.stan.join("flota.json")));
        assert!(argv.contains(&"--bez-sekretow".to_owned()));
        assert!(!argv.contains(&"--first-run".to_owned()));
        assert!(!argv.contains(&"--resume-cron".to_owned()));
        assert!(!argv.contains(&"--ustawienia-profili".to_owned()));
        let argv2 = argv_instalacji(&u, &app, &python, true, true, Some(&ustawienia));
        assert!(argv2.contains(&"--first-run".to_owned()));
        assert!(argv2.contains(&"--resume-cron".to_owned()));
        assert_eq!(
            argv2[argv2.iter().position(|x| x == "--ustawienia-profili").unwrap() + 1],
            tekst(&ustawienia)
        );
        let konfig = jarvo_dane(&u).join("konfig");
        pisz(&konfig.join("host.env"), "X=1\n");
        let argv3 = argv_instalacji(&u, &app, &python, false, false, None);
        assert_eq!(
            argv3[argv3.iter().position(|x| x == "--sekrety").unwrap() + 1],
            tekst(&konfig)
        );
        assert!(!argv3.contains(&"--bez-sekretow".to_owned()));
    }

    #[test]
    fn pierwsza_instalacja_i_agenci_buildu() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert!(pierwsza_instalacja(&u));
        pisz(
            &u.dane.join("profiles").join(ORKIESTRATOR).join("distribution.yaml"),
            "name: jarvo\n",
        );
        assert!(!pierwsza_instalacja(&u));
        assert!(agenci_buildu(&u).unwrap().is_empty());
        pisz(&u.build.join("BUILD.json"), "zly json");
        assert!(agenci_buildu(&u).unwrap().is_empty());
        pisz(
            &u.build.join("BUILD.json"),
            &json!({"agents": [{"agent": "jarvo"}, {"agent": "jarvo-web"}, {"brak": "x"}, "zly", {"agent": ""}, {"agent": 5}]})
                .to_string(),
        );
        assert_eq!(agenci_buildu(&u).unwrap(), ["jarvo", "jarvo-web", "5"]);
        pisz(&u.build.join("BUILD.json"), &json!({"agents": 5}).to_string());
        let blad = agenci_buildu(&u).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst == "'int' object is not iterable"
        ));
    }

    #[test]
    fn plik_powloki_i_ustawienia_profili() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert_eq!(plik_powloki(&u, "jarvo"), u.stan.join("powloka").join("jarvo.sh"));
        let agenci = vec!["jarvo".to_owned()];
        let mut z = ProfiliTest {
            telefon: Value::Object(Map::new()),
            local: Value::Object(Map::new()),
        };
        let ust = ustawienia_profili(&u, &agenci, &mut z).unwrap();
        assert_eq!(ust["wersja"], json!(1));
        assert_eq!(ust["wszystkie"], klucze_wszystkich());
        if WINDOWS {
            assert_eq!(
                ust["profile"]["jarvo"]["terminal.shell_init_files"],
                json!([tekst(&plik_powloki(&u, "jarvo"))])
            );
        } else {
            assert_eq!(ust["profile"], json!({}));
        }
        let mut z2 = ProfiliTest {
            telefon: json!({"jarvo": {"mcp_servers.phone": {"enabled": true}}}),
            local: json!({"providers.local-ai": {"enabled": false}}),
        };
        let ust2 = ustawienia_profili(&u, &agenci, &mut z2).unwrap();
        assert_eq!(ust2["wszystkie"]["providers.local-ai"], json!({"enabled": false}));
        assert_eq!(ust2["profile"]["jarvo"]["mcp_servers.phone"], json!({"enabled": true}));
        if WINDOWS {
            assert!(ust2["profile"]["jarvo"]["terminal.shell_init_files"].is_array());
        }
        let klucze: Vec<&str> = ust2["wszystkie"]
            .as_object()
            .unwrap()
            .keys()
            .map(String::as_str)
            .collect();
        assert_eq!(klucze.last().copied(), Some("providers.local-ai"));
    }

    #[test]
    fn przygotuj_powloki_na_systemie() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let dom = u.dane.join("profiles").join("jarvo").join("home");
        fs::create_dir_all(&dom).unwrap();
        let agenci = vec!["jarvo".to_owned(), "brak".to_owned()];
        let mut z = HermesTest { wywolania: Vec::new() };
        przygotuj_powloki(&u, &agenci, &mut z).unwrap();
        if WINDOWS {
            assert_eq!(z.wywolania, [("jarvo".to_owned(), dom)]);
        } else {
            assert!(z.wywolania.is_empty());
        }
    }

    #[test]
    fn nakladka_floty_bez_nakladki_i_bez_gita() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &pary(&[]), &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), None);
        assert!(logi.is_empty());
        let inna = t.sciezka().join("inna-nakladka");
        let inna_tekst = inna.to_string_lossy().into_owned();
        let env = pary(&[("JARVO_NAKLADKA", inna_tekst.as_str())]);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &env, &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), Some(sys::pathlib(inna.as_os_str())));
        assert_eq!(
            logi,
            [format!("Nakładka prywatna: {}", tekst(&sys::pathlib(inna.as_os_str())))]
        );
        let nakladka = u.nakladka_domyslna();
        fs::create_dir_all(nakladka.join(".git")).unwrap();
        let env = pary(&[("PATH", "")]);
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = nakladka_floty(&u, &env, &mut log, CZAS_PULL, &mut || Ok(()));
        assert_eq!(wynik.unwrap(), Some(sys::pathlib(nakladka.as_os_str())));
        assert_eq!(logi[1], "  ! bez gita: nakładka bez git pull");
    }

    #[test]
    fn zaokraglanie_czasu_jak_python() {
        assert_eq!(zaokraglij_1(1.25), 1.2);
        assert_eq!(zaokraglij_1(1.35), 1.4);
        assert_eq!(zaokraglij_1(2.25), 2.2);
        assert_eq!(zaokraglij_1(2.35), 2.4);
        assert_eq!(zaokraglij_1(0.05), 0.1);
        assert_eq!(zaokraglij_1(1.0), 1.0);
    }

    #[cfg(unix)]
    #[test]
    fn strumien_scala_stderr_ze_stdout() {
        let t = Katalog::nowy();
        let prog = skrypt(
            &t,
            "strumien-bledy",
            "#!/bin/sh\nprintf 'pierwsza\\n'\nprintf 'z stderr\\n' >&2\nprintf 'trzecia\\n'\n",
        );
        let argv = vec![tekst(&prog)];
        let cwd = t.sciezka();
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let styl = StylStrumienia {
            wciecie: "",
            opis_ciszy: "",
            cisza: CISZA,
        };
        let (kod, ogon) = _strumien(&argv, cwd, &[], &mut log, 5.0, styl, &mut || Ok(())).unwrap();
        assert_eq!(kod, 0);
        assert_eq!(logi, ["pierwsza", "z stderr", "trzecia"]);
        assert_eq!(ogon, ["pierwsza", "z stderr", "trzecia"]);
    }

    #[cfg(unix)]
    #[test]
    fn strumien_log_ansi_i_ogon() {
        let t = Katalog::nowy();
        let prog = skrypt(
            &t,
            "strumien",
            "#!/bin/sh\nprintf '\\033[31mczerwony\\033[0m\\n\\n'\nfor i in 1 2 3 4 5 6 7 8 9 10 11 12 13; do echo \"linia $i\"; done\n",
        );
        let argv = vec![tekst(&prog)];
        let cwd = t.sciezka();
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let styl = StylStrumienia {
            wciecie: "  ",
            opis_ciszy: "",
            cisza: CISZA,
        };
        let (kod, ogon) = _strumien_test(&argv, cwd, &mut log, 5.0, styl, &mut || Ok(())).unwrap();
        assert_eq!(kod, 0);
        assert!(logi.contains(&"  czerwony".to_owned()));
        assert!(logi.iter().all(|x| !x.contains('\u{1b}')));
        assert!(!logi.iter().any(|x| x.trim().is_empty()));
        assert_eq!(ogon.len(), 12);
        assert_eq!(ogon[0], "linia 2");
        assert_eq!(ogon[11], "linia 13");
    }

    #[cfg(unix)]
    fn _strumien_test(
        argv: &[String],
        cwd: &Path,
        log: &mut dyn FnMut(&str) -> Result<(), Blad>,
        czas: f64,
        styl: StylStrumienia<'_>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<(i32, Vec<String>), Blad> {
        _strumien(argv, cwd, &[], log, czas, styl, przerwanie)
    }

    #[cfg(unix)]
    #[test]
    fn strumien_limit_czasu_i_przerwanie() {
        let t = Katalog::nowy();
        let prog = skrypt(&t, "sen", "#!/bin/sh\nexec sleep 5\n");
        let argv = vec![tekst(&prog)];
        let cwd = t.sciezka();
        let styl = StylStrumienia {
            wciecie: "    ",
            opis_ciszy: "",
            cisza: CISZA,
        };
        let start = Instant::now();
        let mut log = |_t: &str| -> Result<(), Blad> { Ok(()) };
        let (kod, ogon) = _strumien(&argv, cwd, &[], &mut log, 0.1, styl, &mut || Ok(())).unwrap();
        assert_ne!(kod, 0);
        assert_eq!(ogon.last().map(String::as_str), Some("(przerwane po 0 s)"));
        assert!(start.elapsed() < Duration::from_secs(2));
        let start = Instant::now();
        let mut przerwanie = || Err(io::Error::from(io::ErrorKind::Interrupted));
        let blad = _strumien(&argv, cwd, &[], &mut log, 5.0, styl, &mut przerwanie).unwrap_err();
        assert_eq!(
            blad.zrodlo_systemu().map(io::Error::kind),
            Some(io::ErrorKind::Interrupted)
        );
        assert!(start.elapsed() < Duration::from_secs(2));
        let blad = _strumien(&[], cwd, &[], &mut log, 5.0, styl, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Indeks,
                tekst
            } if tekst == "list index out of range"
        ));
        let nie_ma = t.sciezka().join("nie-ma-programu");
        let argv = vec![tekst(&nie_ma)];
        let blad = _strumien(&argv, cwd, &[], &mut log, 5.0, styl, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota,
                tekst
            } if tekst.starts_with("Nie uruchomię nie-ma-programu:")
        ));
        let zly_katalog = t.sciezka().join("nie-ma-katalogu");
        let blad = _strumien(&argv, &zly_katalog, &[], &mut log, 5.0, styl, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota,
                tekst
            } if tekst.contains("nie-ma-katalogu")
        ));
    }

    #[cfg(unix)]
    #[test]
    fn opcje_buildu_z_help() {
        let t = Katalog::nowy();
        let python = skrypt(
            &t,
            "python-help",
            "#!/bin/sh\nprintf 'usage: build.py [-h]\\n\\nBuduje dystrybucje (--repo-dir w opisie to nie opcja)\\n\\noptions:\\n  -h, --help\\n  --out OUT\\n  --hermes-src HERMES_SRC\\n  --cache CACHE\\n  --env-file ENV_FILE\\n  --wybor-modelu WYBOR_MODELU\\n  --runtime-build-dir RUNTIME_BUILD_DIR\\n  -p, --profil PROFIL\\n  --uklad {kontener,natywny}\\n  --dane DANE\\n  --py PY\\n  --bez-zrodla ZRODLO\\n'\n",
        );
        let build_py = t.sciezka().join("build.py");
        let znane = opcje_buildu::<Blad>(&python, &build_py, &[], t.sciezka(), &mut || Ok(())).unwrap();
        for opcja in [
            "--help",
            "--out",
            "--hermes-src",
            "--cache",
            "--env-file",
            "--wybor-modelu",
            "--runtime-build-dir",
            "--profil",
            "--uklad",
            "--dane",
            "--py",
            "--bez-zrodla",
        ] {
            assert!(znane.contains(opcja), "{opcja}");
        }
        assert!(!znane.contains("--repo-dir"));
        let zly = skrypt(
            &t,
            "python-zly",
            "#!/bin/sh\necho 'blad 1'\necho 'blad 2'\necho 'blad 3'\necho 'blad 4'\nexit 2\n",
        );
        let blad = opcje_buildu::<Blad>(&zly, &build_py, &[], t.sciezka(), &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::Flota,
                tekst
            } if tekst == "build.py --help: kod 2: blad 2 / blad 3 / blad 4"
        ));
        let nie_ma = t.sciezka().join("nie-ma-python");
        let blad = opcje_buildu::<Blad>(&nie_ma, &build_py, &[], t.sciezka(), &mut || Ok(())).unwrap_err();
        assert!(blad.to_string().starts_with("build.py --help: "));
    }

    #[test]
    fn potwierdz_restart_panelu_i_uslugi() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        assert!(potwierdz_restart_panelu(&u, "0123456789abcdef").unwrap());
        let cel = u.dane.join("plugins").join(ZNACZNIK_PANELU);
        assert_eq!(fs::read_to_string(&cel).unwrap(), "0123456789abcdef\n");
        assert!(!potwierdz_restart_panelu(&u, "0123456789abcdef").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "../../x").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "0123456789ABCDEF").unwrap());
        assert!(!potwierdz_restart_panelu(&u, "0123456789abcde").unwrap());
        assert_eq!(
            uslugi_do_restartu(&json!({"restart_bramy": true, "restart_panelu": true})),
            ["brama", "panel"]
        );
        assert!(uslugi_do_restartu(&json!({})).is_empty());
        assert_eq!(
            uslugi_do_restartu(&json!({"restart_bramy": 1, "restart_panelu": 0})),
            ["brama"]
        );
        assert!(uslugi_do_restartu(&json!([])).is_empty());
    }

    #[cfg(unix)]
    fn skrypt_pythona_floty(t: &Katalog) -> PathBuf {
        skrypt(
            t,
            "python-floty",
            "#!/bin/sh\n\
             skrypt=\"$2\"\n\
             case \"$skrypt\" in\n\
               *build.py)\n\
                 if [ \"$3\" = \"--help\" ]; then\n\
                   printf 'usage: build.py [-h]\\n\\noptions:\\n  -h, --help\\n  --out OUT\\n  --hermes-src HERMES_SRC\\n  --cache CACHE\\n  --env-file ENV_FILE\\n  --wybor-modelu WYBOR_MODELU\\n  --runtime-build-dir RUNTIME_BUILD_DIR\\n  --uklad {kontener,natywny}\\n  --system {windows,macos,linux}\\n  --dane DANE\\n  --repo-dir REPO_DIR\\n  --tools-dir TOOLS_DIR\\n  --bin-dir BIN_DIR\\n  --py PY\\n'\n\
                   if [ \"${ATRAPA_BEZ:-0}\" = \"1\" ]; then printf '  --bez-zrodla ZRODLO\\n'; fi\n\
                   exit 0\n\
                 fi\n\
                 out=\"\"\n\
                 poprzedni=\"\"\n\
                 for a in \"$@\"; do\n\
                   if [ \"$poprzedni\" = \"--out\" ]; then out=\"$a\"; fi\n\
                   poprzedni=\"$a\"\n\
                 done\n\
                 mkdir -p \"$out\"\n\
                 printf '{\"agents\":[{\"agent\":\"jarvo\"}]}\\n' > \"$out/BUILD.json\"\n\
                 printf 'argv: %s\\n' \"$*\" > \"$out/argv.txt\"\n\
                 printf 'env: %s|%s|%s\\n' \"$HERMES_HOME\" \"$PYTHONPATH\" \"$PYTHONUTF8\" >> \"$out/argv.txt\"\n\
                 echo \"Build gotowy\"\n\
                 exit \"${ATRAPA_KOD_BUILDU:-0}\"\n\
                 ;;\n\
               *install_fleet.py)\n\
                 podsumowanie=\"\"\n\
                 poprzedni=\"\"\n\
                 for a in \"$@\"; do\n\
                   if [ \"$poprzedni\" = \"--podsumowanie\" ]; then podsumowanie=\"$a\"; fi\n\
                   poprzedni=\"$a\"\n\
                 done\n\
                 printf '{\"agenci\":[\"jarvo\"],\"restart_bramy\":true,\"restart_panelu\":false,\"odcisk_panelu\":\"0123456789abcdef\"}\\n' > \"$podsumowanie\"\n\
                 echo \"▶ Katalogi floty\"\n\
                 exit 0\n\
                 ;;\n\
             esac\n\
             exit 7\n",
        )
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_flote_build_i_instalacja() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app");
        pisz(&app.join("scripts").join("build.py"), "# build\n");
        pisz(&app.join("scripts").join("install_fleet.py"), "# install\n");
        let checkout = t.sciezka().join("hermes");
        let python = srodowisko::hermes_python(&checkout);
        pisz(&python, &fs::read_to_string(skrypt_pythona_floty(&t)).unwrap());
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        }
        pisz(
            &u.program.join("current.json"),
            &json!({"app": app.to_string_lossy(), "hermes": checkout.to_string_lossy()}).to_string(),
        );
        let path = std::env::var("PATH").unwrap_or_default();
        let env = pary(&[
            ("PYTHONPATH", "obcy"),
            ("HERMES_YOLO_MODE", "1"),
            ("HERMES_HOME", "zly"),
            ("PATH", path.as_str()),
            ("ATRAPA_BEZ", "1"),
        ]);
        let mut z = FlotyTest {
            app_domyslny: app.clone(),
            env: env.clone(),
            lekki: json!({"zmieniony": false, "profil": "jarvo-lekki"}),
        };
        let opcje = OpcjeFloty::default();
        let mut logi = Vec::new();
        let mut log = |t: &str| -> Result<(), Blad> {
            logi.push(t.to_owned());
            Ok(())
        };
        let wynik = zainstaluj_flote::<Blad, _>(&u, &env, &mut log, &opcje, &mut z, &mut || Ok(())).unwrap();
        assert_eq!(wynik["agenci"], json!(["jarvo"]));
        assert_eq!(wynik["pierwsza"], json!(true));
        assert_eq!(wynik["build"]["katalog"], json!(as_posix(&u.build)));
        assert_eq!(wynik["build"]["bez_opcji"], json!([]));
        let opcje_buildu = wynik["build"]["opcje"].as_object().unwrap();
        assert_eq!(opcje_buildu.len(), 5);
        assert_eq!(opcje_buildu["DATA_DIR"], json!("--dane"));
        assert_eq!(opcje_buildu["PY"], json!("--py"));
        assert_eq!(
            wynik["build"]["tokeny"]["KNOWLEDGE_DIR"],
            json!(as_posix(&jarvo_dane(&u).join("knowledge")))
        );
        assert_eq!(wynik["restart_bramy"], json!(true));
        let zapis = fs::read_to_string(u.build.join("argv.txt")).unwrap();
        let argv_linia = zapis.lines().next().unwrap();
        assert!(argv_linia.contains(&format!("--out {}", tekst(&u.build))));
        assert!(argv_linia.contains(&format!("--runtime-build-dir {}", as_posix(&u.build))));
        assert!(argv_linia.contains(&format!("--py {}", as_posix(&python))));
        assert!(argv_linia.contains("--uklad natywny"));
        assert!(argv_linia.contains(&format!("--system {}", system())));
        assert!(argv_linia.contains(&format!("--repo-dir {}", as_posix(&app))));
        let env_linia = zapis.lines().nth(1).unwrap();
        assert_eq!(
            env_linia,
            format!("env: {}||1", tekst(&sys::pathlib(u.dane.as_os_str())))
        );
        assert!(logi.iter().any(|x| x == &format!("Build floty: {}", tekst(&u.build))));
        assert!(logi.iter().any(|x| x == "    Build gotowy"));
        assert!(logi.iter().any(|x| x == "Instalacja floty (pierwsza)"));
        assert!(logi.iter().any(|x| x == "  ▶ Katalogi floty"));
        let ust_plik = u.stan.join(USTAWIENIA_PROFILI);
        let ust: Value = serde_json_parse(&fs::read_to_string(&ust_plik).unwrap());
        assert_eq!(ust["wersja"], json!(1));
        assert_eq!(ust["wszystkie"], klucze_wszystkich());
        let mut opcje2 = OpcjeFloty {
            pierwsza: Some(false),
            wznow_rutyny: true,
            bez_zrodel: vec!["hyperframes".to_owned(), "claude-seo".to_owned()],
        };
        let mut z2 = FlotyTest {
            app_domyslny: app.clone(),
            env: env.clone(),
            lekki: json!({"zmieniony": true, "profil": "jarvo-lekki"}),
        };
        let mut logi2 = Vec::new();
        let mut log2 = |t: &str| -> Result<(), Blad> {
            logi2.push(t.to_owned());
            Ok(())
        };
        let wynik2 = zainstaluj_flote::<Blad, _>(&u, &env, &mut log2, &opcje2, &mut z2, &mut || Ok(())).unwrap();
        assert_eq!(wynik2["pierwsza"], json!(false));
        assert!(logi2.iter().any(|x| x == "  + profil lekki: jarvo-lekki"));
        let zapis2 = fs::read_to_string(u.build.join("argv.txt")).unwrap();
        let argv2 = zapis2.lines().next().unwrap();
        assert!(argv2.contains("--bez-zrodla hyperframes --bez-zrodla claude-seo"));
        opcje2.pierwsza = Some(false);
        let path = std::env::var("PATH").unwrap_or_default();
        let env_bez = pary(&[("PATH", path.as_str()), ("ATRAPA_BEZ", "0")]);
        let mut z3 = FlotyTest {
            app_domyslny: app.clone(),
            env: env_bez.clone(),
            lekki: json!({"zmieniony": false, "profil": "jarvo-lekki"}),
        };
        let mut logi3 = Vec::new();
        let mut log3 = |t: &str| -> Result<(), Blad> {
            logi3.push(t.to_owned());
            Ok(())
        };
        let _ = zainstaluj_flote::<Blad, _>(&u, &env_bez, &mut log3, &opcje2, &mut z3, &mut || Ok(())).unwrap();
        assert!(
            logi3
                .iter()
                .any(|x| x.contains("nie zna --bez-zrodla: buduję wszystkie skille"))
        );
    }

    fn serde_json_parse(tekst: &str) -> Value {
        serde_json::from_str(tekst).unwrap()
    }

    struct FlotyPodmienione {
        app: PathBuf,
        build_dir: PathBuf,
        stan_dir: PathBuf,
        env: Vec<(String, String)>,
        wywolania: Vec<String>,
        env_strumienia: Vec<Vec<(String, String)>>,
    }

    impl ZaleznosciFloty<Blad> for FlotyPodmienione {
        fn katalog_kodu(&mut self, _u: &Uklad) -> Result<PathBuf, Blad> {
            Ok(self.app.clone())
        }

        fn python_hermesa(&mut self, _u: &Uklad) -> Result<(PathBuf, PathBuf), Blad> {
            let checkout = self.app.join("hermes");
            let python = checkout.join("python");
            Ok((checkout, python))
        }

        fn env_podprocesu(&mut self, u: &Uklad, python: &Path) -> Result<Vec<(String, String)>, Blad> {
            Ok(_env(u, &self.env, python))
        }

        fn python_floty(&mut self, _u: &Uklad, hermes_py: &Path) -> Result<PathBuf, Blad> {
            Ok(hermes_py.to_path_buf())
        }

        fn opcje_buildu(
            &mut self,
            _python: &Path,
            _build_py: &Path,
            _env: &[(String, String)],
            _cwd: &Path,
        ) -> Result<HashSet<String>, Blad> {
            Ok(["--out".to_owned(), "--dane".to_owned(), "--py".to_owned()]
                .into_iter()
                .collect())
        }

        fn argv_buildu(
            &mut self,
            u: &Uklad,
            app: &Path,
            checkout: &Path,
            python: &Path,
            py_floty: &Path,
            znane: &HashSet<String>,
        ) -> Result<WynikBuildu, Blad> {
            argv_buildu(u, app, checkout, python, py_floty, znane)
        }

        fn pierwsza_instalacja(&mut self, _u: &Uklad) -> Result<bool, Blad> {
            Ok(true)
        }

        fn agenci_buildu(&mut self, _u: &Uklad) -> Result<Vec<String>, Blad> {
            Ok(vec!["jarvo".to_owned()])
        }

        fn ustawienia_profili(&mut self, u: &Uklad, agenci: &[String]) -> Result<Value, Blad> {
            let mut z = ProfiliTest {
                telefon: Value::Object(Map::new()),
                local: Value::Object(Map::new()),
            };
            ustawienia_profili(u, agenci, &mut z)
        }

        fn argv_instalacji(
            &mut self,
            u: &Uklad,
            app: &Path,
            python: &Path,
            pierwsza: bool,
            wznow_rutyny: bool,
            ustawienia: Option<&Path>,
        ) -> Result<Vec<String>, Blad> {
            Ok(argv_instalacji(u, app, python, pierwsza, wznow_rutyny, ustawienia))
        }

        fn przygotuj_powloki(&mut self, _u: &Uklad, _agenci: &[String]) -> Result<(), Blad> {
            Ok(())
        }

        fn wartosci_tokenow(&mut self, u: &Uklad, app: &Path, py: &Path) -> Result<Value, Blad> {
            let pary = wartosci_tokenow(u, app, py)?;
            let mut mapa = Map::new();
            for (k, v) in pary {
                mapa.insert(k, Value::String(v));
            }
            Ok(Value::Object(mapa))
        }

        fn lekki_profil_zapewnij(&mut self, _u: &Uklad) -> Result<Value, Blad> {
            Ok(json!({"zmieniony": false, "profil": "jarvo-lekki"}))
        }

        fn nakladka_floty(
            &mut self,
            _u: &Uklad,
            _env: &[(String, String)],
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<Option<String>, Blad> {
            self.wywolania.push("nakladka".to_owned());
            Ok(Some("podmieniona-nakladka".to_owned()))
        }

        fn strumien(
            &mut self,
            wywolanie: &WywolanieStrumienia<'_>,
            _log: &mut dyn FnMut(&str) -> Result<(), Blad>,
            _przerwanie: &mut dyn FnMut() -> io::Result<()>,
        ) -> Result<(bool, String, Vec<String>), Blad> {
            self.env_strumienia.push(wywolanie.env.to_vec());
            let skrypt = wywolanie.argv.get(2).cloned().unwrap_or_default();
            if skrypt.ends_with("build.py") {
                self.wywolania.push(format!(
                    "build:{}:{}",
                    wywolanie.wciecie.unwrap_or("<brak>"),
                    wywolanie.opis_ciszy.unwrap_or("<brak>")
                ));
                pisz(&self.build_dir.join("BUILD.json"), r#"{"agents":[{"agent":"jarvo"}]}"#);
                Ok((false, "0".to_owned(), vec!["gotowe".to_owned()]))
            } else {
                self.wywolania.push(format!(
                    "instalacja:{}:{}",
                    wywolanie.wciecie.unwrap_or("<brak>"),
                    wywolanie.opis_ciszy.unwrap_or("<brak>")
                ));
                pisz(
                    &self.stan_dir.join("flota.json"),
                    r#"{"agenci":["jarvo"],"restart_bramy":true,"restart_panelu":false}"#,
                );
                Ok((false, "0".to_owned(), Vec::new()))
            }
        }
    }

    #[test]
    fn zainstaluj_flote_podmienione_strumien_i_nakladke() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app");
        pisz(&app.join("scripts").join("build.py"), "# build\n");
        pisz(&app.join("scripts").join("install_fleet.py"), "# install\n");
        pisz(&jarvo_dane(&u).join("agenci").join("fleet.yaml"), "agents: []\n");
        let mut z = FlotyPodmienione {
            app: app.clone(),
            build_dir: u.build.clone(),
            stan_dir: u.stan.clone(),
            env: pary(&[("PATH", "/bin")]),
            wywolania: Vec::new(),
            env_strumienia: Vec::new(),
        };
        let mut log = |_t: &str| -> Result<(), Blad> { Ok(()) };
        let wynik =
            zainstaluj_flote::<Blad, _>(&u, &[], &mut log, &OpcjeFloty::default(), &mut z, &mut || Ok(())).unwrap();
        assert_eq!(wynik["agenci"], json!(["jarvo"]));
        assert_eq!(
            z.wywolania,
            [
                "nakladka",
                "build:<brak>:pierwszy build pobiera źródła skilli, ok. 0,1 GB",
                "instalacja:  :<brak>",
            ]
        );
        assert_eq!(z.env_strumienia.len(), 2);
        for env in &z.env_strumienia {
            assert!(
                env.iter()
                    .any(|(k, v)| k == NAKLADKA_ENV && v == "podmieniona-nakladka")
            );
            assert!(env.iter().any(|(k, _)| k == AGENCI_ENV));
        }
    }

    #[cfg(unix)]
    #[test]
    fn zainstaluj_flote_blad_buildu_i_brak_hermesa() {
        let t = Katalog::nowy();
        let u = uklad(&t, "j");
        let app = t.sciezka().join("app");
        pisz(&app.join("scripts").join("build.py"), "# build\n");
        pisz(&app.join("scripts").join("install_fleet.py"), "# install\n");
        let checkout = t.sciezka().join("hermes");
        let python = srodowisko::hermes_python(&checkout);
        pisz(&python, &fs::read_to_string(skrypt_pythona_floty(&t)).unwrap());
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&python, fs::Permissions::from_mode(0o755)).unwrap();
        }
        pisz(
            &u.program.join("current.json"),
            &json!({"app": app.to_string_lossy(), "hermes": checkout.to_string_lossy()}).to_string(),
        );
        let path = std::env::var("PATH").unwrap_or_default();
        let env = pary(&[("PATH", path.as_str()), ("ATRAPA_KOD_BUILDU", "3")]);
        let mut z = FlotyTest {
            app_domyslny: app,
            env: env.clone(),
            lekki: json!({"zmieniony": false, "profil": "jarvo-lekki"}),
        };
        let mut log = |_t: &str| -> Result<(), Blad> { Ok(()) };
        let blad = zainstaluj_flote::<Blad, _>(&u, &env, &mut log, &OpcjeFloty::default(), &mut z, &mut || Ok(()))
            .unwrap_err();
        let tekst_bledu = blad.to_string();
        assert!(tekst_bledu.starts_with("build floty nie przeszedł (kod 3):"));
        assert!(tekst_bledu.contains("    Build gotowy"));
        let t2 = Katalog::nowy();
        let u2 = uklad(&t2, "j");
        let mut z2 = FlotyTest {
            app_domyslny: t2.sciezka().join("app"),
            env: Vec::new(),
            lekki: json!({"zmieniony": false, "profil": "jarvo-lekki"}),
        };
        let mut log2 = |_t: &str| -> Result<(), Blad> { Ok(()) };
        let blad = zainstaluj_flote::<Blad, _>(&u2, &[], &mut log2, &OpcjeFloty::default(), &mut z2, &mut || Ok(()))
            .unwrap_err();
        assert!(blad.to_string().contains("jarvo instaluj"));
    }
}
