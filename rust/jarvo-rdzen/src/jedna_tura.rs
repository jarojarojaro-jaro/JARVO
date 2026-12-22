//! Proces jednej tury obcego silnika (CLI ze strumieniem JSONL) o powierzchni `sesje_omp.Rpc`.
//!
//! `wyslij("prompt")` zapisuje prompt do pliku 0600 i startuje CLI; wątek tłumaczy stdout na wspólny słownik.
//! Stop to SIGINT; proces bez zdarzenia wyniku kończy turę przez `koniec_procesu` (padł albo przerwany).

use std::collections::VecDeque;
use std::ffi::OsString;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStderr, ChildStdout, Command, Stdio};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Map, Value};

use crate::blad::{Blad, Rodzaj};
use crate::fundament::json::{parsuj, prawdziwa, tekst_pythona};
use crate::fundament::proces;
use crate::fundament::sciezka::zlacz;
use crate::fundament::{sen_z_przerwaniem, sprawdz_przerwanie};
use crate::przenosne;
use crate::system;

/// Domyślna etykieta silnika.
pub const ETYKIETA: &str = "?";
/// Proces w osobnej grupie: Stop i zamknięcie sięgają też jego potomków.
pub const NOWA_GRUPA: bool = true;
/// Czas na wyjście procesu w `kod` (sekundy).
pub const CZAS_KOD_S: f64 = 10.0;
/// Czas na spokojne wyjście procesu w `zamknij` (sekundy).
pub const CZAS_ZAMKNIJ_S: f64 = 15.0;
/// Czas po SIGTERM w `zamknij` (sekundy).
pub const CZAS_TERM_S: f64 = 10.0;
/// Czas na dołączenie wątku stderr w `bledy` (sekundy).
pub const CZAS_BLEDY_S: f64 = 2.0;
/// Czas po SIGTERM w `dobij_grupe` (sekundy).
pub const CZAS_DOBIJ_TERM_S: f64 = 2.0;
/// Odstęp sprawdzania grupy procesów w `dobij_grupe` (sekundy).
pub const KROK_DOBIJ_S: f64 = 0.05;
/// Maksymalna liczba linii stderr w ogonie.
pub const STDERR_MAKS: usize = 40;
/// Sygnał Stop tury (POSIX i Windows: 2).
pub const SIGINT: i32 = 2;
/// Sygnał zakończenia procesu (POSIX i Windows: 15).
pub const SIGTERM: i32 = 15;
/// Sygnał wymuszonego zakończenia (POSIX: 9).
pub const SIGKILL: i32 = 9;
/// Czy system ma `killpg` (POSIX).
pub const MA_KILLPG: bool = cfg!(unix);

/// Krok snu w pętli czekania na proces (sekundy).
const KROK_CZEKANIA_S: f64 = 0.01;
/// Krok oczekiwania na linię strumienia (sekundy).
const KROK_LINII_S: f64 = 0.05;

/// Stan jednej tury: numer polecenia, prompt, model, proces i znaczniki.
#[derive(Debug, Clone)]
pub struct Stan {
    pub wznow: String,
    pub model: String,
    pub pid: Option<u32>,
    pub od: f64,
    pub n: u64,
    pub prompt_id: Option<String>,
    pub przerwana: bool,
    pub wynik: bool,
    pub plik: PathBuf,
}

impl Stan {
    /// Stan po utworzeniu obiektu: model z konfiguracji, czas startu i plik promptu w skrzynce.
    pub fn nowy(wznow: String, cfg: &Value, skrzynka: &Path, nazwa: &str) -> Stan {
        Stan {
            wznow,
            model: model_z_cfg(cfg),
            pid: None,
            od: teraz_epoch(),
            n: 0,
            prompt_id: None,
            przerwana: false,
            wynik: false,
            plik: plik_promptu(skrzynka, nazwa),
        }
    }
}

/// `time.time()`.
pub fn teraz_epoch() -> f64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs_f64())
        .unwrap_or(0.0)
}

/// Linia modelu tury: `[Silnik tej tury: <etykieta>[, model <model>]]`.
pub fn linia_modelu(etykieta: &str, model: &str) -> String {
    let mut wynik = format!("[Silnik tej tury: {etykieta}");
    if !model.is_empty() {
        wynik.push_str(", model ");
        wynik.push_str(model);
    }
    wynik.push(']');
    wynik
}

/// Plik promptu w skrzynce: `.prompt-<nazwa>.md`.
pub fn plik_promptu(skrzynka: &Path, nazwa: &str) -> PathBuf {
    zlacz(skrzynka, &format!(".prompt-{nazwa}.md"))
}

/// `str(cfg.get("model") or "")` dla słownika konfiguracji z JSON.
pub fn model_z_cfg(cfg: &Value) -> String {
    match cfg {
        Value::Object(mapa) => match mapa.get("model") {
            Some(v) if prawdziwa(v) => tekst_pythona(v),
            _ => String::new(),
        },
        _ => String::new(),
    }
}

/// `bool(cfg.get("sekrety", True))`.
pub fn sekrety_wlaczone(cfg: &Value) -> bool {
    match cfg {
        Value::Object(mapa) => match mapa.get("sekrety") {
            Some(v) => prawdziwa(v),
            None => true,
        },
        _ => true,
    }
}

