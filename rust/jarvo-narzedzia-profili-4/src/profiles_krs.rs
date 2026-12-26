//! KRS (API Ministerstwa Sprawiedliwości, bez klucza): odpisy firm i dzienny biuletyn wpisów → sygnały Łowcy.
//!
//! Logika profilu `jarvo-lowca` bez Pythona. Wywołania sąsiada `lowca_lib` (HTTP z pamięcią, typy e-maili, skróty
//! nazw, województwa, JSONL, podsumowanie) idą przez cechę `Lowca`; wiązanie PyO3 podaje tam prawdziwy moduł
//! `lowca_lib`. Pomoc CLI i błędy parsowania są tu, żeby treść pomocy została znak w znak z oryginałem.

use std::collections::BTreeSet;
use std::ffi::OsStr;
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};

use serde_json::{Map, Value};

use jarvo_fundament::KROK_PRZERWANIA;
use jarvo_fundament::json::{dumps, parsuj as parsuj_liczbe, prawdziwa, tekst_pythona, typ_pythona};
use jarvo_fundament::{Blad, Rodzaj, system};

/// Opis modułu i treść pomocy CLI (`description=__doc__`).
pub(crate) const OPIS: &str = "\
KRS (API Ministerstwa Sprawiedliwości, bez klucza): odpisy firm i dzienny biuletyn wpisów → sygnały Łowcy.

    jarvo skrypt krs odpis 0000019193 [1269896 …] [--json]           # dane firmy: NIP, PKD, adres, województwo, kapitał, e-mail, www
    jarvo skrypt krs biuletyn 2026-09-29 [--nowe] [--pkd 62,63.1] [--woj MAZOWIECKIE,PL12] [--limit 800] [-o sygnaly.jsonl]

`biuletyn`: podmioty z wpisem danego dnia (kilka tysięcy). Każdy odpis to jedno zapytanie (pauza LOWCA_PAUZA,
pamięć odpowiedzi), więc filtry i `--limit` trzymają koszt w ryzach. `--nowe`: tylko firmy zarejestrowane tego dnia
(numery KRS od najwyższych; koniec po 40 kolejnych starszych). Sygnały: `krs-nowa-firma` albo `krs-wpis`.
Nazwiska zarządu API maskuje: w odpisie są tylko funkcje. E-mail z KRS dostaje typ (ogólny, rolowy, osobowy).
";

/// Publiczne API KRS.
pub(crate) const API: &str = "https://api-krs.ms.gov.pl/api";

/// Ile kolejnych starszych wpisów kończy szukanie nowych firm.
pub(crate) const KONIEC_NOWYCH: i64 = 40;

/// Sąsiad `lowca_lib`: wszystko, czego moduł nie liczy sam.
pub trait Lowca: Sync {
    type Blad: From<Blad> + Send;

    /// `lowca_lib.json_z(url, pamiec_h=pamiec_h)`.
    fn json_z(&self, url: &str, pamiec_h: i64) -> Result<Value, Self::Blad>;
    /// `lowca_lib.typ_emaila(email)`.
    fn typ_emaila(&self, email: &str) -> Result<String, Self::Blad>;
    /// `lowca_lib.krotka_nazwa(nazwa)` (argument może być None).
    fn krotka_nazwa(&self, nazwa: &Value) -> Result<String, Self::Blad>;
    /// `lowca_lib.WOJ.get(kod)`.
    fn woj(&self, kod: &str) -> Result<Option<String>, Self::Blad>;
    /// `lowca_lib.zapisz_jsonl(wiersze, plik)`.
    fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), Self::Blad>;
    /// `lowca_lib.podsumowanie()`.
    fn podsumowanie(&self) -> Result<String, Self::Blad>;
    /// Zapis na `sys.stdout` bez dodawania końca linii.
    fn pisz_stdout(&self, tekst: &str) -> Result<(), Self::Blad>;
    /// Zapis na `sys.stderr` bez dodawania końca linii.
    fn pisz_stderr(&self, tekst: &str) -> Result<(), Self::Blad>;
    /// Komunikat, gdy błąd to `lowca_lib.Blokada`; inaczej None.
    fn blokada(&self, blad: &Self::Blad) -> Option<String>;
}

/// Liczniki biuletynu.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Staty {
    pub w_biuletynie: i64,
    pub sprawdzone: i64,
    pub pasuje: i64,
}

impl Staty {
    pub(crate) fn jako_value(&self) -> Value {
        let mut mapa = Map::new();
        mapa.insert("w_biuletynie".to_owned(), Value::from(self.w_biuletynie));
        mapa.insert("sprawdzone".to_owned(), Value::from(self.sprawdzone));
        mapa.insert("pasuje".to_owned(), Value::from(self.pasuje));
        Value::Object(mapa)
    }
}

/// Argumenty `biuletyn` po odczytaniu z CLI lub z Pythona.
#[derive(Debug, Clone, Copy)]
pub(crate) struct ParametryBiuletynu<'a> {
    pub data: &'a str,
    pub nowe: bool,
    pub pkd: &'a [String],
    pub woj: &'a [String],
    pub limit: i64,
    pub watki: i64,
}

/// Wynik `main`: kod wyjścia albo `SystemExit` z argparse.
#[derive(Debug)]
pub enum BladMain<E> {
    SystemExit(i32),
    Blad(E),
}

type Sloty<T, E> = Mutex<Vec<Option<Result<T, E>>>>;

fn blad_atrybutu(v: &Value, nazwa: &str) -> Blad {
    Blad::komunikat(
        Rodzaj::BrakAtrybutu,
        format!("'{}' object has no attribute '{}'", typ_pythona(v), nazwa),
    )
}

fn jako_mapa<'a>(v: &'a Value, metoda: &str) -> Result<&'a Map<String, Value>, Blad> {
    v.as_object().ok_or_else(|| blad_atrybutu(v, metoda))
}

fn get_or(v: &Value, klucz: &str, domyslny: Value) -> Result<Value, Blad> {
    let mapa = jako_mapa(v, "get")?;
    Ok(mapa.get(klucz).cloned().unwrap_or(domyslny))
}

fn get_opt(v: &Value, klucz: &str) -> Result<Value, Blad> {
    get_or(v, klucz, Value::Null)
}

fn indeks<'a>(v: &'a Value, klucz: &str) -> Result<&'a Value, Blad> {
    match v {
        Value::Object(mapa) => mapa
            .get(klucz)
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, klucz.to_owned())),
        Value::Array(_) => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "list indices must be integers or slices, not str".to_owned(),
        )),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not subscriptable", typ_pythona(inne)),
        )),
    }
}

fn jako_lista(v: &Value) -> Result<&Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

fn int_z_napisu(s: &str) -> Result<i128, Blad> {
    parsuj_liczbe::<i128>(s).ok_or_else(|| {
        Blad::komunikat(
            Rodzaj::ZlaWartosc,
            format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
        )
    })
}

fn int_z_wartosci(v: &Value) -> Result<i128, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1 } else { 0 }),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i128::from(i))
            } else if let Some(u) = n.as_u64() {
                Ok(i128::from(u))
            } else if let Some(f) = n.as_f64() {
                if f.is_nan() {
                    Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float NaN to integer",
                    ))
                } else if f.is_infinite() {
                    Err(Blad::komunikat(
                        Rodzaj::ZlaWartosc,
                        "cannot convert float infinity to integer",
                    ))
                } else {
                    Ok(f.trunc() as i128)
                }
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "cannot convert number to integer"))
            }
        }
        Value::String(s) => int_z_napisu(s),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

/// `url_odpisu(krs, rejestr)` z wartości JSON: `int(krs)` i format `:010d`.
pub(crate) fn url_odpisu_wartosc(krs: &Value, rejestr: &Value) -> Result<String, Blad> {
    let numer = int_z_wartosci(krs)?;
    Ok(format!(
        "{API}/krs/OdpisAktualny/{numer:010}?rejestr={}&format=json",
        tekst_pythona(rejestr)
    ))
}

/// `url_odpisu(krs: str, rejestr: str)`.
pub(crate) fn url_odpisu(krs: &str, rejestr: &str) -> Result<String, Blad> {
    url_odpisu_wartosc(&Value::String(krs.to_owned()), &Value::String(rejestr.to_owned()))
}

/// `_data`: „29.09.2026” → „2026-09-29”; inne wartości zostają bez zmian.
fn data_z_wartosci(d: Option<&Value>) -> Result<Value, Blad> {
    let Some(v) = d else {
        return Ok(Value::Null);
    };
    if !prawdziwa(v) {
        return Ok(v.clone());
    }
    let tekst = match v {
        Value::String(s) => s,
        inne => return Err(blad_atrybutu(inne, "count")),
    };
    if tekst.matches('.').count() != 2 {
        return Ok(Value::String(tekst.clone()));
    }
    let czesci: Vec<&str> = tekst.split('.').collect();
    Ok(Value::String(format!("{}-{}-{}", czesci[2], czesci[1], czesci[0])))
}

/// `_pkd`: „kodDzial.kodKlasa.kodPodklasa” bez skrajnych kropek.
fn pkd_z_wartosci(p: &Value) -> Result<String, Blad> {
    let dzial = get_or(p, "kodDzial", Value::String(String::new()))?;
    let klasa = get_or(p, "kodKlasa", Value::String(String::new()))?;
    let podklasa = get_or(p, "kodPodklasa", Value::String(String::new()))?;
    let tekst = format!(
        "{}.{}.{}",
        tekst_pythona(&dzial),
        tekst_pythona(&klasa),
        tekst_pythona(&podklasa)
    );
    Ok(tekst.trim_matches('.').to_owned())
}

fn napis_strip_lower(v: &Value) -> Result<Option<String>, Blad> {
    let tekst = if !prawdziwa(v) {
        String::new()
    } else {
        match v {
            Value::String(s) => s.clone(),
            inne => return Err(blad_atrybutu(inne, "strip")),
        }
    };
    let wynik = system::py_strip(&tekst).to_lowercase();
    Ok(if wynik.is_empty() { None } else { Some(wynik) })
}

fn lower_lub_puste(v: &Value) -> Result<String, Blad> {
    if !prawdziwa(v) {
        return Ok(String::new());
    }
    match v {
        Value::String(s) => Ok(s.to_lowercase()),
        inne => Err(blad_atrybutu(inne, "lower")),
    }
}

