//! Stan przebiegu strumienia panelu (`_podlacz_strumien_przebiegu`) oraz strażnik pętli powtórzeń
//! (`petla_powtorzen`) przeniesione z `sesje/plugin/__init__.py`.

use std::collections::{HashMap, HashSet, VecDeque};

use jarvo_fundament::json::zaokraglij;
use serde_json::{Map, Value};

use crate::argumenty::{ArgumentyNaZywo, next_wtf8, push_wtf8};

pub const MYSL_KOALESCENCJA_S: f64 = 0.032;
pub const ARGUMENTY_KOALESCENCJA_S: f64 = 0.032;
pub const ARGUMENTY_MIN_ZWLOKA_S: f64 = 0.004;
pub const TEMPO_ODSTEP_S: f64 = 1.0;
pub const TEMPO_OKNO_S: f64 = 2.0;
pub const TEMPO_MIN_S: f64 = 0.25;
pub const PETLA_OKNO: usize = 8000;
pub const PETLA_CO: usize = 2000;
pub const PETLA_ROZNE_LINIE: f64 = 0.2;

/// Parametry przebiegu (przekazywane z Pythona, żeby zachować działanie monkeypatchy w testach).
#[derive(Debug, Clone, Copy)]
pub struct KonfigStrumienia {
    pub mysl_koalescencja_s: f64,
    pub argumenty_koalescencja_s: f64,
    pub argumenty_min_zwloka_s: f64,
    pub tempo_odstep_s: f64,
    pub tempo_okno_s: f64,
    pub tempo_min_s: f64,
    pub petla_okno: usize,
    pub petla_co: usize,
    pub petla_rozne_linie: f64,
}

impl Default for KonfigStrumienia {
    fn default() -> Self {
        Self {
            mysl_koalescencja_s: MYSL_KOALESCENCJA_S,
            argumenty_koalescencja_s: ARGUMENTY_KOALESCENCJA_S,
            argumenty_min_zwloka_s: ARGUMENTY_MIN_ZWLOKA_S,
            tempo_odstep_s: TEMPO_ODSTEP_S,
            tempo_okno_s: TEMPO_OKNO_S,
            tempo_min_s: TEMPO_MIN_S,
            petla_okno: PETLA_OKNO,
            petla_co: PETLA_CO,
            petla_rozne_linie: PETLA_ROZNE_LINIE,
        }
    }
}

/// Znak końca linii w Pythonowym `str.splitlines()`.
#[inline]
fn jest_koncem_linii_py(c: u32) -> bool {
    matches!(
        c,
        0x0A | 0x0B | 0x0C | 0x0D | 0x1C | 0x1D | 0x1E | 0x85 | 0x2028 | 0x2029
    )
}

/// Biały znak w Pythonowym `str.strip()` (Unicode `Whitespace` + kontrolne FS/GS/RS/US).
#[inline]
fn jest_bialym_py(c: u32) -> bool {
    if matches!(c, 0x09..=0x0D | 0x1C..=0x20 | 0x85 | 0xA0) {
        return true;
    }
    if c < 0x80 {
        return false;
    }
    char::from_u32(c).is_some_and(char::is_whitespace)
}

/// Dzieli sekwencję kodów Unicode jak Python `str.splitlines()` i robi `strip()`, odrzucając puste linie.
pub fn niepuste_linie_py(kody: &[u32]) -> Vec<Vec<u32>> {
    let mut linie = Vec::new();
    let mut i = 0;
    let mut start = 0;
    while i < kody.len() {
        let c = kody[i];
        if jest_koncem_linii_py(c) {
            dodaj_przycieta(&mut linie, &kody[start..i]);
            if c == 0x0D && i + 1 < kody.len() && kody[i + 1] == 0x0A {
                i += 2;
            } else {
                i += 1;
            }
            start = i;
        } else {
            i += 1;
        }
    }
    if start < kody.len() {
        dodaj_przycieta(&mut linie, &kody[start..]);
    }
    linie
}

fn dodaj_przycieta(linie: &mut Vec<Vec<u32>>, slice: &[u32]) {
    let mut a = 0;
    let mut b = slice.len();
    while a < b && jest_bialym_py(slice[a]) {
        a += 1;
    }
    while b > a && jest_bialym_py(slice[b - 1]) {
        b -= 1;
    }
    if a < b {
        linie.push(slice[a..b].to_vec());
    }
}

/// Ocena pętli powtórzeń 1:1 z `petla_powtorzen(tekst, miara)` z Pythona.
/// `miara` dostaje ten sam tekst i zwraca bool (odpowiednik `agent.repetition_guard.is_runaway_repetition`).
pub fn petla_powtorzen_wtf8<F>(tekst_wtf8: &[u8], okno: usize, prog_roznych: f64, mut miara: F) -> bool
where
    F: FnMut(&[u8]) -> bool,
{
    let mut kody = Vec::new();
    let mut pos = 0;
    while let Some(c) = next_wtf8(tekst_wtf8, &mut pos) {
        kody.push(c);
    }
    if kody.len() < okno {
        return false;
    }
    if !miara(tekst_wtf8) {
        return false;
    }
    let linie = niepuste_linie_py(&kody);
    if linie.len() < 10 {
        return true;
    }
    let rozne: HashSet<&[u32]> = linie.iter().map(Vec::as_slice).collect();
    (rozne.len() as f64) <= (linie.len() as f64) * prog_roznych
}

