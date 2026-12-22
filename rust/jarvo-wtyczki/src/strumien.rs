//! Strumień tury dla panelu (wtyczka `jarvo-sesje`): myśl, kod pisany w argumentach narzędzi, tempo i strażnik pętli
//! powtórzeń. Stan każdego przebiegu `/v1/runs` leży tutaj; Python podaje kawałki i wysyła gotowe zdarzenia.

use std::collections::{HashMap, HashSet, VecDeque};
use std::fs;
use std::path::Path;
use std::sync::{LazyLock, Mutex, PoisonError};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use jarvo_fundament::blad::{Blad, Rodzaj};
use serde_json::{Value, json};

/// Najwyżej ok. 30 paczek na sekundę.
const KOALESCENCJA_S: f64 = 0.032;
/// Kod nigdy przed `tool.generating` tego narzędzia (oba idą przez pętlę bramy).
const ZWLOKA_KODU_S: f64 = 0.004;
/// `run.tempo` najwyżej raz na sekundę, liczone z kawałków ostatnich 2 s i z odcinka co najmniej 0,25 s.
const TEMPO_CO_S: f64 = 1.0;
const TEMPO_OKNO_S: f64 = 2.0;
const TEMPO_MIN_S: f64 = 0.25;
/// Pętla: co 2 tys. znaków, na ostatnich 8 tys., gdy różnych linii jest najwyżej co piąta. Miarę Hermesa dokłada
/// Python. Kod narzędzi bywa słusznie powtarzalny, więc go nie sprawdzamy.
const PETLA_OKNO: usize = 8000;
const PETLA_CO: usize = 2000;
const PETLA_PROBKA: usize = 200;
const SCIEZKA_MAX: usize = 1000;

const KLUCZE_KODU: [&str; 5] = ["content", "new_string", "patch", "code", "command"];
const KLUCZE_SCIEZKI: [&str; 2] = ["path", "file_path"];

#[derive(Clone, Copy, PartialEq, Default)]
enum Napis {
    #[default]
    Poza,
    Klucz,
    Kod,
    Sciezka,
    Inny,
}

/// Przyrostowy odczyt argumentów narzędzia, które model pisze jako JSON w kawałkach dowolnej długości: treść
/// pierwszego klucza z `KLUCZE_KODU` na najwyższym poziomie i domknięta ścieżka. Koszt liniowy w długości.
#[derive(Default)]
struct Argumenty {
    glebokosc: i32,
    czeka_klucz: bool,
    napis: Napis,
    klucz: String,
    /// `None` poza ucieczką, `""` po odwrotnym ukośniku, `uXXXX` w trakcie kodu znaku.
    ucieczka: Option<String>,
    /// Pierwsza połowa pary zastępczej UTF-16.
    wysoki: Option<u32>,
    klucz_kodu: Option<String>,
    pisana_sciezka: String,
    sciezka: Option<String>,
}

impl Argumenty {
    fn znak(&mut self, z: char, kod: &mut String) {
        match self.napis {
            Napis::Klucz => self.klucz.push(z),
            Napis::Kod => kod.push(z),
            Napis::Sciezka if self.pisana_sciezka.len() < SCIEZKA_MAX => self.pisana_sciezka.push(z),
            _ => {}
        }
    }

    /// Pierwsza połowa pary bez drugiej: znak zastępczy.
    fn bez_pary(&mut self, kod: &mut String) {
        if self.wysoki.take().is_some() {
            self.znak('\u{fffd}', kod);
        }
    }