/// `int(cfg.get("okno") or 0)` z łapaniem `TypeError` i `ValueError` jak w Pythonie.
pub fn okno(cfg: &Value) -> i64 {
    let Some(v) = cfg.as_object().and_then(|m| m.get("okno")) else {
        return 0;
    };
    if !prawdziwa(v) {
        return 0;
    }
    match v {
        Value::Bool(b) => i64::from(*b),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                i
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).unwrap_or(i64::MAX)
            } else if let Some(f) = n.as_f64() {
                if f.is_finite() { f.trunc() as i64 } else { 0 }
            } else {
                0
            }
        }
        Value::String(s) => parsuj::<i64>(s).unwrap_or(0),
        _ => 0,
    }
}

/// Zapis promptu do pliku 0600 (zapis atomowy, bez zostawiania połowy pliku).
pub fn zapisz_prompt(plik: &Path, tresc: &str) -> Result<(), Blad> {
    przenosne::zapisz_atomowo(plik, tresc.as_bytes(), Some(0o600), 20)
}

/// `Path.unlink(missing_ok=True)`.
pub fn usun_prompt(plik: &Path) -> Result<(), Blad> {
    let p = system::pathlib(plik.as_os_str());
    match przenosne::usun_plik(&p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
        Err(e) => Err(Blad::systemu(e, &p)),
    }
}

/// Katalog roboczy procesu: `w.cwd`, gdy istnieje, inaczej `Path.home()`.
pub fn cwd(w_cwd: Option<&Path>) -> Result<PathBuf, Blad> {
    if let Some(p) = w_cwd {
        if p.is_dir() {
            return Ok(system::pathlib(p.as_os_str()));
        }
    }
    system::dom()
}

fn wstaw_do_env(env: &mut Vec<(OsString, OsString)>, klucz: OsString, wartosc: OsString) {
    if let Some((_, stara)) = env.iter_mut().find(|(k, _)| k == &klucz) {
        *stara = wartosc;
    } else {
        env.push((klucz, wartosc));
    }
}

/// Łączy słowniki środowiska jak `{**baza, **sekrety, zmienna: skrzynka, **srodowisko}`: późniejsza wartość
/// wygrywa, klucz zostaje na pierwszej pozycji.
pub fn scal_srodowisko(
    baza: &[(OsString, OsString)],
    sekrety: &[(OsString, OsString)],
    zmienna: &str,
    skrzynka: &str,
    srodowisko: &[(OsString, OsString)],
) -> Vec<(OsString, OsString)> {
    let mut wynik = Vec::new();
    for (k, w) in baza {
        wstaw_do_env(&mut wynik, k.clone(), w.clone());
    }
    for (k, w) in sekrety {
        wstaw_do_env(&mut wynik, k.clone(), w.clone());
    }
    wstaw_do_env(&mut wynik, OsString::from(zmienna), OsString::from(skrzynka));
    for (k, w) in srodowisko {
        wstaw_do_env(&mut wynik, k.clone(), w.clone());
    }
    wynik
}

/// Komunikat błędu startu: treść `Odmowa` bez zmian, inne błędy z przedrostkiem `silnik <nazwa> nie wystartował`.
pub fn komunikat_startu(nazwa: &str, odmowa: bool, tekst: &str) -> String {
    if odmowa {
        tekst.to_owned()
    } else {
        format!("silnik {nazwa} nie wystartował: {tekst}")
    }
}

/// Odpowiedź RPC `{"id", "type": "response", "command", "success", **reszta}` z kolejnością kluczy jak w Pythonie.
pub fn odpowiedz(id: &str, typ: &str, sukces: bool, reszta: Map<String, Value>) -> Value {
    let mut mapa = Map::new();
    mapa.insert("id".into(), Value::String(id.to_owned()));
    mapa.insert("type".into(), Value::String("response".into()));
    mapa.insert("command".into(), Value::String(typ.to_owned()));
    mapa.insert("success".into(), Value::Bool(sukces));
    for (k, v) in reszta {
        mapa.insert(k, v);
    }
    Value::Object(mapa)
}

/// Zdarzenie końca procesu w kolejce.
pub fn zdarzenie_koniec_procesu() -> Value {
    let mut mapa = Map::new();
    mapa.insert("type".into(), Value::String("koniec_procesu".into()));
    Value::Object(mapa)
}

/// Akcja do wykonania przez wiązanie po `wyslij`.
#[derive(Debug, Clone, PartialEq)]
pub enum Akcja {
    /// Start tury z promptem (id już w stanie).
    Prompt { tresc: String },
    /// Wyślij sygnał, potem wstaw odpowiedź do kolejki.
    Sygnal {
        sig: i32,
        kto: &'static str,
        dlaczego: String,
        odpowiedz: Value,
    },
    /// Wstaw odpowiedź do kolejki.
    Odpowiedz(Value),
}

