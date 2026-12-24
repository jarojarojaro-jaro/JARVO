//! Wywołania modelu w kompilacji skarbca: pojedyncze `hermes("model", …)`, fale przez `hermes("modele", …)`,
//! ponowienia przy złym JSON, partie lustra pamięci i decyzje o wyniku w Ruście.

use std::path::PathBuf;
use std::time::Instant;

use serde_json::{Map, Value};

use jarvo_fundament::blad::Blad;
use jarvo_fundament::json::{prawdziwa, tekst_pythona};

use super::tekst;
use super::tematy::{SYSTEM_TEMATY, TOKENY_TEMATOW};
use super::{DECYZJE, Kompilacja, LIMIT_TRESCI, SYSTEM, SYSTEM_PO_ANGIELSKU, Szkic, pomoc};

#[derive(Debug, Clone)]
struct BladModelu {
    typ: String,
    tekst: String,
}

type WynikModelu = Result<String, BladModelu>;

#[derive(Debug, Clone)]
struct WywolanieModelu {
    system: String,
    user: String,
    max_tokens: i64,
}

#[derive(Debug, Clone)]
pub(super) struct Odpowiedz {
    pub(super) wyniki: Option<Vec<Value>>,
    pub(super) opis: String,
    pub(super) awaria: String,
}

fn argumenty_modelu(system: &str, user: &str, max_tokens: i64) -> Value {
    Value::Array(vec![
        Value::String(system.to_owned()),
        Value::String(user.to_owned()),
        Value::from(max_tokens),
        Value::Bool(true), // bez myślenia modelu
    ])
}

fn blad_modelu_z_blad(e: &Blad) -> BladModelu {
    BladModelu {
        typ: pomoc::nazwa_wyjatku_modelu(e),
        tekst: e.to_string(),
    }
}

fn tekst_z_obiektu(m: &Map<String, Value>, klucze: &[&str]) -> String {
    klucze
        .iter()
        .find_map(|k| match m.get(*k) {
            Some(Value::String(s)) => Some(s.clone()),
            Some(x) if prawdziwa(x) => Some(tekst_pythona(x)),
            _ => None,
        })
        .unwrap_or_default()
}

fn blad_z_obiektu(m: &Map<String, Value>) -> Option<(String, String)> {
    let typ_klucze = ["blad_typ", "wyjatek_typ", "typ_bledu"];
    let tekst_klucze = ["blad_tekst", "tekst", "wiadomosc", "message"];
    for k in typ_klucze {
        if let Some(Value::String(typ)) = m.get(k) {
            return Some((typ.clone(), tekst_z_obiektu(m, &tekst_klucze)));
        }
    }
    for k in ["blad", "wyjatek", "error"] {
        match m.get(k) {
            Some(Value::String(typ)) => {
                return Some((typ.clone(), tekst_z_obiektu(m, &tekst_klucze)));
            }
            Some(Value::Object(z)) => {
                let typ = ["typ", "nazwa", "klasa"]
                    .iter()
                    .find_map(|tk| match z.get(*tk) {
                        Some(Value::String(s)) => Some(s.clone()),
                        _ => None,
                    })
                    .unwrap_or_else(|| "RuntimeError".to_owned());
                let tekst = tekst_z_obiektu(z, &["tekst", "wiadomosc", "message"]);
                return Some((typ, tekst));
            }
            _ => {}
        }
    }
    None
}

fn wartosc_na_wynik_modelu(v: &Value) -> WynikModelu {
    match v {
        Value::String(s) => Ok(s.clone()),
        Value::Null => Ok(String::new()),
        Value::Object(m) => {
            if let Some((typ, tekst)) = blad_z_obiektu(m) {
                Err(BladModelu { typ, tekst })
            } else {
                Ok(tekst_pythona(v))
            }
        }
        inne => Ok(tekst_pythona(inne)),
    }
}

struct StanModelu {
    plik: String,
    szkic: Szkic,
    kandydaci: Vec<Value>,
    czesci: Vec<String>,
    indeks_czesci: usize,
    wyniki: Vec<Value>,
    proba: usize,
    /// Prompt i to, czy są w nim główne tematy.
    user: Option<(String, bool)>,
    wynik: Option<Odpowiedz>,
}