/// `normalizuj(odpis, rejestr)`: odpis KRS → słownik firmy w kolejności kluczy Pythona.
pub(crate) fn normalizuj<Z: Lowca>(odpis: &Value, rejestr: &str, zrodlo: &Z) -> Result<Value, Z::Blad> {
    let n = indeks(odpis, "naglowekA")?;
    let dane = indeks(odpis, "dane")?;
    let d1 = get_or(dane, "dzial1", Value::Object(Map::new()))?;
    let d2 = get_or(dane, "dzial2", Value::Object(Map::new()))?;
    let d3 = get_or(dane, "dzial3", Value::Object(Map::new()))?;
    let pod = get_or(&d1, "danePodmiotu", Value::Object(Map::new()))?;
    let sa = get_or(&d1, "siedzibaIAdres", Value::Object(Map::new()))?;
    let ident = get_or(&pod, "identyfikatory", Value::Object(Map::new()))?;
    let przedmiot = get_or(&d3, "przedmiotDzialalnosci", Value::Object(Map::new()))?;
    let glowne = get_opt(&przedmiot, "przedmiotPrzewazajacejDzialalnosci")?;
    let inne = get_opt(&przedmiot, "przedmiotPozostalejDzialalnosci")?;
    let adres = get_or(&sa, "adres", Value::Object(Map::new()))?;
    let kapital = get_opt(&d1, "kapital")?;
    let kapital_obj = if prawdziwa(&kapital) {
        kapital
    } else {
        Value::Object(Map::new())
    };
    let wysokosc = get_opt(&kapital_obj, "wysokoscKapitaluZakladowego")?;
    let kap = if prawdziwa(&wysokosc) {
        wysokosc
    } else {
        Value::Object(Map::new())
    };
    let email_v = get_opt(&sa, "adresPocztyElektronicznej")?;
    let email = napis_strip_lower(&email_v)?;
    let www_v = get_opt(&sa, "adresStronyInternetowej")?;
    let www = napis_strip_lower(&www_v)?;
    let reprezentacja = get_opt(&d2, "reprezentacja")?;
    let reprezentacja_obj = if prawdziwa(&reprezentacja) {
        reprezentacja
    } else {
        Value::Object(Map::new())
    };
    let sklad_v = get_opt(&reprezentacja_obj, "sklad")?;
    let mut zarzad = Vec::new();
    if prawdziwa(&sklad_v) {
        for s in jako_lista(&sklad_v)? {
            let funkcja = get_opt(s, "funkcjaWOrganie")?;
            if prawdziwa(&funkcja) {
                zarzad.push(funkcja);
            }
        }
    }

    let mut wynik = Map::new();
    wynik.insert("krs".to_owned(), get_opt(n, "numerKRS")?);
    wynik.insert("rejestr".to_owned(), Value::String(rejestr.to_owned()));
    wynik.insert("nazwa".to_owned(), get_opt(&pod, "nazwa")?);
    wynik.insert("forma".to_owned(), get_opt(&pod, "formaPrawna")?);
    wynik.insert("nip".to_owned(), get_opt(&ident, "nip")?);
    wynik.insert("regon".to_owned(), get_opt(&ident, "regon")?);
    let siedziba_v = get_opt(&sa, "siedziba")?;
    let siedziba = if prawdziwa(&siedziba_v) {
        siedziba_v
    } else {
        Value::Object(Map::new())
    };
    wynik.insert("woj".to_owned(), get_opt(&siedziba, "wojewodztwo")?);
    wynik.insert("miejscowosc".to_owned(), get_opt(&siedziba, "miejscowosc")?);
    let pola_adresu = ["ulica", "nrDomu", "kodPocztowy", "poczta"];
    let mut czesci_adresu = Vec::new();
    for pole in pola_adresu {
        let wartosc = get_opt(&adres, pole)?;
        if prawdziwa(&wartosc) {
            match wartosc {
                Value::String(s) => czesci_adresu.push(s),
                inne => {
                    let indeks_skladnika = czesci_adresu.len();
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!(
                            "sequence item {indeks_skladnika}: expected str instance, {} found",
                            typ_pythona(&inne)
                        ),
                    )
                    .into());
                }
            }
        }
    }
    wynik.insert("adres".to_owned(), Value::String(czesci_adresu.join(" ")));
    if prawdziwa(&glowne) {
        let lista = jako_lista(&glowne)?;
        let pierwszy = lista
            .first()
            .ok_or_else(|| Blad::komunikat(Rodzaj::BrakKlucza, "0".to_owned()))?;
        wynik.insert("pkd".to_owned(), Value::String(pkd_z_wartosci(pierwszy)?));
        wynik.insert("pkd_opis".to_owned(), get_opt(pierwszy, "opis")?);
    } else {
        wynik.insert("pkd".to_owned(), Value::Null);
        wynik.insert("pkd_opis".to_owned(), Value::Null);
    }
    let mut pkd_inne = Vec::new();
    if prawdziwa(&inne) {
        for p in jako_lista(&inne)? {
            pkd_inne.push(Value::String(pkd_z_wartosci(p)?));
        }
    }
    wynik.insert("pkd_inne".to_owned(), Value::Array(pkd_inne));
    wynik.insert(
        "data_rejestracji".to_owned(),
        data_z_wartosci(Some(&get_opt(n, "dataRejestracjiWKRS")?))?,
    );
    wynik.insert(
        "ostatni_wpis".to_owned(),
        data_z_wartosci(Some(&get_opt(n, "dataOstatniegoWpisu")?))?,
    );
    let wartosc_kapitalu = get_opt(&kap, "wartosc")?;
    if prawdziwa(&wartosc_kapitalu) {
        let waluta = get_opt(&kap, "waluta")?;
        wynik.insert(
            "kapital".to_owned(),
            Value::String(format!(
                "{} {}",
                tekst_pythona(&wartosc_kapitalu),
                tekst_pythona(&waluta)
            )),
        );
    } else {
        wynik.insert("kapital".to_owned(), Value::Null);
    }
    wynik.insert(
        "email".to_owned(),
        email.clone().map(Value::String).unwrap_or(Value::Null),
    );
    let email_typ = match &email {
        Some(e) => Value::String(zrodlo.typ_emaila(e)?),
        None => Value::Null,
    };
    wynik.insert("email_typ".to_owned(), email_typ);
    wynik.insert("www".to_owned(), www.map(Value::String).unwrap_or(Value::Null));
    wynik.insert("zarzad_funkcje".to_owned(), Value::Array(zarzad));
    Ok(Value::Object(wynik))
}

/// `odpis(krs)`: odpis z rejestru P, a gdy go nie ma, z S.
pub(crate) fn odpis_wartosc<Z: Lowca>(krs: &Value, zrodlo: &Z) -> Result<Option<Value>, Z::Blad> {
    for rejestr in ["P", "S"] {
        let url = url_odpisu_wartosc(krs, &Value::String(rejestr.to_owned()))?;
        let d = zrodlo.json_z(&url, 20)?;
        if prawdziwa(&d) {
            let odpis_v = get_opt(&d, "odpis")?;
            if prawdziwa(&odpis_v) {
                return Ok(Some(normalizuj(&odpis_v, rejestr, zrodlo)?));
            }
        }
    }
    Ok(None)
}

/// `pasuje(f, pkd, woj)`: prefiksy PKD (bez kropek) i województwo (wielkimi literami).
pub(crate) fn pasuje(f: &Value, pkd: &[String], woj: &[String]) -> Result<bool, Blad> {
    if !pkd.is_empty() {
        let pkd_v = get_opt(f, "pkd")?;
        let pierwszy = if prawdziwa(&pkd_v) {
            pkd_v
        } else {
            Value::String(String::new())
        };
        let inne_v = get_opt(f, "pkd_inne")?;
        let mut kody = vec![pierwszy];
        if prawdziwa(&inne_v) {
            match inne_v {
                Value::Array(lista) => kody.extend(lista),
                inne => {
                    return Err(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("can only concatenate list (not \"{}\") to list", typ_pythona(&inne)),
                    ));
                }
            }
        }
        let pkd_czyste: Vec<String> = pkd.iter().map(|p| p.replace('.', "")).collect();
        let mut znaleziono = false;
        for k in &kody {
            let k_tekst = match k {
                Value::String(s) => s,
                inne => return Err(blad_atrybutu(inne, "replace")),
            };
            let k_czysty = k_tekst.replace('.', "");
            if pkd_czyste.iter().any(|p| k_czysty.starts_with(p)) {
                znaleziono = true;
                break;
            }
        }
        if !znaleziono {
            return Ok(false);
        }
    }
    if !woj.is_empty() {
        let woj_v = get_opt(f, "woj")?;
        let gora = if !prawdziwa(&woj_v) {
            String::new()
        } else {
            match woj_v {
                Value::String(s) => s.to_uppercase(),
                inne => return Err(blad_atrybutu(&inne, "upper")),
            }
        };
        if !woj.iter().any(|w| w == &gora) {
            return Ok(false);
        }
    }
    Ok(true)
}