/// Prosty pomocnik do `petla_powtorzen` na poprawnym UTF-8 (przez dyspozytor JSON).
pub fn petla_powtorzen_str<F>(tekst: &str, okno: usize, prog_roznych: f64, mut miara: F) -> bool
where
    F: FnMut(&str) -> bool,
{
    petla_powtorzen_wtf8(tekst.as_bytes(), okno, prog_roznych, |b| {
        std::str::from_utf8(b).is_ok_and(&mut miara)
    })
}

/// Jedno gotowe zdarzenie do wysłania do kolejki SSE przebiegu.
#[derive(Debug, Clone)]
pub enum Zdarzenie {
    ReasoningDelta {
        timestamp: f64,
        delta: Vec<u8>,
        ma_surogat: bool,
    },
    ToolGenerating {
        timestamp: f64,
        tool: Vec<u8>,
        ma_surogat: bool,
    },
    ToolArgs {
        timestamp: f64,
        tool: Vec<u8>,
        tool_surogat: bool,
        slot: Vec<u8>,
        slot_surogat: bool,
        delta: Vec<u8>,
        delta_surogat: bool,
        path: Option<(Vec<u8>, bool)>,
    },
    RunTempo {
        timestamp: f64,
        tokeny: i64,
        tps: f64,
    },
    RunPetla {
        timestamp: f64,
        gdzie: u8, // 0 = "mysl", 1 = "tekst"
        probka: Vec<u8>,
        probka_surogat: bool,
    },
}

/// Żądanie przerwania przetwarzania batcha w celu sprawdzenia pętli w Pythonie (miara + `agent.interrupt()`).
#[derive(Debug, Clone)]
pub struct ZapytaniePetli {
    pub gdzie: u8, // 0 = "mysl", 1 = "tekst"
    pub timestamp: f64,
    pub mono: f64,
    pub ogon: Vec<u8>,
    pub ogon_surogat: bool,
    pub zjedzone: usize,
    /// Gdy `gdzie == 0` (`mysl`), po ewentualnym przerwaniu i `_fluszuj()` trzeba jeszcze dokończyć
    /// dodanie bieżącej `delta` do bufora myślenia.
    pub dokonczenie_mysli: bool,
}

/// Efekt przetworzenia zdarzenia lub paczki zdarzeń.
#[derive(Debug, Default)]
pub struct WynikKarmienia {
    pub zdarzenia: Vec<Zdarzenie>,
    pub zaplanuj_mysl: Option<f64>,
    pub zaplanuj_arg: Option<f64>,
    pub sprawdz_petle: Option<ZapytaniePetli>,
    /// Aktualny stan `zaplanowane` (timer myślenia) po tej operacji — jedyne źródło prawdy dla Pythona.
    pub mysl_aktywna: bool,
    /// Aktualny stan `arg_zaplanowane` (timer argumentów) po tej operacji — jedyne źródło prawdy dla Pythona.
    pub arg_aktywna: bool,
}

/// Jedno zdarzenie wejściowe w paczce przesyłanej z cienkiego styku Pythona.
#[derive(Debug, Clone)]
pub enum Wejscie<'a> {
    Mysl {
        mono: f64,
        wall: f64,
        sesja: i64,
        delta: &'a [u8],
    },
    Tekst {
        mono: f64,
        wall: f64,
        sesja: i64,
        delta: &'a [u8],
    },
    Argumenty {
        mono: f64,
        wall: f64,
        sesja: i64,
        slot: &'a [u8],
        narzedzie: &'a [u8],
        kawalek: &'a [u8],
    },
    Narzedzie {
        mono: f64,
        wall: f64,
        nazwa: &'a [u8],
    },
    Postep {
        mono: f64,
        wall: f64,
    },
    FluszujMysl {
        mono: f64,
        wall: f64,
    },
    FluszujArgumenty {
        mono: f64,
        wall: f64,
    },
    FluszujWszystko {
        mono: f64,
        wall: f64,
    },
    Licz {
        mono: f64,
        wall: f64,
        sesja: i64,
        ile: i64,
    },
}

#[derive(Debug, Clone)]
struct BuforArg {
    slot: Vec<u8>,
    slot_surogat: bool,
    tool: Vec<u8>,
    tool_surogat: bool,
    kawalki: Vec<u8>,
    kawalki_surogat: bool,
    path: Option<(Vec<u8>, bool)>,
}

#[derive(Debug, Clone)]
struct StrazPetli {
    mysl: VecDeque<u32>,
    tekst: VecDeque<u32>,
    od_mysl: usize,
    od_tekst: usize,
    przerwana: bool,
}

impl StrazPetli {
    fn new() -> Self {
        Self {
            mysl: VecDeque::new(),
            tekst: VecDeque::new(),
            od_mysl: 0,
            od_tekst: 0,
            przerwana: false,
        }
    }

    fn reset(&mut self) {
        self.mysl.clear();
        self.tekst.clear();
        self.od_mysl = 0;
        self.od_tekst = 0;
    }