    fn po_ucieczce(&mut self, z: char, mut ucieczka: String, kod: &mut String) {
        if ucieczka.is_empty() && z != 'u' {
            self.bez_pary(kod);
            let z = match z {
                'n' => '\n',
                't' => '\t',
                'r' => '\r',
                'b' => '\u{8}',
                'f' => '\u{c}',
                inny => inny,
            };
            return self.znak(z, kod);
        }
        ucieczka.push(z);
        if ucieczka.chars().count() < 5 {
            self.ucieczka = Some(ucieczka);
            return;
        }
        let punkt = u32::from_str_radix(&ucieczka[1..], 16).unwrap_or(0xfffd);
        let z = match punkt {
            0xd800..0xdc00 => {
                self.bez_pary(kod);
                self.wysoki = Some(punkt);
                return;
            }
            0xdc00..0xe000 => self
                .wysoki
                .take()
                .and_then(|w| char::from_u32(0x10000 + ((w - 0xd800) << 10) + (punkt - 0xdc00))),
            _ => {
                self.bez_pary(kod);
                char::from_u32(punkt)
            }
        };
        self.znak(z.unwrap_or('\u{fffd}'), kod);
    }

    fn koniec_napisu(&mut self) {
        if self.napis == Napis::Sciezka {
            self.sciezka = Some(std::mem::take(&mut self.pisana_sciezka));
        }
        self.napis = Napis::Poza;
    }

    fn poczatek_napisu(&mut self) {
        let klucz = self.klucz.as_str();
        self.napis = if self.glebokosc != 1 {
            Napis::Inny
        } else if self.czeka_klucz {
            self.klucz.clear();
            Napis::Klucz
        } else if KLUCZE_KODU.contains(&klucz) && self.klucz_kodu.as_deref().is_none_or(|k| k == klucz) {
            self.klucz_kodu = Some(klucz.to_owned());
            Napis::Kod
        } else if KLUCZE_SCIEZKI.contains(&klucz) && self.sciezka.is_none() {
            Napis::Sciezka
        } else {
            Napis::Inny
        };
    }

    /// Nowy fragment kodu z tego kawałka JSON-u.
    fn karm(&mut self, kawalek: &str) -> String {
        let mut kod = String::new();
        for z in kawalek.chars() {
            if self.napis != Napis::Poza {
                if let Some(ucieczka) = self.ucieczka.take() {
                    self.po_ucieczce(z, ucieczka, &mut kod);
                } else if z == '\\' {
                    self.ucieczka = Some(String::new());
                } else {
                    self.bez_pary(&mut kod);
                    if z == '"' {
                        self.koniec_napisu();
                    } else {
                        self.znak(z, &mut kod);
                    }
                }
                continue;
            }
            match z {
                '"' => self.poczatek_napisu(),
                '{' | '[' => {
                    self.glebokosc += 1;
                    self.czeka_klucz = z == '{' && self.glebokosc == 1;
                }
                '}' | ']' => self.glebokosc -= 1,
                ':' if self.glebokosc == 1 => self.czeka_klucz = false,
                ',' if self.glebokosc == 1 => self.czeka_klucz = true,
                _ => {}
            }
        }
        kod
    }
}

/// Kod jednego wywołania narzędzia czekający na wysłanie.
#[derive(Default)]
struct Paczka {
    slot: String,
    narzedzie: String,
    kod: String,
    sciezka: Option<String>,
}

#[derive(Default)]
struct Ogon {
    tekst: String,
    od: usize,
}

impl Ogon {
    /// Ostatnie `PETLA_OKNO` znaków, gdy pora na sprawdzenie i linie się powtarzają.
    fn podejrzany(&mut self, delta: &str) -> Option<&str> {
        self.tekst.push_str(delta);
        self.od += delta.chars().count();
        if self.od < PETLA_CO {
            return None;
        }
        self.od = 0;
        let nadmiar = self.tekst.chars().count().checked_sub(PETLA_OKNO)?;
        if let Some((i, _)) = self.tekst.char_indices().nth(nadmiar) {
            self.tekst.drain(..i);
        }
        let linie: Vec<&str> = self.tekst.lines().map(str::trim).filter(|l| !l.is_empty()).collect();
        let rozne = linie.iter().collect::<HashSet<_>>().len();
        (linie.len() < 10 || rozne * 5 <= linie.len()).then_some(&self.tekst)
    }
}