impl StanModelu {
    fn nowy(szkic: Szkic, kandydaci: Vec<Value>, k: &Kompilacja<'_, '_>) -> Self {
        let czesci = if !k.lustro_pamieci(&szkic) || szkic.tresc.chars().count() <= LIMIT_TRESCI {
            vec![szkic.tresc.clone()]
        } else {
            tekst::partie_lustra(&szkic.tresc, LIMIT_TRESCI)
        };
        let wynik = if czesci.is_empty() {
            Some(Odpowiedz {
                wyniki: Some(Vec::new()),
                opis: String::new(),
                awaria: String::new(),
            })
        } else {
            None
        };
        Self {
            plik: szkic.plik.clone(),
            szkic,
            kandydaci,
            czesci,
            indeks_czesci: 0,
            wyniki: Vec::new(),
            proba: 0,
            user: None,
            wynik,
        }
    }

    fn przygotuj(&mut self, k: &Kompilacja<'_, '_>) -> Result<Option<WywolanieModelu>, Blad> {
        if self.wynik.is_some() {
            return Ok(None);
        }
        if self.user.is_none() {
            let tresc = self.czesci.get(self.indeks_czesci).map(String::as_str).unwrap_or("");
            let tematy = k.blok_tematow(&self.szkic, &self.kandydaci)?;
            let prompt = k.prompt_z_trescia(&self.szkic, tresc, &self.kandydaci)?;
            self.user = Some((format!("{prompt}{tematy}"), !tematy.is_empty()));
        }
        let (baza, tematy) = self.user.as_ref().map_or(("", false), |(t, z)| (t.as_str(), *z));
        let user = if self.proba == 0 {
            baza.to_owned()
        } else {
            format!("{baza}\n\nOdpowiedz wyłącznie poprawnym JSON według schematu.")
        };
        let jezyk = if k.angielski { SYSTEM_PO_ANGIELSKU } else { "" };
        Ok(Some(if tematy {
            WywolanieModelu {
                system: format!("{SYSTEM}{SYSTEM_TEMATY}{jezyk}"),
                user,
                max_tokens: k.max_tokens.max(TOKENY_TEMATOW),
            }
        } else {
            WywolanieModelu {
                system: format!("{SYSTEM}{jezyk}"),
                user,
                max_tokens: k.max_tokens,
            }
        }))
    }

    fn przyjmij(&mut self, wynik: WynikModelu, trwalo: f64, k: &mut Kompilacja<'_, '_>) {
        k._czasy.push(trwalo);
        match wynik {
            Err(bm) => {
                let opis = format!("{}: model: {}", self.szkic.plik, bm.tekst);
                let baza = if bm.tekst.is_empty() {
                    bm.typ.clone()
                } else {
                    format!("{}: {}", bm.typ, bm.tekst)
                };
                let baza: String = baza.chars().take(200).collect();
                let awaria = format!("{baza} po {trwalo:.0} s");
                self.wynik = Some(Odpowiedz {
                    wyniki: None,
                    opis,
                    awaria,
                });
            }
            Ok(odp) => match tekst::json_z_odpowiedzi(&odp) {
                Some(d) => {
                    let poprawna = match d.get("wyniki") {
                        Some(Value::Array(a)) if !a.is_empty() => a.iter().all(|w| match w {
                            Value::Object(m) => matches!(
                                m.get("decyzja"),
                                Some(Value::String(s)) if DECYZJE.contains(&s.as_str())
                            ),
                            _ => false,
                        }),
                        _ => false,
                    };
                    if !poprawna {
                        self.wynik = Some(Odpowiedz {
                            wyniki: None,
                            opis: format!("{}: niepoprawny wynik kompilacji", self.szkic.plik),
                            awaria: String::new(),
                        });
                    } else if let Some(Value::Array(a)) = d.get("wyniki") {
                        self.wyniki.extend(a.iter().cloned());
                        if self.indeks_czesci + 1 < self.czesci.len() {
                            self.indeks_czesci += 1;
                            self.proba = 0;
                            self.user = None;
                        } else {
                            let wyniki = std::mem::take(&mut self.wyniki);
                            self.wynik = Some(Odpowiedz {
                                wyniki: Some(wyniki),
                                opis: String::new(),
                                awaria: String::new(),
                            });
                        }
                    }
                }
                None => {
                    if self.proba == 0 {
                        self.proba = 1;
                    } else {
                        self.wynik = Some(Odpowiedz {
                            wyniki: None,
                            opis: format!("{}: odpowiedź modelu bez JSON", self.szkic.plik),
                            awaria: String::new(),
                        });
                    }
                }
            },
        }
    }
}

impl<'a, 'h> Kompilacja<'a, 'h> {
    fn wywolaj_model(&self, call: &WywolanieModelu) -> (WynikModelu, f64) {
        let start = Instant::now();
        let wynik = (self.hermes)("model", argumenty_modelu(&call.system, &call.user, call.max_tokens));
        let trwalo = start.elapsed().as_secs_f64();
        let wynik = match wynik {
            Ok(v) => wartosc_na_wynik_modelu(&v),
            Err(e) => Err(blad_modelu_z_blad(&e)),
        };
        (wynik, trwalo)
    }