    /// Dokłada `delta` do ogona i zwraca `Some(ogon_wtf8, ma_surogat)`, gdy trzeba sprawdzić pętlę.
    fn dopisz(&mut self, gdzie: u8, delta: &[u8], okno: usize, co: usize) -> Option<(Vec<u8>, bool)> {
        if self.przerwana {
            return None;
        }
        let (ogon, od) = if gdzie == 0 {
            (&mut self.mysl, &mut self.od_mysl)
        } else {
            (&mut self.tekst, &mut self.od_tekst)
        };
        let mut dodane = 0usize;
        let mut pos = 0;
        while let Some(c) = next_wtf8(delta, &mut pos) {
            ogon.push_back(c);
            dodane += 1;
        }
        if ogon.len() > okno {
            let nadmiar = ogon.len() - okno;
            ogon.drain(..nadmiar);
        }
        *od += dodane;
        if *od < co {
            return None;
        }
        *od = 0;
        let mut out = Vec::with_capacity(ogon.len());
        let mut ma_surogat = false;
        for &c in ogon.iter() {
            if push_wtf8(&mut out, c) {
                ma_surogat = true;
            }
        }
        Some((out, ma_surogat))
    }
}

/// Kompletny stan jednego przebiegu `/v1/runs/{id}`.
#[derive(Debug)]
pub struct StanPrzebiegu {
    cfg: KonfigStrumienia,
    baza_tokenow: i64,
    // bufor myślenia
    bufor: Vec<u8>,
    bufor_surogat: bool,
    zaplanowane: bool,
    ostatnie_t: f64,
    // bufor argumentów (kolejność wstawienia jak Python `dict`)
    arg_bufor: Vec<BuforArg>,
    arg_indeks: HashMap<Vec<u8>, usize>,
    arg_zaplanowane: bool,
    arg_ostatnie_t: f64,
    // parsery per slot
    parsery: HashMap<Vec<u8>, ArgumentyNaZywo>,
    // tempo
    tempo_sesja: i64,
    tempo_wywolanie: i64,
    tempo_okno: VecDeque<f64>,
    tempo_wyslane: f64,
    // strażnik pętli
    straz: StrazPetli,
    // oczekująca delta myślenia wstrzymana na czas sprawdzenia pętli w Pythonie
    wstrzymana_mysl: Option<(f64, f64, Vec<u8>, bool)>,
}

fn ma_surogat_wtf8(bytes: &[u8]) -> bool {
    let mut pos = 0;
    while let Some(c) = next_wtf8(bytes, &mut pos) {
        if (0xD800..=0xDFFF).contains(&c) {
            return true;
        }
    }
    false
}

fn ostatnie_znaki_wtf8(bytes: &[u8], ile: usize) -> (Vec<u8>, bool) {
    let mut kody = Vec::new();
    let mut pos = 0;
    while let Some(c) = next_wtf8(bytes, &mut pos) {
        kody.push(c);
    }
    let start = kody.len().saturating_sub(ile);
    let mut out = Vec::new();
    let mut ma_surogat = false;
    for &c in &kody[start..] {
        if push_wtf8(&mut out, c) {
            ma_surogat = true;
        }
    }
    (out, ma_surogat)
}

impl StanPrzebiegu {
    pub fn new(baza_tokenow: i64, cfg: KonfigStrumienia) -> Self {
        Self {
            cfg,
            baza_tokenow,
            bufor: Vec::new(),
            bufor_surogat: false,
            zaplanowane: false,
            ostatnie_t: 0.0,
            arg_bufor: Vec::new(),
            arg_indeks: HashMap::new(),
            arg_zaplanowane: false,
            arg_ostatnie_t: 0.0,
            parsery: HashMap::new(),
            tempo_sesja: baza_tokenow,
            tempo_wywolanie: 0,
            tempo_okno: VecDeque::new(),
            tempo_wyslane: 0.0,
            straz: StrazPetli::new(),
            wstrzymana_mysl: None,
        }
    }

    pub fn licz(&mut self, mono: f64, wall: f64, sesja: i64, ile: i64, out: &mut Vec<Zdarzenie>) {
        if sesja != self.tempo_sesja {
            self.tempo_sesja = sesja;
            self.tempo_wywolanie = 0;
            self.straz.reset();
        }
        self.tempo_wywolanie += ile;
        self.tempo_okno.push_back(mono);
        while let Some(&pierwszy) = self.tempo_okno.front() {
            if mono - pierwszy > self.cfg.tempo_okno_s {
                self.tempo_okno.pop_front();
            } else {
                break;
            }
        }
        if mono - self.tempo_wyslane >= self.cfg.tempo_odstep_s && self.tempo_okno.len() >= 2 {
            let pierwszy = self.tempo_okno[0];
            let ostatni = self.tempo_okno[self.tempo_okno.len() - 1];
            let rozpietosc = ostatni - pierwszy;
            if rozpietosc >= self.cfg.tempo_min_s {
                self.tempo_wyslane = mono;
                let tokeny = (sesja - self.baza_tokenow).max(0) + self.tempo_wywolanie;
                let tps = zaokraglij((self.tempo_okno.len() - 1) as f64 / rozpietosc, 1);
                out.push(Zdarzenie::RunTempo {
                    timestamp: wall,
                    tokeny,
                    tps,
                });
            }
        }
    }

    pub fn fluszuj_mysl(&mut self, mono: f64, wall: f64, out: &mut Vec<Zdarzenie>) {
        self.zaplanowane = false;
        if self.bufor.is_empty() {
            return;
        }
        let delta = std::mem::take(&mut self.bufor);
        let ma_surogat = self.bufor_surogat;
        self.bufor_surogat = false;
        self.ostatnie_t = mono;
        out.push(Zdarzenie::ReasoningDelta {
            timestamp: wall,
            delta,
            ma_surogat,
        });
    }