/// Polecenie `wyslij(typ, **pola)`: numeruje, zmienia stan i zwraca akcję do wykonania.
pub fn wyslij<E>(
    stan: &mut Stan,
    cfg: &Value,
    typ: &str,
    pola: Option<&Map<String, Value>>,
    nazwa: &str,
    uzycie: &mut dyn FnMut() -> Result<Value, E>,
) -> Result<(String, Akcja), E> {
    stan.n += 1;
    let id = format!("s{}", stan.n);
    match typ {
        "prompt" => {
            stan.prompt_id = Some(id.clone());
            let tresc = pola
                .and_then(|m| m.get("message"))
                .filter(|v| prawdziwa(v))
                .map(tekst_pythona)
                .unwrap_or_default();
            Ok((id, Akcja::Prompt { tresc }))
        }
        "abort" | "abort_and_restore_queue" => {
            stan.przerwana = true;
            let mut data = Map::new();
            data.insert("steering".into(), Value::Array(Vec::new()));
            data.insert("followUp".into(), Value::Array(Vec::new()));
            let mut reszta = Map::new();
            reszta.insert("data".into(), Value::Object(data));
            let odpowiedz = odpowiedz(&id, typ, true, reszta);
            Ok((
                id,
                Akcja::Sygnal {
                    sig: SIGINT,
                    kto: "silniki.JednaTura.wyslij",
                    dlaczego: format!("Stop tury na silniku {nazwa}"),
                    odpowiedz,
                },
            ))
        }
        "get_state" => {
            let mut model = Map::new();
            model.insert("provider".into(), Value::String(nazwa.to_owned()));
            model.insert("id".into(), Value::String(stan.model.clone()));
            model.insert("contextWindow".into(), Value::Number(okno(cfg).into()));
            let mut data = Map::new();
            data.insert("model".into(), Value::Object(model));
            let mut reszta = Map::new();
            reszta.insert("data".into(), Value::Object(data));
            Ok((id.clone(), Akcja::Odpowiedz(odpowiedz(&id, typ, true, reszta))))
        }
        "get_session_stats" => {
            let u = uzycie()?;
            let pobierz = |klucz: &str| u.get(klucz).cloned().unwrap_or(Value::Null);
            let mut tokens = Map::new();
            tokens.insert("input".into(), pobierz("inputTokens"));
            tokens.insert("output".into(), pobierz("outputTokens"));
            tokens.insert("cacheRead".into(), pobierz("cacheReadTokens"));
            tokens.insert("cacheWrite".into(), pobierz("cacheWriteTokens"));
            let mut kontekst = Map::new();
            kontekst.insert("contextWindow".into(), Value::Number(okno(cfg).into()));
            let mut data = Map::new();
            data.insert("tokens".into(), Value::Object(tokens));
            data.insert("contextUsage".into(), Value::Object(kontekst));
            let mut reszta = Map::new();
            reszta.insert("data".into(), Value::Object(data));
            Ok((id.clone(), Akcja::Odpowiedz(odpowiedz(&id, typ, true, reszta))))
        }
        _ if typ.starts_with("set_") => Ok((id.clone(), Akcja::Odpowiedz(odpowiedz(&id, typ, true, Map::new())))),
        _ => {
            let mut reszta = Map::new();
            reszta.insert(
                "error".into(),
                Value::String(format!("silnik {nazwa} nie zna polecenia {typ}")),
            );
            Ok((id.clone(), Akcja::Odpowiedz(odpowiedz(&id, typ, false, reszta))))
        }
    }
}

/// Kolejka zdarzeń tury (odpowiednik `queue.Queue`).
#[derive(Debug, Default)]
pub struct Kolejka {
    zdarzenia: Mutex<VecDeque<Value>>,
    warunek: Condvar,
}

impl Kolejka {
    pub fn nowa() -> Self {
        Self::default()
    }

    pub fn wstaw(&self, zdarzenie: Value) {
        let mut kolejka = self.zdarzenia.lock().unwrap_or_else(|e| e.into_inner());
        kolejka.push_back(zdarzenie);
        self.warunek.notify_all();
    }

    /// `queue.Queue.get(timeout=czas)` z przerwaniem czekania sygnałem; `None` po czasie.
    pub fn odbierz(&self, czas: f64, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<Value>, Blad> {
        if czas < 0.0 {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                "'timeout' must be a non-negative number",
            ));
        }
        let koniec = if czas.is_finite() {
            Duration::try_from_secs_f64(czas)
                .ok()
                .and_then(|d| Instant::now().checked_add(d))
        } else {
            None
        };
        let mut kolejka = self.zdarzenia.lock().unwrap_or_else(|e| e.into_inner());
        loop {
            if let Some(zdarzenie) = kolejka.pop_front() {
                return Ok(Some(zdarzenie));
            }
            let krok = Duration::from_secs_f64(KROK_LINII_S);
            let czekaj = match koniec {
                Some(k) => {
                    let teraz = Instant::now();
                    if teraz >= k {
                        return Ok(None);
                    }
                    (k - teraz).min(krok)
                }
                None => krok,
            };
            sprawdz_przerwanie(przerwanie)?;
            let (nowa, _) = self
                .warunek
                .wait_timeout(kolejka, czekaj)
                .unwrap_or_else(|e| e.into_inner());
            kolejka = nowa;
        }
    }
}

/// Ogon stderr procesu (ostatnie 40 niepustych linii).
#[derive(Debug, Default)]
pub struct OgonBledow {
    linie: Mutex<VecDeque<String>>,
}

impl OgonBledow {
    pub fn nowy() -> Self {
        Self::default()
    }