    pub(super) fn wykonaj_jednego(&mut self, szkic: &Szkic, kandydaci: &[Value]) -> Result<Odpowiedz, Blad> {
        let mut stan = StanModelu::nowy(szkic.clone(), kandydaci.to_vec(), &*self);
        while let Some(call) = stan.przygotuj(self)? {
            let (wynik, trwalo) = self.wywolaj_model(&call);
            stan.przyjmij(wynik, trwalo, &mut *self);
        }
        let plik = stan.plik.clone();
        Ok(stan.wynik.unwrap_or_else(|| Odpowiedz {
            wyniki: None,
            opis: format!("{plik}: odpowiedź modelu bez JSON"),
            awaria: String::new(),
        }))
    }

    pub(super) fn zapytaj_model(&mut self, szkic: &Szkic, kandydaci: &[Value]) -> Result<Odpowiedz, Blad> {
        self.wykonaj_jednego(szkic, kandydaci)
    }

    pub(super) fn modele_rownolegle(&mut self, fala: &[(PathBuf, Szkic, Vec<Value>)]) -> Result<Vec<Odpowiedz>, Blad> {
        if fala.is_empty() {
            return Ok(Vec::new());
        }
        if fala.len() <= 1 {
            let mut out = Vec::with_capacity(fala.len());
            for (_, szkic, kandydaci) in fala {
                out.push(self.wykonaj_jednego(szkic, kandydaci)?);
            }
            return Ok(out);
        }
        let mut stany: Vec<StanModelu> = Vec::with_capacity(fala.len());
        for (_, szkic, kandydaci) in fala {
            stany.push(StanModelu::nowy(szkic.clone(), kandydaci.clone(), &*self));
        }
        loop {
            let mut aktywne: Vec<(usize, WywolanieModelu)> = Vec::new();
            for (idx, stan) in stany.iter_mut().enumerate() {
                if let Some(call) = stan.przygotuj(&*self)? {
                    aktywne.push((idx, call));
                }
            }
            if aktywne.is_empty() {
                break;
            }
            if aktywne.len() == 1 {
                let (idx, call) = aktywne.pop().expect("jedno wywołanie");
                let (wynik, trwalo) = self.wywolaj_model(&call);
                stany[idx].przyjmij(wynik, trwalo, &mut *self);
                continue;
            }
            let start = Instant::now();
            let lista: Vec<Value> = aktywne
                .iter()
                .map(|(_, c)| argumenty_modelu(&c.system, &c.user, c.max_tokens))
                .collect();
            let argumenty = Value::Array(vec![Value::Array(lista)]);
            let wynik_raw = (self.hermes)("modele", argumenty);
            let trwalo = start.elapsed().as_secs_f64();
            let liczba = aktywne.len();
            let wyniki: Vec<WynikModelu> = match wynik_raw {
                Err(e) => {
                    let bm = blad_modelu_z_blad(&e);
                    vec![Err(bm); liczba]
                }
                Ok(Value::Array(items)) if items.len() == liczba => items.iter().map(wartosc_na_wynik_modelu).collect(),
                Ok(Value::Array(items)) => vec![
                    Err(BladModelu {
                        typ: "RuntimeError".to_owned(),
                        tekst: format!("modele: oczekiwano {} wyników, dostałem {}", liczba, items.len()),
                    });
                    liczba
                ],
                Ok(_) => vec![
                    Err(BladModelu {
                        typ: "RuntimeError".to_owned(),
                        tekst: "modele: wynik nie jest listą".to_owned(),
                    });
                    liczba
                ],
            };
            for ((idx, _), wynik) in aktywne.into_iter().zip(wyniki) {
                stany[idx].przyjmij(wynik, trwalo, &mut *self);
            }
        }
        let mut out = Vec::with_capacity(stany.len());
        for stan in stany {
            let plik = stan.plik.clone();
            let wynik = stan.wynik.unwrap_or_else(|| Odpowiedz {
                wyniki: None,
                opis: format!("{plik}: odpowiedź modelu bez JSON"),
                awaria: String::new(),
            });
            out.push(wynik);
        }
        Ok(out)
    }

    pub(super) fn zapisz_odpowiedz(&mut self, opis: &str, awaria: &str) {
        if !opis.is_empty() {
            self.dodaj_bled_opis(opis.to_owned());
        }
        if !awaria.is_empty() {
            self._awaria = awaria.to_owned();
        }
    }
}