    pub fn fluszuj_argumenty(&mut self, mono: f64, wall: f64, out: &mut Vec<Zdarzenie>) {
        self.arg_zaplanowane = false;
        if self.arg_bufor.is_empty() {
            return;
        }
        let paczki = std::mem::take(&mut self.arg_bufor);
        self.arg_indeks.clear();
        self.arg_ostatnie_t = mono;
        for b in paczki {
            out.push(Zdarzenie::ToolArgs {
                timestamp: wall,
                tool: b.tool,
                tool_surogat: b.tool_surogat,
                slot: b.slot,
                slot_surogat: b.slot_surogat,
                delta: b.kawalki,
                delta_surogat: b.kawalki_surogat,
                path: b.path,
            });
        }
    }

    fn dopisz_mysl_do_bufora(&mut self, mono: f64, wall: f64, delta: &[u8], sur: bool, wynik: &mut WynikKarmienia) {
        self.bufor.extend_from_slice(delta);
        self.bufor_surogat |= sur;
        if self.zaplanowane {
            return;
        }
        let pozostalo = self.cfg.mysl_koalescencja_s - (mono - self.ostatnie_t);
        self.zaplanowane = true;
        if pozostalo <= 0.0 {
            self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
            wynik.zaplanuj_mysl = None;
        } else {
            wynik.zaplanuj_mysl = Some(pozostalo);
        }
    }

    /// Zamyka oczekiwanie na sprawdzenie pętli z Pythona:
    /// - `wykryto`: wynik `petla_powtorzen(ogon)` i udanego `agent.interrupt()` (jeśli interrupt się nie udał -> `false`).
    pub fn potwierdz_petle(&mut self, gdzie: u8, mono: f64, wall: f64, ogon: &[u8], wykryto: bool) -> WynikKarmienia {
        let mut wynik = WynikKarmienia::default();
        if wykryto && !self.straz.przerwana {
            self.straz.przerwana = true;
            self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
            let (probka, probka_surogat) = ostatnie_znaki_wtf8(ogon, 200);
            wynik.zdarzenia.push(Zdarzenie::RunPetla {
                timestamp: wall,
                gdzie,
                probka,
                probka_surogat,
            });
        }
        if let Some((w_mono, w_wall, delta, sur)) = self.wstrzymana_mysl.take() {
            self.dopisz_mysl_do_bufora(w_mono, w_wall, &delta, sur, &mut wynik);
        }
        wynik.mysl_aktywna = self.zaplanowane;
        wynik.arg_aktywna = self.arg_zaplanowane;
        wynik
    }