#[derive(Default)]
struct Wynik {
    zdarzenia: Vec<Value>,
    /// Za ile sekund zawołać `fluszuj`.
    za: Option<f64>,
    /// Ogon do sprawdzenia miarą Hermesa.
    petla: Option<String>,
}

struct Strumien {
    run_id: String,
    baza: i64,
    sesja: i64,
    wywolanie: i64,
    okno: VecDeque<f64>,
    tempo_wyslane: f64,
    mysl: String,
    paczki: Vec<Paczka>,
    parsery: HashMap<String, Argumenty>,
    zaplanowane: bool,
    ostatnio: f64,
    ogon_mysli: Ogon,
    ogon_tekstu: Ogon,
    przerwana: bool,
}

impl Strumien {
    fn nowy(run_id: &str, tokeny: i64) -> Self {
        Self {
            run_id: run_id.to_owned(),
            baza: tokeny,
            sesja: tokeny,
            wywolanie: 0,
            okno: VecDeque::new(),
            tempo_wyslane: f64::NEG_INFINITY,
            mysl: String::new(),
            paczki: Vec::new(),
            parsery: HashMap::new(),
            zaplanowane: false,
            ostatnio: f64::NEG_INFINITY,
            ogon_mysli: Ogon::default(),
            ogon_tekstu: Ogon::default(),
            przerwana: false,
        }
    }

