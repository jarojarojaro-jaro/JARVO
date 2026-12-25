//! `jarvo local-ai on|off|status`: własne modele właściciela (serwer zgodny z OpenAI, np. llama-swap na karcie GPU)
//! jako dostawca „Local AI” w wyborze modelu Jarva i agentów (panel).
//!
//! Ustawienie leży w `<stan>/local-ai.json` ({wlaczony, nazwa, adres}); `jarvo update` je zachowuje, bo
//! `flota.ustawienia_profili` dokłada `klucze(u)` do kluczy wszystkich profili. `on` od razu ustawia wpis
//! `providers.local-ai` w zainstalowanych profilach (telefon.ustaw_w_profilach) i restartuje bramę, gdy wolno
//! (telefon.restart_gdy_wolno). Lista modeli i ich okna kontekstu przychodzą z `<adres>/models`; gdy serwer jest
//! wyłączony, wpis zostaje bez modeli i lista jest pusta, bez błędu.
//!
//! Zależności z Pythona (urllib, telefon, lekki_profil, lokalny_instalator i wywołania innych funkcji modułu, żeby
//! monkeypatch w testach działał) idą przez interfejs zwrotny `Interfejs`; wiązanie `jarvo-py` woła prawdziwe
//! moduły sąsiadów. Logika bez Pythona.

use jarvo_fundament::wspolne::{element, pobierz, tekst_lub};
use std::fs;
use std::io;
use std::path::Path;

use serde_json::{Map, Value};

use jarvo_fundament::blad::{Blad, Rodzaj};
use jarvo_fundament::json::{dumps, prawdziwa, tekst_pythona, typ_pythona, wczytaj_json};
use jarvo_fundament::przenosne;
use jarvo_fundament::sciezka::{rodzic_pathlib, zlacz};
use jarvo_fundament::sciezki::Uklad;
use jarvo_fundament::system;

use crate::ekran::Jezyk;

/// Plik ustawienia w `<stan>`.
pub const PLIK: &str = "local-ai.json";
/// Identyfikator dostawcy (część id modelu: local-ai/qwen3.8-27b).
pub const KLUCZ: &str = "local-ai";
/// Domyślna nazwa dostawcy w wyborze modelu.
pub const NAZWA: &str = "Local AI";
/// Domyślny adres API (tunel xtx-tunel.service do llama-swap na jaroserverai).
pub const ADRES: &str = "http://127.0.0.1:18080/v1";
/// Domyślny czas połączenia z `<adres>/models` w sekundach.
pub const CZAS_S: f64 = 3.0;
/// Opcjonalny klucz serwera (panel): w .env, rozdany profilom jak inne klucze API.
pub const KLUCZ_ENV: &str = "LOCAL_AI_API_KEY";

/// Argument listy modeli przy wywołaniu funkcji modułu: pominięty (`wpis(d)`) albo podany, także jako `None`.
#[derive(Debug, Clone, Copy)]
pub enum ListaArg<'a> {
    /// Wywołanie bez argumentu `lista` (domyślne `None` w Pythonie).
    Domyslna,
    /// Wywołanie z jawnym argumentem `lista` (może być `Value::Null`).
    Wartosc(&'a Value),
}

/// Dlaczego `<adres>/models` nie dał listy modeli.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrakModeli {
    /// Serwer nie odpowiada.
    Cisza,
    /// Serwer nie wpuszcza bez klucza albo odrzucił klucz (401, 403).
    Klucz,
}

/// Wynik wywołania planu albo instalacji lokalnej: słownik planu albo złapany `BladInstalacjiLokalnej`.
#[derive(Debug, Clone)]
pub enum PlanWynik {
    /// Słownik zwrócony przez `lokalny_instalator`.
    Plan(Value),
    /// Komunikat `BladInstalacjiLokalnej.komunikat`.
    BladInstalacji(String),
}

/// Wywołania zależne od Pythona: transport HTTP, sąsiedzi z umowy i funkcje tego modułu wołane przez nazwę
/// (żeby monkeypatch w testach działał jak w oryginalnym module).
pub trait Interfejs {
    /// Język komunikatów.
    fn jezyk(&self) -> Jezyk {
        Jezyk::procesu()
    }
    /// Błąd wywołania (w wiązaniu wyjątek Pythona, w testach `Blad`).
    type Blad: From<Blad>;
    /// Wynik `telefon.restart_bramy_gdy_wolno` (w Pythonie krotka, w testach dowolny typ).
    type Restart;

    /// HTTP GET `<url>` z nagłówkiem Bearer, gdy `klucz` niepusty.
    fn pobierz_http(&mut self, url: &str, czas: f64, klucz: &str) -> Result<Result<Vec<u8>, BrakModeli>, Self::Blad>;
    /// `modele(adres)` z modułu, z zapisanym kluczem serwera, gdy `adres` to podłączony serwer.
    fn wywolaj_modele(&mut self, adres: &str) -> Result<Result<Value, BrakModeli>, Self::Blad>;
    /// `ustawienie(u)` z modułu.
    fn wywolaj_ustawienie(&mut self, u: &Uklad) -> Result<Value, Self::Blad>;
    /// `wpis(d, lista)` z modułu.
    fn wywolaj_wpis(&mut self, d: &Value, lista: ListaArg<'_>) -> Result<Value, Self::Blad>;
    /// `model_zapasowy(u, d, lista)` z modułu.
    fn wywolaj_model_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<String, Self::Blad>;
    /// `zapasowy(u, d, lista)` z modułu.
    fn wywolaj_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<Value, Self::Blad>;
    /// `_zapisz(u, d, lista[, domyslny=...])` z modułu.
    fn wywolaj_zapisz(
        &mut self,
        u: &Uklad,
        d: &Value,
        lista: &Value,
        domyslny: Option<bool>,
    ) -> Result<Value, Self::Blad>;
    /// `_zapisz_i_ustaw(u, d, co, lista)` z modułu.
    fn wywolaj_zapisz_i_ustaw(
        &mut self,
        u: &Uklad,
        d: &Value,
        co: &str,
        lista: ListaArg<'_>,
    ) -> Result<i64, Self::Blad>;
    /// `telefon.ustaw_w_profilach(u, klucze)`.
    fn wywolaj_ustaw_w_profilach(&mut self, u: &Uklad, klucze: &Value) -> Result<Vec<String>, Self::Blad>;
    /// `telefon.restart_bramy_gdy_wolno(u)`.
    fn wywolaj_restart_bramy_gdy_wolno(&mut self, u: &Uklad) -> Result<Self::Restart, Self::Blad>;
    /// `telefon.restart_gdy_wolno(u, co)`.
    fn wywolaj_restart_gdy_wolno(&mut self, u: &Uklad, co: &str) -> Result<i64, Self::Blad>;
    /// `lekki_profil.PROFIL`.
    fn wywolaj_profil_lekkiego(&mut self) -> Result<String, Self::Blad>;
    /// `lekki_profil.zapewnij(u, d_local_ai=d, lista=lista)`.
    fn wywolaj_lekki_zapewnij(&mut self, u: &Uklad, d: &Value, lista: &Value) -> Result<Value, Self::Blad>;
    /// `print(tekst)`.
    fn pisz(&mut self, tekst: &str) -> Result<(), Self::Blad>;
    /// `lokalny_instalator.plan_hf(app, hf, u=u)`.
    fn plan_hf(&mut self, app: &Path, hf: &str, u: &Uklad) -> Result<PlanWynik, Self::Blad>;
    /// `lokalny_instalator.plan_instalacji(app, model_id=model_id, u=u)`.
    fn plan_instalacji(&mut self, app: &Path, model_id: &str, u: &Uklad) -> Result<PlanWynik, Self::Blad>;
    /// `lokalny_instalator.zainstaluj(u, app, model_id=..., hf=..., domyslny=..., pasek=True)`.
    fn zainstaluj_lokalny(
        &mut self,
        u: &Uklad,
        app: &Path,
        model_id: &str,
        hf: &str,
        domyslny: bool,
    ) -> Result<PlanWynik, Self::Blad>;
    /// `lokalny_instalator._format_rozmiar(bajty)[0]`.
    fn format_rozmiar(&mut self, bajty: i64) -> Result<String, Self::Blad>;
    /// `a.nazwa or None` (None, gdy wartość fałszywa).
    fn a_nazwa(&mut self) -> Result<Option<String>, Self::Blad>;
    /// `a.adres or None` (None, gdy wartość fałszywa).
    fn a_adres(&mut self) -> Result<Option<String>, Self::Blad>;
    /// `(getattr(a, "hf", "") or "").strip()`.
    fn a_hf(&mut self) -> Result<String, Self::Blad>;
    /// `a.model or ""`.
    fn a_model(&mut self) -> Result<String, Self::Blad>;
    /// `bool(a.plan)`.
    fn a_plan(&mut self) -> Result<bool, Self::Blad>;
    /// `bool(a.domyslny)`.
    fn a_domyslny(&mut self) -> Result<bool, Self::Blad>;
}

fn prawda_opcjonalna(v: Option<&Value>) -> bool {
    v.is_some_and(prawdziwa)
}

/// `next(iter(v))` dla iterowalnego z JSON; `None` dla pustego.
fn pierwszy_element(v: &Value) -> Result<Option<Value>, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.keys().next().cloned().map(Value::String)),
        Value::Array(lista) => Ok(lista.first().cloned()),
        Value::String(napis) => Ok(napis.chars().next().map(|z| Value::String(z.to_string()))),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// `len(v)` z Pythona dla wartości JSON.
fn dlugosc(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Object(mapa) => Ok(mapa.len() as i64),
        Value::Array(lista) => Ok(lista.len() as i64),
        Value::String(napis) => Ok(napis.chars().count() as i64),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("object of type '{}' has no len()", typ_pythona(inne)),
        )),
    }
}

/// `int(v)` z Pythona dla wartości JSON.
fn int_python(v: &Value) -> Result<i64, Blad> {
    match v {
        Value::Bool(b) => Ok(i64::from(*b)),
        Value::Number(n) => {
            if let Some(i) = n.as_i64() {
                Ok(i)
            } else if let Some(u) = n.as_u64() {
                i64::try_from(u).map_err(|_| Blad::komunikat(Rodzaj::ZlaWartosc, "int too large".to_owned()))
            } else if let Some(f) = n.as_f64() {
                Ok(f.trunc() as i64)
            } else {
                Err(Blad::komunikat(Rodzaj::ZlaWartosc, "cannot convert to int"))
            }
        }
        Value::String(s) => s.trim().parse::<i64>().map_err(|_| {
            Blad::komunikat(
                Rodzaj::ZlaWartosc,
                format!("invalid literal for int() with base 10: {}", system::repr_napisu(s)),
            )
        }),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!(
                "int() argument must be a string, a bytes-like object or a real number, not '{}'",
                typ_pythona(inne)
            ),
        )),
    }
}

/// Liczba z wartości JSON (także logiczna jak `int` w Pythonie).
fn liczba(v: &Value) -> Result<f64, Blad> {
    match v {
        Value::Bool(b) => Ok(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n
            .as_f64()
            .ok_or_else(|| Blad::komunikat(Rodzaj::ZlaWartosc, "liczba poza zakresem")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("expected number, not '{}'", typ_pythona(inne)),
        )),
    }
}

