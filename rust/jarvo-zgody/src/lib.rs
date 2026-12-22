//! Skrzynia zgód Jarva: logika wtyczki `jarvo-zgody` bez Pythona.
//! Port `zgody/plugin/__init__.py` (c69cbc2b), `klucze.py`, `obraz.py` i `ciaglosc.py`.
//! Styk C ABI jest w `jarvo-py/src/wtyczki.rs`; ten moduł nie zawiera `unsafe`.

pub mod decyzje;
pub mod kasowanie;
pub mod klucze;
pub mod kontekst;
pub mod obraz;
pub mod odczyty;
pub mod powloka;
pub mod python;
pub mod sciezki;
pub mod urzadzenia;

pub use decyzje::sciezki_latki;

use std::cell::RefCell;
use std::marker::PhantomData;
use std::path::Path;
use std::rc::Rc;

use jarvo_rdzen::fundament::sciezka::tekst_sciezki;
use serde_json::{Map, Value};

/// Wywołanie zwrotne z Rusta do cienkiego styku Pythona: `[nazwa, lista_argumentów]` → goły JSON.
pub type Zwrotny = Box<dyn FnMut(&str, Value) -> Result<Value, String>>;

thread_local! {
    static ZWROTNE: RefCell<Vec<Zwrotny>> = RefCell::new(Vec::new());
}

/// Strażnik kontekstu wywołania zwrotnego; przy zniszczeniu (także po panice) zdejmuje swoją warstwę.
#[derive(Debug)]
pub struct KontekstZwrotny {
    _nie_wysylaj: PhantomData<Rc<()>>,
}

impl Drop for KontekstZwrotny {
    fn drop(&mut self) {
        ZWROTNE.with(|stos| {
            stos.borrow_mut().pop();
        });
    }
}

/// Dokłada wywołanie zwrotne na wierzch stosu wątku; zwrócony strażnik zdejmuje je po zakończeniu.
pub fn ustaw_zwrotny(zwrotny: Zwrotny) -> KontekstZwrotny {
    ZWROTNE.with(|stos| stos.borrow_mut().push(zwrotny));
    KontekstZwrotny {
        _nie_wysylaj: PhantomData,
    }
}

#[derive(Debug)]
struct BladWywołania;

struct Ochrona {
    zwrotny: Option<Zwrotny>,
}

impl Drop for Ochrona {
    fn drop(&mut self) {
        if let Some(zwrotny) = self.zwrotny.take() {
            ZWROTNE.with(|stos| stos.borrow_mut().push(zwrotny));
        }
    }
}

/// Woła cienki styk Pythona bieżącego wątku. Błąd wywołania albo brak kontekstu przerywa hak (panika
/// wychwytywana na granicy C ABI, która zwraca wskaźnik NULL).
pub fn wywolaj(nazwa: &str, argumenty: Value) -> Value {
    if !argumenty.is_array() {
        std::panic::resume_unwind(Box::new(BladWywołania));
    }
    let mut ochrona = Ochrona {
        zwrotny: ZWROTNE.with(|stos| stos.borrow_mut().pop()),
    };
    let wynik = match ochrona.zwrotny.as_mut() {
        Some(zwrotny) => zwrotny(nazwa, argumenty),
        None => std::panic::resume_unwind(Box::new(BladWywołania)),
    };
    match wynik {
        Ok(wynik) => wynik,
        Err(_) => std::panic::resume_unwind(Box::new(BladWywołania)),
    }
}

/// Odpowiedź blokująca `_blok` z Pythona.
pub fn blok(tresc: &str) -> Value {
    let mut mapa = Map::new();
    mapa.insert("action".to_owned(), Value::String("block".to_owned()));
    mapa.insert(
        "message".to_owned(),
        Value::String(format!("Zablokowane (jarvo-zgody): {tresc}")),
    );
    Value::Object(mapa)
}

fn ile(argumenty: &[Value], oczekiwane: usize, operacja: &str) -> Result<(), String> {
    if argumenty.len() == oczekiwane {
        Ok(())
    } else {
        Err(format!("{operacja}: oczekiwano {oczekiwane} argumentów"))
    }
}

fn tekst<'a>(argumenty: &'a [Value], indeks: usize, operacja: &str) -> Result<&'a str, String> {
    argumenty
        .get(indeks)
        .and_then(Value::as_str)
        .ok_or_else(|| format!("{operacja}: argument {indeks} musi być tekstem"))
}

fn sciezka<'a>(argumenty: &'a [Value], operacja: &str) -> Result<Option<&'a Path>, String> {
    match argumenty.first() {
        Some(Value::Null) => Ok(None),
        Some(Value::String(s)) => Ok(Some(Path::new(s))),
        _ => Err(format!("{operacja}: argument musi być ścieżką albo null")),
    }
}

