//! Główne tematy: jedna notatka `tematy/<nazwa>` na ważny wątek, z tymi samymi sekcjami w każdym skarbcu.
//!
//! Tu jest format (sekcje i ich linie) i licznik; wpisy dopisuje kompilacja (`jarvo-wiedza`), nigdy nie przepisując całości.

use std::fs;
use std::sync::LazyLock;

use regex::Regex;
use serde_json::{Map, Value, json};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{dumps, parsuj};

use crate::skarbiec::{Skarbiec, czas_epoch, czytaj_tekst_zastepczo};

/// Folder głównych tematów.
pub const TEMATY: &str = "tematy";
/// Najstarsze linie tematów, przeniesione dosłownie, gdy sekcja przekroczy limit.
pub const DZIENNIKI: &str = "tematy/dziennik";
/// Decyzje o tagach i licznik wpisów, w skarbcu (kopia i git razem z notatkami).
pub(crate) const PLIK_TEMATOW: &str = ".tematy.json";
/// Tyle rozmów o temacie bez żadnego wpisu oznacza, że temat stoi.
pub(crate) const STOI_ROZMOW: i64 = 3;
const LICZNIK_DNI: f64 = 7.0;

/// Stała sekcja tematu: klucz we wpisie modelu, nagłówek i limit linii (nadmiar idzie do Dziennika).
#[derive(Debug, Clone, Copy)]
pub struct Sekcja {
    pub klucz: &'static str,
    pub tytul: &'static str,
    pub tytul_en: &'static str,
    pub limit: usize,
}

impl Sekcja {
    /// Nagłówek sekcji w języku właściciela.
    pub fn naglowek(&self, en: bool) -> &'static str {
        if en { self.tytul_en } else { self.tytul }
    }
}

pub static SEKCJE: [Sekcja; 7] = [
    Sekcja {
        klucz: "stan",
        tytul: "Stan teraz",
        tytul_en: "Now",
        limit: 12,
    },
    Sekcja {
        klucz: "decyzja",
        tytul: "Decyzje właściciela",
        tytul_en: "Decisions",
        limit: 60,
    },
    Sekcja {
        klucz: "plan",
        tytul: "Plan",
        tytul_en: "Plan",
        limit: 25,
    },
    Sekcja {
        klucz: "nauka",
        tytul: "Czego się nauczyliśmy",
        tytul_en: "What we learned",
        limit: 50,
    },
    Sekcja {
        klucz: "link",
        tytul: "Linki i badania",
        tytul_en: "Links",
        limit: 50,
    },
    Sekcja {
        klucz: "pytanie",
        tytul: "Otwarte pytania",
        tytul_en: "Open questions",
        limit: 15,
    },
    Sekcja {
        klucz: "dziennik",
        tytul: "Dziennik",
        tytul_en: "Log",
        limit: 60,
    },
];

static LINIA_RE: LazyLock<Regex> =
    LazyLock::new(|| Regex::new(r"^- (\d{4}-\d{2}-\d{2}) · (.*)$").expect("linia tematu"));

pub fn sekcja(klucz: &str) -> Option<&'static Sekcja> {
    SEKCJE.iter().find(|s| s.klucz == klucz)
}

/// Stała sekcja o tym nagłówku, polskim albo angielskim: po zmianie języka właściciela temat dalej się czyta.
pub fn sekcja_naglowka(naglowek: &str) -> Option<usize> {
    SEKCJE
        .iter()
        .position(|s| s.tytul == naglowek || s.tytul_en == naglowek)
}

/// Sekcja nazwana przez model: klucz albo nagłówek w jednym z języków („decision”, „Decisions”, „log”). Pusto: nieznana.
pub fn sekcja_modelu(nazwa: &str) -> &'static str {
    let n = nazwa.trim().to_lowercase();
    if n.is_empty() {
        return "";
    }
    SEKCJE
        .iter()
        .find(|s| s.klucz == n || [s.tytul, s.tytul_en].iter().any(|t| t.to_lowercase().starts_with(&n)))
        .map_or("", |s| s.klucz)
}

/// Zdania, które kod dopisuje do linii tematu, w języku właściciela.
pub mod napisy {
    pub(crate) const ZASTEPUJE: [&str; 2] = [" (zastępuje wpis z ", " (replaces the entry from "];

    pub fn cytat(en: bool, c: &str) -> String {
        if en {
            format!(" Quote: “{c}”.")
        } else {
            format!(" Cytat: „{c}”.")
        }
    }