    pub fn dodaj(&self, linia: &str) {
        if system::py_strip(linia).is_empty() {
            return;
        }
        let przycieta = linia.trim_end_matches(system::py_isspace);
        let mut linie = self.linie.lock().unwrap_or_else(|e| e.into_inner());
        if linie.len() == STDERR_MAKS {
            linie.pop_front();
        }
        linie.push_back(przycieta.to_owned());
    }

    /// `"\n".join(self._stderr).strip()`.
    pub fn tekst(&self) -> String {
        let linie = self.linie.lock().unwrap_or_else(|e| e.into_inner());
        let zlozony = linie.iter().cloned().collect::<Vec<_>>().join("\n");
        system::py_strip(&zlozony).to_owned()
    }
}

/// Strumień linii z wątku czytającego: czyta bajty, dzieli na końcach linii Pythona (uniwersalne nowe linie) i
/// dekoduje UTF-8 z zamianą złych bajtów.
#[derive(Debug)]
pub struct CzytnikLinii {
    odbiornik: mpsc::Receiver<String>,
    _watek: JoinHandle<()>,
}

impl CzytnikLinii {
    pub fn nowy<R: Read + Send + 'static>(mut r: R) -> Self {
        let (nadawca, odbiornik) = mpsc::channel();
        let watek = thread::spawn(move || {
            let mut buf = [0u8; 8192];
            let mut linia: Vec<u8> = Vec::new();
            let mut cr = false;
            loop {
                let n = match r.read(&mut buf) {
                    Ok(0) => break,
                    Ok(n) => n,
                    Err(e) if e.kind() == io::ErrorKind::Interrupted => continue,
                    Err(_) => return,
                };
                for &b in &buf[..n] {
                    if b == b'\r' || b == b'\n' {
                        if (!cr || b != b'\n') && nadawca.send(String::from_utf8_lossy(&linia).into_owned()).is_err() {
                            return;
                        }
                        linia.clear();
                    } else {
                        linia.push(b);
                    }
                    cr = b == b'\r';
                }
            }
            if !linia.is_empty() {
                let _ = nadawca.send(String::from_utf8_lossy(&linia).into_owned());
            }
        });
        CzytnikLinii {
            odbiornik,
            _watek: watek,
        }
    }

    /// Następna linia albo `None` na końcu strumienia; czekanie przerywalne sygnałem.
    pub fn nastepna(&self, przerwanie: &mut dyn FnMut() -> io::Result<()>) -> Result<Option<String>, Blad> {
        loop {
            sprawdz_przerwanie(przerwanie)?;
            match self.odbiornik.recv_timeout(Duration::from_secs_f64(KROK_LINII_S)) {
                Ok(linia) => return Ok(Some(linia)),
                Err(RecvTimeoutError::Timeout) => continue,
                Err(RecvTimeoutError::Disconnected) => return Ok(None),
            }
        }
    }
}

/// Tłumacz zdarzeń silnika (w Pythonie `Tlumacz` groka albo agy).
pub trait Tlumacz {
    /// `tl.zdarzenie(e)`; `None` = wyjątek (linia pomijana).
    fn zdarzenie(&mut self, e: &Value) -> Option<Vec<Value>>;
    /// `tl.model` jako napis ("" gdy brak albo fałsz).
    fn model(&mut self) -> String;
}

/// Czyta stdout linia po linii, tłumaczy zdarzenia i wstawia je do kolejki; na końcu zamyka prompt i wstawia
/// `koniec_procesu`.
pub fn czytaj_stdout(
    czytnik: CzytnikLinii,
    stan: &Mutex<Stan>,
    kolejka: &Kolejka,
    tl: &mut dyn Tlumacz,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    while let Some(linia) = czytnik.nastepna(przerwanie)? {
        let Ok(e) = serde_json::from_str::<Value>(&linia) else {
            continue;
        };
        let zdarzenia = if e.is_object() {
            match tl.zdarzenie(&e) {
                Some(z) => z,
                None => continue,
            }
        } else {
            Vec::new()
        };
        let model = tl.model();
        if !model.is_empty() {
            stan.lock().unwrap_or_else(|e| e.into_inner()).model = model;
        }
        for mut z in zdarzenia {
            if z.get("type").and_then(Value::as_str) == Some("prompt_result") {
                let prompt_id = stan.lock().unwrap_or_else(|e| e.into_inner()).prompt_id.clone();
                if let Value::Object(mapa) = &mut z {
                    mapa.insert("id".into(), prompt_id.map_or(Value::Null, Value::String));
                }
                stan.lock().unwrap_or_else(|e| e.into_inner()).wynik = true;
            }
            kolejka.wstaw(z);
        }
    }
    let (przerwana, wynik, prompt_id, plik) = {
        let s = stan.lock().unwrap_or_else(|e| e.into_inner());
        (s.przerwana, s.wynik, s.prompt_id.clone(), s.plik.clone())
    };
    if przerwana && !wynik {
        let mut mapa = Map::new();
        mapa.insert("type".into(), Value::String("prompt_result".into()));
        mapa.insert("id".into(), prompt_id.map_or(Value::Null, Value::String));
        mapa.insert("status".into(), Value::String("aborted".into()));
        mapa.insert("sessionSettled".into(), Value::Bool(true));
        kolejka.wstaw(Value::Object(mapa));
    }
    usun_prompt(&plik)?;
    kolejka.wstaw(zdarzenie_koniec_procesu());
    Ok(())
}