    fn zdarzenie(&self, nazwa: &str, pola: Value) -> Value {
        let czas = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0.0, |d| d.as_secs_f64());
        let mut z = json!({"event": nazwa, "run_id": self.run_id, "timestamp": czas});
        if let (Value::Object(z), Value::Object(pola)) = (&mut z, pola) {
            z.extend(pola);
        }
        z
    }

    /// Kawałek strumienia modelu: tokeny zakończonych wywołań tej tury i kawałki bieżącego.
    fn licz(&mut self, tokeny: i64, teraz: f64, w: &mut Wynik) {
        if tokeny != self.sesja {
            self.sesja = tokeny;
            self.wywolanie = 0;
            self.ogon_mysli = Ogon::default();
            self.ogon_tekstu = Ogon::default();
        }
        self.wywolanie += 1;
        self.okno.push_back(teraz);
        while self.okno.front().is_some_and(|t| teraz - t > TEMPO_OKNO_S) {
            self.okno.pop_front();
        }
        let odcinek = teraz - self.okno[0];
        if teraz - self.tempo_wyslane >= TEMPO_CO_S && odcinek >= TEMPO_MIN_S {
            self.tempo_wyslane = teraz;
            let tps = (self.okno.len() - 1) as f64 / odcinek;
            w.zdarzenia.push(self.zdarzenie(
                "run.tempo",
                json!({"tokeny": (tokeny - self.baza).max(0) + self.wywolanie, "tps": (tps * 10.0).round() / 10.0}),
            ));
        }
    }

    fn wyslij_mysl(&mut self, teraz: f64, w: &mut Wynik) {
        if !self.mysl.is_empty() {
            let delta = std::mem::take(&mut self.mysl);
            w.zdarzenia
                .push(self.zdarzenie("reasoning.delta", json!({"delta": delta})));
            self.ostatnio = teraz;
        }
    }

    fn wyslij_kod(&mut self, teraz: f64, w: &mut Wynik) {
        for p in std::mem::take(&mut self.paczki) {
            let mut pola = json!({"tool": p.narzedzie, "slot": p.slot, "delta": p.kod});
            if let Some(sciezka) = p.sciezka {
                pola["path"] = sciezka.into();
            }
            w.zdarzenia.push(self.zdarzenie("tool.args", pola));
            self.ostatnio = teraz;
        }
    }

    fn zaplanuj(&mut self, najmniej: f64, teraz: f64, w: &mut Wynik) {
        if !self.zaplanowane {
            self.zaplanowane = true;
            w.za = Some((KOALESCENCJA_S - (teraz - self.ostatnio)).max(najmniej));
        }
    }

    fn mysl(&mut self, delta: &str, tokeny: i64, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        self.licz(tokeny, teraz, &mut w);
        self.mysl.push_str(delta);
        if !self.przerwana {
            w.petla = self.ogon_mysli.podejrzany(delta).map(str::to_owned);
        }
        if teraz - self.ostatnio >= KOALESCENCJA_S && !self.zaplanowane {
            self.wyslij_mysl(teraz, &mut w);
        } else {
            self.zaplanuj(0.0, teraz, &mut w);
        }
        w
    }

    /// Tekst odpowiedzi idzie do panelu przez Hermesa; tu tylko myśl przed nim, tempo i strażnik.
    fn tekst(&mut self, delta: &str, tokeny: i64, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        self.licz(tokeny, teraz, &mut w);
        self.wyslij_mysl(teraz, &mut w);
        if !self.przerwana {
            w.petla = self.ogon_tekstu.podejrzany(delta).map(str::to_owned);
        }
        w
    }

    fn argumenty(&mut self, slot: &str, narzedzie: &str, delta: &str, tokeny: i64, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        self.licz(tokeny, teraz, &mut w);
        let parser = self.parsery.entry(slot.to_owned()).or_default();
        let znana = parser.sciezka.is_some();
        let kod = parser.karm(delta);
        let sciezka = parser.sciezka.clone().filter(|_| !znana);
        if kod.is_empty() && sciezka.is_none() {
            return w;
        }
        let i = self.paczki.iter().position(|p| p.slot == slot).unwrap_or_else(|| {
            self.paczki.push(Paczka {
                slot: slot.to_owned(),
                ..Paczka::default()
            });
            self.paczki.len() - 1
        });
        let paczka = &mut self.paczki[i];
        if !narzedzie.is_empty() {
            narzedzie.clone_into(&mut paczka.narzedzie);
        }
        paczka.kod.push_str(&kod);
        if let Some(s) = sciezka.filter(|s| !s.is_empty()) {
            paczka.sciezka = Some(s);
        }
        self.zaplanuj(ZWLOKA_KODU_S, teraz, &mut w);
        w
    }

    fn generuje(&mut self, narzedzie: &str, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        self.wyslij_mysl(teraz, &mut w);
        w.zdarzenia
            .push(self.zdarzenie("tool.generating", json!({"tool": narzedzie})));
        w
    }

    fn fluszuj(&mut self, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        self.zaplanowane = false;
        self.wyslij_mysl(teraz, &mut w);
        self.wyslij_kod(teraz, &mut w);
        w
    }

    /// Hermes potwierdził pętlę i tura jest przerwana.
    fn petla(&mut self, gdzie: &str, ogon: &str, teraz: f64) -> Wynik {
        let mut w = Wynik::default();
        if !std::mem::replace(&mut self.przerwana, true) {
            self.wyslij_mysl(teraz, &mut w);
            let od = ogon.chars().count().saturating_sub(PETLA_PROBKA);
            let probka: String = ogon.chars().skip(od).collect();
            w.zdarzenia
                .push(self.zdarzenie("run.petla", json!({"gdzie": gdzie, "probka": probka})));
        }
        w
    }
}