    pub fn nieaktualne(en: bool, sekcja: &str, tresc: &str) -> String {
        if en {
            format!("No longer current, was in “{sekcja}”: {tresc}")
        } else {
            format!("Nieaktualne, było w „{sekcja}”: {tresc}")
        }
    }

    /// Linia, która zeszła do Dziennika, choć nic jej nie zmieniło (za stara albo ponad limit sekcji).
    pub fn przeniesione(en: bool, sekcja: &str, tresc: &str) -> String {
        if en {
            format!("From “{sekcja}”: {tresc}")
        } else {
            format!("Z sekcji „{sekcja}”: {tresc}")
        }
    }

    /// Treść linii, którą nowszy wpis zastąpił i odłożył do Dziennika.
    pub fn dawna_tresc(tresc: &str) -> Option<&str> {
        let t = ["Nieaktualne, było w „", "No longer current, was in “"]
            .iter()
            .find_map(|p| tresc.strip_prefix(p))?;
        let t = t.split_once("”: ")?.1;
        // przed treścią stoi dawna data linii
        Some(t.split_once(" · ").filter(|(d, _)| d.len() == 10).map_or(t, |(_, t)| t))
    }

    pub fn zastepuje(en: bool, data: &str) -> String {
        if en {
            format!("{}{data}, now in the Log)", ZASTEPUJE[1])
        } else {
            format!("{}{data}, jest w Dzienniku)", ZASTEPUJE[0])
        }
    }

    pub fn zrodlo(en: bool, z: &str) -> String {
        format!("{}: {z}", if en { "source" } else { "źródło" })
    }

    pub fn rozmowa(en: bool) -> &'static str {
        if en { "conversation" } else { "rozmowa" }
    }

    pub fn karta(en: bool) -> &'static str {
        if en { "task" } else { "karta" }
    }
}

/// Notatka głównego tematu: plik wprost w `tematy/`, bez huba i bez dzienników.
pub fn jest_tematem(rel: &str) -> bool {
    rel.strip_prefix(TEMATY)
        .and_then(|r| r.strip_prefix('/'))
        .is_some_and(|r| !r.is_empty() && !r.contains('/') && !r.starts_with("_hub-"))
}

/// Ścieżki tematów w skarbcu, posortowane.
pub fn lista(sk: &Skarbiec) -> Vec<String> {
    let Ok(wpisy) = fs::read_dir(sk.root.join(TEMATY)) else {
        return Vec::new();
    };
    let mut out: Vec<String> = wpisy
        .flatten()
        .filter(|w| w.path().is_file() && w.file_name().to_string_lossy().ends_with(".md"))
        .map(|w| sk.rel(&w.path()))
        .filter(|rel| jest_tematem(rel))
        .collect();
    out.sort();
    out
}

/// Data i treść linii tematu (`- RRRR-MM-DD · treść`); linia bez daty ma datę pustą.
pub fn data_i_tresc(linia: &str) -> (&str, &str) {
    match LINIA_RE.captures(linia) {
        Some(c) => (c.get(1).map_or("", |m| m.as_str()), c.get(2).map_or("", |m| m.as_str())),
        None => ("", linia.strip_prefix("- ").unwrap_or(linia)),
    }
}

/// Treść tematu w częściach: wstęp i sekcje `## ` w kolejności; złożenie części daje tę samą treść co do bajtu.
#[derive(Debug, Clone)]
pub struct Czesci {
    pub wstep: String,
    pub sekcje: Vec<(String, String)>,
}

impl Czesci {
    pub fn z_tresci(tresc: &str) -> Self {
        let mut wstep = String::new();
        let mut sekcje: Vec<(String, String)> = Vec::new();
        for linia in tresc.split_inclusive('\n') {
            if let Some(tytul) = linia.strip_prefix("## ") {
                sekcje.push((tytul.trim_end().to_owned(), String::new()));
            } else if let Some((_, tekst)) = sekcje.last_mut() {
                tekst.push_str(linia);
            } else {
                wstep.push_str(linia);
            }
        }
        Self { wstep, sekcje }
    }

    /// Składa treść ze stałymi sekcjami nazwanymi w języku właściciela.
    pub fn zloz(&self, en: bool) -> String {
        let mut out = self.wstep.clone();
        for (tytul, tekst) in &self.sekcje {
            // pusta stała sekcja tylko zajmuje miejsce; wraca z pierwszym wpisem
            let stala = sekcja_naglowka(tytul);
            if tekst.trim().is_empty() && stala.is_some() {
                continue;
            }
            let tytul = stala.map_or(tytul.as_str(), |i| SEKCJE[i].naglowek(en));
            if !out.is_empty() && !out.ends_with('\n') {
                out.push('\n');
            }
            out.push_str(&format!("## {tytul}\n{tekst}"));
        }
        out
    }