fn liczba_opcjonalna(v: &Value) -> Option<f64> {
    match v {
        Value::Bool(b) => Some(if *b { 1.0 } else { 0.0 }),
        Value::Number(n) => n.as_f64(),
        _ => None,
    }
}

/// `a == b` z Pythona dla wartości JSON (liczby i logiczne porównywane liczbowo).
fn rowne(a: &Value, b: &Value) -> bool {
    if a == b {
        return true;
    }
    match (liczba_opcjonalna(a), liczba_opcjonalna(b)) {
        (Some(x), Some(y)) => x == y,
        _ => false,
    }
}

/// `' '.join(v)` dla listy napisów.
fn join_spacja(v: &Value) -> Result<String, Blad> {
    match v {
        Value::Array(lista) => {
            let mut czesci = Vec::with_capacity(lista.len());
            for (i, element) in lista.iter().enumerate() {
                match element {
                    Value::String(s) => czesci.push(s.as_str()),
                    inne => {
                        return Err(Blad::komunikat(
                            Rodzaj::ZlyTyp,
                            format!("sequence item {i}: expected str instance, {} found", typ_pythona(inne)),
                        ));
                    }
                }
            }
            Ok(czesci.join(" "))
        }
        Value::String(s) => Ok(s.chars().map(|z| z.to_string()).collect::<Vec<_>>().join(" ")),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("can only join an iterable, not '{}'", typ_pythona(inne)),
        )),
    }
}

/// Elementy iterowalnej wartości JSON (lista, klucze słownika, znaki napisu).
fn elementy_iterowalne(v: &Value) -> Result<Vec<Value>, Blad> {
    match v {
        Value::Array(lista) => Ok(lista.clone()),
        Value::Object(mapa) => Ok(mapa.keys().cloned().map(Value::String).collect()),
        Value::String(s) => Ok(s.chars().map(|z| Value::String(z.to_string())).collect()),
        inne => Err(Blad::komunikat(
            Rodzaj::ZlyTyp,
            format!("'{}' object is not iterable", typ_pythona(inne)),
        )),
    }
}

/// `f"{x:.0f}"` z Pythona: zaokrąglenie do parzystej na połówkach.
fn format_float0(x: f64) -> String {
    if x.is_nan() {
        "nan".to_owned()
    } else if x.is_infinite() {
        if x.is_sign_negative() {
            "-inf".to_owned()
        } else {
            "inf".to_owned()
        }
    } else {
        format!("{:.0}", x.round_ties_even())
    }
}

/// `Path(p).mkdir(parents=True, exist_ok=True)` z Pythona: błąd nosi ścieżkę tego katalogu, którego
/// utworzenie się nie udało (np. wiszącego dowiązania pośredniego), a nie zawsze `<stan>`.
fn mkdir_python(p: &Path, rodzice: bool) -> Result<(), Blad> {
    match fs::create_dir(p) {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            if !rodzice {
                return Err(Blad::systemu(e, p));
            }
            let wyzej = rodzic_pathlib(p);
            if wyzej == p {
                return Err(Blad::systemu(e, p));
            }
            mkdir_python(&wyzej, true)?;
            mkdir_python(p, false)
        }
        Err(e) => {
            if p.is_dir() {
                Ok(())
            } else {
                Err(Blad::systemu(e, p))
            }
        }
    }
}

/// Ustawienie z `<stan>/local-ai.json`; brak pliku albo inna wartość niż słownik = `{}`.
pub fn ustawienie(u: &Uklad) -> Value {
    wczytaj_json(&zlacz(&u.stan, PLIK))
}

/// Flota przeszła do dostawcy w chmurze: Local AI zostaje podłączone, ale nie jest już domyślnym mózgiem. Bez tego
/// `klucze` przy najbliższej aktualizacji floty wpisują model lokalny z powrotem wszystkim agentom.
pub fn zdejmij_domyslny(u: &Uklad) -> Result<(), Blad> {
    let mut d = ustawienie(u);
    if !prawda_opcjonalna(pobierz(&d, "domyslny")?) {
        return Ok(());
    }
    d["domyslny"] = Value::Bool(false);
    let tekst = format!("{}\n", dumps(&d, false, false, Some(2)));
    przenosne::zapisz_atomowo(&zlacz(&u.stan, PLIK), tekst.as_bytes(), None, 20)
}

/// Czy zapisany klucz serwera jest dla `adres`: klucz idzie tylko do serwera, do którego właściciel go podał.
pub fn klucz_dla_adresu(ustawienie: &Value, adres: &str) -> bool {
    let pole = |k: &str| ustawienie.get(k).filter(|v| prawdziwa(v));
    pole("z_kluczem").is_some()
        && pole("adres").is_some_and(|a| tekst_pythona(a).trim().trim_end_matches('/') == adres.trim_end_matches('/'))
}

/// `{id: {"context_length": n}}` z `<adres>/models`; odpowiedź, która nie jest listą modeli = `{}`.
pub fn modele<I: Interfejs>(
    adres: &str,
    czas: f64,
    klucz: &str,
    i: &mut I,
) -> Result<Result<Value, BrakModeli>, I::Blad> {
    let url = format!("{}/models", adres.trim_end_matches('/'));
    match i.pobierz_http(&url, czas, klucz)? {
        Ok(bajty) => lista_modeli(bajty).map(Ok).map_err(Into::into),
        Err(brak) => Ok(Err(brak)),
    }
}

fn lista_modeli(bajty: Vec<u8>) -> Result<Value, Blad> {
    let tekst = match String::from_utf8(bajty) {
        Ok(tekst) => tekst,
        Err(_) => return Ok(Value::Object(Map::new())),
    };
    let dane: Value = match jarvo_fundament::json::loads(&tekst) {
        Ok(dane) => dane,
        Err(_) => return Ok(Value::Object(Map::new())),
    };
    let mapa = match &dane {
        Value::Object(mapa) => mapa,
        _ => return Ok(Value::Object(Map::new())),
    };
    let puste: Vec<Value> = Vec::new();
    let lista: &[Value] = match mapa.get("data") {
        Some(v) if prawdziwa(v) => match v {
            Value::Array(lista) => lista,
            Value::String(_) | Value::Object(_) => puste.as_slice(),
            inne => {
                return Err(Blad::komunikat(
                    Rodzaj::ZlyTyp,
                    format!("'{}' object is not iterable", typ_pythona(inne)),
                ));
            }
        },
        _ => &puste,
    };
    let mut out = Map::new();
    for m in lista {
        let Value::Object(wpis_m) = m else {
            continue;
        };
        let Some(id) = wpis_m.get("id").and_then(Value::as_str) else {
            continue;
        };
        let okno: Option<&Value> = match wpis_m.get("context_length") {
            Some(v) if prawdziwa(v) => Some(v),
            _ => match wpis_m.get("context_window") {
                Some(v) if prawdziwa(v) => Some(v),
                _ => match wpis_m.get("meta") {
                    Some(meta) if prawdziwa(meta) => match meta {
                        Value::Object(mapa_meta) => mapa_meta.get("n_ctx"),
                        inne => {
                            return Err(Blad::komunikat(
                                Rodzaj::BrakAtrybutu,
                                format!("'{}' object has no attribute 'get'", typ_pythona(inne)),
                            ));
                        }
                    },
                    _ => None,
                },
            },
        };
        let wartosc = match okno {
            Some(Value::Bool(true)) => {
                let mut mm = Map::new();
                mm.insert("context_length".to_owned(), Value::from(1u64));
                Value::Object(mm)
            }
            Some(Value::Number(n)) if n.as_i64().is_some_and(|x| x > 0) || n.as_u64().is_some_and(|x| x > 0) => {
                let mut mm = Map::new();
                mm.insert("context_length".to_owned(), Value::Number(n.clone()));
                Value::Object(mm)
            }
            _ => Value::Object(Map::new()),
        };
        out.insert(id.to_owned(), wartosc);
    }
    Ok(Value::Object(out))
}

/// Wpis `providers.local-ai` z ustawienia `d`; `lista` podana albo pobrana przez `modele(adres)`.
pub fn wpis<I: Interfejs>(d: &Value, lista: Option<&Value>, i: &mut I) -> Result<Value, I::Blad> {
    let adres = tekst_lub(pobierz(d, "adres")?, ADRES);
    let lista = match lista {
        Some(v) => v.clone(),
        None => i.wywolaj_modele(&adres)?.unwrap_or_default(),
    };
    let nazwa = tekst_lub(pobierz(d, "nazwa")?, NAZWA);
    let mut w = Map::new();
    w.insert("name".to_owned(), Value::String(nazwa));
    w.insert("base_url".to_owned(), Value::String(adres));
    w.insert("api_mode".to_owned(), Value::String("chat_completions".to_owned()));
    w.insert("discover_models".to_owned(), Value::Bool(true));
    w.insert(
        "enabled".to_owned(),
        Value::Bool(prawda_opcjonalna(pobierz(d, "wlaczony")?)),
    );
    if prawda_opcjonalna(pobierz(d, "z_kluczem")?) {
        w.insert("key_env".to_owned(), Value::String(KLUCZ_ENV.to_owned()));
    }
    if prawdziwa(&lista) {
        w.insert("models".to_owned(), lista);
    }
    Ok(Value::Object(w))
}

/// Model Local AI do listy zapasowych: pierwszy z `lista`, zapamiętany w ustawieniu (`model`) albo nazwa
/// z polecenia zainstalowanego serwera (`--alias`, `model_api_id` albo `--model` w `<stan>/llama-server.json`).
pub fn model_zapasowy(u: &Uklad, d: &Value, lista: Option<&Value>) -> Result<String, Blad> {
    if let Some(lista) = lista
        && prawdziwa(lista)
        && let Some(pierwszy) = pierwszy_element(lista)?
    {
        return Ok(tekst_pythona(&pierwszy));
    }
    if let Some(model) = pobierz(d, "model")?
        && prawdziwa(model)
    {
        return Ok(tekst_pythona(model));
    }
    let stan_u = wczytaj_json(&zlacz(&u.stan, "llama-server.json"));
    let argv = pobierz(&stan_u, "argv")?;
    if let Some(Value::Array(lista_argv)) = argv
        && let Some(idx) = lista_argv.iter().position(|x| x.as_str() == Some("--alias"))
        && idx + 1 < lista_argv.len()
    {
        return Ok(tekst_pythona(&lista_argv[idx + 1]));
    }
    if let Some(model) = pobierz(&stan_u, "model_api_id")?
        && prawdziwa(model)
    {
        return Ok(tekst_pythona(model));
    }
    if let Some(Value::Array(lista_argv)) = argv
        && let Some(idx) = lista_argv.iter().position(|x| x.as_str() == Some("--model"))
        && idx + 1 < lista_argv.len()
    {
        return Ok(tekst_pythona(&lista_argv[idx + 1]));
    }
    Ok(String::new())
}