/// Pełne cele podagentów w `jarvo-cele.json` ich delegacji (manifest Hermesa ucina cel do 300 znaków).
fn cele(katalog: &str, args: &Value, wynik: &Value) -> Result<bool, Blad> {
    let rozwin = |v: &Value| match v {
        Value::String(s) => serde_json::from_str(s).unwrap_or(Value::Null),
        v => v.clone(),
    };
    let (args, wynik) = (rozwin(args), rozwin(wynik));
    let id = wynik["delegation_id"].as_str().unwrap_or_default();
    let poprawny = id.strip_prefix("deleg_").is_some_and(|h| {
        (6..=32).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
    });
    let katalog = Path::new(katalog).join(id);
    let zadania = args["tasks"].as_array().cloned().unwrap_or_else(|| vec![args]);
    let cele: Vec<Value> = zadania
        .iter()
        .filter(|t| t.is_object())
        .map(|t| json!({"cel": t["goal"].as_str().unwrap_or(""), "kontekst": t["context"].as_str().unwrap_or("")}))
        .collect();
    if !poprawny || !katalog.is_dir() || cele.is_empty() {
        return Ok(false);
    }
    let tmp = katalog.join("jarvo-cele.tmp");
    fs::write(&tmp, json!({"zadania": cele}).to_string())
        .and_then(|()| fs::rename(&tmp, katalog.join("jarvo-cele.json")))
        .map_err(|e| Blad::systemu(e, &tmp))?;
    Ok(true)
}

static PRZEBIEGI: LazyLock<Mutex<HashMap<String, Strumien>>> = LazyLock::new(Mutex::default);
static START: LazyLock<Instant> = LazyLock::new(Instant::now);

/// `otworz` {run, tokeny}, `mysl` i `tekst` {run, delta, tokeny}, `argumenty` {run, slot, narzedzie, delta, tokeny},
/// `generuje` {run, narzedzie}, `fluszuj` {run}, `petla` {run, gdzie, ogon}, `zamknij` {run}: oddają
/// `[zdarzenia, za_ile_s_fluszuj, ogon_do_sprawdzenia]`. `cele` {katalog, args, wynik}: czy zapisano.
pub fn wywolaj(op: &str, dane: &Value) -> Result<Value, Blad> {
    let pole = |nazwa: &str| crate::pole(dane, nazwa);
    if op == "cele" {
        return cele(pole("katalog")?, &dane["args"], &dane["wynik"]).map(Value::Bool);
    }
    let tokeny = dane["tokeny"].as_i64().unwrap_or(0);
    let teraz = START.elapsed().as_secs_f64();
    let run = pole("run")?;
    let mut przebiegi = PRZEBIEGI.lock().unwrap_or_else(PoisonError::into_inner);
    if op == "otworz" {
        przebiegi.insert(run.to_owned(), Strumien::nowy(run, tokeny));
        return Ok(Value::Null);
    }
    let Some(s) = przebiegi.get_mut(run) else {
        return Ok(json!([[], null, null])); // spóźnione `fluszuj` po końcu tury
    };
    let w = match op {
        "mysl" => s.mysl(pole("delta")?, tokeny, teraz),
        "tekst" => s.tekst(pole("delta")?, tokeny, teraz),
        "argumenty" => s.argumenty(pole("slot")?, pole("narzedzie")?, pole("delta")?, tokeny, teraz),
        "generuje" => s.generuje(pole("narzedzie")?, teraz),
        "petla" => s.petla(pole("gdzie")?, pole("ogon")?, teraz),
        "fluszuj" => s.fluszuj(teraz),
        "zamknij" => {
            let w = s.fluszuj(teraz);
            przebiegi.remove(run);
            w
        }
        _ => {
            return Err(Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("nieznana operacja strumienia: {op}"),
            ));
        }
    };
    Ok(json!([w.zdarzenia, w.za, w.petla]))
}

#[cfg(test)]
mod testy {
    use super::*;

