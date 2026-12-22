//! Dyspozytor funkcji `wiedza/mapa.py` (c69cbc2b): mapa Jarva („Jarvo od A do Z”).
//!
//! Algorytmy są w gotowej skrzyni `jarvo_build::mapa` (d2b38e5c); ten moduł mapuje nazwę operacji
//! i obiekt nazwanych parametrów (JSON) na jej wywołania, zwracając oryginalne typy i kolejność.
//! Moduł nie otwiera żadnej bazy danych.

use std::collections::BTreeMap;
use std::path::Path;

use serde_json::{Map, Value};

use jarvo_build::mapa;
use jarvo_rdzen::blad::{Blad, Rodzaj};
use jarvo_rdzen::fundament::json::{prawdziwa, tekst_pythona, typ_pythona};

fn obiekt(args: &Value) -> Result<&Map<String, Value>, Blad> {
    args.as_object().ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("argumenty muszą być obiektem, jest {}", typ_pythona(args)),
        )
    })
}

fn brak_argumentu(klucz: &str) -> Blad {
    Blad::komunikat(Rodzaj::ZlyTyp, format!("brak argumentu: {klucz}"))
}

fn zly_typ(klucz: &str, oczekiwany: &str, v: &Value) -> Blad {
    Blad::komunikat(
        Rodzaj::ZlyTyp,
        format!("argument {klucz} musi być {oczekiwany}, jest {}", typ_pythona(v)),
    )
}

fn tekst_wymagany<'a>(obj: &'a Map<String, Value>, klucz: &str) -> Result<&'a str, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.as_str()),
        Some(v) => Err(zly_typ(klucz, "tekstem", v)),
        None => Err(brak_argumentu(klucz)),
    }
}

/// `tekst or ""` dla funkcji przyjmujących tekst (falsy z JSON daje pusty tekst).
fn tekst_lub_pusty(obj: &Map<String, Value>, klucz: &str) -> Result<String, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(s.clone()),
        Some(v) if !prawdziwa(v) => Ok(String::new()),
        Some(v) => Err(zly_typ(klucz, "tekstem", v)),
        None => Err(brak_argumentu(klucz)),
    }
}

/// `str(wartość or "")` dla `czas_po_polsku`.
fn tekst_str_or_empty(obj: &Map<String, Value>, klucz: &str) -> Result<String, Blad> {
    match obj.get(klucz) {
        Some(v) if !prawdziwa(v) => Ok(String::new()),
        Some(v) => Ok(tekst_pythona(v)),
        None => Err(brak_argumentu(klucz)),
    }
}

/// Wymagany parametr tekstowy albo `None` (`null`/falsy), jak `str | None` w oryginale.
fn tekst_do_sekcji(obj: &Map<String, Value>, klucz: &str) -> Result<Option<String>, Blad> {
    match obj.get(klucz) {
        Some(Value::String(s)) => Ok(Some(s.clone())),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(v) => Err(zly_typ(klucz, "tekstem albo None", v)),
        None => Err(brak_argumentu(klucz)),
    }
}

fn lista_obiektow_wymagana(obj: &Map<String, Value>, klucz: &str) -> Result<Vec<Map<String, Value>>, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    let lista = match v {
        Value::Array(lista) => lista.as_slice(),
        Value::String(s) if s.is_empty() => return Ok(Vec::new()),
        Value::Object(m) if m.is_empty() => return Ok(Vec::new()),
        Value::String(_) | Value::Object(_) => {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                "'str' object has no attribute 'get'",
            ));
        }
        v => return Err(zly_typ(klucz, "listą obiektów", v)),
    };
    let mut out = Vec::with_capacity(lista.len());
    for element in lista {
        let Value::Object(m) = element else {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'get'", typ_pythona(element)),
            ));
        };
        out.push(m.clone());
    }
    Ok(out)
}

fn lista_obiektow_opcjonalna(obj: &Map<String, Value>, klucz: &str) -> Result<Option<Vec<Map<String, Value>>>, Blad> {
    match obj.get(klucz) {
        None => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(_) => lista_obiektow_wymagana(obj, klucz).map(Some),
    }
}