/// Czyta stderr linia po linii do ogona.
pub fn czytaj_stderr(
    czytnik: CzytnikLinii,
    ogon: &OgonBledow,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    while let Some(linia) = czytnik.nastepna(przerwanie)? {
        ogon.dodaj(&linia);
    }
    Ok(())
}

/// Czeka, aż wątek w `uchwyt` skończy, najwyżej `limit`; po skończeniu dołącza go.
pub fn czekaj_na_watek(
    uchwyt: &Mutex<Option<JoinHandle<()>>>,
    limit: Duration,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), Blad> {
    let start = Instant::now();
    loop {
        sprawdz_przerwanie(przerwanie)?;
        let gotowy = {
            let g = uchwyt.lock().unwrap_or_else(|e| e.into_inner());
            match g.as_ref() {
                Some(h) => h.is_finished(),
                None => true,
            }
        };
        if gotowy {
            let watek = uchwyt.lock().unwrap_or_else(|e| e.into_inner()).take();
            if let Some(h) = watek {
                let _ = h.join();
            }
            return Ok(());
        }
        let uplynelo = start.elapsed();
        if uplynelo >= limit {
            return Ok(());
        }
        let pozostalo = (limit - uplynelo).min(Duration::from_secs_f64(KROK_CZEKANIA_S));
        sen_z_przerwaniem(pozostalo.as_secs_f64(), przerwanie)?;
    }
}

#[derive(Debug, Default)]
struct StanProcesu {
    dziecko: Option<Child>,
    kod: Option<i32>,
}

/// Proces tury z możliwością czekania, odpytywania i zabijania grupy.
#[derive(Debug)]
pub struct Proces {
    pid: u32,
    nowa_grupa: bool,
    stan: Mutex<StanProcesu>,
}

impl Proces {
    /// Startuje proces z argv, katalogiem i środowiskiem; stdin DEVNULL, stdout i stderr jako potoki.
    pub fn start(
        argv: &[OsString],
        cwd: &Path,
        env: &[(OsString, OsString)],
        nowa_grupa: bool,
    ) -> Result<(Proces, ChildStdout, ChildStderr), Blad> {
        let Some(program) = argv.first() else {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "brak programu"));
        };
        let mut cmd = Command::new(program);
        cmd.args(&argv[1..]);
        cmd.current_dir(cwd);
        cmd.stdin(Stdio::null());
        cmd.stdout(Stdio::piped());
        cmd.stderr(Stdio::piped());
        cmd.env_clear();
        for (k, w) in env {
            cmd.env(k, w);
        }
        #[cfg(unix)]
        if nowa_grupa {
            use std::os::unix::process::CommandExt;
            cmd.process_group(0);
        }
        let mut dziecko = cmd.spawn().map_err(|e| Blad::systemu(e, Path::new(program)))?;
        let stdout = dziecko
            .stdout
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "brak stdout"))?;
        let stderr = dziecko
            .stderr
            .take()
            .ok_or_else(|| Blad::komunikat(Rodzaj::Nieosiagalne, "brak stderr"))?;
        let pid = dziecko.id();
        Ok((
            Proces {
                pid,
                nowa_grupa,
                stan: Mutex::new(StanProcesu {
                    dziecko: Some(dziecko),
                    kod: None,
                }),
            },
            stdout,
            stderr,
        ))
    }

    pub fn pid(&self) -> u32 {
        self.pid
    }

    pub fn nowa_grupa(&self) -> bool {
        self.nowa_grupa
    }

    /// Kod wyjścia, gdy proces już się skończył; `None`, gdy jeszcze żyje.
    pub fn poll(&self) -> Option<i32> {
        let mut s = self.stan.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(k) = s.kod {
            return Some(k);
        }
        let wynik = match s.dziecko.as_mut() {
            Some(d) => Some(d.try_wait()),
            None => None,
        };
        match wynik {
            Some(Ok(Some(status))) => {
                let k = proces::kod(status);
                s.kod = Some(k);
                s.dziecko = None;
                Some(k)
            }
            Some(Ok(None)) => None,
            Some(Err(_)) => None,
            None => s.kod,
        }
    }

    /// `Popen.wait(timeout)`: `Some(kod)` po wyjściu, `None` po limicie; czekanie przerywalne sygnałem.
    pub fn czekaj(
        &self,
        limit: Option<Duration>,
        przerwanie: &mut dyn FnMut() -> io::Result<()>,
    ) -> Result<Option<i32>, Blad> {
        let start = Instant::now();
        loop {
            sprawdz_przerwanie(przerwanie)?;
            if let Some(k) = self.poll() {
                return Ok(Some(k));
            }
            if let Some(lim) = limit {
                let uplynelo = start.elapsed();
                if uplynelo >= lim {
                    return Ok(None);
                }
                let pozostalo = (lim - uplynelo).min(Duration::from_secs_f64(KROK_CZEKANIA_S));
                sen_z_przerwaniem(pozostalo.as_secs_f64(), przerwanie)?;
            } else {
                sen_z_przerwaniem(KROK_CZEKANIA_S, przerwanie)?;
            }
        }
    }
}