/// Klucz listy `fallback_providers` profili: włączony Local AI z modelem na plus, inaczej wpis znika.
pub fn zapasowy<I: Interfejs>(u: &Uklad, d: &Value, lista: Option<&Value>, i: &mut I) -> Result<Value, I::Blad> {
    let wlaczony = prawda_opcjonalna(pobierz(d, "wlaczony")?);
    let model = if wlaczony {
        let brak = Value::Null;
        let arg = match lista {
            Some(v) => ListaArg::Wartosc(v),
            None => ListaArg::Wartosc(&brak),
        };
        i.wywolaj_model_zapasowy(u, d, arg)?
    } else {
        String::new()
    };
    let mut out = Map::new();
    if model.is_empty() {
        out.insert(
            "fallback_providers-".to_owned(),
            Value::Array(vec![Value::String(KLUCZ.to_owned())]),
        );
    } else {
        let mut wpis_modelu = Map::new();
        wpis_modelu.insert("provider".to_owned(), Value::String(KLUCZ.to_owned()));
        wpis_modelu.insert("model".to_owned(), Value::String(model));
        out.insert(
            "fallback_providers+".to_owned(),
            Value::Array(vec![Value::Object(wpis_modelu)]),
        );
    }
    Ok(Value::Object(out))
}

/// Klucze wszystkich profili dla `flota.ustawienia_profili`; `{}` bez ustawienia.
pub fn klucze<I: Interfejs>(u: &Uklad, i: &mut I) -> Result<Value, I::Blad> {
    let d = i.wywolaj_ustawienie(u)?;
    if !prawdziwa(&d) {
        return Ok(Value::Object(Map::new()));
    }
    let mut out = Map::new();
    let w = i.wywolaj_wpis(&d, ListaArg::Domyslna)?;
    out.insert(format!("providers.{KLUCZ}"), w);
    let z = i.wywolaj_zapasowy(u, &d, ListaArg::Domyslna)?;
    let Value::Object(zm) = z else {
        return Err(I::Blad::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument after ** must be a mapping",
        )));
    };
    for (k, v) in zm {
        out.insert(k, v);
    }
    let wlaczony = prawda_opcjonalna(pobierz(&d, "wlaczony")?);
    let domyslny = if wlaczony {
        prawda_opcjonalna(pobierz(&d, "domyslny")?)
    } else {
        false
    };
    if wlaczony && domyslny {
        let model = i.wywolaj_model_zapasowy(u, &d, ListaArg::Domyslna)?;
        if !model.is_empty() {
            out.insert("model.provider".to_owned(), Value::String(KLUCZ.to_owned()));
            out.insert("model.default".to_owned(), Value::String(model));
        }
    }
    Ok(Value::Object(out))
}

/// Lista modeli (pusta, gdy jej nie ma) i powód pustej listy słowami dla właściciela.
fn lista_albo_powod(modele: Result<Value, BrakModeli>, jezyk: Jezyk) -> (Value, &'static str) {
    let powod = if modele == Err(BrakModeli::Klucz) {
        jezyk.wybierz(
            "serwer nie wpuszcza bez klucza albo odrzucił zapisany klucz; podaj go w aplikacji (Model na tym komputerze, Inny adres)",
            "the server requires a key or rejected the saved key; enter it in the app (Model on this computer, Other address)",
        )
    } else {
        jezyk.wybierz("serwer nie odpowiada", "the server is not responding")
    };
    (modele.unwrap_or_else(|_| Value::Object(Map::new())), powod)
}

/// `jarvo local-ai status`: ustawienie i modele z serwera.
pub fn polecenie_status<I: Interfejs>(u: &Uklad, i: &mut I) -> Result<i64, I::Blad> {
    let jezyk = i.jezyk();
    let d = i.wywolaj_ustawienie(u)?;
    if !prawdziwa(&d) {
        i.pisz(jezyk.wybierz(
            "Local AI: wyłączone (jarvo local-ai on, żeby dodać własne modele do wyboru).",
            "Local AI: off (run jarvo local-ai on to add your own models to the list).",
        ))?;
        return Ok(0);
    }
    let adres = tekst_lub(pobierz(&d, "adres")?, ADRES);
    let (lista, brak) = lista_albo_powod(i.wywolaj_modele(&adres)?, jezyk);
    let stan = if prawda_opcjonalna(pobierz(&d, "wlaczony")?) {
        jezyk.wybierz("włączone", "on")
    } else {
        jezyk.wybierz("wyłączone", "off")
    };
    let nazwa = tekst_lub(pobierz(&d, "nazwa")?, NAZWA);
    let adres_tekst = tekst_lub(pobierz(&d, "adres")?, ADRES);
    i.pisz(&format!("Local AI: {stan}, {nazwa}, {adres_tekst}"))?;
    let mut czesci = Vec::new();
    match &lista {
        Value::Object(mapa) => {
            czesci.reserve(mapa.len());
            for (k, v) in mapa {
                let okno = match pobierz(v, "context_length")? {
                    Some(x) => tekst_pythona(x),
                    None => "?".to_owned(),
                };
                czesci.push(format!("{k} ({okno})"));
            }
        }
        inne => {
            return Err(I::Blad::from(Blad::komunikat(
                Rodzaj::BrakAtrybutu,
                format!("'{}' object has no attribute 'items'", typ_pythona(inne)),
            )));
        }
    }
    let tekst = if czesci.is_empty() {
        brak.to_owned()
    } else {
        czesci.join(", ")
    };
    i.pisz(&format!("  {}: {tekst}", jezyk.wybierz("modele", "models")))?;
    Ok(0)
}

/// `_zapisz`: ustawienie do `<stan>/local-ai.json` i wpis do config.yaml zainstalowanych profili.
pub fn zapisz_ustawienie<I: Interfejs>(
    u: &Uklad,
    d: &Value,
    lista: Option<&Value>,
    domyslny: bool,
    i: &mut I,
) -> Result<Value, I::Blad> {
    mkdir_python(&u.stan, true).map_err(I::Blad::from)?;
    let brak = Value::Null;
    let lista_arg = match lista {
        Some(v) => ListaArg::Wartosc(v),
        None => ListaArg::Wartosc(&brak),
    };
    let model = i.wywolaj_model_zapasowy(u, d, lista_arg)?;
    let mut d_obiekt = match d {
        Value::Object(mapa) => mapa.clone(),
        inne => {
            return Err(I::Blad::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("'{}' object is not a mapping", typ_pythona(inne)),
            )));
        }
    };
    if !model.is_empty() {
        d_obiekt.insert("model".to_owned(), Value::String(model.clone()));
    }
    if domyslny {
        d_obiekt.insert("domyslny".to_owned(), Value::Bool(true));
    }
    let d_zmienione = Value::Object(d_obiekt);
    let tekst = format!("{}\n", dumps(&d_zmienione, false, false, Some(2)));
    przenosne::zapisz_atomowo(&zlacz(&u.stan, PLIK), tekst.as_bytes(), None, 20)?;
    let profil_lekkiego = i.wywolaj_profil_lekkiego()?;
    let mut agenci = Vec::new();
    if let Ok(wpisy) = fs::read_dir(zlacz(&u.dane, "profiles")) {
        for wpis in wpisy.flatten() {
            let nazwa = wpis.file_name().to_string_lossy().into_owned();
            if nazwa == profil_lekkiego {
                continue;
            }
            if wpis.path().join("config.yaml").symlink_metadata().is_ok() {
                agenci.push(nazwa);
            }
        }
    }
    agenci.sort();
    let w = i.wywolaj_wpis(
        &d_zmienione,
        match lista {
            Some(v) => ListaArg::Wartosc(v),
            None => ListaArg::Wartosc(&brak),
        },
    )?;
    let mut zmiany_agenta = Map::new();
    zmiany_agenta.insert(format!("providers.{KLUCZ}"), w);
    let z = i.wywolaj_zapasowy(
        u,
        &d_zmienione,
        match lista {
            Some(v) => ListaArg::Wartosc(v),
            None => ListaArg::Wartosc(&brak),
        },
    )?;
    let Value::Object(zm) = z else {
        return Err(I::Blad::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument after ** must be a mapping",
        )));
    };
    for (k, v) in zm {
        zmiany_agenta.insert(k, v);
    }
    let pierwszy = match lista {
        Some(l) if prawdziwa(l) => pierwszy_element(l)?.map(|v| tekst_pythona(&v)).unwrap_or_default(),
        _ => String::new(),
    };
    let pierwszy = if pierwszy.is_empty() { model } else { pierwszy };
    if domyslny && !pierwszy.is_empty() {
        zmiany_agenta.insert("model.provider".to_owned(), Value::String(KLUCZ.to_owned()));
        zmiany_agenta.insert("model.default".to_owned(), Value::String(pierwszy));
    }
    let mut mapa_agentow = Map::new();
    for a in &agenci {
        mapa_agentow.insert(a.clone(), Value::Object(zmiany_agenta.clone()));
    }
    let zmienione = i.wywolaj_ustaw_w_profilach(u, &Value::Object(mapa_agentow))?;
    let lista_lekka = match lista {
        Some(v) => v.clone(),
        None => Value::Object(Map::new()),
    };
    let lekki = i.wywolaj_lekki_zapewnij(u, &d_zmienione, &lista_lekka)?;
    let zmieniony = prawda_opcjonalna(pobierz(&lekki, "zmieniony")?);
    let mut zmienione = zmienione;
    if zmieniony {
        zmienione.push(i.wywolaj_profil_lekkiego()?);
    }
    let mut out = Map::new();
    out.insert(
        "profile".to_owned(),
        Value::Array(zmienione.into_iter().map(Value::String).collect()),
    );
    out.insert(
        "agenci".to_owned(),
        Value::Array(agenci.into_iter().map(Value::String).collect()),
    );
    Ok(Value::Object(out))
}

/// Wynik `wlacz`: słownik pól w kolejności Pythona (z miejscem na `restart`) i sam restart.
#[derive(Debug)]
pub struct Wlaczenie<R> {
    /// Pola wyniku; `restart` jest tu `Null` jako miejsce w kolejności kluczy.
    pub pola: Map<String, Value>,
    /// Wynik `telefon.restart_bramy_gdy_wolno` albo `None`, gdy żaden profil się nie zmienił.
    pub restart: Option<R>,
}

/// `wlacz`: Local AI pod `adres` we wszystkich profilach i restart bramy, gdy wolno.
pub fn wlacz<I: Interfejs>(
    u: &Uklad,
    adres: &str,
    nazwa: &str,
    lista: Option<&Value>,
    z_kluczem: bool,
    domyslny: bool,
    i: &mut I,
) -> Result<Wlaczenie<I::Restart>, I::Blad> {
    let nazwa_w = if nazwa.is_empty() { NAZWA } else { nazwa };
    let mut d = Map::new();
    d.insert("wlaczony".to_owned(), Value::Bool(true));
    d.insert("nazwa".to_owned(), Value::String(nazwa_w.to_owned()));
    d.insert("adres".to_owned(), Value::String(adres.to_owned()));
    if z_kluczem {
        d.insert("z_kluczem".to_owned(), Value::Bool(true));
    }
    let d = Value::Object(d);
    let lista_val = match lista {
        Some(v) => v.clone(),
        None => i.wywolaj_modele(adres)?.unwrap_or_else(|_| Value::Object(Map::new())),
    };
    let w = i.wywolaj_zapisz(u, &d, &lista_val, Some(domyslny))?;
    let profil = element(&w, "profile")?.clone();
    let mut pola = Map::new();
    pola.insert("lista".to_owned(), lista_val);
    let Value::Object(mapa_w) = w else {
        return Err(I::Blad::from(Blad::komunikat(
            Rodzaj::ZlyTyp,
            "argument after ** must be a mapping",
        )));
    };
    for (k, v) in mapa_w {
        pola.insert(k, v);
    }
    let restart = if prawdziwa(&profil) {
        Some(i.wywolaj_restart_bramy_gdy_wolno(u)?)
    } else {
        None
    };
    pola.insert("restart".to_owned(), Value::Null);
    Ok(Wlaczenie { pola, restart })
}