    #[test]
    fn kod_z_kazdego_podzialu_jsonu() {
        let kod = "linia \"1\"\n\tC:\\ścieżka\\plik\\n 😀 \u{2028} koniec\\";
        let przypadki = [
            (
                json!({"path": "gra/index.html", "content": kod, "extra": {"content": "nie"}}),
                kod,
                Some("gra/index.html"),
            ),
            (json!({"content": kod, "path": "a.txt"}), kod, Some("a.txt")),
            (
                json!({"files": [{"content": "nie", "path": "nie"}], "content": "tak"}),
                "tak",
                None,
            ),
            (json!({"content": kod, "new_string": "drugi klucz"}), kod, None),
        ];
        for (args, oczekiwany, sciezka) in przypadki {
            let zwykly = args.to_string();
            let mut ascii = String::new();
            for z in zwykly.chars() {
                if z.is_ascii() {
                    ascii.push(z);
                } else {
                    for polowa in z.encode_utf16(&mut [0; 2]) {
                        ascii.push_str(&format!("\\u{polowa:04X}"));
                    }
                }
            }
            for tekst in [zwykly, ascii] {
                let znaki: Vec<char> = tekst.chars().collect();
                for dlugosc in [1, 2, 7, znaki.len()] {
                    let mut p = Argumenty::default();
                    let wynik: String = znaki
                        .chunks(dlugosc)
                        .map(|k| p.karm(&k.iter().collect::<String>()))
                        .collect();
                    assert_eq!(wynik, oczekiwany, "{tekst} po {dlugosc}");
                    assert_eq!(p.sciezka.as_deref(), sciezka);
                }
            }
        }
    }

    #[test]
    fn mysl_od_razu_potem_paczkami_i_przed_narzedziem() {
        let mut s = Strumien::nowy("r", 0);
        assert_eq!(s.mysl("a", 0, 1.0).zdarzenia[0]["delta"], "a");
        let w = s.mysl("b", 0, 1.01);
        assert!(w.zdarzenia.is_empty() && (w.za.unwrap() - 0.022).abs() < 1e-9);
        assert!(s.mysl("c", 0, 1.02).za.is_none());
        let w = s.generuje("write_file", 1.03);
        assert_eq!(w.zdarzenia[0]["delta"], "bc");
        assert_eq!(w.zdarzenia[1]["event"], "tool.generating");
        let w = s.argumenty("1.0", "write_file", r#"{"path": "a.py", "content": "x"#, 0, 1.031);
        assert!(w.zdarzenia.is_empty());
        let w = s.fluszuj(1.05);
        assert_eq!(w.zdarzenia[0]["path"], "a.py");
        assert_eq!(w.zdarzenia[0]["delta"], "x");
        assert!(s.fluszuj(1.06).zdarzenia.is_empty());
    }

    #[test]
    fn tempo_z_zakonczonych_wywolan_i_biezacych_kawalkow() {
        let mut s = Strumien::nowy("r", 50);
        for i in 0..10 {
            s.tekst("x", 50, f64::from(i) * 0.1);
        }
        let mut tempo = Vec::new();
        for i in 0..20 {
            tempo.extend(s.tekst("x", 750, 5.0 + f64::from(i) * 0.02).zdarzenia);
        }
        assert_eq!(tempo.len(), 1);
        assert_eq!(tempo[0]["tokeny"], 700 + 14);
        assert_eq!(tempo[0]["tps"], 50.0);
    }

    #[test]
    fn petla_powtorzen_raz_a_rozne_linie_nie() {
        let mut s = Strumien::nowy("r", 0);
        let ogony: Vec<String> = (0..400)
            .filter_map(|_| s.mysl("Actually, wait. Let me reconsider.\n", 0, 1.0).petla)
            .collect();
        assert!(!ogony.is_empty() && ogony[0].chars().count() == PETLA_OKNO);
        let w = s.petla("mysl", &ogony[0], 1.0);
        let petla = w.zdarzenia.last().unwrap();
        assert_eq!(petla["event"], "run.petla");
        assert_eq!(petla["probka"].as_str().unwrap().chars().count(), PETLA_PROBKA);
        assert!(s.petla("mysl", &ogony[0], 1.0).zdarzenia.is_empty());
        let mut s = Strumien::nowy("r", 0);
        assert!((0..900).all(|i| s.tekst(&format!("wiersz {i}: inna treść\n"), 0, 1.0).petla.is_none()));
    }
}