/// `os.killpg(pid, sig)`; `false`, gdy grupa nie istnieje albo brak `killpg`.
pub fn grupa(pid: u32, sig: i32) -> bool {
    #[cfg(unix)]
    {
        // SAFETY: killpg przyjmuje numer grupy procesów i numer sygnału; błędny pid zwraca ESRCH.
        unsafe { libc::killpg(pid as libc::pid_t, sig) == 0 }
    }
    #[cfg(not(unix))]
    {
        let _ = (pid, sig);
        false
    }
}

/// Nazwa sygnału w komunikacie logu (jak `signal.Signals(sig).name` dla używanych sygnałów).
pub fn nazwa_sygnalu(sig: i32) -> String {
    match sig {
        SIGINT => "SIGINT".into(),
        SIGTERM => "SIGTERM".into(),
        SIGKILL => "SIGKILL".into(),
        inne => inne.to_string(),
    }
}

/// Potomkowie, którzy przeżyli lidera grupy: SIGTERM, po 2 s SIGKILL; pusta grupa: nic.
pub fn dobij_grupe<E: From<Blad>>(
    pid: Option<u32>,
    nowa_grupa: bool,
    nazwa: &str,
    dlaczego: &str,
    log: &mut dyn FnMut(&str) -> Result<(), E>,
    przerwanie: &mut dyn FnMut() -> io::Result<()>,
) -> Result<(), E> {
    if !(nowa_grupa && MA_KILLPG) {
        return Ok(());
    }
    let Some(pid) = pid.filter(|&p| p != 0) else {
        return Ok(());
    };
    for (sig, czas) in [(SIGTERM, CZAS_DOBIJ_TERM_S), (SIGKILL, 0.0)] {
        if !grupa(pid, 0) {
            return Ok(());
        }
        let tekst = format!(
            "grupa procesów {pid} silnika {nazwa} żyje po liderze ({dlaczego}): {}",
            nazwa_sygnalu(sig)
        );
        log(&tekst)?;
        grupa(pid, sig);
        if czas > 0.0 {
            let koniec = Instant::now() + Duration::from_secs_f64(czas);
            while Instant::now() < koniec && grupa(pid, 0) {
                sen_z_przerwaniem(KROK_DOBIJ_S, przerwanie)?;
            }
        }
    }
    Ok(())
}

#[cfg(test)]
mod testy {
    use super::*;
    use serde_json::json;

    fn cfg(v: Value) -> Value {
        v
    }

    #[test]
    fn linia_modelu_i_plik_promptu() {
        assert_eq!(linia_modelu("?", ""), "[Silnik tej tury: ?]");
        assert_eq!(
            linia_modelu("Grok Build", "grok-4.7"),
            "[Silnik tej tury: Grok Build, model grok-4.7]"
        );
        assert_eq!(
            plik_promptu(Path::new("/tmp/skrzynka"), "agy"),
            PathBuf::from("/tmp/skrzynka/.prompt-agy.md")
        );
    }

    #[test]
    fn konfiguracja_okno_model_sekrety() {
        let c = cfg(json!({"model": "grok-4.7", "okno": " 12 ", "sekrety": false}));
        assert_eq!(model_z_cfg(&c), "grok-4.7");
        assert_eq!(okno(&c), 12);
        assert!(!sekrety_wlaczone(&c));
        assert_eq!(okno(&cfg(json!({"okno": true}))), 1);
        assert_eq!(okno(&cfg(json!({"okno": 2.9}))), 2);
        assert_eq!(okno(&cfg(json!({"okno": -2.9}))), -2);
        assert_eq!(okno(&cfg(json!({"okno": "x"}))), 0);
        assert_eq!(okno(&cfg(json!({"okno": "1.5"}))), 0);
        assert_eq!(okno(&cfg(json!({"okno": null}))), 0);
        assert_eq!(okno(&cfg(json!({"okno": []}))), 0);
        assert!(sekrety_wlaczone(&cfg(json!({}))));
        assert!(!sekrety_wlaczone(&cfg(json!({"sekrety": null}))));
        assert_eq!(model_z_cfg(&cfg(json!({"model": 0}))), "");
    }