    /// Przetwarza paczkę zdarzeń wejściowych. Zatrzymuje się tylko, gdy trzeba sprawdzić pętlę
    /// powtórzeń w Pythonie (raz na ~2000 znaków) albo dochodzi do końca paczki.
    pub fn karm_paczke(&mut self, wejscia: &[Wejscie<'_>]) -> WynikKarmienia {
        let mut wynik = WynikKarmienia::default();
        for (idx, w) in wejscia.iter().enumerate() {
            match *w {
                Wejscie::Mysl {
                    mono,
                    wall,
                    sesja,
                    delta,
                } => {
                    if delta.is_empty() {
                        continue;
                    }
                    self.licz(mono, wall, sesja, 1, &mut wynik.zdarzenia);
                    let sur = ma_surogat_wtf8(delta);
                    if let Some((ogon, ogon_surogat)) =
                        self.straz.dopisz(0, delta, self.cfg.petla_okno, self.cfg.petla_co)
                    {
                        self.wstrzymana_mysl = Some((mono, wall, delta.to_vec(), sur));
                        wynik.sprawdz_petle = Some(ZapytaniePetli {
                            gdzie: 0,
                            timestamp: wall,
                            mono,
                            ogon,
                            ogon_surogat,
                            zjedzone: idx + 1,
                            dokonczenie_mysli: true,
                        });
                        wynik.mysl_aktywna = self.zaplanowane;
                        wynik.arg_aktywna = self.arg_zaplanowane;
                        return wynik;
                    }
                    self.dopisz_mysl_do_bufora(mono, wall, delta, sur, &mut wynik);
                }
                Wejscie::Tekst {
                    mono,
                    wall,
                    sesja,
                    delta,
                } => {
                    self.licz(mono, wall, sesja, 1, &mut wynik.zdarzenia);
                    self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
                    if !delta.is_empty()
                        && let Some((ogon, ogon_surogat)) =
                            self.straz.dopisz(1, delta, self.cfg.petla_okno, self.cfg.petla_co)
                    {
                        wynik.sprawdz_petle = Some(ZapytaniePetli {
                            gdzie: 1,
                            timestamp: wall,
                            mono,
                            ogon,
                            ogon_surogat,
                            zjedzone: idx + 1,
                            dokonczenie_mysli: false,
                        });
                        wynik.mysl_aktywna = self.zaplanowane;
                        wynik.arg_aktywna = self.arg_zaplanowane;
                        return wynik;
                    }
                }
                Wejscie::Argumenty {
                    mono,
                    wall,
                    sesja,
                    slot,
                    narzedzie,
                    kawalek,
                } => {
                    if kawalek.is_empty() {
                        continue;
                    }
                    self.licz(mono, wall, sesja, 1, &mut wynik.zdarzenia);
                    let parser = self.parsery.entry(slot.to_vec()).or_default();
                    let znana = parser.ma_sciezke();
                    let mut kod = Vec::new();
                    let kod_sur = parser.karm(kawalek, &mut kod);
                    let nowa_sciezka = if !znana {
                        parser.sciezka().map(|(b, s)| (b.to_vec(), s))
                    } else {
                        None
                    };
                    if kod.is_empty() && nowa_sciezka.is_none() {
                        continue;
                    }
                    let pos = if let Some(&i) = self.arg_indeks.get(slot) {
                        i
                    } else {
                        let i = self.arg_bufor.len();
                        self.arg_bufor.push(BuforArg {
                            slot: slot.to_vec(),
                            slot_surogat: ma_surogat_wtf8(slot),
                            tool: Vec::new(),
                            tool_surogat: false,
                            kawalki: Vec::new(),
                            kawalki_surogat: false,
                            path: None,
                        });
                        self.arg_indeks.insert(slot.to_vec(), i);
                        i
                    };
                    let b = &mut self.arg_bufor[pos];
                    if !narzedzie.is_empty() {
                        b.tool = narzedzie.to_vec();
                        b.tool_surogat = ma_surogat_wtf8(narzedzie);
                    }
                    if !kod.is_empty() {
                        b.kawalki.extend_from_slice(&kod);
                        b.kawalki_surogat |= kod_sur;
                    }
                    if let Some((sc, sc_sur)) = nowa_sciezka
                        && !sc.is_empty()
                    {
                        b.path = Some((sc, sc_sur));
                    }
                    if !self.arg_zaplanowane {
                        self.arg_zaplanowane = true;
                        let zwloka = (self.cfg.argumenty_koalescencja_s - (mono - self.arg_ostatnie_t))
                            .max(self.cfg.argumenty_min_zwloka_s);
                        wynik.zaplanuj_arg = Some(zwloka);
                    }
                }
                Wejscie::Narzedzie { mono, wall, nazwa } => {
                    self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
                    wynik.zdarzenia.push(Zdarzenie::ToolGenerating {
                        timestamp: wall,
                        tool: nazwa.to_vec(),
                        ma_surogat: ma_surogat_wtf8(nazwa),
                    });
                }
                Wejscie::Postep { mono, wall } => {
                    self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
                    self.fluszuj_argumenty(mono, wall, &mut wynik.zdarzenia);
                }
                Wejscie::FluszujMysl { mono, wall } => {
                    self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
                }
                Wejscie::FluszujArgumenty { mono, wall } => {
                    self.fluszuj_argumenty(mono, wall, &mut wynik.zdarzenia);
                }
                Wejscie::FluszujWszystko { mono, wall } => {
                    self.fluszuj_mysl(mono, wall, &mut wynik.zdarzenia);
                    self.fluszuj_argumenty(mono, wall, &mut wynik.zdarzenia);
                }
                Wejscie::Licz { mono, wall, sesja, ile } => {
                    self.licz(mono, wall, sesja, ile, &mut wynik.zdarzenia);
                }
            }
        }
        wynik.mysl_aktywna = self.zaplanowane;
        wynik.arg_aktywna = self.arg_zaplanowane;
        wynik
    }
}

/// Konwertuje konfigurację z obiektu JSON (opcjonalne pola -> domyślne wartości).
pub fn konfig_z_json(v: &Value) -> KonfigStrumienia {
    let mut cfg = KonfigStrumienia::default();
    if let Some(m) = v.as_object() {
        if let Some(x) = m.get("mysl_koalescencja_s").and_then(Value::as_f64) {
            cfg.mysl_koalescencja_s = x;
        }
        if let Some(x) = m.get("argumenty_koalescencja_s").and_then(Value::as_f64) {
            cfg.argumenty_koalescencja_s = x;
        }
        if let Some(x) = m.get("argumenty_min_zwloka_s").and_then(Value::as_f64) {
            cfg.argumenty_min_zwloka_s = x;
        }
        if let Some(x) = m.get("tempo_odstep_s").and_then(Value::as_f64) {
            cfg.tempo_odstep_s = x;
        }
        if let Some(x) = m.get("tempo_okno_s").and_then(Value::as_f64) {
            cfg.tempo_okno_s = x;
        }
        if let Some(x) = m.get("tempo_min_s").and_then(Value::as_f64) {
            cfg.tempo_min_s = x;
        }
        if let Some(x) = m.get("petla_okno").and_then(Value::as_u64) {
            cfg.petla_okno = x as usize;
        }
        if let Some(x) = m.get("petla_co").and_then(Value::as_u64) {
            cfg.petla_co = x as usize;
        }
        if let Some(x) = m.get("petla_rozne_linie").and_then(Value::as_f64) {
            cfg.petla_rozne_linie = x;
        }
    }
    cfg
}

/// Serializuje wynik karmienia do lekkiego formatu binarnego (little-endian),
/// żeby uniknąć narzutu `serde_json` i `json.loads` na gorącej ścieżce.
///
/// Nagłówek:
/// - `u8 flags`: bit 0 = `zaplanuj_mysl`, bit 1 = `zaplanuj_arg`, bit 2 = `sprawdz_petle`
/// - jeśli bit 0: `f64 zaplanuj_mysl`
/// - jeśli bit 1: `f64 zaplanuj_arg`
/// - jeśli bit 2: `u8 gdzie`, `f64 mono`, `f64 wall`, `u64 zjedzone`, `u8 ogon_surogat`, `u32 ogon_len`, `[u8]`
/// - `u32 liczba_zdarzen`
///
/// Każde zdarzenie:
/// - `u8 typ`:
///   - 1 = `reasoning.delta`: `f64 wall`, `u8 sur`, `u32 len`, `[u8]`
///   - 2 = `tool.generating`: `f64 wall`, `u8 sur`, `u32 len`, `[u8]`
///   - 3 = `tool.args`: `f64 wall`, `u8 flags` (bit0=tool_sur, bit1=slot_sur, bit2=delta_sur, bit3=ma_path, bit4=path_sur),
///     `u32 tool_len`, `tool`, `u32 slot_len`, `slot`, `u32 delta_len`, `delta`, (jeśli ma_path: `u32 path_len`, `path`)
///   - 4 = `run.tempo`: `f64 wall`, `i64 tokeny`, `f64 tps`
///   - 5 = `run.petla`: `f64 wall`, `u8 gdzie`, `u8 sur`, `u32 len`, `[u8]`
pub fn serializuj_wynik(w: &WynikKarmienia) -> Vec<u8> {
    let mut out = Vec::with_capacity(64 + w.zdarzenia.len() * 48);
    let mut flags = 0u8;
    if w.zaplanuj_mysl.is_some() {
        flags |= 1;
    }
    if w.zaplanuj_arg.is_some() {
        flags |= 2;
    }
    if w.sprawdz_petle.is_some() {
        flags |= 4;
    }
    if w.mysl_aktywna {
        flags |= 8;
    }
    if w.arg_aktywna {
        flags |= 16;
    }
    out.push(flags);
    if let Some(d) = w.zaplanuj_mysl {
        out.extend_from_slice(&d.to_le_bytes());
    }
    if let Some(d) = w.zaplanuj_arg {
        out.extend_from_slice(&d.to_le_bytes());
    }
    if let Some(p) = &w.sprawdz_petle {
        out.push(p.gdzie);
        out.extend_from_slice(&p.mono.to_le_bytes());
        out.extend_from_slice(&p.timestamp.to_le_bytes());
        out.extend_from_slice(&(p.zjedzone as u64).to_le_bytes());
        out.push(u8::from(p.ogon_surogat));
        out.extend_from_slice(&(p.ogon.len() as u32).to_le_bytes());
        out.extend_from_slice(&p.ogon);
    }
    out.extend_from_slice(&(w.zdarzenia.len() as u32).to_le_bytes());
    for z in &w.zdarzenia {
        match z {
            Zdarzenie::ReasoningDelta {
                timestamp,
                delta,
                ma_surogat,
            } => {
                out.push(1);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.push(u8::from(*ma_surogat));
                out.extend_from_slice(&(delta.len() as u32).to_le_bytes());
                out.extend_from_slice(delta);
            }
            Zdarzenie::ToolGenerating {
                timestamp,
                tool,
                ma_surogat,
            } => {
                out.push(2);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.push(u8::from(*ma_surogat));
                out.extend_from_slice(&(tool.len() as u32).to_le_bytes());
                out.extend_from_slice(tool);
            }
            Zdarzenie::ToolArgs {
                timestamp,
                tool,
                tool_surogat,
                slot,
                slot_surogat,
                delta,
                delta_surogat,
                path,
            } => {
                out.push(3);
                out.extend_from_slice(&timestamp.to_le_bytes());
                let mut f = 0u8;
                if *tool_surogat {
                    f |= 1;
                }
                if *slot_surogat {
                    f |= 2;
                }
                if *delta_surogat {
                    f |= 4;
                }
                if let Some((_, ps)) = path {
                    f |= 8;
                    if *ps {
                        f |= 16;
                    }
                }
                out.push(f);
                out.extend_from_slice(&(tool.len() as u32).to_le_bytes());
                out.extend_from_slice(tool);
                out.extend_from_slice(&(slot.len() as u32).to_le_bytes());
                out.extend_from_slice(slot);
                out.extend_from_slice(&(delta.len() as u32).to_le_bytes());
                out.extend_from_slice(delta);
                if let Some((p, _)) = path {
                    out.extend_from_slice(&(p.len() as u32).to_le_bytes());
                    out.extend_from_slice(p);
                }
            }
            Zdarzenie::RunTempo { timestamp, tokeny, tps } => {
                out.push(4);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.extend_from_slice(&tokeny.to_le_bytes());
                out.extend_from_slice(&tps.to_le_bytes());
            }
            Zdarzenie::RunPetla {
                timestamp,
                gdzie,
                probka,
                probka_surogat,
            } => {
                out.push(5);
                out.extend_from_slice(&timestamp.to_le_bytes());
                out.push(*gdzie);
                out.push(u8::from(*probka_surogat));
                out.extend_from_slice(&(probka.len() as u32).to_le_bytes());
                out.extend_from_slice(probka);
            }
        }
    }
    out
}

fn czytaj_u8(buf: &[u8], pos: &mut usize) -> Option<u8> {
    let b = *buf.get(*pos)?;
    *pos += 1;
    Some(b)
}

fn czytaj_u32(buf: &[u8], pos: &mut usize) -> Option<u32> {
    let s = buf.get(*pos..*pos + 4)?;
    *pos += 4;
    Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
}

fn czytaj_i64(buf: &[u8], pos: &mut usize) -> Option<i64> {
    let s = buf.get(*pos..*pos + 8)?;
    *pos += 8;
    Some(i64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn czytaj_f64(buf: &[u8], pos: &mut usize) -> Option<f64> {
    let s = buf.get(*pos..*pos + 8)?;
    *pos += 8;
    Some(f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
}

fn czytaj_bajty<'a>(buf: &'a [u8], pos: &mut usize) -> Option<&'a [u8]> {
    let len = czytaj_u32(buf, pos)? as usize;
    let s = buf.get(*pos..*pos + len)?;
    *pos += len;
    Some(s)
}

/// Dekoduje paczkę wejściową z formatu binarnego (little-endian).
/// Pierwsze `u32` = liczba wpisów; potem wpisy z 1-bajtowym tagiem:
/// - 1 = Mysl: `f64 mono`, `f64 wall`, `i64 sesja`, `bytes delta`
/// - 2 = Tekst: `f64 mono`, `f64 wall`, `i64 sesja`, `bytes delta`
/// - 3 = Argumenty: `f64 mono`, `f64 wall`, `i64 sesja`, `bytes slot`, `bytes narzedzie`, `bytes kawalek`
/// - 4 = Narzedzie: `f64 mono`, `f64 wall`, `bytes nazwa`
/// - 5 = Postep: `f64 mono`, `f64 wall`
/// - 6 = FluszujMysl: `f64 mono`, `f64 wall`
/// - 7 = FluszujArgumenty: `f64 mono`, `f64 wall`
/// - 8 = FluszujWszystko: `f64 mono`, `f64 wall`
/// - 9 = Licz: `f64 mono`, `f64 wall`, `i64 sesja`, `i64 ile`
pub fn dekoduj_paczke(buf: &[u8]) -> Option<Vec<Wejscie<'_>>> {
    let mut pos = 0;
    let ile = czytaj_u32(buf, &mut pos)? as usize;
    let mut out = Vec::with_capacity(ile);
    for _ in 0..ile {
        let tag = czytaj_u8(buf, &mut pos)?;
        let w = match tag {
            1 => Wejscie::Mysl {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
                sesja: czytaj_i64(buf, &mut pos)?,
                delta: czytaj_bajty(buf, &mut pos)?,
            },
            2 => Wejscie::Tekst {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
                sesja: czytaj_i64(buf, &mut pos)?,
                delta: czytaj_bajty(buf, &mut pos)?,
            },
            3 => Wejscie::Argumenty {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
                sesja: czytaj_i64(buf, &mut pos)?,
                slot: czytaj_bajty(buf, &mut pos)?,
                narzedzie: czytaj_bajty(buf, &mut pos)?,
                kawalek: czytaj_bajty(buf, &mut pos)?,
            },
            4 => Wejscie::Narzedzie {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
                nazwa: czytaj_bajty(buf, &mut pos)?,
            },
            5 => Wejscie::Postep {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
            },
            6 => Wejscie::FluszujMysl {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
            },
            7 => Wejscie::FluszujArgumenty {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
            },
            8 => Wejscie::FluszujWszystko {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
            },
            9 => Wejscie::Licz {
                mono: czytaj_f64(buf, &mut pos)?,
                wall: czytaj_f64(buf, &mut pos)?,
                sesja: czytaj_i64(buf, &mut pos)?,
                ile: czytaj_i64(buf, &mut pos)?,
            },
            _ => return None,
        };
        out.push(w);
    }
    if pos != buf.len() {
        return None;
    }
    Some(out)
}

/// Konwertuje pojedyncze zdarzenie do `serde_json::Value` (użyteczne w testach i porównaniach).
pub fn zdarzenie_na_json(z: &Zdarzenie, run_id: &str) -> Value {
    let mut m = Map::new();
    match z {
        Zdarzenie::ReasoningDelta { timestamp, delta, .. } => {
            m.insert("event".to_owned(), Value::String("reasoning.delta".to_owned()));
            m.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
            m.insert("timestamp".to_owned(), Value::from(*timestamp));
            m.insert(
                "delta".to_owned(),
                Value::String(String::from_utf8_lossy(delta).into_owned()),
            );
        }
        Zdarzenie::ToolGenerating { timestamp, tool, .. } => {
            m.insert("event".to_owned(), Value::String("tool.generating".to_owned()));
            m.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
            m.insert("timestamp".to_owned(), Value::from(*timestamp));
            m.insert(
                "tool".to_owned(),
                Value::String(String::from_utf8_lossy(tool).into_owned()),
            );
        }
        Zdarzenie::ToolArgs {
            timestamp,
            tool,
            slot,
            delta,
            path,
            ..
        } => {
            m.insert("event".to_owned(), Value::String("tool.args".to_owned()));
            m.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
            m.insert("timestamp".to_owned(), Value::from(*timestamp));
            m.insert(
                "tool".to_owned(),
                Value::String(String::from_utf8_lossy(tool).into_owned()),
            );
            m.insert(
                "slot".to_owned(),
                Value::String(String::from_utf8_lossy(slot).into_owned()),
            );
            m.insert(
                "delta".to_owned(),
                Value::String(String::from_utf8_lossy(delta).into_owned()),
            );
            if let Some((p, _)) = path {
                m.insert(
                    "path".to_owned(),
                    Value::String(String::from_utf8_lossy(p).into_owned()),
                );
            }
        }
        Zdarzenie::RunTempo { timestamp, tokeny, tps } => {
            m.insert("event".to_owned(), Value::String("run.tempo".to_owned()));
            m.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
            m.insert("timestamp".to_owned(), Value::from(*timestamp));
            m.insert("tokeny".to_owned(), Value::from(*tokeny));
            m.insert("tps".to_owned(), Value::from(*tps));
        }
        Zdarzenie::RunPetla {
            timestamp,
            gdzie,
            probka,
            ..
        } => {
            m.insert("event".to_owned(), Value::String("run.petla".to_owned()));
            m.insert("run_id".to_owned(), Value::String(run_id.to_owned()));
            m.insert("timestamp".to_owned(), Value::from(*timestamp));
            m.insert(
                "gdzie".to_owned(),
                Value::String(if *gdzie == 0 { "mysl" } else { "tekst" }.to_owned()),
            );
            m.insert(
                "probka".to_owned(),
                Value::String(String::from_utf8_lossy(probka).into_owned()),
            );
        }
    }
    Value::Object(m)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mysl_koalescencja_i_flush_przed_narzedziem() {
        let mut s = StanPrzebiegu::new(0, KonfigStrumienia::default());
        let w = s.karm_paczke(&[
            Wejscie::Mysl {
                mono: 10.0,
                wall: 100.0,
                sesja: 0,
                delta: b"Najpierw ",
            },
            Wejscie::Mysl {
                mono: 10.005,
                wall: 100.005,
                sesja: 0,
                delta: b"sprawdzam ",
            },
            Wejscie::Mysl {
                mono: 10.010,
                wall: 100.010,
                sesja: 0,
                delta: b"pliki.",
            },
            Wejscie::Narzedzie {
                mono: 10.011,
                wall: 100.011,
                nazwa: b"write_file",
            },
        ]);
        assert_eq!(w.zdarzenia.len(), 3);
        match &w.zdarzenia[0] {
            Zdarzenie::ReasoningDelta { delta, .. } => assert_eq!(delta, b"Najpierw "),
            other => panic!("nieoczekiwane: {other:?}"),
        }
        match &w.zdarzenia[1] {
            Zdarzenie::ReasoningDelta { delta, .. } => assert_eq!(delta, b"sprawdzam pliki."),
            other => panic!("nieoczekiwane: {other:?}"),
        }
        match &w.zdarzenia[2] {
            Zdarzenie::ToolGenerating { tool, .. } => assert_eq!(tool, b"write_file"),
            other => panic!("nieoczekiwane: {other:?}"),
        }
    }

    #[test]
    fn petla_powtorzen_splitlines_pythona() {
        let linia_a = "Actually, wait. Let me reconsider whether the loop is correct here.";
        let mut tekst = String::new();
        for i in 0..160 {
            tekst.push_str(linia_a);
            tekst.push_str(if i % 2 == 0 { "\u{2028}" } else { "\r\n" });
        }
        assert!(petla_powtorzen_str(&tekst, PETLA_OKNO, PETLA_ROZNE_LINIE, |_| true));
        assert!(!petla_powtorzen_str(&tekst, PETLA_OKNO, PETLA_ROZNE_LINIE, |_| false));
        assert!(!petla_powtorzen_str("krotki", PETLA_OKNO, PETLA_ROZNE_LINIE, |_| true));
        // > 20% różnych linii (30 różnych w 100 liniach)
        let rozny: String = (0..160)
            .map(|i| format!("Linia numer {i:03} ma troche inna tresc niz pozostale linie w tym oknie.\n"))
            .collect();
        assert!(!petla_powtorzen_str(&rozny, PETLA_OKNO, PETLA_ROZNE_LINIE, |_| true));
    }

    #[test]
    fn tempo_liczy_okno_i_reset_sesji() {
        let cfg = KonfigStrumienia {
            tempo_odstep_s: 0.0,
            ..Default::default()
        };
        let mut s = StanPrzebiegu::new(50, cfg);
        let w = s.karm_paczke(&[
            Wejscie::Licz {
                mono: 1.0,
                wall: 10.0,
                sesja: 50,
                ile: 1,
            },
            Wejscie::Licz {
                mono: 1.5,
                wall: 10.5,
                sesja: 50,
                ile: 1,
            },
            Wejscie::Licz {
                mono: 2.0,
                wall: 11.0,
                sesja: 750,
                ile: 1,
            },
        ]);
        assert_eq!(w.zdarzenia.len(), 2);
        match &w.zdarzenia[0] {
            Zdarzenie::RunTempo { tokeny, tps, .. } => {
                assert_eq!(*tokeny, 2);
                assert_eq!(*tps, 2.0);
            }
            other => panic!("nieoczekiwane: {other:?}"),
        }
        match &w.zdarzenia[1] {
            Zdarzenie::RunTempo { tokeny, tps, .. } => {
                assert_eq!(*tokeny, 701);
                assert_eq!(*tps, 2.0);
            }
            other => panic!("nieoczekiwane: {other:?}"),
        }
    }
}