    /// Pogrubione zdanie „W skrócie” pod tytułem mówi, na czym stoimy; zmienia się razem ze stanem.
    pub fn ustaw_skrot(&mut self, skrot: &str) {
        let nowe = format!("**{}**", skrot.trim().replace('*', ""));
        let mut byl = false;
        let linie: Vec<String> = self
            .wstep
            .lines()
            .map(|l| {
                if !byl && l.starts_with("**") {
                    byl = true;
                    nowe.clone()
                } else {
                    l.to_owned()
                }
            })
            .collect();
        self.wstep = linie.join("\n") + "\n";
        if !byl {
            self.wstep.push_str(&format!("\n{nowe}\n\n"));
        }
    }

    /// Linie `- …` stałej sekcji; brak sekcji to pusta lista.
    pub fn linie(&self, s: &Sekcja) -> Vec<&str> {
        self.sekcje
            .iter()
            .find(|(t, _)| t == s.tytul || t == s.tytul_en)
            .map(|(_, tekst)| tekst.lines().filter(|l| l.starts_with("- ")).collect())
            .unwrap_or_default()
    }

    /// Podmienia linie `- …` sekcji (reszta tekstu zostaje nad nimi); brakującą sekcję zakłada na jej miejscu.
    pub fn ustaw_linie(&mut self, s: &Sekcja, linie: &[String]) {
        let i = match self.sekcje.iter().position(|(t, _)| t == s.tytul || t == s.tytul_en) {
            Some(i) => i,
            None => {
                let moja = sekcja_naglowka(s.tytul).unwrap_or(0);
                let i = self
                    .sekcje
                    .iter()
                    .rposition(|(t, _)| sekcja_naglowka(t).is_some_and(|n| n < moja))
                    .map_or(0, |i| i + 1);
                self.sekcje.insert(i, (s.tytul.to_owned(), String::new()));
                i
            }
        };
        let inne = self.sekcje[i]
            .1
            .lines()
            .filter(|l| !l.starts_with("- "))
            .collect::<Vec<_>>()
            .join("\n");
        let inne = inne.trim();
        let mut tekst = String::from("\n");
        if !inne.is_empty() {
            tekst.push_str(&format!("{inne}\n\n"));
        }
        for l in linie {
            tekst.push_str(l);
            tekst.push('\n');
        }
        if !linie.is_empty() {
            tekst.push('\n');
        }
        self.sekcje[i].1 = tekst;
    }
}

/// Zawartość `.tematy.json`: `tagi` (rozstrzygnięcia o tagach), `przebiegi` (licznik), `cisza` (rozmowy bez wpisu).
pub fn czytaj_stan(sk: &Skarbiec) -> Map<String, Value> {
    czytaj_tekst_zastepczo(&sk.root.join(PLIK_TEMATOW))
        .ok()
        .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        .and_then(|v| if let Value::Object(m) = v { Some(m) } else { None })
        .unwrap_or_default()
}

pub fn zapisz_stan(sk: &Skarbiec, stan: &Map<String, Value>) -> Result<(), Blad> {
    let p = sk.root.join(PLIK_TEMATOW);
    let tmp = p.with_file_name(format!("{PLIK_TEMATOW}.{}.tmp", std::process::id()));
    let tekst = format!("{}\n", dumps(&Value::Object(stan.clone()), false, true, Some(1)));
    fs::write(&tmp, tekst).map_err(|e| Blad::systemu(e, &tmp))?;
    crate::skarbiec::zamien_plik(&tmp, &p)
}

/// Dopisuje przebieg kompilacji do licznika (zostaje tydzień).
pub fn dolicz_przebieg(stan: &mut Map<String, Value>, wpisy: i64, luzem: i64, nowe: i64, dopisane_kodem: i64) {
    let teraz = czas_epoch();
    let mut lista: Vec<Value> = match stan.remove("przebiegi") {
        Some(Value::Array(a)) => a,
        _ => Vec::new(),
    };
    lista.retain(|p| p["ts"].as_f64().is_some_and(|t| teraz - t < LICZNIK_DNI * 86400.0));
    lista.push(
        json!({"ts": teraz.round(), "wpisy": wpisy, "luzem": luzem, "nowe": nowe, "dopisane_kodem": dopisane_kodem}),
    );
    stan.insert("przebiegi".to_owned(), Value::Array(lista));
}