    #[test]
    fn wyslij_komendy_i_blad_nieznanej() {
        let mut stan = Stan::nowy(String::new(), &cfg(json!({"okno": 4})), Path::new("/tmp"), "grok");
        let mut uzycie = || -> Result<Value, ()> { Ok(json!({"inputTokens": 10, "cacheWriteTokens": null})) };
        let (id, akcja) = wyslij(
            &mut stan,
            &cfg(json!({"okno": 4})),
            "prompt",
            Some(json!({"message": "hej"}).as_object().unwrap()),
            "grok",
            &mut uzycie,
        )
        .unwrap();
        assert_eq!(id, "s1");
        assert_eq!(stan.prompt_id.as_deref(), Some("s1"));
        assert_eq!(akcja, Akcja::Prompt { tresc: "hej".into() });

        let (id, akcja) = wyslij(
            &mut stan,
            &cfg(json!({"okno": 4})),
            "get_state",
            None,
            "grok",
            &mut uzycie,
        )
        .unwrap();
        assert_eq!(id, "s2");
        let Akcja::Odpowiedz(v) = akcja else {
            panic!("brak odpowiedzi")
        };
        assert_eq!(v["id"], "s2");
        assert_eq!(v["type"], "response");
        assert_eq!(v["command"], "get_state");
        assert_eq!(v["success"], true);
        assert_eq!(v["data"]["model"]["provider"], "grok");
        assert_eq!(v["data"]["model"]["contextWindow"], 4);

        let (_, akcja) = wyslij(
            &mut stan,
            &cfg(json!({"okno": 4})),
            "get_session_stats",
            None,
            "grok",
            &mut uzycie,
        )
        .unwrap();
        let Akcja::Odpowiedz(v) = akcja else {
            panic!("brak odpowiedzi")
        };
        assert_eq!(v["data"]["tokens"]["input"], 10);
        assert!(v["data"]["tokens"]["output"].is_null());
        assert!(v["data"]["tokens"]["cacheWrite"].is_null());
        assert_eq!(v["data"]["contextUsage"]["contextWindow"], 4);

        let (_, akcja) = wyslij(
            &mut stan,
            &cfg(json!({"okno": 4})),
            "set_thinking_level",
            None,
            "grok",
            &mut uzycie,
        )
        .unwrap();
        let Akcja::Odpowiedz(v) = akcja else {
            panic!("brak odpowiedzi")
        };
        assert_eq!(v["success"], true);

        let (_, akcja) = wyslij(&mut stan, &cfg(json!({"okno": 4})), "steer", None, "grok", &mut uzycie).unwrap();
        let Akcja::Odpowiedz(v) = akcja else {
            panic!("brak odpowiedzi")
        };
        assert_eq!(v["success"], false);
        assert_eq!(v["error"], "silnik grok nie zna polecenia steer");

        let (_, akcja) = wyslij(&mut stan, &cfg(json!({"okno": 4})), "abort", None, "grok", &mut uzycie).unwrap();
        assert!(stan.przerwana);
        let Akcja::Sygnal {
            sig,
            kto,
            dlaczego,
            odpowiedz,
        } = akcja
        else {
            panic!("brak sygnału")
        };
        assert_eq!(sig, SIGINT);
        assert_eq!(kto, "silniki.JednaTura.wyslij");
        assert_eq!(dlaczego, "Stop tury na silniku grok");
        assert_eq!(odpowiedz["data"]["steering"], json!([]));
        assert_eq!(odpowiedz["data"]["followUp"], json!([]));
    }