/// Pary `(etykieta, ścieżka)` z obiektu JSON w kolejności kluczy; w trybie zwartym
/// wartości muszą być tekstem (jak `p.rstrip("/")` w oryginale).
fn pary_sciezek(obj: &Map<String, Value>, klucz: &str, zwarty: bool) -> Result<Vec<(String, String)>, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    let Value::Object(m) = v else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'items'", typ_pythona(v)),
        ));
    };
    let mut out = Vec::with_capacity(m.len());
    for (k, val) in m {
        let tekst = match val {
            Value::String(s) => s.clone(),
            v if zwarty => {
                return Err(Blad::komunikat(
                    Rodzaj::BrakAtrybutu,
                    format!("'{}' object has no attribute 'rstrip'", typ_pythona(v)),
                ));
            }
            v => tekst_pythona(v),
        };
        out.push((k.clone(), tekst));
    }
    Ok(out)
}

fn mapa_tekstow_wymagana(obj: &Map<String, Value>, klucz: &str) -> Result<BTreeMap<String, String>, Blad> {
    let v = obj.get(klucz).ok_or_else(|| brak_argumentu(klucz))?;
    let Value::Object(m) = v else {
        return Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(v)),
        ));
    };
    let mut out = BTreeMap::new();
    for (k, val) in m {
        let Value::String(s) = val else {
            return Err(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'strip'", typ_pythona(val)),
            ));
        };
        out.insert(k.clone(), s.clone());
    }
    Ok(out)
}

fn mapa_tekstow_opcjonalna(obj: &Map<String, Value>, klucz: &str) -> Result<Option<BTreeMap<String, String>>, Blad> {
    match obj.get(klucz) {
        None => Ok(None),
        Some(v) if !prawdziwa(v) => Ok(None),
        Some(Value::Object(m)) => {
            let mut out = BTreeMap::new();
            for (k, val) in m {
                let s = match val {
                    Value::String(s) => s.clone(),
                    v if !prawdziwa(v) => String::new(),
                    v => tekst_pythona(v),
                };
                out.insert(k.clone(), s);
            }
            Ok(Some(out))
        }
        Some(v) => Err(Blad::komunikat(
            Rodzaj::BrakAtrybutu,
            format!("'{}' object has no attribute 'get'", typ_pythona(v)),
        )),
    }
}