/// Pole `tematy` stanu skarbca: ile jest tematów, co wpadło w ostatniej dobie i które stoją mimo rozmów.
pub fn licznik(sk: &Skarbiec) -> Value {
    let stan = czytaj_stan(sk);
    let teraz = czas_epoch();
    let tematy = lista(sk);
    let doba = |klucz: &str| -> i64 {
        stan.get("przebiegi").and_then(Value::as_array).map_or(0, |a| {
            a.iter()
                .filter(|p| p["ts"].as_f64().is_some_and(|t| teraz - t < 86400.0))
                .map(|p| p[klucz].as_i64().unwrap_or(0))
                .sum()
        })
    };
    let stoja: Vec<Value> = stan
        .get("cisza")
        .and_then(Value::as_object)
        .map(|m| {
            m.iter()
                .filter(|(rel, n)| n.as_i64().unwrap_or(0) >= STOI_ROZMOW && tematy.contains(rel))
                .map(|(rel, n)| json!({"temat": rel, "rozmow_bez_wpisu": n}))
                .collect()
        })
        .unwrap_or_default();
    json!({
        "ile": tematy.len(),
        "wpisy_doba": doba("wpisy"),
        "luzem_doba": doba("luzem"),
        "nowe_doba": doba("nowe"),
        "dopisane_kodem_doba": doba("dopisane_kodem"),
        "stoja": stoja,
    })
}

/// Wiersz statusu z pola `tematy`.
pub fn opis_licznika(t: &Value) -> String {
    let n = |k: &str| liczba(t.get(k));
    let stoja: Vec<String> = t["stoja"]
        .as_array()
        .map(|a| {
            a.iter()
                .map(|s| {
                    format!(
                        "{} ({})",
                        s["temat"].as_str().unwrap_or(""),
                        liczba(s.get("rozmow_bez_wpisu"))
                    )
                })
                .collect()
        })
        .unwrap_or_default();
    format!(
        "Główne tematy: {} · doba: wpisów {}, notatek luzem {}, nowych tematów {}{}",
        n("ile"),
        n("wpisy_doba"),
        n("luzem_doba"),
        n("nowe_doba"),
        if stoja.is_empty() {
            String::new()
        } else {
            format!(" · stoją mimo rozmów: {}", stoja.join(", "))
        }
    )
}

/// Skrót tematu dla Mózgu: liczba wpisów, data ostatniego i dwie najnowsze linie stanu.
pub fn skrot(tresc: &str) -> Value {
    let cz = Czesci::z_tresci(tresc);
    let mut wpisow = 0usize;
    let mut ostatni = String::new();
    for s in &SEKCJE {
        for l in cz.linie(s) {
            wpisow += 1;
            let (d, _) = data_i_tresc(l);
            if d > ostatni.as_str() {
                ostatni = d.to_owned();
            }
        }
    }
    let stan: Vec<String> = cz
        .linie(&SEKCJE[0])
        .into_iter()
        .take(2)
        .map(|l| bez_zrodel(data_i_tresc(l).1))
        .collect();
    json!({"wpisow": wpisow, "ostatni": ostatni, "stan": stan})
}

/// Treść linii bez końcowych odsyłaczy do źródeł: `… ([[ścieżka|napis]])`.
pub fn bez_zrodel(tresc: &str) -> String {
    static ZRODLA_RE: LazyLock<Regex> = LazyLock::new(|| {
        Regex::new(r"\s*\((?:\[\[[^\]]*\]\](?:, )?|(?:źródło|source): [^()]*)+\)").expect("źródła linii")
    });
    ZRODLA_RE.replace_all(tresc, "").trim().to_owned()
}

/// Samo zdanie wpisu: bez daty, cytatu, dopisku o zastąpionej linii i źródła.
pub fn sama_tresc(linia: &str) -> String {
    let t = bez_zrodel(data_i_tresc(linia).1);
    let koniec = [" Cytat: „", " Quote: “"]
        .iter()
        .chain(&napisy::ZASTEPUJE)
        .filter_map(|z| t.find(z))
        .min()
        .unwrap_or(t.len());
    t[..koniec].to_owned()
}

/// Liczba z pola stanu albo zero.
pub fn liczba(v: Option<&Value>) -> i64 {
    match v {
        Some(Value::Number(n)) => n.as_i64().unwrap_or(0),
        Some(Value::String(s)) => parsuj::<i64>(s).unwrap_or(0),
        _ => 0,
    }
}