    #[test]
    fn kolejka_czas_blad_i_przerwanie() {
        let kolejka = Kolejka::nowa();
        kolejka.wstaw(json!({"a": 1}));
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        assert_eq!(kolejka.odbierz(0.0, &mut przerwanie).unwrap(), Some(json!({"a": 1})));
        assert_eq!(kolejka.odbierz(0.01, &mut przerwanie).unwrap(), None);
        let blad = kolejka.odbierz(-1.0, &mut przerwanie).unwrap_err();
        assert!(matches!(
            blad,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                ..
            }
        ));
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        assert!(kolejka.odbierz(1.0, &mut przerwanie).is_err());
    }

    #[test]
    fn srodowisko_nadpisuje_w_kolejnosci() {
        let baza = vec![
            (OsString::from("A"), OsString::from("1")),
            (OsString::from("B"), OsString::from("2")),
        ];
        let sekrety = vec![(OsString::from("B"), OsString::from("3"))];
        let srodowisko = vec![(OsString::from("C"), OsString::from("4"))];
        let env = scal_srodowisko(&baza, &sekrety, "JARVO_SKRZYNKA_SILNIKA", "/skrzynka", &srodowisko);
        assert_eq!(
            env,
            vec![
                (OsString::from("A"), OsString::from("1")),
                (OsString::from("B"), OsString::from("3")),
                (OsString::from("JARVO_SKRZYNKA_SILNIKA"), OsString::from("/skrzynka")),
                (OsString::from("C"), OsString::from("4")),
            ]
        );
    }

    struct TlumaczTest {
        model: String,
        blad_na: Option<String>,
    }

    impl Tlumacz for TlumaczTest {
        fn zdarzenie(&mut self, e: &Value) -> Option<Vec<Value>> {
            if self.blad_na.as_deref() == e.get("zly").and_then(Value::as_str) {
                return None;
            }
            if e.get("type").and_then(Value::as_str) == Some("result") {
                return Some(vec![json!({"type": "prompt_result", "status": "completed"})]);
            }
            Some(vec![json!({"type": "message", "tekst": e.get("tekst")})])
        }

        fn model(&mut self) -> String {
            self.model.clone()
        }
    }

    #[test]
    fn stdout_tlumaczy_zdarzenia_konczy_i_usowa_prompt() {
        let katalog = std::env::temp_dir().join(format!(
            "jarvo-jedna-tura-stdout-{}-{}",
            std::process::id(),
            teraz_epoch() as u64
        ));
        std::fs::create_dir_all(&katalog).unwrap();
        let plik = plik_promptu(&katalog, "grok");
        zapisz_prompt(&plik, "x").unwrap();
        let mut stan = Stan::nowy(String::new(), &cfg(json!({})), &katalog, "grok");
        stan.prompt_id = Some("s7".into());
        let stan = Mutex::new(stan);
        let kolejka = Kolejka::nowa();
        let dane = b"{\"tekst\":\"a\"}\n\
                     nie-json\n\
                     {\"zly\":\"tak\"}\n\
                     {\"type\":\"result\"}\n\
                     [1,2]\n";
        let czytnik = CzytnikLinii::nowy(io::Cursor::new(dane.to_vec()));
        let mut tl = TlumaczTest {
            model: "grok-4.7".into(),
            blad_na: Some("tak".into()),
        };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        czytaj_stdout(czytnik, &stan, &kolejka, &mut tl, &mut przerwanie).unwrap();
        assert_eq!(stan.lock().unwrap().model, "grok-4.7");
        assert!(stan.lock().unwrap().wynik);
        let mut zdarzenia = Vec::new();
        while let Some(z) = kolejka.odbierz(0.0, &mut przerwanie).unwrap() {
            zdarzenia.push(z);
        }
        assert_eq!(zdarzenia[0], json!({"type": "message", "tekst": "a"}));
        assert_eq!(
            zdarzenia[1],
            json!({"type": "prompt_result", "status": "completed", "id": "s7"})
        );
        assert_eq!(zdarzenia[2], zdarzenie_koniec_procesu());
        assert!(!plik.exists());
        let _ = std::fs::remove_dir_all(&katalog);
    }

    #[test]
    fn stdout_po_stop_wstawia_przerwana_i_czeka_na_przerwanie() {
        let katalog = std::env::temp_dir().join(format!(
            "jarvo-jedna-tura-abort-{}-{}",
            std::process::id(),
            teraz_epoch() as u64
        ));
        std::fs::create_dir_all(&katalog).unwrap();
        let mut stan = Stan::nowy(String::new(), &cfg(json!({})), &katalog, "grok");
        stan.prompt_id = Some("s2".into());
        stan.przerwana = true;
        let stan = Mutex::new(stan);
        let kolejka = Kolejka::nowa();
        let czytnik = CzytnikLinii::nowy(io::Cursor::new(b"".to_vec()));
        let mut tl = TlumaczTest {
            model: String::new(),
            blad_na: None,
        };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        czytaj_stdout(czytnik, &stan, &kolejka, &mut tl, &mut przerwanie).unwrap();
        let zdarzenie = kolejka.odbierz(0.0, &mut przerwanie).unwrap().unwrap();
        assert_eq!(
            zdarzenie,
            json!({"type": "prompt_result", "id": "s2", "status": "aborted", "sessionSettled": true})
        );
        assert_eq!(
            kolejka.odbierz(0.0, &mut przerwanie).unwrap(),
            Some(zdarzenie_koniec_procesu())
        );
        let _ = std::fs::remove_dir_all(&katalog);
    }

    #[test]
    fn stderr_ogon_obcina_i_pomija_puste() {
        let ogon = OgonBledow::nowy();
        let dane = b"  \n  linia 1  \n\nlinia 2\r\n";
        let czytnik = CzytnikLinii::nowy(io::Cursor::new(dane.to_vec()));
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        czytaj_stderr(czytnik, &ogon, &mut przerwanie).unwrap();
        assert_eq!(ogon.tekst(), "linia 1\nlinia 2");
        for i in 0..50 {
            ogon.dodaj(&format!("linia {i}"));
        }
        let tekst = ogon.tekst();
        assert!(!tekst.contains("linia 9\n"));
        assert!(tekst.starts_with("linia 10\n"));
        assert!(tekst.ends_with("linia 49"));
    }

    #[cfg(unix)]
    #[test]
    fn proces_kod_blad_startu_i_przerwanie_czekania() {
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        let (proces, _out, _err) = Proces::start(
            &[OsString::from("sh"), OsString::from("-c"), OsString::from("exit 7")],
            Path::new("."),
            &[],
            true,
        )
        .unwrap();
        assert_eq!(
            proces.czekaj(Some(Duration::from_secs(5)), &mut przerwanie).unwrap(),
            Some(7)
        );
        assert_eq!(proces.poll(), Some(7));

        let blad = Proces::start(&[OsString::from("/nie/ma/takiego/programu")], Path::new("."), &[], true).unwrap_err();
        assert!(matches!(blad, Blad::System { .. }));

        let (proces, _out, _err) = Proces::start(
            &[OsString::from("sh"), OsString::from("-c"), OsString::from("sleep 30")],
            Path::new("."),
            &[],
            true,
        )
        .unwrap();
        let mut przerwanie = || -> io::Result<()> { Err(io::Error::new(io::ErrorKind::Interrupted, "Ctrl+C")) };
        assert!(proces.czekaj(Some(Duration::from_secs(1)), &mut przerwanie).is_err());
        let mut ok = || -> io::Result<()> { Ok(()) };
        let _ = grupa(proces.pid(), SIGKILL);
        assert!(proces.czekaj(Some(Duration::from_secs(5)), &mut ok).unwrap().is_some());
        let mut log = |_tekst: &str| -> Result<(), Blad> { Ok(()) };
        let mut przerwanie = || -> io::Result<()> { Ok(()) };
        dobij_grupe::<Blad>(Some(proces.pid()), true, "grok", "test", &mut log, &mut przerwanie).unwrap();
    }
}