/// Wywołanie funkcji z `wiedza/mapa.py` po nazwie (także z prefiksem `mapa.` albo `wiedza.mapa.`)
/// i obiekcie nazwanych parametrów wg oryginału.
pub fn wywolaj(nazwa: &str, args: &Value) -> Result<Value, Blad> {
    let bez_wiedzy = nazwa.strip_prefix("wiedza.").unwrap_or(nazwa);
    let operacja = bez_wiedzy.strip_prefix("mapa.").unwrap_or(bez_wiedzy);
    let obj = obiekt(args)?;
    match operacja {
        "tokeny" => {
            let tekst = tekst_wymagany(obj, "tekst")?;
            Ok(Value::from(mapa::tokeny(tekst)))
        }
        "sekcje" => {
            let tekst = tekst_lub_pusty(obj, "tekst")?;
            let mut out = Map::new();
            for (nazwa, tresc) in mapa::sekcje(Some(tekst.as_str())) {
                out.insert(nazwa, Value::String(tresc));
            }
            Ok(Value::Object(out))
        }
        "zloz" => {
            let mapa_repo = tekst_lub_pusty(obj, "mapa_repo")?;
            let mapa_nakladka = tekst_do_sekcji(obj, "mapa_nakladka")?;
            let wynik = mapa::zloz(&mapa_repo, mapa_nakladka.as_deref());
            Ok(Value::Array(
                wynik
                    .into_iter()
                    .map(|(nazwa, tresc)| Value::Array(vec![Value::String(nazwa), Value::String(tresc)]))
                    .collect(),
            ))
        }
        "czas_po_polsku" => {
            let kiedy = tekst_str_or_empty(obj, "kiedy")?;
            Ok(Value::String(mapa::czas_po_polsku(&kiedy)))
        }
        "render_harmonogram" => {
            let zwarty = obj.get("zwarty").is_some_and(prawdziwa);
            let cron = lista_obiektow_wymagana(obj, "cron")?;
            let timery = if zwarty {
                None
            } else {
                lista_obiektow_opcjonalna(obj, "timery")?
            };
            Ok(Value::String(mapa::render_harmonogram(
                &cron,
                timery.as_deref(),
                zwarty,
            )))
        }
        "render_sciezki" => {
            let zwarty = obj.get("zwarty").is_some_and(prawdziwa);
            let sciezki = pary_sciezek(obj, "sciezki", zwarty)?;
            Ok(Value::String(mapa::render_sciezki(&sciezki, zwarty)))
        }
        "render_agenci" => {
            let agenci = lista_obiektow_wymagana(obj, "agenci")?;
            Ok(Value::String(mapa::render_agenci(&agenci)))
        }
        "render_skille" => {
            let agenci = lista_obiektow_wymagana(obj, "agenci")?;
            Ok(Value::String(mapa::render_skille(&agenci)))
        }
        "render_arsenal" => {
            let arsenal = tekst_lub_pusty(obj, "arsenal")?;
            Ok(Value::String(mapa::render_arsenal(&arsenal)))
        }
        "notatka" => {
            let mapa_repo = tekst_lub_pusty(obj, "mapa_repo")?;
            let mapa_nakladka = tekst_do_sekcji(obj, "mapa_nakladka")?;
            let bloki = mapa_tekstow_wymagana(obj, "gen")?;
            let zrodla = mapa_tekstow_opcjonalna(obj, "zrodla")?;
            let tytul = match obj.get("tytul") {
                None => mapa::TYTUL.to_owned(),
                Some(v) => tekst_pythona(v),
            };
            Ok(Value::String(mapa::notatka(
                &mapa_repo,
                mapa_nakladka.as_deref(),
                &bloki,
                zrodla.as_ref(),
                &tytul,
            )))
        }
        "rdzen" => {
            let mapa_repo = tekst_lub_pusty(obj, "mapa_repo")?;
            let mapa_nakladka = tekst_do_sekcji(obj, "mapa_nakladka")?;
            let cron = match obj.get("cron") {
                Some(v) if !prawdziwa(v) => Vec::new(),
                _ => lista_obiektow_wymagana(obj, "cron")?,
            };
            let sciezki = match obj.get("sciezki") {
                Some(v) if !prawdziwa(v) => Vec::new(),
                _ => pary_sciezek(obj, "sciezki", true)?,
            };
            Ok(Value::String(mapa::rdzen(
                &mapa_repo,
                mapa_nakladka.as_deref(),
                &cron,
                &sciezki,
            )))
        }
        "zadania_cron_profili" => {
            let profile = tekst_wymagany(obj, "profile")?;
            let sciezka = if profile.is_empty() {
                Path::new(".")
            } else {
                Path::new(profile)
            };
            let wynik = mapa::zadania_cron_profili(sciezka);
            Ok(Value::Array(wynik.into_iter().map(Value::Object).collect()))
        }
        "timery_systemd" => {
            let katalog: Option<&Path> = match obj.get("katalog_user") {
                None => None,
                Some(Value::Null) => None,
                Some(Value::String(s)) if !s.is_empty() => Some(Path::new(s)),
                Some(v) if !prawdziwa(v) => None,
                Some(v) => return Err(zly_typ("katalog_user", "ścieżką albo None", v)),
            };
            let wynik = mapa::timery_systemd(katalog);
            Ok(Value::Array(wynik.into_iter().map(Value::Object).collect()))
        }
        "SEKCJE" => Ok(Value::Array(
            mapa::SEKCJE.iter().map(|s| Value::String((*s).to_owned())).collect(),
        )),
        "TYTUL" => Ok(Value::String(mapa::TYTUL.to_owned())),
        "ZNAKOW_NA_TOKEN" => Ok(Value::from(mapa::ZNAKOW_NA_TOKEN)),
        _ => Err(Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("nieznana operacja mapy: {nazwa}"),
        )),
    }
}