/// `sygnal(f, data)`: sygnał `krs-nowa-firma` albo `krs-wpis` w formacie Łowcy.
pub(crate) fn sygnal<Z: Lowca>(f: &Value, data: &str, zrodlo: &Z) -> Result<Value, Z::Blad> {
    let data_rejestracji = get_opt(f, "data_rejestracji")?;
    let nowa = matches!(&data_rejestracji, Value::String(s) if s.as_str() == data);
    let zrodlo_url = url_odpisu_wartosc(indeks(f, "krs")?, indeks(f, "rejestr")?)?;
    let opis = if nowa {
        let forma = get_opt(f, "forma")?;
        let krotka = zrodlo.krotka_nazwa(&forma)?;
        let krotka = if krotka.is_empty() { "firma".to_owned() } else { krotka };
        let pkd_opis_v = get_opt(f, "pkd_opis")?;
        let pkd_opis = lower_lub_puste(&pkd_opis_v)?;
        let pkd_v = get_opt(f, "pkd")?;
        format!(
            "zarejestrowana w KRS {data} ({krotka}): {pkd_opis} (PKD {})",
            tekst_pythona(&pkd_v)
        )
    } else {
        let pkd_v = get_opt(f, "pkd")?;
        format!("wpis w KRS {data} (PKD {})", tekst_pythona(&pkd_v))
    };
    let mut firma = Map::new();
    for klucz in [
        "nazwa",
        "nip",
        "krs",
        "regon",
        "woj",
        "miejscowosc",
        "adres",
        "pkd",
        "www",
    ] {
        firma.insert(klucz.to_owned(), get_opt(f, klucz)?);
    }
    let email_v = get_opt(f, "email")?;
    let kontakty = if prawdziwa(&email_v) {
        let wartosc = indeks(f, "email")?.clone();
        let rodzaj = indeks(f, "email_typ")?.clone();
        let zrodlo_kontaktu = url_odpisu_wartosc(indeks(f, "krs")?, indeks(f, "rejestr")?)?;
        let mut kontakt = Map::new();
        kontakt.insert("typ".to_owned(), Value::String("email".to_owned()));
        kontakt.insert("wartosc".to_owned(), wartosc);
        kontakt.insert("rodzaj".to_owned(), rodzaj);
        kontakt.insert("zrodlo".to_owned(), Value::String(zrodlo_kontaktu));
        Value::Array(vec![Value::Object(kontakt)])
    } else {
        Value::Array(Vec::new())
    };
    let mut szczegoly = Map::new();
    for klucz in ["forma", "kapital", "data_rejestracji", "zarzad_funkcje", "pkd_opis"] {
        szczegoly.insert(klucz.to_owned(), get_opt(f, klucz)?);
    }
    let mut wynik = Map::new();
    let typ = if nowa { "krs-nowa-firma" } else { "krs-wpis" };
    wynik.insert("typ".to_owned(), Value::String(typ.to_owned()));
    wynik.insert("data".to_owned(), Value::String(data.to_owned()));
    wynik.insert("zrodlo".to_owned(), Value::String(zrodlo_url));
    wynik.insert("opis".to_owned(), Value::String(opis));
    wynik.insert("firma".to_owned(), Value::Object(firma));
    wynik.insert("kontakty".to_owned(), kontakty);
    wynik.insert("szczegoly".to_owned(), Value::Object(szczegoly));
    Ok(Value::Object(wynik))
}

/// `lista(arg, upper)`: elementy po przecinku bez pustych, opcjonalnie przez `lowca_lib.WOJ`.
pub(crate) fn lista<Z: Lowca>(arg: Option<&str>, upper: bool, zrodlo: &Z) -> Result<Vec<String>, Z::Blad> {
    let tekst = arg.unwrap_or("");
    let mut wynik: Vec<String> = tekst
        .split(',')
        .map(system::py_strip)
        .filter(|x| !x.is_empty())
        .map(str::to_owned)
        .collect();
    if upper {
        let mut nowe = Vec::with_capacity(wynik.len());
        for x in wynik {
            let gora = x.to_uppercase();
            nowe.push(zrodlo.woj(&gora)?.unwrap_or(gora));
        }
        wynik = nowe;
    }
    Ok(wynik)
}

/// `lista(arg, upper)` z argumentem Pythona: fałszywa wartość to pusty napis, inna niż napis to AttributeError.
pub(crate) fn lista_wartosc<Z: Lowca>(arg: &Value, upper: bool, zrodlo: &Z) -> Result<Vec<String>, Z::Blad> {
    if !prawdziwa(arg) {
        return lista(None, upper, zrodlo);
    }
    match arg {
        Value::String(s) => lista(Some(s), upper, zrodlo),
        inne => Err(blad_atrybutu(inne, "split").into()),
    }
}

fn numery_z_biuletynu(lista_val: &Value) -> Result<Vec<i128>, Blad> {
    let elementy: Vec<Value> = if !prawdziwa(lista_val) {
        Vec::new()
    } else {
        match lista_val {
            Value::Array(a) => a.clone(),
            Value::Object(o) => o.keys().map(|k| Value::String(k.clone())).collect(),
            Value::String(s) => s.chars().map(|c| Value::String(c.to_string())).collect(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        }
    };
    let mut numery = BTreeSet::new();
    for element in elementy {
        numery.insert(int_z_wartosci(&element)?);
    }
    Ok(numery.into_iter().rev().collect())
}

fn przytnij_limitem(numery: &[i128], limit: i64) -> Vec<i128> {
    let dlugosc = numery.len() as u128;
    let ile = if limit >= 0 {
        (limit as u128).min(dlugosc)
    } else {
        dlugosc.saturating_sub(limit.unsigned_abs() as u128)
    } as usize;
    numery[..ile].to_vec()
}

fn przetworz_partie<Z, T, F>(
    zrodlo: &Z,
    elementy: &[i128],
    watki: usize,
    przerwanie: &mut dyn FnMut() -> Result<(), Z::Blad>,
    praca: F,
) -> Result<Vec<T>, Z::Blad>
where
    Z: Lowca,
    T: Send,
    F: Fn(&Z, i128) -> Result<T, Z::Blad> + Sync,
{
    let n = elementy.len();
    przerwanie()?;
    if n == 0 {
        return Ok(Vec::new());
    }
    let liczba_watkow = watki.min(n).max(1);
    let kolejny = AtomicUsize::new(0);
    let zatrzymaj = AtomicBool::new(false);
    let wyniki: Sloty<T, Z::Blad> = Mutex::new((0..n).map(|_| None).collect());
    let (nadawca, odbiorca) = mpsc::channel::<()>();
    let mut blad_przerwania: Option<Z::Blad> = None;
    std::thread::scope(|zakres| {
        for _ in 0..liczba_watkow {
            let nadawca = nadawca.clone();
            let kolejny = &kolejny;
            let zatrzymaj = &zatrzymaj;
            let wyniki = &wyniki;
            let praca = &praca;
            zakres.spawn(move || {
                loop {
                    if zatrzymaj.load(Ordering::Relaxed) {
                        break;
                    }
                    let indeks = kolejny.fetch_add(1, Ordering::Relaxed);
                    if indeks >= n {
                        break;
                    }
                    let wynik = praca(zrodlo, elementy[indeks]);
                    if let Ok(mut sloty) = wyniki.lock() {
                        sloty[indeks] = Some(wynik);
                    }
                    if nadawca.send(()).is_err() {
                        break;
                    }
                }
            });
        }
        drop(nadawca);
        let mut odebrane = 0usize;
        while odebrane < n {
            match odbiorca.recv_timeout(KROK_PRZERWANIA) {
                Ok(()) => odebrane += 1,
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            if blad_przerwania.is_none()
                && let Err(e) = przerwanie()
            {
                blad_przerwania = Some(e);
                zatrzymaj.store(true, Ordering::Relaxed);
                break;
            }
        }
    });
    if let Some(e) = blad_przerwania {
        return Err(e);
    }
    przerwanie()?;
    let mut sloty = match wyniki.into_inner() {
        Ok(sloty) => sloty,
        Err(_) => {
            return Err(Blad::komunikat(Rodzaj::Nieosiagalne, "wątek zakończył się błędem").into());
        }
    };
    let mut wynik = Vec::with_capacity(n);
    for slot in sloty.iter_mut() {
        match slot.take() {
            Some(Ok(w)) => wynik.push(w),
            Some(Err(e)) => return Err(e),
            None => {
                return Err(Blad::komunikat(Rodzaj::Nieosiagalne, "brak wyniku wątku").into());
            }
        }
    }
    Ok(wynik)
}

/// `biuletyn` ze statystykami jako struktura.
pub(crate) fn biuletyn_stat<Z: Lowca>(
    parametry: &ParametryBiuletynu<'_>,
    zrodlo: &Z,
    przerwanie: &mut dyn FnMut() -> Result<(), Z::Blad>,
) -> Result<(Vec<Value>, Staty), Z::Blad> {
    let lista_url = format!("{API}/Krs/Biuletyn/{}", parametry.data);
    let lista_val = zrodlo.json_z(&lista_url, 6)?;
    let numery = numery_z_biuletynu(&lista_val)?;
    let mut staty = Staty {
        w_biuletynie: numery.len() as i64,
        sprawdzone: 0,
        pasuje: 0,
    };
    let mut wyniki = Vec::new();
    if parametry.nowe {
        let step = i128::from(parametry.watki) * 4;
        if step == 0 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "range() arg 3 must not be zero").into());
        }
        let stop = std::cmp::min(numery.len() as i128, i128::from(parametry.limit));
        if step > 0 {
            let krok = step as usize;
            let granica = stop.max(0) as usize;
            let mut start = 0usize;
            let mut starsze: i64 = 0;
            while start < granica {
                przerwanie()?;
                // Jak range w biuletynie: limit dotyczy początku partii, ostatnia też jest pełna.
                let koniec = start.saturating_add(krok).min(numery.len());
                let partia = przetworz_partie(
                    zrodlo,
                    &numery[start..koniec],
                    parametry.watki as usize,
                    przerwanie,
                    |z, k| odpis_wartosc(&Value::String(k.to_string()), z),
                )?;
                for f in partia {
                    staty.sprawdzone += 1;
                    let Some(f) = f else {
                        continue;
                    };
                    let data_rej = get_opt(&f, "data_rejestracji")?;
                    let nowa = matches!(&data_rej, Value::String(s) if s.as_str() == parametry.data);
                    if nowa {
                        starsze = 0;
                        if pasuje(&f, parametry.pkd, parametry.woj)? {
                            wyniki.push(sygnal(&f, parametry.data, zrodlo)?);
                        }
                    } else {
                        starsze += 1;
                    }
                }
                if starsze >= KONIEC_NOWYCH {
                    break;
                }
                start = koniec;
            }
        } else if stop < 0 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "max_workers must be greater than 0").into());
        }
    } else {
        if parametry.watki <= 0 {
            return Err(Blad::komunikat(Rodzaj::ZlaWartosc, "max_workers must be greater than 0").into());
        }
        let przyciete = przytnij_limitem(&numery, parametry.limit);
        let partia = przetworz_partie(zrodlo, &przyciete, parametry.watki as usize, przerwanie, |z, k| {
            odpis_wartosc(&Value::String(k.to_string()), z)
        })?;
        for f in partia {
            staty.sprawdzone += 1;
            if let Some(f) = f
                && pasuje(&f, parametry.pkd, parametry.woj)?
            {
                wyniki.push(sygnal(&f, parametry.data, zrodlo)?);
            }
        }
    }
    staty.pasuje = wyniki.len() as i64;
    Ok((wyniki, staty))
}