/// `_zapisz_i_ustaw`: zapis ustawienia, komunikat i restart bramy, gdy profile się zmieniły.
pub fn zapisz_i_ustaw<I: Interfejs>(
    u: &Uklad,
    d: &Value,
    co: &str,
    lista: Option<&Value>,
    i: &mut I,
) -> Result<i64, I::Blad> {
    let brak = Value::Null;
    let lista_val = lista.unwrap_or(&brak);
    let w = i.wywolaj_zapisz(u, d, lista_val, None)?;
    let profil = element(&w, "profile")?;
    let agenci = element(&w, "agenci")?;
    let lp = dlugosc(profil)?;
    let la = dlugosc(agenci)?;
    i.pisz(&match i.jezyk() {
        Jezyk::Pl => format!("{co}: zmienione profile {lp} z {la}."),
        Jezyk::En => format!("{co}: {lp} of {la} profiles changed."),
    })?;
    if prawdziwa(profil) {
        i.wywolaj_restart_gdy_wolno(u, co)
    } else {
        Ok(0)
    }
}

/// `jarvo local-ai on`: ustawienie i wpis w profilach z modelem z serwera.
pub fn polecenie_on<I: Interfejs>(u: &Uklad, i: &mut I) -> Result<i64, I::Blad> {
    let jezyk = i.jezyk();
    let nazwa = i
        .a_nazwa()?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| NAZWA.to_owned());
    let adres = i
        .a_adres()?
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| ADRES.to_owned());
    let protokol = adres.split_once("://").map_or("", |(p, _)| p);
    if !protokol.eq_ignore_ascii_case("http") && !protokol.eq_ignore_ascii_case("https") {
        i.pisz(&match jezyk {
            Jezyk::Pl => format!("Zły adres Local AI: {adres}. Podaj pełny, np. {ADRES}. Nic nie zmieniłem."),
            Jezyk::En => {
                format!("Invalid Local AI address: {adres}. Enter the full one, e.g. {ADRES}. Nothing changed.")
            }
        })?;
        return Ok(1);
    }
    let mut d = Map::new();
    d.insert("wlaczony".to_owned(), Value::Bool(true));
    d.insert("nazwa".to_owned(), Value::String(nazwa));
    d.insert("adres".to_owned(), Value::String(adres.clone()));
    if klucz_dla_adresu(&i.wywolaj_ustawienie(u)?, &adres) {
        d.insert("z_kluczem".to_owned(), Value::Bool(true));
    }
    let d = Value::Object(d);
    let modele = i.wywolaj_modele(&adres)?;
    let odrzucony = modele == Err(BrakModeli::Klucz);
    let (lista, brak) = lista_albo_powod(modele, jezyk);
    let ile = dlugosc(&lista)?;
    let mut linia = match jezyk {
        Jezyk::Pl => format!("Local AI: {ile} modeli pod {adres}"),
        Jezyk::En => format!("Local AI: {ile} models at {adres}"),
    };
    if odrzucony {
        linia.push_str(&format!(" ({brak})"));
    } else if !prawdziwa(&lista) {
        linia.push_str(jezyk.wybierz(
            " (serwer teraz nie odpowiada: modele pojawią się, gdy wstanie)",
            " (the server is not responding now: models will appear once it is up)",
        ));
    }
    i.pisz(&linia)?;
    let co = jezyk.wybierz("Local AI w wyborze modelu", "Local AI in the model list");
    i.wywolaj_zapisz_i_ustaw(u, &d, co, ListaArg::Wartosc(&lista))
}

/// `jarvo local-ai off`: wyłączenie dostawcy i zdjęcie domyślnego modelu.
pub fn polecenie_off<I: Interfejs>(u: &Uklad, i: &mut I) -> Result<i64, I::Blad> {
    let ustawienie = i.wywolaj_ustawienie(u)?;
    let mut d = match ustawienie {
        Value::Object(mapa) => mapa,
        inne => {
            return Err(I::Blad::from(Blad::komunikat(
                Rodzaj::ZlyTyp,
                format!("argument after ** must be a mapping, not '{}'", typ_pythona(&inne)),
            )));
        }
    };
    d.insert("wlaczony".to_owned(), Value::Bool(false));
    d.insert("domyslny".to_owned(), Value::Bool(false));
    let co = i.jezyk().wybierz("Local AI wyłączone", "Local AI off");
    i.wywolaj_zapisz_i_ustaw(u, &Value::Object(d), co, ListaArg::Domyslna)
}

/// `jarvo local-ai zainstaluj`: plan albo instalacja lokalnego modelu i podpięcie.
pub fn polecenie_zainstaluj<I: Interfejs>(u: &Uklad, app: &Path, i: &mut I) -> Result<i64, I::Blad> {
    let hf = i.a_hf()?;
    let plan = if !hf.is_empty() {
        i.plan_hf(app, &hf, u)?
    } else {
        let model = i.a_model()?;
        i.plan_instalacji(app, &model, u)?
    };
    let plan = match plan {
        PlanWynik::Plan(v) => v,
        PlanWynik::BladInstalacji(komunikat) => {
            i.pisz(&komunikat)?;
            return Ok(1);
        }
    };
    if !prawdziwa(element(&plan, "mozliwy")?) {
        let powod = element(&plan, "powod")?;
        i.pisz(&tekst_pythona(powod))?;
        return Ok(1);
    }
    let zdanie = element(&plan, "zdanie")?;
    i.pisz(&tekst_pythona(zdanie))?;
    if let Some(ostrzezenie) = pobierz(&plan, "ostrzezenie")?
        && prawdziwa(ostrzezenie)
    {
        i.pisz(&format!("  uwaga: {}", tekst_pythona(ostrzezenie)))?;
    }
    if i.a_plan()? {
        let backend = element(&plan, "backend")?;
        let port = element(&plan, "port")?;
        let model = element(&plan, "model")?;
        let alias = element(model, "id")?;
        let kontekst = element(model, "kontekst")?;
        i.pisz(&format!(
            "  backend: {}, port: {}, alias: {}, kontekst: {}",
            tekst_pythona(backend),
            tekst_pythona(port),
            tekst_pythona(alias),
            tekst_pythona(kontekst)
        ))?;
        if !hf.is_empty() {
            let parametry = element(&plan, "parametry")?;
            i.pisz(&format!("  parametry: {}", join_spacja(parametry)?))?;
            if let Some(mmproj) = pobierz(model, "mmproj_plik")?
                && prawdziwa(mmproj)
            {
                i.pisz(&format!("  wizja (--mmproj): {}", tekst_pythona(mmproj)))?;
            }
        }
        let pakiety = elementy_iterowalne(element(&plan, "pakiety")?)?;
        for p in &pakiety {
            let nazwa = element(p, "nazwa")?;
            let wersja = element(p, "wersja")?;
            let rozmiar = element(p, "rozmiar")?;
            let mb = liczba(rozmiar)? / 1e6;
            i.pisz(&format!(
                "  pakiet: {} {} ({} MB)",
                tekst_pythona(nazwa),
                tekst_pythona(wersja),
                format_float0(mb)
            ))?;
        }
        let pliki = elementy_iterowalne(element(&plan, "pliki_modelu")?)?;
        for f in &pliki {
            let bajty = int_python(element(f, "rozmiar")?)?;
            let r_pl = i.format_rozmiar(bajty)?;
            let sha = pobierz(f, "sha256")?;
            let git = pobierz(f, "git_oid")?;
            let wybrany = if sha.is_some_and(prawdziwa) {
                sha
            } else if git.is_some_and(prawdziwa) {
                git
            } else {
                None
            };
            let suma = match wybrany {
                Some(Value::String(s)) => s.chars().take(12).collect::<String>(),
                Some(inne) => {
                    return Err(I::Blad::from(Blad::komunikat(
                        Rodzaj::ZlyTyp,
                        format!("'{}' object is not subscriptable", typ_pythona(inne)),
                    )));
                }
                None => String::new(),
            };
            let etyk = if sha.is_some_and(prawdziwa) { "sha256" } else { "oid" };
            let cel = element(f, "cel")?;
            i.pisz(&format!(
                "  model:  {} ({}, {} {}...)",
                tekst_pythona(cel),
                r_pl,
                etyk,
                suma
            ))?;
        }
        if !hf.is_empty()
            && let Some(hf_plan) = pobierz(&plan, "hf")?
            && prawdziwa(hf_plan)
        {
            let wybrana = element(&plan, "wybrana_kwantyzacja")?;
            let wyb_id = element(wybrana, "id")?;
            i.pisz("  kwantyzacje:")?;
            let kwant = elementy_iterowalne(element(hf_plan, "kwantyzacje")?)?;
            for k in &kwant {
                let kid = element(k, "id")?;
                let zn = if rowne(kid, wyb_id) { "*" } else { " " };
                let czesci = element(k, "czesci")?;
                let cz = if liczba(czesci)? > 1.0 {
                    format!(", {} pliki", tekst_pythona(czesci))
                } else {
                    String::new()
                };
                let rozmiar_tekst = element(k, "rozmiar_tekst")?;
                let pamiec_tekst = element(k, "pamiec_tekst")?;
                i.pisz(&format!(
                    "   {zn} {} ({}{cz}): {}",
                    tekst_pythona(kid),
                    tekst_pythona(rozmiar_tekst),
                    tekst_pythona(pamiec_tekst)
                ))?;
            }
        }
        return Ok(0);
    }
    let model_id = i.a_model()?;
    let domyslny = i.a_domyslny()?;
    let w = match i.zainstaluj_lokalny(u, app, &model_id, &hf, domyslny)? {
        PlanWynik::Plan(v) => v,
        PlanWynik::BladInstalacji(komunikat) => {
            i.pisz(&komunikat)?;
            return Ok(1);
        }
    };
    let model_w = element(&w, "model")?;
    let adres_w = element(&w, "adres")?;
    let usluga_w = element(&w, "usluga")?;
    i.pisz(&format!(
        "Gotowe: {} działa pod {} (usługa: {}).",
        tekst_pythona(model_w),
        tekst_pythona(adres_w),
        tekst_pythona(usluga_w)
    ))?;
    Ok(0)
}

/// Akcja argumentu argparse.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AkcjaArgumentu {
    /// Zwykły argument z opcjonalną wartością domyślną.
    Domyslna,
    /// `action="store_true"`.
    StoreTrue,
}

/// Opis jednego argumentu polecenia.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ArgumentPolecenia {
    /// Nazwa flagi, np. `--plan`.
    pub nazwa: &'static str,
    /// Wartość domyślna albo `None`.
    pub domyslna: Option<&'static str>,
    /// Akcja argparse.
    pub akcja: AkcjaArgumentu,
    /// Tekst pomocy.
    pub help: String,
}

/// Opis podpolecenia `local-ai`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Podpolecenie {
    /// Nazwa podpolecenia.
    pub nazwa: &'static str,
    /// Tekst pomocy.
    pub help: &'static str,
    /// Nazwa funkcji modułu ustawianej w `set_defaults`.
    pub funkcja: &'static str,
    /// Argumenty podpolecenia.
    pub argumenty: Vec<ArgumentPolecenia>,
}