/// Dyspozytor operacji wtyczki: waliduje nazwę i argumenty pozycyjne, błędne żądanie zwraca jako błąd
/// (nigdy jako decyzję przepuść).
pub fn dyspozytor(nazwa: &str, argumenty: &[Value]) -> Result<Value, String> {
    match nazwa {
        "straznik_zgod" => {
            ile(argumenty, 4, nazwa)?;
            let tool_name = tekst(argumenty, 0, nazwa)?;
            let task_id = tekst(argumenty, 2, nazwa)?;
            let session_id = tekst(argumenty, 3, nazwa)?;
            let wynik = decyzje::straznik_zgod(tool_name, &argumenty[1], task_id, session_id);
            Ok(wynik.unwrap_or(Value::Null))
        }
        "zamroz" => {
            ile(argumenty, 1, nazwa)?;
            let env = match &argumenty[0] {
                Value::Object(_) => argumenty[0].clone(),
                Value::Null => {
                    let mut mapa = Map::new();
                    for (klucz, wartosc) in std::env::vars() {
                        mapa.insert(klucz, Value::String(wartosc));
                    }
                    Value::Object(mapa)
                }
                _ => return Err(format!("{nazwa}: argument musi być obiektem ze zmiennymi")),
            };
            let _ = kontekst::zamroz(&env);
            let mut wynik = Map::new();
            wynik.insert("tryb".to_owned(), Value::String(kontekst::start("tryb")));
            wynik.insert("folder".to_owned(), Value::String(kontekst::start("folder")));
            wynik.insert("yolo".to_owned(), Value::String(kontekst::start("yolo")));
            Ok(Value::Object(wynik))
        }
        "tryb_zgod" => {
            ile(argumenty, 1, nazwa)?;
            let (tryb, zrodlo) = kontekst::tryb_zgod(sciezka(argumenty, nazwa)?);
            Ok(Value::Array(vec![Value::String(tryb), Value::String(zrodlo)]))
        }
        "sciezka_stanu" => {
            ile(argumenty, 1, nazwa)?;
            let p = kontekst::sciezka_stanu(sciezka(argumenty, nazwa)?);
            Ok(Value::String(tekst_sciezki(&p)))
        }
        "polecenie_tryb" => {
            ile(argumenty, 1, nazwa)?;
            let raw = tekst(argumenty, 0, nazwa)?;
            Ok(Value::String(kontekst::polecenie_tryb(raw)))
        }
        "bez_czlowieka" => {
            ile(argumenty, 0, nazwa)?;
            Ok(decyzje::bez_czlowieka().map_or(Value::Null, Value::String))
        }
        "zwolnij_po_turze" => {
            ile(argumenty, 2, nazwa)?;
            let session_id = tekst(argumenty, 0, nazwa)?;
            let task_id = tekst(argumenty, 1, nazwa)?;
            urzadzenia::zwolnij_po_turze(session_id, task_id);
            Ok(Value::Null)
        }
        "sciezki_latki" => {
            ile(argumenty, 1, nazwa)?;
            if !argumenty[0].is_object() {
                return Err(format!("{nazwa}: argument musi być obiektem"));
            }
            let wynik = decyzje::sciezki_latki(&argumenty[0]);
            Ok(Value::Array(wynik.into_iter().map(Value::String).collect()))
        }
        "maskuj_wynik" => {
            ile(argumenty, 1, nazwa)?;
            Ok(klucze::maskuj_wynik(&argumenty[0]))
        }
        "maskuj_tekst" => {
            ile(argumenty, 1, nazwa)?;
            let tresc = tekst(argumenty, 0, nazwa)?;
            Ok(Value::String(klucze::maskuj_tekst(tresc, None)))
        }
        "hak_wyniku" => {
            ile(argumenty, 2, nazwa)?;
            let tool_name = tekst(argumenty, 0, nazwa)?;
            let wynik = klucze::hak_wyniku(tool_name, &argumenty[1]);
            Ok(wynik.map_or(Value::Null, Value::String))
        }
        "hak_terminala" => {
            ile(argumenty, 2, nazwa)?;
            let command = tekst(argumenty, 0, nazwa)?;
            let wynik = klucze::hak_terminala(command, &argumenty[1]);
            Ok(wynik.map_or(Value::Null, Value::String))
        }
        "kontynuuj" => {
            ile(argumenty, 1, nazwa)?;
            if !argumenty[0].is_object() {
                return Err(format!("{nazwa}: argument musi być obiektem"));
            }
            Ok(Value::Bool(obraz::kontynuuj(&argumenty[0])))
        }
        "koperta" => {
            ile(argumenty, 1, nazwa)?;
            Ok(obraz::koperta(&argumenty[0]).unwrap_or(Value::Null))
        }
        "obraz_mcp" => {
            ile(argumenty, 2, nazwa)?;
            let tool_name = tekst(argumenty, 0, nazwa)?;
            Ok(obraz::obraz_mcp(tool_name, &argumenty[1]).unwrap_or(Value::Null))
        }
        _ => Err(format!("nieznana operacja: {nazwa}")),
    }
}

/// Parsuje żądanie `[nazwa, lista_argumentów]` i zwraca goły JSON wyniku; błąd zwraca jako `Err`.
pub fn hak_z_json(wejscie: &str) -> Result<String, String> {
    let zadanie: Value =
        serde_json::from_str(wejscie).map_err(|_| "zły JSON wejścia".to_owned())?;
    let tablica = zadanie
        .as_array()
        .ok_or_else(|| "żądanie musi być listą".to_owned())?;
    if tablica.len() != 2 {
        return Err("żądanie musi mieć nazwę i listę argumentów".to_owned());
    }
    let nazwa = tablica[0]
        .as_str()
        .ok_or_else(|| "nazwa operacji musi być tekstem".to_owned())?;
    let argumenty = tablica[1]
        .as_array()
        .ok_or_else(|| "argumenty muszą być listą".to_owned())?;
    let wynik = dyspozytor(nazwa, argumenty)?;
    serde_json::to_string(&wynik).map_err(|_| "nie udało się zapisać wyniku".to_owned())
}