/// `biuletyn(data, nowe, pkd, woj, limit, watki=4)`: (sygnały, statystyki).
pub(crate) fn biuletyn<Z: Lowca>(
    parametry: &ParametryBiuletynu<'_>,
    zrodlo: &Z,
    przerwanie: &mut dyn FnMut() -> Result<(), Z::Blad>,
) -> Result<(Vec<Value>, Value), Z::Blad> {
    let (wyniki, staty) = biuletyn_stat(parametry, zrodlo, przerwanie)?;
    Ok((wyniki, staty.jako_value()))
}

#[derive(Debug, PartialEq, Eq)]
enum Polecenie {
    Odpis {
        krs: Vec<String>,
        json: bool,
    },
    Biuletyn {
        data: String,
        nowe: bool,
        pkd: Option<String>,
        woj: Option<String>,
        limit: i64,
        o: Option<String>,
    },
}

enum WynikParsowania {
    Pomoc(String),
    Blad(String),
    Polecenie(Polecenie),
}

fn szerokosc_pomocy() -> usize {
    std::env::var("COLUMNS")
        .ok()
        .and_then(|s| s.trim().parse::<usize>().ok())
        .filter(|&n| n > 0)
        .map(|n| n.saturating_sub(2))
        .unwrap_or(78)
}

fn get_lines(czesci: &[&str], indent: &str, prefiks: Option<&str>, width: usize) -> Vec<String> {
    let mut linie = Vec::new();
    let mut linia: Vec<&str> = Vec::new();
    let dlugosc_indentu = indent.chars().count();
    let mut dlugosc_linii = match prefiks {
        Some(p) => p.chars().count().saturating_sub(1),
        None => dlugosc_indentu.saturating_sub(1),
    };
    for &czesc in czesci {
        let dlugosc = czesc.chars().count();
        if dlugosc_linii + 1 + dlugosc > width && !linia.is_empty() {
            linie.push(format!("{indent}{}", linia.join(" ")));
            linia.clear();
            dlugosc_linii = dlugosc_indentu.saturating_sub(1);
        }
        linia.push(czesc);
        dlugosc_linii += dlugosc + 1;
    }
    if !linia.is_empty() {
        linie.push(format!("{indent}{}", linia.join(" ")));
    }
    if prefiks.is_some()
        && let Some(pierwsza) = linie.first_mut()
    {
        *pierwsza = pierwsza.chars().skip(dlugosc_indentu).collect();
    }
    linie
}

fn usage_tekst(prog: &str, czesci: &[&str], ile_opcji: usize, width: usize) -> String {
    let prefiks = "usage: ";
    let pelne = format!("{prog} {}", czesci.join(" "));
    if prefiks.chars().count() + pelne.chars().count() <= width {
        return format!("{prefiks}{pelne}");
    }
    let dlugosc_prog = prog.chars().count();
    let mut linie = Vec::new();
    if (prefiks.chars().count() + dlugosc_prog) as f64 <= 0.75 * width as f64 {
        let indent = " ".repeat(prefiks.chars().count() + dlugosc_prog + 1);
        let opcje = &czesci[..ile_opcji];
        let pozycyjne = &czesci[ile_opcji..];
        let mut pierwsze = Vec::with_capacity(1 + opcje.len());
        pierwsze.push(prog);
        pierwsze.extend_from_slice(opcje);
        linie.extend(get_lines(&pierwsze, &indent, Some(prefiks), width));
        linie.extend(get_lines(pozycyjne, &indent, None, width));
    } else {
        let indent = " ".repeat(prefiks.chars().count());
        let opcje = &czesci[..ile_opcji];
        let pozycyjne = &czesci[ile_opcji..];
        let mut wszystkie_czesci = Vec::with_capacity(opcje.len() + pozycyjne.len());
        wszystkie_czesci.extend_from_slice(opcje);
        wszystkie_czesci.extend_from_slice(pozycyjne);
        let mut wszystkie = get_lines(&wszystkie_czesci, &indent, None, width);
        if wszystkie.len() > 1 {
            wszystkie = get_lines(opcje, &indent, None, width);
            wszystkie.extend(get_lines(pozycyjne, &indent, None, width));
        }
        linie.push(prog.to_owned());
        linie.extend(wszystkie);
    }
    format!("{prefiks}{}", linie.join("\n"))
}

fn linie_akcji(akcje: &[(&str, Option<&str>)], help_position: usize) -> String {
    let mut wynik = String::new();
    for (inwokacja, pomoc) in akcje {
        match pomoc {
            Some(tekst) => {
                let dlugosc = inwokacja.chars().count();
                let spacje = help_position.saturating_sub(2 + dlugosc);
                wynik.push_str("  ");
                wynik.push_str(inwokacja);
                wynik.push_str(&" ".repeat(spacje));
                wynik.push_str(tekst);
                wynik.push('\n');
            }
            None => {
                wynik.push_str("  ");
                wynik.push_str(inwokacja);
                wynik.push('\n');
            }
        }
    }
    wynik
}

fn help_position(akcje: &[(&str, Option<&str>)]) -> usize {
    let max_dlugosc = akcje
        .iter()
        .map(|(inwokacja, _)| inwokacja.chars().count())
        .max()
        .unwrap_or(0);
    (max_dlugosc + 4).min(24)
}

fn pomoc_top(prog: &str, width: usize) -> String {
    let usage = usage_tekst(prog, &["[-h]", "{odpis,biuletyn} ..."], 1, width);
    let pozycyjne = [("{odpis,biuletyn}", None)];
    let opcje = [("-h, --help", Some("show this help message and exit"))];
    let help_pos = help_position(&[("{odpis,biuletyn}", None), ("-h, --help", Some(""))]);
    let opis = OPIS.trim_end_matches('\n');
    format!(
        "{usage}\n\n{opis}\n\npositional arguments:\n{}\noptions:\n{}",
        linie_akcji(&pozycyjne, help_pos),
        linie_akcji(&opcje, help_pos)
    )
}

fn pomoc_odpis(prog: &str, width: usize) -> String {
    let usage = usage_tekst(prog, &["[-h]", "[--json]", "krs [krs ...]"], 2, width);
    let pozycyjne = [("krs", None)];
    let opcje = [
        ("-h, --help", Some("show this help message and exit")),
        ("--json", None),
    ];
    let help_pos = help_position(&[("krs", None), ("-h, --help", Some("")), ("--json", None)]);
    format!(
        "{usage}\n\npositional arguments:\n{}\noptions:\n{}",
        linie_akcji(&pozycyjne, help_pos),
        linie_akcji(&opcje, help_pos)
    )
}

fn pomoc_biuletyn(prog: &str, width: usize) -> String {
    let usage = usage_tekst(
        prog,
        &[
            "[-h]",
            "[--nowe]",
            "[--pkd PKD]",
            "[--woj WOJ]",
            "[--limit LIMIT]",
            "[-o O]",
            "data",
        ],
        6,
        width,
    );
    let pozycyjne = [("data", Some("RRRR-MM-DD"))];
    let opcje = [
        ("-h, --help", Some("show this help message and exit")),
        ("--nowe", Some("tylko firmy zarejestrowane tego dnia")),
        ("--pkd PKD", Some("prefiksy PKD po przecinku, np. 62,63.1,47.91")),
        ("--woj WOJ", Some("województwa (nazwa albo kod PL14) po przecinku")),
        (
            "--limit LIMIT",
            Some("najwięcej sprawdzonych odpisów (każdy = 1 zapytanie)"),
        ),
        ("-o O", Some("dopisz sygnały do pliku JSONL (domyślnie wypisz)")),
    ];
    let help_pos = help_position(&[
        ("data", Some("")),
        ("-h, --help", Some("")),
        ("--nowe", Some("")),
        ("--pkd PKD", Some("")),
        ("--woj WOJ", Some("")),
        ("--limit LIMIT", Some("")),
        ("-o O", Some("")),
    ]);
    format!(
        "{usage}\n\npositional arguments:\n{}\noptions:\n{}",
        linie_akcji(&pozycyjne, help_pos),
        linie_akcji(&opcje, help_pos)
    )
}

fn jest_pomoc(arg: &str) -> bool {
    arg == "-h" || arg == "--help" || (arg.starts_with("--") && arg.len() > 2 && "--help".starts_with(arg))
}

fn podziel_dluga(arg: &str) -> Option<(&str, Option<&str>)> {
    if !arg.starts_with("--") || arg == "--" {
        return None;
    }
    match arg.split_once('=') {
        Some((nazwa, wartosc)) => Some((nazwa, Some(wartosc))),
        None => Some((arg, None)),
    }
}

fn znajdz_dluga<'a>(nazwa: &str, opcje: &[&'a str]) -> Option<&'a str> {
    opcje.iter().copied().find(|o| o.starts_with(nazwa))
}

fn jest_liczba_ujemna(arg: &str) -> bool {
    let Some(reszta) = arg.strip_prefix('-') else {
        return false;
    };
    if reszta.is_empty() {
        return false;
    }
    if reszta.chars().all(|c| c.is_ascii_digit()) {
        return true;
    }
    let Some((przed, po)) = reszta.split_once('.') else {
        return false;
    };
    !po.is_empty() && po.chars().all(|c| c.is_ascii_digit()) && przed.chars().all(|c| c.is_ascii_digit())
}

fn jest_opcja(arg: &str) -> bool {
    arg.starts_with('-') && arg != "-" && !jest_liczba_ujemna(arg)
}

fn blad_sub(prog: &str, usage: &str, komunikat: &str) -> WynikParsowania {
    WynikParsowania::Blad(format!("{usage}\n{prog}: error: {komunikat}\n"))
}