/// Opis całego polecenia `jarvo local-ai` dla argparse.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SpecyfikacjaPolecen {
    /// Nazwa polecenia.
    pub nazwa: &'static str,
    /// Tekst pomocy.
    pub help: &'static str,
    /// Domyślna funkcja polecenia.
    pub funkcja: &'static str,
    /// `dest` podparserów.
    pub subparsers_dest: &'static str,
    /// `metavar` podparserów.
    pub subparsers_metavar: &'static str,
    /// `title` podparserów.
    pub subparsers_title: &'static str,
    /// Podpolecenia w kolejności.
    pub podpolecenia: Vec<Podpolecenie>,
}

/// Specyfikacja polecenia `jarvo local-ai` (teksty pomocy i argumenty znak w znak jak w Pythonie).
pub fn specyfikacja() -> SpecyfikacjaPolecen {
    let arg =
        |nazwa: &'static str, domyslna: Option<&'static str>, akcja: AkcjaArgumentu, help: String| ArgumentPolecenia {
            nazwa,
            domyslna,
            akcja,
            help,
        };
    SpecyfikacjaPolecen {
        nazwa: "local-ai",
        help: "lokalne modele (wykrywanie, instalacja jednym kliknięciem): status, on, off, zainstaluj",
        funkcja: "polecenie_status",
        subparsers_dest: "local_ai_polecenie",
        subparsers_metavar: "polecenie",
        subparsers_title: "polecenia",
        podpolecenia: vec![
            Podpolecenie {
                nazwa: "status",
                help: "ustawienie i modele z serwera",
                funkcja: "polecenie_status",
                argumenty: vec![],
            },
            Podpolecenie {
                nazwa: "on",
                help: "dostawca Local AI w profilach Jarva, restart bramy bez kart w toku",
                funkcja: "polecenie_on",
                argumenty: vec![
                    arg(
                        "--adres",
                        None,
                        AkcjaArgumentu::Domyslna,
                        format!("adres API zgodnego z OpenAI (domyślnie {ADRES})"),
                    ),
                    arg(
                        "--nazwa",
                        None,
                        AkcjaArgumentu::Domyslna,
                        format!("nazwa w wyborze modelu (domyślnie {NAZWA})"),
                    ),
                ],
            },
            Podpolecenie {
                nazwa: "off",
                help: "wyłącz (enabled: false), restart bramy bez kart w toku",
                funkcja: "polecenie_off",
                argumenty: vec![],
            },
            Podpolecenie {
                nazwa: "zainstaluj",
                help: "wykryj sprzęt, pobierz llama.cpp i model GGUF, uruchom usługę i podepnij",
                funkcja: "polecenie_zainstaluj",
                argumenty: vec![
                    arg(
                        "--model",
                        Some(""),
                        AkcjaArgumentu::Domyslna,
                        "wymuś model z manifestu (qwen4-35b-a3b, qwen3-8b, qwen3-4b, qwen3-1-7b)".to_owned(),
                    ),
                    arg(
                        "--hf",
                        Some(""),
                        AkcjaArgumentu::Domyslna,
                        "link albo nazwa repo Hugging Face z modelami GGUF (np. Qwen/Qwen3-8B-GGUF lub autor/repo:Q4_K_M)"
                            .to_owned(),
                    ),
                    arg(
                        "--plan",
                        None,
                        AkcjaArgumentu::StoreTrue,
                        "pokaż dobrany model i listę plików bez pobierania".to_owned(),
                    ),
                    arg(
                        "--domyslny",
                        None,
                        AkcjaArgumentu::StoreTrue,
                        "ustaw jako domyślny mózg wszystkich agentów".to_owned(),
                    ),
                ],
            },
        ],
    }
}

#[cfg(test)]
mod testy {
    use std::fs;
    use std::path::PathBuf;

    use serde_json::json;

    use super::*;
    use jarvo_fundament::otoczenie::slownik;
    use jarvo_fundament::sciezki;
    use jarvo_fundament::testowe::Katalog;

    struct Atrapa {
        http: Option<Vec<u8>>,
        http_zadania: Vec<(String, f64, String)>,
        modele: Option<Value>,
        modele_wywolania: Vec<String>,
        ustawienie: Option<Value>,
        zapisz: Option<Value>,
        zapisz_wywolania: Vec<(Value, Value, Option<bool>)>,
        jezyk: Jezyk,
        zly_klucz: bool,
        zapisz_i_ustaw: Option<i64>,
        zapisz_i_ustaw_wywolania: Vec<(Value, String, Option<Value>)>,
        ustaw_w_profilach: Vec<String>,
        ustaw_w_profilach_wywolania: Vec<Value>,
        restart_bramy: (String, String),
        restart_bramy_wywolania: usize,
        restart_gdy_wolno: i64,
        restart_gdy_wolno_wywolania: Vec<String>,
        profil_lekkiego: String,
        lekki: Value,
        lekki_wywolania: Vec<(Value, Value)>,
        pisma: Vec<String>,
        plan_hf_wynik: PlanWynik,
        plan_hf_wywolania: Vec<(PathBuf, String)>,
        plan_instalacji_wynik: PlanWynik,
        plan_instalacji_wywolania: Vec<(PathBuf, String)>,
        zainstaluj_wynik: PlanWynik,
        zainstaluj_wywolania: Vec<(PathBuf, String, String, bool)>,
        format_rozmiar_wynik: String,
        format_rozmiar_wywolania: Vec<i64>,
        a_nazwa: Option<String>,
        a_adres: Option<String>,
        a_hf: String,
        a_model: String,
        a_plan: bool,
        a_domyslny: bool,
    }

    impl Atrapa {
        fn nowa() -> Self {
            Atrapa {
                http: None,
                http_zadania: Vec::new(),
                modele: None,
                modele_wywolania: Vec::new(),
                ustawienie: None,
                zapisz: None,
                zapisz_wywolania: Vec::new(),
                jezyk: Jezyk::Pl,
                zly_klucz: false,
                zapisz_i_ustaw: None,
                zapisz_i_ustaw_wywolania: Vec::new(),
                ustaw_w_profilach: Vec::new(),
                ustaw_w_profilach_wywolania: Vec::new(),
                restart_bramy: ("bez_zmian".to_owned(), String::new()),
                restart_bramy_wywolania: 0,
                restart_gdy_wolno: 0,
                restart_gdy_wolno_wywolania: Vec::new(),
                profil_lekkiego: "jarvo-lekki".to_owned(),
                lekki: json!({"zmieniony": false}),
                lekki_wywolania: Vec::new(),
                pisma: Vec::new(),
                plan_hf_wynik: PlanWynik::Plan(json!({})),
                plan_hf_wywolania: Vec::new(),
                plan_instalacji_wynik: PlanWynik::Plan(json!({})),
                plan_instalacji_wywolania: Vec::new(),
                zainstaluj_wynik: PlanWynik::Plan(json!({})),
                zainstaluj_wywolania: Vec::new(),
                format_rozmiar_wynik: "1 GB".to_owned(),
                format_rozmiar_wywolania: Vec::new(),
                a_nazwa: None,
                a_adres: None,
                a_hf: String::new(),
                a_model: String::new(),
                a_plan: false,
                a_domyslny: false,
            }
        }
    }