fn parsuj_odpis(args: &[String], prog: &str, width: usize) -> (WynikParsowania, Vec<String>) {
    let prog_full = format!("{prog} odpis");
    let usage = usage_tekst(&prog_full, &["[-h]", "[--json]", "krs [krs ...]"], 2, width);
    let mut krs = Vec::new();
    let mut json = false;
    let mut extras = Vec::new();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            if jest_pomoc(arg) {
                return (WynikParsowania::Pomoc(pomoc_odpis(&prog_full, width)), extras);
            }
            if let Some((nazwa, wartosc)) = podziel_dluga(arg) {
                if let Some(opcja) = znajdz_dluga(nazwa, &["--help", "--json"]) {
                    match opcja {
                        "--help" => {
                            return (WynikParsowania::Pomoc(pomoc_odpis(&prog_full, width)), extras);
                        }
                        "--json" => {
                            if let Some(v) = wartosc {
                                return (
                                    blad_sub(
                                        &prog_full,
                                        &usage,
                                        &format!(
                                            "argument --json: ignored explicit argument {}",
                                            system::repr_napisu(v)
                                        ),
                                    ),
                                    extras,
                                );
                            }
                            json = true;
                            i += 1;
                            continue;
                        }
                        _ => {}
                    }
                }
                extras.push(arg.clone());
                i += 1;
                continue;
            }
            if arg.starts_with('-') && arg != "-" {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        krs.push(arg.clone());
        i += 1;
    }
    if krs.is_empty() {
        return (
            blad_sub(&prog_full, &usage, "the following arguments are required: krs"),
            extras,
        );
    }
    (WynikParsowania::Polecenie(Polecenie::Odpis { krs, json }), extras)
}

fn parsuj_biuletyn(args: &[String], prog: &str, width: usize) -> (WynikParsowania, Vec<String>) {
    let prog_full = format!("{prog} biuletyn");
    let usage = usage_tekst(
        &prog_full,
        &[
            "[-h]",
            "[--nowe]",
            "[--pkd PKD]",
            "[--woj WOJ]",
            "[--limit LIMIT]",
            "[-o O]",
            "data",
        ],
        6,
        width,
    );
    let mut data: Option<String> = None;
    let mut nowe = false;
    let mut pkd: Option<String> = None;
    let mut woj: Option<String> = None;
    let mut limit: i64 = 800;
    let mut o: Option<String> = None;
    let mut extras = Vec::new();
    let mut po_dwukropku = false;
    let mut i = 0usize;
    let opcje_dlugie = ["--help", "--nowe", "--pkd", "--woj", "--limit"];
    while i < args.len() {
        let arg = &args[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            if jest_pomoc(arg) {
                return (WynikParsowania::Pomoc(pomoc_biuletyn(&prog_full, width)), extras);
            }
            if let Some((nazwa, wartosc)) = podziel_dluga(arg) {
                let Some(opcja) = znajdz_dluga(nazwa, &opcje_dlugie) else {
                    extras.push(arg.clone());
                    i += 1;
                    continue;
                };
                if opcja == "--help" {
                    return (WynikParsowania::Pomoc(pomoc_biuletyn(&prog_full, width)), extras);
                }
                if opcja == "--nowe" {
                    if let Some(v) = wartosc {
                        return (
                            blad_sub(
                                &prog_full,
                                &usage,
                                &format!("argument --nowe: ignored explicit argument {}", system::repr_napisu(v)),
                            ),
                            extras,
                        );
                    }
                    nowe = true;
                    i += 1;
                    continue;
                }
                let (wartosc_opcji, krok) = match wartosc {
                    Some(v) => (v.to_owned(), 1usize),
                    None => {
                        if i + 1 >= args.len() || jest_opcja(&args[i + 1]) {
                            return (
                                blad_sub(&prog_full, &usage, &format!("argument {opcja}: expected one argument")),
                                extras,
                            );
                        }
                        (args[i + 1].clone(), 2usize)
                    }
                };
                if opcja == "--limit" {
                    match parsuj_liczbe::<i64>(&wartosc_opcji) {
                        Some(n) => limit = n,
                        None => {
                            return (
                                blad_sub(
                                    &prog_full,
                                    &usage,
                                    &format!(
                                        "argument --limit: invalid int value: {}",
                                        system::repr_napisu(&wartosc_opcji)
                                    ),
                                ),
                                extras,
                            );
                        }
                    }
                } else if opcja == "--pkd" {
                    pkd = Some(wartosc_opcji);
                } else if opcja == "--woj" {
                    woj = Some(wartosc_opcji);
                }
                i += krok;
                continue;
            }
            if arg.starts_with("-o") && arg != "-" {
                let wartosc_opcji = if arg.len() > 2 {
                    arg[2..].to_owned()
                } else {
                    if i + 1 >= args.len() || jest_opcja(&args[i + 1]) {
                        return (
                            blad_sub(&prog_full, &usage, "argument -o: expected one argument"),
                            extras,
                        );
                    }
                    i += 1;
                    args[i].clone()
                };
                o = Some(wartosc_opcji);
                i += 1;
                continue;
            }
            if arg.starts_with('-') && arg != "-" {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        if data.is_none() {
            data = Some(arg.clone());
        } else {
            extras.push(arg.clone());
        }
        i += 1;
    }
    let Some(data) = data else {
        return (
            blad_sub(&prog_full, &usage, "the following arguments are required: data"),
            extras,
        );
    };
    (
        WynikParsowania::Polecenie(Polecenie::Biuletyn {
            data,
            nowe,
            pkd,
            woj,
            limit,
            o,
        }),
        extras,
    )
}

fn parsuj(argv: &[String], prog: &str) -> WynikParsowania {
    let width = szerokosc_pomocy();
    let usage_top = usage_tekst(prog, &["[-h]", "{odpis,biuletyn} ..."], 1, width);
    let mut extras = Vec::new();
    let mut cmd: Option<&str> = None;
    let mut po_dwukropku = false;
    let mut i = 0usize;
    while i < argv.len() {
        let arg = &argv[i];
        if !po_dwukropku {
            if arg == "--" {
                po_dwukropku = true;
                i += 1;
                continue;
            }
            if jest_pomoc(arg) {
                return WynikParsowania::Pomoc(pomoc_top(prog, width));
            }
            if arg.starts_with('-') && arg != "-" {
                extras.push(arg.clone());
                i += 1;
                continue;
            }
        }
        if arg == "odpis" {
            cmd = Some("odpis");
            i += 1;
            break;
        } else if arg == "biuletyn" {
            cmd = Some("biuletyn");
            i += 1;
            break;
        } else {
            return blad_sub(
                prog,
                &usage_top,
                &format!(
                    "argument cmd: invalid choice: {} (choose from 'odpis', 'biuletyn')",
                    system::repr_napisu(arg)
                ),
            );
        }
    }
    let Some(cmd) = cmd else {
        return blad_sub(prog, &usage_top, "the following arguments are required: cmd");
    };
    let (wynik_sub, extras_sub) = match cmd {
        "odpis" => parsuj_odpis(&argv[i..], prog, width),
        _ => parsuj_biuletyn(&argv[i..], prog, width),
    };
    match wynik_sub {
        WynikParsowania::Polecenie(polecenie) => {
            let mut wszystkie = extras;
            wszystkie.extend(extras_sub);
            if wszystkie.is_empty() {
                WynikParsowania::Polecenie(polecenie)
            } else {
                blad_sub(
                    prog,
                    &usage_top,
                    &format!("unrecognized arguments: {}", wszystkie.join(" ")),
                )
            }
        }
        inne => inne,
    }
}

fn lub(v: &Value, domyslna: &str) -> String {
    if prawdziwa(v) {
        tekst_pythona(v)
    } else {
        domyslna.to_owned()
    }
}

fn format_odpisu(f: &Value) -> Result<String, Blad> {
    let krs = indeks(f, "krs")?;
    let nazwa = indeks(f, "nazwa")?;
    let nip = indeks(f, "nip")?;
    let woj = indeks(f, "woj")?;
    let miejscowosc = indeks(f, "miejscowosc")?;
    let pkd = indeks(f, "pkd")?;
    let pkd_opis = indeks(f, "pkd_opis")?;
    let data_rejestracji = indeks(f, "data_rejestracji")?;
    let email = indeks(f, "email")?;
    let email_typ = indeks(f, "email_typ")?;
    let www = indeks(f, "www")?;
    Ok(format!(
        "{} {} · NIP {} · {}, {} · PKD {} {} · rejestracja {} · e-mail {} ({}) · www {}\n",
        tekst_pythona(krs),
        tekst_pythona(nazwa),
        tekst_pythona(nip),
        tekst_pythona(woj),
        tekst_pythona(miejscowosc),
        tekst_pythona(pkd),
        lub(pkd_opis, ""),
        tekst_pythona(data_rejestracji),
        lub(email, "–"),
        lub(email_typ, "–"),
        lub(www, "–")
    ))
}

fn polecenie_odpis<Z: Lowca>(
    krs: &[String],
    json: bool,
    zrodlo: &Z,
    przerwanie: &mut dyn FnMut() -> Result<(), Z::Blad>,
) -> Result<(), Z::Blad> {
    for k in krs {
        przerwanie()?;
        let f = odpis_wartosc(&Value::String(k.clone()), zrodlo)?;
        let Some(f) = f else {
            zrodlo.pisz_stderr(&format!("✗ {k}: brak w rejestrze P ani S\n"))?;
            continue;
        };
        if json {
            zrodlo.pisz_stdout(&format!("{}\n", dumps(&f, false, false, None)))?;
        } else {
            zrodlo.pisz_stdout(&format_odpisu(&f)?)?;
        }
    }
    Ok(())
}

/// `main(argv=None)`: polecenia `odpis` i `biuletyn`; argparse wiernie co do pomocy i kodów.
pub fn main<Z: Lowca>(
    argv: &[String],
    argv0: &str,
    zrodlo: &Z,
    przerwanie: &mut dyn FnMut() -> Result<(), Z::Blad>,
) -> Result<i32, BladMain<Z::Blad>> {
    let prog = system::basename(OsStr::new(argv0))
        .as_os_str()
        .to_string_lossy()
        .into_owned();
    match parsuj(argv, &prog) {
        WynikParsowania::Pomoc(tekst) => {
            zrodlo.pisz_stdout(&tekst).map_err(BladMain::Blad)?;
            Err(BladMain::SystemExit(0))
        }
        WynikParsowania::Blad(tekst) => {
            zrodlo.pisz_stderr(&tekst).map_err(BladMain::Blad)?;
            Err(BladMain::SystemExit(2))
        }
        WynikParsowania::Polecenie(Polecenie::Odpis { krs, json }) => {
            match polecenie_odpis(&krs, json, zrodlo, przerwanie) {
                Ok(()) => Ok(0),
                Err(e) => match zrodlo.blokada(&e) {
                    Some(tekst) => {
                        zrodlo
                            .pisz_stderr(&format!("✗ blokada: {tekst}\n"))
                            .map_err(BladMain::Blad)?;
                        Ok(3)
                    }
                    None => Err(BladMain::Blad(e)),
                },
            }
        }
        WynikParsowania::Polecenie(Polecenie::Biuletyn {
            data,
            nowe,
            pkd,
            woj,
            limit,
            o,
        }) => {
            let wynik = (|| -> Result<(Vec<Value>, Staty), Z::Blad> {
                let pkd_lista = lista(pkd.as_deref(), false, zrodlo)?;
                let woj_lista = lista(woj.as_deref(), true, zrodlo)?;
                let parametry = ParametryBiuletynu {
                    data: &data,
                    nowe,
                    pkd: &pkd_lista,
                    woj: &woj_lista,
                    limit,
                    watki: 4,
                };
                biuletyn_stat(&parametry, zrodlo, przerwanie)
            })();
            let (wyniki, staty) = match wynik {
                Ok(wynik) => wynik,
                Err(e) => match zrodlo.blokada(&e) {
                    Some(tekst) => {
                        zrodlo
                            .pisz_stderr(&format!("✗ blokada: {tekst}\n"))
                            .map_err(BladMain::Blad)?;
                        return Ok(3);
                    }
                    None => return Err(BladMain::Blad(e)),
                },
            };
            zrodlo.zapisz_jsonl(&wyniki, o.as_deref()).map_err(BladMain::Blad)?;
            let podsumowanie = zrodlo.podsumowanie().map_err(BladMain::Blad)?;
            zrodlo
                .pisz_stderr(&format!(
                    "✓ biuletyn {data}: {} podmiotów, sprawdzone {}, sygnałów {} ({podsumowanie})\n",
                    staty.w_biuletynie, staty.sprawdzone, staty.pasuje
                ))
                .map_err(BladMain::Blad)?;
            Ok(0)
        }
    }
}

#[cfg(test)]
mod testy {
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::time::{Duration, Instant};

    use serde_json::json;

    use super::*;

    #[derive(Debug)]
    enum BladTest {
        Rdzen(Blad),
        Blokada(String),
        Przerwane,
    }

    impl From<Blad> for BladTest {
        fn from(blad: Blad) -> Self {
            BladTest::Rdzen(blad)
        }
    }

    struct Atrapa {
        biuletyn: Value,
        odpisy: HashMap<String, Value>,
        woj: HashMap<String, String>,
        typ_emaila: String,
        krotka: String,
        blad_json: Option<String>,
        zapytania: Mutex<Vec<(String, i64)>>,
        typy: Mutex<Vec<String>>,
        wyjscie: Mutex<String>,
        bledy: Mutex<String>,
        zapisane: Mutex<Vec<(Vec<Value>, Option<String>)>>,
        podsumowanie: String,
        opoznienie: Duration,
        aktywne: AtomicUsize,
        max_aktywne: AtomicUsize,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Self {
                biuletyn: json!([]),
                odpisy: HashMap::new(),
                woj: HashMap::new(),
                typ_emaila: "ogolny".to_owned(),
                krotka: "KRÓTKA".to_owned(),
                blad_json: None,
                zapytania: Mutex::new(Vec::new()),
                typy: Mutex::new(Vec::new()),
                wyjscie: Mutex::new(String::new()),
                bledy: Mutex::new(String::new()),
                zapisane: Mutex::new(Vec::new()),
                podsumowanie: "podsumowanie testowe".to_owned(),
                opoznienie: Duration::ZERO,
                aktywne: AtomicUsize::new(0),
                max_aktywne: AtomicUsize::new(0),
            }
        }

        fn z_odpisem(mut self, rejestr: &str, numer: &str, odpis: Value) -> Self {
            self.odpisy
                .insert(format!("{rejestr}:{numer}"), json!({"odpis": odpis}));
            self
        }

        fn z_biuletynem(mut self, numery: Value) -> Self {
            self.biuletyn = numery;
            self
        }
    }

    impl Lowca for Atrapa {
        type Blad = BladTest;

        fn json_z(&self, url: &str, pamiec_h: i64) -> Result<Value, BladTest> {
            let teraz = self.aktywne.fetch_add(1, Ordering::SeqCst) + 1;
            self.max_aktywne.fetch_max(teraz, Ordering::SeqCst);
            self.zapytania.lock().unwrap().push((url.to_owned(), pamiec_h));
            if !self.opoznienie.is_zero() {
                std::thread::sleep(self.opoznienie);
            }
            let wynik = if let Some(tekst) = &self.blad_json {
                Err(BladTest::Blokada(tekst.clone()))
            } else if url.contains("/Biuletyn/") {
                Ok(self.biuletyn.clone())
            } else {
                let numer = url
                    .split("/OdpisAktualny/")
                    .nth(1)
                    .and_then(|r| r.split('?').next())
                    .unwrap_or("");
                let rejestr = url
                    .split("rejestr=")
                    .nth(1)
                    .and_then(|r| r.split('&').next())
                    .unwrap_or("");
                let klucz = format!("{rejestr}:{numer}");
                Ok(self.odpisy.get(&klucz).cloned().unwrap_or(Value::Null))
            };
            self.aktywne.fetch_sub(1, Ordering::SeqCst);
            wynik
        }

        fn typ_emaila(&self, email: &str) -> Result<String, BladTest> {
            self.typy.lock().unwrap().push(email.to_owned());
            Ok(self.typ_emaila.clone())
        }

        fn krotka_nazwa(&self, _nazwa: &Value) -> Result<String, BladTest> {
            Ok(self.krotka.clone())
        }

        fn woj(&self, kod: &str) -> Result<Option<String>, BladTest> {
            Ok(self.woj.get(kod).cloned())
        }

        fn zapisz_jsonl(&self, wiersze: &[Value], plik: Option<&str>) -> Result<(), BladTest> {
            self.zapisane
                .lock()
                .unwrap()
                .push((wiersze.to_vec(), plik.map(str::to_owned)));
            Ok(())
        }

        fn podsumowanie(&self) -> Result<String, BladTest> {
            Ok(self.podsumowanie.clone())
        }

        fn pisz_stdout(&self, tekst: &str) -> Result<(), BladTest> {
            self.wyjscie.lock().unwrap().push_str(tekst);
            Ok(())
        }

        fn pisz_stderr(&self, tekst: &str) -> Result<(), BladTest> {
            self.bledy.lock().unwrap().push_str(tekst);
            Ok(())
        }

        fn blokada(&self, blad: &BladTest) -> Option<String> {
            match blad {
                BladTest::Blokada(tekst) => Some(tekst.clone()),
                _ => None,
            }
        }
    }

    fn odpis_json(numer: &str, data_rejestracji: &str) -> Value {
        json!({
            "naglowekA": {
                "numerKRS": numer,
                "dataRejestracjiWKRS": data_rejestracji,
                "dataOstatniegoWpisu": "29.09.2026"
            },
            "dane": {
                "dzial1": {
                    "danePodmiotu": {
                        "nazwa": format!("FIRMA {numer}"),
                        "formaPrawna": "SPÓŁKA Z OGRANICZONĄ ODPOWIEDZIALNOŚCIĄ",
                        "identyfikatory": {"nip": "5250000251", "regon": "123456"}
                    },
                    "siedzibaIAdres": {
                        "siedziba": {"wojewodztwo": "MAZOWIECKIE", "miejscowosc": "WARSZAWA"},
                        "adres": {
                            "ulica": "UL. PROSTA",
                            "nrDomu": "1",
                            "kodPocztowy": "00-001",
                            "poczta": "WARSZAWA"
                        },
                        "adresPocztyElektronicznej": "BIURO@FIRMA.PL",
                        "adresStronyInternetowej": "HTTPS://FIRMA.PL"
                    },
                    "kapital": {
                        "wysokoscKapitaluZakladowego": {"wartosc": "5000,00", "waluta": "PLN"}
                    }
                },
                "dzial2": {
                    "reprezentacja": {"sklad": [{"funkcjaWOrganie": "PREZES ZARZĄDU"}]}
                },
                "dzial3": {
                    "przedmiotDzialalnosci": {
                        "przedmiotPrzewazajacejDzialalnosci": [{
                            "kodDzial": "62",
                            "kodKlasa": "01",
                            "kodPodklasa": "Z",
                            "opis": "DZIAŁALNOŚĆ PROGRAMISTYCZNA"
                        }],
                        "przedmiotPozostalejDzialalnosci": []
                    }
                }
            }
        })
    }

    fn parametry<'a>(
        data: &'a str,
        nowe: bool,
        pkd: &'a [String],
        woj: &'a [String],
        limit: i64,
        watki: i64,
    ) -> ParametryBiuletynu<'a> {
        ParametryBiuletynu {
            data,
            nowe,
            pkd,
            woj,
            limit,
            watki,
        }
    }

    #[test]
    fn normalizuj_granice_i_kolejnosc() {
        let atrapa = Atrapa::nowa();
        let odpis = json!({"naglowekA": {}, "dane": {}});
        let f = normalizuj(&odpis, "P", &atrapa).unwrap();
        let mapa = f.as_object().unwrap();
        let klucze: Vec<&str> = mapa.keys().map(String::as_str).collect();
        assert_eq!(
            klucze,
            vec![
                "krs",
                "rejestr",
                "nazwa",
                "forma",
                "nip",
                "regon",
                "woj",
                "miejscowosc",
                "adres",
                "pkd",
                "pkd_opis",
                "pkd_inne",
                "data_rejestracji",
                "ostatni_wpis",
                "kapital",
                "email",
                "email_typ",
                "www",
                "zarzad_funkcje"
            ]
        );
        assert_eq!(f["rejestr"], "P");
        assert_eq!(f["adres"], "");
        assert_eq!(f["pkd"], Value::Null);
        assert_eq!(f["pkd_inne"], json!([]));
        assert_eq!(f["email"], Value::Null);
        assert_eq!(f["email_typ"], Value::Null);
        assert!(atrapa.typy.lock().unwrap().is_empty());

        let odpis = json!({
            "naglowekA": {
                "numerKRS": "0000000101",
                "dataRejestracjiWKRS": "29.09",
                "dataOstatniegoWpisu": "29.09.2026"
            },
            "dane": {
                "dzial1": {
                    "danePodmiotu": {"nazwa": "FIRMA", "formaPrawna": "SPÓŁKA", "identyfikatory": {}},
                    "siedzibaIAdres": {
                        "siedziba": {"wojewodztwo": "MAZOWIECKIE"},
                        "adres": {"ulica": "UL. PROSTA", "nrDomu": ""},
                        "adresPocztyElektronicznej": "  BIURO@X.PL ",
                        "adresStronyInternetowej": "   "
                    },
                    "kapital": {
                        "wysokoscKapitaluZakladowego": {"wartosc": "100"}
                    }
                },
                "dzial2": {
                    "reprezentacja": {
                        "sklad": [
                            {"funkcjaWOrganie": ""},
                            {"funkcjaWOrganie": "CZŁONEK ZARZĄDU"}
                        ]
                    }
                },
                "dzial3": {
                    "przedmiotDzialalnosci": {
                        "przedmiotPrzewazajacejDzialalnosci": [{"kodDzial": "62"}],
                        "przedmiotPozostalejDzialalnosci": [{"kodKlasa": "01", "kodPodklasa": "Z"}]
                    }
                }
            }
        });
        let f = normalizuj(&odpis, "S", &atrapa).unwrap();
        assert_eq!(f["data_rejestracji"], "29.09");
        assert_eq!(f["ostatni_wpis"], "2026-09-29");
        assert_eq!(f["adres"], "UL. PROSTA");
        assert_eq!(f["email"], "biuro@x.pl");
        assert_eq!(f["email_typ"], "ogolny");
        assert_eq!(f["www"], Value::Null);
        assert_eq!(f["kapital"], "100 None");
        assert_eq!(f["pkd"], "62");
        assert_eq!(f["pkd_inne"], json!(["01.Z"]));
        assert_eq!(f["zarzad_funkcje"], json!(["CZŁONEK ZARZĄDU"]));
        {
            let typy = atrapa.typy.lock().unwrap();
            assert_eq!(typy.len(), 1);
            assert_eq!(typy[0], "biuro@x.pl");
        }

        let brak = normalizuj(&json!({"naglowekA": {}}), "P", &atrapa).unwrap_err();
        match brak {
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                tekst,
            }) => assert_eq!(tekst, "dane"),
            inne => panic!("oczekiwano BrakKlucza, jest {inne:?}"),
        }
    }

    #[test]
    fn url_odpisu_i_int_granice() {
        assert_eq!(
            url_odpisu_wartosc(&json!("19193"), &json!("P")).unwrap(),
            "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000019193?rejestr=P&format=json"
        );
        assert_eq!(
            url_odpisu_wartosc(&json!(0), &json!("S")).unwrap(),
            "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000000000?rejestr=S&format=json"
        );
        assert_eq!(
            url_odpisu_wartosc(&json!(" 1_000 "), &json!("P")).unwrap(),
            "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/0000001000?rejestr=P&format=json"
        );
        assert_eq!(
            url_odpisu_wartosc(&json!(-5), &json!("P")).unwrap(),
            "https://api-krs.ms.gov.pl/api/krs/OdpisAktualny/-000000005?rejestr=P&format=json"
        );
        let zly = url_odpisu_wartosc(&json!("abc"), &json!("P")).unwrap_err();
        match zly {
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst,
            } => assert_eq!(tekst, "invalid literal for int() with base 10: 'abc'"),
            inne => panic!("oczekiwano ZlaWartosc, jest {inne:?}"),
        }
        let zly_typ = url_odpisu_wartosc(&Value::Null, &json!("P")).unwrap_err();
        assert!(matches!(
            &zly_typ,
            Blad::Komunikat {
                rodzaj: Rodzaj::ZlyTyp,
                tekst
            } if tekst.contains("not 'NoneType'")
        ));
        let atrapa = Atrapa::nowa();
        let brak = sygnal(&json!({"data_rejestracji": "2026-09-29"}), "2026-09-29", &atrapa).unwrap_err();
        assert!(matches!(
            &brak,
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakKlucza,
                tekst
            }) if tekst == "krs"
        ));
    }

    #[test]
    fn pasuje_granice() {
        let f = json!({
            "pkd": "96.21.Z",
            "pkd_inne": ["47.91.Z"],
            "woj": "mazowieckie"
        });
        assert!(pasuje(&f, &["479".to_owned()], &[]).unwrap());
        assert!(!pasuje(&f, &["62".to_owned()], &[]).unwrap());
        assert!(pasuje(&f, &[], &["MAZOWIECKIE".to_owned()]).unwrap());
        assert!(!pasuje(&f, &[], &["ŚLĄSKIE".to_owned()]).unwrap());
        assert!(!pasuje(&f, &["62".to_owned()], &["MAZOWIECKIE".to_owned()]).unwrap());
        assert!(pasuje(&json!({"nazwa": "X"}), &[], &[]).unwrap());
        assert!(!pasuje(&json!({"nazwa": "X"}), &["62".to_owned()], &[]).unwrap());
        assert!(pasuje(&json!({"nazwa": "X"}), &[".".to_owned()], &[]).unwrap());
        let zly = pasuje(&json!({"pkd": 12}), &["1".to_owned()], &[]).unwrap_err();
        assert!(matches!(
            &zly,
            Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                tekst
            } if tekst.contains("has no attribute 'replace'")
        ));
    }

    #[test]
    fn biuletyn_nowe_konczy_po_serii_starszych_i_porzadkuje() {
        let mut atrapa = Atrapa::nowa().z_biuletynem(json!([]));
        let mut numery: Vec<String> = (1..=50).map(|n| n.to_string()).collect();
        numery.reverse();
        numery.push("50".to_owned());
        atrapa.biuletyn = json!(numery);
        for numer in 1..=50 {
            let krs = format!("{numer:010}");
            let data = if numer >= 49 { "29.09.2026" } else { "01.01.2020" };
            atrapa = atrapa.z_odpisem("P", &krs, odpis_json(&krs, data));
        }
        let puste: [String; 0] = [];
        let p = parametry("2026-09-29", true, &puste, &puste, 100, 4);
        let (wyniki, staty) = biuletyn_stat(&p, &atrapa, &mut || Ok(())).unwrap();
        assert_eq!(staty.w_biuletynie, 50);
        assert_eq!(staty.sprawdzone, 48);
        assert_eq!(staty.pasuje, 2);
        assert_eq!(wyniki.len(), 2);
        assert_eq!(wyniki[0]["typ"], "krs-nowa-firma");
        assert_eq!(wyniki[0]["firma"]["krs"], "0000000050");
        assert_eq!(wyniki[1]["firma"]["krs"], "0000000049");
        assert!(wyniki[0]["opis"].as_str().unwrap().contains("KRÓTKA"));
        assert!(
            wyniki[0]["opis"]
                .as_str()
                .unwrap()
                .contains("działalność programistyczna")
        );
        assert_eq!(wyniki[0]["kontakty"][0]["rodzaj"], "ogolny");
        let pierwsze_zapytanie = atrapa.zapytania.lock().unwrap()[0].0.clone();
        assert!(pierwsze_zapytanie.ends_with("/Krs/Biuletyn/2026-09-29"));
        let pierwsze_odpisy: Vec<String> = atrapa
            .zapytania
            .lock()
            .unwrap()
            .iter()
            .filter(|(url, _)| url.contains("/OdpisAktualny/"))
            .take(16)
            .map(|(url, _)| url.as_str().to_owned())
            .collect();
        assert!(pierwsze_odpisy.iter().any(|u| u.contains("/0000000050?")));
        assert!(pierwsze_odpisy.iter().any(|u| u.contains("/0000000049?")));
        assert!(!pierwsze_odpisy.iter().any(|u| u.contains("/0000000034?")));

        let pkd = ["62".to_owned()];
        let woj = ["MAZOWIECKIE".to_owned()];
        let p = parametry("2026-09-29", false, &pkd, &woj, 5, 4);
        let (wyniki, staty) = biuletyn_stat(&p, &atrapa, &mut || Ok(())).unwrap();
        assert_eq!(staty.sprawdzone, 5);
        assert_eq!(staty.pasuje, 5);
        let numery_wynikow: Vec<&str> = wyniki.iter().map(|w| w["firma"]["krs"].as_str().unwrap()).collect();
        assert_eq!(
            numery_wynikow,
            vec!["0000000050", "0000000049", "0000000048", "0000000047", "0000000046"]
        );
        let p = parametry("2026-09-29", false, &puste, &puste, 0, 0);
        let blad = biuletyn_stat(&p, &atrapa, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst
            }) if tekst == "max_workers must be greater than 0"
        ));
        let p = parametry("2026-09-29", true, &puste, &puste, 1, 0);
        let blad = biuletyn_stat(&p, &atrapa, &mut || Ok(())).unwrap_err();
        assert!(matches!(
            &blad,
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::ZlaWartosc,
                tekst
            }) if tekst == "range() arg 3 must not be zero"
        ));
    }

    #[test]
    fn biuletyn_bledy_i_brak_w_rejestrze() {
        let atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        let wynik = odpis_wartosc(&json!("101"), &atrapa).unwrap();
        assert!(wynik.is_none());
        let zapytania: Vec<String> = atrapa
            .zapytania
            .lock()
            .unwrap()
            .iter()
            .map(|(url, _)| url.as_str().to_owned())
            .collect();
        assert_eq!(zapytania.len(), 2);
        assert!(zapytania[0].contains("rejestr=P"));
        assert!(zapytania[1].contains("rejestr=S"));
        assert_eq!(atrapa.zapytania.lock().unwrap()[0].1, 20);

        let mut atrapa_s = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa_s = atrapa_s.z_odpisem("S", "0000000101", odpis_json("0000000101", "29.09.2026"));
        let f = odpis_wartosc(&json!("101"), &atrapa_s).unwrap().unwrap();
        assert_eq!(f["rejestr"], "S");

        let mut atrapa_blad = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa_blad.blad_json = Some("host odmówił (403)".to_owned());
        let puste: [String; 0] = [];
        let p = parametry("2026-09-29", false, &puste, &puste, 10, 4);
        let blad = biuletyn_stat(&p, &atrapa_blad, &mut || Ok(())).unwrap_err();
        assert!(matches!(&blad, BladTest::Blokada(tekst) if tekst == "host odmówił (403)"));

        let atrapa_lista = Atrapa::nowa();
        assert_eq!(
            lista(Some(" 62 , ,63.1 "), false, &atrapa_lista).unwrap(),
            vec!["62".to_owned(), "63.1".to_owned()]
        );
        assert_eq!(
            lista_wartosc(&json!(0), false, &atrapa_lista).unwrap(),
            Vec::<String>::new()
        );
        let mut z_woj = Atrapa::nowa();
        z_woj.woj.insert("PL14".to_owned(), "MAZOWIECKIE".to_owned());
        assert_eq!(
            lista(Some("pl14, mazowieckie"), true, &z_woj).unwrap(),
            vec!["MAZOWIECKIE".to_owned(), "MAZOWIECKIE".to_owned()]
        );
        let blad = lista_wartosc(&json!(5), false, &atrapa_lista).unwrap_err();
        assert!(matches!(
            &blad,
            BladTest::Rdzen(Blad::Komunikat {
                rodzaj: Rodzaj::BrakAtrybutu,
                tekst
            }) if tekst.contains("has no attribute 'split'")
        ));
    }

    #[test]
    fn biuletyn_przerwanie_podczas_czekania() {
        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["1", "2"]));
        atrapa.opoznienie = Duration::from_millis(250);
        let licznik = AtomicUsize::new(0);
        let start = Instant::now();
        let puste: [String; 0] = [];
        let p = parametry("2026-09-29", false, &puste, &puste, 10, 2);
        let wynik = biuletyn_stat(&p, &atrapa, &mut || {
            let n = licznik.fetch_add(1, Ordering::SeqCst);
            if n < 2 { Ok(()) } else { Err(BladTest::Przerwane) }
        });
        assert!(matches!(wynik, Err(BladTest::Przerwane)));
        assert!(licznik.load(Ordering::SeqCst) >= 3);
        assert!(start.elapsed() >= Duration::from_millis(100));
        assert!(!atrapa.zapytania.lock().unwrap().is_empty());
    }

    #[test]
    fn rownoleglosc_ogranicza_watki_i_zachowuje_kolejnosc() {
        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["1", "2", "3", "4", "5", "6", "7", "8"]));
        atrapa.opoznienie = Duration::from_millis(20);
        for numer in 1..=8 {
            let krs = format!("{numer:010}");
            atrapa = atrapa.z_odpisem("P", &krs, odpis_json(&krs, "29.09.2026"));
        }
        let puste: [String; 0] = [];
        let p = parametry("2026-09-29", false, &puste, &puste, 10, 2);
        let (wyniki, staty) = biuletyn_stat(&p, &atrapa, &mut || Ok(())).unwrap();
        assert_eq!(staty.sprawdzone, 8);
        assert!(atrapa.max_aktywne.load(Ordering::SeqCst) <= 2);
        let numery: Vec<&str> = wyniki.iter().map(|w| w["firma"]["krs"].as_str().unwrap()).collect();
        assert_eq!(
            numery,
            vec![
                "0000000008",
                "0000000007",
                "0000000006",
                "0000000005",
                "0000000004",
                "0000000003",
                "0000000002",
                "0000000001"
            ]
        );
    }

    #[test]
    fn main_pomoc_bledy_i_wyjscia() {
        let atrapa = Atrapa::nowa();
        let wynik = main(&["--help".to_owned()], "jarvo skrypt krs", &atrapa, &mut || Ok(()));
        assert!(matches!(wynik, Err(BladMain::SystemExit(0))));
        let wyjscie = atrapa.wyjscie.lock().unwrap().clone();
        assert!(
            wyjscie.starts_with(
                "usage: jarvo skrypt krs [-h] {odpis,biuletyn} ...\n\nKRS (API Ministerstwa Sprawiedliwości"
            )
        );
        assert!(wyjscie.contains("  -h, --help        show this help message and exit\n"));
        assert!(atrapa.bledy.lock().unwrap().is_empty());

        let atrapa = Atrapa::nowa();
        let wynik = main(
            &["odpis".to_owned(), "--help".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladMain::SystemExit(0))));
        assert_eq!(
            *atrapa.wyjscie.lock().unwrap(),
            "usage: jarvo skrypt krs odpis [-h] [--json] krs [krs ...]\n\npositional arguments:\n  krs\n\noptions:\n  -h, --help  show this help message and exit\n  --json\n"
        );

        let atrapa = Atrapa::nowa();
        let wynik = main(
            &["biuletyn".to_owned(), "--help".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladMain::SystemExit(0))));
        assert_eq!(
            *atrapa.wyjscie.lock().unwrap(),
            "usage: jarvo skrypt krs biuletyn [-h] [--nowe] [--pkd PKD] [--woj WOJ]\n                                 [--limit LIMIT] [-o O]\n                                 data\n\npositional arguments:\n  data           RRRR-MM-DD\n\noptions:\n  -h, --help     show this help message and exit\n  --nowe         tylko firmy zarejestrowane tego dnia\n  --pkd PKD      prefiksy PKD po przecinku, np. 62,63.1,47.91\n  --woj WOJ      województwa (nazwa albo kod PL14) po przecinku\n  --limit LIMIT  najwięcej sprawdzonych odpisów (każdy = 1 zapytanie)\n  -o O           dopisz sygnały do pliku JSONL (domyślnie wypisz)\n"
        );

        let atrapa = Atrapa::nowa();
        let wynik = main(&[], "jarvo skrypt krs", &atrapa, &mut || Ok(()));
        assert!(matches!(wynik, Err(BladMain::SystemExit(2))));
        assert_eq!(
            *atrapa.bledy.lock().unwrap(),
            "usage: jarvo skrypt krs [-h] {odpis,biuletyn} ...\njarvo skrypt krs: error: the following arguments are required: cmd\n"
        );

        let atrapa = Atrapa::nowa();
        let wynik = main(&["zle".to_owned()], "jarvo skrypt krs", &atrapa, &mut || Ok(()));
        assert!(matches!(wynik, Err(BladMain::SystemExit(2))));
        assert_eq!(
            *atrapa.bledy.lock().unwrap(),
            "usage: jarvo skrypt krs [-h] {odpis,biuletyn} ...\njarvo skrypt krs: error: argument cmd: invalid choice: 'zle' (choose from 'odpis', 'biuletyn')\n"
        );

        let atrapa = Atrapa::nowa();
        let wynik = main(
            &[
                "biuletyn".to_owned(),
                "2026-09-29".to_owned(),
                "--limit".to_owned(),
                "x".to_owned(),
            ],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladMain::SystemExit(2))));
        assert!(
            atrapa
                .bledy
                .lock()
                .unwrap()
                .contains("argument --limit: invalid int value: 'x'")
        );

        let atrapa = Atrapa::nowa();
        let wynik = main(
            &["odpis".to_owned(), "1".to_owned(), "--zle".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladMain::SystemExit(2))));
        assert_eq!(
            *atrapa.bledy.lock().unwrap(),
            "usage: jarvo skrypt krs [-h] {odpis,biuletyn} ...\njarvo skrypt krs: error: unrecognized arguments: --zle\n"
        );
    }

    #[test]
    fn main_odpis_biuletyn_i_blokada() {
        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa = atrapa.z_odpisem("P", "0000000101", odpis_json("0000000101", "29.09.2026"));
        let wynik = main(
            &["odpis".to_owned(), "101".to_owned(), "--json".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 0);
        let wyjscie = atrapa.wyjscie.lock().unwrap().clone();
        assert!(wyjscie.starts_with("{\"krs\": \"0000000101\", \"rejestr\": \"P\", \"nazwa\": \"FIRMA 0000000101\""));
        assert!(wyjscie.ends_with("\n"));

        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa = atrapa.z_odpisem("P", "0000000101", odpis_json("0000000101", "29.09.2026"));
        let wynik = main(
            &["odpis".to_owned(), "101".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 0);
        let wyjscie = atrapa.wyjscie.lock().unwrap().clone();
        assert!(wyjscie.contains(
            "0000000101 FIRMA 0000000101 · NIP 5250000251 · MAZOWIECKIE, WARSZAWA · PKD 62.01.Z DZIAŁALNOŚĆ PROGRAMISTYCZNA"
        ));
        assert!(wyjscie.contains("e-mail biuro@firma.pl (ogolny) · www https://firma.pl\n"));

        let atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        let wynik = main(
            &["odpis".to_owned(), "999".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 0);
        assert_eq!(*atrapa.bledy.lock().unwrap(), "✗ 999: brak w rejestrze P ani S\n");

        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa = atrapa.z_odpisem("P", "0000000101", odpis_json("0000000101", "29.09.2026"));
        let wynik = main(
            &[
                "biuletyn".to_owned(),
                "2026-09-29".to_owned(),
                "--limit".to_owned(),
                "1".to_owned(),
            ],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 0);
        let zapisane = atrapa.zapisane.lock().unwrap();
        assert_eq!(zapisane.len(), 1);
        assert_eq!(zapisane[0].0.len(), 1);
        assert_eq!(zapisane[0].1, None);
        assert_eq!(
            *atrapa.bledy.lock().unwrap(),
            "✓ biuletyn 2026-09-29: 1 podmiotów, sprawdzone 1, sygnałów 1 (podsumowanie testowe)\n"
        );

        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa = atrapa.z_odpisem("P", "0000000101", odpis_json("0000000101", "29.09.2026"));
        let wynik = main(
            &[
                "biuletyn".to_owned(),
                "2026-09-29".to_owned(),
                "--limit".to_owned(),
                "1".to_owned(),
                "-o".to_owned(),
                "sygnaly.jsonl".to_owned(),
            ],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 0);
        assert_eq!(atrapa.zapisane.lock().unwrap()[0].1.as_deref(), Some("sygnaly.jsonl"));

        let mut atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        atrapa.blad_json = Some("host odmówił (403)".to_owned());
        let wynik = main(
            &["biuletyn".to_owned(), "2026-09-29".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert_eq!(wynik.unwrap(), 3);
        assert_eq!(*atrapa.bledy.lock().unwrap(), "✗ blokada: host odmówił (403)\n");
        assert!(atrapa.zapisane.lock().unwrap().is_empty());

        let atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        let wynik = main(
            &["odpis".to_owned(), "abc".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Ok(()),
        );
        assert!(matches!(wynik, Err(BladMain::Blad(BladTest::Rdzen(_)))));

        let atrapa = Atrapa::nowa().z_biuletynem(json!(["101"]));
        let wynik = main(
            &["odpis".to_owned(), "101".to_owned()],
            "jarvo skrypt krs",
            &atrapa,
            &mut || Err(BladTest::Przerwane),
        );
        assert!(matches!(wynik, Err(BladMain::Blad(BladTest::Przerwane))));
    }
}