    fn lista_opt<'a>(lista: ListaArg<'a>) -> Option<&'a Value> {
        match lista {
            ListaArg::Domyslna => None,
            ListaArg::Wartosc(v) if v.is_null() => None,
            ListaArg::Wartosc(v) => Some(v),
        }
    }

    impl Interfejs for Atrapa {
        type Blad = Blad;
        type Restart = (String, String);

        fn jezyk(&self) -> Jezyk {
            self.jezyk
        }

        fn pobierz_http(&mut self, url: &str, czas: f64, klucz: &str) -> Result<Result<Vec<u8>, BrakModeli>, Blad> {
            self.http_zadania.push((url.to_owned(), czas, klucz.to_owned()));
            Ok(self.http.clone().ok_or(BrakModeli::Cisza))
        }

        fn wywolaj_modele(&mut self, adres: &str) -> Result<Result<Value, BrakModeli>, Blad> {
            self.modele_wywolania.push(adres.to_owned());
            if self.zly_klucz {
                return Ok(Err(BrakModeli::Klucz));
            }
            if let Some(v) = &self.modele {
                return Ok(Ok(v.clone()));
            }
            modele(adres, CZAS_S, "", self)
        }

        fn wywolaj_ustawienie(&mut self, u: &Uklad) -> Result<Value, Blad> {
            if let Some(v) = &self.ustawienie {
                return Ok(v.clone());
            }
            Ok(ustawienie(u))
        }

        fn wywolaj_wpis(&mut self, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
            wpis(d, lista_opt(lista), self)
        }

        fn wywolaj_model_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<String, Blad> {
            model_zapasowy(u, d, lista_opt(lista))
        }

        fn wywolaj_zapasowy(&mut self, u: &Uklad, d: &Value, lista: ListaArg<'_>) -> Result<Value, Blad> {
            zapasowy(u, d, lista_opt(lista), self)
        }

        fn wywolaj_zapisz(
            &mut self,
            u: &Uklad,
            d: &Value,
            lista: &Value,
            domyslny: Option<bool>,
        ) -> Result<Value, Blad> {
            self.zapisz_wywolania.push((d.clone(), lista.clone(), domyslny));
            if let Some(v) = &self.zapisz {
                return Ok(v.clone());
            }
            let opt = if lista.is_null() { None } else { Some(lista) };
            zapisz_ustawienie(u, d, opt, domyslny.unwrap_or(false), self)
        }

        fn wywolaj_zapisz_i_ustaw(&mut self, u: &Uklad, d: &Value, co: &str, lista: ListaArg<'_>) -> Result<i64, Blad> {
            self.zapisz_i_ustaw_wywolania
                .push((d.clone(), co.to_owned(), lista_opt(lista).cloned()));
            if let Some(v) = self.zapisz_i_ustaw {
                return Ok(v);
            }
            zapisz_i_ustaw(u, d, co, lista_opt(lista), self)
        }

        fn wywolaj_ustaw_w_profilach(&mut self, _u: &Uklad, klucze: &Value) -> Result<Vec<String>, Blad> {
            self.ustaw_w_profilach_wywolania.push(klucze.clone());
            Ok(self.ustaw_w_profilach.clone())
        }

        fn wywolaj_restart_bramy_gdy_wolno(&mut self, _u: &Uklad) -> Result<(String, String), Blad> {
            self.restart_bramy_wywolania += 1;
            Ok(self.restart_bramy.clone())
        }

        fn wywolaj_restart_gdy_wolno(&mut self, _u: &Uklad, co: &str) -> Result<i64, Blad> {
            self.restart_gdy_wolno_wywolania.push(co.to_owned());
            Ok(self.restart_gdy_wolno)
        }

        fn wywolaj_profil_lekkiego(&mut self) -> Result<String, Blad> {
            Ok(self.profil_lekkiego.clone())
        }

        fn wywolaj_lekki_zapewnij(&mut self, _u: &Uklad, d: &Value, lista: &Value) -> Result<Value, Blad> {
            self.lekki_wywolania.push((d.clone(), lista.clone()));
            Ok(self.lekki.clone())
        }

        fn pisz(&mut self, tekst: &str) -> Result<(), Blad> {
            self.pisma.push(tekst.to_owned());
            Ok(())
        }

        fn plan_hf(&mut self, app: &Path, hf: &str, _u: &Uklad) -> Result<PlanWynik, Blad> {
            self.plan_hf_wywolania.push((app.to_path_buf(), hf.to_owned()));
            Ok(self.plan_hf_wynik.clone())
        }

        fn plan_instalacji(&mut self, app: &Path, model_id: &str, _u: &Uklad) -> Result<PlanWynik, Blad> {
            self.plan_instalacji_wywolania
                .push((app.to_path_buf(), model_id.to_owned()));
            Ok(self.plan_instalacji_wynik.clone())
        }

        fn zainstaluj_lokalny(
            &mut self,
            _u: &Uklad,
            app: &Path,
            model_id: &str,
            hf: &str,
            domyslny: bool,
        ) -> Result<PlanWynik, Blad> {
            self.zainstaluj_wywolania
                .push((app.to_path_buf(), model_id.to_owned(), hf.to_owned(), domyslny));
            Ok(self.zainstaluj_wynik.clone())
        }

        fn format_rozmiar(&mut self, bajty: i64) -> Result<String, Blad> {
            self.format_rozmiar_wywolania.push(bajty);
            Ok(self.format_rozmiar_wynik.clone())
        }

        fn a_nazwa(&mut self) -> Result<Option<String>, Blad> {
            Ok(self.a_nazwa.clone())
        }

        fn a_adres(&mut self) -> Result<Option<String>, Blad> {
            Ok(self.a_adres.clone())
        }

        fn a_hf(&mut self) -> Result<String, Blad> {
            Ok(self.a_hf.clone())
        }

        fn a_model(&mut self) -> Result<String, Blad> {
            Ok(self.a_model.clone())
        }

        fn a_plan(&mut self) -> Result<bool, Blad> {
            Ok(self.a_plan)
        }

        fn a_domyslny(&mut self) -> Result<bool, Blad> {
            Ok(self.a_domyslny)
        }
    }

    fn uklad_testowy(t: &Katalog) -> Uklad {
        let root = t.sciezka().join("root");
        let u = sciezki::uklad(&slownik([("JARVO_ROOT", root.as_os_str())])).unwrap();
        fs::create_dir_all(&u.stan).unwrap();
        u
    }

    fn zapisz_json(p: &Path, v: &Value) {
        if let Some(rodzic) = p.parent() {
            fs::create_dir_all(rodzic).unwrap();
        }
        fs::write(p, serde_json::to_string(v).unwrap()).unwrap();
    }

    #[test]
    fn ustawienie_czyta_slownik_albo_puste() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        assert_eq!(ustawienie(&u), json!({}));
        zapisz_json(&u.stan.join(PLIK), &json!({"wlaczony": true, "nazwa": "Local AI"}));
        assert_eq!(ustawienie(&u), json!({"wlaczony": true, "nazwa": "Local AI"}));
        fs::write(u.stan.join(PLIK), "[1, 2]").unwrap();
        assert_eq!(ustawienie(&u), json!({}));
        fs::write(u.stan.join(PLIK), "{zly").unwrap();
        assert_eq!(ustawienie(&u), json!({}));
    }

    #[test]
    fn modele_z_listy_z_oknem_kontekstu_i_serwer_niedostepny() {
        let lista = json!({"data": [
            {"id": "qwen3.8-27b", "context_length": 262144},
            {"id": "inkling-2-mini", "meta": {"n_ctx": 696969}},
            {"id": "bez-okna"}
        ]});
        let mut a = Atrapa::nowa();
        a.http = Some(serde_json::to_vec(&lista).unwrap());
        let wynik = modele("http://x/v1", CZAS_S, "", &mut a).unwrap().unwrap();
        assert_eq!(
            wynik,
            json!({
                "qwen3.8-27b": {"context_length": 262144},
                "inkling-2-mini": {"context_length": 696969},
                "bez-okna": {}
            })
        );
        assert_eq!(
            a.http_zadania,
            vec![("http://x/v1/models".to_owned(), CZAS_S, String::new())]
        );
        a.http = None;
        assert_eq!(
            modele("http://x/v1/", 1.5, "sekret", &mut a).unwrap(),
            Err(BrakModeli::Cisza)
        );
        assert_eq!(
            a.http_zadania[1],
            ("http://x/v1/models".to_owned(), 1.5, "sekret".to_owned())
        );
        a.http = Some(
            serde_json::to_vec(&json!({"data": [
                {"id": "a", "context_window": 4096},
                {"id": "b", "context_length": 0, "context_window": 8192},
                {"id": "c", "context_length": true},
                {"id": "d", "meta": {}},
                {"id": 5},
                "x",
                {"id": "e", "context_length": "128"}
            ]}))
            .unwrap(),
        );
        assert_eq!(
            modele("http://x/v1", CZAS_S, "", &mut a).unwrap().unwrap(),
            json!({
                "a": {"context_length": 4096},
                "b": {"context_length": 8192},
                "c": {"context_length": 1},
                "d": {},
                "e": {}
            })
        );
        a.http = Some(b"nie json".to_vec());
        assert_eq!(modele("http://x/v1", CZAS_S, "", &mut a).unwrap().unwrap(), json!({}));
        a.http = Some(serde_json::to_vec(&json!([1, 2])).unwrap());
        assert_eq!(modele("http://x/v1", CZAS_S, "", &mut a).unwrap().unwrap(), json!({}));
    }

    #[test]
    fn wpis_z_modelem_domyslnym_i_kluczem() {
        let mut a = Atrapa::nowa();
        a.modele = Some(json!({"qwen3.8-27b": {"context_length": 262144}}));
        let d = json!({"wlaczony": true, "nazwa": "Local AI", "adres": ADRES});
        assert_eq!(
            wpis(&d, None, &mut a).unwrap(),
            json!({
                "name": "Local AI",
                "base_url": ADRES,
                "api_mode": "chat_completions",
                "discover_models": true,
                "enabled": true,
                "models": {"qwen3.8-27b": {"context_length": 262144}}
            })
        );
        assert_eq!(a.modele_wywolania, vec![ADRES.to_owned()]);
        let wylaczony = wpis(&json!({"wlaczony": false}), Some(&json!({})), &mut a).unwrap();
        assert_eq!(
            wylaczony,
            json!({
                "name": NAZWA,
                "base_url": ADRES,
                "api_mode": "chat_completions",
                "discover_models": true,
                "enabled": false
            })
        );
        assert_eq!(a.modele_wywolania.len(), 1);
        let z_kluczem = wpis(
            &json!({"wlaczony": true, "nazwa": "", "adres": "", "z_kluczem": true}),
            Some(&json!({})),
            &mut a,
        )
        .unwrap();
        assert_eq!(z_kluczem["name"], json!(NAZWA));
        assert_eq!(z_kluczem["base_url"], json!(ADRES));
        assert_eq!(z_kluczem["key_env"], json!(KLUCZ_ENV));
        assert!(z_kluczem.get("models").is_none());
    }

    #[test]
    fn model_zapasowy_wybiera_pierwszy_lub_z_ustawien_i_uslugi() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let lista = json!({"qwen3-4b": {}, "qwen3-8b": {}});
        assert_eq!(model_zapasowy(&u, &json!({}), Some(&lista)).unwrap(), "qwen3-4b");
        assert_eq!(
            model_zapasowy(&u, &json!({"model": "zapas"}), Some(&json!({}))).unwrap(),
            "zapas"
        );
        zapisz_json(
            &u.stan.join("llama-server.json"),
            &json!({"argv": ["llama-server", "-m", "m.gguf", "--alias", "MiniCPM5", "-c", "65536"]}),
        );
        assert_eq!(model_zapasowy(&u, &json!({}), None).unwrap(), "MiniCPM5");
        assert_eq!(model_zapasowy(&u, &json!({"model": "zapas"}), None).unwrap(), "zapas");
        zapisz_json(
            &u.stan.join("llama-server.json"),
            &json!({"model_api_id": "api-id", "argv": ["llama-server", "--model", "m.gguf"]}),
        );
        assert_eq!(model_zapasowy(&u, &json!({}), None).unwrap(), "api-id");
        zapisz_json(
            &u.stan.join("llama-server.json"),
            &json!({"argv": ["llama-server", "--model", "m.gguf"]}),
        );
        assert_eq!(model_zapasowy(&u, &json!({}), None).unwrap(), "m.gguf");
        zapisz_json(
            &u.stan.join("llama-server.json"),
            &json!({"argv": ["llama-server", "--alias"]}),
        );
        assert_eq!(model_zapasowy(&u, &json!({}), None).unwrap(), "");
        fs::remove_file(u.stan.join("llama-server.json")).unwrap();
        assert_eq!(model_zapasowy(&u, &json!({}), None).unwrap(), "");
    }

    #[test]
    fn zapasowy_plus_minus_i_model() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut a = Atrapa::nowa();
        assert_eq!(
            zapasowy(&u, &json!({"wlaczony": true}), None, &mut a).unwrap(),
            json!({"fallback_providers-": [KLUCZ]})
        );
        assert_eq!(
            zapasowy(&u, &json!({"wlaczony": false, "model": "x"}), None, &mut a).unwrap(),
            json!({"fallback_providers-": [KLUCZ]})
        );
        assert_eq!(
            zapasowy(
                &u,
                &json!({"wlaczony": true}),
                Some(&json!({"qwen3.8-27b": {}})),
                &mut a
            )
            .unwrap(),
            json!({"fallback_providers+": [{"provider": KLUCZ, "model": "qwen3.8-27b"}]})
        );
        assert_eq!(
            zapasowy(&u, &json!({"wlaczony": true, "model": "m"}), None, &mut a).unwrap(),
            json!({"fallback_providers+": [{"provider": KLUCZ, "model": "m"}]})
        );
    }

    #[test]
    fn klucze_bez_ustawienia_i_z_domyslnym() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut a = Atrapa::nowa();
        a.modele = Some(json!({"qwen3.8-27b": {"context_length": 262144}}));
        assert_eq!(klucze(&u, &mut a).unwrap(), json!({}));
        assert!(a.modele_wywolania.is_empty());
        zapisz_json(
            &u.stan.join(PLIK),
            &json!({"wlaczony": true, "nazwa": "Local AI", "adres": ADRES}),
        );
        let wynik = klucze(&u, &mut a).unwrap();
        assert_eq!(
            wynik,
            json!({
                "providers.local-ai": {
                    "name": "Local AI",
                    "base_url": ADRES,
                    "api_mode": "chat_completions",
                    "discover_models": true,
                    "enabled": true,
                    "models": {"qwen3.8-27b": {"context_length": 262144}}
                },
                "fallback_providers-": [KLUCZ]
            })
        );
        let klucze_wyniku: Vec<&String> = wynik.as_object().unwrap().keys().collect();
        assert_eq!(klucze_wyniku, ["providers.local-ai", "fallback_providers-"]);
        assert_eq!(a.modele_wywolania, vec![ADRES.to_owned()]);
        zapisz_json(&u.stan.join(PLIK), &json!({"wlaczony": false}));
        let wylaczony = klucze(&u, &mut a).unwrap();
        assert_eq!(wylaczony["providers.local-ai"]["enabled"], json!(false));
        assert_eq!(wylaczony["fallback_providers-"], json!([KLUCZ]));
        zapisz_json(
            &u.stan.join(PLIK),
            &json!({"wlaczony": true, "domyslny": true, "model": "qwen3-4b"}),
        );
        let domyslny = klucze(&u, &mut a).unwrap();
        assert_eq!(domyslny["model.provider"], json!(KLUCZ));
        assert_eq!(domyslny["model.default"], json!("qwen3-4b"));
        assert_eq!(
            domyslny["fallback_providers+"],
            json!([{"provider": KLUCZ, "model": "qwen3-4b"}])
        );
        a.modele = Some(json!({}));
        zapisz_json(
            &u.stan.join(PLIK),
            &json!({"wlaczony": true, "nazwa": "Local AI", "adres": ADRES}),
        );
        zapisz_json(
            &u.stan.join("llama-server.json"),
            &json!({"argv": ["llama-server", "-m", "m.gguf", "--alias", "MiniCPM5", "-c", "65536"]}),
        );
        let bez_modeli = klucze(&u, &mut a).unwrap();
        assert!(bez_modeli["providers.local-ai"].get("models").is_none());
        assert_eq!(
            bez_modeli["fallback_providers+"],
            json!([{"provider": KLUCZ, "model": "MiniCPM5"}])
        );
    }

    #[test]
    fn polecenie_status_komunikaty() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut a = Atrapa::nowa();
        assert_eq!(polecenie_status(&u, &mut a).unwrap(), 0);
        assert_eq!(
            a.pisma,
            vec!["Local AI: wyłączone (jarvo local-ai on, żeby dodać własne modele do wyboru)."]
        );
        zapisz_json(
            &u.stan.join(PLIK),
            &json!({"wlaczony": true, "nazwa": "Local AI", "adres": ADRES}),
        );
        a.modele = Some(json!({
            "qwen3.8-27b": {"context_length": 262144},
            "bez-okna": {}
        }));
        a.pisma.clear();
        assert_eq!(polecenie_status(&u, &mut a).unwrap(), 0);
        assert_eq!(
            a.pisma,
            vec![
                format!("Local AI: włączone, Local AI, {ADRES}"),
                "  modele: qwen3.8-27b (262144), bez-okna (?)".to_owned()
            ]
        );
        assert_eq!(a.modele_wywolania, vec![ADRES.to_owned()]);
        a.modele = Some(json!({}));
        a.pisma.clear();
        polecenie_status(&u, &mut a).unwrap();
        assert_eq!(a.pisma[1], "  modele: serwer nie odpowiada");
        zapisz_json(
            &u.stan.join(PLIK),
            &json!({"wlaczony": false, "nazwa": "Moje", "adres": "http://x"}),
        );
        a.pisma.clear();
        polecenie_status(&u, &mut a).unwrap();
        assert_eq!(a.pisma[0], "Local AI: wyłączone, Moje, http://x");
    }

    /// Po angielsku nie ma w wyjściu ani jednego polskiego słowa, także przy odrzuconym kluczu.
    #[test]
    fn polecenia_mowia_w_jezyku_uzytkownika() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        fs::write(u.dane.join("profiles").join("jarvo").join("config.yaml"), "model: {}\n").unwrap();
        let mut a = Atrapa::nowa();
        a.ustaw_w_profilach = vec!["jarvo".to_owned()];
        let mut wyjscie = |jezyk: Jezyk| {
            let _ = fs::remove_file(u.stan.join(PLIK));
            a.jezyk = jezyk;
            a.pisma.clear();
            for (zly_klucz, adres) in [(true, ADRES), (false, ADRES), (false, "x:1")] {
                polecenie_status(&u, &mut a).unwrap();
                (a.zly_klucz, a.a_adres, a.modele) = (zly_klucz, Some(adres.to_owned()), Some(json!({})));
                polecenie_on(&u, &mut a).unwrap();
            }
            polecenie_off(&u, &mut a).unwrap();
            polecenie_status(&u, &mut a).unwrap();
            a.pisma.clone()
        };
        let (pl, en) = (wyjscie(Jezyk::Pl), wyjscie(Jezyk::En));
        assert_eq!(pl.len(), en.len());
        assert!(pl.iter().any(|w| w.contains("odrzucił zapisany klucz")), "{pl:?}");
        assert!(en.iter().any(|w| w.contains("rejected the saved key")), "{en:?}");
        for (pl, en) in pl.iter().zip(&en) {
            assert_ne!(pl, en);
            assert!(en.is_ascii(), "{en}");
        }
    }

    #[test]
    fn zapisz_ustawienie_zapisuje_plik_i_agentow() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        fs::write(u.dane.join("profiles").join("jarvo").join("config.yaml"), "model: {}\n").unwrap();
        fs::create_dir_all(u.dane.join("profiles").join("jarvo-lekki")).unwrap();
        fs::write(
            u.dane.join("profiles").join("jarvo-lekki").join("config.yaml"),
            "model: {}\n",
        )
        .unwrap();
        let mut a = Atrapa::nowa();
        a.ustaw_w_profilach = vec!["jarvo".to_owned()];
        a.lekki = json!({"zmieniony": true});
        let lista = json!({"qwen3-4b": {"context_length": 65536}});
        let d = json!({"wlaczony": true, "nazwa": "Local AI", "adres": ADRES});
        let wynik = zapisz_ustawienie(&u, &d, Some(&lista), false, &mut a).unwrap();
        assert_eq!(wynik, json!({"profile": ["jarvo", "jarvo-lekki"], "agenci": ["jarvo"]}));
        let oczek = format!(
            "{{\n  \"wlaczony\": true,\n  \"nazwa\": \"Local AI\",\n  \"adres\": \"{ADRES}\",\n  \"model\": \"qwen3-4b\"\n}}\n"
        );
        assert_eq!(fs::read_to_string(u.stan.join(PLIK)).unwrap(), oczek);
        let klucze_agentow = &a.ustaw_w_profilach_wywolania[0];
        assert!(klucze_agentow.get("jarvo-lekki").is_none());
        assert_eq!(klucze_agentow["jarvo"]["providers.local-ai"]["enabled"], json!(true));
        assert_eq!(klucze_agentow["jarvo"]["providers.local-ai"]["models"], lista);
        assert_eq!(a.lekki_wywolania[0].0["model"], json!("qwen3-4b"));
        assert_eq!(&a.lekki_wywolania[0].1, &lista);
        let wynik2 = zapisz_ustawienie(&u, &d, Some(&lista), true, &mut a).unwrap();
        assert_eq!(wynik2["agenci"], json!(["jarvo"]));
        let tekst = fs::read_to_string(u.stan.join(PLIK)).unwrap();
        assert!(tekst.contains("\"domyslny\": true\n"));
        assert_eq!(
            a.ustaw_w_profilach_wywolania[1]["jarvo"]["model.provider"],
            json!(KLUCZ)
        );
        assert_eq!(
            a.ustaw_w_profilach_wywolania[1]["jarvo"]["model.default"],
            json!("qwen3-4b")
        );
    }

    #[test]
    fn wlacz_domyslny_i_restart() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        fs::write(u.dane.join("profiles").join("jarvo").join("config.yaml"), "model: {}\n").unwrap();
        let mut a = Atrapa::nowa();
        a.ustaw_w_profilach = vec!["jarvo".to_owned()];
        a.restart_bramy = ("bez_zmian".to_owned(), String::new());
        let lista = json!({"qwen3-4b": {"context_length": 65536}});
        let wynik = wlacz(
            &u,
            "http://127.0.0.1:8080/v1",
            "Qwen3 4B",
            Some(&lista),
            false,
            true,
            &mut a,
        )
        .unwrap();
        assert_eq!(
            wynik.pola.keys().map(String::as_str).collect::<Vec<_>>(),
            vec!["lista", "profile", "agenci", "restart"]
        );
        assert_eq!(wynik.pola["lista"], lista);
        assert_eq!(wynik.pola["profile"], json!(["jarvo"]));
        assert_eq!(wynik.pola["agenci"], json!(["jarvo"]));
        assert_eq!(wynik.pola["restart"], Value::Null);
        assert_eq!(wynik.restart, Some(("bez_zmian".to_owned(), String::new())));
        assert_eq!(a.restart_bramy_wywolania, 1);
        assert_eq!(a.zapisz_wywolania[0].2, Some(true));
        assert_eq!(
            a.ustaw_w_profilach_wywolania[0]["jarvo"]["model.provider"],
            json!(KLUCZ)
        );
        assert_eq!(
            a.ustaw_w_profilach_wywolania[0]["jarvo"]["model.default"],
            json!("qwen3-4b")
        );
        assert_eq!(ustawienie(&u)["domyslny"], json!(true));
        assert_eq!(ustawienie(&u)["model"], json!("qwen3-4b"));
        a.modele = Some(lista.clone());
        let kl = klucze(&u, &mut a).unwrap();
        assert_eq!(kl["model.provider"], json!(KLUCZ));
        assert_eq!(kl["model.default"], json!("qwen3-4b"));
        a.pisma.clear();
        assert_eq!(polecenie_off(&u, &mut a).unwrap(), 0);
        assert_eq!(ustawienie(&u)["domyslny"], json!(false));
        assert!(klucze(&u, &mut a).unwrap().get("model.provider").is_none());
        assert_eq!(
            a.pisma.last().map(String::as_str),
            Some("Local AI wyłączone: zmienione profile 1 z 1.")
        );
        a.ustaw_w_profilach = vec![];
        a.restart_bramy_wywolania = 0;
        let bez_zmian = wlacz(&u, ADRES, "", Some(&lista), true, false, &mut a).unwrap();
        assert!(bez_zmian.restart.is_none());
        assert_eq!(bez_zmian.pola["restart"], Value::Null);
        assert_eq!(a.restart_bramy_wywolania, 0);
        assert_eq!(a.zapisz_wywolania.last().unwrap().0["z_kluczem"], json!(true));
        assert_eq!(a.zapisz_wywolania.last().unwrap().0["nazwa"], json!(NAZWA));
        a.modele = Some(json!({"m": {}}));
        let z_lista_none = wlacz(&u, ADRES, "", None, false, false, &mut a).unwrap();
        assert_eq!(z_lista_none.pola["lista"], json!({"m": {}}));
        assert_eq!(a.modele_wywolania.last().map(String::as_str), Some(ADRES));
    }

    #[test]
    fn zapisz_i_ustaw_komunikat_i_restart() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        fs::write(u.dane.join("profiles").join("jarvo").join("config.yaml"), "model: {}\n").unwrap();
        let mut a = Atrapa::nowa();
        a.ustaw_w_profilach = vec!["jarvo".to_owned()];
        assert_eq!(
            zapisz_i_ustaw(&u, &json!({"wlaczony": false}), "Local AI wyłączone", None, &mut a).unwrap(),
            0
        );
        assert_eq!(a.pisma, vec!["Local AI wyłączone: zmienione profile 1 z 1."]);
        assert_eq!(a.restart_gdy_wolno_wywolania, vec!["Local AI wyłączone"]);
        assert_eq!(ustawienie(&u)["wlaczony"], json!(false));
        a.ustaw_w_profilach = vec![];
        a.pisma.clear();
        assert_eq!(
            zapisz_i_ustaw(&u, &json!({"wlaczony": false}), "Local AI wyłączone", None, &mut a).unwrap(),
            0
        );
        assert_eq!(a.pisma, vec!["Local AI wyłączone: zmienione profile 0 z 1."]);
        assert_eq!(a.restart_gdy_wolno_wywolania.len(), 1);
    }

    #[test]
    fn polecenie_on_komunikaty() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        fs::create_dir_all(u.dane.join("profiles").join("jarvo")).unwrap();
        fs::write(u.dane.join("profiles").join("jarvo").join("config.yaml"), "model: {}\n").unwrap();
        let mut a = Atrapa::nowa();
        a.ustaw_w_profilach = vec!["jarvo".to_owned()];
        a.modele = Some(json!({"qwen3-4b": {}}));
        assert_eq!(polecenie_on(&u, &mut a).unwrap(), 0);
        assert_eq!(
            a.pisma,
            vec![
                format!("Local AI: 1 modeli pod {ADRES}"),
                "Local AI w wyborze modelu: zmienione profile 1 z 1.".to_owned()
            ]
        );
        assert_eq!(a.modele_wywolania, vec![ADRES.to_owned()]);
        assert_eq!(a.zapisz_i_ustaw_wywolania[0].1, "Local AI w wyborze modelu");
        assert_eq!(a.zapisz_i_ustaw_wywolania[0].0["adres"], json!(ADRES));
        assert_eq!(ustawienie(&u)["wlaczony"], json!(true));
        assert_eq!(ustawienie(&u)["nazwa"], json!(NAZWA));
        assert_eq!(ustawienie(&u)["adres"], json!(ADRES));
        a.modele = Some(json!({}));
        a.a_nazwa = Some("Moje".to_owned());
        a.a_adres = Some("http://x".to_owned());
        a.pisma.clear();
        polecenie_on(&u, &mut a).unwrap();
        assert_eq!(
            a.pisma[0],
            "Local AI: 0 modeli pod http://x (serwer teraz nie odpowiada: modele pojawią się, gdy wstanie)"
        );
        assert_eq!(ustawienie(&u)["nazwa"], json!("Moje"));
        assert_eq!(ustawienie(&u)["adres"], json!("http://x"));
        a.a_adres = Some("x:8080/v1".to_owned());
        assert_eq!(polecenie_on(&u, &mut a).unwrap(), 1);
        assert_eq!(ustawienie(&u)["adres"], json!("http://x"));
    }

    #[test]
    fn polecenie_zainstaluj_plan_i_instalacja() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let app = PathBuf::from("/app");
        let mut a = Atrapa::nowa();
        a.a_hf = "Qwen/Qwen3-8B-GGUF".to_owned();
        a.a_plan = true;
        a.format_rozmiar_wynik = "2,1 GB".to_owned();
        a.plan_hf_wynik = PlanWynik::Plan(json!({
            "mozliwy": true,
            "zdanie": "Krótki plan",
            "backend": "cpu",
            "port": 8080,
            "model": {"id": "Qwen3-8B-GGUF", "kontekst": 8192, "mmproj_plik": "mmproj.gguf"},
            "parametry": ["--ctx", "8192"],
            "pakiety": [{"nazwa": "llama-cpp", "wersja": "1.0", "rozmiar": 1_500_000_000i64}],
            "pliki_modelu": [{"cel": "model.gguf", "rozmiar": 2_100_000_000i64,
                              "sha256": "abcdef0123456789abcdef"}],
            "wybrana_kwantyzacja": {"id": "Q4_K_M"},
            "hf": {"kwantyzacje": [
                {"id": "Q4_K_M", "czesci": 1, "rozmiar_tekst": "2.1 GB", "pamiec_tekst": "3 GB"},
                {"id": "Q8_0", "czesci": 2, "rozmiar_tekst": "4 GB", "pamiec_tekst": "5 GB"}
            ]}
        }));
        assert_eq!(polecenie_zainstaluj(&u, &app, &mut a).unwrap(), 0);
        assert_eq!(
            a.pisma,
            vec![
                "Krótki plan",
                "  backend: cpu, port: 8080, alias: Qwen3-8B-GGUF, kontekst: 8192",
                "  parametry: --ctx 8192",
                "  wizja (--mmproj): mmproj.gguf",
                "  pakiet: llama-cpp 1.0 (1500 MB)",
                "  model:  model.gguf (2,1 GB, sha256 abcdef012345...)",
                "  kwantyzacje:",
                "   * Q4_K_M (2.1 GB): 3 GB",
                "     Q8_0 (4 GB, 2 pliki): 5 GB"
            ]
        );
        assert_eq!(
            a.plan_hf_wywolania,
            vec![(app.clone(), "Qwen/Qwen3-8B-GGUF".to_owned())]
        );
        assert_eq!(a.format_rozmiar_wywolania, vec![2_100_000_000i64]);
        assert!(a.zainstaluj_wywolania.is_empty());
        a.a_hf = String::new();
        a.a_plan = false;
        a.a_model = "qwen3-8b".to_owned();
        a.a_domyslny = true;
        a.plan_instalacji_wynik = PlanWynik::Plan(json!({
            "mozliwy": true,
            "zdanie": "Plan",
            "model": {"id": "qwen3-8b", "kontekst": 65536},
            "pakiety": [],
            "pliki_modelu": []
        }));
        a.zainstaluj_wynik = PlanWynik::Plan(json!({
            "model": "Qwen3 8B",
            "adres": "http://127.0.0.1:8080/v1",
            "usluga": "systemd"
        }));
        a.pisma.clear();
        assert_eq!(polecenie_zainstaluj(&u, &app, &mut a).unwrap(), 0);
        assert_eq!(a.plan_instalacji_wywolania, vec![(app.clone(), "qwen3-8b".to_owned())]);
        assert_eq!(
            a.zainstaluj_wywolania,
            vec![(app.clone(), "qwen3-8b".to_owned(), String::new(), true)]
        );
        assert_eq!(
            a.pisma.last().map(String::as_str),
            Some("Gotowe: Qwen3 8B działa pod http://127.0.0.1:8080/v1 (usługa: systemd).")
        );
        a.plan_instalacji_wynik = PlanWynik::Plan(json!({
            "mozliwy": false,
            "powod": "Za mało pamięci"
        }));
        a.pisma.clear();
        assert_eq!(polecenie_zainstaluj(&u, &app, &mut a).unwrap(), 1);
        assert_eq!(a.pisma, vec!["Za mało pamięci"]);
        a.plan_hf_wynik = PlanWynik::BladInstalacji("Zły link".to_owned());
        a.a_hf = "x".to_owned();
        a.pisma.clear();
        assert_eq!(polecenie_zainstaluj(&u, &app, &mut a).unwrap(), 1);
        assert_eq!(a.pisma, vec!["Zły link"]);
        a.a_hf = String::new();
        a.plan_instalacji_wynik = PlanWynik::Plan(json!({
            "mozliwy": true,
            "zdanie": "Plan",
            "model": {"id": "qwen3-8b", "kontekst": 65536},
            "pakiety": [],
            "pliki_modelu": []
        }));
        a.zainstaluj_wynik = PlanWynik::BladInstalacji("Brak pamięci".to_owned());
        a.pisma.clear();
        assert_eq!(polecenie_zainstaluj(&u, &app, &mut a).unwrap(), 1);
        assert_eq!(a.pisma.last().map(String::as_str), Some("Brak pamięci"));
    }

    #[test]
    fn dodaj_polecenia_specyfikacja() {
        let spec = specyfikacja();
        assert_eq!(spec.nazwa, "local-ai");
        assert_eq!(
            spec.podpolecenia.iter().map(|p| p.nazwa).collect::<Vec<_>>(),
            vec!["status", "on", "off", "zainstaluj"]
        );
        assert_eq!(
            spec.podpolecenia[1]
                .argumenty
                .iter()
                .map(|a| a.nazwa)
                .collect::<Vec<_>>(),
            vec!["--adres", "--nazwa"]
        );
        assert!(spec.podpolecenia[1].argumenty[0].help.contains(ADRES));
        assert!(spec.podpolecenia[1].argumenty[1].help.contains(NAZWA));
        let z = &spec.podpolecenia[3];
        assert_eq!(
            z.argumenty.iter().map(|a| a.nazwa).collect::<Vec<_>>(),
            vec!["--model", "--hf", "--plan", "--domyslny"]
        );
        assert_eq!(z.argumenty[0].domyslna, Some(""));
        assert_eq!(z.argumenty[1].domyslna, Some(""));
        assert_eq!(z.argumenty[2].akcja, AkcjaArgumentu::StoreTrue);
        assert_eq!(z.argumenty[3].akcja, AkcjaArgumentu::StoreTrue);
    }

    #[test]
    fn format_float0_zaokragla_jak_python() {
        assert_eq!(format_float0(2.5), "2");
        assert_eq!(format_float0(3.5), "4");
        assert_eq!(format_float0(0.5), "0");
        assert_eq!(format_float0(-0.5), "-0");
        assert_eq!(format_float0(1e20), "100000000000000000000");
        assert_eq!(format_float0(f64::NAN), "nan");
        assert_eq!(format_float0(f64::INFINITY), "inf");
        assert_eq!(format_float0(f64::NEG_INFINITY), "-inf");
    }

    #[test]
    fn zapisz_ustawienie_json_jak_python() {
        let t = Katalog::nowy();
        let u = uklad_testowy(&t);
        let mut a = Atrapa::nowa();
        let d = json!({
            "wlaczony": true,
            "nazwa": "Łódź",
            "adres": ADRES,
            "ulamek": 1.5,
            "lista": [true, null, {"k": "a\nb"}],
            "puste": {}
        });
        let lista = json!({"qwen3-4b": {"context_length": 65536}});
        zapisz_ustawienie(&u, &d, Some(&lista), false, &mut a).unwrap();
        let oczek = format!(
            "{{\n  \"wlaczony\": true,\n  \"nazwa\": \"Łódź\",\n  \"adres\": \"{ADRES}\",\n  \"ulamek\": 1.5,\n  \"lista\": [\n    true,\n    null,\n    {{\n      \"k\": \"a\\nb\"\n    }}\n  ],\n  \"puste\": {{}},\n  \"model\": \"qwen3-4b\"\n}}\n"
        );
        assert_eq!(fs::read_to_string(u.stan.join(PLIK)).unwrap(), oczek);
    }

    #[cfg(unix)]
    #[test]
    fn zapisz_ustawienie_blad_katalogu_posredniego_z_nazwa_dowiazania() {
        let t = Katalog::nowy();
        let mut u = uklad_testowy(&t);
        let rodzic = u.stan.parent().unwrap().to_path_buf();
        fs::create_dir_all(&rodzic).unwrap();
        let link = rodzic.join("uszkodzone");
        std::os::unix::fs::symlink(rodzic.join("nie-ma"), &link).unwrap();
        u.stan = link.join("stan");
        let mut a = Atrapa::nowa();
        let wynik = zapisz_ustawienie(&u, &json!({}), None, false, &mut a);
        match wynik {
            Err(Blad::System { sciezka, .. }) => assert_eq!(sciezka.as_deref(), Some(link.as_path())),
            inne => panic!("oczekiwano błędu systemu, było {inne:?}"),
        }
    }
}
